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
    pub dead_paths: u32,
    pub dead_bytes: u64,
    /// Kept by two or more kinds of root.
    pub shared_paths: u32,
    pub shared_bytes: u64,
}

/// One row of "where the space is". The rows partition the store, so their
/// `bytes` add up to `store.bytes`.
#[derive(Debug, Serialize)]
pub struct Bucket {
    /// `only` (one kind of root), `shared` (two or more), or `dead`.
    pub bucket: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub category: Option<Category>,
    pub label: String,
    pub bytes: u64,
    pub paths: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub roots: Option<usize>,
}

#[derive(Debug, Serialize)]
pub struct SystemGeneration {
    pub current: Option<u32>,
    pub booted: Option<u32>,
    /// The kernel, initrd or kernel modules differ between the running and
    /// the booted system: only a reboot applies them.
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
    /// gc would free this much, and nothing in use would be lost.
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
        })
        .collect();
    breakdown.push(Bucket {
        bucket: "shared",
        category: None,
        label: "shared by 2+ kinds of root".into(),
        bytes: a.shared_bytes,
        paths: a.shared_paths,
        roots: None,
    });
    breakdown.push(Bucket {
        bucket: "dead",
        category: None,
        label: "dead (gc would free)".into(),
        bytes: a.dead_bytes,
        paths: a.dead_paths,
        roots: None,
    });

    let system_generation = l.system.nixos.then(|| {
        let gen_of = |store_path: &Option<String>| -> Option<u32> {
            let sp = store_path.as_ref()?;
            l.roots.iter().find_map(|r| match r.kind {
                crate::roots::RootKind::SystemGeneration { generation } if &r.target == sp => {
                    Some(generation)
                }
                _ => None,
            })
        };
        SystemGeneration {
            current: gen_of(&l.system.current_system),
            booted: gen_of(&l.system.booted_system),
            reboot_pending: l.system.reboot_pending(),
            switched_since_boot: l.system.switched_since_boot(),
        }
    });

    let mut warnings = Vec::new();
    if let Some(e) = &l.roots_error {
        warnings.push(Warning::RootsUnavailable { error: e.clone() });
    } else if a.dead_bytes > 0 {
        warnings.push(Warning::GcAvailable {
            bytes: a.dead_bytes,
            paths: a.dead_paths,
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
            dead_paths: a.dead_paths,
            dead_bytes: a.dead_bytes,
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
            fix: "run with sudo to name the programs (nix-trek asks for sudo for this one query only)",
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
    if l.system.auto_optimise_store {
        out.push(Limit::HardLinks {
            detail: "auto-optimise-store is on: identical files are shared between paths, so sizes here (Nix's own) overstate disk use",
        });
    }
    if !l.snapshot.has_drv_outputs && l.system.keep_outputs {
        out.push(Limit::NoDerivationOutputs {
            detail: "keep-outputs is on but the nix command cannot list derivation outputs: dead space may be overstated",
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
    pub closure_bytes: u64,
    pub closure_paths: u32,
    /// Another root also keeps the target, so these links free nothing.
    pub held_elsewhere: bool,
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
        closure_bytes: h.closure_bytes,
        closure_paths: h.closure_paths,
        held_elsewhere: h.held_elsewhere,
        links,
    }
}

/// "system, generation 3 (current)" for the most telling link of a holder.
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
            CurrentSystem => 1,
            BootedSystem => 2,
            BuildResult | DevShell => 3,
            NixCache | Other => 4,
            RunningProgram => 5,
        })
        .expect("a holder has at least one link")
}

pub fn describe_holder(l: &Loaded, i: usize) -> String {
    let h = &l.analysis.holders[i];
    let best = best_root(l, i);
    let mut s = best.describe(&l.ctx);
    let mut tags = Vec::new();
    if h.roots.iter().any(|&r| l.roots[r].current) {
        // Every profile has its own current generation; say whose.
        use crate::roots::RootKind as K;
        tags.push(match &best.kind {
            K::SystemGeneration { .. } | K::CurrentSystem | K::BootedSystem => "current system",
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
    }
}

// --- impact -----------------------------------------------------------------

#[derive(Debug, Serialize)]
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
    /// The path itself, not counting what it refers to.
    pub size_bytes: u64,
    pub closure_bytes: u64,
    pub closure_paths: u32,
    /// Nothing keeps it; gc would delete it.
    pub dead: bool,
    /// The roots keeping it alive.
    pub held_by: Vec<HolderDoc>,
    /// Live paths that refer to it directly.
    pub direct_users: Vec<PathRef>,
    /// What gc could delete if every root in `held_by` were removed.
    pub frees_if_holders_removed_bytes: u64,
    pub frees_if_holders_removed_paths: u32,
    /// GC impact only, from the current store. Removing a package from your
    /// configuration and rebuilding can differ: something else in the new
    /// system may still use it.
    pub estimate: bool,
    pub commands: Vec<Shown>,
}

pub fn impact_doc(l: &Loaded, path: u32) -> ImpactDoc {
    let i: Impact = impact(&l.snapshot, &l.analysis, path);
    let full = l.snapshot.full_path(path);
    ImpactDoc {
        schema: SCHEMA,
        nix_trek_version: VERSION,
        generated_at: now(),
        name: l.snapshot.display_name(path).to_string(),
        size_bytes: l.snapshot.nar_size[path as usize],
        closure_bytes: i.closure_bytes,
        closure_paths: i.closure_paths,
        dead: i.dead,
        held_by: i.held_by.iter().map(|&h| holder_doc(l, h)).collect(),
        direct_users: i
            .direct_users
            .iter()
            .map(|&u| PathRef {
                path: l.snapshot.full_path(u),
                name: l.snapshot.display_name(u).to_string(),
                size_bytes: l.snapshot.nar_size[u as usize],
            })
            .collect(),
        frees_if_holders_removed_bytes: i.frees_bytes,
        frees_if_holders_removed_paths: i.frees_paths,
        estimate: true,
        commands: vec![
            commands::roots_of(&full),
            commands::referrers(&full),
            commands::closure(&l.system, &full),
        ],
        path: full,
    }
}

/// `nix-trek why <path>`: why a path is on the system.
#[derive(Debug, Serialize)]
pub struct WhyDoc {
    pub schema: u32,
    pub nix_trek_version: &'static str,
    pub generated_at: u64,
    pub path: String,
    pub name: String,
    pub size_bytes: u64,
    /// Nothing keeps it; gc would delete it.
    pub dead: bool,
    /// Every root whose closure contains the path, current generations first.
    pub kept_by: Vec<HolderDoc>,
    /// A root that points at the path itself, if any.
    pub held_directly_by: Option<HolderDoc>,
    /// The root the route starts from: a current generation when one keeps
    /// the path, a running program only when nothing else does.
    pub route_from: Option<HolderDoc>,
    /// The shortest chain from that root's target to the path, both ends
    /// included. Empty when dead.
    pub shortest_route: Vec<PathRef>,
    /// Paths that refer to it directly, live ones first.
    pub direct_users: Vec<PathRef>,
    pub commands: Vec<Shown>,
}

/// `nix-trek closure <path>`: what a path needs.
#[derive(Debug, Serialize)]
pub struct ClosureDoc {
    pub schema: u32,
    pub nix_trek_version: &'static str,
    pub generated_at: u64,
    pub path: String,
    pub name: String,
    pub size_bytes: u64,
    /// The path plus everything it needs.
    pub closure_bytes: u64,
    pub closure_paths: u32,
    /// Its direct dependencies, biggest `only_via_bytes` first.
    pub dependencies: Vec<DepDoc>,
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

pub fn why_doc(l: &Loaded, e: &mut Explorer, path: u32) -> WhyDoc {
    let w = e.why(&l.snapshot, &l.analysis, &current_holders(l), path);
    let full = l.snapshot.full_path(path);
    let mut commands = vec![];
    if let (Some(&from), true) = (w.route.first(), w.route.len() > 1) {
        commands.push(commands::why_depends(
            &l.system,
            &l.snapshot.full_path(from),
            &full,
        ));
    }
    commands.push(commands::roots_of(&full));
    commands.push(commands::referrers(&full));
    WhyDoc {
        schema: SCHEMA,
        nix_trek_version: VERSION,
        generated_at: now(),
        name: l.snapshot.display_name(path).to_string(),
        size_bytes: l.snapshot.nar_size[path as usize],
        dead: w.dead,
        kept_by: w.kept_by.iter().map(|&h| holder_doc(l, h)).collect(),
        held_directly_by: w.direct_holder.map(|h| holder_doc(l, h)),
        route_from: w.route_holder.map(|h| holder_doc(l, h)),
        shortest_route: w.route.iter().map(|&v| path_ref(l, v)).collect(),
        direct_users: w.direct_users.iter().map(|&v| path_ref(l, v)).collect(),
        commands,
        path: full,
    }
}

pub fn closure_doc(l: &Loaded, e: &mut Explorer, path: u32) -> ClosureDoc {
    let s = &l.snapshot;
    let (closure_bytes, closure_paths) = e.closure(s, path);
    let full = s.full_path(path);
    ClosureDoc {
        schema: SCHEMA,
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
        commands: vec![
            commands::references(&full),
            commands::closure(&l.system, &full),
        ],
        path: full,
    }
}

// --- resolving what the user typed -------------------------------------------

/// What a name the user typed could mean.
pub enum Resolved {
    Found(u32),
    /// Several store paths match; live ones first.
    Ambiguous(Vec<u32>),
    NotFound,
}

/// Accepts a store path (or a path inside one), a symlink into the store
/// (`/run/current-system`, `./result`), a base name, or a package name
/// (`hello`, `hello-2.12.3`).
pub fn resolve(l: &Loaded, query: &str) -> Resolved {
    let s = &l.snapshot;
    if let Some(id) = s.lookup(query) {
        return Resolved::Found(id);
    }
    if let Ok(real) = std::fs::canonicalize(query)
        && let Some(id) = s.lookup(&real.to_string_lossy())
    {
        return Resolved::Found(id);
    }
    let mut exact = Vec::new();
    let mut versioned = Vec::new();
    for id in 0..s.len() as u32 {
        let name = s.display_name(id);
        if name == query {
            exact.push(id);
        } else if let Some(rest) = name.strip_prefix(query).and_then(|r| r.strip_prefix('-'))
            && rest.starts_with(|c: char| c.is_ascii_digit())
        {
            versioned.push(id);
        }
    }
    let mut hits = if exact.is_empty() { versioned } else { exact };
    // Derivations are rarely what people mean.
    if hits.iter().any(|&h| !s.is_derivation(h)) {
        hits.retain(|&h| !s.is_derivation(h));
    }
    match hits.len() {
        0 => Resolved::NotFound,
        1 => Resolved::Found(hits[0]),
        _ => {
            let live: Vec<u32> = hits
                .iter()
                .copied()
                .filter(|&h| l.analysis.mask[h as usize] != 0)
                .collect();
            if live.len() == 1 {
                return Resolved::Found(live[0]);
            }
            hits.sort_by_key(|&h| {
                (
                    l.analysis.mask[h as usize] == 0,
                    std::cmp::Reverse(s.nar_size[h as usize]),
                )
            });
            Resolved::Ambiguous(hits)
        }
    }
}
