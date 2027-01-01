//! Drawing. One frame: header, trail + list, inspector, keys. See docs/design/design.md
//! section 6.

use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Clear, Padding, Paragraph, Wrap};
use trek_core::format::{ago, bytes, count, cut_words};
use trek_core::load::{Loaded, now};
use unicode_width::UnicodeWidthStr;

use super::app::{App, Hit, Link, Row, Tab, View};
use super::inspector::draw_inspector;
use super::menu::draw_command;
use super::rows::{RowCtx, row_line, row_value, view_heading};
use super::theme::Theme;
use super::treemap::Highlight;

const SPINNER: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];

/// The spinner's frame at `tick` (the app's `spinner`, counted up as time
/// passes).
pub fn spinner(tick: usize) -> &'static str {
    SPINNER[tick % SPINNER.len()]
}

/// Below this width the inspector hides unless asked for with `i`.
pub const INSPECTOR_MIN_WIDTH: u16 = 96;

pub fn draw(f: &mut Frame, app: &mut App) {
    draw_all(f, app);
    paint(f, &app.theme);
}

/// The theme's own background, and its words' colour, wherever the
/// frame left the terminal's: what a widget or a clear left unstyled. So
/// a theme looks as it's made in any terminal, light or dark; `terminal`,
/// whose background is the terminal's, changes nothing.
fn paint(f: &mut Frame, t: &super::theme::Theme) {
    if !t.color {
        return;
    }
    for c in f.buffer_mut().content.iter_mut() {
        if c.bg == ratatui::style::Color::Reset {
            c.bg = t.background;
        }
        if c.fg == ratatui::style::Color::Reset {
            c.fg = t.text;
        }
    }
}

fn draw_all(f: &mut Frame, app: &mut App) {
    app.inspector_drawn = false;
    // Before anything can return: a frame too small to draw has nothing to
    // click, not the last one's places.
    app.hits.clear();
    let area = f.area();
    app.width = area.width;
    if area.width < 60 || area.height < 16 {
        let msg = Paragraph::new(vec![
            Line::from("nix-trek needs at least 60×16"),
            Line::from(format!("this terminal is {}×{}", area.width, area.height)),
        ])
        .wrap(Wrap { trim: true });
        f.render_widget(msg, area);
        return;
    }
    let [header, body, keys] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Min(6),
        Constraint::Length(1),
    ])
    .areas(area);
    let mut hits = Vec::new();
    draw_header(f, app, header, &mut hits);
    app.hits.extend(hits);
    app.cursor_y = None;
    if app.level().view == View::Home && app.data.is_some() {
        super::home::draw(f, app, body);
    } else {
        draw_page(f, app, body);
    }
    draw_keys(f, app, keys);

    if let Some((msg, at)) = &app.toast
        && at.elapsed().as_millis() < 2500
    {
        let at = draw_toast(f, &app.theme, msg, body, app.cursor_y);
        // Over what's under it: a click on it is on it, not them.
        app.hits.push((at, Hit::Message));
    }
    if app.help.is_some() {
        super::help::draw(f, app, area);
    }
    super::cleanup::draw(f, app, area);
    if let Some(m) = &app.command {
        let hits = draw_command(f, &app.theme, m, area);
        app.hits.extend(hits);
    }
    let hits = super::prompt::draw(f, app, &app.theme, keys);
    app.hits.extend(hits);
}

/// Where things are, the same on every page, so moving around changes what
/// the panes say and never where they are: the list you move in on the
/// left, what it means on the right (the map, and the details under it).
/// Narrow: the map above the list, and `i` swaps it for the details.
/// `m` hides the map: its room goes to the list, or to the details.
pub struct Panes {
    pub list: Rect,
    pub map: Option<Rect>,
    pub about: Option<Rect>,
}

