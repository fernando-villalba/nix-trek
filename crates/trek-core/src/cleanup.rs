//! Cleaning up: which generations may go, what that frees, the commands
//! that do it, and running them.
//!
//! nix-trek deletes nothing itself. Every step is a command of Nix's (or
//! NixOS's own, for the boot menu), shown before it runs. They run in an
//! order that is safe to stop at any point: generations first, then the
//! boot menu, and only then the store. If the menu can't be refreshed the
//! store isn't touched, so what the menu still lists still boots.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::{BufRead, BufReader, Read};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use serde::Serialize;

use crate::graph::Marks;
use crate::history::Profile;
use crate::load::{Loaded, now};
use crate::roots::{Context, Root, RootKind, Sudo, printable};

/// Why a generation is never offered for deletion.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kept {
    /// Its profile points at it.
    InUse,
    /// It's the system running now, though the profile has moved on.
    Running,
    /// It's the system this machine booted.
    Booted,
}

impl Kept {
    /// One word for it.
    pub fn why(self) -> &'static str {
        match self {
            Kept::InUse => "current",
            Kept::Running => "running",
            Kept::Booted => "booted",
        }
    }
}

/// A generation on the cleanup page.
#[derive(Debug, Clone)]
pub struct Choice {
    /// Where it is in the history.
    pub profile: usize,
    pub index: usize,
    /// Its link, which names it for good: `/nix/…/system-3-link`.
    pub link: String,
    pub number: u32,
    pub created: Option<u64>,
    /// Older than the one in use. A newer one is there because you went
    /// back; it is only ticked by hand.
    pub older: bool,
    pub kept: Option<Kept>,
    pub sudo: bool,
}

impl Choice {
    pub fn may_go(&self) -> bool {
        self.kept.is_none()
    }

