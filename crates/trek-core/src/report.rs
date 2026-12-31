//! The documents `--json` prints. This is the public contract: every
//! document carries `"schema": 1`; fields may be added, never renamed or
//! removed without bumping it. Sizes are bytes, times are Unix seconds.

use serde::Serialize;

use crate::analysis::{Impact, impact};
use crate::commands::{self, Shown};
use crate::explore::Explorer;
use crate::load::{Loaded, now};
use crate::roots::{Category, Root};
use crate::store::Source;
use crate::system::System;

pub const SCHEMA: u32 = 1;
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Debug, Serialize)]
pub struct Provenance {
    pub store_source: Option<Source>,
    /// Why the database was not used, when it was not.
    pub fallback_reason: Option<String>,
    pub store_read_at: u64,
    pub roots_read_at: u64,
    /// Roots were read with sudo, so running programs are named.
    pub roots_elevated: bool,
}

#[derive(Debug, Serialize)]
pub struct StoreTotals {
    pub paths: u32,
    pub bytes: u64,
    /// Kept alive by at least one GC root.
    pub live_paths: u32,
    pub live_bytes: u64,
    /// Nothing keeps it: `nix-store --gc` would delete it.
    pub garbage_paths: u32,
    pub garbage_bytes: u64,
    /// Kept by two or more kinds of root.
    pub shared_paths: u32,
    pub shared_bytes: u64,
}

/// One row of "where the space is". The rows partition the store, so their
/// `bytes` add up to `store.bytes`.
#[derive(Debug, Serialize)]
pub struct Bucket {
    /// `only` (one kind of root), `shared` (two or more), or `garbage`.
    pub bucket: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub category: Option<Category>,
    pub label: String,
    pub bytes: u64,
    pub paths: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub roots: Option<usize>,
    /// What lets this space go (`freed_by`).
    pub freed_by: &'static str,
}

/// What lets a bucket's space go: of one kind of root's (`Some`), or the
/// shared or the garbage (`None`, by `bucket`).
pub fn freed_by(bucket: &str, category: Option<Category>) -> &'static str {
    match (bucket, category) {
        (_, Some(Category::SystemGenerations)) => {
            "deleting old system generations (the one running stays)"
        }
        (_, Some(Category::ProfileGenerations)) => {
            "deleting old generations of the profiles (those in use stay)"
        }
        (_, Some(Category::Channels)) => "removing the channels",
        (_, Some(Category::BuildResults)) => "removing the result links",
        (_, Some(Category::DevShells)) => "removing the dev shells' links",
        (_, Some(Category::RunningPrograms)) => "the programs stopping: a reboot does it",
        (_, Some(Category::Other)) => "removing those roots",
        ("shared", None) => "every kind of root that keeps it going",
        _ => "a cleanup",
    }
}

/// What programs running now keep, and why it's there: the part of the
/// space page that surprises.
pub const RUNNING_ABOUT: &str = "Files programs running now still use, that no generation \
     or other link keeps: usually programs started before a switch, still running from an \
     older generation, or an open shell. One at a time most free little, since they share \
     it; it all goes once they stop: a reboot does it.";

/// "all together: 2.1 GiB, freed once they stop (a reboot does it)": over
/// the running programs, each of which frees little alone.
pub fn running_together(bytes: u64) -> String {
    format!(
        "all together: {}, freed once they stop (a reboot does it)",
        crate::format::bytes(bytes)
    )
}

/// Running programs split by what stopping one frees: first those that
/// keep something no other root does, then those that free nothing
/// alone. Each part its heading ("… · 3") and its roots, in the order
/// given; a part with none is left out.
pub fn running_split(l: &Loaded, holders: &[usize]) -> Vec<(String, Vec<usize>)> {
    let hs = &l.analysis.holders;
    let (alone, kept): (Vec<usize>, Vec<usize>) =
        holders.iter().partition(|&&i| !hs[i].held_elsewhere);
    [
        ("keep something no other root does", alone),
        ("also kept by other roots: stopping one frees nothing", kept),
    ]
    .into_iter()
    .filter(|(_, list)| !list.is_empty())
    .map(|(title, list)| {
        let n = crate::format::count(list.len() as u64);
        (format!("{title} · {n}"), list)
    })
    .collect()
}

/// What the roots that hold no store path are, a line for each kind:
/// a running program's, at what is being built or fetched and isn't in the
/// store yet; any other's, a stale link. Empty when every root holds one.
pub fn unresolved_said(l: &Loaded) -> Vec<String> {
    let (busy, stale): (Vec<usize>, Vec<usize>) = l
        .analysis
        .unresolved_roots
        .iter()
        .partition(|&&r| l.roots[r].kind == crate::roots::RootKind::RunningProgram);
    let said = [
        match busy.len() {
            0 => None,
            1 => Some("1 root points at a path being built or fetched right now".to_string()),
            n => Some(format!(
                "{} roots point at paths being built or fetched right now",
                crate::format::count(n as u64)
            )),
        },
        match stale.len() {
            0 => None,
            1 => Some("1 root points at a path that isn't in the store: a stale link".to_string()),
            n => Some(format!(
                "{} roots point at paths that aren't in the store: stale links",
                crate::format::count(n as u64)
            )),
        },
    ];
    said.into_iter().flatten().collect()
}

#[derive(Debug, Serialize)]
pub struct SystemGeneration {
    pub current: Option<u32>,
    pub booted: Option<u32>,
    /// The one the system profile points to: what NixOS starts at the next
    /// restart. Not `current` after `nixos-rebuild boot`.
    pub profile: Option<u32>,
    /// The release that is running, "NixOS 25.11", by its name.
    pub release: Option<String>,
    /// The kernel, initrd, kernel modules or kernel parameters differ
    /// between the running and the booted system: only a reboot applies
    /// them.
    pub reboot_pending: bool,
    /// The running system is not the booted one (after any switch).
    pub switched_since_boot: bool,
}

#[derive(Debug, Serialize)]
pub struct RootCounts {
    pub total: usize,
    /// Running-program roots Nix hides from normal users.
    pub hidden: usize,
    /// Roots pointing at paths that are not valid store paths.
    pub unresolved: usize,
}

/// Something the user should know, most important first.
#[derive(Debug, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Warning {
    /// The root list could not be read: every number below is unreliable.
    RootsUnavailable { error: String },
    /// gc would free this much.
    GcAvailable { bytes: u64, paths: u32 },
    RebootPending {
        current: Option<u32>,
        booted: Option<u32>,
    },
}

