//! The app's marks and their colours, checked as drawn: docs/design/design.md's
//! "Visual language" says the shape is what a thing is, the colour its
//! state, so one thing has one colour wherever a page names it.

use super::app::{self, App, Tab, View};
use super::theme::Theme;
use super::*;
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::style::Color;
use std::collections::BTreeMap;

/// The shapes that say what a thing is, and the mark that asks for your
/// attention.
const SHAPES: &str = "◆●○◉◌■▲";

/// A mark on a frame: its glyph, its colour, and the words after it.
#[derive(Debug, Clone)]
pub(super) struct Mark {
    pub glyph: char,
    pub fg: Color,
    pub words: String,
}

/// Every shape on a frame, with its colour and the words it marks (up to
/// two spaces or a panel's edge). The selection lightens muted words: that
/// is still muted.
pub(super) fn marks(a: &mut App, w: u16, h: u16) -> Vec<Mark> {
    let mut term = Terminal::new(TestBackend::new(w, h)).unwrap();
    term.draw(|f| ui::draw(f, a)).unwrap();
    let buf = term.backend().buffer().clone();
    let t = Theme::new(true, true);
    let mut out = Vec::new();
    for y in 0..h {
        for x in 0..w {
            let c = &buf[(x, y)];
            let Some(glyph) = c.symbol().chars().next().filter(|g| SHAPES.contains(*g)) else {
                continue;
            };
            let mut words = String::new();
            for x in x + 2..w {
                let s = buf[(x, y)].symbol();
                if s == "│" || (s == " " && words.ends_with(' ')) {
                    break;
                }
                words.push_str(s);
            }
            let fg = match c.fg {
                f if f == t.select_muted => t.muted,
                f => f,
            };
            let words = words.trim_end().to_string();
            out.push(Mark { glyph, fg, words });
        }
    }
    out
}

fn press(a: &mut App, code: KeyCode) {
    on_key(a, KeyEvent::new(code, KeyModifiers::NONE));
}

fn app_with(d: trek_core::load::Loaded) -> App {
    let mut a = App::new_with(d, Theme::new(true, true));
    a.rebuild_rows();
    a.switch_tab(Tab::Space);
    a
}

/// Each mark with words, by its glyph and words: the colours it's drawn in.
fn colours(all: &[Mark]) -> BTreeMap<(char, String), Vec<Color>> {
    let mut by: BTreeMap<(char, String), Vec<Color>> = BTreeMap::new();
    for m in all.iter().filter(|m| !m.words.is_empty()) {
        let c = by.entry((m.glyph, m.words.clone())).or_default();
        if !c.contains(&m.fg) {
            c.push(m.fg);
        }
    }
    by
}

/// On a why page a root can be named three times (what keeps it, the
/// route's start, what holds where routes meet) and a path twice: each in
/// one colour, its state's.
#[test]
fn a_why_page_draws_each_root_and_path_in_one_colour() {
    let d = trek_core::fixture::loaded();
    let mut seen = 0;
    for p in 0..d.snapshot.len() as u32 {
        let base = d.snapshot.base_name(p).to_string();
        let mut a = app_with(trek_core::fixture::loaded());
        a.push(View::Why(base.clone()));
        for every_route in [false, true] {
            if every_route {
                press(&mut a, KeyCode::Char('a'));
            }
            let all = marks(&mut a, 137, 41);
            for ((g, words), c) in colours(&all) {
                assert_eq!(c.len(), 1, "{base}: {g} {words} in {c:?}");
                seen += 1;
            }
        }
    }
    assert!(seen > 50, "{seen}");
}

