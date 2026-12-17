//! Home: one screen that says how this machine is doing, in the same panes
//! as every page: what to choose from on the left, the map on the right.

use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use std::collections::BTreeSet;
use trek_core::format::{ago, bytes, count, ellipsize, plural};
use trek_core::history::{Change, Generation, package};
use trek_core::insights::Level;
use trek_core::load::{Loaded, now};
use trek_core::rebuild::PieceKind;
use unicode_width::UnicodeWidthStr;

use super::app::{App, GenRow, Row};
use super::help::wrap;
use super::inspector::CardLine;
use super::rows::{place_note, state_style};
use super::theme::Theme;
use super::treemap::{self, Highlight};
use super::ui::{block, panes};
use trek_core::installed::Place;

pub fn draw(f: &mut Frame, app: &mut App, area: Rect) {
    let Some(d) = app.data.clone() else { return };
    let t = app.theme;
    // Home has no inspector: `i` on another page doesn't change it.
    let p = panes(area, None, true);
    if let Some(map) = p.map {
        map_panel(f, &t, app, &d, map);
    }

    let (list, w) = (p.list, p.list.width as usize - 4);
    let know = knowing(&t, app, &d, w, list.height >= 16);
    let hist = history(&t, app, w, 1);
    let spaced = history(&t, app, w, 2);
    let room = list.height as usize;
    let mut installed = false;
    let places = app.places.clone();
    // Where the cursor is among a panel's items, if it's in that panel.
    let level = app.level();
    let at = |items: fn(&Row) -> bool| {
        let all = level.rows.iter().filter(|r| items(r)).count();
        let upto = level.rows.iter().take(level.selected + 1);
        let on = level.rows.get(level.selected).is_some_and(items);
        on.then(|| (upto.filter(|r| items(r)).count(), all))
    };
    let (every, gens) = (at(Row::selectable), at(|r| matches!(r, Row::Gen(_))));
    let insights = at(|r| matches!(r, Row::Insight(_)));
    let items = level.rows.iter().filter(|r| r.selectable()).count();
    let shown;
    if know.0.len() + hist.0.len() + 4 > room {
        // Not enough room for both: one after the other, scrolling.
        let (mut lines, mut sel) = know;
        lines.push(Line::from(""));
        sel = sel.or(hist.1.map(|(a, b)| (a + lines.len(), b + lines.len())));
        lines.extend(hist.0);
        shown = (room.saturating_sub(2), lines.len());
        words(f, &t, list, ("home", ""), (lines, sel), every);
    } else {
        // Two lines a generation if there's room to breathe.
        let hist = if know.0.len() + spaced.0.len() + 4 <= room {
            spaced
        } else {
            hist
        };
        let kh = know.0.len() as u16 + 2;
        let [k, g] = Layout::vertical([Constraint::Length(kh), Constraint::Fill(1)]).areas(list);
        shown = (room.saturating_sub(4), know.0.len() + hist.0.len());
        words(f, &t, k, ("status", ""), know, insights);
        let hh = hist.0.len() as u16 + 2;
        installed = g.height >= hh + 8;
        if installed {
            let [g, i] = Layout::vertical([Constraint::Length(hh), Constraint::Fill(1)]).areas(g);
            words(f, &t, g, ("generations", "3"), hist, gens);
            installed_panel(f, &t, &places, i);
        } else {
            words(f, &t, g, ("generations", "3"), hist, gens);
        }
    }
    // A page is as many items as the lines on screen hold, as they're drawn.
    app.page = (shown.0 * items / shown.1.max(1)).max(1);

    let (Some(about), Some(_)) = (p.about, p.map) else {
        return;
    };
    let mut big = |f: &mut Frame, area| {
        let all = biggest_paths(app.store_map(), &d);
        biggest_panel(f, &t, &d, "biggest paths", &all, area);
    };
    if installed {
        big(f, about);
    } else if about.width >= 100 {
        let [a, b] = Layout::horizontal([Constraint::Fill(1), Constraint::Fill(1)]).areas(about);
        installed_panel(f, &t, &places, a);
        big(f, b);
    } else {
        installed_panel(f, &t, &places, about);
    }
}

