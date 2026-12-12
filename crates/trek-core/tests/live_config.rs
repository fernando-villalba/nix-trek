//! The config page, read from real configs with the real Nix. Ignored by
//! default; run with `cargo test -- --ignored`. NixOS only, since reading a
//! config copies its flake into the store: on other machines it says so and
//! checks nothing.

use std::path::{Path, PathBuf};
use std::process::Command;

use trek_core::config::{Setting, YourConfig, read_config};
use trek_core::installed::Config;

/// The nixpkgs this machine already has, so nothing is downloaded.
fn nixpkgs() -> String {
    let out = Command::new("nix")
        .args(["--extra-experimental-features", "nix-command flakes"])
        .args(["flake", "metadata", "--json", "--offline", "nixpkgs"])
        .output()
        .expect("run nix");
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    v["path"].as_str().expect("nixpkgs's path").to_string()
}

/// A folder of its own, gone when dropped.
struct Flake(PathBuf);

impl Drop for Flake {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A flake with one machine, `pc`, made of `configuration.nix` (what's
/// given, inside `{ pkgs, lib, ... }: { … }`) and the other files given.
/// Outside Git, so all of it is read.
fn flake(configuration: &str, files: &[(&str, &str)]) -> Flake {
    let unique = format!(
        "{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    );
    let dir = std::env::temp_dir().join(format!("trek-live-config-{unique}"));
    std::fs::create_dir_all(&dir).unwrap();
    let dir = std::fs::canonicalize(&dir).unwrap();
    let write = |name: &str, text: &str| {
        let path = dir.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    };
    write(
        "flake.nix",
        &format!(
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
    );
    let base = r#"
  boot.loader.grub.enable = false;
  fileSystems."/".device = "none";
  system.stateVersion = "25.11";
"#;
    write(
        "configuration.nix",
        &format!("{{ pkgs, lib, ... }}: {{{base}{configuration}}}\n"),
    );
    for (name, text) in files {
        write(name, text);
    }
    Flake(dir)
}

fn read(f: &Flake) -> Result<YourConfig, String> {
    read_config(&Config::Flake {
        dir: f.0.to_string_lossy().into_owned(),
        name: "pc".into(),
        exact: true,
    })
}

fn nixos() -> bool {
    let is = Path::new("/etc/NIXOS").exists();
    if !is {
        eprintln!("not NixOS: nothing checked");
    }
    is
}

fn names(c: &YourConfig) -> Vec<&str> {
    c.files.iter().map(|f| f.name.as_str()).collect()
}

/// The first setting called `name`, in whatever file.
fn setting<'a>(c: &'a YourConfig, name: &str) -> &'a Setting {
    let mut all = c.files.iter().flat_map(|f| &f.settings);
    all.find(|s| s.name == name)
        .unwrap_or_else(|| panic!("no {name}"))
}

/// Every setting, as "file: name".
fn all(c: &YourConfig) -> Vec<String> {
    let each = |f: &trek_core::config::File| -> Vec<String> {
        let say = |s: &Setting| format!("{}: {}", f.name, s.name);
        f.settings.iter().map(say).collect()
    };
    c.files.iter().flat_map(each).collect()
}

#[test]
#[ignore]
fn a_disabled_module_counts_for_nothing() {
    if !nixos() {
        return;
    }
    let f = flake(
        "  imports = [ ./other.nix ];\n  disabledModules = [ ./off.nix ];\n",
        &[
            ("other.nix", "{ ... }: { imports = [ ./off.nix ]; }\n"),
            (
                "off.nix",
                "{ ... }: { networking.nameservers = [ \"9.9.9.9\" ]; }\n",
            ),
        ],
    );
    let c = read(&f).expect("read");
    assert!(!names(&c).contains(&"off.nix"), "{:?}", names(&c));
}

#[test]
#[ignore]
fn a_module_that_names_no_arguments_is_read() {
    if !nixos() {
        return;
    }
    let f = flake(
        "  imports = [ ({ ... }: { networking.domain = \"x.org\"; }) (_: { networking.search = [ \"a\" ]; }) ];\n",
        &[],
    );
    let c = read(&f).expect("read");
    let all = all(&c);
    for s in ["networking.domain", "networking.search"] {
        assert!(all.contains(&format!("configuration.nix: {s}")), "{all:?}");
    }
}

#[test]
#[ignore]
fn a_module_in_a_wrapper_is_read() {
    if !nixos() {
        return;
    }
    let f = flake(
        "  imports = [ (lib.modules.importApply ./applied.nix { y = 1; }) (lib.setDefaultModuleLocation \"where\" (import ./located.nix)) ];\n",
        &[
            (
                "applied.nix",
                "{ y }: { ... }: { boot.kernelModules = [ \"a\" ]; }\n",
            ),
            (
                "located.nix",
                "{ pkgs, ... }: { networking.domain = \"x.org\"; }\n",
            ),
        ],
    );
    let c = read(&f).expect("read");
    let all = all(&c);
    for s in [
        "applied.nix: boot.kernelModules",
        "located.nix: networking.domain",
    ] {
        assert!(all.contains(&s.to_string()), "{all:?}");
    }
}

#[test]
#[ignore]
fn modules_get_the_lib_the_config_was_made_with() {
    if !nixos() {
        return;
    }
    let flake_nix = format!(
        r#"{{
  inputs.nixpkgs.url = "path:{}";
  outputs = {{ nixpkgs, ... }}:
    let lib = nixpkgs.lib.extend (f: p: {{ mine = "x.org"; }});
    in {{
      nixosConfigurations.pc = lib.nixosSystem {{
        system = "{}-linux";
        modules = [ ./configuration.nix ];
      }};
    }};
}}
"#,
        nixpkgs(),
        std::env::consts::ARCH,
    );
    let f = flake(
        "  networking.domain = lib.mine;\n",
        &[("flake.nix", &flake_nix)],
    );
    let c = read(&f).expect("read");
    assert_eq!(c.problem, None);
    let all = all(&c);
    assert!(
        all.contains(&"configuration.nix: networking.domain".to_string()),
        "{all:?}"
    );
}

