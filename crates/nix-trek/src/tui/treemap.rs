//! The map: a set of store paths as boxes, the bigger the box the more
//! space. Drawn in half-rows, so a box can be any height; as many boxes
//! as the room allows, so a bigger terminal shows more detail.

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::Line;
use ratatui::widgets::{Clear, Paragraph};
use trek_core::format::{bytes, count, ellipsize, plural};
use trek_core::history::package;
use trek_core::load::Loaded;
use unicode_width::UnicodeWidthStr;

use super::theme::Theme;

/// Paths to draw together, under one heading.
#[derive(Debug, Clone, Default)]
pub struct Group {
    pub title: String,
    pub garbage: bool,
    pub bytes: u64,
    pub paths: usize,
    /// Of `bytes`, what two or more kinds of root keep: said after the
    /// size, as the CLI's status does ("kept 1.7 GiB (126 MiB shared)").
    pub shared: u64,
    /// Biggest first.
    top: Vec<u32>,
}

/// What to bring out on the map.
#[derive(Debug, Clone, Copy, Default)]
pub struct Highlight<'a> {
    /// One box, in the accent colour; with a label when it is too small to
    /// carry its own name and size.
    pub path: Option<u32>,
    /// These paths; the rest fade.
    pub set: Option<&'a [bool]>,
    /// The package `set` stands for, by name, and its paths.
    pub parts: Option<(&'a str, &'a [u32])>,
    /// These have been deleted: holes.
    pub gone: Option<&'a [bool]>,
}

pub fn group(d: &Loaded, title: &str, garbage: bool, paths: impl Iterator<Item = u32>) -> Group {
    let size = |p: u32| d.snapshot.nar_size[p as usize];
    let mut top: Vec<u32> = paths.collect();
    let bytes = top.iter().map(|&p| size(p)).sum();
    let n = top.len();
    top.sort_unstable_by_key(|&p| (std::cmp::Reverse(size(p)), p));
    Group {
        title: title.into(),
        garbage,
        bytes,
        paths: n,
        shared: 0,
        top,
    }
}

impl Group {
    /// Its paths, biggest first.
    pub fn biggest(&self) -> &[u32] {
        &self.top
    }
}

/// The whole store: what is garbage and what is kept.
pub fn whole_store(d: &Loaded) -> Vec<Group> {
    let all = || 0..d.snapshot.len() as u32;
    let garbage = |p: &u32| d.analysis.mask[*p as usize] == 0;
    let mut kept = group(d, "kept", false, all().filter(|p| !garbage(p)));
    // What the kept side counts that the space list calls shared.
    kept.shared = d.analysis.shared_bytes;
    let mut groups = vec![group(d, "garbage", true, all().filter(garbage)), kept];
    groups.sort_by_key(|g| std::cmp::Reverse(g.bytes));
    groups
}

/// A rectangle in columns and half-rows.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Box2 {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
}

/// Squarified layout: areas in proportion to `sizes` (biggest first),
/// keeping every box as close to square as it can.
fn squarify(sizes: &[f64], area: Box2) -> Vec<Box2> {
    let total: f64 = sizes.iter().sum();
    let mut out = Vec::with_capacity(sizes.len());
    if total <= 0.0 || area.w <= 0.0 || area.h <= 0.0 {
        return out;
    }
    let scale = area.w * area.h / total;
    let mut rest = area;
    let mut i = 0;
    while i < sizes.len() {
        let side = rest.w.min(rest.h).max(1e-9);
        // Add boxes to the strip while that keeps its worst one squarer.
        let worst = |sum: f64, max: f64, min: f64| {
            let s2 = side * side;
            (s2 * max / (sum * sum)).max(sum * sum / (s2 * min.max(1e-9)))
        };
        let first = sizes[i] * scale;
        let (mut sum, mut best, mut j) = (first, worst(first, first, first), i + 1);
        while j < sizes.len() {
            let next = sizes[j] * scale;
            let w = worst(sum + next, first, next);
            if w > best {
                break;
            }
            sum += next;
            best = w;
            j += 1;
        }
        let across = sum / side;
        let mut at = 0.0;
        for &s in &sizes[i..j] {
            let len = if sum > 0.0 { s * scale / across } else { 0.0 };
            out.push(if rest.w >= rest.h {
                Box2 {
                    x: rest.x,
                    y: rest.y + at,
                    w: across,
                    h: len,
                }
            } else {
                Box2 {
                    x: rest.x + at,
                    y: rest.y,
                    w: len,
                    h: across,
                }
            });
            at += len;
        }
        if rest.w >= rest.h {
            rest.x += across;
            rest.w = (rest.w - across).max(0.0);
        } else {
            rest.y += across;
            rest.h = (rest.h - across).max(0.0);
        }
        i = j;
    }
    out
}

/// The same, with boxes `wide` times wider than tall: words are, so more
/// of them fit their name than in squares.
fn squarify_wide(sizes: &[f64], area: Box2, wide: f64) -> Vec<Box2> {
    let narrow = Box2 {
        x: area.x / wide,
        w: area.w / wide,
        ..area
    };
    let mut out = squarify(sizes, narrow);
    for b in &mut out {
        b.x *= wide;
        b.w *= wide;
    }
    out
}

/// The arrangement that names the most: how many of `sizes` (biggest
/// first) get a box, and the boxes. All of them in `area`, or as many as
/// can be read in `short`, which leaves a line to say what isn't drawn.
/// `ok` says whether a box can be read. `(0, [])`: not even one can.
fn best_arrangement(
    sizes: &[f64],
    area: Box2,
    short: Box2,
    ok: impl Fn(usize, Box2) -> bool,
) -> (usize, Vec<Box2>) {
    let attempt = |n: usize| {
        let room = if n == sizes.len() { area } else { short };
        let sum: f64 = sizes[..n].iter().sum();
        // Too small for any text: no need to lay it out.
        if sum <= 0.0 || sizes[n - 1] * room.w * room.h < 12.0 * sum {
            return None;
        }
        [1.4, 1.9, 2.5, 3.3, 1.0].into_iter().find_map(|wide| {
            let boxes = squarify_wide(&sizes[..n], room, wide);
            // The smallest is the likeliest to fail.
            let all = boxes.len() == n && (0..n).rev().all(|i| ok(i, boxes[i]));
            all.then_some(boxes)
        })
    };
    // Down in growing steps to a count that works, then back up.
    let max = sizes.len().min((area.w * area.h / 12.0) as usize);
    let mut n = max;
    while n > 0 {
        if let Some(mut boxes) = attempt(n) {
            let mut best = n;
            for m in n + 1..(n + n / 8 + 3).min(max + 1) {
                if let Some(b) = attempt(m) {
                    (best, boxes) = (m, b);
                }
            }
            return (best, boxes);
        }
        n -= (n / 10).max(1);
    }
    (0, Vec::new())
}

/// Whole columns and half-rows, with a gap after each box.
#[derive(Debug, Clone, Copy)]
struct Cells {
    x0: usize,
    y0: usize,
    x1: usize,
    y1: usize,
}

