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
use x11rb::protocol::screensaver::ConnectionExt as ScreensaverExt;
use x11rb::protocol::xproto::ConnectionExt as XprotoConnectionExt;
use x11rb::protocol::Event;
use x11rb::rust_connection::RustConnection;

// XK_space; X11 keysym value for the spacebar.
const XK_SPACE: u32 = 0x20;

use crate::grab;

/// Maps a human key name (e.g. "F9", "Escape") to its X11 keysym.
/// Covers function keys and a handful of common non-printing keys —
/// enough for a fallback/escape key. Returns None for unknown names.
fn keysym_for_key_name(name: &str) -> Option<u32> {
    let upper = name.trim().to_ascii_uppercase();
    if let Some(num) = upper.strip_prefix('F') {
        if let Ok(n) = num.parse::<u32>() {
            if (1..=35).contains(&n) {
                return Some(0xFFBE + (n - 1)); // XK_F1 = 0xFFBE
            }
        }
    }
    Some(match upper.as_str() {
        "ESCAPE" | "ESC" => 0xFF1B,
        "PAUSE" => 0xFF13,
        "SCROLLLOCK" | "SCROLL_LOCK" => 0xFF14,
        "PRINT" | "PRINTSCREEN" | "SYSREQ" => 0xFF61,
        "INSERT" | "INS" => 0xFF63,
        "HOME" => 0xFF50,
        "END" => 0xFF57,
        "PAGEUP" | "PRIOR" => 0xFF55,
        "PAGEDOWN" | "NEXT" => 0xFF56,
        "MENU" => 0xFF67,
        "SPACE" => XK_SPACE,
        _ => return None,
    })
}

pub fn run(args: &[String]) -> Result<(), Box<dyn Error>> {
    let mut idle_reset_secs: Option<u32> = None;
    let mut activity_secs: u32 = 1800;
    let mut break_secs: u32 = 300;
    let mut message_cmd: String = String::new();
    let mut escape_key: String = "F9".to_string();

    let mut i = 0;
    while i < args.len() {
        let flag = args[i].as_str();
        let val = args
            .get(i + 1)
            .ok_or_else(|| format!("flag {flag} needs a value"))?;
        match flag {
            "--idle-reset-secs" => idle_reset_secs = Some(val.parse()?),
            "--activity-secs" => activity_secs = val.parse()?,
            "--break-secs" => break_secs = val.parse()?,
            "--message-cmd" => message_cmd = val.clone(),
            "--escape-key" => escape_key = val.clone(),
            other => return Err(format!("unknown monitor flag: {other}").into()),
        }
        i += 2;
    }

    // Default the idle-reset window to the break length: if you idle for as
    // long as a break would last, the activity counter resets.
    let idle_reset_secs = idle_reset_secs.unwrap_or(break_secs);

    // An empty value or "none" disables the escape key entirely.
    let escape_disabled = escape_key.trim().is_empty() || escape_key.eq_ignore_ascii_case("none");
    let escape_keysym = if escape_disabled {
        None
    } else {
        Some(keysym_for_key_name(&escape_key).ok_or_else(|| {
            format!("unknown --escape-key '{escape_key}' (try F1-F12, Escape, Pause, …)")
        })?)
    };

    let (conn, screen_num) = x11rb::connect(None)?;
    let root = conn.setup().roots[screen_num].root;

    // Confirm XScreenSaver extension is present.
    let _ = conn.screensaver_query_version(1, 0)?.reply()?;

    let space_keycode = lookup_keycode(&conn, XK_SPACE)?;
    let escape_keycode = match escape_keysym {
        Some(sym) => lookup_keycode(&conn, sym)?,
        None => None,
    };

    let escape_label = if escape_disabled {
        "disabled".to_string()
    } else if escape_keycode.is_some() {
        escape_key.clone()
    } else {
        format!("{escape_key} (not on this keymap — disabled)")
    };
    eprintln!(
        "brk monitor: idle-reset={idle_reset_secs}s activity={activity_secs}s break={break_secs}s escape-key={escape_label}"
    );

    // Only advertise the escape key in the UI if it actually resolved.
    let escape_hint = escape_keycode.as_ref().map(|_| escape_key.clone());

    let mut active_secs: u32 = 0;
    let mut announced_idle = false;
    loop {
        sleep(Duration::from_secs(1));
        let info = conn.screensaver_query_info(root)?.reply()?;
        let idle_ms = info.ms_since_user_input;

        if idle_ms >= u32::from(idle_reset_secs).saturating_mul(1000) {
            if active_secs != 0 && !announced_idle {
                eprintln!("brk: idle threshold reached, activity counter reset");
                announced_idle = true;
            }
            active_secs = 0;
        } else {
            active_secs += 1;
            announced_idle = false;
        }

        if active_secs >= activity_secs {
            eprintln!("brk: activity threshold reached, starting {break_secs}s break");
            run_break(
                &conn,
                root,
                break_secs,
                &message_cmd,
                space_keycode,
                escape_keycode,
                escape_hint.as_deref(),
            )?;
            active_secs = 0;
            announced_idle = false;
        }
    }
}

