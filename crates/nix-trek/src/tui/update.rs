//! The next generation, before you make it: what a rebuild or an update
//! would change.
//! Working it out is `trek_core::update`'s job.

use ratatui::text::{Line, Span};
use std::collections::BTreeSet;
use trek_core::cost::{self, Cost};
use trek_core::format::{ago, bytes, ellipsize, plural};
use trek_core::history::package;
use trek_core::installed::{Item, Place};
use trek_core::load::now;
use trek_core::progress::{Phase, Progress};
use trek_core::rebuild::{OnChange, Piece, PieceKind, What};
use trek_core::update::{self, Change, Check, Kind, Outcome, Preview, Sized, Target};
use unicode_width::UnicodeWidthStr;

use super::app::{App, Fold, Link, Msg, Row, View};
use super::help::wrap;
use super::inspector::CardLine;
use super::theme::Theme;

/// What is known so far. Nothing is looked for until asked.
#[derive(Default)]
pub struct Update {
    pub check: Option<Result<Check, String>>,
    checking: bool,
    /// The target being read, by name.
    reading: Option<String>,
    /// How reading it is going: its download, then Nix reading.
    progress: Option<std::sync::Arc<Progress>>,
    /// What came of the ones read, by name.
    read: Vec<(String, Result<Preview, String>)>,
    /// The one on screen.
    shown: Option<String>,
    /// The one whose cost is being worked out, and what came of it, by
    /// name.
    costing: Option<String>,
    costs: Vec<(String, Result<Cost, String>)>,
    /// Counts the costs asked for: an answer to an older question, about
    /// a config read again since, is thrown away.
    cost_asked: u64,
    /// Goes up when the system changes: an answer about the one before is
    /// thrown away.
    round: u64,
    /// `r` was pressed on another page while something was being worked
    /// out: it starts over once nothing is.
    stale: bool,
}

impl Update {
    /// Which cost was asked for last.
    #[cfg(test)]
    pub fn cost_asked(&self) -> u64 {
        self.cost_asked
    }

    pub fn busy(&self) -> bool {
        self.checking || self.reading.is_some() || self.costing.is_some()
    }

    /// What is being worked out, to say why something else waits: Nix
    /// doing two at once only makes both slower.
    fn busy_with(&self) -> Option<&'static str> {
        if self.checking {
            Some("wait: still checking for updates")
        } else {
            self.busy_reading()
        }
    }

    /// What Nix is reading a config for, if anything: working out a cost
    /// waits for that, not for a look for updates.
    fn busy_reading(&self) -> Option<&'static str> {
        if self.reading.is_some() {
            Some("wait for the one being read: one is read at a time")
        } else if self.costing.is_some() {
            Some("wait: still working out what it would take")
        } else {
            None
        }
    }

    /// A rebuild is always there to preview; the rest, once found.
    pub(super) fn targets(&self) -> Vec<Target> {
        let mut v = vec![Target::rebuild()];
        if let Some(Ok(c)) = &self.check {
            v.extend(c.targets.iter().cloned());
        }
        v
    }

    fn result(&self, name: &str) -> Option<&Result<Preview, String>> {
        self.read.iter().find(|r| r.0 == name).map(|r| &r.1)
    }

    /// Changes when what is listed does.
    pub fn shown_key(&self) -> (Option<&str>, usize) {
        let changes = self.preview().map_or(0, |p| p.changes.len());
        (self.shown.as_deref(), changes)
    }

    /// The `i`th there is to preview (`Link::Preview(i)`).
    pub fn target_at(&self, i: usize) -> Option<Target> {
        self.targets().get(i).cloned()
    }

    /// The target whose changes are listed.
    pub fn target(&self) -> Option<Target> {
        let name = self.shown.as_ref()?;
        self.targets().into_iter().find(|t| t.name == *name)
    }

    /// The preview on screen: made whole, at every depth, once working out
    /// its cost has seen everything that would change.
    pub fn preview(&self) -> Option<&Preview> {
        if let Some(Ok(c)) = self.cost()
            && let Some(w) = &c.whole
        {
            return Some(w);
        }
        self.result(self.shown.as_ref()?)?.as_ref().ok()
    }

    /// A target's preview, whole once its cost is worked out: what every
    /// count of it says, so the row, the card and the list agree.
    pub fn best(&self, name: &str) -> Option<&Preview> {
        let whole = self.costs.iter().find(|c| c.0 == name);
        if let Some((_, Ok(c))) = whole
            && let Some(w) = &c.whole
        {
            return Some(w);
        }
        self.result(name)?.as_ref().ok()
    }

    /// How many packages working out a target's cost found would change
    /// beyond its preview `p`, when it couldn't make it whole: the list
    /// shows them after the preview's own, so its counts take them in.
    fn more_changes(&self, name: &str, p: &Preview) -> usize {
        let Some((_, Ok(c))) = self.costs.iter().find(|c| c.0 == name) else {
            return 0;
        };
        if c.whole.is_some() {
            return 0;
        }
        let said: BTreeSet<&str> = p.changes.iter().map(|c| c.name.as_str()).collect();
        let more = c.dependencies.iter();
        more.filter(|d| !said.contains(d.name.as_str())).count()
    }

    /// The preview as Nix first read it, before the cost was worked out.
    pub fn first_preview(&self) -> Option<&Preview> {
        self.result(self.shown.as_ref()?)?.as_ref().ok()
    }

    pub fn cost(&self) -> Option<&Result<Cost, String>> {
        let name = self.shown.as_ref()?;
        self.costs.iter().find(|c| c.0 == *name).map(|c| &c.1)
    }

    /// Which of a flake's machines the one on screen is about.
    pub fn machine(&self) -> Option<&str> {
        self.preview()?.machine.as_deref()
    }

    pub fn change(&self, i: usize) -> Option<&Change> {
        let changes = &self.preview()?.changes;
        match i.checked_sub(changes.len()) {
            None => changes.get(i),
            // Beyond the preview's own: what working out its cost found,
            // when it couldn't be made whole.
            Some(j) => {
                let c = self.cost()?.as_ref().ok()?;
                c.whole.is_none().then(|| c.dependencies.get(j))?
            }
        }
    }

    pub fn piece(&self, i: usize) -> Option<&Piece> {
        self.preview()?.rebuild.as_ref()?.pieces.get(i)
    }

    /// Starts over: the system isn't what it was.
    pub fn reset(&mut self) {
        *self = Update {
            round: self.round + 1,
            ..Update::default()
        };
    }

    /// Starts over, or, while something is being worked out, once it's
    /// done: forgotten, Nix would go on working at it, and another could
    /// start beside it.
    pub fn reset_when_done(&mut self) {
        if self.busy() {
            self.stale = true;
        } else {
            self.reset();
        }
    }

    /// Starts over if a reset waited for the work under way, now done.
    fn catch_up(&mut self) {
        if self.stale && !self.busy() {
            self.reset();
        }
    }
}

pub enum Answer {
    /// The target, by name, and which question it answers.
    /// Boxed, as is a preview: much bigger than a check.
    Cost(String, u64, Box<Result<Cost, String>>),
    Check(Result<Check, String>),
    Preview(String, Box<Result<Preview, String>>),
}

impl Answer {
    /// A target's preview, boxed.
    pub fn preview(name: String, r: Result<Preview, String>) -> Answer {
        Answer::Preview(name, Box::new(r))
    }

    /// What a target costs, boxed.
    pub fn cost(name: String, asked: u64, r: Result<Cost, String>) -> Answer {
        Answer::Cost(name, asked, Box::new(r))
    }
}

