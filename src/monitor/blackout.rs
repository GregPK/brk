//! Time-window blackouts: parse `HH:MM-HH:MM` strings, query local time,
//! and answer "is `now` in any of these windows?". Also the
//! `cmd_says_blackout` helper that consults `--blackout-cmd`.

use std::error::Error;

/// Parses a comma-separated list of `HH:MM-HH:MM` windows into
/// (start, end) pairs expressed as minutes since local midnight.
pub fn parse_blackout(spec: &str) -> Result<Vec<(u32, u32)>, Box<dyn Error>> {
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
pub fn parse_hhmm(s: &str) -> Result<u32, Box<dyn Error>> {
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
pub fn current_local_minutes() -> u32 {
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
pub fn cmd_says_blackout(blackout_cmd: &str) -> bool {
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
pub fn in_blackout(windows: &[(u32, u32)], now: u32) -> bool {
    windows.iter().any(|&(start, end)| {
        if start <= end {
            now >= start && now < end
        } else {
            now >= start || now < end
        }
    })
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
