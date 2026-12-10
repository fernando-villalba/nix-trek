//! Home: one screen that says how this machine is doing. The map takes
//! whatever room the words leave, so no size has empty space.

use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use trek_core::format::{age, bytes, count, ellipsize, plural};
use trek_core::history::{Generation, package, packages};
use trek_core::insights::Level;
use trek_core::load::{Loaded, now};
use unicode_width::UnicodeWidthStr;

use super::app::{App, GenRow, Row};
use super::help::wrap;
use super::theme::Theme;
use super::treemap::{self, Highlight};
use super::ui::{block, state_style};

pub fn draw(f: &mut Frame, app: &mut App, area: Rect) {
    let Some(d) = app.data.clone() else { return };
    let t = app.theme;
    let selected = app.selected_row().cloned();
    let on_history = matches!(selected, Some(Row::Gen(_)));
    let (w, h) = (area.width, area.height);

    if w >= 180 && h >= 44 {
        // Everything: the map and lists on the left, words on the right.
        let side = (w * 3 / 10).clamp(56, 90);
        let know = knowing(&t, app, side as usize - 4, usize::MAX);
        let kh = know.0.len() as u16 + 2;
        let hist = history(&t, app, &d, (w - side) as usize / 2 - 4, 1);
        let spaced = history(&t, app, &d, (w - side) as usize / 2 - 4, 2);
        // Room to breathe: two lines a generation.
        let hist = if spaced.0.len() as u16 + 2 <= h * 2 / 5 {
            spaced
        } else {
            hist
        };
        let hh = (hist.0.len() as u16 + 2).clamp(10, h * 2 / 5);
        let [left, right] =
            Layout::horizontal([Constraint::Fill(1), Constraint::Length(side)]).areas(area);
        let [map, low] =
            Layout::vertical([Constraint::Fill(1), Constraint::Length(hh)]).areas(left);
        let [a, b] = Layout::horizontal([Constraint::Fill(1), Constraint::Fill(1)]).areas(low);
        let [k, big, arrive] = Layout::vertical([
            Constraint::Length(kh),
            Constraint::Fill(1),
            Constraint::Length(13),
        ])
        .areas(right);
        map_panel(f, &t, app, &d, map);
        words(f, &t, a, "generations", "2", hist, on_history);
        installed_panel(f, &t, &d, b);
        words(f, &t, k, "worth knowing", "", know, !on_history);
        biggest_panel(f, &t, &d, big);
        arrivals_panel(f, &t, &d, arrive);
    } else if w >= 96 && h >= 22 {
        // The map above; what happened and what matters below.
        let side = (w * 2 / 5).clamp(40, 64);
        let know = knowing(&t, app, side as usize - 4, usize::MAX);
        let hist = history(&t, app, &d, (w - side) as usize - 4, 1);
        let need = know.0.len().max(hist.0.len()) as u16 + 2;
        let low = need.clamp(9, h * 11 / 20);
        let [map, low] =
            Layout::vertical([Constraint::Fill(1), Constraint::Length(low)]).areas(area);
        let [a, b] = Layout::horizontal([Constraint::Fill(1), Constraint::Length(side)]).areas(low);
        map_panel(f, &t, app, &d, map);
        // A short history leaves room for what's installed.
        let hh = hist.0.len() as u16 + 2;
        if a.height >= hh + 5 {
            let [x, y] = Layout::vertical([Constraint::Length(hh), Constraint::Fill(1)]).areas(a);
            words(f, &t, x, "generations", "2", hist, on_history);
            installed_panel(f, &t, &d, y);
        } else {
            words(f, &t, a, "generations", "2", hist, on_history);
        }
        words(f, &t, b, "worth knowing", "", know, !on_history);
    } else {
        // Small: the map, then the words; a tall one fits the history too.
        let tw = w as usize - 4;
        let know = knowing(&t, app, tw, if h < 20 { 1 } else { usize::MAX });
        let hist = history(&t, app, &d, tw, 1);
        let kh = know.0.len() as u16 + 2;
        if h >= 30 {
            let kh = kh.min(h / 3);
            let hh = (hist.0.len() as u16 + 2).min(h / 3);
            let [map, k, g] = Layout::vertical([
                Constraint::Fill(1),
                Constraint::Length(kh),
                Constraint::Length(hh),
            ])
            .areas(area);
            map_panel(f, &t, app, &d, map);
            words(f, &t, k, "worth knowing", "", know, !on_history);
            words(f, &t, g, "generations", "2", hist, on_history);
        } else {
            // One list at a time: the cursor decides which.
            let low = if on_history {
                hist.0.len() as u16 + 2
            } else {
                kh
            };
            let low = low.clamp(5, (h * 11 / 20).max(6));
            let [map, k] =
                Layout::vertical([Constraint::Fill(1), Constraint::Length(low)]).areas(area);
            map_panel(f, &t, app, &d, map);
            if on_history {
                words(f, &t, k, "generations", "2", hist, true);
            } else {
                words(f, &t, k, "worth knowing", "", know, true);
            }
        }
    }
}

