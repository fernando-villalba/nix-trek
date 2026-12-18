//! What a flake is made from: its inputs, as `flake.lock` has them. Nothing
//! is asked of Nix or of anybody else.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use serde::Serialize;
use serde_json::Value as Json;

use crate::installed::Config;
use crate::roots::printable;
use crate::update::days_from;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Flake {
    /// The folder of its flake.nix.
    pub dir: PathBuf,
    pub inputs: Vec<Input>,
    /// What there is more than one version of.
    pub copies: Vec<Copies>,
    /// Why there are no inputs to show.
    pub problem: Option<String>,
    /// What's in flake.nix.
    #[serde(skip)]
    pub text: String,
    #[serde(skip)]
    changed: [Option<SystemTime>; 2],
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Input {
    pub name: String,
    /// "github:NixOS/nixpkgs".
    pub from: String,
    /// "nixos-unstable".
    pub branch: Option<String>,
    pub revision: Option<String>,
    /// When that version was made (Unix seconds).
    pub date: Option<u64>,
    /// flake.nix says which commit.
    pub pinned: bool,
    /// What it needs itself.
    pub needs: Vec<Need>,
    /// Where flake.nix says so.
    pub line: Option<u32>,
    /// What's wrong with it, if anything.
    pub worry: Option<Worry>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Need {
    pub name: String,
    /// It makes do with this one of yours.
    pub follows: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Worry {
    /// A NixOS release that gets no more updates.
    Ended,
    /// A nixpkgs from months ago.
    Old,
}

/// Several versions of one thing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Copies {
    /// "nixpkgs".
    pub what: String,
    pub all: Vec<Copy>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Copy {
    /// How it's reached: `["home-manager", "nixpkgs"]`.
    pub path: Vec<String>,
    pub revision: Option<String>,
    pub date: Option<u64>,
    /// What to write in flake.nix to make do with yours instead.
    pub instead: Option<String>,
}

const DAY: u64 = 86_400;
/// From this age nixpkgs is worth a word.
const OLD_DAYS: u64 = 60;

impl Flake {
    pub fn read(config: &Config) -> Option<Flake> {
        let Config::Flake { dir, .. } = config else {
            return None;
        };
        let problem = |e: String| Flake {
            dir: PathBuf::from(dir),
            problem: Some(e),
            ..Flake::default()
        };
        let dir = match crate::flake::folder(dir) {
            Ok(Some(found)) => found,
            Ok(None) => return Some(problem(format!("{dir} isn't a folder on this machine"))),
            Err(e) => return Some(problem(e)),
        };
        let text = std::fs::read_to_string(dir.join("flake.nix")).unwrap_or_default();
        let lock = std::fs::read_to_string(dir.join("flake.lock"));
        let parsed = match lock {
            Ok(l) => parse(&l, &text, crate::load::now()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                Err("no flake.lock yet: the first rebuild writes it".into())
            }
            Err(e) => Err(format!("couldn't read flake.lock: {e}")),
        };
        let flake = parsed.unwrap_or_else(|e| Flake {
            problem: Some(e),
            ..Flake::default()
        });
        Some(Flake {
            changed: stamps(&dir),
            dir,
            text,
            ..flake
        })
    }

    pub fn is_stale(&self) -> bool {
        stamps(&self.dir) != self.changed
    }

    /// How many things are worth a look.
    pub fn worries(&self) -> usize {
        let inputs = self.inputs.iter().filter(|i| i.worry.is_some());
        inputs.count() + self.copies.len()
    }
}

fn stamps(dir: &Path) -> [Option<SystemTime>; 2] {
    ["flake.nix", "flake.lock"].map(|f| {
        let m = std::fs::metadata(dir.join(f));
        m.and_then(|m| m.modified()).ok()
    })
}

/// The most steps finding where one input of a flake.lock really is may
/// take.
pub(crate) const FOLLOW_STEPS: u32 = 1000;

/// How deep in inputs of inputs copies are looked for. A real lock is a
/// few deep; each copy keeps the way to it, so going down one that is
/// thousands deep would take time and room that grow with its square.
const DEEPEST: usize = 64;

/// A flake.lock, as a graph of inputs.
struct Lock<'a> {
    nodes: &'a Json,
    root: &'a str,
}

impl<'a> Lock<'a> {
    /// A node's inputs, but those switched off (`follows = ""`, an empty
    /// list): nothing is wanted there.
    fn inputs(&self, node: &str) -> impl Iterator<Item = (&'a str, &'a Json)> + use<'a> {
        let inputs = self.nodes[node]["inputs"].as_object();
        let off = |v: &Json| v.as_array().is_some_and(Vec::is_empty);
        let inputs = inputs.into_iter().flatten().filter(move |(_, v)| !off(v));
        inputs.map(|(k, v)| (k.as_str(), v))
    }

    /// The node an input is. A list is the way there from the top: it
    /// follows another.
    fn resolve(&self, to: &'a Json) -> Option<&'a str> {
        // Going round in circles would never end, and lists that name
        // lists can take for ever: a real lock needs a few steps.
        fn walk<'a>(l: &Lock<'a>, to: &'a Json, left: &mut u32) -> Option<&'a str> {
            *left = left.checked_sub(1)?;
            if let Some(name) = to.as_str() {
                return Some(name);
            }
            let mut at = l.root;
            for step in to.as_array()? {
                let next = &l.nodes[at]["inputs"][step.as_str()?];
                at = walk(l, next, left)?;
            }
            Some(at)
        }
        let mut left = FOLLOW_STEPS;
        walk(self, to, &mut left)
    }
}

fn parse(lock: &str, text: &str, now: u64) -> Result<Flake, String> {
    let json: Json =
        serde_json::from_str(lock).map_err(|e| format!("couldn't read flake.lock: {e}"))?;
    let l = Lock {
        nodes: &json["nodes"],
        root: json["root"].as_str().unwrap_or("root"),
    };
    let string = |v: &Json| v.as_str().map(printable);
    let mut inputs = Vec::new();
    // Yours, by what they are.
    let mut yours: BTreeMap<String, Vec<Yours>> = BTreeMap::new();
    for (name, to) in l.inputs(l.root) {
        let Some(node) = l.resolve(to) else { continue };
        let (o, locked) = (&l.nodes[node]["original"], &l.nodes[node]["locked"]);
        let id = identity(locked);
        yours.entry(id.clone()).or_default().push(Yours {
            name: name.to_string(),
            branch: o["ref"].as_str().map(str::to_string),
        });
        let needs = l.inputs(node).map(|(need, to)| Need {
            name: printable(need),
            follows: to.as_array().map(|p| {
                let steps: Vec<&str> = p.iter().filter_map(Json::as_str).collect();
                // As flake.nix writes it: `follows = "home-manager/nixpkgs"`.
                printable(&steps.join("/"))
            }),
        });
        let branch = string(&o["ref"]);
        let date = locked_date(locked);
        // A channel's address has its release: channels.nixos.org/nixos-25.11/….
        let url = o["url"].as_str().unwrap_or_default();
        let channel = url.split_once("channels.nixos.org/").map(|(_, r)| r);
        let release = branch
            .as_deref()
            .or(channel.and_then(|c| c.split('/').next()));
        let worry = if !is_nixpkgs(&id) {
            None
        } else if release.and_then(ends).is_some_and(|e| now > e) {
            Some(Worry::Ended)
        } else {
            date.filter(|d| now.saturating_sub(*d) > OLD_DAYS * DAY)
                .map(|_| Worry::Old)
        };
        inputs.push(Input {
            name: printable(name),
            from: from(o),
            branch,
            revision: string(&locked["rev"]),
            date,
            pinned: o["rev"].is_string(),
            needs: needs.collect(),
            line: line_of(text, name),
            worry,
        });
    }
    // As flake.nix has them.
    inputs.sort_by_key(|i| (i.line.is_none(), i.line));
    Ok(Flake {
        copies: copies(&l, &yours),
        inputs,
        ..Flake::default()
    })
}

/// One of your own inputs, as a copy could follow it.
struct Yours {
    name: String,
    branch: Option<String>,
}

/// Which of your inputs of the same thing a copy should follow: the one
/// of the same name, else of the same branch, else `nixpkgs`, else the
/// first. Only one Nix can name in `follows`: a name with a dot can't be.
fn follow<'a>(yours: &'a [Yours], name: &str, branch: Option<&str>) -> Option<&'a str> {
    let ok = || yours.iter().filter(|y| followable(&y.name));
    let named = |n: &str| ok().find(|y| y.name == n);
    let same_branch = || ok().find(|y| branch.is_some() && y.branch.as_deref() == branch);
    let chosen = named(name)
        .or_else(same_branch)
        .or_else(|| named("nixpkgs"))
        .or_else(|| ok().next());
    chosen.map(|y| y.name.as_str())
}

