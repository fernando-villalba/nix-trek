//! The lines of a list, and the headings above them.

use ratatui::style::Style;
use ratatui::text::{Line, Span};
use trek_core::analysis::Holder;
use trek_core::format::{age, brief, bytes, count, ellipsize, plural};
use trek_core::load::{Loaded, now};
use trek_core::report;
use trek_core::roots::Category;
use trek_core::sharing::Sharing;
use unicode_width::UnicodeWidthStr;

use super::app::{App, Asked, Bucket, GenRow, Link, PkgRow, Row, View};
use super::narrow::Order;
use super::theme::Theme;
use trek_core::explore::Dep;

pub(super) fn heading_cols<'a>(
    t: &Theme,
    left: &str,
    cols: &[(&str, usize)],
    w: usize,
) -> Line<'a> {
    let right: usize = cols_width(cols);
    let mut s = format!("  {}", left);
    let pad = w.saturating_sub(s.width() + right);
    s.push_str(&" ".repeat(pad));
    for (c, cw) in cols {
        s.push_str("  ");
        s.push_str(&format!("{c:>cw$}"));
    }
    Line::from(Span::styled(s, t.muted()))
}

/// How wide columns are, each with the gap of two before it.
fn cols_width<T>(cols: &[(T, usize)]) -> usize {
    cols.iter().map(|(_, cw)| cw + 2).sum()
}

/// Right-aligned columns, each `cw` wide after a gap of two.
fn push_columns<'a>(spans: &mut Vec<Span<'a>>, cols: Vec<(Span<'a>, usize)>) {
    for (s, cw) in cols {
        let c = ellipsize(&s.content, cw);
        spans.push(Span::raw("  "));
        spans.push(Span::styled(format!("{c:>cw$}"), s.style));
    }
}

/// Whether a root's size with all it needs fits beside its name.
pub(super) fn with_deps(w: usize) -> bool {
    w >= 66
}

/// Whether "kept by" fits beside a path's name and size.
pub(super) fn kept_by_fits(w: usize) -> bool {
    w >= 66
}

/// The width of the "comes from" column of the installed page.
pub(super) fn asked_width(w: usize, order: Option<Order>) -> usize {
    if w < 54 && order != Some(Order::From) {
        0
    } else {
        (w * 3 / 8).min(40)
    }
}

/// The width of "kept by": room for three kinds when the row has it.
pub(super) fn kept_width(w: usize) -> usize {
    if w >= 120 { 30 } else { 22 }
}

pub(super) fn size_kept(w: usize) -> Vec<(&'static str, usize)> {
    let mut cols = vec![("size", 9)];
    if kept_by_fits(w) {
        cols.push(("kept by", kept_width(w)));
    }
    cols
}

/// Whether the path count fits next to the space page's other columns.
pub(super) fn overview_paths(w: usize) -> bool {
    w >= 66
}

pub(super) fn view_heading<'a>(
    t: &Theme,
    d: &Loaded,
    app: &App,
    view: &View,
    all: u32,
    order: Option<Order>,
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
        View::Config => {
            let col = super::config::name_width(w);
            let s = format!("  {:<col$}SET TO", "SETTING");
            Line::from(Span::styled(s, t.muted()))
        }
        View::Next => heading_cols(t, "WHAT WOULD CHANGE", &[], w),
        // As the engine words it: "from the older to the newer" for two of
        // one package, else both by name.
        View::Diff(old, new) => {
            let said = app.data.as_ref().and_then(|d| {
                let s = &d.snapshot;
                Some(trek_core::compare::heading(
                    s,
                    s.lookup(old)?,
                    s.lookup(new)?,
                ))
            });
            let said = said.unwrap_or_else(|| "what differs".into());
            heading_cols(t, &said.to_uppercase(), &[], w)
        }
        View::Compare(path, old, new) => {
            let what = format!("FROM GENERATION {old} TO {new}");
            // Where to go from here, when one of them isn't in use: `c` has it.
            let p = app.history.iter().find(|p| p.path == *path);
            let now = p.and_then(|p| p.current()).map(|g| g.number);
            let hint = match now {
                Some(n) if n == *new => format!("c: go back to {old}"),
                Some(n) if n == *old => format!("c: switch to {new}"),
                Some(_) => "c: go to either".to_string(),
                None => String::new(),
            };
            let fits = !hint.is_empty() && what.width() + hint.width() + 6 <= w;
            let cols = [(hint.as_str(), hint.width())];
            heading_cols(t, &what, if fits { &cols } else { &[] }, w)
        }
        View::Installed => {
            let aw = asked_width(w, order);
            let mut cols = vec![("takes up", 9)];
            let head = format!("{:<aw$}", "comes from");
            if aw > 0 {
                cols.insert(0, (head.as_str(), aw));
            }
            heading_cols(t, "PACKAGE", &cols, w)
        }
        View::Generations => {
            let (made, deps) = gen_columns(w);
            let mut cols = vec![("frees alone", 11)];
            if deps {
                cols.push(("with deps", 9));
            }
            if made {
                cols.insert(0, ("made", MADE_WIDTH));
            }
            heading_cols(t, "GENERATION   WHAT CHANGED", &cols, w)
        }
        View::AllRoots | View::Category(_) => {
            let mut cols = vec![("frees alone", 11)];
            if !with_deps(w) && order == Some(Order::WithDeps) {
                cols = vec![("with deps", 11)];
            } else if with_deps(w) {
                cols.push(("with deps", 9));
            }
            heading_cols(t, "ROOT", &cols, w)
        }
        View::Group(names, running) => {
            let who = super::lists::find_group_label(d, names, *running);
            heading_cols(
                t,
                &format!(
                    "SHARED BY {}",
                    // Cut after a whole root, never through one.
                    trek_core::format::cut_list(&who, " + ", w.saturating_sub(24).clamp(12, 56))
                ),
                &[("size", 9)],
                w,
            )
        }
        View::Shared => heading_cols(t, "SHARED PATH", &size_kept(w), w),
        View::Cleanup => heading_cols(t, "WHAT CAN GO", clean_cols(w), w),
        View::Garbage => heading_cols(t, "GARBAGE", &[("size", 9)], w),
        View::Frees(b, kind) => {
            let name = super::lists::frees_subject(d, b, *kind);
            heading_cols(
                t,
                &format!(
                    "REMOVING {} WOULD FREE",
                    brief(&name, w.saturating_sub(36).clamp(12, 48))
                ),
                &[("size", 9)],
                w,
            )
        }
        View::Why(b) if app.level().narrow.from.is_some() => {
            let a = app.level().narrow.from.as_deref().unwrap_or_default();
            let (a, b) = super::lists::from_and_to(d, a, b);
            // What the words leave, the end's name first (it's the page's),
            // the start in what's left.
            let room = w.saturating_sub("   WHY  NEEDS ".len() + 1).max(24);
            let b = brief(&b, room / 2 + room / 4);
            let a = brief(&a, room.saturating_sub(b.chars().count()).max(12));
            heading_cols(t, &format!("WHY {a} NEEDS {b}"), &[], w)
        }
        View::Why(b) => {
            let name = super::lists::subject(d, b);
            heading_cols(
                t,
                &format!(
                    "WHY IS {} HERE",
                    brief(&name, w.saturating_sub(14).clamp(12, 40))
                ),
                &[],
                w,
            )
        }
        View::Needs(b) | View::NeedsAll(b) | View::Build(b, _) => {
            needs_heading(t, d, view, b, all, w)
        }
        View::Search(q) => {
            let cursor = if app.typing { "█" } else { "" };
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

/// "WHAT hello NEEDS   direct 4 · all 9", the mode you are in standing out.
pub(super) fn needs_heading<'a>(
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
    // Not the thing itself, which isn't in the list.
    let all = all.saturating_sub(1);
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
        &[("adds", 9), ("with deps", 9)]
    };
    let (direct, all) = (
        format!("direct {}", count(direct as u64)),
        format!("all {}", count(all as u64)),
    );
    // "NEEDS" goes before a number does.
    let tight = w < "  NEEDS    · ".width() + direct.width() + all.width() + 22;
    let right: usize = cols_width(cols);
    let fixed = "  BUILDING  NEEDS    · ".width() + direct.width() + all.width() + right;
    let room = w.saturating_sub(fixed).clamp(8, 36);
    let name = super::lists::subject(d, base);
    let verb = if build { "BUILDING" } else { "WHAT" };
    let name = brief(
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
    } else if tight {
        "  ".into()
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
pub(super) fn columns<'a>(
    left: Vec<Span<'a>>,
    right: Vec<(Span<'a>, usize)>,
    w: usize,
) -> Line<'a> {
    columns_tagged(left, None, right, w)
}