#[test]
#[ignore]
fn a_line_is_one_of_the_files_own() {
    if !nixos() {
        return;
    }
    let f = flake(
        "  system.activationScripts.y = lib.stringAfter [ \"users\" ] \"true\";\n  services.openssh.settings = import ./ssh.nix;\n",
        &[("ssh.nix", "{\n\n\n  PermitRootLogin = \"no\";\n}\n")],
    );
    let c = read(&f).expect("read");
    let line = |name: &str| setting(&c, name).line;
    assert_eq!(line("system.activationScripts.y.text"), Some(5));
    assert_eq!(line("services.openssh.settings.PermitRootLogin"), Some(6));
}

#[test]
#[ignore]
fn as_normal_goes_by_the_value_not_its_text() {
    if !nixos() {
        return;
    }
    let f = flake(
        "  networking.useDHCP = true;\n  services.openssh.enable = true;\n  services.openssh.hostKeys = [ { bits = 2048; path = \"/a\"; type = \"rsa\"; } { path = \"/b\"; type = \"ed25519\"; } ];\n",
        &[],
    );
    let c = read(&f).expect("read");
    assert!(setting(&c, "networking.useDHCP").as_normal);
    assert!(!setting(&c, "services.openssh.hostKeys").as_normal);
}

#[test]
#[ignore]
fn home_managers_part_is_read_when_flake_nix_cant_be() {
    if !nixos() {
        return;
    }
    // The machine is used further, so flake.nix can't be read for what it
    // hands over; and Home Manager's part, as NixOS hands it on.
    let flake_nix = format!(
        r#"{{
  inputs.nixpkgs.url = "path:{}";
  outputs = {{ nixpkgs, ... }}: {{
    nixosConfigurations.pc = (nixpkgs.lib.nixosSystem {{
      system = "{}-linux";
      modules = [ ./configuration.nix ];
    }}).extendModules {{ modules = [ ]; }};
  }};
}}
"#,
        nixpkgs(),
        std::env::consts::ARCH,
    );
    let f = flake(
        "  imports = [ ./users.nix ];\n  home-manager.users.me = import ./home.nix;\n",
        &[
            ("flake.nix", &flake_nix),
            (
                "users.nix",
                "{ lib, ... }: { options.home-manager.users = lib.mkOption { type = lib.types.attrsOf (lib.types.submodule { options.my.shell = lib.mkOption { type = lib.types.str; }; }); }; }\n",
            ),
            ("home.nix", "{ ... }: { my.shell = \"fish\"; }\n"),
        ],
    );
    let c = read(&f).expect("read");
    let names: Vec<_> = c.missing.iter().map(|m| m.describe()).collect();
    assert!(!names.contains(&"what Home Manager sets"), "{names:?}");
    assert_eq!(setting(&c, "my.shell").home.as_deref(), Some("me"));
}

