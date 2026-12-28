//! What your NixOS config says: what each of your files sets, what that is
//! normally, and what NixOS says it's for.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use serde::{Deserialize, Serialize};

use crate::format::plural;
use crate::installed::{Config, Reader, explain};
use crate::roots::{Context, printable, tilde};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct YourConfig {
    /// In the order NixOS reads them, the one you start from first.
    pub files: Vec<File>,
    /// The options they set, by name.
    pub options: BTreeMap<String, Meaning>,
    /// What isn't here.
    pub missing: Vec<Missing>,
    /// Why part of it can't be read, when the rest can: `missing` says
    /// which part.
    pub problem: Option<String>,
    /// Which of a flake's machines this is: the one named, the host's, or a
    /// flake's only one when none was named. `None` without a flake.
    pub machine: Option<String>,
    /// Only what the files say, read before Nix has (`written`): names,
    /// lines and values as written; nothing of what they come to.
    #[serde(skip)]
    pub written_only: bool,
    /// Kept from an earlier run (`kept`): the settings an edit since may
    /// have changed, by file and place. `None` for a reading made now.
    #[serde(skip)]
    pub edited: Option<std::collections::HashSet<(usize, usize)>>,
    /// When reading it began and ended: a file changed in between may have
    /// been read as it was before.
    #[serde(skip)]
    pub began: Option<SystemTime>,
    #[serde(skip)]
    pub ended: Option<SystemTime>,
}

/// What a config can have that isn't read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Missing {
    /// Settings written straight into flake.nix.
    FlakeNix,
    /// Home Manager's files, when it isn't a part of this config.
    HomeManager,
    /// What settings come to, and so which seem to do nothing, and what
    /// they are normally unless NixOS's text says: when only what's written
    /// could be read.
    Values,
}

