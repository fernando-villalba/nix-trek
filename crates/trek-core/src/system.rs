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
    /// Whether it also enables flakes: without, `nixpkgs#hello` is refused.
    pub flakes_enabled: bool,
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
    /// Part of the running system only applies after a reboot.
    pub reboot_pending: bool,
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
            flakes_enabled: true,
            keep_derivations: true,
            keep_outputs: false,
            auto_optimise_store: false,
            is_root: is_root(),
            current_system: resolve("/run/current-system"),
            booted_system: resolve("/run/booted-system"),
            reboot_pending: false,
            notes: Vec::new(),
        };
        sys.reboot_pending = sys.needs_reboot();
        sys.read_settings();
        if sys.gc_runs_in_daemon() {
            sys.read_daemon_gc_settings();
        }
        sys
    }

    /// Looks whether the running system differs from the booted one in a
    /// way only a reboot applies: kernel, initrd or kernel modules. (After
    /// any `nixos-rebuild switch` the two differ, but usually not there.)
    fn needs_reboot(&self) -> bool {
        let (Some(c), Some(b)) = (&self.current_system, &self.booted_system) else {
            return false;
        };
        c != b
            && ["kernel", "initrd", "kernel-modules"].iter().any(|part| {
                let resolve = |sys: &str| std::fs::canonicalize(Path::new(sys).join(part)).ok();
                resolve(c) != resolve(b)
            })
    }

    /// The running system is not the booted one (any difference).
    pub fn switched_since_boot(&self) -> bool {
        matches!((&self.current_system, &self.booted_system), (Some(c), Some(b)) if c != b)
    }

    /// gc runs in the Nix daemon unless we own the store (root, or a
    /// single-user install). The daemon ignores the user's own nix.conf and
    /// NIX_CONFIG, so its keep-* settings are what decide what is garbage.
    fn gc_runs_in_daemon(&self) -> bool {
        use std::os::unix::fs::MetadataExt;
        if self.is_root {
            return false;
        }
        match std::fs::metadata("/nix/var/nix/db") {
            Ok(m) => m.uid() != effective_uid(),
            Err(_) => true,
        }
    }

    /// Reads the keep-* settings the way the daemon sees them: without the
    /// user's config files or NIX_CONFIG.
    fn read_daemon_gc_settings(&mut self) {
        let out = Command::new("nix")
            .args([
                "--extra-experimental-features",
                "nix-command",
                "config",
                "show",
                "--json",
            ])
            .env_remove("NIX_CONFIG")
            .env("NIX_USER_CONF_FILES", "/dev/null")
            .output();
        let Some(json) = out.ok().filter(|o| o.status.success()).map(|o| o.stdout) else {
            self.notes
                .push("could not read the daemon's gc settings; using yours".into());
            return;
        };
        if let Ok(v) = serde_json::from_slice::<serde_json::Value>(&json) {
            let get = |k: &str| {
                v.get(k)
                    .and_then(|s| s.get("value"))
                    .and_then(|b| b.as_bool())
            };
            if let Some(b) = get("keep-derivations") {
                self.keep_derivations = b;
            }
            if let Some(b) = get("keep-outputs") {
                self.keep_outputs = b;
            }
            if let Some(b) = get("auto-optimise-store") {
                self.auto_optimise_store = b;
            }
        }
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
        let features = v.get("experimental-features");
        if let Some(f) = features.and_then(|f| f.get("value")?.as_array()) {
            self.flakes_enabled = f.iter().any(|f| f.as_str() == Some("flakes"));
        }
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

pub(crate) fn effective_uid() -> u32 {
    // SAFETY: geteuid has no preconditions and cannot fail.
    unsafe { libc_geteuid() }
}

pub fn is_root() -> bool {
    effective_uid() == 0
}

unsafe extern "C" {
    #[link_name = "geteuid"]
    fn libc_geteuid() -> u32;
}
