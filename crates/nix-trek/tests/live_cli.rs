//! The command line against the real store on this machine, with GC roots
//! that can't be read. Ignored by default (they need Nix and a store); run
//! with `cargo test -- --ignored`.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

/// A folder whose `nix-store` always fails, so the roots can't be read;
/// the store itself is read from its database, as by default.
fn failing_nix_store() -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("nix-trek-noroots-{}-{n}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let f = dir.join("nix-store");
    std::fs::write(&f, "#!/bin/sh\necho broken >&2\nexit 3\n").unwrap();
    std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o755)).unwrap();
    dir
}

fn without_roots(args: &[&str]) -> Output {
    let dir = failing_nix_store();
    let path = format!("{}:{}", dir.display(), std::env::var("PATH").unwrap());
    let o = Command::new(env!("CARGO_BIN_EXE_nix-trek"))
        .env("XDG_CONFIG_HOME", "/nonexistent/nix-trek-test")
        .env("PATH", path)
        .args(args)
        .output()
        .unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    o
}

/// A store path that's surely here: what a profile points to.
fn some_store_path() -> String {
    ["/run/current-system", "/nix/var/nix/profiles/default"]
        .iter()
        .find_map(|p| std::fs::canonicalize(Path::new(p)).ok())
        .expect("a profile")
        .to_string_lossy()
        .into_owned()
}

#[test]
#[ignore]
fn what_doesnt_need_the_roots_answers_without_them() {
    let path = some_store_path();
    for cmd in ["needs", "closure"] {
        let o = without_roots(&[cmd, &path, "--json"]);
        assert_eq!(o.status.code(), Some(0), "{cmd}: {o:?}");
        let doc: serde_json::Value = serde_json::from_slice(&o.stdout).unwrap();
        assert_eq!(doc["path"], path.as_str());
        assert!(o.stderr.is_empty(), "{cmd}: {o:?}");
    }
    let o = without_roots(&["find", "bash", "--json"]);
    assert_eq!(o.status.code(), Some(0), "{o:?}");
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(err.contains("can't say which packages are here"), "{err}");
}

#[test]
#[ignore]
fn status_says_why_on_stderr_even_as_json() {
    let o = without_roots(&["status", "--json"]);
    assert_eq!(o.status.code(), Some(1), "{o:?}");
    let doc: serde_json::Value = serde_json::from_slice(&o.stdout).unwrap();
    assert!(doc["schema"].is_number());
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(err.contains("could not read GC roots"), "{err}");
}
