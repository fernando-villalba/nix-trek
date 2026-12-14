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
) -> Result<Cost, String> {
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
    c.rebuilt = c.rebuilt_names.len();
    for v in [&mut c.compile, &mut c.sources] {
        v.sort();
        v.dedup();
    }
    Ok(c)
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
            was_there: false,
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
