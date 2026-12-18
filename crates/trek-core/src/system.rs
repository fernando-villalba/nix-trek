//! Facts about the machine: platform, Nix version and the Nix settings that
//! change what gc keeps.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use crate::children;

/// How long Nix gets to answer a question about its settings: it answers
/// at once, unless its daemon is wedged, and then the load must not wait
/// for ever.
const ASK: Duration = Duration::from_secs(15);

/// Runs a `nix` command and gives what it said: `children::output_within`,
/// or in tests a Nix that answers as told.
type Ask<'a> = &'a dyn Fn(&mut Command) -> std::io::Result<std::process::Output>;

fn timed_out(e: &std::io::Error) -> bool {
    e.kind() == std::io::ErrorKind::TimedOut
}

/// `ask` as the probe runs it: each command within `ASK`, and once one
/// hasn't answered, no more: a wedged daemon answers none, and waiting for
/// each in turn would add their limits up.
fn asking(
    run: impl Fn(&mut Command) -> std::io::Result<std::process::Output>,
) -> impl Fn(&mut Command) -> std::io::Result<std::process::Output> {
    let stuck = std::cell::Cell::new(false);
    move |c: &mut Command| {
        if stuck.get() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                "not asked: Nix didn't answer the question before",
            ));
        }
        let waiting = children::waiting_on(children::command_words(c), Some(ASK));
        let r = run(c);
        drop(waiting);
        if r.as_ref().is_err_and(timed_out) {
            stuck.set(true);
        }
        r
    }
}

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
    /// Identical files are hard-linked as paths are added, so summed sizes
    /// overstate disk use.
    pub auto_optimise_store: bool,
    /// Some files already are: Nix keeps one link to each shared file in
    /// `/nix/store/.links`, by auto-optimise-store, `nix store optimise` or
    /// NixOS's `nix.optimise.automatic`.
    pub store_optimised: bool,
    pub is_root: bool,
    /// Store path of `/run/current-system` (NixOS).
    pub current_system: Option<String>,
    /// Store path of `/run/booted-system` (NixOS).
    pub booted_system: Option<String>,
    /// Part of the running system only applies after a reboot.
    pub reboot_pending: bool,
    /// The boot partition, if it has one of its own.
    pub boot: Option<Boot>,
    /// A cleanup deleted system generations and didn't get to write the
    /// boot menu, which hasn't been written since: it may list them.
    #[serde(skip)]
    pub menu_behind: bool,
    /// Nix's `store` setting, which `NIX_REMOTE` sets too: the store its
    /// commands use. `None` when it couldn't be read.
    #[serde(skip)]
    pub store: Option<String>,
    /// Problems reading settings; defaults were used.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
}

/// The partition NixOS copies every generation's kernel to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Boot {
    /// "/boot".
    pub path: String,
    pub free_bytes: u64,
    /// What a new kernel takes, going by the one there is.
    pub kernel_bytes: u64,
    /// GRUB only: files in /boot/kernels that no system generation starts
    /// with, and what they take. GRUB copies every generation's kernel
    /// before it removes old ones, so once an update has filled /boot
    /// (leaving a `.tmp`), writing the menu fails until these go.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub unused: Vec<String>,
    pub unused_bytes: u64,
}

impl Boot {
    /// The command that deletes GRUB's unused kernel files, to copy;
    /// `sudo`: with sudo in front (`commands::needs_sudo`).
    pub fn delete_unused(&self, sudo: bool) -> Option<String> {
        if self.unused.is_empty() {
            return None;
        }
        let files: Vec<String> = self
            .unused
            .iter()
            .map(|f| crate::commands::quote(f))
            .collect();
        let sudo = if sudo { "sudo " } else { "" };
        Some(format!("{sudo}rm {}", files.join(" ")))
    }

    pub(crate) fn detect() -> Option<Boot> {
        let switch = std::fs::read("/run/current-system/bin/switch-to-configuration");
        let switch = switch.unwrap_or_default();
        let boot = kernel_folders(&String::from_utf8_lossy(&switch));
        let (path, free_bytes) = boot.iter().find_map(|p| Some((*p, free_on(p)?)))?;
        let size = |f: &str| {
            let m = std::fs::metadata(format!("/run/current-system/{f}"));
            m.map_or(0, |m| m.len())
        };
        let grub = String::from_utf8_lossy(&switch).contains("install-grub");
        let unused = if grub { unused_kernels() } else { Vec::new() };
        let unused_bytes = unused
            .iter()
            .map(|f| std::fs::metadata(f).map_or(0, |m| m.len()))
            .sum();
        Some(Boot {
            path: path.into(),
            free_bytes,
            kernel_bytes: size("kernel") + size("initrd"),
            unused,
            unused_bytes,
        })
    }