/// The whole store's biggest paths, biggest first.
fn biggest_paths(groups: &[treemap::Group], d: &Loaded) -> Vec<u32> {
    let s = &d.snapshot;
    let mut v: Vec<u32> = groups
        .iter()
        .flat_map(|g| g.biggest().iter().take(200).copied())
        .collect();
    v.sort_unstable_by_key(|&p| (std::cmp::Reverse(s.nar_size[p as usize]), p));
    v
}

/// Lines, and the first and last line of the selected item.
type Words = (Vec<Line<'static>>, Option<(usize, usize)>);

/// A panel of words, scrolled to the selection. `at` is where the
/// selection is among the panel's items, and how many there are.
fn words(
    f: &mut Frame,
    t: &Theme,
    area: Rect,
    title: (&str, &str),
    w: Words,
    at: Option<(usize, usize)>,
) {
    let (lines, sel) = w;
    let room = area.height.saturating_sub(2) as usize;
    let mut skip = match sel {
        Some((_, end)) if at.is_some() && end >= room => end + 1 - room,
        _ => 0,
    };
    // A blank line on top says nothing: one more line of the list instead.
    if skip > 0 && lines.get(skip).is_some_and(|l| l.width() == 0) {
        skip += 1;
    }
    let more = lines.len() > skip + room;
    let mut b = block(t, title_line(t, title.0, title.1));
    if more || skip > 0 {
        // As on every list: where the cursor is, of how many.
        let down = if more { "↓ " } else { "" };
        let said = match at {
            Some((n, of)) => format!(" {down}{n}/{of} "),
            None => format!(" {down}more "),
        };
        b = b.title_bottom(Line::from(Span::styled(said, t.muted())).right_aligned());
    }
    let shown: Vec<Line> = lines.into_iter().skip(skip).take(room).collect();
    f.render_widget(Paragraph::new(shown).block(b), area);
}

/// A panel's title, after the key that opens its page: "[3] generations".
/// In brackets, so it reads as a key and not as a count.
fn title_line(t: &Theme, title: &str, key: &str) -> Line<'static> {
    let mut v = vec![Span::raw(" ")];
    if !key.is_empty() {
        v.push(Span::styled(format!("[{key}] "), t.accent()));
    }
    v.push(Span::styled(format!("{title} "), t.heading()));
    Line::from(v)
}

/// "■ kept  ■ shared  ■ garbage"; without colour, the fills the map
/// draws them with: "▓ kept  ▒ shared  ░ garbage".
fn legend(t: &Theme) -> Line<'static> {
    use super::treemap::State;
    let key = |s: Style, state: State| match t.color {
        true => Span::styled("■ ", s),
        false => Span::raw(format!("{} ", state.fill())),
    };
    let mut v = vec![Span::raw(" ")];
    v.push(key(t.live(), State::Kept));
    v.push(Span::styled("kept  ", t.muted()));
    v.push(key(t.shared(), State::Shared));
    v.push(Span::styled("shared  ", t.muted()));
    v.push(key(t.garbage(), State::Garbage));
    v.push(Span::styled("garbage ", t.muted()));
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
        Span::styled(" [4] ", t.accent()),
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

