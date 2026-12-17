//! Semantic colour tokens. Colour encodes state, never decoration: kept,
//! shared, garbage, current and warning each have one colour; everything else
//! is text, muted text, or a border.

use ratatui::style::{Color, Modifier, Style};

#[derive(Debug, Clone, Copy)]
pub struct Theme {
    pub color: bool,
    pub live: Color,
    pub shared: Color,
    pub garbage: Color,
    pub current: Color,
    pub warn: Color,
    pub muted: Color,
    pub border: Color,
    pub accent: Color,
    pub select_bg: Color,
    /// Muted text on the selection: `muted` there would be the faintest
    /// text on screen, on the very row being looked at.
    pub select_muted: Color,
    pub text: Color,
    /// Text on an accent background.
    pub on_accent: Color,
}

impl Theme {
    pub fn new(color: bool, truecolor: bool) -> Theme {
        let c = |r, g, b, idx| {
            if truecolor {
                Color::Rgb(r, g, b)
            } else {
                Color::Indexed(idx)
            }
        };
        Theme {
            color,
            live: c(122, 200, 160, 115),
            shared: c(230, 180, 90, 179),
            garbage: c(220, 110, 110, 167),
            current: c(120, 170, 255, 111),
            // Orange: apart from shared's amber and garbage's red.
            warn: c(255, 150, 70, 208),
            muted: c(125, 130, 145, 245),
            border: c(72, 78, 94, 239),
            accent: c(190, 160, 255, 183),
            select_bg: c(58, 64, 86, 237),
            select_muted: c(170, 175, 190, 249),
            text: c(228, 231, 240, 255),
            on_accent: c(34, 30, 48, 235),
        }
    }

    fn fg(&self, c: Color) -> Style {
        if self.color {
            Style::new().fg(c)
        } else {
            Style::new()
        }
    }

    pub fn live(&self) -> Style {
        self.fg(self.live)
    }
    pub fn shared(&self) -> Style {
        self.fg(self.shared)
    }
    pub fn garbage(&self) -> Style {
        self.fg(self.garbage)
    }
    pub fn current(&self) -> Style {
        self.fg(self.current).add_modifier(Modifier::BOLD)
    }
    pub fn warn(&self) -> Style {
        self.fg(self.warn).add_modifier(Modifier::BOLD)
    }
    pub fn muted(&self) -> Style {
        if self.color {
            Style::new().fg(self.muted)
        } else {
            Style::new().add_modifier(Modifier::DIM)
        }
    }
    pub fn border(&self) -> Style {
        if self.color {
            Style::new().fg(self.border)
        } else {
            Style::new().add_modifier(Modifier::DIM)
        }
    }
    /// Plain text, in its own colour where there is colour.
    pub fn text(&self) -> Style {
        self.fg(self.text)
    }
    pub fn heading(&self) -> Style {
        // Its own colour: in a panel's title it would take the border's.
        self.fg(self.text).add_modifier(Modifier::BOLD)
    }
    /// The page you are on, in the header.
    pub fn pill(&self) -> Style {
        if self.color {
            Style::new()
                .fg(self.on_accent)
                .bg(self.accent)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::new().add_modifier(Modifier::REVERSED)
        }
    }
    pub fn accent(&self) -> Style {
        self.fg(self.accent).add_modifier(Modifier::BOLD)
    }
    pub fn selected(&self) -> Style {
        if self.color {
            Style::new().bg(self.select_bg).add_modifier(Modifier::BOLD)
        } else {
            Style::new().add_modifier(Modifier::REVERSED)
        }
    }

    /// A list's row as selected: its muted words lighter, to stay readable
    /// on the selection's background.
    pub fn select<'a>(&self, mut line: ratatui::text::Line<'a>) -> ratatui::text::Line<'a> {
        if self.color {
            for s in &mut line.spans {
                if s.style.fg == Some(self.muted) {
                    s.style.fg = Some(self.select_muted);
                }
            }
        }
        line.patch_style(self.selected())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::text::{Line, Span};

    #[test]
    fn the_text_and_the_app_warn_in_one_colour_of_its_own() {
        use crate::style::{Painter, Token};
        for truecolor in [true, false] {
            let t = Theme::new(true, truecolor);
            assert!(t.warn != t.shared && t.warn != t.garbage);
            let p = Painter {
                color: true,
                truecolor,
            };
            let code = match t.warn {
                Color::Rgb(r, g, b) => format!("38;2;{r};{g};{b}m"),
                Color::Indexed(i) => format!("38;5;{i}m"),
                c => panic!("{c:?}"),
            };
            assert!(p.paint(Token::Warn, "x").contains(&code), "{truecolor}");
        }
    }

    #[test]
    fn muted_words_on_the_selection_are_lighter() {
        let t = Theme::new(true, true);
        let line = Line::from(vec![Span::raw("git"), Span::styled("2.51", t.muted())]);
        let line = t.select(line);
        assert_eq!(line.spans[1].style.fg, Some(t.select_muted));
        assert_eq!(line.style.bg, Some(t.select_bg));
        // Without colour there is nothing to lighten.
        let t = Theme::new(false, false);
        let line = t.select(Line::from(Span::styled("2.51", t.muted())));
        assert!(line.style.add_modifier.contains(Modifier::REVERSED));
    }
}
