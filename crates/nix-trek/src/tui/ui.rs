//! Drawing. One frame: header, trail + list, inspector, keys. See DESIGN.md
//! section 6.

use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Clear, Padding, Paragraph, Wrap};
use trek_core::analysis::{Holder, Impact};
use trek_core::commands::{self, Shown};
use trek_core::format::{age, bytes, count, ellipsize, plural};
use trek_core::load::{Loaded, now};
use trek_core::report;
use trek_core::roots::{Category, RootKind, tilde};
use trek_core::sharing::Sharing;
use unicode_width::UnicodeWidthStr;

use super::app::{
    App, Asked, Bucket, CommandMenu, GenRow, Link, MenuItem, Row, SHARED_SECTION, Tab, View,
};
use super::theme::Theme;
use super::treemap::Highlight;
use trek_core::installed::Config;

const SPINNER: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];
/// Below this width the inspector hides unless asked for with `i`.
pub const INSPECTOR_MIN_WIDTH: u16 = 96;

pub fn draw(f: &mut Frame, app: &mut App) {
    let area = f.area();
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
    draw_header(f, app, header);
    if app.level().view == View::Home && app.data.is_some() {
        super::home::draw(f, app, body);
    } else {
        draw_page(f, app, body);
    }
    draw_keys(f, app, keys);

    if let Some((msg, at)) = &app.toast
        && at.elapsed().as_millis() < 2500
    {
        draw_toast(f, &app.theme, msg, body);
    }
    if app.help.is_some() {
        super::help::draw(f, app, area);
    }
    super::cleanup::draw(f, app, area);
    if let Some(m) = &app.command {
        draw_command(f, &app.theme, m, area);
    }
}

/// Where things are, the same on every page, so moving around changes what
/// the panes say and never where they are: the list you move in on the
/// left, what it means on the right (the map, and the details under it).
/// Narrow: the map above the list, and `i` swaps it for the details.
pub struct Panes {
    pub list: Rect,
    pub map: Option<Rect>,
    pub about: Option<Rect>,
}

pub fn panes(area: Rect, inspector: Option<bool>) -> Panes {
    if area.width < INSPECTOR_MIN_WIDTH {
        let top = (area.height * 2 / 5).max(5);
        let [top, list] =
            Layout::vertical([Constraint::Length(top), Constraint::Fill(1)]).areas(area);
        let details = inspector == Some(true);
        return Panes {
            list,
            map: (!details).then_some(top),
            about: details.then_some(top),
        };
    }
    let w = (area.width * 12 / 25).clamp(50, 112);
    let [list, right] =
        Layout::horizontal([Constraint::Length(w), Constraint::Fill(1)]).areas(area);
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
    let p = panes(area, app.inspector);
    draw_main(f, app, p.list);
    if let Some(area) = p.map {
        match app.found() {
            Some(_) => super::find::ways_panel(f, app, area),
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
        return super::home::change_panel(f, &t, name, g, inside);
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
        // The pane stays, so nothing jumps when there is a map again.
        return f.render_widget(block(&t, Line::default()), area);
    };
    let mut bytes_in: u64 = m.groups.iter().map(|g| g.bytes).sum();
    let mut title = vec![Span::styled(format!(" {} ", m.title), t.heading())];
    if let Some(gone) = &gone {
        let paths = m.groups.iter().flat_map(|g| g.biggest());
        let left = paths.filter(|&&p| !gone[p as usize]);
        bytes_in = left.map(|&p| d.snapshot.nar_size[p as usize]).sum();
        title = vec![Span::styled(" left to delete ", t.heading())];
    }
    if m.groups.len() == 1 {
        let of = match m.of {
            Some(all) => format!("of the {} it needs in all ", bytes(all)),
            None => String::new(),
        };
        title.push(Span::styled(format!("{} {of}", bytes(bytes_in)), t.muted()));
    }
    let b = super::home::with_legend(&t, title, area.width);
    let inner = b.inner(area);
    f.render_widget(b, area);
    let hi = Highlight {
        path: m.path,
        set: m.set.as_deref(),
        gone: gone.as_deref(),
    };
    super::treemap::draw(f, &t, &d, inner, &m.groups, hi);
}

pub fn block<'a>(t: &Theme, title: Line<'a>) -> Block<'a> {
    Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(t.border())
        .title(title)
        .padding(Padding::horizontal(1))
}

// --- header: the pulse bar ---------------------------------------------------

fn platform(d: &Loaded) -> String {
    let os = if d.system.nixos {
        "NixOS".to_string()
    } else if d.system.os == "macos" {
        "macOS".to_string()
    } else {
        d.system.os.clone()
    };
    let nix = d
        .system
        .nix_version
        .as_deref()
        .map(|v| format!("Nix {v}"))
        .unwrap_or_default();
    let src = match d.snapshot.source {
        Some(trek_core::store::Source::NixCommand) => " · slow mode",
        _ => "",
    };
    format!(" {os} · {nix}{src} ")
}

/// One line: the name, the pages, and what matters wherever you are.
fn draw_header(f: &mut Frame, app: &App, area: Rect) {
    let t = &app.theme;
    let width = area.width as usize;
    let mut left = vec![Span::styled(" nix-trek  ", t.accent())];
    left.extend(tabs(app));
    let spinner = SPINNER[app.spinner % SPINNER.len()];
    match (&app.data, &app.error) {
        (None, Some(e)) => left.push(Span::styled(
            format!("  could not read the store: {e}"),
            t.warn(),
        )),
        (None, None) => left.push(Span::styled(
            format!("  {spinner} reading the store and its roots…"),
            t.muted(),
        )),
        (Some(d), _) => {
            if let Some(e) = &d.roots_error {
                left.push(Span::styled(
                    format!("  ▲ GC roots unreadable, so every number is wrong: {e}"),
                    t.warn(),
                ));
            }
            if d.system.is_root {
                left.push(Span::styled("  running as root", t.warn()));
            }
        }
    }
    let used: usize = left.iter().map(|s| s.content.width()).sum();
    f.render_widget(Paragraph::new(Line::from(left)), area);

    let Some(d) = &app.data else { return };
    // On the right, as much as fits; the first to go comes first.
    let read = age(now().saturating_sub(d.roots_read_at));
    let fresh = if app.loading {
        format!("{spinner} refreshing")
    } else if read == "just now" {
        "just read".to_string()
    } else {
        format!("read {read} ago")
    };
    let a = &d.analysis;
    let mut right: Vec<Span> = vec![
        Span::styled(platform(d).trim().to_string(), t.muted()),
        Span::styled(fresh, t.muted()),
    ];
    if app.level().view != View::Home {
        right.push(Span::styled(
            format!("{} garbage", bytes(a.garbage_bytes)),
            t.garbage(),
        ));
        right.push(Span::styled(bytes(a.total_bytes), t.heading()));
    }
    if d.system.reboot_pending() {
        right.push(Span::styled("▲ restart pending", t.warn()));
    }
    let w = |v: &[Span]| v.iter().map(|s| s.content.width() + 3).sum::<usize>();
    while !right.is_empty() && used + w(&right) + 1 > width {
        right.remove(0);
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

fn tabs<'a>(app: &App) -> Vec<Span<'a>> {
    let t = &app.theme;
    let mut v = Vec::new();
    for (i, tab) in Tab::ALL.into_iter().enumerate() {
        let n = i + 1;
        if tab == app.tab {
            v.push(Span::styled(format!(" {n} {} ", tab.name()), t.pill()));
        } else {
            v.push(Span::styled(format!(" {n} "), t.accent()));
            v.push(Span::styled(format!("{} ", tab.name()), t.muted()));
        }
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
            vec![Line::from(vec![
                Span::styled(SPINNER[app.spinner % SPINNER.len()], t.accent()),
                Span::raw(" reading the store…"),
            ])]
        };
        f.render_widget(Paragraph::new(msg).wrap(Wrap { trim: true }), inner);
        return;
    };

    // The trail is the panel's title.
    let mut trail = app.trail();
    let mut dropped = false;
    while trail.len() > 1
        && trail.iter().map(|c| c.width() + 3).sum::<usize>() + 2 > area.width as usize
    {
        trail.remove(0);
        dropped = true;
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
    crumbs.push(Span::raw(" "));
    let frame = block(&t, Line::from(crumbs));
    let inner = frame.inner(area);
    let [head_area, list_area] =
        Layout::vertical([Constraint::Length(1), Constraint::Min(1)]).areas(inner);
    let w = inner.width as usize;
    let level = app.level();
    f.render_widget(
        Paragraph::new(view_heading(&t, d, &level.view, app.typing, all, w)),
        head_area,
    );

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
    app.page = height.max(1);
    let level = app.stack.last_mut().unwrap();
    let selected = level.selected.min(rows.saturating_sub(1 + button));
    if selected < level.offset {
        level.offset = selected;
    } else if selected >= level.offset + height {
        level.offset = selected + 1 - height;
    }
    let level = app.level();
    let sharing = app.sharing.as_ref();
    let value = |r: &Row| row_value(d, sharing, r);
    let ctx = RowCtx {
        sharing,
        history: &app.history,
        places: &app.places,
        choices: &app.choices,
        ticked: &app.ticked,
        plan: app.planned(),
        app,
        have: have.as_ref(),
        reading: app.asked == Asked::Reading,
        failed: matches!(app.asked, Asked::Failed(_)),
        focus: match app.selected_row() {
            Some(Row::Holder(h)) => Some(*h),
            _ => None,
        },
        max: level.rows.iter().map(value).max().unwrap_or(0).max(1),
    };
    let draw_row = |i: usize| {
        let line = row_line(&t, d, &level.view, &level.rows[i], &ctx, w);
        if i == level.selected && level.rows[i].selectable() {
            line.patch_style(t.selected())
        } else {
            line
        }
    };
    let shown = level.offset..rows.saturating_sub(button).min(level.offset + height);
    let lines: Vec<Line> = shown.map(draw_row).collect();
    f.render_widget(Paragraph::new(lines), list_area);
    if let Some(area) = button_area {
        f.render_widget(Paragraph::new(draw_row(rows - 1)), area);
    }

    // Footer: position, and whether the list was cut.
    let mut foot = vec![Span::styled(
        format!(
            " {}/{}",
            level
                .rows
                .iter()
                .take(level.selected + 1)
                .filter(|r| r.selectable())
                .count(),
            level.rows.iter().filter(|r| r.selectable()).count()
        ),
        t.muted(),
    )];
    if let Some(total) = level.truncated {
        foot.push(Span::styled(
            format!(
                " · biggest {} of {} shown",
                level.rows.len(),
                count(total as u64)
            ),
            t.muted(),
        ));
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
}

fn heading_cols<'a>(t: &Theme, left: &str, cols: &[(&str, usize)], w: usize) -> Line<'a> {
    let right: usize = cols.iter().map(|(_, cw)| cw + 2).sum();
    let mut s = format!("  {}", left);
    let pad = w.saturating_sub(s.width() + right);
    s.push_str(&" ".repeat(pad));
    for (c, cw) in cols {
        s.push_str("  ");
        s.push_str(&format!("{c:>cw$}"));
    }
    Line::from(Span::styled(s, t.muted()))
}

/// Whether a root's size with all it needs fits beside its name.
fn with_deps(w: usize) -> bool {
    w >= 66
}

/// Whether "kept by" fits beside a path's name and size.
fn kept_by_fits(w: usize) -> bool {
    w >= 66
}

/// The width of the "comes from" column of the installed page.
fn asked_width(w: usize) -> usize {
    if w < 54 { 0 } else { (w * 3 / 8).min(40) }
}

fn size_kept(w: usize) -> &'static [(&'static str, usize)] {
    let cols = &[("size", 9), ("kept by", 22)];
    if kept_by_fits(w) { cols } else { &cols[..1] }
}

/// Whether the path count fits next to the space page's other columns.
fn overview_paths(w: usize) -> bool {
    w >= 66
}

fn view_heading<'a>(
    t: &Theme,
    d: &Loaded,
    view: &View,
    typing: bool,
    all: u32,
    w: usize,
) -> Line<'a> {
    match view {
        View::Space => {
            let paths = overview_paths(w);
            let mut cols: Vec<(&str, usize)> = Vec::new();
            cols.push(("share", 5));
            cols.push(("size", 9));
            if paths {
                cols.push(("paths", 12));
            }
            heading_cols(t, "WHERE THE SPACE IS", &cols, w)
        }
        View::Home => Line::default(),
        View::Installed => {
            let aw = asked_width(w);
            let mut cols = vec![("size", 9)];
            let head = format!("{:<aw$}", "comes from");
            if aw > 0 {
                cols.insert(0, (head.as_str(), aw));
            }
            heading_cols(t, "PACKAGE", &cols, w)
        }
        View::AllRoots | View::Category(_) | View::Generations => {
            let mut cols = vec![("frees alone", 11)];
            if with_deps(w) {
                cols.push(("with deps", 9));
            }
            if matches!(view, View::Generations) && w >= GEN_AGE_WIDTH {
                cols.insert(0, ("made", 14));
            }
            let what = match view {
                View::Generations => "GENERATION   WHAT CHANGED",
                _ => "ROOT",
            };
            heading_cols(t, what, &cols, w)
        }
        View::Group(names, running) => {
            let who = super::app::find_group_label(d, names, *running);
            heading_cols(
                t,
                &format!(
                    "SHARED BY {}",
                    ellipsize(&who, w.saturating_sub(24).clamp(12, 56))
                ),
                &[("size", 9)],
                w,
            )
        }
        View::Shared => heading_cols(t, "SHARED PATH", size_kept(w), w),
        View::Cleanup => heading_cols(t, "WHAT CAN GO", clean_cols(w), w),
        View::Garbage => heading_cols(t, "GARBAGE", &[("size", 9)], w),
        View::Frees(b) => {
            let name = super::app::subject(d, b);
            heading_cols(
                t,
                &format!(
                    "REMOVING {} WOULD FREE",
                    ellipsize(&name, w.saturating_sub(36).clamp(12, 48))
                ),
                &[("size", 9)],
                w,
            )
        }
        View::Why(b) => {
            let name = super::app::subject(d, b);
            heading_cols(
                t,
                &format!(
                    "WHY IS {} HERE",
                    ellipsize(&name, w.saturating_sub(14).clamp(12, 40))
                ),
                &[],
                w,
            )
        }
        View::Needs(b) | View::NeedsAll(b) | View::Build(b, _) => {
            needs_heading(t, d, view, b, all, w)
        }
        View::Search(q) => {
            let cursor = if typing { "█" } else { "" };
            Line::from(vec![
                Span::styled("  / ", t.accent()),
                Span::styled(
                    format!("{}{cursor}", ellipsize(q, w.saturating_sub(8))),
                    t.heading(),
                ),
            ])
        }
    }
}