impl Missing {
    pub fn describe(&self) -> &'static str {
        match self {
            Missing::FlakeNix => "anything set in flake.nix itself",
            Missing::HomeManager => "what Home Manager sets",
            Missing::Values => "what each setting comes to, and so which seem to do nothing",
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct File {
    /// "hosts/me.nix", from the config's folder.
    pub name: String,
    /// Where to edit it.
    pub path: PathBuf,
    /// In the order they are written.
    pub settings: Vec<Setting>,
    /// What's in it, and when it was last changed.
    #[serde(skip)]
    pub text: String,
    #[serde(skip)]
    changed: Option<SystemTime>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Setting {
    /// `users.users.me.extraGroups`.
    pub name: String,
    /// Whose Home Manager sets it; `None` for NixOS.
    #[serde(default)]
    pub home: Option<String>,
    /// The option it's part of: `users.users`.
    pub option: Option<String>,
    /// The option whose description is about it: its own option's, or one
    /// of that option's own (`users.users.<name>.extraGroups`). `None` when
    /// only the option it's part of is known.
    #[serde(default)]
    pub described_by: Option<String>,
    pub line: Option<u32>,
    pub value: Value,
    /// False inside an `if` that doesn't hold.
    pub on: bool,
    /// How hard it insists: 50 for `mkForce`, 1000 for `mkDefault`.
    pub force: Option<i64>,
    /// Nix names the file it's in. It doesn't for a module handed over
    /// without a file of its own.
    #[serde(skip_serializing)]
    pub sure: bool,
    /// What this line says is what the option is when nobody sets it, as
    /// Nix compares them (not their text, which can be alike when they
    /// aren't).
    #[serde(default, skip_serializing)]
    pub same: bool,
    /// Why it does nothing, if it doesn't.
    #[serde(skip_deserializing)]
    pub idle: Option<Idle>,
    /// It's set to what it would be anyway.
    #[serde(skip_deserializing)]
    pub as_normal: bool,
    /// A list written out in its file: the line of each thing in it, as
    /// far as `value.items` goes. Empty when the list is built otherwise.
    #[serde(skip_deserializing, skip_serializing_if = "Vec::is_empty")]
    pub item_lines: Vec<u32>,
}

/// Why a setting does nothing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Idle {
    /// It's inside an `if` that doesn't hold.
    NotNow,
    /// These files insist more.
    Overruled(Vec<String>),
    /// This switch is off, and it's about what that switches on.
    Off(String),
}

impl Idle {
    /// In a few words.
    pub fn short(&self) -> String {
        match self {
            Idle::NotNow => "its `if` isn't true".into(),
            Idle::Overruled(by) => match by.as_slice() {
                [] => "overruled".into(),
                [one] => format!("overruled by {one}"),
                _ => format!("overruled by {} files", by.len()),
            },
            // The end of it tells, and fits.
            Idle::Off(switch) => {
                let parts: Vec<&str> = switch.rsplitn(3, '.').collect();
                match parts.as_slice() {
                    [enable, what, ..] => format!("{what}.{enable} is off"),
                    _ => format!("{switch} is off"),
                }
            }
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "Whole")]
pub struct Value {
    /// "bool", "string", "list", "package"…
    pub kind: String,
    pub text: String,
    /// A list's, or its first ones.
    pub items: Vec<String>,
    /// How many lines it has, if `text` is only its beginning.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lines: Option<usize>,
}

/// A value as Nix gives it, whole.
#[derive(Deserialize)]
struct Whole {
    kind: String,
    text: String,
    items: Vec<String>,
}

/// As much of a value as is worth showing.
const SHOWN: usize = 300;

impl Value {
    /// A file of yours (`./motd.txt`) is read from the copy of your
    /// config in the store: it goes by its name in your config instead.
    fn name_files(&mut self, root: &str) {
        if root.is_empty() {
            return;
        }
        let root = format!("{root}/");
        for t in std::iter::once(&mut self.text).chain(&mut self.items) {
            if let Some(rest) = t.strip_prefix(&root) {
                *t = rest.to_string();
            }
        }
    }
}

impl From<Whole> for Value {
    fn from(w: Whole) -> Value {
        let cut = |s: &str| s.chars().take(SHOWN).collect::<String>();
        let long = w.text.chars().nth(SHOWN).is_some();
        Value {
            lines: long.then(|| w.text.trim_end_matches('\n').lines().count()),
            text: cut(&w.text),
            items: w.items.iter().map(|i| cut(i)).collect(),
            kind: w.kind,
        }
    }
}

/// What NixOS says of an option.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Meaning {
    #[serde(skip_serializing)]
    name: String,
    pub description: String,
    #[serde(rename = "type")]
    pub kind: String,
    /// What it is when nobody sets it.
    pub default: Option<Value>,
    /// What it comes to, when that's simple.
    pub value: Option<Value>,
    /// Who sets it, and who made it up: files, as `who_is` puts them.
    #[serde(rename(deserialize = "files"))]
    pub set_by: Vec<String>,
    pub declared: Vec<String>,
    /// Its default comes from other settings, so it's only what it is as
    /// long as they are.
    #[serde(default, skip_serializing)]
    pub computed: bool,
    /// It's a package, and the one it would be anyway.
    #[serde(default, skip_serializing)]
    pub same_package: bool,
    /// The switch above it that is off.
    #[serde(default)]
    pub off: Option<String>,
    /// How hard the settings that win insist, as `Setting::force` has it.
    #[serde(default, skip_serializing)]
    pub highest: Option<i64>,
}

/// What `config.nix` prints.
#[derive(Deserialize)]
struct Read {
    root: String,
    nixpkgs: String,
    /// Which of a flake's machines was read.
    #[serde(default)]
    machine: Option<String>,
    missed_inline: bool,
    home_manager: bool,
    missed_home: bool,
    files: Vec<ReadFile>,
    options: Vec<Meaning>,
    /// A flake's inputs, by name, and where each is in the store.
    #[serde(skip)]
    inputs: Vec<(String, String)>,
}

#[derive(Deserialize)]
struct ReadFile {
    file: String,
    settings: Vec<Setting>,
}

impl Value {
    /// A list's length: "12 items".
    pub fn count(&self) -> String {
        plural(self.len() as u64, "item", "items")
    }

    /// A list's length, then its items: "12 items: a, b, c …". The count is
    /// said once, so no "+9 more" after them, as `short` has.
    pub fn counted(&self) -> String {
        match (self.items.is_empty(), self.unsent()) {
            (true, _) => self.count(),
            (false, 0) => format!("{}: {}", self.count(), self.items_line()),
            (false, _) => format!("{}: {} …", self.count(), self.items_line()),
        }
    }

    /// How many items a list has: Nix says, and sends the first so many.
    fn len(&self) -> usize {
        self.text.parse().unwrap_or(self.items.len())
    }

    /// The items Nix didn't send.
    fn unsent(&self) -> usize {
        self.len().saturating_sub(self.items.len())
    }

    /// The items sent, each by its first line, as a string is.
    fn items_line(&self) -> String {
        let one = |i: &String| {
            let mut lines = i.trim().lines();
            let first = printable(lines.next().unwrap_or("").trim());
            match lines.next() {
                Some(_) => format!("{first} …"),
                None => first,
            }
        };
        self.items.iter().map(one).collect::<Vec<_>>().join(", ")
    }

    /// Of a list, how many Nix didn't send. 0 for anything else.
    pub fn left_out(&self) -> usize {
        match self.kind.as_str() {
            "list" => self.unsent(),
            _ => 0,
        }
    }

    /// On one line, as `short`, but a list is only its things, by ", ",
    /// without what's left out said: for a column a script splits.
    pub fn listed(&self) -> String {
        match self.kind.as_str() {
            "list" if !self.items.is_empty() => self.items_line(),
            _ => self.short(),
        }
    }

    /// On one line.
    pub fn short(&self) -> String {
        match self.kind.as_str() {
            "bool" => if self.text == "true" { "on" } else { "off" }.into(),
            "null" => "nothing".into(),
            "unknown" => "?".into(),
            "list" if self.items.is_empty() => "none".into(),
            // Nix sends the first so many: the rest are said, not dropped.
            "list" => match self.unsent() {
                0 => self.items_line(),
                n => format!("{} … +{n} more", self.items_line()),
            },
            _ => {
                let mut lines = self.text.trim().lines();
                let first = printable(lines.next().unwrap_or("").trim());
                match self
                    .lines
                    .map_or_else(|| lines.count(), |n| n.saturating_sub(1))
                {
                    0 if first.is_empty() => "empty".into(),
                    0 => first,
                    n => format!("{first} … +{}", plural(n as u64, "line", "lines")),
                }
            }
        }
    }
}

impl Setting {
    /// `networks."a.b".DHCP` → `networks`, `"a.b"`, `DHCP`.
    pub fn parts(&self) -> Vec<&str> {
        let mut quoted = false;
        let dot = |c: char| {
            quoted ^= c == '"';
            c == '.' && !quoted
        };
        self.name.split(dot).collect()
    }
}

impl File {
    /// Whose Home Manager it's for, if that's all it's for.
    pub fn home(&self) -> Option<&str> {
        let first = self.settings.first()?.home.as_deref();
        let all = self.settings.iter().all(|s| s.home.as_deref() == first);
        first.filter(|_| all)
    }

    /// Runs of settings whose names start the same: where each starts, how
    /// long it is, and what they start with.
    pub fn groups(&self) -> Vec<(usize, usize, String)> {
        let names: Vec<Vec<&str>> = self.settings.iter().map(|s| s.parts()).collect();
        let mut out = Vec::new();
        let mut i = 0;
        while i < names.len() {
            let first = names.get(i..i + 2).unwrap_or_default();
            let same = |k: usize| first.iter().all(|n| n.len() > k + 1 && n[k] == first[0][k]);
            let n = match first.is_empty() {
                true => 0,
                false => (0..).take_while(|&k| same(k)).count(),
            };
            if n < 2 {
                i += 1;
                continue;
            }
            let start = &names[i][..n];
            let run = names[i..]
                .iter()
                .take_while(|x| x.len() > n && x.starts_with(start))
                .count();
            out.push((i, run, start.join(".")));
            i += run;
        }
        out
    }
}

impl YourConfig {
    pub fn settings(&self) -> usize {
        self.files.iter().map(|f| f.settings.len()).sum()
    }

    pub fn setting(&self, file: usize, setting: usize) -> Option<(&File, &Setting)> {
        let f = self.files.get(file)?;
        Some((f, f.settings.get(setting)?))
    }

    pub fn meaning(&self, s: &Setting) -> Option<&Meaning> {
        let option = s.option.as_ref()?;
        match &s.home {
            None => self.options.get(option),
            Some(who) => self.options.get(&format!("{}{option}", home_prefix(who))),
        }
    }

    /// What says what a setting is for, if that's known: its option's
    /// description is about it, or one of that option's own options' is.
    pub fn about(&self, s: &Setting) -> Option<&Meaning> {
        let name = s.described_by.as_ref()?;
        match &s.home {
            None => self.options.get(name),
            Some(who) => self.options.get(&format!("{}{name}", home_prefix(who))),
        }
    }

    /// What a setting is when nobody sets it; not of a part of an option.
    pub fn normally(&self, s: &Setting) -> Option<&Value> {
        // Nobody should go by that: it stays what it was at the start.
        if s.name.ends_with("stateVersion") {
            return None;
        }
        let m = self.meaning(s)?;
        (s.option.as_ref() == Some(&s.name)).then_some(m.default.as_ref())?
    }

    /// Works out which settings do nothing.
    fn judge(&mut self) {
        let names: Vec<String> = self.files.iter().map(|f| f.name.clone()).collect();
        // How many lines of yours set each option, for each person.
        let mut lines: BTreeMap<(Option<&str>, &str), usize> = BTreeMap::new();
        for s in self.files.iter().flat_map(|f| &f.settings) {
            *lines.entry((s.home.as_deref(), &s.name)).or_default() += 1;
        }
        let alone: Vec<Vec<bool>> = self
            .files
            .iter()
            .map(|f| {
                let one = |s: &Setting| lines[&(s.home.as_deref(), s.name.as_str())] == 1;
                f.settings.iter().map(one).collect()
            })
            .collect();
        // A folder that is brought in goes by its default.nix.
        for m in self.options.values_mut() {
            for by in &mut m.set_by {
                let file = format!("{by}/default.nix");
                if names.contains(&file) {
                    *by = file;
                }
            }
        }
        for f in 0..self.files.len() {
            for i in 0..self.files[f].settings.len() {
                let s = &self.files[f].settings[i];
                let idle = self.idle(&names[f], s);
                let simple = ["bool", "int", "float", "string", "null", "list"];
                // What it's normally goes up with every release; this has to
                // stay what it was when the machine was set up.
                let stays = s.name.ends_with("stateVersion");
                let computed = self.meaning(s).is_some_and(|m| m.computed);
                let same = !stays && !computed && s.same;
                let package = || {
                    let m = self.meaning(s);
                    s.option.as_ref() == Some(&s.name)
                        && m.is_some_and(|m| m.same_package && !m.computed)
                };
                // A line that may beat another isn't one to do without:
                // mkForce is there to beat something Nix no longer shows, and
                // another of your lines may set it otherwise.
                let beats = s.force.is_some_and(|n| n < 100) || !alone[f][i];
                let as_normal = !beats
                    && match s.value.kind.as_str() {
                        "package" => package(),
                        kind => same && simple.contains(&kind),
                    };
                let s = &mut self.files[f].settings[i];
                s.as_normal = as_normal && idle.is_none();
                s.idle = idle;
            }
        }
    }

    fn idle(&self, file: &str, s: &Setting) -> Option<Idle> {
        if !s.on {
            return Some(Idle::NotNow);
        }
        let m = self.meaning(s)?;
        // Who sets it is who still does when all have had their say.
        // Nix doesn't know which file a module without one is from, and
        // "flake.nix" stands for all of those.
        let is = |by: &String| by == file || by == "flake.nix";
        let has_say = !s.sure || m.set_by.is_empty() || m.set_by.iter().any(is);
        // Nix knows how hard the winners insist, whatever their file. Of
        // the option itself: what's under it has priorities of its own.
        let whole = s.option.as_ref() == Some(&s.name);
        let weaker = whole && m.highest.is_some_and(|h| s.force.unwrap_or(100) > h);
        if !has_say || weaker {
            return Some(Idle::Overruled(m.set_by.clone()));
        }
        // Wayland and the console use its keyboard settings too.
        let off = m.off.clone().filter(|o| o != "services.xserver.enable");
        off.map(Idle::Off)
    }

    /// The settings that do nothing: their file, and place in it.
    pub fn idles(&self) -> Vec<(usize, usize)> {
        let files = self.files.iter().enumerate();
        files
            .flat_map(|(f, file)| {
                let all = file.settings.iter().enumerate();
                all.filter(|(_, s)| s.idle.is_some())
                    .map(move |(i, _)| (f, i))
            })
            .collect()
    }

    /// Whether a file has been edited since it was read: its time isn't the
    /// one read, or it falls while it was read. Only while: a file can carry
    /// a time still to come (unpacked, or made where the clock is ahead).
    pub fn is_stale(&self) -> bool {
        let during =
            |m: SystemTime| self.began.is_some_and(|b| m > b) && self.ended.is_some_and(|e| m <= e);
        self.files.iter().any(|f| {
            let now = changed(&f.path);
            now != f.changed || now.is_some_and(during)
        })
    }

    /// When each file was last changed, in order, or `None` if it's gone:
    /// one edited later has a time that isn't this.
    pub fn times(&self) -> Vec<Option<SystemTime>> {
        self.files.iter().map(|f| changed(&f.path)).collect()
    }
}

fn changed(p: &Path) -> Option<SystemTime> {
    std::fs::metadata(p).and_then(|m| m.modified()).ok()
}

/// Where each thing in a list setting is written, when the file writes the
/// list out as Nix has it.
fn item_lines(lists: &crate::syntax::Lists, s: &Setting) -> Vec<u32> {
    let (Some(line), "list") = (s.line, s.value.kind.as_str()) else {
        return Vec::new();
    };
    let all: usize = s.value.text.parse().unwrap_or(s.value.items.len());
    let last = s.parts().last().copied().unwrap_or_default();
    let mut lines = lists.lines(line, last, all).unwrap_or_default();
    lines.truncate(s.value.items.len());
    lines
}

/// Has Nix read it. Takes a second or so; builds nothing. Read offline
/// first; if that needs something that isn't here, Nix downloads it and it
/// is read again, as a rebuild would (`read_config_with`).
pub fn read_config(config: &Config) -> Result<YourConfig, String> {
    use crate::installed::{Allow, needs_download, needs_store_copy};
    // Part of it that can't be read for what a rebuild would get counts
    // as failing, so it's read again with that; if that does no better,
    // the last reading stays.
    let mut first = None;
    let read = Allow::step_by_step(|allow| {
        let c = read_config_with(config, allow)?;
        match c.problem.as_deref() {
            Some(p) if needs_download(p) || needs_store_copy(p) => {
                let said = p.to_string();
                first = Some(c);
                Err(said)
            }
            _ => Ok(c),
        }
    });
    match (read, first) {
        (Err(_), Some(c)) => Ok(c),
        (r, _) => r,
    }
}

/// The same, letting Nix do what `allow` says.
pub fn read_config_with(
    config: &Config,
    allow: crate::installed::Allow,
) -> Result<YourConfig, String> {
    let downloads = allow.downloads;
    // A flake's read is offline either way: only its inputs are fetched.
    let offline = !downloads || matches!(config, Config::Flake { .. });
    let said = |e: String| {
        crate::installed::fetched_while_read(config, downloads, explain(config, &e, offline))
    };
    let mut c = read_settings(config, allow).map_err(said)?;
    // Why part of it can't be is said the same way.
    c.problem = c.problem.map(said);
    Ok(c)
}

fn read_settings(config: &Config, allow: crate::installed::Allow) -> Result<YourConfig, String> {
    let yes = |b| if b { "1" } else { "" };
    let began = SystemTime::now();
    let reader = Reader::with(config, allow)?;
    // Where your files are: a flake's are named from the folder Nix copies.
    let dir = match (config, &reader.flake) {
        (Config::Flake { dir, .. }, Some(f)) => f
            .folder
            .clone()
            .ok_or_else(|| format!("{} isn't a folder on this machine", printable(dir)))?,
        _ => "/etc/nixos".to_string(),
    };
    // Only to name their modules by, so while Nix reads the rest.
    let url = reader.flake.as_ref().map(|f| f.url.clone());
    let inputs = std::thread::spawn(move || {
        url.map(|u| crate::installed::input_paths(&u))
            .unwrap_or_default()
    });
    let ask = |values: bool, inline: bool, home: bool| -> Result<(Read, String), String> {
        let mut cmd = reader.command();
        cmd.args(["--expr", include_str!("config.nix")])
            .env("NIX_TREK_VALUES", yes(values))
            .env("NIX_TREK_INLINE", yes(inline))
            .env("NIX_TREK_HOME", yes(home));
        reader.read_kept(cmd)
    };
    // Asking for less: without Home Manager's part, then without what's
    // written in flake.nix (with Home Manager's, then without), then
    // without what settings come to. What went wrong the first time is the
    // thing to say. Asking for less doesn't help when something has to be
    // downloaded.
    let ((r, raw), values, problem) = match ask(true, true, true) {
        Ok(r) => (r, true, None),
        Err(e) if crate::update::is_fetching(&e) => return Err(e),
        Err(e) => {
            let less = [
                (true, true, false),
                (true, false, true),
                (true, false, false),
                (false, false, false),
            ];
            let r = less.iter().find_map(|&(values, inline, home)| {
                ask(values, inline, home).ok().map(|r| (r, values))
            });
            let (r, values) = r.ok_or_else(|| e.clone())?;
            (r, values, Some(e))
        }
    };
    let alone = !r.home_manager && home_manager_alone();
    let r = Read {
        inputs: inputs.join().unwrap_or_default(),
        ..r
    };
    let kept = Kept {
        format: KEPT,
        key: kept_key(config),
        at: crate::load::now(),
        raw,
        dir: dir.clone(),
        problem: problem.clone(),
        values,
        alone,
        inputs: r.inputs.clone(),
        texts: Vec::new(),
    };
    let mut c = finish(r, kept.problem.clone(), &dir, (alone, values), &[]);
    c.began = Some(began);
    // After each file's time is taken, so an edit before then is in.
    c.ended = Some(SystemTime::now());
    let texts = c.files.iter().map(|f| f.text.clone()).collect();
    keep(config, &Kept { texts, ..kept });
    Ok(c)
}

fn finish(
    r: Read,
    problem: Option<String>,
    dir: &str,
    (alone, values): (bool, bool),
    texts: &[String],
) -> YourConfig {
    let mut c = assemble(r, dir, texts);
    c.problem = problem;
    if alone {
        c.missing.push(Missing::HomeManager);
    }
    if !values {
        c.missing.push(Missing::Values);
    }
    c
}

// --- remembering it ---------------------------------------------------------

/// A config as it was last read, kept between runs so the page has
/// something at once: what Nix printed, replayed through the same code.
/// It is only ever shown as of when it was read, while it's read again.
#[derive(Serialize, Deserialize)]
struct Kept {
    format: u32,
    /// Which config of which machine.
    key: String,
    /// When it was read (Unix seconds).
    at: u64,
    raw: String,
    dir: String,
    problem: Option<String>,
    values: bool,
    alone: bool,
    inputs: Vec<(String, String)>,
    /// Each file's text as it was read, to tell what an edit since touched.
    texts: Vec<String>,
}

/// Changed whenever what is kept, or how it's read, changes: what an older
/// nix-trek kept isn't read.
const KEPT: u32 = 1;

/// Everything that decides which config is read, and how: a reading kept
/// under another isn't this one's.
fn kept_key(config: &Config) -> String {
    format!(
        "{} by nix-trek {} ({:016x})",
        kept_name_key(config),
        crate::report::VERSION,
        fnv(include_str!("config.nix")),
    )
}

/// Which config of which machine, and nothing about nix-trek: what the
/// file it's kept in is named by, so a new nix-trek writes over the last
/// one's reading rather than beside it.
fn kept_name_key(config: &Config) -> String {
    let env = |k: &str| std::env::var(k).unwrap_or_default();
    format!(
        "{config:?} on {}; NIXOS_CONFIG={} NIX_PATH={} specialisation={}",
        crate::installed::hostname(),
        env("NIXOS_CONFIG"),
        env("NIX_PATH"),
        crate::installed::running_specialisation().unwrap_or_default(),
    )
}

/// FNV-1a: the same number from one run to the next.
pub(crate) fn fnv(s: &str) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in s.bytes() {
        h = (h ^ b as u64).wrapping_mul(0x100000001b3);
    }
    h
}

/// The folder kept readings are in, if it's yours alone: a reading in a
/// folder others can write to could be one they made.
pub(crate) fn kept_dir() -> Option<PathBuf> {
    use std::os::unix::fs::MetadataExt;
    let dir = crate::installed::cache_dir()?;
    if may_make(&dir) {
        let _ = std::fs::create_dir_all(&dir);
    }
    let m = std::fs::symlink_metadata(&dir).ok()?;
    let mine = m.is_dir() && crate::system::is_mine(&m) && m.mode() & 0o022 == 0;
    mine.then_some(dir)
}

/// Whether `dir` may be made: the folder it would go in is yours. As root
/// under sudo, `$HOME` can still be yours, and a folder root made in it
/// would be one you could never write to again (nix-trek would keep
/// nothing for you from then on).
fn may_make(dir: &Path) -> bool {
    dir.ancestors()
        .find(|a| std::fs::metadata(a).is_ok())
        .is_some_and(crate::system::owns)
}

/// Where it's kept: one file a config, readable by you only. It holds
/// what your settings are, as your config's files do.
fn kept_file(config: &Config) -> Option<PathBuf> {
    let h = fnv(&kept_name_key(config));
    Some(kept_dir()?.join(format!("config-{h:016x}.json")))
}

/// Whether `dir` is in the temporary folder, by either of its names (on
/// macOS, /var/folders/… is /private/var/folders/…).
fn in_temp(dir: &Path) -> bool {
    let tmp = std::env::temp_dir();
    let real = std::fs::canonicalize(&tmp).unwrap_or_else(|_| tmp.clone());
    dir.starts_with(&tmp) || dir.starts_with(&real)
}

/// Whether `path` is a reading named the way nix-trek 0.1 named them:
/// by the whole of its `key`, nix-trek's version and all, so that each
/// version wrote a new file beside the last. Told by what's inside, as
/// the name has the shape a reading has now.
pub(crate) fn named_by_version(path: &Path) -> bool {
    let Some(name) = path.file_name().map(|n| n.to_string_lossy()) else {
        return false;
    };
    let Some(h) = name
        .strip_prefix("config-")
        .and_then(|n| n.strip_suffix(".json"))
    else {
        return false;
    };
    if h.len() != 16 || !h.bytes().all(|b| b.is_ascii_hexdigit()) {
        return false;
    }
    #[derive(Deserialize)]
    struct Named {
        key: String,
    }
    // A reading is a few KB; anything bigger isn't one.
    let Ok(text) = crate::store::read_small_file(path, 1 << 20) else {
        return false;
    };
    serde_json::from_str::<Named>(&text).is_ok_and(|k| format!("{:016x}", fnv(&k.key)) == h)
}

fn keep(config: &Config, kept: &Kept) {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    // Nothing in your home owned by root.
    if crate::system::is_root() {
        return;
    }
    // A config in the temporary folder will be gone: nothing to keep.
    if in_temp(Path::new(&kept.dir)) {
        return;
    }
    let Some(path) = kept_file(config) else {
        return;
    };
    let Ok(text) = serde_json::to_vec(kept) else {
        return;
    };
    crate::installed::forget_old_names();
    // Its own name: two nix-trek at once don't write into one.
    let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
    let _ = std::fs::remove_file(&tmp);
    let _ = crate::dirs::write_whole(&tmp, &path, |tmp| {
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(tmp)?
            .write_all(&text)
    });
}

/// The config as it was last read on this machine, and when (Unix
/// seconds): to show at once, marked as of then, while it's read again.
pub fn kept(config: &Config) -> Option<(YourConfig, u64)> {
    let k: Kept = serde_json::from_slice(&std::fs::read(kept_file(config)?).ok()?).ok()?;
    if k.format != KEPT || k.key != kept_key(config) {
        return None;
    }
    let r: Read = serde_json::from_str(&k.raw).ok()?;
    let r = Read {
        inputs: k.inputs,
        ..r
    };
    // Its problem said as a reading now says it.
    let problem = k.problem.map(|p| explain(config, &p, true));
    let mut c = finish(r, problem, &k.dir, (k.alone, k.values), &k.texts);
    c.edited = Some(edited_since(&c));
    Some((c, k.at))
}

/// What your files say, read in a moment, before Nix has read the config:
/// from the file it starts at, each file its `imports` (or a flake's
/// `modules`) name by path, and each setting as written. Nothing of what
/// they come to, nor of files brought in any other way: it's only to show
/// while Nix reads it, and says so.
pub fn written(config: &Config) -> Option<YourConfig> {
    // Where it starts, the files it starts with, and the folder names go by.
    let (starts, dir): (Vec<PathBuf>, String) = match config {
        Config::File => {
            // As `<nixos-config>` is found: NIXOS_CONFIG, then NIX_PATH.
            let from_path = std::env::var("NIX_PATH").ok().and_then(|p| {
                p.split(':')
                    .find_map(|e| e.strip_prefix("nixos-config=").map(PathBuf::from))
            });
            let start = std::env::var_os("NIXOS_CONFIG")
                .map(PathBuf::from)
                .or(from_path)
                .unwrap_or_else(|| "/etc/nixos/configuration.nix".into());
            let start = if start.is_dir() {
                start.join("default.nix")
            } else {
                start
            };
            (
                vec![std::fs::canonicalize(start).ok()?],
                "/etc/nixos".to_string(),
            )
        }
        Config::Flake { dir, name, exact } => {
            let folder = crate::flake::folder(dir).ok().flatten()?;
            let text = std::fs::read_to_string(folder.join("flake.nix")).ok()?;
            let machine = crate::syntax::machine_modules(&text, Some(name), &folder);
            // The host's name, and not one of its machines: its only one.
            let modules = match (machine.is_empty(), exact) {
                (true, false) => crate::syntax::machine_modules(&text, None, &folder),
                _ => machine,
            };
            // Named from the top of its Git repo, as Nix's reading names them.
            let top = folder
                .ancestors()
                .find(|d| d.join(".git").exists())
                .unwrap_or(&folder)
                .to_string_lossy()
                .into_owned();
            (modules, top)
        }
    };
    let mut todo: Vec<PathBuf> = starts.into_iter().rev().collect();
    let mut seen: Vec<PathBuf> = Vec::new();
    let mut files = Vec::new();
    while let Some(path) = todo.pop() {
        if seen.contains(&path) || seen.len() >= 100 {
            continue;
        }
        seen.push(path.clone());
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        let folder = path.parent().unwrap_or(Path::new("/"));
        let mut more = crate::syntax::imports_of(&text, folder);
        more.reverse();
        todo.extend(more);
        let settings: Vec<Setting> = crate::syntax::written(&text)
            .into_iter()
            .map(|(name, line, value)| Setting {
                name,
                line: Some(line),
                value: Value {
                    kind: "written".into(),
                    text: value,
                    ..Value::default()
                },
                on: true,
                sure: true,
                ..Setting::default()
            })
            .collect();
        let (name, _) = place(&path.to_string_lossy(), "", &dir);
        files.push(File {
            name,
            changed: changed(&path),
            path,
            text,
            settings,
        });
    }
    let files: Vec<File> = files
        .into_iter()
        .filter(|f| !f.settings.is_empty())
        .collect();
    (!files.is_empty()).then(|| YourConfig {
        files,
        written_only: true,
        ..YourConfig::default()
    })
}

/// The settings an edit since it was read may have changed, going by
/// each file's text as it was read (`kept`) and as it is now: in a file
/// whose text is the same, none; where only settings' own lines changed,
/// those whose lines read otherwise now; where anything else changed (a
/// `let`, an `if` around them, a file brought in), all of the file's, as
/// any of them may come to something else. A setting whose text can't be
/// found (written inside `mkIf` under `config`, or a Home Manager user's)
/// is one an edit may have changed too.
fn edited_since(c: &YourConfig) -> std::collections::HashSet<(usize, usize)> {
    let mut out = std::collections::HashSet::new();
    for (i, f) in c.files.iter().enumerate() {
        let now = std::fs::read_to_string(&f.path).unwrap_or_default();
        if now == f.text {
            continue;
        }
        let (was, is) = (crate::syntax::shape(&f.text), crate::syntax::shape(&now));
        for (j, s) in f.settings.iter().enumerate() {
            let text = written_in(&was, s);
            let same = was.rest == is.rest && text.is_some() && text == written_in(&is, s);
            if !same {
                out.insert((i, j));
            }
        }
    }
    out
}

/// The text a setting is written in: its own, or that of the binding it is
/// inside (`services.openssh = mkIf c { enable = …; }`).
fn written_in<'a>(shape: &'a crate::syntax::Shape, s: &Setting) -> Option<&'a Vec<String>> {
    let parts = s.parts();
    (1..=parts.len())
        .rev()
        .find_map(|k| shape.leaves.get(&parts[..k].join(".")))
}