/// Lines, and the first and last line of the selected item.
type Words = (Vec<Line<'static>>, Option<(usize, usize)>);

/// A panel of words, scrolled to the selection.
fn words(f: &mut Frame, t: &Theme, area: Rect, title: &str, key: &str, w: Words, focus: bool) {
    let (lines, sel) = w;
    let room = area.height.saturating_sub(2) as usize;
    let skip = match sel {
        Some((_, end)) if focus && end >= room => end + 1 - room,
        _ => 0,
    };
    let more = lines.len() > skip + room;
    let mut b = block(t, title_line(t, title, key));
    if more {
        let n = lines.len() - skip - room;
        b = b.title_bottom(
            Line::from(Span::styled(format!(" ↓ {n} more "), t.muted())).right_aligned(),
        );
    }
    let shown: Vec<Line> = lines.into_iter().skip(skip).take(room).collect();
    f.render_widget(Paragraph::new(shown).block(b), area);
}

fn title_line(t: &Theme, title: &str, key: &str) -> Line<'static> {
    let mut v = vec![Span::raw(" ")];
    if !key.is_empty() {
        v.push(Span::styled(format!("{key} "), t.accent()));
    }
    v.push(Span::styled(format!("{title} "), t.heading()));
    Line::from(v)
}

/// "■ kept  ■ shared  ■ dead"
fn legend(t: &Theme) -> Line<'static> {
    let key = |s: Style, v: &str| {
        [
            Span::styled("■ ", s),
            Span::styled(format!("{v}  "), t.muted()),
        ]
    };
    let mut v = vec![Span::raw(" ")];
    v.extend(key(t.live(), "kept"));
    v.extend(key(t.shared(), "shared"));
    v.extend([
        Span::styled("■ ", t.dead()),
        Span::styled("dead ", t.muted()),
    ]);
    Line::from(v).right_aligned()
}

/// A map's frame: the title, and the legend if it fits beside it.
pub fn with_legend(
    t: &Theme,
    title: Vec<Span<'static>>,
    w: u16,
) -> ratatui::widgets::Block<'static> {
    let title = Line::from(title);
    let legend = legend(t);
    let fits = title.width() + legend.width() + 6 <= w as usize;
    let b = block(t, title);
    if fits { b.title(legend) } else { b }
}

fn map_panel(f: &mut Frame, t: &Theme, app: &mut App, d: &Loaded, area: Rect) {
    let mut title = vec![
        Span::styled(" 3 ", t.accent()),
        Span::styled("your Nix store ", t.heading()),
        Span::styled(format!("{} ", bytes(d.analysis.total_bytes)), t.heading()),
    ];
    if area.width >= 90 {
        title.push(Span::styled(
            format!(
                "· {} ",
                plural(d.snapshot.len() as u64, "store path", "store paths")
            ),
            t.muted(),
        ));
    }
    let b = with_legend(t, title, area.width);
    let inner = b.inner(area);
    f.render_widget(b, area);
    treemap::draw(f, t, d, inner, app.store_map(), Highlight::default());
}

