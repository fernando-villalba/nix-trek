//! The next generation, before you make it: what an update would change.
//! Working it out is `trek_core::update`'s job.

use ratatui::text::{Line, Span};
use trek_core::format::{ago, ellipsize, plural};
use trek_core::history::package;
use trek_core::installed::{Origin, Place};
use trek_core::load::now;
use trek_core::update::{self, Change, Check, Kind, Preview, Target};
use unicode_width::UnicodeWidthStr;

use super::app::{App, Link, Msg, Row, View};
use super::help::wrap;
use super::theme::Theme;

/// What is known so far. Nothing is looked for until asked.
#[derive(Default)]
pub struct Update {
    pub check: Option<Result<Check, String>>,
    checking: bool,
    /// The target being read, by name.
    reading: Option<String>,
    /// What came of the ones read, by name.
    read: Vec<(String, Result<Preview, String>)>,
    /// The one on screen.
    shown: Option<String>,
    /// Goes up when the system changes: an answer about the one before is
    /// thrown away.
    round: u64,
}

impl Update {
    pub fn busy(&self) -> bool {
        self.checking || self.reading.is_some()
    }

    fn targets(&self) -> &[Target] {
        match &self.check {
            Some(Ok(c)) => &c.targets,
            _ => &[],
        }
    }

    fn result(&self, name: &str) -> Option<&Result<Preview, String>> {
        self.read.iter().find(|r| r.0 == name).map(|r| &r.1)
    }

    /// The target whose changes are listed.
    pub fn target(&self) -> Option<&Target> {
        let name = self.shown.as_ref()?;
        self.targets().iter().find(|t| t.name == *name)
    }

    fn preview(&self) -> Option<&Preview> {
        self.result(self.shown.as_ref()?)?.as_ref().ok()
    }

    /// Which of a flake's machines the one on screen is about.
    pub fn machine(&self) -> Option<&str> {
        self.preview()?.machine.as_deref()
    }

    pub fn change(&self, i: usize) -> Option<&Change> {
        self.preview()?.changes.get(i)
    }

    /// Starts over: the system isn't what it was.
    pub fn reset(&mut self) {
        *self = Update {
            round: self.round + 1,
            ..Update::default()
        };
    }
}

pub enum Answer {
    Check(Result<Check, String>),
    Preview(String, Result<Preview, String>),
}

impl App {
    /// "next", on the generations page: shows the page, and looks for
    /// something newer the first time.
    pub fn open_next(&mut self) {
        self.push(View::Next);
        if self.update.check.is_none() {
            self.look_for_update();
        }
    }

    pub fn look_for_update(&mut self) {
        let Some(config) = self.config.clone() else {
            return;
        };
        if self.update.busy() {
            return;
        }
        self.update.reset();
        self.update.checking = true;
        self.rebuild_rows();
        if self.offline {
            return;
        }
        let (tx, round) = (self.tx.clone(), self.update.round);
        std::thread::spawn(move || {
            let r = Answer::Check(update::check(&config));
            let _ = tx.send(Msg::Update(round, Box::new(r)));
        });
    }

    /// Has Nix read the config against a target, or shows what came of it.
    pub fn preview_update(&mut self, target: usize) {
        let (Some(config), Some(Ok(check))) = (self.config.clone(), self.update.check.clone())
        else {
            return;
        };
        let Some(target) = check.targets.get(target).cloned() else {
            return;
        };
        let name = target.name.clone();
        if matches!(self.update.result(&name), Some(Ok(_))) {
            self.update.shown = Some(name);
            return self.rebuild_rows();
        }
        if self.update.busy() {
            return;
        }
        self.update.read.retain(|r| r.0 != name);
        self.update.shown = Some(name.clone());
        self.update.reading = Some(name.clone());
        self.rebuild_rows();
        if self.offline {
            return;
        }
        let (tx, round) = (self.tx.clone(), self.update.round);
        std::thread::spawn(move || {
            let r = update::preview(&config, &check, &target);
            let _ = tx.send(Msg::Update(round, Box::new(Answer::Preview(name, r))));
        });
    }

    pub fn on_update(&mut self, round: u64, a: Answer) {
        if round != self.update.round {
            return;
        }
        // Stay on the same row; a first answer starts at the top.
        let on = match a {
            Answer::Check(_) => None,
            Answer::Preview(..) => self.selected_row().cloned(),
        };
        match a {
            Answer::Check(c) => {
                self.update.checking = false;
                self.update.check = Some(c);
            }
            Answer::Preview(name, p) => {
                self.update.reading = None;
                self.update.read.push((name, p));
            }
        }
        self.rebuild_rows();
        if self.level().view == View::Next {
            let mut rows = self.level().rows.iter();
            let at = rows.position(|r| Some(r) == on.as_ref());
            self.move_to(at.unwrap_or(0));
        }
    }
}

