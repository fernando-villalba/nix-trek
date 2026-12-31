//! Long text answers through a pager, as git, man and Nix give theirs:
//! `$PAGER`, else `less`, only when the answer is taller than the
//! terminal. Scrolling and searching are the pager's; nix-trek writes
//! the same text it would print. With no pager to be found, it prints.

use std::io::Write;
use std::process::{Command, Stdio};

use unicode_width::UnicodeWidthStr;

/// What would show a long answer.
#[derive(Debug, PartialEq, Eq)]
enum Pager {
    /// `$PAGER`, as a shell command line (`less -R`, `bat --plain`).
    Given(String),
    /// `less`, with git's `LESS=FRX` unless `LESS` says otherwise: quit if
    /// it fits after all, keep the colours, leave the text on screen.
    Less,
}

/// The pager to use: `$PAGER` when its program is here (`cat`, or set
/// but empty, is asking for none, as git takes it), else `less` when it's
/// here, else none. `here` says whether a program can be run.
fn choose(given: Option<&str>, here: impl Fn(&str) -> bool) -> Option<Pager> {
    if let Some(line) = given.map(str::trim) {
        let program = line.split_whitespace().next().unwrap_or_default();
        if program.is_empty() || program == "cat" {
            return None;
        }
        // A pager that isn't here would show nothing at all: `less` then.
        if here(program) {
            return Some(Pager::Given(line.to_string()));
        }
    }
    here("less").then_some(Pager::Less)
}

/// Whether `program` can be run: a file someone may run, by its path or
/// on `PATH`. A pager that won't run would show nothing at all.
fn here(program: &str) -> bool {
    use std::os::unix::fs::PermissionsExt;
    let runs = |p: &std::path::Path| {
        std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
    };
    if program.contains('/') {
        return runs(std::path::Path::new(program));
    }
    let path = std::env::var_os("PATH").unwrap_or_default();
    std::env::split_paths(&path).any(|d| runs(&d.join(program)))
}

/// How many terminal rows `text` takes at `columns` wide: a long line
/// wraps, a colour code takes none.
fn rows(text: &str, columns: usize) -> usize {
    let columns = columns.max(1);
    text.lines()
        .map(|l| visible(l).width().div_ceil(columns).max(1))
        .sum()
}

/// `line` without its colour codes (`ESC [ … m`).
fn visible(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        if c == '\x1b' {
            // To the letter that ends the code.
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

/// Shows `text` in a pager when it's taller than the terminal; false when
/// it wasn't (it fits, there's no terminal size or no pager, or the pager
/// wouldn't start), for the caller to print it.
pub fn page(text: &str) -> bool {
    let Ok((columns, height)) = ratatui::crossterm::terminal::size() else {
        return false;
    };
    // The shell's prompt takes the last row. A terminal that says it has
    // none (a container's, a serial console) is one whose size is unknown.
    if height == 0 || rows(text, columns.into()) < height.into() {
        return false;
    }
    let Some(pager) = choose(std::env::var("PAGER").ok().as_deref(), here) else {
        return false;
    };
    let mut cmd = match &pager {
        Pager::Given(line) => {
            let mut c = Command::new("sh");
            c.args(["-c", line]);
            c
        }
        Pager::Less => Command::new("less"),
    };
    // As git sets them, unless they're set: less's FRX, and lv's -c for
    // colour.
    for (var, value) in [("LESS", "FRX"), ("LV", "-c")] {
        if std::env::var_os(var).is_none() {
            cmd.env(var, value);
        }
    }
    let Ok(mut child) = cmd.stdin(Stdio::piped()).spawn() else {
        return false;
    };
    // The terminal is the pager's now. Ctrl-C there is for it (less stops
    // a search with it), not for ending nix-trek under it; and quitting
    // before the end closes the pipe, which mustn't end nix-trek either.
    // After the spawn, so the pager doesn't inherit either.
    // SAFETY: setting a signal disposition to ignore is always sound.
    unsafe {
        libc::signal(libc::SIGINT, libc::SIG_IGN);
        libc::signal(libc::SIGPIPE, libc::SIG_IGN);
    }
    if let Some(mut stdin) = child.stdin.take() {
        // Quitting early is a closed pipe: nothing more to show.
        let _ = stdin.write_all(text.as_bytes());
    }
    let _ = child.wait();
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pager_is_pager_if_here_else_less_else_none() {
        let all = |_: &str| true;
        assert_eq!(
            choose(Some("less -R"), all),
            Some(Pager::Given("less -R".into()))
        );
        assert_eq!(
            choose(Some("  bat --plain "), all),
            Some(Pager::Given("bat --plain".into()))
        );
        // Unset: less.
        assert_eq!(choose(None, all), Some(Pager::Less));
        // `cat`, or set but empty, is asking for no pager.
        assert_eq!(choose(Some("cat"), all), None);
        assert_eq!(choose(Some(""), all), None);
        assert_eq!(choose(Some(" "), all), None);
        // A pager that isn't here: less, and without less, none.
        let only_less = |p: &str| p == "less";
        assert_eq!(choose(Some("moar"), only_less), Some(Pager::Less));
        assert_eq!(choose(Some("moar"), |_| false), None);
        assert_eq!(choose(None, |_| false), None);
    }

    #[test]
    fn rows_count_what_wraps_and_not_colour() {
        assert_eq!(rows("a\nb\n", 80), 2);
        // An empty line still takes a row.
        assert_eq!(rows("a\n\nb", 80), 3);
        // 10 wide at 4 columns: three rows.
        assert_eq!(rows("0123456789", 4), 3);
        // Colour codes take no room.
        assert_eq!(rows("\x1b[38;5;115m0123\x1b[0m", 4), 1);
        assert_eq!(rows("\x1b[1mWHY\x1b[0m  path", 80), 1);
        // Wide characters count as two.
        assert_eq!(rows("ああ", 3), 2);
    }

    #[test]
    fn a_program_is_found_on_path_or_by_its_path() {
        assert!(here("sh"));
        assert!(here("/bin/sh"));
        assert!(!here("no-such-pager-anywhere"));
        assert!(!here("/no/such/pager"));
        // A file that can't be run isn't one.
        let Some(dir) = std::env::var_os("TMPDIR").map(std::path::PathBuf::from) else {
            return;
        };
        let file = dir.join(format!("nix-trek-pager-test-{}", std::process::id()));
        std::fs::write(&file, "").unwrap();
        let can_not_run = !here(&file.to_string_lossy());
        std::fs::remove_file(&file).unwrap();
        assert!(can_not_run);
    }
}
