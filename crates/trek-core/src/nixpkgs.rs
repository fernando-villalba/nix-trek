//! Everything in nixpkgs, to search: each package's name, what it's for and
//! the commands it brings.
//!
//! None of that is on a machine. The recipes may be, but reading them all
//! takes most of a minute, and no recipe says which commands come out. So
//! two ready-made lists are downloaded, when asked to:
//!
//! - `packages.json`, nixpkgs' own list of what is in a channel;
//! - the small index of nix-index-database, which says what is in every
//!   package's `bin` folder.
//!
//! Together they unpack to some 430 MB, so what a search needs is kept as
//! one file, a line per package, in nix-trek's own cache. `curl` downloads:
//! nix-trek has no network code.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs::File;
use std::io::{BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

use serde::Deserialize;
use serde::de::{MapAccess, Visitor};

use crate::load::now;

/// About how much a download is, to say before starting one.
pub const DOWNLOAD: &str = "12 MB";
/// When a list is worth getting again.
pub const STALE_DAYS: u64 = 7;
pub(crate) const MAGIC: &str = "nix-trek packages 1";

/// The list, as read from the cache.
pub struct Packages {
    text: String,
    /// Where each package's line starts.
    starts: Vec<u32>,
    /// Which nixpkgs it describes: "nixos-25.11".
    pub channel: String,
    /// When it was last known to be the latest (Unix seconds).
    pub checked: u64,
    /// Whether it knows packages' commands.
    pub commands: bool,
    /// What an update couldn't do: get the commands, say.
    pub note: Option<String>,
    /// The set `python3Packages` stands for, in lower case and with its
    /// dot: `python313packages.`.
    python: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Package<'a> {
    /// What to call it in a command: `postgresql_17`,
    /// `python313Packages.requests`.
    pub attr: &'a str,
    /// Its own name, which several can share: `postgresql`.
    pub name: &'a str,
    pub version: &'a str,
    /// The command that is the point of it, or empty.
    pub main: &'a str,
    /// The others, with spaces between.
    commands: &'a str,
    flags: &'a str,
    pub about: &'a str,
}

impl<'a> Package<'a> {
    pub(crate) fn parse(line: &'a str) -> Package<'a> {
        let mut f = line.split('\t');
        let mut next = || f.next().unwrap_or("");
        Package {
            attr: next(),
            name: next(),
            version: next(),
            main: next(),
            commands: next(),
            flags: next(),
            about: next(),
        }
    }

    /// All its commands, the main one first.
    pub fn commands(&self) -> impl Iterator<Item = &'a str> {
        let main = Some(self.main).filter(|m| !m.is_empty());
        main.into_iter().chain(self.commands.split_whitespace())
    }

    /// Nix refuses it unless told that non-free software is fine.
    pub fn unfree(&self) -> bool {
        self.flags.contains('u')
    }

    pub fn broken(&self) -> bool {
        self.flags.contains('b')
    }

    /// Nix refuses it: known holes.
    pub fn insecure(&self) -> bool {
        self.flags.contains('i')
    }

    /// Not made for this kind of machine.
    pub fn elsewhere(&self) -> bool {
        self.flags.contains('p')
    }

    /// What may stop it from working here, the worst first.
    pub fn warnings(&self) -> Vec<Warning> {
        let all = [
            (
                self.elsewhere(),
                "not for this machine",
                "Not made for this kind of machine.",
                true,
            ),
            (
                self.broken(),
                "broken",
                "Marked broken: it probably won't build.",
                true,
            ),
            (
                self.insecure(),
                "insecure",
                "Nix refuses it by default: it has known security holes.",
                true,
            ),
            (
                self.unfree(),
                "not free",
                "Not free software: Nix asks you to allow that.",
                false,
            ),
        ];
        all.into_iter()
            .filter(|w| w.0)
            .map(|(_, tag, said, refused)| Warning { tag, said, refused })
            .collect()
    }
}

/// Something that may stop a package from working here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Warning {
    /// A few words, for a list: "broken".
    pub tag: &'static str,
    /// A sentence.
    pub said: &'static str,
    /// Nix refuses it even with the commands offered; non-free software
    /// only needs the word that they already have.
    pub refused: bool,
}

/// Why a package came up.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Why {
    Name,
    /// It has this command.
    Command(String),
    /// It says so in what it's for.
    About,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hit {
    pub index: usize,
    pub why: Why,
}

impl Packages {
    fn new(text: String) -> Option<Packages> {
        let (head, _) = text.split_once('\n')?;
        let mut h = head.split('\t');
        if h.next()? != MAGIC {
            return None;
        }
        let channel = h.next()?.to_string();
        let checked = h.next()?.parse().ok()?;
        let commands = h.next()? == "commands";
        let mut starts = Vec::new();
        let mut at = head.len() + 1;
        for line in text[at..].split_inclusive('\n') {
            starts.push(u32::try_from(at).ok()?);
            at += line.len();
        }
        let mut l = Packages {
            channel,
            checked,
            commands,
            note: None,
            starts,
            text,
            python: None,
        };
        l.python = l.python_set();
        Some(l)
    }

    /// The set `python3Packages` means. The list names only the sets of
    /// each version: which of them is meant, python3 says (or, where the
    /// list leaves it out, python3Minimal, made from the same version);
    /// failing both, the newest.
    fn python_set(&self) -> Option<String> {
        let mut sets = BTreeSet::new();
        let (mut python3, mut minimal) = (None, None);
        for i in 0..self.len() {
            let line = self.line(i);
            let attr = line.split('\t').next().unwrap_or("");
            let set = attr
                .strip_prefix("python3")
                .and_then(|r| r.split_once("Packages."));
            if let Some((minor, _)) = set
                && let Ok(minor) = minor.parse::<u32>()
            {
                sets.insert(minor);
            }
            let minor = || {
                let version = Package::parse(line).version;
                version
                    .strip_prefix("3.")?
                    .split('.')
                    .next()?
                    .parse::<u32>()
                    .ok()
            };
            match attr {
                "python3" => python3 = minor(),
                "python3Minimal" => minimal = minor(),
                _ => {}
            }
        }
        let minor = [python3, minimal]
            .into_iter()
            .flatten()
            .find(|m| sets.contains(m))
            .or(sets.last().copied())?;
        Some(format!("python3{minor}packages."))
    }

    /// A word as the list would have it: `nixpkgs#ripgrep` and
    /// `pkgs.ripgrep` are `ripgrep`; `python3Packages.requests` is in the
    /// set of a version.
    fn as_listed(&self, word: &str) -> String {
        let mut w = word;
        for prefix in ["nixpkgs#", "nixpkgs.", "pkgs."] {
            w = w
                .strip_prefix(prefix)
                .filter(|r| !r.is_empty())
                .unwrap_or(w);
        }
        let set = ["python3packages.", "pythonpackages."]
            .iter()
            .find_map(|s| w.strip_prefix(s));
        match (set, &self.python) {
            (Some(rest), Some(python)) => format!("{python}{rest}"),
            _ => w.to_string(),
        }
    }

    /// In a set of Python packages, but not the one `python3Packages`
    /// stands for: of two alike, it comes second.
    fn other_python(&self, attr: &str) -> bool {
        let Some(python) = &self.python else {
            return false;
        };
        let set = attr
            .strip_prefix("python3")
            .and_then(|r| r.split_once("packages."));
        set.is_some() && !attr.starts_with(python.as_str())
    }

    /// The list an earlier download left.
    pub fn load() -> Option<Packages> {
        let file = file()?;
        crate::installed::forget_old_names();
        Packages::new(std::fs::read_to_string(file).ok()?)
    }

