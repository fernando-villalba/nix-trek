//! The programs nix-trek waits for that can take a while, such as Nix
//! reading a config: kept track of, so that quitting can stop them rather
//! than leave them running with nobody to tell.

use std::collections::BTreeMap;
use std::io::Read;
use std::process::{Child, Command, Output, Stdio};
use std::sync::Mutex;

static RUNNING: Running = Running::new();

/// `Command::output`, for a program that `stop_all` can stop. Nothing is
/// read from stdin.
pub fn output(cmd: &mut Command) -> std::io::Result<Output> {
    RUNNING.output(cmd)
}

/// Runs a program `stop_all` can stop, handing each line of its stderr to
/// `line` as it comes; its stdout is thrown away. Whether it worked.
pub fn each_error_line(cmd: &mut Command, line: impl FnMut(&str)) -> std::io::Result<bool> {
    RUNNING.each_error_line(cmd, line)
}

/// Stops every program `output` is waiting for.
pub fn stop_all() {
    RUNNING.stop_all();
}

struct Running {
    children: Mutex<Children>,
}

struct Children {
    running: BTreeMap<u64, Child>,
    next: u64,
    /// `stop_all` has been: what starts from now on is stopped at once, as
    /// nobody will wait for it.
    stopped: bool,
}

impl Running {
    const fn new() -> Running {
        Running {
            children: Mutex::new(Children {
                running: BTreeMap::new(),
                next: 0,
                stopped: false,
            }),
        }
    }

    /// Keeps track of a program just started, so `stop_all` can stop it.
    fn add(&self, mut child: Child) -> u64 {
        let mut c = self.children.lock().unwrap();
        let id = c.next;
        c.next += 1;
        if c.stopped {
            let _ = child.kill();
        }
        c.running.insert(id, child);
        id
    }

    /// The program `add` returned `id` for, done with: waited for.
    fn wait(&self, id: u64) -> std::io::Result<std::process::ExitStatus> {
        let child = self.children.lock().unwrap().running.remove(&id);
        child.expect("only taken here").wait()
    }

    fn each_error_line(
        &self,
        cmd: &mut Command,
        mut line: impl FnMut(&str),
    ) -> std::io::Result<bool> {
        use std::io::BufRead;
        let mut buf = Vec::new();
        let mut child = cmd
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()?;
        let err = child.stderr.take().expect("piped");
        let id = self.add(child);
        // Bytes that aren't UTF-8 (a file's name) don't end it: a pipe
        // left unread would stop the program.
        let mut err = std::io::BufReader::new(err);
        while err.read_until(b'\n', &mut buf).is_ok_and(|n| n > 0) {
            let l = String::from_utf8_lossy(&buf);
            line(l.trim_end_matches(['\n', '\r']));
            buf.clear();
        }
        Ok(self.wait(id)?.success())
    }

    fn output(&self, cmd: &mut Command) -> std::io::Result<Output> {
        let mut child = cmd
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        let (mut out, mut err) = (
            child.stdout.take().expect("piped"),
            child.stderr.take().expect("piped"),
        );
        let id = self.add(child);
        // Both at once: a full pipe would block it.
        let errors = std::thread::spawn(move || {
            let mut v = Vec::new();
            let _ = err.read_to_end(&mut v);
            v
        });
        let mut stdout = Vec::new();
        let read = out.read_to_end(&mut stdout);
        let stderr = errors.join().unwrap_or_default();
        let status = self.wait(id)?;
        read?;
        Ok(Output {
            status,
            stdout,
            stderr,
        })
    }

    fn stop_all(&self) {
        let mut c = self.children.lock().unwrap();
        c.stopped = true;
        for child in c.running.values_mut() {
            let _ = child.kill();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn output_is_as_commands_have_it() {
        let mut sh = Command::new("sh");
        let o = output(sh.args(["-c", "echo out; echo err >&2; exit 3"])).unwrap();
        assert_eq!(o.stdout, b"out\n");
        assert_eq!(o.stderr, b"err\n");
        assert_eq!(o.status.code(), Some(3));
    }

    #[test]
    fn what_is_waited_for_can_be_stopped() {
        static HERE: Running = Running::new();
        let t = std::time::Instant::now();
        let waiting = std::thread::spawn(|| HERE.output(Command::new("sleep").arg("30")));
        // Until it has started.
        while HERE.children.lock().unwrap().running.is_empty() {
            std::thread::yield_now();
        }
        HERE.stop_all();
        let o = waiting.join().unwrap().unwrap();
        assert!(!o.status.success());
        assert!(t.elapsed().as_secs() < 10);
    }

    #[test]
    fn what_starts_once_all_were_stopped_is_stopped_too() {
        // Quitting stops them all while a page's thread is about to start
        // one: nobody would wait for it, nor stop it.
        static HERE: Running = Running::new();
        HERE.stop_all();
        let t = std::time::Instant::now();
        let o = HERE.output(Command::new("sleep").arg("30")).unwrap();
        assert!(!o.status.success());
        let mut sleep = Command::new("sleep");
        assert!(!HERE.each_error_line(sleep.arg("30"), |_| {}).unwrap());
        assert!(t.elapsed().as_secs() < 10);
    }
}