/// "WHAT hello NEEDS   direct 4 · all 5", the mode you are in standing out.
fn needs_heading<'a>(
    t: &Theme,
    d: &Loaded,
    view: &View,
    base: &str,
    all: u32,
    w: usize,
) -> Line<'a> {
    let build = matches!(view, View::Build(..));
    let page = d.snapshot.lookup(base).and_then(|p| {
        if build {
            trek_core::build::recipe(&d.snapshot, p)
        } else {
            Some(p)
        }
    });
    // A build page leaves the recipe itself out of its list.
    let all = if build { all.saturating_sub(1) } else { all };
    let direct = page.map_or(0, |p| {
        let refs = d.snapshot.refs.succ(p);
        refs.iter().filter(|&&c| c != p).count()
    });
    let whole = matches!(view, View::NeedsAll(_) | View::Build(_, true));
    let mode = |on: bool| if on { t.heading() } else { t.muted() };
    let cols: &[(&str, usize)] = if build {
        &[("on disk", 9)]
    } else if whole {
        &[("size", 9)]
    } else {
        &[("only via", 9), ("with deps", 9)]
    };
    let (direct, all) = (format!("direct {direct}"), format!("all {all}"));
    let right: usize = cols.iter().map(|(_, cw)| cw + 2).sum();
    let fixed = "  BUILDING  NEEDS    · ".width() + direct.width() + all.width() + right;
    let room = w.saturating_sub(fixed).clamp(8, 36);
    let name = super::app::subject(d, base);
    let verb = if build { "BUILDING" } else { "WHAT" };
    let name = ellipsize(
        if build {
            name.trim_end_matches(".drv")
        } else {
            &name
        },
        room,
    );
    // The trail above says whose needs these are, if there's no room to.
    let what = if fixed + 20 <= w {
        format!("  {verb} {name} NEEDS   ")
    } else {
        "  NEEDS   ".into()
    };
    let mut spans = vec![
        Span::styled(what, t.muted()),
        Span::styled(direct, mode(!whole)),
        Span::styled(" · ", t.muted()),
        Span::styled(all, mode(whole)),
    ];
    let used: usize = spans.iter().map(|s| s.content.width()).sum();
    spans.push(Span::raw(" ".repeat(w.saturating_sub(used + right))));
    for (c, cw) in cols {
        spans.push(Span::styled(format!("  {c:>cw$}"), t.muted()));
    }
    Line::from(spans)
}

/// Left text plus right-aligned columns, fitted to `w`.
fn columns<'a>(left: Vec<Span<'a>>, right: Vec<(Span<'a>, usize)>, w: usize) -> Line<'a> {
    let right_w: usize = right.iter().map(|(_, cw)| cw + 2).sum();
    let avail = w.saturating_sub(right_w + 1);
    let mut spans = Vec::new();
    let mut used = 0;
    for s in left {
        let sw = s.content.width();
        if used + sw <= avail {
            used += sw;
            spans.push(s);
        } else {
            let room = avail.saturating_sub(used);
            if room > 0 {
                spans.push(Span::styled(ellipsize(&s.content, room), s.style));
                used += room;
            }
            break;
        }
    }
    spans.push(Span::raw(" ".repeat(avail.saturating_sub(used) + 1)));
    for (s, cw) in right {
        let c = ellipsize(&s.content, cw);
        spans.push(Span::raw("  "));
        spans.push(Span::styled(format!("{c:>cw$}"), s.style));
    }
    Line::from(spans)
}

fn kept_by(d: &Loaded, mask: u8) -> String {
    let names: Vec<&str> = Category::from_bits(mask)
        .map(|c| match c {
            Category::SystemGenerations => "system",
            Category::ProfileGenerations => "profiles",
            Category::Channels => "channels",
            Category::BuildResults => "builds",
            Category::DevShells => "dev shells",
            Category::RunningPrograms => "running",
            Category::Other => "other",
        })
        .collect();
    let _ = d;
    names.join(" + ")
}

fn holder_style(t: &Theme, d: &Loaded, h: &Holder) -> Style {
    if h.roots.iter().any(|&r| d.roots[r].current) {
        t.current()
    } else if h.held_elsewhere {
        t.muted()
    } else {
        t.live()
    }
}

/// "65 packages", and what else there is to say.
pub fn place_note(p: &trek_core::installed::Place) -> String {
    let n = plural(p.items.len() as u64, "package", "packages");
    match p.note {
        Some(more) => format!("{n}, {more}"),
        None => n,
    }
}

/// What a row needs beyond the store: the sharing map, and the root the
/// cursor is on (its groups are marked).
struct RowCtx<'s> {
    sharing: Option<&'s Sharing>,
    history: &'s [trek_core::history::Profile],
    places: &'s [trek_core::installed::Place],
    choices: &'s [trek_core::cleanup::Choice],
    ticked: &'s std::collections::BTreeSet<String>,
    plan: Option<&'s trek_core::cleanup::Plan>,
    app: &'s App,
    have: Option<&'s std::sync::Arc<report::Have>>,
    reading: bool,
    failed: bool,
    focus: Option<usize>,
    /// The biggest row's size: the length of a full bar.
    max: u64,
}

/// From this width a generation's row says when it was made.
const GEN_AGE_WIDTH: usize = 70;

