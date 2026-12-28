//! A snapshot of every valid store path: name, size, references, deriver.
//!
//! Two ways to get one:
//! - **database**: Nix's own SQLite file, opened read-only. Milliseconds.
//! - **nix command**: `nix path-info --all --json`. Slower, but it is the
//!   documented interface, works with any store Nix can reach, and survives a
//!   change of database schema.
//!
//! [`Snapshot::load`] tries the database first and falls back on its own,
//! recording why in [`Snapshot::fallback_reason`].

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde::Serialize;

use crate::graph::{Csr, NONE};

pub const STORE_DIR: &str = "/nix/store";
pub const DEFAULT_DB: &str = "/nix/var/nix/db/db.sqlite";
/// The database schema version this reader understands. Nix has used 10
/// for years; Lix uses it too.
pub const KNOWN_SCHEMA: &str = "10";

/// Reads a small file that anyone may have made, like one in somebody's
/// store path: a link in it can lead anywhere. Only a plain file of at most
/// `max` bytes is read; anything else is refused without being opened,
/// because opening one can act: a FIFO waits for a writer, a tape rewinds,
/// a watchdog starts counting down to a reboot.
pub fn read_small_file(path: &Path, max: u64) -> std::io::Result<String> {
    use std::io::{Error, ErrorKind, Read};
    use std::os::unix::fs::OpenOptionsExt;
    let small_file = |meta: std::fs::Metadata| meta.is_file() && meta.len() <= max;
    let refused = || {
        let e = format!("{} isn't a file of at most {max} bytes", path.display());
        Err(Error::new(ErrorKind::InvalidData, e))
    };
    // Follows links, so it is what the link leads to that is looked at.
    if !small_file(std::fs::metadata(path)?) {
        return refused();
    }
    // The link can be changed to lead elsewhere before the open: opened
    // without waiting, in case it is a FIFO by then, and looked at again.
    let file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(path)?;
    if !small_file(file.metadata()?) {
        return refused();
    }
    let mut text = String::new();
    file.take(max).read_to_string(&mut text)?;
    Ok(text)
}

/// Whether a store path, by its path or its name, is a recipe (`.drv`).
pub fn is_derivation(path: &str) -> bool {
    path.ends_with(".drv")
}

/// Where a snapshot came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    Database,
    NixCommand,
}

/// Which source to use.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceChoice {
    /// Database, falling back to the nix command.
    Auto,
    Database,
    NixCommand,
}

#[derive(Debug, Clone)]
pub struct LoadOptions {
    pub source: SourceChoice,
    pub db_path: PathBuf,
    /// The user chose this database. Then a failure to read it is an error:
    /// falling back to the nix command would silently read a different store.
    pub db_explicit: bool,
}

impl Default for LoadOptions {
    fn default() -> Self {
        LoadOptions {
            source: SourceChoice::Auto,
            db_path: PathBuf::from(DEFAULT_DB),
            db_explicit: false,
        }
    }
}

/// The base name of a path in the store, `<hash>-<name>`:
/// `/nix/store/abc…-bash/bin/sh` → `abc…-bash`. `None` outside the store.
pub fn in_store(path: &str) -> Option<&str> {
    let rest = path.strip_prefix(STORE_DIR)?.strip_prefix('/')?;
    rest.split('/').next()
}

/// A path's base name: `in_store`'s, or for one already without the store's
/// folder (`abc…-bash/bin/sh`), its first part.
pub fn base_name_of(path: &str) -> &str {
    in_store(path).unwrap_or_else(|| path.split('/').next().unwrap_or(path))
}

/// A store path's name without the hash: `abc…-hello-2.12` → `hello-2.12`.
pub fn name_of(base: &str) -> &str {
    base.get(33..).unwrap_or(base)
}

/// The start of a base name's hash, which tells two paths of one name
/// apart: "1a2b" of `1a2b…-firefox-146.0`.
pub fn hash_start(base: &str) -> &str {
    base.get(..4).unwrap_or_default()
}

/// What follows a name to tell it from another of the same name: the start
/// of its hash, "  1a2b…".
pub fn hash_tag(hash: &str) -> String {
    format!("  {hash}…")
}

/// What "(source)" after a name means: Nix calls such a folder `source`,
/// and nix-trek names it by what's in it ("nix-trek (source)").
pub const SOURCE_MEANS: &str = "a folder Nix copied into the store to build from: a flake you built or ran, or one of its inputs";

/// A line to put under a list of names when one of them is a "(source)":
/// what that means, said once.
pub fn source_note<'a>(names: impl IntoIterator<Item = &'a str>) -> Option<String> {
    names
        .into_iter()
        .any(|n| n.ends_with(" (source)"))
        .then(|| format!("(source): {SOURCE_MEANS}"))
}

/// A name, with the start of its hash after it when it has a twin:
/// "nix-trek (source)  1a2b…".
pub fn twin_label(name: &str, hash: Option<&str>) -> String {
    match hash {
        Some(h) => format!("{name}{}", hash_tag(h)),
        None => name.to_string(),
    }
}

/// Which of a set of rows share their name with another row of the same
/// set: those need the start of their hash to be told apart, the rest
/// don't. Twins are a set's, not the store's: a name shown once needs
/// nothing after it, however many paths elsewhere have it.
pub fn shared_names<S: AsRef<str>>(names: &[S]) -> Vec<bool> {
    let mut seen: HashMap<&str, usize> = HashMap::with_capacity(names.len());
    for n in names {
        *seen.entry(n.as_ref()).or_default() += 1;
    }
    names.iter().map(|n| seen[n.as_ref()] > 1).collect()
}

/// How a path got here, as far as Nix wrote down.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum CameFrom {
    /// Signed by a cache: "cache.nixos.org".
    Cache(String),
    /// Built on this machine.
    Built,
    /// Files put in the store as they are: a config, a copy of nixpkgs.
    Files,
    /// None of that: unsigned, and not from here.
    #[default]
    Copied,
}

impl CameFrom {
    /// From the columns of Nix's database, or the fields of its JSON.
    fn new(built: bool, signature: Option<&str>, files: bool) -> CameFrom {
        match signature.and_then(signer) {
            _ if built => CameFrom::Built,
            Some(s) => CameFrom::Cache(crate::roots::printable(s)),
            None if files => CameFrom::Files,
            None => CameFrom::Copied,
        }
    }

    pub fn describe(&self) -> &str {
        match self {
            CameFrom::Cache(s) => s,
            CameFrom::Built => "built on this machine",
            CameFrom::Files => "files, not a build",
            CameFrom::Copied => "copied here, no signature",
        }
    }

    /// What JSON calls it.
    pub fn kind(&self) -> &'static str {
        match self {
            CameFrom::Cache(_) => "cache",
            CameFrom::Built => "built",
            CameFrom::Files => "files",
            CameFrom::Copied => "copied",
        }
    }
}

/// `cache.nixos.org-1:base64…` → `cache.nixos.org`.
fn signer(signature: &str) -> Option<&str> {
    let key = signature.split_once(':')?.0;
    let name = match key.rsplit_once('-') {
        Some((n, v)) if !v.is_empty() && v.bytes().all(|b| b.is_ascii_digit()) => n,
        _ => key,
    };
    (!name.is_empty()).then_some(name)
}

/// Every valid store path, as dense ids `0..len()`.
#[derive(Debug, Default)]
pub struct Snapshot {
    /// Base names, `<hash>-<name>`.
    names: Vec<Box<str>>,
    pub nar_size: Vec<u64>,
    /// Unix seconds.
    pub registration_time: Vec<i64>,
    /// The `.drv` that built each path, if that `.drv` is itself valid.
    pub deriver: Vec<u32>,
    /// What each path refers to (its run-time dependencies).
    pub refs: Csr,
    /// `(drv, output)` pairs where both are valid: what each `.drv` builds.
    pub drv_outputs: Vec<(u32, u32)>,
    /// How each path got here: an index into `origins`.
    came_from: Vec<u8>,
    origins: Vec<CameFrom>,
    by_hash: HashMap<[u8; 32], u32>,
    pub source: Option<Source>,
    /// Set when the database could not be used and the nix command was.
    pub fallback_reason: Option<String>,
    /// False when the source could not say what `.drv` files build
    /// (the nix command fallback cannot).
    pub has_drv_outputs: bool,
    /// Better names for paths Nix named badly.
    labels: HashMap<u32, Box<str>>,
    /// By path, whether another has its `display_name`: worked out when
    /// first asked, after the names are settled.
    twins: std::sync::OnceLock<Vec<bool>>,
    /// Who refers to each path: `refs` reversed, worked out once, when
    /// first asked.
    preds: std::sync::OnceLock<Csr>,
}

