//! Noticing that something changed, cheaply.
//!
//! The database is not the only source: a rollback changes a profile link
//! without touching it, and `nix build -o result` of a path that already
//! exists only adds a GC root. So we watch every place that can change on
//! its own. A fingerprint is a handful of `stat` calls, so checking every
//! couple of seconds costs nothing measurable.
//!
//! Running programs come and go without leaving a trace here; their roots
//! are re-read on refresh, and views show when they were read.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use crate::roots::Root;

/// How long to wait before reading again after a reading failed, given the
/// last wait: 5 s, then twice as long each time, up to a minute (each try
/// is a whole reading).
pub fn retry_after(last: Option<Duration>) -> Duration {
    last.map_or(Duration::from_secs(5), |w| {
        (w * 2).min(Duration::from_secs(60))
    })
}

/// How long to rest after a reading that took `took` before reading again
/// for a change nobody asked about: ten times as long, from 2 s to 30 s.
/// While a build changes the store every second, nix-trek then takes at
/// most a tenth of a core from it.
pub fn rest_after(took: Duration) -> Duration {
    (took * 10).clamp(Duration::from_secs(2), Duration::from_secs(30))
}

/// When something last changed, and its size; `None` if it isn't there.
type Stat = Option<(SystemTime, u64)>;

/// Listing roots makes Nix delete links in `gcroots/auto` whose target is
/// gone, which is no change worth reading everything again for. So that
/// folder's own time isn't looked at, nor such links: only the targets that
/// are there. A root added or removed still changes it, during a reading or
/// not.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fingerprint {
    store: Vec<Stat>,
    roots: Vec<Stat>,
    /// Profiles found by the last reading, anywhere: each profile's link and
    /// its generations' links.
    profiles: BTreeMap<PathBuf, Stat>,
}

impl Fingerprint {
    /// Profiles the watcher has only now begun to follow are taken as they
    /// are now: they weren't watched while it read. The rest stay as they
    /// were before, so a change during the reading still counts.
    pub fn follow_new(&mut self, now: &Fingerprint) {
        for (p, s) in &now.profiles {
            self.profiles.entry(p.clone()).or_insert(*s);
        }
        self.profiles.retain(|p, _| now.profiles.contains_key(p));
    }
}

pub struct Watcher {
    paths: Vec<PathBuf>,
    roots: Vec<PathBuf>,
    profiles: BTreeSet<PathBuf>,
}

impl Watcher {
    pub fn new(db_path: &Path) -> Watcher {
        let mut paths = vec![
            db_path.to_path_buf(),
            PathBuf::from(format!("{}-wal", db_path.display())),
            PathBuf::from("/nix/var/nix/profiles"),
            PathBuf::from("/run/current-system"),
        ];
        if let Ok(user) = std::env::var("USER") {
            paths.push(PathBuf::from(format!(
                "/nix/var/nix/profiles/per-user/{user}"
            )));
        }
        // Where Nix keeps a new profile of yours: XDG_STATE_HOME, else
        // ~/.local/state.
        let state = std::env::var_os("XDG_STATE_HOME")
            .map(PathBuf::from)
            .or_else(|| Some(PathBuf::from(std::env::var_os("HOME")?).join(".local/state")));
        if let Some(state) = state.filter(|s| s.is_absolute()) {
            paths.push(state.join("nix/profiles"));
        }
        Watcher {
            paths,
            roots: vec![PathBuf::from("/nix/var/nix/gcroots")],
            profiles: BTreeSet::new(),
        }
    }

    /// Watches every profile a reading found, wherever it is (`nix-env -p`,
    /// root's, `nixos-rebuild -p`). A switch, a rollback or a new generation
    /// replaces the profile's link, and deleting a generation removes its
    /// link, so those links are all that's looked at. Not the folder: a
    /// profile made with `nix develop --profile ./dev` sits in a project,
    /// where editors and Git change files all the time.
    pub fn follow(&mut self, roots: &[Root]) {
        // A dev shell's profile is one too.
        let shell = |r: &Root| {
            r.kind == crate::roots::RootKind::DevShell
                && crate::roots::profile_of(&r.link).is_some()
        };
        self.profiles = roots
            .iter()
            .filter(|r| crate::report::generation_of(&r.kind).is_some() || shell(r))
            .flat_map(|r| {
                let profile = crate::roots::profile_of(&r.link);
                [Some(r.link.as_str()), profile].into_iter().flatten()
            })
            .map(PathBuf::from)
            .collect();
    }

    pub fn fingerprint(&self) -> Fingerprint {
        let mut roots = stat_all(&self.roots);
        roots.extend(auto_root_targets());
        let profiles: Vec<PathBuf> = self.profiles.iter().cloned().collect();
        Fingerprint {
            store: stat_all(&self.paths),
            roots,
            profiles: profiles.iter().cloned().zip(stat_all(&profiles)).collect(),
        }
    }
}

fn stat_all(paths: &[PathBuf]) -> Vec<Stat> {
    let stat = |p: &PathBuf| {
        // symlink_metadata: a profile switch replaces the link itself,
        // which gives it a new modification time.
        let m = std::fs::symlink_metadata(p).ok()?;
        Some((m.modified().ok()?, m.len()))
    };
    paths.iter().map(stat).collect()
}

/// `nix build -o result` registers an indirect root in
/// `/nix/var/nix/gcroots/auto` pointing at the `result` link. Deleting
/// `result` changes nothing in that folder, so watch the links' targets:
/// those that are there, and when each last changed.
fn auto_root_targets() -> Vec<Stat> {
    let Ok(dir) = std::fs::read_dir("/nix/var/nix/gcroots/auto") else {
        return Vec::new();
    };
    let links = dir.filter_map(|e| e.ok());
    let targets: Vec<PathBuf> = links
        .filter_map(|e| std::fs::read_link(e.path()).ok())
        .collect();
    targets_in(&targets)
}

