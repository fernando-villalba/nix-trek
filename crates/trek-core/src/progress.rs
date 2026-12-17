//! How a download Nix is making is going, for a progress bar: Nix says
//! so in its own log (`--log-format internal-json`), bytes so far and,
//! when the server says, how many in all.

use std::process::Command;
use std::sync::Mutex;
use std::time::Instant;

/// What a long step is doing now. Shared with whoever draws it.
#[derive(Debug, Default)]
pub struct Progress(Mutex<State>);

/// What it's doing, and since when.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    /// Not started, or not saying.
    Waiting,
    /// Downloading: bytes so far, and in all when the server says.
    Downloading { done: u64, total: Option<u64> },
    /// Nix reading your config: it can't say how far along it is.
    Reading,
}

#[derive(Debug)]
struct State {
    phase: Phase,
    since: Instant,
}

impl Default for State {
    fn default() -> Self {
        State {
            phase: Phase::Waiting,
            since: Instant::now(),
        }
    }
}

impl Progress {
    /// What it's doing, and for how many seconds.
    pub fn now(&self) -> (Phase, u64) {
        let s = self.0.lock().unwrap_or_else(|e| e.into_inner());
        (s.phase, s.since.elapsed().as_secs())
    }

    pub(crate) fn set(&self, phase: Phase) {
        let mut s = self.0.lock().unwrap_or_else(|e| e.into_inner());
        // Seconds count from when the phase began, not from each update.
        if std::mem::discriminant(&s.phase) != std::mem::discriminant(&phase) {
            s.since = Instant::now();
        }
        s.phase = phase;
    }
}

/// What reading another nixpkgs may download: its source, compressed
/// (about 32 MB from channels.nixos.org, 44 MB from GitHub). In MiB, as
/// every other size: one unit family.
pub const NIXPKGS_DOWNLOAD: &str = "43 MiB";
const NIXPKGS_BYTES: u64 = 43 << 20;

/// What looking at a target may fetch, before it's looked at: for its row
/// ("looking downloads ~43 MiB"), then in full. A flake's update fetches
/// every input that moved, of sizes nothing says beforehand; a rebuild
/// only what your edits need.
pub fn before_looking(kind: crate::update::Kind) -> Option<(String, String)> {
    use crate::update::Kind;
    match kind {
        Kind::Rebuild => None,
        Kind::Flake => Some((
            "looking downloads the newer inputs".into(),
            "Has Nix lock every input of your flake at its newest, as nix flake update \
             would, and download each that moved, unless it's here already: how much that is \
             isn't known until then. Then Nix reads your config against them. It can take a \
             minute."
                .into(),
        )),
        _ => Some((
            format!("looking downloads ~{NIXPKGS_DOWNLOAD}"),
            format!(
                "Downloads that nixpkgs, about {NIXPKGS_DOWNLOAD}, unless it's here already. \
                 Then Nix reads your config against it. It can take a minute."
            ),
        )),
    }
}

/// How reading a preview's target is going, in words, longest first (the
/// app takes what fits; the CLI the first): a bar while it downloads,
/// measured against what the server says it will send (or, when it
/// doesn't say, about what nixpkgs is), then for how long Nix has been
/// reading, which it can't say more of.
pub fn notes(progress: Option<&Progress>, kind: crate::update::Kind) -> Vec<String> {
    use crate::format::bytes;
    use crate::update::Kind;
    let (phase, secs) = progress.map_or((Phase::Reading, 0), Progress::now);
    let secs = match secs {
        0..2 => String::new(),
        s => format!(" {s} s"),
    };
    match phase {
        Phase::Downloading { done, total } => {
            let (part, of) = match total {
                Some(t) => (
                    done as f64 / t.max(1) as f64,
                    format!("{} of {}", bytes(done), bytes(t)),
                ),
                // Every input of a flake: no telling what it all comes to.
                None if kind == Kind::Flake => {
                    let done = bytes(done);
                    return vec![format!("downloading your inputs  {done}"), done];
                }
                // Past what it was thought to be: only how much so far.
                None if done >= NIXPKGS_BYTES => (0.95, bytes(done)),
                None => (
                    (done as f64 / NIXPKGS_BYTES as f64).min(0.95),
                    format!("{} of about {}", bytes(done), bytes(NIXPKGS_BYTES)),
                ),
            };
            let bar = bar(part, 10);
            let what = match kind {
                Kind::Flake => "your inputs",
                _ => "nixpkgs",
            };
            vec![
                format!("downloading {what}  {bar}  {of}"),
                format!("{bar}  {of}"),
                of,
            ]
        }
        Phase::Reading if kind == Kind::Rebuild => vec![
            format!("reading your config…{secs}"),
            format!("reading…{secs}"),
        ],
        Phase::Reading => vec![
            format!("reading your config against it…{secs}"),
            format!("reading…{secs}"),
        ],
        Phase::Waiting if kind == Kind::Rebuild => vec![format!("reading your config…{secs}")],
        Phase::Waiting if kind == Kind::Flake => vec![format!("getting your inputs…{secs}")],
        Phase::Waiting => vec![format!("getting that nixpkgs…{secs}")],
    }
}

