//! Where the space is, and what each root frees alone.
//!
//! Two questions, two techniques:
//!
//! - **Which kinds of root hold each path?** One reachability pass per
//!   category gives every path a bitmask. Mask 0 is garbage; one bit is "only
//!   held by that kind"; two or more is shared. The buckets partition the
//!   store, so they add up to its total by construction.
//! - **What does removing one root free?** A virtual node points at every
//!   root's target; removing root `t` frees the paths `t` dominates, unless
//!   another root reaches `t` itself, when it frees nothing. One dominator
//!   pass answers this for every root at once.
//!
//! Liveness follows gc's own rules, not just references: with
//! `keep-derivations` (the default) a live output keeps its `.drv`; with
//! `keep-outputs` a live `.drv` keeps its outputs.

use crate::graph::{Csr, Marks, NONE, dominators_from, reach_many};
use crate::roots::{Category, Root};
use crate::store::Snapshot;
use crate::system::System;

/// A root: one store path held by one or more links of one kind, removed
/// one way (a generation and `/run/current-system`, a project's links).
#[derive(Debug, Clone)]
pub struct Holder {
    /// The store path the links point at.
    pub target: u32,
    /// Indices into the roots list.
    pub roots: Vec<usize>,
    /// Its links' kind: they are all of one.
    pub category: Category,
    /// What deleting every link in `roots` would let gc delete.
    pub frees_alone_bytes: u64,
    pub frees_alone_paths: u32,
    /// Of what it frees alone, what isn't in its closure: the recipes it
    /// was built from (.drv), which gc keeps with it, and, with
    /// keep-outputs, what they were built from. So frees alone less this is
    /// never more than `closure_bytes`.
    pub recipes_bytes: u64,
    /// The recipes (.drv files) among what it frees alone.
    pub recipes: u32,
    /// The target plus everything it refers to, transitively.
    pub closure_bytes: u64,
    pub closure_paths: u32,
    /// Of that, what something else keeps too, so it doesn't free.
    pub shares_bytes: u64,
    /// The target is also kept alive by another root, so removing these
    /// links frees nothing.
    pub held_elsewhere: bool,
}

#[derive(Debug, Clone, Copy)]
pub struct CategoryStat {
    pub category: Category,
    /// Space held by this kind of root and no other.
    pub only_bytes: u64,
    pub only_paths: u32,
    /// Number of root links of this kind.
    pub roots: usize,
}

#[derive(Debug)]
pub struct Analysis {
    pub total_bytes: u64,
    pub total_paths: u32,
    pub live_bytes: u64,
    pub live_paths: u32,
    pub garbage_bytes: u64,
    pub garbage_paths: u32,
    /// Held by two or more kinds of root.
    pub shared_bytes: u64,
    pub shared_paths: u32,
    /// Only categories that have at least one root, in display order.
    pub categories: Vec<CategoryStat>,
    /// Sorted by frees-alone, biggest first.
    pub holders: Vec<Holder>,
    /// Per store path: which categories hold it. 0 means garbage.
    pub mask: Vec<u8>,
    /// Roots whose target is not a valid store path.
    pub unresolved_roots: Vec<usize>,
    /// Garbage paths, biggest first (at most 200).
    pub biggest_garbage: Vec<u32>,
    /// Shared paths, biggest first (at most 200).
    pub biggest_shared: Vec<u32>,
    /// Per store path: the holder target that frees it alone, or `NONE`.
    pub owner: Vec<u32>,
    /// The graph gc walks (references plus keep-* edges), and its reverse.
    pub gc: Csr,
    pub gc_preds: Csr,
    /// `(target, holder)` for every holder, in that order: the holders at
    /// one path found without looking through them all (`holders_at`).
    by_target: Vec<(u32, u32)>,
}

