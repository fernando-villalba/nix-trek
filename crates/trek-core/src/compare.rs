//! What differs between two generations, or any two store paths:
//! packages, and for a system its services, its files in /etc and its
//! kernel.

use std::path::Path;

use crate::history::{Generation, Profile, package_paths};
use crate::load::Loaded;
use crate::rebuild::{Whole, difference, kernel_and_people, system_parts};
use crate::store::name_of;
use crate::update::{Change, Look, Preview};

/// Two generations of a profile, the older one first.
#[derive(Debug, Clone)]
pub struct Pair<'a> {
    pub profile: &'a Profile,
    pub old: &'a Generation,
    pub new: &'a Generation,
}

impl<'a> Pair<'a> {
    /// In whichever order; `None` unless both are there.
    pub fn new(profile: &'a Profile, a: u32, b: u32) -> Option<Pair<'a>> {
        let find = |n| profile.generations.iter().find(|g| g.number == n);
        let (old, new) = (find(a.min(b))?, find(a.max(b))?);
        Some(Pair { profile, old, new })
    }

    pub fn target(&self, l: &Loaded, g: &Generation) -> u32 {
        l.analysis.holders[g.holder].target
    }

    /// Reads a few folders of the store.
    pub fn compare(&self, l: &Loaded) -> Preview {
        let (old, new) = (self.target(l, self.old), self.target(l, self.new));
        match crate::history::is_channels(&l.roots[self.new.root].kind) {
            true => {
                let mut p = difference(channels(l, old), channels(l, new), None, vec![]);
                p.changes.iter_mut().for_each(|c| c.yours = None);
                p.yours_same = 0;
                p
            }
            false => paths(l, old, new),
        }
    }
}

/// Why `a` and `b` aren't two generations to compare: they're one, and
/// either the profile has only that one or the other wasn't named.
/// `None` when they are two, or it isn't one of the profile's.
pub fn not_two(profile: &Profile, a: u32, b: u32) -> Option<String> {
    if a != b || !profile.generations.iter().any(|g| g.number == a) {
        return None;
    }
    let name = &profile.name;
    Some(match profile.generations.len() {
        0 | 1 => {
            format!("{name} has only one generation, {a}: there's nothing to compare it with yet")
        }
        _ => {
            let others: Vec<String> = profile
                .generations
                .iter()
                .filter(|g| g.number != a)
                .map(|g| g.number.to_string())
                .collect();
            format!(
                "that's generation {a} twice: name another of {name}'s ({})",
                others.join(", ")
            )
        }
    })
}

/// What differs between any two store paths, `old` first: what each
/// needs, by package, and for two systems their services, files and
/// kernels. What `nix store diff-closures` compares.
pub fn paths(l: &Loaded, old: u32, new: u32) -> Preview {
    let mut p = systems(l, old, new);
    // Nobody asked for one rather than another.
    p.changes.iter_mut().for_each(|c| c.yours = None);
    p.yours_same = 0;
    dependencies(&l.snapshot, old, new, &mut p);
    p
}

/// Two paths that need the same things, the same versions of every
/// package: all that can differ is the files of each.
pub const OWN_FILES: [&str; 2] = ["Only their own files differ.", "They need the same things."];

/// Whether two paths differ in their own files alone, as `paths` found.
pub fn own_files_only(p: &Preview) -> bool {
    p.outcome() == crate::update::Outcome::Unnamed && p.rebuilt == 0 && p.more.is_empty()
}

/// Two paths in the order they came into the store, the older first: so
/// a comparison reads from what was there to what came.
pub fn in_order(s: &crate::store::Snapshot, a: u32, b: u32) -> (u32, u32) {
    let at = |p: u32| (s.registration_time[p as usize], p);
    match at(a) <= at(b) {
        true => (a, b),
        false => (b, a),
    }
}

/// What two paths are called side by side, `old` first: "firefox 140.0
/// → 141.0", "nix-trek (source) 1a2b… → 3c4d…" for two of one name, or
/// both names when they differ.
pub fn title(s: &crate::store::Snapshot, old: u32, new: u32) -> String {
    let (o, n) = (s.display_name(old), s.display_name(new));
    let ((on, ov), (nn, nv)) = (crate::history::package(o), crate::history::package(n));
    let hash = |p: u32| format!("{}…", crate::store::hash_start(s.base_name(p)));
    match () {
        _ if o == n => format!("{o} {} → {}", hash(old), hash(new)),
        _ if on == nn && !ov.is_empty() && !nv.is_empty() => format!("{on} {ov} → {nv}"),
        _ => format!("{o} → {n}"),
    }
}

/// What the two sides of a comparison of two paths are called, `old`
/// first. Two of one package (two versions, or twins) are "the older" and
/// "the newer"; two different things are neither, so they go by their
/// names: "nix" and "nss-cacert".
pub fn sides(s: &crate::store::Snapshot, old: u32, new: u32) -> (String, String) {
    let name = |p: u32| crate::history::package(s.display_name(p)).0;
    let (o, n) = (name(old), name(new));
    match o == n {
        true => ("the older".into(), "the newer".into()),
        false => (o, n),
    }
}

/// What a comparison of two paths is headed, `old` first: "what differs,
/// from the older to the newer", or "what differs, from nix to
/// nss-cacert" when neither is a version of the other.
pub fn heading(s: &crate::store::Snapshot, old: u32, new: u32) -> String {
    let (o, n) = sides(s, old, new);
    format!("what differs, from {o} to {n}")
}

/// Everything else that changed, at any depth: what the packages are made
/// of, or what a wrapper of yours holds.
pub(crate) fn dependencies(s: &crate::store::Snapshot, old: u32, new: u32, p: &mut Preview) {
    let mut skip: std::collections::BTreeSet<String> =
        p.changes.iter().map(|c| c.name.clone()).collect();
    for t in [old, new] {
        skip.insert(crate::history::package(s.display_name(t)).0);
    }
    if p.kernel.is_some() {
        skip.insert("linux".into());
    }
    let mut marks = crate::graph::Marks::new(s.len());
    let (all, rebuilt, bytes, bare) = crate::history::pair_changes(s, &mut marks, old, new, &skip);
    let (shared, packages, brought) = crate::history::fold(all, &skip);
    (p.rebuilt, p.rebuilt_bytes) = (rebuilt.len(), bytes);
    p.rebuilt_names = rebuilt;
    // New as yours, but on disk before: something else had it.
    let mut before = std::collections::BTreeSet::new();
    let mut in_old = vec![false; s.len()];
    marks.reach(&s.refs, &[old], |v| {
        in_old[v as usize] = true;
        before.insert(crate::history::package(s.display_name(v)).0);
    });
    // What each name's paths that came, and went, take.
    let mut in_new = vec![false; s.len()];
    marks.reach(&s.refs, &[new], |v| in_new[v as usize] = true);
    let mut took: [std::collections::BTreeMap<String, u64>; 2] = Default::default();
    // And what all its paths take, before and after: as diff-closures sums.
    let mut sizes: std::collections::BTreeMap<String, (u64, u64)> = Default::default();
    let (mut before_all, mut after_all) = (0, 0);
    // Each side's packages, manuals aside: a manual is named, and so
    // sized, as the change that lists it (`package_with`).
    let side = |on: &[bool]| {
        let names = (0..s.len())
            .filter(|&v| on[v])
            .map(|v| s.display_name(v as u32));
        crate::history::not_manuals(names)
    };
    let others = [side(&in_old), side(&in_new)];
    for (v, (&o, &n)) in in_old.iter().zip(&in_new).enumerate() {
        let bytes = s.nar_size[v];
        for (here, there) in [o, n].into_iter().enumerate() {
            if !there {
                continue;
            }
            let name = crate::history::package_with(s.display_name(v as u32), &others[here]).0;
            let both = sizes.entry(name.clone()).or_default();
            match here {
                0 => (both.0 += bytes, before_all += bytes),
                _ => (both.1 += bytes, after_all += bytes),
            };
            if o != n {
                *took[here].entry(name).or_default() += bytes;
            }
        }
    }
    p.closure_bytes_before = Some(before_all);
    p.closure_bytes_after = Some(after_all);
    p.closure_delta_bytes = Some(after_all as i64 - before_all as i64);
    let there = |v: &String| (!v.is_empty()).then(|| v.clone());
    // What a package stands for, by name, biggest first: what came, or
    // went, with it alone, or what a wrapper holds.
    let listed = |all: Vec<crate::history::Under>| {
        let mut list: Vec<_> = all
            .into_iter()
            .map(|u| Change {
                old: there(&u.old),
                new: there(&u.new),
                bytes: Some(
                    took[!u.new.is_empty() as usize]
                        .get(&u.name)
                        .copied()
                        .unwrap_or(0),
                ),
                name: u.name,
                dependency: true,
                path: u.path.map(|p| s.full_path(p)),
                ..Change::default()
            })
            .collect();
        list.sort_by(|a, b| b.bytes.cmp(&a.bytes).then_with(|| a.name.cmp(&b.name)));
        list
    };
    let mut brought = brought;
    for c in &mut p.changes {
        c.brought = listed(brought.remove(&c.name).unwrap_or_default());
        c.was_there = c.old.is_none() && c.new.is_some() && before.contains(&c.name);
    }
    // Everything else diff-closures lists: what has no version, and the
    // systems themselves, when they are named differently.
    p.more = bare;
    let (o, n) = (s.display_name(old), s.display_name(new));
    let ((on, ov), (nn, nv)) = (crate::history::package(o), crate::history::package(n));
    let top = |t: u32, old: Option<String>, new: Option<String>| Change {
        name: crate::history::package(s.display_name(t)).0,
        old,
        new,
        dependency: true,
        path: Some(s.full_path(t)),
        bytes: Some(s.nar_size[t as usize]),
        ..Change::default()
    };
    if on != nn {
        p.more.push(top(old, Some(ov), None));
        p.more.push(top(new, None, Some(nv)));
    } else if ov != nv {
        p.more.push(top(new, Some(ov), Some(nv)));
    }
    p.more.sort_by(|a, b| a.name.cmp(&b.name));
    // Your own wrapper's versions are what it holds: a package as any other.
    p.same = p.same.saturating_sub(packages.len());
    for v in packages {
        p.changes.push(Change {
            old: there(&v.old),
            new: there(&v.new),
            via: Some(v.via),
            name: v.name,
            brought: listed(v.all),
            ..Change::default()
        });
    }
    p.changes.extend(shared.into_iter().map(|u| Change {
        old: there(&u.old),
        new: there(&u.new),
        name: u.name,
        dependency: true,
        inside: u.inside,
        path: u.path.map(|p| s.full_path(p)),
        ..Change::default()
    }));
    // Every change, at every depth, with what its name takes before and
    // after.
    let sized = |c: &mut Change| {
        let (b, a) = sizes.get(&c.name).copied().unwrap_or_default();
        (c.bytes_before, c.bytes_after) = (Some(b), Some(a));
    };
    for c in p.changes.iter_mut().chain(p.more.iter_mut()) {
        sized(c);
        c.brought.iter_mut().for_each(sized);
    }
    p.rebuilt_sizes = (p.rebuilt_names.iter())
        .map(|name| {
            let (bytes_before, bytes_after) = sizes.get(name).copied().unwrap_or_default();
            crate::update::Sized {
                name: name.clone(),
                bytes_before,
                bytes_after,
            }
        })
        .collect();
}

/// The history to look in, by what it is called: "system", "profile" (yours),
/// its full name or its path. `None` picks the first.
pub fn find_profile<'a>(history: &'a [Profile], name: Option<&str>) -> Option<&'a Profile> {
    let Some(name) = name else {
        return history.first();
    };
    let exact = history.iter().find(|p| p.name == name || p.path == name);
    // As it's listed, less "your ": "bench" for "your bench".
    let short = || {
        let bare = |p: &&Profile| p.name.strip_prefix("your ") == Some(name);
        history.iter().find(bare)
    };
    let yours = || history.iter().find(|p| p.name.starts_with("your profile"));
    exact
        .or_else(short)
        .or_else(|| (name == "profile").then(yours).flatten())
}