/// A raw path record before ids are assigned.
#[derive(Debug, Clone, PartialEq)]
pub struct RawPath {
    /// Base name, `<hash>-<name>`.
    pub name: String,
    pub nar_size: u64,
    pub registration_time: i64,
    pub deriver: Option<String>,
    pub references: Vec<String>,
    pub came_from: CameFrom,
}

impl Snapshot {
    pub fn load(opts: &LoadOptions) -> Result<Snapshot, String> {
        match opts.source {
            SourceChoice::Database => Snapshot::from_database(&opts.db_path),
            SourceChoice::NixCommand => Snapshot::from_nix_command(),
            SourceChoice::Auto => match Snapshot::read_db(&opts.db_path) {
                Ok(s) => Ok(s),
                Err((why, again)) if opts.db_explicit || !again => Err(why),
                Err((why, _)) => {
                    let mut s = Snapshot::from_nix_command().map_err(|e| both_failed(&why, e))?;
                    s.fallback_reason = Some(why);
                    Ok(s)
                }
            },
        }
    }

    pub fn len(&self) -> usize {
        self.names.len()
    }

    pub fn is_empty(&self) -> bool {
        self.names.is_empty()
    }

    /// Base name, `<hash>-<name>`.
    pub fn base_name(&self, id: u32) -> &str {
        &self.names[id as usize]
    }

    /// The part after the hash: `hello-2.12.3`.
    pub fn display_name(&self, id: u32) -> &str {
        if let Some(l) = self.labels.get(&id) {
            return l;
        }
        name_of(self.base_name(id))
    }

    /// What refers to each path: the references reversed. Worked out once
    /// per reading, as the references never change.
    pub fn preds(&self) -> &Csr {
        self.preds.get_or_init(|| self.refs.reversed())
    }

    /// The start of its hash, when another path has the same name: two
    /// "vscodium 1.143" in one list are told apart by it, as Nix's own
    /// paths are.
    pub fn twin_hash(&self, id: u32) -> Option<&str> {
        let twins = self.twins.get_or_init(|| {
            let mut seen: HashMap<&str, u32> = HashMap::with_capacity(self.len());
            for v in 0..self.len() as u32 {
                *seen.entry(self.display_name(v)).or_default() += 1;
            }
            (0..self.len() as u32)
                .map(|v| seen[self.display_name(v)] > 1)
                .collect()
        });
        twins
            .get(id as usize)
            .copied()
            .unwrap_or(false)
            .then(|| hash_start(self.base_name(id)))
            .filter(|h| !h.is_empty())
    }

    /// `twin_hash` as it follows a name: "  1a2b…".
    pub fn twin_tag(&self, id: u32) -> Option<String> {
        self.twin_hash(id).map(hash_tag)
    }

    /// For a panel's rows, the start of each one's hash where another of
    /// `ids` has its name (`shared_names`): a twin elsewhere in the store
    /// doesn't count, as nothing on the panel could be mistaken for it.
    pub fn twin_hashes_among(&self, ids: &[u32]) -> Vec<Option<&str>> {
        let names: Vec<&str> = ids.iter().map(|&p| self.display_name(p)).collect();
        ids.iter()
            .zip(shared_names(&names))
            .map(|(&p, twin)| {
                twin.then(|| hash_start(self.base_name(p)))
                    .filter(|h| !h.is_empty())
            })
            .collect()
    }

    /// Whether `display_name` isn't what Nix calls it.
    pub fn renamed(&self, id: u32) -> bool {
        self.labels.contains_key(&id)
    }

    /// Names a path anew, as `name_nixpkgs` does from what's in it.
    #[cfg(test)]
    pub(crate) fn rename(&mut self, id: u32, label: &str) {
        self.twins = Default::default();
        self.labels.insert(id, label.into());
    }

    pub fn came_from(&self, id: u32) -> &CameFrom {
        let i = self.came_from[id as usize];
        self.origins.get(i as usize).unwrap_or(&CameFrom::Copied)
    }

    /// An empty snapshot with room for `n` paths.
    fn with_capacity(n: usize) -> Snapshot {
        Snapshot {
            names: Vec::with_capacity(n),
            nar_size: Vec::with_capacity(n),
            registration_time: Vec::with_capacity(n),
            came_from: Vec::with_capacity(n),
            by_hash: HashMap::with_capacity(n),
            has_drv_outputs: true,
            ..Default::default()
        }
    }

    /// Adds a path by its base name, as the next id; returns that id.
    fn push_path(&mut self, base: &str, nar_size: u64, registered: i64, c: CameFrom) -> u32 {
        let id = self.names.len() as u32;
        if let Some(h) = hash_of(base) {
            self.by_hash.insert(h, id);
        }
        // Nix allows only a few kinds of character in a name, so this is
        // only for a database someone made (`--db`): its names are shown,
        // and an escape in one would reach the terminal.
        let plain = base.bytes().all(|b| (b' '..=b'~').contains(&b));
        match plain {
            true => self.names.push(base.into()),
            false => self.names.push(crate::roots::printable(base).into()),
        }
        self.nar_size.push(nar_size);
        self.registration_time.push(registered);
        self.push_came_from(c);
        id
    }

    fn push_came_from(&mut self, c: CameFrom) {
        // A few caches at most. Past 255 origins a path is "copied": index
        // 255 is never one of `origins`, so `came_from` gives the default.
        let i = match self.origins.iter().position(|o| *o == c) {
            Some(i) => i,
            None if self.origins.len() < u8::MAX as usize => {
                self.origins.push(c);
                self.origins.len() - 1
            }
            None => u8::MAX as usize,
        };
        self.came_from.push(i as u8);
    }

    /// Copies of nixpkgs go by "source" or "nixos-25.11…": says what they
    /// are. Looks in the folders themselves.
    pub fn name_nixpkgs(&mut self) {
        self.twins = Default::default();
        for id in 0..self.len() as u32 {
            let name = self.display_name(id);
            let channel = name.starts_with("nixos-") || name.starts_with("nixpkgs-");
            if name != "source" && name != "nixos" && !channel || self.is_derivation(id) {
                continue;
            }
            let dir = std::path::PathBuf::from(self.full_path(id));
            let mut roots = [dir.clone(), dir.join("nixos"), dir.join("nixpkgs")].into_iter();
            let is = |d: &std::path::PathBuf| d.join("pkgs/top-level/all-packages.nix").exists();
            let Some(root) = roots.find(is) else {
                continue;
            };
            let version = match name.split_once('-').filter(|_| channel) {
                Some((_, v)) => v.to_string(),
                None => read_small_file(&root.join("lib/.version"), 64)
                    .map(|v| v.trim().to_string())
                    .unwrap_or_default(),
            };
            let label = match version.is_empty() {
                true => "nixpkgs".to_string(),
                false => format!("nixpkgs-{version}"),
            };
            self.labels
                .insert(id, crate::roots::printable(&label).into());
        }
        self.name_sources();
    }

    /// Every other folder Nix calls "source" (a flake input, a folder a
    /// flake was read from): named by what's in it, as "nix-trek
    /// (source)". Looks only at its top: flake.nix's description, a
    /// project file's name, else its first few entries.
    fn name_sources(&mut self) {
        for id in 0..self.len() as u32 {
            if self.display_name(id) != "source" || self.is_derivation(id) {
                continue;
            }
            let dir = std::path::PathBuf::from(self.full_path(id));
            if let Some(what) = what_folder_is(&dir) {
                let label = format!("{what} (source)");
                self.labels
                    .insert(id, crate::roots::printable(&label).into());
            }
        }
    }

    pub fn full_path(&self, id: u32) -> String {
        format!("{STORE_DIR}/{}", self.base_name(id))
    }

    pub fn is_derivation(&self, id: u32) -> bool {
        is_derivation(self.base_name(id))
    }

    /// Finds the store path containing `path`, which may be a full path, a
    /// path inside a store path (`/nix/store/…-bash/bin/sh`) or a base name.
    pub fn lookup(&self, path: &str) -> Option<u32> {
        let hash = base_name_of(path).as_bytes().get(..32)?;
        self.by_hash.get(<&[u8; 32]>::try_from(hash).ok()?).copied()
    }

    pub fn total_bytes(&self) -> u64 {
        self.nar_size.iter().sum()
    }

    // --- database ---------------------------------------------------------

    pub fn from_database(db_path: &Path) -> Result<Snapshot, String> {
        Snapshot::read_db(db_path).map_err(|(why, _)| why)
    }

    /// `from_database`, with whether asking Nix instead could do better.
    fn read_db(db_path: &Path) -> Result<Snapshot, (String, bool)> {
        let conn = Snapshot::open_database(db_path).map_err(|why| (why, true))?;
        read_database(&conn).map_err(|e| (e.to_string(), e.nix_could_do_better()))
    }

