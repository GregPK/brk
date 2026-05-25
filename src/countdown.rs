use std::error::Error;
use std::fs::{File, OpenOptions};
use std::io::{stdout, Read, Stdout, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::PathBuf;
use std::thread::sleep;
use std::time::{Duration, Instant};

use crossterm::{
    cursor::{Hide, MoveTo, Show},
    execute, queue,
    style::{Color, Print, ResetColor, SetForegroundColor},
    terminal::{size as term_size, Clear, ClearType, EnterAlternateScreen, LeaveAlternateScreen},
};

// 5×5 block-style glyphs. Index 0–9 = digits, 10 = ':'.
const DIGITS: [[&str; 5]; 11] = [
    [" ███ ", "█   █", "█   █", "█   █", " ███ "], // 0
    ["  █  ", " ██  ", "  █  ", "  █  ", " ███ "], // 1
    [" ███ ", "█   █", "   █ ", "  █  ", "█████"], // 2
    [" ███ ", "█   █", "  ██ ", "█   █", " ███ "], // 3
    ["█   █", "█   █", "█████", "    █", "    █"], // 4
    ["█████", "█    ", "████ ", "    █", "████ "], // 5
    [" ███ ", "█    ", "████ ", "█   █", " ███ "], // 6
    ["█████", "    █", "   █ ", "  █  ", "  █  "], // 7
    [" ███ ", "█   █", " ███ ", "█   █", " ███ "], // 8
    [" ███ ", "█   █", " ████", "    █", " ███ "], // 9
    ["     ", "  █  ", "     ", "  █  ", "     "], // :
];

const FLASH_DURATION: Duration = Duration::from_millis(1500);

pub fn run(args: &[String]) -> Result<(), Box<dyn Error>> {
    let mut fifo_path: Option<PathBuf> = None;
    let mut seconds: u32 = 0;

    let mut i = 0;
    while i < args.len() {
        let flag = args[i].as_str();
        let val = args
            .get(i + 1)
            .ok_or_else(|| format!("flag {flag} needs a value"))?;
        match flag {
            "--fifo" => fifo_path = Some(val.into()),
            "--seconds" => seconds = val.parse()?,
            other => return Err(format!("unknown countdown flag: {other}").into()),
        }
        i += 2;
    }

    let fifo_path = fifo_path.ok_or("--fifo is required")?;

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

        // Drain FIFO (non-blocking). Any byte = "user tried to do something".
        let mut got_input = false;
        loop {
            match fifo.read(&mut buf) {
                Ok(0) => break,
                Ok(_) => {
                    got_input = true;
                }
                Err(_) => break, // WouldBlock or other transient
            }
        }
        if got_input {
            flash_until = Some(Instant::now() + FLASH_DURATION);
        }

        let flash_active = flash_until.is_some_and(|t| Instant::now() < t);
        let need_redraw = remaining != last_secs || flash_active != last_flash_drawn;

        if need_redraw {
            draw(&mut out, remaining as u32, flash_active)?;
            last_secs = remaining;
            last_flash_drawn = flash_active;
        }

        sleep(Duration::from_millis(50));
    }

    execute!(out, ResetColor, Show, LeaveAlternateScreen)?;
    Ok(())
}

fn draw(out: &mut Stdout, remaining_secs: u32, flash: bool) -> Result<(), Box<dyn Error>> {
    let (cols, rows) = term_size().unwrap_or((80, 24));
    let mm = remaining_secs / 60;
    let ss = remaining_secs % 60;
    let display = format!("{:02}:{:02}", mm, ss);

    let big = render_big(&display);
    let big_h: u16 = 5;
    let big_w: u16 = big[0].chars().count() as u16;

    let start_col = cols.saturating_sub(big_w) / 2;
    let start_row = rows.saturating_sub(big_h + 6) / 2;

    queue!(out, Clear(ClearType::All))?;

    let header = "BREAK — step away from the keyboard";
    let header_col = cols.saturating_sub(header.chars().count() as u16) / 2;
    queue!(
        out,
        SetForegroundColor(Color::DarkGrey),
        MoveTo(header_col, start_row.saturating_sub(2)),
        Print(header),
    )?;

    queue!(out, SetForegroundColor(Color::Green))?;
    for (i, row) in big.iter().enumerate() {
        queue!(out, MoveTo(start_col, start_row + i as u16), Print(row))?;
    }

    if flash {
        let msg = "Input blocked — wait for the timer to finish.";
        let msg_col = cols.saturating_sub(msg.chars().count() as u16) / 2;
        queue!(
            out,
            SetForegroundColor(Color::Yellow),
            MoveTo(msg_col, start_row + big_h + 2),
            Print(msg),
        )?;
    }

    queue!(out, ResetColor)?;
    out.flush()?;
    Ok(())
}

fn render_big(s: &str) -> [String; 5] {
    let mut rows: [String; 5] = Default::default();
    for (idx, ch) in s.chars().enumerate() {
        let glyph = match ch {
            '0' => &DIGITS[0],
            '1' => &DIGITS[1],
            '2' => &DIGITS[2],
            '3' => &DIGITS[3],
            '4' => &DIGITS[4],
            '5' => &DIGITS[5],
            '6' => &DIGITS[6],
            '7' => &DIGITS[7],
            '8' => &DIGITS[8],
            '9' => &DIGITS[9],
            ':' => &DIGITS[10],
            _ => continue,
        };
        for (i, line) in glyph.iter().enumerate() {
            rows[i].push_str(line);
            if idx + 1 < s.chars().count() {
                rows[i].push(' ');
            }
        }
    }
    rows
}