/// A package your config asks for that isn't in the store yet is a
/// package that isn't here: `○`, as search draws one; `●` is a store path.
#[test]
fn a_package_that_isnt_here_is_an_open_circle() {
    let mut a = app_with(trek_core::fixture::loaded());
    let mut wanted = a.places[0].items[0].clone();
    (wanted.name, wanted.version) = ("not-yet".into(), String::new());
    (wanted.path, wanted.paths, wanted.takes) = (None, vec![], 0);
    std::sync::Arc::make_mut(&mut a.places)[0]
        .items
        .push(wanted);
    press(&mut a, KeyCode::Char('2'));
    let all = marks(&mut a, 137, 41);
    let t = Theme::new(true, true);
    let not_yet: Vec<&Mark> = all.iter().filter(|m| m.words == "not-yet").collect();
    assert!(!not_yet.is_empty(), "{all:?}");
    for m in not_yet {
        assert_eq!((m.glyph, m.fg), ('○', t.muted), "{m:?}");
    }
    // The rest are here: each a store path.
    assert!(all.iter().any(|m| m.glyph == '●' && m.fg != t.muted));
}

/// A garbage path's why page says so beside a red `●`, as its row, its
/// card and the CLI draw it: not a grey one.
#[test]
fn a_garbage_paths_why_page_marks_it_red() {
    let d = trek_core::fixture::loaded();
    let t = Theme::new(true, true);
    let garbage = (0..d.snapshot.len() as u32)
        .find(|&p| d.analysis.mask[p as usize] == 0)
        .unwrap();
    let mut a = app_with(trek_core::fixture::loaded());
    a.push(View::Why(d.snapshot.base_name(garbage).to_string()));
    for w in [137, 60] {
        let all = marks(&mut a, w, 30);
        let said: Vec<&Mark> = all
            .iter()
            .filter(|m| m.words.starts_with("garbage"))
            .collect();
        assert!(!said.is_empty(), "{all:?}");
        for m in said {
            assert_eq!((m.glyph, m.fg), ('●', t.garbage), "{w}: {m:?}");
        }
    }
}

/// On the generations page a generation is a `◉`, blue for the one in
/// use: its card's heading draws it the same, not as the root it also is.
#[test]
fn a_generations_card_draws_it_as_its_row_does() {
    let t = Theme::new(true, true);
    let mut a = app_with(trek_core::fixture::loaded());
    press(&mut a, KeyCode::Char('3'));
    let gens: Vec<usize> = (a.level().rows.iter().enumerate())
        .filter(|(_, r)| matches!(r, app::Row::Gen(_)))
        .map(|(i, _)| i)
        .collect();
    assert!(gens.len() > 1, "{:?}", a.level().rows);
    let mut colours = vec![];
    for i in gens {
        a.move_to(i);
        let all = marks(&mut a, 137, 41);
        assert!(!all.iter().any(|m| m.glyph == '◆'), "{all:?}");
        let dots = all.iter().filter(|m| m.glyph == '◉').count();
        // Each in the list, and the selected one in its card.
        assert!(dots > 2, "{all:?}");
        let Some(app::Row::Gen(g)) = a.selected_row().cloned() else {
            panic!()
        };
        let current = a.history[g.profile].generations[g.index].current;
        let want = if current { t.current } else { t.muted };
        // The card names it in words; the list by its number.
        let card = all
            .iter()
            .find(|m| m.glyph == '◉' && m.words.contains("generation"));
        let card = card.unwrap_or_else(|| panic!("{all:?}"));
        assert_eq!(card.fg, want, "{all:?}");
        colours.push(card.fg);
    }
    assert!(
        colours.contains(&t.current) && colours.contains(&t.muted),
        "{colours:?}"
    );
}

/// A generation is a `◉` wherever a page names it, among the roots, on a
/// why or an impact as on its own page; every other root a `◆`.
#[test]
fn a_generation_is_drawn_as_one_on_every_page() {
    let t = Theme::new(true, true);
    let all = every_page();
    let named = |m: &&Mark| m.words.contains(", generation ");
    let gens: Vec<&Mark> = all.iter().filter(named).collect();
    for m in &gens {
        assert_eq!(m.glyph, '◉', "{m:?}");
    }
    // Reached off its page too, where it is green as a kept root is.
    assert!(gens.iter().any(|m| m.fg == t.live), "{gens:?}");
    let others = ["build result ", "dev shell ", "Nix cache "];
    let roots: Vec<&Mark> = (all.iter())
        .filter(|m| others.iter().any(|o| m.words.starts_with(o)))
        .collect();
    assert!(!roots.is_empty());
    for m in roots {
        assert_eq!(m.glyph, '◆', "{m:?}");
    }
}

