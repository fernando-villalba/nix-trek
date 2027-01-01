//! Colour for the text CLI: semantic tokens, never decoration. The same
//! tokens, and the same colours, as the TUI's theme.

use ratatui::style::Color;

#[derive(Debug, Clone, Copy)]
pub enum Token {
    /// Held by a root.
    Live,
    /// Held by two or more kinds of root.
    Shared,
    /// gc would delete it.
    Garbage,
    /// The running generation or system.
    Current,
    /// Something needs attention.
    Warn,
    /// Commands, hints, units.
    Muted,
    /// Section headings.
    Heading,
}

/// Without colour, what stands for kept, shared and garbage space, in the
/// app's map, its legend, its store bar, home's biggest paths and the
/// CLI's meter alike.
pub const FILLS: [&str; 3] = ["▓", "▒", "░"];

/// Without colour, the new part of a generation's bar: a hatch none of
/// `FILLS` is, so `▒` says only "shared".
pub const NEW_FILL: char = '▚';

#[derive(Debug, Clone, Copy)]
pub struct Painter {
    pub color: bool,
    /// 24-bit colour; otherwise the nearest of the 256-colour palette.
    pub truecolor: bool,
}

/// True when the terminal says it supports 24-bit colour.
pub fn truecolor() -> bool {
    // Or it showed it can, when asked (over ssh, COLORTERM is lost).
    matches!(
        std::env::var("COLORTERM").as_deref(),
        Ok("truecolor") | Ok("24bit")
    ) || crate::tui::theme::said().truecolor
}

impl Painter {
    pub fn paint(&self, t: Token, s: impl AsRef<str>) -> String {
        let s = s.as_ref();
        if !self.color {
            return s.to_string();
        }
        // The app's own colours, so the two faces can't drift apart.
        let theme = crate::tui::theme::chosen_theme(self.truecolor);
        let color = match t {
            Token::Heading => return format!("\x1b[1m{s}\x1b[0m"),
            Token::Live => theme.live,
            Token::Shared => theme.shared,
            Token::Garbage => theme.garbage,
            Token::Current => theme.current,
            Token::Warn => theme.warn,
            Token::Muted => theme.muted,
        };
        let code = match color {
            Color::Rgb(r, g, b) => format!("38;2;{r};{g};{b}"),
            Color::Indexed(i) => format!("38;5;{i}"),
            // The terminal's own (the `terminal` theme), in the codes
            // even a 16-colour console knows; its default is no colour.
            c => match crate::tui::ansi_number(c) {
                Some(n @ 0..8) => format!("{}", 30 + n),
                Some(n) => format!("{}", 90 + n - 8),
                None => return s.to_string(),
            },
        };
        format!("\x1b[{code}m{s}\x1b[0m")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The `terminal` theme's words are in the terminal's own colours, in
    /// the codes a 16-colour console knows too.
    #[test]
    fn the_terminals_own_colours_are_painted() {
        let p = crate::tui::theme::Palette::built_in("terminal").unwrap();
        let _held = crate::tui::theme::hold(p);
        let paint = Painter {
            color: true,
            truecolor: true,
        };
        assert_eq!(paint.paint(Token::Live, "kept"), "\x1b[32mkept\x1b[0m");
        assert_eq!(paint.paint(Token::Warn, "!"), "\x1b[91m!\x1b[0m");
        assert_eq!(paint.paint(Token::Muted, "m"), "\x1b[90mm\x1b[0m");
    }

    /// Each of the CLI's tokens is the app's colour of the same name, in
    /// true colour and in 256: a state looks the same in both faces.
    #[test]
    fn each_token_is_the_apps_colour_of_that_name() {
        for truecolor in [true, false] {
            let t = crate::tui::theme::Theme::new(true, truecolor);
            let p = Painter {
                color: true,
                truecolor,
            };
            for (token, colour) in [
                (Token::Live, t.live),
                (Token::Shared, t.shared),
                (Token::Garbage, t.garbage),
                (Token::Current, t.current),
                (Token::Warn, t.warn),
                (Token::Muted, t.muted),
            ] {
                let code = match colour {
                    Color::Rgb(r, g, b) => format!("38;2;{r};{g};{b}"),
                    Color::Indexed(i) => format!("38;5;{i}"),
                    c => panic!("{c:?}"),
                };
                assert_eq!(p.paint(token, "x"), format!("\x1b[{code}mx\x1b[0m"));
            }
        }
    }

    /// The CLI's colours are the app's: these are the exact bytes the text
    /// has always printed, so taking them from the theme changes nothing.
    #[test]
    fn the_text_paints_the_same_bytes_as_ever() {
        let want = [
            (Token::Heading, "\x1b[1mx\x1b[0m", "\x1b[1mx\x1b[0m"),
            (
                Token::Live,
                "\x1b[38;2;122;200;160mx\x1b[0m",
                "\x1b[38;5;115mx\x1b[0m",
            ),
            (
                Token::Shared,
                "\x1b[38;2;230;180;90mx\x1b[0m",
                "\x1b[38;5;179mx\x1b[0m",
            ),
            (
                Token::Garbage,
                "\x1b[38;2;220;110;110mx\x1b[0m",
                "\x1b[38;5;167mx\x1b[0m",
            ),
            (
                Token::Current,
                "\x1b[38;2;120;170;255mx\x1b[0m",
                "\x1b[38;5;111mx\x1b[0m",
            ),
            (
                Token::Warn,
                "\x1b[38;2;255;150;70mx\x1b[0m",
                "\x1b[38;5;208mx\x1b[0m",
            ),
            (
                Token::Muted,
                "\x1b[38;2;125;130;145mx\x1b[0m",
                "\x1b[38;5;245mx\x1b[0m",
            ),
        ];
        for (t, rgb, indexed) in want {
            for (truecolor, bytes) in [(true, rgb), (false, indexed)] {
                let p = Painter {
                    color: true,
                    truecolor,
                };
                assert_eq!(p.paint(t, "x"), bytes, "{t:?} {truecolor}");
            }
            let plain = Painter {
                color: false,
                truecolor: true,
            };
            assert_eq!(plain.paint(t, "x"), "x");
        }
    }
}
