//! Nix code read as code, not run: where things are written. Reading what
//! a config comes to is Nix's job (`config.nix`); this only finds lines.

use std::collections::HashMap;

use rnix::ast::{self, Expr};
use rowan::ast::AstNode;

/// Every list a file writes out as a binding's value (`environment.
/// systemPackages = with pkgs; [ … ]`), by the line its binding starts on
/// and its last name, with the line of each thing in it. Read once a
/// file.
pub struct Lists(HashMap<(u32, String), Vec<u32>>);

impl Lists {
    pub fn of(text: &str) -> Lists {
        let line_of = line_finder(text);
        let root = rnix::Root::parse(text).tree();
        let mut out = HashMap::new();
        for a in root
            .syntax()
            .descendants()
            .filter_map(ast::AttrpathValue::cast)
        {
            let (Some(path), Some(list)) = (a.attrpath(), a.value().and_then(list_in)) else {
                continue;
            };
            // As Nix names it: `"systemPackages"` is `systemPackages`.
            let Some(last) = names_of(&path).pop() else {
                continue;
            };
            let at = line_of(a.syntax().text_range().start().into());
            let lines = list
                .items()
                .map(|i| line_of(i.syntax().text_range().start().into()))
                .collect();
            out.insert((at, last), lines);
        }
        Lists(out)
    }

    /// The line of each thing in the list a binding at `line`, named
    /// `last` (the setting's last name), is written as, when it has
    /// `items` things. None when it's built otherwise (`++`, a function),
    /// so its things' lines couldn't be told apart.
    pub fn lines(&self, line: u32, last: &str, items: usize) -> Option<Vec<u32>> {
        let lines = self.0.get(&(line, last.to_string()))?;
        (lines.len() == items).then(|| lines.clone())
    }
}

/// The line (from 1) a byte of `text` is on: where each line starts is
/// found once, and a byte's line by halving.
fn line_finder(text: &str) -> impl Fn(usize) -> u32 {
    let starts: Vec<usize> = std::iter::once(0)
        .chain(text.match_indices('\n').map(|(i, _)| i + 1))
        .collect();
    move |at| starts.partition_point(|&s| s <= at) as u32
}

/// What a module file sets, as written, before Nix has read it: each
/// setting by its whole name, the line it starts on, and its value's first
/// line. Only the module's own: not `let` bindings, `imports`, the options
/// it declares or the module system's own keys; `config = { … }` counts as
/// the settings in it, and `mkIf`/`mkMerge` are looked through.
pub fn written(text: &str) -> Vec<(String, u32, String)> {
    let line_of = line_finder(text);
    let mut out = Vec::new();
    let root = rnix::Root::parse(text).tree();
    for set in root.expr().map(module_sets).unwrap_or_default() {
        settings_in(&set, "", &line_of, &mut out);
    }
    out
}

/// The sets a module returns, past its arguments, `let … in`, `with`,
/// and `mkIf c { … }` / `mkMerge [ … ]`.
fn module_sets(e: Expr) -> Vec<ast::AttrSet> {
    match e {
        Expr::AttrSet(s) => vec![s],
        Expr::Lambda(l) => l.body().map(module_sets).unwrap_or_default(),
        Expr::LetIn(l) => l.body().map(module_sets).unwrap_or_default(),
        Expr::With(w) => w.body().map(module_sets).unwrap_or_default(),
        Expr::Paren(p) => p.expr().map(module_sets).unwrap_or_default(),
        Expr::Apply(a) => match (a.lambda(), a.argument()) {
            // `mkIf c { … }` is `mkIf` applied twice: its last argument.
            (Some(Expr::Apply(f)), Some(arg)) if is_named(f.lambda().as_ref(), "mkIf") => {
                module_sets(arg)
            }
            (f, Some(Expr::List(l))) if is_named(f.as_ref(), "mkMerge") => {
                l.items().flat_map(module_sets).collect()
            }
            _ => Vec::new(),
        },
        _ => Vec::new(),
    }
}