fn cells(b: Box2) -> Cells {
    // Nudged, so one box's end and the next one's start, the same but for
    // float noise, never round apart and lose the gap.
    let r = |v: f64| (v + 1e-6).round().max(0.0) as usize;
    let (x0, y0) = (r(b.x), r(b.y));
    let (x1, y1) = (r(b.x + b.w), r(b.y + b.h));
    let gap = |a: usize, b: usize| b.saturating_sub(1).max(a);
    Cells {
        x0,
        y0,
        x1: gap(x0, x1),
        y1: gap(y0, y1),
    }
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum State {
    Kept,
    Shared,
    Garbage,
}

impl State {
    /// Without colour: what fills a box in this state, and its key in the
    /// legend and the help.
    pub(super) fn fill(self) -> &'static str {
        let [kept, shared, garbage] = crate::style::FILLS;
        match self {
            State::Kept => kept,
            State::Shared => shared,
            State::Garbage => garbage,
        }
    }
}

/// From strong (`0`) to faint (`1`): the theme's two shades of the state,
/// and between them in true colour; else one or the other.
fn shade(t: &Theme, s: State, k: f64) -> Color {
    let i = match s {
        State::Kept => 0,
        State::Shared => 2,
        State::Garbage => 4,
    };
    match (t.map[i], t.map[i + 1]) {
        (Color::Rgb(r, g, b), Color::Rgb(x, y, z)) => {
            let (r, g, b) = crate::tui::theme::mix((r, g, b), (x, y, z), k);
            Color::Rgb(r, g, b)
        }
        (strong, faint) => match k < 0.5 {
            true => strong,
            false => faint,
        },
    }
}

/// A box the cursor is not about: its own colour, most of the way to the
/// background; where that can't be worked out (no true colour, or the
/// terminal's own background), the selection's shade.
fn faded(t: &Theme, c: Color) -> (Color, Color) {
    match (c, t.background) {
        (Color::Rgb(..), Color::Rgb(..)) => (t.toward_background(c, 0.66), t.faded_ink),
        // The 256 have no shade between: the selection's grey.
        (Color::Indexed(_), _) => (t.select_bg, t.faded_ink),
        // A terminal's own colours can't be dimmed, and one grey for all
        // would lose the state: no fill, the words in the state's colour.
        _ => (Color::Reset, c),
    }
}

/// What a box is to the selection: in colour, its colours say it;
/// without colour, how it is drawn does.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Look {
    /// Neither lit nor faded: its fill.
    Plain,
    /// The box the cursor is on: reversed, as the selected row is.
    Lit,
    /// The box the selection is in, when it isn't its own: empty, its
    /// name reversed.
    Within,
    /// What the selection isn't about: dim.
    Faded,
}

struct Painted {
    at: Cells,
    color: Color,
    ink: Color,
    /// Without colour: what fills the box.
    fill: &'static str,
    look: Look,
    /// The store path it is; none for a box of many.
    path: Option<u32>,
    /// The name, and shorter ones for when it doesn't fit.
    names: Vec<String>,
    /// Its name is a count: never cut ("123 p…s" is no better than "123").
    whole: bool,
    size: String,
}

impl Painted {
    fn name(&self, w: usize) -> &str {
        let fits = self.names.iter().find(|n| n.width() <= w);
        fits.or(self.names.last()).map_or("", |s| s)
    }
}

/// The line under a group's boxes: what is too small to draw.
struct Strip {
    x0: usize,
    x1: usize,
    /// The row.
    y: usize,
    /// What it says, and shorter.
    texts: [String; 3],
    /// The highlighted path, when it is one of them: saying its size is
    /// its own files, and shorter.
    within: Option<[String; 2]>,
    /// The path it names that way, where a click on it goes.
    names: Option<u32>,
    /// The cursor is about other things.
    faded: bool,
}

impl Strip {
    fn draw(&self, t: &Theme, buf: &mut ratatui::buffer::Buffer, area: Rect) {
        let (x, y) = (area.x + self.x0 as u16, area.y + self.y as u16);
        let w = self.x1 - self.x0;
        let room = w.saturating_sub(2);
        let style = if !t.color {
            match self.faded {
                true => Style::new().add_modifier(Modifier::DIM),
                false => Style::new(),
            }
        } else {
            if self.faded {
                let (bg, fg) = faded(t, t.folded);
                Style::new().fg(fg).bg(bg)
            } else {
                Style::new().fg(t.folded_ink).bg(t.folded)
            }
        };
        buf.set_string(x, y, " ".repeat(w), style);
        // The one the cursor is on says more than the count.
        let mut at = 0;
        if let Some([long, short]) = &self.within {
            let p = if long.width() <= room { long } else { short };
            let p = format!(" {} ", ellipsize(p, room));
            let style = if t.color {
                Style::new().fg(t.on_accent).bg(t.accent)
            } else {
                style.add_modifier(Modifier::BOLD)
            };
            buf.set_stringn(x, y, &p, w, style);
            at = p.width() + 1;
        }
        let room = room.saturating_sub(at);
        if let Some(text) = self.texts.iter().find(|s| s.width() <= room) {
            buf.set_stringn(x + 1 + at as u16, y, text, room, style);
        }
    }
}

/// A path's name and shorter ones, for a box it may not fit.
fn names(full: &str) -> Vec<String> {
    let (name, _) = package(full);
    // The part it is stays with the version; the name alone, last.
    let mut v = vec![full.to_string(), super::home::label(full), name];
    // A long hash-like version is no use in a box.
    if full.width() > 26 {
        v.remove(0);
    }
    v
}

/// A name in a box `w` wide: whole, or what's in brackets at its end
/// gone ("nix-trek"), or losing its middle as names do ("python3…numpy");
/// none if that would leave too little to read.
fn in_box(name: &str, w: usize) -> Option<String> {
    match name.width() <= w {
        true => Some(name.to_string()),
        false => (w >= 6).then(|| trek_core::format::brief(name, w)),
    }
}

/// Whether a box has room for its size and enough of its name: all of it,
/// or eight letters. (All of it would hide a big thing with a long name
/// and leave a smaller one with a short name.)
fn readable(full: &str, size: &str, at: Cells) -> bool {
    let w = at.x1.saturating_sub(at.x0).saturating_sub(2);
    let rows = (at.y1 / 2).saturating_sub(at.y0.div_ceil(2));
    let short = names(full).iter().map(|n| n.width()).min().unwrap_or(0);
    let name = short <= w || w >= 9;
    name && (rows >= 2 && size.width() <= w || rows == 1 && short + 1 + size.width() <= w)
}

/// Where a group goes in its share of the map: its edges in cells, on
/// whole rows so a heading has a line to itself, and the space its boxes
/// have, with and without the line at the bottom that counts the rest.
#[derive(Clone, Copy)]
struct Spot {
    x0: usize,
    x1: usize,
    y0: usize,
    y1: usize,
    headed: bool,
    inner: Box2,
    short: Box2,
}