pub fn rows(u: &Update, places: &[Place]) -> Vec<Row> {
    let mut rows = Vec::new();
    let check = match &u.check {
        None => {
            rows.push(Row::divider("what you could update to", ""));
            rows.push(Row::Link(Link::LookForUpdate));
            return rows;
        }
        Some(Err(e)) => {
            rows.push(Row::divider("what you could update to", ""));
            rows.push(Row::Said(e.clone()));
            rows.push(Row::Link(Link::LookForUpdate));
            return rows;
        }
        Some(Ok(c)) => c,
    };
    rows.push(Row::divider("the nixpkgs you have", ""));
    let h = &check.have;
    let mut have: Vec<String> = Vec::new();
    have.push(match (&h.channel, &h.input) {
        (Some(c), _) => c.clone(),
        (None, Some(i)) => i.url.clone(),
        (None, None) => "not one nix-trek knows the name of".into(),
    });
    have.extend(h.revision.as_ref().map(|r| r.chars().take(12).collect()));
    have.extend(h.date.map(|d| ago(now().saturating_sub(d))));
    rows.push(Row::Note(have.join(" · ")));
    if check.latest == Some(true) {
        rows.push(Row::Note(match check.ended {
            true => "▲ that release gets no more updates".into(),
            false => "✓ that's the latest".into(),
        }));
    }
    rows.push(Row::Note(String::new()));
    if check.targets.is_empty() {
        if check.latest != Some(true) {
            rows.push(Row::Note("no telling if there is a newer one".into()));
        }
    } else {
        rows.push(Row::divider("what you could update to", ""));
        rows.extend((0..check.targets.len()).map(|i| Row::Link(Link::Preview(i))));
    }
    rows.push(Row::Link(Link::LookForUpdate));

    let Some(name) = &u.shown else { return rows };
    match u.result(name) {
        None => {}
        Some(Err(e)) => {
            rows.push(Row::Note(String::new()));
            rows.push(Row::Said(e.clone()));
        }
        Some(Ok(p)) => rows.extend(changes(p, places)),
    }
    rows
}

fn changes(p: &Preview, places: &[Place]) -> Vec<Row> {
    let mut rows = Vec::new();
    let here = |name: &str| {
        let mut items = places.iter().flat_map(|p| &p.items);
        items.find(|i| i.name == name).and_then(|i| i.path)
    };
    if !p.problems.is_empty() {
        rows.push(Row::Note(String::new()));
        rows.push(Row::divider("your config wouldn't build with it yet", ""));
        rows.extend(p.problems.iter().cloned().map(Row::Said));
    }
    if let Some((old, new)) = &p.kernel {
        rows.push(Row::Note(String::new()));
        rows.push(Row::Note(format!(
            "▲ needs a restart: kernel {old} → {new}"
        )));
    }
    for (yours, title) in [
        (Some(true), "your system config"),
        (Some(false), "came with NixOS"),
        (None, "new, or not known to be yours"),
    ] {
        let mut changed: Vec<usize> = (0..p.changes.len())
            .filter(|&i| p.changes[i].yours == yours)
            .collect();
        // The ones you would look for first: those you named, and those
        // with the most to change.
        changed.sort_by_key(|&i| {
            let c = &p.changes[i];
            let named = matches!(c.origin, Some(Origin::Listed { .. }));
            (!named, !c.major())
        });
        let same = match yours {
            Some(true) => p.yours_same,
            // All of them, when nobody knows which are yours.
            _ => p.same - p.yours_same,
        };
        let known = p.changes.iter().any(|c| c.yours.is_some());
        let title = match yours {
            None if !known => "packages",
            _ => title,
        };
        let counted = yours.is_some() == known;
        let same = if counted { same } else { 0 };
        if changed.is_empty() && same == 0 {
            continue;
        }
        let all = changed.len() + same;
        let note = match changed.len() {
            0 => format!("none of {all} would change"),
            n => format!("{n} of {all} would change"),
        };
        rows.push(Row::Note(String::new()));
        rows.push(Row::divider(title, &note));
        rows.extend(
            changed
                .into_iter()
                .map(|i| Row::Change(i, here(&p.changes[i].name))),
        );
    }
    if !p.warnings.is_empty() {
        rows.push(Row::Note(String::new()));
        rows.push(Row::divider("NixOS would warn you", ""));
        rows.extend(p.warnings.iter().cloned().map(Row::Said));
    }
    rows
}

