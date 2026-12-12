//! The folders nix-trek reads settings from and keeps its cache in.

use std::ffi::OsString;
use std::path::PathBuf;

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

#[cfg(test)]
mod tests {
    use super::*;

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
}
