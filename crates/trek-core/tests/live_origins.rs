//! Who asked for each package, read from real configs with the real Nix.
//! Ignored by default; run with `cargo test -- --ignored`. NixOS only, since
//! reading a config copies its flake into the store: on other machines it
//! says so and checks nothing.

use std::path::{Path, PathBuf};
use std::process::Command;

use trek_core::installed::{Config, Origin, Origins, read_config};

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

/// A flake with one machine, `pc`, made of `configuration.nix` and the
/// other files given. Outside Git, so all of it is read.
fn flake(configuration: &str, files: &[(&str, &str)]) -> Flake {
    let unique = format!(
        "{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    );
    let dir = std::env::temp_dir().join(format!("trek-live-origins-{unique}"));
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

fn read(f: &Flake, name: &str) -> Result<Origins, String> {
    read_config(&Config::Flake {
        dir: f.0.to_string_lossy().into_owned(),
        name: name.into(),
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

/// What it says of each of `names`, as `short()` has it.
fn said(o: &Origins, names: &[&str]) -> Vec<String> {
    let say = |n: &&str| o.by.get(*n).map_or("-".into(), |o| format!("{o:?}"));
    names.iter().map(say).collect()
}

#[test]
#[ignore]
fn an_option_nobody_set_doesnt_hide_the_switches() {
    if !nixos() {
        return;
    }
    // Redis's module keeps an old option name, which aborts when asked for.
    let f = flake(
        r#"
  services.redis.servers.x.enable = true;
  programs.git.enable = true;
"#,
        &[],
    );
    let o = read(&f, "pc").expect("read");
    let git = &o.by["git"];
    assert!(
        matches!(git, Origin::Switch { option, .. } if option == "programs.git.enable"),
        "{:?}",
        said(&o, &["git"])
    );
}

#[test]
#[ignore]
fn settings_that_cant_be_read_are_said_so() {
    if !nixos() {
        return;
    }
    // A switch of a module that adds packages, which breaks when looked at.
    let f = flake(
        r#"
  imports = [ ./m.nix ];
  my.enable = abort "broken on purpose";
"#,
        &[(
            "m.nix",
            r#"{ lib, pkgs, ... }: {
  options.my.enable = lib.mkOption { type = lib.types.bool; };
  config.environment.systemPackages = [ pkgs.hello ];
}"#,
        )],
    );
    let o = read(&f, "pc").expect("read");
    assert!(matches!(&o.by["hello"], Origin::Listed { file } if file == "m.nix"));
    let why = o.no_switches.expect("says the switches couldn't be read");
    assert!(why.contains("broken on purpose"), "{why}");
}

#[test]
#[ignore]
fn a_module_turned_on_by_its_old_name_is_yours() {
    if !nixos() {
        return;
    }
    let f = flake(
        r#"
  services.xserver.enable = true;
  services.xserver.desktopManager.gnome.enable = true;
  services.xserver.displayManager.gdm.enable = true;
"#,
        &[],
    );
    let o = read(&f, "pc").expect("read");
    for name in ["gnome-shell", "nautilus"] {
        assert!(
            matches!(&o.by[name], Origin::Switch { option, .. } if option == "services.xserver.desktopManager.gnome.enable"),
            "{name}: {:?}",
            said(&o, &[name])
        );
    }
}

#[test]
#[ignore]
fn a_store_path_given_as_a_string_is_yours() {
    if !nixos() {
        return;
    }
    let f = flake(
        r#"
  environment.systemPackages = [ "${pkgs.figlet}" ];
"#,
        &[],
    );
    let o = read(&f, "pc").expect("read");
    let figlet = o.by.get("figlet");
    assert!(
        matches!(figlet, Some(Origin::Listed { file }) if file == "configuration.nix"),
        "{figlet:?}"
    );
}

#[test]
#[ignore]
fn a_machine_name_given_must_be_there() {
    if !nixos() {
        return;
    }
    let f = flake("", &[]);
    let dir = f.0.to_string_lossy().into_owned();
    let read = |name: &str, exact| {
        read_config(&Config::Flake {
            dir: dir.clone(),
            name: name.into(),
            exact,
        })
    };
    // As a rebuild has it: a name given that isn't there is an error.
    let e = read("typo", true).expect_err("no machine called typo");
    assert!(e.contains("typo") && e.contains("pc"), "{e}");
    // The host's name, when the flake has one machine, means that one.
    assert!(read("my-host", false).is_ok());
}

/// Gives a flake made by `flake` another input, `ext`, beside it: a flake
/// whose module turns on one of NixOS's and lists a package of its own.
/// Its inputs are handed to the modules (`specialArgs`). The folder made.
fn with_ext(f: &Flake) -> String {
    let dir = f.0.to_string_lossy().into_owned();
    let ext = format!("{dir}-ext");
    std::fs::create_dir_all(format!("{ext}/nix")).unwrap();
    std::fs::write(
        format!("{ext}/flake.nix"),
        "{ outputs = { self }: { nixosModules.default = ./nix/extmod.nix; }; }\n",
    )
    .unwrap();
    std::fs::write(
        format!("{ext}/nix/extmod.nix"),
        "{ pkgs, ... }: { programs.mtr.enable = true; environment.systemPackages = [ pkgs.figlet ]; }\n",
    )
    .unwrap();
    std::fs::write(
        format!("{dir}/flake.nix"),
        format!(
            r#"{{
  inputs.nixpkgs.url = "path:{}";
  inputs.ext.url = "path:{ext}";
  outputs = {{ nixpkgs, ext, ... }}@inputs: {{
    nixosConfigurations.pc = nixpkgs.lib.nixosSystem {{
      system = "{}-linux";
      specialArgs = {{ inherit inputs; }};
      modules = [ ./configuration.nix ext.nixosModules.default ];
    }};
  }};
}}
"#,
            nixpkgs(),
            std::env::consts::ARCH,
        ),
    )
    .unwrap();
    ext
}

#[test]
#[ignore]
fn a_flakes_inputs_handed_on_are_one_setting() {
    if !nixos() {
        return;
    }
    let f = flake(
        r#"
  imports = [
    ({ lib, ... }: {
      options.my.inputs = lib.mkOption { type = lib.types.attrs; };
      options.my.input = lib.mkOption { type = lib.types.attrs; };
    })
  ];
"#,
        &[(
            "inputs.nix",
            "{ inputs, ... }: {
  my.inputs = { inherit (inputs) nixpkgs ext; };
  my.input = { inherit (inputs) nixpkgs; };
  # Its keys are options: each is a setting.
  nix.registry.ext = { flake = inputs.ext; };
}\n",
        )],
    );
    let ext = with_ext(&f);
    let conf = std::fs::read_to_string(f.0.join("configuration.nix")).unwrap();
    let conf = conf.replace("imports = [", "imports = [ ./inputs.nix");
    std::fs::write(f.0.join("configuration.nix"), conf).unwrap();
    let c = trek_core::config::read_config(&Config::Flake {
        dir: f.0.to_string_lossy().into_owned(),
        name: "pc".into(),
        exact: true,
    });
    let _ = std::fs::remove_dir_all(&ext);
    let c = c.expect("read");
    let file = c
        .files
        .iter()
        .find(|f| f.name == "inputs.nix")
        .expect("inputs.nix");
    let names: Vec<&str> = file.settings.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names, ["my.inputs", "my.input", "nix.registry.ext.flake"]);
    assert_eq!(file.settings[0].value.short(), "{ ext nixpkgs }");
    assert_eq!(file.settings[1].value.short(), "{ nixpkgs }");
}