/// "nixos-26.11" → "NixOS 26.11".
fn release_name(t: &Target) -> String {
    match t.name.split_once('-') {
        Some((_, v)) => format!("NixOS {v}"),
        None => t.name.clone(),
    }
}

/// The row that previews a target.
pub fn target_row(app: &App, i: usize, w: usize) -> Line<'static> {
    let t = &app.theme;
    let u = &app.update;
    let Some(target) = u.targets().get(i) else {
        return Line::default();
    };
    let what = match target.kind {
        Kind::Release => format!("{}, a newer release", release_name(target)),
        Kind::Unstable => "unstable, newest but less tested".into(),
        Kind::Latest => format!("the latest {}", target.name),
    };
    let spinner = super::ui::SPINNER[app.spinner % super::ui::SPINNER.len()];
    let (mark, style, note) = if u.reading.as_ref() == Some(&target.name) {
        (spinner, t.accent(), "reading your config against it…")
    } else {
        match u.result(&target.name) {
            Some(Ok(_)) if u.shown.as_ref() == Some(&target.name) => ("▾", t.accent(), ""),
            Some(Ok(_)) => ("▸", t.accent(), ""),
            Some(Err(_)) => ("→", t.accent(), "try again"),
            None => ("→", t.accent(), "see what would change"),
        }
    };
    let what_w = what.width();
    Line::from(vec![
        Span::styled(format!("  {mark} "), style),
        Span::styled(what, t.heading()),
        // All of it, or none.
        Span::styled(
            match what_w + note.width() + 7 <= w {
                true => format!("   {note}"),
                false => String::new(),
            },
            t.muted(),
        ),
    ])
}

pub fn look_label(app: &App) -> String {
    let u = &app.update;
    if u.checking {
        let s = super::ui::SPINNER[app.spinner % super::ui::SPINNER.len()];
        return format!("  {s} asking what the latest is…");
    }
    match u.check {
        None => "  → look for something newer".into(),
        Some(_) => "  → look again".into(),
    }
}

/// "↑ git   2.51.2 → 2.53.0"
pub fn change_row(t: &Theme, c: &Change, w: usize) -> Line<'static> {
    let (mark, style) = match (&c.old, &c.new) {
        (None, _) => ("+", t.live()),
        (_, None) => ("−", t.garbage()),
        _ => ("↑", t.current()),
    };
    let col = (w * 3 / 8).clamp(14, 30);
    let name = ellipsize(&c.name, col);
    let gap = col + 2 - name.width();
    let mut spans = vec![
        Span::styled(format!("  {mark} "), style),
        Span::raw(name),
        Span::raw(" ".repeat(gap)),
    ];
    let room = w.saturating_sub(col + 6);
    let mut s = versions(c);
    let major = c.major() && s.width() + 7 <= room;
    s = ellipsize(&s, room);
    spans.push(Span::styled(s, t.muted()));
    if major {
        spans.push(Span::styled("  major", t.warn()));
    }
    Line::from(spans)
}

fn versions(c: &Change) -> String {
    let v = |v: &Option<String>| match v.as_deref() {
        None | Some("") => "—".to_string(),
        Some(v) => v.to_string(),
    };
    match (&c.old, &c.new) {
        (None, _) => format!("new, {}", v(&c.new)),
        (_, None) => format!("{}, gone", v(&c.old)),
        _ => format!("{} → {}", v(&c.old), v(&c.new)),
    }
}

// --- the inspector ---------------------------------------------------------------

pub fn change_card(t: &Theme, c: &Change, w: usize) -> Vec<Line<'static>> {
    let mut out = vec![
        Line::from(Span::styled(c.name.clone(), t.heading())),
        Line::from(""),
    ];
    let mut row = |k: &str, v: &Option<String>, none: &str| {
        let v = match v.as_deref() {
            None => none.to_string(),
            Some("") => "no version".into(),
            Some(v) => v.to_string(),
        };
        out.push(super::inspector::kv(t, k, v));
    };
    row("now", &c.old, "not here");
    row("after", &c.new, "gone");
    out.push(Line::from(""));
    let mut say = |s: &str| out.extend(text(t, s, w));
    match (&c.old, &c.new) {
        (None, _) => say("The update would add it."),
        (_, None) => say("The update would take it out."),
        _ if c.major() => {
            say("The first number changes, which often means something works differently.")
        }
        _ => {}
    }
    match c.yours {
        Some(true) if c.origin.is_none() => say("Your config asks for it."),
        Some(false) if c.origin.is_none() => say("NixOS adds it, rather than your config."),
        _ => {}
    }
    if let Some(o) = &c.origin {
        let why = o.long().into_iter();
        out.extend(why.map(|(k, v)| super::inspector::kv(t, k, v)));
    }
    out
}

