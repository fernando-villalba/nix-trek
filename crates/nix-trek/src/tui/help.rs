//! The `?` help: what this page shows, its keys, and Nix explained with
//! this machine's own numbers. Topics open and close, so a newcomer can
//! read on and everyone else sees a short list.

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Color, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Clear, Paragraph};
use trek_core::commands;
use trek_core::format::{bytes, count, ellipsize, plural};
use trek_core::history::Profile;
use trek_core::load::Loaded;
use trek_core::report;
use unicode_width::UnicodeWidthStr;

use super::app::{App, View};
use super::theme::Theme;
use super::treemap::State;

/// The open help: which topic the cursor is on, which are open.
#[derive(Debug, Default)]
pub struct Help {
    pub selected: usize,
    open: Vec<bool>,
    offset: usize,
    /// From the last frame: rows shown, and each topic's first and last row.
    height: usize,
    spans: Vec<(usize, usize)>,
}

impl Help {
    /// ↓: scroll through a topic taller than the window, then on to the next.
    pub fn down(&mut self) {
        match self.spans.get(self.selected) {
            Some(&(_, end)) if end >= self.offset + self.height => self.offset += 1,
            _ if self.selected + 1 < self.spans.len() => self.selected += 1,
            _ => {}
        }
    }

    pub fn up(&mut self) {
        match self.spans.get(self.selected) {
            Some(&(start, _)) if start < self.offset => self.offset -= 1,
            _ => {
                self.selected = self.selected.saturating_sub(1);
            }
        }
    }

    pub fn toggle(&mut self) {
        if let Some(o) = self.open.get_mut(self.selected) {
            *o = !*o;
        }
    }

    /// → and ←.
    pub fn set_open(&mut self, open: bool) {
        if let Some(o) = self.open.get_mut(self.selected) {
            *o = open;
        }
    }
}

struct Topic {
    title: String,
    body: Vec<Body>,
}