/// The graph gc walks: references plus the keep-* edges.
pub fn gc_graph(snap: &Snapshot, sys: &System) -> Csr {
    let n = snap.len();
    // What each .drv builds, as a lookup from drv to its outputs.
    let outputs = if sys.keep_outputs {
        let mut pairs = snap.drv_outputs.clone();
        pairs.sort_unstable();
        pairs
    } else {
        Vec::new()
    };
    Csr::from_fn(n, |v, push| {
        for &w in snap.refs.succ(v) {
            push(w);
        }
        if sys.keep_derivations && snap.deriver[v as usize] != NONE {
            push(snap.deriver[v as usize]);
        }
        if !outputs.is_empty() {
            let i = outputs.partition_point(|&(d, _)| d < v);
            for &(d, o) in &outputs[i..] {
                if d != v {
                    break;
                }
                push(o);
            }
        }
    })
}

pub fn analyse(snap: &Snapshot, roots: &[Root], sys: &System) -> Analysis {
    let n = snap.len();
    let gc = gc_graph(snap, sys);

    // Group root links by the store path they hold and their kind: what
    // one way of removing them removes. A profile's generation and a
    // ./result at the same system are two roots, as deleting the one
    // leaves the other (until 2026-12-16 they were one, which no single
    // action could remove, so its "frees alone" was nobody's).
    let mut unresolved_roots = Vec::new();
    let mut by_target: std::collections::HashMap<(u32, Category), Vec<usize>> = Default::default();
    for (i, r) in roots.iter().enumerate() {
        match snap.lookup(&r.target) {
            Some(t) => by_target.entry((t, r.kind.category())).or_default().push(i),
            None => unresolved_roots.push(i),
        }
    }
    let mut holders: Vec<Holder> = by_target
        .into_iter()
        .map(|((target, category), links)| Holder {
            target,
            category,
            roots: links,
            frees_alone_bytes: 0,
            frees_alone_paths: 0,
            recipes_bytes: 0,
            recipes: 0,
            closure_bytes: 0,
            closure_paths: 0,
            shares_bytes: 0,
            held_elsewhere: false,
        })
        .collect();
    // Deterministic before the final sort.
    holders.sort_by_key(|h| (h.target, h.category));
    // How many roots point at each path.
    let mut roots_at = vec![0u8; n];
    for h in &holders {
        let c = &mut roots_at[h.target as usize];
        *c = c.saturating_add(1);
    }

    // Category masks.
    let mut mask = vec![0u8; n];
    let mut marks = Marks::new(n);
    let mut categories = Vec::new();
    for cat in Category::ALL {
        // Each link counts for its own kind: a build result pointing at a
        // profile's path is held by both.
        let starts: Vec<u32> = holders
            .iter()
            .filter(|h| h.category == cat)
            .map(|h| h.target)
            .collect();
        if starts.is_empty() {
            continue;
        }
        let bit = cat.bit();
        marks.reach(&gc, &starts, |v| mask[v as usize] |= bit);
        let links = roots.iter().filter(|r| r.kind.category() == cat).count();
        categories.push(CategoryStat {
            category: cat,
            only_bytes: 0,
            only_paths: 0,
            roots: links,
        });
    }

    let mut a = Analysis {
        total_bytes: 0,
        total_paths: n as u32,
        live_bytes: 0,
        live_paths: 0,
        garbage_bytes: 0,
        garbage_paths: 0,
        shared_bytes: 0,
        shared_paths: 0,
        categories,
        holders: Vec::new(),
        mask: Vec::new(),
        unresolved_roots,
        biggest_garbage: Vec::new(),
        biggest_shared: Vec::new(),
        owner: Vec::new(),
        gc: Csr::default(),
        gc_preds: Csr::default(),
        by_target: Vec::new(),
    };
    let mut garbage = Vec::new();
    let mut shared = Vec::new();
    for v in 0..n {
        let size = snap.nar_size[v];
        a.total_bytes += size;
        let m = mask[v];
        if m == 0 {
            a.garbage_bytes += size;
            a.garbage_paths += 1;
            garbage.push(v as u32);
            continue;
        }
        a.live_bytes += size;
        a.live_paths += 1;
        if m.count_ones() > 1 {
            a.shared_bytes += size;
            a.shared_paths += 1;
            shared.push(v as u32);
        } else if let Some(stat) = a.categories.iter_mut().find(|c| c.category.bit() == m) {
            stat.only_bytes += size;
            stat.only_paths += 1;
        }
    }
    // The 200 biggest, ties in store order, without sorting the rest.
    let biggest = |mut v: Vec<u32>| {
        let key = |&p: &u32| (std::cmp::Reverse(snap.nar_size[p as usize]), p);
        if v.len() > 200 {
            v.select_nth_unstable_by_key(200, key);
            v.truncate(200);
        }
        v.sort_unstable_by_key(key);
        v
    };
    a.biggest_garbage = biggest(garbage);
    a.biggest_shared = biggest(shared);

    // Frees alone: dominators from a virtual root over every holder target.
    let s = n as u32;
    let mut is_target = vec![false; n];
    for h in &holders {
        is_target[h.target as usize] = true;
    }
    let targets: Vec<u32> = holders.iter().map(|h| h.target).collect();
    let preds = gc.reversed();
    let dom = dominators_from(&gc, &preds, &targets);

    // A target is "free" when nothing but its own links keeps it: every live
    // path that refers to it is itself only reachable through it. (Live
    // referrers can be dominated by the target: with keep-outputs and
    // keep-derivations, an output and its .drv point at each other.)
    let dominated_by = |mut p: u32, t: u32| -> bool {
        loop {
            if p == t {
                return true;
            }
            if p == s || p == NONE {
                return false;
            }
            p = dom.idom[p as usize];
        }
    };
    // And only one root points at it: two (a generation and a ./result)
    // each leave it to the other, so neither frees it, nor what it alone
    // keeps.
    let free_target: Vec<bool> = (0..n)
        .map(|v| {
            is_target[v]
                && roots_at[v] == 1
                && preds
                    .succ(v as u32)
                    .iter()
                    .all(|&p| mask[p as usize] == 0 || dominated_by(p, v as u32))
        })
        .collect();
    let mut owner = vec![NONE; n + 1];
    for &v in dom.rpo.iter().skip(1) {
        let d = dom.idom[v as usize];
        owner[v as usize] = if d == s {
            if free_target[v as usize] { v } else { NONE }
        } else {
            owner[d as usize]
        };
    }
    let mut frees = vec![(0u64, 0u32); n];
    let mut recipes = vec![0u32; n];
    for v in 0..n {
        let o = owner[v];
        if o != NONE {
            frees[o as usize].0 += snap.nar_size[v];
            frees[o as usize].1 += 1;
            if snap.is_derivation(v as u32) {
                recipes[o as usize] += 1;
            }
        }
    }
    // Every holder's closure, in one walk per 64 of them.
    let mut closures = vec![(0u64, 0u32, 0u64); holders.len()];
    reach_many(&snap.refs, &targets, |first, v, mut bits| {
        let size = snap.nar_size[v as usize];
        while bits != 0 {
            let i = first + bits.trailing_zeros() as usize;
            bits &= bits - 1;
            let (bytes, paths, shares) = &mut closures[i];
            *bytes += size;
            *paths += 1;
            // What it frees alone also counts recipes and, with
            // keep-outputs, what it was built from, which aren't in here:
            // so what it shares is counted, not taken from the rest.
            if owner[v as usize] != targets[i] {
                *shares += size;
            }
        }
    });
    for (h, &(bytes, paths, shares)) in holders.iter_mut().zip(&closures) {
        h.held_elsewhere = !free_target[h.target as usize];
        (h.frees_alone_bytes, h.frees_alone_paths) = frees[h.target as usize];
        h.closure_bytes = bytes;
        h.closure_paths = paths;
        h.shares_bytes = shares;
        h.recipes = recipes[h.target as usize];
        // What it frees of its closure is what no one else keeps of it.
        h.recipes_bytes = h.frees_alone_bytes.saturating_sub(bytes - shares);
    }
    holders.sort_by(|a, b| {
        b.frees_alone_bytes
            .cmp(&a.frees_alone_bytes)
            .then(b.closure_bytes.cmp(&a.closure_bytes))
            .then(a.target.cmp(&b.target))
            .then(a.category.cmp(&b.category))
    });
    let mut by_target: Vec<(u32, u32)> = (holders.iter().enumerate())
        .map(|(i, h)| (h.target, i as u32))
        .collect();
    by_target.sort_unstable();
    a.by_target = by_target;
    a.holders = holders;
    a.mask = mask;
    owner.truncate(n);
    a.owner = owner;
    a.gc = gc;
    a.gc_preds = preds;
    a
}

