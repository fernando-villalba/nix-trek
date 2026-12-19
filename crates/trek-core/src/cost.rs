//! What a rebuild or an update would take: what there is to download, and
//! what no cache has, so that this machine would have to compile it. Nix
//! knows: it's asked to build the system without doing it.

use std::collections::BTreeSet;
use std::process::Command;

use serde::Serialize;

use crate::installed::Config;
use crate::load::Loaded;
use crate::roots::{Category, printable};
use crate::store::{base_name_of, name_of};
use crate::update::{Check, Kind, Target};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Cost {
    pub download_bytes: u64,
    /// What that comes to once it's unpacked.
    pub disk_bytes: u64,
    /// About how much of that is still there once the old generations are
    /// deleted, and what it replaces with them. `None`: no telling.
    pub after_cleanup_bytes: Option<u64>,
    /// Of the old versions it replaces, what roots other than system
    /// generations keep too (a profile, a `result`), so deleting old
    /// generations doesn't free them: why `after_cleanup_bytes` can be far
    /// more than the system grows.
    pub old_kept_bytes: u64,
    /// Which kinds of root those are.
    pub old_kept_by: Vec<Category>,
    pub downloads: usize,
    /// What Nix would get from elsewhere than a cache, by name: a
    /// program's own download, source code. Its size is known only once
    /// it's fetched, so it isn't in `download_bytes`.
    pub sources: Vec<String>,
    /// What would be compiled here, by name.
    pub compile: Vec<String>,
    /// The preview, made whole: what the new system would hold against the
    /// running one, at every depth, as between two generations (what would
    /// be downloaded per the binary cache, what would be built per its
    /// recipe). `None` when it couldn't be worked out.
    #[serde(skip)]
    pub whole: Option<crate::update::Preview>,
    /// Small files NixOS writes for this machine alone; always quick.
    pub written: usize,
    /// Room left where the store is.
    pub free_bytes: Option<u64>,
    /// What else would change, at any depth, of what would arrive: another
    /// version of something running (`old`), or something new (`old` is
    /// `None`). What would go isn't known before it's built.
    pub dependencies: Vec<crate::update::Change>,
    /// How many would arrive at the version running, rebuilt: one may be
    /// the same or not, which only building it tells.
    pub rebuilt: usize,
    /// Those, by name.
    pub rebuilt_names: Vec<String>,
}

impl Cost {
    /// "profiles, builds and dev shells": what keeps the old versions too.
    pub fn old_kept_words(&self) -> String {
        let words: Vec<String> = self.old_kept_by.iter().map(|c| c.short().into()).collect();
        crate::format::and_list(&words)
    }

    /// Whether there is room for it, as far as is known.
    pub fn fits(&self) -> bool {
        self.free_bytes.is_none_or(|f| f > self.disk_bytes)
    }

    /// What it found would change beyond the preview `p`, when it couldn't
    /// make it whole (made whole, the preview lists them itself): each with
    /// its place in `dependencies`.
    pub fn beyond<'a>(
        &'a self,
        p: &crate::update::Preview,
    ) -> Vec<(usize, &'a crate::update::Change)> {
        match self.whole {
            Some(_) => Vec::new(),
            None => beyond(&p.changes, &self.dependencies),
        }
    }
}

/// Of `more`, what `said` doesn't name already, each with its place in
/// `more`: what to list after a preview's own changes.
pub fn beyond<'a>(
    said: &[crate::update::Change],
    more: &'a [crate::update::Change],
) -> Vec<(usize, &'a crate::update::Change)> {
    let names: BTreeSet<&str> = said.iter().map(|c| c.name.as_str()).collect();
    more.iter()
        .enumerate()
        .filter(|(_, c)| !names.contains(c.name.as_str()))
        .collect()
}

/// The command that asks: `machine` is which of a flake's.
pub fn command(
    config: &Config,
    check: &Check,
    target: &Target,
    machine: Option<&str>,
) -> Vec<String> {
    let mut c: Vec<String> = Vec::new();
    let mut add = |all: &[&str]| c.extend(all.iter().map(|s| s.to_string()));
    let other = target.kind != Kind::Rebuild;
    match config {
        Config::File => {
            add(&["nix-build", "<nixpkgs/nixos>", "-A", "system", "--dry-run"]);
            if other {
                add(&["-I", &format!("nixpkgs={}", target.url())]);
            }
        }
        Config::Flake { dir, name, .. } => {
            let name = machine.unwrap_or(name);
            add(&["nix", "--extra-experimental-features", "nix-command flakes"]);
            add(&["build", "--dry-run", "--no-link", "--no-write-lock-file"]);
            add(&[&crate::flake::system(
                dir,
                name,
                ".config.system.build.toplevel",
            )]);
            if target.kind == Kind::Flake {
                // Every input at its newest, as the preview locked them.
                if let Some(lock) = crate::update::updated_lock(dir).filter(|l| l.exists()) {
                    add(&["--reference-lock-file", &lock.to_string_lossy()]);
                }
            } else if let Some(i) = check.have.input.as_ref().filter(|_| other) {
                add(&["--override-input", &i.name, target.url(), "--refresh"]);
            }
        }
    }
    c
}