pub fn panes(area: Rect, inspector: Option<bool>, map: bool) -> Panes {
    if area.width < INSPECTOR_MIN_WIDTH {
        let details = inspector == Some(true);
        if !map && !details {
            return Panes {
                list: area,
                map: None,
                about: None,
            };
        }
        let top = (area.height * 2 / 5).max(5);
        let [top, list] =
            Layout::vertical([Constraint::Length(top), Constraint::Fill(1)]).areas(area);
        return Panes {
            list,
            map: (!details).then_some(top),
            about: details.then_some(top),
        };
    }
    // No map and no inspector: the list has the screen.
    if !map && inspector == Some(false) {
        return Panes {
            list: area,
            map: None,
            about: None,
        };
    }
    let w = (area.width * 12 / 25).clamp(50, 112);
    let [list, right] =
        Layout::horizontal([Constraint::Length(w), Constraint::Fill(1)]).areas(area);
    if !map {
        return Panes {
            list,
            map: None,
            about: Some(right),
        };
    }
    if inspector == Some(false) {
        return Panes {
            list,
            map: Some(right),
            about: None,
        };
    }
    let h = (area.height / 2).clamp(8, 24);
    let [map, about] = Layout::vertical([Constraint::Fill(1), Constraint::Length(h)]).areas(right);
    Panes {
        list,
        map: Some(map),
        about: Some(about),
    }
}

/// A list page.
fn draw_page(f: &mut Frame, app: &mut App, area: Rect) {
    let p = panes(area, app.inspector, app.map_shown());
    draw_main(f, app, p.list);
    // The config page with no file to show (an error, a link): the details
    // take the file's place too, so they're read whole.
    let config = app.found().is_none() && app.level().view == View::Config;
    if let Some(map) = p
        .map
        .filter(|_| config && super::config::source(app).is_none())
    {
        let all = p.about.map_or(map, |about| map.union(about));
        return draw_inspector(f, app, all, true);
    }
    if let Some(area) = p.map {
        match app.found() {
            Some(_) => super::find::ways_panel(f, app, area),
            None if app.level().view == View::Config => super::config::source_panel(f, app, area),
            None => draw_map(f, app, area),
        }
    }
    let Some(about) = p.about else { return };
    // Wide: what's inside the selection, beside its details.
    if about.width < 110 || !app.can_peek() {
        return draw_inspector(f, app, about, true);
    }
    let side = (about.width * 2 / 5).clamp(54, 70);
    let [card, inside] =
        Layout::horizontal([Constraint::Length(side), Constraint::Fill(1)]).areas(about);
    draw_inspector(f, app, card, false);
    let t = app.theme;
    if let Some((name, g)) = app.selected_generation() {
        let mine = trek_core::installed::your_names(&app.places);
        return super::home::change_panel(f, &t, name, g, inside, mine.as_ref());
    }
    let Some(d) = app.data.clone() else { return };
    if let Some(p) = app.peek() {
        super::home::biggest_panel(f, &t, &d, &p.title, &p.paths, inside);
    }
}

fn draw_map(f: &mut Frame, app: &mut App, area: Rect) {
    let t = app.theme;
    let data = app.data.clone();
    let gone = app.gone();
    let (Some(d), Some(m)) = (data, app.page_map()) else {
        // The pane stays, so nothing jumps when there is a map again. Before
        // the store is read, the list beside it says so.
        let b = block(&t, Line::default());
        let words = match app.data {
            Some(_) => Line::from(Span::styled("nothing to draw here", t.muted())),
            None => Line::default(),
        };
        f.render_widget(Paragraph::new(words).block(b), area);
        return;
    };
    let mut bytes_in: u64 = m.groups.iter().map(|g| g.bytes).sum();
    let mut name = m.title.as_str();
    if let Some(gone) = &gone {
        let paths = m.groups.iter().flat_map(|g| g.biggest());
        let left = paths.filter(|&&p| !gone[p as usize]);
        bytes_in = left.map(|&p| d.snapshot.nar_size[p as usize]).sum();
        name = "left to delete";
    }
    // The numbers whole, then as much of the name as fits: in the frame,
    // between its corners and a space each side of the name.
    let width = (area.width as usize).saturating_sub(4);
    let mut size = String::new();
    if m.groups.len() == 1 && m.timeline.is_none() {
        size = format!("{} ", bytes(bytes_in));
        let of =
            m.of.map(|all| format!("of the {} it needs in all ", bytes(all)));
        if let Some(of) = of.filter(|o| name.width() + size.width() + o.width() <= width) {
            size.push_str(&of);
        }
    }
    let room = width.saturating_sub(size.width());
    let title = vec![
        Span::styled(format!(" {} ", cut_words(name, room)), t.heading()),
        Span::styled(size, t.muted()),
    ];
    // The timeline's colours are its own: what was there before, and what
    // was new.
    let b = match &m.timeline {
        Some(_) => super::timeline::with_legend(&t, title, area.width),
        None => super::home::with_legend(&t, title, area.width),
    };
    let inner = b.inner(area);
    f.render_widget(b, area);
    if let Some(steps) = &m.timeline {
        return super::timeline::draw(f, &t, inner, steps);
    }
    let hi = Highlight {
        path: m.path,
        set: m.set.as_deref(),
        parts: m.parts.as_ref().map(|(n, p)| (n.as_str(), p.as_slice())),
        gone: gone.as_deref(),
    };
    let boxes = super::treemap::draw(f, &t, &d, inner, &m.groups, hi);
    app.hits
        .extend(boxes.into_iter().map(|(at, p)| (at, Hit::Path(p))));
}

