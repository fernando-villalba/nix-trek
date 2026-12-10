//! App state: what is loaded, where you are (the trek trail), and what each
//! row means. Drawing lives in `ui.rs`.
//!
//! Views reference store paths by base name, not by id, so the trail
//! survives a reload (ids are reassigned every time the store is read).

use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use trek_core::analysis::{Impact, impact};
use trek_core::build;
use trek_core::cleanup::{self, Choice, Failure, Plan, Progress};
use trek_core::explore::{Dep, Explorer};
use trek_core::format::{count, plural};
use trek_core::graph::NONE;
use trek_core::history::{Generation, Profile};
use trek_core::insights::{Goto, Insight};
use trek_core::installed::{self, Config, Origins, Place};
use trek_core::load::{Loaded, load};
use trek_core::roots::{Category, Sudo};
use trek_core::sharing::{Sharing, sharing};
use trek_core::store::LoadOptions;
use trek_core::watch::{Fingerprint, Watcher};

use super::cleanup::Cleaning;
use super::find::{self, List};
use super::help::Help;
use super::theme::Theme;
use super::treemap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Tab {
    Home,
    Installed,
    Generations,
    Space,
}

impl Tab {
    /// In order: the first is key `1`.
    pub const ALL: [Tab; 4] = [Tab::Home, Tab::Installed, Tab::Generations, Tab::Space];

    pub fn name(self) -> &'static str {
        match self {
            Tab::Home => "home",
            Tab::Installed => "installed",
            Tab::Generations => "generations",
            Tab::Space => "space",
        }
    }

    fn start(self) -> View {
        match self {
            Tab::Home => View::Home,
            Tab::Installed => View::Installed,
            Tab::Generations => View::Generations,
            Tab::Space => View::Space,
        }
    }
}

/// One screenful of rows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum View {
    /// One card per tab.
    Home,
    /// What is installed, by who asked for it.
    Installed,
    /// Generations of the system and every profile, newest first.
    Generations,
    /// Where the space is: one row per bucket.
    Space,
    /// Every holder, biggest frees-alone first.
    AllRoots,
    /// Holders of one category.
    Category(Category),
    /// Biggest paths held by two or more kinds of root.
    Shared,
    /// Biggest garbage paths.
    Garbage,
    /// Cleaning up: what would go, and what else you could let go.
    Cleanup,
    /// What one holder frees alone (base name of its target).
    Frees(String),
    /// Why a path is here: the roots that keep it, the shortest route from
    /// one of them, and what uses it directly (base name).
    Why(String),
    /// What a path needs: its direct dependencies (base name).
    Needs(String),
    /// Everything a path needs, at any depth, itself included (`a` on the
    /// needs page switches between the two).
    NeedsAll(String),
    /// What it takes to build a path: what its recipe uses, directly or
    /// (true) at every level.
    Build(String, bool),
    /// Store paths whose name contains the text.
    Search(String),
    /// One sharing group: the roots that keep it and its paths. Named by
    /// its roots' target base names (running programs aside) and whether
    /// running programs use it, so it survives a reload.
    Group(Vec<String>, bool),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Bucket {
    Only(Category),
    Shared,
    Garbage,
}

/// Where a generation is in `App::history`, and what holds it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GenRow {
    pub profile: usize,
    pub index: usize,
    pub holder: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Link {
    /// All of this many store paths a search found.
    AllFound(usize),
    /// Download the list of nixpkgs.
    GetList,
    /// The cleanup page.
    Cleanup,
    /// The button on it.
    CleanNow,
    /// Every root, biggest frees-alone first.
    Roots,
    /// The sharing map, below the roots.
    Sharing,
    /// Have Nix read the system config, to say who asked for what.
    ReadConfig,
}

/// Where a package is in `App::places`, and its store path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PkgRow {
    pub place: usize,
    pub index: usize,
    /// `None`: not installed yet.
    pub path: Option<u32>,
}

/// Whether the system config has been read, this run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Asked {
    No,
    Reading,
    Done,
    Failed(String),
}

/// What lists are made of, beyond the store.
pub struct Facts<'a> {
    pub history: &'a [Profile],
    pub choices: &'a [Choice],
    pub insights: &'a [Insight],
    pub places: &'a [Place],
    /// There is a config, and it takes a key press to read it.
    pub ask: bool,
    pub asked: &'a Asked,
    pub find: find::Facts<'a>,
}