/// Takes ten seconds or so. Leaves recipes in the store, as garbage.
pub fn cost(
    config: &Config,
    check: &Check,
    target: &Target,
    machine: Option<&str>,
    here: &Loaded,
    preview: Option<&crate::update::Preview>,
) -> Result<Cost, String> {
    // Without the preview's lock file the dry run would be of the flake as
    // it is, and its cost taken for the update's.
    if let (Kind::Flake, Config::Flake { dir, .. }) = (target.kind, config)
        && !crate::update::updated_lock(dir).is_some_and(|l| l.exists())
    {
        return Err("the preview's updated lock file is gone: preview it again".into());
    }
    let all = command(config, check, target, machine);
    let mut cmd = Command::new(&all[0]);
    cmd.args(&all[1..])
        .args(["--option", "connect-timeout", "20"]);
    let out = crate::children::output(&mut cmd).map_err(|e| format!("could not run Nix: {e}"))?;
    let said = String::from_utf8_lossy(&out.stderr);
    if !out.status.success() {
        return Err(crate::installed::complaint(&said));
    }
    if let Some(e) = unasked(&said) {
        return Err(e);
    }
    let plan = parse(&said);
    let old = replaced(here, &plan.fetched);
    let recipe = |d: &String| std::fs::read_to_string(d).unwrap_or_default();
    let mut c = Cost {
        download_bytes: plan.download,
        disk_bytes: plan.unpacked,
        downloads: plan.fetched.len(),
        // Your own edits add things far more than they replace them.
        after_cleanup_bytes: (target.kind != Kind::Rebuild)
            .then(|| plan.unpacked.saturating_sub(old.freed)),
        old_kept_bytes: match target.kind {
            Kind::Rebuild => 0,
            _ => old.kept,
        },
        old_kept_by: match target.kind {
            Kind::Rebuild => vec![],
            _ => old.kept_by.clone(),
        },
        free_bytes: free("/nix/store"),
        ..Cost::default()
    };
    for drv in &plan.built {
        let name = || printable(name_of(base_name_of(drv)).trim_end_matches(".drv"));
        match what_kind(&recipe(drv)) {
            Work::Compile => c.compile.push(name()),
            Work::Download => c.sources.push(name()),
            Work::Small => c.written += 1,
        }
    }
    (c.dependencies, c.rebuilt_names) = arriving(here, &plan);
    let made_whole = preview.and_then(|p| whole(here, &plan, p));
    // The new system known whole: what stays, path by path. Not with a
    // download of no size: Nix's own total, less what goes, is nearer.
    let sized = made_whole
        .as_ref()
        .is_some_and(|(p, _)| p.unsized_fetched.is_empty());
    if let (Some((_, exact)), true) = (&made_whole, target.kind != Kind::Rebuild && sized) {
        c.after_cleanup_bytes = Some(exact.added.saturating_sub(exact.freed));
        c.old_kept_bytes = exact.kept;
        c.old_kept_by = exact.kept_by.clone();
    }
    c.whole = made_whole.map(|(p, _)| p);
    c.rebuilt = c.rebuilt_names.len();
    for v in [&mut c.compile, &mut c.sources] {
        v.sort();
        v.dedup();
    }
    Ok(c)
}

/// The preview, made whole: the new system's every path, against the
/// running one's, through the same steps as two generations. What is on
/// disk is read from the store; what would be downloaded, from what the
/// binary caches say of it (its size and what it refers to); what would be
/// built, from its recipe: what it would refer to is what its recipe names,
/// but for the tools that build it.
fn whole(
    here: &Loaded,
    plan: &Plan,
    preview: &crate::update::Preview,
) -> Option<(crate::update::Preview, Old)> {
    use std::collections::BTreeMap;
    let base = |p: &str| base_name_of(p).to_string();
    // What would be built: each output, and what its recipe names.
    let mut built: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut systems = Vec::new();
    for drv in &plan.built {
        let Some(r) = recipe(&std::fs::read_to_string(drv).unwrap_or_default()) else {
            continue;
        };
        for (_, out) in &r.outputs {
            let refs = r
                .names
                .iter()
                .filter(|n| n != &out)
                .map(|n| base(n))
                .collect();
            built.insert(base(out), refs);
        }
        if name_of(base(drv).as_str()).starts_with("nixos-system-") {
            let out = r.outputs.iter().find(|(o, _)| o == "out");
            systems.extend(out.map(|(_, p)| base(p)));
        }
    }
    let top = new_system(&systems, &built)?;
    whole_with(here, preview, &built, &top, &cached(&plan.fetched))
}

/// [`whole`], with what the caches said of what would be downloaded
/// (`fetched`).
fn whole_with(
    here: &Loaded,
    preview: &crate::update::Preview,
    built: &std::collections::BTreeMap<String, Vec<String>>,
    top: &str,
    fetched: &std::collections::BTreeMap<String, (u64, Vec<String>)>,
) -> Option<(crate::update::Preview, Old)> {
    use crate::store::{RawPath, Snapshot};
    use std::collections::{BTreeMap, VecDeque};
    let s = &here.snapshot;
    // The new system comes whole, its specialisations in it: so does the
    // one it's compared with.
    let now = crate::installed::running_whole(here.system.current_system.as_deref()?);
    let running = s.lookup(&now)?;
    let mut raw: Vec<RawPath> = Vec::new();
    let mut seen: BTreeSet<String> = BTreeSet::new();
    let mut marks = crate::graph::Marks::new(s.len());
    let mut local = |p: u32, raw: &mut Vec<RawPath>, seen: &mut BTreeSet<String>| {
        marks.reach(&s.refs, &[p], |v| {
            let name = s.base_name(v).to_string();
            if seen.insert(name.clone()) {
                raw.push(RawPath {
                    name,
                    nar_size: s.nar_size[v as usize],
                    registration_time: 0,
                    deriver: None,
                    references: s
                        .refs
                        .succ(v)
                        .iter()
                        .map(|&r| s.base_name(r).to_string())
                        .collect(),
                    came_from: Default::default(),
                });
            }
        });
    };
    local(running, &mut raw, &mut seen);
    // What is built here has no size until it is: as big as the same thing
    // in the running system (its initrd, its kernel modules, its /etc).
    let mut like: BTreeMap<String, u64> = BTreeMap::new();
    crate::graph::Marks::new(s.len()).reach(&s.refs, &[running], |v| {
        let size = s.nar_size[v as usize];
        let e = like.entry(unversioned(s.display_name(v))).or_default();
        *e = (*e).max(size);
    });
    let guess = |b: &str| like.get(&unversioned(name_of(b))).copied();
    let mut no_size: Vec<String> = Vec::new();
    let mut unsized_fetched: Vec<String> = Vec::new();
    let mut queue = VecDeque::from([top.to_string()]);
    while let Some(b) = queue.pop_front() {
        if seen.contains(&b) {
            continue;
        }
        if let Some(p) = s.lookup(&b) {
            local(p, &mut raw, &mut seen);
            continue;
        }
        let (size, refs) = match (fetched.get(&b), built.get(&b)) {
            (Some(f), _) => f.clone(),
            (None, Some(r)) => {
                let size = guess(&b);
                if size.is_none() {
                    no_size.push(printable(name_of(&b)));
                }
                (size.unwrap_or(0), r.clone())
            }
            // A download no cache answered for: its size and what it needs
            // are unknown.
            (None, None) => {
                unsized_fetched.push(printable(name_of(&b)));
                (0, vec![])
            }
        };
        seen.insert(b.clone());
        queue.extend(refs.iter().filter(|r| !seen.contains(*r)).cloned());
        raw.push(RawPath {
            name: b,
            nar_size: size,
            registration_time: 0,
            deriver: None,
            references: refs,
            came_from: Default::default(),
        });
    }
    let mini = Snapshot::from_raw(raw, &[]);
    let (old, new) = (mini.lookup(s.base_name(running))?, mini.lookup(top)?);
    let mut p = preview.clone();
    crate::compare::dependencies(&mini, old, new, &mut p);
    no_size.sort();
    p.unsized_built = no_size;
    unsized_fetched.sort();
    p.unsized_fetched = unsized_fetched;
    Some((p, stays(here, &mini, old, new)))
}

