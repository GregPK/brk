//! Monitor: parses CLI, loads config, drives the idle/activity state
//! machine, and dispatches each break to [`break_run::run_break`].

use std::cell::RefCell;
use std::error::Error;
use std::path::Path;
use std::thread::sleep;
use std::time::Duration;

use clap::Args;

use crate::backend::{self, BreakSpec};
use crate::config::{self, Config, Webhook};
use crate::control;
use crate::settings::Settings;
use crate::status::{Publisher, Snapshot};
use crate::webhook;

pub mod blackout;
pub mod break_run;
pub mod keymap;
pub mod state;

// Re-exports so `crate::monitor::parse_blackout` etc. keep working for
// callers that don't care which submodule the helper lives in.
pub use blackout::parse_blackout;
pub use keymap::keysym_for_key_name;

use state::ActivityCounter;

/// Command-line surface for `brk monitor`. The Vec fields are repeatable
/// flags (e.g. `--webhook a:1 --webhook b:2`); empty Vec means "the user
/// didn't override the file's list".
#[derive(Args, Debug)]
#[command(rename_all = "kebab-case")]
pub struct MonitorCli {
    /// Load options from a TOML config file. Accepts a path or a bare name
    /// (resolved to $XDG_CONFIG_HOME/brk/<name>.toml).
    #[arg(long, short = 'c')]
    pub config_file: Option<String>,

    /// Write CLI-supplied options to a new TOML file and exit. Refuses to
    /// overwrite an existing file. Same shorthand rules as --config-file.
    #[arg(long)]
    pub save_config: Option<String>,

    /// Write the EFFECTIVE config (loaded file merged with CLI overrides)
    /// to a new TOML file and exit. Use this to snapshot the settings
    /// you're currently running with. Refuses to overwrite an existing
    /// file. Mutually exclusive with --save-config.
    #[arg(long, conflicts_with = "save_config")]
    pub save_config_snapshot: Option<String>,

    /// Inactivity (seconds) that resets the activity counter. Defaults to --break-secs.
    #[arg(long)]
    pub idle_reset_secs: Option<u32>,

    /// Continuous activity (seconds) before a break triggers. Default 1800.
    #[arg(long)]
    pub activity_secs: Option<u32>,

    /// Break duration in seconds. Default 300.
    #[arg(long)]
    pub break_secs: Option<u32>,

    /// For webhook breaks, wait for the condition without showing a timer.
    /// Falls back to the configured timer if no webhook can be used.
    #[arg(long, num_args = 0..=1, default_missing_value = "true")]
    pub condition_only: Option<bool>,

    /// Shell command whose first stdout line is shown as a suggested activity.
    #[arg(long)]
    pub message_cmd: Option<String>,

    /// Disable sunset shimmer, star twinkle, and sun pulsing.
    #[arg(long, num_args = 0..=1, default_missing_value = "true")]
    pub reduced_motion: Option<bool>,

    /// Key that ends a break early (e.g. F9). Pass "none" to disable.
    #[arg(long)]
    pub escape_key: Option<String>,

    /// HH:MM-HH:MM windows where breaks are suppressed. Repeatable; comma-separated
    /// values within one flag are also accepted.
    #[arg(long, value_delimiter = ',')]
    pub blackout: Vec<String>,

    /// Shell command run at each break decision; non-zero exit suppresses the break.
    #[arg(long)]
    pub blackout_cmd: Option<String>,

    /// Webhook entry as 'payload:message'. Repeatable; CLI replaces file's list.
    #[arg(long = "webhook", value_parser = parse_webhook_arg)]
    pub webhooks: Vec<Webhook>,

    /// Shell command emitting webhooks (one 'payload: message' per line on stdout).
    #[arg(long)]
    pub webhook_cmd: Option<String>,

    /// localhost port for the webhook HTTP listener. Default 8765.
    #[arg(long)]
    pub webhook_port: Option<u16>,

    /// IP address on which the webhook listener accepts connections.
    #[arg(long)]
    pub webhook_bind: Option<String>,
}

fn parse_webhook_arg(s: &str) -> Result<Webhook, String> {
    let (p, m) = s
        .split_once(':')
        .ok_or_else(|| format!("--webhook needs 'payload:message', got: {s}"))?;
    let p = p.trim();
    if p.is_empty() {
        return Err("--webhook: empty payload".into());
    }
    Ok(Webhook {
        payload: p.to_string(),
        message: m.trim().to_string(),
    })
}

