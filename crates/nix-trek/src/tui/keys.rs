//! Each page's keys, in one table: the key bar shows those that work on
//! the selected row, in a word or two; help lists every one the page has,
//! saying what it does there. One list, so the two never disagree.

use super::app::{App, Link, Row, Tab, View};
use super::ui::INSPECTOR_MIN_WIDTH;

/// A key and what it does on this page.
#[derive(Debug, Clone)]
pub struct Key {
    pub key: &'static str,
    /// In the key bar. `None`: help only (the bar has no room for it).
    pub bar: Option<&'static str>,
    /// In help: what it does here.
    pub help: String,
    /// It works on what's selected now: only these go in the bar.
    pub now: bool,
}

struct Keys<'a> {
    app: &'a App,
    /// Help wants every key of the page, not only the selected row's.
    every: bool,
    out: Vec<Key>,
}

impl Keys<'_> {
    /// `now`: it works on the selected row; `could`: on some row of this
    /// page (asked only for help).
    fn add(
        &mut self,
        key: &'static str,
        bar: Option<&'static str>,
        help: impl Into<String>,
        now: bool,
        could: impl FnOnce(&App) -> bool,
    ) {
        if now || (self.every && could(self.app)) {
            self.out.push(Key {
                key,
                bar,
                help: help.into(),
                now,
            });
        }
    }

    /// On every row alike.
    fn always(&mut self, key: &'static str, bar: Option<&'static str>, help: impl Into<String>) {
        self.add(key, bar, help, true, |_| true);
    }
}

/// Whether any row on the page passes.
fn any_row(app: &App, f: impl Fn(&App, &Row) -> bool) -> bool {
    app.level().rows.iter().any(|r| f(app, r))
}