    /// Whether a new kernel may not fit: copying it takes room beside the
    /// ones that are there.
    pub fn nearly_full(&self) -> bool {
        self.kernel_bytes > 0 && self.free_bytes < self.kernel_bytes * 3 / 2
    }
}

/// The kernels and initrds in GRUB's /boot/kernels that nothing GRUB's
/// menu is made from starts with: no generation of the system or of a
/// profile of its own (`nixos-rebuild --profile-name`), none of their
/// specialisations, nor what runs or was booted. Only those two kinds of
/// file: the menu also needs others there (an initrd's `-secrets`, Xen),
/// which are never offered.
fn unused_kernels() -> Vec<String> {
    let dir = "/boot/kernels";
    let Ok(files) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let files: Vec<String> = files
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    let links = |folder: &str, prefix: &str| -> Vec<std::path::PathBuf> {
        let entries = std::fs::read_dir(folder).into_iter().flatten().flatten();
        entries
            .filter(|e| {
                let name = e.file_name().to_string_lossy().into_owned();
                name.starts_with(prefix) && name.ends_with("-link")
            })
            .map(|e| e.path())
            .collect()
    };
    let mut systems = links("/nix/var/nix/profiles", "system-");
    systems.extend(links("/nix/var/nix/profiles/system-profiles", ""));
    // Nothing to go by: keep everything.
    if systems.is_empty() {
        return Vec::new();
    }
    systems.extend(["/run/current-system", "/run/booted-system"].map(Into::into));
    let specs: Vec<std::path::PathBuf> = systems
        .iter()
        .flat_map(|s| {
            std::fs::read_dir(s.join("specialisation"))
                .into_iter()
                .flatten()
                .flatten()
        })
        .map(|e| e.path())
        .collect();
    systems.extend(specs);
    let used: Vec<String> = systems
        .iter()
        .flat_map(|s| ["kernel", "initrd"].map(|f| s.join(f)))
        .filter_map(|f| std::fs::canonicalize(f).ok())
        .map(|p| p.to_string_lossy().into_owned())
        .collect();
    unused_of(&files, &used)
        .into_iter()
        .map(|f| format!("{dir}/{f}"))
        .collect()
}

/// GRUB's installer names its copy of a store file by the file's path
/// without `/nix/store/`, `/` made `-`; a copy cut short ends in `.tmp`.
/// Only kernels and initrds are judged; any other file is kept.
fn unused_of(files: &[String], used: &[String]) -> Vec<String> {
    let copies: std::collections::HashSet<String> = used
        .iter()
        .filter_map(|p| p.strip_prefix("/nix/store/"))
        .map(|p| p.replace('/', "-"))
        .collect();
    const KINDS: [&str; 6] = [
        "-bzImage", "-Image", "-zImage", "-vmlinux", "-vmlinuz", "-initrd",
    ];
    let judged = |f: &str| {
        let f = f.strip_suffix(".tmp").unwrap_or(f);
        let hash = f.split('-').next().unwrap_or("");
        hash.len() == 32 && KINDS.iter().any(|k| f.ends_with(k))
    };
    let mut out: Vec<String> = files
        .iter()
        .filter(|f| judged(f))
        .filter(|f| f.ends_with(".tmp") || !copies.contains(f.as_str()))
        .cloned()
        .collect();
    out.sort();
    out
}

/// Where kernels may be copied to, going by the bootloader the system's
/// `switch-to-configuration` installs. GRUB keeps them in /boot: an EFI
/// partition at /boot/efi or /efi holds only GRUB itself.
fn kernel_folders(switch: &str) -> &'static [&'static str] {
    if switch.contains("install-grub") {
        &["/boot"]
    } else {
        &["/boot", "/efi", "/boot/efi"]
    }
}

/// Room left on a partition, if a folder is one.
fn free_on(dir: &str) -> Option<u64> {
    let out = std::process::Command::new("df")
        .args(["-Pk", dir])
        .stdin(std::process::Stdio::null())
        .output()
        .ok()?;
    parse_df(&String::from_utf8_lossy(&out.stdout), dir)
}

