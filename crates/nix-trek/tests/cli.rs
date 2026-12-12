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
