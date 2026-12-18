//! How nix-trek hands a flake to Nix: by its folder, as `nixos-rebuild`
//! does, so that Nix itself finds the Git repo it's in and takes only the
//! files Git knows. `builtins.getFlake` of a plain folder would copy all of
//! it into the store instead, ignored files and `.git` too.

use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde::Deserialize;

/// What `nixos-rebuild --flake dir#name` builds, or a part of it:
/// `dir#nixosConfigurations."name"` followed by `rest` (".config.x").
pub fn system(dir: &str, name: &str, rest: &str) -> String {
    format!("{}.{}{rest}", systems(dir), string(name))
}

/// All of a flake's systems: `dir#nixosConfigurations`.
pub fn systems(dir: &str) -> String {
    format!("{dir}#nixosConfigurations")
}

/// Text as a Nix string, to put in an expression. Nix reads a carriage
/// return in a string as a line break, so it is written as an escape.
pub fn string(s: &str) -> String {
    let s = s
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace("${", "\\${")
        .replace('\r', "\\r");
    format!("\"{s}\"")
}

/// A flake as Nix resolves its folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Resolved {
    /// `git+file:///repo?dir=sub` in a Git repo, `path:/folder` only
    /// outside one: what to hand `builtins.getFlake`, which would take a
    /// plain folder as a `path:` flake.
    pub url: String,
    /// The folder Nix copies into the store: the top of the Git repo, or
    /// the flake's own folder outside Git. `None`: it isn't on this machine.
    pub folder: Option<String>,
    /// Where it's copied to.
    pub store: Option<String>,
    /// The folder of its flake.nix, for a flake given as a path (`folder`).
    pub flake_nix: Option<PathBuf>,
}

/// The flake in `dir`, as Nix resolves it from the command line.
pub(crate) fn resolved(dir: &str) -> Result<Resolved, String> {
    let flake_nix = folder(dir)?;
    let mut c = Command::new("nix");
    c.args(["--extra-experimental-features", "nix-command flakes"])
        .args(["flake", "metadata", "--json", "--no-write-lock-file"])
        .arg(dir)
        .stdin(Stdio::null());
    offline(&mut c);
    trust_repo(&mut c, dir);
    let resolved = crate::installed::read::<Metadata>(c)?.resolved();
    Ok(Resolved {
        flake_nix,
        ..resolved
    })
}

/// The folder whose flake.nix Nix reads, for a flake given as a path
/// (`/cfg`, `/cfg/hosts`, `/cfg?dir=sub`), found as Nix finds it: a folder
/// without one is looked above, up to the top of its Git repo, the edge of
/// its disk or `/`; then `?dir=sub` takes `sub` of what was found. Said
/// before Nix is asked, which would copy the folder into the store and then
/// name the copy. `Ok(None)`: not a path (`github:me/cfg`), Nix's to make
/// sense of. A `?dir=` Nix refuses in a Git repo's subfolder is left to Nix
/// to say.
pub(crate) fn folder(flake: &str) -> Result<Option<PathBuf>, String> {
    if !flake.starts_with('/') {
        return Ok(None);
    }
    let (given, rest) = flake.split_at(flake.find(['?', '#']).unwrap_or(flake.len()));
    let query = rest.strip_prefix('?').unwrap_or("");
    let query = query.split('#').next().unwrap_or("");
    let sub = match query.split('&').find_map(|kv| kv.strip_prefix("dir=")) {
        Some(d) => {
            Some(unescape(d).ok_or_else(|| format!("{flake}: dir={d} isn't a folder's name"))?)
        }
        None => None,
    };
    let mut path = std::fs::canonicalize(given).map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => format!("there is no folder {given}"),
        _ => format!("{given}: {e}"),
    })?;
    if !path.is_dir() {
        // Nix takes `/cfg/flake.nix` to mean `/cfg`.
        if path.file_name() != Some("flake.nix".as_ref()) {
            return Err(format!("{given} is a file, not a folder"));
        }
        path.pop();
    }
    let has = |p: &Path, name: &str| p.join(name).symlink_metadata().is_ok();
    let disk = |p: &Path| p.symlink_metadata().map(|m| m.dev()).ok();
    let start = disk(&path);
    while !has(&path, "flake.nix") {
        let edge = if has(&path, ".git") {
            Some(" in its Git repo")
        } else if disk(&path) != start {
            Some(" on its disk")
        } else {
            None
        };
        match path.parent() {
            // Nix doesn't look in `/` itself on its way up.
            Some(up) if edge.is_none() && up != Path::new("/") => path = up.to_path_buf(),
            _ => {
                let edge = edge.unwrap_or("");
                return Err(format!(
                    "there is no flake.nix in {given} or a folder above it{edge}"
                ));
            }
        }
    }
    if let Some(sub) = sub {
        path.push(sub);
        if !has(&path, "flake.nix") {
            return Err(format!("there is no flake.nix in {}", path.display()));
        }
    }
    Ok(Some(path))
}

