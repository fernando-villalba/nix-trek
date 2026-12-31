//! The Nix command behind each answer, with what it does, ready to copy.
//!
//! Rules (docs/design/design.md, "Rules for the commands we show"):
//! 1. New CLI first; the old one only when the new one cannot do the job,
//!    and then say so.
//! 2. Runnable here: if the user's config lacks `nix-command`, add
//!    `--extra-experimental-features nix-command` (with `flakes` for what
//!    reads a flake or a profile).
//! 3. An equivalent, not what we ran: nix-trek reads the database.
//! 4. A pipeline when no single command exists, said plainly.
//! 5. When Nix can't give nix-trek's number, the closest command that helps,
//!    and what it can't tell you.

use serde::Serialize;

use crate::roots::Category;
use crate::system::System;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Shown {
    /// The command line, or `None` when Nix has nothing close.
    pub command: Option<String>,
    /// Said next to the command: why it is the older command set, a
    /// pipeline, or absent.
    pub note: Option<&'static str>,
    /// What running it does, in one plain sentence.
    pub what: String,
    /// The parts of the command that need explaining, in order.
    pub parts: Vec<Part>,
    /// Where its answer differs from the number nix-trek shows, if it does.
    pub differs: Option<String>,
    /// What running it changes, if anything. `None`: it only reads.
    pub changes: Option<&'static str>,
    /// True when it needs root to give the full answer.
    pub needs_root: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Part {
    pub part: String,
    pub meaning: &'static str,
}

/// On every `nix-store` command the new CLI can't replace. Said once under
/// a list of commands (see [`said_once`]), not after each.
pub const NOTE_OLD_ONLY: &str =
    "nix-store is Nix's older command set, still current: the newer `nix` has no equivalent";
const NOTE_OLD_CLI: &str = "older command set, as NixOS itself does it";
pub const NOTE_PIPELINE: &str = "no single Nix command; this is the pipeline";
pub const NOTE_NONE: &str =
    "no Nix command answers this; nix-trek works it out from the reference graph";

pub const STALE_LINKS: &str =
    "deletes root links whose target no longer exists (a `result` you removed, say)";

/// Reading a flake takes a copy of it, as a rebuild does.
const COPIES_FLAKE: &str = "copies the flake's files into the store (in Git, the ones Git knows)";

const COMPUTED: &str = "Nix can list these, but not what only they keep alive: that needs every \
root's closure at once, which nix-trek works out from the reference graph.";

fn nix(sys: &System) -> &'static str {
    turn_on(sys, false).map_or("nix", |t| t.nix)
}

/// For a command that reads a flake, or a profile that may have something
/// from one: it needs flakes too.
fn nix_flakes(sys: &System) -> &'static str {
    turn_on(sys, true).map_or("nix", |t| t.nix)
}

/// What a command needs that this machine's Nix config hasn't turned on.
struct TurnOn {
    /// `nix` with the flag.
    nix: &'static str,
    flag: &'static str,
    meaning: &'static str,
}

fn turn_on(sys: &System, flakes: bool) -> Option<TurnOn> {
    match (sys.nix_command_enabled, flakes && !sys.flakes_enabled) {
        (true, false) => None,
        (false, false) => Some(TurnOn {
            nix: "nix --extra-experimental-features nix-command",
            flag: "--extra-experimental-features nix-command",
            meaning: "your Nix config hasn't turned on the new `nix` command; this turns it on \
                      for one run",
        }),
        (_, true) => Some(TurnOn {
            nix: "nix --extra-experimental-features 'nix-command flakes'",
            flag: "--extra-experimental-features 'nix-command flakes'",
            meaning: "your Nix config hasn't turned on flakes, or the new `nix` command; this \
                      turns them on for one run",
        }),
    }
}

/// The explanation of the feature flag, when the command carries it.
fn flag_part(sys: &System) -> Vec<Part> {
    turn_on(sys, false)
        .map(|t| part(t.flag, t.meaning))
        .into_iter()
        .collect()
}

/// The same, for a command that needs flakes too (`nix_flakes`).
fn flakes_part(sys: &System) -> Vec<Part> {
    turn_on(sys, true)
        .map(|t| part(t.flag, t.meaning))
        .into_iter()
        .collect()
}

/// Whether a command to copy names a program it runs with sudo by where it
/// is: on Linux but not NixOS, sudo's own PATH tends to leave Nix out
/// (Ubuntu's secure_path), so `sudo nix-store` isn't found.
pub fn sudo_by_path(sys: &System) -> bool {
    sys.os == "linux" && !sys.nixos
}

/// Whether a command to copy that takes root starts with sudo: not when
/// nix-trek already runs as root. The one rule for every such command.
pub fn needs_sudo(sys: &System) -> bool {
    !sys.is_root
}

/// `command` (a program and what follows) as root: with sudo, as nix-trek
/// runs it (`sudo_by_path`), unless it is root already (`needs_sudo`).
pub fn sudo(sys: &System, command: &str) -> String {
    if !needs_sudo(sys) {
        return command.to_string();
    }
    let (program, rest) = command.split_once(' ').unwrap_or((command, ""));
    let program = match sudo_by_path(sys) {
        true => quote(&crate::roots::program(program).to_string_lossy()),
        false => program.to_string(),
    };
    match rest {
        "" => format!("sudo {program}"),
        _ => format!("sudo {program} {rest}"),
    }
}

fn part(p: &str, meaning: &'static str) -> Part {
    Part {
        part: p.to_string(),
        meaning,
    }
}

/// `path` as one word for a shell: sh, bash, zsh and fish alike. Within
/// single quotes fish takes `\\` and `\'` as escapes and the others don't,
/// so a quote or a backslash is put between double quotes, which all of
/// them read the same way. Nothing is still a word, `''`; and zsh reads a
/// word that starts with `=` as a program's path.
pub fn quote(path: &str) -> String {
    let plain = |c: char| c.is_ascii_alphanumeric() || "/._-+=:@".contains(c);
    if !path.is_empty() && !path.starts_with('=') && path.chars().all(plain) {
        return path.to_string();
    }
    let mut out = String::from("'");
    for c in path.chars() {
        match c {
            '\'' => out.push_str("'\"'\"'"),
            '\\' => out.push_str("'\"\\\\\"'"),
            c => out.push(c),
        }
    }
    out.push('\'');
    out
}

/// `word` as part of an address's query: every byte but letters, digits
/// and `-._~` written as `%XX`, so a `+`, `&`, `#`, `<` or quote in it
/// can't change or end the query.
pub fn url_escape(word: &str) -> String {
    word.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                (b as char).to_string()
            }
            b => format!("%{b:02X}"),
        })
        .collect()
}

fn shown(command: String, note: Option<&'static str>, what: &str, parts: Vec<Part>) -> Shown {
    Shown {
        command: Some(command),
        note,
        what: what.to_string(),
        parts,
        differs: None,
        changes: None,
        needs_root: false,
    }
}

/// A command that changes something: `changes`, what. It needs root
/// when it runs with sudo.
fn change(command: String, what: &str, changes: &'static str) -> Shown {
    Shown {
        needs_root: command.starts_with("sudo "),
        changes: Some(changes),
        ..shown(command, None, what, vec![])
    }
}

impl Shown {
    fn differs(mut self, s: &str) -> Shown {
        self.differs = Some(s.to_string());
        self
    }

    /// Nix's root search deletes links in `gcroots/auto` whose target is gone.
    fn prunes_stale_links(mut self) -> Shown {
        self.changes = Some(STALE_LINKS);
        self
    }

    /// It needs root for the full answer, and nix-trek isn't.
    fn needs_root_unless(mut self, sys: &System) -> Shown {
        self.needs_root = needs_sudo(sys);
        self
    }
}

/// The store's total size. printf, not print: mawk prints a sum this big
/// as 4.47751e+10.
pub fn store_total(sys: &System) -> Shown {
    let mut parts = flag_part(sys);
    parts.extend([
        part("path-info --all", "every path in the store"),
        part("-s", "with each path's own size in bytes"),
        part("awk '{s+=$2} …'", "adds up the second column"),
    ]);
    shown(
        format!(
            "{} path-info --all -s | awk '{{s+=$2}} END {{printf \"%.0f\\n\", s}}'",
            nix(sys)
        ),
        Some(NOTE_PIPELINE),
        "Adds up the size of every path in the store, in bytes.",
        parts,
    )
}

/// The running system's packages.
pub fn system_packages() -> Shown {
    shown(
        "nix-store --query --references /run/current-system/sw".into(),
        Some(NOTE_OLD_ONLY),
        "Lists the packages of the running system, as store paths.",
        vec![
            part(
                "--query --references",
                "what a store path points straight at",
            ),
            part("/run/current-system/sw", "the running system's packages"),
        ],
    )
    .differs(
        "It lists a package's manuals as paths of their own, and can't say who asked for what: \
         for that, nix-trek has Nix read your config.",
    )
}

/// What a profile holds: `profile`, or without one your own, the one Nix
/// uses when it isn't told.
pub fn profile_packages(sys: &System, profile: Option<&str>) -> Shown {
    let mut parts = flakes_part(sys);
    parts.push(part(
        "profile list",
        "what was installed with `nix profile`",
    ));
    match profile {
        Some(p) => {
            parts.push(part("--profile", "which profile"));
            shown(
                format!("{} profile list --profile {}", nix_flakes(sys), quote(p)),
                None,
                "Lists what is installed in this profile, and what it was installed as.",
                parts,
            )
        }
        None => shown(
            format!("{} profile list", nix_flakes(sys)),
            None,
            "Lists what is installed in your own profile, and what it was installed as.",
            parts,
        ),
    }
}

/// Whether a path is what it should be.
pub fn verify(sys: &System, path: &str) -> Shown {
    let mut parts = flag_part(sys);
    parts.push(part(
        "store verify",
        "checks its contents haven't changed, and who vouches for it",
    ));
    shown(
        format!("{} store verify {}", nix(sys), quote(path)),
        None,
        "Complains if something is wrong. All is well when its contents are intact and it was built here, or signed \
         by a cache you trust.",
        parts,
    )
    .differs(
        "It calls what came with an installer or a machine image \"untrusted\": only that nobody \
         signed it.",
    )
}

/// The paths gc would delete.
pub fn garbage() -> Shown {
    shown(
        "nix-store --gc --print-dead".into(),
        Some("older command set: `nix store gc --dry-run` prints nothing"),
        "Lists every path garbage collection would delete. Prints paths, not sizes.",
        vec![
            part("--gc", "garbage collection"),
            part(
                "--print-dead",
                "list what gc would delete instead of collecting it",
            ),
        ],
    )
    .prunes_stale_links()
    .differs(
        "Nix also lists stray files in the store that aren't registered paths (such as \
         `.lock` files); nix-trek counts only store paths.",
    )
}

/// Every GC root.
pub fn roots() -> Shown {
    shown(
        "nix-store --gc --print-roots".into(),
        Some(NOTE_OLD_ONLY),
        "Lists every GC root: each link that keeps something in the store alive, and what it \
         points at.",
        vec![part(
            "--gc --print-roots",
            "print the roots garbage collection starts from",
        )],
    )
    .prunes_stale_links()
    .differs("Without root, roots held by running programs show as `{censored}`.")
}

/// A path's closure size: the path and everything it needs.
pub fn closure(sys: &System, path: &str) -> Shown {
    let mut parts = flag_part(sys);
    parts.extend([
        part("path-info", "show information about store paths"),
        part("-S", "closure size: this path plus everything it needs"),
        part("-h", "sizes in KiB, MiB, GiB"),
    ]);
    shown(
        format!("{} path-info -Sh {}", nix(sys), quote(path)),
        None,
        "Shows the size of this path together with everything it needs at run time.",
        parts,
    )
    .differs(
        "This is the \"with deps\" size. nix-trek also shows the part nothing else needs: \
         \"frees alone\" for a root, what it \"adds\" for a dependency.",
    )
}

/// Which roots keep a path alive.
pub fn roots_of(path: &str) -> Shown {
    shown(
        format!("nix-store --query --roots {}", quote(path)),
        Some(NOTE_OLD_ONLY),
        "Lists the GC roots that keep this path alive, directly or through other paths.",
        vec![part(
            "--query --roots",
            "which roots reach this path through references",
        )],
    )
    .prunes_stale_links()
    .differs(&match path.ends_with(".drv") {
        // Measured in the dev VM: Nix's query keeps a recipe
        // for every output it lists, gc only for those recorded as built
        // by it (a downloaded `systemd` names no recipe).
        true => format!("{CENSORED} {RECIPE_ROOTS}"),
        false => CENSORED.to_string(),
    })
}

const CENSORED: &str = "Without root, roots held by running programs show as `{censored}`.";

