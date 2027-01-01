//! The `c` menu: the Nix commands for what is on screen.

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::Modifier;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Clear, Paragraph};
use trek_core::commands::{self, Shown};
use trek_core::format::ellipsize;
use trek_core::load::Loaded;
use trek_core::report;
use trek_core::roots::Category;
use trek_core::update::Kind;
use unicode_width::UnicodeWidthStr;

use super::app::{App, Bucket, CommandMenu, GenRow, Link, MenuItem, Row, View};
use super::theme::Theme;

use super::ui::block;

/// Where a why page's `nix why-depends` starts: the route's root, or a
/// path along it.
fn start(root: bool) -> commands::Start {
    match root {
        true => commands::Start::Root,
        false => commands::Start::OnRoute,
    }
}

/// The Nix command for what is selected, as the `c` dialog shows it.
pub(super) fn shown_for(app: &App) -> Option<Shown> {
    let d = app.data.as_ref()?;
    Some(match app.selected_row() {
        Some(Row::Bucket(Bucket::Garbage)) => commands::garbage(),
        Some(Row::Bucket(Bucket::Shared)) => commands::shared(),
        Some(Row::Bucket(Bucket::Only(c))) => {
            commands::category(&d.system, *c, profile_of(d, *c).as_deref())
        }
        Some(r) if r.holder().is_some() => {
            let t = d.analysis.holders[r.holder()?].target;
            commands::closure(&d.system, &d.snapshot.full_path(t))
        }
        Some(Row::Dep(dep)) => commands::closure(&d.system, &d.snapshot.full_path(dep.path)),
        Some(Row::Step(p, root, Some(from), _)) => commands::why_depends(
            &d.system,
            &d.snapshot.full_path(*from),
            &d.snapshot.full_path(*p),
            // From a path (`W`), the start is the one asked about.
            match app.level().narrow.from {
                Some(_) => commands::Start::Asked,
                None => start(from == root),
            },
        ),
        Some(Row::Recipe(p, _)) => commands::show_recipe(&d.system, &d.snapshot.full_path(*p)),
        // Any other row about a path (a package, a step, a change): what
        // keeps that path.
        Some(r) if r.path().is_some() => commands::roots_of(&d.snapshot.full_path(r.path()?)),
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
/// `system-3-link`), preferring a current generation's, and yours.
pub(super) fn profile_of(d: &Loaded, c: Category) -> Option<String> {
    use trek_core::roots::RootKind;
    let mut roots: Vec<&trek_core::roots::Root> =
        d.roots.iter().filter(|r| r.kind.category() == c).collect();
    let yours = |r: &&trek_core::roots::Root| matches!(&r.kind, RootKind::ProfileGeneration { profile, .. } if profile == "your profile");
    roots.sort_by_key(|r| (!r.current, !yours(r)));
    roots
        .iter()
        .find_map(|r| trek_core::roots::profile_of(&r.link).map(str::to_string))
}

/// The path `y` copies, if any.
pub(super) fn path_to_copy(app: &App) -> Option<String> {
    let d = app.data.as_ref()?;
    let row = app.selected_row()?;
    if let Some(h) = row.holder() {
        return Some(d.snapshot.full_path(d.analysis.holders[h].target));
    }
    match row {
        Row::Setting(..) | Row::Idle(..) => Some(app.setting()?.1.name.clone()),
        Row::Item(_, _, k) => app.setting()?.1.value.items.get(*k).cloned(),
        Row::Bunch(f, first) => {
            let f = app.yours.read.as_ref()?.files.get(*f)?;
            Some(f.groups().into_iter().find(|g| g.0 == *first)?.2)
        }
        Row::Found(i, _) => Some(app.packages()?.get(*i).attr.to_string()),
        r => r.path().map(|p| d.snapshot.full_path(p)),
    }
}

/// One `nix-trek …` command, as the menu shows it.
pub(super) fn script(args: String, what: &str) -> Shown {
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

pub(super) fn together_script() -> Shown {
    script(
        "together".into(),
        "The sharing map as text: space several roots keep together, grouped by exactly which roots.",
    )
}

/// The command behind the page itself, whatever is selected.
/// `route`: where `nix why-depends` starts on a why page, and whether that
/// is the route's root (`App::why_depends_from`).
pub(super) fn page_shown(
    d: &Loaded,
    view: &View,
    route: Option<(u32, bool)>,
    narrow: &super::narrow::Narrow,
) -> Option<Shown> {
    let all = narrow.all;
    let s = &d.snapshot;
    let path = |b: &str| s.lookup(b).map(|p| s.full_path(p));
    Some(match view {
        View::Home | View::Space => commands::store_total(&d.system),
        View::Installed if d.system.nixos => commands::system_packages(),
        View::Installed => {
            let profile = trek_core::history::profile_to_list(d);
            commands::profile_packages(&d.system, profile.as_deref())
        }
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
        View::Cleanup | View::Next | View::Compare(..) | View::Diff(..) | View::Config => {
            return None;
        }
        View::Frees(..) => return None,
        // From a path (`W`): Nix's same question, from it.
        View::Why(b) if narrow.from.is_some() => {
            let a = path(narrow.from.as_deref()?)?;
            match all {
                true => commands::why_depends_all(&d.system, &a, &path(b)?, commands::Start::Asked),
                false => commands::why_depends(&d.system, &a, &path(b)?, commands::Start::Asked),
            }
        }
        View::Why(b) => match route {
            // Every route shown (`a`): Nix's own --all, from the same root.
            Some((r, true)) if all => commands::why_depends_all(
                &d.system,
                &s.full_path(r),
                &path(b)?,
                commands::Start::Root,
            ),
            Some((r, root)) => {
                commands::why_depends(&d.system, &s.full_path(r), &path(b)?, start(root))
            }
            None => commands::roots_of(&path(b)?),
        },
        View::Needs(b) => commands::references(&path(b)?),
        View::NeedsAll(b) => commands::requisites(&d.system, &path(b)?),
        View::Build(b, all) => {
            let drv = trek_core::build::recipe(s, s.lookup(b)?)?;
            commands::build_inputs(&d.system, &s.full_path(drv), *all)
        }
        View::Search(q) if !q.trim().is_empty() => commands::search(&d.system, q),
        View::Search(_) => return None,
        View::Group(..) => commands::shared_groups(),
    })
}

/// The `c` menu: going to the selected generation, the selection's
/// commands (why, needs, size, roots), the page's own, and the same
/// answers from nix-trek.
pub(super) fn command_menu(app: &mut App) -> Option<CommandMenu> {
    if app.found().is_some() {
        return app.ways_menu();
    }
    let sel = app.selected_path();
    let view = app.level().view.clone();
    if view == View::Cleanup {
        app.plan();
    }
    let page_path = match &view {
        View::Why(b)
        | View::Needs(b)
        | View::NeedsAll(b)
        | View::Build(b, _)
        | View::Frees(b, _) => app.data.as_ref().and_then(|d| d.snapshot.lookup(b)),
        _ => None,
    };
    let sel_route = sel.and_then(|p| app.why_depends_from(p));
    let page_route = match view {
        View::Why(_) => page_path.and_then(|p| app.why_depends_from(p)),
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

    // Going to another generation comes first, where that's the question.
    if !matches!(view, View::Compare(..))
        && let Some(g) = app.generation_row()
        && let Some(p) = app.history.get(g.profile)
        && let Some(it) = p.generations.get(g.index).filter(|it| !it.current)
    {
        let newer = p.current().is_some_and(|c| c.number < it.number);
        let group = match newer {
            true => format!("to switch to generation {}", it.number),
            false => format!("to go back to generation {}", it.number),
        };
        for (label, shown) in commands::go_to(sys, &d.ctx, p, it.number, &d.roots[it.root]) {
            add(&group, label, shown);
        }
    }
    // The generation in use of a profile nix-trek won't empty: how to
    // remove the profile by hand.
    if !matches!(view, View::Compare(..))
        && let Some(g) = app.generation_row()
        && let Some(p) = app.history.get(g.profile)
        && p.generations.get(g.index).is_some_and(|it| it.current)
        && let Some(shown) = commands::remove_profile(d, p)
    {
        add("to remove this profile", "remove it", shown);
    }
    // A heading stands for several settings, not its first.
    let heading = matches!(row, Some(Row::Bunch(..)));
    if let (Some((f, s)), Some(config), false) = (app.setting(), &app.config, heading) {
        let group = format!("for {}", ellipsize(&s.name, 44));
        for (label, shown) in commands::setting(sys, config, f, s, app.machine()) {
            add(&group, label, shown);
        }
    }
    if let (Some(Row::Input(i) | Row::Worry(i)), Some(f)) = (&row, &app.yours.flake)
        && let Some(i) = f.inputs.get(*i)
    {
        for (label, shown) in commands::input(sys, f, &i.name) {
            add(&format!("for {}", i.name), label, shown);
        }
    }
    // Two of them.
    let pair = app.pair(&view);
    if let Some((old, new)) = app.compared_paths(&view) {
        let shown = commands::diff(sys, &s.full_path(old), &s.full_path(new));
        add("for this page", "compare", shown);
    }

    // The selection.
    let sel_name = match &row {
        Some(Row::Bucket(Bucket::Only(c))) => Some(c.label().to_string()),
        Some(Row::Bucket(Bucket::Shared)) => Some("shared paths".into()),
        Some(Row::Bucket(Bucket::Garbage)) => Some("garbage".into()),
        Some(r) if r.holder().is_some() => r.holder().map(|h| report::describe_holder(d, h)),
        Some(Row::Group(g)) => app
            .sharing
            .as_ref()
            .map(|sh| report::group_name(d, &sh.groups[*g as usize])),
        Some(r) => r.path().map(|p| s.display_name(p).to_string()),
        None => None,
    };
    if let (Some(name), Some(first)) = (&sel_name, shown_for(app)) {
        let group = format!("for {} (selected)", super::rows::root_words(name, 44));
        let label = match &row {
            Some(Row::Holder(_) | Row::ByKind(_) | Row::Gen(_) | Row::Dep(_)) => "size",
            Some(Row::Step(_, _, Some(_), _)) => "why",
            Some(Row::Recipe(..)) => "recipe",
            Some(Row::Group(_)) => "roots",
            Some(r) if r.path().is_some() => "roots",
            _ => "list",
        };
        add(&group, label, first);
        if let Some(p) = sel {
            let full = s.full_path(p);
            if let Some((r, root)) = sel_route {
                add(
                    &group,
                    "why",
                    commands::why_depends(sys, &s.full_path(r), &full, start(root)),
                );
            }
            add(&group, "needs", commands::references(&full));
            add(&group, "all", commands::requisites(sys, &full));
            add(&group, "size", commands::closure(sys, &full));
            add(&group, "roots", commands::roots_of(&full));
            add(&group, "check", commands::verify(sys, &full));
            if let Some(drv) = trek_core::build::recipe(s, p) {
                add(
                    &group,
                    "build",
                    commands::build_inputs(sys, &s.full_path(drv), true),
                );
            }
        }
    }

    // The page.
    // Beside a generation of a profile, that profile's list. On NixOS the
    // system's is nixos-rebuild's, which is the page's own.
    let other = |g: &GenRow| {
        let p = app.history.get(g.profile);
        let p = p.filter(|p| p.name != "system" || !sys.nixos)?;
        let it = p.generations.get(g.index)?;
        Some((p, &d.roots[it.root].kind))
    };
    let profile = match (&view, &row) {
        (View::Generations, Some(Row::Gen(g))) => other(g),
        _ => None,
    };
    if let Some((p, kind)) = profile {
        add(
            "for this page",
            "page",
            commands::generations(sys, &p.path, kind),
        );
    } else if let Some(page) = page_shown(d, &view, page_route, &app.level().narrow) {
        add("for this page", "page", page);
    }
    // Comparing two: how to go to either, unless it's the one in use.
    if let View::Compare(path, old, new) = &view
        && let Some(p) = app.history.iter().find(|p| p.path == *path)
    {
        let now = p.current().map(|c| c.number);
        for n in [*old, *new] {
            let Some(it) = p.generations.iter().find(|g| g.number == n && !g.current) else {
                continue;
            };
            let group = match now.is_some_and(|c| c < n) {
                true => format!("to switch to generation {n}"),
                false => format!("to go back to generation {n}"),
            };
            for (label, shown) in commands::go_to(sys, &d.ctx, p, n, &d.roots[it.root]) {
                add(&group, label, shown);
            }
        }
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
    // On the next page, what the commands are about: the selected thing to
    // preview, else the one whose changes are listed.
    let next = match &row {
        Some(Row::Link(Link::Preview(i))) => app.update.target_at(*i),
        _ => app.update.target(),
    };
    if view == View::Next
        && let Some(config) = &app.config
    {
        let (check, target) = (app.update.check.as_ref(), next.clone());
        let have = check.and_then(|c| c.as_ref().ok()).map(|c| &c.have);
        for (group, label, shown) in
            commands::update(sys, config, have, target.as_ref(), app.machine())
        {
            add(group, label, shown);
        }
    }
    if view == View::Cleanup
        && let Some(p) = app.planned()
    {
        for (label, shown) in super::cleanup::shown(p) {
            add("for this page: what a cleanup runs", label, shown);
        }
    }
    // Beside the system's packages.
    if view == View::Installed && sys.nixos {
        let yours = commands::profile_packages(sys, None);
        add("for this page", "yours", yours);
    }
    if matches!(view, View::AllRoots) {
        add("for this page", "kept together", commands::shared_groups());
    }

    // The same answers from nix-trek.
    let group = "the same answer from nix-trek";
    // On a why page showing every route, `w` goes on showing them all: so
    // does the script.
    let every_route = matches!(view, View::Why(_)) && app.level().narrow.all;
    let why = |p: u32, what: &str| match every_route {
        true => script(
            format!("why --all {}", s.full_path(p)),
            &format!("{what}: every root that keeps it, every route from the root, its users."),
        ),
        false => script(
            format!("why {}", s.full_path(p)),
            &format!("{what}: every root that keeps it, the shortest route, its users."),
        ),
    };
    let page_script = match &view {
        View::Home | View::Space | View::Shared | View::Garbage => Some(script(
            "status".into(),
            "The overview as text: store size, what is kept, shared and garbage.",
        )),
        View::Installed => Some(script(
            format!("installed{}", app.flake_arg()),
            "Everything installed, and who asked for it.",
        )),
        View::Next => Some(script(
            match next.map(|t| t.kind) {
                Some(Kind::Rebuild) => "preview --rebuild",
                Some(Kind::Release) => "preview --release",
                Some(Kind::Unstable) => "preview --unstable",
                _ => "preview",
            }
            .to_string()
                + &app.flake_arg(),
            "What a rebuild or an update would change.",
        )),
        View::Compare(_, old, new) => pair.map(|p| {
            let which = match p.profile.name.as_str() {
                "system" => String::new(),
                _ => format!("{} ", commands::quote(&p.profile.path)),
            };
            script(
                format!("compare {which}{old} {new}"),
                "What differs between the two.",
            )
        }),
        View::Diff(old, new) => Some(script(
            format!("compare {} {}", commands::quote(old), commands::quote(new)),
            "What differs between the two.",
        )),
        View::Config => Some(script(
            format!("config{}", app.flake_arg()),
            "What each file of your config sets.",
        )),
        View::Cleanup => Some(Shown {
            changes: Some("deletes the garbage, once you say yes"),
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
                "What it needs: each direct dependency with what it \"adds\" and its size \"with deps\".",
            )
        }),
        View::Why(_) => match (&app.level().narrow.from, page_path) {
            (Some(a), Some(p)) => s.lookup(a).map(|a| {
                let every = if every_route { "--all " } else { "" };
                script(
                    format!("why {every}{} --depends-on {}", s.full_path(a), s.full_path(p)),
                    "Why the one it starts from needs it: the route from it.",
                )
            }),
            _ => page_path.map(|p| why(p, "Why it's here")),
        },
        View::Frees(..) => page_path.map(|p| {
            script(
                format!("impact {}", s.full_path(p)),
                "What keeps it alive, and what removing those roots frees.",
            )
        }),
        View::Search(q) if !q.trim().is_empty() => Some(script(
            // `--`: text starting with a dash isn't an option.
            match q.trim() {
                q if q.starts_with('-') => format!("find -- {}", commands::quote(q)),
                q => format!("find {}", commands::quote(q)),
            },
            "The same search: your store, then all of nixpkgs.",
        )),
        View::Search(_) => None,
        View::Group(..) => Some(together_script()),
    };
    if let Some(p) = sel {
        add(group, "script", why(p, "Why the selection is here"));
    }
    if let Some(ps) = page_script {
        add(group, "script", ps);
    }
    if matches!(view, View::AllRoots) {
        add(group, "script", together_script());
    }
    (!items.is_empty()).then_some(CommandMenu { items, selected: 0 })
}

/// `/nix/store/sfg6xslixkmn30vw4208diw39jm1h6si-lolcat` → `/nix/store/sfg6…-lolcat`:
/// in a list the name tells paths apart, not the hash. The details below
/// the list show the command in full.
pub(super) fn short_hashes(cmd: &str) -> String {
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

/// A command in `max` columns, cut between its words, never through one:
/// "nix path-info -Sh …". A path is a name, so it may lose its middle
/// ("/nix/sto…-nix-2.35.4") where its start still fits; what's after the
/// cut is " …". The details below show it whole.
pub(super) fn cut_command(cmd: &str, max: usize) -> String {
    if cmd.width() <= max {
        return cmd.to_string();
    }
    let words: Vec<&str> = cmd.split(' ').collect();
    let mut out = String::new();
    for (i, word) in words.iter().enumerate() {
        let sep = usize::from(i > 0);
        let more = if i + 1 < words.len() { 2 } else { 0 };
        if out.width() + sep + word.width() + more <= max {
            if i > 0 {
                out.push(' ');
            }
            out.push_str(word);
            continue;
        }
        let room = max.saturating_sub(out.width() + sep + more);
        if i > 1 && word.starts_with('/') && room >= 16 {
            out = format!("{out} {}", ellipsize(word, room));
            if more > 0 {
                out.push_str(" …");
            }
            return out;
        }
        break;
    }
    // The program and what it does, at least: "nix why-depends …".
    match out.contains(' ') {
        true => format!("{out} …"),
        false => ellipsize(cmd, max),
    }
}

/// The details of one command: what it does, its parts, what it changes,
/// and how its answer differs from nix-trek's. `short`: for a window too
/// short for all that, only what it changes and does, without blank lines.
pub(super) fn command_details<'a>(
    t: &Theme,
    s: &'a Shown,
    inner: usize,
    short: bool,
) -> Vec<Line<'a>> {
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
    if s.command.is_some() {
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
    if short {
        lines.push(Line::from(s.what.clone()));
        return lines;
    }
    lines.push(Line::from(""));
    lines.push(Line::from(s.what.clone()));
    if !s.parts.is_empty() {
        lines.push(Line::from(""));
        let pw = s.parts.iter().map(|p| p.part.width()).max().unwrap_or(0);
        let pw = pw.min(inner / 2);
        for p in &s.parts {
            let line = Line::from(vec![
                Span::styled(format!("  {:<pw$}  ", ellipsize(&p.part, pw)), t.accent()),
                Span::styled(p.meaning, t.muted()),
            ]);
            // What a part means goes on under itself, not under the parts.
            lines.extend(super::inspector::wrap_line(line, inner, pw + 4));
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
/// Draws the menu; gives back where it is and where each command is, to
/// be clicked.
pub(super) fn draw_command(
    f: &mut Frame,
    t: &Theme,
    m: &CommandMenu,
    area: Rect,
) -> Vec<(Rect, super::app::Hit)> {
    let w = 84.min(area.width.saturating_sub(4));
    let inner = w.saturating_sub(4) as usize;
    let mut list: Vec<Line> = Vec::new();
    // Which of those lines are commands, not headings or gaps.
    let mut items: Vec<bool> = Vec::new();
    // Each command's line.
    let mut lines_of: Vec<(usize, usize)> = Vec::new();
    // The selected line, and its group's heading.
    let (mut at, mut head) = (0, 0);
    let mut group = "";
    for (i, it) in m.items.iter().enumerate() {
        if it.group != group {
            if !group.is_empty() {
                list.push(Line::from(""));
                items.push(false);
            }
            group = &it.group;
            if i <= m.selected {
                head = list.len();
            }
            let name = ellipsize(group, inner);
            list.push(Line::from(Span::styled(name, t.heading())));
            items.push(false);
        }
        items.push(true);
        lines_of.push((list.len(), i));
        let cmd = it
            .shown
            .command
            .clone()
            .unwrap_or_else(|| "no Nix command".into());
        let text = format!(
            "{} {:<7} {}",
            if i == m.selected { "❯" } else { " " },
            it.label,
            cut_command(&short_hashes(&cmd), inner.saturating_sub(10))
        );
        list.push(if i == m.selected {
            at = list.len();
            Line::from(Span::styled(
                format!("{text:<inner$}"),
                t.selected().add_modifier(Modifier::BOLD),
            ))
        } else {
            Line::from(Span::raw(text))
        });
    }
    // Wrapped here, so what is cut is known to the row.
    let explain = |short| {
        let lines = m
            .current()
            .map(|c| command_details(t, &c.shown, inner, short));
        let lines = lines.unwrap_or_default().into_iter();
        let lines = lines.flat_map(|l| super::inspector::wrap_line(l, inner, 0));
        lines.collect::<Vec<Line>>()
    };
    let can_copy = m.current().is_some_and(|c| c.shown.command.is_some());
    let mut foot = vec![
        Span::styled("↑↓", t.accent()),
        Span::styled(" choose   ", t.muted()),
    ];
    if can_copy {
        foot.push(Span::styled("⏎", t.accent()));
        foot.push(Span::styled(" copy   ", t.muted()));
    }
    // `c` opened it, so `c` closes it, as esc does.
    foot.push(Span::styled("c esc", t.accent()));
    foot.push(Span::styled(" close", t.muted()));

    // With too little room the list gives way first: what a command does is
    // what must be seen before it's copied. Then blank lines, the parts and
    // how it differs from nix-trek; down to the selected one and its
    // heading in the list. What still doesn't fit ends with "…".
    const FEW: usize = 4;
    let room = (area.height.saturating_sub(2) as usize).saturating_sub(2);
    let rest = room.saturating_sub(2);
    let rows = |d: &[Line]| d.len() + 1;
    // As tall as the longest command's explanation, so the box keeps its
    // size while ↑↓ go through them (it jumped with each before). Short
    // for all of them, or for none, so it can't jump between the two.
    let tallest = |short| {
        let each = m.items.iter().map(|it| {
            let lines = command_details(t, &it.shown, inner, short).into_iter();
            lines
                .flat_map(|l| super::inspector::wrap_line(l, inner, 0))
                .count()
        });
        each.max().unwrap_or(0) + 1
    };
    let mut short = false;
    let mut few = list.len().min(FEW);
    if tallest(false) > rest.saturating_sub(few) {
        short = true;
        few = list.len().min(2);
    }
    let details = explain(short);
    let mut words = tallest(short).min(rest.saturating_sub(few));
    let mut shown = list.len().min(rest.saturating_sub(words));
    let h = (shown + words + 4) as u16;
    let popup = Rect {
        x: area.x + (area.width - w) / 2,
        y: area.y + area.height.saturating_sub(h) / 2,
        width: w,
        height: h.min(area.height),
    };
    f.render_widget(Clear, popup);
    let title = Line::from(Span::styled(" the Nix commands ", t.accent()));
    let frame = block(t, title);
    let inside = frame.inner(popup);
    f.render_widget(frame, popup);
    let mut y = inside.y;
    let mut part = |f: &mut Frame, h: usize, p: Paragraph| {
        let area = Rect {
            y,
            height: h as u16,
            ..inside
        }
        .intersection(inside);
        f.render_widget(p, area);
        y += h as u16;
    };
    // The selected one in sight, with its heading if that fits too.
    let skip = match () {
        _ if at < shown => 0,
        _ if at - head < shown => head.min(list.len() - shown),
        _ => at + 1 - shown,
    };
    // A heading or a gap at the bottom with nothing under it: its row goes
    // to what the command does.
    while shown > 0 && !items[skip + shown - 1] {
        shown -= 1;
        words += 1;
    }
    let mut hits = vec![(popup, super::app::Hit::Over)];
    for &(line, i) in &lines_of {
        if (skip..skip + shown).contains(&line) {
            let at = Rect {
                y: inside.y + (line - skip) as u16,
                height: 1,
                ..inside
            };
            hits.push((at, super::app::Hit::MenuItem(i)));
        }
    }
    let seen: Vec<Line> = list.into_iter().skip(skip).take(shown).collect();
    let hidden = items[skip + shown..].iter().filter(|&&i| i).count();
    part(f, shown, Paragraph::new(seen));
    let mut rule = vec![];
    let mut used = 0;
    if hidden > 0 {
        let more = format!("↓ {hidden} more ");
        used = more.width();
        rule.push(Span::styled(more, t.muted()));
    }
    rule.push(Span::styled(
        "─".repeat(inner.saturating_sub(used)),
        t.border(),
    ));
    part(f, 1, Paragraph::new(Line::from(rule)));
    if rows(&details) > words {
        let words = words.saturating_sub(1);
        part(f, words, Paragraph::new(details));
        part(
            f,
            1,
            Paragraph::new(Line::from(Span::styled("…", t.muted()))),
        );
    } else {
        part(f, words, Paragraph::new(details));
    }
    part(f, 1, Paragraph::new(Line::from(foot)));
    hits
}
