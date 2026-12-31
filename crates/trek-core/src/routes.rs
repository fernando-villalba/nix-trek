//! Every route from a root to a path, told so a person can read it.
//!
//! `nix why-depends --all` prints every route as one tree, which is a web
//! drawn as a tree: it needs cross-references to read, and with many
//! routes nobody can. What a person wants from it is simpler: the part
//! every route shares ("all of them pass through system-path →
//! texlive-2025-env → dvisvgm"), and what holds the top of that, each with
//! how many routes go through it. Going further up is the why page of one
//! of those, a step at a time.
//!
//! Like `nix why-depends`, it follows references only.

use std::collections::HashMap;

use serde::Serialize;

use crate::graph::Marks;
use crate::store::Snapshot;

/// Every route from `root` to `target`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AllRoutes {
    #[serde(skip)]
    pub root: u32,
    #[serde(skip)]
    pub target: u32,
    /// How many routes there are, or `u64::MAX` when there are at least
    /// that many (`count_capped`).
    pub count: u64,
    pub count_capped: bool,
    /// The end every route shares: from where routes stop differing (its
    /// first step, where they meet) down to the target. Just the target
    /// when they differ until its last step.
    #[serde(skip)]
    pub ending: Vec<u32>,
    /// What refers to the ending's first step on a route, the most routes
    /// first: every route comes through one of them.
    #[serde(skip)]
    pub held_by: Vec<HeldBy>,
}

/// A path that holds where routes meet, and how many routes come through
/// it (from the root to it, as it refers to the meeting point directly).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct HeldBy {
    #[serde(skip)]
    pub path: u32,
    pub routes: u64,
    /// When another path here has the same name (two `unit-dbus.service`):
    /// what holds this one on a route, when that's one path, to tell them
    /// apart in words ("in system-units").
    #[serde(skip)]
    pub within: Option<u32>,
    /// Another path here has the same name and `within` can't tell them
    /// apart: the start of the hash has to.
    #[serde(skip)]
    pub twin: bool,
}

/// Why `--all` has no routes to show for a path a root does keep.
pub const NO_ROUTE: &str = "references don't lead here: it's kept through its recipe";

/// Why `--all` shows no more than the shortest route, when that's all.
pub const ONLY_ROUTE: &str = "it's the only route";

impl HeldBy {
    /// "3 routes", "at least 18,446,744,073,709,551,615 routes".
    pub fn routes_words(&self) -> String {
        let n = crate::format::plural(self.routes, "route", "routes");
        match self.routes {
            u64::MAX => format!("at least {n}"),
            _ => n,
        }
    }
}

impl AllRoutes {
    /// Routes share more of their end than the target itself.
    pub fn shares_end(&self) -> bool {
        self.ending.len() > 1
    }

    /// "10", or "at least 18,446,744,073,709,551,615" past what's counted.
    pub fn count_words(&self) -> String {
        let n = crate::format::count(self.count);
        match self.count_capped {
            true => format!("at least {n}"),
            false => n,
        }
    }

    /// The heading: "all 10 routes from the root pass through
    /// system-path", or "15 routes from the root, no step in common" (they
    /// meet only at the path). The root is the line under it.
    pub fn heading(&self, s: &Snapshot) -> String {
        self.heading_from(s, "the root")
    }

    /// `heading`, from where the routes start: "the root", or a path's
    /// name when they start from one asked about (`why A --depends-on B`).
    pub fn heading_from(&self, s: &Snapshot, start: &str) -> String {
        let n = self.count_words();
        match (self.shares_end(), self.count_capped) {
            (true, false) => format!(
                "all {n} routes from {start} pass through {}",
                s.display_name(self.ending[0])
            ),
            (true, true) => format!(
                "{n} routes from {start}, all through {}",
                s.display_name(self.ending[0])
            ),
            (false, _) => format!("{n} routes from {start}, no step in common"),
        }
    }

    /// Between the root and the shared end: how they're joined.
    pub fn via(&self) -> String {
        format!(
            "{} {}, through the {} below",
            self.count_words(),
            if self.count == 1 { "route" } else { "routes" },
            crate::format::plural(self.held_by.len() as u64, "path", "paths")
        )
    }