/// What a row's bar measures.
fn row_value(d: &Loaded, sharing: Option<&Sharing>, row: &Row) -> u64 {
    let a = &d.analysis;
    match row {
        Row::Bucket(Bucket::Only(c)) => a
            .categories
            .iter()
            .find(|x| x.category == *c)
            .map_or(0, |x| x.only_bytes),
        Row::Bucket(Bucket::Shared) => a.shared_bytes,
        Row::Bucket(Bucket::Garbage) => a.garbage_bytes,
        Row::Holder(h) => {
            let h = &a.holders[*h];
            h.closure_bytes.max(h.frees_alone_bytes)
        }
        Row::Path(p) => d.snapshot.nar_size[*p as usize],
        Row::Dep(dep) => dep.closure_bytes,
        Row::Recipe(_, r) => r.unwrap_or(0),
        Row::Group(g) => sharing.map_or(0, |s| s.groups[*g as usize].bytes),
        _ => 0,
    }
}

/// `columns`, with a bar between the name and the numbers when there's
/// room: it leads the eye across and shows the size at a glance.
fn columns_bar<'a>(
    t: &Theme,
    left: Vec<Span<'a>>,
    parts: &[(f64, Style)],
    right: Vec<(Span<'a>, usize)>,
    w: usize,
) -> Line<'a> {
    let right_w: usize = right.iter().map(|(_, cw)| cw + 2).sum();
    let avail = w.saturating_sub(right_w + 1);
    let name_w = (avail * 9 / 20).clamp(36, 64);
    let bar_w = avail.saturating_sub(name_w);
    if bar_w < 16 {
        return columns(left, right, w);
    }
    let mut spans = columns(left, vec![], name_w).spans;
    spans.extend(super::home::bar(t, parts, bar_w));
    spans.push(Span::raw(" "));
    for (s, cw) in right {
        let c = ellipsize(&s.content, cw);
        spans.push(Span::styled(format!("  {c:>cw$}"), s.style));
    }
    Line::from(spans)
}

/// The columns of the cleanup page.
fn clean_cols(w: usize) -> &'static [(&'static str, usize)] {
    let cols = &[("made", 14), ("frees alone", 12)];
    if w >= 58 { cols } else { &cols[1..] }
}

/// A generation that could go, with its tick.
fn clean_row<'a>(t: &Theme, d: &Loaded, g: &GenRow, cx: &RowCtx, w: usize) -> Line<'a> {
    let it = cx
        .history
        .get(g.profile)
        .and_then(|p| p.generations.get(g.index));
    let (Some(it), Some(c)) = (it, super::cleanup::choice(cx.choices, g)) else {
        return Line::default();
    };
    let going = cx.ticked.contains(&c.link);
    let (mark, style) = match (c.kept, going) {
        (Some(_), _) => ("   ", t.muted()),
        (None, true) => ("[x]", t.garbage()),
        (None, false) => ("[ ]", t.muted()),
    };
    let mut left = vec![
        Span::styled(format!("  {mark} "), style),
        Span::styled(
            format!("{:<5}", it.number),
            if it.current { t.current() } else { t.heading() },
        ),
    ];
    let cols = clean_cols(w);
    let frees = if c.kept.is_some() {
        Span::styled("can't delete", t.muted())
    } else {
        Span::raw(bytes(trek_core::cleanup::frees_alone(d, cx.history, c)))
    };
    let mut right = vec![(frees, 12)];
    if cols.len() > 1 {
        let when = super::cleanup::made(it.created);
        right.insert(0, (Span::styled(when, t.muted()), 14));
    }
    let used: usize = right.iter().map(|(_, cw)| cw + 2).sum::<usize>() + 12;
    match c.kept {
        Some(k) => left.push(Span::styled(k.why(), t.muted())),
        None => left.extend(super::home::change_words(t, it, w.saturating_sub(used))),
    }
    columns(left, right, w)
}

/// The width of the "kept by" column of sharing groups.
fn kept_width(w: usize) -> usize {
    (w / 2).clamp(16, 52)
}