impl App {
    /// The package a row of changes is about, on the page on screen.
    pub fn change(&self, i: usize) -> Option<&Change> {
        match self.compared_here() {
            Some(c) => c.preview.changes.get(i),
            None => self.update.change(i),
        }
    }

    pub fn piece(&self, i: usize) -> Option<&Piece> {
        match self.compared_here() {
            Some(c) => c.preview.rebuild.as_ref()?.pieces.get(i),
            None => self.update.piece(i),
        }
    }

    /// "next", on the generations page: shows the page, and looks for
    /// something newer the first time.
    pub fn open_next(&mut self) {
        self.push(View::Next);
        self.update.catch_up();
        if self.update.check.is_none() {
            self.look_for_update();
        }
    }

    pub fn look_for_update(&mut self) {
        let Some(config) = self.config.clone() else {
            return;
        };
        if let Some(why) = self.update.busy_with() {
            return self.toast(why.into());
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
        let Some(config) = self.config.clone() else {
            return;
        };
        let Some(target) = self.update.targets().get(target).cloned() else {
            return;
        };
        let check = match &self.update.check {
            Some(Ok(c)) => c.clone(),
            _ => Check::default(),
        };
        let name = target.name.clone();
        // A config can be edited again at any time.
        let again = target.kind == Kind::Rebuild;
        if matches!(self.update.result(&name), Some(Ok(_))) && !again {
            self.update.shown = Some(name);
            self.rebuild_rows();
            return self.cost_if_unknown();
        }
        // One at a time: Nix reading two configs at once only makes both
        // slower.
        if let Some(other) = &self.update.reading {
            let said = match other == &name {
                true => "it's being read already",
                false => "wait for the one being read: one is read at a time",
            };
            return self.toast(said.into());
        }
        if self.update.checking && !again {
            return self.toast("wait: still checking for updates".into());
        }
        self.update.read.retain(|r| r.0 != name);
        // The cost being worked out is of the config before, or of what
        // isn't on screen any more: its answer is let go. So is the one
        // worked out: made whole, it would stand for the preview, listing
        // the old changes until the new ones come.
        self.update.costing = None;
        self.update.costs.retain(|c| c.0 != name);
        self.update.shown = Some(name.clone());
        self.update.reading = Some(name.clone());
        self.rebuild_rows();
        if self.offline {
            return;
        }
        let (tx, round) = (self.tx.clone(), self.update.round);
        let progress = std::sync::Arc::new(Progress::default());
        self.update.progress = Some(progress.clone());
        std::thread::spawn(move || {
            let r = update::preview_with(&config, &check, &target, &progress);
            let _ = tx.send(Msg::Update(round, Box::new(Answer::preview(name, r))));
        });
    }

    /// Once the changes are listed, what they would take, unasked: it
    /// takes a while, so it comes after them, not before.
    fn cost_if_unknown(&mut self) {
        let u = &self.update;
        let wanted = u.preview().is_some_and(|p| p.takes_nothing().is_none())
            && u.cost().is_none()
            && u.costing.is_none()
            && u.reading.is_none()
            // A refresh waits to start over: it would be thrown away.
            && !u.stale;
        if wanted {
            self.work_out_cost();
        }
    }

    /// Works out what the previewed change would take.
    pub fn work_out_cost(&mut self) {
        let (Some(config), Some(target)) = (self.config.clone(), self.update.target()) else {
            return;
        };
        if let Some(why) = self.update.busy_reading() {
            return self.toast(why.into());
        }
        let name = target.name.clone();
        self.update.costs.retain(|c| c.0 != name);
        self.update.costing = Some(name.clone());
        self.update.cost_asked += 1;
        let asked = self.update.cost_asked;
        self.rebuild_rows();
        if self.offline {
            return;
        }
        let check = match &self.update.check {
            Some(Ok(c)) => c.clone(),
            _ => Check::default(),
        };
        let Some(here) = self.data.clone() else {
            return;
        };
        let machine = self.update.machine().map(String::from);
        let preview = self.update.first_preview().cloned();
        let (tx, round) = (self.tx.clone(), self.update.round);
        std::thread::spawn(move || {
            let r = cost::cost(
                &config,
                &check,
                &target,
                machine.as_deref(),
                &here,
                preview.as_ref(),
            );
            let _ = tx.send(Msg::Update(round, Box::new(Answer::cost(name, asked, r))));
        });
    }

    pub fn on_update(&mut self, round: u64, a: Answer) {
        if round != self.update.round {
            return;
        }
        // Stay on the same row, unless it was the one that asked.
        let on = self
            .selected_row()
            .filter(|r| **r != Row::Link(Link::LookForUpdate))
            .cloned();
        match a {
            Answer::Check(c) => {
                self.update.checking = false;
                self.update.check = Some(c);
            }
            Answer::Cost(name, asked, c) => {
                if asked != self.update.cost_asked || self.update.costing.is_none() {
                    return;
                }
                self.update.costing = None;
                self.update.costs.push((name, *c));
            }
            Answer::Preview(name, p) => {
                // What it costs may be something else now.
                self.update.costs.retain(|c| c.0 != name);
                self.update.reading = None;
                self.update.read.push((name, *p));
            }
        }
        if self.update.shown.is_some() {
            self.cost_if_unknown();
        }
        // A reset that waited is done now, unless the page is on screen:
        // what it shows stays until it's opened again.
        if self.level().view != View::Next {
            self.update.catch_up();
        }
        self.rebuild_rows();
        if self.level().view == View::Next {
            let mut rows = self.level().rows.iter();
            let at = rows.position(|r| Some(r) == on.as_ref());
            match at {
                Some(at) => self.move_to(at),
                None if on.is_none() => self.move_to(0),
                // It made way for its answer: near enough.
                None => {}
            }
        }
    }
}

pub fn rows(u: &Update, places: &[Place], others: &[String], open: &BTreeSet<Fold>) -> Vec<Row> {
    let mut rows = Vec::new();
    let check = u.check.as_ref().and_then(|c| c.as_ref().ok());
    if let Some(check) = check {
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
        if let Some(a) = check.assumed() {
            rows.push(Row::Note(format!("▲ {a}")));
        }
        match (check.latest, check.ended) {
            (_, true) => rows.push(Row::Note("▲ that release gets no more updates".into())),
            (Some(true), _) => rows.push(Row::Note("✓ that's the latest".into())),
            (None, _) if check.targets.is_empty() => {
                rows.push(Row::Note("no telling if there is a newer one".into()));
            }
            _ => {}
        }
        rows.push(Row::Note(String::new()));
    }
    rows.push(Row::divider("preview changes", "nothing gets installed"));
    rows.extend((0..u.targets().len()).map(|i| Row::Link(Link::Preview(i))));
    if let Some(Err(e)) = &u.check {
        rows.push(Row::Said(e.clone()));
    }
    // The one thing here that isn't a preview.
    rows.push(Row::Note(String::new()));
    rows.push(Row::Link(Link::LookForUpdate));

    let Some(name) = &u.shown else { return rows };
    match u.result(name) {
        None => {}
        Some(Err(e)) => {
            rows.push(Row::Note(String::new()));
            rows.push(Row::Said(e.clone()));
        }
        Some(Ok(p)) => {
            if p.rebuild.is_none() && !others.is_empty() {
                rows.push(Row::Note(String::new()));
                rows.push(Row::Note(format!(
                    "only nixpkgs moves: not {}",
                    others.join(", ")
                )));
            }
            rows.extend(costs(u, p));
            let cost = u.cost().and_then(|c| c.as_ref().ok());
            // Made whole, it holds everything itself, rebuilds included.
            let (p, more) = match cost.and_then(|c| c.whole.as_ref()) {
                Some(w) => (w, (&[][..], 0, &[][..])),
                None => (
                    p,
                    cost.map_or((&[][..], 0, &[][..]), |c| {
                        (&c.dependencies[..], c.rebuilt, &c.rebuilt_names[..])
                    }),
                ),
            };
            rows.extend(changes_and(p, places, false, more, open));
        }
    }
    rows
}

/// What the one on screen would take.
fn costs(u: &Update, p: &Preview) -> Vec<Row> {
    // Nothing to do, or nothing that can be done.
    if p.takes_nothing().is_some() {
        return vec![];
    }
    let mut rows = vec![
        Row::Note(String::new()),
        Row::divider("what it would download and build", ""),
    ];
    match u.cost() {
        None => rows.push(Row::Link(Link::Cost)),
        Some(Err(e)) => {
            rows.push(Row::Said(e.clone()));
            rows.push(Row::Link(Link::Cost));
        }
        Some(Ok(c)) => {
            let mut fact = |label: &'static str, value: String| rows.push(Row::Fact(label, value));
            let sources = c.sources.len() as u64;
            let elsewhere = plural(sources, "file from elsewhere", "files from elsewhere");
            fact(
                "download",
                match (c.downloads, sources) {
                    (0, 0) => "nothing".into(),
                    (_, 0) => bytes(c.download_bytes),
                    (0, _) => format!("{elsewhere}, size unknown"),
                    _ => format!("{} and {elsewhere}", bytes(c.download_bytes)),
                },
            );
            fact(
                "disk space",
                match c.after_cleanup_bytes {
                    Some(a) if a < c.disk_bytes => format!("{} at first", bytes(c.disk_bytes)),
                    _ => bytes(c.disk_bytes),
                },
            );
            if let Some(a) = c.after_cleanup_bytes.filter(|a| *a < c.disk_bytes) {
                fact(
                    "after cleanup",
                    match a {
                        0 => "no more than now".into(),
                        _ => format!("about {} more than now", bytes(a)),
                    },
                );
                // Why that can be far more than the system grows.
                if c.old_kept_bytes > 0 {
                    fact(
                        "old versions",
                        format!(
                            "{} stay ({})",
                            bytes(c.old_kept_bytes),
                            c.old_kept_by
                                .iter()
                                .map(|k| k.short())
                                .collect::<Vec<_>>()
                                .join(", ")
                        ),
                    );
                }
            }
            // Only when it's getting tight.
            if let Some(f) = c.free_bytes.filter(|f| *f < c.disk_bytes * 2) {
                fact("free now", bytes(f));
            }
            fact(
                "to compile",
                match c.compile.len() as u64 {
                    0 => "nothing".into(),
                    n => plural(n, "package", "packages"),
                },
            );
            if !c.fits() {
                rows.push(Row::Said(
                    "There isn't room for it. x cleans up.".to_string(),
                ));
            }
            rows.extend(c.compile.iter().map(|n| {
                Row::Said(format!(
                    "{n}: this machine would compile it. No cache has it ready-made: it may not \
                     be free software, you may have changed it, or it may be too new. Something \
                     small takes minutes; a browser or a kernel takes hours."
                ))
            }));
        }
    }
    rows
}

/// "download      325 MiB". The value is a few words ("5.0 MiB and 1
/// file from elsewhere"), so a narrow row cuts it at a word; the card
/// has it whole.
pub fn fact_row(t: &Theme, label: &str, value: &str, w: usize) -> Line<'static> {
    Line::from(vec![
        Span::styled(format!("  {label:<15}"), t.muted()),
        Span::raw(trek_core::format::cut_words(value, w.saturating_sub(17))),
    ])
}

