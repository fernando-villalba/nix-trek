//! nix-trek: see what is on your Nix system, why it is there, and what
//! removing it would free.
//!
//! One binary, two faces over the same queries: a full-screen app (no
//! arguments) and a command line (`HELP` lists the commands), as text or
//! JSON.

mod cli;
mod dot;
mod pager;
mod settings;
mod style;
mod tui;

use std::collections::HashMap;
use std::io::{IsTerminal, Write};
use std::path::PathBuf;
use std::process::ExitCode;

use trek_core::explore::Explorer;
use trek_core::load::{Loaded, load};
use trek_core::report::{self, Resolved};
use trek_core::roots::Sudo;
use trek_core::store::{LoadOptions, SourceChoice};
use trek_core::update::Kind;
use trek_core::watch::Watcher;

use settings::{SETTINGS, Settings, env_name};
use style::Painter;

const HELP: &str = "\
nix-trek: what is on your Nix system, why it is there, and what removing it frees

USAGE
  nix-trek                      open the full-screen app
  nix-trek status               the store at a glance: size, kept, shared, garbage
  nix-trek installed            what is installed, and who asked for it (reads your NixOS config)
  nix-trek find <words>         search your store and all of nixpkgs: by name, command or purpose
  nix-trek preview              what an update would change, without making it (NixOS)
  nix-trek compare [<profile>] <a> [<b>]
                                what differs between two generations (or one and the current);
                                the system's, or a profile's: nix-trek compare profile 3 5;
                                or any two store paths: nix-trek compare ./result firefox
  nix-trek cleanup              what a cleanup would delete; asks before doing it
  nix-trek roots                every GC root, with what it frees alone
  nix-trek together             space several roots keep together, grouped by which
  nix-trek paths                every store path, biggest first, and what keeps it
  nix-trek why <path|name>      why it is here: the roots that keep it, the shortest route, its users
  nix-trek why <a> --depends-on <b>
                                why a needs b: the chain from a to b (nix why-depends a b)
  nix-trek needs <path|name>    what it needs directly, and what only each dependency brings in
  nix-trek closure <path|name>  everything it needs, at every level (Nix calls this its closure)
  nix-trek impact <path|name>   what keeps something alive, and what removing that frees
  nix-trek config               what each file of your NixOS config sets
  nix-trek settings             nix-trek's own settings, and where each came from

OPTIONS
  --json            print JSON (schema 1) instead of text
  --build           needs and closure only: what it takes to build it, not to run it
  --no-config       installed only: don't read the config, so it can't say who asked
  --rebuild         preview only: what your own edits would change, without updating
  --release         preview only: the newest NixOS release, rather than yours
  --no-cost         preview only: skip what it would download and compile, and
                    so everything past your packages it would change (quicker)
  --unstable        preview only: NixOS unstable, rather than yours
  --older-than <n>d cleanup only: also delete older generations made over n days ago,
                    but the one in use then
  --links           cleanup only: also remove the links your builds and dev
                    shells left (the folders and your files stay; with
                    --older-than, only links that old)
  --yes             cleanup only: don't ask
  --all             why, together and needs (--dot) only: every route from the root
                    (or from a, with --depends-on), not only the shortest; with --dot,
                    every group and every root
  --depends-on <b>  why only: why the other path given needs b, rather than why b
                    is here at all (a name b means what that path needs); alone,
                    from every root, as nix-trek why b
  --garbage         paths only: only what nothing keeps (what gc would delete)
  --top <n>         paths, together and needs (--dot) only: the n biggest
  --dot             together and needs only: the answer as a graph, in Graphviz's DOT:
                    nix-trek together --dot | dot -Tsvg > store.svg. Draws the 25
                    biggest groups, and the roots that keep as much alone; the rest
                    are folded into one box each
  --bigger-than <n> together and needs (--dot) only: the groups at least that big
                    (500M, 2G; binary units)
  --no-key          together and needs (--dot) only: leave out the key that says
                    what each shape, colour and border means
  --update          find only: get the latest list of nixpkgs first (12 MB)
  --watch           status only: print again whenever the store, roots or profiles change
  --sudo            read GC roots with sudo, to name the running programs Nix hides (Linux)
  --color <when>    auto, always or never                 [NIX_TREK_COLOR]
  --source <from>   auto, database or nix                  [NIX_TREK_SOURCE]
  --db <path>       Nix's database                          [NIX_TREK_DB]
  --flake <folder>  your NixOS config's flake              [NIX_TREK_FLAKE]
                    (installed, config, preview and the app read it)
  --theme <name>    auto, or one of the themes below      [NIX_TREK_THEME]
                    auto: github-dark or github-light, as the terminal is;
                    for dark: github-dark, classic, colorblind,
                    catppuccin-mocha, tokyo-night, dracula, gruvbox-dark,
                    kanagawa; for light: github-light, classic-light,
                    catppuccin-latte, gruvbox-light;
                    terminal: the terminal's own colours and background
                    (or yours: a file in themes/ beside the config file;
                    no colour at all: --color never)
  --pager <when>    auto or never                         [NIX_TREK_PAGER]
                    (a long answer on a terminal goes through $PAGER, else less)
  -h, --help        this help
  -V, --version     the version

Every setting can also come from $XDG_CONFIG_HOME/nix-trek/config.toml (`key = value`).
Precedence: flag, then environment variable, then config file, then default.
Output is coloured on a terminal and plain when piped: tab-separated, raw bytes, the JSON's names.
On a terminal, an answer taller than it goes through $PAGER, else less (--pager never: printed whole).

nix-trek only reads, except for `cleanup` (and `x` in the app), which shows the Nix commands
it will run and asks first. It never writes to the store or its database itself.";

/// `HELP`, worded for the machine: it is written for NixOS, and elsewhere
/// there's no NixOS config for `installed` to read, and `config` and
/// `--flake` say they're NixOS's alone, as `preview` does.
fn help(m: trek_core::system::Machine) -> String {
    use trek_core::system::Machine;
    match m {
        Machine::NixOs => HELP.to_string(),
        Machine::NixDarwin | Machine::Other => HELP
            .replace(
                ", and who asked for it (reads your NixOS config)",
                ", and who asked for it",
            )
            .replace(
                "what each file of your NixOS config sets",
                "what each file of a NixOS config sets (NixOS)",
            )
            // As wide, so the column after it stays put.
            .replace(
                "your NixOS config's flake     ",
                "a NixOS config's flake (NixOS)",
            ),
    }
}

/// The command a word names, as `HELP` lists it: `shared` is `together`.
fn command_named(word: &str) -> Option<&'static str> {
    match word {
        "shared" => Some("together"),
        w => COMMANDS.iter().find(|c| **c == w).copied(),
    }
}

/// An example of each command, for its own help: two for `why`, one of
/// each question it answers.
const EXAMPLES: [(&str, &str); 16] = [
    ("status", "nix-trek status --watch"),
    ("installed", "nix-trek installed"),
    ("find", "nix-trek find pg_isready"),
    ("preview", "nix-trek preview --rebuild"),
    // Two paths, not generations: it works on any machine.
    ("compare", "nix-trek compare ./result firefox"),
    ("cleanup", "nix-trek cleanup --older-than 30d"),
    ("roots", "nix-trek roots"),
    ("together", "nix-trek together"),
    ("paths", "nix-trek paths --garbage --top 20"),
    ("why", "nix-trek why firefox"),
    ("why", "nix-trek why firefox --depends-on glibc"),
    ("needs", "nix-trek needs firefox"),
    ("closure", "nix-trek closure ./result"),
    ("impact", "nix-trek impact firefox"),
    ("config", "nix-trek config"),
    ("settings", "nix-trek settings"),
];

/// `<command> --help`: its lines of the help, the options only it takes,
/// and an example; the rest is on `--help`. Cut from the whole help, so
/// the two can't say different things.
fn command_help(m: trek_core::system::Machine, cmd: &str) -> String {
    let whole = help(m);
    let lines: Vec<&str> = whole.lines().collect();
    // Its lines: each that names it (`why` has two), and those that go
    // on from each.
    let usage = format!("  nix-trek {cmd}");
    let mut out = vec!["USAGE".to_string()];
    let names_it = |l: &&str| {
        l.strip_prefix(&usage)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with(' '))
    };
    for (at, l) in lines.iter().enumerate().filter(|(_, l)| names_it(l)) {
        out.push(l.to_string());
        let more = lines[at + 1..]
            .iter()
            .take_while(|l| l.starts_with(&" ".repeat(32)));
        out.extend(more.map(|l| l.to_string()));
    }
    // Its options: "why only: …", "needs and closure only: …", and those
    // some commands read ("(installed, config, … read it)").
    let options = lines
        .iter()
        .position(|l| *l == "OPTIONS")
        .unwrap_or(lines.len());
    let names = |who: &str| who.split([' ', ',', '(']).any(|w| w == cmd);
    let mut own = vec![];
    let mut taking = false;
    for (at, l) in lines.iter().enumerate().skip(options) {
        if l.starts_with("  -") {
            let said = l.get(20..).unwrap_or_default();
            let mut read_by = lines[at + 1..]
                .iter()
                .take_while(|l| l.starts_with(&" ".repeat(20)))
                .filter_map(|l| l.trim().strip_suffix(" read it)"));
            taking =
                said.split_once(" only").is_some_and(|(who, _)| names(who)) || read_by.any(names);
        } else if !l.starts_with(&" ".repeat(20)) {
            taking = false;
        }
        if taking {
            own.push(l.to_string());
        }
    }
    if !own.is_empty() {
        out.push(String::new());
        out.push("OPTIONS".into());
        out.extend(own);
    }
    let examples: Vec<&str> = EXAMPLES
        .iter()
        .filter(|(c, _)| *c == cmd)
        .map(|(_, e)| *e)
        .collect();
    if !examples.is_empty() {
        out.push(String::new());
        out.push(match examples.len() {
            1 => "EXAMPLE".into(),
            _ => "EXAMPLES".into(),
        });
        out.extend(examples.iter().map(|e| format!("  {e}")));
    }
    out.push(String::new());
    out.push(
        "nix-trek --help has every command and every option, --json and --color among them.".into(),
    );
    out.join("\n")
}

/// The commands, as `HELP` lists them.
const COMMANDS: [&str; 15] = [
    "status",
    "installed",
    "find",
    "preview",
    "compare",
    "cleanup",
    "roots",
    "together",
    "paths",
    "why",
    "needs",
    "closure",
    "impact",
    "config",
    "settings",
];

/// What to do, with the options that only it has.
#[derive(Debug, PartialEq)]
enum Cmd {
    Tui,
    Status {
        watch: bool,
    },
    /// `config`: read it, to say who asked for what.
    Installed {
        config: bool,
    },
    Find {
        query: String,
        update: bool,
    },
    Preview {
        kind: Kind,
        cost: bool,
    },
    /// `older_than`: days.
    Cleanup {
        older_than: Option<u64>,
        links: bool,
        yes: bool,
    },
    /// Two generations of a profile; by default the system's, and the
    /// one in use.
    Compare {
        profile: Option<String>,
        a: u32,
        b: Option<u32>,
    },
    /// Two store paths, or names of them.
    ComparePaths(String, String),
    Roots,
    /// `dot`: drawn as a graph, cut so.
    Together {
        dot: Option<Drawing>,
    },
    /// Every path, or only the garbage; the `top` biggest.
    Paths {
        garbage: bool,
        top: Option<usize>,
    },
    /// Why `path` is here, from every root; with `from`, why that path
    /// depends on it (`why <from> --depends-on <path>`). `all`: every route.
    Why {
        path: String,
        from: Option<String>,
        all: bool,
    },
    /// What something needs: to run, or to build.
    Needs {
        what: String,
        build: bool,
        dot: Option<Drawing>,
    },
    Closure {
        what: String,
        build: bool,
    },
    Impact(String),
    Config,
    Settings,
    /// The whole help, or one command's (`why --help`, `help why`).
    Help(Option<&'static str>),
    Version,
}

/// `--dot`: which groups to draw, and whether with the key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Drawing {
    cut: trek_core::picture::Cut,
    /// Not `--no-key`.
    key: bool,
}

#[derive(Debug)]
struct Args {
    cmd: Cmd,
    json: bool,
    sudo: bool,
    /// Settings given as flags.
    flags: HashMap<&'static str, String>,
}

/// Switches that go with one command, which says so in `HELP`. `--cost`
/// is what a preview does anyway: still taken, not listed.
const OF_ONE_COMMAND: [&str; 15] = [
    "watch",
    "build",
    "no-config",
    "yes",
    "update",
    "release",
    "unstable",
    "rebuild",
    "cost",
    "no-cost",
    "links",
    "all",
    "garbage",
    "dot",
    "no-key",
];