/// The fixtures the walk goes through: generations, profiles, results,
/// running programs, garbage, shared paths, recipes.
fn fixtures() -> Vec<fn() -> trek_core::load::Loaded> {
    use trek_core::fixture as f;
    vec![
        f::loaded,
        f::with_a_profile_of_its_own,
        f::with_old_generation_and_a_result,
        f::with_shared_generations,
        f::after_boot,
        f::rolled_back,
        f::with_a_recipe,
    ]
}

/// Every mark on every page the walk reaches: each tab with the cursor on
/// each of its rows, and one step into each; the lists of roots, shared
/// paths, garbage and cleanup; each path's why (shortest and every
/// route), needs and all it needs; with the config's `next` above the
/// generations. Help and its legend aside: they draw shapes plain.
pub(super) fn every_page() -> Vec<Mark> {
    let mut out = Vec::new();
    walk(|a| out.extend(marks(a, 120, 30)));
    out
}

/// `every_page`'s walk: `look` at each place it reaches.
pub(super) fn walk(mut look: impl FnMut(&mut App)) {
    for (n, fixture) in fixtures().into_iter().enumerate() {
        let d = fixture();
        let mut a = app_with(fixture());
        a.config = Some(trek_core::installed::Config::File);
        // A package your config asks for that isn't installed yet.
        let mut wanted = a.places[0].items[0].clone();
        (wanted.path, wanted.paths) = (None, vec![]);
        std::sync::Arc::make_mut(&mut a.places)[0]
            .items
            .push(wanted);
        for tab in Tab::ALL {
            a.switch_tab(tab);
            a.stack.truncate(1);
            for i in (0..a.level().rows.len()).take(10) {
                a.stack.truncate(1);
                a.move_to(i);
                look(&mut a);
                press(&mut a, KeyCode::Enter);
                if a.stack.len() > 1 {
                    for j in (0..a.level().rows.len()).take(2) {
                        a.move_to(j);
                        look(&mut a);
                    }
                }
            }
        }
        let mut views = vec![View::AllRoots, View::Shared, View::Garbage, View::Cleanup];
        // Each path's pages, in the first two: the others add no kind.
        let paths = if n < 2 { d.snapshot.len() as u32 } else { 0 };
        for p in 0..paths {
            let base = d.snapshot.base_name(p).to_string();
            views.push(View::Why(base.clone()));
            views.push(View::Needs(base.clone()));
            views.push(View::NeedsAll(base));
        }
        let mut a = app_with(fixture());
        for v in views {
            a.stack.truncate(1);
            let why = matches!(v, View::Why(_));
            a.push(v);
            for every_route in [false, true] {
                if every_route && !why {
                    break;
                }
                if every_route {
                    press(&mut a, KeyCode::Char('a'));
                }
                // The cursor colours one row: two places will do.
                for j in [0, a.level().rows.len() / 2] {
                    a.move_to(j);
                    look(&mut a);
                }
            }
        }
    }
}

/// Each shape in only the colours its meaning allows (docs/design/design.md's
/// "Visual language"): a root is kept or frees nothing alone, and a
/// generation (a root too) also current, or on its own page grey when not
/// in use; a store path and a group of paths are kept, shared or garbage;
/// a package that isn't here is grey; next is new; a warning is a warning.
/// On every page the walk reaches.
#[test]
fn each_shape_keeps_to_its_meanings_colours() {
    let t = Theme::new(true, true);
    let allowed = |g: char| -> Vec<Color> {
        match g {
            '◆' => vec![t.live, t.muted],
            '●' | '■' => vec![t.live, t.shared, t.garbage],
            '○' => vec![t.muted],
            '◉' => vec![t.live, t.current, t.muted],
            '◌' => vec![t.accent],
            '▲' => vec![t.warn],
            _ => vec![],
        }
    };
    let mut seen: Vec<(char, Color)> = Vec::new();
    for m in every_page() {
        assert!(allowed(m.glyph).contains(&m.fg), "{m:?}");
        if !seen.contains(&(m.glyph, m.fg)) {
            seen.push((m.glyph, m.fg));
        }
    }
    // The walk reaches most of what's allowed: kept, shared and garbage
    // paths; kept and idle roots; current, kept and idle generations.
    for want in [
        ('●', t.live),
        ('●', t.shared),
        ('●', t.garbage),
        ('◆', t.live),
        ('◆', t.muted),
        ('◉', t.live),
        ('◉', t.current),
        ('◉', t.muted),
        ('■', t.shared),
        ('○', t.muted),
        ('◌', t.accent),
    ] {
        assert!(seen.contains(&want), "{want:?} not reached: {seen:?}");
    }
}