enum Body {
    Text(String),
    Line(Line<'static>),
}

fn text(title: &str, paras: Vec<String>) -> Topic {
    Topic {
        title: title.into(),
        body: paras.into_iter().map(Body::Text).collect(),
    }
}

/// What a page is called and is for; its keys are `keys::page_keys`.
/// `nixos`: whether the machine is NixOS, so has a config to read.
fn page(view: &View, nixos: bool) -> (&'static str, &'static str) {
    const HOME: &str = "How this machine is doing: what it runs, the store, its generations, \
                        and what's worth a look (⏎ opens it). The map is everything Nix \
                        stores: bigger box, more space; its colour, whether anything needs it.";
    match view {
        View::Home => ("home", HOME),
        View::Installed if nixos => (
            "installed",
            "Your packages, and who asked for each: you, or NixOS.",
        ),
        // No NixOS config, so nobody to tell apart: the profiles say it.
        View::Installed => ("installed", "Your packages, by the profile each is in."),
        View::Space => (
            "space",
            "What takes room, and what could go. One row per reason it's kept; together, \
             the whole store.",
        ),
        View::Generations => (
            "generations",
            "Saved versions of your system and profiles, newest first: what you can go back \
             to. \"Next\": what an update would make.",
        ),
        View::AllRoots | View::Category(_) => (
            "roots",
            "What tells Nix to keep things, and what removing each frees.",
        ),
        View::Group(..) => (
            "kept together",
            "Space several roots keep together. It goes only when they all do.",
        ),
        View::Shared => (
            "shared",
            "Kept by more than one kind of root: removing one kind frees none of it.",
        ),
        View::Next => (
            "next",
            "The generation you'd get, before you make it: from your config edits, or a \
             newer nixpkgs.",
        ),
        View::Compare(..) => (
            "two generations",
            "What differs: packages, and for a system, services and files.",
        ),
        View::Diff(..) => (
            "two paths",
            "What differs, older first when they're versions of one package: what each needs, by package, and its size; for two \
             systems, services and files too.",
        ),
        View::Config => (
            "config",
            "What your NixOS config sets, file by file, as written. Read only.",
        ),
        View::Cleanup => (
            "clean up",
            "What a cleanup would delete, and what else could go. Nothing is deleted until \
             you've seen every command and said yes.",
        ),
        View::Garbage => (
            "garbage",
            "What nothing needs any more. A cleanup deletes it.",
        ),
        View::Frees(..) => (
            "what removing it frees",
            "Everything a cleanup could delete without this root.",
        ),
        View::Why(_) => (
            "why it's here",
            "The roots that keep this, the shortest way from one, and what uses it \
             directly. a: every route, what they all pass through, what holds that, and \
             the routes through each (w on one goes up). With something marked (d), W \
             on a row asks why the marked one needs that row's path.",
        ),
        View::Needs(_) | View::NeedsAll(_) => ("what it needs", "What this needs in order to run."),
        View::Build(..) => (
            "what building it takes",
            "What building this from scratch takes, and which parts are already here.",
        ),
        View::Search(_) => (
            "search",
            "By name, command or purpose. Yours first, then all of nixpkgs: everything Nix \
             can install.",
        ),
    }
}

fn store(d: &Loaded) -> Topic {
    let a = &d.analysis;
    text(
        "What's the Nix store?",
        vec![
            "/nix/store: where Nix keeps everything it installs. Each thing gets its own \
             folder, a store path, with a code in its name, so two versions never clash."
                .into(),
            format!(
                "Yours: {}, {}.",
                plural(a.total_paths as u64, "path", "paths"),
                bytes(a.total_bytes)
            ),
        ],
    )
}

fn root(d: &Loaded) -> Topic {
    let mut p = vec![
        "Something that tells Nix \"keep this\". A cleanup deletes only what no root needs.".into(),
        "Usually: your generations, `result` links from builds, dev shells, running \
         programs."
            .into(),
    ];
    let mut yours = format!("You have {}.", count(d.roots.len() as u64));
    let system = d
        .roots
        .iter()
        .any(|r| r.current && r.kind.category() == trek_core::roots::Category::SystemGenerations);
    if system {
        yours.push_str(" One is your current system: never deleted.");
    }
    p.push(yours);
    let n = d.hidden_roots();
    let (of_them, are) = match n {
        1 => ("One of them".to_string(), "is"),
        n => (format!("{} of them", count(n as u64)), "are"),
    };
    if n > 0 && d.can_name_programs() {
        p.push(format!(
            "{of_them} {are} hidden: running programs Nix names only with sudo. The list of \
             roots, under space, can name them."
        ));
    } else if n > 0 {
        let what = if n == 1 {
            "a running program"
        } else {
            "running programs"
        };
        p.push(format!("{of_them} {are} {what} Nix can't name here."));
    }
    text("What's a root?", p)
}

fn garbage(d: &Loaded) -> Topic {
    text(
        "What counts as garbage?",
        vec![
            "What no root needs: a cleanup can delete it. Everything installed keeps \
             working; older generations stay."
                .into(),
            "The cost: want it again, and Nix downloads or builds it again.".into(),
            format!("Right now: {}.", bytes(d.analysis.garbage_bytes)),
        ],
    )
}

// `nixpkgs` says the list is offered again "after a week".
const _: () = assert!(trek_core::nixpkgs::STALE_DAYS == 7);

fn nixpkgs() -> Topic {
    text(
        "What's nixpkgs?",
        vec![
            "Everything Nix can install: over 100,000 packages, each with a recipe to build \
             it. Most come built already, so installing is a download."
                .into(),
            "To search it: u, on search, downloads its list. After a week, it offers a newer \
             one."
                .into(),
        ],
    )
}

fn getting(d: &Loaded) -> Topic {
    let mut p = vec![
        "To try it: a shell that has it, gone when you leave.".into(),
        "To keep it, just for you: your profile. Quick, but only this machine knows.".into(),
    ];
    if d.system.nixos {
        p.push(
            "To keep it for good: your NixOS config. Written down, so you see why it's there, \
             and can use it on another machine."
                .into(),
        );
    }
    text("Which way should I install something?", p)
}

fn options() -> Topic {
    text(
        "What's an option?",
        vec![
            "A choice NixOS lets you make: networking.hostName is your machine's name. Over \
             ten thousand, each with a default, so a config says only what differs."
                .into(),
            "Dots group them: everything about the network starts with networking.".into(),
        ],
    )
}

fn config_files() -> Topic {
    text(
        "Why several files?",
        vec![
            "Split a config as you like: `imports` brings in other files, and NixOS joins \
             them. Where it's written makes no difference."
                .into(),
            "hardware-configuration.nix: what NixOS's installer found in this machine.".into(),
        ],
    )
}

fn inputs() -> Topic {
    text(
        "What are a flake's inputs?",
        vec![
            "What it's made from: nixpkgs, and anything you add. flake.nix says where from; \
             flake.lock, the exact version, so nothing changes until you update."
                .into(),
            "Inputs have inputs too: that's how you get two nixpkgs, yours and one another \
             input asks for."
                .into(),
        ],
    )
}

/// `rebuild`: what rebuilds this machine's config (`commands::rebuild`).
fn changing(rebuild: &str) -> Topic {
    text(
        "How do I change something?",
        vec![
            format!(
                "Edit the file (c has the command), then rebuild: {rebuild}. Nothing changes \
                 until then."
            ),
            "To see what it would change first: page 3, \"next\".".into(),
        ],
    )
}

fn updating(d: &Loaded) -> Topic {
    let mut p = vec![
        "Your packages come from one copy of nixpkgs, fixed until you get a newer one. \
         Updating: get one, then rebuild with it."
            .into(),
    ];
    if d.system.nixos {
        p.push(
            "A release, like 26.05, gets only fixes. A newer release: newer everything, and \
             now and then a renamed setting."
                .into(),
        );
        p.push(
            "Unstable: where the next release is made. Newest, no end date, breaks more often."
                .into(),
        );
    }
    p.push("Don't like it? Go back to the generation before.".into());
    text("What is an update?", p)
}

fn previewing() -> Topic {
    text(
        "How can it know beforehand?",
        vec![
            "Nix reads your config with any nixpkgs, without building: that gives the \
             versions you'd get."
                .into(),
            "For your own edits, also the services and /etc files a rebuild would change.".into(),
            "Only packages you use directly: not what they need, nor settings an update \
             changes."
                .into(),
        ],
    )
}

fn what_stays(d: &Loaded) -> Topic {
    // Only NixOS keeps a link to the system it booted.
    let booted = if d.system.nixos {
        ", nor the one this machine booted"
    } else {
        ""
    };
    let mut p = vec![
        format!("Everything installed and running. The generation in use never goes{booted}."),
        "Older generations, and what the links your builds and dev shells left (`result`, \
         `.direnv`) keep, stay unless you tick them."
            .into(),
    ];
    if !d.keeps_open_shells() {
        p.push(trek_core::cleanup::OPEN_SHELLS.into());
    }
    if !d.system.is_root {
        p.push("Other people's profiles aren't listed: theirs to tidy.".into());
    }
    text("What is never deleted?", p)
}

fn boot_menu(d: &Loaded) -> Topic {
    if !d.system.nixos {
        return text(
            "Can I get a generation back?",
            vec!["No. Once deleted, it's gone.".into()],
        );
    }
    text(
        "What about the boot menu?",
        vec![
            "Nix doesn't update it when it deletes a generation, so it would offer a system \
             that's gone. After deleting any, nix-trek has NixOS write it again."
                .into(),
            "If that fails, the cleanup stops before anything leaves the store: every entry \
             still works."
                .into(),
        ],
    )
}

fn frees(d: &Loaded) -> Topic {
    let mut p = vec![
        "Things in the store share parts.".into(),
        "With deps: everything it needs. Frees alone: what removing only it gives back. \
         The rest stays: something else needs it."
            .into(),
    ];
    let a = &d.analysis;
    let example = (0..a.holders.len())
        .filter(|&i| a.holders[i].frees_alone_bytes < a.holders[i].closure_bytes)
        .max_by_key(|&i| {
            let h = &a.holders[i];
            let current = h.roots.iter().any(|&r| d.roots[r].current);
            (current, h.closure_bytes)
        });
    if let Some(i) = example {
        let h = &a.holders[i];
        p.push(format!(
            "Yours: {}, {} with deps, frees {} alone.",
            report::describe_holder(d, i),
            bytes(h.closure_bytes),
            bytes(h.frees_alone_bytes)
        ));
    }
    text("Why does removing something free so little?", p)
}

fn generation(history: &[Profile]) -> Topic {
    let mut p = vec![
        "A saved version of your system or a profile. Each change makes a new one and keeps \
         the old, so you can go back. Old ones take room: a cleanup keeps them unless you \
         tick them."
            .into(),
        "Numbers are never reused, so a gap (\"5–6 deleted\" by the profile's name) was \
         deleted."
            .into(),
    ];
    for g in history {
        if let Some(c) = g.current().map(|g| g.number) {
            let older = match g.older() {
                0 => String::new(),
                n => format!(", {} older kept", count(n as u64)),
            };
            p.push(format!("{}: generation {c} is current{older}.", g.name));
        }
    }
    text("What's a generation?", p)
}

fn profile() -> Topic {
    text(
        "What's a profile?",
        vec![
            "A set of packages installed together. `nix profile` installs go in yours; the \
             system has its own. Each change makes a new generation."
                .into(),
        ],
    )
}

fn who_asked() -> Topic {
    text(
        "How does it know who asked for what?",
        vec![
            "NixOS keeps your packages and its own in one list. Nix reads your config, \
             without building, to tell them apart."
                .into(),
            "A file name: that file lists it. A setting like programs.firefox.enable: you \
             turned it on, and it brings the package. A part like programs/nano: NixOS \
             adds it by itself."
                .into(),
            "Config changed since you applied it? Added packages say \"not applied yet\"; \
             removed ones, \"not in your config now\"."
                .into(),
            format!(
                "Config not in /etc/nixos (a flake in ~/nixos, say)? Run {}, or put {}.",
                crate::settings::NAME_CONFIG[0],
                crate::settings::NAME_CONFIG[1],
            ),
        ],
    )
}

fn add_remove(d: &Loaded, rebuild: &str) -> Topic {
    let mut p = Vec::new();
    if d.system.nixos {
        p.push(format!(
            "For the whole system: edit environment.systemPackages in your config, then: \
             {rebuild}"
        ));
    }
    let yours = commands::yours(&d.system);
    p.push(format!("Just for you: {}", yours.add));
    p.push(format!("To take it out: {}", yours.remove));
    if yours.old {
        p.push("Flakes are off in your Nix config, so these are the older commands.".into());
    }
    p.push("Taking it out frees nothing yet: older generations still have it.".into());
    text("How do I add or remove a package?", p)
}

fn not_all(d: &Loaded) -> Topic {
    text(
        "Why is this so much shorter than the store?",
        vec![format!(
            "These are what you use directly; what they need isn't listed (⏎ on one shows \
             it). The store has {}.",
            plural(d.analysis.total_paths as u64, "path", "paths")
        )],
    )
}

fn going_back(d: &Loaded) -> Topic {
    let mut p = vec!["Back one generation (nix-trek won't do it for you):".into()];
    if let Some(back) = commands::system_back(&d.system) {
        p.push(format!("The system: {back}"));
    }
    p.push(format!("Your profile: {}", commands::yours(&d.system).back));
    if d.system.nixos {
        p.push("Or pick an older system from the boot menu.".into());
    }
    text("How do I go back?", p)
}

fn closure() -> Topic {
    text(
        "Direct or all: what's the difference?",
        vec![
            "Say an app uses curl, and curl uses openssl.".into(),
            "Direct: what the app itself uses. curl.".into(),
            "All: and what those need, all the way down. curl, openssl, and what openssl \
             uses."
                .into(),
            "All plus the app is its closure: copy that to a similar machine and it runs \
             there. `a` switches."
                .into(),
        ],
    )
}

fn only_via() -> Topic {
    text(
        "What do \"adds\" and \"with deps\" mean?",
        vec![
            "With deps: its size with everything it needs.".into(),
            "Adds: how much smaller its needs would be without this one. 0 B: no smaller; the rest of the list brings it all anyway.".into(),
        ],
    )
}

fn recipe() -> Topic {
    text(
        "What's a recipe (.drv)?",
        vec![
            "How to build one thing: what goes in, and the steps. Nix calls it a derivation: \
             a small .drv file in the store."
                .into(),
            "There's one for each package and all it takes to build, even when the package \
             is downloaded ready-made. Many, but tiny."
                .into(),
        ],
    )
}

fn run_or_build() -> Topic {
    text(
        "Why does building need so much more than running?",
        vec![
            "Running takes a few libraries. Building takes compilers, source, and whatever \
             built those. You rarely have it all: Nix usually downloads things ready-made."
                .into(),
        ],
    )
}

fn kept_or_used() -> Topic {
    text(
        "\"Kept alive by\" or \"used by\"?",
        vec![
            "Used by: what points straight at this.".into(),
            "Kept alive by: the roots that lead to it, however far. Only these decide \
             whether a cleanup deletes it."
                .into(),
        ],
    )
}

/// What nix-trek is, what it will and won't do, and where to start: the
/// top of help. `home`: help was opened on home, where the start is.
fn intro() -> String {
    "What Nix keeps on this machine, why, and what could go. x cleans up.".into()
}

/// The legend's column of shapes and marks: the widest, "+ − ~", and a
/// space.
const MARK_WIDTH: usize = 6;

/// The keys' column.
const KEY_WIDTH: usize = 11;

/// A key, then what it does: in the keys' column, or, for a key as wide
/// as that, two spaces after it.
fn key_line(t: &Theme, k: &str, v: &str) -> Line<'static> {
    let pad = KEY_WIDTH.saturating_sub(k.width()).max(2);
    Line::from(vec![
        Span::styled(format!("{k}{}", " ".repeat(pad)), t.accent()),
        Span::raw(v.to_string()),
    ])
}

