//! Loads everything a view needs, with the slow parts in parallel.

use std::time::{Duration, Instant};

use crate::analysis::{Analysis, analyse};
use crate::roots::{Context, Root, Sudo, list_roots};
use crate::store::{LoadOptions, Snapshot};
use crate::system::System;

/// How long each phase took, for `NIX_TREK_TIMINGS=1`.
#[derive(Debug, Clone, Default)]
pub struct Timings {
    pub store: Duration,
    pub roots: Duration,
    pub system: Duration,
    pub analysis: Duration,
    pub total: Duration,
}

pub struct Loaded {
    pub snapshot: Snapshot,
    pub roots: Vec<Root>,
    pub system: System,
    pub analysis: Analysis,
    pub ctx: Context,
    /// Set when the root list could not be read; the analysis then treats
    /// everything as garbage, which is wrong, so views must say so loudly.
    pub roots_error: Option<String>,
    /// True when roots were read through sudo.
    pub roots_elevated: bool,
    /// Why the database read isn't that of the store Nix uses (`--db` a
    /// copy, or another store's): the roots and a cleanup's `nix store gc`
    /// are this one's, so there can be no cleanup.
    pub other_store: Option<String>,
    /// When each source was read (Unix seconds). The sources are read in
    /// parallel, not atomically: a build or a process exit in between can
    /// make them disagree slightly. Running-program roots go stale fastest.
    pub store_read_at: u64,
    pub roots_read_at: u64,
    pub timings: Timings,
}

impl Loaded {
    /// Number of roots Nix hid from us.
    pub fn hidden_roots(&self) -> usize {
        self.roots.iter().filter(|r| r.hidden).count()
    }

    /// Whether sudo can name the programs Nix hides: Nix only names them
    /// where it can read `/proc` (Linux). On macOS, even as root, it says
    /// `{lsof}`.
    pub fn can_name_programs(&self) -> bool {
        self.ctx.read_proc
    }

    /// Whether what an open `nix shell` or `nix develop` only has on its
    /// PATH counts as in use. Nix finds that in `/proc` (Linux); on macOS it
    /// sees only open files, so a cleanup can delete it
    /// (`cleanup::OPEN_SHELLS`).
    pub fn keeps_open_shells(&self) -> bool {
        self.ctx.read_proc
    }
}

impl Loaded {
    /// Assembles a `Loaded` from parts already in hand (tests, fixtures).
    pub fn from_parts(snapshot: Snapshot, roots: Vec<Root>, system: System) -> Loaded {
        let analysis = analyse(&snapshot, &roots, &system);
        Loaded {
            snapshot,
            roots,
            system,
            analysis,
            ctx: Context::default(),
            roots_error: None,
            roots_elevated: false,
            other_store: None,
            store_read_at: now(),
            roots_read_at: now(),
            timings: Timings::default(),
        }
    }
}

/// Reads the store, the roots and the settings at once, then analyses.
pub fn load(opts: &LoadOptions, sudo_roots: Sudo) -> Result<Loaded, String> {
    let start = Instant::now();
    let (snap, roots, system) = std::thread::scope(|s| {
        let roots = s.spawn(move || {
            let t = Instant::now();
            let at = now();
            (list_roots(sudo_roots), t.elapsed(), at)
        });
        let system = s.spawn(|| {
            let t = Instant::now();
            (System::probe(), t.elapsed())
        });
        let t = Instant::now();
        let at = now();
        let snap = Snapshot::load(opts).map(|mut s| {
            s.name_nixpkgs();
            s
        });
        let snap_time = t.elapsed();
        (
            (snap, snap_time, at),
            roots.join().expect("roots thread panicked"),
            system.join().expect("system thread panicked"),
        )
    });
    let (snapshot, store_time, store_read_at) = (snap.0?, snap.1, snap.2);
    let ((roots, roots_time, roots_read_at), (system, system_time)) = (roots, system);
    let other_store = match snapshot.source {
        Some(crate::store::Source::Database) => other_store(opts, system.store.as_deref())?,
        _ => None,
    };
    let (roots, roots_error) = match roots {
        Ok(r) => (r, None),
        Err(e) => (Vec::new(), Some(e)),
    };
    let t = Instant::now();
    let analysis = analyse(&snapshot, &roots, &system);
    let analysis_time = t.elapsed();
    Ok(Loaded {
        snapshot,
        roots,
        system,
        analysis,
        ctx: Context::detect(),
        roots_error,
        roots_elevated: sudo_roots != Sudo::No,
        other_store,
        store_read_at,
        roots_read_at,
        timings: Timings {
            store: store_time,
            roots: roots_time,
            system: system_time,
            analysis: analysis_time,
            total: start.elapsed(),
        },
    })
}

/// Whether the database read is that of the store Nix uses, whose roots
/// are read and which a cleanup collects. One chosen with `--db` may be a
/// copy, to look at: then only a cleanup is refused. Otherwise nothing
/// would be right, so nothing is read.
fn other_store(opts: &LoadOptions, store: Option<&str>) -> Result<Option<String>, String> {
    let db = opts.db_path.display();
    let theirs = crate::system::store_db(store);
    match theirs {
        Some(d) if crate::system::same(&d, &opts.db_path) => Ok(None),
        _ if opts.db_explicit => Ok(Some(match &theirs {
            Some(d) => format!(
                "it read {db}, not {}, the database of the store Nix uses",
                d.display()
            ),
            None => format!(
                "it read {db}, while Nix uses another store ({})",
                store.unwrap_or_default()
            ),
        })),
        Some(d) => Err(format!(
            "Nix uses the store whose database is {}, not {db}: every number would be wrong. \
             --db {} reads it, or --source nix",
            d.display(),
            d.display()
        )),
        None => Err(format!(
            "Nix is set to use another store ({}), and nix-trek reads {db}: every number would \
             be wrong. --source nix reads the one Nix uses",
            store.unwrap_or_default()
        )),
    }
}

/// Unix seconds now.
pub fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn another_stores_database_is_never_cleaned_up() {
        if std::env::var_os("NIX_STATE_DIR").is_some()
            || std::env::var_os("NIX_STORE_DIR").is_some()
        {
            return;
        }
        let opts = |db: &str, explicit| LoadOptions {
            db_path: db.into(),
            db_explicit: explicit,
            ..LoadOptions::default()
        };
        let ours = crate::store::DEFAULT_DB;
        assert_eq!(other_store(&opts(ours, false), Some("daemon")), Ok(None));
        assert_eq!(other_store(&opts(ours, true), None), Ok(None));
        // A copy, given with --db: it may be looked at, not cleaned up.
        let copy = other_store(&opts("/tmp/copy/db.sqlite", true), Some("auto"));
        assert!(copy.unwrap().unwrap().contains("/tmp/copy/db.sqlite"));
        // Nix pointed at another store: nothing read here would be right.
        let alt = "local?root=/homes/me/alt";
        let e = other_store(&opts(ours, false), Some(alt)).unwrap_err();
        assert!(
            e.contains("--db /homes/me/alt/nix/var/nix/db/db.sqlite"),
            "{e}"
        );
        assert_eq!(
            other_store(
                &opts("/homes/me/alt/nix/var/nix/db/db.sqlite", true),
                Some(alt)
            ),
            Ok(None)
        );
        let e = other_store(&opts(ours, false), Some("ssh-ng://pc")).unwrap_err();
        assert!(e.contains("--source nix"), "{e}");
    }
}