/// "more below: shift ↓ or J": what a panel cut short says, and the keys
/// that show the rest. One wording wherever text goes on below.
pub fn more_below(keys: &str) -> String {
    format!("more below: {keys}")
}

pub fn block<'a>(t: &Theme, title: Line<'a>) -> Block<'a> {
    Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(t.border())
        .title(title)
        .padding(Padding::horizontal(1))
}

/// A frame with `legend` at the right of its top edge, when it fits beside
/// the title.
pub fn with_legend<'a>(t: &Theme, title: Line<'a>, legend: Line<'a>, w: u16) -> Block<'a> {
    let fits = title.width() + legend.width() + 6 <= w as usize;
    let b = block(t, title);
    if fits {
        b.title(legend.right_aligned())
    } else {
        b
    }
}

// --- header: the pulse bar ---------------------------------------------------

/// "NixOS 25.11 · Nix 2.31.5 · slow mode": what is known of it.
fn platform(d: &Loaded) -> String {
    let os = trek_core::report::os_name(d);
    let nix = d.system.nix_version.as_ref().map(|v| format!("Nix {v}"));
    let slow = matches!(
        d.snapshot.source,
        Some(trek_core::store::Source::NixCommand)
    )
    .then(|| "slow mode".to_string());
    let parts = [Some(os), nix, slow];
    let known: Vec<String> = parts
        .into_iter()
        .flatten()
        .filter(|s| !s.is_empty())
        .collect();
    known.join(" · ")
}