/// The shapes and what each is: docs/design/design.md's, section 9 (a test in
/// tui/symbols.rs holds the two together), and the only ones a page may
/// draw for a kind of thing.
pub(super) const SHAPES: [(&str, &str); 7] = [
    ("◆", "a root: keeps paths alive"),
    ("●", "a store path"),
    ("○", "a package not in your store"),
    ("◉", "a generation: a root a profile keeps"),
    ("◌", "next: a generation not made yet"),
    ("■", "a group of paths"),
    ("▲", "needs your attention"),
];

/// The other marks and what each says: from docs/design/design.md's table of marks
/// (a test in tui/symbols.rs holds them to it).
pub(super) const MARKS: [(&str, &str); 8] = [
    ("+ − ~", "added, removed, changed"),
    ("•", "in an update, but already on disk"),
    ("✓", "all well"),
    ("⇄", "marked to compare (d)"),
    ("▸ ▾", "a heading, closed or open"),
    ("❯", "the one selected, or what it keeps"),
    ("⋮", "route steps not drawn"),
    (
        "▇ ▚",
        "a generation's bar: in the one before, new (▚ without colour)",
    ),
];

/// The colours, by docs/design/design.md's token for each (section 9), and what each
/// says. Without colour, the map's fill
/// for the three it has one for.
pub(super) fn colours(t: &Theme) -> [(&'static str, Color, &'static str, Option<State>); 7] {
    [
        (
            "live",
            t.live,
            "kept by one kind of root",
            Some(State::Kept),
        ),
        (
            "shared",
            t.shared,
            "shared: kept by two or more kinds",
            Some(State::Shared),
        ),
        (
            "garbage",
            t.garbage,
            "garbage: nothing needs it; a cleanup deletes it",
            Some(State::Garbage),
        ),
        ("current", t.current, "current: the generation in use", None),
        ("warn", t.warn, "a warning", None),
        (
            "accent",
            t.accent,
            "new, or not in the one before; also keys and links",
            None,
        ),
        (
            "muted",
            t.muted,
            "unused, not here, or a root that frees nothing alone",
            None,
        ),
    ]
}

