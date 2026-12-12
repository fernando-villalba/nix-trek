//! Copying to the clipboard without a clipboard library: a clipboard
//! program when there is one, tmux's buffer inside tmux, and otherwise the
//! OSC 52 escape sequence, which asks the terminal to do it (many do, also
//! over SSH; some ignore it). What it says is what it knows: it never says
//! "copied" when it only asked.

use std::io::Write;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// Where copied text went.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Copied {
    /// A clipboard program took it.
    Program(&'static str),
    /// tmux's paste buffer took it, and tmux passes it on to the terminal's
    /// clipboard where it can.
    Tmux,
    /// Only the terminal was asked: it may not have done it.
    Asked,
    /// Nothing took it: no clipboard program, and GNU screen passes no
    /// request on to the terminal.
    Nowhere,
    /// A picture of the app copies nothing.
    Picture,
}

impl Copied {
    /// Whether the text is surely there to paste.
    pub fn sure(self) -> bool {
        matches!(self, Copied::Program(_) | Copied::Tmux | Copied::Picture)
    }

    /// What to say about copying `what` ("the command", a path).
    pub fn said(self, what: &str) -> String {
        match self {
            // Which program took it is nothing anyone can act on.
            Copied::Program(_) => format!("copied {what}"),
            Copied::Tmux => format!("copied {what} into tmux"),
            Copied::Asked => {
                format!("asked your terminal to copy {what}; not every terminal does")
            }
            Copied::Nowhere => format!(
                "couldn't copy {what}: no clipboard program (wl-copy, xclip), and screen passes nothing on"
            ),
            Copied::Picture => format!("copied {what} (a picture: not really)"),
        }
    }
}

/// What the environment says about where nix-trek runs.
#[derive(Debug, Default, Clone, Copy)]
struct Place {
    wayland: bool,
    x11: bool,
    /// Logged in over SSH: a clipboard program here is the far machine's.
    ssh: bool,
    tmux: bool,
    /// GNU screen, which neither passes OSC 52 on nor keeps a long one
    /// whole (it prints the rest over the app). Only STY says so: tmux
    /// often sets TERM to screen too, and TMUX is lost over ssh and under
    /// sudo, so TERM can't tell them apart. Where STY is lost the same
    /// way, the terminal is still asked.
    screen: bool,
}

impl Place {
    fn here() -> Place {
        Place::from_env(|v| std::env::var_os(v))
    }

    fn from_env(var: impl Fn(&str) -> Option<std::ffi::OsString>) -> Place {
        let set = |v: &str| var(v).is_some_and(|s| !s.is_empty());
        let tmux = set("TMUX");
        Place {
            wayland: set("WAYLAND_DISPLAY"),
            x11: set("DISPLAY"),
            ssh: set("SSH_CONNECTION") || set("SSH_TTY"),
            tmux,
            screen: !tmux && set("STY"),
        }
    }

    /// What to try, in order, and how each is said.
    fn programs(self) -> Vec<(&'static str, &'static [&'static str], Copied)> {
        let mut v: Vec<(&'static str, &'static [&'static str], Copied)> = Vec::new();
        // Over SSH these would fill the far machine's clipboard; X reaches
        // the near one only when it's forwarded, which DISPLAY says.
        if !self.ssh {
            v.push(("pbcopy", &[], Copied::Program("pbcopy")));
            if self.wayland {
                v.push(("wl-copy", &[], Copied::Program("wl-copy")));
            }
        }
        if self.x11 {
            let xclip: &[&str] = &["-selection", "clipboard"];
            v.push(("xclip", xclip, Copied::Program("xclip")));
            v.push(("xsel", &["--clipboard", "--input"], Copied::Program("xsel")));
        }
        if self.tmux {
            v.push(("tmux", &["load-buffer", "-w", "-"], Copied::Tmux));
        }
        v
    }
}

/// How long copying may take in all: a clipboard program that hangs (X
/// over a connection that's gone) mustn't freeze the app.
const LIMIT: Duration = Duration::from_secs(1);

/// Copies `text`, and says where it went.
pub fn copy(text: &str) -> Copied {
    if cfg!(test) || std::env::var_os("NIX_TREK_SNAPSHOT").is_some() {
        return Copied::Picture;
    }
    let place = Place::here();
    let until = Instant::now() + LIMIT;
    for (program, args, said) in place.programs() {
        let Some(left) = until.checked_duration_since(Instant::now()) else {
            break;
        };
        let mut cmd = Command::new(program);
        cmd.args(args);
        if gave(cmd, text, left) {
            return said;
        }
    }
    if place.screen {
        return Copied::Nowhere;
    }
    let mut out = std::io::stdout();
    let _ = write!(out, "\x1b]52;c;{}\x07", base64(text.as_bytes()));
    let _ = out.flush();
    Copied::Asked
}

/// Whether `cmd` took `text` on its input and ended well within `limit`.
/// One that hasn't ended by then is stopped; it is always waited for.
fn gave(mut cmd: Command, text: &str, limit: Duration) -> bool {
    let child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
    let Ok(mut child) = child else {
        return false;
    };
    // Written from a thread of its own: to a program that doesn't read,
    // the writing would block too.
    let input = child.stdin.take().map(|mut stdin| {
        let text = text.to_string();
        std::thread::spawn(move || stdin.write_all(text.as_bytes()).is_ok())
    });
    let until = Instant::now() + limit;
    let ended = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) if Instant::now() < until => std::thread::sleep(Duration::from_millis(10)),
            _ => break None,
        }
    };
    if ended.is_none() {
        let _ = child.kill();
        let _ = child.wait();
    }
    // Its input closes as it ends, so the writing ends too, unless a
    // program it started holds it open: then that's left to end by itself.
    let written = input.is_some_and(|t| {
        while !t.is_finished() && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(10));
        }
        t.is_finished() && t.join().unwrap_or(false)
    });
    written && ended.is_some_and(|s| s.success())
}

