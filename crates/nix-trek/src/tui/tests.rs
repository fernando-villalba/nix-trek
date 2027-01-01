//! The app driven as someone would: keys pressed, frames drawn as text.

use super::*;

#[test]
fn the_config_page_offers_to_read_not_to_try_again() {
    let mut a = app();
    a.config = Some(trek_core::installed::Config::File);
    // Installed's reading failed; the Config page hasn't tried.
    a.asked = app::Asked::Failed("oh no".into());
    press(&mut a, KeyCode::Char('5'));
    let s = render(&mut a, 137, 41);
    assert!(s.contains("read your config"), "{s}");
    assert!(!s.contains("try again"), "{s}");
}

#[test]
fn the_menu_names_the_schema_there_is() {
    let s = menu::script("status --json".into(), "x");
    let schema = format!("(schema {})", trek_core::report::SCHEMA);
    assert!(s.parts[0].meaning.contains(&schema));
}
use app::Tab;
use ratatui::Terminal;
use ratatui::backend::TestBackend;

#[test]
fn what_a_package_brought_is_a_row_that_opens_to_list_them() {
    use app::Row;
    use std::collections::BTreeSet;
    use trek_core::update::{Change, Preview};
    let c = |name: &str, brought: Vec<Change>| Change {
        name: name.into(),
        old: None,
        new: Some("1".into()),
        yours: None,
        origin: None,
        dependency: false,
        inside: None,
        path: None,
        brought,
        bytes: Some(10),
        via: None,
        was_there: false,
        bytes_before: None,
        bytes_after: None,
    };
    let p = Preview {
        changes: vec![c("git", vec![c("gettext", vec![]), c("perl", vec![])])],
        ..Default::default()
    };
    let none = (&[][..], 0, &[][..]);
    let shut = update::changes_and(&p, &[], true, none, &BTreeSet::new());
    assert!(shut.contains(&Row::Brings(0)));
    assert!(!shut.iter().any(|r| matches!(r, Row::Brought(..))));
    let open = [app::Fold::Brought("git".into())].into();
    let rows = update::changes_and(&p, &[], true, none, &open);
    let at = rows.iter().position(|r| *r == Row::Brings(0)).unwrap();
    assert_eq!(
        rows[at + 1..at + 3],
        [Row::Brought(0, 0), Row::Brought(0, 1)]
    );
}

fn app() -> App {
    let mut app = App::new_with(trek_core::fixture::loaded(), Theme::new(true, true));
    app.rebuild_rows();
    app.switch_tab(Tab::Space);
    app
}

/// Space, then "every root".
fn to_roots(app: &mut App) {
    app.switch_tab(Tab::Space);
    let at = app.level().rows.iter();
    let at = at
        .clone()
        .position(|r| *r == app::Row::Link(app::Link::Roots));
    app.move_to(at.unwrap());
    press(app, KeyCode::Enter);
}

fn render(app: &mut App, w: u16, h: u16) -> String {
    let mut term = Terminal::new(TestBackend::new(w, h)).unwrap();
    term.draw(|f| ui::draw(f, app)).unwrap();
    let buf = term.backend().buffer().clone();
    (0..h)
        .map(|y| {
            (0..w)
                .map(|x| buf[(x, y)].symbol().to_string())
                .collect::<String>()
                + "\n"
        })
        .collect()
}

fn press(app: &mut App, code: KeyCode) {
    on_key(app, KeyEvent::new(code, KeyModifiers::NONE));
}

#[test]
fn what_the_app_starts_never_asks_on_its_terminal() {
    let env = |a: Option<&str>| {
        let v = off_the_terminal(a.map(Into::into));
        v.into_iter()
            .map(|(k, v)| format!("{k}={}", v.to_string_lossy()))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        env(None),
        [
            "GIT_TERMINAL_PROMPT=0",
            "SSH_ASKPASS_REQUIRE=force",
            "SSH_ASKPASS=false"
        ]
    );
    // Set to nothing is none.
    assert!(env(Some("")).contains(&"SSH_ASKPASS=false".into()));
    // A window of yours to ask in is kept.
    assert!(env(Some("/usr/bin/ksshaskpass")).contains(&"SSH_ASKPASS=/usr/bin/ksshaskpass".into()));
}

#[test]
fn renders_at_every_size_without_panicking() {
    let mut a = app();
    for w in (20..=220).step_by(7) {
        for h in (5..=70).step_by(5) {
            render(&mut a, w, h);
        }
    }
    // And deep in the trail, with the help open.
    for k in [
        KeyCode::Down,
        KeyCode::Enter,
        KeyCode::Enter,
        KeyCode::Enter,
        KeyCode::Char('?'),
    ] {
        press(&mut a, k);
    }
    for w in (20..=220).step_by(11) {
        render(&mut a, w, 30);
    }
}

#[test]
fn overview_adds_up_and_shows_the_warning() {
    let mut a = app();
    let s = render(&mut a, 130, 32);
    assert!(s.contains("WHERE THE SPACE IS"), "{s}");
    assert!(s.contains("rows add up to"), "{s}");
    assert!(!s.contains("reboot pending"), "{s}");
    assert!(s.contains("garbage"), "{s}");
    // One group heading instead of "only" on every row; the cursor
    // starts below it and the counter doesn't count it.
    assert!(s.contains("kept by one kind of root"), "{s}");
    assert!(!s.contains("only system"), "{s}");
    assert!(s.contains("1/9 ·"), "{s}");
    press(&mut a, KeyCode::Up);
    assert!(matches!(a.selected_row(), Some(app::Row::Bucket(_))));
}

#[test]
fn drilling_in_and_back_follows_the_trail() {
    let mut a = app();
    // First row is the biggest "only" bucket: system generations.
    press(&mut a, KeyCode::Enter);
    let s = render(&mut a, 130, 32);
    assert!(s.contains("space › system generations"), "{s}");
    assert!(s.contains("system, generation 2 (current system)"), "{s}");
    press(&mut a, KeyCode::Char('f'));
    let s = render(&mut a, 200, 32);
    assert!(
        s.contains("REMOVING system, generation 2 (current system) WOULD FREE"),
        "{s}"
    );
    assert!(s.contains("firefox-146.0"), "{s}");
    press(&mut a, KeyCode::Esc);
    press(&mut a, KeyCode::Esc);
    let s = render(&mut a, 130, 32);
    assert!(s.contains("WHERE THE SPACE IS"), "{s}");
}

#[test]
fn c_explains_the_command_and_esc_closes_without_copying() {
    let mut a = app();
    // On "system generations": the closest command, and what Nix can't say.
    press(&mut a, KeyCode::Char('c'));
    let s = render(&mut a, 130, 40);
    assert!(s.contains("the Nix commands"), "{s}");
    assert!(s.contains("compared with nix-trek"), "{s}");
    assert!(s.contains("⏎ copy   c esc close"), "{s}");
    // Keys go to the dialog while it is open: moving does nothing.
    press(&mut a, KeyCode::Down);
    assert!(a.command.is_some());
    press(&mut a, KeyCode::Esc);
    assert!(a.command.is_none());
    assert_eq!(a.toast, None);
    // `c` again closes it too: the key that opened it never copies.
    press(&mut a, KeyCode::Char('c'));
    press(&mut a, KeyCode::Char('c'));
    assert!(a.command.is_none());
    assert_eq!(a.toast, None);
    // A root: its closure size, and a note that it isn't "frees alone".
    press(&mut a, KeyCode::Enter);
    press(&mut a, KeyCode::Char('c'));
    let s = render(&mut a, 130, 40);
    assert!(s.contains("path-info -Sh"), "{s}");
    assert!(s.contains("only reads; changes nothing"), "{s}");
    // The garbage row: Nix's own listing, which also prunes stale links.
    press(&mut a, KeyCode::Esc);
    press(&mut a, KeyCode::Esc);
    let garbage = app::Row::Bucket(app::Bucket::Garbage);
    a.move_to(a.level().rows.iter().position(|r| *r == garbage).unwrap());
    press(&mut a, KeyCode::Char('c'));
    let s = render(&mut a, 130, 40);
    assert!(s.contains("nix-store --gc --print-dead"), "{s}");
    assert!(s.contains("deletes root links"), "{s}");
    // Small terminals still fit the dialog.
    render(&mut a, 60, 16);
}

fn typed(app: &mut App, text: &str) {
    for c in text.chars() {
        press(app, KeyCode::Char(c));
    }
}

#[test]
fn a_route_reads_as_a_staircase() {
    let mut a = app();
    press(&mut a, KeyCode::Char('s'));
    typed(&mut a, "glibc");
    press(&mut a, KeyCode::Enter);
    press(&mut a, KeyCode::Char('w'));
    for w in [130, 60] {
        let s = render(&mut a, w, 40);
        let lines: Vec<&str> = s.lines().collect();
        let at = lines
            .iter()
            .position(|l| l.contains("shortest route from a root"));
        let route: Vec<&str> = lines[at.expect(&s) + 1..]
            .iter()
            .take_while(|l| l.contains('◉') || l.contains('◆') || l.contains('└'))
            .copied()
            .collect();
        assert!(route.len() >= 2, "{s}");
        // Glibc's route starts at a generation: drawn as one.
        assert!(route[0].contains('◉'), "{s}");
        // Each step sits further in than the one that needs it.
        let col = |l: &str| l.chars().position(|c| "└◉◆".contains(c)).unwrap();
        for pair in route.windows(2) {
            assert!(col(pair[1]) > col(pair[0]), "{s}");
        }
    }
}

#[test]
fn every_route_gives_the_script_that_shows_every_route() {
    let mut a = app();
    press(&mut a, KeyCode::Char('s'));
    typed(&mut a, "glibc");
    press(&mut a, KeyCode::Enter);
    press(&mut a, KeyCode::Char('w'));
    let scripts = |a: &mut App| {
        press(a, KeyCode::Char('c'));
        let menu = a.command.take().expect("the c menu");
        let why = |c: &String| c.starts_with("nix-trek why");
        let cmds = menu.items.into_iter().filter_map(|i| i.shown.command);
        cmds.filter(why).collect::<Vec<String>>()
    };
    let shortest = scripts(&mut a);
    assert!(!shortest.is_empty());
    assert!(
        shortest.iter().all(|c| !c.contains("--all")),
        "{shortest:?}"
    );
    // `a`: the page shows every route, and so do the scripts for it
    // and for the selection, which `w` opens showing them all too.
    press(&mut a, KeyCode::Char('a'));
    let every = scripts(&mut a);
    assert_eq!(every.len(), shortest.len(), "{every:?}");
    assert!(
        every
            .iter()
            .all(|c| c.starts_with("nix-trek why --all /nix/store/")),
        "{every:?}"
    );
}

#[test]
fn search_then_why_then_needs() {
    let mut a = app();
    // Typing a search: letters go to the query, even q.
    press(&mut a, KeyCode::Char('s'));
    typed(&mut a, "qglibc");
    assert!(!a.quit);
    assert!(render(&mut a, 130, 32).contains("nothing with that name"));
    press(&mut a, KeyCode::Home);
    for _ in 0..6 {
        press(&mut a, KeyCode::Backspace);
    }
    typed(&mut a, "GLIBC");
    let s = render(&mut a, 130, 32);
    assert!(s.contains("/ GLIBC█"), "{s}");
    assert!(s.contains("glibc-2.40"), "{s}");
    // Enter finishes typing; w asks why (Enter would go into it).
    press(&mut a, KeyCode::Enter);
    assert!(!a.typing);
    press(&mut a, KeyCode::Char('w'));
    let s = render(&mut a, 130, 40);
    assert!(s.contains("WHY IS"), "{s}");
    assert!(s.contains("a running program is using it"), "{s}");
    assert!(s.contains("kept alive by 4 roots"), "{s}");
    assert!(s.contains("shortest route from a root"), "{s}");
    assert!(s.contains("used directly by"), "{s}");
    render(&mut a, 60, 16);
    // a: every route, the selection on the route's root, where the
    // two pages differ; then back to the shortest.
    press(&mut a, KeyCode::Char('a'));
    let s = render(&mut a, 130, 40);
    assert!(s.contains("routes from the root"), "{s}");
    assert!(s.contains(" hold "), "{s}");
    assert!(s.contains("⋮ "), "{s}");
    assert!(s.contains("a shortest route"), "{s}");
    assert!(matches!(a.selected_row(), Some(app::Row::Step(..))), "{s}");
    render(&mut a, 60, 16);
    // w on a holder: its why, with every route too.
    let held = a
        .level()
        .rows
        .iter()
        .position(|r| matches!(r, app::Row::HeldBy(_)));
    a.move_to(held.unwrap());
    press(&mut a, KeyCode::Char('w'));
    assert!(a.level().narrow.all);
    press(&mut a, KeyCode::Esc);
    press(&mut a, KeyCode::Char('a'));
    let s = render(&mut a, 130, 40);
    assert!(s.contains("shortest route from a root"), "{s}");
    assert!(!s.contains("routes from the root"), "{s}");

    // Back to space, into system generations, then d: what the
    // current system needs, and Enter keeps going down.
    press(&mut a, KeyCode::Char('4'));
    press(&mut a, KeyCode::Enter);
    press(&mut a, KeyCode::Enter);
    let s = render(&mut a, 130, 32);
    assert!(s.contains("NEEDS"), "{s}");
    assert!(s.contains("adds") && !s.contains("only via"), "{s}");
    assert!(s.contains("firefox-146.0"), "{s}");
    press(&mut a, KeyCode::Enter);
    let s = render(&mut a, 130, 32);
    assert!(s.contains("› firefox-146.0 needs"), "{s}");
    render(&mut a, 60, 16);
}

#[test]
fn enter_goes_down_f_frees_w_explains() {
    let mut a = app();
    press(&mut a, KeyCode::Enter); // system generations
    press(&mut a, KeyCode::Right); // a generation: what it needs
    assert!(render(&mut a, 130, 32).contains("NEEDS"));
    press(&mut a, KeyCode::Esc);
    press(&mut a, KeyCode::Char('f')); // what removing it frees
    assert!(render(&mut a, 130, 32).contains("WOULD FREE"));
    press(&mut a, KeyCode::Esc);
    press(&mut a, KeyCode::Char('w'));
    let s = render(&mut a, 130, 40);
    // A root's target: it is a root itself, not "kept alive by 1 root".
    assert!(s.contains("it is a root itself"), "{s}");
    assert!(!s.contains("kept alive by 1 root"), "{s}");
}

#[test]
fn why_names_the_roots_that_keep_it_before_a_running_program() {
    let mut a = app();
    let d = a.data.clone().unwrap();
    let s = &d.snapshot;
    let glibc = (0..s.len() as u32).find(|&v| s.display_name(v) == "glibc-2.40");
    a.push(app::View::Why(s.base_name(glibc.unwrap()).to_string()));
    let s = render(&mut a, 130, 40);
    let at = |w: &str| s.find(w).unwrap_or_else(|| panic!("{w}:\n{s}"));
    assert!(
        at("kept alive by") < at("a running program is using it too"),
        "{s}"
    );
    let mut e = trek_core::explore::Explorer::new(&d.snapshot);
    let p = crate::style::Painter {
        color: false,
        truecolor: false,
    };
    let doc = trek_core::report::why_doc(&d, &mut e, glibc.unwrap(), &[]);
    let t = crate::cli::why(&doc, &p, false);
    let at = |w: &str| t.find(w).unwrap_or_else(|| panic!("{w}:\n{t}"));
    assert!(
        at("KEPT ALIVE BY") < at("A RUNNING PROGRAM IS USING IT TOO"),
        "{t}"
    );
    // The same words in both, from the engine; piped, its fields.
    let head = doc.others_heading.as_deref().unwrap();
    assert!(
        s.contains(head) && t.contains(&head.to_uppercase()),
        "{head}"
    );
    let piped = crate::cli::why(&doc, &p, true);
    assert!(
        piped.contains(&format!("\nothers_heading\t{head}\n")),
        "{piped}"
    );
    assert!(
        piped.contains("\nrunning_heading\ta running program is using it too\n"),
        "{piped}"
    );
}

#[test]
fn a_page_with_nothing_to_select_keeps_its_path_in_the_inspector() {
    let mut a = app();
    let d = a.data.clone().unwrap();
    let s = &d.snapshot;
    // Something that needs nothing else.
    let lone = (0..s.len() as u32)
        .find(|&v| s.refs.succ(v).iter().all(|&r| r == v) && d.analysis.mask[v as usize] != 0)
        .unwrap();
    a.push(app::View::Needs(s.base_name(lone).to_string()));
    let out = render(&mut a, 137, 41);
    assert!(a.selected_row().is_none(), "{out}");
    assert!(!out.contains("nothing selected"), "{out}");
    let name = s.display_name(lone);
    assert!(out.matches(name).count() >= 2, "{name}:\n{out}");
}

#[test]
fn generation_bars_keep_their_two_parts_without_colour() {
    // NO_COLOR: what was there before and what's new by shape, on home
    // and on the generations page, legend included.
    let mut a = app();
    a.theme = Theme::new(false, false);
    for page in ['1', '3'] {
        press(&mut a, KeyCode::Char(page));
        if page == '3' {
            press(&mut a, KeyCode::Down);
        }
        let s = render(&mut a, 137, 41);
        assert!(
            s.contains('▇') && s.contains(crate::style::NEW_FILL),
            "{page}:\n{s}"
        );
        // The legend, where it fits beside the title (home's does).
        if page == '1' {
            assert!(s.contains("▚ new"), "{s}");
        }
    }
}

#[test]
fn installed_opens_biggest_first() {
    let mut a = app();
    // Sizes the other way round from the names, so by name would fail.
    for p in std::sync::Arc::make_mut(&mut a.places) {
        let n = p.items.len() as u64;
        for (i, item) in p.items.iter_mut().enumerate() {
            item.takes = (i as u64 + 1) * 1000 + n;
        }
    }
    press(&mut a, KeyCode::Char('2'));
    let takes: Vec<u64> = a
        .level()
        .rows
        .iter()
        .filter_map(|r| match r {
            app::Row::Package(p) => Some(a.places[p.place].items[p.index].takes),
            _ => None,
        })
        .collect();
    // Within each group (the rows run in groups), never smaller then bigger.
    assert!(takes.len() >= 2, "{takes:?}");
    let rows = &a.level().rows;
    for w in rows.windows(2) {
        if let [app::Row::Package(x), app::Row::Package(y)] = w
            && x.place == y.place
        {
            let size = |p: &app::PkgRow| a.places[p.place].items[p.index].takes;
            assert!(size(x) >= size(y), "{takes:?}");
        }
    }
}

#[test]
fn own_words_fit_whole_at_100_columns() {
    let mut a = app();
    press(&mut a, KeyCode::Char('3'));
    let s = render(&mut a, 100, 30);
    // Room the size column doesn't use is the words'; what still
    // doesn't fit is cut where a word ends.
    assert!(s.contains("current  ~ firefox"), "{s}");
    assert!(s.contains("booted  first"), "{s}");
    press(&mut a, KeyCode::Char('4'));
    let s = render(&mut a, 100, 30);
    let list: Vec<&str> = s.lines().map(|l| l.split("││").next().unwrap()).collect();
    assert!(list.iter().all(|l| !l.contains('…')), "{s}");
}

#[test]
fn without_colour_the_legend_shows_the_maps_fills() {
    let mut a = App::new_with(trek_core::fixture::loaded(), Theme::new(false, false));
    a.rebuild_rows();
    press(&mut a, KeyCode::Char('4'));
    let s = render(&mut a, 137, 41);
    assert!(s.contains("▓ kept  ▒ shared  ░ garbage"), "{s}");
}

#[test]
fn c_menu_offers_why_needs_page_and_script() {
    let mut a = app();
    press(&mut a, KeyCode::Enter); // system generations
    press(&mut a, KeyCode::Enter); // what the current one needs
    press(&mut a, KeyCode::Char('c'));
    let s = render(&mut a, 130, 50);
    for want in [
        "(selected)",
        "why ",
        "nix why-depends",
        "needs ",
        "nix-store --query --references",
        "for this page",
        "the same answer from nix-trek",
        "nix-trek why",
        "nix-trek needs",
    ] {
        assert!(s.contains(want), "missing {want}:\n{s}");
    }
    // ↑↓ choose; the details follow the highlight.
    let menu = a.command.as_ref().unwrap();
    let first = menu.current().unwrap().shown.command.clone();
    press(&mut a, KeyCode::Down);
    let menu = a.command.as_ref().unwrap();
    assert_ne!(menu.current().unwrap().shown.command, first);
    // Every command appears once.
    let mut cmds: Vec<_> = menu
        .items
        .iter()
        .filter_map(|i| i.shown.command.clone())
        .collect();
    let n = cmds.len();
    cmds.sort();
    cmds.dedup();
    assert_eq!(cmds.len(), n);
    press(&mut a, KeyCode::Esc);
    assert!(a.command.is_none());
    render(&mut a, 60, 16);
    press(&mut a, KeyCode::Char('c'));
    render(&mut a, 60, 16);
}

#[test]
fn c_with_no_command_doesnt_say_the_store_is_being_read() {
    // A search with nothing typed yet, and no list of nixpkgs: nothing
    // on it has a command.
    let mut a = app();
    press(&mut a, KeyCode::Char('s'));
    press(&mut a, KeyCode::Enter);
    assert_eq!(a.selected_row(), None);
    press(&mut a, KeyCode::Char('c'));
    assert!(a.command.is_none());
    let said = a.toast.as_ref().map(|(s, _)| s.as_str());
    assert_eq!(said, Some("no Nix command for what's here"));
    // Before the store is read, that's why.
    a.data = None;
    press(&mut a, KeyCode::Char('c'));
    let said = a.toast.as_ref().map(|(s, _)| s.as_str());
    assert_eq!(said, Some("still reading the store"));
}

#[test]
fn menu_lists_shorten_hashes_but_keep_names() {
    let h = "/nix/store/sfg6xslixkmn30vw4208diw39jm1h6si-lolcat-100.0.1";
    assert_eq!(
        menu::short_hashes(&format!("nix why-depends {h} /run/current-system")),
        "nix why-depends /nix/store/sfg6…-lolcat-100.0.1 /run/current-system"
    );
    assert_eq!(menu::short_hashes("nix-trek status"), "nix-trek status");
}

#[test]
fn esc_while_typing_cancels_the_search() {
    let mut a = app();
    let before = a.stack.len();
    press(&mut a, KeyCode::Char('s'));
    typed(&mut a, "fire");
    assert_eq!(a.stack.len(), before + 1);
    press(&mut a, KeyCode::Esc);
    assert!(!a.typing);
    assert_eq!(a.stack.len(), before);
    // Changing a search made before, esc keeps it as it was.
    press(&mut a, KeyCode::Char('s'));
    typed(&mut a, "fire");
    press(&mut a, KeyCode::Enter);
    press(&mut a, KeyCode::Char('s'));
    typed(&mut a, "fox");
    press(&mut a, KeyCode::Esc);
    assert!(!a.typing);
    assert_eq!(a.level().view, app::View::Search("fire".into()));
}

#[test]
fn slash_only_filters_and_s_only_searches() {
    let mut a = app();
    // Home has nothing to filter: `/` says so, and opens nothing.
    let before = a.stack.len();
    press(&mut a, KeyCode::Char('/'));
    assert!(!a.typing);
    assert_eq!(a.stack.len(), before);
    let said = a.toast.as_ref().map(|(s, _)| s.as_str());
    assert_eq!(said, Some("nothing to filter here: s searches everything"));
    let s = render(&mut a, 137, 41);
    assert!(!s.contains("/ filter"), "{s}");
    press(&mut a, KeyCode::Char('s'));
    assert!(a.typing);
    assert!(matches!(a.level().view, app::View::Search(_)));
}

#[test]
fn tabs_keep_their_own_trail() {
    let mut a = app();
    press(&mut a, KeyCode::Enter);
    press(&mut a, KeyCode::Char('3'));
    assert!(render(&mut a, 130, 32).contains("system, generation 2"));
    press(&mut a, KeyCode::Enter);
    press(&mut a, KeyCode::Char('4'));
    assert!(render(&mut a, 130, 32).contains("space › system generations"));
    press(&mut a, KeyCode::Char('3'));
    assert!(render(&mut a, 130, 32).contains("generations › system"));
    // Esc walks back, and never out of the tab.
    for _ in 0..3 {
        press(&mut a, KeyCode::Esc);
        assert_eq!((a.tab, a.stack.len()), (Tab::Generations, 1));
    }
}

#[test]
fn garbage_paths_explain_themselves() {
    let mut a = app();
    let garbage_row = a
        .level()
        .rows
        .iter()
        .position(|r| *r == app::Row::Bucket(app::Bucket::Garbage))
        .unwrap();
    a.move_to(garbage_row);
    // Garbage often points at other garbage: no root leads to it.
    let s = render(&mut a, 130, 40);
    assert!(s.contains("No root leads to these, so a cleanup"), "{s}");
    press(&mut a, KeyCode::Enter);
    let s = render(&mut a, 130, 32);
    assert!(s.contains("gcc-15.3.0"), "{s}");
    assert!(s.contains("nothing: garbage"), "{s}");
    assert!(s.contains("A cleanup would delete it"), "{s}");
    press(&mut a, KeyCode::Char('c'));
    let s = render(&mut a, 130, 40);
    assert!(s.contains("nix-store --query --roots"), "{s}");
}

#[test]
fn roots_tab_ends_with_the_sharing_map() {
    let mut app = app();
    to_roots(&mut app);
    let out = render(&mut app, 140, 40);
    assert!(out.contains("kept together, by which roots"), "{out}");
    let wide = render(&mut app, 220, 40);
    // Too narrow for which generations: whose.
    assert!(wide.contains("system + alice's profile"), "{wide}");
    // The cursor on a root marks the groups it shares in.
    assert!(out.contains("❯ kept with the selected root"), "{out}");
    assert!(out.contains("❯ ■"), "{out}");
}

#[test]
fn a_groups_roots_say_what_their_number_is() {
    let mut app = app();
    to_roots(&mut app);
    // The hint over the groups is said whole or not at all.
    for w in [60, 80, 100, 137] {
        let s = render(&mut app, w, 40);
        assert!(
            !s.contains("❯ kept with the ") || s.contains("selected root"),
            "{s}"
        );
    }
    while !matches!(app.selected_row(), Some(app::Row::Group(_))) {
        press(&mut app, KeyCode::Down);
    }
    press(&mut app, KeyCode::Enter);
    let s = render(&mut app, 320, 75);
    let at = s.lines().position(|l| l.contains("kept by ")).unwrap();
    let lines: Vec<&str> = s.lines().collect();
    assert!(lines[at].contains("frees alone"), "{s}");
    // One number on a root's row, under it.
    let root = lines[at + 1].split('│').nth(1).unwrap();
    assert_eq!(
        root.matches(" MiB").count() + root.matches(" KiB").count(),
        1,
        "{root}"
    );
}

#[test]
fn a_group_opens_to_its_roots_and_paths() {
    let mut app = app();
    to_roots(&mut app);
    // Walk down to the first group.
    while !matches!(app.selected_row(), Some(app::Row::Group(_))) {
        let before = app.level().selected;
        press(&mut app, KeyCode::Down);
        assert_ne!(before, app.level().selected, "no group row");
    }
    let card = render(&mut app, 140, 40);
    assert!(card.contains("Exactly these roots keep it"), "{card}");
    let Some(&app::Row::Group(g)) = app.selected_row() else {
        unreachable!()
    };
    let g = g as usize;
    press(&mut app, KeyCode::Enter);
    let out = render(&mut app, 140, 40);
    assert!(out.contains("SHARED BY"), "{out}");
    assert!(
        out.contains("it goes when they all do, and programs exit"),
        "{out}"
    );
    assert!(out.contains("biggest first"), "{out}");
    // Every path of the group, biggest first, counted as the engine does.
    {
        let sh = app.sharing.as_ref().unwrap();
        let d = app.data.as_ref().unwrap();
        let listed: Vec<u32> = (app.level().rows.iter())
            .filter_map(|r| match r {
                app::Row::Path(p) => Some(*p),
                _ => None,
            })
            .collect();
        assert_eq!(listed, sh.paths(&d.snapshot, g));
        let n = sh.groups[g].paths;
        assert!(out.contains(&format!("its {n} path")), "{out}");
    }
    // c offers the roots of its biggest path and nix-trek together.
    press(&mut app, KeyCode::Esc);
    press(&mut app, KeyCode::Char('c'));
    let menu = render(&mut app, 140, 40);
    assert!(menu.contains("nix-store --query --roots"), "{menu}");
    assert!(menu.contains("nix-trek together"), "{menu}");
}

#[test]
fn a_groups_heading_cuts_its_roots_at_a_whole_one() {
    let mut app = app();
    to_roots(&mut app);
    while !matches!(app.selected_row(), Some(app::Row::Group(_))) {
        let before = app.level().selected;
        press(&mut app, KeyCode::Down);
        assert_ne!(before, app.level().selected, "no group row");
    }
    press(&mut app, KeyCode::Enter);
    let wide = render(&mut app, 320, 40);
    let line = |s: &str| {
        let l = s.lines().find(|l| l.contains("SHARED BY")).unwrap();
        let at = l.find("SHARED BY ").unwrap() + "SHARED BY ".len();
        l[at..].split("  ").next().unwrap().trim().to_string()
    };
    // Its items, whole, and how many there are in all.
    let parse = |cut: &str| -> (Vec<String>, usize) {
        let items: Vec<String> = cut.split(" + ").map(String::from).collect();
        match items.last().and_then(|m| m.strip_suffix(" more")) {
            Some(n) => {
                let n: usize = n.parse().expect(cut);
                (items[..items.len() - 1].to_vec(), items.len() - 1 + n)
            }
            None => (items.clone(), items.len()),
        }
    };
    let (_, total) = parse(&line(&wide));
    assert!(total > 2, "{wide}");
    let seen: Vec<(u16, String, Vec<String>, usize)> = [60, 70, 80, 100, 137, 200, 320]
        .into_iter()
        .map(|w| {
            let cut = line(&render(&mut app, w, 24));
            let (shown, n) = parse(&cut);
            (w, cut, shown, n)
        })
        .collect();
    let all = seen.iter().map(|s| &s.2).max_by_key(|s| s.len()).unwrap();
    let mut cut_once = false;
    for (w, cut, shown, n) in &seen {
        assert_eq!(*n, total, "{w}: {cut}");
        assert!(
            !shown.is_empty() && all.starts_with(shown),
            "{w}: {cut} {all:?}"
        );
        cut_once |= shown.len() < total;
    }
    assert!(cut_once, "{all:?}");
}

#[test]
fn enter_isnt_offered_on_what_came_with_a_package_but_isnt_here() {
    let mut a = app();
    // What came with a package, and what else changed: neither is in
    // the store, so ⏎ has nowhere to go.
    for row in [app::Row::Brought(0, 0), app::Row::ElsewhereOne(0)] {
        a.stack.last_mut().unwrap().rows = vec![row.clone()];
        a.move_to(0);
        assert_eq!(a.selected_row(), Some(&row));
        assert!(!a.can_open(), "{row:?}");
        let bar = keys::bar(&a, 160);
        assert!(!bar.iter().any(|(k, _)| *k == "⏎"), "{row:?}: {bar:?}");
        press(&mut a, KeyCode::Enter);
        assert_eq!(a.stack.len(), 1);
    }
}

/// ~/.nix-profile pointing nowhere left only root's profile on the
/// installed and generations pages, with no word about yours.
#[test]
fn your_missing_profile_is_said_where_profiles_are_listed() {
    for tab in [Tab::Installed, Tab::Generations] {
        // Bob, as on a Mac before he installs anything.
        let mut l =
            trek_core::fixture::with_root_at("/nix/var/nix/profiles/per-user/root/profile-1-link");
        l.ctx.home = Some("/homes/bob".into());
        l.ctx.nix_profile_nowhere = Some("/homes/bob/.local/state/nix/profiles/profile".into());
        let mut a = App::new_with(l, Theme::new(true, true));
        a.rebuild_rows();
        a.switch_tab(tab);
        let s = render(&mut a, 137, 41);
        assert!(s.contains("your profile  none yet"), "{tab:?}: {s}");
        assert!(
            s.contains("nothing installed with `nix profile` yet"),
            "{tab:?}: {s}"
        );
    }
    // And home's installed panel.
    let mut l =
        trek_core::fixture::with_root_at("/nix/var/nix/profiles/per-user/root/profile-1-link");
    l.ctx.home = Some("/homes/bob".into());
    l.ctx.nix_profile_nowhere = Some("/homes/bob/.local/state/nix/profiles/profile".into());
    let mut a = App::new_with(l, Theme::new(true, true));
    a.rebuild_rows();
    a.switch_tab(Tab::Home);
    // Where home has room for the installed panel (80x24 has none).
    for (w, h) in [(137, 41), (200, 60)] {
        let s = render(&mut a, w, h);
        assert!(
            s.contains("your profile") && s.contains("none yet"),
            "home {w}x{h}: {s}"
        );
    }
}

/// docs/guide.md: "the key bar shows only the keys that work on the selected
/// row", so at the widest size it shows every one of them, with no cap on
/// how many.
#[test]
fn the_widest_key_bar_shows_every_key_that_works() {
    let check = |a: &App, what: &str| {
        let bar = keys::bar(a, 320);
        for k in keys::page_keys(a, 320, false) {
            if k.now && k.bar.is_some() {
                assert!(
                    bar.iter().any(|(b, _)| *b == k.key),
                    "{what}: {} {bar:?}",
                    k.key
                );
            }
        }
        assert!(bar.iter().any(|(b, _)| *b == "s"), "{what}: {bar:?}");
    };
    for tab in Tab::ALL {
        let mut a = app();
        a.switch_tab(tab);
        a.move_to(0);
        check(&a, &format!("{tab:?}"));
        press(&mut a, KeyCode::Down);
        check(&a, &format!("{tab:?}, second row"));
        if a.d_does().is_some() {
            press(&mut a, KeyCode::Char('d'));
            check(&a, &format!("{tab:?}, marked"));
        }
    }
    // Narrow, search outlasts the panels' show and hide.
    let mut a = app();
    a.switch_tab(Tab::Installed);
    let bar = keys::bar(&a, 100);
    assert!(bar.iter().any(|(b, _)| *b == "s"), "{bar:?}");
}

#[test]
fn the_key_bar_shows_only_keys_that_work_here() {
    let mut app = app();
    // A bucket: no why, no frees, no path to copy.
    let out = render(&mut app, 160, 40);
    let bar = out.lines().rev().find(|l| l.contains("move")).unwrap();
    assert!(bar.contains("⏎ open"), "{bar}");
    assert!(
        !bar.contains("w why") && !bar.contains("f frees") && !bar.contains("y copy"),
        "{bar}"
    );
    // A root: all of them.
    to_roots(&mut app);
    let out = render(&mut app, 160, 40);
    let bar = out.lines().rev().find(|l| l.contains("move")).unwrap();
    assert!(
        bar.contains("w why") && bar.contains("f frees") && bar.contains("/ filter"),
        "{bar}"
    );
    // A path that is no root's target: why, but no frees.
    press(&mut app, KeyCode::Char('s'));
    for c in "ripgrep".chars() {
        press(&mut app, KeyCode::Char(c));
    }
    press(&mut app, KeyCode::Enter);
    let out = render(&mut app, 160, 40);
    let bar = out.lines().rev().find(|l| l.contains("move")).unwrap();
    assert!(bar.contains("w why") && !bar.contains("f frees"), "{bar}");
}

#[test]
fn the_key_bar_leaves_out_keys_that_would_stay_on_the_page() {
    let bar = |a: &mut App| {
        let out = render(a, 160, 40);
        out.lines()
            .rev()
            .find(|l| l.contains("move"))
            .unwrap()
            .to_string()
    };
    // w on a generation: its why page starts on it.
    let mut a = app();
    press(&mut a, KeyCode::Char('3'));
    press(&mut a, KeyCode::Char('w'));
    assert!(matches!(a.level().view, app::View::Why(_)));
    assert!(a.selected_path().is_some());
    assert!(!bar(&mut a).contains("w why"), "{}", bar(&mut a));
    // f on a root: its own path on its frees page.
    let mut a = app();
    to_roots(&mut a);
    press(&mut a, KeyCode::Char('f'));
    let d = a.data.clone().unwrap();
    let root = a.level().rows.iter().position(|r| {
        r.path()
            .is_some_and(|p| d.analysis.holders.iter().any(|h| h.target == p))
    });
    a.move_to(root.unwrap());
    assert!(!bar(&mut a).contains("f frees"), "{}", bar(&mut a));
    // Clean up, on a generation that is kept: nothing to tick.
    let mut a = cleanup_app();
    let kept = a.level().rows.iter().position(
        |r| matches!(r, app::Row::Gen(g) if a.choice(g).is_some_and(|c| c.kept.is_some())),
    );
    let page = render(&mut a, 160, 40);
    a.move_to(kept.expect(&page));
    let said = bar(&mut a);
    assert!(
        !said.contains("tick") && said.contains("a all older"),
        "{said}"
    );
    // In a narrow window a key that fits once a wider one went is back.
    let mut a = app();
    let narrow = render(&mut a, 60, 16);
    let said = narrow.lines().rev().find(|l| l.contains("move")).unwrap();
    // `s` goes before `c`, then comes back when `c` is gone.
    assert!(
        said.contains("s search") && !said.contains("c nix"),
        "{said}"
    );
    let mut a = cleanup_app();
    a.move_to(kept.unwrap());
    // No older generations: no a.
    a.choices.iter_mut().for_each(|c| c.older = false);
    assert!(!bar(&mut a).contains("a all older"), "{}", bar(&mut a));
}