/// Something nix-trek cannot see or do right now, and how to fix it.
#[derive(Debug, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Limit {
    HiddenRoots { count: usize, fix: &'static str },
    SlowMode { reason: String },
    NixCommandDisabled { fix: &'static str },
    HardLinks { detail: &'static str },
    NoDerivationOutputs { detail: &'static str },
    SettingsUnread { detail: String },
}

#[derive(Debug, Serialize)]
pub struct Status {
    pub schema: u32,
    pub nix_trek_version: &'static str,
    pub generated_at: u64,
    pub system: System,
    pub provenance: Provenance,
    pub store: StoreTotals,
    pub breakdown: Vec<Bucket>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub system_generation: Option<SystemGeneration>,
    pub roots: RootCounts,
    pub warnings: Vec<Warning>,
    pub limits: Vec<Limit>,
    /// Nix's own commands that check these numbers, as the text prints
    /// them: what gc would delete, when there is garbage.
    pub commands: Vec<Shown>,
}

/// What the machine runs, as people say it: "NixOS 25.11", "macOS".
pub fn os_name(l: &Loaded) -> String {
    match () {
        _ if l.system.nixos => crate::update::running_release(l).unwrap_or_else(|| "NixOS".into()),
        _ if l.system.os == "macos" => "macOS".into(),
        _ => l.system.os.clone(),
    }
}

pub fn status(l: &Loaded) -> Status {
    let a = &l.analysis;
    let mut breakdown: Vec<Bucket> = a
        .categories
        .iter()
        .map(|c| Bucket {
            bucket: "only",
            category: Some(c.category),
            label: c.category.label().to_string(),
            bytes: c.only_bytes,
            paths: c.only_paths,
            roots: Some(c.roots),
            freed_by: freed_by("only", Some(c.category)),
        })
        .collect();
    breakdown.push(Bucket {
        bucket: "shared",
        category: None,
        label: "shared by 2+ kinds of root".into(),
        bytes: a.shared_bytes,
        paths: a.shared_paths,
        roots: None,
        freed_by: freed_by("shared", None),
    });
    breakdown.push(Bucket {
        bucket: "garbage",
        category: None,
        label: "garbage".into(),
        bytes: a.garbage_bytes,
        paths: a.garbage_paths,
        roots: None,
        freed_by: freed_by("garbage", None),
    });

    let system_generation = l.system.nixos.then(|| {
        // Generations alike share a path: the one the profile points to,
        // else the newest, is the one that was switched to.
        let gen_of = |store_path: &Option<String>| -> Option<u32> {
            let sp = store_path.as_ref()?;
            let alike = l.roots.iter().filter_map(|r| match r.kind {
                crate::roots::RootKind::SystemGeneration { generation } if &r.target == sp => {
                    Some((r.current, generation))
                }
                _ => None,
            });
            alike.max().map(|(_, generation)| generation)
        };
        let profile = l.roots.iter().find_map(|r| match r.kind {
            crate::roots::RootKind::SystemGeneration { generation } if r.current => {
                Some(generation)
            }
            _ => None,
        });
        SystemGeneration {
            current: gen_of(&l.system.current_system),
            booted: gen_of(&l.system.booted_system),
            profile,
            release: crate::update::running_release(l),
            reboot_pending: l.system.reboot_pending,
            switched_since_boot: l.system.switched_since_boot(),
        }
    });

    let mut warnings = Vec::new();
    if let Some(e) = &l.roots_error {
        warnings.push(Warning::RootsUnavailable { error: e.clone() });
    } else if a.garbage_bytes > 0 {
        warnings.push(Warning::GcAvailable {
            bytes: a.garbage_bytes,
            paths: a.garbage_paths,
        });
    }
    if let Some(g) = &system_generation
        && g.reboot_pending
    {
        warnings.push(Warning::RebootPending {
            current: g.current,
            booted: g.booted,
        });
    }

    Status {
        schema: SCHEMA,
        nix_trek_version: VERSION,
        generated_at: now(),
        provenance: provenance(l),
        store: StoreTotals {
            paths: a.total_paths,
            bytes: a.total_bytes,
            live_paths: a.live_paths,
            live_bytes: a.live_bytes,
            garbage_paths: a.garbage_paths,
            garbage_bytes: a.garbage_bytes,
            shared_paths: a.shared_paths,
            shared_bytes: a.shared_bytes,
        },
        breakdown,
        system_generation,
        roots: RootCounts {
            total: l.roots.len(),
            hidden: l.hidden_roots(),
            unresolved: a.unresolved_roots.len(),
        },
        commands: match warnings
            .iter()
            .any(|w| matches!(w, Warning::GcAvailable { .. }))
        {
            true => vec![commands::garbage()],
            false => vec![],
        },
        warnings,
        limits: limits(l),
        system: l.system.clone(),
    }
}

fn provenance(l: &Loaded) -> Provenance {
    Provenance {
        store_source: l.snapshot.source,
        fallback_reason: l.snapshot.fallback_reason.clone(),
        store_read_at: l.store_read_at,
        roots_read_at: l.roots_read_at,
        roots_elevated: l.roots_elevated,
    }
}

pub fn limits(l: &Loaded) -> Vec<Limit> {
    let mut out = Vec::new();
    let hidden = l.hidden_roots();
    if hidden > 0 {
        out.push(Limit::HiddenRoots {
            count: hidden,
            fix: match l.can_name_programs() {
                true => "--sudo names them (only Nix's list of roots is read with sudo)",
                false => "Nix can't name running programs on this system, even with sudo",
            },
        });
    }
    if let Some(r) = &l.snapshot.fallback_reason {
        out.push(Limit::SlowMode { reason: r.clone() });
    }
    if !l.system.nix_command_enabled {
        out.push(Limit::NixCommandDisabled {
            fix: "add `experimental-features = nix-command` to nix.conf; shown commands include the flag meanwhile",
        });
    }
    if l.system.auto_optimise_store || l.system.store_optimised {
        out.push(Limit::HardLinks {
            detail: "this store is optimised: identical files are shared between paths, so what it all takes on disk can be less than the sizes here (Nix's own)",
        });
    }
    if !l.snapshot.has_drv_outputs && l.system.keep_outputs {
        out.push(Limit::NoDerivationOutputs {
            detail: "keep-outputs is on but the nix command cannot list derivation outputs: garbage may be overstated",
        });
    }
    for n in &l.system.notes {
        out.push(Limit::SettingsUnread { detail: n.clone() });
    }
    out
}

// --- roots ------------------------------------------------------------------

#[derive(Debug, Serialize)]
pub struct HolderDoc {
    /// The store path the links keep alive.
    pub target: String,
    pub name: String,
    pub category: Category,
    /// A short description: "system, generation 3".
    pub description: String,
    /// What deleting every link below would let gc delete. Removing only
    /// some of the links frees nothing.
    pub frees_alone_bytes: u64,
    pub frees_alone_paths: u32,
    /// Of `frees_alone_bytes`, what isn't in its closure: the recipes it
    /// was built from, which gc keeps with it (and, with keep-outputs,
    /// what they were built from). Why it can free more than its closure.
    pub recipes_bytes: u64,
    /// How many of `frees_alone_paths` are those recipes (`.drv` files):
    /// the rest is what it uses.
    pub recipes_paths: u32,
    pub closure_bytes: u64,
    pub closure_paths: u32,
    /// Of `closure_bytes`, what other roots keep too, so removing this one
    /// doesn't free it ("with others" in the app).
    pub with_others_bytes: u64,
    /// Another root also keeps the target, so these links free nothing.
    pub held_elsewhere: bool,
    /// When `held_elsewhere`, why it frees nothing, in a line (`frees_nothing`):
    /// "frees nothing: the system generations keep it too". `None` otherwise.
    pub frees_nothing: Option<String>,
    /// The other roots at its very target, each with its kind and
    /// described: "build result ~/result". While one stands, removing this
    /// frees nothing. Empty when it is the only one.
    pub also: Vec<AlsoLink>,
    pub links: Vec<Root>,
}

#[derive(Debug, Serialize)]
pub struct RootsDoc {
    pub schema: u32,
    pub nix_trek_version: &'static str,
    pub generated_at: u64,
    pub provenance: Provenance,
    /// Sorted by `frees_alone_bytes`, biggest first.
    pub holders: Vec<HolderDoc>,
    /// Roots whose target is not a valid store path.
    pub unresolved: Vec<Root>,
    pub limits: Vec<Limit>,
    /// Nix's own command that lists the roots, as the text prints it.
    pub commands: Vec<Shown>,
}

impl HolderDoc {
    /// The shape it is drawn with: a generation's `◉` or a root's `◆`.
    pub fn shape(&self) -> crate::roots::Shape {
        crate::roots::Shape::of(&self.links)
    }
}

pub fn holder_doc(l: &Loaded, i: usize) -> HolderDoc {
    let h = &l.analysis.holders[i];
    let links: Vec<Root> = h.roots.iter().map(|&r| l.roots[r].clone()).collect();
    HolderDoc {
        target: l.snapshot.full_path(h.target),
        name: l.snapshot.display_name(h.target).to_string(),
        category: h.category,
        description: describe_holder(l, i),
        frees_alone_bytes: h.frees_alone_bytes,
        frees_alone_paths: h.frees_alone_paths,
        recipes_bytes: h.recipes_bytes,
        recipes_paths: h.recipes,
        closure_bytes: h.closure_bytes,
        closure_paths: h.closure_paths,
        with_others_bytes: h.shares_bytes,
        held_elsewhere: h.held_elsewhere,
        frees_nothing: holder_frees_nothing(l, i),
        also: also_links(l, i),
        links,
    }
}

/// The link that says most about a holder: a generation link over
/// `/run/current-system`, which over anything else.
pub fn best_root(l: &Loaded, i: usize) -> &Root {
    use crate::roots::RootKind::*;
    l.analysis.holders[i]
        .roots
        .iter()
        .map(|&r| &l.roots[r])
        .min_by_key(|r| match r.kind {
            SystemGeneration { .. }
            | ProfileGeneration { .. }
            | ChannelsGeneration { .. }
            | HomeManagerGeneration { .. } => 0,
            CurrentSystem | CurrentHome => 1,
            BootedSystem => 2,
            BuildResult | DevShell => 3,
            NixCache | Other => 4,
            RunningProgram => 5,
        })
        .expect("a holder has at least one link")
}

/// Whose generation a root is ("system", "your profile"…), and its number.
pub fn generation_of(kind: &crate::roots::RootKind) -> Option<(String, u32)> {
    use crate::roots::RootKind as K;
    match kind {
        K::SystemGeneration { generation } => Some(("system".into(), *generation)),
        K::ProfileGeneration {
            profile,
            generation,
        }
        | K::ChannelsGeneration {
            profile,
            generation,
        } => Some((profile.clone(), *generation)),
        K::HomeManagerGeneration { generation } => Some(("home-manager".into(), *generation)),
        _ => None,
    }
}

/// Every generation a holder is: its profile's path (two profiles can
/// have the same name), whose it is, and its number.
pub(crate) fn generations_held(l: &Loaded, i: usize) -> Vec<(String, String, u32)> {
    let roots = &l.analysis.holders[i].roots;
    let held = roots.iter().filter_map(|&r| {
        let root = &l.roots[r];
        let (who, n) = generation_of(&root.kind)?;
        let path = crate::roots::profile_of(&root.link).map_or(who.clone(), str::to_string);
        Some((path, who, n))
    });
    held.collect()
}

/// A holder in a few words: "system, generation 3 (current system)".
pub fn describe_holder(l: &Loaded, i: usize) -> String {
    let h = &l.analysis.holders[i];
    let best = best_root(l, i);
    let mut s = best.describe(&l.ctx);
    // Generations with the same contents share one store path: name them
    // all, or one of them seems to be missing.
    if let Some((who, n)) = generation_of(&best.kind) {
        let path = crate::roots::profile_of(&best.link).map_or(who.clone(), str::to_string);
        let all: Vec<u32> = generations_held(l, i)
            .into_iter()
            .filter(|(p, _, _)| *p == path)
            .map(|(_, _, n)| n)
            .collect();
        if all.len() > 1
            && let Some(stem) = s.strip_suffix(&format!(", generation {n}"))
        {
            s = format!("{stem}, generations {}", runs(all));
        }
    }
    let mut tags = Vec::new();
    use crate::roots::RootKind as K;
    if matches!(
        best.kind,
        K::SystemGeneration { .. } | K::CurrentSystem | K::BootedSystem
    ) {
        tags.extend(system_tag(l, i));
    } else if h.roots.iter().any(|&r| l.roots[r].current) {
        // Every profile has its own current generation; say whose.
        tags.push(match &best.kind {
            K::ChannelsGeneration { .. } => "current channels",
            K::HomeManagerGeneration { .. } => "current home-manager",
            _ => "current profile",
        });
    }
    if h.roots
        .iter()
        .any(|&r| l.roots[r].kind == crate::roots::RootKind::BootedSystem)
    {
        tags.push("booted");
    }
    let running = h
        .roots
        .iter()
        .filter(|&&r| l.roots[r].kind == crate::roots::RootKind::RunningProgram)
        .count();
    if running > 0 && best.kind != crate::roots::RootKind::RunningProgram {
        tags.push("in use");
    }
    if !tags.is_empty() {
        s.push_str(&format!(" ({})", tags.join(", ")));
    }
    s
}

/// Whether what's in a holder's closing brackets is only the state tags
/// `describe_holder` adds ("current system, booted"), which a page shows
/// elsewhere too; not a running program's "in use by firefox", the only
/// words saying which program.
pub fn only_state_tags(bracketed: &str) -> bool {
    bracketed.split(", ").all(|t| {
        t.starts_with("current ") || matches!(t, "running" | "starts next" | "booted" | "in use")
    })
}

/// The other roots at a holder's very store path: "build result
/// ~/result" for "your profile, generation 2". While one stands, removing
/// another frees nothing; together they free what "kept together" says.
pub fn also_links(l: &Loaded, i: usize) -> Vec<AlsoLink> {
    let a = &l.analysis;
    a.holders_at(a.holders[i].target)
        .filter(|&j| j != i)
        .map(|j| AlsoLink {
            category: a.holders[j].category,
            description: describe_holder(l, j),
        })
        .collect()
}

/// "the system generations and build results".
pub fn kinds_words(cs: &[Category]) -> String {
    let names: Vec<String> = cs.iter().map(|c| format!("the {}", c.label())).collect();
    crate::format::and_list(&names)
}

/// Why a root frees nothing alone, in a line: "frees nothing: the system
/// generations keep it too". `None`: no root of that kind is there now.
pub fn frees_nothing(l: &Loaded, h: Option<usize>) -> String {
    let Some(h) = h else {
        return "frees nothing: other roots keep it all".into();
    };
    // Other roots at this very path: each leaves it to the others.
    match also_links(l, h).len() {
        0 => {}
        1 => return "frees nothing alone: another root points at it too".into(),
        _ => return "frees nothing alone: other roots point at it too".into(),
    }
    let holder = &l.analysis.holders[h];
    let others = l.analysis.also_kept_by(holder);
    match others.is_empty() {
        true if holder.is(Category::RunningPrograms) => {
            "frees nothing: other running programs keep it too".into()
        }
        true => "frees nothing: other roots of its kind keep it too".into(),
        false => format!("frees nothing: {} keep it too", kinds_words(&others)),
    }
}

/// A root's `frees_nothing`, when another root keeps its target too and
/// removing it alone frees nothing; `None` when it frees something.
pub fn holder_frees_nothing(l: &Loaded, i: usize) -> Option<String> {
    l.analysis.holders[i]
        .held_elsewhere
        .then(|| frees_nothing(l, Some(i)))
}

/// The root a path is named by when roots point at it: of a generation
/// and a ./result at one system, the generation; a running program only
/// when nothing else is.
pub fn root_at(l: &Loaded, t: u32) -> Option<usize> {
    let hs = &l.analysis.holders;
    l.analysis
        .holders_at(t)
        .min_by_key(|&h| (hs[h].category == Category::RunningPrograms, hs[h].category))
}

/// Another root at a holder's store path, described.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AlsoLink {
    pub category: Category,
    pub description: String,
}

/// The roots that keep a path, grouped by kind in the order and words of
/// its "kept by" (`Category::short`), so each word there has its roots
/// under it, each in the order given. Each item: its kind, and the root.
pub fn by_kind<T>(roots: impl IntoIterator<Item = (Category, T)>) -> Vec<(Category, Vec<T>)> {
    let mut groups: Vec<(Category, Vec<T>)> = Vec::new();
    for (c, r) in roots {
        match groups.iter_mut().find(|g| g.0 == c) {
            Some(g) => g.1.push(r),
            None => groups.push((c, vec![r])),
        }
    }
    groups.sort_by_key(|g| g.0);
    groups
}

/// A system's tag: whether it runs, and whether it's the one the system
/// profile points to.
fn system_tag(l: &Loaded, i: usize) -> Option<&'static str> {
    use crate::history::Standing;
    let best = best_root(l, i);
    match crate::history::standing(l, i) {
        // `/run/current-system` says so itself.
        Standing::Current | Standing::Running
            if best.kind == crate::roots::RootKind::CurrentSystem =>
        {
            None
        }
        Standing::Current => Some("current system"),
        Standing::Running => Some("running"),
        Standing::StartsNext => Some("starts next"),
        Standing::Other => None,
    }
}

pub fn roots_doc(l: &Loaded) -> RootsDoc {
    RootsDoc {
        schema: SCHEMA,
        nix_trek_version: VERSION,
        generated_at: now(),
        provenance: provenance(l),
        holders: (0..l.analysis.holders.len())
            .map(|i| holder_doc(l, i))
            .collect(),
        unresolved: l
            .analysis
            .unresolved_roots
            .iter()
            .map(|&i| l.roots[i].clone())
            .collect(),
        limits: limits(l),
        commands: roots_commands(),
    }
}

// --- impact -----------------------------------------------------------------

#[derive(Debug, Clone, Serialize)]
pub struct PathRef {
    pub path: String,
    pub name: String,
    pub size_bytes: u64,
}

#[derive(Debug, Serialize)]
pub struct ImpactDoc {
    pub schema: u32,
    pub nix_trek_version: &'static str,
    pub generated_at: u64,
    pub path: String,
    pub name: String,
    /// What nixpkgs says it is, as in `WhyDoc`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub nixpkgs: Option<crate::describe::Description>,
    /// The name it was asked about by, and what else that name matches.
    #[serde(flatten)]
    pub resolution: Resolution,
    /// The path itself, not counting what it refers to.
    pub size_bytes: u64,
    pub closure_bytes: u64,
    pub closure_paths: u32,
    /// `None` for a recipe: Nix writes those itself, so it says nothing.
    pub came_from: Option<CameFromDoc>,
    /// The name Nix gives it, when nix-trek names it better (`name`).
    pub nix_name: Option<String>,
    /// What it is, when its name doesn't say: "a recipe, not the program",
    /// "a folder's files, copied in".
    pub what_it_is: Option<&'static str>,
    /// When it came into the store (Unix seconds).
    pub added: Option<u64>,
    /// For files copied in as they were: what fills them, biggest first
    /// (name, bytes), five at most. Empty otherwise.
    pub biggest_inside: Vec<(String, u64)>,
    /// Nothing keeps it; gc would delete it.
    pub garbage: bool,
    /// The roots keeping it alive.
    pub held_by: Vec<HolderDoc>,
    /// Paths that refer to it directly: the live ones first, then the
    /// garbage, as `why` lists them.
    pub direct_users: Vec<UserRef>,
    /// How many of `direct_users`, the last ones, are garbage.
    pub garbage_direct_users: u64,
    /// What gc could delete if every root in `held_by` were removed.
    pub frees_if_holders_removed_bytes: u64,
    pub frees_if_holders_removed_paths: u32,
    /// How the system running now keeps it, if it does: then removing roots
    /// won't free it while that system runs.
    pub running_system: Option<InUse>,
    /// GC impact only, from the current store. Removing a package from your
    /// configuration and rebuilding can differ: something else in the new
    /// system may still use it.
    pub estimate: bool,
    /// What the estimate can't promise, in words for this machine
    /// (`estimate_note`).
    pub estimate_note: String,
    pub commands: Vec<Shown>,
}

/// Under what a cleanup would free, what it can't promise, worded for the
/// machine: a system config where there is one, else the profile.
pub fn estimate_note(m: crate::system::Machine) -> String {
    let undo = match m.config() {
        Some(config) => format!("removing it from {config} and rebuilding"),
        None => "removing it from your profile".into(),
    };
    format!("an estimate of what a cleanup frees: {undo} can differ")
}

/// How a path got here.
#[derive(Debug, Serialize)]
pub struct CameFromDoc {
    /// "cache", "built", "files" or "copied".
    pub kind: &'static str,
    /// Who signed it.
    pub cache: Option<String>,
}

pub fn impact_doc(l: &Loaded, path: u32) -> ImpactDoc {
    let i: Impact = impact(&l.snapshot, &l.analysis, path);
    let full = l.snapshot.full_path(path);
    ImpactDoc {
        nixpkgs: None,
        schema: SCHEMA,
        resolution: Resolution::default(),
        nix_trek_version: VERSION,
        generated_at: now(),
        name: l.snapshot.display_name(path).to_string(),
        size_bytes: l.snapshot.nar_size[path as usize],
        closure_bytes: i.closure_bytes,
        closure_paths: i.closure_paths,
        nix_name: l
            .snapshot
            .renamed(path)
            .then(|| crate::store::name_of(l.snapshot.base_name(path)).to_string()),
        what_it_is: l.snapshot.what_it_is(path),
        added: added(&l.snapshot, path),
        biggest_inside: match l.snapshot.is_files(path) {
            true => {
                crate::store::biggest_inside(std::path::Path::new(&l.snapshot.full_path(path)), 5)
            }
            false => vec![],
        },
        came_from: (!l.snapshot.is_derivation(path)).then(|| {
            let c = l.snapshot.came_from(path);
            CameFromDoc {
                kind: c.kind(),
                cache: match c {
                    crate::store::CameFrom::Cache(s) => Some(s.clone()),
                    _ => None,
                },
            }
        }),
        garbage: i.garbage,
        held_by: i.held_by.iter().map(|&h| holder_doc(l, h)).collect(),
        direct_users: i.direct_users.iter().map(|&u| user_ref(l, u)).collect(),
        garbage_direct_users: i.garbage_users as u64,
        frees_if_holders_removed_bytes: i.frees_bytes,
        frees_if_holders_removed_paths: i.frees_paths,
        running_system: in_use_now(l, path, &i.held_by),
        estimate: true,
        estimate_note: estimate_note(l.system.machine()),
        commands: vec![
            commands::roots_of(&full),
            commands::referrers(&full),
            commands::closure(&l.system, &full),
            commands::verify(&l.system, &full),
        ],
        path: full,
    }
}

/// How the system that's running keeps a path.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum InUse {
    /// It's among what the system uses.
    Uses,
    /// Nix keeps it as what something in the system was made from: a
    /// recipe (keep-derivations), or with keep-outputs what built it.
    MadeFrom,
}

impl InUse {
    pub fn says(self) -> &'static str {
        match self {
            InUse::Uses => {
                "It's part of the system you're running, so it stays until your config no longer uses it."
            }
            InUse::MadeFrom => {
                "Nix keeps it because something in the system you're running was made from it, so it stays as long as that system does."
            }
        }
    }
}

/// Whether the system that's running is among `path`'s holders, and how
/// it keeps it.
pub fn in_use_now(l: &Loaded, path: u32, holders: &[usize]) -> Option<InUse> {
    let running = holders.iter().map(|&h| &l.analysis.holders[h]).find(|h| {
        h.roots
            .iter()
            .any(|&r| l.roots[r].kind == crate::roots::RootKind::CurrentSystem)
    })?;
    // What it uses is what it refers to, all the way down.
    let s = &l.snapshot;
    let mut seen = std::collections::HashSet::from([running.target]);
    let mut todo = vec![running.target];
    while let Some(v) = todo.pop() {
        if v == path {
            return Some(InUse::Uses);
        }
        todo.extend(s.refs.succ(v).iter().filter(|&&w| seen.insert(w)));
    }
    Some(InUse::MadeFrom)
}

/// `nix-trek why <path>`: why a path is on the system.
#[derive(Debug, Serialize)]
pub struct WhyDoc {
    pub schema: u32,
    pub nix_trek_version: &'static str,
    pub generated_at: u64,
    pub path: String,
    pub name: String,
    /// The name it was asked about by, and what else that name matches.
    #[serde(flatten)]
    pub resolution: Resolution,
    pub size_bytes: u64,
    /// With `--depends-on`, the path the question starts from (`why A
    /// --depends-on B`: A, and `path` is B); the route and every route
    /// are then from it. `null` when they start from the roots.
    pub from: Option<FromDoc>,
    /// With `--depends-on`, the answer in words, before the route: "systemd-
    /// 258.7 needs it through libssh2-1.11.1", the step that refers to it,
    /// or "… refers to it directly". `null` without it.
    pub through: Option<String>,
    /// Nothing keeps it; gc would delete it.
    pub garbage: bool,
    /// Who asked for it, when it is one of the installed packages' paths
    /// and that is known: "you asked for it, in hosts/laptop.nix".
    pub who_asked: Option<WhoAsked>,
    /// What nixpkgs says it is, when the list of nixpkgs has been
    /// downloaded and has its package.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub nixpkgs: Option<crate::describe::Description>,
    /// Every root whose closure contains the path, current generations first.
    pub kept_by: Vec<HolderDoc>,
    /// A root that points at the path itself, if any.
    pub held_directly_by: Option<HolderDoc>,
    /// The root the route starts from: a current generation when one keeps
    /// the path, a running program only when nothing else does.
    pub route_from: Option<HolderDoc>,
    /// The heading `held_directly_by` is listed under, first: "it is a
    /// root itself", or "a running program is using it" when only a
    /// running program keeps it. `null` when it isn't listed first.
    pub itself_heading: Option<String>,
    /// Said under it when no other root needs the path: "no other root
    /// needs it".
    pub no_other_root: Option<String>,
    /// The roots listed under `others_heading`: indexes into `kept_by`,
    /// in its order (all but the root listed first or last).
    pub others: Vec<usize>,
    /// "also needed by 2 roots" (after the root itself) or "kept alive by
    /// 2 roots"; the faces add `OTHERS_HOW`. `null` when there are none.
    pub others_heading: Option<String>,
    /// The heading `held_directly_by` is listed under, last, when it's a
    /// running program and other roots keep the path anyway: quitting it
    /// wouldn't let the path go. "a running program is using it too".
    pub running_heading: Option<String>,
    /// The shortest chain from that root's target to the path, both ends
    /// included. Empty when garbage.
    pub shortest_route: Vec<PathRef>,
    /// Paths that refer to it directly, live ones first.
    pub direct_users: Vec<UserRef>,
    /// How many of `direct_users`, the last ones, are garbage.
    pub garbage_direct_users: u64,
    /// Every route from `route_from`'s target, with `--all`; else, and
    /// when references don't lead there (a recipe kept by gc), `null`.
    pub all_routes: Option<AllRoutesDoc>,
    /// With `--all`, when there's no more than the shortest route to show,
    /// why: "the only route", or `routes::NO_ROUTE`.
    pub all_routes_note: Option<String>,
    pub commands: Vec<Shown>,
}

/// The path a `why … --depends-on` question starts from, and the name it
/// was asked by.
#[derive(Debug, Serialize)]
pub struct FromDoc {
    #[serde(flatten)]
    pub path: PathRef,
    #[serde(flatten)]
    pub resolution: Resolution,
    /// What it's called where nix-trek says it: a generation as the app's
    /// mark names it ("system 7", "system 7–8" for two at one path), any
    /// other path by its name (`start_called`).
    pub called: String,
}

/// `nix-trek needs <path>` and `nix-trek closure <path>`: what a path needs,
/// directly or at every level.
#[derive(Debug, Serialize)]
pub struct ClosureDoc {
    pub schema: u32,
    pub nix_trek_version: &'static str,
    pub generated_at: u64,
    pub path: String,
    pub name: String,
    /// The name it was asked about by, and what else that name matches.
    #[serde(flatten)]
    pub resolution: Resolution,
    pub size_bytes: u64,
    /// The path plus everything it needs.
    pub closure_bytes: u64,
    pub closure_paths: u32,
    /// Its direct dependencies, biggest `only_via_bytes` first.
    pub dependencies: Vec<DepDoc>,
    /// From `closure` only: the path and everything it needs, biggest first.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub closure: Option<Vec<PathRef>>,
    pub commands: Vec<Shown>,
}

#[derive(Debug, Serialize)]
pub struct DepDoc {
    pub path: String,
    pub name: String,
    pub size_bytes: u64,
    pub closure_bytes: u64,
    pub closure_paths: u32,
    /// What the parent stops needing without this dependency: the part of
    /// its closure reached only through it. 0 when another dependency also
    /// brings it in.
    pub only_via_bytes: u64,
    pub only_via_paths: u32,
}

