//! What a rebuild would change: your config as it is now, against the system
//! that is running. Nothing is built or downloaded.
//!
//! NixOS names everything it makes after what goes into it, so the names
//! tell: if the config gives the system that is running, by name, then a
//! rebuild changes nothing, and the same goes for each service and file.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::process::{Command, Stdio};

use serde::{Deserialize, Serialize};

use crate::history::{is_package_name, package};
use crate::installed::{Config, Origin, Origins};
use crate::roots::printable;
use crate::store::{base_name_of, name_of};
use crate::update::{Check, Look, Preview, Target, compare, hashed_name, look};

/// What a rebuild would change besides packages.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Rebuild {
    /// It's what is running already; `None` when there is no telling.
    pub applied: Option<bool>,
    pub pieces: Vec<Piece>,
    /// Files of your flake that Nix leaves out, because Git doesn't know
    /// them: the first `UNKNOWN_LISTED`.
    pub unknown_to_git: Vec<String>,
    /// How many there are in all, listed or not.
    pub unknown_to_git_total: usize,
}

/// How many files Git doesn't know are named; the rest are counted.
pub const UNKNOWN_LISTED: usize = 20;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Piece {
    pub kind: PieceKind,
    /// "sshd.service", "ssh/sshd_config".
    pub name: String,
    pub what: What,
    /// What a rebuild does to a service of your config that changes, if
    /// it's running; `None` when that isn't known, or it's no such thing
    /// (a target, a timer, a mount, a unit only systemd or a package has).
    pub on_change: Option<OnChange>,
}

