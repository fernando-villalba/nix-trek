//! Copying to the clipboard without a clipboard library: a clipboard
//! program when there is one, tmux's buffer inside tmux, and otherwise the
//! OSC 52 escape sequence, which asks the terminal to do it (many do, also
//! over SSH; some ignore it). What it says is what it knows: it never says
//! "copied" when it only asked.

use std::io::Write;
use std::process::{Command, Stdio};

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
            Copied::Program(p) => format!("copied {what} ({p})"),
            Copied::Tmux => format!("copied {what} into tmux"),
            Copied::Asked => {
                format!("asked your terminal to copy {what}; not every terminal does")
            }
            Copied::Picture => format!("copied {what} (a picture: not really)"),
        }
    }
}

/// What the environment says about where nix-trek runs.
#[derive(Debug, Default, Clone, Copy)]
struct Place {
    wayland: bool,
    x11: bool,
    tmux: bool,
}

impl Place {
    fn here() -> Place {
        let set = |v: &str| std::env::var_os(v).is_some_and(|s| !s.is_empty());
        Place {
            wayland: set("WAYLAND_DISPLAY"),
            x11: set("DISPLAY"),
            tmux: set("TMUX"),
        }
    }

    /// What to try, in order, and how each is said.
    fn programs(self) -> Vec<(&'static str, &'static [&'static str], Copied)> {
        let mut v: Vec<(&'static str, &'static [&'static str], Copied)> = Vec::new();
        v.push(("pbcopy", &[], Copied::Program("pbcopy")));
        if self.wayland {
            v.push(("wl-copy", &[], Copied::Program("wl-copy")));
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

/// Copies `text`, and says where it went.
pub fn copy(text: &str) -> Copied {
    if cfg!(test) || std::env::var_os("NIX_TREK_SNAPSHOT").is_some() {
        return Copied::Picture;
    }
    let place = Place::here();
    for (program, args, said) in place.programs() {
        let mut cmd = Command::new(program);
        cmd.args(args);
        if gave(cmd, text) {
            return said;
        }
    }
    let mut out = std::io::stdout();
    let _ = write!(out, "\x1b]52;c;{}\x07", base64(text.as_bytes()));
    let _ = out.flush();
    Copied::Asked
}

/// Whether `cmd` took `text` on its input and ended well.
fn gave(mut cmd: Command, text: &str) -> bool {
    let child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
    let Ok(mut child) = child else {
        return false;
    };
    let written = child
        .stdin
        .take()
        .is_some_and(|mut s| s.write_all(text.as_bytes()).is_ok());
    written && child.wait().is_ok_and(|s| s.success())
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
    fn what_is_tried_where() {
        let desk = Place {
            wayland: true,
            x11: true,
            ..Place::default()
        };
        assert_eq!(names(desk), ["pbcopy", "wl-copy", "xclip", "xsel"]);
        // In tmux, its buffer.
        let tmux = Place {
            tmux: true,
            ..Place::default()
        };
        assert_eq!(names(tmux), ["pbcopy", "tmux"]);
    }

    #[test]
    fn only_a_program_that_took_it_counts() {
        assert!(Copied::Program("pbcopy").sure() && Copied::Tmux.sure());
        assert!(!Copied::Asked.sure());
        assert_eq!(
            Copied::Asked.said("the command"),
            "asked your terminal to copy the command; not every terminal does"
        );
        let sh = |script: &str| {
            let mut c = Command::new("sh");
            c.args(["-c", script]);
            c
        };
        assert!(gave(sh("cat >/dev/null"), "hello"));
        assert!(!gave(sh("cat >/dev/null; exit 1"), "hello"));
        assert!(!gave(Command::new("/nonexistent/xclip"), "hello"));
    }
}
