//! Settings: one table defines every setting, and its flag, environment
//! variable and config-file key all come from it.
//!
//! Precedence: flag > `NIX_TREK_*` variable > config file > default.
//! The config file is optional and never created by nix-trek.

use std::collections::HashMap;
use std::path::PathBuf;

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

pub fn config_file() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))?;
    Some(base.join("nix-trek").join("config.toml"))
}

/// Parses the small subset of TOML we need: `key = value` lines, with
/// optional quotes, and `#` comments.
pub fn parse_file(text: &str) -> Result<HashMap<String, String>, String> {
    let mut out = HashMap::new();
    for (n, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((k, v)) = line.split_once('=') else {
            return Err(format!("line {}: expected `key = value`", n + 1));
        };
        let v = v.trim();
        let value = if let Some(rest) = v.strip_prefix('"') {
            // A quoted value ends at the closing quote; `#` inside is text.
            let Some(end) = rest.find('"') else {
                return Err(format!("line {}: missing closing quote", n + 1));
            };
            rest[..end].to_string()
        } else {
            v.split_once('#')
                .map(|(a, _)| a)
                .unwrap_or(v)
                .trim()
                .to_string()
        };
        out.insert(k.trim().to_string(), value);
    }
    Ok(out)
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
        if let Some(unknown) = from_file
            .keys()
            .find(|k| !SETTINGS.iter().any(|s| s.key == k.as_str()))
        {
            return Err(format!(
                "{}: unknown setting `{unknown}` (known: {})",
                file.as_ref().unwrap().display(),
                SETTINGS
                    .iter()
                    .map(|s| s.key)
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
        let mut values = HashMap::new();
        for s in SETTINGS {
            let v = if let Some(v) = flags.get(s.key) {
                Value {
                    value: v.clone(),
                    origin: Origin::Flag,
                }
            } else if let Some(v) = std::env::var(env_name(s.key))
                .ok()
                .filter(|v| !v.is_empty())
            {
                Value {
                    value: v,
                    origin: Origin::Environment,
                }
            } else if let Some(v) = from_file.get(s.key) {
                Value {
                    value: v.clone(),
                    origin: Origin::File,
                }
            } else {
                Value {
                    value: s.default.to_string(),
                    origin: Origin::Default,
                }
            };
            if !s.values.is_empty() && !s.values.contains(&v.value.as_str()) {
                return Err(format!(
                    "{} = `{}` (from {}): expected one of {}",
                    s.key,
                    v.value,
                    v.origin.label(),
                    s.values.join(", ")
                ));
            }
            values.insert(s.key, v);
        }
        Ok(Settings { values, file })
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
        assert_eq!(f["color"], "never");
        assert_eq!(f["source"], "database");
        assert!(parse_file("nonsense").is_err());
        let q = parse_file("db = \"/tmp/a #b\" # comment").unwrap();
        assert_eq!(q["db"], "/tmp/a #b");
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
}