/// What `switch-to-configuration` does to a running service that changed.
/// One that isn't running isn't started for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OnChange {
    Restart,
    /// `reloadIfChanged`: told to read its settings again, as D-Bus is.
    Reload,
    /// `restartIfChanged = false`, or one that can't be stopped by hand:
    /// left running as it is.
    Nothing,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PieceKind {
    /// Something systemd runs.
    Service,
    /// A file in /etc.
    File,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum What {
    Added,
    Removed,
    Changed,
}

impl Rebuild {
    /// "+ 3 more files Git doesn't know": those not named, when some
    /// aren't.
    pub fn unknown_to_git_more(&self) -> Option<String> {
        let more = self
            .unknown_to_git_total
            .saturating_sub(self.unknown_to_git.len());
        (more > 0).then(|| {
            let n = crate::format::plural(more as u64, "more file", "more files");
            format!("+ {n} Git doesn't know")
        })
    }

    pub fn of(&self, kind: PieceKind) -> impl Iterator<Item = (usize, &Piece)> {
        let all = self.pieces.iter().enumerate();
        all.filter(move |(_, p)| p.kind == kind)
    }
}

/// By name, the store path of each thing. Empty: not known.
type Named = BTreeMap<String, String>;

/// What `preview.nix` says of a whole system.
#[derive(Debug, Default, Deserialize)]
pub(crate) struct Whole {
    system: Option<String>,
    /// NixOS's own units, and those switched off: `/dev/null`.
    units: Named,
    /// Units systemd or a package ships as they are, by name: known only
    /// of a system that is built.
    #[serde(default)]
    shipped: BTreeSet<String>,
    /// Services whose own file, as systemd or a package ships it, says
    /// they can't be stopped by hand: a rebuild leaves them running,
    /// whatever NixOS adds to them. Known only of a system that is built.
    #[serde(default)]
    unstoppable: BTreeSet<String>,
    files: Named,
    /// Its packages, all in one (`sw`).
    #[serde(default)]
    path: Option<String>,
    /// What of a package `sw` links (`environment.pathsToLink`); empty:
    /// not known.
    #[serde(default)]
    links: Vec<String>,
    /// Your config's services (`systemd.services`), by unit name, and what
    /// a rebuild does to each that changes: known only of a config, not of
    /// a system that is built.
    #[serde(default)]
    services: Option<BTreeMap<String, OnChange>>,
}

impl Whole {
    /// Known only by its name.
    pub(crate) fn called(path: &str) -> Whole {
        Whole {
            system: Some(path.into()),
            ..Whole::default()
        }
    }
}

const SYSTEM: &str = "/run/current-system";

pub(crate) fn preview(config: &Config, target: &Target) -> Result<Preview, String> {
    std::thread::scope(|s| {
        let origins = s.spawn(|| crate::installed::read_config(config).ok());
        let next = look(config, &Check::default(), Some(target))
            .map_err(|e| format!("Nix can't read your config: {e}"))?;
        let origins = origins.join().ok().flatten();
        let now = running()?;
        let (unknown, total) = unknown_to_git(config);
        let mut p = difference(now, next, origins.as_ref(), unknown);
        if let Some(r) = &mut p.rebuild {
            r.unknown_to_git_total = total;
        }
        Ok(p)
    })
}

pub(crate) fn difference(
    mut now: Look,
    mut next: Look,
    origins: Option<&Origins>,
    unknown_to_git: Vec<String>,
) -> Preview {
    let path = |l: &Look| l.whole.as_ref().and_then(|w| w.path.clone());
    if path(&now).is_some() && path(&now) == path(&next) {
        // The same packages, whatever their names make of them.
        now.packages = next.packages.clone();
    } else if let Some(w) = &next.whole {
        // Something with nothing `sw` links isn't in any system's `sw`.
        next.packages.retain(|p| linked(p, &w.links));
    }
    for look in [&mut now, &mut next] {
        look.packages = package_names(&look.packages);
        look.user_packages = package_names(&look.user_packages);
    }
    let mut p = compare(&now, &next, origins);
    // Two packages with a program of the same name: the system keeps only
    // one's, and so nothing of the other. NixOS does that itself, so one
    // of its own that isn't there may not be news.
    p.changes
        .retain(|c| c.old.is_some() || !matches!(c.origin, Some(Origin::Nixos { .. })));
    let (mut was, mut will) = (
        now.whole.unwrap_or_default(),
        next.whole.unwrap_or_default(),
    );
    whole_folders(&mut was.files, &mut will.files);
    within_packages(&mut was, &mut will);
    let mut r = Rebuild {
        applied: will.system.as_ref().map(|s| Some(s) == was.system.as_ref()),
        unknown_to_git_total: unknown_to_git.len(),
        unknown_to_git,
        ..Rebuild::default()
    };
    if r.applied == Some(true) {
        // The same system, whatever the comparison makes of its parts.
        p.same += p.changes.len();
        p.changes.clear();
        p.kernel = None;
    } else {
        let none = BTreeSet::new();
        for (kind, was, will, shipped) in [
            (PieceKind::Service, &was.units, &will.units, &was.shipped),
            (PieceKind::File, &was.files, &will.files, &none),
        ] {
            r.pieces.extend(pieces(kind, was, will, shipped));
        }
        // Said only of a service your config has: what a rebuild does to a
        // target or a mount is another matter. Whether a unit can be
        // stopped by hand is read from the running system's: a file a
        // package ships seldom changes that.
        if let Some(services) = &will.services {
            let changed = |p: &&mut Piece| p.kind == PieceKind::Service && p.what == What::Changed;
            for p in r.pieces.iter_mut().filter(changed) {
                p.on_change = services.get(&p.name).map(|o| match o {
                    OnChange::Restart if was.unstoppable.contains(&p.name) => OnChange::Nothing,
                    o => *o,
                });
            }
        }
    }
    p.rebuild = Some(r);
    p
}

/// A file that is a folder of the system's packages on both sides
/// (`terminfo`) changes with them: the packages say it already.
fn within_packages(was: &mut Whole, will: &mut Whole) {
    let (Some(a), Some(b)) = (&was.path, &will.path) else {
        return;
    };
    let within = |v: &str, sw: &str| {
        v.strip_prefix(sw)
            .is_some_and(|r| r.is_empty() || r.starts_with('/'))
    };
    let names: Vec<String> = was
        .files
        .iter()
        .filter(|(n, v)| within(v, a) && will.files.get(*n).is_some_and(|w| within(w, b)))
        .map(|(n, _)| n.clone())
        .collect();
    for n in names {
        was.files.remove(&n);
        will.files.remove(&n);
    }
}

/// NixOS can fill a folder from a pattern, `…-tmpfiles.d/*`: that counts as
/// one thing.
fn whole_folders(was: &mut Named, will: &mut Named) {
    let patterns: Vec<(String, String)> = will
        .iter()
        .filter(|(_, v)| v.contains('*'))
        .map(|(n, v)| (n.clone(), v.clone()))
        .collect();
    for (folder, from) in patterns {
        let within = format!("{folder}/");
        let start = from.split('*').next().unwrap_or_default();
        let here: Vec<String> = was
            .keys()
            .filter(|n| n.starts_with(&within) && !will.contains_key(*n))
            .cloned()
            .collect();
        let same = here.iter().all(|n| was[n].starts_with(start));
        if !here.is_empty() {
            let now = if same {
                from
            } else {
                String::from("other files")
            };
            was.insert(folder, now);
        }
        was.retain(|n, _| !here.contains(n));
    }
}

/// What a unit that is switched off is.
const OFF: &str = "/dev/null";

/// `shipped`: what systemd and packages have of their own, before.
fn pieces(kind: PieceKind, was: &Named, will: &Named, shipped: &BTreeSet<String>) -> Vec<Piece> {
    // Couldn't be read: it can't all be new.
    if was.is_empty() {
        return vec![];
    }
    let names: BTreeSet<&String> = was.keys().chain(will.keys()).collect();
    let what = |name: &String| {
        let ships = shipped.contains(name);
        match (
            was.get(name).map(String::as_str),
            will.get(name).map(String::as_str),
        ) {
            (Some(a), Some(b)) if a == b || b.is_empty() => None,
            // Switched off: it goes if it was there.
            (None, Some(OFF)) => ships.then_some(What::Removed),
            (Some(_), Some(OFF)) => Some(What::Removed),
            // Off, and no longer in the config: systemd's own comes back,
            // and one nobody ships stays not there.
            (Some(OFF), None) => ships.then_some(What::Added),
            // Switched back on: there again.
            (Some(OFF), _) => Some(What::Added),
            // Settings of NixOS's, to add to a unit systemd has, or to
            // take from it.
            (None, Some(_)) | (Some(_), None) if ships => Some(What::Changed),
            (None, _) => Some(What::Added),
            (_, None) => Some(What::Removed),
            (Some(_), Some(_)) => Some(What::Changed),
        }
    };
    // Those have lists of their own: services, and people's packages.
    let listed = |name: &str| name != "systemd/system" && !name.starts_with("profiles/per-user");
    names
        .into_iter()
        .filter(|n| listed(n))
        .filter_map(|n| {
            Some(Piece {
                kind,
                what: what(n)?,
                name: printable(n),
                on_change: None,
            })
        })
        .collect()
}

/// Whether an environment would link anything of a package: always, as
/// far as can be told, unless it's here and has none of `links`.
fn linked(path: &str, links: &[String]) -> bool {
    let p = Path::new(path);
    if links.is_empty() || !p.is_absolute() || !p.exists() {
        return true;
    }
    links
        .iter()
        .any(|l| p.join(l.trim_start_matches('/')).exists())
}

/// Store paths, or names, as names; only those of packages. One without a
/// version is told apart by its hash, as `preview.nix` does.
fn package_names(paths: &[String]) -> Vec<String> {
    paths
        .iter()
        .filter_map(|p| match crate::store::in_store(p) {
            Some(base) => is_package_name(name_of(base)).then(|| hashed_name(base)),
            None => is_package_name(p).then(|| p.clone()),
        })
        .collect()
}

// --- what is running ------------------------------------------------------------

/// The running system, as `preview.nix` would put it.
fn running() -> Result<Look, String> {
    let sys = Path::new(SYSTEM);
    let path = std::fs::canonicalize(sys).map_err(|e| format!("{SYSTEM}: {e}"))?;
    let sw = std::fs::canonicalize(sys.join("sw")).ok();
    let mut out = Look {
        packages: references(&sys.join("sw"))?,
        whole: Some(Whole {
            path: sw.map(|p| p.to_string_lossy().into_owned()),
            ..Whole::called(&path.to_string_lossy())
        }),
        ..Look::default()
    };
    system_parts(sys, &mut out, &|p| packages_in(p).ok());
    Ok(out)
}

/// The store paths an environment's packages are, with Home Manager's
/// opened up, as `history::package_paths` has them.
fn packages_in(env: &Path) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    for p in references(env)? {
        match name_of(base_name_of(&p)) == "home-manager-path" {
            true => out.extend(references(Path::new(&p))?),
            false => out.push(p),
        }
    }
    Ok(out)
}