/// What an edit since a kept reading touched, worked out again: files can
/// be edited while the kept reading is on screen.
pub fn edited_now(c: &YourConfig) -> Option<std::collections::HashSet<(usize, usize)>> {
    c.edited.as_ref().map(|_| edited_since(c))
}

/// `texts`: each file's text as it was read, when it's replayed from what
/// was kept (empty: read them now), so lines are those Nix gave.
fn assemble(r: Read, dir: &str, texts: &[String]) -> YourConfig {
    let mut missing = Vec::new();
    if r.missed_inline {
        missing.push(Missing::FlakeNix);
    }
    if r.missed_home {
        missing.push(Missing::HomeManager);
    }
    // Several modules can be in one file.
    let mut by_file: Vec<ReadFile> = Vec::new();
    for f in r.files {
        match by_file.iter_mut().find(|b| b.file == f.file) {
            // One file can be several people's, or brought in twice: a
            // line is shown once, unless it comes to something else.
            Some(b) => {
                for s in f.settings {
                    let same = |o: &Setting| (&o.name, o.line) == (&s.name, s.line);
                    let twice = |o: &Setting| same(o) && (o.home != s.home || o.value == s.value);
                    if !b.settings.iter().any(twice) {
                        b.settings.push(s);
                    }
                }
            }
            None => by_file.push(f),
        }
    }
    let files = by_file.into_iter().enumerate().map(|(i, f)| {
        let (name, path) = place(&f.file, &r.root, dir);
        let mut settings = f.settings;
        for s in &mut settings {
            s.value.name_files(&r.root);
        }
        // Names come in alphabetical order.
        settings.sort_by_key(|s| s.line);
        let text = match texts.get(i) {
            Some(t) => t.clone(),
            None => std::fs::read_to_string(&path).unwrap_or_default(),
        };
        let lists = crate::syntax::Lists::of(&text);
        for s in &mut settings {
            s.item_lines = item_lines(&lists, s);
        }
        File {
            name,
            text,
            changed: changed(&path),
            path,
            settings,
        }
    });
    let files: Vec<File> = files.collect();
    // Your own files are yours, in whatever folder: Home Manager's are
    // in one called modules, and so can yours be.
    let yours = |f: &str| !r.root.is_empty() && f.starts_with(&format!("{}/", r.root));
    let names = Names {
        root: &r.root,
        nixpkgs: &r.nixpkgs,
        dir,
        inputs: &r.inputs,
    };
    // A module handed over without a file of its own: Nix names none, or
    // nixpkgs' flake.nix, where it was handed over. Yours are among those
    // read without a file Nix knows; if none of them sets `option` and all
    // of flake.nix was read, it's an input's. If not all, it may be in
    // flake.nix. Without a flake there's neither to name.
    let handed = |option: &str| -> Vec<String> {
        let sets = |s: &Setting| {
            let whole = |o: &String| match &s.home {
                None => o == option,
                Some(who) => format!("{}{o}", home_prefix(who)) == option,
            };
            !s.sure && s.option.as_ref().is_some_and(whole)
        };
        let mine = files.iter().filter(|f| f.settings.iter().any(sets));
        let mine: Vec<String> = mine.map(|f| f.name.clone()).collect();
        let flake = !r.root.is_empty();
        match (mine.is_empty(), flake, r.missed_inline) {
            (false, _, _) => mine,
            (true, false, _) => vec!["a module without a file".into()],
            (true, true, false) => vec!["an input of your flake".into()],
            (true, true, true) => vec!["flake.nix".into()],
        }
    };
    let unknown = |f: &str| f == "<unknown-file>" || f == format!("{}/flake.nix", r.nixpkgs);
    let who = |v: Vec<String>, option: &str| {
        let home = option.starts_with("home-manager.users.");
        let mut v: Vec<String> = v
            .iter()
            .flat_map(|f| {
                if unknown(f) {
                    return handed(option);
                }
                // Not how it was brought in (", via option …").
                let f = &crate::installed::file_of(f);
                match (home && !yours(f)).then(|| home_module(f)).flatten() {
                    Some(m) => vec![m],
                    None => vec![who_is(f, &names)],
                }
            })
            .collect();
        v.sort();
        v.dedup();
        v
    };
    let options = r.options.into_iter().map(|m| {
        let m = Meaning {
            set_by: who(m.set_by, &m.name),
            declared: who(m.declared, &m.name),
            ..m
        };
        (m.name.clone(), m)
    });
    let options = options.collect();
    let mut c = YourConfig {
        files,
        options,
        missing,
        problem: None,
        machine: r.machine,
        edited: None,
        written_only: false,
        began: None,
        ended: None,
    };
    c.judge();
    c
}