/// One line: the name, the pages, and what matters wherever you are.
fn draw_header(f: &mut Frame, app: &App, area: Rect, hits: &mut Vec<(Rect, Hit)>) {
    let t = &app.theme;
    let width = area.width as usize;
    // Warnings, each as long as it can be: whole, without the error, short.
    let mut warnings: Vec<[String; 3]> = Vec::new();
    if let Some(d) = &app.data {
        if let Some(e) = &d.roots_error {
            let what = "▲ GC roots unreadable, so every number is wrong";
            warnings.push([
                format!("{what}: {e}"),
                what.into(),
                "▲ numbers wrong".into(),
            ]);
        }
        if d.system.is_root {
            let root = "running as root".to_string();
            warnings.push([root.clone(), root, "▲ root".into()]);
        }
    }
    // While there's nothing read, the page itself says what is happening.
    // A warning stays in sight before the name, then the pages' names, go;
    // the error is said only where it fits.
    let ways = [
        (true, true, 0),
        (false, true, 0),
        (false, true, 1),
        (false, false, 1),
        (false, true, 2),
        (false, false, 2),
    ];
    let line = |(name, named, long): (bool, bool, usize)| {
        let mut v = Vec::new();
        if name {
            v.push(Span::styled(" nix-trek  ", t.accent()));
        }
        v.extend(tabs(app, named).into_iter().flat_map(|(_, s)| s));
        for w in &warnings {
            v.push(Span::styled(format!("  {}", w[long]), t.warn()));
        }
        v
    };
    let wide = |v: &[Span]| v.iter().map(|s| s.content.width()).sum::<usize>();
    let way = (ways.into_iter())
        .find(|&w| wide(&line(w)) <= width)
        .unwrap_or((false, false, 2));
    let left = line(way);
    let used: usize = left.iter().map(|s| s.content.width()).sum();
    f.render_widget(Paragraph::new(Line::from(left)), area);
    // Where each page's name is, to be clicked.
    let (name, named, _) = way;
    let mut x = area.x
        + if name {
            " nix-trek  ".width() as u16
        } else {
            0
        };
    for (tab, spans) in tabs(app, named) {
        let w = wide(&spans) as u16;
        let at = Rect {
            x,
            y: area.y,
            width: w,
            height: 1,
        }
        .intersection(area);
        hits.push((at, Hit::Tab(tab)));
        x += w;
    }

    let Some(d) = &app.data else { return };
    // On the right, as much as fits; the first to go comes first.
    let spinner = spinner(app.spinner);
    let when = ago(now().saturating_sub(d.roots_read_at));
    let fresh = if app.loading {
        format!("{spinner} refreshing")
    } else if app.retry.is_some() {
        format!("▲ couldn't refresh: read {when}")
    } else if now().saturating_sub(d.roots_read_at) < 60 {
        "just read".to_string()
    } else {
        format!("read {when}")
    };
    let fresh_style = match app.retry {
        Some(_) if !app.loading => t.warn(),
        _ => t.muted(),
    };
    let a = &d.analysis;
    let mut right: Vec<Span> = vec![
        Span::styled(platform(d), t.muted()),
        Span::styled(fresh, fresh_style),
    ];
    if app.level().view != View::Home {
        right.push(Span::styled(
            format!("{} garbage", bytes(a.garbage_bytes)),
            t.garbage(),
        ));
        right.push(Span::styled(bytes(a.total_bytes), t.heading()));
    }
    if d.system.reboot_pending {
        right.push(Span::styled("▲ restart pending", t.warn()));
    }
    // A download of the list started from any page shows on every page,
    // the last to go: nothing else on screen may say it's coming. The
    // search says it on its own row.
    if let Some(f) = app
        .fetching
        .as_ref()
        .filter(|_| !matches!(app.level().view, View::Search(_)))
    {
        let said = super::find::get_label(&app.list, Some(f));
        right.push(Span::styled(format!("{spinner} {said}"), t.accent()));
    }
    let w = |v: &[Span]| v.iter().map(|s| s.content.width() + 3).sum::<usize>();
    while !right.is_empty() && used + w(&right) + 1 > width {
        right.remove(0);
    }
    if right.is_empty() {
        return;
    }
    right.reverse();
    let mut line = Vec::new();
    for (i, s) in right.into_iter().enumerate() {
        if i > 0 {
            line.push(Span::styled(" · ", t.muted()));
        }
        line.push(s);
    }
    line.push(Span::raw(" "));
    f.render_widget(Paragraph::new(Line::from(line).right_aligned()), area);
}

// --- main list -----------------------------------------------------------------

/// The pages, by key; the one on screen by name too, and the others if
/// `named`.
/// Each page's name in the header, with the page: where a click on it goes.
fn tabs<'a>(app: &App, named: bool) -> Vec<(Tab, Vec<Span<'a>>)> {
    let t = &app.theme;
    let mut v = Vec::new();
    for (i, tab) in app.tabs().into_iter().enumerate() {
        let n = i + 1;
        let spans = if tab == app.tab {
            vec![Span::styled(format!(" {n} {} ", tab.name()), t.pill())]
        } else if named {
            vec![
                Span::styled(format!(" {n} "), t.accent()),
                Span::styled(format!("{} ", tab.name()), t.muted()),
            ]
        } else {
            vec![Span::styled(format!(" {n} "), t.accent())]
        };
        v.push((tab, spans));
    }
    v
}

