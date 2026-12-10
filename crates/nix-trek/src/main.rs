//! nix-trek: see what is on your Nix system, why it is there, and what
//! removing it would free.
//!
//! One binary, two faces over the same queries: a full-screen TUI (no
//! arguments) and a CLI (`status`, `roots`, `shared`, `why`, `needs`, `closure`, `impact`) with text and JSON
//! output.

mod cli;
mod settings;
mod style;
mod tui;

use std::collections::HashMap;
use std::io::{IsTerminal, Write};
use std::path::PathBuf;
use std::process::ExitCode;

use trek_core::load::{Loaded, load};
use trek_core::report::{self, Resolved};
use trek_core::roots::Sudo;
use trek_core::store::{LoadOptions, SourceChoice};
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
  nix-trek cleanup              what a cleanup would delete; asks before doing it
  nix-trek roots                every GC root, with what it frees alone
  nix-trek shared               shared space, grouped by the exact roots that share it
  nix-trek why <path|name>      why it is here: the roots that keep it, the shortest route, its users
  nix-trek needs <path|name>    what it needs directly, and what only each dependency brings in
  nix-trek closure <path|name>  everything it needs, at every level (Nix calls this its closure)
  nix-trek impact <path|name>   what keeps something alive, and what removing that frees
  nix-trek config               the effective settings, and where each came from

OPTIONS
  --json            print JSON (schema 1) instead of text
  --build           needs and closure only: what it takes to build it, not to run it
  --no-config       installed only: don't read the config, so it can't say who asked
  --release         preview only: the newest NixOS release, rather than yours
  --older-than <n>d cleanup only: also delete generations made over n days ago
  --yes             cleanup only: don't ask
  --update          find only: get the latest list of nixpkgs first (12 MB)
  --watch           status only: print again whenever the store, roots or profiles change
  --sudo            read GC roots with sudo, to name the running programs Nix hides
  --color <when>    auto, always or never                 [NIX_TREK_COLOR]
  --source <from>   auto, database or nix                  [NIX_TREK_SOURCE]
  --db <path>       Nix's database                          [NIX_TREK_DB]
  --flake <folder>  your NixOS config's flake              [NIX_TREK_FLAKE]
  -h, --help        this help
  -V, --version     the version

Every setting can also come from $XDG_CONFIG_HOME/nix-trek/config.toml (`key = value`).
Precedence: flag, then environment variable, then config file, then default.
Output is coloured on a terminal and plain (tab-separated, raw bytes) when piped.

nix-trek only reads, except for `cleanup` (and `x` in the app), which shows the Nix commands
it will run and asks first. It never writes to the store or its database itself.";

#[derive(Debug, PartialEq)]
enum Cmd {
    Tui,
    Status,
    Installed,
    Cleanup,
    Preview,
    /// What for. Empty: only to update the list.
    Find(String),
    Roots,
    Shared,
    Impact(String),
    Why(String),
    Needs(String),
    Closure(String),
    Config,
    Help,
    Version,
}

struct Args {
    cmd: Cmd,
    json: bool,
    watch: bool,
    build: bool,
    no_config: bool,
    /// Days.
    older_than: Option<u64>,
    yes: bool,
    update: bool,
    release: bool,
    sudo: bool,
    flags: HashMap<&'static str, String>,
}