/// A bar `width` cells long, `part` (0 to 1) of it filled.
fn bar(part: f64, width: usize) -> String {
    // Full only when it is: rounded down.
    let filled = ((part.clamp(0.0, 1.0) * width as f64).floor() as usize).min(width);
    format!("{}{}", "█".repeat(filled), "░".repeat(width - filled))
}

/// Runs `cmd` (a `nix` command), following what it downloads in
/// `progress`. Its stderr is Nix's log, read here; if it fails, what Nix
/// said was wrong.
pub(crate) fn follow(mut cmd: Command, progress: &Progress) -> Result<(), String> {
    cmd.args(["--log-format", "internal-json", "-v"]);
    let mut transfers = Transfers::default();
    let mut errors = Vec::new();
    let ran = crate::children::each_error_line(&mut cmd, |line| {
        if let Some(phase) = transfers.read(line) {
            progress.set(phase);
        } else if let Some(e) = error_of(line) {
            errors.push(e);
        }
    });
    match ran {
        Ok(true) => Ok(()),
        Ok(false) => Err(crate::installed::complaint(&errors.join("\n"))),
        Err(e) => Err(format!("could not run Nix: {e}")),
    }
}

/// An error in Nix's log: its message, without colours. Lines that aren't
/// the log's are what Nix said before it began one.
fn error_of(line: &str) -> Option<String> {
    let Some(json) = line.strip_prefix("@nix ") else {
        return Some(line.to_string());
    };
    let v: serde_json::Value = serde_json::from_str(json).ok()?;
    let error = v["action"] == "msg" && v["level"].as_u64() == Some(0);
    let msg = v["msg"].as_str().filter(|_| error)?;
    Some(strip_colours(msg))
}

