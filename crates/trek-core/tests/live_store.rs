//! Checks against the real Nix store on this machine: our answers must match
//! Nix's own commands. Ignored by default (they need Nix and a store); run
//! with `cargo test -- --ignored`.

use std::collections::BTreeSet;
use std::process::Command;
use std::sync::Mutex;

use trek_core::load::load;
use trek_core::roots::Sudo;
use trek_core::store::{LoadOptions, Snapshot, SourceChoice};

/// One test at a time: each runs Nix commands, and a running Nix command
/// is a running program, a root, so one test's commands would change the
/// roots another compares against gc's.
static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

fn one_at_a_time() -> std::sync::MutexGuard<'static, ()> {
    ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner())
}

fn nix_store(args: &[&str]) -> String {
    let out = Command::new("nix-store")
        .args(args)
        .output()
        .expect("run nix-store");
    assert!(
        out.status.success(),
        "nix-store {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap()
}

fn names(s: &Snapshot) -> BTreeSet<String> {
    (0..s.len() as u32)
        .map(|i| s.base_name(i).to_string())
        .collect()
}

fn database() -> Snapshot {
    Snapshot::from_database(&LoadOptions::default().db_path).expect("database")
}

/// `read` (what the database is read with), then `nix` (Nix's own
/// answer), then the database again: a build or gc in between would make
/// the two disagree for no fault of ours. Then it starts over, once.
fn steadily<A, B>(read: impl Fn() -> A, nix: impl Fn() -> B) -> (A, B) {
    for _ in 0..2 {
        let before = names(&database());
        let (a, b) = (read(), nix());
        if names(&database()) == before {
            return (a, b);
        }
    }
    panic!("the store kept changing while it was read");
}

#[test]
#[ignore]
fn database_and_nix_command_agree() {
    let _one = one_at_a_time();
    let (db, cli) = steadily(database, || {
        Snapshot::from_nix_command().expect("nix command")
    });
    let (a, b) = (names(&db), names(&cli));
    let diff: Vec<_> = a.symmetric_difference(&b).take(10).collect();
    assert!(diff.is_empty(), "path sets differ (first 10): {diff:?}");
    for i in 0..db.len() as u32 {
        let name = db.base_name(i);
        let j = cli.lookup(name).unwrap();
        assert_eq!(
            db.nar_size[i as usize], cli.nar_size[j as usize],
            "narSize of {name}"
        );
        let refs = |s: &Snapshot, v: u32| {
            s.refs
                .succ(v)
                .iter()
                .map(|&r| s.base_name(r).to_string())
                .collect::<BTreeSet<_>>()
        };
        assert_eq!(refs(&db, i), refs(&cli, j), "references of {name}");
        let der = |s: &Snapshot, v: u32| {
            let d = s.deriver[v as usize];
            (d != trek_core::graph::NONE).then(|| s.base_name(d).to_string())
        };
        assert_eq!(der(&db, i), der(&cli, j), "deriver of {name}");
    }
}

#[test]
#[ignore]
fn garbage_paths_match_print_garbage() {
    let _one = one_at_a_time();
    let read = || {
        let o = LoadOptions {
            source: SourceChoice::Database,
            ..Default::default()
        };
        load(&o, Sudo::No).expect("load")
    };
    // Roots change while it runs too: a program starting or stopping is a
    // running-program root come or gone, in one reading and not the other.
    // Compare only readings with the same roots either side, by the paths
    // they keep: to a trusted user Nix names each program's root by its
    // pid (`/proc/<pid>/maps -> …`), and nix-store's own pid differs every
    // time it is asked.
    let roots = || -> BTreeSet<String> {
        nix_store(&["--gc", "--print-roots"])
            .lines()
            .filter_map(|l| l.rsplit_once(" -> ").map(|(_, to)| to.to_string()))
            .collect()
    };
    let (loaded, dead) = (0..5)
        .find_map(|_| {
            let before = roots();
            let (loaded, dead) = steadily(read, || nix_store(&["--gc", "--print-dead"]));
            (roots() == before).then_some((loaded, dead))
        })
        .expect("the roots kept changing while they were read");
    assert!(loaded.roots_error.is_none(), "{:?}", loaded.roots_error);
    let ours: BTreeSet<String> = loaded
        .analysis
        .mask
        .iter()
        .enumerate()
        .filter(|(_, m)| **m == 0)
        .map(|(i, _)| loaded.snapshot.full_path(i as u32))
        .collect();
    // gc also deletes stray files in /nix/store that were never registered
    // (stale `.lock` files, a `.check` left by `--rebuild`, interrupted
    // builds). The database cannot know about those, so compare registered
    // paths only. A stray shares its path's hash, so match the whole name.
    let theirs: BTreeSet<String> = dead
        .lines()
        .filter(|l| l.starts_with("/nix/store/"))
        .filter(|l| {
            let found = loaded.snapshot.lookup(l);
            found.is_some_and(|i| loaded.snapshot.full_path(i) == *l)
        })
        .map(str::to_string)
        .collect();
    let only_ours: Vec<_> = ours.difference(&theirs).take(10).collect();
    let only_theirs: Vec<_> = theirs.difference(&ours).take(10).collect();
    assert!(
        only_ours.is_empty() && only_theirs.is_empty(),
        "garbage sets differ: ours {} vs nix {}\nonly ours: {only_ours:?}\nonly nix: {only_theirs:?}",
        ours.len(),
        theirs.len()
    );
}

#[test]
#[ignore]
fn breakdown_adds_up_on_the_real_store() {
    let _one = one_at_a_time();
    let l = load(&LoadOptions::default(), Sudo::No).expect("load");
    let a = &l.analysis;
    let only: u64 = a.categories.iter().map(|c| c.only_bytes).sum();
    assert_eq!(only + a.shared_bytes + a.garbage_bytes, a.total_bytes);
    assert_eq!(a.total_bytes, l.snapshot.total_bytes());
    // Every holder's frees-alone is within all it keeps: what it needs, and
    // the recipes for that.
    let mut marks = trek_core::graph::Marks::new(l.snapshot.len());
    for h in &a.holders {
        let mut keeps = 0;
        marks.reach(&a.gc, &[h.target], |v| {
            keeps += l.snapshot.nar_size[v as usize];
        });
        assert!(
            h.frees_alone_bytes <= keeps,
            "{}",
            l.snapshot.display_name(h.target)
        );
    }
    // Frees-alone sets are disjoint, so they cannot exceed the live total.
    let freed: u64 = a.holders.iter().map(|h| h.frees_alone_bytes).sum();
    assert!(freed <= a.live_bytes);
}

/// What `nix store diff-closures` lists between two store paths, by name.
fn diff_closures(a: &str, b: &str) -> BTreeSet<String> {
    let out = Command::new("nix")
        .args(["store", "diff-closures", a, b])
        .output()
        .expect("run nix store diff-closures");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|l| l.split_once(": ").map(|(n, _)| n.to_string()))
        .collect()
}