fn parse_args() -> Result<Args, String> {
    use lexopt::prelude::*;
    let mut p = lexopt::Parser::from_env();
    let mut a = Args {
        cmd: Cmd::Tui,
        json: false,
        watch: false,
        build: false,
        no_config: false,
        older_than: None,
        yes: false,
        update: false,
        release: false,
        sudo: false,
        flags: HashMap::new(),
    };
    let mut positional: Vec<String> = Vec::new();
    while let Some(arg) = p.next().map_err(|e| e.to_string())? {
        match arg {
            Short('h') | Long("help") => a.cmd = Cmd::Help,
            Short('V') | Long("version") => a.cmd = Cmd::Version,
            Long("json") => a.json = true,
            Long("watch") => a.watch = true,
            Long("build") => a.build = true,
            Long("no-config") => a.no_config = true,
            Long("yes") => a.yes = true,
            Long("release") => a.release = true,
            Long("update") => a.update = true,
            Long("older-than") => {
                let v = p.value().and_then(|v| v.string());
                let v = v.map_err(|e| e.to_string())?;
                let days = v.strip_suffix('d').unwrap_or(&v).parse();
                a.older_than = Some(
                    days.map_err(|_| format!("--older-than takes days, like 30d, not `{v}`"))?,
                );
            }
            Long("sudo") => a.sudo = true,
            Long(name) if SETTINGS.iter().any(|s| s.key == name) => {
                let key = SETTINGS.iter().find(|s| s.key == name).unwrap().key;
                let v = p.value().map_err(|e| e.to_string())?;
                a.flags.insert(key, v.string().map_err(|e| e.to_string())?);
            }
            Value(v) => positional.push(v.string().map_err(|e| e.to_string())?),
            _ => return Err(arg.unexpected().to_string()),
        }
    }
    if matches!(a.cmd, Cmd::Help | Cmd::Version) {
        return Ok(a);
    }
    let mut pos = positional.into_iter();
    a.cmd = match pos.next().as_deref() {
        None | Some("tui") => Cmd::Tui,
        Some("status") => Cmd::Status,
        Some("installed") => Cmd::Installed,
        Some("preview") => Cmd::Preview,
        Some("cleanup") => Cmd::Cleanup,
        Some("find") => {
            let words: Vec<String> = pos.by_ref().collect();
            if words.is_empty() && !a.update {
                return Err("find needs something to look for: nix-trek find pg_isready".into());
            }
            Cmd::Find(words.join(" "))
        }
        Some("roots") => Cmd::Roots,
        Some("shared") => Cmd::Shared,
        Some("config") => Cmd::Config,
        Some("help") => Cmd::Help,
        Some(c @ ("impact" | "why" | "needs" | "closure")) => {
            let q = pos.next().ok_or(format!(
                "{c} needs a store path or a name: nix-trek {c} hello"
            ))?;
            match c {
                "impact" => Cmd::Impact(q),
                "why" => Cmd::Why(q),
                "needs" => Cmd::Needs(q),
                _ => Cmd::Closure(q),
            }
        }
        Some(other) => return Err(format!("unknown command `{other}` (try --help)")),
    };
    if let Some(extra) = pos.next() {
        return Err(format!("unexpected argument `{extra}`"));
    }
    if a.watch && a.cmd != Cmd::Status {
        return Err("--watch works with `status` only".into());
    }
    if a.no_config && a.cmd != Cmd::Installed {
        return Err("--no-config works with `installed` only".into());
    }
    if (a.older_than.is_some() || a.yes) && a.cmd != Cmd::Cleanup {
        return Err("--older-than and --yes work with `cleanup` only".into());
    }
    if a.update && !matches!(a.cmd, Cmd::Find(_)) {
        return Err("--update works with `find` only".into());
    }
    if a.release && a.cmd != Cmd::Preview {
        return Err("--release works with `preview` only".into());
    }
    if a.yes && a.json {
        return Err("--json only shows what a cleanup would do; leave out --yes".into());
    }
    if a.build && !matches!(a.cmd, Cmd::Needs(_) | Cmd::Closure(_)) {
        return Err("--build works with `needs` and `closure` only".into());
    }
    Ok(a)
}