fn draw_main(f: &mut Frame, app: &mut App, area: Rect) {
    let t = app.theme;
    // How many paths a needs page has in all (cached, with the impact).
    let all = match &app.level().view {
        View::Needs(b) | View::NeedsAll(b) => app.data.as_ref().and_then(|d| d.snapshot.lookup(b)),
        View::Build(b, _) => app.data.as_ref().and_then(|d| {
            let s = &d.snapshot;
            trek_core::build::recipe(s, s.lookup(b)?)
        }),
        _ => None,
    }
    .and_then(|p| app.impact_of(p))
    .map_or(0, |i| i.closure_paths);
    if app.level().view == View::Cleanup {
        app.plan();
    }
    let have = match app.level().view {
        View::Search(_) => app.have(),
        _ => None,
    };
    let Some(d) = &app.data else {
        let b = block(&t, Line::default());
        let inner = b.inner(area);
        f.render_widget(b, area);
        let msg = if let Some(e) = &app.error {
            vec![
                Line::from(Span::styled("could not read the store", t.warn())),
                Line::from(e.clone()),
                Line::from(""),
                Line::from("r to retry"),
            ]
        } else {
            let mut msg = vec![Line::from(vec![
                Span::styled(spinner(app.spinner), t.accent()),
                Span::raw(" reading the store…"),
            ])];
            // Nix slow to answer about its settings (a stuck daemon): say
            // so, and when it gives up, rather than look frozen.
            let slow = trek_core::children::waiting(std::time::Duration::from_secs(2));
            if !slow.is_empty() {
                msg.push(Line::from(""));
            }
            msg.extend(
                slow.into_iter()
                    .map(|w| Line::from(Span::styled(w, t.muted()))),
            );
            msg
        };
        f.render_widget(Paragraph::new(msg).wrap(Wrap { trim: true }), inner);
        return;
    };

    // The trail is the panel's title: the filter whole, then as many of
    // the last pages as fit, the one on screen shortened if it must be.
    let level = app.level();
    let filter = match !app.filtering() && !level.narrow.filter.is_empty() {
        true => super::narrow::crumb(&t, &level.narrow.filter, &level.rows),
        false => Vec::new(),
    };
    let filter_w: usize = filter.iter().map(|s| s.content.width()).sum();
    // The corners, and a space at each end.
    let room = (area.width as usize).saturating_sub(4 + filter_w);
    let mut trail = app.trail();
    let mut dropped = false;
    let wide = |trail: &[String], dropped: bool| {
        let names: usize = trail.iter().map(|c| c.width()).sum();
        names + 3 * trail.len().saturating_sub(1) + if dropped { 4 } else { 0 }
    };
    while trail.len() > 1 && wide(&trail, dropped) > room {
        trail.remove(0);
        dropped = true;
    }
    if let Some(last) = trail.last_mut() {
        let rest = room.saturating_sub(wide(&[], dropped));
        *last = cut_words(last, rest);
    }
    let mut crumbs = vec![Span::raw(" ")];
    if dropped {
        crumbs.push(Span::styled("… › ", t.muted()));
    }
    for (i, c) in trail.iter().enumerate() {
        if i > 0 {
            crumbs.push(Span::styled(" › ", t.muted()));
        }
        let style = if i + 1 == trail.len() {
            t.heading()
        } else {
            t.muted()
        };
        crumbs.push(Span::styled(c.clone(), style));
    }
    crumbs.extend(filter);
    crumbs.push(Span::raw(" "));
    let frame = block(&t, Line::from(crumbs));
    let inner = frame.inner(area);
    let [head_area, list_area] =
        Layout::vertical([Constraint::Length(1), Constraint::Min(1)]).areas(inner);
    let w = inner.width as usize;
    let level = app.level();
    let filter = &level.narrow.filter;
    let heading = if app.filtering() {
        super::narrow::heading(&t, filter, true, &level.rows, w)
    } else {
        view_heading(&t, d, app, &level.view, all, app.order(), w)
    };
    f.render_widget(Paragraph::new(heading), head_area);

    // The cleanup page's button comes after its list, and never scrolls
    // out of sight.
    let rows = level.rows.len();
    let button = match level.rows.last() {
        Some(Row::Link(Link::CleanNow)) if list_area.height > 3 => 1,
        _ => 0,
    };
    let (list_area, button_area) = if button == 1 {
        let list = (rows as u16 - 1).min(list_area.height - 2);
        let at = |y, height| Rect {
            y: list_area.y + y,
            height,
            ..list_area
        };
        (at(0, list), Some(at(list + 1, 1)))
    } else {
        (list_area, None)
    };

    // Scroll so the selection stays visible.
    let height = list_area.height as usize;
    let long = rows > height && height > 3;
    let stays = long
        && matches!(
            app.level().view,
            View::Installed | View::Config | View::Generations
        );
    // The heading on top covers a row.
    app.page = height.saturating_sub(usize::from(stays)).max(1);
    let level = app.stack.last_mut().unwrap();
    let selected = level.selected.min(rows.saturating_sub(1 + button));
    let len = rows - button;
    if len <= height {
        level.offset = 0;
    } else {
        if selected <= level.offset {
            // With the headings above it, which the cursor can't go to.
            let above = level.rows[..selected].iter().rev();
            let headings = above.take_while(|r| !r.selectable()).count();
            level.offset = selected - headings.min(height.saturating_sub(1));
        } else if selected >= level.offset + height {
            level.offset = selected + 1 - height;
        }
        // On the last row the cursor can reach, what follows it (a note, a
        // warning) is shown too: no key would bring it into sight.
        let last = !level.rows[selected + 1..len].iter().any(Row::selectable);
        if last {
            level.offset = level.offset.max(len - height).min(selected);
        }
        // No further than the end: a taller window or a shorter list fills
        // the pane instead of leaving it blank under the last rows.
        level.offset = level.offset.min(len - height);
    }
    // The heading of what's on top stays in sight, over the first row.
    let above = |l: &super::app::Level| {
        if !stays {
            return None;
        }
        let is = |r: &Row| matches!(r, Row::Place(_) | Row::Divider { .. });
        let at = l.rows[..=l.offset].iter().rposition(is);
        // Nothing of its own is left under it.
        let over = matches!(&l.rows[l.offset], Row::Note(s) if s.is_empty());
        at.filter(|&h| !over && h < l.offset)
    };
    if selected == level.offset && above(level).is_some() {
        level.offset -= 1;
    }
    let stuck = above(level);
    let level = app.level();
    let sharing = app.sharing.as_ref();
    let value = |r: &Row| row_value(d, sharing, r);
    let ctx = RowCtx {
        t: &t,
        app,
        d,
        view: &level.view,
        w,
        have: have.as_ref(),
        focus: match app.selected_row() {
            Some(Row::Holder(h) | Row::ByKind(crate::tui::app::KindRow { holder: h, .. })) => {
                Some(*h)
            }
            _ => None,
        },
        max: {
            let mut max = super::rows::Biggest::default();
            for r in &level.rows {
                if let Some(b) = super::rows::bar_of(r) {
                    max.add(b, value(r));
                }
            }
            max
        },
    };
    // The path `d` was pressed on, while the other is picked.
    let marked = app.picked_path().and_then(|p| {
        let here = app.comparable();
        here.iter().find(|&&(_, q)| q == p).map(|&(i, _)| i)
    });
    let draw_row = |i: usize| {
        let mut line = row_line(&ctx, i);
        if marked == Some(i) {
            line = super::compare::marked(&t, line);
        }
        if i == level.selected && level.rows[i].selectable() {
            // The highlight goes to the edge.
            let short = w.saturating_sub(line.width());
            line.push_span(" ".repeat(short));
            t.select(line)
        } else {
            line
        }
    };
    let shown = level.offset..rows.saturating_sub(button).min(level.offset + height);
    let top = level.offset;
    let cursor_y = match level.selected {
        i if shown.contains(&i) => Some(list_area.y + (i - top) as u16),
        i if i + 1 == rows && button == 1 => button_area.map(|a| a.y),
        _ => None,
    };
    // Each row where it's drawn, to be clicked; the top one may be the
    // heading of the rows under it, held in place.
    let mut hits = Vec::new();
    for i in shown.clone() {
        let at = Rect {
            y: list_area.y + (i - top) as u16,
            height: 1,
            ..list_area
        };
        hits.push((at, Hit::Row(stuck.filter(|_| i == top).unwrap_or(i))));
    }
    if let Some(area) = button_area {
        hits.push((area, Hit::Row(rows - 1)));
    }
    let lines: Vec<Line> = shown
        .map(|i| draw_row(stuck.filter(|_| i == top).unwrap_or(i)))
        .collect();
    f.render_widget(Paragraph::new(lines), list_area);
    if let Some(area) = button_area {
        f.render_widget(Paragraph::new(draw_row(rows - 1)), area);
    }

    // Footer: position, and whether the list was cut.
    let more = level.offset + height < rows - button;
    let mut foot = vec![Span::styled(
        format!(
            " {}{}/{}",
            if more { "↓ " } else { "" },
            count(
                level
                    .rows
                    .iter()
                    .take(level.selected + 1)
                    .filter(|r| r.selectable())
                    .count() as u64
            ),
            count(level.rows.iter().filter(|r| r.selectable()).count() as u64)
        ),
        t.muted(),
    )];
    if let Some(total) = level.truncated {
        let shown = match level.view {
            View::AllRoots | View::Category(_) => level
                .rows
                .iter()
                .filter(|r| matches!(r, Row::Holder(_) | Row::ByKind(_)))
                .count(),
            View::Group(..) | View::Why(_) | View::Frees(..) => level
                .rows
                .iter()
                .filter(|r| matches!(r, Row::Path(_)))
                .count(),
            _ => level.rows.iter().filter(|r| r.selectable()).count(),
        };
        foot.push(Span::styled(
            format!(
                " · biggest {} of {} shown",
                count(shown as u64),
                count(total as u64)
            ),
            t.muted(),
        ));
    }
    if let Some(o) = super::narrow::orders(&level.view).get(level.narrow.order)
        && level.narrow.order > 0
    {
        let by = format!(" · by {}", o.name());
        foot.push(Span::styled(by, t.muted()));
    }
    if level.view == View::Space {
        let sum: u64 = d
            .analysis
            .categories
            .iter()
            .map(|c| c.only_bytes)
            .sum::<u64>()
            + d.analysis.shared_bytes
            + d.analysis.garbage_bytes;
        if sum == d.analysis.total_bytes {
            foot.push(Span::styled(
                format!(" · rows add up to {} ✓", bytes(sum)),
                t.muted(),
            ));
        }
    }
    foot.push(Span::raw(" "));
    f.render_widget(frame.title_bottom(Line::from(foot).right_aligned()), area);
    app.cursor_y = cursor_y;
    app.hits.extend(hits);
}