/// What Home Manager's options are under, for one person.
fn home_prefix(who: &str) -> String {
    format!("home-manager.users.{who}.")
}

/// `/nix/store/…-source/modules/programs/git.nix` → "Home Manager
/// (programs/git)".
fn home_module(file: &str) -> Option<String> {
    let rest = file.strip_prefix("/nix/store/")?;
    let (_, module) = rest.split_once("/modules/")?;
    let module = module.trim_end_matches(".nix").trim_end_matches("/default");
    Some(format!("Home Manager ({module})"))
}

/// Whether there's a Home Manager config of its own.
fn home_manager_alone() -> bool {
    let Some(dir) = crate::dirs::xdg("XDG_CONFIG_HOME", ".config").map(|d| d.join("home-manager"))
    else {
        return false;
    };
    ["home.nix", "flake.nix"]
        .iter()
        .any(|f| dir.join(f).exists())
}

/// What to call a file of yours, and where it is: a flake's is read from a
/// copy in the store.
fn place(file: &str, root: &str, dir: &str) -> (String, PathBuf) {
    let within = |folder: &str| {
        let rest = file.strip_prefix(folder)?.strip_prefix('/')?;
        (!folder.is_empty()).then(|| rest.to_string())
    };
    if let Some(rest) = within(root) {
        return (printable(&rest), Path::new(dir).join(rest));
    }
    let name = within(dir).unwrap_or_else(|| tilde(file, &Context::detect()));
    (printable(&name), PathBuf::from(file))
}

