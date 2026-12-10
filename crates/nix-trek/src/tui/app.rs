//! App state: what is loaded, where you are (the trek trail), and what each
//! row means. Drawing lives in `ui.rs`.
//!
//! Views reference store paths by base name, not by id, so the trail
//! survives a reload (ids are reassigned every time the store is read).

use std::collections::HashMap;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use trek_core::analysis::{Impact, impact};
use trek_core::graph::NONE;
use trek_core::load::{Loaded, load};
use trek_core::roots::{Category, Sudo};
use trek_core::store::LoadOptions;
use trek_core::watch::{Fingerprint, Watcher};

use super::theme::Theme;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Overview,
    Roots,
}

/// One screenful of rows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum View {
    /// Where the space is: one row per bucket.
    Overview,
    /// Every holder, biggest frees-alone first.
    AllRoots,
    /// Holders of one category.
    Category(Category),
    /// Biggest paths held by two or more kinds of root.
    Shared,
    /// Biggest dead paths.
    Dead,
    /// What one holder frees alone (base name of its target).
    Frees(String),
    /// The paths that use one path directly (base name).
    UsedBy(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Bucket {
    Only(Category),
    Shared,
    Dead,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Row {
    Bucket(Bucket),
    /// Index into `analysis.holders`.
    Holder(usize),
    /// A store path id.
    Path(u32),
    /// Text with nothing to select, e.g. "nothing here".
    Note(String),
    /// A group heading inside a list; the cursor skips it.
    Section(&'static str),
}

impl Row {
    pub fn selectable(&self) -> bool {
        !matches!(self, Row::Note(_) | Row::Section(_))
    }
}

/// The nearest selectable row from `i`, looking in direction `dir` first.
fn snap(rows: &[Row], i: usize, dir: isize) -> usize {
    let ok = |j: isize| j >= 0 && (j as usize) < rows.len() && rows[j as usize].selectable();
    for d in [dir, -dir] {
        let mut j = i as isize;
        while j >= 0 && (j as usize) < rows.len() {
            if ok(j) {
                return j as usize;
            }
            j += d;
        }
    }
    i
}

pub struct Level {
    pub view: View,
    pub selected: usize,
    pub offset: usize,
    pub rows: Vec<Row>,
    /// Set when the list was cut short.
    pub truncated: Option<usize>,
}

impl Level {
    fn new(view: View) -> Level {
        Level {
            view,
            selected: 0,
            offset: 0,
            rows: Vec::new(),
            truncated: None,
        }
    }
}

pub enum Msg {
    Loaded(Box<Result<Loaded, String>>),
}

pub struct App {
    pub opts: LoadOptions,
    pub theme: Theme,
    pub data: Option<Loaded>,
    pub error: Option<String>,
    pub loading: bool,
    pub load_started: Instant,
    pub sudo: Sudo,
    pub tab: Tab,
    /// The trek trail for the current tab; the last level is on screen.
    pub stack: Vec<Level>,
    /// The other tab's trail, kept while you are away.
    parked: Option<(Tab, Vec<Level>)>,
    /// None: automatic (shown when wide enough).
    pub inspector: Option<bool>,
    pub help: bool,
    /// The command dialog (`c`), frozen at the moment it opened.
    pub command: Option<trek_core::commands::Shown>,
    pub toast: Option<(String, Instant)>,
    pub spinner: usize,
    pub quit: bool,
    /// Set when the user asked for sudo; the run loop suspends the screen.
    pub want_sudo: bool,
    /// Rows the list area showed last frame, for paging.
    pub page: usize,
    impact_cache: HashMap<u32, Impact>,
    tx: Sender<Msg>,
    pub rx: Receiver<Msg>,
    watcher: Watcher,
    last_fp: Option<Fingerprint>,
    last_check: Instant,
}

pub const ROW_LIMIT: usize = 500;

impl App {
    pub fn new(opts: LoadOptions, theme: Theme, sudo: bool) -> App {
        let (tx, rx) = channel();
        let watcher = Watcher::new(&opts.db_path);
        let mut app = App {
            opts,
            theme,
            data: None,
            error: None,
            loading: false,
            load_started: Instant::now(),
            sudo: if sudo { Sudo::NoPrompt } else { Sudo::No },
            tab: Tab::Overview,
            stack: vec![Level::new(View::Overview)],
            parked: None,
            inspector: None,
            help: false,
            command: None,
            toast: None,
            spinner: 0,
            quit: false,
            want_sudo: false,
            page: 10,
            impact_cache: HashMap::new(),
            tx,
            rx,
            watcher,
            last_fp: None,
            last_check: Instant::now(),
        };
        app.reload();
        app
    }

    /// An app over data already loaded (tests).
    #[cfg(test)]
    pub fn new_with(data: Loaded, theme: Theme) -> App {
        let (tx, rx) = channel();
        let opts = LoadOptions::default();
        App {
            watcher: Watcher::new(&opts.db_path),
            opts,
            theme,
            data: Some(data),
            error: None,
            loading: false,
            load_started: Instant::now(),
            sudo: Sudo::No,
            tab: Tab::Overview,
            stack: vec![Level::new(View::Overview)],
            parked: None,
            inspector: None,
            help: false,
            command: None,
            toast: None,
            spinner: 0,
            quit: false,
            want_sudo: false,
            page: 10,
            impact_cache: HashMap::new(),
            tx,
            rx,
            last_fp: None,
            last_check: Instant::now(),
        }
    }

    /// Starts reading everything in the background.
    pub fn reload(&mut self) {
        if self.loading {
            return;
        }
        self.loading = true;
        self.load_started = Instant::now();
        self.last_fp = Some(self.watcher.fingerprint());
        let tx = self.tx.clone();
        let opts = self.opts.clone();
        let sudo = self.sudo;
        std::thread::spawn(move || {
            let r = load(&opts, sudo);
            let _ = tx.send(Msg::Loaded(Box::new(r)));
        });
    }

    pub fn on_msg(&mut self, msg: Msg) {
        match msg {
            Msg::Loaded(r) => {
                self.loading = false;
                match *r {
                    Ok(l) => {
                        let first = self.data.is_none();
                        // Fingerprint after the load: listing roots makes Nix
                        // tidy stale links, which must not count as a change.
                        self.last_fp = Some(self.watcher.fingerprint());
                        if let Some(e) = &l.roots_error {
                            if self.sudo != Sudo::No {
                                // sudo expired: keep what we had, read again as
                                // a normal user.
                                self.sudo = Sudo::No;
                                self.toast("sudo expired; reading roots as a normal user".into());
                                self.reload();
                                return;
                            }
                            if self.data.is_some() {
                                // A failed refresh must not replace good data
                                // with "everything is dead".
                                self.toast(format!(
                                    "could not re-read GC roots, keeping the last reading: {e}"
                                ));
                                return;
                            }
                        }
                        self.data = Some(l);
                        self.error = None;
                        self.impact_cache.clear();
                        self.rebuild_rows();
                        if !first {
                            self.toast("refreshed".into());
                        }
                    }
                    Err(e) => self.error = Some(e),
                }
            }
        }
    }

    /// Called every couple of seconds: reload when anything changed.
    pub fn tick(&mut self) {
        if self.loading || self.last_check.elapsed() < Duration::from_secs(2) {
            return;
        }
        self.last_check = Instant::now();
        let fp = self.watcher.fingerprint();
        if self.last_fp.as_ref() != Some(&fp) {
            self.reload();
        }
    }

    pub fn toast(&mut self, s: String) {
        self.toast = Some((s, Instant::now()));
    }

    pub fn level(&self) -> &Level {
        self.stack.last().expect("the trail is never empty")
    }

    fn level_mut(&mut self) -> &mut Level {
        self.stack.last_mut().expect("the trail is never empty")
    }

    pub fn selected_row(&self) -> Option<&Row> {
        let l = self.level();
        l.rows.get(l.selected).filter(|r| r.selectable())
    }

    // --- rows ---------------------------------------------------------------

    pub fn rebuild_rows(&mut self) {
        let Some(d) = &self.data else { return };
        // Drop levels whose subject disappeared (a path was collected).
        let mut keep = self.stack.len();
        for (i, lvl) in self.stack.iter().enumerate() {
            let gone = match &lvl.view {
                View::Frees(b) | View::UsedBy(b) => d.snapshot.lookup(b).is_none(),
                _ => false,
            };
            if gone {
                keep = i;
                break;
            }
        }
        self.stack.truncate(keep.max(1));
        let rows: Vec<(Vec<Row>, Option<usize>)> =
            self.stack.iter().map(|l| rows_for(d, &l.view)).collect();
        for (lvl, (rows, truncated)) in self.stack.iter_mut().zip(rows) {
            lvl.rows = rows;
            lvl.truncated = truncated;
            let i = lvl.selected.min(lvl.rows.len().saturating_sub(1));
            lvl.selected = snap(&lvl.rows, i, 1);
        }
    }

    // --- movement -------------------------------------------------------------

    pub fn move_by(&mut self, delta: isize) {
        let l = self.level_mut();
        if l.rows.is_empty() {
            return;
        }
        let max = l.rows.len() as isize - 1;
        let i = (l.selected as isize + delta).clamp(0, max) as usize;
        l.selected = snap(&l.rows, i, delta.signum());
    }

    pub fn move_to(&mut self, index: usize) {
        let l = self.level_mut();
        let i = index.min(l.rows.len().saturating_sub(1));
        l.selected = snap(&l.rows, i, if index == usize::MAX { -1 } else { 1 });
    }

    /// Enter: drill into the selected row.
    pub fn open(&mut self) {
        let Some(d) = &self.data else { return };
        let Some(row) = self.selected_row().cloned() else {
            return;
        };
        let view = match row {
            Row::Bucket(Bucket::Only(c)) => View::Category(c),
            Row::Bucket(Bucket::Shared) => View::Shared,
            Row::Bucket(Bucket::Dead) => View::Dead,
            Row::Holder(h) => {
                let t = d.analysis.holders[h].target;
                if d.analysis.holders[h].frees_alone_paths == 0 {
                    // Nothing to list; show who uses it instead.
                    View::UsedBy(d.snapshot.base_name(t).to_string())
                } else {
                    View::Frees(d.snapshot.base_name(t).to_string())
                }
            }
            Row::Path(p) => View::UsedBy(d.snapshot.base_name(p).to_string()),
            Row::Note(_) | Row::Section(_) => return,
        };
        let (rows, truncated) = rows_for(d, &view);
        self.stack.push(Level {
            view,
            selected: snap(&rows, 0, 1),
            offset: 0,
            rows,
            truncated,
        });
    }

    /// Esc: one step back along the trail.
    pub fn back(&mut self) {
        if self.stack.len() > 1 {
            self.stack.pop();
        }
    }

    pub fn switch_tab(&mut self, tab: Tab) {
        if tab == self.tab {
            // Pressing the current tab's key returns to its start.
            self.stack.truncate(1);
            return;
        }
        let current = std::mem::take(&mut self.stack);
        let restored = match self.parked.take() {
            Some((t, levels)) if t == tab => levels,
            _ => vec![Level::new(match tab {
                Tab::Overview => View::Overview,
                Tab::Roots => View::AllRoots,
            })],
        };
        self.parked = Some((self.tab, current));
        self.stack = restored;
        self.tab = tab;
        self.rebuild_rows();
    }

    // --- impact (cached: one graph walk per selected path) --------------------

    pub fn impact_of(&mut self, path: u32) -> Option<&Impact> {
        let d = self.data.as_ref()?;
        self.impact_cache
            .entry(path)
            .or_insert_with(|| impact(&d.snapshot, &d.analysis, path));
        self.impact_cache.get(&path)
    }

    /// The full trail as labels: overview › system generations › …
    pub fn trail(&self) -> Vec<String> {
        let d = self.data.as_ref();
        self.stack
            .iter()
            .map(|l| match &l.view {
                View::Overview => "overview".into(),
                View::AllRoots => "all roots".into(),
                View::Category(c) => c.label().into(),
                View::Shared => "shared".into(),
                View::Dead => "dead".into(),
                View::Frees(b) => format!("{} frees", short(d, b)),
                View::UsedBy(b) => format!("users of {}", short(d, b)),
            })
            .collect()
    }
}

/// A readable name for a path: the root's description when a root points
/// at it ("system, generation 3"), else its name without the hash.
pub fn subject(d: &Loaded, base: &str) -> String {
    let Some(id) = d.snapshot.lookup(base) else {
        return base.to_string();
    };
    if let Some(i) = d.analysis.holders.iter().position(|h| h.target == id) {
        return trek_core::report::describe_holder(d, i);
    }
    d.snapshot.display_name(id).to_string()
}

fn short(d: Option<&Loaded>, base: &str) -> String {
    let name = d
        .map(|d| subject(d, base))
        .unwrap_or_else(|| base.to_string());
    trek_core::format::ellipsize(&name, 32)
}

/// The rows a view shows, and how many were left out.
pub fn rows_for(d: &Loaded, view: &View) -> (Vec<Row>, Option<usize>) {
    let a = &d.analysis;
    let s = &d.snapshot;
    let cap = |mut v: Vec<Row>| {
        let total = v.len();
        if total > ROW_LIMIT {
            v.truncate(ROW_LIMIT);
            (v, Some(total))
        } else {
            (v, None)
        }
    };
    let empty = |msg: &str| (vec![Row::Note(msg.to_string())], None);
    match view {
        View::Overview => {
            let mut cats = a.categories.clone();
            cats.sort_by_key(|c| std::cmp::Reverse(c.only_bytes));
            let mut rows = vec![Row::Section("kept by one kind of root")];
            rows.extend(cats.iter().map(|c| Row::Bucket(Bucket::Only(c.category))));
            rows.push(Row::Bucket(Bucket::Shared));
            rows.push(Row::Bucket(Bucket::Dead));
            (rows, None)
        }
        View::AllRoots => cap((0..a.holders.len()).map(Row::Holder).collect()),
        View::Category(c) => {
            let rows: Vec<Row> = (0..a.holders.len())
                .filter(|&i| a.holders[i].category == *c)
                .map(Row::Holder)
                .collect();
            if rows.is_empty() {
                empty("no roots of this kind")
            } else {
                cap(rows)
            }
        }
        View::Shared => {
            if a.biggest_shared.is_empty() {
                return empty("nothing is shared between kinds of root");
            }
            let total = a.shared_paths as usize;
            let rows = a.biggest_shared.iter().map(|&p| Row::Path(p)).collect();
            (rows, (total > a.biggest_shared.len()).then_some(total))
        }
        View::Dead => {
            if a.biggest_dead.is_empty() {
                return empty("nothing is dead: gc would free nothing");
            }
            let total = a.dead_paths as usize;
            let rows = a.biggest_dead.iter().map(|&p| Row::Path(p)).collect();
            (rows, (total > a.biggest_dead.len()).then_some(total))
        }
        View::Frees(base) => {
            let Some(t) = s.lookup(base) else {
                return empty("this path is no longer in the store");
            };
            let mut owned: Vec<u32> = (0..s.len() as u32)
                .filter(|&v| a.owner[v as usize] == t && a.owner[v as usize] != NONE)
                .collect();
            owned.sort_by_key(|&v| std::cmp::Reverse(s.nar_size[v as usize]));
            if owned.is_empty() {
                empty("removing this root frees nothing")
            } else {
                cap(owned.into_iter().map(Row::Path).collect())
            }
        }
        View::UsedBy(base) => {
            let Some(p) = s.lookup(base) else {
                return empty("this path is no longer in the store");
            };
            let mut users: Vec<u32> = a
                .gc_preds
                .succ(p)
                .iter()
                .copied()
                .filter(|&u| s.refs.succ(u).binary_search(&p).is_ok())
                .collect();
            users.sort_by_key(|&u| {
                (
                    a.mask[u as usize] == 0,
                    std::cmp::Reverse(s.nar_size[u as usize]),
                )
            });
            let mut rows: Vec<Row> = users.into_iter().map(Row::Path).collect();
            // Roots pointing straight at it.
            let holders: Vec<Row> = (0..a.holders.len())
                .filter(|&i| a.holders[i].target == p)
                .map(Row::Holder)
                .collect();
            let mut all = holders;
            all.append(&mut rows);
            if all.is_empty() {
                empty("nothing uses it and no root points at it")
            } else {
                cap(all)
            }
        }
    }
}
