//! What it takes to *build* a path, as opposed to run it: the inputs of the
//! recipe (`.drv`) that makes it.

use std::collections::HashMap;

use crate::explore::Explorer;
use crate::graph::NONE;
use crate::store::Snapshot;

pub fn is_recipe(snap: &Snapshot, path: u32) -> bool {
    snap.is_derivation(path)
}

/// The recipe that makes a path (a recipe is its own), if one is here.
///
/// The deriver Nix recorded often belongs to the machine that built the
/// path and isn't here, while another recipe with the same output is: so
/// look through the outputs too.
pub fn recipe(snap: &Snapshot, path: u32) -> Option<u32> {
    if is_recipe(snap, path) {
        return Some(path);
    }
    match snap.deriver[path as usize] {
        NONE => snap
            .drv_outputs
            .iter()
            .filter(|&&(_, o)| o == path)
            .map(|&(d, _)| d)
            .min(),
        d => Some(d),
    }
}

/// One thing a build uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Input {
    /// Another recipe, and the size of what it makes if any of that is here.
    Recipe { path: u32, result: Option<u64> },
    /// A plain file: source code, a patch, a script.
    File { path: u32 },
}

/// What a recipe uses: directly, or (`all`) at every level down to the
/// first compiler. Recipes first, then files, biggest first. The recipe
/// itself is left out.
pub fn inputs(snap: &Snapshot, e: &mut Explorer, drv: u32, all: bool) -> Vec<Input> {
    let mut made: HashMap<u32, u64> = HashMap::new();
    for &(d, o) in &snap.drv_outputs {
        *made.entry(d).or_default() += snap.nar_size[o as usize];
    }
    let mut paths = if all {
        e.closure_list(snap, drv)
    } else {
        snap.refs.succ(drv).to_vec()
    };
    paths.retain(|&p| p != drv);
    let (mut recipes, mut files): (Vec<u32>, Vec<u32>) =
        paths.into_iter().partition(|&p| is_recipe(snap, p));
    let name = |p: u32| snap.display_name(p).to_string();
    recipes.sort_by_cached_key(|&p| (std::cmp::Reverse(made.get(&p).copied()), name(p)));
    files.sort_by_cached_key(|&p| (std::cmp::Reverse(snap.nar_size[p as usize]), name(p)));
    let recipes = recipes.into_iter().map(|path| Input::Recipe {
        path,
        result: made.get(&path).copied(),
    });
    recipes
        .chain(files.into_iter().map(|path| Input::File { path }))
        .collect()
}

/// What building something here takes: what its recipe uses directly,
/// with everything each of those needs to run. That is what Nix gets
/// before it builds, taking from a cache what one has, rather than going
/// all the way down to the first compiler.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize)]
pub struct Takes {
    /// All of it: what is here and what would come from a cache.
    pub bytes: u64,
    /// Of that, what is on this machine already.
    pub here_bytes: u64,
    pub here_paths: usize,
    /// What a cache has and this machine doesn't: unpacked, as on disk.
    pub fetched_bytes: u64,
    pub fetched_paths: usize,
    /// Those, packed, as downloaded; `None` when a cache didn't say for
    /// one of them.
    pub download_bytes: Option<u64>,
    /// What no cache has, by name: built here first, at a size known only
    /// then, with what building each takes in turn (not counted). An input
    /// whose path is known only once it's built (content-addressed) is
    /// named by its recipe.
    pub built: Vec<String>,
    /// What no cache could be asked about, by name: offline, or a cache
    /// that wants a login. Not counted, and not known to be built.
    pub unreached: Vec<String>,
    /// The binary caches, as Nix's settings list them; empty when
    /// everything was here and none was asked.
    pub caches: Vec<String>,
    /// Of what isn't here, what a cache had: what the shown command asks.
    #[serde(skip)]
    pub asked: Vec<String>,
}

/// What building takes, for the recipe `drv`, asking the binary caches
/// about what isn't here. Only when something is missing does it go to
/// the network; nothing is evaluated or written.
pub fn takes(snap: &Snapshot, e: &mut Explorer, drv: u32) -> Option<Takes> {
    let mut caches = Vec::new();
    let mut t = takes_with(
        snap,
        e,
        drv,
        |path| std::fs::read_to_string(path).ok(),
        |paths| {
            caches = crate::cost::caches();
            crate::cost::walk_caches(&caches, paths, |b| snap.lookup(b).is_some(), true)
        },
    )?;
    t.caches = caches;
    Some(t)
}