fn parse_df(said: &str, dir: &str) -> Option<u64> {
    let words: Vec<&str> = said.lines().nth(1)?.split_whitespace().collect();
    // Somewhere else is what it's a folder of.
    (words.get(5) == Some(&dir)).then_some(())?;
    words.get(3)?.parse::<u64>().ok()?.checked_mul(1024)
}

/// Whether two systems differ in what only booting applies: the kernel,
/// initrd and kernel modules, and the kernel's parameters.
fn boot_differs(a: &Path, b: &Path) -> bool {
    let parts = ["kernel", "initrd", "kernel-modules"].iter().any(|part| {
        let resolve = |sys: &Path| std::fs::canonicalize(sys.join(part)).ok();
        resolve(a) != resolve(b)
    });
    let params = |sys: &Path| std::fs::read_to_string(sys.join("kernel-params")).ok();
    parts || params(a) != params(b)
}

impl System {
    pub fn probe() -> System {
        let ask = asking(|c: &mut Command| children::output_within(c, ASK));
        let said = ask(Command::new("nix").arg("--version"));
        let said = said.map(|o| String::from_utf8_lossy(&o.stdout).into_owned());
        let mut notes = Vec::new();
        let said = said.unwrap_or_else(|e| {
            notes.push(format!("nix --version {}", children::failed(&e)));
            String::new()
        });
        let mut sys = System {
            os: std::env::consts::OS.to_string(),
            nixos: is_nixos(),
            nix_version: version_of(&said),
            nix_command_enabled: true,
            flakes_enabled: true,
            keep_derivations: true,
            keep_outputs: false,
            auto_optimise_store: false,
            store_optimised: optimised(&Path::new(crate::store::STORE_DIR).join(".links")),
            is_root: is_root(),
            current_system: resolve("/run/current-system"),
            booted_system: resolve("/run/booted-system"),
            reboot_pending: false,
            boot: None,
            menu_behind: false,
            store: None,
            notes,
        };
        sys.reboot_pending = sys.needs_reboot();
        sys.boot = sys.nixos.then(Boot::detect).flatten();
        sys.menu_behind = sys.nixos && crate::cleanup::menu_shown_behind();
        sys.read_settings(&ask);
        if determinate(&said) {
            // Its flakes and new CLI are no longer experimental, so they
            // aren't in the list `experimental-features`, and always on.
            sys.nix_command_enabled = true;
            sys.flakes_enabled = true;
        }
        if sys.gc_runs_in_daemon() {
            sys.read_daemon_side(&ask);
        }
        sys
    }

    /// The gc settings that count when gc runs in the daemon.
    fn read_daemon_side(&mut self, ask: Ask) {
        let yours = (self.keep_derivations, self.keep_outputs);
        self.read_daemon_gc_settings(ask);
        // A trusted user's own settings go to the daemon with each
        // request, gc's too. Asked only when it would change anything.
        if yours != (self.keep_derivations, self.keep_outputs) {
            match trusted(ask) {
                Ok(true) => (self.keep_derivations, self.keep_outputs) = yours,
                Ok(false) => {}
                Err(e) => self.notes.push(format!(
                    "could not ask the daemon whether it trusts you (nix store info {e}); \
                     using its gc settings"
                )),
            }
        }
    }

    /// Looks whether the running system differs from the booted one in a
    /// way only a reboot applies. (After any `nixos-rebuild switch` the two
    /// differ, but usually not there.)
    fn needs_reboot(&self) -> bool {
        let (Some(c), Some(b)) = (&self.current_system, &self.booted_system) else {
            return false;
        };
        c != b && boot_differs(Path::new(c), Path::new(b))
    }

    /// The running system is not the booted one (any difference).
    pub fn switched_since_boot(&self) -> bool {
        matches!((&self.current_system, &self.booted_system), (Some(c), Some(b)) if c != b)
    }

    /// gc runs in the Nix daemon unless we own the store (root, or a
    /// single-user install). The daemon ignores an untrusted user's own
    /// nix.conf and NIX_CONFIG, so its keep-* settings are what decide what
    /// is garbage; a trusted user's (`trusted-users`) count.
    fn gc_runs_in_daemon(&self) -> bool {
        if self.is_root {
            return false;
        }
        match std::fs::metadata("/nix/var/nix/db") {
            Ok(m) => !is_mine(&m),
            Err(_) => true,
        }
    }

