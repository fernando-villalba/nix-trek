//! What a package in the store is for, in nixpkgs' words.
//!
//! Nothing in the store says it: a description is in a package's recipe,
//! read when it's built and gone after. The list of nixpkgs the search
//! downloads has every package's (`nixpkgs.rs`), so a store path is
//! matched to it by name and version. Only the descriptions of names in
//! the store are kept, read off the file a line at a time: the whole list
//! is 12 MB, and the app's memory budget has no room for it until a
//! search needs it (then they're taken from that copy: `from_packages`).

use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::io::BufRead;

/// The descriptions of the names in a store, from the list of nixpkgs.
#[derive(Debug, Default)]
pub struct Descriptions {
    /// Which nixpkgs the list describes: "nixos-25.11".
    channel: String,
    by_name: HashMap<String, Vec<Entry>>,
}

#[derive(Debug)]
struct Entry {
    attr: String,
    version: String,
    text: String,
}

/// What nixpkgs says a store path is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Description {
    pub text: String,
    /// Which nixpkgs said it: "nixos-25.11".
    pub channel: String,
    /// "exact": the same name and version; "name": the same name, another
    /// version (`version` is the one described).
    #[serde(rename = "match")]
    pub matched: &'static str,
    pub version: String,
    /// The package it was said of: `ripgrep`, `haskellPackages.ghc`.
    pub attr: String,
}

impl Descriptions {
    /// Reads the downloaded list, keeping the names `wanted` asks for.
    /// `None` when there's no list, or it isn't one.
    pub fn read(wanted: impl Fn(&str) -> bool) -> Option<Descriptions> {
        let file = std::fs::File::open(crate::nixpkgs::list_file()?).ok()?;
        Descriptions::from_lines(std::io::BufReader::new(file), wanted)
    }

    /// `read`, of any text the list's shape.
    pub fn from_lines(
        mut text: impl BufRead,
        wanted: impl Fn(&str) -> bool,
    ) -> Option<Descriptions> {
        let mut line = Vec::new();
        text.read_until(b'\n', &mut line).ok()?;
        let head = String::from_utf8_lossy(&line).into_owned();
        let mut h = head.trim_end().split('\t');
        if h.next()? != crate::nixpkgs::MAGIC {
            return None;
        }
        let mut d = Descriptions {
            channel: crate::roots::printable(h.next().unwrap_or("")),
            ..Descriptions::default()
        };
        // By bytes: a line that isn't UTF-8 is read as well as it can be,
        // not the end of the rest.
        loop {
            line.clear();
            if text.read_until(b'\n', &mut line).map_or(true, |n| n == 0) {
                break;
            }
            let l = String::from_utf8_lossy(&line);
            d.take(
                &crate::nixpkgs::Package::parse(l.trim_end_matches('\n')),
                &wanted,
            );
        }
        Some(d)
    }

    /// `read`, of a list already read for the search: not twice.
    pub fn from_packages(
        list: &crate::nixpkgs::Packages,
        wanted: impl Fn(&str) -> bool,
    ) -> Descriptions {
        let mut d = Descriptions {
            channel: crate::roots::printable(&list.channel),
            ..Descriptions::default()
        };
        for i in 0..list.len() {
            d.take(&list.get(i), &wanted);
        }
        d
    }

    fn take(&mut self, p: &crate::nixpkgs::Package, wanted: &impl Fn(&str) -> bool) {
        if p.about.is_empty() || !wanted(p.name) {
            return;
        }
        // Read off a file in your home: it may have been changed.
        let clean = |s: &str| {
            let words: Vec<&str> = s.split_whitespace().collect();
            crate::roots::printable(&words.join(" "))
        };
        self.by_name
            .entry(p.name.to_string())
            .or_default()
            .push(Entry {
                attr: clean(p.attr),
                version: clean(p.version),
                text: clean(p.about),
            });
    }

    /// What nixpkgs says `base` (`<hash>-man-db-2.13.1`, or without the
    /// hash) is: the package of its name and version, else of its name at
    /// another version, the newest. An output (`-man`, `-doc`) is its
    /// package's. Of several packages, the one by itself (the shortest
    /// name: `ghc`, not `haskellPackages.ghc`). Nothing for what's only
    /// named after a package (its source, a bundle: `package_version`),
    /// nor a path with no version in its name (a hook, a unit file): such
    /// names are too plain to be sure of.
    pub fn of(&self, base: &str) -> Option<Description> {
        let (name, version) = name_and_version(base)?;
        let all = self.by_name.get(name)?;
        let top = |e: &&Entry| (e.attr.len(), e.attr.clone());
        let version = without_output(version);
        let exact = all.iter().filter(|e| e.version == version).min_by_key(top);
        // Another version only of what's surely the package, not something
        // named after it (`package_version`).
        if exact.is_none() {
            package_version(version)?;
        }
        let (e, matched) = match exact {
            Some(e) => (e, "exact"),
            None => {
                let newest = all
                    .iter()
                    .max_by(|a, b| crate::history::compare_versions(&a.version, &b.version))?;
                let same = all.iter().filter(|e| e.version == newest.version);
                (same.min_by_key(top)?, "name")
            }
        };
        Some(Description {
            text: e.text.clone(),
            channel: self.channel.clone(),
            matched,
            version: e.version.clone(),
            attr: e.attr.clone(),
        })
    }
}

