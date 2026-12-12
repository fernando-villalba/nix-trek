//! Noticing that something changed, cheaply.
//!
//! The database is not the only source: a rollback changes a profile link
//! without touching it, and `nix build -o result` of a path that already
//! exists only adds a GC root. So we watch every place that can change on
//! its own. A fingerprint is a handful of `stat` calls, so checking every
//! couple of seconds costs nothing measurable.
//!
//! Running programs come and go without leaving a trace here; their roots
//! are re-read on refresh, and views show when they were read.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use crate::roots::Root;

/// When something last changed, and its size; `None` if it isn't there.
type Stat = Option<(SystemTime, u64)>;

/// Listing roots makes Nix delete links in `gcroots/auto` whose target is
/// gone, which is no change worth reading everything again for. So that
/// folder's own time isn't looked at, nor such links: only the targets that
/// are there. A root added or removed still changes it, during a reading or
/// not.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fingerprint {
    store: Vec<Stat>,
    roots: Vec<Stat>,
    /// Profiles found by the last reading, anywhere: their links and folders.
    profiles: BTreeMap<PathBuf, Stat>,
}

impl Fingerprint {
    /// Profiles the watcher has only now begun to follow are taken as they
    /// are now: they weren't watched while it read. The rest stay as they
    /// were before, so a change during the reading still counts.
    pub fn follow_new(&mut self, now: &Fingerprint) {
        for (p, s) in &now.profiles {
            self.profiles.entry(p.clone()).or_insert(*s);
        }
        self.profiles.retain(|p, _| now.profiles.contains_key(p));
    }
}

pub struct Watcher {
    paths: Vec<PathBuf>,
    roots: Vec<PathBuf>,
    profiles: BTreeSet<PathBuf>,
}

impl Watcher {
    pub fn new(db_path: &Path) -> Watcher {
        let mut paths = vec![
            db_path.to_path_buf(),
            PathBuf::from(format!("{}-wal", db_path.display())),
            PathBuf::from("/nix/var/nix/profiles"),
            PathBuf::from("/run/current-system"),
        ];
        if let Ok(user) = std::env::var("USER") {
            paths.push(PathBuf::from(format!(
                "/nix/var/nix/profiles/per-user/{user}"
            )));
        }
        // Where Nix keeps a new profile of yours: XDG_STATE_HOME, else
        // ~/.local/state.
        let state = std::env::var_os("XDG_STATE_HOME")
            .map(PathBuf::from)
            .or_else(|| Some(PathBuf::from(std::env::var_os("HOME")?).join(".local/state")));
        if let Some(state) = state.filter(|s| s.is_absolute()) {
            paths.push(state.join("nix/profiles"));
        }
        Watcher {
            paths,
            roots: vec![PathBuf::from("/nix/var/nix/gcroots")],
            profiles: BTreeSet::new(),
        }
    }

    /// Watches every profile a reading found, wherever it is (`nix-env -p`,
    /// root's, `nixos-rebuild -p`): a switch or rollback there changes its
    /// link and nothing else.
    pub fn follow(&mut self, roots: &[Root]) {
        self.profiles = roots
            .iter()
            .filter(|r| crate::report::generation_of(&r.kind).is_some())
            .filter_map(|r| crate::roots::profile_of(&r.link))
            .flat_map(|p| {
                let p = Path::new(p);
                [p.to_path_buf(), p.parent().unwrap_or(p).to_path_buf()]
            })
            .collect();
    }

    pub fn fingerprint(&self) -> Fingerprint {
        let mut roots = stat_all(&self.roots);
        roots.extend(auto_root_targets());
        let profiles: Vec<PathBuf> = self.profiles.iter().cloned().collect();
        Fingerprint {
            store: stat_all(&self.paths),
            roots,
            profiles: profiles.iter().cloned().zip(stat_all(&profiles)).collect(),
        }
    }
}

fn stat_all(paths: &[PathBuf]) -> Vec<Stat> {
    let stat = |p: &PathBuf| {
        // symlink_metadata: a profile switch replaces the link itself,
        // which gives it a new modification time.
        let m = std::fs::symlink_metadata(p).ok()?;
        Some((m.modified().ok()?, m.len()))
    };
    paths.iter().map(stat).collect()
}

/// `nix build -o result` registers an indirect root in
/// `/nix/var/nix/gcroots/auto` pointing at the `result` link. Deleting
/// `result` changes nothing in that folder, so watch the links' targets:
/// those that are there, and when each last changed.
fn auto_root_targets() -> Vec<Stat> {
    let Ok(dir) = std::fs::read_dir("/nix/var/nix/gcroots/auto") else {
        return Vec::new();
    };
    let links = dir.filter_map(|e| e.ok());
    let targets: Vec<PathBuf> = links
        .filter_map(|e| std::fs::read_link(e.path()).ok())
        .collect();
    targets_in(&targets)
}

/// The targets that are there, in order.
fn targets_in(targets: &[PathBuf]) -> Vec<Stat> {
    let mut out: Vec<Stat> = targets
        .iter()
        .filter_map(|t| {
            let m = std::fs::symlink_metadata(t).ok()?;
            Some(Some((m.modified().ok()?, m.len())))
        })
        .collect();
    out.sort();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_profile_found_by_a_reading_is_watched_from_then_on() {
        let at = |n: u64| Some((SystemTime::UNIX_EPOCH, n));
        let fp = |profiles: &[(&str, u64)]| Fingerprint {
            store: vec![at(1)],
            roots: vec![at(1)],
            profiles: profiles
                .iter()
                .map(|(p, n)| (PathBuf::from(p), at(*n)))
                .collect(),
        };
        // Taken before the reading, which found /p.
        let mut seen = fp(&[]);
        seen.follow_new(&fp(&[("/p", 1)]));
        assert_eq!(seen, fp(&[("/p", 1)]));
        // Then it's switched: that's a change.
        assert_ne!(seen, fp(&[("/p", 2)]));
        // One already watched that changed while it read still counts.
        let mut seen = fp(&[("/p", 1)]);
        seen.follow_new(&fp(&[("/p", 2)]));
        assert_ne!(seen, fp(&[("/p", 2)]));
    }

    #[test]
    fn a_profile_anywhere_is_followed() {
        let root =
            |link: &str| crate::roots::classify(link, "/nix/store/x".into(), &Default::default());
        let mut w = Watcher::new(Path::new("/nowhere/db.sqlite"));
        w.follow(&[
            root("/home/me/proj/my-shell-2-link"),
            root("/home/me/result"),
        ]);
        let want: BTreeSet<PathBuf> = ["/home/me/proj/my-shell", "/home/me/proj"]
            .map(PathBuf::from)
            .into();
        assert_eq!(w.profiles, want);
    }

    #[test]
    fn links_nix_tidies_away_are_no_change() {
        let dir = std::env::temp_dir().join(format!("trek-auto-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (live, dead) = (dir.join("result"), dir.join("gone"));
        std::fs::write(&live, "").unwrap();
        let before = targets_in(&[live.clone(), dead.clone()]);
        // Nix removed the link to `gone`: only live targets are looked at.
        let after = targets_in(std::slice::from_ref(&live));
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(before, after);
        assert_eq!(after.len(), 1);
    }
}