#[test]
#[ignore]
fn a_module_from_an_input_goes_by_its_name() {
    if !nixos() {
        return;
    }
    let f = flake("", &[]);
    let ext = with_ext(&f);
    let o = read(&f, "pc");
    let _ = std::fs::remove_dir_all(&ext);
    let o = o.expect("read");
    let module = Origin::Module {
        file: "ext/nix/extmod.nix".into(),
    };
    assert_eq!(
        o.by.get("figlet"),
        Some(&module),
        "{:?}",
        said(&o, &["figlet"])
    );
    assert_eq!(o.by.get("mtr"), Some(&module), "{:?}", said(&o, &["mtr"]));
}

#[test]
#[ignore]
fn a_rebuild_preview_names_what_home_manager_installs() {
    if !nixos() {
        return;
    }
    // Home Manager's NixOS module as it hands a user their packages, with
    // `useUserPackages`: all in one, called home-manager-path.
    let f = flake(
        r#"
  imports = [
    ({ lib, ... }: {
      options.home-manager = lib.mkOption { type = lib.types.attrs; default = { }; };
    })
  ];
  home-manager = {
    useUserPackages = true;
    users.me.home.packages = [ pkgs.figlet ];
  };
  users.users.me = {
    isNormalUser = true;
    packages = [ (pkgs.buildEnv { name = "home-manager-path"; paths = [ pkgs.figlet ]; }) ];
  };
"#,
        &[],
    );
    let config = Config::Flake {
        dir: f.0.to_string_lossy().into_owned(),
        name: "pc".into(),
        exact: true,
    };
    let check = trek_core::update::Check::rebuild(&config);
    let target = trek_core::update::Target::rebuild();
    let p = trek_core::update::preview(&config, &check, &target).expect("preview");
    let names: Vec<&str> = p.changes.iter().map(|c| c.name.as_str()).collect();
    assert!(names.contains(&"figlet"), "{names:?}");
    assert!(!names.contains(&"home-manager-path"), "{names:?}");
}

