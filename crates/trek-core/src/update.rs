//! What an update would change, before you make it.
//!
//! An update is your config, unchanged, against a newer nixpkgs. Nix can
//! evaluate it against any nixpkgs without writing that down anywhere, and
//! without building: the packages it would give are in the answer
//! (`preview.nix`). Doing that for the nixpkgs you have and for the newer
//! one, and comparing, is the preview.
//!
//! Nothing here runs unless asked for: it downloads nixpkgs, and leaves a
//! copy in the store as garbage.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::process::Command;

use serde::{Deserialize, Serialize};

use crate::history::{Profile, package};
use crate::installed::{Allow, Config, Origin, Origins};
use crate::load::Loaded;
use crate::nixpkgs::curl;
use crate::progress::{Phase, Progress};
use crate::rebuild::{Rebuild, Whole};
use crate::roots::printable;

/// The nixpkgs a config uses, and where newer ones come from.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Source {
    /// "nixos-25.11"; `None` when it follows something without a name.
    pub channel: Option<String>,
    /// The commit in use, as much of it as is known.
    pub revision: Option<String>,
    /// When that commit was made (Unix seconds).
    pub date: Option<u64>,
    /// A flake's input, and what it follows; `None` for channels.
    #[serde(skip)]
    pub input: Option<Input>,
    /// The flake has several nixpkgs, and nothing says which one the
    /// machine uses: all of them, by name, the one taken first. Empty when
    /// there is one, or the system running now says which.
    pub of_several: Vec<String>,
    /// Channels only: root's channel list couldn't be read (only root
    /// can), so `channel` is what NixOS's version says, and the version
    /// never says `-small`. False when a list said, and for flakes.
    pub channel_guessed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Input {
    /// What flake.nix calls it.
    pub name: String,
    /// What it follows: `github:NixOS/nixpkgs/nixos-unstable`.
    pub url: String,
}

/// What following a nixpkgs would mean.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// None: a rebuild with the nixpkgs you have, and your edits.
    Rebuild,
    /// Every input of your flake at its newest, nixpkgs and the rest:
    /// what `nix flake update` would do. In place of `Latest` for a flake.
    Flake,
    /// The latest of what you follow already.
    Latest,
    /// A newer NixOS.
    Release,
    /// Where the next release is made.
    Unstable,
}

/// A nixpkgs to preview.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Target {
    /// "nixos-26.11", or what the flake follows.
    pub name: String,
    pub revision: Option<String>,
    pub kind: Kind,
    /// What to have Nix use as nixpkgs.
    #[serde(skip)]
    url: String,
}

impl Target {
    /// A rebuild of the config as it is.
    pub fn rebuild() -> Target {
        Target {
            name: "rebuild".into(),
            revision: None,
            kind: Kind::Rebuild,
            url: String::new(),
        }
    }

    pub fn url(&self) -> &str {
        &self.url
    }
}

/// Where you stand.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Check {
    pub have: Source,
    /// The one you have is the latest. `None`: can't tell.
    pub latest: Option<bool>,
    /// This release gets no more fixes: its support ended, about a month
    /// after the next release came out.
    pub ended: bool,
    /// What there is to preview.
    pub targets: Vec<Target>,
    /// What couldn't be asked, in words: "couldn't ask about
    /// nixos-unstable: channels.nixos.org answered 503". What was learned
    /// stands; empty when every answer came.
    pub unreached: Vec<String>,
}

/// What a name's paths take in two closures.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Sized {
    pub name: String,
    pub bytes_before: u64,
    pub bytes_after: u64,
}

impl Sized {
    /// "1.2 MiB → 1.3 MiB (+84 KiB)"
    pub fn words(&self) -> String {
        crate::format::resized(self.bytes_before, self.bytes_after)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Change {
    pub name: String,
    /// `None`: it's new.
    pub old: Option<String>,
    /// `None`: it goes.
    pub new: Option<String>,
    /// Your config asks for it; `None` when that isn't known.
    pub yours: Option<bool>,
    /// What asks for it, when that's known.
    pub origin: Option<Origin>,
    /// Not one of the system's packages but something they need.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub dependency: bool,
    /// The one package that needs it, when only one does: it's part of it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub inside: Option<String>,
    /// Its own version stayed: `old` and `new` are those of this, inside it
    /// alone (man-db, via groff 1.23.0 → 1.24.2).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub via: Option<String>,
    /// Its store path: the new one, or the old when it goes. Only where it's
    /// known which (between generations, and what would be downloaded).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// The other packages that came, or went, with it, needed by it alone
    /// (git brings gettext and perl's modules), biggest first.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub brought: Vec<Change>,
    /// What its paths that came, or went, take: only where it's worked out
    /// (what a package brought).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bytes: Option<u64>,
    /// New as yours, but on disk already, there for something else.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub was_there: bool,
    /// What every path of its name takes in the old closure and the new,
    /// as `nix store diff-closures` sums them: only where both closures
    /// are known (between generations, and an update worked out whole).
    /// In an update, what would be built here counts 0 until it is.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bytes_before: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bytes_after: Option<u64>,
}

impl Change {
    /// "via groff 1.23.0 → 1.24.2", "via libaio, new 0.3.113": what changed
    /// inside one whose own version stayed. `None` for any other.
    pub fn via_words(&self) -> Option<String> {
        let via = self.via.as_ref()?;
        let v = |v: &Option<String>| v.clone().unwrap_or_default();
        Some(match (&self.old, &self.new) {
            (None, new) => format!("via {via}, new {}", v(new)),
            (old, None) => format!("via {via} {}, gone", v(old)),
            (old, new) => format!("via {via} {} → {}", v(old), v(new)),
        })
    }

    /// What came or went with it ("72.4 MiB"), else how its size changed
    /// as diff-closures says it ("+1.2 MiB"); `None` when neither is known.
    pub fn size_words(&self) -> Option<String> {
        let bytes = crate::format::bytes;
        match (self.bytes, self.bytes_before, self.bytes_after) {
            (Some(b), ..) if b > 0 => Some(bytes(b)),
            // Came or went: what it takes, not a difference from nothing.
            (None, _, Some(a)) if self.old.is_none() && a > 0 => Some(bytes(a)),
            (None, Some(b), _) if self.new.is_none() && b > 0 => Some(bytes(b)),
            (None, Some(b), Some(a)) if a != b && self.old.is_some() && self.new.is_some() => {
                Some(crate::format::delta(b, a))
            }
            _ => None,
        }
    }

    /// For a closer look: "1.2 MiB → 1.3 MiB (+84 KiB)" where it stayed,
    /// what it takes where it came or went.
    pub fn size_detail(&self) -> Option<String> {
        let (b, a) = (self.bytes_before?, self.bytes_after?);
        Some(match (&self.old, &self.new) {
            (None, _) => crate::format::bytes(a),
            (_, None) => crate::format::bytes(b),
            _ => crate::format::resized(b, a),
        })
    }

    /// The first number of its version changes: more than a fix.
    pub fn major(&self) -> bool {
        let first = |v: &Option<String>| -> Option<u64> {
            let v = v.as_deref()?;
            v.split(|c: char| !c.is_ascii_digit()).next()?.parse().ok()
        };
        matches!((first(&self.old), first(&self.new)), (Some(a), Some(b)) if a != b)
    }
}

/// "13 more store changes, without versions": what heads a preview's or a
/// comparison's `more`.
pub fn more_store_changes(n: usize) -> String {
    let n = crate::format::plural(n as u64, "more store change", "more store changes");
    format!("{n}, without versions")
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Preview {
    /// Which of the flake's machines it is about.
    pub machine: Option<String>,
    /// NixOS's versions, before and after.
    pub old_version: String,
    pub new_version: String,
    pub changes: Vec<Change>,
    /// Packages that stay as they are, yours and all.
    pub same: usize,
    pub yours_same: usize,
    /// The kernel's versions, when it changes: that takes a restart.
    pub kernel: Option<(String, String)>,
    /// What NixOS would warn about, that it doesn't already.
    pub warnings: Vec<String>,
    /// Why your config wouldn't build with it.
    pub problems: Vec<String>,
    /// It wouldn't build as it is now either: those problems aren't the
    /// update's.
    pub broken_already: bool,
    /// The rest of what a rebuild would change.
    pub rebuild: Option<Rebuild>,
    /// How many packages were only rebuilt, at the same version, and what
    /// their new copies take: between generations.
    #[serde(skip_serializing_if = "is_zero")]
    pub rebuilt: usize,
    #[serde(skip_serializing_if = "is_zero_bytes")]
    pub rebuilt_bytes: u64,
    /// Those packages, by name.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub rebuilt_names: Vec<String>,
    /// Everything else that changed in the store, between generations:
    /// what has no version (unit files, wrappers, scripts), and the
    /// systems themselves. With the rest, all `nix store diff-closures`
    /// lists.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub more: Vec<Change>,
    /// What each of `rebuilt_names` takes before and after, in that order,
    /// as for `bytes_before`.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub rebuilt_sizes: Vec<Sized>,
    /// What the old closure and the new take in all, where both are known
    /// (as for `bytes_before`), and the difference.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub closure_bytes_before: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub closure_bytes_after: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub closure_delta_bytes: Option<i64>,
    /// What would be built here with nothing like it in the running system,
    /// by name: its size is known only once it's built, so
    /// `closure_bytes_after` counts it 0 (an update from a channel builds
    /// nixpkgs' own source, 200 MiB and more).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub unsized_built: Vec<String>,
    /// What would be downloaded that none of the caches asked gave a size
    /// for, by name: `closure_bytes_after` counts it 0, and nothing it
    /// needs.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub unsized_fetched: Vec<String>,
    /// For a flake updated: the inputs that would move, by name.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub inputs: Vec<Moved>,
}

/// "size with all it needs: 2.1 GiB → 2.2 GiB (+84 MiB)", when both are
/// known: what the system takes, not how much the store grows ("in all"
/// read as that, beside an update's "after cleanup").
pub fn closure_words(before: Option<u64>, after: Option<u64>) -> Option<String> {
    Some(format!(
        "size with all it needs: {}",
        crate::format::resized(before?, after?)
    ))
}

/// Whether `name` (or the package it is `inside`) is one of `mine`.
pub fn named_yours(mine: Option<&BTreeSet<String>>, name: &str, inside: Option<&String>) -> bool {
    mine.is_some_and(|m| m.contains(name) || inside.is_some_and(|i| m.contains(i)))
}

/// Whether a change of `changes` is yours. What the engine knows of the
/// package itself comes first; a dependency is yours when it is one of
/// `mine` (what Installed read), sits inside one of them, or is what one
/// of your packages wraps (chromium in chromium-libsecret).
pub fn is_yours(changes: &[Change], c: &Change, mine: Option<&BTreeSet<String>>) -> bool {
    if c.yours.is_some() && !c.dependency {
        return c.yours == Some(true);
    }
    let wraps = |name: &str| {
        let mut yours = changes
            .iter()
            .filter(|c| c.yours == Some(true) && !c.dependency);
        yours.any(|c| {
            c.name
                .strip_prefix(name)
                .is_some_and(|r| r.starts_with('-'))
        })
    };
    mine.is_some()
        && (named_yours(mine, &c.name, c.inside.as_ref()) || c.dependency && wraps(&c.name))
}

/// Says on each of `list` whether it is yours, as [`is_yours`] decides
/// against `changes`, so what the CLI prints and `--json` carries sort as
/// the app does. All are decided before any is marked: a dependency marked
/// yours mustn't make another one yours.
pub fn mark_yours(changes: &[Change], list: &mut [Change], mine: Option<&BTreeSet<String>>) {
    let yours: Vec<bool> = list.iter().map(|c| is_yours(changes, c, mine)).collect();
    for (c, y) in list.iter_mut().zip(yours) {
        if y {
            c.yours = Some(true);
        }
    }
}

fn is_zero(n: &usize) -> bool {
    *n == 0
}

fn is_zero_bytes(n: &u64) -> bool {
    *n == 0
}

impl Moved {
    /// How much newer: "12 days newer", or "a newer commit" when its lock
    /// doesn't say when either was made.
    pub fn newer(&self) -> String {
        match (self.from, self.to) {
            (Some(a), Some(b)) if b > a => {
                let days = (b - a) / 86_400;
                match days {
                    0 => "newer, from the same day".into(),
                    d => format!("{} newer", crate::format::plural(d, "day", "days")),
                }
            }
            (Some(a), Some(b)) if b < a => "an older commit".into(),
            _ => "another commit".into(),
        }
    }
}

/// An input of your flake that updating it would move.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Moved {
    pub name: String,
    /// When the commit it's at was made, and the one it would be at
    /// (seconds since 1970). `None`: its lock doesn't say.
    pub from: Option<u64>,
    pub to: Option<u64>,
}

/// The inputs of a flake (its own, not theirs) at another commit in `new`
/// than in `old`: two flake.lock texts.
pub(crate) fn moved(old: &str, new: &str) -> Vec<Moved> {
    let (Ok(old), Ok(new)) = (
        serde_json::from_str::<serde_json::Value>(old),
        serde_json::from_str::<serde_json::Value>(new),
    ) else {
        return vec![];
    };
    // Each input's locked commit, by its name in flake.nix. One that
    // follows another is left out: it moves with that one.
    let locked = |lock: &serde_json::Value, name: &str| {
        let root = lock["root"].as_str().unwrap_or("root");
        let id = lock["nodes"][root]["inputs"][name].as_str()?;
        Some(lock["nodes"][id]["locked"].clone())
    };
    let root = old["root"].as_str().unwrap_or("root");
    let Some(names) = old["nodes"][root]["inputs"].as_object() else {
        return vec![];
    };
    let mut out = Vec::new();
    for name in names.keys() {
        let (Some(a), Some(b)) = (locked(&old, name), locked(&new, name)) else {
            continue;
        };
        let at = |l: &serde_json::Value| l.get("rev").or(l.get("narHash")).cloned();
        if at(&a) != at(&b) {
            out.push(Moved {
                name: name.clone(),
                from: a["lastModified"].as_u64(),
                to: b["lastModified"].as_u64(),
            });
        }
    }
    out
}

/// What a preview comes to, in one word. The app, the CLI and its JSON
/// all say it from here, so they can't disagree.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    /// Nix says it wouldn't build: `problems` says why.
    WouldNotBuild,
    /// Nothing would change: a rebuild gives what is running, or an
    /// update the same packages.
    Nothing,
    /// What would change is listed.
    Listed,
    /// The system would change, but in nothing nix-trek can name: a user,
    /// a group or a startup script, say.
    Unnamed,
}

impl Preview {
    /// What one of `rebuilt_names` takes before and after, where known.
    pub fn rebuilt_size(&self, name: &str) -> Option<&Sized> {
        self.rebuilt_sizes.iter().find(|s| s.name == name)
    }

