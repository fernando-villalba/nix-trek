//! Browsing the store: what a path needs, why a path is here, and finding a
//! path by name.
//!
//! These answer from the run-time reference graph (what a path needs to
//! run), except "why", which follows gc's own graph so that its answer
//! agrees with what keeps the path alive.

use crate::analysis::{Analysis, impact};
use crate::graph::{Csr, Marks, NONE, dominators_from};
use crate::roots::Category;
use crate::store::Snapshot;

/// One direct dependency of a path, with its sizes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Dep {
    pub path: u32,
    /// The path plus everything it needs.
    pub closure_bytes: u64,
    pub closure_paths: u32,
    /// What the parent would stop needing if it no longer used this
    /// dependency: the part of the parent's closure reached only through
    /// it. Zero when another dependency also needs it.
    pub only_via_bytes: u64,
    pub only_via_paths: u32,
}

/// Why a path is on the system.
#[derive(Debug, Clone)]
pub struct Why {
    pub path: u32,
    /// Nothing keeps it; gc would delete it.
    pub garbage: bool,
    /// Indices into `Analysis::holders` whose closure contains the path.
    pub kept_by: Vec<usize>,
    /// The shortest chain from a root's target to the path, both ends
    /// included. Empty when the path is garbage.
    pub route: Vec<u32>,
    /// Per step of `route`, where `nix why-depends` can start to show how
    /// that step is reached. It follows references only, while the route
    /// follows gc, which also keeps a live path's recipe (keep-derivations)
    /// and what a live recipe built (keep-outputs). The route's start when
    /// references alone reach the step from it; else the path just after
    /// the route's last step that isn't a reference. `None` for the start
    /// itself, and when that path is the step (a recipe kept that way).
    pub depends_from: Vec<Option<u32>>,
    /// The holder the route starts from.
    pub route_holder: Option<usize>,
    /// A holder whose target is the path itself (a running program that
    /// maps it, a `result` link to it). The route then comes from another
    /// root when there is one, since "it is its own root" explains little.
    pub direct_holder: Option<usize>,
    /// Paths that refer to it directly, live ones first, biggest first.
    pub direct_users: Vec<u32>,
}

/// Graph state reused across queries on one snapshot. Who refers to each
/// path is the snapshot's own `preds`, worked out once however many
/// explorers there are.
pub struct Explorer {
    marks: Marks,
}

impl Explorer {
    pub fn new(snap: &Snapshot) -> Explorer {
        Explorer {
            marks: Marks::new(snap.len()),
        }
    }

    /// A path's size together with everything it needs.
    pub fn closure(&mut self, snap: &Snapshot, path: u32) -> (u64, u32) {
        let (mut bytes, mut paths) = (0u64, 0u32);
        self.marks.reach(&snap.refs, &[path], |v| {
            bytes += snap.nar_size[v as usize];
            paths += 1;
        });
        (bytes, paths)
    }

    /// A path and everything it needs, at any depth, biggest first.
    pub fn closure_list(&mut self, snap: &Snapshot, path: u32) -> Vec<u32> {
        let mut all = Vec::new();
        self.marks.reach(&snap.refs, &[path], |v| all.push(v));
        all.sort_by_key(|&v| (std::cmp::Reverse(snap.nar_size[v as usize]), v));
        all
    }