#[test]
fn a_switches_between_direct_and_all_needs() {
    let mut app = app();
    // Off a needs page it only says where it works, and isn't offered.
    let bar = |out: &str| {
        out.lines()
            .rev()
            .find(|l| l.contains("move"))
            .unwrap()
            .to_string()
    };
    press(&mut app, KeyCode::Char('a'));
    assert_eq!(app.stack.len(), 1);
    assert!(!bar(&render(&mut app, 160, 40)).contains("a every level"));
    // The current system: 2 direct needs, and no others.
    to_roots(&mut app);
    press(&mut app, KeyCode::Enter);
    let depth = app.stack.len();
    let out = render(&mut app, 160, 40);
    assert!(out.contains("direct 2 · all 2"), "{out}");
    assert!(bar(&out).contains("a every level"), "{out}");
    // A running program's path isn't named twice.
    assert!(out.contains("glibc-2.40  (in use)"), "{out}");
    // glibc, which both lists have: the cursor stays on it.
    press(&mut app, KeyCode::Down);
    let on = app.selected_path();
    press(&mut app, KeyCode::Char('a'));
    assert_eq!(app.stack.len(), depth);
    assert_eq!(app.level().rows.len(), 2);
    assert_eq!(app.selected_path(), on);
    assert!(bar(&render(&mut app, 160, 40)).contains("a direct only"));
    press(&mut app, KeyCode::Char('c'));
    let menu = render(&mut app, 160, 50);
    assert!(menu.contains("nix path-info -r"), "{menu}");
    assert!(menu.contains("nix-trek closure"), "{menu}");
    press(&mut app, KeyCode::Esc);
    // Narrow still shows both modes.
    assert!(render(&mut app, 80, 30).contains("all 2"));
    press(&mut app, KeyCode::Char('a'));
    assert_eq!(app.level().rows.len(), 2);
    press(&mut app, KeyCode::Esc);
    assert_eq!(app.stack.len(), depth - 1);
}

/// The inspector's "biggest" listed "9.7 GiB nix-trek (source)" three
/// times: lookalikes now carry the start of their hash, as home's do.
#[test]
fn the_biggest_garbage_tells_lookalikes_apart() {
    use trek_core::store::{RawPath, Snapshot};
    let raw = |c: char, size: u64| RawPath {
        came_from: Default::default(),
        name: format!("{}-moo-1", c.to_string().repeat(32)),
        nar_size: size,
        registration_time: 0,
        deriver: None,
        references: vec![],
    };
    let snap = Snapshot::from_raw(vec![raw('a', 4096), raw('b', 2048)], &[]);
    let d = trek_core::load::Loaded::from_parts(snap, vec![], trek_core::fixture::system());
    let mut a = App::new_with(d, Theme::new(true, true));
    a.rebuild_rows();
    a.switch_tab(Tab::Space);
    let at = a
        .level()
        .rows
        .iter()
        .position(|r| *r == app::Row::Bucket(app::Bucket::Garbage));
    a.move_to(at.unwrap());
    let s = render(&mut a, 160, 40);
    assert!(
        s.contains("moo-1  aaaa…") && s.contains("moo-1  bbbb…"),
        "{s}"
    );
}

#[test]
fn b_opens_what_building_takes() {
    use trek_core::store::{RawPath, Snapshot};
    let name = |c: char, n: &str| format!("{}-{n}", c.to_string().repeat(32));
    let raw = |c: char, n: &str, refs: Vec<String>| RawPath {
        came_from: Default::default(),
        name: name(c, n),
        nar_size: 2048,
        registration_time: 0,
        deriver: None,
        references: refs,
    };
    let snap = Snapshot::from_raw(
        vec![
            raw('a', "moo-1", vec![]),
            raw(
                'b',
                "moo-1.drv",
                vec![name('c', "gcc.drv"), name('f', "moo.patch")],
            ),
            raw('c', "gcc.drv", vec![name('d', "bash.drv")]),
            raw('d', "bash.drv", vec![]),
            raw('f', "moo.patch", vec![]),
        ],
        &[(name('b', "moo-1.drv"), name('a', "moo-1"))],
    );
    let d = trek_core::load::Loaded::from_parts(snap, vec![], trek_core::fixture::system());
    let mut app = App::new_with(d, Theme::new(true, true));
    app.rebuild_rows();
    press(&mut app, KeyCode::Char('s'));
    for c in "moo-1".chars() {
        press(&mut app, KeyCode::Char(c));
    }
    press(&mut app, KeyCode::Enter);
    let is = |app: &App, n: &str| {
        let d = app.data.as_ref().unwrap();
        app.selected_path()
            .is_some_and(|p| d.snapshot.display_name(p) == n)
    };
    while !is(&app, "moo-1") {
        press(&mut app, KeyCode::Down);
    }
    assert!(app.can_build());
    press(&mut app, KeyCode::Char('b'));
    let out = render(&mut app, 160, 40);
    assert!(
        out.contains("BUILDING moo-1 NEEDS   direct 2 · all 3"),
        "{out}"
    );
    assert!(
        out.contains("other recipes (1)") && out.contains("plain files (1)"),
        "{out}"
    );
    assert!(!out.contains("bash"), "{out}");
    press(&mut app, KeyCode::Char('a'));
    let out = render(&mut app, 160, 40);
    assert!(out.contains("bash.drv"), "{out}");
    press(&mut app, KeyCode::Char('c'));
    let menu = render(&mut app, 160, 50);
    assert!(menu.contains("derivation show"), "{menu}");
    assert!(menu.contains("--valid-derivers"), "{menu}");
    assert!(menu.contains("nix-trek closure --build"), "{menu}");
    press(&mut app, KeyCode::Esc);
    // Enter on a recipe goes down into that build; no `b` on a recipe.
    assert!(is(&app, "bash.drv") || is(&app, "gcc.drv"));
    assert!(!app.can_build());
    while !is(&app, "gcc.drv") {
        press(&mut app, KeyCode::Down);
    }
    press(&mut app, KeyCode::Enter);
    let out = render(&mut app, 160, 40);
    assert!(
        out.contains("BUILDING gcc NEEDS   direct 1 · all 1"),
        "{out}"
    );
}

#[test]
fn home_fills_every_size_and_leads_on() {
    let mut a = app();
    press(&mut a, KeyCode::Char('1'));
    for (w, h) in [
        (60, 16),
        (80, 24),
        (100, 30),
        (137, 41),
        (150, 45),
        (200, 55),
        (320, 75),
    ] {
        let s = render(&mut a, w, h);
        assert!(s.contains("your Nix store"), "{s}");
        assert!(s.contains("391 MiB of garbage to clean up"), "{s}");
        assert!(!s.contains("inspector"), "{s}");
        // No dead space: what isn't text or a box is the gap between.
        let mut term = Terminal::new(TestBackend::new(w, h)).unwrap();
        term.draw(|f| ui::draw(f, &mut a)).unwrap();
        let buf = term.backend().buffer();
        let full = buf
            .content
            .iter()
            .filter(|c| c.symbol() != " " || c.bg != ratatui::style::Color::Reset)
            .count();
        let share = full * 100 / buf.content.len();
        assert!(share >= 40, "{w}x{h} is only {share}% full:\n{s}");
    }
    // Only the status lines are selected; on the last, the generations
    // are in view at any size.
    press(&mut a, KeyCode::End);
    assert!(matches!(a.selected_row(), Some(app::Row::Insight(_))));
    for (w, h) in [(60, 16), (80, 24), (137, 41), (320, 75)] {
        // alice's 7, the oldest kept: 1 to 6 are gone.
        let s = render(&mut a, w, h);
        assert!(s.contains("oldest kept"), "{w}x{h}\n{s}");
    }
    // Enter on a status line shows more of it, in this tab, and
    // one esc is back where it was.
    press(&mut a, KeyCode::Home);
    press(&mut a, KeyCode::Enter);
    press(&mut a, KeyCode::Esc);
    assert_eq!((a.tab, a.stack.len()), (Tab::Home, 1));
    assert!(matches!(a.selected_row(), Some(app::Row::Insight(0))));
    press(&mut a, KeyCode::Enter);
    assert_eq!(a.tab, Tab::Home);
    let s = render(&mut a, 130, 40);
    assert!(s.contains("home › clean up"), "{s}");
    assert!(s.contains("everything that would go"), "{s}");
    // The headline is in the header everywhere else.
    assert!(s.lines().next().unwrap().contains("391 MiB garbage"), "{s}");
}

#[test]
fn home_scrolled_says_where_the_cursor_is() {
    let mut a = app();
    // Profiles enough that home scrolls even at 60x16.
    for _ in 0..6 {
        let p = a.history[0].clone();
        a.history.push(p);
    }
    press(&mut a, KeyCode::Char('2'));
    press(&mut a, KeyCode::Char('1'));
    let items = a.level().rows.iter().filter(|r| r.selectable()).count();
    // Scrolled to the end, it says there's more above.
    press(&mut a, KeyCode::End);
    let s = render(&mut a, 60, 16);
    assert!(s.contains(&format!(" {items}/{items} ")), "{s}");
    press(&mut a, KeyCode::Home);
    let s = render(&mut a, 60, 16);
    assert!(s.contains(&format!("↓ 1/{items}")), "{s}");
}

#[test]
fn home_glances_then_says_only_what_the_selected_means() {
    let mut a = app();
    press(&mut a, KeyCode::Char('1'));
    let d = a.data.clone().unwrap();
    let all = trek_core::insights::insights(&d, &a.history);
    assert!(all.len() >= 2, "{all:?}");
    // The start of what each says, as it's wrapped on screen.
    let opening = |i: usize| {
        all[i]
            .detail
            .split(' ')
            .take(4)
            .collect::<Vec<_>>()
            .join(" ")
    };
    let s = render(&mut a, 137, 41);
    for label in ["system ", "store ", "history "] {
        assert!(s.contains(label), "{label}: {s}");
    }
    // The fixture's generations have no dates, so no "newest".
    assert!(s.contains("history  3 generations"), "{s}");
    // Every headline, and only the selected one's meaning.
    assert!(all.iter().all(|i| s.contains(&i.title)), "{s}");
    assert!(s.contains(&opening(0)), "{s}");
    assert!(!s.contains(&opening(1)), "{s}");
    press(&mut a, KeyCode::Down);
    let s = render(&mut a, 137, 41);
    assert!(!s.contains(&opening(0)) && s.contains(&opening(1)), "{s}");
    // With no room for it, no glance: the items come first.
    assert!(!render(&mut a, 80, 24).contains("history "));
}

#[test]
fn home_looks_the_same_whatever_i_did_elsewhere() {
    let mut a = app();
    press(&mut a, KeyCode::Char('1'));
    let before = render(&mut a, 100, 30);
    let narrow = render(&mut a, 60, 16);
    for on in [false, true] {
        a.inspector = Some(on);
        assert_eq!(render(&mut a, 100, 30), before);
        assert_eq!(render(&mut a, 60, 16), narrow);
    }
    assert!(before.contains("biggest paths"), "{before}");
}

#[test]
fn every_page_draws_at_every_size_in_colour_and_without() {
    for color in [true, false] {
        let mut a = App::new_with(trek_core::fixture::loaded(), Theme::new(color, color));
        a.rebuild_rows();
        for keys in [
            "", "2", "3", "4", "1\n", "2\n", "2w", "3\n", "3f", "3w", "4\n", "/fire\n", "/fire\nb",
        ] {
            a.switch_tab(Tab::Space);
            a.switch_tab(Tab::Home);
            a.stack.truncate(1);
            a.move_to(0);
            for c in keys.chars() {
                press(
                    &mut a,
                    match c {
                        '\n' => KeyCode::Enter,
                        c => KeyCode::Char(c),
                    },
                );
            }
            for (w, h) in [
                (60, 16),
                (80, 24),
                (97, 23),
                (137, 41),
                (180, 44),
                (320, 75),
            ] {
                render(&mut a, w, h);
            }
        }
    }
}

fn search_for(q: &str) -> App {
    let mut a = app();
    let l = trek_core::nixpkgs::Packages::sample();
    a.list = find::List::Ready(std::sync::Arc::new(l));
    press(&mut a, KeyCode::Char('s'));
    q.chars().for_each(|c| press(&mut a, KeyCode::Char(c)));
    press(&mut a, KeyCode::Enter);
    a
}

#[test]
fn search_finds_a_command_in_nixpkgs_and_how_to_get_it() {
    let mut a = search_for("pg_isready");
    let s = render(&mut a, 137, 41);
    for want in [
        "in your store  0 results",
        "all of nixpkgs  2 results · today's list",
        "○ postgresql 18.7",
        "has the command pg_isready",
        "how to get postgresql",
        "nix shell 'nixpkgs#postgresql' --command pg_isready",
        "environment.systemPackages = [ pkgs.postgresql ];",
        "not installed here",
    ] {
        assert!(s.contains(want), "{want}:\n{s}");
    }
    // Enter and c both offer the commands, to copy.
    for k in [KeyCode::Enter, KeyCode::Char('c')] {
        press(&mut a, k);
        let m = a.command.as_ref().unwrap();
        let labels: Vec<_> = m.items.iter().map(|i| i.label).collect();
        assert_eq!(labels, ["run", "shell", "profile", "config", "config"]);
        let s = render(&mut a, 137, 41);
        assert!(s.contains("the Nix commands"), "{s}");
        press(&mut a, KeyCode::Esc);
    }
    // Keys for store paths have nothing to say about it.
    for k in ['w', 'f', 'b'] {
        press(&mut a, KeyCode::Char(k));
    }
    for (w, h) in [(60, 16), (80, 24), (320, 75)] {
        let s = render(&mut a, w, h);
        assert!(s.contains("nixpkgs#postgresql"), "{w}x{h}:\n{s}");
    }
    // Where not all of them fit, it says how many there are.
    assert!(render(&mut a, 60, 16).contains("copy one of all 5"));
    assert!(render(&mut a, 137, 41).contains("copy one of these"));
}

#[test]
fn more_found_than_a_page_holds_says_how_many_it_shows() {
    let mut a = search_for("fire");
    let link = |shown, all| app::Row::Link(app::Link::AllFound(shown, all));
    a.stack.last_mut().unwrap().rows = vec![link(500, 1_769)];
    let s = render(&mut a, 100, 30);
    assert!(
        s.contains("show more of them") && s.contains("500 of 1,769"),
        "{s}"
    );
    a.stack.last_mut().unwrap().rows = vec![link(40, 40)];
    let s = render(&mut a, 100, 30);
    assert!(s.contains("show them all") && s.contains(" 40"), "{s}");
}

#[test]
fn search_tells_a_recipe_from_the_program() {
    let mut a = App::new_with(
        trek_core::fixture::with_a_lone_recipe(),
        Theme::new(true, true),
    );
    a.rebuild_rows();
    let l = trek_core::nixpkgs::Packages::sample();
    a.list = find::List::Ready(std::sync::Arc::new(l));
    press(&mut a, KeyCode::Char('s'));
    "vimpager"
        .chars()
        .for_each(|c| press(&mut a, KeyCode::Char(c)));
    press(&mut a, KeyCode::Enter);
    // Only its recipe is here: what you were after is in nixpkgs.
    assert!(matches!(a.selected_row(), Some(app::Row::Found(..))));
    let s = render(&mut a, 137, 41);
    let row = s.lines().find(|l| l.contains("vimpager-2.06.drv")).unwrap();
    assert!(row.contains("recipe"), "{s}");
    press(&mut a, KeyCode::Up);
    let s = render(&mut a, 137, 41);
    assert!(s.contains("a recipe, not the program"), "{s}");
}

#[test]
fn a_recipe_with_a_long_name_still_says_so() {
    let mut a = App::new_with(
        trek_core::fixture::with_a_lone_recipe(),
        Theme::new(true, true),
    );
    a.rebuild_rows();
    press(&mut a, KeyCode::Char('s'));
    "hyprland"
        .chars()
        .for_each(|c| press(&mut a, KeyCode::Char(c)));
    press(&mut a, KeyCode::Enter);
    for (w, h) in [(60, 16), (80, 24), (100, 30), (137, 41)] {
        let s = render(&mut a, w, h);
        let row = s.lines().find(|l| l.contains("● xdg-")).expect(&s);
        assert!(row.contains(".drv  recipe"), "{w}x{h}:\n{s}");
    }
}

#[test]
fn search_says_what_would_stop_a_package() {
    let mut a = search_for("xnest");
    while !matches!(a.selected_row(), Some(app::Row::Found(..))) {
        press(&mut a, KeyCode::Down);
    }
    let s = render(&mut a, 137, 41);
    let row = s.lines().find(|l| l.contains("○ xnest 1.0")).unwrap();
    assert!(row.contains("▲ not for this machine"), "{s}");
    // Small: there's no room for the details, but this stays.
    for (w, h) in [(60, 16), (80, 24)] {
        let s = render(&mut a, w, h);
        assert!(s.contains("▲ Not made for this kind"), "{w}x{h}:\n{s}");
    }
}

#[test]
fn search_shows_both_and_says_what_you_have() {
    // ripgrep 14 is in the fixture's store; the list has 15.
    let mut a = search_for("ripgrep");
    let s = render(&mut a, 137, 41);
    assert!(s.contains("● ripgrep-14.1.1"), "{s}");
    assert!(s.contains("○ ripgrep 15.1.0"), "{s}");
    let row = s.lines().find(|l| l.contains("○ ripgrep 15.1.0")).unwrap();
    assert!(!row.contains("in your store"), "{s}");
    assert!(matches!(a.selected_row(), Some(app::Row::Path(_))));
    // Another version: said so, not "not installed".
    while !matches!(a.selected_row(), Some(app::Row::Found(..))) {
        press(&mut a, KeyCode::Down);
    }
    let s = render(&mut a, 137, 41);
    assert!(
        s.contains("○ your store has 14.1.1, not this version"),
        "{s}"
    );
}

#[test]
fn u_without_a_list_gets_one() {
    let mut a = search_for("ripgrep");
    a.list = find::List::Missing;
    a.pretend = false;
    a.rebuild_rows();
    press(&mut a, KeyCode::Char('u'));
    // It starts, where the row that offers it would have.
    assert_eq!(a.toast, None);
    let started = a.fetching.clone().expect("u starts the download");
    let s = render(&mut a, 137, 41);
    assert!(s.contains("→ downloading the list… 0%"), "{s}");
    assert!(!s.contains("search nixpkgs too"), "{s}");
    // Again, or the row, while it runs: still the one download.
    press(&mut a, KeyCode::Char('u'));
    let said = a.toast.as_ref().map(|(s, _)| s.as_str());
    assert_eq!(said, Some("already getting the list of nixpkgs"));
    a.get_list();
    let now = a.fetching.as_ref().unwrap();
    assert!(std::sync::Arc::ptr_eq(&started, now));
}

#[test]
fn without_a_list_search_offers_one() {
    let mut a = search_for("ripgrep");
    a.list = find::List::Missing;
    a.rebuild_rows();
    press(&mut a, KeyCode::Char('G'));
    // Whole, where the list is narrowest.
    for (w, h) in [
        (60, 16),
        (80, 24),
        (100, 30),
        (112, 30),
        (125, 40),
        (137, 41),
        (320, 75),
    ] {
        let s = render(&mut a, w, h);
        let all = "→ search nixpkgs too: downloads 12 MB, once";
        assert!(s.contains(all), "{w}x{h}:\n{s}");
    }
    let s = render(&mut a, 137, 41);
    assert!(s.contains("From channels.nixos.org"), "{s}");
    // It failed: say why, and leave the way to try again.
    a.list_error = Some("couldn't download: no network".into());
    a.rebuild_rows();
    let s = render(&mut a, 137, 41);
    assert!(s.contains("no network"), "{s}");
    assert!(s.contains("→ search nixpkgs too"), "{s}");
    // An old one says so.
    let mut l = trek_core::nixpkgs::Packages::sample();
    l.checked -= 9 * 86_400;
    a.list_error = None;
    a.on_msg(app::Msg::List(Ok(Box::new(l))));
    let s = render(&mut a, 137, 41);
    assert!(s.contains("list from 9 days ago"), "{s}");
    assert!(s.contains("→ update the list"), "{s}");
    // Narrow, the heading has no room for it: the row that gets a newer
    // one says it.
    let s = render(&mut a, 100, 30);
    let row = s.lines().find(|l| l.contains("→ update the list")).unwrap();
    assert!(row.contains("list from 9 days ago"), "{s}");
    let row = s.lines().find(|l| l.contains("all of nixpkgs")).unwrap();
    assert!(!row.contains("9 days"), "said once:\n{s}");
}

/// The next page, with a config to preview.
fn next_app() -> App {
    let mut a = app();
    a.config = Some(trek_core::installed::Config::File);
    press(&mut a, KeyCode::Char('3'));
    // The cursor is on what there is; next is above it.
    assert!(matches!(a.selected_row(), Some(app::Row::Gen(_))));
    press(&mut a, KeyCode::Up);
    assert_eq!(a.selected_row(), Some(&app::Row::Link(app::Link::Next)));
    let s = render(&mut a, 137, 41);
    assert!(s.contains("Press Enter to check for updates"), "{s}");
    press(&mut a, KeyCode::Enter);
    a
}

#[test]
fn a_refresh_elsewhere_keeps_what_is_being_worked_out() {
    let mut a = next_app();
    // What there is to preview, and one of them being read.
    let check = trek_core::update::Check::sample();
    answer(&mut a, update::Answer::Check(Ok(check)));
    let at = a
        .level()
        .rows
        .iter()
        .position(|r| matches!(r, app::Row::Link(app::Link::Preview(_))));
    a.move_to(at.unwrap());
    press(&mut a, KeyCode::Enter);
    assert!(a.update.busy());
    press(&mut a, KeyCode::Char('2'));
    press(&mut a, KeyCode::Char('r'));
    assert!(a.update.busy());
    // So another waits for it.
    press(&mut a, KeyCode::Char('3'));
    let next = a
        .level()
        .rows
        .iter()
        .position(|r| matches!(r, app::Row::Link(app::Link::Preview(1))));
    a.move_to(next.unwrap());
    press(&mut a, KeyCode::Enter);
    let said = a.toast.as_ref().map(|(s, _)| s.as_str());
    assert_eq!(
        said,
        Some("wait for the one being read: one is read at a time")
    );
}

/// Next with what there is to preview, and the first being read.
fn next_reading() -> (App, String) {
    let mut a = next_app();
    let check = trek_core::update::Check::sample();
    answer(&mut a, update::Answer::Check(Ok(check)));
    let at = a
        .level()
        .rows
        .iter()
        .position(|r| matches!(r, app::Row::Link(app::Link::Preview(_))));
    a.move_to(at.unwrap());
    press(&mut a, KeyCode::Enter);
    assert!(a.update.busy());
    let name = a.update.target().unwrap().name;
    (a, name)
}

#[test]
fn a_refresh_elsewhere_reaches_next_once_the_work_is_done() {
    let (mut a, name) = next_reading();
    press(&mut a, KeyCode::Char('2'));
    press(&mut a, KeyCode::Char('r'));
    assert!(a.update.check.is_some());
    answer(
        &mut a,
        update::Answer::preview(name, Ok(trek_core::update::Preview::default())),
    );
    assert!(!a.update.busy() && a.update.check.is_none());
    // Back on the page, it offers to look, as if for the first time.
    press(&mut a, KeyCode::Char('3'));
    let s = render(&mut a, 137, 41);
    assert!(s.contains("→ check for updates "), "{s}");
}

#[test]
fn a_refresh_elsewhere_waits_while_next_is_on_screen() {
    let (mut a, name) = next_reading();
    press(&mut a, KeyCode::Char('2'));
    press(&mut a, KeyCode::Char('r'));
    press(&mut a, KeyCode::Char('3'));
    // What arrives while you look stays on screen.
    answer(
        &mut a,
        update::Answer::preview(name, Ok(trek_core::update::Preview::default())),
    );
    assert!(a.update.check.is_some() && a.update.target().is_some());
    // Opened again, the page looks for updates again.
    press(&mut a, KeyCode::Esc);
    press(&mut a, KeyCode::Up);
    assert_eq!(a.selected_row(), Some(&app::Row::Link(app::Link::Next)));
    press(&mut a, KeyCode::Enter);
    assert!(a.update.busy() && a.update.target().is_none());
}

fn answer(a: &mut App, x: update::Answer) {
    // The rounds so far: one, from opening the page.
    a.on_msg(app::Msg::Update(1, Box::new(x)));
}

#[test]
fn a_reload_leaves_the_cursor_on_the_sharing_map() {
    let mut a = app();
    to_roots(&mut a);
    while !matches!(a.selected_row(), Some(app::Row::Group(_))) {
        press(&mut a, KeyCode::Down);
    }
    let on = a.selected_row().cloned();
    // The sharing map is worked out again, after the rest.
    a.reload_with(trek_core::fixture::loaded());
    assert_ne!(a.selected_row(), on.as_ref());
    a.finish_sharing();
    assert_eq!(a.selected_row(), on.as_ref());
}

#[test]
fn next_says_when_it_guessed_which_nixpkgs() {
    let mut a = next_app();
    let mut check = trek_core::update::Check::sample();
    check.have.of_several = vec!["nixpkgs-stable".into(), "nixpkgs-unstable".into()];
    answer(&mut a, update::Answer::Check(Ok(check)));
    let s = render(&mut a, 60, 16);
    assert!(
        s.contains("▲ a guess: nixpkgs-stable, one of 2 in your flake"),
        "{s}"
    );
}

#[test]
fn next_says_when_the_channel_is_the_versions_guess() {
    let mut a = next_app();
    let mut check = trek_core::update::Check::sample();
    answer(&mut a, update::Answer::Check(Ok(check.clone())));
    let s = render(&mut a, 137, 41);
    assert!(!s.contains("root's channel list"), "{s}");
    check.have.channel_guessed = true;
    answer(&mut a, update::Answer::Check(Ok(check)));
    let s = render(&mut a, 320, 75);
    let said = "▲ couldn't read root's channel list: assuming nixos-25.11 \
                (a -small channel would look the same)";
    assert!(s.contains(said), "{s}");
    for (w, h) in [(60, 16), (80, 24), (100, 30), (137, 41)] {
        let s = render(&mut a, w, h);
        assert!(s.contains("▲ couldn't read root's"), "{w}x{h}\n{s}");
    }
    // Cut on screen, all of it is in the inspector.
    let said = &said["▲ ".len()..];
    assert!(a.level().rows.contains(&app::Row::Said(said.into())));
}

#[test]
fn next_says_what_it_couldnt_ask_and_offers_the_rest() {
    let mut a = next_app();
    let mut check = trek_core::update::Check::sample();
    check.unreached =
        vec!["couldn't ask about nixos-unstable: channels.nixos.org answered 503".into()];
    check
        .targets
        .retain(|t| t.kind != trek_core::update::Kind::Unstable);
    answer(&mut a, update::Answer::Check(Ok(check)));
    let s = render(&mut a, 137, 41);
    assert!(s.contains("▲ couldn't ask about nixos-unstable"), "{s}");
    assert!(s.contains("→ NixOS 26.11"), "{s}");
    // All of it, cut on screen, is in the inspector.
    let said = "couldn't ask about nixos-unstable: channels.nixos.org answered 503";
    assert!(a.level().rows.contains(&app::Row::Said(said.into())));
}

#[test]
fn the_next_generation_shows_before_it_is_made() {
    use trek_core::update::{Change, Check, Preview};
    let mut a = next_app();
    assert!(a.update.busy());
    let s = render(&mut a, 137, 41);
    assert!(s.contains("generations › next"), "{s}");
    assert!(s.contains("asking what the latest is"), "{s}");
    answer(&mut a, update::Answer::Check(Ok(Check::sample())));
    let s = render(&mut a, 137, 41);
    for want in [
        "nixos-25.11 · b6018f87da91",
        "preview changes  nothing gets installed",
        "→ your config edits",
        "→ the latest nixos-25.11",
        "→ NixOS 26.11",
        "→ unstable",
        "Nothing is built or installed",
    ] {
        assert!(s.contains(want), "{want}:\n{s}");
    }
    // What unstable means, before choosing it.
    press(&mut a, KeyCode::Down);
    press(&mut a, KeyCode::Down);
    press(&mut a, KeyCode::Down);
    let s = render(&mut a, 137, 41);
    assert!(s.contains("Going back can be awkward"), "{s}");
    press(&mut a, KeyCode::Up);
    press(&mut a, KeyCode::Up);
    press(&mut a, KeyCode::Enter);
    let s = render(&mut a, 137, 41);
    assert!(s.contains("reading your config against it"), "{s}");
    // While it is, another has to wait, and is told so.
    press(&mut a, KeyCode::Down);
    press(&mut a, KeyCode::Enter);
    let said = a.toast.as_ref().map(|(s, _)| s.as_str());
    assert_eq!(
        said,
        Some("wait for the one being read: one is read at a time")
    );
    // So do looking again, and what it would take.
    for ask in [App::look_for_update, App::work_out_cost] {
        a.toast = None;
        ask(&mut a);
        let said = a.toast.as_ref().map(|(s, _)| s.as_str());
        assert_eq!(
            said,
            Some("wait for the one being read: one is read at a time")
        );
    }
    let change = |name: &str, old: Option<&str>, new: Option<&str>, yours| Change {
        name: name.into(),
        old: old.map(String::from),
        new: new.map(String::from),
        yours,
        origin: None,
        dependency: false,
        inside: None,
        brought: vec![],
        bytes: None,
        via: None,
        was_there: false,
        bytes_before: None,
        bytes_after: None,
        path: None,
    };
    let p = Preview {
        changes: vec![
            change("firefox", Some("146.0"), Some("147.0"), Some(true)),
            change("dbus-broker", None, Some("37"), Some(false)),
            change("nano", Some("8.7"), None, Some(false)),
        ],
        same: 5,
        yours_same: 1,
        kernel: Some(("6.12".into(), "6.18".into())),
        warnings: vec!["'services.foo' has been renamed".into()],
        ..Preview::default()
    };
    let done = update::Answer::preview("nixos-25.11".into(), Ok(p));
    answer(&mut a, done);
    // Its card says it can be undone.
    let targets = a.update.targets();
    let i = targets
        .iter()
        .position(|t| t.name == "nixos-25.11")
        .unwrap();
    let card = update::target_card(&a, i, 40);
    let card: Vec<String> = card.iter().map(|l| l.line.to_string()).collect();
    assert!(
        card.join(" ").contains("so you can go back to it"),
        "{card:?}"
    );
    let s = render(&mut a, 137, 41);
    for want in [
        "needs a restart: kernel 6.12 → 6.18",
        "your packages  1 would change",
        "~ firefox",
        "146.0 → 147.0  major",
        "everything else  2 would change",
        "+ dbus-broker",
        "new, 37",
        "8.7, gone",
        "▲ 'services.foo' has been renamed",
    ] {
        assert!(s.contains(want), "{want}:\n{s}");
    }
    // Every row can be stood on, at any size.
    for (w, h) in [(60, 16), (80, 24), (137, 41), (320, 75)] {
        press(&mut a, KeyCode::Home);
        for _ in 0..8 {
            render(&mut a, w, h);
            press(&mut a, KeyCode::Down);
        }
    }
    press(&mut a, KeyCode::Char('c'));
    let m = a.command.as_ref().unwrap();
    let commands: Vec<_> = m
        .items
        .iter()
        .filter_map(|i| i.shown.command.clone())
        .collect();
    assert!(
        commands.contains(&"sudo nixos-rebuild switch --upgrade".into()),
        "{commands:?}"
    );
}

#[test]
fn your_edits_show_before_a_rebuild() {
    use trek_core::rebuild::{Piece, PieceKind, Rebuild, What};
    use trek_core::update::Preview;
    let mut a = next_app();
    // While it looks for updates, too.
    press(&mut a, KeyCode::Enter);
    let s = render(&mut a, 137, 41);
    assert!(s.contains("reading your config…"), "{s}");
    let piece = |kind, name: &str, what| Piece {
        kind,
        name: name.into(),
        what,
        on_change: None,
    };
    let p = Preview {
        rebuild: Some(Rebuild {
            applied: Some(false),
            pieces: vec![
                piece(PieceKind::Service, "sshd.service", What::Added),
                piece(PieceKind::File, "hosts", What::Changed),
            ],
            unknown_to_git: vec!["new.nix".into(), "my host.nix".into()],
            unknown_to_git_total: 5,
        }),
        ..Preview::default()
    };
    // The command to add one can be run as it is.
    let said = update::changes(&p, &[], false);
    let said = said.iter().filter_map(|r| match r {
        app::Row::Said(s) => Some(s.as_str()),
        _ => None,
    });
    assert!(said.clone().any(|s| s.ends_with("git add new.nix")));
    assert!(said.clone().any(|s| s.ends_with("git add 'my host.nix'")));
    // Those not named are counted.
    assert!(
        said.clone()
            .any(|s| s == "+ 3 more files Git doesn't know: git status lists them all")
    );
    answer(&mut a, update::Answer::preview("rebuild".into(), Ok(p)));
    let s = render(&mut a, 137, 41);
    for want in [
        "new.nix: Git doesn't know this file",
        "services  1 would change",
        "+ sshd.service",
        "files in /etc  1 would change",
        "~ hosts",
    ] {
        assert!(s.contains(want), "{want}:\n{s}");
    }
    for (w, h) in [(60, 16), (137, 41)] {
        press(&mut a, KeyCode::Home);
        for _ in 0..8 {
            render(&mut a, w, h);
            press(&mut a, KeyCode::Down);
            press(&mut a, KeyCode::Char('c'));
            press(&mut a, KeyCode::Esc);
        }
    }
    // What it would take, once asked.
    press(&mut a, KeyCode::Home);
    press(&mut a, KeyCode::Down);
    press(&mut a, KeyCode::Down);
    assert_eq!(a.selected_row(), Some(&app::Row::Link(app::Link::Cost)));
    press(&mut a, KeyCode::Enter);
    assert!(a.update.busy() && render(&mut a, 137, 41).contains("asking Nix…"));
    let c = trek_core::cost::Cost {
        download_bytes: 5 << 20,
        disk_bytes: 3 << 30,
        downloads: 2,
        after_cleanup_bytes: Some(1 << 29),
        old_kept_bytes: 3 << 20,
        old_kept_by: vec![trek_core::roots::Category::BuildResults],
        sources: vec!["VSCode_1.106.2_linux-x64.tar.gz".into()],
        compile: vec!["cuda-12".into()],
        written: 9,
        free_bytes: Some(1 << 30),
        dependencies: vec![trek_core::update::Change {
            name: "mesa".into(),
            old: Some("26.3.1".into()),
            new: Some("26.3.2".into()),
            yours: None,
            origin: None,
            dependency: true,
            inside: None,
            brought: vec![],
            bytes: None,
            via: None,
            was_there: false,
            bytes_before: None,
            bytes_after: None,
            path: None,
        }],
        rebuilt: 3,
        rebuilt_names: vec!["a".into(), "b".into(), "c".into()],
        whole: None,
    };
    let asked = a.update.cost_asked();
    answer(
        &mut a,
        update::Answer::cost("rebuild".into(), asked, Ok(c.clone())),
    );
    let s = render(&mut a, 137, 41);
    for want in [
        "download       5.0 MiB and 1 file from elsewhere",
        "disk space     3.0 GiB at first",
        "after cleanup  about 512 MiB more than now",
        "old versions   3.0 MiB stay (builds)",
        "free now       1.0 GiB",
        "to compile     1 package",
        "▲ There isn't room for it",
        "▲ cuda-12: this machine would compile it",
        "packages  1 would change",
        "mesa",
        "and 3 packages at the version you have, rebuilt",
    ] {
        assert!(s.contains(want), "{want}:\n{s}");
    }
    // Asking again reads it again: it may have been edited.
    press(&mut a, KeyCode::Home);
    press(&mut a, KeyCode::Enter);
    assert!(a.update.busy());
    let p = Preview {
        rebuild: Some(Rebuild {
            applied: Some(true),
            ..Rebuild::default()
        }),
        ..Preview::default()
    };
    answer(&mut a, update::Answer::preview("rebuild".into(), Ok(p)));
    let s = render(&mut a, 137, 41);
    assert!(s.contains("nothing to rebuild"), "{s}");
}

#[test]
fn a_change_to_the_system_isnt_your_profiles_package() {
    use trek_core::installed::{Item, Kind as Group, Place};
    use trek_core::update::{Change, Preview};
    let place = |kind, name: &str, path| Place {
        kind,
        title: String::new(),
        note: None,
        items: vec![Item {
            name: name.into(),
            version: "1".into(),
            path: Some(path),
            paths: vec![path],
            bytes: 1,
            takes: 1,
            origin: None,
            wraps: None,
        }],
    };
    // ripgrep is in your profile; the config adds it to the system.
    let places = [
        place(Group::Yours, "ripgrep", 7),
        place(Group::Config, "git", 8),
    ];
    let change = |name: &str, old: Option<&str>| Change {
        name: name.into(),
        old: old.map(String::from),
        new: Some("2".into()),
        yours: Some(true),
        origin: None,
        dependency: false,
        inside: None,
        brought: vec![],
        bytes: None,
        via: None,
        was_there: false,
        bytes_before: None,
        bytes_after: None,
        path: None,
    };
    let p = Preview {
        changes: vec![change("ripgrep", None), change("git", Some("1"))],
        ..Preview::default()
    };
    let rows = update::changes(&p, &places, false);
    let at: Vec<_> = rows
        .iter()
        .filter_map(|r| match r {
            app::Row::Change(i, at) => Some((*i, *at)),
            _ => None,
        })
        .collect();
    assert!(
        at.contains(&(0, None)) && at.contains(&(1, Some(8))),
        "{at:?}"
    );
    // Between two generations of your profile, it's that one, when
    // what's installed is the newer one's version (1 → 2: it's 1)…
    let rows = update::changes(&p, &places, true);
    assert!(rows.contains(&app::Row::Change(0, None)), "{rows:?}");
    // …and only then.
    let mut p = p;
    p.changes[0].new = Some("1".into());
    let rows = update::changes(&p, &places, true);
    assert!(rows.contains(&app::Row::Change(0, Some(7))), "{rows:?}");
}