/// What differs between two systems, or two profiles.
pub(crate) fn systems(l: &Loaded, old: u32, new: u32) -> Preview {
    difference(look(l, old), look(l, new), None, vec![])
}

/// A generation of channels: each by what it was made from.
fn channels(l: &Loaded, target: u32) -> Look {
    let s = &l.snapshot;
    let all = crate::history::packages_as(s, target, true).into_iter();
    let names = all.map(|(name, (versions, _))| {
        let versions: Vec<String> = versions.into_iter().collect();
        format!("{name}-{}", versions.join(", "))
    });
    Look {
        packages: names.collect(),
        whole: Some(Whole::called(&s.full_path(target))),
        ..Look::default()
    }
}

/// Only the kernels and people's own packages of two systems: what the
/// system's packages don't show, read without its services and files.
pub(crate) fn kernels_and_people(l: &Loaded, old: u32, new: u32) -> Preview {
    let look = |target| {
        let mut out = Look::default();
        let path = l.snapshot.full_path(target);
        kernel_and_people(Path::new(&path), &mut out, &|p| names_at(l, p));
        out
    };
    difference(look(old), look(new), None, vec![])
}

/// The packages of an environment a system links to.
fn names_at(l: &Loaded, p: &Path) -> Option<Vec<String>> {
    let p = std::fs::canonicalize(p).ok()?;
    Some(names(l, l.snapshot.lookup(p.to_str()?)?))
}

