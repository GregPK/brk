//! Monitor: parses CLI, loads config, drives the idle/activity state
//! machine, and dispatches each break to [`break_run::run_break`].

use std::error::Error;
use std::thread::sleep;
use std::time::Duration;

use x11rb::connection::Connection;
use x11rb::protocol::screensaver::ConnectionExt as ScreensaverExt;

use crate::config::{self, Config, Webhook};
use crate::settings::Settings;
use crate::webhook;

pub mod blackout;
pub mod break_run;
pub mod keymap;

// Re-exports so `crate::monitor::parse_blackout` etc. keep working for
// callers that don't care which submodule the helper lives in.
pub use blackout::parse_blackout;
pub use keymap::keysym_for_key_name;

use break_run::{run_break, BreakContext};
use keymap::{lookup_keycode, XK_SPACE};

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
                let (p, m) = val
                    .split_once(':')
                    .ok_or_else(|| format!("--webhook needs 'payload:message', got: {val}"))?;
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

    // CLI overrides file values, then resolve to concrete values.
    let mut cfg = file_cfg;
    cfg.merge(cli_cfg);
    let settings = Settings::from_config(cfg)?;

    let (conn, screen_num) = x11rb::connect(None)?;
    let root = conn.setup().roots[screen_num].root;

    // Confirm XScreenSaver extension is present.
    let _ = conn.screensaver_query_version(1, 0)?.reply()?;

    let space_keycode = lookup_keycode(&conn, XK_SPACE)?;
    let escape_keycode = match settings.escape.keysym {
        Some(sym) => lookup_keycode(&conn, sym)?,
        None => None,
    };

    if !settings.blackout.windows.is_empty() {
        let windows: Vec<String> = settings
            .blackout
            .windows
            .iter()
            .map(|(s, e)| format!("{:02}:{:02}-{:02}:{:02}", s / 60, s % 60, e / 60, e % 60))
            .collect();
        eprintln!("brk monitor: blackout windows: {}", windows.join(", "));
    }

    let escape_label = if !settings.escape.is_enabled() {
        "disabled".to_string()
    } else if escape_keycode.is_some() {
        settings.escape.key_name.clone()
    } else {
        format!(
            "{} (not on this keymap — disabled)",
            settings.escape.key_name
        )
    };
    eprintln!(
        "brk monitor: idle-reset={}s activity={}s break={}s escape-key={escape_label}",
        settings.idle_reset_secs, settings.activity_secs, settings.break_secs
    );

    let escape_hint = escape_keycode
        .as_ref()
        .map(|_| settings.escape.key_name.clone());

    let mut active_secs: u32 = 0;
    let mut announced_idle = false;
    loop {
        sleep(Duration::from_secs(1));
        let info = conn.screensaver_query_info(root)?.reply()?;
        let idle_ms = info.ms_since_user_input;

        if idle_ms >= u32::from(settings.idle_reset_secs).saturating_mul(1000) {
            if active_secs != 0 && !announced_idle {
                eprintln!("brk: idle threshold reached, activity counter reset");
                announced_idle = true;
            }
            active_secs = 0;
        } else {
            active_secs += 1;
            announced_idle = false;
        }

        if active_secs >= settings.activity_secs {
            let by_window =
                blackout::in_blackout(&settings.blackout.windows, blackout::current_local_minutes());
            let by_cmd = !by_window && blackout::cmd_says_blackout(&settings.blackout.cmd);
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

            eprintln!(
                "brk: activity threshold reached, starting {}s break",
                settings.break_secs
            );
            run_break(BreakContext {
                conn: &conn,
                root,
                duration: Duration::from_secs(u64::from(settings.break_secs)),
                message_cmd: &settings.message_cmd,
                space_keycode,
                escape_keycode,
                escape_hint: escape_hint.as_deref(),
                webhook: selected.as_ref(),
                webhook_port: settings.webhook.port,
            })?;
            active_secs = 0;
            announced_idle = false;
        }
    }
}
