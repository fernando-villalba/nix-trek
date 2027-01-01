//! Settings: one table defines every setting, and its flag, environment
//! variable and config-file key all come from it.
//!
//! Precedence: flag > `NIX_TREK_*` variable > config file > default.
//! The config file is optional and never created by nix-trek.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

pub struct Setting {
    /// Config-file key. The variable is `NIX_TREK_<KEY>`, the flag `--<key>`.
    pub key: &'static str,
    pub default: &'static str,
    /// Allowed values; empty means free text.
    pub values: &'static [&'static str],
    pub help: &'static str,
}

pub const SETTINGS: &[Setting] = &[
    Setting {
        key: "color",
        default: "auto",
        values: &["auto", "always", "never"],
        help: "Colour output. `auto` follows the terminal and NO_COLOR.",
    },
    Setting {
        key: "source",
        default: "auto",
        values: &["auto", "database", "nix"],
        help: "Where to read the store graph: Nix's database (fast, read-only), the `nix` command, or auto (database, falling back to nix).",
    },
    Setting {
        key: "db",
        default: "/nix/var/nix/db/db.sqlite",
        values: &[],
        help: "Path to Nix's database.",
    },
    Setting {
        key: "flake",
        default: "",
        values: &[],
        help: "Your NixOS config's flake, as `folder` or `folder#name`. Empty: what `nixos-rebuild` uses, in /etc/nixos.",
    },
    Setting {
        key: "theme",
        default: "auto",
        values: &[],
        help: "The colours: auto (github-dark or github-light, as the terminal's background is); for dark, github-dark, classic, colorblind, catppuccin-mocha, tokyo-night, dracula, gruvbox-dark or kanagawa; for light, github-light, classic-light, catppuccin-latte or gruvbox-light; terminal (the terminal's own colours and background); or one of yours in themes/ beside the config file. No colour at all is color = never.",
    },
    Setting {
        key: "pager",
        default: "auto",
        values: &["auto", "never"],
        help: "A text answer taller than the terminal goes through $PAGER, else less; `never` prints it whole.",
    },
];

pub fn env_name(key: &str) -> String {
    format!("NIX_TREK_{}", key.to_ascii_uppercase().replace('-', "_"))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    Flag,
    Environment,
    File,
    Default,
}

impl Origin {
    pub fn label(self) -> &'static str {
        match self {
            Origin::Flag => "flag",
            Origin::Environment => "environment",
            Origin::File => "config file",
            Origin::Default => "default",
        }
    }
}

#[derive(Debug, Clone)]
pub struct Value {
    pub value: String,
    pub origin: Origin,
}

pub struct Settings {
    values: HashMap<&'static str, Value>,
    pub file: Option<PathBuf>,
}

/// The two ways to say where a NixOS config is, with an example.
pub const NAME_CONFIG: [&str; 2] = [
    "nix-trek --flake ~/nixos",
    "flake = \"~/nixos\" in ~/.config/nix-trek/config.toml",
];

pub fn config_file() -> Option<PathBuf> {
    let base = trek_core::dirs::xdg("XDG_CONFIG_HOME", ".config")?;
    Some(base.join("nix-trek").join("config.toml"))
}

/// Where your own themes are: `themes/` beside the config file, a file a
/// theme (`mine.toml` is `--theme mine`).
pub fn themes_dir() -> Option<PathBuf> {
    Some(config_file()?.parent()?.join("themes"))
}

/// A value from the config file, and the line it's on, to name it by
/// when it's wrong.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileValue {
    pub value: String,
    pub line: usize,
}

/// Parses the small subset of TOML we need: `key = value` lines, the value
/// in double quotes, single quotes or none, and `#` comments. Each key is a
/// setting, given once (as TOML has it): the first wrong line is named.
pub fn parse_file(text: &str) -> Result<HashMap<String, FileValue>, String> {
    let mut out = HashMap::new();
    for (n, line) in text.lines().enumerate() {
        let at = |e: String| format!("line {}: {e}", n + 1);
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((k, v)) = line.split_once('=') else {
            return Err(at("expected `key = value`".into()));
        };
        let key = k.trim();
        if !SETTINGS.iter().any(|s| s.key == key) {
            let known: Vec<&str> = SETTINGS.iter().map(|s| s.key).collect();
            let e = format!("unknown setting `{key}` (known: {})", known.join(", "));
            return Err(at(e));
        }
        let value = parse_value(v.trim()).map_err(at)?;
        let line = n + 1;
        if out
            .insert(key.to_string(), FileValue { value, line })
            .is_some()
        {
            return Err(at(format!("`{key}` is set twice")));
        }
    }
    Ok(out)
}