#[test]
fn a_cost_of_the_config_before_an_edit_is_dropped() {
    use trek_core::rebuild::Rebuild;
    use trek_core::update::Preview;
    let mut a = next_app();
    let p = Preview {
        changes: vec![trek_core::update::Change {
            name: "jq".into(),
            old: None,
            new: Some("1.8".into()),
            yours: Some(true),
            origin: None,
            dependency: false,
            inside: None,
            brought: vec![],
            bytes: None,
            via: None,
            was_there: false,
            bytes_before: None,
            bytes_after: None,
            path: None,
        }],
        rebuild: Some(Rebuild {
            applied: Some(false),
            ..Rebuild::default()
        }),
        ..Preview::default()
    };
    press(&mut a, KeyCode::Enter);
    answer(
        &mut a,
        update::Answer::preview("rebuild".into(), Ok(p.clone())),
    );
    // Worked out unasked, once the changes are listed.
    assert!(a.update.busy());
    let asked = a.update.cost_asked();
    // Edited, and read again while the cost is worked out.
    press(&mut a, KeyCode::Home);
    press(&mut a, KeyCode::Enter);
    answer(&mut a, update::Answer::preview("rebuild".into(), Ok(p)));
    let old = trek_core::cost::Cost {
        compile: vec!["cuda-12".into()],
        ..Default::default()
    };
    answer(
        &mut a,
        update::Answer::cost("rebuild".into(), asked, Ok(old)),
    );
    let s = render(&mut a, 137, 41);
    assert!(!s.contains("cuda-12"), "{s}");
    // The new one's is being worked out instead.
    assert!(a.update.cost_asked() > asked);
    assert!(s.contains("asking Nix"), "{s}");
}

#[test]
fn what_a_command_does_is_seen_in_a_small_window() {
    let mut a = app();
    press(&mut a, KeyCode::Char('3'));
    // An older system generation: going back switches the system.
    let old = a.level().rows.iter().position(|r| {
        let app::Row::Gen(g) = r else { return false };
        a.history[g.profile].generations[g.index].number == 1
            && a.history[g.profile].name == "system"
    });
    a.move_to(old.unwrap());
    press(&mut a, KeyCode::Char('c'));
    let items = &a.command.as_ref().unwrap().items;
    let two = items.iter().position(|i| i.label == "2").unwrap();
    a.command.as_mut().unwrap().selected = two;
    let s = render(&mut a, 60, 16);
    assert!(s.contains("Switches to it now"), "{s}");
    assert!(s.contains("switches your running system"), "{s}");
    // What doesn't fit says so.
    assert!(s.contains("…"), "{s}");
    for (w, h) in [(80, 24), (100, 30), (137, 41), (320, 75)] {
        let s = render(&mut a, w, h);
        assert!(s.contains("Switches to it now"), "{w}x{h}: {s}");
    }
}

#[test]
fn the_next_pages_commands_are_about_the_selected_row() {
    let mut a = next_app();
    answer(
        &mut a,
        update::Answer::Check(Ok(trek_core::update::Check::sample())),
    );
    let commands = |a: &mut App, i: usize| -> Vec<String> {
        let row = app::Row::Link(app::Link::Preview(i));
        let at = a.level().rows.iter().position(|r| *r == row).unwrap();
        a.move_to(at);
        press(a, KeyCode::Char('c'));
        let items = a.command.take().map(|m| m.items).unwrap_or_default();
        items.into_iter().filter_map(|i| i.shown.command).collect()
    };
    // Nothing previewed yet: "your config edits" is a rebuild.
    let all = commands(&mut a, 0);
    assert!(
        all.contains(&"sudo nixos-rebuild switch".to_string()),
        "{all:?}"
    );
    assert!(
        all.contains(&"nix-trek preview --rebuild".to_string()),
        "{all:?}"
    );
    assert!(!all.iter().any(|c| c.contains("nix-channel")), "{all:?}");
    // A newer release: follow it, and preview with it.
    let all = commands(&mut a, 2);
    assert!(
        all.iter().any(|c| c.contains("nix-channel --add")),
        "{all:?}"
    );
    assert!(all.iter().any(|c| c.contains("-I nixpkgs=")), "{all:?}");
    assert!(
        all.contains(&"nix-trek preview --release".to_string()),
        "{all:?}"
    );
}

#[test]
fn a_flake_previews_every_input_updated() {
    use trek_core::update::{Check, Moved, Preview};
    let mut a = next_app();
    a.yours.flake = Some(std::sync::Arc::new(trek_core::inputs::sample()));
    answer(&mut a, update::Answer::Check(Ok(Check::sample_flake())));
    let p = Preview {
        inputs: vec![
            Moved {
                name: "nixpkgs".into(),
                from: Some(1_000_000),
                to: Some(1_000_000 + 12 * 86_400),
            },
            Moved {
                name: "llm-agents".into(),
                from: Some(1_000_000),
                to: Some(1_000_000 + 3 * 86_400),
            },
        ],
        ..Preview::default()
    };
    press(&mut a, KeyCode::Down);
    press(&mut a, KeyCode::Enter);
    answer(
        &mut a,
        update::Answer::preview("your flake updated".into(), Ok(p)),
    );
    let s = render(&mut a, 137, 41);
    for want in [
        "your flake, every input updated",
        "what updating your flake moves",
        "nixpkgs     12 days newer",
        "llm-agents  3 days newer",
    ] {
        assert!(s.contains(want), "{want}: {s}");
    }
    // Every input moves, not nixpkgs alone.
    assert!(!s.contains("only nixpkgs moves"), "{s}");
    for (w, h) in [(60, 16), (80, 24), (320, 75)] {
        let s = render(&mut a, w, h);
        assert!(s.contains("your flake"), "{w}: {s}");
    }
}

#[test]
fn a_preview_that_downloads_says_so_on_its_row() {
    use trek_core::update::Check;
    let mut a = next_app();
    answer(&mut a, update::Answer::Check(Ok(Check::sample())));
    for (w, h) in [(60, 16), (80, 24)] {
        let s = render(&mut a, w, h);
        let row = s
            .lines()
            .find(|l| l.contains("the latest nixos"))
            .expect(&s);
        assert!(row.contains("looking downloads ~43 MiB"), "{w}: {s}");
        let edits = s.lines().find(|l| l.contains("your config edits")).unwrap();
        assert!(!edits.contains("download"), "{edits}");
    }
}

#[test]
fn a_flake_updates_row_doesnt_size_it_as_nixpkgs() {
    use trek_core::update::Check;
    let mut a = next_app();
    answer(&mut a, update::Answer::Check(Ok(Check::sample_flake())));
    let s = render(&mut a, 80, 24);
    let row = s
        .lines()
        .find(|l| l.contains("every input updated"))
        .expect(&s);
    assert!(row.contains("looking downloads the newer inputs"), "{s}");
    assert!(!row.contains("MiB"), "{row}");
}

#[test]
fn a_previews_answer_is_on_its_row_in_a_small_window() {
    use trek_core::rebuild::Rebuild;
    use trek_core::update::Preview;
    let mut a = next_app();
    press(&mut a, KeyCode::Enter);
    let rebuild = |applied, problems: &[&str]| Preview {
        problems: problems.iter().map(|s| s.to_string()).collect(),
        rebuild: Some(Rebuild {
            applied,
            ..Rebuild::default()
        }),
        ..Preview::default()
    };
    let broken = rebuild(None, &["my assertion"]);
    answer(
        &mut a,
        update::Answer::preview("rebuild".into(), Ok(broken)),
    );
    let s = render(&mut a, 80, 24);
    assert!(s.contains("your config edits   ▲ wouldn't build ↓"), "{s}");
    // In the colour of a warning, as its mark is.
    let style = |a: &App, of: &str| {
        // A rebuild is always the first to preview.
        let row = update::target_row(a, 0, 80);
        let span = row.spans.into_iter().find(|s| s.content.contains(of));
        span.map(|s| s.style)
    };
    assert_eq!(style(&a, "wouldn't build"), Some(a.theme.warn()));
    // Room allowing, what Enter does too.
    let s = render(&mut a, 137, 41);
    assert!(s.contains("▲ wouldn't build ↓ · ⏎ looks again"), "{s}");
    press(&mut a, KeyCode::Home);
    press(&mut a, KeyCode::Enter);
    let err = Err("undefined variable 'foo'".to_string());
    answer(&mut a, update::Answer::preview("rebuild".into(), err));
    let s = render(&mut a, 80, 24);
    assert!(
        s.contains("your config edits   ▲ couldn't read it ↓"),
        "{s}"
    );
    assert_eq!(style(&a, "couldn't read it"), Some(a.theme.warn()));
    press(&mut a, KeyCode::Home);
    press(&mut a, KeyCode::Enter);
    let group = rebuild(Some(false), &[]);
    answer(&mut a, update::Answer::preview("rebuild".into(), Ok(group)));
    let s = render(&mut a, 60, 16);
    assert!(s.contains("something changes ↓"), "{s}");
    // Its card says so in a sentence, not as nothing at all.
    let s = render(&mut a, 100, 34);
    assert!(
        s.contains("Something would change that nix-trek can't"),
        "{s}"
    );
    assert!(
        !s.contains("0 packages") && !s.contains("0 services"),
        "{s}"
    );
    let rows = update::changes(&rebuild(Some(false), &[]), &[], false);
    let whole = |r: &app::Row| matches!(r, app::Row::Said(s) if s.ends_with("script, say."));
    assert!(rows.iter().any(whole), "{rows:?}");
}

#[test]
fn a_page_whose_root_went_closes_and_says_why() {
    let l = trek_core::fixture::loaded();
    let cowsay = (0..l.snapshot.len() as u32)
        .map(|p| l.snapshot.base_name(p).to_string())
        .find(|b| b.ends_with("cowsay-3.8.4"))
        .unwrap();
    let mut a = App::new_with(l, Theme::new(true, true));
    a.rebuild_rows();
    a.push(app::View::Frees(
        cowsay.clone(),
        trek_core::roots::Category::BuildResults,
    ));
    // Its result link is removed: cowsay is still there, as garbage.
    let l = trek_core::fixture::loaded();
    let roots = l.roots.into_iter().filter(|r| !r.link.ends_with("/result"));
    let l = trek_core::load::Loaded::from_parts(l.snapshot, roots.collect(), l.system);
    a.reload_with(l);
    assert!(!matches!(a.level().view, app::View::Frees(..)));
    let said = a.toast.as_ref().map(|(s, _)| s.as_str());
    assert_eq!(
        said,
        Some("cowsay-3.8.4 isn't a root any more, so its page closed")
    );
    // Read again with nothing gone, as asked: no page closes, so it's
    // refreshed.
    let l = trek_core::fixture::loaded();
    let roots = l.roots.into_iter().filter(|r| !r.link.ends_with("/result"));
    let l = trek_core::load::Loaded::from_parts(l.snapshot, roots.collect(), l.system);
    press(&mut a, KeyCode::Char('r'));
    a.reload_with(l);
    let said = a.toast.as_ref().map(|(s, _)| s.as_str());
    assert_eq!(said, Some("refreshed"));
    // Its page closes while a filter is typed on it: the keys work again.
    a.push(app::View::Frees(
        cowsay.clone(),
        trek_core::roots::Category::BuildResults,
    ));
    press(&mut a, KeyCode::Char('/'));
    assert!(a.typing);
    let l = trek_core::fixture::loaded();
    let roots = l.roots.into_iter().filter(|r| !r.link.ends_with("/result"));
    let l = trek_core::load::Loaded::from_parts(l.snapshot, roots.collect(), l.system);
    a.reload_with(l);
    assert!(!matches!(a.level().view, app::View::Frees(..)));
    assert!(!a.typing);
}

#[test]
fn a_reading_leaves_the_cursor_on_the_top_row() {
    // Where the top row asks to name hidden programs.
    let linux = || {
        let mut l = trek_core::fixture::loaded();
        l.ctx.read_proc = true;
        l
    };
    let mut a = App::new_with(linux(), Theme::new(true, true));
    a.rebuild_rows();
    to_roots(&mut a);
    press(&mut a, KeyCode::Char('g'));
    assert_eq!(a.level().selected, 0);
    let top = a.level().rows[0].clone();
    assert!(!matches!(top, app::Row::Holder(_)), "{top:?}");
    a.reload_with(linux());
    assert_eq!(a.level().selected, 0);
    // A page opened anew still starts on its first root.
    press(&mut a, KeyCode::Esc);
    to_roots(&mut a);
    assert!(matches!(a.selected_row(), Some(app::Row::Holder(_))));
}

#[test]
fn a_reading_leaves_cursors_where_they_were_on_every_tab() {
    let mut a = app();
    let on = |a: &App| match a.selected_row() {
        Some(app::Row::Holder(h)) => {
            let d = a.data.as_ref().unwrap();
            let t = d.analysis.holders[*h].target;
            d.snapshot.display_name(t).to_string()
        }
        r => format!("{r:?}"),
    };
    // Every root, on the last: one more root comes in above it.
    to_roots(&mut a);
    let rows = &a.level().rows;
    let last = rows.iter().rposition(|r| matches!(r, app::Row::Holder(_)));
    a.move_to(last.unwrap());
    let was = on(&a);
    // Read again while another tab is on screen.
    press(&mut a, KeyCode::Char('1'));
    a.reload_with(trek_core::fixture::with_old_generation());
    press(&mut a, KeyCode::Char('4'));
    assert_eq!(on(&a), was);
    // The cleanup's button stays the button.
    let mut a = app();
    press(&mut a, KeyCode::Char('x'));
    press(&mut a, KeyCode::End);
    assert_eq!(a.selected_row(), Some(&app::Row::Link(app::Link::CleanNow)));
    a.reload_with(trek_core::fixture::with_old_generation());
    assert_eq!(a.selected_row(), Some(&app::Row::Link(app::Link::CleanNow)));
}

#[test]
fn the_cursor_stays_on_a_link_whose_count_changes() {
    let mut a = search_for("fire");
    let link = |shown, all| app::Row::Link(app::Link::AllFound(shown, all));
    let rows = &a.level().rows;
    let path = rows.iter().find(|r| matches!(r, app::Row::Path(_)));
    let path = path.cloned().unwrap();
    a.stack.last_mut().unwrap().rows = vec![path.clone(), link(500, 1_769)];
    a.move_to(1);
    a.name_selections();
    // A reading finds one more, and the link is first now.
    a.stack.last_mut().unwrap().rows = vec![link(500, 1_770), path];
    a.select_named();
    assert_eq!(a.selected_row(), Some(&link(500, 1_770)));
}

#[test]
fn the_cursor_stays_on_the_target_it_was_on() {
    let mut a = next_app();
    let check = trek_core::update::Check::sample();
    answer(&mut a, update::Answer::Check(Ok(check)));
    let rows = &a.level().rows;
    let last = rows
        .iter()
        .rposition(|r| matches!(r, app::Row::Link(app::Link::Preview(_))));
    a.move_to(last.unwrap());
    let on = |a: &App| match a.selected_row() {
        Some(app::Row::Link(app::Link::Preview(i))) => a.update.target_at(*i).unwrap().name,
        r => format!("{r:?}"),
    };
    let was = on(&a);
    a.name_selections();
    // The same targets, in another order.
    if let Some(Ok(c)) = &mut a.update.check {
        c.targets.reverse();
    }
    a.select_named();
    assert_eq!(on(&a), was);
}

#[test]
fn what_is_inside_a_folder_is_kept_only_for_the_reading_it_was_of() {
    let mut a = app();
    let p = 0;
    let seq = a.data_seq;
    let what = vec![("big".to_string(), 10)];
    // A reading comes before the answer: ids are its own now.
    a.reload_with(trek_core::fixture::loaded());
    a.on_msg(app::Msg::Inside(seq, p, what.clone()));
    assert_eq!(a.inside_found(p), None);
    // An answer about this reading is kept.
    a.on_msg(app::Msg::Inside(a.data_seq, p, what.clone()));
    assert_eq!(a.inside_found(p), Some(&what));
}

#[test]
fn a_reading_asked_for_while_one_is_under_way_follows_it() {
    let mut a = app();
    // As when sudo has just been given: the reading under way doesn't
    // name the hidden programs.
    a.loading = true;
    a.sudo = Sudo::NoPrompt;
    a.reload_asked();
    assert!(a.reads_again());
    // That one arrives: it isn't the answer, and the next is started.
    a.reload_with(trek_core::fixture::loaded());
    assert!(!a.reads_again());
    assert!(a.toast.is_none());
}

#[test]
fn before_the_store_is_read_the_page_says_so_and_nothing_else() {
    let mut a = app();
    a.data = None;
    a.error = Some("the database is locked".into());
    for (w, h) in [(60, 16), (100, 30)] {
        let s = render(&mut a, w, h);
        assert!(s.contains("could not read the store"), "{s}");
        assert!(!s.contains("nothing to draw here"), "{s}");
        let bar = s.lines().nth(h as usize - 1).unwrap();
        assert!(
            bar.contains("r try again") && !bar.contains("clean up"),
            "{bar}"
        );
        assert!(!s.lines().next().unwrap().contains("could"), "{s}");
    }
    press(&mut a, KeyCode::Char('?'));
    let s = render(&mut a, 100, 45);
    assert!(
        !s.contains("new to Nix?") && s.contains("about nix-trek"),
        "{s}"
    );
}

#[test]
fn the_trail_and_filter_fit_the_panels_title() {
    let mut a = app();
    press(&mut a, KeyCode::Char('3'));
    press(&mut a, KeyCode::Enter);
    let d = a.data.clone().unwrap();
    let first = a.level().rows.iter().find_map(|r| r.path()).unwrap();
    let name = d.snapshot.display_name(first).to_string();
    press(&mut a, KeyCode::Char('/'));
    typed(&mut a, &name);
    press(&mut a, KeyCode::Enter);
    assert!(!a.level().narrow.filter.is_empty());
    for (w, h) in [(60, 16), (80, 24), (100, 30)] {
        let s = render(&mut a, w, h);
        let title = s
            .lines()
            .find(|l| l.contains("╭") && l.contains("/ "))
            .unwrap();
        assert!(
            title.contains("1 match ╮") || title.contains("1 match ─"),
            "{w}: {title}"
        );
    }
    // A page name too long for the title alone is shortened, never cut.
    let mut a = app();
    press(&mut a, KeyCode::Char('3'));
    press(&mut a, KeyCode::Char('w'));
    let s = render(&mut a, 60, 16);
    let title = s.lines().find(|l| l.contains("why")).unwrap();
    assert!(title.contains(" ─") || title.contains(" ╮"), "{title}");
}

#[test]
fn a_wider_window_says_more_of_what_a_generation_changed() {
    let mut a = app();
    press(&mut a, KeyCode::Char('3'));
    for (w, h) in [(80, 24), (160, 45), (320, 75)] {
        let s = render(&mut a, w, h);
        assert!(s.contains("~ firefox 145.0 → 146.0"), "{w}:\n{s}");
        assert!(s.contains("made"), "{w}:\n{s}");
    }
    // Too little room: cut at its end, not through a word's middle.
    let s = render(&mut a, 100, 30);
    let row = s.lines().find(|l| l.contains("◉ 2")).unwrap();
    let after = row.split_once('…').map(|(_, r)| r.chars().next());
    assert_eq!(after, Some(Some(' ')), "{row}");
}

#[test]
fn twin_generations_each_free_nothing_alone() {
    let l = trek_core::fixture::with_twins();
    let mut a = App::new_with(l, Theme::new(true, true));
    a.rebuild_rows();
    press(&mut a, KeyCode::Char('3'));
    let s = render(&mut a, 137, 41);
    for n in ["◉ 1 ", "◉ 0 "] {
        let line = s.lines().find(|l| l.contains(n)).unwrap();
        // The list's part of the line, not the map's beside it.
        let row = line.split('│').nth(1).unwrap_or(line);
        assert!(row.trim_end().ends_with(" 0 B"), "{line}");
    }
}

#[test]
fn a_generations_details_say_when_it_was_made() {
    let mut a = app();
    press(&mut a, KeyCode::Char('3'));
    press(&mut a, KeyCode::Down);
    let (_, g) = a.selected_generation().unwrap();
    let n = g.number;
    let at = a.history[0].generations.iter().position(|g| g.number == n);
    let three_days = trek_core::load::now() - 3 * 86_400;
    a.history[0].generations[at.unwrap()].created = Some(three_days);
    let s = render(&mut a, 137, 41);
    assert!(s.contains("│ made            3 days ago"), "{s}");
}

#[test]
fn the_generation_booted_is_marked_at_every_size() {
    let mut a = app();
    // Home has a line a profile, its newest generation; its status
    // says which booted.
    for page in ['3'] {
        press(&mut a, KeyCode::Char(page));
        for (w, h) in [
            (60, 24),
            (80, 24),
            (100, 30),
            (137, 41),
            (200, 50),
            (320, 75),
        ] {
            let s = render(&mut a, w, h);
            let row = s
                .lines()
                .find(|l| l.contains("◉ 1 "))
                .unwrap_or_else(|| panic!("{page} {w}"));
            assert!(row.contains("booted"), "{page} {w}: {row}");
        }
    }
}

#[test]
fn a_maps_title_uses_the_whole_frame() {
    let mut a = app();
    press(&mut a, KeyCode::Char('3'));
    let s = render(&mut a, 100, 30);
    // The generations page draws how the profile grew.
    assert!(s.contains("how it grew, generation by generation"), "{s}");
}

#[test]
fn a_long_hint_in_help_goes_on_under_itself() {
    let mut a = app();
    press(&mut a, KeyCode::Char('3'));
    press(&mut a, KeyCode::Down);
    press(&mut a, KeyCode::Char('?'));
    let s = render(&mut a, 60, 40);
    let lines: Vec<&str> = s.lines().collect();
    let at = lines
        .iter()
        .position(|l| l.contains("filter: by number"))
        .unwrap();
    let next = lines[at + 1];
    let col = lines[at].find("filter").unwrap();
    assert_eq!(next.find("changed"), Some(col), "{s}");
}

#[test]
fn the_command_menu_says_what_it_leaves_out() {
    let mut a = app();
    press(&mut a, KeyCode::Char('1'));
    press(&mut a, KeyCode::Char('c'));
    let s = render(&mut a, 60, 16);
    let lines: Vec<&str> = s.lines().collect();
    // Commands below: counted on the rule.
    let rule = lines.iter().position(|l| l.contains("more ─")).expect(&s);
    // The list over it ends on a command, not on a heading.
    assert!(
        lines[rule - 1].contains("  nix ") || lines[rule - 1].contains("❯"),
        "{s}"
    );
    // What the command does: whole, or "…" where it's cut.
    let foot = lines.iter().position(|l| l.contains("↑↓ choose")).unwrap();
    let words: Vec<&str> = lines[rule + 1..foot].to_vec();
    let last = words
        .iter()
        .rev()
        .find(|l| !l.trim_matches(['│', ' ']).is_empty());
    let whole = |l: &&&str| l.trim_end_matches(['│', ' ']).ends_with(['.', ')', '…']);
    assert!(last.is_some_and(|l| whole(&l)), "{s}");
}

#[test]
fn a_message_is_read_whole_and_leaves_the_selection_in_sight() {
    let mut a = search_for("pg_isready");
    press(&mut a, KeyCode::Char('f'));
    let s = render(&mut a, 60, 16);
    assert!(
        s.contains("f works on a root") && s.contains("on page 4"),
        "{s}"
    );
    // Over the row it's about it would hide it.
    let mut a = app();
    press(&mut a, KeyCode::Char('4'));
    press(&mut a, KeyCode::End);
    press(&mut a, KeyCode::Up);
    press(&mut a, KeyCode::Char('w'));
    let s = render(&mut a, 80, 24);
    assert!(a.toast.is_some());
    let y = a.cursor_y.unwrap() as usize;
    let row = s.lines().nth(y).unwrap();
    assert!(row.contains("every root"), "{s}");
    assert!(!row.contains('╭') && !row.contains('╰'), "{s}");
}

#[test]
fn why_there_can_be_no_cleanup_is_read_whole() {
    let mut l = trek_core::fixture::loaded();
    l.roots_error = Some("cannot connect to the daemon".into());
    let mut a = App::new_with(l, Theme::new(true, true));
    a.rebuild_rows();
    press(&mut a, KeyCode::Char('4'));
    press(&mut a, KeyCode::Char('x'));
    press(&mut a, KeyCode::Char('i'));
    let s = render(&mut a, 60, 16);
    assert!(s.contains("▲ can't clean up"), "{s}");
    assert!(s.contains("│ keeping "), "{s}");
}

#[test]
fn a_keeps_the_order_where_the_other_page_has_it() {
    use narrow::Order;
    for (presses, after) in [(1, None), (2, Some(Order::Name))] {
        let mut a = app();
        to_roots(&mut a);
        press(&mut a, KeyCode::Enter);
        assert!(matches!(a.level().view, app::View::Needs(_)));
        for _ in 0..presses {
            press(&mut a, KeyCode::Char('o'));
        }
        press(&mut a, KeyCode::Char('a'));
        assert!(matches!(a.level().view, app::View::NeedsAll(_)));
        assert_eq!(a.order(), after, "after {presses} o");
    }
}

#[test]
fn home_and_end_win_over_a_cursor_a_reading_lost() {
    for key in [KeyCode::Home, KeyCode::End, KeyCode::Down] {
        let mut a = app();
        a.stack
            .last_mut()
            .unwrap()
            .put_on(Some("gone for now".into()));
        press(&mut a, key);
        assert_eq!(a.level().on_row(), None, "{key:?}");
    }
}

#[test]
fn i_does_what_the_key_bar_says_at_the_width_drawn() {
    for (w, h, now) in [(80, 24, true), (137, 41, false)] {
        let mut a = app();
        press(&mut a, KeyCode::Char('2'));
        render(&mut a, w, h);
        press(&mut a, KeyCode::Char('i'));
        assert_eq!(a.inspector, Some(now), "at {w}x{h}");
    }
}

#[test]
fn m_hides_the_map_and_gives_its_room_away() {
    let mut a = app();
    press(&mut a, KeyCode::Char('2'));
    for (w, h) in [(60, 16), (137, 41)] {
        let with = render(&mut a, w, h);
        assert!(with.contains("installed packages, without"), "{with}");
        press(&mut a, KeyCode::Char('m'));
        let without = render(&mut a, w, h);
        // Narrow, the key bar leaves `m` to the help page.
        if w > 100 {
            assert!(with.contains("m hide map"), "{with}");
            assert!(without.contains("m show map"), "{without}");
        }
        assert!(
            !without.contains("installed packages, without"),
            "{without}"
        );
        press(&mut a, KeyCode::Char('m'));
    }
    // With the inspector hidden too, the list has the whole width.
    a.map_hidden = Some(true);
    a.inspector = Some(false);
    let s = render(&mut a, 137, 41);
    assert!(
        !s.contains("╭ inspector") && !s.contains("installed packages, without"),
        "{s}"
    );
    let top = s.lines().find(|l| l.contains("╭ installed")).unwrap();
    assert!(
        top.trim_end().ends_with('╮') && top.chars().count() >= 136,
        "{top}"
    );
}

#[test]
fn a_bar_is_to_scale_with_the_biggest_of_its_kind() {
    let mut a = app();
    let d = a.data.clone().unwrap();
    let glibc = (0..d.snapshot.len() as u32)
        .map(|p| d.snapshot.base_name(p).to_string())
        .find(|b| b.ends_with("glibc-2.40"))
        .unwrap();
    a.push(app::View::Why(glibc));
    // A small path under a big root: the path's bar is full, whatever
    // the root weighs.
    let cowsay =
        (0..d.snapshot.len() as u32).find(|&p| d.snapshot.base_name(p).ends_with("cowsay-3.8.4"));
    let biggest =
        (0..d.analysis.holders.len()).max_by_key(|&h| d.analysis.holders[h].closure_bytes);
    a.stack.last_mut().unwrap().rows = vec![
        app::Row::Holder(biggest.unwrap()),
        app::Row::Path(cowsay.unwrap()),
    ];
    let s = render(&mut a, 320, 75);
    let path = s.lines().find(|l| l.contains("● cowsay")).unwrap();
    let list = path.split('│').nth(1).unwrap();
    assert!(list.contains('━') && !list.contains('─'), "{s}");
}

#[test]
fn a_package_in_several_paths_lights_them_all_on_the_map() {
    let mut a = app();
    press(&mut a, KeyCode::Char('2'));
    let Some(app::Row::Package(r)) = a.selected_row().cloned() else {
        panic!("{:?}", a.selected_row());
    };
    // Its manual too, say.
    let other = (0..a.data.as_ref().unwrap().snapshot.len() as u32)
        .find(|p| !a.places[r.place].items[r.index].paths.contains(p))
        .unwrap();
    std::sync::Arc::make_mut(&mut a.places)[r.place].items[r.index]
        .paths
        .push(other);
    let paths = a.places[r.place].items[r.index].paths.clone();
    let m = a.page_map().unwrap();
    assert_eq!(m.path, None);
    let set = m.set.as_ref().unwrap();
    assert!(paths.iter().all(|&p| set[p as usize]));
}

#[test]
fn a_package_in_several_paths_lists_them_on_its_card() {
    let mut a = app();
    press(&mut a, KeyCode::Char('2'));
    let Some(app::Row::Package(r)) = a.selected_row().cloned() else {
        panic!("{:?}", a.selected_row());
    };
    let other = (0..a.data.as_ref().unwrap().snapshot.len() as u32)
        .find(|p| !a.places[r.place].items[r.index].paths.contains(p))
        .unwrap();
    let item = &mut std::sync::Arc::make_mut(&mut a.places)[r.place].items[r.index];
    item.paths.push(other);
    let title = match item.version.as_str() {
        "" => item.name.clone(),
        v => format!("{} {v}", item.name),
    };
    let s = render(&mut a, 137, 41);
    // Titled as the row says, with each part and which one it's about.
    assert!(s.contains(&format!("● {title}")), "{s}");
    assert!(s.contains("all its parts"), "{s}");
    assert!(s.contains("← details below"), "{s}");
    // Elsewhere, the path is part of it.
    a.stack.last_mut().unwrap().rows = vec![app::Row::Path(other)];
    a.stack.last_mut().unwrap().selected = 0;
    let s = render(&mut a, 137, 41);
    assert!(s.contains(&format!("part of         {title}")), "{s}");
}

#[test]
fn a_roots_name_takes_the_room_the_row_has() {
    let mut a = app();
    to_roots(&mut a);
    for (w, h) in [(60, 16), (80, 24), (137, 41), (320, 75)] {
        let s = render(&mut a, w, h);
        assert!(
            s.contains("system, generation 2 (current system)"),
            "{w}:\n{s}"
        );
    }
}

#[test]
fn a_shared_group_always_says_how_many_paths_it_has() {
    let mut a = app();
    to_roots(&mut a);
    // The biggest of 43 paths.
    a.sharing.as_mut().unwrap().groups[0].paths = 43;
    let sh = a.sharing.clone().unwrap();
    let groups: Vec<usize> = sh.groups.iter().map(|g| g.paths as usize).collect();
    for (w, h) in [
        (60, 40),
        (80, 40),
        (96, 40),
        (100, 40),
        (110, 40),
        (125, 40),
    ] {
        let s = render(&mut a, w, h);
        let rows: Vec<&str> = s.lines().filter(|l| l.contains("■ ")).collect();
        for n in groups.iter().filter(|&&n| n > 1) {
            let said = rows.iter().any(|l| l.contains(&format!(" {n} ")));
            assert!(said, "{w}: {n}\n{s}");
        }
    }
}

#[test]
fn a_sentence_too_long_for_its_row_is_cut_at_a_word() {
    let mut a = app();
    press(&mut a, KeyCode::Char('4'));
    let s = render(&mut a, 100, 30);
    let row = s.lines().find(|l| l.contains("→ every root")).unwrap();
    let after = row.split_once('…').and_then(|(_, r)| r.chars().next());
    assert!(after.is_none_or(|c| !c.is_alphanumeric()), "{row}");
}

#[test]
fn shift_arrows_scroll_the_inspector_for_what_it_shows() {
    let mut a = app();
    press(&mut a, KeyCode::Char('3'));
    press(&mut a, KeyCode::Down);
    let first = render(&mut a, 100, 20);
    assert!(first.contains("shift ↓ or J"), "{first}");
    let on = a.level().selected;
    let shift = |code| KeyEvent::new(code, KeyModifiers::SHIFT);
    on_key(&mut a, shift(KeyCode::Down));
    on_key(&mut a, shift(KeyCode::Down));
    let s = render(&mut a, 100, 20);
    assert!(s.contains("↑ more"), "{s}");
    assert_ne!(s, first);
    // The list didn't move.
    assert_eq!(a.level().selected, on);
    // Never past its end.
    for _ in 0..50 {
        on_key(&mut a, shift(KeyCode::PageDown));
    }
    let end = render(&mut a, 100, 20);
    assert!(!end.contains("shift ↓ or J"), "{end}");
    // Another row starts at its top.
    press(&mut a, KeyCode::Down);
    let s = render(&mut a, 100, 20);
    assert!(!s.contains("↑ more"), "{s}");
}

#[test]
fn an_inspector_cut_short_says_there_is_more() {
    let mut a = app();
    press(&mut a, KeyCode::Char('3'));
    press(&mut a, KeyCode::Down);
    let s = render(&mut a, 100, 20);
    assert!(s.contains("more below: shift ↓ or J"), "{s}");
    let tall = render(&mut a, 100, 60);
    assert!(!tall.contains("more below"), "{tall}");
    // What is read first is whether it can go.
    let s = render(&mut a, 100, 18);
    assert!(s.contains("you boot another."), "{s}");
}

#[test]
fn the_headers_warnings_are_read_whole_at_every_width() {
    let mut l = trek_core::fixture::loaded();
    l.roots_error = Some("cannot connect to the daemon".into());
    l.system.is_root = true;
    let mut a = App::new_with(l, Theme::new(true, true));
    a.rebuild_rows();
    press(&mut a, KeyCode::Char('2'));
    for (w, h) in [(60, 16), (80, 24), (100, 30), (137, 41), (320, 75)] {
        let s = render(&mut a, w, h);
        let top = s.lines().next().unwrap();
        let roots = [
            "▲ numbers wrong",
            "▲ GC roots unreadable, so every number is wrong",
        ];
        assert!(roots.iter().any(|r| top.contains(r)), "{w}: {top}");
        assert!(
            top.contains("▲ root") || top.contains("running as root"),
            "{w}: {top}"
        );
        assert!(top.contains("2 installed"), "{w}: {top}");
    }
    let s = render(&mut a, 320, 75);
    assert!(
        s.contains("so every number is wrong: cannot connect to the daemon"),
        "{s}"
    );
}

#[test]
fn reading_roots_with_sudo_says_why_it_failed() {
    let mut a = app();
    a.sudo = Sudo::NoPrompt;
    press(&mut a, KeyCode::Char('r'));
    let mut l = trek_core::fixture::loaded();
    l.roots_error = Some("nix-store: command not found".into());
    // sudo hadn't lapsed: something else went wrong, and that's said.
    a.reload_with(l);
    assert_eq!(a.sudo, Sudo::No);
    let said = a.toast.as_ref().map(|(s, _)| s.clone()).unwrap_or_default();
    assert_eq!(
        said,
        "reading roots with sudo failed: nix-store: command not found; reading them as a normal user"
    );
    // That answered r: the reading as a normal user doesn't cover it.
    a.reload_with(trek_core::fixture::loaded());
    let said = a.toast.as_ref().map(|(s, _)| s.as_str());
    assert!(said.is_some_and(|s| s.starts_with("reading roots with sudo failed")));
}

#[test]
fn only_a_reading_someone_asked_for_says_so() {
    let mut a = app();
    // A build changes the store every second: each reading it brings
    // says nothing, nor covers what was said before.
    a.toast("copied the command".into());
    a.reload_with(trek_core::fixture::loaded());
    let said = a.toast.as_ref().map(|(s, _)| s.as_str());
    assert_eq!(said, Some("copied the command"));
    a.toast = None;
    a.reload_with(trek_core::fixture::loaded());
    assert!(a.toast.is_none());
    // r is answered once, by the reading it asked for.
    press(&mut a, KeyCode::Char('r'));
    a.reload_with(trek_core::fixture::loaded());
    let said = a.toast.as_ref().map(|(s, _)| s.as_str());
    assert_eq!(said, Some("refreshed"));
    a.toast = None;
    a.reload_with(trek_core::fixture::loaded());
    assert!(a.toast.is_none());
}