    /// Whether there is one to load.
    pub fn here() -> bool {
        // Under its old name, it's moved first: it's still good.
        crate::installed::forget_old_names();
        file().is_some_and(|f| f.exists())
    }

    pub fn len(&self) -> usize {
        self.starts.len()
    }

    pub fn is_empty(&self) -> bool {
        self.starts.is_empty()
    }

    fn line(&self, i: usize) -> &str {
        let end = match self.starts.get(i + 1) {
            Some(&e) => e as usize,
            None => self.text.len(),
        };
        self.text[self.starts[i] as usize..end].trim_end_matches('\n')
    }

    pub fn get(&self, i: usize) -> Package<'_> {
        Package::parse(self.line(i))
    }

    pub fn age_days(&self) -> u64 {
        now().saturating_sub(self.checked) / 86_400
    }

    pub fn stale(&self) -> bool {
        self.age_days() >= STALE_DAYS
    }

    /// The packages that fit every word, the likeliest first, and how many
    /// there are in all. A pasted store path is looked for by its name.
    pub fn search(&self, query: &str, limit: usize) -> (Vec<Hit>, usize) {
        let cpus = std::thread::available_parallelism().map_or(1, |n| n.get());
        // A thread for 10,000 packages or more, and 4 at most.
        let threads = cpus.min(4).min(self.len().div_ceil(10_000));
        self.search_on(query, limit, threads)
    }

    /// `search`, the packages split between `threads` threads.
    fn search_on(&self, query: &str, limit: usize, threads: usize) -> (Vec<Hit>, usize) {
        let query = crate::store::pasted(query).map_or(query, crate::store::name_of);
        let q = query.trim().to_lowercase();
        let words: Vec<String> = q.split_whitespace().map(|w| self.as_listed(w)).collect();
        if words.is_empty() {
            return (vec![], 0);
        }
        // "ripgrep-15.1.0", as the store spells it, is also a name and its
        // version.
        let split: Vec<String> = words.iter().flat_map(|w| name_and_version(w)).collect();
        let mut tries = vec![Try::new(words)];
        if split.len() > tries[0].words.len() {
            tries.push(Try::new(split));
        }
        // Each package apart from the others, and some 150,000 of them, at
        // each key: a run of them a thread. Each found is told apart by its
        // index, so their order after sorting is the same however split.
        let some = |run: std::ops::Range<usize>| {
            let mut found: Vec<(u32, bool, bool, usize, usize)> = Vec::new();
            let mut low = String::new();
            for i in run {
                lower(self.line(i), &mut low);
                if !tries
                    .iter()
                    .any(|t| t.words.iter().all(|w| low.contains(w)))
                {
                    continue;
                }
                let p = Package::parse(&low);
                if let Some((rank, _)) = fit(&tries, &p) {
                    // Of several alike, the plainest: the Python that
                    // python3Packages means, one that says what it is, and
                    // the shortest name.
                    let other = self.other_python(p.attr);
                    found.push((rank, other, p.about.is_empty(), p.attr.len(), i));
                }
            }
            found
        };
        let run = self.len().div_ceil(threads.max(1)).max(1);
        let mut found: Vec<(u32, bool, bool, usize, usize)> = std::thread::scope(|s| {
            let each: Vec<_> = (0..self.len())
                .step_by(run)
                .map(|at| {
                    let some = &some;
                    s.spawn(move || some(at..(at + run).min(self.len())))
                })
                .collect();
            each.into_iter()
                .flat_map(|t| t.join().expect("a search thread"))
                .collect()
        });
        let total = found.len();
        if total > limit {
            found.select_nth_unstable(limit);
            found.truncate(limit);
        }
        found.sort_unstable();
        let hits = found.into_iter().filter_map(|(_, _, _, _, index)| {
            let mut low = String::new();
            lower(self.line(index), &mut low);
            let (_, fit) = fit(&tries, &Package::parse(&low))?;
            let why = match fit {
                Fit::Name => Why::Name,
                Fit::About => Why::About,
                // As it's written, not as it was compared.
                Fit::Command(c) => {
                    let is = |x: &&str| x.eq_ignore_ascii_case(c);
                    let c = self.get(index).commands().find(is).unwrap_or(c);
                    Why::Command(c.to_string())
                }
            };
            Some(Hit { index, why })
        });
        let hits = hits.collect();
        (hits, total)
    }
}

/// `s` in lower case, as the query is: "LÖVE" is "löve". Most lines are
/// ASCII, and lowering those is cheaper.
fn lower(s: &str, into: &mut String) {
    into.clear();
    if s.is_ascii() {
        into.push_str(s);
        into.make_ascii_lowercase();
    } else {
        into.push_str(&s.to_lowercase());
    }
}

/// `ripgrep-15.1.0` → `ripgrep`, `15.1.0`; anything else as it is.
fn name_and_version(word: &str) -> Vec<String> {
    match crate::history::package(word) {
        (name, version) if !name.is_empty() && !version.is_empty() => vec![name, version],
        _ => vec![word.to_string()],
    }
}

/// One way to read the words of a search.
struct Try {
    q: String,
    words: Vec<String>,
    /// The words that aren't a version, for a package whose version starts
    /// with the others: "firefox 146" is firefox at 146.0.
    named: Option<(String, Vec<String>, Vec<String>)>,
}

impl Try {
    fn new(words: Vec<String>) -> Try {
        let (versions, names): (Vec<String>, Vec<String>) = words
            .iter()
            .cloned()
            .partition(|w| w.starts_with(|c: char| c.is_ascii_digit()));
        // A version alone is not a name.
        let named =
            (!versions.is_empty() && !names.is_empty()).then(|| (names.join(" "), names, versions));
        Try {
            q: words.join(" "),
            words,
            named,
        }
    }

    fn fit<'a>(&self, p: &Package<'a>) -> Option<(u32, Fit<'a>)> {
        if let Some((q, names, versions)) = &self.named
            && versions.iter().all(|v| version_starts(p.version, v))
            && let Some(r) = rank(p, q, names)
        {
            return Some(r);
        }
        rank(p, &self.q, &self.words)
    }
}

/// How well the first reading of the words that fits does.
fn fit<'a>(tries: &[Try], p: &Package<'a>) -> Option<(u32, Fit<'a>)> {
    tries.iter().find_map(|t| t.fit(p))
}

/// `15.1.0` starts with `15` and `15.1`, not with `1`.
fn version_starts(version: &str, v: &str) -> bool {
    version
        .strip_prefix(v)
        .is_some_and(|rest| !rest.starts_with(|c: char| c.is_ascii_digit()))
}

/// `Why`, before there is a point in copying it.
enum Fit<'a> {
    Name,
    Command(&'a str),
    About,
}