fn parse_args(mut p: lexopt::Parser) -> Result<Args, String> {
    use lexopt::prelude::*;
    let mut words: Vec<String> = Vec::new();
    let mut switches: Vec<&'static str> = Vec::new();
    let mut older_than = None;
    let mut top = None;
    let mut bigger_than = None;
    let mut depends_on: Option<String> = None;
    let mut flags = HashMap::new();
    let (mut json, mut sudo, mut about) = (false, false, None);
    let text = |v: Result<std::ffi::OsString, lexopt::Error>| {
        v.and_then(|v| v.string()).map_err(|e| e.to_string())
    };
    while let Some(arg) = p.next().map_err(|e| e.to_string())? {
        match arg {
            Short('h') | Long("help") => about = Some(Cmd::Help(None)),
            Short('V') | Long("version") => about = Some(Cmd::Version),
            Long("json") => json = true,
            Long("sudo") => sudo = true,
            Long("older-than") => {
                let v = value(&mut p, "--older-than takes days: --older-than 30d")?;
                let days = v.strip_suffix('d').unwrap_or(&v).parse();
                older_than = Some(
                    days.map_err(|_| format!("--older-than takes days, like 30d, not `{v}`"))?,
                );
            }
            Long("top") => {
                let v = value(&mut p, "--top takes how many: --top 20")?;
                let n = v.parse().ok().filter(|&n: &usize| n > 0);
                top = Some(n.ok_or_else(|| format!("--top takes how many, like 20, not `{v}`"))?);
            }
            Long("depends-on") => {
                let missing = "--depends-on takes what it depends on: nix-trek why systemd --depends-on openssl";
                depends_on = Some(value(&mut p, missing)?);
            }
            Long("bigger-than") => {
                let v = value(&mut p, "--bigger-than takes a size: --bigger-than 500M")?;
                bigger_than = Some(size(&v).ok_or_else(|| {
                    format!("--bigger-than takes a size, like 500M or 2G, not `{v}`")
                })?);
            }
            Long(name) => {
                if let Some(s) = OF_ONE_COMMAND.iter().find(|s| **s == name) {
                    switches.push(s);
                } else if let Some(s) = SETTINGS.iter().find(|s| s.key == name) {
                    flags.insert(s.key, value(&mut p, &takes(s))?);
                } else {
                    let err = Long(name).unexpected().to_string();
                    return Err(match closest(name, &known_options()) {
                        Some(near) => format!("{err}: did you mean `--{near}`?"),
                        None => err,
                    });
                }
            }
            Value(v) => words.push(text(Ok(v))?),
            _ => return Err(arg.unexpected().to_string()),
        }
    }
    let mut args = Args {
        cmd: Cmd::Help(None),
        json,
        sudo,
        flags,
    };
    if let Some(cmd) = about {
        // `why --help`: that command's help; `help --help`, the whole.
        args.cmd = match cmd {
            Cmd::Help(_) => {
                let about = match words.first().map(String::as_str) {
                    Some("help") => words.get(1),
                    _ => words.first(),
                };
                Cmd::Help(about.and_then(|w| command_named(w)))
            }
            other => other,
        };
        return Ok(args);
    }

    let mut words = words.into_iter();
    // No command word opens the app. `tui` isn't one: it's unknown like
    // any other word.
    let name = words.next();
    let valued = |older_than: Option<u64>, top: Option<usize>, bigger: Option<u64>| {
        older_than
            .map(|_| "older-than")
            .or(top.map(|_| "top"))
            .or(bigger.map(|_| "bigger-than"))
    };
    let Some(name) = name else {
        args.cmd = Cmd::Tui;
        return match switches
            .first()
            .copied()
            .or(valued(older_than, top, bigger_than))
            .or(depends_on.as_ref().map(|_| "depends-on"))
        {
            Some(s) => Err(format!("--{s} needs a command to go with (try --help)")),
            None => Ok(args),
        };
    };
    let mut given = |switch: &str| {
        let before = switches.len();
        switches.retain(|s| *s != switch);
        switches.len() < before
    };
    // A blank word names nothing, and would be searched for as nothing.
    let mut what = || {
        words
            .next()
            .filter(|w| !w.trim().is_empty())
            .ok_or_else(|| format!("which one? Give a store path or a name: nix-trek {name} hello"))
    };
    args.cmd = match name.as_str() {
        "status" => Cmd::Status {
            watch: given("watch"),
        },
        "installed" => Cmd::Installed {
            config: !given("no-config"),
        },
        "find" => {
            let query = words.by_ref().collect::<Vec<_>>().join(" ");
            let query = query.trim().to_string();
            let update = given("update");
            if query.is_empty() && !update {
                return Err("find needs something to look for: nix-trek find pg_isready".into());
            }
            Cmd::Find { query, update }
        }
        "preview" => Cmd::Preview {
            // Worked out unless asked not to, as the app does: without it
            // the preview lists only what your config names. `--cost` is
            // still taken, and changes nothing.
            cost: !given("no-cost") | given("cost"),
            kind: match (given("rebuild"), given("release"), given("unstable")) {
                (false, false, false) => Kind::Latest,
                (true, false, false) => Kind::Rebuild,
                (false, true, false) => Kind::Release,
                (false, false, true) => Kind::Unstable,
                _ => return Err("preview one thing: --rebuild, --release or --unstable".into()),
            },
        },
        "cleanup" => {
            let yes = given("yes");
            if yes && json {
                return Err("--json only shows what a cleanup would do; leave out --yes".into());
            }
            Cmd::Cleanup {
                older_than: older_than.take(),
                links: given("links"),
                yes,
            }
        }
        "compare" => {
            let mut all: Vec<String> = words.by_ref().collect();
            let number = |s: &String| s.parse::<u32>().ok();
            // Two of anything else: store paths, or names (a blank word
            // names nothing).
            let named = |s: &String| number(s).is_none() && !s.trim().is_empty();
            let paths = matches!(&all[..], [a, b] if named(a) && named(b));
            let profile =
                (!paths && all.first().is_some_and(|w| number(w).is_none())).then(|| all.remove(0));
            match (
                all.len(),
                all.first().and_then(number),
                all.get(1).map(number),
            ) {
                (1, Some(a), _) => Cmd::Compare {
                    profile,
                    a,
                    b: None,
                },
                (2, Some(a), Some(Some(b))) => Cmd::Compare {
                    profile,
                    a,
                    b: Some(b),
                },
                (2, ..) if paths => Cmd::ComparePaths(all.remove(0), all.remove(0)),
                _ => {
                    return Err(
                        "compare takes one or two generations (nix-trek compare 3 5, or \
                         nix-trek compare profile 3 5 for your own profile), or two store \
                         paths or names (nix-trek compare ./result firefox)"
                            .into(),
                    );
                }
            }
        }
        "roots" => Cmd::Roots,
        // `shared` is an alias, for scripts that use it; `together` is the
        // name because `status` calls something else shared.
        "together" | "shared" => Cmd::Together {
            dot: drawn(&mut given, &mut top, &mut bigger_than, json)?,
        },
        "paths" => Cmd::Paths {
            garbage: given("garbage"),
            top: top.take(),
        },
        // `why A --depends-on B`: why A needs B. B alone is from every
        // root, as `why B` is.
        "why" => {
            let path = depends_on.take();
            if path.as_ref().is_some_and(|p| p.trim().is_empty()) {
                return Err(
                    "--depends-on needs what it depends on: nix-trek why systemd --depends-on openssl"
                        .into(),
                );
            }
            let (path, from) = match path {
                // A blank word names nothing, as `why " "` doesn't.
                Some(p) => match words.next() {
                    Some(w) if w.trim().is_empty() => {
                        return Err(
                            "which one? Give a store path or a name: nix-trek why systemd --depends-on openssl"
                                .into(),
                        );
                    }
                    w => (p, w),
                },
                None => (what()?, None),
            };
            Cmd::Why {
                path,
                from,
                all: given("all"),
            }
        }
        "impact" => Cmd::Impact(what()?),
        "needs" => {
            let what = what()?;
            let build = given("build");
            let dot = drawn(&mut given, &mut top, &mut bigger_than, json)?;
            if build && dot.is_some() {
                return Err("--dot draws what it needs to run; leave out --build".into());
            }
            Cmd::Needs { what, build, dot }
        }
        "closure" => Cmd::Closure {
            what: what()?,
            build: given("build"),
        },
        "config" => Cmd::Config,
        "settings" => Cmd::Settings,
        // `help roots` is roots' help; `help` alone, or about a word
        // that isn't a command, the whole.
        "help" => {
            let about = words.next().and_then(|w| command_named(&w));
            words.by_ref().for_each(drop);
            Cmd::Help(about)
        }
        other => {
            let near = closest(other, &COMMAND_WORDS)
                .map(|w| format!("did you mean `{w}`? It's "))
                .unwrap_or_else(|| "it's ".into());
            return Err(format!(
                "unknown command `{other}`: {near}one of {} (try --help)",
                COMMANDS.join(", ")
            ));
        }
    };
    if let Some(extra) = words.next() {
        return Err(format!("unexpected argument `{extra}`"));
    }
    if depends_on.is_some() {
        return Err(
            "--depends-on goes with why: nix-trek why systemd --depends-on openssl (try --help)"
                .into(),
        );
    }
    let left = switches.first().copied();
    if let Some(s) = left.or(valued(older_than, top, bigger_than)) {
        let cut = matches!(s, "top" | "bigger-than" | "all");
        if matches!(name.as_str(), "together" | "needs") {
            // --dot draws what a path needs to run, so with --build the
            // way out is to leave that out, not to add --dot.
            let graph = cut || s == "no-key";
            if graph && matches!(args.cmd, Cmd::Needs { build: true, .. }) {
                return Err(format!(
                    "--{s} goes with --dot, which draws what it needs to run: leave out --build (try --help)"
                ));
            }
            if cut {
                // `--all` on its own most likely meant every dependency.
                let closure = match (&args.cmd, s) {
                    (Cmd::Needs { what, .. }, "all") => format!(
                        ". For everything it needs, at every level: nix-trek closure {}",
                        trek_core::commands::quote(what)
                    ),
                    _ => String::new(),
                };
                return Err(format!(
                    "--{s} is for the graph: add --dot to draw it (try --help){closure}"
                ));
            }
            if s == "no-key" {
                return Err(
                    "--no-key leaves the key out of the graph: add --dot (try --help)".into(),
                );
            }
        }
        return Err(format!("--{s} doesn't go with `{name}` (try --help)"));
    }
    Ok(args)
}

/// The value after an option, or, when there's none, `missing`: what it
/// takes, with an example, rather than the parser's "missing argument".
fn value(p: &mut lexopt::Parser, missing: &str) -> Result<String, String> {
    match p.value() {
        Err(lexopt::Error::MissingValue { .. }) => Err(missing.to_string()),
        v => v
            .and_then(lexopt::ValueExt::string)
            .map_err(|e| e.to_string()),
    }
}

/// What a setting's flag takes, as its help says: its values, or the
/// word `HELP` gives it, with an example: its default, or for `--flake`,
/// whose default is none, the one nix-trek gives where it asks for one.
fn takes(s: &settings::Setting) -> String {
    let flag = format!("--{}", s.key);
    if !s.values.is_empty() {
        let (last, rest) = s.values.split_last().expect("not empty");
        return format!(
            "{flag} takes {} or {last}: {flag} {}",
            rest.join(", "),
            s.values.get(1).unwrap_or(last)
        );
    }
    // Themes are files, yours too: named as they are, not as help was.
    if s.key == "theme" {
        let all = tui::theme::names(settings::themes_dir().as_deref());
        return format!(
            "{flag} takes one of {}: {flag} github-light",
            all.join(", ")
        );
    }
    let word = HELP
        .lines()
        .find_map(|l| l.trim_start().strip_prefix(&format!("{flag} <")))
        .and_then(|rest| rest.split_once('>'))
        .map_or("a value", |(w, _)| w);
    let example = match s.default {
        "" => settings::NAME_CONFIG
            .iter()
            .find_map(|e| e.strip_prefix(&format!("nix-trek {flag} "))),
        d => Some(d),
    };
    match example {
        Some(e) => format!("{flag} takes a {word}: {flag} {e}"),
        None => format!("{flag} takes a {word} (see --help)"),
    }
}

/// `--dot`, with how it's cut (`--top`, `--bigger-than`, `--all`) and
/// `--no-key`, taken from the options given; those four without `--dot`
/// are left, to be refused.
fn drawn(
    given: &mut impl FnMut(&str) -> bool,
    top: &mut Option<usize>,
    bigger_than: &mut Option<u64>,
    json: bool,
) -> Result<Option<Drawing>, String> {
    if !given("dot") {
        return Ok(None);
    }
    if json {
        return Err("--dot and --json are two ways to print it: pick one".into());
    }
    let all = given("all");
    if all && (top.is_some() || bigger_than.is_some()) {
        return Err("--all draws every group: leave out --top and --bigger-than".into());
    }
    Ok(Some(Drawing {
        cut: trek_core::picture::Cut::from_flags(top.take(), bigger_than.take(), all),
        key: !given("no-key"),
    }))
}

/// A size as people write it: `500M`, `2G`, `1.5GiB`, `800MB`, or bytes.
/// Binary units, as nix-trek prints sizes: `M` is MiB.
fn size(s: &str) -> Option<u64> {
    let s = s.trim();
    let at = s
        .find(|c: char| !(c.is_ascii_digit() || c == '.'))
        .unwrap_or(s.len());
    let (n, unit) = s.split_at(at);
    let n: f64 = n
        .parse()
        .ok()
        .filter(|n: &f64| n.is_finite() && *n >= 0.0)?;
    let unit = unit.trim().to_ascii_lowercase();
    let unit = unit
        .strip_suffix("ib")
        .or_else(|| unit.strip_suffix('b'))
        .unwrap_or(&unit);
    let times: u64 = match unit {
        "" => 1,
        "k" => 1 << 10,
        "m" => 1 << 20,
        "g" => 1 << 30,
        "t" => 1 << 40,
        _ => return None,
    };
    Some((n * times as f64).round() as u64)
}

/// Every word that names a command: `COMMANDS`, then the ones `HELP`
/// doesn't list but `parse_args` takes.
const COMMAND_WORDS: [&str; 17] = [
    "status",
    "installed",
    "find",
    "preview",
    "compare",
    "cleanup",
    "roots",
    "together",
    "paths",
    "why",
    "needs",
    "closure",
    "impact",
    "config",
    "settings",
    "shared",
    "help",
];

/// Every long option `parse_args` takes, without its `--`.
fn known_options() -> Vec<&'static str> {
    let mut all = vec![
        "help",
        "version",
        "json",
        "sudo",
        "older-than",
        "top",
        "bigger-than",
        "depends-on",
    ];
    all.extend(OF_ONE_COMMAND);
    all.extend(SETTINGS.iter().map(|s| s.key));
    all
}

/// The word among `known` that `typed` was most likely meant to be: a
/// letter or two off (a third of its length at most, so a short word
/// isn't matched to anything), else none.
fn closest<'a>(typed: &str, known: &[&'a str]) -> Option<&'a str> {
    let typed = typed.to_lowercase();
    known
        .iter()
        .map(|k| (edits(&typed, k), *k))
        .filter(|(d, k)| *d <= (k.chars().count() / 3).clamp(1, 2))
        .min_by_key(|(d, _)| *d)
        .map(|(_, k)| k)
}