/// What one of those means.
pub fn fact_card(t: &Theme, label: &str, value: &str, w: usize) -> Vec<CardLine<'static>> {
    let what: &[&str] = match label {
        "download" => &[
            "What Nix would fetch. Anything you have already isn't counted.",
            "What no cache has, such as a program's own download or the source code of what is compiled, comes from elsewhere: its size isn't known until it's fetched, so only how many files there are is said, and the disk space leaves them out.",
        ],
        "disk space" => &[
            "What it adds to the disk. The versions you have now stay beside the new ones, so that you can go back.",
            "Anything you have already isn't counted, and what you could clean up now makes no difference to it.",
        ],
        "after cleanup" => &[
            "About how much more the store would take once you delete your old generations and clean up (x): what arrives, less the old versions that go then. You can't go back to them any more.",
            "What is only needed for the update itself goes too. What this machine builds has no size until it's built, so it's guessed from the same thing in your system now.",
        ],
        "old versions" => &[
            "Old versions the update replaces that other roots keep too: a profile, a build's link, a dev shell. Deleting old generations doesn't free them, so the store grows by more than the system does.",
            "The space page shows what keeps them; removing those roots frees them.",
        ],
        "size" => &[
            "What the system takes with everything it needs, now and after the update, as `nix store diff-closures` adds it up.",
            "Not how much the store grows: the old versions stay until a cleanup, and longer while other roots keep them. \"after cleanup\" says how much.",
            "What this machine would build has no size until it's built: it counts as big as the same thing in your system now, or isn't counted when there's nothing like it (an update from a channel builds nixpkgs' own source, 200 MiB and more).",
        ],
        "free now" => &["Room left on the disk your store is on."],
        _ => &[
            "What no cache has ready-made, so that this machine would have to make it from source code. Something small takes minutes; a browser or a kernel takes hours.",
        ],
    };
    let mut out = vec![
        CardLine::heading(Span::styled(format!("{label}: {value}"), t.heading())),
        CardLine::from(""),
    ];
    out.extend(paras(t, what, w));
    out
}

/// The row that works out what the one on screen would take: asking
/// only while it's this one's being worked out; another's comes first.
pub fn cost_label(app: &App) -> String {
    let u = &app.update;
    match u.costing.is_some() && u.costing == u.shown {
        true => format!("  {} asking Nix…", spinner(app)),
        false => "  → work out what it would download and compile".into(),
    }
}

pub fn cost_card(t: &Theme, w: usize) -> Vec<CardLine<'static>> {
    paras(
        t,
        &[
            "Asks Nix what it would take: how much to download, and what no cache has ready-made, so that this machine would have to compile it. It's worked out by itself once the changes are listed.",
            "Nothing is downloaded or built. It takes from ten seconds to a few minutes, and leaves recipes in the store as garbage, a few MiB.",
        ],
        w,
    )
}

impl App {
    /// The fold of the selected row of changes, if it is one.
    fn change_fold(&self) -> Option<Fold> {
        match self.selected_row()? {
            Row::Brings(i) => Some(Fold::Brought(self.change(*i)?.name.clone())),
            Row::Rebuilt(s) => Some(Fold::Rebuilt(s.clone())),
            Row::Elsewhere => Some(Fold::Elsewhere),
            _ => None,
        }
    }

    /// One of everything else that changed in the store, between the
    /// generations on screen.
    pub fn elsewhere(&self, j: usize) -> Option<&Change> {
        self.shown_preview()?.more.get(j)
    }

    /// The changes on screen: two generations', or an update's.
    pub fn shown_preview(&self) -> Option<&Preview> {
        match self.compared_here() {
            Some(c) => Some(&c.preview),
            None => self.update.preview(),
        }
    }

    /// Enter on "▸ 38 more it needs" or the rebuilt row: opens or closes it.
    pub(super) fn flip_change_fold(&mut self) {
        let Some(f) = self.change_fold() else { return };
        if !self.folds.remove(&f) {
            self.folds.insert(f);
        }
        self.rebuild_rows();
    }