/// The glance at the top, if there's room for it, then what's worth a
/// look: a line each, and what the selected one means under it.
fn knowing(t: &Theme, app: &App, d: &Loaded, w: usize, room: bool) -> Words {
    let selected = app.selected_row();
    let mut lines = Vec::new();
    if room {
        lines.extend(glance(t, app, d, w));
        if !app.insights.is_empty() {
            lines.push(Line::from(""));
        }
    }
    let mut sel = None;
    for (i, n) in app.insights.iter().enumerate() {
        let on = selected == Some(&Row::Insight(i));
        let start = lines.len();
        let (mark, style) = match n.level {
            Level::Warn => ("▲", t.warn()),
            Level::Info => ("→", t.current()),
            Level::Good => ("✓", t.live()),
        };
        let title = format!(
            "{:<w$}",
            trek_core::format::cut_words(&n.title, w.saturating_sub(2)),
            w = w - 2
        );
        let line = Line::from(vec![
            Span::styled(format!("{mark} "), style),
            Span::styled(title, t.heading()),
        ]);
        lines.push(if on { t.select(line) } else { line });
        if on {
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

/// Three lines to take in before reading anything: the system, the store
/// as a bar of kept, shared and garbage, and the generations.
fn glance(t: &Theme, app: &App, d: &Loaded, w: usize) -> Vec<Line<'static>> {
    const LABEL: usize = 9;
    let label = |s: &str| Span::styled(format!("{s:<LABEL$}"), t.muted());
    let room = w.saturating_sub(LABEL);
    // Parts from the end go until the rest fits, each whole or not at all.
    let fit = |mut parts: Vec<Span<'static>>| {
        while parts.len() > 1 && parts.iter().map(|s| s.content.width()).sum::<usize>() > room {
            parts.pop();
        }
        parts
    };
    let mut out = Vec::new();

    let mut sys = vec![Span::styled(trek_core::report::os_name(d), t.heading())];
    if let Some(p) = app.history.iter().find(|p| p.running().is_some()) {
        let running = p.running().map(|g| g.number);
        if let Some(n) = running {
            sys.push(Span::styled(format!(" · running {n}"), t.muted()));
        }
        if let Some(b) = p.generations.iter().find(|g| g.booted)
            && Some(b.number) != running
        {
            sys.push(Span::styled(format!(" · booted {}", b.number), t.muted()));
        }
    }
    out.push(Line::from([vec![label("system")], fit(sys)].concat()));

    let a = &d.analysis;
    let total = a.total_bytes.max(1) as f64;
    let said = format!(
        " {} · {} garbage",
        bytes(a.total_bytes),
        bytes(a.garbage_bytes)
    );
    let said = if said.width() + 10 <= room {
        said
    } else {
        format!(" {}", bytes(a.total_bytes))
    };
    // Solid, like the map; without colour, in the map's fills.
    use super::treemap::State;
    let parts = [
        (
            a.live_bytes.saturating_sub(a.shared_bytes),
            t.live(),
            State::Kept,
        ),
        (a.shared_bytes, t.shared(), State::Shared),
        (a.garbage_bytes, t.garbage(), State::Garbage),
    ];
    let bw = room.saturating_sub(said.width());
    let mut store = vec![label("store")];
    let (mut used, mut sum) = (0, 0u64);
    for (b, style, state) in parts {
        sum += b;
        let end = ((sum as f64 / total * bw as f64).round() as usize).min(bw);
        if end > used {
            let fill = if t.color {
                "█".to_string()
            } else {
                state.fill().to_string()
            };
            store.push(Span::styled(fill.repeat(end - used), style));
            used = end;
        }
    }
    store.push(Span::styled(said, t.muted()));
    out.push(Line::from(store));

    let gens: usize = app.history.iter().map(|p| p.generations.len()).sum();
    let last = app
        .history
        .iter()
        .filter_map(|p| p.current().and_then(|g| g.created))
        .max();
    let mut hist = vec![Span::styled(
        plural(gens as u64, "generation", "generations"),
        t.heading(),
    )];
    if let Some(c) = last {
        hist.push(Span::styled(
            format!(" · newest {}", ago(now().saturating_sub(c))),
            t.muted(),
        ));
    }
    out.push(Line::from([vec![label("history")], fit(hist)].concat()));
    out
}

/// What a row says of a generation that changed nothing it can name: "same
/// as 3", "the oldest one", "no change", "settings only". `None` when it
/// names what changed.
pub fn quiet_words(g: &Generation) -> Option<String> {
    if let Some(n) = g.same_as {
        return Some(format!("same as {n}"));
    }
    let Some(c) = &g.change else {
        return Some("the oldest one".into());
    };
    if c.packages_changed() || !c.pieces.is_empty() || !c.under.is_empty() {
        return None;
    }
    Some(match (c.new_paths, c.gone_paths) {
        (0, 0) => "no change".into(),
        // A system's services and files were compared too.
        _ if c.pieces_read => "settings only".into(),
        _ => "same versions".into(),
    })
}

/// What a generation changed, in a few coloured words that fit `w`.
pub fn change_words(
    t: &Theme,
    g: &Generation,
    w: usize,
    mine: Option<&BTreeSet<String>>,
) -> Vec<Span<'static>> {
    // Words: shortened at their end, never through a word's middle.
    if let Some(s) = quiet_words(g) {
        return vec![Span::styled(super::find::cut(&s, w), t.muted())];
    }
    let Some(c) = &g.change else {
        return vec![];
    };
    let items = change_items(t, c, mine);
    let total = items.len();
    let mut out = Vec::new();
    let mut used = 0;
    for (i, (_, s, style, _)) in items.into_iter().enumerate() {
        let left = total - i;
        let more = format!("+{left} more");
        // The last one has nothing after it, so no gap to pay for.
        let need = match left {
            1 => s.width(),
            _ => s.width() + 2 + more.width(),
        };
        if used + need > w {
            // Shortened at its end, never through the middle of a word.
            if i == 0 && total > 1 {
                let s = format!("{total} changes");
                out.push(Span::styled(super::find::cut(&s, w), style));
            } else if i == 0 {
                let cut = super::find::cut(&s, w);
                // Only its mark left ("+…"): "1 change" says more.
                let bare = cut.trim_end_matches('…').trim().chars().count() <= 1;
                let cut = if bare && w >= 8 {
                    "1 change".into()
                } else {
                    cut
                };
                out.push(Span::styled(cut, style));
            } else {
                out.push(Span::styled(more, t.muted()));
            }
            break;
        }
        used += s.width() + 2;
        let gap = if left > 1 { "  " } else { "" };
        out.push(Span::styled(format!("{s}{gap}"), style));
    }
    out
}