/// The least a name keeps beside a tag: with less, the tag goes instead.
const NAME_BESIDE_A_TAG: usize = 12;

/// `columns`, with a short tag after the left text ("recipe") that is always
/// whole: the text gives way to it, as long as the text keeps some room.
pub(super) fn columns_tagged<'a>(
    left: Vec<Span<'a>>,
    tag: Option<Span<'a>>,
    right: Vec<(Span<'a>, usize)>,
    w: usize,
) -> Line<'a> {
    let right_w: usize = cols_width(&right);
    let avail = w.saturating_sub(right_w + 1);
    let tag = tag.filter(|s| s.content.width() + NAME_BESIDE_A_TAG <= avail);
    let tag_w = tag.as_ref().map_or(0, |s| s.content.width());
    let room = avail - tag_w;
    let mut spans = Vec::new();
    let mut used = 0;
    // What fits, in order. The name (after any marks of four or less) keeps
    // both ends when cut; what follows it is prose, cut at a word. A name's
    // short ending stays whole and the name gives way: ".drv", or the start
    // of the hash that tells two of one name apart, which is no use cut.
    let is_name = |i: usize| left[..i].iter().all(|s| s.content.width() <= 4);
    for (i, s) in left.iter().enumerate() {
        let sw = s.content.width();
        let name = is_name(i);
        let ending = match name && sw > 4 {
            true => {
                let n = left[i + 1..]
                    .iter()
                    .take_while(|s| s.content.width() <= 8)
                    .count();
                &left[i + 1..i + 1 + n]
            }
            false => &left[..0],
        };
        let ending_w: usize = ending.iter().map(|s| s.content.width()).sum();
        let keep_ending = !ending.is_empty() && ending_w <= 14;
        let rest = room.saturating_sub(used);
        // Whole, with its ending to follow; or without, if that can't stay.
        if sw + if keep_ending { ending_w } else { 0 } <= rest {
            used += sw;
            spans.push(s.clone());
            continue;
        }
        if keep_ending && rest >= ending_w + NAME_BESIDE_A_TAG {
            spans.push(Span::styled(
                ellipsize(&s.content, rest - ending_w),
                s.style,
            ));
            spans.extend(ending.iter().cloned());
            used = room;
            break;
        }
        if sw <= rest {
            used += sw;
            spans.push(s.clone());
            continue;
        }
        if rest > 0 && (name || rest >= 12) {
            let cut = match name {
                true => ellipsize(&s.content, rest),
                false => trek_core::format::cut_words(&s.content, rest),
            };
            // Cut at a word, it can come out shorter than its room.
            used += cut.width();
            spans.push(Span::styled(cut, s.style));
        }
        break;
    }
    spans.extend(tag);
    used += tag_w;
    spans.push(Span::raw(" ".repeat(avail.saturating_sub(used) + 1)));
    push_columns(&mut spans, right);
    Line::from(spans)
}

/// The kinds of root that keep a path, in `cw` columns at most: those
/// that fit, then how many more ("profiles + builds +1"), never a word
/// cut, as a cut one can't be told from the others.
pub(super) fn kept_by(mask: u8, cw: usize) -> String {
    let names: Vec<&str> = Category::from_bits(mask).map(Category::short).collect();
    let all = names.join(" + ");
    if all.chars().count() <= cw {
        return all;
    }
    for k in (1..names.len()).rev() {
        let s = format!("{} +{}", names[..k].join(" + "), names.len() - k);
        if s.chars().count() <= cw || k == 1 {
            return s;
        }
    }
    all
}

/// A root's mark, as the engine shapes it: `◉` for a generation, `◆` for
/// any other root; in its `holder_style`.
pub(super) fn holder_mark(t: &Theme, d: &Loaded, h: &Holder) -> (&'static str, Style) {
    (h.shape(&d.roots).mark(), holder_style(t, d, h))
}

/// A root's mark in a list, indented: "  ◉ " or "  ◆ ".
fn mark_span(t: &Theme, d: &Loaded, h: &Holder) -> Span<'static> {
    let (mark, style) = holder_mark(t, d, h);
    Span::styled(format!("  {mark} "), style)
}

pub(super) fn holder_style(t: &Theme, d: &Loaded, h: &Holder) -> Style {
    if h.roots.iter().any(|&r| d.roots[r].current) {
        t.current()
    } else if h.held_elsewhere {
        t.muted()
    } else {
        t.live()
    }
}

/// "65 packages", and what else there is to say.
pub(super) fn place_note(p: &trek_core::installed::Place) -> String {
    let n = plural(p.items.len() as u64, "package", "packages");
    match p.note {
        Some(more) => format!("{n}, {more}"),
        None => n,
    }
}

/// What drawing a list's rows takes.
pub(super) struct RowCtx<'a> {
    pub t: &'a Theme,
    pub app: &'a App,
    pub d: &'a Loaded,
    pub view: &'a View,
    /// The width of a row.
    pub w: usize,
    /// What is here, by name, on the search page.
    pub have: Option<&'a std::sync::Arc<report::Have>>,
    /// The root the cursor is on: the groups it is in are marked.
    pub focus: Option<usize>,
    /// The length of a full bar of each kind.
    pub max: Biggest,
}

impl RowCtx<'_> {
    fn frac(&self, bar: Bar, v: u64) -> f64 {
        v as f64 / self.max.of(bar).max(1) as f64
    }
}

/// What a row's bar is: a bar is measured against the biggest of its kind
/// on the page, as a root's size and a path's mean different things.
#[derive(Debug, Clone, Copy)]
pub(super) enum Bar {
    Root,
    Path,
    Group,
    Dep,
    Recipe,
    Bucket,
}

/// The biggest row's size of each kind of bar on a page.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Biggest {
    root: u64,
    path: u64,
    group: u64,
    dep: u64,
    recipe: u64,
    bucket: u64,
}

impl Biggest {
    fn of(&self, bar: Bar) -> u64 {
        match bar {
            Bar::Root => self.root,
            Bar::Path => self.path,
            Bar::Group => self.group,
            Bar::Dep => self.dep,
            Bar::Recipe => self.recipe,
            Bar::Bucket => self.bucket,
        }
    }

    /// Takes in a row of that kind and size.
    pub(super) fn add(&mut self, bar: Bar, v: u64) {
        let max = match bar {
            Bar::Root => &mut self.root,
            Bar::Path => &mut self.path,
            Bar::Group => &mut self.group,
            Bar::Dep => &mut self.dep,
            Bar::Recipe => &mut self.recipe,
            Bar::Bucket => &mut self.bucket,
        };
        *max = (*max).max(v);
    }
}

pub(super) fn bar_of(row: &Row) -> Option<Bar> {
    Some(match row {
        Row::Holder(_) | Row::ByKind(_) => Bar::Root,
        Row::Path(_) => Bar::Path,
        Row::Group(_) => Bar::Group,
        Row::Dep(_) => Bar::Dep,
        Row::Recipe(..) => Bar::Recipe,
        Row::Bucket(_) => Bar::Bucket,
        _ => return None,
    })
}

/// The room a generation's changes keep before a column is added beside
/// them: enough for "~ firefox 145.0 → 146.0  +2 more".
const CHANGED_ROOM: usize = 28;
/// When a generation was made, at its longest: "59 minutes".
const MADE_WIDTH: usize = 10;

