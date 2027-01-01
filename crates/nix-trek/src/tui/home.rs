//! Home: one screen that says how this machine is doing, in the same panes
//! as every page: what to choose from on the left, the map on the right.

use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use std::collections::{BTreeSet, HashMap};
use trek_core::format::{ago, bytes, count, ellipsize, plural};
use trek_core::history::{Change, Generation, package};
use trek_core::insights::Level;
use trek_core::load::{Loaded, now};
use trek_core::rebuild::PieceKind;
use unicode_width::UnicodeWidthStr;

use super::app::{App, Row};
use super::help::wrap;
use super::inspector::CardLine;
use super::rows::state_style;
use super::theme::Theme;
use super::treemap::{self, Highlight};
use super::ui::{block, panes};
use trek_core::installed::Place;

pub fn draw(f: &mut Frame, app: &mut App, area: Rect) {
    let Some(d) = app.data.clone() else { return };
    let t = app.theme;
    // Home has no inspector: `i` on another page doesn't change it.
    let p = panes(area, None, true);
    // Wide, the panels that grow share the height and those that don't sit
    // under the map: on the left status, generations (all, if they fit)
    // and biggest paths in the rest; on the right the map, and under it
    // installed and config, as tall as they are. No blank is left over.
    let wide = p.map.zip(p.about).filter(|(m, a)| m.x == a.x);

    let (list, w) = (p.list, p.list.width as usize - 4);
    let (know, know_rows) = knowing(&t, app, &d, w, list.height >= 16);
    // Where the status lines were drawn, to be clicked.
    let clicks;
    let profiles = app
        .history
        .iter()
        .filter(|p| !p.generations.is_empty())
        .count();
    let room = list.height as usize;
    let places = app.places.clone();
    // Your own profile, when ~/.nix-profile points nowhere: said here as
    // on the installed and generations pages.
    let missing = trek_core::installed::no_profile(&d).is_some();
    let cost = trek_core::installed::config_cost(&places);
    // Where the cursor is among a panel's items, if it's in that panel.
    let level = app.level();
    let at = |items: fn(&Row) -> bool| {
        let all = level.rows.iter().filter(|r| items(r)).count();
        let upto = level.rows.iter().take(level.selected + 1);
        let on = level.rows.get(level.selected).is_some_and(items);
        on.then(|| (upto.filter(|r| items(r)).count(), all))
    };
    let every = at(Row::selectable);
    let insights = at(|r| matches!(r, Row::Insight(_)));
    let items = level.rows.iter().filter(|r| r.selectable()).count();
    let least = (2 * profiles).saturating_sub(1);
    let shown;
    // Narrow: installed and config go under the generations, when they fit.
    let mut under = false;
    if know.0.len() + least + 4 > room {
        // Not enough room for both: one after the other, scrolling.
        let hist = history(&t, app, w, least);
        let (mut lines, mut sel) = know;
        lines.push(Line::from(""));
        lines.extend(hist);
        // Nothing below the status can be selected: on its last line, the
        // rest comes into view, as far as that line stays in it.
        let last = every.is_some_and(|(n, of)| n == of);
        if let (true, Some((a, _))) = (last, sel) {
            let end = lines.len() - 1;
            sel = Some((a, end.min(a + room.saturating_sub(3))));
        }
        shown = (room.saturating_sub(2), lines.len());
        clicks = words(f, &t, list, ("home", ""), (lines, sel), every, &know_rows);
    } else if wide.is_some() {
        let kh = know.0.len() + 2;
        let left = room - kh;
        // The generations as far as they go, biggest paths what's left
        // when that's enough for a few.
        const BIG: usize = 8;
        let all = history(&t, app, w, usize::MAX).len();
        let hist_room = match left.saturating_sub(BIG + 2) {
            n if n >= least + 2 => all.min(n - 2),
            _ => left - 2,
        };
        let hist = history(&t, app, w, hist_room);
        shown = (room.saturating_sub(4), know.0.len() + hist.len());
        // Too little left for the biggest paths: the generations reach the
        // bottom instead of a blank under them.
        let big = left.saturating_sub(hist.len() + 2) >= BIG / 2 + 2;
        let [gh, bh] = grow_unless(big, hist.len() + 2);
        let [k, g, b] = Layout::vertical([Constraint::Length(kh as u16), gh, bh]).areas(list);
        clicks = words(f, &t, k, ("status", ""), know, insights, &know_rows);
        words(f, &t, g, ("generations", "3"), (hist, None), None, &[]);
        if big {
            let all = biggest_paths(app.store_map(), &d);
            biggest_panel(f, &t, &d, "biggest paths", &all, b);
        }
    } else {
        let kh = know.0.len() + 2;
        let left = room - kh;
        let inst = installed_lines(&t, &places, missing, w, usize::MAX).len() + 2;
        let config = config_lines(&t, &cost, app.yours.read.as_deref(), w);
        let ch = if config.is_empty() {
            0
        } else {
            config.len() + 2
        };
        under = left >= least + 2 + inst;
        let with_config = under && ch > 0 && left >= least + 2 + inst + ch;
        let hist_room = left - 2 - if under { inst } else { 0 } - if with_config { ch } else { 0 };
        let hist = history(&t, app, w, hist_room);
        shown = (room.saturating_sub(4), know.0.len() + hist.len());
        // With nothing under them, the generations reach the bottom
        // instead of a blank under them.
        let [gh, ih] = grow_unless(under, hist.len() + 2);
        let [k, g, i, c] = Layout::vertical([
            Constraint::Length(kh as u16),
            gh,
            ih,
            Constraint::Length(if with_config { ch as u16 } else { 0 }),
        ])
        .areas(list);
        clicks = words(f, &t, k, ("status", ""), know, insights, &know_rows);
        words(f, &t, g, ("generations", "3"), (hist, None), None, &[]);
        if under {
            installed_panel(f, &t, &places, missing, i);
        }
        if with_config {
            config_panel(f, &t, config, c);
        }
    }
    // A page is as many items as the lines on screen hold, as they're drawn.
    app.page = (shown.0 * items / shown.1.max(1)).max(1);
    app.hits.extend(clicks);

    if let Some((map, about)) = wide {
        // The right column: the map, then installed and config as tall as
        // they are, as long as the map keeps a good share.
        let right = Rect {
            height: about.y + about.height - map.y,
            ..map
        };
        let rw = (right.width as usize).saturating_sub(4);
        let inst = installed_lines(&t, &places, missing, rw, usize::MAX).len() as u16 + 2;
        let config = config_lines(&t, &cost, app.yours.read.as_deref(), rw);
        let ch = if config.is_empty() {
            0
        } else {
            config.len() as u16 + 2
        };
        let keep = right.height / 2;
        let (inst, ch) = match () {
            _ if inst + ch + keep <= right.height => (inst, ch),
            _ if inst + keep <= right.height => (inst, 0),
            _ => (0, 0),
        };
        let [m, i, c] = Layout::vertical([
            Constraint::Fill(1),
            Constraint::Length(inst),
            Constraint::Length(ch),
        ])
        .areas(right);
        map_panel(f, &t, app, &d, m);
        if inst > 0 {
            installed_panel(f, &t, &places, missing, i);
        }
        if ch > 0 {
            config_panel(f, &t, config, c);
        }
        return;
    }
    if let Some(map) = p.map {
        map_panel(f, &t, app, &d, map);
    }
    let (Some(about), Some(_)) = (p.about, p.map) else {
        return;
    };
    let mut big = |f: &mut Frame, area| {
        let all = biggest_paths(app.store_map(), &d);
        biggest_panel(f, &t, &d, "biggest paths", &all, area);
    };
    if under {
        big(f, about);
    } else if about.width >= 100 {
        let [a, b] = Layout::horizontal([Constraint::Fill(1), Constraint::Fill(1)]).areas(about);
        installed_panel(f, &t, &places, missing, a);
        big(f, b);
    } else {
        installed_panel(f, &t, &places, missing, about);
    }
}

