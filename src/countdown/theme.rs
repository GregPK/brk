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

impl BreakTheme {
    pub fn from_env() -> Self {
        let no_color = std::env::var_os("NO_COLOR").is_some_and(|value| !value.is_empty());
        if no_color {
            Self::monochrome()
        } else {
            Self::default()
        }
    }

    fn monochrome() -> Self {
        Self {
            accent: Color::Reset,
            accent_muted: Color::Reset,
            text: Color::Reset,
            dim: Color::Reset,
            background: Color::Reset,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn monochrome_theme_emits_no_colors() {
        let theme = BreakTheme::monochrome();
        assert_eq!(theme.accent, Color::Reset);
        assert_eq!(theme.accent_muted, Color::Reset);
        assert_eq!(theme.text, Color::Reset);
        assert_eq!(theme.dim, Color::Reset);
        assert_eq!(theme.background, Color::Reset);
    }
}