    /// ←: closes the selected open row of changes; on what is listed under
    /// one, goes up to it. False when there is nothing of the kind.
    pub(super) fn close_change_fold(&mut self) -> bool {
        if self.change_fold().is_some_and(|f| self.folds.contains(&f)) {
            self.flip_change_fold();
            return true;
        }
        let at = self.level().selected;
        let rows = &self.level().rows;
        let up = match rows.get(at) {
            Some(Row::Brought(i, _)) => {
                let i = *i;
                rows[..at].iter().rposition(|r| *r == Row::Brings(i))
            }
            Some(Row::RebuiltOne(_)) => rows[..at]
                .iter()
                .rposition(|r| matches!(r, Row::Rebuilt(_))),
            Some(Row::ElsewhereOne(_)) => rows[..at].iter().rposition(|r| *r == Row::Elsewhere),
            _ => None,
        };
        match up {
            Some(i) => {
                self.move_to(i);
                true
            }
            None => false,
        }
    }
}

/// `past`: they are there already, between two generations.
#[cfg(test)]
pub fn changes(p: &Preview, places: &[Place], past: bool) -> Vec<Row> {
    changes_and(p, places, past, (&[], 0, &[]), &BTreeSet::new())
}

/// The same, with `more` that would change too (what working out the cost
/// found, numbered after `p`'s own), how many would only be rebuilt and
/// their names; and the rows that are `open`, listing what they count.
pub fn changes_and(
    p: &Preview,
    places: &[Place],
    past: bool,
    (more, rebuilt, rebuilt_names): (&[Change], usize, &[String]),
    open: &BTreeSet<Fold>,
) -> Vec<Row> {
    let mut rows = Vec::new();
    // What a rebuild or an update would change is the system's: a profile's
    // package of the same name is another thing.
    let mine = trek_core::installed::your_names(places);
    let places = places.iter().filter(|p| past || p.kind.running_system());
    // The path a row opens: what is installed now, which a preview
    // changes from. Between two generations, only if what's installed now
    // is the newer one's version: else it's neither of the two compared.
    let here = |c: &Change| {
        let mut items = places.clone().flat_map(|p| &p.items);
        let is = |i: &&Item| match past {
            // A store name without a version (cowsay-quiet) can't say
            // which one it is: the name has to do.
            true => match c.new.as_deref() {
                Some("") => true,
                v => v == Some(i.version.as_str()),
            },
            false => c.old.is_some(),
        };
        items
            .find(|i| i.name == c.name && is(i))
            .and_then(|i| i.path)
    };
    let changed_word = if past { "changed" } else { "would change" };
    let rebuild = p.rebuild.as_ref();
    if let Some(r) = rebuild {
        let s = match r.applied {
            Some(true) if past => "✓ exactly the same",
            Some(true) => "✓ nothing to rebuild: it's all running",
            _ => "",
        };
        if !s.is_empty() {
            rows.push(Row::Note(String::new()));
            rows.push(Row::Note(s.into()));
        }
        // Long: a row of its own, whole in the inspector.
        if p.outcome() == Outcome::Unnamed {
            rows.push(Row::Note(String::new()));
            rows.push(Row::Said(format!(
                "{} {UNNAMED}",
                match past {
                    true => "They differ, but in nothing nix-trek can name:",
                    false => "Something would change that nix-trek can't name:",
                }
            )));
        }
        if !r.unknown_to_git.is_empty() {
            rows.push(Row::Note(String::new()));
            rows.push(Row::divider("Nix leaves these out", ""));
            rows.extend(r.unknown_to_git.iter().map(|f| {
                Row::Said(format!(
                    "{f}: Git doesn't know this file, and Nix only takes the ones it does. \
                     To add it: git add {}",
                    trek_core::commands::quote(f)
                ))
            }));
        }
    }
    if !p.problems.is_empty() {
        rows.push(Row::Note(String::new()));
        rows.push(Row::divider(p.would_not_build(), ""));
        rows.extend(p.problems.iter().cloned().map(Row::Said));
    }
    if !p.inputs.is_empty() {
        rows.push(Row::Note(String::new()));
        let n = plural(p.inputs.len() as u64, "input", "inputs");
        rows.push(Row::divider("what updating your flake moves", &n));
        let w = p.inputs.iter().map(|m| m.name.width()).max().unwrap_or(0);
        rows.extend(
            p.inputs
                .iter()
                .map(|m| Row::Note(format!("{:<w$}  {}", m.name, m.newer()))),
        );
    }
    if let Some((old, new)) = &p.kernel {
        rows.push(Row::Note(String::new()));
        rows.push(Row::Note(match past {
            true => format!("the kernel: {old} → {new}"),
            false => format!("▲ needs a restart: kernel {old} → {new}"),
        }));
    }
    if rebuild.is_some_and(|r| r.applied == Some(true)) {
        return rows;
    }
    // What the system takes with all it needs, as diff-closures would
    // sum it: a fact of its own, not to be read as what the store gains.
    // Between two generations that are both here, a line says it.
    match past {
        true => rows.extend(p.closure_words().map(Row::Note)),
        false => {
            let resized = p.closure_bytes_before.zip(p.closure_bytes_after);
            if let Some((b, a)) = resized {
                rows.push(Row::Fact("size", trek_core::format::resized(b, a)));
                // Under the number, where a narrow window keeps it whole.
                if let Some(s) = p.size_leaves_out() {
                    rows.push(Row::Note(format!("{:15}{s}", "")));
                }
            }
        }
    }
    // Your packages first, then everything else; each in order of name.
    let n = p.changes.len();
    let said: BTreeSet<&str> = p.changes.iter().map(|c| c.name.as_str()).collect();
    let all = p.changes.iter().enumerate().chain(
        more.iter()
            .enumerate()
            .map(|(j, c)| (n + j, c))
            .filter(|(_, c)| !said.contains(c.name.as_str())),
    );
    let is_yours = |c: &Change| update::is_yours(&p.changes, c, mine.as_ref());
    let known = mine.is_some() || p.changes.iter().any(|c| c.yours.is_some());
    let (mut yours, mut rest): (Vec<_>, Vec<_>) = all.partition(|(_, c)| is_yours(c));
    for v in [&mut yours, &mut rest] {
        v.sort_by(|a, b| a.1.name.cmp(&b.1.name));
    }
    let sections = match known {
        true => vec![("your packages", yours), ("everything else", rest)],
        false => vec![("packages", rest)],
    };
    for (title, list) in sections {
        if list.is_empty() {
            continue;
        }
        let note = format!("{} {changed_word}", list.len());
        rows.push(Row::Note(String::new()));
        rows.push(Row::divider(title, &note));
        for (i, c) in list {
            let path = if c.dependency { None } else { here(c) };
            rows.push(Row::Change(i, path));
            // What came with it alone: a row that opens to list them.
            if !c.brought.is_empty() {
                rows.push(Row::Brings(i));
                if open.contains(&Fold::Brought(c.name.clone())) {
                    rows.extend((0..c.brought.len()).map(|j| Row::Brought(i, j)));
                }
            }
        }
    }
    let mut rebuilt_row = |said: String, names: &[String]| {
        let opened = open.contains(&Fold::Rebuilt(said.clone()));
        rows.push(Row::Rebuilt(said));
        if opened {
            rows.extend(names.iter().cloned().map(Row::RebuiltOne));
        }
    };
    if rebuilt > 0 {
        let said = format!(
            "and {} at the version you have, rebuilt",
            plural(rebuilt as u64, "package", "packages")
        );
        rebuilt_row(said, rebuilt_names);
    }
    if p.rebuilt > 0 {
        let said = format!(
            "and {} rebuilt at the same version: {} new",
            plural(p.rebuilt as u64, "package", "packages"),
            bytes(p.rebuilt_bytes)
        );
        rebuilt_row(said, &p.rebuilt_names);
    }
    // Everything else diff-closures lists, so nothing it names is missing.
    if !p.more.is_empty() {
        rows.push(Row::Elsewhere);
        if open.contains(&Fold::Elsewhere) {
            rows.extend((0..p.more.len()).map(Row::ElsewhereOne));
        }
    }
    for (kind, title) in [
        (PieceKind::Service, "services"),
        (PieceKind::File, "files in /etc"),
    ] {
        let Some(r) = rebuild.filter(|r| r.of(kind).next().is_some()) else {
            continue;
        };
        let note = format!("{} {changed_word}", r.of(kind).count());
        rows.push(Row::Note(String::new()));
        rows.push(Row::divider(title, &note));
        rows.extend(r.of(kind).map(|(i, _)| Row::Piece(i)));
    }
    if !p.warnings.is_empty() {
        rows.push(Row::Note(String::new()));
        rows.push(Row::divider("NixOS would warn you", ""));
        rows.extend(p.warnings.iter().cloned().map(Row::Said));
    }
    rows
}