// --- keys and messages --------------------------------------------------------

fn draw_keys(f: &mut Frame, app: &App, area: Rect) {
    let t = &app.theme;
    // What's on top has keys of its own, and says which.
    if app.cleaning.is_some() || app.help.is_some() || app.command.is_some() || app.prompt.is_some()
    {
        return;
    }
    if app.typing {
        let what = match app.filtering() {
            true => " type to filter   ",
            false => " type to search   ",
        };
        let mut spans = vec![Span::styled(what, t.muted())];
        for (k, v) in [("↑↓", "move"), ("⏎", "done"), ("esc", "cancel")] {
            spans.push(Span::styled(k, t.accent()));
            spans.push(Span::styled(format!(" {v}  "), t.muted()));
        }
        f.render_widget(Paragraph::new(Line::from(spans)), area);
        return;
    }
    // Nothing read yet: nothing to move in or act on.
    if app.data.is_none() {
        let mut keys = vec![("?", "help"), ("q", "quit")];
        if app.error.is_some() {
            keys.insert(0, ("r", "try again"));
        }
        let mut spans = vec![Span::raw(" ")];
        for (k, v) in keys {
            spans.push(Span::styled(k, t.accent()));
            spans.push(Span::styled(format!(" {v}  "), t.muted()));
        }
        f.render_widget(Paragraph::new(Line::from(spans)), area);
        return;
    }
    // Something marked to compare: what, first, so it's never forgotten;
    // then the keys, with `d` saying what it does here. Narrow, the name
    // gives way.
    let mark = app.marked_label().map(|m| match area.width {
        110.. => format!(" ⇄ marked: {}  ", trek_core::format::brief(&m, 36)),
        70.. => " ⇄ marked  ".to_string(),
        _ => " ⇄ ".to_string(),
    });
    let mark_w = mark.as_ref().map_or(0, |m| m.width());
    // Only the keys that work on the selected row: a key that would just
    // say "select a root" is left out.
    let keys = super::keys::bar(app, area.width.saturating_sub(mark_w as u16));
    let mut spans = match mark {
        Some(m) => vec![Span::styled(m, t.accent())],
        None => vec![Span::raw(" ")],
    };
    for (k, v) in keys {
        spans.push(Span::styled(k.to_string(), t.accent()));
        spans.push(Span::styled(format!(" {v}  "), t.muted()));
    }
    f.render_widget(Paragraph::new(Line::from(spans)), area);
}