/// The columns beside a generation's changes in a list `w` wide: when it
/// was made, and its size with deps. What removing it frees is always
/// there; the others while the changes keep their room, "made" first.
pub(super) fn gen_columns(w: usize) -> (bool, bool) {
    // The mark and the number, and what it frees.
    let mut room = w.saturating_sub(16 + 13);
    let made = room >= CHANGED_ROOM + MADE_WIDTH + 2;
    if made {
        room -= MADE_WIDTH + 2;
    }
    (made, room >= CHANGED_ROOM + 11)
}

/// What a row's bar measures.
pub(super) fn row_value(d: &Loaded, sharing: Option<&Sharing>, row: &Row) -> u64 {
    let a = &d.analysis;
    match row {
        Row::Bucket(Bucket::Only(c)) => a
            .categories
            .iter()
            .find(|x| x.category == *c)
            .map_or(0, |x| x.only_bytes),
        Row::Bucket(Bucket::Shared) => a.shared_bytes,
        Row::Bucket(Bucket::Garbage) => a.garbage_bytes,
        Row::Holder(h) | Row::ByKind(crate::tui::app::KindRow { holder: h, .. }) => {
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
pub(super) fn columns_bar<'a>(
    t: &Theme,
    left: Vec<Span<'a>>,
    parts: &[(f64, Style)],
    right: Vec<(Span<'a>, usize)>,
    w: usize,
) -> Line<'a> {
    columns_bar_tagged(t, left, None, parts, right, w)
}

/// Where `columns_bar` puts the bar, with numbers `right_w` wide: the
/// name's width and the bar's, or none when a bar wouldn't be worth it.
fn bar_split(right_w: usize, w: usize) -> Option<(usize, usize)> {
    let avail = w.saturating_sub(right_w + 1);
    let name_w = (avail * 9 / 20).clamp(36, 64);
    let bar_w = avail.saturating_sub(name_w);
    (bar_w >= 16).then_some((name_w, bar_w))
}

/// How wide the text left of the numbers can be in a `columns_bar` row:
/// all there is when no bar is drawn.
fn bar_name_room(right: &[(Span, usize)], w: usize) -> usize {
    let right_w: usize = cols_width(right);
    match bar_split(right_w, w) {
        Some((name_w, _)) => name_w - 1,
        None => w.saturating_sub(right_w + 1),
    }
}

/// `columns_bar`, with a tag after the name that is always whole, as in
/// `columns_tagged`.
pub(super) fn columns_bar_tagged<'a>(
    t: &Theme,
    left: Vec<Span<'a>>,
    tag: Option<Span<'a>>,
    parts: &[(f64, Style)],
    right: Vec<(Span<'a>, usize)>,
    w: usize,
) -> Line<'a> {
    let right_w: usize = cols_width(&right);
    let Some((name_w, bar_w)) = bar_split(right_w, w) else {
        return columns_tagged(left, tag, right, w);
    };
    let mut spans = columns_tagged(left, tag, vec![], name_w).spans;
    spans.extend(super::home::bar(t, parts, bar_w));
    spans.push(Span::raw(" "));
    push_columns(&mut spans, right);
    Line::from(spans)
}

/// The columns of the cleanup page.
pub(super) fn clean_cols(w: usize) -> &'static [(&'static str, usize)] {
    let cols = &[("made", 14), ("frees", 12)];
    if w >= 58 { cols } else { &cols[1..] }
}

/// A generation that could go, with its tick. Those in a group with others
/// leave the size to it.
fn clean_row<'a>(cx: &RowCtx<'a>, g: &GenRow) -> Line<'a> {
    let RowCtx { t, w, .. } = *cx;
    let it = cx
        .app
        .history
        .get(g.profile)
        .and_then(|p| p.generations.get(g.index));
    let (Some(it), Some(c)) = (it, cx.app.choice(g)) else {
        return Line::default();
    };
    let group = cx.app.group_of(g);
    let inside = group.is_some_and(|g| g.members.len() > 1);
    let indent = if inside { "    " } else { "" };
    let going = cx.app.ticked.contains(&c.link);
    let (mark, style) = match (c.kept, going) {
        (Some(_), _) => ("   ", t.muted()),
        (None, true) => ("[x]", t.garbage()),
        (None, false) => ("[ ]", t.muted()),
    };
    let mut left = vec![
        Span::styled(format!("  {indent}{mark} "), style),
        Span::styled(
            format!("{:<5}", it.number),
            if it.current { t.current() } else { t.heading() },
        ),
    ];
    let cols = clean_cols(w);
    let frees = if let Some(k) = c.kept {
        match cx.app.by_hand(g, k) {
            true => Span::styled("won't delete", t.muted()),
            false => Span::styled("can't delete", t.muted()),
        }
    } else if inside {
        Span::raw("")
    } else {
        Span::raw(bytes(group.map_or(0, |g| g.frees)))
    };
    // Inside a group the size is the group's: no column to keep for it.
    let mut right = vec![(frees, if inside { 0 } else { 12 })];
    if cols.len() > 1 {
        let when = super::cleanup::made(it.created);
        right.insert(0, (Span::styled(when, t.muted()), 14));
    }
    let used: usize = cols_width(&right) + 12 + indent.len();
    // Not what changed in it, which beside a tick reads as what goes: what
    // deleting it would lose, that no generation left keeps.
    match c.kept {
        Some(k) => left.push(Span::styled(k.why(), t.muted())),
        None => {
            let lost = cx.app.lost(g).unwrap_or_default();
            let words = lost.words();
            let style = if lost.none() { t.muted() } else { t.warn() };
            let room = w.saturating_sub(used);
            let words = trek_core::format::cut_words(&words, room);
            left.push(Span::styled(words, style));
        }
    }
    columns(left, right, w)
}

/// While a filter is on, how many of the rows under the heading at `at`
/// match: its own words count all of them.
fn matched_under(cx: &RowCtx, at: usize) -> Option<String> {
    let level = cx.app.level();
    if level.narrow.filter.trim().is_empty() || !super::narrow::can_filter(&level.view) {
        return None;
    }
    let under = level
        .rows
        .get(at + 1..)?
        .iter()
        .take_while(|r| !r.is_heading());
    let n = under.filter(|r| super::narrow::is_match(r)).count();
    Some(plural(n as u64, "match", "matches"))
}

/// A heading's note, after how many under it match while a filter is on.
fn with_matches(cx: &RowCtx, at: usize, note: &str) -> String {
    match (matched_under(cx, at), note.is_empty()) {
        (Some(m), true) => m,
        (Some(m), false) => format!("{m} · {note}"),
        (None, _) => note.to_string(),
    }
}

/// The heading at `at` is over roots on a group's page, whose column is
/// the paths'.
fn over_roots(cx: &RowCtx, at: usize) -> bool {
    let next = cx.app.level().rows.get(at + 1);
    matches!(cx.view, View::Group(..)) && matches!(next, Some(Row::Holder(_) | Row::ByKind(_)))
}

/// A heading's own words, then how many under it match.
fn heading_matches(cx: &RowCtx, at: usize, words: &str) -> String {
    match matched_under(cx, at) {
        Some(m) => format!("{words} · {m}"),
        None => words.to_string(),
    }
}

