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

pub fn run(args: &[String]) -> Result<(), Box<dyn Error>> {
    let mut idle_reset_secs: u32 = 300;
    let mut activity_secs: u32 = 1800;
    let mut break_secs: u32 = 300;
    let mut message_cmd: String = String::new();

    let mut i = 0;
    while i < args.len() {
        let flag = args[i].as_str();
        let val = args
            .get(i + 1)
            .ok_or_else(|| format!("flag {flag} needs a value"))?;
        match flag {
            "--idle-reset-secs" => idle_reset_secs = val.parse()?,
            "--activity-secs" => activity_secs = val.parse()?,
            "--break-secs" => break_secs = val.parse()?,
            "--message-cmd" => message_cmd = val.clone(),
            other => return Err(format!("unknown monitor flag: {other}").into()),
        }
        i += 2;
    }

    let (conn, screen_num) = x11rb::connect(None)?;
    let root = conn.setup().roots[screen_num].root;

    // Confirm XScreenSaver extension is present.
    let _ = conn.screensaver_query_version(1, 0)?.reply()?;

    let space_keycode = lookup_space_keycode(&conn)?;

    eprintln!(
        "dash monitor: idle-reset={idle_reset_secs}s activity={activity_secs}s break={break_secs}s"
    );

    let mut active_secs: u32 = 0;
    let mut announced_idle = false;
    loop {
        sleep(Duration::from_secs(1));
        let info = conn.screensaver_query_info(root)?.reply()?;
        let idle_ms = info.ms_since_user_input;

        if idle_ms >= u32::from(idle_reset_secs).saturating_mul(1000) {
            if active_secs != 0 && !announced_idle {
                eprintln!("dash: idle threshold reached, activity counter reset");
                announced_idle = true;
            }
            active_secs = 0;
        } else {
            active_secs += 1;
            announced_idle = false;
        }

        if active_secs >= activity_secs {
            eprintln!("dash: activity threshold reached, starting {break_secs}s break");
            run_break(&conn, root, break_secs, &message_cmd, space_keycode)?;
            active_secs = 0;
            announced_idle = false;
        }
    }
}

fn lookup_space_keycode(conn: &RustConnection) -> Result<Option<u8>, Box<dyn Error>> {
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
        if mapping.keysyms.get(i * stride).copied() == Some(XK_SPACE) {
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
) -> Result<(), Box<dyn Error>> {
    let pid = std::process::id();
    let fifo_path: PathBuf = format!("/tmp/dash-flash-{pid}").into();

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
        "-T", "dash-break",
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

    while Instant::now() < deadline {
        while let Some(ev) = conn.poll_for_event()? {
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