impl Analysis {
    /// The holders whose target is `t`, in the order of `holders`. A few
    /// at most (one a kind of root), found without a look at the others:
    /// asked once a holder, a look through all of them would take
    /// seconds with tens of thousands of roots.
    pub fn holders_at(&self, t: u32) -> impl Iterator<Item = usize> + '_ {
        let from = self.by_target.partition_point(|&(x, _)| x < t);
        self.by_target[from..]
            .iter()
            .take_while(move |&&(x, _)| x == t)
            .map(|&(_, i)| i as usize)
    }

    /// The other kinds of root that keep a holder's target too. Empty when
    /// only roots of its own kind keep it.
    pub fn also_kept_by(&self, h: &Holder) -> Vec<Category> {
        Category::from_bits(self.mask[h.target as usize] & !h.category.bit()).collect()
    }
}

impl Holder {
    /// Whether its links are of this kind.
    pub fn is(&self, c: Category) -> bool {
        self.category == c
    }

    /// The shape it is drawn with: a generation's `◉` or a root's `◆`.
    pub fn shape(&self, roots: &[Root]) -> crate::roots::Shape {
        crate::roots::Shape::of(self.roots.iter().map(|&r| &roots[r]))
    }
}

/// What keeps one store path alive, and what removing those holders frees.
#[derive(Debug, Clone)]
pub struct Impact {
    pub path: u32,
    /// Nothing keeps it; gc would delete it.
    pub garbage: bool,
    /// Indices into `Analysis::holders` whose closure contains the path.
    pub held_by: Vec<usize>,
    /// Paths that refer to it directly (its direct users): the live ones
    /// first, then the garbage, each biggest first, as `why` lists them.
    pub direct_users: Vec<u32>,
    /// How many of `direct_users`, the last ones, are garbage.
    pub garbage_users: u32,
    /// What gc could delete if every holder in `held_by` were removed. An
    /// estimate of GC impact only: it says nothing about what a rebuild of
    /// your configuration would keep.
    pub frees_bytes: u64,
    pub frees_paths: u32,
    pub closure_bytes: u64,
    pub closure_paths: u32,
}

