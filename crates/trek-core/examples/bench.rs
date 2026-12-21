//! Measures nix-trek's engine on a synthetic store of any size, read
//! through the real database reader:
//!
//!     cargo run --release -p trek-core --example bench -- 100000
//!
//! Builds a SQLite file with Nix's schema in a temporary folder (paths with
//! realistic fan-out: most refer to a few basics, some to many), then times
//! the database read and the analysis, and prints peak memory.

use std::time::Instant;

use rusqlite::Connection;
use trek_core::analysis::analyse;
use trek_core::roots::{Context, classify};
use trek_core::store::Snapshot;
use trek_core::system::System;

fn main() {
    // As the app runs: its memory is what's measured.
    trek_core::history::memory_pools();
    let n: usize = std::env::args()
        .nth(1)
        .and_then(|a| a.parse().ok())
        .unwrap_or(100_000);
    let mode = std::env::args().nth(2);
    let dir = std::env::temp_dir().join(format!("nix-trek-bench-{n}"));
    std::fs::create_dir_all(&dir).unwrap();
    let db = dir.join("db.sqlite");
    match mode.as_deref() {
        Some("measure") => return measure(n, &db),
        Some("heap") => return app_heap(n, &db),
        _ => {}
    }
    build(n, &dir, &db);
    // Measure in fresh processes, so building the file does not count
    // towards peak memory; and the app's heap in one of its own, as
    // counting every allocation slows the threads that time.
    let run = |mode: &str| {
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args([n.to_string(), mode.into()])
            .status()
            .unwrap();
        status.code().unwrap_or(1)
    };
    let code = match run("measure") {
        0 => run("heap"),
        failed => failed,
    };
    let _ = std::fs::remove_dir_all(&dir);
    std::process::exit(code);
}

/// Of the newest 300 paths, every third is a system generation, each made
/// from another release of NixOS (as when updating every week for two
/// years); the rest are a project's `result`.
fn name(n: usize, i: usize) -> String {
    match generation(n, i) {
        Some(k) => format!(
            "/nix/store/{i:032}-nixos-system-bench-{}.{:02}.2026{:02}{:02}.abcdef0",
            20 + k / 10,
            k % 10 + 1,
            k % 12 + 1,
            k % 28 + 1
        ),
        None => format!("/nix/store/{i:032}-{}", package(n, i)),
    }
}

/// A package's store name, as a real store's look: each package in a few
/// outputs (`-dev`, `-man`), and in two versions, an older and a newer;
/// one in ten with no version at all (a unit file, a wrapper). Were every
/// path a package of its own, naming them would look free.
fn package(n: usize, i: usize) -> String {
    const WORDS: [&str; 20] = [
        "glibc",
        "gcc",
        "python3.12-requests",
        "perl5.40.0-URI",
        "gtk+3",
        "libxml2",
        "openssl",
        "systemd",
        "bash",
        "coreutils",
        "util-linux",
        "libX11",
        "mesa",
        "nodejs",
        "rustc",
        "ghostty",
        "zlib",
        "curl",
        "unit-foo.service",
        "wrapper",
    ];
    const OUTPUTS: [&str; 3] = ["", "-dev", "-man"];
    // Three outputs a package, each package twice: n / 6 packages.
    let slot = i / OUTPUTS.len();
    let packages = (n / 6).max(1);
    let family = slot % packages;
    let word = WORDS[family % WORDS.len()];
    let name = match family / WORDS.len() {
        0 => word.to_string(),
        k => format!("{word}-x{k}"),
    };
    if word == "unit-foo.service" || word == "wrapper" {
        return name;
    }
    let version = slot / packages;
    let output = OUTPUTS[i % OUTPUTS.len()];
    format!("{name}-1.{version}.{}{output}", family % 7)
}

/// Which system generation path `i` is, counting from 0, if it is one.
fn generation(n: usize, i: usize) -> Option<usize> {
    let first = n.saturating_sub(300);
    (i >= first && i.is_multiple_of(3)).then(|| (i - first) / 3)
}

