//! GC roots, each with the reason it exists.
//!
//! The list comes from `nix-store --gc --print-roots`: only the Nix daemon can
//! see every running program's roots, and this is exactly the set gc uses.
//! (There is no equivalent in the new `nix` CLI.)
//!
//! As a normal user, roots held by running programs come back as
//! `{censored}`. They still count, and we still know what they hold; we just
//! cannot say which program holds them. They are marked `hidden`, never
//! dropped.

use std::path::{Path, PathBuf};
use std::process::Command;

use serde::Serialize;

/// Why a root exists. Serialised as `{"kind": "...", ...}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum RootKind {
    /// `/nix/var/nix/profiles/system-N-link`
    SystemGeneration {
        generation: u32,
    },
    /// `/run/current-system`
    CurrentSystem,
    /// `/run/booted-system`
    BootedSystem,
    /// A generation of a user or default profile (`profile-N-link`).
    ProfileGeneration {
        profile: String,
        generation: u32,
    },
    /// A generation of a channels profile (nixpkgs sources).
    ChannelsGeneration {
        profile: String,
        generation: u32,
    },
    /// A Home Manager generation.
    HomeManagerGeneration {
        generation: u32,
    },
    /// Home Manager's own link to the generation in use
    /// (`~/.local/state/home-manager/gcroots/current-home`).
    CurrentHome,
    /// A `result` link left by `nix build` or `nix-build`.
    BuildResult,
    /// A development shell kept by direnv, devenv, devbox or `nix develop
    /// --profile`.
    DevShell,
    /// Held by a running program.
    RunningProgram,
    /// Nix's own cache (e.g. the flake registry).
    NixCache,
    Other,
}

/// The broad groups the overview adds space up by.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Category {
    SystemGenerations,
    ProfileGenerations,
    Channels,
    BuildResults,
    DevShells,
    RunningPrograms,
    Other,
}

impl Category {
    pub const ALL: [Category; 7] = [
        Category::SystemGenerations,
        Category::ProfileGenerations,
        Category::Channels,
        Category::BuildResults,
        Category::DevShells,
        Category::RunningPrograms,
        Category::Other,
    ];

    pub fn bit(self) -> u8 {
        1 << (self as u8)
    }

    /// Plural label, as the overview uses it: "system generations".
    pub fn label(self) -> &'static str {
        match self {
            Category::SystemGenerations => "system generations",
            Category::ProfileGenerations => "profile generations",
            Category::Channels => "channels",
            Category::BuildResults => "build results",
            Category::DevShells => "dev shells",
            Category::RunningPrograms => "running programs",
            Category::Other => "other roots",
        }
    }

    /// Its word in a path's "kept by" ("profiles + builds"), and over the
    /// roots grouped by kind that explain it.
    pub fn short(self) -> &'static str {
        match self {
            Category::SystemGenerations => "system",
            Category::ProfileGenerations => "profiles",
            Category::Channels => "channels",
            Category::BuildResults => "builds",
            Category::DevShells => "dev shells",
            Category::RunningPrograms => "running",
            Category::Other => "other",
        }
    }

    pub fn from_bits(mask: u8) -> impl Iterator<Item = Category> {
        Category::ALL
            .into_iter()
            .filter(move |c| mask & c.bit() != 0)
    }
}

/// The shape a root is drawn with, on every face (docs/design/design.md's "Visual
/// language": the shape is what a thing is). A generation is a root too,
/// one a profile keeps, but it is drawn as the generation it is: `◉`
/// wherever it is named, on its page or among the roots. Every other root
/// (a build result, a dev shell, a running program, any other link) is a
/// `◆`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shape {
    Generation,
    Root,
}

impl Shape {
    /// The shape of the links of one root: a generation's when any of them
    /// is a generation link (`/run/current-system` goes with its
    /// generation's).
    pub fn of<'a>(links: impl IntoIterator<Item = &'a Root>) -> Shape {
        match links.into_iter().any(|r| r.kind.is_generation()) {
            true => Shape::Generation,
            false => Shape::Root,
        }
    }

    /// Its mark, as the app and the CLI's text draw it.
    pub fn mark(self) -> &'static str {
        match self {
            Shape::Generation => "◉",
            Shape::Root => "◆",
        }
    }
}

impl RootKind {
    /// A generation's link: `system-6-link`, a profile's, a channels
    /// profile's, Home Manager's. `/run/current-system` and the like point
    /// at one but aren't one.
    pub fn is_generation(&self) -> bool {
        matches!(
            self,
            RootKind::SystemGeneration { .. }
                | RootKind::ProfileGeneration { .. }
                | RootKind::ChannelsGeneration { .. }
                | RootKind::HomeManagerGeneration { .. }
        )
    }

    pub fn category(&self) -> Category {
        match self {
            RootKind::SystemGeneration { .. }
            | RootKind::CurrentSystem
            | RootKind::BootedSystem => Category::SystemGenerations,
            RootKind::ProfileGeneration { .. }
            | RootKind::HomeManagerGeneration { .. }
            | RootKind::CurrentHome => Category::ProfileGenerations,
            RootKind::ChannelsGeneration { .. } => Category::Channels,
            RootKind::BuildResult => Category::BuildResults,
            RootKind::DevShell => Category::DevShells,
            RootKind::RunningProgram => Category::RunningPrograms,
            RootKind::NixCache | RootKind::Other => Category::Other,
        }
    }
}