/// What nix-trek can't name, when only that changes.
const UNNAMED: &str = "a user, a group or a startup script, say.";

/// "nixos-26.11" → "NixOS 26.11".
fn release_name(t: &Target) -> String {
    match t.name.split_once('-') {
        Some((_, v)) => format!("NixOS {v}"),
        None => t.name.clone(),
    }
}

/// What reading another nixpkgs may download: its source, compressed
/// (about 32 MB from channels.nixos.org, 44 MB from GitHub). In MiB, as
/// every other size: one unit family.
const NIXPKGS_DOWNLOAD: &str = "43 MiB";
const NIXPKGS_BYTES: u64 = 43 << 20;

/// How reading a target is going, longest first: a bar while it
/// downloads, measured against what the server says it will send (or, when
/// it doesn't say, about what nixpkgs is), then for how long Nix has been
/// reading, which it can't say more of.
pub(crate) fn progress_notes(
    progress: Option<&Progress>,
    kind: Kind,
) -> Vec<(String, &'static str)> {
    let (phase, secs) = progress.map_or((Phase::Reading, 0), Progress::now);
    let secs = match secs {
        0..2 => String::new(),
        s => format!(" {s} s"),
    };
    match phase {
        Phase::Downloading { done, total } => {
            let (part, of) = match total {
                Some(t) => (
                    done as f64 / t.max(1) as f64,
                    format!("{} of {}", bytes(done), bytes(t)),
                ),
                // Past what it was thought to be: only how much so far.
                None if done >= NIXPKGS_BYTES => (0.95, bytes(done)),
                None => (
                    (done as f64 / NIXPKGS_BYTES as f64).min(0.95),
                    format!("{} of about {}", bytes(done), bytes(NIXPKGS_BYTES)),
                ),
            };
            let bar = bar(part, 10);
            let what = match kind {
                Kind::Flake => "your inputs",
                _ => "nixpkgs",
            };
            vec![
                (format!("downloading {what}  {bar}  {of}"), ""),
                (format!("{bar}  {of}"), ""),
                (of, ""),
            ]
        }
        Phase::Reading if kind == Kind::Rebuild => vec![
            (format!("reading your config…{secs}"), ""),
            (format!("reading…{secs}"), ""),
        ],
        Phase::Reading => vec![
            (format!("reading your config against it…{secs}"), ""),
            (format!("reading…{secs}"), ""),
        ],
        Phase::Waiting if kind == Kind::Rebuild => {
            vec![(format!("reading your config…{secs}"), "")]
        }
        Phase::Waiting if kind == Kind::Flake => vec![(format!("getting your inputs…{secs}"), "")],
        Phase::Waiting => vec![(format!("getting that nixpkgs…{secs}"), "")],
    }
}

/// A bar `width` cells long, `part` (0 to 1) of it filled.
fn bar(part: f64, width: usize) -> String {
    // Full only when it is: rounded down.
    let filled = ((part.clamp(0.0, 1.0) * width as f64).floor() as usize).min(width);
    format!("{}{}", "█".repeat(filled), "░".repeat(width - filled))
}

/// The row that previews a target.
pub fn target_row(app: &App, i: usize, w: usize) -> Line<'static> {
    let t = &app.theme;
    let u = &app.update;
    let Some(target) = &u.targets().get(i).cloned() else {
        return Line::default();
    };
    let what = match target.kind {
        Kind::Rebuild => "your config edits".into(),
        Kind::Release => release_name(target),
        Kind::Unstable => "unstable".into(),
        Kind::Latest => format!("the latest {}", target.name),
        Kind::Flake => "your flake, every input updated".into(),
    };
    let spin = spinner(app);
    let shown = u.shown.as_ref() == Some(&target.name);
    // Its answer, since in a small window the rest is out of sight, in the
    // colour of what it came to; then, room allowing, what Enter does again.
    type Notes = Vec<(String, &'static str)>;
    let (mark, said, notes): (&str, ratatui::style::Style, Notes) =
        if u.reading.as_ref() == Some(&target.name) {
            let notes = progress_notes(u.progress.as_deref(), target.kind);
            (spin, t.muted(), notes)
        } else {
            let again = (target.kind == Kind::Rebuild).then_some(" · ⏎ looks again");
            match u.result(&target.name) {
                Some(Ok(p)) if shown => {
                    let p = u.best(&target.name).unwrap_or(p);
                    let (answer, said) = answer(t, p, u.more_changes(&target.name, p));
                    let both = again.map(|a| (answer.clone(), a));
                    ("▾", said, both.into_iter().chain([(answer, "")]).collect())
                }
                Some(Ok(_)) => ("▸", t.muted(), vec![]),
                Some(Err(_)) if shown => {
                    let answer = "▲ couldn't read it ↓".to_string();
                    let notes = vec![(answer.clone(), " · ⏎ tries again"), (answer, "")];
                    ("→", t.warn(), notes)
                }
                Some(Err(_)) => ("→", t.muted(), vec![("try again".into(), "")]),
                // Enter goes straight to it: the row says what it may fetch,
                // where the details aren't in sight.
                None if target.kind != Kind::Rebuild => (
                    "→",
                    t.muted(),
                    vec![(format!("looking downloads ~{NIXPKGS_DOWNLOAD}"), "")],
                ),
                None => ("→", t.muted(), vec![]),
            }
        };
    let what_w = what.width();
    // All of a note, or none.
    let note = notes
        .into_iter()
        .find(|(n, rest)| what_w + n.width() + rest.width() + 7 <= w);
    let (note, rest) = note.map_or((String::new(), ""), |(n, rest)| (format!("   {n}"), rest));
    Line::from(vec![
        Span::styled(format!("  {mark} "), t.accent()),
        Span::styled(what, t.heading()),
        Span::styled(note, said),
        Span::styled(rest, t.muted()),
    ])
}

/// What a preview came to, in a few words for its row ("4 changes ↓"),
/// and the colour of that.
/// `more`: packages its cost found would change too (`more_changes`).
fn answer(t: &Theme, p: &Preview, more: usize) -> (String, ratatui::style::Style) {
    let outcome = match p.outcome() {
        Outcome::Nothing | Outcome::Unnamed if more > 0 => Outcome::Listed,
        o => o,
    };
    match outcome {
        Outcome::WouldNotBuild => ("▲ wouldn't build ↓".into(), t.warn()),
        Outcome::Nothing if p.rebuild.is_some() => ("✓ nothing to change".into(), t.live()),
        Outcome::Nothing => ("✓ no package would change".into(), t.live()),
        Outcome::Unnamed => ("something changes ↓".into(), t.muted()),
        Outcome::Listed => {
            let pieces = p.rebuild.as_ref().map_or(0, |r| r.pieces.len());
            let n = p.changes.len() + more + pieces + usize::from(p.kernel.is_some());
            let s = format!("{} ↓", plural(n as u64, "change", "changes"));
            (s, t.muted())
        }
    }
}