/// Of the systems that would be built, the new system: a specialisation is
/// one too, named like it, inside the system that boots. So it's the one no
/// other built thing names.
fn new_system(
    systems: &[String],
    built: &std::collections::BTreeMap<String, Vec<String>>,
) -> Option<String> {
    let inside = |s: &&String| built.values().any(|refs| refs.contains(*s));
    systems
        .iter()
        .find(|s| !inside(s))
        .or(systems.last())
        .cloned()
}

/// What the store gains for good: the new system's paths not here yet,
/// less the running system's it drops that only system generations keep.
/// Those it drops that other roots keep stay (checked in the VM against
/// the store itself: 946 MiB said, 939 MiB so).
fn stays(here: &Loaded, mini: &crate::store::Snapshot, old: u32, new: u32) -> Old {
    let s = &here.snapshot;
    let system = Category::SystemGenerations.bit();
    let running = Category::RunningPrograms.bit();
    let mut marks = crate::graph::Marks::new(mini.len());
    let mut in_new = vec![false; mini.len()];
    marks.reach(&mini.refs, &[new], |v| in_new[v as usize] = true);
    let mut out = Old::default();
    let mut others = 0;
    for v in 0..mini.len() as u32 {
        if in_new[v as usize] && s.lookup(mini.base_name(v)).is_none() {
            out.added += mini.nar_size[v as usize];
        }
    }
    marks.reach(&mini.refs, &[old], |v| {
        if in_new[v as usize] {
            return;
        }
        let Some(p) = s.lookup(mini.base_name(v)) else {
            return;
        };
        let mask = here.analysis.mask[p as usize] & !running;
        let size = s.nar_size[p as usize];
        match mask & !system {
            0 => out.freed += size,
            more => {
                out.kept += size;
                others |= more;
            }
        }
    });
    out.kept_by = Category::from_bits(others).collect();
    out
}

/// A recipe's outputs (name, path), and the store paths it names, but for
/// the tools that build it.
struct Recipe {
    outputs: Vec<(String, String)>,
    names: BTreeSet<String>,
}

/// Reads a `.drv`: `Derive([("out","/nix/store/…","",""),…],[…],[…],
/// "system","builder",[args],[("key","value"),…])`.
fn recipe(text: &str) -> Option<Recipe> {
    // Every string, in order; and where each top-level list starts and
    // ends: outputs, inputs, sources, args, env. (An empty one is told
    // apart by its depth, not by what it holds.)
    let mut strings: Vec<String> = Vec::new();
    let mut tops: Vec<(usize, usize)> = Vec::new();
    let mut open: Vec<usize> = Vec::new();
    let mut chars = text.strip_prefix("Derive(")?.chars();
    while let Some(c) = chars.next() {
        match c {
            '[' => open.push(strings.len()),
            ']' => {
                let start = open.pop()?;
                if open.is_empty() {
                    tops.push((start, strings.len()));
                }
            }
            '"' => {
                let mut s = String::new();
                while let Some(c) = chars.next() {
                    match c {
                        '"' => break,
                        '\\' => match chars.next()? {
                            'n' => s.push('\n'),
                            't' => s.push('\t'),
                            'r' => s.push('\r'),
                            c => s.push(c),
                        },
                        c => s.push(c),
                    }
                }
                strings.push(s);
            }
            _ => {}
        }
    }
    let (outs, env) = (tops.first()?, tops.last()?);
    // Sources it's made from (a manual's pages, a build script) are read
    // while building, rarely kept.
    let sources: BTreeSet<&String> = tops
        .get(2)
        .map_or(BTreeSet::new(), |s| strings[s.0..s.1].iter().collect());
    let outputs = strings[outs.0..outs.1]
        .chunks(4)
        .filter_map(|c| Some((c.first()?.clone(), c.get(1)?.clone())))
        .collect();
    // What builds it, not what it holds.
    const TOOLS: &[&str] = &[
        "builder",
        "stdenv",
        "nativeBuildInputs",
        "depsBuildBuild",
        "depsBuildBuildPropagated",
        "propagatedNativeBuildInputs",
        "depsBuildTarget",
        "depsBuildTargetPropagated",
        "allowedReferences",
        "allowedRequisites",
        "disallowedReferences",
        "disallowedRequisites",
    ];
    let mut names = BTreeSet::new();
    let pairs = strings[env.0..env.1].chunks(2);
    for pair in pairs {
        let (Some(k), Some(v)) = (pair.first(), pair.get(1)) else {
            continue;
        };
        if TOOLS.contains(&k.as_str()) {
            continue;
        }
        if k == "__json" {
            if let Ok(serde_json::Value::Object(m)) = serde_json::from_str(v) {
                for (k, v) in m {
                    if !TOOLS.contains(&k.as_str()) {
                        store_paths(&v.to_string(), &mut names);
                    }
                }
            }
            continue;
        }
        store_paths(v, &mut names);
    }
    names.retain(|n| !sources.contains(n));
    Some(Recipe { outputs, names })
}