    /// "size with all it needs: 2.1 GiB → 2.2 GiB (+84 MiB)": what the closures take, where
    /// both are known.
    pub fn closure_words(&self) -> Option<String> {
        Some(format!("size with all it needs: {}", self.size_value()?))
    }

    /// "2.1 GiB → 2.2 GiB (+84 MiB)", and what it leaves out: what would be
    /// built here, whose size isn't known yet.
    pub fn size_value(&self) -> Option<String> {
        let resized = crate::format::resized(self.closure_bytes_before?, self.closure_bytes_after?);
        Some(match self.size_leaves_out() {
            None => resized,
            Some(s) => format!("{resized}, {s}"),
        })
    }

    /// What the size leaves out, when it does. What's built here is mostly
    /// small files NixOS writes, so no count: it would alarm. A download
    /// can be anything, so how many.
    pub fn size_leaves_out(&self) -> Option<String> {
        let built = "some of what's built here";
        let fetched = match self.unsized_fetched.len() {
            0 => None,
            1 => Some("a download no cache gave a size for".to_string()),
            n => Some(format!("{n} downloads no cache gave a size for")),
        };
        match (self.unsized_built.is_empty(), fetched) {
            (true, None) => None,
            (false, None) => Some(format!("not counting {built}")),
            (true, Some(f)) => Some(format!("not counting {f}")),
            (false, Some(f)) => Some(format!("not counting {f}, nor {built}")),
        }
    }

    /// How to say that the config wouldn't build, as a heading over
    /// `problems`: whether it's the update's doing. For an outcome of
    /// `WouldNotBuild`.
    pub fn would_not_build(&self) -> &'static str {
        match (&self.rebuild, self.broken_already) {
            (Some(_), _) => "your config wouldn't build",
            (None, true) => "your config wouldn't build, with it or without",
            (None, false) => "your config wouldn't build with it yet",
        }
    }

    /// Why there is no cost to work out, if there isn't: what it comes to
    /// takes nothing.
    pub fn takes_nothing(&self) -> Option<&'static str> {
        let running = self
            .rebuild
            .as_ref()
            .is_some_and(|r| r.applied == Some(true));
        match self.outcome() {
            Outcome::WouldNotBuild => Some("your config wouldn't build, so it would take nothing"),
            _ if running => Some("it gives what is running, so it would take nothing"),
            _ => None,
        }
    }

    pub fn outcome(&self) -> Outcome {
        if !self.problems.is_empty() {
            return Outcome::WouldNotBuild;
        }
        let pieces = self.rebuild.as_ref().is_some_and(|r| !r.pieces.is_empty());
        let listed = !self.changes.is_empty() || self.kernel.is_some() || pieces;
        // A rebuild knows whether the system changes at all; an update
        // compares packages. (A rebuild with no answer about the system
        // comes only with a problem.)
        match self.rebuild.as_ref().and_then(|r| r.applied) {
            Some(true) => Outcome::Nothing,
            _ if listed => Outcome::Listed,
            Some(false) => Outcome::Unnamed,
            None => Outcome::Nothing,
        }
    }
}

impl Check {
    /// What can be known without asking anybody.
    pub fn rebuild(config: &Config) -> Check {
        let have = source(config).unwrap_or_default();
        Check {
            ended: have
                .channel
                .as_deref()
                .is_some_and(|c| ended(c, None, crate::load::now())),
            have,
            targets: vec![Target::rebuild()],
            ..Check::default()
        }
    }

    /// "a guess: nixpkgs-stable, one of 2 in your flake", when nothing says
    /// which of several it is; or, with channels, that the channel is the
    /// version's, as root's list couldn't be read.
    pub fn assumed(&self) -> Option<String> {
        if let Some(c) = self
            .have
            .channel
            .as_ref()
            .filter(|_| self.have.channel_guessed)
        {
            return Some(format!(
                "couldn't read root's channel list: assuming {c} \
                 (a -small channel would look the same)"
            ));
        }
        let first = self.have.of_several.first()?;
        let n = self.have.of_several.len();
        Some(format!("a guess: {first}, one of {n} in your flake"))
    }

    /// Whether it follows a release, rather than something that just goes
    /// on.
    pub fn is_release(&self) -> bool {
        let channel = self.have.channel.as_deref();
        channel.is_some_and(|c| !releases_after(c).is_empty())
    }

    /// The same, as a flake: every input updated in place of the latest.
    pub fn sample_flake() -> Check {
        let mut c = Check::sample();
        c.targets[0] = Target {
            name: "your flake updated".into(),
            revision: None,
            kind: Kind::Flake,
            url: String::new(),
        };
        c
    }

    /// A machine on 25.11 with 26.11 out, for tests.
    pub fn sample() -> Check {
        Check {
            have: Source {
                channel: Some("nixos-25.11".into()),
                revision: Some("b6018f87da91".into()),
                date: None,
                input: None,
                of_several: vec![],
                channel_guessed: false,
            },
            latest: Some(false),
            ended: false,
            targets: [
                ("nixos-25.11", Kind::Latest),
                ("nixos-26.11", Kind::Release),
                ("nixos-unstable", Kind::Unstable),
            ]
            .map(|(c, kind)| Target {
                name: c.into(),
                revision: Some("4d32be5ef474".into()),
                kind,
                url: tarball(c),
            })
            .into(),
            unreached: vec![],
        }
    }
}

// --- what there is --------------------------------------------------------------

/// The commit a channel is at, asked of channels.nixos.org: `revision`,
/// or in tests a server that answers as told.
type Ask<'a> = &'a (dyn Fn(&str) -> Result<Option<String>, String> + Sync);

/// Looks for something newer: a few small requests, made at once where
/// none needs another's answer. One that fails takes nothing else with
/// it: `unreached` says what wasn't learned.
pub fn check(config: &Config) -> Result<Check, String> {
    let flake = matches!(config, Config::Flake { .. });
    Ok(check_from(source(config)?, flake, &revision))
}

fn check_from(have: Source, flake: bool, revision: Ask) -> Check {
    let mut targets = Vec::new();
    let mut ended = false;
    let channel = have.channel.as_deref();
    let (latest, releases, next_unstable) = std::thread::scope(|s| {
        let releases = s.spawn(|| channel.map(|c| newest_release(c, revision)));
        let next_unstable = s.spawn(|| {
            let c = channel.and_then(unstable)?;
            Some(
                revision(&c)
                    .map(|r| r.map(|r| (c.clone(), r)))
                    .map_err(|e| (c, e)),
            )
        });
        let latest = channel.map(|c| revision(c).map_err(|e| (c.to_string(), e)));
        let asked = "the thread that asks channels.nixos.org panicked";
        (
            latest,
            releases.join().expect(asked),
            next_unstable.join().expect(asked),
        )
    });
    // Each error said, in the order they would be asked one by one.
    let mut unreached = Vec::new();
    let mut said =
        |(c, e): (String, String)| unreached.push(format!("couldn't ask about {c}: {e}"));
    let latest = latest.and_then(|l| l.map_err(&mut said).ok()).flatten();
    let releases = releases.and_then(|r| r.map_err(&mut said).ok());
    let next_unstable = next_unstable
        .and_then(|n| n.map_err(&mut said).ok())
        .flatten();
    // Channels name a commit by its start.
    let same = match (&have.revision, &latest) {
        (Some(a), Some(b)) => Some(b.starts_with(a.as_str()) || a.starts_with(b.as_str())),
        _ => None,
    };
    let url = |channel: &str| match &have.input {
        Some(i) => i.url.clone(),
        None => tarball(channel),
    };
    // A flake: everything in it at its newest, whatever nixpkgs is at.
    // Whether anything is newer takes fetching it all: that's the preview.
    if flake {
        targets.push(Target {
            name: "your flake updated".into(),
            revision: None,
            kind: Kind::Flake,
            url: String::new(),
        });
    } else if same != Some(true) {
        let name = match (&have.channel, &have.input) {
            (Some(c), _) => Some(c.clone()),
            (None, Some(i)) => Some(i.url.clone()),
            (None, None) => None,
        };
        if let Some(name) = name {
            targets.push(Target {
                url: url(&name),
                name,
                revision: latest,
                kind: Kind::Latest,
            });
        }
    }
    if let Some(have_channel) = &have.channel {
        // How many releases are out isn't known when that couldn't be
        // asked: the date its support ends says.
        let newer = releases.as_ref().map(|r| r.1);
        ended = self::ended(have_channel, newer, crate::load::now());
        let (newest, _) = releases.unwrap_or_default();
        let newest = newest.map(|(c, r)| (c, r, Kind::Release));
        let unstable = next_unstable.map(|(c, r)| (c, r, Kind::Unstable));
        for (c, r, kind) in newest.into_iter().chain(unstable) {
            let url = match &have.input {
                Some(i) if i.url.contains(have_channel.as_str()) => {
                    Some(i.url.replace(have_channel.as_str(), &c))
                }
                Some(_) => None,
                None => Some(tarball(&c)),
            };
            if let Some(url) = url {
                targets.push(Target {
                    name: c,
                    revision: Some(r),
                    kind,
                    url,
                });
            }
        }
    }
    Check {
        have,
        latest: same,
        ended,
        targets,
        unreached,
    }
}

/// The newest release out and its commit, and how many are out.
type Newest = (Option<(String, String)>, usize);
/// A channel that couldn't be asked about, and why.
type Unasked = (String, String);

/// The newest release after `channel` that is out, with its commit, and
/// how many newer ones are out. An error names the release it was about.
fn newest_release(channel: &str, revision: Ask) -> Result<Newest, Unasked> {
    let mut newest = None;
    let mut newer = 0;
    for c in releases_after(channel) {
        match revision(&c).map_err(|e| (c.clone(), e))? {
            Some(r) => {
                newest = Some((c, r));
                newer += 1;
            }
            // The next one isn't out, nor any after it.
            None => break,
        }
    }
    Ok((newest, newer))
}

/// Whether a release gets no more fixes at `now`: by the date its support
/// ends. `newer`: how many newer releases are out, when that is known; a
/// release whose successor is late goes on until it's out.
pub(crate) fn ended(channel: &str, newer: Option<usize>, now: u64) -> bool {
    let past = crate::inputs::ends(channel).is_some_and(|e| now > e);
    match newer {
        None => past,
        Some(n) => n >= 2 || n >= 1 && past,
    }
}

fn tarball(channel: &str) -> String {
    format!("https://channels.nixos.org/{channel}/nixexprs.tar.xz")
}