/// `b` of a map `w` by `h`; `many` groups share it, so each has a heading
/// where there's room.
fn spot(b: Box2, w: usize, h: usize, many: bool) -> Option<Spot> {
    let c = cells(b);
    let (x0, x1) = (c.x0, if b.x + b.w >= w as f64 - 0.5 { w } else { c.x1 });
    let (y0, y1) = (c.y0.div_ceil(2), c.y1.div_ceil(2).min(h));
    if x1 <= x0 || y1 <= y0 {
        return None;
    }
    let headed = many && y1 - y0 >= 3 && x1 - x0 >= 12;
    let top = y0 + usize::from(headed);
    let inner = Box2 {
        x: x0 as f64,
        y: (top * 2) as f64,
        // One past the edge: the last box in a row needs no gap.
        w: (x1 - x0) as f64 + 1.0,
        h: ((y1 - top) * 2) as f64 + 1.0,
    };
    let short = Box2 {
        h: ((y1 - top) * 2) as f64 - 2.0,
        ..inner
    };
    Some(Spot {
        x0,
        x1,
        y0,
        y1,
        headed,
        inner,
        short,
    })
}

impl Spot {
    /// A box, in cells, kept inside the group.
    fn place(&self, b: Box2) -> Cells {
        let mut at = cells(b);
        at.x1 = at.x1.min(self.x1);
        at.y1 = at.y1.min(self.y1 * 2);
        at
    }
}

/// As many of a group's biggest paths as can say what they are, to scale
/// with each other, and their boxes; one line at the bottom counts the
/// rest.
fn arrange(d: &Loaded, g: &Group, spot: &Spot) -> (usize, Vec<Box2>) {
    let size = |p: u32| d.snapshot.nar_size[p as usize];
    let sizes: Vec<f64> = g.top.iter().map(|&p| size(p) as f64).collect();
    best_arrangement(&sizes, spot.inner, spot.short, |i, b| {
        let p = g.top[i];
        readable(
            &trek_core::report::called(d, p),
            &bytes(size(p)),
            spot.place(b),
        )
    })
}

