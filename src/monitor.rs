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

use crate::config::{self, Config, Webhook};
use crate::grab;
use crate::webhook;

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
    // Parse CLI args into a partial Config; --config-file / --save-config
    // are handled separately because they control file I/O, not behavior.
    let mut cli_cfg = Config::default();
    let mut config_arg: Option<String> = None;
    let mut save_arg: Option<String> = None;
    let mut blackout_strs: Vec<String> = Vec::new();
    let mut blackout_set = false;

    let mut i = 0;
    while i < args.len() {
        let flag = args[i].as_str();
        let val = args
            .get(i + 1)
            .ok_or_else(|| format!("flag {flag} needs a value"))?;
        match flag {
            "--config-file" | "-c" => config_arg = Some(val.clone()),
            "--save-config" => save_arg = Some(val.clone()),
            "--idle-reset-secs" => cli_cfg.idle_reset_secs = Some(val.parse()?),
            "--activity-secs" => cli_cfg.activity_secs = Some(val.parse()?),
            "--break-secs" => cli_cfg.break_secs = Some(val.parse()?),
            "--message-cmd" => cli_cfg.message_cmd = Some(val.clone()),
            "--escape-key" => cli_cfg.escape_key = Some(val.clone()),
            "--blackout" => {
                // Accept "HH:MM-HH:MM,HH:MM-HH:MM" within one flag, and accumulate
                // across repeated --blackout occurrences.
                for part in val.split(',').map(str::trim).filter(|s| !s.is_empty()) {
                    blackout_strs.push(part.to_string());
                }
                blackout_set = true;
            }
            "--blackout-cmd" => cli_cfg.blackout_cmd = Some(val.clone()),
            "--webhook" => {
                let (p, m) = val.split_once(':').ok_or_else(|| {
                    format!("--webhook needs 'payload:message', got: {val}")
                })?;
                let p = p.trim();
                if p.is_empty() {
                    return Err("--webhook: empty payload".into());
                }
                cli_cfg.webhooks.get_or_insert_with(Vec::new).push(Webhook {
                    payload: p.to_string(),
                    message: m.trim().to_string(),
                });
            }
            "--webhook-port" => cli_cfg.webhook_port = Some(val.parse()?),
            "--webhook-cmd" => cli_cfg.webhook_cmd = Some(val.clone()),
            other => return Err(format!("unknown monitor flag: {other}").into()),
        }
        i += 2;
    }
    if blackout_set {
        cli_cfg.blackout = Some(blackout_strs);
    }

    // --save-config writes only what was set on the CLI, refusing to overwrite.
    if let Some(target) = save_arg {
        let path = config::resolve_config_path(&target);
        config::save_config(&path, &cli_cfg)?;
        eprintln!("brk: saved config to {}", path.display());
        return Ok(());
    }

    // Load config file: explicit -c is required; the default path is silently
    // skipped if absent. Either way, validate the file early.
    let file_cfg = if let Some(arg) = config_arg.as_deref() {
        let path = config::resolve_config_path(arg);
        let cfg = config::load_config(&path)?;
        eprintln!("brk: loaded config from {}", path.display());
        cfg
    } else {
        let path = config::default_config_path();
        if path.exists() {
            let cfg = config::load_config(&path)?;
            eprintln!("brk: loaded config from {}", path.display());
            cfg
        } else {
            Config::default()
        }
    };

    // CLI overrides file values.
    let mut cfg = file_cfg;
    cfg.merge(cli_cfg);

    // Resolve to concrete values, applying hardcoded defaults to anything
    // that's still None. idle-reset still inherits break length when unset.
    let break_secs = cfg.break_secs.unwrap_or(300);
    let activity_secs = cfg.activity_secs.unwrap_or(1800);
    let idle_reset_secs = cfg.idle_reset_secs.unwrap_or(break_secs);
    let message_cmd = cfg.message_cmd.unwrap_or_default();
    let escape_key = cfg.escape_key.unwrap_or_else(|| "F9".to_string());
    let blackout_cmd = cfg.blackout_cmd.unwrap_or_default();
    let webhooks_static: Vec<Webhook> = cfg.webhooks.unwrap_or_default();
    let webhook_port: u16 = cfg.webhook_port.unwrap_or(8765);
    let webhook_cmd: String = cfg.webhook_cmd.unwrap_or_default();

    // Each blackout string is a single HH:MM-HH:MM window (TOML array entries
    // are pre-split; the CLI parser already comma-split into individual strings).
    let blackout: Vec<(u32, u32)> = cfg
        .blackout
        .unwrap_or_default()
        .iter()
        .map(|s| parse_blackout(s))
        .collect::<Result<Vec<_>, _>>()?
        .into_iter()
        .flatten()
        .collect();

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

    if !blackout.is_empty() {
        let windows: Vec<String> = blackout
            .iter()
            .map(|(s, e)| format!("{:02}:{:02}-{:02}:{:02}", s / 60, s % 60, e / 60, e % 60))
            .collect();
        eprintln!("brk monitor: blackout windows: {}", windows.join(", "));
    }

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
            let by_window = in_blackout(&blackout, current_local_minutes());
            let by_cmd = !by_window && cmd_says_blackout(&blackout_cmd);
            if by_window || by_cmd {
                let reason = if by_window {
                    "time window"
                } else {
                    "--blackout-cmd returned non-zero"
                };
                eprintln!("brk: activity threshold reached, but in blackout ({reason}); skipping break");
                active_secs = 0;
                announced_idle = false;
                continue;
            }
            // Resolve the webhook candidates for THIS break: dynamic cmd
            // first (replaces static), else static config. Random selection
            // picks one entry; if the list is empty, no webhook for this break.
            let candidates: Vec<Webhook> = if !webhook_cmd.trim().is_empty() {
                match webhook::run_cmd(&webhook_cmd) {
                    Ok(list) if !list.is_empty() => list,
                    Ok(_) => {
                        eprintln!(
                            "brk: --webhook-cmd returned no usable webhooks; falling back to static list"
                        );
                        webhooks_static.clone()
                    }
                    Err(e) => {
                        eprintln!(
                            "brk: --webhook-cmd failed: {e}; falling back to static list"
                        );
                        webhooks_static.clone()
                    }
                }
            } else {
                webhooks_static.clone()
            };
            let selected = if candidates.is_empty() {
                None
            } else {
                Some(candidates[webhook::pick_index(candidates.len())].clone())
            };

            eprintln!("brk: activity threshold reached, starting {break_secs}s break");
            run_break(
                &conn,
                root,
                break_secs,
                &message_cmd,
                space_keycode,
                escape_keycode,
                escape_hint.as_deref(),
                selected.as_ref(),
                webhook_port,
            )?;
            active_secs = 0;
            announced_idle = false;
        }
    }
}

