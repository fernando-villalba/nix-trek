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

    /// For tests elsewhere: as if Nix had said so.
    #[doc(hidden)]
    pub fn set_for_test(&self, phase: Phase) {
        self.set(phase);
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

/// Runs `cmd` (a `nix` command), following what it downloads in
/// `progress`. Its stderr is Nix's log, read here: only whether it worked
/// comes back.
pub(crate) fn follow(mut cmd: Command, progress: &Progress) -> bool {
    cmd.args(["--log-format", "internal-json", "-v"]);
    let mut transfers = Transfers::default();
    crate::children::each_error_line(&mut cmd, |line| {
        if let Some(phase) = transfers.read(line) {
            progress.set(phase);
        }
    })
    .unwrap_or(false)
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