fn row_line<'a>(t: &Theme, d: &Loaded, view: &View, row: &Row, cx: &RowCtx, w: usize) -> Line<'a> {
    let a = &d.analysis;
    let s = &d.snapshot;
    let frac = |v: u64| v as f64 / cx.max as f64;
    match row {
        Row::Section(sec) if sec == SHARED_SECTION => {
            // A heading with its own columns: the groups below line up
            // under "size" and "kept by", not under the roots' columns.
            let kw = kept_width(w);
            let mut spans = vec![Span::styled(format!("  {sec}"), t.heading())];
            if cx.focus.is_some() {
                spans.push(Span::styled(
                    "   ▸ shared with the selected root",
                    t.muted(),
                ));
            }
            let used: usize = spans.iter().map(|s| s.content.width()).sum();
            let cols = format!("{:>9}  {:<kw$}", "size", "kept by");
            if used + cols.width() <= w {
                spans.push(Span::raw(" ".repeat(w - used - cols.width())));
                spans.push(Span::styled(cols, t.muted()));
            }
            Line::from(spans)
        }
        Row::Group(g) => {
            let Some(sh) = cx.sharing else {
                return Line::from("");
            };
            let g = *g as usize;
            let gr = &sh.groups[g];
            let mark = match cx.focus {
                Some(h) if sh.holders(g).contains(h) || sh.running(g).contains(h) => "▸ ",
                _ => "  ",
            };
            let kw = kept_width(w);
            let who = report::describe_group(d, sh, g);
            columns_bar(
                t,
                vec![
                    Span::styled(mark.to_string(), t.accent()),
                    Span::styled("■ ", t.shared()),
                    Span::raw(report::group_name(d, gr)),
                ],
                &[(frac(gr.bytes), t.shared())],
                vec![
                    (Span::raw(bytes(gr.bytes)), 9),
                    (
                        Span::styled(format!("{:<kw$}", ellipsize(&who, kw)), t.shared()),
                        kw,
                    ),
                ],
                w,
            )
        }
        Row::Insight(_) => Line::default(),
        Row::Found(i, why) => match cx.app.packages() {
            Some(l) => super::find::row(t, l, *i, why, super::find::here(cx.have, l, *i), w),
            None => Line::default(),
        },
        Row::Section(sec) if matches!(view, View::Search(_)) => {
            let (title, note) = sec.split_once('\t').unwrap_or((sec, ""));
            super::home::section(t, &format!("  {title}"), note, w)
        }
        Row::Place(i) => {
            let Some(p) = cx.places.get(*i) else {
                return Line::default();
            };
            let mut note = place_note(p);
            if cx.reading && p.kind == trek_core::installed::Kind::System {
                note.push_str(" · reading your config…");
            }
            super::home::section(t, &format!("  {}", p.title), &note, w)
        }
        Row::Package(r) => {
            let Some(i) = cx.places.get(r.place).and_then(|p| p.items.get(r.index)) else {
                return Line::default();
            };
            let (style, size) = match i.path {
                Some(p) => (
                    state_style(t, a.mask[p as usize]),
                    Span::raw(bytes(i.bytes)),
                ),
                None => (t.muted(), Span::styled("—", t.muted())),
            };
            let mut right = vec![(size, 9)];
            let aw = asked_width(w);
            if aw > 0 {
                let asked = i.origin.as_ref().map(|o| o.short()).unwrap_or_default();
                let asked = format!("{:<aw$}", ellipsize(&asked, aw));
                right.insert(0, (Span::styled(asked, t.muted()), aw));
            }
            let mut left = vec![Span::styled("  ● ", style), Span::raw(i.name.clone())];
            // All of the version, or none: "2.…224" tells nobody anything.
            let taken: usize = right.iter().map(|(_, cw)| cw + 2).sum::<usize>() + 5;
            if taken + i.name.width() + 1 + i.version.width() <= w {
                left.push(Span::styled(format!(" {}", i.version), t.muted()));
            }
            columns(left, right, w)
        }
        Row::Gen(g) if *view == View::Cleanup => clean_row(t, d, g, cx, w),
        Row::Link(Link::CleanNow) => {
            let Some(p) = cx.plan else {
                return Line::default();
            };
            let style = if p.is_empty() { t.muted() } else { t.pill() };
            let what = super::cleanup::offer(p);
            let label = if p.is_empty() {
                what
            } else {
                format!(" clean up: {what} ")
            };
            let mut spans = vec![Span::raw("  "), Span::styled(label, style)];
            if !p.is_empty() {
                spans.push(Span::styled("  x", t.accent()));
            }
            columns(spans, vec![], w)
        }
        Row::Bucket(Bucket::Garbage) if *view == View::Cleanup => {
            let note = match w {
                0..52 => String::new(),
                _ => "  nothing needs it".into(),
            };
            columns(
                vec![
                    Span::styled("  ■ ", t.garbage()),
                    Span::raw("garbage"),
                    Span::styled(note, t.muted()),
                ],
                vec![(Span::raw(bytes(a.garbage_bytes)), 12)],
                w,
            )
        }
        Row::Gen(g) => {
            let Some(it) = cx
                .history
                .get(g.profile)
                .and_then(|p| p.generations.get(g.index))
            else {
                return Line::default();
            };
            let h = &a.holders[g.holder];
            let (dot, style) = if it.current {
                ("●", t.current())
            } else {
                ("○", t.muted())
            };
            let mut right = vec![(Span::raw(bytes(h.frees_alone_bytes)), 11)];
            if with_deps(w) {
                right.push((Span::styled(bytes(h.closure_bytes), t.muted()), 9));
            }
            if w >= GEN_AGE_WIDTH {
                let when = it
                    .created
                    .map(|c| age(now().saturating_sub(c)))
                    .unwrap_or_default();
                right.insert(0, (Span::styled(when, t.muted()), 14));
            }
            let used: usize = right.iter().map(|(_, cw)| cw + 2).sum::<usize>() + 16;
            let mut left = vec![
                Span::styled(format!("  {dot} "), style),
                Span::styled(
                    format!("{:<11}", it.number),
                    if it.current { t.current() } else { t.heading() },
                ),
            ];
            let room = w.saturating_sub(used);
            let mut tags = Vec::new();
            if it.current {
                tags.push(Span::styled("current  ", t.current()));
            }
            if it.booted {
                tags.push(Span::styled("booted here  ", t.muted()));
            }
            let tag_w: usize = tags.iter().map(|s| s.content.width()).sum();
            left.extend(tags);
            left.extend(super::home::change_words(t, it, room.saturating_sub(tag_w)));
            columns(left, right, w)
        }
        Row::Link(link) => {
            let (name, n) = match link {
                Link::ReadConfig if cx.failed => ("try again", String::new()),
                Link::ReadConfig => ("see which of these you asked for", String::new()),
                Link::AllFound(n) => ("show them all", count(*n as u64)),
                Link::GetList => {
                    let label = super::find::get_label(&cx.app.list, cx.app.fetching.as_deref());
                    return columns(
                        vec![Span::styled(format!("  → {label}"), t.accent())],
                        vec![],
                        w,
                    );
                }
                Link::Cleanup => ("clean up", format!("{} to free", bytes(a.garbage_bytes))),
                Link::CleanNow => unreachable!("drawn above"),
                Link::Roots => (
                    "every root, and what removing it frees",
                    plural(a.holders.len() as u64, "root", "roots"),
                ),
                Link::Sharing => (
                    "shared space, by who shares it",
                    cx.sharing.map_or("…".into(), |sh| {
                        plural(sh.groups.len() as u64, "group", "groups")
                    }),
                ),
            };
            columns(
                vec![Span::raw(format!("  → {name}"))],
                vec![(Span::styled(n, t.muted()), 16)],
                w,
            )
        }
        Row::Note(n) => Line::from(Span::styled(format!("  {n}"), t.muted())),
        Row::Section(sec) if *view == View::Cleanup => {
            let sudo = cx
                .choices
                .iter()
                .any(|c| c.sudo && cx.history[c.profile].name == *sec);
            let note = if sudo { "asks for sudo" } else { "" };
            super::home::section(t, &format!("  {sec}"), note, w)
        }
        Row::Section(sec) if *view == View::Generations => {
            super::home::section(t, &format!("  {sec}"), "", w)
        }
        Row::Section(sec) => Line::from(Span::styled(
            format!("  {sec}"),
            if matches!(view, View::Space) {
                t.muted()
            } else {
                t.heading()
            },
        )),
        Row::Bucket(b) => {
            let indent = if matches!(b, Bucket::Only(_)) {
                "    "
            } else {
                "  "
            };
            let (glyph, style, label, size, paths) = match b {
                Bucket::Only(c) => {
                    let st = a.categories.iter().find(|x| x.category == *c).unwrap();
                    (
                        "■",
                        t.live(),
                        c.label().to_string(),
                        st.only_bytes,
                        st.only_paths,
                    )
                }
                Bucket::Shared => (
                    "■",
                    t.shared(),
                    "shared by 2+ kinds of root".into(),
                    a.shared_bytes,
                    a.shared_paths,
                ),
                Bucket::Garbage => (
                    "■",
                    t.garbage(),
                    "garbage".into(),
                    a.garbage_bytes,
                    a.garbage_paths,
                ),
            };
            let share = size as f64 / a.total_bytes.max(1) as f64;
            let pct = if size > 0 && share < 0.005 {
                "<1%".to_string()
            } else {
                format!("{:>3.0}%", share * 100.0)
            };
            let mut right = Vec::new();
            right.push((Span::styled(pct, t.muted()), 5));
            right.push((Span::raw(bytes(size)), 9));
            if overview_paths(w) {
                right.push((
                    Span::styled(plural(paths as u64, "path", "paths"), t.muted()),
                    12,
                ));
            }
            columns_bar(
                t,
                vec![
                    Span::styled(format!("{indent}{glyph} "), style),
                    Span::raw(label),
                ],
                &[(frac(size), style)],
                right,
                w,
            )
        }
        Row::Holder(i) => {
            let h = &a.holders[*i];
            let style = holder_style(t, d, h);
            let desc = report::describe_holder(d, *i);
            let right = if matches!(view, View::Why(_)) {
                vec![(
                    Span::styled(format!("frees {}", bytes(h.frees_alone_bytes)), t.muted()),
                    16,
                )]
            } else {
                let mut v = vec![
                    (
                        Span::styled(
                            bytes(h.frees_alone_bytes),
                            if h.frees_alone_bytes == 0 {
                                t.muted()
                            } else {
                                Style::new()
                            },
                        ),
                        11,
                    ),
                    (Span::styled(bytes(h.closure_bytes), t.muted()), 9),
                ];
                v.truncate(if with_deps(w) { 2 } else { 1 });
                v
            };
            let left = vec![Span::styled("  ◆ ", style), Span::raw(desc)];
            if matches!(view, View::Why(_)) {
                return columns(left, right, w);
            }
            // What it frees alone, then what it shares.
            let shares = h.closure_bytes.saturating_sub(h.frees_alone_bytes);
            let parts = [
                (frac(h.frees_alone_bytes), style),
                (frac(shares), t.shared()),
            ];
            columns_bar(t, left, &parts, right, w)
        }
        Row::Path(p) => {
            let m = a.mask[*p as usize];
            let (glyph, style) = ("●", state_style(t, m));
            let mut right = vec![(Span::raw(bytes(s.nar_size[*p as usize])), 9)];
            match view {
                _ if !kept_by_fits(w) => {}
                View::Shared => right.push((Span::styled(kept_by(d, m), t.shared()), 22)),
                View::Why(_) | View::Search(_) => {
                    let status = if m == 0 {
                        "garbage".to_string()
                    } else {
                        kept_by(d, m)
                    };
                    right.push((Span::styled(status, style), 22));
                }
                _ => {}
            }
            let mut left = vec![Span::styled(format!("  {glyph} "), style)];
            left.extend(path_name(t, d, *p));
            columns_bar(t, left, &[(frac(s.nar_size[*p as usize]), style)], right, w)
        }
        Row::Step(p, from) => {
            let holder = (p == from)
                .then(|| a.holders.iter().position(|h| h.target == *p))
                .flatten();
            let left = match holder {
                Some(i) => vec![
                    Span::styled("  ◆ ", holder_style(t, d, &a.holders[i])),
                    Span::raw(report::describe_holder(d, i)),
                ],
                None => vec![
                    Span::styled("    → ", t.muted()),
                    Span::raw(s.display_name(*p).to_string()),
                ],
            };
            columns(
                left,
                vec![(Span::raw(bytes(s.nar_size[*p as usize])), 9)],
                w,
            )
        }
        Row::Recipe(p, result) => {
            let name = s.display_name(*p);
            let size = match result {
                Some(b) => Span::raw(bytes(*b)),
                None => Span::styled("—", t.muted()),
            };
            let style = state_style(t, a.mask[*p as usize]);
            columns_bar(
                t,
                vec![
                    Span::styled("  ● ", style),
                    Span::raw(name.trim_end_matches(".drv").to_string()),
                    Span::styled(".drv", t.muted()),
                ],
                &[(frac(result.unwrap_or(0)), style)],
                vec![(size, 9)],
                w,
            )
        }
        Row::Dep(dep) => {
            let style = state_style(t, a.mask[dep.path as usize]);
            let only = if dep.only_via_bytes > 0 {
                Span::raw(bytes(dep.only_via_bytes))
            } else {
                Span::styled("—", t.muted())
            };
            let rest = dep.closure_bytes.saturating_sub(dep.only_via_bytes);
            columns_bar(
                t,
                [Span::styled("  ● ", style)]
                    .into_iter()
                    .chain(path_name(t, d, dep.path))
                    .collect(),
                &[(frac(dep.only_via_bytes), style), (frac(rest), t.muted())],
                vec![
                    (only, 9),
                    (Span::styled(bytes(dep.closure_bytes), t.muted()), 9),
                ],
                w,
            )
        }
    }
}

/// A path's name, and whose it is when a root points at it: four paths
/// all called "profile" read as one until each says "your profile,
/// generation 5".
fn path_name<'a>(t: &Theme, d: &Loaded, p: u32) -> Vec<Span<'a>> {
    let name = d.snapshot.display_name(p);
    let mut v = vec![Span::raw(name.to_string())];
    if let Some(i) = d.analysis.holders.iter().position(|h| h.target == p) {
        // A running program's root is named after the path itself.
        let whose = report::describe_holder(d, i);
        v.push(Span::styled(
            format!(
                "  {}",
                whose.strip_prefix(name).unwrap_or(&whose).trim_start()
            ),
            t.muted(),
        ));
    }
    v
}

// --- inspector --------------------------------------------------------------------

/// Inspector labels: values start this many columns in, under the
/// arrowed lines ("↑ kept alive by") too.
const LABEL: usize = 16;

fn kv<'a>(t: &Theme, k: &str, v: String) -> Line<'a> {
    Line::from(vec![
        Span::styled(format!("{k:<LABEL$}"), t.muted()),
        Span::raw(v),
    ])
}