/// The row at `at` of the page's list.
pub(super) fn row_line<'a>(cx: &RowCtx<'a>, at: usize) -> Line<'a> {
    let RowCtx { t, view, w, .. } = *cx;
    let Some(row) = cx.app.level().rows.get(at) else {
        return Line::default();
    };
    match row {
        Row::SharingHeading => sharing_heading(cx),
        Row::Divider { title, note } => {
            // What comes last is worth least: it goes if there's no room.
            let note = with_matches(cx, at, note);
            super::home::section(t, &format!("  {title}"), &note, w)
        }
        Row::Group(g) => group_row(cx, g),
        Row::Insight(_) => Line::default(),
        Row::Change(i, _) => match cx.app.change(*i) {
            Some(c) => super::update::change_row(t, c, w),
            None => Line::default(),
        },
        Row::Setting(f, i, said) => {
            match cx.app.yours.read.as_ref().and_then(|c| c.setting(*f, *i)) {
                Some((file, s)) => {
                    let page = &cx.app.yours;
                    let c = page.read.as_ref();
                    let written = c.is_some_and(|c| c.written_only);
                    let edited = c.and_then(|c| c.edited.as_ref());
                    let unsure = match (written, edited.is_some_and(|e| e.contains(&(*f, *i)))) {
                        (true, _) => Some(""),
                        (false, true) => Some("edited since"),
                        (false, false) => None,
                    };
                    let fold = super::config::long_list(s).then(|| {
                        cx.app.filtered() || page.is_open(file, &s.name, s.value.items.len())
                    });
                    super::config::row(t, s, *said, fold, unsure, w)
                }
                None => Line::default(),
            }
        }
        Row::Bunch(f, first) => match cx.app.yours.read.as_ref().and_then(|c| c.files.get(*f)) {
            Some(file) => {
                super::config::bunch_row(t, &cx.app.yours, file, *first, cx.app.filtered(), w)
            }
            None => Line::default(),
        },
        Row::Item(f, i, k) => match cx.app.yours.read.as_ref().and_then(|c| c.setting(*f, *i)) {
            Some((file, s)) => {
                let grouped = file.groups().iter().any(|g| (g.0..g.0 + g.1).contains(i));
                super::config::item_row(t, s, *k, grouped, w)
            }
            None => Line::default(),
        },
        Row::Idle(f, s) => match cx.app.yours.read.as_ref().and_then(|c| c.setting(*f, *s)) {
            Some((_, s)) => super::config::idle_row(t, s, w),
            None => Line::default(),
        },
        Row::Input(i) | Row::Worry(i) => {
            let flake = cx.app.yours.flake.as_ref();
            match (flake.and_then(|f| f.inputs.get(*i)), row) {
                (Some(i), Row::Worry(_)) => super::config::worry_row(t, i, w),
                (Some(i), _) => super::config::input_row(t, i, w),
                (None, _) => Line::default(),
            }
        }
        Row::Copies(i) => match cx.app.yours.flake.as_ref().and_then(|f| f.copies.get(*i)) {
            Some(c) => super::config::copies_row(t, c, w),
            None => Line::default(),
        },
        Row::Piece(i) => match cx.app.piece(*i) {
            Some(p) => super::update::piece_row(t, p, w),
            None => Line::default(),
        },
        Row::Said(s) => Line::from(vec![
            Span::styled("  ▲ ", t.warn()),
            Span::raw(trek_core::format::cut_words(s, w.saturating_sub(4))),
        ]),
        Row::Link(Link::Next) => super::update::next_row(t, w),
        Row::Link(Link::Preview(i)) => super::update::target_row(cx.app, *i, w),
        Row::Project(i) => match cx.app.projects.get(*i) {
            Some(p) => {
                let ticked = cx.app.ticked.contains(&p.dir);
                super::cleanup::project_row(t, cx.d, p, ticked, w)
            }
            None => Line::default(),
        },
        Row::Fact(label, value) => super::update::fact_row(t, label, value, w),
        Row::Link(Link::Cost) => {
            Line::from(Span::styled(super::update::cost_label(cx.app), t.accent()))
        }
        Row::Link(Link::LookForUpdate) => {
            Line::from(Span::styled(super::update::look_label(cx.app), t.accent()))
        }
        Row::Found(i, why) => match cx.app.packages() {
            Some(l) => super::find::row(t, l, *i, why, super::find::here(cx.have, l, *i), w),
            None => Line::default(),
        },
        Row::Place(i) => place_row(cx, at, i),
        Row::Package(r) => package_row(cx, r),
        Row::Gen(g) if *view == View::Cleanup => clean_row(cx, g),
        Row::Gens(i) => super::cleanup::group_row(t, cx.app, *i, w),
        Row::Link(Link::CleanNow) => clean_button(cx),
        Row::Bucket(Bucket::Garbage) if *view == View::Cleanup => garbage_row(cx),
        Row::Gen(g) => generation_row(cx, g),
        Row::Link(Link::Cleanup) if *view == View::Space => space_clean_button(cx),
        Row::Link(link) => link_row(cx, link),
        // An error can be long: it ends at a word, not at the edge.
        Row::Note(n) => note_line(t, n, w),
        Row::Rebuilt(n) => {
            let fold = super::app::Fold::Rebuilt(n.clone());
            let open = cx.app.folds.contains(&fold);
            Line::from(vec![
                Span::styled(if open { "  ▾ " } else { "  ▸ " }, t.accent()),
                Span::raw(trek_core::format::cut_words(n, cx.w.saturating_sub(4))),
            ])
        }
        Row::RebuiltOne(n) => {
            let size = cx.app.shown_preview().and_then(|p| p.rebuilt_size(n));
            super::update::rebuilt_one_row(t, n, size, cx.w)
        }
        Row::Elsewhere => match cx.app.shown_preview() {
            Some(p) => {
                let open = cx.app.folds.contains(&super::app::Fold::Elsewhere);
                super::update::elsewhere_row(t, p, open, cx.w)
            }
            None => Line::default(),
        },
        Row::ElsewhereOne(j) => match cx.app.elsewhere(*j) {
            Some(c) => super::update::brought_row(t, c, cx.w),
            None => Line::default(),
        },
        Row::Brings(i) => match cx.app.change(*i) {
            Some(c) => {
                let open = cx
                    .app
                    .folds
                    .contains(&super::app::Fold::Brought(c.name.clone()));
                super::update::brings_row(t, c, open, cx.w)
            }
            None => Line::default(),
        },
        Row::Brought(i, j) => match cx.app.change(*i).and_then(|c| c.brought.get(*j)) {
            Some(b) => super::update::brought_row(t, b, cx.w),
            None => Line::default(),
        },
        Row::Kept => Line::from(Span::styled(
            format!("  {}", super::config::kept_note(&cx.app.yours)),
            t.muted(),
        )),
        Row::More(n) => Line::from(Span::styled(format!("        … and {n} more"), t.muted())),
        // Over the column that says "size" for the paths below: what the
        // roots' number is, where the heading's words leave room.
        Row::Section(sec)
            if over_roots(cx, at)
                && heading_matches(cx, at, sec).width() + "frees alone".width() + 4 <= w =>
        {
            let label = "frees alone";
            let words = heading_matches(cx, at, sec);
            let gap = w.saturating_sub(2 + words.width() + label.width());
            Line::from(vec![
                Span::styled(format!("  {words}"), t.heading()),
                Span::raw(" ".repeat(gap)),
                Span::styled(label, t.muted()),
            ])
        }
        Row::Section(sec) => Line::from(Span::styled(
            format!(
                "  {}",
                trek_core::format::cut_words(&heading_matches(cx, at, sec), w.saturating_sub(2))
            ),
            if matches!(view, View::Space) && sec != super::lists::WHO_KEEPS {
                t.muted()
            } else {
                t.heading()
            },
        )),
        Row::Bucket(b) => bucket_row(cx, b),
        Row::Holder(i) => holder_row(cx, i),
        Row::ByKind(k) => kind_row(cx, k),
        Row::Path(p) => path_row(cx, p),
        Row::Step(p, from, _, depth) => step_row(cx, p, from, *depth),
        Row::Ending(p, depth) => ending_row(cx, *p, *depth),
        Row::HeldBy(h) => held_by_row(cx, h),
        Row::Recipe(p, result) => recipe_row(cx, p, result),
        Row::Dep(dep) => dep_row(cx, dep),
    }
}

