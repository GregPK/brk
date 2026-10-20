use ratatui::style::{Color, Style};
use ratatui::text::{Line, Span};

use super::animation::AmbientState;
use super::theme::BreakTheme;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SceneDensity {
    Full,
    Compact,
    Minimal,
}

impl SceneDensity {
    pub fn for_width(width: u16) -> Self {
        match width {
            100.. => Self::Full,
            70.. => Self::Compact,
            _ => Self::Minimal,
        }
    }

    pub const fn width(self) -> u16 {
        match self {
            Self::Full => 96,
            Self::Compact => 66,
            Self::Minimal => 44,
        }
    }

    pub const fn height(self) -> u16 {
        match self {
            Self::Full => 14,
            Self::Compact => 11,
            Self::Minimal => 8,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tone {
    Dim,
    Text,
    Accent,
    AccentMuted,
}

#[derive(Debug, Clone, Copy)]
struct Cell {
    symbol: char,
    tone: Tone,
}

impl Default for Cell {
    fn default() -> Self {
        Self {
            symbol: ' ',
            tone: Tone::Dim,
        }
    }
}

struct Canvas {
    width: usize,
    height: usize,
    cells: Vec<Cell>,
}

impl Canvas {
    fn new(width: usize, height: usize) -> Self {
        Self {
            width,
            height,
            cells: vec![Cell::default(); width * height],
        }
    }

    fn put(&mut self, x: isize, y: isize, symbol: char, tone: Tone) {
        if x < 0 || y < 0 {
            return;
        }
        let (x, y) = (x as usize, y as usize);
        if x < self.width && y < self.height {
            self.cells[y * self.width + x] = Cell { symbol, tone };
        }
    }

    fn horizontal(&mut self, y: usize, start: usize, end: usize, symbol: char, tone: Tone) {
        for x in start.min(self.width)..end.min(self.width) {
            self.put(x as isize, y as isize, symbol, tone);
        }
    }

    fn segment(&mut self, from: (usize, usize), to: (usize, usize), tone: Tone) {
        let (x0, y0) = (from.0 as isize, from.1 as isize);
        let (x1, y1) = (to.0 as isize, to.1 as isize);
        let steps = (x1 - x0).unsigned_abs().max((y1 - y0).unsigned_abs());
        if steps == 0 {
            return;
        }
        let mut previous = (x0, y0);
        for step in 0..=steps {
            let ratio = step as f32 / steps as f32;
            let current = (
                (x0 as f32 + (x1 - x0) as f32 * ratio).round() as isize,
                (y0 as f32 + (y1 - y0) as f32 * ratio).round() as isize,
            );
            let symbol = if current.1 == previous.1 {
                '─'
            } else if (current.0 - previous.0).signum() == (current.1 - previous.1).signum() {
                '\\'
            } else {
                '/'
            };
            self.put(current.0, current.1, symbol, tone);
            previous = current;
        }
    }

    fn into_lines(self, theme: &BreakTheme) -> Vec<Line<'static>> {
        self.cells
            .chunks(self.width)
            .map(|row| {
                let mut spans = Vec::new();
                let mut start = 0;
                while start < row.len() {
                    let tone = row[start].tone;
                    let mut end = start + 1;
                    while end < row.len() && row[end].tone == tone {
                        end += 1;
                    }
                    let text: String = row[start..end].iter().map(|cell| cell.symbol).collect();
                    spans.push(Span::styled(text, style_for(tone, theme)));
                    start = end;
                }
                Line::from(spans)
            })
            .collect()
    }
}

fn style_for(tone: Tone, theme: &BreakTheme) -> Style {
    let color: Color = match tone {
        Tone::Dim => theme.dim,
        Tone::Text => theme.text,
        Tone::Accent => theme.accent,
        Tone::AccentMuted => theme.accent_muted,
    };
    Style::default().fg(color).bg(theme.background)
}

pub fn render_scene(
    available_width: u16,
    available_height: u16,
    ambient: &AmbientState,
    theme: &BreakTheme,
) -> Vec<Line<'static>> {
    if available_width < 32 || available_height < 6 {
        return Vec::new();
    }

    let density = SceneDensity::for_width(available_width);
    let width = usize::from(density.width().min(available_width));
    let height = usize::from(density.height().min(available_height));
    let mut canvas = Canvas::new(width, height);
    let horizon = match density {
        SceneDensity::Full => 7.min(height - 1),
        SceneDensity::Compact => 6.min(height - 1),
        SceneDensity::Minimal => 4.min(height - 1),
    };
    let center = width / 2;

    draw_stars(&mut canvas, density, horizon, ambient.twinkle_phase);
    draw_coast(&mut canvas, density, horizon);
    draw_water(&mut canvas, horizon);
    draw_sun(&mut canvas, horizon, center, ambient.sun_pulse_phase);
    draw_reflection(&mut canvas, horizon, center, ambient.shimmer_phase);

    canvas.into_lines(theme)
}

fn draw_stars(canvas: &mut Canvas, density: SceneDensity, horizon: usize, phase: usize) {
    let stars: &[(usize, usize)] = match density {
        SceneDensity::Full => &[
            (10, 1),
            (22, 3),
            (31, 1),
            (40, 4),
            (59, 3),
            (72, 1),
            (85, 3),
            (91, 1),
        ],
        SceneDensity::Compact => &[(7, 1), (18, 3), (28, 1), (42, 3), (55, 1), (62, 3)],
        SceneDensity::Minimal => &[(7, 1), (18, 2), (33, 1)],
    };
    for (index, &(x, y)) in stars.iter().enumerate() {
        if y >= horizon || x >= canvas.width {
            continue;
        }
        let symbol = if index % 4 == phase { '+' } else { '·' };
        let tone = if symbol == '+' { Tone::Text } else { Tone::Dim };
        canvas.put(x as isize, y as isize, symbol, tone);
    }

    if density == SceneDensity::Full && horizon > 3 {
        canvas.put(67, 3, '^', Tone::Text);
        canvas.put(68, 3, '^', Tone::Text);
    }
}

fn draw_coast(canvas: &mut Canvas, density: SceneDensity, horizon: usize) {
    if density == SceneDensity::Minimal {
        canvas.segment((0, horizon - 2), (8, horizon), Tone::Text);
        canvas.segment(
            (canvas.width - 9, horizon),
            (canvas.width - 1, horizon - 2),
            Tone::Text,
        );
        return;
    }

    let left = [
        (0, horizon.saturating_sub(4)),
        (6, horizon.saturating_sub(4)),
        (11, horizon.saturating_sub(2)),
        (18, horizon.saturating_sub(1)),
        (25.min(canvas.width / 3), horizon),
    ];
    for points in left.windows(2) {
        canvas.segment(points[0], points[1], Tone::Text);
        let right_from = (canvas.width - 1 - points[0].0, points[0].1);
        let right_to = (canvas.width - 1 - points[1].0, points[1].1);
        canvas.segment(right_from, right_to, Tone::Text);
    }
}

fn draw_water(canvas: &mut Canvas, horizon: usize) {
    canvas.horizontal(horizon, 0, canvas.width, '─', Tone::Text);
    for y in (horizon + 1)..canvas.height {
        let offset = (y * 7) % 11;
        let mut x = offset;
        while x < canvas.width {
            let len = 2 + (x + y) % 5;
            canvas.horizontal(y, x, (x + len).min(canvas.width), '─', Tone::Dim);
            x += len + 6 + y % 3;
        }
    }
}

fn draw_sun(canvas: &mut Canvas, horizon: usize, center: usize, pulse: usize) {
    let rows = horizon.min(4);
    let tone = if pulse == 0 {
        Tone::Accent
    } else {
        Tone::AccentMuted
    };
    for row in 0..=rows {
        let y = horizon - row;
        let half_width = 4 + (rows - row) * 2;
        let start = center.saturating_sub(half_width);
        let end = (center + half_width + 1).min(canvas.width);
        canvas.horizontal(y, start, end, '━', tone);
    }
}

fn draw_reflection(canvas: &mut Canvas, horizon: usize, center: usize, phase: usize) {
    for (row, y) in ((horizon + 1)..canvas.height).enumerate() {
        let half_width = 10usize.saturating_sub(row * 2).max(2);
        let start = center.saturating_sub(half_width);
        let end = (center + half_width + 1).min(canvas.width);
        for x in start..end {
            let gap = (x + row * 2 + phase).is_multiple_of(6);
            if !gap {
                let tone = if (x + phase).is_multiple_of(4) {
                    Tone::Accent
                } else {
                    Tone::AccentMuted
                };
                canvas.put(x as isize, y as isize, '─', tone);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn density_breakpoints_match_the_layout_contract() {
        assert_eq!(SceneDensity::for_width(120), SceneDensity::Full);
        assert_eq!(SceneDensity::for_width(100), SceneDensity::Full);
        assert_eq!(SceneDensity::for_width(99), SceneDensity::Compact);
        assert_eq!(SceneDensity::for_width(70), SceneDensity::Compact);
        assert_eq!(SceneDensity::for_width(69), SceneDensity::Minimal);
    }

    #[test]
    fn scene_never_exceeds_available_size() {
        let lines = render_scene(38, 7, &AmbientState::default(), &BreakTheme::default());
        assert_eq!(lines.len(), 7);
        assert!(lines.iter().all(|line| line.width() <= 38));
    }
}