pub fn look_label(app: &App) -> String {
    let u = &app.update;
    if u.checking {
        return format!("  {} asking what the latest is…", spinner(app));
    }
    match u.check {
        None => "  → check for updates".into(),
        Some(_) => "  → check for updates again".into(),
    }
}

/// The spinner's frame now.
fn spinner(app: &App) -> &'static str {
    super::ui::SPINNER[app.spinner % super::ui::SPINNER.len()]
}

/// The names' column of the rows of changes, so that what is listed
/// under a package lines up with it.
fn name_col(w: usize) -> usize {
    (w * 3 / 8).clamp(14, 30)
}

/// "~ git   2.51.2 → 2.53.0": `~`, as for a service, since a version can go down as well as up.
pub fn change_row(t: &Theme, c: &Change, w: usize) -> Line<'static> {
    let (mark, style) = match (&c.old, &c.new) {
        // Itself it stays: what's inside it changed.
        _ if c.via.is_some() => ("~", t.current()),
        // On disk already: not new, only now yours.
        (None, _) if c.was_there => ("•", t.live()),
        (None, _) => ("+", t.live()),
        (_, None) => ("−", t.garbage()),
        _ => ("~", t.current()),
    };
    let col = name_col(w);
    let name = ellipsize(&c.name, col);
    let gap = (col + 2).saturating_sub(name.width());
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
    let new = match c.was_there {
        true => "now yours",
        false => "new",
    };
    let s = match (&c.old, &c.new) {
        (None, Some(v)) if v.is_empty() => new.into(),
        (None, _) => format!("{new}, {}", v(&c.new)),
        (Some(old), None) if old.is_empty() => "gone".into(),
        (_, None) => format!("{}, gone", v(&c.old)),
        // A wrapper with no version whose insides changed.
        (Some(old), Some(new)) if old.is_empty() && new.is_empty() => "changed inside".into(),
        _ => format!("{} → {}", v(&c.old), v(&c.new)),
    };
    // Its own version stayed: these are what's inside it.
    let s = c.via_words().unwrap_or(s);
    match c.size_words() {
        Some(size) => format!("{s}, {size}"),
        None => s,
    }
}

/// "▸ 38 more it needs   72.4 MiB": what came, or went, with a package
/// alone; ▾ when its list is open below.
pub fn brings_row(t: &Theme, c: &Change, open: bool, w: usize) -> Line<'static> {
    let n = c.brought.len();
    let said = match c.new {
        Some(_) => format!("{n} more it needs"),
        None => format!("{n} it needed, gone with it"),
    };
    let total: u64 = c.brought.iter().filter_map(|b| b.bytes).sum();
    let col = name_col(w);
    let said = ellipsize(&said, col.saturating_sub(2));
    let gap = col.saturating_sub(said.width());
    Line::from(vec![
        Span::styled(if open { "    ▾ " } else { "    ▸ " }, t.accent()),
        Span::raw(said),
        Span::raw(" ".repeat(gap)),
        Span::styled(bytes(total), t.muted()),
    ])
}

/// "▸ 13 more store changes": the rest of what diff-closures lists.
pub fn elsewhere_row(t: &Theme, p: &Preview, open: bool, w: usize) -> Line<'static> {
    let n = p.more.len() as u64;
    let said = format!(
        "{}, without versions",
        plural(n, "more store change", "more store changes")
    );
    Line::from(vec![
        Span::styled(if open { "  ▾ " } else { "  ▸ " }, t.accent()),
        Span::raw(trek_core::format::cut_words(&said, w.saturating_sub(4))),
    ])
}

/// One of what a package brought, listed under it.
pub fn brought_row(t: &Theme, c: &Change, w: usize) -> Line<'static> {
    let mut line = change_row(t, c, w.saturating_sub(4));
    line.spans.insert(0, Span::raw("    "));
    line
}

/// One package rebuilt at the same version, listed under that row.
pub fn rebuilt_one_row(t: &Theme, name: &str, size: Option<&Sized>, w: usize) -> Line<'static> {
    let col = name_col(w);
    let name = ellipsize(name, col.saturating_sub(4));
    let gap = col.saturating_sub(name.width());
    let mut spans = vec![Span::styled("      ~ ", t.current()), Span::raw(name)];
    if let Some(s) = size.filter(|s| s.bytes_before != s.bytes_after) {
        spans.push(Span::raw(" ".repeat(gap)));
        let d = trek_core::format::delta(s.bytes_before, s.bytes_after);
        spans.push(Span::styled(d, t.muted()));
    }
    Line::from(spans)
}

pub(super) fn piece_mark(t: &Theme, p: &Piece) -> (&'static str, ratatui::style::Style) {
    match p.what {
        What::Added => ("+", t.live()),
        What::Removed => ("−", t.garbage()),
        What::Changed => ("~", t.current()),
    }
}

/// "~ nginx.service"
pub fn piece_row(t: &Theme, p: &Piece, w: usize) -> Line<'static> {
    let (mark, style) = piece_mark(t, p);
    Line::from(vec![
        Span::styled(format!("  {mark} "), style),
        Span::raw(ellipsize(&p.name, w.saturating_sub(4))),
    ])
}

// --- the inspector ---------------------------------------------------------------

/// `between`: what two that are being compared are called, older first.
pub fn change_card(
    t: &Theme,
    c: &Change,
    between: Option<(String, String)>,
    w: usize,
) -> Vec<CardLine<'static>> {
    let mut out = vec![
        CardLine::heading(Span::styled(c.name.clone(), t.heading())),
        CardLine::from(""),
    ];
    let mut row = |k: &str, v: &Option<String>, none: &str| {
        let v = match v.as_deref() {
            None => none.to_string(),
            Some("") => "no version".into(),
            Some(v) => v.to_string(),
        };
        out.push(super::inspector::kv(t, k, v));
    };
    match &between {
        Some((old, new)) => {
            row(&format!("in {old}"), &c.old, "not there");
            row(&format!("in {new}"), &c.new, "not there");
        }
        None => {
            row("now", &c.old, "not here");
            row("after", &c.new, "gone");
        }
    }
    if let Some(size) = c.size_detail() {
        out.push(super::inspector::kv(t, "size", size));
    }
    out.push(CardLine::from(""));
    let mut say = |s: &str| out.extend(text(t, s, w));
    match (&c.old, &c.new) {
        (None, _) | (_, None) if between.is_some() => {}
        (None, _) => say("It would be added."),
        (_, None) => say("It would be taken out."),
        _ if c.major() => {
            say("The first number changes, which often means something works differently.")
        }
        (Some(old), Some(new)) if old.is_empty() && new.is_empty() => say(
            "It has no version to compare, but what it's made of changes: a wrapper's \
             program, or a script's shell, say.",
        ),
        _ => {}
    }
    if c.was_there {
        say("It was on disk already, there for something else; now your config asks for it too.");
    }
    if !c.brought.is_empty() {
        let n = plural(c.brought.len() as u64, "package", "packages");
        say(&match c.new {
            Some(_) => format!(
                "{n} came with it, needed by it alone: the row under it lists them. \
                 The map lights them with it."
            ),
            None => format!("{n} went with it, needed by it alone: the row under it lists them."),
        });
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

pub fn piece_card(t: &Theme, p: &Piece, past: bool, w: usize) -> Vec<CardLine<'static>> {
    let name = match p.kind {
        PieceKind::Service => p.name.clone(),
        PieceKind::File => format!("/etc/{}", p.name),
    };
    let mut out = vec![
        CardLine::heading(Span::styled(name, t.heading())),
        CardLine::from(""),
    ];
    out.extend(text(
        t,
        match (p.kind, p.what) {
            (_, What::Added) if past => "Only the newer one has it.",
            (_, What::Removed) if past => "Only the older one has it.",
            (PieceKind::Service, What::Changed) if past => {
                "Both have it, but something it runs or is set to changed."
            }
            (PieceKind::File, What::Changed) if past => "Both have it, but what's in it changed.",
            (PieceKind::Service, What::Added) => "systemd doesn't have it. A rebuild would add it.",
            (PieceKind::Service, What::Removed) => "A rebuild would stop it and take it out.",
            (PieceKind::Service, What::Changed) => match p.on_change {
                Some(OnChange::Reload) => {
                    "Something it runs or is set to would change. If it's running, a rebuild \
                     has it read its settings again rather than restarting it."
                }
                Some(OnChange::Nothing) => {
                    "Something it runs or is set to would change, but a rebuild leaves it as \
                     it is: it changes when it next starts."
                }
                Some(OnChange::Restart) => {
                    "Something it runs or is set to would change, so a rebuild restarts it if \
                     it's running."
                }
                None => {
                    "Something it runs or is set to would change. If it's running, a rebuild \
                     may restart or reload it."
                }
            },
            (PieceKind::File, What::Added) => "Not there now. A rebuild would add it.",
            (PieceKind::File, What::Removed) => "A rebuild would take it out.",
            (PieceKind::File, What::Changed) => "A rebuild would change what's in it.",
        },
        w,
    ));
    out
}

