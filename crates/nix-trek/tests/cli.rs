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
    if std::path::Path::new("/etc/NIXOS").exists() {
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
