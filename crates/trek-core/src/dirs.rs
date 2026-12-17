//! The folders nix-trek reads settings from and keeps its cache in, and
//! `~/` in paths people type.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// An XDG base folder: `$var`, else `$HOME/<under_home>`. Only an absolute
/// folder counts (as the XDG spec says): an empty or relative one would
/// read or write files wherever nix-trek happens to be started.
pub fn xdg(var: &str, under_home: &str) -> Option<PathBuf> {
    pick(std::env::var_os(var), std::env::var_os("HOME"), under_home)
}

fn pick(xdg: Option<OsString>, home: Option<OsString>, under_home: &str) -> Option<PathBuf> {
    let absolute = |v: OsString| Some(PathBuf::from(v)).filter(|p| p.is_absolute());
    xdg.and_then(absolute)
        .or_else(|| home.and_then(absolute).map(|h| h.join(under_home)))
}

/// A path a person typed, with a leading `~/` meaning their home folder.
/// `None` when it starts with `~/` but there is no `$HOME` to put there.
pub fn expand_home(path: &str) -> Option<PathBuf> {
    expand(path, std::env::var_os("HOME"))
}

fn expand(path: &str, home: Option<OsString>) -> Option<PathBuf> {
    match path.strip_prefix("~/") {
        Some(rest) => Some(PathBuf::from(home?).join(rest)),
        None => Some(PathBuf::from(path)),
    }
}

/// Writes `file` whole or not at all: `write` fills `part`, a file beside
/// it, which is then moved into place, so a reader never sees it half
/// written. If either step fails, `part` is removed, not left behind.
pub fn write_whole(
    part: &Path,
    file: &Path,
    write: impl FnOnce(&Path) -> std::io::Result<()>,
) -> std::io::Result<()> {
    let done = write(part).and_then(|()| std::fs::rename(part, file));
    if done.is_err() {
        let _ = std::fs::remove_file(part);
    }
    done
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_write_that_fails_leaves_nothing_behind() {
        let dir = std::env::temp_dir().join(format!("trek-whole-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("taken/full")).unwrap();
        let part = dir.join("f.part");
        // The move fails: a folder that isn't empty is where it would go.
        let to_a_folder = write_whole(&part, &dir.join("taken"), |p| std::fs::write(p, "x"));
        assert!(to_a_folder.is_err());
        assert!(!part.exists());
        // The write fails half way.
        let half = write_whole(&part, &dir.join("f"), |p| {
            std::fs::write(p, "half")?;
            Err(std::io::Error::other("disk full"))
        });
        assert!(half.is_err() && !part.exists() && !dir.join("f").exists());
        // And when all goes well, the file is there and the part isn't.
        write_whole(&part, &dir.join("f"), |p| std::fs::write(p, "whole")).unwrap();
        assert_eq!(std::fs::read_to_string(dir.join("f")).unwrap(), "whole");
        assert!(!part.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_folder_is_never_relative() {
        let f = |x: Option<&str>, h: Option<&str>| {
            pick(x.map(Into::into), h.map(Into::into), ".config")
        };
        let dir = |p: &str| Some(PathBuf::from(p));
        assert_eq!(f(Some("/x"), Some("/h")), dir("/x"));
        assert_eq!(f(None, Some("/h")), dir("/h/.config"));
        assert_eq!(f(Some(""), Some("/h")), dir("/h/.config"));
        assert_eq!(f(Some("rel"), Some("/h")), dir("/h/.config"));
        assert_eq!(f(None, Some("")), None);
        assert_eq!(f(Some(""), Some("rel")), None);
        assert_eq!(f(None, None), None);
    }

    #[test]
    fn a_tilde_is_the_home_folder() {
        let f = |p: &str, h: Option<&str>| expand(p, h.map(Into::into));
        let dir = |p: &str| Some(PathBuf::from(p));
        assert_eq!(f("~/nixos", Some("/h")), dir("/h/nixos"));
        assert_eq!(f("~/nixos", None), None);
        assert_eq!(f("/etc/nixos", None), dir("/etc/nixos"));
        // Only `~/`: `~bob/x` and `x/~/y` are left as they are.
        assert_eq!(f("~bob/x", Some("/h")), dir("~bob/x"));
        assert_eq!(f("x/~/y", Some("/h")), dir("x/~/y"));
    }
}