/// A path that refers to another, and what keeps it: its state, which the
/// app colours its ● by (green one kind of root, yellow several, red
/// garbage), and the text too.
#[derive(Debug, Serialize)]
pub struct UserRef {
    #[serde(flatten)]
    pub path: PathRef,
    /// The kinds of root that keep it; empty for garbage.
    pub kept_by: Vec<Category>,
}

/// What nothing keeps, in a word: what `state_words` says for it, and the
/// app's tag after a garbage path's name, so the faces say it alike.
pub const GARBAGE: &str = "garbage";

/// A path's state in words, from the kinds of root that keep it: what
/// colours its ● in the app, said for where there's no colour.
/// "garbage", or the kinds: "system generations, build results".
pub fn state_words(kept_by: &[Category]) -> String {
    match kept_by {
        [] => GARBAGE.into(),
        _ => {
            let labels: Vec<&str> = kept_by.iter().map(|c| c.label()).collect();
            labels.join(", ")
        }
    }
}

/// What the heading over a path's direct users adds when some are
/// garbage, which are listed last: "the last 2 are garbage".
pub fn garbage_users_note(listed: usize, garbage: usize) -> Option<String> {
    match garbage {
        0 => None,
        n if n == listed => Some("all of them garbage".into()),
        1 => Some("the last one is garbage".into()),
        n => Some(format!("the last {n} are garbage")),
    }
}

fn user_ref(l: &Loaded, v: u32) -> UserRef {
    UserRef {
        path: path_ref(l, v),
        kept_by: Category::from_bits(l.analysis.mask[v as usize]).collect(),
    }
}

fn path_ref(l: &Loaded, v: u32) -> PathRef {
    PathRef {
        path: l.snapshot.full_path(v),
        name: l.snapshot.display_name(v).to_string(),
        size_bytes: l.snapshot.nar_size[v as usize],
    }
}

/// Per holder: true when one of its links is a current generation.
pub fn current_holders(l: &Loaded) -> Vec<bool> {
    l.analysis
        .holders
        .iter()
        .map(|h| h.roots.iter().any(|&r| l.roots[r].current))
        .collect()
}

/// Who asked for a path, and in words.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct WhoAsked {
    /// "you asked for it, in hosts/laptop.nix"
    pub says: String,
    /// As `installed`'s packages give it.
    pub origin: crate::installed::Origin,
}

/// Who asked for `path`, of what is installed (`installed::places`).
pub fn who_asked(places: &[crate::installed::Place], path: u32) -> Option<WhoAsked> {
    let o = crate::installed::asked_for(places, path)?;
    Some(WhoAsked {
        says: o.asked(),
        origin: o.clone(),
    })
}

/// How the why page lays out what keeps a path, decided once for every
/// face: which root goes first, which are the others, and the headings.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WhyLayout {
    /// The root at the path itself, listed first under `itself`.
    pub first: Option<usize>,
    pub itself: Option<&'static str>,
    /// Said under it when nothing else needs the path.
    pub alone: Option<&'static str>,
    /// The other roots (holders), under `others_heading` and `OTHERS_HOW`.
    pub others: Vec<usize>,
    pub others_heading: Option<String>,
    /// A running program at the path, listed after the others under
    /// `running_heading`: they keep it anyway.
    pub last: Option<usize>,
    pub running_heading: Option<&'static str>,
}

/// What follows `WhyLayout::others_heading`.
pub const OTHERS_HOW: &str = "directly or through other paths";

/// The why page's layout for `w` (`Explorer::why`).
pub fn why_layout(l: &Loaded, w: &crate::explore::Why) -> WhyLayout {
    let mut out = WhyLayout::default();
    if w.garbage {
        return out;
    }
    // A root's own target is "kept" by that root; say so plainly and list
    // the *other* roots whose closure contains it.
    out.others = (w.kept_by.iter().copied())
        .filter(|&h| Some(h) != w.direct_holder)
        .collect();
    // A running program that uses it comes after the roots that keep it
    // anyway: quitting the program wouldn't let it go.
    let running = w
        .direct_holder
        .filter(|&h| l.analysis.holders[h].category == Category::RunningPrograms);
    match (w.direct_holder, running) {
        (Some(h), Some(_)) if !out.others.is_empty() => {
            out.last = Some(h);
            out.running_heading = Some("a running program is using it too");
        }
        (Some(h), running) => {
            out.first = Some(h);
            out.itself = Some(match running {
                Some(_) => "a running program is using it",
                None => "it is a root itself",
            });
        }
        (None, _) => {}
    }
    if out.others.is_empty() {
        out.alone = out.first.map(|_| "no other root needs it");
    } else {
        out.others_heading = Some(format!(
            "{} {}",
            match out.first {
                Some(_) => "also needed by",
                None => "kept alive by",
            },
            crate::format::plural(out.others.len() as u64, "root", "roots")
        ));
    }
    out
}

/// `places`: what is installed, to say who asked for it.
pub fn why_doc(
    l: &Loaded,
    e: &mut Explorer,
    path: u32,
    places: &[crate::installed::Place],
) -> WhyDoc {
    let w = e.why(&l.snapshot, &l.analysis, &current_holders(l), path);
    let layout = why_layout(l, &w);
    let full = l.snapshot.full_path(path);
    let mut commands = vec![];
    if let Some(from) = w.depends_from.last().copied().flatten() {
        let start = match w.route.first() == Some(&from) {
            true => commands::Start::Root,
            false => commands::Start::OnRoute,
        };
        commands.push(commands::why_depends(
            &l.system,
            &l.snapshot.full_path(from),
            &full,
            start,
        ));
    }
    commands.push(commands::roots_of(&full));
    commands.push(commands::referrers(&full));
    // Where each holder is in `kept_by`: looked up, not searched for, as
    // tens of thousands of roots can keep one path.
    let mut at: std::collections::HashMap<usize, usize> =
        std::collections::HashMap::with_capacity(w.kept_by.len());
    for (i, &h) in w.kept_by.iter().enumerate() {
        at.entry(h).or_insert(i);
    }
    WhyDoc {
        schema: SCHEMA,
        resolution: Resolution::default(),
        nix_trek_version: VERSION,
        generated_at: now(),
        name: l.snapshot.display_name(path).to_string(),
        size_bytes: l.snapshot.nar_size[path as usize],
        from: None,
        through: None,
        nixpkgs: None,
        garbage: w.garbage,
        who_asked: who_asked(places, path),
        kept_by: w.kept_by.iter().map(|&h| holder_doc(l, h)).collect(),
        held_directly_by: w.direct_holder.map(|h| holder_doc(l, h)),
        route_from: w.route_holder.map(|h| holder_doc(l, h)),
        itself_heading: layout.itself.map(String::from),
        no_other_root: layout.alone.map(String::from),
        others: (layout.others.iter())
            .filter_map(|h| at.get(h).copied())
            .collect(),
        others_heading: layout.others_heading,
        running_heading: layout.running_heading.map(String::from),
        shortest_route: w.route.iter().map(|&v| path_ref(l, v)).collect(),
        direct_users: w.direct_users.iter().map(|&v| user_ref(l, v)).collect(),
        garbage_direct_users: w
            .direct_users
            .iter()
            .filter(|&&v| l.analysis.mask[v as usize] == 0)
            .count() as u64,
        commands,
        path: full,
        all_routes: None,
        all_routes_note: None,
    }
}

/// Why `why a --depends-on b` has no route to show.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoRoute {
    /// a and b are one path.
    SamePath,
    /// Nothing a needs is b; `other_way`: b needs a, so the question was
    /// most likely asked the wrong way round.
    NotNeeded { other_way: bool },
}

impl NoRoute {
    /// The error's kind, in the JSON.
    pub fn kind(self) -> &'static str {
        match self {
            NoRoute::SamePath => "usage",
            NoRoute::NotNeeded { .. } => "not_a_dependency",
        }
    }

    /// What to say, about `from` and `path`, with what to ask instead.
    pub fn message(self, l: &Loaded, from: u32, path: u32) -> String {
        let s = &l.snapshot;
        let quote = commands::quote;
        // The start as every face calls it ("system 2"); a path by its name.
        let a = start_called(l, from);
        let (a, b) = (a.as_str(), s.display_name(path));
        let (pa, pb) = (quote(&s.full_path(from)), quote(&s.full_path(path)));
        match self {
            NoRoute::SamePath => {
                format!("{a} is the path --depends-on names too: ask why one path needs another")
            }
            NoRoute::NotNeeded { other_way: true } => format!(
                "{a} doesn't depend on {b}: nothing it needs, at any depth, is {b}. It's the \
                 other way round, {b} depends on {a}: nix-trek why {pb} --depends-on {pa}"
            ),
            NoRoute::NotNeeded { other_way: false } => format!(
                "{a} doesn't depend on {b}: nothing it needs, at any depth, is {b}. Why {b} \
                 is here at all: nix-trek why {pb}"
            ),
        }
    }
}

/// `nix-trek why <from> --depends-on <path>`: why `from` needs `path`, the
/// shortest chain of references between them. What keeps `path` is as
/// `why_doc` has it; the route starts from `from`, at no root, and the
/// command to check it against is `nix why-depends from path`. `asked`:
/// how `from` was found from what was typed.
pub fn why_from_doc(
    l: &Loaded,
    e: &mut Explorer,
    (from, asked): (u32, Resolution),
    path: u32,
    places: &[crate::installed::Place],
) -> Result<WhyDoc, NoRoute> {
    let s = &l.snapshot;
    if let Some(no) = no_route(l, e, from, path) {
        return Err(no);
    }
    let route = e.route_between(s, from, path).unwrap_or_default();
    let mut doc = why_doc(l, e, path, places);
    let start = start_called(l, from);
    doc.from = Some(FromDoc {
        path: path_ref(l, from),
        resolution: asked,
        called: start.clone(),
    });
    doc.route_from = None;
    doc.shortest_route = route.iter().map(|&v| path_ref(l, v)).collect();
    let mut names: Vec<&str> = route.iter().map(|&v| s.display_name(v)).collect();
    names[0] = &start;
    doc.through = Some(through(&names));
    doc.commands = vec![commands::why_depends(
        &l.system,
        &s.full_path(from),
        &doc.path,
        commands::Start::Asked,
    )];
    Ok(doc)
}

/// Why `why from --depends-on path` has no route, if it hasn't: decided
/// once for every face, and with no document made, for the app to ask
/// before it opens the page.
pub fn no_route(l: &Loaded, e: &mut Explorer, from: u32, path: u32) -> Option<NoRoute> {
    let s = &l.snapshot;
    if from == path {
        return Some(NoRoute::SamePath);
    }
    e.route_between(s, from, path)
        .is_none()
        .then(|| NoRoute::NotNeeded {
            other_way: e.route_between(s, path, from).is_some(),
        })
}

/// What the start of `why a --depends-on b` is called, in every face: a
/// generation by its profile and number, as the app's mark names it
/// ("system 7"; "system 7–8" when two have one path), any other path by
/// its name. A `result` at a path isn't what the path is called.
pub fn start_called(l: &Loaded, path: u32) -> String {
    if let Some(i) = root_at(l, path) {
        let best = best_root(l, i);
        if let Some((who, n)) = generation_of(&best.kind) {
            let profile = crate::roots::profile_of(&best.link).map_or(who.clone(), str::to_string);
            let all: Vec<u32> = (generations_held(l, i).into_iter())
                .filter(|(p, _, _)| *p == profile)
                .map(|(_, _, n)| n)
                .collect();
            return match all.len() > 1 {
                true => format!("{who} {}", runs(all)),
                false => format!("{who} {n}"),
            };
        }
    }
    l.snapshot.display_name(path).to_string()
}

/// A route from one path to another in words, the answer before it:
/// "systemd-258.7 needs it through libssh2-1.11.1", the step that refers
/// to it, or "systemd-258.7 refers to it directly". `route`: its steps'
/// names, both ends included.
pub fn through(route: &[&str]) -> String {
    match route {
        [a, _] => format!("{a} refers to it directly"),
        [a, .., by, _] => format!("{a} needs it through {by}"),
        [a, ..] => format!("{a} is it"),
        [] => String::new(),
    }
}

/// Every route from a root to a path (`routes::all`), its paths named.
#[derive(Debug, Serialize)]
pub struct AllRoutesDoc {
    #[serde(flatten)]
    pub routes: crate::routes::AllRoutes,
    /// As nix-trek words them: the heading, what joins the root to the
    /// shared end, and the heading of what holds it.
    pub heading: String,
    pub via: String,
    pub held_heading: String,
    /// From where routes stop differing, down to the path.
    pub ending: Vec<PathRef>,
    /// What refers to `ending`'s first step, with the routes through each.
    pub held_by: Vec<HeldByDoc>,
}

#[derive(Debug, Serialize)]
pub struct HeldByDoc {
    #[serde(flatten)]
    pub path: PathRef,
    #[serde(flatten)]
    pub held: crate::routes::HeldBy,
    /// Beside another of the same name: what holds this one, by name.
    pub within: Option<String>,
    /// Beside another of the same name `within` can't tell apart: the
    /// start of its hash.
    pub twin_hash: Option<String>,
    /// When a root points at it: whose ("your profile, generation 5").
    pub root: Option<String>,
    /// "3 routes", or "at least …" past what's counted.
    pub routes_words: String,
    /// The kinds of root that keep it, as a direct user's: its state,
    /// which the faces colour it by. Empty when garbage.
    pub kept_by: Vec<Category>,
}

impl WhyDoc {
    /// With every route from the route's root, or from the path asked
    /// from, as `--all` asks.
    pub fn with_all_routes(mut self, l: &Loaded) -> Self {
        let s = &l.snapshot;
        let from = self.shortest_route.first().and_then(|r| s.lookup(&r.path));
        let to = s.lookup(&self.path);
        let start = match &self.from {
            Some(f) => f.called.clone(),
            None => "the root".to_string(),
        };
        self.all_routes = from
            .zip(to)
            .and_then(|(f, t)| crate::routes::all(s, f, t))
            .map(|r| AllRoutesDoc {
                ending: r.ending.iter().map(|&v| path_ref(l, v)).collect(),
                held_by: r
                    .held_by
                    .iter()
                    .map(|&h| HeldByDoc {
                        path: path_ref(l, h.path),
                        held: h,
                        within: h.within.map(|w| s.display_name(w).to_string()),
                        twin_hash: h
                            .twin
                            .then(|| crate::store::hash_start(s.base_name(h.path)).to_string()),
                        root: root_at(l, h.path).map(|i| describe_holder(l, i)),
                        routes_words: h.routes_words(),
                        kept_by: Category::from_bits(l.analysis.mask[h.path as usize]).collect(),
                    })
                    .collect(),
                heading: r.heading_from(s, &start),
                via: r.via(),
                held_heading: r.held_heading(s),
                routes: r,
            });
        // The command that shows the same, to check it against: in place
        // of the one for a single route.
        let many = self.all_routes.as_ref().is_some_and(|a| a.routes.count > 1);
        self.all_routes_note = match (&self.all_routes, self.shortest_route.is_empty()) {
            (Some(a), _) if a.routes.count == 1 => Some(crate::routes::ONLY_ROUTE.into()),
            (None, false) => Some(crate::routes::NO_ROUTE.into()),
            _ => None,
        };
        if let (true, Some(from)) = (many, self.shortest_route.first()) {
            let start = match self.from {
                Some(_) => commands::Start::Asked,
                None => commands::Start::Root,
            };
            let all = commands::why_depends_all(&l.system, &from.path, &self.path, start);
            let one = self.commands.iter().position(|c| {
                c.command
                    .as_deref()
                    .is_some_and(|c| c.contains(" why-depends "))
            });
            match one {
                Some(i) => self.commands[i] = all,
                None => self.commands.insert(0, all),
            }
        }
        self
    }
}

/// `all` lists the whole closure too, not only the direct dependencies.
pub fn closure_doc(l: &Loaded, e: &mut Explorer, path: u32, all: bool) -> ClosureDoc {
    let s = &l.snapshot;
    let (closure_bytes, closure_paths) = e.closure(s, path);
    let full = s.full_path(path);
    ClosureDoc {
        schema: SCHEMA,
        resolution: Resolution::default(),
        nix_trek_version: VERSION,
        generated_at: now(),
        name: s.display_name(path).to_string(),
        size_bytes: s.nar_size[path as usize],
        closure_bytes,
        closure_paths,
        dependencies: e
            .dependencies(s, path)
            .into_iter()
            .map(|d| DepDoc {
                path: s.full_path(d.path),
                name: s.display_name(d.path).to_string(),
                size_bytes: s.nar_size[d.path as usize],
                closure_bytes: d.closure_bytes,
                closure_paths: d.closure_paths,
                only_via_bytes: d.only_via_bytes,
                only_via_paths: d.only_via_paths,
            })
            .collect(),
        closure: all.then(|| {
            e.closure_list(s, path)
                .into_iter()
                .map(|v| path_ref(l, v))
                .collect()
        }),
        commands: vec![
            if all {
                commands::requisites(&l.system, &full)
            } else {
                commands::references(&full)
            },
            commands::closure(&l.system, &full),
        ],
        path: full,
    }
}

/// `nix-trek needs --build` and `closure --build`: what building takes.
#[derive(Debug, Serialize)]
pub struct BuildDoc {
    pub schema: u32,
    pub nix_trek_version: &'static str,
    pub generated_at: u64,
    pub path: String,
    pub name: String,
    /// The name it was asked about by, and what else that name matches.
    #[serde(flatten)]
    pub resolution: Resolution,
    /// The `.drv` that makes it.
    pub recipe: String,
    /// True when `inputs` goes all the way down, not just one level.
    pub all: bool,
    pub inputs: Vec<InputDoc>,
    /// `needs --build` only: what building it takes, with what its inputs
    /// need to run; set by [`with_takes`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub takes: Option<crate::build::Takes>,
    pub commands: Vec<Shown>,
}