/// What [`MonitorCli::into_partial`] hands back: the partial config plus
/// the three file-handling flags, separated so `run` can dispatch.
struct CliParts {
    cfg: Config,
    config_file: Option<String>,
    save_config: Option<String>,
    save_snapshot: Option<String>,
}

impl MonitorCli {
    fn into_partial(self) -> CliParts {
        let mut cfg = Config {
            idle_reset_secs: self.idle_reset_secs,
            activity_secs: self.activity_secs,
            break_secs: self.break_secs,
            condition_only: self.condition_only,
            message_cmd: self.message_cmd,
            reduced_motion: self.reduced_motion,
            escape_key: self.escape_key,
            blackout: None,
            blackout_cmd: self.blackout_cmd,
            webhook_port: self.webhook_port,
            webhook_bind: self.webhook_bind,
            webhooks: None,
            webhook_cmd: self.webhook_cmd,
        };
        if !self.blackout.is_empty() {
            cfg.blackout = Some(self.blackout);
        }
        if !self.webhooks.is_empty() {
            cfg.webhooks = Some(self.webhooks);
        }
        CliParts {
            cfg,
            config_file: self.config_file,
            save_config: self.save_config,
            save_snapshot: self.save_config_snapshot,
        }
    }
}

fn effective_config(
    path: &Path,
    contents: &Result<Option<String>, String>,
    cli: &Config,
) -> Result<Config, Box<dyn Error>> {
    let mut cfg = match contents.as_ref().map_err(String::as_str)?.as_deref() {
        Some(contents) => config::parse_config(path, contents)?,
        None => Config::default(),
    };
    cfg.merge(cli.clone());
    Ok(cfg)
}