fn symbols(t: &Theme) -> Topic {
    // Marks as wide as "+ − ~" line up their words with the shapes'.
    let shape = |s: &str, v: &str| {
        let pad = " ".repeat(MARK_WIDTH.saturating_sub(s.width()).max(1));
        Body::Line(Line::from(vec![
            Span::styled(format!("{s}{pad}"), t.heading()),
            Span::raw(v.to_string()),
        ]))
    };
    // Without colour, the map's fills for its three states, and nothing
    // for the colours that have none.
    let swatch = |c: Color, v: &str, fill: Option<State>| {
        let key = match (t.color, fill) {
            (true, _) => Span::styled(format!("{:MARK_WIDTH$}", "██"), Style::new().fg(c)),
            (false, Some(f)) => Span::raw(format!("{:MARK_WIDTH$}", f.fill().repeat(2))),
            (false, None) => Span::raw(" ".repeat(MARK_WIDTH)),
        };
        Body::Line(Line::from(vec![key, Span::raw(v.to_string())]))
    };
    let mut body = vec![Body::Text("Shape: what it is.".into())];
    body.extend(SHAPES.iter().map(|(s, v)| shape(s, v)));
    body.push(Body::Text("Colour: how it's doing, on any shape.".into()));
    body.extend(colours(t).into_iter().map(|(_, c, v, f)| swatch(c, v, f)));
    body.push(Body::Text("Marks:".into()));
    body.extend(MARKS.iter().map(|(s, v)| shape(s, v)));
    Topic {
        title: "Symbols and colours".into(),
        body,
    }
}