/// `changes`: what a generation changed too.
fn draw_inspector(f: &mut Frame, app: &mut App, area: Rect, changes: bool) {
    let t = app.theme;
    let b = block(&t, Line::from(Span::styled(" inspector ", t.muted())));
    let inner = b.inner(area);
    f.render_widget(b, area);
    let row = app.selected_row().cloned();
    let impact = match row {
        Some(ref r) if r.path().is_some() => app.impact_of(r.path().unwrap()).cloned(),
        _ => None,
    };
    let have = match row {
        Some(Row::Found(..)) => app.have(),
        _ => None,
    };
    let Some(d) = &app.data else { return };
    let w = inner.width as usize;
    let lines = match &row {
        None => vec![Line::from(Span::styled("nothing selected", t.muted()))],
        Some(Row::Note(_) | Row::Section(_) | Row::Place(_)) => vec![],
        Some(Row::Found(i, why)) => match app.packages() {
            Some(l) => {
                super::find::card(&t, l, *i, why, super::find::here(have.as_ref(), l, *i), w)
            }
            None => vec![],
        },
        Some(Row::Link(Link::GetList)) => {
            super::find::list_card(&t, app.packages().map(|l| &**l), w)
        }
        Some(Row::Link(Link::CleanNow)) => app
            .planned()
            .map(|p| super::cleanup::card(&t, p, w))
            .unwrap_or_default(),
        Some(Row::Link(Link::Cleanup)) => vec![para(
            &t,
            "Collect the garbage, and delete any older generations you choose. It shows you everything first.",
        )],
        Some(Row::Link(Link::Roots)) => vec![para(
            &t,
            "A root tells Nix to keep something. This lists them all, with what you would get back by removing each.",
        )],
        Some(Row::Link(Link::Sharing)) => vec![para(
            &t,
            "Much of the store is needed by several roots at once. This shows which roots share what: none of it can go until all of them do.",
        )],
        Some(Row::Link(Link::ReadConfig)) => vec![
            para(
                &t,
                "NixOS puts what you asked for and its own packages in one list. Your config says which is which, so nix-trek has Nix read it.",
            ),
            Line::from(""),
            para(
                &t,
                match app.config {
                    Some(Config::Flake { .. }) => {
                        "Your config is a flake, so Nix first copies its files into the store, as a rebuild does. Nothing is built."
                    }
                    _ => "Nothing is built or changed. It takes a few seconds.",
                },
            ),
        ],
        Some(Row::Package(r)) => {
            let Some(i) = app.places.get(r.place).and_then(|p| p.items.get(r.index)) else {
                return;
            };
            let mut card = match r.path {
                Some(p) => path_card(&t, d, p, impact.as_ref(), w),
                None => vec![
                    Line::from(Span::styled(i.name.clone(), t.heading())),
                    Line::from(""),
                    para(
                        &t,
                        "Your config has it, but the running system doesn't. The next `sudo nixos-rebuild switch` installs it.",
                    ),
                    Line::from(""),
                ],
            };
            if let Some(o) = &i.origin {
                // First: it's what the page is about.
                let at = if r.path.is_some() { 2 } else { card.len() };
                let mut why: Vec<Line> = o.long().into_iter().map(|(k, v)| kv(&t, k, v)).collect();
                if r.path.is_some() {
                    why.push(Line::from(""));
                }
                card.splice(at..at, why);
            }
            card
        }
        Some(Row::Bucket(b)) => bucket_card(&t, d, *b, w),
        Some(Row::Holder(i) | Row::Gen(GenRow { holder: i, .. })) => {
            let mut card = holder_card(&t, d, *i, w);
            if app.level().view == View::Cleanup
                && let Some(Row::Gen(g)) = &row
                && let Some(c) = app.choice(g)
            {
                let (s, style) = match c.kept {
                    Some(k) => (
                        format!("the {} generation can't be deleted", k.why()),
                        t.live(),
                    ),
                    None if app.ticked.contains(&c.link) => {
                        ("ticked: it will be deleted".into(), t.garbage())
                    }
                    None if !c.older => (
                        "newer than the one in use: you went back from it".into(),
                        t.muted(),
                    ),
                    None => ("⏎ ticks it".into(), t.muted()),
                };
                card.insert(1, Line::from(Span::styled(s, style)));
                // Not what the keys do here.
                if card.last().is_some_and(|l| l.to_string().starts_with('⏎')) {
                    card.pop();
                }
            }
            if let Some(sh) = &app.sharing {
                let n = (0..sh.groups.len())
                    .filter(|&g| sh.holders(g).contains(*i) || sh.running(g).contains(*i))
                    .count();
                if n > 0 && matches!(app.level().view, View::AllRoots) {
                    let at = card
                        .iter()
                        .position(|l| {
                            l.spans
                                .first()
                                .is_some_and(|s| s.content.starts_with("shares"))
                        })
                        .map_or(card.len(), |i| i + 1);
                    card.insert(
                        at,
                        kv(
                            &t,
                            "shared in",
                            format!(
                                "{} (marked ▸ in the list)",
                                plural(n as u64, "group", "groups")
                            ),
                        ),
                    );
                }
            }
            if let Some((_, g)) = app.selected_generation()
                && changes
            {
                let at = card
                    .iter()
                    .position(|l| {
                        l.spans
                            .first()
                            .is_some_and(|s| s.content.starts_with("shares"))
                    })
                    .map_or(card.len(), |i| i + 1);
                let room = (inner.height as usize).saturating_sub(card.len() + 1);
                card.splice(at..at, super::home::change_card(&t, g, w, room));
            }
            card
        }
        Some(Row::Group(g)) => match &app.sharing {
            Some(sh) => group_card(&t, d, sh, *g as usize, w),
            None => vec![],
        },
        Some(r) => match r.path() {
            Some(p) => path_card(&t, d, p, impact.as_ref(), w),
            None => vec![],
        },
    };
    f.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), inner);
}

fn para<'a>(t: &Theme, s: &str) -> Line<'a> {
    Line::from(Span::styled(s.to_string(), t.muted()))
}

fn bucket_card<'a>(t: &Theme, d: &Loaded, b: Bucket, w: usize) -> Vec<Line<'a>> {
    let a = &d.analysis;
    let mut out = Vec::new();
    match b {
        Bucket::Only(c) => {
            let st = a.categories.iter().find(|x| x.category == c).unwrap();
            out.push(Line::from(vec![
                Span::styled("■ ", t.live()),
                Span::styled(c.label(), t.heading()),
            ]));
            out.push(Line::from(""));
            out.push(kv(t, "size", bytes(st.only_bytes)));
            out.push(kv(t, "paths", count(st.only_paths as u64)));
            out.push(kv(t, "root links", count(st.roots as u64)));
            out.push(Line::from(""));
            out.push(para(
                t,
                &format!(
                    "Space that {} keep and nothing else does. Removing all of them would free it.",
                    c.label()
                ),
            ));
            let top: Vec<usize> = (0..a.holders.len())
                .filter(|&i| a.holders[i].category == c)
                .take(4)
                .collect();
            if !top.is_empty() {
                out.push(Line::from(""));
                out.push(Line::from(Span::styled(
                    "biggest here (frees alone)",
                    t.heading(),
                )));
                for i in top {
                    let h = &a.holders[i];
                    let label = ellipsize(&report::describe_holder(d, i), w.saturating_sub(11));
                    out.push(Line::from(vec![
                        Span::styled(format!("{:>9} ", bytes(h.frees_alone_bytes)), t.muted()),
                        Span::raw(label),
                    ]));
                }
            }
        }
        Bucket::Shared => {
            out.push(Line::from(vec![
                Span::styled("■ ", t.shared()),
                Span::styled("shared by 2+ kinds of root", t.heading()),
            ]));
            out.push(Line::from(""));
            out.push(kv(t, "size", bytes(a.shared_bytes)));
            out.push(kv(t, "paths", count(a.shared_paths as u64)));
            out.push(Line::from(""));
            out.push(para(t, "Kept by more than one kind of root, so removing any one kind frees none of it. Typically glibc, bash and the other basics everything needs."));
            push_biggest(t, d, &mut out, &a.biggest_shared, w);
        }
        Bucket::Garbage => {
            out.push(Line::from(vec![
                Span::styled("■ ", t.garbage()),
                Span::styled("garbage", t.heading()),
            ]));
            out.push(Line::from(""));
            out.push(kv(t, "size", bytes(a.garbage_bytes)));
            out.push(kv(t, "paths", count(a.garbage_paths as u64)));
            out.push(Line::from(""));
            out.push(para(t, "Nothing points at these, so gc would delete them and nothing in use would be lost. Usually leftovers: build-time dependencies, removed generations, things built with --no-link."));
            push_biggest(t, d, &mut out, &a.biggest_garbage, w);
        }
    }
    out
}

fn group_card<'a>(t: &Theme, d: &Loaded, sh: &Sharing, g: usize, w: usize) -> Vec<Line<'a>> {
    let gr = &sh.groups[g];
    let hs = sh.holders(g).to_vec();
    let run = sh.running(g).to_vec();
    let mut out = vec![
        Line::from(vec![
            Span::styled("■ ", t.shared()),
            Span::styled(report::group_name(d, gr), t.heading()),
        ]),
        Line::from(""),
        kv(t, "size", bytes(gr.bytes)),
        kv(t, "paths", count(gr.paths as u64)),
        kv(t, "kept by", plural(hs.len() as u64, "root", "roots")),
    ];
    if !run.is_empty() {
        out.push(kv(
            t,
            "in use by",
            plural(run.len() as u64, "running program", "running programs"),
        ));
    }
    out.push(Line::from(""));
    out.push(Line::from(if run.is_empty() {
        "Exactly these roots keep it. Removing all of them, and nothing else, frees it; removing only some frees none of it.".to_string()
    } else {
        "Exactly these roots keep it, and running programs use it. Removing all the roots frees it once those programs exit.".to_string()
    }));
    out.push(Line::from(""));
    out.push(Line::from(Span::styled("kept by", t.heading())));
    const SHOWN: usize = 8;
    for &h in hs.iter().take(SHOWN) {
        out.push(Line::from(vec![
            Span::styled("◆ ", holder_style(t, d, &d.analysis.holders[h])),
            Span::raw(ellipsize(
                &report::describe_holder(d, h),
                w.saturating_sub(2),
            )),
        ]));
    }
    if hs.len() > SHOWN {
        out.push(para(
            t,
            &format!("… and {} more (⏎ lists them)", hs.len() - SHOWN),
        ));
    }
    push_biggest(
        t,
        d,
        &mut out,
        &sh.paths(&d.snapshot, g)[..gr.paths.min(5) as usize],
        w,
    );
    out.push(Line::from(""));
    out.push(para(t, "⏎ its roots and paths"));
    out
}

fn push_biggest<'a>(t: &Theme, d: &Loaded, out: &mut Vec<Line<'a>>, paths: &[u32], w: usize) {
    if paths.is_empty() {
        return;
    }
    out.push(Line::from(""));
    out.push(Line::from(Span::styled("biggest", t.heading())));
    for &p in paths.iter().take(5) {
        out.push(Line::from(vec![
            Span::styled(
                format!("{:>9} ", bytes(d.snapshot.nar_size[p as usize])),
                t.muted(),
            ),
            Span::raw(ellipsize(d.snapshot.display_name(p), w.saturating_sub(11))),
        ]));
    }
}