/// Keeps a `nix` command off the network. `--offline` alone doesn't: Nix
/// still fetches what isn't here, a flake's inputs or a `fetchTarball`.
/// With every proxy a closed port, those fail at once, and Git is let use
/// local repos only (no password prompts either).
pub(crate) fn offline(c: &mut Command) {
    no_network(c);
    c.arg("--offline");
}

/// The same for commands that don't take `--offline` (`nix-instantiate`):
/// what was downloaded before counts as up to date, however old.
pub(crate) fn no_network(c: &mut Command) {
    for v in [
        "http_proxy",
        "https_proxy",
        "all_proxy",
        "HTTPS_PROXY",
        "ALL_PROXY",
    ] {
        c.env(v, CLOSED);
    }
    c.env_remove("no_proxy")
        .env_remove("NO_PROXY")
        .env("GIT_ALLOW_PROTOCOL", "file")
        .args(["--option", "substitute", "false"]);
    quiet_fetch(c);
}

/// What a read keeps even when Nix may download: only what is
/// missing is fetched, what was fetched before isn't refreshed (a config
/// given as `github:me/cfg` stays the one you had), and nothing asks for a
/// password or a host key on the terminal, which the app has.
pub(crate) fn quiet_fetch(c: &mut Command) {
    use std::os::unix::process::CommandExt;
    c.env("GIT_TERMINAL_PROMPT", "0")
        .args(["--option", "download-attempts", "1"])
        .args(["--option", "tarball-ttl", "4294967295"]);
    // Away from the terminal, so ssh can't ask there either, whatever
    // command Git has it run (`core.sshCommand` stays yours).
    // SAFETY: between fork and exec only setsid, which is
    // async-signal-safe.
    unsafe {
        c.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }
}

/// Fetches a flake's inputs that aren't here (after an offline read said
/// it needs one): `nix flake archive`, which evaluates only the top of
/// flake.nix, purely, never your config, so nothing of yours can go
/// anywhere. All its inputs, not only the one named; with no lock file, or
/// one that lacks an input, the newest of what isn't locked. The lock file
/// is left as it was, and the read after is offline as ever.
pub(crate) fn fetch_inputs(dir: &str) -> Result<(), String> {
    let mut c = Command::new("nix");
    c.args(["--extra-experimental-features", "nix-command flakes"])
        .args(["flake", "archive", "--json", "--no-write-lock-file"])
        .arg(dir)
        .stdin(Stdio::null())
        .stdout(Stdio::null());
    quiet_fetch(&mut c);
    trust_repo(&mut c, dir);
    let out = crate::children::output(&mut c).map_err(|e| format!("could not run Nix: {e}"))?;
    match out.status.success() {
        true => Ok(()),
        false => Err(crate::installed::complaint(&String::from_utf8_lossy(
            &out.stderr,
        ))),
    }
}

