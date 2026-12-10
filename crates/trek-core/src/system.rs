//! Facts about the machine: platform, Nix version and the Nix settings that
//! change what gc keeps.

use std::path::Path;
use std::process::Command;

use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
pub struct System {
    /// `linux`, `macos`, …
    pub os: String,
    pub nixos: bool,
    pub nix_version: Option<String>,
    /// Whether the user's own config enables the new CLI. When false, every
    /// `nix …` command we show must carry `--extra-experimental-features`.
    pub nix_command_enabled: bool,
    /// gc keeps the `.drv` of every live output (Nix default: true).
    pub keep_derivations: bool,
    /// gc keeps the outputs of every live `.drv` (Nix default: false).
    pub keep_outputs: bool,
    /// Identical files are hard-linked, so summed sizes overstate disk use.
    pub auto_optimise_store: bool,
    pub is_root: bool,
    /// Store path of `/run/current-system` (NixOS).
    pub current_system: Option<String>,
    /// Store path of `/run/booted-system` (NixOS).
    pub booted_system: Option<String>,
    /// Problems reading settings; defaults were used.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
}

impl System {
    pub fn probe() -> System {
        let mut sys = System {
            os: std::env::consts::OS.to_string(),
            nixos: Path::new("/etc/NIXOS").exists(),
            nix_version: nix_version(),
            nix_command_enabled: true,
            keep_derivations: true,
            keep_outputs: false,
            auto_optimise_store: false,
            is_root: is_root(),
            current_system: resolve("/run/current-system"),
            booted_system: resolve("/run/booted-system"),
            notes: Vec::new(),
        };
        sys.read_settings();
        sys
    }

    /// True when the running system differs from the booted one: a reboot
    /// would change something.
    pub fn reboot_pending(&self) -> bool {
        matches!((&self.current_system, &self.booted_system), (Some(c), Some(b)) if c != b)
    }

    fn read_settings(&mut self) {
        // First without enabling anything ourselves: if the user's config
        // lacks nix-command, this fails, and that is the answer we need.
        let plain = Command::new("nix")
            .args(["config", "show", "--json"])
            .output();
        let output = match plain {
            Ok(o) if o.status.success() => Some(o.stdout),
            Ok(o) => {
                let err = String::from_utf8_lossy(&o.stderr);
                if err.contains("nix-command") {
                    self.nix_command_enabled = false;
                }
                // Either nix-command is off, or this Nix predates `nix config`.
                ["config", "show-config"].iter().find_map(|sub| {
                    let mut c = Command::new("nix");
                    c.args(["--extra-experimental-features", "nix-command"]);
                    if *sub == "config" {
                        c.args(["config", "show", "--json"]);
                    } else {
                        c.args(["show-config", "--json"]);
                    }
                    c.output()
                        .ok()
                        .filter(|o| o.status.success())
                        .map(|o| o.stdout)
                })
            }
            Err(e) => {
                self.notes.push(format!("cannot run nix: {e}"));
                None
            }
        };
        let Some(json) = output else {
            self.notes
                .push("could not read Nix settings; assuming defaults".into());
            return;
        };
        let Ok(v) = serde_json::from_slice::<serde_json::Value>(&json) else {
            self.notes
                .push("could not parse Nix settings; assuming defaults".into());
            return;
        };
        let get_bool = |k: &str| {
            v.get(k)
                .and_then(|s| s.get("value"))
                .and_then(|b| b.as_bool())
        };
        if let Some(b) = get_bool("keep-derivations") {
            self.keep_derivations = b;
        }
        if let Some(b) = get_bool("keep-outputs") {
            self.keep_outputs = b;
        }
        if let Some(b) = get_bool("auto-optimise-store") {
            self.auto_optimise_store = b;
        }
    }
}

fn nix_version() -> Option<String> {
    let out = Command::new("nix").arg("--version").output().ok()?;
    let s = String::from_utf8_lossy(&out.stdout);
    // "nix (Nix) 2.31.5" or "nix (Lix, like Nix) 2.91.1"
    s.split_whitespace().last().map(str::to_string)
}

fn resolve(link: &str) -> Option<String> {
    std::fs::canonicalize(link)
        .ok()
        .map(|p| p.to_string_lossy().into_owned())
}

fn is_root() -> bool {
    // SAFETY: geteuid has no preconditions and cannot fail.
    unsafe { libc_geteuid() == 0 }
}

unsafe extern "C" {
    #[link_name = "geteuid"]
    fn libc_geteuid() -> u32;
}
