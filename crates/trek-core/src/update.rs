//! What an update would change, before you make it.
//!
//! An update is your config, unchanged, against a newer nixpkgs. Nix can
//! evaluate it against any nixpkgs without writing that down anywhere, and
//! without building: the packages it would give are in the answer
//! (`preview.nix`). Doing that for the nixpkgs you have and for the newer
//! one, and comparing, is the preview.
//!
//! Nothing here runs unless asked for: it downloads nixpkgs, and leaves a
//! copy in the store as garbage.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::process::Command;

use serde::{Deserialize, Serialize};

use crate::history::{Profile, package};
use crate::installed::{Config, Origin, Origins};
use crate::load::Loaded;
use crate::nixpkgs::curl;
use crate::roots::printable;

/// The nixpkgs a config uses, and where newer ones come from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Source {
    /// "nixos-25.11"; `None` when it follows something without a name.
    pub channel: Option<String>,
    /// The commit in use, as much of it as is known.
    pub revision: Option<String>,
    /// When that commit was made (Unix seconds).
    pub date: Option<u64>,
    /// A flake's input, and what it follows; `None` for channels.
    #[serde(skip)]
    pub input: Option<Input>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Input {
    /// What flake.nix calls it.
    pub name: String,
    /// What it follows: `github:NixOS/nixpkgs/nixos-unstable`.
    pub url: String,
}

/// A nixpkgs to preview.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Target {
    /// "nixos-26.11", or what the flake follows.
    pub name: String,
    pub revision: Option<String>,
    /// A newer NixOS, rather than the latest of the one you have.
    pub release: bool,
    /// What to have Nix use as nixpkgs.
    #[serde(skip)]
    url: String,
}

impl Target {
    pub fn url(&self) -> &str {
        &self.url
    }
}

/// Where you stand.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Check {
    pub have: Source,
    /// The one you have is the latest. `None`: can't tell.
    pub latest: Option<bool>,
    /// Two newer releases are out: this one gets no more fixes.
    pub ended: bool,
    /// What there is to preview.
    pub targets: Vec<Target>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Change {
    pub name: String,
    /// `None`: it's new.
    pub old: Option<String>,
    /// `None`: it goes.
    pub new: Option<String>,
    /// Your config asks for it; `None` when that isn't known.
    pub yours: Option<bool>,
    /// What asks for it, when that's known.
    pub origin: Option<Origin>,
}

