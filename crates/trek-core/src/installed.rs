//! What is installed, and who asked for it.
//!
//! What's installed is read from the store. Who asked is only in the
//! config, so that part has Nix evaluate it, read-only (`origins.nix`):
//! every definition of `environment.systemPackages` comes with the file it
//! is in. A package a NixOS module adds because your config turned that
//! module on (`programs.git.enable = true`) counts as yours.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::process::Command;

use serde::{Deserialize, Serialize};

use crate::graph::{Csr, dominators_from};
use crate::history::{environment, history_current, package, package_paths};
use crate::load::Loaded;
use crate::roots::{Context, printable, tilde};
use crate::store::{Snapshot, base_name_of};

// --- who asked --------------------------------------------------------------

/// Why a package is installed. In order: of several, the first says most.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Origin {
    /// Listed in one of your config's files.
    Listed { file: String },
    /// Your config turned on the option that adds it.
    Switch { option: String, file: String },
    /// Installed in a profile, as this (`nixpkgs#jq`).
    Profile { what: String },
    /// A module you import adds it.
    Module { file: String },
    /// NixOS adds it by itself.
    Nixos { module: String },
}

/// The part of NixOS that adds what every system has.
const BASICS: &str = "config/system-path";

impl Origin {
    /// In a few words, for a column.
    pub fn short(&self) -> String {
        match self {
            Origin::Listed { file } | Origin::Module { file } => file.clone(),
            Origin::Switch { option, .. } => option.clone(),
            Origin::Profile { what } => what.clone(),
            Origin::Nixos { module } if module == BASICS => "NixOS basics".into(),
            Origin::Nixos { module } => module.clone(),
        }
    }

    /// In full: labels and values.
    pub fn long(&self) -> Vec<(&'static str, String)> {
        match self {
            Origin::Listed { file } => vec![("listed in", file.clone())],
            Origin::Switch { option, file } => {
                vec![("turned on by", option.clone()), ("in", file.clone())]
            }
            Origin::Profile { what } => vec![("installed as", what.clone())],
            Origin::Module { file } => vec![("added by", file.clone())],
            Origin::Nixos { module } if module == BASICS => {
                vec![("added by", "NixOS, on every system".into())]
            }
            Origin::Nixos { module } => vec![("added by", format!("NixOS ({module})"))],
        }
    }

    /// Who asked for a path, in a sentence: what `why` says first.
    pub fn asked(&self) -> String {
        match self {
            Origin::Listed { file } => format!("you asked for it, in {file}"),
            Origin::Switch { option, file } => {
                format!("{option} brings it: you set that in {file}")
            }
            Origin::Profile { what } => format!("you installed it, as {what}"),
            Origin::Module { file } => format!("a module you import brings it: {file}"),
            Origin::Nixos { .. } => "NixOS brings it by itself".into(),
        }
    }
}

/// What asked for a path: of the installed packages, the first that has
/// it among its paths and knows who asked for it.
pub fn asked_for(places: &[Place], path: u32) -> Option<&Origin> {
    let items = places.iter().flat_map(|p| &p.items);
    items
        .filter(|i| i.paths.contains(&path))
        .find_map(|i| i.origin.as_ref())
}

/// Where this machine's config is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Config {
    /// `configuration.nix` and channels.
    File,
    /// A flake's folder, and which of its machines. Reading one copies its
    /// files into the store, as a rebuild does (in Git, the ones Git
    /// knows).
    Flake {
        dir: String,
        name: String,
        /// The name was given (`folder#name`). If not, it's the host's,
        /// and a flake with one machine means that one whatever it's
        /// called.
        exact: bool,
    },
}

/// The config to read: the `flake` setting (`folder` or `folder#name`), or
/// what `nixos-rebuild` would use. `None`: not a NixOS machine, or no config.
pub fn find_config(flake: &str, nixos: bool) -> Option<Config> {
    if !nixos {
        return None;
    }
    let at = |dir: &str, name: String, exact: bool| {
        // `/etc/nixos` is often a link into someone's home.
        let dir = crate::dirs::expand_home(dir)?;
        let dir = std::fs::canonicalize(&dir).unwrap_or(dir);
        Some(Config::Flake {
            dir: dir.to_string_lossy().into_owned(),
            name,
            exact,
        })
    };
    if !flake.is_empty() {
        // `folder#` names no machine, as for `nixos-rebuild`: the host's.
        return match flake.split_once('#') {
            Some((dir, name)) if !name.is_empty() => at(dir, name.to_string(), true),
            Some((dir, _)) => at(dir, hostname(), false),
            None => at(flake, hostname(), false),
        };
    }
    if let Some(dir) = default_flake(Path::new("/etc/nixos")) {
        return at(&dir.to_string_lossy(), hostname(), false);
    }
    let named = std::env::var_os("NIXOS_CONFIG").is_some();
    let default = Path::new(DEFAULT_FILE);
    let path = nix_path_config();
    let same = |p: &Path| std::fs::canonicalize(p).ok() == std::fs::canonicalize(default).ok();
    let at_default = path.as_deref().map_or(default.exists(), same);
    let elsewhere = path.is_some() && !at_default;
    // The install-day file, left in /etc/nixos on a system built from a
    // flake kept elsewhere, isn't what the system is made from.
    let found = named || elsewhere || at_default && !built_from_flake();
    found.then_some(Config::File)
}

/// The config `nixos-rebuild` reads when no other is named.
const DEFAULT_FILE: &str = "/etc/nixos/configuration.nix";

/// Whether the running system was built from a flake: its version has
/// the day of its nixpkgs in it (`25.11.20261119.abc1234`), where one
/// from a channel has a count (`25.11.12484.abc1234`).
pub fn built_from_flake() -> bool {
    std::fs::read_to_string("/run/current-system/nixos-version")
        .is_ok_and(|v| flake_version(v.trim()))
}

fn flake_version(version: &str) -> bool {
    crate::cleanup::release_day(version).is_some()
}

/// Why there's no NixOS config to read on this NixOS machine. The way to
/// name one is the `flake` setting.
pub fn no_config() -> String {
    if Path::new(DEFAULT_FILE).exists() && built_from_flake() {
        format!("this system was built from a flake, not from {DEFAULT_FILE}")
    } else {
        "found no NixOS config in /etc/nixos".into()
    }
}

/// This machine's name, which a flake's machine goes by unless one is
/// named: empty if it can't be read.
pub fn hostname() -> String {
    std::fs::read_to_string("/proc/sys/kernel/hostname")
        .unwrap_or_default()
        .trim()
        .to_string()
}

/// The config Nix finds by `<nixos-config>`, as `nixos-rebuild` does:
/// `nix.nixPath` can have one elsewhere.
fn nix_path_config() -> Option<PathBuf> {
    let mut c = Command::new("nix-instantiate");
    c.args(["--find-file", "nixos-config"])
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    crate::flake::no_network(&mut c);
    let o = c.output().ok().filter(|o| o.status.success())?;
    let path = PathBuf::from(String::from_utf8_lossy(&o.stdout).trim());
    path.exists().then_some(path)
}

/// The folder of `nixos-rebuild`'s own flake: `flake.nix` there can be a
/// link to one elsewhere, and then it's that one's folder.
fn default_flake(etc: &Path) -> Option<PathBuf> {
    let file = etc.join("flake.nix");
    if !file.exists() {
        return None;
    }
    let real = std::fs::canonicalize(&file).unwrap_or(file);
    Some(real.parent()?.to_path_buf())
}

/// Who asked for each of the system's packages.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Origins {
    /// The base name of the `system-path` the config gives. When that is
    /// the running system's, this is about exactly what is running.
    pub system_path: String,
    /// By package name.
    pub by: BTreeMap<String, Origin>,
    /// Why the settings you turned on couldn't be read, when they
    /// couldn't: then what they bring counts as NixOS's, which may not be
    /// so. Such an answer isn't remembered.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub no_switches: Option<String>,
    /// Each user's packages (`users.users.<name>.packages`) by name, of
    /// those written plainly enough to tell whose they are.
    #[serde(default)]
    pub users: BTreeMap<String, BTreeMap<String, Origin>>,
    /// Which of a flake's machines was read: the one named, the host's, or
    /// a flake's only one when none was named. `None` without a flake.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub machine: Option<String>,
}

/// What `origins.nix` prints.
#[derive(Deserialize)]
struct Evaluated {
    system_path: String,
    nixos_modules: String,
    source: Option<String>,
    packages: Vec<Defined>,
    switches: Vec<Switched>,
    #[serde(default)]
    users: Vec<UserDefined>,
    /// The specialisation running now, when there is one.
    #[serde(default)]
    specialisation: Option<Special>,
    #[serde(default)]
    machine: Option<String>,
    /// A flake's inputs, by name, and where each is in the store.
    #[serde(skip)]
    inputs: Vec<(String, String)>,
    /// What flake.nix says, to check a package Nix says was handed to
    /// `nixosSystem` is really written there. `None`: not a flake, or not
    /// one on this machine.
    #[serde(skip)]
    flake_text: Option<String>,
}

#[derive(Deserialize)]
struct Defined {
    file: String,
    paths: Vec<String>,
}

/// What a specialisation's own packages are, and the file that makes it.
#[derive(Deserialize)]
struct Special {
    name: String,
    file: Option<String>,
    paths: Vec<String>,
}

/// Packages a file gives a user.
#[derive(Deserialize)]
struct UserDefined {
    user: String,
    file: String,
    paths: Vec<String>,
}

#[derive(Deserialize)]
struct Switched {
    option: String,
    declared: Vec<String>,
    files: Vec<String>,
    #[serde(default)]
    always: bool,
    /// Not the module's own: of the folder all its options are in.
    #[serde(default)]
    above: bool,
    /// Not in the manual: mostly an old name for another option, which
    /// then counts as set by the file that renamed it.
    #[serde(default)]
    hidden: bool,
}

/// The file a module is in, from what Nix calls it: that can say how it
/// was brought in (`x.nix, via option flake.modules.nixos.x`,
/// `flake.nix#nixosModules.x`), and an imported folder is its default.nix.
/// A `#` can be in a file's own name too: what's after it is cut only when
/// what's before is a file and the whole isn't.
pub(crate) fn file_of(name: &str) -> String {
    let file = name.split_once(", via option ").map_or(name, |(f, _)| f);
    let file = match file.rsplit_once('#') {
        Some((f, _)) if Path::new(f).is_file() && !Path::new(file).exists() => f,
        _ => file,
    };
    match Path::new(file).join("default.nix").is_file() {
        true => format!("{file}/default.nix"),
        false => file.to_string(),
    }
}

/// Whether `text` has `name` as a whole word of Nix (`pkgs.hello`, but
/// not `hello-world`).
fn names(text: &str, name: &str) -> bool {
    let part = |c: char| c.is_alphanumeric() || matches!(c, '_' | '-' | '\'');
    !name.is_empty()
        && text.match_indices(name).any(|(i, _)| {
            let before = text[..i].chars().next_back();
            let after = text[i + name.len()..].chars().next();
            !before.is_some_and(part) && !after.is_some_and(part)
        })
}

/// The package a store path belongs to.
fn package_of(path: &str) -> String {
    let b = base_name_of(path);
    package(crate::store::name_of(b)).0
}

/// The package a store path belongs to, among `paths` given together: a
/// manual beside only a terminal description is the description's, as
/// `items` names it (`history::package_with`).
fn package_among(path: &str, paths: &BTreeSet<String>) -> String {
    let name = crate::store::name_of(base_name_of(path));
    crate::history::package_with(name, paths).0
}

/// What `package_among` needs of these paths.
fn among<'a>(paths: impl Iterator<Item = &'a String>) -> BTreeSet<String> {
    crate::history::not_manuals(paths.map(|p| crate::store::name_of(base_name_of(p))))
}

impl Evaluated {
    /// Whose file it is: yours or not, and what to call it. A module
    /// names its own file, so the name is made printable.
    fn file(&self, file: &str) -> Origin {
        match self.whose(file) {
            Origin::Listed { file } => Origin::Listed {
                file: printable(&file),
            },
            Origin::Module { file } => Origin::Module {
                file: printable(&file),
            },
            Origin::Nixos { module } => Origin::Nixos {
                module: printable(&module),
            },
            o => o,
        }
    }

    /// Nix says a module without a file of its own, handed to
    /// `nixosSystem`, lists it: "flake.nix", which is right only when it's
    /// written there. With `mkHost` or `import ./x.nix` it isn't, so unless
    /// flake.nix names it, it's "your config": less exact, never wrong.
    fn written_in_flake(&self, origin: Origin, package: &str) -> Origin {
        match &origin {
            Origin::Listed { file } if file == "flake.nix" => {
                match self
                    .flake_text
                    .as_deref()
                    .is_some_and(|t| names(t, package))
                {
                    true => origin,
                    false => Origin::Listed {
                        file: "your config".into(),
                    },
                }
            }
            _ => origin,
        }
    }

    fn whose(&self, file: &str) -> Origin {
        let file = &file_of(file);
        if let Some(m) = file
            .strip_prefix(&self.nixos_modules)
            .and_then(|m| m.strip_prefix('/'))
        {
            let module = m.trim_end_matches(".nix").trim_end_matches("/default");
            return Origin::Nixos {
                module: module.into(),
            };
        }
        // A module written straight into flake.nix has no file of its own;
        // NixOS then names nixpkgs' flake.nix, where it was handed over.
        let nixpkgs = self.nixos_modules.trim_end_matches("/nixos/modules");
        if file == "<unknown-file>" || file.strip_prefix(nixpkgs) == Some("/flake.nix") {
            return Origin::Listed {
                file: "flake.nix".into(),
            };
        }
        let within = |dir: &str| Some(file.strip_prefix(dir)?.strip_prefix('/')?.to_string());
        // Some flake libraries (snowfall-lib) read a copy of your flake's
        // folder, named after the first: `<hash>-<its name>`.
        let copy = |source: &str| {
            let (dir, rest) = file.strip_prefix("/nix/store/")?.split_once('/')?;
            let (_, of) = dir.split_once('-')?;
            (of == base_name_of(source)).then(|| rest.to_string())
        };
        if let Some(file) = self
            .source
            .as_deref()
            .and_then(|s| within(s).or_else(|| copy(s)))
        {
            return Origin::Listed { file };
        }
        // Nix calls nearly every input's copy `source`: its name says more.
        for (name, path) in &self.inputs {
            if let Some(rest) = within(path) {
                return Origin::Module {
                    file: format!("{name}/{rest}"),
                };
            }
        }
        match within("/nix/store") {
            Some(rest) => Origin::Module {
                file: crate::store::name_of(&rest).into(),
            },
            None => Origin::Listed {
                file: within("/etc/nixos").unwrap_or_else(|| tilde(file, &Context::detect())),
            },
        }
    }