fn knowing(t: &Theme, app: &App, w: usize, details: usize) -> Words {
    let selected = app.selected_row();
    let mut lines = Vec::new();
    let mut sel = None;
    for (i, n) in app.insights.iter().enumerate() {
        let on = selected == Some(&Row::Insight(i));
        if i > 0 && details > 1 {
            lines.push(Line::from(""));
        }
        let start = lines.len();
        let (mark, style) = match n.level {
            Level::Warn => ("▲", t.warn()),
            Level::Info => ("●", t.current()),
            Level::Good => ("✓", t.live()),
        };
        let title = format!(
            "{:<w$}",
            ellipsize(&n.title, w.saturating_sub(2)),
            w = w - 2
        );
        let line = Line::from(vec![
            Span::styled(format!("{mark} "), style),
            Span::styled(title, t.heading()),
        ]);
        lines.push(if on {
            line.patch_style(t.selected())
        } else {
            line
        });
        if details > 1 || on {
            for s in wrap(&n.detail, w.saturating_sub(2)) {
                lines.push(Line::from(Span::styled(format!("  {s}"), t.muted())));
            }
        }
        if on {
            sel = Some((start, lines.len() - 1));
        }
    }
    (lines, sel)
}

/// What a generation changed, in a few coloured words that fit `w`.
pub fn change_words(t: &Theme, g: &Generation, w: usize) -> Vec<Span<'static>> {
    if let Some(n) = g.same_as {
        return vec![Span::styled(format!("same as {n}"), t.muted())];
    }
    let Some(c) = &g.change else {
        return vec![Span::styled("first one kept", t.muted())];
    };
    if !c.packages_changed() {
        let s = match c.new_paths {
            0 if c.gone_paths == 0 => "no change".to_string(),
            _ => "settings only".to_string(),
        };
        return vec![Span::styled(ellipsize(&s, w), t.muted())];
    }
    let mut items: Vec<(String, Style)> = Vec::new();
    for (n, old, new) in &c.updated {
        items.push((format!("↑ {n} {old} → {new}"), t.current()));
    }
    items.extend(c.added.iter().map(|n| (format!("+ {n}"), t.live())));
    items.extend(c.removed.iter().map(|n| (format!("− {n}"), t.dead())));
    let total = items.len();
    let mut out = Vec::new();
    let mut used = 0;
    for (i, (s, style)) in items.into_iter().enumerate() {
        let left = total - i;
        let more = format!("+{left} more");
        let need = s.width() + 2 + if left > 1 { more.width() } else { 0 };
        if used + need > w {
            if i == 0 && total > 1 {
                let s = format!("{total} changes");
                out.push(Span::styled(ellipsize(&s, w), style));
            } else if i == 0 {
                out.push(Span::styled(ellipsize(&s, w), style));
            } else {
                out.push(Span::styled(more, t.muted()));
            }
            break;
        }
        used += s.width() + 2;
        out.push(Span::styled(format!("{s}  "), style));
    }
    out
}

fn history(t: &Theme, app: &App, d: &Loaded, w: usize, rows: usize) -> Words {
    let selected = app.selected_row();
    let mut lines = Vec::new();
    let mut sel = None;
    for (p, profile) in app.history.iter().enumerate() {
        if p > 0 {
            lines.push(Line::from(""));
        }
        lines.push(Line::from(vec![
            Span::styled(profile.name.clone(), t.heading()),
            Span::styled(
                match profile.older() {
                    0 => String::new(),
                    n => format!(
                        "  {} to go back to",
                        plural(n as u64, "version", "versions")
                    ),
                },
                t.muted(),
            ),
        ]));
        let last = profile.generations.len() - 1;
        for (i, g) in profile.generations.iter().enumerate() {
            let on = selected
                == Some(&Row::Gen(GenRow {
                    profile: p,
                    index: i,
                    holder: g.holder,
                }));
            let when = match g.created {
                Some(c) if w >= 36 => match age(now().saturating_sub(c)) {
                    a if a == "just now" => a,
                    a => format!("{a} ago"),
                },
                _ => String::new(),
            };
            let (dot, style) = if g.current {
                ("●", t.current())
            } else {
                ("○", t.muted())
            };
            let mut line = vec![
                Span::styled(format!("{dot} "), style),
                Span::styled(
                    format!("{:<4}", g.number),
                    if g.current { t.current() } else { t.heading() },
                ),
            ];
            let room = w.saturating_sub(6 + when.width() + 1);
            let mut change = change_words(t, g, room);
            if g.booted && !g.current {
                let used: usize = change.iter().map(|s| s.content.width()).sum();
                if used + 12 <= room {
                    change.push(Span::styled("  started here", t.muted()));
                }
            }
            let used: usize = change.iter().map(|s| s.content.width()).sum();
            line.extend(change);
            line.push(Span::raw(" ".repeat((room + 1).saturating_sub(used))));
            line.push(Span::styled(when, t.muted()));
            let at = lines.len();
            let line = Line::from(line);
            lines.push(if on {
                line.patch_style(t.selected())
            } else {
                line
            });
            if rows > 1 && i < last {
                let h = &d.analysis.holders[g.holder];
                let cost = format!("removing it frees {}", bytes(h.frees_alone_bytes));
                lines.push(Line::from(vec![
                    Span::styled("│", t.border()),
                    Span::styled(format!("     {cost}"), t.border()),
                ]));
            }
            if on {
                sel = Some((at, lines.len() - 1));
            }
        }
    }
    (lines, sel)
}