fn build(n: usize, dir: &std::path::Path, db: &std::path::Path) {
    let _ = std::fs::remove_file(db);
    std::fs::write(dir.join("schema"), "10").unwrap();

    let t = Instant::now();
    let mut conn = Connection::open(db).unwrap();
    conn.execute_batch(
        "PRAGMA journal_mode = WAL;
         CREATE TABLE ValidPaths (id integer primary key autoincrement not null, path text unique not null,
           hash text not null, registrationTime integer not null, deriver text, narSize integer,
           ultimate integer, sigs text, ca text);
         CREATE TABLE Refs (referrer integer not null, reference integer not null, primary key (referrer, reference));
         CREATE TABLE DerivationOutputs (drv integer not null, id text not null, path text not null, primary key (drv, id));",
    )
    .unwrap();
    let mut seed: u64 = 42;
    let mut rand = move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    let tx = conn.transaction().unwrap();
    {
        let mut ins = tx.prepare("INSERT INTO ValidPaths (id, path, hash, registrationTime, narSize, sigs) VALUES (?1, ?2, '', 0, ?3, 'cache.nixos.org-1:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef012345==')").unwrap();
        let mut refs = tx
            .prepare("INSERT OR IGNORE INTO Refs VALUES (?1, ?2)")
            .unwrap();
        let mut edges = 0usize;
        for i in 0..n {
            let size = 1_000 + rand() % 5_000_000;
            ins.execute(rusqlite::params![i as i64 + 1, name(n, i), size as i64])
                .unwrap();
            if i == 0 {
                continue;
            }
            // Most paths refer to a handful of basics (low ids) and a few
            // neighbours; a tenth are "big" (environments, systems).
            let k = if rand() % 10 == 0 { 40 } else { 6 };
            for _ in 0..k {
                let target = if rand() % 2 == 0 {
                    rand() as usize % 50.min(i)
                } else {
                    rand() as usize % i
                };
                refs.execute(rusqlite::params![i as i64 + 1, target as i64 + 1])
                    .unwrap();
                edges += 1;
            }
        }
        eprintln!("built a store of {n} paths and ~{edges} references");
    }
    tx.commit().unwrap();
    drop(conn);
    eprintln!("(setup took {:?})", t.elapsed());
}

