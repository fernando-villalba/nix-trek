//! Settings from the environment, as the binary reads them.

use std::process::Command;

/// A variable that isn't text can't be a setting: it's refused, rather
/// than quietly passed over for the default.
#[test]
fn a_setting_that_isnt_text_is_refused() {
    use std::os::unix::ffi::OsStrExt;
    let not_text = std::ffi::OsStr::from_bytes(b"/tmp/\xffdb.sqlite");
    let o = Command::new(env!("CARGO_BIN_EXE_nix-trek"))
        .env("XDG_CONFIG_HOME", "/nonexistent/nix-trek-test")
        .env("NIX_TREK_DB", not_text)
        .args(["settings", "--json"])
        .output()
        .expect("nix-trek runs");
    assert_eq!(o.status.code(), Some(2), "{o:?}");
    let doc: serde_json::Value = serde_json::from_slice(&o.stdout).unwrap();
    assert_eq!(doc["error"]["kind"], "usage");
    assert_eq!(doc["error"]["message"], "NIX_TREK_DB isn't UTF-8 text");
}
