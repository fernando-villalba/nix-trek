//! `--dot`: the engine's picture (`trek_core::picture`) as Graphviz's DOT,
//! for `dot -Tsvg` and the like. The shapes are the app's glyphs drawn
//! large, the colours its theme's, on its dark background: shape for
//! kind, colour for state, as everywhere.

use std::fmt::Write;

use ratatui::style::Color;
use trek_core::picture::{Kind, Node, Picture, State};

use crate::tui::theme::Theme;

/// A picture's background in a dark theme: a dark grey a step below the
/// selection's, softer on a page or a slide than the app's black.
const BACKGROUND: &str = "#1c1f2a";
/// A box's fill, on it: a step above the background.
const FILL: &str = "#262a37";

/// The theme a picture is drawn in: this run's, but for one with any of
/// the terminal's own colours, which a picture has none of (github-dark's then).
fn picture_theme() -> (Theme, String, String) {
    picture_theme_of(crate::tui::theme::chosen())
}

/// `picture_theme`, of a theme.
fn picture_theme_of(p: crate::tui::theme::Palette) -> (Theme, String, String) {
    let p = match p.all_its_own() {
        true => p,
        false => crate::tui::theme::Palette::built_in("github-dark").expect("built in"),
    };
    let t = Theme::of(&p, true, true);
    // A light one on its own background; a dark one on a dark grey, softer
    // on a page or a slide than the app's black.
    let (bg, fill) = match p.light {
        true => (hex(t.background), hex(t.folded)),
        false => (BACKGROUND.into(), FILL.into()),
    };
    (t, bg, fill)
}

fn hex(c: Color) -> String {
    match c {
        Color::Rgb(r, g, b) => format!("#{r:02x}{g:02x}{b:02x}"),
        // The theme is asked for true colour; this can't happen.
        _ => "#e4e7f0".into(),
    }
}

/// DOT's string, quoted: `"` and `\` escaped, lines joined by DOT's own
/// newline (centred).
fn quoted(lines: &[String]) -> String {
    let esc = |s: &str| s.replace('\\', "\\\\").replace('"', "\\\"");
    let body: Vec<String> = lines.iter().map(|l| esc(l)).collect();
    format!("\"{}\"", body.join("\\n"))
}

/// The theme's colour for a state; `Plain`, the text's.
fn colour(t: &Theme, s: State) -> String {
    hex(match s {
        State::Kept => t.live,
        State::Shared => t.shared,
        State::Garbage => t.garbage,
        State::Current => t.current,
        State::Idle => t.muted,
        State::Plain => t.text,
    })
}

/// The shape for a kind: a root an octagon (the app's `◆`), a profile's
/// generations a double one (`◉`, a root too), a
/// path an ellipse (`●`), a group of paths a box (`■`). Diamonds and
/// circles, the glyphs' own shapes, grow too big around a label.
fn shape(k: Kind) -> &'static str {
    match k {
        Kind::Generations => "doubleoctagon",
        Kind::Root | Kind::Running => "octagon",
        Kind::Path => "ellipse",
        Kind::Group | Kind::Garbage => "box",
    }
}

/// A box's border, thicker the more it holds: 1.2 up to a mebibyte, then
/// growing with each tenfold, to 5 at 10,000 MiB and more. The same in every
/// picture, so a width means one size; its colour stays the state's.
fn weight(bytes: u64) -> f64 {
    let mib = bytes as f64 / (1u64 << 20) as f64;
    let f = (mib.max(1.0).log10() / 4.0).clamp(0.0, 1.0);
    1.2 + 3.8 * f
}

/// A box's attributes: its kind's shape, its state's colour, dashed when
/// folded, its border as thick as what it holds, and its label.
fn look(t: &Theme, n: &Node) -> String {
    let style = match (n.kind, n.folded) {
        (Kind::Group | Kind::Garbage, false) => "\"filled,rounded\"",
        (Kind::Group | Kind::Garbage, true) => "\"filled,rounded,dashed\"",
        (_, true) => "\"filled,dashed\"",
        (_, false) => "filled",
    };
    format!(
        "shape={}, color=\"{}\", penwidth={:.1}, style={style}, label={}",
        shape(n.kind),
        colour(t, n.state),
        weight(n.bytes),
        quoted(&n.lines)
    )
}

