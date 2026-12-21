//! Generations as a history: what each one changed from the one before it.

use std::collections::{BTreeMap, BTreeSet};
use std::time::UNIX_EPOCH;

use crate::graph::Marks;
use crate::load::Loaded;
use crate::rebuild::Piece;
use crate::report::generation_of;
use crate::roots::RootKind;
use crate::store::Snapshot;

/// Generations `from` to `to` (one when the same), deleted: Nix numbers
/// on from the newest, so a number missing below it went.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub struct Deleted {
    pub from: u32,
    pub to: u32,
}

impl Deleted {
    /// "5", "5–6".
    pub fn words(&self) -> String {
        match self.from == self.to {
            true => self.from.to_string(),
            false => format!("{}–{}", self.from, self.to),
        }
    }
}

/// "5–6, 9 deleted"; `None` when nothing is.
pub fn deleted_words(d: &[Deleted]) -> Option<String> {
    (!d.is_empty()).then(|| {
        let all: Vec<String> = d.iter().map(Deleted::words).collect();
        format!("{} deleted", all.join(", "))
    })
}

/// One profile ("system", "your profile"…) and the generations it keeps.
#[derive(Debug, Clone)]
pub struct Profile {
    pub name: String,
    /// What its links are named after: `/nix/var/nix/profiles/system`.
    /// Names may be the same; this isn't.
    pub path: String,
    /// Newest first.
    pub generations: Vec<Generation>,
}

#[derive(Debug, Clone)]
pub struct Generation {
    pub number: u32,
    /// Index into `analysis.holders`.
    pub holder: usize,
    /// Index into `roots`: its link.
    pub root: usize,
    /// When its link was made (Unix seconds).
    pub created: Option<u64>,
    /// Its profile points to it.
    pub current: bool,
    pub booted: bool,
    /// It is the running system (`/run/current-system`), or holds it as one
    /// of its specialisations.
    pub running: bool,
    /// The system profile points to it but something else is running: NixOS
    /// starts it at the next restart (after `nixos-rebuild boot`, say).
    pub starts_next: bool,
    /// An older generation with exactly the same contents.
    pub same_as: Option<u32>,
    /// What changed from the generation before; `None` for the oldest.
    pub change: Option<Change>,
    /// A profile Home Manager put its packages in, as one environment
    /// (`home-manager-path`).
    pub home_manager: bool,
}

/// A difference between two generations, in packages: what is in the
/// environment itself, not everything it pulls in.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Change {
    pub added: Vec<String>,
    pub removed: Vec<String>,
    /// Name, old version, new version.
    pub updated: Vec<(String, String, String)>,
    /// Store paths that came and went, at any depth.
    pub new_paths: usize,
    pub gone_paths: usize,
    /// Everything else whose version changed, at any depth, as `nix store
    /// diff-closures` sees it. What a package is made of, or wraps (chromium
    /// inside chromium-libsecret), changes without its name changing.
    pub under: Vec<Under>,
    /// How many packages were only rebuilt, at the same version, and what
    /// their new copies take on disk.
    pub rebuilt: usize,
    pub rebuilt_bytes: u64,
    /// What its new paths take: what came into the store with it, that the
    /// generation before didn't have.
    pub new_bytes: u64,
    /// Of `new_bytes`, by package: what its own new paths take, and those
    /// of what only it needs (git brings gettext), as the compare page
    /// counts them. What several need, or the generation itself, is in no
    /// package's.
    pub new_by: BTreeMap<String, u64>,
    /// A system's services and files in /etc, when its packages are the same.
    pub pieces: Vec<Piece>,
    /// Services and files in /etc were compared (a system's, with the same
    /// packages), so none in `pieces` means none differ.
    pub pieces_read: bool,
}

/// Something that isn't one of the packages, but that they need.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Under {
    pub name: String,
    /// Its versions; "" when it isn't there, or has none. The same on
    /// both sides when it was rebuilt at that version.
    pub old: String,
    pub new: String,
    /// The one package that needs it, when only one does (chromium inside
    /// a config's own chromium-libsecret): it's part of that one.
    pub inside: Option<String>,
    /// A store path of it: the new one, or the old when it went.
    pub path: Option<u32>,
}

impl Change {
    /// Forgets what packages it doesn't list brought (`new_by`): those
    /// rebuilt at the same version, or the generation's own. A generation
    /// can rebuild thousands, and each is kept as long as the history.
    pub fn keep_listed_only(&mut self) {
        let listed: BTreeSet<&str> = (self.added.iter().chain(&self.removed))
            .chain(self.updated.iter().map(|(n, _, _)| n))
            .chain(self.under.iter().map(|u| &u.name))
            .map(String::as_str)
            .collect();
        self.new_by.retain(|n, _| listed.contains(n.as_str()));
    }

    pub fn packages_changed(&self) -> bool {
        !(self.added.is_empty() && self.removed.is_empty() && self.updated.is_empty())
    }
}

impl Profile {
    /// Going to `g` takes Home Manager's packages away, the `home-manager`
    /// command among them: the one in use has them, `g` hasn't.
    pub fn leaves_home_manager(&self, g: &Generation) -> bool {
        self.current().is_some_and(|c| c.home_manager) && !g.home_manager
    }

    /// The generation `g`'s change is from: the one kept before it.
    pub fn before(&self, g: &Generation) -> Option<u32> {
        let at = self.generations.iter().position(|x| x.number == g.number)?;
        self.generations.get(at + 1).map(|x| x.number)
    }

    pub fn current(&self) -> Option<&Generation> {
        self.generations.iter().find(|g| g.current)
    }

    /// The generation running now, for the system: the current one, unless
    /// it waits for a restart.
    pub fn running(&self) -> Option<&Generation> {
        self.generations.iter().find(|g| g.running)
    }

    /// The numbers gone from its run, 1 to the newest: generations deleted
    /// (Nix numbers them on and never reuses one). Oldest first, a range
    /// each, never a row per number.
    pub fn deleted(&self) -> Vec<Deleted> {
        let mut have: Vec<u32> = self.generations.iter().map(|g| g.number).collect();
        have.sort_unstable();
        let mut out = Vec::new();
        let mut next = 1;
        for n in have {
            if n > next {
                out.push(Deleted {
                    from: next,
                    to: n - 1,
                });
            }
            next = next.max(n.saturating_add(1));
        }
        out
    }

    /// The deleted generations just older than `g`, if there are some:
    /// "5–6 deleted between 4 and 7", "1–122 deleted before it".
    pub fn deleted_before(&self, g: &Generation) -> Option<String> {
        let gap = self
            .deleted()
            .into_iter()
            .find(|d| d.to.saturating_add(1) == g.number)?;
        Some(match gap.from {
            1 => format!("{} deleted before it", gap.words()),
            from => format!(
                "{} deleted between {} and {}",
                gap.words(),
                from - 1,
                g.number
            ),
        })
    }

    /// How many there are to go back to.
    pub fn older(&self) -> usize {
        match self.current() {
            Some(now) => {
                let older = |g: &&Generation| g.number < now.number;
                self.generations.iter().filter(older).count()
            }
            // Not known which is in use, but one is.
            None => self.generations.len().saturating_sub(1),
        }
    }
}

/// What deleting `g` alone frees: nothing while any other link keeps the
/// same thing, be it a twin generation, a `result` link or a gcroot,
/// since a cleanup of `g` then leaves it all in place. /run's links to the
/// system in use and the booted one, and Home Manager's to its current
/// generation, aren't counted: they follow the generation, so the one in
/// use and the booted one keep their figure.
pub fn frees_alone(l: &Loaded, g: &Generation) -> u64 {
    let holder = &l.analysis.holders[g.holder];
    let follows = |kind: &RootKind| {
        matches!(
            kind,
            RootKind::CurrentSystem | RootKind::BootedSystem | RootKind::CurrentHome
        )
    };
    let others = holder
        .roots
        .iter()
        .filter(|&&r| r != g.root && !follows(&l.roots[r].kind));
    match others.count() {
        0 => holder.frees_alone_bytes,
        _ => 0,
    }
}

/// The outputs of a package that are the package: all of it, or its
/// programs.
const WHOLE: [&str; 2] = ["out", "bin"];

/// The outputs of a package that are only a part of it: its manual, its
/// libraries, its headers. Having one of these isn't having the package.
pub const PARTS: [&str; 10] = [
    "lib", "libgcc", "man", "doc", "devdoc", "info", "dev", "terminfo", "static", "debug",
];

/// Whether a store path's name is a package's manual.
pub(crate) fn manual(name: &str) -> bool {
    ["-man", "-doc", "-devdoc", "-info"]
        .iter()
        .any(|m| name.ends_with(m))
}

/// The packages of these store names, by what isn't a manual: what
/// `package_with` needs to know.
pub fn not_manuals<'a>(names: impl Iterator<Item = &'a str>) -> BTreeSet<String> {
    names.filter(|n| !manual(n)).map(|n| package(n).0).collect()
}

/// `package`, for a path among others whose packages, manuals aside, are
/// `others` (`not_manuals`). NixOS installs a package's manual alongside
/// whatever part of it you asked for, so `ghostty-1.3.1-man` beside only
/// `ghostty-1.3.1-terminfo` is "ghostty terminfo" too, not the terminal.
pub fn package_with(name: &str, others: &BTreeSet<String>) -> (String, String) {
    let (n, v) = package(name);
    match terminfo_manual(name, &n, |o| others.contains(o)) {
        Some(with) => (with, v),
        None => (n, v),
    }
}

/// The terminal description whose manual the path `name` (of the package
/// `n`) is, when the description is all of that package there is:
/// `has` says which packages, manuals aside, there are.
fn terminfo_manual(name: &str, n: &str, has: impl Fn(&str) -> bool) -> Option<String> {
    if !manual(name) || has(n) {
        return None;
    }
    let with = format!("{n} terminfo");
    has(&with).then_some(with)
}

/// Two versions in Nix's order (`builtins.compareVersions`): "3.9.1"
/// before "3.12.8", "1.0pre1" before "1.0". Each is split into numbers
/// and words at `.` and `-`; numbers compare as numbers and come after
/// words, but "pre" comes before anything.
pub fn compare_versions(a: &str, b: &str) -> std::cmp::Ordering {
    use std::cmp::Ordering::*;
    fn parts(s: &str) -> impl Iterator<Item = &str> {
        let mut rest = s;
        std::iter::from_fn(move || {
            rest = rest.trim_start_matches(['.', '-']);
            let first = rest.chars().next()?;
            let digit = first.is_ascii_digit();
            let end = rest
                .find(|c: char| c.is_ascii_digit() != digit || (!digit && matches!(c, '.' | '-')))
                .unwrap_or(rest.len());
            let (part, after) = rest.split_at(end);
            rest = after;
            Some(part)
        })
    }
    let number = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    // Numbers of any length: by their digits, leading zeros aside.
    let numbers = |x: &str, y: &str| {
        let (x, y) = (x.trim_start_matches('0'), y.trim_start_matches('0'));
        x.len().cmp(&y.len()).then(x.cmp(y))
    };
    let less = |x: &str, y: &str| match (number(x), number(y)) {
        (true, true) => numbers(x, y) == Less,
        _ if x.is_empty() && number(y) => true,
        _ if x == "pre" && y != "pre" => true,
        _ if y == "pre" => false,
        (true, _) => false,
        (_, true) => true,
        _ => x < y,
    };
    let (mut x, mut y) = (parts(a), parts(b));
    loop {
        match (x.next(), y.next()) {
            (None, None) => return Equal,
            (p, q) => {
                let (p, q) = (p.unwrap_or(""), q.unwrap_or(""));
                if less(p, q) {
                    return Less;
                }
                if less(q, p) {
                    return Greater;
                }
            }
        }
    }
}

/// Versions as a list, in version order, oldest first: "3.9.1, 3.12.8".
pub fn versions_list<'a>(versions: impl IntoIterator<Item = &'a str>) -> String {
    let mut v: Vec<&str> = versions.into_iter().filter(|v| !v.is_empty()).collect();
    v.sort_by(|a, b| compare_versions(a, b).then(a.cmp(b)));
    v.dedup();
    v.join(", ")
}