fn sharing_heading<'a>(cx: &RowCtx<'a>) -> Line<'a> {
    let RowCtx { t, w, .. } = *cx;
    // A heading with its own columns: the groups below line up under
    // "paths" and "size", not under the roots' columns.
    let mut spans = vec![Span::styled("  kept together, by which roots", t.heading())];
    let cols = format!("{:>9}  {:>9}", "paths", "size");
    // The hint, whole or not at all; then the columns, if they fit too.
    let hint = "   ❯ kept with the selected root";
    let head = spans[0].content.width();
    if cx.focus.is_some() && head + hint.width() <= w {
        spans.push(Span::styled(hint, t.muted()));
    }
    let used: usize = spans.iter().map(|s| s.content.width()).sum();
    if used + cols.width() <= w {
        spans.push(Span::raw(" ".repeat(w - used - cols.width())));
        spans.push(Span::styled(cols, t.muted()));
    }
    Line::from(spans)
}

/// Paths several roots keep together, named by who keeps them: that is
/// what the group is. Coloured by its state, as its paths are: kept by one
/// kind of root, or shared by several kinds.
/// Its biggest path is on its card.
fn group_row<'a>(cx: &RowCtx<'a>, g: &u32) -> Line<'a> {
    let RowCtx { t, d, w, .. } = *cx;
    let Some(sh) = cx.app.sharing.as_ref() else {
        return Line::from("");
    };
    let g = *g as usize;
    let gr = &sh.groups[g];
    let mark = match cx.focus {
        Some(h) if sh.holders(g).contains(h) || sh.running(g).contains(h) => "❯ ",
        _ => "  ",
    };
    let right = vec![
        (Span::styled(count(gr.paths as u64), t.muted()), 9),
        (Span::raw(bytes(gr.bytes)), 9),
    ];
    // What `columns_bar` leaves the name, after the mark and the square.
    let room = bar_name_room(&right, w).saturating_sub(4);
    // Too narrow for which generations: whose, or most rows cut alike.
    // Cut at the end: the roots that matter most come first.
    let full = report::describe_group(d, sh, g);
    let who = match full.width() <= room {
        true => full,
        false => trek_core::format::cut_words(&report::describe_group_brief(d, sh, g), room),
    };
    let style = state_style(t, d.analysis.mask[gr.biggest as usize]);
    columns_bar(
        t,
        vec![
            Span::styled(mark.to_string(), t.accent()),
            Span::styled("■ ", style),
            Span::raw(who),
        ],
        &[(cx.frac(Bar::Group, gr.bytes), style)],
        right,
        w,
    )
}

/// The heading of a group of packages, at `at`.
fn place_row<'a>(cx: &RowCtx<'a>, at: usize, i: &usize) -> Line<'a> {
    let RowCtx { t, w, .. } = *cx;
    let Some(p) = cx.app.places.get(*i) else {
        return Line::default();
    };
    use trek_core::installed::Kind;
    let mut note = with_matches(cx, at, &place_note(p));
    if cx.app.asked == Asked::Reading && p.kind == Kind::System {
        note.push_str(" · reading your config…");
    }
    let name = format!("  {}", p.title);
    // What the group is, after the count, and only whole.
    let why = p.kind.about();
    let room = super::home::section_room(&name, w);
    if let Some(why) = why.map(|why| format!("{note} · {why}"))
        && why.width() <= room
    {
        note = why;
    }
    super::home::section(t, &name, &note, w)
}

fn package_row<'a>(cx: &RowCtx<'a>, r: &PkgRow) -> Line<'a> {
    let RowCtx { t, d, w, .. } = *cx;
    let a = &d.analysis;
    let Some(i) = cx
        .app
        .places
        .get(r.place)
        .and_then(|p| p.items.get(r.index))
    else {
        return Line::default();
    };
    // One your config asks for that isn't in the store yet is a package
    // that isn't here: `○`, as search draws one.
    let (dot, style, size) = match i.path {
        Some(p) => (
            "●",
            state_style(t, a.mask[p as usize]),
            Span::raw(bytes(i.takes)),
        ),
        None => ("○", t.muted(), Span::styled("—", t.muted())),
    };
    let mut right = vec![(size, 9)];
    let aw = asked_width(w, cx.app.order());
    if aw > 0 {
        let asked = i.origin.as_ref().map(|o| o.short()).unwrap_or_default();
        let asked = format!("{:<aw$}", ellipsize(&asked, aw));
        right.insert(0, (Span::styled(asked, t.muted()), aw));
    }
    let mut left = vec![
        Span::styled(format!("  {dot} "), style),
        Span::raw(i.name.clone()),
    ];
    // All of the version, or none: "2.…224" tells nobody anything.
    let taken: usize = cols_width(&right) + 5;
    if taken + i.name.width() + 1 + i.version.width() <= w {
        left.push(Span::styled(format!(" {}", i.version), t.muted()));
    }
    columns(left, right, w)
}

fn clean_button<'a>(cx: &RowCtx<'a>) -> Line<'a> {
    let RowCtx { t, w, .. } = *cx;
    let Some(p) = cx.app.planned() else {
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
    // Ticking something small changes no rounded number: this does.
    let ticked = cx.app.ticked_count();
    if ticked > 0 {
        spans.push(Span::styled(format!("  · {ticked} ticked"), t.muted()));
    }
    columns(spans, vec![], w)
}

/// Clean up, on the space page: a button, as on the cleanup page, with its
/// key. Quiet when there's nothing to free.
fn space_clean_button<'a>(cx: &RowCtx<'a>) -> Line<'a> {
    let RowCtx { t, d, w, .. } = *cx;
    let garbage = d.analysis.garbage_bytes;
    let spans = match garbage {
        0 => vec![Span::styled("  nothing to clean up", t.muted())],
        b => vec![
            Span::raw("  "),
            Span::styled(format!(" clean up · {} to free ", bytes(b)), t.pill()),
            Span::styled("  x", t.accent()),
        ],
    };
    columns(spans, vec![], w)
}

fn garbage_row<'a>(cx: &RowCtx<'a>) -> Line<'a> {
    let RowCtx { t, d, w, .. } = *cx;
    let a = &d.analysis;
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

/// A generation's mark: `◉`, blue for the one its profile points to, grey
/// for the others. Its row and its card draw it alike.
pub(super) fn gen_mark(t: &Theme, it: &trek_core::history::Generation) -> (&'static str, Style) {
    match it.current {
        true => ("◉", t.current()),
        false => ("◉", t.muted()),
    }
}

fn generation_row<'a>(cx: &RowCtx<'a>, g: &GenRow) -> Line<'a> {
    let RowCtx { t, d, w, .. } = *cx;
    let a = &d.analysis;
    let Some((p, it)) = cx
        .app
        .history
        .get(g.profile)
        .and_then(|p| Some((p, p.generations.get(g.index)?)))
    else {
        return Line::default();
    };
    let h = &a.holders[g.holder];
    let (dot, style) = gen_mark(t, it);
    let (made, deps) = gen_columns(w);
    let frees = trek_core::history::frees_alone(d, it);
    let mut right = vec![(Span::raw(bytes(frees)), 11)];
    if deps {
        right.push((Span::styled(bytes(h.closure_bytes), t.muted()), 9));
    }
    if made {
        let when = it
            .created
            .map(|c| age(now().saturating_sub(c)))
            .unwrap_or_default();
        right.insert(0, (Span::styled(when, t.muted()), MADE_WIDTH));
    }
    // The first column is right-aligned, so what it doesn't fill is the
    // words' to use: "2 changes" rather than "2 ch…ges".
    if let Some((s, cw)) = right.first_mut() {
        *cw = s.content.width().min(*cw);
    }
    let used: usize = cols_width(&right) + 16;
    let mut left = vec![
        Span::styled(format!("  {dot} "), style),
        Span::styled(
            format!("{:<11}", it.number),
            if it.current { t.current() } else { t.heading() },
        ),
    ];
    let room = w.saturating_sub(used);
    let mut tags = Vec::new();
    if cx.app.is_picked(it) {
        tags.push(super::compare::mark_span(t));
    }
    if it.starts_next {
        tags.push(Span::styled("starts next  ", t.current()));
    } else if it.current {
        tags.push(Span::styled("current  ", t.current()));
    }
    if it.running && !it.current {
        tags.push(Span::styled("running  ", t.current()));
    }
    // Always: home says which generation the machine booted.
    if it.booted {
        let tag = if room >= 30 {
            "booted here  "
        } else {
            "booted  "
        };
        tags.push(Span::styled(tag, t.muted()));
    }
    if p.leaves_home_manager(it) && room >= 40 {
        tags.push(Span::styled("without Home Manager  ", t.warn()));
    }
    let tag_w: usize = tags.iter().map(|s| s.content.width()).sum();
    left.extend(tags);
    let mine = trek_core::installed::your_names(&cx.app.places);
    left.extend(super::home::change_words(
        t,
        it,
        room.saturating_sub(tag_w),
        mine.as_ref(),
    ));
    columns(left, right, w)
}