    /// The switch in your config that turned a module on, whether itself or
    /// by way of another module; or the module you import that did.
    fn switch(&self, module: &str, depth: usize) -> Option<Origin> {
        let of = |s: &&Switched| !s.files.is_empty() && s.declared.iter().any(|d| d == module);
        let yours = |s: &Switched| {
            s.files.iter().find_map(|f| match self.file(f) {
                Origin::Listed { file } => Some(Origin::Switch {
                    option: printable(&s.option),
                    file,
                }),
                _ => None,
            })
        };
        // Not just on by default, which comes as its own file's doing.
        let set = |s: &Switched| s.files.iter().any(|f| !s.declared.contains(f));
        // A module can have several; the one with the shortest name is the
        // module's own, and of two as short, one somebody set.
        let all = || self.switches.iter().filter(of);
        let enable = |s: &&Switched| s.option.ends_with(".enable");
        let own = all().filter(|s| !s.above && !s.hidden).filter(enable);
        let main = match own.min_by_key(|s| (s.option.matches('.').count(), !set(s))) {
            Some(main) if set(main) => main,
            // Or turned on by an old name, which is the module's doing too.
            Some(_) => match all().filter(|s| s.hidden).filter(enable).find_map(yours) {
                Some(o) => return Some(o),
                None => all().find(|s| s.above)?,
            },
            None => match all().filter(|s| !s.above).find_map(yours) {
                Some(o) => return Some(o),
                None => all().find(|s| s.above)?,
            },
        };
        if let Some(o) = yours(main) {
            return Some(o);
        }
        // Turned on by a module you import: by whoever turned that one on,
        // if anybody did, or else by it.
        let imported = |f: &&String| matches!(self.file(f), Origin::Module { .. });
        if let Some(f) = main.files.iter().find(imported) {
            let by = (depth < 4).then(|| self.switch(f, depth + 1)).flatten();
            return Some(by.unwrap_or_else(|| self.file(f)));
        }
        // On everywhere: by default, or by a module that can't be off.
        let can_be_off = |f: &String| {
            let mut all = self.switches.iter();
            all.any(|s| s.option.ends_with(".enable") && s.declared.contains(f))
        };
        if main.always || !main.files.iter().all(can_be_off) {
            return None;
        }
        let mut by = main.files.iter().filter(|f| *f != module && depth < 4);
        by.find_map(|f| self.switch(f, depth + 1))
    }

    fn origins(&self) -> Origins {
        let mut by: BTreeMap<String, Origin> = BTreeMap::new();
        let all = among(self.packages.iter().flat_map(|d| &d.paths));
        for d in &self.packages {
            let mut origin = self.file(&d.file);
            if !matches!(origin, Origin::Listed { .. })
                && let Some(s) = self.switch(&d.file, 0)
            {
                origin = s;
            }
            for p in &d.paths {
                let name = package_among(p, &all);
                let origin = self.written_in_flake(origin.clone(), &name);
                let e = by.entry(name).or_insert_with(|| origin.clone());
                if origin < *e {
                    *e = origin.clone();
                }
            }
        }
        // What the specialisation running now adds is the doing of the file
        // that makes it.
        if let Some(sp) = &self.specialisation {
            let option = printable(&format!("specialisation.{}", sp.name));
            let origin = sp.file.as_deref().map(|f| match self.file(f) {
                Origin::Listed { file } => Origin::Switch { option, file },
                o => o,
            });
            if let Some(origin) = origin {
                let all = among(self.packages.iter().flat_map(|d| &d.paths).chain(&sp.paths));
                for p in &sp.paths {
                    by.entry(package_among(p, &all))
                        .or_insert_with(|| origin.clone());
                }
            }
        }
        // Some bring others along, and say so in a file.
        for d in &self.packages {
            for p in &d.paths {
                let list = Path::new(p).join("nix-support/propagated-user-env-packages");
                let Ok(list) = crate::store::read_small_file(&list, 1 << 20) else {
                    continue;
                };
                let Some(origin) = by.get(&package_among(p, &all)).cloned() else {
                    continue;
                };
                for q in list.split_whitespace() {
                    by.entry(package_of(q)).or_insert_with(|| origin.clone());
                }
            }
        }
        let mut users: BTreeMap<String, BTreeMap<String, Origin>> = BTreeMap::new();
        for d in &self.users {
            let origin = self.file(&d.file);
            let theirs = users.entry(printable(&d.user)).or_default();
            let all = among(
                self.users
                    .iter()
                    .filter(|u| u.user == d.user)
                    .flat_map(|u| &u.paths),
            );
            for p in &d.paths {
                theirs
                    .entry(package_among(p, &all))
                    .or_insert_with(|| origin.clone());
            }
        }
        Origins {
            system_path: base_name_of(&self.system_path).into(),
            by,
            no_switches: None,
            users,
            machine: self.machine.clone(),
        }
    }
}

/// Has Nix evaluate the config, read-only: nothing is built. Takes
/// seconds. Read offline first; if that needs something that isn't here,
/// Nix downloads it and it is read again, as a rebuild would.
pub fn read_config(config: &Config) -> Result<Origins, String> {
    Allow::step_by_step(|allow| read_config_with(config, allow))
}

/// What a read lets Nix do, beyond reading: each only after a read
/// without it said it needs it, as a rebuild would do it anyway.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Allow {
    /// Download what isn't here.
    pub downloads: bool,
    /// Put in the store what reading it makes: a copy of your flake that
    /// a library (snowfall-lib) reads. Not always: evaluating without
    /// `--read-only` writes every recipe it looks at.
    pub writes: bool,
}

impl Allow {
    /// Reads with nothing more allowed, then with what each failure said
    /// it needs, one at a time.
    pub fn step_by_step<T>(mut read: impl FnMut(Allow) -> Result<T, String>) -> Result<T, String> {
        let mut allow = Allow::default();
        loop {
            match read(allow) {
                Err(e) if !allow.downloads && needs_download(&e) => allow.downloads = true,
                Err(e) if !allow.writes && needs_store_copy(&e) => allow.writes = true,
                r => return r,
            }
        }
    }
}

/// The same, letting Nix do what `allow` says.
pub fn read_config_with(config: &Config, allow: Allow) -> Result<Origins, String> {
    let downloads = allow.downloads;
    // A flake's read is offline either way: only its inputs are fetched.
    let offline = !downloads || matches!(config, Config::Flake { .. });
    let reader = Reader::with(config, allow).map_err(|e| explain(config, &e, offline))?;
    let evaluate = |switches: bool| -> Result<Origins, String> {
        let mut cmd = reader.command();
        cmd.args(["--expr", include_str!("origins.nix")])
            .env("NIX_TREK_SWITCHES", if switches { "1" } else { "" });
        let mut e: Evaluated = reader.read(cmd)?;
        if let Some(f) = &reader.flake {
            e.inputs = input_paths(&f.url);
            e.flake_text = f
                .flake_nix
                .as_ref()
                .and_then(|d| std::fs::read_to_string(d.join("flake.nix")).ok());
        }
        Ok(e.origins())
    };
    // Looking for the switches walks every option, and a config can have
    // one that breaks when looked at; the rest works without them, and says
    // so. Asking for less doesn't help when something has to be downloaded.
    let fewer = |e: String| match crate::update::is_fetching(&e) || {
        // What a retry with more allowed would mend: left to it.
        let said = explain(config, &e, offline);
        needs_download(&said) || needs_store_copy(&said)
    } {
        true => Err(e),
        false => evaluate(false).map(|o| Origins {
            no_switches: Some(explain(config, &e, offline)),
            ..o
        }),
    };
    evaluate(true)
        .or_else(fewer)
        .map_err(|e| explain(config, &e, offline))
        .map_err(|e| fetched_while_read(config, downloads, e))
}

/// A flake whose inputs were just fetched that still needs something:
/// what it fetches while it's read (a `fetchTarball`, say), which isn't an
/// input, and which nix-trek doesn't let an impure read do.
pub(crate) fn fetched_while_read(config: &Config, downloads: bool, said: String) -> String {
    let flake = match config {
        Config::Flake { dir, name, .. } => format!("{dir}#{name}"),
        Config::File => return said,
    };
    match downloads && needs_download(&said) {
        true => format!(
            "its inputs are here now, but it also fetches something while it's read (a \
             fetchTarball, say), which nix-trek doesn't let a read do with the network open. \
             `nixos-rebuild dry-build --flake {}` gets it.",
            crate::commands::quote(&flake)
        ),
        false => said,
    }
}

/// What `explain` says when a read needs to put something in the store.
const MAKES: &str = "reading it puts something new in the store";

/// Whether a read failed only for something it would put in the store:
/// reading it again letting Nix write it could work.
pub fn needs_store_copy(said: &str) -> bool {
    said.contains(MAKES)
}

/// What `explain` says when a read needs something that isn't here.
const NOT_HERE: &str = "which isn't on this machine yet";

/// Whether a read failed only for something to download: reading it again
/// with downloads (`read_config_with`) could work.
pub fn needs_download(said: &str) -> bool {
    said.contains(NOT_HERE)
}

/// Where a flake's inputs are in the store, as its lock file has them,
/// without fetching any. Only to name modules by: without it, they go by
/// their store names.
pub(crate) fn input_paths(url: &str) -> Vec<(String, String)> {
    #[derive(Deserialize)]
    struct Archived {
        path: Option<String>,
        #[serde(default)]
        inputs: BTreeMap<String, Archived>,
    }
    let mut c = Command::new("nix");
    c.args(["--extra-experimental-features", "nix-command flakes"])
        .args([
            "flake",
            "archive",
            "--dry-run",
            "--json",
            "--no-write-lock-file",
        ])
        .arg(url)
        .stdin(std::process::Stdio::null());
    crate::flake::offline(&mut c);
    let Ok(a) = read::<Archived>(c) else {
        return vec![];
    };
    let all = a.inputs.into_iter();
    all.filter_map(|(name, i)| Some((name, i.path?))).collect()
}

/// A command that has Nix evaluate something of a config's, as JSON, and
/// build or change nothing. Which something is for the caller to add: for
/// a flake, of its `nixosConfigurations` on the command line, as a rebuild
/// reads them (and as purely).
///
/// `writes`: Nix may put in the store what reading it makes
/// (`Allow::writes`).
pub(crate) fn reader_writing(config: &Config, writes: bool) -> Command {
    let mut c;
    match config {
        Config::File => {
            c = Command::new("nix-instantiate");
            c.args(["--eval", "--strict", "--json"]);
            if !writes {
                c.arg("--readonly-mode");
            }
        }
        Config::Flake { .. } => {
            c = Command::new("nix");
            c.args(["--extra-experimental-features", "nix-command flakes"])
                .args(["eval", "--json", "--no-write-lock-file"]);
            if !writes {
                c.arg("--read-only");
            }
        }
    }
    if let Config::Flake { dir, .. } = config {
        crate::flake::trust_repo(&mut c, dir);
    }
    let special = running_specialisation().unwrap_or_default();
    c.env("NIX_TREK_SPECIALISATION", special);
    // Import from derivation reads what is built already and builds
    // nothing: no local build jobs, no remote builders.
    c.args(["--option", "max-jobs", "0"])
        .args(["--option", "builders", ""])
        .env_remove("NIX_TREK_FLAKE_URL")
        .stdin(std::process::Stdio::null());
    c
}

/// Makes `reader`s for what needs the flake itself, its inputs and where
/// its files are, rather than only its systems: those take
/// `builtins.getFlake` of the flake as Nix resolves it from its folder,
/// asked once, which takes `--impure`. So they are kept offline: they
/// can't download, and nothing they read can leave.
pub(crate) struct Reader<'a> {
    config: &'a Config,
    /// `None` for `Config::File`.
    pub flake: Option<crate::flake::Resolved>,
    /// Nix may download what the read needs: after an offline read said
    /// it needs something.
    pub downloads: bool,
    /// Nix may put in the store what reading it makes.
    pub writes: bool,
}

impl<'a> Reader<'a> {
    /// `downloads`: Nix may download what reading it needs.
    /// For a flake, what it needs is fetched first, purely (`flake::
    /// fetch_inputs`), and the read stays offline: it is impure, to read
    /// the flake from its folder, and an impure read with the network open
    /// could send what it reads anywhere. A config of channels is read as
    /// `nixos-rebuild` reads it, impure as ever, with the network.
    pub fn with(config: &'a Config, allow: Allow) -> Result<Self, String> {
        let downloads = allow.downloads;
        let flake = match config {
            Config::File => None,
            Config::Flake { dir, .. } => {
                if downloads {
                    crate::flake::fetch_inputs(dir)?;
                }
                Some(crate::flake::resolved(dir)?)
            }
        };
        Ok(Reader {
            config,
            flake,
            downloads: downloads && *config == Config::File,
            writes: allow.writes,
        })
    }