/// How many letters to add, remove, change or swap with the next one to
/// turn `a` into `b` (Damerau-Levenshtein, the restricted kind).
fn edits(a: &str, b: &str) -> usize {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    // d[i][j]: the edits from a's first i letters to b's first j.
    let mut d: Vec<Vec<usize>> = (0..=a.len()).map(|i| vec![i; b.len() + 1]).collect();
    d[0] = (0..=b.len()).collect();
    for i in 1..=a.len() {
        for j in 1..=b.len() {
            let change = usize::from(a[i - 1] != b[j - 1]);
            let mut best = (d[i - 1][j] + 1)
                .min(d[i][j - 1] + 1)
                .min(d[i - 1][j - 1] + change);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                best = best.min(d[i - 2][j - 2] + 1);
            }
            d[i][j] = best;
        }
    }
    d[a.len()][b.len()]
}

/// Until `done`: each Nix command the load has waited two seconds on is
/// said on stderr once, with how long it gets.
fn say_when_waiting(done: &std::sync::atomic::AtomicBool) {
    use std::sync::atomic::Ordering;
    let mut said = std::collections::HashSet::new();
    while !done.load(Ordering::Relaxed) {
        for w in trek_core::children::waiting(std::time::Duration::from_secs(2)) {
            // The same command, its seconds aside.
            let what = w.split(':').next().unwrap_or_default().to_string();
            if said.insert(what) {
                eprintln!("nix-trek: {w}");
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
}

fn load_options(s: &Settings) -> LoadOptions {
    LoadOptions {
        source: match s.get("source") {
            "database" => SourceChoice::Database,
            "nix" => SourceChoice::NixCommand,
            _ => SourceChoice::Auto,
        },
        db_path: trek_core::dirs::expand_home(s.get("db"))
            .unwrap_or_else(|| PathBuf::from(s.get("db"))),
        db_explicit: s.entry("db").origin != settings::Origin::Default,
    }
}

fn timings(l: &Loaded) {
    if std::env::var_os("NIX_TREK_TIMINGS").is_some() {
        let t = &l.timings;
        eprintln!(
            "timings: store {:?} · roots {:?} · settings {:?} · analysis {:?} · total {:?} ({} paths, {} roots)",
            t.store,
            t.roots,
            t.system,
            t.analysis,
            t.total,
            l.snapshot.len(),
            l.roots.len()
        );
    }
}

fn print_json<T: serde::Serialize>(v: &T, pretty: bool) {
    let s = if pretty {
        serde_json::to_string_pretty(v)
    } else {
        serde_json::to_string(v)
    };
    say(&format!("{}\n", s.expect("serialisable")));
}

/// Prints, and gives up quietly if there's nowhere to print to.
fn say(s: &str) {
    let mut out = std::io::stdout();
    if let Err(e) = out.write_all(s.as_bytes()).and_then(|()| out.flush()) {
        eprintln!("nix-trek: couldn't print the answer: {e}");
        std::process::exit(1);
    }
}

/// Errors in JSON mode are JSON too.
fn fail(json: bool, kind: &str, message: &str, code: u8) -> ExitCode {
    fail_with(json, kind, message, serde_json::Map::new(), code)
}

/// `fail`, with more for scripts: `extra`'s fields join `kind` and
/// `message` in the JSON error.
fn fail_with(
    json: bool,
    kind: &str,
    message: &str,
    extra: serde_json::Map<String, serde_json::Value>,
    code: u8,
) -> ExitCode {
    if json {
        let doc = ErrorDoc {
            schema: report::SCHEMA,
            error: ErrorBody {
                kind,
                message,
                extra,
            },
        };
        print_json(&doc, false);
    } else {
        eprintln!("nix-trek: {}", as_text(message));
    }
    ExitCode::from(code)
}

/// A message as text, line by line: it can quote what anyone typed or
/// wrote (an argument, a setting, a name), and an escape in that would
/// reach the terminal.
fn as_text(message: &str) -> String {
    let lines: Vec<String> = message
        .split('\n')
        .map(trek_core::roots::printable)
        .collect();
    lines.join("\n")
}

/// An error as JSON: `schema` first, as in every document.
#[derive(serde::Serialize)]
struct ErrorDoc<'a> {
    schema: u32,
    error: ErrorBody<'a>,
}

#[derive(serde::Serialize)]
struct ErrorBody<'a> {
    kind: &'a str,
    message: &'a str,
    #[serde(flatten)]
    extra: serde_json::Map<String, serde_json::Value>,
}

/// How to answer: what every command needs to know.
struct Run {
    json: bool,
    sudo: bool,
    settings: Settings,
    painter: Painter,
    /// Piped: plain text, for other programs.
    plain: bool,
    /// Text for a terminal, which a long answer may be paged on.
    page: bool,
    opts: LoadOptions,
}

impl Run {
    /// A document as JSON, or as text: paged when it's long.
    fn print<T: serde::Serialize>(&self, doc: &T, text: impl FnOnce() -> String) {
        if self.json {
            print_json(doc, true);
        } else {
            self.say_long(&text());
        }
    }

    /// `print`, never paged: for what goes on to ask a question.
    fn print_whole<T: serde::Serialize>(&self, doc: &T, text: impl FnOnce() -> String) {
        if self.json {
            print_json(doc, true);
        } else {
            say(&text());
        }
    }

    /// Text that may be long: through a pager when it's taller than the
    /// terminal (`pager`), else printed.
    fn say_long(&self, text: &str) {
        if !(self.page && pager::page(text)) {
            say(text);
        }
    }

    /// Exit code 2 for a usage error, 1 for any other (docs/json.md).
    fn fail(&self, kind: &str, message: &str) -> ExitCode {
        let code = if kind == "usage" { 2 } else { 1 };
        fail(self.json, kind, message, code)
    }

    /// What it's doing, while it takes a while: one line on a terminal's
    /// stderr, written over by the next. `""` clears it.
    fn progress(&self, s: &str) {
        if !self.json && std::io::stderr().is_terminal() {
            eprint!("\r\x1b[K{s}");
        }
    }

    fn load(&self) -> Result<Loaded, ExitCode> {
        self.try_load().map_err(|e| self.fail("load", &e))
    }

    /// `load`, for a command that has something to say without it.
    fn try_load(&self) -> Result<Loaded, String> {
        let sudo = if self.sudo { Sudo::Ask } else { Sudo::No };
        let done = std::sync::atomic::AtomicBool::new(false);
        let l = std::thread::scope(|s| {
            // Nix slow to answer (a stuck daemon): say so on a terminal,
            // once, rather than sit silent until it gives up.
            if std::io::stderr().is_terminal() {
                s.spawn(|| say_when_waiting(&done));
            }
            let l = load(&self.opts, sudo);
            done.store(true, std::sync::atomic::Ordering::Relaxed);
            l
        })?;
        timings(&l);
        Ok(l)
    }

    /// `load`, for what has no honest answer without the roots: everything
    /// would look like garbage.
    fn load_with_roots(&self) -> Result<Loaded, ExitCode> {
        let l = self.load()?;
        match &l.roots_error {
            Some(e) => Err(self.fail("roots_unavailable", &no_roots(e))),
            None => Ok(l),
        }
    }

    /// `load`, for what is still partly true without them; and the exit
    /// code. Why it's partial goes to stderr, JSON or not: it can't spoil
    /// the document on stdout.
    fn load_anyway(&self) -> Result<(Loaded, ExitCode), ExitCode> {
        let l = self.load()?;
        let Some(e) = &l.roots_error else {
            return Ok((l, ExitCode::SUCCESS));
        };
        eprintln!("nix-trek: {}", no_roots(e));
        Ok((l, ExitCode::from(1)))
    }
}

/// Whether a long text answer may go through a pager: only on a terminal,
/// not as JSON (for programs, even there), unless `pager` says never.
fn pages(stdout_tty: bool, json: bool, pager: &str) -> bool {
    stdout_tty && !json && pager != "never"
}

/// Whether `--json` was asked for, so that a usage error is JSON too:
/// as an option, not a word after `--` (`nix-trek why -- --json`).
fn asked_for_json(args: impl IntoIterator<Item = std::ffi::OsString>) -> bool {
    args.into_iter()
        .skip(1)
        .take_while(|a| a != "--")
        .any(|a| a == "--json")
}

fn no_roots(e: &str) -> String {
    format!("could not read GC roots, so nothing can be said about what is kept: {e}")
}

fn main() -> ExitCode {
    let args = match parse_args(lexopt::Parser::from_env()) {
        Ok(a) => a,
        Err(e) => {
            return fail(asked_for_json(std::env::args_os()), "usage", &e, 2);
        }
    };
    if args.cmd != Cmd::Tui {
        // Rust ignores SIGPIPE, so printing into a closed pipe (`nix-trek
        // roots | head`) would panic. Restore the default: end quietly, like
        // any Unix tool.
        // SAFETY: setting a signal disposition to the default is always
        // sound.
        unsafe {
            libc::signal(libc::SIGPIPE, libc::SIG_DFL);
        }
        trek_core::children::end_on_signals(&CLEANING, &INTERRUPTED);
    }
    // Neither needs a setting, so a bad one mustn't hide them.
    match args.cmd {
        Cmd::Help(about) => {
            let m = trek_core::system::Machine::here();
            let text = format!(
                "{}\n",
                match about {
                    Some(c) => command_help(m, c),
                    None => help(m),
                }
            );
            // Paged as any long answer, unless a setting says not; one
            // that's wrong is said by the next command, not by the help.
            let page = std::io::stdout().is_terminal()
                && Settings::resolve(&args.flags).is_ok_and(|s| s.get("pager") != "never");
            if !(page && pager::page(&text)) {
                say(&text);
            }
            return ExitCode::SUCCESS;
        }
        Cmd::Version => {
            say(&version(args.json));
            return ExitCode::SUCCESS;
        }
        _ => {}
    }
    let settings = match Settings::resolve(&args.flags) {
        Ok(s) => s,
        Err(e) => return fail(args.json, "usage", &e, 2),
    };
    let stdout_tty = std::io::stdout().is_terminal();
    let color = match settings.get("color") {
        "always" => true,
        "never" => false,
        _ => {
            stdout_tty
                && std::env::var_os("NO_COLOR").is_none_or(|v| v.is_empty())
                && std::env::var_os("TERM").is_none_or(|t| t != "dumb")
        }
    };
    // The colours, for every face. The terminal is asked (its background,
    // and whether it draws true colour) only when colour is drawn on it:
    // not when piped (`less -R` reads the terminal itself) nor for a
    // snapshot. Without an answer, auto is dark and true colour is
    // COLORTERM's word.
    let ask = color && stdout_tty && std::env::var_os("NIX_TREK_SNAPSHOT").is_none();
    let themes = settings::themes_dir();
    if ask {
        tui::theme::ask_terminal();
    }
    match tui::theme::resolve(settings.get("theme"), themes.as_deref()) {
        Ok(p) => tui::theme::choose(p),
        // A theme is for colours: a command drawing none (--json, piped,
        // --color never) goes on without it, a script never stopped by a
        // theme file gone missing; `settings`, which is for checking them,
        // always says.
        Err(e) if color && !args.json || args.cmd == Cmd::Settings => {
            return fail(args.json, "usage", &e, 2);
        }
        Err(_) => {}
    }
    let run = Run {
        json: args.json,
        sudo: args.sudo,
        painter: Painter {
            color,
            truecolor: style::truecolor(),
        },
        // Asking for colour is asking for what people read: `| less -R`.
        plain: !stdout_tty && settings.get("color") != "always",
        page: pages(stdout_tty, args.json, settings.get("pager")),
        opts: load_options(&settings),
        settings,
    };
    if args.cmd == Cmd::Tui && run.json {
        let why = "--json goes with a command: nix-trek status --json";
        return fail(true, "usage", why, 2);
    }
    let done = match args.cmd {
        Cmd::Help(_) | Cmd::Version => unreachable!("answered before reading the settings"),
        Cmd::Config => Ok(your_config(&run)),
        Cmd::Settings => Ok(show_settings(&run)),
        Cmd::Tui => Ok(open_app(run)),
        Cmd::Status { watch: true } => Ok(watch_status(&run)),
        Cmd::Status { watch: false } => status(&run),
        Cmd::Installed { config } => installed(&run, config),
        Cmd::Find { query, update } => find(&run, &query, update),
        Cmd::Preview { kind, cost } => Ok(preview(&run, kind, cost)),
        Cmd::Compare { profile, a, b } => compare(&run, profile.as_deref(), a, b),
        Cmd::ComparePaths(a, b) => compare_paths(&run, &a, &b),
        Cmd::Cleanup {
            older_than,
            links,
            yes,
        } => cleanup(&run, older_than, links, yes),
        Cmd::Roots => run.load_with_roots().map(|l| {
            run.print(&report::roots_doc(&l), || {
                cli::roots(&l, &run.painter, run.plain)
            });
            ExitCode::SUCCESS
        }),
        Cmd::Together { dot } => run.load_with_roots().map(|l| {
            let sh = trek_core::sharing::sharing(&l.snapshot, &l.analysis);
            if let Some(Drawing { cut, key }) = dot {
                let p = trek_core::picture::together(&l, &sh, cut);
                say(&dot::dot(&p, key));
                return ExitCode::SUCCESS;
            }
            run.print(&report::shared_doc(&l, &sh), || {
                cli::together(&l, &sh, &run.painter, run.plain)
            });
            ExitCode::SUCCESS
        }),
        Cmd::Paths { garbage, top } => run.load_with_roots().map(|l| {
            let doc = report::paths_doc(&l, garbage, top);
            run.print(&doc, || cli::paths(&doc, &run.painter, run.plain));
            ExitCode::SUCCESS
        }),
        Cmd::Why { path, from, all } => why(&run, &path, from.as_deref(), all),
        Cmd::Impact(q) => impact(&run, &q),
        Cmd::Needs {
            what,
            build: false,
            dot: Some(drawing),
        } => needs_dot(&run, &what, drawing),
        Cmd::Needs { what, build, .. } => needs(&run, &what, build, false),
        Cmd::Closure { what, build } => needs(&run, &what, build, true),
    };
    done.unwrap_or_else(|failed| failed)
}

const READING: &str = "reading a NixOS config";

/// Why there's no config to read: on NixOS, where to say it is; elsewhere
/// `doing` can't be done, so --flake is no help.
fn no_config(nixos: bool, doing: &str) -> String {
    match nixos {
        true => format!(
            "{}. Say where yours is: {}, or {} (NIXOS_CONFIG names a configuration.nix)",
            trek_core::installed::no_config(),
            settings::NAME_CONFIG[0],
            settings::NAME_CONFIG[1],
        ),
        false => format!("{doing} works on NixOS only, for now"),
    }
}

/// Why `installed` has no config to read, when that's worth saying: on
/// NixOS, it wasn't found (and where to say it is); elsewhere, only when a
/// flake was named, as it can't be read here.
fn not_found_config(nixos: bool, flake: &str) -> Option<String> {
    (nixos || !flake.is_empty()).then(|| no_config(nixos, READING))
}

fn your_config(run: &Run) -> ExitCode {
    let nixos = trek_core::system::is_nixos();
    let Some(config) = trek_core::installed::find_config(run.settings.get("flake"), nixos) else {
        return run.fail("no_config", &no_config(nixos, READING));
    };
    // From flake.lock alone: there even when Nix can't read the config.
    let flake = trek_core::inputs::Flake::read(&config);
    run.progress("reading your config: this can take a few seconds…");
    let read = trek_core::config::read_config(&config);
    run.progress("");
    match read {
        Ok(yours) => {
            let doc = report::ConfigDoc {
                schema: report::SCHEMA,
                nix_trek_version: report::VERSION,
                generated_at: trek_core::load::now(),
                flake,
                config: yours,
            };
            run.print(&doc, || cli::config(&doc, &run.painter, run.plain));
            if run.plain && !run.json {
                let (problem, missing) = cli::config_notes(&doc.config);
                let cut = cli::config_cut(&doc.config);
                for n in problem.into_iter().chain(missing).chain(cut) {
                    eprintln!("nix-trek: {n}");
                }
            }
            ExitCode::SUCCESS
        }
        Err(e) => {
            let mut extra = serde_json::Map::new();
            if let Some(f) = &flake {
                if run.json {
                    let f = serde_json::to_value(f).unwrap_or_default();
                    extra.insert("flake".into(), f);
                } else if !run.plain {
                    say(&cli::flake(f, &run.painter));
                }
            }
            let e = format!("couldn't read your config: {e}");
            fail_with(run.json, "config", &e, extra, 1)
        }
    }
}

/// `--version --json`: a document's header, and nothing else.
#[derive(serde::Serialize)]
struct VersionDoc {
    schema: u32,
    nix_trek_version: &'static str,
    generated_at: u64,
}

/// What `--version` prints: a line, or with `--json` a document.
fn version(json: bool) -> String {
    match json {
        true => {
            let doc = VersionDoc {
                schema: report::SCHEMA,
                nix_trek_version: report::VERSION,
                generated_at: trek_core::load::now(),
            };
            format!(
                "{}\n",
                serde_json::to_string_pretty(&doc).expect("serialisable")
            )
        }
        false => format!("nix-trek {}\n", report::VERSION),
    }
}

/// `settings --json`: `schema` first, as in every document.
#[derive(serde::Serialize)]
struct SettingsDoc<'a> {
    schema: u32,
    nix_trek_version: &'static str,
    generated_at: u64,
    file: Option<std::borrow::Cow<'a, str>>,
    settings: Vec<SettingDoc<'a>>,
}