fn history(t: &Theme, app: &App, w: usize, rows: usize) -> Words {
    let mine = trek_core::installed::your_names(&app.places);
    let selected = app.selected_row();
    let mut lines = Vec::new();
    let mut sel = None;
    for (p, profile) in app.history.iter().enumerate() {
        if p > 0 {
            lines.push(Line::from(""));
        }
        let older = match profile.older() {
            0 => String::new(),
            n => format!("{} to go back to", plural(n as u64, "version", "versions")),
        };
        let free = app.groups.together(p);
        let older = match free.is_empty() {
            true => older,
            false => format!("{older} · {free}"),
        };
        lines.push(section(t, &profile.name, &older, w));
        let last = profile.generations.len() - 1;
        for (i, g) in profile.generations.iter().enumerate() {
            let on = selected
                == Some(&Row::Gen(GenRow {
                    profile: p,
                    index: i,
                    holder: g.holder,
                }));
            let when = match g.created {
                Some(c) if w >= 36 => ago(now().saturating_sub(c)),
                _ => String::new(),
            };
            let (dot, style) = if g.current {
                ("◉", t.current())
            } else {
                ("◉", t.muted())
            };
            let mut line = vec![
                Span::styled(format!("{dot} "), style),
                Span::styled(
                    format!("{:<4}", g.number),
                    if g.current { t.current() } else { t.heading() },
                ),
            ];
            let room = w.saturating_sub(6 + when.width() + 1);
            let state = match () {
                _ if g.starts_next => "  starts next",
                _ if g.running && !g.current => "  running",
                _ if g.booted && !g.current && room >= 30 => "  booted here",
                _ if g.booted && !g.current => "  booted",
                _ => "",
            };
            // The state always shows: the changes get what's left.
            let mut change = change_words(t, g, room.saturating_sub(state.width()), mine.as_ref());
            if !state.is_empty() {
                change.push(Span::styled(state, t.muted()));
            }
            let used: usize = change.iter().map(|s| s.content.width()).sum();
            line.extend(change);
            line.push(Span::raw(" ".repeat((room + 1).saturating_sub(used))));
            line.push(Span::styled(when, t.muted()));
            let at = lines.len();
            let line = Line::from(line);
            lines.push(if on { t.select(line) } else { line });
            // Not what removing it frees: that's next to nothing for each
            // of several that share, and a lot for all of them.
            if rows > 1 && i < last {
                lines.push(Line::from(Span::styled("│", t.border())));
            }
            if on {
                sel = Some((at, lines.len() - 1));
            }
        }
    }
    (lines, sel)
}