/// What is installed: yours, then the system's, in as many columns as fit.
fn installed_panel(f: &mut Frame, t: &Theme, d: &Loaded, area: Rect) {
    let b = block(t, title_line(t, "installed", ""));
    let inner = b.inner(area);
    f.render_widget(b, area);
    let w = inner.width as usize;
    let cols = (w / 26).max(1);
    let cw = w / cols;
    let mut lines: Vec<Line> = Vec::new();
    let gens = trek_core::history::history_current(d);
    let mut rows_left = inner.height as usize;
    let n = gens.len();
    for (i, (name, target)) in gens.into_iter().enumerate() {
        if rows_left < 2 {
            break;
        }
        let all = packages(&d.snapshot, target);
        if i > 0 {
            lines.push(Line::from(""));
            rows_left -= 1;
        }
        lines.push(Line::from(vec![
            Span::styled(name, t.heading()),
            Span::styled(
                format!("  {}", plural(all.len() as u64, "package", "packages")),
                t.muted(),
            ),
        ]));
        rows_left = rows_left.saturating_sub(1);
        // Leave the next group a fair share.
        let share = if i + 1 < n {
            (rows_left / 2).max(1)
        } else {
            rows_left
        };
        let rows = all.len().div_ceil(cols).min(share);
        let items: Vec<_> = all.iter().collect();
        for r in 0..rows {
            let mut line = Vec::new();
            for c in 0..cols {
                // Down, then across, like a directory listing.
                let Some((name, (versions, _))) = items.get(c * rows + r) else {
                    break;
                };
                let hidden = items.len() > rows * cols;
                if hidden && r + 1 == rows && c + 1 == cols {
                    let rest = items.len() - rows * cols + 1;
                    line.push(Span::styled(format!("… {rest} more"), t.muted()));
                    break;
                }
                let name = ellipsize(name, cw - 2);
                let version = versions.iter().next().cloned().unwrap_or_default();
                let room = cw.saturating_sub(name.width() + 3);
                let version = if version.width() <= room {
                    version
                } else {
                    String::new()
                };
                let pad = cw.saturating_sub(name.width() + 1 + version.width());
                line.push(Span::raw(format!("{name} ")));
                line.push(Span::styled(version, t.muted()));
                line.push(Span::raw(" ".repeat(pad)));
            }
            lines.push(Line::from(line));
        }
        rows_left = rows_left.saturating_sub(rows);
    }
    if lines.is_empty() {
        lines.push(Line::from(Span::styled("no profiles found", t.muted())));
    }
    f.render_widget(Paragraph::new(lines), inner);
}

/// A thin bar `w` wide: parts in their styles, then the empty track.
pub fn bar(t: &Theme, parts: &[(f64, Style)], w: usize) -> Vec<Span<'static>> {
    let mut out = Vec::new();
    let mut used = 0;
    let mut sum = 0.0;
    for (i, &(frac, style)) in parts.iter().enumerate() {
        sum += frac;
        let mut end = ((sum * w as f64).round() as usize).min(w);
        if i == 0 && frac > 0.0 {
            end = end.max(1).min(w);
        }
        if end > used {
            out.push(Span::styled("━".repeat(end - used), style));
            used = end;
        }
    }
    out.push(Span::styled("─".repeat(w - used), t.border()));
    out
}

