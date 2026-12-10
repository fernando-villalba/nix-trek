//! The Nix command behind each answer, ready to copy.
//!
//! Rules (DESIGN.md, "Rules for the commands we show"):
//! 1. New CLI first; the old one only when the new one cannot do the job,
//!    and then say so.
//! 2. Runnable here: if the user's config lacks `nix-command`, add
//!    `--extra-experimental-features nix-command`.
//! 3. An equivalent, not what we ran: nix-trek reads the database.
//! 4. A pipeline when no single command exists, said plainly.

use serde::Serialize;

use crate::system::System;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Shown {
    /// The command line, or `None` when Nix has no way to answer this.
    pub command: Option<String>,
    /// Said next to the command: why it is the old CLI, a pipeline, or absent.
    pub note: Option<&'static str>,
}

pub const NOTE_OLD_ONLY: &str = "old CLI: the new `nix` command has no equivalent";
pub const NOTE_PIPELINE: &str = "no single Nix command; this is the pipeline";
pub const NOTE_NONE: &str =
    "no Nix command answers this; nix-trek works it out from the reference graph";

fn nix(sys: &System) -> &'static str {
    if sys.nix_command_enabled {
        "nix"
    } else {
        "nix --extra-experimental-features nix-command"
    }
}

fn quote(path: &str) -> String {
    if path
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || "/._-+=:@".contains(c))
    {
        path.to_string()
    } else {
        format!("'{}'", path.replace('\'', "'\\''"))
    }
}

fn cmd(command: String, note: Option<&'static str>) -> Shown {
    Shown {
        command: Some(command),
        note,
    }
}

/// The store's total size.
pub fn store_total(sys: &System) -> Shown {
    cmd(
        format!(
            "{} path-info --all -s | awk '{{s+=$2}} END {{print s}}'",
            nix(sys)
        ),
        Some(NOTE_PIPELINE),
    )
}

/// The paths gc would delete.
pub fn dead() -> Shown {
    cmd(
        "nix-store --gc --print-dead".into(),
        Some("old CLI: `nix store gc --dry-run` only prints a count"),
    )
}

/// Every GC root.
pub fn roots() -> Shown {
    cmd("nix-store --gc --print-roots".into(), Some(NOTE_OLD_ONLY))
}

/// A path's closure, with sizes.
pub fn closure(sys: &System, path: &str) -> Shown {
    cmd(format!("{} path-info -rSh {}", nix(sys), quote(path)), None)
}

/// Which roots keep a path alive.
pub fn roots_of(path: &str) -> Shown {
    cmd(
        format!("nix-store --query --roots {}", quote(path)),
        Some(NOTE_OLD_ONLY),
    )
}

/// The paths that refer to a path directly.
pub fn referrers(path: &str) -> Shown {
    cmd(
        format!("nix-store --query --referrers {}", quote(path)),
        Some(NOTE_OLD_ONLY),
    )
}

/// Space held only by one kind of root, shared space, frees-alone.
pub fn computed() -> Shown {
    Shown {
        command: None,
        note: Some(NOTE_NONE),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sys(enabled: bool) -> System {
        System {
            os: "linux".into(),
            nixos: false,
            nix_version: None,
            nix_command_enabled: enabled,
            keep_derivations: true,
            keep_outputs: false,
            auto_optimise_store: false,
            is_root: false,
            current_system: None,
            booted_system: None,
            notes: vec![],
        }
    }

    #[test]
    fn adds_the_feature_flag_when_needed() {
        let p = "/nix/store/abc-hello";
        assert_eq!(
            closure(&sys(true), p).command.unwrap(),
            "nix path-info -rSh /nix/store/abc-hello"
        );
        assert_eq!(
            closure(&sys(false), p).command.unwrap(),
            "nix --extra-experimental-features nix-command path-info -rSh /nix/store/abc-hello"
        );
    }

    #[test]
    fn quotes_unusual_paths() {
        assert_eq!(
            roots_of("/home/a b/result").command.unwrap(),
            "nix-store --query --roots '/home/a b/result'"
        );
    }
}