/// A name `follows` can point to: `[a-zA-Z][a-zA-Z0-9_-]*`, stricter
/// than an attribute name (no leading `_`, no `'`).
fn followable(name: &str) -> bool {
    name.starts_with(|c: char| c.is_ascii_alphabetic())
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

/// A name Nix takes as it is: `[a-zA-Z_][a-zA-Z0-9_'-]*`.
fn plain(name: &str) -> bool {
    let mut c = name.chars();
    c.next()
        .is_some_and(|f| f.is_ascii_alphabetic() || f == '_')
        && c.all(|c| c.is_ascii_alphanumeric() || "_'-".contains(c))
}

/// An input's name as a part of an attribute path in flake.nix: quoted
/// when it isn't a plain name (`"nixos-25.11"`). `None` if it can't be
/// written there safely (a control character).
fn attr_part(name: &str) -> Option<String> {
    if plain(name) {
        return Some(name.to_string());
    }
    (printable(name) == name).then(|| crate::flake::string(name))
}

/// Everything there are several versions of, at any depth.
fn copies(l: &Lock, yours: &BTreeMap<String, Vec<Yours>>) -> Vec<Copies> {
    let mut seen = BTreeSet::from([l.root]);
    // A node, the way there, and that way as flake.nix writes it.
    let start = (l.root, Vec::<String>::new(), Some(Vec::<String>::new()));
    let mut todo = std::collections::VecDeque::from([start]);
    let mut by: BTreeMap<String, Vec<Copy>> = BTreeMap::new();
    while let Some((node, path, attr)) = todo.pop_front() {
        if path.len() >= DEEPEST {
            continue;
        }
        for (name, to) in l.inputs(node) {
            // What follows another is no copy of its own.
            let Some(next) = to.as_str().filter(|n| seen.insert(n)) else {
                continue;
            };
            let mut path = path.clone();
            path.push(printable(name));
            let attr = attr.clone().and_then(|mut a| {
                a.push(attr_part(name)?);
                Some(a)
            });
            let locked = &l.nodes[next]["locked"];
            let id = identity(locked);
            let branch = l.nodes[next]["original"]["ref"].as_str();
            let mine = yours.get(&id).and_then(|y| follow(y, name, branch));
            let instead = match (mine, &attr) {
                (Some(y), Some(a)) if a.len() > 1 => {
                    Some(format!("inputs.{}.follows = \"{y}\";", a.join(".inputs.")))
                }
                _ => None,
            };
            let version = |k: &str| locked[k].as_str().map(printable);
            if !id.is_empty() {
                by.entry(id).or_default().push(Copy {
                    revision: version("rev").or(version("narHash")),
                    date: locked_date(locked),
                    path: path.clone(),
                    instead,
                });
            }
            todo.push_back((next, path, attr));
        }
    }
    let several = by.into_iter().filter_map(|(id, mut all)| {
        // The same version twice is stored once.
        let mut versions = BTreeSet::new();
        all.retain(|c| versions.insert(c.revision.clone()));
        let what = printable(id.rsplit('/').next().unwrap_or(&id));
        // Only your own (nixpkgs beside nixpkgs-unstable) is a choice,
        // made on purpose: nothing to do about it.
        let brought = all.iter().any(|c| c.path.len() > 1);
        (all.len() > 1 && brought).then_some((!is_nixpkgs(&id), Copies { what, all }))
    });
    let mut several: Vec<_> = several.collect();
    several.sort_by_key(|(other, _)| *other);
    several.into_iter().map(|(_, c)| c).collect()
}

/// What something is, whichever way it is fetched: "nixos/nixpkgs".
pub(crate) fn identity(locked: &Json) -> String {
    let s = |k: &str| locked[k].as_str().unwrap_or_default();
    let id = match (s("owner"), s("repo")) {
        ("", _) | (_, "") => {
            let url = if s("url").is_empty() {
                s("path")
            } else {
                s("url")
            };
            if url.contains("channels.nixos.org") || url.contains("releases.nixos.org") {
                return "nixos/nixpkgs".into();
            }
            let url = url.split("://").last().unwrap_or(url);
            let url = url.trim_start_matches("git@");
            let url = url.trim_end_matches(".git");
            let lower = url.to_lowercase();
            // FlakeHub's: `flakehub.com/f/NixOS/nixpkgs/0.1.tar.gz`, or
            // `api.flakehub.com/f/pinned/NixOS/nixpkgs/…`.
            let hub = ["flakehub.com/f/pinned/", "flakehub.com/f/"]
                .iter()
                .find_map(|p| lower.split_once(p).map(|(_, rest)| rest));
            if let Some(rest) = hub {
                return rest.splitn(3, '/').take(2).collect::<Vec<_>>().join("/");
            }
            match url.strip_prefix("github.com/") {
                // `github.com/owner/repo/archive/….tar.gz`.
                Some(rest) => rest.splitn(3, '/').take(2).collect::<Vec<_>>().join("/"),
                None => url.to_string(),
            }
        }
        (owner, repo) => format!("{owner}/{repo}"),
    };
    id.to_lowercase()
}

pub(crate) fn is_nixpkgs(id: &str) -> bool {
    id == "nixos/nixpkgs"
}

/// Where flake.nix says to get something.
fn from(original: &Json) -> String {
    let s = |k: &str| original[k].as_str().unwrap_or_default();
    let what = match s("type") {
        "indirect" => format!("the registry's {}", s("id")),
        "path" => s("path").to_string(),
        kind if !s("repo").is_empty() => format!("{kind}:{}/{}", s("owner"), s("repo")),
        _ => s("url").to_string(),
    };
    printable(&what)
}

/// When a release stops getting updates: `nixos-25.11` at the end of June
/// 2026, seven months after it came out.
pub(crate) fn ends(branch: &str) -> Option<u64> {
    let version = branch
        .trim_end_matches("-small")
        .trim_end_matches("-darwin")
        .rsplit('-')
        .next()?;
    let (year, month) = version.split_once('.')?;
    // Two digits: `nixos-25.11`.
    let year: u64 = year.parse().ok().filter(|y| *y < 100)?;
    let day = match month {
        "05" => format!("20{year:02}1231"),
        "11" => format!("20{:02}0630", year + 1),
        _ => return None,
    };
    days_from(&day).map(|d| (d + 1) * DAY)
}

/// Where flake.nix names an input. `inputs.nixpkgs.follows` inside
/// another input's block is about that one's nixpkgs: a line of the input's
/// own comes first, and that only if there is none.
fn line_of(text: &str, name: &str) -> Option<u32> {
    let quoted = format!("\"{name}\"");
    // Some(true): names it, but as what it follows.
    let names = |l: &str| {
        let l = l.trim_start();
        let (nested, l) = match l.strip_prefix("inputs.") {
            Some(rest) => (true, rest),
            None => (false, l),
        };
        let rest = l.strip_prefix(name).or_else(|| l.strip_prefix(&quoted))?;
        let rest = rest.trim_start();
        let follows = rest
            .strip_prefix('.')
            .is_some_and(|r| r.trim_start().starts_with("follows"));
        rest.starts_with(['.', '=']).then_some(nested && follows)
    };
    let all: Vec<(usize, bool)> = text
        .lines()
        .enumerate()
        .filter_map(|(n, l)| Some((n, names(l)?)))
        .collect();
    let (at, _) = all.iter().find(|(_, f)| !f).or(all.first())?;
    Some(*at as u32 + 1)
}

/// When what a lock file pins was made, if that's known. Nix writes 0
/// for a `path:` input with no time of its own, and a store path's files
/// all say 1 (1970): neither is a date.
pub(crate) fn locked_date(locked: &Json) -> Option<u64> {
    locked["lastModified"].as_u64().filter(|d| *d > 1)
}

/// A flake with something wrong, for tests.
pub fn sample() -> Flake {
    let text = "{\n  inputs = {\n    nixpkgs.url = \"github:NixOS/nixpkgs/nixos-25.11\";\n    tool.url = \"github:x/tool\";\n  };\n}\n";
    let lock = r#"{"root": "root", "nodes": {
        "root": {"inputs": {"nixpkgs": "nixpkgs", "tool": "tool"}},
        "nixpkgs": {
            "original": {"type": "github", "owner": "NixOS", "repo": "nixpkgs", "ref": "nixos-25.11"},
            "locked": {"owner": "NixOS", "repo": "nixpkgs", "rev": "abc1234", "lastModified": 1782847189}},
        "tool": {"inputs": {"nixpkgs": "nixpkgs_2", "utils": "utils", "again": ["nixpkgs"]},
            "original": {"type": "github", "owner": "x", "repo": "tool"},
            "locked": {"owner": "x", "repo": "tool", "rev": "def5678", "lastModified": 1796087880}},
        "nixpkgs_2": {"original": {"type": "indirect", "id": "nixpkgs"},
            "locked": {"owner": "nixos", "repo": "nixpkgs", "rev": "fff9999", "lastModified": 1700000000}},
        "utils": {"original": {}, "locked": {"owner": "u", "repo": "utils", "rev": "1"}}
    }}"#;
    Flake {
        dir: "/homes/me/cfg".into(),
        text: text.into(),
        ..parse(lock, text, 1_796_947_200).expect("it's a lock file")
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[test]
    fn a_follows_path_is_written_as_flake_nix_writes_it() {
        let lock = r#"{"root": "root", "nodes": {
            "root": {"inputs": {"home-manager": "hm", "tool": "tool"}},
            "hm": {"inputs": {"nixpkgs": "nixpkgs"},
                "original": {"type": "github", "owner": "nix-community", "repo": "home-manager"},
                "locked": {"owner": "nix-community", "repo": "home-manager", "rev": "1"}},
            "nixpkgs": {"original": {"type": "github", "owner": "NixOS", "repo": "nixpkgs"},
                "locked": {"owner": "NixOS", "repo": "nixpkgs", "rev": "2"}},
            "tool": {"inputs": {"nixpkgs": ["home-manager", "nixpkgs"]},
                "original": {"type": "github", "owner": "x", "repo": "tool"},
                "locked": {"owner": "x", "repo": "tool", "rev": "3"}}
        }}"#;
        let f = parse(lock, "", 0).unwrap();
        let tool = f.inputs.iter().find(|i| i.name == "tool").unwrap();
        assert_eq!(
            tool.needs[0].follows.as_deref(),
            Some("home-manager/nixpkgs")
        );
    }

    #[test]
    fn inputs_say_where_they_come_from_and_what_is_wrong() {
        let f = sample();
        let names: Vec<&str> = f.inputs.iter().map(|i| i.name.as_str()).collect();
        assert_eq!(names, ["nixpkgs", "tool"]);
        let n = &f.inputs[0];
        assert_eq!(n.from, "github:NixOS/nixpkgs");
        assert_eq!(n.branch.as_deref(), Some("nixos-25.11"));
        assert_eq!((n.line, n.worry), (Some(3), Some(Worry::Ended)));
        let t = &f.inputs[1];
        assert_eq!((t.line, t.worry), (Some(4), None));
        let follows: Vec<_> = t
            .needs
            .iter()
            .map(|n| (n.name.as_str(), n.follows.as_deref()))
            .collect();
        assert_eq!(
            follows,
            [
                ("again", Some("nixpkgs")),
                ("nixpkgs", None),
                ("utils", None)
            ]
        );
        // Two nixpkgs, one of them tool's.
        assert_eq!(f.copies.len(), 1);
        let c = &f.copies[0];
        assert_eq!((c.what.as_str(), c.all.len()), ("nixpkgs", 2));
        assert_eq!(c.all[0].instead, None);
        assert_eq!(
            c.all[1].instead.as_deref(),
            Some("inputs.tool.inputs.nixpkgs.follows = \"nixpkgs\";")
        );
        assert_eq!(f.worries(), 2);
    }

    #[test]
    fn a_follows_line_quotes_names_nix_would_split() {
        let lock = r#"{"root": "root", "nodes": {
            "root": {"inputs": {"nixpkgs": "a", "my.tool": "t", "bad": "b"}},
            "a": {"original": {}, "locked": {"owner": "NixOS", "repo": "nixpkgs", "rev": "1"}},
            "t": {"inputs": {"nixos-25.11": "c"}, "original": {}, "locked": {"owner": "x", "repo": "t"}},
            "b": {"inputs": {"nixpkgs": "d"}, "original": {}, "locked": {"owner": "x", "repo": "b"}},
            "c": {"original": {}, "locked": {"owner": "NixOS", "repo": "nixpkgs", "rev": "2"}},
            "d": {"original": {}, "locked": {"owner": "NixOS", "repo": "nixpkgs", "rev": "3"}}}}"#;
        let f = parse(lock, "", 0).unwrap();
        let lines: Vec<_> = f.copies[0]
            .all
            .iter()
            .filter_map(|c| c.instead.clone())
            .collect();
        assert!(
            lines.contains(
                &"inputs.\"my.tool\".inputs.\"nixos-25.11\".follows = \"nixpkgs\";".into()
            ),
            "{lines:?}"
        );
        assert_eq!(attr_part("a\u{1b}b"), None);
        assert_eq!(attr_part("x\"${y}"), Some(r#""x\"\${y}""#.into()));
    }

    #[test]
    fn several_of_your_own_are_no_worry() {
        let lock = r#"{"root": "root", "nodes": {
            "root": {"inputs": {"nixpkgs": "a", "unstable": "b"}},
            "a": {"original": {}, "locked": {"owner": "NixOS", "repo": "nixpkgs", "rev": "1"}},
            "b": {"original": {}, "locked": {"owner": "NixOS", "repo": "nixpkgs", "rev": "2"}}}}"#;
        assert!(parse(lock, "", 0).unwrap().copies.is_empty());
    }

    #[test]
    fn an_input_switched_off_is_not_there() {
        let lock = r#"{"root": "root", "nodes": {
            "root": {"inputs": {"tool": "tool", "gone": []}},
            "tool": {"inputs": {"darwin": [], "nixpkgs": ["tool"]},
                "original": {"type": "github", "owner": "x", "repo": "tool"},
                "locked": {"owner": "x", "repo": "tool", "rev": "1"}}}}"#;
        let f = parse(lock, "", 0).unwrap();
        let names: Vec<&str> = f.inputs.iter().map(|i| i.name.as_str()).collect();
        assert_eq!(names, ["tool"]);
        let needs: Vec<&str> = f.inputs[0].needs.iter().map(|n| n.name.as_str()).collect();
        assert_eq!(needs, ["nixpkgs"]);
    }

    #[test]
    fn a_copy_follows_the_input_of_yours_most_like_it() {
        let y = |name: &str, branch: Option<&str>| Yours {
            name: name.into(),
            branch: branch.map(Into::into),
        };
        let yours = [
            y("nixos-stable", Some("nixos-25.05")),
            y("nixpkgs", Some("nixos-unstable")),
            y("pkgs-25.11", Some("nixos-25.11")),
            y("unstable", Some("nixos-unstable")),
        ];
        // By name first, then branch, then "nixpkgs".
        assert_eq!(follow(&yours, "unstable", None), Some("unstable"));
        assert_eq!(
            follow(&yours, "nixpkgs", Some("nixos-25.05")),
            Some("nixpkgs")
        );
        assert_eq!(
            follow(&yours, "pkgs", Some("nixos-25.05")),
            Some("nixos-stable")
        );
        assert_eq!(follow(&yours, "pkgs", None), Some("nixpkgs"));
        // Never one Nix can't name in `follows`.
        assert_eq!(follow(&yours, "pkgs", Some("nixos-25.11")), Some("nixpkgs"));
        assert_eq!(follow(&yours[2..3], "pkgs", None), None);
        assert_eq!(follow(&yours[..1], "x", None), Some("nixos-stable"));
    }

    #[test]
    fn a_flake_given_by_a_folder_in_it_is_read_from_its_own_folder() {
        let tmp = std::env::temp_dir().join(format!("trek-inputs-up-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(tmp.join("hosts")).unwrap();
        std::fs::write(tmp.join("flake.nix"), "{ inputs.nixpkgs.url = \"x\"; }").unwrap();
        let lock = r#"{"root": "root", "nodes": {
            "root": {"inputs": {"nixpkgs": "nixpkgs"}},
            "nixpkgs": {"original": {"type": "github", "owner": "NixOS", "repo": "nixpkgs"},
                "locked": {"type": "github", "owner": "NixOS", "repo": "nixpkgs", "rev": "abc1234"}}}}"#;
        std::fs::write(tmp.join("flake.lock"), lock).unwrap();
        let at = |dir: &Path| Config::Flake {
            dir: dir.to_string_lossy().into_owned(),
            name: "h".into(),
            exact: true,
        };
        let f = Flake::read(&at(&tmp.join("hosts"))).unwrap();
        assert_eq!(f.dir, std::fs::canonicalize(&tmp).unwrap());
        assert_eq!((f.problem, f.inputs.len()), (None, 1));
        assert!(f.text.contains("nixpkgs"));
        // With no flake.nix at all, it says so.
        std::fs::remove_file(tmp.join("flake.nix")).unwrap();
        let f = Flake::read(&at(&tmp.join("hosts"))).unwrap();
        assert!(f.problem.unwrap().starts_with("there is no flake.nix in"));
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn a_pin_made_in_1970_has_no_date() {
        let date = |s: &str| locked_date(&serde_json::from_str(s).unwrap());
        assert_eq!(date(r#"{"lastModified": 1782847189}"#), Some(1782847189));
        assert_eq!(date(r#"{"lastModified": 0}"#), None);
        assert_eq!(date(r#"{"lastModified": 1}"#), None);
        // Any other time is when it was made, however long ago.
        assert_eq!(date(r#"{"lastModified": 2}"#), Some(2));
        assert_eq!(date(r#"{}"#), None);
        // Nor is it called old.
        let lock = r#"{"root": "root", "nodes": {
            "root": {"inputs": {"nixpkgs": "nixpkgs"}},
            "nixpkgs": {"original": {"type": "path", "path": "/nix/store/x-source"},
                "locked": {"type": "path", "path": "/nix/store/x-source", "lastModified": 0}}}}"#;
        let f = parse(lock, "", 1_796_947_200).unwrap();
        assert_eq!((f.inputs[0].date, f.inputs[0].worry), (None, None));
    }

    #[test]
    fn releases_end() {
        assert_eq!(
            ends("nixos-25.11"),
            Some((days_from("20260630").unwrap() + 1) * DAY)
        );
        assert_eq!(ends("nixpkgs-26.05-darwin"), ends("nixos-26.05-small"));
        for never in ["nixos-unstable", "master", "release-1.2", ""] {
            assert_eq!(ends(never), None, "{never}");
        }
    }

    #[test]
    fn the_same_thing_is_known_however_it_is_fetched() {
        let id = |s: &str| identity(&serde_json::from_str(s).unwrap());
        let all = [
            r#"{"type": "github", "owner": "NixOS", "repo": "nixpkgs"}"#,
            r#"{"type": "git", "url": "https://github.com/NixOS/nixpkgs"}"#,
            r#"{"type": "git", "url": "ssh://git@github.com/nixos/nixpkgs.git"}"#,
            r#"{"type": "tarball", "url": "https://channels.nixos.org/nixos-25.11/nixexprs.tar.xz"}"#,
            r#"{"type": "tarball", "url": "https://github.com/NixOS/nixpkgs/archive/abc.tar.gz"}"#,
            r#"{"type": "tarball", "url": "https://flakehub.com/f/NixOS/nixpkgs/0.2511.tar.gz"}"#,
            r#"{"type": "tarball", "url": "https://api.flakehub.com/f/pinned/NixOS/nixpkgs/0.2511.1/0193/source.tar.gz"}"#,
        ];
        for s in all {
            assert!(is_nixpkgs(&id(s)), "{s}");
        }
        assert_eq!(id("{}"), "");
        let hm = r#"{"type": "tarball", "url": "https://github.com/nix-community/home-manager/archive/master.tar.gz"}"#;
        assert_eq!(id(hm), "nix-community/home-manager");
    }

    #[test]
    fn an_ended_channel_is_known_by_its_address() {
        let lock = r#"{"root": "root", "nodes": {
            "root": {"inputs": {"nixpkgs": "nixpkgs"}},
            "nixpkgs": {"original": {"type": "tarball",
                    "url": "https://channels.nixos.org/nixos-24.05/nixexprs.tar.xz"},
                "locked": {"type": "tarball",
                    "url": "https://releases.nixos.org/nixos/24.05/nixos-24.05.1/nixexprs.tar.xz"}}}}"#;
        let f = parse(lock, "", 1_796_947_200).unwrap();
        assert_eq!(f.inputs[0].worry, Some(Worry::Ended));
    }

    #[test]
    fn odd_lock_files_are_survived() {
        let p = |s: &str| parse(s, "", 0);
        assert!(p("nonsense").is_err());
        assert!(p("{}").unwrap().inputs.is_empty());
        // Follows itself, or nothing.
        let round =
            r#"{"root": "r", "nodes": {"r": {"inputs": {"a": ["b"], "b": ["a"], "c": ["x"]}}}}"#;
        assert!(p(round).unwrap().inputs.is_empty());
        let cycle = r#"{"root": "r", "nodes": {"r": {"inputs": {"a": "a"}}, "a": {"inputs": {"a": "a", "r": "r"}}}}"#;
        assert_eq!(p(cycle).unwrap().inputs.len(), 1);
        assert_eq!(
            line_of("# nixpkgs.url\n  inputs.\"a\".url = x;", "a"),
            Some(2)
        );
        assert_eq!(line_of("nixpkgs-unstable.url = 1;", "nixpkgs"), None);
        // Another input's nixpkgs isn't this one's line.
        let text = "  hm.url = \"x\";\n  hm.inputs.nixpkgs.follows = \"nixpkgs\";\n\
                    tool = {\n    inputs.nixpkgs.follows = \"nixpkgs\";\n  };\n\
                    nixpkgs.url = \"y\";\n";
        assert_eq!(line_of(text, "nixpkgs"), Some(6));
        // Unless it's all there is: your own input that follows another.
        assert_eq!(
            line_of("inputs.nixpkgs.follows = \"x\";", "nixpkgs"),
            Some(1)
        );
    }

    /// A lock of a kilobyte or so whose lists name lists, `depth` deep and
    /// `wide` across: followed naively, its last input takes wide^depth steps.
    pub(crate) fn branching_lock(depth: usize, wide: usize) -> String {
        let mut inputs = vec![r#""a0": "root""#.to_string()];
        for d in 1..=depth {
            let list = vec![format!("\"a{}\"", d - 1); wide].join(", ");
            inputs.push(format!(r#""a{d}": [{list}]"#));
        }
        inputs.push(format!(r#""nixpkgs": ["a{depth}"]"#));
        format!(
            r#"{{"root": "root", "nodes": {{"root": {{"inputs": {{{}}}}}}}}}"#,
            inputs.join(", ")
        )
    }

    #[test]
    fn a_lock_whose_lists_name_lists_is_read_soon() {
        let lock = branching_lock(15, 10);
        assert!(lock.len() < 2048);
        let f = parse(&lock, "", 0).unwrap();
        // The deep ones lead nowhere in time; the shallow ones still do.
        assert!(f.inputs.iter().any(|i| i.name == "a1"));
        assert!(!f.inputs.iter().any(|i| i.name == "nixpkgs"));
    }

    #[test]
    fn follows_points_only_to_names_it_can_take() {
        assert!(followable("nixpkgs") && followable("nixpkgs-stable") && followable("a_b"));
        assert!(!followable("_pkgs") && !followable("pkgs'") && !followable("a.b"));
        assert!(!followable("1pkgs") && !followable(""));
    }

    /// A release has a two-digit year: anything else is no release, and
    /// the year after one that's as big as can be isn't worked out.
    #[test]
    fn a_branch_with_a_huge_year_is_no_release() {
        assert_eq!(ends("nixos-18446744073709551615.11"), None);
        assert_eq!(ends("nixos-100.05"), None);
        assert!(ends("nixos-25.11").is_some() && ends("nixos-99.05").is_some());
    }

    /// A lock whose inputs of inputs go thousands deep (one a flake brought
    /// in can be made so) is read in no time, down to `DEEPEST`.
    #[test]
    fn a_lock_thousands_deep_is_read_at_once() {
        let n = 16_000;
        let mut nodes = vec![r#""root": {"inputs": {"a": "n0"}}"#.to_string()];
        for i in 0..n {
            let (next, repo) = (i + 1, i % 2);
            nodes.push(format!(
                r#""n{i}": {{"inputs": {{"a": "n{next}"}}, "original": {{}},
                    "locked": {{"owner": "o", "repo": "r{repo}", "rev": "{i}"}}}}"#
            ));
        }
        let lock = format!(r#"{{"root": "root", "nodes": {{{}}}}}"#, nodes.join(","));
        let f = crate::fuzz::within(2, "a deep lock", || parse(&lock, "", 0).unwrap());
        let deepest = f.copies.iter().flat_map(|c| &c.all).map(|c| c.path.len());
        assert_eq!(deepest.max(), Some(DEEPEST));
    }

    /// flake.locks made up and damaged: an error or a flake, never a
    /// panic, and all it says prints as text.
    #[test]
    fn fuzzed_locks_read_safely() {
        use crate::fuzz::{Rng, safe_to_print};
        let good = r#"{"root": "root", "version": 7, "nodes": {
            "root": {"inputs": {"nixpkgs": "nixpkgs", "tool": "tool", "off": []}},
            "nixpkgs": {
                "original": {"type": "github", "owner": "NixOS", "repo": "nixpkgs", "ref": "nixos-25.11"},
                "locked": {"owner": "NixOS", "repo": "nixpkgs", "rev": "abc", "lastModified": 1782847189}},
            "tool": {"inputs": {"nixpkgs": "nixpkgs_2", "again": ["tool", "nixpkgs"]},
                "original": {"type": "tarball", "url": "https://channels.nixos.org/nixos-24.05/x"},
                "locked": {"url": "https://flakehub.com/f/NixOS/nixpkgs/0.1.tar.gz", "narHash": "sha256-x"}},
            "nixpkgs_2": {"original": {"type": "indirect", "id": "nixpkgs", "ref": "nixos-99.11"},
                "locked": {"owner": "nixos", "repo": "nixpkgs", "rev": "fff", "lastModified": 1}}
        }}"#;
        let text = "{ inputs.nixpkgs.url = \"x\"; inputs.\"tool\".follows = \"\"; }";
        let pieces = [
            "{",
            "}",
            "[",
            "]",
            ":",
            ",",
            "\"",
            "\"root\"",
            "\"nodes\"",
            "\"inputs\"",
            "\"nixpkgs\"",
            "\"ref\"",
            "\"nixos-18446744073709551615.11\"",
            "null",
        ];
        let mut rng = Rng::new(31);
        for _ in 0..20_000 {
            let _ = ends(&rng.text(&["nixos-", "25", ".11", ".05", "-small", "-"], 6));
            let lock = match rng.below(3) {
                0 => rng.text(&pieces, 30),
                _ => rng.mutate(good, &pieces),
            };
            let text = rng.mutate(text, &pieces);
            let Ok(f) = parse(&lock, &text, rng.u64()) else {
                continue;
            };
            for i in &f.inputs {
                let mut said = vec![&i.name, &i.from];
                said.extend(i.branch.iter().chain(&i.revision));
                said.extend(
                    i.needs
                        .iter()
                        .flat_map(|n| std::iter::once(&n.name).chain(&n.follows)),
                );
                assert!(said.iter().all(|s| safe_to_print(s)), "{lock:?}: {said:?}");
            }
            for c in &f.copies {
                let mut said = vec![&c.what];
                said.extend(
                    c.all
                        .iter()
                        .flat_map(|c| c.path.iter().chain(&c.revision).chain(&c.instead)),
                );
                assert!(said.iter().all(|s| safe_to_print(s)), "{lock:?}: {said:?}");
            }
        }
    }
}