    /// "7 paths hold system-path": the count first, so a narrow screen
    /// cuts the name, which is just above, not the meaning.
    pub fn held_heading(&self, s: &Snapshot) -> String {
        let n = self.held_by.len() as u64;
        format!(
            "{} {} {}",
            crate::format::plural(n, "path", "paths"),
            if n == 1 { "holds" } else { "hold" },
            s.display_name(self.ending[0])
        )
    }
}

/// Every route from `root` to `target` over references, or `None` when
/// references don't lead there (a recipe kept by gc, not referred to).
pub fn all(s: &Snapshot, root: u32, target: u32) -> Option<AllRoutes> {
    let n = s.len();
    let mut marks = Marks::new(n);
    // What lies on some route: reached from the root, and reaching the
    // target.
    let mut down = vec![false; n];
    marks.reach(&s.refs, &[root], |v| down[v as usize] = true);
    if !down[target as usize] {
        return None;
    }
    let mut on = vec![false; n];
    marks.reach(s.preds(), &[target], |v| on[v as usize] = down[v as usize]);
    let next = |v: u32| {
        let on = &on;
        s.refs
            .succ(v)
            .iter()
            .copied()
            .filter(move |&w| w != v && on[w as usize])
    };
    // An order where a path comes before what it refers to: depth first
    // from the root, reversed (references never loop, but a path may refer
    // to itself).
    let mut order = Vec::new();
    let mut seen = vec![false; n];
    let mut stack = vec![(root, false)];
    while let Some((v, done)) = stack.pop() {
        if done {
            order.push(v);
        } else if !seen[v as usize] {
            seen[v as usize] = true;
            stack.push((v, true));
            stack.extend(next(v).filter(|w| !seen[*w as usize]).map(|w| (w, false)));
        }
    }
    order.reverse();
    // Routes from the root to each path; those reaching the target are all
    // of them.
    let mut into = vec![0u64; n];
    let mut capped = false;
    into[root as usize] = 1;
    for &v in &order {
        for w in next(v) {
            let (c, over) = into[w as usize].overflowing_add(into[v as usize]);
            into[w as usize] = if over { u64::MAX } else { c };
            capped |= over || into[v as usize] == u64::MAX;
        }
    }
    // The ending: up from the target while a path has one way in on a
    // route. Every route passes such a path; above the first with two,
    // routes differ.
    let on = &on;
    let ways_in = move |v: u32| {
        s.preds()
            .succ(v)
            .iter()
            .copied()
            .filter(move |&u| u != v && on[u as usize])
    };
    let mut ending = vec![target];
    while let Some(&v) = ending.last().filter(|&&v| v != root) {
        let mut up = ways_in(v);
        match (up.next(), up.next()) {
            (Some(u), None) => ending.push(u),
            _ => break,
        }
    }
    ending.reverse();
    let mut held_by: Vec<HeldBy> = match ending[0] == root {
        true => Vec::new(),
        false => ways_in(ending[0])
            .map(|u| HeldBy {
                path: u,
                routes: into[u as usize],
                within: None,
                twin: false,
            })
            .collect(),
    };
    // Same-named holders: told apart by what holds each, when that is one
    // path and differs between them; else by the start of the hash.
    let mut by_name: HashMap<&str, Vec<usize>> = HashMap::new();
    for (i, h) in held_by.iter().enumerate() {
        by_name.entry(s.display_name(h.path)).or_default().push(i);
    }
    for twins in by_name.values().filter(|t| t.len() > 1) {
        let within: Vec<Option<u32>> = twins
            .iter()
            .map(|&i| {
                let mut up = ways_in(held_by[i].path);
                match (up.next(), up.next()) {
                    (Some(u), None) => Some(u),
                    _ => None,
                }
            })
            .collect();
        let names: Vec<Option<&str>> = within
            .iter()
            .map(|w| w.map(|u| s.display_name(u)))
            .collect();
        let apart = names.iter().all(|n| n.is_some())
            && names.iter().collect::<std::collections::HashSet<_>>().len() == names.len();
        for (&i, w) in twins.iter().zip(within) {
            match apart {
                true => held_by[i].within = w,
                false => held_by[i].twin = true,
            }
        }
    }
    held_by.sort_by(|a, b| {
        (b.routes, s.display_name(a.path)).cmp(&(a.routes, s.display_name(b.path)))
    });
    Some(AllRoutes {
        root,
        target,
        count: into[target as usize],
        count_capped: capped,
        ending,
        held_by,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::RawPath;

    /// Store paths named by one letter, each referring to others.
    fn store(paths: &[(char, &str, &[char])]) -> Snapshot {
        let name = |c: char, n: &str| format!("{}-{n}", c.to_string().repeat(32));
        let by: std::collections::HashMap<char, &str> =
            paths.iter().map(|(c, n, _)| (*c, *n)).collect();
        let raw = paths
            .iter()
            .map(|(c, n, refs)| RawPath {
                came_from: Default::default(),
                name: name(*c, n),
                nar_size: 100,
                registration_time: 0,
                deriver: None,
                references: refs.iter().map(|r| name(*r, by[r])).collect(),
            })
            .collect();
        Snapshot::from_raw(raw, &[])
    }

    fn at(s: &Snapshot, n: &str) -> u32 {
        (0..s.len() as u32)
            .find(|&p| s.display_name(p) == n)
            .unwrap()
    }

    #[test]
    fn routes_share_their_end_and_say_what_holds_it() {
        // As a NixOS system reaches a package: straight through
        // system-path, or through etc and what etc holds, which all refer
        // to system-path; from there one way down.
        let s = store(&[
            ('a', "nixos-system", &['s', 'e']),
            ('e', "etc", &['s', 'p', 'q']),
            ('q', "etc-profile", &['p']),
            ('p', "set-environment", &['s']),
            ('s', "system-path", &['t']),
            ('t', "texlive-2025-env", &['d']),
            ('d', "dvisvgm-3.2.2", &[]),
        ]);
        let r = all(&s, at(&s, "nixos-system"), at(&s, "dvisvgm-3.2.2")).unwrap();
        // a→s, a→e→s, a→e→p→s, a→e→q→p→s: four routes, one end.
        assert_eq!(r.count, 4);
        let names = |v: &[u32]| v.iter().map(|&p| s.display_name(p)).collect::<Vec<_>>();
        assert_eq!(
            names(&r.ending),
            ["system-path", "texlive-2025-env", "dvisvgm-3.2.2"]
        );
        assert!(r.shares_end());
        // What holds system-path, the most routes first; together, every
        // route.
        let held: Vec<(&str, u64)> = r
            .held_by
            .iter()
            .map(|h| (s.display_name(h.path), h.routes))
            .collect();
        assert_eq!(
            held,
            [("set-environment", 2), ("etc", 1), ("nixos-system", 1)]
        );
        assert_eq!(r.held_by.iter().map(|h| h.routes).sum::<u64>(), r.count);
        assert!(!r.count_capped);
        assert_eq!(
            r.heading(&s),
            "all 4 routes from the root pass through system-path"
        );
        // From a path asked about, by its name.
        assert_eq!(
            r.heading_from(&s, "nixos-system"),
            "all 4 routes from nixos-system pass through system-path"
        );
        assert_eq!(r.via(), "4 routes, through the 3 paths below");
        assert_eq!(r.held_heading(&s), "3 paths hold system-path");
    }

    #[test]
    fn routes_that_meet_twice_differ_until_the_last_step() {
        // Two diamonds: a→{b,c}→m→{x,y}→t. Routes meet at m and part
        // again: what they share is the target alone.
        let s = store(&[
            ('a', "root", &['b', 'c']),
            ('b', "b", &['m']),
            ('c', "c", &['m']),
            ('m', "middle", &['x', 'y']),
            ('x', "x", &['t']),
            ('y', "y", &['t']),
            ('t', "target", &[]),
        ]);
        let r = all(&s, at(&s, "root"), at(&s, "target")).unwrap();
        assert_eq!(r.count, 4);
        assert_eq!(r.ending, [at(&s, "target")]);
        assert!(!r.shares_end());
        let held: Vec<_> = r.held_by.iter().map(|h| (h.path, h.routes)).collect();
        assert_eq!(held, [(at(&s, "x"), 2), (at(&s, "y"), 2)]);
        assert!(r.held_by.iter().all(|h| h.within.is_none()));
    }

    #[test]
    fn two_holders_of_one_name_say_what_holds_each() {
        // Two different unit-dbus.service, one in system-units, one in
        // user-units, as a NixOS etc has.
        let s = store(&[
            ('a', "etc", &['s', 'u']),
            ('s', "system-units", &['1']),
            ('u', "user-units", &['2']),
            ('1', "unit-dbus.service", &['t']),
            ('2', "unit-dbus.service", &['t']),
            ('t', "dbus-1", &[]),
        ]);
        let r = all(&s, at(&s, "etc"), at(&s, "dbus-1")).unwrap();
        let within: Vec<_> = r
            .held_by
            .iter()
            .map(|h| h.within.map(|w| s.display_name(w)))
            .collect();
        assert_eq!(within.len(), 2);
        assert!(within.contains(&Some("system-units")));
        assert!(within.contains(&Some("user-units")));
        assert!(r.held_by.iter().all(|h| !h.twin));
    }

    #[test]
    fn twins_held_by_one_path_fall_back_to_the_hash() {
        // Both unit-dbus.service under one units: "in units" can't tell
        // them apart.
        let s = store(&[
            ('a', "units", &['1', '2']),
            ('1', "unit-dbus.service", &['t']),
            ('2', "unit-dbus.service", &['t']),
            ('t', "dbus-1", &[]),
        ]);
        let r = all(&s, at(&s, "units"), at(&s, "dbus-1")).unwrap();
        assert!(r.held_by.iter().all(|h| h.twin && h.within.is_none()));
        assert_eq!(r.heading(&s), "2 routes from the root, no step in common");
        assert_eq!(r.held_heading(&s), "2 paths hold dbus-1");
    }

    #[test]
    fn past_what_can_be_counted_the_routes_are_at_least_that() {
        // 70 diamonds in a row, each doubling the routes: 2^70 of them.
        // Path 3j is where the j-th meets; 3j+1 and 3j+2 the ways on.
        let k = 70;
        let name = |i: usize| format!("{i:032}-p{i}");
        let raw = (0..=3 * k)
            .map(|i| RawPath {
                came_from: Default::default(),
                name: name(i),
                nar_size: 1,
                registration_time: 0,
                deriver: None,
                references: match i % 3 {
                    0 if i < 3 * k => vec![name(i + 1), name(i + 2)],
                    0 => vec![],
                    r => vec![name(i - r + 3)],
                },
            })
            .collect();
        let s = Snapshot::from_raw(raw, &[]);
        let r = all(&s, 0, 3 * k as u32).unwrap();
        assert!(r.count_capped);
        assert_eq!(r.count, u64::MAX);
        let most = "at least 18,446,744,073,709,551,615";
        assert_eq!(r.count_words(), most);
        assert_eq!(
            r.heading(&s),
            format!("{most} routes from the root, no step in common")
        );
        // The last diamond's two ways: 2^69 each, past counting too.
        assert_eq!(r.held_by.len(), 2);
        for h in &r.held_by {
            assert_eq!(h.routes_words(), format!("{most} routes"));
        }
        // One diamond fewer than a u64 holds is counted exactly.
        let r = all(&s, 3 * 7, 3 * 70).unwrap();
        assert_eq!((r.count, r.count_capped), (1 << 63, false));
    }

    #[test]
    fn one_route_is_its_own_ending_and_no_reference_is_no_route() {
        let s = store(&[
            ('a', "root", &['b']),
            ('b', "lib", &['c']),
            ('c', "zlib", &[]),
            ('x', "other", &[]),
        ]);
        let r = all(&s, at(&s, "root"), at(&s, "zlib")).unwrap();
        assert_eq!((r.count, r.ending.len(), r.held_by.len()), (1, 3, 0));
        // A path that is its own root: one route, itself.
        let r = all(&s, at(&s, "zlib"), at(&s, "zlib")).unwrap();
        assert_eq!((r.count, r.ending.len(), r.held_by.len()), (1, 1, 0));
        assert!(all(&s, at(&s, "root"), at(&s, "other")).is_none());
    }
}