/// Answers "what keeps this alive, and what would removing that free?"
pub fn impact(snap: &Snapshot, a: &Analysis, path: u32) -> Impact {
    let n = snap.len();
    let mut marks = Marks::new(n);
    // Everything that can reach the path (including itself).
    let mut upstream = vec![false; n];
    marks.reach(&a.gc_preds, &[path], |v| upstream[v as usize] = true);
    let held_by: Vec<usize> = a
        .holders
        .iter()
        .enumerate()
        .filter(|(_, h)| upstream[h.target as usize])
        .map(|(i, _)| i)
        .collect();
    let mut direct_users: Vec<u32> = Vec::new();
    let mut garbage_users = 0;
    // Direct users are referrers, so walk the reverse of references.
    for &p in a.gc_preds.succ(path) {
        if p == path || snap.refs.succ(p).binary_search(&path).is_err() {
            continue;
        }
        direct_users.push(p);
        if a.mask[p as usize] == 0 {
            garbage_users += 1;
        }
    }
    direct_users.sort_by_key(|&p| {
        let size = snap.nar_size[p as usize];
        (a.mask[p as usize] == 0, std::cmp::Reverse(size))
    });

    // Liveness without the holders that reach this path.
    let remaining: Vec<u32> = a
        .holders
        .iter()
        .enumerate()
        .filter(|(i, _)| held_by.binary_search(i).is_err())
        .map(|(_, h)| h.target)
        .collect();
    let mut still_live = vec![false; n];
    marks.reach(&a.gc, &remaining, |v| still_live[v as usize] = true);
    let (mut frees_bytes, mut frees_paths) = (0u64, 0u32);
    for v in 0..n {
        if a.mask[v] != 0 && !still_live[v] {
            frees_bytes += snap.nar_size[v];
            frees_paths += 1;
        }
    }
    let (mut closure_bytes, mut closure_paths) = (0u64, 0u32);
    marks.reach(&snap.refs, &[path], |v| {
        closure_bytes += snap.nar_size[v as usize];
        closure_paths += 1;
    });
    Impact {
        path,
        garbage: a.mask[path as usize] == 0,
        held_by,
        direct_users,
        garbage_users,
        frees_bytes,
        frees_paths,
        closure_bytes,
        closure_paths,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::roots::{Context, classify};
    use crate::store::RawPath;

    fn name(c: char, n: &str) -> String {
        format!("{}-{n}", c.to_string().repeat(32))
    }

    fn path(c: char, n: &str, size: u64, refs: &[(char, &str)]) -> RawPath {
        RawPath {
            came_from: Default::default(),
            name: name(c, n),
            nar_size: size,
            registration_time: 0,
            deriver: None,
            references: refs.iter().map(|&(c, n)| name(c, n)).collect(),
        }
    }

    fn sys() -> System {
        System {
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
            current_system: None,
            booted_system: None,
            reboot_pending: false,
            boot: None,
            menu_behind: false,
            store: None,
            notes: vec![],
        }
    }

    fn root(link: &str, c: char, n: &str) -> Root {
        classify(
            link,
            format!("/nix/store/{}", name(c, n)),
            &Context::default(),
        )
    }

    /// Two system generations share glibc; one profile also uses glibc; one
    /// path is garbage.
    fn fixture() -> (Snapshot, Vec<Root>) {
        let snap = Snapshot::from_raw(
            vec![
                path('a', "system-1", 10, &[('g', "glibc"), ('o', "old-app")]),
                path('b', "system-2", 10, &[('g', "glibc"), ('n', "new-app")]),
                path('o', "old-app", 100, &[('g', "glibc")]),
                path('n', "new-app", 200, &[('g', "glibc")]),
                path('g', "glibc", 1000, &[]),
                path('p', "profile", 5, &[('g', "glibc"), ('r', "ripgrep")]),
                path('r', "ripgrep", 50, &[]),
                path('d', "garbage-thing", 7000, &[]),
            ],
            &[],
        );
        let roots = vec![
            root("/nix/var/nix/profiles/system-1-link", 'a', "system-1"),
            root("/nix/var/nix/profiles/system-2-link", 'b', "system-2"),
            root("/run/current-system", 'b', "system-2"),
            root(
                "/homes/u/.local/state/nix/profiles/profile-4-link",
                'p',
                "profile",
            ),
        ];
        (snap, roots)
    }

    #[test]
    fn breakdown_adds_up() {
        let (snap, roots) = fixture();
        let a = analyse(&snap, &roots, &sys());
        assert_eq!(a.total_bytes, 8375);
        assert_eq!(a.garbage_bytes, 7000);
        assert_eq!(a.garbage_paths, 1);
        // glibc is held by both system generations and the profile.
        assert_eq!(a.shared_bytes, 1000);
        let only: u64 = a.categories.iter().map(|c| c.only_bytes).sum();
        assert_eq!(only + a.shared_bytes + a.garbage_bytes, a.total_bytes);
        let sys_only = a
            .categories
            .iter()
            .find(|c| c.category == Category::SystemGenerations)
            .unwrap();
        assert_eq!(sys_only.only_bytes, 10 + 10 + 100 + 200);
        assert_eq!(sys_only.roots, 3);
    }

    #[test]
    fn what_a_root_shares_is_counted_not_guessed() {
        // Its recipe, which keep-derivations keeps, is freed with it but
        // isn't among what it uses.
        let mut app = path('a', "app", 10, &[('g', "glibc")]);
        app.deriver = Some(name('d', "app.drv"));
        let snap = Snapshot::from_raw(
            vec![
                app,
                path('d', "app.drv", 5000, &[]),
                path('g', "glibc", 1000, &[]),
                path('o', "other", 1, &[('g', "glibc")]),
            ],
            &[],
        );
        let roots = vec![
            root("/homes/u/app/result", 'a', "app"),
            root("/homes/u/other/result", 'o', "other"),
        ];
        let a = analyse(&snap, &roots, &sys());
        let app = snap.lookup(&name('a', "app")).unwrap();
        let h = a.holders.iter().find(|h| h.target == app).unwrap();
        assert_eq!((h.frees_alone_bytes, h.closure_bytes), (5010, 1010));
        assert_eq!(h.shares_bytes, 1000);
        // The recipe is what it frees beyond what it uses.
        assert_eq!((h.recipes_bytes, h.recipes), (5000, 1));
    }

    #[test]
    fn frees_alone_credits_only_unshared_space() {
        let (snap, roots) = fixture();
        let a = analyse(&snap, &roots, &sys());
        let by_name = |n: &str| {
            a.holders
                .iter()
                .find(|h| snap.display_name(h.target) == n)
                .unwrap()
        };
        // Generation 1: itself and old-app; glibc is shared with generation 2.
        assert_eq!(by_name("system-1").frees_alone_bytes, 110);
        // Generation 2 is one holder with two links (system-2-link and current-system).
        let g2 = by_name("system-2");
        assert_eq!(g2.roots.len(), 2);
        assert_eq!(g2.frees_alone_bytes, 210);
        assert_eq!(g2.closure_bytes, 1210);
        assert_eq!(g2.shares_bytes, 1000);
        assert_eq!(by_name("profile").frees_alone_bytes, 55);
        assert!(!g2.held_elsewhere);
        // The owner map lists exactly what each holder frees.
        let owned: Vec<&str> = (0..snap.len() as u32)
            .filter(|&v| a.owner[v as usize] == by_name("system-1").target)
            .map(|v| snap.display_name(v))
            .collect();
        assert_eq!(owned.len(), 2, "{owned:?}");
    }

    #[test]
    fn a_root_inside_another_closure_frees_nothing() {
        let (snap, mut roots) = fixture();
        roots.push(root("{censored}", 'g', "glibc"));
        let a = analyse(&snap, &roots, &sys());
        let glibc = a
            .holders
            .iter()
            .find(|h| snap.display_name(h.target) == "glibc")
            .unwrap();
        assert!(glibc.held_elsewhere);
        assert_eq!(glibc.frees_alone_bytes, 0);
        assert_eq!(glibc.closure_bytes, 1000);
    }

    #[test]
    fn keep_derivations_keeps_drv_of_live_outputs() {
        let mut raw = vec![path('h', "hello", 10, &[]), path('x', "hello.drv", 3, &[])];
        raw[0].deriver = Some(name('x', "hello.drv"));
        let snap = Snapshot::from_raw(raw, &[]);
        let roots = vec![root("/homes/u/result", 'h', "hello")];
        let mut s = sys();
        assert_eq!(analyse(&snap, &roots, &s).garbage_bytes, 0);
        s.keep_derivations = false;
        assert_eq!(analyse(&snap, &roots, &s).garbage_bytes, 3);
    }

    #[test]
    fn impact_of_a_shared_path() {
        let (snap, roots) = fixture();
        let a = analyse(&snap, &roots, &sys());
        let glibc = snap.lookup(&name('g', "glibc")).unwrap();
        let i = impact(&snap, &a, glibc);
        assert!(!i.garbage);
        // Held by both system generations and the profile.
        assert_eq!(i.held_by.len(), 3);
        // Removing all three frees everything live.
        assert_eq!(i.frees_bytes, a.live_bytes);
        let users: Vec<&str> = i
            .direct_users
            .iter()
            .map(|&u| snap.display_name(u))
            .collect();
        assert_eq!(users.len(), 5, "{users:?}");
    }

    #[test]
    fn impact_of_an_exclusive_path() {
        let (snap, roots) = fixture();
        let a = analyse(&snap, &roots, &sys());
        let rg = snap.lookup(&name('r', "ripgrep")).unwrap();
        let i = impact(&snap, &a, rg);
        assert_eq!(i.held_by.len(), 1);
        // Removing the profile frees the profile and ripgrep; glibc stays.
        assert_eq!(i.frees_bytes, 55);
        let garbage = snap.lookup(&name('d', "garbage-thing")).unwrap();
        let d = impact(&snap, &a, garbage);
        assert!(d.garbage);
        assert!(d.held_by.is_empty());
        assert_eq!(d.frees_bytes, 0);
    }

    #[test]
    fn impact_lists_garbage_users_last() {
        let raw = vec![
            path('h', "hello", 10, &[]),
            path('a', "app", 5, &[('h', "hello")]),
            path('o', "old-app", 5, &[('h', "hello")]),
        ];
        let snap = Snapshot::from_raw(raw, &[]);
        let roots = vec![root("/homes/u/result", 'a', "app")];
        let a = analyse(&snap, &roots, &sys());
        let i = impact(&snap, &a, snap.lookup(&name('h', "hello")).unwrap());
        // Listed, as `why` lists them: the garbage one last, and counted.
        let id = |c, n| snap.lookup(&name(c, n)).unwrap();
        assert_eq!(i.direct_users, vec![id('a', "app"), id('o', "old-app")]);
        assert_eq!(i.garbage_users, 1);
    }

    #[test]
    fn keep_outputs_keeps_outputs_of_live_drvs() {
        let raw = vec![path('x', "hello.drv", 3, &[]), path('h', "hello", 10, &[])];
        let snap = Snapshot::from_raw(raw, &[(name('x', "hello.drv"), name('h', "hello"))]);
        let roots = vec![root("/homes/u/drv-result", 'x', "hello.drv")];
        let mut s = sys();
        assert_eq!(analyse(&snap, &roots, &s).garbage_bytes, 10);
        s.keep_outputs = true;
        assert_eq!(analyse(&snap, &roots, &s).garbage_bytes, 0);
    }

    #[test]
    fn keep_outputs_cycle_does_not_hide_frees_alone() {
        // hello <-> hello.drv point at each other under keep-outputs +
        // keep-derivations; the root on hello still frees both.
        let mut raw = vec![path('h', "hello", 10, &[]), path('x', "hello.drv", 3, &[])];
        raw[0].deriver = Some(name('x', "hello.drv"));
        let snap = Snapshot::from_raw(raw, &[(name('x', "hello.drv"), name('h', "hello"))]);
        let roots = vec![root("/homes/u/result", 'h', "hello")];
        let mut s = sys();
        s.keep_outputs = true;
        let a = analyse(&snap, &roots, &s);
        assert!(!a.holders[0].held_elsewhere);
        assert_eq!(a.holders[0].frees_alone_bytes, 13);
    }

    #[test]
    fn each_link_counts_for_its_own_kind() {
        // A build result pointing at the profile path: both kinds hold it.
        let (snap, mut roots) = fixture();
        roots.push(root("/homes/u/src/result", 'p', "profile"));
        let a = analyse(&snap, &roots, &sys());
        let builds = a
            .categories
            .iter()
            .find(|c| c.category == Category::BuildResults);
        assert!(builds.is_some(), "the build-results row must not vanish");
        let link_total: usize = a.categories.iter().map(|c| c.roots).sum();
        assert_eq!(link_total, roots.len());
        // Two roots at one path, one of each kind: deleting either leaves
        // the other, so neither frees anything alone.
        let p = snap.lookup(&name('p', "profile")).unwrap();
        let at: Vec<_> = a.holders.iter().filter(|h| h.target == p).collect();
        let kinds: Vec<_> = at.iter().map(|h| h.category).collect();
        assert_eq!(kinds.len(), 2, "{kinds:?}");
        assert!(kinds.contains(&Category::ProfileGenerations));
        assert!(kinds.contains(&Category::BuildResults));
        for h in at {
            assert!(h.is(h.category));
            assert!(h.held_elsewhere);
            assert_eq!((h.frees_alone_bytes, h.frees_alone_paths), (0, 0));
            assert_eq!(h.shares_bytes, h.closure_bytes);
        }
    }

    #[test]
    fn a_link_kept_while_its_program_runs_is_no_running_program() {
        let (snap, mut roots) = fixture();
        roots.push(root("/homes/u/keep/tool", 'r', "ripgrep"));
        roots.push(root("/proc/42/exe", 'r', "ripgrep"));
        let kinds: Vec<Category> = roots[4..].iter().map(|r| r.kind.category()).collect();
        assert_eq!(kinds, [Category::Other, Category::RunningPrograms]);
        let a = analyse(&snap, &roots, &sys());
        let r = snap.lookup(&name('r', "ripgrep")).unwrap();
        // The link and the program: two roots, the link staying when the
        // program exits.
        let mut kinds: Vec<_> = a
            .holders
            .iter()
            .filter(|h| h.target == r)
            .map(|h| h.category)
            .collect();
        kinds.sort();
        assert_eq!(kinds, [Category::RunningPrograms, Category::Other]);
        // Only a running program, it is one.
        let (snap, mut roots) = fixture();
        roots.push(root("/proc/42/exe", 'r', "ripgrep"));
        let a = analyse(&snap, &roots, &sys());
        let h = a.holders.iter().find(|h| h.target == r).unwrap();
        assert_eq!(h.category, Category::RunningPrograms);
    }

    #[test]
    fn the_biggest_garbage_is_the_200_biggest_ties_in_store_order() {
        let raw: Vec<RawPath> = (0..450)
            .map(|i| RawPath {
                name: format!("{i:032}-p{i}"),
                ..path('a', "x", (i * 7919 % 13) as u64, &[])
            })
            .collect();
        let snap = Snapshot::from_raw(raw, &[]);
        let a = analyse(&snap, &[], &sys());
        let mut all: Vec<u32> = (0..snap.len() as u32).collect();
        all.sort_by_key(|&p| std::cmp::Reverse(snap.nar_size[p as usize]));
        all.truncate(200);
        assert_eq!(a.biggest_garbage, all);
    }

    #[test]
    fn the_holders_at_a_path_are_every_one_there_in_order() {
        for l in [
            crate::fixture::loaded(),
            crate::fixture::with_two_profiles(),
            crate::fixture::with_a_result_of_the_running_system(),
        ] {
            let a = &l.analysis;
            for t in 0..l.snapshot.len() as u32 {
                let all: Vec<usize> = (0..a.holders.len())
                    .filter(|&h| a.holders[h].target == t)
                    .collect();
                assert_eq!(a.holders_at(t).collect::<Vec<_>>(), all, "path {t}");
            }
        }
    }

    #[test]
    fn unresolved_roots_are_reported() {
        let (snap, mut roots) = fixture();
        roots.push(root("/homes/u/result", 'z', "gone"));
        let a = analyse(&snap, &roots, &sys());
        assert_eq!(a.unresolved_roots, vec![4]);
    }
}