/// One value. A quoted one ends at the same quote it starts with, and only
/// a comment may follow it. Without quotes, `#` starts a comment only after
/// a space, so `folder#name` stays whole.
pub(crate) fn parse_value(v: &str) -> Result<String, String> {
    if let Some(quote) = v.chars().next().filter(|c| *c == '"' || *c == '\'') {
        let rest = &v[1..];
        let Some(end) = rest.find(quote) else {
            return Err("missing closing quote".into());
        };
        let after = rest[end + 1..].trim_start();
        if !after.is_empty() && !after.starts_with('#') {
            return Err(format!("unexpected `{after}` after the closing quote"));
        }
        return Ok(rest[..end].to_string());
    }
    let end = v
        .char_indices()
        .find(|&(i, c)| c == '#' && (i == 0 || v[..i].ends_with(char::is_whitespace)))
        .map_or(v.len(), |(i, _)| i);
    Ok(v[..end].trim().to_string())
}

/// A setting's environment variable, unless it's unset or empty. One
/// that isn't text is refused, not passed over for the file or default.
fn from_env(key: &str) -> Result<Option<String>, String> {
    let name = env_name(key);
    match std::env::var(&name) {
        Ok(v) => Ok(Some(v).filter(|v| !v.is_empty())),
        Err(std::env::VarError::NotPresent) => Ok(None),
        Err(std::env::VarError::NotUnicode(_)) => Err(format!("{name} isn't UTF-8 text")),
    }
}

/// A line of the config file, as an error names it.
fn where_in(file: &Path, line: usize) -> String {
    format!("{}, line {line}", file.display())
}

impl Settings {
    /// Resolves every setting. `flags` holds values given on the command line.
    pub fn resolve(flags: &HashMap<&'static str, String>) -> Result<Settings, String> {
        let file = config_file().filter(|p| p.exists());
        let from_file = match &file {
            Some(p) => {
                let text =
                    std::fs::read_to_string(p).map_err(|e| format!("{}: {e}", p.display()))?;
                parse_file(&text).map_err(|e| format!("{}: {e}", p.display()))?
            }
            None => HashMap::new(),
        };
        Settings::from_sources(flags, from_env, file, &from_file)
    }

    /// `resolve`, from each source given: a wrong value is named by where
    /// it came from, a file's by the file and line.
    fn from_sources(
        flags: &HashMap<&'static str, String>,
        env: impl Fn(&str) -> Result<Option<String>, String>,
        file: Option<PathBuf>,
        from_file: &HashMap<String, FileValue>,
    ) -> Result<Settings, String> {
        let mut values = HashMap::new();
        for s in SETTINGS {
            let v = if let Some(v) = flags.get(s.key) {
                Value {
                    value: v.clone(),
                    origin: Origin::Flag,
                }
            } else if let Some(v) = env(s.key)? {
                Value {
                    value: v,
                    origin: Origin::Environment,
                }
            } else if let Some(v) = from_file.get(s.key) {
                Value {
                    value: v.value.clone(),
                    origin: Origin::File,
                }
            } else {
                Value {
                    value: s.default.to_string(),
                    origin: Origin::Default,
                }
            };
            if !s.values.is_empty() && !s.values.contains(&v.value.as_str()) {
                let from = match (v.origin, &file, from_file.get(s.key)) {
                    (Origin::File, Some(p), Some(f)) => where_in(p, f.line),
                    _ => v.origin.label().to_string(),
                };
                return Err(format!(
                    "{} = `{}` (from {from}): expected one of {}",
                    s.key,
                    v.value,
                    s.values.join(", ")
                ));
            }
            values.insert(s.key, v);
        }
        Ok(Settings { values, file })
    }

    /// Every setting at its default, for tests: no flags, environment or
    /// file.
    #[cfg(test)]
    pub fn defaults() -> Settings {
        let values = SETTINGS
            .iter()
            .map(|s| {
                let value = Value {
                    value: s.default.to_string(),
                    origin: Origin::Default,
                };
                (s.key, value)
            })
            .collect();
        Settings { values, file: None }
    }

    pub fn get(&self, key: &str) -> &str {
        &self.values[key].value
    }