/// How well a package (in lower case) fits, 0 the best. `None` when the
/// words are only in its version.
fn rank<'a>(p: &Package<'a>, q: &str, words: &[String]) -> Option<(u32, Fit<'a>)> {
    // Its last part, and whether it has others: `attr_parts`, without
    // making a list of them for each of the thousands a short word fits.
    let mut parts = attr_split(p.attr);
    let first = parts.next().unwrap_or(p.attr);
    let others = parts.last();
    let last = others.unwrap_or(first).trim_matches('"');
    // A Python library called `requests` is not what `requests` gives you
    // first, unless it's all there is.
    let mut nested = if others.is_some() { 25 } else { 0 };
    if p.elsewhere() {
        nested += 45;
    }
    let command = |f: &dyn Fn(&str) -> bool| p.commands().find(|c| f(c));
    if p.attr == q {
        return Some((0, Fit::Name));
    }
    if p.main == q {
        // What it's called says it already, sometimes.
        let why = match p.name == q {
            true => Fit::Name,
            false => Fit::Command(p.main),
        };
        return Some((10 + nested, why));
    }
    if p.name == q || last == q {
        return Some((20 + nested, Fit::Name));
    }
    if let Some(c) = command(&|c| c == q) {
        return Some((30 + nested, Fit::Command(c)));
    }
    if last.starts_with(q) {
        return Some((40 + nested, Fit::Name));
    }
    if let Some(c) = command(&|c| c.starts_with(q)) {
        return Some((50 + nested, Fit::Command(c)));
    }
    if words.iter().all(|w| p.attr.contains(w.as_str())) {
        return Some((60 + nested, Fit::Name));
    }
    if words.iter().all(|w| p.name.contains(w.as_str())) {
        return Some((65 + nested, Fit::Name));
    }
    if let Some(c) = command(&|c| c.contains(q)) {
        return Some((70 + nested, Fit::Command(c)));
    }
    let said = |w: &String| p.attr.contains(w.as_str()) || p.about.contains(w.as_str());
    if words.iter().all(said) {
        // Whole words first: "git" is not in "digital".
        let whole = words.iter().all(|w| {
            let mut all = p.about.split(|c: char| !c.is_alphanumeric());
            all.any(|a| a == w)
        });
        return Some((80 + nested + if whole { 0 } else { 10 }, Fit::About));
    }
    None
}

// --- getting it ---------------------------------------------------------------------

fn file() -> Option<PathBuf> {
    Some(crate::installed::cache_dir()?.join("nixpkgs-list.tsv"))
}

/// Where the downloaded list is, for what else reads it (`describe`).
pub(crate) fn list_file() -> Option<PathBuf> {
    crate::installed::forget_old_names();
    file()
}

/// A download under way. Share it between the thread that runs it and the
/// one that shows it.
#[derive(Default)]
pub struct Fetch {
    total: AtomicU64,
    parts: std::sync::Mutex<Vec<PathBuf>>,
}

impl Fetch {
    /// How much has arrived, 0 to 1. At 1 it is being unpacked.
    pub fn progress(&self) -> f64 {
        let total = self.total.load(Ordering::Relaxed);
        if total == 0 {
            return 0.0;
        }
        let parts = self.parts.lock().unwrap();
        let size = |p: &PathBuf| std::fs::metadata(p).map_or(0, |m| m.len());
        let got: u64 = parts.iter().map(size).sum();
        (got as f64 / total as f64).min(1.0)
    }

    /// Removes what has arrived so far, as nix-trek ends while this is
    /// under way: no later run would use it.
    pub fn abandon(&self) {
        for p in self.parts.lock().unwrap().iter() {
            let _ = std::fs::remove_file(p);
        }
    }

    /// Gets the latest list, if the one here isn't it.
    pub fn run(&self, nixos: bool, is_root: bool) -> Result<Packages, String> {
        if is_root {
            return Err("as root, nix-trek saves no files: run it as yourself".into());
        }
        let file = file().ok_or("there is no home folder to keep the list in")?;
        let dir = file.parent().ok_or("no cache folder")?;
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        tidy(dir, std::time::Duration::from_secs(86_400));

        let mut found = None;
        for channel in channels(nixos) {
            let url = format!("https://channels.nixos.org/{channel}/packages.json.br");
            match look(&url)? {
                Some(there) => {
                    found = Some((channel, url, there));
                    break;
                }
                None => continue,
            }
        }
        let (channel, url, there) =
            found.ok_or("channels.nixos.org has no list for this version of NixOS")?;
        // Without the commands it's still worth having.
        let index_url = index_url();
        let index_there = look(&index_url);
        let stamp = |index: bool| {
            let i = index_there.as_ref().ok().and_then(Option::as_ref);
            let i = i.filter(|_| index);
            format!("{} {}", there.when, i.map_or("", |i| i.when.as_str()))
        };
        let latest = stamp(true);

        // Is that the one we have?
        let old = std::fs::read_to_string(&file).ok();
        let old = old.as_deref().and_then(|o| o.split_once('\n'));
        let old = old.filter(|(head, _)| head.split('\t').next() == Some(MAGIC));
        let old_commands = old.is_some_and(|(head, _)| head.split('\t').nth(3) == Some("commands"));
        let unasked = index_there.as_ref().err();
        if let Some((head, rest)) = old
            && up_to_date(head, &channel, &latest, &there.when, unasked.is_some())
        {
            let stamp = head.split('\t').nth(4).unwrap_or_default();
            let text = format!("{}\n{rest}", head_line(&channel, old_commands, stamp));
            let mut l = save(&file, text)?;
            l.note = unasked.map(|e| commands_note(e, old_commands));
            return Ok(l);
        }

        let index_bytes = index_there
            .as_ref()
            .ok()
            .and_then(Option::as_ref)
            .map_or(0, |i| i.bytes);
        self.total
            .store(there.bytes + index_bytes, Ordering::Relaxed);
        let part = |n: &str| dir.join(format!("{n}.{}.part", std::process::id()));
        let (json, idx) = (part("packages"), part("commands"));
        *self.parts.lock().unwrap() = vec![json.clone(), idx.clone()];
        let made = (|| {
            get(&url, &json)?;
            let commands = match &index_there {
                Ok(Some(_)) => get(&index_url, &idx)
                    .and_then(|_| read_index(File::open(&idx).map_err(|e| e.to_string())?))
                    .map(Some),
                // None for this kind of machine.
                Ok(None) => Ok(None),
                Err(e) => Err(e.clone()),
            };
            // The last list's, rather than none.
            let (commands, note) = match commands {
                Ok(c) => (c, None),
                Err(e) => {
                    let kept = old
                        .filter(|_| old_commands)
                        .map(|(_, rest)| commands_of(rest));
                    let note = commands_note(&e, kept.is_some());
                    (kept, Some(note))
                }
            };
            let packed = File::open(&json).map_err(|e| e.to_string())?;
            let lines = read_packages(packed, commands.as_ref(), UNPACKED_MAX)?;
            if lines.is_empty() {
                return Err("the list came back empty".to_string());
            }
            // Without new commands, the next update tries for them again.
            let mut text = head_line(&channel, commands.is_some(), &stamp(note.is_none()));
            text.push('\n');
            for l in &lines {
                text.push_str(l);
                text.push('\n');
            }
            let mut l = save(&file, text)?;
            l.note = note;
            Ok(l)
        })();
        for p in [&json, &idx] {
            let _ = std::fs::remove_file(p);
        }
        made
    }
}

/// Whether the list here (`head`, its first line) is the latest there
/// is: of the same channel, stamped with when the server made what it has
/// now (`latest`). Or, when GitHub didn't say about commands
/// (`index_unasked`), its packages (`made`) still are. A server that
/// doesn't say when it made the packages can't vouch for any list.
fn up_to_date(head: &str, channel: &str, latest: &str, made: &str, index_unasked: bool) -> bool {
    let field = |n: usize| head.split('\t').nth(n);
    let stamp = field(4);
    let packages_same = stamp.is_some_and(|s| s.starts_with(&format!("{made} ")));
    !made.is_empty()
        && field(1) == Some(channel)
        && (stamp == Some(latest) || index_unasked && packages_same)
}

/// What to say when the commands couldn't be had, and whether the last
/// list's were kept.
fn commands_note(why: &str, kept: bool) -> String {
    match kept {
        true => format!("the commands are the last list's: {why}"),
        false => format!("no commands to search: {why}"),
    }
}

