//! Projects that keep things in the store: what `nix build` left a link to,
//! and dev shells. Both are soon made again, and easily forgotten.

use std::collections::{BTreeMap, HashSet};
use std::path::Path;

use crate::graph::Marks;
use crate::load::Loaded;
use crate::roots::RootKind;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Project {
    /// Its folder, which names it for good.
    pub dir: String,
    /// The links that keep things.
    pub links: Vec<String>,
    pub builds: usize,
    pub shells: usize,
    /// When the newest of them was made (Unix seconds).
    pub made: Option<u64>,
    /// What a cleanup frees more of without them.
    pub frees: u64,
}

impl Project {
    /// What to call it: its one link, when it has only one (a build
    /// left in your home folder isn't "~"), or else its folder.
    pub fn name(&self) -> &str {
        match self.links.as_slice() {
            [one] if self.shells == 0 => one,
            _ => &self.dir,
        }
    }

    /// "2 builds and a dev shell"
    pub fn what(&self) -> String {
        let builds = match self.builds {
            0 => None,
            1 => Some("a build".to_string()),
            n => Some(format!("{n} builds")),
        };
        // One shell takes several links.
        let shell = (self.shells > 0).then(|| "a dev shell".to_string());
        let all: Vec<String> = builds.into_iter().chain(shell).collect();
        all.join(" and ")
    }

    pub fn older_than(&self, days: u64) -> bool {
        let old = |m| crate::load::now().saturating_sub(m) >= days.saturating_mul(86_400);
        days == 0 || self.made.is_some_and(old)
    }

    /// Whether a link is one of its.
    pub fn has(&self, link: &str) -> bool {
        self.links.iter().any(|l| l == link)
    }
}

/// Yours, the ones that free most first.
pub fn projects(l: &Loaded) -> Vec<Project> {
    let mut by: BTreeMap<String, Project> = BTreeMap::new();
    // Each project's builds, by what made them.
    let mut made_by: BTreeMap<String, Vec<(String, Option<u32>)>> = BTreeMap::new();
    for root in &l.roots {
        let build = root.kind == RootKind::BuildResult;
        if root.hidden || !(build || root.kind == RootKind::DevShell) || !removable(&root.link) {
            continue;
        }
        let dir = folder(&root.link);
        let p = by.entry(dir.clone()).or_insert_with(|| Project {
            dir,
            ..Project::default()
        });
        if build {
            let id = l.snapshot.lookup(&root.target);
            let drv = id.map(|v| l.snapshot.deriver[v as usize]);
            let drv = drv.filter(|&d| d != crate::graph::NONE);
            made_by
                .entry(p.dir.clone())
                .or_default()
                .push((root.link.clone(), drv));
        } else {
            p.shells += 1;
        }
        p.made = p.made.max(made(&root.link));
        p.links.push(root.link.clone());
    }
    let mut all: Vec<Project> = by.into_values().collect();
    let mut marks = Marks::new(l.snapshot.len());
    for p in &mut all {
        p.builds = builds(made_by.remove(&p.dir).unwrap_or_default());
        p.links.sort();
        p.links.dedup();
        p.frees = frees(l, &mut marks, p);
    }
    all.sort_by_key(|p| (std::cmp::Reverse(p.frees), p.dir.clone()));
    all
}

/// How many builds some links are: `result` and `result-man` of one
/// `nix build` are one, as one recipe made both. A link whose recipe isn't
/// known counts as one of its own.
fn builds(links: Vec<(String, Option<u32>)>) -> usize {
    let mut seen = HashSet::new();
    let mut n = 0;
    for (link, drv) in links {
        let new = match drv {
            Some(d) => seen.insert(Ok(d)),
            None => seen.insert(Err(link)),
        };
        n += usize::from(new);
    }
    n
}

