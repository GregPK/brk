//! Fully-resolved monitor configuration.
//!
//! [`Config`] is the raw shape that lives on disk and on the CLI — every
//! field is `Option`. [`Settings`] is what the runtime actually uses: every
//! field has a concrete value, blackout strings are parsed into ranges, the
//! escape key is resolved to a keysym, and invalid input has already been
//! rejected.
//!
//! This is the seam the state machine talks to. Everything upstream
//! (CLI parsing, TOML loading, default-application) belongs in
//! [`Settings::from_config`]; everything downstream takes `&Settings` and
//! doesn't need to know how the values came to be.

use std::error::Error;

use crate::config::{Config, Webhook};

/// Default values used when neither the CLI nor the config file provided one.
pub mod defaults {
    pub const ACTIVITY_SECS: u32 = 1800;
    pub const BREAK_SECS: u32 = 300;
    pub const ESCAPE_KEY: &str = "F9";
    pub const WEBHOOK_PORT: u16 = 8765;
    pub const WEBHOOK_BIND: &str = "127.0.0.1";
}

#[derive(Debug, Clone)]
pub struct Settings {
    pub idle_reset_secs: u32,
    pub activity_secs: u32,
    pub break_secs: u32,
    /// Hide the timer when a usable webhook condition is active. Breaks with
    /// no webhook still use the configured duration as a safe fallback.
    pub condition_only: bool,
    /// Empty string means no suggested-activity command is configured.
    pub message_cmd: String,
    pub reduced_motion: bool,
    pub blackout: Blackout,
    pub webhook: WebhookSettings,
    pub escape: EscapeSetting,
}

#[derive(Debug, Clone, Default)]
pub struct Blackout {
    /// Parsed `(start_minutes, end_minutes)` windows in local time.
    pub windows: Vec<(u32, u32)>,
    /// Empty string means "no command configured".
    pub cmd: String,
}

impl Blackout {
    #[allow(dead_code)] // exercised by tests; useful for future status logging
    pub fn is_configured(&self) -> bool {
        !self.windows.is_empty() || !self.cmd.trim().is_empty()
    }
}

#[derive(Debug, Clone, Default)]
pub struct WebhookSettings {
    pub entries: Vec<Webhook>,
    /// Empty string means "no command configured".
    pub cmd: String,
    pub port: u16,
    pub bind: String,
}