/// A panel `h` tall and the room under it for another; when there is
/// none (`!other`), the panel takes that room too.
fn grow_unless(other: bool, h: usize) -> [Constraint; 2] {
    match other {
        true => [Constraint::Length(h as u16), Constraint::Fill(1)],
        false => [Constraint::Fill(1), Constraint::Length(0)],
    }
}

/// The config panel, its lines in `area`.
fn config_panel(f: &mut Frame, t: &Theme, lines: Vec<Line<'static>>, area: Rect) {
    let b = block(t, title_line(t, "config", "5"));
    let inner = b.inner(area);
    f.render_widget(b, area);
    f.render_widget(Paragraph::new(lines), inner);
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
/// selection is among the panel's items, and how many there are; `rows`,
/// which of its lines are rows of the list (by the row's index): where
/// each was drawn is given back, to be clicked.
fn words(
    f: &mut Frame,
    t: &Theme,
    area: Rect,
    title: (&str, &str),
    w: Words,
    at: Option<(usize, usize)>,
    rows: &[(usize, usize)],
) -> Vec<(Rect, super::app::Hit)> {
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
    // The generations' bars are the timeline's: its colours, explained.
    let mut b = match title.0 {
        "generations" => {
            super::timeline::with_legend(t, title_line(t, title.0, title.1).spans, area.width)
        }
        _ => block(t, title_line(t, title.0, title.1)),
    };
    if more || skip > 0 {
        // As on every list: where the cursor is, of how many.
        let down = if more { "↓ " } else { "" };
        let said = match at {
            Some((n, of)) => format!(" {down}{n}/{of} "),
            None => format!(" {down}more "),
        };
        b = b.title_bottom(Line::from(Span::styled(said, t.muted())).right_aligned());
    }
    let inside = b.inner(area);
    let shown: Vec<Line> = lines.into_iter().skip(skip).take(room).collect();
    f.render_widget(Paragraph::new(shown).block(b), area);
    (rows.iter())
        .filter(|&&(line, _)| (skip..skip + room).contains(&line))
        .map(|&(line, row)| {
            let at = Rect {
                y: inside.y + (line - skip) as u16,
                height: 1,
                ..inside
            };
            (at, super::app::Hit::Row(row))
        })
        .collect()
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

/// "█ kept  █ shared  █ garbage": plain swatches, as help's are, since
/// `■` is the shape of a group of paths; without colour, the fills the
/// map draws them with: "▓ kept  ▒ shared  ░ garbage".
fn legend(t: &Theme) -> Line<'static> {
    use super::treemap::State;
    let key = |s: Style, state: State| match t.color {
        true => Span::styled("█ ", s),
        false => Span::raw(format!("{} ", state.fill())),
    };
    let mut v = vec![Span::raw(" ")];
    v.push(key(t.live(), State::Kept));
    v.push(Span::styled("kept  ", t.muted()));
    v.push(key(t.shared(), State::Shared));
    v.push(Span::styled("shared  ", t.muted()));
    v.push(key(t.garbage(), State::Garbage));
    v.push(Span::styled("garbage ", t.muted()));
    Line::from(v)
}

/// A map's frame: the title, and the legend if it fits beside it.
pub fn with_legend(
    t: &Theme,
    title: Vec<Span<'static>>,
    w: u16,
) -> ratatui::widgets::Block<'static> {
    super::ui::with_legend(t, Line::from(title), legend(t), w)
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
    let boxes = treemap::draw(f, t, d, inner, app.store_map(), Highlight::default());
    let hits = boxes
        .into_iter()
        .map(|(at, p)| (at, super::app::Hit::Path(p)));
    app.hits.extend(hits);
}