/// Adds what building takes to `needs --build`'s document, with the
/// command that asks the first cache the same.
pub fn with_takes(doc: &mut BuildDoc, l: &Loaded, t: crate::build::Takes) {
    if let Some(cache) = t.caches.first() {
        doc.commands
            .push(commands::cache_closure(&l.system, cache, &t.asked));
    }
    doc.takes = Some(t);
}

#[derive(Debug, Serialize)]
pub struct InputDoc {
    /// "recipe" (another `.drv`) or "file" (source code, a patch…).
    pub kind: &'static str,
    pub path: String,
    pub name: String,
    /// A file's size, or the size of what a recipe made; null when none of
    /// what it makes is on this machine.
    pub on_disk_bytes: Option<u64>,
}

/// `None` when the recipe isn't on this machine.
pub fn build_doc(l: &Loaded, e: &mut Explorer, path: u32, all: bool) -> Option<BuildDoc> {
    use crate::build::{Input, inputs, recipe};
    let s = &l.snapshot;
    let drv = recipe(s, path)?;
    let full = s.full_path(path);
    let recipe = s.full_path(drv);
    let mut commands = vec![
        commands::build_inputs(&l.system, &recipe, all),
        commands::show_recipe(&l.system, &recipe),
    ];
    if drv != path {
        commands.push(commands::find_recipe(&full));
    }
    Some(BuildDoc {
        schema: SCHEMA,
        resolution: Resolution::default(),
        nix_trek_version: VERSION,
        generated_at: now(),
        name: s.display_name(path).to_string(),
        path: full,
        recipe,
        all,
        inputs: inputs(s, e, drv, all)
            .into_iter()
            .map(|i| {
                let (kind, p, on_disk_bytes) = match i {
                    Input::Recipe { path, result } => ("recipe", path, result),
                    Input::File { path } => ("file", path, Some(s.nar_size[path as usize])),
                };
                InputDoc {
                    kind,
                    path: s.full_path(p),
                    name: s.display_name(p).to_string(),
                    on_disk_bytes,
                }
            })
            .collect(),
        takes: None,
        commands,
    })
}

// --- resolving what the user typed -------------------------------------------

/// What a name the user typed could mean.
pub enum Resolved {
    /// `whole`: when a name meant what's installed by that name, and that is
    /// one of a package's outputs (`glibc` is glibc-2.40-224-bin), the
    /// package itself, if it's in the store too. `others`: what else a name
    /// (not a path) matches, `whole` among them, live first, biggest first.
    Found {
        path: u32,
        whole: Option<u32>,
        others: Option<Vec<u32>>,
    },
    /// Several store paths match; live ones first.
    Ambiguous(Vec<u32>),
    NotFound,
}

/// Accepts a store path (or a path inside one), a symlink into the store
/// (`/run/current-system`, `./result`), a base name, or a package name
/// (`hello`, `hello-2.12.3`).
pub fn resolve(l: &Loaded, query: &str) -> Resolved {
    resolve_among(l, query, None)
}

/// `resolve`, for what `from` needs (`why a --depends-on b`'s b): a name
/// means one of the paths `from` reaches, so `openssl` is the one of two
/// versions it uses, and `glibc` its library rather than the `-bin`
/// that's installed. A name nothing it needs has is resolved as anywhere,
/// so the answer can say it isn't needed.
pub fn resolve_needed_by(l: &Loaded, query: &str, from: u32) -> Resolved {
    match resolve_among(l, query, Some(&needed_by(l, from))) {
        Resolved::NotFound => resolve(l, query),
        r => r,
    }
}

/// What `from` needs at any depth, by path number: where the name after
/// `--depends-on` can be. Never `from` itself, which it can't need: two
/// outputs of one name (nix and nix) are the other one.
pub fn needed_by(l: &Loaded, from: u32) -> Vec<bool> {
    let s = &l.snapshot;
    let mut needed = vec![false; s.len()];
    crate::graph::Marks::new(s.len()).reach(&s.refs, &[from], |v| needed[v as usize] = true);
    needed[from as usize] = false;
    needed
}

/// `among`: only these paths can be what a name means.
fn resolve_among(l: &Loaded, query: &str, among: Option<&[bool]>) -> Resolved {
    let s = &l.snapshot;
    let may = |v: u32| among.is_none_or(|a| a[v as usize]);
    // A path means what it says: there's nothing else it could be.
    let at = |path| Resolved::Found {
        path,
        whole: None,
        others: None,
    };
    if let Some(id) = s.lookup(query) {
        return at(id);
    }
    if let Ok(real) = std::fs::canonicalize(query)
        && let Some(id) = s.lookup(&real.to_string_lossy())
    {
        return at(id);
    }
    // A name: what else it matches, live first, then biggest.
    let order = |v: &mut Vec<u32>| {
        v.sort_by_key(|&h| {
            (
                l.analysis.mask[h as usize] == 0,
                std::cmp::Reverse(s.nar_size[h as usize]),
            )
        })
    };
    let others_of = |path: u32, all: &[u32]| {
        let mut others: Vec<u32> = all.iter().copied().filter(|&h| h != path).collect();
        order(&mut others);
        others
    };
    let found = |path: u32, all: &[u32]| Resolved::Found {
        path,
        whole: None,
        others: Some(others_of(path, all)),
    };
    // Every path of that name, or of that name and a version.
    let mut exact = Vec::new();
    let mut versioned = Vec::new();
    let versioned_as = |name: &str| {
        name.strip_prefix(query)
            .and_then(|r| r.strip_prefix('-'))
            .is_some_and(|rest| rest.starts_with(|c: char| c.is_ascii_digit()))
    };
    for id in 0..s.len() as u32 {
        // A path nix-trek names anew is found by the name Nix gives it too.
        let real = s
            .renamed(id)
            .then(|| crate::store::name_of(s.base_name(id)));
        let names = || std::iter::once(s.display_name(id)).chain(real);
        if !may(id) {
            continue;
        }
        if names().any(|n| n == query) {
            exact.push(id);
        } else if names().any(versioned_as) {
            versioned.push(id);
        }
    }
    let all: Vec<u32> = exact.iter().chain(&versioned).copied().collect();
    // What is installed by that name is what people mean, rather than one of
    // its manuals, or something of the same name deep in the store.
    let here: std::collections::BTreeSet<u32> = crate::installed::places(l, None)
        .iter()
        .flat_map(|p| &p.items)
        .filter(|i| i.name == query)
        .filter_map(|i| i.path)
        .filter(|&p| may(p))
        .collect();
    if here.len() == 1
        && let Some(&path) = here.first()
    {
        let whole = whole_package(l, path).filter(|&w| may(w));
        let mut also = all.clone();
        also.extend(whole.filter(|w| !all.contains(w)));
        return Resolved::Found {
            path,
            whole,
            others: Some(others_of(path, &also)),
        };
    }
    let mut hits = if exact.is_empty() { versioned } else { exact };
    // Derivations are rarely what people mean.
    if hits.iter().any(|&h| !s.is_derivation(h)) {
        hits.retain(|&h| !s.is_derivation(h));
    }
    // Nor are its manuals and the like, beside the thing itself.
    let itself = |h: &u32| {
        let name = s.display_name(*h);
        let (n, version) = crate::history::package(name);
        let whole = version.is_empty() || name == format!("{n}-{version}");
        whole && !name.ends_with("-completions")
    };
    if hits.iter().any(itself) {
        hits.retain(itself);
    }
    match hits.len() {
        0 => Resolved::NotFound,
        1 => found(hits[0], &all),
        _ => {
            let live: Vec<u32> = hits
                .iter()
                .copied()
                .filter(|&h| l.analysis.mask[h as usize] != 0)
                .collect();
            if live.len() == 1 {
                return found(live[0], &all);
            }
            order(&mut hits);
            Resolved::Ambiguous(hits)
        }
    }
}

/// How what was asked about was found: for the documents of `why`,
/// `impact`, `needs` and `closure`.
#[derive(Debug, Default, Clone, Serialize)]
pub struct Resolution {
    /// The name asked about, when it was a name and not a path; `null` for
    /// a path, or a link into the store.
    pub resolved_from: Option<String>,
    /// What else that name matches, live first, then biggest; empty for a
    /// path.
    pub alternatives: Vec<PathRef>,
}

impl Resolution {
    /// For a query `resolve` found, with what else it could have meant.
    pub fn of(l: &Loaded, query: &str, others: Option<&[u32]>) -> Self {
        Resolution {
            resolved_from: others.map(|_| query.to_string()),
            alternatives: others
                .unwrap_or_default()
                .iter()
                .map(|&v| path_ref(l, v))
                .collect(),
        }
    }
}

/// When `id` is one of a package's outputs other than the package itself
/// (`glibc-2.40-224-bin`, which is what's installed by the name `glibc`):
/// the package itself, if it's in the store too.
fn whole_package(l: &Loaded, id: u32) -> Option<u32> {
    let s = &l.snapshot;
    let name = s.display_name(id);
    let (n, version) = crate::history::package(name);
    let whole = format!("{n}-{version}");
    if version.is_empty() || name == whole || s.is_derivation(id) {
        return None;
    }
    (0..s.len() as u32).find(|&p| s.display_name(p) == whole)
}

// --- shared -----------------------------------------------------------------

/// Generation numbers as runs: [1,2,3,5] → "1–3, 5".
pub(crate) fn runs(mut gens: Vec<u32>) -> String {
    gens.sort_unstable();
    gens.dedup();
    let mut out: Vec<String> = Vec::new();
    let mut i = 0;
    while i < gens.len() {
        let mut j = i;
        while j + 1 < gens.len() && gens[j + 1] == gens[j] + 1 {
            j += 1;
        }
        out.push(match j - i {
            0 => gens[i].to_string(),
            1 => format!("{}, {}", gens[i], gens[j]),
            _ => format!("{}–{}", gens[i], gens[j]),
        });
        i = j + 1;
    }
    out.join(", ")
}

/// "dev shell": one root of a kind.
pub fn singular(c: Category) -> &'static str {
    match c {
        Category::SystemGenerations => "system generation",
        Category::ProfileGenerations => "profile generation",
        Category::Channels => "channels",
        Category::BuildResults => "build result",
        Category::DevShells => "dev shell",
        Category::RunningPrograms => "running program",
        Category::Other => "other root",
    }
}

/// A set of holders in a few words: "system 1–6 + your profile 5 + dev
/// shell + 2 build results". Short, so lists cut late and differently.
pub fn describe_set(l: &Loaded, holders: &[usize]) -> String {
    describe_set_parts(l, holders).join(" + ")
}

/// `describe_set`'s items, for a list that may be cut at a whole one.
pub fn describe_set_parts(l: &Loaded, holders: &[usize]) -> Vec<String> {
    set_parts(l, holders, true)
}

/// With `numbers`, which generations ("system 1–6"); without, only whose
/// ("system"), for a list too narrow for them.
fn set_parts(l: &Loaded, holders: &[usize], numbers: bool) -> Vec<String> {
    // By profile: two of the same name are still two.
    let mut gens: Vec<(String, String, Vec<u32>)> = Vec::new();
    let mut others: Vec<(Category, Vec<usize>)> = Vec::new();
    for &h in holders {
        let held = generations_held(l, h);
        for (path, who, n) in &held {
            match gens.iter_mut().find(|(p, _, _)| p == path) {
                Some((_, _, v)) => v.push(*n),
                None => gens.push((path.clone(), who.clone(), vec![*n])),
            }
        }
        if held.is_empty() {
            let c = l.analysis.holders[h].category;
            match others.iter_mut().find(|(x, _)| *x == c) {
                Some((_, v)) => v.push(h),
                None => others.push((c, vec![h])),
            }
        }
    }
    let mut parts: Vec<String> = gens
        .into_iter()
        .map(|(_, who, v)| match numbers {
            true => format!("{who} {}", runs(v)),
            false => who,
        })
        .collect();
    // Other roots by kind and count: their full names are long, and the
    // group's own page lists them.
    for (c, hs) in others {
        parts.push(match hs.len() {
            1 => singular(c).to_string(),
            n => format!("{n} {}", c.label()),
        });
    }
    parts
}

/// A path's name; one that says nothing by itself comes with the package
/// it's part of: "all (tesseract)".
pub fn called(l: &Loaded, p: u32) -> String {
    let s = &l.snapshot;
    let name = s.display_name(p);
    if name.len() > 8 || name.contains('-') {
        return name.to_string();
    }
    let preds = l.analysis.gc_preds.succ(p).iter();
    let mut users = preds.filter(|&&u| u != p && s.refs.succ(u).contains(&p));
    match (users.next(), users.next()) {
        (Some(&u), None) => {
            let (by, _) = crate::history::package(s.display_name(u));
            format!("{name} ({by})")
        }
        _ => name.to_string(),
    }
}

/// "glibc-2.40 + 311 paths": a sharing group by its biggest path.
pub fn group_name(l: &Loaded, g: &crate::sharing::Group) -> String {
    let name = called(l, g.biggest);
    if g.paths > 1 {
        format!(
            "{name} + {}",
            crate::format::plural(g.paths as u64 - 1, "path", "paths")
        )
    } else {
        name
    }
}

/// Who keeps a sharing group: its roots, then the running programs.
pub fn describe_group(l: &Loaded, sh: &crate::sharing::Sharing, g: usize) -> String {
    group_words(l, sh, g, true)
}

/// Who keeps a sharing group, without which generations or how many
/// paths: "system + your profile + running programs", for narrow lists,
/// where the full words would all cut alike.
pub fn describe_group_brief(l: &Loaded, sh: &crate::sharing::Sharing, g: usize) -> String {
    group_words(l, sh, g, false)
}

fn group_words(l: &Loaded, sh: &crate::sharing::Sharing, g: usize, numbers: bool) -> String {
    let mut parts = set_parts(l, &sh.holders(g).to_vec(), numbers);
    let running = sh.running(g).len();
    // Paths they use, not programs: Nix doesn't say which hold what.
    match (running, numbers) {
        (0, _) => {}
        (n, true) => parts.push(format!(
            "running programs ({})",
            crate::format::plural(n as u64, "path", "paths")
        )),
        (_, false) => parts.push("running programs".into()),
    }
    parts.join(" + ")
}

/// A root, briefly, for lists inside other documents.
#[derive(Debug, Serialize)]
pub struct HolderRef {
    pub target: String,
    pub category: Category,
    pub description: String,
}

fn holder_ref(l: &Loaded, h: usize) -> HolderRef {
    HolderRef {
        target: l.snapshot.full_path(l.analysis.holders[h].target),
        category: l.analysis.holders[h].category,
        description: describe_holder(l, h),
    }
}

#[derive(Debug, Serialize)]
pub struct GroupDoc {
    /// Named after its biggest path.
    pub biggest: PathRef,
    pub bytes: u64,
    pub paths: u32,
    /// "system 1–6 + your profile 5 + running programs (3 paths)"
    pub kept_by_summary: String,
    /// The roots that keep all of it, running programs aside. Removing all
    /// of them (and, when `running_programs` is not empty, waiting for those
    /// programs to exit) lets gc delete it.
    pub kept_by: Vec<HolderRef>,
    /// Running programs using it; every path in the group is used by at
    /// least one of them. Empty when no running program uses it.
    pub running_programs: Vec<HolderRef>,
    /// Its roots are of two or more kinds (a generation and a dev shell):
    /// it is in `status`'s shared bucket. False when one kind keeps it all
    /// (several system generations).
    pub shared_by_kinds: bool,
}

/// `nix-trek together`: shared space, grouped by the exact set of roots that
/// keep it.
#[derive(Debug, Serialize)]
pub struct SharedDoc {
    pub schema: u32,
    pub nix_trek_version: &'static str,
    pub generated_at: u64,
    pub provenance: Provenance,
    /// What two or more roots keep, of any kind: more than `status`'s
    /// `shared_bytes`, which counts what two or more kinds of root keep.
    pub kept_together_bytes: u64,
    pub kept_together_paths: u32,
    /// Biggest first.
    pub groups: Vec<GroupDoc>,
    pub limits: Vec<Limit>,
    /// Nix's own command that checks a group, as the text prints it.
    pub commands: Vec<Shown>,
}

pub fn group_doc(l: &Loaded, sh: &crate::sharing::Sharing, i: usize) -> GroupDoc {
    let g = &sh.groups[i];
    GroupDoc {
        biggest: path_ref(l, g.biggest),
        bytes: g.bytes,
        paths: g.paths,
        kept_by_summary: describe_group(l, sh, i),
        kept_by: sh.holders(i).iter().map(|h| holder_ref(l, h)).collect(),
        running_programs: sh.running(i).iter().map(|h| holder_ref(l, h)).collect(),
        shared_by_kinds: shared_by_kinds(l, g),
    }
}

/// What a sharing group's page says first: how many roots keep it, and
/// when it goes. `roots` and `running` count `Sharing::holders` and
/// `Sharing::running`.
pub fn group_heading(roots: usize, running: usize) -> String {
    use crate::format::plural;
    let exit = if running > 0 {
        ", and programs exit"
    } else {
        ""
    };
    match roots {
        0 => "used by running programs only: it goes when they exit".into(),
        1 => format!("kept by 1 root: it goes when that root does{exit}"),
        n => format!(
            "kept by {}: it goes when they all do{exit}",
            plural(n as u64, "root", "roots")
        ),
    }
}

