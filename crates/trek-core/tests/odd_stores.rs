//! Stores nobody would make on purpose: every document the CLI prints is
//! made from each without a panic, and in time.

use std::time::{Duration, Instant};

use trek_core::explore::Explorer;
use trek_core::load::Loaded;
use trek_core::report;
use trek_core::roots::{Context, Root, classify};
use trek_core::store::{RawPath, Snapshot};

const B32: &[u8] = b"0123456789abcdfghijklmnpqrsvwxyz";

fn base(n: u64, name: &str) -> String {
    let mut h = [b'0'; 32];
    let mut n = n;
    for c in h.iter_mut().rev() {
        *c = B32[(n % 32) as usize];
        n /= 32;
    }
    format!("{}-{name}", String::from_utf8(h.to_vec()).unwrap())
}

fn path(base: &str, size: u64, refs: &[&str]) -> RawPath {
    RawPath {
        came_from: Default::default(),
        name: base.into(),
        nar_size: size,
        registration_time: 1_700_000_000,
        deriver: None,
        references: refs.iter().map(|r| r.to_string()).collect(),
    }
}

fn root(link: &str, target: &str) -> Root {
    classify(link, format!("/nix/store/{target}"), &Context::default())
}

fn store(paths: Vec<RawPath>, roots: Vec<Root>) -> Loaded {
    let mut system = trek_core::fixture::system();
    system.current_system = None;
    system.booted_system = None;
    Loaded::from_parts(Snapshot::from_raw(paths, &[]), roots, system)
}

/// Every document of every command about the store and path `p`, and how
/// long they took.
fn every_doc(l: &Loaded, p: u32) -> Duration {
    let t = Instant::now();
    let _ = report::status(l);
    let _ = report::roots_doc(l);
    let _ = report::paths_doc(l, false, None);
    let _ = report::paths_doc(l, true, Some(3));
    let mut e = Explorer::new(&l.snapshot);
    let _ = report::why_doc(l, &mut e, p, &[]).with_all_routes(l);
    let _ = report::impact_doc(l, p);
    let _ = report::closure_doc(l, &mut e, p, false);
    let _ = report::closure_doc(l, &mut e, p, true);
    t.elapsed()
}

#[test]
fn a_chain_200000_deep_under_one_root() {
    let chain: Vec<String> = (0..200_000)
        .map(|i| base(10 + i, &format!("lib{i}-1.{i}")))
        .collect();
    let paths = chain
        .iter()
        .enumerate()
        .map(|(i, c)| {
            let next: Vec<&str> = chain.get(i + 1).map(String::as_str).into_iter().collect();
            path(c, 10, &next)
        })
        .collect();
    let l = store(paths, vec![root("/homes/alice/src/deep/result", &chain[0])]);
    assert_eq!(l.analysis.garbage_bytes, 0);
    let last = l.snapshot.lookup(chain.last().unwrap()).unwrap();
    let mut e = Explorer::new(&l.snapshot);
    let why = report::why_doc(&l, &mut e, last, &[]);
    // The route is the whole chain, root first.
    assert_eq!(why.shortest_route.len(), 200_000);
    every_doc(&l, last);
}

/// One path that 50,000 roots keep: each root is described once, not
/// once for every other (which took seconds a document, and minutes in a
/// test build).
#[test]
fn one_path_kept_by_50000_roots() {
    let g = base(1, "glibc-2.40");
    let users: Vec<String> = (0..50_000)
        .map(|i| base(10 + i, &format!("user{i}-1.0")))
        .collect();
    let mut paths = vec![path(&g, 30_000_000, &[])];
    paths.extend(users.iter().map(|u| path(u, 100, &[&g])));
    let roots = (users.iter().enumerate())
        .map(|(i, u)| root(&format!("/homes/alice/src/p{i}/result"), u))
        .collect();
    let l = store(paths, roots);
    assert_eq!(l.analysis.garbage_bytes, 0);
    let took = every_doc(&l, l.snapshot.lookup(&g).unwrap());
    assert!(took < Duration::from_secs(20), "{took:?}");
}

/// Made-up homes live under /homes, never /home: on a Mac /home is an
/// automount, and the app looks at a root's link on disk, so every test
/// path under it waits on the automounter (it made the tests 4× slower).
#[test]
fn made_up_homes_are_not_under_home() {
    let crates = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut found = Vec::new();
    let mut dirs = vec![crates];
    while let Some(dir) = dirs.pop() {
        for e in std::fs::read_dir(&dir).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                dirs.push(p);
            } else if p.extension().is_some_and(|x| x == "rs") {
                let text = std::fs::read_to_string(&p).unwrap();
                found.extend(
                    (text.lines().enumerate())
                        .filter(|(_, l)| l.contains(concat!("/ho", "me/")))
                        .map(|(i, _)| format!("{}:{}", p.display(), i + 1)),
                );
            }
        }
    }
    assert!(found.is_empty(), "use /homes/ instead: {found:#?}");
}
