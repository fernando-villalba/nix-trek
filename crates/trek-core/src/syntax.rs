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

/// What each binding in a file is written as, by its whole name, nested
/// sets joined (`services.openssh.enable`, from `services.openssh = {
/// enable = …; }` too): to tell which settings an edit touched.
pub fn bindings(text: &str) -> HashMap<String, String> {
    let root = rnix::Root::parse(text).tree();
    let mut out = HashMap::new();
    for a in root
        .syntax()
        .descendants()
        .filter_map(ast::AttrpathValue::cast)
    {
        let Some(path) = a.attrpath() else { continue };
        let mut names = vec![path.syntax().text().to_string()];
        let above = a
            .syntax()
            .ancestors()
            .skip(1)
            .filter_map(ast::AttrpathValue::cast);
        names.extend(above.filter_map(|p| Some(p.attrpath()?.syntax().text().to_string())));
        names.reverse();
        let name: String = names.join(".").split_whitespace().collect();
        out.insert(name, a.syntax().text().to_string());
    }
    out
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
    fn bindings_are_named_whole() {
        let b = bindings("{\n  services.openssh = {\n    enable = true;\n  };\n  a.b = 1;\n}\n");
        assert_eq!(
            b.get("services.openssh.enable").map(String::as_str),
            Some("enable = true;")
        );
        assert_eq!(b.get("a.b").map(String::as_str), Some("a.b = 1;"));
    }
}