/// `jq-1.8.1-bin` → `("jq", "1.8.1")`. A package split over several outputs
/// (its manual, its libraries) is still one package, but for its terminal
/// description: `ghostty-1.3.1-terminfo` → `("ghostty terminfo", "1.3.1")`.
pub fn package(name: &str) -> (String, String) {
    // A terminal's description, which NixOS installs for terminals you
    // don't have: having it isn't having the terminal.
    if let Some(s) = name.strip_suffix("-terminfo") {
        let (n, v) = outputs_aside(s);
        if !v.is_empty() {
            return (format!("{n} terminfo"), v);
        }
    }
    outputs_aside(name)
}

/// `package`, but for a terminal's description.
fn outputs_aside(name: &str) -> (String, String) {
    let mut name = name;
    // Only after a version: `nix-info` is a package. The first dash before
    // a digit is found once; a name cut short has a version while it's in.
    let b = name.as_bytes();
    let first_version =
        (0..b.len()).find(|&i| b[i] == b'-' && b.get(i + 1).is_some_and(u8::is_ascii_digit));
    let versioned = |s: &str| first_version.is_some_and(|i| i + 1 < s.len());
    while let Some(s) = WHOLE
        .iter()
        .chain(&PARTS)
        .find_map(|o| name.strip_suffix(o)?.strip_suffix('-'))
        .filter(|s| versioned(s))
    {
        name = s;
    }
    let b = name.as_bytes();
    let dash = (1..b.len().saturating_sub(1)).find(|&i| b[i] == b'-' && b[i + 1].is_ascii_digit());
    match dash {
        Some(i) => {
            // `9.20.23-host`: a version, then another output's name.
            let version = &name[i + 1..];
            let pre = ["rc", "beta", "alpha", "pre", "unstable"];
            let cut = version.match_indices('-').find(|(j, _)| {
                let rest = &version[j + 1..];
                rest.starts_with(|c: char| c.is_ascii_alphabetic())
                    && !pre.iter().any(|p| rest.starts_with(p))
            });
            let version = cut.map_or(version, |(j, _)| &version[..j]);
            (name[..i].to_string(), version.to_string())
        }
        None => (name.to_string(), String::new()),
    }
}

/// The environment a system or a Home Manager generation keeps its packages
/// in, which it points at. `None` for a profile: that is one itself.
pub fn environment(snap: &Snapshot, target: u32) -> Option<u32> {
    let refs = snap.refs.succ(target);
    let named = |n: &str| refs.iter().copied().find(|&p| snap.display_name(p) == n);
    let home = snap.display_name(target) == "home-manager-generation";
    named("system-path").or_else(|| home.then(|| named("home-manager-path")).flatten())
}

/// The store paths of a generation's packages. Home Manager puts all of its
/// own into a profile as one environment (`home-manager-path`): in a
/// profile, that one stands for what it holds, beside the profile's others.
pub fn package_paths(snap: &Snapshot, target: u32) -> Vec<u32> {
    let refs = |p: u32| snap.refs.succ(p).iter().copied().filter(move |&q| q != p);
    let mut out: Vec<u32> = match environment(snap, target) {
        Some(env) => refs(env).collect(),
        None => refs(target)
            .flat_map(|p| match snap.display_name(p) == "home-manager-path" {
                true => refs(p).collect(),
                false => vec![p],
            })
            .collect(),
    };
    out.retain(|&p| is_package_name(snap.display_name(p)));
    out.sort_unstable();
    out.dedup();
    out
}

/// Whether a profile holds Home Manager's packages.
fn holds_home_manager(snap: &Snapshot, target: u32) -> bool {
    let mut refs = snap.refs.succ(target).iter();
    environment(snap, target).is_none()
        && refs.any(|&p| snap.display_name(p) == "home-manager-path")
}

/// Whether something with that name can be a package, not a file an
/// environment keeps about itself (`manifest.nix`, `manifest.json`).
pub fn is_package_name(name: &str) -> bool {
    let plain = [".nix", ".drv", ".json"];
    !plain.iter().any(|e| name.ends_with(e))
}

/// What is installed in an environment (a profile or a whole system): each
/// package's versions, and the biggest of its store paths.
pub type Packages = BTreeMap<String, (BTreeSet<String>, u32)>;

pub fn packages(snap: &Snapshot, target: u32) -> Packages {
    packages_as(snap, target, false)
}

/// The same; `channels`: of a generation of channels, whose versions go by
/// what each was made from (`channel_version`).
pub fn packages_as(snap: &Snapshot, target: u32, channels: bool) -> Packages {
    let mut out = Packages::new();
    let paths = package_paths(snap, target);
    let names = not_manuals(paths.iter().map(|&p| snap.display_name(p)));
    for p in paths {
        let (name, version) = package_with(snap.display_name(p), &names);
        let version = match channels {
            true => channel_version(snap, p, &version),
            false => version,
        };
        let e = out.entry(name).or_insert_with(|| (BTreeSet::new(), p));
        e.0.insert(version);
        if snap.nar_size[p as usize] > snap.nar_size[e.1 as usize] {
            e.1 = p;
        }
    }
    out
}

/// A channel's version is the same for a whole release (`nixpkgs-25.11`),
/// so it goes with what it was made from: the revision it says it is
/// (`.git-revision`, or `.version-suffix`), or else the start of its store
/// hash, which tells two downloads apart.
pub fn channel_version(snap: &Snapshot, p: u32, version: &str) -> String {
    let revision = made_from(std::path::Path::new(&snap.full_path(p)))
        .unwrap_or_else(|| snap.base_name(p).chars().take(8).collect());
    match version.is_empty() {
        true => revision,
        false => format!("{version} ({revision})"),
    }
}

/// The revision a channel says it was made from. The channel is a folder
/// in its store path, named after it.
pub(crate) fn made_from(path: &std::path::Path) -> Option<String> {
    let inner = std::fs::read_dir(path)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .find(|d| d.is_dir())?;
    let read = |f: &str| {
        let text = crate::store::read_small_file(&inner.join(f), 4096).ok()?;
        let text = text.trim();
        (!text.is_empty()).then(|| text.to_string())
    };
    read(".git-revision")
        .map(|r| r.chars().take(12).collect())
        .or_else(|| read(".version-suffix").map(|s| s.trim_start_matches('.').to_string()))
}

/// Whether a root is a generation of channels.
pub fn is_channels(kind: &RootKind) -> bool {
    matches!(kind, RootKind::ChannelsGeneration { .. })
}

/// What changed from `old` to `new` (the targets of two generations).
/// `channels`: they are generations of channels.
pub fn change(
    snap: &Snapshot,
    marks: &mut Marks,
    names: &PackageNames,
    old: u32,
    new: u32,
    channels: bool,
) -> Change {
    let (old, new) = (
        Closure::new(snap, marks, old),
        Closure::new(snap, marks, new),
    );
    change_of(snap, names, &old, &new, channels)
}

/// `change`, from closures already walked: a generation's is in two
/// changes, the one to it and the one from it.
pub fn change_of(
    snap: &Snapshot,
    names: &PackageNames,
    old_closure: &Closure,
    new_closure: &Closure,
    channels: bool,
) -> Change {
    let (old, new) = (old_closure.target, new_closure.target);
    let packages = |t| packages_as(snap, t, channels);
    let (a, b) = (packages(old), packages(new));
    let mut c = Change::default();
    // What only each package needs, that changed, by name.
    let mut alone: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let list = |v: &BTreeSet<String>| versions_list(v.iter().map(String::as_str));
    for (name, (now, _)) in &b {
        match a.get(name) {
            None => c.added.push(name.clone()),
            Some((was, _)) if was != now => c.updated.push((name.clone(), list(was), list(now))),
            Some(_) => {}
        }
    }
    c.removed = a.keys().filter(|n| !b.contains_key(*n)).cloned().collect();
    if !channels {
        let said = c.added.iter().chain(&c.removed);
        let mut skip: BTreeSet<String> = said.cloned().collect();
        skip.extend(c.updated.iter().map(|(n, _, _)| n.clone()));
        for t in [old, new] {
            skip.insert(package(snap.display_name(t)).0);
        }
        let (under, rebuilt, bytes, _) =
            changes_between(snap, names, old_closure, new_closure, &skip);
        let (shared, packages, brought) = fold(under, &skip);
        for (name, all) in brought {
            alone
                .entry(name)
                .or_default()
                .extend(all.into_iter().map(|u| u.name));
        }
        for v in &packages {
            let all = v.all.iter().map(|u| u.name.clone());
            alone.entry(v.name.clone()).or_default().extend(all);
        }
        c.updated.extend(
            packages
                .into_iter()
                .map(|v| (v.name.clone(), v.was(), v.now())),
        );
        c.under = shared;
        (c.rebuilt, c.rebuilt_bytes) = (rebuilt.len(), bytes);
    }
    let (was, now) = (&old_closure.set, &new_closure.set);
    c.gone_paths = (was.iter().zip(now))
        .map(|(a, b)| (a & !b).count_ones() as usize)
        .sum();
    // What came, by package: by number, then each named once.
    let mut came = vec![0u64; names.names.len().div_ceil(64)];
    let mut sizes = vec![0u64; names.names.len()];
    for p in only(now, was) {
        let n = names.name[p as usize];
        came[n as usize / 64] |= 1 << (n % 64);
        sizes[n as usize] += snap.nar_size[p as usize];
        c.new_paths += 1;
        c.new_bytes += snap.nar_size[p as usize];
    }
    let took: BTreeMap<&str, u64> = ones(came.into_iter())
        .map(|n| (names.names[n as usize].as_str(), sizes[n as usize]))
        .collect();
    let own = |n: &str| took.get(n).copied().unwrap_or(0);
    let mut by: Vec<(String, u64)> = Vec::with_capacity(took.len());
    // Both in their names' order: read side by side.
    let mut rest = alone.iter().peekable();
    for (name, size) in &took {
        while rest.next_if(|(n, _)| n.as_str() < *name).is_some() {}
        let mine = rest
            .next_if(|(n, _)| n.as_str() == *name)
            .map(|(_, all)| all);
        let brings: u64 = mine.map_or(0, |all| {
            let all: BTreeSet<&String> = all.iter().filter(|n| n.as_str() != *name).collect();
            all.into_iter().map(|n| own(n)).sum()
        });
        by.push((name.to_string(), size + brings));
    }
    for (name, all) in &alone {
        if !took.contains_key(name.as_str()) {
            let all: BTreeSet<&String> = all.iter().collect();
            let brings: u64 = all.into_iter().map(|n| own(n)).sum();
            if brings > 0 {
                by.push((name.clone(), brings));
            }
        }
    }
    // Mostly in order already: built at once, not a name at a time.
    c.new_by = by.into_iter().collect();
    c
}

/// The store paths in set `a` and not in `b` (one bit a path).
fn only<'a>(a: &'a [u64], b: &'a [u64]) -> impl Iterator<Item = u32> + 'a {
    ones(a.iter().zip(b).map(|(x, y)| x & !y))
}

/// The numbers whose bits are set, in order.
fn ones(words: impl Iterator<Item = u64>) -> impl Iterator<Item = u32> {
    words.enumerate().flat_map(|(i, mut w)| {
        std::iter::from_fn(move || {
            (w != 0).then(|| {
                let bit = w.trailing_zeros();
                w &= w - 1;
                (i * 64) as u32 + bit
            })
        })
    })
}

/// Whether bit `i` of a set is set.
fn has(set: &[u64], i: u32) -> bool {
    set[i as usize / 64] >> (i % 64) & 1 == 1
}

/// Each path's package and version (`package`), worked out once per
/// reading, each name and version kept once and known by a number: two
/// generations are compared by numbers, not strings. And each package's
/// paths, so a change names only what differs: generations next to each
/// other share almost all their paths.
pub struct PackageNames {
    /// By path: its package and its version, by number.
    name: Vec<u32>,
    version: Vec<u32>,
    /// By path, a bit: it's a manual (`manual`).
    manual: Vec<u64>,
    /// Numbered in order: a lower number, a name sorted first.
    names: Vec<String>,
    versions: Vec<String>,
    /// Each package's number, by its name.
    numbers: std::collections::HashMap<String, u32>,
    /// By package, its paths in order: `paths[at[n]..at[n + 1]]`.
    at: Vec<u32>,
    paths: Vec<u32>,
    /// By package: "ghostty terminfo" for "ghostty", and back, when
    /// there is one (`NONE` when not). A manual can be named either.
    terminfo: Vec<u32>,
    of_terminfo: Vec<u32>,
}