#[derive(serde::Serialize)]
struct SettingDoc<'a> {
    key: &'static str,
    env: String,
    value: &'a str,
    origin: &'static str,
}

fn settings_doc(settings: &Settings) -> SettingsDoc<'_> {
    SettingsDoc {
        schema: report::SCHEMA,
        nix_trek_version: report::VERSION,
        generated_at: trek_core::load::now(),
        file: settings.file.as_ref().map(|f| f.to_string_lossy()),
        settings: SETTINGS
            .iter()
            .map(|s| {
                let e = settings.entry(s.key);
                SettingDoc {
                    key: s.key,
                    env: env_name(s.key),
                    value: &e.value,
                    origin: e.origin.label(),
                }
            })
            .collect(),
    }
}

fn show_settings(run: &Run) -> ExitCode {
    let settings = &run.settings;
    if run.json {
        print_json(&settings_doc(settings), true);
        return ExitCode::SUCCESS;
    }
    if run.plain {
        // As the JSON has them: `file`, then a line per setting.
        let file = settings.file.as_ref().map(|f| f.to_string_lossy());
        let mut out = format!("file\t{}\n", file.unwrap_or_default());
        for s in SETTINGS {
            let e = settings.entry(s.key);
            out += &format!(
                "settings\t{}\t{}\t{}\t{}\n",
                s.key,
                env_name(s.key),
                e.value,
                e.origin.label()
            );
        }
        say(&out);
        return ExitCode::SUCCESS;
    }
    let file = settings::config_file();
    let mut out = format!(
        "config file: {}\n\n",
        match (&settings.file, &file) {
            (Some(f), _) => format!("{} (in use)", f.display()),
            (None, Some(f)) => format!("{} (not present; that's fine)", f.display()),
            (None, None) => "none".into(),
        }
    );
    for s in SETTINGS {
        let e = settings.entry(s.key);
        out += &format!(
            "{:<8} {:<28} from {:<12} [{}]\n         {}\n",
            s.key,
            e.value,
            e.origin.label(),
            env_name(s.key),
            s.help
        );
    }
    run.say_long(&out);
    ExitCode::SUCCESS
}

fn open_app(run: Run) -> ExitCode {
    let flake = run.settings.entry("flake");
    let flake = (flake.value.as_str(), flake.origin);
    if let Ok(size) = std::env::var("NIX_TREK_SNAPSHOT") {
        let keys = std::env::var("NIX_TREK_KEYS").unwrap_or_default();
        return match tui::snapshot(run.opts, &size, &keys, flake) {
            Ok(text) => {
                say(&text);
                ExitCode::SUCCESS
            }
            Err(e) => fail(false, "snapshot", &e, 1),
        };
    }
    let term = std::env::var_os("TERM");
    let tty = (
        std::io::stdin().is_terminal(),
        std::io::stdout().is_terminal(),
    );
    if let Some(why) = cant_draw(tty.0, tty.1, term.as_deref()) {
        return fail(false, "usage", why, 2);
    }
    let asked = run.settings.get("color") == "always";
    let color = app_colour(run.painter.color, asked, term.as_deref());
    match tui::run(run.opts, color, run.sudo, flake) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => fail(false, "tui", &e, 1),
    }
}

/// Whether the app draws in colour. The Linux text console has 16
/// colours, and draws a background in only the darker 8 (its bright black
/// is black): the selection and the map's states can't be told apart,
/// even in the `terminal` theme, while without colour the app marks them
/// by fill and reverse. Asking for colour (`asked`) still gets it.
fn app_colour(color: bool, asked: bool, term: Option<&std::ffi::OsStr>) -> bool {
    color && (asked || term.is_none_or(|t| t != "linux"))
}

/// Why the full-screen app can't be drawn, if it can't: keys must come
/// from a terminal and the screen go to one that can move its cursor. Not
/// `Run::plain`, which asking for colour turns off: the app still can't be
/// drawn into a file.
fn cant_draw(stdin: bool, stdout: bool, term: Option<&std::ffi::OsStr>) -> Option<&'static str> {
    if !(stdin && stdout) {
        Some("the full-screen app needs a terminal; try `nix-trek status` (or --help)")
    } else if term.is_some_and(|t| t == "dumb") {
        Some(
            "the full-screen app can't be drawn on this terminal (TERM=dumb); try `nix-trek status` (or --help)",
        )
    } else {
        None
    }
}

fn status(run: &Run) -> Result<ExitCode, ExitCode> {
    let (l, code) = run.load_anyway()?;
    run.print(&report::status(&l), || {
        cli::status(&l, &run.painter, run.plain)
    });
    Ok(code)
}

fn installed(run: &Run, config: bool) -> Result<ExitCode, ExitCode> {
    use trek_core::installed;
    let l = run.load_with_roots()?;
    let flake = run.settings.get("flake");
    let config = match config.then(|| installed::find_config(flake, l.system.nixos)) {
        Some(Some(c)) => {
            run.progress("reading your config, to say who asked for what…");
            let read = installed::read_config(&c);
            run.progress("");
            Some(read)
        }
        Some(None) => not_found_config(l.system.nixos, flake).map(Err),
        None => None,
    };
    if let Some(Ok(o)) = &config {
        installed::remember(o, &l);
    }
    let doc = report::installed_doc(&l, config.as_ref());
    run.print(&doc, || cli::installed(&doc, &run.painter, run.plain));
    if let (Some(e), false) = (&doc.config.error, run.json) {
        eprintln!(
            "nix-trek: could not read your config, so this can't say who asked for what: {e}"
        );
    }
    if let (Some(e), false) = (&doc.config.switches_error, run.json) {
        eprintln!(
            "nix-trek: couldn't tell which of your settings brought packages, so those count as NixOS's: {e}"
        );
    }
    Ok(ExitCode::SUCCESS)
}

fn cleanup(
    run: &Run,
    older_than: Option<u64>,
    links: bool,
    yes: bool,
) -> Result<ExitCode, ExitCode> {
    let l = run.load_with_roots()?;
    if let Some(why) = &l.other_store {
        return Err(run.fail("other_store", &format!("can't clean up: {why}")));
    }
    let (plan, doc) = report::cleanup_doc(&l, older_than, links);
    // Whole, as the question comes after it.
    run.print_whole(&doc, || {
        cli::cleanup(&doc, older_than, links, &run.painter, run.plain)
    });
    let go = go(
        run.json || plan.is_empty(),
        yes,
        std::io::stdin().is_terminal(),
        std::io::stdout().is_terminal(),
    );
    match go {
        Go::Run => {}
        Go::Ask if agreed() => {}
        Go::Ask => {
            say("Nothing was deleted.\n");
            return Ok(ExitCode::SUCCESS);
        }
        Go::NobodyToAsk => {
            eprintln!(
                "nix-trek: nothing was deleted: there was nobody to ask. --yes cleans up without asking."
            );
            return Ok(ExitCode::SUCCESS);
        }
        Go::No => return Ok(ExitCode::SUCCESS),
    }
    Ok(run_cleanup(&plan))
}

/// Whether a cleanup runs.
#[derive(Debug, PartialEq, Eq)]
enum Go {
    Run,
    Ask,
    /// Asked for, but nobody can be asked (a script, cron, a pipe in): it
    /// must say so, or it seems to have worked.
    NobodyToAsk,
    /// Only shown: there's nothing to do, it was JSON, or it's being read
    /// in a pager.
    No,
}

/// Which of those, with stdin and stdout a terminal or not.
fn go(only_shown: bool, yes: bool, stdin: bool, stdout: bool) -> Go {
    match (only_shown, yes, stdin, stdout) {
        (true, ..) => Go::No,
        (_, true, ..) => Go::Run,
        (_, _, true, true) => Go::Ask,
        (_, _, false, _) => Go::NobodyToAsk,
        (_, _, true, false) => Go::No,
    }
}

/// The store path a query means, and how it was found. `again` is the
/// command that would ask about another path, given its name.
fn resolve(
    run: &Run,
    l: &Loaded,
    q: &str,
    again: impl Fn(&str) -> String,
) -> Result<(u32, report::Resolution), ExitCode> {
    resolved(run, l, q, report::resolve(l, q), again)
}

/// `resolve`, from what `report::resolve` or its like found.
fn resolved(
    run: &Run,
    l: &Loaded,
    q: &str,
    found: Resolved,
    again: impl Fn(&str) -> String,
) -> Result<(u32, report::Resolution), ExitCode> {
    match found {
        Resolved::Found {
            path,
            whole,
            others,
        } => {
            // A name that meant a part of a package: say which, and how to
            // ask about the rest of it; and what else the name matches.
            let r = report::Resolution::of(l, q, others.as_deref());
            if !run.json {
                if let Some(whole) = whole {
                    eprintln!("{}", output_note(l, q, path, whole, again));
                }
                if let Some(n) = also_matches(l, q, path, &r, whole) {
                    eprintln!("{n}");
                }
            }
            Ok((path, r))
        }
        Resolved::NotFound => Err(run.fail("not_found", &not_found(q))),
        Resolved::Ambiguous(ids) => {
            let paths: Vec<String> = ids.iter().map(|&i| l.snapshot.full_path(i)).collect();
            let message = ambiguous(q, &paths);
            // Every one, for scripts: the message shows the first ten.
            let extra = serde_json::Map::from_iter([("candidates".into(), paths.into())]);
            Err(fail_with(run.json, "ambiguous", &message, extra, 1))
        }
    }
}

/// What to say when nothing in the store is `q`: a path that isn't there
/// is searched for by its name, without the hash.
fn not_found(q: &str) -> String {
    let quote = trek_core::commands::quote;
    if !q.contains('/') {
        return format!(
            "nothing in your store is called `{q}`. To search by part of a name, and all of nixpkgs: nix-trek find {}",
            quote(q)
        );
    }
    if q.trim_end_matches('/') == trek_core::store::STORE_DIR {
        return format!("`{q}` is the store itself: name a path in it");
    }
    let base = q.trim_end_matches('/').rsplit('/').next().unwrap_or("");
    let (name, what) = match q.starts_with(trek_core::store::STORE_DIR) {
        // Named by its package, not by the file inside it.
        true => (
            trek_core::store::name_of(trek_core::store::base_name_of(q)),
            "isn't in your store (gone, or never here)",
        ),
        false => (base, "isn't in your store, nor a link into it"),
    };
    match name.is_empty() {
        true => format!("`{q}` {what}"),
        false => format!(
            "`{q}` {what}. To look for it by name: nix-trek find {}",
            quote(name)
        ),
    }
}

/// `glibc` meant `glibc-2.40-224-bin`, though `glibc-2.40-224` is here too.
fn output_note(
    l: &Loaded,
    q: &str,
    part: u32,
    whole: u32,
    again: impl Fn(&str) -> String,
) -> String {
    let s = &l.snapshot;
    let name = s.display_name(whole);
    // Asked again by its name only when that name means it, and nothing
    // else: a twin's, or a label nix-trek gave it, wouldn't.
    let ask = match report::resolve(l, name) {
        Resolved::Found { path, .. } if path == whole => name.to_string(),
        _ => s.full_path(whole),
    };
    format!(
        "nix-trek: `{q}` is {}, what's installed by that name; for {}: nix-trek {}",
        s.display_name(part),
        trek_core::store::twin_label(name, s.twin_hash(whole)),
        again(&ask)
    )
}