/// Where `--query --roots` and gc part on a recipe, with keep-derivations.
const RECIPE_ROOTS: &str = "For a recipe it can name more roots than keep it: \
     it counts a root that keeps anything the recipe makes, where gc keeps the recipe only \
     for what was built from it, not for the same thing downloaded or built from another \
     recipe.";

/// The paths that refer to a path directly.
pub fn referrers(path: &str) -> Shown {
    shown(
        format!("nix-store --query --referrers {}", quote(path)),
        Some(NOTE_OLD_ONLY),
        "Lists the store paths that refer to this one directly.",
        vec![part(
            "--query --referrers",
            "the paths whose contents mention this path",
        )],
    )
}

/// Where `nix why-depends A B`'s A comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Start {
    /// The root's target nix-trek's route starts from.
    Root,
    /// A path further along that route: where references alone reach the
    /// path (`explore::Why::depends_from`).
    OnRoute,
    /// The path asked about (`why A --depends-on B`).
    Asked,
}

impl Start {
    fn says(self) -> &'static str {
        match self {
            Start::Root => "the root's target nix-trek's shortest route starts from",
            Start::OnRoute => {
                "where references alone reach it on nix-trek's route: Nix keeps the step \
                 before without a reference (a recipe, kept for what it built), and \
                 why-depends follows references only"
            }
            Start::Asked => "the path nix-trek was asked to start from",
        }
    }
}

/// Why one path depends on another: the chain from `from` to `to`.
pub fn why_depends(sys: &System, from: &str, to: &str, start: Start) -> Shown {
    let mut parts = flag_part(sys);
    parts.extend([
        part("why-depends A B", "the chain of references from A to B"),
        part("A", start.says()),
    ]);
    shown(
        format!("{} why-depends {} {}", nix(sys), quote(from), quote(to)),
        None,
        "Shows how one path ends up needing the other, through which references.",
        parts,
    )
    .differs(match start {
        Start::Asked => {
            "nix-trek gives the shortest chain; the one Nix picks can be a step or two longer."
        }
        _ => {
            "Nix shows one root at a time and doesn't say which roots keep the path; nix-trek \
             lists every root that does and the shortest route from one of them. Add --all to \
             see every route."
        }
    })
}

/// Every route from `from` to a path, as `nix-trek why --all` shows them:
/// the same paths, as Nix draws them.
pub fn why_depends_all(sys: &System, from: &str, to: &str, start: Start) -> Shown {
    let mut parts = flag_part(sys);
    parts.extend([
        part("why-depends A B", "the chain of references from A to B"),
        part("--all", "every route, not only one"),
        part(
            "A",
            match start {
                Start::Asked => Start::Asked.says(),
                _ => "the root's target nix-trek's routes start from",
            },
        ),
    ]);
    shown(
        format!(
            "{} why-depends --all {} {}",
            nix(sys),
            quote(from),
            quote(to)
        ),
        None,
        "Shows every way one path ends up needing the other, as one tree.",
        parts,
    )
    .differs(
        "Nix draws every route as one tree that repeats where routes meet and stops \
         there; nix-trek gives the end they share once, then the ways to it.",
    )
}

/// The paths one path refers to directly.
pub fn references(path: &str) -> Shown {
    shown(
        format!("nix-store --query --references {}", quote(path)),
        Some(NOTE_OLD_ONLY),
        "Lists the store paths this one refers to directly: what it needs at run time, one \
         level down.",
        vec![part(
            "--query --references",
            "the paths this one's contents mention",
        )],
    )
    .differs(
        "Nix prints paths only. nix-trek gives each one's size with everything it needs, and \
         what it adds: how much smaller the needs would be without it.",
    )
}

/// A path and everything it needs, at any depth.
pub fn requisites(sys: &System, path: &str) -> Shown {
    let mut parts = flag_part(sys);
    parts.extend([
        part("path-info", "show information about store paths"),
        part(
            "-r",
            "and of everything they need, all the way down (--recursive)",
        ),
    ]);
    shown(
        format!("{} path-info -r {}", nix(sys), quote(path)),
        None,
        "Lists this path and everything it needs, at every level down: its closure.",
        parts,
    )
    .differs("Nix prints paths only; nix-trek adds sizes, biggest first.")
}

/// Before Nix 2.15, the new CLI took a recipe (`.drv`) for what it builds.
const NOTE_DRV: &str =
    "older command set: before Nix 2.15, `nix path-info` takes a recipe for what it builds";

/// What a recipe (`.drv`) uses: directly, or at every level.
pub fn build_inputs(sys: &System, drv: &str, all: bool) -> Shown {
    let new = version(sys).is_none_or(|v| v >= (2, 15));
    let (command, note, what, mut parts) = if all && new {
        let mut parts = flag_part(sys);
        parts.push(part(
            "path-info -r",
            "the path and everything it needs, all the way down",
        ));
        (
            format!("{} path-info -r {}", nix(sys), quote(drv)),
            None,
            ALL_INPUTS,
            parts,
        )
    } else if all {
        (
            format!("nix-store -qR {}", quote(drv)),
            Some(NOTE_DRV),
            ALL_INPUTS,
            vec![part("-qR", "query, following references all the way down")],
        )
    } else {
        (
            format!("nix-store --query --references {}", quote(drv)),
            Some(NOTE_OLD_ONLY),
            "Lists the recipes and files this build uses directly.",
            vec![part(
                "--query --references",
                "the paths the recipe mentions",
            )],
        )
    };
    parts.push(part(
        ".drv",
        "the recipe: asking about the package itself gives what it needs to run",
    ));
    shown(command, note, what, parts)
        .differs("Nix prints paths only; nix-trek says which results are already on this machine.")
}

const ALL_INPUTS: &str = "Lists every recipe and file this build could need, all the way down to \
                          the first compiler.";

/// What a binary cache has of `paths`, with everything each needs, and
/// their sizes.
pub fn cache_closure(sys: &System, cache: &str, paths: &[String]) -> Shown {
    let mut parts = flag_part(sys);
    parts.push(part(
        "path-info -rS",
        "each path and all it needs, with sizes",
    ));
    parts.push(part("--store", "ask this binary cache, not this machine"));
    let paths: Vec<String> = paths.iter().map(|p| quote(p)).collect();
    shown(
        format!("{} path-info -rS --store {} {}", nix(sys), quote(cache), paths.join(" ")),
        None,
        "Asks the cache for what building needs that isn't here, with what each of those needs to run.",
        parts,
    )
    .differs("Nix lists every path with the size of all it needs; nix-trek adds up each path once, and leaves out what's here.")
}

/// The recipe itself, readable.
pub fn show_recipe(sys: &System, drv: &str) -> Shown {
    let mut parts = flag_part(sys);
    parts.push(part("derivation show", "a recipe's contents, as JSON"));
    shown(
        format!("{} derivation show {}", nix(sys), quote(drv)),
        None,
        "Shows the recipe: the program that runs, its settings, its inputs and what it makes.",
        parts,
    )
}

/// Which recipe here makes a path.
pub fn find_recipe(path: &str) -> Shown {
    shown(
        format!("nix-store --query --valid-derivers {}", quote(path)),
        Some(NOTE_OLD_ONLY),
        "Finds the recipes on this machine that make this path.",
        vec![part(
            "--valid-derivers",
            "only recipes that are here; --deriver can name one that isn't",
        )],
    )
}

/// Finding store paths by name.
pub fn search(sys: &System, query: &str) -> Shown {
    let mut parts = flag_part(sys);
    parts.extend([
        part("path-info --all", "every path in the store"),
        part(
            "grep -iE",
            "keep the ones whose name matches, ignoring case",
        ),
        part(
            "[a-z0-9]{32}-",
            "a path's hash: what comes after it is its name, so /nix/store itself doesn't match",
        ),
    ]);
    // The text is taken as it is, not as a pattern; and with the pattern
    // starting with `/`, a leading dash isn't taken for one of grep's options.
    let text: String = query
        .trim()
        .chars()
        .flat_map(|c| match "\\.[](){}*+?|^$".contains(c) {
            true => vec!['\\', c],
            false => vec![c],
        })
        .collect();
    let pattern = format!("/[a-z0-9]{{32}}-.*{text}");
    shown(
        format!(
            "{} path-info --all | grep -iE {}",
            nix(sys),
            quote(&pattern)
        ),
        Some(NOTE_PIPELINE),
        "Lists every store path whose name contains the text.",
        parts,
    )
    .differs("nix-trek puts paths something keeps alive first, biggest first.")
}

/// The closest command for one kind of root. `profile` is the profile the
/// roots belong to (`/nix/var/nix/profiles/system`), when nix-trek knows it.
pub fn category(sys: &System, c: Category, profile: Option<&str>) -> Shown {
    let history = |p: &str, what: &str| {
        let mut parts = flakes_part(sys);
        parts.extend([
            part(
                "profile history",
                "each generation of a profile, with what changed",
            ),
            part("--profile", "which profile; without it, your default one"),
        ]);
        shown(
            format!("{} profile history --profile {}", nix_flakes(sys), quote(p)),
            None,
            what,
            parts,
        )
        .differs(COMPUTED)
    };
    match c {
        Category::SystemGenerations if sys.nixos => shown(
            "nixos-rebuild list-generations".into(),
            None,
            "Lists the system generations, their dates and which one is current.",
            vec![part("list-generations", "one line per generation")],
        )
        .differs(COMPUTED),
        Category::SystemGenerations => history(
            profile.unwrap_or("/nix/var/nix/profiles/system"),
            "Lists the system generations and their dates.",
        ),
        Category::ProfileGenerations => match profile {
            Some(p) => history(
                p,
                "Lists this profile's generations and what each one changed.",
            ),
            None => {
                let mut parts = flakes_part(sys);
                parts.push(part(
                    "profile history",
                    "each generation of your default profile, with what changed",
                ));
                shown(
                    format!("{} profile history", nix_flakes(sys)),
                    None,
                    "Lists your default profile's generations and what each one changed.",
                    parts,
                )
                .differs(COMPUTED)
            }
        },
        Category::Channels => history(
            profile.unwrap_or("/nix/var/nix/profiles/per-user/root/channels"),
            "Lists the channel generations: which nixpkgs each `nix-channel --update` fetched.",
        ),
        // Nix 2.35 quotes each link; it names programs by /proc, so only on
        // Linux, and only to root.
        Category::RunningPrograms if sys.os == "linux" => shown(
            format!(
                "{} | grep -E '^\"?(/proc/|\\{{)'",
                sudo(sys, "nix-store --gc --print-roots")
            ),
            Some(NOTE_PIPELINE),
            "Lists the roots held by running programs, named by process.",
            needs_sudo(sys)
                .then(|| part("sudo", "without root, Nix hides these as `{censored}`"))
                .into_iter()
                .chain([
                    part("--gc --print-roots", "every GC root"),
                    part(
                        "grep -E '^\"?(/proc/|\\{)'",
                        "keep the ones held by a running process, or that Nix won't name",
                    ),
                ])
                .collect(),
        )
        .needs_root_unless(sys)
        .prunes_stale_links()
        .differs(COMPUTED),
        Category::RunningPrograms => shown(
            "nix-store --gc --print-roots | grep -E '^\"?\\{'".into(),
            Some(NOTE_PIPELINE),
            "Lists the roots held by running programs. Nix doesn't say which program here, \
             even to root.",
            vec![
                part("--gc --print-roots", "every GC root"),
                part(
                    "grep -E '^\"?\\{'",
                    "keep the ones held by a running program: `{censored}`",
                ),
            ],
        )
        .prunes_stale_links()
        .differs(COMPUTED),
        Category::BuildResults | Category::DevShells | Category::Other => shown(
            "nix-store --gc --print-roots".into(),
            Some(NOTE_OLD_ONLY),
            "Lists every GC root and what it points at. Nix doesn't sort them into kinds; \
             nix-trek does.",
            vec![part(
                "--gc --print-roots",
                "print the roots garbage collection starts from",
            )],
        )
        .prunes_stale_links()
        .differs(COMPUTED),
    }
}

/// Space shared between kinds of root: nothing in Nix comes close.
pub fn shared() -> Shown {
    Shown {
        command: None,
        note: Some(NOTE_NONE),
        what: "Nix can tell you which roots keep one path alive (`nix-store --query --roots \
               <path>`), but not which paths are kept by more than one kind of root."
            .into(),
        parts: vec![],
        differs: Some(
            "nix-trek finds them by walking the reference graph once from each kind of root."
                .into(),
        ),
        changes: None,
        needs_root: false,
    }
}

/// The sharing map: no Nix command groups shared space by who keeps it.
pub fn shared_groups() -> Shown {
    Shown {
        command: None,
        note: Some(NOTE_NONE),
        what: "Nix can tell you which roots keep one path alive (`nix-store --query --roots \
               <path>`), but not how the space roots share splits up between them."
            .into(),
        parts: vec![],
        differs: Some(
            "nix-trek walks the graph once from each root and groups every path by the exact \
             set of roots that reach it. Every path in a group has the same roots, so the \
             roots of its biggest path are the roots of the whole group."
                .into(),
        ),
        changes: None,
        needs_root: false,
    }
}