/// The commands of each package in a list's lines.
fn commands_of(lines: &str) -> Commands {
    lines
        .lines()
        .map(Package::parse)
        .filter(|p| !p.main.is_empty() || !p.commands.is_empty())
        .map(|p| (p.attr.to_string(), p.commands().map(String::from).collect()))
        .collect()
}

/// Removes what downloads stopped partway left (`packages.<pid>.part`),
/// when older than `age`: no download takes that long, so none is under way.
fn tidy(dir: &Path, age: std::time::Duration) {
    let Ok(all) = std::fs::read_dir(dir) else {
        return;
    };
    for e in all.flatten() {
        let name = e.file_name();
        let ours = name
            .to_str()
            .and_then(|n| n.strip_suffix(".part"))
            .and_then(|n| n.rsplit_once('.'))
            .is_some_and(|(_, pid)| !pid.is_empty() && pid.bytes().all(|b| b.is_ascii_digit()));
        let meta = e.metadata().ok().filter(|m| m.is_file());
        let since = meta
            .and_then(|m| m.modified().ok())
            .and_then(|t| t.elapsed().ok());
        if ours && since.is_some_and(|s| s > age) {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

fn head_line(channel: &str, commands: bool, stamp: &str) -> String {
    let commands = if commands { "commands" } else { "" };
    format!("{MAGIC}\t{channel}\t{}\t{commands}\t{stamp}", now())
}

/// Whole or not at all.
fn save(file: &Path, text: String) -> Result<Packages, String> {
    let part = file.with_extension(format!("{}.part", std::process::id()));
    crate::dirs::write_whole(&part, file, |part| {
        File::create(part)?.write_all(text.as_bytes())
    })
    .map_err(|e| format!("couldn't save the list: {e}"))?;
    crate::installed::forget_old_names();
    Packages::new(text).ok_or_else(|| "the list made no sense".into())
}

/// The nixpkgs this machine's commands mean by "nixpkgs", best guess first.
fn channels(nixos: bool) -> Vec<String> {
    let release = std::fs::read_to_string("/etc/os-release").unwrap_or_default();
    let version = release.lines().find_map(|l| l.strip_prefix("VERSION_ID="));
    match version.map(|v| v.trim_matches('"')) {
        // A version still in the making has no channel of its own.
        Some(v) if nixos => vec![format!("nixos-{v}"), "nixos-unstable".into()],
        _ => vec!["nixpkgs-unstable".into()],
    }
}

/// "aarch64-linux", as Nix calls this kind of machine.
fn platform() -> String {
    let os = match std::env::consts::OS {
        "macos" => "darwin",
        os => os,
    };
    format!("{}-{os}", std::env::consts::ARCH)
}

fn index_url() -> String {
    format!(
        "https://github.com/nix-community/nix-index-database/releases/latest/download/index-{}-small",
        platform()
    )
}

struct There {
    bytes: u64,
    /// When it was made, in the server's words.
    when: String,
}

pub(crate) fn curl(args: &[&str]) -> Result<Vec<u8>, String> {
    let out = crate::children::output(&mut curl_command(args)).map_err(cannot_run_curl)?;
    if out.status.success() {
        return Ok(out.stdout);
    }
    Err(curl_failed(&out.stderr))
}

fn curl_command(args: &[&str]) -> Command {
    let mut cmd = Command::new("curl");
    cmd.args(args).stdin(std::process::Stdio::null());
    cmd
}

fn cannot_run_curl(e: std::io::Error) -> String {
    match e.kind() {
        std::io::ErrorKind::NotFound => "downloading takes curl, which isn't installed".into(),
        _ => format!("cannot run curl: {e}"),
    }
}

fn curl_failed(stderr: &[u8]) -> String {
    let said = String::from_utf8_lossy(stderr);
    let said = crate::roots::printable(said.trim().trim_start_matches("curl: "));
    format!("couldn't download: {said}")
}

/// Asks about a file without getting it. `None`: it isn't there. A server
/// that answers something else (busy, broken) is an error: that it has no
/// such file isn't known.
fn look(url: &str) -> Result<Option<There>, String> {
    let out = curl(&["-sSIL", "--proto", "=https", "--max-time", "20", url])?;
    headers(&String::from_utf8_lossy(&out)).map_err(|status| {
        let host = url.split('/').nth(2).unwrap_or(url);
        crate::roots::printable(&format!("{host} answered {status}"))
    })
}

/// The last answer's, after redirects; `Err` with its status when it's
/// neither the file nor a plain "there's none".
fn headers(text: &str) -> Result<Option<There>, String> {
    let mut status = None;
    let mut there = There {
        bytes: 0,
        when: String::new(),
    };
    for line in text.lines() {
        if line.starts_with("HTTP/") {
            status = Some(
                line.split_whitespace()
                    .skip(1)
                    .collect::<Vec<_>>()
                    .join(" "),
            );
            there = There {
                bytes: 0,
                when: String::new(),
            };
        }
        if let Some((k, v)) = line.split_once(':') {
            match k.to_ascii_lowercase().as_str() {
                "content-length" => there.bytes = v.trim().parse().unwrap_or(0),
                "last-modified" => there.when = v.trim().to_string(),
                _ => {}
            }
        }
    }
    let status = status.ok_or("no answer")?;
    match status.split_whitespace().next().unwrap_or_default() {
        "200" => Ok(Some(there)),
        // Some file hosts say "forbidden" for a file that isn't there.
        "403" | "404" | "410" => Ok(None),
        _ => Err(status),
    }
}

/// Downloads to a file. nix-trek writes it, not curl, so a full disk or a
/// folder it may not write to is said in words.
fn get(url: &str, to: &Path) -> Result<(), String> {
    let cannot_write = |e: std::io::Error| {
        let dir = to.parent().unwrap_or(to);
        format!("couldn't save the list in {}: {e}", dir.display())
    };
    let mut file = File::create(to).map_err(cannot_write)?;
    // Gives up when nothing comes for half a minute, however slow the rest.
    let mut child = curl_command(&[
        "-sSfL",
        "--proto",
        "=https",
        "--connect-timeout",
        "20",
        "--speed-limit",
        "100",
        "--speed-time",
        "30",
        url,
    ])
    .stdout(std::process::Stdio::piped())
    .stderr(std::process::Stdio::piped())
    .spawn()
    .map_err(cannot_run_curl)?;
    let _tracked = crate::children::track(&child);
    let poured = pour(child.stdout.take().expect("piped"), &mut file);
    if let Err(Spill::Writing(e)) = poured {
        let _ = child.kill();
        let _ = child.wait();
        return Err(cannot_write(e));
    }
    let out = child.wait_with_output().map_err(cannot_run_curl)?;
    if !out.status.success() {
        return Err(curl_failed(&out.stderr));
    }
    poured.map_err(|e| match e {
        Spill::Reading(e) => format!("couldn't download: {e}"),
        Spill::Writing(e) => cannot_write(e),
    })
}

/// Which side of a copy failed.
#[derive(Debug)]
enum Spill {
    Reading(std::io::Error),
    Writing(std::io::Error),
}

/// Copies all of `from` into `to`.
fn pour(mut from: impl Read, mut to: impl Write) -> Result<(), Spill> {
    let mut buf = vec![0; 64 * 1024];
    loop {
        let n = match from.read(&mut buf) {
            Ok(0) => return to.flush().map_err(Spill::Writing),
            Ok(n) => n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(Spill::Reading(e)),
        };
        to.write_all(&buf[..n]).map_err(Spill::Writing)?;
    }
}

// --- reading what came ----------------------------------------------------------------

type Commands = HashMap<String, Vec<String>>;

#[derive(Deserialize)]
struct Entry {
    #[serde(default)]
    pname: String,
    #[serde(default)]
    version: String,
    #[serde(default)]
    meta: Meta,
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct Meta {
    description: serde_json::Value,
    main_program: serde_json::Value,
    platforms: serde_json::Value,
    bad_platforms: serde_json::Value,
    broken: serde_json::Value,
    insecure: serde_json::Value,
    unfree: serde_json::Value,
}

/// The most `packages.json` may unpack to: it's about 422 MB, and over
/// twice that is surely wrong (and would only fill memory).
const UNPACKED_MAX: u64 = 1 << 30;

/// The 400 MB of `packages.json`, read as it unpacks and never held whole,
/// nor past `max` bytes.
fn read_packages(
    packed: impl Read,
    commands: Option<&Commands>,
    max: u64,
) -> Result<Vec<String>, String> {
    struct List<'c>(&'c Option<&'c Commands>);
    impl<'de> serde::de::DeserializeSeed<'de> for List<'_> {
        type Value = Vec<String>;
        fn deserialize<D: serde::Deserializer<'de>>(self, d: D) -> Result<Vec<String>, D::Error> {
            d.deserialize_map(self)
        }
    }
    impl<'de> Visitor<'de> for List<'_> {
        type Value = Vec<String>;
        fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
            f.write_str("packages")
        }
        fn visit_map<M: MapAccess<'de>>(self, mut m: M) -> Result<Vec<String>, M::Error> {
            let platform = platform();
            let mut out = Vec::new();
            while let Some((attr, e)) = m.next_entry::<String, Entry>()? {
                let has = self.0.and_then(|c| c.get(&attr));
                if plain_attr(&attr) {
                    out.push(line(&attr, &e, has, &platform));
                }
            }
            Ok(out)
        }
    }
    struct Top<'c>(Option<&'c Commands>);
    impl<'de> Visitor<'de> for Top<'_> {
        type Value = Vec<String>;
        fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
            f.write_str("a list of packages")
        }
        fn visit_map<M: MapAccess<'de>>(self, mut m: M) -> Result<Vec<String>, M::Error> {
            let mut out = Vec::new();
            while let Some(key) = m.next_key::<String>()? {
                if key == "packages" {
                    out = m.next_value_seed(List(&self.0))?;
                } else {
                    m.next_value::<serde::de::IgnoredAny>()?;
                }
            }
            Ok(out)
        }
    }
    let open = brotli_decompressor::Decompressor::new(BufReader::new(packed), 64 * 1024);
    let mut open = open.take(max);
    let mut json =
        serde_json::Deserializer::from_reader(BufReader::with_capacity(1 << 20, &mut open));
    let read = serde::Deserializer::deserialize_map(&mut json, Top(commands));
    read.map_err(|e| match open.limit() {
        0 => format!(
            "couldn't read the list: it unpacks to over {}",
            crate::format::bytes(max)
        ),
        _ => format!("couldn't read the list: {e}"),
    })
}