pub fn text(t: &Theme, s: &str, w: usize) -> Vec<CardLine<'static>> {
    let style = t.muted();
    let lines = wrap(s, w).into_iter();
    lines
        .map(|l| CardLine::from(Span::styled(l, style)))
        .collect()
}

/// A few paragraphs.
fn paras(t: &Theme, all: &[&str], w: usize) -> Vec<CardLine<'static>> {
    let mut out = Vec::new();
    for p in all {
        if !out.is_empty() {
            out.push(CardLine::from(""));
        }
        out.extend(text(t, p, w));
    }
    out
}

pub fn next_card(app: &App, w: usize) -> Vec<CardLine<'static>> {
    let t = &app.theme;
    let enter = match app.update.check {
        None => "Press Enter to check for updates",
        Some(_) => "Press Enter to preview updates and changes",
    };
    let mut out = vec![
        CardLine::heading(Span::styled(enter, t.heading())),
        CardLine::from(""),
    ];
    out.extend(paras(
        t,
        &[
            "The generation you would get, before you make it: what your own edits would change, and what an update would.",
            "Looking builds and installs nothing, and changes none of your files.",
        ],
        w,
    ));
    out
}

pub fn look_card(t: &Theme, w: usize) -> Vec<CardLine<'static>> {
    paras(
        t,
        &["Asks channels.nixos.org what the latest nixpkgs is. A few small requests."],
        w,
    )
}

pub fn target_card(app: &App, i: usize, w: usize) -> Vec<CardLine<'static>> {
    let t = &app.theme;
    let Some(target) = &app.update.targets().get(i).cloned() else {
        return vec![];
    };
    let rebuild = target.kind == Kind::Rebuild;
    let name = match rebuild {
        true => "your config, as it is now".into(),
        false => target.name.clone(),
    };
    let mut out = vec![CardLine::heading(Span::styled(name, t.heading()))];
    if let Some(r) = &target.revision {
        let r: String = r.chars().take(12).collect();
        out.push(CardLine::from(Span::styled(
            format!("commit {r}"),
            t.muted(),
        )));
    }
    out.push(CardLine::from(""));
    if target.kind == Kind::Release {
        out.extend(paras(
            t,
            &[
                "A newer NixOS release. Its packages were updated and tested together, and then only get fixes: about seven months, until a month after the release that follows it.",
            ],
            w,
        ));
        out.push(CardLine::from(""));
    }
    if target.kind == Kind::Unstable {
        out.extend(paras(
            t,
            &[
                "The newest packages, but less tested. It's where the next NixOS release is made: packages get here within days, and it never ends, but things break more often.",
                "Going back can be awkward: some apps change their data in ways an older version can't read.",
            ],
            w,
        ));
        out.push(CardLine::from(""));
    }
    if let Some(Ok(p)) = app.update.result(&target.name) {
        let p = app.update.best(&target.name).unwrap_or(p);
        if p.rebuild.as_ref().is_some_and(|r| r.applied == Some(true)) {
            out.extend(text(t, "It gives exactly the system that is running.", w));
            return out;
        }
        if p.old_version != p.new_version {
            out.push(super::inspector::kv(t, "now", p.old_version.clone()));
            out.push(super::inspector::kv(t, "after", p.new_version.clone()));
        }
        let more = app.update.more_changes(&target.name, p);
        if p.outcome() == Outcome::Unnamed && more == 0 {
            out.extend(text(
                t,
                &format!("Something would change that nix-trek can't name: {UNNAMED}"),
                w,
            ));
        } else {
            let n = plural((p.changes.len() + more) as u64, "package", "packages");
            out.push(super::inspector::kv(t, "would change", n));
            for (kind, one, many) in [
                (PieceKind::Service, "service", "services"),
                (PieceKind::File, "file in /etc", "files in /etc"),
            ] {
                let n = p.rebuild.as_ref().map_or(0, |r| r.of(kind).count() as u64);
                if n > 0 {
                    out.push(super::inspector::kv(t, "", plural(n, one, many)));
                }
            }
        }
        out.push(CardLine::from(""));
        // An update, not your own edits: say it can be undone.
        if !rebuild {
            let back = "The generation you have now stays, so you can go back to it.";
            out.extend(text(t, back, w));
        }
        out.extend(text(t, "To do it yourself: c has the commands.", w));
        return out;
    }
    if rebuild {
        out.extend(paras(
            t,
            &[
                "Has Nix read your config, and compares it with what is running: packages, services, and files in /etc.",
                "Nothing is built or installed. What reading it needs that isn't here yet, such as a flake's inputs, is downloaded, as a rebuild would. It takes some seconds, up to a minute on a slow machine.",
            ],
            w,
        ));
        return out;
    }
    out.extend(paras(
        t,
        &[
            &format!("Downloads that nixpkgs, about {NIXPKGS_DOWNLOAD}, unless it's here already. Then Nix reads your config against it. It can take a minute."),
            "Nothing is built or installed, and none of your files are changed. It leaves a copy of nixpkgs in the store, about 200 MiB, which the next cleanup takes.",
        ],
        w,
    ));
    out
}

/// What something said, in full.
pub fn said_card(s: &str, w: usize) -> Vec<CardLine<'static>> {
    wrap(s, w).into_iter().map(CardLine::from).collect()
}

/// For the map: every package that would change, as it is now. The same
/// paths its row lights up, so a row never points at nothing.
pub fn changing(app: &App) -> Vec<u32> {
    let Some(p) = app.update.preview() else {
        return vec![];
    };
    let deps = app.update.cost().and_then(|c| c.as_ref().ok());
    let deps = deps.map(|c| c.dependencies.as_slice()).unwrap_or_default();
    let names: BTreeSet<&str> = p
        .changes
        .iter()
        .chain(deps)
        .filter(|c| c.old.is_some())
        .map(|c| c.name.as_str())
        .collect();
    let mut v: Vec<u32> = now_paths(app, |n| names.contains(n));
    v.sort_unstable();
    v
}