pub fn base64(input: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b = [
            chunk[0],
            *chunk.get(1).unwrap_or(&0),
            *chunk.get(2).unwrap_or(&0),
        ];
        let n = (b[0] as u32) << 16 | (b[1] as u32) << 8 | b[2] as u32;
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(T[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_matches_rfc4648() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
        assert_eq!(base64(b"foobar"), "Zm9vYmFy");
    }

    fn names(p: Place) -> Vec<&'static str> {
        p.programs().into_iter().map(|(n, ..)| n).collect()
    }

    #[test]
    fn over_ssh_only_what_reaches_the_near_machine_is_tried() {
        let desk = Place {
            wayland: true,
            x11: true,
            ..Place::default()
        };
        assert_eq!(names(desk), ["pbcopy", "wl-copy", "xclip", "xsel"]);
        // Over SSH, pbcopy and wl-copy would fill the far machine's
        // clipboard; X forwarded reaches the near one.
        let far = Place { ssh: true, ..desk };
        assert_eq!(names(far), ["xclip", "xsel"]);
        // In tmux, its buffer.
        let tmux = Place {
            ssh: true,
            tmux: true,
            ..Place::default()
        };
        assert_eq!(names(tmux), ["tmux"]);
    }

    #[test]
    fn gnu_screen_is_told_from_tmux() {
        let place = |vars: &[(&str, &str)]| {
            let vars: Vec<(String, String)> = vars
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect();
            Place::from_env(move |v| {
                let found = vars.iter().find(|(k, _)| k == v);
                found.map(|(_, x)| x.into())
            })
        };
        let screen = [("STY", "1.pts-0.host"), ("TERM", "screen.xterm-256color")];
        assert!(place(&screen).screen);
        // tmux calls itself screen too.
        assert!(!place(&[("TERM", "screen-256color"), ("TMUX", "/tmp/t,1,0")]).screen);
        // ssh from a tmux pane: TERM comes along, TMUX doesn't.
        let ssh = [
            ("TERM", "screen-256color"),
            ("SSH_CONNECTION", "10.0.0.2 50000 10.0.0.1 22"),
            ("SSH_TTY", "/dev/pts/3"),
        ];
        assert!(!place(&ssh).screen);
        // sudo nix-trek in tmux: sudo keeps TERM and drops TMUX.
        let sudo = [("TERM", "tmux-256color"), ("SUDO_USER", "me")];
        assert!(!place(&sudo).screen);
        assert!(!place(&[("TERM", "screen-256color"), ("SUDO_USER", "me")]).screen);
        assert!(!place(&[("TERM", "xterm-256color")]).screen);
    }

    #[test]
    fn only_a_program_that_took_it_counts() {
        assert!(Copied::Program("pbcopy").sure() && Copied::Tmux.sure());
        assert!(!Copied::Asked.sure() && !Copied::Nowhere.sure());
        assert_eq!(Copied::Program("pbcopy").said("it"), "copied it");
        assert_eq!(
            Copied::Asked.said("the command"),
            "asked your terminal to copy the command; not every terminal does"
        );
        let sh = |script: &str| {
            let mut c = Command::new("sh");
            c.args(["-c", script]);
            c
        };
        assert!(gave(sh("cat >/dev/null"), "hello", LIMIT));
        assert!(!gave(sh("cat >/dev/null; exit 1"), "hello", LIMIT));
        assert!(!gave(Command::new("/nonexistent/xclip"), "hello", LIMIT));
    }

    #[test]
    fn a_program_that_hangs_is_given_up_on() {
        // It never reads, nor ends, and what it's given is more than a
        // pipe holds; nor does what it starts.
        let mut sh = Command::new("sh");
        sh.args(["-c", "sleep 30; true"]);
        let t = Instant::now();
        assert!(!gave(sh, &"x".repeat(1 << 20), Duration::from_millis(300)));
        assert!(t.elapsed() < Duration::from_secs(5));
    }
}
