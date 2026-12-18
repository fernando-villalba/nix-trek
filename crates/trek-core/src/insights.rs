//! Home's "status": what a person would want pointed out about this
//! machine, in plain sentences, the most important first.

use crate::cleanup::Choice;
use crate::format::{age, bytes, plural};
use crate::history::{Profile, package};
use crate::load::{Loaded, now};
use crate::report::{describe_holder, generation_of};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    /// Something to act on.
    Warn,
    Info,
    Good,
}

/// Where to look for more.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Goto {
    Space,
    Cleanup,
    Generations,
    /// What an update would change.
    Update,
    /// What removing this holder frees.
    Frees(usize),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Insight {
    pub level: Level,
    pub title: String,
    pub detail: String,
    pub goto: Goto,
}

/// What a cleanup would free once every older generation it may delete is
/// gone, over what it would free today; and how many generations that is.
/// Only what the cleanup itself offers: not other people's, nor one newer
/// than the one in use.
pub fn old_generations(l: &Loaded, history: &[Profile]) -> (u64, usize) {
    old_ones(l, &crate::cleanup::choices(l, history))
}

/// `old_generations`, from the cleanup's choices.
fn old_ones(l: &Loaded, choices: &[Choice]) -> (u64, usize) {
    let links: std::collections::HashSet<&str> = older(choices).map(|c| c.link.as_str()).collect();
    if links.is_empty() {
        return (0, 0);
    }
    (crate::cleanup::frees(l, &links), links.len())
}

/// The older generations a cleanup may delete.
fn older(choices: &[Choice]) -> impl Iterator<Item = &Choice> {
    choices.iter().filter(|c| c.may_go() && c.older)
}

/// "4 in system, 4 in your profile. ", when they're in more than one.
fn old_by_profile(history: &[Profile], choices: &[Choice]) -> String {
    let mut by: Vec<(usize, usize)> = Vec::new();
    for c in older(choices) {
        match by.iter_mut().find(|(p, _)| *p == c.profile) {
            Some((_, n)) => *n += 1,
            None => by.push((c.profile, 1)),
        }
    }
    if by.len() < 2 {
        return String::new();
    }
    let parts: Vec<String> = by
        .iter()
        .map(|&(p, n)| format!("{n} in {}", history[p].name))
        .collect();
    format!("{}. ", crate::format::and_list(&parts))
}

/// How old a system's nixpkgs may be before it's worth a word.
const STALE_DAYS: u64 = 30;