/// `~/x/.direnv/flake-profile-a` and `~/x/result` are both `~/x`'s. Under
/// direnv's `layouts`, each folder is one project's, by a name direnv made.
fn folder(link: &str) -> String {
    let inside = crate::roots::SHELLS
        .iter()
        .find_map(|d| Some((d, link.split_once(d)?)));
    match inside {
        Some((&"/direnv/layouts/", (dir, rest))) => {
            let name = rest.split('/').next().unwrap_or(rest);
            format!("{dir}/direnv/layouts/{name}")
        }
        Some((_, (dir, _))) if !dir.is_empty() => dir.to_string(),
        None => match link.rsplit_once('/') {
            Some((dir, _)) if !dir.is_empty() => dir.to_string(),
            _ => "/".to_string(),
        },
        Some(_) => "/".to_string(),
    }
}

/// A link to something in the store, in a folder of yours that nobody else
/// can change, or a link of yours in a sticky folder like /tmp, where
/// nobody else can rename or remove it. Checked again just before it is
/// removed.
///
/// Another user must not be able to make one of yours look like theirs, or
/// theirs like yours: so no linked folder anywhere on the way (which
/// `metadata` would follow), and every folder above belongs to you or root,
/// and can't be written by others unless it's sticky like /tmp.
pub fn removable(link: &str) -> bool {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    let me = crate::system::effective_uid();
    let Some(parent) = Path::new(link).parent() else {
        return false;
    };
    // Nix's own links, and the running system's, are never a project's.
    let nix = ["/nix/", "/run/", "/proc/"]
        .iter()
        .any(|d| link.starts_with(d));
    let plain = std::fs::canonicalize(parent).is_ok_and(|c| c == parent);
    let safe = |dir: &Path, own: bool| {
        std::fs::symlink_metadata(dir).is_ok_and(|m| {
            let mode = m.permissions().mode();
            let others_write = mode & 0o022 != 0 && mode & 0o1000 == 0;
            m.is_dir() && (m.uid() == me || (!own && m.uid() == 0)) && !others_write
        })
    };
    // In a sticky folder (root's /tmp) only the link's owner can rename
    // or remove it, so a link of yours there stays yours.
    let sticky_and_mine = std::fs::symlink_metadata(parent).is_ok_and(|m| {
        m.is_dir() && m.permissions().mode() & 0o1000 != 0 && (m.uid() == me || m.uid() == 0)
    }) && std::fs::symlink_metadata(link).is_ok_and(|m| m.uid() == me);
    is_link_to_store(link)
        && !nix
        && plain
        && (safe(parent, true) || sticky_and_mine)
        && parent.ancestors().skip(1).all(|d| safe(d, false))
}

/// Nothing else may ever be removed: checked again just before it is.
pub(crate) fn is_link_to_store(link: &str) -> bool {
    Path::new(link).is_absolute()
        && std::fs::read_link(link).is_ok_and(|to| to.starts_with("/nix/store"))
}

fn made(link: &str) -> Option<u64> {
    let m = std::fs::symlink_metadata(link).ok()?.modified().ok()?;
    Some(m.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs())
}

fn frees(l: &Loaded, marks: &mut Marks, p: &Project) -> u64 {
    let a = &l.analysis;
    let links: HashSet<&str> = p.links.iter().map(|l| l.as_str()).collect();
    let stays = |&r: &usize| !links.contains(l.roots[r].link.as_str());
    let keep: Vec<u32> = a
        .holders
        .iter()
        .filter(|h| h.roots.iter().any(stays))
        .map(|h| h.target)
        .collect();
    let mut kept = 0u64;
    marks.reach(&a.gc, &keep, |v| kept += l.snapshot.nar_size[v as usize]);
    a.live_bytes.saturating_sub(kept)
}