/// The commit a channel is at. `None`: there is no such channel.
fn revision(channel: &str) -> Result<Option<String>, String> {
    let url = format!("https://channels.nixos.org/{channel}/git-revision");
    let out = curl(&[
        "-sSL",
        "--proto",
        "=https",
        "--max-time",
        "20",
        "-w",
        "\n%{http_code}",
        &url,
    ])?;
    let out = String::from_utf8_lossy(&out);
    let (body, code) = out.trim_end().rsplit_once('\n').unwrap_or(("", &out));
    match code {
        "200" => Ok(hex(body.trim())),
        "404" => Ok(None),
        c => Err(format!("channels.nixos.org answered {}", printable(c))),
    }
}

fn hex(s: &str) -> Option<String> {
    let ok = s.len() >= 7 && s.len() <= 64 && s.bytes().all(|b| b.is_ascii_hexdigit());
    ok.then(|| s.to_string())
}

/// `nixos-25.11` → `nixos-26.05`, `nixos-26.11`… NixOS comes out every May
/// and November.
fn releases_after(channel: &str) -> Vec<String> {
    let Some((kind, version)) = channel.split_once('-') else {
        return vec![];
    };
    let (version, small) = match version.strip_suffix("-small") {
        Some(v) => (v, "-small"),
        None => (version, ""),
    };
    let Some((year, month)) = version.split_once('.') else {
        return vec![];
    };
    // Two digits: `nixos-25.11`. Any other year is no release (and one as
    // big as can be has no next).
    let year = year.parse::<u32>().ok().filter(|y| *y < 100);
    let (Some(mut year), "05" | "11") = (year, month) else {
        return vec![];
    };
    let mut month = month;
    // As many as could be out: the check stops at the first that isn't.
    (0..20)
        .map(|_| {
            (year, month) = match month {
                "05" => (year, "11"),
                _ => (year + 1, "05"),
            };
            format!("{kind}-{year:02}.{month}{small}")
        })
        .collect()
}

/// `nixos-25.11` → `nixos-unstable`. `None` for what isn't a release.
fn unstable(channel: &str) -> Option<String> {
    let newer = releases_after(channel).pop()?;
    let (kind, _) = newer.split_once('-')?;
    let small = if newer.ends_with("-small") {
        "-small"
    } else {
        ""
    };
    Some(format!("{kind}-unstable{small}"))
}

/// The nixpkgs a config uses now.
pub fn source(config: &Config) -> Result<Source, String> {
    match config {
        Config::File => {
            let version = std::fs::read_to_string("/run/current-system/nixos-version");
            let out = Command::new("nix-instantiate")
                .args(["--find-file", "nixpkgs"])
                .stdin(std::process::Stdio::null())
                .output();
            let dir = out
                .ok()
                .filter(|o| o.status.success())
                .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string());
            let at = |f: &str| {
                let s = std::fs::read_to_string(Path::new(dir.as_deref()?).join(f)).ok()?;
                Some(s.trim().to_string())
            };
            // What the next rebuild would use, rather than what is running.
            let version = match (at(".version").or(at("lib/.version")), at(".version-suffix")) {
                (Some(v), Some(s)) => format!("{v}{s}"),
                _ => version.unwrap_or_default().trim().to_string(),
            };
            let (channel, short) = from_version(&version);
            // The version never says `-small`: the channel list does,
            // where it can be read.
            let (lists, root_unread) = channel_lists();
            let listed = lists.iter().find_map(|t| followed(t));
            let channel_guessed = guessed(channel.as_deref(), listed.as_deref(), root_unread);
            let channel = with_listed(channel, listed);
            Ok(Source {
                revision: at(".git-revision").and_then(|r| hex(&r)).or(short),
                channel,
                date: None,
                input: None,
                of_several: vec![],
                channel_guessed,
            })
        }
        Config::Flake { dir, name, exact } => {
            let Some(folder) = crate::flake::folder(dir)? else {
                return Err(format!("{dir} isn't a folder on this machine"));
            };
            let file = folder.join("flake.lock");
            let text = std::fs::read_to_string(&file).map_err(|e| match e.kind() {
                std::io::ErrorKind::NotFound => format!(
                    "{} has no flake.lock yet, so there is nothing to update from",
                    folder.display()
                ),
                _ => format!("{}: {e}", file.display()),
            })?;
            // Running now: the commit it was made from says which nixpkgs
            // it is, if it's this machine's config. A name not given is
            // this machine's already; one given may be another's.
            let this_one = !exact || *name == crate::installed::hostname();
            let running = std::fs::read_to_string("/run/current-system/nixos-version")
                .ok()
                .filter(|_| this_one)
                .and_then(|v| from_version(v.trim()).1);
            from_lock(&text, running.as_deref())
        }
    }
}

/// What `nix-channel --add` wrote, root's first (the system's nixpkgs is
/// root's `nixos`), then your own: each that can be read. Root's is only
/// readable as root; read as anyone else, the version alone says. And
/// whether root's was there but couldn't be read.
fn channel_lists() -> (Vec<String>, bool) {
    let home = std::env::var("HOME").ok().filter(|h| !h.is_empty());
    let state = std::env::var("XDG_STATE_HOME")
        .ok()
        .filter(|h| !h.is_empty());
    let mut files = vec![
        "/root/.nix-channels".to_string(),
        "/root/.local/state/nix/channels".to_string(),
    ];
    files.extend(home.iter().map(|h| format!("{h}/.nix-channels")));
    files.extend(state.map(|s| format!("{s}/nix/channels")));
    files.extend(
        home.iter()
            .map(|h| format!("{h}/.local/state/nix/channels")),
    );
    let read: Vec<_> = files.iter().map(std::fs::read_to_string).collect();
    // As anyone else, /root can't even be looked in: denied, not missing.
    let root_unread = read[..2].iter().all(Result::is_err)
        && read[..2].iter().any(|r| {
            r.as_ref()
                .is_err_and(|e| e.kind() != std::io::ErrorKind::NotFound)
        });
    (
        read.into_iter().filter_map(Result::ok).collect(),
        root_unread,
    )
}

/// Whether the channel is the version's guess: root's list couldn't be
/// read, and no list made it exact.
fn guessed(version: Option<&str>, listed: Option<&str>, root_unread: bool) -> bool {
    let Some(v) = version else { return false };
    let exact = listed.is_some_and(|l| l.strip_suffix("-small").unwrap_or(l) == v);
    root_unread && !exact
}

/// The channel a list (`<url> <name>` a line) follows for nixpkgs: the
/// one named `nixos`, else `nixpkgs`. `.../channels/nixos-25.11-small` →
/// "nixos-25.11-small".
fn followed(list: &str) -> Option<String> {
    let entries: Vec<(&str, &str)> = list
        .lines()
        .filter_map(|l| {
            let mut w = l.split_whitespace();
            Some((w.next()?, w.next()?))
        })
        .collect();
    let url = ["nixos", "nixpkgs"]
        .iter()
        .find_map(|n| entries.iter().find(|(_, name)| name == n))?
        .0;
    let last = url.trim_end_matches('/').rsplit('/').next()?;
    is_channel(last).then(|| last.to_string())
}

/// The channel the version says, made exact by the one the list follows
/// when that is the same one, or its `-small`.
fn with_listed(version: Option<String>, listed: Option<String>) -> Option<String> {
    match (version, listed) {
        (Some(v), Some(l)) if l.strip_suffix("-small").unwrap_or(&l) == v => Some(l),
        (None, l) => l,
        (v, _) => v,
    }
}

/// `25.11.12484.b6018f87da91` → its channel and commit.
fn from_version(v: &str) -> (Option<String>, Option<String>) {
    let mut parts = v.split('.');
    let (Some(year), Some(month)) = (parts.next(), parts.next()) else {
        return (None, None);
    };
    let number = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    let channel = if !number(year) || !month.get(..2).is_some_and(number) {
        None
    } else if number(month) {
        Some(format!("nixos-{year}.{month}"))
    } else {
        // `26.05pre904683`: on its way to being a release.
        Some("nixos-unstable".into())
    };
    (channel, v.rsplit('.').next().and_then(hex))
}

/// The nixpkgs in a flake.lock. `running`: the commit the system running
/// now was made from, when it's the machine of the flake's that's meant.
fn from_lock(text: &str, running: Option<&str>) -> Result<Source, String> {
    let lock: serde_json::Value =
        serde_json::from_str(text).map_err(|e| format!("couldn't read flake.lock: {e}"))?;
    let raw = |v: &serde_json::Value, k: &str| v[k].as_str().map(String::from);
    // Shown and copied: whoever wrote the file chose them.
    let s = |v: &serde_json::Value, k: &str| v[k].as_str().map(printable);
    let root = raw(&lock, "root").unwrap_or("root".into());
    let inputs = lock["nodes"][&root]["inputs"].as_object();
    // How surely an input is nixpkgs: NixOS's own however fetched, then a
    // fork (a repository called nixpkgs), then any address that says
    // nixpkgs (a registry name, FlakeHub). `None`: it isn't (nixpkgs-wayland
    // and the like are other repositories).
    let rank = |node: &serde_json::Value| -> Option<u8> {
        if crate::inputs::is_nixpkgs(&crate::inputs::identity(&node["locked"])) {
            return Some(0);
        }
        let o = &node["original"];
        if s(o, "repo").is_some_and(|r| r.eq_ignore_ascii_case("nixpkgs")) {
            return Some(1);
        }
        let repo = s(o, "repo")
            .or(s(o, "id"))
            .or(s(o, "url"))
            .unwrap_or_default();
        let named = s(o, "repo").is_none() && repo.to_lowercase().contains("nixpkgs");
        (named || repo.contains("channels.nixos.org")).then_some(2)
    };
    let at = |name: &str| {
        let mut left = crate::inputs::FOLLOW_STEPS;
        follow(&lock, &root, &[name.to_string()], &mut left)
    };
    // The one called nixpkgs, whatever its address; then those whose
    // address says they're nixpkgs, the nearest first. Several that follow
    // one are that one.
    let mut found: Vec<(Vec<String>, String)> = at("nixpkgs").into_iter().collect();
    let mut by_address: Vec<(u8, Vec<String>, String)> = inputs
        .into_iter()
        .flatten()
        .filter_map(|(name, _)| {
            let (path, node) = at(name)?;
            Some((rank(&lock["nodes"][&node])?, path, node))
        })
        .collect();
    by_address.sort_by_key(|(rank, path, _)| (*rank, path.len()));
    for (_, path, node) in by_address {
        let f = (path, node);
        if !found.iter().any(|(_, node)| *node == f.1) {
            found.push(f);
        }
    }
    // Of several, the one the system running now was made from.
    let rev = |node: &str| raw(&lock["nodes"][node]["locked"], "rev").unwrap_or_default();
    let made_from = |(_, node): &&(Vec<String>, String)| {
        running.is_some_and(|r| !r.is_empty() && rev(node).starts_with(r))
    };
    let matching: Vec<&(Vec<String>, String)> = found.iter().filter(made_from).collect();
    let (sure, (path, node)) = match matching.as_slice() {
        [one] => (true, (*one).clone()),
        _ => (
            found.len() < 2,
            found
                .first()
                .cloned()
                .ok_or("your flake has no nixpkgs among its inputs")?,
        ),
    };
    let of_several: Vec<String> = match sure {
        true => vec![],
        false => found.iter().map(|(p, _)| printable(&p.join("/"))).collect(),
    };
    // One that follows another input's is overridden where it comes from.
    let name = &printable(&path.join("/"));
    let node = &lock["nodes"][&node];
    let (o, locked) = (&node["original"], &node["locked"]);
    if o["rev"].is_string() {
        return Err(format!(
            "your flake.nix pins {name} to one commit, so there is nothing to follow"
        ));
    }
    let branch = s(o, "ref");
    let url = match o["type"].as_str() {
        Some(kind @ ("github" | "gitlab" | "sourcehut")) => {
            let (owner, repo) = (s(o, "owner"), s(o, "repo"));
            let (Some(owner), Some(repo)) = (owner, repo) else {
                return Err("couldn't read flake.lock: an input without an owner".into());
            };
            let branch = branch.as_ref().map(|b| format!("/{b}"));
            format!("{kind}:{owner}/{repo}{}", branch.unwrap_or_default())
        }
        Some("git") => {
            let mut q: Vec<String> = Vec::new();
            q.extend(branch.as_ref().map(|b| format!("ref={b}")));
            if o["shallow"].as_bool() == Some(true) {
                q.push("shallow=1".into());
            }
            let q = match q.is_empty() {
                true => String::new(),
                false => format!("?{}", q.join("&")),
            };
            format!("git+{}{q}", s(o, "url").unwrap_or_default())
        }
        Some("tarball") => s(o, "url").unwrap_or_default(),
        Some("indirect") => {
            let branch = branch.as_ref().map(|b| format!("/{b}"));
            format!(
                "flake:{}{}",
                s(o, "id").unwrap_or_default(),
                branch.unwrap_or_default()
            )
        }
        other => {
            return Err(format!(
                "your flake's {name} comes from a {}, which nix-trek can't look for a newer one of",
                other.map_or("place it doesn't know".into(), printable)
            ));
        }
    };
    // "nixos-unstable", as a branch or in a channel's address. A fork's
    // branch of that name is not the channel, and isn't asked about there.
    let channel = branch.or_else(|| {
        let mut parts = url.split('/').skip_while(|p| *p != "channels.nixos.org");
        parts.nth(1).map(String::from)
    });
    Ok(Source {
        channel: channel.filter(|c| is_channel(c) && official(o)),
        revision: s(locked, "rev"),
        date: crate::inputs::locked_date(locked),
        input: Some(Input {
            name: name.clone(),
            url,
        }),
        of_several,
        channel_guessed: false,
    })
}