/// A divider that names what's under it: "your profile  5 packages ────".
/// The note's parts (" · " between them) go from its end until it fits:
/// a part is said whole or not at all, so a number keeps its unit.
pub fn section(t: &Theme, name: &str, note: &str, w: usize) -> Line<'static> {
    let mut v = vec![Span::styled(format!("{name} "), t.accent())];
    let room = section_room(name, w);
    let mut parts: Vec<&str> = note.split(" · ").filter(|p| !p.is_empty()).collect();
    while parts.join(" · ").width() > room {
        parts.pop();
    }
    if !parts.is_empty() {
        v.push(Span::styled(format!(" {} ", parts.join(" · ")), t.muted()));
    }
    let used: usize = v.iter().map(|s| s.content.width()).sum();
    v.push(Span::styled("─".repeat(w.saturating_sub(used)), t.border()));
    Line::from(v)
}

/// How wide a note `section` shows whole after `name` can be.
pub fn section_room(name: &str, w: usize) -> usize {
    w.saturating_sub(name.width() + 3)
}

/// What is installed: yours, the system's, then everyone else's, in as
/// many columns as fit. Each gets a fair share of the rows; what a short
/// one leaves goes to the next. Biggest first, so what fits is what matters.
fn installed_panel(f: &mut Frame, t: &Theme, places: &[Place], area: Rect) {
    const INDENT: usize = 2;
    let b = block(t, title_line(t, "installed", "2"));
    let inner = b.inner(area);
    f.render_widget(b, area);
    let w = (inner.width as usize).saturating_sub(INDENT);
    let cols = (w / 26).max(1);
    let cw = w / cols;
    let mut lines: Vec<Line> = Vec::new();
    let room = inner.height as usize;
    let n = places.len();
    let all_rows: Vec<usize> = places
        .iter()
        .map(|p| p.items.len().div_ceil(cols))
        .collect();
    for (i, place) in places.iter().enumerate() {
        let items = place.biggest_first();
        // A gap, the heading, and a row, with a line to spare for the
        // ones that don't fit.
        let left = room.saturating_sub(lines.len());
        let last = i + 1 == n;
        if left < 2 + usize::from(i > 0) + usize::from(!last) {
            let more = plural((n - i) as u64, "more group", "more groups");
            lines.push(Line::from(Span::styled(format!("… {more}"), t.muted())));
            break;
        }
        if i > 0 {
            lines.push(Line::from(""));
        }
        lines.push(section(
            t,
            &place.title,
            &place_note(place),
            inner.width as usize,
        ));
        let left = room.saturating_sub(lines.len());
        // What the later ones don't need, or an equal share if that's more.
        let later: usize = all_rows[i + 1..].iter().map(|r| r + 2).sum();
        let share = left.saturating_sub(later).max(left / (n - i)).max(1);
        let rows = items.len().div_ceil(cols).min(share);
        for r in 0..rows {
            let mut line = vec![Span::raw(" ".repeat(INDENT))];
            for c in 0..cols {
                // Down, then across, like a directory listing.
                let Some(item) = items.get(c * rows + r) else {
                    break;
                };
                let hidden = items.len() > rows * cols;
                if hidden && r + 1 == rows && c + 1 == cols {
                    let rest = items.len() - rows * cols + 1;
                    line.push(Span::styled(format!("… {rest} more"), t.muted()));
                    break;
                }
                let name = ellipsize(&item.name, cw - 2);
                let version = item.version.clone();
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

/// A store path by its package's name and version, keeping what part of it
/// it is: `sqlite-3.50.4-doc` → `sqlite 3.50.4-doc`, never `sqlite 3.50.4`,
/// which is another path.
pub fn label(full: &str) -> String {
    let (name, version) = package(full);
    match full.strip_prefix(&format!("{name}-")) {
        Some(rest) if !version.is_empty() => format!("{name} {rest}"),
        _ => full.to_string(),
    }
}

/// The first of `ids` (biggest first), with bars, in as many columns as fit.
pub fn biggest_panel(f: &mut Frame, t: &Theme, d: &Loaded, title: &str, ids: &[u32], area: Rect) {
    let b = block(t, title_line(t, title, ""));
    let inner = b.inner(area);
    f.render_widget(b, area);
    let s = &d.snapshot;
    let Some(&first) = ids.first() else {
        let none = Span::styled("nothing else", t.muted());
        return f.render_widget(Paragraph::new(none), inner);
    };
    let max = s.nar_size[first as usize].max(1) as f64;
    let rows = (inner.height as usize).max(1);
    let fit = (inner.width as usize / 70).max(1);
    let cols = ids.len().div_ceil(rows).clamp(1, fit);
    let areas = Layout::horizontal(vec![Constraint::Fill(1); cols])
        .spacing(3)
        .split(inner);
    for (ids, at) in ids.chunks(rows).zip(areas.iter()) {
        let w = at.width as usize;
        let name_w = (w * 2 / 5).clamp(12, 34);
        let bar_w = w.saturating_sub(name_w + 12);
        let lines: Vec<Line> = ids
            .iter()
            .map(|&p| {
                let size = s.nar_size[p as usize];
                let style = state_style(t, d.analysis.mask[p as usize]);
                let label = match s.twin_hash(p) {
                    Some(h) => format!("{}  {h}…", label(s.display_name(p))),
                    None => label(s.display_name(p)),
                };
                let label = ellipsize(&label, name_w);
                let mut v = vec![Span::raw(format!("{label:<name_w$} "))];
                v.extend(bar(t, &[(size as f64 / max, style)], bar_w));
                v.push(Span::raw(format!(" {:>9}", bytes(size))));
                Line::from(v)
            })
            .collect();
        f.render_widget(Paragraph::new(lines), *at);
    }
}

/// Everything that changed: your packages first, then everything else, each
/// in order of name; then services and files in /etc. Whether it's yours,
/// with each.
fn change_items(
    t: &Theme,
    c: &Change,
    mine: Option<&BTreeSet<String>>,
) -> Vec<(bool, String, Style, u64)> {
    let yours = |n: &str, inside: Option<&String>| trek_core::update::named_yours(mine, n, inside);
    let mut items: Vec<(bool, &str, String, Style)> = Vec::new();
    for (n, old, new) in &c.updated {
        items.push((
            yours(n, None),
            n,
            format!("~ {n} {old} → {new}"),
            t.current(),
        ));
    }
    items.extend(
        c.added
            .iter()
            .map(|n| (yours(n, None), n.as_str(), format!("+ {n}"), t.live())),
    );
    items.extend(
        c.removed
            .iter()
            .map(|n| (yours(n, None), n.as_str(), format!("− {n}"), t.garbage())),
    );
    for u in &c.under {
        let n = &u.name;
        let (s, style) = match (u.old.is_empty(), u.new.is_empty()) {
            _ if u.old == u.new => (format!("~ {n} rebuilt"), t.current()),
            (true, _) => (format!("+ {n} {}", u.new), t.live()),
            (_, true) => (format!("− {n} {}", u.old), t.garbage()),
            _ => (format!("~ {n} {} → {}", u.old, u.new), t.current()),
        };
        items.push((yours(n, u.inside.as_ref()), n, s, style));
    }
    items.sort_by(|a, b| (!a.0, a.1).cmp(&(!b.0, b.1)));
    // What it brought that's new: nothing for one that went.
    let new = |n: &str, s: &str| match s.starts_with('−') {
        true => 0,
        false => c.new_by.get(n).copied().unwrap_or(0),
    };
    let mut out: Vec<(bool, String, Style, u64)> = items
        .into_iter()
        .map(|(y, n, s, style)| (y, new(n, &s), s, style))
        .map(|(y, b, s, style)| (y, s, style, b))
        .collect();
    out.extend(c.pieces.iter().map(|p| {
        let (mark, style) = super::update::piece_mark(t, p);
        let name = match p.kind {
            PieceKind::Service => p.name.trim_end_matches(".service").to_string(),
            PieceKind::File => format!("/etc/{}", p.name),
        };
        (false, format!("{mark} {name}"), style, 0)
    }));
    out
}

/// What a generation changed, for the inspector: at most `room` lines.
pub fn change_card(
    t: &Theme,
    g: &Generation,
    before: Option<u32>,
    w: usize,
    room: usize,
    mine: Option<&BTreeSet<String>>,
) -> Vec<CardLine<'static>> {
    let mut out = vec![];
    // What the timeline's bar shows as new, said here too: a narrow
    // screen has no room for the map.
    if let (Some(c), None, Some(n)) = (&g.change, g.same_as, before) {
        let s = match c.new_bytes {
            0 => format!("nothing, all was in generation {n}"),
            b => format!("{}, not in generation {n}", bytes(b)),
        };
        out.push(super::inspector::kv(t, "new here", s));
    }
    out.extend([
        CardLine::from(""),
        CardLine::heading(Span::styled("what changed", t.heading())),
    ]);
    let c = match &g.change {
        Some(c)
            if g.same_as.is_none()
                && (c.packages_changed() || !c.pieces.is_empty() || !c.under.is_empty()) =>
        {
            c
        }
        _ => {
            out.push(CardLine::from(change_words(t, g, w, mine)));
            if g.same_as.is_none() && g.change.is_some() && !g.current {
                let s = "d compares it with the current one";
                out.push(CardLine::from(Span::styled(s, t.muted())));
            }
            return out;
        }
    };
    let items = change_items(t, c, mine);
    let room = room.saturating_sub(3).max(2);
    let shown = if items.len() <= room {
        items.len()
    } else {
        room - 1
    };
    // Headed only when there are both.
    let both = mine.is_some() && items.iter().any(|i| i.0) && items.iter().any(|i| !i.0);
    let mut was = None;
    for (yours, s, style, new) in items.iter().take(shown) {
        if both && was != Some(*yours) {
            let head = if *yours {
                "your packages"
            } else {
                "everything else"
            };
            out.push(CardLine::from(Span::styled(head, t.muted())));
            was = Some(*yours);
        }
        // What it brought, at the right when there's room for both.
        let size = match *new {
            0 => String::new(),
            b => format!("{} new", bytes(b)),
        };
        match size.is_empty() || s.width() + 2 + size.width() > w {
            true => out.push(CardLine::from(Span::styled(ellipsize(s, w), *style))),
            false => {
                let gap = " ".repeat(w - s.width() - size.width());
                out.push(CardLine::from(vec![
                    Span::styled(s.clone(), *style),
                    Span::raw(gap),
                    Span::styled(size, t.muted()),
                ]));
            }
        }
    }
    if shown < items.len() {
        out.push(CardLine::from(Span::styled(
            format!("… {} more · d lists them all", items.len() - shown),
            t.muted(),
        )));
    }
    if c.rebuilt > 0 {
        let s = format!(
            "and {} rebuilt at the same version: {} new",
            plural(c.rebuilt as u64, "package", "packages"),
            bytes(c.rebuilt_bytes)
        );
        out.push(CardLine::from(Span::styled(s, t.muted())));
    }
    // The rest of what's new: no one change's alone.
    let named: u64 = items.iter().map(|i| i.3).sum::<u64>() + c.rebuilt_bytes;
    let rest = c.new_bytes.saturating_sub(named);
    if rest > 0 && named > 0 {
        let s = format!(
            "and {} new that several need, or the generation itself",
            bytes(rest)
        );
        out.push(CardLine::from(Span::styled(s, t.muted())));
    }
    out
}

/// The panel under the generations list: everything one of them changed.
pub fn change_panel(
    f: &mut Frame,
    t: &Theme,
    name: &str,
    g: &Generation,
    area: Rect,
    mine: Option<&BTreeSet<String>>,
) {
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
    let pieces = |kind| -> Vec<String> {
        let of = c.pieces.iter().filter(|p| p.kind == kind);
        of.map(|p| format!("{} {}", super::update::piece_mark(t, p).0, p.name))
            .collect()
    };
    let items = change_items(t, c, mine);
    let packages = |yours: bool| -> Vec<String> {
        let of = items.iter().take(items.len() - c.pieces.len());
        of.filter(|i| i.0 == yours).map(|i| i.1.clone()).collect()
    };
    let groups: Vec<(&str, Style, Vec<String>)> = [
        (
            if mine.is_some() {
                "your packages"
            } else {
                "packages"
            },
            t.heading(),
            packages(true),
        ),
        (
            if mine.is_some() {
                "everything else"
            } else {
                "packages"
            },
            t.heading(),
            packages(false),
        ),
        ("services", t.heading(), pieces(PieceKind::Service)),
        ("files in /etc", t.heading(), pieces(PieceKind::File)),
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
        let s = match c.pieces_read {
            true => {
                "The same packages, services and files in /etc. What changed is another setting, \
                 or what the packages need."
            }
            false => {
                "The same packages at the same versions. Something they're made of, or a file, is \
                 different."
            }
        };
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

#[cfg(test)]
mod tests {
    use super::*;
    use trek_core::rebuild::{Piece, What};

    #[test]
    fn settings_say_what_they_changed() {
        let t = Theme::new(false, false);
        let mut g = Generation {
            number: 2,
            holder: 0,
            root: 0,
            created: None,
            current: false,
            booted: false,
            running: false,
            starts_next: false,
            same_as: None,
            change: Some(Change {
                new_paths: 3,
                ..Change::default()
            }),
            home_manager: false,
        };
        let words = |g: &Generation, w| Line::from(change_words(&t, g, w, None)).to_string();
        // A profile's: nothing but its packages was compared.
        assert_eq!(words(&g, 40), "same versions");
        g.change.as_mut().unwrap().pieces_read = true;
        assert_eq!(words(&g, 40), "settings only");
        // Exactly like an older one: only that is said, and found.
        g.same_as = Some(1);
        assert_eq!(quiet_words(&g).as_deref(), Some("same as 1"));
        g.same_as = None;
        let piece = |kind, name: &str, what| Piece {
            kind,
            name: name.into(),
            what,
            on_change: None,
        };
        g.change.as_mut().unwrap().pieces = vec![
            piece(PieceKind::Service, "sshd.service", What::Changed),
            piece(PieceKind::File, "ssh/sshd_config", What::Added),
        ];
        assert_eq!(words(&g, 40).trim(), "~ sshd  + /etc/ssh/sshd_config");
        let card: Vec<String> = change_card(&t, &g, Some(1), 40, 9, None)
            .iter()
            .map(|l| l.line.to_string())
            .collect();
        assert!(card.contains(&"~ sshd".to_string()), "{card:?}");
        // What each change brought, and what is no one change's: together,
        // what the timeline's bar shows as new.
        let c = g.change.as_mut().unwrap();
        c.added = vec!["git".into()];
        c.new_by = [("git".to_string(), 3 << 20)].into();
        c.new_bytes = 4 << 20;
        let card = |g: &Generation, w| -> Vec<String> {
            let card = change_card(&t, g, Some(1), w, 9, None);
            card.iter().map(|l| l.line.to_string()).collect()
        };
        let at40 = card(&g, 40);
        assert_eq!(
            at40[0].split_whitespace().collect::<Vec<_>>().join(" "),
            "new here 4.0 MiB, not in generation 1"
        );
        assert!(
            at40.contains(&format!("+ git{}3.0 MiB new", " ".repeat(24))),
            "{at40:?}"
        );
        assert!(
            at40.iter()
                .any(|l| l.starts_with("and 1.0 MiB new that several need")),
            "{at40:?}"
        );
        // Too narrow for both: the name keeps the room.
        assert!(
            card(&g, 14).contains(&"+ git".to_string()),
            "{:?}",
            card(&g, 14)
        );
    }

    #[test]
    fn a_headings_note_loses_whole_parts_never_half_of_one() {
        let t = Theme::new(true, true);
        let note = "1 version to go back to · all 3 old ones: 3.1 GiB";
        let at = |w| section(&t, "system", note, w).to_string();
        assert!(at(80).contains("3.1 GiB"), "{}", at(80));
        let s = at(40);
        assert!(
            s.contains("1 version to go back to ") && !s.contains("3.1"),
            "{s}"
        );
        let s = at(20);
        assert!(!s.contains("version") && !s.contains('…'), "{s}");
    }

    #[test]
    fn a_part_of_a_package_is_called_that_part() {
        assert_eq!(label("sqlite-3.50.4-doc"), "sqlite 3.50.4-doc");
        assert_eq!(label("bind-9.20.23-host"), "bind 9.20.23-host");
        assert_eq!(label("git-2.51.2"), "git 2.51.2");
        assert_eq!(label("nix-info"), "nix-info");
    }
}
