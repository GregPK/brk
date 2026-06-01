use std::error::Error;
use std::fs::{File, OpenOptions};
use std::io::Read;
use std::os::unix::fs::OpenOptionsExt;
use std::path::PathBuf;
use std::process::Command;
use std::thread::sleep;
use std::time::{Duration, Instant};

use ratatui::backend::CrosstermBackend;
use ratatui::crossterm::cursor::{Hide, Show};
use ratatui::crossterm::execute;
use ratatui::crossterm::terminal::{
    disable_raw_mode, enable_raw_mode, size as terminal_size, EnterAlternateScreen,
    LeaveAlternateScreen,
};
use ratatui::layout::{Alignment, Constraint, Flex, Layout, Rect};
use ratatui::style::{Color, Style};
use ratatui::widgets::Paragraph;
use ratatui::{Frame, Terminal};

use tachyonfx::pattern::WavePattern;
use tachyonfx::wave::{Oscillator, WaveLayer};
use tachyonfx::{fx, EffectManager};

const FLASH_DURATION: Duration = Duration::from_millis(1500);
const REFRESH_EFFECT_MS: u32 = 1200;
const GLYPH_H: u16 = 5;
const GLYPH_W: u16 = 5;

pub fn run(args: &[String]) -> Result<(), Box<dyn Error>> {
    let mut fifo_path: Option<PathBuf> = None;
    let mut seconds: u32 = 0;
    let mut message_cmd: String = String::new();
    let mut message_text: Option<String> = None;
    let mut escape_key: String = String::new();

    let mut i = 0;
    while i < args.len() {
        let flag = args[i].as_str();
        let val = args
            .get(i + 1)
            .ok_or_else(|| format!("flag {flag} needs a value"))?;
        match flag {
            "--fifo" => fifo_path = Some(val.into()),
            "--seconds" => seconds = val.parse()?,
            "--message-cmd" => message_cmd = val.clone(),
            "--message-text" => message_text = Some(val.clone()),
            "--escape-key" => escape_key = val.clone(),
            other => return Err(format!("unknown countdown flag: {other}").into()),
        }
        i += 2;
    }

    let fifo_path = fifo_path.ok_or("--fifo is required")?;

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
                            match *b {
                                b'R' => got_refresh = true,
                                _ => got_flash = true,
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
                    Instant::now()
                        + Duration::from_millis(u64::from(REFRESH_EFFECT_MS) + 100),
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
                    let msg_area = draw_frame(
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

fn draw_frame(
    frame: &mut Frame,
    area: Rect,
    remaining_secs: u32,
    flash: bool,
    message: &str,
    flash_text: &str,
) -> Option<Rect> {
    let cols = area.width;

    let timer_text = format!("{:02}:{:02}", remaining_secs / 60, remaining_secs % 60);
    let timer_rows = render_big(&timer_text);

    let msg_lines: Vec<[String; 5]> = if message.is_empty() {
        Vec::new()
    } else {
        wrap_big(message, cols.saturating_sub(2))
    };

    let [content_area, _gap, flash_area] = Layout::vertical([
        Constraint::Min(0),
        Constraint::Length(1),
        Constraint::Length(1),
    ])
    .areas(area);

    let mut constraints: Vec<Constraint> = vec![
        Constraint::Length(1),       // header
        Constraint::Length(1),       // gap
        Constraint::Length(GLYPH_H), // timer
    ];
    if !msg_lines.is_empty() {
        constraints.push(Constraint::Length(2)); // gap before message
        let msg_total_h = msg_lines.len() as u16 * GLYPH_H
            + (msg_lines.len() as u16).saturating_sub(1);
        constraints.push(Constraint::Length(msg_total_h));
    }
    let chunks = Layout::vertical(constraints)
        .flex(Flex::Center)
        .split(content_area);

    let header = Paragraph::new("BREAK — step away from the keyboard")
        .alignment(Alignment::Center)
        .style(Style::default().fg(Color::DarkGray));
    frame.render_widget(header, chunks[0]);

    let timer_text_joined: String = timer_rows.join("\n");
    let timer_para = Paragraph::new(timer_text_joined)
        .alignment(Alignment::Center)
        .style(Style::default().fg(Color::Green));
    frame.render_widget(timer_para, chunks[2]);

    let msg_area = if msg_lines.is_empty() {
        None
    } else {
        let target = chunks[4];
        let mut all_rows: Vec<String> = Vec::new();
        for (i, line) in msg_lines.iter().enumerate() {
            if i > 0 {
                all_rows.push(String::new());
            }
            for row in line {
                all_rows.push(row.clone());
            }
        }
        let msg_text = all_rows.join("\n");
        let msg_para = Paragraph::new(msg_text)
            .alignment(Alignment::Center)
            .style(Style::default().fg(Color::Cyan));
        frame.render_widget(msg_para, target);
        Some(target)
    };

    if flash {
        let flash_para = Paragraph::new(flash_text)
            .alignment(Alignment::Center)
            .style(Style::default().fg(Color::Yellow));
        frame.render_widget(flash_para, flash_area);
    }

    msg_area
}

fn capture_message(cmd: &str) -> String {
    let output = Command::new("sh").arg("-c").arg(cmd).output();
    let raw = match output {
        Ok(o) if o.status.success() => o.stdout,
        _ => return String::new(),
    };
    String::from_utf8_lossy(&raw)
        .lines()
        .find(|l| !l.trim().is_empty())
        .map(|l| l.trim().to_string())
        .unwrap_or_default()
}

fn render_big(s: &str) -> [String; 5] {
    let mut rows: [String; 5] = Default::default();
    let chars: Vec<char> = s.chars().collect();
    for (idx, ch) in chars.iter().enumerate() {
        let g = match glyph(*ch) {
            Some(g) => g,
            None => glyph(' ').unwrap(),
        };
        for (i, line) in g.iter().enumerate() {
            rows[i].push_str(line);
            if idx + 1 < chars.len() {
                rows[i].push(' ');
            }
        }
    }
    rows
}

fn wrap_big(text: &str, max_cols: u16) -> Vec<[String; 5]> {
    let mut lines: Vec<[String; 5]> = Vec::new();
    let mut current_words: Vec<String> = Vec::new();

    let per_char = GLYPH_W + 1;
    let line_width = |words: &[String]| -> u16 {
        if words.is_empty() {
            return 0;
        }
        let total_chars: usize = words.iter().map(|w| w.chars().count()).sum::<usize>()
            + words.len().saturating_sub(1);
        (total_chars as u16) * per_char
    };

    for word in text.split_whitespace() {
        let mut trial = current_words.clone();
        trial.push(word.to_string());
        if line_width(&trial) <= max_cols || current_words.is_empty() {
            current_words = trial;
        } else {
            lines.push(render_big(&current_words.join(" ")));
            current_words = vec![word.to_string()];
        }
    }
    if !current_words.is_empty() {
        lines.push(render_big(&current_words.join(" ")));
    }
    lines
}

fn glyph(c: char) -> Option<[&'static str; 5]> {
    let up = c.to_ascii_uppercase();
    Some(match up {
        '0' => [" ███ ", "█   █", "█   █", "█   █", " ███ "],
        '1' => ["  █  ", " ██  ", "  █  ", "  █  ", " ███ "],
        '2' => [" ███ ", "█   █", "   █ ", "  █  ", "█████"],
        '3' => [" ███ ", "█   █", "  ██ ", "█   █", " ███ "],
        '4' => ["█   █", "█   █", "█████", "    █", "    █"],
        '5' => ["█████", "█    ", "████ ", "    █", "████ "],
        '6' => [" ███ ", "█    ", "████ ", "█   █", " ███ "],
        '7' => ["█████", "    █", "   █ ", "  █  ", "  █  "],
        '8' => [" ███ ", "█   █", " ███ ", "█   █", " ███ "],
        '9' => [" ███ ", "█   █", " ████", "    █", " ███ "],
        ':' => ["     ", "  █  ", "     ", "  █  ", "     "],

        'A' => [" ███ ", "█   █", "█████", "█   █", "█   █"],
        'B' => ["████ ", "█   █", "████ ", "█   █", "████ "],
        'C' => [" ████", "█    ", "█    ", "█    ", " ████"],
        'D' => ["███  ", "█  █ ", "█   █", "█  █ ", "███  "],
        'E' => ["█████", "█    ", "███  ", "█    ", "█████"],
        'F' => ["█████", "█    ", "███  ", "█    ", "█    "],
        'G' => [" ████", "█    ", "█  ██", "█   █", " ████"],
        'H' => ["█   █", "█   █", "█████", "█   █", "█   █"],
        'I' => [" ███ ", "  █  ", "  █  ", "  █  ", " ███ "],
        'J' => ["  ███", "    █", "    █", "█   █", " ███ "],
        'K' => ["█   █", "█  █ ", "███  ", "█  █ ", "█   █"],
        'L' => ["█    ", "█    ", "█    ", "█    ", "█████"],
        'M' => ["█   █", "██ ██", "█ █ █", "█   █", "█   █"],
        'N' => ["█   █", "██  █", "█ █ █", "█  ██", "█   █"],
        'O' => [" ███ ", "█   █", "█   █", "█   █", " ███ "],
        'P' => ["████ ", "█   █", "████ ", "█    ", "█    "],
        'Q' => [" ███ ", "█   █", "█ █ █", "█  █ ", " ██ █"],
        'R' => ["████ ", "█   █", "████ ", "█  █ ", "█   █"],
        'S' => [" ████", "█    ", " ███ ", "    █", "████ "],
        'T' => ["█████", "  █  ", "  █  ", "  █  ", "  █  "],
        'U' => ["█   █", "█   █", "█   █", "█   █", " ███ "],
        'V' => ["█   █", "█   █", "█   █", " █ █ ", "  █  "],
        'W' => ["█   █", "█   █", "█ █ █", "██ ██", "█   █"],
        'X' => ["█   █", " █ █ ", "  █  ", " █ █ ", "█   █"],
        'Y' => ["█   █", " █ █ ", "  █  ", "  █  ", "  █  "],
        'Z' => ["█████", "   █ ", "  █  ", " █   ", "█████"],

        ' ' => ["     ", "     ", "     ", "     ", "     "],
        '.' => ["     ", "     ", "     ", "     ", "  █  "],
        ',' => ["     ", "     ", "     ", "  █  ", " █   "],
        '!' => ["  █  ", "  █  ", "  █  ", "     ", "  █  "],
        '?' => [" ███ ", "█   █", "   █ ", "     ", "  █  "],
        '-' => ["     ", "     ", " ███ ", "     ", "     "],
        '\'' => ["  █  ", "  █  ", "     ", "     ", "     "],
        '"' => [" █ █ ", " █ █ ", "     ", "     ", "     "],
        _ => return None,
    })
}
