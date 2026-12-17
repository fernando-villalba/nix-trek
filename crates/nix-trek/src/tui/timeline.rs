//! A profile's generations over time, in the map's pane.

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use trek_core::format::{bytes, ellipsize};
use unicode_width::UnicodeWidthStr;

use super::theme::Theme;

/// A profile's generations, newest at the top as in the list beside it: a
/// bar each, as long as what it needs in all, the part that wasn't in the
/// one before (the one below) in the accent. The selected one is bold and
/// marked. `steps` come oldest first.
pub fn draw(f: &mut Frame, t: &Theme, area: Rect, steps: &[super::map::Step]) {
    let (w, h) = (area.width as usize, area.height as usize);
    if w < 20 || h == 0 || steps.is_empty() {
        return;
    }
    // The newest that fit, a line each; a blank between when there's room.
    // The selected one is always among them.
    let gap = if steps.len() * 2 <= h { 2 } else { 1 };
    let newest: Vec<&super::map::Step> = steps.iter().rev().collect();
    let fit = (h / gap).max(1);
    let here = newest.iter().position(|s| s.here).unwrap_or(0);
    let from = (here + 1).saturating_sub(fit);
    let shown = &newest[from..newest.len().min(from + fit)];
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
        // In colour, blue and purple; without, two shapes.
        let (before, fresh) = parts(t);
        put(&before.0.repeat(old), before.1);
        put(&fresh.0.repeat(new), fresh.1);
        put(&" ".repeat(bar_w - all + 1), Style::new());
        let words = match s.new {
            n if n == s.total => format!("{} new", bytes(s.total)),
            0 => format!("{}, nothing new", bytes(s.total)),
            n => format!("{}  +{} new", bytes(s.total), bytes(n)),
        };
        put(&ellipsize(&words, words_w), strong(Style::new().fg(t.text)));
    }
}

/// The frame, with what the two colours mean beside the title when it fits.
pub fn with_legend(
    t: &Theme,
    title: Vec<Span<'static>>,
    w: u16,
) -> ratatui::widgets::Block<'static> {
    let title = Line::from(title);
    let legend = Line::from(vec![
        Span::raw(" "),
        Span::styled(format!("{} ", parts(t).0.0), parts(t).0.1),
        Span::styled("in the one before  ", t.muted()),
        Span::styled(format!("{} ", parts(t).1.0), parts(t).1.1),
        Span::styled("new ", t.muted()),
    ])
    .right_aligned();
    let fits = title.width() + legend.width() + 6 <= w as usize;
    let b = super::ui::block(t, title);
    if fits { b.title(legend) } else { b }
}

/// How a bar draws what was in the generation before and what's new: in
/// colour, blue and purple blocks; without, a solid block and a shaded one,
/// so the two still tell apart (and `NO_COLOR` leaves no colour behind).
pub fn parts(t: &Theme) -> ((&'static str, Style), (&'static str, Style)) {
    match t.color {
        true => (
            ("▇", Style::new().fg(t.current)),
            ("▇", Style::new().fg(t.accent)),
        ),
        false => (("▇", Style::new()), ("▒", Style::new())),
    }
}
