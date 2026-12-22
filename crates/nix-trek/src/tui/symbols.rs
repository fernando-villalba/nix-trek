//! The app's marks and their colours, checked as drawn: docs/design/design.md's
//! "Visual language" says the shape is what a thing is, the colour its
//! state, so one thing has one colour wherever a page names it.

use super::app::{App, Tab, View};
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
    let mut look = |a: &mut App| out.extend(marks(a, 120, 30));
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
    out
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