/// A map's legend shows its colours as plain swatches, as help's do: `■`
/// is the shape of a group of paths, so "■ kept" read as one.
#[test]
fn a_maps_legend_draws_its_colours_as_swatches() {
    for tab in [Tab::Home, Tab::Space] {
        let mut a = app_with(trek_core::fixture::loaded());
        a.switch_tab(tab);
        let mut term = Terminal::new(TestBackend::new(137, 41)).unwrap();
        term.draw(|f| ui::draw(f, &mut a)).unwrap();
        let text: String = term
            .backend()
            .buffer()
            .content()
            .iter()
            .map(|c| c.symbol())
            .collect();
        assert!(
            text.contains("█ kept  █ shared  █ garbage"),
            "{tab:?}\n{text}"
        );
        assert!(!text.contains("■ kept"), "{tab:?}\n{text}");
    }
}

/// Each colour of the legend its own, so none can be read as another: in a
/// terminal of 256 colours too, where each is the palette's nearest.
#[test]
fn the_legends_colours_stay_apart_in_256_colours() {
    for truecolor in [true, false] {
        let colours = help::colours(&Theme::new(true, truecolor));
        let distinct: std::collections::BTreeSet<String> =
            colours.iter().map(|c| format!("{:?}", c.1)).collect();
        assert_eq!(distinct.len(), colours.len(), "truecolor: {truecolor}");
    }
}

/// docs/design/design.md, read when the tests run. The sandboxed package
/// build has only the crates, not the docs or flake.nix (its fileset), so
/// there is nothing to read; anywhere else the file must be there, so a
/// move can't turn these checks off unseen.
fn design_md() -> Option<String> {
    let repo = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");
    if !std::path::Path::new(repo).join("flake.nix").exists() {
        return None;
    }
    let path = format!("{repo}/docs/design/design.md");
    Some(std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}")))
}

/// The legend's shapes are docs/design/design.md's table of kinds, in its
/// order.
#[test]
fn the_legends_shapes_are_design_mds() {
    let Some(design) = design_md() else {
        return;
    };
    let table = design
        .split("| glyph | kind | example |")
        .nth(1)
        .expect("docs/design/design.md's table of kinds");
    let glyphs: Vec<String> = table
        .lines()
        .skip(2)
        .take_while(|l| l.starts_with('|'))
        .filter_map(|l| l.split('`').nth(1).map(str::to_string))
        .collect();
    let legend: Vec<String> = help::SHAPES.iter().map(|(s, _)| s.to_string()).collect();
    assert_eq!(glyphs, legend);
}

/// Every mark the legend explains is in docs/design/design.md's table of
/// marks, as the legend says it.
#[test]
fn the_legends_marks_are_design_mds() {
    let Some(design) = design_md() else {
        return;
    };
    let table = design
        .split("| mark | means | colour | where |")
        .nth(1)
        .expect("docs/design/design.md's table of marks");
    let rows: Vec<&str> = table
        .lines()
        .skip(2)
        .take_while(|l| l.starts_with('|'))
        .collect();
    for (marks, _) in help::MARKS {
        for m in marks.split(' ') {
            let listed = rows.iter().any(|r| {
                r.split('|')
                    .nth(1)
                    .is_some_and(|c| c.contains(&format!("`{m}`")))
            });
            assert!(
                listed,
                "{m} isn't in docs/design/design.md's table of marks"
            );
        }
    }
}

/// A cell as drawn: its symbol, colours and modifiers.
type Cell = (String, Color, Color, ratatui::style::Modifier);
/// A frame as drawn, row by row.
type Frame = Vec<Vec<Cell>>;