/// Whether an input of flake.lock is NixOS's own nixpkgs, whose branches
/// are the channels: on GitHub, by the registry's name, or from
/// channels.nixos.org.
fn official(o: &serde_json::Value) -> bool {
    let s = |k: &str| o[k].as_str().unwrap_or_default().to_ascii_lowercase();
    let host = |url: &str| {
        let rest = url.split_once("://").map_or(url, |(_, r)| r);
        let host = rest.split('/').next().unwrap_or_default();
        host.rsplit('@').next().unwrap_or_default().to_string()
    };
    match o["type"].as_str() {
        Some("github") => s("owner") == "nixos" && s("repo") == "nixpkgs",
        Some("indirect") => s("id") == "nixpkgs",
        Some("git") => {
            let url = s("url");
            let path = url.trim_end_matches('/').trim_end_matches(".git");
            host(&url) == "github.com" && path.ends_with("/nixos/nixpkgs")
        }
        Some("tarball") => host(&s("url")) == "channels.nixos.org",
        _ => false,
    }
}

/// A name flake.lock gives that can be a channel's: `nixos-` or `nixpkgs-`
/// and then only letters, digits, `.`, `-` and `_`. It goes into web
/// addresses and commands to copy, so nothing else is taken for one.
fn is_channel(c: &str) -> bool {
    (c.starts_with("nixos-") || c.starts_with("nixpkgs-"))
        && c.chars()
            .all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
}

/// Where an input, by its path of names from the root, really is: the path
/// to the one it follows, if it follows another, and its node.
/// `left`: how many more steps it may take, as going round in circles, or
/// lists that name lists, would take for ever.
fn follow(
    lock: &serde_json::Value,
    root: &str,
    steps: &[String],
    left: &mut u32,
) -> Option<(Vec<String>, String)> {
    let (mut path, mut node) = (Vec::new(), root.to_string());
    for step in steps {
        *left = left.checked_sub(1)?;
        match &lock["nodes"][&node]["inputs"][step] {
            serde_json::Value::String(n) => {
                path.push(step.clone());
                node = n.clone();
            }
            // `follows`: a path from the root.
            serde_json::Value::Array(more) => {
                let more: Option<Vec<String>> =
                    more.iter().map(|s| s.as_str().map(String::from)).collect();
                (path, node) = follow(lock, root, &more?, left)?;
            }
            _ => return None,
        }
    }
    Some((path, node))
}

// --- what it would change -------------------------------------------------------

/// What `preview.nix` prints.
#[derive(Debug, Default, Deserialize)]
pub(crate) struct Look {
    pub(crate) machine: Option<String>,
    pub(crate) version: String,
    pub(crate) kernel: Option<String>,
    pub(crate) packages: Vec<String>,
    #[serde(default)]
    pub(crate) user_packages: Vec<String>,
    #[serde(default)]
    pub(crate) warnings: Vec<String>,
    #[serde(default)]
    pub(crate) problems: Vec<String>,
    #[serde(default)]
    pub(crate) whole: Option<Whole>,
    /// Why it can't be read without `--impure`; it was read with it.
    #[serde(skip)]
    pub(crate) impure: Option<String>,
}

/// Evaluates the config as it is and with the target. Downloads nixpkgs;
/// takes up to a minute. For a rebuild, what is running stands in for the
/// config as it is, and nothing is downloaded.
pub fn preview(config: &Config, check: &Check, target: &Target) -> Result<Preview, String> {
    preview_with(config, check, target, &Progress::default())
}

/// The same, saying in `progress` how the download is going, then that
/// Nix is reading your config.
pub fn preview_with(
    config: &Config,
    check: &Check,
    target: &Target,
    progress: &Progress,
) -> Result<Preview, String> {
    if target.kind == Kind::Rebuild {
        progress.set(Phase::Reading);
        return crate::rebuild::preview(config, target);
    }
    let (c, k) = (config.clone(), check.clone());
    let read = config.clone();
    let (now, next, origins) = both_read(
        move || look(&c, &k, None),
        move || crate::installed::read_config(&read).ok(),
        || fetch_first(config, target, progress),
        || {
            progress.set(Phase::Reading);
            look(config, check, Some(target))
        },
    )?;
    let mut p = compare(&now, &next, origins.as_ref());
    if let (Kind::Flake, Config::Flake { dir, .. }) = (target.kind, config) {
        p.inputs = inputs_moved(dir);
    }
    Ok(p)
}

/// The config as it is now (`now`) and which packages it asks for
/// (`origins`), read while the target is fetched (`fetch`) and read
/// (`next`). If fetching fails, that is said at once: the reads going on
/// aren't waited for (up to a minute), and their answers go unused.
fn both_read(
    now: impl FnOnce() -> Result<Look, String> + Send + 'static,
    origins: impl FnOnce() -> Option<Origins> + Send + 'static,
    fetch: impl FnOnce() -> Result<(), String>,
    next: impl FnOnce() -> Result<Look, String>,
) -> Result<(Look, Look, Option<Origins>), String> {
    // Which packages you ask for. Without knowing, it's still a preview.
    let origins = std::thread::spawn(origins);
    let now = std::thread::spawn(now);
    fetch()?;
    let next = next();
    let now = now
        .join()
        .expect("the thread that reads the config panicked")
        .map_err(|e| format!("Nix can't read your config as it is now: {e}"))?;
    let next = next.map_err(|e| match is_fetching(&e) {
        true => format!("couldn't get that nixpkgs: {e}"),
        false => format!("your config doesn't work with it yet: {e}"),
    })?;
    Ok((now, next, origins.join().ok().flatten()))
}

/// Downloads the nixpkgs to preview before Nix reads your config against
/// it, as the read would (`--refresh` for a flake's), following how far it
/// has got. If this fails, the read says why.
fn fetch_first(config: &Config, target: &Target, progress: &Progress) -> Result<(), String> {
    if target.kind == Kind::Flake {
        return update_lock(config, progress);
    }
    let mut c = Command::new("nix");
    c.args(["--extra-experimental-features", "nix-command flakes"])
        .args(["flake", "prefetch", "--json"])
        .args(["--option", "connect-timeout", "20"])
        .env("GIT_TERMINAL_PROMPT", "0");
    if matches!(config, Config::Flake { .. }) {
        c.arg("--refresh");
    }
    c.arg(target.url());
    // If it fails, the read after says why.
    let _ = crate::progress::follow(c, progress);
    Ok(())
}

/// What updating the flake in `dir` moves: its flake.lock against the one
/// `update_lock` made.
fn inputs_moved(dir: &str) -> Vec<Moved> {
    let old = crate::flake::folder(dir)
        .ok()
        .flatten()
        .map(|d| d.join("flake.lock"));
    let read = |p: Option<std::path::PathBuf>| std::fs::read_to_string(p?).ok();
    match (read(old), read(updated_lock(dir))) {
        (Some(old), Some(new)) => moved(&old, &new),
        _ => vec![],
    }
}

/// Where a flake's lock file, every input at its newest, is put for a
/// preview: nix-trek's cache, never beside your flake.nix.
/// One a process: two nix-trek previewing one flake at once don't write
/// over each other's.
pub(crate) fn updated_lock(dir: &str) -> Option<std::path::PathBuf> {
    let name = format!(
        "flake-update-{:016x}-{}.lock",
        crate::config::fnv(dir),
        std::process::id()
    );
    Some(crate::config::kept_dir()?.join(name))
}