    pub fn command(&self) -> Command {
        let mut c = reader_writing(self.config, self.writes);
        match (self.config, &self.flake) {
            (Config::Flake { dir, name, exact }, Some(f)) => {
                // Where errors say its flake.nix is; one not on this
                // machine (`github:me/cfg`) is named as given.
                let flake_nix = f.flake_nix.as_deref().unwrap_or(Path::new(dir));
                c.arg("--impure")
                    .env("NIX_TREK_FLAKE_URL", &f.url)
                    .env("NIX_TREK_CONFIG_DIR", flake_nix)
                    .env("NIX_TREK_CONFIG_NAME", name)
                    .env("NIX_TREK_CONFIG_EXACT", if *exact { "1" } else { "" });
                if !self.downloads {
                    crate::flake::offline(&mut c);
                }
            }
            _ if self.downloads => crate::flake::quiet_fetch(&mut c),
            _ => crate::flake::no_network(&mut c),
        }
        c
    }

    /// Runs one of its commands. What went wrong says the file and line,
    /// when it's in a file of yours.
    pub fn read<T: serde::de::DeserializeOwned>(&self, cmd: Command) -> Result<T, String> {
        read_with(cmd, |stderr| self.complaint(stderr))
    }

    /// The same, with what Nix printed, to keep.
    pub fn read_kept<T: serde::de::DeserializeOwned>(
        &self,
        cmd: Command,
    ) -> Result<(T, String), String> {
        let (t, raw) = read_raw(cmd, |stderr| self.complaint(stderr))?;
        Ok((t, String::from_utf8_lossy(&raw).into_owned()))
    }

    fn complaint(&self, stderr: &str) -> String {
        let said = complaint(stderr);
        match place(stderr).and_then(|(file, line)| Some((self.yours(&file)?, line))) {
            Some((file, line)) => format!("{said} ({file}, line {line})"),
            None => said,
        }
    }

    /// What to call a file Nix names, if it's one of yours: in the copy of
    /// your flake, or a file outside the store. Not one of nixpkgs': a
    /// line in the module system says nothing of where the mistake is.
    /// Nor what Nix calls no file (`«string»`, nix-trek's own expression).
    fn yours(&self, file: &str) -> Option<String> {
        match &self.flake {
            Some(f) => {
                let rest = file.strip_prefix(f.store.as_deref()?)?.strip_prefix('/')?;
                Some(printable(rest))
            }
            None => (file.starts_with('/') && !file.starts_with("/nix/store/"))
                .then(|| crate::roots::tilde(file, &crate::roots::Context::detect())),
        }
    }
}

/// Runs a `reader`.
pub(crate) fn read<T: serde::de::DeserializeOwned>(cmd: Command) -> Result<T, String> {
    read_with(cmd, complaint)
}

/// Runs a command, and says what went wrong as `said` has it.
fn read_with<T: serde::de::DeserializeOwned>(
    cmd: Command,
    said: impl Fn(&str) -> String,
) -> Result<T, String> {
    read_raw(cmd, said).map(|(t, _)| t)
}

/// The same, with what it printed.
fn read_raw<T: serde::de::DeserializeOwned>(
    mut cmd: Command,
    said: impl Fn(&str) -> String,
) -> Result<(T, Vec<u8>), String> {
    let out = crate::children::output(&mut cmd).map_err(|e| format!("could not run Nix: {e}"))?;
    if !out.status.success() {
        return Err(said(&String::from_utf8_lossy(&out.stderr)));
    }
    // A Nix string can hold any bytes, a file's name in Latin-1 say: one
    // that isn't UTF-8 is read as it best can be, not refused whole.
    let t = serde_json::from_str(&String::from_utf8_lossy(&out.stdout))
        .map_err(|e| format!("did not understand Nix's answer: {e}"))?;
    Ok((t, out.stdout))
}

/// What Nix says went wrong, in one line: the last `error:` is the cause,
/// the ones before it are where.
pub(crate) fn complaint(stderr: &str) -> String {
    let last = stderr
        .lines()
        .filter_map(|l| l.trim().strip_prefix("error:"))
        .map(str::trim)
        .rfind(|l| !l.is_empty());
    let last = last.map(|l| l.trim_end_matches(" Definition values:"));
    printable(last.unwrap_or("Nix could not evaluate it"))
}

/// Where Nix says its last error is: the `at file:line:column:` after it.
fn place(stderr: &str) -> Option<(String, u32)> {
    let lines: Vec<&str> = stderr.lines().map(str::trim).collect();
    let last = lines.iter().rposition(|l| l.starts_with("error:"))?;
    let at = lines[last + 1..].iter().find(|l| !l.is_empty())?;
    let at = at.strip_prefix("at ")?.strip_suffix(':')?;
    let mut parts = at.rsplitn(3, ':');
    let (_column, line, file) = (parts.next()?, parts.next()?, parts.next()?);
    Some((file.to_string(), line.parse().ok()?))
}

/// Nix's complaint about a config, with what to do about it when it's one
/// of the usual ones: something to download, a file Git doesn't know, a
/// repo that isn't yours, a file Nix can't copy.
/// `offline`: read so, and so not able to download what it needs.
pub(crate) fn explain(config: &Config, error: &str, offline: bool) -> String {
    let quoted = |after: &str| {
        let rest = &error[error.find(after)? + after.len()..];
        Some(rest[..rest.find('\'')?].to_string())
    };
    let quote = crate::commands::quote;
    let dir = match config {
        Config::Flake { dir, .. } => Some(dir.as_str()),
        Config::File => None,
    };
    // Nothing goes over the network: see `flake::offline`.
    let needs = quoted("unable to download '").or_else(|| {
        let (_, rest) = error.split_once("Failed to fetch git repository ")?;
        let url = rest.split_whitespace().next()?;
        error.contains("not allowed").then(|| url.to_string())
    });
    let of = match config {
        Config::File => String::new(),
        Config::Flake { dir, name, .. } => {
            format!(" --flake {}", quote(&format!("{dir}#{name}")))
        }
    };
    // A file read while evaluating that has to be built first (import from
    // derivation): Nix says it can't build, or that the recipe isn't in
    // the store, when it's read-only.
    let recipe = quoted("path '").filter(|p| p.ends_with(".drv") && error.contains("is not valid"));
    if error.contains("nable to start any build") || recipe.is_some() {
        return format!(
            "reading it takes something built first (import from derivation), and nix-trek \
             builds nothing to read it. `nixos-rebuild dry-build{of}` builds it."
        );
    }
    // Something it makes in the store as it's read: a copy of a folder
    // (snowfall-lib copies your flake again). Reads add nothing to it.
    let made = quoted("path '").filter(|p| !p.ends_with(".drv") && error.contains("is not valid"));
    if made.is_some() {
        return format!(
            "{MAKES} (a copy of a folder, say), and Nix couldn't put it there. `nixos-rebuild dry-build{of}` adds it."
        );
    }
    if let Some(url) = needs.filter(|_| offline) {
        return format!(
            "it needs {}, {NOT_HERE}, and it couldn't be downloaded (is the network \
             up?). `nixos-rebuild dry-build{of}` gets it too.",
            printable(&url)
        );
    }
    if let Some(repo) = quoted("repository path '").filter(|_| error.contains("not owned by")) {
        return format!(
            "{} isn't yours, and Git doesn't let Nix read someone else's repo. To let it: \
             git config --global --add safe.directory {}",
            printable(&repo),
            quote(&repo)
        );
    }
    // Where its repo was copied to, by what Nix and Lix say of a file that
    // isn't there; or, for Nix 2.36, the file itself.
    let in_store = |p: String| {
        Some(
            p.strip_prefix("/nix/store/")?
                .split_once('/')?
                .1
                .to_string(),
        )
    };
    let missing = quoted("path '")
        .filter(|_| error.contains("' does not exist"))
        .or_else(|| quoted("getting status of '").filter(|_| error.contains("No such file")))
        .and_then(in_store)
        .or_else(|| quoted("Path '").filter(|_| error.contains("is not tracked by Git")));
    if let (Some(dir), Some(missing)) = (dir, missing)
        && let Some(file) = not_in_git(dir, &missing)
    {
        let name = printable(&file.name);
        return match file.add {
            Some(add) => {
                format!(
                    "Git doesn't know {name}, and Nix only takes the files Git knows. To add it: {add}"
                )
            }
            None => format!(
                "Git ignores {name}, and Nix only takes the files Git knows: take it out of \
                 .gitignore, or out of your config."
            ),
        };
    }
    let unreadable = quoted("opening file '").filter(|_| error.contains("Permission denied"));
    let odd = quoted("file '").filter(|_| error.contains("has an unsupported type"));
    if let (Some(dir), Some(file)) = (dir, unreadable.or(odd))
        && file.starts_with(&format!("{dir}/"))
    {
        return format!(
            "{}: not in Git, a flake's whole folder is copied into the store, and Nix can't \
             copy {}. Keep it elsewhere, or put the folder in Git with that file ignored.",
            complaint_line(error),
            printable(&file)
        );
    }
    complaint_line(error)
}

/// Nix's complaint, made one printable line.
fn complaint_line(error: &str) -> String {
    printable(&error.split_whitespace().collect::<Vec<_>>().join(" "))
}

/// A file of a flake's repo that Git doesn't know, and how to add it.
struct Unknown {
    name: String,
    /// `None`: Git ignores it, perhaps on purpose.
    add: Option<String>,
}

/// `rel`: where it is in the repo.
fn not_in_git(dir: &str, rel: &str) -> Option<Unknown> {
    let git = |args: &[&str]| {
        let out = Command::new("git")
            .args(["-C", dir, "-c", "core.fsmonitor=false"])
            .args(args)
            .stdin(std::process::Stdio::null())
            .output()
            .ok()?;
        out.status.success().then(|| {
            String::from_utf8_lossy(&out.stdout)
                .trim_end_matches('\n')
                .to_string()
        })
    };
    let top = git(&["rev-parse", "--show-toplevel"])?;
    let path = Path::new(&top).join(rel);
    if !path.exists()
        || git(&["ls-files", "--error-unmatch", "--", &path.to_string_lossy()]).is_some()
    {
        return None;
    }
    let ignored = git(&["check-ignore", "-q", "--", &path.to_string_lossy()]).is_some();
    let quote = crate::commands::quote;
    Some(Unknown {
        name: rel.to_string(),
        add: (!ignored).then(|| format!("git -C {} add {}", quote(&top), quote(rel))),
    })
}

/// The specialisation of the system's current generation that is running
/// now, if one is: what a config gives is then compared with that.
pub(crate) fn running_specialisation() -> Option<String> {
    specialisation_of(
        Path::new("/run/current-system"),
        Path::new("/nix/var/nix/profiles/system"),
    )
}

fn specialisation_of(running: &Path, system: &Path) -> Option<String> {
    let running = std::fs::canonicalize(running).ok()?;
    let all = std::fs::read_dir(system.join("specialisation")).ok()?;
    let is = |e: &std::fs::DirEntry| std::fs::canonicalize(e.path()).is_ok_and(|p| p == running);
    let e = all.flatten().find(is)?;
    Some(e.file_name().to_string_lossy().into_owned())
}

/// The whole system running now: in a specialisation, the system it is
/// one of, which a rebuild replaces with all its specialisations.
pub(crate) fn running_whole(running: &str) -> String {
    whole_of(
        Path::new(running),
        Path::new("/nix/var/nix/profiles/system"),
    )
    .unwrap_or_else(|| running.to_string())
}

fn whole_of(running: &Path, system: &Path) -> Option<String> {
    specialisation_of(running, system)?;
    let whole = std::fs::canonicalize(system).ok()?;
    Some(whole.to_string_lossy().into_owned())
}

/// The `system-path` (all its packages) of the running system.
pub fn system_path(l: &Loaded) -> Option<u32> {
    let now = history_current(l);
    let sys = now.iter().find(|i| i.name == SYSTEM)?;
    environment(&l.snapshot, sys.target)
}

impl Origins {
    /// Whether the config gives the system's packages that are running.
    /// Users' packages aren't in `system-path`: see `applied`.
    fn gives_system_path(&self, l: &Loaded) -> bool {
        system_path(l).is_some_and(|p| l.snapshot.base_name(p) == self.system_path)
    }

    /// Whether the config gives exactly what is running: the system's
    /// packages, and each user's that it lists.
    pub fn applied(&self, l: &Loaded) -> bool {
        self.gives_system_path(l) && not_given(self, users_hold(l)).is_empty()
    }
}

/// Whether a user's packages that are running hold one: among what their
/// environment refers to, or else what its recipe names (see `made_from`).
fn users_hold(l: &Loaded) -> impl Fn(&str, &str) -> bool + '_ {
    let s = &l.snapshot;
    let envs = user_packages(l);
    let names: BTreeMap<String, (u32, BTreeSet<String>)> = (envs.into_iter())
        .map(|(user, target)| {
            let names = package_paths(s, target);
            let names = names.into_iter().map(|p| package(s.display_name(p)).0);
            (user, (target, names.collect()))
        })
        .collect();
    let made = Made::new(s);
    move |user: &str, name: &str| {
        names
            .get(user)
            .is_some_and(|(env, n)| n.contains(name) || made.holds(*env, name))
    }
}

/// What environments were made from, read only for one asked about a
/// package it doesn't refer to, and then once.
struct Made<'a> {
    s: &'a Snapshot,
    read: std::cell::RefCell<BTreeMap<u32, Option<BTreeSet<String>>>>,
}

impl<'a> Made<'a> {
    fn new(s: &'a Snapshot) -> Self {
        Made {
            s,
            read: Default::default(),
        }
    }

    fn holds(&self, env: u32, name: &str) -> bool {
        let mut read = self.read.borrow_mut();
        let made = read.entry(env).or_insert_with(|| made_from(self.s, env));
        made.as_ref().is_some_and(|m| m.contains(name))
    }
}

/// The packages an environment was made from, by name, as its recipe names
/// them. One that puts nothing in it isn't among what it refers to: cacert,
/// whose files are all in /etc, or one whose only files are in folders the
/// environment doesn't link. `None` when its recipe isn't on this machine
/// (a system built on another).
fn made_from(s: &Snapshot, env: u32) -> Option<BTreeSet<String>> {
    let drv = crate::build::recipe(s, env)?;
    names_made(&std::fs::read_to_string(s.full_path(drv)).ok()?)
}

