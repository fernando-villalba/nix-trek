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

use super::app::{App, Bucket, CommandMenu, Link, MenuItem, Row, SHARED_SECTION, Tab, View};
use super::theme::Theme;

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

    let home = app.level().view == View::Home && app.data.is_some();
    let show_inspector = !home && app.inspector.unwrap_or(area.width >= INSPECTOR_MIN_WIDTH);
    let (main, side) = if show_inspector {
        let side_w = (area.width * 9 / 25).clamp(34, 60);
        let [m, s] =
            Layout::horizontal([Constraint::Min(40), Constraint::Length(side_w)]).areas(body);
        (m, Some(s))
    } else {
        (body, None)
    };
    if home {
        draw_home(f, app, main);
    } else {
        draw_main(f, app, main);
    }
    if let Some(s) = side {
        draw_inspector(f, app, s);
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
    if let Some(m) = &app.command {
        draw_command(f, &app.theme, m, area);
    }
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

/// One line: the name, the headline (except on home, whose cards have it),
/// and the platform.
fn draw_header(f: &mut Frame, app: &App, area: Rect) {
    let t = &app.theme;
    let home = app.level().view == View::Home;
    let right = app.data.as_deref().map(platform).unwrap_or_default();
    let mut parts: Vec<Vec<Span>> = vec![vec![Span::styled(" nix-trek", t.accent())]];
    let spinner = SPINNER[app.spinner % SPINNER.len()];
    match (&app.data, &app.error) {
        (None, Some(e)) => parts.push(vec![
            Span::styled("could not read the store: ", t.warn()),
            Span::raw(e.clone()),
        ]),
        (None, None) => parts.push(vec![
            Span::styled(spinner, t.accent()),
            Span::raw(" reading the store and its roots…"),
        ]),
        (Some(d), _) => {
            let a = &d.analysis;
            if let Some(e) = &d.roots_error {
                parts.push(vec![Span::styled(
                    "⚠ GC roots unreadable, so every number is wrong: ",
                    t.warn(),
                )]);
                parts.push(vec![Span::raw(e.clone())]);
            } else if !home {
                let only: u64 = a.categories.iter().map(|c| c.only_bytes).sum();
                let mut store = vec![Span::styled(
                    format!("{}  ", bytes(a.total_bytes)),
                    t.heading(),
                )];
                store.extend(meter(t, only, a.shared_bytes, a.dead_bytes, 16));
                parts.push(store);
                parts.push(vec![
                    Span::styled(format!("kept {}", bytes(a.live_bytes)), t.live()),
                    Span::raw(" · "),
                    Span::styled(format!("dead {}", bytes(a.dead_bytes)), t.dead()),
                ]);
                if d.system.reboot_pending() {
                    parts.push(vec![Span::styled("⚠ reboot pending", t.warn())]);
                }
            }
            if d.system.is_root {
                parts.push(vec![Span::styled("running as root", t.warn())]);
            }
            let read = age(now().saturating_sub(d.roots_read_at));
            let fresh = if app.loading {
                format!("{spinner} refreshing")
            } else if read == "just now" {
                "just read".to_string()
            } else {
                format!("read {read} ago")
            };
            parts.push(vec![Span::styled(fresh, t.muted())]);
        }
    }
    // Whatever doesn't fit goes, the least important (last) first; then
    // the platform on the right, if there's still room.
    let width = area.width as usize;
    let mut spans: Vec<Span> = Vec::new();
    let mut used = 0;
    for (i, part) in parts.into_iter().enumerate() {
        let pw: usize = part.iter().map(|s| s.content.width()).sum::<usize>() + 3;
        if i > 0 && used + pw > width {
            break;
        }
        if i > 0 {
            spans.push(Span::raw("   "));
        }
        used += pw;
        spans.extend(part);
    }
    f.render_widget(Paragraph::new(Line::from(spans)), area);
    if used + right.width() <= width {
        f.render_widget(
            Paragraph::new(Line::from(Span::styled(right, t.muted())).right_aligned()),
            area,
        );
    }
}

// --- home ----------------------------------------------------------------------

/// One card per tab, side by side when there's room.
fn draw_home(f: &mut Frame, app: &mut App, area: Rect) {
    let t = app.theme;
    let b = block(&t, tabs(app));
    let inner = b.inner(area);
    f.render_widget(b, area);
    let Some(d) = &app.data else { return };
    let selected = app.selected_row().cloned();
    let wide = inner.width >= 120;
    let card_w = if wide { inner.width / 2 } else { inner.width } as usize;
    let text_w = card_w.saturating_sub(4);
    let generations = generations_card(&t, d, text_w);
    let space = space_card(&t, d, text_w);
    let (gh, sh) = (generations.len() as u16 + 2, space.len() as u16 + 2);
    let (g_area, s_area, hint) = if wide {
        let [top, hint, _] = Layout::vertical([
            Constraint::Length(gh.max(sh)),
            Constraint::Length(2),
            Constraint::Min(0),
        ])
        .areas(inner);
        let [l, r] = Layout::horizontal([Constraint::Fill(1), Constraint::Fill(1)]).areas(top);
        (l, r, hint)
    } else {
        let [g, s, hint, _] = Layout::vertical([
            Constraint::Max(gh),
            Constraint::Length(sh),
            Constraint::Length(2),
            Constraint::Min(0),
        ])
        .areas(inner);
        (g, s, hint)
    };
    for (n, tab, question, lines, at) in [
        (
            "²",
            Tab::Generations,
            "what can I go back to?",
            generations,
            g_area,
        ),
        ("³", Tab::Space, "what's taking up room?", space, s_area),
    ] {
        let on = selected == Some(Row::Card(tab));
        let title = Line::from(vec![
            Span::styled(format!(" {n}"), t.accent()),
            Span::styled(
                tab.name(),
                if on {
                    t.heading().add_modifier(Modifier::UNDERLINED)
                } else {
                    t.heading()
                },
            ),
            Span::styled(format!("  {question} "), t.muted()),
        ]);
        let mut card = block(&t, title);
        if on {
            card = card.border_style(t.accent());
        }
        f.render_widget(Paragraph::new(lines).block(card), at);
    }
    f.render_widget(
        Paragraph::new(vec![
            Line::from(""),
            Line::from(vec![
                Span::styled("  New to Nix? ", t.muted()),
                Span::styled("?", t.accent()),
                Span::styled(" explains any page, using your own system.", t.muted()),
            ]),
        ]),
        hint,
    );
}

fn generations_card<'a>(t: &Theme, d: &Loaded, w: usize) -> Vec<Line<'a>> {
    const SHOWN: usize = 3;
    let sets = super::app::generations(d);
    let mut out = Vec::new();
    let name_w = sets
        .iter()
        .take(SHOWN)
        .map(|g| g.name.width())
        .max()
        .unwrap_or(0)
        .min(w / 3);
    for g in sets.iter().take(SHOWN) {
        let now = match g.current {
            Some(n) => Span::styled(format!("generation {n} is current"), t.current()),
            None => Span::raw(plural(g.numbers.len() as u64, "generation", "generations")),
        };
        let mut line = vec![
            Span::styled(
                format!("{:<name_w$}  ", ellipsize(&g.name, name_w)),
                t.muted(),
            ),
            now,
        ];
        if g.current.is_some() && g.older() > 0 {
            line.push(Span::raw(format!(" · {} older", count(g.older() as u64))));
        }
        out.push(Line::from(line));
    }
    if sets.is_empty() {
        out.push(Line::from(Span::styled("no generations found", t.muted())));
    } else if sets.len() > SHOWN {
        out.push(Line::from(Span::styled(
            format!("… and {} more", sets.len() - SHOWN),
            t.muted(),
        )));
    }
    if d.system.reboot_pending() {
        out.push(Line::from(Span::styled(
            "⚠ reboot pending: the kernel or boot files changed",
            t.warn(),
        )));
    } else if let Some(g) = report::status(d).system_generation
        && g.switched_since_boot
        && let Some(booted) = g.booted
    {
        out.push(Line::from(Span::styled(
            format!("the machine started in generation {booted}"),
            t.muted(),
        )));
    }
    out
}

fn space_card<'a>(t: &Theme, d: &Loaded, w: usize) -> Vec<Line<'a>> {
    let a = &d.analysis;
    let only: u64 = a.categories.iter().map(|c| c.only_bytes).sum();
    let size = format!("{}  ", bytes(a.total_bytes));
    let meter_w = w.saturating_sub(size.width()).clamp(10, 48);
    let mut l1 = vec![Span::styled(size, t.heading())];
    l1.extend(meter(t, only, a.shared_bytes, a.dead_bytes, meter_w));
    let l2 = vec![
        Span::styled(format!("kept {}", bytes(a.live_bytes)), t.live()),
        Span::styled(format!(" ({} shared)", bytes(a.shared_bytes)), t.shared()),
        Span::raw(" · "),
        Span::styled(format!("dead {}", bytes(a.dead_bytes)), t.dead()),
    ];
    let l3 = if d.roots_error.is_some() {
        Line::from(Span::styled(
            "⚠ these numbers are wrong: no roots read",
            t.warn(),
        ))
    } else if a.dead_bytes > 0 {
        Line::from(vec![
            Span::styled("⚠ ", t.warn()),
            Span::styled(bytes(a.dead_bytes), t.heading()),
            Span::raw(" can be cleaned up: nothing needs it"),
        ])
    } else {
        Line::from(Span::styled("✓ nothing to clean up", t.live()))
    };
    let mut counts = format!(
        "{} · {}",
        plural(a.total_paths as u64, "path", "paths"),
        plural(d.roots.len() as u64, "root", "roots")
    );
    if d.hidden_roots() > 0 {
        counts.push_str(&format!(" ({} hidden)", d.hidden_roots()));
    }
    vec![
        Line::from(l1),
        Line::from(l2),
        l3,
        Line::from(Span::styled(counts, t.muted())),
    ]
}

/// The store meter with eighth-block edges: kept by one kind, shared, dead.
pub fn meter<'a>(t: &Theme, only: u64, shared: u64, dead: u64, width: usize) -> Vec<Span<'a>> {
    let total = (only + shared + dead).max(1) as f64;
    let w = width as f64;
    // Cumulative boundaries in eighths of a cell.
    let b1 = (only as f64 / total * w * 8.0).round() as usize;
    let b2 = ((only + shared) as f64 / total * w * 8.0).round() as usize;
    let mut spans = Vec::new();
    const PART: [&str; 9] = [" ", "▏", "▎", "▍", "▌", "▋", "▊", "▉", "█"];
    for cell in 0..width {
        let start = cell * 8;
        let end = start + 8;
        let in_seg = |a: usize, b: usize| b.min(end).saturating_sub(a.max(start));
        let live = in_seg(0, b1);
        let sh = in_seg(b1, b2);
        let de = in_seg(b2, width * 8);
        // Mostly one segment per cell: draw the dominant one; at a boundary
        // use a partial block in the left colour on the right's background.
        let (ch, style) = if live == 8 {
            ("█", t.live())
        } else if sh == 8 {
            (if t.color { "█" } else { "▓" }, t.shared())
        } else if de == 8 {
            ("░", t.dead())
        } else if live > 0 && t.color {
            let right = if sh > 0 { t.shared } else { t.dead };
            (PART[live], Style::new().fg(t.live).bg(right))
        } else if sh > 0 && t.color {
            (PART[sh], Style::new().fg(t.shared).bg(t.dead))
        } else if live >= sh && live >= de {
            ("█", t.live())
        } else if sh >= de {
            ("▓", t.shared())
        } else {
            ("░", t.dead())
        };
        // Dead space reads as an empty track, not a solid block.
        let ch = if de == 8 && t.color { "▁" } else { ch };
        spans.push(Span::styled(ch, style));
    }
    spans
}

// --- main list -----------------------------------------------------------------

fn tabs<'a>(app: &App) -> Line<'a> {
    let t = &app.theme;
    let tab = |n: &str, name: &str, on: bool| {
        if on {
            vec![
                Span::styled(format!(" {n}"), t.accent()),
                Span::styled(
                    format!("{name} "),
                    t.heading().add_modifier(Modifier::UNDERLINED),
                ),
            ]
        } else {
            vec![
                Span::styled(format!(" {n}"), t.muted()),
                Span::styled(format!("{name} "), t.muted()),
            ]
        }
    };
    let spans = Tab::ALL
        .iter()
        .zip(["¹", "²", "³"])
        .flat_map(|(&x, n)| tab(n, x.name(), app.tab == x));
    Line::from(spans.collect::<Vec<_>>())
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
    let b = block(&t, tabs(app));
    let inner = b.inner(area);
    f.render_widget(b, area);
    let Some(d) = &app.data else {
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

    // Trail.
    let mut trail = app.trail();
    let total = trail.len();
    let mut dropped = 0;
    while trail.len() > 1
        && trail.iter().map(|c| c.width() + 3).sum::<usize>() > inner.width as usize
    {
        trail.remove(0);
        dropped += 1;
    }
    let mut crumbs = Vec::new();
    if dropped > 0 {
        crumbs.push(Span::styled("… › ", t.muted()));
    }
    let _ = total;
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
    let [trail_area, head_area, list_area, foot_area] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(2),
        Constraint::Min(1),
        Constraint::Length(1),
    ])
    .areas(inner);
    f.render_widget(Paragraph::new(Line::from(crumbs)), trail_area);

    let w = inner.width as usize;
    let level = app.level();
    f.render_widget(
        Paragraph::new(vec![
            view_heading(&t, d, &level.view, app.typing, all, w),
            Line::from(""),
        ]),
        head_area,
    );

    // Scroll so the selection stays visible.
    let height = list_area.height as usize;
    app.page = height.max(1);
    let level = app.stack.last_mut().unwrap();
    if level.selected < level.offset {
        level.offset = level.selected;
    } else if level.selected >= level.offset + height {
        level.offset = level.selected + 1 - height;
    }
    let level = app.level();
    let ctx = RowCtx {
        sharing: app.sharing.as_ref(),
        focus: match app.selected_row() {
            Some(Row::Holder(h)) => Some(*h),
            _ => None,
        },
    };
    let lines: Vec<Line> = level
        .rows
        .iter()
        .enumerate()
        .skip(level.offset)
        .take(height)
        .map(|(i, r)| {
            let line = row_line(&t, d, &level.view, r, &ctx, w);
            if i == level.selected {
                line.patch_style(t.selected())
            } else {
                line
            }
        })
        .collect();
    f.render_widget(Paragraph::new(lines), list_area);

    // Footer: position, and whether the list was cut.
    let mut foot = vec![Span::styled(
        format!(
            "{}/{}",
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
            + d.analysis.dead_bytes;
        if sum == d.analysis.total_bytes {
            foot.push(Span::styled(
                format!(" · rows add up to {} ✓", bytes(sum)),
                t.muted(),
            ));
        }
    }
    f.render_widget(Paragraph::new(Line::from(foot)).right_aligned(), foot_area);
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

/// Which optional overview columns fit: the share bar, the path count.
/// The label ("channels (nixpkgs sources)") always gets its room first.
fn overview_columns(w: usize) -> (bool, bool) {
    const LABEL: usize = 34;
    let base = LABEL + 7 + 11; // label, share %, size
    (w >= base + 14 + 12, w >= base + 14)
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
            let (bar, paths) = overview_columns(w);
            let mut cols: Vec<(&str, usize)> = Vec::new();
            if bar {
                cols.push(("", 10));
            }
            cols.push(("share", 5));
            cols.push(("size", 9));
            if paths {
                cols.push(("paths", 12));
            }
            heading_cols(t, "WHERE THE SPACE IS", &cols, w)
        }
        View::Home => Line::default(),
        View::AllRoots | View::Category(_) | View::Generations => {
            let mut cols = vec![("frees alone", 11), ("with deps", 9)];
            if w >= BAR_MIN_WIDTH {
                cols.insert(0, ("▓ alone ░ shared", BAR));
            }
            let what = match view {
                View::Generations => "GENERATION",
                _ => "ROOT",
            };
            heading_cols(t, what, &cols, w)
        }
        View::Group(names, running) => {
            let who = super::app::find_group_label(d, names, *running);
            heading_cols(
                t,
                &format!("SHARED BY {}", ellipsize(&who, 56)),
                &[("size", 9)],
                w,
            )
        }
        View::Shared => heading_cols(t, "SHARED PATH", &[("size", 9), ("kept by", 22)], w),
        View::Dead => heading_cols(t, "DEAD PATH", &[("size", 9)], w),
        View::Frees(b) => {
            let name = super::app::subject(d, b);
            heading_cols(
                t,
                &format!("REMOVING {} WOULD FREE", ellipsize(&name, 48)),
                &[("size", 9)],
                w,
            )
        }
        View::Why(b) => {
            let name = super::app::subject(d, b);
            heading_cols(t, &format!("WHY IS {} HERE", ellipsize(&name, 40)), &[], w)
        }
        View::Needs(b) | View::NeedsAll(b) | View::Build(b, _) => {
            needs_heading(t, d, view, b, all, w)
        }
        View::Search(q) => {
            let cursor = if typing { "█" } else { "" };
            heading_cols(
                t,
                &format!("SEARCH  {}{cursor}", ellipsize(q, 40)),
                &[("size", 9), ("kept by", 22)],
                w,
            )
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
    let mut spans = vec![
        Span::styled(format!("  {verb} {name} NEEDS   "), t.muted()),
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

/// What a row needs beyond the store: the sharing map, and the root the
/// cursor is on (its groups are marked).
struct RowCtx<'s> {
    sharing: Option<&'s Sharing>,
    focus: Option<usize>,
}

/// The alone/shared bar on root rows, when the list is wide enough.
const BAR: usize = 16;
const BAR_MIN_WIDTH: usize = 96;

/// The width of the "kept by" column of sharing groups.
fn kept_width(w: usize) -> usize {
    (w / 2).clamp(16, 52)
}

fn row_line<'a>(t: &Theme, d: &Loaded, view: &View, row: &Row, cx: &RowCtx, w: usize) -> Line<'a> {
    let a = &d.analysis;
    let s = &d.snapshot;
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
            spans.push(Span::raw(" ".repeat(w.saturating_sub(used + cols.width()))));
            spans.push(Span::styled(cols, t.muted()));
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
            columns(
                vec![
                    Span::styled(mark.to_string(), t.accent()),
                    Span::styled("■ ", t.shared()),
                    Span::raw(report::group_name(d, gr)),
                ],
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
        Row::Card(_) => Line::default(),
        Row::Link(link) => {
            let (name, n) = match link {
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
                vec![(Span::styled(n, t.muted()), 12)],
                w,
            )
        }
        Row::Note(n) => Line::from(Span::styled(format!("  {n}"), t.muted())),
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
                Bucket::Dead => (
                    "■",
                    t.dead(),
                    "dead (gc would free)".into(),
                    a.dead_bytes,
                    a.dead_paths,
                ),
            };
            let share = size as f64 / a.total_bytes.max(1) as f64;
            let cells = (share * 10.0).round() as usize;
            let bar = format!(
                "{}{}",
                "■".repeat(cells.min(10)),
                "·".repeat(10 - cells.min(10))
            );
            let pct = if size > 0 && share < 0.005 {
                "<1%".to_string()
            } else {
                format!("{:>3.0}%", share * 100.0)
            };
            let (show_bar, show_paths) = overview_columns(w);
            let mut right = Vec::new();
            if show_bar {
                right.push((Span::styled(bar, style), 10));
            }
            right.push((Span::styled(pct, t.muted()), 5));
            right.push((Span::raw(bytes(size)), 9));
            if show_paths {
                right.push((
                    Span::styled(plural(paths as u64, "path", "paths"), t.muted()),
                    12,
                ));
            }
            columns(
                vec![
                    Span::styled(format!("{indent}{glyph} "), style),
                    Span::raw(label),
                ],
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
                let mut right = vec![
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
                if w >= BAR_MIN_WIDTH
                    && matches!(view, View::AllRoots | View::Category(_) | View::Generations)
                {
                    right.insert(0, (alone_bar(t, d, h), BAR));
                }
                right
            };
            columns(vec![Span::styled("  ◆ ", style), Span::raw(desc)], right, w)
        }
        Row::Path(p) => {
            let m = a.mask[*p as usize];
            let (glyph, style) = ("●", state_style(t, m));
            let mut right = vec![(Span::raw(bytes(s.nar_size[*p as usize])), 9)];
            match view {
                View::Shared => right.push((Span::styled(kept_by(d, m), t.shared()), 22)),
                View::Why(_) | View::Search(_) => {
                    let status = if m == 0 {
                        "dead".to_string()
                    } else {
                        kept_by(d, m)
                    };
                    right.push((Span::styled(status, style), 22));
                }
                _ => {}
            }
            let mut left = vec![Span::styled(format!("  {glyph} "), style)];
            left.extend(path_name(t, d, *p));
            columns(left, right, w)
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
            columns(
                vec![
                    Span::styled("  ● ", state_style(t, a.mask[*p as usize])),
                    Span::raw(name.trim_end_matches(".drv").to_string()),
                    Span::styled(".drv", t.muted()),
                ],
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
            columns(
                [Span::styled("  ● ", style)]
                    .into_iter()
                    .chain(path_name(t, d, dep.path))
                    .collect(),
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

/// A root's closure as a bar, to scale with the biggest root: ▓ what it
/// frees alone, ░ what it shares.
fn alone_bar<'a>(t: &Theme, d: &Loaded, h: &Holder) -> Span<'a> {
    let max = d
        .analysis
        .holders
        .iter()
        .map(|h| h.closure_bytes.max(h.frees_alone_bytes))
        .max()
        .unwrap_or(1)
        .max(1);
    let cells = |b: u64| ((b as f64 / max as f64) * BAR as f64).ceil() as usize;
    let total = cells(h.closure_bytes.max(h.frees_alone_bytes)).min(BAR);
    let alone = cells(h.frees_alone_bytes).min(total);
    let shared = total - alone;
    // One span, so `columns` keeps it whole; the shared part is drawn with
    // a lighter glyph, not another colour.
    let _ = t;
    Span::raw(format!(
        "{}{}{}",
        "▓".repeat(alone),
        "░".repeat(shared),
        " ".repeat(BAR - total)
    ))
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

fn draw_inspector(f: &mut Frame, app: &mut App, area: Rect) {
    let t = app.theme;
    let b = block(&t, Line::from(Span::styled(" inspector ", t.muted())));
    let inner = b.inner(area);
    f.render_widget(b, area);
    let row = app.selected_row().cloned();
    let impact = match row {
        Some(ref r) if r.path().is_some() => app.impact_of(r.path().unwrap()).cloned(),
        _ => None,
    };
    let Some(d) = &app.data else { return };
    let w = inner.width as usize;
    let lines = match &row {
        None => vec![Line::from(Span::styled("nothing selected", t.muted()))],
        Some(Row::Note(_) | Row::Section(_)) => vec![],
        Some(Row::Link(Link::Roots)) => vec![para(
            &t,
            "A root tells Nix to keep something. This lists them all, with what you would get back by removing each.",
        )],
        Some(Row::Link(Link::Sharing)) => vec![para(
            &t,
            "Much of the store is needed by several roots at once. This shows which roots share what: none of it can go until all of them do.",
        )],
        Some(Row::Bucket(b)) => bucket_card(&t, d, *b, w),
        Some(Row::Holder(i)) => {
            let mut card = holder_card(&t, d, *i, w);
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
                            format!("{} (marked ▸ below)", plural(n as u64, "group", "groups")),
                        ),
                    );
                }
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
        Bucket::Dead => {
            out.push(Line::from(vec![
                Span::styled("■ ", t.dead()),
                Span::styled("dead", t.heading()),
            ]));
            out.push(Line::from(""));
            out.push(kv(t, "size", bytes(a.dead_bytes)));
            out.push(kv(t, "paths", count(a.dead_paths as u64)));
            out.push(Line::from(""));
            out.push(para(t, "Nothing points at these, so gc would delete them and nothing in use would be lost. Usually leftovers: build-time dependencies, removed generations, things built with --no-link."));
            push_biggest(t, d, &mut out, &a.biggest_dead, w);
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
                "The system you booted. Its /run link goes at the next reboot; old generations go with `sudo nix-collect-garbage --delete-older-than 30d`.".into()
            } else {
                "An old system generation. `sudo nix-collect-garbage --delete-older-than 30d` removes old ones.".into()
            }
        }
        RootKind::ProfileGeneration { profile, .. } => {
            if current {
                "This profile as it is now: what is installed.".into()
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
                if profile.starts_with("your ") {
                    format!(
                        "An old generation, kept so you can roll back. `nix profile wipe-history --profile {path}` removes old ones."
                    )
                } else {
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
                "An old Home Manager generation. `home-manager expire-generations '-30 days'` removes old ones.".into()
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
        Line::from(vec![
            Span::styled(format!("{arrow} "), t.accent()),
            Span::styled(format!("{k:<w$}", w = LABEL - 2), t.muted()),
            Span::raw(v),
            Span::styled(format!("  {hint}"), t.muted()),
        ])
    };
    out.push(Line::from(""));
    out.push(if i.dead {
        Line::from(vec![
            Span::styled("↑ ", t.accent()),
            Span::styled(format!("{:<w$}", "kept alive by", w = LABEL - 2), t.muted()),
            Span::styled("nothing: dead", t.dead()),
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
    if i.dead {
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
        Some(Row::Bucket(Bucket::Dead)) => commands::dead(),
        Some(Row::Bucket(Bucket::Shared)) => commands::shared(),
        Some(Row::Bucket(Bucket::Only(c))) => {
            commands::category(&d.system, *c, profile_of(d, *c).as_deref())
        }
        Some(Row::Holder(i)) => commands::closure(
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
        Row::Holder(i) => Some(d.snapshot.full_path(d.analysis.holders[*i].target)),
        r => r.path().map(|p| d.snapshot.full_path(p)),
    }
}

fn draw_keys(f: &mut Frame, app: &App, area: Rect) {
    let t = &app.theme;
    if app.typing {
        let mut spans = vec![Span::styled(" type to search by name   ", t.muted())];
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
    if app.can_open() {
        keys.push(("⏎", "open"));
    }
    if app.stack.len() > 1 {
        keys.push(("esc", "back"));
    } else if app.tab != Tab::Home {
        keys.push(("esc", "home"));
    }
    if app.can_why() {
        keys.push(("w", "why"));
    }
    if app.can_free() {
        keys.push(("f", "frees"));
    }
    if app.can_build() {
        keys.push(("b", "build needs"));
    }
    match app.level().view {
        View::Needs(_) => keys.push(("a", "show all")),
        View::Build(_, false) => keys.push(("a", "show all")),
        View::NeedsAll(_) | View::Build(_, true) => keys.push(("a", "direct only")),
        _ => {}
    }
    keys.extend([("/", "search"), ("1 2 3", "tabs"), ("c", "nix commands")]);
    if app.can_why() {
        keys.push(("y", "copy path"));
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
    for drop in ["y", "r", "1 2 3", "s", "/", "b", "f", "c", "w", "a"] {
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
        View::Dead => commands::dead(),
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
    let sel = app.selection_path();
    let view = app.level().view.clone();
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
        Some(Row::Bucket(Bucket::Dead)) => Some("dead paths".into()),
        Some(Row::Holder(h)) => Some(report::describe_holder(d, *h)),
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
            Some(Row::Holder(_) | Row::Dep(_)) => "size",
            Some(Row::Step(p, from)) if p != from => "why",
            Some(Row::Recipe(..)) => "recipe",
            Some(Row::Path(_) | Row::Step(..) | Row::Group(_)) => "roots",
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
    if matches!(view, View::AllRoots) {
        add("for this page", "shared", commands::shared_groups());
    }

    // The same answers from nix-trek.
    let group = "the same answer from nix-trek";
    let page_script = match &view {
        View::Home | View::Space | View::Shared | View::Dead => Some(script(
            "status".into(),
            "The overview as text: store size, what is kept, shared and dead.",
        )),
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
            Span::styled("$ ", t.accent()),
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
                Span::raw(format!("reads, and also {c}")),
            ]),
        });
        if s.needs_root {
            lines.push(Line::from(vec![
                Span::styled("! ", t.warn()),
                Span::raw("needs sudo for the full answer"),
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

/// The colour for a path's state: dead, shared between kinds, or kept by one.
fn state_style(t: &Theme, mask: u8) -> Style {
    if mask == 0 {
        t.dead()
    } else if mask.count_ones() > 1 {
        t.shared()
    } else {
        t.live()
    }
}