/// How sure we are about a root's kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Attribution {
    /// Nix's own naming says what it is (generation links, /run links,
    /// running-program roots).
    Known,
    /// Guessed from the link's name or location (`result`, `.direnv`).
    Inferred,
    /// No idea; shown as "other".
    Unknown,
}

/// One line of `--print-roots`.
#[derive(Debug, Clone, Serialize)]
pub struct Root {
    /// Where the root lives: a symlink, `/proc/<pid>/…`, or `{censored}`.
    pub link: String,
    /// The store path (or a path inside one) it keeps alive.
    pub target: String,
    #[serde(flatten)]
    pub kind: RootKind,
    pub attribution: Attribution,
    /// True when this is the generation its profile currently points to.
    pub current: bool,
    /// True when Nix hid the holder from us (needs root to see).
    pub hidden: bool,
    /// For running programs, the program's name when it can be read.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub process: Option<String>,
}

/// Whether to read roots through sudo.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sudo {
    No,
    /// sudo may ask for a password on the terminal (CLI).
    Ask,
    /// Fail rather than prompt (TUI, after `sudo -v` already succeeded).
    NoPrompt,
}

/// Where a program is, for sudo, whose own PATH may leave Nix out.
pub(crate) fn program(name: &str) -> PathBuf {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let found = std::env::split_paths(&path)
        .map(|d| d.join(name))
        .find(|p| p.is_absolute() && p.exists());
    found.unwrap_or_else(|| name.into())
}

/// A command that couldn't start, named by the program that didn't: with
/// sudo, that's sudo (a machine with doas or run0 has none), not Nix.
pub(crate) fn cannot_run(cmd: &Command, e: &std::io::Error) -> String {
    format!("cannot run {}: {e}", cmd.get_program().to_string_lossy())
}

/// Whether sudo would have to ask for a password now: what it was given
/// has lapsed. Asked of sudo itself (`sudo -n -v` fails only then, or with
/// no sudo at all), not read from what it said.
pub fn sudo_lapsed() -> bool {
    let ok = Command::new("sudo")
        .args(["-n", "-v"])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
    !ok.is_ok_and(|s| s.success())
}

/// Runs `nix-store --gc --print-roots` and parses it. With `sudo`, runs
/// only that command through sudo: nix-trek itself never runs elevated for
/// this.
pub fn list_roots(sudo: Sudo) -> Result<Vec<Root>, String> {
    let mut cmd = match sudo {
        Sudo::No => Command::new("nix-store"),
        Sudo::Ask => {
            let mut c = Command::new("sudo");
            c.arg(program("nix-store"));
            c
        }
        Sudo::NoPrompt => {
            let mut c = Command::new("sudo");
            c.arg("-n").arg(program("nix-store"));
            c
        }
    };
    cmd.args(["--gc", "--print-roots"]);
    // sudo may need to ask for a password on the terminal.
    cmd.stdin(std::process::Stdio::inherit());
    // It can take a while (the daemon looks through every process for
    // what it uses): a face says so, with no limit, as slow isn't stuck.
    let waiting = crate::children::waiting_on("nix-store --gc --print-roots".into(), None);
    let out = cmd.output().map_err(|e| cannot_run(&cmd, &e))?;
    drop(waiting);
    if !out.status.success() {
        // It may quote a link's name, which anyone can choose.
        let said: Vec<String> = String::from_utf8_lossy(&out.stderr)
            .trim()
            .lines()
            .map(printable)
            .collect();
        return Err(format!(
            "nix-store --gc --print-roots failed: {}",
            said.join("\n")
        ));
    }
    let ctx = Context::detect();
    read_roots(&String::from_utf8_lossy(&out.stdout), &ctx)
}

/// The roots Nix printed, or why there's no reading them: if it said
/// something and none of it is a root, the way it says them has changed, and
/// taking that for "no roots" would call the whole store garbage. Nothing at
/// all can be true (a fresh machine).
fn read_roots(text: &str, ctx: &Context) -> Result<Vec<Root>, String> {
    let mut roots = parse_roots(text, ctx);
    roots.iter_mut().for_each(check_link);
    match text.lines().find(|l| !l.trim().is_empty()) {
        Some(first) if roots.is_empty() => Err(format!(
            "nix-store --gc --print-roots said something nix-trek can't read: {}",
            printable(first.trim())
        )),
        _ => Ok(roots),
    }
}

/// What classification needs to know about the machine.
#[derive(Debug, Clone, Default)]
pub struct Context {
    pub home: Option<PathBuf>,
    /// Where Nix keeps a new profile of yours: `$XDG_STATE_HOME/nix/profiles`,
    /// else `~/.local/state/nix/profiles`.
    pub profiles: Option<PathBuf>,
    /// Read `/proc/<pid>/comm` for running programs (Linux only).
    pub read_proc: bool,
    /// Look at this machine's files: a profile's link, to tell its
    /// generation in use, and who owns a profiles folder. Only for this
    /// machine's roots (`detect`): a made-up store in a test isn't this
    /// machine's, whatever its links are called.
    pub read_links: bool,
    /// Your user name (`USER`): `per-user/<name>` is yours.
    pub user: Option<String>,
    /// Where `~/.nix-profile` points, when that is nowhere: the profile
    /// it names isn't there (nothing installed into it yet).
    pub nix_profile_nowhere: Option<PathBuf>,
}