fn strip_colours(s: &str) -> String {
    let mut out = String::new();
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == '\x1b' {
            // Up to the letter that ends it.
            for c in chars.by_ref() {
                if c.is_ascii_alphabetic() {
                    break;
                }
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// The downloads in a log, by Nix's id for each.
#[derive(Default)]
struct Transfers {
    ids: Vec<u64>,
    /// The biggest one so far: (done, total).
    biggest: Option<(u64, u64)>,
}

impl Transfers {
    /// What a line of the log says of the downloads, if anything.
    fn read(&mut self, line: &str) -> Option<Phase> {
        let json = line.strip_prefix("@nix ")?;
        let v: serde_json::Value = serde_json::from_str(json).ok()?;
        let id = v["id"].as_u64()?;
        match (v["action"].as_str()?, v["type"].as_u64()?) {
            // A file transfer begins.
            ("start", 101) => {
                self.ids.push(id);
                None
            }
            // How far one has got: done, expected (0: not said).
            ("result", 105) if self.ids.contains(&id) => {
                let f = v["fields"].as_array()?;
                let (done, total) = (f.first()?.as_u64()?, f.get(1)?.as_u64()?);
                // Small requests on the way (which commit a branch is at)
                // don't get to stand for the download.
                if self.biggest.is_none_or(|(d, _)| done >= d) {
                    self.biggest = Some((done, total));
                }
                let (done, total) = self.biggest?;
                Some(Phase::Downloading {
                    done,
                    total: (total > 0).then_some(total),
                })
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_log_says_how_far_the_download_has_got() {
        let mut t = Transfers::default();
        let lines = [
            r#"@nix {"action":"start","id":7,"level":4,"parent":0,"text":"downloading 'https://x'","type":101}"#,
            r#"@nix {"action":"result","fields":[0,0,0,0],"id":7,"type":105}"#,
            r#"@nix {"action":"result","fields":[100,400,0,0],"id":7,"type":105}"#,
            // Not a download's.
            r#"@nix {"action":"result","fields":[5,9,0,0],"id":8,"type":105}"#,
            "warning: something",
        ];
        let said: Vec<_> = lines.iter().filter_map(|l| t.read(l)).collect();
        assert_eq!(
            said,
            [
                Phase::Downloading {
                    done: 0,
                    total: None
                },
                Phase::Downloading {
                    done: 100,
                    total: Some(400)
                },
            ]
        );
        // A small request after doesn't stand for it.
        t.read(r#"@nix {"action":"start","id":9,"type":101}"#);
        let after = t.read(r#"@nix {"action":"result","fields":[3,3,0,0],"id":9,"type":105}"#);
        assert_eq!(
            after,
            Some(Phase::Downloading {
                done: 100,
                total: Some(400)
            })
        );
    }

    #[test]
    fn an_error_in_the_log_is_said_plainly() {
        let line = r#"@nix {"action":"msg","level":0,"msg":"\u001b[31;1merror:\u001b[0m cannot find flake"}"#;
        assert_eq!(error_of(line).as_deref(), Some("error: cannot find flake"));
        assert_eq!(
            error_of(r#"@nix {"action":"msg","level":3,"msg":"x"}"#),
            None
        );
        assert_eq!(
            error_of("warning: plain").as_deref(),
            Some("warning: plain")
        );
    }

    #[test]
    fn a_download_shows_a_bar_then_reading_shows_seconds() {
        use crate::update::Kind;
        let p = Progress::default();
        assert_eq!(
            notes(None, Kind::Latest)[0],
            "reading your config against it…"
        );
        p.set(Phase::Downloading {
            done: 16_000_000,
            total: Some(32_000_000),
        });
        let said = notes(Some(&p), Kind::Latest);
        assert!(
            said[0].starts_with("downloading nixpkgs  █████░░░░░  "),
            "{said:?}"
        );
        assert!(said[0].contains(" of "), "{said:?}");
        // Not said how much: measured against what nixpkgs is, and never
        // full until it's done.
        p.set(Phase::Downloading {
            done: 90_000_000,
            total: None,
        });
        let said = notes(Some(&p), Kind::Latest);
        assert!(said[0].contains("█████████░  85.8 MiB"), "{said:?}");
        p.set(Phase::Downloading {
            done: 10 << 20,
            total: None,
        });
        let said = notes(Some(&p), Kind::Latest);
        assert!(
            said[0].contains("██░░░░░░░░  10.0 MiB of about 43"),
            "{said:?}"
        );
        // A flake's inputs: what nixpkgs is says nothing of them all.
        let said = notes(Some(&p), Kind::Flake);
        assert_eq!(said, ["downloading your inputs  10.0 MiB", "10.0 MiB"]);
        p.set(Phase::Reading);
        assert_eq!(
            notes(Some(&p), Kind::Latest)[0],
            "reading your config against it…"
        );
        assert_eq!(notes(None, Kind::Rebuild)[0], "reading your config…");
        assert_eq!(bar(0.0, 4), "░░░░");
        assert_eq!(bar(1.5, 4), "████");
    }

    #[test]
    fn what_looking_fetches_is_said_by_kind() {
        use crate::update::Kind;
        let row = |k| before_looking(k).map(|(row, _)| row);
        assert_eq!(
            row(Kind::Latest).as_deref(),
            Some("looking downloads ~43 MiB")
        );
        assert_eq!(row(Kind::Unstable), row(Kind::Release));
        // A flake update fetches every input, not only nixpkgs.
        assert_eq!(
            row(Kind::Flake).as_deref(),
            Some("looking downloads the newer inputs")
        );
        let (_, full) = before_looking(Kind::Flake).unwrap();
        assert!(!full.contains("MiB"), "{full}");
        assert_eq!(row(Kind::Rebuild), None);
    }

    #[test]
    fn seconds_count_from_when_a_phase_began() {
        let p = Progress::default();
        p.set(Phase::Downloading {
            done: 1,
            total: None,
        });
        p.set(Phase::Downloading {
            done: 2,
            total: None,
        });
        assert!(matches!(p.now().0, Phase::Downloading { done: 2, .. }));
        p.set(Phase::Reading);
        assert_eq!(p.now(), (Phase::Reading, 0));
    }
}