impl PackageNames {
    pub fn new(snap: &Snapshot) -> Self {
        Self::among(snap, 0..snap.len() as u32)
    }

    /// Only `paths` named, each once however often it comes: what two
    /// closures need. Naming the whole store takes 13 ms of `compare`'s
    /// 106 on a store of 43,852 paths, for two closures of a few
    /// thousand. Asking about any other path is a bug.
    pub fn among(snap: &Snapshot, paths: impl Iterator<Item = u32>) -> Self {
        use crate::graph::NONE;
        use std::collections::HashMap;
        let n = snap.len();
        let mut known: [HashMap<String, u32>; 2] = Default::default();
        let mut lists: [Vec<String>; 2] = Default::default();
        let mut number = |k: usize, s: String| -> u32 {
            if let Some(&i) = known[k].get(&s) {
                return i;
            }
            let i = lists[k].len() as u32;
            lists[k].push(s.clone());
            known[k].insert(s, i);
            i
        };
        let (mut name, mut version) = (vec![NONE; n], vec![NONE; n]);
        let mut manuals = vec![0u64; n.div_ceil(64)];
        for p in paths {
            if name[p as usize] != NONE {
                continue;
            }
            let display = snap.display_name(p);
            let (pn, pv) = package(display);
            name[p as usize] = number(0, pn);
            version[p as usize] = number(1, pv);
            if manual(display) {
                manuals[p as usize / 64] |= 1 << (p % 64);
            }
        }
        // Numbered again in their names' order.
        let [mut names, versions] = lists;
        let count = names.len();
        let mut order: Vec<u32> = (0..count as u32).collect();
        order.sort_unstable_by(|&x, &y| names[x as usize].cmp(&names[y as usize]));
        let mut renumber = vec![0; count];
        for (r, &i) in order.iter().enumerate() {
            renumber[i as usize] = r as u32;
        }
        name.iter_mut()
            .filter(|n| **n != NONE)
            .for_each(|n| *n = renumber[*n as usize]);
        let mut numbers = std::mem::take(&mut known[0]);
        numbers
            .values_mut()
            .for_each(|n| *n = renumber[*n as usize]);
        names = order
            .iter()
            .map(|&i| std::mem::take(&mut names[i as usize]))
            .collect();
        let mut at = vec![0u32; count + 1];
        for &i in name.iter().filter(|&&i| i != NONE) {
            at[i as usize + 1] += 1;
        }
        for i in 0..count {
            at[i + 1] += at[i];
        }
        let mut next = at.clone();
        let mut paths = vec![0; at[count] as usize];
        for (p, &i) in name.iter().enumerate().filter(|(_, i)| **i != NONE) {
            paths[next[i as usize] as usize] = p as u32;
            next[i as usize] += 1;
        }
        let (mut terminfo, mut of_terminfo) = (vec![NONE; count], vec![NONE; count]);
        for (i, s) in names.iter().enumerate() {
            if let Some(&t) = numbers.get(&format!("{s} terminfo")) {
                terminfo[i] = t;
                of_terminfo[t as usize] = i as u32;
            }
        }
        PackageNames {
            name,
            version,
            manual: manuals,
            names,
            versions,
            numbers,
            at,
            paths,
            terminfo,
            of_terminfo,
        }
    }

    pub fn of(&self, p: u32) -> (&str, &str) {
        let p = p as usize;
        let (n, v) = (self.name[p] as usize, self.version[p] as usize);
        (&self.names[n], &self.versions[v])
    }

    /// The paths of package `n`, in order.
    fn paths_of(&self, n: u32) -> &[u32] {
        let n = n as usize;
        &self.paths[self.at[n] as usize..self.at[n + 1] as usize]
    }

    fn is_manual(&self, p: u32) -> bool {
        has(&self.manual, p)
    }

    /// Path `p`'s package, among packages `with` (other than by a
    /// manual): `package_with`.
    fn in_side(&self, with: &[u64], p: u32) -> u32 {
        let n = self.name[p as usize];
        let t = self.terminfo[n as usize];
        match self.is_manual(p) && !has(with, n) && t != crate::graph::NONE && has(with, t) {
            true => t,
            false => n,
        }
    }

    /// Package `n`'s paths on a side (`set`, its packages `with`), in
    /// order, into `v`: those named it there, a terminal description's
    /// manual among them.
    fn entry(&self, v: &mut Vec<u32>, set: &[u64], with: &[u64], n: u32) {
        let mine = |&&p: &&u32| has(set, p) && self.in_side(with, p) == n;
        v.clear();
        v.extend(self.paths_of(n).iter().filter(mine));
        let of = self.of_terminfo[n as usize];
        if of != crate::graph::NONE {
            let all = self.paths_of(of).iter().filter(mine);
            v.extend(all.filter(|&&p| self.is_manual(p)));
            v.sort_unstable();
        }
    }

    /// The versions of `paths`, by number, into `v`: each once, but none.
    fn versions(&self, v: &mut Vec<u32>, paths: &[u32]) {
        v.clear();
        v.extend(paths.iter().map(|&p| self.version[p as usize]));
        v.retain(|&n| !self.versions[n as usize].is_empty());
        v.sort_unstable();
        v.dedup();
    }
}

/// Everything a store path needs, walked once: a generation's closure is
/// in the change to it and the one from it, so `history` keeps it for the
/// next. So too which packages it has (`named`), and which package alone
/// needs each path asked about (`owners`), worked out the first time a
/// change asks.
pub struct Closure {
    pub target: u32,
    pub paths: Vec<u32>,
    /// Its paths, a bit each: two closures differ where their bits do.
    set: Vec<u64>,
    named: std::cell::OnceCell<Side>,
    owners: std::cell::OnceCell<std::cell::RefCell<Owners>>,
}

/// The packages a closure has, other than by a manual, a bit each by
/// number: what `package_with` asks of a manual.
type Side = Vec<u64>;

impl Closure {
    pub fn new(snap: &Snapshot, marks: &mut Marks, target: u32) -> Self {
        let mut paths = Vec::new();
        let mut set = vec![0u64; snap.len().div_ceil(64)];
        marks.reach(&snap.refs, &[target], |v| {
            paths.push(v);
            set[v as usize / 64] |= 1 << (v % 64);
        });
        Closure {
            target,
            paths,
            set,
            named: Default::default(),
            owners: Default::default(),
        }
    }

    /// Which packages it has, other than by a manual.
    fn named(&self, names: &PackageNames) -> &Side {
        self.named.get_or_init(|| {
            let mut with = vec![0u64; names.names.len().div_ceil(64)];
            for &p in self.paths.iter().filter(|&&p| !names.is_manual(p)) {
                let n = names.name[p as usize];
                with[n as usize / 64] |= 1 << (n % 64);
            }
            with
        })
    }

    /// The package alone needing path `p`, if one does.
    fn owner(&self, snap: &Snapshot, p: u32) -> Option<u32> {
        let owners = self.owners.get_or_init(|| {
            let mut tops = package_paths(snap, self.target);
            tops.sort_unstable();
            std::cell::RefCell::new(Owners {
                tops,
                known: Default::default(),
                all: None,
            })
        });
        let o = owners.borrow_mut().of(snap, self, p);
        (o != crate::graph::NONE).then_some(o)
    }
}

/// Which package alone needs each path of a closure, as asked: the one of
/// its packages that every way to the path goes through. Nix's
/// references never loop (but for a path's own), so a path's is what all
/// that refer to it say: the same package, or one of them is it. Only
/// what refers to the paths asked about is looked at, never the whole
/// closure, unless it loops: then `owners`, for all of it.
struct Owners {
    /// Its packages, in order.
    tops: Vec<u32>,
    /// By path: its owner (`NONE`: none), or `BUSY` while working it out.
    known: std::collections::HashMap<u32, u32, std::hash::BuildHasherDefault<Mix>>,
    all: Option<Vec<u32>>,
}

/// A hash of a path's number, cheaper than the standard one, which
/// guards against what a store's numbers can't do.
#[derive(Default)]
struct Mix(u64);

impl std::hash::Hasher for Mix {
    fn finish(&self) -> u64 {
        self.0
    }

    fn write(&mut self, bytes: &[u8]) {
        bytes.iter().for_each(|&b| self.write_u32(b.into()));
    }

    fn write_u32(&mut self, n: u32) {
        let h = (self.0 ^ u64::from(n)).wrapping_mul(0x9e37_79b9_7f4a_7c15);
        self.0 = h ^ (h >> 32);
    }
}

impl Owners {
    fn of(&mut self, snap: &Snapshot, c: &Closure, p: u32) -> u32 {
        if let Some(all) = &self.all {
            return all[p as usize];
        }
        match self.walk(snap, c, p) {
            Some(o) => o,
            None => self.all.insert(owners(snap, c.target))[p as usize],
        }
    }

    /// `None` when it loops.
    fn walk(&mut self, snap: &Snapshot, c: &Closure, p: u32) -> Option<u32> {
        use crate::graph::NONE;
        const BUSY: u32 = NONE - 1;
        // Nothing said yet; else NONE, or the one package all say.
        const UNSAID: u32 = NONE - 2;
        let both = |acc: u32, o: u32| match acc {
            UNSAID => o,
            a if a == o => a,
            _ => NONE,
        };
        if let Some(&o) = self.known.get(&p) {
            return (o != BUSY).then_some(o);
        }
        let preds = snap.preds();
        self.known.insert(p, BUSY);
        // Each path being worked out: how many of what refers to it are
        // looked at, and what they say so far.
        let mut stack: Vec<(u32, usize, u32)> = vec![(p, 0, UNSAID)];
        while let Some(&mut (v, ref mut i, ref mut acc)) = stack.last_mut() {
            let from = preds.succ(v);
            if *acc == NONE || *i == from.len() {
                let o = match *acc {
                    UNSAID => NONE,
                    o => o,
                };
                self.known.insert(v, o);
                stack.pop();
                match stack.last_mut() {
                    Some((_, i, acc)) => {
                        *acc = both(*acc, o);
                        *i += 1;
                        continue;
                    }
                    None => return Some(o),
                }
            }
            let u = from[*i];
            if u == v || !has(&c.set, u) {
                *i += 1;
                continue;
            }
            let says = if u == c.target {
                NONE
            } else if self.tops.binary_search(&u).is_ok() {
                u
            } else {
                match self.known.get(&u) {
                    Some(&BUSY) => return None,
                    Some(&o) => o,
                    None => {
                        self.known.insert(u, BUSY);
                        stack.push((u, 0, UNSAID));
                        continue;
                    }
                }
            };
            *acc = both(*acc, says);
            *i += 1;
        }
        unreachable!("the walk ends when its first path is worked out")
    }
}

/// What differs between everything two store paths need, by package,
/// leaving out `skip`: the versions that changed, each with the one package
/// that alone needs it (`inside`), if one does. And how many packages were
/// only rebuilt, at the same version, and what their new copies take. And
/// what has no version on either side (a unit file, a wrapper, a script):
/// each that came or went, or whose size changed by more than 8 KiB, as
/// `nix store diff-closures` lists them.
///
/// Only what the two closures have is named: naming the whole store
/// costs more than the comparing.
pub fn pair_changes(
    snap: &Snapshot,
    marks: &mut Marks,
    old: u32,
    new: u32,
    skip: &BTreeSet<String>,
) -> (Vec<Under>, Vec<String>, u64, Vec<crate::update::Change>) {
    let (old, new) = (
        Closure::new(snap, marks, old),
        Closure::new(snap, marks, new),
    );
    let names = PackageNames::among(snap, old.paths.iter().chain(&new.paths).copied());
    changes_between(snap, &names, &old, &new, skip)
}