/// `Facts` from an app's fields, leaving the others free to change.
macro_rules! facts {
    ($app:expr) => {
        Facts {
            history: &$app.history,
            choices: &$app.choices,
            insights: &$app.insights,
            places: &$app.places,
            ask: $app.config.is_some() && $app.asked == Asked::No,
            asked: &$app.asked,
            find: find::Facts {
                list: &$app.list,
                fetching: $app.fetching.is_some(),
                error: $app.list_error.as_deref(),
                all: $app.all_found,
            },
        }
    };
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Row {
    /// Index into `App::insights`.
    Insight(usize),
    /// A generation, in a profile's history.
    Gen(GenRow),
    /// A way into a closer look, at the end of the space page.
    Link(Link),
    Bucket(Bucket),
    /// A heading: index into `App::places`.
    Place(usize),
    Package(PkgRow),
    /// Index into `analysis.holders`.
    Holder(usize),
    /// A store path id.
    Path(u32),
    /// One step of a route from a root: the path, and where the route
    /// starts (a root's target).
    Step(u32, u32),
    /// A recipe a build uses, and the size of what it makes when that is
    /// on this machine.
    Recipe(u32, Option<u64>),
    /// A direct dependency, with its sizes.
    Dep(Dep),
    /// A package of nixpkgs a search found, and why it did.
    Found(usize, trek_core::nixpkgs::Why),
    /// Text with nothing to select, e.g. "nothing here".
    Note(String),
    /// A group heading inside a list; the cursor skips it.
    Section(String),
    /// A sharing group: index into `Sharing::groups`.
    Group(u32),
}

/// The heading over the sharing map in the roots tab.
pub const SHARED_SECTION: &str = "shared, by who shares it";

impl Row {
    pub fn selectable(&self) -> bool {
        !matches!(self, Row::Note(_) | Row::Section(_) | Row::Place(_))
    }

    /// The store path a row stands for, if it is one.
    pub fn path(&self) -> Option<u32> {
        match self {
            Row::Path(p) | Row::Step(p, _) | Row::Recipe(p, _) => Some(*p),
            Row::Dep(d) => Some(d.path),
            Row::Package(p) => p.path,
            _ => None,
        }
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

/// The `c` dialog: every command relevant where you are, grouped, one of
/// them highlighted.
pub struct CommandMenu {
    pub items: Vec<MenuItem>,
    pub selected: usize,
}

pub struct MenuItem {
    /// The group heading it sits under ("for zlib-1.3.2", "for this page").
    pub group: String,
    /// One word for what it answers: why, needs, size, roots, page, script.
    pub label: &'static str,
    pub shown: trek_core::commands::Shown,
}

impl CommandMenu {
    pub fn current(&self) -> Option<&MenuItem> {
        self.items.get(self.selected)
    }

    pub fn move_by(&mut self, delta: isize) {
        if self.items.is_empty() {
            return;
        }
        let max = self.items.len() as isize - 1;
        self.selected = (self.selected as isize + delta).clamp(0, max) as usize;
    }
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

/// The store as read, and what follows from it.
pub struct Reading {
    data: Loaded,
    history: Vec<Profile>,
    choices: Vec<Choice>,
    insights: Vec<Insight>,
    /// Who asked for what is installed, if an earlier run found out.
    origins: Option<Origins>,
    config: Option<Config>,
}

impl Reading {
    fn new(data: Loaded) -> Reading {
        let history = trek_core::history::history(&data);
        Reading {
            insights: trek_core::insights::insights(&data, &history),
            choices: cleanup::choices(&data, &history),
            history,
            data,
            origins: None,
            config: None,
        }
    }
}

/// What the map on a page shows.
pub struct PageMap {
    /// Which page (and which selection, when it follows the cursor).
    key: String,
    pub title: String,
    pub groups: Vec<treemap::Group>,
    /// The size of the whole this is only part of.
    pub of: Option<u64>,
    /// The selection: paths to bring out, the rest faded.
    set_key: Option<Row>,
    pub set: Option<Vec<bool>>,
    /// Or one path.
    pub path: Option<u32>,
}

/// What opening the selection would show, biggest first.
pub struct Peek {
    key: (u64, Row),
    pub title: String,
    pub paths: Vec<u32>,
}

pub enum Msg {
    /// A reading of the store, numbered by `reload`.
    Loaded(u64, Box<Result<Reading, String>>),
    /// The sharing map for reading `n`, worked out after it arrived.
    Sharing(u64, Box<Sharing>),
    /// What reading the system config gave.
    Config(Result<Origins, String>),
    /// How a cleanup ended.
    Cleaned(Box<Result<Progress, Failure>>),
    /// The list of nixpkgs, read or downloaded.
    List(Result<Box<trek_core::nixpkgs::Packages>, String>),
}

pub struct App {
    pub opts: LoadOptions,
    pub theme: Theme,
    pub data: Option<Arc<Loaded>>,
    /// The sharing map for `data`, once worked out (it takes a moment on a
    /// big store, so it follows the first frame).
    pub sharing: Option<Sharing>,
    /// The generations of every profile, and what each changed.
    pub history: Vec<Profile>,
    /// The generations a cleanup could delete, and the ones ticked (by
    /// link, which no reload changes).
    pub choices: Vec<Choice>,
    pub ticked: BTreeSet<String>,
    pub(super) plan: Option<Plan>,
    /// The cleanup dialog.
    pub cleaning: Option<Cleaning>,
    /// Set when a cleanup needs sudo; the run loop suspends the screen.
    pub want_sudo_cleanup: bool,
    /// All of its question has been on screen.
    pub question_seen: bool,
    /// Quit once the cleanup under way has stopped.
    pub leaving: bool,
    /// Only drawing pictures: a cleanup deletes nothing.
    pub pretend: bool,
    /// Home's status lines, most important first.
    pub insights: Vec<Insight>,
    /// What is installed.
    pub places: Arc<Vec<Place>>,
    /// Who asked for it, once known.
    origins: Option<Origins>,
    /// The machine's config, and whether it has been read.
    pub config: Option<Config>,
    pub asked: Asked,
    /// The `flake` setting.
    flake: String,
    /// The list of nixpkgs, and a download of it under way.
    pub list: List,
    pub fetching: Option<Arc<trek_core::nixpkgs::Fetch>>,
    pub list_error: Option<String>,
    /// The search page shows every store path it found.
    pub all_found: bool,
    pub(super) have: Option<Arc<trek_core::report::Have>>,
    /// The whole store's map, for home and space.
    store_map: Option<Vec<treemap::Group>>,
    page_map: Option<PageMap>,
    peek: Option<Peek>,
    /// Which reading `data` is.
    data_seq: u64,
    load_seq: u64,
    pub error: Option<String>,
    pub loading: bool,
    pub load_started: Instant,
    pub sudo: Sudo,
    pub tab: Tab,
    /// The trek trail for the current tab; the last level is on screen.
    pub stack: Vec<Level>,
    /// The other tabs' trails, kept while you are away.
    parked: HashMap<Tab, Vec<Level>>,
    /// None: automatic (shown when wide enough).
    pub inspector: Option<bool>,
    pub help: Option<Help>,
    /// The command menu (`c`), frozen at the moment it opened.
    pub command: Option<CommandMenu>,
    pub toast: Option<(String, Instant)>,
    pub spinner: usize,
    pub quit: bool,
    /// Set when the user asked for sudo; the run loop suspends the screen.
    pub want_sudo: bool,
    /// Rows the list area showed last frame, for paging.
    pub page: usize,
    impact_cache: HashMap<u32, Impact>,
    /// Graph state for why / needs, built on first use for each snapshot.
    explorer: Option<Explorer>,
    /// True while typing a search (`/`): keys edit the query.
    pub typing: bool,
    pub(super) tx: Sender<Msg>,
    pub rx: Receiver<Msg>,
    watcher: Watcher,
    last_fp: Option<Fingerprint>,
    last_check: Instant,
}

pub const ROW_LIMIT: usize = 500;

impl App {
    pub fn new(opts: LoadOptions, theme: Theme, sudo: bool, flake: &str) -> App {
        let (tx, rx) = channel();
        let watcher = Watcher::new(&opts.db_path);
        let mut app = App {
            opts,
            theme,
            data: None,
            history: Vec::new(),
            choices: Vec::new(),
            ticked: BTreeSet::new(),
            plan: None,
            cleaning: None,
            list: List::default(),
            fetching: None,
            list_error: None,
            all_found: false,
            have: None,
            want_sudo_cleanup: false,
            question_seen: false,
            leaving: false,
            pretend: false,
            insights: Vec::new(),
            store_map: None,
            page_map: None,
            peek: None,
            places: Arc::default(),
            flake: flake.to_string(),
            origins: None,
            config: None,
            asked: Asked::No,
            sharing: None,
            data_seq: 0,
            load_seq: 0,
            error: None,
            loading: false,
            load_started: Instant::now(),
            sudo: if sudo { Sudo::NoPrompt } else { Sudo::No },
            tab: Tab::Home,
            stack: vec![Level::new(View::Home)],
            parked: HashMap::new(),
            inspector: None,
            help: None,
            command: None,
            toast: None,
            spinner: 0,
            quit: false,
            want_sudo: false,
            page: 10,
            impact_cache: HashMap::new(),
            explorer: None,
            typing: false,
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
        let Reading {
            data,
            history,
            choices,
            insights,
            ..
        } = Reading::new(data);
        App {
            history,
            choices,
            ticked: BTreeSet::new(),
            plan: None,
            cleaning: None,
            list: List::default(),
            fetching: None,
            list_error: None,
            all_found: false,
            have: None,
            want_sudo_cleanup: false,
            question_seen: false,
            leaving: false,
            pretend: true,
            insights,
            store_map: None,
            page_map: None,
            peek: None,
            places: Arc::new(installed::places(&data, None)),
            flake: String::new(),
            origins: None,
            config: None,
            asked: Asked::No,
            watcher: Watcher::new(&opts.db_path),
            opts,
            theme,
            sharing: Some(sharing(&data.snapshot, &data.analysis)),
            data: Some(Arc::new(data)),
            data_seq: 0,
            load_seq: 0,
            error: None,
            loading: false,
            load_started: Instant::now(),
            sudo: Sudo::No,
            tab: Tab::Home,
            stack: vec![Level::new(View::Home)],
            parked: HashMap::new(),
            inspector: None,
            help: None,
            command: None,
            toast: None,
            spinner: 0,
            quit: false,
            want_sudo: false,
            page: 10,
            impact_cache: HashMap::new(),
            explorer: None,
            typing: false,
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
        self.load_seq += 1;
        let seq = self.load_seq;
        let tx = self.tx.clone();
        let opts = self.opts.clone();
        let sudo = self.sudo;
        let flake = self.flake.clone();
        std::thread::spawn(move || {
            let r = load(&opts, sudo).map(|l| {
                let mut r = Reading::new(l);
                r.config = installed::find_config(&flake, r.data.system.nixos);
                r.origins = installed::remembered(&r.data);
                r
            });
            let _ = tx.send(Msg::Loaded(seq, Box::new(r)));
        });
    }

    pub fn on_msg(&mut self, msg: Msg) {
        match msg {
            Msg::Sharing(seq, sh) => {
                if seq == self.data_seq {
                    self.sharing = Some(*sh);
                    self.rebuild_rows();
                }
            }
            Msg::List(r) => self.got_list(r),
            Msg::Cleaned(r) => self.cleaned(*r),
            Msg::Config(r) => {
                let Some(d) = self.data.clone() else { return };
                match r {
                    Ok(o) => {
                        installed::remember(&o, &d);
                        self.places = Arc::new(installed::places(&d, Some(&o)));
                        self.origins = Some(o);
                        self.asked = Asked::Done;
                    }
                    Err(e) => self.asked = Asked::Failed(e),
                }
                // The packages are in another order now: stay on the same
                // one, unless the cursor hasn't moved yet.
                let l = self.level();
                let first = snap(&l.rows, 0, 1);
                let on = (l.selected != first)
                    .then(|| self.selected_path())
                    .flatten();
                let installed = l.view == View::Installed;
                self.rebuild_rows();
                if installed {
                    let l = self.level_mut();
                    let at = l
                        .rows
                        .iter()
                        .position(|r| on.is_some() && r.path() == on)
                        .unwrap_or(0);
                    l.selected = snap(&l.rows, at, 1);
                }
            }
            Msg::Loaded(seq, r) => {
                self.loading = false;
                match *r {
                    Ok(Reading {
                        data: l,
                        history,
                        choices,
                        insights,
                        origins,
                        config,
                    }) => {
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
                                // with "everything is garbage".
                                self.toast(format!(
                                    "could not re-read GC roots, keeping the last reading: {e}"
                                ));
                                return;
                            }
                        }
                        let l = Arc::new(l);
                        let on = self.selected_name();
                        let before = self
                            .data
                            .as_ref()
                            .and_then(|d| d.system.current_system.clone());
                        self.data = Some(l.clone());
                        self.history = history;
                        self.ticked
                            .retain(|l| choices.iter().any(|c| c.link == *l && c.may_go()));
                        self.choices = choices;
                        self.plan = None;
                        self.insights = insights;
                        self.config = config;
                        // What the config said is about the system that was
                        // running then.
                        let system = |l: &Loaded| l.system.current_system.clone();
                        if before != system(&l) {
                            self.origins = None;
                            if self.asked != Asked::Reading {
                                self.asked = Asked::No;
                            }
                        }
                        self.origins = self.origins.take().or(origins);
                        self.places = Arc::new(installed::places(&l, self.origins.as_ref()));
                        self.store_map = None;
                        self.have = None;
                        self.page_map = None;
                        self.data_seq = seq;
                        self.sharing = None;
                        let tx = self.tx.clone();
                        std::thread::spawn(move || {
                            let sh = sharing(&l.snapshot, &l.analysis);
                            let _ = tx.send(Msg::Sharing(seq, Box::new(sh)));
                        });
                        self.error = None;
                        self.impact_cache.clear();
                        self.explorer = None;
                        self.rebuild_rows();
                        self.select_named(on);
                        self.want_config();
                        if !first && self.cleaning.is_none() {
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
        // Everything changes while it's being cleaned: read it after.
        if self.loading || self.is_cleaning() || self.last_check.elapsed() < Duration::from_secs(2)
        {
            return;
        }
        self.last_check = Instant::now();
        let fp = self.watcher.fingerprint();
        if self.last_fp.as_ref() != Some(&fp) {
            self.reload();
        }
    }

    /// On the installed page: reads the config, unless that takes asking
    /// first (reading a flake copies its files into the store).
    fn want_config(&mut self) {
        let free = matches!(self.config, Some(Config::File));
        if self.tab == Tab::Installed && free && self.asked == Asked::No {
            self.read_config();
        }
    }

    fn read_config(&mut self) {
        let Some(config) = self.config.clone() else {
            return;
        };
        self.asked = Asked::Reading;
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(Msg::Config(installed::read_config(&config)));
        });
        self.rebuild_rows();
    }

    /// `r`: everything again, the config too.
    pub fn refresh(&mut self) {
        if self.asked != Asked::Reading {
            self.asked = Asked::No;
        }
        self.reload();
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
                View::Frees(b)
                | View::Why(b)
                | View::Needs(b)
                | View::NeedsAll(b)
                | View::Build(b, _) => d.snapshot.lookup(b).is_none(),
                _ => false,
            };
            if gone {
                keep = i;
                break;
            }
        }
        self.stack.truncate(keep.max(1));
        let ex = &mut self.explorer;
        let sh = self.sharing.as_ref();
        let rows: Vec<(Vec<Row>, Option<usize>)> = self
            .stack
            .iter()
            .map(|l| rows_for(d, ex, sh, facts!(self), &l.view))
            .collect();
        for (lvl, (rows, truncated)) in self.stack.iter_mut().zip(rows) {
            lvl.rows = rows;
            lvl.truncated = truncated;
            let i = lvl.selected.min(lvl.rows.len().saturating_sub(1));
            lvl.selected = snap(&lvl.rows, i, 1);
        }
    }

    /// What the cursor is on, named so as to survive a reload: ids and row
    /// numbers don't.
    fn row_name(&self, r: &Row) -> Option<String> {
        let d = self.data.as_ref()?;
        Some(match r {
            Row::Gen(g) => {
                let g = self.history.get(g.profile)?.generations.get(g.index)?;
                d.roots.get(g.root)?.link.clone()
            }
            Row::Holder(h) => {
                let t = d.analysis.holders.get(*h)?.target;
                d.snapshot.base_name(t).to_string()
            }
            r => d.snapshot.base_name(r.path()?).to_string(),
        })
    }

    fn selected_name(&self) -> Option<String> {
        self.row_name(self.selected_row()?)
    }

    /// The same thing again, if it's still there.
    fn select_named(&mut self, name: Option<String>) {
        if name.is_none() || self.selected_name() == name {
            return;
        }
        let mut rows = self.level().rows.iter();
        if let Some(at) = rows.position(|r| self.row_name(r) == name) {
            self.level_mut().selected = at;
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
        let here = self.level().view == View::Cleanup;
        let view = match row {
            Row::Link(Link::CleanNow) => return self.ask_cleanup(),
            Row::Gen(_) if here => return self.tick_selected(),
            Row::Link(Link::Cleanup) => View::Cleanup,
            Row::Link(Link::GetList) => return self.get_list(),
            Row::Link(Link::AllFound(_)) => {
                self.all_found = true;
                return self.rebuild_rows();
            }
            Row::Found(..) => {
                self.command = self.ways_menu();
                return;
            }
            Row::Insight(i) => return self.follow(i),
            Row::Link(Link::ReadConfig) => return self.read_config(),
            Row::Link(link) => {
                self.push(View::AllRoots);
                if link == Link::Sharing {
                    let l = self.level_mut();
                    let group = l.rows.iter().position(|r| matches!(r, Row::Group(_)));
                    self.move_to(group.unwrap_or(usize::MAX));
                }
                return;
            }
            Row::Bucket(Bucket::Only(c)) => View::Category(c),
            Row::Bucket(Bucket::Shared) => View::Shared,
            Row::Bucket(Bucket::Garbage) => View::Garbage,
            // Enter always goes *down*: what the selection needs, for a
            // root as for a path. What a root frees is `f`; why is `w`.
            Row::Holder(h) | Row::Gen(GenRow { holder: h, .. }) => {
                let t = d.analysis.holders[h].target;
                down(d, t)
            }
            Row::Dep(dep) => down(d, dep.path),
            Row::Path(p) | Row::Step(p, _) | Row::Recipe(p, _) => down(d, p),
            Row::Group(g) => {
                let Some(sh) = &self.sharing else { return };
                group_view(d, sh, g as usize)
            }
            Row::Package(p) => match p.path {
                Some(p) => down(d, p),
                None => return,
            },
            Row::Note(_) | Row::Section(_) | Row::Place(_) => return,
        };
        self.push(view);
    }

    /// Enter on a status line: where to see more.
    fn follow(&mut self, insight: usize) {
        let Some(goto) = self.insights.get(insight).map(|i| i.goto) else {
            return;
        };
        // In the same tab, so esc comes straight back.
        let view = match (goto, &self.data) {
            (Goto::Generations, _) => View::Generations,
            (Goto::Cleanup, _) => View::Cleanup,
            (Goto::Frees(h), Some(d)) => {
                let t = d.analysis.holders[h].target;
                View::Frees(d.snapshot.base_name(t).to_string())
            }
            _ => View::Space,
        };
        self.push(view);
    }

    /// The selected generation, and its profile's name.
    pub fn selected_generation(&self) -> Option<(&str, &Generation)> {
        let Some(Row::Gen(g)) = self.selected_row() else {
            return None;
        };
        let p = self.history.get(g.profile)?;
        Some((&p.name, p.generations.get(g.index)?))
    }

    pub fn store_map(&mut self) -> &[treemap::Group] {
        if let (None, Some(d)) = (&self.store_map, &self.data) {
            self.store_map = Some(treemap::whole_store(d));
        }
        self.store_map.as_deref().unwrap_or_default()
    }

    /// The map for the page on screen, if it has one: what the page is
    /// about, or everything the selection needs.
    pub fn page_map(&mut self) -> Option<&PageMap> {
        let d = self.data.clone()?;
        let view = self.level().view.clone();
        let row = self.selected_row().cloned();
        let (a, s) = (&d.analysis, &d.snapshot);
        let all = || 0..s.len() as u32;
        let sel = self.selected_path();
        let follows = matches!(view, View::Generations | View::Why(_) | View::Search(_));
        let mut key = format!("{} {view:?} {:?}", self.data_seq, sel.filter(|_| follows));
        let mut plan = Vec::new();
        if view == View::Cleanup {
            key.push_str(&format!(" {:?}", self.ticked));
            plan = self.plan().map(|p| p.paths.clone()).unwrap_or_default();
        }
        if self.page_map.as_ref().is_none_or(|m| m.key != key) {
            let closure = |p: u32| {
                let mut list = Vec::new();
                trek_core::graph::Marks::new(s.len()).reach(&s.refs, &[p], |v| list.push(v));
                list
            };
            let name = |p: u32| short(Some(&d), s.base_name(p));
            let one = |title: String, paths: Vec<u32>| {
                (
                    title,
                    vec![treemap::group(&d, "", false, paths.into_iter())],
                )
            };
            let needs = |p: u32| one(format!("everything {} needs", name(p)), closure(p));
            let mask = |f: &dyn Fn(u8) -> bool| -> Vec<u32> {
                all().filter(|&p| f(a.mask[p as usize])).collect()
            };
            let mut of = None;
            let (title, groups) = match &view {
                View::Home => return None,
                View::Installed => {
                    let items = self.places.iter().flat_map(|p| &p.items);
                    let mut paths: Vec<u32> = items.flat_map(|i| i.paths.iter().copied()).collect();
                    paths.sort_unstable();
                    paths.dedup();
                    one("everything installed".into(), paths)
                }
                View::Space | View::AllRoots => (
                    format!(
                        "your Nix store  {}",
                        trek_core::format::bytes(a.total_bytes)
                    ),
                    self.store_map().to_vec(),
                ),
                View::Cleanup => one("everything that would go".into(), plan),
                View::Garbage => one("all the garbage".into(), mask(&|m| m == 0)),
                View::Shared => one("everything shared".into(), mask(&|m| m.count_ones() > 1)),
                View::Category(c) => one(
                    format!("kept only by {}", c.label()),
                    mask(&|m| m == c.bit()),
                ),
                View::Frees(b) => {
                    let t = s.lookup(b)?;
                    let paths = all().filter(|&p| a.owner[p as usize] == t).collect();
                    one("everything it would free".into(), paths)
                }
                View::Group(names, running) => {
                    let sh = self.sharing.as_ref()?;
                    let g = find_group(&d, sh, names, *running)?;
                    one("everything in this group".into(), sh.paths(s, g))
                }
                View::NeedsAll(b) => needs(s.lookup(b)?),
                View::Needs(b) => {
                    // Each at its own size: with deps they would overlap,
                    // and only-via leaves most of them out.
                    let p = s.lookup(b)?;
                    let direct: Vec<u32> =
                        s.refs.succ(p).iter().copied().filter(|&c| c != p).collect();
                    of = Some(closure(p).iter().map(|&c| s.nar_size[c as usize]).sum());
                    let n = direct.len() as u64;
                    one(plural(n, "direct need", "direct needs"), direct)
                }
                View::Build(b, deep) => {
                    // What the recipes made that is here: the compilers
                    // and libraries, rather than the tiny recipes.
                    let drv = build::recipe(s, s.lookup(b)?)?;
                    let mut uses = vec![false; s.len()];
                    let inputs = if *deep {
                        closure(drv)
                    } else {
                        s.refs.succ(drv).to_vec()
                    };
                    for p in inputs {
                        uses[p as usize] = p != drv;
                    }
                    let mut here: Vec<u32> = s
                        .drv_outputs
                        .iter()
                        .filter(|&&(r, _)| uses[r as usize])
                        .map(|&(_, o)| o)
                        .chain(all().filter(|&p| uses[p as usize] && !build::is_recipe(s, p)))
                        .collect();
                    here.sort_unstable();
                    here.dedup();
                    let what = if *deep {
                        "already here, of everything the build uses"
                    } else {
                        "already here, of what the build uses directly"
                    };
                    one(what.into(), here)
                }
                View::Search(_) if sel.is_none() => {
                    ("your Nix store".into(), self.store_map().to_vec())
                }
                View::Generations | View::Why(_) | View::Search(_) => needs(sel?),
            };
            self.page_map = Some(PageMap {
                key,
                of,
                title,
                groups,
                set_key: None,
                set: None,
                path: None,
            });
        }
        // What the cursor is on.
        let m = self.page_map.as_mut()?;
        m.path = match (&view, sel) {
            _ if follows => None,
            (View::Space | View::AllRoots | View::Category(_) | View::Cleanup, _) => None,
            // A recipe stands for what it made.
            (View::Build(..), Some(p)) if build::is_recipe(s, p) => s
                .drv_outputs
                .iter()
                .filter(|&&(r, _)| r == p)
                .map(|&(_, o)| o)
                .max_by_key(|&o| s.nar_size[o as usize]),
            (_, sel) => sel,
        };
        if m.set_key != row {
            // Everything a root keeps, shared or not.
            let keeps = |t: u32| -> Vec<bool> {
                let mut v = vec![false; s.len()];
                trek_core::graph::Marks::new(s.len()).reach(&a.gc, &[t], |p| v[p as usize] = true);
                v
            };
            m.set = match (&view, &row) {
                (View::Space, Some(Row::Bucket(b))) => {
                    let on = |m: u8| match b {
                        Bucket::Only(c) => m == c.bit(),
                        Bucket::Shared => m.count_ones() > 1,
                        Bucket::Garbage => m == 0,
                    };
                    Some(a.mask.iter().map(|&m| on(m)).collect())
                }
                (View::AllRoots | View::Category(_), Some(Row::Holder(h))) => {
                    Some(keeps(a.holders[*h].target))
                }
                (View::AllRoots, Some(Row::Group(g))) => self
                    .sharing
                    .as_ref()
                    .map(|sh| sh.group_of.iter().map(|x| x == g).collect()),
                _ => None,
            };
            m.set_key = row;
        }
        self.page_map
            .as_ref()
            .filter(|m| m.groups.iter().any(|g| g.bytes > 0))
    }

    /// Whether there is anything inside the selection to show.
    pub fn can_peek(&self) -> bool {
        self.selected_path().is_some()
            || matches!(self.selected_row(), Some(Row::Bucket(_) | Row::Group(_)))
    }

    /// What is inside the selection, or what it needs.
    pub fn peek(&mut self) -> Option<&Peek> {
        let d = self.data.clone()?;
        let row = self.selected_row()?.clone();
        let key = (self.data_seq, row);
        if self.peek.as_ref().is_none_or(|p| p.key != key) {
            let (a, s) = (&d.analysis, &d.snapshot);
            let (title, mut paths) = match &key.1 {
                Row::Bucket(b) => {
                    let on = |m: u8| match b {
                        Bucket::Only(c) => m == c.bit(),
                        Bucket::Shared => m.count_ones() > 1,
                        Bucket::Garbage => m == 0,
                    };
                    let all = 0..s.len() as u32;
                    (
                        "the biggest things here".to_string(),
                        all.filter(|&p| on(a.mask[p as usize])).collect(),
                    )
                }
                Row::Group(g) => (
                    "the biggest things here".to_string(),
                    self.sharing.as_ref()?.paths(s, *g as usize),
                ),
                _ => {
                    let p = self.selected_path()?;
                    let mut v = Vec::new();
                    trek_core::graph::Marks::new(s.len()).reach(&s.refs, &[p], |q| {
                        if q != p {
                            v.push(q);
                        }
                    });
                    let name = short(Some(&d), s.base_name(p));
                    (format!("the biggest things {name} needs"), v)
                }
            };
            paths.sort_unstable_by_key(|&p| (std::cmp::Reverse(s.nar_size[p as usize]), p));
            paths.truncate(200);
            self.peek = Some(Peek { key, title, paths });
        }
        self.peek.as_ref()
    }

    pub(super) fn push(&mut self, view: View) {
        let Some(d) = &self.data else { return };
        let (rows, truncated) = rows_for(
            d,
            &mut self.explorer,
            self.sharing.as_ref(),
            facts!(self),
            &view,
        );
        self.stack.push(Level {
            view,
            selected: snap(&rows, 0, 1),
            offset: 0,
            rows,
            truncated,
        });
    }

    /// The store path the selection stands for: a path, or a root's target.
    fn selected_path(&self) -> Option<u32> {
        let d = self.data.as_ref()?;
        match self.selected_row()? {
            Row::Holder(h) | Row::Gen(GenRow { holder: h, .. }) => {
                Some(d.analysis.holders[*h].target)
            }
            r => r.path(),
        }
    }

    /// Where the most telling route to `path` starts (a root's target), as
    /// the why view would show it; `None` when it's garbage or a root itself.
    pub fn route_start(&mut self, path: u32) -> Option<u32> {
        let d = self.data.as_ref()?;
        let e = self
            .explorer
            .get_or_insert_with(|| Explorer::new(&d.snapshot));
        let w = e.why(
            &d.snapshot,
            &d.analysis,
            &trek_core::report::current_holders(d),
            path,
        );
        (w.route.len() > 1).then(|| w.route[0])
    }

    /// The store path the selection stands for (public for the `c` menu).
    pub fn selection_path(&self) -> Option<u32> {
        self.selected_path()
    }

    /// `w`: why the selected path is here.
    pub fn open_why(&mut self) {
        self.open_with(View::Why, "select a root or a path to ask why it's here");
    }

    /// The root target `f` would show what removing frees: a selected root,
    /// or a selected path that a root points at.
    fn frees_target(&self) -> Option<u32> {
        let d = self.data.as_ref()?;
        match self.selected_row()? {
            Row::Holder(h) | Row::Gen(GenRow { holder: h, .. }) => {
                Some(d.analysis.holders[*h].target)
            }
            r => r
                .path()
                .filter(|&p| d.analysis.holders.iter().any(|h| h.target == p)),
        }
    }

    /// What the keys can do with the selection, for the key bar: it shows
    /// only the keys that work on the selected row.
    pub fn can_open(&self) -> bool {
        self.selected_row().is_some_and(|r| match r {
            Row::Group(_) => self.sharing.is_some(),
            Row::Package(p) => p.path.is_some(),
            r => r.selectable(),
        })
    }

    /// `w` and `y` work on a store path or a root.
    pub fn can_why(&self) -> bool {
        self.selected_path().is_some()
    }

    pub fn can_free(&self) -> bool {
        self.frees_target().is_some()
    }

    /// Whether `b` has somewhere new to go: the selection's recipe is here,
    /// and Enter wouldn't open the same page.
    pub fn can_build(&self) -> bool {
        match (&self.data, self.selected_path()) {
            (Some(d), Some(p)) => {
                !build::is_recipe(&d.snapshot, p) && build::recipe(&d.snapshot, p).is_some()
            }
            _ => false,
        }
    }

    /// `b`: what it takes to build the selection.
    pub fn open_build(&mut self) {
        let (Some(d), Some(p)) = (&self.data, self.selected_path()) else {
            self.toast("select a root or a path to see what building it takes".into());
            return;
        };
        if build::recipe(&d.snapshot, p).is_none() {
            self.toast("no recipe (.drv) on this machine makes this path".into());
            return;
        }
        self.push(View::Build(d.snapshot.base_name(p).to_string(), false));
    }

    /// `a`: on a needs page, switch between the first level down and
    /// everything. Same place in the trail, so esc still goes back from
    /// either; the cursor stays on the same path when both list it.
    pub fn toggle_all(&mut self) {
        let Some(d) = &self.data else { return };
        let view = match &self.level().view {
            View::Needs(b) => View::NeedsAll(b.clone()),
            View::NeedsAll(b) => View::Needs(b.clone()),
            View::Build(b, all) => View::Build(b.clone(), !all),
            View::Cleanup => return self.tick_all(),
            _ => {
                self.toast("a works on a needs or build page: ⏎ or b on a root or a path".into());
                return;
            }
        };
        let on = self.selected_path();
        let (rows, truncated) = rows_for(
            d,
            &mut self.explorer,
            self.sharing.as_ref(),
            facts!(self),
            &view,
        );
        let at = rows
            .iter()
            .position(|r| on.is_some() && r.path() == on)
            .unwrap_or(0);
        let lvl = self.stack.last_mut().expect("the trail is never empty");
        lvl.view = view;
        lvl.selected = snap(&rows, at, 1);
        lvl.offset = 0;
        lvl.rows = rows;
        lvl.truncated = truncated;
    }

    /// `f`: what removing the selected root would free.
    pub fn open_frees(&mut self) {
        let target = self.frees_target();
        match (target, &self.data) {
            (Some(t), Some(d)) => {
                let v = View::Frees(d.snapshot.base_name(t).to_string());
                if self.level().view != v {
                    self.push(v);
                }
            }
            _ => self.toast("f works on a GC root: select one (3: generations, 4: space)".into()),
        }
    }

    fn open_with(&mut self, view: fn(String) -> View, hint: &str) {
        let (Some(d), Some(p)) = (&self.data, self.selected_path()) else {
            self.toast(hint.into());
            return;
        };
        let v = view(d.snapshot.base_name(p).to_string());
        if self.level().view == v {
            return;
        }
        self.push(v);
    }

    // --- search (`/`) ---------------------------------------------------------

    /// Starts typing a search; reuses the search on screen if there is one.
    pub fn start_search(&mut self) {
        if self.data.is_none() {
            return;
        }
        if !matches!(self.level().view, View::Search(_)) {
            self.want_list();
            self.push(View::Search(String::new()));
        }
        self.typing = true;
    }

    /// The query being typed, changed by `edit`.
    pub fn edit_search(&mut self, edit: impl FnOnce(&mut String)) {
        let Some(d) = &self.data else { return };
        let Some(lvl) = self.stack.last_mut() else {
            return;
        };
        let View::Search(q) = &mut lvl.view else {
            return;
        };
        edit(q);
        self.all_found = false;
        let (rows, truncated) = rows_for(
            d,
            &mut self.explorer,
            self.sharing.as_ref(),
            facts!(self),
            &lvl.view,
        );
        lvl.rows = rows;
        lvl.truncated = truncated;
        lvl.selected = snap(&lvl.rows, 0, 1);
        lvl.offset = 0;
    }

    /// Esc while typing: drop the search and go back.
    pub fn cancel_search(&mut self) {
        self.typing = false;
        if matches!(self.level().view, View::Search(_)) {
            self.back();
        }
    }

    /// Esc: one step back along the trail. It never leaves the tab: only
    /// the tab keys do.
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
        let restored = self
            .parked
            .remove(&tab)
            .unwrap_or_else(|| vec![Level::new(tab.start())]);
        self.parked.insert(self.tab, current);
        self.stack = restored;
        self.tab = tab;
        self.rebuild_rows();
        self.want_config();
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
        let d = self.data.as_deref();
        self.stack
            .iter()
            .map(|l| match &l.view {
                View::Home => "home".into(),
                View::Installed => "installed".into(),
                View::Generations => "generations".into(),
                View::Space => "space".into(),
                View::AllRoots => "all roots".into(),
                View::Category(c) => c.label().into(),
                View::Shared => "shared".into(),
                View::Garbage => "garbage".into(),
                View::Cleanup => "clean up".into(),
                View::Frees(b) => format!("{} frees", short(d, b)),
                View::Why(b) => format!("why {}", short(d, b)),
                View::Needs(b) => format!("{} needs", short(d, b)),
                View::NeedsAll(b) => format!("all {} needs", short(d, b)),
                View::Build(b, _) => format!("building {}", short(d, b)),
                View::Search(q) if q.is_empty() => "search".into(),
                View::Search(q) => format!("search \"{}\"", trek_core::format::ellipsize(q, 24)),
                View::Group(..) => "shared group".into(),
            })
            .collect()
    }
}

fn gen_rows(history: &[Profile], profile: usize) -> impl Iterator<Item = Row> + '_ {
    let gens = history[profile].generations.iter().enumerate();
    gens.map(move |(index, g)| {
        Row::Gen(GenRow {
            profile,
            index,
            holder: g.holder,
        })
    })
}

/// Where Enter on a path goes: down to what it needs. For a recipe that is
/// what the build uses.
fn down(d: &Loaded, p: u32) -> View {
    let base = d.snapshot.base_name(p).to_string();
    if build::is_recipe(&d.snapshot, p) {
        View::Build(base, false)
    } else {
        View::Needs(base)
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
/// The view that opens sharing group `g`.
pub fn group_view(d: &Loaded, sh: &Sharing, g: usize) -> View {
    let names = sh
        .holders(g)
        .iter()
        .map(|h| {
            d.snapshot
                .base_name(d.analysis.holders[h].target)
                .to_string()
        })
        .collect();
    View::Group(names, !sh.running(g).is_empty())
}

/// The sharing group a `View::Group` names, if it still exists.
pub fn find_group(d: &Loaded, sh: &Sharing, names: &[String], running: bool) -> Option<usize> {
    let mut hs = Vec::with_capacity(names.len());
    for b in names {
        let t = d.snapshot.lookup(b)?;
        hs.push(d.analysis.holders.iter().position(|h| h.target == t)?);
    }
    hs.sort_unstable();
    sh.find(&hs, running)
}

/// Who keeps the group a `View::Group` names, from the names alone.
pub fn find_group_label(d: &Loaded, names: &[String], running: bool) -> String {
    let hs: Vec<usize> = names
        .iter()
        .filter_map(|b| d.snapshot.lookup(b))
        .filter_map(|t| d.analysis.holders.iter().position(|h| h.target == t))
        .collect();
    let mut s = trek_core::report::describe_set(d, &hs);
    if running {
        if !s.is_empty() {
            s.push_str(", ");
        }
        s.push_str("running programs");
    }
    s
}

/// Sharing groups the roots tab lists before saying "and N more".
const GROUPS_SHOWN: usize = 200;

pub fn rows_for(
    d: &Loaded,
    ex: &mut Option<Explorer>,
    sh: Option<&Sharing>,
    facts: Facts,
    view: &View,
) -> (Vec<Row>, Option<usize>) {
    let (history, insights) = (facts.history, facts.insights);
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
        View::Home => {
            let mut rows: Vec<Row> = (0..insights.len()).map(Row::Insight).collect();
            for profile in 0..history.len() {
                rows.extend(gen_rows(history, profile));
            }
            (rows, None)
        }
        View::Installed => {
            let mut rows = Vec::new();
            for (place, p) in facts.places.iter().enumerate() {
                if place > 0 {
                    rows.push(Row::Note(String::new()));
                }
                rows.push(Row::Place(place));
                if p.kind == installed::Kind::System {
                    if let Asked::Failed(e) = facts.asked {
                        rows.push(Row::Note(format!("couldn't read your config: {e}")));
                        rows.push(Row::Link(Link::ReadConfig));
                    } else if facts.ask {
                        rows.push(Row::Link(Link::ReadConfig));
                    }
                }
                rows.extend(p.items.iter().enumerate().map(|(index, i)| {
                    Row::Package(PkgRow {
                        place,
                        index,
                        path: i.path,
                    })
                }));
            }
            if rows.is_empty() {
                empty("nothing is installed: no profile or system was found")
            } else {
                (rows, None)
            }
        }
        View::Generations => {
            let mut rows = Vec::new();
            for (i, p) in history.iter().enumerate() {
                if !rows.is_empty() {
                    rows.push(Row::Note(String::new()));
                }
                rows.push(Row::Section(p.name.clone()));
                rows.extend(gen_rows(history, i));
            }
            if rows.is_empty() {
                empty("no generations found")
            } else {
                (rows, None)
            }
        }
        View::Space => {
            let mut cats = a.categories.clone();
            cats.sort_by_key(|c| std::cmp::Reverse(c.only_bytes));
            let mut rows = vec![Row::Section("kept by one kind of root".into())];
            rows.extend(cats.iter().map(|c| Row::Bucket(Bucket::Only(c.category))));
            rows.push(Row::Bucket(Bucket::Shared));
            rows.push(Row::Bucket(Bucket::Garbage));
            rows.push(Row::Note(String::new()));
            rows.push(Row::Section("look closer".into()));
            rows.push(Row::Link(Link::Cleanup));
            rows.push(Row::Link(Link::Roots));
            rows.push(Row::Link(Link::Sharing));
            (rows, None)
        }
        View::AllRoots => {
            let (mut rows, truncated) = cap((0..a.holders.len()).map(Row::Holder).collect());
            rows.push(Row::Note(String::new()));
            rows.push(Row::Section(SHARED_SECTION.into()));
            match sh {
                None => rows.push(Row::Note("working out who shares what…".into())),
                Some(sh) if sh.groups.is_empty() => rows.push(Row::Note(
                    "no store path is kept by more than one root".into(),
                )),
                Some(sh) => {
                    rows.extend((0..sh.groups.len().min(GROUPS_SHOWN) as u32).map(Row::Group));
                    if sh.groups.len() > GROUPS_SHOWN {
                        rows.push(Row::Note(format!(
                            "… and {} smaller groups (nix-trek shared lists them all)",
                            count((sh.groups.len() - GROUPS_SHOWN) as u64)
                        )));
                    }
                }
            }
            (rows, truncated)
        }
        View::Group(names, running) => {
            let Some(sh) = sh else {
                return empty("working out who shares what…");
            };
            let Some(g) = find_group(d, sh, names, *running) else {
                return empty("this group is gone: which roots share what has changed");
            };
            let hs = sh.holders(g).to_vec();
            let run = sh.running(g).to_vec();
            let mut rows = Vec::new();
            rows.push(Row::Section(format!(
                "kept by {}: removing all of them frees it{}",
                plural(hs.len() as u64, "root", "roots"),
                if run.is_empty() {
                    ""
                } else {
                    ", once the programs below exit"
                }
            )));
            rows.extend(hs.iter().map(|&h| Row::Holder(h)));
            if !run.is_empty() {
                rows.push(Row::Note(String::new()));
                rows.push(Row::Section(format!(
                    "in use by {}",
                    plural(run.len() as u64, "running program", "running programs")
                )));
                rows.extend(run.iter().map(|&h| Row::Holder(h)));
            }
            let paths = sh.paths(s, g);
            rows.push(Row::Note(String::new()));
            rows.push(Row::Section(format!(
                "its {}, biggest first",
                plural(paths.len() as u64, "path", "paths")
            )));
            let total = paths.len();
            rows.extend(paths.into_iter().take(ROW_LIMIT).map(Row::Path));
            (rows, (total > ROW_LIMIT).then_some(total))
        }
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
        View::Cleanup => (super::cleanup::rows(d, history, facts.choices), None),
        View::Garbage => {
            if a.biggest_garbage.is_empty() {
                return empty("no garbage: a cleanup would free nothing");
            }
            let total = a.garbage_paths as usize;
            let rows = a.biggest_garbage.iter().map(|&p| Row::Path(p)).collect();
            (rows, (total > a.biggest_garbage.len()).then_some(total))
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
                empty(
                    "removing this root frees nothing: other roots keep everything in it.  \
                     esc, then ⏎: what it needs · w: why it's here",
                )
            } else {
                cap(owned.into_iter().map(Row::Path).collect())
            }
        }
        View::Why(base) => {
            let Some(p) = s.lookup(base) else {
                return empty("this path is no longer in the store");
            };
            let e = ex.get_or_insert_with(|| Explorer::new(s));
            let w = e.why(s, a, &trek_core::report::current_holders(d), p);
            let mut rows = Vec::new();
            if w.garbage {
                rows.push(Row::Note(
                    "● garbage: nothing keeps it; gc would delete it".into(),
                ));
            } else {
                // A root's own target is "kept" by that root; say so plainly
                // and list the *other* roots whose closure contains it.
                let others: Vec<usize> = w
                    .kept_by
                    .iter()
                    .copied()
                    .filter(|&h| Some(h) != w.direct_holder)
                    .collect();
                if let Some(h) = w.direct_holder {
                    rows.push(Row::Section("it is a GC root itself".into()));
                    rows.push(Row::Holder(h));
                    rows.push(Row::Note(String::new()));
                }
                if others.is_empty() {
                    if w.direct_holder.is_some() {
                        rows.push(Row::Note("  no other root needs it".into()));
                    }
                } else {
                    rows.push(Row::Section(format!(
                        "{} {}, directly or through other paths",
                        if w.direct_holder.is_some() {
                            "also needed by"
                        } else {
                            "kept alive by"
                        },
                        plural(others.len() as u64, "root", "roots")
                    )));
                    const SHOWN: usize = 6;
                    rows.extend(others.iter().take(SHOWN).map(|&h| Row::Holder(h)));
                    if others.len() > SHOWN {
                        rows.push(Row::Note(format!(
                            "  … and {} more (nix-trek why prints them all)",
                            others.len() - SHOWN
                        )));
                    }
                }
                if w.route.len() > 1 {
                    rows.push(Row::Note(String::new()));
                    rows.push(Row::Section("shortest route from a root".into()));
                    rows.extend(w.route.iter().map(|&v| Row::Step(v, w.route[0])));
                }
            }
            rows.push(Row::Note(String::new()));
            rows.push(Row::Section(if w.direct_users.is_empty() {
                "nothing uses it directly".into()
            } else {
                format!("used directly by {}", count(w.direct_users.len() as u64))
            }));
            let total = w.direct_users.len();
            rows.extend(w.direct_users.iter().take(ROW_LIMIT).map(|&u| Row::Path(u)));
            (rows, (total > ROW_LIMIT).then_some(total))
        }
        View::Needs(base) => {
            let Some(p) = s.lookup(base) else {
                return empty("this path is no longer in the store");
            };
            let e = ex.get_or_insert_with(|| Explorer::new(s));
            let deps = e.dependencies(s, p);
            if deps.is_empty() {
                empty("it needs nothing else")
            } else {
                cap(deps.into_iter().map(Row::Dep).collect())
            }
        }
        View::Build(base, all) => {
            let Some(p) = s.lookup(base) else {
                return empty("this path is no longer in the store");
            };
            let Some(drv) = build::recipe(s, p) else {
                return empty("no recipe (.drv) on this machine makes this path");
            };
            let e = ex.get_or_insert_with(|| Explorer::new(s));
            let (mut recipes, mut files) = (Vec::new(), Vec::new());
            for i in build::inputs(s, e, drv, *all) {
                match i {
                    build::Input::Recipe { path, result } => {
                        recipes.push(Row::Recipe(path, result));
                    }
                    build::Input::File { path } => files.push(Row::Path(path)),
                }
            }
            if recipes.is_empty() && files.is_empty() {
                return empty("the recipe uses nothing else");
            }
            let mut rows = Vec::new();
            for (title, group) in [("other recipes", recipes), ("plain files", files)] {
                if group.is_empty() {
                    continue;
                }
                if !rows.is_empty() {
                    rows.push(Row::Note(String::new()));
                }
                rows.push(Row::Section(format!(
                    "{title} ({})",
                    count(group.len() as u64)
                )));
                rows.extend(group);
            }
            (rows, None)
        }
        View::NeedsAll(base) => {
            let Some(p) = s.lookup(base) else {
                return empty("this path is no longer in the store");
            };
            let e = ex.get_or_insert_with(|| Explorer::new(s));
            // Never cut short: this is the list to copy or bundle from.
            let all = e.closure_list(s, p);
            (all.into_iter().map(Row::Path).collect(), None)
        }
        View::Search(q) => find::rows(d, &facts.find, q),
    }
}