    /// The direct dependencies of `path`, biggest "adds" (`only_via_bytes`) first.
    pub fn dependencies(&mut self, snap: &Snapshot, path: u32) -> Vec<Dep> {
        let direct: Vec<u32> = snap
            .refs
            .succ(path)
            .iter()
            .copied()
            .filter(|&d| d != path)
            .collect();
        if direct.is_empty() {
            return vec![];
        }
        // Dominators of the path's closure, rooted at the path: a
        // dependency `d` with idom(d) == path is needed only through `d`,
        // and so is everything `d` dominates.
        let dom = dominators_from(&snap.refs, snap.preds(), &[path]);
        let n = snap.len();
        let mut sub_bytes = vec![0u64; n + 1];
        let mut sub_paths = vec![0u32; n + 1];
        for &v in dom.rpo.iter().rev() {
            let v = v as usize;
            if v == n {
                continue;
            }
            sub_bytes[v] += snap.nar_size[v];
            sub_paths[v] += 1;
            let p = dom.idom[v];
            if p != NONE {
                sub_bytes[p as usize] += sub_bytes[v];
                sub_paths[p as usize] += sub_paths[v];
            }
        }
        let mut out: Vec<Dep> = direct
            .into_iter()
            .map(|d| {
                let (closure_bytes, closure_paths) = self.closure(snap, d);
                // Reached only through the edge path → d: d hangs directly
                // under the path in the dominator tree, and every other way
                // into d comes from below d itself (a cycle back).
                let dominated_by_d = |mut q: u32| loop {
                    if q == d {
                        return true;
                    }
                    let up = dom.idom[q as usize];
                    if up == NONE || up == q || q == path {
                        return false;
                    }
                    q = up;
                };
                let alone =
                    dom.idom[d as usize] == path
                        && snap.preds().succ(d).iter().all(|&q| {
                            q == path || dom.idom[q as usize] == NONE || dominated_by_d(q)
                        });
                Dep {
                    path: d,
                    closure_bytes,
                    closure_paths,
                    only_via_bytes: if alone { sub_bytes[d as usize] } else { 0 },
                    only_via_paths: if alone { sub_paths[d as usize] } else { 0 },
                }
            })
            .collect();
        out.sort_by_key(|d| {
            (
                std::cmp::Reverse(d.only_via_bytes),
                std::cmp::Reverse(d.closure_bytes),
            )
        });
        out
    }

    /// Who keeps `path` alive, the shortest route from one of them, and
    /// what uses it directly.
    pub fn why(&mut self, snap: &Snapshot, a: &Analysis, current: &[bool], path: u32) -> Why {
        let i = impact(snap, a, path);
        let n = snap.len();
        // Breadth-first over everything upstream, then pick the route that
        // explains most: from a current generation, else from any root but
        // a running program, else from a running program; shortest within
        // each. A running program "keeping" glibc explains little.
        let rank = |h: usize| {
            if current[h] {
                0
            } else if a.holders[h].category == Category::RunningPrograms {
                2
            } else {
                1
            }
        };
        // Each path's root, the one that explains most when several keep it
        // (a generation and a ./result at the same system).
        let mut holder_of = vec![NONE; n];
        for (h, holder) in a.holders.iter().enumerate() {
            let at = &mut holder_of[holder.target as usize];
            let better = |o: u32| {
                let o = o as usize;
                (rank(h), holder.category) < (rank(o), a.holders[o].category)
            };
            if *at == NONE || better(*at) {
                *at = h as u32;
            }
        }
        let direct_holder = match holder_of[path as usize] {
            NONE => None,
            h => Some(h as usize),
        };
        // Through what uses it first: a shorter way through recipes (with
        // keep-outputs, what built it) explains it worse. Through gc's own
        // graph only when that finds a better kind of root, or none.
        let uses = search_up(snap.preds(), path, &holder_of, &rank);
        let (best, parent) = match uses.0 {
            Some(u) if u.0 == 0 => uses,
            _ => {
                let gc = search_up(&a.gc_preds, path, &holder_of, &rank);
                match (uses.0, gc.0) {
                    (Some(u), Some(g)) if g.0 >= u.0 => uses,
                    (Some(_), None) => uses,
                    _ => gc,
                }
            }
        };
        let mut found = best.map(|b| b.2);
        if found.is_none() && direct_holder.is_some() {
            found = Some(path);
        }
        let mut route = Vec::new();
        if let Some(mut v) = found {
            route.push(v);
            while v != path {
                v = parent[v as usize];
                route.push(v);
            }
        }
        let mut direct_users: Vec<u32> = snap
            .preds()
            .succ(path)
            .iter()
            .copied()
            .filter(|&u| u != path)
            .collect();
        direct_users.sort_by_key(|&u| {
            (
                a.mask[u as usize] == 0,
                std::cmp::Reverse(snap.nar_size[u as usize]),
            )
        });
        // Current generations first: they're what you're running.
        let mut kept_by = i.held_by;
        kept_by.sort_by_key(|&h| !current[h]);
        Why {
            path,
            garbage: i.garbage,
            direct_holder,
            kept_by,
            route_holder: found.map(|v| holder_of[v as usize] as usize),
            depends_from: self.depends_from(snap, &route),
            route,
            direct_users,
        }
    }