/// A toast's message in rows `room` wide, three at most: past that, the
/// third ends at a word, with "…".
fn toast_rows(msg: &str, room: usize) -> Vec<String> {
    const MOST: usize = 3;
    let mut rows = super::help::wrap(msg, room);
    if rows.len() > MOST {
        // With the next row after it, it can't fit: cut_words cuts it.
        let more = format!("{} {}", rows[MOST - 1], rows[MOST]);
        rows.truncate(MOST);
        rows[MOST - 1] = cut_words(&more, room);
    }
    rows
}

/// A short message, near the bottom, but never over the selected row
/// (`cursor`). One too long for a line goes on to the next, up to three.
/// Where it drew the message.
fn draw_toast(f: &mut Frame, t: &Theme, msg: &str, body: Rect, cursor: Option<u16>) -> Rect {
    let room = body.width.saturating_sub(8) as usize;
    let rows = toast_rows(msg, room);
    let wide = rows.iter().map(|r| r.width()).max().unwrap_or(0) as u16;
    let (w, h) = (wide + 4, rows.len() as u16 + 2);
    let mut area = Rect {
        x: body.x + body.width.saturating_sub(w + 2),
        y: body.y + body.height.saturating_sub(h + 1),
        width: w,
        height: h,
    };
    // Over the selected row it would hide what it's about: just above it
    // then, or just below.
    if let Some(y) = cursor.filter(|y| (area.y..area.y + h).contains(y)) {
        let above = y.checked_sub(h).filter(|&a| a >= body.y);
        let below = Some(y + 1).filter(|&b| b + h <= body.y + body.height);
        area.y = above.or(below).unwrap_or(area.y);
    }
    f.render_widget(Clear, area);
    let lines: Vec<Line> = rows.into_iter().map(Line::from).collect();
    f.render_widget(Paragraph::new(lines).block(block(t, Line::from(""))), area);
    area
}

