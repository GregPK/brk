//! Per-break orchestration: spawn xterm, X-grab, signal-route to the
//! countdown subprocess, host the webhook listener, and clean up.

use std::error::Error;
use std::ffi::CString;
use std::fs;
use std::io::Write;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread::sleep;
use std::time::{Duration, Instant};

use x11rb::connection::Connection;
use x11rb::protocol::Event;
use x11rb::rust_connection::RustConnection;

use crate::config::Webhook;
use crate::grab;
use crate::ipc::MonitorEvent;
use crate::webhook;

/// Everything one break needs from the outer monitor loop. Carries the
/// per-break-selected webhook (if any); the rest comes from settings.
pub(crate) struct BreakContext<'a> {
    pub conn: &'a RustConnection,
    pub root: u32,
    pub duration: Duration,
    pub message_cmd: &'a str,
    pub space_keycode: Option<u8>,
    pub escape_keycode: Option<u8>,
    pub escape_hint: Option<&'a str>,
    pub webhook: Option<&'a Webhook>,
    pub webhook_port: u16,
    pub webhook_bind: &'a str,
}

pub(crate) fn run_break(ctx: BreakContext<'_>) -> Result<(), Box<dyn Error>> {
    let pid = std::process::id();
    let fifo_path: PathBuf = format!("/tmp/brk-flash-{pid}").into();

    // Remove a stale FIFO from a prior crashed run, if any.
    let _ = fs::remove_file(&fifo_path);

    let cpath = CString::new(fifo_path.as_os_str().as_bytes())?;
    if unsafe { libc::mkfifo(cpath.as_ptr(), 0o600) } != 0 {
        return Err(format!(
            "mkfifo({:?}) failed: {}",
            fifo_path,
            std::io::Error::last_os_error()
        )
        .into());
    }

    let self_path = std::env::current_exe()?;
    let mut cmd = Command::new("xterm");
    cmd.args([
        "-fullscreen",
        "-fa",
        "Monospace",
        "-fs",
        "20",
        "+sb",
        "-bg",
        "black",
        "-fg",
        "white",
        "-T",
        "brk",
        "-e",
    ])
    .arg(&self_path)
    .arg("countdown")
    .arg("--fifo")
    .arg(&fifo_path)
    .arg("--seconds")
    .arg(ctx.duration.as_secs().to_string());
    // Webhook mode supplies a static message; otherwise the existing
    // --message-cmd path runs in the countdown subprocess.
    if let Some(w) = ctx.webhook {
        cmd.arg("--message-text").arg(&w.message);
        if !ctx.message_cmd.trim().is_empty() {
            eprintln!(
                "brk: --message-cmd is set but webhook mode is active for this break; using webhook message instead"
            );
        }
    } else if !ctx.message_cmd.trim().is_empty() {
        cmd.arg("--message-cmd").arg(ctx.message_cmd);
    }
    if let Some(hint) = ctx.escape_hint {
        cmd.arg("--escape-key").arg(hint);
    }
    let mut xterm = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("failed to spawn xterm: {e}"))?;

    // Give xterm a moment to map + start the countdown process (which opens the FIFO for read).
    sleep(Duration::from_millis(250));

    let guard = grab::grab_all(ctx.conn, ctx.root)?;

    // Spin up the webhook HTTP listener if a webhook was selected. Bind
    // failure is logged and the break falls back to timer-only.
    let (webhook_listener, webhook_rx) = if let Some(w) = ctx.webhook {
        match webhook::start_listener(
            ctx.webhook_bind,
            ctx.webhook_port,
            w.payload.clone(),
        ) {
            Ok((listener, rx)) => {
                eprintln!(
                    "brk: listening for webhook '{}' on http://{}:{}/",
                    w.payload, ctx.webhook_bind, ctx.webhook_port
                );
                (Some(listener), Some(rx))
            }
            Err(e) => {
                eprintln!(
                    "brk: failed to start webhook listener on {}: {e}; using timer only",
                    ctx.webhook_port
                );
                (None, None)
            }
        }
    } else {
        (None, None)
    };

    let deadline = Instant::now() + ctx.duration;
    let mut fifo_writer: Option<fs::File> = open_fifo_write(&fifo_path);
    let mut last_flash = Instant::now() - Duration::from_secs(1);
    let mut last_refresh = Instant::now() - Duration::from_secs(1);

    let mut escaped = false;
    while Instant::now() < deadline {
        while let Some(ev) = ctx.conn.poll_for_event()? {
            // Fallback/escape key ends the break immediately.
            if let Event::KeyPress(kp) = &ev {
                if ctx.escape_keycode.is_some() && Some(kp.detail) == ctx.escape_keycode {
                    eprintln!("brk: escape key pressed, ending break early");
                    escaped = true;
                    break;
                }
            }

            let event = classify_event(&ev, ctx.space_keycode);
            let Some(event) = event else { continue };

            let (last, min_gap) = match event {
                MonitorEvent::RefreshMessage => {
                    (&mut last_refresh, Duration::from_millis(500))
                }
                MonitorEvent::Flash => (&mut last_flash, Duration::from_millis(100)),
            };
            if last.elapsed() < min_gap {
                continue;
            }

            if fifo_writer.is_none() {
                fifo_writer = open_fifo_write(&fifo_path);
            }
            let mut clear_writer = false;
            if let Some(w) = fifo_writer.as_mut() {
                if w.write_all(&[event.encode()]).is_err() {
                    clear_writer = true;
                } else {
                    let _ = w.flush();
                }
            }
            if clear_writer {
                fifo_writer = None;
            }
            *last = Instant::now();
        }
        if escaped {
            break;
        }
        // Webhook completion: same exit gate as the escape key.
        if let Some(rx) = webhook_rx.as_ref() {
            if rx.try_recv().is_ok() {
                eprintln!("brk: webhook payload received, ending break early");
                break;
            }
        }
        sleep(Duration::from_millis(20));
    }

    // Cleanup order: ungrab → stop webhook listener → kill+reap xterm → fifo.
    // RAII does the work; explicit `drop` is just to fix the ordering.
    drop(guard);
    drop(webhook_listener);
    let _ = xterm.kill();
    let _ = xterm.wait();
    let _ = fs::remove_file(&fifo_path);
    Ok(())
}

fn classify_event(ev: &Event, space_keycode: Option<u8>) -> Option<MonitorEvent> {
    match ev {
        Event::KeyPress(kp) => {
            if Some(kp.detail) == space_keycode {
                Some(MonitorEvent::RefreshMessage)
            } else {
                Some(MonitorEvent::Flash)
            }
        }
        Event::ButtonPress(_) | Event::MotionNotify(_) => Some(MonitorEvent::Flash),
        _ => None,
    }
}

fn open_fifo_write(path: &Path) -> Option<fs::File> {
    fs::OpenOptions::new()
        .write(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(path)
        .ok()
}