    /// The shortest chain of references from `from` down to `to`, both ends
    /// included, as `nix why-depends from to` follows them; `None` when
    /// `from` doesn't need `to` at any depth. References only, not gc's
    /// graph: the question is what one path needs, not what keeps it.
    pub fn route_between(&mut self, snap: &Snapshot, from: u32, to: u32) -> Option<Vec<u32>> {
        let mut parent = vec![NONE; snap.len()];
        parent[from as usize] = from;
        let mut queue = std::collections::VecDeque::from([from]);
        while let Some(v) = queue.pop_front() {
            if v == to {
                let mut route = vec![to];
                let mut at = to;
                while at != from {
                    at = parent[at as usize];
                    route.push(at);
                }
                route.reverse();
                return Some(route);
            }
            for &w in snap.refs.succ(v) {
                if parent[w as usize] == NONE {
                    parent[w as usize] = v;
                    queue.push_back(w);
                }
            }
        }
        None
    }

    /// `Why::depends_from` for `route`.
    fn depends_from(&mut self, snap: &Snapshot, route: &[u32]) -> Vec<Option<u32>> {
        let Some(&start) = route.first() else {
            return vec![];
        };
        let at: std::collections::HashMap<u32, usize> =
            route.iter().enumerate().map(|(i, &v)| (v, i)).collect();
        let mut reached = vec![false; route.len()];
        self.marks.reach(&snap.refs, &[start], |v| {
            if let Some(&i) = at.get(&v) {
                reached[i] = true;
            }
        });
        let mut after = None;
        let mut out = vec![None];
        for (i, pair) in route.windows(2).enumerate() {
            let (from, v) = (pair[0], pair[1]);
            if !snap.refs.succ(from).contains(&v) {
                after = Some(v);
            }
            out.push(match (reached[i + 1], after) {
                (true, _) => Some(start),
                (false, Some(a)) if a != v => Some(a),
                _ => None,
            });
        }
        out
    }
}

/// Paths whose name contains every word of `query` (case-insensitive):
/// live first, then biggest first. Returns at most `limit`, and how many
/// matched in all.
///
/// A pasted store path is that path, if it's here, else its name; the
/// start of a hash (7 letters or more) is also looked for in hashes.
pub fn search(snap: &Snapshot, a: &Analysis, query: &str, limit: usize) -> (Vec<u32>, usize) {
    if let Some(base) = crate::store::pasted(query) {
        return match snap.lookup(base) {
            Some(v) => (vec![v], 1),
            None => search(snap, a, crate::store::name_of(base), limit),
        };
    }
    let q: String = query.trim().chars().flat_map(char::to_lowercase).collect();
    // Store names have no spaces: "git 2.51" is two words of `git-2.51.2`.
    let words: Vec<&str> = q.split_whitespace().collect();
    let Some(first) = words.first() else {
        return (vec![], 0);
    };
    let hash = match words.len() {
        1 if first.len() >= 7 && crate::store::hash_like(first) => Some(*first),
        _ => None,
    };
    let mut low = String::new();
    let mut lower = |s: &str| -> (bool, bool) {
        low.clear();
        // Store names are ASCII; a name nix-trek gives one (from a flake's
        // description) may not be, and is lowered as the query is.
        match s.is_ascii() {
            true => {
                low.push_str(s);
                low.make_ascii_lowercase();
            }
            false => low.extend(s.chars().flat_map(char::to_lowercase)),
        }
        let has = words.iter().all(|w| low.contains(w));
        (has, low.starts_with(first))
    };
    let mut hits = Vec::new();
    for v in 0..snap.len() as u32 {
        let (mut has, starts) = lower(snap.display_name(v));
        if !has && snap.renamed(v) {
            has = lower(crate::store::name_of(snap.base_name(v))).0;
        }
        let hashed = hash.is_some_and(|h| snap.base_name(v).starts_with(h));
        if has || hashed {
            hits.push((
                // What a search is after, before the recipes for it.
                snap.is_derivation(v),
                a.mask[v as usize] == 0,
                !(starts || hashed),
                std::cmp::Reverse(snap.nar_size[v as usize]),
                v,
            ));
        }
    }
    let total = hits.len();
    if total > limit {
        hits.select_nth_unstable(limit);
        hits.truncate(limit);
    }
    hits.sort_unstable();
    (hits.into_iter().map(|h| h.4).collect(), total)
}

