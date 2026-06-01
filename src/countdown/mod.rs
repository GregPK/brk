//! Countdown: the in-xterm subprocess that draws the BREAK screen.
//!
//! Receives signals from the parent monitor over a FIFO (one byte per
//! event today, see [`crate::monitor::break_run`]). The renderer lives in
//! [`layout`]; the glyph table lives in [`glyphs`]; this file is the
//! event loop + terminal lifecycle.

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

use crate::ipc::MonitorEvent;

/// Command-line surface for `brk countdown`. Spawned by monitor inside
/// xterm; not a user-facing subcommand in practice.
#[derive(Args, Debug)]
#[command(rename_all = "kebab-case")]
pub struct CountdownCli {
    /// FIFO path the monitor writes signal bytes to.
    #[arg(long)]
    pub fifo: PathBuf,

    /// Countdown duration in seconds.
    #[arg(long)]
    pub seconds: u32,

    /// Shell command whose first stdout line is shown during the break.
    /// Re-run when SPACE is pressed.
    #[arg(long)]
    pub message_cmd: Option<String>,

    /// Static message text (webhook mode). Wins over --message-cmd.
    #[arg(long)]
    pub message_text: Option<String>,

    /// Name of the key that ends the break (purely for the flash text).
    #[arg(long)]
    pub escape_key: Option<String>,
}

mod glyphs;
mod layout;

const FLASH_DURATION: Duration = Duration::from_millis(1500);
const REFRESH_EFFECT_MS: u32 = 1200;

pub fn run(args: CountdownCli) -> Result<(), Box<dyn Error>> {
    let fifo_path = args.fifo;
    let seconds = args.seconds;
    let message_cmd = args.message_cmd.unwrap_or_default();
    let message_text = args.message_text;
    let escape_key = args.escape_key.unwrap_or_default();

    let flash_text = if escape_key.trim().is_empty() {
        "Input blocked — wait for the timer to finish.".to_string()
    } else {
        format!(
            "Input blocked — wait for the timer to finish.  ({} ends the break)",
            escape_key.trim()
        )
    };

    // Webhook mode passes the message directly via --message-text; that wins
    // over --message-cmd (and SPACE refresh is a no-op since there's no
    // command to re-run).
    let mut message = if let Some(t) = &message_text {
        t.clone()
    } else if message_cmd.trim().is_empty() {
        String::new()
    } else {
        capture_message(&message_cmd)
    };

    let mut fifo: File = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(&fifo_path)
        .map_err(|e| format!("failed to open FIFO {:?}: {}", fifo_path, e))?;

    // Terminal setup
    enable_raw_mode()?;
    {
        let mut stdout = std::io::stdout();
        execute!(stdout, EnterAlternateScreen, Hide)?;
    }
    let backend = CrosstermBackend::new(std::io::stdout());
    let mut terminal = Terminal::new(backend)?;

    let start = Instant::now();
    let total = Duration::from_secs(u64::from(seconds));

    let mut effects: EffectManager<()> = EffectManager::default();
    let mut last_frame = Instant::now();
    let mut animation_until: Option<Instant> = None;

    let mut last_secs: i64 = -1;
    let mut flash_until: Option<Instant> = None;
    let mut last_flash_drawn = false;
    let mut last_size: Option<(u16, u16)> = None;
    let mut buf = [0u8; 256];

    let result = (|| -> Result<(), Box<dyn Error>> {
        loop {
            let elapsed_total = start.elapsed();
            if elapsed_total >= total {
                break;
            }
            let remaining = (total - elapsed_total).as_secs() as i64;

            let mut got_flash = false;
            let mut got_refresh = false;
            loop {
                match fifo.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => {
                        for b in &buf[..n] {
                            match MonitorEvent::decode(*b) {
                                Some(MonitorEvent::RefreshMessage) => got_refresh = true,
                                Some(MonitorEvent::Flash) => got_flash = true,
                                // Unknown tag — treat as flash so it still
                                // surfaces something visible but doesn't
                                // misfire as a refresh.
                                None => got_flash = true,
                            }
                        }
                    }
                    Err(_) => break,
                }
            }
            if got_flash {
                flash_until = Some(Instant::now() + FLASH_DURATION);
            }
            // SPACE refresh re-runs --message-cmd; it's a no-op when the
            // message is static (webhook mode), since there's no command to
            // re-run.
            if got_refresh && message_text.is_none() && !message_cmd.trim().is_empty() {
                message = capture_message(&message_cmd);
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
                effects = EffectManager::default();
                effects.add_effect(fx::coalesce(REFRESH_EFFECT_MS).with_pattern(pattern));
                animation_until = Some(
                    Instant::now() + Duration::from_millis(u64::from(REFRESH_EFFECT_MS) + 100),
                );
                last_secs = -1;
            }

            let flash_active = flash_until.is_some_and(|t| Instant::now() < t);
            let animating = animation_until.is_some_and(|t| Instant::now() < t);

            // xterm starts at its initial geometry and resizes to fullscreen
            // a moment later; force a redraw whenever the size changes so the
            // first frame's small-area layout gets replaced once the WM
            // finishes resizing.
            let current_size = terminal_size().ok();
            let size_changed = current_size.is_some() && current_size != last_size;

            let need_redraw = animating
                || size_changed
                || remaining != last_secs
                || flash_active != last_flash_drawn;

            if need_redraw {
                let now = Instant::now();
                let delta = now - last_frame;
                last_frame = now;

                terminal.draw(|frame| {
                    let area = frame.area();
                    let msg_area = layout::draw_frame(
                        frame,
                        area,
                        remaining as u32,
                        flash_active,
                        &message,
                        &flash_text,
                    );
                    if let Some(target) = msg_area {
                        effects.process_effects(delta.into(), frame.buffer_mut(), target);
                    }
                })?;

                last_secs = remaining;
                last_flash_drawn = flash_active;
                last_size = current_size;
                if !animating {
                    animation_until = None;
                }
            }

            sleep(Duration::from_millis(50));
        }
        Ok(())
    })();

    // Restore terminal regardless of result.
    let _ = execute!(terminal.backend_mut(), LeaveAlternateScreen, Show);
    let _ = disable_raw_mode();

    result
}

fn capture_message(message_cmd: &str) -> String {
    crate::cmd::first_line_or_empty(message_cmd)
}
