//! How nix-trek hands a flake to Nix: by its folder, as `nixos-rebuild`
//! does, so that Nix itself finds the Git repo it's in and takes only the
//! files Git knows. `builtins.getFlake` of a plain folder would copy all of
//! it into the store instead, ignored files and `.git` too.

use std::process::{Command, Stdio};

use serde::Deserialize;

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
}

/// The flake in `dir`, as Nix resolves it from the command line.
pub(crate) fn resolved(dir: &str) -> Result<Resolved, String> {
    let mut c = Command::new("nix");
    c.args(["--extra-experimental-features", "nix-command flakes"])
        .args(["flake", "metadata", "--json", "--no-write-lock-file"])
        .args(["--offline", "--option", "tarball-ttl", "4294967295"])
        .arg(dir)
        .stdin(Stdio::null());
    Ok(crate::installed::read::<Metadata>(c)?.resolved())
}

/// What of `nix flake metadata --json` says where the flake is.
#[derive(Deserialize)]
struct Metadata {
    #[serde(rename = "resolvedUrl")]
    url: String,
    resolved: Place,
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
        }
    }
}

/// The path of a `file://` URL, its `%xx` escapes undone.
fn file_path(url: &str) -> Option<String> {
    let mut rest = url.strip_prefix("file://")?.bytes();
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
            r#"{"resolvedUrl":"path:/home/me/nixos",
                "resolved":{"path":"/home/me/nixos","type":"path"}}"#,
        );
        assert_eq!(r.folder.as_deref(), Some("/home/me/nixos"));
        // Not on this machine at all.
        let r = parse(
            r#"{"resolvedUrl":"github:me/cfg",
                "resolved":{"owner":"me","repo":"cfg","type":"github"}}"#,
        );
        assert_eq!(r.folder, None);
        assert_eq!(file_path("file:///a%2"), None);
    }
}
