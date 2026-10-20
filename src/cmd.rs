//! Thin helpers around `sh -c <cmd>` invocations.
//!
//! Three patterns repeated across the codebase before this module existed:
//! 1. Run a command and answer "did it succeed?" (blackout-cmd)
//! 2. Capture stdout on success, blank on failure (message-cmd)
//! 3. Capture stdout on success, error otherwise (webhook-cmd)
//!
//! All three live here so the `sh -c` invocation, error wording, and
//! UTF-8 handling are consistent.

use std::io;
use std::process::Command;

/// Runs `sh -c <cmd>` and returns whether it exited 0.
/// Spawn failure propagates as `Err(io::Error)` so callers can decide.
pub fn succeeded(cmd: &str) -> io::Result<bool> {
    Command::new("sh")
        .arg("-c")
        .arg(cmd)
        .status()
        .map(|s| s.success())
}

/// Runs `sh -c <cmd>`. On exit 0, returns stdout as a lossy UTF-8 string.
/// On any failure (spawn error or non-zero exit), returns an error string.
pub fn output(cmd: &str) -> Result<String, String> {
    let out = Command::new("sh")
        .arg("-c")
        .arg(cmd)
        .output()
        .map_err(|e| format!("spawn: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "exited {}",
            out.status
                .code()
                .map(|c| c.to_string())
                .unwrap_or_else(|| "?".into())
        ));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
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
