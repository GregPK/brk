use std::time::Duration;

use ratatui::layout::{Alignment, Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Paragraph, Wrap};
use ratatui::Frame;

use super::animation::AmbientState;
use super::glyphs::{glyph, GLYPH_H};
use super::scene::{self, SceneDensity};
use super::state::BreakScreenState;
use super::theme::BreakTheme;

#[derive(Debug, Clone, Copy)]
enum Section {
    Timer { big: bool },
    TimerSubtext,
    Scene,
    Condition,
    Progress,
    Activity,
}

pub fn render_break_screen(
    frame: &mut Frame,
    state: &BreakScreenState,
    ambient: &AmbientState,
    theme: &BreakTheme,
) -> Option<Rect> {
    let area = frame.area();
    frame.render_widget(
        Block::default().style(Style::default().bg(theme.background)),
        area,
    );
    if area.width < 12 || area.height < 4 {
        render_tiny(frame, area, state, theme);
        return None;
    }

    let footer_height = if area.height >= 16 { 2 } else { 1 };
    let [header_area, body_area, footer_area] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Min(0),
        Constraint::Length(footer_height),
    ])
    .areas(area);

    render_header(frame, header_area, theme);
    render_footer(frame, footer_area, state, theme);

    let width = body_area.width.saturating_sub(2);
    let text_width = width.saturating_sub(4).max(1);
    let timer_big = state.timer.is_some() && width >= 31 && body_area.height >= GLYPH_H;
    let timer_height = if state.timer.is_some() {
        if timer_big {
            GLYPH_H
        } else {
            1
        }
    } else {
        0
    };
    let condition_height = state
        .condition
        .as_ref()
        .map(|line| wrapped_height(&line.text, text_width.saturating_sub(3)))
        .unwrap_or(0);
    let activity_height = state
        .activity
        .as_ref()
        .map(|line| wrapped_height(&line.text, text_width))
        .unwrap_or(0);
    let progress_height = u16::from(state.webhook_progress.is_some());

    let mut sections = Vec::new();
    if timer_height > 0 {
        sections.push((Section::Timer { big: timer_big }, timer_height));
    }

    let mandatory_height = timer_height + condition_height + progress_height + activity_height;
    let mandatory_count = usize::from(timer_height > 0)
        + usize::from(condition_height > 0)
        + usize::from(progress_height > 0)
        + usize::from(activity_height > 0);
    let show_subtext = timer_big
        && body_area.height
            >= mandatory_height
                .saturating_add(2)
                .saturating_add(mandatory_count as u16);
    if show_subtext {
        sections.push((Section::TimerSubtext, 2));
    }

    let fixed_height = mandatory_height + if show_subtext { 2 } else { 0 };
    let count_with_scene = mandatory_count + usize::from(show_subtext) + 1;
    let gap_height = count_with_scene.saturating_sub(1) as u16;
    let scene_budget = body_area
        .height
        .saturating_sub(fixed_height)
        .saturating_sub(gap_height);
    let density = SceneDensity::for_width(width);
    let scene_height = density.height().min(scene_budget);
    if scene_height >= 6 && width >= 32 {
        sections.push((Section::Scene, scene_height));
    }
    if condition_height > 0 {
        sections.push((Section::Condition, condition_height));
    }
    if progress_height > 0 {
        sections.push((Section::Progress, progress_height));
    }
    if activity_height > 0 {
        sections.push((Section::Activity, activity_height));
    }

    let gaps = sections.len().saturating_sub(1) as u16;
    let content_height = sections
        .iter()
        .map(|(_, height)| *height)
        .sum::<u16>()
        .saturating_add(gaps)
        .min(body_area.height);
    let mut y = body_area.y + body_area.height.saturating_sub(content_height) / 2;
    let content_x = body_area.x + 1;
    let mut activity_area = None;

    for (index, (section, requested_height)) in sections.iter().enumerate() {
        if y >= body_area.bottom() {
            break;
        }
        let height = (*requested_height).min(body_area.bottom() - y);
        let target = Rect::new(content_x, y, width, height);
        match section {
            Section::Timer { big } => render_timer(frame, target, state, theme, *big),
            Section::TimerSubtext => render_timer_subtext(frame, target, theme),
            Section::Scene => render_scene(frame, target, ambient, theme),
            Section::Condition => render_condition(frame, target, state, ambient, theme),
            Section::Progress => render_progress(frame, target, state, theme),
            Section::Activity => {
                render_activity(frame, target, state, theme);
                activity_area = Some(target);
            }
        }
        y = y.saturating_add(height);
        if index + 1 < sections.len() && y < body_area.bottom() {
            y += 1;
        }
    }

    activity_area
}