/// `pair_changes`, from closures already walked. The two are compared
/// first, and only the packages of paths on one side alone are named: a
/// package none of whose paths differ is the same on both sides, but for
/// a manual, named after a terminal description when its program isn't
/// there, so those two go together.
fn changes_between(
    snap: &Snapshot,
    names: &PackageNames,
    old_closure: &Closure,
    new_closure: &Closure,
    skip: &BTreeSet<String>,
) -> (Vec<Under>, Vec<String>, u64, Vec<crate::update::Change>) {
    use crate::graph::NONE;
    let sides = [old_closure, new_closure];
    let with = sides.map(|c| c.named(names));
    let (was, now) = (&old_closure.set, &new_closure.set);
    // The packages of what differs, and their terminal descriptions'
    // (or theirs), a bit each: by number is in their names' order.
    let mut touched = vec![0u64; names.names.len().div_ceil(64)];
    for p in only(was, now).chain(only(now, was)) {
        let n = names.name[p as usize];
        let relatives = [n, names.terminfo[n as usize], names.of_terminfo[n as usize]];
        for r in relatives.into_iter().filter(|&r| r != NONE) {
            touched[r as usize / 64] |= 1 << (r % 64);
        }
    }
    for n in skip.iter().filter_map(|s| names.numbers.get(s)) {
        touched[*n as usize / 64] &= !(1 << (n % 64));
    }
    // Several versions oldest first, as `versions_list` says them.
    let list = |v: &[u32]| match v {
        [one] => names.versions[*one as usize].clone(),
        _ => versions_list(v.iter().map(|&v| names.versions[v as usize].as_str())),
    };
    let size = |v: &[u32]| -> u64 { v.iter().map(|&p| snap.nar_size[p as usize]).sum() };
    let (mut out, mut rebuilt, mut bytes, mut bare) = (Vec::new(), Vec::new(), 0, Vec::new());
    // A package's paths on each side, none where it isn't; and its
    // versions there, by number, but none.
    let [mut x, mut y, mut was, mut now]: [Vec<u32>; 4] = Default::default();
    for n in ones(touched.into_iter()) {
        let name = names.names[n as usize].as_str();
        names.entry(&mut x, &old_closure.set, with[0], n);
        names.entry(&mut y, &new_closure.set, with[1], n);
        // The same paths: nothing changed.
        if x == y {
            continue;
        }
        names.versions(&mut was, &x);
        names.versions(&mut now, &y);
        // No version on either side: a setting (a unit file, `etc`), a
        // wrapper, a script. Listed when it came or went, or grew or shrank
        // by more than 8 KiB: what diff-closures lists.
        if was.is_empty() && now.is_empty() {
            // A size of 0 is one not known yet (what an update would build):
            // listed, as it may well have moved.
            let known = size(&x) > 0 && size(&y) > 0;
            let moved = !known || size(&y).abs_diff(size(&x)) > 8 * 1024;
            if x.is_empty() || y.is_empty() || moved {
                let there = if y.is_empty() { &x } else { &y };
                bare.push(crate::update::Change {
                    name: name.to_string(),
                    old: (!x.is_empty()).then(String::new),
                    new: (!y.is_empty()).then(String::new),
                    yours: None,
                    origin: None,
                    dependency: true,
                    inside: None,
                    path: there.first().map(|&p| snap.full_path(p)),
                    brought: vec![],
                    bytes: Some(size(there)),
                    via: None,
                    was_there: false,
                    bytes_before: None,
                    bytes_after: None,
                });
            }
            continue;
        }
        if was == now {
            rebuilt.push(name.to_string());
            bytes += (y.iter())
                .filter(|p| x.binary_search(p).is_err())
                .map(|&p| snap.nar_size[p as usize])
                .sum::<u64>();
            continue;
        }
        // Where it is now, else where it was.
        let (side, there) = if y.is_empty() { (0, &x) } else { (1, &y) };
        let path = there.first().copied();
        let inside = path.and_then(|p| sides[side].owner(snap, p));
        out.push(Under {
            name: name.to_string(),
            old: list(&was),
            new: list(&now),
            inside: inside.map(|p| names.of(p).0.to_string()),
            path,
        });
    }
    (out, rebuilt, bytes, bare)
}

/// What several need; each package's own row (name, was, now, and all it
/// stands for); and what only one already said needs.
pub type Folded = (Vec<Under>, Vec<Via>, BTreeMap<String, Vec<Under>>);

/// A package whose own version stayed, but that something inside it alone
/// changed: man-db, via groff 1.23.0 → 1.24.2.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Via {
    pub name: String,
    /// What inside it changed, and its versions: "" where it isn't there.
    pub via: String,
    pub old: String,
    pub new: String,
    /// How many more inside it changed otherwise.
    pub more: usize,
    pub all: Vec<Under>,
}

impl Via {
    /// "via groff 1.23.0", "via groff, new"
    pub fn was(&self) -> String {
        match self.old.is_empty() {
            true => format!("via {}, new", self.via),
            false => format!("via {} {}", self.via, self.old),
        }
    }

    /// "1.24.2", "gone", "1.24.2, and 2 more"
    pub fn now(&self) -> String {
        let now = match self.new.is_empty() {
            true => "gone".to_string(),
            false => self.new.clone(),
        };
        match self.more {
            0 => now,
            n => format!("{now}, and {n} more"),
        }
    }
}

/// What only one package needs goes with it, on its row, by its own name:
/// `chromium-libsecret` "chromium 158.0 → 159.0", `nautilus`
/// "libcloudproviders 0.4.1 → 0.4.2". Never as that package's version: it
/// isn't. One whose own version changed (`said`) has its row already: what
/// only it needs is kept for it (`brought`), never dropped. What several
/// need is left as it is.
pub fn fold(under: Vec<Under>, said: &BTreeSet<String>) -> Folded {
    let mut shared = Vec::new();
    let mut brought: BTreeMap<String, Vec<Under>> = BTreeMap::new();
    let mut inner: BTreeMap<String, Vec<Under>> = BTreeMap::new();
    for u in under {
        match u.inside.clone() {
            Some(t) if said.contains(&t) => brought.entry(t).or_default().push(u),
            Some(t) => inner.entry(t).or_default().push(u),
            None => shared.push(u),
        }
    }
    let packages = inner.into_iter().map(|(t, mut all)| {
        // The one whose name is most like the package's first: chromium,
        // then chromium-unwrapped, for chromium-libsecret.
        all.sort_by_key(|u| (!t.starts_with(&u.name), u.name.len()));
        let u = &all[0];
        let more = all
            .iter()
            .filter(|o| (&o.old, &o.new) != (&u.old, &u.new))
            .count();
        Via {
            via: u.name.clone(),
            old: u.old.clone(),
            new: u.new.clone(),
            more,
            name: t,
            all,
        }
    });
    (shared, packages.collect(), brought)
}

/// Every path of the package `name` in what `target` needs: its own, and
/// what only it needs.
pub fn parts(snap: &Snapshot, target: u32, name: &str) -> Vec<u32> {
    let tops: BTreeSet<u32> = package_paths(snap, target)
        .into_iter()
        .filter(|&p| package(snap.display_name(p)).0 == name)
        .collect();
    let owners = owners(snap, target);
    let mut out: Vec<u32> = tops.iter().copied().collect();
    out.extend((0..snap.len() as u32).filter(|&p| tops.contains(&owners[p as usize])));
    out
}

/// Of everything `target` needs, by path: the one of its packages that
/// alone needs it, when only one does (`NONE` when none does). Nix's
/// references say so exactly: that package dominates it.
fn owners(snap: &Snapshot, target: u32) -> Vec<u32> {
    use crate::graph::{NONE, dominators_from};
    let n = snap.len();
    let mut top = vec![false; n];
    for p in package_paths(snap, target) {
        top[p as usize] = true;
    }
    let d = dominators_from(&snap.refs, snap.preds(), &[target]);
    // A path's dominator comes before it, its owner worked out already:
    // the dominator itself, if it's a package, or else the dominator's.
    let mut owner = vec![NONE; n];
    for &v in d.rpo.iter().skip(1) {
        let at = d.idom[v as usize];
        if at == NONE || at as usize >= n || at == target {
            continue;
        }
        owner[v as usize] = match top[at as usize] {
            true => at,
            false => owner[at as usize],
        };
    }
    owner
}

/// What else changed from one system to the next: its kernel and people's
/// own packages, which NixOS keeps apart; and with the same packages, its
/// services and files in /etc, which take longer to read.
fn settings(l: &Loaded, c: &mut Change, old: u32, new: u32) {
    let same_packages = !c.packages_changed();
    let p = match same_packages {
        true => crate::compare::systems(l, old, new),
        false => crate::compare::kernels_and_people(l, old, new),
    };
    add_settings(c, p, same_packages);
}

/// Adds what `settings` found to what the system's packages say.
fn add_settings(c: &mut Change, p: crate::update::Preview, with_pieces: bool) {
    let said: BTreeSet<String> = (c.added.iter().chain(&c.removed).cloned())
        .chain(c.updated.iter().map(|(n, _, _)| n.clone()))
        .collect();
    for p in p.changes.into_iter().filter(|p| !said.contains(&p.name)) {
        match (p.old, p.new) {
            (Some(old), Some(new)) => c.updated.push((p.name, old, new)),
            (None, _) => c.added.push(p.name),
            (_, None) => c.removed.push(p.name),
        }
    }
    if let Some((old, new)) = p.kernel {
        c.updated.push(("kernel".into(), old, new));
        if let Some(&b) = c.new_by.get("linux") {
            c.new_by.insert("kernel".into(), b);
        }
        // Said already, by its usual name.
        c.under.retain(|u| u.name != "linux");
    }
    let said: BTreeSet<String> = c.updated.iter().map(|(n, _, _)| n.clone()).collect();
    c.under.retain(|u| !said.contains(&u.name));
    if with_pieces {
        c.pieces = p.rebuild.map(|r| r.pieces).unwrap_or_default();
        c.pieces_read = true;
    }
}

/// Whether a generation is the system booted, or the one running
/// (`/run/booted-system`, `/run/current-system`): itself, or one of its
/// specialisations, which it holds as systems of their own.
pub fn is_system(l: &Loaded, holder: usize, kind: &RootKind) -> bool {
    let h = &l.analysis.holders[holder];
    let s = &l.snapshot;
    l.roots.iter().filter(|r| r.kind == *kind).any(|r| {
        let Some(t) = s.lookup(&r.target) else {
            return false;
        };
        t == h.target
            || (s.display_name(t).starts_with("nixos-system-")
                && s.refs.succ(h.target).contains(&t))
    })
}

/// Where a system generation stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Standing {
    /// Running, and the one the system profile points to.
    Current,
    /// Running, while the profile points to another: until the next restart.
    Running,
    /// The one the profile points to, while another runs: NixOS starts it at
    /// the next restart (after `nixos-rebuild boot`, or `nixos-rebuild
    /// test` of something else).
    StartsNext,
    /// Neither.
    Other,
}

pub fn standing(l: &Loaded, holder: usize) -> Standing {
    let running = is_system(l, holder, &RootKind::CurrentSystem);
    let pointed_to = |r: &usize| {
        matches!(l.roots[*r].kind, RootKind::SystemGeneration { .. }) && l.roots[*r].current
    };
    // No profile link said which it points to: take the running one, as
    // `history` does.
    let pointed = match (0..l.roots.len()).any(|r| pointed_to(&r)) {
        true => l.analysis.holders[holder].roots.iter().any(pointed_to),
        false => running,
    };
    let something_runs = l.roots.iter().any(|r| r.kind == RootKind::CurrentSystem);
    match (pointed, running) {
        (true, false) if l.system.nixos && something_runs => Standing::StartsNext,
        (true, _) => Standing::Current,
        (false, true) => Standing::Running,
        (false, false) => Standing::Other,
    }
}

/// Every profile's history: the system first, then yours, then others.
pub fn history(l: &Loaded) -> Vec<Profile> {
    listed(l, true)
}

/// The same, without what each generation changed: which generations
/// there are, for what needs only that (`compare`), as that's the slow
/// part.
pub fn generations(l: &Loaded) -> Vec<Profile> {
    listed(l, false)
}