/// Removes the lock files of earlier runs (a day old), which nothing
/// reads any more.
pub(crate) fn forget_old_locks() {
    let Some(dir) = crate::config::kept_dir() else {
        return;
    };
    let Ok(all) = std::fs::read_dir(dir) else {
        return;
    };
    let day = std::time::Duration::from_secs(86_400);
    for e in all.flatten() {
        let name = e.file_name();
        let old = e
            .metadata()
            .and_then(|m| m.modified())
            .is_ok_and(|t| t.elapsed().is_ok_and(|a| a > day));
        if old && name.to_string_lossy().starts_with("flake-update-") {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

/// Has Nix lock every input of the flake at its newest, as `nix flake
/// update` would, into `updated_lock`: your flake.lock is left alone.
fn update_lock(config: &Config, progress: &Progress) -> Result<(), String> {
    let Config::Flake { dir, .. } = config else {
        return Err("only a flake has inputs to update".into());
    };
    let lock = updated_lock(dir).ok_or("nix-trek has no cache folder of its own to put it in")?;
    forget_old_locks();
    let _ = std::fs::remove_file(&lock);
    // Nix 2.19 and after name the flake with --flake; older ones take it
    // as the argument. Which one this is isn't checked: one, then the other.
    let command = |named: bool| {
        let mut c = Command::new("nix");
        c.args(["--extra-experimental-features", "nix-command flakes"])
            .args(["flake", "update", "--output-lock-file"])
            .arg(&lock);
        match named {
            true => c.args(["--flake", dir]),
            false => c.arg(dir),
        };
        c.args(["--option", "connect-timeout", "20"])
            .env("GIT_TERMINAL_PROMPT", "0");
        crate::flake::trust_repo(&mut c, dir);
        c
    };
    let r = match crate::progress::follow(command(true), progress) {
        Err(e) if e.contains("unrecognised flag") || e.contains("unrecognized flag") => {
            crate::progress::follow(command(false), progress)
        }
        r => r,
    };
    r.map_err(|e| format!("couldn't update your flake's inputs: {e}"))
}

/// Whether Nix failed at getting something, rather than at reading it.
pub(crate) fn is_fetching(error: &str) -> bool {
    let e = error.to_lowercase();
    let signs = [
        "unable to download",
        "failed to fetch",
        "failed to download",
        "cannot fetch",
        "resolve host",
        "could not connect",
        "failed to connect",
        "http error",
        "couldn't connect",
    ];
    signs.iter().any(|s| e.contains(s))
}

/// The packages a config gives, and what NixOS has to say about it.
pub(crate) fn look(
    config: &Config,
    check: &Check,
    target: Option<&Target>,
) -> Result<Look, String> {
    let offline = target.is_none_or(|t| t.kind == Kind::Rebuild);
    let explained = |e: &str| crate::installed::explain(config, e, true);
    // Read as it is, it may need something not here (an edited config's
    // new input) or to put a copy in the store: Nix may do each, as a
    // rebuild would, and it's read again.
    let mut allow = Allow::default();
    let error = loop {
        let e = match evaluate(config, check, target, true, allow) {
            Ok(l) => return Ok(l),
            Err(e) => e,
        };
        let said = explained(&e);
        if offline && !allow.downloads && crate::installed::needs_download(&said) {
            allow.downloads = true;
            if let Config::Flake { dir, .. } = config {
                crate::flake::fetch_inputs(dir).map_err(|f| explained(&f))?;
            }
        } else if !allow.writes && crate::installed::needs_store_copy(&said) {
            allow.writes = true;
        } else {
            break e;
        }
    };
    let said = crate::installed::explain(config, &error, offline);
    if is_fetching(&error) {
        return Err(said);
    }
    // NixOS's own checks can be what fails. The rest is still worth knowing.
    let mut l = evaluate(config, check, target, false, allow).map_err(|_| said.clone())?;
    l.problems.push(said);
    Ok(l)
}

fn evaluate(
    config: &Config,
    check: &Check,
    target: Option<&Target>,
    checks: bool,
    allow: Allow,
) -> Result<Look, String> {
    let whole = target.is_some_and(|t| t.kind == Kind::Rebuild);
    // An update downloads another nixpkgs. Your config as it is needs
    // nothing downloaded.
    let other = target.filter(|t| t.kind != Kind::Rebuild);
    let (host, exact) = match config {
        Config::File => (None, false),
        Config::Flake { name, exact, .. } => (Some(name.as_str()), *exact),
    };
    // A rebuild is compared with what is running: in a specialisation,
    // that is what the config gives.
    let special = whole
        .then(crate::installed::running_specialisation)
        .flatten();
    let expr = preview_expr(host, exact, checks, whole, special.as_deref());
    let command = |impure: bool| {
        let mut cmd = crate::installed::reader_writing(config, allow.writes);
        match config {
            Config::File => {
                if let Some(t) = other {
                    cmd.arg("-I").arg(format!("nixpkgs={}", t.url));
                }
                cmd.args(["--expr", &expr]);
            }
            Config::Flake { dir, .. } if other.is_some_and(|t| t.kind == Kind::Flake) => {
                if let Some(lock) = updated_lock(dir) {
                    cmd.arg("--reference-lock-file").arg(lock);
                }
                if impure {
                    cmd.arg("--impure");
                }
                cmd.args(["--apply", &expr]).arg(crate::flake::systems(dir));
            }
            Config::Flake { dir, .. } => {
                if let (Some(t), Some(i)) = (other, &check.have.input) {
                    cmd.args(["--override-input", &i.name, &t.url]);
                    // Got already, by the first try.
                    if !impure {
                        cmd.arg("--refresh");
                    }
                }
                if impure {
                    cmd.arg("--impure");
                }
                cmd.args(["--apply", &expr]).arg(crate::flake::systems(dir));
            }
        }
        match config {
            _ if other.is_some() && !impure => {
                cmd.args(["--option", "connect-timeout", "20"]);
            }
            Config::File if allow.downloads => crate::flake::quiet_fetch(&mut cmd),
            Config::File => crate::flake::no_network(&mut cmd),
            // What --impure lets it read can't then leave the machine.
            Config::Flake { .. } => crate::flake::offline(&mut cmd),
        }
        cmd
    };
    // As a rebuild reads it: a config that reads files outside its flake
    // works only with --impure, and the rebuild has to say so too. If it
    // fails with it as well, that is the next thing to put right.
    match crate::installed::read(command(false)) {
        Err(e) if matches!(config, Config::Flake { .. }) && needs_impure(&e) => {
            let mut l: Look = crate::installed::read(command(true))?;
            l.impure = Some(e);
            Ok(l)
        }
        r => r,
    }
}

/// `preview.nix`, given what to read: `host`, the flake's machine (`None`
/// for configuration.nix); `special`, the specialisation running now.
fn preview_expr(
    host: Option<&str>,
    exact: bool,
    checks: bool,
    whole: bool,
    special: Option<&str>,
) -> String {
    let nix = |s: Option<&str>| s.map_or("null".into(), crate::flake::string);
    format!(
        "({}) {{ host = {}; exact = {exact}; checks = {checks}; whole = {whole}; special = {}; }}",
        include_str!("preview.nix"),
        nix(host),
        nix(special),
    )
}

/// Whether Nix failed only for want of `--impure`.
fn needs_impure(error: &str) -> bool {
    // "pure evaluation mode", or Lix's "pure eval mode".
    error.contains("in pure eval") || error.contains("attribute 'currentSystem' missing")
}

/// Safe to print, and one paragraph.
fn one_line(s: &str) -> String {
    printable(&s.split_whitespace().collect::<Vec<_>>().join(" "))
}

// A package without a version, such as a wrapper made with symlinkJoin,
// is told apart by the start of its store path's hash after a `#`:
// "chromium-libsecret#1a2b3c4d". `preview.nix` names packages that way,
// and so does `hashed_name` for the running system; `versioned` takes the
// name apart again. The hash is kept as its "version", so that a change
// inside it is one; it is never shown.

/// How much of the hash: `preview.nix`'s `substring 11 8`.
const HASH_KEPT: usize = 8;

/// A store path's package name, from its base name, as `preview.nix` puts
/// it: "git-2.51.2", or "chromium-libsecret#1a2b3c4d" without a version.
pub(crate) fn hashed_name(base: &str) -> String {
    let name = crate::store::name_of(base);
    match base.get(..HASH_KEPT) {
        Some(h) if package(name).1.is_empty() => format!("{name}#{h}"),
        _ => name.to_string(),
    }
}

/// A package's name and version, as `preview.nix` and the running system
/// give them: a hash after a `#` is its version. `others`: as
/// `history::package_with`.
fn versioned(p: &str, others: &BTreeSet<String>) -> (String, String) {
    match p.split_once('#') {
        Some((name, hash)) => (package(name).0, format!("#{hash}")),
        None => crate::history::package_with(p, others),
    }
}

/// Whether a version from `versioned` is one to show: not empty, nor a
/// hash.
fn shown(version: &str) -> bool {
    !version.is_empty() && !version.starts_with('#')
}

pub(crate) fn compare(now: &Look, next: &Look, origins: Option<&Origins>) -> Preview {
    let by_name = |l: &Look| {
        let mut m: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        let all = || l.packages.iter().chain(&l.user_packages);
        let others = crate::history::not_manuals(all().map(|p| p.as_str()));
        for p in all() {
            let (name, version) = versioned(p, &others);
            m.entry(name).or_default().insert(version);
        }
        m
    };
    let (old, new) = (by_name(now), by_name(next));
    let text = |v: Option<&BTreeSet<String>>| {
        v.map(|v| crate::history::versions_list(v.iter().map(|s| s.as_str()).filter(|s| shown(s))))
    };
    let all = || [now, next].into_iter().flat_map(|l| &l.user_packages);
    let others = crate::history::not_manuals(all().map(|p| p.as_str()));
    let users: BTreeSet<String> = all().map(|p| versioned(p, &others).0).collect();
    // Only what the update changes.
    let only_new = |new: &[String], old: &[String]| -> Vec<String> {
        let fresh = new.iter().filter(|w| !old.contains(w));
        fresh.map(|w| one_line(w)).collect()
    };
    // Every reason it wouldn't build: one there before is still one. Only
    // needing --impure, which whoever has such a config knows, goes
    // unsaid unless it's new. (What is running never needs it.)
    let mut problems: Vec<String> = next.problems.iter().map(|w| one_line(w)).collect();
    if let (Some(e), None) = (&next.impure, &now.impure) {
        problems.push(one_line(&format!("not without --impure: {e}")));
    }
    let mut p = Preview {
        machine: next.machine.clone(),
        old_version: now.version.clone(),
        new_version: next.version.clone(),
        kernel: match (&now.kernel, &next.kernel) {
            (Some(a), Some(b)) if a != b => Some((a.clone(), b.clone())),
            _ => None,
        },
        warnings: only_new(&next.warnings, &now.warnings),
        broken_already: !now.problems.is_empty() && !problems.is_empty(),
        problems,
        ..Preview::default()
    };
    let names: BTreeSet<&String> = old.keys().chain(new.keys()).collect();
    for name in names {
        let (a, b) = (old.get(name), new.get(name));
        let origin = origins.and_then(|o| o.by.get(name));
        // Your config asks for it; `None`: no telling.
        let asked = origin.map(|o| {
            matches!(
                o,
                Origin::Listed { .. } | Origin::Switch { .. } | Origin::Module { .. }
            )
        });
        // What the update brings isn't in the config as it is now.
        let yours = if users.contains(name) {
            Some(true)
        } else {
            asked
        };
        // Only a hash changed, of something with no version: worth saying
        // for what your config lists (a wrapper of yours), not for what
        // NixOS or Home Manager add themselves (nixos-help,
        // hm-session-vars.sh), which change with nearly every update.
        let hash_only = a.is_some() && b.is_some() && text(a) == text(b);
        if a == b || hash_only && asked != Some(true) {
            p.same += 1;
            p.yours_same += usize::from(yours == Some(true));
            continue;
        }
        // Said as "changed inside", whatever version both sides share.
        let (old, new) = match hash_only {
            true => (Some(String::new()), Some(String::new())),
            false => (text(a), text(b)),
        };
        p.changes.push(Change {
            name: name.clone(),
            old,
            new,
            yours,
            origin: origin.cloned(),
            ..Change::default()
        });
    }
    p
}

// --- how old yours is -------------------------------------------------------------

/// The NixOS release that is running, "NixOS 25.11", and when its support
/// ended, if it has by `now`. Its name says the release, so nobody is
/// asked: whether a newer release is out isn't known, and the date alone
/// decides, by the same rule as a check.
pub fn running_release_ended(l: &Loaded, now: u64) -> Option<(String, u64)> {
    let channel = running_channel(l)?;
    let end = crate::inputs::ends(&channel)?;
    ended(&channel, None, now).then(|| (release_name(&channel), end))
}

/// The NixOS release that is running, "NixOS 25.11", whether or not it
/// still gets updates.
pub fn running_release(l: &Loaded) -> Option<String> {
    running_channel(l).map(|c| release_name(&c))
}

/// "nixos-25.11", from the running system's name.
fn running_channel(l: &Loaded) -> Option<String> {
    if !l.system.nixos {
        return None;
    }
    // `nixos-system-pc-25.11.20251201.c555305`: the version is last.
    let name = l.system.current_system.as_deref()?.rsplit('/').next()?;
    from_version(name.rsplit('-').next()?).0
}

fn release_name(channel: &str) -> String {
    channel.replacen("nixos-", "NixOS ", 1)
}

/// When the nixpkgs the system was made from was current, as far as can be
/// told without asking anybody.
pub fn made_from(l: &Loaded, history: &[Profile]) -> Option<u64> {
    if !l.system.nixos {
        return None;
    }
    // A flake's system says the day: `nixos-system-x-26.05.20251201.c555305`.
    let name = l.system.current_system.as_deref()?.rsplit('/').next()?;
    let day = name.split('.').find_map(|p| {
        let all = p.len() == 8 && p.starts_with("20") && p.bytes().all(|b| b.is_ascii_digit());
        all.then(|| days_from(p)).flatten()
    });
    if let Some(d) = day {
        return Some(d * 86_400);
    }
    // Channels: when the one the system was made from came. Leftover
    // channels a system isn't made from say nothing about it.
    let channels = history
        .iter()
        .find(|p| p.path.ends_with("/root/channels"))?;
    let (current, older): (Vec<_>, Vec<_>) = channels.generations.iter().partition(|g| g.current);
    let made = |g: &&crate::history::Generation| {
        let target = l.analysis.holders.get(g.holder)?.target;
        let dir = l.snapshot.full_path(target);
        let rev = crate::history::made_from(std::path::Path::new(&dir))?;
        Some(made_of(name, &rev))
    };
    let g = current
        .iter()
        .chain(&older)
        .find(|g| made(g) == Some(true))?;
    g.created
}

/// Whether a system's name has a channel's revision in it:
/// `nixos-system-x-25.11.12484.b6018f87da91` and `12484.b6018f87da91`, or
/// a `.git-revision`'s first 12.
fn made_of(system: &str, revision: &str) -> bool {
    let short = revision.rsplit('.').next().unwrap_or(revision);
    short.len() >= 7 && system.contains(short)
}

/// `20251201` → days since 1970.
pub(crate) fn days_from(s: &str) -> Option<u64> {
    let n = |r: std::ops::Range<usize>| s.get(r)?.parse::<i64>().ok();
    let (y, m, d) = (n(0..4)?, n(4..6)?, n(6..8)?);
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    // Years that start in March have their leap day at the end.
    let (y, m) = if m > 2 { (y, m - 3) } else { (y - 1, m + 9) };
    let era = y.div_euclid(400);
    let in_era = y.rem_euclid(400);
    let in_year = (153 * m + 2) / 5 + d - 1;
    let days = era * 146_097 + in_era * 365 + in_era / 4 - in_era / 100 + in_year - 719_468;
    u64::try_from(days).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failed_flake_update_is_said_without_waiting_for_the_rest() {
        // The config as it is now takes a while to read; the update fails
        // at once. Its error comes then, not after the read.
        let t = std::time::Instant::now();
        let slow = || {
            std::thread::sleep(std::time::Duration::from_secs(20));
            Ok(Look::default())
        };
        let r = both_read(
            slow,
            || None,
            || Err("couldn't update your flake's inputs: offline".into()),
            || unreachable!("nothing to read once fetching failed"),
        );
        assert_eq!(
            r.err().as_deref(),
            Some("couldn't update your flake's inputs: offline")
        );
        assert!(t.elapsed().as_secs() < 10, "{:?}", t.elapsed());
    }

    #[test]
    fn a_small_channel_is_known_from_the_channel_list() {
        // `nixos-version` says 25.11 on nixos-25.11 and -small alike.
        let list = "https://nixos.org/channels/nixos-25.11-small nixos\n\
                    https://github.com/nix-community/home-manager/archive/master.tar.gz home-manager\n";
        assert_eq!(followed(list).as_deref(), Some("nixos-25.11-small"));
        let listed = followed(list);
        assert_eq!(
            with_listed(Some("nixos-25.11".into()), listed.clone()).as_deref(),
            Some("nixos-25.11-small")
        );
        let unstable = followed("https://channels.nixos.org/nixos-unstable-small/ nixos\n");
        assert_eq!(
            with_listed(Some("nixos-unstable".into()), unstable).as_deref(),
            Some("nixos-unstable-small")
        );
        // A list that says something else than what is there: the
        // nixpkgs a rebuild would use wins, as without a list.
        assert_eq!(
            with_listed(Some("nixos-26.05".into()), listed).as_deref(),
            Some("nixos-26.05")
        );
        assert_eq!(
            with_listed(Some("nixos-25.11".into()), None).as_deref(),
            Some("nixos-25.11")
        );
        // Only a channel's name is taken, of the entry for nixpkgs.
        assert_eq!(followed("https://example.org/x;rm nixos\n"), None);
        assert_eq!(
            followed("https://nixos.org/channels/nixos-25.11 other\n"),
            None
        );
        assert_eq!(
            followed("https://nixos.org/channels/nixpkgs-unstable nixpkgs\n").as_deref(),
            Some("nixpkgs-unstable")
        );
    }

    #[test]
    fn a_channel_guessed_from_the_version_says_so() {
        // A normal user can't read root's list: the version says 25.11,
        // which nixos-25.11-small says too.
        assert!(guessed(Some("nixos-25.11"), None, true));
        // A list of your own that names another channel settles nothing.
        assert!(guessed(Some("nixos-25.11"), Some("nixpkgs-unstable"), true));
        // Read, or made exact by a list: no guess.
        assert!(!guessed(Some("nixos-25.11"), None, false));
        assert!(!guessed(
            Some("nixos-25.11"),
            Some("nixos-25.11-small"),
            true
        ));
        assert!(!guessed(Some("nixos-25.11"), Some("nixos-25.11"), true));
        // No channel at all is no guess at one.
        assert!(!guessed(None, None, true));

        let mut c = Check::sample();
        assert_eq!(c.assumed(), None);
        c.have.channel_guessed = true;
        assert_eq!(
            c.assumed().as_deref(),
            Some(
                "couldn't read root's channel list: assuming nixos-25.11 \
                 (a -small channel would look the same)"
            )
        );
        let v = serde_json::to_value(&c.have).unwrap();
        assert_eq!(v["channel_guessed"], true);
    }

    #[test]
    fn a_channel_that_cant_be_asked_takes_nothing_else_with_it() {
        // On 25.11 with 26.05 out: unstable's request fails, and what the
        // others said is offered all the same, with what wasn't learned.
        let have = Source {
            channel: Some("nixos-25.11".into()),
            revision: Some("b6018f87da91".into()),
            ..Source::default()
        };
        let server = |c: &str| match c {
            "nixos-25.11" => Ok(Some("4d32be5ef474".to_string())),
            "nixos-26.05" => Ok(Some("aaaabbbbcccc".to_string())),
            "nixos-unstable" => Err("channels.nixos.org answered 503".to_string()),
            _ => Ok(None),
        };
        let check = check_from(have.clone(), false, &server);
        let kinds: Vec<_> = check
            .targets
            .iter()
            .map(|t| (t.name.as_str(), t.kind))
            .collect();
        assert_eq!(
            kinds,
            [
                ("nixos-25.11", Kind::Latest),
                ("nixos-26.05", Kind::Release)
            ]
        );
        assert_eq!(check.latest, Some(false));
        assert_eq!(
            check.unreached,
            ["couldn't ask about nixos-unstable: channels.nixos.org answered 503"]
        );
        // Nothing answers: what you have is still there to see, and each
        // question that went unanswered is said.
        let down = |_: &str| Err("could not resolve host".to_string());
        let check = check_from(have, false, &down);
        assert_eq!(check.have.channel.as_deref(), Some("nixos-25.11"));
        assert_eq!(check.latest, None);
        assert_eq!(
            check.unreached,
            [
                "couldn't ask about nixos-25.11: could not resolve host",
                "couldn't ask about nixos-26.05: could not resolve host",
                "couldn't ask about nixos-unstable: could not resolve host",
            ]
        );
    }

    #[test]
    fn a_name_with_its_hash_comes_apart_again() {
        let none = BTreeSet::new();
        let base = format!("{}-chromium-libsecret", "1a2b3c4d".repeat(4));
        assert_eq!(hashed_name(&base), "chromium-libsecret#1a2b3c4d");
        let (name, version) = versioned(&hashed_name(&base), &none);
        assert_eq!(
            (name.as_str(), version.as_str()),
            ("chromium-libsecret", "#1a2b3c4d")
        );
        assert!(!shown(&version));
        let git = format!("{}-git-2.51.2", "1a2b3c4d".repeat(4));
        assert_eq!(hashed_name(&git), "git-2.51.2");
        assert!(shown(&versioned(&hashed_name(&git), &none).1));
    }

    #[test]
    fn the_size_says_it_is_not_the_growth_and_what_it_leaves_out() {
        let mut p = Preview {
            closure_bytes_before: Some(2 << 30),
            closure_bytes_after: Some(2 << 30),
            ..Preview::default()
        };
        let s = p.closure_words().unwrap();
        assert!(
            s.starts_with("size with all it needs: 2.0 GiB → 2.0 GiB"),
            "{s}"
        );
        assert!(!s.contains("not counting"), "{s}");
        p.unsized_built = vec!["nixos-27.05pre1143173.0e38b80e8995".into()];
        let s = p.size_value().unwrap();
        assert!(
            s.ends_with(", not counting some of what's built here"),
            "{s}"
        );
        // A download no cache sized is counted, being anything at all.
        p.unsized_fetched = vec!["texlive-2025".into(), "cuda-12".into()];
        let s = p.size_value().unwrap();
        assert!(
            s.ends_with(
                ", not counting 2 downloads no cache gave a size for, nor some of what's built here"
            ),
            "{s}"
        );
        p.unsized_built.clear();
        p.unsized_fetched.pop();
        let s = p.size_value().unwrap();
        assert!(
            s.ends_with(", not counting a download no cache gave a size for"),
            "{s}"
        );
    }

    /// What came or went says what it takes; what stayed, how it changed.
    #[test]
    fn a_size_is_what_it_takes_or_how_it_changed() {
        let c = |old: Option<&str>, before: Option<u64>, new: Option<&str>, after| Change {
            old: old.map(String::from),
            new: new.map(String::from),
            bytes_before: before,
            bytes_after: after,
            ..Change::default()
        };
        let words = |c: Change| c.size_words();
        let mib = 1 << 20;
        let came = c(None, None, Some("1.0"), Some(3 * mib));
        assert_eq!(words(came), Some("3.0 MiB".into()));
        let went = c(Some("1.0"), Some(2 * mib), None, None);
        assert_eq!(words(went), Some("2.0 MiB".into()));
        let grew = c(Some("1.0"), Some(mib), Some("1.1"), Some(2 * mib));
        assert_eq!(words(grew), Some("+1.0 MiB".into()));
        let same = c(Some("1.0"), Some(mib), Some("1.1"), Some(mib));
        assert_eq!(words(same), None);
        let empty = c(None, None, Some("1.0"), Some(0));
        assert_eq!(words(empty), None);
        let counted = Change {
            bytes: Some(5 * mib),
            ..c(None, None, Some("1.0"), None)
        };
        assert_eq!(words(counted), Some("5.0 MiB".into()));
    }

    #[test]
    fn a_package_whose_insides_changed_says_through_what() {
        let c = |old: Option<&str>, new: Option<&str>| Change {
            name: "man-db".into(),
            old: old.map(String::from),
            new: new.map(String::from),
            via: Some("groff".into()),
            ..Change::default()
        };
        let words = |o, n| c(o, n).via_words().unwrap();
        assert_eq!(
            words(Some("1.23.0"), Some("1.24.2")),
            "via groff 1.23.0 → 1.24.2"
        );
        assert_eq!(words(None, Some("1.24.2")), "via groff, new 1.24.2");
        assert_eq!(words(Some("1.23.0"), None), "via groff 1.23.0, gone");
    }

    #[test]
    fn a_system_is_made_from_a_channel_with_its_revision() {
        let system = "nixos-system-x-25.11.12484.b6018f87da91";
        assert!(made_of(system, "12484.b6018f87da91"));
        assert!(made_of(system, "b6018f87da91"));
        assert!(!made_of(system, "12000.aaaaaaaaaaaa"));
        assert!(!made_of(system, ""));
    }

    #[test]
    fn versions_say_which_channel() {
        let f = |v: &str| {
            let (c, r) = from_version(v);
            (c.unwrap_or_default(), r.unwrap_or_default())
        };
        let stable = f("25.11.12484.b6018f87da91");
        assert_eq!(stable, ("nixos-25.11".into(), "b6018f87da91".into()));
        let unstable = f("26.05pre904683.c555305170f8");
        assert_eq!(unstable, ("nixos-unstable".into(), "c555305170f8".into()));
        // A flake's, with a date, and one with neither.
        assert_eq!(f("26.11.20261201.c555305").0, "nixos-26.11");
        assert_eq!(f("custom"), Default::default());
        assert_eq!(f(""), Default::default());
        assert_eq!(f("25.é1.x"), Default::default());
        // Cut inside a letter, it is still no version.
        assert_eq!(f("25.1é.x"), Default::default());
    }

    #[test]
    fn releases_come_twice_a_year() {
        assert_eq!(unstable("nixos-25.11").as_deref(), Some("nixos-unstable"));
        assert_eq!(
            unstable("nixos-25.05-small").as_deref(),
            Some("nixos-unstable-small")
        );
        assert_eq!(
            releases_after("nixos-25.11")[..4],
            ["nixos-26.05", "nixos-26.11", "nixos-27.05", "nixos-27.11"]
        );
        // Not only two years on: an old release still finds the newest.
        assert!(releases_after("nixos-24.05").contains(&"nixos-26.11".to_string()));
        assert_eq!(releases_after("nixos-25.05-small")[0], "nixos-25.11-small");
        for none in ["nixos-unstable", "master", "nixos-25.07", "nixos-x.05"] {
            assert!(releases_after(none).is_empty(), "{none}");
            // Nor is there an unstable to move to.
            assert_eq!(unstable(none), None);
        }
    }

    fn lock(original: &str) -> Result<Source, String> {
        from_lock(
            &format!(
                r#"{{"root": "root", "nodes": {{
                "root": {{"inputs": {{"home": "home", "nixpkgs": "nixpkgs_2", "other": ["home", "nixpkgs"]}}}},
                "home": {{"original": {{"type": "github", "owner": "x", "repo": "home"}}, "locked": {{}}}},
                "nixpkgs_2": {{"original": {original}, "locked": {{"rev": "abc1234", "lastModified": 1796087880}}}}
            }}}}"#
            ),
            None,
        )
    }

    #[test]
    fn only_a_plain_name_in_a_lock_is_taken_for_a_channel() {
        let channel = |r: &str| {
            let o = format!(
                r#"{{"type": "github", "owner": "NixOS", "repo": "nixpkgs", "ref": "{r}"}}"#
            );
            lock(&o).unwrap().channel
        };
        assert_eq!(
            channel("nixos-25.11-small").as_deref(),
            Some("nixos-25.11-small")
        );
        assert_eq!(channel("nixos-x;touch${IFS}pwned"), None);
        assert_eq!(channel("nixos-x/../y"), None);
    }

    #[test]
    fn a_fork_of_nixpkgs_is_not_the_channel_of_its_branch() {
        let channel = |o: &str| lock(o).unwrap().channel;
        for fork in [
            r#"{"type": "github", "owner": "numtide", "repo": "nixpkgs-unfree", "ref": "nixos-unstable"}"#,
            r#"{"type": "github", "owner": "acme", "repo": "nixpkgs", "ref": "nixos-25.11"}"#,
            r#"{"type": "gitlab", "owner": "NixOS", "repo": "nixpkgs", "ref": "nixos-25.11"}"#,
            r#"{"type": "git", "url": "https://git.acme.com/NixOS/nixpkgs", "ref": "nixos-25.11"}"#,
            r#"{"type": "git", "url": "https://github.com/acme/nixpkgs", "ref": "nixos-25.11"}"#,
            r#"{"type": "indirect", "id": "acme-nixpkgs", "ref": "nixos-25.11"}"#,
            r#"{"type": "tarball", "url": "https://mirror.acme.com/channels.nixos.org/nixos-25.11/nixexprs.tar.xz"}"#,
        ] {
            assert_eq!(channel(fork), None, "{fork}");
        }
        for nixos in [
            r#"{"type": "github", "owner": "nixos", "repo": "NixPkgs", "ref": "nixos-25.11"}"#,
            r#"{"type": "git", "url": "ssh://git@github.com/NixOS/nixpkgs.git", "ref": "nixos-25.11"}"#,
            r#"{"type": "indirect", "id": "nixpkgs", "ref": "nixos-25.11"}"#,
        ] {
            assert_eq!(channel(nixos).as_deref(), Some("nixos-25.11"), "{nixos}");
        }
        // Its own address is still what an update is read from.
        let o = r#"{"type": "github", "owner": "acme", "repo": "nixpkgs", "ref": "nixos-25.11"}"#;
        assert_eq!(
            lock(o).unwrap().input.unwrap().url,
            "github:acme/nixpkgs/nixos-25.11"
        );
    }

    #[test]
    fn locks_say_what_a_flake_follows() {
        let s = lock(
            r#"{"type": "git", "url": "https://github.com/NixOS/nixpkgs", "ref": "nixos-unstable", "shallow": true}"#,
        )
        .unwrap();
        assert_eq!(s.channel.as_deref(), Some("nixos-unstable"));
        assert_eq!(s.revision.as_deref(), Some("abc1234"));
        assert_eq!(
            s.input.unwrap(),
            Input {
                name: "nixpkgs".into(),
                // As the flake has it, so its cache is shared.
                url: "git+https://github.com/NixOS/nixpkgs?ref=nixos-unstable&shallow=1".into(),
            }
        );
        let url = |o: &str| lock(o).unwrap().input.unwrap().url;
        let o = r#"{"type": "github", "owner": "NixOS", "repo": "nixpkgs", "ref": "nixos-25.11"}"#;
        assert_eq!(url(o), "github:NixOS/nixpkgs/nixos-25.11");
        let o = r#"{"type": "tarball", "url": "https://channels.nixos.org/nixos-25.11/nixexprs.tar.xz"}"#;
        assert_eq!(lock(o).unwrap().channel.as_deref(), Some("nixos-25.11"));
        let o = r#"{"type": "indirect", "id": "nixpkgs"}"#;
        assert_eq!(url(o), "flake:nixpkgs");
        assert_eq!(lock(o).unwrap().channel, None);
        // Nothing to follow, or no telling what.
        let o = r#"{"type": "github", "owner": "NixOS", "repo": "nixpkgs", "rev": "abc1234"}"#;
        assert!(lock(o).unwrap_err().contains("pins nixpkgs"));
        let o = r#"{"type": "path", "url": "/homes/x/nixpkgs"}"#;
        assert!(lock(o).unwrap_err().contains("comes from a path"));
        // Called nixpkgs, wherever it's from.
        let o = r#"{"type": "path", "path": "/nix/store/x-source"}"#;
        assert!(
            lock(o)
                .unwrap_err()
                .contains("your flake's nixpkgs comes from a path")
        );
        let o = r#"{"type": "github", "owner": "me", "repo": "pkgs", "ref": "nixos-25.11"}"#;
        assert_eq!(url(o), "github:me/pkgs/nixos-25.11");
        assert!(from_lock("{}", None).is_err());
        assert!(from_lock("nonsense", None).is_err());
    }

    #[test]
    fn a_flake_given_by_a_folder_in_it_is_read_from_its_own_folder() {
        let tmp = std::env::temp_dir().join(format!("trek-update-up-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(tmp.join("hosts")).unwrap();
        std::fs::write(tmp.join("flake.nix"), "{ }").unwrap();
        let lock = r#"{"root": "root", "nodes": {
            "root": {"inputs": {"nixpkgs": "nixpkgs"}},
            "nixpkgs": {"original": {"type": "github", "owner": "NixOS", "repo": "nixpkgs", "ref": "nixos-25.11"}, "locked": {"rev": "abc1234"}}
        }}"#;
        std::fs::write(tmp.join("flake.lock"), lock).unwrap();
        let config = Config::Flake {
            dir: tmp.join("hosts").to_string_lossy().into_owned(),
            name: "h".into(),
            exact: true,
        };
        let s = source(&config).unwrap();
        assert_eq!(s.channel.as_deref(), Some("nixos-25.11"));
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn nixpkgs_is_chosen_by_what_it_is_not_its_name_length() {
        let s = from_lock(
            r#"{"root": "root", "nodes": {
                "root": {"inputs": {"lib": "lib", "pkgs": "pkgs", "w": "w"}},
                "w": {"original": {"type": "github", "owner": "nix-community", "repo": "nixpkgs-wayland"},
                    "locked": {"owner": "nix-community", "repo": "nixpkgs-wayland", "rev": "1"}},
                "lib": {"original": {"type": "github", "owner": "nix-community", "repo": "nixpkgs.lib"},
                    "locked": {"owner": "nix-community", "repo": "nixpkgs.lib", "rev": "2"}},
                "pkgs": {"original": {"type": "github", "owner": "NixOS", "repo": "nixpkgs", "ref": "nixos-25.11"},
                    "locked": {"owner": "NixOS", "repo": "nixpkgs", "rev": "abc1234"}}
            }}"#,
            None,
        )
        .unwrap();
        assert_eq!(s.input.unwrap().name, "pkgs");
    }

    #[test]
    fn a_nixpkgs_that_follows_another_inputs_is_that_one() {
        let s = from_lock(
            r#"{"root": "root", "nodes": {
                "root": {"inputs": {"cfg": "cfg", "nixpkgs": ["cfg", "nixpkgs"]}},
                "cfg": {"inputs": {"nixpkgs": "nixpkgs_2"}, "original": {"type": "github", "owner": "me", "repo": "cfg"}, "locked": {}},
                "nixpkgs_2": {"original": {"type": "github", "owner": "NixOS", "repo": "nixpkgs", "ref": "nixos-25.11"}, "locked": {"rev": "abc1234"}}
            }}"#,
            None,
        )
        .unwrap();
        assert_eq!(s.channel.as_deref(), Some("nixos-25.11"));
        assert_eq!(s.revision.as_deref(), Some("abc1234"));
        // Overridden where it comes from, so both have the new one.
        assert_eq!(s.input.unwrap().name, "cfg/nixpkgs");
        // Following round in circles is no answer.
        let lock = r#"{"root": "root", "nodes": {"root": {"inputs": {"nixpkgs": ["nixpkgs"]}}}}"#;
        assert!(from_lock(lock, None).is_err());
    }

    #[test]
    fn a_lock_whose_lists_name_lists_is_read_soon() {
        let lock = crate::inputs::tests::branching_lock(15, 10);
        assert!(from_lock(&lock, None).is_err());
    }

    #[test]
    fn what_flake_lock_says_cannot_reach_the_terminal() {
        let err = from_lock(
            r#"{"root": "root", "nodes": {
                "root": {"inputs": {"nixpkgs": "n"}},
                "n": {"original": {"type": "\u001b]0;PWNED\u0007"}, "locked": {}}
            }}"#,
            None,
        )
        .unwrap_err();
        assert!(
            !err.contains('\u{1b}') && err.contains("?]0;PWNED?"),
            "{err}"
        );
        let s = from_lock(
            r#"{"root": "root", "nodes": {
                "root": {"inputs": {"nixpkgs": "n"}},
                "n": {"original": {"type": "github", "owner": "NixOS", "repo": "nixpkgs", "ref": "x\u001b[31m"}, "locked": {}}
            }}"#,
            None,
        )
        .unwrap();
        assert_eq!(s.input.unwrap().url, "github:NixOS/nixpkgs/x?[31m");
    }

    #[test]
    fn of_several_nixpkgs_the_running_system_says_which() {
        let lock = r#"{"root": "root", "nodes": {
            "root": {"inputs": {"nixpkgs-stable": "a", "nixpkgs-unstable": "b", "old": "b"}},
            "a": {"original": {"type": "github", "owner": "NixOS", "repo": "nixpkgs", "ref": "nixos-25.11"}, "locked": {"rev": "b6018f87da91aaaa"}},
            "b": {"original": {"type": "github", "owner": "NixOS", "repo": "nixpkgs", "ref": "nixos-unstable"}, "locked": {"rev": "4d32be5ef474bbbb"}}
        }}"#;
        let s = from_lock(lock, Some("4d32be5ef474")).unwrap();
        assert_eq!(s.channel.as_deref(), Some("nixos-unstable"));
        assert!(s.of_several.is_empty());
        // Nothing says: the first, and that it's a guess. Two names for one
        // node are one nixpkgs.
        for running in [None, Some("0000000")] {
            let s = from_lock(lock, running).unwrap();
            assert_eq!(s.channel.as_deref(), Some("nixos-25.11"));
            assert_eq!(s.of_several, ["nixpkgs-stable", "nixpkgs-unstable"]);
        }
        // One called nixpkgs is taken first, but the running system has the
        // last word.
        let lock = lock.replace("nixpkgs-stable", "nixpkgs");
        assert_eq!(
            from_lock(&lock, None).unwrap().input.unwrap().name,
            "nixpkgs"
        );
        let s = from_lock(&lock, Some("4d32be5ef474")).unwrap();
        assert_eq!(s.input.unwrap().name, "nixpkgs-unstable");
    }

    fn look(kernel: &str, packages: &[&str]) -> Look {
        Look {
            machine: None,
            version: "1".into(),
            kernel: Some(kernel.into()),
            packages: packages.iter().map(|p| p.to_string()).collect(),
            ..Look::default()
        }
    }

    #[test]
    fn a_terminal_description_added_is_not_the_terminal() {
        let now = look("6.18", &["git-2.51.2"]);
        let next = look(
            "6.18",
            &["git-2.51.2", "ghostty-1.3.1-terminfo", "ghostty-1.3.1-man"],
        );
        let p = compare(&now, &next, None);
        let names: Vec<&str> = p.changes.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, ["ghostty terminfo"]);
    }

    #[test]
    fn a_wrapper_without_a_version_still_changes() {
        // preview.nix names a wrapper by what it wraps, or else by its hash.
        let now = look(
            "6.18.66",
            &[
                "chromium-libsecret-145.0",
                "ns#aaaaaaaa",
                "tool#cccccccc",
                "nixos-help#dddddddd",
            ],
        );
        let next = look(
            "6.18.66",
            &[
                "chromium-libsecret-146.0",
                "ns#bbbbbbbb",
                "tool#cccccccc",
                "nixos-help#eeeeeeee",
            ],
        );
        let o = Origins {
            by: [("ns", "packages.nix")]
                .map(|(n, f)| (n.to_string(), Origin::Listed { file: f.into() }))
                .into(),
            ..Default::default()
        };
        let p = compare(&now, &next, Some(&o));
        let c = |n: &str| p.changes.iter().find(|c| c.name == n);
        let chromium = c("chromium-libsecret").unwrap();
        assert_eq!(chromium.old.as_deref(), Some("145.0"));
        assert_eq!(chromium.new.as_deref(), Some("146.0"));
        // A hash is never shown: the change has no version to give.
        let ns = c("ns").unwrap();
        assert_eq!((ns.old.as_deref(), ns.new.as_deref()), (Some(""), Some("")));
        assert!(c("tool").is_none());
        // NixOS's own script, not asked for: its hash changing isn't news.
        assert!(c("nixos-help").is_none());
        assert_eq!(p.changes.len(), 2);
        // Nor Home Manager's own, though it's among a user's packages.
        let (mut now, mut next) = (look("6.18.66", &[]), look("6.18.66", &[]));
        now.user_packages = vec!["hm-session-vars.sh#aaaaaaaa".into()];
        next.user_packages = vec!["hm-session-vars.sh#bbbbbbbb".into()];
        let p = compare(&now, &next, Some(&o));
        assert!(p.changes.iter().all(|c| c.name != "hm-session-vars.sh"));
        // A version both share, and a hash on one side: changed inside.
        let now = look("6.18.66", &["ns-1.2"]);
        let next = look("6.18.66", &["ns-1.2", "ns#bbbbbbbb"]);
        let p = compare(&now, &next, Some(&o));
        let ns = &p.changes[0];
        assert_eq!((ns.old.as_deref(), ns.new.as_deref()), (Some(""), Some("")));
    }

    #[test]
    fn a_preview_compares_packages() {
        let now = look(
            "6.18.66",
            &[
                "git-2.51.2",
                "git-2.51.2-doc",
                "jq-1.8.1",
                "nano-8.7",
                "wrapper",
            ],
        );
        let next = look(
            "6.18.67",
            &["git-3.0.0", "jq-1.8.1", "dbus-broker-37", "wrapper"],
        );
        let o = Origins {
            system_path: String::new(),
            by: [("git", "configuration.nix"), ("jq", "configuration.nix")]
                .map(|(n, f)| (n.to_string(), Origin::Listed { file: f.into() }))
                .into(),
            ..Default::default()
        };
        let p = compare(&now, &next, Some(&o));
        let c = |n: &str| p.changes.iter().find(|c| c.name == n).unwrap();
        assert_eq!(p.changes.len(), 3);
        let git = c("git");
        assert_eq!(git.old.as_deref(), Some("2.51.2"));
        assert_eq!(git.new.as_deref(), Some("3.0.0"));
        assert!(git.major() && git.yours == Some(true));
        assert!(c("dbus-broker").old.is_none() && c("nano").new.is_none());
        // Not in the config now, so there is no telling.
        assert_eq!(c("nano").yours, None);
        assert_eq!((p.same, p.yours_same), (2, 1));
        assert_eq!(p.kernel, Some(("6.18.66".into(), "6.18.67".into())));
        // Who asked isn't known, and nothing changed.
        let p = compare(&now, &now, None);
        assert!(p.changes.is_empty() && p.kernel.is_none());
    }

    #[test]
    fn only_what_is_new_is_worth_saying() {
        let mut now = look("1", &["git-1"]);
        now.warnings = vec!["old news".into()];
        let mut next = look("1", &["git-1"]);
        next.warnings = vec!["old news".into(), "foo has\n  been renamed".into()];
        next.problems = vec!["bar is gone".into()];
        next.user_packages = vec!["jq-1.8".into()];
        let p = compare(&now, &next, None);
        assert_eq!(p.warnings, ["foo has been renamed"]);
        assert_eq!(p.problems, ["bar is gone"]);
        assert!(!p.broken_already);
        assert_eq!(p.changes[0].yours, Some(true));
    }

    #[test]
    fn a_config_that_wouldnt_build_already_still_wouldnt() {
        let mut now = look("1", &["git-1"]);
        now.problems = vec!["my assertion".into()];
        now.impure = Some("access to absolute path '/etc'".into());
        let mut next = look("1", &["git-2"]);
        next.problems = vec!["my assertion".into()];
        next.impure = now.impure.clone();
        let p = compare(&now, &next, None);
        assert_eq!(p.problems, ["my assertion"]);
        assert!(p.broken_already);
        // Needing --impure is said when it's news: always, for a rebuild.
        now.impure = None;
        let p = compare(&now, &next, None);
        assert_eq!(
            p.problems[1],
            "not without --impure: access to absolute path '/etc'"
        );
    }

    #[test]
    fn a_release_ends_by_its_date() {
        let day = |d: &str| days_from(d).unwrap() * 86_400;
        // 25.11's fixes stop at the end of June 2026, with only 26.05 out.
        let (june, july) = (day("20260615"), day("20260715"));
        assert!(!ended("nixos-25.11", Some(1), june));
        assert!(ended("nixos-25.11", Some(1), july));
        assert!(ended("nixos-25.11-small", Some(1), july));
        // 26.05 late: 25.11 goes on until it's out.
        assert!(!ended("nixos-25.11", Some(0), july));
        assert!(ended("nixos-25.11", Some(2), june));
        // Without asking: the date alone.
        assert!(ended("nixos-25.11", None, july));
        assert!(!ended("nixos-unstable", None, july));
    }

    #[test]
    fn a_preview_comes_to_one_answer() {
        let rebuild = |applied, pieces: Vec<crate::rebuild::Piece>| Preview {
            rebuild: Some(Rebuild {
                applied,
                pieces,
                ..Rebuild::default()
            }),
            ..Preview::default()
        };
        let piece = crate::rebuild::Piece {
            kind: crate::rebuild::PieceKind::File,
            name: "hosts".into(),
            what: crate::rebuild::What::Changed,
            on_change: None,
        };
        assert_eq!(rebuild(Some(true), vec![]).outcome(), Outcome::Nothing);
        assert!(rebuild(Some(true), vec![]).takes_nothing().is_some());
        assert!(rebuild(Some(false), vec![]).takes_nothing().is_none());
        assert_eq!(rebuild(Some(false), vec![piece]).outcome(), Outcome::Listed);
        // A user or a group: the system changes, but nothing is listed.
        assert_eq!(rebuild(Some(false), vec![]).outcome(), Outcome::Unnamed);
        let mut broken = rebuild(None, vec![]);
        broken.problems = vec!["my assertion".into()];
        assert_eq!(broken.outcome(), Outcome::WouldNotBuild);
        // Nothing to work out the cost of.
        assert!(broken.takes_nothing().unwrap().contains("wouldn't build"));
        // An update compares packages.
        let mut update = Preview::default();
        assert_eq!(update.outcome(), Outcome::Nothing);
        update.kernel = Some(("1".into(), "2".into()));
        assert_eq!(update.outcome(), Outcome::Listed);
    }

    #[test]
    fn no_network_is_not_the_configs_fault() {
        assert!(is_fetching("Failed to fetch git repository 'https://x'"));
        assert!(is_fetching(
            "unable to download 'https://x': Could not resolve host"
        ));
        assert!(!is_fetching("The option `foo' does not exist"));
        assert!(!is_fetching("attribute 'fetchPypiLegacy' missing"));
    }

    #[test]
    fn updating_a_flake_says_which_inputs_move() {
        let lock = |nixpkgs: &str, when: u64| {
            format!(
                r#"{{"root": "root", "nodes": {{
                    "root": {{"inputs": {{"nixpkgs": "nixpkgs", "tool": "tool", "hm": "hm"}}}},
                    "nixpkgs": {{"locked": {{"rev": "{nixpkgs}", "lastModified": {when}}}}},
                    "tool": {{"locked": {{"rev": "same", "lastModified": 5}}}},
                    "hm": {{"locked": {{"narHash": "sha256-x"}}}}
                }}}}"#
            )
        };
        let old = lock("aaa", 1_000_000);
        let new = lock("bbb", 1_000_000 + 12 * 86_400);
        let m = moved(&old, &new);
        assert_eq!(m.len(), 1, "{m:?}");
        assert_eq!(m[0].name, "nixpkgs");
        assert_eq!(m[0].newer(), "12 days newer");
        assert!(moved(&old, &old).is_empty());
        assert!(moved("not json", &new).is_empty());
    }

    #[test]
    fn a_rebuild_in_a_specialisation_reads_that_specialisation() {
        // A machine as nixosSystem gives it, with only what preview.nix reads.
        let system = |top: &str, special: &str| {
            format!(
                r#"{{
                system.nixos.label = "26.05"; boot.isContainer = true;
                environment = {{ systemPackages = [ "/nix/store/{h}-{top}-pkg" ];
                    extraOutputsToInstall = [ ]; pathsToLink = [ ]; etc = {{ }}; }};
                users.users = {{ }}; warnings = [ ]; assertions = [ ];
                system.build.toplevel.outPath = "/nix/store/{h}-{top}";
                system.path.outPath = "/nix/store/{h}-{top}-path";
                systemd = {{ services = {{ }}; units = {{ }}; }};
                specialisation = {special};
            }}"#,
                h = "a".repeat(32)
            )
        };
        let gaming = system("gaming", "{ }");
        let base = system("base", &format!("{{ gaming.configuration = {gaming}; }}"));
        let read = |special: Option<&str>| -> Option<serde_json::Value> {
            let expr = format!(
                "({}) {{ pc.config = {base}; }}",
                preview_expr(Some("pc"), true, true, true, special)
            );
            let out = std::process::Command::new("nix-instantiate")
                .args(["--eval", "--strict", "--json", "--expr", &expr])
                .stdin(std::process::Stdio::null())
                .output()
                // Where there is no Nix (the package's own build), no telling.
                .ok()?;
            assert!(
                out.status.success(),
                "{}",
                String::from_utf8_lossy(&out.stderr)
            );
            Some(serde_json::from_slice(&out.stdout).unwrap())
        };
        let Some(running) = read(Some("gaming")) else {
            return;
        };
        let system = |v: &serde_json::Value| v["whole"]["system"].as_str().unwrap().to_string();
        assert!(system(&running).ends_with("-gaming"), "{running}");
        assert_eq!(
            running["packages"][0].as_str().unwrap().rsplit('-').nth(1),
            Some("gaming")
        );
        // Not in one, or in one the config doesn't have: the system itself.
        assert!(system(&read(None).unwrap()).ends_with("-base"));
        assert!(system(&read(Some("nope")).unwrap()).ends_with("-base"));
    }

    #[test]
    fn a_config_that_needs_impure_is_told_apart() {
        assert!(needs_impure(
            "access to absolute path '/etc' is forbidden in pure evaluation mode (use '--impure' to override)"
        ));
        assert!(needs_impure(
            "access to absolute path '/etc' is forbidden in pure eval mode (use '--impure' to override)"
        ));
        assert!(needs_impure(
            "in pure evaluation mode, 'fetchTarball' requires a 'sha256' argument"
        ));
        assert!(needs_impure("attribute 'currentSystem' missing"));
        assert!(!needs_impure("undefined variable 'foo'"));
    }

    #[test]
    fn dates_become_days() {
        assert_eq!(days_from("19700101"), Some(0));
        assert_eq!(days_from("20000301"), Some(11_017));
        assert_eq!(days_from("20251201"), Some(20_423));
        assert_eq!(days_from("20251301"), None);
    }

    /// A channel of a year that isn't two digits is no release: the one
    /// as big as a year can be would have a next that overflows.
    #[test]
    fn a_channel_with_a_huge_year_has_no_next() {
        assert!(releases_after("nixos-4294967295.11").is_empty());
        assert_eq!(unstable("nixos-4294967295.11"), None);
        assert_eq!(
            releases_after("nixos-25.11")[..2],
            ["nixos-26.05", "nixos-26.11"]
        );
    }

    /// What flake.locks, channel lists and versions say, made up and
    /// damaged: each read gives an answer or none, never a panic, and
    /// what is shown of it prints as text.
    #[test]
    fn fuzzed_sources_read_safely() {
        use crate::fuzz::{Rng, safe_to_print};
        let lock = r#"{"root": "root", "version": 7, "nodes": {
            "root": {"inputs": {"nixpkgs": "nixpkgs", "other": ["nixpkgs"], "x": "x"}},
            "nixpkgs": {"original": {"type": "github", "owner": "NixOS", "repo": "nixpkgs", "ref": "nixos-25.11"},
                "locked": {"owner": "NixOS", "repo": "nixpkgs", "rev": "abcdef1234567", "lastModified": 1782847189}},
            "x": {"original": {"type": "git", "url": "https://github.com/nixos/nixpkgs.git", "shallow": true},
                "locked": {"rev": "1234567", "narHash": "sha256-x"}}
        }}"#;
        let pieces = [
            "{",
            "}",
            "[",
            "]",
            ":",
            ",",
            "\"",
            "\"nixpkgs\"",
            "\"ref\"",
            "\"type\"",
            "\"tarball\"",
            "\"indirect\"",
            "\"nixos-4294967295.11\"",
            "\"url\"",
            "channels.nixos.org/",
        ];
        let mut rng = Rng::new(61);
        for _ in 0..20_000 {
            let a = match rng.below(3) {
                0 => rng.text(&pieces, 30),
                _ => rng.mutate(lock, &pieces),
            };
            let running = rng.text(&["abcdef", "1234567"], 3);
            match from_lock(&a, Some(&running)) {
                Ok(s) => {
                    let mut said: Vec<&String> = s.channel.iter().chain(&s.revision).collect();
                    said.extend(s.input.iter().flat_map(|i| [&i.name, &i.url]));
                    said.extend(&s.of_several);
                    assert!(said.iter().all(|t| safe_to_print(t)), "{a:?}: {said:?}");
                    if let Some(c) = &s.channel {
                        let _ = (releases_after(c), unstable(c), ended(c, Some(1), rng.u64()));
                    }
                }
                Err(e) => assert!(safe_to_print(&e), "{a:?}: {e:?}"),
            }
            let _ = moved(&a, &rng.mutate(lock, &pieces));
            let v = rng.text(&[".", "25", "11", "05pre", "b6018f87da91", "4294967295"], 6);
            let (channel, _) = from_version(&v);
            if let Some(c) = channel {
                let _ = (releases_after(&c), unstable(&c));
            }
            let list = rng.text(
                &["https://nixos.org/channels/", "nixos-25.11", " nixos", "\n"],
                8,
            );
            let _ = followed(&list);
            let c = rng.text(
                &[
                    "nixos-",
                    "nixpkgs-",
                    "25",
                    ".11",
                    ".05",
                    "-small",
                    "4294967295",
                ],
                5,
            );
            let _ = (releases_after(&c), unstable(&c));
        }
    }
}