fn frame(a: &mut App, w: u16, h: u16) -> Frame {
    let mut term = Terminal::new(TestBackend::new(w, h)).unwrap();
    term.draw(|f| ui::draw(f, a)).unwrap();
    let buf = term.backend().buffer().clone();
    (0..h)
        .map(|y| {
            (0..w)
                .map(|x| {
                    let c = &buf[(x, y)];
                    (c.symbol().to_string(), c.fg, c.bg, c.modifier)
                })
                .collect()
        })
        .collect()
}

/// Half a block (▀ ▄): drawing finer than whole cells, which a screen
/// without colour has.
fn half(c: &Cell) -> bool {
    matches!(c.0.as_str(), "▀" | "▄")
}

/// A row's words, its half blocks taken as blank.
fn words(row: &[Cell]) -> String {
    row.iter()
        .map(|c| if half(c) { " " } else { c.0.as_str() })
        .collect()
}

/// A row's runs: its stretches on one background, as a box of the map or
/// a line of words is.
fn runs(row: &[Cell]) -> Vec<std::ops::Range<usize>> {
    let mut out = Vec::new();
    let mut x0 = 0;
    while x0 < row.len() {
        let x1 = (x0..row.len())
            .find(|&x| row[x].2 != row[x0].2)
            .unwrap_or(row.len());
        out.push(x0..x1);
        x0 = x1;
    }
    out
}

/// Two cells look different: not by half a block, nor by a shade too
/// slight to see (the map's boxes shade by size, so a box a little bigger
/// is a little brighter).
fn looks_different(a: &Cell, b: &Cell) -> bool {
    let far = |p: Color, q: Color| match (p, q) {
        (Color::Rgb(r, g, b), Color::Rgb(s, h, c)) => {
            let d = |x: u8, y: u8| (x as f64 - y as f64).powi(2);
            (d(r, s) + d(g, h) + d(b, c)).sqrt() > 20.0
        }
        (p, q) => p != q,
    };
    let seen = a.0 != b.0 || a.3 != b.3 || far(a.1, b.1) || far(a.2, b.2);
    a != b && !half(a) && !half(b) && seen
}

fn describe(c: &Cell) -> String {
    format!("{:?} fg {:?} bg {:?} {:?}", c.0, c.1, c.2, c.3)
}

/// What moving the selection shows in true colour, every other way of
/// drawing shows too: in 256 colours, without colour (NO_COLOR) and in
/// every theme. A part of the screen that changes in one but not in
/// another says something only some people see (the map lit what a row
/// of Space holds, in colour alone). Run by run of each row, on every
/// page the walk reaches, between each two looks at one page.
#[test]
fn what_colour_shows_every_way_of_drawing_shows() {
    use super::theme::{BUILT_IN, Palette};
    let (w, h) = (120, 30);
    let mut ways: Vec<(String, Theme)> = vec![
        ("256 colours".into(), Theme::new(true, false)),
        ("no colour".into(), Theme::new(false, false)),
    ];
    for (name, _) in BUILT_IN.iter().filter(|(n, _)| *n != "classic") {
        let p = Palette::built_in(name).unwrap();
        ways.push((name.to_string(), Theme::of(&p, true, true)));
    }
    // Each page's last look: the walk opens a row before it moves on, so
    // the look before may be of another page.
    let mut last: BTreeMap<String, Vec<Frame>> = BTreeMap::new();
    let mut missed: BTreeMap<String, String> = BTreeMap::new();
    walk(|a| {
        let reference = a.theme;
        let mut frames = vec![frame(a, w, h)];
        // The top line names the store (its size and garbage): the walk
        // goes through several, with pages of one name.
        let store = words(&frames[0][0]);
        let page = format!("{:?} {:?} {}", a.tab, a.level().view, store.trim());
        for (_, t) in &ways {
            a.theme = *t;
            frames.push(frame(a, w, h));
        }
        a.theme = reference;
        let Some(before) = last.get(&page) else {
            last.insert(page, frames);
            return;
        };
        for y in 0..h as usize {
            let (was, now) = (&before[0][y], &frames[0][y]);
            // A row whose words moved says so in words, every way: only a
            // row that reads the same can say something in colour alone.
            if words(was) != words(now) {
                continue;
            }
            for run in runs(now) {
                let Some(x) = run.clone().find(|&x| looks_different(&was[x], &now[x])) else {
                    continue;
                };
                for (i, (way, _)) in ways.iter().enumerate() {
                    let (was_way, now_way) = (&before[i + 1][y], &frames[i + 1][y]);
                    if was_way[run.clone()] != now_way[run.clone()] {
                        continue;
                    }
                    missed.entry(format!("{way}: {page}")).or_insert_with(|| {
                        let text = words(&now[run.clone()]);
                        format!(
                            "row {y}, columns {run:?}: {}\n    in colour, at {x}: {} became {}\n    {way}: {} both times",
                            text.trim_end(),
                            describe(&was[x]),
                            describe(&now[x]),
                            describe(&now_way[x]),
                        )
                    });
                }
            }
        }
        last.insert(page, frames);
    });
    let all: Vec<String> = missed
        .iter()
        .map(|(k, v)| format!("{k}\n    {v}"))
        .collect();
    assert!(all.is_empty(), "shown in colour alone:\n{}", all.join("\n"));
}

