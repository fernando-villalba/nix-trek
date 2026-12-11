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
}