fn link_row<'a>(cx: &RowCtx<'a>, link: &Link) -> Line<'a> {
    let RowCtx { t, d, w, .. } = *cx;
    let a = &d.analysis;
    let (name, n) = match link {
        // Each page by its own reading: Config's settings, Installed's
        // who asked for what.
        Link::ReadConfig if *cx.view == View::Config => match cx.app.yours.error {
            Some(_) => ("try again", String::new()),
            None => ("read your config", String::new()),
        },
        Link::ReadConfig if matches!(cx.app.asked, Asked::Failed(_)) => {
            ("try again", String::new())
        }
        // Known from an earlier read: what's changed since isn't.
        Link::ReadConfig
            if cx
                .app
                .places
                .iter()
                .all(|p| p.kind != trek_core::installed::Kind::System) =>
        {
            ("read your config again", String::new())
        }
        Link::ReadConfig => ("see which of these you asked for", String::new()),
        Link::AllFound(shown, all) if shown == all => ("show them all", count(*all as u64)),
        // Only so many rows: it says how many of them.
        Link::AllFound(shown, all) => (
            "show more of them",
            format!("{} of {}", count(*shown as u64), count(*all as u64)),
        ),
        Link::InUse => (
            "what running programs use",
            plural(
                a.holders
                    .iter()
                    .filter(|h| h.category == trek_core::roots::Category::RunningPrograms)
                    .count() as u64,
                "path",
                "paths",
            ),
        ),
        Link::SearchFor => ("search your store and nixpkgs for it", String::new()),
        Link::ShowPrograms => {
            // The name whole, or no note: the inspector says it too.
            let label = "  → name hidden programs";
            let note = "runs sudo";
            let right = (label.width() + note.width() + 3 <= w)
                .then(|| (Span::styled(note, t.muted()), note.width()));
            return columns(vec![Span::raw(label)], right.into_iter().collect(), w);
        }
        Link::GetList => {
            let fetching = cx.app.fetching.as_deref();
            let label = super::find::get_label(&cx.app.list, fetching);
            let age = super::find::get_age(&cx.app.list, fetching);
            let right = age.map(|a| {
                let n = a.width();
                (Span::styled(a, t.muted()), n)
            });
            return columns(
                vec![Span::styled(format!("  → {label}"), t.accent())],
                right.into_iter().collect(),
                w,
            );
        }
        Link::Cleanup => ("clean up", format!("{} to free", bytes(a.garbage_bytes))),
        Link::Cost | Link::CleanNow | Link::Next | Link::Preview(_) | Link::LookForUpdate => {
            unreachable!("drawn by row_line")
        }
        // Where the whole of it doesn't fit, the part that names the page.
        Link::Roots if w < 50 => ("every root", plural(d.roots.len() as u64, "root", "roots")),
        Link::Roots => (
            "every root, and what it frees",
            // As status and help count them: links, not what they lead to.
            plural(d.roots.len() as u64, "root", "roots"),
        ),
        Link::Sharing => (
            "kept together, by which roots",
            cx.app.sharing.as_ref().map_or("…".into(), |sh| {
                plural(sh.groups.len() as u64, "group", "groups")
            }),
        ),
    };
    // A sentence: shortened at its end, not through a word's middle.
    let right = if w < 58 { n.width() } else { 16 };
    let name = trek_core::format::cut_words(name, w.saturating_sub(right + 3 + 4));
    columns(
        vec![Span::raw(format!("  → {name}"))],
        vec![(Span::styled(n.clone(), t.muted()), right)],
        w,
    )
}

fn bucket_row<'a>(cx: &RowCtx<'a>, b: &Bucket) -> Line<'a> {
    let RowCtx { t, d, w, .. } = *cx;
    let a = &d.analysis;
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
            if w < 50 {
                "shared by several"
            } else {
                "shared by 2+ kinds of root"
            }
            .into(),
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
        &[(cx.frac(Bar::Bucket, size), style)],
        right,
        w,
    )
}

/// A why page's root under its kind's word, as the inspector lists them.
fn kind_row<'a>(cx: &RowCtx<'a>, k: &crate::tui::app::KindRow) -> Line<'a> {
    let RowCtx { t, d, w, .. } = *cx;
    let (mark, style) = holder_mark(t, d, &d.analysis.holders[k.holder]);
    let word = k.word.map_or("", |c| c.short());
    // "  ", the word, its mark and a space, and what columns() keeps free.
    let room = w.saturating_sub(k.pad + 5);
    let desc = root_words(&report::describe_holder(d, k.holder), room);
    let left = vec![
        Span::styled(format!("  {word:<pad$}", pad = k.pad), t.muted()),
        Span::styled(format!("{mark} "), style),
        Span::raw(desc),
    ];
    columns(left, vec![], w)
}

fn holder_row<'a>(cx: &RowCtx<'a>, i: &usize) -> Line<'a> {
    let RowCtx { t, d, view, w, .. } = *cx;
    let a = &d.analysis;
    let h = &a.holders[*i];
    let style = holder_style(t, d, h);
    let right = if matches!(view, View::Why(_)) {
        vec![]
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
        if !with_deps(w) && cx.app.order() == Some(Order::WithDeps) {
            v = vec![(Span::raw(bytes(h.closure_bytes)), 11)];
        }
        v.truncate(if with_deps(w) { 2 } else { 1 });
        // A group's page has one column, its paths' size: its roots give
        // one number there, said by the heading over them.
        if matches!(view, View::Group(..)) {
            v.truncate(1);
            v[0].1 = 9;
        }
        v
    };
    // As much of its name as the numbers and a bar leave; on why, there are
    // neither.
    let room = match view {
        View::Why(_) => w.saturating_sub(1),
        _ => bar_name_room(&right, w),
    };
    let room = room.saturating_sub(4);
    let desc = root_words(&report::describe_holder(d, *i), room);
    let left = vec![mark_span(t, d, h), Span::raw(desc)];
    if matches!(view, View::Why(_)) {
        return columns(left, right, w);
    }
    // What it frees alone, then what it keeps with other roots: dim, as
    // yellow is for what several kinds of root keep.
    let parts = [
        (cx.frac(Bar::Root, h.frees_alone_bytes), style),
        (cx.frac(Bar::Root, h.shares_bytes), t.muted()),
    ];
    columns_bar(t, left, &parts, right, w)
}