impl WebhookSettings {
    #[allow(dead_code)] // exercised by tests; useful for future status logging
    pub fn is_configured(&self) -> bool {
        !self.entries.is_empty() || !self.cmd.trim().is_empty()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EscapeSetting {
    /// User-facing name (e.g. "F9"). Empty when disabled.
    pub key_name: String,
    /// X11 keysym, or `None` if disabled (user said "none" or unset).
    pub keysym: Option<u32>,
}

impl EscapeSetting {
    pub fn is_enabled(&self) -> bool {
        self.keysym.is_some()
    }
}

impl Settings {
    /// Resolve a merged [`Config`] into concrete values. Validates blackout
    /// time strings and the escape key name; missing fields fall back to
    /// [`defaults`].
    pub fn from_config(cfg: Config) -> Result<Self, Box<dyn Error>> {
        let break_secs = cfg.break_secs.unwrap_or(defaults::BREAK_SECS);
        let activity_secs = cfg.activity_secs.unwrap_or(defaults::ACTIVITY_SECS);
        // idle-reset still inherits break length when unset.
        let idle_reset_secs = cfg.idle_reset_secs.unwrap_or(break_secs);
        let condition_only = cfg.condition_only.unwrap_or(false);
        let message_cmd = cfg.message_cmd.unwrap_or_default();
        let reduced_motion = cfg.reduced_motion.unwrap_or(false);

        let escape = resolve_escape(
            cfg.escape_key
                .unwrap_or_else(|| defaults::ESCAPE_KEY.to_string()),
        )?;

        let blackout = Blackout {
            windows: parse_blackout_windows(&cfg.blackout.unwrap_or_default())?,
            cmd: cfg.blackout_cmd.unwrap_or_default(),
        };

        let webhook = WebhookSettings {
            entries: cfg.webhooks.unwrap_or_default(),
            cmd: cfg.webhook_cmd.unwrap_or_default(),
            port: cfg.webhook_port.unwrap_or(defaults::WEBHOOK_PORT),
            bind: cfg
                .webhook_bind
                .unwrap_or_else(|| defaults::WEBHOOK_BIND.to_string()),
        };

        Ok(Settings {
            idle_reset_secs,
            activity_secs,
            break_secs,
            condition_only,
            message_cmd,
            reduced_motion,
            blackout,
            webhook,
            escape,
        })
    }
}

/// Resolves an `--escape-key` value into the keysym we'll match against X
/// key events. `""`/`"none"` returns a disabled setting; an unknown name
/// errors out so the user gets immediate feedback.
fn resolve_escape(name: String) -> Result<EscapeSetting, Box<dyn Error>> {
    let trimmed = name.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("none") {
        return Ok(EscapeSetting {
            key_name: String::new(),
            keysym: None,
        });
    }
    let keysym = crate::monitor::keysym_for_key_name(trimmed).ok_or_else(|| {
        format!("unknown --escape-key '{trimmed}' (try F1-F12, Escape, Pause, …)")
    })?;
    Ok(EscapeSetting {
        key_name: trimmed.to_string(),
        keysym: Some(keysym),
    })
}

/// Parses every `HH:MM-HH:MM` window string into a `(start, end)` minute pair.
fn parse_blackout_windows(strs: &[String]) -> Result<Vec<(u32, u32)>, Box<dyn Error>> {
    let mut out = Vec::new();
    for s in strs {
        out.extend(crate::monitor::parse_blackout(s)?);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_applied_when_config_empty() {
        let s = Settings::from_config(Config::default()).unwrap();
        assert_eq!(s.activity_secs, defaults::ACTIVITY_SECS);
        assert_eq!(s.break_secs, defaults::BREAK_SECS);
        assert_eq!(s.idle_reset_secs, defaults::BREAK_SECS); // inherits break-secs
        assert!(!s.condition_only);
        assert!(!s.reduced_motion);
        assert_eq!(s.escape.key_name, defaults::ESCAPE_KEY);
        assert!(s.escape.is_enabled());
        assert_eq!(s.webhook.port, defaults::WEBHOOK_PORT);
        assert_eq!(s.webhook.bind, defaults::WEBHOOK_BIND);
        assert!(!s.blackout.is_configured());
        assert!(!s.webhook.is_configured());
    }

    #[test]
    fn idle_reset_inherits_break_secs() {
        let cfg = Config {
            break_secs: Some(60),
            ..Default::default()
        };
        let s = Settings::from_config(cfg).unwrap();
        assert_eq!(s.break_secs, 60);
        assert_eq!(s.idle_reset_secs, 60);
    }

    #[test]
    fn idle_reset_override_wins() {
        let cfg = Config {
            break_secs: Some(60),
            idle_reset_secs: Some(15),
            ..Default::default()
        };
        let s = Settings::from_config(cfg).unwrap();
        assert_eq!(s.idle_reset_secs, 15);
    }

    #[test]
    fn display_preferences_are_resolved() {
        let cfg = Config {
            condition_only: Some(true),
            reduced_motion: Some(true),
            ..Default::default()
        };
        let settings = Settings::from_config(cfg).unwrap();
        assert!(settings.condition_only);
        assert!(settings.reduced_motion);
    }

    #[test]
    fn escape_none_disables() {
        let cfg = Config {
            escape_key: Some("none".into()),
            ..Default::default()
        };
        let s = Settings::from_config(cfg).unwrap();
        assert!(!s.escape.is_enabled());
        assert_eq!(s.escape.key_name, "");
    }

    #[test]
    fn escape_unknown_errors() {
        let cfg = Config {
            escape_key: Some("Bogus".into()),
            ..Default::default()
        };
        assert!(Settings::from_config(cfg).is_err());
    }

    #[test]
    fn blackout_strings_parsed() {
        let cfg = Config {
            blackout: Some(vec!["09:30-10:00".into(), "14:00-14:30".into()]),
            ..Default::default()
        };
        let s = Settings::from_config(cfg).unwrap();
        assert_eq!(s.blackout.windows, vec![(570, 600), (840, 870)]);
        assert!(s.blackout.is_configured());
    }

    #[test]
    fn blackout_bad_window_errors() {
        let cfg = Config {
            blackout: Some(vec!["nope".into()]),
            ..Default::default()
        };
        assert!(Settings::from_config(cfg).is_err());
    }
}