#[test]
#[ignore]
fn comparing_generations_names_all_diff_closures_lists() {
    let _one = one_at_a_time();
    let l = load(&LoadOptions::default(), Sudo::No).expect("load");
    let history = trek_core::history::history(&l);
    let Some(system) = history
        .iter()
        .find(|p| p.path == "/nix/var/nix/profiles/system")
    else {
        return;
    };
    let gens = &system.generations;
    let path = |n: u32| {
        let g = gens.iter().find(|g| g.number == n).unwrap();
        l.snapshot.full_path(l.analysis.holders[g.holder].target)
    };
    // Each against the next, and the oldest against each.
    let numbers: Vec<u32> = gens.iter().rev().map(|g| g.number).collect();
    let mut pairs: Vec<(u32, u32)> = numbers.windows(2).map(|w| (w[0], w[1])).collect();
    pairs.extend(numbers.iter().skip(2).map(|&n| (numbers[0], n)));
    for (a, b) in pairs {
        let pair = trek_core::compare::Pair::new(system, a, b).unwrap();
        let p = pair.compare(&l);
        let mut ours: BTreeSet<String> = BTreeSet::new();
        for c in p.changes.iter().chain(&p.more) {
            ours.insert(c.name.clone());
            ours.extend(c.brought.iter().map(|b| b.name.clone()));
        }
        ours.extend(p.rebuilt_names.iter().cloned());
        if p.kernel.is_some() {
            ours.insert("linux".into());
        }
        // Nix cuts a name at its first dash before a non-letter: its
        // `unit-sshd` is our `unit-sshd.service`.
        let covered = |n: &String| ours.iter().any(|o| o == n || o.starts_with(n.as_str()));
        let missing: Vec<_> = diff_closures(&path(a), &path(b))
            .into_iter()
            .filter(|n| !covered(n))
            .collect();
        assert!(
            missing.is_empty(),
            "{a} -> {b}: not on the page: {missing:?}"
        );
    }
}

/// `why a --depends-on b` against `nix why-depends a b`: from the path
/// with the most references, to some of what it needs and some it doesn't,
/// the same answer; each step a reference Nix lists, and no more steps
/// than Nix's chain (which isn't always the shortest).
#[test]
#[ignore]
fn a_route_between_two_paths_matches_why_depends() {
    let _one = one_at_a_time();
    let s = database();
    let mut e = trek_core::explore::Explorer::new(&s);
    // Its closure for each path would take minutes on a big store.
    let Some(from) = (0..s.len() as u32).max_by_key(|&v| s.refs.succ(v).len()) else {
        return;
    };
    let needed = e.closure_list(&s, from);
    let mut targets: Vec<u32> = needed
        .iter()
        .copied()
        .step_by(needed.len() / 12 + 1)
        .collect();
    targets.retain(|&t| t != from);
    let not_needed = (0..s.len() as u32).filter(|v| !needed.contains(v));
    targets.extend(not_needed.take(4));
    for to in targets {
        let (a, b) = (s.full_path(from), s.full_path(to));
        let out = Command::new("nix")
            .args(["--extra-experimental-features", "nix-command"])
            .args(["why-depends", &a, &b])
            .output()
            .expect("run nix why-depends");
        let said = String::from_utf8_lossy(&out.stdout);
        // Nix draws the chain one path a line.
        let steps = said.lines().filter(|l| l.contains("/nix/store/")).count();
        let Some(route) = e.route_between(&s, from, to) else {
            assert_eq!(steps, 0, "{a} → {b}:\n{said}");
            continue;
        };
        assert!(steps > 0 && route.len() <= steps, "{a} → {b}:\n{said}");
        for pair in route.windows(2) {
            let refs = nix_store(&["--query", "--references", &s.full_path(pair[0])]);
            let next = s.full_path(pair[1]);
            assert!(
                refs.lines().any(|r| r == next),
                "{} → {next}",
                s.full_path(pair[0])
            );
        }
    }
}