/// Breadth-first up `preds` from `path` to the targets of holders: the best
/// one found, by `rank` and then distance, as (rank, distance, node), and
/// each node's next step back towards `path`.
fn search_up(
    preds: &Csr,
    path: u32,
    holder_of: &[u32],
    rank: &dyn Fn(usize) -> u8,
) -> (Option<(u8, u32, u32)>, Vec<u32>) {
    let n = holder_of.len();
    let mut parent = vec![NONE; n];
    let mut seen = vec![false; n];
    seen[path as usize] = true;
    let mut best: Option<(u8, u32, u32)> = None;
    let mut level = vec![path];
    let mut dist = 0u32;
    while !level.is_empty() {
        for &v in &level {
            let h = holder_of[v as usize];
            if h != NONE && v != path {
                let key = (rank(h as usize), dist, v);
                if best.is_none_or(|b| (key.0, key.1) < (b.0, b.1)) {
                    best = Some(key);
                }
            }
        }
        if best.is_some_and(|b| b.0 == 0) {
            break; // nothing beats a current generation found this early
        }
        let mut next = Vec::new();
        for &v in &level {
            for &p in preds.succ(v) {
                if !seen[p as usize] {
                    seen[p as usize] = true;
                    parent[p as usize] = v;
                    next.push(p);
                }
            }
        }
        level = next;
        dist += 1;
    }
    (best, parent)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixture;

    fn id(s: &Snapshot, name: &str) -> u32 {
        (0..s.len() as u32)
            .find(|&v| s.display_name(v) == name)
            .unwrap_or_else(|| panic!("no {name}"))
    }

    #[test]
    fn dependencies_split_what_only_one_child_brings() {
        let l = fixture::loaded();
        let s = &l.snapshot;
        let mut e = Explorer::new(s);
        for v in 0..s.len() as u32 {
            let deps = e.dependencies(s, v);
            let (closure, _) = e.closure(s, v);
            // What only one child brings can't add up to more than the
            // closure without the path itself.
            let only: u64 = deps.iter().map(|d| d.only_via_bytes).sum();
            assert!(
                only <= closure - s.nar_size[v as usize],
                "{}",
                s.display_name(v)
            );
            for d in &deps {
                assert!(d.only_via_bytes <= d.closure_bytes);
                assert_ne!(d.path, v, "no self-references");
            }
        }
    }

    #[test]
    fn closure_list_is_the_whole_closure_once_each() {
        for seed in 0..50 {
            let s = random_store(seed, 25);
            let mut e = Explorer::new(&s);
            for v in 0..s.len() as u32 {
                let list = e.closure_list(&s, v);
                let (bytes, paths) = e.closure(&s, v);
                let mut unique = list.clone();
                unique.sort_unstable();
                unique.dedup();
                assert_eq!(unique.len(), list.len());
                assert_eq!(list.len() as u32, paths);
                assert!(list.contains(&v));
                let sum: u64 = list.iter().map(|&p| s.nar_size[p as usize]).sum();
                assert_eq!(sum, bytes);
            }
        }
    }

    /// Random stores with cycles and self-references, which real stores have.
    fn random_store(seed: u64, n: usize) -> Snapshot {
        let mut x = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        let mut next = move || {
            x = x
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (x >> 33) as usize
        };
        let name = |i: usize| format!("{:032}-p{i}", i);
        let raw = (0..n)
            .map(|i| {
                let k = next() % 4;
                let refs = (0..k).map(|_| name(next() % n)).collect();
                crate::store::RawPath {
                    came_from: Default::default(),
                    name: name(i),
                    nar_size: 1 + (next() % 1000) as u64,
                    registration_time: 0,
                    deriver: None,
                    references: refs,
                }
            })
            .collect();
        Snapshot::from_raw(raw, &[])
    }

    #[test]
    fn only_via_matches_removing_the_edge_on_random_stores() {
        for seed in 0..150 {
            check_only_via(&random_store(seed, 25));
        }
    }

    #[test]
    fn only_via_matches_removing_the_edge() {
        check_only_via(&fixture::loaded().snapshot);
    }

    /// Brute force: drop the edge parent → d and see what leaves the closure.
    fn check_only_via(s: &Snapshot) {
        let mut e = Explorer::new(s);
        let mut marks = Marks::new(s.len());
        for v in 0..s.len() as u32 {
            let mut full = vec![false; s.len()];
            marks.reach(&s.refs, &[v], |x| full[x as usize] = true);
            for d in e.dependencies(s, v) {
                // The closure of v in the graph without the edge v → d.
                let mut kept = vec![false; s.len()];
                kept[v as usize] = true;
                let mut stack = vec![v];
                while let Some(x) = stack.pop() {
                    for &y in s.refs.succ(x) {
                        if (x == v && y == d.path) || kept[y as usize] {
                            continue;
                        }
                        kept[y as usize] = true;
                        stack.push(y);
                    }
                }
                let lost: u64 = (0..s.len())
                    .filter(|&x| full[x] && !kept[x])
                    .map(|x| s.nar_size[x])
                    .sum();
                assert_eq!(
                    lost,
                    d.only_via_bytes,
                    "{} → {}",
                    s.display_name(v),
                    s.display_name(d.path)
                );
            }
        }
    }

    #[test]
    fn why_gives_a_route_from_a_root_that_keeps_it() {
        let l = fixture::loaded();
        let (s, a) = (&l.snapshot, &l.analysis);
        let current: Vec<bool> = a
            .holders
            .iter()
            .map(|h| h.roots.iter().any(|&r| l.roots[r].current))
            .collect();
        let mut e = Explorer::new(s);
        for v in 0..s.len() as u32 {
            let w = e.why(s, a, &current, v);
            if w.garbage {
                assert!(w.route.is_empty());
                continue;
            }
            assert_eq!(*w.route.last().unwrap(), v);
            let h = w.route_holder.unwrap();
            assert_eq!(a.holders[h].target, w.route[0]);
            assert!(w.kept_by.contains(&h));
            for pair in w.route.windows(2) {
                assert!(a.gc.succ(pair[0]).contains(&pair[1]));
            }
        }
        // A shared library used by both systems: kept by more than one.
        let glibc = id(s, "glibc-2.40");
        assert!(e.why(s, a, &current, glibc).kept_by.len() > 1);
    }

    #[test]
    fn why_depends_starts_where_references_reach_the_path() {
        let l = fixture::with_a_recipe();
        let (s, a) = (&l.snapshot, &l.analysis);
        let current = vec![false; a.holders.len()];
        let mut e = Explorer::new(s);
        let (hello, drv) = (id(s, "hello-2.12"), id(s, "hello-2.12.drv"));
        // Kept only as the recipe's input: why-depends starts at the recipe.
        let w = e.why(s, a, &current, id(s, "hello-fix.patch"));
        assert_eq!(w.route, [hello, drv, id(s, "hello-fix.patch")]);
        assert_eq!(w.depends_from, [None, None, Some(drv)]);
        // The recipe itself: references don't reach it at all.
        let w = e.why(s, a, &current, drv);
        assert_eq!(w.depends_from, [None, None]);
        // Used by what it's in, and a source of its recipe: the route goes
        // through what uses it, though the recipe is the shorter way.
        let w = e.why(s, a, &current, id(s, "hello-doc.patch"));
        let (share, data) = (id(s, "hello-share"), id(s, "hello-data"));
        assert_eq!(w.route, [hello, share, data, id(s, "hello-doc.patch")]);
        assert_eq!(
            w.depends_from,
            [None, Some(hello), Some(hello), Some(hello)]
        );
        // References all the way.
        let w = e.why(s, a, &current, id(s, "hello-data"));
        assert_eq!(w.depends_from, [None, Some(hello), Some(hello)]);
    }

    #[test]
    fn a_route_between_two_paths_is_the_shortest_over_references() {
        for seed in 0..100 {
            let s = random_store(seed, 25);
            let mut e = Explorer::new(&s);
            for from in 0..s.len() as u32 {
                // How far each path is from `from`, step by step.
                let mut far = vec![usize::MAX; s.len()];
                far[from as usize] = 0;
                let mut at = vec![from];
                while !at.is_empty() {
                    let mut next = vec![];
                    for &v in &at {
                        for &w in s.refs.succ(v) {
                            if far[w as usize] == usize::MAX {
                                far[w as usize] = far[v as usize] + 1;
                                next.push(w);
                            }
                        }
                    }
                    at = next;
                }
                for to in 0..s.len() as u32 {
                    match e.route_between(&s, from, to) {
                        None => assert_eq!(far[to as usize], usize::MAX, "{from} → {to}"),
                        Some(r) => {
                            assert_eq!((r[0], *r.last().unwrap()), (from, to));
                            assert_eq!(r.len() - 1, far[to as usize], "{from} → {to}");
                            for pair in r.windows(2) {
                                assert!(s.refs.succ(pair[0]).contains(&pair[1]));
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn a_route_between_two_paths_follows_references_not_recipes() {
        let l = fixture::with_a_recipe();
        let s = &l.snapshot;
        let mut e = Explorer::new(s);
        let hello = id(s, "hello-2.12");
        // gc keeps the patch for hello's recipe, but hello doesn't need it.
        assert_eq!(e.route_between(s, hello, id(s, "hello-fix.patch")), None);
        let (share, data) = (id(s, "hello-share"), id(s, "hello-data"));
        assert_eq!(
            e.route_between(s, hello, id(s, "hello-doc.patch")),
            Some(vec![hello, share, data, id(s, "hello-doc.patch")])
        );
        // Nothing needs what it's made from.
        assert_eq!(e.route_between(s, data, hello), None);
    }

    #[test]
    fn search_is_case_insensitive_and_puts_live_first() {
        let l = fixture::loaded();
        let (hits, total) = search(&l.snapshot, &l.analysis, "GLIBC", 10);
        assert!(total >= 1);
        assert!(
            hits.iter()
                .all(|&v| l.snapshot.display_name(v).contains("glibc"))
        );
        let (none, total) = search(&l.snapshot, &l.analysis, "  ", 10);
        assert!(none.is_empty() && total == 0);
    }

    #[test]
    fn search_takes_every_word() {
        let l = fixture::with_a_recipe();
        let names = |q: &str| {
            let (hits, _) = search(&l.snapshot, &l.analysis, q, 10);
            let n = hits.iter().map(|&v| l.snapshot.display_name(v));
            n.collect::<Vec<_>>()
        };
        assert_eq!(names("hello 2.12"), ["hello-2.12", "hello-2.12.drv"]);
        assert_eq!(names("2.12 hello"), names("hello 2.12"));
        assert!(names("hello 9").is_empty());
    }

    #[test]
    fn search_lowers_a_name_nix_trek_gave_as_it_lowers_the_query() {
        let mut l = fixture::with_a_recipe();
        let patch = id(&l.snapshot, "hello-fix.patch");
        l.snapshot.rename(patch, "Übersicht (source)");
        for q in ["übersicht", "ÜBERSICHT", "Übersicht"] {
            let (hits, _) = search(&l.snapshot, &l.analysis, q, 10);
            assert_eq!(hits, [patch], "{q}");
        }
    }

    #[test]
    fn search_takes_a_path_or_a_hash() {
        let l = fixture::with_a_recipe();
        let names = |q: &str| {
            let (hits, _) = search(&l.snapshot, &l.analysis, q, 10);
            let n = hits.iter().map(|&v| l.snapshot.display_name(v));
            n.collect::<Vec<_>>()
        };
        let h = "h".repeat(32);
        assert_eq!(
            names(&format!("/nix/store/{h}-hello-2.12/bin/hello")),
            ["hello-2.12"]
        );
        // Not here: what is, by that name.
        let k = "k".repeat(32);
        let other = names(&format!(" /nix/store/{k}-hello-2.12 "));
        assert_eq!(other, ["hello-2.12", "hello-2.12.drv"]);
        assert_eq!(names("hhhhhhh"), ["hello-2.12"]);
        assert!(names("hhhhhh").is_empty());
    }
}
