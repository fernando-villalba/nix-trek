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
use trek_core::history::{Generation, Profile};
use trek_core::insights::{Goto, Insight};
use trek_core::installed::{self, Config, Origins, Place};
use trek_core::load::{Loaded, load};
use trek_core::projects::Project;
use trek_core::roots::{Category, Sudo};
use trek_core::sharing::{Sharing, sharing};
use trek_core::store::LoadOptions;
use trek_core::watch::{Fingerprint, Watcher};

use super::cleanup::Cleaning;
use super::find::{self, List};
use super::help::Help;
use super::lists::{down, group_view, rows_for, short};
use super::map::{PageMap, Peek};
use super::narrow::Narrow;
use super::theme::Theme;
use super::treemap;
use super::update::{self, Update};
use crate::settings::Origin;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Tab {
    Home,
    Installed,
    Generations,
    Space,
    Config,
}

impl Tab {
    /// In order: the first is key `1`.
    pub const ALL: [Tab; 5] = [
        Tab::Home,
        Tab::Installed,
        Tab::Generations,
        Tab::Space,
        Tab::Config,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Tab::Home => "home",
            Tab::Installed => "installed",
            Tab::Generations => "generations",
            Tab::Space => "space",
            Tab::Config => "config",
        }
    }

    fn start(self) -> View {
        match self {
            Tab::Home => View::Home,
            Tab::Installed => View::Installed,
            Tab::Generations => View::Generations,
            Tab::Space => View::Space,
            Tab::Config => View::Config,
        }
    }
}

/// What a click on the screen picks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hit {
    /// A page's name in the header.
    Tab(Tab),
    /// A row of the list, by its index.
    Row(usize),
    /// A box of the map: a store path.
    Path(u32),
    /// A message, over what's under it: a click puts it away.
    Message,
    /// A box over the page (help, a menu, the `:` line's suggestions): a
    /// click in it is on it, not the page.
    Over,
    /// A heading of help: a click opens it or closes it.
    HelpTopic(usize),
    /// A command of the `c` menu: a click does what Enter does on it.
    MenuItem(usize),
    /// A suggestion of the `:` line: a click takes it, as Enter would.
    Suggestion(usize),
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
    /// The next one: what an update would change.
    Next,
    /// Two generations of a profile (by its path), the older one first.
    Compare(String, u32, u32),
    /// Any two store paths (full paths), the one that came first first.
    Diff(String, String),
    /// Where the space is: one row per bucket.
    Space,
    /// What your NixOS config sets, file by file.
    Config,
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
    /// What one holder frees alone: the base name of its target, and its
    /// kind, as two roots of two kinds can point at one path.
    Frees(String, trek_core::roots::Category),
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
    /// Store paths, and packages of nixpkgs, whose name has the text.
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

impl Bucket {
    /// Whether a path that these kinds of root keep is in it.
    pub fn holds(self, mask: u8) -> bool {
        match self {
            Bucket::Only(c) => mask == c.bit(),
            Bucket::Shared => mask.count_ones() > 1,
            Bucket::Garbage => mask == 0,
        }
    }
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
    /// The generation an update would make.
    Next,
    /// Work out what the previewed change would take.
    Cost,
    /// Ask what the latest nixpkgs is.
    LookForUpdate,
    /// See what one of them would change: which, in the last check.
    Preview(usize),
    /// More of the store paths a search found: how many it would show (at
    /// most `ROW_LIMIT`), of how many.
    AllFound(usize, usize),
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
    /// Look everywhere for what a filter didn't find.
    SearchFor,
    /// What running programs use.
    InUse,
    /// Name the running programs Nix hides, which takes sudo.
    ShowPrograms,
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

/// A row that opens to list what it counts.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum Fold {
    /// What came, or went, with this package alone.
    Brought(String),
    /// The packages rebuilt at the same version: the row's words.
    Rebuilt(String),
    /// Everything else that changed in the store.
    Elsewhere,
}

/// What lists are made of, beyond the store.
pub struct Facts<'a> {
    pub history: &'a [Profile],
    pub choices: &'a [Choice],
    pub groups: &'a cleanup::Groups,
    pub projects: &'a [Project],
    pub insights: &'a [Insight],
    pub places: &'a [Place],
    /// There is a config, and it takes a key press to read it.
    pub ask: bool,
    pub asked: &'a Asked,
    /// Read, but not which settings of yours brought packages: why.
    pub no_switches: Option<&'a str>,
    pub find: find::Facts<'a>,
    /// There is a config, so a next generation to look at.
    pub next: bool,
    /// On NixOS without a config: why, and how to name one.
    pub no_config: &'a str,
    pub update: &'a Update,
    /// The comparisons of the pages in the trail.
    pub compared: &'a [super::compare::Compared],
    pub yours: &'a super::config::Page,
    /// The rows of changes that are open.
    pub folds: &'a std::collections::BTreeSet<Fold>,
    /// What nixpkgs says the store's packages are, once read.
    pub described: Option<&'a trek_core::describe::Descriptions>,
}

/// `Facts` from an app's fields, leaving the others free to change.
macro_rules! facts {
    ($app:expr) => {
        Facts {
            history: &$app.history,
            choices: &$app.choices,
            groups: &$app.groups,
            projects: &$app.projects,
            insights: &$app.insights,
            places: &$app.places,
            ask: $app.config.is_some() && $app.asked == Asked::No,
            asked: &$app.asked,
            no_switches: $app.origins.as_ref().and_then(|o| o.no_switches.as_deref()),
            next: $app.config.is_some(),
            no_config: &$app.no_config,
            update: &$app.update,
            compared: &$app.compared,
            yours: &$app.yours,
            folds: &$app.folds,
            described: $app.described.as_deref(),
            find: find::Facts {
                list: &$app.list,
                fetching: $app.fetching.is_some(),
                error: $app.list_error.as_deref(),
            },
        }
    };
}