/// What a holder is, and what you could do about it (said, never done).
fn verdict(d: &Loaded, i: usize) -> String {
    let h = &d.analysis.holders[i];
    let roots: Vec<_> = h.roots.iter().map(|&r| &d.roots[r]).collect();
    let current = roots.iter().any(|r| r.current);
    if h.held_elsewhere {
        return "Removing these links frees nothing: another root also keeps this path.".into();
    }
    let best = report::best_root(d, i);
    match &best.kind {
        RootKind::SystemGeneration { .. } | RootKind::CurrentSystem | RootKind::BootedSystem => {
            if current {
                "The running system. It can't go until you switch to another generation.".into()
            } else if roots.iter().any(|r| r.kind == RootKind::BootedSystem) {
                "The system this machine booted. It stays until you boot another.".into()
            } else {
                "An old system generation, kept so you can go back. x adds it to a cleanup.".into()
            }
        }
        RootKind::ProfileGeneration { profile, .. } => {
            if current {
                "This profile as it is now: what is installed.".into()
            } else {
                if profile.starts_with("your ") {
                    "An old generation, kept so you can go back. x adds it to a cleanup.".into()
                } else {
                    let dir = std::path::Path::new(&best.link)
                        .parent()
                        .map(|p| p.to_path_buf());
                    let name = std::path::Path::new(&best.link)
                        .file_name()
                        .and_then(|f| f.to_str())
                        .and_then(|f| f.strip_suffix("-link"))
                        .and_then(|f| f.rsplit_once('-').map(|(n, _)| n.to_string()));
                    let path = match (dir, name) {
                        (Some(dir), Some(n)) => tilde(&dir.join(n).to_string_lossy(), &d.ctx),
                        _ => tilde(&best.link, &d.ctx),
                    };
                    format!(
                        "An old generation of a profile you don't own. Its owner (or root) can remove old ones: `nix profile wipe-history --profile {path}`."
                    )
                }
            }
        }
        RootKind::HomeManagerGeneration { .. } => {
            if current {
                "Home Manager as it is now.".into()
            } else {
                "An old Home Manager generation, kept so you can go back. x adds it to a cleanup."
                    .into()
            }
        }
        RootKind::ChannelsGeneration { .. } => {
            "The nixpkgs sources a channel provides (`<nixpkgs>`).".into()
        }
        RootKind::BuildResult => {
            "A result link from a build. Delete the link and gc can free what it holds.".into()
        }
        RootKind::DevShell => {
            "A dev shell kept by direnv. Deleting the project's .direnv folder releases it.".into()
        }
        RootKind::RunningProgram => {
            if roots.iter().any(|r| r.hidden) {
                "In use by a running program; freed once it exits. Press s to see which (sudo)."
                    .into()
            } else {
                "In use by a running program; freed once it exits.".into()
            }
        }
        RootKind::NixCache => "Nix's own cache. Nix recreates it when needed.".into(),
        RootKind::Other => "nix-trek can't tell why this root exists.".into(),
    }
}

fn holder_card<'a>(t: &Theme, d: &Loaded, i: usize, w: usize) -> Vec<Line<'a>> {
    let h = &d.analysis.holders[i];
    let desc = report::describe_holder(d, i);
    let name = d.snapshot.display_name(h.target);
    let mut out = vec![Line::from(vec![
        Span::styled("◆ ", holder_style(t, d, h)),
        Span::styled(desc.clone(), t.heading()),
    ])];
    if !desc.contains(name) {
        out.push(Line::from(Span::styled(ellipsize(name, w), t.muted())));
    }
    out.extend([
        Line::from(""),
        kv(
            t,
            "frees alone",
            format!(
                "{} ({})",
                bytes(h.frees_alone_bytes),
                plural(h.frees_alone_paths as u64, "path", "paths")
            ),
        ),
        kv(
            t,
            "with deps",
            format!(
                "{} ({})",
                bytes(h.closure_bytes),
                plural(h.closure_paths as u64, "path", "paths")
            ),
        ),
        kv(
            t,
            "shares",
            bytes(h.closure_bytes.saturating_sub(h.frees_alone_bytes)),
        ),
        Line::from(""),
        Line::from(verdict(d, i)),
        Line::from(""),
        Line::from(Span::styled(
            if h.roots.len() == 1 {
                "link".to_string()
            } else {
                format!("{} links (all must go to free it)", h.roots.len())
            },
            t.heading(),
        )),
    ]);
    for &r in h.roots.iter().take(6) {
        let root = &d.roots[r];
        let mut spans = vec![Span::raw(ellipsize(
            &tilde(&root.link, &d.ctx),
            w.saturating_sub(2),
        ))];
        if root.attribution == trek_core::roots::Attribution::Inferred {
            spans.push(Span::styled(" (kind guessed from its name)", t.muted()));
        }
        out.push(Line::from(spans));
    }
    if h.roots.len() > 6 {
        out.push(para(t, &format!("… and {} more", h.roots.len() - 6)));
    }
    if h.frees_alone_paths > 0 {
        out.push(Line::from(""));
        out.push(para(
            t,
            "⏎ what it needs · f what removing it frees · w why",
        ));
    }
    out
}

fn path_card<'a>(t: &Theme, d: &Loaded, p: u32, imp: Option<&Impact>, w: usize) -> Vec<Line<'a>> {
    let s = &d.snapshot;
    let m = d.analysis.mask[p as usize];
    let (glyph, style) = ("●", state_style(t, m));
    let mut out = vec![
        Line::from(vec![
            Span::styled(format!("{glyph} "), style),
            Span::styled(s.display_name(p).to_string(), t.heading()),
        ]),
        Line::from(""),
        kv(t, "alone", bytes(s.nar_size[p as usize])),
    ];
    let real = s.base_name(p);
    let real = real.get(33..).unwrap_or(real);
    if real != s.display_name(p) {
        out.push(kv(t, "Nix calls it", real.to_string()));
        out.push(kv(t, "what it is", "the recipes for every package".into()));
    }
    let Some(i) = imp else { return out };
    out.push(kv(
        t,
        "with deps",
        format!(
            "{} ({})",
            bytes(i.closure_bytes),
            plural(i.closure_paths as u64, "path", "paths")
        ),
    ));
    let reg = s.registration_time[p as usize];
    if reg > 0 {
        out.push(kv(
            t,
            "added",
            format!("{} ago", age(now().saturating_sub(reg as u64))),
        ));
    }
    // Where it sits in the graph, each line with its direction: up to the
    // roots (any depth), up one step to its parents, down one step to its
    // children. These are three different counts; labelling the direction
    // keeps "used by 4" from being read against a list of 2 children.
    let parents = d
        .analysis
        .gc_preds
        .succ(p)
        .iter()
        .filter(|&&u| u != p && s.refs.succ(u).binary_search(&p).is_ok())
        .count();
    let children = s.refs.succ(p).iter().filter(|&&c| c != p).count();
    let rel = |arrow: &str, k: &str, v: String, hint: &str| {
        let v_w = v.width();
        Line::from(vec![
            Span::styled(format!("{arrow} "), t.accent()),
            Span::styled(format!("{k:<w$}", w = LABEL - 2), t.muted()),
            Span::raw(v),
            // Only beside its line, never wrapped under it.
            Span::styled(
                if LABEL + v_w + 2 + hint.width() <= w {
                    format!("  {hint}")
                } else {
                    String::new()
                },
                t.muted(),
            ),
        ])
    };
    out.push(Line::from(""));
    out.push(if i.garbage {
        Line::from(vec![
            Span::styled("↑ ", t.accent()),
            Span::styled(format!("{:<w$}", "kept alive by", w = LABEL - 2), t.muted()),
            Span::styled("nothing: garbage", t.garbage()),
        ])
    } else {
        rel(
            "↑",
            "kept alive by",
            format!(
                "{}, at any depth",
                plural(i.held_by.len() as u64, "root", "roots")
            ),
            "",
        )
    });
    out.push(rel(
        "↑",
        "used by",
        format!("{} directly", plural(parents as u64, "path", "paths")),
        "w why",
    ));
    out.push(rel(
        "↓",
        "needs",
        format!("{} directly", plural(children as u64, "path", "paths")),
        "⏎ open",
    ));
    out.push(Line::from(""));
    if i.garbage {
        out.push(para(t, "gc would delete it: nothing keeps it alive."));
        return out;
    }
    out.push(Line::from(Span::styled(
        "the roots that keep it",
        t.heading(),
    )));
    for &h in i.held_by.iter().take(5) {
        let hs = holder_style(t, d, &d.analysis.holders[h]);
        out.push(Line::from(vec![
            Span::styled("◆ ", hs),
            Span::raw(ellipsize(
                &report::describe_holder(d, h),
                w.saturating_sub(2),
            )),
        ]));
    }
    if i.held_by.len() > 5 {
        out.push(para(
            t,
            &format!("… and {} more · w lists them", i.held_by.len() - 5),
        ));
    }
    out.push(Line::from(""));
    out.push(Line::from(vec![
        Span::raw(if i.held_by.len() == 1 {
            "removing that root frees "
        } else {
            "removing all of those roots frees "
        }),
        Span::styled(bytes(i.frees_bytes), t.heading()),
    ]));
    out.push(para(
        t,
        "estimate: what gc could delete. A rebuild without it may keep some.",
    ));
    out
}

// --- command strip, keys, overlays ----------------------------------------------

/// The Nix command for what is selected, as the `c` dialog shows it.
pub fn shown_for(app: &App) -> Option<Shown> {
    let d = app.data.as_ref()?;
    Some(match app.selected_row() {
        Some(Row::Bucket(Bucket::Garbage)) => commands::garbage(),
        Some(Row::Bucket(Bucket::Shared)) => commands::shared(),
        Some(Row::Bucket(Bucket::Only(c))) => {
            commands::category(&d.system, *c, profile_of(d, *c).as_deref())
        }
        Some(Row::Holder(i) | Row::Gen(GenRow { holder: i, .. })) => commands::closure(
            &d.system,
            &d.snapshot.full_path(d.analysis.holders[*i].target),
        ),
        Some(Row::Dep(dep)) => commands::closure(&d.system, &d.snapshot.full_path(dep.path)),
        Some(Row::Step(p, from)) if p != from => commands::why_depends(
            &d.system,
            &d.snapshot.full_path(*from),
            &d.snapshot.full_path(*p),
        ),
        Some(Row::Recipe(p, _)) => commands::show_recipe(&d.system, &d.snapshot.full_path(*p)),
        Some(Row::Path(p) | Row::Step(p, _)) => commands::roots_of(&d.snapshot.full_path(*p)),
        Some(Row::Package(r)) if r.path.is_some() => {
            commands::roots_of(&d.snapshot.full_path(r.path?))
        }
        // Every path in a group has the same roots: its biggest path's.
        Some(Row::Group(g)) => match &app.sharing {
            Some(sh) => commands::roots_of(&d.snapshot.full_path(sh.groups[*g as usize].biggest)),
            None => commands::roots(),
        },
        _ => match app.level().view {
            View::Category(c) => commands::category(&d.system, c, profile_of(d, c).as_deref()),
            View::AllRoots => commands::roots(),
            View::Group(..) => commands::shared_groups(),
            View::Search(ref q) if !q.trim().is_empty() => commands::search(&d.system, q),
            View::Needs(ref b) if d.snapshot.lookup(b).is_some() => {
                commands::references(&d.snapshot.full_path(d.snapshot.lookup(b).unwrap()))
            }
            _ => commands::store_total(&d.system),
        },
    })
}

