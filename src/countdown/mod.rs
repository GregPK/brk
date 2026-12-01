//! Countdown: the in-xterm subprocess that draws the BREAK screen.
//!
//! Receives signals from the parent monitor over a FIFO (one byte per
//! event today, see [`crate::monitor::break_run`]). Rendering, scene data,
//! animation, and product state live in focused sibling modules; this file
//! owns the event loop and terminal lifecycle.

use std::error::Error;
use std::fs::{File, OpenOptions};
use std::io::Read;
use std::os::unix::fs::OpenOptionsExt;
use std::path::PathBuf;
use std::thread::sleep;
use std::time::{Duration, Instant};

use clap::Args;
use ratatui::backend::CrosstermBackend;
use ratatui::crossterm::cursor::{Hide, Show};
use ratatui::crossterm::execute;
use ratatui::crossterm::terminal::{
    disable_raw_mode, enable_raw_mode, size as terminal_size, EnterAlternateScreen,
    LeaveAlternateScreen,
};
use ratatui::Terminal;

use tachyonfx::pattern::WavePattern;
use tachyonfx::wave::{Oscillator, WaveLayer};
use tachyonfx::{fx, EffectManager};

use crate::ipc::{MonitorEvent, MonitorEventDecoder};

use animation::{update_ambient, AmbientState};
use render::render_break_screen;
use state::{ActivityLine, BreakScreenState, ConditionLine};
use theme::BreakTheme;

/// Command-line surface for `brk countdown`. Spawned by monitor inside
/// xterm; not a user-facing subcommand in practice.
#[derive(Args, Debug)]
#[command(rename_all = "kebab-case")]
pub struct CountdownCli {
    /// FIFO path the monitor writes signal bytes to.
    #[arg(long)]
    pub fifo: PathBuf,

    /// Countdown duration in seconds. Omitted for a condition-only break.
    #[arg(long)]
    pub seconds: Option<u32>,

    /// Shell command whose first stdout line becomes the suggested activity.
    /// Re-run when SPACE is pressed. Used when --activity-text is absent.
    #[arg(long)]
    pub message_cmd: Option<String>,

    /// Webhook payload, humanized into the break-ending condition.
    #[arg(long)]
    pub condition_payload: Option<String>,

    /// Static suggested activity paired with a webhook payload.
    #[arg(long)]
    pub activity_text: Option<String>,

    /// Name of the key that ends the break (purely for the flash text).
    #[arg(long)]
    pub escape_key: Option<String>,

    /// Disable ambient scene motion and slow the condition spinner.
    #[arg(long)]
    pub reduced_motion: bool,
}

mod animation;
mod glyphs;
mod render;
mod scene;
mod state;
mod theme;

const FLASH_DURATION: Duration = Duration::from_millis(1500);
const REFRESH_EFFECT_MS: u32 = 1200;
const AMBIENT_TICK: Duration = Duration::from_millis(200);

pub(crate) fn has_displayable_condition(payload: &str) -> bool {
    ConditionLine::from_payload(payload).is_some()
}

struct TerminalModeGuard;

impl TerminalModeGuard {
    fn enter() -> Result<Self, Box<dyn Error>> {
        enable_raw_mode()?;
        let mut stdout = std::io::stdout();
        if let Err(error) = execute!(stdout, EnterAlternateScreen, Hide) {
            let _ = disable_raw_mode();
            return Err(error.into());
        }
        Ok(Self)
    }
}

impl Drop for TerminalModeGuard {
    fn drop(&mut self) {
        let _ = execute!(std::io::stdout(), LeaveAlternateScreen, Show);
        let _ = disable_raw_mode();
    }
}