/// A why page's root, by kind (`report::by_kind`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KindRow {
    /// Index into `analysis.holders`.
    pub holder: usize,
    /// The kind's word, on the first of its roots.
    pub word: Option<trek_core::roots::Category>,
    /// The width the words take, the widest and two spaces.
    pub pad: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Row {
    /// Index into `App::insights`.
    Insight(usize),
    /// A step of the end every route shares, and how far down it is.
    Ending(u32, usize),
    /// A path that holds where every route meets, and how many routes
    /// come through it.
    HeldBy(trek_core::routes::HeldBy),
    /// A generation, in a profile's history.
    Gen(GenRow),
    /// Old generations that share what they keep: their place in
    /// `App::groups`.
    Gens(usize),
    /// A way into a closer look, at the end of the space page.
    Link(Link),
    Bucket(Bucket),
    /// A heading: index into `App::places`.
    Place(usize),
    Package(PkgRow),
    /// Index into `analysis.holders`.
    Holder(usize),
    /// A root on a why page, under the word of its kind, as a path's
    /// "kept by" says it; acts as the root it is.
    ByKind(KindRow),
    /// A store path id.
    Path(u32),
    /// One step of a route from a root: the path, where the route starts
    /// (a root's target), and where `nix why-depends` can start for it
    /// (`Why::depends_from`).
    Step(u32, u32, Option<u32>, usize),
    /// A recipe a build uses, and the size of what it makes when that is
    /// on this machine.
    Recipe(u32, Option<u64>),
    /// A direct dependency, with its sizes.
    Dep(Dep),
    /// What an update does to a package: its place in the preview, and
    /// where the package is now.
    Change(usize, Option<u32>),
    /// A service or file a rebuild changes: its place in the preview.
    Piece(usize),
    /// "and 34 packages rebuilt at the same version": what it says. It
    /// lights those packages on the map, and opens to list them.
    Rebuilt(String),
    /// One of those, by name, under it when it's open.
    RebuiltOne(String),
    /// "▸ 38 more it needs", under a package's row (its place in the
    /// preview): what came, or went, with it alone. It opens to list them.
    Brings(usize),
    /// One of those: the package's place, and its own in the list.
    Brought(usize, usize),
    /// "▸ 13 more store changes": everything else diff-closures lists,
    /// between generations (unit files, wrappers, the systems). It opens.
    Elsewhere,
    /// One of those: its place in the list.
    ElsewhereOne(usize),
    /// A setting of your config: its file, its place in it, and how much
    /// of its name the heading above it says.
    Setting(usize, usize, usize),
    /// Settings whose names start the same, under one heading that opens
    /// and closes: their file, and the first of them.
    Bunch(usize, usize),
    /// One thing in a list a setting is: its file, the setting, and its
    /// place in the list.
    Item(usize, usize, usize),
    /// After an open list's things: how many more Nix didn't give.
    More(usize),
    /// The config shown was kept from an earlier run: since when.
    Kept,
    /// A setting that does nothing: its file, and its place in it.
    Idle(usize, usize),
    /// One of your flake's inputs; one that is worth a look; and several
    /// versions of one thing.
    Input(usize),
    Worry(usize),
    Copies(usize),
    /// A project that keeps things: its place among them.
    Project(usize),
    /// A thing and what it is.
    Fact(&'static str, String),
    /// Something Nix said; the inspector has all of it.
    Said(String),
    /// A package of nixpkgs a search found, and why it did.
    Found(usize, trek_core::nixpkgs::Why),
    /// Text with nothing to select, e.g. "nothing here".
    Note(String),
    /// A group heading inside a list; the cursor skips it.
    Section(String),
    /// A heading with a line across, and what goes beside it.
    Divider {
        title: String,
        note: String,
    },
    /// The heading of the sharing map, with columns of its own.
    SharingHeading,
    /// A sharing group: index into `Sharing::groups`.
    Group(u32),
}

impl Row {
    pub fn divider(title: &str, note: &str) -> Row {
        Row::Divider {
            title: title.into(),
            note: note.into(),
        }
    }

    /// A heading over the rows below it, up to the next heading: a filter
    /// keeps it over the rows it keeps.
    pub fn is_heading(&self) -> bool {
        matches!(
            self,
            Row::Divider { .. } | Row::Place(_) | Row::Section(_) | Row::SharingHeading
        )
    }

    pub fn selectable(&self) -> bool {
        !matches!(
            self,
            Row::Note(_)
                | Row::More(_)
                | Row::Kept
                | Row::Section(_)
                | Row::Divider { .. }
                | Row::SharingHeading
                | Row::Place(_)
        )
    }

    /// The root a row is, if it is one: a holder, a root under the word
    /// of its kind, or a generation. Index into `analysis.holders`.
    pub fn holder(&self) -> Option<usize> {
        match self {
            Row::Holder(h)
            | Row::ByKind(KindRow { holder: h, .. })
            | Row::Gen(GenRow { holder: h, .. }) => Some(*h),
            _ => None,
        }
    }

    /// The store path a row stands for, if it is one.
    pub fn path(&self) -> Option<u32> {
        match self {
            Row::Path(p) | Row::Step(p, ..) | Row::Recipe(p, _) => Some(*p),
            Row::Ending(p, _) => Some(*p),
            Row::HeldBy(h) => Some(h.path),
            Row::Dep(d) => Some(d.path),
            Row::Package(p) => p.path,
            Row::Change(_, p) => *p,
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

/// Where the cursor starts on a page.
fn first_row(d: &Loaded, l: &Level) -> usize {
    // What is there before what could be.
    let generation = |r: &Row| matches!(r, Row::Gen(_));
    let recipe = |r: &Row| matches!(r, Row::Path(p) if d.snapshot.is_derivation(*p));
    match l.view {
        // Only recipes in the store: what you were after is in nixpkgs.
        View::Search(_)
            if l.rows.iter().any(recipe)
                && l.rows
                    .iter()
                    .all(|r| !matches!(r, Row::Path(_)) || recipe(r)) =>
        {
            let found = l.rows.iter().position(|r| matches!(r, Row::Found(..)));
            found.unwrap_or_else(|| snap(&l.rows, 0, 1))
        }
        View::Generations => {
            let first = l.rows.iter().position(generation);
            first.unwrap_or_else(|| snap(&l.rows, 0, 1))
        }
        // Past the line that asks for a password.
        View::AllRoots | View::Category(_) => {
            let root = |r: &Row| matches!(r, Row::Holder(_) | Row::ByKind(_));
            let first = l.rows.iter().position(root);
            first.unwrap_or_else(|| snap(&l.rows, 0, 1))
        }
        _ => snap(&l.rows, 0, 1),
    }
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
    /// What the cursor was on before a reload, until it's found again.
    pub(super) on: Option<String>,
    /// The cursor is still where the page put it: with new rows, it goes
    /// where the page starts them.
    start: bool,
    /// The filter, and the order.
    pub narrow: Narrow,
}

impl Level {
    /// What the cursor is to go back to.
    pub(super) fn on_row(&self) -> Option<String> {
        self.on.clone()
    }

    pub(super) fn put_on(&mut self, on: Option<String>) {
        self.on = on;
    }

    fn new(view: View) -> Level {
        Level {
            view,
            selected: 0,
            offset: 0,
            rows: Vec::new(),
            truncated: None,
            on: None,
            start: false,
            narrow: Narrow::default(),
        }
    }
}

/// The store as read, and what follows from it.
pub struct Reading {
    data: Loaded,
    history: Vec<Profile>,
    choices: Vec<Choice>,
    groups: cleanup::Groups,
    projects: Vec<Project>,
    insights: Vec<Insight>,
    /// Who asked for what is installed, if an earlier run found out.
    origins: Option<Origins>,
    config: Option<Config>,
    /// On NixOS without a config: why, and how to name one.
    no_config: String,
    /// What it's made from, if it's a flake.
    flake: Option<trek_core::inputs::Flake>,
    /// The roots were read with sudo and couldn't be because what sudo was
    /// given has lapsed.
    sudo_lapsed: bool,
}

impl Reading {
    fn new(data: Loaded) -> Reading {
        let history = trek_core::history::history(&data);
        let choices = cleanup::choices(&data, &history);
        // Each walks the store again, apart from the others, and the first
        // frame with data waits for all three: side by side.
        let (insights, groups, projects) = std::thread::scope(|s| {
            let insights = s.spawn(|| trek_core::insights::insights(&data, &history));
            let projects = s.spawn(|| trek_core::projects::projects(&data));
            let groups = cleanup::groups(&data, &history, &choices);
            let insights = insights.join().expect("insights");
            (insights, groups, projects.join().expect("projects"))
        });
        Reading {
            insights,
            groups,
            choices,
            projects,
            history,
            data,
            origins: None,
            config: None,
            no_config: String::new(),
            flake: None,
            sudo_lapsed: false,
        }
    }
}

pub enum Msg {
    /// A reading of the store, numbered by `reload`.
    Loaded(u64, Box<Result<Reading, String>>),
    /// The sharing map for reading `n`, worked out after it arrived.
    Sharing(u64, Box<Sharing>),
    /// What nixpkgs says reading `n`'s packages are, read off the list.
    Described(u64, u64, Option<Arc<trek_core::describe::Descriptions>>),
    /// What reading the system config gave.
    Config(Result<Origins, String>),
    /// What the system config sets.
    Settings(Box<Result<trek_core::config::YourConfig, String>>),
    /// How a cleanup ended.
    Cleaned(Box<Result<Progress, Failure>>),
    /// Something came of looking for an update.
    Update(u64, Box<update::Answer>),
    /// The list of nixpkgs, read or downloaded.
    List(Result<Box<trek_core::nixpkgs::Packages>, String>),
    /// What takes the room in a folder in the store (`inside_of`): the
    /// reading its id is of, the id, and what was found.
    Inside(u64, u32, Vec<(String, u64)>),
}

pub struct App {
    pub opts: LoadOptions,
    pub theme: Theme,
    /// While `:theme`'s suggestions are shown in the one picked, the theme
    /// before: what Esc puts back.
    pub theme_before: Option<Theme>,
    /// Where the last frame drew what a click can pick: rebuilt each frame.
    pub hits: Vec<(ratatui::layout::Rect, Hit)>,
    /// When and where the last click did more than pick: a second click
    /// there, at once, is a double-click's, and falls on nothing.
    pub took: Option<(std::time::Instant, u16, u16)>,
    pub data: Option<Arc<Loaded>>,
    /// The sharing map for `data`, once worked out (it takes a moment on a
    /// big store, so it follows the first frame).
    pub sharing: Option<Sharing>,
    /// The generations of every profile, and what each changed.
    pub history: Vec<Profile>,
    /// The generations a cleanup could delete, and the ones ticked (by
    /// link, which no reload changes).
    pub choices: Vec<Choice>,
    pub groups: cleanup::Groups,
    /// The projects that keep things; ticked by folder.
    pub projects: Vec<Project>,
    pub ticked: BTreeSet<String>,
    pub(super) plan: Option<Plan>,
    /// The cleanup dialog.
    pub cleaning: Option<Cleaning>,
    /// Set when a cleanup needs sudo; the run loop suspends the screen.
    pub want_sudo_cleanup: bool,
    /// All of its question has been on screen.
    pub question_seen: bool,
    /// How many of the question's lines fit: what PageDown moves by.
    pub question_page: usize,
    /// Quit once the cleanup under way has stopped.
    pub leaving: bool,
    /// Only drawing pictures: a cleanup deletes nothing.
    pub pretend: bool,
    /// For tests: nothing beyond the app is asked anything.
    pub offline: bool,
    /// Home's status lines, most important first.
    pub insights: Vec<Insight>,
    /// What is installed.
    pub places: Arc<Vec<Place>>,
    /// Who asked for it, once known.
    origins: Option<Origins>,
    /// The machine's config, and whether it has been read.
    pub config: Option<Config>,
    /// On NixOS without a config: why, and how to name one.
    pub no_config: String,
    pub asked: Asked,
    /// `r` on a flake that was read before: read it again once loaded.
    read_again: bool,
    /// The `flake` setting.
    flake: String,
    /// Where the `flake` setting came from (`flake_arg`).
    flake_origin: Origin,
    /// The next generation, as far as it is known.
    pub update: Update,
    /// The generation to compare others with, by link.
    /// While picking what to compare it with: the generation `d` was
    /// pressed on, by link.
    pub(super) picking: Option<String>,
    /// While picking what to compare it with: the store path `d` was
    /// pressed on, as a full path.
    pub(super) picking_path: Option<String>,
    /// What each comparison in the trail found.
    pub(super) compared: Vec<super::compare::Compared>,
    /// What your config sets.
    pub yours: super::config::Page,
    /// The rows of changes that are open.
    pub folds: std::collections::BTreeSet<Fold>,
    /// What deleting generations loses, each read once.
    pub(super) losses: trek_core::cleanup::Losses,
    /// What nixpkgs says the packages in the store are, once read off
    /// the downloaded list: only their names' lines, not the whole list.
    pub described: Option<Arc<trek_core::describe::Descriptions>>,
    /// The list has been looked for since the last reading: without it,
    /// `described` stays empty and the inspector offers to get it.
    pub described_read: bool,
    /// Which read of them is the last asked for.
    pub described_asked: u64,
    /// That read is under way: its answer comes while the app waits for
    /// a key, which mustn't keep the screen from showing it.
    pub describing: bool,
    /// The list of nixpkgs, and a download of it under way.
    pub list: List,
    pub fetching: Option<Arc<trek_core::nixpkgs::Fetch>>,
    pub list_error: Option<String>,
    /// The search on screen as it was before it was changed (`s`), and
    /// whether it showed every path: esc puts it back.
    search_was: Option<(String, bool)>,
    pub(super) have: Option<Arc<trek_core::report::Have>>,
    /// The whole store's map, for home and space.
    pub(super) store_map: Option<Vec<treemap::Group>>,
    pub(super) page_map: Option<PageMap>,
    pub(super) peek: Option<Peek>,
    /// Which reading `data` is.
    pub(super) data_seq: u64,
    pub(super) load_seq: u64,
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
    /// `m`: the map hidden, on every page that has one.
    /// `None`: as the page and the screen have it (`map_by_default`).
    pub map_hidden: Option<bool>,
    /// The screen's width at the last frame.
    pub width: u16,
    /// How far down the inspector is scrolled (shift ↑↓), and what it was
    /// showing then: anything else starts at its top.
    pub inspector_scroll: usize,
    pub(super) scrolled_for: Option<(View, Option<String>)>,
    /// The last frame had an inspector: only then do its keys scroll it.
    pub(super) inspector_drawn: bool,
    pub help: Option<Help>,
    /// The command menu (`c`), frozen at the moment it opened.
    pub command: Option<CommandMenu>,
    /// The `:` line, while it's open.
    pub prompt: Option<super::prompt::Prompt>,
    pub toast: Option<(String, Instant)>,
    pub spinner: usize,
    pub quit: bool,
    /// Set when the user asked for sudo; the run loop suspends the screen.
    pub want_sudo: bool,
    /// Rows the list area showed last frame, for paging.
    pub page: usize,
    /// Where on screen the selected row was drawn last frame, so a message
    /// doesn't cover it.
    pub cursor_y: Option<u16>,
    impact_cache: HashMap<u32, Impact>,
    /// What's at the top of a "source" folder and how big, by path: `None`
    /// while it's being looked through.
    inside: HashMap<u32, Option<Vec<(String, u64)>>>,
    /// Graph state for why / needs, built on first use for each snapshot.
    explorer: Option<Explorer>,
    /// True while typing a filter (`/`) or a search (`s`): keys edit it.
    pub typing: bool,
    pub(super) tx: Sender<Msg>,
    pub rx: Receiver<Msg>,
    watcher: Watcher,
    last_fp: Option<Fingerprint>,
    last_check: Instant,
    /// The last refresh failed, and what was read before stays: when to try
    /// again, and how long it waited this time.
    pub retry: Option<(Instant, Duration)>,
    /// Someone asked for a reading (`r`): the reading with this number or
    /// a later one says how it went. One nobody asked for, as while a build
    /// changes the store every second, says nothing.
    told: Option<u64>,
    /// A reading was asked for while one was under way: another follows it.
    pub(super) again: bool,
    /// The first reading made after the last cleanup ended: one before
    /// would give the store's size from before it.
    pub(super) after_cleanup: u64,
    /// How long the last reading took to be read, by when it was.
    read_took: (Duration, Instant),
    /// When the last reading was done, sharing map and all, and how long
    /// to rest after it before reading a change nobody asked about.
    rest: (Instant, Duration),
}

pub const ROW_LIMIT: usize = 500;

impl App {
    /// The page's right pane is a map: not Home, not a search's ways in,
    /// not the config's file.
    pub fn has_map_pane(&self) -> bool {
        !matches!(self.level().view, View::Home | View::Config) && self.found().is_none()
    }

    /// Whether this page draws its map.
    pub fn map_shown(&self) -> bool {
        !self.map_hidden.unwrap_or(!self.map_by_default()) || !self.has_map_pane()
    }

    /// Whether the map shows until `m` says otherwise. Not comparing two
    /// generations on a narrow screen: there the map would go on top of a
    /// long list and leave it a few rows.
    fn map_by_default(&self) -> bool {
        !(matches!(self.level().view, View::Compare(..) | View::Diff(..))
            && self.width < super::ui::INSPECTOR_MIN_WIDTH)
    }

    /// `flake`: the `flake` setting, and where it came from.
    pub fn new(opts: LoadOptions, theme: Theme, sudo: bool, flake: (&str, Origin)) -> App {
        let mut app = App::blank(opts, theme, sudo, flake);
        app.reload();
        app
    }

    /// An app with nothing read yet.
    fn blank(opts: LoadOptions, theme: Theme, sudo: bool, flake: (&str, Origin)) -> App {
        let (tx, rx) = channel();
        let watcher = Watcher::new(&opts.db_path);
        App {
            opts,
            theme,
            theme_before: None,
            hits: Vec::new(),
            took: None,
            data: None,
            history: Vec::new(),
            choices: Vec::new(),
            groups: Default::default(),
            projects: Vec::new(),
            ticked: BTreeSet::new(),
            plan: None,
            cleaning: None,
            update: Update::default(),
            picking: None,
            picking_path: None,
            compared: Vec::new(),
            yours: super::config::Page::default(),
            folds: Default::default(),
            losses: Default::default(),
            list: List::default(),
            fetching: None,
            described: None,
            described_read: false,
            described_asked: 0,
            describing: false,
            list_error: None,
            search_was: None,
            have: None,
            want_sudo_cleanup: false,
            question_seen: false,
            question_page: 1,
            leaving: false,
            pretend: false,
            offline: false,
            insights: Vec::new(),
            store_map: None,
            page_map: None,
            peek: None,
            places: Arc::default(),
            flake: flake.0.to_string(),
            flake_origin: flake.1,
            origins: None,
            config: None,
            no_config: String::new(),
            asked: Asked::No,
            read_again: false,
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
            map_hidden: None,
            width: 0,
            inspector_scroll: 0,
            scrolled_for: None,
            inspector_drawn: false,
            help: None,
            command: None,
            prompt: None,
            toast: None,
            spinner: 0,
            quit: false,
            want_sudo: false,
            page: 10,
            cursor_y: None,
            impact_cache: HashMap::new(),
            inside: HashMap::new(),
            explorer: None,
            typing: false,
            tx,
            rx,
            watcher,
            last_fp: None,
            last_check: Instant::now(),
            retry: None,
            told: None,
            again: false,
            after_cleanup: 0,
            read_took: (Duration::ZERO, Instant::now()),
            rest: (Instant::now(), Duration::ZERO),
        }
    }

    /// An app over data already loaded (tests).
    #[cfg(test)]
    pub fn new_with(data: Loaded, theme: Theme) -> App {
        let r = Reading::new(data);
        App {
            history: r.history,
            choices: r.choices,
            groups: r.groups,
            insights: r.insights,
            places: Arc::new(installed::places(&r.data, None)),
            sharing: Some(sharing(&r.data.snapshot, &r.data.analysis)),
            data: Some(Arc::new(r.data)),
            pretend: true,
            offline: true,
            ..App::blank(LoadOptions::default(), theme, false, ("", Origin::Default))
        }
    }

    /// The `flake` setting, and where it came from (tests).
    #[cfg(test)]
    pub fn given_flake(&mut self, flake: &str, origin: Origin) {
        (self.flake, self.flake_origin) = (flake.into(), origin);
    }

    /// What was found inside folder `p`, whatever kind of path it is
    /// (tests: no fixture has a folder of files).
    #[cfg(test)]
    pub fn inside_found(&self, p: u32) -> Option<&Vec<(String, u64)>> {
        self.inside.get(&p)?.as_ref()
    }

    /// Whether another reading follows the one under way (tests).
    #[cfg(test)]
    pub fn reads_again(&self) -> bool {
        self.again
    }

    /// What a reload does, at once and without the sharing map (tests).
    #[cfg(test)]
    pub fn reload_with(&mut self, data: Loaded) {
        // The config is where it was.
        let mut r = Reading::new(data);
        r.config = self.config.clone();
        // The one under way, else one started now.
        if !self.loading {
            self.load_seq += 1;
        }
        self.on_msg(Msg::Loaded(self.load_seq, Box::new(Ok(r))));
    }

    #[cfg(test)]
    pub fn finish_sharing(&mut self) {
        let d = self.data.clone().unwrap();
        let sh = sharing(&d.snapshot, &d.analysis);
        self.on_msg(Msg::Sharing(self.data_seq, Box::new(sh)));
    }

    /// Starts reading everything in the background.
    pub fn reload(&mut self) {
        if self.loading {
            self.again = true;
            return;
        }
        if self.offline {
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
            // Finding the config needs nothing from the store's database:
            // it goes alongside the reading, which takes far longer.
            let nixos = trek_core::system::is_nixos();
            let (found, read) = std::thread::scope(|s| {
                let found = s.spawn(|| {
                    let config = installed::find_config(&flake, nixos);
                    let no_config = if config.is_none() && nixos {
                        installed::no_config()
                    } else {
                        String::new()
                    };
                    let flake = config.as_ref().and_then(trek_core::inputs::Flake::read);
                    (config, no_config, flake)
                });
                let read = load(&opts, sudo);
                (found.join().expect("find the config"), read)
            });
            let r = read.map(|l| {
                let mut r = Reading::new(l);
                (r.config, r.no_config, r.flake) = found;
                r.origins = installed::remembered(&r.data);
                let failed = r.data.roots_error.is_some() && sudo != Sudo::No;
                r.sudo_lapsed = failed && trek_core::roots::sudo_lapsed();
                r
            });
            let _ = tx.send(Msg::Loaded(seq, Box::new(r)));
        });
    }

    pub fn on_msg(&mut self, msg: Msg) {
        match msg {
            Msg::Sharing(seq, sh) => {
                if seq == self.data_seq {
                    let (read, at) = self.read_took;
                    let rest = trek_core::watch::rest_after(read + at.elapsed());
                    self.rest = (Instant::now(), rest);
                    self.sharing = Some(*sh);
                    // The reading before is gone by now, and its map.
                    super::give_back_memory();
                    self.rebuild_rows();
                    // Back on the group a reload took away for a moment.
                    self.select_named();
                }
            }
            Msg::Update(round, a) => self.on_update(round, *a),
            Msg::List(r) => self.got_list(r),
            Msg::Described(seq, asked, d) => {
                if seq == self.data_seq && asked == self.described_asked {
                    self.describing = false;
                    self.described = d;
                    self.described_read = true;
                    self.rebuild_rows();
                }
            }
            // Ids are another reading's after a reload: one from before
            // would be put on another path.
            Msg::Inside(seq, p, v) => {
                if seq == self.data_seq {
                    self.inside.insert(p, Some(v));
                }
            }
            Msg::Cleaned(r) => self.cleaned(*r),
            Msg::Settings(r) => self.got_settings(*r),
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
                // The packages are in another order now: every page of
                // the trail stays on the same one, unless its cursor
                // hasn't moved yet.
                self.name_moved_selections();
                self.rebuild_rows();
                self.select_named();
            }
            Msg::Loaded(seq, r) => {
                self.loading = false;
                let again = std::mem::take(&mut self.again);
                self.loaded(seq, *r);
                // Asked for while this one was read: it may not have seen
                // what was asked about.
                if again && !self.loading {
                    self.reload();
                }
            }
        }
    }

    fn loaded(&mut self, seq: u64, r: Result<Reading, String>) {
        match r {
            Ok(Reading {
                data: l,
                history,
                choices,
                groups,
                projects,
                insights,
                origins,
                config,
                no_config,
                flake,
                sudo_lapsed,
            }) => {
                let first = self.data.is_none();
                if let Some(e) = &l.roots_error {
                    if self.sudo != Sudo::No {
                        // Keep what we had, read again as a normal user:
                        // this answers an r as well.
                        self.answers_ask(seq);
                        self.sudo = Sudo::No;
                        self.toast(match sudo_lapsed {
                            true => "sudo expired; reading roots as a normal user".into(),
                            false => format!(
                                "reading roots with sudo failed: {e}; reading them as a normal user"
                            ),
                        });
                        self.reload();
                        return;
                    }
                    if self.data.is_some() {
                        // A failed refresh must not replace good data
                        // with "everything is garbage".
                        let e = format!("could not re-read GC roots: {e}");
                        return self.refresh_failed(seq, e);
                    }
                }
                self.retry = None;
                self.read_took = (self.load_started.elapsed(), Instant::now());
                self.watcher.follow(&l.roots);
                if let Some(fp) = &mut self.last_fp {
                    fp.follow_new(&self.watcher.fingerprint());
                }
                let l = Arc::new(l);
                self.name_moved_selections();
                let before = self
                    .data
                    .as_ref()
                    .and_then(|d| d.system.current_system.clone());
                self.data = Some(l.clone());
                self.history = history;
                self.ticked.retain(|l| {
                    choices.iter().any(|c| c.link == *l && c.may_go())
                        || projects.iter().any(|p| p.dir == *l)
                });
                self.choices = choices;
                self.groups = groups;
                self.projects = projects;
                self.plan = None;
                self.insights = insights;
                self.config = config;
                self.no_config = no_config;
                self.yours.flake = flake.map(Arc::new);
                // What the config said is about the system that was
                // running then.
                let system = |l: &Loaded| l.system.current_system.clone();
                if before != system(&l) {
                    self.origins = None;
                    self.update.reset();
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
                if !self.tabs().contains(&self.tab) {
                    self.switch_tab(Tab::Home);
                }
                let tx = self.tx.clone();
                let read = l.clone();
                std::thread::spawn(move || {
                    let sh = sharing(&read.snapshot, &read.analysis);
                    let _ = tx.send(Msg::Sharing(seq, Box::new(sh)));
                });
                self.read_descriptions();
                self.error = None;
                self.impact_cache.clear();
                self.inside.clear();
                self.explorer = None;
                let asked = self.answers_ask(seq);
                match self.rebuild() {
                    Some(closed) => self.toast(closed),
                    None if asked && !first && self.cleaning.is_none() => {
                        self.toast("refreshed".into())
                    }
                    None => {}
                }
                self.recheck_question();
                self.select_named();
                self.want_config();
                self.want_settings();
            }
            Err(e) if self.data.is_some() => {
                self.refresh_failed(seq, format!("could not read the store again: {e}"))
            }
            Err(e) => self.error = Some(e),
        }
    }

    /// What was read before stays, which the header says. It's read again
    /// by itself: soon, then less and less often. Said the first time, and
    /// whenever someone asked.
    fn refresh_failed(&mut self, seq: u64, why: String) {
        if self.answers_ask(seq) || self.retry.is_none() {
            self.toast(format!("{why}; keeping the last reading"));
        }
        let wait = trek_core::watch::retry_after(self.retry.map(|(_, w)| w));
        self.retry = Some((Instant::now() + wait, wait));
    }

    /// Called every couple of seconds: reload when anything changed.
    pub fn tick(&mut self) {
        // Everything changes while it's being cleaned: read it after.
        if self.loading || self.is_cleaning() || self.last_check.elapsed() < Duration::from_secs(2)
        {
            return;
        }
        self.last_check = Instant::now();
        self.watch_settings();
        let fp = self.watcher.fingerprint();
        let again = self.retry.is_some_and(|(at, _)| at <= Instant::now());
        // Not until the last reading is all there, and has rested: during a
        // build the store changes all the time.
        let done = self.data.is_none() || self.sharing.is_some();
        let rested = done && self.rest.0.elapsed() >= self.rest.1;
        if again || rested && self.last_fp.as_ref() != Some(&fp) {
            self.reload();
        }
    }

    /// On the installed page: reads the config, when there is one.
    fn want_config(&mut self) {
        let free = self.config.is_some() || self.read_again;
        if self.tab == Tab::Installed && free && self.asked == Asked::No {
            self.read_again = false;
            self.read_config();
        }
    }

    fn read_config(&mut self) {
        let Some(config) = self.config.clone() else {
            return;
        };
        self.asked = Asked::Reading;
        if !self.offline {
            let tx = self.tx.clone();
            std::thread::spawn(move || {
                let read = installed::read_config(&config);
                let _ = tx.send(Msg::Config(read));
            });
        }
        self.rebuild_rows();
    }

    /// Whether reading `seq` answers someone who asked for one; if so,
    /// they have their answer.
    fn answers_ask(&mut self, seq: u64) -> bool {
        let answers = self.told.is_some_and(|n| seq >= n);
        if answers {
            self.told = None;
        }
        answers
    }

    /// A reading that says how it went when it arrives.
    pub fn reload_asked(&mut self) {
        self.reload();
        self.told = Some(self.load_seq + u64::from(self.again));
    }

    /// `r`: everything again, the config too.
    pub fn refresh(&mut self) {
        let before = self.origins.is_some() || matches!(self.asked, Asked::Done | Asked::Failed(_));
        self.read_again = self.tab == Tab::Installed && before;
        if self.asked != Asked::Reading {
            self.asked = Asked::No;
        }
        if self.tab == Tab::Config && (self.yours.read.is_some() || self.yours.error.is_some()) {
            self.read_settings();
        }
        if self.level().view == View::Next {
            self.look_for_update();
        } else {
            self.update.reset_when_done();
        }
        self.reload_asked();
    }

    /// Something is going on that shows a spinner.
    pub fn busy(&self) -> bool {
        self.loading
            || self.is_cleaning()
            || self.fetching.is_some()
            || self.update.busy()
            || self.asked == Asked::Reading
            || self.yours.reading
    }

    /// An answer is on its way, with nothing on screen to say so.
    pub fn waiting(&self) -> bool {
        let sharing = self.data.is_some() && self.sharing.is_none();
        sharing || matches!(self.list, List::Reading) || self.describing
    }

    /// Whether the inspector is on screen at `width`: narrow, only when
    /// `i` swapped it in for the map; wide, unless `i` hid it.
    pub fn inspector_shown(&self, width: u16) -> bool {
        match width < super::ui::INSPECTOR_MIN_WIDTH {
            true => self.inspector == Some(true),
            false => self.inspector != Some(false),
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

    /// Rebuilds every page's rows; one whose subject went closes and says
    /// why.
    pub fn rebuild_rows(&mut self) {
        if let Some(why) = self.rebuild() {
            self.toast(why);
        }
    }

    /// Rebuilds every page's rows. Pages whose subject went (a path was
    /// collected, a root or a generation deleted) close, and what's
    /// returned says why.
    fn rebuild(&mut self) -> Option<String> {
        let views: Vec<View> = self.stack.iter().map(|l| l.view.clone()).collect();
        for view in &views {
            self.work_out(view);
        }
        let d = self.data.as_ref()?;
        let mut keep = self.stack.len();
        let name = |b: &str| trek_core::format::brief(trek_core::store::name_of(b), 36);
        let gone_from_store = |b: &str| {
            let gone = d.snapshot.lookup(b).is_none();
            gone.then(|| format!("{} is no longer in the store", name(b)))
        };
        let mut why = None;
        for (i, lvl) in self.stack.iter().enumerate() {
            why = match &lvl.view {
                View::Frees(b, kind) => gone_from_store(b).or_else(|| {
                    let t = d.snapshot.lookup(b)?;
                    let root = super::lists::root_of_kind(d, t, *kind).is_some();
                    (!root).then(|| format!("{} isn't a root any more", name(b)))
                }),
                // A why page from a path (`W`) is gone with either end.
                View::Why(b) => (lvl.narrow.from.as_deref())
                    .and_then(gone_from_store)
                    .or_else(|| gone_from_store(b)),
                View::Needs(b) | View::NeedsAll(b) | View::Build(b, _) => gone_from_store(b),
                View::Diff(old, new) => gone_from_store(old).or_else(|| gone_from_store(new)),
                View::Compare(path, old, new) if self.compared_for(&lvl.view).is_none() => {
                    let p = self.history.iter().find(|p| p.path == *path);
                    let here =
                        |n: &u32| p.is_some_and(|p| p.generations.iter().any(|g| g.number == *n));
                    Some(match [old, new].into_iter().find(|n| !here(n)) {
                        Some(n) => format!("generation {n} was deleted"),
                        None => "one of these generations is gone".into(),
                    })
                }
                _ => None,
            };
            if why.is_some() {
                keep = i;
                break;
            }
        }
        if keep < self.stack.len() {
            // What was being typed was for a page that closed.
            self.typing = false;
        }
        self.stack.truncate(keep.max(1));
        let ex = &mut self.explorer;
        let sh = self.sharing.as_ref();
        let rows: Vec<(Vec<Row>, Option<usize>)> = self
            .stack
            .iter()
            .map(|l| rows_for(d, ex, sh, facts!(self), &l.view, &l.narrow))
            .collect();
        for (lvl, (rows, truncated)) in self.stack.iter_mut().zip(rows) {
            // Where the cursor starts, on a page that had nothing yet or
            // whose cursor hadn't moved; else where it was.
            let fresh = lvl.rows.is_empty() || std::mem::take(&mut lvl.start);
            lvl.rows = rows;
            lvl.truncated = truncated;
            let i = lvl.selected.min(lvl.rows.len().saturating_sub(1));
            lvl.selected = match fresh {
                true => first_row(d, lvl),
                false => snap(&lvl.rows, i, 1),
            };
        }
        why.map(|why| format!("{why}, so its page closed"))
    }

    /// What the cursor is on, named so as to survive a reload: ids and row
    /// numbers don't.
    pub(super) fn row_name(&self, r: &Row) -> Option<String> {
        let d = self.data.as_ref()?;
        Some(match r {
            Row::Gen(g) => {
                let g = self.history.get(g.profile)?.generations.get(g.index)?;
                d.roots.get(g.root)?.link.clone()
            }
            Row::Holder(h) | Row::ByKind(KindRow { holder: h, .. }) => {
                let t = d.analysis.holders.get(*h)?.target;
                d.snapshot.base_name(t).to_string()
            }
            Row::Setting(f, s, _) | Row::Idle(f, s) => {
                let (f, s) = self.yours.read.as_ref()?.setting(*f, *s)?;
                format!("{} {}", f.name, s.name)
            }
            Row::Item(f, s, k) => {
                let (f, s) = self.yours.read.as_ref()?.setting(*f, *s)?;
                format!("{} {} {}", f.name, s.name, s.value.items.get(*k)?)
            }
            Row::Bunch(f, first) => {
                let f = self.yours.read.as_ref()?.files.get(*f)?;
                let (_, _, name) = f.groups().into_iter().find(|g| g.0 == *first)?;
                format!("{} {name}", f.name)
            }
            Row::Project(i) => self.projects.get(*i)?.dir.clone(),
            Row::Gens(i) => {
                let g = self.groups.groups.get(*i)?;
                format!("generations {} {:?} {}", g.profile, g.release, g.newer)
            }
            // A group goes by what is biggest in it.
            Row::Group(g) => {
                let g = self.sharing.as_ref()?.groups.get(*g as usize)?;
                format!("group {}", d.snapshot.base_name(g.biggest))
            }
            // Its index is into the last check: the target is what stays.
            Row::Link(Link::Preview(i)) => format!("preview {}", self.update.target_at(*i)?.name),
            // Any other link is the one of its kind on its page; what it
            // carries (how many were found) changes with a reading.
            Row::Link(l) => format!("link {:?}", std::mem::discriminant(l)),
            Row::Bucket(b) => format!("bucket {b:?}"),
            Row::Input(i) => format!("input {}", self.yours.flake.as_ref()?.inputs.get(*i)?.name),
            Row::Worry(i) => format!("worry {}", self.yours.flake.as_ref()?.inputs.get(*i)?.name),
            Row::Copies(i) => format!("copies {}", self.yours.flake.as_ref()?.copies.get(*i)?.what),
            r => d.snapshot.base_name(r.path()?).to_string(),
        })
    }

    /// Notes what the cursor is on, on every page of the trail.
    pub(super) fn name_selections(&mut self) {
        self.name_cursors(false);
    }

    /// The same before the rows change under them (a reading, the config
    /// read), leaving out cursors still where their page put them: such a
    /// page starts where it would with the new rows.
    pub(super) fn name_moved_selections(&mut self) {
        self.name_cursors(true);
    }

    fn name_cursors(&mut self, moved: bool) {
        let d = self.data.as_ref();
        let start = |l: &Level| d.is_some_and(|d| moved && l.selected == first_row(d, l));
        let on: Vec<(bool, Option<String>)> = self
            .stack
            .iter()
            .map(|l| match start(l) {
                true => (true, None),
                false => (false, l.rows.get(l.selected).and_then(|r| self.row_name(r))),
            })
            .collect();
        for (l, (start, name)) in self.stack.iter_mut().zip(on) {
            l.start = start;
            // Not found again yet, maybe.
            l.on = name.or(l.on.take());
        }
    }

    /// Puts the cursors back, where what they were on is there.
    pub(super) fn select_named(&mut self) {
        for i in 0..self.stack.len() {
            let l = &self.stack[i];
            let Some(name) = &l.on else { continue };
            let is = |r: &Row| self.row_name(r).as_ref() == Some(name);
            // The same thing can be in a list twice: stay if it's here.
            let here = l.rows.get(l.selected).is_some_and(is);
            let at = match here {
                true => Some(l.selected),
                false => l.rows.iter().position(is),
            };
            if let Some(at) = at {
                let l = &mut self.stack[i];
                l.selected = at;
                l.on = None;
            }
        }
    }

    // --- movement -------------------------------------------------------------

    pub fn move_by(&mut self, delta: isize) {
        let l = self.level_mut();
        l.on = None;
        if l.rows.is_empty() {
            return;
        }
        let max = l.rows.len() as isize - 1;
        let i = (l.selected as isize + delta).clamp(0, max) as usize;
        l.selected = snap(&l.rows, i, delta.signum());
    }

    pub fn move_to(&mut self, index: usize) {
        let l = self.level_mut();
        // Put here on purpose: a reading mustn't take it back.
        l.on = None;
        let i = index.min(l.rows.len().saturating_sub(1));
        l.selected = snap(&l.rows, i, if index == usize::MAX { -1 } else { 1 });
    }

    /// A click on what the last frame drew there, as the keys that do the
    /// same: a page's name goes to it (its number); a row, or a box of the
    /// map, is picked (↑↓), and the one picked is opened (Enter). A box
    /// whose path is picked opens it; one whose path is a row of the list
    /// picks that row; one that isn't opens the path, as Enter on it
    /// would. Whether it did more than pick: what a double-click's second
    /// click mustn't fall on, as it would on what the first opened.
    pub fn click(&mut self, hit: Hit) -> bool {
        match hit {
            // What the keys do to a box over the page is theirs (on_mouse).
            Hit::Message
            | Hit::Over
            | Hit::HelpTopic(_)
            | Hit::MenuItem(_)
            | Hit::Suggestion(_) => false,
            Hit::Tab(tab) => {
                self.switch_tab(tab);
                true
            }
            Hit::Row(i) if i == self.level().selected => {
                self.open();
                true
            }
            Hit::Row(i) => {
                if self.level().rows.get(i).is_some_and(|r| r.selectable()) {
                    self.move_to(i);
                }
                false
            }
            Hit::Path(p) if self.selected_path() == Some(p) => {
                self.open();
                true
            }
            Hit::Path(p) => {
                let here = |r: &Row| r.selectable() && self.path_of(r) == Some(p);
                match self.level().rows.iter().position(here) {
                    Some(i) => self.click(Hit::Row(i)),
                    None => {
                        let Some(d) = &self.data else { return false };
                        let view = down(d, p);
                        self.push(view);
                        true
                    }
                }
            }
        }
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
            Row::Link(Link::SearchFor) => return self.search_for(),
            Row::Link(Link::ShowPrograms) => return self.show_programs(),
            Row::Gen(_) if here => return self.tick_selected(),
            Row::Gens(_) => return self.tick_selected(),
            Row::Project(_) => return self.tick_selected(),
            Row::Link(Link::Cleanup) => View::Cleanup,
            Row::Link(Link::InUse) => View::Category(Category::RunningPrograms),
            Row::Link(Link::Next) => return self.open_next(),
            Row::Link(Link::LookForUpdate) => return self.look_for_update(),
            Row::Link(Link::Preview(i)) => return self.preview_update(i),
            Row::Link(Link::Cost) => return self.work_out_cost(),
            Row::Change(_, p) => match p {
                Some(p) => down(d, p),
                None => return,
            },
            Row::Bunch(..) | Row::Setting(..) if self.can_fold() => return self.flip_fold(),
            Row::Brings(_) | Row::Rebuilt(_) | Row::Elsewhere => return self.flip_change_fold(),
            Row::Brought(..) | Row::ElsewhereOne(_) => match self.selected_path() {
                Some(p) => down(d, p),
                None => return,
            },
            Row::Said(_)
            | Row::Fact(..)
            | Row::Piece(_)
            | Row::RebuiltOne(_)
            | Row::Setting(..)
            | Row::Bunch(..)
            | Row::Item(..)
            | Row::More(_)
            | Row::Kept
            | Row::Input(_)
            | Row::Copies(_) => {
                return;
            }
            Row::Worry(i) => {
                let here = |r: &Row| *r == Row::Input(i);
                if let Some(at) = self.level().rows.iter().position(here) {
                    self.move_to(at);
                }
                return;
            }
            // To where it's written.
            Row::Idle(f, s) => {
                let here = |r: &Row| matches!(r, Row::Setting(a, b, _) if (*a, *b) == (f, s));
                if let Some(at) = self.level().rows.iter().position(here) {
                    self.move_to(at);
                }
                return;
            }
            Row::Link(Link::GetList) => return self.get_list(),
            Row::Link(Link::AllFound(..)) => {
                self.level_mut().narrow.all = true;
                return self.rebuild_rows();
            }
            Row::Found(..) => {
                self.command = self.ways_menu();
                return;
            }
            Row::Insight(i) => return self.follow(i),
            Row::Link(Link::ReadConfig) if self.tab == Tab::Config => return self.read_settings(),
            Row::Link(Link::ReadConfig) => return self.read_config(),
            Row::Link(link) => {
                self.push(View::AllRoots);
                if link == Link::Sharing {
                    let l = self.level_mut();
                    let group = l.rows.iter().position(|r| matches!(r, Row::Group(_)));
                    self.move_to(group.unwrap_or(usize::MAX));
                    let l = self.level_mut();
                    l.offset = group.unwrap_or(0).saturating_sub(1);
                }
                return;
            }
            Row::Bucket(Bucket::Only(c)) => View::Category(c),
            Row::Bucket(Bucket::Shared) => View::Shared,
            Row::Bucket(Bucket::Garbage) => View::Garbage,
            // Enter always goes *down*: what the selection needs, for a
            // root as for a path. What a root frees is `f`; why is `w`.
            Row::Holder(h)
            | Row::ByKind(KindRow { holder: h, .. })
            | Row::Gen(GenRow { holder: h, .. }) => down(d, d.analysis.holders[h].target),
            Row::Dep(dep) => down(d, dep.path),
            Row::Path(p) | Row::Step(p, ..) | Row::Recipe(p, _) => down(d, p),
            Row::Ending(p, _) => down(d, p),
            Row::HeldBy(h) => down(d, h.path),
            Row::Group(g) => {
                let Some(sh) = &self.sharing else { return };
                group_view(d, sh, g as usize)
            }
            Row::Package(p) => match p.path {
                Some(p) => down(d, p),
                None => return,
            },
            Row::Note(_)
            | Row::Section(_)
            | Row::Divider { .. }
            | Row::SharingHeading
            | Row::Place(_) => return,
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
            (Goto::Update, _) => return self.open_next(),
            (Goto::Frees(h), Some(d)) => frees_view(d, h),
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

    pub(super) fn push(&mut self, view: View) {
        self.push_with(view, Narrow::default());
    }

    /// A page on top of the trail, its list narrowed from the start.
    fn push_with(&mut self, view: View, narrow: Narrow) {
        let Some(d) = &self.data else { return };
        let (rows, truncated) = rows_for(
            d,
            &mut self.explorer,
            self.sharing.as_ref(),
            facts!(self),
            &view,
            &narrow,
        );
        let mut level = Level {
            rows,
            truncated,
            narrow,
            ..Level::new(view)
        };
        level.selected = first_row(d, &level);
        self.stack.push(level);
    }

    /// The store path the selection stands for: a path, or a root's target.
    pub fn selected_path(&self) -> Option<u32> {
        self.path_of(self.selected_row()?)
    }

    /// The store path a row stands for.
    pub fn path_of(&self, row: &Row) -> Option<u32> {
        let d = self.data.as_ref()?;
        match row {
            // Not one of the installed packages: its own path, when known.
            Row::Change(i, None) => d.snapshot.lookup(self.change(*i)?.path.as_deref()?),
            Row::Brought(i, j) => d
                .snapshot
                .lookup(self.change(*i)?.brought.get(*j)?.path.as_deref()?),
            Row::ElsewhereOne(j) => d.snapshot.lookup(self.elsewhere(*j)?.path.as_deref()?),
            r => match r.holder() {
                Some(h) => Some(d.analysis.holders[h].target),
                None => r.path(),
            },
        }
    }

    /// What a `nix-trek …` command to copy that reads your config needs to
    /// read the same one: ` --flake …` when it came from a flag or from
    /// NIX_TREK_FLAKE, which may have been set for this run only
    /// (`NIX_TREK_FLAKE=~/cfg nix-trek`). The settings file and the default
    /// carry over by themselves.
    pub fn flake_arg(&self) -> String {
        let carries_over = match self.flake_origin {
            Origin::Flag | Origin::Environment => false,
            Origin::File | Origin::Default => true,
        };
        match carries_over || self.flake.is_empty() {
            true => String::new(),
            false => format!(" --flake {}", trek_core::commands::quote(&self.flake)),
        }
    }

    /// Which of a flake's machines your config is, as the config page,
    /// Installed or a preview read it: the host's, or the flake's only one.
    pub fn machine(&self) -> Option<&str> {
        let read = self.yours.read.as_ref().and_then(|c| c.machine.as_deref());
        let origins = self.origins.as_ref().and_then(|o| o.machine.as_deref());
        read.or(origins).or(self.update.machine())
    }

    /// Where `nix why-depends` can start to show the route the why view
    /// shows to `path`, and whether that is the route's root
    /// (`Why::depends_from`); `None` when it's garbage, a root itself, or
    /// references don't reach it.
    pub fn why_depends_from(&mut self, path: u32) -> Option<(u32, bool)> {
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
        let from = w.depends_from.last().copied().flatten()?;
        Some((from, w.route.first() == Some(&from)))
    }

    /// `w`: why the selected path is here.
    pub fn open_why(&mut self) {
        let (Some(d), Some(p)) = (&self.data, self.selected_path()) else {
            let hint = "select a root or a path to ask why it's here";
            return self.toast(self.no_path(hint));
        };
        let view = View::Why(d.snapshot.base_name(p).to_string());
        // From a path (`W`), the why page of the same path is another.
        if self.level().view == view && self.level().narrow.from.is_none() {
            return;
        }
        // From every route, the next why shows every route too: going up a
        // step at a time is the way past what holds the shared end.
        let all = matches!(self.level().view, View::Why(_)) && self.level().narrow.all;
        self.push_with(
            view,
            Narrow {
                all,
                ..Narrow::default()
            },
        );
    }

    /// `W`: why what's marked with `d` needs the selected path, as `why a
    /// --depends-on b`: the why page from it, not from the roots. `w` stays
    /// as ever, so both can be asked with something marked.
    pub fn open_why_from(&mut self) {
        let Some(d) = self.data.clone() else { return };
        let Some(a) = self.marked_path() else {
            return self.toast(
                "W asks why what d marked needs the selection: mark one with d first".into(),
            );
        };
        let Some(b) = self.selected_path() else {
            let hint = "select a path to ask why the marked one needs it";
            return self.toast(self.no_path(hint));
        };
        if a == b {
            return self
                .toast("that's the marked one: W on another path asks why it needs that".into());
        }
        self.why_from(&d, a, b);
    }

    /// The why page of `b` from `a`, or what to say when there's none.
    pub fn why_from(&mut self, d: &Loaded, a: u32, b: u32) {
        let s = &d.snapshot;
        let mut e = Explorer::new(s);
        if let Some(no) = trek_core::report::no_route(d, &mut e, a, b) {
            return self.toast(no.message(d, a, b));
        }
        let view = View::Why(s.base_name(b).to_string());
        // From a why page showing every route, so does this one, as `w`
        // keeps it.
        let all = matches!(self.level().view, View::Why(_)) && self.level().narrow.all;
        let narrow = Narrow {
            from: Some(s.base_name(a).to_string()),
            all,
            ..Narrow::default()
        };
        if self.level().view == view && self.level().narrow == narrow {
            return;
        }
        self.push_with(view, narrow);
    }

    /// The root target `f` would show what removing frees: a selected root,
    /// or a selected path that a root points at.
    fn frees_target(&self) -> Option<usize> {
        self.frees_target_of(self.selected_row()?)
    }

    /// The root a row stands for, if any: a path's, the one it is named by.
    pub fn frees_target_of(&self, row: &Row) -> Option<usize> {
        let d = self.data.as_ref()?;
        row.holder()
            .or_else(|| row.path().and_then(|p| trek_core::report::root_at(d, p)))
    }

    /// What the keys can do with the selection, for the key bar: it shows
    /// only the keys that work on the selected row.
    pub fn can_open(&self) -> bool {
        self.selected_row().is_some_and(|r| match r {
            Row::Group(_) => self.sharing.is_some(),
            Row::Package(p) => p.path.is_some(),
            Row::Change(_, p) => p.is_some(),
            // Its path, when it's in the store, is where ⏎ goes.
            Row::Brought(..) | Row::ElsewhereOne(_) => self.path_of(r).is_some(),
            Row::Bunch(..) | Row::Setting(..) => self.can_fold(),
            Row::Said(_)
            | Row::Fact(..)
            | Row::Piece(_)
            | Row::Item(..)
            | Row::Input(_)
            | Row::Copies(_) => false,
            r => r.selectable(),
        })
    }

    /// `w` and `y` work on a store path or a root.
    pub fn can_why(&self) -> bool {
        self.selected_path().is_some()
    }

    /// `w` has somewhere to go: not the page on screen.
    pub fn can_open_why(&self) -> bool {
        let (Some(d), Some(p)) = (&self.data, self.selected_path()) else {
            return false;
        };
        // From a path (`W`), the usual why page of the same path is another.
        self.level().narrow.from.is_some()
            || self.level().view != View::Why(d.snapshot.base_name(p).to_string())
    }

    /// `W` has something to ask: something marked, and another path
    /// selected.
    pub fn can_open_why_from(&self) -> bool {
        let (Some(a), Some(b)) = (self.marked_path(), self.selected_path()) else {
            return false;
        };
        a != b
    }

    /// `f` has somewhere to go: not the page on screen.
    pub fn can_free(&self) -> bool {
        let (Some(d), Some(h)) = (&self.data, self.frees_target()) else {
            return false;
        };
        self.level().view != frees_view(d, h)
    }

    /// Whether `b` has somewhere new to go: the selection's recipe is here,
    /// and Enter wouldn't open the same page.
    pub fn can_build(&self) -> bool {
        self.selected_row().is_some_and(|r| self.builds(r))
    }

    /// Whether `b` on this row has somewhere new to go.
    pub fn builds(&self, row: &Row) -> bool {
        match (&self.data, self.path_of(row)) {
            (Some(d), Some(p)) => {
                !build::is_recipe(&d.snapshot, p) && build::recipe(&d.snapshot, p).is_some()
            }
            _ => false,
        }
    }

    /// `b`: what it takes to build the selection.
    pub fn open_build(&mut self) {
        let (Some(d), Some(p)) = (&self.data, self.selected_path()) else {
            self.toast(self.no_path("select a root or a path to see what building it takes"));
            return;
        };
        if build::recipe(&d.snapshot, p).is_none() {
            self.toast("no recipe (.drv) on this machine makes this path".into());
            return;
        }
        self.push(View::Build(d.snapshot.base_name(p).to_string(), false));
    }

    /// `a`: on a needs or build page, switch between the first level down
    /// and everything, in the same place in the trail, so esc still goes
    /// back from either; the cursor stays on the same path when both list
    /// it. On the cleanup page: tick every older generation, or none.
    pub fn toggle_all(&mut self) {
        let Some(d) = &self.data else { return };
        let view = match &self.level().view {
            View::Needs(b) => View::NeedsAll(b.clone()),
            View::NeedsAll(b) => View::Needs(b.clone()),
            View::Build(b, all) => View::Build(b.clone(), !all),
            View::Cleanup => return self.tick_all(),
            // Every route, or the shortest: the same page.
            View::Why(_) => {
                let all = !self.level().narrow.all;
                // From a path (`W`, or the `:` line), named as the page
                // names it: there may be no mark.
                let from = (self.level().narrow.from.as_deref())
                    .and_then(|f| d.snapshot.lookup(f))
                    .map(|f| trek_core::report::start_called(d, f));
                if let Some(l) = self.stack.last_mut() {
                    l.narrow.all = all;
                }
                // The roots at the top are the same on both: the selection
                // stays on one; anywhere else, it goes to the route's root,
                // where the two differ.
                let keep = matches!(self.selected_row(), Some(Row::Holder(_)));
                let at = self.level().selected;
                self.relist();
                let route = self
                    .level()
                    .rows
                    .iter()
                    .position(|r| matches!(r, Row::Step(..)));
                if let Some(i) = if keep { Some(at) } else { route } {
                    self.move_to(i);
                }
                return self.toast(match (all, from) {
                    (true, None) => "every route from the root".into(),
                    (true, Some(f)) => format!("every route from {f}"),
                    (false, _) => "the shortest route".into(),
                });
            }
            _ => {
                self.toast(
                    "a works on a needs, build or why page: ⏎, b or w on a root or a path".into(),
                );
                return;
            }
        };
        let on = self.selected_path();
        // The two pages sort in different ways: the same order if the other
        // has it, else as it comes.
        let mut narrow = self.level().narrow.clone();
        let was = self.order();
        narrow.order = super::narrow::orders(&view)
            .iter()
            .position(|&o| Some(o) == was)
            .unwrap_or(0);
        let (rows, truncated) = rows_for(
            d,
            &mut self.explorer,
            self.sharing.as_ref(),
            facts!(self),
            &view,
            &narrow,
        );
        let at = rows
            .iter()
            .position(|r| on.is_some() && r.path() == on)
            .unwrap_or(0);
        let lvl = self.stack.last_mut().expect("the trail is never empty");
        lvl.view = view;
        lvl.narrow = narrow;
        lvl.selected = snap(&rows, at, 1);
        lvl.offset = 0;
        lvl.rows = rows;
        lvl.truncated = truncated;
    }

    /// `f`: what removing the selected root would free.
    pub fn open_frees(&mut self) {
        let target = self.frees_target();
        match (target, &self.data) {
            (Some(h), Some(d)) => {
                let v = frees_view(d, h);
                if self.level().view != v {
                    self.push(v);
                }
            }
            _ => self.toast(
                "f works on a root: pick one on page 3, or under \"every root\" on page 4".into(),
            ),
        }
    }

    /// Why a key that needs a path has none to go by: a package selected
    /// that isn't here yet, or nothing that is a path.
    fn no_path(&self, hint: &str) -> String {
        match self.selected_row() {
            Some(Row::Package(PkgRow { path: None, .. }) | Row::Change(_, None)) => {
                "it isn't on this machine yet, so there's nothing to show".into()
            }
            _ => hint.into(),
        }
    }

    // --- search (`s`) ---------------------------------------------------------

    /// Enter on "search everything", under a filter that matches nothing.
    fn search_for(&mut self) {
        let q = self.level().narrow.filter.trim().to_string();
        self.want_list();
        self.push(View::Search(q));
    }

    /// Reads roots again with sudo, to name the programs Nix hides.
    fn show_programs(&mut self) {
        if self.sudo != Sudo::No {
            self.toast("already reading roots with sudo".into());
        } else {
            self.want_sudo = true;
        }
    }

    /// Starts typing a search; reuses the search on screen if there is one.
    pub fn start_search(&mut self) {
        if self.data.is_none() {
            return;
        }
        self.search_was = match &self.level().view {
            View::Search(q) => Some((q.clone(), self.level().narrow.all)),
            _ => None,
        };
        if self.search_was.is_none() {
            self.want_list();
            self.push(View::Search(String::new()));
        }
        self.typing = true;
    }

    /// The query being typed, changed by `edit`.
    pub fn edit_search(&mut self, edit: impl FnOnce(&mut String)) {
        let Some(lvl) = self.stack.last_mut() else {
            return;
        };
        let View::Search(q) = &mut lvl.view else {
            return;
        };
        edit(q);
        lvl.narrow.all = false;
        self.relist();
    }

    /// Lists the page again, from the top.
    pub(super) fn relist(&mut self) {
        let Some(d) = &self.data else { return };
        let Some(lvl) = self.stack.last_mut() else {
            return;
        };
        let (rows, truncated) = rows_for(
            d,
            &mut self.explorer,
            self.sharing.as_ref(),
            facts!(self),
            &lvl.view,
            &lvl.narrow,
        );
        lvl.rows = rows;
        lvl.truncated = truncated;
        lvl.selected = first_row(d, lvl);
        lvl.offset = 0;
        lvl.on = None;
    }

    /// Esc while typing: a search being changed goes back to what it was;
    /// a new one is dropped, and the page before comes back.
    pub fn cancel_search(&mut self) {
        self.typing = false;
        let was = self.search_was.take();
        let Some(View::Search(q)) = self.stack.last_mut().map(|l| &mut l.view) else {
            return;
        };
        match was {
            Some((before, all)) => {
                *q = before;
                self.level_mut().narrow.all = all;
                self.relist();
            }
            None => self.back(),
        }
    }

    /// Esc: one step back along the trail. It never leaves the tab: only
    /// the tab keys do.
    pub fn back(&mut self) {
        if self.clear_filter() {
            return;
        }
        if self.stack.len() > 1 {
            self.stack.pop();
        }
    }

    /// The pages there are, in order: the first is key `1`. Config only on
    /// NixOS: elsewhere there's no NixOS config to read, and a page that
    /// can't show anything isn't there (docs/design/design.md, "Platforms").
    pub fn tabs(&self) -> Vec<Tab> {
        let nixos = self.data.as_ref().is_none_or(|d| d.system.nixos);
        let all = Tab::ALL.into_iter();
        all.filter(|&t| t != Tab::Config || nixos).collect()
    }

    pub fn switch_tab(&mut self, tab: Tab) {
        if tab == self.tab {
            // Pressing the current tab's key returns to its start.
            self.stack.truncate(1);
            self.clear_filter();
            return;
        }
        // A reading while a trail is parked leaves its rows as they were:
        // the cursors go back by name, not by row number.
        self.name_moved_selections();
        let current = std::mem::take(&mut self.stack);
        let restored = self
            .parked
            .remove(&tab)
            .unwrap_or_else(|| vec![Level::new(tab.start())]);
        self.parked.insert(self.tab, current);
        self.stack = restored;
        self.tab = tab;
        self.rebuild_rows();
        self.select_named();
        self.want_config();
        self.want_settings();
    }

    // --- impact (cached: one graph walk per selected path) --------------------

    /// For a folder Nix calls "source": what takes the room in it, looked
    /// through in the background the first time (`None` until then). For
    /// anything else, `None`.
    pub fn inside_of(&mut self, path: u32) -> Option<&Vec<(String, u64)>> {
        let d = self.data.as_ref()?;
        let s = &d.snapshot;
        if !s.is_files(path) {
            return None;
        }
        if let std::collections::hash_map::Entry::Vacant(e) = self.inside.entry(path) {
            e.insert(None);
            if !self.offline {
                let (tx, dir, seq) = (self.tx.clone(), s.full_path(path), self.data_seq);
                std::thread::spawn(move || {
                    let v = trek_core::store::biggest_inside(std::path::Path::new(&dir), 5);
                    let _ = tx.send(Msg::Inside(seq, path, v));
                });
            }
        }
        self.inside.get(&path)?.as_ref()
    }

    pub fn impact_of(&mut self, path: u32) -> Option<&Impact> {
        let d = self.data.as_ref()?;
        self.impact_cache
            .entry(path)
            .or_insert_with(|| impact(&d.snapshot, &d.analysis, path));
        self.impact_cache.get(&path)
    }

    /// The full trail as labels: space › all roots › why zlib-1.3.1 › …
    pub fn trail(&self) -> Vec<String> {
        let d = self.data.as_deref();
        self.stack
            .iter()
            .map(|l| match &l.view {
                View::Home => "home".into(),
                View::Installed => "installed".into(),
                View::Generations => "generations".into(),
                View::Next => "next".into(),
                View::Compare(_, old, new) => format!("{old} → {new}"),
                View::Diff(old, new) => match d.map(|d| &d.snapshot) {
                    Some(s) => match (s.lookup(old), s.lookup(new)) {
                        (Some(o), Some(n)) => trek_core::compare::title(s, o, n),
                        _ => "compare".into(),
                    },
                    None => "compare".into(),
                },
                View::Space => "space".into(),
                View::Config => "config".into(),
                View::AllRoots => "all roots".into(),
                View::Category(c) => c.label().into(),
                View::Shared => "shared".into(),
                View::Garbage => "garbage".into(),
                View::Cleanup => "clean up".into(),
                View::Frees(b, kind) => {
                    let name = match d {
                        Some(d) => super::lists::frees_subject(d, b, *kind),
                        None => b.clone(),
                    };
                    format!("{} frees", trek_core::format::brief(&name, 36))
                }
                View::Why(b) => match &l.narrow.from {
                    Some(a) => {
                        let start = d.and_then(|d| {
                            let v = d.snapshot.lookup(a)?;
                            Some(trek_core::report::start_called(d, v))
                        });
                        let start =
                            start.map_or_else(|| short(d, a), |s| trek_core::format::brief(&s, 36));
                        format!("why {start} needs {}", short(d, b))
                    }
                    None => format!("why {}", short(d, b)),
                },
                View::Needs(b) => format!("{} needs", short(d, b)),
                View::NeedsAll(b) => format!("all {} needs", short(d, b)),
                View::Build(b, _) => format!("building {}", short(d, b)),
                View::Search(q) if q.is_empty() => "search".into(),
                View::Search(q) => format!("search \"{}\"", trek_core::format::ellipsize(q, 24)),
                View::Group(..) => "kept together".into(),
            })
            .collect()
    }
}

/// The page `f` opens for root `h`.
pub fn frees_view(d: &Loaded, h: usize) -> View {
    let r = &d.analysis.holders[h];
    View::Frees(d.snapshot.base_name(r.target).to_string(), r.category)
}
