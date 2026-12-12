//! Nix code read as code, not run: where things are written. Reading what
//! a config comes to is Nix's job (`config.nix`); this only finds lines.

use rnix::ast::{self, Expr};
use rowan::ast::AstNode;

/// The line of each thing in the list a setting at `line` is written as,
/// when the list there has `items` things: `environment.systemPackages =
/// with pkgs; [ … ]`. None when it's built otherwise (`++`, a function),
/// so the lines couldn't be told apart.
pub fn list_lines(text: &str, line: u32, items: usize) -> Option<Vec<u32>> {
    let root = rnix::Root::parse(text).tree();
    let line_of = |at: usize| text[..at.min(text.len())].matches('\n').count() as u32 + 1;
    root.syntax()
        .descendants()
        .filter_map(ast::AttrpathValue::cast)
        .filter(|a| line_of(a.syntax().text_range().start().into()) == line)
        .find_map(|a| {
            let list = list_in(a.value()?)?;
            let lines: Vec<u32> = list
                .items()
                .map(|i| line_of(i.syntax().text_range().start().into()))
                .collect();
            (lines.len() == items).then_some(lines)
        })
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
        let text = "{ pkgs, ... }:\n{\n  environment.systemPackages = with pkgs; [\n    vim # an editor\n    (wrap [ \"a\" ] chromium)\n\n    git\n  ];\n  b = [ 1 ] ++ [ 2 ];\n}\n";
        assert_eq!(list_lines(text, 3, 3), Some(vec![4, 5, 7]));
        // Not as many as Nix says: no telling which is which.
        assert_eq!(list_lines(text, 3, 4), None);
        // Built with ++.
        assert_eq!(list_lines(text, 9, 2), None);
        assert_eq!(list_lines("not nix (", 1, 1), None);
    }
}