/// The store paths a recipe's text names but for the tools that build it
/// and the sources it's made from: what it holds.
pub(crate) fn recipe_names(text: &str) -> Option<BTreeSet<String>> {
    Some(recipe(text)?.names)
}

/// The store paths `text` names, as `/nix/store/<hash>-<name>`.
fn store_paths(text: &str, out: &mut BTreeSet<String>) {
    let mut rest = text;
    while let Some(i) = rest.find("/nix/store/") {
        let after = &rest[i + 11..];
        let end = after
            .find(|c: char| !(c.is_ascii_alphanumeric() || "+-._?=".contains(c)))
            .unwrap_or(after.len());
        let name = &after[..end];
        if name.len() > 33 && !name.ends_with(".drv") {
            out.insert(format!("/nix/store/{name}"));
        }
        rest = &after[end..];
    }
}

/// The binary caches Nix fetches from. `nix config show` came in Nix 2.20;
/// before it, `nix show-config` printed the same as `name = value` lines.
fn substituters() -> String {
    let run = |args: &[&str]| {
        let mut c = Command::new("nix");
        c.args(["--extra-experimental-features", "nix-command"])
            .args(args);
        c.output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
    };
    if let Some(s) = run(&["config", "show", "substituters"]) {
        return s;
    }
    run(&["show-config"])
        .and_then(|all| setting(&all, "substituters"))
        .unwrap_or_default()
}

/// One setting's value from `nix show-config`'s `name = value` lines.
fn setting(all: &str, name: &str) -> Option<String> {
    all.lines().find_map(|l| {
        let (k, v) = l.split_once(" = ")?;
        (k.trim() == name).then(|| v.trim().to_string())
    })
}

/// What the binary caches say of `paths`: by base name, its size and what
/// it refers to. Those no cache has are left out.
fn cached(paths: &[String]) -> std::collections::BTreeMap<String, (u64, Vec<String>)> {
    let mut out = std::collections::BTreeMap::new();
    if paths.is_empty() {
        return out;
    }
    let caches = substituters();
    let base = |p: &str| base_name_of(p).to_string();
    for cache in caches.split_whitespace() {
        let left: Vec<&String> = paths
            .iter()
            .filter(|p| !out.contains_key(&base(p)))
            .collect();
        if left.is_empty() {
            break;
        }
        let mut cmd = Command::new("nix");
        cmd.args(["--extra-experimental-features", "nix-command"])
            .args(["path-info", "--json", "--store", cache])
            .args(["--option", "connect-timeout", "20"])
            .args(left);
        let Ok(o) = crate::children::output(&mut cmd) else {
            continue;
        };
        let Ok(v) = serde_json::from_slice::<serde_json::Value>(&o.stdout) else {
            continue;
        };
        let mut take = |path: &str, i: &serde_json::Value| {
            let size = i.get("narSize").and_then(|n| n.as_u64()).unwrap_or(0);
            let refs = i.get("references").and_then(|r| r.as_array());
            let refs = refs
                .map(|r| r.iter().filter_map(|x| x.as_str()).map(base).collect())
                .unwrap_or_default();
            out.insert(base(path), (size, refs));
        };
        match v {
            serde_json::Value::Object(m) => m
                .iter()
                .filter(|(_, i)| !i.is_null())
                .for_each(|(p, i)| take(p, i)),
            serde_json::Value::Array(a) => a.iter().for_each(|i| {
                if let Some(p) = i
                    .get("path")
                    .and_then(|p| p.as_str())
                    .filter(|_| i.get("valid") != Some(&serde_json::Value::Bool(false)))
                {
                    take(p, i)
                }
            }),
            _ => {}
        }
    }
    out
}

/// What would arrive, by package, against what the running system has,
/// whole (a specialisation's system, all of it).
fn arriving(here: &Loaded, plan: &Plan) -> (Vec<crate::update::Change>, Vec<String>) {
    use std::collections::BTreeMap;
    let s = &here.snapshot;
    let mut now: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let running = (here.system.current_system.as_deref())
        .map(crate::installed::running_whole)
        .and_then(|p| s.lookup(&p));
    if let Some(t) = running {
        let mut paths = Vec::new();
        crate::graph::Marks::new(s.len()).reach(&s.refs, &[t], |v| paths.push(v));
        for p in paths {
            let (n, v) = crate::history::package(s.display_name(p));
            now.entry(n).or_default().insert(v);
        }
    }
    let mut new: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    // What is fetched has a path to show; what is built, only once it is.
    let mut paths: BTreeMap<String, String> = BTreeMap::new();
    let built =
        (plan.built.iter()).map(|d| (name_of(base_name_of(d)).trim_end_matches(".drv"), None));
    let fetched = plan
        .fetched
        .iter()
        .map(|p| (name_of(base_name_of(p)), Some(p)));
    for (name, path) in built.chain(fetched) {
        let (n, v) = crate::history::package(name);
        if !v.is_empty() {
            if let Some(p) = path {
                paths.entry(n.clone()).or_insert_with(|| p.clone());
            }
            new.entry(n).or_default().insert(v);
        }
    }
    let mut out = Vec::new();
    let mut rebuilt = Vec::new();
    for (name, versions) in new {
        let list = |v: &BTreeSet<String>| {
            let v = v.iter().filter(|s| !s.is_empty()).cloned();
            v.collect::<Vec<_>>().join(", ")
        };
        let old = now.get(&name).map(list).filter(|s| !s.is_empty());
        if old.as_deref() == Some(&list(&versions)) {
            rebuilt.push(name);
            continue;
        }
        let path = paths.get(&name).cloned();
        out.push(crate::update::Change {
            name,
            old,
            new: Some(list(&versions)),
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
            path,
        });
    }
    (out, rebuilt)
}

