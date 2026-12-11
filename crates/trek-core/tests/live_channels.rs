//! Who asked, for a config read from channels (`configuration.nix`), with
//! the real Nix. Ignored by default; run with `cargo test -- --ignored`.
//! NixOS only. One test alone in its binary: it names the config in the
//! environment, as `nixos-rebuild` is told it.

use std::process::Command;

use trek_core::installed::{Config, Origin, read_config};

/// The flake registry's nixpkgs: on a machine on channels, mostly another
/// one than `<nixpkgs>`.
fn flake_nixpkgs() -> String {
    let out = Command::new("nix")
        .args(["--extra-experimental-features", "nix-command flakes"])
        .args(["flake", "metadata", "--json", "--offline", "nixpkgs"])
        .output()
        .expect("run nix");
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    v["path"].as_str().expect("nixpkgs's path").to_string()
}

#[test]
#[ignore]
fn nixos_own_files_are_known_with_pkgs_of_another_nixpkgs() {
    if !std::path::Path::new("/etc/NIXOS").exists() {
        eprintln!("not NixOS: nothing checked");
        return;
    }
    let dir = std::env::temp_dir().join(format!("trek-live-channels-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("configuration.nix");
    std::fs::write(
        &file,
        format!(
            r#"{{ pkgs, ... }}: {{
  boot.loader.grub.enable = false;
  fileSystems."/".device = "none";
  system.stateVersion = "25.11";
  nixpkgs.pkgs = import {} {{ system = "{}-linux"; }};
  environment.systemPackages = [ pkgs.hello ];
}}
"#,
            flake_nixpkgs(),
            std::env::consts::ARCH,
        ),
    )
    .unwrap();
    // SAFETY: the only test in this binary, and nothing else runs yet.
    unsafe { std::env::set_var("NIXOS_CONFIG", &file) };
    let o = read_config(&Config::File);
    let _ = std::fs::remove_dir_all(&dir);
    let o = o.expect("read");
    assert!(matches!(&o.by["hello"], Origin::Listed { .. }));
    // What every system has is NixOS's, not a module you import.
    let bash = &o.by["bash-interactive"];
    assert!(matches!(bash, Origin::Nixos { .. }), "{bash:?}");
}