fn lookup_keycode(conn: &RustConnection, keysym: u32) -> Result<Option<u8>, Box<dyn Error>> {
    let setup = conn.setup();
    let min_kc = setup.min_keycode;
    let max_kc = setup.max_keycode;
    let count = max_kc - min_kc + 1;
    let mapping = conn.get_keyboard_mapping(min_kc, count)?.reply()?;
    let stride = mapping.keysyms_per_keycode as usize;
    if stride == 0 {
        return Ok(None);
    }
    for i in 0..count as usize {
        if mapping.keysyms.get(i * stride).copied() == Some(keysym) {
            return Ok(Some(min_kc + i as u8));
        }
    }
    Ok(None)
}

fn run_break(
    conn: &RustConnection,
    root: u32,
    seconds: u32,
    message_cmd: &str,
    space_keycode: Option<u8>,
    escape_keycode: Option<u8>,
    escape_hint: Option<&str>,
) -> Result<(), Box<dyn Error>> {
    let pid = std::process::id();
    let fifo_path: PathBuf = format!("/tmp/brk-flash-{pid}").into();

    // Remove a stale FIFO from a prior crashed run, if any.
    let _ = fs::remove_file(&fifo_path);

    let cpath = CString::new(fifo_path.as_os_str().as_bytes())?;
    if unsafe { libc::mkfifo(cpath.as_ptr(), 0o600) } != 0 {
        return Err(format!("mkfifo({:?}) failed: {}", fifo_path, std::io::Error::last_os_error()).into());
    }

    let self_path = std::env::current_exe()?;
    let mut cmd = Command::new("xterm");
    cmd.args([
        "-fullscreen",
        "-fa", "Monospace",
        "-fs", "20",
        "+sb",
        "-bg", "black",
        "-fg", "white",
        "-T", "brk",
        "-e",
    ])
    .arg(&self_path)
    .arg("countdown")
    .arg("--fifo")
    .arg(&fifo_path)
    .arg("--seconds")
    .arg(seconds.to_string());
    if !message_cmd.trim().is_empty() {
        cmd.arg("--message-cmd").arg(message_cmd);
    }
    if let Some(hint) = escape_hint {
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

    let guard = grab::grab_all(conn, root)?;

    let deadline = Instant::now() + Duration::from_secs(u64::from(seconds));
    let mut fifo_writer: Option<fs::File> = open_fifo_write(&fifo_path);
    let mut last_flash = Instant::now() - Duration::from_secs(1);
    let mut last_refresh = Instant::now() - Duration::from_secs(1);

    let mut escaped = false;
    while Instant::now() < deadline {
        while let Some(ev) = conn.poll_for_event()? {
            // Fallback/escape key ends the break immediately.
            if let Event::KeyPress(kp) = &ev {
                if escape_keycode.is_some() && Some(kp.detail) == escape_keycode {
                    eprintln!("brk: escape key pressed, ending break early");
                    escaped = true;
                    break;
                }
            }

            let signal = classify_event(&ev, space_keycode);
            let Some(signal) = signal else { continue };

            let (last, byte, min_gap) = match signal {
                Signal::Refresh => (
                    &mut last_refresh,
                    b'R',
                    Duration::from_millis(500),
                ),
                Signal::Flash => (
                    &mut last_flash,
                    b'.',
                    Duration::from_millis(100),
                ),
            };
            if last.elapsed() < min_gap {
                continue;
            }

            if fifo_writer.is_none() {
                fifo_writer = open_fifo_write(&fifo_path);
            }
            let mut clear_writer = false;
            if let Some(w) = fifo_writer.as_mut() {
                if w.write_all(&[byte]).is_err() {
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
        sleep(Duration::from_millis(20));
    }

    drop(guard);
    let _ = xterm.kill();
    let _ = xterm.wait();
    let _ = fs::remove_file(&fifo_path);
    Ok(())
}

enum Signal {
    Refresh,
    Flash,
}

fn classify_event(ev: &Event, space_keycode: Option<u8>) -> Option<Signal> {
    match ev {
        Event::KeyPress(kp) => {
            if Some(kp.detail) == space_keycode {
                Some(Signal::Refresh)
            } else {
                Some(Signal::Flash)
            }
        }
        Event::ButtonPress(_) | Event::MotionNotify(_) => Some(Signal::Flash),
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