fn load_options(s: &Settings) -> LoadOptions {
    LoadOptions {
        source: match s.get("source") {
            "database" => SourceChoice::Database,
            "nix" => SourceChoice::NixCommand,
            _ => SourceChoice::Auto,
        },
        db_path: PathBuf::from(s.get("db")),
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
    println!("{}", s.expect("serialisable"));
}

/// Errors in JSON mode are JSON too.
fn fail(json: bool, kind: &str, message: &str, code: u8) -> ExitCode {
    if json {
        print_json(
            &serde_json::json!({"schema": report::SCHEMA, "error": {"kind": kind, "message": message}}),
            false,
        );
    } else {
        eprintln!("nix-trek: {message}");
    }
    ExitCode::from(code)
}

unsafe extern "C" {
    fn signal(signum: i32, handler: usize) -> usize;
}

fn main() -> ExitCode {
    // Rust ignores SIGPIPE, so printing into a closed pipe (`nix-trek roots
    // | head`) would panic. Restore the default: end quietly, like any
    // Unix tool. SIGPIPE is 13 and SIG_DFL is 0 on Linux and macOS.
    // SAFETY: setting a signal disposition to the default is always sound.
    unsafe {
        signal(13, 0);
    }
    let args = match parse_args() {
        Ok(a) => a,
        Err(e) => {
            // Usage errors are JSON too when --json was asked for.
            let json = std::env::args().any(|a| a == "--json");
            return fail(json, "usage", &e, 2);
        }
    };
    match args.cmd {
        Cmd::Help => {
            println!("{HELP}");
            return ExitCode::SUCCESS;
        }
        Cmd::Version => {
            println!("nix-trek {}", report::VERSION);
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
        _ => stdout_tty && std::env::var_os("NO_COLOR").is_none_or(|v| v.is_empty()),
    };
    let painter = Painter {
        color,
        truecolor: style::truecolor(),
    };
    let plain = !stdout_tty;
    let opts = load_options(&settings);

    match args.cmd {
        Cmd::Config => {
            if args.json {
                let v: Vec<_> = SETTINGS
                    .iter()
                    .map(|s| {
                        let e = settings.entry(s.key);
                        serde_json::json!({"key": s.key, "env": env_name(s.key), "value": e.value, "origin": e.origin.label()})
                    })
                    .collect();
                print_json(
                    &serde_json::json!({"schema": report::SCHEMA, "file": settings.file, "settings": v}),
                    true,
                );
            } else {
                let file = settings::config_file();
                println!(
                    "config file: {}",
                    match (&settings.file, &file) {
                        (Some(f), _) => format!("{} (in use)", f.display()),
                        (None, Some(f)) => format!("{} (not present; that's fine)", f.display()),
                        (None, None) => "none".into(),
                    }
                );
                println!();
                for s in SETTINGS {
                    let e = settings.entry(s.key);
                    println!(
                        "{:<8} {:<28} from {:<12} [{}]",
                        s.key,
                        e.value,
                        e.origin.label(),
                        env_name(s.key)
                    );
                    println!("         {}", s.help);
                }
            }
            ExitCode::SUCCESS
        }
        Cmd::Tui => {
            if let Ok(size) = std::env::var("NIX_TREK_SNAPSHOT") {
                let keys = std::env::var("NIX_TREK_KEYS").unwrap_or_default();
                return match tui::snapshot(opts, &size, &keys, settings.get("flake")) {
                    Ok(text) => {
                        print!("{text}");
                        ExitCode::SUCCESS
                    }
                    Err(e) => fail(false, "snapshot", &e, 1),
                };
            }
            if !stdout_tty || !std::io::stdin().is_terminal() {
                return fail(
                    false,
                    "usage",
                    "the full-screen app needs a terminal; try `nix-trek status` (or --help)",
                    2,
                );
            }
            match tui::run(opts, color, args.sudo, settings.get("flake")) {
                Ok(()) => ExitCode::SUCCESS,
                Err(e) => fail(false, "tui", &e, 1),
            }
        }
        Cmd::Preview => run_preview(&args, &settings, &painter, plain),
        Cmd::Find(ref q) if args.update => match update_list(args.json) {
            Err(e) => fail(args.json, "download", &e, 1),
            Ok(_) if q.is_empty() => ExitCode::SUCCESS,
            Ok(list) => run_find(&args, q, Some(list), &opts, &painter, plain),
        },
        Cmd::Find(ref q) => {
            let list = trek_core::nixpkgs::Packages::load();
            run_find(&args, q, list, &opts, &painter, plain)
        }
        Cmd::Status if args.watch => watch_status(&opts, &painter, plain, args.json, args.sudo),
        cmd => {
            let l = match load(&opts, if args.sudo { Sudo::Ask } else { Sudo::No }) {
                Ok(l) => l,
                Err(e) => return fail(args.json, "load", &e, 1),
            };
            timings(&l);
            let code = if l.roots_error.is_some() { 1 } else { 0 };
            if let Some(e) = &l.roots_error {
                // Without roots everything looks garbage. `status` still prints
                // (store size is right, and its warning says the rest is
                // not); `roots` and `impact` have no honest answer at all.
                let msg = format!(
                    "could not read GC roots, so nothing can be said about what is kept: {e}"
                );
                if !matches!(cmd, Cmd::Status | Cmd::Needs(_) | Cmd::Closure(_)) {
                    return fail(args.json, "roots_unavailable", &msg, 1);
                }
                if !args.json {
                    eprintln!("nix-trek: {msg}");
                }
            }
            match cmd {
                Cmd::Status => {
                    if args.json {
                        print_json(&report::status(&l), true);
                    } else {
                        print!("{}", cli::status(&l, &painter, plain));
                    }
                }
                Cmd::Roots => {
                    if args.json {
                        print_json(&report::roots_doc(&l), true);
                    } else {
                        print!("{}", cli::roots(&l, &painter, plain));
                    }
                }
                Cmd::Cleanup => {
                    let (plan, doc) = report::cleanup_doc(&l, args.older_than);
                    if args.json {
                        print_json(&doc, true);
                        return ExitCode::SUCCESS;
                    }
                    print!("{}", cli::cleanup(&doc, &painter, plain));
                    if plan.is_empty() || !(args.yes || agreed()) {
                        return ExitCode::SUCCESS;
                    }
                    return run_cleanup(&plan);
                }
                Cmd::Installed => {
                    use trek_core::installed;
                    let config = if args.no_config {
                        None
                    } else {
                        installed::find_config(settings.get("flake"), l.system.nixos)
                            .map(|c| installed::read_config(&c))
                    };
                    if let Some(Ok(o)) = &config {
                        installed::remember(o, &l);
                    }
                    let doc = report::installed_doc(&l, config.as_ref());
                    if args.json {
                        print_json(&doc, true);
                    } else {
                        print!("{}", cli::installed(&doc, &painter, plain));
                        if let Some(e) = &doc.config.error {
                            eprintln!(
                                "nix-trek: could not read your config, so this can't say who asked for what: {e}"
                            );
                        }
                    }
                }
                Cmd::Shared => {
                    let sh = trek_core::sharing::sharing(&l.snapshot, &l.analysis);
                    if args.json {
                        print_json(&report::shared_doc(&l, &sh), true);
                    } else {
                        print!("{}", cli::shared(&l, &sh, &painter, plain));
                    }
                }
                Cmd::Impact(ref q) | Cmd::Why(ref q) | Cmd::Needs(ref q) | Cmd::Closure(ref q) => {
                    match report::resolve(&l, q) {
                        Resolved::Found(id) => {
                            let mut e = trek_core::explore::Explorer::new(&l.snapshot);
                            let all = matches!(cmd, Cmd::Closure(_));
                            if args.build {
                                let Some(doc) = report::build_doc(&l, &mut e, id, all) else {
                                    return fail(
                                        args.json,
                                        "no_recipe",
                                        &format!(
                                            "no recipe (.drv) on this machine makes {}",
                                            l.snapshot.full_path(id)
                                        ),
                                        1,
                                    );
                                };
                                if args.json {
                                    print_json(&doc, true);
                                } else {
                                    print!("{}", cli::build(&doc, &painter, plain));
                                }
                                return ExitCode::from(code);
                            }
                            match (&cmd, args.json) {
                                (Cmd::Impact(_), true) => {
                                    print_json(&report::impact_doc(&l, id), true)
                                }
                                (Cmd::Impact(_), false) => {
                                    print!("{}", cli::impact(&l, id, &painter, plain))
                                }
                                (Cmd::Why(_), true) => {
                                    print_json(&report::why_doc(&l, &mut e, id), true)
                                }
                                (Cmd::Why(_), false) => {
                                    print!("{}", cli::why(&l, &mut e, id, &painter, plain))
                                }
                                (_, true) => {
                                    print_json(&report::closure_doc(&l, &mut e, id, all), true)
                                }
                                (_, false) => {
                                    print!("{}", cli::closure(&l, &mut e, id, all, &painter, plain))
                                }
                            }
                        }
                        Resolved::NotFound => {
                            return fail(
                                args.json,
                                "not_found",
                                &format!("no store path matches `{q}`"),
                                1,
                            );
                        }
                        Resolved::Ambiguous(ids) => {
                            let names: Vec<String> = ids
                                .iter()
                                .take(10)
                                .map(|&i| l.snapshot.full_path(i))
                                .collect();
                            let more = if ids.len() > 10 {
                                format!("\n  … and {} more", ids.len() - 10)
                            } else {
                                String::new()
                            };
                            return fail(
                                args.json,
                                "ambiguous",
                                &format!(
                                    "`{q}` matches {} store paths; give the full path:\n  {}{more}",
                                    ids.len(),
                                    names.join("\n  ")
                                ),
                                1,
                            );
                        }
                    }
                }
                _ => unreachable!(),
            }
            ExitCode::from(code)
        }
    }
}

fn run_find(
    args: &Args,
    q: &str,
    list: Option<trek_core::nixpkgs::Packages>,
    opts: &LoadOptions,
    painter: &Painter,
    plain: bool,
) -> ExitCode {
    let l = match load(opts, if args.sudo { Sudo::Ask } else { Sudo::No }) {
        Ok(l) => l,
        Err(e) => return fail(args.json, "load", &e, 1),
    };
    let doc = report::find_doc(&l, list.as_ref(), q);
    if args.json {
        print_json(&doc, true);
    } else {
        print!("{}", cli::find(&doc, painter, plain));
        if plain && list.is_none() {
            eprintln!("nix-trek: only the store was searched; --update gets the list of nixpkgs");
        }
    }
    ExitCode::SUCCESS
}

fn run_preview(args: &Args, settings: &Settings, painter: &Painter, plain: bool) -> ExitCode {
    use trek_core::{installed, update};
    let nixos = std::path::Path::new("/etc/NIXOS").exists();
    let Some(config) = installed::find_config(settings.get("flake"), nixos) else {
        let why = match nixos {
            true => "found no NixOS config: say where with --flake",
            false => "previewing an update works on NixOS only, for now",
        };
        return fail(args.json, "no_config", why, 1);
    };
    let say = |s: &str| {
        if !args.json && std::io::stderr().is_terminal() {
            eprint!("\r\x1b[K{s}");
        }
    };
    say("asking what the latest nixpkgs is…");
    let check = match update::check(&config) {
        Ok(c) => c,
        Err(e) => {
            say("");
            return fail(args.json, "check", &e, 1);
        }
    };
    let target = check.targets.iter().find(|t| t.release == args.release);
    let result = target.map(|t| {
        say("reading your config against it: this can take a minute…");
        update::preview(&config, &check, t)
    });
    say("");
    let previewed = target.map(|t| t.name.clone());
    let preview = match result.transpose() {
        Ok(p) => p,
        Err(e) => return fail(args.json, "preview", &e, 1),
    };
    if previewed.is_none() && (args.release || plain) && !args.json {
        eprintln!(
            "nix-trek: {}",
            match (args.release, check.latest) {
                (true, _) if !check.is_release() => {
                    "what you follow isn't a NixOS release, so there is no newer one"
                }
                (true, _) => "there is no newer release",
                (_, Some(true)) => "you have the latest",
                _ => "there is nothing to preview",
            }
        );
    }
    let doc = report::PreviewDoc {
        schema: report::SCHEMA,
        check,
        previewed,
        preview,
    };
    if args.json {
        print_json(&doc, true);
    } else {
        print!("{}", cli::preview(&doc, painter, plain));
    }
    ExitCode::SUCCESS
}

/// Gets the list of nixpkgs, saying so on stderr.
fn update_list(quiet: bool) -> Result<trek_core::nixpkgs::Packages, String> {
    let nixos = std::path::Path::new("/etc/NIXOS").exists();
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
    }
    r
}

/// Asks on the terminal. Without one there's nobody to ask: no.
fn agreed() -> bool {
    if !std::io::stdin().is_terminal() || !std::io::stdout().is_terminal() {
        return false;
    }
    print!("\nClean up now? [y/N] ");
    let _ = std::io::stdout().flush();
    let mut s = String::new();
    let _ = std::io::stdin().read_line(&mut s);
    matches!(s.trim().to_lowercase().as_str(), "y" | "yes")
}

fn run_cleanup(plan: &trek_core::cleanup::Plan) -> ExitCode {
    use trek_core::format::{bytes, plural};
    let job = trek_core::cleanup::Job::default();
    let tty = std::io::stderr().is_terminal();
    let r = std::thread::scope(|s| {
        let run = s.spawn(|| job.run(plan, Sudo::Ask));
        // sudo may be asking for a password on the last line: leave it be
        // until something has been deleted.
        while tty && !run.is_finished() {
            let p = job.progress();
            if p.paths > 0 {
                eprint!(
                    "\r\x1b[K{} of {} freed, {} of {}",
                    bytes(p.bytes),
                    bytes(plan.bytes),
                    p.paths,
                    plural(plan.paths.len() as u64, "path", "paths")
                );
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        run.join().expect("the cleanup thread panicked")
    });
    if tty {
        eprint!("\r\x1b[K");
    }
    match r {
        Ok(p) => {
            println!(
                "Freed {}: deleted {}.",
                bytes(p.bytes),
                plural(p.paths as u64, "path", "paths")
            );
            ExitCode::SUCCESS
        }
        Err(f) => {
            let step = &plan.steps[f.step];
            eprintln!("nix-trek: it couldn't {}:\n{}", step.what, f.message);
            for s in &plan.steps[..f.step] {
                eprintln!("done before that: {}", s.what);
            }
            if step.kind == trek_core::cleanup::StepKind::BootMenu {
                eprintln!(
                    "Nothing was deleted from the store, so every entry in the boot menu still \
                     works. The next cleanup tries this first. To try it yourself:\n  {}",
                    step.command()
                );
            }
            ExitCode::from(1)
        }
    }
}

/// `status --watch`: one document now, then another after each change.
fn watch_status(opts: &LoadOptions, p: &Painter, plain: bool, json: bool, sudo: bool) -> ExitCode {
    let watcher = Watcher::new(&opts.db_path);
    let mut last = None;
    loop {
        let mut fp = watcher.fingerprint();
        if last.as_ref() != Some(&fp) {
            // Let a burst of writes (a build, a gc) settle before reading.
            if last.is_some() {
                std::thread::sleep(std::time::Duration::from_millis(500));
                fp = watcher.fingerprint();
            }
            match load(opts, if sudo { Sudo::Ask } else { Sudo::No }) {
                Ok(l) => {
                    if json {
                        print_json(&report::status(&l), false);
                    } else {
                        print!("{}", cli::status(&l, p, plain));
                        println!("{}", "─".repeat(40));
                    }
                }
                Err(e) => {
                    let _ = fail(json, "load", &e, 1);
                }
            }
            let _ = std::io::stdout().flush();
            fp.forgive_tidying(watcher.fingerprint());
            last = Some(fp);
        }
        std::thread::sleep(std::time::Duration::from_secs(2));
    }
}