#[cfg(test)]
mod tests {
    use super::super::app::Tab;
    use super::*;
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    use ratatui::style::Color;

    /// The cells of a frame that carry a colour, as "x,y fg bg".
    fn coloured(app: &mut App, w: u16, h: u16) -> Vec<String> {
        let mut term = Terminal::new(TestBackend::new(w, h)).unwrap();
        term.draw(|f| draw(f, app)).unwrap();
        let buf = term.backend().buffer();
        let mut out = Vec::new();
        for y in 0..h {
            for x in 0..w {
                let c = &buf[(x, y)];
                if c.fg != Color::Reset || c.bg != Color::Reset {
                    out.push(format!("{x},{y} {:?} {:?} {:?}", c.symbol(), c.fg, c.bg));
                }
            }
        }
        out
    }

    #[test]
    fn a_long_toast_ends_at_a_word() {
        // Rows that fill the line, so the "…" has no room to spare.
        let msg = "aaaaa bbbbb cccc ddd ".repeat(4);
        let rows = toast_rows(&msg, 20);
        assert_eq!(rows.len(), 3, "{rows:?}");
        assert_eq!(rows[2], "aaaaa bbbbb cccc…");
    }

    #[test]
    fn the_platform_says_what_is_known_and_no_more() {
        let mut d = trek_core::fixture::loaded();
        d.system.os = "linux".into();
        d.system.nixos = false;
        d.system.nix_version = None;
        assert_eq!(platform(&d), "linux");
        d.system.nix_version = Some("2.31.5".into());
        assert_eq!(platform(&d), "linux · Nix 2.31.5");
        d.snapshot.source = Some(trek_core::store::Source::NixCommand);
        d.system.nix_version = None;
        assert_eq!(platform(&d), "linux · slow mode");
    }

    #[test]
    fn without_colour_nothing_is_coloured() {
        let theme = Theme::new(false, true);
        let mut app = App::new_with(trek_core::fixture::loaded(), theme);
        app.rebuild_rows();
        let press = |app: &mut App, k: KeyCode| {
            super::super::on_key(app, KeyEvent::new(k, KeyModifiers::NONE))
        };
        for tab in Tab::ALL {
            app.switch_tab(tab);
            for (w, h) in [(60, 16), (100, 30), (137, 41), (320, 75)] {
                let c = coloured(&mut app, w, h);
                assert!(
                    c.is_empty(),
                    "{tab:?} at {w}x{h}: {:?}",
                    &c[..c.len().min(5)]
                );
            }
            // A page further in, too.
            press(&mut app, KeyCode::Down);
            press(&mut app, KeyCode::Enter);
            for (w, h) in [(60, 16), (137, 41)] {
                let c = coloured(&mut app, w, h);
                assert!(
                    c.is_empty(),
                    "in {tab:?} at {w}x{h}: {:?}",
                    &c[..c.len().min(5)]
                );
            }
            press(&mut app, KeyCode::Esc);
        }
    }
}