impl Change {
    /// The first number of its version changes: more than a fix.
    pub fn major(&self) -> bool {
        let first = |v: &Option<String>| -> Option<u64> {
            let v = v.as_deref()?;
            v.split(|c: char| !c.is_ascii_digit()).next()?.parse().ok()
        };
        matches!((first(&self.old), first(&self.new)), (Some(a), Some(b)) if a != b)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Preview {
    /// NixOS's versions.
    /// Which of the flake's machines it is about.
    pub machine: Option<String>,
    pub old_version: String,
    pub new_version: String,
    pub changes: Vec<Change>,
    /// Packages that stay as they are, yours and all.
    pub same: usize,
    pub yours_same: usize,
    /// The kernel's versions, when it changes: that takes a restart.
    pub kernel: Option<(String, String)>,
    /// What Nix warned about, reading your config against the new one.
    pub warnings: Vec<String>,
}

impl Check {
    /// A machine on 25.11 with 26.11 out, for tests.
    pub fn sample() -> Check {
        Check {
            have: Source {
                channel: Some("nixos-25.11".into()),
                revision: Some("b6018f87da91".into()),
                date: None,
                input: None,
            },
            latest: Some(false),
            ended: false,
            targets: ["nixos-25.11", "nixos-26.11"]
                .map(|c| Target {
                    name: c.into(),
                    revision: Some("4d32be5ef474".into()),
                    release: c == "nixos-26.11",
                    url: tarball(c),
                })
                .into(),
        }
    }
}

// --- what there is --------------------------------------------------------------

/// Looks for something newer: a few small requests.
pub fn check(config: &Config) -> Result<Check, String> {
    let have = source(config)?;
    let mut targets = Vec::new();
    let mut ended = false;
    let latest = match &have.channel {
        Some(c) => revision(c)?,
        None => None,
    };
    // Channels name a commit by its start.
    let same = match (&have.revision, &latest) {
        (Some(a), Some(b)) => Some(b.starts_with(a.as_str()) || a.starts_with(b.as_str())),
        _ => None,
    };
    let url = |channel: &str| match &have.input {
        Some(i) => i.url.clone(),
        None => tarball(channel),
    };
    if same != Some(true) {
        let name = match (&have.channel, &have.input) {
            (Some(c), _) => Some(c.clone()),
            (None, Some(i)) => Some(i.url.clone()),
            (None, None) => None,
        };
        if let Some(name) = name {
            targets.push(Target {
                url: url(&name),
                name,
                revision: latest,
                release: false,
            });
        }
    }
    if let Some(have_channel) = &have.channel {
        let mut newest = None;
        let mut newer = 0;
        for c in releases_after(have_channel) {
            match revision(&c) {
                Ok(Some(r)) => {
                    newest = Some((c, r));
                    newer += 1;
                }
                // The next one isn't out, nor any after it.
                Ok(None) => break,
                // The rest of the answer is still good.
                Err(_) => break,
            }
        }
        ended = newer >= 2;
        if let Some((c, r)) = newest {
            let url = match &have.input {
                Some(i) if i.url.contains(have_channel.as_str()) => {
                    Some(i.url.replace(have_channel.as_str(), &c))
                }
                Some(_) => None,
                None => Some(tarball(&c)),
            };
            if let Some(url) = url {
                targets.push(Target {
                    name: c,
                    revision: Some(r),
                    release: true,
                    url,
                });
            }
        }
    }
    Ok(Check {
        have,
        latest: same,
        ended,
        targets,
    })
}

fn tarball(channel: &str) -> String {
    format!("https://channels.nixos.org/{channel}/nixexprs.tar.xz")
}

/// The commit a channel is at. `None`: there is no such channel.
fn revision(channel: &str) -> Result<Option<String>, String> {
    let url = format!("https://channels.nixos.org/{channel}/git-revision");
    let out = curl(&[
        "-sSL",
        "--proto",
        "=https",
        "--max-time",
        "20",
        "-w",
        "\n%{http_code}",
        &url,
    ])?;
    let out = String::from_utf8_lossy(&out);
    let (body, code) = out.trim_end().rsplit_once('\n').unwrap_or(("", &out));
    match code {
        "200" => Ok(hex(body.trim())),
        "404" => Ok(None),
        c => Err(format!("channels.nixos.org answered {}", printable(c))),
    }
}

fn hex(s: &str) -> Option<String> {
    let ok = s.len() >= 7 && s.len() <= 64 && s.bytes().all(|b| b.is_ascii_hexdigit());
    ok.then(|| s.to_string())
}

/// `nixos-25.11` → `nixos-26.05`, `nixos-26.11`… NixOS comes out every May
/// and November.
fn releases_after(channel: &str) -> Vec<String> {
    let Some((kind, version)) = channel.split_once('-') else {
        return vec![];
    };
    let (version, small) = match version.strip_suffix("-small") {
        Some(v) => (v, "-small"),
        None => (version, ""),
    };
    let Some((year, month)) = version.split_once('.') else {
        return vec![];
    };
    let (Ok(mut year), "05" | "11") = (year.parse::<u32>(), month) else {
        return vec![];
    };
    let mut month = month;
    (0..4)
        .map(|_| {
            (year, month) = match month {
                "05" => (year, "11"),
                _ => (year + 1, "05"),
            };
            format!("{kind}-{year:02}.{month}{small}")
        })
        .collect()
}

/// The nixpkgs a config uses now.
pub fn source(config: &Config) -> Result<Source, String> {
    match config {
        Config::File => {
            let version = std::fs::read_to_string("/run/current-system/nixos-version");
            let out = Command::new("nix-instantiate")
                .args(["--find-file", "nixpkgs"])
                .stdin(std::process::Stdio::null())
                .output();
            let dir = out
                .ok()
                .filter(|o| o.status.success())
                .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string());
            let at = |f: &str| {
                let s = std::fs::read_to_string(Path::new(dir.as_deref()?).join(f)).ok()?;
                Some(s.trim().to_string())
            };
            // What the next rebuild would use, rather than what is running.
            let version = match (at(".version").or(at("lib/.version")), at(".version-suffix")) {
                (Some(v), Some(s)) => format!("{v}{s}"),
                _ => version.unwrap_or_default().trim().to_string(),
            };
            let (channel, short) = from_version(&version);
            Ok(Source {
                revision: at(".git-revision").and_then(|r| hex(&r)).or(short),
                channel,
                date: None,
                input: None,
            })
        }
        Config::Flake { dir, .. } => {
            if !Path::new(dir).join("flake.nix").exists() {
                return Err(format!("there is no flake.nix in {dir}"));
            }
            let file = Path::new(dir).join("flake.lock");
            let text = std::fs::read_to_string(&file).map_err(|e| match e.kind() {
                std::io::ErrorKind::NotFound => {
                    format!("{dir} has no flake.lock yet, so there is nothing to update from")
                }
                _ => format!("{}: {e}", file.display()),
            })?;
            from_lock(&text)
        }
    }
}

/// `25.11.12484.b6018f87da91` → its channel and commit.
fn from_version(v: &str) -> (Option<String>, Option<String>) {
    let mut parts = v.split('.');
    let (Some(year), Some(month)) = (parts.next(), parts.next()) else {
        return (None, None);
    };
    let number = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    let channel = if !number(year) || month.len() < 2 || !number(&month[..2]) {
        None
    } else if number(month) {
        Some(format!("nixos-{year}.{month}"))
    } else {
        // `26.05pre904683`: on its way to being a release.
        Some("nixos-unstable".into())
    };
    (channel, v.rsplit('.').next().and_then(hex))
}

/// The nixpkgs in a flake.lock.
fn from_lock(text: &str) -> Result<Source, String> {
    let lock: serde_json::Value =
        serde_json::from_str(text).map_err(|e| format!("couldn't read flake.lock: {e}"))?;
    let s = |v: &serde_json::Value, k: &str| v[k].as_str().map(String::from);
    let root = s(&lock, "root").unwrap_or("root".into());
    let inputs = lock["nodes"][&root]["inputs"].as_object();
    let is = |node: &serde_json::Value| {
        let o = &node["original"];
        let repo = s(o, "repo")
            .or(s(o, "id"))
            .or(s(o, "url"))
            .unwrap_or_default();
        repo.to_lowercase().contains("nixpkgs") || repo.contains("channels.nixos.org")
    };
    let found = inputs.into_iter().flatten().filter_map(|(name, to)| {
        // A list is an input of another input.
        let node = &lock["nodes"][to.as_str()?];
        is(node).then_some((name, node))
    });
    // One called nixpkgs, if there are several.
    let (name, node) = found
        .min_by_key(|(name, _)| (*name != "nixpkgs", name.len()))
        .ok_or("your flake has no nixpkgs among its inputs")?;
    let (o, locked) = (&node["original"], &node["locked"]);
    if o["rev"].is_string() {
        return Err(format!(
            "your flake.nix pins {name} to one commit, so there is nothing to follow"
        ));
    }
    let branch = s(o, "ref");
    let url = match o["type"].as_str() {
        Some(kind @ ("github" | "gitlab" | "sourcehut")) => {
            let (owner, repo) = (s(o, "owner"), s(o, "repo"));
            let (Some(owner), Some(repo)) = (owner, repo) else {
                return Err("couldn't read flake.lock: an input without an owner".into());
            };
            let branch = branch.as_ref().map(|b| format!("/{b}"));
            format!("{kind}:{owner}/{repo}{}", branch.unwrap_or_default())
        }
        Some("git") => {
            let mut q: Vec<String> = Vec::new();
            q.extend(branch.as_ref().map(|b| format!("ref={b}")));
            if o["shallow"].as_bool() == Some(true) {
                q.push("shallow=1".into());
            }
            let q = match q.is_empty() {
                true => String::new(),
                false => format!("?{}", q.join("&")),
            };
            format!("git+{}{q}", s(o, "url").unwrap_or_default())
        }
        Some("tarball") => s(o, "url").unwrap_or_default(),
        Some("indirect") => {
            let branch = branch.as_ref().map(|b| format!("/{b}"));
            format!(
                "flake:{}{}",
                s(o, "id").unwrap_or_default(),
                branch.unwrap_or_default()
            )
        }
        other => {
            return Err(format!(
                "your flake's {name} comes from a {}, which nix-trek can't look for a newer one of",
                other.unwrap_or("place it doesn't know")
            ));
        }
    };
    // "nixos-unstable", as a branch or in a channel's address.
    let channel = branch.or_else(|| {
        let mut parts = url.split('/').skip_while(|p| *p != "channels.nixos.org");
        parts.nth(1).map(String::from)
    });
    let known = |c: &String| c.starts_with("nixos-") || c.starts_with("nixpkgs-");
    Ok(Source {
        channel: channel.filter(known),
        revision: s(locked, "rev"),
        date: locked["lastModified"].as_u64(),
        input: Some(Input {
            name: name.clone(),
            url,
        }),
    })
}

// --- what it would change -------------------------------------------------------

/// What `preview.nix` prints.
#[derive(Debug, Deserialize)]
struct Look {
    machine: Option<String>,
    version: String,
    kernel: Option<String>,
    packages: Vec<String>,
}

/// Evaluates the config as it is and with the target. Downloads nixpkgs;
/// takes up to a minute.
pub fn preview(config: &Config, check: &Check, target: &Target) -> Result<Preview, String> {
    std::thread::scope(|s| {
        // Which packages you ask for. Without knowing, it's still a preview.
        let origins = s.spawn(|| crate::installed::read_config(config).ok());
        let now = s.spawn(|| look(config, check, None));
        let next = look(config, check, Some(target));
        let (now, _) = now
            .join()
            .expect("the thread that reads the config panicked")
            .map_err(|e| format!("Nix can't read your config as it is now: {e}"))?;
        let (next, said) =
            next.map_err(|e| format!("your config doesn't work with it yet: {e}"))?;
        let origins = origins.join().ok().flatten();
        Ok(compare(&now, &next, warnings(&said), origins.as_ref()))
    })
}

fn look(config: &Config, check: &Check, target: Option<&Target>) -> Result<(Look, String), String> {
    let expr = include_str!("preview.nix");
    let mut cmd;
    match config {
        Config::File => {
            cmd = Command::new("nix-instantiate");
            cmd.args(["--eval", "--strict", "--json", "--readonly-mode"]);
            if let Some(t) = target {
                cmd.arg("-I").arg(format!("nixpkgs={}", t.url));
            }
            cmd.args(["--expr", expr]).env_remove("NIX_TREK_CONFIG_DIR");
        }
        Config::Flake { dir, name } => {
            cmd = Command::new("nix");
            cmd.args(["--extra-experimental-features", "nix-command flakes"])
                .args(["eval", "--json", "--impure", "--read-only"])
                .arg("--no-write-lock-file");
            if let (Some(t), Some(i)) = (target, &check.have.input) {
                cmd.args(["--override-input", &i.name, &t.url, "--refresh"]);
            }
            cmd.args(["--apply", expr])
                .arg(format!("{dir}#nixosConfigurations"))
                .env("NIX_TREK_CONFIG_DIR", dir)
                .env("NIX_TREK_CONFIG_NAME", name);
        }
    }
    let out = cmd
        .args(["--option", "allow-import-from-derivation", "false"])
        .stdin(std::process::Stdio::null())
        .output()
        .map_err(|e| format!("could not run Nix: {e}"))?;
    let said = String::from_utf8_lossy(&out.stderr).into_owned();
    if !out.status.success() {
        return Err(crate::installed::complaint(&said));
    }
    let look = serde_json::from_slice(&out.stdout)
        .map_err(|e| format!("did not understand Nix's answer: {e}"))?;
    Ok((look, said))
}

/// What the config's author should know. Nix itself warns about other
/// things too: an unsaved change in Git, the lock file it left alone.
fn warnings(said: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for l in said.lines() {
        if let Some(w) = l.trim().strip_prefix("evaluation warning:") {
            let w = printable(w.trim());
            if !out.contains(&w) {
                out.push(w);
            }
        }
    }
    out
}

fn compare(now: &Look, next: &Look, warnings: Vec<String>, origins: Option<&Origins>) -> Preview {
    let by_name = |l: &Look| {
        let mut m: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        for p in &l.packages {
            let (name, version) = package(p);
            m.entry(name).or_default().insert(version);
        }
        m
    };
    let (old, new) = (by_name(now), by_name(next));
    let text = |v: Option<&BTreeSet<String>>| {
        v.map(|v| {
            let known: Vec<&str> = v
                .iter()
                .map(|s| s.as_str())
                .filter(|s| !s.is_empty())
                .collect();
            known.join(", ")
        })
    };
    let yours = |name: &str| {
        let o = origins?;
        // Not asked for by anything yet: NixOS's idea.
        Some(matches!(
            o.by.get(name),
            Some(Origin::Listed { .. } | Origin::Switch { .. } | Origin::Module { .. })
        ))
    };
    let mut p = Preview {
        machine: next.machine.clone(),
        old_version: now.version.clone(),
        new_version: next.version.clone(),
        kernel: match (&now.kernel, &next.kernel) {
            (Some(a), Some(b)) if a != b => Some((a.clone(), b.clone())),
            _ => None,
        },
        warnings,
        ..Preview::default()
    };
    let names: BTreeSet<&String> = old.keys().chain(new.keys()).collect();
    for name in names {
        let (a, b) = (old.get(name), new.get(name));
        let yours = yours(name);
        if a == b {
            p.same += 1;
            p.yours_same += usize::from(yours == Some(true));
            continue;
        }
        p.changes.push(Change {
            name: name.clone(),
            old: text(a),
            new: text(b),
            yours,
            origin: origins.and_then(|o| o.by.get(name)).cloned(),
        });
    }
    p
}

// --- how old yours is -------------------------------------------------------------

/// When the nixpkgs the system was made from was current, as far as can be
/// told without asking anybody.
pub fn made_from(l: &Loaded, history: &[Profile]) -> Option<u64> {
    if !l.system.nixos {
        return None;
    }
    // A flake's system says the day: `nixos-system-x-26.05.20251201.c555305`.
    let name = l.system.current_system.as_deref()?.rsplit('/').next()?;
    let day = name.split('.').find_map(|p| {
        let all = p.len() == 8 && p.starts_with("20") && p.bytes().all(|b| b.is_ascii_digit());
        all.then(|| days_from(p)).flatten()
    });
    if let Some(d) = day {
        return Some(d * 86_400);
    }
    // Channels: when they were last updated.
    let channels = history
        .iter()
        .find(|p| p.path.ends_with("/root/channels"))?;
    channels.current()?.created
}

/// `20251201` → days since 1970.
fn days_from(s: &str) -> Option<u64> {
    let n = |r: std::ops::Range<usize>| s.get(r)?.parse::<i64>().ok();
    let (y, m, d) = (n(0..4)?, n(4..6)?, n(6..8)?);
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    // Years that start in March have their leap day at the end.
    let (y, m) = if m > 2 { (y, m - 3) } else { (y - 1, m + 9) };
    let era = y.div_euclid(400);
    let in_era = y.rem_euclid(400);
    let in_year = (153 * m + 2) / 5 + d - 1;
    let days = era * 146_097 + in_era * 365 + in_era / 4 - in_era / 100 + in_year - 719_468;
    u64::try_from(days).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_say_which_channel() {
        let f = |v: &str| {
            let (c, r) = from_version(v);
            (c.unwrap_or_default(), r.unwrap_or_default())
        };
        let stable = f("25.11.12484.b6018f87da91");
        assert_eq!(stable, ("nixos-25.11".into(), "b6018f87da91".into()));
        let unstable = f("26.05pre904683.c555305170f8");
        assert_eq!(unstable, ("nixos-unstable".into(), "c555305170f8".into()));
        // A flake's, with a date, and one with neither.
        assert_eq!(f("26.11.20261201.c555305").0, "nixos-26.11");
        assert_eq!(f("custom"), Default::default());
        assert_eq!(f(""), Default::default());
        assert_eq!(f("25.é1.x"), Default::default());
    }

    #[test]
    fn releases_come_twice_a_year() {
        assert_eq!(
            releases_after("nixos-25.11"),
            ["nixos-26.05", "nixos-26.11", "nixos-27.05", "nixos-27.11"]
        );
        assert_eq!(releases_after("nixos-25.05-small")[0], "nixos-25.11-small");
        for none in ["nixos-unstable", "master", "nixos-25.07", "nixos-x.05"] {
            assert!(releases_after(none).is_empty(), "{none}");
        }
    }

    fn lock(original: &str) -> Result<Source, String> {
        from_lock(&format!(
            r#"{{"root": "root", "nodes": {{
                "root": {{"inputs": {{"home": "home", "nixpkgs": "nixpkgs_2", "other": ["home", "nixpkgs"]}}}},
                "home": {{"original": {{"type": "github", "owner": "x", "repo": "home"}}, "locked": {{}}}},
                "nixpkgs_2": {{"original": {original}, "locked": {{"rev": "abc1234", "lastModified": 1796087880}}}}
            }}}}"#
        ))
    }

    #[test]
    fn locks_say_what_a_flake_follows() {
        let s = lock(
            r#"{"type": "git", "url": "https://github.com/NixOS/nixpkgs", "ref": "nixos-unstable", "shallow": true}"#,
        )
        .unwrap();
        assert_eq!(s.channel.as_deref(), Some("nixos-unstable"));
        assert_eq!(s.revision.as_deref(), Some("abc1234"));
        assert_eq!(
            s.input.unwrap(),
            Input {
                name: "nixpkgs".into(),
                // As the flake has it, so its cache is shared.
                url: "git+https://github.com/NixOS/nixpkgs?ref=nixos-unstable&shallow=1".into(),
            }
        );
        let url = |o: &str| lock(o).unwrap().input.unwrap().url;
        let o = r#"{"type": "github", "owner": "NixOS", "repo": "nixpkgs", "ref": "nixos-25.11"}"#;
        assert_eq!(url(o), "github:NixOS/nixpkgs/nixos-25.11");
        let o = r#"{"type": "tarball", "url": "https://channels.nixos.org/nixos-25.11/nixexprs.tar.xz"}"#;
        assert_eq!(lock(o).unwrap().channel.as_deref(), Some("nixos-25.11"));
        let o = r#"{"type": "indirect", "id": "nixpkgs"}"#;
        assert_eq!(url(o), "flake:nixpkgs");
        assert_eq!(lock(o).unwrap().channel, None);
        // Nothing to follow, or no telling what.
        let o = r#"{"type": "github", "owner": "NixOS", "repo": "nixpkgs", "rev": "abc1234"}"#;
        assert!(lock(o).unwrap_err().contains("pins nixpkgs"));
        let o = r#"{"type": "path", "url": "/home/x/nixpkgs"}"#;
        assert!(lock(o).unwrap_err().contains("comes from a path"));
        assert!(from_lock("{}").is_err());
        assert!(from_lock("nonsense").is_err());
    }

    fn look(kernel: &str, packages: &[&str]) -> Look {
        Look {
            machine: None,
            version: "1".into(),
            kernel: Some(kernel.into()),
            packages: packages.iter().map(|p| p.to_string()).collect(),
        }
    }

    #[test]
    fn a_preview_compares_packages() {
        let now = look(
            "6.18.66",
            &[
                "git-2.51.2",
                "git-2.51.2-doc",
                "jq-1.8.1",
                "nano-8.7",
                "wrapper",
            ],
        );
        let next = look(
            "6.18.67",
            &["git-3.0.0", "jq-1.8.1", "dbus-broker-37", "wrapper"],
        );
        let o = Origins {
            system_path: String::new(),
            by: [("git", "configuration.nix"), ("jq", "configuration.nix")]
                .map(|(n, f)| (n.to_string(), Origin::Listed { file: f.into() }))
                .into(),
        };
        let p = compare(&now, &next, vec![], Some(&o));
        let c = |n: &str| p.changes.iter().find(|c| c.name == n).unwrap();
        assert_eq!(p.changes.len(), 3);
        let git = c("git");
        assert_eq!(git.old.as_deref(), Some("2.51.2"));
        assert_eq!(git.new.as_deref(), Some("3.0.0"));
        assert!(git.major() && git.yours == Some(true));
        assert!(c("dbus-broker").old.is_none() && c("nano").new.is_none());
        assert_eq!(c("nano").yours, Some(false));
        assert_eq!((p.same, p.yours_same), (2, 1));
        assert_eq!(p.kernel, Some(("6.18.66".into(), "6.18.67".into())));
        // Who asked isn't known, and nothing changed.
        let p = compare(&now, &now, vec![], None);
        assert!(p.changes.is_empty() && p.kernel.is_none());
    }

    #[test]
    fn only_the_configs_warnings_count() {
        let said = "warning: Git tree '/x' is dirty\nevaluation warning: 'foo' has been renamed\nevaluation warning: 'foo' has been renamed\nwarning: not writing modified lock file";
        assert_eq!(warnings(said), ["'foo' has been renamed"]);
    }

    #[test]
    fn dates_become_days() {
        assert_eq!(days_from("19700101"), Some(0));
        assert_eq!(days_from("20000301"), Some(11_017));
        assert_eq!(days_from("20251201"), Some(20_423));
        assert_eq!(days_from("20251301"), None);
    }
}