/// Whether a function is `name`, or `lib.name` or the like.
fn is_named(f: Option<&Expr>, name: &str) -> bool {
    f.is_some_and(|f| {
        let text: String = f.syntax().text().to_string().split_whitespace().collect();
        text.rsplit('.').next() == Some(name)
    })
}

/// The module system's own keys, not settings.
const NOT_SETTINGS: [&str; 9] = [
    "imports",
    "options",
    "_module",
    "meta",
    "disabledModules",
    "key",
    "_file",
    "_class",
    "freeformType",
];

fn settings_in(
    set: &ast::AttrSet,
    prefix: &str,
    line_of: &dyn Fn(usize) -> u32,
    out: &mut Vec<(String, u32, String)>,
) {
    use rnix::ast::HasEntry;
    for a in set.attrpath_values() {
        let Some(path) = a.attrpath() else { continue };
        let mut parts = names_of(&path);
        if prefix.is_empty() {
            match parts.first().map(String::as_str) {
                Some(first) if NOT_SETTINGS.contains(&first) => continue,
                // `config.services.x = …`: set at the top.
                Some("config") if parts.len() > 1 => {
                    parts.remove(0);
                }
                _ => {}
            }
        }
        let own = parts.join(".");
        let name = if prefix.is_empty() {
            own.clone()
        } else {
            format!("{prefix}.{own}")
        };
        match a.value() {
            // `config = { … }`, or `config = mkIf c { … }`: what's in it is
            // set at the top.
            Some(v) if prefix.is_empty() && own == "config" => {
                for inner in module_sets(v) {
                    settings_in(&inner, "", line_of, out);
                }
            }
            Some(Expr::AttrSet(inner)) if inner.rec_token().is_none() => {
                settings_in(&inner, &name, line_of, out)
            }
            Some(v) => {
                let text = v.syntax().text().to_string();
                let first = text.lines().next().unwrap_or("").trim();
                let more = text.lines().nth(1).is_some();
                let value = if more {
                    format!("{first} …")
                } else {
                    first.to_string()
                };
                out.push((name, line_of(a.syntax().text_range().start().into()), value));
            }
            None => {}
        }
    }
}

/// An attribute path's names as Nix shows them: a string that is a plain
/// name loses its quotes (`"alice"` is `alice`); others keep them.
fn names_of(path: &ast::Attrpath) -> Vec<String> {
    path.attrs()
        .map(|a| {
            let raw = a.syntax().text().to_string();
            let inner = raw.strip_prefix('"').and_then(|r| r.strip_suffix('"'));
            let plain = |s: &str| {
                !s.is_empty()
                    && s.chars()
                        .all(|c| c.is_ascii_alphanumeric() || "_'-".contains(c))
                    && !s.starts_with(|c: char| c.is_ascii_digit() || c == '-' || c == '\'')
            };
            match inner {
                Some(s) if plain(s) => s.to_string(),
                _ => raw.trim().to_string(),
            }
        })
        .collect()
}

/// A top-level binding's plain string (`description = "…";` in a
/// flake.nix). `None`: there's none, or it's more than a plain string.
pub fn string_at(text: &str, name: &str) -> Option<String> {
    use rnix::ast::HasEntry;
    let root = rnix::Root::parse(text).tree();
    let Some(Expr::AttrSet(set)) = root.expr() else {
        return None;
    };
    set.attrpath_values().find_map(|a| {
        let named = a.attrpath().map(|p| names_of(&p))?;
        if named != [name.to_string()] {
            return None;
        }
        let Some(Expr::Str(s)) = a.value() else {
            return None;
        };
        let mut out = String::new();
        for part in s.normalized_parts() {
            match part {
                ast::InterpolPart::Literal(l) => out.push_str(&l),
                ast::InterpolPart::Interpolation(_) => return None,
            }
        }
        Some(out)
    })
}

