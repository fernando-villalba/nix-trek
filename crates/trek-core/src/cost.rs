//! What a rebuild or an update would take: what there is to download, and
//! what no cache has, so that this machine would have to compile it. Nix
//! knows: it's asked to build the system without doing it.

use std::collections::BTreeSet;
use std::process::Command;

use serde::Serialize;

use crate::installed::{Config, base};
use crate::load::Loaded;
use crate::roots::{Category, printable};
use crate::store::name_of;
use crate::update::{Check, Kind, Target};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Cost {
    pub download_bytes: u64,
    /// What that comes to once it's unpacked.
    pub disk_bytes: u64,
    /// About how much of that is still there once the old generations are
    /// deleted, and what it replaces with them. `None`: no telling.
    pub after_cleanup_bytes: Option<u64>,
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
    /// Whether there is room for it, as far as is known.
    pub fn fits(&self) -> bool {
        self.free_bytes.is_none_or(|f| f > self.disk_bytes)
    }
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
    let recipe = |d: &String| std::fs::read_to_string(d).unwrap_or_default();
    let mut c = Cost {
        download_bytes: plan.download,
        disk_bytes: plan.unpacked,
        downloads: plan.fetched.len(),
        // Your own edits add things far more than they replace them.
        after_cleanup_bytes: (target.kind != Kind::Rebuild)
            .then(|| plan.unpacked.saturating_sub(replaced(here, &plan.fetched))),
        free_bytes: free("/nix/store"),
        ..Cost::default()
    };
    for drv in &plan.built {
        let name = || printable(name_of(base(drv)).trim_end_matches(".drv"));
        match what_kind(&recipe(drv)) {
            Work::Compile => c.compile.push(name()),
            Work::Download => c.sources.push(name()),
            Work::Small => c.written += 1,
        }
    }
    (c.dependencies, c.rebuilt_names) = arriving(here, &plan);
    c.whole = preview.and_then(|p| whole(here, &plan, p));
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
) -> Option<crate::update::Preview> {
    use crate::store::{RawPath, Snapshot};
    use std::collections::{BTreeMap, VecDeque};
    let s = &here.snapshot;
    let running = s.lookup(here.system.current_system.as_deref()?)?;
    let base = |p: &str| p.trim_start_matches("/nix/store/").to_string();
    // What would be built: each output, and what its recipe names.
    let mut built: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut top = None;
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
            top = r
                .outputs
                .iter()
                .find(|(o, _)| o == "out")
                .map(|(_, p)| base(p));
        }
    }
    let top = top?;
    let fetched = cached(&plan.fetched);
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
    let mut queue = VecDeque::from([top.clone()]);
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
            (None, Some(r)) => (0, r.clone()),
            (None, None) => (0, vec![]),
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
    let (old, new) = (mini.lookup(s.base_name(running))?, mini.lookup(&top)?);
    let mut p = preview.clone();
    crate::compare::dependencies(&mini, old, new, &mut p);
    Some(p)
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
    // Every string, in order; and where each list starts and ends.
    let mut strings: Vec<String> = Vec::new();
    let mut lists: Vec<(usize, usize)> = Vec::new();
    let mut open: Vec<usize> = Vec::new();
    let mut chars = text.strip_prefix("Derive(")?.chars();
    while let Some(c) = chars.next() {
        match c {
            '[' => open.push(strings.len()),
            ']' => lists.push((open.pop()?, strings.len())),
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
    // Top-level lists close in order: outputs, inputs, sources, args, env.
    let tops: Vec<(usize, usize)> = {
        let mut t: Vec<(usize, usize)> = Vec::new();
        for &(a, b) in &lists {
            t.retain(|&(x, y)| !(a <= x && y <= b));
            t.push((a, b));
        }
        t
    };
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
    let base = |p: &str| p.trim_start_matches("/nix/store/").to_string();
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

/// What would arrive, by package, against what the running system has.
fn arriving(here: &Loaded, plan: &Plan) -> (Vec<crate::update::Change>, Vec<String>) {
    use std::collections::BTreeMap;
    let s = &here.snapshot;
    let mut now: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let running = here
        .system
        .current_system
        .as_deref()
        .and_then(|p| s.lookup(p));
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
    let built = (plan.built.iter()).map(|d| (name_of(base(d)).trim_end_matches(".drv"), None));
    let fetched = plan.fetched.iter().map(|p| (name_of(base(p)), Some(p)));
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
    let mut caches: Vec<&str> = said
        .lines()
        .filter_map(|l| l.strip_prefix("warning: unable to download '"))
        .filter_map(|l| l.split_once('\'')?.0.strip_suffix("/nix-cache-info"))
        .collect();
    caches.dedup();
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

/// What the new versions stand in for: the same things, in other versions,
/// that only system generations keep.
fn replaced(here: &Loaded, fetched: &[String]) -> u64 {
    let new: BTreeSet<String> = fetched
        .iter()
        .map(|p| unversioned(name_of(base(p))))
        .collect();
    let system = Category::SystemGenerations.bit();
    let running = Category::RunningPrograms.bit();
    let s = &here.snapshot;
    (0..s.len() as u32)
        // Programs exit; at the latest when it restarts.
        .filter(|&p| here.analysis.mask[p as usize] & !running == system)
        .filter(|&p| !s.is_derivation(p) && new.contains(&unversioned(s.display_name(p))))
        .map(|p| s.nar_size[p as usize])
        .sum()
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
        assert_eq!(replaced(&l, &new("firefox-147.0")), both);
        assert_eq!(replaced(&l, &new("firefox-147.0-man")), 0);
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
}