/// The packages a recipe's text names, by name.
fn names_made(recipe: &str) -> Option<BTreeSet<String>> {
    let paths = crate::cost::recipe_names(recipe)?;
    let set = among(paths.iter());
    Some(paths.iter().map(|p| package_among(p, &set)).collect())
}

/// What your config gives users that they don't have: `has(user, name)`
/// says whether a user has a package now. Only what you asked for: a
/// module's (Home Manager's one package of them all) isn't yours to apply.
fn not_given(o: &Origins, has: impl Fn(&str, &str) -> bool) -> Vec<(&str, &Origin)> {
    let mut out = Vec::new();
    for (user, theirs) in &o.users {
        for (name, origin) in theirs {
            let yours = matches!(origin, Origin::Listed { .. } | Origin::Switch { .. });
            if yours && !has(user, name) {
                out.push((name.as_str(), origin));
            }
        }
    }
    out
}

// --- remembering it ---------------------------------------------------------

/// Where nix-trek keeps what it works out.
pub(crate) fn cache_dir() -> Option<PathBuf> {
    Some(crate::dirs::xdg("XDG_CACHE_HOME", ".cache")?.join("nix-trek"))
}

/// Removes what an older nix-trek kept under a name this one doesn't
/// use, which nothing reads now: the names that carried a version
/// (`origins-5.json`, `packages-1.tsv`, a config's `reading-….json`, and
/// a config's `config-….json` named by its version). Never a file being
/// written (`….<pid>.part`): its name has another shape.
pub(crate) fn forget_old_names() {
    if crate::system::is_root() {
        return;
    }
    if let Some(dir) = cache_dir() {
        forget_old_names_in(&dir);
    }
}

fn forget_old_names_in(dir: &Path) {
    // Took a download to get, and is still good: moved, not removed.
    let (list, was) = (dir.join("nixpkgs-list.tsv"), dir.join("packages-1.tsv"));
    if !list.exists() {
        let _ = std::fs::rename(&was, &list);
    }
    let Ok(all) = std::fs::read_dir(dir) else {
        return;
    };
    for e in all.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if named_as_before(&name) || crate::config::named_by_version(&e.path()) {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

/// A name an older nix-trek gave a file that now has another.
fn named_as_before(name: &str) -> bool {
    let numbered = |stem: &str, ext: &str| {
        name.strip_prefix(stem)
            .and_then(|n| n.strip_suffix(ext))
            .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
    };
    let hashed = name
        .strip_prefix("reading-")
        .and_then(|n| n.strip_suffix(".json"))
        .is_some_and(|h| h.len() == 16 && h.bytes().all(|b| b.is_ascii_hexdigit()));
    numbered("origins-", ".json") || numbered("packages-", ".tsv") || hashed
}

/// Which way of working out why packages are installed this nix-trek
/// uses: one remembered by another way is worked out again, as it may be
/// wrong. Kept inside the file, so a new way writes over the old answer.
const WHY_INSTALLED: u32 = 5;

#[derive(Serialize, Deserialize)]
struct KeptOrigins {
    format: u32,
    origins: Origins,
}

fn cache_file() -> Option<PathBuf> {
    Some(cache_dir()?.join("why-installed.json"))
}

/// What an earlier run found out about the system running now. A store
/// path never changes, so it stays true.
pub fn remembered(l: &Loaded) -> Option<Origins> {
    let file = cache_file()?;
    // Read as often as it's written: what an older nix-trek kept goes
    // now, not only once this is written again.
    if !l.system.is_root {
        forget_old_names();
        // Or they'd wait for the next preview of a flake's update.
        crate::update::forget_old_locks();
    }
    kept_origins(&std::fs::read(file).ok()?).filter(|o| o.applied(l))
}

/// What a file kept, if it was worked out the way this nix-trek does.
fn kept_origins(text: &[u8]) -> Option<Origins> {
    let k: KeptOrigins = serde_json::from_slice(text).ok()?;
    (k.format == WHY_INSTALLED).then_some(k.origins)
}

/// Keeps it for the next run. Only what is certain, and never as root.
/// Failing to costs a few seconds next time, so it is not worth a word.
pub fn remember(o: &Origins, l: &Loaded) {
    if l.system.is_root || !o.applied(l) || o.no_switches.is_some() {
        return;
    }
    let write = || -> Option<()> {
        let file = cache_file()?;
        std::fs::create_dir_all(file.parent()?).ok()?;
        // Whole or not at all, if two run at once.
        let part = file.with_extension(format!("{}.part", std::process::id()));
        let kept = KeptOrigins {
            format: WHY_INSTALLED,
            origins: o.clone(),
        };
        let text = serde_json::to_vec(&kept).ok()?;
        crate::dirs::write_whole(&part, &file, |part| std::fs::write(part, text)).ok()?;
        forget_old_names();
        Some(())
    };
    let _ = write();
}

// --- what is installed ------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub name: String,
    /// Empty when it has none.
    pub version: String,
    /// The store path that stands for it: its biggest, manuals aside.
    /// `None` when it isn't installed yet.
    pub path: Option<u32>,
    /// All of them: its manuals are paths of their own.
    pub paths: Vec<u32>,
    /// Their size.
    pub bytes: u64,
    /// With what only they need, of everything the system (or profile) has:
    /// what it would be rid of without them.
    pub takes: u64,
    pub origin: Option<Origin>,
    /// What it wraps, when it's a wrapper of yours around a package
    /// (`vscodium-libsecret` around `vscodium-1.143`): it goes by that
    /// one's version.
    pub wraps: Option<u32>,
}

/// Groups of packages, in the order they are shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// In your config, but the running system doesn't have it.
    NotApplied,
    /// You asked for it in your system config.
    Config,
    /// Your own profiles.
    Yours,
    /// What the system config gives a user.
    User,
    /// Modules you import bring it.
    Modules,
    /// Running, but your config no longer says so.
    Gone,
    /// NixOS brings it.
    Nixos,
    /// The system's, when it isn't known who asked.
    System,
    /// Somebody else's profiles.
    Others,
}

impl Kind {
    /// What a group of this kind is, when its title doesn't say.
    pub fn about(self) -> Option<&'static str> {
        match self {
            Kind::Config => Some("what you listed or switched on"),
            Kind::Nixos => Some("what it adds by itself"),
            _ => None,
        }
    }

    /// Its packages are the running system's: what a rebuild or an update
    /// changes, unlike profiles' or what isn't applied.
    pub fn running_system(self) -> bool {
        match self {
            Kind::Config | Kind::User | Kind::Modules | Kind::Gone | Kind::Nixos | Kind::System => {
                true
            }
            Kind::NotApplied | Kind::Yours | Kind::Others => false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    pub kind: Kind,
    pub title: String,
    /// Said after the number of packages.
    pub note: Option<&'static str>,
    pub items: Vec<Item>,
}

impl Place {
    /// Its items, what each takes the most of first: where only some fit,
    /// the ones worth naming, not the first of the alphabet.
    pub fn biggest_first(&self) -> Vec<&Item> {
        let mut v: Vec<&Item> = self.items.iter().collect();
        v.sort_by(|a, b| b.takes.cmp(&a.takes).then_with(|| a.name.cmp(&b.name)));
        v
    }
}

/// What one part of your config asks for: the packages a file lists, or
/// those a setting in it switches on, and what they take with what only
/// they need.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Asks {
    pub file: String,
    /// The setting, when it's one; `None` for what the file lists.
    pub setting: Option<String>,
    pub packages: Vec<String>,
    pub bytes: u64,
}

/// What your config brings onto the disk, by where it asks for it: each
/// file's list, and each setting that adds packages, biggest first within
/// a file and files by what they bring in all. And what NixOS adds by
/// itself, to measure them by.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct ConfigCost {
    pub asks: Vec<Asks>,
    pub nixos_bytes: u64,
    pub nixos_packages: usize,
}

/// One file of a config, as `ConfigCost::by_file` gives it: what it brings
/// in all (what it lists and what its settings switch on), and the
/// settings, biggest first.
pub struct FileCost<'a> {
    pub file: &'a str,
    pub bytes: u64,
    pub settings: Vec<&'a Asks>,
}

impl ConfigCost {
    /// By file, in `asks`' order: each file once, its settings under it,
    /// so a setting is never read as another file's.
    pub fn by_file(&self) -> Vec<FileCost<'_>> {
        let mut out: Vec<FileCost> = Vec::new();
        for a in &self.asks {
            let at = match out.iter().position(|f| f.file == a.file) {
                Some(i) => i,
                None => {
                    out.push(FileCost {
                        file: &a.file,
                        bytes: 0,
                        settings: vec![],
                    });
                    out.len() - 1
                }
            };
            out[at].bytes += a.bytes;
            if a.setting.is_some() {
                out[at].settings.push(a);
            }
        }
        out
    }
}

pub fn config_cost(places: &[Place]) -> ConfigCost {
    let mut out = ConfigCost::default();
    let mut by: BTreeMap<(String, Option<String>), Asks> = BTreeMap::new();
    let system = places.iter().filter(|p| {
        matches!(
            p.kind,
            Kind::Config | Kind::Modules | Kind::Nixos | Kind::User
        )
    });
    for i in system.flat_map(|p| &p.items) {
        let (file, setting) = match &i.origin {
            Some(Origin::Listed { file } | Origin::Module { file }) => (file.clone(), None),
            Some(Origin::Switch { option, file }) => (file.clone(), Some(option.clone())),
            Some(Origin::Nixos { .. }) => {
                out.nixos_bytes += i.takes;
                out.nixos_packages += 1;
                continue;
            }
            _ => continue,
        };
        let a = by.entry((file.clone(), setting.clone())).or_insert(Asks {
            file,
            setting,
            packages: vec![],
            bytes: 0,
        });
        a.packages.push(i.name.clone());
        a.bytes += i.takes;
    }
    let mut files: BTreeMap<String, u64> = BTreeMap::new();
    for a in by.values() {
        *files.entry(a.file.clone()).or_default() += a.bytes;
    }
    out.asks = by.into_values().collect();
    out.asks.sort_by(|a, b| {
        (
            std::cmp::Reverse(files[&a.file]),
            &a.file,
            a.setting.is_some(),
            std::cmp::Reverse(a.bytes),
        )
            .cmp(&(
                std::cmp::Reverse(files[&b.file]),
                &b.file,
                b.setting.is_some(),
                std::cmp::Reverse(b.bytes),
            ))
    });
    out
}

/// What the installed lists hide, worth a line: packages in more than one
/// version, and those you installed in more than one place of your own
/// (your config, your profiles: what NixOS brings anyway doesn't count).
/// Each by name, in the order the places list them.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Notable {
    pub versions: Vec<String>,
    pub places: Vec<String>,
}

pub fn notable(places: &[Place]) -> Notable {
    let mut out = Notable::default();
    let installed = places.iter().filter(|p| p.kind != Kind::NotApplied);
    let mine = |p: &&Place| matches!(p.kind, Kind::Config | Kind::Yours | Kind::User);
    // Home Manager's generation holds the packages it put in your profile,
    // or in the system's for you (`useUserPackages`): those count once.
    let counted = |p: &&Place| mine(p) && p.title != HOME_MANAGER;
    let mut seen: BTreeMap<&str, usize> = BTreeMap::new();
    for p in installed.clone() {
        for i in &p.items {
            if counted(&p) {
                *seen.entry(i.name.as_str()).or_default() += 1;
            }
            if i.version.contains(", ") && !out.versions.contains(&i.name) {
                out.versions.push(i.name.clone());
            }
        }
    }
    for p in installed.filter(mine) {
        for i in &p.items {
            if seen.get(i.name.as_str()).is_some_and(|&n| n > 1) && !out.places.contains(&i.name) {
                out.places.push(i.name.clone());
            }
        }
    }
    out
}

/// What `history_current` calls the running system.
const SYSTEM: &str = "the system";

/// What `history_current` calls Home Manager's generations.
const HOME_MANAGER: &str = "home-manager";

/// By path, its size with what `target` has only because of it: what's
/// always reached through it.
fn takes(s: &Snapshot, preds: &Csr, target: u32) -> Vec<u64> {
    let d = dominators_from(&s.refs, preds, &[target]);
    let mut out = s.nar_size.to_vec();
    for &v in d.rpo.iter().skip(1).rev() {
        let by = d.idom[v as usize];
        if (by as usize) < out.len() {
            out[by as usize] += out[v as usize];
        }
    }
    out
}

/// The packages of an environment, by name.
fn items(s: &Snapshot, preds: &Csr, target: u32) -> Vec<Item> {
    let takes = takes(s, preds, target);
    let mut by: BTreeMap<String, (BTreeSet<String>, Vec<u32>)> = BTreeMap::new();
    let paths = package_paths(s, target);
    let names = crate::history::not_manuals(paths.iter().map(|&p| s.display_name(p)));
    for p in paths {
        let (name, version) = crate::history::package_with(s.display_name(p), &names);
        let e = by.entry(name).or_default();
        if !version.is_empty() {
            e.0.insert(version);
        }
        e.1.push(p);
    }
    let size = |p: u32| s.nar_size[p as usize];
    let manual = |p: u32| crate::history::manual(s.display_name(p));
    by.into_iter()
        .map(|(name, (versions, paths))| {
            let mut version = crate::history::versions_list(versions.iter().map(String::as_str));
            let wraps = match version.is_empty() {
                true => wrapped(s, &name, &paths),
                false => None,
            };
            if let Some(w) = wraps {
                version = crate::history::package(s.display_name(w)).1;
            }
            Item {
                name,
                version,
                path: paths.iter().copied().max_by_key(|&p| (!manual(p), size(p))),
                bytes: paths.iter().map(|&p| size(p)).sum(),
                takes: paths.iter().map(|&p| takes[p as usize]).sum(),
                paths,
                origin: None,
                wraps,
            }
        })
        .collect()
}