fn listed(l: &Loaded, changes: bool) -> Vec<Profile> {
    let mut sets: Vec<(u8, Profile)> = Vec::new();
    for (holder, h) in l.analysis.holders.iter().enumerate() {
        for &r in &h.roots {
            let root = &l.roots[r];
            let Some((name, number)) = generation_of(&root.kind) else {
                continue;
            };
            let path = crate::roots::profile_of(&root.link).unwrap_or(&root.link);
            let rank = match &root.kind {
                RootKind::SystemGeneration { .. } => 0,
                RootKind::ProfileGeneration { profile, .. } if profile.starts_with("your ") => 1,
                RootKind::HomeManagerGeneration { .. } => 2,
                RootKind::ProfileGeneration { .. } => 3,
                _ => 4,
            };
            let created = std::fs::symlink_metadata(&root.link)
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_secs());
            let g = Generation {
                number,
                holder,
                root: r,
                created,
                current: root.current,
                booted: is_system(l, holder, &RootKind::BootedSystem),
                running: is_system(l, holder, &RootKind::CurrentSystem),
                starts_next: rank == 0 && standing(l, holder) == Standing::StartsNext,
                same_as: None,
                change: None,
                home_manager: holds_home_manager(&l.snapshot, l.analysis.holders[holder].target),
            };
            match sets.iter_mut().find(|(_, p)| p.path == path) {
                Some((_, p)) => p.generations.push(g),
                None => sets.push((
                    rank,
                    Profile {
                        name,
                        path: path.to_string(),
                        generations: vec![g],
                    },
                )),
            }
        }
    }
    sets.sort_by(|a, b| (a.0, &a.1.name, &a.1.path).cmp(&(b.0, &b.1.name, &b.1.path)));
    // Nix has moved where profiles live, and left some behind: two can be
    // "your profile".
    let names: Vec<String> = sets.iter().map(|(_, p)| p.name.clone()).collect();
    for (_, p) in &mut sets {
        if names.iter().filter(|n| **n == p.name).count() > 1 {
            p.name = format!("{} ({})", p.name, crate::roots::tilde(&p.path, &l.ctx));
        }
    }
    for (rank, p) in &mut sets {
        let gens = &mut p.generations;
        gens.sort_by_key(|g| std::cmp::Reverse(g.number));
        gens.dedup_by_key(|g| g.number);
        // No profile link said which is current: `/run/current-system` can.
        if *rank == 0 && !gens.iter().any(|g| g.current) {
            let running = |g: &&mut Generation| {
                let h = &l.analysis.holders[g.holder];
                h.roots
                    .iter()
                    .any(|&r| l.roots[r].kind == RootKind::CurrentSystem)
            };
            if let Some(g) = gens.iter_mut().find(running) {
                g.current = true;
            }
        }
        let target = |g: &Generation| l.analysis.holders[g.holder].target;
        for i in 0..gens.len() {
            let me = target(&gens[i]);
            gens[i].same_as = gens[i + 1..]
                .iter()
                .find(|g| target(g) == me)
                .map(|g| g.number);
        }
    }
    if changes {
        changed(l, &mut sets);
    }
    sets.into_iter().map(|(_, p)| p).collect()
}

/// The most threads history works on at once: the app's other work before
/// its first frame runs beside it.
pub const THREADS: usize = 4;

/// How many threads history uses: one for 8 changes or more, no more than
/// the machine has, and `THREADS` at most.
fn threads(cpus: usize, changes: usize) -> usize {
    cpus.min(THREADS).min(changes.div_ceil(8)).max(1)
}

/// Lets glibc keep as many memory pools as history has threads (the main
/// thread's among them, idle while history works). Threads that share a
/// pool wait on one another for memory: on one pool, history's four
/// threads are slower than one thread (185 ms against 146 at 100,000
/// paths). glibc's own limit, 8 pools a core, would keep more of what's
/// freed, for no more speed. Call it before any other thread starts, so
/// every pool keeps to it. Says how many pools it set; `None` where the
/// allocator isn't glibc's and has no such setting.
pub fn memory_pools() -> Option<usize> {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    {
        // SAFETY: sets a number; pools made after it keep to it.
        unsafe { libc::mallopt(libc::M_ARENA_MAX, THREADS as i32) };
        Some(THREADS)
    }
    #[cfg(not(all(target_os = "linux", target_env = "gnu")))]
    None
}

/// One generation's change to work out: from the one before it.
struct Step {
    /// Which profile, and which of its generations.
    set: usize,
    at: usize,
    old: u32,
    new: u32,
    channels: bool,
    system: bool,
}

/// What each generation changed from the one before. Each change is
/// apart from the others, so a few threads take a run of generations
/// each: the closure walked for one change's old side is the next one's
/// new side, in the same run.
fn changed(l: &Loaded, sets: &mut [(u8, Profile)]) {
    let target = |g: &Generation| l.analysis.holders[g.holder].target;
    let mut steps = Vec::new();
    for (set, (rank, p)) in sets.iter().enumerate() {
        for (at, two) in p.generations.windows(2).enumerate() {
            steps.push(Step {
                set,
                at,
                old: target(&two[1]),
                new: target(&two[0]),
                channels: is_channels(&l.roots[two[0].root].kind),
                system: *rank == 0,
            });
        }
    }
    if steps.is_empty() {
        return;
    }
    let names = PackageNames::new(&l.snapshot);
    let cpus = std::thread::available_parallelism().map_or(1, |n| n.get());
    let threads = threads(cpus, steps.len());
    let run = steps.len().div_ceil(threads);
    let changes: Vec<Change> = std::thread::scope(|s| {
        let each = steps
            .chunks(run)
            .map(|run| s.spawn(|| run_of(l, &names, run)));
        let all: Vec<_> = each.collect();
        all.into_iter()
            .flat_map(|t| t.join().expect("a history thread"))
            .map(kept_here)
            .collect()
    });
    for (step, c) in steps.iter().zip(changes) {
        sets[step.set].1.generations[step.at].change = Some(c);
    }
}

/// A worker's change, copied into the memory of the thread that keeps it,
/// so the workers' pools hold nothing once they finish. A pool that still
/// holds something can't give its memory back to the system, and each
/// refresh would leave more of it behind (about 5 MiB after 50 on the dev
/// VM's store).
fn kept_here(c: Change) -> Change {
    c.clone()
}

/// The changes of a run of generations, newest first.
fn run_of(l: &Loaded, names: &PackageNames, run: &[Step]) -> Vec<Change> {
    let mut marks = Marks::new(l.snapshot.len());
    let mut kept: Option<Closure> = None;
    let mut out = Vec::with_capacity(run.len());
    for step in run {
        let mut walk = |t| Closure::new(&l.snapshot, &mut marks, t);
        let now = (kept.take())
            .filter(|c| c.target == step.new)
            .unwrap_or_else(|| walk(step.new));
        let then = (step.old != step.new).then(|| walk(step.old));
        let old = then.as_ref().unwrap_or(&now);
        let mut c = change_of(&l.snapshot, names, old, &now, step.channels);
        if step.system && step.old != step.new {
            settings(l, &mut c, step.old, step.new);
        }
        // Kept for every generation while the app is open: what it lists.
        c.keep_listed_only();
        out.push(c);
        kept = Some(then.unwrap_or(now));
    }
    out
}

/// What is installed in one place now.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Installed {
    /// "your profile", "the system", "bob's profile".
    pub name: String,
    /// The store path its current generation is.
    pub target: u32,
    /// Another user's home hides which generation is current: this is the
    /// newest one.
    pub newest: bool,
}

/// The profile `nix profile list` must be told about to list what is
/// installed: `None` when you have your own, which it lists unless told;
/// else the first other profile in use, by its path (a Mac's root profile,
/// before you install anything).
pub fn profile_to_list(l: &Loaded) -> Option<String> {
    let mut others = Vec::new();
    for r in l.roots.iter().filter(|r| r.current) {
        if let RootKind::ProfileGeneration { profile, .. } = &r.kind {
            if profile == "your profile" {
                return None;
            }
            others.extend(crate::roots::profile_of(&r.link));
        }
    }
    others.into_iter().min().map(String::from)
}

/// What is in use now: your profile first, then the system, then the rest.
pub fn history_current(l: &Loaded) -> Vec<Installed> {
    let mut v: Vec<(u8, Installed)> = Vec::new();
    // Per profile, what's current, or else the newest: (number, target, link).
    type Found<'a> = (u8, Option<u32>, (u32, u32, &'a str));
    let mut profiles: BTreeMap<(String, &str), Found> = BTreeMap::new();
    for h in &l.analysis.holders {
        for &r in &h.roots {
            let root = &l.roots[r];
            let rank = match &root.kind {
                RootKind::CurrentSystem => {
                    let name = "the system".to_string();
                    let (target, newest) = (h.target, false);
                    v.push((
                        1,
                        Installed {
                            name,
                            target,
                            newest,
                        },
                    ));
                    continue;
                }
                RootKind::HomeManagerGeneration { .. } => 2,
                RootKind::ProfileGeneration { profile, .. } if profile.starts_with("your ") => 0,
                RootKind::ProfileGeneration { .. } => 3,
                _ => continue,
            };
            let Some((name, number)) = generation_of(&root.kind) else {
                continue;
            };
            let this = (number, h.target, root.link.as_str());
            let path = crate::roots::profile_of(&root.link).unwrap_or(&root.link);
            let e = profiles.entry((name, path)).or_insert((rank, None, this));
            if root.current {
                e.1 = Some(h.target);
            }
            if number > e.2.0 {
                e.2 = this;
            }
        }
    }
    for ((name, _), (rank, current, (_, newest, link))) in profiles {
        let (target, guess) = match current {
            Some(t) => (t, false),
            None if crate::roots::private(link) => (newest, true),
            // Readable, and no generation is in use.
            None => continue,
        };
        v.push((
            rank,
            Installed {
                name,
                target,
                newest: guess,
            },
        ));
    }
    v.sort();
    v.dedup();
    v.into_iter().map(|(_, i)| i).collect()
}

#[cfg(test)]
mod tests {
    /// `history` walks each generation once and keeps it for the change
    /// from it: what it says is what each change worked out alone says.
    #[test]
    fn history_reuses_a_walk_without_changing_a_change() {
        use crate::fixture::*;
        let mut pairs = 0;
        for l in [
            loaded(),
            with_old_generation(),
            with_twins(),
            with_two_profiles(),
        ]
        .into_iter()
        .chain([with_shared_generations(), with_a_profile_of_its_own()])
        {
            let names = PackageNames::new(&l.snapshot);
            for p in history(&l) {
                for (now, before) in p.generations.iter().zip(&p.generations[1..]) {
                    let target = |g: &Generation| l.analysis.holders[g.holder].target;
                    let channels = is_channels(&l.roots[now.root].kind);
                    let marks = &mut Marks::new(l.snapshot.len());
                    let (old, new) = (target(before), target(now));
                    let alone = change(&l.snapshot, marks, &names, old, new, channels);
                    let got = now.change.as_ref().unwrap();
                    let counts = |c: &Change| {
                        let paths = (c.gone_paths, c.new_paths, c.new_bytes);
                        (paths, c.rebuilt, c.rebuilt_bytes)
                    };
                    assert_eq!(counts(got), counts(&alone), "{} {}", p.name, now.number);
                    pairs += 1;
                }
            }
        }
        assert!(pairs >= 3, "{pairs}");
    }

    #[test]
    fn deleted_generations_read_as_ranges() {
        let l = crate::fixture::with_old_generation();
        let mut p = history(&l).into_iter().next().unwrap();
        let one = p.generations[0].clone();
        let at = |n: u32| Generation {
            number: n,
            ..one.clone()
        };
        p.generations = [127, 125, 124, 123, 4, 1].map(at).to_vec();
        let d = p.deleted();
        assert_eq!(
            d,
            [
                Deleted { from: 2, to: 3 },
                Deleted { from: 5, to: 122 },
                Deleted { from: 126, to: 126 },
            ]
        );
        assert_eq!(deleted_words(&d).unwrap(), "2–3, 5–122, 126 deleted");
        assert_eq!(
            p.deleted_before(&at(127)).unwrap(),
            "126 deleted between 125 and 127"
        );
        assert_eq!(p.deleted_before(&at(124)), None);
        p.generations = [127, 125].map(at).to_vec();
        assert_eq!(
            p.deleted_before(&at(125)).unwrap(),
            "1–124 deleted before it"
        );
        p.generations = [3, 2, 1].map(at).to_vec();
        assert_eq!(deleted_words(&p.deleted()), None);
    }

    use super::*;
    use crate::roots::{Context, classify};
    use crate::store::RawPath;