/// `nixos-rebuild <how>` for the config nix-trek reads. A flake is named
/// with `--flake`: by itself nixos-rebuild finds only /etc/nixos's.
/// `machine`: which of its machines was read (`YourConfig::machine`).
pub fn rebuild(
    how: &str,
    config: Option<&crate::installed::Config>,
    machine: Option<&str>,
) -> String {
    use crate::installed::Config;
    match config {
        Some(Config::Flake { dir, name, .. }) => {
            let name = machine.unwrap_or(name);
            let at = quote(&format!("{dir}#{name}"));
            format!("nixos-rebuild {how} --flake {at}")
        }
        _ => format!("nixos-rebuild {how}"),
    }
}

/// This machine's Nix version, as (major, minor), when it is known. Lix's
/// versions start at 2.90; it forked from Nix 2.18.
fn version(sys: &System) -> Option<(u32, u32)> {
    let mut v = sys.nix_version.as_deref()?.split('.');
    let mut next = || v.next()?.parse::<u32>().ok();
    Some((next()?, next()?))
}

/// `nix profile`'s word for installing, or `None` when flakes are off here
/// and it's nix-env. Renamed `add` in 2.30; Lix kept `install`.
fn profile_add(sys: &System) -> Option<&'static str> {
    if !(sys.nix_command_enabled && sys.flakes_enabled) {
        return None;
    }
    Some(
        match version(sys).is_some_and(|v| ((2, 30)..(2, 90)).contains(&v)) {
            true => "add",
            false => "install",
        },
    )
}

/// Whether `nix flake update` takes the inputs to update by name, and the
/// flake with `--flake`: from Nix 2.19 (and when the version isn't known,
/// as most Nix is newer). Older Nix and Lix take the flake as its
/// argument, and one input with `nix flake lock --update-input`.
fn flake_update_by_name(sys: &System) -> bool {
    version(sys).is_none_or(|v| ((2, 19)..(2, 90)).contains(&v))
}

/// Updating `input` of the flake in `dir` (quoted), or with `None` every
/// input; `with`: flags between, each after a space. And what to say of
/// the older form's flag.
fn flake_update(
    sys: &System,
    input: Option<&str>,
    with: &str,
    dir: &str,
) -> (String, Option<Part>) {
    let nix = nix_flakes(sys);
    match (flake_update_by_name(sys), input) {
        (true, Some(i)) => (
            format!("{nix} flake update{with} {} --flake {dir}", quote(i)),
            None,
        ),
        (true, None) => (format!("{nix} flake update{with} --flake {dir}"), None),
        (false, Some(i)) => (
            format!("{nix} flake lock --update-input {}{with} {dir}", quote(i)),
            Some(part(
                "--update-input",
                "the input to update: this Nix's `nix flake update` updates them all",
            )),
        ),
        (false, None) => (format!("{nix} flake update{with} {dir}"), None),
    }
}

/// The commands for your own profile, as this machine's Nix takes them.
pub struct Yours {
    /// Installing a package: `NAME` stands for its name in nixpkgs.
    pub add: String,
    /// Taking it out again.
    pub remove: String,
    /// Going back one generation.
    pub back: String,
    /// Flakes are off, so these are nix-env's.
    pub old: bool,
}

pub fn yours(sys: &System) -> Yours {
    match profile_add(sys) {
        Some(add) => Yours {
            add: format!("nix profile {add} 'nixpkgs#NAME'"),
            remove: "nix profile remove NAME".into(),
            back: "nix profile rollback".into(),
            old: false,
        },
        None => Yours {
            add: format!("nix-env -iA {}.NAME", channel(sys)),
            remove: "nix-env -e NAME".into(),
            back: "nix-env --rollback".into(),
            old: true,
        },
    }
}

/// Going back one system generation: `None` off NixOS.
pub fn system_back(sys: &System) -> Option<String> {
    sys.nixos
        .then(|| sudo(sys, "nixos-rebuild switch --rollback"))
}

/// What nix-env calls nixpkgs here.
fn channel(sys: &System) -> &'static str {
    if sys.nixos { "nixos" } else { "nixpkgs" }
}

/// One way to get a package that isn't here.
pub struct Way {
    /// What kind of way: "try it", "keep it", "in your config".
    pub group: &'static str,
    pub kind: WayKind,
    pub shown: Shown,
}

/// What a way to get a package does: its menu label, and its `kind` in
/// the JSON (docs/json.md), which mustn't change with the label.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum WayKind {
    Run,
    Shell,
    Profile,
    Config,
}

impl WayKind {
    pub fn label(self) -> &'static str {
        match self {
            WayKind::Run => "run",
            WayKind::Shell => "shell",
            WayKind::Profile => "profile",
            WayKind::Config => "config",
        }
    }
}

/// What a line for a config changes: nothing until a rebuild.
const CONFIG: &str = "nothing yet: it's a line for your config, and the next rebuild installs it";

/// Every way to get a package, the least lasting first. `command`: the one
/// you were looking for. `rebuild`: what rebuilds this machine's NixOS
/// config, with sudo (`rebuild`), when that's known.
pub fn ways(
    sys: &System,
    p: &crate::nixpkgs::Package,
    command: Option<&str>,
    rebuild: Option<&str>,
) -> Vec<Way> {
    const STORE: &str = "downloads it into the store; once nothing needs it, a cleanup takes it \
                         away again";
    const KEEP: &str = "adds it to your profile, as a new generation";
    let (attr, flakes) = (p.attr, sys.nix_command_enabled && sys.flakes_enabled);
    // "Yes, non-free software too", for one command.
    let (allow, impure) = match p.unfree() {
        true => ("NIXPKGS_ALLOW_UNFREE=1 ", " --impure"),
        false => ("", ""),
    };
    // Quoted: with zsh's extendedglob, `#` is a glob operator.
    let from = quote(&format!("nixpkgs#{attr}"));
    let old_attr = quote(attr);
    let mut out = Vec::new();
    let mut add = |group, kind, changes, shown: Shown| {
        let mut shown = Shown {
            changes: Some(changes),
            ..shown
        };
        if p.unfree() && changes != CONFIG {
            shown.parts.push(part(
                "NIXPKGS_ALLOW_UNFREE=1",
                "it isn't free software, and Nix wants to hear that you know",
            ));
            if flakes {
                shown
                    .parts
                    .push(part("--impure", "lets Nix see that setting"));
            }
        }
        out.push(Way { group, kind, shown });
    };
    let old = Some("your Nix config hasn't turned on flakes, so these are the older commands");
    // The one looked for, else the main one, else one called like the
    // package, else the only one. Of several others (e2fsprogs' badblocks,
    // e2fsck, mke2fs…) none is the point of it: there is nothing to run.
    let named = |n: &str| p.commands().find(|c| *c == n);
    let parts = crate::nixpkgs::attr_parts(attr);
    let last = parts.last().map_or(attr, |l| l.trim_matches('"'));
    let only = || {
        let mut all = p.commands();
        all.next().filter(|_| all.next().is_none())
    };
    let run = [command, Some(p.main)]
        .into_iter()
        .flatten()
        .find(|c| !c.is_empty())
        .or_else(|| named(last))
        .or_else(|| named(p.name))
        .or_else(only);

    if let Some(run) = run {
        let just = "Runs it, and leaves nothing installed.";
        let shown = if !flakes {
            let c = format!("{allow}nix-shell -p {old_attr} --run {}", quote(run));
            shown(c, old, just, vec![part("-p", "a shell with this package")])
        } else if run == p.main {
            let c = format!("{allow}nix run{impure} {from}");
            let parts = vec![part("run", "runs a package's main command")];
            shown(c, None, just, parts)
        } else {
            let c = format!("{allow}nix shell{impure} {from} --command {}", quote(run));
            let parts = vec![part(
                "--command",
                "which command: without it, you get a shell",
            )];
            shown(c, None, just, parts)
        };
        add("run it, without installing", WayKind::Run, STORE, shown);
    }
    let shell = "Opens a shell that has it. Leave the shell and it's gone.";
    add(
        "open a shell that has it, without installing",
        WayKind::Shell,
        STORE,
        {
            match flakes {
                true => shown(
                    format!("{allow}nix shell{impure} {from}"),
                    None,
                    shell,
                    vec![],
                ),
                false => shown(
                    format!("{allow}nix-shell -p {old_attr}"),
                    old,
                    shell,
                    vec![],
                ),
            }
        },
    );

    let keep = "Installs it for you, until you remove it.";
    add("install it, just for you", WayKind::Profile, KEEP, {
        match profile_add(sys) {
            Some(add) => {
                let c = format!("{allow}nix profile {add}{impure} {from}");
                let parts = vec![part("profile", "your own set of packages")];
                shown(c, None, keep, parts)
            }
            None => {
                let at = format!("{}.{attr}", channel(sys));
                let c = format!("{allow}nix-env -iA {}", quote(&at));
                let parts = vec![part("-iA", "install, by its name in nixpkgs")];
                shown(c, old, keep, parts)
            }
        }
    });

    let words = crate::nixpkgs::attr_parts(attr)
        .into_iter()
        .map(|w| attr_name(w.trim_matches('"')));
    let pkgs = format!("pkgs.{}", words.collect::<Vec<_>>().join("."));
    let mut config = |group, option: &str, what: &str, file: &'static str| {
        let mut parts = vec![part(option, file)];
        if p.unfree() {
            parts.push(part(
                "nixpkgs.config.allowUnfree = true;",
                "add this line too: it isn't free software",
            ));
        }
        let line = format!("{option} = [ {pkgs} ];");
        add(
            group,
            WayKind::Config,
            CONFIG,
            shown(line, None, what, parts),
        );
    };
    const LIST: &str = "the packages you have asked for. If your config has this list already, \
                        put only the name in it: Nix refuses a second one in the same file";
    // Only where there's a system config: a Mac without nix-darwin has none.
    use crate::system::Machine;
    let machine = sys.machine();
    let system = match machine {
        Machine::NixOs => Some((
            "in your NixOS config, for everyone",
            match rebuild {
                Some(r) => format!("Put this in your config, then: {r}"),
                None => "Put this in your config, then rebuild.".into(),
            },
        )),
        Machine::NixDarwin => Some((
            "in your nix-darwin config, for everyone",
            format!(
                "Put this in your nix-darwin config, then: {}",
                sudo(sys, "darwin-rebuild switch")
            ),
        )),
        Machine::Other => None,
    };
    if let Some((group, what)) = system {
        config(group, "environment.systemPackages", &what, LIST);
    }
    // Home Manager can be a part of the system's config, and then it's
    // the system's rebuild that applies it.
    let home = match (sys.nixos, rebuild) {
        (true, Some(r)) => format!(
            "Put this in your Home Manager config, then: home-manager switch. If Home Manager \
             is part of your NixOS config: {r}"
        ),
        (true, None) => "Put this in your Home Manager config, then: home-manager switch. If \
                         Home Manager is part of your NixOS config, rebuild instead."
            .into(),
        (false, _) if machine == Machine::NixDarwin => format!(
            "Put this in your Home Manager config, then: home-manager switch. If Home Manager \
             is part of your nix-darwin config: {}",
            sudo(sys, "darwin-rebuild switch")
        ),
        (false, _) => "Put this in your Home Manager config, then: home-manager switch".into(),
    };
    config(
        "in your Home Manager config, if you use that",
        "home.packages",
        &home,
        LIST,
    );
    out
}

/// A name in an attribute path, as Nix code takes it: in quotes unless
/// it's a plain word (`alice`, but `"first.last"`).
fn attr_name(s: &str) -> String {
    let plain = s.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || "_-'".contains(c));
    match plain {
        true => s.to_string(),
        false => crate::flake::string(s),
    }
}

/// Whether a "command" is really a line for a config, as `ways` makes.
pub fn is_config(s: &Shown) -> bool {
    s.changes == Some(CONFIG)
}

/// A list of commands said as text: each command's own note, and the notes
/// many share ([`NOTE_OLD_ONLY`]) once at the end, so `why`'s two
/// `nix-store` commands don't say the same thing twice in a row. JSON keeps
/// the note on each command.
pub fn said_once<'a>(
    cs: impl IntoIterator<Item = &'a Shown>,
) -> (Vec<(&'a Shown, Option<&'static str>)>, Option<&'static str>) {
    let mut shared = None;
    let each = cs
        .into_iter()
        .map(|s| match s.note {
            Some(NOTE_OLD_ONLY) => {
                shared = Some(NOTE_OLD_ONLY);
                (s, None)
            }
            n => (s, n),
        })
        .collect();
    (each, shared)
}