pub fn run(args: MonitorCli) -> Result<(), Box<dyn Error>> {
    let parts = args.into_partial();

    // --save-config writes only what was set on the CLI, refusing to overwrite.
    // Doesn't load the file (it's a CLI-only snapshot).
    if let Some(target) = parts.save_config {
        let path = config::resolve_config_path(&target);
        config::save_config(&path, &parts.cfg)?;
        eprintln!("brk: saved config to {}", path.display());
        return Ok(());
    }

    let config_required = parts.config_file.is_some();
    let config_path = parts
        .config_file
        .as_deref()
        .map_or_else(config::default_config_path, config::resolve_config_path);
    let mut config_contents = config::read_config(&config_path, config_required);
    let cfg = effective_config(&config_path, &config_contents, &parts.cfg)?;
    if matches!(config_contents, Ok(Some(_))) {
        eprintln!("brk: loaded config from {}", config_path.display());
    }

    // --save-config-snapshot writes the merged effective config (file + CLI)
    // and exits. Refuses to overwrite, same as --save-config.
    if let Some(target) = parts.save_snapshot {
        let path = config::resolve_config_path(&target);
        config::save_config(&path, &cfg)?;
        eprintln!("brk: saved snapshot to {}", path.display());
        return Ok(());
    }

    // Resolve to concrete values for the runtime.
    let mut settings = Settings::from_config(cfg)?;

    let mut backend = backend::select(&settings)?;

    if !settings.blackout.windows.is_empty() {
        let windows: Vec<String> = settings
            .blackout
            .windows
            .iter()
            .map(|(s, e)| format!("{:02}:{:02}-{:02}:{:02}", s / 60, s % 60, e / 60, e % 60))
            .collect();
        eprintln!("brk monitor: blackout windows: {}", windows.join(", "));
    }

    eprintln!(
        "brk monitor: idle-reset={}s activity={}s break={}s mode={} motion={} escape-key={}",
        settings.idle_reset_secs,
        settings.activity_secs,
        settings.break_secs,
        if settings.condition_only {
            "condition-only when available"
        } else {
            "timer"
        },
        if settings.reduced_motion {
            "reduced"
        } else {
            "ambient"
        },
        backend.escape_label()
    );

    let mut counter = ActivityCounter::new();
    let status = Publisher::new()?;
    loop {
        sleep(Duration::from_secs(1));
        let manual_break = control::take_break_request()?;
        let contents = config::read_config(&config_path, config_required);
        if contents != config_contents {
            // Remember rejected edits too so an unchanged error isn't logged every tick.
            config_contents = contents;
            let reload = effective_config(&config_path, &config_contents, &parts.cfg)
                .and_then(Settings::from_config)
                .and_then(|next| {
                    // The backend caches the escape binding and Wayland idle threshold.
                    if next.escape != settings.escape
                        || next.idle_reset_secs != settings.idle_reset_secs
                    {
                        backend = backend::select(&next)?;
                    }
                    Ok(next)
                });
            match reload {
                Ok(next) => {
                    settings = next;
                    eprintln!("brk: reloaded configuration ({})", config_path.display());
                }
                Err(e) => eprintln!(
                    "brk: config reload failed, using previous settings ({})\n{e}",
                    config_path.display(),
                ),
            }
        }
        let idle_ms = backend.idle_ms()?;
        let tick = counter.tick(idle_ms, settings.idle_reset_secs);
        let snapshot = Snapshot::monitoring(
            counter.active_secs(),
            settings.activity_secs,
            idle_ms / 1000,
            settings.idle_reset_secs,
            settings.break_secs,
        );
        status.publish(&snapshot)?;
        if tick.log_idle_reset {
            eprintln!("brk: idle threshold reached, activity counter reset");
        }

        if manual_break || counter.should_break(settings.activity_secs) {
            let by_window = !manual_break
                && blackout::in_blackout(
                    &settings.blackout.windows,
                    blackout::current_local_minutes(),
                );
            let by_cmd =
                !manual_break && !by_window && blackout::cmd_says_blackout(&settings.blackout.cmd);
            if by_window || by_cmd {
                let reason = if by_window {
                    "time window"
                } else {
                    "--blackout-cmd returned non-zero"
                };
                eprintln!(
                    "brk: activity threshold reached, but in blackout ({reason}); skipping break"
                );
                counter.reset();
                status.publish(&Snapshot::monitoring(
                    0,
                    settings.activity_secs,
                    idle_ms / 1000,
                    settings.idle_reset_secs,
                    settings.break_secs,
                ))?;
                continue;
            }
            // Resolve the webhook candidates for THIS break: dynamic cmd
            // first (replaces static), else static config. Random selection
            // picks one entry; if the list is empty, no webhook for this break.
            let candidates: Vec<Webhook> = if !settings.webhook.cmd.trim().is_empty() {
                match webhook::run_cmd(&settings.webhook.cmd) {
                    Ok(list) if !list.is_empty() => list,
                    Ok(_) => {
                        eprintln!(
                            "brk: --webhook-cmd returned no usable webhooks; falling back to static list"
                        );
                        settings.webhook.entries.clone()
                    }
                    Err(e) => {
                        eprintln!("brk: --webhook-cmd failed: {e}; falling back to static list");
                        settings.webhook.entries.clone()
                    }
                }
            } else {
                settings.webhook.entries.clone()
            };
            let selected = if candidates.is_empty() {
                None
            } else {
                Some(candidates[webhook::pick_index(candidates.len())].clone())
            };
            let show_timer = should_show_timer(settings.condition_only, selected.as_ref());
            if settings.condition_only && show_timer {
                eprintln!(
                    "brk: condition-only requested but no displayable webhook condition is available; using the timer"
                );
            }

            if manual_break {
                eprintln!(
                    "brk: manual break requested, starting {}s break",
                    settings.break_secs
                );
            } else {
                eprintln!(
                    "brk: activity threshold reached, starting {}s break",
                    settings.break_secs
                );
            }
            let selected_message = selected.as_ref().map(|webhook| webhook.message.clone());
            let webhook_url = selected.as_ref().map(|_| {
                format!(
                    "http://{}:{}/",
                    settings.webhook.bind, settings.webhook.port
                )
            });
            let break_status = RefCell::new(None);
            let publish_break_status =
                |timer_active: bool, webhook_active: bool| -> Result<(), Box<dyn Error>> {
                    let snapshot = effective_break_snapshot(
                        &snapshot,
                        selected_message.as_ref(),
                        webhook_url.as_ref(),
                        timer_active,
                        webhook_active,
                    );
                    status.publish(&snapshot)?;
                    *break_status.borrow_mut() = Some(snapshot);
                    Ok(())
                };
            let publish_break_progress = |percent: u8| -> Result<(), Box<dyn Error>> {
                let mut status_snapshot = break_status.borrow_mut();
                let snapshot = status_snapshot
                    .as_mut()
                    .ok_or("received webhook progress before the break started")?;
                snapshot.update_webhook_progress(percent);
                status.publish(snapshot)
            };
            backend.run_break(&BreakSpec {
                duration: Duration::from_secs(u64::from(settings.break_secs)),
                show_timer,
                message_cmd: &settings.message_cmd,
                reduced_motion: settings.reduced_motion,
                webhook: selected.as_ref(),
                webhook_port: settings.webhook.port,
                webhook_bind: &settings.webhook.bind,
                on_started: &publish_break_status,
                on_progress: &publish_break_progress,
            })?;
            counter.reset();
            status.publish(&Snapshot::monitoring(
                0,
                settings.activity_secs,
                0,
                settings.idle_reset_secs,
                settings.break_secs,
            ))?;
        }
    }
}