    #[test]
    fn each_history_thread_gets_a_memory_pool_of_its_own() {
        // As many threads as the machine has, up to THREADS, and at least
        // one: a thread for each 8 changes.
        assert_eq!(threads(64, 1000), THREADS);
        assert_eq!(threads(2, 1000), 2);
        assert_eq!(threads(64, 9), 2);
        assert_eq!(threads(64, 0), 1);
        // Never more threads than pools: threads sharing one wait on it.
        if let Some(pools) = memory_pools() {
            assert!(pools >= threads(usize::MAX, usize::MAX), "{pools} pools");
        }
    }

    /// A store path's base name: its hash is `c` over and over.
    fn name(c: char, n: &str) -> String {
        format!("{}-{n}", c.to_string().repeat(32))
    }

    /// A path of 100 bytes, and what it refers to.
    fn raw(c: char, n: &str, refs: &[(char, &str)]) -> RawPath {
        RawPath {
            came_from: Default::default(),
            name: name(c, n),
            nar_size: 100,
            registration_time: 0,
            deriver: None,
            references: refs.iter().map(|(c, n)| name(*c, n)).collect(),
        }
    }

    #[test]
    fn nix_profile_list_is_told_the_profile_when_you_have_none() {
        // Only root's, as on a Mac before you install anything.
        let root = "/nix/var/nix/profiles/per-user/root/profile";
        let mine = "/homes/alice/.local/state/nix/profiles/profile";
        let with = |link: &str| {
            let mut l = crate::fixture::with_root_at(&format!("{link}-1-link"));
            for r in &mut l.roots {
                r.current = r.link.starts_with(link);
            }
            l
        };
        assert_eq!(profile_to_list(&with(root)).as_deref(), Some(root));
        // Yours is the one it lists unless told.
        let mut yours = with(mine);
        for r in &mut yours.roots {
            if let RootKind::ProfileGeneration { profile, .. } = &mut r.kind {
                *profile = "your profile".into();
            }
        }
        assert_eq!(profile_to_list(&yours), None);
    }

    #[test]
    fn only_a_twin_generation_frees_nothing_alone() {
        let figure =
            |l: &Loaded, g: &Generation| (frees_alone(l, g), l.analysis.holders[g.holder].clone());
        // The one in use and the booted one have links in /run too, but
        // those aren't generations: they keep their figure.
        let l = crate::fixture::loaded();
        let h = history(&l);
        let gens = || h.iter().flat_map(|p| &p.generations);
        for g in [gens().find(|g| g.current), gens().find(|g| g.booted)] {
            let g = g.unwrap();
            let (frees, holder) = figure(&l, g);
            assert!(holder.roots.len() > 1, "{}", g.number);
            assert!(frees > 0, "{}", g.number);
            assert_eq!(frees, holder.frees_alone_bytes, "{}", g.number);
        }
        // Two generations with the same contents: deleting either frees
        // nothing.
        let l = crate::fixture::with_twins();
        let h = history(&l);
        let gens = || h.iter().flat_map(|p| &p.generations);
        let booted = gens().find(|g| g.booted).unwrap();
        let twins: Vec<_> = gens().filter(|g| g.holder == booted.holder).collect();
        assert_eq!(twins.len(), 2);
        for g in twins {
            let (frees, holder) = figure(&l, g);
            assert!(holder.frees_alone_bytes > 0, "{}", g.number);
            assert_eq!(frees, 0, "{}", g.number);
        }
    }

    #[test]
    fn a_generation_a_result_link_also_keeps_frees_nothing_alone() {
        let l = crate::fixture::with_old_generation_and_a_result();
        let h = history(&l);
        let g = h
            .iter()
            .flat_map(|p| &p.generations)
            .find(|g| g.number == 0)
            .unwrap();
        // The result is a root of its own: the generation's frees nothing.
        assert_eq!(l.analysis.holders[g.holder].frees_alone_bytes, 0);
        assert_eq!(frees_alone(&l, g), 0);
        // Without the link it frees what it keeps.
        let l = crate::fixture::with_old_generation();
        let h = history(&l);
        let g = h
            .iter()
            .flat_map(|p| &p.generations)
            .find(|g| g.number == 0)
            .unwrap();
        assert_eq!(
            frees_alone(&l, g),
            l.analysis.holders[g.holder].frees_alone_bytes
        );
        assert!(frees_alone(&l, g) > 0);
    }

    #[test]
    fn a_terminal_description_and_its_manual_are_not_the_terminal() {
        let l = crate::fixture::with_parts();
        let s = &l.snapshot;
        let env = (0..s.len() as u32).find(|&p| s.display_name(p) == "parts-env");
        let names: Vec<String> = packages(s, env.unwrap()).into_keys().collect();
        assert!(names.contains(&"ghostty terminfo".to_string()), "{names:?}");
        assert!(!names.contains(&"ghostty".to_string()), "{names:?}");
        // With its program there, curl's manual is curl's.
        assert!(names.contains(&"curl".to_string()), "{names:?}");
    }

    #[test]
    fn names_split_into_package_and_version() {
        for (name, want) in [
            ("jq-1.8.1-bin", ("jq", "1.8.1")),
            ("ghostty-1.3.1-terminfo", ("ghostty terminfo", "1.3.1")),
            ("kitty-terminfo", ("kitty-terminfo", "")),
            ("bash-interactive-5.3p3", ("bash-interactive", "5.3p3")),
            ("nixos-install", ("nixos-install", "")),
            ("nix-info", ("nix-info", "")),
            ("bind-9.20.23-host", ("bind", "9.20.23")),
            ("glibc-2.40-224", ("glibc", "2.40-224")),
            ("foo-1.0-rc1", ("foo", "1.0-rc1")),
            ("perl5.40.0-CGI-4.59", ("perl5.40.0-CGI", "4.59")),
            ("gcc-14.3.0-libgcc", ("gcc", "14.3.0")),
            ("curl-8.20.0-devdoc", ("curl", "8.20.0")),
            ("glibc-2.40-224-debug", ("glibc", "2.40-224")),
        ] {
            let (n, v) = package(name);
            assert_eq!((n.as_str(), v.as_str()), want);
        }
    }

    #[test]
    fn home_managers_packages_are_opened_up_in_a_profile() {
        let snap = Snapshot::from_raw(
            vec![
                // `nix profile add` beside Home Manager.
                raw(
                    'u',
                    "profile",
                    &[
                        ('h', "home-manager-path"),
                        ('r', "ripgrep-15.1"),
                        ('j', "jq-1.8"),
                    ],
                ),
                // A script package can be named like a file.
                raw(
                    'h',
                    "home-manager-path",
                    &[('j', "jq-1.8"), ('b', "backup.sh")],
                ),
                // A Home Manager generation: only what's in its environment.
                raw(
                    'g',
                    "home-manager-generation",
                    &[('h', "home-manager-path"), ('f', "home-manager-files")],
                ),
                raw('f', "home-manager-files", &[]),
                raw('r', "ripgrep-15.1", &[]),
                raw('j', "jq-1.8", &[]),
                raw('b', "backup.sh", &[]),
            ],
            &[],
        );
        let id = |c: char, n: &str| snap.lookup(&name(c, n)).unwrap();
        let names = |t: u32| packages(&snap, t).into_keys().collect::<Vec<_>>();
        assert_eq!(names(id('u', "profile")), ["backup.sh", "jq", "ripgrep"]);
        assert_eq!(
            names(id('g', "home-manager-generation")),
            ["backup.sh", "jq"]
        );
        assert_eq!(environment(&snap, id('u', "profile")), None);
        assert!(holds_home_manager(&snap, id('u', "profile")));
        assert!(!holds_home_manager(
            &snap,
            id('g', "home-manager-generation")
        ));
    }

    #[test]
    fn versions_are_in_nixs_order() {
        use std::cmp::Ordering::*;
        for (a, b) in [
            ("3.9.1", "3.12.8"),
            ("9.2", "10.1"),
            ("1.0pre1", "1.0"),
            ("1.0", "1.0.1"),
            ("2.3a", "2.3.1"),
            ("1.2", "1.10"),
            ("20240101", "100000000000000000000000"),
        ] {
            assert_eq!(compare_versions(a, b), Less, "{a} {b}");
            assert_eq!(compare_versions(b, a), Greater, "{b} {a}");
        }
        assert_eq!(compare_versions("1.02", "1.2"), Equal);
        assert_eq!(
            versions_list(["3.12.8", "", "3.9.1", "3.12.8"]),
            "3.9.1, 3.12.8"
        );
    }

    #[test]
    fn a_change_lists_several_versions_oldest_first() {
        let snap = Snapshot::from_raw(
            vec![
                raw(
                    'u',
                    "user-environment",
                    &[('a', "python3-3.12.8"), ('b', "python3-3.9.1")],
                ),
                raw(
                    'v',
                    "user-environment",
                    &[('a', "python3-3.12.8"), ('c', "python3-3.10.2")],
                ),
                raw('a', "python3-3.12.8", &[]),
                raw('b', "python3-3.9.1", &[]),
                raw('c', "python3-3.10.2", &[]),
            ],
            &[],
        );
        let id = |c: char| snap.lookup(&name(c, "user-environment")).unwrap();
        let mut marks = Marks::new(snap.len());
        let names = PackageNames::new(&snap);
        let c = change(&snap, &mut marks, &names, id('u'), id('v'), false);
        let want = (
            "python3".to_string(),
            "3.9.1, 3.12.8".to_string(),
            "3.10.2, 3.12.8".to_string(),
        );
        assert_eq!(c.updated, [want]);
    }

