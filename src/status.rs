//! Runtime status publication and the `brk status` command.

use std::error::Error;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub struct Snapshot {
    pub pid: u32,
    pub phase: String,
    pub active_secs: u32,
    pub activity_secs: u32,
    pub idle_secs: u32,
    pub idle_reset_secs: u32,
    pub break_secs: u32,
    #[serde(default = "default_true")]
    pub break_timer: bool,
    pub break_started: Option<u64>,
    pub message: Option<String>,
    pub webhook_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub webhook_progress: Option<u8>,
    pub updated_at: u64,
}

impl Snapshot {
    pub fn monitoring(
        active_secs: u32,
        activity_secs: u32,
        idle_secs: u32,
        idle_reset_secs: u32,
        break_secs: u32,
    ) -> Self {
        Self {
            pid: std::process::id(),
            phase: if idle_secs >= idle_reset_secs {
                "idle".into()
            } else {
                "active".into()
            },
            active_secs,
            activity_secs,
            idle_secs,
            idle_reset_secs,
            break_secs,
            break_timer: true,
            break_started: None,
            message: None,
            webhook_url: None,
            webhook_progress: None,
            updated_at: now_secs(),
        }
    }

    pub fn start_break(
        &mut self,
        message: Option<String>,
        webhook_url: Option<String>,
        break_timer: bool,
    ) {
        self.phase = "break".into();
        self.break_started = Some(now_secs());
        self.message = message;
        self.webhook_url = webhook_url;
        self.webhook_progress = None;
        self.break_timer = break_timer;
        self.updated_at = now_secs();
    }

    pub fn update_webhook_progress(&mut self, percent: u8) {
        self.webhook_progress = Some(percent.min(100));
        self.updated_at = now_secs();
    }
}

pub struct Publisher {
    path: PathBuf,
    pid: u32,
}

impl Publisher {
    pub fn new() -> Result<Self, Box<dyn Error>> {
        let path = status_path();
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
            fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
        }
        Ok(Self {
            path,
            pid: std::process::id(),
        })
    }

    pub fn publish(&self, snapshot: &Snapshot) -> Result<(), Box<dyn Error>> {
        let body = toml::to_string(snapshot)?;
        let tmp = self.path.with_extension(format!("tmp-{}", self.pid));
        fs::write(&tmp, body)?;
        fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600))?;
        fs::rename(tmp, &self.path)?;
        Ok(())
    }
}

impl Drop for Publisher {
    fn drop(&mut self) {
        let owned = read_snapshot(&self.path)
            .map(|snapshot| snapshot.pid == self.pid)
            .unwrap_or(false);
        if owned {
            let _ = fs::remove_file(&self.path);
        }
    }
}

pub fn print() -> Result<(), Box<dyn Error>> {
    let snapshot = running_snapshot()?;

    println!("running: yes (pid {})", snapshot.pid);
    println!("state: {}", snapshot.phase);
    if snapshot.phase == "break" {
        if snapshot.break_timer {
            let elapsed =
                now_secs().saturating_sub(snapshot.break_started.unwrap_or(snapshot.updated_at));
            let remaining = u64::from(snapshot.break_secs).saturating_sub(elapsed);
            println!("break remaining: {}", format_duration(remaining));
        } else {
            println!("break remaining: waiting for condition");
        }
        if let Some(message) = snapshot.message.as_deref() {
            println!("message: {message}");
        }
        if let Some(url) = snapshot.webhook_url.as_deref() {
            println!("webhook: {url}");
        }
        if let Some(percent) = snapshot.webhook_progress {
            println!("webhook progress: {percent}%");
        }
    } else {
        let percent = if snapshot.activity_secs == 0 {
            100
        } else {
            snapshot.active_secs.saturating_mul(100) / snapshot.activity_secs
        };
        println!(
            "activity: {} / {} ({percent}%)",
            format_duration(u64::from(snapshot.active_secs)),
            format_duration(u64::from(snapshot.activity_secs)),
        );
        let remaining = snapshot.activity_secs.saturating_sub(snapshot.active_secs);
        println!("next break: {}", format_duration(u64::from(remaining)));
        println!(
            "idle: {} / {}",
            format_duration(u64::from(snapshot.idle_secs)),
            format_duration(u64::from(snapshot.idle_reset_secs)),
        );
    }
    Ok(())
}

pub(crate) fn running_snapshot() -> Result<Snapshot, Box<dyn Error>> {
    let path = status_path();
    let snapshot =
        read_snapshot(&path).map_err(|_| "monitor is not running (no readable runtime status)")?;
    if !process_exists(snapshot.pid) {
        return Err(format!(
            "monitor is not running (stale status for PID {})",
            snapshot.pid
        )
        .into());
    }
    Ok(snapshot)
}

pub(crate) fn runtime_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("XDG_RUNTIME_DIR").filter(|v| !v.is_empty()) {
        return PathBuf::from(dir).join("brk");
    }
    std::env::temp_dir().join(format!("brk-{}", unsafe { libc::geteuid() }))
}

fn status_path() -> PathBuf {
    runtime_dir().join("status.toml")
}

fn read_snapshot(path: &PathBuf) -> Result<Snapshot, Box<dyn Error>> {
    Ok(toml::from_str(&fs::read_to_string(path)?)?)
}

fn process_exists(pid: u32) -> bool {
    PathBuf::from(format!("/proc/{pid}")).exists()
}

const fn default_true() -> bool {
    true
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn format_duration(seconds: u64) -> String {
    let minutes = seconds / 60;
    let seconds = seconds % 60;
    if minutes == 0 {
        format!("{seconds}s")
    } else {
        format!("{minutes}m {seconds:02}s")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_durations() {
        assert_eq!(format_duration(9), "9s");
        assert_eq!(format_duration(65), "1m 05s");
    }

    #[test]
    fn snapshot_round_trips() {
        let snapshot = Snapshot::monitoring(20, 100, 2, 60, 30);
        let encoded = toml::to_string(&snapshot).unwrap();
        assert_eq!(toml::from_str::<Snapshot>(&encoded).unwrap(), snapshot);
    }

    #[test]
    fn old_snapshot_defaults_to_a_timed_break() {
        let encoded = r#"
pid = 1
phase = "break"
active-secs = 0
activity-secs = 100
idle-secs = 0
idle-reset-secs = 30
break-secs = 30
updated-at = 1
"#;
        let snapshot: Snapshot = toml::from_str(encoded).unwrap();
        assert!(snapshot.break_timer);
    }

    #[test]
    fn webhook_progress_updates_without_restarting_the_break() {
        let mut snapshot = Snapshot::monitoring(20, 100, 2, 60, 30);
        snapshot.start_break(
            Some("Hold position".into()),
            Some("http://127.0.0.1:8765/".into()),
            false,
        );
        let started = snapshot.break_started;

        snapshot.update_webhook_progress(42);

        assert_eq!(snapshot.webhook_progress, Some(42));
        assert_eq!(snapshot.break_started, started);
        let encoded = toml::to_string(&snapshot).unwrap();
        assert!(encoded.contains("webhook-progress = 42"));
    }
}
