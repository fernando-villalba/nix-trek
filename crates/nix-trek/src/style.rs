//! Colour for the text CLI: semantic tokens, never decoration. The same
//! tokens as the TUI's theme.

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

#[derive(Debug, Clone, Copy)]
pub struct Painter {
    pub color: bool,
    /// 24-bit colour; otherwise the nearest of the 256-colour palette.
    pub truecolor: bool,
}

/// True when the terminal says it supports 24-bit colour.
pub fn truecolor() -> bool {
    matches!(
        std::env::var("COLORTERM").as_deref(),
        Ok("truecolor") | Ok("24bit")
    )
}

impl Painter {
    pub fn paint(&self, t: Token, s: impl AsRef<str>) -> String {
        let s = s.as_ref();
        if !self.color {
            return s.to_string();
        }
        let code = match (t, self.truecolor) {
            (Token::Heading, _) => "1",
            (Token::Live, true) => "38;2;122;200;160",
            (Token::Shared, true) => "38;2;230;180;90",
            (Token::Garbage, true) => "38;2;220;110;110",
            (Token::Current, true) => "38;2;120;170;255",
            (Token::Warn, true) => "38;2;255;150;70",
            (Token::Muted, true) => "38;2;125;130;145",
            (Token::Live, false) => "38;5;115",
            (Token::Shared, false) => "38;5;179",
            (Token::Garbage, false) => "38;5;167",
            (Token::Current, false) => "38;5;111",
            (Token::Warn, false) => "38;5;208",
            (Token::Muted, false) => "38;5;245",
        };
        format!("\x1b[{code}m{s}\x1b[0m")
    }
}