    /// Nix's database, opened to read only, once it looks like one.
    fn open_database(db_path: &Path) -> Result<rusqlite::Connection, String> {
        use rusqlite::{Connection, OpenFlags};

        let db = db_path.display();
        if db_path.as_os_str().is_empty() {
            return Err("no database named: its path is empty".into());
        }
        match std::fs::metadata(db_path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Err(format!("{db} does not exist"));
            }
            // Not allowed to look, say.
            Err(e) => return Err(format!("{db}: {e}")),
            Ok(m) if m.is_dir() => {
                return Err(format!(
                    "{db} isn't a Nix database: it's a folder (give Nix's database file, db.sqlite in its folder)"
                ));
            }
            // A FIFO or a device: opening it to read can wait for ever.
            Ok(m) if !m.is_file() => {
                return Err(format!("{db} isn't a Nix database: it isn't a file"));
            }
            Ok(_) => {}
        }
        // Nix keeps the version of its database's layout beside it. Read as
        // a file anyone may have put there is: a FIFO isn't waited on.
        let schema_file = db_path.with_file_name("schema");
        match read_small_file(&schema_file, 64) {
            Ok(v) if v.trim() == KNOWN_SCHEMA => {}
            Ok(v) => return Err(format!("{db}: unknown Nix database schema {}", v.trim())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Err(format!(
                    "{db} isn't a Nix database: there's no file `schema` beside it \
                     (a copy needs the one from the folder it came from)"
                ));
            }
            Err(e) => return Err(format!("cannot read {}: {e}", schema_file.display())),
        }
        let uri = format!("file:{}?mode=ro", uri_escape(&db_path.to_string_lossy()));
        let conn = Connection::open_with_flags(
            &uri,
            OpenFlags::SQLITE_OPEN_READ_ONLY
                | OpenFlags::SQLITE_OPEN_URI
                | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .map_err(|e| format!("cannot open {}: {e}", db_path.display()))?;
        // Belt and braces: SQLite refuses every write on this connection.
        // Nix waits on its own lock, never on readers, so a short read is safe.
        conn.execute_batch("PRAGMA query_only = 1; PRAGMA busy_timeout = 2000;")
            .map_err(|e| format!("cannot configure database: {e}"))?;
        Ok(conn)
    }

    // --- nix command ------------------------------------------------------

    pub fn from_nix_command() -> Result<Snapshot, String> {
        let path_info = |format: &[&str]| -> Result<Vec<u8>, String> {
            let mut nix = Command::new("nix");
            nix.args([
                "--extra-experimental-features",
                "nix-command",
                "path-info",
                "--all",
                "--json",
            ])
            .args(format);
            let out =
                crate::children::output(&mut nix).map_err(|e| format!("cannot run nix: {e}"))?;
            if !out.status.success() {
                let err = String::from_utf8_lossy(&out.stderr);
                return Err(format!("nix path-info failed: {}", err.trim()));
            }
            Ok(out.stdout)
        };
        // Nix 2.35 warns that `--json` alone will be an error, and a Nix
        // before 2.33 knows no `--json-format`.
        let out = either(path_info, &[], &["--json-format", "1"])?;
        let raw = parse_path_info_json(&out)?;
        fits(raw.len(), raw.iter().map(|p| p.references.len()).sum())?;
        let mut s = Snapshot::from_raw(raw, &[]);
        s.source = Some(Source::NixCommand);
        s.has_drv_outputs = false;
        Ok(s)
    }

    /// Builds a snapshot from raw records. `drv_outputs` pairs are base names.
    pub fn from_raw(raw: Vec<RawPath>, drv_outputs: &[(String, String)]) -> Snapshot {
        let n = raw.len();
        let mut s = Snapshot::with_capacity(n);
        s.deriver = vec![NONE; n];
        for p in &raw {
            s.push_path(
                &p.name,
                p.nar_size.min(biggest_size(n)),
                p.registration_time,
                p.came_from.clone(),
            );
        }
        let mut edges = Vec::new();
        for (i, p) in raw.iter().enumerate() {
            for r in &p.references {
                if let Some(j) = s.lookup(r) {
                    edges.push((i as u32, j));
                }
            }
            if let Some(d) = p.deriver.as_deref().and_then(|d| s.lookup(d)) {
                s.deriver[i] = d;
            }
        }
        s.refs = Csr::from_edges(n, &edges);
        s.drv_outputs = drv_outputs
            .iter()
            .filter_map(|(d, o)| Some((s.lookup(d)?, s.lookup(o)?)))
            .collect();
        s
    }
}

/// The most a path of a store of `n` is taken to be: far past any real
/// one (256 TiB), and small enough that all of them add up without
/// overflowing, as sizes are added up everywhere. Past it, a size is
/// damage, not a measure.
fn biggest_size(n: usize) -> u64 {
    (u64::MAX / (n as u64).saturating_add(1)).min(1 << 48)
}

/// Why neither the database nor the nix command could be read. When both
/// found the same thing (a store somewhere else), it is said once.
fn both_failed(database: &str, nix_command: String) -> String {
    if database == nix_command {
        nix_command
    } else {
        format!("database: {database}; nix command: {nix_command}")
    }
}

/// `run` with `first`, or failing that with `then`; if both fail, the
/// first's error, as that's the way that works for most.
fn either<T>(
    run: impl Fn(&[&str]) -> Result<T, String>,
    first: &[&str],
    then: &[&str],
) -> Result<T, String> {
    run(first).or_else(|e| run(then).map_err(|_| e))
}

/// Percent-encodes a path for a SQLite `file:` URI (`#`, `?`, `%` and
/// spaces would otherwise be read as URI syntax).
fn uri_escape(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    for b in path.bytes() {
        if b.is_ascii_alphanumeric() || b"/-_.~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// The store path in a path someone pasted: `/nix/store/…-git-2.51.2/bin/git`
/// gives `…-git-2.51.2`. `None` for anything else.
pub fn pasted(text: &str) -> Option<&str> {
    let rest = text.trim().strip_prefix(STORE_DIR)?.strip_prefix('/')?;
    let base = rest.split('/').next()?;
    let hash = base.get(..32).filter(|_| base.len() > 33);
    hash.is_some_and(hash_like).then_some(base)
}

/// Whether `s` could be (part of) a store path's hash: Nix's own base 32,
/// which leaves out e, o, u and t.
pub fn hash_like(s: &str) -> bool {
    s.bytes()
        .all(|b| b"0123456789abcdfghijklmnpqrsvwxyz".contains(&b))
}

fn hash_of(base: &str) -> Option<[u8; 32]> {
    base.as_bytes().get(..32)?.try_into().ok()
}

/// Why a database couldn't be read.
#[derive(Debug)]
enum ReadError {
    Sql(rusqlite::Error),
    /// Its store isn't at /nix/store, which nix-trek doesn't read.
    Elsewhere(String),
    /// More paths or references than nix-trek can number (`fits`).
    TooBig(String),
}

impl ReadError {
    /// Whether asking Nix for the store instead could do better: not when
    /// it is too big to number, which Nix's answer would be too, read the
    /// slow way first.
    fn nix_could_do_better(&self) -> bool {
        !matches!(self, ReadError::TooBig(_))
    }
}

impl From<rusqlite::Error> for ReadError {
    fn from(e: rusqlite::Error) -> Self {
        ReadError::Sql(e)
    }
}

impl From<rusqlite::types::FromSqlError> for ReadError {
    fn from(e: rusqlite::types::FromSqlError) -> Self {
        ReadError::Sql(e.into())
    }
}

impl std::fmt::Display for ReadError {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            ReadError::Sql(e) => write!(f, "cannot read database: {e}"),
            ReadError::Elsewhere(path) => f.write_str(&elsewhere(folder_of(path))),
            ReadError::TooBig(said) => f.write_str(said),
        }
    }
}

/// Whether nix-trek can number a store of `paths` paths and `refs`
/// references: both are counted in 32 bits (`u32`, with `NONE` taken), so
/// past that the graph would wrap round and be wrong without a word. Real
/// stores have millions; this refuses the rest rather than guess.
pub fn fits(paths: usize, refs: usize) -> Result<(), String> {
    let most = NONE as usize - 1;
    match paths > most || refs > most {
        false => Ok(()),
        true => Err(format!(
            "this store has {} paths and {} references, more than nix-trek can count ({} of each)",
            crate::format::count(paths as u64),
            crate::format::count(refs as u64),
            crate::format::count(most as u64)
        )),
    }
}

/// Whether a store path is somewhere other than /nix/store, and so would be
/// taken for a path there with a made-up hash.
fn outside_the_store(path: &str) -> bool {
    path.starts_with('/')
        && !path
            .strip_prefix(STORE_DIR)
            .is_some_and(|r| r.starts_with('/'))
}

