//! How nix-trek hands a flake to Nix: by its folder, as `nixos-rebuild`
//! does, so that Nix itself finds the Git repo it's in and takes only the
//! files Git knows. `builtins.getFlake` of a plain folder would copy all of
//! it into the store instead, ignored files and `.git` too.

use std::path::Path;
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

/// Text as a Nix string, to put in an expression.
pub fn string(s: &str) -> String {
    let s = s
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace("${", "\\${");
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
}

/// The flake in `dir`, as Nix resolves it from the command line.
pub(crate) fn resolved(dir: &str) -> Result<Resolved, String> {
    has_flake(dir)?;
    let mut c = Command::new("nix");
    c.args(["--extra-experimental-features", "nix-command flakes"])
        .args(["flake", "metadata", "--json", "--no-write-lock-file"])
        .arg(dir)
        .stdin(Stdio::null());
    offline(&mut c);
    Ok(crate::installed::read::<Metadata>(c)?.resolved())
}

/// A folder given as a path must hold a flake.nix: said before Nix is
/// asked, which would copy the folder into the store and then name the copy.
/// Anything else (`github:me/cfg`) is Nix's to make sense of.
pub(crate) fn has_flake(dir: &str) -> Result<(), String> {
    match dir.starts_with('/') && !Path::new(dir).join("flake.nix").exists() {
        true => Err(format!("there is no flake.nix in {dir}")),
        false => Ok(()),
    }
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
        .env("GIT_TERMINAL_PROMPT", "0")
        .args(["--option", "download-attempts", "1"])
        .args(["--option", "substitute", "false"])
        .args(["--option", "tarball-ttl", "4294967295"]);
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
        let hex = [rest.next()?, rest.next()?];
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
        assert_eq!(e, "there is no flake.nix in /nonexistent/nix-trek-test");
        assert!(has_flake("github:me/cfg").is_ok());
    }

    #[test]
    fn the_folder_nix_copies_is_the_top_of_the_repo() {
        // A flake in nixos/ of its repo, as Nix 2.28 to 2.36 and Lix say it.
        let r = parse(
            r#"{"resolvedUrl":"git+file:///home/me/cfg?dir=nixos",
                "resolved":{"dir":"nixos","type":"git","url":"file:///home/me/cfg"}}"#,
        );
        assert_eq!(r.url, "git+file:///home/me/cfg?dir=nixos");
        assert_eq!(r.folder.as_deref(), Some("/home/me/cfg"));
        let r = parse(
            r#"{"resolvedUrl":"git+file:///home/me/my%20caf%C3%A9",
                "resolved":{"type":"git","url":"file:///home/me/my%20caf%C3%A9"}}"#,
        );
        assert_eq!(r.folder.as_deref(), Some("/home/me/my café"));
        // Outside Git, the flake's own folder.
        let r = parse(
            r#"{"resolvedUrl":"path:/home/me/nixos","path":"/nix/store/a-source",
                "resolved":{"path":"/home/me/nixos","type":"path"}}"#,
        );
        assert_eq!(r.folder.as_deref(), Some("/home/me/nixos"));
        assert_eq!(r.store.as_deref(), Some("/nix/store/a-source"));
        // Not on this machine at all.
        let r = parse(
            r#"{"resolvedUrl":"github:me/cfg",
                "resolved":{"owner":"me","repo":"cfg","type":"github"}}"#,
        );
        assert_eq!(r.folder, None);
        assert_eq!(file_path("file:///a%2"), None);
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
