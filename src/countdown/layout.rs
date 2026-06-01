//! Frame layout for the countdown UI: how the header, big-letter timer,
//! big-letter message, and flash row are positioned and rendered. The
//! glyph table lives in [`super::glyphs`]; this module just composes it.

use ratatui::layout::{Alignment, Constraint, Flex, Layout, Rect};
use ratatui::style::{Color, Style};
use ratatui::widgets::Paragraph;
use ratatui::Frame;

use super::glyphs::{glyph, GLYPH_H, GLYPH_W};

pub(super) fn draw_frame(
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
        let msg_total_h =
            msg_lines.len() as u16 * GLYPH_H + (msg_lines.len() as u16).saturating_sub(1);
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

/// Builds the 5-row big-letter representation of `s`. Characters without
/// a glyph render as a single space.
pub(super) fn render_big(s: &str) -> [String; 5] {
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

/// Word-wraps `text` into lines whose big-letter rendering fits within
/// `max_cols` terminal columns.
pub(super) fn wrap_big(text: &str, max_cols: u16) -> Vec<[String; 5]> {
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