impl Description {
    /// The words, and for another version, which one they were said of:
    /// "Unicode string library (described for 1.4.1)".
    pub fn said(&self) -> String {
        match self.matched {
            "exact" => self.text.clone(),
            _ => format!("{} (described for {})", self.text, self.version),
        }
    }
}

/// The names a store's paths are packages of, to `read` only those.
pub fn names_in(bases: impl Iterator<Item = impl AsRef<str>>) -> HashSet<String> {
    bases
        .filter_map(|b| name_and_version(b.as_ref()).map(|(n, _)| n.to_string()))
        .collect()
}

/// A store name as Nix splits it (`parseDrvName`): the name ends at the
/// first `-` not followed by a letter. `man-db-2.13.1-doc` is
/// `("man-db", "2.13.1-doc")`. `None` without a version, or for a `.drv`.
pub fn name_and_version(base: &str) -> Option<(&str, &str)> {
    let name = crate::store::name_of(base);
    if name.ends_with(".drv") {
        return None;
    }
    let at = name
        .char_indices()
        .find(|&(i, c)| {
            c == '-'
                && name[i + 1..]
                    .chars()
                    .next()
                    .is_some_and(|n| !n.is_alphabetic())
        })
        .map(|(i, _)| i)?;
    let version = &name[at + 1..];
    (!name[..at].is_empty() && !version.is_empty()).then(|| (&name[..at], version))
}

/// The outputs a package's paths are named with: `man-db-2.13.1-doc`.
const OUTPUTS: &[&str] = &[
    "bin", "dev", "devdoc", "doc", "info", "lib", "man", "out", "static", "terminfo", "debug",
    "data", "modules", "py", "fish", "zsh",
];

/// A store name's version without an output after it: `2.13.1-doc` is
/// `2.13.1`.
fn without_output(version: &str) -> &str {
    match version.rsplit_once('-') {
        Some((v, out)) if OUTPUTS.contains(&out) => v,
        _ => version,
    }
}