/// Everything about a built system that its own folder says. `refs` gives
/// the store paths something points at.
pub(crate) fn system_parts(
    sys: &Path,
    out: &mut Look,
    refs: &dyn Fn(&Path) -> Option<Vec<String>>,
) {
    kernel_and_people(sys, out, refs);
    let w = out.whole.get_or_insert_default();
    read_units(&sys.join("etc/systemd/system"), w);
    read_files(&sys.join("etc"), "", &mut w.files);
}

/// What a system's folder says about its kernel, its version and people's
/// own packages: a few links, quick to read.
pub(crate) fn kernel_and_people(
    sys: &Path,
    out: &mut Look,
    refs: &dyn Fn(&Path) -> Option<Vec<String>>,
) {
    let kernel = std::fs::canonicalize(sys.join("kernel")).ok();
    let kernel = kernel.as_deref().and_then(Path::to_str);
    out.kernel = kernel.map(|k| package(name_of(base_name_of(k))).1);
    let version = std::fs::read_to_string(sys.join("nixos-version"));
    out.version = version.unwrap_or_default().trim().into();
    let users = std::fs::read_dir(sys.join("etc/profiles/per-user"));
    let users = users.into_iter().flatten().flatten();
    let packages: Vec<String> = users.filter_map(|u| refs(&u.path())).flatten().collect();
    out.user_packages = package_names(&packages);
}

