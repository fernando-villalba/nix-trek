//! Reads a real flake with the real Nix: what of it reaches the store.
//! Ignored by default; run with `cargo test -- --ignored`. NixOS only, since
//! reading a config copies its flake into the store: on other machines it
//! says so and checks nothing.

use std::path::{Path, PathBuf};
use std::process::Command;

use trek_core::installed::Config;

fn run(dir: &Path, cmd: &str, args: &[&str]) -> String {
    let out = Command::new(cmd)
        .current_dir(dir)
        .args(args)
        .output()
        .unwrap_or_else(|e| panic!("run {cmd}: {e}"));
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{cmd} {args:?}: {err}");
    String::from_utf8(out.stdout).unwrap()
}

/// The nixpkgs this machine already has, so nothing is downloaded.
fn nixpkgs() -> String {
    let json = run(
        Path::new("/"),
        "nix",
        &[
            "--extra-experimental-features",
            "nix-command flakes",
            "flake",
            "metadata",
            "--json",
            "--offline",
            "nixpkgs",
        ],
    );
    let v: serde_json::Value = serde_json::from_str(&json).unwrap();
    v["path"].as_str().expect("nixpkgs's path").to_string()
}

/// Store copies that hold `name`, as a copy of the repo (`nixos/name`) or
/// of the flake's folder alone (`name`).
fn copies_of(name: &str) -> Vec<PathBuf> {
    std::fs::read_dir("/nix/store")
        .unwrap()
        .filter_map(|e| Some(e.ok()?.path()))
        .filter(|p| p.to_string_lossy().ends_with("-source"))
        .flat_map(|p| [p.join(name), p.join("nixos").join(name)])
        .filter(|p| p.exists())
        .collect()
}

#[test]
#[ignore]
fn a_flake_in_git_reaches_the_store_without_what_git_ignores() {
    if !Path::new("/etc/NIXOS").exists() {
        eprintln!("not NixOS: nothing checked");
        return;
    }
    let unique = format!(
        "{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    );
    let repo = std::env::temp_dir().join(format!("trek-live-flake-{unique}"));
    let flake = repo.join("nixos");
    std::fs::create_dir_all(&flake).unwrap();
    let repo = std::fs::canonicalize(&repo).unwrap();
    let flake = repo.join("nixos");
    let secret = format!("secret-{unique}.key");
    std::fs::write(
        flake.join("flake.nix"),
        format!(
            r#"{{
  inputs.nixpkgs.url = "path:{}";
  outputs = {{ nixpkgs, ... }}: {{
    nixosConfigurations.pc = nixpkgs.lib.nixosSystem {{
      system = "{}-linux";
      modules = [ ./configuration.nix ];
    }};
  }};
}}
"#,
            nixpkgs(),
            std::env::consts::ARCH,
        ),
    )
    .unwrap();
    std::fs::write(
        flake.join("configuration.nix"),
        r#"{ pkgs, ... }: {
  boot.loader.grub.enable = false;
  fileSystems."/".device = "none";
  environment.systemPackages = [ pkgs.hello ];
  system.stateVersion = "25.11";
}
"#,
    )
    .unwrap();
    std::fs::write(flake.join(&secret), "not for the store\n").unwrap();
    std::fs::write(repo.join(".gitignore"), "*.key\n").unwrap();
    let git = |args: &[&str]| run(&repo, "git", args);
    git(&["init", "-q"]);
    git(&[
        "add",
        ".gitignore",
        "nixos/flake.nix",
        "nixos/configuration.nix",
    ]);
    git(&[
        "-c",
        "user.name=x",
        "-c",
        "user.email=x@x",
        "commit",
        "-qm",
        "x",
    ]);
    let config = Config::Flake {
        dir: flake.to_string_lossy().into_owned(),
        name: "pc".into(),
        exact: true,
    };

    let c = trek_core::config::read_config(&config);
    let o = trek_core::installed::read_config(&config);
    let leaked = copies_of(&secret);
    let _ = std::fs::remove_dir_all(&repo);

    assert_eq!(
        leaked,
        Vec::<PathBuf>::new(),
        "an ignored file reached the store"
    );
    let c = c.expect("the Config page");
    // Named from the top of the repo, edited where it is.
    let file = c.files.iter().find(|f| f.name == "nixos/configuration.nix");
    let file = file.unwrap_or_else(|| panic!("{:?}", c.files.iter().map(|f| &f.name)));
    assert_eq!(file.path, flake.join("configuration.nix"));
    let o = o.expect("the Installed page");
    assert!(o.by.contains_key("hello"), "{:?}", o.by.keys());
}