/// Seeing what an update would change, and making it: each with a heading
/// and a label.
pub fn update(
    sys: &System,
    config: &crate::installed::Config,
    have: Option<&crate::update::Source>,
    target: Option<&crate::update::Target>,
    machine: Option<&str>,
) -> Vec<(&'static str, &'static str, Shown)> {
    use crate::installed::Config;
    const LOOK: &str = "to look";
    const DO: &str = "to update";
    const REBUILD: &str = "rebuilds your system, as a new generation";
    let mut out = Vec::new();
    if target.is_some_and(|t| t.kind == crate::update::Kind::Rebuild) {
        // The preview compared with the specialisation running: the switch
        // stays in it, as without the flag it starts the base system.
        let special = crate::installed::running_specialisation();
        return rebuild_now(sys, config, machine, special.as_deref());
    }
    let channel = target
        .map(|t| t.name.as_str())
        .or_else(|| have?.channel.as_deref());
    if let Some(c) = channel.filter(|c| c.contains('-') && !c.contains(':')) {
        out.push((
            LOOK,
            "latest",
            shown(
                format!(
                    "curl -sL {}",
                    quote(&format!("https://channels.nixos.org/{c}/git-revision"))
                ),
                None,
                "Prints which commit of nixpkgs is the latest.",
                vec![],
            ),
        ));
    }
    use crate::update::Kind;
    let kind = target.map_or(Kind::Latest, |t| t.kind);
    // It means following something else from now on.
    let moves = !matches!(kind, Kind::Latest | Kind::Flake);
    // Only with another nixpkgs to use: without, it lists what you have.
    let preview = match config {
        Config::File => channel.map(|c| {
            let at = format!("nixpkgs=https://channels.nixos.org/{c}/nixexprs.tar.xz");
            let mut parts = flag_part(sys);
            parts.extend([
                part("-I nixpkgs=…", "the nixpkgs to use, just this once"),
                part(
                    "-f '<nixpkgs/nixos>'",
                    "your NixOS config, read as a rebuild reads it",
                ),
            ]);
            shown(
                format!(
                    "{} eval -I {} -f '<nixpkgs/nixos>' config.environment.systemPackages \
                     --apply 'map (p: p.name)'",
                    nix(sys),
                    quote(&at)
                ),
                None,
                "Lists the packages your config would give with another nixpkgs. Compare it with \
                 what you get without -I.",
                parts,
            )
        }),
        Config::Flake { dir, name, .. } => {
            let name = machine.unwrap_or(name);
            // Every input updated takes two steps by hand: not shown.
            let one = target.filter(|t| t.kind != Kind::Flake);
            let with = one.and_then(|t| {
                let i = have?.input.as_ref()?;
                Some(format!(
                    " --override-input {} {}",
                    quote(&i.name),
                    quote(t.url())
                ))
            });
            with.map(|with| {
                let mut parts = flakes_part(sys);
                parts.extend([
                    part("--override-input", "the nixpkgs to use, just this once"),
                    part("--no-write-lock-file", "leaves flake.lock as it is"),
                ]);
                shown(
                    format!(
                        "{} eval --no-write-lock-file{with} {} --apply 'map (p: p.name)'",
                        nix_flakes(sys),
                        quote(&crate::flake::system(
                            dir,
                            name,
                            ".config.environment.systemPackages"
                        ))
                    ),
                    None,
                    "Lists the packages your config would give with another nixpkgs. Compare it \
                     with what you get without --override-input.",
                    parts,
                )
            })
        }
    };
    if let Some(mut preview) = preview {
        preview.changes = Some("downloads that nixpkgs, and leaves a copy in the store as garbage");
        out.push((LOOK, "preview", preview));
    }
    if let (Some(t), Some(have)) = (target, have) {
        let check = crate::update::Check {
            have: have.clone(),
            ..Default::default()
        };
        let mut all = crate::cost::command(config, &check, t, machine);
        // nix-trek's own reading takes the lock file its preview made, in
        // its cache: not one to copy. Every input at its newest is locked
        // first, into a file of the command's own.
        if let Some(i) = all.iter().position(|a| a == "--reference-lock-file") {
            all.drain(i..(i + 2).min(all.len()));
        }
        let mut parts = vec![part("--dry-run", "only says what it would do")];
        let mut note = None;
        let mut command = all.iter().map(|a| quote(a)).collect::<Vec<_>>().join(" ");
        if let (Config::Flake { dir, .. }, Kind::Flake) = (config, t.kind) {
            const LOCK: &str = "/tmp/flake-update.lock";
            let (lock, _) = flake_update(
                sys,
                None,
                &format!(" --output-lock-file {LOCK}"),
                &quote(dir),
            );
            command = format!("{lock} && {command} --reference-lock-file {LOCK}");
            note = Some(NOTE_PIPELINE);
            parts.extend([
                part(
                    "--output-lock-file",
                    "locks every input at its newest into this file, not your flake.lock",
                ),
                part("--reference-lock-file", "builds with that lock file"),
            ]);
        }
        let mut cost = shown(
            command,
            note,
            "Says what the update would download, and what it would build here, without doing it.",
            parts,
        );
        cost.changes = Some("leaves recipes in the store, as garbage");
        out.push((LOOK, "cost", cost));
    }

    let mut step = |label, command, what, changes, parts: Vec<Part>| {
        let mut shown = change(command, what, changes);
        shown.parts = parts;
        out.push((DO, label, shown))
    };
    match config {
        Config::File => {
            if let (true, Some(c)) = (moves, channel) {
                step(
                    "1",
                    sudo(
                        sys,
                        &format!(
                            "nix-channel --add {} nixos",
                            quote(&format!("https://channels.nixos.org/{c}"))
                        ),
                    ),
                    match kind {
                        Kind::Unstable => "Has your system follow unstable from now on.",
                        _ => "Has your system follow the newer release from now on.",
                    },
                    "changes which nixpkgs your system follows",
                    vec![],
                );
            }
            step(
                if moves { "2" } else { "1" },
                sudo(sys, "nixos-rebuild switch --upgrade"),
                "Gets the latest nixpkgs of the channel you follow, and rebuilds your system \
                 with it.",
                REBUILD,
                vec![],
            );
        }
        Config::Flake { dir, .. } => {
            let at = quote(dir);
            let (sudo, _) = as_owner(sys, dir);
            if let (true, Some(t), Some(old)) =
                (moves, target, have.and_then(|h| h.channel.as_ref()))
            {
                step(
                    "1",
                    format!(
                        "{sudo}sed -i 's/{old}/{}/' {}",
                        t.name,
                        quote(&format!("{dir}/flake.nix"))
                    ),
                    match kind {
                        Kind::Unstable => {
                            "Has your flake follow unstable. Look at the file afterwards: it \
                             changes the name wherever it finds it."
                        }
                        _ => {
                            "Has your flake follow the newer release. Look at the file \
                             afterwards: it changes the name wherever it finds it."
                        }
                    },
                    "changes your flake.nix",
                    vec![],
                );
            }
            let input = have.and_then(|h| h.input.as_ref());
            let input = input.map_or("nixpkgs", |i| i.name.as_str());
            let (which, says) = match kind {
                Kind::Flake => (None, "Writes the newest of every input into flake.lock."),
                _ => (Some(input), "Writes the latest nixpkgs into flake.lock."),
            };
            let (command, flag) = flake_update(sys, which, "", &at);
            step(
                if moves { "2" } else { "1" },
                format!("{sudo}{command}"),
                says,
                "changes your flake.lock",
                flag.into_iter().collect(),
            );
            step(
                if moves { "3" } else { "2" },
                self::sudo(sys, &rebuild("switch", Some(config), machine)),
                "Rebuilds your system with it.",
                REBUILD,
                vec![],
            );
        }
    }
    out
}

/// Seeing what a rebuild would do, and doing it. `special`: the
/// specialisation running now, which the rebuild preview compares with.
fn rebuild_now(
    sys: &System,
    config: &crate::installed::Config,
    machine: Option<&str>,
    special: Option<&str>,
) -> Vec<(&'static str, &'static str, Shown)> {
    let dry = change(
        rebuild("dry-build", Some(config), machine),
        "Lists what a rebuild would build and download. It doesn't say what that changes.",
        "leaves recipes in the store, as garbage",
    );
    let mut command = sudo(sys, &rebuild("switch", Some(config), machine));
    let mut parts = vec![];
    if let Some(name) = special {
        let flag = format!("--specialisation {}", quote(name));
        command = format!("{command} {flag}");
        parts.push(part(
            &flag,
            "stays in the specialisation running now, which the preview compared with; \
             without it, the system switches to its base",
        ));
    }
    let switch = Shown {
        parts,
        ..change(
            command,
            "Rebuilds your system with your edits.",
            "rebuilds your system, as a new generation",
        )
    };
    vec![("to look", "preview", dry), ("to do it", "rebuild", switch)]
}

/// What to do about a setting of your config: each with a label.
/// `machine`: which of a flake's machines was read, when that's known
/// (`YourConfig::machine`).
pub fn setting(
    sys: &System,
    config: &crate::installed::Config,
    file: &crate::config::File,
    s: &crate::config::Setting,
    machine: Option<&str>,
) -> Vec<(&'static str, Shown)> {
    use crate::installed::Config;
    let mut out = Vec::new();
    let (sudo, needs_root) = as_owner(sys, &file.path);
    let line = s.line.map(|l| format!("+{l} ")).unwrap_or_default();
    let path = quote(&file.path.to_string_lossy());
    let (editor, which) = editor(std::env::var("EDITOR").ok());
    let mut edit = shown(
        format!("{sudo}{editor} {line}{path}"),
        None,
        "Opens the file where it's set. A change takes effect at the next rebuild.",
        vec![
            part(&editor, which),
            part(
                line.trim(),
                "the line to open it at (VS Code doesn't know this one)",
            ),
        ],
    );
    edit.parts.retain(|p| !p.part.is_empty());
    edit.changes = Some("whatever you change in the file");
    edit.needs_root = needs_root;
    out.push(("edit", edit));
    let name = match &s.home {
        Some(who) => format!("home-manager.users.{}.{}", attr_name(who), s.name),
        None => s.name.clone(),
    };
    let mut parts = vec![];
    // Packages print as their recipes' paths, which nobody can read: by
    // their names instead.
    let names = match s.value.kind.as_str() {
        "list" => " --apply 'map (p: p.name or p)'",
        "package" => " --apply 'p: p.name'",
        _ => "",
    };
    let value = match config {
        // nixos-option also prints its default and what it's for, but only
        // of an option itself: not of what's inside one (nix.settings'
        // experimental-features, a service's serviceConfig.Type).
        // (Not for packages, which it prints as recipes: by name below.)
        Config::File
            if s.home.is_none() && s.option.as_ref() == Some(&s.name) && names.is_empty() =>
        {
            format!("nixos-option {}", quote(&name))
        }
        // Not nix-instantiate --strict: it never ends on a package.
        Config::File => {
            parts = flag_part(sys);
            parts.push(part(
                "-f '<nixpkgs/nixos>'",
                "your NixOS config, read as a rebuild reads it",
            ));
            format!(
                "{} eval -f '<nixpkgs/nixos>' {}{names}",
                nix(sys),
                quote(&format!("config.{name}"))
            )
        }
        Config::Flake { dir, name: pc, .. } => format!(
            "{} eval --no-write-lock-file {}{names}",
            nix_flakes(sys),
            quote(&crate::flake::system(
                dir,
                machine.unwrap_or(pc),
                &format!(".config.{name}")
            ))
        ),
    };
    let mut value = shown(
        value,
        None,
        "Prints what it comes to, once every file has had its say.",
        parts,
    );
    if let Config::Flake { .. } = config {
        value.parts = flakes_part(sys);
        value.changes = Some(COPIES_FLAKE);
    }
    if !names.is_empty() && value.command.as_deref().is_some_and(|c| c.ends_with(names)) {
        value
            .parts
            .push(part("--apply", "prints each package by its name"));
    }
    out.push(("value", value));
    if let Some(o) = &s.option {
        let (url, whose) = match &s.home {
            None => (
                format!("https://search.nixos.org/options?query={}", url_escape(o)),
                "Opens what NixOS says about it, with examples, in your browser.",
            ),
            Some(_) => (
                format!(
                    "https://home-manager-options.extranix.com/?query={}",
                    url_escape(o)
                ),
                "Opens what Home Manager says about it, with examples, in your browser.",
            ),
        };
        out.push((
            "docs",
            shown(format!("xdg-open {}", quote(&url)), None, whose, vec![]),
        ));
    }
    out
}

/// What changing `path` takes: nothing more when it's yours or nix-trek
/// runs as root, else sudo (`"sudo "`, and true: it needs root).
fn as_owner(sys: &System, path: impl AsRef<std::path::Path>) -> (&'static str, bool) {
    match !needs_sudo(sys) || crate::system::owns(path) {
        true => ("", false),
        false => ("sudo ", true),
    }
}