/// Why Nix's plan can't be believed: it couldn't ask a cache what it has
/// ready-made, and so plans to compile all of that.
fn unasked(said: &str) -> Option<String> {
    if said.contains("you don't have Internet access") {
        return Some(
            "Nix has no Internet access here, so it can't ask the caches what they have \
             ready-made"
                .into(),
        );
    }
    // After its retries; one that worked in the end says nothing more.
    let mut caches: Vec<&str> = Vec::new();
    let failed = said
        .lines()
        .filter_map(|l| l.strip_prefix("warning: unable to download '"))
        .filter_map(|l| l.split_once('\'')?.0.strip_suffix("/nix-cache-info"));
    // Each once, though Nix may say them in turn.
    for cache in failed {
        if !caches.contains(&cache) {
            caches.push(cache);
        }
    }
    (!caches.is_empty()).then(|| {
        format!(
            "Nix couldn't reach {}, so it can't tell what is ready-made there",
            printable(&caches.join(", "))
        )
    })
}

#[derive(Debug, Default, PartialEq)]
struct Plan {
    built: Vec<String>,
    fetched: Vec<String>,
    download: u64,
    unpacked: u64,
}

/// "these 433 paths will be fetched (324.71 MiB download, 1416.13 MiB
/// unpacked):", and a list.
fn parse(said: &str) -> Plan {
    let mut p = Plan::default();
    let mut building = false;
    let mut fetching = false;
    for line in said.lines() {
        if let Some(path) = line.strip_prefix("  ") {
            let path = path.trim();
            if building && path.ends_with(".drv") {
                p.built.push(path.to_string());
            } else if fetching && path.starts_with('/') {
                p.fetched.push(path.to_string());
            }
            continue;
        }
        building = line.contains("will be built");
        fetching = line.contains("will be fetched");
        if fetching && let Some((_, sizes)) = line.split_once('(') {
            let size = |what: &str| {
                let part = sizes.split(',').find(|s| s.contains(what));
                part.and_then(bytes).unwrap_or(0)
            };
            p.download = size("download");
            p.unpacked = size("unpacked");
        }
    }
    p
}

/// "324.71 MiB download" → bytes.
fn bytes(s: &str) -> Option<u64> {
    let mut words = s.split_whitespace();
    let n: f64 = words.next()?.parse().ok()?;
    let unit = match words.next()? {
        "B" | "bytes" => 1.0,
        "KiB" => 1024.0,
        "MiB" => 1024.0 * 1024.0,
        "GiB" => 1024.0 * 1024.0 * 1024.0,
        "TiB" => 1024.0_f64.powi(4),
        _ => return None,
    };
    Some((n * unit) as u64)
}

#[derive(Debug, PartialEq)]
enum Work {
    Compile,
    Download,
    Small,
}

/// What a recipe is for, from its text. Most of what is built for a system
/// is a file or a folder of links; compiling takes source code.
fn what_kind(recipe: &str) -> Work {
    let has = |s: &str| recipe.contains(s);
    let says = |k: &str, v: &str| {
        // As it is, or all of it as JSON.
        has(&format!("(\"{k}\",\"{v}")) || has(&format!("\\\"{k}\\\":\\\"{v}"))
    };
    if says("outputHash", "sha") || has("(\"outputHash\",\"") && !has("(\"outputHash\",\"\")") {
        return Work::Download;
    }
    let source = says("src", "/nix/store/") || says("srcs", "/nix/store/");
    // Quick by its own account, or only a file with names filled in, or
    // something made already that is only put in place.
    let quick = ["preferLocalBuild", "dontUnpack", "dontBuild"]
        .iter()
        .any(|k| says(k, "1") || has(&format!("\\\"{k}\\\":true")));
    match source && !quick {
        true => Work::Compile,
        false => Work::Small,
    }
}

/// The old versions the new ones stand in for: the same things, in other
/// versions, that system generations keep.
#[derive(Debug, Default, PartialEq, Eq)]
struct Old {
    /// What arrives that isn't here yet (only when the new system is known
    /// whole).
    added: u64,
    /// What only system generations keep: freed once the old ones go.
    freed: u64,
    /// What other roots keep too, which stays.
    kept: u64,
    kept_by: Vec<Category>,
}

/// Both sides go by the name Nix gives a path, not the label nix-trek may
/// show for it ("nixpkgs-26.05" for a `source`).
fn replaced(here: &Loaded, fetched: &[String]) -> Old {
    let new: BTreeSet<String> = fetched
        .iter()
        .map(|p| unversioned(name_of(base_name_of(p))))
        .collect();
    let system = Category::SystemGenerations.bit();
    let running = Category::RunningPrograms.bit();
    let s = &here.snapshot;
    let mut old = Old::default();
    let mut others = 0;
    for p in 0..s.len() as u32 {
        // Programs exit; at the latest when it restarts.
        let mask = here.analysis.mask[p as usize] & !running;
        if mask & system == 0
            || s.is_derivation(p)
            || !new.contains(&unversioned(name_of(s.base_name(p))))
        {
            continue;
        }
        let size = s.nar_size[p as usize];
        match mask == system {
            true => old.freed += size,
            false => {
                old.kept += size;
                others |= mask & !system;
            }
        }
    }
    old.kept_by = Category::from_bits(others).collect();
    old
}