#[test]
fn each_comparison_in_the_trail_keeps_its_own_changes() {
    let mut a = App::new_with(
        trek_core::fixture::with_old_generation(),
        Theme::new(true, true),
    );
    a.rebuild_rows();
    press(&mut a, KeyCode::Char('3'));
    press(&mut a, KeyCode::Char('d'));
    press(&mut a, KeyCode::Down);
    press(&mut a, KeyCode::Char('d'));
    let first = (a.level().view.clone(), a.level().rows.clone());
    // Another, from the cleanup page: generation 0 with 2.
    press(&mut a, KeyCode::Char('x'));
    let at = |a: &App, n: u32| {
        a.level().rows.iter().position(|r| {
            matches!(r, app::Row::Gen(g) if a.history[g.profile].generations[g.index].number == n)
        })
    };
    a.move_to(at(&a, 0).unwrap());
    press(&mut a, KeyCode::Char('d'));
    a.move_to(at(&a, 2).unwrap());
    press(&mut a, KeyCode::Char('d'));
    assert_ne!(a.level().view, first.0);
    let second = a.level().rows.clone();
    assert_ne!(second, first.1);
    // Read again with both in the trail: each its own.
    a.reload_with(trek_core::fixture::with_old_generation());
    assert_eq!(a.level().rows, second);
    press(&mut a, KeyCode::Esc);
    press(&mut a, KeyCode::Esc);
    assert_eq!((a.level().view.clone(), a.level().rows.clone()), first);
    let s = render(&mut a, 137, 41);
    assert!(s.contains("firefox"), "{s}");
}

#[test]
fn a_message_goes_with_the_next_key() {
    let mut a = app();
    press(&mut a, KeyCode::Char('/'));
    assert!(a.toast.is_some());
    press(&mut a, KeyCode::Down);
    assert!(a.toast.is_none());
}

#[test]
fn a_narrow_comparison_leaves_the_map_to_m() {
    let mut a = App::new_with(
        trek_core::fixture::with_old_generation(),
        Theme::new(true, true),
    );
    a.rebuild_rows();
    press(&mut a, KeyCode::Char('3'));
    press(&mut a, KeyCode::Char('d'));
    press(&mut a, KeyCode::Down);
    press(&mut a, KeyCode::Char('d'));
    // Narrow: the list has the screen; m brings the map back.
    let s = render(&mut a, 80, 24);
    assert!(!a.map_shown(), "{s}");
    assert!(
        s.lines().nth(1).unwrap().contains("generations › 1 → 2"),
        "{s}"
    );
    press(&mut a, KeyCode::Char('m'));
    render(&mut a, 80, 24);
    assert!(a.map_shown());
    press(&mut a, KeyCode::Char('m'));
    // Wide: beside the list, as on every page.
    a.map_hidden = None;
    render(&mut a, 137, 41);
    assert!(a.map_shown());
}

#[test]
fn a_changed_package_offers_its_own_commands() {
    let mut a = App::new_with(
        trek_core::fixture::with_old_generation(),
        Theme::new(true, true),
    );
    a.rebuild_rows();
    press(&mut a, KeyCode::Char('3'));
    press(&mut a, KeyCode::Char('d'));
    press(&mut a, KeyCode::Down);
    press(&mut a, KeyCode::Char('d'));
    let at = a
        .level()
        .rows
        .iter()
        .position(|r| matches!(r, app::Row::Change(_, Some(_))));
    a.move_to(at.expect("a change with a path"));
    let p = a.selected_row().and_then(|r| r.path()).unwrap();
    let full = a.data.as_ref().unwrap().snapshot.full_path(p);
    press(&mut a, KeyCode::Char('c'));
    let m = a.command.as_ref().unwrap();
    let first = m
        .items
        .iter()
        .find(|i| i.group.ends_with("(selected)"))
        .unwrap();
    assert_eq!(first.label, "roots");
    let cmd = first.shown.command.clone().unwrap();
    assert!(cmd.contains("--roots") && cmd.contains(&full), "{cmd}");
}

#[test]
fn any_two_paths_compare() {
    let mut a = app();
    press(&mut a, KeyCode::Char('2'));
    // On firefox, d marks it, and the bottom line says so.
    while a
        .selected_path()
        .map(|p| a.data.as_ref().unwrap().snapshot.display_name(p))
        != Some("firefox-146.0")
    {
        press(&mut a, KeyCode::Down);
    }
    // Offered, though a full bar leaves it to help.
    let keys = keys::page_keys(&a, 137, false);
    assert!(keys.iter().any(|k| k.key == "d" && k.now));
    press(&mut a, KeyCode::Char('d'));
    let s = render(&mut a, 137, 41);
    assert!(
        s.contains("⇄ ● firefox") && s.contains("⇄ marked: firefox-146.0"),
        "{s}"
    );
    // Another page: a generation compares with it as two paths.
    press(&mut a, KeyCode::Char('3'));
    press(&mut a, KeyCode::Char('d'));
    assert!(matches!(a.level().view, app::View::Diff(..)));
    assert!(!a.is_picking());
    let s = render(&mut a, 137, 41);
    assert!(
        s.contains("firefox-146.0") && s.contains("nixos-system-2 →"),
        "{s}"
    );
    // Two on one page.
    press(&mut a, KeyCode::Char('2'));
    while a
        .selected_path()
        .map(|p| a.data.as_ref().unwrap().snapshot.display_name(p))
        != Some("firefox-146.0")
    {
        press(&mut a, KeyCode::Down);
    }
    press(&mut a, KeyCode::Char('d'));
    press(&mut a, KeyCode::Down);
    press(&mut a, KeyCode::Char('d'));
    assert!(matches!(a.level().view, app::View::Diff(..)));
    let s = render(&mut a, 137, 41);
    // Two paths of different packages: named, as neither is older.
    assert!(s.contains("WHAT DIFFERS, FROM FIREFOX TO GLIBC"), "{s}");
    assert!(s.contains("firefox"), "{s}");
    for (w, h) in [(60, 16), (80, 24), (100, 30), (320, 75)] {
        render(&mut a, w, h);
    }
    // The Nix command, and nix-trek's own.
    press(&mut a, KeyCode::Char('c'));
    let shown: Vec<String> = (a.command.as_ref().unwrap().items.iter())
        .filter_map(|i| i.shown.command.clone())
        .collect();
    assert!(
        shown
            .iter()
            .any(|c| c.contains("store diff-closures /nix/store/")),
        "{shown:?}"
    );
    assert!(
        shown
            .iter()
            .any(|c| c.starts_with("nix-trek compare /nix/store/")),
        "{shown:?}"
    );
    press(&mut a, KeyCode::Esc);
    // A reading later, it's still there.
    a.reload_with(trek_core::fixture::with_old_generation());
    assert!(render(&mut a, 137, 41).contains("WHAT DIFFERS"));
}

#[test]
fn d_says_what_it_needs_where_it_cant_compare() {
    let mut a = app();
    press(&mut a, KeyCode::Char('4'));
    press(&mut a, KeyCode::Char('d'));
    assert!(!a.is_picking());
    assert!(a.toast.as_ref().is_some_and(|t| t.0.contains("compare")));
}

#[test]
fn generations_compare_and_say_how_to_go_back() {
    let mut a = App::new_with(
        trek_core::fixture::with_old_generation(),
        Theme::new(true, true),
    );
    a.rebuild_rows();
    press(&mut a, KeyCode::Char('3'));
    // The one in use with the one before: d on each.
    press(&mut a, KeyCode::Char('d'));
    press(&mut a, KeyCode::Down);
    press(&mut a, KeyCode::Char('d'));
    let s = render(&mut a, 137, 41);
    assert!(s.contains("generations › 1 → 2"), "{s}");
    assert!(s.contains("FROM GENERATION 1 TO 2"), "{s}");
    assert!(s.contains("firefox") && s.contains("changed"), "{s}");
    assert!(!s.contains("would"), "{s}");
    assert!(s.contains("c: go back to 1"), "{s}");
    press(&mut a, KeyCode::Char('c'));
    let first = a.command.as_ref().unwrap().items[0].shown.command.clone();
    assert!(first.unwrap().contains("store diff-closures /nix/store/"));
    // And how to go back to the older one, from here.
    let items = &a.command.as_ref().unwrap().items;
    assert!(
        items
            .iter()
            .any(|i| i.group == "to go back to generation 1"),
        "{:?}",
        items.iter().map(|i| &i.group).collect::<Vec<_>>()
    );
    press(&mut a, KeyCode::Esc);
    // It's still there after a reload, and goes with its generations.
    a.reload_with(trek_core::fixture::with_old_generation());
    assert!(a.comparing().is_some());
    for (w, h) in [(60, 16), (80, 24), (320, 75)] {
        render(&mut a, w, h);
    }
    press(&mut a, KeyCode::Esc);
    // Any two, from anywhere: d on the oldest marks it, and every page
    // says so; d on it again forgets it.
    assert_eq!(a.selected_generation().map(|(_, g)| g.number), Some(1));
    press(&mut a, KeyCode::Down);
    press(&mut a, KeyCode::Char('d'));
    let s = render(&mut a, 137, 41);
    assert!(
        s.contains("⇄ marked") && s.contains("⇄ marked: system 0"),
        "{s}"
    );
    assert!(s.contains("d forget it"), "{s}");
    press(&mut a, KeyCode::Char('d'));
    assert!(!a.is_picking());
    press(&mut a, KeyCode::Char('d'));
    press(&mut a, KeyCode::Char('4'));
    let s = render(&mut a, 137, 41);
    assert!(s.contains("⇄ marked: system 0"), "{s}");
    // Esc goes back, as ever: the mark stays.
    press(&mut a, KeyCode::Esc);
    assert!(a.is_picking());
    press(&mut a, KeyCode::Char('3'));
    let one = a.level().rows.iter().position(
        |r| matches!(r, app::Row::Gen(g) if a.history[g.profile].generations[g.index].number == 1),
    );
    a.move_to(one.unwrap());
    assert!(render(&mut a, 137, 41).contains("d compare"));
    press(&mut a, KeyCode::Char('d'));
    assert_eq!(a.comparing(), Some((0, 1)));
    press(&mut a, KeyCode::Esc);
    assert!(!render(&mut a, 137, 41).contains("⇄"));
    // How to go back to one, before anything else about it.
    press(&mut a, KeyCode::Char('c'));
    let m = a.command.as_ref().unwrap();
    assert_eq!(m.items[0].group, "to go back to generation 1");
    let commands: Vec<_> = m
        .items
        .iter()
        .filter_map(|i| i.shown.command.clone())
        .collect();
    assert_eq!(
        commands[..3],
        [
            "sudo /nix/var/nix/profiles/system-1-link/bin/switch-to-configuration test",
            "sudo nix-env --profile /nix/var/nix/profiles/system --switch-generation 1",
            "sudo /nix/var/nix/profiles/system/bin/switch-to-configuration switch",
        ]
    );
    press(&mut a, KeyCode::Esc);
    // Not to the one in use.
    press(&mut a, KeyCode::Up);
    press(&mut a, KeyCode::Char('c'));
    let m = a.command.as_ref().unwrap();
    assert!(!m.items[0].group.contains("go back"));
}

#[test]
fn a_setting_not_known_for_sure_isnt_said_to_be_in_flake_nix_too() {
    let mut a = app();
    a.config = Some(trek_core::installed::Config::File);
    press(&mut a, KeyCode::Char('5'));
    let mut c = trek_core::config::sample();
    // As `home-manager.users.me = import ./home.nix` has it.
    c.files[0].settings[0].sure = false;
    let m = c.options.get_mut("networking.useDHCP").unwrap();
    m.set_by.push("flake.nix".into());
    a.on_msg(app::Msg::Settings(Box::new(Ok(c))));
    press(&mut a, KeyCode::Down);
    let s = render(&mut a, 137, 41);
    assert!(
        s.contains("in              configuration.nix, line 4"),
        "{s}"
    );
    assert!(s.contains("also set in     NixOS (tasks/net)"), "{s}");
    assert!(!s.contains("flake.nix"), "{s}");
}

#[test]
fn a_setting_not_set_yet_says_where_to_look_it_up() {
    let mut a = app();
    a.config = Some(trek_core::installed::Config::File);
    press(&mut a, KeyCode::Char('5'));
    a.on_msg(app::Msg::Settings(Box::new(
        Ok(trek_core::config::sample()),
    )));
    press(&mut a, KeyCode::Char('/'));
    typed(&mut a, "hardware bluetooth");
    let s = render(&mut a, 137, 41);
    assert!(
        s.contains("│   search.nixos.org/options?query=hardware+bluetooth"),
        "{s}"
    );
    // Whole, to open, in the inspector.
    assert!(
        s.contains("https://search.nixos.org/options?query=hardware+bluetooth"),
        "{s}"
    );
    // Not on other pages: what they list isn't options.
    press(&mut a, KeyCode::Enter);
    press(&mut a, KeyCode::Char('2'));
    press(&mut a, KeyCode::Char('/'));
    typed(&mut a, "zzzz");
    assert!(!render(&mut a, 137, 41).contains("search.nixos.org"));
}

#[test]
fn a_setting_that_does_nothing_doesnt_say_it_overrules() {
    let mut a = app();
    a.config = Some(trek_core::installed::Config::File);
    press(&mut a, KeyCode::Char('5'));
    let mut c = trek_core::config::sample();
    // `lib.mkForce (lib.mkIf false true)`
    c.files[0].settings[2].force = Some(50);
    a.on_msg(app::Msg::Settings(Box::new(Ok(c))));
    // The odd one is first.
    let s = render(&mut a, 137, 41);
    assert!(s.contains("isn't true now, so it does nothing"), "{s}");
    assert!(!s.contains("overrules"), "{s}");
}

#[test]
fn a_part_of_an_option_is_described_as_itself() {
    let mut a = app();
    a.config = Some(trek_core::installed::Config::File);
    press(&mut a, KeyCode::Char('5'));
    let mut c = trek_core::config::sample();
    let meaning = |d: &str| {
        let mut m = trek_core::config::Meaning::default();
        m.description = d.into();
        m
    };
    let users = "Additional user accounts to be created.";
    c.options.insert("users.users".into(), meaning(users));
    let groups = "The user's auxiliary groups.";
    let sub = "users.users.<name>.extraGroups";
    c.options.insert(sub.into(), meaning(groups));
    let at_extra_groups = |a: &mut app::App| {
        press(a, KeyCode::Down);
        press(a, KeyCode::Down);
        render(a, 137, 41)
    };
    // Only its option is known: said so.
    let mut b = app();
    b.config = a.config.clone();
    press(&mut b, KeyCode::Char('5'));
    b.on_msg(app::Msg::Settings(Box::new(Ok(c.clone()))));
    let s = at_extra_groups(&mut b);
    assert!(s.contains("What users.users is for:"), "{s}");
    assert!(s.contains(users), "{s}");
    // Its own.
    c.files[0].settings[1].described_by = Some(sub.into());
    a.on_msg(app::Msg::Settings(Box::new(Ok(c))));
    let s = at_extra_groups(&mut a);
    assert!(s.contains(groups), "{s}");
    assert!(!s.contains(users) && !s.contains("is for:"), "{s}");
}

#[test]
fn a_config_that_cant_be_read_says_why_whole() {
    let e = "getting status of '/root/secret.nix': Permission denied, so it can't be read";
    for (w, h) in [(60, 16), (80, 24), (137, 41)] {
        let mut a = app();
        a.config = Some(trek_core::installed::Config::File);
        press(&mut a, KeyCode::Char('5'));
        a.on_msg(app::Msg::Settings(Box::new(Err(e.into()))));
        let s = render(&mut a, w, h);
        // Where the file would be, there's none: the details take it.
        assert!(s.contains("be read "), "{w}x{h}:\n{s}");
    }
}

/// A config with a long list, a heading over six settings and one over
/// two.
fn config_with_much() -> trek_core::config::YourConfig {
    use trek_core::config::{Setting, Value};
    let mut c = trek_core::config::sample();
    let setting = |name: &str, kind: &str, text: &str, items: Vec<String>| Setting {
        name: name.into(),
        option: Some(name.into()),
        line: Some(3),
        value: Value {
            kind: kind.into(),
            text: text.into(),
            items,
            ..Default::default()
        },
        on: true,
        sure: true,
        ..Setting::default()
    };
    let f = &mut c.files[0];
    let packages = (1..=14).map(|i| format!("pkg{i}-1.{i}")).collect();
    let mut list = setting("environment.systemPackages", "list", "14", packages);
    list.item_lines = (10..24).collect();
    f.settings.push(list);
    for o in ["enable", "enableCompletion", "promptInit", "a", "b", "c"] {
        f.settings.push(setting(
            &format!("programs.zsh.{o}"),
            "bool",
            "true",
            vec![],
        ));
    }
    for o in ["enable", "package"] {
        f.settings.push(setting(
            &format!("services.locate.{o}"),
            "bool",
            "true",
            vec![],
        ));
    }
    c
}

#[test]
fn an_opened_heading_stays_open_when_a_re_read_changes_its_count() {
    let mut a = app();
    a.config = Some(trek_core::installed::Config::File);
    press(&mut a, KeyCode::Char('5'));
    a.on_msg(app::Msg::Settings(Box::new(Ok(config_with_much()))));
    render(&mut a, 137, 41);
    let zsh = |a: &App| {
        a.level()
            .rows
            .iter()
            .position(|r| matches!(r, app::Row::Bunch(0, 4)))
            .unwrap()
    };
    a.move_to(zsh(&a));
    press(&mut a, KeyCode::Enter);
    press(&mut a, KeyCode::Down);
    let on = a.selected_row().and_then(|r| a.row_name(r));
    // One of zsh's six goes: five, which would start open anyway.
    let mut c = config_with_much();
    c.files[0].settings.remove(9);
    a.on_msg(app::Msg::Settings(Box::new(Ok(c))));
    let s = render(&mut a, 137, 41);
    assert!(s.contains("▾ programs.zsh"), "{s}");
    assert_eq!(a.selected_row().and_then(|r| a.row_name(r)), on);
    // And back to six: still open, as it was left.
    a.on_msg(app::Msg::Settings(Box::new(Ok(config_with_much()))));
    assert!(render(&mut a, 137, 41).contains("▾ programs.zsh"));
    // Under a filter all is open, and nothing opens or closes.
    press(&mut a, KeyCode::Char('/'));
    typed(&mut a, "pkg1");
    press(&mut a, KeyCode::Enter);
    let s = render(&mut a, 137, 41);
    assert!(s.contains("▾ environment.systemPackages"), "{s}");
    assert!(!a.can_fold());
    let list = a
        .level()
        .rows
        .iter()
        .position(|r| matches!(r, app::Row::Setting(0, 3, _)));
    if let Some(i) = list {
        a.move_to(i);
        press(&mut a, KeyCode::Enter);
        assert!(render(&mut a, 137, 41).contains("▾ environment.systemPackages"));
    }
}

#[test]
fn a_setting_at_its_default_says_so_in_words_and_in_one_when_short() {
    let mut a = app();
    a.config = Some(trek_core::installed::Config::File);
    press(&mut a, KeyCode::Char('5'));
    let mut c = trek_core::config::sample();
    c.files[0].settings[0].as_normal = true;
    a.yours.read = Some(std::sync::Arc::new(c));
    a.rebuild_rows();
    let s = render(&mut a, 137, 41);
    assert!(s.contains("already the default"), "{s}");
    assert!(!s.contains("as normal"), "{s}");
    let s = render(&mut a, 60, 16);
    assert!(s.contains("default"), "{s}");
}

#[test]
fn a_config_kept_from_before_says_so_and_dims_what_an_edit_touched() {
    let mut a = app();
    a.config = Some(trek_core::installed::Config::File);
    press(&mut a, KeyCode::Char('5'));
    let mut c = trek_core::config::sample();
    c.edited = Some([(0, 0)].into());
    a.yours.read = Some(std::sync::Arc::new(c));
    a.yours.kept_at = Some(trek_core::load::now() - 7200);
    a.rebuild_rows();
    let s = render(&mut a, 137, 41);
    assert!(s.contains("as it was 2 hours ago"), "{s}");
    assert!(s.contains("edited since"), "{s}");
    assert_eq!(s.matches("edited since").count(), 1, "{s}");
    // A reading now replaces it, and with it what was said.
    a.on_msg(app::Msg::Settings(Box::new(
        Ok(trek_core::config::sample()),
    )));
    let s = render(&mut a, 137, 41);
    assert!(
        !s.contains("as it was") && !s.contains("edited since"),
        "{s}"
    );
    // One that fails keeps it, as of then.
    a.yours.read = Some(std::sync::Arc::new(trek_core::config::sample()));
    a.yours.kept_at = Some(trek_core::load::now() - 7200);
    a.on_msg(app::Msg::Settings(Box::new(Err("no network".into()))));
    let s = render(&mut a, 137, 41);
    assert!(
        s.contains("as it was 2 hours ago") && s.contains("no network"),
        "{s}"
    );
}

#[test]
fn e_is_offered_only_where_it_opens_or_closes() {
    let mut a = app();
    a.config = Some(trek_core::installed::Config::File);
    press(&mut a, KeyCode::Char('5'));
    a.yours.read = Some(std::sync::Arc::new(config_with_much()));
    a.rebuild_rows();
    let has_e = |a: &App| keys::page_keys(a, 137, true).iter().any(|k| k.key == "e");
    assert!(has_e(&a));
    press(&mut a, KeyCode::Char('/'));
    press(&mut a, KeyCode::Char('u'));
    press(&mut a, KeyCode::Enter);
    assert!(a.filtered());
    assert!(!has_e(&a));
}

#[test]
fn a_read_that_failed_offers_to_read_again() {
    let mut a = app();
    a.config = Some(trek_core::installed::Config::File);
    press(&mut a, KeyCode::Char('5'));
    let has = |a: &App| {
        a.level()
            .rows
            .contains(&app::Row::Link(app::Link::ReadConfig))
    };
    a.yours.error = Some("it needs github:a/b, which isn't on this machine yet".into());
    a.rebuild_rows();
    assert!(has(&a));
    // While a reading is under way: what it's doing, not a link that
    // would do nothing.
    a.yours.reading = true;
    a.rebuild_rows();
    assert!(!has(&a));
    assert!(render(&mut a, 137, 41).contains("reading your config"));
}

#[test]
fn what_the_files_say_shows_until_nix_has_read_it() {
    let mut a = app();
    a.config = Some(trek_core::installed::Config::File);
    press(&mut a, KeyCode::Char('5'));
    let mut c = trek_core::config::sample();
    c.written_only = true;
    a.yours.read = Some(std::sync::Arc::new(c));
    a.yours.reading = true;
    a.rebuild_rows();
    let s = render(&mut a, 137, 41);
    assert!(
        s.contains("as your files write it · Nix is reading it"),
        "{s}"
    );
    a.on_msg(app::Msg::Settings(Box::new(
        Ok(trek_core::config::sample()),
    )));
    let s = render(&mut a, 137, 41);
    assert!(!s.contains("as your files write it"), "{s}");
}

#[test]
fn headings_and_long_lists_open_and_close() {
    let mut a = app();
    a.config = Some(trek_core::installed::Config::File);
    press(&mut a, KeyCode::Char('5'));
    a.on_msg(app::Msg::Settings(Box::new(Ok(config_with_much()))));
    let s = render(&mut a, 137, 41);
    // Big ones start closed, saying what's in them; small ones open.
    assert!(s.contains("▸ environment.systemPackages"), "{s}");
    assert!(s.contains("14 items: pkg1-1.1"), "{s}");
    assert!(s.contains("▸ programs.zsh"), "{s}");
    assert!(s.contains("6 settings: enable"), "{s}");
    assert!(!s.contains("enableCompletion  "), "{s}");
    assert!(s.contains("▾ services.locate"), "{s}");
    assert!(s.contains("package"), "{s}");
    // Enter opens the list: a row for each, read in the list.
    let at = |a: &App, f: &dyn Fn(&app::Row) -> bool| a.level().rows.iter().position(f);
    let list = at(&a, &|r| matches!(r, app::Row::Setting(0, 3, _))).unwrap();
    a.move_to(list);
    press(&mut a, KeyCode::Enter);
    let s = render(&mut a, 137, 41);
    assert!(s.contains("▾ environment.systemPackages"), "{s}");
    assert!(s.contains("pkg14"), "{s}");
    assert_eq!(
        a.level()
            .rows
            .iter()
            .filter(|r| matches!(r, app::Row::Item(..)))
            .count(),
        14
    );
    // ← on a thing in it goes up to it; ← again closes it.
    press(&mut a, KeyCode::Down);
    assert!(matches!(a.selected_row(), Some(app::Row::Item(0, 3, 0))));
    // Its own line, in the file beside.
    assert_eq!(config::source(&a).and_then(|s| s.2), Some(10));
    press(&mut a, KeyCode::Down);
    assert_eq!(config::source(&a).and_then(|s| s.2), Some(11));
    press(&mut a, KeyCode::Up);
    press(&mut a, KeyCode::Left);
    assert!(matches!(a.selected_row(), Some(app::Row::Setting(0, 3, _))));
    press(&mut a, KeyCode::Left);
    let items = |a: &App| {
        a.level()
            .rows
            .iter()
            .filter(|r| matches!(r, app::Row::Item(..)))
            .count()
    };
    assert_eq!(items(&a), 0);
    assert_eq!(a.tab, app::Tab::Config);
    // e opens everything, then closes everything.
    press(&mut a, KeyCode::Char('e'));
    let s = render(&mut a, 137, 41);
    assert!(s.contains("enableCompletion"), "{s}");
    assert_eq!(items(&a), 14);
    assert!(a.yours.all_open());
    press(&mut a, KeyCode::Char('e'));
    let s = render(&mut a, 137, 41);
    assert!(s.contains("▸ services.locate"), "{s}");
    // A filter looks inside what's closed.
    press(&mut a, KeyCode::Char('/'));
    typed(&mut a, "pkg13");
    let s = render(&mut a, 137, 41);
    assert!(s.contains("pkg13"), "{s}");
    for (w, h) in [(60, 16), (80, 24), (320, 75)] {
        render(&mut a, w, h);
    }
}

#[test]
fn your_config_shows_what_it_sets() {
    let mut a = app();
    a.config = Some(trek_core::installed::Config::File);
    press(&mut a, KeyCode::Char('5'));
    a.on_msg(app::Msg::Settings(Box::new(
        Ok(trek_core::config::sample()),
    )));
    let s = render(&mut a, 137, 41);
    for want in [
        "5 config",
        "configuration.nix  3 settings",
        "networking.useDHCP",
        "off",
        "wheel, audio",
        "worth a look  1 setting seems to do nothing",
        "▲ services.openssh.enable",
        "▲ on",
        "hardware-configuration.nix  no settings of its own",
        "not shown here",
        "what Home Manager sets",
        // What it means.
    ] {
        assert!(s.contains(want), "{want}:\n{s}");
    }
    // The first one is the odd one out; the rest are as they're written.
    press(&mut a, KeyCode::Down);
    let s = render(&mut a, 137, 41);
    for want in [
        // The file, around it.
        " 4    networking.useDHCP = false; # no",
        "set to          off (false)",
        "normally        on",
        "in              configuration.nix, line 4",
        "also set in     NixOS (tasks/net)",
        "Whether to use DHCP.",
        "See https://x.org.",
    ] {
        assert!(s.contains(want), "{want}:\n{s}");
    }
    // From the odd one to where it's written.
    press(&mut a, KeyCode::Home);
    press(&mut a, KeyCode::Enter);
    assert!(matches!(a.selected_row(), Some(app::Row::Setting(0, 2, _))));
    for (w, h) in [(60, 16), (80, 24), (100, 30), (320, 75)] {
        press(&mut a, KeyCode::Home);
        for _ in 0..5 {
            render(&mut a, w, h);
            press(&mut a, KeyCode::Down);
        }
    }
    assert!(render(&mut a, 60, 16).contains("5 config"));
    let s = render(&mut a, 137, 41);
    assert!(s.contains("`if` that isn't true now"), "{s}");
    press(&mut a, KeyCode::Char('c'));
    let first = a.command.as_ref().unwrap().items[0].shown.command.clone();
    let edit = " +6 /etc/nixos/configuration.nix";
    assert!(first.unwrap().ends_with(edit));
    press(&mut a, KeyCode::Esc);
    // Read again: the cursor stays, and a mistake takes nothing away.
    a.on_msg(app::Msg::Settings(Box::new(Err("oh no".into()))));
    let s = render(&mut a, 137, 41);
    assert!(
        s.contains("▲ oh no") && s.contains("networking.useDHCP"),
        "{s}"
    );
    assert_eq!(a.setting().unwrap().1.name, "services.openssh.enable");
    // Without a config.
    let mut a = app();
    a.no_config = "found no NixOS config in /etc/nixos".into();
    press(&mut a, KeyCode::Char('5'));
    let s = render(&mut a, 137, 41);
    assert!(s.contains("▲ found no NixOS config in /etc/nixos"), "{s}");
    assert!(s.contains("nix-trek --flake ~/nixos"), "{s}");
    // Installed says it too: it's why who asked for what isn't there.
    press(&mut a, KeyCode::Char('2'));
    let s = render(&mut a, 137, 41);
    assert!(s.contains("so it can't say who asked for what"), "{s}");
    assert!(s.contains("nix-trek --flake ~/nixos"), "{s}");
}

#[test]
fn a_flake_shows_what_it_is_made_from() {
    let mut a = app();
    let dir = "/homes/me/cfg".to_string();
    let name = "pc".to_string();
    a.config = Some(trek_core::installed::Config::Flake {
        dir,
        name,
        exact: true,
    });
    a.yours.flake = Some(std::sync::Arc::new(trek_core::inputs::sample()));
    press(&mut a, KeyCode::Char('5'));
    // At once; the rest takes asking.
    let s = render(&mut a, 137, 41);
    for want in [
        "▲ nixpkgs",
        "gets no more updates",
        "2 versions of it",
        "what your flake is made from  2 inputs",
        "nixos-25.11 · ",
        "→ read your config",
        " 3      nixpkgs.url = \"github:NixOS/nixpkgs/nixos-25.11\";",
        "from            github:NixOS/nixpkgs",
        "That NixOS release gets no more updates",
    ] {
        assert!(s.contains(want), "{want}:\n{s}");
    }
    press(&mut a, KeyCode::Down);
    let s = render(&mut a, 137, 41);
    assert!(s.contains("tool's          fff9999"), "{s}");
    assert!(
        s.contains("inputs.tool.inputs.nixpkgs.follows = \"nixpkgs\";"),
        "{s}"
    );
    press(&mut a, KeyCode::Up);
    press(&mut a, KeyCode::Enter);
    assert_eq!(a.selected_row(), Some(&app::Row::Input(0)));
    press(&mut a, KeyCode::Down);
    let s = render(&mut a, 137, 41);
    assert!(
        s.contains("needs           again (your nixpkgs), nixpkgs, utils"),
        "{s}"
    );
    press(&mut a, KeyCode::Char('c'));
    let first = a.command.as_ref().unwrap().items[0].shown.command.clone();
    assert!(
        first
            .unwrap()
            .ends_with("nix flake update tool --flake /homes/me/cfg")
    );
    press(&mut a, KeyCode::Esc);
    for (w, h) in [(60, 16), (80, 24), (320, 75)] {
        press(&mut a, KeyCode::Home);
        for _ in 0..5 {
            render(&mut a, w, h);
            press(&mut a, KeyCode::Down);
        }
    }
}

#[test]
fn an_update_can_fail_or_come_too_late() {
    let mut a = next_app();
    answer(&mut a, update::Answer::Check(Err("no network".into())));
    let s = render(&mut a, 137, 41);
    assert!(
        s.contains("▲ no network")
            && s.contains("→ your config edits")
            && s.contains("→ check for updates again"),
        "{s}"
    );
    press(&mut a, KeyCode::Up);
    // An answer about the system before this one says nothing.
    a.update.reset();
    answer(
        &mut a,
        update::Answer::Check(Ok(trek_core::update::Check::sample())),
    );
    assert!(a.update.check.is_none());
    // Without a config there is no next one.
    let mut a = app();
    press(&mut a, KeyCode::Char('3'));
    assert!(!render(&mut a, 137, 41).contains("preview updates and changes"));
}

/// The cleanup page of a store with one old generation.
fn cleanup_app() -> App {
    let l = trek_core::fixture::with_old_generation();
    let mut a = App::new_with(l, Theme::new(true, true));
    a.rebuild_rows();
    press(&mut a, KeyCode::Char('x'));
    a
}

#[test]
fn a_cleanup_can_let_go_of_build_links() {
    let mut a = cleanup_app();
    a.projects = vec![trek_core::projects::Project {
        dir: "/homes/alice/src/moo".into(),
        links: vec!["/homes/alice/src/moo/result".into()],
        build_links: vec!["/homes/alice/src/moo/result".into()],
        frees: 5 << 20,
        ..Default::default()
    }];
    a.rebuild_rows();
    let at = a.level().rows.iter();
    let at = at.clone().position(|r| *r == app::Row::Project(0)).unwrap();
    a.move_to(at);
    let s = render(&mut a, 137, 41);
    for want in [
        "links your builds left",
        "[ ] ",
        "src/moo",
        "a build link",
        "your files in it stay",
        "⏎ tick",
    ] {
        assert!(s.contains(want), "{want}:\n{s}");
    }
    press(&mut a, KeyCode::Enter);
    assert!(render(&mut a, 137, 41).contains("[x] "));
    // Ticking generations leaves it ticked.
    press(&mut a, KeyCode::Char('a'));
    assert_eq!(a.ticked.len(), 2);
    press(&mut a, KeyCode::Char('a'));
    assert_eq!(a.ticked.len(), 1);
    press(&mut a, KeyCode::Char('x'));
    let s = render(&mut a, 137, 41);
    assert!(s.contains("rm /homes/alice/src/moo/result"), "{s}");
    assert!(s.contains("your files in them stay"), "{s}");
    for (w, h) in [(60, 16), (80, 24), (320, 75)] {
        render(&mut a, w, h);
    }
    press(&mut a, KeyCode::Esc);
    // A root that is one of its links: x goes to it, ticked.
    a.ticked.clear();
    press(&mut a, KeyCode::Esc);
    to_roots(&mut a);
    loop {
        let is = match (a.selected_row(), &a.data) {
            (Some(app::Row::Holder(h)), Some(d)) => {
                let roots = &d.analysis.holders[*h].roots;
                roots
                    .iter()
                    .any(|&r| d.roots[r].link.ends_with("moo/result"))
            }
            _ => false,
        };
        if is {
            break;
        }
        press(&mut a, KeyCode::Down);
    }
    press(&mut a, KeyCode::Char('x'));
    assert_eq!(a.selected_row(), Some(&app::Row::Project(0)));
    assert_eq!(a.ticked.len(), 1);
}

#[test]
fn a_profile_it_wont_empty_says_how_to_remove_it() {
    let l = trek_core::fixture::with_a_profile_of_its_own();
    let mut a = App::new_with(l, Theme::new(true, true));
    a.rebuild_rows();
    press(&mut a, KeyCode::Char('x'));
    let s = render(&mut a, 137, 41);
    // The system's in use and booted ones can't; bench's won't.
    assert_eq!(s.matches("won't delete").count(), 1, "{s}");
    let at = a
        .choices
        .iter()
        .position(|c| c.link.ends_with("bench-2-link"));
    let at = at.unwrap();
    let gens = |r: &app::Row| matches!(r, app::Row::Gen(_));
    let first = a.level().rows.iter().position(gens).unwrap();
    let row = (first..a.level().rows.len())
        .filter(|&i| gens(&a.level().rows[i]))
        .find(|&i| {
            matches!(&a.level().rows[i], app::Row::Gen(g) if a.choice(g).is_some_and(|c| c.link == a.choices[at].link))
        })
        .unwrap();
    a.move_to(row);
    let s = render(&mut a, 137, 41);
    assert!(s.contains("c shows how to remove it"), "{s}");
    press(&mut a, KeyCode::Enter);
    assert!(a.ticked.is_empty());
    assert!(a.toast.as_ref().unwrap().0.contains("won't delete"));
    press(&mut a, KeyCode::Char('c'));
    let s = render(&mut a, 137, 41);
    assert!(s.contains("to remove this profile"), "{s}");
}

#[test]
fn cleanup_ticks_only_what_may_go() {
    let mut a = cleanup_app();
    let s = render(&mut a, 137, 41);
    assert!(s.contains("clean up: free 286 MiB"), "{s}");
    assert_eq!(s.matches("can't delete").count(), 2, "{s}");
    let to = |a: &mut App, n: u32| {
        let links: Vec<_> = a.choices.iter().map(|c| c.number).collect();
        let i = links.iter().position(|&x| x == n).unwrap();
        let gens = |r: &app::Row| matches!(r, app::Row::Gen(_));
        let first = a.level().rows.iter().position(gens).unwrap();
        a.move_to(first + i);
    };
    // The one in use, and the one booted: no.
    for n in [2, 1] {
        to(&mut a, n);
        press(&mut a, KeyCode::Enter);
        assert!(a.ticked.is_empty());
        assert!(a.toast.as_ref().unwrap().0.contains("can't be deleted"));
    }
    to(&mut a, 0);
    press(&mut a, KeyCode::Char(' '));
    assert_eq!(a.ticked.len(), 1);
    let s = render(&mut a, 137, 41);
    assert!(s.contains("[x] 0"), "{s}");
    assert!(s.contains("clean up: free 391 MiB"), "{s}");
    press(&mut a, KeyCode::Enter);
    assert!(a.ticked.is_empty());
    // All of them, and none.
    press(&mut a, KeyCode::Char('a'));
    assert_eq!(a.ticked.len(), 1);
    press(&mut a, KeyCode::Char('a'));
    assert!(a.ticked.is_empty());
}

