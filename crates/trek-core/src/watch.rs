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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fingerprint(Vec<Option<(SystemTime, u64)>>);

pub struct Watcher {
    paths: Vec<PathBuf>,
}

impl Watcher {
    pub fn new(db_path: &Path) -> Watcher {
        let mut paths = vec![
            db_path.to_path_buf(),
            PathBuf::from(format!("{}-wal", db_path.display())),
            PathBuf::from("/nix/var/nix/gcroots"),
            PathBuf::from("/nix/var/nix/gcroots/auto"),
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
        Watcher { paths }
    }

    pub fn fingerprint(&self) -> Fingerprint {
        Fingerprint(
            self.paths
                .iter()
                .map(|p| {
                    // symlink_metadata: a profile switch replaces the link
                    // itself, which gives it a new modification time.
                    let m = std::fs::symlink_metadata(p).ok()?;
                    Some((m.modified().ok()?, m.len()))
                })
                .collect(),
        )
    }
}