#[test]
#[ignore]
fn a_part_of_an_option_has_its_own_description() {
    if !nixos() {
        return;
    }
    let f = flake(
        "  users.users.me = { isNormalUser = true; extraGroups = [ \"wheel\" ]; };\n  services.openssh.settings.PermitRootLogin = \"no\";\n  services.openssh.settings.Mine = \"x\";\n",
        &[],
    );
    let c = read(&f).expect("read");
    let about = |name: &str| {
        let s = setting(&c, name);
        let m = c.about(s);
        (s.described_by.as_deref(), m.map(|m| m.description.as_str()))
    };
    let (by, what) = about("users.users.me.extraGroups");
    assert_eq!(by, Some("users.users.<name>.extraGroups"));
    assert!(what.unwrap().contains("auxiliary groups"), "{what:?}");
    let (by, _) = about("services.openssh.settings.PermitRootLogin");
    assert_eq!(by, Some("services.openssh.settings.PermitRootLogin"));
    // Freeform: only its option is known.
    assert_eq!(about("services.openssh.settings.Mine"), (None, None));
}

#[test]
#[ignore]
fn a_default_built_first_leaves_the_rest_readable() {
    if !nixos() {
        return;
    }
    // Never built: a name of its own.
    let unique = format!("trek-ifd-{}", std::process::id());
    let f = flake(
        "  imports = [ ./my.nix ];\n  my.x = \"a\";\n",
        &[(
            "my.nix",
            &format!(
                "{{ lib, pkgs, ... }}: {{ options.my.x = lib.mkOption {{ type = lib.types.str; default = builtins.readFile (pkgs.runCommand \"{unique}\" {{ }} \"echo > $out\"); }}; }}\n"
            ),
        )],
    );
    let c = read(&f).expect("read in part");
    let problem = c.problem.as_deref().unwrap_or_default();
    assert!(problem.contains("import from derivation"), "{problem}");
    assert!(all(&c).contains(&"configuration.nix: my.x".to_string()));
}

#[test]
#[ignore]
fn a_flakes_only_machine_is_named_as_it_was_read() {
    if !nixos() {
        return;
    }
    let f = flake("", &[]);
    let read = |name: &str, exact: bool| {
        read_config(&Config::Flake {
            dir: f.0.to_string_lossy().into_owned(),
            name: name.into(),
            exact,
        })
    };
    // No name given: the host's, which this flake hasn't, so its only one.
    let c = read("not-this-host", false).expect("read");
    assert_eq!(c.machine.as_deref(), Some("pc"));
    let c = read("pc", true).expect("read");
    assert_eq!(c.machine.as_deref(), Some("pc"));
}