#[test]
fn a_commands_warnings_fit_on_a_small_screen() {
    let l = trek_core::fixture::with_old_generation();
    let mut a = App::new_with(l, Theme::new(true, true));
    a.rebuild_rows();
    press(&mut a, KeyCode::Char('3'));
    a.move_to(usize::MAX);
    while !matches!(a.selected_generation(), Some(("system", g)) if g.number == 0) {
        press(&mut a, KeyCode::Up);
    }
    press(&mut a, KeyCode::Char('c'));
    for _ in 0..3 {
        for (w, h) in [(60, 16), (80, 24), (137, 41)] {
            let s = render(&mut a, w, h);
            for want in ["❯", "! needs sudo", "esc close", "! "] {
                assert!(s.contains(want), "{want} {w}x{h}:\n{s}");
            }
        }
        press(&mut a, KeyCode::Down);
    }
    // The last of a long list is in sight too.
    for _ in 0..40 {
        press(&mut a, KeyCode::Down);
    }
    assert!(render(&mut a, 60, 16).contains("❯ script"));
}

#[test]
fn scrolling_back_up_shows_the_heading() {
    let l = trek_core::fixture::with_old_generation();
    let mut a = App::new_with(l, Theme::new(true, true));
    a.rebuild_rows();
    press(&mut a, KeyCode::Char('3'));
    a.config = None;
    let more: Vec<app::Row> = a.level().rows.iter().cycle().take(60).cloned().collect();
    a.stack.last_mut().unwrap().rows = more;
    for key in [KeyCode::Home, KeyCode::PageUp, KeyCode::Up] {
        press(&mut a, KeyCode::End);
        assert!(a.level().selected > 40);
        render(&mut a, 80, 24);
        assert!(a.level().offset > 0);
        for _ in 0..60 {
            press(&mut a, key);
            render(&mut a, 80, 24);
        }
        assert_eq!(a.level().offset, 0, "{key:?}");
    }
}

#[test]
fn a_list_shows_its_end_and_fills_a_taller_window() {
    let l = trek_core::fixture::with_old_generation();
    let mut a = App::new_with(l, Theme::new(true, true));
    a.rebuild_rows();
    press(&mut a, KeyCode::Char('3'));
    a.config = None;
    let mut more: Vec<app::Row> = a.level().rows.iter().cycle().take(60).cloned().collect();
    more.push(app::Row::Note("the last word on this page".into()));
    a.stack.last_mut().unwrap().rows = more;
    // What comes after the last row the cursor can reach is in sight.
    press(&mut a, KeyCode::End);
    let s = render(&mut a, 100, 20);
    assert!(s.contains("the last word on this page"), "{s}");
    // A taller window: the list still fills it. (Its height is a page
    // and the heading that stays on top.)
    let s = render(&mut a, 100, 40);
    assert!(s.contains("the last word on this page"), "{s}");
    assert_eq!(a.level().offset, 61 - (a.page + 1));
    // A shorter list: no longer scrolled past its end.
    a.stack.last_mut().unwrap().rows.truncate(30);
    render(&mut a, 100, 20);
    assert_eq!(a.level().offset, 30 - (a.page + 1));
}

#[test]
fn a_filtered_heading_says_how_many_under_it_match() {
    let mut a = app();
    press(&mut a, KeyCode::Char('2'));
    press(&mut a, KeyCode::Char('/'));
    typed(&mut a, "firefox");
    press(&mut a, KeyCode::Enter);
    assert!(a.level().view == app::View::Installed);
    let s = render(&mut a, 137, 41);
    assert!(s.contains("1 match ·"), "{s}");
}

#[test]
fn a_heading_kept_over_what_matches_isnt_counted_as_a_match() {
    let mut a = app();
    a.config = Some(trek_core::installed::Config::File);
    press(&mut a, KeyCode::Char('5'));
    // What one setting under a heading is set to has the words; the
    // heading doesn't, but stays over it.
    let mut c = config_with_much();
    let settings = c.files[0].settings.iter_mut();
    let mut zsh = settings.filter(|s| s.name.starts_with("programs.zsh."));
    zsh.next().unwrap().value.text = "xyzzy".into();
    a.on_msg(app::Msg::Settings(Box::new(Ok(c))));
    press(&mut a, KeyCode::Char('/'));
    typed(&mut a, "xyzzy");
    press(&mut a, KeyCode::Enter);
    let rows = &a.level().rows;
    assert!(
        rows.iter().any(|r| matches!(r, app::Row::Bunch(..))),
        "{rows:?}"
    );
    let settings = rows.iter().filter(|r| matches!(r, app::Row::Setting(..)));
    assert_eq!(settings.count(), 1, "{rows:?}");
    let s = render(&mut a, 137, 41);
    let title = s.lines().find(|l| l.contains("/ xyzzy")).unwrap_or(&s);
    assert!(title.contains("/ xyzzy  1 match "), "{s}");
    // The heading over them counts the same way.
    assert!(!s.contains("2 matches"), "{s}");
    assert!(s.matches("1 match").count() >= 2, "{s}");
}

#[test]
fn a_filter_of_spaces_is_no_filter() {
    let mut a = app();
    press(&mut a, KeyCode::Char('2'));
    press(&mut a, KeyCode::Char('/'));
    typed(&mut a, "  ");
    press(&mut a, KeyCode::Enter);
    assert!(a.level().narrow.filter.is_empty());
    let s = render(&mut a, 100, 30);
    assert!(!s.contains("clear filter") && !s.contains("matches"), "{s}");
}

#[test]
fn a_filter_shows_what_matches_under_its_heading() {
    let mut a = app();
    press(&mut a, KeyCode::Char('3'));
    press(&mut a, KeyCode::Down);
    press(&mut a, KeyCode::Char('/'));
    // Letters that are keys elsewhere, too.
    typed(&mut a, "Firefox q");
    assert!(!a.quit);
    press(&mut a, KeyCode::Backspace);
    press(&mut a, KeyCode::Backspace);
    let s = render(&mut a, 137, 41);
    for want in ["/ Firefox█", "system  1 match", "◉ 2", "type to filter"] {
        assert!(s.contains(want), "{want}:\n{s}");
    }
    assert!(!s.contains("alice's profile"), "{s}");
    // It stays while you look around, and over a reload.
    press(&mut a, KeyCode::Enter);
    assert!(!a.typing);
    press(&mut a, KeyCode::Enter);
    a.rebuild_rows();
    press(&mut a, KeyCode::Esc);
    let s = render(&mut a, 137, 41);
    assert!(
        s.contains("/ Firefox ") && s.contains("esc clear filter"),
        "{s}"
    );
    // Esc clears it, with the cursor on the same thing.
    let on = a.selected_row().cloned();
    press(&mut a, KeyCode::Esc);
    assert_eq!(a.selected_row().cloned(), on);
    assert!(render(&mut a, 137, 41).contains("alice's profile"));
    for (w, h) in [(60, 16), (80, 24), (320, 75)] {
        press(&mut a, KeyCode::Char('/'));
        render(&mut a, w, h);
        press(&mut a, KeyCode::Esc);
    }
}

#[test]
fn a_filter_that_matches_nothing_can_search_everything() {
    let mut a = app();
    press(&mut a, KeyCode::Char('3'));
    press(&mut a, KeyCode::Char('/'));
    typed(&mut a, "cowsay");
    let s = render(&mut a, 137, 41);
    assert!(s.contains("0 matches"), "{s}");
    assert!(s.contains("search your store and nixpkgs"), "{s}");
    press(&mut a, KeyCode::Enter);
    let s = render(&mut a, 137, 41);
    assert!(s.contains("cowsay-3.8.4"), "{s}");
    press(&mut a, KeyCode::Esc);
    press(&mut a, KeyCode::Esc);
    assert!(a.level().narrow.filter.is_empty());
    // Nothing is hidden where things are ticked: `/` says why.
    press(&mut a, KeyCode::Char('x'));
    press(&mut a, KeyCode::Char('/'));
    assert!(!a.typing);
    assert_eq!(a.level().view, app::View::Cleanup);
    assert!(a.toast.as_ref().unwrap().0.contains("ticked out of sight"));
}

#[test]
fn lists_sort_another_way() {
    let mut a = app();
    press(&mut a, KeyCode::Char('4'));
    let garbage = |r: &app::Row| *r == app::Row::Bucket(app::Bucket::Garbage);
    let at = a.level().rows.iter().position(garbage).unwrap();
    a.move_to(at);
    press(&mut a, KeyCode::Enter);
    let names = |a: &App| -> Vec<String> {
        let d = a.data.as_ref().unwrap();
        let paths = a.level().rows.iter().filter_map(|r| r.path());
        paths
            .map(|p| d.snapshot.display_name(p).to_string())
            .collect()
    };
    assert_eq!(names(&a), ["gcc-15.3.0", "python3-3.13.12"]);
    press(&mut a, KeyCode::Char('/'));
    typed(&mut a, "gcc");
    assert_eq!(names(&a), ["gcc-15.3.0"]);
    press(&mut a, KeyCode::Esc);
    // Everything, when it's what is looked through.
    press(&mut a, KeyCode::Char('3'));
    press(&mut a, KeyCode::Enter);
    press(&mut a, KeyCode::Char('a'));
    let bigger = names(&a);
    press(&mut a, KeyCode::Char('o'));
    let mut sorted = bigger.clone();
    sorted.sort();
    assert_eq!(names(&a), sorted);
    assert!(render(&mut a, 137, 41).contains("by name"));
    press(&mut a, KeyCode::Char('o'));
    assert_eq!(names(&a), bigger);
}

#[test]
fn sorting_keeps_the_cursor_on_its_row() {
    let mut a = app();
    press(&mut a, KeyCode::Char('3'));
    press(&mut a, KeyCode::Enter);
    press(&mut a, KeyCode::Char('a'));
    // Not the first row: that is where a new order starts.
    press(&mut a, KeyCode::End);
    let was = a.selected_path();
    let at = a.level().selected;
    assert!(was.is_some());
    press(&mut a, KeyCode::Char('o'));
    assert_eq!(a.selected_path(), was);
    press(&mut a, KeyCode::Char('o'));
    assert_eq!((a.selected_path(), a.level().selected), (was, at));
}

#[test]
fn what_a_path_needs_sorts_by_its_columns() {
    let mut a = app();
    press(&mut a, KeyCode::Char('3'));
    press(&mut a, KeyCode::Enter);
    assert!(matches!(a.level().view, app::View::Needs(_)));
    let toast = |a: &App| a.toast.as_ref().unwrap().0.clone();
    let with_deps = |a: &App| -> Vec<u64> {
        let deps = a.level().rows.iter().filter_map(|r| match r {
            app::Row::Dep(d) => Some(d.closure_bytes),
            _ => None,
        });
        deps.collect()
    };
    press(&mut a, KeyCode::Char('o'));
    assert_eq!(toast(&a), "sorted by size with deps");
    let sizes = with_deps(&a);
    assert!(
        sizes.len() > 1 && sizes.is_sorted_by(|x, y| x >= y),
        "{sizes:?}"
    );
    press(&mut a, KeyCode::Char('o'));
    press(&mut a, KeyCode::Char('o'));
    assert_eq!(toast(&a), "sorted by what it adds");
}

#[test]
fn space_counts_roots_as_status_and_help_do() {
    let mut a = app();
    press(&mut a, KeyCode::Char('4'));
    let s = render(&mut a, 137, 41);
    let d = a.data.as_ref().unwrap();
    // Links, not the paths they lead to: several can share one.
    assert_ne!(d.roots.len(), d.analysis.holders.len());
    let n = trek_core::format::plural(d.roots.len() as u64, "root", "roots");
    let row = s.lines().find(|l| l.contains("every root")).unwrap();
    assert!(row.contains(&format!(" {n}")), "{s}");
}

#[test]
fn the_roots_list_can_name_hidden_programs() {
    // Not where Nix can't name them, even for root (macOS).
    let mut a = app();
    to_roots(&mut a);
    let s = render(&mut a, 137, 41);
    assert!(!s.contains("name hidden programs"), "{s}");
    // Where it can read /proc (Linux).
    let mut l = trek_core::fixture::loaded();
    l.ctx.read_proc = true;
    let mut a = App::new_with(l, Theme::new(true, true));
    a.rebuild_rows();
    to_roots(&mut a);
    let s = render(&mut a, 137, 41);
    assert!(s.contains("name hidden programs"), "{s}");
    // Narrower, its name stays whole and the note goes.
    for (w, h) in [(100, 30), (80, 24), (60, 16)] {
        let s = render(&mut a, w, h);
        assert!(s.contains("→ name hidden programs"), "{w}x{h}\n{s}");
    }
    // The cursor doesn't start on it.
    assert!(matches!(a.selected_row(), Some(app::Row::Holder(_))));
    press(&mut a, KeyCode::Up);
    press(&mut a, KeyCode::Enter);
    assert!(a.want_sudo);
}

#[test]
fn pasted_text_and_ctrl_letters_press_nothing() {
    let mut a = app();
    press(&mut a, KeyCode::Char('3'));
    let before = (a.stack.len(), a.level().view.clone());
    // Ctrl or alt with a letter does nothing: ctrl-q isn't q.
    for m in [KeyModifiers::CONTROL, KeyModifiers::ALT] {
        for c in "qxy/s".chars() {
            on_key(&mut a, KeyEvent::new(KeyCode::Char(c), m));
        }
    }
    assert!(!a.quit && !a.typing && a.cleaning.is_none());
    assert_eq!((a.stack.len(), a.level().view.clone()), before);
    // A paste is no keys at all.
    on_paste(&mut a, "xyq");
    assert!(!a.quit && a.cleaning.is_none());
    // While typing, it's text: one line, nothing odd.
    press(&mut a, KeyCode::Char('/'));
    on_paste(&mut a, "fire\u{1b}fox\nq");
    assert_eq!(a.level().narrow.filter, "firefox");
    on_key(
        &mut a,
        KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL),
    );
    assert!(a.quit);
}

#[test]
fn a_busy_nix_pushes_no_roots_off_the_list() {
    let l = trek_core::fixture::with_a_busy_nix();
    let mut a = App::new_with(l, Theme::new(true, true));
    a.rebuild_rows();
    to_roots(&mut a);
    let d = a.data.as_ref().unwrap();
    let tiny = |r: &app::Row| match r {
        app::Row::Holder(h) => d.snapshot.display_name(d.analysis.holders[*h].target) == "tiny-1.0",
        _ => false,
    };
    let l = a.level();
    assert!(l.rows.iter().any(tiny));
    assert_eq!(l.truncated, None);
    assert!(l.rows.contains(&app::Row::Link(app::Link::InUse)));
    // Sorted, they stay folded, the line for them after the roots.
    let holders = |a: &App| {
        a.level()
            .rows
            .iter()
            .filter(|r| matches!(r, app::Row::Holder(_)))
            .count()
    };
    let before = holders(&a);
    press(&mut a, KeyCode::Char('o'));
    assert_eq!(holders(&a), before);
    let rows = &a.level().rows;
    let link = rows
        .iter()
        .position(|r| *r == app::Row::Link(app::Link::InUse));
    let last = rows.iter().rposition(|r| matches!(r, app::Row::Holder(_)));
    assert_eq!(link, last.map(|i| i + 1));
    // Filtered, they're looked through.
    press(&mut a, KeyCode::Char('/'));
    typed(&mut a, "in use");
    assert!(!a.level().rows.contains(&app::Row::Link(app::Link::InUse)));
}

#[test]
fn what_running_programs_use_lights_only_that_on_the_map() {
    let l = trek_core::fixture::with_a_busy_nix();
    let mut a = App::new_with(l, Theme::new(true, true));
    a.rebuild_rows();
    to_roots(&mut a);
    let at = a
        .level()
        .rows
        .iter()
        .position(|r| *r == app::Row::Link(app::Link::InUse));
    a.move_to(at.unwrap());
    let set = a
        .page_map()
        .and_then(|m| m.set.clone())
        .expect("a set to light");
    let d = a.data.as_ref().unwrap();
    let bit = trek_core::roots::Category::RunningPrograms.bit();
    let want: Vec<bool> = d.analysis.mask.iter().map(|&m| m & bit != 0).collect();
    assert_eq!(set, want);
    assert!(set.iter().any(|&b| b) && !set.iter().all(|&b| b));
}

#[test]
fn cleanup_says_what_generations_free_together() {
    let l = trek_core::fixture::with_shared_generations();
    let mut a = App::new_with(l, Theme::new(true, true));
    a.rebuild_rows();
    press(&mut a, KeyCode::Char('3'));
    let s = render(&mut a, 137, 41);
    assert!(s.contains("both old ones: 105 MiB together"), "{s}");
    press(&mut a, KeyCode::Char('x'));
    let group = |r: &app::Row| matches!(r, app::Row::Gens(_));
    let at = a.level().rows.iter().position(group).unwrap();
    a.move_to(at);
    a.ticked.clear();
    a.plan = None;
    let s = render(&mut a, 137, 41);
    for want in [
        "packages from 3 January",
        "both go",
        "⏎ ticks all 2",
        "⏎ tick",
    ] {
        assert!(s.contains(want), "{want}:\n{s}");
    }
    press(&mut a, KeyCode::Enter);
    assert_eq!(a.ticked.len(), 2);
    assert_eq!(render(&mut a, 137, 41).matches("[x]").count(), 3);
    // One of them not, then all again, then none.
    press(&mut a, KeyCode::Down);
    press(&mut a, KeyCode::Enter);
    assert!(render(&mut a, 137, 41).contains("[-]"));
    press(&mut a, KeyCode::Up);
    press(&mut a, KeyCode::Enter);
    assert_eq!(a.ticked.len(), 2);
    press(&mut a, KeyCode::Enter);
    assert!(a.ticked.is_empty());
    a.toast = None;
    for (w, h) in [(60, 16), (80, 24), (320, 75)] {
        let s = render(&mut a, w, h);
        assert!(s.contains("packages from"), "{w}x{h}:\n{s}");
    }
}

#[test]
fn where_nix_cant_see_open_shells_the_question_says_to_close_them() {
    let open = |read_proc| {
        let mut l = trek_core::fixture::with_old_generation();
        l.ctx.read_proc = read_proc;
        let mut a = App::new_with(l, Theme::new(true, true));
        a.rebuild_rows();
        press(&mut a, KeyCode::Char('x'));
        press(&mut a, KeyCode::Char('x'));
        render(&mut a, 137, 60)
    };
    // macOS: no /proc.
    let note = "On this machine Nix sees only the programs running";
    let s = open(false);
    assert!(s.contains(note), "{s}");
    let s = open(true);
    assert!(!s.contains(note), "{s}");
}

#[test]
fn cleanup_asks_and_enter_is_not_yes() {
    let mut a = cleanup_app();
    press(&mut a, KeyCode::Char('a'));
    press(&mut a, KeyCode::Char('x'));
    let s = render(&mut a, 137, 41);
    for want in [
        "clean up?",
        "$ sudo nix-env -p /nix/var/nix/profiles/system --delete-generations 0",
        "You can't go back",
        "nix store gc",
    ] {
        assert!(s.contains(want), "{want}:\n{s}");
    }
    press(&mut a, KeyCode::Enter);
    press(&mut a, KeyCode::Char('x'));
    assert!(!a.is_cleaning());
    press(&mut a, KeyCode::Esc);
    assert!(a.cleaning.is_none());
    // Yes: in tests it only draws it.
    press(&mut a, KeyCode::Char('x'));
    render(&mut a, 137, 41);
    press(&mut a, KeyCode::Char('y'));
    assert!(a.is_cleaning());
    for (w, h) in [(60, 16), (80, 24), (137, 41), (320, 75)] {
        let s = render(&mut a, w, h);
        assert!(s.contains("freed") && s.contains("40%"), "{w}x{h}:\n{s}");
        assert!(s.contains("esc stop"), "{w}x{h}:\n{s}");
    }
    // `q` can't quit from under it.
    press(&mut a, KeyCode::Char('q'));
    assert!(!a.quit);
    let s = render(&mut a, 137, 41);
    assert!(s.contains("1 generation and 2 paths deleted"), "{s}");
    press(&mut a, KeyCode::Enter);
    assert!(a.cleaning.is_none());
}

#[test]
fn cleanup_shows_the_whole_question_before_it_can_be_answered() {
    let mut a = cleanup_app();
    press(&mut a, KeyCode::Char('a'));
    press(&mut a, KeyCode::Char('x'));
    // More steps than a small terminal has lines.
    if let Some(cleanup::Cleaning::Confirm(p, _)) = &mut a.cleaning {
        let step = p.steps[0].clone();
        p.steps.splice(0..0, vec![step; 9]);
    }
    let s = render(&mut a, 60, 16);
    assert!(s.contains("↓ read the rest"), "{s}");
    press(&mut a, KeyCode::Char('y'));
    assert!(!a.is_cleaning());
    for _ in 0..60 {
        press(&mut a, KeyCode::Down);
        render(&mut a, 60, 16);
    }
    let s = render(&mut a, 60, 16);
    assert!(s.contains("y yes, clean up"), "{s}");
    assert!(s.contains("nix store gc"), "{s}");
    // Up again, right away: it stops at the end, however often pressed.
    press(&mut a, KeyCode::Up);
    let up = render(&mut a, 60, 16);
    assert_ne!(up, s);
    press(&mut a, KeyCode::Char('y'));
    assert!(a.is_cleaning());
}

#[test]
fn a_boot_menu_left_behind_is_offered_with_nothing_to_delete() {
    use trek_core::cleanup::{Plan, Step, StepKind};
    let step = |kind, what: &str, argv: &[&str]| Step {
        kind,
        what: what.into(),
        argv: argv.iter().map(|s| s.to_string()).collect(),
        sudo: false,
        by_path: false,
    };
    let mut plan = Plan::default();
    plan.steps = vec![
        step(
            StepKind::BootMenu,
            "bring the boot menu up to date",
            &["switch", "boot"],
        ),
        step(
            StepKind::Collect,
            "collect the garbage",
            &["nix", "store", "gc"],
        ),
    ];
    plan.menu_behind = true;
    assert!(!plan.is_empty());
    assert_eq!(cleanup::offer(&plan), "bring the boot menu up to date");
    let mut a = cleanup_app();
    a.cleaning = Some(cleanup::Cleaning::Confirm(plan, 0));
    let s = render(&mut a, 137, 41);
    for want in ["Deletes nothing", "may list some that no longer start"] {
        assert!(s.contains(want), "{want}:\n{s}");
    }
    assert!(
        !s.contains("0 paths") && !s.contains("isn't touched"),
        "{s}"
    );
}

#[test]
fn a_ticks_every_older_generation_and_no_newer_one() {
    let l = trek_core::fixture::rolled_back();
    let mut a = App::new_with(l, Theme::new(true, true));
    a.rebuild_rows();
    press(&mut a, KeyCode::Char('x'));
    a.ticked.clear();
    press(&mut a, KeyCode::Char('a'));
    let ticked: Vec<&str> = a.ticked.iter().map(String::as_str).collect();
    assert_eq!(ticked, ["/nix/var/nix/profiles/system-0-link"]);
    // Again: none.
    press(&mut a, KeyCode::Char('a'));
    assert!(a.ticked.is_empty());
}

#[test]
fn no_cleanup_without_knowing_what_nix_keeps() {
    let mut l = trek_core::fixture::with_old_generation();
    l.roots_error = Some("cannot connect to the daemon".into());
    let mut a = App::new_with(l, Theme::new(true, true));
    a.rebuild_rows();
    press(&mut a, KeyCode::Char('x'));
    press(&mut a, KeyCode::Char('a'));
    press(&mut a, KeyCode::Char('x'));
    render(&mut a, 137, 41);
    assert!(a.cleaning.is_none());
    let s = render(&mut a, 137, 41);
    assert!(s.contains("can't clean up"), "{s}");
    // Nor a map of all that would go: the whole store.
    assert!(!s.contains("everything that would go"), "{s}");
    assert!(a.page_map().is_none());
}

#[test]
fn down_after_end_on_a_question_that_fits() {
    let mut a = cleanup_app();
    press(&mut a, KeyCode::Char('x'));
    render(&mut a, 320, 75);
    press(&mut a, KeyCode::End);
    render(&mut a, 320, 75);
    press(&mut a, KeyCode::Down);
    assert!(a.cleaning.is_some());
}

#[test]
fn the_question_follows_the_store() {
    let mut a = cleanup_app();
    press(&mut a, KeyCode::Char('a'));
    press(&mut a, KeyCode::Char('x'));
    render(&mut a, 137, 41);
    assert!(a.question_seen);
    // Meanwhile, elsewhere: back to generation 0.
    let mut l = trek_core::fixture::with_old_generation();
    for r in &mut l.roots {
        r.current = r.link == "/nix/var/nix/profiles/system-0-link";
    }
    a.reload_with(l);
    let Some(cleanup::Cleaning::Confirm(p, at)) = &a.cleaning else {
        panic!("the question closed")
    };
    assert_eq!((p.generations, *at), (0, 0));
    assert!(!a.question_seen);
    let s = render(&mut a, 137, 41);
    assert!(!s.contains("delete generation 0"), "{s}");
    // With nothing left to do, it closes.
    a.cleaning = None;
    press(&mut a, KeyCode::Char('x'));
    assert!(a.cleaning.is_some());
    let mut l = trek_core::fixture::with_old_generation();
    l.snapshot = trek_core::store::Snapshot::from_raw(vec![], &[]);
    l.roots.clear();
    a.reload_with(trek_core::load::Loaded::from_parts(
        l.snapshot, l.roots, l.system,
    ));
    assert!(a.cleaning.is_none());
}

#[test]
fn a_failed_refresh_is_tried_again_and_said() {
    let mut a = App::new_with(trek_core::fixture::loaded(), Theme::new(true, true));
    a.rebuild_rows();
    let failed = || {
        let mut l = trek_core::fixture::loaded();
        l.roots_error = Some("connection refused".into());
        l
    };
    a.reload_with(failed());
    let s = render(&mut a, 137, 41);
    assert!(s.contains("couldn't refresh"), "{s}");
    assert!(
        a.toast
            .as_ref()
            .is_some_and(|(t, _)| t.contains("connection refused"))
    );
    let (_, first) = a.retry.unwrap();
    // Again: no second toast, and a longer wait.
    a.toast = None;
    a.reload_with(failed());
    assert!(a.toast.is_none());
    assert!(a.retry.unwrap().1 > first);
    a.reload_with(trek_core::fixture::loaded());
    assert!(a.retry.is_none());
    assert!(!render(&mut a, 137, 41).contains("couldn't refresh"));
}

#[test]
fn no_cleanup_of_a_copy() {
    let mut l = trek_core::fixture::with_old_generation();
    l.other_store = Some("it read /tmp/copy/db.sqlite, not the store Nix uses".into());
    let mut a = App::new_with(l, Theme::new(true, true));
    a.rebuild_rows();
    press(&mut a, KeyCode::Char('x'));
    press(&mut a, KeyCode::Char('x'));
    assert!(a.cleaning.is_none());
    let s = render(&mut a, 137, 41);
    assert!(
        s.contains("can't clean up: it read /tmp/copy/db.sqlite"),
        "{s}"
    );
}

#[test]
fn the_question_pages_too() {
    let mut a = cleanup_app();
    press(&mut a, KeyCode::Char('a'));
    press(&mut a, KeyCode::Char('x'));
    if let Some(cleanup::Cleaning::Confirm(p, _)) = &mut a.cleaning {
        let step = p.steps[0].clone();
        p.steps.splice(0..0, vec![step; 9]);
    }
    let top = render(&mut a, 60, 16);
    assert!(top.contains("↓ read the rest"), "{top}");
    press(&mut a, KeyCode::PageDown);
    let next = render(&mut a, 60, 16);
    assert_ne!(next, top);
    press(&mut a, KeyCode::Home);
    assert_eq!(render(&mut a, 60, 16), top);
    press(&mut a, KeyCode::End);
    let end = render(&mut a, 60, 16);
    assert!(end.contains("y yes, clean up"), "{end}");
    press(&mut a, KeyCode::PageUp);
    assert_ne!(render(&mut a, 60, 16), end);
    press(&mut a, KeyCode::Char('y'));
    assert!(a.is_cleaning());
}

#[test]
fn the_size_after_a_cleanup_is_one_read_since() {
    let mut a = cleanup_app();
    a.pretend = false;
    let job = std::sync::Arc::new(trek_core::cleanup::Job::default());
    let mut plan = trek_core::cleanup::Plan::default();
    plan.paths = vec![1, 2];
    a.cleaning = Some(cleanup::Cleaning::Running(plan, job));
    // A reading started before it ended is under way.
    a.loading = true;
    a.on_msg(app::Msg::Cleaned(Box::new(Ok(Default::default()))));
    a.reload_with(trek_core::fixture::loaded());
    let s = render(&mut a, 100, 30);
    assert!(s.contains("Measuring your Nix store"), "{s}");
    // The one after fails: the size isn't known.
    a.loading = true;
    a.on_msg(app::Msg::Loaded(9, Box::new(Err("locked".into()))));
    let s = render(&mut a, 100, 30);
    assert!(!s.contains("Measuring") && !s.contains("store is"), "{s}");
    // One works.
    a.reload_with(trek_core::fixture::loaded());
    let s = render(&mut a, 100, 30);
    assert!(s.contains("Your Nix store is"), "{s}");
}

#[test]
fn being_told_to_end_is_ctrl_c() {
    let mut a = cleanup_app();
    a.pretend = false;
    let job = std::sync::Arc::new(trek_core::cleanup::Job::default());
    a.cleaning = Some(cleanup::Cleaning::Running(Default::default(), job.clone()));
    TOLD_TO_END.store(true, Ordering::Relaxed);
    if_told_to_end(&mut a);
    // The step under way ends first.
    assert!(job.stopping() && !a.quit);
    a.on_msg(app::Msg::Cleaned(Box::new(Ok(Default::default()))));
    assert!(a.quit);
}

#[test]
fn leaving_waits_for_a_cleanup_to_stop() {
    let mut a = cleanup_app();
    a.pretend = false;
    let job = std::sync::Arc::new(trek_core::cleanup::Job::default());
    let mut plan = trek_core::cleanup::Plan::default();
    plan.paths = vec![1, 2];
    a.cleaning = Some(cleanup::Cleaning::Running(plan, job.clone()));
    on_key(
        &mut a,
        KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL),
    );
    assert!(job.stopping() && !a.quit);
    // It got to the end all the same, and says so once the app is gone.
    let done = trek_core::cleanup::Progress {
        step: 1,
        bytes: 3 << 20,
        paths: 2,
        gone: vec![],
    };
    a.on_msg(app::Msg::Cleaned(Box::new(Ok(done))));
    assert!(a.quit);
    assert_eq!(
        a.cleanup_left().as_deref(),
        Some("Freed 3.0 MiB: deleted 2 paths.\n")
    );
}

#[test]
fn leaving_says_what_went_wrong_after() {
    let mut a = cleanup_app();
    a.pretend = false;
    let job = std::sync::Arc::new(trek_core::cleanup::Job::default());
    let mut plan = trek_core::cleanup::Plan::default();
    plan.steps = vec![trek_core::cleanup::Step {
        kind: trek_core::cleanup::StepKind::BootMenu,
        what: "take them out of the boot menu".into(),
        argv: vec!["switch".into(), "boot".into()],
        sudo: true,
        by_path: false,
    }];
    a.cleaning = Some(cleanup::Cleaning::Running(plan, job));
    on_key(
        &mut a,
        KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL),
    );
    a.on_msg(app::Msg::Cleaned(Box::new(Err(
        trek_core::cleanup::Failure {
            step: 0,
            stopped: false,
            message: "/boot is full".into(),
        },
    ))));
    assert!(a.quit);
    let said = a.cleanup_left().unwrap_or_default();
    assert!(
        said.contains("couldn't take them out of the boot menu"),
        "{said}"
    );
    assert!(said.contains("/boot is full"), "{said}");
}

#[test]
fn cleanup_says_what_went_wrong() {
    let mut a = cleanup_app();
    press(&mut a, KeyCode::Char('a'));
    press(&mut a, KeyCode::Char('x'));
    render(&mut a, 137, 41);
    press(&mut a, KeyCode::Char('y'));
    a.on_msg(app::Msg::Cleaned(Box::new(Err(
        trek_core::cleanup::Failure {
            step: 0,
            stopped: false,
            message: "permission denied".into(),
        },
    ))));
    let s = render(&mut a, 80, 24);
    assert!(
        s.contains("It couldn't delete generation 0 of the system"),
        "{s}"
    );
    assert!(s.contains("permission denied"), "{s}");
    assert!(s.contains("Nothing was deleted from the store"), "{s}");
    // What nix-trek concludes comes before Nix's own words, which on a
    // small screen are what's cut; the first line wraps.
    let at = |w: &str| s.find(w).unwrap();
    assert!(at("Nothing was deleted") < at("permission denied"), "{s}");
    let s = render(&mut a, 60, 16);
    assert!(s.contains("Nothing was deleted"), "{s}");
    assert!(s.contains("system.") || s.contains("the system"), "{s}");
}

#[test]
fn a_stopped_cleanup_says_what_it_did() {
    let mut a = cleanup_app();
    press(&mut a, KeyCode::Char('a'));
    press(&mut a, KeyCode::Char('x'));
    render(&mut a, 137, 41);
    press(&mut a, KeyCode::Char('y'));
    a.on_msg(app::Msg::Cleaned(Box::new(Err(
        trek_core::cleanup::Failure {
            step: 1,
            stopped: true,
            message: String::new(),
        },
    ))));
    // Stopped after the first step.
    let s = render(&mut a, 80, 24);
    assert!(s.contains("Stopped."), "{s}");
    assert!(s.contains("delete generation 0 of the system"), "{s}");
    let plan = match &a.cleaning {
        Some(cleanup::Cleaning::Over(p, ..)) => p.clone(),
        _ => panic!("not over"),
    };
    let f = trek_core::cleanup::Failure {
        step: 1,
        stopped: true,
        message: String::new(),
    };
    let done = trek_core::cleanup::Progress {
        step: 1,
        bytes: 3 << 20,
        paths: 2,
        gone: vec![],
    };
    let s = crate::cli::cleanup_failure(&plan, &f, &done);
    assert!(s.starts_with("nix-trek: stopped."), "{s}");
    assert!(
        s.contains("done before that: delete generation 0 of the system"),
        "{s}"
    );
    assert!(s.contains("freed before that: 3.0 MiB (2 paths)"), "{s}");
}

#[test]
fn a_cleanup_stopped_before_the_boot_menu_says_it_lists_what_went() {
    use trek_core::cleanup::{Failure, Plan, Step, StepKind};
    let step = |kind, what: &str, argv: &[&str]| Step {
        kind,
        what: what.into(),
        argv: argv.iter().map(|a| a.to_string()).collect(),
        sudo: true,
        by_path: false,
    };
    let mut plan = Plan::default();
    plan.generations = 1;
    plan.steps = vec![
        step(
            StepKind::DeleteGenerations,
            "delete generation 3 of the system",
            &[
                "nix-env",
                "--delete-generations",
                "/nix/var/nix/profiles/system",
                "3",
            ],
        ),
        step(
            StepKind::DeleteGenerations,
            "delete generation 7 of yours",
            &[
                "nix-env",
                "--delete-generations",
                "/homes/me/.local/state/nix/profiles/profile",
                "7",
            ],
        ),
        step(
            StepKind::BootMenu,
            "take them out of the boot menu",
            &[
                "/nix/var/nix/profiles/system/bin/switch-to-configuration",
                "boot",
            ],
        ),
        step(StepKind::Collect, "delete garbage", &["nix-store", "--gc"]),
    ];
    let done = trek_core::cleanup::Progress::default();
    let at = |step, stopped| Failure {
        step,
        stopped,
        message: "no".into(),
    };
    // Stopped, or failed, once the system's generations are gone.
    for f in [at(2, true), at(1, false)] {
        let s = crate::cli::cleanup_failure(&plan, &f, &done);
        assert!(s.contains("The boot menu still lists"), "{s}");
        assert!(s.contains("switch-to-configuration boot"), "{s}");
    }
    // Before, nothing is behind; after, it's written; and the boot
    // menu's own failure is said as such.
    for f in [at(0, true), at(3, false), at(2, false)] {
        let s = crate::cli::cleanup_failure(&plan, &f, &done);
        assert!(!s.contains("still lists"), "{s}");
    }
    // The same in the app.
    let mut a = cleanup_app();
    a.pretend = false;
    let job = std::sync::Arc::new(trek_core::cleanup::Job::default());
    a.cleaning = Some(cleanup::Cleaning::Over(plan, job, Err(at(2, true))));
    let s = render(&mut a, 80, 40);
    assert!(s.contains("The boot menu still lists"), "{s}");
    assert!(s.contains("switch-to-configuration boot"), "{s}");
}

#[test]
fn x_on_a_generation_ticks_it() {
    let mut a = App::new_with(
        trek_core::fixture::with_old_generation(),
        Theme::new(true, true),
    );
    a.rebuild_rows();
    press(&mut a, KeyCode::Char('3'));
    a.move_to(usize::MAX);
    while !matches!(a.selected_generation(), Some(("system", g)) if g.number == 0) {
        press(&mut a, KeyCode::Up);
    }
    press(&mut a, KeyCode::Char('x'));
    assert_eq!(a.ticked.len(), 1);
    assert_eq!(a.selected_generation().unwrap().1.number, 0);
    // The button says so, even when the rounded size doesn't change.
    let s = render(&mut a, 137, 41);
    assert!(s.contains("· 1 ticked"), "{s}");
}