fn render_tiny(frame: &mut Frame, area: Rect, state: &BreakScreenState, theme: &BreakTheme) {
    let text = state
        .webhook_progress
        .map(|percent| format!("{percent}%"))
        .or_else(|| state.timer.map(format_duration))
        .or_else(|| {
            state
                .escape_key
                .as_ref()
                .map(|key| format!("{key} end break"))
        })
        .unwrap_or_else(|| "brk".to_string());
    frame.render_widget(
        Paragraph::new(text)
            .alignment(Alignment::Center)
            .style(Style::default().fg(theme.accent).bg(theme.background)),
        area,
    );
}

fn render_header(frame: &mut Frame, area: Rect, theme: &BreakTheme) {
    let left = Line::from(Span::styled(
        "brk",
        Style::default()
            .fg(theme.accent)
            .add_modifier(Modifier::BOLD),
    ));

    if area.width >= 62 {
        let [left_area, right_area] = Layout::horizontal([
            Constraint::Min(3),
            Constraint::Length("pause  breathe  return better".len() as u16),
        ])
        .areas(area);
        frame.render_widget(Paragraph::new(left), left_area);
        frame.render_widget(
            Paragraph::new("pause  breathe  return better")
                .alignment(Alignment::Right)
                .style(Style::default().fg(theme.dim)),
            right_area,
        );
    } else {
        frame.render_widget(Paragraph::new(left), area);
    }
}

fn render_timer(
    frame: &mut Frame,
    area: Rect,
    state: &BreakScreenState,
    theme: &BreakTheme,
    big: bool,
) {
    let Some(timer) = state.timer else { return };
    let timer = format_duration(timer);
    let text = if big {
        render_big(&timer).join("\n")
    } else {
        timer
    };
    frame.render_widget(
        Paragraph::new(text).alignment(Alignment::Center).style(
            Style::default()
                .fg(theme.accent)
                .bg(theme.background)
                .add_modifier(Modifier::BOLD),
        ),
        area,
    );
}

fn render_timer_subtext(frame: &mut Frame, area: Rect, theme: &BreakTheme) {
    frame.render_widget(
        Paragraph::new("A  S M A L L  B R E A K\nA  B R I G H T E R  Y O U")
            .alignment(Alignment::Center)
            .style(Style::default().fg(theme.dim).bg(theme.background)),
        area,
    );
}

fn render_scene(frame: &mut Frame, area: Rect, ambient: &AmbientState, theme: &BreakTheme) {
    let lines = scene::render_scene(area.width, area.height, ambient, theme);
    frame.render_widget(
        Paragraph::new(lines)
            .alignment(Alignment::Center)
            .style(Style::default().bg(theme.background)),
        area,
    );
}

fn render_condition(
    frame: &mut Frame,
    area: Rect,
    state: &BreakScreenState,
    ambient: &AmbientState,
    theme: &BreakTheme,
) {
    let Some(condition) = &state.condition else {
        return;
    };
    let mut spans = vec![
        Span::styled(ambient.spinner(), Style::default().fg(theme.accent)),
        Span::raw("  "),
    ];
    spans.extend(
        highlighted_line(
            &condition.text,
            condition.highlight.as_deref(),
            Style::default().fg(theme.text),
            Style::default()
                .fg(theme.accent)
                .add_modifier(Modifier::BOLD),
        )
        .spans,
    );
    frame.render_widget(
        Paragraph::new(Line::from(spans))
            .alignment(Alignment::Center)
            .wrap(Wrap { trim: true })
            .style(Style::default().bg(theme.background)),
        area,
    );
}

fn render_activity(frame: &mut Frame, area: Rect, state: &BreakScreenState, theme: &BreakTheme) {
    let Some(activity) = &state.activity else {
        return;
    };
    let line = highlighted_line(
        &activity.text,
        activity.highlight.as_deref(),
        Style::default().fg(theme.dim),
        Style::default().fg(theme.accent_muted),
    );
    frame.render_widget(
        Paragraph::new(line)
            .alignment(Alignment::Center)
            .wrap(Wrap { trim: true })
            .style(Style::default().bg(theme.background)),
        area,
    );
}

