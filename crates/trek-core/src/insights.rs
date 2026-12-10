//! "Worth knowing": what a person would want pointed out about this
//! machine, in plain sentences, the most important first.

use crate::format::{bytes, plural};
use crate::graph::Marks;
use crate::history::{Profile, package};
use crate::load::Loaded;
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
    Dead,
    Generations,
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
        for &r in &h.roots {
            let root = &l.roots[r];
            // Another user's may be the one they use: no knowing.
            if generation_of(&root.kind).is_some()
                && !root.current
                && !crate::roots::private(&root.link)
            {
                old += 1;
            } else {
                stays = true;
            }
        }
        if stays {
            keep.push(h.target);
        }
    }
    let mut kept = 0u64;
    Marks::new(l.snapshot.len()).reach(&a.gc, &keep, |v| {
        kept += l.snapshot.nar_size[v as usize];
    });
    (a.live_bytes.saturating_sub(kept), old)
}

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
            format!("Every \"kept\" and \"dead\" number here is wrong until it can: {e}"),
            Goto::Space,
        );
        return out;
    }
    if l.system.reboot_pending() {
        add(
            Level::Warn,
            "Restart to finish your last change".into(),
            "The kernel or boot files changed since this machine started.".into(),
            Goto::Generations,
        );
    }
    if a.dead_bytes > 0 {
        let biggest = a.biggest_dead.first().map(|&p| {
            let size = l.snapshot.nar_size[p as usize];
            let (name, _) = package(l.snapshot.display_name(p));
            format!(" The biggest piece is {name}, {}.", bytes(size))
        });
        add(
            Level::Warn,
            format!("{} can be cleaned up", bytes(a.dead_bytes)),
            format!(
                "Nothing you're keeping needs it.{}",
                biggest.unwrap_or_default()
            ),
            Goto::Dead,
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
                "{} to go back to",
                plural(old as u64, "older generation", "older generations")
            ),
            format!("Keeping them costs {}.", bytes(old_bytes)),
            Goto::Generations,
        );
    }
    // The one thing, generations aside, that holds the most by itself.
    let other = (0..a.holders.len())
        .filter(|&i| {
            let h = &a.holders[i];
            h.roots.iter().all(|&r| {
                let root = &l.roots[r];
                generation_of(&root.kind).is_none()
                    && !root.current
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
        let booted = p.generations.iter().find(|g| g.booted);
        if let Some(b) = booted
            && p.generations.iter().all(|g| !(g.current && g.booted))
            && !l.system.reboot_pending()
        {
            add(
                Level::Info,
                format!("This machine started in generation {}", b.number),
                format!("It has switched to {} since.", now.number),
                Goto::Generations,
            );
        }
    }
    for p in history {
        for g in &p.generations {
            if let Some(same) = g.same_as {
                add(
                    Level::Info,
                    format!(
                        "{} generations {same} and {} are identical",
                        capital(&p.name),
                        g.number
                    ),
                    "They share everything, so keeping both costs nothing.".into(),
                    Goto::Generations,
                );
            }
        }
    }
    out.truncate(8);
    out
}

fn capital(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().chain(c).collect(),
        None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_fixture_has_something_to_say() {
        let l = crate::fixture::loaded();
        let h = crate::history::history(&l);
        let all = insights(&l, &h);
        assert_eq!(all[0].goto, Goto::Dead);
        assert!(all[0].detail.contains("gcc"), "{all:?}");
        assert!(
            all.iter()
                .any(|i| i.title.contains("started in generation 1")),
            "{all:?}"
        );
    }

    #[test]
    fn old_generations_cost_what_only_they_keep() {
        // Nothing is marked current by a profile link here, so drop every
        // generation that no other root holds: your profile's.
        let l = crate::fixture::loaded();
        let (cost, n) = old_generations(&l);
        assert_eq!(n, 3);
        let yours = l
            .analysis
            .holders
            .iter()
            .find(|h| l.snapshot.display_name(h.target) == "user-environment")
            .unwrap();
        assert_eq!(cost, yours.frees_alone_bytes);
    }
}