/// What to say of a store whose paths are in `dir`, not /nix/store.
fn elsewhere(dir: &str) -> String {
    let dir = crate::roots::printable(dir);
    format!("this store is at {dir}; nix-trek reads only a store at {STORE_DIR}")
}

/// The folder a store path is in.
fn folder_of(path: &str) -> &str {
    path.rsplit_once('/').map_or(path, |(dir, _)| dir)
}

/// Nix's ids of its paths, to ours. Nix counts them up from 1, and a list
/// by id is quickest; an id far past how many paths there are (a database
/// someone made, negative ids) is kept aside rather than making the list
/// that long.
struct Ids {
    dense: Vec<u32>,
    sparse: HashMap<i64, u32>,
    limit: usize,
}

impl Ids {
    fn new(paths: usize) -> Ids {
        Ids {
            dense: Vec::new(),
            sparse: HashMap::new(),
            // Ids that deleted paths had are never used again: room for
            // a store that has come and gone many times over.
            limit: paths.saturating_mul(64).saturating_add(1 << 20),
        }
    }

    fn insert(&mut self, id: i64, index: u32) {
        match usize::try_from(id) {
            Ok(i) if i < self.limit => {
                if i >= self.dense.len() {
                    self.dense.resize(i + 1, NONE);
                }
                self.dense[i] = index;
            }
            _ => {
                self.sparse.insert(id, index);
            }
        }
    }

    fn get(&self, id: i64) -> Option<u32> {
        let found = match usize::try_from(id) {
            Ok(i) if i < self.dense.len() => Some(self.dense[i]),
            _ => self.sparse.get(&id).copied(),
        };
        found.filter(|&i| i != NONE)
    }
}

fn read_database(conn: &rusqlite::Connection) -> Result<Snapshot, ReadError> {
    // One short transaction: a consistent view, released straight away so the
    // write-ahead log can be checkpointed.
    let tx = conn.unchecked_transaction()?;
    let count: i64 = tx.query_row("SELECT count(*) FROM ValidPaths", [], |r| r.get(0))?;
    let cap = count.max(0) as usize;
    fits(cap, 0).map_err(ReadError::TooBig)?;
    let mut s = Snapshot::with_capacity(cap);
    s.source = Some(Source::Database);
    // Derivers are resolved after every path is known: only their hashes
    // are kept meanwhile, not the full strings.
    let mut deriver_hash: Vec<Option<[u8; 32]>> = Vec::with_capacity(cap);
    let mut id_to_index = Ids::new(cap);
    {
        let mut stmt = tx.prepare(
            "SELECT id, path, narSize, registrationTime, deriver, ultimate, sigs, ca
                 FROM ValidPaths",
        )?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            let id: i64 = row.get(0)?;
            let path = row.get_ref(1)?.as_str()?;
            if outside_the_store(path) {
                return Err(ReadError::Elsewhere(path.to_string()));
            }
            let nar: Option<i64> = row.get(2)?;
            let reg: Option<i64> = row.get(3)?;
            let deriver = row.get_ref(4)?.as_str_or_null()?;
            let built = row.get::<_, Option<i64>>(5)?.unwrap_or(0) != 0;
            let signature = row.get_ref(6)?.as_str_or_null()?;
            let ca = row.get_ref(7)?.as_str_or_null()?;
            let came_from = CameFrom::new(built, signature, ca.is_some_and(|c| !c.is_empty()));
            let index = s.push_path(
                base_name_of(path),
                (nar.unwrap_or(0).max(0) as u64).min(biggest_size(cap)),
                reg.unwrap_or(0),
                came_from,
            );
            id_to_index.insert(id, index);
            deriver_hash.push(deriver.and_then(|d| hash_of(base_name_of(d))));
        }
    }
    s.deriver = deriver_hash
        .into_iter()
        .map(|h| h.and_then(|h| s.by_hash.get(&h).copied()).unwrap_or(NONE))
        .collect();
    let n = s.names.len();
    {
        let mut stmt = tx.prepare("SELECT referrer, reference FROM Refs")?;
        let mut rows = stmt.query([])?;
        let idx = |id: i64| id_to_index.get(id);
        let mut edges: Vec<(u32, u32)> = Vec::new();
        while let Some(row) = rows.next()? {
            if let (Some(a), Some(b)) = (idx(row.get(0)?), idx(row.get(1)?)) {
                edges.push((a, b));
            }
        }
        fits(n, edges.len()).map_err(ReadError::TooBig)?;
        s.refs = Csr::from_edges(n, &edges);
    }
    {
        let mut stmt = tx.prepare("SELECT drv, path FROM DerivationOutputs")?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            let drv: i64 = row.get(0)?;
            let out = row.get_ref(1)?.as_str()?;
            if let (Some(d), Some(o)) = (id_to_index.get(drv), s.lookup(out)) {
                s.drv_outputs.push((d, o));
            }
        }
    }
    tx.finish()?;
    Ok(s)
}

/// Parses `nix path-info --all --json` in all three shapes Nix has used:
///
/// 1. before 2.19: an array of objects with a `path` field;
/// 2. 2.19 and later: an object keyed by full store path;
/// 3. `--json-format 2` (2.33+): `{"info": {<base name>: {…}}, "storeDir": …}`,
///    with base names in `references` and `deriver`.
pub fn parse_path_info_json(bytes: &[u8]) -> Result<Vec<RawPath>, String> {
    use serde_json::Value;
    let v: Value =
        serde_json::from_slice(bytes).map_err(|e| format!("bad JSON from nix path-info: {e}"))?;
    // Format 2 says where the store is; the others give whole paths.
    let dir = v.get("storeDir").and_then(Value::as_str);
    if let Some(dir) = dir.filter(|d| *d != STORE_DIR) {
        return Err(elsewhere(dir));
    }
    let record = |name: &str, obj: &Value| -> Option<RawPath> {
        let obj = obj.as_object()?;
        // Text, or since format 3 an object.
        let first = obj.get("signatures").and_then(|s| s.get(0));
        let signature = first.and_then(|s| match s.get("keyName") {
            Some(k) => k.as_str().map(|k| format!("{k}:")),
            None => s.as_str().map(String::from),
        });
        Some(RawPath {
            came_from: CameFrom::new(
                obj.get("ultimate").and_then(Value::as_bool) == Some(true),
                signature.as_deref(),
                obj.get("ca").is_some_and(|c| !c.is_null()),
            ),
            name: base_name_of(name).to_string(),
            nar_size: obj.get("narSize").and_then(Value::as_u64).unwrap_or(0),
            registration_time: obj
                .get("registrationTime")
                .and_then(Value::as_i64)
                .unwrap_or(0),
            deriver: obj
                .get("deriver")
                .and_then(Value::as_str)
                .map(|d| base_name_of(d).to_string()),
            references: obj
                .get("references")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(Value::as_str)
                        .map(|r| base_name_of(r).to_string())
                        .collect()
                })
                .unwrap_or_default(),
        })
    };
    let mut out = Vec::new();
    match &v {
        Value::Array(items) => {
            for item in items {
                if let Some(path) = item.get("path").and_then(Value::as_str) {
                    if item.get("valid").and_then(Value::as_bool) == Some(false) {
                        continue;
                    }
                    if outside_the_store(path) {
                        return Err(elsewhere(folder_of(path)));
                    }
                    out.extend(record(path, item));
                }
            }
        }
        Value::Object(map) => {
            let entries = match map.get("info") {
                Some(Value::Object(info)) => info,
                _ => map,
            };
            for (path, info) in entries {
                if outside_the_store(path) {
                    return Err(elsewhere(folder_of(path)));
                }
                // Invalid paths come back as null.
                out.extend(record(path, info));
            }
        }
        _ => return Err("unexpected JSON shape from nix path-info".into()),
    }
    Ok(out)
}

impl Snapshot {
    /// What a path is, when its name doesn't say: a recipe, the recipes
    /// for every package (nixpkgs), a folder's files copied in.
    pub fn what_it_is(&self, p: u32) -> Option<&'static str> {
        if self.renamed(p) {
            Some(match self.display_name(p).starts_with("nixpkgs") {
                true => "the recipes for every package",
                false => SOURCE_MEANS,
            })
        } else if self.is_derivation(p) {
            Some("a recipe, not the program")
        } else {
            None
        }
    }

    /// Files put in the store as they were, not a build: a project's code,
    /// a download, a config. Their name rarely says what's in them, so
    /// what's inside is worth saying (`biggest_inside`).
    pub fn is_files(&self, p: u32) -> bool {
        let files =
            matches!(self.came_from(p), CameFrom::Files) || self.base_name(p).ends_with("-source");
        files && !self.is_derivation(p)
    }
}