/// Lets Nix read the Git repo a flake in `dir` is in when somebody else
/// owns it (a root-owned /etc/nixos, read as you), for this command only.
/// Git refuses such a repo because its settings could run commands as you;
/// but this is the repo your system is built from, and whoever owns it
/// already decides what runs at the next rebuild. Nix's Git (libgit2)
/// heeds no switch in the environment, only Git's settings files, so the
/// command gets a settings folder of its own: your Git settings, included,
/// and that one repo trusted; Nix's own folder in it is a link to yours.
/// Your settings themselves are left alone.
pub(crate) fn trust_repo(c: &mut Command, dir: &str) {
    let Ok(Some(mut top)) = folder(dir) else {
        return;
    };
    while !top.join(".git").exists() {
        if !top.pop() {
            return;
        }
    }
    let theirs = top.metadata().is_ok_and(|m| !crate::system::is_mine(&m));
    if !theirs {
        return;
    }
    let yours = match std::env::var_os("XDG_CONFIG_HOME").filter(|v| !v.is_empty()) {
        Some(x) => PathBuf::from(x),
        None => match std::env::var_os("HOME") {
            Some(h) => PathBuf::from(h).join(".config"),
            None => return,
        },
    };
    let Some(kept) = crate::config::kept_dir() else {
        return;
    };
    let top = top.to_string_lossy().into_owned();
    let here = kept.join(format!("git-{:016x}", crate::config::fnv(&top)));
    let _ = std::fs::create_dir_all(here.join("git"));
    // Nix's settings: yours, wherever they are now.
    let nix = here.join("nix");
    if std::fs::read_link(&nix).ok() != Some(yours.join("nix")) {
        let _ = std::fs::remove_file(&nix);
        let _ = std::os::unix::fs::symlink(yours.join("nix"), &nix);
    }
    let quoted = |s: &str| format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""));
    let settings = format!(
        "[include]\n\tpath = {}\n[safe]\n\tdirectory = {}\n",
        quoted(&yours.join("git/config").to_string_lossy()),
        quoted(&top)
    );
    // Written beside and moved into place: another read at the same
    // moment never sees it half written.
    let tmp = here.join(format!("git/config.{}", std::process::id()));
    let written = crate::dirs::write_whole(&tmp, &here.join("git/config"), |tmp| {
        std::fs::write(tmp, settings)
    })
    .is_ok();
    if written {
        c.env("XDG_CONFIG_HOME", &here);
    }
}

/// A port nothing listens on.
const CLOSED: &str = "http://127.0.0.1:9";

/// What of `nix flake metadata --json` says where the flake is.
#[derive(Deserialize)]
struct Metadata {
    #[serde(rename = "resolvedUrl")]
    url: String,
    resolved: Place,
    path: Option<String>,
}

#[derive(Deserialize)]
struct Place {
    #[serde(rename = "type")]
    kind: String,
    url: Option<String>,
    path: Option<String>,
}

impl Metadata {
    fn resolved(self) -> Resolved {
        let p = self.resolved;
        let folder = match p.kind.as_str() {
            "git" => p.url.as_deref().and_then(file_path),
            "path" => p.path,
            _ => None,
        };
        Resolved {
            url: self.url,
            folder,
            store: self.path,
            flake_nix: None,
        }
    }
}

/// The path of a `file://` URL, its `%xx` escapes undone.
fn file_path(url: &str) -> Option<String> {
    unescape(url.strip_prefix("file://")?)
}