fn render_progress(frame: &mut Frame, area: Rect, state: &BreakScreenState, theme: &BreakTheme) {
    let Some(percent) = state.webhook_progress else {
        return;
    };
    let percent = percent.min(100);
    let label = format!("{percent}%");
    let bar_width = area.width.saturating_sub(label.len() as u16 + 3).min(40);
    let filled = usize::from(bar_width) * usize::from(percent) / 100;
    let empty = usize::from(bar_width).saturating_sub(filled);
    let mut spans = Vec::new();
    if bar_width >= 4 {
        spans.push(Span::styled(
            "█".repeat(filled),
            Style::default().fg(theme.accent),
        ));
        spans.push(Span::styled(
            "░".repeat(empty),
            Style::default().fg(theme.dim),
        ));
        spans.push(Span::raw("  "));
    }
    spans.push(Span::styled(
        label,
        Style::default()
            .fg(theme.accent)
            .add_modifier(Modifier::BOLD),
    ));
    frame.render_widget(
        Paragraph::new(Line::from(spans))
            .alignment(Alignment::Center)
            .style(Style::default().bg(theme.background)),
        area,
    );
}

fn render_footer(frame: &mut Frame, area: Rect, state: &BreakScreenState, theme: &BreakTheme) {
    let controls_y = if area.height > 1 {
        let rule = "─".repeat(usize::from(area.width));
        frame.render_widget(
            Paragraph::new(rule).style(Style::default().fg(theme.dim).bg(theme.background)),
            Rect::new(area.x, area.y, area.width, 1),
        );
        area.y + 1
    } else {
        area.y
    };
    let controls = Rect::new(area.x, controls_y, area.width, 1);
    let lock_text = if state.input_locked {
        "input locked"
    } else {
        "input available"
    };
    let lock_color = if state.flash { theme.accent } else { theme.dim };
    let key_text = state
        .escape_key
        .as_deref()
        .filter(|key| !key.trim().is_empty())
        .map(|key| format!("{key} end break"));

    if let Some(key_text) = key_text {
        if area.width >= (lock_text.len() + key_text.len() + 3) as u16 {
            let [left, right] = Layout::horizontal([
                Constraint::Length(lock_text.len() as u16),
                Constraint::Min(key_text.len() as u16),
            ])
            .areas(controls);
            frame.render_widget(
                Paragraph::new(lock_text).style(Style::default().fg(lock_color)),
                left,
            );
            let key = state.escape_key.as_deref().unwrap_or_default();
            frame.render_widget(
                Paragraph::new(Line::from(vec![
                    Span::styled(key, Style::default().fg(theme.accent)),
                    Span::styled(" end break", Style::default().fg(theme.dim)),
                ]))
                .alignment(Alignment::Right),
                right,
            );
        } else {
            frame.render_widget(
                Paragraph::new(key_text)
                    .alignment(Alignment::Center)
                    .style(Style::default().fg(theme.accent)),
                controls,
            );
        }
    } else {
        frame.render_widget(
            Paragraph::new(lock_text)
                .alignment(Alignment::Center)
                .style(Style::default().fg(lock_color)),
            controls,
        );
    }
}

pub fn format_duration(duration: Duration) -> String {
    let seconds = duration.as_secs();
    format!("{:02}:{:02}", seconds / 60, seconds % 60)
}

pub fn highlighted_line<'a>(
    full_text: &'a str,
    highlight: Option<&'a str>,
    normal_style: Style,
    highlight_style: Style,
) -> Line<'a> {
    let Some(highlight) = highlight.filter(|value| !value.is_empty()) else {
        return Line::from(Span::styled(full_text, normal_style));
    };
    let Some(start) = full_text.find(highlight) else {
        return Line::from(Span::styled(full_text, normal_style));
    };
    let end = start + highlight.len();
    Line::from(vec![
        Span::styled(&full_text[..start], normal_style),
        Span::styled(&full_text[start..end], highlight_style),
        Span::styled(&full_text[end..], normal_style),
    ])
}

fn wrapped_height(text: &str, width: u16) -> u16 {
    if text.is_empty() {
        return 0;
    }
    let width = usize::from(width.max(1));
    text.split('\n')
        .map(|paragraph| wrapped_paragraph_height(paragraph, width))
        .sum::<usize>()
        .try_into()
        .unwrap_or(u16::MAX)
}

fn wrapped_paragraph_height(text: &str, width: usize) -> usize {
    let mut completed_lines = 0usize;
    let mut current_width = 0usize;

    for word in text.split_whitespace() {
        let word_width = Line::from(word).width();
        if word_width <= width {
            let separator = usize::from(current_width > 0);
            if current_width + separator + word_width <= width {
                current_width += separator + word_width;
            } else {
                completed_lines += 1;
                current_width = word_width;
            }
            continue;
        }

        if current_width > 0 {
            completed_lines += 1;
            current_width = 0;
        }
        for character in word.chars() {
            let character_width = Line::from(character.to_string()).width();
            if character_width > width {
                if current_width > 0 {
                    completed_lines += 1;
                    current_width = 0;
                }
                completed_lines += 1;
            } else if current_width + character_width > width {
                completed_lines += 1;
                current_width = character_width;
            } else {
                current_width += character_width;
            }
        }
    }

    completed_lines + usize::from(current_width > 0 || text.trim().is_empty())
}