/// Draws the map; gives back where each box of a store path is, to be
/// clicked.
pub fn draw(
    f: &mut Frame,
    t: &Theme,
    d: &Loaded,
    area: Rect,
    groups: &[Group],
    hi: Highlight,
) -> Vec<(Rect, u32)> {
    let (w, h) = (area.width as usize, area.height as usize);
    if w < 4 || h < 1 {
        return Vec::new();
    }
    let groups: Vec<&Group> = groups.iter().filter(|g| g.bytes > 0).collect();
    // Nothing takes any room: said, not a blank box.
    if groups.is_empty() {
        let said = match d.snapshot.is_empty() {
            true => "the store is empty",
            false => "nothing to draw here: none of it takes any room",
        };
        let said = trek_core::format::cut_words(said, w);
        f.buffer_mut().set_string(area.x, area.y, said, t.muted());
        return Vec::new();
    }
    let sizes: Vec<f64> = groups.iter().map(|g| g.bytes as f64).collect();
    let whole = Box2 {
        x: 0.0,
        y: 0.0,
        w: w as f64,
        h: (h * 2) as f64,
    };
    let mut painted: Vec<Painted> = Vec::new();
    // The label for the highlighted path: its box, and the two lines.
    let mut callout: Option<(Cells, String, [String; 2])> = None;
    let mut strips: Vec<Strip> = Vec::new();
    let mut titles: Vec<(usize, usize, usize, &Group)> = Vec::new();
    // Each group's share of the map is what its boxes show: laid out by
    // their totals first, then again by the paths that got a box (or all
    // of it, where one box stands for everything), so a box is to scale
    // with every other on the map, not only with those of its group. The
    // headings and the bottom lines keep the totals.
    let many = groups.len() > 1;
    let mut shown = sizes.clone();
    // Whether a group got boxes of its own the first time: if not, its
    // share stays its total, so its boxes must show all of it, or one box
    // stands for everything.
    let mut named_any = vec![true; groups.len()];
    if many {
        for (i, (g, b)) in groups.iter().zip(squarify(&sizes, whole)).enumerate() {
            let Some(spot) = spot(b, w, h, many) else {
                continue;
            };
            let n = arrange(d, g, &spot).0;
            let named: u64 = g.top[..n]
                .iter()
                .map(|&p| d.snapshot.nar_size[p as usize])
                .sum();
            named_any[i] = named > 0;
            if named > 0 {
                shown[i] = named as f64;
            }
        }
    }
    for (i, (g, b)) in groups.iter().zip(squarify(&shown, whole)).enumerate() {
        let Some(spot) = spot(b, w, h, many) else {
            continue;
        };
        let Spot {
            x0,
            x1,
            y0,
            y1,
            headed,
            inner,
            ..
        } = spot;
        if headed {
            titles.push((x0, y0, x1 - x0, g));
        }
        let size = |p: u32| d.snapshot.nar_size[p as usize];
        let place = |b: Box2| spot.place(b);
        let (mut n, mut boxes) = arrange(d, g, &spot);
        if !named_any[i] && n < g.top.len() {
            (n, boxes) = (0, Vec::new());
        }
        let mut tiles: Vec<(u64, Option<u32>)> =
            g.top[..n].iter().map(|&p| (size(p), Some(p))).collect();
        let named: u64 = tiles.iter().map(|t| t.0).sum();
        if n == 0 {
            // Not even the biggest fits: one box for everything.
            tiles.push((g.bytes, None));
            boxes.push(inner);
        } else if n < g.top.len() {
            let within = hi.path.filter(|p| g.top[n..].contains(p));
            // A package of several paths, none with a box of its own: its
            // parts here are named together, as one path would be.
            let among: Vec<u32> = match hi.parts {
                Some((_, parts))
                    if within.is_none() && !parts.iter().any(|p| g.top[..n].contains(p)) =>
                {
                    parts
                        .iter()
                        .copied()
                        .filter(|p| g.top[n..].contains(p))
                        .collect()
                }
                _ => vec![],
            };
            let gone = |&p: &u32| hi.gone.is_some_and(|g| g[p as usize]);
            let rest = || g.top[n..].iter().filter(|p| !gone(p));
            let (mut left, mut left_bytes): (usize, u64) = match hi.gone {
                Some(_) => (rest().count(), rest().map(|&p| size(p)).sum()),
                None => (g.paths - n, g.bytes - named),
            };
            // The one highlighted is named on its own: not among the rest.
            for &p in within.iter().chain(&among) {
                left = left.saturating_sub(1);
                left_bytes = left_bytes.saturating_sub(size(p));
            }
            let named_here = |p: &u32| Some(*p) == within || among.contains(p);
            // A single one left is named, not counted.
            let only = match left {
                1 => rest().find(|p| !named_here(p)).copied(),
                _ => None,
            };
            // Its own files, which a list's "takes up" isn't: said
            // where it fits.
            let tag = |name: &str, b: u64| {
                let short = format!("⌕ {name}  {}", bytes(b));
                [format!("{short} {OWN}"), short]
            };
            let tag = match (within, hi.parts) {
                (Some(p), _) => Some(tag(&trek_core::report::called(d, p), size(p))),
                (None, Some((name, _))) if !among.is_empty() => {
                    Some(tag(name, among.iter().map(|&p| size(p)).sum()))
                }
                _ => None,
            };
            let within = within.or(among.first().copied());
            strips.push(Strip {
                x0,
                x1,
                y: y1 - 1,
                texts: match (left, only) {
                    (0, _) => [String::new(), String::new(), String::new()],
                    (1, Some(p)) => {
                        let name = trek_core::report::called(d, p);
                        let one = format!("{name}  {}", bytes(size(p)));
                        let more = match within {
                            Some(_) => "+ 1 more",
                            None => "+ 1 smaller",
                        };
                        // Narrow, its size says more than a count.
                        let size = bytes(size(p));
                        [one, format!("{more} · {size}"), format!("+ {size}")]
                    }
                    _ => {
                        let n = count(left as u64);
                        let left = bytes(left_bytes);
                        let more = match within {
                            Some(_) => "more",
                            None => "smaller",
                        };
                        // Each count says what it counts, never a bare
                        // "+ 89 · 4 MiB".
                        [
                            format!("+ {n} {more} · {left}"),
                            format!("+ {n} {more}"),
                            format!("+ {left}"),
                        ]
                    }
                },
                names: within.filter(|_| tag.is_some()),
                within: tag,
                faded: hi
                    .set
                    .is_some_and(|set| !g.top[n..].iter().any(|&p| set[p as usize])),
            });
        }
        let rest_lit = hi
            .set
            .is_some_and(|set| g.top[n..].iter().any(|&p| set[p as usize]));
        let biggest = tiles.first().map_or(1, |t| t.0).max(1) as f64;
        for ((b, p), at) in tiles.iter().zip(boxes) {
            let at = place(at);
            // The highlighted path: here, or among the small ones here?
            let within = match (*p, hi.path) {
                (None, Some(want)) => g.top[n..].contains(&want),
                _ => false,
            };
            if p.is_some_and(|p| hi.gone.is_some_and(|g| g[p as usize])) {
                continue;
            }
            let is = p.is_some() && *p == hi.path;
            if let (true, Some(want)) = (is || within, hi.path) {
                let name = d.snapshot.display_name(want);
                let (w, rows) = (
                    at.x1.saturating_sub(at.x0 + 2),
                    (at.y1 / 2).saturating_sub(at.y0.div_ceil(2)),
                );
                let line = bytes(size(want));
                // Labelled already: one of the names a box goes by fits
                // whole, with its size.
                let fits = |n: &String| {
                    w >= n.width() && rows >= 2 || w > n.width() + line.width() && rows >= 1
                };
                let carries = names(&trek_core::report::called(d, want)).iter().any(fits);
                if within {
                    let k = count((g.paths - n) as u64);
                    let one = format!(", one of {k} paths");
                    callout = Some((
                        at,
                        name.into(),
                        [format!("{line} {OWN}{one}"), format!("{line}{one}")],
                    ));
                } else if !carries {
                    callout = Some((at, name.into(), [format!("{line} {OWN}"), line]));
                }
            }
            // Too thin for a gap: left out, or it would run into the next.
            if at.x1.saturating_sub(at.x0) < 1 || at.y1.saturating_sub(at.y0) < 1 {
                continue;
            }
            let state = match p.map(|p| d.analysis.mask[p as usize]) {
                None if g.garbage => State::Garbage,
                None => State::Kept,
                Some(0) => State::Garbage,
                Some(m) if m.count_ones() > 1 => State::Shared,
                Some(_) => State::Kept,
            };
            let k = 1.0 - (*b as f64 / biggest).sqrt();
            let mut color = match p {
                Some(_) => shade(t, state, k),
                None => shade(t, state, 0.5),
            };
            let mut ink = t.ink;
            let mut look = Look::Plain;
            if is {
                (color, ink, look) = (t.accent, t.on_accent, Look::Lit);
            } else if within {
                // Not its own box, but the one it is in.
                (color, look) = (t.within, Look::Within);
            } else if let Some(set) = hi.set
                && !p.map_or(rest_lit, |p| set[p as usize])
            {
                (color, ink) = faded(t, color);
                look = Look::Faded;
            }
            painted.push(Painted {
                at,
                color,
                ink,
                fill: state.fill(),
                look,
                path: *p,
                names: match p {
                    Some(p) => names(&trek_core::report::called(d, *p)),
                    // "123 paths" whole or not at all: a bare "123" says
                    // nothing of what it counts.
                    None => vec![plural(g.paths as u64, "path", "paths")],
                },
                whole: p.is_none(),
                size: bytes(*b),
            });
        }
    }

    // Half-rows to characters.
    let mut px: Vec<Option<usize>> = vec![None; w * h * 2];
    for (i, p) in painted.iter().enumerate() {
        for y in p.at.y0..p.at.y1.min(h * 2) {
            for x in p.at.x0..p.at.x1.min(w) {
                px[y * w + x] = Some(i);
            }
        }
    }
    let buf = f.buffer_mut();
    for y in 0..h {
        for x in 0..w {
            let cell = &mut buf[(area.x + x as u16, area.y + y as u16)];
            let (a, b) = (px[y * 2 * w + x], px[(y * 2 + 1) * w + x]);
            let col = |i: usize| painted[i].color;
            if !t.color {
                match a.map(|i| (&painted[i], painted[i].look)) {
                    Some((_, Look::Lit)) => {
                        cell.set_symbol(" ").modifier.insert(Modifier::REVERSED);
                    }
                    Some((p, Look::Faded)) => {
                        cell.set_symbol(p.fill).modifier.insert(Modifier::DIM);
                    }
                    Some((p, Look::Plain)) => {
                        cell.set_symbol(p.fill);
                    }
                    Some((_, Look::Within)) | None => {
                        cell.set_symbol(" ");
                    }
                }
                continue;
            }
            // A box with no fill (the terminal's own colours, faded, which
            // can't be dimmed) is a light texture in its state's colour,
            // so it keeps its shape; half a block in the terminal's text
            // colour would be a bar across it.
            let filled = |p: Option<usize>| p.filter(|&i| painted[i].color != Color::Reset);
            if let Some(i) = a.or(b).filter(|&i| painted[i].color == Color::Reset) {
                cell.set_symbol("░").set_fg(painted[i].ink);
                continue;
            }
            match (filled(a), filled(b)) {
                (Some(i), Some(j)) if col(i) == col(j) => {
                    cell.set_symbol(" ").set_bg(col(i));
                }
                (Some(i), Some(j)) => {
                    cell.set_symbol("▀").set_fg(col(i)).set_bg(col(j));
                }
                (Some(i), None) => {
                    cell.set_symbol("▀").set_fg(col(i));
                }
                (None, Some(j)) => {
                    cell.set_symbol("▄").set_fg(col(j));
                }
                (None, None) => {
                    cell.set_symbol(" ");
                }
            }
        }
    }
    for p in &painted {
        // Text goes on rows the box fills completely.
        let (top, bottom) = (p.at.y0.div_ceil(2), (p.at.y1 / 2).min(h));
        let width = p.at.x1.saturating_sub(p.at.x0).saturating_sub(2);
        let rows = bottom.saturating_sub(top);
        if rows == 0 || width < 4 {
            continue;
        }
        let style = if t.color {
            Style::new().fg(p.ink).bg(p.color)
        } else {
            match p.look {
                Look::Lit | Look::Within => Style::new().add_modifier(Modifier::REVERSED),
                Look::Faded => Style::new().add_modifier(Modifier::DIM),
                Look::Plain => Style::new(),
            }
        };
        let x = area.x + p.at.x0 as u16 + 1;
        let mut put = |row: usize, s: &str, style: Style| {
            buf.set_stringn(x, area.y + (top + row) as u16, s, width, style);
        };
        // Cut short, but never to something unreadable.
        let name = if rows == 1 {
            p.name(width.saturating_sub(p.size.width() + 1))
        } else {
            p.name(width)
        };
        let name = match p.whole {
            true => (name.width() <= width).then(|| name.to_string()),
            false => in_box(name, width),
        };
        let Some(name) = name else {
            continue;
        };
        let one = format!("{name} {}", p.size);
        if rows == 1 || (rows < 3 && one.width() <= width) {
            put(0, if one.width() <= width { &one } else { &name }, style);
        } else {
            // A little air above the name when the box is tall.
            let first = usize::from(rows >= 5);
            put(first, &name, style.add_modifier(Modifier::BOLD));
            if p.size.width() <= width {
                put(first + 1, &p.size, style);
            }
        }
    }
    let mut strip_hits = Vec::new();
    for s in strips {
        s.draw(t, buf, area);
        if let Some(p) = s.names {
            let at = Rect::new(
                area.x + s.x0 as u16,
                area.y + s.y as u16,
                (s.x1 - s.x0) as u16,
                1,
            );
            strip_hits.push((at.intersection(area), p));
        }
    }
    let style = |g: &Group| {
        let style = if g.garbage { t.garbage() } else { t.live() };
        style.add_modifier(Modifier::BOLD)
    };
    // A side with no heading of its own (too narrow for one, or no room
    // to be drawn at all) is named at the end of another's.
    let mut unheaded: Vec<&Group> = groups
        .iter()
        .filter(|g| !titles.iter().any(|t| std::ptr::eq(t.3, **g)))
        .copied()
        .collect();
    // "kept 1.7 GiB (126 MiB shared)", as the CLI's status says it; the
    // shared part in its colour. Shorter: without what's shared, then the
    // title alone; all of a number, or none.
    let headings = |g: &Group| -> Vec<Vec<(String, Style)>> {
        let sized = format!("{} {}", g.title, bytes(g.bytes));
        let mut v = vec![];
        if g.shared > 0 {
            v.push(vec![
                (format!("{sized} "), style(g)),
                (
                    format!("({} shared)", bytes(g.shared)),
                    t.shared().add_modifier(Modifier::BOLD),
                ),
            ]);
        }
        v.push(vec![(sized, style(g))]);
        v.push(vec![(g.title.clone(), style(g))]);
        v
    };
    let wide = |h: &[(String, Style)]| h.iter().map(|p| p.0.width()).sum::<usize>();
    let put = |buf: &mut ratatui::buffer::Buffer, x: usize, y: usize, h: &[(String, Style)]| {
        let mut x = area.x + x as u16;
        for (s, style) in h {
            buf.set_string(x, area.y + y as u16, s, *style);
            x += s.width() as u16;
        }
    };
    for (x, y, width, g) in titles {
        let all = headings(g);
        let h = all
            .iter()
            .find(|h| wide(h) <= width)
            .unwrap_or(&all[all.len() - 1]);
        let used = wide(h);
        match used <= width {
            true => put(buf, x, y, h),
            false => {
                buf.set_stringn(area.x + x as u16, area.y + y as u16, &h[0].0, width, h[0].1);
            }
        }
        unheaded.retain(|o| {
            // With its size, or not at all.
            let all = headings(o);
            let said = all[..all.len() - 1]
                .iter()
                .find(|h| used + 2 + wide(h) <= width);
            if let Some(h) = said {
                put(buf, x + width - wide(h), y, h);
            }
            said.is_none()
        });
    }
    let label_at = callout.and_then(|(at, name, size)| label(f, t, area, at, &name, &size));
    // Half-rows to whole ones: a box is clicked where any of it is.
    let at = |c: &Cells| Rect {
        x: area.x + c.x0 as u16,
        y: area.y + (c.y0 / 2) as u16,
        width: c.x1.saturating_sub(c.x0) as u16,
        height: (c.y1.div_ceil(2)).saturating_sub(c.y0 / 2) as u16,
    };
    let mut hits: Vec<(Rect, u32)> = (painted.iter())
        .filter_map(|p| Some((at(&p.at).intersection(area), p.path?)))
        .collect();
    // A strip naming the highlighted path goes to it; the label names it
    // over boxes of others: last, so a click on it is on what it names.
    hits.extend(strip_hits);
    if let (Some(spot), Some(p)) = (label_at, hi.path) {
        hits.push((spot, p));
    }
    hits
}

