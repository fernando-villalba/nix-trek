//! nix-trek's engine doing what nix-tree does before its first screen:
//! read the store as the app does (store, roots, analysis), take every path
//! the given paths need, and work out each one's size with everything it
//! needs. `scripts/bench.sh` times it against nix-tree's app.
//!
//!     closures <store path>...
//!
//! `CLOSURES_PRINT=1` prints each path and its size, to check them against
//! `nix path-info -rS`.

use std::time::Instant;

use trek_core::explore::Explorer;
use trek_core::load::load;
use trek_core::roots::Sudo;
use trek_core::store::LoadOptions;

fn main() {
    let t0 = Instant::now();
    let l = load(&LoadOptions::default(), Sudo::No).expect("read the store");
    let loaded = t0.elapsed();
    let snap = &l.snapshot;
    let mut e = Explorer::new(snap);
    let mut inside = vec![false; snap.len()];
    for a in std::env::args().skip(1) {
        // A link outside the store (a profile, `result`) is followed to the
        // path it names; a store path is taken as given, as nix-tree takes it.
        let a = if a.starts_with("/nix/store/") {
            a
        } else {
            std::fs::canonicalize(&a)
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or(a)
        };
        let id = snap
            .lookup(&a)
            .unwrap_or_else(|| panic!("not in the store: {a}"));
        for p in e.closure_list(snap, id) {
            inside[p as usize] = true;
        }
    }
    let print = std::env::var_os("CLOSURES_PRINT").is_some();
    let t1 = Instant::now();
    let mut n = 0u64;
    for (p, &yes) in inside.iter().enumerate() {
        if yes {
            let (bytes, _) = e.closure(snap, p as u32);
            if print {
                println!("{}\t{}", snap.full_path(p as u32), bytes);
            }
            // Sizes nobody reads could be left uncomputed.
            std::hint::black_box(bytes);
            n += 1;
        }
    }
    eprintln!(
        "read the store ({} paths) in {:?}; {} sizes with all they need in {:?}",
        snap.len(),
        loaded,
        n,
        t1.elapsed(),
    );
}
