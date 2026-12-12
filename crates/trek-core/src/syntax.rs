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
        // Where each line starts, to find a line by halving.
        let starts: Vec<usize> = std::iter::once(0)
            .chain(text.match_indices('\n').map(|(i, _)| i + 1))
            .collect();
        let line_of = |at: usize| starts.partition_point(|&s| s <= at) as u32;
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
            let Some(last) = path.attrs().last() else {
                continue;
            };
            let at = line_of(a.syntax().text_range().start().into());
            let lines = list
                .items()
                .map(|i| line_of(i.syntax().text_range().start().into()))
                .collect();
            out.insert((at, last.syntax().text().to_string()), lines);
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

/// What a module file sets, as written, before Nix has read it: each
/// setting by its whole name, the line it starts on, and its value's first
/// line. Only the module's own: not `let` bindings, `imports` or the
/// options it declares; `config = { … }` counts as the settings in it.
pub fn written(text: &str) -> Vec<(String, u32, String)> {
    let starts: Vec<usize> = std::iter::once(0)
        .chain(text.match_indices('\n').map(|(i, _)| i + 1))
        .collect();
    let line_of = |at: usize| starts.partition_point(|&s| s <= at) as u32;
    let mut out = Vec::new();
    let root = rnix::Root::parse(text).tree();
    if let Some(set) = root.expr().and_then(module_body) {
        settings_in(&set, "", &line_of, &mut out);
    }
    out
}

/// The set a module returns, past its arguments, `let … in` and `with`.
fn module_body(e: Expr) -> Option<ast::AttrSet> {
    match e {
        Expr::AttrSet(s) => Some(s),
        Expr::Lambda(l) => module_body(l.body()?),
        Expr::LetIn(l) => module_body(l.body()?),
        Expr::With(w) => module_body(w.body()?),
        Expr::Paren(p) => module_body(p.expr()?),
        _ => None,
    }
}

fn settings_in(
    set: &ast::AttrSet,
    prefix: &str,
    line_of: &dyn Fn(usize) -> u32,
    out: &mut Vec<(String, u32, String)>,
) {
    use rnix::ast::HasEntry;
    for a in set.attrpath_values() {
        let Some(path) = a.attrpath() else { continue };
        let own: String = path
            .syntax()
            .text()
            .to_string()
            .split_whitespace()
            .collect();
        let name = if prefix.is_empty() {
            own.clone()
        } else {
            format!("{prefix}.{own}")
        };
        let first = own.split('.').next().unwrap_or("");
        if prefix.is_empty() && matches!(first, "imports" | "options" | "_module" | "meta") {
            continue;
        }
        match a.value() {
            // `config = { … }`: what's in it is set at the top.
            Some(Expr::AttrSet(inner)) if prefix.is_empty() && own == "config" => {
                settings_in(&inner, "", line_of, out)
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

/// The files a Nix file brings in by path: the ones in its `imports`, and
/// a flake's `modules`, relative to its folder.
pub fn brought_in(text: &str, folder: &std::path::Path) -> Vec<std::path::PathBuf> {
    let root = rnix::Root::parse(text).tree();
    let mut out = Vec::new();
    for a in root
        .syntax()
        .descendants()
        .filter_map(ast::AttrpathValue::cast)
    {
        let named = a.attrpath().map(|p| p.syntax().text().to_string());
        if !matches!(named.as_deref(), Some("imports" | "modules")) {
            continue;
        }
        let Some(list) = a.value().and_then(list_in) else {
            continue;
        };
        for item in list.items() {
            if let Expr::Path(p) = item {
                let raw = p.syntax().text().to_string();
                let path = match raw.strip_prefix("./") {
                    Some(rest) => folder.join(rest),
                    None if raw.starts_with('/') => raw.into(),
                    None => folder.join(raw),
                };
                // A folder means its default.nix.
                let path = if path.is_dir() {
                    path.join("default.nix")
                } else {
                    path
                };
                out.push(path);
            }
        }
    }
    out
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
        // bindings are the rest.
        let in_let = a.syntax().parent().and_then(ast::LetIn::cast).is_some();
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

/// A binding's whole name, nested sets joined.
fn whole_name(a: &ast::AttrpathValue) -> Option<String> {
    let path = a.attrpath()?;
    let mut names = vec![path.syntax().text().to_string()];
    let above = a
        .syntax()
        .ancestors()
        .skip(1)
        .filter_map(ast::AttrpathValue::cast);
    names.extend(above.filter_map(|p| Some(p.attrpath()?.syntax().text().to_string())));
    names.reverse();
    Some(names.join(".").split_whitespace().collect())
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
    }

    #[test]
    fn a_module_says_what_it_sets_as_written() {
        let text = "{ config, pkgs, ... }:\nlet x = 1; in\n{\n  imports = [ ./hw.nix ];\n  services.openssh = {\n    enable = true;\n    ports = [\n      22\n    ];\n  };\n  networking.hostName = \"pc\";\n  options.foo = 1;\n}\n";
        let w = written(text);
        let names: Vec<&str> = w.iter().map(|(n, _, _)| n.as_str()).collect();
        assert_eq!(
            names,
            [
                "services.openssh.enable",
                "services.openssh.ports",
                "networking.hostName"
            ]
        );
        assert_eq!(w[0], ("services.openssh.enable".into(), 6, "true".into()));
        assert_eq!(w[1].2, "[ …");
        let files = brought_in(text, std::path::Path::new("/etc/nixos"));
        assert_eq!(files, [std::path::PathBuf::from("/etc/nixos/hw.nix")]);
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
    }
}
