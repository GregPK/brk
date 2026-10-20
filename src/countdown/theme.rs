use ratatui::style::Color;

#[derive(Debug, Clone, Copy)]
pub struct BreakTheme {
    pub accent: Color,
    pub accent_muted: Color,
    pub text: Color,
    pub dim: Color,
    pub background: Color,
}

impl Default for BreakTheme {
    fn default() -> Self {
        Self {
            accent: Color::LightGreen,
            accent_muted: Color::Green,
            text: Color::Gray,
            dim: Color::DarkGray,
            // The X11 launcher sets xterm's default background to literal
            // black. Reset preserves that value instead of selecting ANSI
            // palette slot 0, which users sometimes customize to gray.
            background: Color::Reset,
        }
    }
}