impl Context {
    pub fn detect() -> Context {
        let home = home(std::env::var_os("HOME"));
        Context {
            nix_profile_nowhere: home.as_deref().and_then(nowhere),
            home,
            profiles: your_profiles(),
            read_proc: Path::new("/proc/self/comm").exists(),
            read_links: true,
            user: std::env::var("USER").ok().filter(|u| !u.is_empty()),
        }
    }
}

/// Where `~/.nix-profile` points when it's a link that leads nowhere.
/// Only reads the link.
fn nowhere(home: &Path) -> Option<PathBuf> {
    let link = home.join(".nix-profile");
    let to = std::fs::read_link(&link).ok()?;
    let to = match to.is_absolute() {
        true => to,
        false => home.join(to),
    };
    (!link.exists()).then_some(to)
}

/// A home folder that is one: an empty HOME, or `/` (some services and
/// containers have it), would make every path somebody's own, and a
/// relative one is no folder in particular.
fn home(var: Option<std::ffi::OsString>) -> Option<PathBuf> {
    var.map(PathBuf::from)
        .filter(|h| h.is_absolute() && h.parent().is_some())
}

/// Where Nix keeps a new profile of yours.
pub fn your_profiles() -> Option<PathBuf> {
    let dir = crate::dirs::xdg("XDG_STATE_HOME", ".local/state")?.join("nix/profiles");
    // Never Nix's own folder of everyone's (XDG_STATE_HOME=/nix/var): what
    // is there is the system's and others', not yours.
    (!dir.starts_with("/nix/var/nix")).then_some(dir)
}

/// Parses `--print-roots` output. Lines look like
/// `LINK -> TARGET`; Nix 2.35 quotes LINK, older versions do not.
pub fn parse_roots(text: &str, ctx: &Context) -> Vec<Root> {
    let mut roots = Vec::new();
    for line in text.lines() {
        let Some((link, target)) = line.rsplit_once(" -> ") else {
            continue;
        };
        let link = unquote(link.trim());
        // Nix's, but before 2.35 a link's name with a line break in it
        // could make a line of its own, target and all: it is said as text.
        let target = printable(target.trim());
        if !target.starts_with("/nix/store/") {
            continue;
        }
        roots.push(classify(&link, target, ctx));
    }
    roots
}

fn unquote(s: &str) -> String {
    if s.len() >= 2 && s.starts_with('"') && s.ends_with('"') {
        s[1..s.len() - 1]
            .replace("\\\"", "\"")
            .replace("\\\\", "\\")
    } else {
        s.to_string()
    }
}

/// A generation, or what runs or was booted, is only taken for one when its
/// link really points where Nix said. Before Nix 2.35 a link's name with a
/// line break in it printed as two lines, and the second could pass for any
/// generation (another user's doing, to have a booted one deleted). Such a
/// root is still a root, of a kind nobody can tell.
fn check_link(root: &mut Root) {
    use RootKind::*;
    let generation = matches!(
        root.kind,
        SystemGeneration { .. }
            | CurrentSystem
            | BootedSystem
            | ProfileGeneration { .. }
            | ChannelsGeneration { .. }
            | HomeManagerGeneration { .. }
    );
    if !generation {
        return;
    }
    let link = Path::new(&root.link);
    let points_there = match std::fs::read_link(link) {
        Ok(to) => link.parent().unwrap_or(Path::new("/")).join(to) == Path::new(&root.target),
        // Somebody else's: no telling, and no reason to doubt it.
        Err(e) => e.kind() == std::io::ErrorKind::PermissionDenied,
    };
    if !points_there {
        root.kind = RootKind::Other;
        root.attribution = Attribution::Unknown;
        root.current = false;
    }
}