/// The store paths something in the store points at.
fn references(path: &Path) -> Result<Vec<String>, String> {
    let path = std::fs::canonicalize(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let out = Command::new("nix-store")
        .args(["--query", "--references"])
        .arg(&path)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("could not run nix-store: {e}"))?;
    if !out.status.success() {
        return Err(printable(String::from_utf8_lossy(&out.stderr).trim()));
    }
    let own = path.to_string_lossy();
    let lines = String::from_utf8_lossy(&out.stdout).into_owned();
    Ok(lines
        .lines()
        .filter(|l| *l != own)
        .map(String::from)
        .collect())
}

/// The units NixOS made, each a store path of its own, and those switched
/// off (`/dev/null`); and, by name, the ones systemd and other packages
/// ship as they are, and of their services those that can't be stopped by
/// hand.
fn read_units(dir: &Path, w: &mut Whole) {
    let (out, shipped) = (&mut w.units, &mut w.shipped);
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        // `foo.service.d` has NixOS's additions to somebody else's unit.
        let (name, link) = match name.strip_suffix(".d") {
            Some(n) => (n.to_string(), e.path().join("overrides.conf")),
            None => (name, e.path()),
        };
        let Ok(to) = std::fs::read_link(&link) else {
            continue;
        };
        let to = to.to_string_lossy();
        // Directly, or through a unit NixOS made of it.
        if std::fs::canonicalize(&link).is_ok_and(|c| c == Path::new(OFF)) {
            out.insert(name, OFF.into());
        } else if to.starts_with("/nix/store/") && name_of(base_name_of(&to)).starts_with("unit-") {
            out.insert(name, format!("/nix/store/{}", base_name_of(&to)));
        } else {
            let file = || std::fs::read_to_string(&link).unwrap_or_default();
            if name.ends_with(".service") && unstoppable(&file()) {
                w.unstoppable.insert(name.clone());
            }
            shipped.insert(name);
        }
    }
}

/// Whether a unit's file says it can't be stopped by hand, which
/// switch-to-configuration takes as "leave it running".
fn unstoppable(file: &str) -> bool {
    let mut in_unit = false;
    file.lines().map(str::trim).any(|l| {
        if l.starts_with('[') {
            in_unit = l == "[Unit]";
            return false;
        }
        let Some((key, value)) = l.split_once('=') else {
            return false;
        };
        let yes = ["1", "yes", "true", "on"].contains(&value.trim().to_ascii_lowercase().as_str());
        in_unit && matches!(key.trim(), "RefuseManualStop" | "X-OnlyManualStart") && yes
    })
}

/// The links of a system's `etc`, at any depth, and where they point.
fn read_files(dir: &Path, within: &str, out: &mut Named) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = format!("{within}{}", e.file_name().to_string_lossy());
        match std::fs::read_link(e.path()) {
            Ok(to) => {
                out.insert(name, to.to_string_lossy().into_owned());
            }
            Err(_) if e.path().is_dir() => read_files(&e.path(), &format!("{name}/"), out),
            // What says who owns a file.
            Err(_) => {}
        }
    }
}