/// The glance at the top, if there's room for it, then what's worth a
/// look: a line each, and what the selected one means under it.
/// With which of its lines are rows of the list, by the row's index.
fn knowing(t: &Theme, app: &App, d: &Loaded, w: usize, room: bool) -> (Words, Vec<(usize, usize)>) {
    let selected = app.selected_row();
    let mut lines = Vec::new();
    if room {
        lines.extend(glance(t, app, d, w));
        if !app.insights.is_empty() {
            lines.push(Line::from(""));
        }
    }
    let mut sel = None;
    let mut rows = Vec::new();
    for (i, n) in app.insights.iter().enumerate() {
        let on = selected == Some(&Row::Insight(i));
        let start = lines.len();
        if let Some(row) = app.level().rows.iter().position(|r| *r == Row::Insight(i)) {
            rows.push((start, row));
        }
        let (mark, style) = match n.level {
            Level::Warn => ("▲", t.warn()),
            // Grey: blue is the current generation's alone.
            Level::Info => ("→", t.muted()),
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
    ((lines, sel), rows)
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
/// as 3", "first", "no change", "settings only". `None` when it
/// names what changed. A profile's first generation is "first", which
/// its all-new bar agrees with; the oldest one kept after older ones were
/// deleted is "oldest kept", as its bar is all new only because what came
/// before it is gone.
/// A generation with nothing before it: the first, or the oldest kept.
const FIRST_OR_OLDEST: [&str; 2] = ["first", "oldest kept"];

pub fn quiet_words(g: &Generation) -> Option<String> {
    if let Some(n) = g.same_as {
        return Some(format!("same as {n}"));
    }
    let Some(c) = &g.change else {
        return Some(FIRST_OR_OLDEST[usize::from(g.number != 1)].into());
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
        return vec![Span::styled(trek_core::format::cut_words(&s, w), t.muted())];
    }
    let Some(c) = &g.change else {
        return vec![];
    };
    // As `change_items` has them, each written out only when reached.
    let order = change_order(c, mine);
    let total = order.len() + c.pieces.len();
    let packages = order.iter().map(|(_, n, did)| {
        let (s, style, _) = said(t, c, n, did);
        (s, style)
    });
    let items = packages.chain(c.pieces.iter().map(|p| piece_said(t, p)));
    let mut out = Vec::new();
    let mut used = 0;
    for (i, (s, style)) in items.enumerate() {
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
                out.push(Span::styled(trek_core::format::cut_words(&s, w), style));
            } else if i == 0 {
                // Never only its mark ("+…"): a name too long loses its
                // middle instead.
                let cut = trek_core::format::cut_words(&s, w);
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

/// The fewest cells a panel's bar is cut to, to give a name its words.
const MIN_BAR: usize = 16;

/// A line a profile: its newest generation's number, then a bar as on the
/// generations page (as long as what it needs in all, what the one before
/// didn't have in the accent) with what it changed written on it, then
/// when. With `room` lines to fill, the older ones under it too, newest
/// first, a profile at a time in turn: as many as fit.
fn history(t: &Theme, app: &App, w: usize, room: usize) -> Vec<Line<'static>> {
    let mine = trek_core::installed::your_names(&app.places);
    let mut lines = Vec::new();
    // A name whole while the bar keeps `MIN_BAR` cells ("your profile",
    // not "your …ofile"); past that it loses its middle.
    let names = app.history.iter().map(|p| p.name.width());
    let room_w = w.saturating_sub(2 + 4 + MIN_BAR).max(w / 4);
    let name_w = names.max().unwrap_or(0).min(16).min(room_w);
    let d = app.data.as_ref();
    let total = |g: &Generation| d.map_or(0, |d| d.analysis.holders[g.holder].closure_bytes);
    // How many of each: one, then one more each in turn while there's room.
    let mut shown: Vec<usize> = app
        .history
        .iter()
        .map(|p| p.generations.len().min(1))
        .collect();
    // A blank line between profiles.
    let gaps = shown.iter().filter(|&&n| n > 0).count().saturating_sub(1);
    let mut left = room.saturating_sub(shown.iter().sum::<usize>() + gaps);
    while left > 0 {
        let mut more = false;
        for (p, profile) in app.history.iter().enumerate() {
            if left > 0 && shown[p] < profile.generations.len() {
                shown[p] += 1;
                left -= 1;
                more = true;
            }
        }
        if !more {
            break;
        }
    }
    // The date only where the bar keeps room for words.
    let head = name_w + 2 + 4;
    let dated = w.saturating_sub(head + 14) >= 30;
    let when_w = if dated { 13 } else { 0 };
    let bar_w = w.saturating_sub(head + when_w);
    for (p, profile) in app.history.iter().enumerate() {
        if !lines.is_empty() && shown[p] > 0 {
            lines.push(Line::from(""));
        }
        let max = profile
            .generations
            .iter()
            .map(total)
            .max()
            .unwrap_or(0)
            .max(1);
        for (i, g) in profile.generations.iter().take(shown[p]).enumerate() {
            let all = total(g);
            let new = g.change.as_ref().map_or(all, |c| c.new_bytes).min(all);
            // Without colour the words go after the bar: it gets a third.
            let scale = match t.color {
                true => bar_w,
                false => (bar_w / 3).clamp(6, 24).min(bar_w),
            };
            let cells = |b: u64| ((b as f64 / max as f64) * scale as f64).round() as usize;
            let filled = cells(all).clamp(1, scale.max(1));
            let fresh = cells(new).min(filled);
            let name = match i {
                0 => ellipsize(&profile.name, name_w),
                _ => String::new(),
            };
            let head_line = Line::from(vec![
                Span::styled(format!("{name:<name_w$}  "), t.accent()),
                Span::styled(
                    format!("{:<4}", g.number),
                    if g.current { t.current() } else { t.muted() },
                ),
            ]);
            let mut line = head_line.spans;
            let state = match () {
                _ if g.starts_next => "  starts next",
                _ if g.current => "",
                _ if g.running => "  running",
                _ if g.booted => "  booted",
                _ if i == 0 => "  not in use",
                _ => "",
            };
            // Words on the bar, a cell in from each end; on one too short
            // for any, after it.
            // Words on the bar need colour behind them; without it the bar
            // is drawn in two shapes, the words after it.
            let inside = filled >= 9 && t.color;
            let room = match inside {
                true => filled - 2,
                false => bar_w.saturating_sub(filled + 1),
            };
            let words = change_words(t, g, room.saturating_sub(state.width()), mine.as_ref());
            let mut text: String = words.iter().map(|s| s.content.as_ref()).collect();
            text.push_str(state);
            let text = ellipsize(&text, room);
            // Deep shades, so white words read on them; every other row a
            // little deeper still, so bars on rows next to each other
            // stay apart (in a 256-colour terminal too: see `sunk`).
            let deep = if i % 2 == 0 { 0.38 } else { 0.70 };
            let (old_bg, new_bg) = (sunk(t, t.current, deep), sunk(t, t.accent, deep));
            let ink = Style::new().fg(t.bar_ink);
            // Without colour, the shapes alone.
            let cell_style = |j: usize| -> Style {
                match t.color {
                    true => ink.bg(if j < filled - fresh { old_bg } else { new_bg }),
                    false => Style::new(),
                }
            };
            // The bar, cell by cell, in runs of one style.
            let chars: Vec<char> = text.chars().collect();
            let mut run = String::new();
            let mut run_style = None;
            for j in 0..filled {
                let c = match inside {
                    true if j >= 1 && j - 1 < chars.len() => chars[j - 1],
                    // Without colour, the two parts by shape, as the map's
                    // legend draws them.
                    _ if !t.color && j < filled - fresh => '▇',
                    _ if !t.color => crate::style::NEW_FILL,
                    _ => ' ',
                };
                let style = cell_style(j);
                if run_style.is_some_and(|s| s != style) {
                    line.push(Span::styled(std::mem::take(&mut run), run_style.unwrap()));
                }
                run_style = Some(style);
                run.push(c);
            }
            if let Some(s) = run_style {
                line.push(Span::styled(run, s));
            }
            let mut wrote = filled;
            if !inside {
                line.push(Span::raw(" "));
                line.extend(words);
                if !state.is_empty() {
                    line.push(Span::styled(state, t.muted()));
                }
                wrote = filled + 1 + text.width();
            }
            if dated {
                let when = g
                    .created
                    .map(|c| ago(now().saturating_sub(c)))
                    .unwrap_or_default();
                line.push(Span::raw(" ".repeat(bar_w.saturating_sub(wrote))));
                line.push(Span::styled(format!("{when:>when_w$}"), t.muted()));
            }
            lines.push(Line::from(line));
        }
    }
    // No profile has any: said, as the generations page says it, rather
    // than an empty panel.
    if lines.is_empty() && d.is_some() && room > 0 {
        lines.push(Line::from(Span::styled("no generations found", t.muted())));
    }
    lines
}

/// A colour taken toward the theme's background by `k` (0 to 1); in a
/// 256-colour terminal the nearest of its cube; with the terminal's own
/// colours, as it is.
fn sunk(t: &Theme, c: Color, k: f64) -> Color {
    // The terminal's own colours can't be mixed: the deeper rows take the
    // colour's other half of the 16 (blue and bright blue), so bars on
    // rows next to each other still stay apart.
    if let Some(n) = crate::tui::ansi_number(c) {
        return match k > 0.5 {
            true => other_half(n),
            false => c,
        };
    }
    t.toward_background(c, k)
}

/// One of the terminal's 16 colours, in its other half: normal for
/// bright, bright for normal.
fn other_half(n: u8) -> Color {
    crate::tui::ANSI16[((n + 8) % 16) as usize]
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

/// What is installed, by where it came from: how many packages each place
/// has, as a bar, then what the lists hide (several versions, several
/// places). Page 2 lists them.
fn installed_panel(f: &mut Frame, t: &Theme, places: &[Place], missing: bool, area: Rect) {
    let b = block(t, title_line(t, "installed", "2"));
    let inner = b.inner(area);
    f.render_widget(b, area);
    let lines = installed_lines(
        t,
        places,
        missing,
        inner.width as usize,
        inner.height as usize,
    );
    f.render_widget(Paragraph::new(lines), inner);
}

/// The installed panel's lines, `w` wide, at most `room` of them; with
/// `missing`, a last place saying your own profile isn't there yet.
fn installed_lines(
    t: &Theme,
    places: &[Place],
    missing: bool,
    w: usize,
    room: usize,
) -> Vec<Line<'static>> {
    use trek_core::installed::NoProfile;
    let mut lines: Vec<Line> = Vec::new();
    let most = places
        .iter()
        .map(|p| p.items.len())
        .max()
        .unwrap_or(0)
        .max(1);
    // "2 packages", not a bare "2": every number says what it counts.
    let counted = |n: usize| plural(n as u64, "package", "packages");
    let count_w = places
        .iter()
        .map(|p| counted(p.items.len()).width())
        .max()
        .unwrap_or(0);
    // A name whole while the bar keeps `MIN_BAR` cells ("your system
    // config", not "your sy… config"), less the four its count's word
    // takes ("packages"); past that it loses its middle.
    let room_w = w.saturating_sub(2 + count_w + 2 + MIN_BAR - 4).max(w / 3);
    let name_w = places
        .iter()
        .map(|p| p.title.width())
        .chain(missing.then(|| NoProfile::TITLE.width()))
        .max()
        .unwrap_or(0)
        .min(room_w);
    let bar_w = w.saturating_sub(name_w + 2 + count_w + 2);
    for p in places {
        let n = p.items.len();
        let mut line = vec![
            Span::styled(
                format!("{:<name_w$}  ", ellipsize(&p.title, name_w)),
                t.accent(),
            ),
            Span::raw(format!("{:>count_w$}  ", counted(n))),
        ];
        // At least a sliver, so one package isn't nothing.
        let share = (n as f64 / most as f64).max(if n > 0 {
            0.5 / bar_w.max(1) as f64
        } else {
            0.0
        });
        // A count, no state: grey, as blue means current.
        line.extend(bar(t, &[(share, t.muted())], bar_w));
        lines.push(Line::from(line));
    }
    if missing {
        lines.push(Line::from(vec![
            Span::styled(
                format!("{:<name_w$}  ", ellipsize(NoProfile::TITLE, name_w)),
                t.accent(),
            ),
            Span::styled(NoProfile::NOTE, t.muted()),
        ]));
    }
    let known = trek_core::installed::notable(places);
    let facts = [
        (known.versions, "in more than one version"),
        (known.places, "installed in more than one place"),
    ];
    let facts: Vec<_> = facts.into_iter().filter(|(v, _)| !v.is_empty()).collect();
    if !facts.is_empty() && lines.len() + 1 + facts.len() <= room {
        lines.push(Line::from(""));
        for (names, what) in facts {
            let lead = format!("{} {what}: ", names.len());
            let left = w.saturating_sub(lead.width());
            let mut said = String::new();
            for (i, n) in names.iter().enumerate() {
                let more = names.len() - i;
                let next = if said.is_empty() {
                    n.clone()
                } else {
                    format!("{said}, {n}")
                };
                let tail = if more > 1 {
                    format!(", +{} more", more - 1)
                } else {
                    String::new()
                };
                if next.width() + tail.width() > left {
                    said = match said.is_empty() {
                        // One name, cut, rather than none.
                        true => ellipsize(&next, left.saturating_sub(tail.width()).max(4)) + &tail,
                        false => format!("{said}, +{more} more"),
                    };
                    break;
                }
                said = next;
            }
            lines.push(Line::from(vec![
                Span::styled(lead, t.muted()),
                Span::raw(said),
            ]));
        }
    }
    if places.is_empty() {
        lines = vec![Line::from(Span::styled("no profiles found", t.muted()))];
    }
    lines
}

/// The config panel's lines, `w` wide: what each file lists and each
/// setting switches on brings onto the disk, a bar each, against what NixOS
/// adds by itself; then, when the config has been read whole, how many of
/// its settings are already the default or worth a look. Nothing when no
/// config is known.
fn config_lines(
    t: &Theme,
    cost: &trek_core::installed::ConfigCost,
    read: Option<&trek_core::config::YourConfig>,
    w: usize,
) -> Vec<Line<'static>> {
    if cost.asks.is_empty() {
        return vec![];
    }
    // A file each, with what it brings in all, and its settings under it.
    let files = cost.by_file();
    let names = files.iter().flat_map(|f| {
        let settings = f.settings.iter().filter_map(|a| a.setting.as_ref());
        std::iter::once(f.file.width()).chain(settings.map(|s| s.width() + 2))
    });
    let nixos = "NixOS by itself";
    let label_w = names.chain([nixos.width()]).max().unwrap_or(0).min(w / 2);
    let most = files
        .iter()
        .map(|f| f.bytes)
        .chain([cost.nixos_bytes])
        .max()
        .unwrap_or(1)
        .max(1);
    let size_w = 9;
    let bar_w = w.saturating_sub(label_w + 2 + size_w + 1);
    let row = |name: String, b: u64, style: Style| {
        let share = (b as f64 / most as f64).max(if b > 0 {
            0.5 / bar_w.max(1) as f64
        } else {
            0.0
        });
        let mut v = vec![Span::styled(
            format!("{:<label_w$}  ", ellipsize(&name, label_w)),
            style,
        )];
        // A size, no state: grey, as blue means current.
        v.extend(bar(t, &[(share, t.muted())], bar_w));
        v.push(Span::raw(format!(" {:>size_w$}", bytes(b))));
        Line::from(v)
    };
    let mut lines: Vec<Line> = Vec::new();
    for f in &files {
        lines.push(row(f.file.to_string(), f.bytes, t.accent()));
        for a in &f.settings {
            let name = format!("  {}", a.setting.as_deref().unwrap_or_default());
            lines.push(row(name, a.bytes, t.heading()));
        }
    }
    lines.push(row(nixos.into(), cost.nixos_bytes, t.muted()));
    if let Some(c) = read {
        let all = c.files.iter().flat_map(|f| &f.settings);
        let (n, default, look) = all.fold((0, 0, 0), |(n, d, l), s| {
            (
                n + 1,
                d + usize::from(s.as_normal),
                l + usize::from(s.idle.is_some()),
            )
        });
        let mut said = vec![plural(n as u64, "setting", "settings")];
        if default > 0 {
            said.push(format!("{default} already the default"));
        }
        if look > 0 {
            said.push(format!(
                "{look} {} to do nothing",
                if look == 1 { "seems" } else { "seem" }
            ));
        }
        lines.push(Line::from(""));
        lines.push(Line::from(Span::styled(said.join(" · "), t.muted())));
    }
    lines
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

/// A name in `w` columns, after it the start of its hash when another row
/// of its panel has the same name. The hash stays whole and the name gives way, losing
/// what's in brackets first: "nix-trek  rywb…", not "nix-trek …)  rywb…",
/// as the hash is what tells the two apart.
pub(super) fn with_hash(name: &str, hash: Option<&str>, w: usize) -> String {
    match hash {
        Some(h) => {
            let tag = trek_core::store::hash_tag(h);
            match w.checked_sub(tag.width()).filter(|&n| n >= 4) {
                Some(n) => format!("{}{tag}", trek_core::format::brief(name, n)),
                None => ellipsize(&format!("{name}{tag}"), w),
            }
        }
        None => trek_core::format::brief(name, w),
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
    // Lookalikes on the panel get the start of their hash; a name shown
    // once, its name alone, whatever else in the store has it.
    let shown = &ids[..ids.len().min(rows * cols)];
    let hashes: HashMap<u32, &str> = shown
        .iter()
        .zip(s.twin_hashes_among(shown))
        .filter_map(|(&p, h)| Some((p, h?)))
        .collect();
    for (ids, at) in ids.chunks(rows).zip(areas.iter()) {
        let w = at.width as usize;
        let name_w = (w * 2 / 5).clamp(12, 34);
        let bar_w = w.saturating_sub(name_w + 12);
        let lines: Vec<Line> = ids
            .iter()
            .map(|&p| {
                let size = s.nar_size[p as usize];
                let m = d.analysis.mask[p as usize];
                let style = state_style(t, m);
                let label = with_hash(&label(s.display_name(p)), hashes.get(&p).copied(), name_w);
                let mut v = vec![Span::raw(format!("{label:<name_w$} "))];
                let mut b = bar(t, &[(size as f64 / max, style)], bar_w);
                // Without colour, the map's fill for its state: garbage
                // ░, kept ▓, shared ▒, as the legend beside it says.
                if !t.color
                    && let Some(part) = b.first_mut().filter(|s| s.content.starts_with('━'))
                {
                    let i = match m {
                        0 => 2,
                        m if m.count_ones() > 1 => 1,
                        _ => 0,
                    };
                    let cells = part.content.chars().count();
                    part.content = crate::style::FILLS[i].repeat(cells).into();
                }
                v.extend(b);
                v.push(Span::raw(format!(" {:>9}", bytes(size))));
                Line::from(v)
            })
            .collect();
        f.render_widget(Paragraph::new(lines), *at);
    }
}

/// One package a change touched, not yet written out.
enum Did<'a> {
    Updated(&'a str, &'a str, &'a str),
    Added(&'a str),
    Removed(&'a str),
    Under(&'a trek_core::history::Under),
}

/// The packages a change touched, in the order they're told: yours first,
/// then everything else, each in order of name. Whether it's yours, its
/// name, and what happened to it. Written out only when shown (`said`):
/// a generation can change thousands, and a line shows a few.
fn change_order<'a>(
    c: &'a Change,
    mine: Option<&BTreeSet<String>>,
) -> Vec<(bool, &'a str, Did<'a>)> {
    let yours = |n: &str, inside: Option<&String>| trek_core::update::named_yours(mine, n, inside);
    let mut items: Vec<(bool, &str, Did)> = Vec::new();
    for (n, old, new) in &c.updated {
        items.push((yours(n, None), n, Did::Updated(n, old, new)));
    }
    items.extend(
        c.added
            .iter()
            .map(|n| (yours(n, None), n.as_str(), Did::Added(n))),
    );
    items.extend(
        c.removed
            .iter()
            .map(|n| (yours(n, None), n.as_str(), Did::Removed(n))),
    );
    for u in &c.under {
        items.push((yours(&u.name, u.inside.as_ref()), &u.name, Did::Under(u)));
    }
    items.sort_by(|a, b| (!a.0, a.1).cmp(&(!b.0, b.1)));
    items
}

/// What a change did to one package, in words, its colour, and what it
/// brought that's new (nothing for one that went).
fn said(t: &Theme, c: &Change, name: &str, did: &Did) -> (String, Style, u64) {
    let (s, style) = match did {
        Did::Updated(n, old, new) => (format!("~ {n} {old} → {new}"), t.current()),
        Did::Added(n) => (format!("+ {n}"), t.live()),
        Did::Removed(n) => (format!("− {n}"), t.garbage()),
        Did::Under(u) => {
            let n = &u.name;
            match (u.old.is_empty(), u.new.is_empty()) {
                _ if u.old == u.new => (format!("~ {n} rebuilt"), t.current()),
                (true, _) => (format!("+ {n} {}", u.new), t.live()),
                (_, true) => (format!("− {n} {}", u.old), t.garbage()),
                _ => (format!("~ {n} {} → {}", u.old, u.new), t.current()),
            }
        }
    };
    let new = match s.starts_with('−') {
        true => 0,
        false => c.new_by.get(name).copied().unwrap_or(0),
    };
    (s, style, new)
}

/// A service or a file in /etc a change touched, in words and colour.
fn piece_said(t: &Theme, p: &trek_core::rebuild::Piece) -> (String, Style) {
    let (mark, style) = super::update::piece_mark(t, p);
    let name = match p.kind {
        PieceKind::Service => p.name.trim_end_matches(".service").to_string(),
        PieceKind::File => format!("/etc/{}", p.name),
    };
    (format!("{mark} {name}"), style)
}

/// Everything that changed: your packages first, then everything else, each
/// in order of name; then services and files in /etc. Whether it's yours,
/// with each.
fn change_items(
    t: &Theme,
    c: &Change,
    mine: Option<&BTreeSet<String>>,
) -> Vec<(bool, String, Style, u64)> {
    let mut out: Vec<(bool, String, Style, u64)> = change_order(c, mine)
        .iter()
        .map(|(y, n, did)| {
            let (s, style, new) = said(t, c, n, did);
            (*y, s, style, new)
        })
        .collect();
    out.extend(c.pieces.iter().map(|p| {
        let (s, style) = piece_said(t, p);
        (false, s, style, 0)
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
        // The first: what its all-new bar means, said.
        None if g.same_as.is_none() && g.number == 1 => {
            let s = trek_core::format::cut_words("first: everything in it is new", w);
            out.push(CardLine::from(Span::styled(s, t.muted())));
            return out;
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
            let s = match g.number {
                1 => "The first one: everything in it is new, as nothing came before it.",
                _ => "The oldest one kept, so there is nothing to compare it with.",
            };
            return f.render_widget(plain(s.to_string()), inner);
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

    /// A panel 46 wide (a screen of 100): its names whole, the bars a
    /// little shorter, not "your sy… config" and "alice'…ofile".
    #[test]
    fn a_panels_names_are_whole_where_the_bar_can_spare_the_room() {
        let t = Theme::new(true, true);
        let place = |title: &str| Place {
            kind: trek_core::installed::Kind::Config,
            title: title.into(),
            note: None,
            items: vec![],
        };
        let places = [place("your system config"), place("came with NixOS")];
        let lines = installed_lines(&t, &places, false, 46, 10);
        assert!(lines[0].to_string().starts_with("your system config  "));
        let mut app = App::new_with(trek_core::fixture::loaded(), t);
        app.rebuild_rows();
        let lines: Vec<String> = history(&t, &app, 46, 20)
            .iter()
            .map(|l| l.to_string())
            .collect();
        assert!(
            lines.iter().any(|l| l.starts_with("alice's profile  ")),
            "{lines:#?}"
        );
        // A long name still gives way, at its middle.
        let places = [place("a name much too long for any panel this narrow")];
        let line = installed_lines(&t, &places, false, 46, 10)[0].to_string();
        assert!(line.contains('…'), "{line}");
    }

    /// Blue means the current generation and nothing else: a count's bar,
    /// a config's cost bar and a status line that only informs are grey.
    #[test]
    fn neutral_bars_and_lines_are_never_current_blue() {
        let t = Theme::new(true, true);
        let mut app = App::new_with(trek_core::fixture::loaded(), t);
        app.rebuild_rows();
        let cost = trek_core::installed::ConfigCost {
            asks: vec![trek_core::installed::Asks {
                file: "configuration.nix".into(),
                setting: None,
                packages: vec!["hello".into()],
                bytes: 1 << 20,
            }],
            nixos_bytes: 1 << 21,
            nixos_packages: 3,
        };
        let lines = [
            installed_lines(&t, &app.places, false, 60, 10),
            config_lines(&t, &cost, None, 60),
        ];
        let bars: Vec<_> = lines
            .iter()
            .flatten()
            .flat_map(|l| l.spans.iter())
            .filter(|s| s.content.starts_with('━'))
            .collect();
        assert!(bars.len() >= 3, "{bars:?}");
        for b in bars {
            assert_eq!(b.style.fg, Some(t.muted), "{b:?}");
        }
        app.insights = vec![trek_core::insights::Insight {
            level: trek_core::insights::Level::Info,
            title: "something to know".into(),
            detail: String::new(),
            goto: trek_core::insights::Goto::Space,
        }];
        let (w, h) = (137, 41);
        let mut term = ratatui::Terminal::new(ratatui::backend::TestBackend::new(w, h)).unwrap();
        term.draw(|f| super::super::ui::draw(f, &mut app)).unwrap();
        let buf = term.backend().buffer();
        let row = (0..h)
            .find(|&y| {
                let line: String = (0..w).map(|x| buf[(x, y)].symbol()).collect();
                line.contains("→ something to know")
            })
            .expect("the line");
        let arrow = (0..w).map(|x| &buf[(x, row)]).find(|c| c.symbol() == "→");
        // Grey, a lighter one on the selection.
        let fg = arrow.unwrap().fg;
        assert!(fg == t.muted || fg == t.select_muted, "{fg:?}");
    }

    #[test]
    fn a_places_count_says_it_counts_packages() {
        let t = Theme::new(false, false);
        let mut app = App::new_with(trek_core::fixture::loaded(), t);
        app.rebuild_rows();
        let lines = installed_lines(&t, &app.places, false, 60, 10);
        let first = lines[0].to_string();
        let n = app.places[0].items.len();
        let said = plural(n as u64, "package", "packages");
        assert!(first.contains(&format!("  {said}  ")), "{first}");
    }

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
        // Nothing before it: a profile's first is "first", as its all-new
        // bar says; the oldest kept after older ones went is that.
        let mut alone = g.clone();
        alone.change = None;
        alone.number = 1;
        assert_eq!(quiet_words(&alone).as_deref(), Some("first"));
        alone.number = 5;
        assert_eq!(quiet_words(&alone).as_deref(), Some("oldest kept"));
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
    fn a_twin_keeps_its_hash_and_its_name_gives_way() {
        let name = "nix-trek (source)";
        assert_eq!(
            with_hash(name, Some("rywb"), 40),
            "nix-trek (source)  rywb…"
        );
        // What's in brackets goes first, never the hash.
        assert_eq!(with_hash(name, Some("rywb"), 18), "nix-trek  rywb…");
        assert_eq!(with_hash(name, None, 12), "nix-trek");
        for w in 4..30 {
            let s = with_hash(name, Some("rywb"), w);
            assert!(s.width() <= w, "{s}");
            if w >= 11 {
                assert!(s.ends_with("  rywb…"), "{s}");
            }
        }
    }

    #[test]
    fn deeper_shades_exist_in_a_256_colour_terminal_too() {
        // The bars' alternating shades: in true colour, and as the nearest
        // colours of the 256-colour cube, not the plain colour unchanged.
        for t in [Theme::new(true, true), Theme::new(true, false)] {
            for c in [t.current, t.accent] {
                let (a, b) = (sunk(&t, c, 0.38), sunk(&t, c, 0.70));
                assert!(a != c && b != c && a != b, "{c:?}: {a:?} {b:?}");
            }
        }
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

#[cfg(test)]
mod layout_tests {
    use super::super::app::Tab;
    use super::*;
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;

    #[test]
    fn home_leaves_no_row_blank() {
        let mut app = App::new_with(trek_core::fixture::loaded(), Theme::new(true, true));
        // A machine with one generation: nothing more to fill the room with.
        app.history.truncate(1);
        app.history[0].generations.truncate(1);
        app.rebuild_rows();
        app.switch_tab(Tab::Home);
        // And one thing to say about it.
        app.insights.truncate(1);
        for (w, h) in [
            (60, 16),
            (80, 24),
            (100, 30),
            (137, 41),
            (200, 50),
            (320, 75),
        ] {
            let mut term = Terminal::new(TestBackend::new(w, h)).unwrap();
            term.draw(|f| super::super::ui::draw(f, &mut app)).unwrap();
            let buf = term.backend().buffer();
            for y in 0..h {
                let row: String = (0..w).map(|x| buf[(x, y)].symbol()).collect();
                assert!(!row.trim().is_empty(), "row {y} blank at {w}x{h}");
            }
        }
    }

    /// What a change did, written out only as far as a line shows it:
    /// the same words as writing out all of it first, which it did, kept
    /// here as its oracle.
    #[test]
    fn change_words_say_what_writing_out_every_change_says() {
        use trek_core::history::Under;
        use trek_core::rebuild::{Piece, What};
        // The words as they were made: every item written out, then cut.
        fn all_then_cut(
            t: &Theme,
            c: &Change,
            w: usize,
            mine: Option<&BTreeSet<String>>,
        ) -> String {
            let yours =
                |n: &str, inside: Option<&String>| trek_core::update::named_yours(mine, n, inside);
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
            let mut all: Vec<(String, Style)> = items.into_iter().map(|i| (i.2, i.3)).collect();
            all.extend(c.pieces.iter().map(|p| {
                let (mark, style) = super::super::update::piece_mark(t, p);
                let name = match p.kind {
                    PieceKind::Service => p.name.trim_end_matches(".service").to_string(),
                    PieceKind::File => format!("/etc/{}", p.name),
                };
                (format!("{mark} {name}"), style)
            }));
            let total = all.len();
            let mut out = Vec::new();
            let mut used = 0;
            for (i, (s, style)) in all.into_iter().enumerate() {
                let left = total - i;
                let more = format!("+{left} more");
                let need = match left {
                    1 => s.width(),
                    _ => s.width() + 2 + more.width(),
                };
                if used + need > w {
                    if i == 0 && total > 1 {
                        let s = format!("{total} changes");
                        out.push(Span::styled(trek_core::format::cut_words(&s, w), style));
                    } else if i == 0 {
                        out.push(Span::styled(trek_core::format::cut_words(&s, w), style));
                    } else {
                        out.push(Span::styled(more, t.muted()));
                    }
                    break;
                }
                used += s.width() + 2;
                let gap = if left > 1 { "  " } else { "" };
                out.push(Span::styled(format!("{s}{gap}"), style));
            }
            format!("{:?}", Line::from(out))
        }
        let t = Theme::new(true, true);
        let under = |name: &str, old: &str, new: &str, inside: Option<&str>| Under {
            name: name.into(),
            old: old.into(),
            new: new.into(),
            inside: inside.map(Into::into),
            path: None,
        };
        let piece = |kind, name: &str, what| Piece {
            kind,
            name: name.into(),
            what,
            on_change: None,
        };
        let c = Change {
            updated: vec![
                ("zsh".into(), "5.9".into(), "5.9.1".into()),
                ("firefox".into(), "140".into(), "141".into()),
            ],
            added: vec!["git".into(), "a-very-long-package-name-indeed".into()],
            removed: vec!["hello".into(), "aspell".into()],
            under: vec![
                under("glibc", "2.40", "2.41", None),
                under("mesa", "25.0", "25.0", None),
                under("libfoo", "", "1.0", Some("firefox")),
                under("libbar", "2.0", "", None),
            ],
            pieces: vec![
                piece(PieceKind::Service, "sshd.service", What::Changed),
                piece(PieceKind::File, "ssh/sshd_config", What::Added),
            ],
            new_by: [("git".to_string(), 3 << 20)].into(),
            new_paths: 9,
            ..Change::default()
        };
        let g = Generation {
            number: 2,
            holder: 0,
            root: 0,
            created: None,
            current: false,
            booted: false,
            running: false,
            starts_next: false,
            same_as: None,
            change: Some(c.clone()),
            home_manager: false,
        };
        let mine: BTreeSet<String> = ["zsh", "git", "firefox"].map(String::from).into();
        let mut checked = 0;
        for mine in [None, Some(&mine)] {
            for w in 0..160 {
                let got = format!("{:?}", Line::from(change_words(&t, &g, w, mine)));
                assert_eq!(got, all_then_cut(&t, &c, w, mine), "at {w}");
                checked += 1;
            }
        }
        // And every item, as the inspector lists them.
        let items = change_items(&t, &c, Some(&mine));
        assert_eq!(items.len(), 12);
        assert_eq!(items[0].1, "~ firefox 140 → 141");
        assert_eq!((items[1].1.as_str(), items[1].3), ("+ git", 3 << 20));
        assert_eq!(items[2].1, "+ libfoo 1.0");
        assert!(checked == 320);
    }

    /// In the terminal's own colours, bars on rows next to each other are
    /// apart too: blue and bright blue, not one blue.
    #[test]
    fn the_terminals_bars_alternate() {
        let p = crate::tui::theme::Palette::built_in("terminal").unwrap();
        let t = Theme::of(&p, true, true);
        for c in [t.current, t.accent] {
            assert_ne!(sunk(&t, c, 0.38), sunk(&t, c, 0.70), "{c:?}");
        }
        assert_eq!(sunk(&t, Color::Blue, 0.70), Color::LightBlue);
    }
}