/// Whether a name is one that nixpkgs uses, and so safe to put in a
/// command: the list comes off the internet.
fn plain_attr(attr: &str) -> bool {
    let ok = |c: char| c.is_ascii_alphanumeric() || "_-.+@'\"".contains(c);
    !attr.is_empty() && !attr.starts_with('-') && attr.chars().all(ok)
}

/// `a."b.c".d` → `a`, `"b.c"`, `d`.
pub fn attr_parts(attr: &str) -> Vec<&str> {
    attr_split(attr).collect()
}

/// `attr_parts`, one at a time.
fn attr_split(attr: &str) -> impl Iterator<Item = &str> {
    let mut quoted = false;
    let dot = move |c: char| {
        quoted ^= c == '"';
        c == '.' && !quoted
    };
    attr.split(dot)
}

/// One package, as the cache keeps it.
fn line(attr: &str, e: &Entry, commands: Option<&Vec<String>>, platform: &str) -> String {
    // Tabs and lines are what holds the file together.
    let clean = |s: &str| {
        let words: Vec<&str> = s.split_whitespace().collect();
        crate::roots::printable(&words.join(" "))
    };
    let main = e.meta.main_program.as_str().unwrap_or("");
    let others: Vec<&str> = commands
        .into_iter()
        .flatten()
        .map(|c| c.as_str())
        // Off the internet too: one with a space, an escape or a mark that
        // turns text around in it is no command anyone types.
        .filter(|c| *c != main && !c.contains(char::is_whitespace))
        .filter(|c| crate::roots::printable(c) == *c)
        .collect();
    let mut flags = String::new();
    let is = |v: &serde_json::Value| v.as_bool() == Some(true);
    for (v, f) in [
        (&e.meta.unfree, 'u'),
        (&e.meta.broken, 'b'),
        (&e.meta.insecure, 'i'),
    ] {
        if is(v) {
            flags.push(f);
        }
    }
    let made_for = e.meta.platforms.as_array();
    let not_for = e.meta.bad_platforms.as_array();
    if made_for.is_some_and(|all| {
        // Some are named in a way only Nix can tell.
        all.iter().all(|p| p.is_string()) && !all.iter().any(|p| p.as_str() == Some(platform))
    }) || not_for.is_some_and(|all| all.iter().any(|p| p.as_str() == Some(platform)))
    {
        flags.push('p');
    }
    [
        clean(attr),
        clean(&e.pname),
        clean(&e.version),
        clean(main),
        others.join(" "),
        flags,
        clean(e.meta.description.as_str().unwrap_or("")),
    ]
    .join("\t")
}

/// nix-index's file: zstd over entries like `31120x NUL n /bin/psql LF`,
/// where `n` changes how much of the path before is shared, and one `p`
/// entry after each package's files saying which package that was.
fn read_index(mut f: impl Read) -> Result<Commands, String> {
    let bad = |s: &str| format!("couldn't read the list of commands: {s}");
    let mut head = [0; 12];
    f.read_exact(&mut head).map_err(|e| bad(&e.to_string()))?;
    if &head[..4] != b"NIXI" || head[4..] != 1u64.to_le_bytes() {
        return Err(bad("it's a newer kind"));
    }
    let open = ruzstd::decoding::StreamingDecoder::new(BufReader::new(f))
        .map_err(|e| bad(&e.to_string()))?;
    let mut data = Vec::new();
    // A hundred times what it is today is surely wrong.
    open.take(1 << 30)
        .read_to_end(&mut data)
        .map_err(|e| bad(&e.to_string()))?;
    entries(&data).ok_or_else(|| bad("it's damaged"))
}

