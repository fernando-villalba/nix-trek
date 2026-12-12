//! Home's "status": what a person would want pointed out about this
//! machine, in plain sentences, the most important first.

use crate::format::{age, bytes, plural};
use crate::graph::Marks;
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

/// What a cleanup would free once every generation but the current one of
/// each profile is gone, over what it would free today; and how many
/// generations that is.
pub fn old_generations(l: &Loaded) -> (u64, usize) {
    let a = &l.analysis;
    let mut old = 0;
    let mut keep = Vec::new();
    for h in &a.holders {
        let mut stays = false;
        let mut may_go = 0;
        for &r in &h.roots {
            let root = &l.roots[r];
            // Another user's may be the one they use: no knowing.
            if generation_of(&root.kind).is_some()
                && !root.current
                && !crate::roots::private(&root.link)
            {
                may_go += 1;
            } else {
                stays = true;
            }
        }
        match stays {
            true => keep.push(h.target),
            false => old += may_go,
        }
    }
    let mut kept = 0u64;
    Marks::new(l.snapshot.len()).reach(&a.gc, &keep, |v| {
        kept += l.snapshot.nar_size[v as usize];
    });
    (a.live_bytes.saturating_sub(kept), old)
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
    if let Some(b) = l.system.boot.as_ref().filter(|b| b.nearly_full()) {
        add(
            Level::Warn,
            format!("{} is nearly full", b.path),
            format!(
                "{} left, and a new kernel takes {}, so your next update could fail. Deleting \
                 old generations makes room.",
                bytes(b.free_bytes),
                bytes(b.kernel_bytes)
            ),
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
            format!(
                "Nothing you're keeping needs it.{}",
                biggest.unwrap_or_default()
            ),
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
    let (old_bytes, old) = old_generations(l);
    if old > 0 {
        add(
            Level::Info,
            format!(
                "{} you could do without",
                plural(old as u64, "older generation", "older generations")
            ),
            format!(
                "Deleting {} frees {}.",
                if old == 1 { "it" } else { "them all" },
                bytes(old_bytes)
            ),
            Goto::Generations,
        );
    }
    if let Some(when) = crate::update::made_from(l, history) {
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
        let Some(now) = p.current() else { continue };
        if now.starts_next {
            let running = match p.running() {
                Some(r) => format!("Until then it runs generation {}.", r.number),
                // `nixos-rebuild test`: tried, never made a generation.
                None => "What runs until then was only tried: it isn't a generation, and goes \
                         at the restart."
                    .into(),
            };
            add(
                Level::Warn,
                format!("Generation {} starts at the next restart", now.number),
                running,
                Goto::Generations,
            );
            continue;
        }
        let booted = p.generations.iter().find(|g| g.booted);
        if let Some(b) = booted
            && p.generations.iter().all(|g| !(g.current && g.booted))
            && !l.system.reboot_pending
        {
            add(
                Level::Info,
                format!("This machine booted into generation {}", b.number),
                format!(
                    "You've switched to {} since. No restart needed.",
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
    }

    #[test]
    fn old_generations_cost_what_only_they_keep() {
        // Nothing is marked current by a profile link here, so drop every
        // generation that no other root holds: your profile's.
        let l = crate::fixture::loaded();
        let (cost, n) = old_generations(&l);
        // The others are running or booted: they can't go.
        assert_eq!(n, 1);
        let yours = l
            .analysis
            .holders
            .iter()
            .find(|h| l.snapshot.display_name(h.target) == "user-environment")
            .unwrap();
        assert_eq!(cost, yours.frees_alone_bytes);
    }
}