/// Parses a comma-separated list of `HH:MM-HH:MM` windows into
/// (start, end) pairs expressed as minutes since local midnight.
fn parse_blackout(spec: &str) -> Result<Vec<(u32, u32)>, Box<dyn Error>> {
    let mut out = Vec::new();
    for part in spec.split(',').map(str::trim).filter(|s| !s.is_empty()) {
        let (start, end) = part
            .split_once('-')
            .ok_or_else(|| format!("blackout window '{part}' must be HH:MM-HH:MM"))?;
        out.push((parse_hhmm(start.trim())?, parse_hhmm(end.trim())?));
    }
    Ok(out)
}

/// Parses `HH:MM` into minutes since midnight (0..=1439).
fn parse_hhmm(s: &str) -> Result<u32, Box<dyn Error>> {
    let (h, m) = s
        .split_once(':')
        .ok_or_else(|| format!("time '{s}' must be HH:MM"))?;
    let h: u32 = h.parse().map_err(|_| format!("bad hour in '{s}'"))?;
    let m: u32 = m.parse().map_err(|_| format!("bad minute in '{s}'"))?;
    if h > 23 || m > 59 {
        return Err(format!("time '{s}' out of range (00:00-23:59)").into());
    }
    Ok(h * 60 + m)
}

/// Current local wall-clock time as minutes since midnight, via libc so we
/// honor the system timezone without the `time` crate's offset caveats.
fn current_local_minutes() -> u32 {
    let mut now: libc::time_t = 0;
    unsafe { libc::time(&mut now) };
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    unsafe { libc::localtime_r(&now, &mut tm) };
    (tm.tm_hour as u32) * 60 + (tm.tm_min as u32)
}

/// Runs `cmd` via `sh -c` and returns true when the command exits non-zero
/// (the agreed "blackout" signal). Empty cmd means no check; spawn failure
/// is logged and treated as "no blackout" so a misconfigured command can't
/// silently suppress every break.
fn cmd_says_blackout(blackout_cmd: &str) -> bool {
    let trimmed = blackout_cmd.trim();
    if trimmed.is_empty() {
        return false;
    }
    match crate::cmd::succeeded(trimmed) {
        Ok(ok) => !ok, // exit 0 = OK to break = not blackout
        Err(e) => {
            eprintln!("brk: failed to run --blackout-cmd: {e}");
            false
        }
    }
}