    /// Reads the keep-* settings the way the daemon sees them: without the
    /// user's config files or NIX_CONFIG.
    fn read_daemon_gc_settings(&mut self, ask: Ask) {
        let mut c = Command::new("nix");
        c.args(["--extra-experimental-features", "nix-command"])
            .args(["config", "show", "--json"])
            .env_remove("NIX_CONFIG")
            .env("NIX_USER_CONF_FILES", "/dev/null");
        match ask(&mut c) {
            Err(e) if timed_out(&e) => self.notes.push(format!(
                "could not read the daemon's gc settings (nix config show {}); using yours",
                children::failed(&e)
            )),
            out => {
                let json = out.ok().filter(|o| o.status.success()).map(|o| o.stdout);
                self.take_daemon_gc_settings(json.as_deref());
            }
        }
    }

    /// What `nix config show --json` said as the daemon reads it, or
    /// `None` if it couldn't be asked. Either way, a note says when the
    /// user's own settings stand in.
    fn take_daemon_gc_settings(&mut self, json: Option<&[u8]>) {
        let Some(json) = json else {
            self.notes
                .push("could not read the daemon's gc settings; using yours".into());
            return;
        };
        match serde_json::from_slice(json) {
            Ok(v) => self.take_gc_settings(&v),
            Err(_) => self
                .notes
                .push("could not parse the daemon's gc settings; using yours".into()),
        }
    }

    /// The settings that decide what gc keeps, from `nix config show
    /// --json`; those it doesn't give stay as they are.
    fn take_gc_settings(&mut self, v: &serde_json::Value) {
        let get = |k: &str| setting(v, k).and_then(serde_json::Value::as_bool);
        for (k, to) in [
            ("keep-derivations", &mut self.keep_derivations),
            ("keep-outputs", &mut self.keep_outputs),
            ("auto-optimise-store", &mut self.auto_optimise_store),
        ] {
            if let Some(b) = get(k) {
                *to = b;
            }
        }
    }

    fn read_settings(&mut self, ask: Ask) {
        // First without enabling anything ourselves: if the user's config
        // lacks nix-command, this fails, and that is the answer we need.
        let plain = ask(Command::new("nix").args(["config", "show", "--json"]));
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
                    ask(&mut c)
                        .ok()
                        .filter(|o| o.status.success())
                        .map(|o| o.stdout)
                })
            }
            Err(e) if timed_out(&e) => {
                self.notes.push(format!(
                    "could not read Nix settings (nix config show {}); assuming defaults",
                    children::failed(&e)
                ));
                return;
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
        let store = setting(&v, "store").and_then(|s| s.as_str());
        self.store = store.map(String::from);
        if let Some(f) = setting(&v, "experimental-features").and_then(|f| f.as_array()) {
            self.flakes_enabled = f.iter().any(|f| f.as_str() == Some("flakes"));
        }
        self.take_gc_settings(&v);
    }
}

/// A setting's value in what `nix config show --json` prints.
fn setting<'a>(v: &'a serde_json::Value, key: &str) -> Option<&'a serde_json::Value> {
    v.get(key)?.get("value")
}

/// The database of the store Nix uses, from its `store` setting: on this
/// machine, or `None` for another (a remote one, or one in a folder of its
/// own, whose paths aren't where nix-trek looks).
pub fn store_db(store: Option<&str>) -> Option<PathBuf> {
    let state = |dir: &str| Path::new(dir).join("db/db.sqlite");
    // Nix's own variables, which move the store whatever the setting says.
    let var = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
    if var("NIX_STORE_DIR").is_some_and(|d| !same(&d, crate::store::STORE_DIR)) {
        return None;
    }
    let here = state(&var("NIX_STATE_DIR").unwrap_or_else(|| "/nix/var/nix".into()));
    let store = store.unwrap_or("auto");
    let (kind, params) = store.split_once('?').unwrap_or((store, ""));
    let param = |k: &str| {
        let mut pairs = params.split('&').filter_map(|p| p.split_once('='));
        pairs.find(|(key, _)| *key == k).map(|(_, v)| v.to_string())
    };
    match kind {
        "" | "auto" | "daemon" | "local" if params.is_empty() => Some(here),
        "unix://" | "unix:///nix/var/nix/daemon-socket/socket" if params.is_empty() => Some(here),
        "local" => {
            let root = param("root");
            if param("store").or(param("real")).is_some() {
                return None;
            }
            let at = |r: &str| format!("{}/nix/var/nix", r.trim_end_matches('/'));
            let dir = param("state").or(root.as_deref().map(at));
            Some(dir.map_or(here, |d| state(&d)))
        }
        _ => None,
    }
}

/// Two paths that are the same folder or file.
pub fn same(a: impl AsRef<Path>, b: impl AsRef<Path>) -> bool {
    let real = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    real(a.as_ref()) == real(b.as_ref())
}