/// `command`, asking about a path by its name: `why --all curl-8.20.0`.
fn asking(command: &str) -> impl Fn(&str) -> String {
    move |name| format!("{command} {}", trek_core::commands::quote(name))
}

/// A name that matched more than the path it was taken to mean: which it
/// took, and the others (those `output_note` names, and recipes, aside).
fn also_matches(
    l: &Loaded,
    q: &str,
    path: u32,
    r: &report::Resolution,
    whole: Option<u32>,
) -> Option<String> {
    let s = &l.snapshot;
    let whole = whole.map(|w| s.full_path(w));
    // Two of one name are told apart as lists tell them, by their hash.
    let named = |id: u32| trek_core::store::twin_label(s.display_name(id), s.twin_hash(id));
    // Recipes are rarely what's meant: the JSON lists them, this doesn't.
    let rest: Vec<String> = r
        .alternatives
        .iter()
        .filter(|a| Some(&a.path) != whole.as_ref() && !a.path.ends_with(".drv"))
        .map(|a| s.lookup(&a.path).map_or_else(|| a.name.clone(), named))
        .collect();
    if rest.is_empty() {
        return None;
    }
    let shown = rest.len().min(5);
    let more = match rest.len() - shown {
        0 => String::new(),
        n => format!(" and {n} more"),
    };
    Some(format!(
        "nix-trek: `{q}` is taken as {}; it also matches {}{more} (--json lists them; give a full path for another)",
        named(path),
        rest[..shown].join(", ")
    ))
}

/// What to say when `q` names several store paths: the first ten.
fn ambiguous(q: &str, paths: &[String]) -> String {
    let more = match paths.len().saturating_sub(10) {
        0 => String::new(),
        n => format!("\n  … and {n} more"),
    };
    format!(
        "`{q}` matches {} store paths; give the full path:\n  {}{more}",
        paths.len(),
        paths[..paths.len().min(10)].join("\n  ")
    )
}

/// `why <q>`, or with `from`, `why <from> --depends-on <q>`.
fn why(run: &Run, q: &str, from: Option<&str>, all: bool) -> Result<ExitCode, ExitCode> {
    let quote = trek_core::commands::quote;
    let l = run.load_with_roots()?;
    let command = why_command(all);
    // Where it starts first: the name after --depends-on means what that
    // needs. A note to ask again names the other path as it was given.
    let start = match from {
        None => None,
        Some(f) => Some(resolve(run, &l, f, |name| {
            format!("{command} {} --depends-on {}", quote(name), quote(q))
        })?),
    };
    let (id, r) = match (from, &start) {
        (Some(f), Some((a, _))) => {
            let found = report::resolve_needed_by(&l, q, *a);
            resolved(run, &l, q, found, |name| {
                format!("{command} {} --depends-on {}", quote(f), quote(name))
            })?
        }
        _ => resolve(run, &l, q, asking(command))?,
    };
    let mut e = Explorer::new(&l.snapshot);
    // Who asked for it, as far as an earlier read of the config knows:
    // reading it again would take far longer than the rest.
    let origins = trek_core::installed::remembered(&l);
    let places = trek_core::installed::places(&l, origins.as_ref());
    let mut doc = match start {
        None => report::why_doc(&l, &mut e, id, &places),
        Some((a, asked)) => match report::why_from_doc(&l, &mut e, (a, asked), id, &places) {
            Ok(d) => d,
            Err(no) => return Err(run.fail(no.kind(), &no.message(&l, a, id))),
        },
    };
    if all {
        doc = doc.with_all_routes(&l);
    }
    doc.resolution = r;
    doc.nixpkgs = described(l.snapshot.base_name(id));
    run.print(&doc, || cli::why(&doc, &run.painter, run.plain));
    Ok(ExitCode::SUCCESS)
}

fn impact(run: &Run, q: &str) -> Result<ExitCode, ExitCode> {
    let l = run.load_with_roots()?;
    let (id, r) = resolve(run, &l, q, asking("impact"))?;
    let mut doc = report::impact_doc(&l, id);
    doc.resolution = r;
    doc.nixpkgs = described(l.snapshot.base_name(id));
    run.print(&doc, || cli::impact(&l, id, &doc, &run.painter, run.plain));
    Ok(ExitCode::SUCCESS)
}

/// What nixpkgs says the path `base` is, when its list has been
/// downloaded: only that name's lines are kept as the file is read.
fn described(base: &str) -> Option<trek_core::describe::Description> {
    use trek_core::describe::{Descriptions, name_and_version};
    let (name, _) = name_and_version(base)?;
    Descriptions::read(|n| n == name)?.of(base)
}

/// The command `why` answers, as a note to ask again would give it.
fn why_command(all: bool) -> &'static str {
    match all {
        false => "why",
        true => "why --all",
    }
}

/// The command `needs` answers, as a note to ask again would give it.
fn needs_command(build: bool, all: bool) -> &'static str {
    match (all, build) {
        (false, false) => "needs",
        (false, true) => "needs --build",
        (true, false) => "closure",
        (true, true) => "closure --build",
    }
}

/// What something needs, directly or (`all`) at every level.
fn needs(run: &Run, q: &str, build: bool, all: bool) -> Result<ExitCode, ExitCode> {
    // What it needs is in the store's graph: the roots don't come into it.
    let l = run.load()?;
    let (id, r) = resolve(run, &l, q, asking(needs_command(build, all)))?;
    let mut e = Explorer::new(&l.snapshot);
    if build {
        let Some(mut doc) = report::build_doc(&l, &mut e, id, all) else {
            let path = l.snapshot.full_path(id);
            let message = format!("no recipe (.drv) on this machine makes {path}");
            return Err(run.fail("no_recipe", &message));
        };
        doc.resolution = r;
        // One level: with what each input needs to run, the total. All
        // the way down there is no such total: a cache spares most of it.
        let drv = trek_core::build::recipe(&l.snapshot, id);
        if let Some(t) = drv
            .filter(|_| !all)
            .and_then(|d| trek_core::build::takes(&l.snapshot, &mut e, d))
        {
            report::with_takes(&mut doc, &l, t);
        }
        run.print(&doc, || cli::build(&doc, &run.painter, run.plain));
        return Ok(ExitCode::SUCCESS);
    }
    let mut doc = report::closure_doc(&l, &mut e, id, all);
    doc.resolution = r;
    run.print(&doc, || cli::closure(&doc, &run.painter, run.plain));
    Ok(ExitCode::SUCCESS)
}

/// `needs --dot`: the path, its direct dependencies, and what they need
/// together, as a graph.
fn needs_dot(run: &Run, q: &str, d: Drawing) -> Result<ExitCode, ExitCode> {
    let l = run.load()?;
    let (id, _) = resolve(run, &l, q, asking("needs --dot"))?;
    let w = trek_core::sharing::within(&l.snapshot, id);
    let p = trek_core::picture::needs(&l, id, &w, d.cut);
    say(&dot::dot(&p, d.key));
    Ok(ExitCode::SUCCESS)
}

fn find(run: &Run, q: &str, update: bool) -> Result<ExitCode, ExitCode> {
    let mut tried = false;
    let list = match update {
        true => Some(update_list(run.json).map_err(|e| run.fail("download", &e))?),
        false => match trek_core::nixpkgs::Packages::load() {
            Some(l) => Some(l),
            // Searching nixpkgs is what `find` is for: the first time, its
            // list is got (once; a newer one only with --update). Not as
            // root, which keeps no files.
            None if !q.is_empty() && !trek_core::system::is_root() => {
                tried = true;
                if !run.json {
                    eprintln!(
                        "nix-trek: getting the list of nixpkgs to search ({}, once)",
                        trek_core::nixpkgs::DOWNLOAD
                    );
                }
                match update_list(run.json) {
                    Ok(l) => Some(l),
                    Err(e) => {
                        eprintln!(
                            "nix-trek: couldn't get the list of nixpkgs, so only the store was searched: {e}"
                        );
                        None
                    }
                }
            }
            None => None,
        },
    };
    if q.is_empty() {
        // Only `--update`: nothing to search, so the store isn't read.
        if let (true, Some(list)) = (run.json, &list) {
            print_json(&report::list_doc(list), true);
        }
        return Ok(ExitCode::SUCCESS);
    }
    let l = run.load()?;
    let doc = report::find_doc(&l, list.as_ref(), q);
    run.print(&doc, || cli::find(&doc, &run.painter, run.plain));
    if run.plain && !run.json {
        if list.is_none() && !tried {
            eprintln!("nix-trek: only the store was searched; --update gets the list of nixpkgs");
        }
        for n in cli::find_notes(&doc) {
            eprintln!("nix-trek: {n}");
        }
    }
    // Everything is found all the same; only which packages are here isn't
    // known (`here` is null).
    if let Some(e) = &l.roots_error {
        eprintln!(
            "nix-trek: could not read GC roots, so this can't say which packages are here, or what keeps each path: {e}"
        );
    }
    Ok(ExitCode::SUCCESS)
}

fn preview(run: &Run, kind: Kind, cost: bool) -> ExitCode {
    use trek_core::{installed, update};
    let nixos = trek_core::system::is_nixos();
    let Some(config) = installed::find_config(run.settings.get("flake"), nixos) else {
        return run.fail("no_config", &no_config(nixos, "previewing an update"));
    };
    let check = if kind == Kind::Rebuild {
        update::Check::rebuild(&config)
    } else {
        run.progress("asking what the latest nixpkgs is…");
        match update::check(&config) {
            Ok(c) => c,
            Err(e) => {
                run.progress("");
                return run.fail("check", &e);
            }
        }
    };
    // With no flag: the latest of what you follow, which for a flake is
    // every input updated.
    let wanted =
        |t: &&update::Target| t.kind == kind || kind == Kind::Latest && t.kind == Kind::Flake;
    let target = check.targets.iter().find(wanted);
    let result = target.map(|t| {
        // How it's going, on the one line, until it's done.
        let progress = trek_core::progress::Progress::default();
        std::thread::scope(|s| {
            let read = s.spawn(|| update::preview_with(&config, &check, t, &progress));
            while !read.is_finished() {
                let notes = trek_core::progress::notes(Some(&progress), t.kind);
                if let Some(note) = notes.first() {
                    run.progress(note);
                }
                std::thread::sleep(std::time::Duration::from_millis(200));
            }
            read.join().expect("the thread that previews panicked")
        })
    });
    run.progress("");
    let previewed = target.map(|t| t.name.clone());
    let preview = match result.transpose() {
        Ok(p) => p,
        Err(e) => return run.fail("preview", &e),
    };
    // As the app does: what takes nothing isn't worked out, and the preview
    // stands whatever happens to the cost.
    let nothing = preview.as_ref().and_then(|p| p.takes_nothing());
    // The store, read once: for the cost and for which packages are yours.
    let loaded = std::cell::OnceCell::new();
    let here = || loaded.get_or_init(|| run.try_load());
    let mut cost = match (target, &preview) {
        (Some(_), Some(_)) if cost && nothing.is_some() => nothing.map(|why| Err(why.into())),
        (Some(t), Some(p)) if cost => {
            run.progress("working out what it would take…");
            let r = here().as_ref().map_err(Clone::clone).and_then(|here| {
                trek_core::cost::cost(&config, &check, t, p.machine.as_deref(), here, Some(p))
            });
            run.progress("");
            Some(r)
        }
        _ => None,
    };
    // What working out the cost saw makes the preview whole: every path
    // that would change, at any depth.
    let whole = cost.as_ref().and_then(|c| c.as_ref().ok()?.whole.clone());
    let mut preview = whole.or(preview);
    // Which are yours, as the app sorts them: by what the engine knows of
    // each, then by what Installed last read of your config.
    if let Some(p) = &mut preview {
        let mine = here().as_ref().ok().and_then(|l| {
            let origins = installed::remembered(l);
            installed::config_names(&installed::places(l, origins.as_ref()))
        });
        let changes = p.changes.clone();
        update::mark_yours(&changes, &mut p.changes, mine.as_ref());
        if let Some(Ok(c)) = &mut cost {
            update::mark_yours(&changes, &mut c.dependencies, mine.as_ref());
        }
    }
    let doc = report::PreviewDoc::new(check, previewed, preview, cost);
    if !run.json {
        for n in cli::preview_notes(&doc, kind, run.plain) {
            eprintln!("nix-trek: {n}");
        }
    }
    run.print(&doc, || cli::preview(&doc, &run.painter, run.plain));
    if let Some(e) = &doc.cost_error
        && !run.json
    {
        match nothing {
            Some(_) => eprintln!("nix-trek: {e}"),
            None => eprintln!("nix-trek: couldn't work out what it would take: {e}"),
        }
    }
    ExitCode::SUCCESS
}

fn compare(run: &Run, profile: Option<&str>, a: u32, b: Option<u32>) -> Result<ExitCode, ExitCode> {
    compare_generations(run, &run.load_with_roots()?, profile, a, b)
}

fn compare_generations(
    run: &Run,
    l: &Loaded,
    profile: Option<&str>,
    a: u32,
    b: Option<u32>,
) -> Result<ExitCode, ExitCode> {
    use trek_core::compare::{Pair, find_profile};
    let history = trek_core::history::generations(l);
    let Some(p) = find_profile(&history, profile) else {
        let known: Vec<&str> = history.iter().map(|p| p.name.as_str()).collect();
        return Err(run.fail("not_found", &no_profile(&known)));
    };
    let b = match b.or(p.current().map(|g| g.number)) {
        Some(b) => b,
        None => return Err(run.fail("not_found", "say which two: it isn't known which is in use")),
    };
    // Found, but one: what was asked is wrong, as "both are X" is.
    if let Some(e) = trek_core::compare::not_two(p, a, b) {
        return Err(run.fail("usage", &e));
    }
    let Some(pair) = Pair::new(p, a, b) else {
        let all: Vec<String> = p.generations.iter().map(|g| g.number.to_string()).collect();
        let here = |n: u32| p.generations.iter().any(|g| g.number == n);
        let missing: Vec<String> = [a, b]
            .into_iter()
            .filter(|&n| !here(n))
            .map(|n| n.to_string())
            .collect();
        let e = format!(
            "no generation {} in {}: it has {}",
            missing.join(" or "),
            p.name,
            all.join(", ")
        );
        return Err(run.fail("not_found", &e));
    };
    let doc = report::compare_doc(l, &pair);
    let title = cli::generations_title(&doc);
    run.print(&doc, || cli::compare(&doc, &title, &run.painter, run.plain));
    Ok(ExitCode::SUCCESS)
}