/// `v`, if it's surely a package's version, to stand for another version
/// of it. `None` for what's named after a package: its source
/// (`1.3.1.tar.gz`), a patch, or a word after a `-` (`15.1.0-vendor`,
/// `1.0-go-modules`). A version nixpkgs has as it is (`0-unstable-…`)
/// matches before this is asked.
fn package_version(v: &str) -> Option<&str> {
    let made = [
        ".tar", ".zip", ".tgz", ".gz", ".xz", ".bz2", ".zst", ".patch", ".diff", ".deb", ".rpm",
        ".jar", ".gem", ".whl", ".crate",
    ];
    let word = v
        .split('-')
        .skip(1)
        .any(|part| part.starts_with(char::is_alphabetic));
    (!word && !made.iter().any(|m| v.contains(m))).then_some(v)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(lines: &[&str]) -> Descriptions {
        let mut text = format!(
            "{}\tnixos-25.11\t0\tcommands\tstamp\n",
            crate::nixpkgs::MAGIC
        );
        for l in lines {
            text.push_str(l);
            text.push('\n');
        }
        Descriptions::from_lines(text.as_bytes(), |_| true).unwrap()
    }

    const HASH: &str = "fdic5zajkhccd3qwlhilnpxrbdqgxf1y-";

    #[test]
    fn a_store_name_splits_as_nix_splits_it() {
        assert_eq!(
            name_and_version("man-db-2.13.1"),
            Some(("man-db", "2.13.1"))
        );
        assert_eq!(
            name_and_version(&format!("{HASH}man-db-2.13.1-doc")),
            Some(("man-db", "2.13.1-doc"))
        );
        assert_eq!(
            name_and_version("python3.13-requests-2.32.3"),
            Some(("python3.13-requests", "2.32.3"))
        );
        assert_eq!(name_and_version("source"), None);
        assert_eq!(name_and_version("unit-dbus.service"), None);
        assert_eq!(name_and_version("hello-2.12.drv"), None);
        assert_eq!(name_and_version("-1.0"), None);
    }

    #[test]
    fn a_path_is_described_by_its_package() {
        let d = list(&[
            "man-db\tman-db\t2.13.1\tman\t\t\tImplementation of the standard Unix documentation system",
            "ghc\tghc\t9.12.2\tghc\t\t\tGlasgow Haskell Compiler",
            "haskellPackages.ghc\tghc\t9.12.2\t\t\t\tThe GHC API",
            "libunistring\tlibunistring\t1.4.1\t\t\t\tUnicode string library",
            "libunistring_old\tlibunistring\t1.2\t\t\t\tAn older one",
            "nodesc\tnodesc\t1.0\t\t\t\t",
        ]);
        let man = d.of(&format!("{HASH}man-db-2.13.1")).unwrap();
        assert_eq!(
            (man.text.as_str(), man.matched, man.channel.as_str()),
            (
                "Implementation of the standard Unix documentation system",
                "exact",
                "nixos-25.11"
            )
        );
        // An output is its package's.
        assert_eq!(d.of("man-db-2.13.1-doc").unwrap().matched, "exact");
        // Of two, the package by itself.
        assert_eq!(d.of("ghc-9.12.2").unwrap().attr, "ghc");
        // Another version: the newest nixpkgs has, said to be so.
        let lib = d.of("libunistring-1.3").unwrap();
        assert_eq!((lib.matched, lib.version.as_str()), ("name", "1.4.1"));
        assert_eq!(lib.text, "Unicode string library");
        assert_eq!(lib.said(), "Unicode string library (described for 1.4.1)");
        assert_eq!(man.said(), man.text);
        // What's named after a package isn't it: its source, a bundle.
        let zlib = list(&["zlib\tzlib\t1.3.1\t\t\t\tLossless data-compression library"]);
        for not in [
            "zlib-1.3.1.tar.gz",
            "zlib-1.3.1-vendor",
            "zlib-1.3.1-go-modules",
            "zlib-1.3.1-beta",
            "zlib-1.3.1.patch",
        ] {
            assert_eq!(zlib.of(not), None, "{not}");
        }
        assert_eq!(zlib.of("zlib-1.3.1-dev").unwrap().matched, "exact");
        // A version with words in it that nixpkgs has as it is.
        let snapshot = list(&["foo\tfoo\t0-unstable-2024-05-01\t\t\t\tA snapshot"]);
        assert_eq!(
            snapshot.of("foo-0-unstable-2024-05-01").unwrap().matched,
            "exact"
        );
        assert_eq!(snapshot.of("foo-0-unstable-2024-05-01-vendor"), None);
        // A line that isn't UTF-8 is one line, not the end of the list.
        let mut bytes =
            format!("{}\tnixos-25.11\t0\t\tstamp\n", crate::nixpkgs::MAGIC).into_bytes();
        bytes.extend(b"bad\tbad\t1\t\t\t\t\xff\xfe\n");
        bytes.extend(b"zlib\tzlib\t1.3.1\t\t\t\tLossless data-compression library\n");
        let after = Descriptions::from_lines(&bytes[..], |_| true).unwrap();
        assert!(after.of("zlib-1.3.1").is_some());
        // Nothing to say, or no package of that name.
        assert_eq!(d.of("nodesc-1.0"), None);
        assert_eq!(d.of("nixos-option"), None);
        assert_eq!(d.of("ripgrep-15.1.0"), None);
    }

    #[test]
    fn only_the_names_asked_for_are_kept_and_what_is_kept_is_plain() {
        let text = format!(
            "{}\tnixos-25.11\t0\t\tstamp\nripgrep\tripgrep\t15.1.0\t\t\t\tFast \u{1b}[31mgrep\u{7}  search\nhello\thello\t2.12\t\t\t\tSays hello\n",
            crate::nixpkgs::MAGIC
        );
        let d = Descriptions::from_lines(text.as_bytes(), |n| n == "ripgrep").unwrap();
        assert_eq!(d.by_name.len(), 1);
        let rg = d.of("ripgrep-15.1.0").unwrap();
        assert!(crate::fuzz::safe_to_print(&rg.text), "{:?}", rg.text);
        assert_eq!(rg.text, "Fast ?[31mgrep? search");
        // Not a list at all.
        assert!(Descriptions::from_lines("hello\n".as_bytes(), |_| true).is_none());
    }

    #[test]
    fn a_list_read_off_the_disk_is_taken_as_it_comes() {
        let good = format!(
            "{}\tnixos-25.11\t0\t\tstamp\nman-db\tman-db\t2.13.1\tman\t\t\tUnix manuals\n",
            crate::nixpkgs::MAGIC
        );
        let pieces = [
            "\t",
            "\n",
            "-",
            "\u{1b}[2J",
            "\u{202e}",
            "é",
            "9.9",
            " ",
            "",
        ];
        let mut rng = crate::fuzz::Rng::new(7);
        crate::fuzz::within(10, "reading mangled lists", || {
            for _ in 0..3000 {
                let text = rng.mutate(&good, &pieces);
                let Some(d) = Descriptions::from_lines(text.as_bytes(), |_| true) else {
                    continue;
                };
                for base in ["man-db-2.13.1", "man-db-1", &rng.text(&pieces, 12)] {
                    if let Some(said) = d.of(base) {
                        assert!(crate::fuzz::safe_to_print(&said.text), "{said:?}");
                        assert!(crate::fuzz::safe_to_print(&said.channel), "{said:?}");
                    }
                }
            }
        });
    }

    #[test]
    fn names_come_from_the_store() {
        let names = names_in(
            [
                format!("{HASH}man-db-2.13.1"),
                "source".into(),
                "x-1.drv".into(),
            ]
            .iter(),
        );
        assert_eq!(names, HashSet::from(["man-db".to_string()]));
    }
}