fn measure(n: usize, db: &std::path::Path) {
    let t = Instant::now();
    let snap = Snapshot::from_database(db).unwrap();
    let read = t.elapsed();

    let (roots, sys) = roots_and_system(n, db);
    let t = Instant::now();
    let a = analyse(&snap, &roots, &sys);
    let analysis = t.elapsed();
    let t = Instant::now();
    let i = trek_core::analysis::impact(&snap, &a, 10);
    let impact = t.elapsed();

    println!(
        "{n} paths, {} refs: database read {read:?} · analysis {analysis:?} · one impact query {impact:?}",
        snap.refs.edge_count()
    );
    println!(
        "live {} · garbage {} · holders {} · impact held_by {}",
        a.live_paths,
        a.garbage_paths,
        a.holders.len(),
        i.held_by.len()
    );
    // Browsing: what the biggest root needs, and why a widely used path
    // (the one most referred to) is here.
    let current = vec![false; a.holders.len()];
    let t = Instant::now();
    let mut e = trek_core::explore::Explorer::new(&snap);
    let explorer = t.elapsed();
    let top = a.holders.first().map(|h| h.target).unwrap_or(0);
    let t = Instant::now();
    let deps = e.dependencies(&snap, top);
    let needs = t.elapsed();
    let popular = (0..snap.len() as u32)
        .max_by_key(|&v| snap.preds().succ(v).len())
        .unwrap_or(0);
    let t = Instant::now();
    let w = e.why(&snap, &a, &current, popular);
    let why = t.elapsed();
    let t = Instant::now();
    let (hits, _) = trek_core::explore::search(&snap, &a, "lib", 500);
    let search = t.elapsed();
    println!(
        "explorer setup {explorer:?} · needs of the biggest root {needs:?} ({} deps) · why of the most used path {why:?} ({} users) · search {search:?} ({} hits)",
        deps.len(),
        w.direct_users.len(),
        hits.len()
    );
    let live = heap::live();
    heap::reset_peak();
    let t = Instant::now();
    let sh = trek_core::sharing::sharing(&snap, &a);
    println!(
        "sharing map {:?} ({} roots, {} groups; heap {:.1} MiB live before, {:.1} MiB more at its peak, {:.1} MiB kept)",
        t.elapsed(),
        a.holders.len(),
        sh.groups.len(),
        live as f64 / 1048576.0,
        (heap::peak() - live) as f64 / 1048576.0,
        (heap::live() - live) as f64 / 1048576.0,
    );
    let peak = heap::ever();
    // Counting is done: what follows runs on threads, which would wait on
    // one another's counts, as the app's don't.
    heap::stop();
    drop((a, sh));
    let l = trek_core::load::Loaded::from_parts(snap, roots, sys);
    let t = Instant::now();
    let h = trek_core::history::history(&l);
    let history = t.elapsed();
    let t = Instant::now();
    let n = trek_core::insights::insights(&l, &h).len();
    let gens: usize = h.iter().map(|p| p.generations.len()).sum();
    println!(
        "history {history:?} · insights {:?} ({gens} generations, {n} insights)",
        t.elapsed()
    );
    // What the app works out before its first frame with data, beside the
    // above.
    let t = Instant::now();
    let choices = trek_core::cleanup::choices(&l, &h);
    let groups = trek_core::cleanup::groups(&l, &h, &choices);
    let cleanup = t.elapsed();
    let t = Instant::now();
    let projects = trek_core::projects::projects(&l);
    println!(
        "cleanup choices and groups {cleanup:?} ({} groups) · projects {:?} ({} projects)",
        groups.groups.len(),
        t.elapsed(),
        projects.len()
    );
    // Why's "every route", from the biggest root to the most used path.
    let t = Instant::now();
    let routes = trek_core::routes::all(&l.snapshot, top, popular);
    println!(
        "every route from the biggest root to the most used path {:?} ({} routes)",
        t.elapsed(),
        routes.map_or("no".into(), |r| r.count_words())
    );
    println!(
        "peak memory: {} (heap peak {:.1} MiB)",
        peak_rss(),
        peak as f64 / 1048576.0
    );
}

/// ~300 roots, the newest paths, as generations and results are; and a
/// NixOS whose newest generation runs.
fn roots_and_system(n: usize, db: &std::path::Path) -> (Vec<trek_core::roots::Root>, System) {
    // A project's link is a real one, in a folder of its own: only those
    // are a project's.
    let ctx = Context::default();
    let projects = std::fs::canonicalize(db.parent().unwrap()).unwrap();
    let roots: Vec<_> = (n.saturating_sub(300)..n)
        .map(|i| {
            let link = match generation(n, i) {
                Some(k) => format!("/nix/var/nix/profiles/system-{}-link", k + 1),
                None => {
                    let dir = projects.join(format!("p{i}"));
                    let link = dir.join("result");
                    std::fs::create_dir_all(&dir).unwrap();
                    let _ = std::fs::remove_file(&link);
                    std::os::unix::fs::symlink(name(n, i), &link).unwrap();
                    link.to_string_lossy().into_owned()
                }
            };
            classify(&link, name(n, i), &ctx)
        })
        .collect();
    // The newest generation runs.
    let newest = (0..n).rev().find(|&i| generation(n, i).is_some());
    let mut roots = roots;
    if let Some(i) = newest {
        roots.push(classify("/run/current-system", name(n, i), &ctx));
    }
    let sys = System {
        os: "linux".into(),
        nixos: true,
        nix_version: None,
        nix_command_enabled: true,
        flakes_enabled: true,
        keep_derivations: true,
        keep_outputs: false,
        auto_optimise_store: false,
        store_optimised: false,
        is_root: false,
        current_system: newest.map(|i| name(n, i)),
        booted_system: None,
        reboot_pending: false,
        boot: None,
        menu_behind: false,
        store: None,
        notes: vec![],
    };
    (roots, sys)
}