    #[test]
    fn a_channel_update_is_one() {
        // `nixpkgs-25.11` twice: the name says nothing of what's in it.
        let snap = Snapshot::from_raw(
            vec![
                raw('u', "user-environment", &[('a', "nixpkgs-25.11")]),
                raw('v', "user-environment", &[('b', "nixpkgs-25.11")]),
                raw('a', "nixpkgs-25.11", &[]),
                raw('b', "nixpkgs-25.11", &[]),
            ],
            &[],
        );
        let id = |c: char| snap.lookup(&name(c, "user-environment")).unwrap();
        let mut marks = Marks::new(snap.len());
        let c = change(
            &snap,
            &mut marks,
            &PackageNames::new(&snap),
            id('u'),
            id('v'),
            true,
        );
        let want = (
            "nixpkgs".into(),
            "25.11 (aaaaaaaa)".into(),
            "25.11 (bbbbbbbb)".into(),
        );
        assert_eq!(c.updated, [want]);
        // Not channels: the same version is no change.
        assert!(
            !change(
                &snap,
                &mut marks,
                &PackageNames::new(&snap),
                id('u'),
                id('v'),
                false
            )
            .packages_changed()
        );
        // What a channel says it was made from.
        let dir = std::env::temp_dir().join(format!("trek-channel-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("nixpkgs")).unwrap();
        std::fs::write(dir.join("nixpkgs/.git-revision"), "b6018f87da91d19d0ab4\n").unwrap();
        let rev = made_from(&dir);
        std::fs::write(dir.join("nixpkgs/.git-revision"), "").unwrap();
        std::fs::write(dir.join("nixpkgs/.version-suffix"), ".12484.b6018f87da91").unwrap();
        let suffix = made_from(&dir);
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(rev.as_deref(), Some("b6018f87da91"));
        assert_eq!(suffix.as_deref(), Some("12484.b6018f87da91"));
    }

    #[test]
    fn a_new_kernel_shows_beside_new_packages() {
        let mut c = Change {
            updated: vec![("git".into(), "2.51".into(), "2.52".into())],
            ..Change::default()
        };
        let mut p = crate::update::Preview {
            kernel: Some(("6.12.1".into(), "6.12.2".into())),
            ..Default::default()
        };
        let change = |name: &str, old: Option<&str>, new: Option<&str>| crate::update::Change {
            name: name.into(),
            old: old.map(String::from),
            new: new.map(String::from),
            yours: None,
            origin: None,
            dependency: false,
            inside: None,
            path: None,
            brought: vec![],
            bytes: None,
            via: None,
            was_there: false,
            bytes_before: None,
            bytes_after: None,
        };
        // Someone's own firefox; their git is the system's too.
        p.changes = vec![
            change("firefox", None, Some("146.0")),
            change("git", Some("2.51"), Some("2.52")),
        ];
        add_settings(&mut c, p, false);
        assert_eq!(c.added, ["firefox"]);
        let updated: Vec<&str> = c.updated.iter().map(|(n, _, _)| n.as_str()).collect();
        assert_eq!(updated, ["git", "kernel"]);
    }

    #[test]
    fn a_packages_parts_are_it_and_what_only_it_needs() {
        let snap = Snapshot::from_raw(
            vec![
                raw('p', "profile", &[('g', "git-2.51"), ('c', "curl-8.20")]),
                raw(
                    'g',
                    "git-2.51",
                    &[('t', "gettext-0.22"), ('o', "openssl-3.6")],
                ),
                raw('c', "curl-8.20", &[('o', "openssl-3.6")]),
                raw('t', "gettext-0.22", &[('i', "libiconv-1.18")]),
                raw('i', "libiconv-1.18", &[]),
                raw('o', "openssl-3.6", &[]),
            ],
            &[],
        );
        let id = |c: char, n: &str| snap.lookup(&name(c, n)).unwrap();
        let profile = id('p', "profile");
        let names = |name: &str| -> Vec<&str> {
            let all = parts(&snap, profile, name);
            all.iter().map(|&p| snap.display_name(p)).collect()
        };
        // Its own path, then what only it needs at any depth, by path:
        // never what another needs too.
        let mut git = [id('t', "gettext-0.22"), id('i', "libiconv-1.18")];
        git.sort_unstable();
        let git: Vec<&str> = std::iter::once("git-2.51")
            .chain(git.iter().map(|&p| snap.display_name(p)))
            .collect();
        assert_eq!(names("git"), git);
        assert_eq!(names("curl"), ["curl-8.20"]);
        assert!(names("openssl").is_empty());
    }

    #[test]
    fn what_a_new_package_brings_is_counted_not_dropped() {
        let u = |name: &str| Under {
            name: name.into(),
            old: String::new(),
            new: "1.0".into(),
            inside: Some("git".into()),
            path: None,
        };
        let said: BTreeSet<String> = ["git".to_string()].into();
        let (shared, rows, brought) = fold(vec![u("gettext"), u("perl-URI")], &said);
        assert!(shared.is_empty() && rows.is_empty());
        assert_eq!(brought.get("git").map(Vec::len), Some(2));
    }

    #[test]
    fn what_changed_underneath_is_said_too() {
        // A wrapper of yours, whose name never changes, around chromium.
        let snap = Snapshot::from_raw(
            vec![
                raw('a', "system-path", &[('w', "chromium-libsecret")]),
                raw('b', "system-path", &[('x', "chromium-libsecret")]),
                raw(
                    'w',
                    "chromium-libsecret",
                    &[('c', "chromium-158.0"), ('e', "etc")],
                ),
                raw(
                    'x',
                    "chromium-libsecret",
                    &[('d', "chromium-159.0"), ('f', "etc")],
                ),
                raw('c', "chromium-158.0", &[('m', "mesa-26.3.1")]),
                raw(
                    'd',
                    "chromium-159.0",
                    &[('n', "mesa-26.3.2"), ('g', "gone-1.0")],
                ),
                raw('m', "mesa-26.3.1", &[]),
                raw('n', "mesa-26.3.2", &[]),
                raw('g', "gone-1.0", &[]),
                raw('e', "etc", &[]),
                raw('f', "etc", &[]),
            ],
            &[],
        );
        let id = |c: char| snap.lookup(&name(c, "system-path")).unwrap();
        let c = change(
            &snap,
            &mut Marks::new(snap.len()),
            &PackageNames::new(&snap),
            id('a'),
            id('b'),
            false,
        );
        // Chromium is inside the wrapper alone, and so, here, is mesa: they
        // are what the wrapper is, and change it.
        let t = |n: &str, a: &str, b: &str| (n.to_string(), a.to_string(), b.to_string());
        assert_eq!(
            c.updated,
            [t(
                "chromium-libsecret",
                "via chromium 158.0",
                "159.0, and 2 more"
            )]
        );
        assert!(c.under.is_empty(), "{:?}", c.under);
    }

    #[test]
    fn a_closure_is_named_once_for_both_its_changes() {
        // Three generations: b is the new side of one change, the old of
        // the next.
        let snap = Snapshot::from_raw(
            vec![
                raw('a', "system-path", &[('w', "app-1.0")]),
                raw('b', "system-path", &[('x', "app-1.0")]),
                raw('c', "system-path", &[('y', "app-1.0")]),
                raw('w', "app-1.0", &[('m', "mesa-26.3.1")]),
                raw('x', "app-1.0", &[('n', "mesa-26.3.2")]),
                raw('y', "app-1.0", &[('o', "mesa-26.3.3")]),
                raw('m', "mesa-26.3.1", &[]),
                raw('n', "mesa-26.3.2", &[]),
                raw('o', "mesa-26.3.3", &[]),
            ],
            &[],
        );
        let id = |c: char| snap.lookup(&name(c, "system-path")).unwrap();
        let names = PackageNames::new(&snap);
        let mut marks = Marks::new(snap.len());
        let [a, b, c] = ['a', 'b', 'c'].map(|g| Closure::new(&snap, &mut marks, id(g)));
        let first = change_of(&snap, &names, &a, &b, false);
        let named = b.named.get().map(|s| s as *const Side);
        let owned = b.owners.get().map(|o| o.as_ptr());
        assert!(named.is_some() && owned.is_some());
        let second = change_of(&snap, &names, &b, &c, false);
        // The same naming, not a second one.
        assert_eq!(b.named.get().map(|s| s as *const Side), named);
        assert_eq!(b.owners.get().map(|o| o.as_ptr()), owned);
        // And what each says is what it says from closures walked afresh.
        let fresh = |o, n| change(&snap, &mut Marks::new(snap.len()), &names, o, n, false);
        assert_eq!(first, fresh(id('a'), id('b')));
        assert_eq!(second, fresh(id('b'), id('c')));
        assert_eq!(
            first.updated,
            [("app".into(), "via mesa 26.3.1".into(), "26.3.2".into())]
        );
    }

    /// The history keeps what each package brought only for the packages
    /// a change lists: what one rebuilt at the same version brought is
    /// forgotten, and what a listed one brought is what a fresh change
    /// says.
    #[test]
    fn the_history_keeps_what_listed_packages_brought() {
        let snap = Snapshot::from_raw(
            vec![
                raw('a', "nixos-system-1", &[('s', "system-path")]),
                raw('b', "nixos-system-2", &[('p', "system-path")]),
                raw('s', "system-path", &[('v', "vim-9.0"), ('z', "zlib-1.3")]),
                raw('p', "system-path", &[('w', "vim-9.1"), ('y', "zlib-1.3")]),
                raw('v', "vim-9.0", &[('z', "zlib-1.3")]),
                raw('w', "vim-9.1", &[('y', "zlib-1.3")]),
                raw('z', "zlib-1.3", &[]),
                raw('y', "zlib-1.3", &[]),
            ],
            &[],
        );
        let root = |n: u32, c: char, t: &str| {
            classify(
                &format!("/nix/var/nix/profiles/system-{n}-link"),
                format!("/nix/store/{}", name(c, t)),
                &Context::default(),
            )
        };
        let l = Loaded::from_parts(
            snap,
            vec![
                root(1, 'a', "nixos-system-1"),
                root(2, 'b', "nixos-system-2"),
            ],
            crate::fixture::system(),
        );
        let h = history(&l);
        let g = &h[0].generations;
        let kept = g[0].change.as_ref().unwrap();
        assert_eq!(kept.updated, [("vim".into(), "9.0".into(), "9.1".into())]);
        assert_eq!(kept.rebuilt, 1, "{kept:?}");
        let names = PackageNames::new(&l.snapshot);
        let target = |g: &Generation| l.analysis.holders[g.holder].target;
        let mut marks = Marks::new(l.snapshot.len());
        let fresh = change(
            &l.snapshot,
            &mut marks,
            &names,
            target(&g[1]),
            target(&g[0]),
            false,
        );
        // A fresh change knows what the rebuilt zlib brought; the history
        // has forgotten it, and nothing else.
        assert!(fresh.new_by.contains_key("zlib"), "{fresh:?}");
        assert_eq!(kept.new_by.get("zlib"), None);
        assert_eq!(kept.new_by.get("vim"), fresh.new_by.get("vim"));
        assert!(kept.new_by.contains_key("vim"));
        let mut forgot = fresh.clone();
        forgot.keep_listed_only();
        assert_eq!(*kept, forgot);
    }

    #[test]
    fn a_generation_says_what_it_changed() {
        let snap = Snapshot::from_raw(
            vec![
                raw('a', "nixos-system-1", &[('s', "system-path")]),
                raw('b', "nixos-system-2", &[('p', "system-path")]),
                raw('s', "system-path", &[('v', "vim-9.0"), ('n', "nano-8.0")]),
                raw(
                    'p',
                    "system-path",
                    &[('w', "vim-9.1"), ('g', "git-2.51-man")],
                ),
                raw('v', "vim-9.0", &[]),
                raw('w', "vim-9.1", &[]),
                raw('n', "nano-8.0", &[]),
                raw('g', "git-2.51-man", &[]),
            ],
            &[],
        );
        let root = |n: u32, c: char, t: &str| {
            classify(
                &format!("/nix/var/nix/profiles/system-{n}-link"),
                format!("/nix/store/{}", name(c, t)),
                &Context::default(),
            )
        };
        let l = Loaded::from_parts(
            snap,
            vec![
                root(1, 'a', "nixos-system-1"),
                root(2, 'b', "nixos-system-2"),
                root(3, 'a', "nixos-system-1"),
            ],
            crate::fixture::system(),
        );
        let h = history(&l);
        assert_eq!(h.len(), 1);
        let g = &h[0].generations;
        assert_eq!(g.iter().map(|g| g.number).collect::<Vec<_>>(), [3, 2, 1]);
        assert_eq!(g[0].same_as, Some(1));
        let c = g[1].change.as_ref().unwrap();
        assert_eq!(c.added, ["git"]);
        assert_eq!(c.removed, ["nano"]);
        assert_eq!(c.updated, [("vim".into(), "9.0".into(), "9.1".into())]);
        assert_eq!((c.new_paths, c.gone_paths), (4, 4));
        // What came, 100 bytes a path: the system, its system-path, vim
        // 9.1 and git's manual; by package, what each brought.
        assert_eq!(c.new_bytes, 400);
        assert_eq!(c.new_by.get("vim"), Some(&100));
        assert_eq!(c.new_by.get("git"), Some(&100));
        assert_eq!(c.new_by.get("nano"), None);
        assert_eq!(g[2].change, None);
    }

    /// The slow, direct way to work out changes: every path of both named,
    /// by string, and grouped; which package alone needs a path from the
    /// whole closure's dominators. Here to check that the fast way, which
    /// compares closures first, says exactly what this says.
    mod slow {
        use super::*;
        use std::borrow::Cow;

        type Entry<'n> = (BTreeSet<&'n str>, BTreeSet<u32>);
        type Side<'n> = BTreeMap<Cow<'n, str>, Entry<'n>>;

        fn named<'n>(snap: &Snapshot, names: &'n PackageNames, c: &Closure) -> Side<'n> {
            let others: BTreeSet<&str> = (c.paths.iter())
                .filter(|&&p| !manual(snap.display_name(p)))
                .map(|&p| names.of(p).0)
                .collect();
            let mut side = Side::new();
            for &p in &c.paths {
                let (n, version) = names.of(p);
                let name: Cow<str> =
                    match terminfo_manual(snap.display_name(p), n, |o| others.contains(o)) {
                        Some(with) => with.into(),
                        None => n.into(),
                    };
                let e = side.entry(name).or_default();
                e.0.insert(version);
                e.1.insert(p);
            }
            side
        }