/// Nix takes a flake's files from Git, and says nothing about the ones Git
/// doesn't know: the first `UNKNOWN_LISTED` of them, and how many there
/// are.
fn unknown_to_git(config: &Config) -> (Vec<String>, usize) {
    let Config::Flake { dir, .. } = config else {
        return (vec![], 0);
    };
    // What Nix fails to find is the flake's to say, not this hint's.
    let Ok(Some(folder)) = crate::flake::folder(dir) else {
        return (vec![], 0);
    };
    let mut git = Command::new("git");
    git.arg("-C")
        .arg(&folder)
        .args(["-c", "core.fsmonitor=false"])
        // -z: names as they are, not quoted the way Git quotes them.
        .args(["ls-files", "-z", "--others", "--exclude-standard"])
        .args(["--", "*.nix"])
        .stdin(Stdio::null());
    // A root-owned /etc/nixos, read as you: Git refuses it otherwise.
    crate::flake::trust_repo(&mut git, dir);
    let out = git.output();
    let Some(out) = out.ok().filter(|o| o.status.success()) else {
        return (vec![], 0);
    };
    let files = String::from_utf8_lossy(&out.stdout).into_owned();
    let files: Vec<&str> = files.split('\0').filter(|f| !f.is_empty()).collect();
    let listed = files.iter().take(UNKNOWN_LISTED).map(|f| printable(f));
    (listed.collect(), files.len())
}