/// The picture as DOT; `key` false (`--no-key`) leaves its key out, for
/// several pictures shown with one key beside them.
pub fn dot(p: &Picture, key: bool) -> String {
    let (t, background, fill) = picture_theme();
    let (text, muted, border) = (hex(t.text), hex(t.muted), hex(t.border));
    let mut o = String::new();
    let mut caption = vec![p.title.clone()];
    caption.extend(p.notes.iter().cloned());
    let _ = writeln!(o, "digraph nix_trek {{");
    let _ = writeln!(
        o,
        "  graph [rankdir=LR, bgcolor=\"{background}\", fontname=\"sans-serif\", fontcolor=\"{text}\", fontsize=13, labelloc=t, labeljust=l, nodesep=0.25, ranksep=0.9, pad=0.4, label={}];",
        quoted(&caption)
    );
    let _ = writeln!(
        o,
        "  node [fontname=\"sans-serif\", fontsize=11, fontcolor=\"{text}\", style=filled, fillcolor=\"{fill}\", color=\"{border}\", penwidth=1.6, margin=\"0.15,0.06\"];"
    );
    let _ = writeln!(
        o,
        "  edge [color=\"{muted}\", fontcolor=\"{muted}\", fontname=\"sans-serif\", fontsize=10, arrowsize=0.7];"
    );
    for (i, n) in p.nodes.iter().enumerate() {
        let _ = writeln!(o, "  n{i} [{}];", look(&t, n));
    }
    if key && !p.legend.is_empty() {
        // A frame of its own, in the text's smaller size: it stands apart
        // from the picture, and nothing points to it.
        let _ = writeln!(
            o,
            "  subgraph cluster_key {{\n    label=\"Key\"; labeljust=l; style=rounded; color=\"{border}\"; fontsize=11;\n    node [fontsize=10];"
        );
        // Graphviz stacks boxes that nothing links from the bottom up, in
        // the order written: written last first, the key reads top down.
        for (i, k) in p.legend.iter().enumerate().rev() {
            let _ = writeln!(o, "    k{i} [{}];", look(&t, k));
        }
        let _ = writeln!(o, "  }}");
    }
    for e in &p.edges {
        let _ = writeln!(o, "  n{} -> n{};", e.from, e.to);
    }
    let _ = writeln!(o, "}}");
    o
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A picture in a light theme is on its background; in the terminal's
    /// own colours, which a picture has none of, in github-dark's.
    #[test]
    fn a_picture_is_drawn_in_the_theme() {
        use crate::tui::theme::Palette;
        let (t, bg, fill) = picture_theme_of(Palette::built_in("classic-light").unwrap());
        assert_eq!((bg.as_str(), fill.as_str()), ("#fafbfc", "#e4e9ef"));
        assert_eq!(hex(t.text), "#1f2328");
        let (t, bg, _) = picture_theme_of(Palette::built_in("terminal").unwrap());
        assert_eq!((bg.as_str(), hex(t.text).as_str()), (BACKGROUND, "#e6edf3"));
        // One of the terminal's among its colours is enough.
        let mixed = crate::tui::theme::BUILT_IN[1]
            .1
            .replace("kept = \"#1a7f37 28\"", "kept = \"green\"");
        let (_, bg, _) = picture_theme_of(Palette::parse("mixed", &mixed).unwrap());
        assert_eq!(bg, BACKGROUND);
        let (_, bg, fill) = picture_theme_of(Palette::built_in("classic").unwrap());
        assert_eq!((bg.as_str(), fill.as_str()), (BACKGROUND, FILL));
    }
    use trek_core::picture::Edge;

    fn node(kind: Kind, state: State, lines: &[&str]) -> Node {
        Node {
            kind,
            state,
            folded: false,
            lines: lines.iter().map(|s| s.to_string()).collect(),
            bytes: 0,
        }
    }

    #[test]
    fn a_border_grows_tenfold_by_tenfold() {
        let mib = 1u64 << 20;
        assert_eq!(weight(0), 1.2);
        assert_eq!(weight(mib), 1.2);
        assert!(
            (weight(100 * mib) - 3.1).abs() < 0.01,
            "{}",
            weight(100 * mib)
        );
        assert_eq!(weight(10_000 * mib), 5.0);
        assert_eq!(weight(u64::MAX), 5.0);
        assert!(weight(10 * mib) < weight(100 * mib));
    }

    #[test]
    fn quotes_and_newlines_are_dots_own() {
        let p = Picture {
            title: "t".into(),
            nodes: vec![node(
                Kind::Root,
                State::Kept,
                &[r#"build result ~/a "b"\c"#, "x"],
            )],
            edges: vec![],
            notes: vec![],
            legend: vec![],
        };
        let d = dot(&p, true);
        assert!(
            d.contains(r#"label="build result ~/a \"b\"\\c\nx"];"#),
            "{d}"
        );
    }

    /// Shape for kind, colour for state: a shared group is a box in
    /// shared's amber, a profile's generations a double octagon, garbage
    /// red.
    #[test]
    fn shape_says_kind_and_colour_state() {
        let t = Theme::new(true, true);
        let p = Picture {
            title: "t".into(),
            nodes: vec![
                node(Kind::Generations, State::Kept, &["system"]),
                node(Kind::Group, State::Shared, &["g"]),
                node(Kind::Garbage, State::Garbage, &["garbage"]),
            ],
            edges: vec![Edge { from: 0, to: 1 }],
            notes: vec![],
            legend: vec![],
        };
        let d = dot(&p, true);
        let line = |i: usize| {
            d.lines()
                .find(|l| l.starts_with(&format!("  n{i} ")))
                .unwrap()
        };
        assert!(line(0).contains("shape=doubleoctagon") && line(0).contains(&hex(t.live)));
        assert!(line(1).contains("shape=box") && line(1).contains(&hex(t.shared)));
        assert!(line(2).contains("shape=box") && line(2).contains(&hex(t.garbage)));
        assert!(d.contains("  n0 -> n1;\n"), "{d}");
        assert!(d.starts_with("digraph nix_trek {") && d.trim_end().ends_with('}'));
    }

    /// The key is drawn in a frame of its own, each row in the shape and
    /// colour it explains; a picture with no key draws no frame.
    #[test]
    fn the_key_draws_what_it_explains() {
        let t = Theme::new(true, true);
        let mut p = Picture {
            title: "t".into(),
            nodes: vec![node(Kind::Root, State::Kept, &["r"])],
            edges: vec![],
            notes: vec![],
            legend: vec![],
        };
        assert!(!dot(&p, true).contains("cluster_key"));
        p.legend = vec![
            node(Kind::Root, State::Plain, &["a root"]),
            node(Kind::Group, State::Kept, &["kept"]),
        ];
        let d = dot(&p, true);
        let frame = &d[d.find("subgraph cluster_key {").expect(&d)..];
        assert!(frame.contains("label=\"Key\""), "{d}");
        assert!(
            frame.contains("k0 [shape=octagon") && frame.contains("label=\"a root\""),
            "{d}"
        );
        assert!(
            frame.contains("k1 [shape=box") && frame.contains(&hex(t.live)),
            "{d}"
        );
        assert!(!d.contains("-> k"), "nothing points to the key: {d}");
        // --no-key: the same picture, without the frame.
        let bare = dot(&p, false);
        assert!(
            !bare.contains("cluster_key") && !bare.contains("  k0 "),
            "{bare}"
        );
        let drop_key = |d: &str| d[..d.find("  subgraph cluster_key").unwrap()].to_string();
        assert_eq!(drop_key(&d), bare.trim_end_matches("}\n"));
    }
}
