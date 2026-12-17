//! The programs nix-trek waits for that can take a while, such as Nix
//! reading a config: kept track of, so that quitting can stop them rather
//! than leave them running with nobody to tell.

use std::collections::BTreeMap;
use std::io::Read;
use std::process::{Child, Command, Output, Stdio};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

static RUNNING: Running = Running::new();

/// `Command::output`, for a program that `stop_all` can stop. Nothing is
/// read from stdin.
pub fn output(cmd: &mut Command) -> std::io::Result<Output> {
    RUNNING.output(cmd, None)
}

/// `output`, for a program that should answer at once: one still running
/// after `limit` is stopped, and the error is `ErrorKind::TimedOut`.
pub fn output_within(cmd: &mut Command, limit: Duration) -> std::io::Result<Output> {
    RUNNING.output(cmd, Some(limit))
}

/// What a load is waiting on: a program it ran, since when, and how long
/// it gets (none: as long as it takes). So a face can say why the load
/// takes long rather than look frozen.
/// One wait: its id, the command, since when, and its limit.
type Wait = (u64, String, std::time::Instant, Option<Duration>);
static WAITS: Mutex<Vec<Wait>> = Mutex::new(Vec::new());
static NEXT_WAIT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Kept while `what` runs: `waiting` lists it until this is dropped.
pub struct Waiting(u64);

/// Says, until the guard is dropped, that a load waits on `what`.
pub fn waiting_on(what: String, limit: Option<Duration>) -> Waiting {
    let id = NEXT_WAIT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    if let Ok(mut w) = WAITS.lock() {
        w.push((id, what, std::time::Instant::now(), limit));
    }
    Waiting(id)
}

impl Drop for Waiting {
    fn drop(&mut self) {
        if let Ok(mut w) = WAITS.lock() {
            w.retain(|e| e.0 != self.0);
        }
    }
}

/// What is being waited on for at least `over`, longest first, in words:
/// "waiting for Nix to answer `nix config show`: 6 s, it gets 15".
pub fn waiting(over: Duration) -> Vec<String> {
    let Ok(w) = WAITS.lock() else {
        return Vec::new();
    };
    let mut long: Vec<_> = w.iter().filter(|e| e.2.elapsed() >= over).collect();
    long.sort_by_key(|e| e.2);
    long.iter()
        .map(|(_, what, since, limit)| {
            let s = since.elapsed().as_secs();
            match limit {
                Some(l) => format!(
                    "waiting for Nix to answer `{what}`: {s} s, it gets {}",
                    l.as_secs()
                ),
                None => format!("waiting for Nix to answer `{what}`: {s} s"),
            }
        })
        .collect()
}

/// The command, as typed, without the options nix-trek adds for itself:
/// `nix config show`, `nix --version`.
pub fn command_words(c: &Command) -> String {
    let mut words = vec![c.get_program().to_string_lossy().into_owned()];
    let mut skip = false;
    for a in c.get_args().map(|a| a.to_string_lossy().into_owned()) {
        match (skip, a.as_str()) {
            (true, _) => skip = false,
            // Its value follows it.
            (false, "--extra-experimental-features") => skip = true,
            (false, "--json") => {}
            _ => words.push(a),
        }
    }
    words.join(" ")
}

/// Says what a program run by `output_within` didn't do, in words:
/// "took over 15s" or the error.
pub fn failed(e: &std::io::Error) -> String {
    match e.kind() {
        std::io::ErrorKind::TimedOut => e.to_string(),
        _ => format!("could not run it: {e}"),
    }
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

    fn output(&self, cmd: &mut Command, limit: Option<Duration>) -> std::io::Result<Output> {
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
        let late = AtomicBool::new(false);
        let (done, finished) = std::sync::mpsc::channel::<()>();
        std::thread::scope(|s| {
            if let Some(limit) = limit {
                let late = &late;
                s.spawn(move || {
                    let waited = finished.recv_timeout(limit);
                    if waited == Err(std::sync::mpsc::RecvTimeoutError::Timeout)
                        && let Some(c) = self.children.lock().unwrap().running.get_mut(&id)
                    {
                        late.store(true, Ordering::Relaxed);
                        let _ = c.kill();
                    }
                });
            }
            let o = self.read_out(id, &mut out, &mut err);
            let _ = done.send(());
            o
        })
        .and_then(|o| match limit {
            Some(limit) if late.load(Ordering::Relaxed) => Err(std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                format!("took over {limit:?}"),
            )),
            _ => Ok(o),
        })
    }

    /// Reads all a program says and waits for it to end.
    fn read_out(
        &self,
        id: u64,
        out: &mut std::process::ChildStdout,
        err: &mut std::process::ChildStderr,
    ) -> std::io::Result<Output> {
        // Both at once: a full pipe would block it.
        let (read, stderr) = std::thread::scope(|s| {
            let errors = s.spawn(|| {
                let mut v = Vec::new();
                let _ = err.read_to_end(&mut v);
                v
            });
            let mut stdout = Vec::new();
            let read = out.read_to_end(&mut stdout).map(|_| stdout);
            (read, errors.join().unwrap_or_default())
        });
        let status = self.wait(id)?;
        let stdout = read?;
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
    fn a_program_that_doesnt_answer_in_time_is_stopped_and_says_so() {
        // A wedged Nix daemon: `nix store info` would wait for ever.
        let t = std::time::Instant::now();
        let mut sleep = Command::new("sleep");
        let e = output_within(sleep.arg("30"), Duration::from_millis(200)).unwrap_err();
        assert_eq!(e.kind(), std::io::ErrorKind::TimedOut);
        assert_eq!(failed(&e), "took over 200ms");
        assert!(t.elapsed().as_secs() < 10);
        // One that answers in time is as `output` has it.
        let mut sh = Command::new("sh");
        let o = output_within(sh.args(["-c", "echo out; exit 3"]), Duration::from_secs(30));
        let o = o.unwrap();
        assert_eq!((o.stdout, o.status.code()), (b"out\n".to_vec(), Some(3)));
    }

    #[test]
    fn what_is_waited_for_can_be_stopped() {
        static HERE: Running = Running::new();
        let t = std::time::Instant::now();
        let waiting = std::thread::spawn(|| HERE.output(Command::new("sleep").arg("30"), None));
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
        let o = HERE.output(Command::new("sleep").arg("30"), None).unwrap();
        assert!(!o.status.success());
        let mut sleep = Command::new("sleep");
        assert!(!HERE.each_error_line(sleep.arg("30"), |_| {}).unwrap());
        assert!(t.elapsed().as_secs() < 10);
    }
}