/// A built system's setup: each of NixOS's services ("sshd.service") and
/// files in /etc ("/etc/ssh/sshd_config"), with what it points at. Read
/// from its links, so quick. Empty for what isn't a NixOS system.
pub fn setup(sys: &Path) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    if !sys.join("nixos-version").exists() {
        return out;
    }
    let mut w = Whole::default();
    read_units(&sys.join("etc/systemd/system"), &mut w);
    let mut files = Named::new();
    read_files(&sys.join("etc"), "", &mut files);
    out.extend(w.units);
    out.extend(files.into_iter().map(|(n, to)| (format!("/etc/{n}"), to)));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_git_doesnt_know_are_named_as_they_are() {
        let dir = std::env::temp_dir().join(format!("trek-not-in-git-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let ok = Command::new("git")
            .arg("-C")
            .arg(&dir)
            .args(["init", "-q"])
            .status()
            .is_ok_and(|s| s.success());
        assert!(ok, "git init");
        std::fs::create_dir_all(dir.join("hosts")).unwrap();
        for f in ["flake.nix", "café.nix", "my host.nix", "notes.txt"] {
            std::fs::write(dir.join(f), "{}").unwrap();
        }
        let files = |given: &Path| {
            let flake = Config::Flake {
                dir: given.to_string_lossy().into_owned(),
                name: "pc".into(),
                exact: true,
            };
            let (mut files, total) = unknown_to_git(&flake);
            assert_eq!(files.len(), total);
            files.sort();
            files
        };
        let all = ["café.nix", "flake.nix", "my host.nix"];
        assert_eq!(files(&dir), all);
        // Given a folder in the flake, still the flake's own.
        assert_eq!(files(&dir.join("hosts")), all);
        // More than are named: they're counted, and said.
        for i in 0..UNKNOWN_LISTED {
            std::fs::write(dir.join(format!("host{i}.nix")), "{}").unwrap();
        }
        let flake = Config::Flake {
            dir: dir.to_string_lossy().into_owned(),
            name: "pc".into(),
            exact: true,
        };
        let (files, total) = unknown_to_git(&flake);
        assert_eq!((files.len(), total), (UNKNOWN_LISTED, UNKNOWN_LISTED + 3));
        let r = Rebuild {
            unknown_to_git: files,
            unknown_to_git_total: total,
            ..Rebuild::default()
        };
        assert_eq!(
            r.unknown_to_git_more().as_deref(),
            Some("+ 3 more files Git doesn't know")
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn named(all: &[(&str, &str)]) -> Named {
        let all = all.iter();
        all.map(|(a, b)| (a.to_string(), b.to_string())).collect()
    }

    fn system(path: &str, packages: &[&str]) -> Look {
        Look {
            packages: packages.iter().map(|p| p.to_string()).collect(),
            whole: Some(Whole {
                system: Some(path.into()),
                units: named(&[("nginx.service", "a"), ("old.service", "b")]),
                files: named(&[("hosts", "a"), ("systemd/system", "a")]),
                ..Whole::default()
            }),
            ..Look::default()
        }
    }

    #[test]
    fn a_rebuild_changes_services_and_files_too() {
        let store = |n: &str| format!("/nix/store/{}-{n}", "a".repeat(32));
        let now = system("one", &["git-2.51.2"]);
        let (git, jq, script) = (
            store("git-2.51.2"),
            store("jq-1.8.1"),
            store("env-manifest.nix"),
        );
        let mut next = system("two", &[&git, &jq, &script]);
        let w = next.whole.as_mut().unwrap();
        w.units = named(&[("nginx.service", "c"), ("sshd.service", "d")]);
        w.services = Some(services(&[
            ("nginx.service", OnChange::Restart),
            ("dbus.service", OnChange::Reload),
        ]));
        // One that couldn't be worked out says nothing.
        w.files = named(&[("hosts", ""), ("systemd/system", "z"), ("new", "y")]);
        let p = difference(now, next, None, vec![]);
        assert_eq!(p.changes.len(), 1);
        assert_eq!(p.changes[0].name, "jq");
        let r = p.rebuild.unwrap();
        assert_eq!(r.applied, Some(false));
        let got: Vec<_> = r.pieces.iter().map(|p| (p.name.as_str(), p.what)).collect();
        assert_eq!(
            got,
            [
                ("nginx.service", What::Changed),
                ("old.service", What::Removed),
                ("sshd.service", What::Added),
                ("new", What::Added),
            ]
        );
        assert_eq!(r.of(PieceKind::File).count(), 1);
        // nginx is restarted: it doesn't ask to be reloaded.
        assert_eq!(r.pieces[0].on_change, Some(OnChange::Restart));
        assert_eq!(r.pieces[1].on_change, None);
    }

    fn services(of: &[(&str, OnChange)]) -> BTreeMap<String, OnChange> {
        of.iter().map(|(n, o)| (n.to_string(), *o)).collect()
    }

    #[test]
    fn a_rebuild_says_what_it_does_only_to_a_service_of_your_config() {
        let units = |v: &str| {
            named(&[
                ("dbus.service", v),
                ("nginx.service", v),
                ("multi-user.target", v),
                ("systemd-journald.service", v),
            ])
        };
        let with = |known: Option<BTreeMap<String, OnChange>>| {
            let mut now = system("one", &[]);
            now.whole.as_mut().unwrap().units = units("a");
            let mut next = system("two", &[]);
            let w = next.whole.as_mut().unwrap();
            w.units = units("b");
            w.services = known;
            let r = difference(now, next, None, vec![]).rebuild.unwrap();
            r.pieces
                .into_iter()
                .map(|p| (p.name, p.on_change))
                .collect::<BTreeMap<_, _>>()
        };
        let how = with(Some(services(&[
            ("dbus.service", OnChange::Reload),
            ("nginx.service", OnChange::Nothing),
        ])));
        assert_eq!(how["dbus.service"], Some(OnChange::Reload));
        assert_eq!(how["nginx.service"], Some(OnChange::Nothing));
        // A target isn't restarted, and one systemd ships isn't the
        // config's to say.
        assert_eq!(how["multi-user.target"], None);
        assert_eq!(how["systemd-journald.service"], None);
        // Two systems that are built: no telling.
        assert!(with(None).values().all(Option::is_none));
    }

    #[test]
    fn a_service_that_cant_be_stopped_by_hand_is_left_running() {
        let mut now = system("one", &[]);
        let w = now.whole.as_mut().unwrap();
        w.units = named(&[("a.service", "x"), ("b.service", "x")]);
        w.unstoppable = ["a.service".to_string(), "b.service".to_string()].into();
        let mut next = system("two", &[]);
        let w = next.whole.as_mut().unwrap();
        w.units = named(&[("a.service", "y"), ("b.service", "y")]);
        w.services = Some(services(&[
            ("a.service", OnChange::Restart),
            // Reloading comes first, as switch-to-configuration has it.
            ("b.service", OnChange::Reload),
        ]));
        let r = difference(now, next, None, vec![]).rebuild.unwrap();
        let how: Vec<_> = r.pieces.iter().map(|p| p.on_change).collect();
        assert_eq!(how, [Some(OnChange::Nothing), Some(OnChange::Reload)]);
    }

    #[test]
    fn only_the_unit_section_says_it_cant_be_stopped() {
        assert!(unstoppable("[Unit]\nDescription=x\nRefuseManualStop=yes\n"));
        assert!(unstoppable("[Unit]\nX-OnlyManualStart = true\n"));
        assert!(!unstoppable("[Unit]\nRefuseManualStop=no\n"));
        assert!(!unstoppable("[Service]\nRefuseManualStop=yes\n"));
        assert!(!unstoppable("[Unit]\nRefuseManualStart=yes\n"));
    }

    #[test]
    fn a_folder_filled_from_a_pattern_is_one_thing() {
        let was = named(&[
            ("t/a", "/x/a"),
            ("t/b", "/x/b"),
            ("t/mine", "/y"),
            ("u", "/z"),
        ]);
        let with = |from: &str| {
            let (mut was, mut will) = (was.clone(), named(&[("t", from), ("t/mine", "/y")]));
            whole_folders(&mut was, &mut will);
            let all = pieces(PieceKind::File, &was, &will, &BTreeSet::new());
            all.into_iter()
                .map(|p| (p.name, p.what))
                .collect::<Vec<_>>()
        };
        let gone = ("u".to_string(), What::Removed);
        assert_eq!(with("/x/*"), std::slice::from_ref(&gone));
        assert_eq!(with("/new/*"), [("t".to_string(), What::Changed), gone]);
    }

    #[test]
    fn the_same_system_has_nothing_to_change() {
        let p = difference(
            system("one", &["git-2.51.2"]),
            // Nothing of its is in the system, so it looks new.
            system("one", &["git-2.51.2", "empty-1"]),
            None,
            vec![],
        );
        assert!(p.changes.is_empty());
        let r = p.rebuild.unwrap();
        assert!(r.applied == Some(true) && r.pieces.is_empty());
        // A config with a problem: no telling.
        let mut next = system("", &[]);
        next.whole.as_mut().unwrap().system = None;
        let p = difference(system("one", &[]), next, None, vec![]);
        assert_eq!(p.rebuild.unwrap().applied, None);
        // Nor when the system can't be read: it isn't all new.
        let none = BTreeSet::new();
        assert!(pieces(PieceKind::File, &Named::new(), &named(&[("a", "b")]), &none).is_empty());
    }

    #[test]
    fn the_same_sw_has_the_same_packages() {
        let store = |n: &str| format!("/nix/store/{}-{n}", "a".repeat(32));
        let with_sw = |packages: &[&str], sw: &str| {
            let mut l = system("one", &[]);
            l.packages = packages.iter().map(|p| store(p)).collect();
            l.whole.as_mut().unwrap().path = Some(sw.into());
            l
        };
        // What `sw` refers to, and what the config lists: python's manual
        // is an output of its own, and a theme brings others along.
        let now = with_sw(
            &[
                "python3-3.13.12",
                "python3.13-3.13.12-doc",
                "gtk-engine-murrine-0.98.2",
            ],
            "sw1",
        );
        let mut next = with_sw(&["python3-3.13.12", "arc-theme-20221218"], "sw1");
        next.whole.as_mut().unwrap().system = Some("two".into());
        let p = difference(now, next, None, vec![]);
        assert!(p.changes.is_empty(), "{:?}", p.changes);
        assert_eq!(p.rebuild.unwrap().applied, Some(false));
    }

    #[test]
    fn a_folder_of_the_packages_is_said_by_them() {
        let with = |sw: &str| Whole {
            path: Some(sw.into()),
            files: named(&[
                ("terminfo", &format!("{sw}/share/terminfo")),
                ("dbus-1", &format!("/nix/store/x-dbus-{sw}")),
            ]),
            ..Whole::default()
        };
        let (mut was, mut will) = (
            with("/nix/store/a-system-path"),
            with("/nix/store/b-system-path"),
        );
        within_packages(&mut was, &mut will);
        let all = pieces(PieceKind::File, &was.files, &will.files, &BTreeSet::new());
        let got: Vec<_> = all.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(got, ["dbus-1"]);
    }

    #[test]
    fn a_package_sw_links_nothing_of_isnt_new() {
        let dir = std::env::temp_dir().join(format!("trek-sw-links-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("fonts/share/fonts")).unwrap();
        std::fs::create_dir_all(dir.join("tool/bin")).unwrap();
        let links = ["/bin".to_string(), "/share/icons".to_string()];
        let at = |n: &str| dir.join(n).to_string_lossy().into_owned();
        assert!(!linked(&at("fonts"), &links));
        assert!(linked(&at("tool"), &links));
        // Not built yet, or no telling: it may be.
        assert!(linked(&at("missing"), &links));
        assert!(linked(&at("fonts"), &[]));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_unit_switched_off_goes_rather_than_comes() {
        let shipped: BTreeSet<String> = ["sleep.target", "dbus.service"].map(String::from).into();
        let was = named(&[
            ("nginx.service", "a"),
            ("rfkill.service", OFF),
            ("dbus.service", "d"),
        ]);
        let will = named(&[
            ("nginx.service", "a"),
            // Switched off: a unit systemd has, and one nobody has.
            ("sleep.target", OFF),
            ("gone.service", OFF),
            // Off, as before.
            ("rfkill.service", OFF),
            // NixOS's settings for a unit systemd has, new.
            ("bluetooth.service", "b"),
        ]);
        let mut shipped_too = shipped.clone();
        shipped_too.insert("bluetooth.service".into());
        let all = pieces(PieceKind::Service, &was, &will, &shipped_too);
        let got: Vec<_> = all.iter().map(|p| (p.name.as_str(), p.what)).collect();
        assert_eq!(
            got,
            [
                ("bluetooth.service", What::Changed),
                // NixOS's settings go; systemd's own unit stays.
                ("dbus.service", What::Changed),
                ("sleep.target", What::Removed),
            ]
        );
        // On again.
        let all = pieces(
            PieceKind::Service,
            &was,
            &named(&[("rfkill.service", "r")]),
            &shipped,
        );
        assert!(
            all.iter()
                .any(|p| p.name == "rfkill.service" && p.what == What::Added)
        );
        // Off, then gone from the config: a unit nobody ships stays not
        // there; systemd's own is there again.
        let was = named(&[("old.service", OFF), ("sleep.target", OFF)]);
        let all = pieces(PieceKind::Service, &was, &Named::new(), &shipped);
        let got: Vec<_> = all.iter().map(|p| (p.name.as_str(), p.what)).collect();
        assert_eq!(got, [("sleep.target", What::Added)]);
    }

    #[test]
    fn units_are_read_as_nixos_links_them() {
        let dir = std::env::temp_dir().join(format!("trek-units-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("dbus.service.d")).unwrap();
        let link = |to: &str, at: &str| std::os::unix::fs::symlink(to, dir.join(at)).unwrap();
        let store = |n: &str| format!("/nix/store/{}-{n}", "a".repeat(32));
        link("/dev/null", "sleep.target");
        link(&store("systemd-258/example/basic.target"), "basic.target");
        let dbus = store("unit-dbus.service");
        link(
            &format!("{dbus}/dbus.service"),
            "dbus.service.d/overrides.conf",
        );
        // Shipped, and saying it can't be stopped by hand.
        let tmpfiles = dir.join("tmpfiles.txt");
        std::fs::write(&tmpfiles, "[Unit]\nRefuseManualStop=yes\n[Service]\n").unwrap();
        link(tmpfiles.to_str().unwrap(), "systemd-tmpfiles-setup.service");
        let mut w = Whole::default();
        read_units(&dir, &mut w);
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(
            w.units,
            named(&[("dbus.service", &dbus), ("sleep.target", OFF)])
        );
        let tmpfiles = "systemd-tmpfiles-setup.service".to_string();
        assert_eq!(
            w.shipped,
            ["basic.target".to_string(), tmpfiles.clone()].into()
        );
        assert_eq!(w.unstoppable, [tmpfiles].into());
    }

    #[test]
    fn a_path_without_a_version_is_told_apart_by_its_hash() {
        let paths = [
            "/nix/store/aaaaaaaabbbbbbbbccccccccdddddddd-chromium-libsecret".to_string(),
            "/nix/store/eeeeeeeeffffffffgggggggghhhhhhhh-git-2.51.2".to_string(),
        ];
        assert_eq!(
            package_names(&paths),
            ["chromium-libsecret#aaaaaaaa", "git-2.51.2"]
        );
    }
}