/// Classifies one root by its link.
pub fn classify(link: &str, target: String, ctx: &Context) -> Root {
    let mut root = Root {
        link: link.to_string(),
        target,
        kind: RootKind::Other,
        attribution: Attribution::Known,
        current: false,
        hidden: false,
        process: None,
    };
    // Runtime roots: `{censored}` (hidden), `{lsof}`, `{memory}`, or /proc/…
    if link.starts_with('{') {
        root.kind = RootKind::RunningProgram;
        root.hidden = link == "{censored}";
        return root;
    }
    if let Some(rest) = link.strip_prefix("/proc/") {
        root.kind = RootKind::RunningProgram;
        if ctx.read_proc
            && let Some(pid) = rest
                .split('/')
                .next()
                .filter(|p| p.chars().all(|c| c.is_ascii_digit()))
        {
            root.process = std::fs::read_to_string(format!("/proc/{pid}/comm"))
                .ok()
                .map(|s| s.trim().to_string());
        }
        return root;
    }
    match link {
        "/run/current-system" => {
            root.kind = RootKind::CurrentSystem;
            root.current = true;
            return root;
        }
        "/run/booted-system" => {
            root.kind = RootKind::BootedSystem;
            return root;
        }
        _ => {}
    }
    let path = Path::new(link);
    let file = path.file_name().and_then(|f| f.to_str()).unwrap_or("");
    if file == "current-home" && home_manager_roots(path) {
        root.kind = RootKind::CurrentHome;
        root.current = true;
        return root;
    }
    // A dev shell's own profile is no history to go back to.
    let dir = path.parent().unwrap_or(Path::new("/"));
    let shell = SHELLS.iter().any(|d| link.contains(d)) || dev_profile(dir, &root.target);
    if let Some((profile, generation)) = generation_link(file).filter(|_| !shell) {
        root.current = ctx.read_links
            && std::fs::read_link(dir.join(profile))
                .ok()
                .and_then(|t| t.file_name().map(|f| f == file))
                .unwrap_or(false);
        let in_system_dir = dir == Path::new("/nix/var/nix/profiles");
        root.kind = if profile == "system" && in_system_dir {
            RootKind::SystemGeneration { generation }
        } else if profile == "channels" {
            RootKind::ChannelsGeneration {
                profile: profile_label(dir, profile, ctx),
                generation,
            }
        } else if profile == "home-manager" && whose(dir, ctx).is_none_or(|w| w == "your") {
            RootKind::HomeManagerGeneration { generation }
        } else {
            RootKind::ProfileGeneration {
                profile: profile_label(dir, profile, ctx),
                generation,
            }
        };
        return root;
    }
    root.attribution = Attribution::Inferred;
    if file == "result" || file.starts_with("result-") {
        root.kind = RootKind::BuildResult;
    } else if shell || file.starts_with("flake-profile") || file.starts_with("nix-shell") {
        root.kind = RootKind::DevShell;
    } else if link.contains("/.cache/nix/") {
        root.kind = RootKind::NixCache;
    } else if named_build(path, ctx) {
        root.kind = RootKind::BuildResult;
    } else {
        root.attribution = Attribution::Unknown;
    }
    root
}

/// Whether a link is in the folder Home Manager keeps its own roots in: its
/// state folder's `gcroots`, or, before that, Nix's per-user roots.
fn home_manager_roots(link: &Path) -> bool {
    let dir = link.parent().unwrap_or(Path::new("/"));
    dir.ends_with("home-manager/gcroots")
        || dir.parent() == Some(Path::new("/nix/var/nix/gcroots/per-user"))
}

/// Folders dev shell tools keep their roots in: a project's own, or, for
/// direnv's `direnv_layout_dir`, one per project under `layouts`.
pub(crate) const SHELLS: [&str; 4] = ["/.direnv/", "/.devenv/", "/.devbox/", "/direnv/layouts/"];

/// A profile `nix develop --profile` made: its generations are the shell's
/// environment, one file (`…-hello-2.12.2-env`), where a profile of
/// packages is a folder. Only outside the folders profiles of packages are
/// kept in, where nothing else makes those.
fn dev_profile(dir: &Path, target: &str) -> bool {
    let standard = dir.starts_with("/nix/var/nix/profiles")
        || dir.to_string_lossy().contains("/.local/state/nix/profiles");
    !standard
        && target.ends_with("-env")
        && std::fs::symlink_metadata(target).is_ok_and(|m| m.is_file())
}

/// A link a build was told to make by another name (`-o image.tar.gz`): in
/// a folder of your home, and not a hidden one, where tools keep theirs
/// (Home Manager's, direnv's).
fn named_build(link: &Path, ctx: &Context) -> bool {
    let Some(rest) = ctx.home.as_ref().and_then(|h| link.strip_prefix(h).ok()) else {
        return false;
    };
    let hidden = |c: std::path::Component| c.as_os_str().to_string_lossy().starts_with('.');
    !rest.components().any(hidden)
}

/// `profile-12-link` -> `("profile", 12)`.
fn generation_link(file: &str) -> Option<(&str, u32)> {
    let stem = file.strip_suffix("-link")?;
    let (name, n) = stem.rsplit_once('-')?;
    if name.is_empty() {
        return None;
    }
    Some((name, n.parse().ok()?))
}

/// A readable name for a profile: "your profile", "root's profile",
/// "alice's channels", or the path.
fn profile_label(dir: &Path, profile: &str, ctx: &Context) -> String {
    let dir_s = dir.to_string_lossy();
    // Its owner names it, and it may be anyone's.
    let profile = printable(profile);
    if let Some(who) = whose(dir, ctx) {
        return format!("{who} {profile}");
    }
    if dir_s == "/nix/var/nix/profiles" {
        return format!("{profile} (system-wide)");
    }
    tilde(&dir.join(profile).to_string_lossy(), ctx)
}

/// The profile a generation's link belongs to: `/…/system-3-link` is one
/// of `/…/system`'s.
pub fn profile_of(link: &str) -> Option<&str> {
    let file = link.rsplit('/').next()?;
    let (name, _) = generation_link(file)?;
    Some(&link[..link.len() - file.len() + name.len()])
}

/// Whether a folder holds your own profiles, not someone else's.
pub fn holds_yours(dir: &Path, ctx: &Context) -> bool {
    whose(dir, ctx).as_deref() == Some("your")
}