/// `gcc-14.3.0-lib` → `gcc--lib`: which part of which package.
fn unversioned(name: &str) -> String {
    let (_, version) = crate::history::package(name);
    match version.is_empty() {
        true => name.to_string(),
        false => name.replacen(&version, "", 1),
    }
}

/// Room left on the disk that has a folder.
fn free(dir: &str) -> Option<u64> {
    let out = Command::new("df").args(["-Pk", dir]).output().ok()?;
    let out = String::from_utf8_lossy(&out.stdout).into_owned();
    let kib: u64 = out
        .lines()
        .nth(1)?
        .split_whitespace()
        .nth(3)?
        .parse()
        .ok()?;
    Some(kib * 1024)
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_setting_is_read_from_show_config() {
        let all = "sandbox = true\nsubstituters = https://cache.nixos.org/ https://x.cachix.org\n";
        assert_eq!(
            super::setting(all, "substituters").as_deref(),
            Some("https://cache.nixos.org/ https://x.cachix.org")
        );
        assert_eq!(super::setting(all, "trusted-substituters"), None);
    }

    use super::*;

    #[test]
    fn what_would_arrive_is_said_by_package() {
        let l = crate::fixture::loaded();
        let p = |c: &str, n: &str| format!("/nix/store/{}-{n}", c.repeat(32));
        let plan = Plan {
            built: vec![p("x", "firefox-147.0.drv"), p("y", "etc.drv")],
            fetched: vec![p("z", "glibc-2.40"), p("w", "mesa-26.3.2")],
            ..Plan::default()
        };
        let (changes, rebuilt) = arriving(&l, &plan);
        let said: Vec<(&str, Option<&str>, Option<&str>)> = changes
            .iter()
            .map(|c| (c.name.as_str(), c.old.as_deref(), c.new.as_deref()))
            .collect();
        // firefox 146.0 runs; glibc the same version, rebuilt; etc no version.
        assert_eq!(
            said,
            [
                ("firefox", Some("146.0"), Some("147.0")),
                ("mesa", None, Some("26.3.2"))
            ]
        );
        assert_eq!(rebuilt.len(), 1);
    }

    #[test]
    fn nix_says_what_it_would_do() {
        let p = parse(
            "unpacking 'https://x' into the Git cache...\n\
             warning: something\n  about /nix/store/nothing.drv\n\
             these 2 derivations will be built:\n\
             \x20 /nix/store/a-hello.drv\n  /nix/store/b-etc.drv\n\
             this path will be fetched (1.50 MiB download, 0.50 GiB unpacked):\n\
             \x20 /nix/store/c-jq\n",
        );
        assert_eq!(p.built, ["/nix/store/a-hello.drv", "/nix/store/b-etc.drv"]);
        assert_eq!((p.fetched.len(), p.download), (1, 1_572_864));
        assert_eq!(p.unpacked, 536_870_912);
        assert_eq!(parse(""), Plan::default());
        assert_eq!(bytes("12 B download"), Some(12));
        assert_eq!(bytes("x MiB"), None);
    }

    #[test]
    fn a_plan_made_without_the_caches_isnt_believed() {
        let offline = "warning: you don't have Internet access; disabling some network-dependent features\n\
                       these 177 derivations will be built:\n";
        assert!(unasked(offline).unwrap().contains("no Internet access"));
        let down = "warning: error: unable to download 'https://cache.nixos.org/nix-cache-info': \
                    Could not resolve host: cache.nixos.org; retrying in 305 ms\n\
                    warning: unable to download 'https://cache.nixos.org/nix-cache-info': \
                    Could not resolve host: cache.nixos.org\n";
        assert_eq!(
            unasked(down).as_deref(),
            Some(
                "Nix couldn't reach https://cache.nixos.org, so it can't tell what is ready-made there"
            )
        );
        // A hiccup it got over is no reason.
        let hiccup = "warning: error: unable to download 'https://cache.nixos.org/nix-cache-info': \
                      timeout; retrying in 305 ms\nthis path will be fetched (1 MiB download):\n";
        assert_eq!(unasked(hiccup), None);
        // Two caches down, said in turn: each named once.
        let gone = |c: &str| format!("warning: unable to download '{c}/nix-cache-info': timeout\n");
        let (a, b) = ("https://a.example", "https://b.example");
        let turns = [gone(a), gone(b), gone(a)].concat();
        assert_eq!(
            unasked(&turns).as_deref(),
            Some(
                "Nix couldn't reach https://a.example, https://b.example, so it can't tell what \
                 is ready-made there"
            )
        );
    }

    #[test]
    fn the_new_system_is_not_one_of_its_specialisations() {
        let spec = "s".repeat(32) + "-nixos-system-pc-26.11";
        let main = "m".repeat(32) + "-nixos-system-pc-26.11";
        let built = std::collections::BTreeMap::from([
            (spec.clone(), vec![]),
            (main.clone(), vec![spec.clone()]),
        ]);
        // Whichever order Nix lists them in.
        for systems in [[&spec, &main], [&main, &spec]] {
            let systems = systems.map(|s| s.clone());
            assert_eq!(new_system(&systems, &built).as_ref(), Some(&main));
        }
        assert_eq!(new_system(&[], &built), None);
    }

    #[test]
    fn a_recipe_without_input_recipes_still_leaves_its_sources_out() {
        let p = |c: &str, n: &str| format!("/nix/store/{}-{n}", c.repeat(32));
        let (out, src, glibc) = (p("o", "hello"), p("s", "hello.tar.gz"), p("g", "glibc"));
        let builder = p("b", "builder.sh");
        // No input recipes (`[]`) before the sources.
        let drv = format!(
            r#"Derive([("out","{out}","","")],[],["{src}"],"x86_64-linux","/bin/sh",["-e","{builder}"],[("out","{out}"),("src","{src}"),("buildInputs","{glibc}")])"#
        );
        let r = recipe(&drv).unwrap();
        assert_eq!(r.outputs, [("out".to_string(), out.clone())]);
        assert_eq!(r.names, BTreeSet::from([out.clone(), glibc.clone()]));
        // And with input recipes, but no sources.
        let drv = format!(
            r#"Derive([("out","{out}","","")],[("{}",["out"])],[],"x86_64-linux","/bin/sh",[],[("out","{out}"),("buildInputs","{glibc}")])"#,
            p("d", "glibc.drv")
        );
        let r = recipe(&drv).unwrap();
        assert_eq!(r.names, BTreeSet::from([out, glibc]));
    }

    #[test]
    fn compiling_takes_source_code() {
        assert_eq!(
            what_kind(r#"[("name","x"),("src","/nix/store/s")]"#),
            Work::Compile
        );
        let json = r#"[("__json","{\"src\":\"/nix/store/s\"}")]"#;
        assert_eq!(what_kind(json), Work::Compile);
        let local = r#"[("preferLocalBuild","1"),("src","/nix/store/s")]"#;
        assert_eq!(what_kind(local), Work::Small);
        let json = r#"[("__json","{\"preferLocalBuild\":true,\"src\":\"/nix/store/s\"}")]"#;
        assert_eq!(what_kind(json), Work::Small);
        assert_eq!(what_kind(r#"[("text","hi")]"#), Work::Small);
        let fetch = r#"[("outputHash","sha256-x"),("src","/nix/store/s")]"#;
        assert_eq!(what_kind(fetch), Work::Download);
        // VS Code: unpacked and put in place, not compiled.
        let unpacked = r#"[("dontBuild","1"),("src","/nix/store/s")]"#;
        assert_eq!(what_kind(unpacked), Work::Small);
        assert_eq!(what_kind(""), Work::Small);
    }

    #[test]
    fn the_question_depends_on_the_config() {
        let check = Check::sample();
        let t = &check.targets[1];
        let c = command(&Config::File, &check, t, None).join(" ");
        assert!(c.starts_with("nix-build <nixpkgs/nixos> -A system --dry-run -I nixpkgs=https"));
        let c = command(&Config::File, &check, &Target::rebuild(), None).join(" ");
        assert!(!c.contains("-I"));
        let flake = Config::Flake {
            dir: "/cfg".into(),
            name: "pc".into(),
            exact: true,
        };
        let c = command(&flake, &check, &Target::rebuild(), Some("x")).join(" ");
        assert!(c.contains("/cfg#nixosConfigurations.\"x\".config"));
        assert!(!c.contains("--override-input"));
    }

    #[test]
    fn what_stays_is_worked_out_path_by_path() {
        use crate::store::{RawPath, Snapshot};
        let raw = |c: char, n: &str, size, refs: &[(char, &str)]| RawPath {
            came_from: Default::default(),
            name: format!("{}-{n}", c.to_string().repeat(32)),
            nar_size: size,
            registration_time: 0,
            deriver: None,
            references: refs
                .iter()
                .map(|&(c, n)| format!("{}-{n}", c.to_string().repeat(32)))
                .collect(),
        };
        // The fixture runs nixos-system-2 (glibc, firefox 146); the new one
        // keeps glibc and brings firefox 147.
        let l = crate::fixture::loaded();
        let mini = Snapshot::from_raw(
            vec![
                raw(
                    'b',
                    "nixos-system-2",
                    10_000,
                    &[('g', "glibc-2.40"), ('n', "firefox-146.0")],
                ),
                raw('n', "firefox-146.0", 260_000_000, &[('g', "glibc-2.40")]),
                raw('g', "glibc-2.40", 30_000_000, &[]),
                raw(
                    'z',
                    "nixos-system-3",
                    10_000,
                    &[('g', "glibc-2.40"), ('y', "firefox-147.0")],
                ),
                raw('y', "firefox-147.0", 270_000_000, &[('g', "glibc-2.40")]),
            ],
            &[],
        );
        let at = |n: &str| {
            (0..mini.len() as u32)
                .find(|&v| mini.display_name(v) == n)
                .unwrap()
        };
        let out = stays(&l, &mini, at("nixos-system-2"), at("nixos-system-3"));
        // Arrives: the new system and firefox 147; glibc is here already.
        assert_eq!(out.added, 270_010_000);
        // The old system and firefox 146 only system generations keep.
        assert_eq!((out.freed, out.kept), (260_010_000, 0));
        // Unless a `result` keeps firefox 146 too: then it stays.
        let l = crate::fixture::with_firefox_kept_by_a_result();
        let out = stays(&l, &mini, at("nixos-system-2"), at("nixos-system-3"));
        assert_eq!((out.freed, out.kept), (10_000, 260_000_000));
        assert_eq!(out.kept_by, [Category::BuildResults]);
    }

    /// A download none of the caches answered for is named, not taken
    /// for nothing: what it takes and what it needs are unknown.
    #[test]
    fn a_download_no_cache_sized_is_named() {
        let l = crate::fixture::loaded();
        let p = |c: char, n: &str| format!("{}-{n}", c.to_string().repeat(32));
        let (top, tex) = (p('z', "nixos-system-3"), p('x', "texlive-2025"));
        let built = std::collections::BTreeMap::from([(
            top.clone(),
            vec![p('g', "glibc-2.40"), tex.clone()],
        )]);
        let preview = crate::update::Preview::default();
        let cached = std::collections::BTreeMap::new();
        let (made, _) = whole_with(&l, &preview, &built, &top, &cached).unwrap();
        assert_eq!(made.unsized_fetched, ["texlive-2025"]);
        assert!(made.size_leaves_out().unwrap().contains("a download"));
        // Answered for, it's sized.
        let cached = std::collections::BTreeMap::from([(tex, (5_000, vec![]))]);
        let (made, _) = whole_with(&l, &preview, &built, &top, &cached).unwrap();
        assert!(made.unsized_fetched.is_empty());
    }

    #[test]
    fn new_versions_stand_in_for_old_ones() {
        let l = crate::fixture::loaded();
        let size = |n: &str| {
            let s = &l.snapshot;
            let all = 0..s.len() as u32;
            all.filter(|&p| s.display_name(p) == n)
                .map(|p| s.nar_size[p as usize])
                .sum::<u64>()
        };
        let new = |n: &str| vec![format!("/nix/store/{}-{n}", "9".repeat(32))];
        // Both old ones, in two system generations.
        let both = size("firefox-146.0") + size("firefox-145.0");
        assert!(both > 0);
        assert_eq!(replaced(&l, &new("firefox-147.0")).freed, both);
        assert_eq!(replaced(&l, &new("firefox-147.0-man")), Old::default());
        // An old version a `result` keeps too stays.
        let l = crate::fixture::with_old_generation_and_a_result();
        let old = replaced(&l, &new("python3-3.14.0"));
        let python = {
            let s = &l.snapshot;
            let p = (0..s.len() as u32).find(|&p| s.display_name(p) == "python3-3.13.12");
            s.nar_size[p.unwrap() as usize]
        };
        assert_eq!((old.freed, old.kept), (0, python));
        assert_eq!(old.kept_by, [Category::BuildResults]);
        // A path shown by a label of nix-trek's is still what Nix calls it.
        let mut l = crate::fixture::loaded();
        let s = &l.snapshot;
        let all = 0..s.len() as u32;
        let ff: Vec<u32> = all
            .filter(|&p| s.display_name(p) == "firefox-146.0")
            .collect();
        for &p in &ff {
            l.snapshot.rename(p, "firefox (labelled)");
        }
        assert_eq!(replaced(&l, &new("firefox-147.0")).freed, both);
        assert_eq!(replaced(&l, &new("firefox (labelled)")), Old::default());
        assert_eq!(unversioned("gcc-14.3.0-lib"), unversioned("gcc-16.2.0-lib"));
        assert_ne!(unversioned("gcc-14.3.0-lib"), unversioned("gcc-14.3.0"));
    }

    #[test]
    fn an_update_without_its_lock_file_has_no_cost() {
        let flake = Config::Flake {
            dir: "/nonexistent/nix-trek-cost".into(),
            name: "pc".into(),
            exact: true,
        };
        let check = Check::sample_flake();
        let l = crate::fixture::loaded();
        let e = cost(&flake, &check, &check.targets[0], None, &l, None).unwrap_err();
        assert!(e.contains("preview it again"), "{e}");
    }

    /// What the cost found beyond the preview, without what the preview
    /// says already; nothing once it made the preview whole.
    #[test]
    fn what_the_cost_finds_beyond_the_preview() {
        use crate::update::{Change, Preview};
        let change = |name: &str| Change {
            name: name.into(),
            ..Change::default()
        };
        let p = Preview {
            changes: vec![change("firefox"), change("nss")],
            ..Preview::default()
        };
        let mut c = Cost {
            dependencies: vec![change("nss"), change("nspr"), change("icu")],
            ..Cost::default()
        };
        let names = |c: &Cost| -> Vec<(usize, String)> {
            c.beyond(&p)
                .into_iter()
                .map(|(i, d)| (i, d.name.clone()))
                .collect()
        };
        assert_eq!(names(&c), [(1, "nspr".into()), (2, "icu".into())]);
        c.whole = Some(Preview::default());
        assert!(names(&c).is_empty());
    }

    #[test]
    fn there_is_room_or_not() {
        let c = |free| Cost {
            disk_bytes: 10,
            free_bytes: free,
            ..Cost::default()
        };
        assert!(c(None).fits() && c(Some(11)).fits() && !c(Some(9)).fits());
        assert!(free("/").is_some_and(|f| f > 0));
    }

    /// What `nix build --dry-run` says, made up and damaged: a plan or
    /// none, never a panic, and why it can't be believed prints as text.
    #[test]
    fn fuzzed_dry_runs_read_safely() {
        let good = "these 2 derivations will be built:\n  /nix/store/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa-x.drv\n\
                    this path will be fetched (1.50 MiB download, 0.50 GiB unpacked):\n  /nix/store/b-y\n\
                    warning: unable to download 'https://c.org/nix-cache-info': timeout\n";
        let pieces = [
            "  ",
            "\n",
            "(",
            ",",
            "will be built",
            "will be fetched",
            " MiB",
            " download",
            "1e400",
            "NaN",
            "-5",
            "inf",
            "'",
            "/nix-cache-info",
            "warning: unable to download '",
        ];
        let mut rng = crate::fuzz::Rng::new(101);
        for _ in 0..20_000 {
            let said = rng.mutate(good, &pieces);
            let _ = parse(&said);
            if let Some(why) = unasked(&said) {
                assert!(crate::fuzz::safe_to_print(&why), "{said:?}: {why:?}");
            }
            let _ = bytes(&rng.text(&["1", ".5", "e9", " ", "MiB", "TiB", "-", "NaN"], 4));
            let _ = setting(
                &rng.text(&["substituters", " = ", "\n", "x"], 6),
                "substituters",
            );
        }
    }
}
