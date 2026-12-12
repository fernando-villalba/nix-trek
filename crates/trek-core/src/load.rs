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

/// Unix seconds now.
pub fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}