/// Whose profiles a folder holds: "your", "bob's".
fn whose(dir: &Path, ctx: &Context) -> Option<String> {
    const HOME: &str = ".local/state/nix/profiles";
    let in_home = ctx
        .home
        .as_ref()
        .is_some_and(|h| dir.starts_with(h.join(HOME)));
    if in_home || ctx.profiles.as_ref().is_some_and(|p| dir.starts_with(p)) {
        return Some("your".into());
    }
    let dir = dir.to_string_lossy();
    let user = match dir.strip_prefix("/nix/var/nix/profiles/per-user/") {
        Some(user) => {
            if ctx.user.as_deref() == Some(user) {
                return Some("your".into());
            }
            user
        }
        // Somebody else's home.
        None => dir
            .strip_suffix(HOME)?
            .trim_end_matches('/')
            .rsplit('/')
            .next()?,
    };
    (!user.is_empty()).then(|| format!("{}'s", printable(user)))
}

/// Whether a root's link is somewhere this user can't look, like another
/// user's home: Nix lists it, but not which generation is in use.
pub fn private(link: &str) -> bool {
    std::fs::read_link(link).is_err_and(|e| e.kind() == std::io::ErrorKind::PermissionDenied)
}

/// Makes a string safe to print on a terminal: control characters (escape
/// sequences in a hostile link name, say) become `?`, and so do the marks
/// that turn the text after them around, which can make a line read as
/// something it isn't.
pub fn printable(s: &str) -> String {
    let turns = |c: char| matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}');
    s.chars()
        .map(|c| if c.is_control() || turns(c) { '?' } else { c })
        .collect()
}

/// Replaces the home folder with `~` for display.
pub fn tilde(path: &str, ctx: &Context) -> String {
    printable(&tilde_raw(path, ctx))
}

fn tilde_raw(path: &str, ctx: &Context) -> String {
    if let Some(home) = ctx.home.as_ref().and_then(|h| h.to_str())
        && let Some(rest) = path.strip_prefix(home)
        && (rest.is_empty() || rest.starts_with('/'))
    {
        return format!("~{rest}");
    }
    path.to_string()
}

impl Root {
    /// The held store path's name without its hash: `nix-2.35.4`.
    pub fn target_name(&self) -> &str {
        crate::store::name_of(crate::store::base_name_of(&self.target))
    }