pub(crate) fn takes_with(
    snap: &Snapshot,
    e: &mut Explorer,
    drv: u32,
    read: impl Fn(&str) -> Option<String>,
    ask: impl FnOnce(&[String]) -> crate::cost::Walked,
) -> Option<Takes> {
    use crate::store::base_name_of;
    use std::collections::{BTreeMap, BTreeSet};
    let (recipes, files) = crate::cost::recipe_inputs(&read(&snap.full_path(drv))?)?;
    // What the build uses: plain files, and of each recipe the outputs it
    // takes (not its manual, say, unless asked for).
    let mut wanted: Vec<String> = files;
    let mut floating: Vec<String> = Vec::new();
    for (r, outs) in recipes {
        let made = crate::cost::recipe_outputs(&read(&r)?)?;
        for (_, path) in made.into_iter().filter(|(name, _)| outs.contains(name)) {
            match path.is_empty() {
                // Content-addressed: its path is known only once built.
                true => floating.push(
                    crate::store::name_of(base_name_of(&r))
                        .trim_end_matches(".drv")
                        .to_string(),
                ),
                false => wanted.push(path),
            }
        }
    }
    let mut here: BTreeSet<u32> = BTreeSet::new();
    let mut missing: Vec<String> = Vec::new();
    for w in &wanted {
        match snap.lookup(w) {
            Some(p) => here.extend(e.closure_list(snap, p)),
            None => missing.push(w.clone()),
        }
    }
    missing.sort();
    missing.dedup();
    let walked = match missing.is_empty() {
        true => crate::cost::Walked::default(),
        false => ask(&missing),
    };
    let cached: BTreeMap<String, crate::cost::Cached> = walked.has;
    let mut t = Takes::default();
    let mut download = Some(0u64);
    for (b, c) in &cached {
        match snap.lookup(b) {
            // What a cache's path needs that this machine has.
            Some(p) => here.extend(e.closure_list(snap, p)),
            None => {
                t.fetched_bytes += c.nar_bytes;
                t.fetched_paths += 1;
                download = download.zip(c.download_bytes).map(|(a, b)| a + b);
                // What it needs that is here, with all that needs.
                for r in c.refs.iter().filter_map(|r| snap.lookup(r)) {
                    here.extend(e.closure_list(snap, r));
                }
            }
        }
    }
    t.download_bytes = download.filter(|_| t.fetched_paths > 0);
    t.here_paths = here.len();
    t.here_bytes = here.iter().map(|&p| snap.nar_size[p as usize]).sum();
    t.bytes = t.here_bytes + t.fetched_bytes;
    let name = |b: &str| crate::store::name_of(b).to_string();
    t.unreached = walked.unreached.iter().map(|b| name(b)).collect();
    t.built = missing
        .iter()
        .map(|m| base_name_of(m))
        .filter(|b| !cached.contains_key(*b) && !walked.unreached.iter().any(|u| u == b))
        .map(name)
        .chain(floating)
        .collect();
    // Two outputs of one content-addressed recipe name it twice.
    t.built.sort();
    t.built.dedup();
    // What a cache had: asking Nix about what none has fails the call.
    t.asked = missing
        .into_iter()
        .filter(|m| cached.contains_key(base_name_of(m)))
        .collect();
    Some(t)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::RawPath;

    fn name(c: char, n: &str) -> String {
        format!("{}-{n}", c.to_string().repeat(32))
    }

    fn raw(c: char, n: &str, size: u64, refs: &[(char, &str)]) -> RawPath {
        RawPath {
            came_from: Default::default(),
            name: name(c, n),
            nar_size: size,
            registration_time: 0,
            deriver: None,
            references: refs.iter().map(|(c, n)| name(*c, n)).collect(),
        }
    }

    /// hello, its recipe, a compiler recipe whose result is here, one whose
    /// result isn't, and a source file.
    fn snap() -> Snapshot {
        Snapshot::from_raw(
            vec![
                raw('a', "hello", 100, &[]),
                raw(
                    'b',
                    "hello.drv",
                    1,
                    &[('c', "gcc.drv"), ('f', "hello.patch")],
                ),
                raw('c', "gcc.drv", 1, &[('d', "bash.drv")]),
                raw('d', "bash.drv", 1, &[]),
                raw('f', "hello.patch", 7, &[]),
                raw('g', "gcc", 500, &[]),
            ],
            &[
                (name('b', "hello.drv"), name('a', "hello")),
                (name('c', "gcc.drv"), name('g', "gcc")),
            ],
        )
    }

    #[test]
    fn finds_the_recipe_without_a_recorded_deriver() {
        let s = snap();
        let id = |c, n| s.lookup(&name(c, n)).unwrap();
        let drv = id('b', "hello.drv");
        assert_eq!(recipe(&s, id('a', "hello")), Some(drv));
        assert_eq!(recipe(&s, drv), Some(drv));
        assert_eq!(recipe(&s, id('f', "hello.patch")), None);
    }

    #[test]
    fn inputs_direct_and_all() {
        let s = snap();
        let id = |c, n| s.lookup(&name(c, n)).unwrap();
        let mut e = Explorer::new(&s);
        let drv = id('b', "hello.drv");
        let gcc = Input::Recipe {
            path: id('c', "gcc.drv"),
            result: Some(500),
        };
        let bash = Input::Recipe {
            path: id('d', "bash.drv"),
            result: None,
        };
        let patch = Input::File {
            path: id('f', "hello.patch"),
        };
        assert_eq!(inputs(&s, &mut e, drv, false), [gcc, patch]);
        assert_eq!(inputs(&s, &mut e, drv, true), [gcc, bash, patch]);
    }

    /// hello's recipe, as `.drv` text: it takes gcc's `out` (not its `man`,
    /// which is here too), a recipe whose result isn't here, and a patch.
    fn recipes() -> impl Fn(&str) -> Option<String> {
        let path = |c, n| format!("/nix/store/{}", name(c, n));
        let texts: std::collections::HashMap<String, String> = [
            (
                path('b', "hello.drv"),
                format!(
                    r#"Derive([("out","{}","","")],[("{}",["out"]),("{}",["out"])],["{}"],"x","b",[],[])"#,
                    path('a', "hello"),
                    path('c', "gcc.drv"),
                    path('m', "zlib.drv"),
                    path('f', "hello.patch"),
                ),
            ),
            (
                path('c', "gcc.drv"),
                format!(
                    r#"Derive([("man","{}","",""),("out","{}","","")],[],[],"x","b",[],[])"#,
                    path('h', "gcc-man"),
                    path('g', "gcc"),
                ),
            ),
            (
                path('m', "zlib.drv"),
                format!(r#"Derive([("out","{}","","")],[],[],"x","b",[],[])"#, path('z', "zlib")),
            ),
        ]
        .into();
        move |p: &str| texts.get(p).cloned()
    }

    fn cached(nar: u64, download: u64, refs: &[(char, &str)]) -> crate::cost::Cached {
        crate::cost::Cached {
            nar_bytes: nar,
            download_bytes: Some(download),
            refs: refs.iter().map(|(c, n)| name(*c, n)).collect(),
        }
    }

    #[test]
    fn what_building_takes_counts_what_is_here_and_what_a_cache_has() {
        let raws = vec![
            raw('h', "gcc-man", 900, &[]),
            raw('a', "hello", 100, &[]),
            raw(
                'b',
                "hello.drv",
                1,
                &[('c', "gcc.drv"), ('f', "hello.patch")],
            ),
            raw('c', "gcc.drv", 1, &[]),
            raw('f', "hello.patch", 7, &[]),
            // Needed only by what the cache has.
            raw('g', "gcc", 500, &[]),
            raw('k', "libc", 40, &[]),
            raw('m', "zlib.drv", 1, &[]),
        ];
        let s = Snapshot::from_raw(raws, &[]);
        let mut e = Explorer::new(&s);
        let drv = s.lookup(&name('b', "hello.drv")).unwrap();
        // zlib isn't here; the cache has it, and what it needs: libc, which
        // is here, and minizip, which isn't.
        let mut asked = Vec::new();
        let t = takes_with(&s, &mut e, drv, recipes(), |p| {
            asked = p.to_vec();
            let has = [
                (
                    name('z', "zlib"),
                    cached(30, 10, &[('k', "libc"), ('y', "minizip")]),
                ),
                (name('y', "minizip"), cached(20, 5, &[])),
            ]
            .into();
            crate::cost::Walked {
                has,
                unreached: vec![],
            }
        })
        .unwrap();
        assert_eq!(asked, [format!("/nix/store/{}", name('z', "zlib"))]);
        // The patch, gcc and libc; not gcc's manual, which the build
        // doesn't take.
        assert_eq!((t.here_bytes, t.here_paths), (7 + 500 + 40, 3));
        assert_eq!((t.fetched_bytes, t.fetched_paths), (50, 2));
        assert_eq!(t.download_bytes, Some(15));
        assert_eq!(t.bytes, 597);
        assert!(t.built.is_empty() && t.unreached.is_empty());
    }

    #[test]
    fn what_no_cache_has_is_built_and_counted_apart() {
        let s = snap();
        let mut e = Explorer::new(&s);
        let drv = s.lookup(&name('b', "hello.drv")).unwrap();
        let read = |p: &str| {
            if p.ends_with("zlib.drv") {
                return Some(format!(
                    r#"Derive([("out","/nix/store/{}","","")],[],[],"x","b",[],[])"#,
                    name('z', "zlib")
                ));
            }
            recipes()(p)
        };
        let t = takes_with(&s, &mut e, drv, read, |_| Default::default()).unwrap();
        assert_eq!(t.built, ["zlib"]);
        assert_eq!((t.fetched_paths, t.download_bytes), (0, None));
        // gcc and the patch; nothing from a cache.
        assert_eq!(t.bytes, t.here_bytes);
        assert_eq!(t.here_bytes, 500 + 7);
    }

    #[test]
    fn with_everything_here_no_cache_is_asked() {
        let s = snap();
        let mut e = Explorer::new(&s);
        let drv = s.lookup(&name('b', "hello.drv")).unwrap();
        // hello.drv taking only gcc and the patch, both here.
        let read = |p: &str| {
            let t = recipes()(p)?;
            Some(t.replace(
                &format!(r#",("/nix/store/{}",["out"])"#, name('m', "zlib.drv")),
                "",
            ))
        };
        let t = takes_with(&s, &mut e, drv, read, |_| panic!("asked a cache")).unwrap();
        assert_eq!((t.bytes, t.fetched_paths), (507, 0));
        assert!(t.asked.is_empty());
    }

    #[test]
    fn what_no_cache_could_be_asked_about_is_not_called_built() {
        let s = snap();
        let mut e = Explorer::new(&s);
        let drv = s.lookup(&name('b', "hello.drv")).unwrap();
        let read = |p: &str| {
            if p.ends_with("zlib.drv") {
                return Some(format!(
                    r#"Derive([("out","/nix/store/{}","","")],[],[],"x","b",[],[])"#,
                    name('z', "zlib")
                ));
            }
            recipes()(p)
        };
        let t = takes_with(&s, &mut e, drv, read, |_| crate::cost::Walked {
            has: Default::default(),
            unreached: vec![name('z', "zlib")],
        })
        .unwrap();
        assert_eq!(t.unreached, ["zlib"]);
        assert!(t.built.is_empty(), "{:?}", t.built);
    }

    #[test]
    fn an_input_known_only_once_built_is_named_by_its_recipe() {
        let s = snap();
        let mut e = Explorer::new(&s);
        let drv = s.lookup(&name('b', "hello.drv")).unwrap();
        // zlib content-addressed: no path in its recipe.
        let read = |p: &str| {
            if p.ends_with("zlib.drv") {
                return Some(
                    r#"Derive([("out","","r:sha256","")],[],[],"x","b",[],[])"#.to_string(),
                );
            }
            recipes()(p)
        };
        let t = takes_with(&s, &mut e, drv, read, |_| {
            panic!("asked a cache about nothing")
        })
        .unwrap();
        assert_eq!(t.built, ["zlib"]);
    }
}
