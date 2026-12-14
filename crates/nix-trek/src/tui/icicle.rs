//! What a path brings in, drawn as an icicle: the path across the top,
//! and under each block the paths only it leads to, each as wide as what
//! it brings in. Where the treemap says what is big, this says why: gtk4
//! is under ghostty because nothing else needs it.

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use trek_core::explore::Brings;
use trek_core::format::{bytes, ellipsize};
use trek_core::load::Loaded;
use unicode_width::UnicodeWidthStr;

use super::lists::short;
use super::theme::Theme;

pub fn draw(f: &mut Frame, t: &Theme, d: &Loaded, area: Rect, root: &Brings, path: Option<u32>) {
    if area.width < 4 || area.height < 2 {
        return;
    }
    let buf = f.buffer_mut();
    let w = area.width as f64;
    place(buf, t, d, area, root, (0.0, w), 0, 0, path);
}

/// Draws `b` across columns `x` (as fractions, so rounding doesn't drift),
/// on level `level`, then what it brings in below it.
#[allow(clippy::too_many_arguments)]
fn place(
    buf: &mut ratatui::buffer::Buffer,
    t: &Theme,
    d: &Loaded,
    area: Rect,
    b: &Brings,
    (x0, x1): (f64, f64),
    level: usize,
    nth: usize,
    path: Option<u32>,
) {
    let y = level * 2;
    let (c0, c1) = (x0.round() as u16, x1.round() as u16);
    if y + 1 >= area.height as usize || c1 <= c0 {
        return;
    }
    let cw = (c1 - c0) as usize;
    let style = fill(t, d, b.path, nth, Some(b.path) == path);
    let (x, y) = (area.x + c0, area.y + y as u16);
    let s = &d.snapshot;
    let name = short(Some(d), s.base_name(b.path));
    // A space between blocks, so neighbours of one colour stay apart.
    let room = cw.saturating_sub(2);
    // Named only where the name can be read: a few letters and "…" say
    // nothing the inspector doesn't.
    let line = |text: &str| {
        let text = match room {
            r if r < 6 && text.width() > r => String::new(),
            r => ellipsize(text, r),
        };
        let pad = cw.saturating_sub(1 + text.width());
        format!(" {text}{}", " ".repeat(pad))
    };
    buf.set_stringn(x, y, line(&name), cw, style.add_modifier(Modifier::BOLD));
    buf.set_stringn(x, y + 1, line(&bytes(b.bytes)), cw, style);
    if cw > 1 {
        let edge = Style::new();
        buf.set_stringn(x + cw as u16 - 1, y, " ", 1, edge);
        buf.set_stringn(x + cw as u16 - 1, y + 1, " ", 1, edge);
    }
    // Its children, side by side, each as wide as what it brings in; the
    // rest of its width is its own size and what's too small to draw.
    let per = (x1 - x0) / b.bytes.max(1) as f64;
    let mut at = x0;
    for (i, c) in b.inside.iter().enumerate() {
        let to = at + c.bytes as f64 * per;
        place(buf, t, d, area, c, (at, to), level + 1, nth + i + 1, path);
        at = to;
    }
    // Then the rest, in grey, as the treemap's smaller ones: what's needed
    // by several of those, and what's too small to draw.
    let (r0, r1) = (at.round() as u16, x1.round() as u16);
    let y = level * 2 + 2;
    if b.rest_count > 0 && r1 > r0 + 1 && y + 1 < area.height as usize {
        let cw = (r1 - r0 - 1) as usize;
        let grey = match t.color {
            true => Style::new()
                .fg(Color::Indexed(250))
                .bg(Color::Rgb(52, 56, 68)),
            false => Style::new(),
        };
        let say = |s: String| {
            let r = cw.saturating_sub(1);
            let s = match r {
                r if r < 6 && s.width() > r => String::new(),
                r => ellipsize(&s, r),
            };
            format!(" {s}{}", " ".repeat(cw.saturating_sub(1 + s.width())))
        };
        let (x, y) = (area.x + r0, area.y + y as u16);
        buf.set_stringn(x, y, say(format!("+{} smaller", b.rest_count)), cw, grey);
        buf.set_stringn(x, y + 1, say(bytes(b.rest)), cw, grey);
    }
}

/// A block's colour: its state's, darker, alternating so that siblings
/// stand apart; the accent for the one the cursor is on.
fn fill(t: &Theme, d: &Loaded, p: u32, nth: usize, here: bool) -> Style {
    if !t.color {
        return match here {
            true => Style::new().add_modifier(Modifier::REVERSED),
            false => Style::new(),
        };
    }
    if here {
        return Style::new().fg(t.on_accent).bg(t.accent);
    }
    let m = d.analysis.mask[p as usize];
    let c = match m {
        0 => t.garbage,
        m if m.count_ones() > 1 => t.shared,
        _ => t.live,
    };
    let k = if nth.is_multiple_of(2) { 0.42 } else { 0.30 };
    match c {
        Color::Rgb(r, g, b) => {
            let mix = |x: u8, y: u8| (x as f64 * k + y as f64 * (1.0 - k)) as u8;
            Style::new().fg(Color::Rgb(225, 228, 235)).bg(Color::Rgb(
                mix(r, 40),
                mix(g, 44),
                mix(b, 52),
            ))
        }
        _ => Style::new()
            .fg(Color::Indexed(252))
            .bg(Color::Indexed(if nth.is_multiple_of(2) {
                238
            } else {
                236
            })),
    }
}