fn effective_break_snapshot(
    monitoring_snapshot: &Snapshot,
    selected_message: Option<&String>,
    webhook_url: Option<&String>,
    timer_active: bool,
    webhook_active: bool,
) -> Snapshot {
    let mut snapshot = monitoring_snapshot.clone();
    snapshot.start_break(
        selected_message.filter(|_| webhook_active).cloned(),
        webhook_url.filter(|_| webhook_active).cloned(),
        timer_active,
    );
    snapshot
}

fn should_show_timer(condition_only: bool, webhook: Option<&Webhook>) -> bool {
    !condition_only
        || webhook
            .is_none_or(|webhook| !crate::countdown::has_displayable_condition(&webhook.payload))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn rereads_config_and_reapplies_cli_overrides() {
        let path =
            std::env::temp_dir().join(format!("brk-reload-test-{}.toml", std::process::id()));
        let cli = Config {
            activity_secs: Some(900),
            ..Config::default()
        };
        let load = |required| {
            let contents = config::read_config(&path, required);
            effective_config(&path, &contents, &cli).and_then(Settings::from_config)
        };

        assert!(load(true).is_err());
        assert_eq!(
            load(false).unwrap().break_secs,
            crate::settings::defaults::BREAK_SECS
        );

        fs::write(&path, "break-secs = 30\nactivity-secs = 180\n").unwrap();
        let initial = load(true).unwrap();
        fs::write(
            &path,
            "break-secs = 60\nactivity-secs = 360\nescape-key = 'none'\n",
        )
        .unwrap();
        let reloaded = load(true).unwrap();
        fs::write(&path, "break-secs = 'invalid'\n").unwrap();
        let malformed = load(true);
        fs::remove_file(&path).unwrap();

        assert_eq!(initial.break_secs, 30);
        assert_eq!(reloaded.break_secs, 60);
        assert_eq!(reloaded.idle_reset_secs, 60);
        assert_eq!(reloaded.activity_secs, 900);
        assert!(!reloaded.escape.is_enabled());
        assert!(malformed.is_err());
    }

    fn webhook(payload: &str) -> Webhook {
        Webhook {
            payload: payload.into(),
            message: "Shoulder physio".into(),
        }
    }

    #[test]
    fn condition_only_requires_a_displayable_payload() {
        let visible = webhook("go-outside");
        let blank = webhook("   ");
        let separators_only = webhook("_-_ ");
        assert!(!should_show_timer(true, Some(&visible)));
        assert!(should_show_timer(true, Some(&blank)));
        assert!(should_show_timer(true, Some(&separators_only)));
        assert!(should_show_timer(true, None));
        assert!(should_show_timer(false, Some(&visible)));
    }

    #[test]
    fn listener_failure_publishes_timer_fallback() {
        let monitoring = Snapshot::monitoring(10, 100, 0, 30, 60);
        let message = "Shoulder physio".to_string();
        let url = "http://127.0.0.1:8765/".to_string();
        let snapshot =
            effective_break_snapshot(&monitoring, Some(&message), Some(&url), true, false);

        assert!(snapshot.break_timer);
        assert_eq!(snapshot.phase, "break");
        assert_eq!(snapshot.message, None);
        assert_eq!(snapshot.webhook_url, None);
    }
}