fn entries(data: &[u8]) -> Option<Commands> {
    #[derive(Deserialize)]
    struct StorePath {
        origin: Origin,
    }
    #[derive(Deserialize)]
    struct Origin {
        attr: String,
        #[serde(default)]
        toplevel: bool,
    }
    let mut out: BTreeMap<String, HashSet<String>> = BTreeMap::new();
    let mut here: Vec<String> = Vec::new();
    let (mut last, mut shared): (Vec<u8>, isize) = (Vec::new(), 0);
    let mut rest = data;
    while !rest.is_empty() {
        let nul = rest.iter().position(|&b| b == 0)?;
        let what = &rest[..nul];
        rest = &rest[nul + 1..];
        let (&b, r) = rest.split_first()?;
        rest = r;
        shared += if b == 0x80 {
            let (two, r) = rest.split_at_checked(2)?;
            rest = r;
            i16::from_be_bytes([two[0], two[1]]) as isize
        } else {
            (b as i8) as isize
        };
        let end = rest.iter().position(|&b| b == b'\n')?;
        let keep = usize::try_from(shared).ok().filter(|&n| n <= last.len())?;
        last.truncate(keep);
        last.extend_from_slice(&rest[..end]);
        rest = &rest[end + 1..];
        if what == b"p" {
            let files = std::mem::take(&mut here);
            let p: StorePath = serde_json::from_slice(&last).ok()?;
            if p.origin.toplevel {
                out.entry(p.origin.attr).or_default().extend(files);
            }
        } else if matches!(what.last(), Some(b'x' | b's'))
            && let Some(name) = last.strip_prefix(b"/bin/")
            && let Ok(name) = std::str::from_utf8(name)
            // Wrapped programs leave `.foo-wrapped` behind.
            && !name.starts_with('.')
            && !name.contains('/')
        {
            here.push(name.to_string());
        }
    }
    let sorted = |s: HashSet<String>| {
        let mut v: Vec<String> = s.into_iter().collect();
        v.sort_unstable();
        v
    };
    Some(out.into_iter().map(|(k, v)| (k, sorted(v))).collect())
}

impl Packages {
    /// A handful of packages, for tests.
    pub fn sample() -> Packages {
        let text = [
            head_line("nixos-25.11", true, ""),
            "postgresql\tpostgresql\t18.7\tpsql\tpg_dump pg_isready\t\tPowerful, open source object-relational database system".into(),
            "postgresql_17\tpostgresql\t17.12\tpsql\tpg_dump pg_isready\t\tPowerful, open source object-relational database system".into(),
            "python312Packages.requests\trequests\t2.32.5\t\t\t\tHTTP library for Python".into(),
            "python313Packages.requests\trequests\t2.32.5\t\t\t\tHTTP library for Python".into(),
            "python3Minimal\tpython3-minimal\t3.13.12\tpython3.13\t\t\tHigh-level dynamically-typed programming language".into(),
            "e2fsprogs\te2fsprogs\t1.47.3\t\tbadblocks e2fsck mke2fs\t\tTools for creating and checking ext2/ext3/ext4 filesystems".into(),
            "vimpager\tvimpager\t2.06\t\tvimcat vimpager\t\tUse Vim as PAGER".into(),
            "ripgrep\tripgrep\t15.1.0\trg\t\t\tUtility that combines the usability of The Silver Searcher with the raw speed of grep, to search recursively".into(),
            "vscode\tvscode\t1.107.0\tcode\t\tu\tCode editor developed by Microsoft".into(),
            "xnest\txnest\t1.0\t\t\tp\tOnly for other machines".into(),
        ];
        let text = text.join("\n") + "\n";
        Packages::new(text).expect("well formed")
    }