fn path_row<'a>(cx: &RowCtx<'a>, p: &u32) -> Line<'a> {
    let RowCtx { t, d, view, w, .. } = *cx;
    let a = &d.analysis;
    let s = &d.snapshot;
    let m = a.mask[*p as usize];
    let (glyph, style) = ("●", state_style(t, m));
    let mut right = vec![(Span::raw(bytes(s.nar_size[*p as usize])), 9)];
    // Where no column says what keeps it, a garbage row says so itself:
    // red alone is no word without colour (the why page's users, a
    // search's results). Not on the garbage list, which is all garbage.
    let status = matches!(view, View::Why(_) | View::Search(_)) && kept_by_fits(w);
    let garbage = m == 0 && !status && !matches!(view, View::Garbage);
    match view {
        _ if !kept_by_fits(w) => {}
        View::Shared => right.push((
            Span::styled(kept_by(m, kept_width(w)), t.shared()),
            kept_width(w),
        )),
        View::Why(_) | View::Search(_) => {
            let status = if m == 0 {
                "garbage".to_string()
            } else {
                kept_by(m, kept_width(w))
            };
            right.push((Span::styled(status, style), kept_width(w)));
        }
        _ => {}
    }
    let mut left = vec![Span::styled(format!("  {glyph} "), style)];
    left.extend(path_name(t, d, *p));
    // Among what you were looking for, it isn't that: whatever the name's
    // length, the row says so.
    let recipe = matches!(view, View::Search(_)) && s.is_derivation(*p);
    let tag = match (recipe, garbage) {
        (true, true) => Some(Span::styled(
            format!("  recipe, {}", report::GARBAGE),
            t.garbage(),
        )),
        (true, false) => Some(Span::styled("  recipe", t.muted())),
        (false, true) => Some(Span::styled(garbage_tag(), t.garbage())),
        (false, false) => None,
    };
    columns_bar_tagged(
        t,
        left,
        tag,
        &[(cx.frac(Bar::Path, s.nar_size[*p as usize]), style)],
        right,
        w,
    )
}

/// A step of a route, under the one that needs it: each one in further, as
/// in a tree of folders, so the route reads as a chain, not a list. The
/// indent stops growing where it would crowd out names.
fn step_row<'a>(cx: &RowCtx<'a>, p: &u32, from: &u32, depth: usize) -> Line<'a> {
    let RowCtx { t, d, w, .. } = *cx;
    let a = &d.analysis;
    let s = &d.snapshot;
    let holder = (p == from).then(|| report::root_at(d, *p)).flatten();
    let left = match holder {
        // The mark's "  ◆ ", and the size's column with what columns() keeps free.
        Some(i) => vec![
            mark_span(t, d, &a.holders[i]),
            Span::raw(root_words(
                &report::describe_holder(d, i),
                w.saturating_sub(4 + 9 + 2 + 1),
            )),
        ],
        // Where a route from a path starts (`W`): at the top, under
        // nothing, as a path is listed, its dot its state's.
        None if depth == 0 => vec![
            Span::styled("  ● ", state_style(t, a.mask[*p as usize])),
            Span::raw(s.display_name(*p).to_string()),
        ],
        None => {
            let indent = " ".repeat(step_indent(depth, w));
            vec![
                Span::raw(indent),
                Span::styled("└ ", t.muted()),
                Span::raw(s.display_name(*p).to_string()),
            ]
        }
    };
    columns(
        left,
        vec![(Span::raw(bytes(s.nar_size[*p as usize])), 9)],
        w,
    )
}

/// A step of the end every route shares, under the root: a staircase, as
/// a route is drawn.
fn ending_row<'a>(cx: &RowCtx<'a>, p: u32, depth: usize) -> Line<'a> {
    let RowCtx { t, d, w, .. } = *cx;
    let mut left = vec![
        Span::raw(" ".repeat(step_indent(depth, w))),
        Span::styled("└ ", t.muted()),
    ];
    left.push(Span::raw(d.snapshot.display_name(p).to_string()));
    let size = bytes(d.snapshot.nar_size[p as usize]);
    columns(left, vec![(Span::raw(size), 9)], w)
}

/// A path that holds where every route meets: a root's own mark when it is
/// the root, and how many routes come through it.
fn held_by_row<'a>(cx: &RowCtx<'a>, h: &trek_core::routes::HeldBy) -> Line<'a> {
    let RowCtx { t, d, w, .. } = *cx;
    let p = h.path;
    // A root by whose it is ("your bench, generation 2"), as above on the
    // page; any other path by its name alone: each is one path here, so no
    // hash to tell twins apart. Each in its state's colour, as the same
    // root or path is on the rest of the page.
    let n = h.routes_words();
    let width = n.chars().count().max(10);
    let left = match report::root_at(d, p) {
        Some(i) => vec![
            mark_span(t, d, &d.analysis.holders[i]),
            Span::raw(root_words(
                &report::describe_holder(d, i),
                w.saturating_sub(4 + width + 2 + 1),
            )),
        ],
        None => vec![
            Span::styled("  ● ", state_style(t, d.analysis.mask[p as usize])),
            Span::raw(d.snapshot.display_name(p).to_string()),
        ],
    };
    // Another of the same name here: what holds this one tells them apart.
    // When that can't, the name stands alone, as in every list: the
    // inspector's full path tells them apart.
    let mut left = left;
    if let Some(u) = h.within {
        left.push(Span::styled(
            format!("  in {}", d.snapshot.display_name(u)),
            t.muted(),
        ));
    }
    columns(left, vec![(Span::styled(n, t.muted()), width)], w)
}

/// A root's words ("root's profile, generation 1 (current profile)") in
/// `room` columns: whole; else without the state tags in brackets at its
/// end ("(current profile)"), which the page says elsewhere too; else cut
/// at a word. They're prose, not a name: "genera…on 1" told nobody which
/// generation. What else is in brackets stays: "(in use by firefox)" is
/// all that says which program.
pub(super) fn root_words(s: &str, room: usize) -> String {
    if s.width() <= room {
        return s.to_string();
    }
    let s = match s.strip_suffix(')').and_then(|n| n.rsplit_once(" (")) {
        Some((n, tags)) if report::only_state_tags(tags) => n,
        _ => s,
    };
    if s.width() <= room {
        return s.to_string();
    }
    words_that_fit(s, room)
}

/// Prose in `room` columns: the words that fit, then "…" ("52 it
/// needed…"), however few they are. A path ("/…" or "~/…") is a name:
/// its end tells roots apart, so it loses its middle ("build result
/// ~/pro…ite/result"), and when too little room is left for it, the
/// whole loses its middle, keeping the path's end.
pub(super) fn words_that_fit(s: &str, room: usize) -> String {
    if s.width() <= room {
        return s.to_string();
    }
    let words: Vec<&str> = s.split(' ').collect();
    let mut out = String::new();
    for (i, word) in words.iter().enumerate() {
        let next = match out.is_empty() {
            true => word.to_string(),
            false => format!("{out} {word}"),
        };
        if next.width() + 1 > room {
            if word.starts_with(['/', '~']) {
                let last = i + 1 == words.len();
                let sep = usize::from(!out.is_empty());
                let left = room.saturating_sub(out.width() + sep + usize::from(!last));
                if left >= 12 {
                    let path = ellipsize(word, left);
                    let more = if last { "" } else { "…" };
                    return match out.is_empty() {
                        true => format!("{path}{more}"),
                        false => format!("{out} {path}{more}"),
                    };
                }
                if last {
                    return ellipsize(s, room);
                }
            }
            break;
        }
        out = next;
    }
    match out.trim_end_matches([',', ':', ';', '.', ' ']) {
        "" => ellipsize(s, room),
        out => format!("{out}…"),
    }
}

/// How far in a route's step `depth` starts: two more each step, while a
/// name of 24 and the size column still fit in `w`; past that, as far in as
/// the last that fit, which only routes deeper than a narrow list has room
/// for reach.
fn step_indent(depth: usize, w: usize) -> usize {
    let deepest = (w.saturating_sub(2 + 24 + 9 + 2) / 2).max(1);
    2 + 2 * depth.clamp(1, deepest)
}

fn recipe_row<'a>(cx: &RowCtx<'a>, p: &u32, result: &Option<u64>) -> Line<'a> {
    let RowCtx { t, d, w, .. } = *cx;
    let a = &d.analysis;
    let s = &d.snapshot;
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
        &[(cx.frac(Bar::Recipe, result.unwrap_or(0)), style)],
        vec![(size, 9)],
        w,
    )
}