/// The profile behind a kind of root (`/nix/var/nix/profiles/system` for
/// `system-3-link`), preferring the current generation's.
fn profile_of(d: &Loaded, c: Category) -> Option<String> {
    let mut roots: Vec<&trek_core::roots::Root> =
        d.roots.iter().filter(|r| r.kind.category() == c).collect();
    roots.sort_by_key(|r| !r.current);
    roots.iter().find_map(|r| {
        let stem = r.link.strip_suffix("-link")?;
        let (profile, n) = stem.rsplit_once('-')?;
        n.parse::<u32>().ok()?;
        Some(profile.to_string())
    })
}

/// The path `y` copies, if any.
pub fn path_to_copy(app: &App) -> Option<String> {
    let d = app.data.as_ref()?;
    match app.selected_row()? {
        Row::Holder(i) | Row::Gen(GenRow { holder: i, .. }) => {
            Some(d.snapshot.full_path(d.analysis.holders[*i].target))
        }
        Row::Found(i, _) => Some(app.packages()?.get(*i).attr.to_string()),
        r => r.path().map(|p| d.snapshot.full_path(p)),
    }
}

fn draw_keys(f: &mut Frame, app: &App, area: Rect) {
    let t = &app.theme;
    if app.typing {
        let mut spans = vec![Span::styled(" type to search   ", t.muted())];
        for (k, v) in [("↑↓", "move"), ("⏎", "done"), ("esc", "cancel")] {
            spans.push(Span::styled(k, t.accent()));
            spans.push(Span::styled(format!(" {v}  "), t.muted()));
        }
        f.render_widget(Paragraph::new(Line::from(spans)), area);
        return;
    }
    // Only the keys that work on the selected row: a key that would just
    // say "select a root" is left out.
    let mut keys: Vec<(&str, &str)> = vec![("↑↓", "move")];
    let cleanup = app.level().view == View::Cleanup;
    let found = app.found().is_some();
    if app.can_open() {
        let does = match app.selected_row() {
            Some(Row::Gen(_)) if cleanup => "tick",
            Some(Row::Link(Link::CleanNow)) => "clean up",
            Some(Row::Found(..)) => "how to get it",
            Some(Row::Link(Link::GetList)) => "download",
            _ => "open",
        };
        keys.push(("⏎", does));
    }
    if app.stack.len() > 1 {
        keys.push(("esc", "back"));
    }
    if app.can_why() {
        keys.push(("w", "why"));
    }
    if app.can_free() {
        keys.push(("f", "frees"));
    }
    if app.can_build() && !cleanup {
        keys.push(("b", "build needs"));
    }
    match app.level().view {
        View::Cleanup => keys.extend([("a", "all older"), ("d", "by date"), ("x", "clean up")]),
        View::Home | View::Space | View::Garbage | View::Generations => {
            keys.push(("x", "clean up"));
        }
        View::Needs(_) => keys.push(("a", "show all")),
        View::Build(_, false) => keys.push(("a", "show all")),
        View::NeedsAll(_) | View::Build(_, true) => keys.push(("a", "direct only")),
        _ => {}
    }
    keys.extend([("/", "search"), ("1-4", "tabs"), ("c", "nix commands")]);
    if app.can_why() {
        keys.push(("y", "copy path"));
    }
    if found {
        keys.push(("y", "copy name"));
    }
    if super::find::can_update(app) {
        keys.push(("u", "update list"));
    }
    if app.data.as_ref().is_some_and(|d| d.hidden_roots() > 0) {
        keys.push(("s", "sudo roots"));
    }
    keys.extend([("r", "refresh"), ("?", "help"), ("q", "quit")]);
    // Shed the least important keys until the bar fits; help and quit stay.
    let width = |ks: &[(&str, &str)]| {
        ks.iter()
            .map(|(k, v)| k.width() + v.width() + 3)
            .sum::<usize>()
            + 1
    };
    for drop in ["u", "y", "r", "1-4", "s", "/", "b", "f", "c", "w", "a", "d"] {
        if width(&keys) <= area.width as usize {
            break;
        }
        keys.retain(|(k, _)| *k != drop);
    }
    let mut spans = vec![Span::raw(" ")];
    for (k, v) in keys {
        spans.push(Span::styled(k.to_string(), t.accent()));
        spans.push(Span::styled(format!(" {v}  "), t.muted()));
    }
    f.render_widget(Paragraph::new(Line::from(spans)), area);
}

fn draw_toast(f: &mut Frame, t: &Theme, msg: &str, body: Rect) {
    let w = (msg.width() as u16 + 4).min(body.width.saturating_sub(4));
    let area = Rect {
        x: body.x + body.width.saturating_sub(w + 2),
        y: body.y + body.height.saturating_sub(4),
        width: w,
        height: 3,
    };
    f.render_widget(Clear, area);
    f.render_widget(
        Paragraph::new(Line::from(Span::raw(msg.to_string()))).block(block(t, Line::from(""))),
        area,
    );
}

/// Rows `lines` take when wrapped to `w` columns (word wrapping can take a
/// little more; the caller leaves a spare row).
fn wrapped_rows(lines: &[Line], w: usize) -> usize {
    lines
        .iter()
        .map(|l| l.width().max(1).div_ceil(w.max(1)))
        .sum()
}

/// One `nix-trek …` command, as the menu shows it.
fn script(args: String, what: &str) -> Shown {
    Shown {
        command: Some(format!("nix-trek {args}")),
        note: None,
        what: what.to_string(),
        parts: vec![commands::Part {
            part: "--json".into(),
            meaning: "the same answer as JSON (schema 1), for scripts and widgets",
        }],
        differs: None,
        changes: None,
        needs_root: false,
    }
}

fn shared_script() -> Shown {
    script(
        "shared".into(),
        "The sharing map as text: shared space grouped by the exact roots that keep it.",
    )
}

/// The command behind the page itself, whatever is selected.
fn page_shown(d: &Loaded, view: &View, route: Option<u32>) -> Option<Shown> {
    let s = &d.snapshot;
    let path = |b: &str| s.lookup(b).map(|p| s.full_path(p));
    Some(match view {
        View::Home | View::Space => commands::store_total(&d.system),
        View::Installed if d.system.nixos => commands::system_packages(),
        View::Installed => commands::profile_packages(&d.system),
        View::Generations => {
            let c = if d.system.nixos {
                Category::SystemGenerations
            } else {
                Category::ProfileGenerations
            };
            commands::category(&d.system, c, profile_of(d, c).as_deref())
        }
        View::AllRoots => commands::roots(),
        View::Category(c) => commands::category(&d.system, *c, profile_of(d, *c).as_deref()),
        View::Shared => commands::shared(),
        View::Garbage => commands::garbage(),
        // Every step of it: `command_menu` lists them.
        View::Cleanup => return None,
        View::Frees(_) => return None,
        View::Why(b) => match route {
            Some(r) => commands::why_depends(&d.system, &s.full_path(r), &path(b)?),
            None => commands::roots_of(&path(b)?),
        },
        View::Needs(b) => commands::references(&path(b)?),
        View::NeedsAll(b) => commands::requisites(&path(b)?),
        View::Build(b, all) => {
            let drv = trek_core::build::recipe(s, s.lookup(b)?)?;
            commands::build_inputs(&s.full_path(drv), *all)
        }
        View::Search(q) if !q.trim().is_empty() => commands::search(&d.system, q),
        View::Search(_) => return None,
        View::Group(..) => commands::shared_groups(),
    })
}