/// What a config's files are named by.
struct Names<'a> {
    /// Where your flake is copied to; empty without one.
    root: &'a str,
    nixpkgs: &'a str,
    /// Where your files are.
    dir: &'a str,
    /// A flake's inputs, by name, and where each is in the store.
    inputs: &'a [(String, String)],
}

/// "configuration.nix", "NixOS (services/networking/ssh/sshd)", "sops-nix/
/// modules/sops".
fn who_is(file: &str, n: &Names) -> String {
    let modules = file
        .strip_prefix(n.nixpkgs)
        .and_then(|f| f.split_once("/modules/"));
    if let Some((_, m)) = modules {
        let m = m.trim_end_matches(".nix").trim_end_matches("/default");
        return format!("NixOS ({m})");
    }
    let within = |dir: &str| Some(file.strip_prefix(dir)?.strip_prefix('/')?.to_string());
    if !n.root.is_empty() && within(n.root).is_some() {
        return place(file, n.root, n.dir).0;
    }
    // Nix calls nearly every input's copy `source`: its name says more.
    for (name, path) in n.inputs {
        if let Some(rest) = within(path) {
            return printable(&format!("{name}/{rest}"));
        }
    }
    match within("/nix/store") {
        Some(rest) => printable(crate::store::name_of(&rest)),
        None => place(file, n.root, n.dir).0,
    }
}

/// An option's description, as plain paragraphs: NixOS writes them in a
/// Markdown of its own.
pub fn plain_text(s: &str) -> Vec<String> {
    let mut out = String::new();
    // Where the last word of `out` starts: a `>` after an address is cut.
    let mut word = 0;
    let push = |out: &mut String, word: &mut usize, t: &str| {
        if let Some((i, w)) = t.char_indices().rfind(|(_, c)| c.is_whitespace()) {
            *word = out.len() + i + w.len_utf8();
        }
        out.push_str(t);
    };
    // Whether there's a `)` from this byte of `s` on: found once, so a
    // text of many `[a](` isn't read to its end for each.
    let last_close = s.rfind(')');
    let closes = |r: &str| last_close.is_some_and(|c| s.len() - r.len() <= c);
    let mut rest = s;
    while let Some(c) = rest.chars().next() {
        let (this, after) = rest.split_at(c.len_utf8());
        match c {
            '`' => rest = after,
            // {option}`services.x`: a role is a short word.
            '{' => match role(after) {
                Some(r) => rest = r,
                None => {
                    push(&mut out, &mut word, this);
                    rest = after;
                }
            },
            // [text](where)
            '[' => match link_text(after) {
                Some((text, r)) if closes(r) => {
                    let (to, r) = r.split_once(')').unwrap_or_default();
                    push(&mut out, &mut word, if text.is_empty() { to } else { text });
                    rest = r;
                }
                _ => {
                    push(&mut out, &mut word, this);
                    rest = after;
                }
            },
            '<' if after.starts_with("http") => rest = after,
            '>' if out[word..].starts_with("http") => rest = after,
            _ => {
                push(&mut out, &mut word, this);
                rest = after;
            }
        }
    }
    // Each item of a list goes on a line of its own.
    let out = out.replace("\n- ", "\n\n- ").replace("\n* ", "\n\n- ");
    out.split("\n\n")
        .map(|p| p.split_whitespace().collect::<Vec<_>>().join(" "))
        .map(|p| printable(&p))
        .filter(|p| !p.is_empty() && !p.starts_with(":::"))
        .collect()
}

/// What follows a `{role}`, as in {option}`x`: `None` if it isn't one.
/// A role is one short word (`option`, `command`, `file`…), so the scan
/// stops at the first character a word can't have: a text of many `{`
/// is read once, not 64 characters ahead for each (that takes 1.2 s of a
/// 2 s budget for 200,000 of them, too close for a busy CI machine).
fn role(after: &str) -> Option<&str> {
    let word = |b: u8| b.is_ascii_alphanumeric() || b == b'-' || b == b'_';
    // Only ASCII before it, so the index is a character boundary.
    let end = after.bytes().take(64).position(|b| !word(b))?;
    let r = after[end..].strip_prefix('}')?;
    r.starts_with('`').then_some(r)
}

/// A link's text, and what follows its `](`: none if a `[` or a line
/// break comes first.
fn link_text(after: &str) -> Option<(&str, &str)> {
    let mut from = 0;
    loop {
        let at = from + after[from..].find(['[', '\n', ']'])?;
        match after[at..].strip_prefix("](") {
            Some(r) => return Some((&after[..at], r)),
            None if after[at..].starts_with(']') => from = at + 1,
            None => return None,
        }
    }
}