fn biggest_panel(f: &mut Frame, t: &Theme, d: &Loaded, area: Rect) {
    let b = block(t, title_line(t, "biggest things", ""));
    let inner = b.inner(area);
    f.render_widget(b, area);
    let w = inner.width as usize;
    let s = &d.snapshot;
    let n = (inner.height as usize).min(s.len());
    let mut ids: Vec<u32> = (0..s.len() as u32).collect();
    if n == 0 {
        return;
    }
    let key = |&p: &u32| (std::cmp::Reverse(s.nar_size[p as usize]), p);
    if n < ids.len() {
        ids.select_nth_unstable_by_key(n - 1, key);
        ids.truncate(n);
    }
    ids.sort_unstable_by_key(key);
    let max = s.nar_size[ids[0] as usize].max(1) as f64;
    let name_w = (w * 2 / 5).clamp(12, 30);
    let bar_w = w.saturating_sub(name_w + 12);
    let lines: Vec<Line> = ids
        .iter()
        .map(|&p| {
            let size = s.nar_size[p as usize];
            let style = state_style(t, d.analysis.mask[p as usize]);
            let (name, version) = package(s.display_name(p));
            let label = ellipsize(&format!("{name} {version}"), name_w);
            let mut v = vec![Span::raw(format!("{label:<name_w$} "))];
            v.extend(bar(t, &[(size as f64 / max, style)], bar_w));
            v.push(Span::raw(format!(" {:>9}", bytes(size))));
            Line::from(v)
        })
        .collect();
    f.render_widget(Paragraph::new(lines), inner);
}

/// When what's in the store got there: one column per slice of time.
fn arrivals_panel(f: &mut Frame, t: &Theme, d: &Loaded, area: Rect) {
    let b = block(t, title_line(t, "when it arrived", ""));
    let inner = b.inner(area);
    f.render_widget(b, area);
    let (w, h) = (inner.width as usize, inner.height as usize);
    if w < 10 || h < 4 {
        return;
    }
    let times = &d.snapshot.registration_time;
    let end = now() as i64;
    let start = times
        .iter()
        .copied()
        .filter(|&x| x > 0)
        .min()
        .unwrap_or(end);
    let span = (end - start).max(1);
    // Columns two wide with a gap read as bars.
    let n = w / 3;
    let mut bins = vec![[0u64; 3]; n];
    for (p, &at) in times.iter().enumerate() {
        let i = (((at - start).max(0) as i128 * n as i128 / span as i128) as usize).min(n - 1);
        let m = d.analysis.mask[p];
        let k = match m.count_ones() {
            0 => 2,
            1 => 0,
            _ => 1,
        };
        bins[i][k] += d.snapshot.nar_size[p];
    }
    let total = |b: &[u64; 3]| b.iter().sum::<u64>();
    let max = bins.iter().map(total).max().unwrap_or(1).max(1);
    let rows = h - 1;
    let styles = [t.live(), t.shared(), t.dead()];
    const EIGHTHS: [&str; 9] = [" ", "▁", "▂", "▃", "▄", "▅", "▆", "▇", "█"];
    let mut lines: Vec<Line> = Vec::new();
    for r in 0..rows {
        // This row covers these eighths, counting up from the bottom.
        let low = (rows - 1 - r) * 8;
        let mut line = Vec::new();
        for b in &bins {
            let scale = |v: u64| (v as f64 / max as f64 * (rows * 8) as f64).round() as usize;
            let mut top = scale(total(b));
            if total(b) > 0 {
                top = top.max(1);
            }
            let fill = top.saturating_sub(low).min(8);
            // The colour of the part in the middle of this stretch.
            let mid = (low + fill.div_ceil(2)).min(top);
            let (a, s) = (scale(b[0]), scale(b[0] + b[1]));
            let k = if mid <= a {
                0
            } else if mid <= s {
                1
            } else {
                2
            };
            line.push(Span::styled(EIGHTHS[fill].repeat(2), styles[k]));
            line.push(Span::raw(" "));
        }
        lines.push(Line::from(line));
    }
    let from = format!("{} ago", age(span as u64));
    let peak = format!("tallest: {}", bytes(max));
    let pad = w.saturating_sub(from.width() + peak.width() + 3) / 2;
    lines.push(Line::from(Span::styled(
        format!(
            "{from}{}{peak}{}now",
            " ".repeat(pad),
            " ".repeat(w.saturating_sub(from.width() + pad + peak.width() + 3))
        ),
        t.muted(),
    )));
    f.render_widget(Paragraph::new(lines), inner);
}