/// The files a module brings in by path: its own top-level `imports`.
/// Paths as they are on disk, links followed.
pub fn imports_of(text: &str, folder: &std::path::Path) -> Vec<std::path::PathBuf> {
    use rnix::ast::HasEntry;
    let root = rnix::Root::parse(text).tree();
    let mut out = Vec::new();
    for set in root.expr().map(module_sets).unwrap_or_default() {
        for a in set.attrpath_values() {
            let named = a.attrpath().map(|p| names_of(&p));
            if named.as_deref() == Some(&["imports".to_string()]) {
                out.extend(paths_in(a.value(), folder));
            }
        }
    }
    out
}

/// The files a flake's machine is made from: the `modules` of
/// `nixosConfigurations.<machine>` (or of its only one), by path. Nothing
/// when that can't be told from what's written.
pub fn machine_modules(
    text: &str,
    machine: Option<&str>,
    folder: &std::path::Path,
) -> Vec<std::path::PathBuf> {
    let root = rnix::Root::parse(text).tree();
    // Each machine: its name, and the expression that makes it.
    let mut machines: Vec<(String, rowan::SyntaxNode<rnix::NixLanguage>)> = Vec::new();
    for a in root
        .syntax()
        .descendants()
        .filter_map(ast::AttrpathValue::cast)
    {
        let Some(path) = a.attrpath() else { continue };
        let names = names_of(&path);
        let Some(value) = a.value() else { continue };
        // Under whatever holds them: flake-parts' `flake.`, say.
        match names.as_slice() {
            [.., c, m] if c == "nixosConfigurations" => {
                machines.push((m.clone(), value.syntax().clone()))
            }
            [.., c] if c == "nixosConfigurations" => {
                if let Expr::AttrSet(set) = value {
                    use rnix::ast::HasEntry;
                    for e in set.attrpath_values() {
                        let n = e.attrpath().map(|p| names_of(&p)).unwrap_or_default();
                        if let ([m], Some(v)) = (n.as_slice(), e.value()) {
                            machines.push((m.clone(), v.syntax().clone()));
                        }
                    }
                }
            }
            _ => {}
        }
    }
    let chosen = match machine {
        Some(m) => machines.iter().find(|(n, _)| n == m),
        None if machines.len() == 1 => machines.first(),
        None => None,
    };
    let Some((_, node)) = chosen else {
        return Vec::new();
    };
    let modules = node
        .descendants()
        .filter_map(ast::AttrpathValue::cast)
        .find(|a| a.attrpath().map(|p| names_of(&p)).as_deref() == Some(&["modules".to_string()]));
    modules
        .map(|m| paths_in(m.value(), folder))
        .unwrap_or_default()
}

/// The path literals in a list: relative to `folder`, a folder meaning its
/// default.nix, links followed.
fn paths_in(e: Option<Expr>, folder: &std::path::Path) -> Vec<std::path::PathBuf> {
    let Some(list) = e.and_then(list_in) else {
        return Vec::new();
    };
    list.items()
        .filter_map(|item| match item {
            Expr::Path(p) => Some(p.syntax().text().to_string()),
            _ => None,
        })
        .filter_map(|raw| {
            let path = match raw.strip_prefix('/') {
                Some(_) => std::path::PathBuf::from(&raw),
                None => folder.join(&raw),
            };
            let path = if path.is_dir() {
                path.join("default.nix")
            } else {
                path
            };
            std::fs::canonicalize(path).ok()
        })
        .collect()
}

/// A file as settings and the rest: each setting's own text by its whole
/// name (all of them, should a name be set twice), and the text around
/// them, where `let`, `if`s and imports are. Two readings of a file with
/// the same rest differ only in the settings whose text differs.
pub struct Shape {
    pub rest: String,
    pub leaves: HashMap<String, Vec<String>>,
}

