//! Cleaning up: which generations may go, what that frees, the commands
//! that do it, and running them.
//!
//! nix-trek deletes nothing itself. Every step is a command of Nix's (or
//! NixOS's own, for the boot menu; or `rm`, for links into the store in
//! your own folders), shown before it runs. They run in an
//! order that is safe to stop at any point: generations first, then the
//! boot menu, and only then the store. If the menu can't be refreshed the
//! store isn't touched, so what the menu still lists still boots.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use serde::Serialize;

use crate::graph::Marks;
use crate::history::Profile;
use crate::load::{Loaded, now};
use crate::projects::{Project, removable};
use crate::roots::{Context, Root, RootKind, Sudo, printable};

/// Why a generation is never offered for deletion.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kept {
    /// Its profile points at it (and, for the system, it runs).
    InUse,
    /// The system profile points at it while another runs: NixOS starts it
    /// at the next restart.
    StartsNext,
    /// It's the system running now, though the profile has moved on.
    Running,
    /// It's the system this machine booted.
    Booted,
}

impl Kept {
    /// A word or two for it, as the generations list says it.
    pub fn why(self) -> &'static str {
        match self {
            Kept::InUse => "current",
            Kept::StartsNext => "starts next",
            Kept::Running => "running",
            Kept::Booted => "booted",
        }
    }

    /// Why it isn't deleted, for the generation in use of a profile
    /// `commands::remove_profile` says how to remove: Nix could, by
    /// removing the profile, so "can't" would be wrong.
    pub const WONT: &'static str =
        "nix-trek won't delete the generation in use: that removes the whole profile";

    /// Why it can't be deleted, as a sentence.
    pub fn refusal(self) -> String {
        match self {
            Kept::StartsNext => {
                "the generation that starts at the next restart can't be deleted".into()
            }
            k => format!("the {} generation can't be deleted", k.why()),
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

    /// Made at least `days` ago; with 0, whenever.
    fn made_before(&self, days: u64) -> bool {
        let made = |c: u64| now().saturating_sub(c) >= days.saturating_mul(86_400);
        days == 0 || self.created.is_some_and(made)
    }
}

/// What `--older-than` deletes: the older generations made at least `days`
/// ago, but for the newest of each profile's made by then. That one was in
/// use `days` ago, so it stays to go back to, as with Nix's own
/// `--delete-generations 30d`. With 0 that one is the newest there is, so
/// every older generation goes.
pub fn older_than(choices: &[Choice], days: u64) -> Vec<&Choice> {
    let mut then: HashMap<usize, u32> = HashMap::new();
    for c in choices.iter().filter(|c| c.made_before(days)) {
        let n = then.entry(c.profile).or_insert(c.number);
        *n = (*n).max(c.number);
    }
    let goes = |c: &&Choice| {
        c.may_go() && c.older && c.made_before(days) && then.get(&c.profile) != Some(&c.number)
    };
    choices.iter().filter(goes).collect()
}

/// Who may change a generation's profile: one rule for cleanups, going back
/// and what the inspector says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Access {
    Mine,
    Sudo,
    /// Another person's: not ours to tidy.
    Theirs,
}

pub fn access(root: &Root, ctx: &Context, is_root: bool) -> Access {
    let path = Path::new(&root.link);
    let Some(dir) = path.parent() else {
        return Access::Theirs;
    };
    let under = |d: &Option<std::path::PathBuf>| d.as_ref().is_some_and(|d| path.starts_with(d));
    // Your home, or where Nix keeps your profiles (XDG_STATE_HOME).
    if under(&ctx.home) || under(&ctx.profiles) {
        return Access::Mine;
    }
    let Ok(rest) = dir.strip_prefix("/nix/var/nix/profiles") else {
        return Access::Theirs;
    };
    let mut parts = rest.components().filter_map(|c| c.as_os_str().to_str());
    match (parts.next(), parts.next()) {
        // Systems kept under names of their own (`nixos-rebuild -p`): which
        // of them the boot menu should start is not ours to guess.
        (Some("system-profiles"), _) => return Access::Theirs,
        (Some("per-user"), Some("root")) => {}
        (Some("per-user"), who) if is_root || who.is_none() || who != ctx.user.as_deref() => {
            return Access::Theirs;
        }
        _ => {}
    }
    let mine = || ctx.read_links && crate::system::owns(dir);
    if is_root || mine() {
        Access::Mine
    } else if rest.starts_with("per-user") && !rest.starts_with("per-user/root") {
        Access::Theirs
    } else {
        Access::Sudo
    }
}

/// The system running now is kept under a name of its own
/// (`nixos-rebuild -p gaming`), and isn't one of `system`'s: the name. Then
/// writing the boot menu from `system`, as a cleanup does, would make
/// `system` the one that starts. Not ours to choose, so `system`'s
/// generations aren't offered either, and the menu isn't written.
pub fn runs_elsewhere(l: &Loaded) -> Option<String> {
    let running = l.system.current_system.as_deref()?;
    let runs = l.roots.iter().filter(|r| r.target == running);
    let profiles: Vec<&str> = runs
        .filter_map(|r| crate::roots::profile_of(&r.link))
        .collect();
    if profiles.contains(&SYSTEM) {
        return None;
    }
    let named = |p: &str| {
        Some(
            p.strip_prefix(SYSTEM)?
                .strip_prefix("-profiles/")?
                .to_string(),
        )
    };
    profiles.into_iter().find_map(named)
}

/// Why there can be no cleanup of this reading, if there can't: without the
/// roots everything looks like garbage, and with another store's database
/// what it would delete can't be known.
pub fn refusal(l: &Loaded) -> Option<String> {
    if l.roots_error.is_some() {
        return Some("nix-trek couldn't read what Nix is keeping".into());
    }
    l.other_store.clone()
}