/// The targets that are there, in order.
fn targets_in(targets: &[PathBuf]) -> Vec<Stat> {
    let mut out: Vec<Stat> = targets
        .iter()
        .filter_map(|t| {
            let m = std::fs::symlink_metadata(t).ok()?;
            Some(Some((m.modified().ok()?, m.len())))
        })
        .collect();
    out.sort();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failed_reading_is_tried_again_less_and_less_often() {
        let s = Duration::from_secs;
        assert_eq!(retry_after(None), s(5));
        assert_eq!(retry_after(Some(s(5))), s(10));
        assert_eq!(retry_after(Some(s(40))), s(60));
        assert_eq!(retry_after(Some(s(60))), s(60));
    }

    #[test]
    fn a_change_is_read_after_a_rest_that_grows_with_the_reading() {
        let ms = Duration::from_millis;
        assert_eq!(rest_after(ms(20)), ms(2000));
        assert_eq!(rest_after(ms(600)), ms(6000));
        assert_eq!(rest_after(ms(9000)), ms(30_000));
    }

    #[test]
    fn a_profile_found_by_a_reading_is_watched_from_then_on() {
        let at = |n: u64| Some((SystemTime::UNIX_EPOCH, n));
        let fp = |profiles: &[(&str, u64)]| Fingerprint {
            store: vec![at(1)],
            roots: vec![at(1)],
            profiles: profiles
                .iter()
                .map(|(p, n)| (PathBuf::from(p), at(*n)))
                .collect(),
        };
        // Taken before the reading, which found /p.
        let mut seen = fp(&[]);
        seen.follow_new(&fp(&[("/p", 1)]));
        assert_eq!(seen, fp(&[("/p", 1)]));
        // Then it's switched: that's a change.
        assert_ne!(seen, fp(&[("/p", 2)]));
        // One already watched that changed while it read still counts.
        let mut seen = fp(&[("/p", 1)]);
        seen.follow_new(&fp(&[("/p", 2)]));
        assert_ne!(seen, fp(&[("/p", 2)]));
    }

    #[test]
    fn a_profile_anywhere_is_followed() {
        let root =
            |link: &str| crate::roots::classify(link, "/nix/store/x".into(), &Default::default());
        let mut w = Watcher::new(Path::new("/nowhere/db.sqlite"));
        w.follow(&[
            root("/home/me/proj/my-shell-2-link"),
            root("/home/me/result"),
        ]);
        let want: BTreeSet<PathBuf> = ["/home/me/proj/my-shell", "/home/me/proj/my-shell-2-link"]
            .map(PathBuf::from)
            .into();
        assert_eq!(w.profiles, want);
    }

    #[test]
    fn a_dev_shells_profile_is_followed() {
        let dir = std::env::temp_dir().join(format!("trek-devwatch-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let env = dir.join(format!("{}-hello-env", "a".repeat(32)));
        std::fs::write(&env, "declare -x HOME").unwrap();
        let link = "/home/me/proj/dev-1-link";
        let r = crate::roots::classify(link, env.display().to_string(), &Default::default());
        assert_eq!(r.kind, crate::roots::RootKind::DevShell);
        let mut w = Watcher::new(Path::new("/nowhere/db.sqlite"));
        w.follow(&[r]);
        let want: BTreeSet<PathBuf> = ["/home/me/proj/dev", link].map(PathBuf::from).into();
        assert_eq!(w.profiles, want);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn only_a_profiles_own_links_are_watched_not_its_folder() {
        let dir = std::env::temp_dir().join(format!("trek-profile-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let link = |name: &str, to: &str| std::os::unix::fs::symlink(to, dir.join(name)).unwrap();
        link("dev-1-link", "/nix/store/a");
        link("dev-10-link", "/nix/store/b");
        link("dev", "dev-1-link");
        let root = |name: &str| {
            let link = dir.join(name).display().to_string();
            crate::roots::classify(&link, "/nix/store/a".into(), &Default::default())
        };
        let mut w = Watcher::new(Path::new("/nowhere/db.sqlite"));
        w.follow(&[root("dev-1-link"), root("dev-10-link")]);
        let at_first = w.fingerprint();

        // Editors, saves and Git in the project folder: no change.
        std::fs::write(dir.join(".notes.swp"), "x").unwrap();
        std::fs::write(dir.join("notes"), "x").unwrap();
        std::fs::remove_file(dir.join("notes")).unwrap();
        let unrelated = w.fingerprint();

        // A switch replaces the profile's link.
        std::fs::remove_file(dir.join("dev")).unwrap();
        link("dev", "dev-10-link");
        let switched = w.fingerprint();

        // Deleting a generation removes its link.
        std::fs::remove_file(dir.join("dev-1-link")).unwrap();
        let deleted = w.fingerprint();

        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(at_first, unrelated);
        assert_ne!(unrelated, switched);
        assert_ne!(switched, deleted);
    }

    #[test]
    fn links_nix_tidies_away_are_no_change() {
        let dir = std::env::temp_dir().join(format!("trek-auto-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (live, dead) = (dir.join("result"), dir.join("gone"));
        std::fs::write(&live, "").unwrap();
        let before = targets_in(&[live.clone(), dead.clone()]);
        // Nix removed the link to `gone`: only live targets are looked at.
        let after = targets_in(std::slice::from_ref(&live));
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(before, after);
        assert_eq!(after.len(), 1);
    }
}