/// Whether a sharing group's roots are of two or more kinds, so it counts
/// in `status`'s shared bucket. Every path in a group has the same roots.
pub fn shared_by_kinds(l: &Loaded, g: &crate::sharing::Group) -> bool {
    l.analysis.mask[g.biggest as usize].count_ones() > 1
}

/// A sharing group's state in a word, for wherever colour can't say it:
/// "shared" when two or more kinds of root keep it (as `status` counts
/// shared), else "kept".
pub fn group_state(l: &Loaded, g: &crate::sharing::Group) -> &'static str {
    match shared_by_kinds(l, g) {
        true => "shared",
        false => "kept",
    }
}

/// What `together`'s states mean, in words alone: said under the list.
pub const GROUP_STATES: &str =
    "kept: one kind of root keeps it; shared: several kinds, as status counts shared.";

pub fn shared_doc(l: &Loaded, s: &crate::sharing::Sharing) -> SharedDoc {
    SharedDoc {
        schema: SCHEMA,
        nix_trek_version: VERSION,
        generated_at: now(),
        provenance: provenance(l),
        kept_together_bytes: s.shared_bytes,
        kept_together_paths: s.shared_paths,
        groups: (0..s.groups.len()).map(|g| group_doc(l, s, g)).collect(),
        limits: limits(l),
        commands: together_commands(),
    }
}

/// The Nix commands `roots` shows, in its JSON and its text alike.
pub fn roots_commands() -> Vec<Shown> {
    vec![commands::roots()]
}

/// The Nix commands `together` shows, in its JSON and its text alike.
pub fn together_commands() -> Vec<Shown> {
    vec![commands::shared_groups()]
}

#[cfg(test)]
mod shared_tests {
    use super::*;

    /// Impact's caveat names the machine's own config, or the profile
    /// where there's none: no NixOS words on a plain Mac.
    #[test]
    fn the_estimate_is_worded_for_the_machine() {
        use crate::system::Machine;
        let note = estimate_note(Machine::NixOs);
        assert!(note.ends_with("removing it from your NixOS config and rebuilding can differ"));
        let note = estimate_note(Machine::NixDarwin);
        assert!(
            note.contains("your nix-darwin config and rebuilding"),
            "{note}"
        );
        let note = estimate_note(Machine::Other);
        assert!(
            note.ends_with("removing it from your profile can differ"),
            "{note}"
        );
        let mut l = crate::fixture::loaded();
        (l.system.nixos, l.system.os, l.system.current_system) = (false, "macos".into(), None);
        let id = l.snapshot.lookup(&l.snapshot.full_path(0)).unwrap();
        assert_eq!(impact_doc(&l, id).estimate_note, note);
    }

    #[test]
    fn the_why_page_is_laid_out_by_the_engine() {
        let doc = |l: &Loaded, name: &str| {
            let s = &l.snapshot;
            let p = (0..s.len() as u32).find(|&v| s.display_name(v) == name);
            why_doc(l, &mut Explorer::new(s), p.unwrap(), &[])
        };
        // Only the generation at it keeps it.
        let d = doc(&crate::fixture::with_old_generation(), "python3-3.13.12");
        assert_eq!(d.itself_heading.as_deref(), Some("it is a root itself"));
        assert_eq!(d.no_other_root.as_deref(), Some("no other root needs it"));
        assert!(d.others.is_empty() && d.others_heading.is_none());
        // A result at it, and the generations that need it too.
        let d = doc(
            &crate::fixture::with_firefox_kept_by_a_result(),
            "firefox-146.0",
        );
        assert_eq!(d.itself_heading.as_deref(), Some("it is a root itself"));
        assert_eq!(d.no_other_root, None);
        let head = d.others_heading.as_deref().unwrap();
        assert!(head.starts_with("also needed by "), "{head}");
        let direct = d.held_directly_by.as_ref().unwrap();
        assert_eq!(d.others.len() + 1, d.kept_by.len());
        assert!(
            d.others
                .iter()
                .all(|&i| d.kept_by[i].target != direct.target)
        );
        // A running program uses it, but the roots keep it anyway: they
        // come first, the program last.
        let d = doc(&crate::fixture::loaded(), "glibc-2.40");
        assert_eq!(d.itself_heading, None);
        let head = d.others_heading.as_deref().unwrap();
        assert!(head.starts_with("kept alive by "), "{head}");
        assert_eq!(
            d.running_heading.as_deref(),
            Some("a running program is using it too")
        );
    }

    #[test]
    fn a_groups_heading_agrees_with_how_many_roots_keep_it() {
        assert_eq!(
            group_heading(1, 2),
            "kept by 1 root: it goes when that root does, and programs exit"
        );
        assert_eq!(
            group_heading(3, 0),
            "kept by 3 roots: it goes when they all do"
        );
        assert_eq!(
            group_heading(2, 1),
            "kept by 2 roots: it goes when they all do, and programs exit"
        );
        assert_eq!(
            group_heading(0, 2),
            "used by running programs only: it goes when they exit"
        );
    }

    #[test]
    fn a_cleanup_says_how_to_remove_a_profile_it_wont_empty() {
        let l = crate::fixture::with_a_profile_of_its_own();
        let (_, doc) = cleanup_doc(&l, None, false);
        let by_hand = |end: &str| {
            let pr = doc.profiles.iter().find(|p| p.profile.ends_with(end));
            pr.and_then(|p| p.remove_by_hand.as_ref()?.command.clone())
        };
        let bench = by_hand("bench").expect("bench is in the document");
        assert!(bench.ends_with("/bench-2-link"), "{bench}");
        assert!(!bench.contains('*'), "{bench}");
        // Never the default profile, nor the system.
        let rest = doc
            .profiles
            .iter()
            .filter(|p| !p.profile.ends_with("bench"));
        assert!(rest.clone().all(|p| p.remove_by_hand.is_none()));
        let v = serde_json::to_value(&doc).unwrap();
        assert!(v.to_string().contains("remove_by_hand"));
    }

    #[test]
    fn a_plain_cleanup_takes_only_the_garbage() {
        // A project of yours: a real link, as nix-trek looks before it may go.
        let Some(dir) = crate::fixture::owned_scratch("doc") else {
            return;
        };
        let link = dir.join("result").to_string_lossy().into_owned();
        let python = format!("/nix/store/{}-python3-3.13.12", "d".repeat(32));
        std::os::unix::fs::symlink(&python, &link).unwrap();
        let l = crate::fixture::with_root_at(&link);
        let ticked = |doc: &CleanupDoc| {
            let generations = doc.generations.iter().filter(|g| g.selected).count();
            let projects = doc.projects.iter().filter(|p| p.selected).count();
            (generations, projects)
        };
        let (plan, doc) = cleanup_doc(&l, None, false);
        assert_eq!(ticked(&doc), (0, 0));
        assert_eq!(doc.projects.len(), 1);
        assert_eq!(plan.bytes, l.analysis.garbage_bytes);
        let with_old = crate::fixture::with_old_generation();
        assert_eq!(ticked(&cleanup_doc(&with_old, None, false).1), (0, 0));
        assert_eq!(ticked(&cleanup_doc(&with_old, Some(0), false).1), (1, 0));
        // Projects only when asked.
        let (plan, doc) = cleanup_doc(&l, None, true);
        assert_eq!(ticked(&doc), (0, 1));
        assert_eq!(plan.links, 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn why_depends_is_offered_only_from_where_references_reach_the_path() {
        let l = crate::fixture::with_a_recipe();
        let mut e = Explorer::new(&l.snapshot);
        let why = |e: &mut Explorer, c: char, n: &str| {
            let p = l
                .snapshot
                .lookup(&format!("{}-{n}", c.to_string().repeat(32)))
                .unwrap();
            let doc = why_doc(&l, e, p, &[]);
            doc.commands
                .iter()
                .filter_map(|c| c.command.clone())
                .find(|c| c.contains("why-depends"))
        };
        let patch = why(&mut e, 'z', "hello-fix.patch").unwrap();
        assert!(
            patch.contains(&format!("{}-hello-2.12.drv ", "y".repeat(32))),
            "{patch}"
        );
        // Kept only as a recipe: no reference leads to it.
        assert_eq!(why(&mut e, 'y', "hello-2.12.drv"), None);
        let data = why(&mut e, 'v', "hello-data").unwrap();
        assert!(
            data.contains(&format!("{}-hello-2.12 ", "h".repeat(32))),
            "{data}"
        );
    }

    #[test]
    fn why_from_a_path_starts_its_routes_there() {
        let l = crate::fixture::with_a_recipe();
        let s = &l.snapshot;
        let mut e = Explorer::new(s);
        let at = |c: char, n: &str| s.lookup(&format!("{}-{n}", c.to_string().repeat(32)));
        let (hello, patch) = (at('h', "hello-2.12").unwrap(), at('q', "hello-doc.patch"));
        let patch = patch.expect("the fixture has hello-doc.patch");
        let d = why_from_doc(&l, &mut e, (hello, Resolution::default()), patch, &[]).unwrap();
        let from = d.from.as_ref().unwrap();
        assert_eq!(from.path.path, s.full_path(hello));
        assert_eq!(d.path, s.full_path(patch));
        let names: Vec<&str> = d.shortest_route.iter().map(|r| r.name.as_str()).collect();
        assert_eq!(
            names,
            ["hello-2.12", "hello-share", "hello-data", "hello-doc.patch"]
        );
        // No root starts it, and the one command is Nix's same question.
        assert!(d.route_from.is_none());
        let commands: Vec<String> = d
            .commands
            .iter()
            .filter_map(|c| c.command.clone())
            .collect();
        let nix = format!("why-depends {} {}", s.full_path(hello), s.full_path(patch));
        assert!(
            matches!(&commands[..], [c] if c.ends_with(&nix)),
            "{commands:?}"
        );
        // What keeps it is still the path's own.
        assert_eq!(
            d.kept_by.len(),
            why_doc(&l, &mut e, patch, &[]).kept_by.len()
        );
        // Every route: counted from the path asked from, and said so.
        let d = d.with_all_routes(&l);
        let a = d.all_routes.as_ref().unwrap();
        assert!(a.heading.contains("from hello-2.12"), "{}", a.heading);
        // gc keeps the fix patch for hello's recipe; hello doesn't need it.
        let fix = at('z', "hello-fix.patch").unwrap();
        assert!(why_from_doc(&l, &mut e, (hello, Resolution::default()), fix, &[]).is_err());
        let v = serde_json::to_value(why_doc(&l, &mut e, patch, &[])).unwrap();
        assert!(v["from"].is_null(), "{v}");
    }

    /// After --depends-on, a name means what the path asked from needs:
    /// of two versions, the one it uses; one it doesn't have is found
    /// anywhere, so the answer can say it isn't needed.
    #[test]
    fn a_name_after_depends_on_means_what_the_start_needs() {
        let l = crate::fixture::with_two_versions_of_a_library();
        let s = &l.snapshot;
        let id = |n: &str| {
            (0..s.len() as u32)
                .find(|&v| s.display_name(v) == n)
                .unwrap()
        };
        let (curl, wget) = (id("curl-8.20.0"), id("wget-1.25.0"));
        assert!(matches!(resolve(&l, "openssl"), Resolved::Ambiguous(v) if v.len() == 2));
        let found = |from: u32| match resolve_needed_by(&l, "openssl", from) {
            Resolved::Found { path, .. } => s.display_name(path).to_string(),
            _ => "not found".into(),
        };
        assert_eq!(found(curl), "openssl-3.0.15");
        assert_eq!(found(wget), "openssl-3.4.1");
        // Of two of one name, the one the other needs, never itself.
        let nix_at = |c: char| s.lookup(&format!("{}-nix-2.35.4", c.to_string().repeat(32)));
        let (nix, other) = (nix_at('c').unwrap(), nix_at('e').unwrap());
        let named = resolve_needed_by(&l, "nix-2.35.4", nix);
        assert!(matches!(named, Resolved::Found { path, .. } if path == other));
        // curl doesn't have wget at all: it's found where it is.
        let wget_named = resolve_needed_by(&l, "wget", curl);
        assert!(matches!(wget_named, Resolved::Found { path, .. } if path == wget));
    }

    /// Why a route can't be shown, decided once for every face, with what
    /// to ask instead: the question turned when it's the other way round.
    #[test]
    fn no_route_says_which_way_it_goes() {
        let l = crate::fixture::with_a_recipe();
        let s = &l.snapshot;
        let mut e = Explorer::new(s);
        let at = |c: char, n: &str| {
            s.lookup(&format!("{}-{n}", c.to_string().repeat(32)))
                .unwrap()
        };
        let (hello, data, fix) = (
            at('h', "hello-2.12"),
            at('v', "hello-data"),
            at('z', "hello-fix.patch"),
        );
        let no = |from, to| {
            let mut e = Explorer::new(s);
            why_from_doc(&l, &mut e, (from, Resolution::default()), to, &[]).unwrap_err()
        };
        assert_eq!(no(hello, hello), NoRoute::SamePath);
        assert_eq!(no(hello, hello).kind(), "usage");
        let back = no(data, hello);
        assert_eq!(back, NoRoute::NotNeeded { other_way: true });
        assert_eq!(back.kind(), "not_a_dependency");
        assert_eq!(
            back.message(&l, data, hello),
            format!(
                "hello-data doesn't depend on hello-2.12: nothing it needs, at any depth, is \
                 hello-2.12. It's the other way round, hello-2.12 depends on hello-data: \
                 nix-trek why {} --depends-on {}",
                s.full_path(hello),
                s.full_path(data)
            )
        );
        let neither = no(hello, fix);
        assert_eq!(neither, NoRoute::NotNeeded { other_way: false });
        let said = neither.message(&l, hello, fix);
        assert!(
            said.ends_with(&format!("nix-trek why {}", s.full_path(fix))),
            "{said}"
        );
        // How the start was found goes into the document.
        let asked = Resolution {
            resolved_from: Some("hello".into()),
            alternatives: vec![],
        };
        let d = why_from_doc(&l, &mut e, (hello, asked), data, &[]).unwrap();
        assert_eq!(
            d.from.unwrap().resolution.resolved_from.as_deref(),
            Some("hello")
        );
    }

    /// A generation is called as the app's mark calls it, in every face;
    /// two at one path by both numbers; a `result` at a path isn't its name.
    #[test]
    fn a_routes_start_is_called_as_the_mark_calls_it() {
        let name = |l: &Loaded, n: &str| {
            let s = &l.snapshot;
            let v = (0..s.len() as u32)
                .find(|&v| s.display_name(v) == n)
                .unwrap();
            start_called(l, v)
        };
        let l = crate::fixture::loaded();
        assert_eq!(name(&l, "nixos-system-2"), "system 2");
        assert_eq!(name(&l, "glibc-2.40"), "glibc-2.40");
        let twins = crate::fixture::with_twins();
        let both = name(&twins, "nixos-system-1");
        assert!(
            both.starts_with("system 0") && both.ends_with('1'),
            "{both}"
        );
        let result = crate::fixture::with_firefox_kept_by_a_result();
        assert_eq!(name(&result, "firefox-146.0"), "firefox-146.0");
        // In the document, its answer and its every-route heading.
        let s = &l.snapshot;
        let id = |n: &str| {
            (0..s.len() as u32)
                .find(|&v| s.display_name(v) == n)
                .unwrap()
        };
        let mut e = Explorer::new(s);
        let asked = (id("nixos-system-2"), Resolution::default());
        let d = why_from_doc(&l, &mut e, asked, id("glibc-2.40"), &[]).unwrap();
        assert_eq!(d.from.as_ref().unwrap().called, "system 2");
        assert_eq!(d.through.as_deref(), Some("system 2 refers to it directly"));
        let d = d.with_all_routes(&l);
        let a = d.all_routes.unwrap();
        assert!(a.heading.contains("from system 2"), "{}", a.heading);
        // And where there's no route, the message calls it so too.
        let no = NoRoute::NotNeeded { other_way: false };
        let said = no.message(&l, id("nixos-system-2"), id("ripgrep-14.1.1"));
        assert!(
            said.starts_with("system 2 doesn't depend on ripgrep-14.1.1"),
            "{said}"
        );
    }

    #[test]
    fn a_route_is_said_by_the_step_that_refers_to_it() {
        assert_eq!(through(&["git", "python3"]), "git refers to it directly");
        assert_eq!(
            through(&["system 7", "systemd", "libssh2", "openssl"]),
            "system 7 needs it through libssh2"
        );
        let l = crate::fixture::with_a_recipe();
        let s = &l.snapshot;
        let at = |c: char, n: &str| {
            s.lookup(&format!("{}-{n}", c.to_string().repeat(32)))
                .unwrap()
        };
        let mut e = Explorer::new(s);
        let asked = (at('h', "hello-2.12"), Resolution::default());
        let d = why_from_doc(&l, &mut e, asked, at('q', "hello-doc.patch"), &[]).unwrap();
        assert_eq!(
            d.through.as_deref(),
            Some("hello-2.12 needs it through hello-data")
        );
        assert_eq!(
            why_doc(&l, &mut e, at('q', "hello-doc.patch"), &[]).through,
            None
        );
    }

    #[test]
    fn every_bucket_says_what_frees_it() {
        let st = status(&crate::fixture::loaded());
        for b in &st.breakdown {
            assert!(!b.freed_by.is_empty(), "{}", b.label);
        }
        assert!(freed_by("only", Some(Category::RunningPrograms)).contains("a reboot"));
        assert_eq!(freed_by("garbage", None), "a cleanup");
        let v = serde_json::to_value(&st).unwrap();
        assert!(v["breakdown"][0]["freed_by"].is_string());
    }

    #[test]
    fn generations_read_as_runs() {
        assert_eq!(runs(vec![3, 1, 2, 5, 7, 8]), "1–3, 5, 7, 8");
        assert_eq!(runs(vec![4]), "4");
    }

    #[test]
    fn after_nixos_rebuild_boot_only_one_runs() {
        let l = crate::fixture::after_boot();
        let said: Vec<String> = (0..l.analysis.holders.len())
            .map(|i| describe_holder(&l, i))
            .collect();
        for want in [
            "system, generation 3 (starts next)",
            "system, generation 2 (running)",
            "system, generation 1 (booted)",
        ] {
            assert!(said.iter().any(|s| s == want), "{want}: {said:?}");
        }
        assert!(
            !said.iter().any(|s| s.contains("current system")),
            "{said:?}"
        );
        let g = status(&l).system_generation.unwrap();
        assert_eq!(
            (g.current, g.booted, g.profile),
            (Some(2), Some(1), Some(3))
        );
    }

    #[test]
    fn the_running_generation_of_two_alike_is_the_newer() {
        // Undoing a change and switching again makes a twin of an old one.
        let mut l = crate::fixture::loaded();
        let twin = crate::roots::classify(
            "/nix/var/nix/profiles/system-3-link",
            l.roots[1].target.clone(),
            &l.ctx,
        );
        l.roots.push(twin);
        let g = status(&l).system_generation.unwrap();
        assert_eq!(g.current, Some(3));
    }

    #[test]
    fn identical_generations_are_all_named() {
        let mut l = crate::fixture::loaded();
        // Generation 4 of the system is the same as generation 2.
        let twin = l
            .roots
            .iter()
            .find(|r| r.link.ends_with("system-2-link"))
            .unwrap()
            .clone();
        let mut four = twin;
        four.link = four.link.replace("-2-", "-4-");
        four.kind = crate::roots::RootKind::SystemGeneration { generation: 4 };
        l.roots.push(four);
        let l = Loaded::from_parts(l.snapshot, l.roots, l.system);
        let i = (0..l.analysis.holders.len())
            .find(|&i| describe_holder(&l, i).contains("current system"))
            .unwrap();
        assert_eq!(
            describe_holder(&l, i),
            "system, generations 2, 4 (current system)"
        );
        assert_eq!(describe_set(&l, &[i]), "system 2, 4");
    }

    #[test]
    fn two_profiles_of_one_name_are_two() {
        let l = crate::fixture::with_two_profiles();
        let all: Vec<usize> = (0..l.analysis.holders.len()).collect();
        let s = describe_set(&l, &all);
        assert_eq!(s.matches("your profile 3").count(), 2, "{s}");
    }

    #[test]
    fn fixture_groups_are_named_by_who_shares_them() {
        let l = crate::fixture::loaded();
        let s = crate::sharing::sharing(&l.snapshot, &l.analysis);
        let names: Vec<String> = (0..s.groups.len())
            .map(|g| describe_group(&l, &s, g))
            .collect();
        assert!(names.iter().any(|n| n.contains("system 1, 2")), "{names:?}");
    }
}

// --- find -----------------------------------------------------------------------

/// A store path `find` found, and what keeps it.
#[derive(Debug, Serialize)]
pub struct FoundPath {
    #[serde(flatten)]
    pub path: PathRef,
    /// The kinds of root that keep it, as in `paths`: empty for garbage;
    /// `null` when the roots couldn't be read.
    pub kept_by: Option<Vec<Category>>,
}

#[derive(Debug, Serialize)]
pub struct FindDoc {
    pub schema: u32,
    pub nix_trek_version: &'static str,
    pub generated_at: u64,
    pub query: String,
    /// Store paths whose name matches, and how many in all.
    pub store: Vec<FoundPath>,
    pub store_total: usize,
    /// The list of nixpkgs that was searched; `null`: none is downloaded.
    pub list: Option<FindList>,
    pub packages: Vec<FindPackage>,
    pub packages_total: usize,
}

#[derive(Debug, Serialize)]
pub struct FindList {
    pub channel: String,
    /// When it was last known to be the latest (Unix seconds).
    pub checked_at: u64,
    pub packages: usize,
    /// Whether it knows packages' commands.
    pub knows_commands: bool,
    /// Not known to be the latest for a week or more: `find --update`
    /// gets a newer one.
    pub stale: bool,
}

#[derive(Debug, Serialize)]
pub struct FindPackage {
    pub attr: String,
    pub name: String,
    pub version: String,
    pub description: String,
    /// The command that matched, if that's why it is here.
    pub command: Option<String>,
    pub commands: Vec<String>,
    /// This very version is in the store and something keeps it; `null`
    /// when the roots can't be read, so there is no telling.
    pub here: Option<bool>,
    /// The kinds of root that keep this version: one, or shared by more;
    /// empty when it isn't here, `null` as `here` is.
    pub kept_by: Option<Vec<Category>>,
    pub unfree: bool,
    pub broken: bool,
    pub insecure: bool,
    /// Made for other kinds of machine.
    pub unsupported: bool,
    pub install: Vec<FindInstall>,
    /// The flags above, said for people (the JSON has the flags).
    #[serde(skip)]
    pub warnings: Vec<crate::nixpkgs::Warning>,
}

#[derive(Debug, Serialize)]
pub struct FindInstall {
    pub kind: crate::commands::WayKind,
    pub how: String,
    pub command: String,
}

/// The kept packages' versions, by name, each with the kinds of root that
/// keep it (as `analysis.mask`: every build of that version together).
pub type Have = std::collections::HashMap<String, std::collections::BTreeMap<String, u8>>;

/// The versions of everything here that something keeps, by name. A part
/// of a package that isn't the package (its manual, its libraries, its
/// headers) doesn't count: `ghostty-1.3.1-terminfo` is not the terminal.
pub fn have(l: &Loaded) -> Have {
    let mut out = Have::new();
    for p in 0..l.snapshot.len() as u32 {
        let base = l.snapshot.display_name(p);
        let file = [
            ".drv", ".patch", ".gz", ".xz", ".bz2", ".zip", ".tgz", ".zst",
        ];
        if l.analysis.mask[p as usize] == 0 || file.iter().any(|e| base.ends_with(e)) {
            continue;
        }
        let (name, version) = crate::history::package(base);
        if name.ends_with(" terminfo") {
            continue;
        }
        // What follows `name-version`: `-bin`, `-man`, or nothing.
        let output = match version.is_empty() {
            true => "",
            false => base.get(name.len() + 1 + version.len()..).unwrap_or(""),
        };
        if crate::history::PARTS.contains(&output.trim_start_matches('-')) {
            continue;
        }
        *out.entry(name).or_default().entry(version).or_default() |= l.analysis.mask[p as usize];
    }
    out
}

/// The versions here of a package of nixpkgs, by its name. A Python
/// library's store name starts with its Python (`python3.14-numpy`), which
/// the list leaves out of some (`numpy`, in python314Packages): that is
/// added from the set it's in, so python313's copy doesn't count for 3.14.
pub fn kept<'a>(
    have: &'a Have,
    p: &crate::nixpkgs::Package,
) -> Option<&'a std::collections::BTreeMap<String, u8>> {
    let parts = crate::nixpkgs::attr_parts(p.attr);
    let minor = parts
        .first()
        .filter(|_| parts.len() > 1)
        .and_then(|set| set.strip_prefix("python3")?.strip_suffix("Packages"))
        .filter(|m| !m.is_empty() && m.bytes().all(|b| b.is_ascii_digit()));
    match minor {
        Some(m) if !p.name.starts_with("python3.") => have.get(&format!("python3.{m}-{}", p.name)),
        _ => have.get(p.name),
    }
}