pub fn shape(text: &str) -> Shape {
    let root = rnix::Root::parse(text).tree();
    let mut leaves: HashMap<String, Vec<String>> = HashMap::new();
    let mut cut: Vec<(usize, usize)> = Vec::new();
    for a in root
        .syntax()
        .descendants()
        .filter_map(ast::AttrpathValue::cast)
    {
        // A set's own text is its settings and the rest; a `let`'s
        // bindings are the rest, with all that's inside them.
        let in_let = a
            .syntax()
            .ancestors()
            .filter(|n| ast::AttrpathValue::can_cast(n.kind()))
            .any(|n| n.parent().is_some_and(|p| ast::LetIn::can_cast(p.kind())));
        if in_let || matches!(a.value(), Some(Expr::AttrSet(_))) {
            continue;
        }
        let Some(name) = whole_name(&a) else { continue };
        let range = a.syntax().text_range();
        let (from, to): (usize, usize) = (range.start().into(), range.end().into());
        // Not one inside another's text (a set in a list, say).
        if cut.last().is_some_and(|&(_, end)| from < end) {
            continue;
        }
        cut.push((from, to));
        leaves
            .entry(name)
            .or_default()
            .push(text[from..to].to_string());
    }
    let mut rest = String::new();
    let mut at = 0;
    for (from, to) in cut {
        rest.push_str(&text[at..from]);
        at = to;
    }
    rest.push_str(&text[at..]);
    // Spacing alone changes nothing.
    let rest = rest.split_whitespace().collect::<Vec<_>>().join(" ");
    Shape { rest, leaves }
}

/// A binding's whole name, nested sets joined, as Nix shows it: a module's
/// `config.boot.x` is `boot.x`, as `written` has it.
fn whole_name(a: &ast::AttrpathValue) -> Option<String> {
    let mut names = names_of(&a.attrpath()?);
    for p in a
        .syntax()
        .ancestors()
        .skip(1)
        .filter_map(ast::AttrpathValue::cast)
    {
        let mut above = names_of(&p.attrpath()?);
        above.extend(names);
        names = above;
    }
    if names.len() > 1 && names[0] == "config" {
        names.remove(0);
    }
    Some(names.join("."))
}