fn render_big(value: &str) -> [String; 5] {
    let mut rows: [String; 5] = Default::default();
    let chars: Vec<char> = value.chars().collect();
    for (index, character) in chars.iter().enumerate() {
        let glyph = glyph(*character).or_else(|| glyph(' ')).unwrap();
        for (row, part) in glyph.iter().enumerate() {
            rows[row].push_str(part);
            if index + 1 < chars.len() {
                rows[row].push(' ');
            }
        }
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::backend::TestBackend;
    use ratatui::Terminal;

    use crate::countdown::state::{ActivityLine, ConditionLine};

    fn test_state(timer: Option<Duration>, condition: bool, activity: bool) -> BreakScreenState {
        BreakScreenState {
            timer,
            condition: condition.then(|| ConditionLine::from_payload("go-outside").unwrap()),
            webhook_progress: None,
            activity: activity.then(|| ActivityLine::from_suggestion("Shoulder physio").unwrap()),
            reduced_motion: false,
            input_locked: true,
            escape_key: Some("F9".into()),
            flash: false,
        }
    }

    fn render_text(width: u16, height: u16, state: &BreakScreenState) -> String {
        let backend = TestBackend::new(width, height);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal
            .draw(|frame| {
                render_break_screen(
                    frame,
                    state,
                    &AmbientState::default(),
                    &BreakTheme::default(),
                );
            })
            .unwrap();
        terminal
            .backend()
            .buffer()
            .content()
            .iter()
            .map(|cell| cell.symbol())
            .collect::<String>()
    }

    #[test]
    fn formats_timer_boundaries() {
        assert_eq!(format_duration(Duration::from_secs(0)), "00:00");
        assert_eq!(format_duration(Duration::from_secs(41)), "00:41");
        assert_eq!(format_duration(Duration::from_secs(60)), "01:00");
        assert_eq!(format_duration(Duration::from_secs(3599)), "59:59");
    }

    #[test]
    fn highlight_splits_found_text() {
        let line = highlighted_line(
            "Break will end when you go outside.",
            Some("go outside"),
            Style::default(),
            Style::default().fg(ratatui::style::Color::LightGreen),
        );
        assert_eq!(line.spans.len(), 3);
        assert_eq!(line.spans[1].content, "go outside");
    }

    #[test]
    fn wrapped_height_counts_all_rows_for_long_words() {
        assert_eq!(wrapped_height("abcdefghijklmnopqrstuvwxyz", 8), 4);
        assert_eq!(wrapped_height("one two three four five six", 8), 4);
    }

    #[test]
    fn timer_only_mode_omits_condition_and_activity() {
        let screen = render_text(
            120,
            40,
            &test_state(Some(Duration::from_secs(41)), false, false),
        );
        assert!(screen.contains("brk"));
        assert!(!screen.contains("Break will end"));
        assert!(!screen.contains("Consider doing"));
    }

    #[test]
    fn condition_only_mode_has_no_big_timer() {
        let screen = render_text(120, 40, &test_state(None, true, true));
        assert!(screen.contains("Break will end when you go outside."));
        assert!(screen.contains("Consider doing: Shoulder physio"));
    }

    #[test]
    fn combined_mode_renders_all_content() {
        let screen = render_text(
            120,
            40,
            &test_state(Some(Duration::from_secs(41)), true, true),
        );
        assert!(screen.contains("Break will end when you go outside."));
        assert!(screen.contains("Shoulder physio"));
        assert!(screen.contains("F9"));
    }

    #[test]
    fn webhook_progress_renders_as_a_percentage() {
        let mut state = test_state(None, true, true);
        state.webhook_progress = Some(42);
        let screen = render_text(120, 40, &state);
        assert!(screen.contains("42%"));
        assert!(screen.contains('█'));
    }

    #[test]
    fn narrow_fallback_remains_readable() {
        let screen = render_text(
            38,
            16,
            &test_state(Some(Duration::from_secs(41)), true, true),
        );
        assert!(screen.contains("brk"));
        assert!(screen.contains("outside."));
        assert!(screen.contains("F9 end break"));
    }
}