pub fn insights(l: &Loaded, history: &[Profile]) -> Vec<Insight> {
    let a = &l.analysis;
    let mut out = Vec::new();
    let mut add = |level, title: String, detail: String, goto| {
        out.push(Insight {
            level,
            title,
            detail,
            goto,
        });
    };
    if let Some(e) = &l.roots_error {
        add(
            Level::Warn,
            "nix-trek couldn't read what Nix is keeping".into(),
            format!("Every \"kept\" and \"garbage\" number here is wrong until it can: {e}"),
            Goto::Space,
        );
        return out;
    }
    if l.system.reboot_pending {
        add(
            Level::Warn,
            "Restart to finish your last change".into(),
            "The kernel, its parameters or the boot files changed since this machine booted."
                .into(),
            Goto::Generations,
        );
    }
    // After `nixos-rebuild boot`: the update isn't running yet.
    for p in history {
        let Some(next) = p.current().filter(|g| g.starts_next) else {
            continue;
        };
        let running = match p.running() {
            Some(r) => format!("Until then it runs generation {}.", r.number),
            // `nixos-rebuild test`: tried, never made a generation.
            None => "What runs until then was only tried: it isn't a generation, and goes at \
                     the restart."
                .into(),
        };
        add(
            Level::Warn,
            format!("Generation {} starts at the next restart", next.number),
            running,
            Goto::Generations,
        );
    }
    if let Some(b) = l.system.boot.as_ref().filter(|b| b.nearly_full()) {
        add(
            Level::Warn,
            format!("{} is nearly full", b.path),
            match b.delete_unused(crate::commands::needs_sudo(&l.system)) {
                // GRUB: the menu can't be written again until these go.
                Some(cmd) => format!(
                    "{} left. Kernel files no generation uses take {}; until they go, \
                     writing the boot menu can fail, and with it a cleanup. To delete them: {cmd}",
                    bytes(b.free_bytes),
                    bytes(b.unused_bytes)
                ),
                None => format!(
                    "{} left, and a new kernel takes {}, so your next update could fail. \
                     Deleting old generations makes room.",
                    bytes(b.free_bytes),
                    bytes(b.kernel_bytes)
                ),
            },
            Goto::Cleanup,
        );
    }
    let ended = crate::update::running_release_ended(l, now());
    if let Some((release, when)) = &ended {
        add(
            Level::Warn,
            format!("{release} gets no more updates"),
            format!(
                "Its security fixes stopped {} ago. See what a newer release would change, \
                 before you move to it.",
                age(now().saturating_sub(*when))
            ),
            Goto::Update,
        );
    }
    // A cleanup deleted generations and didn't get to write the menu: it
    // still lists them, and they start only until Nix collects their files.
    let menu_owed = l.system.menu_behind;
    if menu_owed {
        add(
            Level::Warn,
            "The boot menu may list generations that were deleted".into(),
            "A cleanup didn't get to write it. Those entries start only until Nix collects \
             their files: a cleanup here brings the menu up to date first, a gc by itself \
             doesn't."
                .into(),
            Goto::Cleanup,
        );
    }
    if a.garbage_bytes > 0 {
        let biggest = a.biggest_garbage.first().map(|&p| {
            let size = l.snapshot.nar_size[p as usize];
            let (name, _) = package(l.snapshot.display_name(p));
            format!(" The biggest piece is {name}, {}.", bytes(size))
        });
        add(
            Level::Warn,
            format!("{} of garbage to clean up", bytes(a.garbage_bytes)),
            match menu_owed {
                false => format!(
                    "Nothing you're keeping needs it.{}",
                    biggest.unwrap_or_default()
                ),
                true => "Only the boot menu's old entries may still start from some of it.".into(),
            },
            Goto::Cleanup,
        );
    } else if a.garbage_paths > 0 {
        // Garbage that takes no room (empty files) is garbage all the same.
        add(
            Level::Info,
            format!(
                "{} to clean up",
                plural(a.garbage_paths as u64, "garbage path", "garbage paths")
            ),
            "Nothing you're keeping needs them, and they take no room.".into(),
            Goto::Cleanup,
        );
    } else {
        add(
            Level::Good,
            "Nothing to clean up".into(),
            "Everything in the store is needed by something.".into(),
            Goto::Space,
        );
    }
    // Worked out once: it looks at every generation's links.
    let choices = crate::cleanup::choices(l, history);
    let (old_bytes, old) = old_ones(l, &choices);
    if old > 0 {
        add(
            Level::Info,
            format!(
                "{} you could do without",
                plural(old as u64, "older generation", "older generations")
            ),
            format!(
                "{}Deleting {} frees {}.",
                old_by_profile(history, &choices),
                if old == 1 { "it" } else { "them all" },
                bytes(old_bytes)
            ),
            Goto::Generations,
        );
    }
    // An ended release says more than its age.
    if let Some(when) = crate::update::made_from(l, history).filter(|_| ended.is_none()) {
        let days = now().saturating_sub(when) / 86_400;
        if days >= STALE_DAYS {
            add(
                Level::Info,
                format!("Last updated {} ago", age(days * 86_400)),
                "See what an update would change, before you make it.".into(),
                Goto::Update,
            );
        }
    }
    // The one thing, generations aside, that holds the most by itself.
    let other = (0..a.holders.len())
        .filter(|&i| {
            let h = &a.holders[i];
            h.roots.iter().all(|&r| {
                let root = &l.roots[r];
                use crate::roots::RootKind::{BuildResult, DevShell};
                // Somebody else's project: no cleanup here takes it.
                let theirs = matches!(root.kind, BuildResult | DevShell)
                    && !crate::projects::removable(&root.link);
                generation_of(&root.kind).is_none()
                    && !root.current
                    && !theirs
                    && root.kind.category() != crate::roots::Category::RunningPrograms
            })
        })
        .max_by_key(|&i| a.holders[i].frees_alone_bytes)
        .filter(|&i| a.holders[i].frees_alone_bytes > 1 << 20);
    if let Some(i) = other {
        add(
            Level::Info,
            format!(
                "{} could go with one {}",
                bytes(a.holders[i].frees_alone_bytes),
                crate::report::singular(a.holders[i].category)
            ),
            format!("Nothing else needs it: {}.", describe_holder(l, i)),
            Goto::Frees(i),
        );
    }
    for p in history {
        let Some(now) = p.current().filter(|g| !g.starts_next) else {
            continue;
        };
        let booted = p.generations.iter().find(|g| g.booted);
        if let Some(b) = booted
            && p.generations.iter().all(|g| !(g.current && g.booted))
            && !l.system.reboot_pending
        {
            add(
                Level::Info,
                format!("This machine booted into generation {}", b.number),
                format!(
                    "You've since switched to generation {}. No restart needed.",
                    now.number
                ),
                Goto::Generations,
            );
        }
    }
    out.truncate(8);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_fixture_has_something_to_say() {
        let l = crate::fixture::loaded();
        let h = crate::history::history(&l);
        let all = insights(&l, &h);
        assert_eq!(all[0].goto, Goto::Cleanup);
        assert!(all[0].detail.contains("gcc"), "{all:?}");
        assert!(
            all.iter()
                .any(|i| i.title.contains("booted into generation 1")),
            "{all:?}"
        );
    }

    #[test]
    fn garbage_that_takes_no_room_is_still_offered() {
        let mut l = crate::fixture::loaded();
        assert!(l.analysis.garbage_paths > 0);
        l.analysis.garbage_bytes = 0;
        let h = crate::history::history(&l);
        let all = insights(&l, &h);
        assert!(
            !all.iter().any(|i| i.title == "Nothing to clean up"),
            "{all:?}"
        );
        assert!(
            all.iter()
                .any(|i| i.title.ends_with("garbage paths to clean up")),
            "{all:?}"
        );
    }

    #[test]
    fn a_generation_waiting_for_a_restart_is_no_switch() {
        let l = crate::fixture::after_boot();
        let h = crate::history::history(&l);
        let all = insights(&l, &h);
        let next = all
            .iter()
            .find(|i| i.title.contains("starts at the next restart"));
        let next = next.unwrap_or_else(|| panic!("{all:?}"));
        assert_eq!(next.title, "Generation 3 starts at the next restart");
        assert_eq!(next.detail, "Until then it runs generation 2.");
        assert!(
            !all.iter().any(|i| i.detail.contains("No restart needed")),
            "{all:?}"
        );
        // With the warnings, before what's only worth knowing.
        let mut warnings = all.iter().take_while(|i| i.level == Level::Warn);
        assert!(warnings.any(|i| i.title.contains("starts at")), "{all:?}");
    }

    #[test]
    fn an_ended_release_is_said_at_home() {
        let mut l = crate::fixture::loaded();
        let h = crate::history::history(&l);
        let store = |n: &str| format!("/nix/store/{}-{n}", "b".repeat(32));
        l.system.current_system = Some(store("nixos-system-pc-20.11.20210101.c555305"));
        let all = insights(&l, &h);
        let ended = all.iter().find(|i| i.goto == Goto::Update);
        let ended = ended.unwrap_or_else(|| panic!("{all:?}"));
        assert_eq!(ended.title, "NixOS 20.11 gets no more updates");
        assert_eq!(ended.level, Level::Warn);
        // Its age goes without saying.
        assert!(!all.iter().any(|i| i.title.starts_with("Last updated")));
        // Not before its end, nor for unstable.
        let day = |d: &str| crate::update::days_from(d).unwrap() * 86_400;
        let mut at = |name: &str, now: u64| {
            l.system.current_system = Some(store(name));
            crate::update::running_release_ended(&l, now)
        };
        let channel = "nixos-system-nixos-25.11.12484.b6018f87da91";
        assert_eq!(at(channel, day("20260601")), None);
        let (release, _) = at(channel, day("20260801")).unwrap();
        assert_eq!(release, "NixOS 25.11");
        assert_eq!(
            at("nixos-system-pc-26.05pre904683.c555305", day("20300101")),
            None
        );
        // Still supported or not, the release has its name.
        l.system.current_system = Some(store(channel));
        assert_eq!(
            crate::update::running_release(&l).as_deref(),
            Some("NixOS 25.11")
        );
    }

    #[test]
    fn old_generations_cost_what_only_they_keep() {
        // The others are running or booted: they can't go.
        let l = crate::fixture::with_old_generation();
        let h = crate::history::history(&l);
        let (cost, n) = old_generations(&l, &h);
        assert_eq!(n, 1);
        let old = l
            .analysis
            .holders
            .iter()
            .find(|h| l.snapshot.display_name(h.target) == "python3-3.13.12")
            .unwrap();
        assert_eq!(cost, old.frees_alone_bytes);
    }

    #[test]
    fn a_generation_newer_than_the_one_in_use_isnt_older() {
        // Back at 2, with 3 and 4 newer: only 0 counts (1 was booted).
        let l = crate::fixture::rolled_back();
        let h = crate::history::history(&l);
        assert_eq!(old_generations(&l, &h).1, 1);
        // Two to go back to (0 and 1); the newer two don't count.
        let system = h.iter().find(|p| p.name == "system").unwrap();
        assert_eq!(system.older(), 2);
    }

    #[test]
    fn other_peoples_generations_arent_counted() {
        let l = crate::fixture::with_root_at("/nix/var/nix/profiles/per-user/bob/profile-3-link");
        let h = crate::history::history(&l);
        assert_eq!(old_generations(&l, &h), (0, 0));
    }

    #[test]
    fn an_older_generation_started_from_the_menu_isnt_a_switch() {
        let l = crate::fixture::started_older_from_the_menu();
        let h = crate::history::history(&l);
        let said: Vec<String> = insights(&l, &h)
            .iter()
            .map(|i| format!("{} {}", i.title, i.detail))
            .collect();
        assert!(said.iter().all(|s| !s.contains("switched")), "{said:#?}");
        assert!(
            said.iter()
                .any(|s| s.contains("Generation 2 starts at the next restart")
                    && s.contains("runs generation 1")),
            "{said:#?}"
        );
    }

    #[test]
    fn a_boot_menu_left_behind_is_said() {
        let mut l = crate::fixture::loaded();
        let h = crate::history::history(&l);
        let said = |l: &Loaded| -> Vec<String> {
            insights(l, &h)
                .iter()
                .map(|i| format!("{} {}", i.title, i.detail))
                .collect()
        };
        assert!(said(&l).iter().all(|s| !s.contains("boot menu")));
        l.system.menu_behind = true;
        let all = said(&l);
        assert!(
            all.iter().any(|s| s.starts_with("The boot menu may list")),
            "{all:#?}"
        );
        assert!(
            all.iter()
                .any(|s| s.contains("old entries may still start")),
            "{all:#?}"
        );
    }

    /// What only shows on some machines is said there: a restart to
    /// finish, a /boot nearly full, older generations and where they are.
    #[test]
    fn what_the_machine_is_in_the_middle_of_is_said() {
        let said = |l: &Loaded| -> Vec<String> {
            let h = crate::history::history(l);
            (insights(l, &h).iter())
                .map(|i| format!("{} {}", i.title, i.detail))
                .collect()
        };
        let has = |l: &Loaded, what: &str| said(l).iter().any(|s| s.contains(what));
        let mut l = crate::fixture::with_old_generation();
        assert!(!has(&l, "Restart to finish") && !has(&l, "nearly full"));
        assert!(has(&l, "1 older generation you could do without"));
        l.system.reboot_pending = true;
        assert!(has(&l, "Restart to finish your last change"));
        let boot = |free_bytes| crate::system::Boot {
            path: "/boot".into(),
            free_bytes,
            kernel_bytes: 100 << 20,
            unused: vec![],
            unused_bytes: 0,
        };
        l.system.boot = Some(boot(1 << 30));
        assert!(!has(&l, "nearly full"));
        l.system.boot = Some(boot(120 << 20));
        assert!(has(&l, "/boot is nearly full"), "{:#?}", said(&l));
        // None at all: no line, not "0 older generations".
        let none =
            crate::fixture::with_root_at("/nix/var/nix/profiles/per-user/bob/profile-3-link");
        assert!(!has(&none, "older generation"), "{:#?}", said(&none));
    }
}