    /// A list of these lines (attr, name, version, main command, others,
    /// flags, what it's for; by tabs), for tests.
    pub fn of(lines: &[&str]) -> Packages {
        let head = head_line("nixos-25.11", true, "");
        Packages::new(format!("{head}\n{}\n", lines.join("\n"))).expect("well formed")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list() -> Packages {
        Packages::sample()
    }

    fn found(q: &str) -> Vec<(String, Why)> {
        let l = list();
        let (hits, _) = l.search(q, 10);
        hits.into_iter()
            .map(|h| (l.get(h.index).attr.to_string(), h.why))
            .collect()
    }

    fn names(q: &str) -> Vec<String> {
        found(q).into_iter().map(|f| f.0).collect()
    }

    #[test]
    fn a_list_is_got_again_unless_the_server_vouches_for_it() {
        let when = "Tue, 16 Dec 2026 10:00:00 GMT";
        let latest = format!("{when} Mon, 15 Dec 2026 09:00:00 GMT");
        let head = head_line("nixos-25.11", true, &latest);
        let fresh = |channel: &str, latest: &str, made: &str, unasked: bool| {
            up_to_date(&head, channel, latest, made, unasked)
        };
        assert!(fresh("nixos-25.11", &latest, when, false));
        // Newer commands, or another channel.
        assert!(!fresh("nixos-25.11", &format!("{when} later"), when, false));
        assert!(!fresh("nixos-unstable", &latest, when, false));
        // GitHub didn't answer: the same packages will do.
        assert!(fresh("nixos-25.11", &format!("{when} "), when, true));
        assert!(!fresh("nixos-25.11", "later ", "later", true));
        // A server that says nothing of when it made the list.
        let head = head_line("nixos-25.11", true, " ");
        assert!(!up_to_date(&head, "nixos-25.11", " ", "", false));
        assert!(!up_to_date(&head, "nixos-25.11", " ", "", true));
    }

    /// Searching on several threads finds what one does, in its order:
    /// each package is looked at apart from the others.
    #[test]
    fn a_search_split_between_threads_finds_what_one_does() {
        let sample = list();
        let mut lines = Vec::new();
        for k in 0..2100 {
            for i in 0..sample.len() {
                let line = sample.line(i);
                // Each copy its own attribute, some in a set.
                let (attr, rest) = line.split_once('\t').unwrap();
                lines.push(match k % 3 {
                    0 => format!("{attr}{k}\t{rest}"),
                    1 => format!("set{k}.{attr}\t{rest}"),
                    _ => line.to_string(),
                });
            }
        }
        let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
        let big = Packages::of(&lines);
        assert!(big.len() > 20_000, "{}", big.len());
        for q in ["r", "rg", "code editor", "postgresql 17", "zz"] {
            for limit in [10, 100_000] {
                let one = big.search_on(q, limit, 1);
                for threads in [2, 3, 7] {
                    assert_eq!(
                        big.search_on(q, limit, threads),
                        one,
                        "{q} {limit} {threads}"
                    );
                }
                assert_eq!(big.search(q, limit), one, "{q} {limit}");
            }
        }
    }

    #[test]
    fn the_likeliest_comes_first() {
        // The plain name before a version of it, and a library last.
        assert_eq!(names("postgresql")[..2], ["postgresql", "postgresql_17"]);
        // Of two alike, the Python that python3Packages means.
        assert_eq!(
            names("requests"),
            ["python313Packages.requests", "python312Packages.requests"]
        );
        // By command: the main one, or any.
        let c = |s: &str| Why::Command(s.into());
        assert_eq!(found("rg")[0], ("ripgrep".into(), c("rg")));
        assert_eq!(
            found("pg_isready")[0],
            ("postgresql".into(), c("pg_isready"))
        );
        assert_eq!(found("PG_ISREADY")[0].0, "postgresql");
        // By what it's for, every word of it.
        assert_eq!(
            found("search recursively"),
            [("ripgrep".into(), Why::About)]
        );
        assert!(names("zzz").is_empty());
        let pasted = format!("/nix/store/{}-ripgrep/bin/rg", "a".repeat(32));
        assert_eq!(names(&pasted), ["ripgrep"]);
        assert!(names(" ").is_empty());
        // A version is not a name.
        assert!(names("17.12").is_empty());
    }

    #[test]
    fn names_as_people_write_them() {
        assert_eq!(
            names("python3Packages.requests"),
            ["python313Packages.requests"]
        );
        assert_eq!(
            names("pythonPackages.requests")[0],
            "python313Packages.requests"
        );
        for q in ["pkgs.ripgrep", "nixpkgs#ripgrep", "nixpkgs.ripgrep"] {
            assert_eq!(names(q), ["ripgrep"], "{q}");
        }
        // Without python3 or python3Minimal: the newest set.
        let r = |set: &str| format!("{set}.requests\trequests\t2.32.5\t\t\t\t");
        let l = Packages::of(&[&r("python313Packages"), &r("python314Packages")]);
        assert_eq!(l.python.as_deref(), Some("python314packages."));
        let l = Packages::of(&[
            &r("python313Packages"),
            &r("python314Packages"),
            "python3\tpython3\t3.13.12\tpython3\t\t\t",
        ]);
        assert_eq!(l.python.as_deref(), Some("python313packages."));
    }

    #[test]
    fn a_name_with_its_version() {
        assert_eq!(names("ripgrep 15"), ["ripgrep"]);
        assert_eq!(names("15.1 ripgrep"), ["ripgrep"]);
        // As the store spells it.
        assert_eq!(names("ripgrep-15.1.0"), ["ripgrep"]);
        assert!(names("ripgrep 1").is_empty());
        assert!(names("ripgrep 16").is_empty());
        assert_eq!(names("postgresql 17"), ["postgresql_17"]);
        assert_eq!(names("postgresql 18.7"), ["postgresql"]);
    }

    #[test]
    fn capitals_with_accents_match() {
        let l = Packages::of(&["love\tlove\t11.5\tlove\t\t\tGames built with LÖVE"]);
        for q in ["LÖVE", "löve", "Löve"] {
            assert_eq!(l.search(q, 10).1, 1, "{q}");
        }
    }

    #[test]
    fn limits_keep_the_best() {
        let l = list();
        let (hits, total) = l.search("p", 1);
        assert!(total > 1);
        assert_eq!(hits.len(), 1);
    }

    #[test]
    fn packages_json_becomes_lines() {
        let json = r#"{"version": 2, "packages": {
            "vscode": {"pname": "vscode", "version": "1.1", "name": "x", "system": "y",
              "meta": {"description": "Code\teditor\nby M", "mainProgram": "code",
                       "unfree": true, "platforms": ["z80-cpm"], "maintainers": [{"a": 1}]}},
            "odd": {"meta": {"description": null, "platforms": [{"k": 1}]}},
            "imv": {"meta": {"platforms": ["aarch64-darwin", "aarch64-linux"],
                             "badPlatforms": ["aarch64-darwin"]}}
        }}"#;
        // brotli has no compressor here: read the JSON through the same door.
        let mut d = serde_json::Deserializer::from_str(json);
        let v = serde_json::Value::deserialize(&mut d).unwrap();
        let entry =
            |a: &str| -> Entry { serde_json::from_value(v["packages"][a].clone()).unwrap() };
        let commands = vec!["code".to_string(), "code-tunnel".to_string()];
        let l = line("vscode", &entry("vscode"), Some(&commands), "aarch64-linux");
        let p = Package::parse(&l);
        assert_eq!(p.about, "Code editor by M");
        assert_eq!(p.commands().collect::<Vec<_>>(), ["code", "code-tunnel"]);
        assert!(p.unfree() && p.elsewhere() && !p.broken());
        let l = line("odd", &entry("odd"), None, "aarch64-linux");
        assert!(!Package::parse(&l).elsewhere());
        // Named, and then ruled out.
        let imv =
            |platform| Package::parse(&line("imv", &entry("imv"), None, platform)).elsewhere();
        assert!(imv("aarch64-darwin") && !imv("aarch64-linux"));
    }

    #[test]
    fn a_download_given_up_leaves_nothing() {
        let dir = std::env::temp_dir().join(format!("trek-abandon-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let parts = vec![dir.join("packages.1.part"), dir.join("commands.1.part")];
        std::fs::write(&parts[0], "half").unwrap();
        let f = Fetch::default();
        *f.parts.lock().unwrap() = parts;
        f.abandon();
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn what_a_stopped_download_left_is_tidied() {
        let dir = std::env::temp_dir().join(format!("trek-parts-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let names = [
            "packages.123.part",
            "commands.123.part",
            "packages-1.123.part",
            "packages-1.tsv",
            "origins-5.json",
            "notes.part",
        ];
        for n in names {
            std::fs::write(dir.join(n), "x").unwrap();
        }
        // Not yet old enough: one may be under way.
        tidy(&dir, std::time::Duration::from_secs(3600));
        assert!(dir.join("packages.123.part").exists());
        tidy(&dir, std::time::Duration::ZERO);
        let mut left: Vec<String> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        left.sort();
        assert_eq!(left, ["notes.part", "origins-5.json", "packages-1.tsv"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_download_that_cant_be_saved_says_why() {
        // Where nothing can be written, before anything is asked of anyone.
        let e = get(
            "https://example.invalid/x",
            Path::new("/nonexistent-dir/x.part"),
        )
        .unwrap_err();
        assert!(
            e.starts_with("couldn't save the list in /nonexistent-dir: "),
            "{e}"
        );
        // A disk that fills up is the writing's fault, not the download's.
        struct Full;
        impl Write for Full {
            fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
                Err(std::io::Error::from_raw_os_error(28))
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        assert!(matches!(pour(&b"data"[..], Full), Err(Spill::Writing(_))));
        let mut got = Vec::new();
        pour(&b"data"[..], &mut got).unwrap();
        assert_eq!(got, b"data");
    }

    #[test]
    fn a_list_that_unpacks_to_too_much_is_refused() {
        // brotli of a 5,088-byte packages.json: one package, a long description.
        let packed: &[u8] = &[
            0xd1, 0xf8, 0x9e, 0x00, 0xe6, 0x38, 0xb0, 0x63, 0xc8, 0x1f, 0x20, 0x0e, 0x06, 0xed,
            0xdb, 0x52, 0x04, 0x6e, 0x2f, 0x41, 0x62, 0xf0, 0xb2, 0x4f, 0x87, 0x05, 0x6a, 0x72,
            0x0b, 0x58, 0xff, 0x96, 0xfc, 0x3c, 0x0b, 0xa4, 0x44, 0x22, 0xb0, 0xdc, 0xc6, 0x96,
            0xc7, 0x21, 0xed, 0x0a, 0x3b, 0xde, 0x6a, 0xa9, 0x5b, 0x5b, 0xb8, 0xa1, 0x73, 0x8d,
            0x6c, 0x74, 0x58, 0x0a, 0x4e, 0x3c, 0x74, 0xb0, 0x78, 0x0f, 0x69, 0xf4, 0x41, 0x0b,
            0x00, 0xd7, 0x00,
        ];
        let lines = read_packages(packed, None, 1 << 20).unwrap();
        assert_eq!(lines.len(), 1);
        assert!(lines[0].starts_with("hello\thello\t1\t"));
        let e = read_packages(packed, None, 4096).unwrap_err();
        assert!(e.contains("unpacks to over 4.0 KiB"), "{e}");
    }

    #[test]
    fn a_lists_commands_can_be_kept_for_the_next() {
        let e: Entry = serde_json::from_str(r#"{"meta": {"mainProgram": "psql"}}"#).unwrap();
        let all = vec!["psql".to_string(), "pg_isready".to_string()];
        let lines = [
            line("postgresql", &e, Some(&all), "x"),
            line(
                "hello",
                &Entry::deserialize(serde_json::json!({})).unwrap(),
                None,
                "x",
            ),
        ]
        .join("\n");
        let kept = commands_of(&lines);
        assert_eq!(kept.len(), 1);
        assert_eq!(kept["postgresql"], all);
        // Made again with them, the line is the same.
        assert_eq!(
            line("postgresql", &e, kept.get("postgresql"), "x"),
            lines.lines().next().unwrap()
        );
    }

    #[test]
    fn strange_names_are_kept_out_of_commands() {
        assert!(plain_attr("aroccPackages.\"0-unstable-2026-04-02\""));
        assert!(plain_attr("python3Packages.requests"));
        for bad in ["", "a b", "a;rm", "$(x)", "a\x1b[0m", "--expr", "a`b`"] {
            assert!(!plain_attr(bad), "{bad:?}");
        }
        assert_eq!(attr_parts("a.\"b.c\".d"), ["a", "\"b.c\"", "d"]);
    }

    #[test]
    fn index_entries_unfold() {
        let mut d: Vec<u8> = Vec::new();
        let mut put = |what: &str, diff: &[u8], tail: &str| {
            d.extend(what.as_bytes());
            d.push(0);
            d.extend(diff);
            d.extend(tail.as_bytes());
            d.push(b'\n');
        };
        put("10x", &[0], "/bin/psql");
        // Shares "/bin/p": six more than before.
        put("11x", &[6], "g_isready");
        put("5r", &[0xff], "README");
        put(
            "p",
            &[0x80, 0xff, 0xfb],
            r#"{"origin":{"attr":"postgresql","toplevel":true}}"#,
        );
        put("1x", &[0], "/bin/inner");
        put(
            "p",
            &[0],
            r#"{"origin":{"attr":"hidden","toplevel":false}}"#,
        );
        let e = entries(&d).unwrap();
        assert_eq!(e.len(), 1);
        assert_eq!(e["postgresql"], ["pg_isready", "psql"]);
        // Cut short, or pointing before the start: no, rather than a guess.
        assert!(entries(&d[..d.len() - 3]).is_none());
        assert!(entries(b"1x\0\x05/bin/a\n").is_none());
    }

    #[test]
    fn headers_are_the_last_answers() {
        let t = "HTTP/2 302\r\ncontent-length: 5\r\n\r\nHTTP/2 200\r\nContent-Length: 42\r\nlast-modified: Wed\r\n";
        let h = headers(t).unwrap().unwrap();
        assert_eq!((h.bytes, h.when.as_str()), (42, "Wed"));
        assert!(
            headers("HTTP/2 404\r\ncontent-length: 5\r\n")
                .unwrap()
                .is_none()
        );
        assert!(headers("HTTP/1.1 403 Forbidden\r\n").unwrap().is_none());
        // A server in trouble doesn't say there's no list.
        let busy = "HTTP/2 302\r\n\r\nHTTP/2 503\r\ncontent-length: 5\r\n";
        assert_eq!(headers(busy).err().as_deref(), Some("503"));
        assert_eq!(headers("").err().as_deref(), Some("no answer"));
    }

    #[test]
    fn an_old_list_says_so() {
        let mut l = list();
        assert!(!l.stale());
        l.checked = now() - 8 * 86_400;
        assert!(l.stale());
        assert!(Packages::new("something else\n".into()).is_none());
    }

    /// A list on disk, made up and damaged, searched for anything: no
    /// panic, and what a search finds is in the list.
    #[test]
    fn fuzzed_lists_search_safely() {
        use crate::fuzz::Rng;
        let good = list().text;
        let pieces = [
            "\t",
            "\n",
            "python3",
            "Packages.",
            "postgresql",
            "3.13",
            "u",
            "p",
        ];
        let queries = [
            "",
            "pg",
            "python3Packages.requests",
            "ripgrep-15.1.0",
            "3.1",
            "É",
            "a b",
        ];
        let mut rng = Rng::new(41);
        for _ in 0..3_000 {
            let text = match rng.below(3) {
                0 => rng.text(&pieces, 40),
                _ => rng.mutate(&good, &pieces),
            };
            let Some(l) = Packages::new(text) else {
                continue;
            };
            for _ in 0..3 {
                let q = match rng.below(2) {
                    0 => rng.pick(&queries).to_string(),
                    _ => rng.text(&pieces, 4),
                };
                let (hits, total) = l.search(&q, rng.below(5));
                assert!(hits.len() <= total, "{q:?}");
                for h in hits {
                    let p = l.get(h.index);
                    let _ = (p.warnings(), p.commands().count(), attr_parts(p.attr));
                }
            }
        }
    }

    /// A command whose name turns the text after it around is left out,
    /// as one with an escape in it is.
    #[test]
    fn a_command_that_turns_text_around_is_left_out() {
        let e: Entry = serde_json::from_value(serde_json::json!({"pname": "x"})).unwrap();
        let commands = vec!["ok".to_string(), "a\u{2066}b".into(), "c\u{1b}d".into()];
        let l = line("x", &e, Some(&commands), "x");
        assert_eq!(Package::parse(&l).commands().collect::<Vec<_>>(), ["ok"]);
    }

    /// What the internet says of a package becomes one line of seven
    /// fields, whatever is in it, and prints as text.
    #[test]
    fn fuzzed_packages_become_one_safe_line() {
        use crate::fuzz::{Rng, safe_to_print};
        let mut rng = Rng::new(42);
        for _ in 0..20_000 {
            let mut t = || rng.text(&["\t", "\n", " ", "x"], 6);
            let json = serde_json::json!({"pname": t(), "version": t(), "meta": {
                "description": t(), "mainProgram": t(), "platforms": [t()]}});
            let e: Entry = serde_json::from_value(json).unwrap();
            let commands = vec![t(), t()];
            let l = line(&t(), &e, Some(&commands), "x");
            assert_eq!(l.split('\t').count(), 7, "{l:?}");
            assert!(!l.contains('\n') && safe_to_print(&l), "{l:?}");
        }
    }

    /// nix-index's file, made up and damaged: commands or nothing, and in
    /// no more time than its size takes.
    #[test]
    fn fuzzed_indexes_unfold_safely() {
        use crate::fuzz::Rng;
        let mut good: Vec<u8> = Vec::new();
        for (what, diff, tail) in [
            ("10x", &[0u8][..], "/bin/psql"),
            ("11x", &[6], "g_isready"),
            (
                "p",
                &[0x80, 0xff, 0xfb],
                r#"{"origin":{"attr":"postgresql","toplevel":true}}"#,
            ),
        ] {
            good.extend(what.as_bytes());
            good.push(0);
            good.extend(diff);
            good.extend(tail.as_bytes());
            good.push(b'\n');
        }
        let mut rng = Rng::new(43);
        for _ in 0..20_000 {
            let mut d = good.clone();
            for _ in 0..1 + rng.below(4) {
                let at = rng.below(d.len() + 1);
                match rng.below(3) {
                    0 if at < d.len() => d[at] = rng.u64() as u8,
                    1 => d.insert(at, rng.u64() as u8),
                    _ => d.truncate(at),
                }
            }
            let _ = entries(&d);
        }
        // Each entry adds to the path before it, and each package's entry
        // is read from it: a path that only grows.
        let mut d: Vec<u8> = Vec::new();
        for _ in 0..20_000 {
            d.extend(b"p\0\x00");
            d.extend(&[b'a'; 64]);
            d.push(b'\n');
        }
        crate::fuzz::within(2, "a path that grows", || entries(&d));
    }

    #[test]
    fn fuzzed_headers_read_safely() {
        let mut rng = crate::fuzz::Rng::new(44);
        let good = "HTTP/2 302\r\ncontent-length: 5\r\n\r\nHTTP/2 200\r\nContent-Length: 42\r\nlast-modified: Wed\r\n";
        for _ in 0..20_000 {
            let _ = headers(&rng.mutate(good, &["HTTP/", ":", "\r\n", "200", "content-length"]));
        }
    }
}