/// The paths of the running system whose package name passes `keep`.
pub fn now_paths(app: &App, keep: impl Fn(&str) -> bool) -> Vec<u32> {
    let Some(d) = app.data.as_ref() else {
        return vec![];
    };
    let s = &d.snapshot;
    let Some(sys) = d.system.current_system.as_deref().and_then(|p| s.lookup(p)) else {
        return vec![];
    };
    let mut v = Vec::new();
    trek_core::graph::Marks::new(s.len()).reach(&s.refs, &[sys], |p| {
        if keep(&package(s.display_name(p)).0) {
            v.push(p)
        }
    });
    v
}

/// The row that leads here.
pub fn next_row(t: &Theme, w: usize) -> Line<'static> {
    let what = "preview updates and changes";
    let room = w.saturating_sub(15);
    Line::from(vec![
        Span::styled("  ◌ ", t.accent()),
        Span::styled(format!("{:<11}", "next"), t.heading()),
        Span::styled(ellipsize(what, room), t.accent()),
    ])
}

#[cfg(test)]
mod progress_tests {
    use super::*;

    #[test]
    fn a_download_shows_a_bar_then_reading_shows_seconds() {
        let p = Progress::default();
        assert_eq!(
            progress_notes(None, Kind::Latest)[0].0,
            "reading your config against it…"
        );
        p.set_for_test(Phase::Downloading {
            done: 16_000_000,
            total: Some(32_000_000),
        });
        let notes = progress_notes(Some(&p), Kind::Latest);
        assert!(
            notes[0].0.starts_with("downloading nixpkgs  █████░░░░░  "),
            "{notes:?}"
        );
        assert!(notes[0].0.contains(" of "), "{notes:?}");
        // Not said how much: measured against what nixpkgs is, and never
        // full until it's done.
        p.set_for_test(Phase::Downloading {
            done: 90_000_000,
            total: None,
        });
        let notes = progress_notes(Some(&p), Kind::Latest);
        assert!(notes[0].0.contains("█████████░  85.8 MiB"), "{notes:?}");
        p.set_for_test(Phase::Downloading {
            done: 10 << 20,
            total: None,
        });
        let notes = progress_notes(Some(&p), Kind::Latest);
        assert!(
            notes[0].0.contains("██░░░░░░░░  10.0 MiB of about 43"),
            "{notes:?}"
        );
        p.set_for_test(Phase::Reading);
        assert_eq!(
            progress_notes(Some(&p), Kind::Latest)[0].0,
            "reading your config against it…"
        );
        assert_eq!(bar(0.0, 4), "░░░░");
        assert_eq!(bar(1.5, 4), "████");
    }
}

#[cfg(test)]
mod tests {
    use super::super::theme::Theme;
    use super::*;

    /// A package that changes, by name, and nothing else known.
    fn change(name: &str) -> Change {
        Change {
            name: name.into(),
            old: None,
            new: None,
            yours: None,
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
        }
    }

    #[test]
    fn what_its_cost_found_counts_on_the_row_and_the_card() {
        let mut a = App::new_with(trek_core::fixture::loaded(), Theme::new(false, false));
        a.config = Some(trek_core::installed::Config::File);
        a.open_next();
        let round = a.update.round;
        a.preview_update(0);
        a.on_update(
            round,
            Answer::preview("rebuild".into(), Ok(Preview::default())),
        );
        let said = |a: &App| {
            let card = target_card(a, 0, 80);
            let card: Vec<String> = card.iter().map(|l| l.line.to_string()).collect();
            (target_row(a, 0, 80).to_string(), card.join("\n"))
        };
        assert!(said(&a).0.contains("no package would change"));
        // Working out its cost finds one more that would change, and
        // can't make the preview whole: the list shows it after.
        let cost = Cost {
            dependencies: vec![Change {
                old: Some("26.3.1".into()),
                new: Some("26.3.2".into()),
                dependency: true,
                ..change("mesa")
            }],
            ..Cost::default()
        };
        let asked = a.update.cost_asked();
        a.on_update(round, Answer::cost("rebuild".into(), asked, Ok(cost)));
        let rows = &a.level().rows;
        assert!(
            rows.iter().any(|r| matches!(r, Row::Change(0, _))),
            "{rows:?}"
        );
        let (row, card) = said(&a);
        assert!(row.contains("1 change ↓"), "{row}");
        assert!(card.contains("would change    1 package"), "{card}");
    }

    #[test]
    fn reading_your_config_again_lets_go_of_what_it_was_made_whole_with() {
        let mut a = App::new_with(trek_core::fixture::loaded(), Theme::new(false, false));
        a.config = Some(trek_core::installed::Config::File);
        a.open_next();
        let round = a.update.round;
        a.preview_update(0);
        a.on_update(
            round,
            Answer::preview("rebuild".into(), Ok(Preview::default())),
        );
        // Its cost is asked for by itself, and makes it whole.
        let whole = Preview {
            new_version: "whole".into(),
            ..Preview::default()
        };
        let cost = Cost {
            whole: Some(whole),
            ..Cost::default()
        };
        let asked = a.update.cost_asked();
        a.on_update(round, Answer::cost("rebuild".into(), asked, Ok(cost)));
        assert_eq!(a.update.preview().unwrap().new_version, "whole");
        // Read again: what's listed is nothing until it's read, and so
        // is what the map lights and the rows' changes are looked up in.
        a.preview_update(0);
        assert!(a.update.preview().is_none());
        assert_eq!(a.update.shown_key().1, 0);
    }

    #[test]
    fn a_fact_is_cut_at_a_word() {
        let t = Theme::new(false, false);
        let value = "5.0 MiB and 1 file from elsewhere";
        let row = fact_row(&t, "download", value, 46).to_string();
        assert_eq!(row, "  download       5.0 MiB and 1 file from…");
        assert!(row.width() <= 46);
        let row = fact_row(&t, "download", value, 80).to_string();
        assert!(row.ends_with(value), "{row}");
    }

    #[test]
    fn one_more_store_change_is_one() {
        let mut p = Preview::default();
        let t = Theme::new(false, false);
        p.more = vec![change("etc")];
        let s = elsewhere_row(&t, &p, false, 80).to_string();
        assert_eq!(s.trim(), "▸ 1 more store change, without versions");
        p.more.push(change("unit-dbus"));
        let s = elsewhere_row(&t, &p, false, 80).to_string();
        assert_eq!(s.trim(), "▸ 2 more store changes, without versions");
    }

    #[test]
    fn only_the_one_being_worked_out_is_asking_nix() {
        let mut a = App::new_with(trek_core::fixture::loaded(), Theme::new(false, false));
        a.config = Some(trek_core::installed::Config::File);
        a.open_next();
        let round = a.update.round;
        a.on_update(round, Answer::Check(Ok(Check::sample())));
        let read = |a: &mut App, i: usize| {
            a.preview_update(i);
            let name = a.update.target_at(i).unwrap().name;
            a.on_update(round, Answer::preview(name, Ok(Preview::default())));
        };
        // Two read; the second's cost is worked out by itself.
        read(&mut a, 1);
        read(&mut a, 2);
        assert!(cost_label(&a).contains("asking Nix"));
        // Back on the first, its own waits for that one.
        a.preview_update(1);
        assert_eq!(a.update.shown.as_deref(), Some("nixos-25.11"));
        assert_eq!(a.update.costing.as_deref(), Some("nixos-26.11"));
        assert!(cost_label(&a).contains("→ work out"), "{}", cost_label(&a));
    }
}