fn all_keys(t: &Theme, nixos: bool) -> Topic {
    let pages = match nixos {
        true => (
            "1-5  tab  shift-tab",
            "home, installed, generations, space, config",
        ),
        false => ("1-4  tab  shift-tab", "home, installed, generations, space"),
    };
    let keys: &[(&str, &str)] = &[
        ("↑ ↓  j k", "move"),
        ("PgUp PgDn", "move a page (g G  home end: top / bottom)"),
        ("ctrl-d ctrl-u", "move half a page"),
        ("⏎  →  l", "open, or go down to what it needs"),
        ("esc ←  h  ⌫", "back"),
        pages,
        ("w", "why this is here"),
        ("W", "why the one marked with d needs this"),
        ("f", "what removing this root frees"),
        (
            "a",
            "direct or all needs; on why, shortest route or every one; on Clean up, tick \
             every older generation, or none",
        ),
        (
            "d",
            "compare: d on a generation or store path, then on another, any page (d on \
             the first again forgets it)",
        ),
        ("x", "clean up"),
        ("space", "tick or untick, on Clean up"),
        ("e", "open or close every group, on Config"),
        ("b", "what building this takes"),
        ("/", "filter the list"),
        ("o", "sort it another way"),
        ("s", "search your store, and all of nixpkgs"),
        (
            "u",
            "get the latest nixpkgs list: for search, and what packages are for",
        ),
        ("c", "the Nix commands for here"),
        (
            "y",
            "copy the store path, or the package's or setting's name",
        ),
        ("i", "show or hide the inspector"),
        ("m", "show or hide the map"),
        ("shift ↑↓  J K", "scroll the inspector"),
        ("r", "refresh (also automatic)"),
        (
            ":",
            "go to a page by name: :why ripgrep, :needs firefox, :compare 6 7, :q; :theme then ↑↓ to see each theme",
        ),
        (
            "mouse",
            "click a page's name to go to it; a row or a box of the map to pick it, again for what Enter does; in help, a menu or the : line, what's clicked is taken; wheel to move; shift-drag selects text (Option in iTerm2, Fn in Terminal.app)",
        ),
        ("?", "this help"),
        ("q  ctrl-c", "quit"),
    ];
    Topic {
        title: "All keys".into(),
        body: keys
            .iter()
            .map(|(k, v)| Body::Line(key_line(t, k, v)))
            .collect(),
    }
}

/// `rebuild`: what rebuilds this machine's config, with sudo. Also how
/// many of them, at the start, are about Nix rather than nix-trek.
fn topics(
    t: &Theme,
    d: Option<&Loaded>,
    hist: &[Profile],
    view: &View,
    rebuild: &str,
) -> (Vec<Topic>, usize) {
    let mut v = match d {
        None => vec![],
        Some(d) => match view {
            // "frees alone … (4 paths, 1 recipe)": say what a recipe is.
            View::Home => vec![store(d), generation(hist), root(d), garbage(d), recipe()],
            View::Installed if d.system.nixos => {
                vec![who_asked(), add_remove(d, rebuild), not_all(d), profile()]
            }
            View::Installed => vec![add_remove(d, rebuild), not_all(d), profile()],
            View::Space => vec![root(d), garbage(d), frees(d), store(d), recipe()],
            // Their sizes count recipes too.
            View::Generations => vec![
                generation(hist),
                profile(),
                going_back(d),
                frees(d),
                recipe(),
            ],
            View::AllRoots | View::Category(_) => {
                vec![root(d), frees(d), generation(hist), recipe()]
            }
            View::Group(..) | View::Shared | View::Frees(..) => vec![frees(d), root(d), garbage(d)],
            View::Next => vec![updating(d), previewing(), nixpkgs(), generation(hist)],
            View::Config => vec![options(), config_files(), changing(rebuild), inputs()],
            View::Compare(..) => vec![generation(hist), going_back(d)],
            View::Diff(..) => vec![closure(), store(d)],
            View::Cleanup => vec![
                garbage(d),
                what_stays(d),
                boot_menu(d),
                frees(d),
                generation(hist),
                recipe(),
            ],
            View::Garbage => vec![garbage(d), root(d)],
            View::Why(_) => vec![kept_or_used(), root(d)],
            View::Needs(_) | View::NeedsAll(_) => {
                vec![closure(), only_via(), run_or_build(), recipe()]
            }
            View::Build(..) => vec![recipe(), run_or_build()],
            View::Search(_) => vec![nixpkgs(), getting(d), store(d), recipe()],
        },
    };
    let about_nix = v.len();
    v.push(symbols(t));
    v.push(all_keys(t, d.is_none_or(|d| d.system.nixos)));
    v.extend(d.and_then(cant_see));
    (v, about_nix)
}