#[test]
fn the_panes_stay_put_from_page_to_page() {
    for (w, h) in [(80, 24), (97, 30), (137, 41), (320, 75)] {
        let mut a = app();
        let (mut split, mut bottom) = (None, None);
        // Home, then a page from each tab, and deeper.
        for keys in ["1", "\n", "2", "\n", "3", "\n", "a", "4", "\n", "\n", "w"] {
            for c in keys.chars() {
                let k = if c == '\n' {
                    KeyCode::Enter
                } else {
                    KeyCode::Char(c)
                };
                press(&mut a, k);
            }
            // Where the list ends and where the map does.
            let s = render(&mut a, w, h);
            let edge: Vec<char> = s.lines().nth(1).unwrap().chars().collect();
            let across = edge.iter().position(|&c| c == '╮');
            assert_eq!(*split.get_or_insert(across), across, "after {keys:?}:\n{s}");
            // Home's map is as tall as installed and config leave it:
            // the panels that grow share the height there. Elsewhere
            // it stays where it was.
            if a.tab != app::Tab::Home {
                let down = s.lines().position(|l| l.ends_with('╯'));
                assert_eq!(*bottom.get_or_insert(down), down, "after {keys:?}:\n{s}");
            }
        }
    }
}

#[test]
fn the_config_read_under_another_page_leaves_installed_on_its_package() {
    use trek_core::installed::{Config, Origin, Origins};
    let mut a = app();
    a.config = Some(Config::File);
    press(&mut a, KeyCode::Char('2'));
    assert_eq!(a.asked, app::Asked::Reading);
    // On the last package, then down to what it needs while the
    // config is read.
    let rows = &a.level().rows;
    let last = rows.iter().rposition(|r| match r {
        app::Row::Package(p) => p.path.is_some(),
        _ => false,
    });
    a.move_to(last.expect("an installed package"));
    let Some(app::Row::Package(p)) = a.selected_row().cloned() else {
        unreachable!()
    };
    let name = a.places[p.place].items[p.index].name.clone();
    let was = a.selected_path();
    press(&mut a, KeyCode::Enter);
    assert_eq!(a.stack.len(), 2);
    // Read: it was asked for, so it goes first, under a heading.
    let origin = Origin::Listed {
        file: "configuration.nix".into(),
    };
    a.on_msg(app::Msg::Config(Ok(Origins {
        system_path: "other".into(),
        by: [(name, origin)].into_iter().collect(),
        ..Default::default()
    })));
    press(&mut a, KeyCode::Esc);
    assert_eq!(a.selected_path(), was, "{:?}", a.level().rows);
}

#[test]
fn installed_splits_once_the_config_is_read() {
    use trek_core::installed::{Config, Origin, Origins};
    let mut a = app();
    press(&mut a, KeyCode::Char('2'));
    let s = render(&mut a, 137, 41);
    assert!(s.contains("the system  2 packages"), "{s}");
    assert!(!s.contains("see which of these"), "{s}");
    // A flake is only read when asked to.
    a.config = Some(Config::Flake {
        dir: "/none".into(),
        name: "x".into(),
        exact: true,
    });
    a.rebuild_rows();
    let s = render(&mut a, 137, 41);
    assert!(s.contains("→ see which of these you asked for"), "{s}");
    // It can fail, and be tried again.
    let e = format!(
        "undefined variable 'x' {}git add LAST",
        "and so on ".repeat(30)
    );
    a.on_msg(app::Msg::Config(Err(e)));
    let s = render(&mut a, 137, 41);
    assert!(s.contains("config: undefined variable 'x'"), "{s}");
    assert!(s.contains("→ try again"), "{s}");
    // All of a long error can be read: selected, it's in the inspector.
    let said = a
        .level()
        .rows
        .iter()
        .position(|r| matches!(r, app::Row::Said(_)));
    a.move_to(said.expect("the error is a row of its own"));
    assert!(matches!(a.selected_row(), Some(app::Row::Said(_))));
    let s = render(&mut a, 137, 41);
    assert!(s.contains("git add LAST"), "{s}");
    // Read: the system's packages by who asked, and what isn't here yet.
    let by = [
        ("firefox", "configuration.nix"),
        ("jq", "configuration.nix"),
    ];
    let by = by.map(|(n, f)| (n.to_string(), Origin::Listed { file: f.into() }));
    let origins = Origins {
        system_path: "other".into(),
        by: by.into_iter().collect(),
        ..Default::default()
    };
    // Not knowing which settings brought what is said.
    a.on_msg(app::Msg::Config(Ok(Origins {
        no_switches: Some("my.enable broke".into()),
        ..origins.clone()
    })));
    let s = render(&mut a, 137, 41);
    assert!(s.contains("couldn't tell which of your settings"), "{s}");
    a.on_msg(app::Msg::Config(Ok(origins)));
    let s = render(&mut a, 137, 41);
    assert!(!s.contains("couldn't tell which"), "{s}");
    assert!(s.contains("not applied yet"), "{s}");
    assert!(!s.contains("try again"), "{s}");
    // Not installed: nothing to open, and a word on why.
    press(&mut a, KeyCode::Home);
    assert!(s.contains("jq"), "{s}");
    press(&mut a, KeyCode::Enter);
    assert_eq!(a.stack.len(), 1);
    let s = render(&mut a, 137, 41);
    assert!(s.contains("The next rebuild"), "{s}");
    for key in ['w', 'b'] {
        press(&mut a, KeyCode::Char(key));
        let said = a.toast.as_ref().map(|t| t.0.clone()).unwrap_or_default();
        assert!(said.contains("isn't on this machine yet"), "{key}: {said}");
    }
    for (w, h) in [(60, 16), (80, 24), (100, 30), (320, 75)] {
        render(&mut a, w, h);
    }
}

#[test]
fn a_flake_read_before_stays_up_to_date() {
    use trek_core::installed::{Config, Origin, Origins};
    let mut a = app();
    a.config = Some(Config::Flake {
        dir: "/none".into(),
        name: "x".into(),
        exact: true,
    });
    press(&mut a, KeyCode::Char('2'));
    let by = [("jq", "configuration.nix")];
    let by = by.map(|(n, f)| (n.to_string(), Origin::Listed { file: f.into() }));
    a.on_msg(app::Msg::Config(Ok(Origins {
        system_path: "other".into(),
        by: by.into_iter().collect(),
        ..Default::default()
    })));
    // Known from before, it can be read again.
    a.asked = app::Asked::No;
    a.rebuild_rows();
    let s = render(&mut a, 137, 41);
    assert!(s.contains("→ read your config again"), "{s}");
    // It can break after it was read: that is said too.
    a.on_msg(app::Msg::Config(Err("undefined variable 'x'".into())));
    let s = render(&mut a, 137, 41);
    assert!(s.contains("couldn't read your config: undefined"), "{s}");
    assert!(s.contains("→ try again"), "{s}");
    // `r` reads it again, as it does a config that isn't a flake.
    press(&mut a, KeyCode::Char('r'));
    a.reload_with(trek_core::fixture::loaded());
    assert_eq!(a.asked, app::Asked::Reading);
    for (w, h) in [(60, 16), (80, 24), (100, 30), (320, 75)] {
        render(&mut a, w, h);
    }
}

#[test]
fn installed_headings_keep_their_count() {
    use trek_core::installed::{Config, Origin, Origins};
    let mut a = app();
    a.config = Some(Config::File);
    press(&mut a, KeyCode::Char('2'));
    let by = [("firefox", "configuration.nix")];
    let by = by.map(|(n, f)| (n.to_string(), Origin::Listed { file: f.into() }));
    a.on_msg(app::Msg::Config(Ok(Origins {
        system_path: "other".into(),
        by: by.into_iter().collect(),
        ..Default::default()
    })));
    for (w, h) in [(60, 16), (80, 24), (100, 30), (137, 41), (320, 75)] {
        let s = render(&mut a, w, h);
        let heading = s.lines().find(|l| l.contains("your system config"));
        let heading = heading.unwrap_or_else(|| panic!("{w}x{h}:\n{s}"));
        assert!(heading.contains("1 package"), "{w}x{h}: {heading}");
        // Said whole, or not at all.
        assert!(!heading.contains('…'), "{w}x{h}: {heading}");
    }
    let s = render(&mut a, 320, 75);
    assert!(
        s.contains("1 package · what you listed or switched on"),
        "{s}"
    );
}

#[test]
fn a_generation_says_what_changed() {
    let mut a = app();
    press(&mut a, KeyCode::Char('3'));
    let s = render(&mut a, 137, 41);
    assert!(s.contains("WHAT CHANGED"), "{s}");
    assert!(s.contains("firefox 145.0 → 146.0"), "{s}");
    assert!(s.contains("what changed"), "{s}");
    // And beside the list, how its profile grew.
    assert!(s.contains("how it grew"), "{s}");
}

#[test]
fn space_links_to_the_sharing_map() {
    let mut a = app();
    a.move_to(usize::MAX);
    assert_eq!(a.selected_row(), Some(&app::Row::Link(app::Link::Sharing)));
    render(&mut a, 130, 32);
    press(&mut a, KeyCode::Enter);
    assert!(matches!(a.selected_row(), Some(app::Row::Group(_))));
}

#[test]
fn off_nixos_a_system_generations_page_command_is_its_own_profiles() {
    // nix-darwin: system generations, and others' profiles.
    let mut l = trek_core::fixture::loaded();
    l.system.nixos = false;
    l.system.os = "macos".into();
    let mut a = App::new_with(l, Theme::new(true, true));
    a.rebuild_rows();
    press(&mut a, KeyCode::Char('3'));
    let at = a.level().rows.iter().position(|r| {
        let app::Row::Gen(g) = r else { return false };
        a.history[g.profile].name == "system"
    });
    a.move_to(at.unwrap());
    press(&mut a, KeyCode::Char('c'));
    let items = a.command.take().unwrap().items;
    let page = items.iter().find(|i| i.label == "page").unwrap();
    let page = page.shown.command.as_deref().unwrap();
    assert_eq!(
        page,
        "nix profile history --profile /nix/var/nix/profiles/system"
    );
}

#[test]
fn an_old_system_generation_says_c_says_how_only_where_c_does() {
    let say = |nixos| {
        let mut l = trek_core::fixture::with_old_generation();
        l.system.nixos = nixos;
        let link = "/nix/var/nix/profiles/system-0-link";
        let r = l.roots.iter().position(|r| r.link == link).unwrap();
        let h = l.analysis.holders.iter().position(|h| h.roots.contains(&r));
        inspector::verdict(&l, h.unwrap())
    };
    assert!(say(true).contains("(c says how)"), "{}", say(true));
    assert!(!say(false).contains("c says"), "{}", say(false));
}

#[test]
fn off_nixos_there_is_no_config_page_nor_help_about_one() {
    let mut l = trek_core::fixture::loaded();
    l.system.nixos = false;
    let mut a = App::new_with(l, Theme::new(true, true));
    a.rebuild_rows();
    let s = render(&mut a, 100, 30);
    assert!(s.contains("4 space") && !s.contains("config"), "{s}");
    press(&mut a, KeyCode::Char('4'));
    press(&mut a, KeyCode::Char('5'));
    assert_eq!(a.tab, Tab::Space);
    press(&mut a, KeyCode::Tab);
    assert_eq!(a.tab, Tab::Home);
    press(&mut a, KeyCode::BackTab);
    assert_eq!(a.tab, Tab::Space);
    press(&mut a, KeyCode::Char('1'));
    press(&mut a, KeyCode::Char('?'));
    let s = render(&mut a, 130, 40);
    assert!(s.contains("1-4") && !s.contains("1-5"), "{s}");
    press(&mut a, KeyCode::Esc);
    // Installed: nothing about a NixOS config.
    press(&mut a, KeyCode::Char('2'));
    press(&mut a, KeyCode::Char('?'));
    let s = render(&mut a, 130, 40);
    assert!(s.contains("by the profile each is in"), "{s}");
    for nixos_only in ["you, or NixOS", "read your config", "who asked", "setting"] {
        assert!(!s.contains(nixos_only), "{nixos_only}: {s}");
    }
    press(&mut a, KeyCode::Esc);
    // On NixOS it's there.
    let mut a = app();
    press(&mut a, KeyCode::Char('5'));
    assert_eq!(a.tab, Tab::Config);
}

/// Home, the space page and cleanup say "1 recipe" in their details: help
/// says what one is, beside what a root is.
#[test]
fn help_says_what_a_recipe_is_where_recipes_are_counted() {
    for tab in [Tab::Home, Tab::Space] {
        let mut a = app();
        a.switch_tab(tab);
        press(&mut a, KeyCode::Char('?'));
        let s = render(&mut a, 130, 40);
        assert!(s.contains("What's a recipe (.drv)?"), "{tab:?}: {s}");
    }
}

#[test]
fn help_follows_the_page_and_explains_on_request() {
    let mut a = app();
    press(&mut a, KeyCode::Char('?'));
    let s = render(&mut a, 130, 40);
    assert!(s.contains("help: space"), "{s}");
    assert!(s.contains("▸ What's a root?"), "{s}");
    assert!(!s.contains("keep this"), "{s}");
    press(&mut a, KeyCode::Enter);
    let s = render(&mut a, 130, 40);
    assert!(s.contains("▾ What's a root?"), "{s}");
    assert!(s.contains("You have 7."), "{s}");
    press(&mut a, KeyCode::Left);
    assert!(!render(&mut a, 130, 40).contains("You have 7."));
    // A short terminal scrolls: everything open, then down to the end.
    for _ in 0..12 {
        press(&mut a, KeyCode::Right);
        render(&mut a, 70, 18);
        for _ in 0..30 {
            press(&mut a, KeyCode::Down);
            render(&mut a, 70, 18);
        }
    }
    assert!(render(&mut a, 70, 18).contains("▾ What nix-trek can't see"));
    for _ in 0..200 {
        press(&mut a, KeyCode::Up);
        render(&mut a, 70, 18);
    }
    // Back at the top: what nix-trek is, then this page.
    assert!(render(&mut a, 70, 18).contains("What Nix keeps on this machine"));
    press(&mut a, KeyCode::Esc);
    assert!(a.help.is_none());
    // Another page, another help.
    press(&mut a, KeyCode::Char('3'));
    press(&mut a, KeyCode::Char('?'));
    let s = render(&mut a, 130, 40);
    assert!(s.contains("help: generations"), "{s}");
    assert!(s.contains("How do I go back?"), "{s}");
}

#[test]
fn help_lists_every_key_the_page_has() {
    let mut a = app();
    // Home: what nix-trek is and where to start, then its keys.
    press(&mut a, KeyCode::Char('1'));
    press(&mut a, KeyCode::Char('?'));
    let s = render(&mut a, 100, 45);
    assert!(s.contains("x cleans up"), "{s}");
    assert!(s.contains("1-5 tab"), "{s}");
    press(&mut a, KeyCode::Esc);
    // Generations: every key the bar can show there, even those the
    // selected row doesn't take, and those it has no room for.
    press(&mut a, KeyCode::Char('3'));
    let bar = keys::bar(&a, 60);
    let every = keys::page_keys(&a, 60, true);
    assert!(bar.len() < every.len());
    for k in ["d", "f", "x", "/", "c", "w", "m", "r"] {
        assert!(every.iter().any(|e| e.key == k), "{k}: {every:?}");
    }
    press(&mut a, KeyCode::Char('?'));
    let s = render(&mut a, 130, 60);
    assert!(s.contains("compare two generations"), "{s}");
    assert!(s.contains("hide the map"), "{s}");
}

/// Every topic of the help on page `tab`, opened.
fn help_opened(a: &mut App, tab: char) -> String {
    press(a, KeyCode::Char(tab));
    press(a, KeyCode::Char('?'));
    for _ in 0..8 {
        render(a, 200, 120);
        press(a, KeyCode::Right);
        press(a, KeyCode::Down);
    }
    let s = render(a, 200, 120);
    press(a, KeyCode::Esc);
    s
}

#[test]
fn help_gives_the_commands_this_machine_takes() {
    let mut a = app();
    let s = help_opened(&mut a, '2');
    assert!(
        s.contains("Just for you: nix profile add 'nixpkgs#NAME'"),
        "{s}"
    );
    assert!(s.contains("then: sudo nixos-rebuild switch"), "{s}");
    let s = help_opened(&mut a, '3');
    assert!(s.contains("Your profile: nix profile rollback"), "{s}");
    // Flakes off: nix-env.
    let mut l = trek_core::fixture::loaded();
    l.system.flakes_enabled = false;
    let mut a = App::new_with(l, Theme::new(true, true));
    a.rebuild_rows();
    let s = help_opened(&mut a, '2');
    assert!(s.contains("Just for you: nix-env -iA nixos.NAME"), "{s}");
    assert!(s.contains("take it out: nix-env -e NAME"), "{s}");
    let s = help_opened(&mut a, '3');
    assert!(s.contains("Your profile: nix-env --rollback"), "{s}");
    // A flake elsewhere: the rebuild names it.
    a.config = Some(trek_core::installed::Config::Flake {
        dir: "/homes/me/cfg".into(),
        name: "pc".into(),
        exact: false,
    });
    let s = help_opened(&mut a, '2');
    assert!(s.contains("then: sudo nixos-rebuild switch --flake"), "{s}");
    assert!(s.contains("'/homes/me/cfg#pc'"), "{s}");
}

#[test]
fn the_same_answer_from_nix_trek_reads_the_flake_it_was_given() {
    let scripts = |a: &mut App, tab: char| -> Vec<String> {
        press(a, KeyCode::Char(tab));
        press(a, KeyCode::Char('c'));
        let items = a.command.take().map(|m| m.items).unwrap_or_default();
        let is_ours = |c: &String| c.starts_with("nix-trek ");
        items
            .into_iter()
            .filter_map(|i| i.shown.command)
            .filter(is_ours)
            .collect()
    };
    use crate::settings::Origin;
    let mut a = app();
    assert!(scripts(&mut a, '5').contains(&"nix-trek config".to_string()));
    let flag = " --flake '/homes/me/my cfg'";
    // A flag, or NIX_TREK_FLAKE set for this run only, is said again.
    for origin in [Origin::Flag, Origin::Environment] {
        a.given_flake("/homes/me/my cfg", origin);
        assert!(scripts(&mut a, '5').contains(&format!("nix-trek config{flag}")));
        assert!(scripts(&mut a, '2').contains(&format!("nix-trek installed{flag}")));
    }
    // The settings file is read again by the command itself.
    a.given_flake("/homes/me/my cfg", Origin::File);
    assert!(scripts(&mut a, '5').contains(&"nix-trek config".to_string()));
}

#[test]
fn the_map_follows_direct_and_all_and_labels_the_small() {
    let mut a = app();
    press(&mut a, KeyCode::Char('3'));
    press(&mut a, KeyCode::Enter);
    // The current system: firefox and glibc directly, itself in all.
    let s = render(&mut a, 137, 41);
    assert!(s.contains("2 direct needs"), "{s}");
    assert!(s.contains("it needs in all"), "{s}");
    press(&mut a, KeyCode::Char('a'));
    let s = render(&mut a, 137, 41);
    assert!(s.contains("everything system"), "{s}");
    // A big box needs no label.
    press(&mut a, KeyCode::Home);
    let s = render(&mut a, 137, 41);
    assert!(!s.contains("⌕"), "{s}");
    for (w, h) in [(60, 16), (80, 34), (97, 36), (320, 75)] {
        render(&mut a, w, h);
    }
    // The system's own 10 KB are lost among what removing it would free:
    // the label finds them.
    press(&mut a, KeyCode::Char('3'));
    press(&mut a, KeyCode::Char('3'));
    press(&mut a, KeyCode::Char('f'));
    press(&mut a, KeyCode::End);
    let s = render(&mut a, 137, 41);
    assert!(s.contains("⌕ nixos-system-2"), "{s}");
}

#[test]
fn b_is_among_the_cleanup_pages_keys_where_it_works() {
    // A generation made from a recipe that is still here.
    let cleanup = |d: trek_core::load::Loaded| {
        let mut a = App::new_with(d, Theme::new(true, true));
        a.rebuild_rows();
        press(&mut a, KeyCode::Char('x'));
        assert_eq!(a.level().view, app::View::Cleanup);
        a
    };
    let a = cleanup(trek_core::fixture::with_a_profile_of_its_own());
    let generation = |r: &app::Row| matches!(r, app::Row::Gen(_));
    let at = a.level().rows.iter().position(generation).unwrap();
    let p = a.path_of(&a.level().rows[at]).unwrap();
    let base = a.data.as_ref().unwrap().snapshot.base_name(p).to_string();
    let mut d = trek_core::fixture::with_a_profile_of_its_own();
    let s = &mut d.snapshot;
    let p = s.lookup(&base).unwrap();
    // Any other path stands for its recipe here.
    s.deriver[p as usize] = (p + 1) % s.deriver.len() as u32;
    let mut a = cleanup(d);
    a.move_to(at);
    assert!(a.can_build());
    // For the bar (it goes when the bar is full), and in help.
    let b = |every| {
        keys::page_keys(&a, 320, every)
            .iter()
            .any(|k| k.key == "b" && k.now)
    };
    assert!(b(false) && b(true));
    press(&mut a, KeyCode::Char('b'));
    assert!(matches!(a.level().view, app::View::Build(..)));
}

#[test]
fn keys_that_do_nothing_here_say_where_they_work() {
    let said = |a: &mut App, k: char| {
        a.toast = None;
        press(a, KeyCode::Char(k));
        a.toast.take().map(|(s, _)| s).unwrap_or_default()
    };
    let mut a = app();
    a.config = Some(trek_core::installed::Config::File);
    // Space, with neither a config, a search, a cleanup nor details shown.
    assert!(said(&mut a, 'e').contains("config page: 5"));
    assert!(said(&mut a, ' ').contains("clean-up page: x"));
    assert!(said(&mut a, 'J').contains("i shows them"));
    assert!(said(&mut a, 'K').contains("i shows them"));
    press(&mut a, KeyCode::Char('1'));
    assert!(said(&mut a, 'm').contains("no map on this page"));
    assert!(said(&mut a, 'J').contains("on home"));
    // The config page: not read yet, then under a filter.
    press(&mut a, KeyCode::Char('5'));
    assert!(said(&mut a, 'e').contains("until your config is read"));
    assert!(said(&mut a, 'm').contains("the file is beside"));
    a.on_msg(app::Msg::Settings(Box::new(Ok(config_with_much()))));
    press(&mut a, KeyCode::Char('/'));
    typed(&mut a, "zsh");
    press(&mut a, KeyCode::Enter);
    assert!(said(&mut a, 'e').contains("esc clears it"));
    // A search before its list is read.
    press(&mut a, KeyCode::Char('s'));
    typed(&mut a, "zsh");
    press(&mut a, KeyCode::Enter);
    a.list = find::List::Reading;
    let u = said(&mut a, 'u');
    assert!(u.contains("still reading the list of nixpkgs"), "{u}");
}

#[test]
fn e_is_offered_only_where_something_opens() {
    let has_e = |a: &App| keys::page_keys(a, 320, true).iter().any(|k| k.key == "e");
    let mut a = app();
    a.config = Some(trek_core::installed::Config::File);
    press(&mut a, KeyCode::Char('5'));
    // A config of three settings, none under a heading or a long list.
    a.on_msg(app::Msg::Settings(Box::new(
        Ok(trek_core::config::sample()),
    )));
    assert!(!a.yours.has_folds());
    assert!(!has_e(&a));
    press(&mut a, KeyCode::Char('e'));
    let said = a.toast.take().map(|(s, _)| s).unwrap_or_default();
    assert_eq!(said, "nothing here opens or closes");
    a.on_msg(app::Msg::Settings(Box::new(Ok(config_with_much()))));
    assert!(has_e(&a));
}

#[test]
fn each_search_in_a_trail_shows_all_it_found_on_its_own() {
    let all_link = |a: &App| {
        let link = |r: &app::Row| matches!(r, app::Row::Link(app::Link::AllFound(..)));
        a.level().rows.iter().position(link)
    };
    let q = ["e", "a", "-", "1", "o"]
        .into_iter()
        .find(|q| all_link(&search_for(q)).is_some())
        .expect("a search that finds more than a few");
    let mut a = search_for(q);
    // Down a path, then a second search from there.
    let path = a
        .level()
        .rows
        .iter()
        .position(|r| matches!(r, app::Row::Path(_)));
    a.move_to(path.unwrap());
    press(&mut a, KeyCode::Enter);
    press(&mut a, KeyCode::Char('s'));
    q.chars().for_each(|c| press(&mut a, KeyCode::Char(c)));
    press(&mut a, KeyCode::Enter);
    assert_eq!(a.stack.len(), 4);
    a.move_to(all_link(&a).unwrap());
    press(&mut a, KeyCode::Enter);
    assert_eq!(all_link(&a), None);
    // The first search still shows a few.
    press(&mut a, KeyCode::Esc);
    press(&mut a, KeyCode::Esc);
    assert!(matches!(a.level().view, app::View::Search(_)));
    assert!(all_link(&a).is_some());
}

#[test]
fn a_cursor_that_hasnt_moved_starts_where_the_new_rows_do() {
    let mut a = app();
    press(&mut a, KeyCode::Char('3'));
    let first = a.level().selected;
    assert!(matches!(a.selected_row(), Some(app::Row::Gen(_))));
    // A reading that had two lines more above the first generation, the
    // cursor where the page put it: on that generation.
    let l = a.stack.last_mut().unwrap();
    for _ in 0..2 {
        l.rows.insert(0, app::Row::Note("a line that goes".into()));
    }
    l.selected = first + 2;
    a.reload_with(trek_core::fixture::loaded());
    assert_eq!(a.level().selected, first);
    // One that moved stays on its row.
    press(&mut a, KeyCode::Down);
    let on = a.selected_row().cloned();
    let l = a.stack.last_mut().unwrap();
    l.rows.insert(0, app::Row::Note("a line that goes".into()));
    l.selected += 1;
    a.reload_with(trek_core::fixture::loaded());
    assert_eq!(a.selected_row().cloned(), on);
}

#[test]
fn an_inspector_cut_short_leaves_no_blank_row_above_more() {
    let mut a = app();
    for page in ['1', '2', '3', '4'] {
        press(&mut a, KeyCode::Char(page));
        for _ in 0..12 {
            for (w, h) in [(100, 30), (100, 24), (80, 24), (137, 41)] {
                let s = render(&mut a, w, h);
                let lines: Vec<Vec<char>> = s.lines().map(|l| l.chars().collect()).collect();
                let Some(at) = lines.iter().position(|l| {
                    let l: String = l.iter().collect();
                    l.contains("more below: shift ↓ or J")
                }) else {
                    continue;
                };
                // The inspector's own columns, inside its frame.
                let left = lines[at].iter().rposition(|&c| c == '╰').unwrap();
                let above = &lines[at - 1][left + 1..lines[at - 1].len() - 1];
                assert!(
                    above.iter().any(|c| !c.is_whitespace()),
                    "page {page} at {w}x{h}:\n{s}"
                );
            }
            press(&mut a, KeyCode::Down);
        }
    }
}

#[test]
fn the_cleanup_card_offers_ticking_only_what_may_go() {
    let a = cleanup_app();
    let text = |tick| {
        let mut p = trek_core::cleanup::Plan::default();
        p.paths = vec![0];
        p.open_shells_kept = true;
        let lines = super::cleanup::card(&Theme::new(true, true), &p, tick, 200);
        let words: Vec<String> = lines.iter().map(|l| l.line.to_string()).collect();
        words.join("\n")
    };
    // Generation 0 is older and may go.
    let tick = super::cleanup::tickable(&a.choices);
    assert_eq!(tick, Some("older generations"));
    assert!(text(tick).contains("To free more, tick some older generations"));
    // None may: nothing to tick, so it isn't offered.
    let kept: Vec<_> = a.choices.iter().filter(|c| !c.may_go()).cloned().collect();
    assert_eq!(super::cleanup::tickable(&kept), None);
    let none = text(None);
    assert!(!none.contains("tick"), "{none}");
    assert!(none.contains("You see every command"), "{none}");
}

/// Random stores held by random roots, names with escapes and marks that
/// turn text around among them: the space page and every root's list are
/// drawn at every size, the selection moved down each, with no panic and
/// nothing on screen but text. Only keys that move or draw: nothing here
/// may start a cleanup, a download or a reading of the config.
#[test]
fn random_stores_are_drawn_safely() {
    use trek_core::fuzz::{Rng, safe_to_print};
    use trek_core::store::{RawPath, Snapshot};
    let names = [
        "nixos-system-1",
        "hello-2.12",
        "hello-2.12",
        "x.drv",
        "source",
        "a\u{1b}[2Jb",
        "c\u{202e}d",
        "e\u{200b}\u{200b}f",
        "世界-1",
        "",
    ];
    let links = [
        "/nix/var/nix/profiles/system-{}-link",
        "/run/current-system",
        "{censored}",
        "/proc/1/exe",
        "/homes/alice/r\u{1b}]0;x\u{7}/result",
        "/tmp/\u{202e}x",
        "/homes/alice/.local/state/nix/profiles/profile-{}-link",
    ];
    let mut rng = Rng::new(131);
    for _ in 0..40 {
        let n = 1 + rng.below(10);
        let base = |i: usize| format!("{i:0>32}");
        let raw: Vec<RawPath> = (0..n)
            .map(|i| RawPath {
                name: format!("{}-{}", base(i), rng.pick(&names)),
                nar_size: rng.u64() % 1_000_000_000,
                registration_time: (rng.u64() % 2_000_000_000) as i64,
                deriver: None,
                references: (0..rng.below(4))
                    .map(|_| format!("{}-r", base(rng.below(n))))
                    .collect(),
                came_from: Default::default(),
            })
            .collect();
        let mut said = String::new();
        for _ in 0..rng.below(6) {
            let link = rng.pick(&links).replace("{}", &rng.below(4).to_string());
            said += &format!("{link} -> /nix/store/{}-x\n", base(rng.below(n)));
        }
        let ctx = trek_core::roots::Context::default();
        let held = trek_core::roots::parse_roots(&said, &ctx);
        let mut system = trek_core::fixture::system();
        system.current_system = Some(format!("/nix/store/{}-x", base(rng.below(n))));
        let l = trek_core::load::Loaded::from_parts(Snapshot::from_raw(raw, &[]), held, system);
        let mut app = App::new_with(l, Theme::new(rng.one_in(2), true));
        app.rebuild_rows();
        app.switch_tab(Tab::Space);
        let draw = |app: &mut App| {
            for (w, h) in [(60, 16), (100, 30), (200, 50)] {
                let s = render(app, w, h);
                assert!(safe_to_print(&s), "{s}");
            }
        };
        draw(&mut app);
        to_roots(&mut app);
        for _ in 0..rng.below(8) {
            assert_eq!(app.tab, Tab::Space);
            draw(&mut app);
            press(&mut app, KeyCode::Down);
        }
    }
}

/// Stores and machines nobody would make on purpose, every page of each
/// walked and drawn at the sizes the design names: none may panic.
mod odd_stores {
    use super::*;
    use trek_core::load::Loaded;
    use trek_core::roots::{Context, Root, classify};
    use trek_core::store::{RawPath, Snapshot};

    const B32: &[u8] = b"0123456789abcdfghijklmnpqrsvwxyz";

    /// A base name with a hash made from `n`.
    pub(super) fn base(n: u64, name: &str) -> String {
        let mut h = [b'0'; 32];
        let mut n = n;
        for c in h.iter_mut().rev() {
            *c = B32[(n % 32) as usize];
            n /= 32;
        }
        match name {
            "" => String::from_utf8(h.to_vec()).unwrap(),
            _ => format!("{}-{name}", String::from_utf8(h.to_vec()).unwrap()),
        }
    }

    pub(super) fn path(base: &str, size: u64, refs: &[&str]) -> RawPath {
        RawPath {
            came_from: Default::default(),
            name: base.into(),
            nar_size: size,
            registration_time: 1_700_000_000,
            deriver: None,
            references: refs.iter().map(|r| r.to_string()).collect(),
        }
    }

    pub(super) fn root(link: &str, target: &str) -> Root {
        let target = match target.starts_with('/') {
            true => target.to_string(),
            false => format!("/nix/store/{target}"),
        };
        classify(link, target, &Context::default())
    }

    pub(super) fn store(paths: Vec<RawPath>, roots: Vec<Root>) -> Loaded {
        let mut system = trek_core::fixture::system();
        system.nixos = false;
        system.os = "macos".into();
        system.current_system = None;
        system.booted_system = None;
        Loaded::from_parts(Snapshot::from_raw(paths, &[]), roots, system)
    }

    /// A profile of `numbers`' generations, the last current, each its
    /// own user-environment.
    pub(super) fn profile(numbers: &[u32]) -> Loaded {
        let mut paths = vec![path(&base(1, "glibc-2.40"), 30_000_000, &[])];
        let mut roots = vec![];
        for &n in numbers {
            let env = base(1000 + n as u64, "user-environment");
            let app = base(5000 + n as u64, &format!("app-{n}"));
            paths.push(path(&app, 1_000 + n as u64, &[&base(1, "glibc-2.40")]));
            paths.push(path(&env, 500, &[&app]));
            let mut r = root(
                &format!("/homes/alice/.local/state/nix/profiles/profile-{n}-link"),
                &env,
            );
            r.current = Some(&n) == numbers.last();
            roots.push(r);
        }
        store(paths, roots)
    }

    /// Every tab, a walk into each, its question, menu and help, at the
    /// smallest, usual and biggest sizes.
    pub(super) fn walk(name: &str, l: Loaded) -> Vec<String> {
        let mut a = App::new_with(l, Theme::new(true, true));
        a.rebuild_rows();
        let mut frames = vec![];
        let sizes = [(60, 16), (80, 24), (137, 41), (320, 75)];
        let keys = [
            KeyCode::Down,
            KeyCode::Enter,
            KeyCode::Enter,
            KeyCode::Char('i'),
            KeyCode::End,
            KeyCode::Enter,
            KeyCode::Char('o'),
            KeyCode::Char('/'),
            KeyCode::Char('a'),
            KeyCode::Esc,
            KeyCode::Char('c'),
            KeyCode::Esc,
            KeyCode::Char('?'),
            KeyCode::Esc,
            KeyCode::Esc,
            KeyCode::Esc,
        ];
        for tab in Tab::ALL {
            a.switch_tab(tab);
            for &(w, h) in &sizes {
                frames.push(render(&mut a, w, h));
            }
            for k in keys {
                press(&mut a, k);
                let s = render(&mut a, 100, 30);
                assert!(!s.trim().is_empty(), "{name}: blank after {k:?}");
                frames.push(s);
            }
            a.cleaning = None;
            a.command = None;
            a.help = None;
        }
        frames
    }

    #[test]
    fn an_empty_store_draws_every_page() {
        walk("empty", store(vec![], vec![]));
    }

    #[test]
    fn home_says_there_are_no_generations_rather_than_a_blank_panel() {
        let g = base(1, "glibc-2.40");
        let roots = vec![root("/homes/alice/src/x/result", &g)];
        let mut a = App::new_with(
            store(vec![path(&g, 1000, &[])], roots),
            Theme::new(true, true),
        );
        a.rebuild_rows();
        a.switch_tab(Tab::Home);
        for (w, h) in [(80, 24), (137, 41), (320, 75)] {
            let s = render(&mut a, w, h);
            assert!(s.contains("generations"), "{s}");
            assert!(s.contains("no generations found"), "{w}x{h}:\n{s}");
        }
    }

    #[test]
    fn a_map_with_nothing_in_it_says_so() {
        let mut a = App::new_with(store(vec![], vec![]), Theme::new(true, true));
        a.rebuild_rows();
        a.switch_tab(Tab::Home);
        let s = render(&mut a, 137, 41);
        assert!(s.contains("the store is empty"), "{s}");
        // Paths, none of any size.
        let none = vec![path(&base(1, "empty-1.0"), 0, &[])];
        let mut a = App::new_with(store(none, vec![]), Theme::new(true, true));
        a.rebuild_rows();
        a.switch_tab(Tab::Home);
        let s = render(&mut a, 137, 41);
        assert!(s.contains("none of it takes any room"), "{s}");
    }

    #[test]
    fn a_store_with_no_roots_draws_every_page() {
        let g = base(1, "glibc-2.40");
        walk(
            "no roots",
            store(
                vec![path(&g, 1000, &[]), path(&base(2, "hello-2.12"), 10, &[&g])],
                vec![],
            ),
        );
    }

    #[test]
    fn one_root_and_a_path_that_needs_itself() {
        let me = base(1, "loop-1.0");
        let l = store(
            vec![path(&me, 1000, &[&me])],
            vec![root("/homes/alice/src/loop/result", &me)],
        );
        assert_eq!(l.analysis.garbage_bytes, 0);
        walk("one root", l);
    }

    #[test]
    fn odd_names_draw_every_page() {
        let names = [
            base(10, "hello world-2.12"),
            base(11, "héllo-ünïcode-日本語-1.0"),
            base(12, &"very-long-name-".repeat(14)),
            base(13, &base(99, "")),
            base(14, "noversion"),
            base(15, ""),
            base(16, "-"),
            base(17, "emoji-🦀-0.1"),
            base(19, "1.0"),
            "short".into(),
        ];
        let paths: Vec<RawPath> = names
            .iter()
            .enumerate()
            .map(|(i, n)| {
                let next = &names[(i + 1) % names.len()];
                path(n, 1000 * (i as u64 + 1), &[next.as_str()])
            })
            .collect();
        let roots = vec![root("/homes/alice/r e s u l t", &names[1])];
        walk("odd names", store(paths, roots));
    }

    #[test]
    fn profiles_of_one_and_of_five_hundred_generations_with_gaps() {
        walk("one generation", profile(&[1]));
        walk("gaps", profile(&[1, 2, 7, 40, 41, 1000]));
        let many: Vec<u32> = (1..=500).collect();
        walk("500 generations", profile(&many));
    }