/// What a box's size is: the path's own files, not what it needs too.
const OWN: &str = "its own files";

/// The highlighted path's name and size, on top of the map and next to its
/// box, so nothing has to move or grow. The lens says the label's size
/// means nothing. The size says it is its own files where that fits.
/// Where it drew the label, if it had room for one.
fn label(
    f: &mut Frame,
    t: &Theme,
    area: Rect,
    at: Cells,
    name: &str,
    size: &[String; 2],
) -> Option<Rect> {
    let name = format!("⌕ {name}");
    let room = area.width.saturating_sub(4) as usize;
    let [long, short] = size.clone().map(|s| format!("  {s}"));
    let size = if long.width() <= room { long } else { short };
    let (name, size) = (ellipsize(&name, room), ellipsize(&size, room));
    let w = (name.width().max(size.width()) + 4) as u16;
    let h = 4;
    if area.height < h || area.width < w {
        return None;
    }
    // Below its box, else above, else beside; never off the map.
    let (top, bottom) = ((at.y0 / 2) as u16, at.y1.div_ceil(2) as u16);
    let x = (at.x0 as u16).min(area.width - w);
    let (x, y) = if bottom + h <= area.height {
        (x, bottom)
    } else if top >= h {
        (x, top - h)
    } else if at.x1 as u16 + 1 + w <= area.width {
        (at.x1 as u16 + 1, top.min(area.height - h))
    } else {
        (
            (at.x0 as u16).saturating_sub(w + 1),
            top.min(area.height - h),
        )
    };
    let spot = Rect::new(area.x + x, area.y + y, w, h);
    f.render_widget(Clear, spot);
    let lines = vec![
        Line::styled(name, t.accent()),
        Line::styled(size, t.heading()),
    ];
    let frame = super::ui::block(t, Line::default()).border_style(t.accent());
    f.render_widget(Paragraph::new(lines).block(frame), spot);
    Some(spot)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_arrangement_leaves_nothing_unreadable() {
        let area = Box2 {
            x: 0.0,
            y: 0.0,
            w: 130.0,
            h: 32.0,
        };
        let sizes: Vec<f64> = (1..200).map(|i| 1000.0 / i as f64).collect();
        let short = Box2 { h: 29.0, ..area };
        let ok = |_: usize, b: Box2| b.w >= 12.0 && b.h >= 5.0;
        let (n, boxes) = best_arrangement(&sizes, area, short, ok);
        assert!(n >= 10 && n < sizes.len(), "{n} named");
        assert_eq!(boxes.len(), n);
        assert!(boxes.iter().all(|&b| ok(0, b)));
        // To scale with each other, above the line for the rest.
        let scale = short.w * short.h / sizes[..n].iter().sum::<f64>();
        for (b, s) in boxes.iter().zip(&sizes) {
            assert!((b.w * b.h - s * scale).abs() < 1e-6, "{b:?}");
            assert!(b.y + b.h <= short.h + 1e-6, "{b:?}");
        }
        // All of them fit: no line, the whole area.
        let (n, boxes) = best_arrangement(&sizes[..4], area, short, ok);
        assert_eq!(n, 4);
        let used: f64 = boxes.iter().map(|b| b.w * b.h).sum();
        assert!((used - area.w * area.h).abs() < 1e-6);
    }

    #[test]
    fn a_name_too_long_for_its_box_loses_its_middle() {
        assert_eq!(in_box("firefox", 8).as_deref(), Some("firefox"));
        assert_eq!(
            in_box("python3.13-numpy", 12).as_deref(),
            Some("python…numpy")
        );
        // Wide letters count as two, and never run past the box.
        let cut = in_box("日本語のなまえ", 8).unwrap();
        assert!(cut.width() <= 8, "{cut}");
        assert_eq!(in_box("python3.13-numpy", 5), None);
        assert_eq!(in_box("nix-trek (source)", 11).as_deref(), Some("nix-trek"));
    }

    #[test]
    fn boxes_fill_the_area_in_proportion() {
        let area = Box2 {
            x: 3.0,
            y: 5.0,
            w: 120.0,
            h: 40.0,
        };
        let sizes = [50.0, 20.0, 10.0, 10.0, 5.0, 3.0, 1.0, 1.0];
        let out = squarify(&sizes, area);
        assert_eq!(out.len(), sizes.len());
        for (b, s) in out.iter().zip(sizes) {
            assert!((b.w * b.h - s * 48.0).abs() < 1e-6, "{b:?}");
            assert!(b.x >= 3.0 - 1e-9 && b.x + b.w <= 123.0 + 1e-6);
            assert!(b.y >= 5.0 - 1e-9 && b.y + b.h <= 45.0 + 1e-6);
            let ratio = (b.w / b.h).max(b.h / b.w);
            assert!(ratio < 5.0, "too thin: {b:?}");
        }
    }

    #[test]
    fn a_side_too_small_for_a_heading_is_named_on_the_others() {
        use ratatui::Terminal;
        use ratatui::backend::TestBackend;
        let d = trek_core::fixture::loaded();
        let s = &d.snapshot;
        let named = |n: &str| (0..s.len() as u32).find(|&p| s.base_name(p).ends_with(n));
        let groups = vec![
            group(
                &d,
                "garbage",
                true,
                [named("firefox-145.0").unwrap()].into_iter(),
            ),
            group(
                &d,
                "kept",
                false,
                [named("cowsay-3.8.4").unwrap()].into_iter(),
            ),
        ];
        let t = Theme::new(true, true);
        let mut term = Terminal::new(TestBackend::new(56, 6)).unwrap();
        let hi = Highlight {
            parts: None,
            path: None,
            set: None,
            gone: None,
        };
        term.draw(|f| {
            draw(f, &t, &d, f.area(), &groups, hi);
        })
        .unwrap();
        let buf = term.backend().buffer();
        let text: String = buf.content.iter().map(|c| c.symbol()).collect();
        assert!(text.contains("kept 117 KiB"), "{text}");
    }

    /// The whole store's kept side says what of it is shared, as the
    /// CLI's status does and as the space list beside it splits it.
    #[test]
    fn the_kept_heading_says_what_of_it_is_shared() {
        use ratatui::Terminal;
        use ratatui::backend::TestBackend;
        let d = trek_core::fixture::loaded();
        let shared = d.analysis.shared_bytes;
        assert!(shared > 0);
        let groups = whole_store(&d);
        let kept = groups.iter().find(|g| !g.garbage).unwrap();
        let want = format!("kept {} ({} shared)", bytes(kept.bytes), bytes(shared));
        let t = Theme::new(true, true);
        let mut term = Terminal::new(TestBackend::new(100, 20)).unwrap();
        let hi = Highlight::default();
        term.draw(|f| {
            draw(f, &t, &d, f.area(), &groups, hi);
        })
        .unwrap();
        let buf = term.backend().buffer();
        let text: String = buf.content.iter().map(|c| c.symbol()).collect();
        assert!(text.contains(&want), "{want}\n{text}");
    }

    /// A box's colour, at any shade, is the hue of its state in the legend
    /// above the map (and every list): green kept, amber shared, red
    /// garbage. In a 256-colour terminal too, where a shade is the nearest
    /// of the palette and could drift to another hue.
    #[test]
    fn every_shade_keeps_its_legends_hue() {
        // The xterm palette's colour cube, and the theme's few greys.
        let rgb = |c: Color| match c {
            Color::Rgb(r, g, b) => (r, g, b),
            Color::Indexed(i @ 16..=231) => {
                let i = i - 16;
                let v = |n: u8| if n == 0 { 0 } else { 55 + 40 * n };
                (v(i / 36), v(i / 6 % 6), v(i % 6))
            }
            c => panic!("{c:?}"),
        };
        let hue = |c: Color| {
            let (r, g, b) = rgb(c);
            let (r, g, b) = (r as f64, g as f64, b as f64);
            let (max, min) = (r.max(g).max(b), r.min(g).min(b));
            let d = (max - min).max(1.0);
            let h = match () {
                _ if max == r => (g - b) / d,
                _ if max == g => 2.0 + (b - r) / d,
                _ => 4.0 + (r - g) / d,
            };
            (h * 60.0).rem_euclid(360.0)
        };
        let apart = |a: f64, b: f64| (a - b).abs().min(360.0 - (a - b).abs());
        for truecolor in [true, false] {
            let t = Theme::new(true, truecolor);
            let legend = [
                (State::Kept, t.live),
                (State::Shared, t.shared),
                (State::Garbage, t.garbage),
            ];
            for (state, colour) in legend {
                for k in [0.0, 0.5, 1.0] {
                    let h = hue(shade(&t, state, k));
                    let nearest = legend
                        .iter()
                        .min_by(|a, b| apart(h, hue(a.1)).total_cmp(&apart(h, hue(b.1))))
                        .unwrap();
                    assert!(nearest.1 == colour, "{truecolor} {k}: {h} {colour:?}");
                }
            }
        }
    }

    /// Kept reads green at every shade in 256 colours too, not teal: more
    /// green in it than blue (index 23, with as much of each, reads as
    /// teal).
    #[test]
    fn kept_is_green_in_256_colours() {
        let t = Theme::new(true, false);
        for k in [0.0, 1.0] {
            let Color::Indexed(i @ 16..=231) = shade(&t, State::Kept, k) else {
                panic!("{k}");
            };
            let (r, g, b) = ((i - 16) / 36, (i - 16) / 6 % 6, (i - 16) % 6);
            assert!(g > b && g > r, "{k}: {i}");
        }
    }

    #[test]
    fn names_can_be_read_on_the_strongest_shared_box() {
        // WCAG's contrast, against the names' white (255: 238,238,238).
        let lum = |c: Color| {
            let Color::Rgb(r, g, b) = c else { panic!() };
            let ch = |v: u8| {
                let v = v as f64 / 255.0;
                if v <= 0.03928 {
                    v / 12.92
                } else {
                    ((v + 0.055) / 1.055).powf(2.4)
                }
            };
            0.2126 * ch(r) + 0.7152 * ch(g) + 0.0722 * ch(b)
        };
        let ink = lum(Color::Rgb(238, 238, 238));
        let t = Theme::new(true, true);
        // White names on the lightest shared shade, the brightest box on
        // the map, must stay readable.
        let ratio = (ink + 0.05) / (lum(shade(&t, State::Shared, 0.0)) + 0.05);
        assert!(ratio >= 4.3, "{ratio}");
    }

    #[test]
    fn without_colour_the_lit_box_is_reversed() {
        use ratatui::Terminal;
        use ratatui::backend::TestBackend;
        let d = trek_core::fixture::loaded();
        let s = &d.snapshot;
        let named = |n: &str| (0..s.len() as u32).find(|&p| s.base_name(p).ends_with(n));
        let (ff, cow) = (
            named("firefox-146.0").unwrap(),
            named("cowsay-3.8.4").unwrap(),
        );
        let groups = vec![group(&d, "kept", false, [ff, cow].into_iter())];
        let t = Theme::new(false, false);
        let mut term = Terminal::new(TestBackend::new(60, 12)).unwrap();
        let hi = Highlight {
            path: Some(ff),
            ..Highlight::default()
        };
        term.draw(|f| {
            draw(f, &t, &d, f.area(), &groups, hi);
        })
        .unwrap();
        let buf = term.backend().buffer();
        let reversed = |c: &ratatui::buffer::Cell| c.modifier.contains(Modifier::REVERSED);
        let lit: Vec<_> = buf.content.iter().filter(|c| reversed(c)).collect();
        assert!(lit.len() > 10, "{buf:?}");
        // Its name too, so it can be read.
        let text: String = lit.iter().map(|c| c.symbol()).collect();
        assert!(text.contains("firefox"), "{text}");
    }

    /// A store of 600 paths, `busy-0` to `busy-599`, as two sides: garbage
    /// from `busy-0` and kept from `busy-300`. Each is its first path's
    /// size and then `n` paths of `each`.
    fn two_sides(garbage: (u64, usize, u64), kept: (u64, usize, u64)) -> (Loaded, Vec<Group>) {
        let mut d = trek_core::fixture::with_a_busy_nix();
        let s = &d.snapshot;
        let busy = |i: usize| {
            let name = format!("-busy-{i}");
            (0..s.len() as u32).find(|&p| s.base_name(p).ends_with(&name))
        };
        let ids: Vec<u32> = (0..600).map(|i| busy(i).unwrap()).collect();
        let mut side = |from: usize, (first, n, each): (u64, usize, u64)| {
            let paths = &ids[from..=from + n];
            for (i, &p) in paths.iter().enumerate() {
                d.snapshot.nar_size[p as usize] = if i == 0 { first } else { each };
            }
            paths.to_vec()
        };
        let (g, k) = (side(0, garbage), side(300, kept));
        let groups = vec![
            group(&d, "garbage", true, g.into_iter()),
            group(&d, "kept", false, k.into_iter()),
        ];
        (d, groups)
    }

    /// The map without colour, row by row.
    fn drawn(d: &Loaded, groups: &[Group], w: u16, h: u16) -> Vec<Vec<String>> {
        use ratatui::Terminal;
        use ratatui::backend::TestBackend;
        let t = Theme::new(false, false);
        let mut term = Terminal::new(TestBackend::new(w, h)).unwrap();
        term.draw(|f| {
            draw(f, &t, d, f.area(), groups, Highlight::default());
        })
        .unwrap();
        let buf = term.backend().buffer();
        let cell = |x, y| buf[(x, y)].symbol().to_string();
        (0..h)
            .map(|y| (0..w).map(|x| cell(x, y)).collect())
            .collect()
    }

    /// For each side, side by side under headings on the first row: the
    /// cells its boxes cover for each byte they show. A side's boxes show
    /// its total less the line at its bottom ("+ 12 …"), which counts paths
    /// of `smaller[i]` each.
    fn cells_per_byte(rows: &[Vec<String>], groups: &[Group], smaller: [u64; 2]) -> [f64; 2] {
        let line = |r: &[String]| r.concat();
        let top = line(&rows[0]);
        assert!(top.starts_with("garbage"), "{top}");
        let kept = top.find("kept").expect(&top);
        let kept = top[..kept].chars().count();
        let mut out = [0.0; 2];
        for (i, cols) in [0..kept, kept..rows[0].len()].into_iter().enumerate() {
            let mut cells = 0;
            let mut left = 0;
            for row in &rows[1..] {
                let part = line(&row[cols.clone()]);
                if let Some(more) = part.trim().strip_prefix("+ ") {
                    let n = more.split(' ').next().unwrap().replace(',', "");
                    left = n.parse::<u64>().unwrap();
                    continue;
                }
                cells += row[cols.clone()].iter().filter(|c| *c != " ").count();
            }
            out[i] = cells as f64 / (groups[i].bytes - left * smaller[i]) as f64;
        }
        out
    }

    fn assert_to_scale(rows: &[Vec<String>], groups: &[Group], smaller: [u64; 2]) {
        let [g, k] = cells_per_byte(rows, groups, smaller);
        let map: Vec<String> = rows.iter().map(|r| r.concat()).collect();
        let map = map.join("\n");
        assert!(
            g / k < 1.3 && k / g < 1.3,
            "{g:e} and {k:e} cells a byte:\n{map}"
        );
    }

    #[test]
    fn a_box_is_to_scale_with_the_other_sides_boxes() {
        // Garbage is mostly small paths the map only counts; kept is one.
        let (d, groups) = two_sides((40_000_000, 200, 1_000_000), (30_000_000, 0, 0));
        let rows = drawn(&d, &groups, 100, 20);
        assert_to_scale(&rows, &groups, [1_000_000, 0]);
    }

    #[test]
    fn a_side_that_is_one_box_keeps_its_share() {
        // Kept is too narrow to name anything until the sides are laid
        // out by what they show; it stays one box for all of it.
        let (d, groups) = two_sides((40_000_000, 200, 1_000_000), (10_000_000, 20, 1_000_000));
        let rows = drawn(&d, &groups, 60, 16);
        assert_to_scale(&rows, &groups, [1_000_000, 1_000_000]);
        let map: String = rows.iter().map(|r| r.concat()).collect();
        assert!(map.contains("21 paths"), "{map}");
    }

    #[test]
    fn a_side_named_whole_on_the_second_layout_keeps_its_name() {
        // Kept is too narrow for its one path's name until the sides are
        // laid out by what they show; then its box is all of it.
        let (d, groups) = two_sides((40_000_000, 200, 1_000_000), (30_000_000, 0, 0));
        let rows = drawn(&d, &groups, 60, 16);
        assert_to_scale(&rows, &groups, [1_000_000, 0]);
        let map: String = rows.iter().map(|r| r.concat()).collect();
        assert!(map.contains("busy-300"), "{map}");
    }

    #[test]
    fn a_package_of_several_small_paths_is_named_on_the_strip() {
        use ratatui::Terminal;
        use ratatui::backend::TestBackend;
        // Two of garbage's 1 MB paths, too small for boxes: one package
        // (bind, as host and man), named as one path would be.
        let (d, groups) = two_sides((40_000_000, 200, 1_000_000), (30_000_000, 0, 0));
        let s = &d.snapshot;
        let busy = |i: usize| {
            let name = format!("-busy-{i}");
            (0..s.len() as u32)
                .find(|&p| s.base_name(p).ends_with(&name))
                .unwrap()
        };
        let parts = [busy(150), busy(151)];
        let t = Theme::new(false, false);
        let mut term = Terminal::new(TestBackend::new(100, 20)).unwrap();
        let hi = Highlight {
            parts: Some(("bind 9.20.23", &parts)),
            ..Highlight::default()
        };
        term.draw(|f| {
            draw(f, &t, &d, f.area(), &groups, hi);
        })
        .unwrap();
        let buf = term.backend().buffer();
        let text: String = buf.content.iter().map(|c| c.symbol()).collect();
        assert!(
            text.contains("⌕ bind 9.20.23  1.9 MiB its own files"),
            "{text}"
        );
        // Not among the rest any more.
        assert!(text.contains("+ 198 more"), "{text}");
    }

    /// The label says where it drew itself: the map puts that place last
    /// among its boxes', so a click on it goes to the path it names, not a
    /// box it's drawn over.
    #[test]
    fn the_label_says_where_it_is() {
        use ratatui::{Terminal, backend::TestBackend};
        let t = Theme::new(true, true);
        let mut term = Terminal::new(TestBackend::new(40, 20)).unwrap();
        let at = Cells {
            x0: 4,
            y0: 6,
            x1: 10,
            y1: 8,
        };
        let size = ["3.8 MiB its own files".to_string(), "3.8 MiB".to_string()];
        let mut spot = None;
        term.draw(|f| {
            spot = label(f, &t, f.area(), at, "firefox-146.0", &size);
        })
        .unwrap();
        let spot = spot.expect("room for it");
        let buf = term.backend().buffer();
        let inside: String = (spot.top()..spot.bottom())
            .flat_map(|y| (spot.left()..spot.right()).map(move |x| (x, y)))
            .map(|(x, y)| buf[(x, y)].symbol().to_string())
            .collect();
        assert!(inside.contains("⌕ firefox"), "{inside}");
        // Nothing of it outside the place it says.
        let outside = (0..20u16).flat_map(|y| (0..40u16).map(move |x| (x, y)));
        let stray = outside
            .filter(|&(x, y)| !spot.contains(ratatui::layout::Position::new(x, y)))
            .any(|(x, y)| buf[(x, y)].symbol() == "⌕");
        assert!(!stray);
    }

    /// A bare number in a box: a count with nothing to say what of.
    fn bare_numbers(rows: &[Vec<String>]) -> Vec<String> {
        let map: Vec<String> = rows.iter().map(|r| r.concat()).collect();
        map.iter()
            .flat_map(|l| l.split(['▓', '▒', '░', '│']))
            .map(str::trim)
            .filter(|s| !s.is_empty() && s.chars().all(|c| c.is_ascii_digit() || c == ','))
            .map(String::from)
            .collect()
    }

    #[test]
    fn a_narrow_side_never_shows_a_bare_count() {
        // Kept, narrow: too narrow for "123 paths", it mustn't say "123".
        for (w, h) in [(60, 16), (80, 24), (100, 30), (137, 41)] {
            for kept in [(2_000_000, 122, 300_000), (1_000_000, 88, 400_000)] {
                let (d, groups) = two_sides((900_000_000, 200, 1_000_000), kept);
                let rows = drawn(&d, &groups, w, h);
                let map: Vec<String> = rows.iter().map(|r| r.concat()).collect();
                let mut bare = bare_numbers(&rows);
                // "+ 89 · 4 MiB": 89 what?
                for l in &map {
                    for (at, _) in l.match_indices("+ ") {
                        let n: String = l[at + 2..]
                            .chars()
                            .take_while(|c| c.is_ascii_digit() || *c == ',')
                            .collect();
                        if !n.is_empty() && l[at + 2 + n.len()..].starts_with(" ·") {
                            bare.push(l.clone());
                        }
                    }
                }
                assert!(bare.is_empty(), "{bare:?} at {w}x{h}:\n{}", map.join("\n"));
            }
        }
    }

    #[test]
    fn one_path_drawn_as_one_box_is_one_thing() {
        let (d, groups) = two_sides((170_000_000, 0, 0), (30_000_000, 0, 0));
        let map: String = drawn(&d, &groups, 60, 8).concat().concat();
        assert!(map.contains("▓1 path▓"), "{map}");
    }

    /// A box the cursor doesn't light keeps its state in every theme: in
    /// the terminal's own colours, which can't be dimmed, as its words.
    #[test]
    fn a_faded_box_keeps_its_state() {
        use crate::tui::theme::Palette;
        let t = Theme::of(&Palette::built_in("terminal").unwrap(), true, true);
        let states = [t.map[0], t.map[2], t.map[4]];
        let inks: Vec<Color> = states.iter().map(|&c| faded(&t, c).1).collect();
        assert_eq!(inks, [Color::Green, Color::Yellow, Color::Red]);
        let t = Theme::of(&Palette::built_in("classic").unwrap(), true, true);
        let fills: Vec<Color> = [t.map[0], t.map[2], t.map[4]]
            .iter()
            .map(|&c| faded(&t, c).0)
            .collect();
        assert!(fills[0] != fills[1] && fills[1] != fills[2], "{fills:?}");
    }
}