pub fn run(args: CountdownCli) -> Result<(), Box<dyn Error>> {
    let fifo_path = args.fifo;
    let message_cmd = args.message_cmd.unwrap_or_default();
    let total = args
        .seconds
        .map(|seconds| Duration::from_secs(u64::from(seconds)));
    let condition = args
        .condition_payload
        .as_deref()
        .and_then(ConditionLine::from_payload);
    if total.is_none() && condition.is_none() {
        return Err("countdown requires a timer or a non-empty break condition".into());
    }
    let static_activity = args.activity_text;
    let activity_is_static = static_activity
        .as_deref()
        .is_some_and(|activity| !activity.trim().is_empty());
    let activity = static_activity
        .as_deref()
        .and_then(ActivityLine::from_suggestion)
        .or_else(|| {
            if message_cmd.trim().is_empty() {
                None
            } else {
                ActivityLine::from_suggestion(&capture_message(&message_cmd))
            }
        });
    let mut state = BreakScreenState {
        timer: total,
        condition,
        webhook_progress: None,
        activity,
        reduced_motion: args.reduced_motion,
        input_locked: true,
        escape_key: args.escape_key.filter(|key| !key.trim().is_empty()),
        flash: false,
    };
    let theme = BreakTheme::from_env();
    let mut ambient = AmbientState::default();

    let mut fifo: File = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(&fifo_path)
        .map_err(|e| format!("failed to open FIFO {:?}: {}", fifo_path, e))?;

    let _terminal_mode = TerminalModeGuard::enter()?;
    let backend = CrosstermBackend::new(std::io::stdout());
    let mut terminal = Terminal::new(backend)?;

    let start = Instant::now();

    let mut effects: EffectManager<()> = EffectManager::default();
    let mut last_frame = Instant::now();
    let mut last_ambient_tick = Instant::now();
    let mut animation_until: Option<Instant> = None;

    let mut first_draw = true;
    let mut last_secs: Option<u64> = None;
    let mut flash_until: Option<Instant> = None;
    let mut last_flash_drawn = false;
    let mut last_size: Option<(u16, u16)> = None;
    let mut buf = [0u8; 256];
    let mut event_decoder = MonitorEventDecoder::default();

    let result = (|| -> Result<(), Box<dyn Error>> {
        loop {
            let elapsed_total = start.elapsed();
            if let Some(total) = total {
                if elapsed_total >= total {
                    break;
                }
                let remaining = total.saturating_sub(elapsed_total);
                let display_seconds = remaining
                    .as_secs()
                    .saturating_add(u64::from(remaining.subsec_nanos() > 0));
                state.timer = Some(Duration::from_secs(display_seconds));
            }
            let remaining = state.timer.map(|duration| duration.as_secs());

            let mut got_flash = false;
            let mut got_refresh = false;
            loop {
                match fifo.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => {
                        for b in &buf[..n] {
                            match event_decoder.decode(*b) {
                                Some(MonitorEvent::RefreshMessage) => got_refresh = true,
                                Some(MonitorEvent::Flash) => got_flash = true,
                                Some(MonitorEvent::Progress(percent)) => {
                                    if state.webhook_progress != Some(percent) {
                                        state.webhook_progress = Some(percent);
                                        first_draw = true;
                                    }
                                }
                                None => {}
                            }
                        }
                    }
                    Err(_) => break,
                }
            }
            if got_flash {
                flash_until = Some(Instant::now() + FLASH_DURATION);
            }
            // SPACE refreshes the optional suggested activity independently
            // of the webhook condition.
            if got_refresh && !activity_is_static && !message_cmd.trim().is_empty() {
                state.activity = ActivityLine::from_suggestion(&capture_message(&message_cmd));
                // Diagonal wave: kx=0.5 gives more visible bands across the
                // message width, ky=0.1 adds a slight diagonal tilt, kt=0.6
                // keeps the temporal sweep slow enough to read.
                let osc = Oscillator::sin(0.5, 0.1, 0.6);
                let layer = WaveLayer::new(osc);
                let pattern = WavePattern::new(layer)
                    .with_contrast(2)
                    .with_transition_width(0.08);
                // Reset the manager so a fast second press doesn't pile up
                // overlapping animations.
                if !state.reduced_motion {
                    effects = EffectManager::default();
                    effects.add_effect(fx::coalesce(REFRESH_EFFECT_MS).with_pattern(pattern));
                    animation_until = Some(
                        Instant::now() + Duration::from_millis(u64::from(REFRESH_EFFECT_MS) + 100),
                    );
                }
                first_draw = true;
            }

            let now = Instant::now();
            let flash_active = flash_until.is_some_and(|time| now < time);
            state.flash = flash_active;
            let animating = animation_until.is_some_and(|time| now < time);
            let ambient_due = now.duration_since(last_ambient_tick) >= AMBIENT_TICK;
            if ambient_due {
                update_ambient(&mut ambient, &state);
                last_ambient_tick = now;
            }

            // xterm starts at its initial geometry and resizes to fullscreen
            // a moment later; force a redraw whenever the size changes so the
            // first frame's small-area layout gets replaced once the WM
            // finishes resizing.
            let current_size = terminal_size().ok();
            let size_changed = current_size.is_some() && current_size != last_size;

            let need_redraw = first_draw
                || ambient_due
                || animating
                || size_changed
                || remaining != last_secs
                || flash_active != last_flash_drawn;

            if need_redraw {
                let delta = now - last_frame;
                last_frame = now;

                terminal.draw(|frame| {
                    let activity_area = render_break_screen(frame, &state, &ambient, &theme);
                    if let Some(target) = activity_area {
                        effects.process_effects(delta.into(), frame.buffer_mut(), target);
                    }
                })?;

                first_draw = false;
                last_secs = remaining;
                last_flash_drawn = flash_active;
                last_size = current_size;
                if !animating {
                    animation_until = None;
                }
            }

            sleep(Duration::from_millis(25));
        }
        Ok(())
    })();

    result
}

fn capture_message(message_cmd: &str) -> String {
    crate::cmd::first_line_or_empty(message_cmd)
}