/// A theme with a background of its own paints every cell with it, and
/// its words in its colours, on every page the walk reaches, help open
/// too: none is left to the terminal's, which could be any colour.
/// `terminal`'s background is the terminal's: it paints nothing.
#[test]
fn every_cell_is_on_the_themes_background() {
    use super::theme::{BUILT_IN, Palette};
    for (name, _) in BUILT_IN {
        let p = Palette::built_in(name).unwrap();
        let t = Theme::of(&p, true, true);
        let (mut left, mut bars) = (None, None);
        walk(|a| {
            let was = a.theme;
            a.theme = t;
            let mut look = |a: &mut App, what: &str| {
                for (y, row) in frame(a, 120, 30).iter().enumerate() {
                    if let Some(x) = row
                        .iter()
                        .position(|c| c.1 == Color::Reset || c.2 == Color::Reset)
                    {
                        left.get_or_insert(format!(
                            "{what} {:?}: row {y}, column {x}",
                            a.level().view
                        ));
                    }
                    // Half a block in the terminal's own text colour is a
                    // bar across what it's on, in any theme.
                    if let Some(x) = row.iter().position(|c| half(c) && c.1 == Color::Reset) {
                        bars.get_or_insert(format!(
                            "{what} {:?}: row {y}, column {x}",
                            a.level().view
                        ));
                    }
                }
            };
            look(a, "page");
            a.help = Some(super::help::Help::default());
            look(a, "help on");
            a.help = None;
            a.theme = was;
        });
        match p.has_background() {
            true => assert_eq!(left, None, "{name}: a cell on the terminal's background"),
            false => assert!(left.is_some(), "{name}: the terminal's own background"),
        }
        assert_eq!(
            bars, None,
            "{name}: half a block in the terminal's text colour"
        );
    }
}

/// A click on the map's label ("⌕ firefox", drawn over other boxes)
/// goes to the path it names, not a box under it: on every page the walk
/// reaches where one is drawn, and there is one.
#[test]
fn a_click_on_the_label_is_on_what_it_names() {
    let mut labels = 0;
    walk(|a| {
        // Small too, where boxes are too small for their names.
        for (w, h) in [(120, 30), (80, 24), (60, 16)] {
            let f = frame(a, w, h);
            let found = f.iter().enumerate().find_map(|(y, row)| {
                let x = row.iter().position(|c| c.0 == "⌕")?;
                Some((x as u16, y as u16))
            });
            let Some((x, y)) = found else { continue };
            labels += 1;
            let at = ratatui::layout::Position::new(x, y);
            let hit = a
                .hits
                .iter()
                .rev()
                .find(|(r, _)| r.contains(at))
                .map(|&(_, h)| h);
            let named = a.selected_path().map(app::Hit::Path);
            assert_eq!(hit, named, "{w}x{h} {:?}", a.level().view);
        }
    });
    assert!(labels > 0, "a label somewhere");
}