fn names(l: &Loaded, id: u32) -> Vec<String> {
    let s = &l.snapshot;
    let paths = package_paths(s, id).into_iter();
    paths.map(|p| name_of(s.base_name(p)).to_string()).collect()
}

fn look(l: &Loaded, target: u32) -> Look {
    let path = l.snapshot.full_path(target);
    let dir = Path::new(&path);
    let mut out = Look {
        packages: names(l, target),
        whole: Some(Whole::called(&path)),
        ..Look::default()
    };
    if dir.join("nixos-version").exists() {
        system_parts(dir, &mut out, &|p| names_at(l, p));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generations_compare_in_order() {
        let l = crate::fixture::loaded();
        let h = crate::history::history(&l);
        let system = find_profile(&h, None).unwrap();
        assert_eq!(system.name, "system");
        let pair = Pair::new(system, 2, 1).unwrap();
        assert_eq!((pair.old.number, pair.new.number), (1, 2));
        let p = pair.compare(&l);
        assert!(!p.changes.is_empty());
        assert!(p.changes.iter().all(|c| c.yours.is_none()));
        // With itself.
        let p = Pair::new(system, 2, 2).unwrap().compare(&l);
        assert!(p.changes.is_empty());
        assert_eq!(p.rebuild.unwrap().applied, Some(true));
        assert!(Pair::new(system, 1, 99).is_none());
    }

    /// `compare 1` where 1 is all there is, or the one in use: said so,
    /// not "from 1 to 1: exactly the same".
    #[test]
    fn one_generation_is_not_two() {
        let l = crate::fixture::loaded();
        let h = crate::history::history(&l);
        let system = find_profile(&h, None).unwrap();
        assert_eq!(not_two(system, 1, 2), None);
        // Not one of its generations: Pair::new says which it has.
        assert_eq!(not_two(system, 99, 99), None);
        let twice = not_two(system, 2, 2).unwrap();
        assert_eq!(
            twice,
            "that's generation 2 twice: name another of system's (1)"
        );
        let mut alone = system.clone();
        alone.generations.retain(|g| g.number == 2);
        let only = not_two(&alone, 2, 2).unwrap();
        assert_eq!(
            only,
            "system has only one generation, 2: there's nothing to compare it with yet"
        );
    }

    #[test]
    fn sizes_are_what_diff_closures_sums() {
        let l = crate::fixture::loaded();
        let h = crate::history::history(&l);
        let pair = Pair::new(find_profile(&h, None).unwrap(), 1, 2).unwrap();
        let p = pair.compare(&l);
        let mut e = crate::explore::Explorer::new(&l.snapshot);
        let mut all = |g| e.closure(&l.snapshot, pair.target(&l, g)).0;
        let (before, after) = (all(pair.old), all(pair.new));
        assert_eq!(p.closure_bytes_before, Some(before));
        assert_eq!(p.closure_bytes_after, Some(after));
        assert_eq!(p.closure_delta_bytes, Some(after as i64 - before as i64));
        assert_eq!(p.rebuilt_sizes.len(), p.rebuilt_names.len());
        // Every change has its name's sizes.
        for c in p.changes.iter().chain(&p.more) {
            let (Some(b), Some(a)) = (c.bytes_before, c.bytes_after) else {
                panic!("{} has no sizes", c.name);
            };
            assert!(b <= before && a <= after, "{}", c.name);
        }
    }

    #[test]
    fn profiles_go_by_several_names() {
        let l = crate::fixture::with_two_profiles();
        let h = crate::history::history(&l);
        let name = |n| find_profile(&h, Some(n)).map(|p| p.path.as_str());
        assert_eq!(name("system"), Some("/nix/var/nix/profiles/system"));
        assert!(name("profile").is_some_and(|p| p.contains("profile")));
        assert_eq!(name("/nix/var/nix/profiles/system"), name("system"));
        assert_eq!(name("nope"), None);
        // Any profile by the name it's listed by, less "your ".
        let mut h = h.clone();
        h.last_mut().unwrap().name = "your bench".into();
        let found = |n| find_profile(&h, Some(n)).map(|p| p.name.as_str());
        assert_eq!(found("bench"), Some("your bench"));
        assert_eq!(found("your bench"), Some("your bench"));
    }

    /// A manual counts with the package it is named under: ghostty's,
    /// beside only its terminal description, is "ghostty terminfo", as
    /// diff-closures sums it into "ghostty".
    #[test]
    fn a_manual_is_sized_with_the_package_it_is_named_under() {
        let l = crate::fixture::with_parts();
        let s = &l.snapshot;
        let id = |n: &str| {
            (0..s.len() as u32)
                .find(|&p| s.display_name(p) == n)
                .unwrap()
        };
        let p = paths(&l, id("nixos-system-1"), id("parts-env"));
        let all = || p.changes.iter().chain(&p.more);
        let names: Vec<_> = all().map(|c| c.name.as_str()).collect();
        let c = all()
            .find(|c| c.name == "ghostty terminfo")
            .unwrap_or_else(|| panic!("{names:?}"));
        assert_eq!(
            (c.bytes_before, c.bytes_after),
            (Some(0), Some(2_000)),
            "{c:?}"
        );
        assert!(!names.contains(&"ghostty"), "{names:?}");
    }

    #[test]
    fn any_two_paths_compare() {
        let l = crate::fixture::loaded();
        let s = &l.snapshot;
        let id = |n: &str| {
            (0..s.len() as u32)
                .find(|&p| s.display_name(p) == n)
                .unwrap()
        };
        let (a, b) = (id("nixos-system-1"), id("nixos-system-2"));
        let p = paths(&l, a, b);
        let firefox = p.changes.iter().find(|c| c.name == "firefox").unwrap();
        assert_eq!(firefox.old.as_deref(), Some("145.0"));
        assert_eq!(firefox.new.as_deref(), Some("146.0"));
        // Two versions of one package, and the closures they make.
        let (o, n) = (id("firefox-145.0"), id("firefox-146.0"));
        assert_eq!(title(s, o, n), "firefox 145.0 → 146.0");
        assert_eq!(title(s, a, o), "nixos-system-1 → firefox-145.0");
        let p = paths(&l, o, n);
        assert!(p.more.iter().any(|c| c.name == "firefox"));
        // Each side's whole size, and each package's on each side.
        let mut e = crate::explore::Explorer::new(s);
        let (before, after) = (e.closure(s, o).0, e.closure(s, n).0);
        assert_eq!(
            (p.closure_bytes_before, p.closure_bytes_after),
            (Some(before), Some(after))
        );
        let mut marks = crate::graph::Marks::new(s.len());
        let mut of = |root: u32, name: &str| {
            let mut sum = 0;
            marks.reach(&s.refs, &[root], |v| {
                if crate::history::package(s.display_name(v)).0 == name {
                    sum += s.nar_size[v as usize];
                }
            });
            sum
        };
        for c in p.changes.iter().chain(&p.more) {
            let sizes = (of(o, &c.name), of(n, &c.name));
            assert_eq!(
                (c.bytes_before, c.bytes_after),
                (Some(sizes.0), Some(sizes.1)),
                "{}",
                c.name
            );
        }
        // Two of one package are older and newer; two others, by name.
        let older = ("the older".to_string(), "the newer".to_string());
        assert_eq!(sides(s, o, n), older);
        assert_eq!(
            heading(s, o, n),
            "what differs, from the older to the newer"
        );
        assert_eq!(
            heading(s, a, o),
            "what differs, from nixos-system to firefox"
        );
        // Older first; at one time, as given.
        assert_eq!(in_order(s, n, o), (o, n).min((n, o)));
    }
}