fn dep_row<'a>(cx: &RowCtx<'a>, dep: &Dep) -> Line<'a> {
    let RowCtx { t, d, w, .. } = *cx;
    let a = &d.analysis;
    let m = a.mask[dep.path as usize];
    let style = state_style(t, m);
    let only = if dep.only_via_bytes > 0 {
        Span::raw(bytes(dep.only_via_bytes))
    } else {
        Span::styled(bytes(0), t.muted())
    };
    let rest = dep.closure_bytes.saturating_sub(dep.only_via_bytes);
    // What a garbage path needs can be kept or not: the word says which.
    let tag = (m == 0).then(|| Span::styled(garbage_tag(), t.garbage()));
    columns_bar_tagged(
        t,
        [Span::styled("  ● ", style)]
            .into_iter()
            .chain(path_name(t, d, dep.path))
            .collect(),
        tag,
        &[
            (cx.frac(Bar::Dep, dep.only_via_bytes), style),
            (cx.frac(Bar::Dep, rest), t.muted()),
        ],
        vec![
            (only, 9),
            (Span::styled(bytes(dep.closure_bytes), t.muted()), 9),
        ],
        w,
    )
}

/// A path's name, and whose it is when a root points at it: four paths
/// all called "profile" read as one until each says "your profile,
/// generation 5".
pub(super) fn path_name<'a>(t: &Theme, d: &Loaded, p: u32) -> Vec<Span<'a>> {
    let name = d.snapshot.display_name(p);
    // Its name alone, though another path have it: the inspector's full
    // path tells the two apart, and a hash after a name says nothing.
    let mut v = vec![Span::raw(name.to_string())];
    if let Some(i) = report::root_at(d, p) {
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

/// A note, muted; a mark it starts with keeps its meaning's colour, as
/// the same mark has everywhere else: `▲` a warning, `✓` all is well, and
/// the garbage path's `●` its state.
fn note_line<'a>(t: &Theme, n: &str, w: usize) -> Line<'a> {
    let mark = match n.split_once(' ') {
        Some(("▲", _)) => Some(t.warn()),
        Some(("✓", _)) => Some(t.live()),
        Some(("●", _)) if n == super::lists::GARBAGE => Some(t.garbage()),
        _ => None,
    };
    let n = trek_core::format::cut_words(n, w.saturating_sub(2));
    match (mark, n.split_once(' ')) {
        (Some(style), Some((m, rest))) => Line::from(vec![
            Span::raw("  "),
            Span::styled(m.to_string(), style),
            Span::styled(format!(" {rest}"), t.muted()),
        ]),
        _ => Line::from(Span::styled(format!("  {n}"), t.muted())),
    }
}

/// After a garbage path's name where nothing else says it: in colour and
/// without, as the CLI's `paths` has a garbage column. The word is the
/// engine's, as the CLI's text says it.
fn garbage_tag() -> String {
    format!("  {}", report::GARBAGE)
}

/// The colour for a path's state: garbage, shared between kinds, or kept by one.
pub(super) fn state_style(t: &Theme, mask: u8) -> Style {
    if mask == 0 {
        t.garbage()
    } else if mask.count_ones() > 1 {
        t.shared()
    } else {
        t.live()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_big_count_over_a_list_has_thousands_marked() {
        let d = trek_core::fixture::loaded();
        let t = Theme::new(true, true);
        let base = d.snapshot.base_name(0).to_string();
        let view = View::NeedsAll(base.clone());
        let line = needs_heading(&t, &d, &view, &base, 2_941, 120).to_string();
        assert!(line.contains("all 2,940"), "{line}");
    }

    #[test]
    fn a_long_route_keeps_stepping_in_on_a_narrow_list() {
        // A list 58 columns wide, as at 60x45 or 137x41: ten steps in.
        let at: Vec<usize> = (1..=10).map(|d| step_indent(d, 58)).collect();
        assert!(at.windows(2).all(|p| p[1] > p[0]), "{at:?}");
        // Names keep 24 columns and the size its 9.
        assert!(step_indent(10, 58) + 2 + 24 + 9 <= 58 + 2);
        // Very narrow: as far in as fits, never past.
        assert_eq!(step_indent(30, 40), step_indent(31, 40));
    }

    #[test]
    fn a_name_gives_way_to_its_hash() {
        let text = |w: usize| {
            let left = vec![
                Span::raw("  ● "),
                Span::raw("nixos-system-nixos-25.11.19700101.dirty"),
                Span::raw("  rpa8…"),
            ];
            let line = columns(left, vec![(Span::raw("18.7 KiB"), 9)], w);
            line.spans
                .iter()
                .map(|s| s.content.to_string())
                .collect::<String>()
        };
        // Whole when there's room; when there isn't, the name is cut, not
        // the hash; and the row stays its width.
        assert!(text(80).contains("nixos-system-nixos-25.11.19700101.dirty  rpa8…"));
        for w in [56, 50, 40] {
            let t = text(w);
            assert!(t.contains("dirty  rpa8…") && t.contains("● nixos-"), "{t}");
            assert_eq!(t.matches('…').count(), 2, "{t}");
            assert_eq!(unicode_width::UnicodeWidthStr::width(t.as_str()), w, "{t}");
        }
    }

    #[test]
    fn prose_cut_at_a_word_keeps_the_columns_in_place() {
        let text = |w: usize| {
            let left = vec![
                Span::raw("  ● "),
                Span::raw("hello-world"),
                Span::raw("  what it needs and where it comes from"),
            ];
            let line = columns(left, vec![(Span::raw("18.7 KiB"), 9)], w);
            line.spans
                .iter()
                .map(|s| s.content.to_string())
                .collect::<String>()
        };
        for w in 30..60 {
            let t = text(w);
            assert_eq!(unicode_width::UnicodeWidthStr::width(t.as_str()), w, "{t}");
            assert!(t.ends_with(" 18.7 KiB"), "{t}");
        }
        // Its gap from the name stays.
        assert!(text(40).contains("hello-world  what it…"), "{}", text(40));
    }

    #[test]
    fn a_long_note_ends_at_a_word() {
        let d = trek_core::fixture::loaded();
        let t = Theme::new(true, true);
        let mut app = App::new_with(trek_core::fixture::loaded(), t);
        let note = "couldn't get the list of nixpkgs: the connection was refused".to_string();
        app.stack.last_mut().unwrap().rows = vec![Row::Note(note)];
        let view = app.level().view.clone();
        let cx = RowCtx {
            t: &t,
            app: &app,
            d: &d,
            view: &view,
            w: 40,
            have: None,
            focus: None,
            max: Biggest::default(),
        };
        let line = row_line(&cx, 0).to_string();
        assert_eq!(line, "  couldn't get the list of nixpkgs: the…");
    }

    /// A note's mark keeps its colour, as the CLI paints it: a warning
    /// orange, all well green, the garbage path red. The words stay grey.
    #[test]
    fn a_notes_mark_keeps_its_meanings_colour() {
        let t = Theme::new(true, true);
        for (n, mark) in [
            ("▲ that release gets no more updates", t.warn),
            ("✓ that's the latest", t.live),
            (super::super::lists::GARBAGE, t.garbage),
        ] {
            let line = note_line(&t, n, 80);
            assert_eq!(line.to_string(), format!("  {n}"));
            assert_eq!(line.spans[1].style.fg, Some(mark), "{n}");
            assert_eq!(line.spans[2].style.fg, Some(t.muted), "{n}");
        }
        // A note with no mark, or one that only starts like one, is grey.
        for n in ["nothing here", "● something else"] {
            let line = note_line(&t, n, 80);
            assert!(
                line.spans.iter().all(|s| s.style.fg == Some(t.muted)),
                "{n}"
            );
        }
    }

    #[test]
    fn kept_by_never_cuts_a_kind() {
        use trek_core::roots::Category as C;
        let m = C::ProfileGenerations.bit() | C::BuildResults.bit() | C::RunningPrograms.bit();
        assert_eq!(kept_by(m, 30), "profiles + builds + running");
        assert_eq!(kept_by(m, 22), "profiles + builds +1");
        assert_eq!(kept_by(m, 12), "profiles +2");
    }
}