/// What a generation changed, for the inspector: at most `room` lines.
pub fn change_card(t: &Theme, g: &Generation, w: usize, room: usize) -> Vec<Line<'static>> {
    let mut out = vec![
        Line::from(""),
        Line::from(Span::styled("what changed", t.heading())),
    ];
    let c = match &g.change {
        Some(c) if g.same_as.is_none() && c.packages_changed() => c,
        _ => {
            out.push(Line::from(change_words(t, g, w)));
            return out;
        }
    };
    let mut items: Vec<(String, Style)> = Vec::new();
    for (n, old, new) in &c.updated {
        items.push((format!("↑ {n} {old} → {new}"), t.current()));
    }
    items.extend(c.added.iter().map(|n| (format!("+ {n}"), t.live())));
    items.extend(c.removed.iter().map(|n| (format!("− {n}"), t.dead())));
    let room = room.saturating_sub(3).max(2);
    let shown = if items.len() <= room {
        items.len()
    } else {
        room - 1
    };
    for (s, style) in items.iter().take(shown) {
        out.push(Line::from(Span::styled(ellipsize(s, w), *style)));
    }
    if shown < items.len() {
        out.push(Line::from(Span::styled(
            format!("… {} more", items.len() - shown),
            t.muted(),
        )));
    }
    out
}

/// The panel under the generations list: everything one of them changed.
pub fn change_panel(f: &mut Frame, t: &Theme, name: &str, g: &Generation, area: Rect) {
    let title = format!("what changed in {name} generation {}", g.number);
    let b = block(t, title_line(t, &title, ""));
    let inner = b.inner(area);
    f.render_widget(b, area);
    let w = inner.width as usize;
    let h = inner.height as usize;
    let plain =
        |s: String| Paragraph::new(wrap(&s, w).into_iter().map(Line::from).collect::<Vec<_>>());
    let c = match (&g.change, g.same_as) {
        (_, Some(n)) => {
            let s = format!("Nothing new: it is exactly the same as generation {n}.");
            return f.render_widget(plain(s), inner);
        }
        (None, None) => {
            let s = "The oldest one kept, so there is nothing to compare it with.".to_string();
            return f.render_widget(plain(s), inner);
        }
        (Some(c), None) => c,
    };
    let groups: Vec<(&str, Style, Vec<String>)> = [
        ("added", t.live(), c.added.clone()),
        (
            "updated",
            t.current(),
            c.updated
                .iter()
                .map(|(n, a, b)| format!("{n} {a} → {b}"))
                .collect(),
        ),
        ("removed", t.dead(), c.removed.clone()),
    ]
    .into_iter()
    .filter(|g| !g.2.is_empty())
    .collect();
    let [top, foot] = Layout::vertical([Constraint::Fill(1), Constraint::Length(1)]).areas(inner);
    let summary = format!(
        "{} new in the store, {} no longer needed",
        plural(c.new_paths as u64, "path", "paths"),
        count(c.gone_paths as u64)
    );
    f.render_widget(Paragraph::new(Span::styled(summary, t.muted())), foot);
    if groups.is_empty() {
        let s = "The same packages. What changed is settings, or what the packages need.";
        return f.render_widget(plain(s.into()), top);
    }
    let cols = Layout::horizontal(vec![Constraint::Fill(1); groups.len()]).split(top);
    for ((title, style, items), at) in groups.into_iter().zip(cols.iter()) {
        let room = h.saturating_sub(2);
        let cw = at.width.saturating_sub(2) as usize;
        let mut lines = vec![Line::from(vec![
            Span::styled(title, style.add_modifier(Modifier::BOLD)),
            Span::styled(format!("  {}", items.len()), t.muted()),
        ])];
        let fits = items.len() <= room;
        let shown = if fits { room } else { room.saturating_sub(1) };
        for s in items.iter().take(shown) {
            lines.push(Line::from(ellipsize(s, cw)));
        }
        if !fits {
            lines.push(Line::from(Span::styled(
                format!("… {} more", items.len() - shown),
                t.muted(),
            )));
        }
        f.render_widget(Paragraph::new(lines), *at);
    }
}