    #[test]
    fn roots_that_lead_nowhere_draw_every_page() {
        let g = base(1, "glibc-2.40");
        let roots = vec![
            // Its path is gone from the store.
            root("/homes/alice/src/old/result", &base(9, "gone-1.0")),
            // Outside the store altogether.
            root("/homes/alice/.cache/odd", "/opt/elsewhere/thing"),
            root("{censored}", &base(8, "building-1.0")),
        ];
        walk("dangling", store(vec![path(&g, 1000, &[])], roots));
    }

    #[test]
    fn every_root_says_what_the_roots_that_hold_nothing_are() {
        let g = base(1, "glibc-2.40");
        let roots = vec![
            root("/homes/alice/src/old/result", &base(9, "gone-1.0")),
            root("/homes/alice/.cache/odd", "/opt/elsewhere/thing"),
            root("{censored}", &base(8, "building-1.0")),
        ];
        let mut a = App::new_with(
            store(vec![path(&g, 1000, &[])], roots),
            Theme::new(true, true),
        );
        a.rebuild_rows();
        to_roots(&mut a);
        let s = render(&mut a, 137, 41);
        assert!(
            s.contains("2 roots point at paths that aren't in the store"),
            "{s}"
        );
        assert!(
            s.contains("1 root points at a path being built or fetched right now"),
            "{s}"
        );
    }

    #[test]
    fn a_huge_fan_in_and_a_deep_chain_draw_every_page() {
        let g = base(1, "glibc-2.40");
        let mut paths = vec![path(&g, 30_000_000, &[])];
        let users: Vec<String> = (0..50_000)
            .map(|i| base(10 + i, &format!("user{i}-1.0")))
            .collect();
        paths.extend(users.iter().map(|u| path(u, 100, &[&g])));
        let top = base(9, "everything");
        let refs: Vec<&str> = users.iter().map(String::as_str).collect();
        paths.push(path(&top, 100, &refs));
        // A chain 20,000 deep, under one root.
        let chain: Vec<String> = (0..20_000)
            .map(|i| base(100_000 + i, &format!("lib{i}-1.{i}")))
            .collect();
        for (i, c) in chain.iter().enumerate() {
            let next: Vec<&str> = chain.get(i + 1).map(String::as_str).into_iter().collect();
            paths.push(path(c, 10, &next));
        }
        let roots = vec![
            root("/homes/alice/src/big/result", &top),
            root("/homes/alice/src/deep/result", &chain[0]),
        ];
        walk("huge", store(paths, roots));
    }

    #[test]
    fn running_as_root_draws_every_page() {
        let mut l = profile(&[1, 2]);
        l.system.is_root = true;
        let frames = walk("root", l);
        assert!(frames.iter().any(|s| s.contains("running as root")));
    }
}

/// The generations page's timeline takes its numbers from the engine
/// (each closure's size, and what each change brought): the same as
/// walking every generation's closure, too slow for each move of the
/// cursor, and kept here as its oracle.
#[test]
fn the_timeline_says_what_walking_every_closure_says() {
    use std::collections::HashSet;
    use trek_core::fixture;
    let mut seen = 0;
    for data in [
        fixture::loaded(),
        fixture::with_old_generation(),
        fixture::with_old_generation_and_a_result(),
        fixture::with_two_profiles(),
        fixture::with_shared_generations(),
        fixture::with_a_specialisation(),
    ] {
        let mut a = App::new_with(data, Theme::new(true, true));
        a.switch_tab(Tab::Generations);
        let rows = a.level().rows.clone();
        for (at, row) in rows.iter().enumerate() {
            let app::Row::Gen(g) = row else { continue };
            a.move_to(at);
            let d = a.data.clone().unwrap();
            let (s, an) = (&d.snapshot, &d.analysis);
            let closure = |t: u32| -> HashSet<u32> {
                let mut all = HashSet::new();
                trek_core::graph::Marks::new(s.len()).reach(&s.refs, &[t], |v| {
                    all.insert(v);
                });
                all
            };
            let mut prev = HashSet::new();
            let mut want = Vec::new();
            for each in a.history[g.profile].generations.iter().rev() {
                let now = closure(an.holders[each.holder].target);
                let size = |p: &u32| s.nar_size[*p as usize];
                want.push((
                    each.number,
                    now.iter().map(size).sum::<u64>(),
                    now.difference(&prev).map(size).sum::<u64>(),
                    each.holder == g.holder,
                ));
                prev = now;
            }
            let m = a.page_map().expect("a map");
            let steps = m.timeline.as_ref().expect("a timeline");
            let got: Vec<_> = steps
                .iter()
                .map(|s| (s.number, s.total, s.new, s.here))
                .collect();
            assert_eq!(got, want);
            seen += got.len();
        }
    }
    assert!(seen > 6, "{seen} steps checked");
}

/// A snapshot with NO_COLOR draws what a terminal shows then: no colours,
/// but bold, dim and the reversed selection, which is all that tells the
/// selected row apart.
#[test]
fn a_snapshot_without_colour_keeps_bold_and_reverse() {
    assert_eq!(snapshot_modes(Some("1"), true), (true, false, false));
    assert_eq!(snapshot_modes(Some("1"), false), (true, true, true));
    assert_eq!(snapshot_modes(Some("256"), false), (true, true, false));
    assert_eq!(snapshot_modes(Some("256"), true), (true, false, false));
    assert_eq!(snapshot_modes(None, false), (false, false, false));
    let t = Theme::new(false, false);
    assert_eq!(escape(t.selected()), "\x1b[0;7m");
    assert_eq!(escape(t.muted()), "\x1b[0;2m");
}

/// `shown` is `full`, or its start cut at a word: "system, generation…",
/// never "syst…on 2".
fn cut_at_a_word(full: &str, shown: &str) -> bool {
    let shown = shown.trim_end();
    match shown.strip_suffix('…') {
        None => full.starts_with(shown) && !shown.contains('…'),
        Some(start) => {
            full.starts_with(start)
                && !start.contains('…')
                && full[start.len()..].starts_with([' ', ','])
        }
    }
}

#[test]
fn a_roots_words_are_cut_at_a_word_on_why() {
    let full = "system, generation 2 (current system)";
    let mut a = app();
    let d = a.data.clone().unwrap();
    let roots: Vec<String> = (0..d.analysis.holders.len())
        .map(|i| trek_core::report::describe_holder(&d, i))
        .collect();
    press(&mut a, KeyCode::Char('s'));
    typed(&mut a, "glibc");
    press(&mut a, KeyCode::Enter);
    press(&mut a, KeyCode::Char('w'));
    for w in (60..=140).step_by(4) {
        let s = render(&mut a, w, 40);
        let lines: Vec<&str> = s.lines().filter(|l| l.contains("◉ system")).collect();
        assert!(!lines.is_empty(), "{s}");
        for l in lines {
            let at = l.find("◉ ").unwrap() + "◉ ".len();
            let words = l[at..].split("  ").next().unwrap();
            let words = words.split('│').next().unwrap();
            assert!(
                roots.iter().any(|r| cut_at_a_word(r, words)),
                "{words:?} at {w}:\n{s}"
            );
        }
    }
    // What's in brackets goes before a word does: it's said above too.
    assert_eq!(
        rows::root_words(full, 30),
        "system, generation 2",
        "brackets first"
    );
    assert_eq!(rows::root_words(full, 16), "system…");
    assert_eq!(rows::root_words(full, 60), full);
    assert_eq!(
        rows::root_words("system, generation 2 (current system, booted)", 30),
        "system, generation 2"
    );
    // A path is a name: what tells two build results apart is its end.
    let result = "build result ~/projects/website/result";
    let cut = rows::root_words(result, 30);
    assert!(
        cut.starts_with("build result ~/") && cut.ends_with("/result") && cut.contains('…'),
        "{cut:?}"
    );
    assert!(cut.chars().count() <= 30, "{cut:?}");
    // Too little room left for the path: the whole loses its middle.
    let cut = rows::root_words("build result ~/a/result", 16);
    assert!(
        cut.ends_with("/result") && cut.chars().count() <= 16,
        "{cut:?}"
    );
    // Only the state tags go: "in use by" is all that says which program.
    let running = "firefox-128.0.2 (in use by firefox)";
    assert_eq!(rows::root_words(running, 34), "firefox-128.0.2 (in use by…");
    assert_eq!(rows::root_words(running, 40), running);
}

#[test]
fn what_came_with_a_package_is_cut_at_a_word() {
    use trek_core::update::Change;
    let gone = Change {
        name: "git".into(),
        old: Some("1".into()),
        new: None,
        yours: None,
        origin: None,
        dependency: false,
        inside: None,
        path: None,
        brought: vec![],
        bytes: Some(10),
        via: None,
        was_there: false,
        bytes_before: None,
        bytes_after: None,
    };
    let mut c = gone.clone();
    c.brought = (0..52).map(|_| gone.clone()).collect();
    let t = Theme::new(false, false);
    for w in [40, 50, 60, 63, 80] {
        let line = update::brings_row(&t, &c, false, w).to_string();
        let said = line.trim_start().trim_start_matches('▸').trim();
        let said = said.split("  ").next().unwrap();
        assert!(
            cut_at_a_word("52 it needed, gone with it", said),
            "{line:?}"
        );
    }
}

#[test]
fn a_command_in_the_list_is_cut_between_its_words() {
    let cmd = "nix why-depends /nix/store/zl6b…-user-environment /nix/store/b6gh…-nix-2.35.4";
    assert_eq!(menu::cut_command(cmd, 200), cmd);
    // The second path loses its middle, as a name does; never a word.
    let s = menu::cut_command(cmd, 70);
    assert!(
        s.starts_with("nix why-depends /nix/store/zl6b…-user-environment /nix/"),
        "{s}"
    );
    assert!(s.ends_with("2.35.4") && s.matches('…').count() == 2, "{s}");
    assert!(
        unicode_width::UnicodeWidthStr::width(s.as_str()) <= 70,
        "{s}"
    );
    // No room for its start: it goes, and " …" says so.
    assert_eq!(
        menu::cut_command(cmd, 60),
        "nix why-depends /nix/store/zl6b…-user-environment …"
    );
    let s = menu::cut_command("nix path-info -Sh /nix/store/zl6b…-user-environment", 30);
    assert_eq!(s, "nix path-info -Sh …");
}

#[test]
fn help_names_every_page_and_says_more_as_the_inspector_does() {
    let a = app();
    let pages = |a: &App| {
        let keys = keys::page_keys(a, 137, true);
        keys.into_iter().find(|k| k.key.ends_with(" tab")).unwrap()
    };
    // NixOS has a config page; elsewhere there are four, and no "…".
    let k = pages(&a);
    assert_eq!(k.key, "1-5 tab");
    assert_eq!(
        k.help,
        "the pages: home, installed, generations, space and config"
    );
    let mut l = trek_core::fixture::loaded();
    l.system.nixos = false;
    let mut a = App::new_with(l, Theme::new(true, true));
    a.rebuild_rows();
    let k = pages(&a);
    assert_eq!(k.key, "1-4 tab");
    assert_eq!(k.help, "the pages: home, installed, generations and space");
    // Help cut short says it as the inspector does: "more below".
    press(&mut a, KeyCode::Char('?'));
    let s = render(&mut a, 60, 16);
    assert!(s.contains("more below: ↓"), "{s}");
    assert!(!s.contains("↓ more"), "{s}");
}

#[test]
fn a_search_shows_every_store_result_it_has_room_for() {
    // Packages and a recipe: all of them, not the packages and "show them
    // all", with the list blank below.
    let d = trek_core::fixture::running_with_its_recipe();
    let (hits, total) = trek_core::explore::search(&d.snapshot, &d.analysis, "hello", 50);
    assert!(total <= 9 && hits.iter().any(|&p| d.snapshot.is_derivation(p)));
    let mut a = App::new_with(d, Theme::new(true, true));
    a.rebuild_rows();
    press(&mut a, KeyCode::Char('s'));
    typed(&mut a, "hello");
    press(&mut a, KeyCode::Enter);
    let rows = &a.level().rows;
    let shown = rows
        .iter()
        .filter(|r| matches!(r, app::Row::Path(_)))
        .count();
    assert_eq!(shown, hits.len(), "{rows:?}");
    let folded = rows
        .iter()
        .any(|r| matches!(r, app::Row::Link(app::Link::AllFound(..))));
    assert!(!folded, "{rows:?}");
}

#[test]
fn without_colour_a_garbage_user_says_it_is_garbage() {
    // A kept path that garbage uses too: on why, the garbage user's row
    // says "garbage" in words at every width, not in red alone.
    let d = trek_core::fixture::loaded();
    let s = &d.snapshot;
    let m = &d.analysis.mask;
    let pair = (0..s.len() as u32)
        .filter(|&g| m[g as usize] == 0)
        .find_map(|g| {
            let kept = s
                .refs
                .succ(g)
                .iter()
                .find(|&&k| k != g && m[k as usize] != 0)?;
            Some((g, *kept))
        });
    let (g, kept) = pair.expect("garbage that uses a kept path");
    let (user, name) = (
        s.display_name(g).to_string(),
        s.display_name(kept).to_string(),
    );
    let mut a = App::new_with(trek_core::fixture::loaded(), Theme::new(false, false));
    a.rebuild_rows();
    press(&mut a, KeyCode::Char('s'));
    typed(&mut a, &name);
    press(&mut a, KeyCode::Enter);
    let at = a
        .level()
        .rows
        .iter()
        .position(|r| *r == app::Row::Path(kept));
    a.move_to(at.expect("the kept path among the results"));
    press(&mut a, KeyCode::Char('w'));
    for w in [60, 80, 100, 137] {
        let screen = render(&mut a, w, 60);
        let row = screen
            .lines()
            .skip_while(|l| !l.contains("used directly by"))
            .find(|l| l.contains(&format!("● {user}")));
        let row = row.unwrap_or_else(|| panic!("{user} at {w}:\n{screen}"));
        assert!(row.contains("garbage"), "{row}\n{screen}");
        // A kept one doesn't.
        let kept_rows = screen
            .lines()
            .skip_while(|l| !l.contains("used directly by"))
            .filter(|l| l.contains("● ") && !l.contains(&user));
        for l in kept_rows {
            let p = (0..s.len() as u32).find(|&p| l.contains(&format!("● {} ", s.display_name(p))));
            if p.is_some_and(|p| m[p as usize] != 0) {
                assert!(!l.contains("garbage"), "{l}");
            }
        }
    }
}

#[test]
fn without_colour_biggest_paths_say_their_state_by_the_maps_fills() {
    let mut a = App::new_with(trek_core::fixture::loaded(), Theme::new(false, false));
    a.rebuild_rows();
    a.switch_tab(Tab::Home);
    let screen = render(&mut a, 137, 41);
    let rows: Vec<&str> = screen
        .lines()
        .skip_while(|l| !l.contains("biggest paths"))
        .skip(1)
        .take_while(|l| !l.contains('╰'))
        .collect();
    assert!(!rows.is_empty(), "{screen}");
    let d = a.data.clone().unwrap();
    let garbage = d.analysis.mask.contains(&0);
    for l in &rows {
        // The left panel's part of the line.
        let l = l.split('│').nth(1).unwrap_or("");
        if l.trim().is_empty() {
            continue;
        }
        assert!(!l.contains('━'), "{l}\n{screen}");
        assert!(l.contains(['▓', '▒', '░']), "{l}\n{screen}");
    }
    if garbage {
        assert!(rows.iter().any(|l| l.contains('░')), "{screen}");
    }
}

/// A profile's first generation is "first" in the list and says, in its
/// card, that everything in it is new: its bar is all new, which
/// "oldest" would read against.
#[test]
fn the_first_generation_says_everything_in_it_is_new() {
    let mut a = app();
    press(&mut a, KeyCode::Char('3'));
    let found = (0..a.level().rows.len()).any(|i| {
        a.move_to(i);
        let s = render(&mut a, 137, 41);
        s.contains("first: everything in it is new") && s.contains("  first ")
    });
    assert!(found);
}

/// The system's needs, on the twin in use: a perl module once in the list,
/// though a garbage twin of it is in the store.
fn on_a_twin_in_use() -> (App, String) {
    let l = trek_core::fixture::with_a_twin_in_use();
    let s = &l.snapshot;
    let sys = (0..s.len() as u32)
        .find(|&v| s.display_name(v) == "nixos-system-3")
        .unwrap();
    let curl = format!("/nix/store/{}-perl5.40.0-libwww-perl-6.72", "2".repeat(32));
    let system = s.base_name(sys).to_string();
    let mut a = App::new_with(l, Theme::new(true, true));
    a.rebuild_rows();
    a.push(app::View::Needs(system));
    let at = a.level().rows.iter().position(|r| {
        r.path()
            .is_some_and(|p| a.data.as_ref().unwrap().snapshot.full_path(p) == curl)
    });
    a.move_to(at.unwrap());
    (a, curl)
}

#[test]
fn a_name_with_a_twin_elsewhere_stands_alone_in_a_list() {
    let (mut a, _) = on_a_twin_in_use();
    let out = render(&mut a, 137, 41);
    let row = out
        .lines()
        .find(|l| l.contains("● perl5.40.0-libwww-perl-6.72"))
        .expect(&out);
    // The list's part of the line: no "2222…" after the name.
    let list = row.split('│').nth(1).unwrap_or(row);
    assert!(!list.contains("2222"), "{row}");
}

#[test]
fn the_inspector_shows_the_full_path_whole() {
    // The rightmost pane's text, its rows run together: a wrapped path
    // reads whole again.
    let pane = |out: &str| -> String {
        out.lines()
            .filter_map(|l| {
                let l = l.trim_end().strip_suffix('│')?;
                Some(l[l.rfind('│')? + '│'.len_utf8()..].trim().to_string())
            })
            .collect()
    };
    let (mut a, path) = on_a_twin_in_use();
    for (w, h) in [(137, 41), (60, 16)] {
        render(&mut a, w, h);
        // Narrow, `i` shows it in the map's place.
        if w < 96 {
            press(&mut a, KeyCode::Char('i'));
        }
        let out = render(&mut a, w, h);
        assert!(pane(&out).contains(&path), "{w}x{h}:\n{out}");
        // Too long for a row at either width: wrapped, never cut.
        assert!(!out.contains(&path), "{w}x{h}:\n{out}");
        assert!(
            !out.lines()
                .any(|l| l.contains("/nix/store/") && l.contains('…'))
        );
    }
}

#[test]
fn a_panel_gives_hashes_only_to_its_own_twins() {
    let l = trek_core::fixture::with_a_side_output_and_twins();
    let s = &l.snapshot;
    let id = |c: char| s.lookup(&c.to_string().repeat(32)).unwrap();
    let t = Theme::new(true, true);
    let text = |paths: &[u32]| {
        let mut out = vec![];
        inspector::push_biggest(&t, &l, &mut out, paths, 80);
        out.iter()
            .map(|c| c.line.to_string() + "\n")
            .collect::<String>()
    };
    // Two curl-8.20.0 on the panel: each says the start of its hash.
    let both = text(&[id('2'), id('5')]);
    assert!(both.contains("curl-8.20.0  2222…"), "{both}");
    assert!(both.contains("curl-8.20.0  5555…"), "{both}");
    // One, beside another name: its name alone, though its twin is in the
    // store.
    let one = text(&[id('2'), id('3')]);
    assert!(one.contains("curl-8.20.0\n"), "{one}");
    assert!(!one.contains('…'), "{one}");
}

#[test]
fn the_commands_box_keeps_its_size_while_moving_through_it() {
    // Not the selected command's height, or ↑↓ would make it jump.
    let span = |s: &str| {
        let lines: Vec<&str> = s.lines().collect();
        let top = lines.iter().position(|l| l.contains("the Nix commands"));
        let bottom = lines.iter().rposition(|l| l.contains("choose"));
        (top.expect(s), bottom.expect(s))
    };
    for (w, h) in [(137, 41), (80, 24), (60, 16)] {
        let mut a = app();
        press(&mut a, KeyCode::Char('2'));
        press(&mut a, KeyCode::Enter);
        press(&mut a, KeyCode::Char('c'));
        let first = span(&render(&mut a, w, h));
        for _ in 0..12 {
            press(&mut a, KeyCode::Down);
            assert_eq!(span(&render(&mut a, w, h)), first, "{w}x{h}");
        }
    }
}

#[test]
fn a_page_waiting_for_its_data_draws_it_within_a_few_milliseconds() {
    // Data comes down a channel the wait for a key can't watch: the wait is
    // all the delay there is between the data coming and its first frame.
    assert!(wait(true, true) <= Duration::from_millis(15));
    assert!(wait(true, false) <= Duration::from_millis(15));
    // Longer work only needs its spinner turned, and an idle app sleeps.
    assert_eq!(wait(false, true), SPIN);
    assert_eq!(wait(false, false), Duration::from_secs(2));
}

/// nixpkgs' words for a package, as the list would give them.
fn described(lines: &[&str]) -> std::sync::Arc<trek_core::describe::Descriptions> {
    let mut text = format!("{}\tnixos-25.11\t0\t\tstamp\n", "nix-trek packages 1");
    for l in lines {
        text.push_str(l);
        text.push('\n');
    }
    let d = trek_core::describe::Descriptions::from_lines(text.as_bytes(), |_| true);
    std::sync::Arc::new(d.expect("a list"))
}

const RIPGREP: &str = "ripgrep\tripgrep\t15.1.0\t\t\t\tUtility that combines the usability of The Silver Searcher with the raw speed of grep";

/// The inspector's lines from the one starting `from`, as far as `n`.
fn inspector_from(s: &str, from: &str, n: usize) -> Vec<String> {
    let lines: Vec<&str> = s.lines().collect();
    // The inspector's: below the list's, which may name it too.
    let at = lines.iter().rposition(|l| l.contains(from)).expect(from);
    let col = lines[at].find(from).unwrap();
    lines[at..(at + n).min(lines.len())]
        .iter()
        .map(|l| {
            l.get(col..)
                .unwrap_or("")
                .trim_end_matches(['│', ' '])
                .to_string()
        })
        .collect()
}

#[test]
fn the_inspector_says_what_nixpkgs_says_a_package_is() {
    // The fixture's store has ripgrep 14.1.1; the list describes 15.1.0.
    let mut a = search_for("ripgrep");
    a.described = Some(described(&[RIPGREP]));
    a.described_read = true;
    for (w, h) in [(137, 41), (100, 30), (96, 24), (320, 75)] {
        let s = render(&mut a, w, h);
        let card = inspector_from(&s, "● ripgrep", 4);
        // Under the name and before the path, marked as nixpkgs', said to
        // be of another version, at most two rows.
        assert!(
            card[1].trim_start().starts_with("Utility that combines"),
            "{w}x{h}:\n{s}"
        );
        let path = card
            .iter()
            .position(|l| l.contains("/nix/store/"))
            .expect("path");
        assert!((2..=3).contains(&path), "{w}x{h}: {card:?}");
        let said = card[1..path].join(" ");
        if w >= 137 {
            assert!(said.contains("(described for 15.1.0)"), "{w}x{h}: {card:?}");
        }
    }
    // No list yet: how to get it, and `u` in the key bar for it.
    a.described = None;
    let s = render(&mut a, 137, 41);
    let card = inspector_from(&s, "● ripgrep", 2);
    assert!(card[1].contains("u gets what packages are for"), "{s}");
    // Before it has been looked for (a test, a reading under way): nothing.
    a.described_read = false;
    let s = render(&mut a, 137, 41);
    assert!(!s.contains("u gets what packages"), "{s}");
}

#[test]
fn the_why_page_says_it_after_the_answer() {
    let mut a = search_for("ripgrep");
    a.described = Some(described(&[RIPGREP]));
    a.described_read = true;
    a.rebuild_rows();
    press(&mut a, KeyCode::Char('w'));
    let s = render(&mut a, 137, 41);
    let lines: Vec<&str> = s.lines().collect();
    let head = lines
        .iter()
        .position(|l| l.contains("WHY IS ripgrep"))
        .expect("why page");
    let said = lines
        .iter()
        .position(|l| l.contains("Utility that combines"))
        .expect("{s}");
    assert!(said > head && said <= head + 3, "{s}");
}

#[test]
fn u_gets_the_list_from_any_page_but_types_in_the_search_box() {
    let mut a = app();
    a.switch_tab(Tab::Installed);
    a.list = find::List::Missing;
    a.pretend = false;
    press(&mut a, KeyCode::Char('u'));
    assert!(a.fetching.is_some(), "u starts it on the installed page");
    // Said on every page while it comes: the top bar.
    let s = render(&mut a, 137, 41);
    let top = s.lines().next().unwrap();
    assert!(top.contains("downloading the list… 0%"), "{top}");
    // On the search, its own row says it, not the top bar too.
    press(&mut a, KeyCode::Char('s'));
    press(&mut a, KeyCode::Enter);
    let s = render(&mut a, 137, 41);
    assert!(!s.lines().next().unwrap().contains("downloading"), "{s}");
    assert!(s.contains("downloading the list… 0%"), "{s}");
    press(&mut a, KeyCode::Esc);
    a.fetching = None;
    // In the search box, u is a letter (with a list here: no search
    // getting its first one).
    a.list = find::List::Ready(std::sync::Arc::new(trek_core::nixpkgs::Packages::sample()));
    press(&mut a, KeyCode::Char('s'));
    press(&mut a, KeyCode::Char('u'));
    assert!(a.fetching.is_none());
    let s = render(&mut a, 137, 41);
    assert!(s.contains("/ u"), "{s}");
}

#[test]
fn u_is_offered_where_the_inspector_offers_the_list() {
    let has_u = |a: &App| keys::page_keys(a, 320, false).iter().any(|k| k.key == "u");
    let mut a = app();
    a.switch_tab(Tab::Installed);
    a.described_read = true;
    let package = (0..a.level().rows.len()).find(|&i| {
        a.move_to(i);
        let d = a.data.clone().unwrap();
        let p = a.selected_row().and_then(|r| a.path_of(r));
        p.is_some_and(|p| trek_core::describe::name_and_version(d.snapshot.base_name(p)).is_some())
    });
    assert!(package.is_some(), "a package on the installed page");
    assert!(has_u(&a), "no list: u gets it");
    let bar = keys::bar(&a, 137);
    assert!(bar.iter().any(|(k, _)| *k == "u"), "{bar:?}");
    // Not with the inspector hidden: nothing there offers it.
    a.inspector = Some(false);
    assert!(!has_u(&a));
    a.inspector = None;
    // With it, nothing to offer there.
    a.described = Some(described(&[RIPGREP]));
    assert!(!has_u(&a));
    // A read under way is an answer on its way: the screen is drawn
    // again as soon as it comes, not at the next key.
    a.describing = true;
    assert!(a.waiting());
    // A download that comes in asks for them again: the offer goes
    // without moving away and back.
    let before = a.described_asked;
    a.list = find::List::Missing;
    a.pretend = false;
    a.get_list();
    a.on_msg(app::Msg::List(Ok(Box::new(
        trek_core::nixpkgs::Packages::sample(),
    ))));
    assert!(a.described_asked > before, "the list in asks for a read");
    // A read asked for before the last that lands after it is dropped.
    a.described = None;
    a.described_asked = 2;
    let seq = a.data_seq;
    a.on_msg(app::Msg::Described(seq, 1, Some(described(&[RIPGREP]))));
    assert!(a.described.is_none());
    a.on_msg(app::Msg::Described(seq, 2, Some(described(&[RIPGREP]))));
    assert!(a.described.is_some());
    assert!(!a.waiting(), "its answer is in");
}

fn typed_line(a: &mut App, text: &str) {
    press(a, KeyCode::Char(':'));
    text.chars().for_each(|c| press(a, KeyCode::Char(c)));
}

#[test]
fn colon_opens_the_page_the_command_line_would_answer() {
    let mut a = app();
    typed_line(&mut a, "why ripgrep");
    press(&mut a, KeyCode::Enter);
    assert!(a.prompt.is_none());
    assert_eq!(
        a.level().view,
        app::View::Why("rrrrrrrrrrrrrrrrrrrrrrrrrrrrrrrr-ripgrep-14.1.1".into())
    );
    // A verb by the one it begins, and the others.
    for (line, want) in [
        ("ne ripgrep", "Needs"),
        ("closure ripgrep", "NeedsAll"),
        ("build ripgrep", "Build"),
        ("impact ripgrep", "Why"),
        ("find pg_isready", "Search"),
        ("roots", "AllRoots"),
    ] {
        let mut a = app();
        typed_line(&mut a, line);
        press(&mut a, KeyCode::Enter);
        let view = format!("{:?}", a.level().view);
        assert!(view.starts_with(want), "{line}: {view}");
    }
    // What it depends on, from every root: the same why page, as the
    // command line writes it either way.
    for line in ["why --depends-on ripgrep", "why --depends-on=ripgrep"] {
        let mut a = app();
        typed_line(&mut a, line);
        press(&mut a, KeyCode::Enter);
        assert_eq!(
            a.level().view,
            app::View::Why("rrrrrrrrrrrrrrrrrrrrrrrrrrrrrrrr-ripgrep-14.1.1".into()),
            "{line}"
        );
    }
    // A plain why, a space after its name: no more names, only the flag
    // that asks why it needs one.
    let mut a = app();
    typed_line(&mut a, "why ripgrep-14.1.1 ");
    let s = a.suggestions();
    assert!(
        matches!(&s[..], [one] if one.shown == "--depends-on …"),
        "{s:?}"
    );
    // What follows --depends-on is suggested, the start kept.
    let mut a = app();
    typed_line(&mut a, "why user-environment --depends-on rip");
    let s = a.suggestions();
    let first = s.first().map(|s| s.text.as_str());
    assert_eq!(
        first,
        Some("why user-environment --depends-on ripgrep-14.1.1"),
        "{s:?}"
    );
    let mut a = app();
    typed_line(&mut a, "installed");
    press(&mut a, KeyCode::Enter);
    assert_eq!(a.tab, Tab::Installed);
    let mut a = app();
    typed_line(&mut a, "q");
    press(&mut a, KeyCode::Enter);
    assert!(a.quit);
}

#[test]
fn colon_compares_generations_of_the_system() {
    let mut a = app();
    typed_line(&mut a, "compare 1");
    press(&mut a, KeyCode::Enter);
    // One: with the one in use.
    assert!(
        matches!(&a.level().view, app::View::Compare(p, 1, 2) if p.ends_with("/system")),
        "{:?}",
        a.level().view
    );
    let mut a = app();
    typed_line(&mut a, "compare 1 9");
    press(&mut a, KeyCode::Enter);
    let said = a.toast.as_ref().map(|(s, _)| s.clone()).unwrap_or_default();
    assert!(said.contains("has 2, 1"), "{said}");
    assert!(!matches!(a.level().view, app::View::Compare(..)));
}

#[test]
fn colon_says_what_it_can_t_do() {
    let said = |line: &str| {
        let mut a = app();
        typed_line(&mut a, line);
        press(&mut a, KeyCode::Enter);
        a.toast.map(|(s, _)| s).unwrap_or_default()
    };
    assert!(said("why").contains(":why ripgrep"));
    assert!(said("why nothing-here").contains("nothing in the store is called nothing-here"));
    assert!(said("frobnicate").contains("no :frobnicate"));
    assert!(said("roots now").contains("takes nothing after it"));
    assert!(said("compare six").contains(":compare 6 7"));
    // From one path to another: the why page from it, as `W` opens it,
    // whichever side of the flag the start is on.
    for line in [
        "why user-environment --depends-on ripgrep",
        "why --depends-on ripgrep user-environment",
    ] {
        let mut a = app();
        typed_line(&mut a, line);
        press(&mut a, KeyCode::Enter);
        assert!(
            matches!(&a.level().view, app::View::Why(b) if b.ends_with("-ripgrep-14.1.1")),
            "{line}: {:?}",
            a.level().view
        );
        let from = a.level().narrow.from.clone().unwrap_or_default();
        assert!(from.ends_with("-user-environment"), "{line}: {from}");
    }
    // Not needed: said so, nothing opened.
    assert!(said("why ripgrep-14.1.1 --depends-on glibc").contains("doesn't depend on glibc"));
    assert!(said("why ripgrep --depends-on").contains("needs what it depends on"));
    assert!(said("needs ripgrep --depends-on x").contains("--depends-on goes with :why"));
}

#[test]
fn colon_suggests_and_completes() {
    let mut a = app();
    press(&mut a, KeyCode::Char(':'));
    // Every verb, before anything is typed; then those it begins.
    assert!(a.suggestions().len() > 10);
    press(&mut a, KeyCode::Char('c'));
    let verbs: Vec<String> = a.suggestions().into_iter().map(|s| s.shown).collect();
    assert_eq!(verbs, ["closure", "compare", "cleanup", "config"]);
    // A name after a verb: the store's, beginning so.
    for c in "losure fi".chars() {
        press(&mut a, KeyCode::Char(c));
    }
    let names: Vec<String> = a.suggestions().into_iter().map(|s| s.shown).collect();
    assert_eq!(names.len(), 2, "{names:?}");
    assert!(names.iter().all(|n| n.starts_with("firefox-")), "{names:?}");
    press(&mut a, KeyCode::Down);
    press(&mut a, KeyCode::Tab);
    let text = a.prompt.as_ref().unwrap().text.clone();
    assert!(text.starts_with("closure firefox-"), "{text}");
    // Generations for compare, the one in use said so.
    let mut a = app();
    typed_line(&mut a, "compare ");
    let gens: Vec<(String, String)> = a
        .suggestions()
        .into_iter()
        .map(|s| (s.shown, s.says))
        .collect();
    assert_eq!(gens[0], ("2".to_string(), "in use".to_string()));
    // Drawn above the line, which takes the key bar's place.
    let s = render(&mut a, 80, 24);
    let lines: Vec<&str> = s.lines().collect();
    assert!(lines[23].starts_with(":compare █"), "{s}");
    // In a box of its own, the newest first.
    assert!(lines[22].starts_with("╰"), "{s}");
    assert!(lines[21].contains("│ 1 "), "{s}");
    assert!(lines[20].contains("│ 2  in use"), "{s}");
    assert!(lines[19].starts_with("╭ go to"), "{s}");
}

#[test]
fn colon_closes_and_types_where_it_should() {
    let mut a = app();
    press(&mut a, KeyCode::Char(':'));
    press(&mut a, KeyCode::Esc);
    assert!(a.prompt.is_none());
    // Rubbed out to nothing, as vim.
    press(&mut a, KeyCode::Char(':'));
    press(&mut a, KeyCode::Char('w'));
    press(&mut a, KeyCode::Backspace);
    assert!(a.prompt.is_some());
    press(&mut a, KeyCode::Backspace);
    assert!(a.prompt.is_none());
    // In the search box and the filter, `:` is a letter.
    let mut a = app();
    press(&mut a, KeyCode::Char('s'));
    press(&mut a, KeyCode::Char(':'));
    assert!(a.prompt.is_none());
    let mut a = app();
    a.switch_tab(Tab::Installed);
    press(&mut a, KeyCode::Char('/'));
    assert!(a.typing, "the filter is open");
    press(&mut a, KeyCode::Char(':'));
    assert!(a.prompt.is_none());
    assert_eq!(a.level().narrow.filter, ":");
    // Letters typed in it don't reach the page: q, u, x.
    let mut a = app();
    typed_line(&mut a, "qux");
    assert!(!a.quit && a.fetching.is_none() && a.cleaning.is_none());
    assert_eq!(a.prompt.as_ref().unwrap().text, "qux");
}

#[test]
fn ctrl_d_and_ctrl_u_move_half_a_page() {
    let mut a = app();
    a.switch_tab(Tab::Installed);
    let _ = render(&mut a, 137, 41);
    let half = (a.page / 2).max(1);
    let at = a.level().selected;
    on_key(
        &mut a,
        KeyEvent::new(KeyCode::Char('d'), KeyModifiers::CONTROL),
    );
    let moved = a.level().selected - at;
    assert!(moved > 0 && moved <= half, "{moved} of {half}");
    on_key(
        &mut a,
        KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL),
    );
    assert_eq!(a.level().selected, at);
    // Not the `d` and `u` they'd be without ctrl.
    assert!(a.toast.is_none() && a.fetching.is_none());
}

#[test]
fn the_search_gets_its_first_list_by_itself() {
    // Opening the search, as `s` does.
    let mut a = app();
    a.pretend = false;
    a.list = find::List::Missing;
    press(&mut a, KeyCode::Char('s'));
    assert!(a.fetching.is_some(), "no list: the search gets it");
    // Picking among the store's own paths asks for nothing.
    let mut a = app();
    a.pretend = false;
    a.list = find::List::Missing;
    a.read_list();
    assert!(a.fetching.is_none());
    // Not twice, nor for a picture, nor as root.
    let mut a = app();
    a.list = find::List::Missing;
    a.first_list();
    assert!(a.fetching.is_none(), "a picture downloads nothing");
    let mut l = trek_core::fixture::loaded();
    l.system.is_root = true;
    let mut a = App::new_with(l, Theme::new(true, true));
    a.pretend = false;
    a.list = find::List::Missing;
    a.first_list();
    assert!(a.fetching.is_none(), "as root, nothing is kept");
}

