use std::error::Error;
use std::fs::{File, OpenOptions};
use std::io::{stdout, Read, Stdout, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::PathBuf;
use std::process::Command;
use std::thread::sleep;
use std::time::{Duration, Instant};

use crossterm::{
    cursor::{Hide, MoveTo, Show},
    execute, queue,
    style::{Color, Print, ResetColor, SetForegroundColor},
    terminal::{size as term_size, Clear, ClearType, EnterAlternateScreen, LeaveAlternateScreen},
};

const FLASH_DURATION: Duration = Duration::from_millis(1500);
const GLYPH_H: u16 = 5;
const GLYPH_W: u16 = 5;

pub fn run(args: &[String]) -> Result<(), Box<dyn Error>> {
    let mut fifo_path: Option<PathBuf> = None;
    let mut seconds: u32 = 0;
    let mut message_cmd: String = String::new();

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
            other => return Err(format!("unknown countdown flag: {other}").into()),
        }
        i += 2;
    }

    let fifo_path = fifo_path.ok_or("--fifo is required")?;

    let message = if message_cmd.trim().is_empty() {
        String::new()
    } else {
        capture_message(&message_cmd)
    };

    let mut fifo: File = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(&fifo_path)
        .map_err(|e| format!("failed to open FIFO {:?}: {}", fifo_path, e))?;

    let mut out = stdout();
    execute!(out, EnterAlternateScreen, Hide, Clear(ClearType::All))?;

    let start = Instant::now();
    let total = Duration::from_secs(u64::from(seconds));

    let mut last_secs: i64 = -1;
    let mut flash_until: Option<Instant> = None;
    let mut last_flash_drawn = false;
    let mut buf = [0u8; 256];

    loop {
        let elapsed = start.elapsed();
        if elapsed >= total {
            break;
        }
        let remaining = (total - elapsed).as_secs() as i64;

        let mut got_input = false;
        loop {
            match fifo.read(&mut buf) {
                Ok(0) => break,
                Ok(_) => got_input = true,
                Err(_) => break,
            }
        }
        if got_input {
            flash_until = Some(Instant::now() + FLASH_DURATION);
        }

        let flash_active = flash_until.is_some_and(|t| Instant::now() < t);
        let need_redraw = remaining != last_secs || flash_active != last_flash_drawn;

        if need_redraw {
            draw(&mut out, remaining as u32, flash_active, &message)?;
            last_secs = remaining;
            last_flash_drawn = flash_active;
        }

        sleep(Duration::from_millis(50));
    }

    execute!(out, ResetColor, Show, LeaveAlternateScreen)?;
    Ok(())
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

fn draw(out: &mut Stdout, remaining_secs: u32, flash: bool, message: &str) -> Result<(), Box<dyn Error>> {
    let (cols, rows) = term_size().unwrap_or((80, 24));

    let mm = remaining_secs / 60;
    let ss = remaining_secs % 60;
    let timer = format!("{:02}:{:02}", mm, ss);
    let timer_rows = render_big(&timer);

    let msg_lines: Vec<[String; 5]> = if message.is_empty() {
        Vec::new()
    } else {
        wrap_big(message, cols.saturating_sub(2))
    };

    // Layout heights: header(1) + gap(1) + timer(5) + (msg ? gap(2) + msg_h : 0)
    let msg_h = if msg_lines.is_empty() {
        0u16
    } else {
        (msg_lines.len() as u16) * GLYPH_H + ((msg_lines.len() as u16).saturating_sub(1))
    };
    let gap_above_msg: u16 = if msg_lines.is_empty() { 0 } else { 2 };
    let total_h = 1 + 1 + GLYPH_H + gap_above_msg + msg_h;
    let start_row = rows.saturating_sub(total_h) / 2;

    queue!(out, Clear(ClearType::All))?;

    let header = "BREAK — step away from the keyboard";
    let header_col = cols.saturating_sub(header.chars().count() as u16) / 2;
    queue!(
        out,
        SetForegroundColor(Color::DarkGrey),
        MoveTo(header_col, start_row),
        Print(header),
    )?;

    let timer_top = start_row + 2;
    let timer_w: u16 = timer_rows[0].chars().count() as u16;
    let timer_col = cols.saturating_sub(timer_w) / 2;
    queue!(out, SetForegroundColor(Color::Green))?;
    for (i, row) in timer_rows.iter().enumerate() {
        queue!(out, MoveTo(timer_col, timer_top + i as u16), Print(row))?;
    }

    if !msg_lines.is_empty() {
        queue!(out, SetForegroundColor(Color::Cyan))?;
        let mut cur_row = timer_top + GLYPH_H + 2;
        for line in &msg_lines {
            let line_w = line[0].chars().count() as u16;
            let line_col = cols.saturating_sub(line_w) / 2;
            for (i, row) in line.iter().enumerate() {
                queue!(out, MoveTo(line_col, cur_row + i as u16), Print(row))?;
            }
            cur_row += GLYPH_H + 1;
        }
    }

    if flash {
        let msg = "Input blocked — wait for the timer to finish.";
        let msg_col = cols.saturating_sub(msg.chars().count() as u16) / 2;
        let flash_row = rows.saturating_sub(2);
        queue!(
            out,
            SetForegroundColor(Color::Yellow),
            MoveTo(msg_col, flash_row),
            Print(msg),
        )?;
    }

    queue!(out, ResetColor)?;
    out.flush()?;
    Ok(())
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

    let per_char = GLYPH_W + 1; // glyph + spacing
    let line_width = |words: &[String]| -> u16 {
        if words.is_empty() {
            return 0;
        }
        let total_chars: usize = words.iter().map(|w| w.chars().count()).sum::<usize>()
            + words.len().saturating_sub(1); // single spaces between words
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