/// Whether this very package and version is here.
pub fn is_here(have: &Have, p: &crate::nixpkgs::Package) -> bool {
    here_mask(have, p).is_some()
}

/// The kinds of root that keep this very package and version, as a mask
/// (more than one: shared); `None` when it isn't here.
pub fn here_mask(have: &Have, p: &crate::nixpkgs::Package) -> Option<u8> {
    kept(have, p)?.get(p.version).copied()
}

pub fn find_doc(l: &Loaded, list: Option<&crate::nixpkgs::Packages>, query: &str) -> FindDoc {
    use crate::nixpkgs::Why;
    let (store, store_total) = crate::explore::search(&l.snapshot, &l.analysis, query, 50);
    let (hits, packages_total) = list.map(|n| n.search(query, 50)).unwrap_or_default();
    let have = have(l);
    let packages = hits.iter().filter_map(|h| {
        let p = list?.get(h.index);
        let command = match &h.why {
            Why::Command(c) => Some(c.clone()),
            _ => None,
        };
        Some(FindPackage {
            attr: p.attr.into(),
            name: p.name.into(),
            version: p.version.into(),
            description: p.about.into(),
            commands: p.commands().map(String::from).collect(),
            here: l.roots_error.is_none().then(|| is_here(&have, &p)),
            kept_by: l
                .roots_error
                .is_none()
                .then(|| Category::from_bits(here_mask(&have, &p).unwrap_or(0)).collect()),
            unfree: p.unfree(),
            broken: p.broken(),
            insecure: p.insecure(),
            unsupported: p.elsewhere(),
            warnings: p.warnings(),
            install: crate::commands::ways(&l.system, &p, command.as_deref(), None)
                .into_iter()
                .filter_map(|w| {
                    Some(FindInstall {
                        kind: w.kind,
                        how: w.group.into(),
                        command: w.shown.command?,
                    })
                })
                .collect(),
            command,
        })
    });
    FindDoc {
        schema: SCHEMA,
        nix_trek_version: VERSION,
        generated_at: now(),
        query: query.into(),
        store: store
            .into_iter()
            .map(|v| FoundPath {
                path: path_ref(l, v),
                kept_by: l
                    .roots_error
                    .is_none()
                    .then(|| Category::from_bits(l.analysis.mask[v as usize]).collect()),
            })
            .collect(),
        store_total,
        packages: packages.collect(),
        packages_total,
        list: list.map(find_list),
    }
}

/// `find --update` with nothing to look for: only the list it got.
pub fn list_doc(list: &crate::nixpkgs::Packages) -> FindDoc {
    FindDoc {
        schema: SCHEMA,
        nix_trek_version: VERSION,
        generated_at: now(),
        query: String::new(),
        store: Vec::new(),
        store_total: 0,
        list: Some(find_list(list)),
        packages: Vec::new(),
        packages_total: 0,
    }
}

fn find_list(n: &crate::nixpkgs::Packages) -> FindList {
    FindList {
        channel: n.channel.clone(),
        checked_at: n.checked,
        packages: n.len(),
        knows_commands: n.commands,
        stale: n.stale(),
    }
}

#[cfg(test)]
mod limit_tests {
    use super::*;

    /// Whatever comparing two generations works out reaches `--json`: a
    /// field the engine gains and the document doesn't carry fails here.
    #[test]
    fn compare_json_carries_all_the_engine_says() {
        let l = crate::fixture::loaded();
        let h = crate::history::history(&l);
        let pair = crate::compare::Pair::new(&h[0], 1, 2).unwrap();
        let engine = serde_json::to_value(pair.compare(&l)).unwrap();
        let doc = serde_json::to_value(compare_doc(&l, &pair)).unwrap();
        // Carried under other names: `rebuild` is `pieces` and `identical`.
        // An update's alone, from Nix reading a config: never between two
        // built generations.
        let elsewhere = [
            "rebuild",
            "machine",
            "yours_same",
            "old_version",
            "new_version",
            "broken_already",
            "problems",
            "warnings",
        ];
        let (engine, doc) = (engine.as_object().unwrap(), doc.as_object().unwrap());
        let missing: Vec<&String> = engine
            .keys()
            .filter(|k| !doc.contains_key(*k) && !elsewhere.contains(&k.as_str()))
            .collect();
        assert!(missing.is_empty(), "compare --json lacks {missing:?}");
        // Two paths: the same findings, with paths for sides and no profile.
        let s = &l.snapshot;
        let id = |n: &str| {
            (0..s.len() as u32)
                .find(|&p| s.display_name(p) == n)
                .unwrap()
        };
        let (new, old) = (id("firefox-146.0"), id("firefox-145.0"));
        let paths = serde_json::to_value(compare_paths_doc(&l, new, old)).unwrap();
        let keys =
            |v: &serde_json::Value| v.as_object().unwrap().keys().cloned().collect::<Vec<_>>();
        let mut want = keys(&serde_json::Value::Object(doc.clone()));
        want.retain(|k| k != "profile");
        assert_eq!(keys(&paths), want);
        assert_eq!(paths["old"]["name"], "firefox-145.0");
        assert!(
            paths["new"]["path"]
                .as_str()
                .unwrap()
                .ends_with("-firefox-146.0")
        );
    }

    #[test]
    fn an_optimised_store_says_sizes_overstate_disk_use() {
        let mut l = crate::fixture::loaded();
        let hard_links = |l: &Loaded| {
            limits(l)
                .iter()
                .any(|x| matches!(x, Limit::HardLinks { .. }))
        };
        assert!(!hard_links(&l));
        // `nix store optimise`, without auto-optimise-store.
        l.system.store_optimised = true;
        assert!(hard_links(&l));
    }
}

#[cfg(test)]
mod find_tests {
    use super::*;

    #[test]
    fn what_you_have_is_the_package_not_a_part_of_it() {
        let h = have(&crate::fixture::with_parts());
        // Its manual and terminal description, its libraries: not it.
        assert!(!h.contains_key("ghostty"), "{h:?}");
        assert!(!h.contains_key("gcc"), "{h:?}");
        // Its program is.
        assert!(h["curl"].contains_key("8.20.0"));
    }

    #[test]
    fn a_part_of_a_package_knows_the_package() {
        let l = crate::fixture::with_parts();
        let s = &l.snapshot;
        let at = |n: &str| {
            (0..s.len() as u32)
                .find(|&v| s.display_name(v) == n)
                .unwrap()
        };
        let whole = |n: &str| whole_package(&l, at(n)).map(|w| s.display_name(w));
        assert_eq!(whole("gcc-14.3.0-lib"), Some("gcc-14.3.0"));
        assert_eq!(whole("gcc-14.3.0"), None);
        // Its package isn't here.
        assert_eq!(whole("curl-8.20.0-bin"), None);
    }

    #[test]
    fn a_recipe_the_running_system_was_made_from_is_not_part_of_it() {
        let l = crate::fixture::running_with_its_recipe();
        let s = &l.snapshot;
        let how = |n: &str| {
            let p = (0..s.len() as u32)
                .find(|&v| s.display_name(v) == n)
                .unwrap();
            let i = crate::analysis::impact(s, &l.analysis, p);
            let how = in_use_now(&l, p, &i.held_by);
            // `impact --json` says the same.
            assert_eq!(impact_doc(&l, p).running_system, how, "{n}");
            how
        };
        let doc = |n: &str| {
            let p = (0..s.len() as u32).find(|&v| s.display_name(v) == n);
            serde_json::to_value(impact_doc(&l, p.unwrap())).unwrap()["running_system"].clone()
        };
        assert_eq!(doc("hello-2.12.drv"), "made_from");
        assert_eq!(doc("firefox-145.0"), serde_json::Value::Null);
        assert_eq!(how("hello-2.12"), Some(InUse::Uses));
        assert_eq!(how("glibc-2.40"), Some(InUse::Uses));
        assert_eq!(how("hello-data"), Some(InUse::Uses));
        assert_eq!(how("hello-2.12.drv"), Some(InUse::MadeFrom));
        assert_eq!(how("hello-fix.patch"), Some(InUse::MadeFrom));
        // Kept by an older system only.
        assert_eq!(how("firefox-145.0"), None);
    }

    #[test]
    fn a_renamed_path_is_found_by_its_own_name_too() {
        let mut l = crate::fixture::loaded();
        let rg = l
            .snapshot
            .lookup(&format!("/nix/store/{}-ripgrep-14.1.1", "r".repeat(32)));
        l.snapshot.rename(rg.unwrap(), "nixpkgs-25.11");
        for name in ["nixpkgs-25.11", "ripgrep-14.1.1", "ripgrep"] {
            let Resolved::Found { path, .. } = resolve(&l, name) else {
                panic!("{name} isn't found");
            };
            assert_eq!(Some(path), rg, "{name}");
        }
    }

    #[test]
    fn a_name_that_means_a_side_output_names_the_package() {
        let l = crate::fixture::with_a_side_output();
        let name = |v: Option<u32>| v.map(|v| l.snapshot.display_name(v));
        let Resolved::Found { path, whole, .. } = resolve(&l, "curl") else {
            panic!("curl isn't found");
        };
        assert_eq!(name(Some(path)), Some("curl-8.20.0-bin"));
        assert_eq!(name(whole), Some("curl-8.20.0"));
        // Asked for by its own name, it says nothing more.
        let Resolved::Found { whole, .. } = resolve(&l, "curl-8.20.0-bin") else {
            panic!("curl-8.20.0-bin isn't found");
        };
        assert_eq!(whole, None);
    }

    #[test]
    fn paths_are_the_biggest_first_and_the_garbage_is_gcs() {
        let l = crate::fixture::loaded();
        let all = paths_doc(&l, false, None);
        assert_eq!(all.total_paths, l.snapshot.len());
        assert_eq!(all.total_bytes, l.analysis.total_bytes);
        let sizes: Vec<u64> = all.paths.iter().map(|p| p.size_bytes).collect();
        assert!(sizes.windows(2).all(|w| w[0] >= w[1]));
        let g = paths_doc(&l, true, None);
        assert_eq!(g.total_paths, l.analysis.garbage_paths as usize);
        assert_eq!(g.total_bytes, l.analysis.garbage_bytes);
        assert!(g.paths.iter().all(|p| p.garbage && p.kept_by.is_empty()));
        // --top cuts the list, not the totals.
        let top = paths_doc(&l, false, Some(2));
        assert_eq!(top.paths.len(), 2);
        assert_eq!(
            (top.total_paths, top.total_bytes),
            (all.total_paths, all.total_bytes)
        );
    }