/// Every generation that is yours or the system's, in the history's order.
/// A profile is left out when there is no knowing which of its generations
/// is in use.
pub fn choices(l: &Loaded, history: &[Profile]) -> Vec<Choice> {
    let mut out = Vec::new();
    let elsewhere = runs_elsewhere(l).is_some();
    for (profile, p) in history.iter().enumerate() {
        let Some(current) = p.current().map(|g| g.number) else {
            continue;
        };
        if elsewhere && p.path == SYSTEM {
            continue;
        }
        for (index, g) in p.generations.iter().enumerate() {
            let root = &l.roots[g.root];
            let how = access(root, &l.ctx, l.system.is_root);
            if how == Access::Theirs {
                break;
            }
            // One of several exactly alike is enough to keep.
            let twin = p
                .generations
                .iter()
                .any(|o| o.holder == g.holder && (o.current || o.number > g.number));
            let kept = if g.starts_next {
                Some(Kept::StartsNext)
            } else if g.current {
                Some(Kept::InUse)
            } else if twin {
                None
            } else if g.booted {
                Some(Kept::Booted)
            } else if g.running {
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

/// What deleting one generation alone frees: `history::frees_alone`.
pub fn frees_alone(l: &Loaded, history: &[Profile], c: &Choice) -> u64 {
    crate::history::frees_alone(l, &history[c.profile].generations[c.index])
}

/// Generations that were built from the same packages, and so keep mostly
/// the same things: the space comes back when all of them go.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Group {
    /// Where its profile is in the history.
    pub profile: usize,
    /// The NixOS release they're from: "26.11.20261119.0bb8272". Not known
    /// for other profiles.
    pub release: Option<String>,
    /// The generation in use is from it too.
    pub as_now: bool,
    /// Newer than the one in use, so only ticked by hand.
    pub newer: bool,
    /// Which of the choices.
    pub members: Vec<usize>,
    /// What deleting all of them frees, beside the garbage.
    pub frees: u64,
}

/// The generations that may go, grouped.
#[derive(Debug, Clone, Default)]
pub struct Groups {
    pub groups: Vec<Group>,
    /// By profile: how many older generations may go, and what that frees.
    pub older: Vec<(usize, u64)>,
    /// By profile: another whose old generations keep the same packages,
    /// and what both's free together. Standalone Home Manager's and your
    /// profile's do: each alone frees little.
    pub with: Vec<Option<(String, u64)>>,
    /// By profile: older generations that stay all the same, and why.
    pub kept_older: Vec<Vec<(u32, Kept)>>,
}

impl Groups {
    /// "all 4 old ones: 12.5 GiB together", for a profile with several;
    /// "· 2 is booted, kept" after, when an older one can't go.
    pub fn together(&self, profile: usize) -> String {
        let Some(&(n, frees)) = self.older.get(profile).filter(|o| o.0 > 1 && o.1 > 0) else {
            return String::new();
        };
        let kept = self
            .kept_older
            .get(profile)
            .map_or(&[][..], |k| k.as_slice());
        let all = match (n, kept.is_empty()) {
            (2, true) => "both old ones".to_string(),
            (n, true) => format!("all {n} old ones"),
            (n, false) => format!("the {n} that can go"),
        };
        let mut out = format!("{all}: {} together", crate::format::bytes(frees));
        if !kept.is_empty() {
            let each: Vec<String> = kept
                .iter()
                .map(|(number, why)| format!("{number} is {}", why.why()))
                .collect();
            out.push_str(&format!(" · {}, kept", crate::format::and_list(&each)));
        }
        out
    }

    /// The group a choice is in.
    pub fn of(&self, choice: usize) -> Option<&Group> {
        self.groups.iter().find(|g| g.members.contains(&choice))
    }
}

/// The release in a system's name: what follows the host's.
fn release(name: &str) -> Option<&str> {
    let (_, r) = name.strip_prefix("nixos-system-")?.rsplit_once('-')?;
    r.starts_with(|c: char| c.is_ascii_digit()).then_some(r)
}

/// The day in a release, as year, month and day.
pub fn release_day(release: &str) -> Option<(u32, u32, u32)> {
    let digits = |p: &&str| p.len() == 8 && p.bytes().all(|b| b.is_ascii_digit());
    let n: u32 = release.split('.').find(digits)?.parse().ok()?;
    let (y, m, d) = (n / 10_000, n / 100 % 100, n % 100);
    (y >= 2000 && (1..=12).contains(&m) && (1..=31).contains(&d)).then_some((y, m, d))
}

pub fn groups(l: &Loaded, history: &[Profile], choices: &[Choice]) -> Groups {
    let mut out = Groups::default();
    let mut marks = Marks::new(l.snapshot.len());
    let mut frees = |members: &[usize]| {
        let links: HashSet<&str> = members.iter().map(|&i| choices[i].link.as_str()).collect();
        frees_with(l, &links, &mut marks)
    };
    for (profile, p) in history.iter().enumerate() {
        let from = |i: usize| {
            let target = l.analysis.holders[p.generations[i].holder].target;
            release(l.snapshot.display_name(target))
        };
        let now = p.generations.iter().position(|g| g.current).and_then(from);
        let mine = || (0..choices.len()).filter(|&i| choices[i].profile == profile);
        let first = out.groups.len();
        for i in mine().filter(|&i| choices[i].may_go()) {
            let c = &choices[i];
            let release = from(c.index);
            let same =
                |g: &&mut Group| g.newer != c.older && (g.newer || g.release.as_deref() == release);
            match out.groups[first..].iter_mut().find(same) {
                Some(g) => g.members.push(i),
                None => out.groups.push(Group {
                    profile,
                    release: release.map(String::from),
                    as_now: release.is_some() && release == now,
                    newer: !c.older,
                    members: vec![i],
                    frees: 0,
                }),
            }
        }
        for g in &mut out.groups[first..] {
            g.frees = frees(&g.members);
        }
        let older: Vec<usize> = mine()
            .filter(|&i| choices[i].may_go() && choices[i].older)
            .collect();
        let all = match &out.groups[first..] {
            _ if older.is_empty() => 0,
            [g] => g.frees,
            _ => frees(&older),
        };
        out.older.push((older.len(), all));
        out.kept_older.push(
            mine()
                .filter(|&i| choices[i].older)
                .filter_map(|i| Some((choices[i].number, choices[i].kept?)))
                .collect(),
        );
    }
    // Standalone Home Manager puts its packages in your profile too.
    out.with = vec![None; history.len()];
    let home = |g: &crate::history::Generation| {
        matches!(l.roots[g.root].kind, RootKind::HomeManagerGeneration { .. })
    };
    let older = |profile: usize| {
        let mine = (0..choices.len()).filter(move |&i| choices[i].profile == profile);
        mine.filter(|&i| choices[i].may_go() && choices[i].older)
    };
    let Some(h) = history.iter().position(|p| p.generations.iter().any(home)) else {
        return out;
    };
    for (q, p) in history.iter().enumerate() {
        if q == h || !p.generations.iter().any(|g| g.home_manager) {
            continue;
        }
        let both: Vec<usize> = older(h).chain(older(q)).collect();
        if older(h).next().is_none() || older(q).next().is_none() {
            continue;
        }
        let all = frees(&both);
        if all > out.older[h].1 + out.older[q].1 {
            out.with[h] = Some((p.name.clone(), all));
            out.with[q] = Some((history[h].name.clone(), all));
        }
    }
    out
}

/// What the roots keep once these links are gone, from the top.
fn keepers(l: &Loaded, links: &HashSet<&str>) -> Vec<u32> {
    let stays = |&r: &usize| !links.contains(l.roots[r].link.as_str());
    let holders = l.analysis.holders.iter();
    holders
        .filter(|h| h.roots.iter().any(stays))
        .map(|h| h.target)
        .collect()
}

/// What deleting these links frees, beside the garbage there is.
pub fn frees(l: &Loaded, links: &HashSet<&str>) -> u64 {
    frees_with(l, links, &mut Marks::new(l.snapshot.len()))
}

/// `frees`, with marks to reuse: what is live now and no root left keeps.
pub(crate) fn frees_with(l: &Loaded, links: &HashSet<&str>, marks: &mut Marks) -> u64 {
    let goes = |r: &usize| links.contains(l.roots[*r].link.as_str());
    let mut gone = l
        .analysis
        .holders
        .iter()
        .filter(|h| h.roots.iter().all(goes));
    match (gone.next(), gone.next()) {
        (None, _) => return 0,
        // One root alone: the analysis has worked that out already (what
        // it dominates, or nothing when another root keeps it).
        (Some(h), None) => return h.frees_alone_bytes,
        _ => {}
    }
    let mut kept = 0;
    marks.reach(&l.analysis.gc, &keepers(l, links), |v| {
        kept += l.snapshot.nar_size[v as usize];
    });
    l.analysis.live_bytes.saturating_sub(kept)
}

/// What a cleanup deletes once these links are gone, biggest first.
pub fn would_go(l: &Loaded, links: &HashSet<&str>) -> Vec<u32> {
    let keep = keepers(l, links);
    let mut kept = vec![false; l.snapshot.len()];
    Marks::new(l.snapshot.len()).reach(&l.analysis.gc, &keep, |v| kept[v as usize] = true);
    let mut go: Vec<u32> = (0..l.snapshot.len() as u32)
        .filter(|&v| !kept[v as usize])
        .collect();
    go.sort_unstable_by_key(|&v| (std::cmp::Reverse(l.snapshot.nar_size[v as usize]), v));
    go
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum StepKind {
    /// The links projects keep things with.
    RemoveLinks,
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
    /// As a command to copy, the program is named by where it is
    /// (`commands::sudo_by_path`).
    pub by_path: bool,
}

impl Step {
    /// Whether it deletes this profile's generations.
    fn deletes_from(&self, profile: &str) -> bool {
        self.kind == StepKind::DeleteGenerations && self.argv.get(2).is_some_and(|p| p == profile)
    }

    /// The links of the generations it deletes.
    fn links(&self) -> Vec<String> {
        let Some([profile, _, numbers @ ..]) = self.argv.get(2..) else {
            return vec![];
        };
        numbers
            .iter()
            .map(|n| format!("{profile}-{n}-link"))
            .collect()
    }

    /// The command as you would type it, to be shown: a control character
    /// in a name is shown as `?` (`printable`).
    pub fn command(&self) -> String {
        printable(&self.typed())
    }

    /// The command to paste into a shell, if it can be: not when a name in
    /// it has a control character, which a terminal may act on or drop as
    /// it's pasted, so the command would name another file.
    pub fn to_paste(&self) -> Option<String> {
        let odd = self.argv.iter().any(|a| a.chars().any(char::is_control));
        (!odd).then(|| self.typed())
    }

    fn typed(&self) -> String {
        let mut words: Vec<String> = self
            .argv
            .iter()
            .map(|a| crate::commands::quote(a))
            .collect();
        if let (true, true, Some(first)) = (self.sudo, self.by_path, self.argv.first()) {
            // As run_step runs it.
            let at = crate::roots::program(first);
            words[0] = crate::commands::quote(&at.to_string_lossy());
        }
        let sudo = if self.sudo { "sudo " } else { "" };
        format!("{sudo}{}", words.join(" "))
    }
}

/// A cleanup, ready to run.
#[derive(Debug, Clone, Default)]
pub struct Plan {
    pub steps: Vec<Step>,
    /// How many generations it deletes.
    pub generations: usize,
    /// How many links of projects it removes.
    pub links: usize,
    /// What goes from the store, biggest first (ids in the reading the plan
    /// was made from).
    pub paths: Vec<u32>,
    pub bytes: u64,
    /// How much of the garbage came in the last day.
    pub recent_bytes: u64,
    /// An earlier cleanup left the boot menu behind: this one catches it up
    /// first.
    pub menu_behind: bool,
    /// An earlier cleanup was stopped while Nix was deleting from the store:
    /// what it had started on may still be on disk, and this one finishes
    /// it. Nix drops a path from its database before deleting its files,
    /// so nothing else can tell.
    pub unfinished: bool,
    /// What an open `nix shell` or `nix develop` only has on its PATH is
    /// kept (`Loaded::keeps_open_shells`); if not, the question says so.
    pub open_shells_kept: bool,
    /// Where to keep notes of what a cleanup that ends part way leaves to
    /// do: nix-trek's cache. None keeps none (a test's plan).
    notes: Option<PathBuf>,
    /// Each of those paths' size, by name: what progress is measured in.
    sizes: HashMap<String, u64>,
}

impl Plan {
    pub fn sudo(&self) -> bool {
        self.steps.iter().any(|s| s.sudo)
    }

    /// Nothing to do at all: nothing to delete, no boot menu to catch up,
    /// no cleanup to finish.
    pub fn is_empty(&self) -> bool {
        self.deletes_nothing() && !self.boot_menu() && !self.unfinished
    }

    /// Nothing that can be named goes: neither from the store, nor a
    /// generation or a link.
    pub fn deletes_nothing(&self) -> bool {
        self.paths.is_empty() && self.generations == 0 && self.links == 0
    }

    /// The boot menu step a cleanup that ended before step `at` didn't
    /// get to, when generations of the system were deleted by then: the
    /// menu still lists them, and they still boot until Nix collects their
    /// files (the next cleanup does this step first).
    pub fn menu_left(&self, at: usize) -> Option<&Step> {
        let (done, left) = self.steps.split_at(at.min(self.steps.len()));
        let menu = left.iter().find(|s| s.kind == StepKind::BootMenu)?;
        done.iter().any(|s| s.deletes_from(SYSTEM)).then_some(menu)
    }

    pub fn boot_menu(&self) -> bool {
        self.steps.iter().any(|s| s.kind == StepKind::BootMenu)
    }
}

/// What a cleanup finishes when the last was stopped part way.
pub const UNFINISHED: &str = "The last cleanup was stopped while Nix was deleting, so some of what \
     it had started on may still be on disk. This deletes it too.";

/// Said where an open shell's packages aren't kept (`Loaded::keeps_open_shells`).
pub const OPEN_SHELLS: &str = "On this machine Nix sees only the programs running, not what an \
     open nix shell or nix develop has: close those first, or what they use may be deleted.";

/// Why a cleanup writes the boot menu when it's behind.
pub const MENU_BEHIND: &str = "An earlier cleanup deleted generations of the system but didn't \
     take them out of the boot menu, so it may list some that no longer start. This brings it \
     up to date first.";

const SYSTEM: &str = "/nix/var/nix/profiles/system";
const SWITCH: &str = "/nix/var/nix/profiles/system/bin/switch-to-configuration";

/// Whether this machine has a boot menu NixOS writes. (A container doesn't
/// boot by itself.)
fn has_boot_menu(l: &Loaded) -> bool {
    l.system.nixos && !Path::new("/run/systemd/container").exists() && Path::new(SWITCH).exists()
}

/// The cleanup that also deletes the generations with these links. Links
/// that may not go are ignored, whoever asks.
pub fn plan(l: &Loaded, history: &[Profile], ticked: &[&Choice], projects: &[&Project]) -> Plan {
    let menu = match (
        has_boot_menu(l) && runs_elsewhere(l).is_none(),
        menu_shown_behind(),
    ) {
        (false, _) => Menu::None,
        (true, false) => Menu::Fresh,
        (true, true) => Menu::Behind,
    };
    let notes = crate::installed::cache_dir();
    Plan {
        unfinished: notes.as_ref().is_some_and(|d| d.join(COLLECTING).exists()),
        notes,
        ..plan_full(l, history, ticked, projects, menu)
    }
}

/// The note that a cleanup is deleting from the store, until it has.
const COLLECTING: &str = "collecting";

/// Whether nix-trek may write its notes: root's files have no place in
/// somebody's home (`sudo -E`).
fn may_write_notes() -> bool {
    std::env::var_os("HOME").is_some_and(crate::system::owns)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Menu {
    None,
    Fresh,
    /// It may list generations that an earlier cleanup deleted before it
    /// was stopped.
    Behind,
}

const MENU_NOTE: &str = "boot-menu-behind";

/// Everywhere it could be: with sudo, also where the one who typed it would
/// have it.
fn menu_notes() -> Vec<PathBuf> {
    let mine = crate::installed::cache_dir().map(|d| d.join(MENU_NOTE));
    mine.into_iter().chain(their_menu_note()).collect()
}

/// Where the one who typed `sudo nix-trek` would have it.
fn their_menu_note() -> Option<PathBuf> {
    let who = std::env::var("SUDO_USER").ok()?;
    let users = std::fs::read_to_string("/etc/passwd").ok()?;
    let line = users.lines().find(|l| l.split(':').next() == Some(&who))?;
    let home = line.split(':').nth(5)?;
    Some(Path::new(home).join(".cache/nix-trek").join(MENU_NOTE))
}

/// Not cleared by a rebuild, which may have failed at the menu too: only by
/// seeing the menu written.
fn menu_owed() -> bool {
    menu_notes().iter().any(|n| owed(n))
}

/// The files GRUB's and systemd-boot's installers write last, renamed into
/// place once the rest of the menu is: anything else in their folders
/// changes without a menu being written (a half-written `grub.cfg.tmp` left
/// by a full /boot, systemd's boot counting renaming an entry).
const MENUS: [&str; 2] = ["/boot/grub/grub.cfg", "/boot/loader/loader.conf"];

/// Whether to say the menu may list deleted generations: it is owed, and
/// no menu has been written since the note was (a rebuild, say), where
/// that can be looked at; where it can't, it's still owed.
pub fn menu_shown_behind() -> bool {
    menu_owed() && !written_since(&menu_notes(), &MENUS.map(Path::new))
}

/// Whether one of `menus` was written after the latest of `notes`.
fn written_since(notes: &[PathBuf], menus: &[&Path]) -> bool {
    let when = |p: &Path| std::fs::metadata(p).and_then(|m| m.modified()).ok();
    let noted = notes.iter().filter_map(|n| when(n)).max();
    let menu = menus.iter().filter_map(|m| when(m)).max();
    matches!((noted, menu), (Some(n), Some(m)) if m > n)
}

/// The note holds the generations a cleanup was about to delete, written
/// before it starts. The menu is behind once any of them has gone, however
/// that cleanup ended: stopped, failed or killed. If none has (say sudo
/// wasn't given), it isn't. A note that names none counts as behind: there
/// is no telling.
fn owed(note: &Path) -> bool {
    match std::fs::read_to_string(note) {
        Ok(s) => {
            let mut links = s.lines().filter(|l| !l.is_empty()).peekable();
            links.peek().is_none() || links.any(|l| std::fs::symlink_metadata(l).is_err())
        }
        Err(e) => e.kind() != std::io::ErrorKind::NotFound,
    }
}

/// Adds these lines to a note, which is there from then on.
fn add_to(note: &Path, links: &[String]) -> std::io::Result<()> {
    use std::io::Write;
    if let Some(dir) = note.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut f = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(note)?;
    f.write_all(
        links
            .iter()
            .map(|l| format!("{l}\n"))
            .collect::<String>()
            .as_bytes(),
    )
}

/// The menu has been written.
fn menu_caught_up(notes: &Path) {
    for note in std::iter::once(notes.join(MENU_NOTE)).chain(their_menu_note()) {
        let _ = std::fs::remove_file(note);
    }
}

/// What writes the boot menu, and whether a specialisation that may be the
/// default would stop being it. A specialisation's own
/// `switch-to-configuration boot` makes it the default (as `nixos-rebuild
/// boot --specialisation` does), the system's makes the plain one the
/// default: with GRUB, and with systemd-boot since NixOS 26.11 (before,
/// its default was always a plain generation). So the one the menu starts
/// now writes it again. Which that is only the menu says; when it can't be
/// read (/boot is often root's alone), there's no telling from what runs,
/// so the system's writes it, and the question says so.
fn menu_switch() -> (String, bool) {
    let switch = std::fs::read("/run/current-system/bin/switch-to-configuration");
    let switch = switch.map(|s| String::from_utf8_lossy(&s).into_owned());
    let switch = switch.as_deref().unwrap_or_default();
    let grub = switch.contains("install-grub");
    let systemd_boot = switch.contains("install-systemd-boot");
    let dir = std::fs::read_dir(format!("{SYSTEM}/specialisation"));
    let specs: Vec<(String, String)> = match dir {
        Ok(dir) if grub || systemd_boot => dir
            .flatten()
            .filter_map(|e| {
                let to = std::fs::canonicalize(e.path()).ok()?;
                let name = e.file_name().to_string_lossy().into_owned();
                Some((name, to.to_string_lossy().into_owned()))
            })
            .collect(),
        _ => Vec::new(),
    };
    if specs.is_empty() {
        return (SWITCH.into(), false);
    }
    let default = match grub {
        true => default_specialisation(
            std::fs::read_to_string("/boot/grub/grub.cfg")
                .ok()
                .as_deref(),
            &specs,
        ),
        false => entry_specialisation(
            std::fs::read_to_string("/boot/loader/loader.conf")
                .ok()
                .as_deref(),
            |id| default_entry(Path::new("/boot/loader/entries"), id),
            &specs,
        ),
    };
    match default {
        Some(Some(name)) => (
            format!("{SYSTEM}/specialisation/{name}/bin/switch-to-configuration"),
            false,
        ),
        Some(None) => (SWITCH.into(), false),
        None => (SWITCH.into(), true),
    }
}

/// The specialisation a `switch-to-configuration` is of, if it is one.
fn specialisation_of(switch: &str) -> Option<&str> {
    switch.split("/specialisation/").nth(1)?.split('/').next()
}

/// Which of the profile's specialisations GRUB's menu starts by default,
/// `Some(None)` for none: the one the first entry's `init=` is, when its
/// default is that entry (it always says `${next_entry}` first, for
/// `grub-reboot`, which is passed over). `None` when that can't be told:
/// the menu can't be read, or picks its entry otherwise (`saved_entry`).
fn default_specialisation(
    menu: Option<&str>,
    specs: &[(String, String)],
) -> Option<Option<String>> {
    let m = menu?;
    let fixed = m.lines().map(str::trim).all(|l| {
        !l.starts_with("set default=")
            || l.contains("next_entry")
            || matches!(l, "set default=0" | "set default=\"0\"")
    });
    if !fixed {
        return None;
    }
    let at = m.find("init=")? + "init=".len();
    let path = m[at..].split_whitespace().next()?;
    let path = path.strip_suffix("/init").unwrap_or(path);
    Some(
        specs
            .iter()
            .find(|(_, to)| to == path)
            .map(|(n, _)| n.clone()),
    )
}

/// systemd-boot's default entry, from `loader.conf`: the one `preferred`
/// names (boot counting keeps `default` a pattern then), else `default`.
/// `entry` reads an entry by that name. As `default_specialisation`: `None`
/// when there's no telling (unreadable, or a pattern), else the
/// specialisation of `specs` whose system the entry starts, if one is.
fn entry_specialisation(
    conf: Option<&str>,
    entry: impl Fn(&str) -> Option<String>,
    specs: &[(String, String)],
) -> Option<Option<String>> {
    let value = |key: &str| {
        conf?.lines().find_map(|l| {
            let (k, v) = l.trim().split_once(char::is_whitespace)?;
            (k == key).then(|| v.trim())
        })
    };
    let id = value("preferred").or_else(|| value("default"))?;
    if id.contains(['*', '?', '[']) {
        return None;
    }
    let text = entry(id)?;
    let options = text
        .lines()
        .filter(|l| l.trim_start().starts_with("options"));
    let init = options
        .flat_map(str::split_whitespace)
        .find_map(|w| w.strip_prefix("init="))?;
    let path = init.strip_suffix("/init").unwrap_or(init);
    Some(
        specs
            .iter()
            .find(|(_, to)| to == path)
            .map(|(n, _)| n.clone()),
    )
}

/// The entry `id` (`nixos-….conf`) in `dir`, where boot counting may have
/// added its tries to the name: `nixos-…+3-0.conf`.
fn default_entry(dir: &Path, id: &str) -> Option<String> {
    let stem = id.strip_suffix(".conf")?;
    let named = |n: &str| {
        let Some(rest) = n.strip_prefix(stem).and_then(|r| r.strip_suffix(".conf")) else {
            return false;
        };
        let tries = |t: &str| !t.is_empty() && t.bytes().all(|b| b.is_ascii_digit());
        match rest.strip_prefix('+') {
            None => rest.is_empty(),
            Some(c) => c.split('-').count() <= 2 && c.split('-').all(tries),
        }
    };
    let found = std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .find(|e| named(&e.file_name().to_string_lossy()))?;
    std::fs::read_to_string(found.path()).ok()
}

/// A boot menu that couldn't be written for want of room in /boot: with
/// GRUB, which copies every generation's kernel before removing old ones,
/// running it again fails the same way until the files no generation uses
/// go. Read now, after the generations went.
/// `sudo`: the menu's step ran with it, so this would too.
fn with_room_to_make(said: String, sudo: bool) -> String {
    if !said.contains("No space left on device") {
        return said;
    }
    let Some(b) = crate::system::Boot::detect() else {
        return said;
    };
    match b.delete_unused(sudo) {
        Some(cmd) => format!(
            "{said}\n{} is full. GRUB copies every kernel before it removes old ones, so \
             this fails again until the kernel files no generation uses go ({}). To \
             delete them, then clean up again:\n  {cmd}",
            b.path,
            crate::format::bytes(b.unused_bytes)
        ),
        None => said,
    }
}

/// A line a step said, as it is kept: safe to print, and as indented as
/// it was.
fn said_line(raw: &[u8]) -> String {
    printable(String::from_utf8_lossy(raw).trim_end())
}

/// The lines a step that failed said, kept from its start.
const SAID_KEPT: usize = 3;

/// What a failed step said, short: its first and last lines, which hold
/// the reason and the end of it, without a Python traceback's frames, or
/// the lines of `^` and `~` that point into them. NixOS's boot menu
/// builders say why, then show a traceback.
fn why_failed(said: &[String]) -> String {
    let mut kept: Vec<&str> = Vec::new();
    let mut in_trace = false;
    for line in said {
        let l = line.trim();
        if l.starts_with("Traceback (most recent call last)") {
            in_trace = true;
            continue;
        }
        let pointer = !l.is_empty() && l.chars().all(|c| matches!(c, '^' | '~' | ' '));
        // A frame and its source line are indented; the exception that
        // ends the traceback isn't.
        if pointer || (in_trace && line.starts_with(' ')) {
            continue;
        }
        in_trace = false;
        kept.push(l);
    }
    if kept.len() > 2 * SAID_KEPT {
        let end = kept.len() - SAID_KEPT;
        kept.drain(SAID_KEPT..end);
    }
    kept.join("\n")
}

#[cfg(test)]
fn plan_with(l: &Loaded, history: &[Profile], ticked: &[&Choice], menu: Menu) -> Plan {
    plan_full(l, history, ticked, &[], menu)
}

/// Whether deleting this choice's generation by number removes its own
/// link: the one Nix names after the profile and the number. A link named
/// otherwise (`profile-05-link`, or one of another profile) is left alone,
/// as the command would delete a generation that wasn't ticked.
fn deletes_its_own_link(history: &[Profile], c: &Choice) -> bool {
    let named = |p: &Profile| c.link == format!("{}-{}-link", p.path, c.number);
    history.get(c.profile).is_some_and(named)
}

fn plan_full(
    l: &Loaded,
    history: &[Profile],
    ticked: &[&Choice],
    projects: &[&Project],
    menu: Menu,
) -> Plan {
    let ticked: Vec<&Choice> = ticked
        .iter()
        .copied()
        .filter(|c| c.may_go() && deletes_its_own_link(history, c))
        .collect();
    let generations: HashSet<&str> = ticked.iter().map(|c| c.link.as_str()).collect();
    let theirs: BTreeSet<&str> = projects
        .iter()
        .flat_map(|p| p.links.iter().map(|l| l.as_str()))
        .collect();
    let links: HashSet<&str> = generations.iter().chain(&theirs).copied().collect();
    let paths = would_go(l, &links);
    let s = &l.snapshot;
    let by_path = crate::commands::sudo_by_path(&l.system);
    let mut plan = Plan {
        generations: generations.len(),
        links: theirs.len(),
        bytes: paths.iter().map(|&p| s.nar_size[p as usize]).sum(),
        recent_bytes: {
            let since = now().saturating_sub(86_400) as i64;
            let lately = |&&p: &&u32| {
                l.analysis.mask[p as usize] == 0 && s.registration_time[p as usize] > since
            };
            let lately = paths.iter().filter(lately);
            lately.map(|&p| s.nar_size[p as usize]).sum()
        },
        sizes: paths
            .iter()
            .map(|&p| (s.base_name(p).to_string(), s.nar_size[p as usize]))
            .collect(),
        paths,
        open_shells_kept: l.keeps_open_shells(),
        ..Plan::default()
    };
    // First: if it goes wrong, nothing else has happened yet.
    if !theirs.is_empty() {
        let mut argv = vec!["rm".to_string()];
        argv.extend(theirs.iter().map(|l| l.to_string()));
        let of = match projects {
            [p] => crate::roots::tilde(&p.dir, &l.ctx),
            _ => format!("{} folders", projects.len()),
        };
        let s = if theirs.len() == 1 { "" } else { "s" };
        plan.steps.push(Step {
            kind: StepKind::RemoveLinks,
            what: format!("remove the link{s} in {of}"),
            argv,
            sudo: false,
            by_path,
        });
    }
    let mut profiles: BTreeMap<usize, Vec<&Choice>> = BTreeMap::new();
    for c in ticked {
        profiles.entry(c.profile).or_default().push(c);
    }
    let mut menu_changes = false;
    for (p, mut gens) in profiles {
        gens.sort_by_key(|c| c.number);
        gens.dedup_by_key(|c| c.number);
        let path = history[p].path.as_str();
        menu_changes |= path == SYSTEM;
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
            by_path,
        });
    }
    // Even with nothing else to do: the menu may list generations whose
    // files have gone since, which don't start.
    plan.menu_behind = menu == Menu::Behind;
    if menu == Menu::Behind || menu_changes && menu != Menu::None {
        let (switch, unsure) = menu_switch();
        let what = if menu_changes {
            "take them out of the boot menu"
        } else {
            "bring the boot menu up to date: it may list generations deleted earlier"
        };
        // Said, so that what it does to the default can be seen.
        let what = match (specialisation_of(&switch), unsure) {
            (Some(name), _) => format!("{what}, keeping specialisation {name} the default"),
            (None, true) => format!(
                "{what}; the menu then starts the plain system by default, even if a \
                 specialisation was"
            ),
            (None, false) => what.to_string(),
        };
        plan.steps.push(Step {
            kind: StepKind::BootMenu,
            what,
            argv: vec![switch, "boot".into()],
            sudo: crate::commands::needs_sudo(&l.system),
            by_path,
        });
    }
    let collect: &[&str] = if l.system.nix_command_enabled {
        &["nix", "store", "gc"]
    } else {
        &["nix-store", "--gc"]
    };
    plan.steps.push(Step {
        kind: StepKind::Collect,
        what: "collect the garbage".into(),
        argv: collect.iter().map(|s| s.to_string()).collect(),
        sudo: false,
        by_path,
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
            let fail = |stopped: bool, message: String| Failure {
                step: i,
                stopped,
                message,
            };
            if self.stopping() {
                return Err(fail(true, String::new()));
            }
            let notes = plan.notes.as_deref();
            let menu = notes.filter(|_| plan.boot_menu());
            let collect = notes.filter(|_| step.kind == StepKind::Collect);
            // Before rather than after, so that nothing can come between:
            // what is about to go, which puts the menu behind once it has;
            // and that Nix is deleting, which it may not finish.
            let write = may_write_notes();
            if let Some(d) = menu.filter(|_| write && step.deletes_from(SYSTEM)) {
                // Without it, a cleanup stopped before the menu is written
                // leaves it listing generations that don't start, unsaid.
                let note = d.join(MENU_NOTE);
                if let Err(e) = add_to(&note, &step.links()) {
                    return Err(fail(
                        false,
                        format!(
                            "Couldn't write {} ({e}), which tells the next cleanup to bring \
                             the boot menu up to date if this one stops first. No system \
                             generation was deleted.",
                            note.display()
                        ),
                    ));
                }
            }
            if let Some(d) = collect.filter(|_| write) {
                let _ = add_to(&d.join(COLLECTING), &[]);
            }
            if let Err(e) = self.run_step(plan, step, sudo) {
                // Only the last step can be cut short; another that fails
                // has really failed.
                let cut = self.stopping() && step.kind == StepKind::Collect;
                let e = match step.kind {
                    StepKind::BootMenu => with_room_to_make(e, step.sudo),
                    _ => e,
                };
                return Err(fail(cut, e));
            }
            if step.kind == StepKind::BootMenu {
                // GRUB's installer renames its new menu into place without
                // flushing it. On a FAT /boot a power cut before the kernel
                // writes it out leaves a broken or old menu, the old one
                // listing what the next step deletes: so it goes to disk
                // before that step, and before the note says it's done.
                // All of them, not /boot's alone: syncfs needs it open, and
                // a FAT /boot may be root's alone. A stuck network mount
                // would hold this up.
                // SAFETY: sync takes nothing and can't fail.
                unsafe { libc::sync() };
                if let Some(d) = menu {
                    menu_caught_up(d);
                }
            }
            if let Some(d) = collect {
                let _ = std::fs::remove_file(d.join(COLLECTING));
            }
        }
        let mut p = self.progress.lock().unwrap();
        p.step = plan.steps.len();
        Ok(p.clone())
    }

    fn run_step(&self, plan: &Plan, step: &Step, sudo: Sudo) -> Result<(), String> {
        let step = match step.kind {
            StepKind::RemoveLinks => &still_links(step)?,
            _ => step,
        };
        if step.argv.len() < 2 {
            return Ok(());
        }
        let mut cmd = if step.sudo {
            let mut c = Command::new("sudo");
            if sudo == Sudo::NoPrompt {
                c.arg("-n");
            }
            // sudo's own PATH may leave Nix out.
            c.arg(crate::roots::program(&step.argv[0]));
            c.args(&step.argv[1..]);
            c
        } else {
            let mut c = Command::new(&step.argv[0]);
            c.args(&step.argv[1..]);
            c
        };
        // A step ends by itself, or when the job stops it. Ctrl-c on a
        // terminal goes to every program there, and must not cut the boot
        // menu off half written. So a step doesn't hear it: in a process
        // group of its own, away from the terminal, unless sudo may have to
        // ask there for a password. Then it ignores it, which sudo passes
        // on to what it runs (and still lets ctrl-c answer its password).
        use std::os::unix::process::CommandExt;
        let alone = !step.sudo;
        // SAFETY: between fork and exec only `signal` and `setpgid`, which
        // are async-signal-safe.
        unsafe {
            cmd.pre_exec(move || {
                libc::signal(libc::SIGINT, libc::SIG_IGN);
                if alone {
                    libc::setpgid(0, 0);
                }
                Ok(())
            })
        };
        let mut child = cmd
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| crate::roots::cannot_run(&cmd, &e))?;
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
            // Kept as indented as it was: a traceback's frames are told
            // apart by that.
            let said_line = said_line(&raw);
            let line = said_line.trim().to_string();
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
                // Enough for a traceback and the line before it that says
                // why; a step that says more is cut from the middle.
                None if said.len() < 400 => said.push(said_line),
                None => {
                    said.remove(SAID_KEPT);
                    said.push(said_line);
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
            Ok(_) => Err(why_failed(&said)),
            Err(e) => Err(e.to_string()),
        }
    }
}

/// The links a step removes that are still there. Anything else there by
/// now is somebody's file: then nothing goes.
fn still_links(step: &Step) -> Result<Step, String> {
    let mut step = step.clone();
    let there = |l: &String| std::fs::symlink_metadata(l).is_ok();
    let links: Vec<String> = step.argv.drain(1..).filter(there).collect();
    if let Some(odd) = links.iter().find(|l| !removable(l)) {
        return Err(format!(
            "{} isn't a link to the store in a folder of yours any more, so nothing was removed",
            printable(odd)
        ));
    }
    step.argv.extend(links);
    Ok(step)
}

/// `deleting '/nix/store/abc-hello'` → `abc-hello`.
fn deleting(line: &str) -> Option<&str> {
    let path = line.strip_prefix("deleting ")?.trim_matches(['\'', '"']);
    crate::store::in_store(path)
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
    fn home_manager_and_your_profile_free_more_together() {
        use crate::store::{RawPath, Snapshot};
        let name = |c: char, n: &str| format!("{}-{n}", c.to_string().repeat(32));
        let raw = |c: char, n: &str, size: u64, refs: &[(char, &str)]| RawPath {
            came_from: Default::default(),
            name: name(c, n),
            nar_size: size,
            registration_time: 0,
            deriver: None,
            references: refs.iter().map(|(c, n)| name(*c, n)).collect(),
        };
        let hm = "home-manager-path";
        let snap = Snapshot::from_raw(
            vec![
                // Each switch puts Home Manager's packages in both.
                raw('u', "user-environment", 100, &[('h', hm)]),
                raw('v', "user-environment", 100, &[('k', hm)]),
                raw('g', "home-manager-generation", 100, &[('h', hm)]),
                raw('m', "home-manager-generation", 100, &[('k', hm)]),
                raw('h', hm, 100, &[('e', "emacs-30.1")]),
                raw('k', hm, 100, &[('j', "jq-1.8")]),
                raw('e', "emacs-30.1", 50_000_000, &[]),
                raw('j', "jq-1.8", 100, &[]),
            ],
            &[],
        );
        let ctx = Context {
            home: Some("/homes/me".into()),
            read_proc: false,
            ..Default::default()
        };
        let at = |link: &str, c: char, n: &str, current| Root {
            current,
            ..crate::roots::classify(
                &format!("/homes/me/.local/state/nix/profiles/{link}"),
                format!("/nix/store/{}", name(c, n)),
                &ctx,
            )
        };
        let roots = vec![
            at("profile-1-link", 'u', "user-environment", false),
            at("profile-2-link", 'v', "user-environment", true),
            at("home-manager-1-link", 'g', "home-manager-generation", false),
            at("home-manager-2-link", 'm', "home-manager-generation", true),
        ];
        let mut l = Loaded::from_parts(snap, roots, fixture::system());
        l.ctx = ctx;
        let h = history(&l);
        let g = groups(&l, &h, &choices(&l, &h));
        let at = |n: &str| h.iter().position(|p| p.name == n).unwrap();
        let (home, mine) = (at("home-manager"), at("your profile"));
        // Alone, each keeps emacs for the other.
        assert!(g.older[home].1 < 1_000_000 && g.older[mine].1 < 1_000_000);
        let with = g.with[mine].clone().expect("together");
        assert_eq!(with.0, "home-manager");
        assert!(with.1 > 50_000_000, "{with:?}");
        assert_eq!(
            g.with[home].clone().map(|w| w.0).as_deref(),
            Some("your profile")
        );
    }

    /// Garbage that came in the last day is counted apart: it may be a
    /// shell's, wanted again soon. Older garbage isn't.
    #[test]
    fn garbage_from_the_last_day_is_counted_apart() {
        let mut l = fixture::loaded();
        let h = history(&l);
        assert_eq!(plan(&l, &h, &[], &[]).recent_bytes, 0);
        let garbage = (0..l.snapshot.len() as u32)
            .find(|&p| l.analysis.mask[p as usize] == 0)
            .unwrap();
        l.snapshot.registration_time[garbage as usize] = now() as i64 - 60;
        let p = plan(&l, &h, &[], &[]);
        assert_eq!(p.recent_bytes, l.snapshot.nar_size[garbage as usize]);
        assert!(p.recent_bytes < p.bytes, "only part of it is new");
    }

    #[test]
    fn generations_from_one_release_go_together() {
        let l = fixture::with_shared_generations();
        let h = history(&l);
        let c = choices(&l, &h);
        let g = groups(&l, &h, &c);
        assert_eq!(g.groups.len(), 1, "{:?}", g.groups);
        let old = &g.groups[0];
        let numbers: Vec<u32> = old.members.iter().map(|&i| c[i].number).collect();
        assert_eq!(numbers, [1, 0]);
        assert_eq!(old.release.as_deref(), Some("25.11.20260103.abc"));
        assert!(!old.as_now && !old.newer);
        // Next to nothing each, but python together: as a cleanup says.
        let each: u64 = old
            .members
            .iter()
            .map(|&i| frees_alone(&l, &h, &c[i]))
            .sum();
        assert!(each < 1_000_000 && old.frees > 110_000_000);
        let ticked: Vec<&Choice> = old.members.iter().map(|&i| &c[i]).collect();
        let plan = plan_full(&l, &h, &ticked, &[], Menu::None);
        assert_eq!(plan.bytes, old.frees + l.analysis.garbage_bytes);
        assert_eq!(g.older[old.profile], (2, old.frees));
    }

    #[test]
    fn a_release_may_say_its_day() {
        let r = release("nixos-system-my-pc-26.11.20261119.0bb8272").unwrap();
        assert_eq!(r, "26.11.20261119.0bb8272");
        assert_eq!(release_day(r), Some((2026, 11, 19)));
        assert_eq!(release_day("26.05.1234.abcdef"), None);
        assert_eq!(release("nixos-system-pc-mine"), None);
        assert_eq!(release("user-environment"), None);
    }

    #[test]
    fn projects_let_go_before_anything_else() {
        let l = loaded();
        let h = history(&l);
        let c = choices(&l, &h);
        let old = c.iter().find(|c| c.number == 0).unwrap();
        let link = l
            .roots
            .iter()
            .find(|r| r.kind == RootKind::BuildResult)
            .map(|r| r.link.clone())
            .unwrap();
        let p = Project {
            dir: "/homes/alice/src/moo".into(),
            links: vec![link.clone()],
            build_links: vec![link.clone()],
            ..Project::default()
        };
        let without = plan_full(&l, &h, &[old], &[], Menu::Fresh);
        let plan = plan_full(&l, &h, &[old], &[&p], Menu::Fresh);
        let kinds: Vec<_> = plan.steps.iter().map(|s| s.kind).collect();
        assert_eq!(
            kinds,
            [
                StepKind::RemoveLinks,
                StepKind::DeleteGenerations,
                StepKind::BootMenu,
                StepKind::Collect
            ]
        );
        assert_eq!(plan.steps[0].argv, ["rm".to_string(), link]);
        // It reads as a sentence after "It couldn't".
        assert_eq!(
            plan.steps[0].what,
            "remove the link in /homes/alice/src/moo"
        );
        assert!(!plan.steps[0].sudo);
        assert_eq!((plan.generations, plan.links), (1, 1));
        assert!(plan.bytes > without.bytes);
    }

    #[test]
    fn a_link_that_is_something_else_by_now_stays() {
        // Where it really is: on a Mac the temporary folder is reached by a link.
        let Some(dir) = crate::fixture::owned_scratch("rm") else {
            return;
        };
        let at = |n: &str| dir.join(n).to_string_lossy().into_owned();
        let (a, b, gone) = (at("result"), at("result-2"), at("gone"));
        std::os::unix::fs::symlink("/nix/store/abc-x", &a).unwrap();
        std::fs::write(&b, "mine").unwrap();
        let step = |links: &[&String]| Step {
            kind: StepKind::RemoveLinks,
            what: String::new(),
            argv: ["rm".to_string()]
                .into_iter()
                .chain(links.iter().map(|l| l.to_string()))
                .collect(),
            sudo: false,
            by_path: false,
        };
        let run =
            |links: &[&String]| Job::default().run_step(&Plan::default(), &step(links), Sudo::No);
        // One odd one, and none go.
        assert!(
            run(&[&a, &b])
                .unwrap_err()
                .contains("result-2 isn't a link")
        );
        assert!(std::fs::symlink_metadata(&a).is_ok());
        // One that went by itself is no trouble.
        run(&[&a, &gone]).unwrap();
        assert!(std::fs::symlink_metadata(&a).is_err());
        assert!(std::path::Path::new(&b).exists());
        run(&[&gone]).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_link_rm_cannot_remove_fails_the_cleanup() {
        use std::os::unix::fs::PermissionsExt;
        let Some(dir) = crate::fixture::owned_scratch("rm-fails") else {
            return;
        };
        let link = dir.join("result");
        std::os::unix::fs::symlink("/nix/store/abc-x", &link).unwrap();
        // A folder of yours that you can't write in: rm can't take the link.
        let mode = |m: u32| std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(m));
        mode(0o555).unwrap();
        let plan = Plan {
            steps: vec![Step {
                kind: StepKind::RemoveLinks,
                what: String::new(),
                argv: vec!["rm".into(), link.to_string_lossy().into_owned()],
                sudo: false,
                by_path: false,
            }],
            ..Plan::default()
        };
        let r = Job::default().run(&plan, Sudo::No);
        let still = std::fs::symlink_metadata(&link).is_ok();
        mode(0o755).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        // Root can write anywhere: nothing to show there.
        if !still {
            return;
        }
        let f = r.unwrap_err();
        assert_eq!((f.step, f.stopped), (0, false));
        assert!(!f.message.is_empty());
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
        let p = plan_with(&l, &h, &all, Menu::Fresh);
        assert_eq!(p.generations, 1);
        let cmd = &p.steps[0].argv;
        assert_eq!(cmd[2..], [SYSTEM, "--delete-generations", "0"]);
    }

    #[test]
    fn only_the_link_nix_names_by_that_number_is_deleted_by_it() {
        let l = loaded();
        let h = history(&l);
        let c = choices(&l, &h);
        let zero = c.iter().find(|c| c.number == 0).unwrap();
        assert_eq!(plan_with(&l, &h, &[zero], Menu::None).generations, 1);
        // `--delete-generations 0` would delete system-0-link, not these.
        let padded = Choice {
            link: format!("{SYSTEM}-00-link"),
            ..zero.clone()
        };
        let elsewhere = Choice {
            link: "/nix/var/nix/profiles/other-0-link".into(),
            ..zero.clone()
        };
        let lost = Choice {
            profile: h.len(),
            ..zero.clone()
        };
        for odd in [&padded, &elsewhere, &lost] {
            let p = plan_with(&l, &h, &[odd], Menu::Fresh);
            assert_eq!(p.generations, 0, "{}", odd.link);
            assert!(p.steps.iter().all(|s| s.kind == StepKind::Collect));
            assert_eq!(p.bytes, l.analysis.garbage_bytes);
        }
    }

    #[test]
    fn the_generation_that_starts_next_is_said_so() {
        let l = fixture::after_boot();
        let h = history(&l);
        let kept: Vec<_> = choices(&l, &h).iter().map(|c| (c.number, c.kept)).collect();
        assert_eq!(
            kept,
            [
                (3, Some(Kept::StartsNext)),
                (2, Some(Kept::Running)),
                (1, Some(Kept::Booted))
            ]
        );
    }

    #[test]
    fn after_going_back_what_runs_stays_and_newer_ones_go_only_by_hand() {
        let l = fixture::rolled_back();
        let h = history(&l);
        let c = choices(&l, &h);
        let kept: Vec<_> = c.iter().map(|c| (c.number, c.kept, c.older)).collect();
        assert_eq!(
            kept,
            [
                (4, Some(Kept::Running), false),
                (3, None, false),
                (2, Some(Kept::StartsNext), false),
                (1, Some(Kept::Booted), true),
                (0, None, true)
            ]
        );
        // Every older one: not 3.
        assert_eq!(going(&c, 0), [0]);
        // Ticked by hand, 3 goes; what runs doesn't, whoever asks.
        let all: Vec<&Choice> = c.iter().collect();
        let p = plan_with(&l, &h, &all, Menu::None);
        assert_eq!(p.steps[0].argv[4..], ["0", "3"]);
    }

    #[test]
    fn a_path_another_link_keeps_stays() {
        // 0 and 1 are the same system, and 1 was booted.
        let l = fixture::with_twins();
        let h = history(&l);
        let c = choices(&l, &h);
        let zero = c.iter().find(|c| c.number == 0).unwrap();
        let p = plan_with(&l, &h, &[zero], Menu::None);
        assert_eq!(p.generations, 1);
        let names: Vec<&str> = p
            .paths
            .iter()
            .map(|&v| l.snapshot.display_name(v))
            .collect();
        assert!(!names.contains(&"nixos-system-1"), "{names:?}");
        assert_eq!(p.bytes, l.analysis.garbage_bytes);
    }

    #[test]
    fn a_system_run_from_a_profile_of_its_own_is_left_to_choose_what_boots() {
        // `nixos-rebuild switch -p gaming`: gaming's 1 runs, not one of system's.
        let gaming = "/nix/var/nix/profiles/system-profiles/gaming-1-link";
        let mut l = fixture::with_root_at(gaming);
        l.system.current_system = Some(l.roots.last().unwrap().target.clone());
        assert_eq!(runs_elsewhere(&l).as_deref(), Some("gaming"));
        let h = history(&l);
        let c = choices(&l, &h);
        assert!(c.iter().all(|c| !c.link.starts_with(SYSTEM)), "{c:?}");
        // The same as one of system's: that's what boots anyway.
        l.roots.push(crate::roots::classify(
            "/nix/var/nix/profiles/system-5-link",
            l.roots.last().unwrap().target.clone(),
            &Context::default(),
        ));
        assert_eq!(runs_elsewhere(&l), None);
        assert_eq!(runs_elsewhere(&fixture::loaded()), None);
    }

    #[test]
    fn grub_keeps_starting_the_specialisation_it_starts() {
        let specs = [(
            "gpu".to_string(),
            "/nix/store/s-nixos-system-spec".to_string(),
        )];
        // As install-grub.pl writes it: next_entry first, for grub-reboot.
        let menu = |init: &str| {
            format!(
                "if [ -s $prefix/grubenv ]; then\n  load_env\nfi\n\
                 if [ \"${{next_entry}}\" ]; then\n  set default=\"${{next_entry}}\"\n  \
                 set next_entry=\n  save_env next_entry\n  set timeout=1\n  set boot_once=true\n\
                 else\n  set default=0\n  set timeout=5\nfi\n\
                 menuentry \"NixOS - Default\" {{\n  linux /kernels/k init={init}/init loglevel=4\n}}\n\
                 menuentry \"NixOS - gpu\" {{\n  linux /kernels/k init=/nix/store/s-nixos-system-spec/init\n}}\n"
            )
        };
        let plain = "/nix/store/p-nixos-system-3";
        let spec = "/nix/store/s-nixos-system-spec";
        assert_eq!(
            default_specialisation(Some(&menu(spec)), &specs),
            Some(Some("gpu".into()))
        );
        assert_eq!(
            default_specialisation(Some(&menu(plain)), &specs),
            Some(None)
        );
        // Not to be told: unreadable, or a saved entry.
        assert_eq!(default_specialisation(None, &specs), None);
        let saved = menu(plain).replace("set default=0", "set default=\"${saved_entry}\"");
        assert_eq!(default_specialisation(Some(&saved), &specs), None);
        assert_eq!(
            specialisation_of("/p/system/specialisation/gpu/bin/s"),
            Some("gpu")
        );
        assert_eq!(specialisation_of(SWITCH), None);
    }

    #[test]
    fn a_failed_step_says_why_without_its_traceback() {
        let said: Vec<String> = [
            "efiSysMountPoint = '/boot' is not a mounted partition. Is the path configured correctly?",
            "Traceback (most recent call last):",
            "  File \"/nix/store/x-systemd-boot-builder.py\", line 430, in <module>",
            "    main()",
            "    ~~~~^^",
            "  File \"/nix/store/y-python3/lib/subprocess.py\", line 577, in run",
            "    raise CalledProcessError(retcode, process.args,",
            "                             output=stdout, stderr=stderr)",
            "subprocess.CalledProcessError: Command '['check-mountpoints']' returned non-zero exit status 1.",
            "Failed to install bootloader",
        ]
        .map(|l| said_line(format!("{l}\n").as_bytes()))
        .to_vec();
        assert_eq!(
            why_failed(&said),
            "efiSysMountPoint = '/boot' is not a mounted partition. Is the path configured correctly?\n\
             subprocess.CalledProcessError: Command '['check-mountpoints']' returned non-zero exit status 1.\n\
             Failed to install bootloader"
        );
        // Long and plain: its start and its end.
        let said: Vec<String> = (1..=20).map(|i| format!("line {i}")).collect();
        let why = why_failed(&said);
        assert!(why.starts_with("line 1\nline 2\nline 3\n"), "{why}");
        assert!(why.ends_with("line 18\nline 19\nline 20"), "{why}");
        assert_eq!(why.lines().count(), 6);
    }

    #[test]
    fn a_generation_booted_as_a_specialisation_stays() {
        let l = fixture::with_a_specialisation();
        let h = history(&l);
        let kept: Vec<_> = choices(&l, &h).iter().map(|c| (c.number, c.kept)).collect();
        assert!(kept.contains(&(0, Some(Kept::Booted))), "{kept:?}");
        assert!(h[0].generations.iter().any(|g| g.number == 0 && g.booted));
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
            home: Some("/homes/alice".into()),
            read_proc: false,
            ..Default::default()
        };
        assert_eq!(access(alice, &ctx, false), Access::Mine);
        let state = Context {
            profiles: Some("/srv/alice/nix/profiles".into()),
            ..ctx.clone()
        };
        let mut r = alice.clone();
        r.link = "/srv/alice/nix/profiles/profile-3-link".into();
        assert_eq!(access(&r, &state, false), Access::Mine);
        assert_eq!(access(&r, &ctx, false), Access::Theirs);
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
    fn what_links_free_is_what_no_root_left_keeps() {
        // Against a walk from every root left, for every one link and
        // every two, on fixtures with shared, twin and specialised
        // generations, and results.
        for l in [
            crate::fixture::loaded(),
            crate::fixture::with_old_generation_and_a_result(),
            crate::fixture::with_twins(),
            crate::fixture::with_two_profiles(),
            crate::fixture::with_shared_generations(),
            crate::fixture::with_a_specialisation(),
        ] {
            let links: Vec<&str> = l.roots.iter().map(|r| r.link.as_str()).collect();
            let walked = |these: &HashSet<&str>| {
                let mut kept = 0;
                Marks::new(l.snapshot.len()).reach(&l.analysis.gc, &keepers(&l, these), |v| {
                    kept += l.snapshot.nar_size[v as usize]
                });
                l.analysis.live_bytes - kept
            };
            for (i, a) in links.iter().enumerate() {
                for b in &links[i..] {
                    let these = HashSet::from([*a, *b]);
                    assert_eq!(frees(&l, &these), walked(&these), "{these:?}");
                }
            }
        }
    }

    #[test]
    fn a_plan_frees_what_is_dead_and_what_the_ticked_keep() {
        let l = loaded();
        let h = history(&l);
        let c = choices(&l, &h);
        let none = plan_with(&l, &h, &[], Menu::Fresh);
        assert_eq!(none.bytes, l.analysis.garbage_bytes);
        assert_eq!(none.paths.len() as u32, l.analysis.garbage_paths);
        // Nothing but the store changes, so there's no menu to refresh.
        let kinds = |p: &Plan| p.steps.iter().map(|s| s.kind).collect::<Vec<_>>();
        assert_eq!(kinds(&none), [StepKind::Collect]);
        assert!(!none.sudo());

        let old = c.iter().find(|c| c.may_go()).unwrap();
        let p = plan_with(&l, &h, &[old], Menu::Fresh);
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
        assert!(!plan_with(&l, &h, &[old], Menu::None).boot_menu());
        // On Linux but not NixOS, sudo's own PATH may leave Nix out: the
        // program is named as nix-trek runs it.
        let mut other = crate::fixture::loaded();
        other.system.nixos = false;
        let p = plan_with(&other, &h, &[old], Menu::None);
        assert!(p.steps.iter().all(|s| s.by_path));
        let step = Step {
            argv: vec!["sh".into(), "-c".into(), "x".into()],
            sudo: true,
            ..p.steps[0].clone()
        };
        let sh = crate::roots::program("sh");
        assert_eq!(step.command(), format!("sudo {} -c x", sh.display()));
    }

    #[test]
    fn a_menu_left_behind_is_caught_up_first() {
        // An earlier cleanup deleted generations and was stopped: this one
        // must not delete what the menu still lists.
        let l = loaded();
        let p = plan_with(&l, &history(&l), &[], Menu::Behind);
        let kinds: Vec<_> = p.steps.iter().map(|s| s.kind).collect();
        assert_eq!(kinds, [StepKind::BootMenu, StepKind::Collect]);
        assert_eq!(
            p.steps[0].what,
            "bring the boot menu up to date: it may list generations deleted earlier"
        );
        assert!(p.sudo());
    }

    #[test]
    fn a_menu_left_behind_is_caught_up_with_no_garbage_too() {
        use crate::store::{RawPath, Snapshot};
        let name = format!("{}-nixos-system-1", "a".repeat(32));
        let raw = RawPath {
            came_from: Default::default(),
            name: name.clone(),
            nar_size: 100,
            registration_time: 0,
            deriver: None,
            references: vec![],
        };
        let link = "/nix/var/nix/profiles/system-1-link";
        let root = crate::roots::classify(link, format!("/nix/store/{name}"), &Context::default());
        let l = Loaded::from_parts(
            Snapshot::from_raw(vec![raw], &[]),
            vec![root],
            fixture::system(),
        );
        assert_eq!(l.analysis.garbage_paths, 0);
        let h = history(&l);
        let p = plan_with(&l, &h, &[], Menu::Behind);
        let kinds: Vec<_> = p.steps.iter().map(|s| s.kind).collect();
        assert_eq!(kinds, [StepKind::BootMenu, StepKind::Collect]);
        assert!(!p.is_empty() && p.deletes_nothing() && p.menu_behind);
        assert!(plan_with(&l, &h, &[], Menu::Fresh).is_empty());
    }

    #[test]
    fn profiles_with_the_same_name_stay_apart() {
        // Yours where Nix keeps it now, and where it used to.
        let l = fixture::with_two_profiles();
        let h = history(&l);
        let yours: Vec<_> = h.iter().filter(|p| p.name.starts_with("your ")).collect();
        assert_eq!(yours.len(), 2, "{h:?}");
        assert_ne!(yours[0].name, yours[1].name);
        // A number in one is no reason to delete it in the other.
        let choice = |number: u32, link: &str| Choice {
            profile: h.iter().position(|p| p.name == yours[0].name).unwrap(),
            index: 0,
            link: link.into(),
            number,
            created: None,
            older: true,
            kept: None,
            sudo: false,
        };
        let a = choice(3, &format!("{}-3-link", yours[0].path));
        let b = choice(4, &format!("{}-4-link", yours[1].path));
        let p = plan_with(&l, &h, &[&a, &b], Menu::None);
        assert_eq!(p.steps.len(), 2);
        assert_eq!(
            p.steps[0].argv[2..],
            [&yours[0].path, "--delete-generations", "3"]
        );
    }

    #[test]
    fn root_leaves_other_people_alone_too() {
        let ctx = Context {
            home: Some("/root".into()),
            read_proc: false,
            ..Default::default()
        };
        let at = |link: &str| {
            let r = crate::roots::classify(link, "/nix/store/x".into(), &ctx);
            access(&r, &ctx, true)
        };
        assert_eq!(
            at("/homes/bob/.local/state/nix/profiles/profile-1-link"),
            Access::Theirs
        );
        assert_eq!(
            at("/nix/var/nix/profiles/per-user/bob/profile-1-link"),
            Access::Theirs
        );
        assert_eq!(at("/nix/var/nix/profiles/system-1-link"), Access::Mine);
        assert_eq!(
            at("/nix/var/nix/profiles/system-profiles/x-1-link"),
            Access::Theirs
        );
        assert_eq!(
            at("/root/.local/state/nix/profiles/profile-1-link"),
            Access::Mine
        );
    }

    #[test]
    fn older_than_counts_days() {
        let mut c = choices(&loaded(), &history(&loaded()));
        let days = |n: u64| Some(now() - n * 86_400);
        // 2 is in use, 1 booted: only 0 may go.
        c[0].created = days(1);
        c[1].created = days(2);
        c[2].created = days(10);
        assert_eq!(going(&c, 0), [0]);
        assert_eq!(going(&c, 2), [0]);
        // Five days ago 0 was the newest: it stays.
        assert!(going(&c, 5).is_empty());
        assert!(going(&c, 11).is_empty() && going(&c, u64::MAX).is_empty());
        // Newer than the one in use: only by hand.
        c[2].older = false;
        assert!(going(&c, 0).is_empty() && c[2].may_go());
    }

    #[test]
    fn older_than_keeps_the_one_in_use_then() {
        // Made 1, 60 and 90 days ago; 3 is in use. 30 days ago 2 was.
        let mut c = choices(&loaded(), &history(&loaded()));
        for (c, (number, days)) in c.iter_mut().zip([(3, 1), (2, 60), (1, 90)]) {
            (c.number, c.created, c.kept) = (number, Some(now() - days * 86_400), None);
            c.older = number < 3;
        }
        c[0].kept = Some(Kept::InUse);
        assert_eq!(going(&c, 30), [1]);
        assert!(going(&c, 70).is_empty());
        // The one in use was made before: then it is the one that stays.
        assert_eq!(going(&c, 0), [2, 1]);
        // Each profile on its own: alone in another, 1 was its newest then.
        c[2].profile = 9;
        assert!(going(&c, 30).is_empty());
    }

    fn going(c: &[Choice], days: u64) -> Vec<u32> {
        older_than(c, days).iter().map(|c| c.number).collect()
    }

    fn sh(kind: StepKind, script: &str) -> Step {
        Step {
            kind,
            what: String::new(),
            argv: ["sh", "-c", script].map(String::from).to_vec(),
            sudo: false,
            by_path: false,
        }
    }

    #[test]
    fn a_name_with_a_control_character_is_shown_but_not_pasted() {
        let rm = |link: &str| Step {
            kind: StepKind::RemoveLinks,
            what: String::new(),
            argv: vec!["rm".into(), link.into()],
            sudo: false,
            by_path: false,
        };
        let tab = rm("/homes/me/tab\tx/result");
        assert_eq!(tab.command(), "rm '/homes/me/tab?x/result'");
        // Pasted, it would name `tab?x`, or the terminal would act on it.
        assert_eq!(tab.to_paste(), None);
        let odd = rm("/homes/me/it's ünï/result");
        assert_eq!(
            odd.to_paste().as_deref(),
            Some(r#"rm '/homes/me/it'"'"'s ünï/result'"#)
        );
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
    fn a_cleanup_stopped_while_collecting_is_remembered() {
        let dir = crate::fixture::scratch("notes");
        let note = dir.join(COLLECTING);
        let plan = |script: &str| Plan {
            steps: vec![sh(StepKind::Collect, script)],
            notes: Some(dir.clone()),
            ..Plan::default()
        };
        // Nix has started deleting when it's stopped, or fails.
        let f = Job::default().run(&plan("exit 1"), Sudo::No);
        assert!(f.is_err() && note.exists());
        // Until a cleanup has deleted all it would.
        let ok = format!("test -e {}", note.display());
        Job::default().run(&plan(&ok), Sudo::No).unwrap();
        assert!(!note.exists());
        // A plan of a test's keeps no notes.
        let quiet = Plan {
            steps: vec![sh(StepKind::Collect, "exit 1")],
            ..Plan::default()
        };
        assert!(Job::default().run(&quiet, Sudo::No).is_err());
        assert!(!note.exists());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_boot_menu_is_behind_from_when_a_system_generation_goes_until_it_is_written() {
        let dir = crate::fixture::scratch("menu");
        let note = dir.join(MENU_NOTE);
        // `true` stands in for nix-env, which would delete this link.
        let gone = format!("{SYSTEM}-9999-link");
        let delete = Step {
            kind: StepKind::DeleteGenerations,
            what: String::new(),
            argv: ["true", "-p", SYSTEM, "--delete-generations", "9999"]
                .map(String::from)
                .to_vec(),
            sudo: false,
            by_path: false,
        };
        let plan = |menu: &str| Plan {
            steps: vec![delete.clone(), sh(StepKind::BootMenu, menu)],
            notes: Some(dir.clone()),
            ..Plan::default()
        };
        let menu_fails = "echo '/boot is full' >&2; exit 1";
        assert!(Job::default().run(&plan(menu_fails), Sudo::No).is_err());
        assert!(
            owed(&note),
            "the note is: {:?}",
            std::fs::read_to_string(&note)
        );
        assert!(std::fs::read_to_string(&note).unwrap().contains(&gone));
        Job::default().run(&plan("true"), Sudo::No).unwrap();
        assert!(!note.exists());
        // Where the note can't be written, no system generation goes:
        // here its folder is a file.
        std::fs::write(dir.join("file"), "").unwrap();
        // A script standing in for nix-env, which says if it ran.
        let (ran, script) = (dir.join("ran"), dir.join("delete.sh"));
        std::fs::write(&script, format!("touch {}", ran.display())).unwrap();
        let script = script.to_string_lossy().into_owned();
        let delete = Step {
            argv: ["sh", &script, SYSTEM, "--delete-generations", "9999"]
                .map(String::from)
                .to_vec(),
            ..delete
        };
        let unnoted = Plan {
            steps: vec![delete, sh(StepKind::BootMenu, "true")],
            notes: Some(dir.join("file")),
            ..Plan::default()
        };
        let f = Job::default().run(&unnoted, Sudo::No).unwrap_err();
        assert!(
            f.message.contains("No system generation was deleted"),
            "{f:?}"
        );
        assert!(!ran.exists());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_step_that_fails_stops_the_rest() {
        let dir = crate::fixture::scratch("cleanup");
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
    fn a_step_knows_what_it_deletes() {
        let dir = crate::fixture::scratch("links");
        std::fs::create_dir_all(&dir).unwrap();
        let profile = dir.join("system").to_string_lossy().into_owned();
        let step = Step {
            kind: StepKind::DeleteGenerations,
            what: String::new(),
            argv: ["nix-env", "-p", &profile, "--delete-generations", "1", "2"]
                .map(String::from)
                .to_vec(),
            sudo: false,
            by_path: false,
        };
        assert!(step.deletes_from(&profile) && !step.deletes_from(SYSTEM));
        let links = step.links();
        assert_eq!(links, [1, 2].map(|n| format!("{profile}-{n}-link")));
        for l in &links {
            std::os::unix::fs::symlink("/none", l).unwrap();
        }
        // Noted before the step: until one goes, the menu isn't behind.
        let note = dir.join("cache/boot-menu-behind");
        assert!(!owed(&note));
        add_to(&note, &links).unwrap();
        assert!(!owed(&note));
        std::fs::remove_file(&links[1]).unwrap();
        assert!(owed(&note));
        // Another cleanup's adds to it; what is noted stays noted.
        add_to(&note, &[format!("{profile}-3-link")]).unwrap();
        assert!(owed(&note));
        // A note from before, with no generations in it.
        std::fs::write(&note, "").unwrap();
        assert!(owed(&note));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_step_that_fails_is_not_one_you_stopped() {
        let job = Job::default();
        job.stopping.store(true, Ordering::SeqCst);
        let f = job.run_step(
            &Plan::default(),
            &sh(StepKind::BootMenu, "exit 1"),
            Sudo::No,
        );
        assert!(f.is_err());
        // Asked to stop before a step: that is stopping.
        let plan = Plan {
            steps: vec![sh(StepKind::BootMenu, "exit 1")],
            ..Plan::default()
        };
        assert!(job.run(&plan, Sudo::No).unwrap_err().stopped);
    }

    #[test]
    fn ctrl_c_on_the_terminal_does_not_cut_a_step_short() {
        // What the terminal does to all on it, the step's program included.
        let plan = Plan {
            steps: vec![sh(StepKind::BootMenu, "kill -INT $$; echo written")],
            ..Plan::default()
        };
        Job::default().run(&plan, Sudo::No).unwrap();
        // Nix hears ctrl-c even so: away from the terminal it isn't sent.
        let alone = r#"[ "$(ps -o pgid= -p $$ | tr -d ' ')" = "$$" ]"#;
        let plan = Plan {
            steps: vec![sh(StepKind::Collect, alone)],
            ..Plan::default()
        };
        Job::default().run(&plan, Sudo::No).unwrap();
    }

    #[test]
    fn stopping_never_cuts_the_boot_menu_short() {
        let dir = crate::fixture::scratch("stop");
        std::fs::create_dir_all(&dir).unwrap();
        let (menu, store) = (dir.join("menu"), dir.join("store"));
        let plan = Plan {
            steps: vec![
                sh(
                    StepKind::BootMenu,
                    &format!("sleep 0.5; touch {}", menu.display()),
                ),
                sh(StepKind::Collect, &format!("touch {}", store.display())),
            ],
            ..Plan::default()
        };
        let job = std::sync::Arc::new(Job::default());
        let j = job.clone();
        let t = std::thread::spawn(move || j.run(&plan, Sudo::No));
        std::thread::sleep(std::time::Duration::from_millis(100));
        job.stop();
        let f = t.join().unwrap().unwrap_err();
        // The menu was written; the store wasn't touched.
        assert_eq!((f.step, f.stopped), (1, true));
        assert!(menu.exists() && !store.exists());
        std::fs::remove_dir_all(&dir).unwrap();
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

/// What deleting a generation loses: a package of it that no generation
/// kept has at that version.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Lost {
    pub name: String,
    /// Its versions only this one has.
    pub versions: Vec<String>,
    /// The versions the kept generations have; empty when none has it.
    pub kept: Vec<String>,
}

/// What `this` has that none of `kept` does, by name: whole packages first,
/// then old versions.
pub fn lost(this: &crate::history::Packages, kept: &[&crate::history::Packages]) -> Vec<Lost> {
    let mut out: Vec<Lost> = this
        .iter()
        .filter_map(|(name, (versions, _))| {
            let have: BTreeSet<&String> = kept
                .iter()
                .filter_map(|k| k.get(name))
                .flat_map(|(v, _)| v)
                .collect();
            let gone: Vec<String> = versions
                .iter()
                .filter(|v| !have.contains(v))
                .cloned()
                .collect();
            (!gone.is_empty()).then(|| Lost {
                name: name.clone(),
                versions: gone,
                kept: have.into_iter().cloned().collect(),
            })
        })
        .collect();
    out.sort_by(|a, b| (!a.kept.is_empty(), &a.name).cmp(&(!b.kept.is_empty(), &b.name)));
    out
}

/// The services and /etc files of `this` that no generation in `kept`
/// has as they are: what deleting it means not going back to.
pub fn settings_lost(
    this: &BTreeMap<String, String>,
    kept: &[&BTreeMap<String, String>],
) -> Vec<String> {
    this.iter()
        .filter(|(name, to)| !kept.iter().any(|k| k.get(*name) == Some(*to)))
        .map(|(name, _)| name.clone())
        .collect()
}

/// "nothing lost"; "3 old settings go"; "1 old package goes · 3 old
/// settings go": what goes. A setting goes when no generation left has it as it is.
pub fn lost_words_with(lost: &[Lost], settings: usize) -> String {
    let verb = if settings == 1 { "goes" } else { "go" };
    let set = format!(
        "{} {verb}",
        crate::format::plural(settings as u64, "old setting", "old settings")
    );
    match (lost.is_empty(), settings) {
        (true, 0) => "nothing lost".into(),
        (true, _) => set,
        (false, 0) => lost_words(lost),
        (false, _) => format!("{} · {set}", lost_words(lost)),
    }
}

/// "no packages lost", "1 old package goes · 2 old versions go". Packages
/// only: see `lost_words_with` for settings.
pub fn lost_words(lost: &[Lost]) -> String {
    let whole = lost.iter().filter(|l| l.kept.is_empty()).count();
    let old = lost.len() - whole;
    let mut parts = Vec::new();
    if whole > 0 {
        let (n, verb) = (whole, if whole == 1 { "goes" } else { "go" });
        parts.push(format!(
            "{} {verb}",
            crate::format::plural(n as u64, "old package", "old packages")
        ));
    }
    if old > 0 {
        let verb = if old == 1 { "goes" } else { "go" };
        parts.push(format!(
            "{} {verb}",
            crate::format::plural(old as u64, "old version", "old versions")
        ));
    }
    match parts.is_empty() {
        true => "no packages lost".into(),
        false => parts.join(" · "),
    }
}

/// What deleting generations loses, that no generation left has:
/// packages at their versions, and services and /etc files as they are.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Loss {
    pub packages: Vec<Lost>,
    pub settings: Vec<String>,
    /// Whether the profile has settings to compare: a system's services
    /// and /etc. A user profile has none.
    pub settings_compared: bool,
}

impl Loss {
    /// "nothing lost", "5 old settings go", …
    pub fn words(&self) -> String {
        lost_words_with(&self.packages, self.settings.len())
    }

    pub fn none(&self) -> bool {
        self.packages.is_empty() && self.settings.is_empty()
    }
}

/// Each generation's packages and setup, read once: the cleanup asks again
/// at every tick. By store path, which outlives a reading, as its ids don't.
#[derive(Default)]
pub struct Losses {
    packages: std::cell::RefCell<HashMap<String, std::rc::Rc<crate::history::Packages>>>,
    setups: std::cell::RefCell<HashMap<String, std::rc::Rc<BTreeMap<String, String>>>>,
}

impl Losses {
    /// What deleting the generations `these` of `profile` loses, when the
    /// others `going` go too.
    pub fn of(
        &self,
        l: &Loaded,
        profile: &crate::history::Profile,
        these: &[usize],
        going: impl Fn(usize) -> bool,
    ) -> Loss {
        let gens = &profile.generations;
        let channels = gens
            .first()
            .is_some_and(|g| crate::history::is_channels(&l.roots[g.root].kind));
        let target = |i: usize| l.analysis.holders[gens[i].holder].target;
        let packages = |i: usize| {
            let t = target(i);
            let mut c = self.packages.borrow_mut();
            c.entry(l.snapshot.full_path(t))
                .or_insert_with(|| {
                    std::rc::Rc::new(crate::history::packages_as(&l.snapshot, t, channels))
                })
                .clone()
        };
        let setup = |i: usize| {
            let path = l.snapshot.full_path(target(i));
            let mut c = self.setups.borrow_mut();
            c.entry(path)
                .or_insert_with_key(|path| {
                    std::rc::Rc::new(crate::rebuild::setup(std::path::Path::new(path)))
                })
                .clone()
        };
        let these: Vec<usize> = these.iter().copied().filter(|&i| i < gens.len()).collect();
        let left: Vec<usize> = (0..gens.len())
            .filter(|&i| !these.contains(&i) && !going(i))
            .collect();
        let kept_setups: Vec<_> = left.iter().map(|&i| setup(i)).collect();
        let kept_setups: Vec<&BTreeMap<String, String>> =
            kept_setups.iter().map(|k| k.as_ref()).collect();
        let kept: Vec<_> = left.iter().map(|&i| packages(i)).collect();
        let kept: Vec<&crate::history::Packages> = kept.iter().map(|k| k.as_ref()).collect();
        let mut out = Loss {
            settings_compared: kept_setups.iter().any(|k| !k.is_empty())
                || these.iter().any(|&i| !setup(i).is_empty()),
            ..Loss::default()
        };
        for &i in &these {
            out.settings.extend(settings_lost(&setup(i), &kept_setups));
            // Together: each name once, with every version of it that goes.
            for l in lost(&packages(i), &kept) {
                match out.packages.iter_mut().find(|a| a.name == l.name) {
                    Some(a) => {
                        a.versions.extend(l.versions);
                        a.versions.sort();
                        a.versions.dedup();
                    }
                    None => out.packages.push(l),
                }
            }
        }
        out.settings.sort();
        out.settings.dedup();
        out.packages
            .sort_by(|a, b| (!a.kept.is_empty(), &a.name).cmp(&(!b.kept.is_empty(), &b.name)));
        out
    }
}

#[cfg(test)]
mod lost_tests {
    use super::*;

    #[test]
    fn deleting_a_generation_loses_only_what_no_kept_one_has() {
        let p = |all: &[(&str, &str)]| -> crate::history::Packages {
            all.iter()
                .map(|(n, v)| (n.to_string(), ([v.to_string()].into(), 0)))
                .collect()
        };
        let old = p(&[("jq", "1.7"), ("firefox", "120"), ("hello", "2.12")]);
        let now = p(&[("jq", "1.7"), ("firefox", "121")]);
        let lost = lost(&old, &[&now]);
        let names: Vec<&str> = lost.iter().map(|l| l.name.as_str()).collect();
        assert_eq!(names, ["hello", "firefox"]);
        assert_eq!(lost[1].kept, ["121"]);
        assert_eq!(lost_words(&lost), "1 old package goes · 1 old version goes");
        assert_eq!(lost_words(&[]), "no packages lost");
        let set = |all: &[(&str, &str)]| -> BTreeMap<String, String> {
            all.iter()
                .map(|(a, b)| (a.to_string(), b.to_string()))
                .collect()
        };
        let old = set(&[("sshd.service", "a"), ("/etc/hosts", "x")]);
        let now = set(&[("/etc/hosts", "x"), ("dbus.service", "b")]);
        assert_eq!(settings_lost(&old, &[&now]), ["sshd.service"]);
        assert_eq!(lost_words_with(&[], 1), "1 old setting goes");
        assert_eq!(lost_words_with(&[], 0), "nothing lost");
    }

    /// GRUB's menus made up and damaged: which specialisation it starts,
    /// or no telling, never a panic.
    #[test]
    fn fuzzed_boot_menus_read_safely() {
        let good = "set default=\"${next_entry}\"\nset default=0\nmenuentry \"NixOS\" {\n  linux /k init=/nix/store/s/specialisation/a/init loglevel=4\n}\n";
        let pieces = [
            "set default=",
            "0",
            "\"",
            "init=",
            "/init",
            " ",
            "\n",
            "next_entry",
            "/nix/store/s",
        ];
        let specs = [("a".to_string(), "/nix/store/s/specialisation/a".to_string())];
        let mut rng = crate::fuzz::Rng::new(111);
        for _ in 0..20_000 {
            let menu = rng.mutate(good, &pieces);
            let _ = default_specialisation(Some(&menu), &specs);
            let _ = specialisation_of(&menu);
            let _ = said_line(menu.as_bytes());
        }
    }

    /// What a generation loses is the same however many readings the
    /// cache has seen: a reload renumbers the store's paths.
    #[test]
    fn losses_outlive_a_reading() {
        use crate::fixture::*;
        let l = with_old_generation();
        let all = [read_again(&l), l];
        let each = |losses: &Losses, l: &Loaded| -> Vec<Loss> {
            let h = crate::history::history(l);
            let mut out = Vec::new();
            for p in &h {
                for i in 0..p.generations.len() {
                    out.push(losses.of(l, p, &[i], |_| false));
                }
            }
            out
        };
        for a in &all {
            for b in &all {
                let seen = Losses::default();
                each(&seen, a);
                assert_eq!(each(&seen, b), each(&Losses::default(), b));
            }
        }
    }

    /// Only the menu file renamed into place says a menu was written:
    /// not a file left half-written beside it, nor an entry renamed.
    #[test]
    fn only_a_menu_written_whole_catches_it_up() {
        let dir = crate::fixture::scratch("menu-written");
        std::fs::create_dir_all(&dir).unwrap();
        let (note, menu) = (dir.join("note"), dir.join("grub.cfg"));
        std::fs::write(&menu, "old").unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::write(&note, "").unwrap();
        let since = || written_since(std::slice::from_ref(&note), &[&menu]);
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::write(dir.join("grub.cfg.tmp"), "half").unwrap();
        assert!(!since());
        let tmp = dir.join("grub.cfg.new");
        std::fs::write(&tmp, "new").unwrap();
        std::fs::rename(&tmp, &menu).unwrap();
        assert!(since());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// systemd-boot's default, read from its entry: a specialisation's
    /// own system, the plain one, or no telling.
    #[test]
    fn systemd_boots_default_is_read_from_its_entry() {
        let spec = "/nix/store/x-nixos-system-gaming";
        let specs = [("gaming".to_string(), spec.to_string())];
        let entry = |init: &str| format!("title NixOS\nlinux /k\noptions init={init}/init quiet\n");
        let of = |conf: &str, init: &str| {
            let e = entry(init);
            entry_specialisation(
                Some(conf),
                |id| (id == "nixos-abc.conf").then(|| e.clone()),
                &specs,
            )
        };
        let plain = "/nix/store/y-nixos-system-pc";
        assert_eq!(
            of("timeout 5\ndefault nixos-abc.conf\n", spec),
            Some(Some("gaming".into()))
        );
        assert_eq!(of("default nixos-abc.conf", plain), Some(None));
        // Boot counting: `preferred`, with `default` a pattern.
        let counted = "preferred nixos-abc.conf\ndefault nixos-*\n";
        assert_eq!(of(counted, spec), Some(Some("gaming".into())));
        assert_eq!(of("default nixos-*", spec), None);
        assert_eq!(entry_specialisation(None, |_| None, &specs), None);
        // The entry's file, by its name with or without its tries.
        let dir = crate::fixture::scratch("entries");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("nixos-abc+3-0.conf"), entry(spec)).unwrap();
        std::fs::write(dir.join("nixos-abcd.conf"), entry(plain)).unwrap();
        assert_eq!(default_entry(&dir, "nixos-abc.conf"), Some(entry(spec)));
        assert_eq!(default_entry(&dir, "nixos-ab.conf"), None);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