/// Whether the daemon trusts this user: `nix store info --json` says
/// `"trusted": 1` (`true` from Nix 2.35 on). An answer that doesn't say
/// counts as not; no answer in time is an error, in words.
fn trusted(ask: Ask) -> Result<bool, String> {
    let mut c = Command::new("nix");
    c.args(["--extra-experimental-features", "nix-command"])
        .args(["store", "info", "--json"]);
    match ask(&mut c) {
        Ok(o) => Ok(o.status.success() && trusted_in(&o.stdout)),
        Err(e) if timed_out(&e) => Err(children::failed(&e)),
        Err(_) => Ok(false),
    }
}

fn trusted_in(json: &[u8]) -> bool {
    let v: Option<serde_json::Value> = serde_json::from_slice(json).ok();
    let t = v.as_ref().and_then(|v| v.get("trusted"));
    t.is_some_and(|t| t.as_u64() == Some(1) || t.as_bool() == Some(true))
}

/// Whether `nix --version` says this is Determinate Nix:
/// `nix (Determinate Nix 3.8.2) 2.30.1`.
fn determinate(said: &str) -> bool {
    said.lines()
        .next()
        .is_some_and(|l| l.contains("(Determinate Nix"))
}

/// The version in what `nix --version` prints: the first line's last word.
/// Lix prints more lines after it (its features, its folders).
fn version_of(said: &str) -> Option<String> {
    let first = said.lines().next()?;
    first.split_whitespace().last().map(str::to_string)
}

fn resolve(link: &str) -> Option<String> {
    std::fs::canonicalize(link)
        .ok()
        .map(|p| p.to_string_lossy().into_owned())
}

pub(crate) fn effective_uid() -> u32 {
    // SAFETY: geteuid has no preconditions and cannot fail.
    unsafe { libc::geteuid() }
}

/// What kind of Nix machine this is, for the words that differ by it:
/// whose config, and what rebuilds it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Machine {
    NixOs,
    /// A Mac whose system nix-darwin builds: it links /run/current-system.
    NixDarwin,
    /// Nix on another system: profiles, no system config.
    Other,
}

impl Machine {
    pub fn of(nixos: bool, os: &str, current_system: bool) -> Machine {
        match (nixos, os, current_system) {
            (true, ..) => Machine::NixOs,
            (false, "macos", true) => Machine::NixDarwin,
            _ => Machine::Other,
        }
    }

    /// This one, from two files: for words wanted before anything is read
    /// (`--help`).
    pub fn here() -> Machine {
        let current = Path::new("/run/current-system").exists();
        Machine::of(is_nixos(), std::env::consts::OS, current)
    }

    /// "your NixOS config", "your nix-darwin config"; `None` where the
    /// system has no config of its own.
    pub fn config(self) -> Option<&'static str> {
        match self {
            Machine::NixOs => Some("your NixOS config"),
            Machine::NixDarwin => Some("your nix-darwin config"),
            Machine::Other => None,
        }
    }
}

impl System {
    pub fn machine(&self) -> Machine {
        Machine::of(self.nixos, &self.os, self.current_system.is_some())
    }
}

/// Whether this machine runs NixOS: it marks itself with `/etc/NIXOS`.
pub fn is_nixos() -> bool {
    Path::new("/etc/NIXOS").exists()
}

/// Whether this process's user owns the file `m` describes.
pub(crate) fn is_mine(m: &std::fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    m.uid() == effective_uid()
}

/// Whether `path` is there and this process's user owns it (links
/// followed).
pub(crate) fn owns(path: impl AsRef<Path>) -> bool {
    std::fs::metadata(path).is_ok_and(|m| is_mine(&m))
}

pub fn is_root() -> bool {
    effective_uid() == 0
}