/// For tests: a project whose links are roots of the fixture, wherever they
/// are.
pub fn sample() -> Project {
    Project {
        dir: "/home/alice/src/moo".into(),
        links: vec!["/home/alice/src/moo/result".into()],
        builds: 1,
        shells: 0,
        made: Some(1_700_000_000),
        frees: 5 << 20,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_belong_to_the_folder_they_are_for() {
        assert_eq!(folder("/home/a/x/result-man"), "/home/a/x");
        assert_eq!(folder("/result"), "/");
        assert_eq!(folder("/.direnv/flake-profile-1"), "/");
        assert_eq!(folder("/home/a/x/.direnv/flake-profile-1"), "/home/a/x");
        assert_eq!(folder("/home/a/x/.direnv/inputs/abc"), "/home/a/x");
        assert_eq!(
            folder("/home/a/x/.devbox/nix/profile/default-1-link"),
            "/home/a/x"
        );
        assert_eq!(
            folder("/home/a/.cache/direnv/layouts/x/flake-inputs/abc"),
            "/home/a/.cache/direnv/layouts/x"
        );
        let p = |builds, shells| Project {
            builds,
            shells,
            ..Project::default()
        };
        assert_eq!(p(1, 0).what(), "a build");
        let one = Project {
            dir: "/home/a".into(),
            builds: 1,
            links: vec!["/home/a/update-unstable".into()],
            ..Project::default()
        };
        assert_eq!(one.name(), "/home/a/update-unstable");
        assert_eq!(p(3, 4).what(), "3 builds and a dev shell");
    }

    #[test]
    fn a_build_with_several_outputs_is_one_build() {
        let l = |s: &str, d| (s.to_string(), d);
        let all = vec![
            l("x/result", Some(7)),
            l("x/result-man", Some(7)),
            l("x/r2", Some(8)),
        ];
        assert_eq!(builds(all), 2);
        assert_eq!(
            builds(vec![l("x/result", None), l("x/result-man", None)]),
            2
        );
        // The same link twice (a root seen twice) is one.
        assert_eq!(builds(vec![l("x/result", None), l("x/result", None)]), 1);
    }

    #[test]
    fn only_a_link_to_the_store_may_go() {
        let Some(dir) = crate::fixture::owned_scratch("projects") else {
            return;
        };
        let at = |n: &str| dir.join(n).to_string_lossy().into_owned();
        std::fs::write(at("file"), "mine").unwrap();
        let _ = std::os::unix::fs::symlink("/nix/store/abc-x", at("result"));
        let _ = std::os::unix::fs::symlink(at("file"), at("elsewhere"));
        assert!(removable(&at("result")));
        assert!(!removable(&at("file")));
        assert!(!removable(&at("elsewhere")));
        assert!(!removable(&at("gone")));
        assert!(!is_link_to_store("result"));
        // A folder of yours reached through a link isn't where it says.
        let _ = std::os::unix::fs::symlink(&dir, at("through"));
        assert!(!removable(&format!("{}/result", at("through"))));
        // Nor is one others can write to.
        std::fs::create_dir_all(at("open")).unwrap();
        let _ = std::os::unix::fs::symlink("/nix/store/abc-x", at("open/result"));
        assert!(removable(&at("open/result")));
        use std::os::unix::fs::PermissionsExt;
        let open = std::fs::Permissions::from_mode(0o777);
        std::fs::set_permissions(at("open"), open).unwrap();
        assert!(!removable(&at("open/result")));
        // Unless it's sticky, like /tmp: then nobody else can rename or
        // remove a link of yours there.
        let sticky = std::fs::Permissions::from_mode(0o1777);
        std::fs::set_permissions(at("open"), sticky).unwrap();
        assert!(removable(&at("open/result")));
        assert!(!removable("/run/current-system"));
        assert!(made(&at("result")).is_some());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn what_a_project_alone_keeps_is_what_it_frees() {
        let l = crate::fixture::loaded();
        let mut marks = Marks::new(l.snapshot.len());
        let h = &l.analysis.holders;
        let build = h.iter().find(|h| {
            let mut roots = h.roots.iter();
            roots.all(|&r| l.roots[r].kind == RootKind::BuildResult)
        });
        let build = build.unwrap();
        let p = Project {
            links: build
                .roots
                .iter()
                .map(|&r| l.roots[r].link.clone())
                .collect(),
            ..Project::default()
        };
        assert_eq!(frees(&l, &mut marks, &p), build.frees_alone_bytes);
        assert_eq!(frees(&l, &mut marks, &Project::default()), 0);
    }
}