/// A package without a version that wraps one with: a path it refers to
/// whose name its own begins with (`vscodium-libsecret` →
/// `vscodium-1.143.17232`). As an update's preview names wrappers.
fn wrapped(s: &Snapshot, name: &str, paths: &[u32]) -> Option<u32> {
    paths.iter().find_map(|&p| {
        s.refs.succ(p).iter().copied().find(|&q| {
            let (inner, version) = crate::history::package(s.display_name(q));
            q != p
                && !version.is_empty()
                && !s.is_derivation(q)
                && name
                    .strip_prefix(&inner)
                    .is_some_and(|rest| rest.starts_with('-'))
        })
    })
}

/// Everything installed, in groups: what you asked for first.
pub fn places(l: &Loaded, origins: Option<&Origins>) -> Vec<Place> {
    let s = &l.snapshot;
    let preds = s.preds();
    let mut out = Vec::new();
    let mut add = |kind, title: String, note, items: Vec<Item>| {
        if !items.is_empty() {
            out.push(Place {
                kind,
                title,
                note,
                items,
            });
        }
    };
    for place in history_current(l) {
        let all = items(s, preds, place.target);
        if place.name == SYSTEM {
            match origins {
                None => add(Kind::System, SYSTEM.into(), None, all),
                Some(o) => {
                    let made = Made::new(s);
                    let env = crate::history::environment(s, place.target);
                    let made = |name: &str| env.is_some_and(|e| made.holds(e, name));
                    for (kind, title, items) in split(all, o, o.gives_system_path(l), made) {
                        add(kind, title.into(), None, items);
                    }
                }
            }
            continue;
        }
        let yours = place.name.starts_with("your ") || place.name == HOME_MANAGER;
        let kind = if yours { Kind::Yours } else { Kind::Others };
        let note = place.newest.then_some("the newest");
        let asked = manifest(&s.full_path(place.target));
        let all = all
            .into_iter()
            .map(|i| Item {
                origin: asked
                    .get(&i.name)
                    .map(|w| Origin::Profile { what: w.clone() }),
                ..i
            })
            .collect();
        add(kind, place.name, note, all);
    }
    let mut users: Vec<(String, Vec<Item>)> = user_packages(l)
        .into_iter()
        .map(|(user, target)| (user, items(s, preds, target)))
        .collect();
    let mut wanted = Vec::new();
    if let Some(o) = origins {
        wanted = by_user(&mut users, o, users_hold(l));
    }
    for (user, items) in users {
        let me = l.ctx.user.as_deref() == Some(user.as_str());
        let title = if me {
            "yours, from the system config".into()
        } else {
            format!("{user}'s, from the system config")
        };
        add(Kind::User, title, None, items);
    }
    // What users are given goes with what the system is.
    if !wanted.is_empty() {
        match out.iter_mut().find(|p| p.kind == Kind::NotApplied) {
            Some(p) => {
                wanted.retain(|w| !p.items.iter().any(|i| i.name == w.name));
                p.items.extend(wanted);
                p.items.sort_by(|a, b| a.name.cmp(&b.name));
            }
            None => out.push(Place {
                kind: Kind::NotApplied,
                title: NOT_APPLIED.into(),
                note: None,
                items: wanted,
            }),
        }
    }
    out.sort_by(|a, b| (a.kind, &a.title).cmp(&(b.kind, &b.title)));
    for p in &mut out {
        by_name(&mut p.items);
    }
    out
}

/// By name as people read it: `R` among the r's, not before the a's.
fn by_name(items: &mut [Item]) {
    items.sort_by_cached_key(|i| (i.name.to_lowercase(), i.name.clone()));
}

const NOT_APPLIED: &str = "in your config, not applied yet";

/// Who asked for each user's packages, and what the config gives them that
/// they don't have yet. Each user's own packages are what tell: they aren't
/// in `system-path`, so a running system's can be the config's while a
/// user's aren't.
fn by_user(
    users: &mut [(String, Vec<Item>)],
    o: &Origins,
    hold: impl Fn(&str, &str) -> bool,
) -> Vec<Item> {
    for (user, items) in users.iter_mut() {
        let theirs = o.users.get(user.as_str());
        for i in items.iter_mut() {
            i.origin = theirs.and_then(|t| t.get(&i.name)).cloned();
        }
    }
    let has = |user: &str, name: &str| {
        let here = users.iter().find(|(u, _)| u == user);
        here.is_some_and(|(_, items)| items.iter().any(|i| i.name == name)) || hold(user, name)
    };
    let wanted = not_given(o, has);
    wanted
        .into_iter()
        .map(|(n, o)| Item::wanted(n, o))
        .collect()
}

impl Item {
    /// In your config, but not installed yet.
    fn wanted(name: &str, origin: &Origin) -> Item {
        Item {
            name: name.into(),
            version: String::new(),
            path: None,
            paths: vec![],
            bytes: 0,
            takes: 0,
            origin: Some(origin.clone()),
            wraps: None,
        }
    }
}

/// The system's packages by who asked for them.
fn split(
    all: Vec<Item>,
    o: &Origins,
    applied: bool,
    made: impl Fn(&str) -> bool,
) -> Vec<(Kind, &'static str, Vec<Item>)> {
    let mut by: BTreeMap<Kind, Vec<Item>> = BTreeMap::new();
    if !applied {
        let here: BTreeSet<&str> = all.iter().map(|i| i.name.as_str()).collect();
        for (name, origin) in &o.by {
            let yours = matches!(origin, Origin::Listed { .. } | Origin::Switch { .. });
            if yours && !here.contains(name.as_str()) && !made(name) {
                let wanted = Item::wanted(name, origin);
                by.entry(Kind::NotApplied).or_default().push(wanted);
            }
        }
    }
    for mut i in all {
        i.origin = o.by.get(&i.name).cloned();
        let kind = match &i.origin {
            Some(Origin::Listed { .. } | Origin::Switch { .. }) => Kind::Config,
            Some(Origin::Module { .. }) => Kind::Modules,
            None if !applied => Kind::Gone,
            // Brought along by one of the others.
            Some(Origin::Nixos { .. } | Origin::Profile { .. }) | None => Kind::Nixos,
        };
        by.entry(kind).or_default().push(i);
    }
    by.into_iter()
        .map(|(kind, items)| {
            let title = match kind {
                Kind::NotApplied => NOT_APPLIED,
                Kind::Config => "your system config",
                Kind::Modules => "from modules you import",
                Kind::Gone => "running, but not in your config now",
                _ => "came with NixOS",
            };
            (kind, title, items)
        })
        .collect()
}

/// What the system config gives each user (`users.users.<name>.packages`,
/// and Home Manager when it is part of the config).
fn user_packages(l: &Loaded) -> Vec<(String, u32)> {
    let Some(system) = &l.system.current_system else {
        return vec![];
    };
    let dir = Path::new(system).join("etc/profiles/per-user");
    let mut out: Vec<(String, u32)> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let user = printable(&e.file_name().to_string_lossy());
            let target = std::fs::canonicalize(e.path()).ok()?;
            let id = l.snapshot.lookup(base_name_of(target.to_str()?))?;
            Some((user, id))
        })
        .collect();
    out.sort();
    out
}

/// What each package of a profile was installed as, by package name.
fn manifest(profile: &str) -> HashMap<String, String> {
    crate::store::read_small_file(&Path::new(profile).join("manifest.json"), 16 << 20)
        .map(|s| parse_manifest(&s))
        .unwrap_or_default()
}

fn parse_manifest(json: &str) -> HashMap<String, String> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Element {
        attr_path: Option<String>,
        original_url: Option<String>,
        #[serde(default)]
        store_paths: Vec<String>,
    }
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Elements {
        List(Vec<Element>),
        Named(HashMap<String, Element>),
    }
    #[derive(Deserialize)]
    struct Manifest {
        elements: Elements,
    }
    let Ok(m) = serde_json::from_str::<Manifest>(json) else {
        return HashMap::new();
    };
    let elements = match m.elements {
        Elements::List(v) => v,
        Elements::Named(m) => m.into_values().collect(),
    };
    let mut out = HashMap::new();
    for e in elements {
        let what = match (&e.original_url, &e.attr_path) {
            (Some(url), Some(attr)) => {
                let url = url.strip_prefix("flake:").unwrap_or(url);
                // `legacyPackages.x86_64-linux.jq`: the last part is what
                // was typed.
                let typed = ["legacyPackages.", "packages."]
                    .iter()
                    .find_map(|p| attr.strip_prefix(p))
                    .and_then(|a| a.split_once('.'))
                    .map_or(attr.as_str(), |(_, a)| a);
                printable(&format!("{url}#{typed}"))
            }
            _ => "a store path".into(),
        };
        for p in &e.store_paths {
            out.insert(package_of(p), what.clone());
        }
    }
    out
}

/// The names of what you asked for: what your config lists or turns on,
/// and what your own profile has. `None` while none of those has been
/// read, so that "not yours" isn't said of what isn't known.
/// Your own profile, when `~/.nix-profile` points at one that isn't
/// there: nothing installed into it yet. Said where profiles are listed,
/// or yours would be missing without a word, and only root's (on a Mac,
/// where the installer put Nix) shown.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct NoProfile {
    /// Where `~/.nix-profile` points, `~` for your home.
    pub points_to: String,
}

impl NoProfile {
    /// In a list of profiles: a heading, and what it says beside.
    pub const TITLE: &str = "your profile";
    pub const NOTE: &str = "none yet";

    /// Why, and how one comes.
    pub fn why(&self) -> String {
        format!(
            "nothing installed with `nix profile` yet: ~/.nix-profile points to {}, \
             which isn't there",
            self.points_to
        )
    }
}

/// `NoProfile`, if so: unless a generation of that profile is a root after
/// all (it came since the link was read).
pub fn no_profile(l: &Loaded) -> Option<NoProfile> {
    let to = l.ctx.nix_profile_nowhere.as_ref()?;
    let to = to.to_string_lossy();
    let of_it = format!("{to}-");
    if l.roots.iter().any(|r| r.link.starts_with(&of_it)) {
        return None;
    }
    Some(NoProfile {
        points_to: printable(&tilde(&to, &l.ctx)),
    })
}

pub fn your_names(places: &[Place]) -> Option<std::collections::BTreeSet<String>> {
    names_of(places, |k| k == Kind::Yours || config_kind(k))
}

/// What your config asks for, of what Installed has read: an update or a
/// rebuild changes the system's, and a profile's package of the same name
/// is another thing.
pub fn config_names(places: &[Place]) -> Option<std::collections::BTreeSet<String>> {
    names_of(places, config_kind)
}

fn config_kind(k: Kind) -> bool {
    matches!(
        k,
        Kind::Config | Kind::User | Kind::NotApplied | Kind::Modules
    )
}