/// A small config, for tests.
pub fn sample() -> YourConfig {
    let setting =
        |name: &str, option: &str, line, kind: &str, text: &str, items: &[&str]| Setting {
            name: name.into(),
            option: Some(option.into()),
            line: Some(line),
            value: Value {
                kind: kind.into(),
                text: text.into(),
                items: items.iter().map(|i| i.to_string()).collect(),
                ..Default::default()
            },
            on: name != "services.openssh.enable",
            sure: true,
            ..Setting::default()
        };
    let dhcp = "networking.useDHCP";
    let users = "users.users";
    let mut c = YourConfig {
        files: vec![
            File {
                name: "configuration.nix".into(),
                path: "/etc/nixos/configuration.nix".into(),
                settings: vec![
                    setting(dhcp, dhcp, 4, "bool", "false", &[]),
                    setting("users.users.me.extraGroups", users, 5, "list", "2", &["wheel", "audio"]),
                    setting("services.openssh.enable", "services.openssh.enable", 6, "bool", "true", &[]),
                ],
                text: "# Mine.\n{ pkgs, ... }:\n{\n  networking.useDHCP = false; # no\n  users.users.me.extraGroups = [ \"wheel\" \"audio\" ];\n  services.openssh = lib.mkIf false { enable = true; };\n}\n".into(),
                changed: None,
            },
            File {
                name: "hardware-configuration.nix".into(),
                path: "/etc/nixos/hardware-configuration.nix".into(),
                ..File::default()
            },
        ],
        options: [(
            dhcp.to_string(),
            Meaning {
                name: dhcp.into(),
                description: "Whether to use {option}`DHCP`.\n\nSee <https://x.org>.".into(),
                kind: "boolean".into(),
                default: Some(Value {
                    kind: "bool".into(),
                    text: "true".into(),
                    items: vec![],
                    ..Default::default()
                }),
                value: None,
                set_by: vec!["configuration.nix".into(), "NixOS (tasks/net)".into()],
                declared: vec![],
                off: None,
                ..Default::default()
            },
        )]
        .into(),
        missing: vec![Missing::HomeManager],
        problem: None,
        machine: None,
        edited: None,
        written_only: false,
        began: None,
        ended: None,
    };
    c.judge();
    c
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn its_folder_is_made_only_in_one_of_yours() {
        let dir = crate::fixture::scratch("may-make");
        std::fs::create_dir_all(&dir).unwrap();
        // Yours: made, however deep.
        assert!(may_make(&dir.join("a/b/nix-trek")));
        // In one that isn't (/ is root's): not, as a user. As root, a
        // folder of root's is its own.
        assert_eq!(
            may_make(Path::new("/nix-trek-never-there/nix-trek")),
            crate::system::owns("/")
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn values_fit_on_a_line() {
        let v = |kind: &str, text: &str, items: &[&str]| {
            let items = items.iter().map(|i| i.to_string()).collect();
            let (kind, text) = (kind.into(), text.into());
            Value {
                kind,
                text,
                items,
                lines: None,
            }
            .short()
        };
        assert_eq!(v("bool", "false", &[]), "off");
        assert_eq!(v("string", "", &[]), "empty");
        assert_eq!(v("string", "one\ntwo\nthree\n", &[]), "one … +2 lines");
        // Nix sends it whole; only so much is kept, by letters, not bytes.
        let long = format!("{}\nzwei\ndrei", "ü".repeat(400));
        let json =
            serde_json::json!({"kind": "string", "text": long, "items": ["日本".repeat(200)]});
        let got: Value = serde_json::from_value(json).unwrap();
        assert_eq!(got.text.chars().count(), SHOWN);
        assert_eq!(got.items[0].chars().count(), SHOWN);
        assert_eq!(got.lines, Some(3));
        assert!(got.short().ends_with("+2 lines"));
        assert_eq!(v("list", "2", &["a", "b"]), "a, b");
        assert_eq!(v("string", "one\ntwo", &[]), "one … +1 line");
        // On one line, and nothing a terminal would act on.
        assert_eq!(v("list", "2", &["a\nb", "\u{1b}[31mred"]), "a …, ?[31mred");
        assert_eq!(v("list", "0", &[]), "none");
        // Of a long list Nix sends the first ones: the others are counted.
        assert_eq!(v("list", "62", &["a", "b"]), "a, b … +60 more");
        // For a script: only the things, and how many are left out apart.
        let cut = Value {
            kind: "list".into(),
            text: "62".into(),
            items: vec!["a".into(), "b".into()],
            lines: None,
        };
        assert_eq!((cut.listed(), cut.left_out()), ("a, b".into(), 60));
        let all = Value {
            text: "2".into(),
            ..cut.clone()
        };
        assert_eq!((all.listed(), all.left_out()), ("a, b".into(), 0));
        let text = Value {
            kind: "string".into(),
            text: "one\ntwo".into(),
            items: vec![],
            lines: None,
        };
        assert_eq!((text.listed(), text.left_out()), (text.short(), 0));
        assert_eq!(v("null", "null", &[]), "nothing");
    }

    #[test]
    fn a_lists_count_is_said_once() {
        let v = |text: &str, items: &[&str]| Value {
            kind: "list".into(),
            text: text.into(),
            items: items.iter().map(|i| i.to_string()).collect(),
            lines: None,
        };
        assert_eq!(v("62", &["a", "b"]).counted(), "62 items: a, b …");
        assert_eq!(v("2", &["a", "b"]).counted(), "2 items: a, b");
        assert_eq!(v("1", &["a b"]).counted(), "1 item: a b");
        assert_eq!(v("62", &["a", "b"]).count(), "62 items");
    }

    #[test]
    fn an_edit_is_told_by_the_time_on_the_file() {
        let dir = std::env::temp_dir().join(format!("trek-edited-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("configuration.nix");
        std::fs::write(&path, "{ }").unwrap();
        let secs = std::time::Duration::from_secs;
        let set = |at| {
            let f = std::fs::File::options().write(true).open(&path).unwrap();
            f.set_modified(at).unwrap();
        };
        // Read from t + 1 s to t + 3 s.
        let t = SystemTime::now();
        let read = || YourConfig {
            files: vec![File {
                changed: changed(&path),
                path: path.clone(),
                ..File::default()
            }],
            began: Some(t + secs(1)),
            ended: Some(t + secs(3)),
            ..YourConfig::default()
        };
        // Last edited before it was read.
        set(t);
        let c = read();
        assert!(!c.is_stale());
        let times = c.times();
        assert_eq!(times, vec![changed(&path)]);
        // Edited since.
        set(t + secs(5));
        assert!(c.is_stale());
        assert_ne!(c.times(), times);
        // Edited while it was read: Nix may have seen it as it was.
        set(t + secs(2));
        assert!(read().is_stale());
        // A time still to come that it had when it was read isn't an edit.
        set(t + secs(3600));
        assert!(!read().is_stale());
        // Gone.
        let c = read();
        std::fs::remove_file(&path).unwrap();
        assert!(c.is_stale());
        assert_eq!(c.times(), vec![None]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_reading_is_kept_once_for_each_config() {
        let c = Config::Flake {
            dir: "/etc/nixos".into(),
            name: "pc".into(),
            exact: false,
        };
        // Named by the config alone: a new nix-trek writes over the last
        // one's reading, not beside it; the version is checked inside.
        let file = kept_file(&c).unwrap();
        let name = file.file_name().unwrap().to_string_lossy().into_owned();
        assert_eq!(
            name,
            format!("config-{:016x}.json", fnv(&kept_name_key(&c)))
        );
        assert!(!kept_name_key(&c).contains(crate::report::VERSION));
        assert!(kept_key(&c).contains(crate::report::VERSION));
        // One nix-trek 0.1 kept is told from one kept now by what's in it:
        // its name is the hash of its whole key, version and all.
        let dir = std::env::temp_dir().join(format!("nix-trek-named-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let key = kept_key(&c);
        let at = |name: String, key: &str| {
            let p = dir.join(name);
            std::fs::write(&p, format!(r#"{{"format":1,"key":{key:?}}}"#)).unwrap();
            p
        };
        let old = at(format!("config-{:016x}.json", fnv(&key)), &key);
        let now = at(name.clone(), &key);
        let other = at("config-short.json".into(), &key);
        let (old_is, now_is, other_is) = (
            named_by_version(&old),
            named_by_version(&now),
            named_by_version(&other),
        );
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(old_is && !now_is && !other_is);
    }

    #[test]
    fn a_config_in_the_temporary_folder_is_not_kept() {
        let dir = std::env::temp_dir().join(format!("nix-trek-unkept-{}", std::process::id()));
        let c = Config::Flake {
            dir: dir.to_string_lossy().into_owned(),
            name: "pc".into(),
            exact: false,
        };
        let file = kept_file(&c).unwrap();
        let kept = Kept {
            format: KEPT,
            key: kept_key(&c),
            at: 0,
            raw: String::new(),
            dir: dir.to_string_lossy().into_owned(),
            problem: None,
            values: false,
            alone: false,
            inputs: vec![],
            texts: vec![],
        };
        keep(&c, &kept);
        let left = file.exists();
        let _ = std::fs::remove_file(&file);
        assert!(
            !left,
            "a reading of a config in /tmp was kept: {}",
            file.display()
        );
        // By its other name too (macOS: /private/var/folders/…).
        let real = std::fs::canonicalize(std::env::temp_dir()).unwrap();
        assert!(in_temp(&real.join("x")));
        assert!(!in_temp(Path::new("/etc/nixos")));
    }

    #[test]
    fn an_edit_since_marks_only_what_it_touched() {
        let dir = std::env::temp_dir().join(format!("nix-trek-edited-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("configuration.nix");
        let mut c = sample();
        let before = c.files[0].text.clone();
        c.files[0].path = path.clone();
        c.files[1].path = dir.join("none.nix");
        c.files[1].text = String::new();
        let now = |text: &str| {
            std::fs::write(&path, text).unwrap();
            edited_since(&c)
        };
        // As it was: nothing.
        assert!(now(&before).is_empty());
        // One setting's line changes: that one only.
        let edited = now(&before.replace("useDHCP = false;", "useDHCP = true;"));
        assert_eq!(edited, [(0, 0)].into());
        // Something around them changes: all of the file's.
        let edited = now(&before.replace("{ pkgs, ... }:", "{ pkgs, lib, ... }:"));
        assert_eq!(edited.len(), c.files[0].settings.len());
        // Inside what it's written in: `services.openssh = mkIf … { … }`.
        let edited = now(&before.replace("enable = true;", "enable = false;"));
        assert_eq!(edited, [(0, 2)].into());
        // Under a module's `config`: by the name Nix gives it.
        let config = before.replace("  networking", "  config.networking");
        c.files[0].text = config.clone();
        let now = |text: &str| {
            std::fs::write(&path, text).unwrap();
            edited_since(&c)
        };
        let edited = now(&config.replace("\"audio\"", "\"video\""));
        assert_eq!(edited, [(0, 1)].into());
        let edited = now(&config.replace("useDHCP = false;", "useDHCP = true;"));
        assert_eq!(edited, [(0, 0)].into());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn names_that_start_the_same_go_together() {
        let file = |names: &[&str]| File {
            settings: names
                .iter()
                .map(|n| Setting {
                    name: n.to_string(),
                    ..Setting::default()
                })
                .collect(),
            ..File::default()
        };
        let f = file(&[
            "x",
            "u.u.a.b",
            "u.u.a.c",
            "u.u.a.d.e",
            "u.u.z",
            "n.a",
            "n.b",
            "n.c",
        ]);
        // One word in common isn't much.
        assert_eq!(f.groups(), [(1, 3, "u.u.a".to_string())]);
        let f = file(&["a.\"b.c\".d", "a.\"b.c\".e", "a.\"b.c\".f"]);
        assert_eq!(f.groups(), [(0, 3, "a.\"b.c\"".to_string())]);
        // Two are enough (services.locate.enable and .package).
        assert_eq!(
            file(&["a.b.c", "a.b.d"]).groups(),
            [(0, 2, "a.b".to_string())]
        );
        assert!(file(&["a.b.c"]).groups().is_empty());
    }

    #[test]
    fn some_settings_do_nothing() {
        let set = |name: &str, on| Setting {
            name: name.into(),
            option: Some(name.into()),
            value: Value {
                kind: "bool".into(),
                text: "true".into(),
                items: vec![],
                ..Default::default()
            },
            on,
            sure: name != "loose",
            same: true,
            ..Setting::default()
        };
        let file = |name: &str, settings| File {
            name: name.into(),
            settings,
            ..File::default()
        };
        let meaning = |by: &[&str], off: Option<&str>| Meaning {
            set_by: by.iter().map(|b| b.to_string()).collect(),
            off: off.map(String::from),
            default: Some(set("x", true).value),
            ..Meaning::default()
        };
        let mut c = YourConfig {
            files: vec![
                file(
                    "a.nix",
                    vec![
                        set("not.now", false),
                        set("fine", true),
                        set("over", true),
                        set("system.stateVersion", true),
                    ],
                ),
                file(
                    "sub/default.nix",
                    vec![
                        set("over", true),
                        set("dead", true),
                        set("who", true),
                        set("loose", true),
                    ],
                ),
            ],
            options: [
                ("fine", meaning(&["a.nix", "NixOS (x)"], None)),
                ("system.stateVersion", meaning(&["a.nix"], None)),
                // A folder's name stands for the file in it.
                ("over", meaning(&["sub"], None)),
                ("dead", meaning(&["sub"], Some("dead.enable"))),
                ("loose", meaning(&["other.nix"], None)),
                // Not known who.
                ("who", meaning(&[], None)),
            ]
            .map(|(n, m)| (n.to_string(), m))
            .into(),
            missing: vec![],
            problem: None,
            machine: None,
            edited: None,
            written_only: false,
            began: None,
            ended: None,
        };
        c.judge();
        let idle = |f: usize, s: usize| c.files[f].settings[s].idle.as_ref().map(|i| i.short());
        assert_eq!(idle(0, 0).unwrap(), "its `if` isn't true");
        assert_eq!(idle(0, 1), None);
        assert_eq!(idle(0, 2).unwrap(), "overruled by sub/default.nix");
        assert_eq!(idle(1, 0), None);
        assert_eq!(idle(1, 1).unwrap(), "dead.enable is off");
        assert_eq!(idle(1, 2), None);
        assert_eq!(idle(1, 3), None);
        assert_eq!(c.idles(), [(0, 0), (0, 2), (1, 1)]);
        assert!(c.files[0].settings[1].as_normal);
        // Never to be taken out.
        assert!(!c.files[0].settings[3].as_normal);
        assert!(!c.files[0].settings[2].as_normal);
    }

    #[test]
    fn a_setting_that_insists_less_than_the_winner_is_overruled() {
        let set = |name: &str, force| Setting {
            name: name.into(),
            option: Some("networking.hostName".into()),
            force,
            on: true,
            // Written in flake.nix, where Nix doesn't know the file.
            sure: false,
            ..Setting::default()
        };
        let mut c = YourConfig {
            files: vec![File {
                name: "flake.nix".into(),
                settings: vec![
                    set("networking.hostName", Some(1000)),
                    set("networking.hostName", Some(50)),
                    // A part of the option has priorities of its own.
                    set("networking.hostName.x", Some(1000)),
                ],
                ..File::default()
            }],
            options: [(
                "networking.hostName".to_string(),
                Meaning {
                    set_by: vec!["configuration.nix".into()],
                    highest: Some(100),
                    ..Meaning::default()
                },
            )]
            .into(),
            ..YourConfig::default()
        };
        c.judge();
        let idle = |i: usize| c.files[0].settings[i].idle.as_ref().map(|i| i.short());
        assert_eq!(idle(0).as_deref(), Some("overruled by configuration.nix"));
        assert_eq!((idle(1), idle(2)), (None, None));
    }

    #[test]
    fn a_line_that_beats_another_isnt_as_normal() {
        let set = |name: &str, force| Setting {
            name: name.into(),
            option: Some(name.into()),
            value: Value {
                kind: "bool".into(),
                text: "false".into(),
                ..Default::default()
            },
            on: true,
            sure: true,
            same: true,
            force,
            ..Setting::default()
        };
        let file = |name: &str, settings| File {
            name: name.into(),
            settings,
            ..File::default()
        };
        let mut c = YourConfig {
            files: vec![
                file(
                    "a.nix",
                    vec![
                        set("plain", None),
                        set("forced", Some(50)),
                        set("both", None),
                    ],
                ),
                file("b.nix", vec![set("both", Some(1000))]),
            ],
            options: ["plain", "forced", "both"]
                .map(|n| {
                    let m = Meaning {
                        set_by: vec!["a.nix".into()],
                        ..Meaning::default()
                    };
                    (n.to_string(), m)
                })
                .into(),
            ..YourConfig::default()
        };
        c.judge();
        let normal: Vec<bool> = c.files[0].settings.iter().map(|s| s.as_normal).collect();
        assert_eq!(normal, [true, false, false]);
    }

    #[test]
    fn modules_in_one_file_are_one_file() {
        let file = |file: &str, lines: &[u32]| ReadFile {
            file: file.into(),
            settings: lines
                .iter()
                .map(|l| Setting {
                    line: Some(*l),
                    on: true,
                    ..Setting::default()
                })
                .collect(),
        };
        let r = Read {
            root: "/nix/store/a-source".into(),
            nixpkgs: "/nix/store/b-source".into(),
            machine: None,
            missed_inline: true,
            home_manager: true,
            missed_home: false,
            files: vec![
                file("/nix/store/a-source/flake.nix", &[9]),
                file("/nix/store/a-source/x.nix", &[1]),
                file("/nix/store/a-source/flake.nix", &[4]),
                // Brought in twice.
                file("/nix/store/a-source/flake.nix", &[4]),
            ],
            options: vec![],
            inputs: vec![],
        };
        let c = assemble(r, "/cfg", &[]);
        let names: Vec<_> = c.files.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, ["flake.nix", "x.nix"]);
        let lines: Vec<_> = c.files[0].settings.iter().filter_map(|s| s.line).collect();
        assert_eq!(lines, [4, 9]);
        assert_eq!(c.missing, [Missing::FlakeNix]);
    }

    #[test]
    fn home_manager_has_options_of_its_own() {
        let set = |home: Option<&str>| Setting {
            name: "programs.git.enable".into(),
            option: Some("programs.git.enable".into()),
            home: home.map(String::from),
            on: true,
            ..Setting::default()
        };
        let meaning = |name: &str, description: &str, by: &str| Meaning {
            name: name.into(),
            description: description.into(),
            set_by: vec![by.into()],
            ..Meaning::default()
        };
        let r = Read {
            root: "/nix/store/a-source".into(),
            nixpkgs: "/nix/store/b-source".into(),
            machine: None,
            missed_inline: false,
            home_manager: true,
            missed_home: false,
            files: vec![
                ReadFile {
                    file: "/nix/store/a-source/host.nix".into(),
                    settings: vec![
                        Setting {
                            // A file of yours, as Nix has it.
                            value: Value {
                                text: "/nix/store/a-source/secrets/all.yaml".into(),
                                items: vec!["/etc/x".into(), "/nix/store/a-source/motd.txt".into()],
                                ..Value::default()
                            },
                            ..set(None)
                        },
                        set(Some("me")),
                    ],
                },
                ReadFile {
                    file: "/nix/store/a-source/home.nix".into(),
                    settings: vec![set(Some("me"))],
                },
                // The same file for somebody else.
                ReadFile {
                    file: "/nix/store/a-source/home.nix".into(),
                    settings: vec![set(Some("you"))],
                },
                // In a folder called modules, as Home Manager's are.
                ReadFile {
                    file: "/nix/store/a-source/modules/homes/git.nix".into(),
                    settings: vec![Setting {
                        name: "programs.git.lfs.enable".into(),
                        option: Some("programs.git.lfs.enable".into()),
                        ..set(Some("me"))
                    }],
                },
            ],
            options: vec![
                meaning(
                    "programs.git.enable",
                    "nixos",
                    "/nix/store/a-source/host.nix",
                ),
                meaning(
                    "home-manager.users.me.programs.git.enable",
                    "home",
                    "/nix/store/c-source/modules/programs/git.nix",
                ),
                meaning(
                    "home-manager.users.me.programs.git.lfs.enable",
                    "lfs",
                    "/nix/store/a-source/modules/homes/git.nix",
                ),
            ],
            inputs: vec![],
        };
        let c = assemble(r, "/cfg", &[]);
        let means = |f: usize, s: usize| {
            let m = c.meaning(&c.files[f].settings[s]).unwrap();
            (m.description.as_str(), m.set_by[0].as_str())
        };
        assert_eq!(means(0, 0), ("nixos", "host.nix"));
        assert_eq!(means(0, 1), ("home", "Home Manager (programs/git)"));
        assert_eq!((c.files[0].home(), c.files[1].home()), (None, Some("me")));
        assert_eq!(c.files[1].settings.len(), 1);
        assert!(c.missing.is_empty());
        assert_eq!(c.files[0].settings[0].value.text, "secrets/all.yaml");
        assert_eq!(c.files[0].settings[0].value.items, ["/etc/x", "motd.txt"]);
        assert_eq!(c.files[2].name, "modules/homes/git.nix");
        assert_eq!(means(2, 0), ("lfs", "modules/homes/git.nix"));
        assert_eq!(c.files[2].settings[0].idle, None);
    }

    #[test]
    fn a_module_without_a_file_goes_by_where_it_is_written() {
        let read = |root: &str, missed_inline: bool| {
            let set = |name: &str, sure| Setting {
                name: name.into(),
                option: Some(name.into()),
                on: true,
                sure,
                ..Setting::default()
            };
            let meaning = |name: &str, by: &str| Meaning {
                name: name.into(),
                set_by: vec![by.into()],
                ..Meaning::default()
            };
            let r = Read {
                root: root.into(),
                nixpkgs: "/nix/store/b-source".into(),
                machine: None,
                missed_inline,
                home_manager: false,
                missed_home: false,
                files: vec![ReadFile {
                    // `import ./host.nix`, handed to nixosSystem.
                    file: format!("{}/host.nix", if root.is_empty() { "/cfg" } else { root }),
                    settings: vec![set("networking.hostName", false), set("x", true)],
                }],
                options: vec![
                    meaning("networking.hostName", "<unknown-file>"),
                    // Where nixpkgs' nixosSystem hands it over.
                    meaning("x", "/nix/store/b-source/flake.nix"),
                ],
                inputs: vec![],
            };
            let c = assemble(r, "/cfg", &[]);
            let by = |o: &str| c.options[o].set_by.clone();
            (by("networking.hostName"), by("x"))
        };
        let flake = "/nix/store/a-source";
        let (host, x) = read(flake, false);
        assert_eq!(
            (host[0].as_str(), x[0].as_str()),
            ("host.nix", "an input of your flake")
        );
        // Not all of flake.nix was read: it may be there.
        assert_eq!(read(flake, true).1, ["flake.nix"]);
        // Without a flake, it has neither.
        let (host, x) = read("", false);
        assert_eq!(
            (host[0].as_str(), x[0].as_str()),
            ("host.nix", "a module without a file")
        );
    }

    #[test]
    fn files_go_by_where_you_edit_them() {
        let (name, path) = place(
            "/nix/store/abc-source/hosts/me.nix",
            "/nix/store/abc-source",
            "/homes/me/cfg",
        );
        assert_eq!(name, "hosts/me.nix");
        assert_eq!(path, Path::new("/homes/me/cfg/hosts/me.nix"));
        let (name, path) = place("/etc/nixos/x.nix", "", "/etc/nixos");
        assert_eq!(
            (name.as_str(), path.as_path()),
            ("x.nix", Path::new("/etc/nixos/x.nix"))
        );
        let inputs = [("dep".to_string(), "/nix/store/ghi-source".to_string())];
        let names = Names {
            root: "/nix/store/abc-source",
            nixpkgs: "/nix/store/def-source",
            dir: "/homes/me/cfg",
            inputs: &inputs,
        };
        let who = |f| who_is(f, &names);
        assert_eq!(
            who("/nix/store/def-source/nixos/modules/a/default.nix"),
            "NixOS (a)"
        );
        assert_eq!(who("/nix/store/abc-source/x.nix"), "x.nix");
        assert_eq!(who("/nix/store/abc-source/flake.nix"), "flake.nix");
        // Another flake's isn't yours.
        assert_eq!(who("/nix/store/ghi-source/flake.nix"), "dep/flake.nix");
        assert_eq!(
            who("/nix/store/0123456789abcdfghijklmnpqrsvwxyz-source/p.nix"),
            "source/p.nix"
        );
    }

    #[test]
    fn descriptions_read_as_text() {
        let p = plain_text(
            "Whether {option}`x.y` is\non, see [the manual](#sec) or <https://a.b>.\n\n\nIf a < b.",
        );
        assert_eq!(
            p,
            [
                "Whether x.y is on, see the manual or https://a.b.",
                "If a < b."
            ]
        );
        assert_eq!(plain_text("a {b"), ["a {b"]);
        assert_eq!(plain_text("[x"), ["[x"]);
        assert!(plain_text("").is_empty());
    }

    /// A description of many `>`, `[a](` or `{` at once is made plain in
    /// no more time than its length takes (a long run of `>` took
    /// seconds, each looking back over the word before it).
    #[test]
    fn a_long_description_is_made_plain_at_once() {
        for t in ["http>", ">", "[a](", "[a", "{", "{option"] {
            let s = t.repeat(200_000 / t.len());
            crate::fuzz::within(2, t, || plain_text(&s));
        }
        // A role is a word: `{` and a long way to `}` is text.
        let long = format!("{{{}}}`x`", "a".repeat(100));
        assert_eq!(plain_text(&long), [format!("{{{}}}x", "a".repeat(100))]);
        assert_eq!(
            plain_text("{option}`x` [a](b) <http://c>"),
            ["x a http://c"]
        );
    }

    #[test]
    fn fuzzed_descriptions_are_made_plain_safely() {
        use crate::fuzz::{Rng, safe_to_print};
        let mut rng = Rng::new(52);
        let pieces = [
            "{", "}", "`", "[", "](", ")", "]", "<", ">", "http", " ", "\n", "- ", ":::",
        ];
        for _ in 0..20_000 {
            for p in plain_text(&rng.text(&pieces, 20)) {
                assert!(safe_to_print(&p) && !p.contains('\n'), "{p:?}");
            }
        }
    }
}