    pub fn older_than(&self, days: u64) -> bool {
        let made = |c: u64| now().saturating_sub(c) >= days * 86_400;
        self.may_go() && self.older && (days == 0 || self.created.is_some_and(made))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Access {
    Mine,
    Sudo,
    /// Another person's: not ours to tidy.
    Theirs,
}

fn access(root: &Root, ctx: &Context, is_root: bool) -> Access {
    let path = Path::new(&root.link);
    let Some(dir) = path.parent() else {
        return Access::Theirs;
    };
    if is_root || ctx.home.as_ref().is_some_and(|h| path.starts_with(h)) {
        return Access::Mine;
    }
    let Ok(rest) = dir.strip_prefix("/nix/var/nix/profiles") else {
        return Access::Theirs;
    };
    use std::os::unix::fs::MetadataExt;
    if std::fs::metadata(dir).is_ok_and(|m| m.uid() == crate::system::effective_uid()) {
        return Access::Mine;
    }
    let mut parts = rest.components().map(|c| c.as_os_str());
    match (
        parts.next().and_then(|p| p.to_str()),
        parts.next().and_then(|p| p.to_str()),
    ) {
        (Some("per-user"), Some("root")) => Access::Sudo,
        (Some("per-user"), _) => Access::Theirs,
        _ => Access::Sudo,
    }
}

/// Every generation that is yours or the system's, in the history's order.
/// A profile is left out when there is no knowing which of its generations
/// is in use.
pub fn choices(l: &Loaded, history: &[Profile]) -> Vec<Choice> {
    let mut out = Vec::new();
    for (profile, p) in history.iter().enumerate() {
        let Some(current) = p.current().map(|g| g.number) else {
            continue;
        };
        for (index, g) in p.generations.iter().enumerate() {
            let root = &l.roots[g.root];
            let how = access(root, &l.ctx, l.system.is_root);
            if how == Access::Theirs {
                break;
            }
            let is = |k: RootKind| {
                let mut roots = l.analysis.holders[g.holder].roots.iter();
                roots.any(|&r| l.roots[r].kind == k)
            };
            let system = matches!(root.kind, RootKind::SystemGeneration { .. });
            // One of several exactly alike is enough to keep.
            let twin = p
                .generations
                .iter()
                .any(|o| o.holder == g.holder && (o.current || o.number > g.number));
            let kept = if g.current {
                Some(Kept::InUse)
            } else if twin {
                None
            } else if g.booted {
                Some(Kept::Booted)
            } else if system && is(RootKind::CurrentSystem) {
                Some(Kept::Running)
            } else {
                None
            };
            out.push(Choice {
                profile,
                index,
                link: root.link.clone(),
                number: g.number,
                created: g.created,
                older: g.number < current,
                kept,
                sudo: how == Access::Sudo,
            });
        }
    }
    out
}

/// What deleting one generation alone frees: nothing, if another link
/// points at the same thing.
pub fn frees_alone(l: &Loaded, history: &[Profile], c: &Choice) -> u64 {
    let g = &history[c.profile].generations[c.index];
    match &l.analysis.holders[g.holder] {
        h if h.roots.len() == 1 => h.frees_alone_bytes,
        _ => 0,
    }
}

/// What a cleanup deletes once these links are gone, biggest first.
pub fn would_go(l: &Loaded, links: &HashSet<&str>) -> Vec<u32> {
    let a = &l.analysis;
    let stays = |&r: &usize| !links.contains(l.roots[r].link.as_str());
    let keep: Vec<u32> = a
        .holders
        .iter()
        .filter(|h| h.roots.iter().any(stays))
        .map(|h| h.target)
        .collect();
    let mut kept = vec![false; l.snapshot.len()];
    Marks::new(l.snapshot.len()).reach(&a.gc, &keep, |v| kept[v as usize] = true);
    let mut go: Vec<u32> = (0..l.snapshot.len() as u32)
        .filter(|&v| !kept[v as usize])
        .collect();
    go.sort_unstable_by_key(|&v| (std::cmp::Reverse(l.snapshot.nar_size[v as usize]), v));
    go
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum StepKind {
    DeleteGenerations,
    BootMenu,
    Collect,
}

/// One command of a cleanup.
#[derive(Debug, Clone)]
pub struct Step {
    pub kind: StepKind,
    /// "delete generations 3, 4 of the system"
    pub what: String,
    pub argv: Vec<String>,
    pub sudo: bool,
}

impl Step {
    /// The command as you would type it.
    pub fn command(&self) -> String {
        let words: Vec<String> = self
            .argv
            .iter()
            .map(|a| crate::commands::quote(a))
            .collect();
        let sudo = if self.sudo { "sudo " } else { "" };
        printable(&format!("{sudo}{}", words.join(" ")))
    }
}

/// A cleanup, ready to run.
#[derive(Debug, Clone, Default)]
pub struct Plan {
    pub steps: Vec<Step>,
    /// How many generations it deletes.
    pub generations: usize,
    /// What goes from the store, biggest first (ids in the reading the plan
    /// was made from).
    pub paths: Vec<u32>,
    pub bytes: u64,
    /// Each of those paths' size, by name: what progress is measured in.
    sizes: HashMap<String, u64>,
}

impl Plan {
    pub fn sudo(&self) -> bool {
        self.steps.iter().any(|s| s.sudo)
    }

    /// Nothing to delete at all.
    pub fn is_empty(&self) -> bool {
        self.paths.is_empty() && self.generations == 0
    }

    pub fn boot_menu(&self) -> bool {
        self.steps.iter().any(|s| s.kind == StepKind::BootMenu)
    }
}

const SYSTEM: &str = "/nix/var/nix/profiles/system";
const SWITCH: &str = "/nix/var/nix/profiles/system/bin/switch-to-configuration";

/// Whether this machine has a boot menu NixOS writes. (A container doesn't
/// boot by itself.)
fn has_boot_menu(l: &Loaded) -> bool {
    l.system.nixos && !Path::new("/run/systemd/container").exists() && Path::new(SWITCH).exists()
}

/// The cleanup that also deletes the generations with these links. Links
/// that may not go are ignored, whoever asks.
pub fn plan(l: &Loaded, history: &[Profile], ticked: &[&Choice]) -> Plan {
    plan_with(l, history, ticked, has_boot_menu(l))
}

fn plan_with(l: &Loaded, history: &[Profile], ticked: &[&Choice], menu: bool) -> Plan {
    let ticked: Vec<&Choice> = ticked.iter().copied().filter(|c| c.may_go()).collect();
    let links: HashSet<&str> = ticked.iter().map(|c| c.link.as_str()).collect();
    let paths = would_go(l, &links);
    let s = &l.snapshot;
    let mut plan = Plan {
        generations: links.len(),
        bytes: paths.iter().map(|&p| s.nar_size[p as usize]).sum(),
        sizes: paths
            .iter()
            .map(|&p| (s.base_name(p).to_string(), s.nar_size[p as usize]))
            .collect(),
        paths,
        ..Plan::default()
    };
    let mut profiles: BTreeMap<usize, Vec<&Choice>> = BTreeMap::new();
    for c in ticked {
        profiles.entry(c.profile).or_default().push(c);
    }
    let mut menu_changes = false;
    for (p, mut gens) in profiles {
        gens.sort_by_key(|c| c.number);
        gens.dedup_by_key(|c| c.number);
        let tail = format!("-{}-link", gens[0].number);
        let Some(path) = gens[0].link.strip_suffix(&tail) else {
            continue;
        };
        menu_changes |= path == SYSTEM || path.starts_with("/nix/var/nix/profiles/system-profiles");
        let mut argv: Vec<String> = ["nix-env", "-p", path, "--delete-generations"]
            .map(String::from)
            .to_vec();
        argv.extend(gens.iter().map(|c| c.number.to_string()));
        let numbers = crate::report::runs(gens.iter().map(|c| c.number).collect());
        let one = gens.len() == 1;
        plan.steps.push(Step {
            kind: StepKind::DeleteGenerations,
            what: {
                let name = match history[p].name.as_str() {
                    "system" => "the system",
                    n => n,
                };
                let s = if one { "" } else { "s" };
                format!("delete generation{s} {numbers} of {name}")
            },
            argv,
            sudo: gens[0].sudo,
        });
    }
    if menu_changes && menu {
        plan.steps.push(Step {
            kind: StepKind::BootMenu,
            what: "take them out of the boot menu".into(),
            argv: vec![SWITCH.into(), "boot".into()],
            sudo: !l.system.is_root,
        });
    }
    let collect: &[&str] = if l.system.nix_command_enabled {
        &["nix", "store", "gc"]
    } else {
        &["nix-store", "--gc"]
    };
    plan.steps.push(Step {
        kind: StepKind::Collect,
        what: "delete everything nothing needs".into(),
        argv: collect.iter().map(|s| s.to_string()).collect(),
        sudo: false,
    });
    plan
}

/// How far a cleanup has got.
#[derive(Debug, Clone, Default)]
pub struct Progress {
    /// Index into the plan's steps.
    pub step: usize,
    pub bytes: u64,
    pub paths: usize,
    /// What has been deleted, in order: base names.
    pub gone: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct Failure {
    pub step: usize,
    /// Stopped by you, rather than by something going wrong.
    pub stopped: bool,
    pub message: String,
}

/// A cleanup under way. Share it between the thread that runs it and the
/// one that shows it.
#[derive(Default)]
pub struct Job {
    progress: Mutex<Progress>,
    child: Mutex<Option<Child>>,
    /// The child may be stopped half way.
    stoppable: AtomicBool,
    stopping: AtomicBool,
}

impl Job {
    pub fn progress(&self) -> Progress {
        self.progress.lock().unwrap().clone()
    }

    /// Stops as soon as it's safe: at once while deleting from the store
    /// (Nix can be interrupted there), else after the step it's on.
    pub fn stop(&self) {
        self.stopping.store(true, Ordering::SeqCst);
        self.kill_if_stopping();
    }

    pub fn stopping(&self) -> bool {
        self.stopping.load(Ordering::SeqCst)
    }

    fn kill_if_stopping(&self) {
        if self.stopping()
            && self.stoppable.load(Ordering::SeqCst)
            && let Some(c) = self.child.lock().unwrap().as_mut()
        {
            let _ = c.kill();
        }
    }

    /// Runs every step, in order, until one fails.
    pub fn run(&self, plan: &Plan, sudo: Sudo) -> Result<Progress, Failure> {
        for (i, step) in plan.steps.iter().enumerate() {
            self.progress.lock().unwrap().step = i;
            let fail = |message: String| Failure {
                step: i,
                stopped: self.stopping(),
                message,
            };
            if self.stopping() {
                return Err(fail(String::new()));
            }
            self.run_step(plan, step, sudo).map_err(fail)?;
        }
        let mut p = self.progress.lock().unwrap();
        p.step = plan.steps.len();
        Ok(p.clone())
    }

    fn run_step(&self, plan: &Plan, step: &Step, sudo: Sudo) -> Result<(), String> {
        let mut cmd = if step.sudo {
            let mut c = Command::new("sudo");
            if sudo == Sudo::NoPrompt {
                c.arg("-n");
            }
            c.args(&step.argv);
            c
        } else {
            let mut c = Command::new(&step.argv[0]);
            c.args(&step.argv[1..]);
            c
        };
        let mut child = cmd
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("cannot run {}: {e}", step.argv[0]))?;
        // Nobody needs what it prints there, but a full pipe would block it.
        let mut out = child.stdout.take().expect("piped");
        let drain = std::thread::spawn(move || {
            let _ = std::io::copy(&mut out, &mut std::io::sink());
        });
        let err = child.stderr.take().expect("piped");
        *self.child.lock().unwrap() = Some(child);
        self.stoppable
            .store(step.kind == StepKind::Collect, Ordering::SeqCst);
        // Asked to stop before there was anything to stop.
        self.kill_if_stopping();

        let mut said: Vec<String> = Vec::new();
        let mut gone: HashSet<String> = HashSet::new();
        let mut err = BufReader::new(err);
        let mut raw = Vec::new();
        while matches!(err.by_ref().take(64 * 1024).read_until(b'\n', &mut raw), Ok(n) if n > 0) {
            let line = String::from_utf8_lossy(&raw).trim().to_string();
            raw.clear();
            match deleting(&line) {
                Some(base) => {
                    if let Some(&size) = plan.sizes.get(base)
                        && gone.insert(base.to_string())
                    {
                        let mut p = self.progress.lock().unwrap();
                        p.bytes += size;
                        p.paths += 1;
                        p.gone.push(base.to_string());
                    }
                }
                None if line.is_empty() => {}
                None => {
                    said.push(printable(&line));
                    if said.len() > 6 {
                        said.remove(0);
                    }
                }
            }
        }
        let _ = drain.join();
        self.stoppable.store(false, Ordering::SeqCst);
        let child = self.child.lock().unwrap().take();
        let status = child.expect("still ours").wait();
        match status {
            Ok(s) if s.success() => Ok(()),
            Ok(s) if said.is_empty() => Err(format!("{} failed: {s}", step.argv[0])),
            Ok(_) => Err(said.join("\n")),
            Err(e) => Err(e.to_string()),
        }
    }
}

/// `deleting '/nix/store/abc-hello'` → `abc-hello`.
fn deleting(line: &str) -> Option<&str> {
    let path = line.strip_prefix("deleting ")?.trim_matches(['\'', '"']);
    path.strip_prefix("/nix/store/")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixture;
    use crate::history::history;

    /// The fixture, with system generation 0 keeping python by itself.
    fn loaded() -> Loaded {
        fixture::with_old_generation()
    }

    #[test]
    fn what_is_in_use_or_booted_may_not_go() {
        let l = loaded();
        let h = history(&l);
        let c = choices(&l, &h);
        let kept: Vec<_> = c.iter().map(|c| (c.number, c.kept)).collect();
        assert_eq!(
            kept,
            [(2, Some(Kept::InUse)), (1, Some(Kept::Booted)), (0, None)]
        );
        // Not even when asked for.
        let all: Vec<&Choice> = c.iter().collect();
        let p = plan_with(&l, &h, &all, true);
        assert_eq!(p.generations, 1);
        let cmd = &p.steps[0].argv;
        assert_eq!(cmd[2..], [SYSTEM, "--delete-generations", "0"]);
    }

    #[test]
    fn a_twin_of_the_booted_one_may_go() {
        let l = fixture::with_twins();
        let h = history(&l);
        let kept: Vec<_> = choices(&l, &h).iter().map(|c| (c.number, c.kept)).collect();
        // 1 is what was booted, and 0 is the same thing.
        assert_eq!(
            kept,
            [(2, Some(Kept::InUse)), (1, Some(Kept::Booted)), (0, None)]
        );
    }

    #[test]
    fn other_peoples_profiles_are_left_alone() {
        let l = loaded();
        let alice = l.roots.iter().find(|r| r.link.contains("alice/.local"));
        let alice = alice.unwrap();
        assert_eq!(access(alice, &Context::default(), false), Access::Theirs);
        let ctx = Context {
            home: Some("/home/alice".into()),
            read_proc: false,
        };
        assert_eq!(access(alice, &ctx, false), Access::Mine);
        let at = |link: &str| crate::roots::classify(link, "/nix/store/x".into(), &ctx);
        let per_user = |u: &str| {
            at(&format!(
                "/nix/var/nix/profiles/per-user/{u}/channels-1-link"
            ))
        };
        assert_eq!(access(&per_user("zed"), &ctx, false), Access::Theirs);
        assert_eq!(access(&per_user("root"), &ctx, false), Access::Sudo);
    }

    #[test]
    fn a_plan_frees_what_is_dead_and_what_the_ticked_keep() {
        let l = loaded();
        let h = history(&l);
        let c = choices(&l, &h);
        let none = plan_with(&l, &h, &[], true);
        assert_eq!(none.bytes, l.analysis.dead_bytes);
        assert_eq!(none.paths.len() as u32, l.analysis.dead_paths);
        // Nothing but the store changes, so there's no menu to refresh.
        let kinds = |p: &Plan| p.steps.iter().map(|s| s.kind).collect::<Vec<_>>();
        assert_eq!(kinds(&none), [StepKind::Collect]);
        assert!(!none.sudo());

        let old = c.iter().find(|c| c.may_go()).unwrap();
        let p = plan_with(&l, &h, &[old], true);
        assert_eq!(p.bytes - none.bytes, 110_000_000);
        // The menu before the store, or it would list what can't boot.
        use StepKind::*;
        assert_eq!(kinds(&p), [DeleteGenerations, BootMenu, Collect]);
        assert!(p.sudo() && p.boot_menu());
        assert_eq!(p.steps[0].what, "delete generation 0 of the system");
        assert_eq!(
            p.steps[0].command(),
            "sudo nix-env -p /nix/var/nix/profiles/system --delete-generations 0"
        );
        assert!(!plan_with(&l, &h, &[old], false).boot_menu());
    }

    #[test]
    fn older_than_counts_days() {
        let mut c = choices(&loaded(), &history(&loaded())).remove(2);
        c.created = Some(now() - 10 * 86_400);
        assert!(c.older_than(0) && c.older_than(10));
        assert!(!c.older_than(11));
        // Newer than the one in use: only by hand.
        c.older = false;
        assert!(!c.older_than(0) && c.may_go());
    }

    fn sh(kind: StepKind, script: &str) -> Step {
        Step {
            kind,
            what: String::new(),
            argv: ["sh", "-c", script].map(String::from).to_vec(),
            sudo: false,
        }
    }

    #[test]
    fn running_follows_what_nix_says() {
        let base = format!("{}-hello-1.0", "a".repeat(32));
        let plan = Plan {
            steps: vec![
                sh(StepKind::DeleteGenerations, "true"),
                sh(
                    StepKind::Collect,
                    // Its own .lock files don't count, nor the same path twice.
                    &format!(
                        "echo 'deleting garbage...' >&2; for i in 1 2; do echo \"deleting '/nix/store/{base}'\" >&2; done; echo \"deleting '/nix/store/x.lock'\" >&2; echo '1 store paths deleted'"
                    ),
                ),
            ],
            sizes: [(base, 42)].into(),
            ..Plan::default()
        };
        let p = Job::default().run(&plan, Sudo::No).unwrap();
        assert_eq!((p.bytes, p.paths, p.step), (42, 1, 2));
        assert_eq!(p.gone.len(), 1);
    }

    #[test]
    fn a_step_that_fails_stops_the_rest() {
        let dir = std::env::temp_dir().join(format!("trek-cleanup-{}", std::process::id()));
        let touch = format!("touch {}", dir.display());
        let plan = Plan {
            steps: vec![
                sh(
                    StepKind::BootMenu,
                    "echo 'no space left on /boot' >&2; exit 1",
                ),
                sh(StepKind::Collect, &touch),
            ],
            ..Plan::default()
        };
        let f = Job::default().run(&plan, Sudo::No).unwrap_err();
        assert_eq!((f.step, f.stopped), (0, false));
        assert_eq!(f.message, "no space left on /boot");
        assert!(!dir.exists());
    }

    #[test]
    fn it_stops_when_asked() {
        let job = std::sync::Arc::new(Job::default());
        let plan = Plan {
            // Not through a child of sh's, which would outlive it.
            steps: vec![sh(StepKind::Collect, "exec sleep 30")],
            ..Plan::default()
        };
        let start = std::time::Instant::now();
        let j = job.clone();
        let t = std::thread::spawn(move || j.run(&plan, Sudo::No));
        std::thread::sleep(std::time::Duration::from_millis(100));
        job.stop();
        assert!(t.join().unwrap().unwrap_err().stopped);
        assert!(start.elapsed().as_secs() < 5);
    }
}
