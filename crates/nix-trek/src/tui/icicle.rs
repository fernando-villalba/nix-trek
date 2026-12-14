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
    // Each level as tall as the pane allows, so it fills it: two lines at
    // least, a name and a size.
    let rh = (area.height as usize / depth(root)).max(2);
    let buf = f.buffer_mut();
    let w = area.width as f64;
    place(buf, t, d, area, root, (0.0, w), (0, rh), 0, path);
}

/// How many levels it takes, its "+N smaller" row included.
fn depth(b: &Brings) -> usize {
    let under = b.inside.iter().map(depth).max().unwrap_or(0);
    1 + under.max(usize::from(b.rest_count > 0))
}

/// `text` in `room` columns, cut at its end; nothing when too little of
/// it would be left to read.
fn fit(text: &str, room: usize) -> String {
    if text.width() <= room {
        return text.to_string();
    }
    if room < 6 {
        return String::new();
    }
    let mut out = String::new();
    for c in text.chars() {
        if out.width() + c.to_string().width() >= room {
            break;
        }
        out.push(c);
    }
    out + "…"
}

/// A block `cw` wide and `rh` tall at `x, y`: two lines of words, then
/// its colour down to the next level.
#[allow(clippy::too_many_arguments)]
fn block(
    buf: &mut ratatui::buffer::Buffer,
    (x, y): (u16, u16),
    (cw, rh): (usize, usize),
    first: &str,
    second: &str,
    style: Style,
) {
    let line = |text: &str| {
        let text = fit(text, cw.saturating_sub(2));
        format!(" {text}{}", " ".repeat(cw.saturating_sub(2 + text.width())))
    };
    for i in 0..rh {
        let words = match i {
            0 => line(first),
            1 => line(second),
            _ => " ".repeat(cw.saturating_sub(1)),
        };
        let st = if i == 0 {
            style.add_modifier(Modifier::BOLD)
        } else {
            style
        };
        buf.set_stringn(x, y + i as u16, words, cw.saturating_sub(1), st);
    }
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
    (level, rh): (usize, usize),
    nth: usize,
    path: Option<u32>,
) {
    let y = level * rh;
    let (c0, c1) = (x0.round() as u16, x1.round() as u16);
    if y + 1 >= area.height as usize || c1 <= c0 {
        return;
    }
    let tall = rh.min(area.height as usize - y);
    let style = fill(t, d, b.path, nth, Some(b.path) == path);
    let name = short(Some(d), d.snapshot.base_name(b.path));
    // The last column left blank, so neighbours of one colour stay apart.
    block(
        buf,
        (area.x + c0, area.y + y as u16),
        ((c1 - c0) as usize, tall),
        &name,
        &bytes(b.bytes),
        style,
    );
    // Its children, side by side, each as wide as what it brings in; the
    // rest of its width is its own size and what's too small to draw.
    let per = (x1 - x0) / b.bytes.max(1) as f64;
    let mut at = x0;
    for (i, c) in b.inside.iter().enumerate() {
        let to = at + c.bytes as f64 * per;
        place(
            buf,
            t,
            d,
            area,
            c,
            (at, to),
            (level + 1, rh),
            nth + i + 1,
            path,
        );
        at = to;
    }
    // Then the rest, in grey, as the treemap's smaller ones: what's needed
    // by several of those, and what's too small to draw.
    let (r0, r1) = (at.round() as u16, x1.round() as u16);
    let y = (level + 1) * rh;
    if b.rest_count > 0 && r1 > r0 + 1 && y + 1 < area.height as usize {
        let cw = (r1 - r0) as usize;
        let grey = match t.color {
            true => Style::new()
                .fg(Color::Indexed(250))
                .bg(Color::Rgb(52, 56, 68)),
            false => Style::new(),
        };
        // "+28 smaller", or "+28" where that doesn't fit.
        let long = format!("+{} smaller", b.rest_count);
        let said = match long.width() + 2 <= cw {
            true => long,
            false => format!("+{}", b.rest_count),
        };
        let tall = rh.min(area.height as usize - y);
        block(
            buf,
            (area.x + r0, area.y + y as u16),
            (cw, tall),
            &said,
            &bytes(b.rest),
            grey,
        );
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

/// A profile's generations, oldest at the top: a bar each, as long as what
/// it needs in all, the part that wasn't in the one before in the accent.
/// The selected one is bold and marked.
pub fn timeline(f: &mut Frame, t: &Theme, area: Rect, steps: &[super::map::Step]) {
    let (w, h) = (area.width as usize, area.height as usize);
    if w < 20 || h == 0 || steps.is_empty() {
        return;
    }
    // The newest that fit, a line each; a blank between when there's room.
    let gap = if steps.len() * 2 <= h { 2 } else { 1 };
    let shown = &steps[steps.len().saturating_sub(h / gap)..];
    let max = shown.iter().map(|s| s.total).max().unwrap_or(1).max(1);
    let label_w = shown
        .iter()
        .map(|s| s.number.to_string().width())
        .max()
        .unwrap_or(1)
        + 4;
    let words_w = 24;
    let bar_w = w.saturating_sub(label_w + words_w + 1).max(4);
    let buf = f.buffer_mut();
    for (i, s) in shown.iter().enumerate() {
        let y = area.y + (i * gap) as u16;
        let all = ((s.total as f64 / max as f64) * bar_w as f64).round() as usize;
        let new = (((s.new as f64 / max as f64) * bar_w as f64).round() as usize).min(all);
        let old = all - new;
        let mark = if s.here { "▸" } else { " " };
        let label = format!("{mark} {:>n$}  ", s.number, n = label_w - 4);
        let strong = |st: Style| {
            if s.here {
                st.add_modifier(Modifier::BOLD)
            } else {
                st
            }
        };
        let mut x = area.x;
        let mut put = |text: &str, st: Style| {
            buf.set_string(x, y, text, st);
            x += text.width() as u16;
        };
        put(&label, strong(if s.here { t.accent() } else { t.muted() }));
        put(&"▇".repeat(old), Style::new().fg(t.live));
        put(&"▇".repeat(new), Style::new().fg(t.accent));
        put(&" ".repeat(bar_w - all + 1), Style::new());
        let words = match s.new {
            n if n == s.total => format!("{} new", bytes(s.total)),
            0 => format!("{}, nothing new", bytes(s.total)),
            n => format!("{}  +{} new", bytes(s.total), bytes(n)),
        };
        put(&ellipsize(&words, words_w), strong(Style::new().fg(t.text)));
    }
}
