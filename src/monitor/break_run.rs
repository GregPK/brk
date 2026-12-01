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
    pub show_timer: bool,
    pub message_cmd: &'a str,
    pub reduced_motion: bool,
    pub space_keycode: Option<u8>,
    pub escape_keycode: Option<u8>,
    pub escape_hint: Option<&'a str>,
    pub webhook: Option<&'a Webhook>,
    pub webhook_port: u16,
    pub webhook_bind: &'a str,
    pub on_started: &'a dyn Fn(bool, bool) -> Result<(), Box<dyn Error>>,
    pub on_progress: &'a dyn Fn(u8) -> Result<(), Box<dyn Error>>,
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
    let _fifo_cleanup = RemoveFileOnDrop(fifo_path.clone());

    // Start the completion listener before the screen so a condition-only
    // break can safely fall back to its configured timer if binding fails.
    let (webhook_listener, webhook_rx, active_webhook) = if let Some(webhook) = ctx.webhook {
        match webhook::start_listener(ctx.webhook_bind, ctx.webhook_port, webhook.payload.clone()) {
            Ok((listener, receiver)) => {
                eprintln!(
                    "brk: listening for webhook '{}' on http://{}:{}/",
                    webhook.payload, ctx.webhook_bind, ctx.webhook_port
                );
                (Some(listener), Some(receiver), Some(webhook))
            }
            Err(error) => {
                eprintln!(
                    "brk: failed to start webhook listener on {}: {error}; using timer only",
                    ctx.webhook_port
                );
                (None, None, None)
            }
        }
    } else {
        (None, None, None)
    };
    let timer_active = timer_is_active(ctx.show_timer, active_webhook.is_some());
    (ctx.on_started)(timer_active, active_webhook.is_some())?;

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
    .arg(&fifo_path);
    if timer_active {
        cmd.arg("--seconds").arg(ctx.duration.as_secs().to_string());
    }
    if let Some(webhook) = active_webhook {
        cmd.arg("--condition-payload").arg(&webhook.payload);
        if !webhook.message.trim().is_empty() {
            cmd.arg("--activity-text").arg(&webhook.message);
            if !ctx.message_cmd.trim().is_empty() {
                eprintln!(
                    "brk: --message-cmd is set but the selected webhook provides an activity; using the webhook message"
                );
            }
        } else if !ctx.message_cmd.trim().is_empty() {
            cmd.arg("--message-cmd").arg(ctx.message_cmd);
        }
    } else if !ctx.message_cmd.trim().is_empty() {
        cmd.arg("--message-cmd").arg(ctx.message_cmd);
    }
    if let Some(hint) = ctx.escape_hint {
        cmd.arg("--escape-key").arg(hint);
    }
    if ctx.reduced_motion {
        cmd.arg("--reduced-motion");
    }
    let mut xterm = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("failed to spawn xterm: {e}"))?;

    // Give xterm a moment to map + start the countdown process (which opens the FIFO for read).
    sleep(Duration::from_millis(250));

    let guard = match grab::grab_all(ctx.conn, ctx.root) {
        Ok(guard) => guard,
        Err(error) => {
            let _ = xterm.kill();
            let _ = xterm.wait();
            return Err(error);
        }
    };

    let deadline = timer_active.then(|| Instant::now() + ctx.duration);
    let mut fifo_writer: Option<fs::File> = open_fifo_write(&fifo_path);
    let mut last_flash = Instant::now() - Duration::from_secs(1);
    let mut last_refresh = Instant::now() - Duration::from_secs(1);

    let result = (|| -> Result<(), Box<dyn Error>> {
        let mut escaped = false;
        while deadline.is_none_or(|deadline| Instant::now() < deadline) {
            if let Some(status) = xterm.try_wait()? {
                eprintln!("brk: break screen exited early ({status})");
                break;
            }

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
                    MonitorEvent::RefreshMessage => (&mut last_refresh, Duration::from_millis(500)),
                    MonitorEvent::Flash => (&mut last_flash, Duration::from_millis(100)),
                    MonitorEvent::Progress(_) => continue,
                };
                if last.elapsed() < min_gap {
                    continue;
                }

                write_fifo_event(&mut fifo_writer, &fifo_path, event);
                *last = Instant::now();
            }
            if escaped {
                break;
            }
            let mut webhook_complete = false;
            if let Some(receiver) = webhook_rx.as_ref() {
                while let Ok(event) = receiver.try_recv() {
                    match event {
                        webhook::WebhookEvent::Progress(percent) => {
                            eprintln!("brk: webhook progress received: {percent}%");
                            write_fifo_event(
                                &mut fifo_writer,
                                &fifo_path,
                                MonitorEvent::Progress(percent),
                            );
                            (ctx.on_progress)(percent)?;
                        }
                        webhook::WebhookEvent::Complete => {
                            eprintln!("brk: webhook payload received, ending break early");
                            webhook_complete = true;
                            break;
                        }
                    }
                }
            }
            if webhook_complete {
                break;
            }
            sleep(Duration::from_millis(20));
        }
        Ok(())
    })();

    // Cleanup order: ungrab → stop webhook listener → kill+reap xterm → fifo.
    // RAII does the work; explicit `drop` is just to fix the ordering.
    drop(guard);
    drop(webhook_listener);
    let _ = xterm.kill();
    let _ = xterm.wait();
    result
}

struct RemoveFileOnDrop(PathBuf);

impl Drop for RemoveFileOnDrop {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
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

fn write_fifo_event(writer: &mut Option<fs::File>, path: &Path, event: MonitorEvent) {
    if writer.is_none() {
        *writer = open_fifo_write(path);
    }
    let failed = writer
        .as_mut()
        .is_some_and(|writer| event.write_to(writer).is_err() || writer.flush().is_err());
    if failed {
        *writer = None;
    }
}

fn timer_is_active(show_timer: bool, webhook_listener_active: bool) -> bool {
    show_timer || !webhook_listener_active
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn condition_only_falls_back_to_timer_without_listener() {
        assert!(!timer_is_active(false, true));
        assert!(timer_is_active(false, false));
        assert!(timer_is_active(true, true));
    }
}