/// The `c` menu: the selection's commands (why, needs, size, roots), the
/// page's command, and the same answers from nix-trek. The first is what
/// `c` copied before the menu existed, so `c c` still copies it.
pub fn command_menu(app: &mut App) -> Option<CommandMenu> {
    if app.found().is_some() {
        return app.ways_menu();
    }
    let sel = app.selection_path();
    let view = app.level().view.clone();
    if view == View::Cleanup {
        app.plan();
    }
    let page_path = match &view {
        View::Why(b) | View::Needs(b) | View::NeedsAll(b) | View::Build(b, _) | View::Frees(b) => {
            app.data.as_ref().and_then(|d| d.snapshot.lookup(b))
        }
        _ => None,
    };
    let sel_route = sel.and_then(|p| app.route_start(p));
    let page_route = match view {
        View::Why(_) => page_path.and_then(|p| app.route_start(p)),
        _ => None,
    };
    let d = app.data.as_ref()?;
    let (sys, s) = (&d.system, &d.snapshot);
    let row = app.selected_row().cloned();
    let mut items: Vec<MenuItem> = Vec::new();
    let mut add = |group: &str, label: &'static str, shown: Shown| {
        let dup = items
            .iter()
            .any(|i| i.shown.command.is_some() && i.shown.command == shown.command);
        if !dup {
            items.push(MenuItem {
                group: group.to_string(),
                label,
                shown,
            });
        }
    };

    // The selection.
    let sel_name = match &row {
        Some(Row::Bucket(Bucket::Only(c))) => Some(c.label().to_string()),
        Some(Row::Bucket(Bucket::Shared)) => Some("shared paths".into()),
        Some(Row::Bucket(Bucket::Garbage)) => Some("garbage".into()),
        Some(Row::Holder(h) | Row::Gen(GenRow { holder: h, .. })) => {
            Some(report::describe_holder(d, *h))
        }
        Some(Row::Group(g)) => app
            .sharing
            .as_ref()
            .map(|sh| report::group_name(d, &sh.groups[*g as usize])),
        Some(r) => r.path().map(|p| s.display_name(p).to_string()),
        None => None,
    };
    if let (Some(name), Some(first)) = (&sel_name, shown_for(app)) {
        let group = format!("for {} (selected)", ellipsize(name, 44));
        let label = match &row {
            Some(Row::Holder(_) | Row::Gen(_) | Row::Dep(_)) => "size",
            Some(Row::Step(p, from)) if p != from => "why",
            Some(Row::Recipe(..)) => "recipe",
            Some(Row::Path(_) | Row::Package(_) | Row::Step(..) | Row::Group(_)) => "roots",
            _ => "list",
        };
        add(&group, label, first);
        if let Some(p) = sel {
            let full = s.full_path(p);
            if let Some(r) = sel_route {
                add(
                    &group,
                    "why",
                    commands::why_depends(sys, &s.full_path(r), &full),
                );
            }
            add(&group, "needs", commands::references(&full));
            add(&group, "all", commands::requisites(&full));
            add(&group, "size", commands::closure(sys, &full));
            add(&group, "roots", commands::roots_of(&full));
            if let Some(drv) = trek_core::build::recipe(s, p) {
                add(
                    &group,
                    "build",
                    commands::build_inputs(&s.full_path(drv), true),
                );
            }
        }
    }

    // The page.
    if let Some(page) = page_shown(d, &view, page_route) {
        add("for this page", "page", page);
    }
    if let (View::Build(..), Some(p)) = (&view, page_path)
        && let Some(drv) = trek_core::build::recipe(s, p)
    {
        let shown = commands::show_recipe(sys, &s.full_path(drv));
        add("for this page", "recipe", shown);
        if drv != p {
            add(
                "for this page",
                "find",
                commands::find_recipe(&s.full_path(p)),
            );
        }
    }
    if view == View::Cleanup
        && let Some(p) = app.planned()
    {
        for (label, shown) in super::cleanup::shown(p) {
            add("for this page: what a cleanup runs", label, shown);
        }
    }
    if view == View::Installed {
        let yours = commands::profile_packages(sys);
        add("for this page", "yours", yours);
    }
    if matches!(view, View::AllRoots) {
        add("for this page", "shared", commands::shared_groups());
    }

    // The same answers from nix-trek.
    let group = "the same answer from nix-trek";
    let page_script = match &view {
        View::Home | View::Space | View::Shared | View::Garbage => Some(script(
            "status".into(),
            "The overview as text: store size, what is kept, shared and garbage.",
        )),
        View::Installed => Some(script(
            "installed".into(),
            "Everything installed, and who asked for it.",
        )),
        View::Cleanup => Some(Shown {
            changes: Some("deletes all that, once you say yes"),
            ..script(
                "cleanup".into(),
                "Shows what a cleanup would delete, then asks. --older-than 30d: old generations too.",
            )
        }),
        View::AllRoots | View::Category(_) | View::Generations => Some(script(
            "roots".into(),
            "Every GC root with what it frees alone.",
        )),
        View::Build(_, all) => page_path.map(|p| {
            let cmd = if *all { "closure" } else { "needs" };
            script(
                format!("{cmd} --build {}", s.full_path(p)),
                "What building it takes, and which parts are already here.",
            )
        }),
        View::NeedsAll(_) => page_path.map(|p| {
            script(
                format!("closure {}", s.full_path(p)),
                "Everything it needs, at every level down, biggest first.",
            )
        }),
        View::Needs(_) => page_path.map(|p| {
            script(
                format!("needs {}", s.full_path(p)),
                "What it needs: each direct dependency with \"only via\" and \"with deps\".",
            )
        }),
        View::Why(_) => page_path.map(|p| {
            script(
                format!("why {}", s.full_path(p)),
                "Why it's here: every root that keeps it, the shortest route, its users.",
            )
        }),
        View::Frees(_) => page_path.map(|p| {
            script(
                format!("impact {}", s.full_path(p)),
                "What keeps it alive, and what removing those roots frees.",
            )
        }),
        View::Search(q) if !q.trim().is_empty() => Some(script(
            format!("find {}", commands::quote(q.trim())),
            "The same search: your store, then all of nixpkgs.",
        )),
        View::Search(_) => None,
        View::Group(..) => Some(shared_script()),
    };
    if let Some(p) = sel {
        add(
            group,
            "script",
            script(
                format!("why {}", s.full_path(p)),
                "Why the selection is here: every root that keeps it, the shortest route, its users.",
            ),
        );
    }
    if let Some(ps) = page_script {
        add(group, "script", ps);
    }
    if matches!(view, View::AllRoots) {
        add(group, "script", shared_script());
    }
    (!items.is_empty()).then_some(CommandMenu { items, selected: 0 })
}

/// `/nix/store/sfg6xslixkmn30vw4208diw39jm1h6si-lolcat` → `/nix/store/sfg6…-lolcat`:
/// in a list the name tells paths apart, not the hash. The details below
/// the list show the command in full.
pub fn short_hashes(cmd: &str) -> String {
    let mut out = String::with_capacity(cmd.len());
    let mut rest = cmd;
    while let Some(i) = rest.find("/nix/store/") {
        let (head, tail) = rest.split_at(i + "/nix/store/".len());
        out.push_str(head);
        let hash_len = tail
            .bytes()
            .take_while(|b| b.is_ascii_alphanumeric())
            .count();
        if hash_len == 32 && tail.as_bytes().get(32) == Some(&b'-') {
            out.push_str(&tail[..4]);
            out.push('…');
            rest = &tail[32..];
        } else {
            rest = tail;
        }
    }
    out.push_str(rest);
    out
}

/// The details of one command: what it does, its parts, what it changes,
/// and how its answer differs from nix-trek's.
fn command_details<'a>(t: &Theme, s: &'a Shown, inner: usize) -> Vec<Line<'a>> {
    let mut lines: Vec<Line> = Vec::new();
    match &s.command {
        Some(c) => lines.push(Line::from(vec![
            Span::styled(if commands::is_config(s) { "" } else { "$ " }, t.accent()),
            Span::styled(c.clone(), t.heading()),
        ])),
        None => lines.push(Line::from(Span::styled(
            "no Nix command gives this",
            t.heading(),
        ))),
    }
    if let Some(n) = s.note {
        lines.push(Line::from(Span::styled(n, t.muted())));
    }
    lines.push(Line::from(""));
    lines.push(Line::from(s.what.clone()));
    if !s.parts.is_empty() {
        lines.push(Line::from(""));
        let pw = s.parts.iter().map(|p| p.part.width()).max().unwrap_or(0);
        let pw = pw.min(inner / 2);
        for p in &s.parts {
            lines.push(Line::from(vec![
                Span::styled(format!("  {:<pw$}  ", ellipsize(&p.part, pw)), t.accent()),
                Span::styled(p.meaning, t.muted()),
            ]));
        }
    }
    if s.command.is_some() {
        lines.push(Line::from(""));
        lines.push(match s.changes {
            None => Line::from(vec![
                Span::styled("✓ ", t.live()),
                Span::raw("only reads; changes nothing"),
            ]),
            Some(c) => Line::from(vec![
                Span::styled("! ", t.warn()),
                Span::raw(if c.starts_with(commands::STALE_LINKS) {
                    format!("reads, and also {c}")
                } else {
                    c.to_string()
                }),
            ]),
        });
        if s.needs_root {
            lines.push(Line::from(vec![
                Span::styled("! ", t.warn()),
                Span::raw(if s.changes.is_some_and(|c| c != commands::STALE_LINKS) {
                    "needs sudo"
                } else {
                    "needs sudo for the full answer"
                }),
            ]));
        }
    }
    if let Some(d) = &s.differs {
        lines.push(Line::from(""));
        lines.push(Line::from(Span::styled(
            "compared with nix-trek",
            t.heading(),
        )));
        lines.push(Line::from(Span::styled(d.clone(), t.muted())));
    }
    lines
}

/// The `c` menu: the commands, grouped, then the highlighted one explained.
fn draw_command(f: &mut Frame, t: &Theme, m: &CommandMenu, area: Rect) {
    let w = 84.min(area.width.saturating_sub(4));
    let inner = w.saturating_sub(4) as usize;
    let mut lines: Vec<Line> = Vec::new();
    let mut group = "";
    for (i, it) in m.items.iter().enumerate() {
        if it.group != group {
            if !group.is_empty() {
                lines.push(Line::from(""));
            }
            group = &it.group;
            lines.push(Line::from(Span::styled(group.to_string(), t.heading())));
        }
        let cmd = it
            .shown
            .command
            .clone()
            .unwrap_or_else(|| "no Nix command".into());
        let text = format!(
            "{} {:<7} {}",
            if i == m.selected { "▸" } else { " " },
            it.label,
            ellipsize(&short_hashes(&cmd), inner.saturating_sub(10))
        );
        lines.push(if i == m.selected {
            Line::from(Span::styled(
                format!("{text:<inner$}"),
                t.selected().add_modifier(Modifier::BOLD),
            ))
        } else {
            Line::from(Span::raw(text))
        });
    }
    lines.push(Line::from(Span::styled("─".repeat(inner), t.border())));
    if let Some(cur) = m.current() {
        lines.extend(command_details(t, &cur.shown, inner));
    }
    lines.push(Line::from(""));
    let can_copy = m.current().is_some_and(|c| c.shown.command.is_some());
    let mut foot = vec![
        Span::styled("↑↓", t.accent()),
        Span::styled(" choose   ", t.muted()),
    ];
    if can_copy {
        foot.push(Span::styled("c", t.accent()));
        foot.push(Span::styled(" copy and close   ", t.muted()));
    }
    foot.push(Span::styled("esc", t.accent()));
    foot.push(Span::styled(" close", t.muted()));
    lines.push(Line::from(foot));
    let h = (wrapped_rows(&lines, inner) as u16 + 3).min(area.height.saturating_sub(2));
    let popup = Rect {
        x: area.x + (area.width - w) / 2,
        y: area.y + (area.height - h) / 2,
        width: w,
        height: h,
    };
    f.render_widget(Clear, popup);
    f.render_widget(
        Paragraph::new(lines)
            .wrap(Wrap { trim: false })
            .block(block(
                t,
                Line::from(Span::styled(" the Nix commands ", t.accent())),
            )),
        popup,
    );
}

/// The colour for a path's state: garbage, shared between kinds, or kept by one.
pub fn state_style(t: &Theme, mask: u8) -> Style {
    if mask == 0 {
        t.garbage()
    } else if mask.count_ones() > 1 {
        t.shared()
    } else {
        t.live()
    }
}