fn names_of(
    places: &[Place],
    yours: impl Fn(Kind) -> bool,
) -> Option<std::collections::BTreeSet<String>> {
    let mut read = places.iter().filter(|p| yours(p.kind)).peekable();
    read.peek()?;
    Some(
        read.flat_map(|p| p.items.iter().map(|i| i.name.clone()))
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    #[test]
    fn an_answer_worked_out_another_way_is_not_read() {
        let o = super::Origins {
            system_path: "abc-system-path".into(),
            ..Default::default()
        };
        let kept = |format| {
            serde_json::to_vec(&super::KeptOrigins {
                format,
                origins: o.clone(),
            })
            .unwrap()
        };
        assert_eq!(
            super::kept_origins(&kept(super::WHY_INSTALLED)),
            Some(o.clone())
        );
        assert_eq!(super::kept_origins(&kept(super::WHY_INSTALLED - 1)), None);
        // What nix-trek 0.1 wrote, without a format.
        assert_eq!(super::kept_origins(&serde_json::to_vec(&o).unwrap()), None);
    }

    #[test]
    fn what_an_older_nix_trek_kept_goes_and_nothing_else() {
        let dir = std::env::temp_dir().join(format!("nix-trek-older-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let names = [
            "origins-4.json",
            "origins-5.json",
            "origins-5.123.part",
            "packages-1.tsv",
            "reading-0091d6fad28bc173.json",
            "why-installed.json",
            "nixpkgs-list.123.part",
            "config-0091d6fad28bc173.json",
            "flake-update-0091d6fad28bc173-77.lock",
        ];
        for n in names {
            std::fs::write(dir.join(n), "").unwrap();
        }
        std::fs::write(dir.join("packages-1.tsv"), "the list").unwrap();
        super::forget_old_names_in(&dir);
        // The list took a download: it's moved to its new name.
        let list = std::fs::read_to_string(dir.join("nixpkgs-list.tsv"));
        let mut left: Vec<String> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        left.sort();
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(list.unwrap(), "the list");
        // A config's reading of now stays (one named by version is told by
        // what's in it: config's own test); files being written stay.
        assert_eq!(
            left,
            [
                "config-0091d6fad28bc173.json",
                "flake-update-0091d6fad28bc173-77.lock",
                "nixpkgs-list.123.part",
                "nixpkgs-list.tsv",
                "origins-5.123.part",
                "why-installed.json",
            ]
        );
    }

    /// On a Mac before you install anything, ~/.nix-profile points to a
    /// profile that isn't there: only root's is listed, so yours is said
    /// to be missing. Once a generation of it is a root, it isn't.
    #[test]
    fn a_profile_that_points_nowhere_is_said() {
        let mut l =
            crate::fixture::with_root_at("/nix/var/nix/profiles/per-user/root/profile-1-link");
        l.ctx.home = Some("/homes/bob".into());
        assert_eq!(super::no_profile(&l), None);
        let at = "/homes/bob/.local/state/nix/profiles";
        l.ctx.nix_profile_nowhere = Some(format!("{at}/profile").into());
        let n = super::no_profile(&l).unwrap();
        assert_eq!(n.points_to, "~/.local/state/nix/profiles/profile");
        assert!(
            n.why().contains("~/.nix-profile points to ~/.local"),
            "{}",
            n.why()
        );
        let doc = crate::report::installed_doc(&l, None);
        assert_eq!(doc.no_profile, Some(n));
        // A generation of it is a root after all: it's there.
        l.ctx.nix_profile_nowhere = Some("/nix/var/nix/profiles/per-user/root/profile".into());
        assert_eq!(super::no_profile(&l), None);
    }

    fn item(name: &str, version: &str, takes: u64, origin: Option<Origin>) -> Item {
        Item {
            name: name.into(),
            version: version.into(),
            path: None,
            paths: vec![],
            bytes: takes,
            takes,
            origin,
            wraps: None,
        }
    }

    fn a_place(kind: Kind, items: Vec<Item>) -> Place {
        Place {
            kind,
            title: String::new(),
            note: None,
            items,
        }
    }

    #[test]
    fn what_a_config_brings_is_told_by_the_file_or_setting_that_asks() {
        let listed = |f: &str| Some(Origin::Listed { file: f.into() });
        let switch = |o: &str| {
            Some(Origin::Switch {
                option: o.into(),
                file: "configuration.nix".into(),
            })
        };
        let nixos = Some(Origin::Nixos {
            module: BASICS.into(),
        });
        let places = [
            a_place(
                Kind::Config,
                vec![
                    item("git", "2.51", 90, listed("configuration.nix")),
                    item("jq", "1.8", 10, listed("configuration.nix")),
                    item("man-db", "2.13", 12, switch("documentation.man.enable")),
                    item("htop", "3.4", 5, listed("extra.nix")),
                ],
            ),
            a_place(Kind::Nixos, vec![item("bash", "5.3", 300, nixos)]),
            // A profile's own: not the config's.
            a_place(Kind::Yours, vec![item("ripgrep", "15", 7, None)]),
        ];
        let c = config_cost(&places);
        let said: Vec<(&str, Option<&str>, u64)> = c
            .asks
            .iter()
            .map(|a| (a.file.as_str(), a.setting.as_deref(), a.bytes))
            .collect();
        // The biggest file first, its list before its settings.
        assert_eq!(
            said,
            [
                ("configuration.nix", None, 100),
                ("configuration.nix", Some("documentation.man.enable"), 12),
                ("extra.nix", None, 5),
            ]
        );
        assert_eq!(c.asks[0].packages, ["git", "jq"]);
        // By file: each once, with what it brings in all, its settings
        // under it.
        let files: Vec<(&str, u64, usize)> = c
            .by_file()
            .iter()
            .map(|f| (f.file, f.bytes, f.settings.len()))
            .collect();
        assert_eq!(files, [("configuration.nix", 112, 1), ("extra.nix", 5, 0)]);
        assert_eq!((c.nixos_bytes, c.nixos_packages), (300, 1));
    }

    #[test]
    fn a_package_stands_by_its_program_not_its_manual() {
        use crate::store::RawPath;
        let name = |c: char, n: &str| format!("{}-{n}", c.to_string().repeat(32));
        let raw = |c: char, n: &str, size: u64, refs: &[(char, &str)]| RawPath {
            came_from: Default::default(),
            name: name(c, n),
            nar_size: size,
            registration_time: 0,
            deriver: None,
            references: refs.iter().map(|(c, n)| name(*c, n)).collect(),
        };
        // Its developer manual is bigger than its program.
        let s = Snapshot::from_raw(
            vec![
                raw(
                    'p',
                    "profile",
                    1,
                    &[('c', "curl-8.20.0-bin"), ('d', "curl-8.20.0-devdoc")],
                ),
                raw('c', "curl-8.20.0-bin", 100, &[]),
                raw('d', "curl-8.20.0-devdoc", 500, &[]),
            ],
            &[],
        );
        let profile = s.lookup(&name('p', "profile")).unwrap();
        let all = items(&s, s.preds(), profile);
        assert_eq!(all.len(), 1);
        let path = all[0].path.map(|p| s.display_name(p));
        assert_eq!(path, Some("curl-8.20.0-bin"));
    }

    #[test]
    fn a_packages_versions_go_oldest_first() {
        use crate::store::RawPath;
        let name = |c: char, n: &str| format!("{}-{n}", c.to_string().repeat(32));
        let raw = |c: char, n: &str, size: u64, refs: &[(char, &str)]| RawPath {
            came_from: Default::default(),
            name: name(c, n),
            nar_size: size,
            registration_time: 0,
            deriver: None,
            references: refs.iter().map(|(c, n)| name(*c, n)).collect(),
        };
        let s = Snapshot::from_raw(
            vec![
                raw('p', "profile", 1, &[('a', "vim-10.1"), ('b', "vim-9.2")]),
                raw('a', "vim-10.1", 100, &[]),
                raw('b', "vim-9.2", 100, &[]),
            ],
            &[],
        );
        let profile = s.lookup(&name('p', "profile")).unwrap();
        let all = items(&s, s.preds(), profile);
        assert_eq!(all[0].version, "9.2, 10.1");
    }

    #[test]
    fn names_go_in_the_order_people_read_them() {
        let mut items = vec![
            item("acl", "", 1, None),
            item("R", "", 1, None),
            item("ark", "", 1, None),
            item("rsync", "", 1, None),
        ];
        by_name(&mut items);
        let names: Vec<&str> = items.iter().map(|i| i.name.as_str()).collect();
        assert_eq!(names, ["acl", "ark", "R", "rsync"]);
    }

    /// Running a specialisation, the whole system is the one it's in, as
    /// the system profile has it; running the system itself, that.
    #[test]
    fn a_specialisation_is_one_part_of_the_whole_system() {
        let d = crate::fixture::scratch("whole");
        let _ = std::fs::remove_dir_all(&d);
        let (top, gaming) = (d.join("nixos-system-pc"), d.join("nixos-system-pc-gaming"));
        std::fs::create_dir_all(top.join("specialisation")).unwrap();
        std::fs::create_dir_all(&gaming).unwrap();
        std::os::unix::fs::symlink(&gaming, top.join("specialisation/gaming")).unwrap();
        let profile = d.join("system");
        std::os::unix::fs::symlink(&top, &profile).unwrap();
        let whole = |running: &Path| super::whole_of(running, &profile);
        let top = std::fs::canonicalize(&top).unwrap();
        assert_eq!(whole(&gaming), Some(top.to_string_lossy().into_owned()));
        assert_eq!(
            super::specialisation_of(&gaming, &profile).as_deref(),
            Some("gaming")
        );
        assert_eq!(whole(&top), None);
    }

    #[test]
    fn worth_knowing_is_two_versions_or_two_places_of_your_own() {
        let places = [
            a_place(Kind::Config, vec![item("man-db", "2.13", 1, None)]),
            a_place(
                Kind::Yours,
                vec![
                    item("man-db", "2.13", 1, None),
                    item("fuse", "2.9.9, 3.17.4", 1, None),
                ],
            ),
            // In NixOS's too, but that one doesn't count.
            a_place(Kind::Nixos, vec![item("fuse", "3.17.4", 1, None)]),
        ];
        let n = notable(&places);
        assert_eq!(n.versions, ["fuse"]);
        assert_eq!(n.places, ["man-db"]);
        // Home Manager's packages, in its generation and in your profile:
        // one install.
        let at = |title: &str, name: &str| Place {
            title: title.into(),
            ..a_place(Kind::Yours, vec![item(name, "1", 1, None)])
        };
        let hm = [at("your profile", "git"), at(HOME_MANAGER, "git")];
        assert!(notable(&hm).places.is_empty());
        // Listed in your config too, it is in two.
        let both = [
            hm[0].clone(),
            hm[1].clone(),
            a_place(Kind::Config, vec![item("git", "1", 1, None)]),
        ];
        assert_eq!(notable(&both).places, ["git"]);
    }

    use super::*;

    /// What an update changes is the system's: a package of your own
    /// profile isn't one of your config's, though it is yours.
    #[test]
    fn your_profiles_are_yours_but_not_your_configs() {
        let item = |name: &str| Item::wanted(name, &Origin::Listed { file: "f".into() });
        let place = |kind: Kind, name: &str| Place {
            kind,
            title: String::new(),
            note: None,
            items: vec![item(name)],
        };
        let places = [place(Kind::Config, "git"), place(Kind::Yours, "ripgrep")];
        let names = |s: Option<BTreeSet<String>>| s.unwrap().into_iter().collect::<Vec<_>>();
        assert_eq!(names(super::your_names(&places)), ["git", "ripgrep"]);
        assert_eq!(names(super::config_names(&places)), ["git"]);
        assert_eq!(super::config_names(&places[1..]), None);
    }

    #[test]
    fn a_machine_name_counts_only_when_one_is_given() {
        let named = |flake: &str| match find_config(flake, true) {
            Some(Config::Flake { dir, exact, .. }) => (dir, exact),
            other => panic!("{other:?}"),
        };
        assert_eq!(
            named("/nonexistent/c#laptop"),
            ("/nonexistent/c".into(), true)
        );
        assert_eq!(named("/nonexistent/c#"), ("/nonexistent/c".into(), false));
        assert_eq!(named("/nonexistent/c"), ("/nonexistent/c".into(), false));
    }

    #[test]
    fn a_flake_built_system_is_told_from_a_channel_one() {
        assert!(flake_version("25.11.20261119.abc1234"));
        assert!(!flake_version("25.11.12484.abc1234"));
        assert!(!flake_version("25.11pre-git"));
    }

    fn p(n: &str) -> String {
        format!("/nix/store/{}-{n}", "a".repeat(32))
    }

    fn evaluated() -> Evaluated {
        let nixos = |f: &str| format!("{}/nixos/modules/{f}", p("nixpkgs"));
        let def = |file: String, names: &[&str]| Defined {
            file,
            paths: names.iter().map(|n| p(n)).collect(),
        };
        let switch = |option: &str, declared: String, file: String| Switched {
            option: option.into(),
            declared: vec![declared],
            files: vec![file],
            always: false,
            above: false,
            hidden: false,
        };
        Evaluated {
            system_path: p("system-path"),
            nixos_modules: nixos("").trim_end_matches('/').into(),
            source: Some(p("source")),
            inputs: vec![("ext".into(), p("source-ext"))],
            flake_text: Some(
                "modules = [ { environment.systemPackages = [ pkgs.inline ]; } ];".into(),
            ),
            specialisation: None,
            machine: None,
            users: vec![
                UserDefined {
                    user: "me".into(),
                    file: format!("{}/hosts/me.nix", p("source")),
                    paths: vec![p("hyfetch-2.0"), p("btop-1.4")],
                },
                // Home Manager's, from its module.
                UserDefined {
                    user: "me".into(),
                    file: format!("{}/nixos/common.nix", p("home-manager")),
                    paths: vec![p("home-manager-path")],
                },
            ],
            packages: vec![
                def(format!("{}/hosts/me.nix", p("source")), &["jq-1.8.1-bin"]),
                // Looks like NixOS's folder, but it's in your flake.
                def(
                    format!("{}/nixos/modules/x.nix", p("source")),
                    &["tree-2.2.1"],
                ),
                def("/etc/nixos/configuration.nix".into(), &["ripgrep-15.1.0"]),
                def(format!("{}/flake.nix", p("nixpkgs")), &["inline-1.0"]),
                def(nixos("programs/firefox.nix"), &["firefox-146.0"]),
                def(nixos("programs/nano.nix"), &["nano-8.7"]),
                def(nixos("misc/documentation.nix"), &["nixos-help"]),
                def(
                    nixos("config/system-path.nix"),
                    &["jq-1.8.1", "coreutils-9.8"],
                ),
                def(format!("{}/mod.nix", p("other-source")), &["sops-1.0"]),
                def(
                    format!("{}/nix/extmod.nix", p("source-ext")),
                    &["figlet-2.2.5"],
                ),
            ],
            switches: vec![
                switch(
                    "programs.firefox.enable",
                    nixos("programs/firefox.nix"),
                    format!("{}/hosts/me.nix", p("source")),
                ),
                // On, but by NixOS.
                switch(
                    "programs.nano.enable",
                    nixos("programs/nano.nix"),
                    nixos("programs/nano.nix"),
                ),
                // A detail of a module is yours; the module is not.
                switch(
                    "documentation.man.enable",
                    nixos("misc/documentation.nix"),
                    "/etc/nixos/configuration.nix".into(),
                ),
                switch(
                    "documentation.enable",
                    nixos("misc/documentation.nix"),
                    nixos("x.nix"),
                ),
            ],
        }
    }

    /// A terminal description's manual, which NixOS adds beside it, is
    /// asked for under the name the description is listed by.
    #[test]
    fn a_terminfos_manual_is_asked_for_by_its_name() {
        let mut e = evaluated();
        let conf = "/etc/nixos/configuration.nix".to_string();
        e.packages = vec![Defined {
            file: conf.clone(),
            paths: vec![
                p("ghostty-1.3.1-terminfo"),
                p("ghostty-1.3.1-man"),
                p("git-2.51-man"),
                p("git-2.51"),
            ],
        }];
        e.users = vec![UserDefined {
            user: "me".into(),
            file: conf,
            paths: vec![p("kitty-0.44-terminfo"), p("kitty-0.44-man")],
        }];
        let o = e.origins();
        let by: Vec<_> = o.by.keys().map(String::as_str).collect();
        assert_eq!(by, ["ghostty terminfo", "git"]);
        let mine: Vec<_> = o.users["me"].keys().map(String::as_str).collect();
        assert_eq!(mine, ["kitty terminfo"]);
    }

    #[test]
    fn flake_nix_only_when_it_names_the_package() {
        let mut e = evaluated();
        assert_eq!(e.origins().by["inline"].short(), "flake.nix");
        // Handed to nixosSystem by a helper in another file.
        e.flake_text = Some("nixosConfigurations.pc = mkHost ./hosts/pc;".into());
        assert_eq!(e.origins().by["inline"].short(), "your config");
        e.flake_text = None;
        assert_eq!(e.origins().by["inline"].short(), "your config");
        assert!(names("[ pkgs.inline ]", "inline"));
        assert!(!names("pkgs.inline-tools", "inline"));
        assert!(!names("my_inline", "inline"));
    }

    #[test]
    fn every_package_is_traced_to_who_asked() {
        let o = evaluated().origins();
        let is = |name: &str, want: &str| {
            let got = o.by.get(name).unwrap_or_else(|| panic!("no {name}"));
            assert_eq!(got.short(), want, "{name}: {got:?}");
        };
        // Listed by you and by NixOS: yours says more.
        is("jq", "hosts/me.nix");
        is("tree", "nixos/modules/x.nix");
        is("ripgrep", "configuration.nix");
        is("inline", "flake.nix");
        is("firefox", "programs.firefox.enable");
        is("nano", "programs/nano");
        is("nixos-help", "misc/documentation");
        is("coreutils", "NixOS basics");
        is("sops", "other-source/mod.nix");
        assert!(matches!(o.by["sops"], Origin::Module { .. }));
        assert!(matches!(o.by["nixos-help"], Origin::Nixos { .. }));
        // A flake input's module goes by the input's name.
        is("figlet", "ext/nix/extmod.nix");
        assert!(matches!(o.by["figlet"], Origin::Module { .. }));
    }

    #[test]
    fn a_copy_of_your_flake_is_yours() {
        let e = evaluated();
        // snowfall-lib reads a copy of it, named after it.
        let copy = format!(
            "/nix/store/{}-{}",
            "b".repeat(32),
            base_name_of(&p("source"))
        );
        let file = format!("{copy}/systems/fir.nix");
        assert_eq!(
            e.whose(&file),
            Origin::Listed {
                file: "systems/fir.nix".into()
            }
        );
        // Another flake's copy of its own isn't.
        let other = format!(
            "/nix/store/{}-{}/x.nix",
            "b".repeat(32),
            base_name_of(&p("other-source"))
        );
        assert!(matches!(e.whose(&other), Origin::Module { .. }));
    }

    #[test]
    fn a_module_can_turn_on_another() {
        let nixos = |f: &str| format!("{}/nixos/modules/{f}", p("nixpkgs"));
        let mine = || format!("{}/hosts/me.nix", p("source"));
        let mut e = evaluated();
        let mut add = |file: &str, pkg: &str, option: &str, by: String| {
            e.packages.push(Defined {
                file: nixos(file),
                paths: vec![p(pkg)],
            });
            e.switches.push(Switched {
                option: option.into(),
                declared: vec![nixos(file)],
                files: vec![by],
                always: false,
                above: false,
                hidden: false,
            });
        };
        add(
            "printing.nix",
            "cups-2.4",
            "services.printing.enable",
            mine(),
        );
        add(
            "colord.nix",
            "colord-1.4",
            "services.colord.enable",
            nixos("printing.nix"),
        );
        // No `enable`, only a switch of another name.
        add("fzf.nix", "fzf-0.70", "programs.fzf.keybindings", mine());
        // Its options are all in the folder of a switch in another module.
        add(
            "firewall-nftables.nix",
            "nixos-firewall-tool",
            "networking.firewall.enable",
            mine(),
        );
        // By something that is always there.
        add(
            "dbus.nix",
            "dbus-1.16",
            "services.dbus.enable",
            nixos("systemd.nix"),
        );
        for s in &mut e.switches {
            s.above = s.declared[0].contains("firewall");
        }
        let o = e.origins();
        let firewall = o.by["nixos-firewall-tool"].short();
        assert_eq!(firewall, "networking.firewall.enable");
        assert_eq!(o.by["colord"].short(), "services.printing.enable");
        assert_eq!(o.by["fzf"].short(), "programs.fzf.keybindings");
        assert!(matches!(o.by["dbus"], Origin::Nixos { .. }));
    }

    #[test]
    fn an_old_name_you_set_counts_as_asking() {
        let nixos = |f: &str| format!("{}/nixos/modules/{f}", p("nixpkgs"));
        let gnome = || nixos("services/desktop-managers/gnome.nix");
        let mut e = evaluated();
        e.packages.push(Defined {
            file: gnome(),
            paths: vec![p("gnome-shell-48.1")],
        });
        let switch = |option: &str, by: String, hidden| Switched {
            option: option.into(),
            declared: vec![gnome()],
            files: vec![by],
            always: false,
            above: false,
            hidden,
        };
        // The new name is set by the file that renamed it.
        e.switches.push(switch(
            "services.desktopManager.gnome.enable",
            gnome(),
            false,
        ));
        let old = "services.xserver.desktopManager.gnome.enable";
        let mine = format!("{}/hosts/me.nix", p("source"));
        e.switches.push(switch(old, mine.clone(), true));
        assert_eq!(e.origins().by["gnome-shell"].short(), old);
        // Hidden, but not yours: still NixOS's.
        e.switches.last_mut().unwrap().files = vec![gnome()];
        assert!(matches!(
            e.origins().by["gnome-shell"],
            Origin::Nixos { .. }
        ));
    }

    #[test]
    fn of_two_switches_as_short_the_one_you_set_counts() {
        let nixos = |f: &str| format!("{}/nixos/modules/{f}", p("nixpkgs"));
        let nvidia = || nixos("hardware/video/nvidia.nix");
        let mut e = evaluated();
        e.packages.push(Defined {
            file: nvidia(),
            paths: vec![p("nvidia-settings-580")],
        });
        let switch = |option: &str, by: String| Switched {
            option: option.into(),
            declared: vec![nvidia()],
            files: vec![by],
            always: false,
            above: false,
            hidden: false,
        };
        // On by default, and first by name.
        e.switches
            .push(switch("hardware.nvidia.gsp.enable", nvidia()));
        let mine = format!("{}/hosts/me.nix", p("source"));
        e.switches
            .push(switch("hardware.nvidia.modesetting.enable", mine));
        let o = e.origins();
        let got = o.by["nvidia-settings"].short();
        assert_eq!(got, "hardware.nvidia.modesetting.enable");
    }

    #[test]
    fn a_module_you_import_can_turn_one_on() {
        let nixos = |f: &str| format!("{}/nixos/modules/{f}", p("nixpkgs"));
        let theirs = || format!("{}/mod.nix", p("other-source"));
        let mut e = evaluated();
        e.packages.push(Defined {
            file: nixos("programs/mtr.nix"),
            paths: vec![p("mtr-0.95")],
        });
        let switch = |option: &str, declared: String, by: String| Switched {
            option: option.into(),
            declared: vec![declared],
            files: vec![by],
            always: false,
            above: false,
            hidden: false,
        };
        e.switches.push(switch(
            "programs.mtr.enable",
            nixos("programs/mtr.nix"),
            theirs(),
        ));
        let o = e.origins();
        assert_eq!(
            o.by["mtr"],
            Origin::Module {
                file: "other-source/mod.nix".into()
            }
        );
        // Unless you turned that one on with a switch of its own.
        let mine = format!("{}/hosts/me.nix", p("source"));
        e.switches.push(switch("my.tools.enable", theirs(), mine));
        assert_eq!(e.origins().by["mtr"].short(), "my.tools.enable");
    }

    #[test]
    fn a_modules_name_cant_reach_the_terminal() {
        let mut e = evaluated();
        let evil = format!("{}/n\x1b[33mYEL.nix", p("evil"));
        e.packages.push(Defined {
            file: evil,
            paths: vec![p("curl-8.0")],
        });
        let o = e.origins();
        assert_eq!(o.by["curl"].short(), "evil/n?[33mYEL.nix");
    }

    #[test]
    fn a_modules_file_is_named_as_it_can_be_opened() {
        let dir = scratch("module-file");
        std::fs::create_dir_all(dir.join("system")).unwrap();
        std::fs::write(dir.join("system/default.nix"), "{ }").unwrap();
        std::fs::write(dir.join("flake.nix"), "{ }").unwrap();
        std::fs::write(dir.join("my#notes.nix"), "{ }").unwrap();
        std::fs::write(dir.join("my"), "").unwrap();
        let d = dir.to_string_lossy();
        let folder = file_of(&format!("{d}/system"));
        let via = file_of("/s/modules/shell.nix, via option flake.modules.nixos.shell");
        let attr = file_of(&format!("{d}/flake.nix#nixosModules.default"));
        // A # of the file's own name stays, even with a file before it.
        let own = file_of(&format!("{d}/my#notes.nix"));
        let in_folder = file_of(&format!("{d}/system#x/default.nix"));
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(folder, format!("{d}/system/default.nix"));
        assert_eq!(via, "/s/modules/shell.nix");
        assert_eq!(attr, format!("{d}/flake.nix"));
        assert_eq!(own, format!("{d}/my#notes.nix"));
        assert_eq!(in_folder, format!("{d}/system#x/default.nix"));
    }

    #[test]
    fn what_users_are_given_is_traced_too() {
        let o = evaluated().origins();
        let item = |name: &str| Item {
            name: name.into(),
            version: "1".into(),
            path: Some(0),
            paths: vec![0],
            bytes: 1,
            takes: 1,
            origin: None,
            wraps: None,
        };
        let mut users = vec![("me".to_string(), vec![item("btop"), item("other")])];
        let wanted = by_user(&mut users, &o, |_, _| false);
        let names: Vec<_> = wanted.iter().map(|i| i.name.as_str()).collect();
        assert_eq!(names, ["hyfetch"]);
        assert_eq!(wanted[0].origin.as_ref().unwrap().short(), "hosts/me.nix");
        let btop = users[0].1[0].origin.as_ref().map(|o| o.short());
        assert_eq!(btop.as_deref(), Some("hosts/me.nix"));
        assert_eq!(users[0].1[1].origin, None);
        // Given all of it, nothing is missing.
        users[0].1.push(item("hyfetch"));
        assert!(by_user(&mut users, &o, |_, _| false).is_empty());
        // Or made from it, though it links nothing.
        users[0].1.pop();
        assert!(by_user(&mut users, &o, |u, n| (u, n) == ("me", "hyfetch")).is_empty());
    }

    #[test]
    fn a_config_whose_user_package_is_missing_is_not_applied() {
        // Users' packages aren't in `system-path`: one added to
        // users.users.me.packages leaves the system's packages as they were.
        let o = evaluated().origins();
        let have = |names: &[&str]| {
            let names = names.iter().map(|n| n.to_string()).collect();
            BTreeMap::from([("me".to_string(), names)])
        };
        let given = |have: BTreeMap<String, BTreeSet<String>>| {
            not_given(&o, |u, n| have.get(u).is_some_and(|h| h.contains(n))).is_empty()
        };
        assert!(!given(have(&["btop"])));
        assert!(!given(BTreeMap::new()));
        assert!(given(have(&["btop", "hyfetch", "other"])));
    }

    /// An environment is made from more than it refers to: cacert puts its
    /// files only in /etc, which a system's packages don't link, so its
    /// recipe is what names it (as built in the VM: the system's packages
    /// with cacert and hello refer to hello alone).
    #[test]
    fn what_links_nothing_is_still_what_it_was_made_from() {
        let p = |c: char, n: &str| format!("/nix/store/{}-{n}", c.to_string().repeat(32));
        let (out, cacert, hello) = (
            p('o', "system-path"),
            p('c', "nss-cacert-3.123"),
            p('h', "hello-2.12.2"),
        );
        let man = p('m', "hello-2.12.2-man");
        let pkgs = format!(
            r#"[{{\"paths\":[\"{cacert}\"],\"priority\":5}},{{\"paths\":[\"{hello}\",\"{man}\"],\"priority\":5}}]"#
        );
        let drv = format!(
            r#"Derive([("out","{out}","","")],[],[],"x86_64-linux","/bin/sh",[],[("out","{out}"),("pkgs","{pkgs}")])"#
        );
        let made = names_made(&drv).unwrap();
        assert!(made.contains("nss-cacert"), "{made:?}");
        assert!(made.contains("hello"), "{made:?}");
        // The system's packages, not applied: what the recipe names isn't
        // missing.
        let o = evaluated().origins();
        let v = split(vec![], &o, false, |n| n == "ripgrep");
        let missing = v.iter().filter(|g| g.0 == Kind::NotApplied);
        let missing: Vec<&str> = missing
            .flat_map(|g| g.2.iter().map(|i| i.name.as_str()))
            .collect();
        assert!(!missing.contains(&"ripgrep"), "{missing:?}");
        assert!(missing.contains(&"tree"), "{missing:?}");
    }

    #[test]
    fn what_a_running_specialisation_adds_is_its_files() {
        let mut e = evaluated();
        e.specialisation = Some(Special {
            name: "work".into(),
            file: Some(format!("{}/hosts/me.nix", p("source"))),
            paths: vec![p("htop-3.4"), p("jq-1.8.1")],
        });
        let o = e.origins();
        let htop = &o.by["htop"];
        assert_eq!(htop.short(), "specialisation.work");
        assert!(matches!(htop, Origin::Switch { file, .. } if file == "hosts/me.nix"));
        // What the rest of the config lists stays as it says.
        assert_eq!(o.by["jq"].short(), "hosts/me.nix");
    }

    #[test]
    fn the_system_splits_by_who_asked() {
        let o = evaluated().origins();
        let item = |name: &str| Item {
            name: name.into(),
            version: "1".into(),
            path: Some(0),
            paths: vec![0],
            bytes: 1,
            takes: 1,
            origin: None,
            wraps: None,
        };
        let here = || {
            ["jq", "firefox", "nano", "sops", "stray"]
                .map(item)
                .to_vec()
        };
        let names = |v: &[(Kind, &str, Vec<Item>)], k: Kind| -> Vec<String> {
            v.iter()
                .filter(|g| g.0 == k)
                .flat_map(|g| g.2.iter().map(|i| i.name.clone()))
                .collect()
        };
        // Applied: what can't be traced came along with the rest.
        let v = split(here(), &o, true, |_| false);
        assert_eq!(names(&v, Kind::Config), ["jq", "firefox"]);
        assert_eq!(names(&v, Kind::Nixos), ["nano", "stray"]);
        assert_eq!(names(&v, Kind::Modules), ["sops"]);
        assert!(names(&v, Kind::NotApplied).is_empty());
        // Not applied: what's missing, and what's left over.
        let v = split(here(), &o, false, |_| false);
        assert_eq!(names(&v, Kind::NotApplied), ["inline", "ripgrep", "tree"]);
        assert_eq!(names(&v, Kind::Gone), ["stray"]);
        // Nothing is lost or counted twice.
        let n: usize = v.iter().map(|g| g.2.len()).sum();
        assert_eq!(n, 5 + 3);
    }

    #[test]
    fn profiles_say_what_was_typed() {
        let jq = p("jq-1.8.1-bin");
        let v3 = format!(
            r#"{{"elements":{{"jq":{{"attrPath":"legacyPackages.x86_64-linux.jq","originalUrl":"flake:nixpkgs","storePaths":["{jq}"]}}}},"version":3}}"#
        );
        assert_eq!(parse_manifest(&v3)["jq"], "nixpkgs#jq");
        let v2 = format!(r#"{{"elements":[{{"storePaths":["{jq}"]}}],"version":2}}"#);
        assert_eq!(parse_manifest(&v2)["jq"], "a store path");
        assert!(parse_manifest("nonsense").is_empty());
    }

    #[test]
    fn an_error_in_a_file_of_yours_says_where() {
        let config = Config::Flake {
            dir: "/homes/me/cfg".into(),
            name: "pc".into(),
            exact: true,
        };
        let reader = Reader {
            config: &config,
            flake: Some(crate::flake::Resolved {
                url: "path:/homes/me/cfg".into(),
                folder: Some("/homes/me/cfg".into()),
                store: Some("/nix/store/abc-source".into()),
                flake_nix: None,
            }),
            downloads: false,
            writes: false,
        };
        let said = |stderr: &str| reader.complaint(stderr);
        let e = "error:\n       … while calling\n         at /nix/store/n-source/lib/modules.nix:1:2:\n\n       error: undefined variable 'foo'\n       at /nix/store/abc-source/hosts/pc.nix:5:17:\n            4| {\n";
        assert_eq!(said(e), "undefined variable 'foo' (hosts/pc.nix, line 5)");
        // Not where in nixpkgs.
        let e = "error: infinite recursion encountered\n       at /nix/store/n-source/lib/modules.nix:809:9:\n";
        assert_eq!(said(e), "infinite recursion encountered");
        assert_eq!(
            place("error: x\n  at a:b.nix:3:4:"),
            Some(("a:b.nix".into(), 3))
        );
        assert_eq!(place("error: x"), None);
        // A config of channels: a file of yours is any outside the store,
        // but what Nix calls no file isn't one.
        let file = Reader {
            config: &Config::File,
            flake: None,
            downloads: false,
            writes: false,
        };
        let e = "error: undefined variable 'foo'\n       at /etc/nixos/hosts.nix:5:17:\n";
        assert_eq!(
            file.complaint(e),
            "undefined variable 'foo' (/etc/nixos/hosts.nix, line 5)"
        );
        let e = "error: undefined variable 'foo'\n       at «string»:12:5:\n";
        assert_eq!(file.complaint(e), "undefined variable 'foo'");
    }

    #[test]
    fn a_read_is_offline_unless_downloads_are_let() {
        // Only a config of channels reads with the network: a flake's
        // inputs are fetched first, and its read stays offline.
        let config = Config::File;
        let mut reader = Reader {
            config: &config,
            flake: None,
            downloads: false,
            writes: false,
        };
        let proxied = |c: &Command| c.get_envs().any(|(k, v)| k == "https_proxy" && v.is_some());
        let env = |c: &Command, key: &str| {
            c.get_envs()
                .find(|(k, _)| *k == key)
                .and_then(|(_, v)| v.map(|v| v.to_owned()))
        };
        assert!(proxied(&reader.command()));
        reader.downloads = true;
        let c = reader.command();
        assert!(!proxied(&c));
        // Still: nothing refreshed, nothing asked on the terminal.
        assert!(c.get_args().any(|a| a == "tarball-ttl"));
        assert_eq!(
            env(&c, "GIT_TERMINAL_PROMPT").as_deref(),
            Some("0".as_ref())
        );
        let said = "it needs github:a/b, which isn't on this machine yet, and so on";
        assert!(needs_download(said));
        // After a flake's inputs were fetched: what it fetches while read.
        let flake = Config::Flake {
            dir: "/c".into(),
            name: "pc".into(),
            exact: true,
        };
        let after = fetched_while_read(&flake, true, said.into());
        assert!(
            after.contains("while it's read") && after.contains("dry-build --flake"),
            "{after}"
        );
        assert_eq!(fetched_while_read(&flake, false, said.into()), said);
        assert_eq!(fetched_while_read(&Config::File, true, said.into()), said);
        assert!(!needs_download("undefined variable 'foo'"));
    }

    #[test]
    fn errors_name_the_flake_nix_nix_reads() {
        let config = Config::Flake {
            dir: "/homes/me/cfg/hosts".into(),
            name: "pc".into(),
            exact: true,
        };
        let said = |flake_nix: Option<&str>| {
            let reader = Reader {
                config: &config,
                flake: Some(crate::flake::Resolved {
                    url: "path:/homes/me/cfg".into(),
                    folder: Some("/homes/me/cfg".into()),
                    store: None,
                    flake_nix: flake_nix.map(PathBuf::from),
                }),
                downloads: false,
                writes: false,
            };
            let c = reader.command();
            let mut envs = c.get_envs();
            let dir = envs.find(|(k, _)| *k == "NIX_TREK_CONFIG_DIR");
            dir.and_then(|(_, v)| v)
                .map(|v| v.to_string_lossy().into_owned())
        };
        assert_eq!(
            said(Some("/homes/me/cfg")).as_deref(),
            Some("/homes/me/cfg")
        );
        assert_eq!(said(None).as_deref(), Some("/homes/me/cfg/hosts"));
    }

    #[test]
    fn an_answer_that_isnt_utf8_is_still_read() {
        let mut c = Command::new("sh");
        c.args(["-c", r#"printf '["caf\351"]'"#]);
        let read: Result<Vec<String>, String> = read(c);
        assert_eq!(read, Ok(vec!["caf\u{fffd}".to_string()]));
    }

    #[test]
    fn nix_errors_shrink_to_their_cause() {
        let s = "error:\n  … while evaluating\n   at x.nix\n\n   error: undefined variable 'foo'\n   at y.nix:1:2";
        assert_eq!(complaint(s), "undefined variable 'foo'");
        assert_eq!(complaint(""), "Nix could not evaluate it");
    }

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("trek-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::canonicalize(dir).unwrap()
    }

    #[test]
    fn a_linked_flake_nix_is_read_where_it_is() {
        let dir = scratch("linked");
        let (etc, real) = (dir.join("etc"), dir.join("home/me/nixos"));
        std::fs::create_dir_all(&etc).unwrap();
        std::fs::create_dir_all(&real).unwrap();
        std::fs::write(real.join("flake.nix"), "{}").unwrap();
        assert_eq!(default_flake(&etc), None);
        std::os::unix::fs::symlink(real.join("flake.nix"), etc.join("flake.nix")).unwrap();
        assert_eq!(default_flake(&etc), Some(real.clone()));
        std::fs::remove_file(etc.join("flake.nix")).unwrap();
        std::fs::write(etc.join("flake.nix"), "{}").unwrap();
        assert_eq!(default_flake(&etc), Some(etc));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn errors_say_what_to_do() {
        let flake = Config::Flake {
            dir: "/homes/me/nixos".into(),
            name: "pc".into(),
            exact: true,
        };
        let e = "Failed to open archive (Source threw exception: error: unable to download \
                 'https://x.org/m.tar.gz': Could not connect to server (7) Failed to connect \
                 to x.org port 443 via 127.0.0.1 after 0 ms)";
        let said = explain(&flake, e, true);
        assert!(
            said.starts_with("it needs https://x.org/m.tar.gz, which isn't"),
            "{said}"
        );
        assert!(
            said.contains("nixos-rebuild dry-build --flake '/homes/me/nixos#pc'"),
            "{said}"
        );
        assert!(!explain(&Config::File, e, true).contains("--flake"));
        // Online, a failed download is just that.
        assert!(explain(&flake, e, false).starts_with("Failed to open archive"));
        let e =
            "Failed to fetch git repository ssh://git@x.org/m : fatal: transport 'ssh' not allowed";
        assert!(explain(&flake, e, true).starts_with("it needs ssh://git@x.org/m,"));
        let e = "opening Git repository \"/etc/nixos\": repository path '/etc/nixos' is not owned \
                 by current user";
        let said = explain(&flake, e, true);
        assert!(
            said.ends_with("git config --global --add safe.directory /etc/nixos"),
            "{said}"
        );
        let e = "opening file '/homes/me/nixos/secret.key': Permission denied";
        assert!(explain(&flake, e, true).contains("Keep it elsewhere"));
        let e = "file '/homes/me/nixos/sock' has an unsupported type";
        assert!(explain(&flake, e, true).contains("Keep it elsewhere"));
        // Not in the flake's folder: Nix's word alone.
        let e = "opening file '/etc/shadow': Permission denied";
        assert_eq!(explain(&flake, e, true), e);
        // Something to build first, which nix-trek doesn't.
        for e in [
            "Unable to start any build; either increase '--max-jobs' or enable remote builds.",
            "path '/nix/store/1zqm-trek-ifd.drv' is not valid",
        ] {
            let said = explain(&flake, e, true);
            assert!(said.contains("import from derivation"), "{said}");
            assert!(said.contains("nixos-rebuild dry-build --flake"), "{said}");
        }
        // Something new to put in the store, which nix-trek's reads don't.
        let e = "path '/nix/store/camlb60zh858qga93ms8nd7xf2fblxw7-3bg9y1zz62j560nfhznizjgqijrmw8yh-source' is not valid";
        let said = explain(&flake, e, true);
        assert!(said.contains("puts something new in the store"), "{said}");
        assert!(said.contains("nixos-rebuild dry-build --flake"), "{said}");
    }

    #[test]
    fn a_file_git_doesnt_know_is_named() {
        let dir = scratch("unknown");
        let git = |args: &[&str]| {
            let ok = Command::new("git")
                .arg("-C")
                .arg(&dir)
                .args(["-c", "user.name=x", "-c", "user.email=x@x"])
                .args(args)
                .output()
                .is_ok_and(|o| o.status.success());
            assert!(ok, "git {args:?}");
        };
        git(&["init", "-q"]);
        std::fs::create_dir(dir.join("nixos")).unwrap();
        for f in ["nixos/flake.nix", "nixos/new file.nix", "nixos/secret.nix"] {
            std::fs::write(dir.join(f), "{}").unwrap();
        }
        std::fs::write(dir.join(".gitignore"), "secret.nix\n").unwrap();
        git(&["add", "nixos/flake.nix", ".gitignore"]);
        git(&["commit", "-qm", "x"]);
        let flake = Config::Flake {
            dir: dir.join("nixos").to_string_lossy().into_owned(),
            name: "pc".into(),
            exact: true,
        };
        let store = "/nix/store/0123456789abcdfghijklmnpqrsvwxyz-source";
        let e = format!("path '{store}/nixos/new file.nix' does not exist");
        let said = explain(&flake, &e, true);
        let add = format!("git -C {} add 'nixos/new file.nix'", dir.display());
        assert!(
            said.starts_with("Git doesn't know nixos/new file.nix"),
            "{said}"
        );
        assert!(said.ends_with(&add), "{said}");
        let e =
            format!("getting status of '{store}/nixos/new file.nix': No such file or directory");
        assert!(explain(&flake, &e, true).ends_with(&add), "Lix");
        let e = format!(
            "Path 'nixos/new file.nix' in the repository \"{}\" is not tracked by Git.",
            dir.display()
        );
        assert!(explain(&flake, &e, true).ends_with(&add), "Nix 2.36");
        let e = format!("path '{store}/nixos/secret.nix' does not exist");
        assert!(explain(&flake, &e, true).starts_with("Git ignores nixos/secret.nix"));
        // Known to Git, or not there at all: something else is wrong.
        let e = format!("path '{store}/nixos/flake.nix' does not exist");
        assert_eq!(explain(&flake, &e, true), e);
        let e = format!("path '{store}/nixos/gone.nix' does not exist");
        assert_eq!(explain(&flake, &e, true), e);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn without_origins_the_system_is_one_group() {
        let l = crate::fixture::loaded();
        let v = places(&l, None);
        assert!(v.iter().all(|p| p.kind != Kind::Config));
        assert!(v.windows(2).all(|w| w[0].kind <= w[1].kind));
    }

    /// Profile manifests made up and damaged (Nix's two shapes): what each
    /// package was installed as, or nothing, and it prints as text.
    #[test]
    fn fuzzed_manifests_read_safely() {
        let good = r#"{"version": 3, "elements": {"jq": {"active": true,
            "attrPath": "legacyPackages.x86_64-linux.jq", "originalUrl": "flake:nixpkgs",
            "storePaths": ["/nix/store/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa-jq-1.8.1-bin"]}}}"#;
        let old = r#"{"version": 2, "elements": [{"attrPath": "packages.x.y", "originalUrl": "github:a/b",
            "storePaths": ["/nix/store/bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb-y-2"]}]}"#;
        let pieces = [
            "{",
            "}",
            "[",
            "]",
            "\"",
            ":",
            ",",
            "legacyPackages.",
            "flake:",
            "#",
            "null",
        ];
        let mut rng = crate::fuzz::Rng::new(92);
        for _ in 0..20_000 {
            let from = if rng.one_in(2) { good } else { old };
            let text = rng.mutate(from, &pieces);
            for what in parse_manifest(&text).into_values() {
                assert!(crate::fuzz::safe_to_print(&what), "{text:?}: {what:?}");
            }
        }
    }
}