/// Why there's nothing to compare: the profile named isn't one of those
/// `known`, or there are none.
fn no_profile(known: &[&str]) -> String {
    match known {
        [] => "no profile has generations here, so there are none to compare".into(),
        _ => format!("no such profile; there is: {}", known.join(", ")),
    }
}

/// `compare <a> <b>`: two store paths, by path or name.
fn compare_paths(run: &Run, a: &str, b: &str) -> Result<ExitCode, ExitCode> {
    compare_loaded(run, &run.load()?, a, b)
}

fn compare_loaded(run: &Run, l: &Loaded, a: &str, b: &str) -> Result<ExitCode, ExitCode> {
    let a_given = a;
    let (a, _) = resolve(run, l, a, compare_again(b, true))?;
    let (b, _) = resolve(run, l, b, compare_again(a_given, false))?;
    if a == b {
        let e = format!("both are {}: name two", l.snapshot.full_path(a));
        return Err(run.fail("usage", &e));
    }
    let doc = report::compare_paths_doc(l, a, b);
    let (old, new) = trek_core::compare::in_order(&l.snapshot, a, b);
    let title = trek_core::compare::title(&l.snapshot, old, new);
    run.print(&doc, || cli::compare(&doc, &title, &run.painter, run.plain));
    Ok(ExitCode::SUCCESS)
}

/// `compare`, asking about a path by its name with `other` as it was
/// given: before it when this one came `first`, else after.
fn compare_again(other: &str, first: bool) -> impl Fn(&str) -> String {
    let other = trek_core::commands::quote(other);
    move |name| {
        let name = trek_core::commands::quote(name);
        match first {
            true => format!("compare {name} {other}"),
            false => format!("compare {other} {name}"),
        }
    }
}

