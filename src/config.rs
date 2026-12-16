use std::error::Error;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// Mirrors the monitor's command-line options. All fields are `Option` so an
/// unset value at one layer (file or CLI) lets a lower-priority layer or the
/// hardcoded default fill it in.
///
/// TOML keys are kebab-case to match the CLI flag names verbatim.
#[derive(Debug, Default, Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case", default, deny_unknown_fields)]
pub struct Config {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub idle_reset_secs: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub activity_secs: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub break_secs: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub condition_only: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message_cmd: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reduced_motion: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub escape_key: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub blackout: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub blackout_cmd: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub webhook_port: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub webhook_bind: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub webhooks: Option<Vec<Webhook>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub webhook_cmd: Option<String>,
}

/// One configured webhook entry: a payload that names and ends the condition,
/// plus a message shown as the suggested activity during that break.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Webhook {
    pub payload: String,
    pub message: String,
}

impl Config {
    /// Overlay `other` on top of `self`: where `other` has `Some`, it wins.
    pub fn merge(&mut self, other: Config) {
        if other.idle_reset_secs.is_some() {
            self.idle_reset_secs = other.idle_reset_secs;
        }
        if other.activity_secs.is_some() {
            self.activity_secs = other.activity_secs;
        }
        if other.break_secs.is_some() {
            self.break_secs = other.break_secs;
        }
        if other.condition_only.is_some() {
            self.condition_only = other.condition_only;
        }
        if other.message_cmd.is_some() {
            self.message_cmd = other.message_cmd;
        }
        if other.reduced_motion.is_some() {
            self.reduced_motion = other.reduced_motion;
        }
        if other.escape_key.is_some() {
            self.escape_key = other.escape_key;
        }
        if other.blackout.is_some() {
            self.blackout = other.blackout;
        }
        if other.blackout_cmd.is_some() {
            self.blackout_cmd = other.blackout_cmd;
        }
        if other.webhook_port.is_some() {
            self.webhook_port = other.webhook_port;
        }
        if other.webhook_bind.is_some() {
            self.webhook_bind = other.webhook_bind;
        }
        if other.webhooks.is_some() {
            self.webhooks = other.webhooks;
        }
        if other.webhook_cmd.is_some() {
            self.webhook_cmd = other.webhook_cmd;
        }
    }
}

/// `$XDG_CONFIG_HOME` if set and non-empty, else `$HOME/.config`, else `.config`.
pub fn xdg_config_home() -> PathBuf {
    if let Ok(dir) = std::env::var("XDG_CONFIG_HOME") {
        if !dir.is_empty() {
            return PathBuf::from(dir);
        }
    }
    if let Ok(home) = std::env::var("HOME") {
        return PathBuf::from(home).join(".config");
    }
    PathBuf::from(".config")
}

/// Default config path: `$XDG_CONFIG_HOME/brk/config.toml`.
pub fn default_config_path() -> PathBuf {
    xdg_config_home().join("brk").join("config.toml")
}

/// Resolves a user-provided `-c` / `--save-config` value. If it looks like a
/// path (absolute, contains a separator, or has an extension), use it as-is.
/// Otherwise treat it as a shorthand name → `$XDG_CONFIG_HOME/brk/<name>.toml`.
pub fn resolve_config_path(input: &str) -> PathBuf {
    resolve_config_path_in(input, &xdg_config_home())
}

fn resolve_config_path_in(input: &str, xdg_base: &Path) -> PathBuf {
    let p = Path::new(input);
    if p.is_absolute() || input.contains('/') || input.contains('\\') || p.extension().is_some() {
        PathBuf::from(input)
    } else {
        xdg_base.join("brk").join(format!("{input}.toml"))
    }
}

pub fn read_config(path: &Path, required: bool) -> Result<Option<String>, String> {
    match std::fs::read_to_string(path) {
        Ok(content) => Ok(Some(content)),
        Err(e) if !required && e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("failed to read config {}: {e}", path.display())),
    }
}

pub fn parse_config(path: &Path, content: &str) -> Result<Config, Box<dyn Error>> {
    toml::from_str(content)
        .map_err(|e| format!("failed to parse config {}:\n{e}", path.display()).into())
}

/// Writes `cfg` to `path` in TOML. Refuses to overwrite an existing file.
pub fn save_config(path: &Path, cfg: &Config) -> Result<(), Box<dyn Error>> {
    if path.exists() {
        return Err(format!("{} already exists; refusing to overwrite", path.display()).into());
    }
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("failed to create {}: {e}", parent.display()))?;
        }
    }
    let body =
        toml::to_string_pretty(cfg).map_err(|e| format!("failed to serialize config: {e}"))?;
    std::fs::write(path, body).map_err(|e| format!("failed to write {}: {e}", path.display()))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolve_shorthand_vs_path() {
        let base = PathBuf::from("/tmp/xdg");
        // Bareword → shorthand under brk/.
        assert_eq!(
            resolve_config_path_in("long-break", &base),
            PathBuf::from("/tmp/xdg/brk/long-break.toml")
        );
        // Absolute path → used verbatim.
        assert_eq!(
            resolve_config_path_in("/etc/brk.toml", &base),
            PathBuf::from("/etc/brk.toml")
        );
        // Relative with separator → used verbatim.
        assert_eq!(
            resolve_config_path_in("./local.toml", &base),
            PathBuf::from("./local.toml")
        );
        // Any extension → used verbatim.
        assert_eq!(
            resolve_config_path_in("foo.bar", &base),
            PathBuf::from("foo.bar")
        );
    }

    #[test]
    fn merge_other_wins_where_some() {
        let mut a = Config {
            break_secs: Some(300),
            activity_secs: Some(1800),
            ..Default::default()
        };
        let b = Config {
            break_secs: Some(600),
            condition_only: Some(true),
            reduced_motion: Some(true),
            ..Default::default()
        };
        a.merge(b);
        assert_eq!(a.break_secs, Some(600));
        assert_eq!(a.activity_secs, Some(1800));
        assert_eq!(a.condition_only, Some(true));
        assert_eq!(a.reduced_motion, Some(true));
    }

    #[test]
    fn roundtrip_kebab_case() {
        let cfg = Config {
            break_secs: Some(600),
            activity_secs: Some(1800),
            message_cmd: Some(
                r#"shuf -n 1 "$HOME/Obsidian/Fitness/Break Exercises.md""#.to_string(),
            ),
            blackout: Some(vec!["09:30-10:00".to_string(), "14:00-14:30".to_string()]),
            ..Default::default()
        };
        let s = toml::to_string_pretty(&cfg).unwrap();
        assert!(s.contains("break-secs = 600"), "got:\n{s}");
        assert!(s.contains("activity-secs = 1800"), "got:\n{s}");
        assert!(s.contains("message-cmd ="), "got:\n{s}");
        let parsed: Config = toml::from_str(&s).unwrap();
        assert_eq!(parsed, cfg);
    }

    #[test]
    fn unknown_keys_rejected() {
        let bad = "break-secs = 60\nnope = 1\n";
        assert!(toml::from_str::<Config>(bad).is_err());
    }

    #[test]
    fn empty_config_round_trips() {
        let cfg = Config::default();
        let s = toml::to_string_pretty(&cfg).unwrap();
        // No fields set → empty TOML.
        assert!(s.trim().is_empty(), "expected empty, got: {s:?}");
        let parsed: Config = toml::from_str(&s).unwrap();
        assert_eq!(parsed, cfg);
    }
}