/// The page's keys, in the bar's order (most used first). `every`: also
/// those that work only on other rows than the selected one, for help.
/// `width`: the screen's, which decides what `i` does.
pub fn page_keys(app: &App, width: u16, every: bool) -> Vec<Key> {
    let mut k = Keys {
        app,
        every,
        out: Vec::new(),
    };
    let view = app.level().view.clone();
    let nixos = app.data.as_ref().is_none_or(|d| d.system.nixos);
    k.always("↑↓", Some("move"), "move");

    // ⏎: what it does depends on the row.
    let cleanup = view == View::Cleanup;
    let tick = matches!(
        app.selected_row(),
        Some(Row::Gen(_) | Row::Gens(_) | Row::Project(_))
    ) && cleanup;
    let does = match app.selected_row() {
        _ if tick => "tick",
        Some(Row::Link(Link::CleanNow)) => "clean up",
        Some(Row::Idle(..) | Row::Worry(_)) => "go to it",
        Some(Row::Found(..)) => "how to get it",
        Some(Row::Link(Link::GetList)) => "download",
        Some(Row::Link(Link::Preview(_))) => "preview",
        Some(Row::Link(Link::Cost)) => "ask",
        Some(Row::Link(Link::SearchFor)) => "search",
        Some(Row::Link(Link::ShowPrograms)) => "ask",
        Some(Row::Bunch(..) | Row::Setting(..)) if app.is_folded_open() == Some(true) => "close",
        _ => "open",
    };
    let enter = match &view {
        View::Home => "open it",
        View::Space => "open a row",
        View::Next => "see what one would change",
        View::Config => "open a heading (▸) or a long list; ← closes it",
        View::Cleanup => "tick or untick it (space too)",
        View::Needs(_) | View::NeedsAll(_) | View::Build(..) => "go down a level",
        View::Search(_) => "what it needs, or how to get it",
        View::Compare(..) | View::Diff(..) => {
            "what it needs; on a ▸, open what came with it (← closes)"
        }
        _ => "what it needs",
    };
    let opens = app.can_open() && (!tick || app.can_tick());
    k.add("⏎", Some(does), enter, opens, |_| true);

    // Esc: back, or the filter off first.
    let filtered = !app.level().narrow.filter.is_empty();
    match filtered {
        true => k.always("esc", Some("clear filter"), "clear the filter"),
        false => k.add("esc", Some("back"), "back", app.stack.len() > 1, |_| false),
    }

    let path = |a: &App, r: &Row| a.path_of(r).is_some();
    let why_page = matches!(view, View::Why(_));
    k.add(
        "w",
        Some("why"),
        "why it's here: the roots that keep it",
        app.can_open_why(),
        |a| !why_page && any_row(a, path),
    );
    // While something is marked: why that needs the selection, `w` left
    // as it is.
    k.add(
        "W",
        Some("why it needs this"),
        "why the one marked with d needs it: the route from it (why --depends-on)",
        app.can_open_why_from(),
        |a| a.is_picking() && any_row(a, path),
    );
    let free_page = matches!(view, View::Frees(..));
    k.add(
        "f",
        Some("frees"),
        "what removing it frees (a root or generation)",
        app.can_free(),
        |a| !free_page && any_row(a, |a, r| a.frees_target_of(r).is_some()),
    );
    k.add(
        "b",
        Some("build needs"),
        "what building it takes",
        app.can_build(),
        |a| any_row(a, |a, r| a.builds(r)),
    );
    // d on one, then d on another, on any page.
    k.add(
        "d",
        Some(match app.d_does() {
            Some("forget") => "forget it",
            _ => "compare",
        }),
        "compare two generations or store paths: d on one, then the other, any page (d \
         on the first again forgets it)",
        app.d_does().is_some(),
        |a| !a.comparable().is_empty() || matches!(a.level().view, View::Generations),
    );

    match &view {
        View::Cleanup => {
            k.add(
                "a",
                Some("all older"),
                "tick every older generation, or none",
                app.has_older(),
                |_| false,
            );
            k.always(
                "x",
                Some("clean up"),
                "clean up what's ticked (it asks first)",
            );
        }
        View::Generations => {
            k.always(
                "x",
                Some("clean up"),
                "clean up, with this generation ticked",
            );
        }
        View::Home | View::Space | View::Garbage => {
            k.always(
                "x",
                Some("clean up"),
                "clean up: see what goes, then say yes",
            );
        }
        // Under a filter, everything that matches is open already.
        View::Config if app.yours.has_folds() && !app.filtered() => {
            let bar = match app.yours.all_open() {
                true => "close all",
                false => "open all",
            };
            k.always("e", Some(bar), "open every heading, or close them all");
        }
        View::Needs(_) => k.always(
            "a",
            Some("every level"),
            "everything it needs, all the way down",
        ),
        View::NeedsAll(_) => k.always("a", Some("direct only"), "only what it needs directly"),
        View::Build(_, false) => k.always("a", Some("every level"), "all the way down"),
        View::Build(_, true) => k.always("a", Some("direct only"), "only the first level"),
        View::Why(_) if app.level().narrow.all => k.always(
            "a",
            Some("shortest route"),
            match app.level().narrow.from {
                Some(_) => "only the shortest route",
                None => "only the shortest route from a root",
            },
        ),
        View::Why(_) => k.always(
            "a",
            Some("every route"),
            "every route: the end they share, and the ways to it",
        ),
        _ => {}
    }

    if super::narrow::can_filter(&view) {
        let what = match &view {
            View::Installed if nixos => "filter: by name, or by file or setting",
            View::Installed => "filter by name",
            View::Generations => "filter: by number, or by a package that changed",
            View::Config => "filter: by setting or file",
            _ => "filter as you type",
        };
        k.always("/", Some("filter"), what);
    }
    if super::narrow::orders(&view).len() > 1 {
        let what = match &view {
            View::Installed => "sort by name, size or where it comes from",
            _ => "sort it another way",
        };
        k.always("o", Some("sort"), what);
    }
    match &view {
        View::Search(_) => k.always("s", Some("change search"), "change the search"),
        _ => k.always("s", Some("search"), "search your store and all of nixpkgs"),
    }
    let commands = match &view {
        View::Generations => "its Nix commands, and how to go back to it",
        View::Next => "the commands to do it",
        View::Config => "edit the file, or read more about the setting",
        _ => "the Nix commands for here, explained",
    };
    k.always("c", Some("nix commands"), commands);
    k.add(
        "y",
        Some("copy path"),
        "copy its store path",
        app.can_why(),
        |a| any_row(a, path),
    );
    let name = match &view {
        View::Config => "copy the setting's name",
        _ => "copy the package's name",
    };
    k.add(
        "y",
        Some("copy name"),
        name,
        app.found().is_some() || app.setting().is_some(),
        |_| matches!(view, View::Config | View::Search(_)),
    );
    // Without a list, `u` gets the first one.
    let list = match app.packages() {
        Some(_) => "update list",
        None => "get list",
    };
    k.add(
        "u",
        Some(list),
        "get the latest list of nixpkgs",
        super::find::can_update(app) && super::find::update_shown(app, width),
        |_| false,
    );
    if view != View::Home {
        // Narrow, `i` swaps the map for the details; wide, it hides them.
        let narrow = width < INSPECTOR_MIN_WIDTH;
        let shown = app.inspector_shown(width);
        let map = match view {
            View::Config => "file",
            _ => "map",
        };
        let (bar, help) = match (narrow, shown) {
            (true, true) => (map, "show the map instead of the details"),
            (true, false) => ("inspector", "show the details of the selected row"),
            (false, true) => ("hide inspector", "hide the details on the right"),
            (false, false) => ("show inspector", "show the details on the right"),
        };
        let help = match view {
            View::Config if narrow && shown => "show the file instead of the details",
            _ => help,
        };
        k.always("i", Some(bar), help);
    }
    if app.has_map_pane() {
        let (bar, help) = match app.map_shown() {
            true => ("hide map", "hide the map, for more rows"),
            false => ("show map", "show the map"),
        };
        k.always("m", Some(bar), help);
    }
    if view != View::Home {
        k.always("J K", None, "scroll the details (shift ↑↓ too)");
    }
    // Every page by name: config only where there is one.
    let (pages, shown) = match nixos {
        true => ("1-5 tab", 5),
        false => ("1-4 tab", 4),
    };
    let names: Vec<String> = Tab::ALL[..shown]
        .iter()
        .map(|t| t.name().to_string())
        .collect();
    k.always(
        pages,
        None,
        format!("the pages: {}", trek_core::format::and_list(&names)),
    );
    let again = match &view {
        View::Installed if nixos => "read your config again",
        View::Config => "read your files again (edits show by themselves)",
        _ => "read everything again (also automatic)",
    };
    k.always("r", None, again);
    k.always(
        ":",
        Some("go to"),
        "go to a page by the command line's words: :why ripgrep",
    );
    k.always("?", Some("help"), "this help");
    k.always("q", Some("quit"), "quit");
    k.out
}