/// What takes the room in a folder: each thing at its top with its size
/// (what its files hold, links not followed), biggest first, `n` of them.
/// Walks all of it: seconds for a big build folder, so not on the screen's
/// own thread.
pub fn biggest_inside(dir: &std::path::Path, n: usize) -> Vec<(String, u64)> {
    fn size(p: &std::path::Path) -> u64 {
        let Ok(m) = std::fs::symlink_metadata(p) else {
            return 0;
        };
        if !m.is_dir() {
            return m.len();
        }
        let Ok(all) = std::fs::read_dir(p) else {
            return 0;
        };
        all.flatten().map(|e| size(&e.path())).sum()
    }
    let Ok(all) = std::fs::read_dir(dir) else {
        return vec![];
    };
    let mut out: Vec<(String, u64)> = all
        .flatten()
        .map(|e| {
            let mut name = e.file_name().to_string_lossy().into_owned();
            if e.file_type().is_ok_and(|t| t.is_dir()) {
                name.push('/');
            }
            (crate::roots::printable(&name), size(&e.path()))
        })
        .collect();
    out.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    out.truncate(n);
    out
}

/// How much of a folder's flake.nix is read for its description.
const FLAKE_HEAD: usize = 4096;

/// What a folder is, from its top alone: its flake's description (up to a
/// colon, when that leaves a name), the name in its Cargo.toml,
/// package.json or pyproject.toml, else its first entries. `None`: not a
/// folder, or empty.
pub fn what_folder_is(dir: &std::path::Path) -> Option<String> {
    const SHORT: usize = 32;
    let short = |s: &str| {
        let s = s.trim();
        let s = match s.split_once(':') {
            Some((name, _)) if !name.trim().is_empty() && name.len() <= SHORT => name.trim(),
            _ => s,
        };
        (!s.is_empty()).then(|| crate::format::ellipsize(s, SHORT))
    };
    let read = |name: &str| read_small_file(&dir.join(name), 64 * 1024).ok();
    // `description = "…";` in flake.nix, which says it first. Only the
    // first few kilobytes are read as Nix: the file is anybody's, and
    // rnix takes seconds over some 64 KB (`a a a …`, `- - - …`) and runs
    // out of stack in others (thousands of `[`), which would end
    // nix-trek as it reads the store.
    if let Some(text) = read("flake.nix") {
        let mut head = text.len().min(FLAKE_HEAD);
        while !text.is_char_boundary(head) {
            head -= 1;
        }
        let parsed = crate::syntax::string_at(&text[..head], "description");
        if let Some(d) = parsed.as_deref().and_then(short) {
            return Some(d);
        }
    }
    // `name = "…"` in a [package] or [project] table, `"name": "…"` in
    // package.json.
    // The string alone, in either of TOML's quotes, without what follows
    // it (a comment).
    fn quoted(v: &str) -> Option<&str> {
        let q = v.chars().next().filter(|q| matches!(q, '"' | '\''))?;
        v[1..].split(q).next()
    }
    for file in ["Cargo.toml", "pyproject.toml"] {
        let Some(text) = read(file) else { continue };
        let mut table = "";
        for line in text.lines().map(str::trim) {
            if line.starts_with('[') {
                table = line;
            } else if (table == "[package]" || table == "[project]")
                && let Some(v) = line.strip_prefix("name").map(str::trim_start)
                && let Some(name) = v.strip_prefix('=').map(str::trim_start)
                && let Some(name) = quoted(name).and_then(short)
            {
                return Some(name);
            }
        }
    }
    if let Some(text) = read("package.json")
        && let Ok(v) = serde_json::from_str::<serde_json::Value>(&text)
        && let Some(name) = v["name"].as_str().and_then(short)
    {
        return Some(name);
    }
    let mut entries: Vec<String> = std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            match e.file_type().is_ok_and(|t| t.is_dir()) {
                true => format!("{name}/"),
                false => name,
            }
        })
        .filter(|n| !n.starts_with('.'))
        .collect();
    entries.sort();
    let more = entries.len() > 3;
    entries.truncate(3);
    (!entries.is_empty()).then(|| entries.join(", ") + if more { "…" } else { "" })
}

#[cfg(test)]
mod source_tests {
    use super::*;

