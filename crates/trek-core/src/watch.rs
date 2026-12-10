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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fingerprint {
    store: Vec<Stat>,
    roots: Vec<Stat>,
}

impl Fingerprint {
    /// Listing roots makes Nix delete links that lead nowhere, which is not
    /// a change worth reading everything again for. So after a reading,
    /// what it found of the roots counts as seen. The store doesn't: what
    /// changed there meanwhile may have been missed.
    pub fn forgive_tidying(&mut self, after: Fingerprint) {
        self.roots = after.roots;
    }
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
        let roots = ["/nix/var/nix/gcroots", "/nix/var/nix/gcroots/auto"];
        Watcher {
            paths,
            roots: roots.map(PathBuf::from).into(),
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
/// `result` changes nothing in that folder, so watch the links' targets too:
/// whether each still exists, and when it last changed.
fn auto_root_targets() -> Vec<Stat> {
    let Ok(dir) = std::fs::read_dir("/nix/var/nix/gcroots/auto") else {
        return Vec::new();
    };
    let mut out: Vec<Stat> = dir
        .filter_map(|e| e.ok())
        .map(|e| {
            let target = std::fs::read_link(e.path()).ok()?;
            let m = std::fs::symlink_metadata(target).ok()?;
            Some((m.modified().ok()?, m.len()))
        })
        .collect();
    out.sort();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tidied_links_are_forgiven_and_a_changed_store_is_not() {
        let at = |n: u64| Some((SystemTime::UNIX_EPOCH, n));
        let fp = |store: u64, roots: u64| Fingerprint {
            store: vec![at(store)],
            roots: vec![at(roots)],
        };
        // Nix tidied the roots during the reading.
        let mut seen = fp(1, 1);
        seen.forgive_tidying(fp(1, 2));
        assert_eq!(seen, fp(1, 2));
        // Something was also built during it: read again.
        let mut seen = fp(1, 1);
        seen.forgive_tidying(fp(5, 2));
        assert_ne!(seen, fp(5, 2));
    }
}
