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

use std::path::{Path, PathBuf};
use std::time::SystemTime;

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
}

pub struct Watcher {
    paths: Vec<PathBuf>,
    roots: Vec<PathBuf>,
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
        if let Some(home) = std::env::var_os("HOME") {
            paths.push(PathBuf::from(home).join(".local/state/nix/profiles"));
        }
        Watcher {
            paths,
            roots: vec![PathBuf::from("/nix/var/nix/gcroots")],
        }
    }

    pub fn fingerprint(&self) -> Fingerprint {
        let mut roots = stat_all(&self.roots);
        roots.extend(auto_root_targets());
        Fingerprint {
            store: stat_all(&self.paths),
            roots,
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