/// What the app keeps, and the most it holds at once, before its first
/// frame with data: the reading, its analysis, the history and what's
/// worked out from it, then the sharing map. Every allocation counted.
fn app_heap(n: usize, db: &std::path::Path) {
    let snap = Snapshot::from_database(db).unwrap();
    let (roots, sys) = roots_and_system(n, db);
    let l = trek_core::load::Loaded::from_parts(snap, roots, sys);
    let h = trek_core::history::history(&l);
    let choices = trek_core::cleanup::choices(&l, &h);
    let insights = trek_core::insights::insights(&l, &h);
    let groups = trek_core::cleanup::groups(&l, &h, &choices);
    let projects = trek_core::projects::projects(&l);
    let sh = trek_core::sharing::sharing(&l.snapshot, &l.analysis);
    println!(
        "the app's reading, history and sharing map: heap peak {:.1} MiB, {:.1} MiB kept",
        heap::ever() as f64 / 1048576.0,
        heap::live() as f64 / 1048576.0,
    );
    drop((l, h, choices, insights, groups, projects, sh));
}

fn peak_rss() -> String {
    // getrusage: ru_maxrss is bytes on macOS, KiB on Linux.
    // SAFETY: rusage is plain numbers, all zero is a valid value.
    let mut u: libc::rusage = unsafe { std::mem::zeroed() };
    // SAFETY: getrusage only fills the struct it is given.
    unsafe { libc::getrusage(libc::RUSAGE_SELF, &mut u) };
    let bytes = if cfg!(target_os = "macos") {
        u.ru_maxrss as u64
    } else {
        u.ru_maxrss as u64 * 1024
    };
    trek_core::format::bytes(bytes)
}

/// Counts heap bytes, to see what one phase allocates.
mod heap {
    use std::alloc::{GlobalAlloc, Layout, System};
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};

    static LIVE: AtomicUsize = AtomicUsize::new(0);
    static PEAK: AtomicUsize = AtomicUsize::new(0);
    static EVER: AtomicUsize = AtomicUsize::new(0);
    static OFF: AtomicBool = AtomicBool::new(false);

    struct Counting;

    unsafe impl GlobalAlloc for Counting {
        unsafe fn alloc(&self, l: Layout) -> *mut u8 {
            if OFF.load(Relaxed) {
                // SAFETY: forwarded unchanged to the system allocator.
                return unsafe { System.alloc(l) };
            }
            let now = LIVE.fetch_add(l.size(), Relaxed) + l.size();
            PEAK.fetch_max(now, Relaxed);
            EVER.fetch_max(now, Relaxed);
            // SAFETY: forwarded unchanged to the system allocator.
            unsafe { System.alloc(l) }
        }
        unsafe fn realloc(&self, p: *mut u8, l: Layout, new: usize) -> *mut u8 {
            if OFF.load(Relaxed) {
                // SAFETY: forwarded unchanged to the system allocator.
                return unsafe { System.realloc(p, l, new) };
            }
            let now = LIVE.fetch_add(new, Relaxed) + new;
            PEAK.fetch_max(now, Relaxed);
            EVER.fetch_max(now, Relaxed);
            LIVE.fetch_sub(l.size(), Relaxed);
            // SAFETY: forwarded unchanged to the system allocator.
            unsafe { System.realloc(p, l, new) }
        }
        unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
            if OFF.load(Relaxed) {
                // SAFETY: forwarded unchanged to the system allocator.
                return unsafe { System.dealloc(p, l) };
            }
            LIVE.fetch_sub(l.size(), Relaxed);
            // SAFETY: forwarded unchanged to the system allocator.
            unsafe { System.dealloc(p, l) }
        }
    }

    #[global_allocator]
    static A: Counting = Counting;

    pub fn live() -> usize {
        LIVE.load(Relaxed)
    }
    pub fn peak() -> usize {
        PEAK.load(Relaxed)
    }
    /// The most ever allocated at once in this run.
    pub fn ever() -> usize {
        EVER.load(Relaxed)
    }
    /// Stops counting: the counts after are not read.
    pub fn stop() {
        OFF.store(true, Relaxed);
    }
    pub fn reset_peak() {
        PEAK.store(LIVE.load(Relaxed), Relaxed);
    }
}