/// Text from a URL with its `%xx` escapes undone.
fn unescape(s: &str) -> Option<String> {
    let mut rest = s.bytes();
    let mut out = Vec::new();
    while let Some(b) = rest.next() {
        if b != b'%' {
            out.push(b);
            continue;
        }
        // Two hex digits: `from_str_radix` alone would take `+f`, a sign.
        let hex = [rest.next()?, rest.next()?];
        if !hex.iter().all(u8::is_ascii_hexdigit) {
            return None;
        }
        out.push(u8::from_str_radix(std::str::from_utf8(&hex).ok()?, 16).ok()?);
    }
    String::from_utf8(out).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(json: &str) -> Resolved {
        serde_json::from_str::<Metadata>(json).unwrap().resolved()
    }

    #[test]
    fn a_folder_without_a_flake_is_said_before_nix_is_asked() {
        let e = resolved("/nonexistent/nix-trek-test").unwrap_err();
        assert_eq!(e, "there is no folder /nonexistent/nix-trek-test");
        assert_eq!(folder("github:me/cfg"), Ok(None));
    }

    #[test]
    fn a_flake_is_found_where_nix_finds_it() {
        let tmp = std::env::temp_dir().join(format!("trek-flake-up-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        for d in ["x/hosts/repo/.git", "x/sub"] {
            std::fs::create_dir_all(tmp.join(d)).unwrap();
        }
        for f in ["x/flake.nix", "x/sub/flake.nix"] {
            std::fs::write(tmp.join(f), "{ }").unwrap();
        }
        let x = std::fs::canonicalize(tmp.join("x")).unwrap();
        let at = |rest: &str| folder(&format!("{}{rest}", x.display()));
        // In a folder above the one given.
        assert_eq!(at("/hosts"), Ok(Some(x.clone())));
        assert_eq!(at("/hosts#h"), Ok(Some(x.clone())));
        assert_eq!(at("/flake.nix"), Ok(Some(x.clone())));
        // Nix looks no higher than the top of a Git repo.
        let e = at("/hosts/repo").unwrap_err();
        assert!(
            e.ends_with("/x/hosts/repo or a folder above it in its Git repo"),
            "{e}"
        );
        // `?dir=` is a folder of the flake found.
        assert_eq!(at("?dir=sub"), Ok(Some(x.join("sub"))));
        assert_eq!(at("/hosts?dir=sub#h"), Ok(Some(x.join("sub"))));
        let e = at("?dir=nope").unwrap_err();
        assert_eq!(
            e,
            format!("there is no flake.nix in {}", x.join("nope").display())
        );
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn the_folder_nix_copies_is_the_top_of_the_repo() {
        // A flake in nixos/ of its repo, as Nix 2.28 to 2.36 and Lix say it.
        let r = parse(
            r#"{"resolvedUrl":"git+file:///homes/me/cfg?dir=nixos",
                "resolved":{"dir":"nixos","type":"git","url":"file:///homes/me/cfg"}}"#,
        );
        assert_eq!(r.url, "git+file:///homes/me/cfg?dir=nixos");
        assert_eq!(r.folder.as_deref(), Some("/homes/me/cfg"));
        let r = parse(
            r#"{"resolvedUrl":"git+file:///homes/me/my%20caf%C3%A9",
                "resolved":{"type":"git","url":"file:///homes/me/my%20caf%C3%A9"}}"#,
        );
        assert_eq!(r.folder.as_deref(), Some("/homes/me/my café"));
        // Outside Git, the flake's own folder.
        let r = parse(
            r#"{"resolvedUrl":"path:/homes/me/nixos","path":"/nix/store/a-source",
                "resolved":{"path":"/homes/me/nixos","type":"path"}}"#,
        );
        assert_eq!(r.folder.as_deref(), Some("/homes/me/nixos"));
        assert_eq!(r.store.as_deref(), Some("/nix/store/a-source"));
        // Not on this machine at all.
        let r = parse(
            r#"{"resolvedUrl":"github:me/cfg",
                "resolved":{"owner":"me","repo":"cfg","type":"github"}}"#,
        );
        assert_eq!(r.folder, None);
        assert_eq!(file_path("file:///a%2"), None);
        assert_eq!(file_path("file:///a%+f"), None);
        assert_eq!(file_path("file:///a%2f").as_deref(), Some("/a/"));
    }

    #[test]
    fn names_a_system_as_a_rebuild_does() {
        assert_eq!(
            system("/etc/nixos", "my.pc", ".config.x"),
            "/etc/nixos#nixosConfigurations.\"my.pc\".config.x"
        );
    }

    #[test]
    fn text_becomes_a_nix_string() {
        assert_eq!(string("my.pc"), "\"my.pc\"");
        assert_eq!(string("a\"b${c}\\"), "\"a\\\"b\\${c}\\\\\"");
        // Nix reads "a<CR>b" and "a<CR><LF>b" as "a<LF>b": checked against
        // Nix 2.35 with thousands of random strings, only those differed.
        assert_eq!(string("a\rb\r\n"), "\"a\\rb\\r\n\"");
    }

    #[test]
    fn offline_closes_every_way_out() {
        let mut c = Command::new("nix");
        offline(&mut c);
        let env: Vec<_> = c.get_envs().collect();
        let set = |k: &str| env.iter().find(|(n, _)| *n == k).map(|(_, v)| *v);
        assert_eq!(set("https_proxy"), Some(Some(CLOSED.as_ref())));
        assert_eq!(set("no_proxy"), Some(None));
        assert_eq!(set("GIT_ALLOW_PROTOCOL"), Some(Some("file".as_ref())));
        assert!(c.get_args().any(|a| a == "--offline"));
    }
}
