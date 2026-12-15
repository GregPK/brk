//! Thin helpers around `sh -c <cmd>` invocations.
//!
//! Three patterns repeated across the codebase before this module existed:
//! 1. Run a command and answer "did it succeed?" (blackout-cmd)
//! 2. Capture stdout on success, blank on failure (message-cmd)
//! 3. Capture stdout on success, error otherwise (webhook-cmd)
//!
//! All three live here so the `sh -c` invocation, error wording, and
//! UTF-8 handling are consistent.

use std::io::{self, Read};
use std::os::fd::AsRawFd;
use std::os::unix::process::CommandExt;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::thread::sleep;
use std::time::{Duration, Instant};

const HOOK_TIMEOUT: Duration = Duration::from_secs(5);
const POLL_INTERVAL: Duration = Duration::from_millis(10);

fn run(cmd: &str, capture_stdout: bool, timeout: Duration) -> io::Result<(ExitStatus, Vec<u8>)> {
    let mut command = Command::new("sh");
    command.args(["-c", cmd]).process_group(0);
    if capture_stdout {
        command.stdout(Stdio::piped()).stderr(Stdio::null());
    }

    let mut child = command.spawn()?;
    let result = wait_for_hook(&mut child, Instant::now() + timeout);
    if result.is_err() {
        // The shell and its pipeline normally share the process group. Signal
        // them before reaping the shell, so its PID cannot be reused.
        unsafe { libc::kill(-(child.id() as libc::pid_t), libc::SIGKILL) };
        let _ = child.wait();
    }
    result
}

fn wait_for_hook(child: &mut Child, deadline: Instant) -> io::Result<(ExitStatus, Vec<u8>)> {
    let mut stdout = child.stdout.take();
    let mut output = Vec::new();
    let mut buffer = [0; 8192];
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(io::Error::new(io::ErrorKind::TimedOut, "command timed out"));
        }
        let wait = remaining.min(POLL_INTERVAL);
        if let Some(pipe) = &mut stdout {
            let mut fd = libc::pollfd {
                fd: pipe.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            };
            // This process owns the only reader, so a ready pipe can be
            // drained without blocking. Hangup also makes the read return.
            match unsafe { libc::poll(&mut fd, 1, wait.as_millis() as libc::c_int) } {
                0 => continue,
                -1 => {
                    let error = io::Error::last_os_error();
                    if error.kind() == io::ErrorKind::Interrupted {
                        continue;
                    }
                    return Err(error);
                }
                _ => match pipe.read(&mut buffer) {
                    Ok(0) => stdout = None,
                    Ok(n) => output.extend_from_slice(&buffer[..n]),
                    Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                    Err(error) => return Err(error),
                },
            }
        } else if let Some(status) = child.try_wait()? {
            return Ok((status, output));
        } else {
            sleep(wait);
        }
    }
}

/// Runs `sh -c <cmd>` and returns whether it exited 0.
/// A timeout or spawn failure propagates so callers can decide how to proceed.
pub fn succeeded(cmd: &str) -> io::Result<bool> {
    run(cmd, false, HOOK_TIMEOUT).map(|(status, _)| status.success())
}

/// Runs `sh -c <cmd>`. On exit 0, returns stdout as a lossy UTF-8 string.
/// Returns an error on timeout, spawn failure, or non-zero exit.
pub fn output(cmd: &str) -> Result<String, String> {
    let (status, stdout) = run(cmd, true, HOOK_TIMEOUT).map_err(|e| e.to_string())?;
    if !status.success() {
        return Err(format!(
            "exited {}",
            status
                .code()
                .map(|c| c.to_string())
                .unwrap_or_else(|| "?".into())
        ));
    }
    Ok(String::from_utf8_lossy(&stdout).into_owned())
}

/// Convenience wrapper: returns the first non-empty trimmed line of
/// `output(cmd)`, or empty string on any failure. Matches the
/// best-effort semantics that `--message-cmd` capture wants.
pub fn first_line_or_empty(cmd: &str) -> String {
    output(cmd)
        .ok()
        .and_then(|s| {
            s.lines()
                .find(|l| !l.trim().is_empty())
                .map(|l| l.trim().to_string())
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_out_hung_hook_without_capturing_output() {
        let error = run("sleep 30", false, Duration::from_millis(100)).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::TimedOut);
    }

    #[test]
    fn times_out_when_background_process_holds_stdout_open() {
        let start = Instant::now();
        let error = run("sleep 30 & exit 0", true, Duration::from_millis(100)).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::TimedOut);
        assert!(start.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn succeeded_returns_true_on_exit_zero() {
        assert!(succeeded("true").unwrap());
        assert!(succeeded("exit 0").unwrap());
    }

    #[test]
    fn succeeded_returns_false_on_exit_nonzero() {
        assert!(!succeeded("false").unwrap());
        assert!(!succeeded("exit 1").unwrap());
        assert!(!succeeded("exit 42").unwrap());
    }

    #[test]
    fn output_captures_stdout_on_success() {
        assert_eq!(output("printf hello").unwrap(), "hello");
        assert_eq!(output("echo line1\necho line2").unwrap(), "line1\nline2\n");
    }

    #[test]
    fn output_returns_err_on_nonzero_exit() {
        let err = output("exit 7").unwrap_err();
        assert!(err.contains("exited 7"));
    }

    #[test]
    fn first_line_or_empty_finds_first_non_blank() {
        assert_eq!(first_line_or_empty("printf 'hello\\nworld'"), "hello");
        assert_eq!(
            first_line_or_empty("printf '\\n\\n  trimmed  \\n'"),
            "trimmed"
        );
        assert_eq!(first_line_or_empty("exit 1"), "");
        assert_eq!(first_line_or_empty("printf ''"), "");
    }
}