/// "What nix-trek can't see right now", when there is something.
fn cant_see(d: &Loaded) -> Option<Topic> {
    let limits = report::limits(d);
    let lines = limits.iter().map(|l| match l {
        // Not a flag here: a row of the app.
        report::Limit::HiddenRoots { count, .. } if d.can_name_programs() => format!(
            "{}: the list of roots, under space, can name them",
            crate::cli::hidden_roots(*count)
        ),
        l => crate::cli::limit_text(l),
    });
    (!limits.is_empty()).then(|| {
        text(
            &format!("What nix-trek can't see right now ({})", limits.len()),
            lines.collect(),
        )
    })
}

/// Words wrapped to `w` columns.
pub fn wrap(s: &str, w: usize) -> Vec<String> {
    wrap_words(s.split_whitespace(), w)
}

/// The same, keeping every space: for a command or a path, which must read
/// as it is.
pub fn wrap_exact(s: &str, w: usize) -> Vec<String> {
    wrap_words(s.split(' '), w)
}

fn wrap_words<'a>(words: impl Iterator<Item = &'a str>, w: usize) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    // `None` until something is on the line: a word may be empty.
    let mut line: Option<String> = None;
    let w = w.max(1);
    for word in words {
        // A path longer than a line breaks where it must.
        let mut word = word.to_string();
        let long = word.width() > w;
        while word.width() > w {
            out.extend(line.take());
            let (head, rest) = split_at_width(&word, w);
            out.push(head.to_string());
            word = rest.to_string();
        }
        if long && word.is_empty() {
            continue;
        }
        match &mut line {
            Some(l) if l.width() + 1 + word.width() <= w => {
                l.push(' ');
                l.push_str(&word);
            }
            _ => out.extend(line.replace(word)),
        }
    }
    out.extend(line);
    out
}

/// The most of `s` that fits in `w` columns, and the rest. At least one
/// letter, however wide, so that breaking a word always gets somewhere.
pub(super) fn split_at_width(s: &str, w: usize) -> (&str, &str) {
    use unicode_width::UnicodeWidthChar;
    let mut used = 0;
    for (i, c) in s.char_indices() {
        used += c.width().unwrap_or(0);
        if used > w && i > 0 {
            return s.split_at(i);
        }
    }
    (s, "")
}