#[test]
fn colon_takes_what_was_chosen_and_says_what_a_word_could_be() {
    // ↓ onto a suggestion, then Enter: that one, not what was typed.
    let mut a = app();
    typed_line(&mut a, "why fire");
    press(&mut a, KeyCode::Down);
    let picked = a.prompt.as_ref().unwrap().found[1].shown.clone();
    press(&mut a, KeyCode::Enter);
    assert!(
        matches!(&a.level().view, app::View::Why(b) if b.ends_with(&format!("-{picked}"))),
        "{picked}: {:?}",
        a.level().view
    );
    // Past six, the box moves with the one picked, and Tab takes it.
    let mut a = app();
    press(&mut a, KeyCode::Char(':'));
    for _ in 0..8 {
        press(&mut a, KeyCode::Down);
    }
    let s = render(&mut a, 137, 41);
    let picked = a.prompt.as_ref().unwrap().found[8].shown.clone();
    assert!(s.contains(&picked), "{picked} drawn:\n{s}");
    // A word several verbs begin says which; another word for one works.
    let said = |line: &str| {
        let mut a = app();
        typed_line(&mut a, line);
        press(&mut a, KeyCode::Enter);
        (
            a.toast.clone().map(|(s, _)| s).unwrap_or_default(),
            format!("{:?}", a.level().view),
        )
    };
    assert!(
        said("c")
            .0
            .contains(":c could be :closure, :compare, :cleanup, :config")
    );
    assert!(said("se ripgrep").1.starts_with("Search"));
    // A verb chosen that takes a name: the line stays, to type it.
    let mut a = app();
    press(&mut a, KeyCode::Char(':'));
    press(&mut a, KeyCode::Down);
    press(&mut a, KeyCode::Enter);
    assert_eq!(a.prompt.as_ref().map(|p| p.text.as_str()), Some("needs "));
    // One that takes nothing goes.
    let mut a = app();
    typed_line(&mut a, "ro");
    press(&mut a, KeyCode::Down);
    press(&mut a, KeyCode::Up);
    press(&mut a, KeyCode::Enter);
    assert_eq!(a.level().view, app::View::AllRoots);
    // Asked again for the page it's on: not a second of it.
    let mut a = app();
    typed_line(&mut a, "find pg");
    press(&mut a, KeyCode::Enter);
    let deep = a.stack.len();
    typed_line(&mut a, "find pg");
    press(&mut a, KeyCode::Enter);
    assert_eq!(a.stack.len(), deep);
    // Pasted in, its first line.
    let mut a = app();
    press(&mut a, KeyCode::Char(':'));
    a.prompt_paste("why ripgrep\nmore");
    assert_eq!(a.prompt.as_ref().unwrap().text, "why ripgrep");
}

#[test]
fn colon_offers_no_page_this_machine_has_not() {
    let mut l = trek_core::fixture::loaded();
    l.system.nixos = false;
    let mut a = App::new_with(l, Theme::new(true, true));
    a.rebuild_rows();
    typed_line(&mut a, "con");
    assert!(
        a.prompt
            .as_ref()
            .unwrap()
            .found
            .iter()
            .all(|s| s.shown != "config")
    );
    press(&mut a, KeyCode::Enter);
    assert_ne!(a.tab, Tab::Config);
}

#[test]
fn colon_goes_to_every_page_it_names() {
    let opened = |line: &str| {
        let mut a = app();
        typed_line(&mut a, line);
        press(&mut a, KeyCode::Enter);
        a
    };
    // Generations given newest first are still compared older first.
    let a = opened("compare 2 1");
    assert!(
        matches!(&a.level().view, app::View::Compare(_, 1, 2)),
        "{:?}",
        a.level().view
    );
    // A generation compared with itself is said to be one.
    let a = opened("compare 2 2");
    assert!(!matches!(a.level().view, app::View::Compare(..)));
    assert!(a.toast.is_some());
    for (line, tab) in [
        ("home", Tab::Home),
        ("status", Tab::Home),
        ("generations", Tab::Generations),
        ("space", Tab::Space),
        ("paths", Tab::Space),
        ("config", Tab::Config),
    ] {
        assert_eq!(opened(line).tab, tab, "{line}");
    }
    assert!(opened("help").help.is_some());
    assert!(
        opened("cleanup").cleaning.is_some()
            || opened("cleanup").level().view == app::View::Cleanup
    );
    assert_eq!(opened("preview").level().view, app::View::Next);
    // A name that's the path itself, whole.
    let a = app();
    let d = a.data.clone().unwrap();
    let rg = (0..d.snapshot.len() as u32)
        .find(|&i| d.snapshot.base_name(i).ends_with("ripgrep-14.1.1"))
        .unwrap();
    let a = opened(&format!("needs {}", d.snapshot.full_path(rg)));
    assert_eq!(
        a.level().view,
        app::View::Needs(d.snapshot.base_name(rg).to_string())
    );
}

#[test]
fn colon_keeps_its_place_as_what_fits_changes() {
    let mut a = app();
    press(&mut a, KeyCode::Char(':'));
    for _ in 0..20 {
        press(&mut a, KeyCode::Down);
    }
    let all = a.prompt.as_ref().unwrap().found.len();
    assert_eq!(
        a.prompt.as_ref().unwrap().pick,
        all - 1,
        "the last, not past it"
    );
    // Fewer fit: the pick starts again, inside them.
    press(&mut a, KeyCode::Char('q'));
    let p = a.prompt.as_ref().unwrap();
    assert!(p.pick < p.found.len().max(1) && !p.chosen);
    // Tab with nothing to take leaves the line as it is.
    let mut a = app();
    typed_line(&mut a, "find pg");
    press(&mut a, KeyCode::Tab);
    assert_eq!(a.prompt.as_ref().unwrap().text, "find pg");
    // ↓ with nothing to choose chooses nothing: Enter runs what's typed.
    press(&mut a, KeyCode::Down);
    press(&mut a, KeyCode::Enter);
    assert_eq!(a.level().view, app::View::Search("pg".into()));
}

#[test]
fn ctrl_d_stops_at_the_end_of_the_list() {
    let ctrl =
        |a: &mut App, c: char| on_key(a, KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL));
    let mut a = app();
    a.switch_tab(Tab::Installed);
    let _ = render(&mut a, 137, 41);
    (0..50).for_each(|_| ctrl(&mut a, 'd'));
    let last = a.level().selected;
    ctrl(&mut a, 'd');
    assert_eq!(a.level().selected, last);
    (0..50).for_each(|_| ctrl(&mut a, 'u'));
    // Where `g` goes: the first row that can be selected.
    let top = a.level().selected;
    press(&mut a, KeyCode::Char('g'));
    assert_eq!(a.level().selected, top);
}

/// Any keys typed into the line: nothing panics, nothing reaches the page
/// but what Enter runs, and it's drawn at every size.
#[test]
fn colon_takes_any_keys() {
    let keys = [
        KeyCode::Char('w'),
        KeyCode::Char('h'),
        KeyCode::Char('y'),
        KeyCode::Char(' '),
        KeyCode::Char('r'),
        KeyCode::Char('é'),
        KeyCode::Char('漢'),
        KeyCode::Char('q'),
        KeyCode::Char('x'),
        KeyCode::Char('u'),
        KeyCode::Char('1'),
        KeyCode::Char(':'),
        KeyCode::Char('/'),
        KeyCode::Up,
        KeyCode::Down,
        KeyCode::Tab,
        KeyCode::Right,
        KeyCode::Left,
        KeyCode::Backspace,
        KeyCode::PageDown,
        KeyCode::Home,
    ];
    let mut rng = trek_core::fuzz::Rng::new(11);
    trek_core::fuzz::within(60, "keys in the : line", || {
        for round in 0..150 {
            let mut a = app();
            press(&mut a, KeyCode::Char(':'));
            let (view, tab) = (a.level().view.clone(), a.tab);
            for _ in 0..rng.below(30) {
                press(&mut a, *rng.pick(&keys));
                if a.prompt.is_none() {
                    break;
                }
                assert!(!a.quit, "round {round}: q in the line quit");
                assert_eq!((&a.level().view, a.tab), (&view, tab), "round {round}");
            }
            let (w, h) = *rng.pick(&[(60u16, 16u16), (80, 24), (137, 41)]);
            let _ = render(&mut a, w, h);
            if a.prompt.is_some() {
                press(&mut a, KeyCode::Enter);
                let _ = render(&mut a, w, h);
            }
        }
    });
}

/// `W`: with something marked (`d`), why it needs the selection, the route
/// from it; `w` stays the why page from the roots; nothing marked, or not
/// needed, it says so and opens nothing.
#[test]
fn shift_w_asks_why_the_marked_one_needs_the_selection() {
    let mut a = app();
    let said = |a: &App| a.toast.as_ref().map(|(s, _)| s.clone()).unwrap_or_default();
    let row_of = |a: &App, name: &str| {
        let d = a.data.clone().unwrap();
        (a.level().rows.iter())
            .position(|r| {
                a.path_of(r)
                    .is_some_and(|p| d.snapshot.display_name(p) == name)
            })
            .unwrap_or_else(|| panic!("no {name} row"))
    };
    typed_line(&mut a, "needs nixos-system-2");
    press(&mut a, KeyCode::Enter);
    // Nothing marked yet.
    a.move_to(row_of(&a, "glibc-2.40"));
    press(&mut a, KeyCode::Char('W'));
    assert!(said(&a).contains("mark one with d first"), "{}", said(&a));
    assert!(!keys::bar(&a, 320).iter().any(|(k, _)| *k == "W"));
    // The system marked, from the page that says what it needs... by its
    // own row on the page of what needs it: glibc's why page lists roots.
    press(&mut a, KeyCode::Char('w'));
    let d = a.data.clone().unwrap();
    let system = (a.level().rows.iter())
        .position(|r| {
            a.path_of(r)
                .is_some_and(|p| d.snapshot.display_name(p) == "nixos-system-2")
        })
        .expect("glibc's why page lists the system that keeps it");
    a.move_to(system);
    press(&mut a, KeyCode::Char('d'));
    assert!(a.is_picking());
    // Back to what the system needs; W on firefox.
    press(&mut a, KeyCode::Esc);
    a.move_to(row_of(&a, "firefox-146.0"));
    let bar = keys::bar(&a, 320);
    assert!(
        bar.iter()
            .any(|(k, b)| *k == "W" && *b == "why it needs this"),
        "{bar:?}"
    );
    assert!(
        bar.iter().any(|(k, _)| *k == "d"),
        "d stays in the bar: {bar:?}"
    );
    press(&mut a, KeyCode::Char('W'));
    assert!(
        matches!(&a.level().view, app::View::Why(b) if b.ends_with("-firefox-146.0")),
        "{:?}",
        a.level().view
    );
    assert!(
        a.level()
            .narrow
            .from
            .as_deref()
            .is_some_and(|f| f.ends_with("-nixos-system-2"))
    );
    let s = render(&mut a, 120, 30);
    assert!(s.contains("WHY system 2 NEEDS firefox-146.0"), "{s}");
    assert!(s.contains("system 2 refers to it directly"), "{s}");
    assert!(
        !s.contains("directly or through other paths"),
        "what keeps it is w's: {s}"
    );
    // `c`: Nix's same question from it, and the same answer from nix-trek.
    press(&mut a, KeyCode::Char('c'));
    let menu = a.command.as_ref().expect("the c menu");
    let commands: Vec<String> = (menu.items.iter())
        .filter_map(|i| i.shown.command.clone())
        .collect();
    let sys = d.snapshot.full_path(
        d.snapshot
            .lookup(a.level().narrow.from.as_deref().unwrap())
            .unwrap(),
    );
    assert!(
        commands
            .iter()
            .any(|c| c.contains("why-depends") && c.contains(&sys)),
        "{commands:?}"
    );
    assert!(
        commands.iter().any(|c| c.contains("--depends-on")),
        "{commands:?}"
    );
    press(&mut a, KeyCode::Esc);
    // `w` from here is the usual why page, mark or not.
    press(&mut a, KeyCode::Char('w'));
    assert!(a.level().narrow.from.is_none());
    assert!(render(&mut a, 120, 30).contains("WHY IS"));
    // Not needed: said so, in the command line's words; nothing opens.
    typed_line(&mut a, "needs user-environment");
    press(&mut a, KeyCode::Enter);
    a.move_to(row_of(&a, "ripgrep-14.1.1"));
    let before = (a.stack.len(), a.level().view.clone());
    press(&mut a, KeyCode::Char('W'));
    assert!(
        said(&a).contains("doesn't depend on ripgrep-14.1.1"),
        "{}",
        said(&a)
    );
    assert_eq!((a.stack.len(), a.level().view.clone()), before);
    assert!(a.is_picking(), "the mark stays");
}

/// The page `W` opens, from a generation marked on the generations page:
/// called as the mark calls it; `w` on any step, the last included, is the
/// usual why page; `a` counts every route from it; `W` on the marked one
/// says there's nothing to ask.
#[test]
fn shift_w_from_a_generation_and_on_its_page() {
    let mut a = app();
    let said = |a: &App| a.toast.as_ref().map(|(s, _)| s.clone()).unwrap_or_default();
    let d = a.data.clone().unwrap();
    let row_of = |a: &App, name: &str| {
        (a.level().rows.iter())
            .position(|r| {
                a.path_of(r)
                    .is_some_and(|p| d.snapshot.display_name(p) == name)
            })
            .unwrap_or_else(|| panic!("no {name} row"))
    };
    press(&mut a, KeyCode::Char('3'));
    let gen2 = (a.level().rows.iter())
        .position(|r| matches!(r, app::Row::Gen(g) if a.history[g.profile].generations[g.index].number == 2))
        .expect("generation 2");
    a.move_to(gen2);
    press(&mut a, KeyCode::Char('d'));
    assert_eq!(a.marked_label().as_deref(), Some("system 2"));
    typed_line(&mut a, "needs nixos-system-2");
    press(&mut a, KeyCode::Enter);
    // On the marked one: nothing to ask.
    a.switch_tab(Tab::Generations);
    a.move_to(gen2);
    press(&mut a, KeyCode::Char('W'));
    assert!(said(&a).contains("that's the marked one"), "{}", said(&a));
    // From it to glibc, through firefox or not: the page, named as marked.
    typed_line(&mut a, "needs firefox-146.0");
    press(&mut a, KeyCode::Enter);
    a.move_to(row_of(&a, "glibc-2.40"));
    press(&mut a, KeyCode::Char('W'));
    let s = render(&mut a, 120, 30);
    assert!(s.contains("WHY system 2 NEEDS glibc-2.40"), "{s}");
    assert!(s.contains("system 2 refers to it directly"), "{s}");
    // `a`: every route, counted from it.
    press(&mut a, KeyCode::Char('a'));
    assert!(
        said(&a).contains("every route from system 2"),
        "{}",
        said(&a)
    );
    assert!(render(&mut a, 120, 30).contains("routes from system 2"));
    // `W` from a page showing every route keeps them on, as `w` does.
    let held = (a.level().rows.iter())
        .position(|r| matches!(r, app::Row::HeldBy(h) if d.snapshot.display_name(h.path) == "firefox-146.0"))
        .expect("firefox holds glibc on a route");
    a.move_to(held);
    press(&mut a, KeyCode::Char('W'));
    assert!(
        a.level().narrow.from.is_some() && a.level().narrow.all,
        "{:?}",
        a.level().narrow
    );
    press(&mut a, KeyCode::Esc);
    press(&mut a, KeyCode::Char('a'));
    // `w` on the route's last step: the usual why page of it.
    let last = (a.level().rows.iter()).rposition(|r| matches!(r, app::Row::Step(..)));
    a.move_to(last.expect("a route"));
    press(&mut a, KeyCode::Char('w'));
    assert!(
        a.level().narrow.from.is_none(),
        "w opened the why page from the roots"
    );
    assert!(render(&mut a, 120, 30).contains("WHY IS glibc-2.40"));
}

/// The `:` line offers `--depends-on` after a whole name, then only what
/// that path needs.
#[test]
fn colon_offers_depends_on_and_then_what_it_needs() {
    let mut a = app();
    typed_line(&mut a, "why nixos-system-2 ");
    let s = a.suggestions();
    assert_eq!(s.len(), 1, "{s:?}");
    assert_eq!(s[0].text, "why nixos-system-2 --depends-on ");
    press(&mut a, KeyCode::Tab);
    let names: Vec<String> = a.suggestions().into_iter().map(|s| s.shown).collect();
    assert!(names.iter().any(|n| n.starts_with("glibc")), "{names:?}");
    assert!(
        names.iter().any(|n| n.starts_with("firefox-146")),
        "{names:?}"
    );
    // ripgrep is the user's, not the system's: not where it can lead.
    assert!(!names.iter().any(|n| n.starts_with("ripgrep")), "{names:?}");
    assert!(
        !names.iter().any(|n| n.starts_with("nixos-system-2")),
        "{names:?}"
    );
}

/// The page from a path: `c` on its first step isn't Nix's question of a
/// path and itself; `:why --depends-on ` still suggests names, not the
/// flag again; and the help says how to reach the top and the bottom.
#[test]
fn the_page_from_a_path_asks_nothing_of_its_start() {
    let mut a = app();
    typed_line(&mut a, "why nixos-system-2 --depends-on firefox-146.0");
    press(&mut a, KeyCode::Enter);
    assert!(a.level().narrow.from.is_some());
    let first = (a.level().rows.iter()).position(|r| matches!(r, app::Row::Step(..)));
    a.move_to(first.expect("the route's start"));
    press(&mut a, KeyCode::Char('c'));
    let menu = a.command.as_ref().expect("the c menu");
    let d = a.data.clone().unwrap();
    let start = d.snapshot.full_path(
        d.snapshot
            .lookup(a.level().narrow.from.as_deref().unwrap())
            .unwrap(),
    );
    let itself = format!("why-depends {start} {start}");
    for i in &menu.items {
        let c = i.shown.command.clone().unwrap_or_default();
        assert!(!c.contains(&itself), "{c}");
    }
    press(&mut a, KeyCode::Esc);
    // The flag first, then a space: names, not the flag twice.
    let mut b = app();
    typed_line(&mut b, "why --depends-on ");
    let s = b.suggestions();
    assert!(
        !s.is_empty() && s.iter().all(|s| !s.shown.starts_with("--")),
        "{s:?}"
    );
    // The help: the top and the bottom.
    press(&mut a, KeyCode::Char('?'));
    let s = render(&mut a, 120, 60);
    assert!(s.contains("g G") && s.contains("top, bottom"), "{s}");
}

/// The page from a plain path: its start drawn as a path is, the help
/// about this page, every route kept by `W` from a page showing them, and
/// gone with its start when a reload finds it no longer in the store.
#[test]
fn the_page_from_a_path_starts_as_a_path_and_goes_with_it() {
    let mut a = App::new_with(
        trek_core::fixture::with_a_recipe(),
        Theme::new(false, false),
    );
    a.rebuild_rows();
    typed_line(&mut a, "why hello-share --depends-on hello-doc.patch");
    press(&mut a, KeyCode::Enter);
    assert!(a.level().narrow.from.is_some(), "{:?}", a.toast);
    let s = render(&mut a, 120, 30);
    assert!(
        s.contains("  ● hello-share"),
        "the start as a path is listed: {s}"
    );
    assert!(s.contains("hello-share needs it through hello-data"), "{s}");
    press(&mut a, KeyCode::Char('?'));
    let help = render(&mut a, 120, 40);
    assert!(help.contains("this page: why it needs this"), "{help}");
    assert!(!help.contains("The roots that keep this"), "{help}");
    press(&mut a, KeyCode::Esc);
    // Every route on: W from here keeps it on, as w does.
    press(&mut a, KeyCode::Char('a'));
    assert!(a.level().narrow.all);
    let depth = a.stack.len();
    // The line done: nothing more to suggest.
    typed_line(&mut a, "why hello-share --depends-on hello-data ");
    assert_eq!(a.suggestions(), vec![]);
    press(&mut a, KeyCode::Esc);
    // A reload whose store hasn't the start: the page goes, said why.
    a.reload_with(trek_core::fixture::loaded());
    assert!(a.stack.len() < depth, "the page went");
    let said = a.toast.as_ref().map(|(s, _)| s.clone()).unwrap_or_default();
    assert!(
        said.contains("hello-share is no longer in the store"),
        "{said}"
    );
}

/// `:theme`: the colours from now on, in everything the app draws, and
/// the setting that keeps them said; a name there isn't says which there
/// are; its suggestions are the themes.
#[test]
fn colon_theme_changes_the_colours_for_now() {
    let mut a = App::new_with(trek_core::fixture::loaded(), Theme::new(true, true));
    a.rebuild_rows();
    let dark = a.theme.text;
    // Every theme is offered, more than fit: the box says where you are.
    typed_line(&mut a, "theme ");
    let all = a.suggestions().len();
    assert!(all > super::theme::BUILT_IN.len(), "{all}");
    let drawn = render(&mut a, 100, 30);
    assert!(drawn.contains(&format!("1/{all}")), "{drawn}");
    press(&mut a, KeyCode::Esc);
    typed_line(&mut a, "theme classic-l");
    let s = a.suggestions();
    assert_eq!(
        s.first().map(|s| s.text.as_str()),
        Some("theme classic-light"),
        "{s:?}"
    );
    press(&mut a, KeyCode::Tab);
    press(&mut a, KeyCode::Enter);
    let light = Theme::of(
        &super::theme::Palette::built_in("classic-light").unwrap(),
        true,
        true,
    )
    .text;
    assert_eq!(a.theme.text, light, "the text is light's");
    assert_ne!(a.theme.text, dark);
    let said = a.toast.as_ref().map(|(s, _)| s.clone()).unwrap_or_default();
    assert!(said.contains("theme = \"classic-light\""), "{said}");
    let s = render(&mut a, 100, 30);
    assert!(s.contains("home"), "it still draws: {s}");
    typed_line(&mut a, "theme sparkly");
    press(&mut a, KeyCode::Enter);
    let said = a.toast.as_ref().map(|(s, _)| s.clone()).unwrap_or_default();
    assert!(
        said.contains("one of auto, classic, classic-light, colorblind, terminal"),
        "{said}"
    );
    assert_eq!(a.theme.text, light, "a wrong name changes nothing");
}

/// `:theme`'s suggestions show each theme as they're moved through: the
/// app is drawn in the one picked; Esc puts back the one before, Enter
/// keeps the one picked; typing shows the first that fits.
#[test]
fn colon_theme_shows_each_theme_as_it_is_picked() {
    let text = |name: &str| {
        let p = super::theme::Palette::built_in(name).unwrap();
        Theme::of(&p, true, true).text
    };
    let mut a = App::new_with(trek_core::fixture::loaded(), Theme::new(true, true));
    a.rebuild_rows();
    let mine = a.theme.text;
    // `:theme ` alone shows nothing yet.
    typed_line(&mut a, "theme ");
    assert_eq!(a.theme.text, mine);
    // auto, classic, classic-light: down twice is classic-light.
    press(&mut a, KeyCode::Down);
    press(&mut a, KeyCode::Down);
    assert_eq!(a.theme.text, text("classic-light"));
    press(&mut a, KeyCode::Esc);
    assert_eq!(a.theme.text, mine, "Esc puts back the theme before");
    assert!(a.theme_before.is_none());
    // Typed: the first that fits, shown, and what Enter keeps, though
    // the word typed isn't a theme's whole name.
    typed_line(&mut a, "theme drac");
    assert_eq!(a.theme.text, text("dracula"));
    press(&mut a, KeyCode::Enter);
    assert!(a.prompt.is_none());
    assert_eq!(a.theme.text, text("dracula"), "Enter keeps it");
    assert!(a.theme_before.is_none());
    let said = a.toast.as_ref().map(|(s, _)| s.clone()).unwrap_or_default();
    assert!(said.contains("theme = \"dracula\""), "{said}");
    // Rubbed out to nothing: as Esc, the theme before.
    typed_line(&mut a, "theme k");
    assert_eq!(a.theme.text, text("kanagawa"));
    for _ in 0.."theme k".len() + 1 {
        press(&mut a, KeyCode::Backspace);
    }
    assert!(a.prompt.is_none());
    assert_eq!(a.theme.text, text("dracula"));
}

/// A click, where the last frame drew `hit`.
fn click(a: &mut App, hit: app::Hit) -> bool {
    let (at, _) = *a.hits.iter().rev().find(|(_, h)| *h == hit).expect("drawn");
    use ratatui::crossterm::event::{MouseButton, MouseEvent, MouseEventKind};
    let m = MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: at.x + at.width / 2,
        row: at.y + at.height / 2,
        modifiers: KeyModifiers::NONE,
    };
    super::on_mouse(a, m)
}

/// The mouse does what the keys do: a click on a page's name goes to it;
/// on a row picks it, and again opens it; on a box of the map picks its
/// row, or opens its path where no row is it; the wheel moves as ↑↓.
/// Not while help is open: the keys answer it, the wheel too.
#[test]
fn a_click_does_what_its_keys_do() {
    use ratatui::crossterm::event::{MouseEvent, MouseEventKind};
    let mut a = App::new_with(trek_core::fixture::loaded(), Theme::new(true, true));
    a.rebuild_rows();
    a.switch_tab(Tab::Space);
    render(&mut a, 120, 30);
    // A page's name.
    assert!(click(&mut a, app::Hit::Tab(Tab::Installed)));
    assert_eq!(a.tab, Tab::Installed);
    a.switch_tab(Tab::Space);
    render(&mut a, 120, 30);
    // A row: picked, then opened.
    let other = (0..a.level().rows.len())
        .find(|&i| i != a.level().selected && a.level().rows[i].selectable())
        .unwrap();
    click(&mut a, app::Hit::Row(other));
    assert_eq!(a.level().selected, other);
    let depth = a.stack.len();
    render(&mut a, 120, 30);
    click(&mut a, app::Hit::Row(other));
    assert_eq!(a.stack.len(), depth + 1, "opened");
    a.stack.truncate(1);
    // A box whose path no row is (Space's rows are kinds of root): opened.
    render(&mut a, 120, 30);
    let p = a.hits.iter().find_map(|&(_, h)| match h {
        app::Hit::Path(p) => Some(p),
        _ => None,
    });
    let p = p.expect("the map has a box of a path");
    click(&mut a, app::Hit::Path(p));
    assert_eq!(a.stack.len(), 2, "its page");
    let name = a.data.as_ref().unwrap().snapshot.base_name(p).to_string();
    assert!(
        format!("{:?}", a.level().view).contains(&name),
        "{:?}",
        a.level().view
    );
    // A box whose path a row is (Installed: its rows are the packages
    // its map draws).
    a.switch_tab(Tab::Installed);
    render(&mut a, 120, 30);
    let row_path = a.hits.iter().find_map(|&(_, h)| match h {
        app::Hit::Path(q) => {
            let i = a
                .level()
                .rows
                .iter()
                .position(|r| a.path_of(r) == Some(q))?;
            (i != a.level().selected).then_some((q, i))
        }
        _ => None,
    });
    let (q, i) = row_path.expect("a box of a path its list has, not picked");
    let depth = a.stack.len();
    click(&mut a, app::Hit::Path(q));
    assert_eq!(
        (a.stack.len(), a.level().selected),
        (depth, i),
        "its row, picked"
    );
    // The wheel, from the top: down one, and back.
    a.move_to(0);
    let was = a.level().selected;
    let wheel = |kind| MouseEvent {
        kind,
        column: 0,
        row: 0,
        modifiers: KeyModifiers::NONE,
    };
    super::on_mouse(&mut a, wheel(MouseEventKind::ScrollDown));
    assert_ne!(a.level().selected, was, "the wheel moved it");
    super::on_mouse(&mut a, wheel(MouseEventKind::ScrollUp));
    assert_eq!(a.level().selected, was, "down and back");
    // Help open: a click does nothing.
    a.help = Some(super::help::Help::default());
    render(&mut a, 120, 30);
    assert!(!click(&mut a, app::Hit::Tab(Tab::Home)));
    assert_eq!(a.tab, Tab::Installed);
}

/// A click where the screen shows something, found by what's drawn there.
fn click_at(a: &mut App, x: u16, y: u16) -> bool {
    use ratatui::crossterm::event::{MouseButton, MouseEvent, MouseEventKind};
    let m = MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: x,
        row: y,
        modifiers: KeyModifiers::NONE,
    };
    super::on_mouse(a, m)
}

/// Where the screen shows `text`, on rows from `from`, left of `before`:
/// its column and row.
fn shown_at(screen: &str, text: &str, from: usize, before: usize) -> (u16, u16) {
    let at = |l: &str| {
        let x = l[..l.find(text)?].chars().count();
        (x < before).then_some(x)
    };
    let (y, x) = (screen.lines().enumerate().skip(from))
        .find_map(|(y, l)| Some((y, at(l)?)))
        .expect(text);
    (x as u16, y as u16)
}

/// Clicks land where things are drawn: on a page's number in the header,
/// on a row's words; a window too small to draw in has nothing to click,
/// not the last frame's places; a message catches a click (and goes),
/// and a click puts away a message as a key does.
#[test]
fn a_click_lands_where_it_is_drawn() {
    let mut a = App::new_with(trek_core::fixture::loaded(), Theme::new(true, true));
    a.rebuild_rows();
    a.switch_tab(Tab::Space);
    let screen = render(&mut a, 120, 30);
    // The "2" of "2 installed".
    let (x, y) = shown_at(&screen, " 2 ", 0, 120);
    assert!(click_at(&mut a, x + 1, y));
    assert_eq!(a.tab, Tab::Installed);
    a.switch_tab(Tab::Space);
    // A row, by its words: picked, drawn picked where it was clicked.
    let screen = render(&mut a, 120, 30);
    let (x, y) = shown_at(&screen, "garbage", 2, 56);
    click_at(&mut a, x, y);
    render(&mut a, 120, 30);
    assert_eq!(a.cursor_y, Some(y), "the row clicked is the one picked");
    // Too small: nothing to click.
    let screen = render(&mut a, 120, 30);
    let (x, y) = shown_at(&screen, " 2 ", 0, 120);
    render(&mut a, 50, 12);
    assert!(!click_at(&mut a, x + 1, y));
    assert_eq!(a.tab, Tab::Space);
    // A message: a click on it is on it, and puts it away.
    a.toast("a message over the page".to_string());
    render(&mut a, 120, 30);
    let (at, _) = *a
        .hits
        .iter()
        .find(|(_, h)| *h == app::Hit::Message)
        .expect("drawn");
    let (was, depth) = (a.level().selected, a.stack.len());
    click_at(&mut a, at.x + 1, at.y + 1);
    assert!(a.toast.is_none());
    assert_eq!(
        (a.level().selected, a.stack.len()),
        (was, depth),
        "nothing under it"
    );
    // A click elsewhere puts one away too.
    a.toast("another".to_string());
    render(&mut a, 120, 30);
    let (x, y) = shown_at(&render(&mut a, 120, 30), " 1 ", 0, 120);
    click_at(&mut a, x + 1, y);
    assert!(a.toast.is_none());
}

/// What's in a box over the page is clicked as its keys would take it: a
/// help heading opens or closes, a command of the `c` menu is taken (as
/// Enter), a suggestion of the `:` line too; home's status lines are
/// rows as any page's are: picked, then followed.
#[test]
fn a_click_takes_what_a_box_offers() {
    let mut a = App::new_with(trek_core::fixture::loaded(), Theme::new(true, true));
    a.rebuild_rows();
    a.switch_tab(Tab::Space);
    // Help: each heading where it's drawn (its ▸ or ▾); one, clicked,
    // opens (the frame grows by its words).
    press(&mut a, KeyCode::Char('?'));
    let closed = render(&mut a, 120, 40);
    let lines: Vec<&str> = closed.lines().collect();
    let headings: Vec<(ratatui::layout::Rect, usize)> = a
        .hits
        .iter()
        .filter_map(|&(r, h)| match h {
            app::Hit::HelpTopic(i) => Some((r, i)),
            _ => None,
        })
        .collect();
    assert!(!headings.is_empty());
    for (r, i) in &headings {
        let line = lines[r.y as usize];
        assert!(
            line.contains('▸') || line.contains('▾'),
            "heading {i} at {}: {line}",
            r.y
        );
    }
    let topic = headings
        .iter()
        .map(|&(_, i)| i)
        .find(|&i| i > 0)
        .expect("a heading");
    assert!(click(&mut a, app::Hit::HelpTopic(topic)));
    assert_eq!(a.help.as_ref().map(|h| h.selected), Some(topic));
    let open = render(&mut a, 120, 40);
    assert_ne!(open, closed, "it opened");
    press(&mut a, KeyCode::Esc);
    // The `c` menu: each command where it's drawn (its label on its
    // line); one, clicked, is taken.
    to_roots(&mut a);
    press(&mut a, KeyCode::Char('c'));
    let screen = render(&mut a, 120, 40);
    let lines: Vec<&str> = screen.lines().collect();
    let menu = a.command.as_ref().unwrap();
    let items: Vec<(ratatui::layout::Rect, usize)> = a
        .hits
        .iter()
        .filter_map(|&(r, h)| match h {
            app::Hit::MenuItem(i) => Some((r, i)),
            _ => None,
        })
        .collect();
    assert!(items.len() > 1);
    for &(r, i) in &items {
        let label = menu.items[i].label;
        assert!(
            lines[r.y as usize].contains(label),
            "{label} at {}: {}",
            r.y,
            lines[r.y as usize]
        );
    }
    click(&mut a, app::Hit::MenuItem(items[1].1));
    assert!(a.command.is_none() && a.toast.is_some(), "taken");
    // The `:` line: a suggestion, clicked, is taken: the fourth theme,
    // kept once the line is gone.
    a.stack.truncate(1);
    press(&mut a, KeyCode::Char(':'));
    for c in "theme ".chars() {
        press(&mut a, KeyCode::Char(c));
    }
    render(&mut a, 120, 40);
    let name = a.prompt.as_ref().unwrap().found[3].shown.clone();
    click(&mut a, app::Hit::Suggestion(3));
    assert!(a.prompt.is_none(), "taken");
    let p = super::theme::Palette::built_in(&name).unwrap();
    assert_eq!(a.theme.text, Theme::of(&p, true, true).text, "{name}, kept");
    // Home's status: each line where it's drawn (its mark); one, picked,
    // then followed.
    a.switch_tab(Tab::Home);
    let screen = render(&mut a, 120, 40);
    let lines: Vec<&str> = screen.lines().collect();
    let rows: Vec<(ratatui::layout::Rect, usize)> = a
        .hits
        .iter()
        .filter_map(|&(r, h)| match h {
            app::Hit::Row(i) => Some((r, i)),
            _ => None,
        })
        .collect();
    for (r, _) in &rows {
        let line: String = lines[r.y as usize]
            .chars()
            .skip(r.x as usize)
            .take(r.width as usize)
            .collect();
        assert!(
            ["▲", "→", "✓"]
                .iter()
                .any(|m| line.trim_start().starts_with(m)),
            "at {}: {line}",
            r.y
        );
    }
    let row = rows
        .iter()
        .map(|&(_, i)| i)
        .find(|&i| i != a.level().selected);
    let row = row.expect("a status line besides the one picked");
    click(&mut a, app::Hit::Row(row));
    assert_eq!(a.level().selected, row, "picked");
    let (tab, depth) = (a.tab, a.stack.len());
    render(&mut a, 120, 40);
    click(&mut a, app::Hit::Row(row));
    assert!((a.tab, a.stack.len()) != (tab, depth), "followed");
}

/// A double-click: its second click falls on nothing where the first did
/// more than pick (opened, took), not on what that revealed; where the
/// first only picked, the second opens, as on any row. A click on the
/// picked path's box opens it; a click on nothing puts away a message.
#[test]
fn a_double_click_acts_once() {
    let mut a = App::new_with(trek_core::fixture::loaded(), Theme::new(true, true));
    a.rebuild_rows();
    a.switch_tab(Tab::Space);
    render(&mut a, 120, 30);
    // On a row not picked: picked, then opened.
    let other = (0..a.level().rows.len())
        .find(|&i| i != a.level().selected && a.level().rows[i].selectable())
        .unwrap();
    click(&mut a, app::Hit::Row(other));
    render(&mut a, 120, 30);
    click(&mut a, app::Hit::Row(other));
    assert_eq!(a.stack.len(), 2, "picked, then opened");
    // On the picked row of the page it opened: one level, not two.
    render(&mut a, 120, 30);
    let (at, _) = *a
        .hits
        .iter()
        .find(|(_, h)| *h == app::Hit::Row(a.level().selected))
        .unwrap();
    let (x, y) = (at.x + 2, at.y);
    click_at(&mut a, x, y);
    render(&mut a, 120, 30);
    click_at(&mut a, x, y);
    assert_eq!(a.stack.len(), 3, "opened once");
    // The `c` menu: the second click doesn't fall on the page under it.
    a.stack.truncate(1);
    to_roots(&mut a);
    press(&mut a, KeyCode::Char('c'));
    render(&mut a, 120, 40);
    let (at, _) = *a
        .hits
        .iter()
        .find(|(_, h)| matches!(h, app::Hit::MenuItem(_)))
        .unwrap();
    let (x, y) = (at.x + 2, at.y);
    let (was, depth) = (a.level().selected, a.stack.len());
    click_at(&mut a, x, y);
    assert!(a.command.is_none());
    render(&mut a, 120, 40);
    click_at(&mut a, x, y);
    assert_eq!(
        (a.level().selected, a.stack.len()),
        (was, depth),
        "nothing under it"
    );
    // The picked path's box: opened, not picked again.
    a.stack.truncate(1);
    a.switch_tab(Tab::Installed);
    render(&mut a, 120, 30);
    let p = a.selected_path().expect("a package picked");
    let depth = a.stack.len();
    assert!(
        a.hits.iter().any(|(_, h)| *h == app::Hit::Path(p)),
        "its box drawn"
    );
    a.took = None;
    click(&mut a, app::Hit::Path(p));
    assert_eq!(a.stack.len(), depth + 1, "opened");
    a.stack.truncate(1);
    // A click on nothing puts away a message.
    a.toast("a message".to_string());
    render(&mut a, 120, 30);
    let screen = render(&mut a, 120, 30);
    let bottom = screen.lines().count() as u16 - 1;
    a.took = None;
    click_at(&mut a, 119, bottom);
    assert!(a.toast.is_none());
}