/// Whether `links` (the store's `.links`) has anything in it. Only the
/// first entry is read: there may be millions.
fn optimised(links: &Path) -> bool {
    std::fs::read_dir(links).is_ok_and(|mut d| d.next().is_some())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_machine_is_nixos_nix_darwin_or_neither() {
        assert_eq!(Machine::of(true, "linux", true), Machine::NixOs);
        assert_eq!(Machine::of(false, "macos", true), Machine::NixDarwin);
        assert_eq!(Machine::of(false, "macos", false), Machine::Other);
        assert_eq!(Machine::of(false, "linux", false), Machine::Other);
        assert_eq!(Machine::Other.config(), None);
        assert_eq!(Machine::NixDarwin.config(), Some("your nix-darwin config"));
    }

    #[test]
    fn once_nix_doesnt_answer_the_probe_asks_no_more() {
        use std::cell::Cell;
        let calls = Cell::new(0);
        let ask = asking(|c: &mut Command| {
            calls.set(calls.get() + 1);
            // While it runs, a face can say what it waits for.
            let said = children::waiting(Duration::ZERO);
            assert!(
                said.iter()
                    .any(|w| w.contains(&format!("`{}`", children::command_words(c))))
            );
            Err(std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                "took over 15s",
            ))
        });
        let mut c = Command::new("nix");
        c.args([
            "--extra-experimental-features",
            "nix-command",
            "config",
            "show",
            "--json",
        ]);
        assert!(ask(&mut c).is_err());
        let said = children::waiting(Duration::ZERO);
        assert!(!said.iter().any(|w| w.contains("nix config show")));
        // The next question isn't put to a Nix that didn't answer.
        let e = ask(&mut Command::new("nix")).unwrap_err();
        assert!(timed_out(&e));
        assert_eq!(calls.get(), 1);
    }

    #[test]
    fn a_command_is_named_as_typed_without_its_options() {
        let mut c = Command::new("nix");
        c.args([
            "--extra-experimental-features",
            "nix-command",
            "store",
            "info",
            "--json",
        ]);
        assert_eq!(children::command_words(&c), "nix store info");
        assert_eq!(
            children::command_words(Command::new("nix").arg("--version")),
            "nix --version"
        );
    }

    #[test]
    fn what_you_make_is_yours_and_what_isnt_there_is_not() {
        let dir = std::env::temp_dir().join(format!("trek-owns-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert!(owns(&dir));
        assert!(is_mine(&std::fs::metadata(&dir).unwrap()));
        std::fs::remove_dir(&dir).unwrap();
        assert!(!owns(&dir));
        // `/` is root's: yours only when you are root.
        assert_eq!(owns("/"), is_root());
    }

    #[test]
    fn an_optimised_store_has_links() {
        let dir = std::env::temp_dir().join(format!("trek-system-links-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        assert!(!optimised(&dir));
        std::fs::create_dir_all(&dir).unwrap();
        assert!(!optimised(&dir));
        std::fs::write(dir.join("0a1b"), "x").unwrap();
        assert!(optimised(&dir));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_version_is_the_first_lines_last_word() {
        let v = |s: &str| version_of(s);
        assert_eq!(v("nix (Nix) 2.31.5\n").as_deref(), Some("2.31.5"));
        assert_eq!(
            v("nix (Determinate Nix 3.8.2) 2.30.1\n").as_deref(),
            Some("2.30.1")
        );
        let lix = "nix (Lix, like Nix) 2.95.4\nSystem type: x86_64-linux\n\
                   Features: gc, signed-caches\n\
                   Data directory: /nix/store/6y09aaaa-lix-2.95.4/share\n";
        assert_eq!(v(lix).as_deref(), Some("2.95.4"));
        assert_eq!(v(""), None);
    }

    #[test]
    fn the_daemons_gc_settings_say_so_when_they_cant_be_read() {
        let mut sys = crate::fixture::system();
        let said = br#"{"keep-outputs":{"value":true},"keep-derivations":{"value":false}}"#;
        sys.take_daemon_gc_settings(Some(said));
        assert_eq!((sys.keep_derivations, sys.keep_outputs), (false, true));
        assert!(sys.notes.is_empty());
        // Nix answered, but not with JSON: the user's settings stand in,
        // and that is said, as when it couldn't be asked.
        sys.take_daemon_gc_settings(Some(b"warning: something\n"));
        assert_eq!((sys.keep_derivations, sys.keep_outputs), (false, true));
        assert!(
            sys.notes[0].contains("daemon's gc settings"),
            "{:?}",
            sys.notes
        );
        sys.take_daemon_gc_settings(None);
        assert_eq!(sys.notes.len(), 2);
    }

    #[test]
    fn a_nix_that_doesnt_answer_in_time_is_said_and_not_waited_for_again() {
        // A wedged daemon: every question times out. Each is asked once
        // (no fallbacks after a timeout), and each says what wasn't read.
        let asked = std::cell::Cell::new(0);
        let wedged = |_: &mut Command| {
            asked.set(asked.get() + 1);
            Err(std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                "took over 15s",
            ))
        };
        let mut sys = crate::fixture::system();
        sys.read_settings(&wedged);
        assert_eq!(asked.get(), 1);
        assert_eq!(
            sys.notes,
            ["could not read Nix settings (nix config show took over 15s); assuming defaults"]
        );
        // The daemon's settings, then whether it trusts you: the user's
        // own differ, so trust would be asked.
        let mut sys = crate::fixture::system();
        let daemon = |c: &mut Command| {
            let store_info = c.get_args().any(|a| a == "store");
            if store_info {
                return wedged(c);
            }
            let said = br#"{"keep-outputs":{"value":false},"keep-derivations":{"value":true}}"#;
            let ok = std::process::Command::new("true").output()?;
            Ok(std::process::Output {
                stdout: said.to_vec(),
                ..ok
            })
        };
        sys.keep_outputs = true;
        sys.read_daemon_side(&daemon);
        assert_eq!(
            sys.notes,
            [
                "could not ask the daemon whether it trusts you (nix store info took over 15s); \
              using its gc settings"
            ]
        );
        assert!(!sys.keep_outputs, "the daemon's settings stand");
        sys.notes.clear();
        sys.read_daemon_side(&wedged);
        assert_eq!(
            sys.notes,
            [
                "could not read the daemon's gc settings (nix config show took over 15s); using yours"
            ]
        );
    }

    #[test]
    fn trust_is_read_from_store_info() {
        assert!(trusted_in(
            br#"{"trusted":1,"url":"daemon","version":"2.31.5"}"#
        ));
        assert!(!trusted_in(br#"{"trusted":0,"url":"daemon"}"#));
        assert!(trusted_in(br#"{"trusted":true}"#));
        assert!(!trusted_in(br#"{"trusted":false}"#));
        assert!(!trusted_in(br#"{"url":"daemon"}"#));
        assert!(!trusted_in(b"not json"));
    }

    #[test]
    fn determinate_nix_is_known_by_its_version() {
        assert!(determinate("nix (Determinate Nix 3.8.2) 2.30.1\n"));
        assert!(!determinate("nix (Nix) 2.31.5\n"));
        assert!(!determinate("nix (Lix, like Nix) 2.95.4\n"));
    }

    #[test]
    fn the_store_nix_uses_says_which_database_is_its() {
        let db = |s: &str| store_db(Some(s)).map(|p| p.display().to_string());
        let here = Some("/nix/var/nix/db/db.sqlite".to_string());
        if std::env::var_os("NIX_STATE_DIR").is_some()
            || std::env::var_os("NIX_STORE_DIR").is_some()
        {
            return;
        }
        for s in [
            "auto",
            "daemon",
            "local",
            "unix://",
            "unix:///nix/var/nix/daemon-socket/socket",
        ] {
            assert_eq!(db(s), here, "{s}");
        }
        assert_eq!(store_db(None).map(|p| p.display().to_string()), here);
        assert_eq!(
            db("local?root=/homes/me/alt").as_deref(),
            Some("/homes/me/alt/nix/var/nix/db/db.sqlite")
        );
        assert_eq!(
            db("local?state=/x/state").as_deref(),
            Some("/x/state/db/db.sqlite")
        );
        for s in [
            "ssh-ng://pc",
            "https://cache.nixos.org",
            "unix:///run/other.sock",
            "local?store=/tmp/s",
        ] {
            assert_eq!(db(s), None, "{s}");
        }
    }

    #[test]
    fn new_kernel_parameters_take_a_restart() {
        let dir = std::env::temp_dir().join(format!("trek-params-{}", std::process::id()));
        let (a, b) = (dir.join("a"), dir.join("b"));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("bzImage"), "").unwrap();
        for sys in [&a, &b] {
            std::fs::create_dir_all(sys).unwrap();
            std::os::unix::fs::symlink(dir.join("bzImage"), sys.join("kernel")).unwrap();
        }
        // Neither has any: no difference.
        assert!(!boot_differs(&a, &b));
        std::fs::write(a.join("kernel-params"), "quiet").unwrap();
        std::fs::write(b.join("kernel-params"), "quiet").unwrap();
        assert!(!boot_differs(&a, &b));
        std::fs::write(b.join("kernel-params"), "quiet mitigations=off").unwrap();
        assert!(boot_differs(&a, &b));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn grubs_efi_partition_holds_no_kernels() {
        let grub = "export INSTALL_BOOTLOADER='/nix/store/clnf-install-grub.sh'";
        assert_eq!(kernel_folders(grub), ["/boot"]);
        let other = "export INSTALL_BOOTLOADER='/nix/store/abcd-systemd-boot'";
        assert!(kernel_folders(other).contains(&"/boot/efi"));
        assert!(kernel_folders("").contains(&"/boot/efi"));
    }

    #[test]
    fn a_boot_partition_is_one_of_its_own() {
        let df = "Filesystem 1024-blocks Used Available Capacity Mounted on\n/dev/sda1 522984 510000 12984 98% /boot\n";
        assert_eq!(parse_df(df, "/boot"), Some(12984 * 1024));
        // Only a folder of the disk everything is on.
        assert_eq!(parse_df(&df.replace("/boot", "/"), "/boot"), None);
        assert_eq!(parse_df("", "/boot"), None);
        let b = |free, kernel| Boot {
            path: "/boot".into(),
            free_bytes: free,
            kernel_bytes: kernel,
            unused: Vec::new(),
            unused_bytes: 0,
        };
        assert!(b(100, 80).nearly_full());
        assert!(!b(120, 80).nearly_full());
        // Not known how big a kernel is.
        assert!(!b(0, 0).nearly_full());
    }

    #[test]
    fn grub_kernels_no_generation_starts_with_are_unused() {
        let h = |c: char| c.to_string().repeat(32);
        let used = [
            format!("/nix/store/{}-linux-6.12/bzImage", h('a')),
            format!("/nix/store/{}-initrd-linux-6.12/initrd", h('b')),
        ];
        let files = [
            format!("{}-linux-6.12-bzImage", h('a')),
            format!("{}-initrd-linux-6.12-initrd", h('b')),
            format!("{}-linux-7.1.2-bzImage", h('c')),
            format!("{}-initrd-linux-7.1.2-initrd.tmp", h('d')),
            // What else GRUB keeps there is never offered.
            format!("{}-nixos-system-pc-26.05-secrets", h('e')),
            format!("{}-xen-4.19-xen.gz", h('f')),
            "grub.cfg".to_string(),
        ];
        assert_eq!(
            unused_of(&files, &used),
            [
                format!("{}-linux-7.1.2-bzImage", h('c')),
                format!("{}-initrd-linux-7.1.2-initrd.tmp", h('d')),
            ]
        );
    }

    /// df saying more kilobytes than bytes can count is no answer, not an
    /// overflow.
    #[test]
    fn a_partition_too_big_to_count_is_no_answer() {
        let said = "Filesystem 1024-blocks Used Available Capacity Mounted\n\
                    /dev/x 1 1 18446744073709551615 1% /boot\n";
        assert_eq!(parse_df(said, "/boot"), None);
        let said = said.replace("18446744073709551615", "3");
        assert_eq!(parse_df(&said, "/boot"), Some(3072));
    }

    /// What Nix and the system say, made up and damaged: read without a
    /// panic.
    #[test]
    fn fuzzed_answers_read_safely() {
        use crate::fuzz::Rng;
        let mut rng = Rng::new(71);
        let config = r#"{"keep-outputs": {"value": true}, "experimental-features": {"value": ["flakes"]},
            "store": {"value": "local?root=/x&state=/y"}}"#;
        let json = [
            "{",
            "}",
            "[",
            "]",
            ":",
            ",",
            "\"",
            "\"value\"",
            "true",
            "1",
            "\"trusted\"",
        ];
        let store = [
            "local", "daemon", "auto", "unix://", "?", "&", "=", "root", "state", "real", "/",
        ];
        let df = [
            "Filesystem",
            " ",
            "\n",
            "/boot",
            "1%",
            "18446744073709551615",
        ];
        let boot = [
            "-bzImage",
            "-initrd",
            ".tmp",
            "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
            "/nix/store/",
            "/",
        ];
        for _ in 0..20_000 {
            let said = rng.text(&["nix", "(Determinate Nix", "2.31.5", "\n", " "], 6);
            let _ = (version_of(&said), determinate(&said));
            let _ = trusted_in(rng.mutate(r#"{"trusted": 1}"#, &json).as_bytes());
            let mut sys = crate::fixture::system();
            sys.take_daemon_gc_settings(Some(rng.mutate(config, &json).as_bytes()));
            let _ = store_db(Some(&rng.text(&store, 8)));
            let _ = parse_df(&rng.text(&df, 12), "/boot");
            let files: Vec<String> = (0..3).map(|_| rng.text(&boot, 4)).collect();
            let used: Vec<String> = (0..3).map(|_| rng.text(&boot, 4)).collect();
            let _ = unused_of(&files, &used);
        }
    }
}