pub fn draw(f: &mut Frame, app: &mut App, area: Rect) {
    let t = app.theme;
    let view = app.level().view.clone();
    let rebuild = commands::rebuild("switch", app.config.as_ref(), app.machine());
    // Until the system is read, as most run it: not as root.
    let rebuild = match app.data.as_deref() {
        Some(d) => commands::sudo(&d.system, &rebuild),
        None => format!("sudo {rebuild}"),
    };
    let (topics, about_nix) = topics(&t, app.data.as_deref(), &app.history, &view, &rebuild);
    let nixos = app.data.as_ref().is_none_or(|d| d.system.nixos);
    let keys = super::keys::page_keys(app, area.width, true);
    let from_a_path = app.level().narrow.from.is_some();
    let Some(h) = &mut app.help else { return };
    h.open.resize(topics.len(), false);
    h.selected = h.selected.min(topics.len().saturating_sub(1));

    let w = 76.min(area.width.saturating_sub(4));
    let inner = w.saturating_sub(4) as usize;
    let (title, about) = match (&view, from_a_path) {
        // From a path (`W`): the route from it, not the roots.
        (View::Why(_), true) => (
            "why it needs this",
            "Why the path at the top needs this one: the shortest route from it, and \
             with a, every route. What keeps this is w's page.",
        ),
        _ => page(&view, nixos),
    };
    // What nix-trek is, and that looking changes nothing: first, on every
    // page, for whoever opened help to find out.
    let mut lines: Vec<Line> = wrap(&intro(), inner).into_iter().map(Line::from).collect();
    lines.push(Line::from(""));
    lines.push(Line::from(Span::styled(
        format!("this page: {title}"),
        t.heading(),
    )));
    lines.extend(wrap(about, inner).into_iter().map(Line::from));
    lines.push(Line::from(""));
    // Every key this page has, from the same table as the key bar. What a
    // key does goes on under itself, not under the keys.
    let wrap_line = super::inspector::wrap_line;
    // Moving, help and quitting go without saying (and are under "All keys").
    let said = |k: &&super::keys::Key| !matches!(k.key, "↑↓" | "?" | "q");
    lines.extend(keys.iter().filter(said).flat_map(|k| {
        let l = key_line(&t, k.key, &k.help);
        let indent = l.spans[0].content.width();
        wrap_line(l, inner, indent)
    }));
    // Moving one row needs no saying; the top, the bottom and a page do,
    // as nothing on screen shows them.
    let far = key_line(&t, "g G", "top, bottom (home, end); PgUp PgDn a page");
    let indent = far.spans[0].content.width();
    lines.extend(wrap_line(far, inner, indent));
    h.spans.clear();
    // Each topic's heading, by its line: where a click opens it.
    let mut titles: Vec<(usize, usize)> = Vec::new();
    for (i, topic) in topics.into_iter().enumerate() {
        // Each heading over its topics, where there are any.
        let heading = match i {
            0 if about_nix > 0 => Some("new to Nix?"),
            i if i == about_nix => Some("about nix-trek"),
            _ => None,
        };
        if let Some(heading) = heading {
            lines.push(Line::from(""));
            lines.push(Line::from(Span::styled(heading, t.heading())));
        }
        let start = lines.len();
        titles.push((start, i));
        let open = h.open[i];
        let title = Line::from(vec![
            Span::styled(if open { "▾ " } else { "▸ " }, t.accent()),
            Span::raw(format!(
                "{:<w$}",
                ellipsize(&topic.title, inner.saturating_sub(2)),
                w = inner.saturating_sub(2)
            )),
        ]);
        lines.push(if i == h.selected {
            title.patch_style(t.selected())
        } else {
            title
        });
        if open {
            for b in topic.body {
                match b {
                    Body::Text(s) => {
                        if lines.len() > start + 1 {
                            lines.push(Line::from(""));
                        }
                        let rows = wrap(&s, inner.saturating_sub(4));
                        lines.extend(rows.into_iter().map(|r| Line::from(format!("  {r}"))));
                    }
                    Body::Line(mut l) => {
                        // A key or a mark, then what it means: that goes
                        // on under itself.
                        let mark = match l.spans.len() {
                            0 | 1 => 0,
                            _ => l.spans[0].content.width(),
                        };
                        l.spans.insert(0, Span::raw("  "));
                        lines.extend(wrap_line(l, inner, 2 + mark));
                    }
                }
            }
            lines.push(Line::from(""));
        }
        // The introduction counts as part of the first topic, so going up
        // to it brings the introduction back.
        h.spans
            .push((if i == 0 { 0 } else { start }, lines.len() - 1));
    }

    // As tall as the text, up to the screen; taller text scrolls.
    let height = (lines.len() as u16 + 3).min(area.height.saturating_sub(2));
    let shown = height.saturating_sub(3) as usize;
    h.height = shown;
    if let Some(&(start, end)) = h.spans.get(h.selected) {
        if end - start < shown {
            // The whole topic fits: show all of it.
            h.offset = h.offset.clamp((end + 1).saturating_sub(shown), start);
        } else {
            h.offset = h.offset.clamp(start, end + 1 - shown);
        }
    }
    h.offset = h.offset.min(lines.len().saturating_sub(shown));
    let more = lines.len() > h.offset + shown;
    let mut body: Vec<Line> = lines.into_iter().skip(h.offset).take(shown).collect();
    body.resize(shown, Line::from(""));
    body.push(Line::from(vec![
        Span::styled("↑↓", t.accent()),
        Span::styled(" choose  ", t.muted()),
        Span::styled("⏎", t.accent()),
        Span::styled(" read  ", t.muted()),
        Span::styled("esc", t.accent()),
        Span::styled(
            match more {
                true => format!(" close   {}", super::ui::more_below("↓")),
                false => " close".into(),
            },
            t.muted(),
        ),
    ]));
    let popup = Rect {
        x: area.x + (area.width - w) / 2,
        y: area.y + (area.height - height) / 2,
        width: w,
        height,
    };
    f.render_widget(Clear, popup);
    let block = super::ui::block(
        &t,
        Line::from(Span::styled(format!(" help: {title} "), t.accent())),
    );
    let inside = block.inner(popup);
    f.render_widget(Paragraph::new(body).block(block), popup);
    let offset = h.offset;
    app.hits.push((popup, super::app::Hit::Over));
    for (line, i) in titles {
        if (offset..offset + shown).contains(&line) {
            let y = inside.y + (line - offset) as u16;
            let at = Rect {
                y,
                height: 1,
                ..inside
            };
            app.hits.push((at, super::app::Hit::HelpTopic(i)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wrapping_goes_by_columns() {
        let path = "/homes/me/项目/很长的名字的文件夹/result";
        for w in [1, 5, 20, 40] {
            let lines = wrap(path, w);
            assert!(
                lines.iter().all(|l| l.width() <= w.max(2)),
                "{w}: {lines:?}"
            );
            assert_eq!(lines.concat(), path);
            assert_eq!(wrap_exact(path, w).concat(), path);
        }
        assert_eq!(wrap("中", 1), ["中"]);
        assert_eq!(wrap("a b  c", 20), ["a b c"]);
        assert!(wrap("", 10).is_empty());
    }

    #[test]
    fn what_a_cleanup_can_tick_isnt_said_to_stay() {
        let t = what_stays(&trek_core::fixture::loaded());
        let Body::Text(never) = &t.body[0] else {
            panic!()
        };
        // Projects are ticked on the same page.
        assert!(!never.contains("result"), "{never}");
        let Body::Text(unless) = &t.body[1] else {
            panic!()
        };
        assert!(unless.contains("links your builds") && unless.ends_with("unless you tick them."));
    }

    #[test]
    fn only_nixos_is_said_to_keep_the_booted_system() {
        let mut l = trek_core::fixture::loaded();
        let first = |l: &Loaded| match &what_stays(l).body[0] {
            Body::Text(s) => s.clone(),
            _ => panic!(),
        };
        l.system.nixos = true;
        assert!(first(&l).contains("booted"));
        l.system.nixos = false;
        let s = first(&l);
        assert!(!s.contains("booted") && s.ends_with("never goes."), "{s}");
    }

    #[test]
    fn hidden_roots_are_named_by_a_row_not_a_flag() {
        let mut l = trek_core::fixture::loaded();
        l.ctx.read_proc = true;
        l.roots.iter_mut().take(2).for_each(|r| r.hidden = true);
        let t = cant_see(&l).unwrap();
        let Body::Text(hidden) = &t.body[0] else {
            panic!()
        };
        assert!(
            hidden.contains("roots hidden: the list of roots"),
            "{hidden}"
        );
        assert!(!hidden.contains("sudo"), "{hidden}");
        assert_eq!(crate::cli::hidden_roots(1), "1 running-program root hidden");
    }

    #[test]
    fn one_hidden_root_is_one() {
        let mut l = trek_core::fixture::loaded();
        for (i, r) in l.roots.iter_mut().enumerate() {
            r.hidden = i == 0;
        }
        let t = root(&l);
        let said: Vec<&str> = t
            .body
            .iter()
            .filter_map(|b| match b {
                Body::Text(s) => Some(s.as_str()),
                _ => None,
            })
            .collect();
        assert!(
            said.contains(&"One of them is a running program Nix can't name here."),
            "{said:?}"
        );
    }

    #[test]
    fn all_keys_has_them_all() {
        let t = all_keys(&Theme::new(false, false), true);
        let keys: Vec<String> = t
            .body
            .iter()
            .filter_map(|b| match b {
                Body::Line(l) => Some(l.spans[0].content.to_string()),
                _ => None,
            })
            .collect();
        let has = |k: &str| keys.iter().any(|s| s.split_whitespace().any(|w| w == k));
        for k in "w W f a d x b / o s c y i r q u e ? space".split(' ') {
            assert!(has(k), "{k}: {keys:?}");
        }
    }

    #[test]
    fn all_keys_says_what_a_and_y_do_on_every_page() {
        let t = all_keys(&Theme::new(false, false), true);
        let said = |k: &str| -> String {
            let line = t.body.iter().find_map(|b| match b {
                Body::Line(l) if l.spans[0].content.trim() == k => Some(l.to_string()),
                _ => None,
            });
            line.unwrap_or_default()
        };
        // `a` ticks on the cleanup page and changes the route on why.
        let a = said("a");
        assert!(a.contains("older generation") && a.contains("route"), "{a}");
        // `y` copies a setting's or a package's name where there's no path.
        let y = said("y");
        assert!(y.contains("setting") && y.contains("package"), "{y}");
    }

    #[test]
    fn a_wide_key_is_kept_apart_from_what_it_does() {
        let t = Theme::new(false, false);
        for nixos in [true, false] {
            for b in all_keys(&t, nixos).body {
                let Body::Line(l) = b else { continue };
                let key = l.spans[0].content.to_string();
                assert!(key.ends_with("  "), "{l}");
                assert!(key.width() >= KEY_WIDTH, "{l}");
            }
        }
        // Short ones keep the column.
        assert_eq!(
            key_line(&t, "w", "why").to_string(),
            format!("{:11}why", "w")
        );
        let l = key_line(&t, "shift ↑↓  J K", "scroll").to_string();
        assert_eq!(l, "shift ↑↓  J K  scroll");
    }

    #[test]
    fn the_next_generations_shape_is_explained() {
        let t = Theme::new(false, false);
        let next = super::super::update::next_row(&t, 80);
        let shape = next.spans[0].content.trim().to_string();
        let lines: Vec<String> = symbols(&t)
            .body
            .iter()
            .filter_map(|b| match b {
                Body::Line(l) => Some(l.to_string()),
                _ => None,
            })
            .collect();
        assert!(
            lines.iter().any(|l| l.starts_with(&shape)),
            "{shape}: {lines:?}"
        );
    }

    /// Every colour a shape is drawn in, on any page, is one the legend
    /// explains: "the colour says how it's doing, on any shape".
    #[test]
    fn the_legend_explains_every_colour_a_shape_is_drawn_in() {
        let t = Theme::new(true, true);
        let swatches: Vec<ratatui::style::Color> = symbols(&t)
            .body
            .iter()
            .filter_map(|b| match b {
                Body::Line(l) if l.spans[0].content.starts_with("██") => l.spans[0].style.fg,
                _ => None,
            })
            .collect();
        let mut drawn: Vec<(char, ratatui::style::Color)> = Vec::new();
        for m in super::super::symbols::every_page() {
            if !drawn.contains(&(m.glyph, m.fg)) {
                drawn.push((m.glyph, m.fg));
            }
        }
        // The walk reaches every shape.
        for g in "◆●○◉◌■".chars() {
            assert!(drawn.iter().any(|d| d.0 == g), "{g}: {drawn:?}");
        }
        for (g, c) in drawn {
            assert!(swatches.contains(&c), "{g} in {c:?}, not in {swatches:?}");
        }
    }

    #[test]
    fn without_colour_the_swatches_are_the_maps_fills() {
        let t = symbols(&Theme::new(false, false));
        let lines: Vec<String> = t
            .body
            .iter()
            .filter_map(|b| match b {
                Body::Line(l) => Some(l.to_string()),
                _ => None,
            })
            .collect();
        for want in [
            "▓▓    kept",
            "▒▒    shared",
            "░░    garbage",
            "      current",
        ] {
            assert!(
                lines.iter().any(|l| l.starts_with(want)),
                "{want}: {lines:?}"
            );
        }
    }

    #[test]
    fn a_command_keeps_its_spaces() {
        let cmd = "$ rm '/homes/me/two  spaces/result'";
        assert_eq!(wrap_exact(cmd, 80), [cmd]);
        // Each break takes the one space it is made at, and no more.
        let lines = wrap_exact(cmd, 20);
        assert!(lines.iter().all(|l| l.width() <= 20), "{lines:?}");
        assert_eq!(lines.join(" "), cmd);
    }
}