    #[test]
    fn a_folder_is_named_by_what_is_in_it() {
        let Some(dir) = crate::fixture::owned_scratch("sources") else {
            return;
        };
        let at = |n: &str| dir.join(n);
        std::fs::create_dir_all(at("flake/target/debug")).unwrap();
        std::fs::write(
            at("flake/flake.nix"),
            r#"{ description = "nix-trek: see your store"; outputs = _: {}; }"#,
        )
        .unwrap();
        std::fs::write(at("flake/target/debug/big"), vec![0u8; 5000]).unwrap();
        std::fs::write(at("flake/Cargo.toml"), "x").unwrap();
        assert_eq!(what_folder_is(&at("flake")).as_deref(), Some("nix-trek"));
        let inside = biggest_inside(&at("flake"), 5);
        assert_eq!(inside[0], ("target/".to_string(), 5000));
        // A Rust project without a flake: its package's name.
        std::fs::create_dir_all(at("rust")).unwrap();
        std::fs::write(at("rust/Cargo.toml"), "[package]\nname = \"ripgrep\"\n").unwrap();
        assert_eq!(what_folder_is(&at("rust")).as_deref(), Some("ripgrep"));
        // Its name alone, whichever quotes, with a comment after it.
        std::fs::create_dir_all(at("python")).unwrap();
        let py = "[project]\nname = 'httpie' # the client\n";
        std::fs::write(at("python/pyproject.toml"), py).unwrap();
        assert_eq!(what_folder_is(&at("python")).as_deref(), Some("httpie"));
        // A name that's empty says nothing: what's in it does.
        std::fs::write(at("python/pyproject.toml"), "[project]\nname = \"\"\n").unwrap();
        assert_eq!(
            what_folder_is(&at("python")).as_deref(),
            Some("pyproject.toml")
        );
        // Else its first entries.
        std::fs::create_dir_all(at("plain/src")).unwrap();
        for f in ["a", "b", "c"] {
            std::fs::write(at(&format!("plain/{f}")), "").unwrap();
        }
        assert_eq!(what_folder_is(&at("plain")).as_deref(), Some("a, b, c…"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A flake.nix is anybody's: one made to take rnix seconds, or all its
    /// stack, is read no further than its start, on a thread with a small
    /// stack, at once. Its description, first, is still found.
    #[test]
    fn a_flake_nix_made_to_choke_a_reader_is_named_at_once() {
        let Some(dir) = crate::fixture::owned_scratch("choke") else {
            return;
        };
        let at = |n: &str| dir.join(n);
        std::fs::create_dir_all(at("f")).unwrap();
        for junk in ["[", "a ", "- ", "!", "a."] {
            let text = format!(
                "{{ description = \"tool: x\"; a = {}1; }}",
                junk.repeat(60_000 / junk.len())
            );
            std::fs::write(at("f/flake.nix"), text).unwrap();
            let f = at("f");
            let named = crate::fuzz::within(2, junk, || {
                let read = std::thread::Builder::new().stack_size(1 << 20);
                read.spawn(move || what_folder_is(&f))
                    .unwrap()
                    .join()
                    .unwrap()
            });
            assert_eq!(named.as_deref(), Some("tool"), "{junk:?}");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Up to `NONE - 1` paths and references fit; one more of either is
    /// refused with both counts, rather than wrapping round.
    #[test]
    fn a_store_too_big_to_number_is_refused() {
        let most = NONE as usize - 1;
        assert!(fits(most, most).is_ok());
        assert!(fits(0, 0).is_ok());
        let said = fits(most + 1, 7).unwrap_err();
        assert!(
            said.contains("4,294,967,295 paths and 7 references"),
            "{said}"
        );
        assert!(fits(3, most + 1).is_err());
        // Final: the slow way through Nix would only refuse it again.
        assert!(!ReadError::TooBig(said).nix_could_do_better());
        let other = ReadError::Sql(rusqlite::Error::QueryReturnedNoRows);
        assert!(other.nix_could_do_better());
    }

    /// "(source)" is said once under a list that has one.
    #[test]
    fn a_source_is_explained_once() {
        let n = source_note(["nix-trek (source)", "jq-1.7", "app (source)"]).unwrap();
        assert!(n.starts_with("(source): a folder Nix copied"), "{n}");
        assert_eq!(source_note(["jq-1.7", "source"]), None);
    }

    /// Files put in the store as they were, or a `-source`, are files; a
    /// build is not, nor is any derivation, whatever its name.
    #[test]
    fn only_files_put_in_as_they_were_are_files() {
        let raw = |c: char, n: &str, came_from: CameFrom| RawPath {
            came_from,
            name: format!("{}-{n}", c.to_string().repeat(32)),
            nar_size: 1,
            registration_time: 0,
            deriver: None,
            references: vec![],
        };
        let s = Snapshot::from_raw(
            vec![
                raw('a', "hello-2.12", CameFrom::Built),
                raw('b', "zlib-1.3", CameFrom::Cache("cache.nixos.org".into())),
                raw('c', "nixpkgs-source", CameFrom::Copied),
                raw('d', "my-config", CameFrom::Files),
                raw('e', "x-source.drv", CameFrom::Files),
            ],
            &[],
        );
        let files = |c: char| s.is_files(s.lookup(&c.to_string().repeat(32)).unwrap());
        assert_eq!(
            ['a', 'b', 'c', 'd', 'e'].map(files),
            [false, false, true, true, false]
        );
    }

    #[test]
    fn two_paths_of_one_name_say_their_hash() {
        let raw = |c: char, n: &str| RawPath {
            came_from: Default::default(),
            name: format!("{}-{n}", c.to_string().repeat(32)),
            nar_size: 1,
            registration_time: 0,
            deriver: None,
            references: vec![],
        };
        let mut s = Snapshot::from_raw(
            vec![
                raw('a', "vscodium-1.143"),
                raw('b', "vscodium-1.143"),
                raw('c', "zlib-1.3"),
            ],
            &[],
        );
        let [a, b, c] = ['a', 'b', 'c'].map(|c| s.lookup(&c.to_string().repeat(32)).unwrap());
        assert_eq!(s.twin_hash(a), Some("aaaa"));
        assert_eq!(s.twin_hash(b), Some("bbbb"));
        assert_eq!(s.twin_hash(c), None);
        let bash = format!("/nix/store/{}-bash", "a".repeat(32));
        assert_eq!(in_store(&format!("{bash}/bin/sh")), Some(&bash[11..]));
        assert_eq!(base_name_of(&bash[11..]), &bash[11..]);
        assert_eq!(
            base_name_of(&format!("{}/bin/sh", &bash[11..])),
            &bash[11..]
        );
        assert_eq!(in_store("/homes/me/bash"), None);
        assert_eq!(in_store("/nix/storefoo/x"), None);
        assert_eq!(s.twin_tag(a).as_deref(), Some("  aaaa…"));
        assert_eq!(twin_label("vscodium", s.twin_hash(a)), "vscodium  aaaa…");
        assert_eq!(twin_label("vscodium", s.twin_hash(c)), "vscodium");
        // In a panel, only another row of it makes a twin.
        assert_eq!(s.twin_hashes_among(&[a, c]), [None, None]);
        assert_eq!(
            s.twin_hashes_among(&[a, b, c]),
            [Some("aaaa"), Some("bbbb"), None]
        );
        assert_eq!(shared_names(&["x", "y", "x"]), [true, false, true]);
        // A new name settles it again.
        s.rename(b, "vscodium (yours)");
        assert_eq!(s.twin_hash(a), None);
    }

    #[test]
    fn a_small_file_is_read_and_nothing_that_could_hang() {
        let dir = std::env::temp_dir().join(format!("trek-small-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("version"), "25.11\n").unwrap();
        std::fs::write(dir.join("big"), "x".repeat(65)).unwrap();
        let fifo = std::ffi::CString::new(dir.join("fifo").to_str().unwrap()).unwrap();
        assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) }, 0);
        std::os::unix::fs::symlink(dir.join("fifo"), dir.join("to-fifo")).unwrap();
        std::os::unix::fs::symlink("/dev/zero", dir.join("to-zero")).unwrap();
        std::os::unix::fs::symlink(dir.join("version"), dir.join("to-version")).unwrap();
        let read = |f: &str| read_small_file(&dir.join(f), 64).ok();
        assert_eq!(read("version").as_deref(), Some("25.11\n"));
        assert_eq!(read("to-version").as_deref(), Some("25.11\n"));
        assert_eq!(read("big"), None);
        assert_eq!(read("to-fifo"), None);
        assert_eq!(read("to-zero"), None);
        assert_eq!(read("missing"), None);
        // A device is refused before it is opened: one this user may not
        // open gives the refusal, not the open's "permission denied". Found
        // by its mode alone, as opening one is what must not happen.
        // (Root may open any of them, so there it isn't tried.)
        let me = unsafe { libc::geteuid() };
        let shut_device = std::fs::read_dir("/dev")
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .find(|p| {
                use std::os::unix::fs::{FileTypeExt, MetadataExt};
                std::fs::symlink_metadata(p).is_ok_and(|m| {
                    m.file_type().is_char_device() && m.mode() & 0o044 == 0 && m.uid() != me
                })
            })
            .filter(|_| me != 0);
        if let Some(device) = shut_device {
            std::os::unix::fs::symlink(&device, dir.join("to-device")).unwrap();
            let err = read_small_file(&dir.join("to-device"), 64).unwrap_err();
            let shown = device.display();
            assert_eq!(err.kind(), std::io::ErrorKind::InvalidData, "{shown}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_database_that_isnt_one_is_named() {
        let dir = std::env::temp_dir().join(format!("trek-db-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let hosts = dir.join("hosts");
        std::fs::write(&hosts, "127.0.0.1 localhost\n").unwrap();
        let err = |p: &Path| Snapshot::from_database(p).err().unwrap();
        let name = |p: &Path| p.display().to_string();
        assert_eq!(
            err(&hosts),
            format!(
                "{} isn't a Nix database: there's no file `schema` beside it \
                 (a copy needs the one from the folder it came from)",
                name(&hosts)
            )
        );
        assert_eq!(
            err(&dir),
            format!(
                "{} isn't a Nix database: it's a folder (give Nix's database file, db.sqlite in its folder)",
                name(&dir)
            )
        );
        // One it may not look at isn't said not to be there.
        let shut = dir.join("shut");
        std::fs::create_dir_all(&shut).unwrap();
        std::fs::set_permissions(&shut, std::os::unix::fs::PermissionsExt::from_mode(0o000))
            .unwrap();
        let inside = shut.join("db.sqlite");
        if std::fs::metadata(&inside)
            .is_err_and(|e| e.kind() == std::io::ErrorKind::PermissionDenied)
        {
            assert!(
                err(&inside).ends_with("Permission denied (os error 13)"),
                "{}",
                err(&inside)
            );
        }
        std::fs::set_permissions(&shut, std::os::unix::fs::PermissionsExt::from_mode(0o755))
            .unwrap();
        assert_eq!(err(Path::new("")), "no database named: its path is empty");
        std::fs::write(dir.join("schema"), "7\n").unwrap();
        assert_eq!(
            err(&hosts),
            format!("{}: unknown Nix database schema 7", name(&hosts))
        );
        // Nor is one waited on that never says.
        std::fs::remove_file(dir.join("schema")).unwrap();
        let fifo = std::ffi::CString::new(dir.join("schema").to_str().unwrap()).unwrap();
        assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) }, 0);
        assert!(err(&hosts).starts_with("cannot read "), "{}", err(&hosts));
        // Nor the database itself, with a schema beside it that says 10.
        std::fs::remove_file(dir.join("schema")).unwrap();
        std::fs::write(dir.join("schema"), "10").unwrap();
        let db = dir.join("db.sqlite");
        let fifo = std::ffi::CString::new(db.to_str().unwrap()).unwrap();
        assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) }, 0);
        assert_eq!(
            err(&db),
            format!("{} isn't a Nix database: it isn't a file", name(&db))
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn path_info_is_asked_again_in_the_form_a_newer_nix_wants() {
        let new_nix = |args: &[&str]| match args {
            ["--json-format", "1"] => Ok("format 1"),
            _ => Err("'--json' without '--json-format' is no longer allowed".to_string()),
        };
        assert_eq!(
            either(new_nix, &[], &["--json-format", "1"]),
            Ok("format 1")
        );
        let old_nix = |args: &[&str]| match args {
            [] => Ok("plain"),
            _ => Err("unrecognised flag '--json-format'".to_string()),
        };
        assert_eq!(either(old_nix, &[], &["--json-format", "1"]), Ok("plain"));
        let broken = |args: &[&str]| Err::<(), _>(format!("{} failed", args.len()));
        assert_eq!(
            either(broken, &[], &["--json-format", "1"]),
            Err("0 failed".into())
        );
    }

    #[test]
    fn the_same_reason_from_both_sources_is_said_once() {
        let said = elsewhere("/homes/u/alt/store");
        assert_eq!(both_failed(&said, said.clone()), said);
        assert_eq!(
            both_failed(
                "cannot read database: locked",
                "cannot run nix: gone".into()
            ),
            "database: cannot read database: locked; nix command: cannot run nix: gone"
        );
    }

    #[test]
    fn a_store_somewhere_else_is_refused_not_misread() {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch(&format!(
            "CREATE TABLE ValidPaths (id integer primary key, path text, hash text,
               registrationTime integer, deriver text, narSize integer, ultimate integer,
               sigs text, ca text);
             INSERT INTO ValidPaths VALUES
               (1, '/homes/u/alt/store/{}-f1', '', 0, NULL, 1, 0, '', '');",
            "a".repeat(32)
        ))
        .unwrap();
        let said = "this store is at /homes/u/alt/store; nix-trek reads only a store at /nix/store";
        assert_eq!(read_database(&conn).err().unwrap().to_string(), said);
        let f1 = format!("/homes/u/alt/store/{}-f1", "a".repeat(32));
        let format1 = format!(r#"{{"{f1}": {{"narSize": 1}}}}"#);
        assert_eq!(
            parse_path_info_json(format1.as_bytes()).err().unwrap(),
            said
        );
        let old = format!(r#"[{{"path": "{f1}", "narSize": 1}}]"#);
        assert_eq!(parse_path_info_json(old.as_bytes()).err().unwrap(), said);
        let format2 = r#"{"version": 2, "storeDir": "/homes/u/alt/store", "info": {}}"#;
        assert_eq!(
            parse_path_info_json(format2.as_bytes()).err().unwrap(),
            said
        );
        let here = r#"{"version": 2, "storeDir": "/nix/store", "info": {}}"#;
        assert!(parse_path_info_json(here.as_bytes()).unwrap().is_empty());
        // Nor is /nix/storefront the store.
        assert!(outside_the_store("/nix/storefront/x") && !outside_the_store("/nix/store/x"));
    }

    /// A database with Nix's own schema, as far as we read it.
    #[test]
    fn reads_nixs_database() {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        let p = |c: char, n: &str| format!("/nix/store/{}-{n}", c.to_string().repeat(32));
        conn.execute_batch(&format!(
            "CREATE TABLE ValidPaths (id integer primary key autoincrement not null,
               path text unique not null, hash text not null, registrationTime integer not null,
               deriver text, narSize integer, ultimate integer, sigs text, ca text);
             CREATE TABLE Refs (referrer integer not null, reference integer not null,
               primary key (referrer, reference));
             CREATE TABLE DerivationOutputs (drv integer not null, id text not null,
               path text not null, primary key (drv, id));
             INSERT INTO ValidPaths VALUES
               (3, '{hello}', '', 1700000000, '{drv}', 100, 1, '', 'fixed:x'),
               (7, '{glibc}', '', 0, NULL, 2000, NULL, 'cache.nixos.org-1:ab== me-1:cd==', NULL),
               (9, '{drv}', '', 0, '/nix/store/{gone}-x.drv', NULL, 0, '', '');
             INSERT INTO Refs VALUES (3, 3), (3, 7), (9, 7), (3, 1000);
             INSERT INTO DerivationOutputs VALUES (9, 'out', '{hello}'), (9, 'doc', '{missing}');",
            hello = p('a', "hello-2.12"),
            glibc = p('b', "glibc-2.40"),
            drv = p('c', "hello-2.12.drv"),
            missing = p('d', "hello-2.12-doc"),
            gone = "e".repeat(32),
        ))
        .unwrap();
        let s = read_database(&conn).unwrap();
        assert_eq!(s.len(), 3);
        let id = |n: &str| (0..3).find(|&i| s.display_name(i) == n).unwrap();
        let (hello, glibc, drv) = (id("hello-2.12"), id("glibc-2.40"), id("hello-2.12.drv"));
        assert_eq!(s.nar_size[glibc as usize], 2000);
        // No size recorded, and a deriver that isn't here.
        assert_eq!(s.nar_size[drv as usize], 0);
        assert_eq!(s.deriver[drv as usize], NONE);
        assert_eq!(s.deriver[hello as usize], drv);
        // Neither itself, nor a path that isn't valid.
        assert_eq!(s.refs.succ(hello), [glibc]);
        assert_eq!(s.drv_outputs, [(drv, hello)]);
        assert_eq!(s.registration_time[hello as usize], 1_700_000_000);
        assert_eq!(*s.came_from(hello), CameFrom::Built);
        assert_eq!(
            *s.came_from(glibc),
            CameFrom::Cache("cache.nixos.org".into())
        );
        assert_eq!(*s.came_from(drv), CameFrom::Copied);
    }

    const A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa-hello-2.12.3";
    const B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb-glibc-2.40";
    const C: &str = "cccccccccccccccccccccccccccccccc-zlib-1.3";
    const D: &str = "dddddddddddddddddddddddddddddddd-hello-2.12.3.drv";

    fn check(parsed: Vec<RawPath>) {
        let s = Snapshot::from_raw(parsed, &[]);
        assert_eq!(s.len(), 2);
        let a = s.lookup(A).unwrap();
        let b = s.lookup(B).unwrap();
        assert_eq!(s.refs.succ(a), &[b]);
        assert_eq!(s.nar_size[a as usize], 100);
        assert_eq!(s.display_name(a), "hello-2.12.3");
    }

    #[test]
    fn parses_array_shape() {
        let json = format!(
            r#"[{{"path":"/nix/store/{A}","narSize":100,"references":["/nix/store/{B}","/nix/store/{A}"]}},
                {{"path":"/nix/store/{B}","narSize":5,"references":[]}},
                {{"path":"/nix/store/x","valid":false}}]"#
        );
        check(parse_path_info_json(json.as_bytes()).unwrap());
    }

    #[test]
    fn parses_object_shape() {
        let json = format!(
            r#"{{"/nix/store/{A}":{{"narSize":100,"references":["/nix/store/{B}"],"deriver":"/nix/store/{D}"}},
                "/nix/store/{B}":{{"narSize":5,"references":[]}},
                "/nix/store/zzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzz-gone":null}}"#
        );
        let parsed = parse_path_info_json(json.as_bytes()).unwrap();
        assert_eq!(
            parsed
                .iter()
                .find(|p| p.name == A)
                .unwrap()
                .deriver
                .as_deref(),
            Some(D)
        );
        check(parsed);
    }

    #[test]
    fn parses_format_2_shape() {
        let json = format!(
            r#"{{"info":{{"{A}":{{"narSize":100,"references":["{B}"],"version":2}},
                          "{B}":{{"narSize":5,"references":[]}}}},"storeDir":"/nix/store","version":2}}"#
        );
        check(parse_path_info_json(json.as_bytes()).unwrap());
    }

    #[test]
    fn what_nix_wrote_says_where_a_path_came_from() {
        let new = CameFrom::new;
        let cache = |s: &str| CameFrom::Cache(s.into());
        assert_eq!(
            new(false, Some("a-b.cachix.org-1:x"), false),
            cache("a-b.cachix.org")
        );
        assert_eq!(new(false, Some("mine:x"), true), cache("mine"));
        // Signed with your own key, perhaps, but built here.
        assert_eq!(new(true, Some("mine:x"), true), CameFrom::Built);
        assert_eq!(new(false, Some(""), true), CameFrom::Files);
        assert_eq!(new(false, None, false), CameFrom::Copied);
        // As the nix command says it, old and new.
        for sig in [r#""k-1:x""#, r#"{"keyName":"k-1","sig":"x"}"#] {
            let json = format!(
                r#"{{"/nix/store/{A}":{{"signatures":[{sig}],"ca":null}},
                    "/nix/store/{B}":{{"ultimate":true,"signatures":[]}}}}"#
            );
            let s = Snapshot::from_raw(parse_path_info_json(json.as_bytes()).unwrap(), &[]);
            assert_eq!(*s.came_from(s.lookup(A).unwrap()), cache("k"));
            assert_eq!(*s.came_from(s.lookup(B).unwrap()), CameFrom::Built);
        }
    }

    #[test]
    fn past_255_caches_a_path_is_not_credited_to_the_last_one() {
        let raw: Vec<RawPath> = (0..300)
            .map(|i| RawPath {
                came_from: CameFrom::Cache(format!("cache-{i}")),
                name: format!("{i:0>32}-p{i}"),
                nar_size: 1,
                registration_time: 0,
                deriver: None,
                references: vec![],
            })
            .collect();
        let s = Snapshot::from_raw(raw, &[]);
        assert_eq!(*s.came_from(254), CameFrom::Cache("cache-254".into()));
        assert_eq!(*s.came_from(255), CameFrom::Copied);
        assert_eq!(*s.came_from(299), CameFrom::Copied);
    }

    #[test]
    fn uri_escaping() {
        assert_eq!(
            uri_escape("/nix/var/nix/db/db.sqlite"),
            "/nix/var/nix/db/db.sqlite"
        );
        assert_eq!(uri_escape("/tmp/db#x/a?b%c d"), "/tmp/db%23x/a%3Fb%25c%20d");
    }

    #[test]
    fn lookup_accepts_subpaths() {
        let s = Snapshot::from_raw(
            vec![RawPath {
                came_from: Default::default(),
                name: A.into(),
                nar_size: 1,
                registration_time: 0,
                deriver: None,
                references: vec![],
            }],
            &[],
        );
        assert_eq!(s.lookup(&format!("/nix/store/{A}/bin/hello")), Some(0));
        assert_eq!(s.lookup("/nix/store/short"), None);
    }

    /// Names cut every way, as anything that takes a path from outside
    /// does: none of it panics, however short or odd the name.
    #[test]
    fn fuzzed_names_are_cut_safely() {
        let mut rng = crate::fuzz::Rng::new(11);
        let pieces = [
            "/nix/store/",
            A,
            "/",
            "-",
            ".drv",
            "-source",
            "cache.nixos.org-1:",
        ];
        for _ in 0..50_000 {
            let s = rng.text(&pieces, 8);
            let base = base_name_of(&s);
            let _ = (in_store(&s), name_of(base), hash_start(base), pasted(&s));
            let _ = (
                hash_like(&s),
                signer(&s),
                is_derivation(&s),
                outside_the_store(&s),
            );
            let _ = (folder_of(&s), uri_escape(&s));
        }
    }

    /// Sizes no path has (one of them is the most a u64 can be) are taken
    /// as damage: what they add up to doesn't overflow.
    #[test]
    fn sizes_past_any_real_one_add_up() {
        let json = format!(
            r#"{{"/nix/store/{A}": {{"narSize": 18446744073709551615}},
                "/nix/store/{B}": {{"narSize": 18446744073709551615}}}}"#
        );
        let s = Snapshot::from_raw(parse_path_info_json(json.as_bytes()).unwrap(), &[]);
        assert_eq!(s.total_bytes(), 2 << 48);
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch(&format!(
            "CREATE TABLE ValidPaths (id, path, hash, registrationTime, deriver,
               narSize, ultimate, sigs, ca);
             CREATE TABLE Refs (referrer, reference);
             CREATE TABLE DerivationOutputs (drv, id, path);
             INSERT INTO ValidPaths VALUES
               (1, '/nix/store/{A}', '', 0, NULL, 9223372036854775807, 0, NULL, NULL),
               (2, '/nix/store/{B}', '', 0, NULL, 9223372036854775807, 0, NULL, NULL),
               (3, '/nix/store/{C}', '', 0, NULL, 9223372036854775807, 0, NULL, NULL);"
        ))
        .unwrap();
        assert_eq!(read_database(&conn).unwrap().total_bytes(), 3 << 48);
        // A store too big for even that: what's left for each.
        assert_eq!(biggest_size(1 << 20), u64::MAX / ((1 << 20) + 1));
    }

    /// `nix path-info --json`, made up and damaged: an error or paths,
    /// never a panic, and the paths make a snapshot.
    #[test]
    fn fuzzed_path_info_json_reads_safely() {
        let good = format!(
            r#"{{"/nix/store/{A}": {{"narSize": 10, "registrationTime": 5, "references": ["/nix/store/{B}"], "deriver": "/nix/store/{A}.drv", "signatures": ["c-1:x"], "ultimate": true, "ca": null}}, "/nix/store/{B}": {{"narSize": 18446744073709551615, "references": []}}}}"#
        );
        let good2 = format!(
            r#"{{"version": 2, "storeDir": "/nix/store", "info": {{"{A}": {{"narSize": 3, "references": ["{B}"], "signatures": [{{"keyName": "k-1"}}]}}}}}}"#
        );
        let old = format!(r#"[{{"path": "/nix/store/{A}", "valid": true, "narSize": -4}}]"#);
        let pieces = [
            "{",
            "}",
            "[",
            "]",
            ":",
            ",",
            "\"",
            "null",
            "true",
            "\"narSize\"",
            "\"references\"",
        ];
        let mut rng = crate::fuzz::Rng::new(12);
        for _ in 0..20_000 {
            let text = match rng.below(4) {
                0 => rng.mutate(&good, &pieces),
                1 => rng.mutate(&good2, &pieces),
                2 => rng.mutate(&old, &pieces),
                _ => rng.text(&pieces, 30),
            };
            if let Ok(raw) = parse_path_info_json(text.as_bytes()) {
                let s = Snapshot::from_raw(raw, &[]);
                let _ = s.total_bytes();
                for v in 0..s.len() as u32 {
                    let said = [s.full_path(v), s.twin_tag(v).unwrap_or_default()];
                    let said = [&said[..], &[s.came_from(v).describe().to_string()]].concat();
                    assert!(
                        said.iter().all(|t| crate::fuzz::safe_to_print(t)),
                        "{said:?}"
                    );
                }
            }
        }
    }

    /// Ids Nix would never give (negative, or a trillion for two paths)
    /// are still ids: the paths and what refers to what are read, and
    /// no list a trillion long is made for them.
    #[test]
    fn ids_far_apart_are_read() {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch(&format!(
            "CREATE TABLE ValidPaths (id, path, hash, registrationTime, deriver,
               narSize, ultimate, sigs, ca);
             CREATE TABLE Refs (referrer, reference);
             CREATE TABLE DerivationOutputs (drv, id, path);
             INSERT INTO ValidPaths VALUES
               (-1, '/nix/store/{A}', '', 0, NULL, 1, 0, NULL, NULL),
               (1000000000000, '/nix/store/{B}', '', 0, NULL, 2, 0, NULL, NULL);
             INSERT INTO Refs VALUES (-1, 1000000000000);"
        ))
        .unwrap();
        let s = read_database(&conn).unwrap();
        assert_eq!(s.len(), 2);
        assert_eq!(s.refs.succ(0), [1]);
    }

    /// A database with odd rows, as `--db` may be given: ids anywhere,
    /// NULLs, numbers at their limits, paths that aren't. An error or a
    /// snapshot, never a panic, nor memory for ids that aren't there.
    #[test]
    fn fuzzed_databases_read_safely() {
        let mut rng = crate::fuzz::Rng::new(13);
        let ids = [
            "1",
            "2",
            "3",
            "0",
            "-1",
            "-9223372036854775808",
            "9223372036854775807",
            "4294967296",
            "1000000000000",
            "NULL",
            "'x'",
            "2.5",
        ];
        let paths = [
            format!("'/nix/store/{A}'"),
            format!("'/nix/store/{B}'"),
            "'/nix/store/'".into(),
            "'/nix/store/x'".into(),
            "'relative'".into(),
            "''".into(),
            "NULL".into(),
            "X'FF00'".into(),
            "7".into(),
            format!("'/nix/store/{A}/bin/x'"),
            format!("'{A}.drv'"),
        ];
        let numbers = [
            "NULL",
            "0",
            "-1",
            "9223372036854775807",
            "-9223372036854775808",
            "'z'",
            "1.5",
            "1",
        ];
        let sizes = ["NULL", "0", "-1", "'z'", "1.5", "1", "9223372036854775807"];
        for _ in 0..300 {
            let conn = rusqlite::Connection::open_in_memory().unwrap();
            conn.execute_batch(
                "CREATE TABLE ValidPaths (id, path, hash, registrationTime, deriver,
                   narSize, ultimate, sigs, ca);
                 CREATE TABLE Refs (referrer, reference);
                 CREATE TABLE DerivationOutputs (drv, id, path);",
            )
            .unwrap();
            let mut sql = String::new();
            for _ in 0..rng.below(8) {
                sql += &format!(
                    "INSERT INTO ValidPaths VALUES ({}, {}, '', {}, {}, {}, {}, {}, {});\n",
                    rng.pick(&ids),
                    rng.pick(&paths),
                    rng.pick(&numbers),
                    rng.pick(&paths),
                    rng.pick(&sizes),
                    rng.pick(&numbers),
                    rng.pick(&["NULL", "''", "'k-1:x'", "':'", "'-1:'", "3"]),
                    rng.pick(&["NULL", "''", "'fixed:x'", "4"]),
                );
            }
            for _ in 0..rng.below(8) {
                sql += &format!(
                    "INSERT INTO Refs VALUES ({}, {});\n",
                    rng.pick(&ids),
                    rng.pick(&ids)
                );
            }
            for _ in 0..rng.below(4) {
                sql += &format!(
                    "INSERT INTO DerivationOutputs VALUES ({}, 'out', {});\n",
                    rng.pick(&ids),
                    rng.pick(&paths)
                );
            }
            conn.execute_batch(&sql).unwrap();
            if let Ok(s) = read_database(&conn) {
                let _ = s.total_bytes();
                for v in 0..s.len() as u32 {
                    let said = [s.full_path(v), s.twin_tag(v).unwrap_or_default()];
                    let said = [&said[..], &[s.came_from(v).describe().to_string()]].concat();
                    assert!(
                        said.iter().all(|t| crate::fuzz::safe_to_print(t)),
                        "{said:?}"
                    );
                    let _ = s.refs.succ(v);
                }
            }
        }
    }
}