/// Gets the list of nixpkgs, saying so on stderr.
fn update_list(quiet: bool) -> Result<trek_core::nixpkgs::Packages, String> {
    let nixos = trek_core::system::is_nixos();
    let fetch = trek_core::nixpkgs::Fetch::default();
    let tty = !quiet && std::io::stderr().is_terminal();
    let r = std::thread::scope(|s| {
        let run = s.spawn(|| fetch.run(nixos, trek_core::system::is_root()));
        while tty && !run.is_finished() {
            match fetch.progress() {
                k if k < 1.0 => {
                    eprint!("\r\x1b[Kdownloading the list of nixpkgs… {:.0}%", k * 100.0)
                }
                _ => eprint!("\r\x1b[Kunpacking it…"),
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        run.join().expect("the download thread panicked")
    });
    if tty {
        eprint!("\r\x1b[K");
    }
    if let (Ok(l), false) = (&r, quiet) {
        eprintln!(
            "{}: {} packages",
            l.channel,
            trek_core::format::count(l.len() as u64)
        );
        if let Some(note) = &l.note {
            eprintln!("{note}");
        }
    }
    r
}

/// Asks on the terminal.
fn agreed() -> bool {
    say("\nClean up now? [y/N] ");
    let mut s = String::new();
    // Nothing more to read (ctrl-d, a closed input) is a no; the answer
    // then goes on a line of its own.
    if !matches!(std::io::stdin().read_line(&mut s), Ok(n) if n > 0) {
        say("\n");
        return false;
    }
    matches!(s.trim().to_lowercase().as_str(), "y" | "yes")
}

/// A cleanup is under way: being told to end only sets `INTERRUPTED`.
static CLEANING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Ctrl-c was pressed (or nix-trek told to end) during a cleanup.
static INTERRUPTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn run_cleanup(plan: &trek_core::cleanup::Plan) -> ExitCode {
    use std::sync::atomic::Ordering;
    use trek_core::format::{bytes, plural};
    let job = trek_core::cleanup::Job::default();
    let tty = std::io::stderr().is_terminal();
    // Ctrl-c, or being told to end, stops it as the app's esc does: at once
    // while deleting from the store, else once the step under way has ended
    // (it may be writing the boot menu). The steps themselves don't hear it.
    CLEANING.store(true, Ordering::SeqCst);
    // The terminal may have gone (SIGHUP is held too): not worth a panic.
    let line = |s: &str| {
        use std::io::Write;
        let _ = write!(std::io::stderr(), "{s}");
    };
    let r = std::thread::scope(|s| {
        let run = s.spawn(|| job.run(plan, Sudo::Ask));
        while !run.is_finished() {
            if INTERRUPTED.swap(false, Ordering::SeqCst) && !job.stopping() {
                job.stop();
                if tty {
                    line("\r\x1b[Kstopping…\n");
                }
            }
            // sudo may be asking for a password on the last line: leave it
            // be until something has been deleted.
            let p = job.progress();
            if tty && p.paths > 0 && !job.stopping() {
                line(&format!(
                    "\r\x1b[K{} of {} freed, {} of {}",
                    bytes(p.bytes),
                    bytes(plan.bytes),
                    trek_core::format::count(p.paths as u64),
                    plural(plan.paths.len() as u64, "path", "paths")
                ));
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        run.join().expect("the cleanup thread panicked")
    });
    CLEANING.store(false, Ordering::SeqCst);
    // Told to end once the cleanup had stopped looking: end as told now.
    if INTERRUPTED.load(Ordering::SeqCst) && !job.stopping() {
        trek_core::children::end_if_held(&INTERRUPTED);
    }
    if tty {
        line("\r\x1b[K");
    }
    match r {
        Ok(p) => {
            say(&cli::cleanup_done(plan, &p));
            ExitCode::SUCCESS
        }
        Err(f) => {
            eprint!("{}", cli::cleanup_failure(plan, &f, &job.progress()));
            ExitCode::from(1)
        }
    }
}

/// `status --watch`: one document now, then another after each change. A
/// reading that failed, or couldn't read the roots, is tried again by
/// itself (a daemon restarting, a locked database pass), soon and then less
/// often; a retry that fails the same way prints nothing new.
fn watch_status(run: &Run) -> ExitCode {
    use std::time::{Duration, Instant};
    let mut watcher = Watcher::new(&run.opts.db_path);
    let mut last = None;
    // When to try again, and the wait that led there.
    let mut retry: Option<(Instant, Duration)> = None;
    // What went wrong with the last reading printed.
    let mut said: Option<String> = None;
    loop {
        let mut fp = watcher.fingerprint();
        let changed = last.as_ref() != Some(&fp);
        if changed || retry.is_some_and(|(at, _)| at <= Instant::now()) {
            // Let a burst of writes (a build, a gc) settle before reading.
            if changed && last.is_some() {
                std::thread::sleep(Duration::from_millis(500));
                fp = watcher.fingerprint();
            }
            let wrong = match load(&run.opts, if run.sudo { Sudo::Ask } else { Sudo::No }) {
                Ok(l) => {
                    let wrong = l.roots_error.as_ref().map(|e| no_roots(e));
                    if worth_printing(changed, &wrong, &said) {
                        let (out, err) = reading(run, &l);
                        say(&out);
                        if let Some(e) = err {
                            eprintln!("{e}");
                        }
                    }
                    watcher.follow(&l.roots);
                    fp.follow_new(&watcher.fingerprint());
                    wrong
                }
                Err(e) => {
                    if worth_printing(changed, &Some(e.clone()), &said) {
                        let _ = run.fail("load", &e);
                    }
                    Some(e)
                }
            };
            retry = wrong.as_ref().map(|_| {
                let wait = trek_core::watch::retry_after(retry.map(|(_, w)| w));
                (Instant::now() + wait, wait)
            });
            said = wrong;
            // Taken before it read: what changed meanwhile is read again.
            last = Some(fp);
        }
        std::thread::sleep(Duration::from_secs(2));
    }
}

/// One reading of `status --watch`, for stdout; and for stderr, as
/// `status` says it, that the roots couldn't be read: piped, the reading
/// is only the store's size, and nothing else would say why.
fn reading(run: &Run, l: &Loaded) -> (String, Option<String>) {
    let out = match run.json {
        true => format!(
            "{}\n",
            serde_json::to_string(&report::status(l)).expect("serialisable")
        ),
        false => {
            let text = cli::status(l, &run.painter, run.plain);
            format!("{text}{}\n", "─".repeat(40))
        }
    };
    let err = l
        .roots_error
        .as_ref()
        .map(|e| format!("nix-trek: {}", no_roots(e)));
    (out, err)
}

/// Whether `status --watch` prints a reading: after a change always; after
/// a retry only when it went otherwise than the last one printed.
fn worth_printing(changed: bool, wrong: &Option<String>, said: &Option<String>) -> bool {
    changed || wrong != said
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_help_names_the_schema_there_is() {
        assert!(HELP.contains(&format!("(schema {})", report::SCHEMA)));
    }

    /// `why --help` is why's help: its line, the options only it takes,
    /// and an example that works; not the whole page.
    #[test]
    fn each_command_has_its_own_short_help() {
        use trek_core::system::Machine;
        let why = command_help(Machine::NixOs, "why");
        assert!(why.contains("  nix-trek why <path|name>"), "{why}");
        assert!(why.contains("--all"), "{why}");
        assert!(
            !why.contains("--garbage") && !why.contains("nix-trek status"),
            "{why}"
        );
        assert!(why.contains("  nix-trek why firefox"), "{why}");
        // Both its lines, its option and an example of each.
        assert!(why.contains("  nix-trek why <a> --depends-on <b>"), "{why}");
        assert!(why.contains("  --depends-on <b>"), "{why}");
        assert!(
            why.contains("nix-trek why firefox --depends-on glibc"),
            "{why}"
        );
        // needs and closure share --build; compare's lines go on.
        assert!(command_help(Machine::NixOs, "closure").contains("--build"));
        let compare = command_help(Machine::NixOs, "compare");
        assert!(compare.contains("or any two store paths"), "{compare}");
        // cleanup's options run over several lines.
        let cleanup = command_help(Machine::NixOs, "cleanup");
        assert!(cleanup.contains("shells left (the folders"), "{cleanup}");
        assert!(!cleanup.contains("--all"), "{cleanup}");
        // --flake is for those that read a NixOS config, and only those.
        for c in COMMANDS {
            let h = command_help(Machine::NixOs, c);
            let reads = ["installed", "config", "preview"].contains(&c);
            assert_eq!(h.contains("--flake <folder>"), reads, "{c}: {h}");
        }
        assert!(!cleanup.contains("all of them take"), "{cleanup}");
        for c in COMMANDS {
            let h = command_help(Machine::NixOs, c);
            assert!(h.lines().count() < HELP.lines().count() / 2, "{c}: {h}");
            let (_, example) = EXAMPLES.iter().find(|(e, _)| *e == c).expect(c);
            let r = parse(example.strip_prefix("nix-trek ").unwrap());
            assert!(r.is_ok(), "{example}: {r:?}");
        }
        // Every option of one command is in that command's help.
        for s in OF_ONE_COMMAND.iter().filter(|s| **s != "cost") {
            let flag = format!("--{s} ");
            let shown = COMMANDS
                .iter()
                .any(|c| command_help(Machine::NixOs, c).contains(&flag));
            assert!(shown, "--{s} is in no command's help");
        }
    }

    /// Off NixOS, the help doesn't say a NixOS config is read, or that
    /// you have one.
    #[test]
    fn the_help_is_worded_for_the_machine() {
        use trek_core::system::Machine;
        assert_eq!(help(Machine::NixOs), HELP);
        for m in [Machine::NixDarwin, Machine::Other] {
            let h = help(m);
            assert!(!h.contains("your NixOS config sets"), "{h}");
            assert!(!h.contains("(reads your NixOS config)"), "{h}");
            let flake = h.lines().find(|l| l.starts_with("  --flake")).unwrap();
            assert!(
                flake.contains("a NixOS config's flake (NixOS)")
                    && flake.find('[')
                        == HELP
                            .lines()
                            .find(|l| l.starts_with("  --flake"))
                            .unwrap()
                            .find('['),
                "{flake}"
            );
            let installed = h
                .lines()
                .find(|l| l.starts_with("  nix-trek installed"))
                .unwrap();
            assert!(installed.ends_with("who asked for it"), "{installed}");
            assert_eq!(h.lines().count(), HELP.lines().count());
        }
    }

    #[test]
    fn a_side_output_says_how_to_ask_about_its_package() {
        let l = trek_core::fixture::with_a_side_output();
        let Resolved::Found {
            path,
            whole: Some(whole),
            ..
        } = report::resolve(&l, "curl")
        else {
            panic!("curl's package isn't named");
        };
        assert_eq!(
            output_note(&l, "curl", path, whole, asking("why")),
            "nix-trek: `curl` is curl-8.20.0-bin, what's installed by that name; \
             for curl-8.20.0: nix-trek why curl-8.20.0"
        );
        // Asked with `closure --build`, it says to ask that again.
        let note = output_note(&l, "curl", path, whole, asking(needs_command(true, true)));
        assert!(
            note.ends_with("nix-trek closure --build curl-8.20.0"),
            "{note}"
        );
        // And `why --all`, with every route.
        let note = output_note(&l, "curl", path, whole, asking(why_command(true)));
        assert!(note.ends_with("nix-trek why --all curl-8.20.0"), "{note}");
        // `compare` takes two: the other one stays where it was.
        let note = output_note(&l, "curl", path, whole, compare_again("./result", true));
        assert!(
            note.ends_with("nix-trek compare curl-8.20.0 ./result"),
            "{note}"
        );
        let note = output_note(&l, "curl", path, whole, compare_again("my app", false));
        assert!(
            note.ends_with("nix-trek compare 'my app' curl-8.20.0"),
            "{note}"
        );
    }

    #[test]
    fn what_else_a_name_matches_tells_twins_apart() {
        let l = trek_core::fixture::with_a_side_output_and_twins();
        let Resolved::Found {
            path,
            whole,
            others,
        } = report::resolve(&l, "curl")
        else {
            panic!("curl isn't found");
        };
        let r = report::Resolution::of(&l, "curl", others.as_deref());
        let note = also_matches(&l, "curl", path, &r, whole).unwrap();
        assert!(
            note.contains("curl-8.20.0-lib  3333…, curl-8.20.0-lib  4444…"),
            "{note}"
        );
        assert!(note.contains("taken as curl-8.20.0-bin;"), "{note}");
    }

    #[test]
    fn a_side_output_says_how_to_ask_about_a_package_of_two() {
        let l = trek_core::fixture::with_a_side_output_and_twins();
        let Resolved::Found {
            path,
            whole: Some(whole),
            ..
        } = report::resolve(&l, "curl")
        else {
            panic!("curl's package isn't named");
        };
        // `curl-8.20.0` names two paths: asked by it, it would fail.
        let note = output_note(&l, "curl", path, whole, asking("why"));
        let ask = format!("nix-trek why {}", l.snapshot.full_path(whole));
        assert!(note.ends_with(&ask), "{note}");
        assert!(note.contains("for curl-8.20.0  2222…:"), "{note}");
    }

    #[test]
    fn a_usage_error_is_json_only_when_json_was_asked_for() {
        let asked = |line: &str| asked_for_json(line.split_whitespace().map(Into::into));
        assert!(asked("nix-trek roots extra --json"));
        assert!(asked("nix-trek --top x --json paths"));
        assert!(!asked("nix-trek roots extra"));
        // After `--`, it's a word, not an option.
        assert!(!asked("nix-trek status -- --json"));
    }

    #[test]
    fn naming_one_path_twice_is_a_usage_error() {
        let l = trek_core::fixture::loaded();
        let run = Run {
            json: false,
            sudo: false,
            settings: Settings::defaults(),
            painter: Painter {
                color: false,
                truecolor: false,
            },
            plain: true,
            page: false,
            opts: LoadOptions::default(),
        };
        let path = l.snapshot.full_path(0);
        let code = compare_loaded(&run, &l, &path, &path).unwrap_err();
        assert_eq!(code, ExitCode::from(2));
        // One generation twice is too: it was found, so not not_found.
        let history = trek_core::history::generations(&l);
        let p = trek_core::compare::find_profile(&history, None).unwrap();
        let n = p.generations[0].number;
        let code = compare_generations(&run, &l, None, n, Some(n)).unwrap_err();
        assert_eq!(code, ExitCode::from(2));
    }

    #[test]
    fn settings_and_errors_put_schema_first() {
        let doc = serde_json::to_string(&settings_doc(&Settings::defaults())).unwrap();
        assert!(
            doc.starts_with(r#"{"schema":1,"nix_trek_version":""#),
            "{doc}"
        );
        assert!(doc.contains(r#","file":null,"settings":[{"key":"#), "{doc}");
        assert!(
            doc.contains(r#""env":"NIX_TREK_COLOR","value":"auto","origin":"default"}"#),
            "{doc}"
        );
        let mut extra = serde_json::Map::new();
        extra.insert("matches".into(), serde_json::json!(["a", "b"]));
        let error = ErrorDoc {
            schema: report::SCHEMA,
            error: ErrorBody {
                kind: "ambiguous",
                message: "two",
                extra,
            },
        };
        assert_eq!(
            serde_json::to_string(&error).unwrap(),
            r#"{"schema":1,"error":{"kind":"ambiguous","message":"two","matches":["a","b"]}}"#
        );
    }

    #[test]
    fn the_version_is_a_document_with_json() {
        assert_eq!(version(false), format!("nix-trek {}\n", report::VERSION));
        let doc: serde_json::Value = serde_json::from_str(&version(true)).unwrap();
        assert_eq!(doc["schema"], report::SCHEMA);
        assert_eq!(doc["nix_trek_version"], report::VERSION);
        assert!(doc["generated_at"].as_u64().unwrap() > 0);
        assert!(version(true).starts_with("{\n  \"schema\""));
    }

    #[test]
    fn a_cleanup_runs_only_when_agreed_to() {
        const TTY: bool = true;
        const PIPE: bool = false;
        assert_eq!(go(false, false, TTY, TTY), Go::Ask);
        assert_eq!(go(false, true, PIPE, PIPE), Go::Run);
        assert_eq!(go(false, true, TTY, TTY), Go::Run);
        // `echo y | nix-trek cleanup`, cron: nobody to ask, and it says so.
        assert_eq!(go(false, false, PIPE, TTY), Go::NobodyToAsk);
        assert_eq!(go(false, false, PIPE, PIPE), Go::NobodyToAsk);
        // `nix-trek cleanup | less`: a look at it.
        assert_eq!(go(false, false, TTY, PIPE), Go::No);
        // --json, or nothing to do: never, --yes or not.
        assert_eq!(go(true, true, TTY, TTY), Go::No);
        assert_eq!(go(true, false, PIPE, PIPE), Go::No);
    }

    #[test]
    fn not_found_suggests_only_a_search_that_means_something() {
        assert!(not_found("hello").ends_with("nix-trek find hello"));
        let gone = not_found("/nix/store/zapnsdffrbxffy1w9g9k36672hl6qdg7-hello-2.12");
        assert!(gone.ends_with("nix-trek find hello-2.12"), "{gone}");
        // A file inside one is named by the package, not the file.
        let inside = not_found("/nix/store/zapnsdffrbxffy1w9g9k36672hl6qdg7-foo-1.0/bin/x");
        assert!(inside.ends_with("nix-trek find foo-1.0"), "{inside}");
        for store in ["/nix/store", "/nix/store/"] {
            let m = not_found(store);
            assert!(!m.contains("find"), "{m}");
            assert!(m.contains("the store itself"), "{m}");
        }
    }

    #[test]
    fn an_ambiguous_name_shows_ten_and_counts_the_rest() {
        let paths: Vec<String> = (0..12).map(|i| format!("/nix/store/{i}-zlib")).collect();
        let m = ambiguous("zlib", &paths);
        assert!(m.starts_with(
            "`zlib` matches 12 store paths; give the full path:\n  /nix/store/0-zlib\n"
        ));
        assert!(m.contains("/nix/store/9-zlib\n  … and 2 more"), "{m}");
        assert!(!m.contains("10-zlib"));
        assert!(!ambiguous("zlib", &paths[..2]).contains("more"));
    }

    #[test]
    fn a_watch_reading_without_the_roots_says_why_on_stderr() {
        let mut l = trek_core::fixture::loaded();
        let run = |json, plain| Run {
            json,
            sudo: false,
            settings: Settings::resolve(&HashMap::new()).unwrap(),
            painter: Painter {
                color: false,
                truecolor: false,
            },
            plain,
            page: false,
            opts: LoadOptions::default(),
        };
        let (_, err) = reading(&run(false, true), &l);
        assert_eq!(err, None);
        l.roots_error = Some("permission denied".into());
        for (json, plain) in [(false, true), (false, false), (true, true)] {
            let (out, err) = reading(&run(json, plain), &l);
            let err = err.expect("why is said");
            assert!(err.ends_with("what is kept: permission denied"), "{err}");
            assert!(out.ends_with('\n'), "{out}");
        }
        // Piped, the reading is only the store's size.
        let (out, _) = reading(&run(false, true), &l);
        assert!(!out.contains("permission denied"), "{out}");
    }

    #[test]
    fn a_watch_retry_prints_only_what_is_new() {
        let broken = Some("could not read GC roots".to_string());
        // Retried, and it works again: the good reading is printed.
        assert!(worth_printing(false, &None, &broken));
        // Retried, and it fails the same way: nothing new.
        assert!(!worth_printing(false, &broken, &broken));
        // Fails otherwise, or something changed: printed.
        assert!(worth_printing(false, &Some("locked".into()), &broken));
        assert!(worth_printing(true, &broken, &broken));
    }

    #[test]
    fn off_nixos_flake_isnt_offered_as_the_way_out() {
        assert!(no_config(true, READING).contains("--flake"));
        let off = no_config(false, READING);
        assert_eq!(off, "reading a NixOS config works on NixOS only, for now");
    }

    #[test]
    fn installed_says_why_it_cant_say_who_asked() {
        // On NixOS, a config that isn't found is said, with the way out.
        let nixos = not_found_config(true, "").expect("said");
        assert!(nixos.contains("--flake"), "{nixos}");
        // Elsewhere, only a flake that was named.
        assert_eq!(not_found_config(false, ""), None);
        let named = not_found_config(false, "~/nixos").expect("said");
        assert_eq!(named, "reading a NixOS config works on NixOS only, for now");
    }

    #[test]
    fn compare_says_when_there_are_no_profiles_at_all() {
        let none = no_profile(&[]);
        assert!(!none.contains("there is:"), "{none}");
        assert!(none.contains("no profile has generations"), "{none}");
        let two = no_profile(&["system", "your profile"]);
        assert_eq!(two, "no such profile; there is: system, your profile");
    }

    #[test]
    fn the_app_needs_a_terminal_that_can_show_it() {
        let xterm = Some(std::ffi::OsStr::new("xterm-256color"));
        assert_eq!(cant_draw(true, true, xterm), None);
        assert_eq!(cant_draw(true, true, None), None);
        // `nix-trek > out.txt`, colour asked for or not.
        assert!(cant_draw(true, false, xterm).is_some());
        assert!(cant_draw(false, true, xterm).is_some());
        // Emacs's shell, some editors' consoles.
        let dumb = cant_draw(true, true, Some("dumb".as_ref()));
        assert!(dumb.is_some_and(|w| w.contains("TERM=dumb")));
    }

    #[test]
    fn the_linux_console_gets_the_app_without_colour_unless_asked() {
        let linux = Some(std::ffi::OsStr::new("linux"));
        let xterm = Some(std::ffi::OsStr::new("xterm-256color"));
        assert!(!app_colour(true, false, linux));
        assert!(app_colour(true, true, linux));
        assert!(app_colour(true, false, xterm));
        assert!(app_colour(true, false, None));
        assert!(!app_colour(false, false, xterm));
    }

    fn parse(line: &str) -> Result<Args, String> {
        parse_args(lexopt::Parser::from_args(line.split_whitespace()))
    }

    fn cmd(line: &str) -> Cmd {
        parse(line).unwrap().cmd
    }

    /// `--dot` and how it's cut: 25 groups by default, `--top`'s count,
    /// `--bigger-than` alone every group that big, `--all` everything; and
    /// none of the three without `--dot`.
    #[test]
    fn dot_takes_its_cut_and_only_with_together_or_needs() {
        use trek_core::picture::Cut;
        let dot = |line: &str| match cmd(line) {
            Cmd::Together { dot } | Cmd::Needs { dot, .. } => dot,
            other => panic!("{other:?}"),
        };
        let dot = |line: &str| dot(line).map(|d| d.cut);
        let cut = |top, bigger_than| Some(Cut { top, bigger_than });
        assert_eq!(dot("together --dot"), cut(Some(25), 0));
        assert_eq!(dot("together --dot --top 10"), cut(Some(10), 0));
        assert_eq!(
            dot("together --dot --bigger-than 500M"),
            cut(None, 500 << 20)
        );
        assert_eq!(
            dot("together --dot --bigger-than 1G --top 5"),
            cut(Some(5), 1 << 30)
        );
        assert_eq!(dot("together --dot --all"), cut(None, 0));
        assert_eq!(dot("needs hello --dot"), cut(Some(25), 0));
        assert_eq!(dot("needs hello"), None);
        let keyed = |line: &str| match cmd(line) {
            Cmd::Together { dot } | Cmd::Needs { dot, .. } => dot.map(|d| d.key),
            other => panic!("{other:?}"),
        };
        assert_eq!(keyed("together --dot"), Some(true));
        assert_eq!(keyed("together --dot --no-key --top 3"), Some(false));
        assert_eq!(keyed("needs hello --dot --no-key"), Some(false));
        let err = |line: &str| parse(line).unwrap_err();
        assert!(
            err("together --no-key")
                .contains("--no-key leaves the key out of the graph: add --dot")
        );
        assert!(err("status --no-key").contains("--no-key doesn't go with `status`"));
        assert!(err("together --top 5").contains("--top is for the graph: add --dot to draw it"));
        assert!(err("together --all").contains("--all is for the graph: add --dot"));
        assert!(!err("together --all").contains("closure"));
        assert!(err("needs hello --bigger-than 1G").contains("--bigger-than is for the graph"));
        // On needs, --all most likely meant every dependency: say where.
        let said = err("needs hello --all");
        assert!(
            said.contains("--all is for the graph: add --dot to draw it"),
            "{said}"
        );
        assert!(
            said.ends_with("For everything it needs, at every level: nix-trek closure hello"),
            "{said}"
        );
        assert!(err("status --top 5").contains("--top doesn't go with `status`"));
        assert!(err("status --dot").contains("--dot doesn't go with `status`"));
        assert!(err("together --dot --json").contains("pick one"));
        assert!(err("needs hello --dot --build").contains("leave out --build"));
        assert!(err("needs hello --build --top 5").contains("--top goes with --dot"));
        assert!(err("needs hello --build --top 5").contains("leave out --build"));
        assert!(err("needs hello --build --no-key").contains("leave out --build"));
        assert!(err("together --dot --bigger-than lots").contains("takes a size"));
        assert!(err("together --dot --all --top 5").contains("leave out --top"));
        assert!(err("needs x --dot --all --bigger-than 1G").contains("leave out --top"));
        assert!(err("together --dot --biger-than 1G").contains("did you mean `--bigger-than`"));
        // Each command's own help has the options that cut its graph.
        for c in ["together", "needs"] {
            let h = command_help(trek_core::system::Machine::NixOs, c);
            for o in ["--dot", "--top", "--bigger-than", "--all", "--no-key"] {
                assert!(h.contains(o), "{c} --help lacks {o}:\n{h}");
            }
        }
        // `--top` still goes with `paths` alone, and `--all` with `why`.
        assert!(parse("paths --top 3").is_ok() && parse("why hello --all").is_ok());
    }

    #[test]
    fn sizes_read_as_people_write_them() {
        let mib = 1u64 << 20;
        assert_eq!(size("500M"), Some(500 * mib));
        assert_eq!(size("500MB"), Some(500 * mib));
        assert_eq!(size("500 MiB"), Some(500 * mib));
        assert_eq!(size("1.5g"), Some(1536 * mib));
        assert_eq!(size("2T"), Some(2 << 40));
        assert_eq!(size("4096"), Some(4096));
        assert_eq!(size("8k"), Some(8192));
        for bad in ["", "M", "lots", "5X", "-1G", "1.2.3G"] {
            assert_eq!(size(bad), None, "{bad}");
        }
    }

    #[test]
    fn piped_config_says_which_settings_do_nothing() {
        let doc = trek_core::report::ConfigDoc {
            schema: 1,
            nix_trek_version: "0",
            generated_at: 0,
            config: trek_core::config::sample(),
            flake: None,
        };
        let p = Painter {
            color: false,
            truecolor: false,
        };
        let out = cli::config(&doc, &p, true);
        let ssh = out.lines().find(|l| l.contains("services.openssh.enable"));
        let ssh: Vec<&str> = ssh.expect(&out).split('\t').collect();
        assert_eq!(ssh.len(), 5, "{ssh:?}");
        assert!(!ssh[4].is_empty(), "{ssh:?}");
        let dhcp = out.lines().find(|l| l.contains("networking.useDHCP"));
        assert!(dhcp.expect(&out).ends_with('\t'), "{out}");
    }

    #[test]
    fn commands_and_their_options() {
        assert_eq!(cmd(""), Cmd::Tui);
        assert_eq!(cmd("status --watch"), Cmd::Status { watch: true });
        assert_eq!(cmd("--watch status --watch"), Cmd::Status { watch: true });
        assert_eq!(
            cmd("cleanup --older-than 30d --yes"),
            Cmd::Cleanup {
                older_than: Some(30),
                links: false,
                yes: true
            }
        );
        // Deleting has to be asked for.
        assert_eq!(
            cmd("cleanup"),
            Cmd::Cleanup {
                older_than: None,
                links: false,
                yes: false
            }
        );
        assert_eq!(
            cmd("find image viewer"),
            Cmd::Find {
                query: "image viewer".into(),
                update: false
            }
        );
        assert_eq!(
            cmd("installed --no-config"),
            Cmd::Installed { config: false }
        );
        assert_eq!(
            cmd("needs --build hello"),
            Cmd::Needs {
                what: "hello".into(),
                build: true,
                dot: None,
            }
        );
        let compare = |profile: Option<&str>, a, b| Cmd::Compare {
            profile: profile.map(String::from),
            a,
            b,
        };
        assert_eq!(cmd("compare 3"), compare(None, 3, None));
        assert_eq!(cmd("compare 3 5"), compare(None, 3, Some(5)));
        assert_eq!(
            cmd("compare profile 3 5"),
            compare(Some("profile"), 3, Some(5))
        );
        assert_eq!(
            cmd("preview"),
            Cmd::Preview {
                kind: Kind::Latest,
                cost: true
            }
        );
        assert_eq!(
            cmd("preview --cost"),
            Cmd::Preview {
                kind: Kind::Latest,
                cost: true
            }
        );
        assert_eq!(
            cmd("preview --rebuild --no-cost"),
            Cmd::Preview {
                kind: Kind::Rebuild,
                cost: false
            }
        );
        assert_eq!(
            cmd("preview --release"),
            Cmd::Preview {
                kind: Kind::Release,
                cost: true
            }
        );
        assert_eq!(
            cmd("preview --unstable"),
            Cmd::Preview {
                kind: Kind::Unstable,
                cost: true
            }
        );
        assert_eq!(cmd("cleanup --yes --help"), Cmd::Help(Some("cleanup")));
        assert_eq!(cmd("help roots"), Cmd::Help(Some("roots")));
        assert_eq!(cmd("shared --help"), Cmd::Help(Some("together")));
        assert_eq!(cmd("--help"), Cmd::Help(None));
        assert_eq!(cmd("help"), Cmd::Help(None));
        assert_eq!(cmd("help nope"), Cmd::Help(None));
        assert_eq!(cmd("help why --help"), Cmd::Help(Some("why")));
        assert_eq!(cmd("together"), Cmd::Together { dot: None });
        let paths = |a: &str, b: &str| Cmd::ComparePaths(a.into(), b.into());
        assert_eq!(
            cmd("compare ./result firefox"),
            paths("./result", "firefox")
        );
        let bench = Cmd::Compare {
            profile: Some("bench".into()),
            a: 1,
            b: Some(2),
        };
        assert_eq!(cmd("compare bench 1 2"), bench);
        assert!(parse("compare firefox").is_err_and(|e| e.contains("two store paths")));
        assert_eq!(cmd("shared"), Cmd::Together { dot: None });
        let a = parse("roots --json --sudo --color never --flake ~/x#y").unwrap();
        assert!(a.json && a.sudo);
        assert_eq!(a.flags["color"], "never");
        assert_eq!(a.flags["flake"], "~/x#y");
    }

    #[test]
    fn the_commands_are_those_help_lists() {
        let listed: Vec<&str> = HELP
            .lines()
            .filter_map(|l| l.strip_prefix("  nix-trek "))
            .filter(|l| !l.starts_with(' '))
            .filter_map(|l| l.split_whitespace().next())
            .collect();
        // `why` has two lines, one after the other.
        let mut listed = listed;
        listed.dedup();
        assert_eq!(listed, COMMANDS);
        assert_eq!(COMMAND_WORDS[..COMMANDS.len()], COMMANDS);
        for c in COMMAND_WORDS {
            let r = parse(&format!("{c} x"));
            assert!(!r.is_err_and(|e| e.contains("unknown command")), "{c}");
        }
    }

    #[test]
    fn the_help_lists_every_option_and_each_goes_with_a_command() {
        let listed = |flag: &str| {
            HELP.lines()
                .any(|l| l.trim_start().starts_with(&format!("{flag} ")))
        };
        for s in OF_ONE_COMMAND.iter().filter(|s| **s != "cost") {
            assert!(listed(&format!("--{s}")), "--{s} isn't in the help");
            // Taken by one of the commands, else it's refused by all;
            // `--no-key` with `--dot`, which it shapes.
            let taken = COMMANDS.iter().any(|c| {
                ["", " --dot"].iter().any(|with| {
                    parse(&format!("{c} --{s}{with} x")).is_ok()
                        || parse(&format!("{c} --{s}{with}")).is_ok()
                })
            });
            assert!(taken, "no command takes --{s}");
        }
        for s in SETTINGS {
            let line = HELP
                .lines()
                .find(|l| l.trim_start().starts_with(&format!("--{} ", s.key)));
            let line = line.unwrap_or_else(|| panic!("--{} isn't in the help", s.key));
            assert!(line.ends_with(&format!("[{}]", env_name(s.key))), "{line}");
        }
        assert!(HELP.contains(&format!("({})", trek_core::nixpkgs::DOWNLOAD)));
    }

    /// `why A --depends-on B` is about B, from A; B alone is from every
    /// root, as `why B`; either order of the words.
    #[test]
    fn why_depends_on_names_the_dependency_and_where_to_start() {
        let why = |path: &str, from: Option<&str>, all| Cmd::Why {
            path: path.into(),
            from: from.map(String::from),
            all,
        };
        assert_eq!(cmd("why openssl"), why("openssl", None, false));
        assert_eq!(cmd("why --depends-on openssl"), why("openssl", None, false));
        assert_eq!(
            cmd("why systemd --depends-on openssl"),
            why("openssl", Some("systemd"), false)
        );
        assert_eq!(
            cmd("why --depends-on openssl systemd --all"),
            why("openssl", Some("systemd"), true)
        );
        let err = |line: &str| parse(line).unwrap_err();
        assert!(err("why a --depends-on b c").contains("unexpected argument `c`"));
        assert!(err("needs a --depends-on b").contains("--depends-on goes with why"));
        assert!(err("--depends-on b").contains("needs a command"));
        assert!(err("why --depends-on").starts_with("--depends-on takes what it depends on"));
        let blank_a = parse_args(lexopt::Parser::from_args(["why", " ", "--depends-on", "b"]));
        assert!(blank_a.unwrap_err().contains("which one?"));
        let blank = parse_args(lexopt::Parser::from_args(["why", "a", "--depends-on", " "]));
        assert!(blank.unwrap_err().contains("needs what it depends on"));
    }

    /// An option with nothing after it says what it takes, as the help
    /// does, not the parser's "missing argument".
    #[test]
    fn a_missing_value_says_what_goes_there() {
        let err = |line: &str| parse(line).unwrap_err();
        assert_eq!(
            err("paths --color"),
            "--color takes auto, always or never: --color always"
        );
        assert_eq!(
            err("paths --source"),
            "--source takes auto, database or nix: --source database"
        );
        assert_eq!(
            err("paths --db"),
            "--db takes a path: --db /nix/var/nix/db/db.sqlite"
        );
        assert_eq!(
            err("installed --flake"),
            "--flake takes a folder: --flake ~/nixos"
        );
        assert_eq!(err("paths --top"), "--top takes how many: --top 20");
        // Every theme there is (the user's own after, if there are any).
        assert!(
            err("status --theme").starts_with(
                "--theme takes one of auto, classic, classic-light, colorblind, terminal"
            ),
            "{}",
            err("status --theme")
        );
        assert_eq!(
            err("cleanup --older-than"),
            "--older-than takes days: --older-than 30d"
        );
        assert_eq!(
            err("together --dot --bigger-than"),
            "--bigger-than takes a size: --bigger-than 500M"
        );
        // Every setting, whatever it is.
        for s in SETTINGS {
            let said = err(&format!("status --{}", s.key));
            assert!(said.starts_with(&format!("--{} takes ", s.key)), "{said}");
            // Named as the help names it, with an example to copy.
            assert!(
                !said.contains("a value") && !said.contains("see --help"),
                "{said}"
            );
        }
    }

    /// A pager only for text on a terminal, unless told never; and never
    /// for a cleanup's list, which ends in its question.
    #[test]
    fn only_text_on_a_terminal_is_paged() {
        assert!(pages(true, false, "auto"));
        assert!(!pages(false, false, "auto"), "piped");
        assert!(!pages(true, true, "auto"), "JSON");
        assert!(!pages(true, false, "never"));
        let src = include_str!("main.rs");
        let cleanup = &src[src.find("\nfn cleanup(").unwrap()..];
        let cleanup = &cleanup[..cleanup.find("\n}\n").unwrap()];
        assert!(cleanup.contains("run.print_whole(") && !cleanup.contains("run.print("));
        let watch = &src[src.find("\nfn watch_status(").unwrap()..];
        let watch = &watch[..watch.find("\n}\n").unwrap()];
        assert!(!watch.contains("say_long") && !watch.contains("run.print("));
    }

    #[test]
    fn what_makes_no_sense_is_refused() {
        let err = |line: &str| parse(line).unwrap_err();
        for bad in ["compare", "compare profile", "compare 1 2 3", "compare 1 x"] {
            assert!(err(bad).contains("one or two generations"), "{bad}");
            // Its example works on any machine: a Mac has no /run/current-system.
            assert!(!err(bad).contains("/run/"), "{bad}");
        }
        assert!(err("preview --release --unstable").contains("preview one thing"));
        assert!(err("status --yes").contains("--yes doesn't go with `status`"));
        assert!(err("--older-than 3d roots").contains("--older-than doesn't go with"));
        assert!(err("--watch").contains("needs a command"));
        assert!(err("cleanup --json --yes").contains("leave out --yes"));
        assert!(err("cleanup --older-than soon").contains("takes days"));
        assert!(err("why").contains("which one? Give a store path"));
        // Not "needs needs".
        assert!(
            err("needs").ends_with("nix-trek needs hello"),
            "{}",
            err("needs")
        );
        assert!(err("find").contains("something to look for"));
        // Blank words are nothing to look for either.
        let blank = |c: &str| parse_args(lexopt::Parser::from_args([c, " "])).unwrap_err();
        assert!(blank("find").contains("something to look for"));
        assert!(blank("why").contains("which one?"));
        let blank_b = parse_args(lexopt::Parser::from_args(["compare", "git", ""]));
        assert!(blank_b.unwrap_err().contains("one or two generations"));
        assert!(err("roots extra").contains("unexpected argument"));
        assert!(err("frobnicate").contains("unknown command"));
        assert!(err("instaled").contains("one of status, installed, find,"));
        assert!(err("--frobnicate").contains("frobnicate"));
    }

    #[test]
    fn a_slip_of_the_keys_gets_the_word_it_meant() {
        let err = |line: &str| parse(line).unwrap_err();
        assert!(
            err("instaled").starts_with("unknown command `instaled`: did you mean `installed`? It's one of status, installed,"),
            "{}",
            err("instaled")
        );
        assert!(err("statsu").contains("did you mean `status`?"));
        assert!(err("Roots").contains("did you mean `roots`?"));
        assert!(err("clenaup --yes").contains("did you mean `cleanup`?"));
        // Too far from any: the list alone.
        assert_eq!(
            err("frobnicate"),
            format!(
                "unknown command `frobnicate`: it's one of {} (try --help)",
                COMMANDS.join(", ")
            )
        );
        assert!(!err("ab").contains("did you mean"));
        assert!(err("--jsn status").ends_with(": did you mean `--json`?"));
        assert!(err("roots --older-then 3d").contains("did you mean `--older-than`?"));
        assert!(err("status --flak x").contains("did you mean `--flake`?"));
        assert!(!err("--frobnicate").contains("did you mean"));
        assert_eq!(closest("hepl", &COMMAND_WORDS), Some("help"));
        assert_eq!(edits("", "abc"), 3);
        assert_eq!(edits("abc", "acb"), 1);
        assert_eq!(edits("kitten", "sitting"), 3);
    }

    #[test]
    fn no_command_opens_the_app_and_tui_is_not_one() {
        assert_eq!(cmd(""), Cmd::Tui);
        assert_eq!(cmd("--sudo --color never"), Cmd::Tui);
        let tui = parse("tui").unwrap_err();
        assert!(
            tui.starts_with("unknown command `tui`: it's one of"),
            "{tui}"
        );
        assert!(
            parse("--watch")
                .unwrap_err()
                .contains("--watch needs a command")
        );
        assert!(
            parse("--top 3")
                .unwrap_err()
                .contains("--top needs a command")
        );
    }
}