#[test]
#[ignore]
fn what_is_built_already_can_be_read_from() {
    if !nixos() {
        return;
    }
    // Import from derivation (Stylix's themes), of something built already.
    let unique = format!("trek-live-ifd-{}", std::process::id());
    let text = format!(
        r#"(import {} {{ }}).writeText "{unique}" "{unique}""#,
        nixpkgs()
    );
    let built = Command::new("nix-build")
        .args(["--no-out-link", "--expr", &text])
        .output()
        .expect("run nix-build");
    assert!(built.status.success(), "{built:?}");
    let f = flake(
        &format!(
            r#"
  environment.systemPackages =
    lib.optional (builtins.readFile (pkgs.writeText "{unique}" "{unique}") == "{unique}") pkgs.figlet;
"#
        ),
        &[],
    );
    let o = read(&f, "pc").expect("read");
    assert!(o.by.contains_key("figlet"));
}

#[test]
#[ignore]
fn config_read_in_part_says_why() {
    if !nixos() {
        return;
    }
    // What it comes to can't be looked at; what's written can.
    let f = flake(
        r#"
  imports = [
    ({ lib, ... }: {
      options.my.y = lib.mkOption { apply = _: abort "broken on purpose"; };
    })
  ];
  my.y = 1;
"#,
        &[],
    );
    let c = trek_core::config::read_config(&Config::Flake {
        dir: f.0.to_string_lossy().into_owned(),
        name: "pc".into(),
        exact: true,
    })
    .expect("read in part");
    let why = c.problem.expect("says why");
    assert!(why.contains("broken on purpose"), "{why}");
    assert!(c.missing.contains(&trek_core::config::Missing::Values));
}

#[test]
#[ignore]
fn a_flakes_only_machine_is_named_as_it_was_read() {
    if !nixos() {
        return;
    }
    let f = flake("", &[]);
    // No name given: the host's, which this flake hasn't, so its only one.
    let o = read_config(&Config::Flake {
        dir: f.0.to_string_lossy().into_owned(),
        name: "not-this-host".into(),
        exact: false,
    })
    .expect("read");
    assert_eq!(o.machine.as_deref(), Some("pc"));
    assert_eq!(read(&f, "pc").expect("read").machine.as_deref(), Some("pc"));
}