/// The editor to open a file with, written out: `${EDITOR:-nano}` isn't
/// understood by every shell (fish), nor run when EDITOR has arguments
/// (zsh). EDITOR's own value is left unquoted, as it can have arguments.
fn editor(var: Option<String>) -> (String, &'static str) {
    match var.map(|v| v.trim().to_string()).filter(|v| !v.is_empty()) {
        Some(e) => (e, "your editor, from EDITOR"),
        None => ("nano".into(), "an editor; EDITOR would name yours"),
    }
}

/// What to do about one of a flake's inputs: each with a label. One pinned
/// in flake.nix has no update: `nix flake update` leaves it as it is.
pub fn input(sys: &System, flake: &crate::inputs::Flake, name: &str) -> Vec<(&'static str, Shown)> {
    let dir = quote(&flake.dir.to_string_lossy());
    let (sudo, needs_root) = as_owner(sys, &flake.dir);
    let (command, flag) = flake_update(sys, Some(name), "", &dir);
    let mut parts = flakes_part(sys);
    parts.extend(flag);
    let mut update = shown(
        format!("{sudo}{command}"),
        None,
        "Gets its latest version, and writes that into flake.lock. Nothing else changes until \
         you rebuild.",
        parts,
    );
    update.changes = Some("changes your flake.lock");
    update.needs_root = needs_root;
    let pinned = flake.inputs.iter().any(|i| i.name == name && i.pinned);
    let mut all = shown(
        format!(
            "{} flake metadata --no-write-lock-file {dir}",
            nix_flakes(sys)
        ),
        None,
        "Prints all the inputs as a tree, with the version of each.",
        flakes_part(sys),
    );
    all.changes = Some(COPIES_FLAKE);
    match pinned {
        true => vec![("all", all)],
        false => vec![("update", update), ("all", all)],
    }
}

/// What lists the generations of the profile `root` is one of, closest to
/// the page.
pub fn generations(sys: &System, profile: &str, root: &crate::roots::RootKind) -> Shown {
    use crate::roots::RootKind::*;
    match root {
        SystemGeneration { .. } => category(sys, Category::SystemGenerations, Some(profile)),
        ChannelsGeneration { .. } => category(sys, Category::Channels, Some(profile)),
        // `nix profile history` goes by a manifest, which a Home Manager
        // generation hasn't: it would say "No changes." to each.
        HomeManagerGeneration { .. } => shown(
            format!("nix-env --list-generations --profile {}", quote(profile)),
            Some(NOTE_OLD_CLI),
            "Lists Home Manager's generations and their dates.",
            vec![part("--list-generations", "one line per generation")],
        )
        .differs("It doesn't say what each one changed."),
        _ => category(sys, Category::ProfileGenerations, Some(profile)),
    }
}

/// How to remove a whole profile, for one nix-trek won't empty: a cleanup
/// never deletes the generation in use, as that is the profile itself.
/// Only a profile of yours that nothing is known to use: not your default
/// profile (`~/.nix-profile`), Home Manager's, channels or the system.
/// Nix has no command that removes a profile; it deletes every generation
/// but the one in use, and `rm` takes the profile's two links, each named.
pub fn remove_profile(l: &crate::load::Loaded, profile: &crate::history::Profile) -> Option<Shown> {
    use crate::roots::RootKind;
    let current = profile.current()?;
    let root = l.roots.get(current.root)?;
    if !matches!(root.kind, RootKind::ProfileGeneration { .. })
        || profile.generations.iter().any(|g| g.home_manager)
    {
        return None;
    }
    let path = std::path::Path::new(&profile.path);
    let file = path.file_name()?.to_string_lossy();
    if file == "profile" || file == "home-manager" {
        return None;
    }
    // The one ~/.nix-profile points at is in use, whatever its name.
    let default = l.ctx.home.as_ref().and_then(|h| {
        let to = std::fs::read_link(h.join(".nix-profile")).ok()?;
        Some(to == path)
    });
    if default == Some(true) || !crate::roots::holds_yours(path.parent()?, &l.ctx) {
        return None;
    }
    let p = quote(&profile.path);
    let sys = &l.system;
    let mut command = String::new();
    if profile.generations.len() > 1 {
        let nix = nix_flakes(sys);
        command.push_str(&format!("{nix} profile wipe-history --profile {p} && "));
    }
    command.push_str(&format!("rm {p} {}", quote(&root.link)));
    let mut what = "Removes the whole profile: first every generation but the one in use, with \
                    Nix's own command, then the profile and that generation, both links. Only if \
                    nothing uses it any more: a script, a service or your PATH may."
        .to_string();
    // Other roots at the same path keep it all the same.
    let others = crate::report::also_links(l, current.holder);
    if !others.is_empty() {
        what.push_str(&also_points(&others));
    }
    let mut parts = vec![part(
        "rm",
        "the profile's link and its generation's; never a folder",
    )];
    if profile.generations.len() > 1 {
        let mut first = flakes_part(sys);
        first.push(part(
            "profile wipe-history",
            "deletes every generation but the one in use",
        ));
        parts.splice(0..0, first);
    }
    Some(Shown {
        changes: Some("removes this profile and everything installed in it"),
        ..shown(
            command,
            Some("no Nix command removes a profile; this is the pipeline"),
            &what,
            parts,
        )
    })
}

/// Whether `go_to` says how to go to a system generation here: with
/// NixOS's switch-to-configuration. nix-darwin's isn't offered, as it
/// hasn't been tried.
pub fn goes_to_systems(sys: &System) -> bool {
    sys.nixos
}

/// Going back to a generation, or forward: each step with a label.
/// Empty when there is no telling how.
pub fn go_to(
    sys: &System,
    ctx: &crate::roots::Context,
    profile: &crate::history::Profile,
    generation: u32,
    root: &crate::roots::Root,
) -> Vec<(&'static str, Shown)> {
    use crate::roots::RootKind::*;
    let p = quote(&profile.path);
    let link = quote(&root.link);
    let one = |label, command, what, changes| (label, change(command, what, changes));
    let for_system = "switches your running system";
    let for_profile = "changes what is installed in this profile";
    match &root.kind {
        SystemGeneration { .. } if goes_to_systems(sys) => {
            let undone = "Your config stays as it is, so the next rebuild brings back what you \
                          left. To stay here, change your config too. A different kernel takes a \
                          restart.";
            let after = match profile.current().filter(|g| g.starts_next) {
                Some(next) => format!(
                    "Switches to it until you restart: then generation {} starts.",
                    next.number
                ),
                None => {
                    "Switches to it until you restart: then you're back where you are now.".into()
                }
            };
            let (try_label, try_it) = one(
                "try it",
                sudo(sys, &format!("{link}/bin/switch-to-configuration test")),
                &after,
                for_system,
            );
            let (a, mut first) = one(
                "1",
                sudo(
                    sys,
                    &format!("nix-env --profile {p} --switch-generation {generation}"),
                ),
                "Makes it the system profile's current generation. Step 2 switches to it.",
                "changes which generation is the current one",
            );
            first.note = Some(NOTE_OLD_CLI);
            let (b, second) = one(
                "2",
                sudo(sys, &format!("{p}/bin/switch-to-configuration switch")),
                &format!(
                    "Switches to it now, and makes it the one your machine starts with: the \
                     first in the boot menu. {undone} For one start only, without a command, \
                     pick it in the boot menu instead."
                ),
                for_system,
            );
            vec![(try_label, try_it), (a, first), (b, second)]
        }
        ProfileGeneration { profile: name, .. } => {
            // Yours is the one Nix means when it isn't told.
            let which = match name == "your profile" && profile.name == *name {
                true => String::new(),
                false => format!(" --profile {p}"),
            };
            use crate::cleanup::{Access, access};
            let mine = access(root, ctx, sys.is_root) == Access::Mine;
            let to = profile.generations.iter().find(|g| g.number == generation);
            let what = match to.is_some_and(|g| profile.leaves_home_manager(g)) {
                true => {
                    "Makes it the current generation. It is without Home Manager: what Home \
                     Manager installed goes, the home-manager command too. To go back with \
                     Home Manager, switch to one of its own generations instead. The others \
                     stay, so you can switch again."
                }
                false => {
                    "Makes it the current generation. The others stay, so you can switch again."
                }
            };
            let back = format!(
                "{} profile rollback{which} --to {generation}",
                nix_flakes(sys)
            );
            let back = if mine { back } else { sudo(sys, &back) };
            vec![one("switch", back, what, for_profile)]
        }
        HomeManagerGeneration { .. } => vec![one(
            "switch",
            format!("{link}/activate"),
            "Switches your home to it. Your config stays as it is, so the next `home-manager \
             switch` brings back what you left.",
            "changes the files in your home that Home Manager looks after",
        )],
        ChannelsGeneration { .. } if profile.path.contains("/root/") => vec![one(
            "switch",
            sudo(sys, &format!("nix-channel --rollback {generation}")),
            "Goes back to the nixpkgs of then. Your system stays as it is until you rebuild it.",
            "changes which nixpkgs a rebuild uses",
        )],
        ChannelsGeneration { profile: name, .. } if name.starts_with("your ") => vec![one(
            "switch",
            format!("nix-channel --rollback {generation}"),
            "Goes back to the nixpkgs of then. What you installed stays as it is until you \
             install, or switch Home Manager, again.",
            "changes which nixpkgs your own nix-env, nix-shell and home-manager use",
        )],
        _ => vec![],
    }
}

/// What differs between two generations.
pub fn diff(sys: &System, old: &str, new: &str) -> Shown {
    let mut parts = flag_part(sys);
    parts.push(part(
        "store diff-closures",
        "compares two things with all they need",
    ));
    shown(
        format!(
            "{} store diff-closures {} {}",
            nix(sys),
            quote(old),
            quote(new)
        ),
        None,
        "Lists every package whose version or size differs between the two.",
        parts,
    )
    .differs(
        "It counts what packages need in turn, so it lists far more; and it doesn't say which \
         services and files differ.",
    )
}

/// One step of a cleanup.
pub fn cleanup(step: &crate::cleanup::Step) -> Shown {
    use crate::cleanup::StepKind::*;
    let mut s = match step.kind {
        RemoveLinks => Shown {
            changes: Some("removes these links; your own files stay"),
            ..shown(
                step.command(),
                None,
                "Removes links to the store that `nix build` or a dev shell left in your folders. \
                 They're what stops a cleanup from deleting what was built.",
                vec![],
            )
        },
        DeleteGenerations => Shown {
            changes: Some("deletes these generations: you can't go back to them"),
            ..shown(
                step.command(),
                Some("older command set: the newer `nix` can't delete generations by number"),
                "Deletes generations of a profile. The store isn't touched yet: what they kept \
                 becomes garbage.",
                vec![
                    part("-p", "which profile"),
                    part("--delete-generations", "which ones; never the one in use"),
                ],
            )
        },
        BootMenu => Shown {
            changes: Some("writes the boot menu again"),
            ..shown(
                step.command(),
                Some("NixOS's own command, not Nix's"),
                "Writes the boot menu again, from the generations there are now. Nix leaves the \
                 menu alone when it deletes one, so it would still list a system that's gone.",
                vec![part(
                    "boot",
                    "only the menu: nothing running is changed or restarted",
                )],
            )
        },
        Collect => Shown {
            changes: Some("deletes the garbage: everything in the store that nothing needs"),
            ..shown(
                step.command(),
                None,
                "Deletes every store path that no root needs. Nix calls this garbage collection.",
                vec![],
            )
        },
    };
    s.needs_root = step.sudo;
    s
}

