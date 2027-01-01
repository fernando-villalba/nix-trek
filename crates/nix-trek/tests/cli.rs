//! The command line as people meet it: the binary, run with arguments and
//! an environment, without reading the store.

use std::process::{Command, Output};

/// Runs nix-trek with `env` on top of an environment without the user's
/// settings.
fn nix_trek(args: &[&str], env: &[(&str, &str)]) -> Output {
    let mut c = Command::new(env!("CARGO_BIN_EXE_nix-trek"));
    for (k, _) in std::env::vars_os() {
        if k.to_string_lossy().starts_with("NIX_TREK_") {
            c.env_remove(k);
        }
    }
    c.env("XDG_CONFIG_HOME", "/nonexistent/nix-trek-test")
        .args(args)
        .envs(env.iter().copied())
        .output()
        .expect("nix-trek runs")
}

fn stdout(o: &Output) -> String {
    String::from_utf8_lossy(&o.stdout).into_owned()
}

#[test]
fn a_bad_setting_doesnt_hide_help_or_the_version() {
    let bad = [("NIX_TREK_COLOR", "purple")];
    let help = nix_trek(&["--help"], &bad);
    assert!(help.status.success(), "{help:?}");
    assert!(stdout(&help).contains("USAGE"));
    let version = nix_trek(&["-V"], &bad);
    assert!(version.status.success(), "{version:?}");
    assert!(stdout(&version).starts_with("nix-trek "));
    // Anything else still says what's wrong with it.
    let status = nix_trek(&["status"], &bad);
    assert_eq!(status.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&status.stderr).contains("color = `purple`"));
}

/// What anyone typed or set is quoted in an error as text: an escape in
/// it doesn't reach the terminal.
#[test]
fn an_escape_typed_is_not_said_back() {
    let evil = "\u{1b}]0;pwned\u{7}\u{1b}[2J\u{9b}31m";
    for (args, env) in [
        (vec![evil], vec![]),
        (vec!["status", evil], vec![]),
        (vec!["status"], vec![("NIX_TREK_COLOR", evil)]),
        (vec!["status"], vec![("NIX_TREK_SOURCE", evil)]),
    ] {
        let o = nix_trek(&args, &env);
        assert_eq!(o.status.code(), Some(2), "{o:?}");
        let said = String::from_utf8_lossy(&o.stderr);
        assert!(said.contains("]0;pwned"), "{said:?}");
        assert!(!said.contains(['\u{1b}', '\u{7}', '\u{9b}']), "{said:?}");
    }
}

/// A full disk: Linux's /dev/full (macOS has nothing like it).
#[cfg(target_os = "linux")]
#[test]
fn nowhere_to_print_is_said_not_a_crash() {
    for args in [
        &["--help"][..],
        &["-V"],
        &["settings"],
        &["settings", "--json"],
    ] {
        let full = std::fs::OpenOptions::new()
            .write(true)
            .open("/dev/full")
            .unwrap();
        let o = Command::new(env!("CARGO_BIN_EXE_nix-trek"))
            .env("XDG_CONFIG_HOME", "/nonexistent/nix-trek-test")
            .args(args)
            .stdout(full)
            .output()
            .unwrap();
        let err = String::from_utf8_lossy(&o.stderr);
        assert_eq!(o.status.code(), Some(1), "{args:?}: {err}");
        assert!(err.contains("couldn't print the answer"), "{args:?}: {err}");
    }
}

/// Linux lets a folder's name be any bytes; macOS doesn't.
#[cfg(target_os = "linux")]
#[test]
fn a_config_file_whose_path_isnt_utf8_is_shown() {
    use std::os::unix::ffi::OsStrExt;
    let mut name = format!("nix-trek-test-{}-", std::process::id()).into_bytes();
    name.push(0xff);
    let dir = std::env::temp_dir().join(std::ffi::OsStr::from_bytes(&name));
    std::fs::create_dir_all(dir.join("nix-trek")).unwrap();
    std::fs::write(dir.join("nix-trek/config.toml"), "color = \"never\"\n").unwrap();
    let o = Command::new(env!("CARGO_BIN_EXE_nix-trek"))
        .env("XDG_CONFIG_HOME", &dir)
        .args(["settings", "--json"])
        .output()
        .unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    assert!(o.status.success(), "{o:?}");
    let doc: serde_json::Value = serde_json::from_slice(&o.stdout).unwrap();
    assert!(
        doc["file"]
            .as_str()
            .unwrap()
            .ends_with("\u{fffd}/nix-trek/config.toml")
    );
}

#[test]
fn off_nixos_config_doesnt_ask_for_flake() {
    if trek_core::system::is_nixos() {
        return;
    }
    let o = nix_trek(&["config", "--flake", "/tmp", "--json"], &[]);
    assert_eq!(o.status.code(), Some(1));
    let doc: serde_json::Value = serde_json::from_slice(&o.stdout).unwrap();
    assert_eq!(doc["error"]["kind"], "no_config");
    assert_eq!(
        doc["error"]["message"],
        "reading a NixOS config works on NixOS only, for now"
    );
}

/// A theme that isn't is refused before anything is read, saying which
/// there are, as a usage error, when colours are drawn; one that is,
/// `settings` says where from.
#[test]
fn a_theme_is_one_of_those_there_are() {
    let bad = nix_trek(
        &["settings", "--theme", "sparkly", "--color", "always"],
        &[],
    );
    assert_eq!(bad.status.code(), Some(2), "{bad:?}");
    let said = String::from_utf8_lossy(&bad.stderr);
    assert!(said.contains("no theme called `sparkly`"), "{said}");
    assert!(
        ["auto", "github-dark", "github-light", "classic", "terminal"]
            .iter()
            .all(|n| said.contains(n)),
        "{said}"
    );
    // Drawing no colours, a command goes on (to fail here on the store,
    // never the theme): a script isn't stopped by a theme. `settings`,
    // for checking them, says, without colour too.
    let db = ["--db", "/nonexistent/nix-trek-test/db.sqlite"];
    for quiet in [
        &["status", "--theme", "sparkly"][..],
        &[
            "status", "--json", "--theme", "sparkly", "--color", "always",
        ],
    ] {
        let out = nix_trek(&[quiet, &db[..]].concat(), &[]);
        let said = String::from_utf8_lossy(&out.stderr);
        assert!(!said.contains("no theme"), "{quiet:?}: {said}");
    }
    let checked = nix_trek(&["settings", "--json", "--theme", "sparkly"], &[]);
    assert_eq!(checked.status.code(), Some(2), "{checked:?}");
    let good = nix_trek(
        &["settings", "--theme", "classic-light"],
        &[("NO_COLOR", "1")],
    );
    assert!(good.status.success(), "{good:?}");
    let out = stdout(&good);
    assert!(
        out.lines()
            .any(|l| l.contains("theme") && l.contains("classic-light") && l.contains("flag")),
        "{out}"
    );
}