/// True if `now` (minutes since midnight) falls in any window. Windows where
/// start > end are treated as crossing midnight (e.g. 23:30-00:15).
fn in_blackout(windows: &[(u32, u32)], now: u32) -> bool {
    windows.iter().any(|&(start, end)| {
        if start <= end {
            now >= start && now < end
        } else {
            now >= start || now < end
        }
    })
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
    webhook: Option<&Webhook>,
    webhook_port: u16,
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
    // Webhook mode supplies a static message; otherwise the existing
    // --message-cmd path runs in the countdown subprocess.
    if let Some(w) = webhook {
        cmd.arg("--message-text").arg(&w.message);
        if !message_cmd.trim().is_empty() {
            eprintln!(
                "brk: --message-cmd is set but webhook mode is active for this break; using webhook message instead"
            );
        }
    } else if !message_cmd.trim().is_empty() {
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

    // Spin up the webhook HTTP listener if a webhook was selected. Bind
    // failure is logged and the break falls back to timer-only.
    let (webhook_listener, webhook_rx) = if let Some(w) = webhook {
        match webhook::start_listener(webhook_port, w.payload.clone()) {
            Ok((listener, rx)) => {
                eprintln!(
                    "brk: listening for webhook '{}' on http://127.0.0.1:{}/",
                    w.payload, webhook_port
                );
                (Some(listener), Some(rx))
            }
            Err(e) => {
                eprintln!(
                    "brk: failed to start webhook listener on {webhook_port}: {e}; using timer only"
                );
                (None, None)
            }
        }
    } else {
        (None, None)
    };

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
        // Webhook completion: same exit gate as the escape key.
        if let Some(rx) = webhook_rx.as_ref() {
            if rx.try_recv().is_ok() {
                eprintln!("brk: webhook payload received, ending break early");
                break;
            }
        }
        sleep(Duration::from_millis(20));
    }

    drop(guard);
    if let Some(listener) = webhook_listener {
        listener.stop();
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_hhmm_ok() {
        assert_eq!(parse_hhmm("00:00").unwrap(), 0);
        assert_eq!(parse_hhmm("09:30").unwrap(), 570);
        assert_eq!(parse_hhmm("23:59").unwrap(), 1439);
    }

    #[test]
    fn parse_hhmm_rejects_bad_input() {
        assert!(parse_hhmm("24:00").is_err());
        assert!(parse_hhmm("10:60").is_err());
        assert!(parse_hhmm("9am").is_err());
        assert!(parse_hhmm("10").is_err());
    }

    #[test]
    fn parse_blackout_handles_list_and_whitespace() {
        let w = parse_blackout("09:30-10:00, 16:00-16:15").unwrap();
        assert_eq!(w, vec![(570, 600), (960, 975)]);
        assert!(parse_blackout("").unwrap().is_empty());
        assert!(parse_blackout("09:30").is_err());
    }

    #[test]
    fn in_blackout_normal_window() {
        let w = [(570, 600)]; // 09:30-10:00
        assert!(!in_blackout(&w, 569)); // 09:29
        assert!(in_blackout(&w, 570)); // 09:30 start is inclusive
        assert!(in_blackout(&w, 599)); // 09:59
        assert!(!in_blackout(&w, 600)); // 10:00 end is exclusive
    }

    #[test]
    fn in_blackout_crosses_midnight() {
        let w = [(1410, 15)]; // 23:30-00:15
        assert!(in_blackout(&w, 1410)); // 23:30
        assert!(in_blackout(&w, 1439)); // 23:59
        assert!(in_blackout(&w, 0)); // 00:00
        assert!(in_blackout(&w, 14)); // 00:14
        assert!(!in_blackout(&w, 15)); // 00:15 exclusive
        assert!(!in_blackout(&w, 700)); // mid-day
    }

    #[test]
    fn in_blackout_empty_never_matches() {
        assert!(!in_blackout(&[], 600));
    }

    #[test]
    fn cmd_blackout_empty_is_not_blackout() {
        assert!(!cmd_says_blackout(""));
        assert!(!cmd_says_blackout("   "));
    }

    #[test]
    fn cmd_blackout_zero_exit_is_not_blackout() {
        assert!(!cmd_says_blackout("true"));
        assert!(!cmd_says_blackout("exit 0"));
    }

    #[test]
    fn cmd_blackout_nonzero_exit_is_blackout() {
        assert!(cmd_says_blackout("false"));
        assert!(cmd_says_blackout("exit 1"));
        assert!(cmd_says_blackout("exit 42"));
    }
}
