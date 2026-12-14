//! Nix code, with its comments, strings and keywords told apart.

use ratatui::style::Style;
use ratatui::text::{Line, Span};

use super::theme::Theme;

#[derive(Clone, Copy, PartialEq)]
enum In {
    Code,
    Comment,
    /// "…"
    String,
    /// ''…''
    Lines,
}

const WORDS: [&str; 13] = [
    "let", "in", "with", "if", "then", "else", "inherit", "rec", "import", "assert", "or", "true",
    "false",
];

pub fn paint(t: &Theme, text: &str) -> Vec<Line<'static>> {
    let mut state = In::Code;
    text.lines().map(|l| line(t, l, &mut state)).collect()
}

fn line(t: &Theme, text: &str, state: &mut In) -> Line<'static> {
    let mut spans: Vec<Span<'static>> = Vec::new();
    let style = |s: In| match s {
        In::Code => Style::default(),
        In::Comment => t.muted(),
        In::String | In::Lines => t.current(),
    };
    let mut push = |s: &str, style: Style| {
        // A tab is as wide as the terminal likes, and the rest are worse.
        let s: String = s
            .replace('\t', "  ")
            .chars()
            .filter(|c| !c.is_control())
            .collect();
        if !s.is_empty() {
            spans.push(Span::styled(s, style));
        }
    };
    let mut rest = text;
    while !rest.is_empty() {
        let len = match *state {
            In::Code => {
                if rest.starts_with('#') {
                    push(rest, t.muted());
                    break;
                }
                if rest.starts_with("/*") {
                    *state = In::Comment;
                    push("/*", t.muted());
                    rest = &rest[2..];
                    continue;
                }
                if rest.starts_with('"') {
                    *state = In::String;
                    push("\"", t.current());
                    rest = &rest[1..];
                    continue;
                }
                if rest.starts_with("''") {
                    *state = In::Lines;
                    push("''", t.current());
                    rest = &rest[2..];
                    continue;
                }
                let word = |c: char| c.is_alphanumeric() || "_-'.".contains(c);
                let first = rest.chars().next().unwrap_or(' ');
                let n = match word(first) {
                    true => rest.find(|c| !word(c)).unwrap_or(rest.len()),
                    false => first.len_utf8(),
                };
                let keyword = WORDS.contains(&&rest[..n]);
                push(
                    &rest[..n],
                    if keyword {
                        t.accent()
                    } else {
                        Style::default()
                    },
                );
                rest = &rest[n..];
                continue;
            }
            In::Comment => rest.find("*/").map(|i| i + 2),
            In::String => end_of_string(rest),
            In::Lines => end_of_lines(rest),
        };
        let was = *state;
        let n = match len {
            Some(n) => {
                *state = In::Code;
                n
            }
            None => rest.len(),
        };
        push(&rest[..n], style(was));
        rest = &rest[n..];
    }
    Line::from(spans)
}

/// Just past the quote that ends it, if it ends on this line.
fn end_of_string(s: &str) -> Option<usize> {
    let mut escaped = false;
    for (i, c) in s.char_indices() {
        match c {
            _ if escaped => escaped = false,
            '\\' => escaped = true,
            '"' => return Some(i + 1),
            _ => {}
        }
    }
    None
}

/// The same, where ''$, ''' and ''\\ stand for themselves.
fn end_of_lines(s: &str) -> Option<usize> {
    let mut from = 0;
    while let Some(i) = s[from..].find("''").map(|i| i + from) {
        match s[i + 2..].chars().next() {
            Some('$' | '\'') => from = i + 3,
            Some('\\') => {
                let escaped = s[i + 3..].chars().next().map_or(0, char::len_utf8);
                from = i + 3 + escaped;
            }
            _ => return Some(i + 2),
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(text: &str) -> Vec<(String, &'static str)> {
        let t = Theme::new(true, true);
        let all = paint(&t, text).into_iter().flat_map(|l| l.spans);
        let named = all.map(|s| {
            let k = match s.style {
                x if x == t.muted() => "comment",
                x if x == t.current() => "string",
                x if x == t.accent() => "word",
                _ => "code",
            };
            (s.content.to_string(), k)
        });
        // Next to each other, the same is one.
        let mut out: Vec<(String, &'static str)> = Vec::new();
        for (s, k) in named {
            match out.last_mut() {
                Some((o, kk)) if *kk == k => o.push_str(&s),
                _ => out.push((s, k)),
            }
        }
        out
    }

    #[test]
    fn code_is_told_apart() {
        let of = |text: &str, kind: &str| -> Vec<String> {
            let all = kinds(text).into_iter();
            all.filter(|(_, k)| *k == kind).map(|(s, _)| s).collect()
        };
        let code = "with pkgs; [ a.with \"x # \\\" y\" ] # end";
        assert_eq!(of(code, "word"), ["with"]);
        assert_eq!(of(code, "string"), ["\"x # \\\" y\""]);
        assert_eq!(of(code, "comment"), ["# end"]);
        // Over several lines.
        let code = "a = ''\n  it'''s ''${x} \"\n''; /* b\n c */ d";
        assert_eq!(of(code, "string"), ["''  it'''s ''${x} \"''"]);
        assert_eq!(of(code, "comment"), ["/* b c */"]);
        assert_eq!(of(code, "code").last().unwrap(), " d");
        // Nothing that could upset a terminal, and no panics.
        assert_eq!(kinds("\u{1b}[31m")[0].0, "[31m");
        for odd in ["''\\", "''\\é", "\"\\", "/*", "'''", "é''é"] {
            kinds(odd);
        }
        // An escaped character that takes more than a byte, then the end.
        let code = "''a ''\\é b'' c";
        assert_eq!(of(code, "string"), ["''a ''\\é b''"]);
    }
}