fn text(t: &Theme, s: &str, w: usize) -> Vec<Line<'static>> {
    let style = t.muted();
    let lines = wrap(s, w).into_iter();
    lines.map(|l| Line::from(Span::styled(l, style))).collect()
}

/// A few paragraphs.
fn paras(t: &Theme, all: &[&str], w: usize) -> Vec<Line<'static>> {
    let mut out = Vec::new();
    for p in all {
        if !out.is_empty() {
            out.push(Line::from(""));
        }
        out.extend(text(t, p, w));
    }
    out
}

pub fn next_card(app: &App, w: usize) -> Vec<Line<'static>> {
    let t = &app.theme;
    let enter = match app.update.check {
        None => "Press Enter to check for updates",
        Some(_) => "Press Enter to see what you could update to",
    };
    let mut out = vec![Line::from(Span::styled(enter, t.heading())), Line::from("")];
    out.extend(paras(
        t,
        &[
            "The generation an update would make, before you make it: which packages would change, and to what.",
            "Looking builds and installs nothing, and changes none of your files.",
        ],
        w,
    ));
    out
}

pub fn look_card(t: &Theme, w: usize) -> Vec<Line<'static>> {
    paras(
        t,
        &["Asks channels.nixos.org what the latest nixpkgs is. A few small requests."],
        w,
    )
}

pub fn target_card(app: &App, i: usize, w: usize) -> Vec<Line<'static>> {
    let t = &app.theme;
    let Some(target) = app.update.targets().get(i) else {
        return vec![];
    };
    let mut out = vec![Line::from(Span::styled(target.name.clone(), t.heading()))];
    if let Some(r) = &target.revision {
        let r: String = r.chars().take(12).collect();
        out.push(Line::from(Span::styled(format!("commit {r}"), t.muted())));
    }
    out.push(Line::from(""));
    if target.kind == Kind::Unstable {
        out.extend(paras(
            t,
            &[
                "Where the next NixOS release is made. Packages get here within days, and it never ends, but things break more often.",
                "Going back can be awkward: some apps change their data in ways an older version can't read.",
            ],
            w,
        ));
        out.push(Line::from(""));
    }
    if let Some(Ok(p)) = app.update.result(&target.name) {
        out.push(super::inspector::kv(t, "now", p.old_version.clone()));
        out.push(super::inspector::kv(t, "after", p.new_version.clone()));
        let n = plural(p.changes.len() as u64, "package", "packages");
        out.push(super::inspector::kv(t, "would change", n));
        out.push(Line::from(""));
        out.extend(text(
            t,
            "To make the update yourself: c has the commands.",
            w,
        ));
        return out;
    }
    out.extend(paras(
        t,
        &[
            "Downloads that nixpkgs, about 40 MB, unless it's here already. Then Nix reads your config against it. It can take a minute.",
            "Nothing is built or installed, and none of your files are changed. It leaves a copy of nixpkgs in the store, about 200 MiB, which the next cleanup takes.",
        ],
        w,
    ));
    out
}

/// What something said, in full.
pub fn said_card(s: &str, w: usize) -> Vec<Line<'static>> {
    wrap(s, w).into_iter().map(Line::from).collect()
}

/// For the map: the packages that would change, as they are now.
pub fn changing(app: &App) -> Vec<u32> {
    let Some(p) = app.update.preview() else {
        return vec![];
    };
    let changed = |n: &str| p.changes.iter().any(|c| c.name == n);
    let items = app.places.iter().flat_map(|p| &p.items);
    let mut v: Vec<u32> = items
        .filter(|i| changed(&package(&i.name).0) || changed(&i.name))
        .flat_map(|i| i.paths.iter().copied())
        .collect();
    v.sort_unstable();
    v.dedup();
    v
}

/// The row that leads here.
pub fn next_row(t: &Theme, w: usize) -> Line<'static> {
    let what = "what an update would change";
    let room = w.saturating_sub(15);
    Line::from(vec![
        Span::styled("  ◌ ", t.accent()),
        Span::styled(format!("{:<11}", "next"), t.heading()),
        Span::styled(ellipsize(what, room), t.muted()),
    ])
}