/// " What it keeps stays while your profile, generation 3 points at it
/// too.": other roots at a profile's path, said once for every face.
pub fn also_points(others: &[crate::report::AlsoLink]) -> String {
    let names: Vec<String> = others.iter().map(|o| o.description.clone()).collect();
    format!(
        " What it keeps stays while {} at it too.",
        crate::format::and_list_verb(&names, "points", "point")
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rebuild_in_a_specialisation_stays_in_it() {
        let flake = crate::installed::Config::Flake {
            dir: "/etc/nixos".into(),
            name: "pc".into(),
            exact: false,
        };
        let nixos = System {
            nixos: true,
            ..sys(true)
        };
        let switch = |special| {
            let all = rebuild_now(&nixos, &flake, None, special);
            all.into_iter().find(|s| s.1 == "rebuild").unwrap().2
        };
        let s = switch(Some("gaming"));
        assert_eq!(
            s.command.as_deref(),
            Some("sudo nixos-rebuild switch --flake '/etc/nixos#pc' --specialisation gaming")
        );
        assert_eq!(s.parts[0].part, "--specialisation gaming");
        assert!(s.needs_root);
        let s = switch(None);
        assert_eq!(
            s.command.as_deref(),
            Some("sudo nixos-rebuild switch --flake '/etc/nixos#pc'")
        );
        assert!(s.parts.is_empty());
    }

    /// Measured on Nix 2.31: `nix store gc --dry-run` prints no paths and
    /// no count (only "finding garbage collector roots..." on stderr), so
    /// the note mustn't promise one.
    /// `why` lists two `nix-store` commands: the note they share is said
    /// once, after them; a note of a command's own stays with it.
    #[test]
    fn a_shared_note_is_said_once() {
        let cs = [
            roots_of("/nix/store/a-x"),
            referrers("/nix/store/a-x"),
            garbage(),
        ];
        let (each, shared) = said_once(&cs);
        assert_eq!(shared, Some(NOTE_OLD_ONLY));
        assert_eq!(each[0].1, None);
        assert_eq!(each[1].1, None);
        assert_eq!(each[2].1, garbage().note);
        assert!(!NOTE_OLD_ONLY.contains("old CLI"));
        let (_, none) = said_once(&[garbage()]);
        assert_eq!(none, None);
    }

    #[test]
    fn the_garbage_note_says_what_the_new_cli_prints() {
        let note = garbage().note.unwrap();
        assert!(!note.contains("count"), "{note}");
        assert!(note.ends_with("prints nothing"), "{note}");
    }

    /// `nix-store --query --roots` on a recipe over-counts, against gc
    /// (Nix's computeFSClosure adds every valid output; gc only those whose
    /// deriver is the recipe): the dialog says so for recipes, only.
    #[test]
    fn the_roots_query_says_where_it_parts_from_gc_on_a_recipe() {
        let drv = roots_of("/nix/store/x-systemd-258.7.drv").differs.unwrap();
        assert!(
            drv.contains("{censored}") && drv.contains("For a recipe"),
            "{drv}"
        );
        let out = roots_of("/nix/store/x-systemd-258.7").differs.unwrap();
        assert!(!out.contains("recipe"), "{out}");
    }

    #[test]
    fn way_kinds_are_the_four_documented() {
        let all = [
            WayKind::Run,
            WayKind::Shell,
            WayKind::Profile,
            WayKind::Config,
        ];
        let json: Vec<String> = all
            .iter()
            .map(|k| serde_json::to_string(k).unwrap())
            .collect();
        assert_eq!(json, ["\"run\"", "\"shell\"", "\"profile\"", "\"config\""]);
    }

    fn sys(enabled: bool) -> System {
        System {
            os: "linux".into(),
            nixos: false,
            nix_version: None,
            nix_command_enabled: enabled,
            flakes_enabled: enabled,
            keep_derivations: true,
            keep_outputs: false,
            auto_optimise_store: false,
            store_optimised: false,
            is_root: false,
            current_system: None,
            booted_system: None,
            reboot_pending: false,
            boot: None,
            menu_behind: false,
            store: None,
            notes: vec![],
        }
    }

    #[test]
    fn a_closure_is_listed_with_the_new_cli() {
        let (p, d) = ("/nix/store/a-x", "/nix/store/b-x.drv");
        let mut s = sys(true);
        let c = |sh: Shown| (sh.command.unwrap(), sh.note);
        assert_eq!(
            c(requisites(&s, p)),
            ("nix path-info -r /nix/store/a-x".into(), None)
        );
        assert_eq!(
            c(build_inputs(&s, d, true)),
            ("nix path-info -r /nix/store/b-x.drv".into(), None)
        );
        // Before 2.15, a .drv given to the new CLI meant what it builds.
        s.nix_version = Some("2.13.6".into());
        assert_eq!(
            c(build_inputs(&s, d, true)),
            ("nix-store -qR /nix/store/b-x.drv".into(), Some(NOTE_DRV))
        );
        s.nix_command_enabled = false;
        assert!(
            c(requisites(&s, p))
                .0
                .starts_with("nix --extra-experimental-features")
        );
    }

    #[test]
    fn the_store_total_prints_whole_bytes() {
        // `print s` gives 4.47751e+10 with mawk.
        let c = store_total(&sys(true)).command.unwrap();
        assert_eq!(
            c,
            r#"nix path-info --all -s | awk '{s+=$2} END {printf "%.0f\n", s}'"#
        );
    }

    #[test]
    fn adds_the_feature_flag_when_needed() {
        let p = "/nix/store/abc-hello";
        assert_eq!(
            closure(&sys(true), p).command.unwrap(),
            "nix path-info -Sh /nix/store/abc-hello"
        );
        let off = closure(&sys(false), p);
        assert_eq!(
            off.command.unwrap(),
            "nix --extra-experimental-features nix-command path-info -Sh /nix/store/abc-hello"
        );
        assert!(
            off.parts[0]
                .part
                .starts_with("--extra-experimental-features")
        );
    }

    #[test]
    fn your_profiles_commands_are_the_ones_this_nix_takes() {
        let mut s = sys(true);
        s.nixos = true;
        let add = |s: &System| yours(s).add;
        s.nix_version = Some("2.31.5".into());
        assert_eq!(add(&s), "nix profile add 'nixpkgs#NAME'");
        s.nix_version = Some("2.28.4".into());
        assert_eq!(add(&s), "nix profile install 'nixpkgs#NAME'");
        // Lix.
        s.nix_version = Some("2.94.2".into());
        assert_eq!(add(&s), "nix profile install 'nixpkgs#NAME'");
        s.flakes_enabled = false;
        let y = yours(&s);
        assert!(y.old);
        assert_eq!(
            [y.add, y.remove, y.back],
            [
                "nix-env -iA nixos.NAME",
                "nix-env -e NAME",
                "nix-env --rollback"
            ]
        );
    }

    #[test]
    fn the_system_goes_back_only_on_nixos() {
        let mut s = sys(true);
        assert_eq!(system_back(&s), None);
        s.nixos = true;
        assert_eq!(
            system_back(&s).as_deref(),
            Some("sudo nixos-rebuild switch --rollback")
        );
    }

    #[test]
    fn a_rebuild_names_a_flake() {
        use crate::installed::Config;
        assert_eq!(
            rebuild("switch", Some(&Config::File), None),
            "nixos-rebuild switch"
        );
        assert_eq!(rebuild("switch", None, None), "nixos-rebuild switch");
        let flake = Config::Flake {
            dir: "/homes/me/cfg".into(),
            name: "nix-trek".into(),
            exact: false,
        };
        assert_eq!(
            rebuild("boot", Some(&flake), Some("box")),
            "nixos-rebuild boot --flake '/homes/me/cfg#box'"
        );
    }

    #[test]
    fn the_docs_address_escapes_the_option_name() {
        let mut file = crate::config::File::default();
        file.path = "/nowhere/x.nix".into();
        let name = "users.users.<name>.\"x\"";
        let mut s = crate::config::Setting {
            name: name.into(),
            option: Some(name.into()),
            ..Default::default()
        };
        let docs = |s: &crate::config::Setting| {
            let all = setting(&sys(true), &crate::installed::Config::File, &file, s, None);
            let (_, d) = all.into_iter().find(|(l, _)| *l == "docs").unwrap();
            d.command.unwrap()
        };
        assert_eq!(
            docs(&s),
            "xdg-open 'https://search.nixos.org/options?query=users.users.%3Cname%3E.%22x%22'"
        );
        s.home = Some("me".into());
        assert!(docs(&s).ends_with("/?query=users.users.%3Cname%3E.%22x%22'"));
        assert_eq!(url_escape("c++ a&b #x"), "c%2B%2B%20a%26b%20%23x");
    }

    #[test]
    fn the_editor_is_written_out() {
        assert_eq!(editor(None).0, "nano");
        assert_eq!(editor(Some(" ".into())).0, "nano");
        assert_eq!(editor(Some("code --wait".into())).0, "code --wait");
        let mut file = crate::config::File::default();
        file.path = "/nowhere/x.nix".into();
        let s = crate::config::Setting {
            name: "a".into(),
            line: Some(3),
            ..Default::default()
        };
        let all = setting(&sys(true), &crate::installed::Config::File, &file, &s, None);
        let edit = all[0].1.command.clone().unwrap();
        assert!(!edit.contains('$'), "{edit}");
        assert!(edit.ends_with(" +3 /nowhere/x.nix"), "{edit}");
    }

    #[test]
    fn commands_that_read_flakes_turn_flakes_on_when_needed() {
        let mut s = sys(true);
        s.flakes_enabled = false;
        let flakes = "nix --extra-experimental-features 'nix-command flakes' ";
        let c = |sh: Shown| sh.command.unwrap();
        assert!(c(profile_packages(&s, None)).starts_with(flakes));
        let history = category(&s, Category::ProfileGenerations, None);
        assert!(c(history.clone()).starts_with(flakes));
        assert!(history.parts[0].part.contains("flakes"));
        let mut f = crate::inputs::Flake::default();
        f.dir = "/nowhere".into();
        for (_, sh) in input(&s, &f, "nixpkgs") {
            assert!(c(sh).contains(flakes), "{flakes}");
        }
        // What reads no flake needs only the new command.
        assert_eq!(
            c(closure(&s, "/nix/store/a")),
            "nix path-info -Sh /nix/store/a"
        );
        s.nix_command_enabled = false;
        assert!(
            c(closure(&s, "/nix/store/a"))
                .starts_with("nix --extra-experimental-features nix-command ")
        );
        assert!(c(profile_packages(&sys(true), None)).starts_with("nix profile"));
    }

    #[test]
    fn flake_commands_name_the_system_and_leave_flake_lock_alone() {
        use crate::installed::Config;
        let flake = Config::Flake {
            dir: "/homes/me/nixos".into(),
            name: "my.pc".into(),
            exact: true,
        };
        let mut file = crate::config::File::default();
        file.path = "/nowhere/x.nix".into();
        let s = crate::config::Setting {
            name: "networking.hostName".into(),
            ..Default::default()
        };
        let all = setting(&sys(true), &flake, &file, &s, None);
        let (_, value) = all.iter().find(|(l, _)| *l == "value").unwrap();
        assert_eq!(
            value.command.as_deref(),
            Some(
                "nix eval --no-write-lock-file \
                 '/homes/me/nixos#nixosConfigurations.\"my.pc\".config.networking.hostName'"
            )
        );
        assert_eq!(value.changes, Some(COPIES_FLAKE));
        // A user name with a dot is one name.
        let s = crate::config::Setting {
            name: "programs.git.enable".into(),
            home: Some("first.last".into()),
            ..Default::default()
        };
        let all = setting(&sys(true), &flake, &file, &s, None);
        let (_, value) = all.iter().find(|(l, _)| *l == "value").unwrap();
        let value = value.command.as_deref().unwrap();
        assert!(
            value.ends_with(".config.home-manager.users.\"first.last\".programs.git.enable'"),
            "{value}"
        );
        let mut f = crate::inputs::Flake::default();
        f.dir = "/homes/me/nixos".into();
        let all = input(&sys(true), &f, "nixpkgs");
        let (_, all) = all.iter().find(|(l, _)| *l == "all").unwrap();
        assert_eq!(
            all.command.as_deref(),
            Some("nix flake metadata --no-write-lock-file /homes/me/nixos")
        );
        assert_eq!(all.changes, Some(COPIES_FLAKE));
        let mut check = crate::update::Check::sample();
        check.have.input = Some(crate::update::Input {
            name: "nixpkgs".into(),
            url: "github:NixOS/nixpkgs/nixos-25.11".into(),
        });
        let t = &check.targets[1];
        let look = update(&sys(true), &flake, Some(&check.have), Some(t), None);
        let (_, _, preview) = look.iter().find(|(_, l, _)| *l == "preview").unwrap();
        let preview = preview.command.as_deref().unwrap();
        assert!(
            preview.contains("#nixosConfigurations.\"my.pc\".config"),
            "{preview}"
        );
        assert!(preview.contains("--override-input nixpkgs "), "{preview}");
    }

    #[test]
    fn the_cost_of_updating_every_input_locks_them_first() {
        use crate::installed::Config;
        let flake = Config::Flake {
            dir: "/homes/me/nixos".into(),
            name: "pc".into(),
            exact: true,
        };
        let check = crate::update::Check::sample_flake();
        let all = update(
            &sys(true),
            &flake,
            Some(&check.have),
            Some(&check.targets[0]),
            None,
        );
        let (_, _, cost) = all.iter().find(|(_, l, _)| *l == "cost").unwrap();
        let c = cost.command.as_deref().unwrap();
        assert!(
            c.starts_with(
                "nix flake update --output-lock-file /tmp/flake-update.lock \
                 --flake /homes/me/nixos && "
            ),
            "{c}"
        );
        assert!(
            c.ends_with(" --reference-lock-file /tmp/flake-update.lock"),
            "{c}"
        );
        assert_eq!(c.matches("--reference-lock-file").count(), 1, "{c}");
        assert_eq!(cost.note, Some(NOTE_PIPELINE));
        // Moving to another nixpkgs takes no lock file.
        let mut check = crate::update::Check::sample();
        check.have.input = Some(crate::update::Input {
            name: "nixpkgs".into(),
            url: "github:NixOS/nixpkgs/nixos-25.11".into(),
        });
        let all = update(
            &sys(true),
            &flake,
            Some(&check.have),
            Some(&check.targets[1]),
            None,
        );
        let (_, _, cost) = all.iter().find(|(_, l, _)| *l == "cost").unwrap();
        let c = cost.command.as_deref().unwrap();
        assert!(!c.contains("reference-lock-file"), "{c}");
        assert!(c.contains("--override-input nixpkgs "), "{c}");
    }

    #[test]
    fn updating_an_input_is_written_as_this_nix_takes_it() {
        use crate::installed::Config;
        let mut f = crate::inputs::Flake::default();
        f.dir = "/nowhere".into();
        let flake = Config::Flake {
            dir: "/nowhere".into(),
            name: "pc".into(),
            exact: true,
        };
        let commands = |v: Option<&str>| -> Vec<String> {
            let mut s = sys(true);
            s.nix_version = v.map(String::from);
            let one = input(&s, &f, "nixpkgs").remove(0).1;
            let check = crate::update::Check::sample_flake();
            let all = update(&s, &flake, Some(&check.have), Some(&check.targets[0]), None);
            let cost = all.iter().find(|(_, l, _)| *l == "cost").unwrap();
            let every = all.iter().find(|(_, l, _)| *l == "1").unwrap();
            // (sudo: /nowhere isn't yours.)
            [&one, &cost.2, &every.2]
                .map(|s| s.command.clone().unwrap().replace("sudo ", ""))
                .to_vec()
        };
        let new = [
            "nix flake update nixpkgs --flake /nowhere",
            "nix flake update --output-lock-file /tmp/flake-update.lock --flake /nowhere",
            "nix flake update --flake /nowhere",
        ];
        // Nix 2.19 on, and a Nix that didn't say.
        for v in [None, Some("2.19.0"), Some("2.31.2")] {
            let got = commands(v);
            assert_eq!(got[0], new[0]);
            assert!(got[1].starts_with(new[1]), "{}", got[1]);
            assert_eq!(got[2], new[2]);
        }
        // Older Nix, and Lix (2.90 on).
        for v in ["2.18.9", "2.93.3"] {
            let got = commands(Some(v));
            assert_eq!(got[0], "nix flake lock --update-input nixpkgs /nowhere");
            assert!(
                got[1].starts_with(
                    "nix flake update --output-lock-file /tmp/flake-update.lock /nowhere && "
                ),
                "{}",
                got[1]
            );
            assert_eq!(got[2], "nix flake update /nowhere");
        }
        let mut s = sys(true);
        s.nix_version = Some("2.93.3".into());
        let one = input(&s, &f, "nixpkgs").remove(0).1;
        assert!(one.parts.iter().any(|p| p.part == "--update-input"));
    }

    #[test]
    fn an_input_pinned_in_flake_nix_has_no_update() {
        let mut f = crate::inputs::Flake::default();
        f.dir = "/nowhere".into();
        let one = |name: &str, pinned| crate::inputs::Input {
            name: name.into(),
            pinned,
            ..Default::default()
        };
        f.inputs = vec![one("nixpkgs", false), one("hm", true)];
        let labels = |name| -> Vec<&str> {
            input(&sys(true), &f, name)
                .into_iter()
                .map(|(l, _)| l)
                .collect()
        };
        assert_eq!(labels("nixpkgs"), ["update", "all"]);
        assert_eq!(labels("hm"), ["all"]);
    }

    #[test]
    fn a_preview_is_offered_only_with_another_nixpkgs_to_use() {
        use crate::installed::Config;
        let flake = Config::Flake {
            dir: "/homes/me/nixos".into(),
            name: "pc".into(),
            exact: true,
        };
        let labels = |all: Vec<(&str, &'static str, Shown)>| -> Vec<&'static str> {
            all.into_iter().map(|(_, l, _)| l).collect()
        };
        // Nothing checked yet, or nixpkgs from somewhere nix-trek can't follow.
        let check = crate::update::Check::sample();
        let t = &check.targets[1];
        assert!(!labels(update(&sys(true), &flake, None, None, None)).contains(&"preview"));
        let none = update(&sys(true), &flake, Some(&check.have), Some(t), None);
        assert!(!labels(none).contains(&"preview"));
        // A channel config with the channel known has one.
        let file = update(&sys(true), &Config::File, Some(&check.have), Some(t), None);
        let (_, _, preview) = file.iter().find(|(_, l, _)| *l == "preview").unwrap();
        // The new CLI, as the flake's preview and a setting's value.
        let c = preview.command.as_deref().unwrap();
        assert!(c.starts_with("nix eval -I nixpkgs=https://"), "{c}");
        assert!(
            c.ends_with(
                " -f '<nixpkgs/nixos>' config.environment.systemPackages --apply 'map (p: p.name)'"
            ),
            "{c}"
        );
        let mut have = check.have.clone();
        have.channel = None;
        let file = update(&sys(true), &Config::File, Some(&have), None, None);
        assert!(!labels(file).contains(&"preview"));
    }

    #[test]
    fn a_value_inside_an_option_or_of_home_manager_is_printed_by_nix_eval() {
        use crate::installed::Config;
        let file = crate::config::File::default();
        let value = |name: &str, option: &str, home: Option<&str>| {
            let s = crate::config::Setting {
                name: name.into(),
                option: Some(option.into()),
                home: home.map(Into::into),
                ..Default::default()
            };
            let all = setting(&sys(true), &Config::File, &file, &s, None);
            let (_, value) = all.into_iter().find(|(l, _)| *l == "value").unwrap();
            value.command.unwrap()
        };
        assert_eq!(
            value("networking.hostName", "networking.hostName", None),
            "nixos-option networking.hostName"
        );
        assert_eq!(
            value("nix.settings.experimental-features", "nix.settings", None),
            "nix eval -f '<nixpkgs/nixos>' config.nix.settings.experimental-features"
        );
        assert_eq!(
            value(
                "systemd.network.networks.\"50-eth0\".matchConfig.Name",
                "systemd.network.networks",
                None
            ),
            "nix eval -f '<nixpkgs/nixos>' \
             'config.systemd.network.networks.\"50-eth0\".matchConfig.Name'"
        );
        assert_eq!(
            value("home.packages", "home.packages", Some("me")),
            "nix eval -f '<nixpkgs/nixos>' config.home-manager.users.me.home.packages"
        );
    }

    #[test]
    fn a_flake_whose_machine_isnt_the_hosts_is_named_as_it_was_read() {
        use crate::installed::Config;
        // The host is nix-trek; the flake's only machine is box.
        let flake = Config::Flake {
            dir: "/homes/me/fl".into(),
            name: "nix-trek".into(),
            exact: false,
        };
        let mut file = crate::config::File::default();
        file.path = "/nowhere/x.nix".into();
        let s = crate::config::Setting {
            name: "networking.hostName".into(),
            ..Default::default()
        };
        let all = setting(&sys(true), &flake, &file, &s, Some("box"));
        let (_, value) = all.iter().find(|(l, _)| *l == "value").unwrap();
        let value = value.command.as_deref().unwrap();
        assert!(
            value.contains("#nixosConfigurations.\"box\".config"),
            "{value}"
        );
        let all = update(
            &sys(true),
            &flake,
            None,
            Some(&crate::update::Target::rebuild()),
            Some("box"),
        );
        for (_, _, s) in &all {
            let c = s.command.as_deref().unwrap();
            assert!(c.ends_with("'/homes/me/fl#box'"), "{c}");
        }
    }

    #[test]
    fn searching_by_name_matches_names_only_and_takes_the_text_as_it_is() {
        use std::io::Write;
        let paths = format!(
            "/nix/store/{h}-nix-2.31.5\n/nix/store/{h}-hello-2.12\n/nix/store/{h}-x-doc\n\
             /nix/store/{h}-a.b\n/nix/store/{h}-axb\n",
            h = "0123456789abcdfghijklmnpqrsvwxyz"
        );
        let kept = |q: &str| -> Vec<String> {
            let command = search(&sys(true), q).command.unwrap();
            let (_, grep) = command.split_once(" | ").unwrap();
            let mut sh = std::process::Command::new("sh")
                .args(["-c", grep])
                .stdin(std::process::Stdio::piped())
                .stdout(std::process::Stdio::piped())
                .spawn()
                .unwrap();
            sh.stdin
                .take()
                .unwrap()
                .write_all(paths.as_bytes())
                .unwrap();
            let out = sh.wait_with_output().unwrap();
            let out = String::from_utf8(out.stdout).unwrap();
            out.lines()
                .map(|l| l.split_once('-').unwrap().1.to_string())
                .collect()
        };
        assert_eq!(kept("nix"), ["nix-2.31.5"]);
        assert_eq!(kept(" HELLO "), ["hello-2.12"]);
        assert_eq!(kept("-doc"), ["x-doc"]);
        assert_eq!(kept("a.b"), ["a.b"]);
    }

    #[test]
    fn a_quote_or_a_backslash_reads_the_same_in_every_shell() {
        assert_eq!(quote("/a b"), "'/a b'");
        assert_eq!(quote("/it's"), r#"'/it'"'"'s'"#);
        assert_eq!(quote(r"/back\'q"), r#"'/back'"\\"''"'"'q'"#);
        // As sh reads it back.
        for p in ["/it's", r"/back\'q", r"/a\\b", "/$HOME `x` !!"] {
            let out = std::process::Command::new("sh")
                .args(["-c", &format!("printf %s {}", quote(p))])
                .output()
                .unwrap();
            assert_eq!(String::from_utf8_lossy(&out.stdout), p);
        }
        // Still a word when there's nothing to it, or it starts with `=`.
        assert_eq!(quote(""), "''");
        assert_eq!(quote("=sh"), "'=sh'");
        assert_eq!(quote("a=b"), "a=b");
        let words = |shell: &str, p: &str| {
            let out = std::process::Command::new(shell)
                .args(["-c", &format!("printf '<%s>' {} x", quote(p))])
                .output()
                .ok()?;
            Some(String::from_utf8_lossy(&out.stdout).into_owned())
        };
        assert_eq!(words("sh", "").unwrap(), "<><x>");
        // zsh, where there is one.
        if let Some(said) = words("zsh", "=sh") {
            assert_eq!(said, "<=sh><x>");
        }
    }

    #[test]
    fn quotes_unusual_paths() {
        assert_eq!(
            roots_of("/homes/a b/result").command.unwrap(),
            "nix-store --query --roots '/homes/a b/result'"
        );
    }

    #[test]
    fn ways_to_get_a_package() {
        let l = crate::nixpkgs::Packages::sample();
        let get = |q: &str| l.get(l.search(q, 1).0[0].index);
        let all = |s: &System, q: &str, c: Option<&str>| -> Vec<String> {
            let ways = ways(s, &get(q), c, None);
            ways.into_iter().filter_map(|w| w.shown.command).collect()
        };
        let mut s = sys(true);
        (s.nixos, s.nix_version) = (true, Some("2.31.5".into()));
        assert_eq!(
            all(&s, "ripgrep", Some("rg")),
            [
                "nix run 'nixpkgs#ripgrep'",
                "nix shell 'nixpkgs#ripgrep'",
                "nix profile add 'nixpkgs#ripgrep'",
                "environment.systemPackages = [ pkgs.ripgrep ];",
                "home.packages = [ pkgs.ripgrep ];",
            ]
        );
        // A system config only where there is one: a Mac without
        // nix-darwin has none, so it isn't offered there.
        let mut mac = s.clone();
        (mac.os, mac.nixos, mac.current_system) =
            ("macos".into(), false, Some("/nix/store/x".into()));
        let groups = |s: &System| -> Vec<String> {
            ways(s, &get("ripgrep"), None, None)
                .into_iter()
                .map(|w| w.group.to_string())
                .collect()
        };
        assert!(groups(&mac).contains(&"in your nix-darwin config, for everyone".to_string()));
        mac.current_system = None;
        let plain = groups(&mac);
        assert!(!plain.iter().any(|g| g.contains("nix-darwin")), "{plain:?}");
        let home = ways(&mac, &get("ripgrep"), None, None);
        let home = &home.last().unwrap().shown.what;
        assert!(!home.contains("nix-darwin"), "{home}");
        // Home Manager in the NixOS config is applied by its rebuild.
        let home = ways(&s, &get("ripgrep"), None, Some("sudo nixos-rebuild switch"));
        let home = &home.last().unwrap().shown.what;
        assert!(home.contains("home-manager switch"), "{home}");
        assert!(
            home.ends_with("NixOS config: sudo nixos-rebuild switch"),
            "{home}"
        );
        // Not the main command: name it.
        assert_eq!(
            all(&s, "postgresql", Some("pg_isready"))[0],
            "nix shell 'nixpkgs#postgresql' --command pg_isready"
        );
        // A library has nothing to run.
        assert!(all(&s, "requests", None)[0].starts_with("nix shell"));
        // Nor has a set of tools none of which is the point of it.
        assert_eq!(
            all(&s, "e2fsprogs", None)[0],
            "nix shell 'nixpkgs#e2fsprogs'"
        );
        // One called like the package is.
        assert_eq!(
            all(&s, "vimpager", None)[0],
            "nix shell 'nixpkgs#vimpager' --command vimpager"
        );
        let free = all(&s, "vscode", None);
        assert_eq!(
            free[0],
            "NIXPKGS_ALLOW_UNFREE=1 nix run --impure 'nixpkgs#vscode'"
        );
        // An older Nix, and one without flakes.
        s.nix_version = Some("2.24.1".into());
        assert_eq!(
            all(&s, "rg", None)[2],
            "nix profile install 'nixpkgs#ripgrep'"
        );
        s.flakes_enabled = false;
        assert_eq!(
            all(&s, "rg", None)[..3],
            [
                "nix-shell -p ripgrep --run rg",
                "nix-shell -p ripgrep",
                "nix-env -iA nixos.ripgrep",
            ]
        );
    }

    #[test]
    fn every_kind_of_root_gets_a_command_and_says_what_nix_cannot() {
        let mut s = sys(true);
        for nixos in [true, false] {
            s.nixos = nixos;
            for c in Category::ALL {
                let sh = category(&s, c, None);
                assert!(sh.command.is_some(), "{c:?}");
                assert!(!sh.what.is_empty(), "{c:?}");
                assert!(sh.differs.is_some(), "{c:?}");
            }
        }
        s.nixos = true;
        assert_eq!(
            category(&s, Category::SystemGenerations, None)
                .command
                .unwrap(),
            "nixos-rebuild list-generations"
        );
        assert!(category(&s, Category::RunningPrograms, None).needs_root);
        let mut mac = sys(true);
        mac.os = "macos".into();
        assert!(!category(&mac, Category::RunningPrograms, None).needs_root);
        assert_eq!(
            category(
                &s,
                Category::ProfileGenerations,
                Some("/homes/u/.local/state/nix/profiles/profile")
            )
            .command
            .unwrap(),
            "nix profile history --profile /homes/u/.local/state/nix/profiles/profile"
        );
    }

    /// A generation of the profile at `dir/name`, as nix-trek finds it.
    fn home() -> crate::roots::Context {
        crate::roots::Context {
            home: Some("/homes/me".into()),
            ..Default::default()
        }
    }

    fn generation(dir: &str, name: &str, n: u32) -> (crate::history::Profile, crate::roots::Root) {
        let ctx = home();
        let link = format!("{dir}/{name}-{n}-link");
        let target = format!("/nix/store/{}-x", "a".repeat(32));
        let root = crate::roots::classify(&link, target, &ctx);
        let p = crate::history::Profile {
            name: crate::report::generation_of(&root.kind).unwrap().0,
            path: format!("{dir}/{name}"),
            generations: vec![],
        };
        (p, root)
    }

    #[test]
    fn home_managers_generations_are_listed_without_a_manifest() {
        let s = sys(true);
        let dir = "/homes/me/.local/state/nix/profiles";
        let (p, root) = generation(dir, "home-manager", 3);
        let c = generations(&s, &p.path, &root.kind).command.unwrap();
        assert_eq!(
            c,
            format!("nix-env --list-generations --profile {dir}/home-manager")
        );
        let (p, root) = generation(dir, "profile", 3);
        let c = generations(&s, &p.path, &root.kind).command.unwrap();
        assert!(c.contains("profile history"), "{c}");
    }

    #[test]
    fn a_profile_of_its_own_can_be_removed_by_hand() {
        let l = crate::fixture::with_a_profile_of_its_own();
        let h = crate::history::history(&l);
        let named = |n: &str| h.iter().find(|p| p.path.ends_with(n)).unwrap();
        let s = remove_profile(&l, named("/bench")).expect("bench can go");
        let at = "/homes/alice/.local/state/nix/profiles";
        // Each link named, never a glob; Nix's own command first.
        assert_eq!(
            s.command.as_deref(),
            Some(
                format!("nix profile wipe-history --profile {at}/bench && rm {at}/bench {at}/bench-2-link")
                    .as_str()
            )
        );
        assert!(
            s.what.contains("~/trek/huge") || s.what.contains("/homes/alice/trek/huge"),
            "{}",
            s.what
        );
        // Never your default profile, nor the system.
        assert!(remove_profile(&l, named("/profile")).is_none());
        assert!(remove_profile(&l, named("/system")).is_none());
        let mut off = crate::fixture::with_a_profile_of_its_own();
        off.system.flakes_enabled = false;
        let c = remove_profile(&off, named("/bench"))
            .unwrap()
            .command
            .unwrap();
        assert!(
            c.starts_with(
                "nix --extra-experimental-features 'nix-command flakes' profile wipe-history"
            ),
            "{c}"
        );
    }

    #[test]
    fn trying_a_generation_says_what_a_restart_starts() {
        let l = crate::fixture::after_boot();
        let h = crate::history::history(&l);
        let p = &h[0];
        let g = p.generations.iter().find(|g| g.number == 1).unwrap();
        let steps = go_to(&l.system, &l.ctx, p, 1, &l.roots[g.root]);
        let what = &steps[0].1.what;
        assert!(what.contains("then generation 3 starts"), "{what}");
    }

    #[test]
    fn only_switching_makes_a_system_the_one_that_starts() {
        let l = crate::fixture::loaded();
        let h = crate::history::history(&l);
        let g = h[0].generations.iter().find(|g| g.number == 1).unwrap();
        let steps = go_to(&l.system, &l.ctx, &h[0], 1, &l.roots[g.root]);
        let what = |label| &steps.iter().find(|(l, _)| *l == label).unwrap().1.what;
        assert!(!what("1").contains("starts with"), "{}", what("1"));
        assert!(
            what("2").contains("the one your machine starts with"),
            "{}",
            what("2")
        );
    }

    #[test]
    fn the_running_programs_command_finds_them_quoted_or_not() {
        use std::io::Write;
        // Nix 2.35 quotes links; older ones don't.
        let said = "\"/proc/1/exe\" -> /nix/store/a\n/proc/2/maps -> /nix/store/b\n\
                    \"{censored}\" -> /nix/store/c\n{lsof} -> /nix/store/e\n\
                    /homes/x/result -> /nix/store/d\n";
        let kept = |os: &str| {
            let mut s = sys(true);
            s.os = os.into();
            let command = category(&s, Category::RunningPrograms, None)
                .command
                .unwrap();
            let (_, grep) = command.split_once(" | ").unwrap();
            let mut sh = std::process::Command::new("sh")
                .args(["-c", grep])
                .stdin(std::process::Stdio::piped())
                .stdout(std::process::Stdio::piped())
                .spawn()
                .unwrap();
            sh.stdin.take().unwrap().write_all(said.as_bytes()).unwrap();
            let out = sh.wait_with_output().unwrap();
            String::from_utf8(out.stdout).unwrap().lines().count()
        };
        assert_eq!(kept("linux"), 4);
        assert_eq!(kept("macos"), 2);
    }

    #[test]
    fn going_back_to_a_profile_without_home_manager_says_so() {
        let s = sys(true);
        let (mut p, root) = generation("/homes/me/.local/state/nix/profiles", "profile", 1);
        let g = |number, current, home_manager| crate::history::Generation {
            number,
            holder: 0,
            root: 0,
            created: None,
            current,
            booted: false,
            running: false,
            starts_next: false,
            same_as: None,
            change: None,
            home_manager,
        };
        p.generations = vec![g(2, true, true), g(1, false, false)];
        let what = |p: &crate::history::Profile| go_to(&s, &home(), p, 1, &root)[0].1.what.clone();
        assert!(what(&p).contains("without Home Manager"), "{}", what(&p));
        p.generations[1].home_manager = true;
        assert!(!what(&p).contains("Home Manager"), "{}", what(&p));
    }

    #[test]
    fn a_profile_of_yours_anywhere_in_your_home_goes_back_without_sudo() {
        let s = sys(true);
        let (p, root) = generation("/homes/me/proj", "my-shell", 1);
        let command = go_to(&s, &home(), &p, 1, &root)[0].1.command.clone();
        assert!(
            command.as_deref().is_some_and(|c| c.starts_with("nix ")),
            "{command:?}"
        );
        let (p, root) = generation("/nix/var/nix/profiles/per-user/bob", "profile", 1);
        let command = go_to(&s, &home(), &p, 1, &root)[0].1.command.clone();
        assert!(
            command.as_deref().is_some_and(|c| c.starts_with("sudo ")),
            "{command:?}"
        );
    }

    #[test]
    fn your_own_channels_can_go_back() {
        let s = sys(true);
        let (p, root) = generation("/homes/me/.local/state/nix/profiles", "channels", 1);
        let steps = go_to(&s, &home(), &p, 1, &root);
        let command = steps[0].1.command.as_deref();
        assert_eq!(command, Some("nix-channel --rollback 1"));
        assert!(!steps[0].1.needs_root);
        let (p, root) = generation("/nix/var/nix/profiles/per-user/root", "channels", 1);
        let mut nixos = s.clone();
        nixos.nixos = true;
        let command = go_to(&nixos, &home(), &p, 1, &root)[0].1.command.clone();
        assert_eq!(command.as_deref(), Some("sudo nix-channel --rollback 1"));
    }

    #[test]
    fn as_root_no_command_starts_with_sudo() {
        use crate::installed::Config;
        let mut l = crate::fixture::loaded();
        l.system.is_root = true;
        l.system.nixos = true;
        let s = &l.system;
        let mut all: Vec<Shown> = vec![category(s, Category::RunningPrograms, None)];
        let mut texts = vec![system_back(s).unwrap()];
        for p in crate::history::history(&l) {
            for g in &p.generations {
                all.extend(
                    go_to(s, &l.ctx, &p, g.number, &l.roots[g.root])
                        .into_iter()
                        .map(|x| x.1),
                );
            }
        }
        let flake = Config::Flake {
            dir: "/nowhere".into(),
            name: "pc".into(),
            exact: true,
        };
        let (plain, flaked) = (
            crate::update::Check::sample(),
            crate::update::Check::sample_flake(),
        );
        for (config, check) in [(&Config::File, &plain), (&flake, &plain), (&flake, &flaked)] {
            for t in &check.targets {
                let steps = update(s, config, Some(&check.have), Some(t), None);
                all.extend(steps.into_iter().map(|x| x.2));
            }
        }
        let mut f = crate::inputs::Flake::default();
        f.dir = "/nowhere".into();
        all.extend(input(s, &f, "nixpkgs").into_iter().map(|x| x.1));
        let mut file = crate::config::File::default();
        file.path = "/nowhere/x.nix".into();
        let set = crate::config::Setting {
            name: "a".into(),
            ..Default::default()
        };
        all.extend(
            setting(s, &Config::File, &file, &set, None)
                .into_iter()
                .map(|x| x.1),
        );
        let pkgs = crate::nixpkgs::Packages::sample();
        let rg = pkgs.get(pkgs.search("ripgrep", 1).0[0].index);
        let mut mac = s.clone();
        (mac.os, mac.nixos) = ("macos".into(), false);
        for w in ways(&mac, &rg, None, None) {
            texts.push(w.shown.what.clone());
            all.push(w.shown);
        }
        assert!(all.len() > 10);
        for sh in &all {
            let c = sh.command.clone().unwrap_or_default();
            assert!(!c.starts_with("sudo ") && !c.contains("&& sudo "), "{c}");
            assert!(!sh.needs_root, "{c}");
            assert!(sh.parts.iter().all(|p| p.part != "sudo"), "{c}");
        }
        for t in texts {
            assert!(!t.contains("sudo"), "{t}");
        }
        let boot = crate::system::Boot {
            path: "/boot".into(),
            free_bytes: 0,
            kernel_bytes: 0,
            unused: vec!["/boot/kernels/a".into()],
            unused_bytes: 1,
        };
        assert_eq!(
            boot.delete_unused(needs_sudo(s)).unwrap(),
            "rm /boot/kernels/a"
        );
    }

    #[test]
    fn on_linux_but_not_nixos_sudo_is_given_the_program_by_where_it_is() {
        // sh is somewhere on PATH, wherever that is.
        let at = crate::roots::program("sh");
        assert!(at.is_absolute());
        let mut s = sys(true);
        assert_eq!(sudo(&s, "sh -c x"), format!("sudo {} -c x", at.display()));
        s.nixos = true;
        assert_eq!(sudo(&s, "sh -c x"), "sudo sh -c x");
        s.nixos = false;
        s.os = "macos".into();
        assert_eq!(sudo(&s, "sh"), "sudo sh");
    }
}