/// The bar's keys: those that work now, as many as fit in `width`. The
/// least important go first; help and quit stay. A wide key that went can
/// make room for a narrower one that went before it. There's no cap but
/// the width: the bar promises every key that works on the row
/// (docs/guide.md), so at 320 columns none is left out.
pub fn bar(app: &App, width: u16) -> Vec<(&'static str, &'static str)> {
    let all: Vec<(&str, &str)> = page_keys(app, width, false)
        .into_iter()
        .filter(|k| k.now)
        .filter_map(|k| Some((k.key, k.bar?)))
        .collect();
    use unicode_width::UnicodeWidthStr;
    let wide = |ks: &[(&str, &str)]| {
        ks.iter()
            .map(|(k, v)| k.width() + v.width() + 3)
            .sum::<usize>()
            + 1
    };
    let fits = |ks: &[(&str, &str)]| wide(ks) <= width as usize;
    let mut keys = all.clone();
    let mut dropped = Vec::new();
    // Showing and hiding panels go first: what's on screen says they're
    // there. `u` after them: where it shows, it's how to get what the
    // inspector offers. `W` late: it shows only with something marked,
    // when it's what the mark is for. `d` matters most comparing generations, and once something
    // is marked; on another page, comparing two paths makes room before
    // sorting and search.
    let marked = app.is_picking();
    let generations = app.level().view == View::Generations;
    let early = !generations && !marked;
    let order = [
        "y", "b", "m", "i", "u", "d", "o", ":", "s", "w", "c", "/", "W", "f", "a", "d",
    ];
    for (i, drop) in order.into_iter().enumerate() {
        // `d` is in the list twice: early, or last.
        if drop == "d" && (i < 6) != early {
            continue;
        }
        if fits(&keys) {
            break;
        }
        keys.retain(|(k, _)| *k != drop);
        dropped.push(drop);
    }
    for back in dropped.into_iter().rev() {
        let with: Vec<_> = all
            .iter()
            .filter(|(k, _)| *k == back || keys.iter().any(|(kept, _)| kept == k))
            .copied()
            .collect();
        if fits(&with) {
            keys = with;
        }
    }
    keys
}