    pub fn entry(&self, key: &str) -> &Value {
        &self.values[key]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_simple_toml() {
        let f = parse_file("# comment\ncolor = \"never\"\nsource=database # trailing\n\n").unwrap();
        assert_eq!(f["color"].value, "never");
        assert_eq!(f["source"].value, "database");
        assert!(parse_file("nonsense").is_err());
        let q = parse_file("db = \"/tmp/a #b\" # comment").unwrap();
        assert_eq!(q["db"].value, "/tmp/a #b");
    }

    #[test]
    fn a_hash_without_a_space_before_it_is_text() {
        let f = parse_file("flake = /etc/nixos#myhost\ndb = /tmp/x # note").unwrap();
        assert_eq!(f["flake"].value, "/etc/nixos#myhost");
        assert_eq!(f["db"].value, "/tmp/x");
        assert_eq!(parse_file("flake = #x").unwrap()["flake"].value, "");
    }

    #[test]
    fn single_quotes_work_and_text_after_a_quote_is_refused() {
        let f = parse_file("color = 'never'\nflake = '/etc/nixos#h' # c").unwrap();
        assert_eq!(f["color"].value, "never");
        assert_eq!(f["flake"].value, "/etc/nixos#h");
        assert_eq!(parse_file("db = \"it's\"").unwrap()["db"].value, "it's");
        let e = parse_file("\ncolor = \"never\" junk").unwrap_err();
        assert_eq!(e, "line 2: unexpected `junk` after the closing quote");
        assert!(parse_file("color = 'never").is_err());
    }

    #[test]
    fn the_first_unknown_or_repeated_key_is_named_by_its_line() {
        // Two unknown keys: always the first, whatever a map's order.
        let e = parse_file("color = never\ncolour = never\nsauce = nix\n").unwrap_err();
        assert_eq!(
            e,
            "line 2: unknown setting `colour` (known: color, source, db, flake, theme, pager)"
        );
        let e = parse_file("flake = /a\n# later\nflake = /b\n").unwrap_err();
        assert_eq!(e, "line 3: `flake` is set twice");
    }

    #[test]
    fn env_names_are_mechanical() {
        assert_eq!(env_name("color"), "NIX_TREK_COLOR");
        assert_eq!(env_name("update-check"), "NIX_TREK_UPDATE_CHECK");
    }

    #[test]
    fn flags_win() {
        let mut flags = HashMap::new();
        flags.insert("color", "never".to_string());
        let s = Settings::resolve(&flags).unwrap();
        assert_eq!(s.get("color"), "never");
        assert_eq!(s.entry("color").origin, Origin::Flag);
    }

    #[test]
    fn bad_values_are_rejected() {
        let mut flags = HashMap::new();
        flags.insert("color", "purple".to_string());
        assert!(Settings::resolve(&flags).is_err());
    }

    #[test]
    fn a_bad_value_in_the_file_is_named_by_its_file_and_line() {
        let from_file = parse_file("# mine\n\ncolor = purple\n").unwrap();
        let file = PathBuf::from("/homes/me/.config/nix-trek/config.toml");
        let none = |_: &str| Ok(None);
        let e = Settings::from_sources(&HashMap::new(), none, Some(file), &from_file)
            .err()
            .unwrap();
        assert_eq!(
            e,
            "color = `purple` (from /homes/me/.config/nix-trek/config.toml, line 3): \
             expected one of auto, always, never"
        );
        // A variable that wins over it is named as before.
        let env = |k: &str| Ok((k == "color").then(|| "pink".to_string()));
        let e = Settings::from_sources(&HashMap::new(), env, None, &from_file)
            .err()
            .unwrap();
        assert!(e.contains("(from environment)"), "{e}");
    }

    /// Config files made up and damaged: settings or an error naming the
    /// line, never a panic.
    #[test]
    fn fuzzed_files_read_safely() {
        let good =
            "# mine\ncolor = \"never\"\nsource = 'database' # c\ndb = /tmp/a#b\nflake = \"\"\n";
        let pieces = [
            "=", "\"", "'", "#", " ", "\n", "color", "db", "flake", "source", "never",
        ];
        let mut rng = trek_core::fuzz::Rng::new(91);
        for _ in 0..50_000 {
            let text = match rng.below(2) {
                0 => rng.text(&pieces, 20),
                _ => rng.mutate(good, &pieces),
            };
            match parse_file(&text) {
                Ok(f) => {
                    let none = |_: &str| Ok(None);
                    let _ = Settings::from_sources(&HashMap::new(), none, None, &f);
                }
                Err(e) => assert!(e.starts_with("line "), "{text:?}: {e}"),
            }
        }
    }
}