        pub fn changes_between(
            snap: &Snapshot,
            names: &PackageNames,
            old_closure: &Closure,
            new_closure: &Closure,
            skip: &BTreeSet<String>,
        ) -> (Vec<Under>, Vec<String>, u64, Vec<crate::update::Change>) {
            let sides = [old_closure, new_closure].map(|c| named(snap, names, c));
            let owned = [old_closure, new_closure].map(|c| owners(snap, c.target));
            let list =
                |v: Option<&Entry>| versions_list(v.into_iter().flat_map(|v| v.0.iter().copied()));
            let [a, b] = &sides;
            let owner = |side: usize, p: u32| {
                let o = owned[side][p as usize];
                (o != crate::graph::NONE).then_some(o)
            };
            let (mut out, mut rebuilt, mut bytes, mut bare) =
                (Vec::new(), Vec::new(), 0, Vec::new());
            let size = |v: Option<&Entry>| -> u64 {
                v.map_or(0, |v| v.1.iter().map(|&p| snap.nar_size[p as usize]).sum())
            };
            let all: BTreeSet<&Cow<str>> = (a.keys().chain(b.keys()))
                .filter(|n| !skip.contains(n.as_ref()))
                .collect();
            for name in all {
                if a.get(name) == b.get(name) {
                    continue;
                }
                let (was, now) = (list(a.get(name)), list(b.get(name)));
                if was.is_empty() && now.is_empty() {
                    let (x, y) = (a.get(name), b.get(name));
                    let known = size(x) > 0 && size(y) > 0;
                    let moved = !known || size(y).abs_diff(size(x)) > 8 * 1024;
                    let differs = x.map(|v| &v.1) != y.map(|v| &v.1);
                    if differs && (x.is_none() || y.is_none() || moved) {
                        let at = y.or(x).and_then(|v| v.1.iter().next().copied());
                        bare.push(crate::update::Change {
                            name: name.to_string(),
                            old: x.map(|_| String::new()),
                            new: y.map(|_| String::new()),
                            yours: None,
                            origin: None,
                            dependency: true,
                            inside: None,
                            path: at.map(|p| snap.full_path(p)),
                            brought: vec![],
                            bytes: Some(size(y.or(x))),
                            via: None,
                            was_there: false,
                            bytes_before: None,
                            bytes_after: None,
                        });
                    }
                    continue;
                }
                if was == now {
                    let (x, y) = (&a[name].1, &b[name].1);
                    if x != y {
                        rebuilt.push(name.to_string());
                        bytes += y
                            .difference(x)
                            .map(|&p| snap.nar_size[p as usize])
                            .sum::<u64>();
                    }
                    continue;
                }
                let side = if b.contains_key(name) { 1 } else { 0 };
                let path = sides[side][name].1.iter().next().copied();
                let inside = path.and_then(|p| owner(side, p));
                out.push(Under {
                    name: name.to_string(),
                    old: was,
                    new: now,
                    inside: inside.map(|p| names.of(p).0.to_string()),
                    path,
                });
            }
            (out, rebuilt, bytes, bare)
        }

        /// What `change_of` said: the same, but for what came by package.
        pub fn change_of(
            snap: &Snapshot,
            names: &PackageNames,
            old_closure: &Closure,
            new_closure: &Closure,
        ) -> Change {
            let (old, new) = (old_closure.target, new_closure.target);
            let (a, b) = (packages(snap, old), packages(snap, new));
            let mut c = Change::default();
            let mut alone: BTreeMap<String, Vec<String>> = BTreeMap::new();
            let list = |v: &BTreeSet<String>| versions_list(v.iter().map(String::as_str));
            for (name, (now, _)) in &b {
                match a.get(name) {
                    None => c.added.push(name.clone()),
                    Some((was, _)) if was != now => {
                        c.updated.push((name.clone(), list(was), list(now)))
                    }
                    Some(_) => {}
                }
            }
            c.removed = a.keys().filter(|n| !b.contains_key(*n)).cloned().collect();
            let said = c.added.iter().chain(&c.removed);
            let mut skip: BTreeSet<String> = said.cloned().collect();
            skip.extend(c.updated.iter().map(|(n, _, _)| n.clone()));
            for t in [old, new] {
                skip.insert(package(snap.display_name(t)).0);
            }
            let (under, rebuilt, bytes, _) =
                changes_between(snap, names, old_closure, new_closure, &skip);
            let (shared, packages, brought) = fold(under, &skip);
            for (name, all) in brought {
                let all = all.into_iter().map(|u| u.name);
                alone.entry(name).or_default().extend(all);
            }
            for v in &packages {
                let all = v.all.iter().map(|u| u.name.clone());
                alone.entry(v.name.clone()).or_default().extend(all);
            }
            let rows = packages
                .into_iter()
                .map(|v| (v.name.clone(), v.was(), v.now()));
            c.updated.extend(rows);
            c.under = shared;
            (c.rebuilt, c.rebuilt_bytes) = (rebuilt.len(), bytes);
            let mut seen = vec![0u8; snap.len()];
            for (bit, c) in [(1, old_closure), (2, new_closure)] {
                for &v in &c.paths {
                    seen[v as usize] |= bit;
                }
            }
            c.gone_paths = seen.iter().filter(|&&s| s == 1).count();
            c.new_paths = seen.iter().filter(|&&s| s == 2).count();
            let mut took: BTreeMap<&str, u64> = BTreeMap::new();
            for (p, _) in seen.iter().enumerate().filter(|(_, s)| **s == 2) {
                let size = snap.nar_size[p];
                c.new_bytes += size;
                *took.entry(names.of(p as u32).0).or_default() += size;
            }
            let own = |n: &str| took.get(n).copied().unwrap_or(0);
            for (name, size) in &took {
                let brings: u64 = alone.get(*name).map_or(0, |all| {
                    let all: BTreeSet<&String> =
                        all.iter().filter(|n| n.as_str() != *name).collect();
                    all.into_iter().map(|n| own(n)).sum()
                });
                c.new_by.insert(name.to_string(), size + brings);
            }
            for (name, all) in &alone {
                if !took.contains_key(name.as_str()) {
                    let all: BTreeSet<&String> = all.iter().collect();
                    let brings: u64 = all.into_iter().map(|n| own(n)).sum();
                    if brings > 0 {
                        c.new_by.insert(name.clone(), brings);
                    }
                }
            }
            c
        }
    }

    /// A random store like a real one in what naming cares about: packages
    /// in versions and outputs, manuals, terminal descriptions with and
    /// without their program, things with no version, sizes of 0 and
    /// sizes a few KiB apart, references to itself, and sometimes a loop.
    /// Then generations of a profile, each a few of its packages.
    fn random_store(seed: u64) -> (Snapshot, Vec<u32>) {
        let mut state = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1;
        let mut rand = move |n: usize| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state % n as u64) as usize
        };
        let families = [
            "glibc",
            "ghostty",
            "curl",
            "mesa",
            "python3.12-requests",
            "kitty-terminfo",
            "etc",
            "source",
            "unit-x.service",
            "bash-interactive",
        ];
        let versions = ["1.0", "1.1", "2.0", "", "1.0-rc1"];
        let outputs = ["", "", "-man", "-dev", "-terminfo", "-bin", "-doc", "-lib"];
        let sizes = [0, 100, 5000, 9000, 20000, 30000];
        let n = 120 + rand(120);
        let base = |i: usize, name: &str| format!("{i:032}-{name}");
        let mut raw: Vec<RawPath> = Vec::new();
        let mut named: Vec<String> = Vec::new();
        for i in 0..n {
            let (f, v) = (
                families[rand(families.len())],
                versions[rand(versions.len())],
            );
            let o = outputs[rand(outputs.len())];
            let name = match v {
                "" => format!("{f}{o}"),
                v => format!("{f}-{v}{o}"),
            };
            let mut refs: Vec<String> = (0..rand(5))
                .filter(|_| i > 0)
                .map(|_| rand(i))
                .map(|j| base(j, &named[j]))
                .collect();
            if rand(4) == 0 {
                refs.push(base(i, &name));
            }
            raw.push(RawPath {
                came_from: Default::default(),
                name: base(i, &name),
                nar_size: sizes[rand(sizes.len())],
                registration_time: 0,
                deriver: None,
                references: refs,
            });
            named.push(name);
        }
        // A loop, now and then: Nix makes none, but the walk mustn't care.
        if rand(5) == 0 {
            let (a, b) = (rand(n / 2), n / 2 + rand(n / 2));
            raw[a].references.push(base(b, &named[b]));
        }
        let gens = 6;
        for g in 0..gens {
            let refs = (0..2 + rand(8))
                .map(|_| n / 3 + rand(n - n / 3))
                .map(|j| base(j, &named[j]))
                .collect();
            raw.push(RawPath {
                came_from: Default::default(),
                name: base(n + g, "user-environment"),
                nar_size: 100,
                registration_time: 0,
                deriver: None,
                references: refs,
            });
        }
        let snap = Snapshot::from_raw(raw, &[]);
        let targets = (0..gens)
            .map(|g| snap.lookup(&base(n + g, "user-environment")).unwrap())
            .collect();
        (snap, targets)
    }

    #[test]
    fn comparing_first_says_what_naming_everything_said() {
        let mut said = 0;
        for seed in 1..60 {
            let (snap, targets) = random_store(seed);
            let names = PackageNames::new(&snap);
            let mut marks = Marks::new(snap.len());
            let all: Vec<Closure> = (targets.iter())
                .map(|&t| Closure::new(&snap, &mut marks, t))
                .collect();
            for (a, b) in all.iter().flat_map(|a| all.iter().map(move |b| (a, b))) {
                let fast = change_of(&snap, &names, a, b, false);
                assert_eq!(fast, slow::change_of(&snap, &names, a, b), "seed {seed}");
                for skip in [BTreeSet::new(), ["curl".to_string(), "etc".into()].into()] {
                    let fast = changes_between(&snap, &names, a, b, &skip);
                    let slow = slow::changes_between(&snap, &names, a, b, &skip);
                    assert_eq!(fast, slow, "seed {seed}");
                    // As compare names them: the two closures alone.
                    let pair = pair_changes(&snap, &mut marks, a.target, b.target, &skip);
                    assert_eq!(pair, fast, "seed {seed}");
                }
                said += fast.under.len() + fast.updated.len() + fast.rebuilt;
            }
        }
        // It said something: the stores differ where it matters.
        assert!(said > 1000, "{said}");
    }

    /// Versions of every shape order as Nix's do: each pair one way only,
    /// and three in a row in a line, or sorting them could panic.
    #[test]
    fn fuzzed_versions_are_in_one_order() {
        use std::cmp::Ordering::*;
        let mut rng = crate::fuzz::Rng::new(21);
        let pieces = [
            "1", "2", "10", "01", "0", ".", "-", "pre", "rc", "a", "b", "", "pre1",
        ];
        let mut all: Vec<String> = Vec::new();
        for _ in 0..20_000 {
            let [a, b, c] = [(); 3].map(|_| rng.text(&pieces, 6));
            assert_eq!(compare_versions(&a, &a), Equal, "{a:?}");
            let (ab, bc, ac) = (
                compare_versions(&a, &b),
                compare_versions(&b, &c),
                compare_versions(&a, &c),
            );
            assert_eq!(ab, compare_versions(&b, &a).reverse(), "{a:?} {b:?}");
            if ab != Greater && bc != Greater {
                assert_ne!(ac, Greater, "{a:?} {b:?} {c:?}");
            }
            if ab == Equal && bc == Equal {
                assert_eq!(ac, Equal, "{a:?} {b:?} {c:?}");
            }
            all.push(a);
        }
        for list in all.chunks(50) {
            let _ = versions_list(list.iter().map(String::as_str));
        }
    }

    /// Names of every shape split into a package and its version: no
    /// panic, both are pieces of the name, and long ones take no time.
    #[test]
    fn fuzzed_names_split_into_package_and_version() {
        let mut rng = crate::fuzz::Rng::new(22);
        let pieces = [
            "-",
            "1",
            ".2",
            "-man",
            "-dev",
            "-lib",
            "-terminfo",
            "-bin",
            "hello",
            "rc1",
        ];
        for _ in 0..30_000 {
            let name = rng.text(&pieces, 12);
            let (n, v) = package(&name);
            assert!(
                n.len() + v.len() <= name.len() + " terminfo".len(),
                "{name:?}"
            );
            let others = not_manuals([name.as_str(), "x-1-man"].into_iter());
            let _ = package_with(&name, &others);
        }
        let long = "a-1".to_string() + &"-terminfo".repeat(20_000);
        crate::fuzz::within(2, "a long name", || package(&long));
        let long = "a-1".to_string() + &"-lib".repeat(20_000);
        crate::fuzz::within(2, "a long name", || package(&long));
        let long = "-".repeat(100_000) + "1";
        crate::fuzz::within(2, "a long name", || package(&long));
    }
}