    /// A short human description: "system, generation 3".
    pub fn describe(&self, ctx: &Context) -> String {
        match &self.kind {
            RootKind::SystemGeneration { generation } => format!("system, generation {generation}"),
            RootKind::CurrentSystem => "the running system (/run/current-system)".into(),
            RootKind::BootedSystem => "the booted system (/run/booted-system)".into(),
            RootKind::ProfileGeneration {
                profile,
                generation,
            } => format!("{profile}, generation {generation}"),
            RootKind::ChannelsGeneration {
                profile,
                generation,
            } => format!("{profile}, generation {generation}"),
            RootKind::HomeManagerGeneration { generation } => {
                format!("home-manager, generation {generation}")
            }
            RootKind::CurrentHome => format!("Home Manager in use {}", tilde(&self.link, ctx)),
            RootKind::BuildResult => format!("build result {}", tilde(&self.link, ctx)),
            RootKind::DevShell => format!("dev shell {}", tilde(&self.link, ctx)),
            RootKind::RunningProgram => {
                let what = self.target_name();
                match &self.process {
                    Some(p) => format!("{what} (in use by {})", printable(p)),
                    // A recipe isn't a program.
                    None if what.ends_with(".drv") => format!("{what} (Nix is working on it)"),
                    None => format!("{what} (in use)"),
                }
            }
            RootKind::NixCache => format!("Nix cache {}", tilde(&self.link, ctx)),
            RootKind::Other => tilde(&self.link, ctx),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A generation is drawn as one wherever it is named; every other root
    /// as a root. A system generation's holder carries its
    /// `/run/current-system` too: still a generation.
    #[test]
    fn a_generation_is_shaped_as_one_and_any_other_root_as_a_root() {
        let l = crate::fixture::with_old_generation_and_a_result();
        let mut seen = vec![];
        for h in &l.analysis.holders {
            let shape = h.shape(&l.roots);
            let want = match h.category {
                Category::BuildResults | Category::DevShells | Category::RunningPrograms => {
                    Shape::Root
                }
                _ if h.roots.iter().any(|&r| l.roots[r].kind.is_generation()) => Shape::Generation,
                _ => Shape::Root,
            };
            assert_eq!(shape, want, "{:?}", h.roots);
            seen.push(shape);
        }
        assert!(seen.contains(&Shape::Generation) && seen.contains(&Shape::Root));
        assert_eq!((Shape::Generation.mark(), Shape::Root.mark()), ("◉", "◆"));
    }

    #[test]
    fn a_missing_sudo_is_named_not_what_it_would_run() {
        let mut c = Command::new("/nonexistent/sudo");
        c.arg("nix-store");
        let e = c.output().unwrap_err();
        assert!(cannot_run(&c, &e).starts_with("cannot run /nonexistent/sudo: "));
    }

    fn ctx() -> Context {
        Context {
            home: Some("/homes/alice".into()),
            read_proc: false,
            ..Default::default()
        }
    }

    #[test]
    fn a_generation_is_one_only_where_its_link_points() {
        let dir = std::env::temp_dir().join(format!("trek-forged-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let real = format!("/nix/store/{}-real", "a".repeat(32));
        let link = dir.join("profile-2-link");
        let _ = std::fs::remove_file(&link);
        std::os::unix::fs::symlink(&real, &link).unwrap();
        let link = link.to_string_lossy().into_owned();
        let forged = format!("/nix/store/{}-forged", "b".repeat(32));
        let mut r = classify(&link, forged, &ctx());
        check_link(&mut r);
        let mut ok = classify(&link, real, &ctx());
        check_link(&mut ok);
        // One that isn't there at all.
        let mut gone = classify("/nowhere/profile-3-link", "/nix/store/x".into(), &ctx());
        check_link(&mut gone);
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(r.kind, RootKind::Other);
        assert!(matches!(
            ok.kind,
            RootKind::ProfileGeneration { generation: 2, .. }
        ));
        assert_eq!(gone.kind, RootKind::Other);
    }

    /// The generation in use is the one the profile's link names, read on
    /// disk; a cleanup must never take it.
    #[test]
    fn the_generation_in_use_is_the_one_the_profile_names() {
        let dir = std::env::temp_dir().join(format!("trek-current-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let _ = std::fs::remove_file(dir.join("profile"));
        std::os::unix::fs::symlink("profile-2-link", dir.join("profile")).unwrap();
        let c = Context {
            read_links: true,
            ..ctx()
        };
        let current = |n: u32| {
            let link = dir.join(format!("profile-{n}-link"));
            let target = format!("/nix/store/{}-env", "a".repeat(32));
            classify(&link.to_string_lossy(), target, &c).current
        };
        let (one, two) = (current(1), current(2));
        let _ = std::fs::remove_dir_all(&dir);
        assert!(!one && two, "1: {one}, 2: {two}");
    }

    #[test]
    fn roots_that_cant_be_read_are_an_error_not_none() {
        assert!(read_roots("garbled output\n", &ctx()).is_err());
        assert!(read_roots("", &ctx()).is_ok_and(|r| r.is_empty()));
        let one = "/nix/var/nix/profiles/system-3-link -> /nix/store/w27grslaqfxbz8bnsjd39ha13p23fmyr-x\n";
        assert!(read_roots(one, &ctx()).is_ok_and(|r| r.len() == 1));
    }

    #[test]
    fn home_managers_own_root_is_its_generation_in_use() {
        let c = ctx();
        let t = || "/nix/store/x".to_string();
        for link in [
            "/homes/alice/.local/state/home-manager/gcroots/current-home",
            "/nix/var/nix/gcroots/per-user/alice/current-home",
        ] {
            let r = classify(link, t(), &c);
            assert_eq!(r.kind, RootKind::CurrentHome, "{link}");
            assert_eq!(r.kind.category(), Category::ProfileGenerations);
        }
        // Any other file of that name is no more than that.
        let r = classify("/homes/alice/src/current-home", t(), &c);
        assert_ne!(r.kind, RootKind::CurrentHome);
    }

    #[test]
    fn other_dev_shell_tools_keep_dev_shells() {
        let c = ctx();
        let t = || "/nix/store/x".to_string();
        for link in [
            "/homes/alice/.cache/direnv/layouts/x/flake-inputs/abc-source",
            "/homes/alice/.cache/direnv/layouts/x/nix-profile-25.11-k3",
            "/homes/alice/.cache/direnv/layouts/x/flake-profile-a5-1-link",
            "/homes/alice/proj/.devbox/nix/profile/default-1-link",
        ] {
            assert_eq!(classify(link, t(), &c).kind, RootKind::DevShell, "{link}");
        }
    }

    /// Only a link that leads nowhere counts; read, never made, in a real
    /// home (this is a folder of the test's own).
    #[test]
    fn a_nix_profile_that_points_nowhere_is_noticed() {
        let home = std::env::temp_dir().join(format!("trek-nowhere-{}", std::process::id()));
        std::fs::create_dir_all(&home).unwrap();
        assert_eq!(nowhere(&home), None);
        let to = home.join("profiles/profile");
        std::os::unix::fs::symlink(&to, home.join(".nix-profile")).unwrap();
        assert_eq!(nowhere(&home), Some(to.clone()));
        std::fs::create_dir_all(&to).unwrap();
        assert_eq!(nowhere(&home), None);
        std::fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    fn nix_develop_keeps_a_dev_shell_in_a_profile() {
        let c = ctx();
        let dir = std::env::temp_dir().join(format!("trek-devprofile-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join(format!("{}-hello-2.12.2-env", "a".repeat(32)));
        std::fs::write(&file, "declare -x HOME").unwrap();
        let folder = dir.join(format!("{}-hello-env", "b".repeat(32)));
        std::fs::create_dir_all(&folder).unwrap();
        let (file, folder) = (file.to_string_lossy(), folder.to_string_lossy());
        let kind = |link: &str, target: &str| classify(link, target.to_string(), &c).kind;
        assert_eq!(
            kind("/homes/alice/proj/p/dev-1-link", &file),
            RootKind::DevShell
        );
        // A profile of packages, set with nix-env -p, is a folder.
        assert!(matches!(
            kind("/homes/alice/proj/p/dev-1-link", &folder),
            RootKind::ProfileGeneration { .. }
        ));
        // Where profiles of packages are kept, it's one.
        let yours = "/homes/alice/.local/state/nix/profiles/dev-1-link";
        assert!(matches!(
            kind(yours, &file),
            RootKind::ProfileGeneration { .. }
        ));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_profile_name_cannot_reach_the_terminal() {
        let kind = classify(
            "/homes/bob/.local/state/nix/profiles/evil\x1b]0;PWNED\x07\x1b[31mRED-1-link",
            "/nix/store/x".to_string(),
            &ctx(),
        )
        .kind;
        assert_eq!(
            kind,
            RootKind::ProfileGeneration {
                profile: "bob's evil?]0;PWNED??[31mRED".into(),
                generation: 1
            }
        );
    }

    #[test]
    fn printable_leaves_letters_and_drops_what_a_terminal_acts_on() {
        assert_eq!(printable("café 東京 שלום"), "café 東京 שלום");
        assert_eq!(printable("a\x1b[31mb\tc"), "a?[31mb?c");
        assert_eq!(printable("x\u{202e}gpj.exe\u{2066}y"), "x?gpj.exe?y");
    }

    #[test]
    fn a_made_up_root_is_not_this_machines() {
        // Whatever this machine's system profile points at.
        for n in 1..4 {
            let link = format!("/nix/var/nix/profiles/system-{n}-link");
            let r = classify(&link, "/nix/store/x".into(), &Context::default());
            assert!(!r.current, "{link}");
        }
    }

    #[test]
    fn a_profile_in_xdg_state_home_is_yours() {
        let ctx = Context {
            profiles: Some("/srv/state/nix/profiles".into()),
            ..ctx()
        };
        let dir = Path::new("/srv/state/nix/profiles");
        assert_eq!(profile_label(dir, "profile", &ctx), "your profile");
        // The default place is still yours too.
        let dir = Path::new("/homes/alice/.local/state/nix/profiles");
        assert_eq!(profile_label(dir, "profile", &ctx), "your profile");
    }

    #[test]
    fn an_empty_or_root_home_is_nobodys() {
        assert_eq!(home(Some("".into())), None);
        assert_eq!(home(Some("/".into())), None);
        assert_eq!(home(Some("alice".into())), None);
        assert_eq!(
            home(Some("/homes/alice".into())),
            Some("/homes/alice".into())
        );
        assert_eq!(home(None), None);
    }

    #[test]
    fn parses_unquoted_and_quoted_lines() {
        let text = "\
/nix/var/nix/profiles/system-3-link -> /nix/store/w27grslaqfxbz8bnsjd39ha13p23fmyr-nixos-system
\"/homes/alice/.cache/nix/flake-registry.json\" -> /nix/store/mkxqlvda9q59w1cb38h8b0syhp60l8bx-flake-registry.json
{censored} -> /nix/store/05glmxmymgb1nz9d19v2rwym88y5fggy-attr-2.5.2
/proc/1/exe -> /nix/store/f99j50qvfy3lr4mxxad1qxsf7c6c9brj-systemd-258.7/lib/systemd/systemd
removing stale link from '/nix/var/nix/gcroots/auto/x' to '/tmp/result'
";
        let roots = parse_roots(text, &ctx());
        assert_eq!(roots.len(), 4);
        assert_eq!(roots[0].kind, RootKind::SystemGeneration { generation: 3 });
        assert_eq!(roots[1].kind, RootKind::NixCache);
        assert_eq!(roots[1].link, "/homes/alice/.cache/nix/flake-registry.json");
        assert!(roots[2].hidden);
        assert_eq!(roots[2].kind, RootKind::RunningProgram);
        assert_eq!(roots[3].kind, RootKind::RunningProgram);
        assert!(!roots[3].hidden);
    }

    #[test]
    fn classifies_profiles_results_and_shells() {
        let c = ctx();
        let t = || "/nix/store/x".to_string();
        assert_eq!(
            classify(
                "/homes/alice/.local/state/nix/profiles/profile-7-link",
                t(),
                &c
            )
            .kind,
            RootKind::ProfileGeneration {
                profile: "your profile".into(),
                generation: 7
            }
        );
        // Other users' are named after them.
        for (link, name) in [
            (
                "/homes/bob/.local/state/nix/profiles/profile-2-link",
                "bob's profile",
            ),
            (
                "/homes/bob/.local/state/nix/profiles/home-manager-2-link",
                "bob's home-manager",
            ),
        ] {
            assert_eq!(
                classify(link, t(), &c).kind,
                RootKind::ProfileGeneration {
                    profile: name.into(),
                    generation: 2
                }
            );
        }
        assert_eq!(
            classify(
                "/homes/alice/.local/state/nix/profiles/home-manager-2-link",
                t(),
                &c
            )
            .kind,
            RootKind::HomeManagerGeneration { generation: 2 }
        );
        assert_eq!(
            classify(
                "/nix/var/nix/profiles/per-user/root/channels-1-link",
                t(),
                &c
            )
            .kind,
            RootKind::ChannelsGeneration {
                profile: "root's channels".into(),
                generation: 1
            }
        );
        assert_eq!(
            classify("/homes/alice/repos/x/result", t(), &c).kind,
            RootKind::BuildResult
        );
        assert_eq!(
            classify("/homes/alice/repos/x/result-dev", t(), &c).kind,
            RootKind::BuildResult
        );
        assert_eq!(
            classify(
                "/homes/alice/repos/x/.direnv/flake-profile-a5d5b61a",
                t(),
                &c
            )
            .kind,
            RootKind::DevShell
        );
        assert_eq!(
            classify("/homes/alice/x/.direnv/flake-profile-a5-1-link", t(), &c).kind,
            RootKind::DevShell
        );
        assert_eq!(
            classify("/run/current-system", t(), &c).kind,
            RootKind::CurrentSystem
        );
        let other = classify("/somewhere/else", t(), &c);
        assert_eq!(other.kind, RootKind::Other);
        assert_eq!(other.attribution, Attribution::Unknown);
        // Built with `-o` by another name, in your home.
        let image = classify("/homes/alice/os/image.tar.gz", t(), &c);
        assert_eq!(image.kind, RootKind::BuildResult);
        assert_eq!(image.attribution, Attribution::Inferred);
        // A tool's, in a hidden folder; or somewhere not yours.
        for link in [
            "/homes/alice/.local/state/some-tool/gcroots/x",
            "/homes/bob/os/image",
            "/srv/os/image",
        ] {
            assert_eq!(classify(link, t(), &c).kind, RootKind::Other, "{link}");
        }
        assert_eq!(
            classify("/homes/alice/r/result", t(), &c).attribution,
            Attribution::Inferred
        );
        assert_eq!(
            classify("/run/current-system", t(), &c).attribution,
            Attribution::Known
        );
        // `system-3-link` outside the system profile folder is a plain profile.
        assert!(matches!(
            classify("/homes/alice/system-3-link", t(), &c).kind,
            RootKind::ProfileGeneration { .. }
        ));
    }

    #[test]
    fn generation_link_parsing() {
        assert_eq!(generation_link("profile-12-link"), Some(("profile", 12)));
        assert_eq!(
            generation_link("home-manager-3-link"),
            Some(("home-manager", 3))
        );
        assert_eq!(generation_link("result"), None);
        assert_eq!(generation_link("-3-link"), None);
    }

    #[test]
    fn control_characters_are_not_printed() {
        let c = ctx();
        let r = classify("/tmp/x\u{1b}[31mRED/result", "/nix/store/x".into(), &c);
        assert!(!r.describe(&c).contains('\u{1b}'));
    }

    #[test]
    fn tilde_only_replaces_whole_components() {
        let c = ctx();
        assert_eq!(tilde("/homes/alice/x", &c), "~/x");
        assert_eq!(tilde("/homes/alice", &c), "~");
        assert_eq!(tilde("/homes/alicex/y", &c), "/homes/alicex/y");
    }

    /// A target is printed as Nix's own words, whatever is in them: one
    /// with an escape in it (a line made up by a link's name, before Nix
    /// 2.35 quoted them) doesn't reach the terminal.
    #[test]
    fn a_targets_escapes_are_not_printed() {
        let text = "{lsof} -> /nix/store/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa-x\u{1b}]0;pwned\u{7}\n";
        let roots = parse_roots(text, &ctx());
        assert_eq!(roots[0].describe(&ctx()), "x?]0;pwned? (in use)");
    }

    /// What `--print-roots` says, made up and damaged: nothing panics, every
    /// root holds a store path, and what is said of it prints as text.
    #[test]
    fn fuzzed_print_roots_parse_safely() {
        use crate::fuzz::{Rng, safe_to_print};
        let good = "\
/nix/var/nix/profiles/system-3-link -> /nix/store/w27grslaqfxbz8bnsjd39ha13p23fmyr-nixos-system
\"/homes/alice/.cache/nix/x.json\" -> /nix/store/mkxqlvda9q59w1cb38h8b0syhp60l8bx-flake-registry.json
{censored} -> /nix/store/05glmxmymgb1nz9d19v2rwym88y5fggy-attr-2.5.2
/proc/1/exe -> /nix/store/f99j50qvfy3lr4mxxad1qxsf7c6c9brj-systemd-258.7/lib/systemd/systemd
/homes/alice/.local/state/nix/profiles/home-manager-2-link -> /nix/store/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa-hm
";
        let pieces = [
            " -> ",
            "/nix/store/",
            "-link",
            "\"",
            "{lsof}",
            "/proc/12/",
            "result",
        ];
        let mut rng = Rng::new(7);
        let c = ctx();
        // Each root's link is looked at on disk: a few thousand is enough.
        for i in 0..3_000 {
            let text = match i % 2 {
                0 => rng.mutate(good, &pieces),
                _ => rng.text(&pieces, 30),
            };
            for r in parse_roots(&text, &c) {
                assert!(r.target.starts_with("/nix/store/"), "{text:?}");
                let said = r.describe(&c);
                assert!(safe_to_print(&said), "{text:?} said {said:?}");
            }
            if let Err(e) = read_roots(&text, &c) {
                assert!(safe_to_print(&e), "{text:?} said {e:?}");
            }
        }
    }
}