    #[test]
    fn a_name_says_what_else_it_matches() {
        let l = crate::fixture::with_a_side_output();
        let Resolved::Found { path, others, .. } = resolve(&l, "curl") else {
            panic!("curl isn't found");
        };
        let r = Resolution::of(&l, "curl", others.as_deref());
        assert_eq!(r.resolved_from.as_deref(), Some("curl"));
        let names: Vec<&str> = r.alternatives.iter().map(|a| a.name.as_str()).collect();
        assert_eq!(names, ["curl-8.20.0"]);
        // A path is what it says: nothing else.
        let full = l.snapshot.full_path(path);
        let Resolved::Found { others, .. } = resolve(&l, &full) else {
            panic!("{full} isn't found");
        };
        let r = Resolution::of(&l, &full, others.as_deref());
        assert!(r.resolved_from.is_none() && r.alternatives.is_empty());
    }

    /// What's had carries the kinds of root that keep it, so a face can
    /// say kept or shared, and `find --json` names them.
    #[test]
    fn what_is_had_says_what_keeps_it() {
        let l = crate::fixture::with_shared_generations();
        let h = have(&l);
        let p = crate::nixpkgs::Packages::of(&["python3\tpython3\t3.13.12\t\t\t\t"]);
        let mask = here_mask(&h, &p.get(0)).unwrap();
        let path = (0..l.snapshot.len() as u32)
            .find(|&v| l.snapshot.display_name(v) == "python3-3.13.12")
            .unwrap();
        assert_eq!(mask, l.analysis.mask[path as usize]);
        let d = find_doc(&l, Some(&p), "python3");
        let kinds: Vec<Category> = Category::from_bits(mask).collect();
        assert_eq!(d.packages[0].kept_by.as_deref(), Some(kinds.as_slice()));
    }

    #[test]
    fn a_python_library_is_had_by_its_python() {
        let h = have(&crate::fixture::with_parts());
        let l = crate::nixpkgs::Packages::of(&[
            "python314Packages.numpy\tnumpy\t2.5.4\t\t\t\t",
            "python313Packages.numpy\tnumpy\t2.5.4\t\t\t\t",
            "python314Packages.numpy\tpython3.14-numpy\t2.5.4\t\t\t\t",
        ]);
        let here: Vec<bool> = (0..l.len()).map(|i| is_here(&h, &l.get(i))).collect();
        assert_eq!(here, [true, false, true]);
    }
}

// --- preview --------------------------------------------------------------------

#[derive(Debug, Serialize)]
pub struct PreviewDoc {
    pub schema: u32,
    pub nix_trek_version: &'static str,
    pub generated_at: u64,
    #[serde(flatten)]
    pub check: crate::update::Check,
    /// The one that was previewed, by name; `null`: there was nothing to.
    pub previewed: Option<String>,
    pub preview: Option<crate::update::Preview>,
    /// What the preview comes to; `null` with no preview.
    pub outcome: Option<crate::update::Outcome>,
    /// What it would take, when asked for.
    pub cost: Option<crate::cost::Cost>,
    /// Why `cost` is missing although it was asked for: the preview stands.
    pub cost_error: Option<String>,
}

impl PreviewDoc {
    /// `cost`: what working out what it would take came to, when asked
    /// for. The preview is worth having without it.
    pub fn new(
        check: crate::update::Check,
        previewed: Option<String>,
        preview: Option<crate::update::Preview>,
        cost: Option<Result<crate::cost::Cost, String>>,
    ) -> Self {
        let (cost, cost_error) = match cost {
            Some(Ok(c)) => (Some(c), None),
            Some(Err(e)) => (None, Some(e)),
            None => (None, None),
        };
        PreviewDoc {
            schema: SCHEMA,
            nix_trek_version: VERSION,
            generated_at: now(),
            check,
            previewed,
            outcome: preview.as_ref().map(crate::update::Preview::outcome),
            preview,
            cost,
            cost_error,
        }
    }
}

// --- two generations --------------------------------------------------------------

/// `nix-trek compare`: what differs between two generations
/// (`GenerationDoc`), or two store paths (`SideDoc`).
#[derive(Debug, Serialize)]
pub struct CompareDoc<Side = GenerationDoc> {
    pub schema: u32,
    pub nix_trek_version: &'static str,
    pub generated_at: u64,
    /// "system", "your profile": for two generations only.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    pub old: Side,
    pub new: Side,
    /// The very same thing.
    pub identical: bool,
    pub changes: Vec<crate::update::Change>,
    /// Packages that are the same in both.
    pub same: usize,
    /// Services and files in /etc, of a system.
    pub pieces: Vec<crate::rebuild::Piece>,
    pub kernel: Option<(String, String)>,
    /// Packages only rebuilt, at the same version: how many, by name, and
    /// what their new copies take.
    pub rebuilt: usize,
    pub rebuilt_names: Vec<String>,
    pub rebuilt_bytes: u64,
    /// Everything else `nix store diff-closures` lists: what has no
    /// version, and the systems themselves.
    pub more: Vec<crate::update::Change>,
    /// What each of `rebuilt_names` takes before and after.
    pub rebuilt_sizes: Vec<crate::update::Sized>,
    /// What each closure takes in all, and the difference.
    pub closure_bytes_before: Option<u64>,
    pub closure_bytes_after: Option<u64>,
    pub closure_delta_bytes: Option<i64>,
}

#[derive(Debug, Serialize)]
pub struct GenerationDoc {
    pub generation: u32,
    pub path: String,
    /// When it was made (Unix seconds).
    pub created: Option<u64>,
    pub current: bool,
}

/// One of two store paths compared.
#[derive(Debug, Serialize)]
pub struct SideDoc {
    pub path: String,
    pub name: String,
    /// When it came into the store (Unix seconds).
    pub added: Option<u64>,
    pub size_bytes: u64,
}

pub fn compare_doc(l: &Loaded, pair: &crate::compare::Pair) -> CompareDoc {
    let p = pair.compare(l);
    let one = |g: &crate::history::Generation| GenerationDoc {
        generation: g.number,
        path: l.snapshot.full_path(pair.target(l, g)),
        created: g.created,
        current: g.current,
    };
    let mut doc = compared(p, one(pair.old), one(pair.new));
    doc.profile = Some(pair.profile.name.clone());
    doc
}

/// `nix-trek compare <a> <b>`: what differs between two store paths, the
/// one that came into the store first as `old`.
pub fn compare_paths_doc(l: &Loaded, a: u32, b: u32) -> CompareDoc<SideDoc> {
    let s = &l.snapshot;
    let (old, new) = crate::compare::in_order(s, a, b);
    let one = |p: u32| SideDoc {
        path: s.full_path(p),
        name: s.display_name(p).to_string(),
        added: added(s, p),
        size_bytes: s.nar_size[p as usize],
    };
    compared(crate::compare::paths(l, old, new), one(old), one(new))
}

/// When a path came into the store, if that's known.
fn added(s: &crate::store::Snapshot, p: u32) -> Option<u64> {
    Some(s.registration_time[p as usize])
        .filter(|&t| t > 0)
        .map(|t| t as u64)
}

/// A comparison's findings, between two of anything.
fn compared<Side>(p: crate::update::Preview, old: Side, new: Side) -> CompareDoc<Side> {
    let rest = p.rebuild.unwrap_or_default();
    CompareDoc {
        schema: SCHEMA,
        nix_trek_version: VERSION,
        generated_at: now(),
        profile: None,
        old,
        new,
        identical: rest.applied == Some(true),
        changes: p.changes,
        same: p.same,
        pieces: rest.pieces,
        kernel: p.kernel,
        rebuilt: p.rebuilt,
        rebuilt_names: p.rebuilt_names,
        rebuilt_bytes: p.rebuilt_bytes,
        more: p.more,
        rebuilt_sizes: p.rebuilt_sizes,
        closure_bytes_before: p.closure_bytes_before,
        closure_bytes_after: p.closure_bytes_after,
        closure_delta_bytes: p.closure_delta_bytes,
    }
}

// --- your config ----------------------------------------------------------------

/// `nix-trek config`: what each of your files sets.
#[derive(Debug, Serialize)]
pub struct ConfigDoc {
    pub schema: u32,
    pub nix_trek_version: &'static str,
    pub generated_at: u64,
    #[serde(flatten)]
    pub config: crate::config::YourConfig,
    /// What a flake is made from.
    pub flake: Option<crate::inputs::Flake>,
}

// --- paths ----------------------------------------------------------------------

/// `nix-trek paths`: the store's paths, biggest first; or only its garbage.
#[derive(Debug, Serialize)]
pub struct PathsDoc {
    pub schema: u32,
    pub nix_trek_version: &'static str,
    pub generated_at: u64,
    /// Only what nothing keeps (`--garbage`).
    pub garbage_only: bool,
    /// The most it lists (`--top`); `null`: all of them.
    pub top: Option<usize>,
    /// How many there are, and what they take, before `top` cuts the list.
    pub total_paths: usize,
    pub total_bytes: u64,
    /// Biggest first.
    pub paths: Vec<PathDoc>,
}

#[derive(Debug, Serialize)]
pub struct PathDoc {
    pub path: String,
    pub name: String,
    pub size_bytes: u64,
    /// Nothing keeps it: gc would delete it.
    pub garbage: bool,
    /// The kinds of root that keep it; empty for garbage.
    pub kept_by: Vec<Category>,
    /// When it came into the store (Unix seconds), when known.
    pub added: Option<u64>,
}

/// Every path, or only the garbage, biggest first; `top` keeps that many.
pub fn paths_doc(l: &Loaded, garbage_only: bool, top: Option<usize>) -> PathsDoc {
    let s = &l.snapshot;
    let mask = &l.analysis.mask;
    let mut all: Vec<u32> = (0..s.len() as u32)
        .filter(|&v| !garbage_only || mask[v as usize] == 0)
        .collect();
    all.sort_by(|&a, &b| {
        let size = |v: u32| s.nar_size[v as usize];
        (size(b).cmp(&size(a))).then_with(|| s.base_name(a).cmp(s.base_name(b)))
    });
    let total_bytes = all.iter().map(|&v| s.nar_size[v as usize]).sum();
    let total_paths = all.len();
    all.truncate(top.unwrap_or(usize::MAX));
    PathsDoc {
        schema: SCHEMA,
        nix_trek_version: VERSION,
        generated_at: now(),
        garbage_only,
        top,
        total_paths,
        total_bytes,
        paths: all
            .into_iter()
            .map(|v| PathDoc {
                path: s.full_path(v),
                name: s.display_name(v).to_string(),
                size_bytes: s.nar_size[v as usize],
                garbage: mask[v as usize] == 0,
                kept_by: Category::from_bits(mask[v as usize]).collect(),
                added: added(s, v),
            })
            .collect(),
    }
}

// --- cleanup --------------------------------------------------------------------

#[derive(Debug, Serialize)]
pub struct CleanupDoc {
    pub schema: u32,
    pub nix_trek_version: &'static str,
    pub generated_at: u64,
    /// What would leave the store, the selected generations' share included.
    pub frees_bytes: u64,
    pub frees_paths: usize,
    /// The commands, in the order they would run.
    pub steps: Vec<CleanupStep>,
    /// An earlier cleanup deleted generations of the system but couldn't
    /// take them out of the boot menu: this one brings it up to date first.
    pub boot_menu_behind: bool,
    /// The system running now is one of a profile of its own
    /// (`nixos-rebuild -p`): its name. Then the system's generations aren't
    /// offered, and the boot menu isn't written: that would choose what
    /// starts.
    pub system_runs_from: Option<String>,
    /// The last cleanup was stopped while Nix was deleting from the store:
    /// this one finishes it. What that frees isn't known.
    pub finishes_stopped: bool,
    /// What an open `nix shell` or `nix develop` only has on its PATH is
    /// kept. False on macOS, where Nix sees only open files.
    pub open_shells_kept: bool,
    /// The generations that could go too.
    pub generations: Vec<CleanupGeneration>,
    /// The profiles those are of, with the generations already deleted.
    pub profiles: Vec<CleanupProfile>,
    /// The projects that could let go of what they built.
    pub projects: Vec<CleanupProject>,
}

#[derive(Debug, Serialize)]
pub struct CleanupProfile {
    pub profile: String,
    /// Numbers missing from its run, 1 to the newest: generations deleted
    /// before. A range each, oldest first.
    pub deleted: Vec<crate::history::Deleted>,
    /// How to remove the whole profile by hand, when it is one of yours
    /// that nothing is known to use: the cleanup never deletes the
    /// generation in use, and so never the profile.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub remove_by_hand: Option<crate::commands::Shown>,
    /// With it: the other roots at its generation in use, which keep what
    /// it keeps after it goes.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub also: Vec<AlsoLink>,
}

#[derive(Debug, Serialize)]
pub struct CleanupProject {
    pub folder: String,
    pub links: Vec<String>,
    /// Unix seconds.
    pub made: Option<u64>,
    pub frees_alone_bytes: u64,
    /// Whether this cleanup removes its links.
    pub selected: bool,
}

#[derive(Debug, Serialize)]
pub struct CleanupStep {
    pub kind: crate::cleanup::StepKind,
    pub what: String,
    pub command: String,
    pub needs_sudo: bool,
}

#[derive(Debug, Serialize)]
pub struct CleanupGeneration {
    pub profile: String,
    pub generation: u32,
    /// Unix seconds.
    pub created: Option<u64>,
    pub frees_alone_bytes: u64,
    pub needs_sudo: bool,
    /// Older than the one in use. A newer one is there because you went
    /// back, and `--older-than` never takes it.
    pub older: bool,
    /// Whether this cleanup deletes it.
    pub selected: bool,
    /// Why it's never deleted; `null` when it may be.
    pub kept: Option<crate::cleanup::Kept>,
    /// What deleting it loses, that no generation left has (those this
    /// cleanup deletes count as gone): packages at their versions,
    /// services and /etc files as they are. `null` when it's kept.
    pub loses: Option<crate::cleanup::Loss>,
}

/// A cleanup that also deletes the older generations made at least this
/// many days ago, if given; and what it would do.
pub fn cleanup_doc(
    l: &Loaded,
    older_than: Option<u64>,
    with_projects: bool,
) -> (crate::cleanup::Plan, CleanupDoc) {
    use crate::cleanup::{choices, frees_alone, plan};
    let history = crate::history::history(l);
    let all = choices(l, &history);
    let ticked = older_than.map_or(vec![], |d| crate::cleanup::older_than(&all, d));
    let picked = |c: &crate::cleanup::Choice| ticked.iter().any(|t| t.link == c.link);
    let projects = crate::projects::projects(l);
    let going =
        |p: &crate::projects::Project| with_projects && p.older_than(older_than.unwrap_or(0));
    let gone: Vec<_> = projects.iter().filter(|p| going(p)).collect();
    let plan = plan(l, &history, &ticked, &gone);
    let losses = crate::cleanup::Losses::default();
    let loses = |c: &crate::cleanup::Choice| {
        let p = &history[c.profile];
        let going = |i: usize| {
            all.iter()
                .any(|o| o.profile == c.profile && o.index == i && picked(o))
        };
        c.may_go().then(|| losses.of(l, p, &[c.index], going))
    };
    let doc = CleanupDoc {
        schema: SCHEMA,
        nix_trek_version: VERSION,
        generated_at: now(),
        frees_bytes: plan.bytes,
        frees_paths: plan.paths.len(),
        boot_menu_behind: plan.menu_behind,
        finishes_stopped: plan.unfinished,
        open_shells_kept: plan.open_shells_kept,
        system_runs_from: crate::cleanup::runs_elsewhere(l),
        steps: plan
            .steps
            .iter()
            .map(|s| CleanupStep {
                kind: s.kind,
                what: s.what.clone(),
                command: s.command(),
                needs_sudo: s.sudo,
            })
            .collect(),
        generations: all
            .iter()
            .map(|c| CleanupGeneration {
                profile: history[c.profile].name.clone(),
                generation: c.number,
                created: c.created,
                frees_alone_bytes: if c.may_go() {
                    frees_alone(l, &history, c)
                } else {
                    0
                },
                needs_sudo: c.sudo,
                older: c.older,
                selected: picked(c),
                kept: c.kept,
                loses: loses(c),
            })
            .collect(),
        profiles: {
            let mut of: Vec<usize> = Vec::new();
            for c in &all {
                if !of.contains(&c.profile) {
                    of.push(c.profile);
                }
            }
            of.into_iter()
                .map(|i| {
                    let remove_by_hand = crate::commands::remove_profile(l, &history[i]);
                    let also = match remove_by_hand {
                        Some(_) => history[i].current().map(|g| also_links(l, g.holder)),
                        None => None,
                    };
                    CleanupProfile {
                        profile: history[i].name.clone(),
                        deleted: history[i].deleted(),
                        remove_by_hand,
                        also: also.unwrap_or_default(),
                    }
                })
                .collect()
        },
        projects: projects
            .iter()
            .map(|p| CleanupProject {
                folder: p.dir.clone(),
                links: p.links.clone(),
                made: p.made,
                frees_alone_bytes: p.frees,
                selected: going(p),
            })
            .collect(),
    };
    (plan, doc)
}

// --- installed ----------------------------------------------------------------