/// The list an expression is, through `with pkgs;` and brackets.
fn list_in(e: Expr) -> Option<ast::List> {
    match e {
        Expr::List(l) => Some(l),
        Expr::With(w) => list_in(w.body()?),
        Expr::Paren(p) => list_in(p.expr()?),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_flakes_description_is_read_as_written() {
        let flake =
            r#"{ description = "nix-trek: see your store"; inputs = {}; outputs = _: {}; }"#;
        assert_eq!(
            super::string_at(flake, "description").as_deref(),
            Some("nix-trek: see your store")
        );
        assert_eq!(
            super::string_at(r#"{ description = "a ${x}"; }"#, "description"),
            None
        );
        assert_eq!(
            super::string_at("{ outputs = _: {}; }", "description"),
            None
        );
        assert_eq!(super::string_at("not nix {", "description"), None);
    }

    use super::*;

    #[test]
    fn each_thing_in_a_list_has_its_line() {
        let text = "{ pkgs, ... }:\n{\n  environment.systemPackages = with pkgs; [\n    vim # an editor\n    (wrap [ \"a\" ] chromium)\n\n    git\n  ];\n  b = [ 1 ] ++ [ 2 ];\n  c = [ x ]; d = [\n    y\n  ];\n  é = \"日本\"; e = [ \"ü\"\n    \"z\" ];\n}\n";
        let l = Lists::of(text);
        assert_eq!(l.lines(3, "systemPackages", 3), Some(vec![4, 5, 7]));
        // Not as many as Nix says: no telling which is which.
        assert_eq!(l.lines(3, "systemPackages", 4), None);
        // Built with ++.
        assert_eq!(l.lines(9, "b", 2), None);
        // Two on one line: each by its name.
        assert_eq!(l.lines(10, "c", 1), Some(vec![10]));
        assert_eq!(l.lines(10, "d", 1), Some(vec![11]));
        // After letters wider than a byte.
        assert_eq!(l.lines(13, "e", 2), Some(vec![13, 14]));
        assert_eq!(Lists::of("not nix (").lines(1, "x", 1), None);
        // A name in quotes goes by the name Nix gives it.
        let quoted = Lists::of("{\n  environment.\"systemPackages\" = [\n    vim\n  ];\n}\n");
        assert_eq!(quoted.lines(2, "systemPackages", 1), Some(vec![3]));
    }

    #[test]
    fn a_module_says_what_it_sets_as_written() {
        let text = "{ config, pkgs, ... }:\nlet x = 1; in\n{\n  imports = [ ./hw.nix ];\n  disabledModules = [ ];\n  services.openssh = {\n    enable = true;\n    ports = [\n      22\n    ];\n  };\n  networking.hostName = \"pc\";\n  options.foo = 1;\n  users.users.\"alice\".uid = 1;\n  config.boot.x = 1;\n  home-manager.users.me = { imports = [ ./home.nix ]; };\n}\n";
        let w = written(text);
        let names: Vec<&str> = w.iter().map(|(n, _, _)| n.as_str()).collect();
        assert_eq!(
            names,
            [
                "services.openssh.enable",
                "services.openssh.ports",
                "networking.hostName",
                "users.users.alice.uid",
                "boot.x",
                "home-manager.users.me.imports",
            ]
        );
        assert_eq!(w[0], ("services.openssh.enable".into(), 7, "true".into()));
        assert_eq!(w[1].2, "[ …");
        // A module of your own, behind an if: what's in it.
        let own = written(
            "{ lib, cfg, ... }: {\n  options.x = 1;\n  config = lib.mkIf cfg.enable {\n    a.b = 1;\n  };\n}\n",
        );
        assert_eq!(
            own.iter().map(|(n, _, _)| n.as_str()).collect::<Vec<_>>(),
            ["a.b"]
        );
        let merged = written("lib.mkMerge [ { a = 1; } (lib.mkIf c { b = 2; }) ]");
        assert_eq!(
            merged
                .iter()
                .map(|(n, _, _)| n.as_str())
                .collect::<Vec<_>>(),
            ["a", "b"]
        );
    }

    #[test]
    fn only_this_machines_modules_and_top_imports_are_followed() {
        let dir = std::env::temp_dir().join(format!("nix-trek-written-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("hosts")).unwrap();
        for f in ["hosts/laptop.nix", "hosts/server.nix", "home.nix", "hw.nix"] {
            std::fs::write(dir.join(f), "{ }").unwrap();
        }
        let flake = "{ outputs = { nixpkgs, ... }: {\n  nixosConfigurations.laptop = nixpkgs.lib.nixosSystem { modules = [ ./hosts/laptop.nix ]; };\n  nixosConfigurations.server = nixpkgs.lib.nixosSystem { modules = [ ./hosts/server.nix ]; };\n  homeConfigurations.me = x { modules = [ ./home.nix ]; };\n}; }";
        let real = |f: &str| std::fs::canonicalize(dir.join(f)).unwrap();
        assert_eq!(
            machine_modules(flake, Some("laptop"), &dir),
            [real("hosts/laptop.nix")]
        );
        // Two machines and none named: no telling.
        assert!(machine_modules(flake, None, &dir).is_empty());
        // flake-parts keeps them under `flake`, written whole or as a set.
        for parts in [
            "flake.nixosConfigurations.laptop = nixpkgs.lib.nixosSystem { modules = [ ./hosts/laptop.nix ]; };",
            "flake.nixosConfigurations = { laptop = nixpkgs.lib.nixosSystem { modules = [ ./hosts/laptop.nix ]; }; };",
        ] {
            let flake = format!(
                "{{ outputs = inputs: flake-parts.lib.mkFlake {{ inherit inputs; }} {{ {parts} }}; }}"
            );
            assert_eq!(
                machine_modules(&flake, None, &dir),
                [real("hosts/laptop.nix")]
            );
        }
        let module = "{ imports = [ ./hw.nix ./hosts/../hw.nix ]; home-manager.users.me = { imports = [ ./home.nix ]; }; }";
        assert_eq!(imports_of(module, &dir), [real("hw.nix"), real("hw.nix")]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_shape_tells_a_setting_from_what_is_around_it() {
        let a = shape(
            "let p = 22; in {\n  services.openssh = {\n    enable = true;\n  };\n  a.b = 1;\n}\n",
        );
        assert_eq!(a.leaves["services.openssh.enable"], ["enable = true;"]);
        assert_eq!(a.leaves["a.b"], ["a.b = 1;"]);
        // A setting changes: the rest stays.
        let b = shape(
            "let p = 22; in {\n  services.openssh = {\n    enable = false;\n  };\n  a.b = 1;\n}\n",
        );
        assert_eq!(a.rest, b.rest);
        assert_ne!(
            a.leaves["services.openssh.enable"],
            b.leaves["services.openssh.enable"]
        );
        // A let changes: the rest doesn't stay.
        let c = shape(
            "let p = 23; in {\n  services.openssh = {\n    enable = true;\n  };\n  a.b = 1;\n}\n",
        );
        assert_ne!(a.rest, c.rest);
        // A set in a `let` is the rest too: settings may read it.
        let d = |port: u32| {
            shape(&format!(
                "let cfg = {{ port = {port}; }}; in {{\n  services.openssh.ports = [ cfg.port ];\n}}\n"
            ))
        };
        assert!(!d(22).leaves.contains_key("cfg.port"));
        assert_ne!(d(22).rest, d(23).rest);
    }

    /// Configs made up and damaged, of every shape Nix code has: each
    /// reading gives what it finds, never a panic.
    #[test]
    fn fuzzed_configs_read_safely() {
        let good = r#"{ config, lib, pkgs, ... }:
let cfg = config.x; in {
  imports = [ ./hw.nix /etc/nixos/a.nix ];
  config = lib.mkIf cfg.on (lib.mkMerge [ { services."a b".enable = true; } ]);
  environment.systemPackages = with pkgs; [ git (python3.withPackages (p: [ p.x ])) ];
  users.users."alice".extraGroups = [ "wheel" ];
  description = "a ${x} b";
  nixosConfigurations.box = nixpkgs.lib.nixosSystem { modules = [ ./c.nix ]; };
  networking.hostName = ''
    many
  '';
}"#;
        let pieces = [
            "{",
            "}",
            "(",
            ")",
            "[",
            "]",
            ";",
            "=",
            ".",
            "\"",
            "''",
            "${",
            "with pkgs;",
            "let",
            "in",
            "rec",
            "inherit",
            "mkIf",
            "mkMerge",
            "config",
            "imports",
            "#",
            "/*",
            "*/",
            ":",
        ];
        let mut rng = crate::fuzz::Rng::new(51);
        let folder = std::path::Path::new("/nonexistent/trek");
        for _ in 0..3_000 {
            let text = match rng.below(3) {
                0 => rng.text(&pieces, 40),
                _ => rng.mutate(good, &pieces),
            };
            let _ = super::written(&text);
            let shape = super::shape(&text);
            assert!(shape.rest.len() <= text.len(), "{text:?}");
            let lists = super::Lists::of(&text);
            let _ = lists.lines(1, "systemPackages", 2);
            let _ = super::string_at(&text, "description");
            let _ = super::imports_of(&text, folder);
            let _ = super::machine_modules(&text, None, folder);
        }
    }
}