#[derive(Debug, Serialize)]
pub struct InstalledDoc {
    pub schema: u32,
    pub nix_trek_version: &'static str,
    pub generated_at: u64,
    pub config: ConfigRead,
    pub groups: Vec<InstalledGroup>,
    /// What your config brings onto the disk, by the file or setting that
    /// asks for it, against what NixOS adds by itself.
    pub config_cost: crate::installed::ConfigCost,
    /// What the groups hide: packages in more than one version, and those
    /// in more than one place of your own.
    pub worth_knowing: crate::installed::Notable,
    /// `~/.nix-profile` points at a profile that isn't there, so yours is
    /// none of the groups: where it points. Left out otherwise.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub no_profile: Option<crate::installed::NoProfile>,
}

/// Whether the system config was read, to say who asked for what.
#[derive(Debug, Serialize)]
pub struct ConfigRead {
    pub read: bool,
    /// It gives exactly the packages that are running, the system's and
    /// each user's.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub applied: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// Read, but not which settings of yours brought packages: those count
    /// as NixOS's.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub switches_error: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct InstalledGroup {
    pub kind: crate::installed::Kind,
    pub title: String,
    pub packages: Vec<InstalledPackage>,
}

#[derive(Debug, Serialize)]
pub struct InstalledPackage {
    pub name: String,
    pub version: String,
    /// `null` when it isn't in the running system yet.
    pub path: Option<String>,
    /// All its store paths here, its manuals included; not what it needs.
    pub bytes: u64,
    /// With what only it needs.
    pub takes_bytes: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub origin: Option<crate::installed::Origin>,
    /// Every store path counted in `bytes`: `path` and its manuals.
    pub paths: Vec<String>,
    /// A wrapper of yours around a package (`vscodium-libsecret`): that
    /// package's path, whose version `version` is.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wraps: Option<String>,
}

/// `config`: what reading the config gave, if it was read.
pub fn installed_doc(
    l: &Loaded,
    config: Option<&Result<crate::installed::Origins, String>>,
) -> InstalledDoc {
    let origins = config.and_then(|c| c.as_ref().ok());
    let places = crate::installed::places(l, origins);
    InstalledDoc {
        config_cost: crate::installed::config_cost(&places),
        worth_knowing: crate::installed::notable(&places),
        no_profile: crate::installed::no_profile(l),
        schema: SCHEMA,
        nix_trek_version: VERSION,
        generated_at: now(),
        config: ConfigRead {
            read: origins.is_some(),
            applied: origins.map(|o| o.applied(l)),
            error: config.and_then(|c| c.as_ref().err()).cloned(),
            switches_error: origins.and_then(|o| o.no_switches.clone()),
        },
        groups: places
            .into_iter()
            .map(|p| InstalledGroup {
                kind: p.kind,
                title: p.title,
                packages: p
                    .items
                    .into_iter()
                    .map(|i| InstalledPackage {
                        name: i.name,
                        version: i.version,
                        path: i.path.map(|p| l.snapshot.full_path(p)),
                        bytes: i.bytes,
                        takes_bytes: i.takes,
                        origin: i.origin,
                        paths: i.paths.iter().map(|&p| l.snapshot.full_path(p)).collect(),
                        wraps: i.wraps.map(|p| l.snapshot.full_path(p)),
                    })
                    .collect(),
            })
            .collect(),
    }
}

#[cfg(test)]
mod contract {
    use super::*;

    fn keys(v: &serde_json::Value) -> Vec<&str> {
        let mut k: Vec<&str> = v.as_object().unwrap().keys().map(|k| k.as_str()).collect();
        k.sort_unstable();
        k
    }

    /// A whole document: every one says its schema, which nix-trek made it
    /// and when.
    fn json<T: Serialize>(doc: &T) -> serde_json::Value {
        let v = serde_json::to_value(doc).unwrap();
        assert_eq!(v["schema"], SCHEMA);
        assert_eq!(v["nix_trek_version"], VERSION, "{:?}", keys(&v));
        assert!(
            v["generated_at"].as_u64().is_some_and(|t| t > 0),
            "{:?}",
            keys(&v)
        );
        v
    }

    /// `needs --build`'s total, as made by `build::takes`.
    pub(crate) fn takes() -> crate::build::Takes {
        crate::build::Takes {
            bytes: 3_000,
            here_bytes: 2_000,
            here_paths: 4,
            fetched_bytes: 1_000,
            fetched_paths: 2,
            download_bytes: Some(300),
            built: vec!["cargo-vendor-dir".into()],
            unreached: vec![],
            caches: vec!["https://cache.nixos.org".into()],
            asked: vec!["/nix/store/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa-zlib-1.3".into()],
        }
    }

    #[test]
    fn what_building_takes_is_in_needs_build_alone() {
        let l = crate::fixture::running_with_its_recipe();
        let s = &l.snapshot;
        let hello = (0..s.len() as u32)
            .find(|&p| s.display_name(p) == "hello-2.12")
            .unwrap();
        let mut e = Explorer::new(s);
        // closure --build: no total, and no key for one.
        let doc = build_doc(&l, &mut e, hello, true).unwrap();
        assert!(json(&doc).get("takes").is_none());
        let mut doc = build_doc(&l, &mut e, hello, false).unwrap();
        let before = doc.commands.len();
        with_takes(&mut doc, &l, takes());
        let v = json(&doc);
        let mut k = keys(&v["takes"]);
        k.sort();
        assert_eq!(
            k,
            [
                "built",
                "bytes",
                "caches",
                "download_bytes",
                "fetched_bytes",
                "fetched_paths",
                "here_bytes",
                "here_paths",
                "unreached",
            ]
        );
        // And the command that asks the cache the same, with what was asked.
        let c = doc.commands[before].command.as_deref().unwrap();
        assert!(
            c.contains("path-info -rS --store https://cache.nixos.org"),
            "{c}"
        );
        assert!(c.ends_with("-zlib-1.3"), "{c}");
        assert_eq!(doc.commands.len(), before + 1);
    }

    /// docs/json.md promises these names. Adding one is fine; a change to
    /// one that's here breaks somebody's script.
    #[test]
    fn documents_keep_their_names() {
        let l = crate::fixture::with_old_generation();
        let has = |v: &serde_json::Value, names: &[&str]| {
            for n in names {
                assert!(keys(v).contains(n), "{n} is gone: {:?}", keys(v));
            }
        };
        let v = json(&status(&l));
        has(
            &v,
            &[
                "breakdown",
                "system_generation",
                "limits",
                "provenance",
                "store",
                "warnings",
            ],
        );
        has(
            &v["store"],
            &[
                "bytes",
                "garbage_bytes",
                "garbage_paths",
                "live_bytes",
                "shared_bytes",
            ],
        );
        has(&v["breakdown"][0], &["bucket", "bytes", "label", "paths"]);

        let v = json(&roots_doc(&l));
        has(&v, &["holders", "unresolved"]);

        let (_, doc) = cleanup_doc(&l, Some(0), false);
        let v = json(&doc);
        has(&v, &["boot_menu_behind", "finishes_stopped", "projects"]);
        has(&v, &["frees_bytes", "frees_paths", "generations", "steps"]);
        has(&v["steps"][0], &["command", "kind", "needs_sudo", "what"]);
        has(
            &v["generations"][0],
            &[
                "frees_alone_bytes",
                "generation",
                "kept",
                "needs_sudo",
                "profile",
                "selected",
            ],
        );
        assert_eq!(v["steps"][0]["kind"], "delete_generations");
        assert_eq!(v["generations"][0]["kept"], "in_use");

        let list = crate::nixpkgs::Packages::sample();
        let v = json(&find_doc(&l, Some(&list), "pg_isready"));
        has(
            &v,
            &[
                "list",
                "packages",
                "packages_total",
                "query",
                "store",
                "store_total",
            ],
        );
        has(
            &v["packages"][0],
            &[
                "attr", "command", "commands", "here", "kept_by", "install", "unfree", "version",
            ],
        );
        assert_eq!(v["packages"][0]["install"][0]["kind"], "run");
        // A store path found says what keeps it, as `paths` does.
        let v = json(&find_doc(&l, None, "firefox"));
        has(&v["store"][0], &["path", "name", "size_bytes", "kept_by"]);
        assert!(v["store"][0]["kept_by"].is_array());
        assert!(json(&find_doc(&l, None, "x"))["list"].is_null());
        // `find --update --json`, nothing to look for: the same document.
        let v = json(&list_doc(&list));
        assert_eq!(keys(&v), keys(&json(&find_doc(&l, Some(&list), "x"))));
        assert_eq!(v["query"], "");
        assert_eq!(v["list"]["packages"], list.len());
        assert_eq!(v["packages_total"], 0);

        let history = crate::history::history(&l);
        let p = crate::compare::find_profile(&history, None).unwrap();
        let (a, b) = (p.generations[0].number, p.generations[1].number);
        let v = json(&compare_doc(
            &l,
            &crate::compare::Pair::new(p, a, b).unwrap(),
        ));
        has(&v, &["changes", "identical", "new", "old", "profile"]);

        let v = json(&installed_doc(&l, None));
        has(&v, &["config", "config_cost", "groups", "worth_knowing"]);
        has(
            &v["config_cost"],
            &["asks", "nixos_bytes", "nixos_packages"],
        );
        has(&v["worth_knowing"], &["places", "versions"]);
        has(&v["groups"][0], &["kind", "packages", "title"]);

        let v = json(&PreviewDoc::new(
            crate::update::Check::sample(),
            Some("nixos-26.11".into()),
            Some(crate::update::Preview::default()),
            Some(Err("no space left".into())),
        ));
        has(
            &v,
            &[
                "cost",
                "cost_error",
                "have",
                "latest",
                "outcome",
                "preview",
                "previewed",
                "targets",
            ],
        );
        assert_eq!(v["outcome"], "nothing");
        // A failed --cost leaves the preview, and says why it's missing.
        assert!(v["preview"].is_object());
        assert!(v["cost"].is_null());
        assert_eq!(v["cost_error"], "no space left");
        has(
            &v["preview"],
            &["changes", "kernel", "problems", "same", "warnings"],
        );
        // why, and why from one path to another.
        let l = crate::fixture::with_a_recipe();
        let s = &l.snapshot;
        let mut e = Explorer::new(s);
        let at = |c: char, n: &str| s.lookup(&format!("{}-{n}", c.to_string().repeat(32)));
        let (hello, patch) = (at('h', "hello-2.12").unwrap(), at('q', "hello-doc.patch"));
        let names = [
            "path",
            "name",
            "resolved_from",
            "alternatives",
            "size_bytes",
            "from",
            "through",
            "garbage",
            "who_asked",
            "kept_by",
            "held_directly_by",
            "route_from",
            "shortest_route",
            "direct_users",
            "garbage_direct_users",
            "all_routes",
            "all_routes_note",
            "commands",
        ];
        has(&json(&why_doc(&l, &mut e, patch.unwrap(), &[])), &names);
        let v = json(
            &why_from_doc(
                &l,
                &mut e,
                (hello, Resolution::default()),
                patch.unwrap(),
                &[],
            )
            .unwrap(),
        );
        has(&v, &names);
        has(
            &v["from"],
            &[
                "path",
                "name",
                "size_bytes",
                "resolved_from",
                "alternatives",
                "called",
            ],
        );
    }

    #[test]
    fn a_result_of_a_generation_is_a_root_of_its_own() {
        // ./result and the system generation it is: two roots, as deleting
        // the one leaves the other, so neither frees anything alone.
        let l = crate::fixture::with_a_result_of_the_running_system();
        let hs = &l.analysis.holders;
        let result = (0..hs.len())
            .find(|&i| describe_holder(&l, i).contains("nixos/result"))
            .expect("the result is a root");
        let r = &hs[result];
        assert_eq!(r.category, Category::BuildResults);
        assert!(r.held_elsewhere);
        assert_eq!(r.frees_alone_bytes, 0);
        assert_eq!(r.shares_bytes, r.closure_bytes);
        let also = also_links(&l, result);
        assert_eq!(also.len(), 1);
        assert_eq!(also[0].category, Category::SystemGenerations);
        assert_eq!(holder_doc(&l, result).also, also);
        let generation = (0..hs.len())
            .find(|&i| i != result && hs[i].target == r.target)
            .unwrap();
        assert!(hs[generation].held_elsewhere);
        assert_eq!(hs[generation].frees_alone_bytes, 0);
        // Grouped by kind, in "kept by"'s order and words.
        let groups = by_kind([result, generation].map(|i| (hs[i].category, i)));
        let kinds: Vec<_> = groups.iter().map(|g| g.0.short()).collect();
        assert_eq!(kinds, ["system", "builds"]);
        // A root alone at its path has no other.
        let l = crate::fixture::loaded();
        assert!((0..l.analysis.holders.len()).all(|i| also_links(&l, i).is_empty()));
    }

    /// Why a root frees nothing, once for the app's frees page and the
    /// CLI's roots: what else keeps it.
    #[test]
    fn a_root_that_frees_nothing_says_what_keeps_it() {
        // ./result and the generation it is: each points at the other's path.
        let l = crate::fixture::with_a_result_of_the_running_system();
        let hs = &l.analysis.holders;
        let result = (0..hs.len())
            .find(|&i| describe_holder(&l, i).contains("nixos/result"))
            .unwrap();
        assert_eq!(
            frees_nothing(&l, Some(result)),
            "frees nothing alone: another root points at it too"
        );
        // A result inside the system: the system generations keep it.
        let l = crate::fixture::with_firefox_kept_by_a_result();
        let hs = &l.analysis.holders;
        let result = (0..hs.len())
            .find(|&i| describe_holder(&l, i).contains("ff/result"))
            .unwrap();
        assert!(hs[result].held_elsewhere);
        assert_eq!(
            frees_nothing(&l, Some(result)),
            "frees nothing: the system generations keep it too"
        );
        assert_eq!(
            frees_nothing(&l, None),
            "frees nothing: other roots keep it all"
        );
        use Category::*;
        assert_eq!(
            kinds_words(&[SystemGenerations, BuildResults, Channels]),
            "the system generations, the build results and the channels"
        );
    }

    /// Running programs part by what stopping one frees, in one place for
    /// the app and the CLI: those that keep something of their own first.
    #[test]
    fn running_programs_split_by_what_one_frees() {
        let l = crate::fixture::loaded();
        let hs = &l.analysis.holders;
        let all: Vec<usize> = (0..hs.len()).collect();
        let parts = running_split(&l, &all);
        let alone = all.iter().filter(|&&i| !hs[i].held_elsewhere).count();
        let kept = all.len() - alone;
        assert!(alone > 0 && kept > 0, "the fixture has both");
        let titles: Vec<&str> = parts.iter().map(|p| p.0.as_str()).collect();
        assert_eq!(
            titles,
            [
                format!("keep something no other root does · {alone}"),
                format!("also kept by other roots: stopping one frees nothing · {kept}"),
            ]
        );
        assert!(parts[0].1.iter().all(|&i| !hs[i].held_elsewhere));
        assert!(parts[1].1.iter().all(|&i| hs[i].held_elsewhere));
        // A part with none isn't said.
        let lone: Vec<usize> = parts[0].1.clone();
        assert_eq!(running_split(&l, &lone).len(), 1);
        assert!(running_split(&l, &[]).is_empty());
    }

    /// What a root frees alone counts its recipes; the document says how
    /// many, as the app does ("36 paths, 1,601 recipes").
    #[test]
    fn a_root_says_how_many_of_what_it_frees_are_recipes() {
        let l = crate::fixture::with_a_recipe();
        let v = json(&roots_doc(&l));
        let holders = v["holders"].as_array().unwrap();
        let h = holders.iter().find(|h| h["name"] == "hello-2.12").unwrap();
        assert_eq!(h["recipes_paths"], 1, "{h}");
        for (i, h) in l.analysis.holders.iter().enumerate() {
            assert_eq!(holder_doc(&l, i).recipes_paths, h.recipes);
        }
    }

    /// A wrapper goes by the version of what it wraps: the document says
    /// which, as the app does, and every path its size counts.
    #[test]
    fn an_installed_wrapper_says_what_it_wraps() {
        use crate::store::{RawPath, Snapshot};
        let name = |c: char, n: &str| format!("{}-{n}", c.to_string().repeat(32));
        let path = |c: char, n: &str, refs: &[(char, &str)]| RawPath {
            name: name(c, n),
            nar_size: 1000,
            registration_time: 1_700_000_000,
            deriver: None,
            references: refs.iter().map(|&(c, n)| name(c, n)).collect(),
            came_from: Default::default(),
        };
        let snap = Snapshot::from_raw(
            vec![
                path('b', "nixos-system-2", &[('w', "vscodium-libsecret")]),
                path('w', "vscodium-libsecret", &[('v', "vscodium-1.143")]),
                path('v', "vscodium-1.143", &[]),
            ],
            &[],
        );
        let target = format!("/nix/store/{}", name('b', "nixos-system-2"));
        let roots = ["/nix/var/nix/profiles/system-2-link", "/run/current-system"]
            .map(|link| {
                crate::roots::classify(link, target.clone(), &crate::roots::Context::default())
            })
            .to_vec();
        let l = Loaded::from_parts(snap, roots, crate::fixture::system());
        let v = json(&installed_doc(&l, None));
        let all: Vec<&serde_json::Value> = v["groups"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|g| g["packages"].as_array().unwrap())
            .collect();
        let w = all
            .iter()
            .find(|p| p["name"] == "vscodium-libsecret")
            .unwrap_or_else(|| panic!("{v}"));
        assert_eq!(w["version"], "1.143", "{w}");
        assert_eq!(
            w["wraps"],
            format!("/nix/store/{}", name('v', "vscodium-1.143"))
        );
        assert_eq!(w["paths"], serde_json::json!([w["path"]]), "{w}");
        // Nothing to say for a package that wraps nothing.
        let fx = json(&installed_doc(&crate::fixture::loaded(), None));
        let plain = &fx["groups"][0]["packages"][0];
        assert!(plain.get("wraps").is_none(), "{plain}");
    }
}
