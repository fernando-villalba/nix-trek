//! Text output for every command.
//!
//! Two modes: **pretty** for a terminal (aligned, coloured, human sizes) and
//! **plain** when piped (tab-separated, raw bytes, one record per line, for
//! `grep`/`awk`; docs/json.md says what each column is). JSON lives in
//! `trek_core::report`.

use std::collections::HashMap;
use std::fmt::Write as _;

use trek_core::commands::{self, Shown};
use trek_core::format::{ago, bytes, count, cut_words, ellipsize, plural};
use trek_core::installed::NoProfile;
use trek_core::load::Loaded;
use trek_core::rebuild::{Piece, PieceKind, What};
use trek_core::report::{self, Limit, Warning};
use trek_core::roots::{Category, Shape};
use trek_core::sharing::Sharing;
use trek_core::update::{Kind, Outcome};
use unicode_width::UnicodeWidthStr;

use crate::style::{Painter, Token};

/// A value as a piped column: as the JSON has it, without quotes; `null`
/// is empty.
fn col<T: serde::Serialize>(v: &T) -> String {
    match serde_json::to_value(v) {
        Ok(serde_json::Value::String(s)) => one_line(&s),
        Ok(serde_json::Value::Null) | Err(_) => String::new(),
        Ok(v) => v.to_string(),
    }
}

/// Piped, a line: the JSON field it comes from, then its values.
fn field<S: AsRef<str>>(o: &mut String, name: &str, values: &[S]) {
    let _ = write!(o, "{name}");
    for v in values {
        let _ = write!(o, "\t{}", v.as_ref());
    }
    o.push('\n');
}

/// An object's values as columns, in the JSON's order (its `kind` first,
/// as serde puts a tag).
fn object_cols<T: serde::Serialize>(v: &T) -> Vec<String> {
    let text = serde_json::to_string(v).unwrap_or_default();
    // A map keeps the order the text has; serde_json's own sorts it.
    let mut out = Vec::new();
    let mut de = serde_json::Deserializer::from_str(&text);
    let _ = serde::de::Deserializer::deserialize_map(&mut de, Cols(&mut out));
    out
}

/// Collects a JSON object's values as columns, in order.
struct Cols<'a>(&'a mut Vec<String>);

impl<'de> serde::de::Visitor<'de> for Cols<'_> {
    type Value = ();
    fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("an object")
    }
    fn visit_map<A: serde::de::MapAccess<'de>>(self, mut m: A) -> Result<(), A::Error> {
        while let Some((_, v)) = m.next_entry::<String, serde_json::Value>()? {
            self.0.push(col(&v));
        }
        Ok(())
    }
}

/// Piped, an object as a line per field, in the JSON's order: `name.key`
/// and its value; a nested object's fields go deeper (`system.boot.path`),
/// a list gives a line per entry, and `null` an empty column.
fn dotted<T: serde::Serialize>(o: &mut String, name: &str, v: &T) {
    let text = serde_json::to_string(v).unwrap_or_default();
    let mut de = serde_json::Deserializer::from_str(&text);
    let _ = serde::de::DeserializeSeed::deserialize(Dotted { o, name }, &mut de);
}

/// `dotted`'s walk: a value, written as lines under its name.
struct Dotted<'a> {
    o: &'a mut String,
    name: &'a str,
}

impl<'de> serde::de::DeserializeSeed<'de> for Dotted<'_> {
    type Value = ();
    fn deserialize<D: serde::Deserializer<'de>>(self, d: D) -> Result<(), D::Error> {
        d.deserialize_any(self)
    }
}

impl<'de> serde::de::Visitor<'de> for Dotted<'_> {
    type Value = ();
    fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("a JSON value")
    }
    fn visit_map<A: serde::de::MapAccess<'de>>(self, mut m: A) -> Result<(), A::Error> {
        while let Some(key) = m.next_key::<String>()? {
            let name = format!("{}.{key}", self.name);
            m.next_value_seed(Dotted {
                o: self.o,
                name: &name,
            })?;
        }
        Ok(())
    }
    fn visit_seq<A: serde::de::SeqAccess<'de>>(self, mut q: A) -> Result<(), A::Error> {
        while let Some(v) = q.next_element::<serde_json::Value>()? {
            let cols = match &v {
                serde_json::Value::Object(_) => object_cols(&v),
                _ => vec![col(&v)],
            };
            field(self.o, self.name, &cols);
        }
        Ok(())
    }
    fn visit_unit<E>(self) -> Result<(), E> {
        field::<&str>(self.o, self.name, &[""]);
        Ok(())
    }
    fn visit_bool<E>(self, v: bool) -> Result<(), E> {
        field(self.o, self.name, &[v.to_string()]);
        Ok(())
    }
    fn visit_u64<E>(self, v: u64) -> Result<(), E> {
        field(self.o, self.name, &[v.to_string()]);
        Ok(())
    }
    fn visit_i64<E>(self, v: i64) -> Result<(), E> {
        field(self.o, self.name, &[v.to_string()]);
        Ok(())
    }
    fn visit_f64<E>(self, v: f64) -> Result<(), E> {
        field(self.o, self.name, &[v.to_string()]);
        Ok(())
    }
    fn visit_str<E>(self, v: &str) -> Result<(), E> {
        field(self.o, self.name, &[one_line(v)]);
        Ok(())
    }
}

/// Piped, how a name was taken: `resolved_from` and an `alternatives`
/// line each, as the JSON has them.
fn resolution_lines(o: &mut String, r: &report::Resolution) {
    field(o, "resolved_from", &[col(&r.resolved_from)]);
    for a in &r.alternatives {
        field(o, "alternatives", &path_cols(a));
    }
}

/// A root's line, piped: its fields in the JSON's order.
fn holder_cols(h: &report::HolderDoc) -> Vec<String> {
    vec![
        h.target.clone(),
        col(&h.category),
        one_line(&h.description),
        h.frees_alone_bytes.to_string(),
        h.recipes_bytes.to_string(),
        h.closure_bytes.to_string(),
        h.recipes_paths.to_string(),
        h.frees_nothing.clone().unwrap_or_default(),
    ]
}

/// A path's colour for its state, as the app's `state_style`: garbage,
/// kept by several kinds of root (shared), or by one.
fn state_token(kept_by: &[Category]) -> Token {
    match kept_by.len() {
        0 => Token::Garbage,
        1 => Token::Live,
        _ => Token::Shared,
    }
}

/// A user's line, piped: as a path's, then the kinds of root that keep it.
fn user_cols(u: &report::UserRef) -> Vec<String> {
    let mut cols = path_cols(&u.path);
    let kinds: Vec<String> = u.kept_by.iter().map(col).collect();
    cols.push(kinds.join(","));
    cols
}

/// A path's line, piped: path, name, size.
fn path_cols(r: &report::PathRef) -> Vec<String> {
    vec![r.path.clone(), r.name.clone(), r.size_bytes.to_string()]
}

fn pad(s: &str, width: usize) -> String {
    let w = s.width();
    if w >= width {
        s.to_string()
    } else {
        format!("{s}{}", " ".repeat(width - w))
    }
}

fn rpad(s: &str, width: usize) -> String {
    let w = s.width();
    if w >= width {
        s.to_string()
    } else {
        format!("{}{s}", " ".repeat(width - w))
    }
}

/// A one-line meter: kept by one kind of root, shared, garbage.
pub fn meter(p: &Painter, only: u64, shared: u64, garbage: u64, width: usize) -> String {
    let total = (only + shared + garbage).max(1);
    let mut cells = [
        (only as u128 * width as u128 / total as u128) as usize,
        (shared as u128 * width as u128 / total as u128) as usize,
        (garbage as u128 * width as u128 / total as u128) as usize,
    ];
    // Give every non-empty part at least one cell, then fix rounding.
    for (i, v) in [only, shared, garbage].iter().enumerate() {
        if *v > 0 && cells[i] == 0 {
            cells[i] = 1;
        }
    }
    while cells.iter().sum::<usize>() > width {
        let i = (0..3).max_by_key(|&i| cells[i]).unwrap();
        cells[i] -= 1;
    }
    while cells.iter().sum::<usize>() < width {
        let i = (0..3).max_by_key(|&i| [only, shared, garbage][i]).unwrap();
        cells[i] += 1;
    }
    // As the app's store bar: solid in colour; without, the map's fills,
    // so the three parts stay apart.
    let fill = |i: usize| match p.color {
        true => "█",
        false => crate::style::FILLS[i],
    };
    format!(
        "{}{}{}",
        p.paint(Token::Live, fill(0).repeat(cells[0])),
        p.paint(Token::Shared, fill(1).repeat(cells[1])),
        p.paint(Token::Garbage, fill(2).repeat(cells[2])),
    )
}

/// Commands, a line each, then the note they share once (as
/// `commands::said_once` decides).
fn say_commands<'a>(
    o: &mut String,
    p: &Painter,
    indent: &str,
    cs: impl IntoIterator<Item = &'a Shown>,
) {
    let (each, shared) = trek_core::commands::said_once(cs);
    for (s, note) in each {
        let _ = writeln!(o, "{indent}{}", shown(p, s, note));
    }
    if let Some(n) = shared {
        let _ = writeln!(o, "{indent}{}", p.paint(Token::Muted, format!("({n})")));
    }
}

fn shown(p: &Painter, s: &Shown, note: Option<&str>) -> String {
    match (&s.command, note) {
        (Some(c), Some(n)) => format!(
            "{}  {}",
            p.paint(Token::Muted, format!("$ {c}")),
            p.paint(Token::Muted, format!("({n})"))
        ),
        (Some(c), None) => p.paint(Token::Muted, format!("$ {c}")),
        (None, Some(n)) => p.paint(Token::Muted, n),
        (None, None) => String::new(),
    }
}

fn platform(l: &Loaded) -> String {
    let os = report::os_name(l);
    let nix = l
        .system
        .nix_version
        .as_deref()
        .map(|v| format!("Nix {v}"))
        .unwrap_or_else(|| "Nix ?".into());
    let source = match l.snapshot.source {
        Some(trek_core::store::Source::Database) => "read from the database",
        Some(trek_core::store::Source::NixCommand) => "read with the nix command (slow mode)",
        None => "",
    };
    // As the app's header says it, all the time: "your" profile is root's,
    // and nothing is kept for next time.
    let root = match l.system.is_root {
        true => " · running as root",
        false => "",
    };
    format!("{os} · {nix} · {source}{root}")
}

/// Names for a list's rows: one that two rows share gets the start of its
/// hash, so no two rows read the same.
fn apart<'a>(rows: impl Iterator<Item = (&'a str, &'a str)> + Clone) -> Vec<String> {
    let names: Vec<&str> = rows.clone().map(|(name, _)| name).collect();
    rows.zip(trek_core::store::shared_names(&names))
        .map(|((name, path), twin)| {
            let hash = trek_core::store::in_store(path).map(trek_core::store::hash_start);
            trek_core::store::twin_label(name, hash.filter(|h| twin && !h.is_empty()))
        })
        .collect()
}

pub fn status(l: &Loaded, p: &Painter, plain: bool) -> String {
    let st = report::status(l);
    let mut o = String::new();
    if plain {
        // The JSON's fields, by their dotted names, in its order; a line
        // per entry of a list. Without the roots, only the store's size.
        let s = &st.store;
        field(&mut o, "store.paths", &[s.paths.to_string()]);
        field(&mut o, "store.bytes", &[s.bytes.to_string()]);
        // What the machine is, and where each part was read from: last,
        // so the lines before keep their places.
        let about = |o: &mut String| {
            dotted(o, "system", &st.system);
            dotted(o, "provenance", &st.provenance);
        };
        if l.roots_error.is_some() {
            about(&mut o);
            return o;
        }
        for (k, v) in [
            ("live_paths", s.live_paths as u64),
            ("live_bytes", s.live_bytes),
            ("garbage_paths", s.garbage_paths as u64),
            ("garbage_bytes", s.garbage_bytes),
            ("shared_paths", s.shared_paths as u64),
            ("shared_bytes", s.shared_bytes),
        ] {
            field(&mut o, &format!("store.{k}"), &[v.to_string()]);
        }
        for b in &st.breakdown {
            let cols = [
                b.bucket.to_string(),
                col(&b.category),
                b.bytes.to_string(),
                b.paths.to_string(),
                col(&b.roots),
                b.label.clone(),
                b.freed_by.to_string(),
            ];
            field(&mut o, "breakdown", &cols);
        }
        if let Some(g) = &st.system_generation {
            field(&mut o, "system_generation.current", &[col(&g.current)]);
            field(&mut o, "system_generation.booted", &[col(&g.booted)]);
            field(&mut o, "system_generation.profile", &[col(&g.profile)]);
            field(&mut o, "system_generation.release", &[col(&g.release)]);
            let pending = g.reboot_pending.to_string();
            field(&mut o, "system_generation.reboot_pending", &[pending]);
            let switched = g.switched_since_boot.to_string();
            field(&mut o, "system_generation.switched_since_boot", &[switched]);
        }
        field(&mut o, "roots.total", &[st.roots.total.to_string()]);
        field(&mut o, "roots.hidden", &[st.roots.hidden.to_string()]);
        field(
            &mut o,
            "roots.unresolved",
            &[st.roots.unresolved.to_string()],
        );
        // Each with its kind first, then its fields in order.
        for w in &st.warnings {
            field(&mut o, "warnings", &object_cols(w));
        }
        for x in &st.limits {
            field(&mut o, "limits", &object_cols(x));
        }
        about(&mut o);
        return o;
    }

    let h = |s: &str| p.paint(Token::Heading, s);
    if let Some(e) = &l.roots_error {
        let (size, n) = (
            bytes(st.store.bytes),
            plural(st.store.paths as u64, "path", "paths"),
        );
        let _ = writeln!(o, "{}  {} in {n}", h("STORE"), h(&size));
        let _ = writeln!(o);
        let s = "could not read GC roots, so there's no telling what is garbage:";
        let _ = writeln!(o, "{} {s}", p.paint(Token::Warn, "▲"));
        let _ = writeln!(o, "  {e}");
        return o;
    }
    let _ = writeln!(
        o,
        "{}  {}",
        h("nix-trek"),
        p.paint(Token::Muted, platform(l))
    );
    let _ = writeln!(o);
    let s = &st.store;
    let only: u64 = st
        .breakdown
        .iter()
        .filter(|b| b.bucket == "only")
        .map(|b| b.bytes)
        .sum();
    let _ = writeln!(
        o,
        "{}  {} in {}",
        h("STORE"),
        h(&bytes(s.bytes)),
        plural(s.paths as u64, "path", "paths")
    );
    let _ = writeln!(
        o,
        "       {}  {} {} · {}",
        meter(p, only, s.shared_bytes, s.garbage_bytes, 32),
        p.paint(Token::Live, format!("kept {}", bytes(s.live_bytes))),
        p.paint(Token::Shared, format!("({} shared)", bytes(s.shared_bytes))),
        p.paint(
            Token::Garbage,
            format!("garbage {}", bytes(s.garbage_bytes))
        ),
    );
    let _ = writeln!(o);

    let _ = writeln!(
        o,
        "{}  {}",
        h("WHERE THE SPACE IS"),
        p.paint(Token::Muted, format!("adds up to {}", bytes(s.bytes)))
    );
    let label_w = st
        .breakdown
        .iter()
        .map(|b| b.label.width() + if b.bucket == "only" { 2 } else { 0 })
        .max()
        .unwrap_or(10)
        + 2;
    let _ = writeln!(o, "  {}", p.paint(Token::Muted, "kept by one kind of root"));
    for b in &st.breakdown {
        let (indent, label_w) = if b.bucket == "only" {
            ("  ", label_w - 2)
        } else {
            ("", label_w)
        };
        let tok = match b.bucket {
            "only" => Token::Live,
            "shared" => Token::Shared,
            _ => Token::Garbage,
        };
        let mut extra = match b.roots {
            Some(r) => plural(r as u64, "root", "roots"),
            None => String::new(),
        };
        // The one bucket nothing on the page can let go: say what does.
        if b.category == Some(Category::RunningPrograms) && b.bytes > 0 {
            extra.push_str(" · a reboot frees it");
        }
        // Painted only when there is something: colour around nothing
        // would leave the line's end padded.
        let extra = match extra.is_empty() {
            true => extra,
            false => format!("  {}", p.paint(Token::Muted, extra)),
        };
        let line = format!(
            "  {indent}{} {}{}  {}{extra}",
            p.paint(tok, "■"),
            pad(&b.label, label_w),
            rpad(&bytes(b.bytes), 9),
            rpad(&plural(b.paths as u64, "path", "paths"), 13),
        );
        let _ = writeln!(o, "{}", line.trim_end());
    }
    let _ = writeln!(o);

    if let Some(g) = &st.system_generation {
        let gen_no = |n: Option<u32>| n.map(|n| n.to_string()).unwrap_or_else(|| "?".into());
        // After `nixos-rebuild boot`, the profile waits for a restart.
        let next = g.profile.filter(|&n| Some(n) != g.current);
        let mut line = if g.reboot_pending {
            format!(
                "generation {} running · booted {} · {}",
                gen_no(g.current),
                gen_no(g.booted),
                p.paint(Token::Warn, "reboot to finish switching")
            )
        } else if g.switched_since_boot && next.is_none() {
            format!(
                "generation {} running · booted {} · same kernel, kernel parameters and boot files, no reboot needed",
                gen_no(g.current),
                gen_no(g.booted)
            )
        } else if g.switched_since_boot {
            format!(
                "generation {} running · booted {}",
                gen_no(g.current),
                gen_no(g.booted)
            )
        } else {
            format!("generation {} running and booted", gen_no(g.current))
        };
        if let Some(n) = next {
            let s = format!("generation {n} starts at the next restart");
            line.push_str(&format!(" · {}", p.paint(Token::Warn, &s)));
        }
        let _ = writeln!(o, "{}  {}", h("SYSTEM"), line);
    }
    let mut roots_line = plural(st.roots.total as u64, "root", "roots");
    if st.roots.hidden > 0 {
        let sudo = match l.can_name_programs() {
            true => format!(" {}", p.paint(Token::Muted, "(--sudo names them)")),
            false => String::new(),
        };
        roots_line.push_str(&format!(
            " · {} in use right now, by programs Nix doesn't name{sudo}",
            count(st.roots.hidden as u64),
        ));
    }
    let _ = writeln!(o, "{}   {}", h("ROOTS"), roots_line);

    for w in &st.warnings {
        let _ = writeln!(o);
        match w {
            Warning::RootsUnavailable { error } => {
                let _ = writeln!(
                    o,
                    "{} could not read GC roots, so nothing above can be trusted:",
                    p.paint(Token::Warn, "▲")
                );
                let _ = writeln!(o, "  {error}");
            }
            Warning::GcAvailable { bytes: b, paths } => {
                let _ = writeln!(
                    o,
                    "{} a cleanup would free {} ({}){}",
                    p.paint(Token::Warn, "▲"),
                    bytes(*b),
                    plural(*paths as u64, "path", "paths"),
                    match (l.system.menu_behind, l.keeps_open_shells()) {
                        (true, _) =>
                            "; the boot menu's old entries may still start from some of it",
                        (false, true) => "; nothing in use would be lost",
                        (false, false) => "",
                    }
                );
                say_commands(&mut o, p, "  ", &st.commands);
            }
            Warning::RebootPending { .. } => {
                let _ = writeln!(
                    o,
                    "{} reboot pending: the running system's kernel, its parameters or boot files differ from the booted one's",
                    p.paint(Token::Warn, "▲")
                );
            }
        }
    }
    let limits = report::limits(l);
    if !limits.is_empty() {
        let _ = writeln!(o);
        let _ = writeln!(o, "{}", h("LIMITS"));
        for lim in &limits {
            let _ = writeln!(o, "  · {}", limit_text(lim));
        }
    }
    o
}

/// "3 running-program roots hidden".
pub fn hidden_roots(n: usize) -> String {
    let n = plural(n as u64, "running-program root", "running-program roots");
    format!("{n} hidden")
}

pub fn limit_text(l: &Limit) -> String {
    match l {
        Limit::HiddenRoots { count: c, fix } => format!("{}: {fix}", hidden_roots(*c)),
        Limit::SlowMode { reason } => format!("slow mode, using the nix command: {reason}"),
        Limit::NixCommandDisabled { fix } => format!("nix-command is not enabled: {fix}"),
        Limit::HardLinks { detail } => detail.to_string(),
        Limit::NoDerivationOutputs { detail } => detail.to_string(),
        Limit::SettingsUnread { detail } => detail.clone(),
    }
}

pub fn roots(l: &Loaded, p: &Painter, plain: bool) -> String {
    let a = &l.analysis;
    let mut o = String::new();
    if plain {
        for (i, h) in a.holders.iter().enumerate() {
            let _ = writeln!(
                o,
                "{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
                h.frees_alone_bytes,
                h.closure_bytes,
                col(&h.category),
                l.snapshot.full_path(h.target),
                report::describe_holder(l, i),
                h.shares_bytes,
                h.recipes_bytes,
                h.recipes,
                report::holder_frees_nothing(l, i).unwrap_or_default()
            );
        }
        return o;
    }
    let _ = writeln!(
        o,
        "{}  {}",
        p.paint(Token::Heading, "GC ROOTS"),
        p.paint(
            Token::Muted,
            format!(
                "{} holding {} paths · biggest first",
                plural(l.roots.len() as u64, "link", "links"),
                count(a.holders.len() as u64)
            )
        )
    );
    let _ = writeln!(
        o,
        "{}",
        p.paint(
            Token::Muted,
            format!(
                "{}  {}  {}  {}",
                rpad("frees alone", 11),
                rpad("with deps", 9),
                rpad("with others", 11),
                "root"
            )
        )
    );
    for cat in Category::ALL {
        let hs: Vec<usize> = (0..a.holders.len())
            .filter(|&i| a.holders[i].category == cat)
            .collect();
        if hs.is_empty() {
            continue;
        }
        let _ = writeln!(o);
        let _ = writeln!(o, "{}", p.paint(Token::Heading, cat.label()));
        let line = |o: &mut String, i: usize| {
            let h = &a.holders[i];
            let desc = report::describe_holder(l, i);
            let current = h.roots.iter().any(|&r| l.roots[r].current);
            let tok = holder_token(current, h.held_elsewhere);
            // gc keeps its recipes with it: why it can free more than
            // "with deps".
            let recipes = match h.recipes_bytes {
                0 => String::new(),
                // How many, as the app's "(36 paths, 1,601 recipes)".
                b => p.paint(
                    Token::Muted,
                    match h.recipes {
                        0 => format!("  {} of it recipes", bytes(b)),
                        n => format!(
                            "  {} of it {}",
                            bytes(b),
                            plural(n as u64, "recipe", "recipes")
                        ),
                    },
                ),
            };
            // Another root at this very path: name it, it's what to remove too.
            let same = report::also_links(l, i);
            let note = if !same.is_empty() {
                let who: Vec<String> = same.iter().map(|a| a.description.clone()).collect();
                p.paint(
                    Token::Muted,
                    format!("  same path as {}", trek_core::format::and_list(&who)),
                )
            } else if let Some(why) = report::holder_frees_nothing(l, i) {
                // As the app's frees page: what keeps it instead.
                p.paint(Token::Muted, format!("  {why}"))
            } else if h.roots.len() > 1 {
                p.paint(
                    Token::Muted,
                    format!(
                        "  {} links: removing one alone frees nothing",
                        h.roots.len()
                    ),
                )
            } else {
                String::new()
            };
            let _ = writeln!(
                o,
                "{}  {}  {}  {} {}{}{}",
                rpad(&bytes(h.frees_alone_bytes), 11),
                rpad(&bytes(h.closure_bytes), 9),
                rpad(&bytes(h.shares_bytes), 11),
                p.paint(tok, h.shape(&l.roots).mark()),
                desc,
                recipes,
                note
            );
        };
        if cat != Category::RunningPrograms {
            for &i in &hs {
                line(&mut o, i);
            }
            continue;
        }
        // As the app: one at a time most free nothing; what they share,
        // they free together, once they stop.
        if let Some(st) = a.categories.iter().find(|st| st.category == cat) {
            let said = report::running_together(st.only_bytes);
            let _ = writeln!(o, "{}", p.paint(Token::Muted, said));
        }
        for (title, list) in report::running_split(l, &hs) {
            let _ = writeln!(o, "{}", p.paint(Token::Muted, title));
            for i in list {
                line(&mut o, i);
            }
        }
    }
    // A running program's: Nix keeps what it is building or fetching before
    // it is in the store.
    for s in report::unresolved_said(l) {
        let _ = writeln!(o, "\n{}", p.paint(Token::Muted, s));
    }
    let _ = writeln!(o);
    let _ = writeln!(o, "{}", p.paint(Token::Muted, "frees alone: what a cleanup could delete if that root's links were removed. Shared space is credited to no single root."));
    say_commands(&mut o, p, "", &report::roots_commands());
    o
}

/// What matches: in the store, and in nixpkgs.
pub fn find(doc: &report::FindDoc, p: &Painter, plain: bool) -> String {
    let mut o = String::new();
    if plain {
        for s in &doc.store {
            let (p, kept_by) = (&s.path, s.kept_by.as_deref().unwrap_or_default());
            let kinds: Vec<String> = kept_by.iter().map(col).collect();
            let kinds = kinds.join(",");
            let _ = writeln!(
                o,
                "store\t{}\t{}\t{}\t{kinds}",
                p.name, p.path, p.size_bytes
            );
        }
        for f in &doc.packages {
            let _ = writeln!(
                o,
                "nixpkgs\t{}\t{}\t{}\t{}",
                f.attr,
                f.version,
                f.command.as_deref().unwrap_or_default(),
                one_line(&f.description)
            );
        }
        return o;
    }
    let head = |o: &mut String, title: &str, n: usize, more: &str| {
        let n = plural(n as u64, "result", "results");
        let _ = writeln!(
            o,
            "{}  {}",
            p.paint(Token::Heading, title),
            p.paint(Token::Muted, format!("{n}{more}"))
        );
    };
    let more = |o: &mut String, shown: usize, total: usize| {
        if total > shown {
            let s = format!("  … and {} more", count((total - shown) as u64));
            let _ = writeln!(o, "{}", p.paint(Token::Muted, s));
        }
    };
    head(&mut o, "in your store", doc.store_total, "");
    // Two of one name told apart by their hashes, as everywhere; each
    // one's state in words after it.
    let listed = &doc.store[..doc.store.len().min(8)];
    let names = apart(
        listed
            .iter()
            .map(|s| (s.path.name.as_str(), s.path.path.as_str())),
    );
    let w = names.iter().map(|n| n.width()).max().unwrap_or(0).min(48);
    for (s, name) in listed.iter().zip(&names) {
        // Among what you were looking for, it isn't that.
        let recipe = match trek_core::store::is_derivation(&s.path.path) {
            true => p.paint(Token::Muted, "  recipe"),
            false => String::new(),
        };
        let state = match &s.kept_by {
            Some(k) => format!("  {}", p.paint(state_token(k), report::state_words(k))),
            None => String::new(),
        };
        let size = rpad(&bytes(s.path.size_bytes), 9);
        let name = pad(&ellipsize(name, w), w);
        let line = format!("  {size}  {name}{recipe}{state}");
        let _ = writeln!(o, "{}", line.trim_end());
    }
    more(&mut o, doc.store.len().min(8), doc.store_total);
    o.push('\n');
    let Some(list) = &doc.list else {
        let _ = writeln!(o, "{}", p.paint(Token::Heading, "all of nixpkgs"));
        let _ = writeln!(
            o,
            "  not searched, with no list of it here: nix-trek find --update gets it ({})",
            trek_core::nixpkgs::DOWNLOAD
        );
        return o;
    };
    let when = ago(trek_core::load::now().saturating_sub(list.checked_at));
    let from = format!(", {} as of {when}", list.channel);
    head(&mut o, "all of nixpkgs", doc.packages_total, &from);
    let shown = doc.packages.iter().take(12);
    let label = |f: &report::FindPackage| format!("{} {}", f.attr, f.version);
    let w = shown.clone().map(|f| label(f).width()).max().unwrap_or(0);
    for f in shown {
        let why = match &f.command {
            Some(c) => format!("has the command {c}"),
            None => f.description.clone(),
        };
        // What would stop it, where "in your store" goes when it's here.
        let refused = f.warnings.iter().find(|w| w.refused);
        // In its state's colour: kept by one kind of root, or shared.
        let state = match f.kept_by.as_deref().unwrap_or_default().len() {
            0 | 1 => Token::Live,
            _ => Token::Shared,
        };
        let tag = match (f.here == Some(true), refused) {
            (true, _) => p.paint(state, "  (in your store)"),
            (false, Some(w)) => p.paint(Token::Warn, format!("  ▲ {}", w.tag)),
            (false, None) => String::new(),
        };
        let _ = writeln!(
            o,
            "  {}  {}{tag}",
            pad(&label(f), w),
            p.paint(Token::Muted, cut_words(&why, 70)),
        );
    }
    more(&mut o, doc.packages.len().min(12), doc.packages_total);
    if let Some(f) = doc.packages.first() {
        let _ = writeln!(
            o,
            "\n{}",
            p.paint(Token::Heading, format!("to get {}", f.attr))
        );
        for w in &f.warnings {
            let _ = writeln!(o, "  {}", p.paint(Token::Warn, format!("▲ {}", w.said)));
        }
        for i in &f.install {
            let _ = writeln!(o, "  {}", p.paint(Token::Muted, &i.how));
            let _ = writeln!(o, "    {}", i.command);
        }
    }
    if list.stale {
        let s = "\nThis list is getting old: nix-trek find --update";
        let _ = writeln!(o, "{}", p.paint(Token::Warn, s));
    }
    o
}

/// Piped, for stderr: a list cut short, which the lines can't say. The
/// JSON has the totals; the text says "… and n more".
pub fn find_notes(doc: &report::FindDoc) -> Vec<String> {
    let cut = |listed: usize, total: usize, where_: &str| {
        (total > listed).then(|| {
            format!(
                "the first {listed} of {} matches in {where_} are listed; more words narrow it",
                count(total as u64)
            )
        })
    };
    [
        cut(doc.store.len(), doc.store_total, "your store"),
        cut(doc.packages.len(), doc.packages_total, "nixpkgs"),
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// What an update would change.
pub fn preview(doc: &report::PreviewDoc, p: &Painter, plain: bool) -> String {
    let mut o = String::new();
    if plain {
        // First, always, what it comes to: empty when nothing was
        // previewed (stderr says why: you have the latest, say).
        let _ = writeln!(o, "{}\t\t\toutcome", col(&doc.outcome));
        if let Some(preview) = &doc.preview {
            for c in &preview.changes {
                let (old, new) = plain_versions(c);
                let yours = match c.yours {
                    Some(true) => "yours",
                    Some(false) => "nixos",
                    None => "",
                };
                // What only a package of yours needs is yours.
                let yours = match c.dependency && c.yours != Some(true) {
                    true => "dependency",
                    false => yours,
                };
                // Its own version stayed: the versions are what's inside it.
                let yours = match &c.via {
                    Some(via) => format!("{yours} via {via}").trim_start().to_string(),
                    None => yours.to_string(),
                };
                let _ = writeln!(o, "{}\t{old}\t{new}\t{yours}{}", c.name, sizes(c));
            }
            for s in preview.rebuild.iter().flat_map(|r| &r.pieces) {
                let _ = writeln!(o, "{}", plain_piece(s));
            }
            if let Some((old, new)) = &preview.kernel {
                let _ = writeln!(o, "kernel\t{old}\t{new}\tkernel");
            }
            // An input updated: when its commit was made, before and after.
            for m in &preview.inputs {
                let when = |t: Option<u64>| t.map(|t| t.to_string()).unwrap_or_default();
                let _ = writeln!(o, "{}\t{}\t{}\tinput", m.name, when(m.from), when(m.to));
            }
            if preview.outcome() == Outcome::Unnamed {
                let _ = writeln!(o, "{UNNAMED}\t\t\tother");
            }
            for (kind, said) in [
                ("warning", &preview.warnings),
                ("problem", &preview.problems),
            ] {
                for s in said {
                    let _ = writeln!(o, "{}\t\t\t{kind}", one_line(s));
                }
            }
            if let Some(c) = &doc.cost {
                let _ = writeln!(o, "download_bytes\t\t{}\tcost", c.download_bytes);
                let _ = writeln!(o, "disk_bytes\t\t{}\tcost", c.disk_bytes);
                if let Some(a) = c.after_cleanup_bytes {
                    let _ = writeln!(o, "after_cleanup_bytes\t\t{a}\tcost");
                }
                if c.old_kept_bytes > 0 {
                    let by: Vec<String> = c.old_kept_by.iter().map(col).collect();
                    let _ = writeln!(
                        o,
                        "old_kept_bytes\t{}\t{}\tcost",
                        by.join(","),
                        c.old_kept_bytes
                    );
                }
                for n in &c.compile {
                    let _ = writeln!(o, "{n}\t\t\tcompile");
                }
                for n in &c.sources {
                    let _ = writeln!(o, "{n}\t\t\tsource");
                }
                // Made whole, the preview's own lines say these; and
                // those it names already, it says once.
                for (_, c) in c.beyond(preview) {
                    let (old, new) = plain_versions(c);
                    let kind = match c.yours {
                        Some(true) => "yours",
                        _ => "dependency",
                    };
                    let _ = writeln!(o, "{}\t{old}\t{new}\t{kind}", c.name);
                }
            }
            plain_brought_rebuilt_more(
                &mut o,
                &preview.changes,
                &preview.rebuilt_names,
                &preview.rebuilt_sizes,
                &preview.more,
            );
            let (b, a) = (preview.closure_bytes_before, preview.closure_bytes_after);
            plain_closure(&mut o, b, a);
            for n in &preview.unsized_built {
                let _ = writeln!(o, "{}\t\t\tunsized_built", one_line(n));
            }
            for n in &preview.unsized_fetched {
                let _ = writeln!(o, "{}\t\t\tunsized_fetched", one_line(n));
            }
        }
        // Last: the channel, when only the version said it (stderr says
        // why).
        let h = &doc.check.have;
        if let Some(c) = h.channel.as_ref().filter(|_| h.channel_guessed) {
            let _ = writeln!(o, "{c}\t\t\tchannel_guessed");
        }
        return o;
    }
    let rebuild = doc.preview.as_ref().and_then(|p| p.rebuild.as_ref());
    let h = &doc.check.have;
    let mut have: Vec<String> = Vec::new();
    have.extend(
        h.channel
            .clone()
            .or(h.input.as_ref().map(|i| i.url.clone())),
    );
    have.extend(h.revision.as_ref().map(|r| r.chars().take(12).collect()));
    if rebuild.is_none() {
        let what = p.paint(Token::Heading, "your nixpkgs");
        let _ = writeln!(o, "{what}  {}\n", have.join(" · "));
    }
    for (t, mark, s) in standing(doc) {
        let s = format!("{mark}{s}");
        let _ = writeln!(o, "{}", t.map_or_else(|| s.clone(), |t| p.paint(t, &s)));
    }
    let (Some(name), Some(preview)) = (&doc.previewed, &doc.preview) else {
        return o;
    };
    let running = rebuild.is_some_and(|r| r.applied == Some(true));
    match preview.outcome() {
        // No count: what would change can't be told of a config that
        // wouldn't build.
        Outcome::WouldNotBuild => {
            let s = format!("▲ {}", preview.would_not_build());
            let _ = writeln!(o, "{}", p.paint(Token::Warn, s));
            for s in &preview.problems {
                let _ = writeln!(o, "{}", p.paint(Token::Warn, format!("  {s}")));
            }
        }
        Outcome::Nothing if running => {
            let s = "✓ you're running what your config says: a rebuild would change nothing";
            let _ = writeln!(o, "{}", p.paint(Token::Live, s));
        }
        Outcome::Unnamed => {
            let s = format!("with a rebuild, {UNNAMED}: a user, a group or a startup script, say");
            let _ = writeln!(o, "{}", p.paint(Token::Heading, s));
        }
        Outcome::Nothing | Outcome::Listed => {
            let n = plural(preview.changes.len() as u64, "package", "packages");
            let s = match rebuild {
                Some(_) => format!("with a rebuild, {n} would change"),
                None => format!("with {name}, {n} would change"),
            };
            let _ = writeln!(o, "{}", p.paint(Token::Heading, s));
        }
    }
    if let Some(c) = &doc.cost {
        let free = c.free_bytes.map(|f| format!(" ({} free)", bytes(f)));
        let after = c.after_cleanup_bytes.filter(|a| *a < c.disk_bytes);
        let after = after.map(|a| match a {
            0 => ", no more than now once old generations go".to_string(),
            _ => format!(", about {} more than now once old generations go", bytes(a)),
        });
        let _ = writeln!(
            o,
            "it would take a download of {}, and {} on disk{}{}",
            bytes(c.download_bytes),
            bytes(c.disk_bytes),
            after.unwrap_or_default(),
            free.unwrap_or_default()
        );
        if c.old_kept_bytes > 0 && c.after_cleanup_bytes.is_some_and(|a| a < c.disk_bytes) {
            let s = format!(
                "{} of the old versions stay: {} keep them too",
                bytes(c.old_kept_bytes),
                c.old_kept_words()
            );
            let _ = writeln!(o, "{}", p.paint(Token::Muted, s));
        }
        if !c.sources.is_empty() {
            let n = plural(c.sources.len() as u64, "file", "files");
            let s = format!(
                "plus {n} from elsewhere, size unknown: {}",
                c.sources.join(", ")
            );
            let _ = writeln!(o, "{s}");
        }
        if !c.fits() {
            let _ = writeln!(o, "{}", p.paint(Token::Warn, "▲ there isn't room for it"));
        }
        for n in &c.compile {
            let s = format!("▲ {n} would be compiled here: no cache has it ready-made");
            let _ = writeln!(o, "{}", p.paint(Token::Warn, s));
        }
        // Made whole, the preview lists these itself, under its packages.
        let more: Vec<_> = c.beyond(preview).into_iter().map(|(_, u)| u).collect();
        if !more.is_empty() {
            let w = more
                .iter()
                .map(|c| c.name.width())
                .max()
                .unwrap_or(0)
                .min(32);
            let (yours, rest): (Vec<_>, Vec<_>) =
                more.into_iter().partition(|u| u.yours == Some(true));
            for (title, list) in [("your packages", yours), ("everything else", rest)] {
                if list.is_empty() {
                    continue;
                }
                let _ = writeln!(o, "{}", p.paint(Token::Muted, title));
                for u in list {
                    let _ = writeln!(o, "{}", change_line(u, p, w));
                }
            }
        }
        if c.rebuilt > 0 && c.whole.is_none() {
            let n = plural(c.rebuilt as u64, "package", "packages");
            let _ = writeln!(
                o,
                "{}",
                p.paint(
                    Token::Muted,
                    format!("and {n} at the version you have, rebuilt")
                )
            );
        }
    }
    if let Some(s) = preview.closure_words() {
        let _ = writeln!(o, "{}", p.paint(Token::Muted, s));
    }
    let w = preview.changes.iter().map(|c| c.name.width()).max();
    let w = w.unwrap_or(0).min(32);
    for (yours, title) in [
        (Some(true), "your system config"),
        (Some(false), "came with NixOS"),
        (
            None,
            match rebuild {
                Some(_) => "not in your config any more",
                None => "new, or not known to be yours",
            },
        ),
    ] {
        let mut all = preview
            .changes
            .iter()
            .filter(|c| c.yours == yours && (!c.dependency || yours == Some(true)))
            .peekable();
        let known = preview.changes.iter().any(|c| c.yours.is_some());
        if all.peek().is_some() && known {
            let _ = writeln!(o, "{}", p.paint(Token::Muted, title));
        }
        for c in all {
            change_and_brought(&mut o, c, p, w);
        }
    }
    // What the packages need, at any depth, once the cost made it whole.
    let under: Vec<_> = (preview.changes.iter())
        .filter(|c| c.dependency && c.yours != Some(true))
        .collect();
    if !under.is_empty() {
        let _ = writeln!(o, "{}", p.paint(Token::Muted, "everything else"));
        for c in under {
            change_and_brought(&mut o, c, p, w);
        }
    }
    let rebuilt = (
        preview.rebuilt,
        preview.rebuilt_bytes,
        &preview.rebuilt_names[..],
    );
    rebuilt_and_more(&mut o, p, w, rebuilt, &preview.rebuilt_sizes, &preview.more);
    for (kind, title) in [
        (PieceKind::Service, "services"),
        (PieceKind::File, "files in /etc"),
    ] {
        let Some(r) = rebuild.filter(|r| r.of(kind).next().is_some()) else {
            continue;
        };
        let _ = writeln!(o, "{}", p.paint(Token::Muted, title));
        for (_, s) in r.of(kind) {
            let _ = writeln!(o, "{}", piece_line(s, p));
        }
    }
    for f in rebuild.iter().flat_map(|r| &r.unknown_to_git) {
        let s = format!("▲ Nix leaves out {f}: Git doesn't know it (git add)");
        let _ = writeln!(o, "{}", p.paint(Token::Warn, s));
    }
    if let Some(more) = rebuild.and_then(|r| r.unknown_to_git_more()) {
        let s = format!("▲ {more} (git status)");
        let _ = writeln!(o, "{}", p.paint(Token::Warn, s));
    }
    if !preview.inputs.is_empty() {
        let moved: Vec<String> = preview
            .inputs
            .iter()
            .map(|m| format!("{} ({})", m.name, m.newer()))
            .collect();
        let _ = writeln!(o, "inputs updated: {}", moved.join(", "));
    }
    if let Some((old, new)) = &preview.kernel {
        let s = format!("needs a restart: kernel {old} → {new}");
        let _ = writeln!(o, "{}", p.paint(Token::Warn, s));
    }
    for s in &preview.warnings {
        let _ = writeln!(
            o,
            "{}",
            p.paint(Token::Warn, format!("NixOS would warn: {s}"))
        );
    }
    o
}

/// Where you stand: your release ended, or you have the latest; and a
/// newer release that's out, unless it's the one previewed. A colour, a
/// mark for the screen, and the words.
fn standing(doc: &report::PreviewDoc) -> Vec<(Option<Token>, &'static str, String)> {
    let mut out = Vec::new();
    let check = &doc.check;
    if let Some(a) = check.assumed() {
        out.push((Some(Token::Warn), "▲ ", a));
    }
    if check.ended {
        out.push((
            Some(Token::Warn),
            "▲ ",
            "that release gets no more updates".into(),
        ));
    } else if check.latest == Some(true) {
        out.push((Some(Token::Live), "✓ ", "that's the latest".into()));
    }
    for u in &check.unreached {
        out.push((Some(Token::Warn), "▲ ", u.clone()));
    }
    let waiting = check.targets.iter().find(|t| t.kind == Kind::Release);
    if let Some(t) = waiting.filter(|t| Some(&t.name) != doc.previewed.as_ref()) {
        let name = t.name.replacen("nixos-", "NixOS ", 1);
        out.push((
            None,
            "",
            format!("{name} is out: nix-trek preview --release"),
        ));
    }
    out
}

const UNNAMED: &str = "something would change that nix-trek can't name";

/// What goes to stderr beside a preview: why there is none, and, piped,
/// what the columns can't say.
pub fn preview_notes(doc: &report::PreviewDoc, asked: Kind, plain: bool) -> Vec<String> {
    let mut out = Vec::new();
    let check = &doc.check;
    // Piped, the screen's words about where you stand go here too.
    let said = match plain {
        true => standing(doc),
        false => vec![],
    };
    let latest = asked == Kind::Latest && check.latest == Some(true);
    if doc.previewed.is_none() && (asked != Kind::Latest || plain) && !latest {
        out.push(
            match asked {
                Kind::Release | Kind::Unstable if !check.is_release() => {
                    "this looks ahead from a NixOS release, and you don't follow one"
                }
                Kind::Release => "there is no newer release",
                _ => "there is nothing to preview",
            }
            .into(),
        );
    }
    out.extend(said.into_iter().map(|(_, _, s)| s));
    let Some(preview) = doc.preview.as_ref().filter(|_| plain) else {
        return out;
    };
    out.extend(match preview.outcome() {
        Outcome::Nothing => Some("nothing would change".into()),
        Outcome::WouldNotBuild => Some("your config wouldn't build".into()),
        Outcome::Unnamed => Some(UNNAMED.into()),
        Outcome::Listed => None,
    });
    for f in preview.rebuild.iter().flat_map(|r| &r.unknown_to_git) {
        let add = commands::quote(f);
        out.push(format!(
            "Nix leaves out {f}: Git doesn't know it (git add {add})"
        ));
    }
    let more = preview
        .rebuild
        .as_ref()
        .and_then(|r| r.unknown_to_git_more());
    out.extend(more.map(|m| format!("{m} (git status)")));
    out
}

fn version(v: &Option<String>) -> &str {
    v.as_deref().unwrap_or_default()
}

/// A package's before and after as columns: one without a version is
/// "added" or "removed", as a service or file is, so the two differ.
fn plain_versions(c: &trek_core::update::Change) -> (&str, &str) {
    fn or<'a>(v: &'a str, word: &'a str) -> &'a str {
        if v.is_empty() { word } else { v }
    }
    match (&c.old, &c.new) {
        (None, Some(new)) => ("", or(new, "added")),
        (Some(old), None) => (or(old, "removed"), ""),
        (Some(old), Some(new)) if old.is_empty() && new.is_empty() => ("", "changed inside"),
        (old, new) => (version(old), version(new)),
    }
}

/// Text from Nix on one line of a column: no tabs or line breaks.
fn one_line(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn change_line(c: &trek_core::update::Change, p: &Painter, w: usize) -> String {
    let (old, new) = (version(&c.old), version(&c.new));
    let added = match (c.was_there, new.is_empty()) {
        (true, true) => "now yours".to_string(),
        (true, false) => format!("now yours, {new}"),
        (false, _) => new.to_string(),
    };
    let (mark, what) = match (&c.old, &c.new) {
        // Itself it stays: what's inside it changed.
        _ if c.via.is_some() => (
            p.paint(Token::Current, "~"),
            c.via_words().unwrap_or_default(),
        ),
        // On disk already: not new, only now yours.
        (None, _) if c.was_there => (p.paint(Token::Live, "•"), added),
        (None, _) => (p.paint(Token::Live, "+"), added),
        (_, None) => (p.paint(Token::Garbage, "−"), old.to_string()),
        _ if old.is_empty() && new.is_empty() => {
            (p.paint(Token::Current, "~"), "changed inside".to_string())
        }
        _ => (p.paint(Token::Current, "~"), format!("{old} → {new}")),
    };
    // What came or went with it, else how its size changed, as
    // diff-closures says it.
    let size = c.size_words();
    let what = match size {
        Some(size) if what.is_empty() => size,
        Some(size) => format!("{what}, {size}"),
        None => what,
    };
    let line = format!("  {mark} {}  {what}", pad(&ellipsize(&c.name, w), w));
    line.trim_end().to_string()
}

fn piece_line(s: &Piece, p: &Painter) -> String {
    let mark = match s.what {
        What::Added => p.paint(Token::Live, "+"),
        What::Removed => p.paint(Token::Garbage, "−"),
        What::Changed => p.paint(Token::Current, "~"),
    };
    format!("  {mark} {}", s.name)
}

/// A service or file as the columns of a package: name, before, after, kind.
fn plain_piece(s: &Piece) -> String {
    let (old, new) = match s.what {
        What::Added => ("", "added"),
        What::Removed => ("removed", ""),
        What::Changed => ("changed", "changed"),
    };
    let kind = match s.kind {
        PieceKind::Service => "service",
        PieceKind::File => "file",
    };
    format!("{}\t{old}\t{new}\t{kind}", s.name)
}

/// A change, then what came or went with it alone, each under it: a
/// terminal has no folds, so all of it. Compare and preview alike.
fn change_and_brought(o: &mut String, c: &trek_core::update::Change, p: &Painter, w: usize) {
    let _ = writeln!(o, "{}", change_line(c, p, w));
    if c.brought.is_empty() {
        return;
    }
    let n = c.brought.len();
    let total: u64 = c.brought.iter().filter_map(|b| b.bytes).sum();
    let said = match c.new {
        Some(_) => format!("{n} more it needs, {}", bytes(total)),
        None => format!("{n} it needed, gone with it, {}", bytes(total)),
    };
    let _ = writeln!(o, "      {}", p.paint(Token::Muted, said));
    for b in &c.brought {
        let _ = writeln!(o, "    {}", change_line(b, p, w));
    }
}

/// What was rebuilt at the same version, by name, and what has no version
/// (`more`): the rest of what `nix store diff-closures` lists.
fn rebuilt_and_more(
    o: &mut String,
    p: &Painter,
    w: usize,
    (rebuilt, rebuilt_bytes, names): (usize, u64, &[String]),
    sized: &[trek_core::update::Sized],
    more: &[trek_core::update::Change],
) {
    if rebuilt > 0 {
        let said = format!(
            "rebuilt at the same version: {}, {} new",
            plural(rebuilt as u64, "package", "packages"),
            bytes(rebuilt_bytes)
        );
        let _ = writeln!(o, "{}", p.paint(Token::Muted, said));
        // With how each one's size changed, where that's known.
        let sized = by_name(sized);
        let named: Vec<String> = (names.iter())
            .map(|n| match sized.get(n.as_str()) {
                Some(z) if z.bytes_before != z.bytes_after => {
                    format!(
                        "{n} {}",
                        trek_core::format::delta(z.bytes_before, z.bytes_after)
                    )
                }
                _ => n.clone(),
            })
            .collect();
        let _ = writeln!(o, "  {}", named.join(", "));
    }
    if !more.is_empty() {
        let said = trek_core::update::more_store_changes(more.len());
        let _ = writeln!(o, "{}", p.paint(Token::Muted, said));
        for c in more {
            let _ = writeln!(o, "{}", change_line(c, p, w));
        }
    }
}

/// The same, piped: a line each, of kind `brought by X`, `rebuilt`,
/// `store`.
fn plain_brought_rebuilt_more(
    o: &mut String,
    changes: &[trek_core::update::Change],
    names: &[String],
    sized: &[trek_core::update::Sized],
    more: &[trek_core::update::Change],
) {
    for c in changes {
        for b in &c.brought {
            let (old, new) = plain_versions(b);
            let (name, by) = (&b.name, &c.name);
            let _ = writeln!(o, "{name}\t{old}\t{new}\tbrought by {by}{}", sizes(b));
        }
    }
    let sized = by_name(sized);
    for n in names {
        let size = match sized.get(n.as_str()) {
            Some(z) => format!("\t{}\t{}", z.bytes_before, z.bytes_after),
            None => String::new(),
        };
        let _ = writeln!(o, "{n}\t\t\trebuilt{size}");
    }
    for c in more {
        let (old, new) = plain_versions(c);
        let _ = writeln!(o, "{}\t{old}\t{new}\tstore{}", c.name, sizes(c));
    }
}

/// Each rebuilt package's sizes, by its name: looked up once a name, and
/// an update can rebuild thousands.
fn by_name(sized: &[trek_core::update::Sized]) -> HashMap<&str, &trek_core::update::Sized> {
    // The first of a name, as a search would find.
    sized.iter().rev().map(|z| (z.name.as_str(), z)).collect()
}

/// Piped, after a change's kind: what its name takes before and after,
/// where that's known.
fn sizes(c: &trek_core::update::Change) -> String {
    match (c.bytes_before, c.bytes_after) {
        (Some(b), Some(a)) => format!("\t{b}\t{a}"),
        _ => String::new(),
    }
}

/// Piped, what the closures take in all: a line of kind `closure_bytes`.
fn plain_closure(o: &mut String, before: Option<u64>, after: Option<u64>) {
    if let (Some(b), Some(a)) = (before, after) {
        let _ = writeln!(o, "closure\t{b}\t{a}\tclosure_bytes");
    }
}

/// On a terminal, what the closures take in all.
fn closure_total(o: &mut String, p: &Painter, before: Option<u64>, after: Option<u64>) {
    if let Some(s) = trek_core::update::closure_words(before, after) {
        let _ = writeln!(o, "{}", p.paint(Token::Muted, s));
    }
}

/// What differs between two generations.
/// "system, from 6 to 7 (current)": what two generations are.
pub fn generations_title(doc: &report::CompareDoc) -> String {
    let one = |g: &report::GenerationDoc| match g.current {
        true => format!("{} (current)", g.generation),
        false => g.generation.to_string(),
    };
    let profile = doc.profile.as_deref().unwrap_or_default();
    format!("{profile}, from {} to {}", one(&doc.old), one(&doc.new))
}

/// What differs between two of anything, under `title`.
pub fn compare<S>(doc: &report::CompareDoc<S>, title: &str, p: &Painter, plain: bool) -> String {
    let mut o = String::new();
    if plain {
        for c in &doc.changes {
            let (old, new) = plain_versions(c);
            let kind = match (&c.via, c.dependency) {
                (Some(via), _) => format!("package via {via}"),
                (None, true) => "dependency".into(),
                (None, false) => "package".into(),
            };
            let _ = writeln!(o, "{}\t{old}\t{new}\t{kind}{}", c.name, sizes(c));
        }
        let (names, sized) = (&doc.rebuilt_names, &doc.rebuilt_sizes);
        plain_brought_rebuilt_more(&mut o, &doc.changes, names, sized, &doc.more);
        for s in &doc.pieces {
            let _ = writeln!(o, "{}", plain_piece(s));
        }
        if let Some((old, new)) = &doc.kernel {
            let _ = writeln!(o, "kernel\t{old}\t{new}\tkernel");
        }
        plain_closure(&mut o, doc.closure_bytes_before, doc.closure_bytes_after);
        return o;
    }
    let _ = writeln!(o, "{}", p.paint(Token::Heading, title));
    if doc.identical {
        let _ = writeln!(o, "{}", p.paint(Token::Live, "✓ exactly the same"));
        return o;
    }
    let nothing = doc.changes.is_empty() && doc.pieces.is_empty() && doc.kernel.is_none();
    if nothing && doc.profile.is_none() && doc.rebuilt == 0 && doc.more.is_empty() {
        let _ = writeln!(o, "{}", trek_core::compare::OWN_FILES.join(" "));
    } else if nothing {
        let _ = writeln!(o, "they differ, but in nothing nix-trek can name");
    }
    if let Some((old, new)) = &doc.kernel {
        let _ = writeln!(o, "the kernel: {old} → {new}");
    }
    closure_total(&mut o, p, doc.closure_bytes_before, doc.closure_bytes_after);
    let w = doc.changes.iter().map(|c| c.name.width()).max();
    let w = w.unwrap_or(0).min(32);
    let (under, here): (Vec<_>, Vec<_>) = doc.changes.iter().partition(|c| c.dependency);
    if !here.is_empty() {
        let _ = writeln!(o, "{}", p.paint(Token::Muted, "packages"));
    }
    for c in &here {
        change_and_brought(&mut o, c, p, w);
    }
    if !under.is_empty() {
        let _ = writeln!(o, "{}", p.paint(Token::Muted, "everything else"));
    }
    for c in &under {
        change_and_brought(&mut o, c, p, w);
    }
    let rebuilt = (doc.rebuilt, doc.rebuilt_bytes, &doc.rebuilt_names[..]);
    rebuilt_and_more(&mut o, p, w, rebuilt, &doc.rebuilt_sizes, &doc.more);
    for (kind, title) in [
        (PieceKind::Service, "services"),
        (PieceKind::File, "files in /etc"),
    ] {
        let mut all = doc.pieces.iter().filter(|s| s.kind == kind).peekable();
        if all.peek().is_some() {
            let _ = writeln!(o, "{}", p.paint(Token::Muted, title));
        }
        for s in all {
            let _ = writeln!(o, "{}", piece_line(s, p));
        }
    }
    o
}

/// What a flake is made from, as `config` prints it before the settings.
pub fn flake(f: &trek_core::inputs::Flake, p: &Painter) -> String {
    let mut o = String::new();
    use trek_core::inputs::Worry;
    let _ = writeln!(
        o,
        "{}",
        p.paint(Token::Heading, "what your flake is made from")
    );
    if let Some(problem) = &f.problem {
        let _ = writeln!(o, "  {problem}");
    }
    for i in &f.inputs {
        let mut about: Vec<String> = i.branch.iter().cloned().collect();
        let age = |d| trek_core::format::ago(trek_core::load::now().saturating_sub(d));
        about.extend(i.date.map(age));
        let mut about = about.join(" · ");
        if let Some(w) = i.worry {
            let w = match w {
                Worry::Ended => "  ▲ gets no more updates",
                Worry::Old => "  ▲ hasn't been updated for a while",
            };
            about.push_str(&p.paint(Token::Warn, w));
        }
        let _ = writeln!(o, "  {}  {about}", pad(&ellipsize(&i.name, 24), 24));
    }
    for c in &f.copies {
        let s = format!("  ▲ {} versions of {}", c.all.len(), c.what);
        let _ = writeln!(o, "{}", p.paint(Token::Warn, s));
        for line in c.all.iter().filter_map(|c| c.instead.as_ref()) {
            let _ = writeln!(o, "    to make do with yours: {line}");
        }
    }
    o.push('\n');
    o
}

/// What each file of your config sets.
pub fn config(doc: &report::ConfigDoc, p: &Painter, plain: bool) -> String {
    let c = &doc.config;
    let mut o = String::new();
    if let Some(f) = doc.flake.as_ref().filter(|_| !plain) {
        o.push_str(&flake(f, p));
    }
    let names = c.files.iter().flat_map(|f| &f.settings);
    let w = names.map(|s| s.name.width()).max().unwrap_or(0).min(48);
    for (i, f) in c.files.iter().enumerate() {
        if plain {
            for s in &f.settings {
                let line = s.line.map(|l| l.to_string()).unwrap_or_default();
                let idle = s.idle.as_ref().map(|i| i.short()).unwrap_or_default();
                // A plain list, by ", ": what's left out is said on stderr
                // (config_cut), not in it.
                let (name, value) = (&s.name, s.value.listed());
                let _ = writeln!(o, "{}\t{line}\t{name}\t{value}\t{idle}", f.name);
            }
            continue;
        }
        if i > 0 {
            o.push('\n');
        }
        let _ = writeln!(o, "{}", p.paint(Token::Heading, &f.name));
        for s in &f.settings {
            // A list as the app says it: its count once, then its things.
            let shown = match s.value.kind.as_str() {
                "list" => s.value.counted(),
                _ => s.value.short(),
            };
            let mut value = ellipsize(&shown, 60);
            match c.normally(s) {
                _ if s.idle.is_some() => {
                    let why = s.idle.as_ref().map(|i| i.short()).unwrap_or_default();
                    value.push_str(&p.paint(Token::Warn, format!("  ▲ {why}")));
                }
                Some(d) if d.short() != s.value.short() => {
                    let d = format!("  normally {}", ellipsize(&d.short(), 30));
                    value.push_str(&p.paint(Token::Muted, d));
                }
                _ => {}
            }
            // Whole: two settings cut in the middle can't be told apart.
            let _ = writeln!(o, "  {}  {value}", pad(&s.name, w));
        }
    }
    if plain {
        return o;
    }
    let (problem, missing) = config_notes(c);
    if let Some(s) = problem {
        let _ = writeln!(o, "{}", p.paint(Token::Warn, format!("\n▲ {s}")));
    }
    for s in missing {
        o.push('\n');
        let _ = writeln!(o, "{}", p.paint(Token::Muted, s));
    }
    o
}

/// What `config` can't show: why part of it can't be read, and each part
/// not shown. Below the text; piped, on stderr, as the columns can't say it.
pub fn config_notes(c: &trek_core::config::YourConfig) -> (Option<String>, Vec<String>) {
    let problem = (c.problem.as_ref()).map(|e| format!("part of your config can't be read: {e}"));
    let missing = c
        .missing
        .iter()
        .map(|m| format!("not shown: {}", m.describe()));
    (problem, missing.collect())
}

/// Piped, on stderr: each list setting Nix sent only the first of, as
/// the value column lists only those. On a terminal the value says it.
pub fn config_cut(c: &trek_core::config::YourConfig) -> Vec<String> {
    let settings = c
        .files
        .iter()
        .flat_map(|f| f.settings.iter().map(move |s| (f, s)));
    settings
        .filter(|(_, s)| s.value.left_out() > 0)
        .map(|(f, s)| {
            let (listed, left) = (s.value.items.len(), s.value.left_out());
            format!(
                "{} in {}: the first {} of {} listed",
                s.name,
                f.name,
                count(listed as u64),
                count((listed + left) as u64)
            )
        })
        .collect()
}

/// What a cleanup would do; `older_than` and `links` are what
/// `--older-than` and `--links` asked for.
pub fn cleanup(
    doc: &report::CleanupDoc,
    older_than: Option<u64>,
    links: bool,
    p: &Painter,
    plain: bool,
) -> String {
    let mut o = String::new();
    if plain {
        // The JSON's fields in its order; a line per entry of a list.
        let o = &mut o;
        field(o, "frees_bytes", &[doc.frees_bytes.to_string()]);
        field(o, "frees_paths", &[doc.frees_paths.to_string()]);
        for s in &doc.steps {
            let cols = [
                col(&s.kind),
                s.what.clone(),
                s.command.clone(),
                s.needs_sudo.to_string(),
            ];
            field(o, "steps", &cols);
        }
        field(o, "boot_menu_behind", &[doc.boot_menu_behind.to_string()]);
        field(o, "system_runs_from", &[col(&doc.system_runs_from)]);
        field(o, "finishes_stopped", &[doc.finishes_stopped.to_string()]);
        field(o, "open_shells_kept", &[doc.open_shells_kept.to_string()]);
        for g in &doc.generations {
            let cols = [
                g.profile.clone(),
                g.generation.to_string(),
                col(&g.created),
                g.frees_alone_bytes.to_string(),
                g.needs_sudo.to_string(),
                g.older.to_string(),
                g.selected.to_string(),
                col(&g.kept),
            ];
            field(o, "generations", &cols);
            // What deleting it loses: a line each, after its generation.
            let (who, n) = (g.profile.clone(), g.generation.to_string());
            for l in g.loses.iter().flat_map(|l| &l.packages) {
                let cols = [
                    who.clone(),
                    n.clone(),
                    "packages".into(),
                    l.name.clone(),
                    l.versions.join(", "),
                    l.kept.join(", "),
                ];
                field(o, "generations.loses", &cols);
            }
            for s in g.loses.iter().flat_map(|l| &l.settings) {
                let cols = [who.clone(), n.clone(), "settings".into(), s.clone()];
                field(o, "generations.loses", &cols);
            }
        }
        for pr in &doc.profiles {
            for d in &pr.deleted {
                let cols = [pr.profile.clone(), d.from.to_string(), d.to.to_string()];
                field(o, "profiles.deleted", &cols);
            }
            if let Some(c) = pr.remove_by_hand.as_ref().and_then(|s| s.command.clone()) {
                field(o, "profiles.remove_by_hand", &[pr.profile.clone(), c]);
            }
            for a in &pr.also {
                field(
                    o,
                    "profiles.also",
                    &[pr.profile.clone(), a.description.clone()],
                );
            }
        }
        for p in &doc.projects {
            let cols = [
                p.folder.clone(),
                p.links.join(" "),
                col(&p.made),
                p.frees_alone_bytes.to_string(),
                p.selected.to_string(),
            ];
            field(o, "projects", &cols);
        }
        return std::mem::take(o);
    }
    let going = doc.generations.iter().filter(|g| g.selected).count();
    let letting = doc.projects.iter().any(|p| p.selected);
    let menu = (doc.steps.iter()).any(|s| s.kind == trek_core::cleanup::StepKind::BootMenu);
    let deletes_nothing = doc.frees_paths == 0 && going == 0 && !letting;
    if deletes_nothing && !menu && !doc.finishes_stopped {
        let _ = writeln!(
            o,
            "{}",
            p.paint(Token::Heading, "Nothing to clean up: everything is needed.")
        );
    } else {
        let _ = if deletes_nothing && doc.finishes_stopped {
            writeln!(
                o,
                "{}",
                p.paint(Token::Heading, "A cleanup would finish the last one.")
            )
        } else if deletes_nothing {
            writeln!(
                o,
                "{}",
                p.paint(Token::Heading, "A cleanup would delete nothing.")
            )
        } else {
            writeln!(
                o,
                "{}  {}",
                p.paint(
                    Token::Heading,
                    format!("A cleanup would free {}", bytes(doc.frees_bytes))
                ),
                p.paint(
                    Token::Muted,
                    plural(doc.frees_paths as u64, "path", "paths")
                )
            )
        };
        let notes = [
            (doc.finishes_stopped, trek_core::cleanup::UNFINISHED),
            (doc.boot_menu_behind, trek_core::cleanup::MENU_BEHIND),
            (!doc.open_shells_kept, trek_core::cleanup::OPEN_SHELLS),
        ];
        for (_, s) in notes.into_iter().filter(|(on, _)| *on) {
            let _ = writeln!(o, "{}", p.paint(Token::Muted, s));
        }
        for (i, s) in doc.steps.iter().enumerate() {
            let _ = writeln!(o, "\n  {}  {}", i + 1, s.what);
            let _ = writeln!(
                o,
                "     {}",
                p.paint(Token::Muted, format!("$ {}", s.command))
            );
        }
        if going > 0 {
            let _ = writeln!(
                o,
                "\n{}",
                p.paint(
                    Token::Warn,
                    "You can't go back to those generations afterwards."
                )
            );
            // What that means, for each: what no generation left has.
            for g in doc.generations.iter().filter(|g| g.selected) {
                let Some(l) = &g.loses else { continue };
                let _ = writeln!(o, "  {} {}: {}", g.profile, g.generation, l.words());
                for x in &l.packages {
                    let have = match x.kept.is_empty() {
                        true => "you have none".to_string(),
                        false => format!("you have {}", x.kept.join(", ")),
                    };
                    let line = format!("{} {} ({have})", x.name, x.versions.join(", "));
                    let _ = writeln!(o, "    {}", p.paint(Token::Muted, line));
                }
                if !l.settings.is_empty() {
                    let line = format!("settings: {}", l.settings.join(", "));
                    let _ = writeln!(o, "    {}", p.paint(Token::Muted, line));
                }
            }
        }
    }
    let left = |older: bool| {
        let left = doc.generations.iter();
        left.filter(|g| g.kept.is_none() && !g.selected && g.older == older)
            .count() as u64
    };
    // 30 days only when one may be that old: else that flag takes nothing.
    let month_old = doc.generations.iter().any(|g| {
        g.kept.is_none()
            && !g.selected
            && g.older
            && g.created
                .is_none_or(|c| doc.generated_at.saturating_sub(c) > 30 * 86_400)
    });
    let more = match (left(true), older_than) {
        (0, _) => None,
        (n, None) if month_old => Some(format!(
            "{} could go too: add --older-than 30d (or 0d for every older one).",
            plural(n, "older generation", "older generations")
        )),
        (n, None) => Some(format!(
            "{} could go too: add --older-than 0d (none is 30 days old).",
            plural(n, "older generation", "older generations")
        )),
        (n, Some(_)) => Some(format!(
            "{} could go too: --older-than 0d takes every older one.",
            plural(n, "older generation", "older generations")
        )),
    };
    let newer = match left(false) {
        0 => None,
        1 => Some(
            "1 generation is newer than the one in use: it goes only if ticked in the app (x)."
                .into(),
        ),
        n => Some(format!(
            "{} generations are newer than the one in use: they go only if ticked in the app (x).",
            trek_core::format::count(n)
        )),
    };
    let elsewhere = doc.system_runs_from.as_ref().map(|name| {
        format!(
            "The system runs from {name} (nixos-rebuild -p), so the system's generations \
             aren't offered: writing the boot menu would choose what starts."
        )
    });
    // Numbers missing from a profile's run: said once, a range each.
    let deleted: Vec<String> = (doc.profiles.iter())
        .filter(|pr| !pr.deleted.is_empty())
        .map(|pr| {
            let all: Vec<String> = pr.deleted.iter().map(|d| d.words()).collect();
            format!("{} {}", pr.profile, all.join(", "))
        })
        .collect();
    let deleted =
        (!deleted.is_empty()).then(|| format!("Deleted already: {}.", deleted.join(" · ")));
    for s in more
        .into_iter()
        .chain(newer)
        .chain(elsewhere)
        .chain(deleted)
    {
        let _ = writeln!(o, "\n{}", p.paint(Token::Muted, s));
    }
    // A profile it won't empty, and how to remove it by hand.
    for pr in &doc.profiles {
        let Some(s) = &pr.remove_by_hand else {
            continue;
        };
        let Some(c) = &s.command else {
            continue;
        };
        let said = format!(
            "{}: {}. If nothing uses it any more, this removes it:",
            pr.profile,
            trek_core::cleanup::Kept::WONT
        );
        let _ = writeln!(o, "\n{}", p.paint(Token::Muted, said));
        let _ = writeln!(o, "  {c}");
        if !pr.also.is_empty() {
            let s = trek_core::commands::also_points(&pr.also);
            let _ = writeln!(o, "{}", p.paint(Token::Muted, s.trim_start()));
        }
    }
    if !letting {
        let frees: u64 = doc.projects.iter().map(|p| p.frees_alone_bytes).sum();
        if frees > 0 {
            let n = doc.projects.iter().map(|p| p.links.len() as u64).sum();
            let n = plural(
                n,
                "link your builds left keeps",
                "links your builds left keep",
            );
            let frees = bytes(frees);
            // Asked for, but none is as old as --older-than wants.
            let s = match (links, older_than) {
                (true, Some(d)) => {
                    format!("\n{n} {frees}, but none was made {d} or more days ago")
                }
                _ => format!("\n{n} {frees}: --links removes them"),
            };
            let _ = writeln!(o, "{}", p.paint(Token::Muted, s));
        }
    }
    o
}

/// What a cleanup that went to the end did.
pub fn cleanup_done(
    plan: &trek_core::cleanup::Plan,
    done: &trek_core::cleanup::Progress,
) -> String {
    match done {
        // What Nix had half deleted can't be counted.
        p if p.paths == 0 && plan.unfinished => "The last cleanup is finished.\n".into(),
        _ if plan.deletes_nothing() => "The boot menu is up to date.\n".into(),
        p => format!(
            "Freed {}: deleted {}.\n",
            bytes(p.bytes),
            plural(p.paths as u64, "path", "paths")
        ),
    }
}

/// Said when a cleanup ends before the boot menu is written, with
/// generations of the system already deleted.
pub const MENU_LEFT: &str = "The boot menu still lists the generations deleted: they still \
     boot until Nix collects their files. The next cleanup brings the menu up to date first.";

/// What a cleanup that didn't get to the end did, and what's left: for
/// stderr, from the command line or once the app has closed.
pub fn cleanup_failure(
    plan: &trek_core::cleanup::Plan,
    f: &trek_core::cleanup::Failure,
    done: &trek_core::cleanup::Progress,
) -> String {
    use trek_core::cleanup::StepKind;
    let mut o = String::new();
    let Some(step) = plan.steps.get(f.step) else {
        return o;
    };
    if f.stopped {
        let _ = writeln!(o, "nix-trek: stopped.");
    } else {
        let _ = writeln!(o, "nix-trek: it couldn't {}:\n{}", step.what, f.message);
    }
    for s in &plan.steps[..f.step] {
        let _ = writeln!(o, "done before that: {}", s.what);
    }
    if done.paths > 0 {
        let _ = writeln!(
            o,
            "freed before that: {} ({})",
            bytes(done.bytes),
            plural(done.paths as u64, "path", "paths")
        );
    }
    if let Some(menu) = plan
        .menu_left(f.step)
        .filter(|_| f.stopped || step.kind != StepKind::BootMenu)
    {
        let _ = writeln!(o, "{} To do it now:\n  {}", MENU_LEFT, menu.command());
    }
    if f.stopped {
        let _ = writeln!(
            o,
            "What was deleted is gone; the rest is still here. The next cleanup picks up where \
             this one left off."
        );
    } else if step.kind == StepKind::BootMenu {
        let _ = writeln!(
            o,
            "Nothing was deleted from the store, so every entry in the boot menu still works. \
             The next cleanup tries this first. To try it yourself:\n  {}",
            step.command()
        );
    }
    o
}

pub fn installed(doc: &report::InstalledDoc, p: &Painter, plain: bool) -> String {
    let mut o = String::new();
    let asked = |i: &report::InstalledPackage| i.origin.as_ref().map(|o| o.short());
    if plain {
        for g in &doc.groups {
            let kind = col(&g.kind);
            for i in &g.packages {
                // In the JSON's order: name, version, path, bytes,
                // takes_bytes, origin, paths (by comma), wraps.
                let _ = writeln!(
                    o,
                    "{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
                    kind,
                    i.name,
                    i.version,
                    i.path.as_deref().unwrap_or_default(),
                    i.bytes,
                    i.takes_bytes,
                    asked(i).unwrap_or_default(),
                    i.paths.join(","),
                    i.wraps.as_deref().unwrap_or_default(),
                );
            }
        }
        // What the config brings, then what the groups hide.
        let c = &doc.config_cost;
        for a in &c.asks {
            let _ = writeln!(
                o,
                "config_cost\t{}\t{}\t{}\t{}",
                a.file,
                a.setting.as_deref().unwrap_or_default(),
                a.bytes,
                a.packages.join(",")
            );
        }
        if !c.asks.is_empty() {
            let _ = writeln!(o, "nixos_cost\t\t\t{}\t{}", c.nixos_bytes, c.nixos_packages);
        }
        for n in &doc.worth_knowing.versions {
            let _ = writeln!(o, "several_versions\t{n}");
        }
        for n in &doc.worth_knowing.places {
            let _ = writeln!(o, "several_places\t{n}");
        }
        if let Some(n) = &doc.no_profile {
            let _ = writeln!(o, "no_profile\t{}", n.points_to);
        }
        return o;
    }
    let all = || doc.groups.iter().flat_map(|g| &g.packages);
    let label = |i: &report::InstalledPackage| format!("{} {}", i.name, i.version);
    let name_w = all().map(|i| label(i).width()).max().unwrap_or(0).min(38);
    for (n, g) in doc.groups.iter().enumerate() {
        if n > 0 {
            o.push('\n');
        }
        let mut what = plural(g.packages.len() as u64, "package", "packages");
        if let Some(about) = g.kind.about() {
            what.push_str(&format!(" · {about}"));
        }
        let _ = writeln!(
            o,
            "{}  {}",
            p.paint(Token::Heading, &g.title),
            p.paint(Token::Muted, what)
        );
        // As the app says: with what only it needs.
        let _ = writeln!(
            o,
            "  {}  {}",
            " ".repeat(name_w),
            p.paint(Token::Muted, rpad("takes up", 9))
        );
        // As the app lists them: the biggest first.
        let mut by_size: Vec<&report::InstalledPackage> = g.packages.iter().collect();
        by_size.sort_by_key(|i| std::cmp::Reverse(i.takes_bytes));
        for i in by_size {
            let size = match i.path {
                Some(_) => bytes(i.takes_bytes),
                None => "—".into(),
            };
            // As the app's card: what it wraps, and how many paths it is.
            let mut about: Vec<String> = asked(i).into_iter().collect();
            if let Some(w) = &i.wraps {
                let base = w.rsplit('/').next().unwrap_or(w);
                about.push(format!("wraps {}", trek_core::store::name_of(base)));
            }
            if i.paths.len() > 1 {
                about.push(plural(i.paths.len() as u64, "path", "paths"));
            }
            let _ = writeln!(
                o,
                "  {}  {}  {}",
                pad(&ellipsize(&label(i), name_w), name_w),
                rpad(&size, 9),
                p.paint(Token::Muted, about.join(" · "))
            );
        }
    }
    // Yours, missing without a word, would leave only root's.
    if let Some(n) = &doc.no_profile {
        if !doc.groups.is_empty() {
            o.push('\n');
        }
        let _ = writeln!(
            o,
            "{}  {}",
            p.paint(Token::Heading, NoProfile::TITLE),
            p.paint(Token::Muted, NoProfile::NOTE)
        );
        let _ = writeln!(o, "{}", p.paint(Token::Muted, n.why()));
    }
    if doc.groups.is_empty() && doc.no_profile.is_none() {
        let _ = writeln!(o, "nothing is installed: no profile or system was found");
    }
    // What your config brings onto the disk, by what asks for it.
    let c = &doc.config_cost;
    if !c.asks.is_empty() {
        let files = c.by_file();
        let nixos = "NixOS by itself";
        let w = files
            .iter()
            .flat_map(|f| {
                let settings = f.settings.iter().filter_map(|a| a.setting.as_ref());
                std::iter::once(f.file.width()).chain(settings.map(|s| s.width() + 2))
            })
            .chain([nixos.width()])
            .max()
            .unwrap_or(0)
            .min(40);
        let _ = writeln!(
            o,
            "\n{}",
            p.paint(Token::Heading, "what your config brings")
        );
        let count = |n: usize| plural(n as u64, "package", "packages");
        for f in &files {
            let listed: usize = c
                .asks
                .iter()
                .filter(|a| a.file == f.file)
                .map(|a| a.packages.len())
                .sum();
            let _ = writeln!(
                o,
                "  {}  {}  {}",
                pad(&ellipsize(f.file, w), w),
                rpad(&bytes(f.bytes), 9),
                p.paint(Token::Muted, count(listed))
            );
            for a in &f.settings {
                let name = format!("  {}", a.setting.as_deref().unwrap_or_default());
                let _ = writeln!(
                    o,
                    "  {}  {}  {}",
                    pad(&ellipsize(&name, w), w),
                    rpad(&bytes(a.bytes), 9),
                    p.paint(Token::Muted, count(a.packages.len()))
                );
            }
        }
        let _ = writeln!(
            o,
            "  {}  {}  {}",
            p.paint(Token::Muted, pad(nixos, w)),
            rpad(&bytes(c.nixos_bytes), 9),
            p.paint(Token::Muted, count(c.nixos_packages))
        );
    }
    let k = &doc.worth_knowing;
    for (names, what) in [
        (&k.versions, "in more than one version"),
        (&k.places, "installed in more than one place"),
    ] {
        if !names.is_empty() {
            let _ = writeln!(
                o,
                "{} {what}: {}",
                p.paint(Token::Muted, names.len().to_string()),
                names.join(", ")
            );
        }
    }
    o
}

/// `paths`: a line each, biggest first.
pub fn paths(doc: &report::PathsDoc, p: &Painter, plain: bool) -> String {
    let mut o = String::new();
    let kinds = |x: &report::PathDoc| -> Vec<String> { x.kept_by.iter().map(col).collect() };
    if plain {
        // A path each, its fields in the JSON's order.
        for x in &doc.paths {
            let _ = writeln!(
                o,
                "{}\t{}\t{}\t{}\t{}\t{}",
                x.path,
                x.name,
                x.size_bytes,
                x.garbage,
                kinds(x).join(","),
                col(&x.added)
            );
        }
        return o;
    }
    let what = match doc.garbage_only {
        true => "GARBAGE",
        false => "STORE PATHS",
    };
    let n = plural(doc.total_paths as u64, "path", "paths");
    let _ = writeln!(
        o,
        "{}  {}",
        p.paint(Token::Heading, what),
        p.paint(
            Token::Muted,
            format!("{n}, {}, biggest first", bytes(doc.total_bytes))
        )
    );
    let names = apart(doc.paths.iter().map(|x| (x.name.as_str(), x.path.as_str())));
    let w = names.iter().map(|n| n.width()).max().unwrap_or(0);
    let w = w.min(48);
    for (x, name) in doc.paths.iter().zip(&names) {
        // In its state's colour, as the app's column of what keeps it.
        let by = p.paint(state_token(&x.kept_by), report::state_words(&x.kept_by));
        let _ = writeln!(
            o,
            "{}  {}  {by}",
            rpad(&bytes(x.size_bytes), 9),
            pad(&ellipsize(name, w), w)
        );
    }
    let said = doc.paths.iter().map(|x| x.name.as_str());
    if let Some(n) = trek_core::store::source_note(said) {
        let _ = writeln!(o, "{}", p.paint(Token::Muted, n));
    }
    if doc.paths.len() < doc.total_paths {
        let s = format!(
            "the {} biggest of {}; without --top, all of them",
            doc.paths.len(),
            count(doc.total_paths as u64)
        );
        let _ = writeln!(o, "{}", p.paint(Token::Muted, s));
    }
    o
}

pub fn together(l: &Loaded, sh: &Sharing, p: &Painter, plain: bool) -> String {
    let mut o = String::new();
    // Shared, as everywhere: kept by two or more kinds of root. A group of
    // one kind's roots (several system generations) is kept, not shared.
    let state = |g: &trek_core::sharing::Group| report::group_state(l, g);
    if plain {
        for (i, g) in sh.groups.iter().enumerate() {
            let _ = writeln!(
                o,
                "{}\t{}\t{}\t{}\t{}",
                g.bytes,
                g.paths,
                l.snapshot.full_path(g.biggest),
                report::describe_group(l, sh, i),
                state(g)
            );
        }
        return o;
    }
    let _ = writeln!(
        o,
        "{}  {}",
        p.paint(Token::Heading, "KEPT TOGETHER, BY WHICH ROOTS"),
        p.paint(
            Token::Muted,
            format!(
                "{} in {} · biggest first",
                bytes(sh.shared_bytes),
                plural(sh.groups.len() as u64, "group", "groups")
            )
        )
    );
    if sh.groups.is_empty() {
        let _ = writeln!(o, "no store path is kept by more than one root");
    } else {
        let _ = writeln!(
            o,
            "{}",
            p.paint(
                Token::Muted,
                format!(
                    "{}  {}    state   kept by · its biggest path",
                    rpad("size", 9),
                    rpad("paths", 7)
                )
            )
        );
    }
    // Every group, named by who keeps it, as the app does; its biggest
    // path after. Its square in its state's colour, and the state in a
    // word, so it reads without colour too.
    for (i, g) in sh.groups.iter().enumerate() {
        let colour = match state(g) {
            "shared" => Token::Shared,
            _ => Token::Live,
        };
        let _ = writeln!(
            o,
            "{}  {}  {} {}  {}  {}",
            rpad(&bytes(g.bytes), 9),
            rpad(&count(g.paths as u64), 7),
            p.paint(colour, "■"),
            p.paint(colour, format!("{:<6}", state(g))),
            report::describe_group(l, sh, i),
            p.paint(Token::Muted, format!("· {}", report::group_name(l, g)))
        );
    }
    let _ = writeln!(o);
    let _ = writeln!(
        o,
        "{}",
        p.paint(
            Token::Muted,
            format!(
                "Each group is kept by exactly those roots: removing all of them, and nothing else, frees it\n\
                 (once any running programs among them exit). {}",
                report::GROUP_STATES
            )
        )
    );
    say_commands(&mut o, p, "", &report::together_commands());
    o
}

pub fn impact(l: &Loaded, id: u32, d: &report::ImpactDoc, p: &Painter, plain: bool) -> String {
    let mut o = String::new();
    if plain {
        // The JSON's fields in its order; a line per entry of a list.
        let o = &mut o;
        field(o, "path", &[&d.path]);
        field(o, "name", &[&d.name]);
        resolution_lines(o, &d.resolution);
        field(o, "size_bytes", &[d.size_bytes.to_string()]);
        field(o, "closure_bytes", &[d.closure_bytes.to_string()]);
        field(o, "closure_paths", &[d.closure_paths.to_string()]);
        if let Some(c) = &d.came_from {
            field(o, "came_from", &[c.kind.into(), col(&c.cache)]);
        }
        field(o, "nix_name", &[col(&d.nix_name)]);
        field(o, "what_it_is", &[col(&d.what_it_is)]);
        field(o, "added", &[col(&d.added)]);
        for (name, size) in &d.biggest_inside {
            field(o, "biggest_inside", &[name.clone(), size.to_string()]);
        }
        field(o, "garbage", &[d.garbage.to_string()]);
        for h in &d.held_by {
            field(o, "held_by", &holder_cols(h));
        }
        for u in &d.direct_users {
            field(o, "direct_users", &user_cols(u));
        }
        let n = d.garbage_direct_users.to_string();
        field(o, "garbage_direct_users", &[n]);
        let (b, n) = (
            d.frees_if_holders_removed_bytes,
            d.frees_if_holders_removed_paths,
        );
        field(o, "frees_if_holders_removed_bytes", &[b.to_string()]);
        field(o, "frees_if_holders_removed_paths", &[n.to_string()]);
        field(o, "running_system", &[col(&d.running_system)]);
        if let Some(n) = &d.nixpkgs {
            field(
                o,
                "nixpkgs",
                &[n.text.as_str(), &n.channel, n.matched, &n.version, &n.attr],
            );
        }
        return std::mem::take(o);
    }
    let _ = writeln!(
        o,
        "{}  {}",
        p.paint(Token::Heading, &d.name),
        p.paint(Token::Muted, &d.path)
    );
    // Under its name, what it is, in nixpkgs' words: as the inspector.
    if let Some(n) = &d.nixpkgs {
        let _ = writeln!(o, "{}", p.paint(Token::Muted, n.said()));
    }
    let _ = writeln!(
        o,
        "{} alone · {} with everything it needs ({})",
        bytes(d.size_bytes),
        bytes(d.closure_bytes),
        plural(d.closure_paths as u64, "path", "paths")
    );
    if let Some(n) = &d.nix_name {
        let _ = writeln!(o, "Nix calls it: {n}");
    }
    if let Some(w) = d.what_it_is {
        let _ = writeln!(o, "what it is: {w}");
    }
    if let Some(a) = d.added {
        let _ = writeln!(
            o,
            "added: {}",
            ago(trek_core::load::now().saturating_sub(a))
        );
    }
    if d.came_from.is_some() {
        let from = l.snapshot.came_from(id).describe();
        let _ = writeln!(o, "came from: {from}");
    }
    if !d.biggest_inside.is_empty() {
        let _ = writeln!(o, "{}", p.paint(Token::Muted, "biggest inside"));
        let w = d
            .biggest_inside
            .iter()
            .map(|(n, _)| n.width())
            .max()
            .unwrap_or(0)
            .min(40);
        for (name, size) in &d.biggest_inside {
            let _ = writeln!(o, "  {}  {}", pad(&ellipsize(name, w), w), bytes(*size));
        }
    }
    let _ = writeln!(o);
    if d.garbage {
        let _ = writeln!(
            o,
            "{} nothing keeps it: a cleanup would delete it",
            p.paint(Token::Garbage, "● garbage:")
        );
    } else {
        let _ = writeln!(
            o,
            "{}",
            p.paint(
                Token::Heading,
                format!(
                    "KEPT ALIVE BY {}",
                    plural(d.held_by.len() as u64, "ROOT", "ROOTS")
                )
            )
        );
        for h in &d.held_by {
            let _ = writeln!(
                o,
                "  {} {}",
                p.paint(holder_doc_token(h), h.shape().mark()),
                h.description
            );
        }
        if let Some(how) = d.running_system {
            let _ = writeln!(o);
            let _ = writeln!(o, "{}", how.says());
        } else {
            let _ = writeln!(o);
            let _ = writeln!(
                o,
                "removing {} would let a cleanup free {} ({})",
                if d.held_by.len() == 1 {
                    "that root"
                } else {
                    "all of them"
                },
                p.paint(Token::Heading, bytes(d.frees_if_holders_removed_bytes)),
                plural(d.frees_if_holders_removed_paths as u64, "path", "paths"),
            );
            // That's all those roots keep: so it isn't read as this path's
            // size, say what this path is.
            if d.frees_if_holders_removed_bytes > d.closure_bytes {
                let what = match d.held_by.len() {
                    1 => "it keeps",
                    _ => "they keep",
                };
                let _ = writeln!(
                    o,
                    "{}",
                    p.paint(
                        Token::Muted,
                        format!(
                            "that's everything {what} that nothing else does, not only {}: {} with what it needs is {}",
                            d.name,
                            d.name,
                            bytes(d.closure_bytes)
                        )
                    )
                );
            }
            let _ = writeln!(o, "{}", p.paint(Token::Muted, &d.estimate_note));
        }
    }
    if !d.direct_users.is_empty() {
        // Garbage ones come last, as on `why`.
        let note =
            report::garbage_users_note(d.direct_users.len(), d.garbage_direct_users as usize);
        users_heading(&mut o, p, d.direct_users.len(), note);
        user_lines(&mut o, p, &d.direct_users);
    }
    let _ = writeln!(o);
    say_commands(&mut o, p, "", &d.commands);
    o
}

/// "USED DIRECTLY BY n", garbage users too, and how many of them are.
fn users_heading(o: &mut String, p: &Painter, n: usize, note: Option<String>) {
    let _ = writeln!(o);
    let head = p.paint(
        Token::Heading,
        format!("USED DIRECTLY BY {}", count(n as u64)),
    );
    match note {
        Some(note) => {
            let _ = writeln!(o, "{head}  {}", p.paint(Token::Muted, note));
        }
        None => {
            let _ = writeln!(o, "{head}");
        }
    }
}

/// A root's mark (`◉` for a generation, `◆` for any other root), in the
/// app's colours (its `holder_style`): blue for the current generation, grey for one that frees nothing alone as another
/// root keeps it too, green for the rest. The same root, the same colour,
/// on every line and in every command.
fn holder_token(current: bool, held_elsewhere: bool) -> Token {
    match (current, held_elsewhere) {
        (true, _) => Token::Current,
        (false, true) => Token::Muted,
        (false, false) => Token::Live,
    }
}

fn holder_doc_token(h: &report::HolderDoc) -> Token {
    holder_token(h.links.iter().any(|r| r.current), h.held_elsewhere)
}

/// The direct users, a line each, its ● coloured as its state, as the app
/// colours it, and the state in words after the name, for where there's
/// no colour; each with its store path last: what a next `nix-trek why`
/// takes, and what tells apart several of one name.
fn user_lines(o: &mut String, p: &Painter, users: &[report::UserRef]) {
    // Once for all of them: a path like glibc has thousands.
    let width = |s: &str| s.chars().count().min(70);
    let wide = users.iter().map(|u| width(&u.path.name)).max().unwrap_or(0);
    let states: Vec<String> = users
        .iter()
        .map(|u| report::state_words(&u.kept_by))
        .collect();
    let state_wide = states.iter().map(|s| width(s)).max().unwrap_or(0);
    for (u, state) in users.iter().zip(&states) {
        let name = ellipsize(&u.path.name, 70);
        let which = p.paint(Token::Muted, format!("  {}", u.path.path));
        let token = state_token(&u.kept_by);
        let dot = p.paint(token, "●");
        let state = p.paint(token, format!("{:<state_wide$}", ellipsize(state, 70)));
        let _ = writeln!(o, "  {dot} {name:<wide$}  {state}{which}");
    }
}

/// Every line: a script, or an agent, reads all of it, as the app shows
/// all of it.
fn listed<T>(o: &mut String, items: &[T], mut line: impl FnMut(&T) -> String) {
    for it in items {
        let _ = writeln!(o, "{}", line(it));
    }
}

pub fn why(d: &report::WhyDoc, p: &Painter, plain: bool) -> String {
    let r = &d.resolution;
    let mut o = String::new();
    if plain {
        // The JSON's fields in its order; a line per entry of a list.
        let o = &mut o;
        field(o, "path", &[&d.path]);
        field(o, "name", &[&d.name]);
        resolution_lines(o, r);
        field(o, "size_bytes", &[d.size_bytes.to_string()]);
        field(o, "garbage", &[d.garbage.to_string()]);
        for h in &d.kept_by {
            field(o, "kept_by", &holder_cols(h));
            // Its links of other kinds, after it, by its target.
            for also in &h.also {
                let cols = [
                    h.target.clone(),
                    col(&also.category),
                    also.description.clone(),
                ];
                field(o, "kept_by_also", &cols);
            }
        }
        if let Some(h) = &d.held_directly_by {
            field(o, "held_directly_by", &holder_cols(h));
        }
        if let Some(h) = &d.route_from {
            field(o, "route_from", &holder_cols(h));
        }
        for r in &d.shortest_route {
            field(o, "shortest_route", &path_cols(r));
        }
        for u in &d.direct_users {
            field(o, "direct_users", &user_cols(u));
        }
        let n = d.garbage_direct_users.to_string();
        field(o, "garbage_direct_users", &[n]);
        if let Some(n) = &d.all_routes_note {
            field(o, "all_routes_note", &[n]);
        }
        if let Some(a) = &d.all_routes {
            field(o, "all_routes.count", &[a.routes.count.to_string()]);
            field(
                o,
                "all_routes.count_capped",
                &[a.routes.count_capped.to_string()],
            );
            for r in &a.ending {
                field(o, "all_routes.ending", &path_cols(r));
            }
            for h in &a.held_by {
                let mut cols = path_cols(&h.path);
                cols.push(h.held.routes.to_string());
                cols.push(h.within.clone().unwrap_or_default());
                cols.push(h.root.clone().unwrap_or_default());
                let kinds: Vec<String> = h.kept_by.iter().map(col).collect();
                cols.push(kinds.join(","));
                field(o, "all_routes.held_by", &cols);
            }
        }
        if let Some(w) = &d.who_asked {
            let mut cols = vec![one_line(&w.says)];
            cols.extend(object_cols(&w.origin));
            field(o, "who_asked", &cols);
        }
        // How the text lays them out: its headings, and which are others.
        // Last, as they came last: a script reading by position keeps its
        // place.
        for (name, v) in [
            ("itself_heading", &d.itself_heading),
            ("no_other_root", &d.no_other_root),
        ] {
            if let Some(v) = v {
                field(o, name, &[v]);
            }
        }
        if !d.others.is_empty() {
            let others: Vec<String> = d.others.iter().map(|i| i.to_string()).collect();
            field(o, "others", &[others.join(",")]);
        }
        for (name, v) in [
            ("others_heading", &d.others_heading),
            ("running_heading", &d.running_heading),
        ] {
            if let Some(v) = v {
                field(o, name, &[v]);
            }
        }
        if let Some(n) = &d.nixpkgs {
            field(
                o,
                "nixpkgs",
                &[n.text.as_str(), &n.channel, n.matched, &n.version, &n.attr],
            );
        }
        // Added after the rest, so a script reading by position keeps its
        // place; its name, if it was asked by one, after it.
        if let Some(f) = &d.from {
            let mut cols = path_cols(&f.path);
            cols.push(col(&f.resolution.resolved_from));
            cols.push(f.called.clone());
            field(o, "from", &cols);
            for a in &f.resolution.alternatives {
                field(o, "from.alternatives", &path_cols(a));
            }
            if let Some(t) = &d.through {
                field(o, "through", &[t]);
            }
        }
        return std::mem::take(o);
    }
    if let Some(f) = &d.from {
        return why_from(d, f, p);
    }
    let _ = writeln!(
        o,
        "{}  {}",
        p.paint(Token::Heading, format!("WHY IS {} HERE", d.name)),
        p.paint(Token::Muted, &d.path)
    );
    let _ = writeln!(o);
    // What it's really about, as the app: who asked for it.
    if let Some(w) = &d.who_asked {
        let _ = writeln!(o, "{}", p.paint(Token::Heading, &w.says));
    }
    // After the answer: what it is, in nixpkgs' words.
    if let Some(n) = &d.nixpkgs {
        let _ = writeln!(o, "{}", p.paint(Token::Muted, n.said()));
    }
    if d.who_asked.is_some() || d.nixpkgs.is_some() {
        let _ = writeln!(o);
    }
    if d.garbage {
        let _ = writeln!(
            o,
            "{} nothing keeps it: a cleanup would delete it",
            p.paint(Token::Garbage, "● garbage:")
        );
    } else {
        // What goes first, the headings: the engine's.
        let list = |o: &mut String, head: &str, h: &report::HolderDoc| {
            let _ = writeln!(o, "{}", p.paint(Token::Heading, head.to_uppercase()));
            let _ = writeln!(
                o,
                "  {} {}",
                p.paint(holder_doc_token(h), h.shape().mark()),
                h.description
            );
        };
        if let (Some(head), Some(h)) = (&d.itself_heading, &d.held_directly_by) {
            list(&mut o, head, h);
            let _ = writeln!(o);
        }
        if let Some(alone) = &d.no_other_root {
            let _ = writeln!(o, "{}", p.paint(Token::Muted, alone));
        }
        if let Some(head) = &d.others_heading {
            let _ = writeln!(
                o,
                "{}  {}",
                p.paint(Token::Heading, head.to_uppercase()),
                p.paint(Token::Muted, report::OTHERS_HOW)
            );
            let others: Vec<&report::HolderDoc> =
                d.others.iter().filter_map(|&i| d.kept_by.get(i)).collect();
            // By kind, under the words of a path's "kept by", as the app.
            let groups = report::by_kind(others.iter().map(|h| (h.category, *h)));
            let label = groups.iter().map(|g| g.0.short().len()).max().unwrap_or(0);
            for (c, roots) in &groups {
                for (n, h) in roots.iter().enumerate() {
                    let word = if n == 0 { c.short() } else { "" };
                    let _ = writeln!(
                        o,
                        "  {}  {} {}",
                        p.paint(Token::Muted, format!("{word:<label$}")),
                        p.paint(holder_doc_token(h), h.shape().mark()),
                        h.description,
                    );
                }
            }
        }
        if let (Some(head), Some(h)) = (&d.running_heading, &d.held_directly_by) {
            let _ = writeln!(o);
            list(&mut o, head, h);
        }
        // Each path with its store path after it: what the next command
        // (`nix-trek why --all <path>`) takes, as a name can match several.
        let at = |r: &report::PathRef| p.paint(Token::Muted, format!("  {}", r.path));
        let root = |o: &mut String| {
            if let (Some(h), Some(r)) = (&d.route_from, d.shortest_route.first()) {
                let _ = writeln!(
                    o,
                    "  {} {}{}",
                    p.paint(holder_doc_token(h), h.shape().mark()),
                    h.description,
                    at(r)
                );
            }
        };
        // A route is a staircase: each step under the one that needs it.
        let stairs = |o: &mut String, route: &[report::PathRef], from: usize| {
            let last = route.len().saturating_sub(1);
            for (i, r) in route.iter().enumerate() {
                let pad = "  ".repeat(i + from);
                let name = match i == last {
                    true => p.paint(Token::Heading, &r.name),
                    false => r.name.clone(),
                };
                let _ = writeln!(o, "  {pad}{} {name}{}", p.paint(Token::Muted, "└"), at(r));
            }
        };
        match &d.all_routes {
            // Every route: the root, the end they share, then what holds
            // its top.
            Some(a) if a.routes.count > 1 => {
                let _ = writeln!(o);
                let _ = writeln!(o, "{}", p.paint(Token::Heading, a.heading.to_uppercase()));
                root(&mut o);
                let _ = writeln!(o, "    {}", p.paint(Token::Muted, format!("⋮ {}", a.via)));
                stairs(&mut o, &a.ending, 1);
                let _ = writeln!(o);
                let _ = writeln!(
                    o,
                    "{}",
                    p.paint(Token::Heading, a.held_heading.to_uppercase())
                );
                let name = |h: &report::HeldByDoc| {
                    let name = h.root.as_ref().unwrap_or(&h.path.name);
                    match &h.within {
                        Some(w) => format!("{name}  in {w}"),
                        None => name.clone(),
                    }
                };
                let wide = a.held_by.iter().map(|h| name(h).chars().count()).max();
                let rw = a.held_by.iter().map(|h| h.routes_words.len()).max();
                let (wide, rw) = (wide.unwrap_or(0), rw.unwrap_or(0));
                for h in &a.held_by {
                    // A root in its colour, as where it's listed above;
                    // a path in its state's, as the app has it.
                    let mark = match &h.root {
                        Some(r) => {
                            let doc = d.kept_by.iter().find(|k| &k.description == r);
                            let mark = doc.map_or(Shape::Root, |h| h.shape()).mark();
                            p.paint(doc.map_or(Token::Live, holder_doc_token), mark)
                        }
                        None => p.paint(state_token(&h.kept_by), "●"),
                    };
                    let _ = writeln!(
                        o,
                        "  {mark} {:<wide$}  {}{}",
                        name(h),
                        p.paint(Token::Muted, format!("{:<rw$}", h.routes_words)),
                        at(&h.path)
                    );
                }
            }
            // Held directly with no longer route: the line above says it all.
            _ if d.shortest_route.len() > 1 => {
                let _ = writeln!(o);
                let _ = writeln!(
                    o,
                    "{}",
                    p.paint(Token::Heading, "SHORTEST ROUTE FROM A ROOT")
                );
                if let Some(note) = &d.all_routes_note {
                    let _ = writeln!(o, "  {}", p.paint(Token::Muted, note));
                }
                root(&mut o);
                stairs(&mut o, &d.shortest_route[1..], 1);
            }
            _ => {}
        }
    }
    if !d.direct_users.is_empty() {
        // Garbage ones come last.
        let note =
            report::garbage_users_note(d.direct_users.len(), d.garbage_direct_users as usize);
        users_heading(&mut o, p, d.direct_users.len(), note);
        user_lines(&mut o, p, &d.direct_users);
    }
    let _ = writeln!(o);
    say_commands(&mut o, p, "", &d.commands);
    o
}

/// `why <a> --depends-on <b>`: the answer is the chain from a to b, so
/// that is all it shows; what keeps b is `why b`'s.
fn why_from(d: &report::WhyDoc, f: &report::FromDoc, p: &Painter) -> String {
    let mut o = String::new();
    let _ = writeln!(
        o,
        "{}",
        p.paint(
            Token::Heading,
            format!("WHY DOES {} DEPEND ON {}", f.called, d.name)
        )
    );
    // The answer, before the route it comes from.
    if let Some(t) = &d.through {
        let _ = writeln!(o, "{t}");
    }
    // Under it: what b is, in nixpkgs' words.
    if let Some(n) = &d.nixpkgs {
        let _ = writeln!(o, "{}", p.paint(Token::Muted, n.said()));
    }
    let at = |r: &report::PathRef| p.paint(Token::Muted, format!("  {}", r.path));
    let start = |o: &mut String| {
        let _ = writeln!(o, "  {}{}", f.path.name, at(&f.path));
    };
    // A route is a staircase: each step under the one that needs it.
    let stairs = |o: &mut String, route: &[report::PathRef]| {
        let last = route.len().saturating_sub(1);
        for (i, r) in route.iter().enumerate() {
            let pad = "  ".repeat(i + 1);
            let name = match i == last {
                true => p.paint(Token::Heading, &r.name),
                false => r.name.clone(),
            };
            let _ = writeln!(o, "  {pad}{} {name}{}", p.paint(Token::Muted, "└"), at(r));
        }
    };
    let _ = writeln!(o);
    match &d.all_routes {
        // Every route: the start, the end they share, then what holds it.
        Some(a) if a.routes.count > 1 => {
            let _ = writeln!(o, "{}", p.paint(Token::Heading, a.heading.to_uppercase()));
            start(&mut o);
            let _ = writeln!(o, "    {}", p.paint(Token::Muted, format!("⋮ {}", a.via)));
            stairs(&mut o, &a.ending);
            let _ = writeln!(o);
            let _ = writeln!(
                o,
                "{}",
                p.paint(Token::Heading, a.held_heading.to_uppercase())
            );
            let name = |h: &report::HeldByDoc| match &h.within {
                Some(w) => format!("{}  in {w}", h.path.name),
                None => h.path.name.clone(),
            };
            let wide = a.held_by.iter().map(|h| name(h).chars().count()).max();
            let rw = a.held_by.iter().map(|h| h.routes_words.len()).max();
            let (wide, rw) = (wide.unwrap_or(0), rw.unwrap_or(0));
            for h in &a.held_by {
                let _ = writeln!(
                    o,
                    "  {} {:<wide$}  {}{}",
                    p.paint(state_token(&h.kept_by), "●"),
                    name(h),
                    p.paint(Token::Muted, format!("{:<rw$}", h.routes_words)),
                    at(&h.path)
                );
            }
        }
        _ => {
            let _ = writeln!(o, "{}", p.paint(Token::Heading, "SHORTEST ROUTE"));
            if let Some(note) = &d.all_routes_note {
                let _ = writeln!(o, "  {}", p.paint(Token::Muted, note));
            }
            start(&mut o);
            stairs(&mut o, d.shortest_route.get(1..).unwrap_or_default());
        }
    }
    let _ = writeln!(o);
    say_commands(&mut o, p, "", &d.commands);
    o
}

/// `needs --build` and `closure --build`.
pub fn build(d: &report::BuildDoc, p: &Painter, plain: bool) -> String {
    let mut o = String::new();
    let size = |x: &report::InputDoc| x.on_disk_bytes.map_or("—".into(), bytes);
    if plain {
        let o = &mut o;
        field(o, "path", &[&d.path]);
        field(o, "name", &[&d.name]);
        resolution_lines(o, &d.resolution);
        field(o, "recipe", &[&d.recipe]);
        field(o, "all", &[d.all.to_string()]);
        for x in &d.inputs {
            let cols = [
                x.kind.to_string(),
                x.path.clone(),
                x.name.clone(),
                col(&x.on_disk_bytes),
            ];
            field(o, "inputs", &cols);
        }
        if let Some(t) = &d.takes {
            let cols = [
                t.bytes.to_string(),
                t.here_bytes.to_string(),
                t.here_paths.to_string(),
                t.fetched_bytes.to_string(),
                col(&t.download_bytes),
                t.fetched_paths.to_string(),
            ];
            field(o, "takes", &cols);
            for b in &t.built {
                field(o, "built", &[b]);
            }
            for u in &t.unreached {
                field(o, "unreached", &[u]);
            }
        }
        return std::mem::take(o);
    }
    let _ = writeln!(
        o,
        "{}  {}",
        p.paint(
            Token::Heading,
            format!("BUILDING {} NEEDS", d.name.trim_end_matches(".drv"))
        ),
        p.paint(Token::Muted, &d.recipe)
    );
    for (kind, title) in [("recipe", "OTHER RECIPES"), ("file", "PLAIN FILES")] {
        let xs: Vec<_> = d.inputs.iter().filter(|x| x.kind == kind).collect();
        if xs.is_empty() {
            continue;
        }
        let _ = writeln!(o);
        let _ = writeln!(
            o,
            "{}  {}",
            p.paint(Token::Muted, rpad("on disk", 10)),
            p.paint(Token::Heading, format!("{title} ({})", xs.len()))
        );
        for x in xs {
            let _ = writeln!(o, "{}  {}", rpad(&size(x), 10), x.name);
        }
    }
    match &d.takes {
        Some(t) => {
            let _ = writeln!(o);
            build_takes(&mut o, p, t);
        }
        // One level, with no total: a recipe it uses couldn't be read.
        None if !d.all => {
            let _ = writeln!(o);
            let _ = writeln!(
                o,
                "{}",
                p.paint(
                    Token::Muted,
                    "no total of what building it takes: a recipe it uses couldn't be read"
                )
            );
        }
        None => {}
    }
    let _ = writeln!(o);
    let _ = writeln!(
        o,
        "{}",
        p.paint(
            Token::Muted,
            if d.all {
                "on disk: the size of what a recipe made; — means it isn't here"
            } else {
                "on disk: the size of what a recipe made; — means it isn't here. One level only; closure --build lists them all"
            }
        )
    );
    say_commands(&mut o, p, "", &d.commands);
    o
}

/// Names in a line: the first eight, then how many more.
fn some_names(names: &[String]) -> String {
    const SHOWN: usize = 8;
    match names.len() > SHOWN {
        true => format!(
            "{}, and {} more",
            names[..SHOWN].join(", "),
            count((names.len() - SHOWN) as u64)
        ),
        false => trek_core::format::and_list(names),
    }
}

/// What building takes, in a few lines: the total first.
fn build_takes(o: &mut String, p: &Painter, t: &trek_core::build::Takes) {
    let all_here = t.fetched_paths == 0 && t.built.is_empty() && t.unreached.is_empty();
    let head = match all_here {
        true => format!("building it takes {}, all already here", bytes(t.bytes)),
        // Something without a size: what's known is the least it takes.
        false => format!(
            "building it takes {}{} with what those need to run:",
            match t.built.is_empty() && t.unreached.is_empty() {
                true => "",
                false => "at least ",
            },
            bytes(t.bytes)
        ),
    };
    let _ = writeln!(o, "{}", p.paint(Token::Heading, head));
    if all_here {
        return;
    }
    let _ = writeln!(o, "  {} already here", bytes(t.here_bytes));
    if t.fetched_paths > 0 {
        // A cache that doesn't say how big its packed copy is: only the
        // unpacked size is known.
        let size = match t.download_bytes {
            Some(d) => format!("{}, {} once unpacked", bytes(d), bytes(t.fetched_bytes)),
            None => format!("{} once unpacked", bytes(t.fetched_bytes)),
        };
        let _ = writeln!(
            o,
            "  {} to download from your caches: {size}",
            plural(t.fetched_paths as u64, "path", "paths")
        );
    }
    if !t.built.is_empty() {
        let n = t.built.len() as u64;
        let _ = writeln!(
            o,
            "  {} no cache has, so built here first (size unknown until then): {}",
            plural(n, "path", "paths"),
            some_names(&t.built)
        );
    }
    if !t.unreached.is_empty() {
        let n = t.unreached.len() as u64;
        let _ = writeln!(
            o,
            "  {} your caches couldn't be asked about (offline, or a cache that wants a login): {}",
            plural(n, "path", "paths"),
            some_names(&t.unreached)
        );
    }
}

/// `needs` (the first level) and `closure` (every level).
pub fn closure(d: &report::ClosureDoc, p: &Painter, plain: bool) -> String {
    let mut o = String::new();
    if plain {
        let o = &mut o;
        field(o, "path", &[&d.path]);
        field(o, "name", &[&d.name]);
        resolution_lines(o, &d.resolution);
        field(o, "size_bytes", &[d.size_bytes.to_string()]);
        field(o, "closure_bytes", &[d.closure_bytes.to_string()]);
        field(o, "closure_paths", &[d.closure_paths.to_string()]);
        for x in &d.dependencies {
            let cols = [
                x.path.clone(),
                x.name.clone(),
                x.size_bytes.to_string(),
                x.closure_bytes.to_string(),
                x.closure_paths.to_string(),
                x.only_via_bytes.to_string(),
                x.only_via_paths.to_string(),
            ];
            field(o, "dependencies", &cols);
        }
        for x in d.closure.iter().flatten() {
            field(o, "closure", &path_cols(x));
        }
        return std::mem::take(o);
    }
    let _ = writeln!(
        o,
        "{}  {}",
        p.paint(Token::Heading, format!("WHAT {} NEEDS", d.name)),
        p.paint(Token::Muted, &d.path)
    );
    let _ = writeln!(
        o,
        "{} alone · {} with everything it needs ({})",
        bytes(d.size_bytes),
        bytes(d.closure_bytes),
        plural(d.closure_paths as u64, "path", "paths")
    );
    let _ = writeln!(o);
    if let Some(all) = &d.closure {
        let _ = writeln!(
            o,
            "{}",
            p.paint(
                Token::Heading,
                format!(
                    "ITS CLOSURE: {}, ITSELF INCLUDED",
                    plural(all.len() as u64, "PATH", "PATHS")
                )
            )
        );
        let names = apart(all.iter().map(|x| (x.name.as_str(), x.path.as_str())));
        for (x, name) in all.iter().zip(names) {
            let _ = writeln!(o, "{}  {name}", rpad(&bytes(x.size_bytes), 10));
        }
    } else if d.dependencies.is_empty() {
        let _ = writeln!(o, "{}", p.paint(Token::Muted, "it needs nothing else"));
    } else {
        let names: HashMap<&str, String> = d
            .dependencies
            .iter()
            .map(|x| x.path.as_str())
            .zip(apart(
                d.dependencies
                    .iter()
                    .map(|x| (x.name.as_str(), x.path.as_str())),
            ))
            .collect();
        let w = names
            .values()
            .map(|n| n.width())
            .max()
            .unwrap_or(10)
            .min(48);
        let _ = writeln!(
            o,
            "{}",
            p.paint(
                Token::Heading,
                format!(
                    "  {}  {:>10}  {:>10}",
                    pad(&format!("{} DIRECT DEPENDENCIES", d.dependencies.len()), w),
                    "adds",
                    "with deps"
                )
            )
        );
        listed(&mut o, &d.dependencies, |x| {
            format!(
                "  {}  {:>10}  {}",
                pad(&ellipsize(&names[x.path.as_str()], w), w),
                bytes(x.only_via_bytes),
                p.paint(Token::Muted, format!("{:>10}", bytes(x.closure_bytes)))
            )
        });
        let _ = writeln!(o);
        let _ = writeln!(o, "{}", p.paint(Token::Muted, "adds: how much smaller its needs would be without this dependency; 0 B: no smaller, the rest of the list brings it all anyway"));
        let _ = writeln!(
            o,
            "{}",
            p.paint(
                Token::Muted,
                "only the first level down; nix-trek closure lists every level"
            )
        );
    }
    let _ = writeln!(o);
    say_commands(&mut o, p, "", &d.commands);
    o
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn needs_build_ends_with_what_building_takes() {
        let p = Painter {
            color: false,
            truecolor: false,
        };
        let l = trek_core::fixture::running_with_its_recipe();
        let s = &l.snapshot;
        let hello = (0..s.len() as u32)
            .find(|&i| s.display_name(i) == "hello-2.12")
            .unwrap();
        let mut e = trek_core::explore::Explorer::new(s);
        let mut doc = report::build_doc(&l, &mut e, hello, false).unwrap();
        let mut t = trek_core::build::Takes {
            bytes: 3 << 30,
            here_bytes: 2 << 30,
            here_paths: 4,
            fetched_bytes: 1 << 30,
            fetched_paths: 9,
            download_bytes: Some(300 << 20),
            built: vec!["cargo-vendor-dir".into()],
            unreached: vec!["minizip-1.0".into()],
            caches: vec!["https://cache.nixos.org".into()],
            asked: vec![],
        };
        report::with_takes(&mut doc, &l, t.clone());
        let text = build(&doc, &p, false);
        for line in [
            "building it takes at least 3.0 GiB with what those need to run:",
            "  2.0 GiB already here",
            "  9 paths to download from your caches: 300 MiB, 1.0 GiB once unpacked",
            "  1 path no cache has, so built here first (size unknown until then): cargo-vendor-dir",
            "  1 path your caches couldn't be asked about (offline, or a cache that wants a login): minizip-1.0",
        ] {
            assert!(text.lines().any(|l| l == line), "{line:?} in\n{text}");
        }
        let piped = build(&doc, &p, true);
        let n = |x: u64| x.to_string();
        let takes = format!(
            "takes\t{}\t{}\t4\t{}\t{}\t9",
            n(3 << 30),
            n(2 << 30),
            n(1 << 30),
            n(300 << 20)
        );
        assert!(piped.lines().any(|l| l == takes), "{piped}");
        assert!(
            piped.lines().any(|l| l == "built\tcargo-vendor-dir"),
            "{piped}"
        );
        assert!(
            piped.lines().any(|l| l == "unreached\tminizip-1.0"),
            "{piped}"
        );

        // All of it here: one line, and no cache asked.
        t.fetched_bytes = 0;
        t.fetched_paths = 0;
        t.download_bytes = None;
        t.built.clear();
        t.unreached.clear();
        t.bytes = t.here_bytes;
        t.caches.clear();
        let mut doc = report::build_doc(&l, &mut e, hello, false).unwrap();
        report::with_takes(&mut doc, &l, t);
        let text = build(&doc, &p, false);
        assert!(
            text.contains("building it takes 2.0 GiB, all already here"),
            "{text}"
        );
        assert!(!text.contains("already here\n  "), "{text}");
        assert!(!text.contains("--store"), "{text}");
    }

    #[test]
    fn status_says_it_runs_as_root_as_the_app_does() {
        let p = Painter {
            color: false,
            truecolor: false,
        };
        let mut l = trek_core::fixture::loaded();
        assert!(!status(&l, &p, false).contains("running as root"));
        l.system.is_root = true;
        let s = status(&l, &p, false);
        assert!(
            s.lines().next().unwrap().ends_with("· running as root"),
            "{s}"
        );
    }

    #[test]
    fn cleanup_suggests_only_what_would_take_more() {
        let generation = |generation: u32, older: bool, selected: bool| report::CleanupGeneration {
            profile: "system".into(),
            generation,
            created: None,
            frees_alone_bytes: 0,
            needs_sudo: true,
            older,
            selected,
            kept: None,
            loses: None,
        };
        let doc = |generations| report::CleanupDoc {
            schema: 1,
            nix_trek_version: "0",
            generated_at: 0,
            frees_bytes: 0,
            frees_paths: 0,
            steps: vec![],
            boot_menu_behind: false,
            finishes_stopped: false,
            open_shells_kept: true,
            system_runs_from: None,
            generations,
            profiles: vec![report::CleanupProfile {
                profile: "system".into(),
                deleted: vec![trek_core::history::Deleted { from: 3, to: 4 }],
                remove_by_hand: None,
                also: vec![],
            }],
            projects: vec![],
        };
        let p = Painter {
            color: false,
            truecolor: false,
        };
        // Gone back to 3, of 1 to 5.
        let d = doc(vec![
            generation(1, true, false),
            generation(2, true, false),
            generation(5, false, false),
        ]);
        let s = cleanup(&d, None, false, &p, false);
        // 3 and 4 are gone: said once, as a range.
        assert!(s.contains("Deleted already: system 3–4."), "{s}");
        let plain = cleanup(&d, None, false, &p, true);
        assert!(plain.contains("profiles.deleted\tsystem\t3\t4"), "{plain}");
        assert!(
            s.contains("2 older generations could go too: add --older-than 30d"),
            "{s}"
        );
        assert!(
            s.contains("1 generation is newer than the one in use"),
            "{s}"
        );
        let s = cleanup(&d, Some(30), false, &p, false);
        assert!(
            s.contains("2 older generations could go too: --older-than 0d"),
            "{s}"
        );
        // None a month old (the dev VM's, made a week before): 30 days
        // would take nothing, so it isn't offered.
        let week = |g: u32| report::CleanupGeneration {
            created: Some(1_000_000 - 7 * 86_400),
            ..generation(g, true, false)
        };
        let recent = report::CleanupDoc {
            generated_at: 1_000_000,
            ..doc(vec![week(1), week(2), generation(5, false, false)])
        };
        let s = cleanup(&recent, None, false, &p, false);
        assert!(
            s.contains(
                "2 older generations could go too: add --older-than 0d (none is 30 days old)."
            ),
            "{s}"
        );
        assert!(!s.contains("30d"), "{s}");
        // Every older one going: newer ones never do by a flag.
        let d = doc(vec![
            generation(1, true, true),
            generation(2, true, true),
            generation(5, false, false),
        ]);
        let s = cleanup(&d, Some(0), false, &p, false);
        assert!(!s.contains("--older-than"), "{s}");
        assert!(s.contains("only if ticked in the app"), "{s}");
        // A profile it won't empty: how to remove it by hand, each link
        // named.
        let l = trek_core::fixture::with_a_profile_of_its_own();
        let (_, d2) = report::cleanup_doc(&l, None, false);
        let s = cleanup(&d2, None, false, &p, false);
        assert!(s.contains("won't delete the generation in use"), "{s}");
        assert!(s.contains("rm /homes/alice/.local/state/nix/profiles/bench /homes/alice/.local/state/nix/profiles/bench-2-link"), "{s}");
        assert!(
            s.contains("stays while ~/trek/huge points at it too"),
            "{s}"
        );
        let piped = cleanup(&d2, None, false, &p, true);
        assert!(piped.contains("profiles.remove_by_hand"), "{piped}");
        assert!(piped.contains("profiles.also"), "{piped}");
        // A link too young for --older-than: --links was given already.
        let mut d = doc(vec![]);
        d.projects = vec![report::CleanupProject {
            folder: "/homes/me/app".into(),
            links: vec!["/homes/me/app/result".into()],
            made: None,
            frees_alone_bytes: 1 << 20,
            selected: false,
        }];
        let s = cleanup(&d, None, false, &p, false);
        assert!(
            s.contains("1 link your builds left keeps 1.0 MiB: --links removes them"),
            "{s}"
        );
        let s = cleanup(&d, Some(30), true, &p, false);
        assert!(!s.contains(": --links"), "{s}");
        assert!(s.contains("but none was made 30 or more days ago"), "{s}");
    }

    #[test]
    fn what_config_cant_show_is_said_piped_too() {
        let mut yours = trek_core::config::sample();
        yours.problem = Some("flake.nix: syntax error".into());
        yours.missing = vec![trek_core::config::Missing::FlakeNix];
        let doc = report::ConfigDoc {
            schema: 1,
            nix_trek_version: "0",
            generated_at: 0,
            config: yours,
            flake: None,
        };
        let p = Painter {
            color: false,
            truecolor: false,
        };
        let (problem, missing) = config_notes(&doc.config);
        let problem = problem.expect("the problem is said");
        assert_eq!(
            problem,
            "part of your config can't be read: flake.nix: syntax error"
        );
        assert_eq!(missing, ["not shown: anything set in flake.nix itself"]);
        // On a terminal, under the settings.
        let text = config(&doc, &p, false);
        assert!(text.contains(&format!("▲ {problem}")), "{text}");
        assert!(text.contains(&missing[0]), "{text}");
        // Piped, a line each is a setting: main.rs says these on stderr.
        let piped = config(&doc, &p, true);
        assert!(!piped.contains("can't be read"), "{piped}");
    }

    /// A long list piped is a plain list, split on ", "; that it's cut
    /// short is said on stderr. On a terminal the value says it.
    #[test]
    fn a_long_list_piped_is_only_its_things() {
        let mut yours = trek_core::config::sample();
        let s = (yours.files[0].settings.iter_mut())
            .find(|s| s.name == "users.users.me.extraGroups")
            .unwrap();
        s.value.text = "62".into();
        let doc = report::ConfigDoc {
            schema: 1,
            nix_trek_version: "0",
            generated_at: 0,
            config: yours,
            flake: None,
        };
        let p = Painter {
            color: false,
            truecolor: false,
        };
        let piped = config(&doc, &p, true);
        let line = piped.lines().find(|l| l.contains("extraGroups")).unwrap();
        assert_eq!(line.split('\t').nth(3), Some("wheel, audio"), "{line}");
        assert_eq!(
            config_cut(&doc.config),
            ["users.users.me.extraGroups in configuration.nix: the first 2 of 62 listed"]
        );
        let text = config(&doc, &p, false);
        // The text says a list as the app does: its count once, then its things.
        assert!(text.contains("62 items: wheel, audio …"), "{text}");
    }

    #[test]
    fn find_says_what_would_stop_a_package() {
        let l = trek_core::fixture::loaded();
        let list = trek_core::nixpkgs::Packages::sample();
        let doc = report::find_doc(&l, Some(&list), "xnest");
        let p = Painter {
            color: false,
            truecolor: false,
        };
        let s = find(&doc, &p, false);
        let row = s.lines().find(|l| l.contains("xnest 1.0")).unwrap();
        assert!(row.ends_with("▲ not for this machine"), "{s}");
        let to_get = s.split("to get xnest").nth(1).unwrap();
        let first = to_get.lines().nth(1).unwrap();
        assert_eq!(first, "  ▲ Not made for this kind of machine.", "{s}");
    }

    #[test]
    fn find_says_piped_when_a_list_is_cut_short() {
        let l = trek_core::fixture::loaded();
        let list = trek_core::nixpkgs::Packages::sample();
        let mut doc = report::find_doc(&l, Some(&list), "xnest");
        assert_eq!(find_notes(&doc), Vec::<String>::new());
        doc.store_total = doc.store.len() + 1200;
        let notes = find_notes(&doc);
        let n = doc.store.len();
        assert_eq!(
            notes,
            [format!(
                "the first {n} of {} matches in your store are listed; more words narrow it",
                count(doc.store_total as u64)
            )]
        );
    }

    #[test]
    fn rebuilt_packages_say_how_their_size_changed() {
        let z = |name: &str, bytes_before, bytes_after| trek_core::update::Sized {
            name: name.into(),
            bytes_before,
            bytes_after,
        };
        let names = ["curl".to_string(), "zlib".into(), "git".into()];
        let sized = [z("curl", 100, 300), z("git", 50, 50)];
        let mut piped = String::new();
        plain_brought_rebuilt_more(&mut piped, &[], &names, &sized, &[]);
        assert_eq!(
            piped,
            "curl\t\t\trebuilt\t100\t300\nzlib\t\t\trebuilt\ngit\t\t\trebuilt\t50\t50\n"
        );
        let p = Painter {
            color: false,
            truecolor: false,
        };
        let mut text = String::new();
        rebuilt_and_more(&mut text, &p, 8, (3, 1 << 20, &names), &sized, &[]);
        let delta = trek_core::format::delta(100, 300);
        let listed = text.lines().nth(1).unwrap();
        assert_eq!(listed, format!("  curl {delta}, zlib, git"), "{text}");
    }

    #[test]
    fn find_tells_a_recipe_from_the_program() {
        let l = trek_core::fixture::with_a_lone_recipe();
        let doc = report::find_doc(&l, None, "vimpager");
        let p = Painter {
            color: false,
            truecolor: false,
        };
        let s = find(&doc, &p, false);
        assert!(s.contains("vimpager-2.06.drv  recipe"), "{s}");
        // Piped, its size last, as the JSON has it.
        let piped = find(&doc, &p, true);
        let kinds: Vec<String> = doc.store[0].kept_by.iter().flatten().map(col).collect();
        let (path, kinds) = (&doc.store[0].path.path, kinds.join(","));
        let line = format!("store\tvimpager-2.06.drv\t{path}\t3000\t{kinds}\n");
        assert_eq!(piped, line);
    }

    /// Two of one name in `find` read apart, by the start of their hashes
    /// as everywhere, and each says in words whether something keeps it.
    #[test]
    fn find_tells_twins_apart_and_says_their_state() {
        let l = trek_core::fixture::with_a_side_output_and_twins();
        let s = &l.snapshot;
        let doc = report::find_doc(&l, None, "curl");
        let p = Painter {
            color: false,
            truecolor: false,
        };
        let text = find(&doc, &p, false);
        // The store's lines, in the document's order.
        let lines: Vec<&str> = text.lines().skip(1).take_while(|t| !t.is_empty()).collect();
        assert_eq!(lines.len(), doc.store.len(), "{text}");
        let distinct: std::collections::HashSet<&&str> = lines.iter().collect();
        assert_eq!(distinct.len(), lines.len(), "{text}");
        let mut states = std::collections::HashSet::new();
        for (f, line) in doc.store.iter().zip(&lines) {
            let id = s.lookup(&f.path.path).unwrap();
            if let Some(hash) = s.twin_hash(id) {
                assert!(line.contains(&format!("{hash}…")), "{line}");
            }
            let state = report::state_words(f.kept_by.as_deref().unwrap());
            assert!(
                line.ends_with(&format!("  {state}")),
                "want {state:?}: {line}"
            );
            states.insert(state);
        }
        // Kept and garbage both, so the words are tested apart.
        assert!(states.len() > 1 && states.contains("garbage"), "{text}");
    }

    #[test]
    fn a_recipe_doesnt_say_where_it_came_from() {
        let l = trek_core::fixture::with_a_recipe();
        let p = Painter {
            color: false,
            truecolor: false,
        };
        let at = |n: &str| (0..l.snapshot.len() as u32).find(|&v| l.snapshot.display_name(v) == n);
        let (recipe, result) = (at("hello-2.12.drv").unwrap(), at("hello-2.12").unwrap());
        for plain in [true, false] {
            assert!(
                !impact(&l, recipe, &report::impact_doc(&l, recipe), &p, plain).contains("came"),
                "{plain}"
            );
            assert!(
                impact(&l, result, &report::impact_doc(&l, result), &p, plain).contains("came"),
                "{plain}"
            );
        }
        assert!(report::impact_doc(&l, recipe).came_from.is_none());
    }

    #[test]
    fn impact_and_why_count_the_same_direct_users() {
        let l = trek_core::fixture::loaded();
        let p = Painter {
            color: false,
            truecolor: false,
        };
        let mut e = trek_core::explore::Explorer::new(&l.snapshot);
        let heading = |s: &str| {
            s.lines()
                .find(|l| l.starts_with("USED DIRECTLY BY"))
                .map(|l| l.split("  ").next().unwrap().to_string())
        };
        // A kept path that garbage uses too.
        let id = (0..l.snapshot.len() as u32)
            .find(|&v| {
                let d = report::impact_doc(&l, v);
                !d.garbage && !d.direct_users.is_empty() && d.garbage_direct_users > 0
            })
            .unwrap();
        let (i, w) = (
            impact(&l, id, &report::impact_doc(&l, id), &p, false),
            why(&report::why_doc(&l, &mut e, id, &[]), &p, false),
        );
        assert_eq!(heading(&i), heading(&w), "{i}\n{w}");
        // Both list every user, the garbage ones last, each with its
        // state in words: the same lines, under the same note.
        let users = |s: &str| -> Vec<String> {
            let from = s
                .lines()
                .position(|l| l.starts_with("USED DIRECTLY BY"))
                .unwrap();
            s.lines()
                .skip(from)
                .take_while(|l| !l.is_empty())
                .map(String::from)
                .collect()
        };
        assert_eq!(users(&i), users(&w), "{i}\n{w}");
        let last = users(&i).last().cloned().unwrap();
        assert!(last.contains(" garbage "), "{i}");
        assert!(!i.contains("not listed"), "{i}");
    }

    /// Who asked for it comes first, as in the app; piped and in JSON too.
    #[test]
    fn why_says_who_asked_for_it() {
        use trek_core::installed::{Item, Kind, Origin, Place};
        let l = trek_core::fixture::loaded();
        let p = Painter {
            color: false,
            truecolor: false,
        };
        let id = (0..l.snapshot.len() as u32)
            .find(|&v| l.analysis.mask[v as usize] != 0)
            .unwrap();
        let places = [Place {
            kind: Kind::Config,
            title: String::new(),
            note: None,
            items: vec![Item {
                name: "x".into(),
                version: String::new(),
                path: Some(id),
                paths: vec![id],
                bytes: 1,
                takes: 1,
                origin: Some(Origin::Listed {
                    file: "hosts/laptop.nix".into(),
                }),
                wraps: None,
            }],
        }];
        let mut e = trek_core::explore::Explorer::new(&l.snapshot);
        let d = report::why_doc(&l, &mut e, id, &places);
        let text = why(&d, &p, false);
        let said = "you asked for it, in hosts/laptop.nix";
        assert_eq!(text.lines().nth(2), Some(said), "{text}");
        let piped = why(&d, &p, true);
        // After what came before it; the text's layout lines follow.
        assert_eq!(
            piped.lines().find(|l| l.starts_with("who_asked\t")),
            Some(format!("who_asked\t{said}\tlisted\thosts/laptop.nix").as_str()),
            "{piped}"
        );
        let v = serde_json::to_value(&d).unwrap();
        assert_eq!(v["who_asked"]["says"], said);
        assert_eq!(v["who_asked"]["origin"]["file"], "hosts/laptop.nix");
        // Nothing known, nothing said.
        let d = report::why_doc(&l, &mut e, id, &[]);
        assert!(d.who_asked.is_none());
        assert!(!why(&d, &p, true).contains("who_asked"));
    }

    /// `why A --depends-on B`: the question as its title, the chain from A
    /// as a staircase, Nix's same question to check it; nothing of what
    /// keeps B, which is `why B`'s. Piped, the `from` line comes last.
    #[test]
    fn why_from_a_path_shows_the_chain_from_it() {
        let p = Painter {
            color: false,
            truecolor: false,
        };
        // Every pair of paths one leads to, with the shortest route.
        let pairs = |l: &trek_core::load::Loaded| -> Vec<(u32, u32, Vec<u32>)> {
            let s = &l.snapshot;
            let mut e = trek_core::explore::Explorer::new(s);
            let all = (0..s.len() as u32).flat_map(|a| (0..s.len() as u32).map(move |b| (a, b)));
            all.filter(|(a, b)| a != b)
                .filter_map(|(a, b)| Some((a, b, e.route_between(s, a, b)?)))
                .collect()
        };
        // hello → hello-share → hello-data → hello-doc.patch.
        let l = trek_core::fixture::with_a_recipe();
        let s = &l.snapshot;
        let mut e = trek_core::explore::Explorer::new(s);
        let found = pairs(&l);
        let longest = found.iter().max_by_key(|p| p.2.len()).unwrap();
        assert!(longest.2.len() >= 3, "a route with a step between");
        let (a, b, route) = longest;
        let d = report::why_from_doc(&l, &mut e, (*a, Default::default()), *b, &[]).unwrap();
        let text = why(&d, &p, false);
        let (na, nb) = (s.display_name(*a), s.display_name(*b));
        assert_eq!(
            text.lines().next(),
            Some(format!("WHY DOES {na} DEPEND ON {nb}").as_str()),
            "{text}"
        );
        let mut stairs = format!(
            "SHORTEST ROUTE\n  {}  {}\n",
            s.display_name(route[0]),
            s.full_path(route[0])
        );
        for (i, &v) in route.iter().enumerate().skip(1) {
            let pad = "  ".repeat(i);
            let (n, at) = (s.display_name(v), s.full_path(v));
            stairs.push_str(&format!("  {pad}└ {n}  {at}\n"));
        }
        assert!(text.contains(&stairs), "{text}");
        let nix = format!("why-depends {} {}", s.full_path(*a), s.full_path(*b));
        assert!(text.contains(&nix), "{text}");
        for roots in ["KEPT ALIVE", "ROOT", "USED DIRECTLY"] {
            assert!(!text.contains(roots), "{text}");
        }
        let piped = why(&d, &p, true);
        // Its columns: path, name, size, the name asked by, what it's called.
        let from = format!("from\t{}\t{na}\t", s.full_path(*a));
        let last: Vec<&str> = piped.lines().rev().take(2).collect();
        assert!(last[1].starts_with(&from), "{piped}");
        let called = trek_core::report::start_called(&l, *a);
        assert!(last[1].ends_with(&format!("\t{called}")), "{piped}");
        // Then the answer, as the text has it first.
        assert!(
            last[0].starts_with(&format!("through\t{na} needs it through ")),
            "{piped}"
        );
        assert!(
            text.lines()
                .nth(1)
                .is_some_and(|l| l.starts_with(&format!("{na} needs it through "))),
            "{text}"
        );
        assert!(
            piped.contains(&format!("path\t{}", s.full_path(*b))),
            "{piped}"
        );
        // Every route, counted from A and named so: a system has two ways
        // to glibc.
        let l = trek_core::fixture::loaded();
        let s = &l.snapshot;
        let mut e = trek_core::explore::Explorer::new(s);
        let found = pairs(&l);
        let many = found
            .iter()
            .find(|(a, b, _)| trek_core::routes::all(s, *a, *b).is_some_and(|r| r.count > 1));
        let (a, b, _) = many.expect("the fixture has two paths with two routes");
        let d = report::why_from_doc(&l, &mut e, (*a, Default::default()), *b, &[])
            .unwrap()
            .with_all_routes(&l);
        let text = why(&d, &p, false);
        // The start as every face calls it ("system 1"), not its path's name.
        let called = trek_core::report::start_called(&l, *a);
        let head = format!("FROM {}", called.to_uppercase());
        assert!(text.lines().any(|h| h.contains(&head)), "{text}");
        assert!(text.contains(" why-depends --all "), "{text}");
    }

    /// What nixpkgs says it is, after the answer and marked as nixpkgs';
    /// piped and in JSON too; nothing at all without it.
    #[test]
    fn why_says_what_nixpkgs_says_it_is() {
        let l = trek_core::fixture::loaded();
        let p = Painter {
            color: false,
            truecolor: false,
        };
        let mut e = trek_core::explore::Explorer::new(&l.snapshot);
        let mut d = report::why_doc(&l, &mut e, 0, &[]);
        assert!(!why(&d, &p, false).contains("Unicode string library"));
        assert!(!why(&d, &p, true).contains("nixpkgs"));
        assert!(serde_json::to_value(&d).unwrap().get("nixpkgs").is_none());
        d.nixpkgs = Some(trek_core::describe::Description {
            text: "Unicode string library".into(),
            channel: "nixos-25.11".into(),
            matched: "name",
            version: "1.4.1".into(),
            attr: "libunistring".into(),
        });
        let text = why(&d, &p, false);
        let said = "Unicode string library (described for 1.4.1)";
        assert_eq!(text.lines().nth(2), Some(said), "{text}");
        let piped = why(&d, &p, true);
        assert_eq!(
            piped.lines().last(),
            Some("nixpkgs\tUnicode string library\tnixos-25.11\tname\t1.4.1\tlibunistring"),
            "{piped}"
        );
        let v = serde_json::to_value(&d).unwrap();
        assert_eq!(v["nixpkgs"]["match"], "name");
        assert_eq!(v["nixpkgs"]["version"], "1.4.1");
        // `impact` too, under its name, as the inspector.
        let mut i = report::impact_doc(&l, 0);
        i.nixpkgs = d.nixpkgs.clone();
        let text = impact(&l, 0, &i, &p, false);
        assert_eq!(text.lines().nth(1), Some(said), "{text}");
        let piped = impact(&l, 0, &i, &p, true);
        assert!(
            piped
                .lines()
                .last()
                .unwrap()
                .starts_with("nixpkgs\tUnicode"),
            "{piped}"
        );
        assert_eq!(
            serde_json::to_value(&i).unwrap()["nixpkgs"]["attr"],
            "libunistring"
        );
    }

    /// The meter says kept, shared and garbage as the app's store bar does:
    /// solid in colour, and without colour in the app's fills, where ▓ is
    /// kept, not shared.
    #[test]
    fn the_meter_fills_as_the_app_does() {
        let plain = Painter {
            color: false,
            truecolor: false,
        };
        assert_eq!(meter(&plain, 4, 3, 3, 10), "▓▓▓▓▒▒▒░░░");
        let painted = Painter {
            color: true,
            truecolor: true,
        };
        let m = meter(&painted, 4, 3, 3, 10);
        assert_eq!(m.matches('█').count(), 10, "{m}");
        assert!(m.starts_with(&painted.paint(Token::Live, "████")), "{m}");
    }
    #[test]
    fn every_route_says_what_holds_it_with_paths_to_follow() {
        let l = trek_core::fixture::loaded();
        let p = Painter {
            color: false,
            truecolor: false,
        };
        let mut e = trek_core::explore::Explorer::new(&l.snapshot);
        // A path with more than one route from its root.
        let doc = (0..l.snapshot.len() as u32)
            .map(|v| report::why_doc(&l, &mut e, v, &[]).with_all_routes(&l))
            .find(|d| d.all_routes.as_ref().is_some_and(|a| a.routes.count > 1))
            .unwrap();
        let a = doc.all_routes.as_ref().unwrap();
        let t = why(&doc, &p, false);
        assert!(t.contains("ROUTES FROM THE ROOT"), "{t}");
        assert!(t.contains(&a.held_heading.to_uppercase()), "{t}");
        // The root is named, as the shortest route names it.
        let from = doc.route_from.as_ref().unwrap();
        let mark = from.shape().mark();
        assert!(t.contains(&format!("{mark} {}", from.description)), "{t}");
        assert!(t.contains(&format!("⋮ {}", a.via)), "{t}");
        // Each holder's line ends with its store path, to go up a step.
        for h in &a.held_by {
            assert!(
                t.lines()
                    .any(|l| l.ends_with(&h.path.path) && l.contains("route")),
                "{}: {t}",
                h.path.path
            );
        }
        // Together they carry every route.
        let sum: u64 = a.held_by.iter().map(|h| h.held.routes).sum();
        assert_eq!(sum, a.routes.count);
        // The check against Nix is its own --all.
        assert!(t.contains("nix why-depends --all "), "{t}");
    }

    #[test]
    fn piped_lines_are_named_as_the_json_is() {
        fn json<T: serde::Serialize>(d: T) -> serde_json::Value {
            serde_json::to_value(d).unwrap()
        }
        let l = trek_core::fixture::loaded();
        let p = Painter {
            color: false,
            truecolor: false,
        };
        let mut e = trek_core::explore::Explorer::new(&l.snapshot);
        let id = (0..l.snapshot.len() as u32)
            .find(|&v| !report::impact_doc(&l, v).held_by.is_empty())
            .unwrap();
        let has = |json: &serde_json::Value, name: &str| {
            let mut v = json;
            for part in name.split('.') {
                // Inside a list, each entry's fields.
                let inside = v.as_array().and_then(|a| a.first()).unwrap_or(v);
                match inside.get(part) {
                    Some(x) => v = x,
                    None => return false,
                }
            }
            true
        };
        for (text, doc) in [
            (status(&l, &p, true), json(report::status(&l))),
            (
                impact(&l, id, &report::impact_doc(&l, id), &p, true),
                json(report::impact_doc(&l, id)),
            ),
            (
                why(
                    &report::why_doc(&l, &mut e, id, &[]).with_all_routes(&l),
                    &p,
                    true,
                ),
                json(report::why_doc(&l, &mut e, id, &[]).with_all_routes(&l)),
            ),
            (
                closure(&report::closure_doc(&l, &mut e, id, true), &p, true),
                json(report::closure_doc(&l, &mut e, id, true)),
            ),
        ] {
            for line in text.lines() {
                let name = line.split('\t').next().unwrap();
                assert!(has(&doc, name), "`{name}` isn't in the JSON:\n{text}");
            }
        }
    }

    #[test]
    fn piped_status_carries_the_system_and_where_it_was_read() {
        let mut l = trek_core::fixture::loaded();
        l.system.boot = Some(trek_core::system::Boot {
            path: "/boot".into(),
            free_bytes: 400,
            kernel_bytes: 50,
            unused: vec!["/boot/kernels/old".into()],
            unused_bytes: 30,
        });
        let p = Painter {
            color: false,
            truecolor: false,
        };
        let text = status(&l, &p, true);
        let doc = serde_json::to_value(report::status(&l)).unwrap();
        // Every field of both, by its dotted name, deepest first.
        fn leaves(v: &serde_json::Value, name: &str, out: &mut Vec<String>) {
            match v.as_object() {
                Some(m) => m
                    .iter()
                    .for_each(|(k, v)| leaves(v, &format!("{name}.{k}"), out)),
                None => out.push(name.to_string()),
            }
        }
        let mut names = Vec::new();
        leaves(&doc["system"], "system", &mut names);
        leaves(&doc["provenance"], "provenance", &mut names);
        assert!(names.contains(&"system.boot.unused".to_string()));
        for n in &names {
            let line = format!("\n{n}\t");
            assert!(text.contains(&line), "`{n}` isn't piped:\n{text}");
        }
        assert!(text.contains("\nsystem.os\tlinux\n"), "{text}");
        assert!(text.contains("\nsystem.boot.unused\t/boot/kernels/old\n"));
        assert!(text.contains("\nsystem.keep_derivations\ttrue\n"));
        // At the end, after what was there before.
        let limits = text.rfind("\nroots.unresolved\t").unwrap();
        assert!(text.find("\nsystem.os\t").unwrap() > limits, "{text}");
        // Without the roots too.
        l.roots_error = Some("no".into());
        assert!(status(&l, &p, true).contains("\nprovenance.roots_elevated\tfalse\n"));
    }

    #[test]
    fn installed_shows_what_the_app_shows() {
        let l = trek_core::fixture::loaded();
        let p = Painter {
            color: false,
            truecolor: false,
        };
        let mut doc = report::installed_doc(&l, None);
        // What only it needs makes it bigger than its own paths.
        let i = doc
            .groups
            .iter_mut()
            .flat_map(|g| &mut g.packages)
            .find(|i| i.path.is_some())
            .unwrap();
        i.takes_bytes = i.bytes + (7 << 30);
        let (name, takes) = (i.name.clone(), bytes(i.takes_bytes));
        let s = installed(&doc, &p, false);
        assert!(s.contains("takes up"), "{s}");
        let line = s.lines().find(|l| l.contains(&name)).unwrap();
        assert!(line.contains(&takes), "{line}");
        // What the config brings, and what the groups hide: as on home.
        doc.config_cost.asks = vec![trek_core::installed::Asks {
            file: "configuration.nix".into(),
            setting: Some("documentation.man.enable".into()),
            packages: vec!["man-db".into()],
            bytes: 13 << 20,
        }];
        doc.config_cost.nixos_bytes = 300 << 20;
        doc.worth_knowing.versions = vec!["fuse".into()];
        let s = installed(&doc, &p, false);
        assert!(s.contains("what your config brings"), "{s}");
        let line = s
            .lines()
            .find(|l| l.contains("documentation.man.enable"))
            .unwrap();
        assert!(
            line.contains("13.0 MiB") && line.contains("1 package"),
            "{line}"
        );
        assert!(s.contains("NixOS by itself"), "{s}");
        assert!(s.contains("1 in more than one version: fuse"), "{s}");
        let piped = installed(&doc, &p, true);
        assert!(
            piped.contains(
                "config_cost\tconfiguration.nix\tdocumentation.man.enable\t13631488\tman-db"
            ),
            "{piped}"
        );
        assert!(piped.contains("nixos_cost\t\t\t314572800\t0"), "{piped}");
        assert!(piped.contains("several_versions\tfuse"), "{piped}");
    }

    /// What a package wraps and its paths, as the app's card says them;
    /// piped, at the end of its line.
    #[test]
    fn installed_says_what_a_package_wraps_and_its_paths() {
        let l = trek_core::fixture::loaded();
        let p = Painter {
            color: false,
            truecolor: false,
        };
        let mut doc = report::installed_doc(&l, None);
        let i = (doc.groups.iter_mut())
            .flat_map(|g| &mut g.packages)
            .find(|i| i.path.is_some())
            .unwrap();
        let wrapped = format!("/nix/store/{}-vscodium-1.143", "v".repeat(32));
        i.wraps = Some(wrapped.clone());
        i.paths = vec!["/nix/store/a-x".into(), "/nix/store/b-x-man".into()];
        let name = i.name.clone();
        let s = installed(&doc, &p, false);
        let line = s.lines().find(|l| l.contains(&name)).unwrap();
        assert!(line.ends_with("wraps vscodium-1.143 · 2 paths"), "{line}");
        let piped = installed(&doc, &p, true);
        let line = piped
            .lines()
            .find(|l| l.split('\t').nth(1) == Some(name.as_str()))
            .unwrap();
        let end = format!("\t/nix/store/a-x,/nix/store/b-x-man\t{wrapped}");
        assert!(line.ends_with(&end), "{line}");
    }

    /// How many recipes a root frees, as the app's "1,601 recipes": in the
    /// text, and at the end of the piped lines.
    #[test]
    fn roots_say_how_many_recipes() {
        let l = trek_core::fixture::with_a_recipe();
        let p = Painter {
            color: false,
            truecolor: false,
        };
        let h = (l.analysis.holders.iter())
            .position(|h| h.recipes == 1)
            .unwrap();
        let desc = report::describe_holder(&l, h);
        let s = roots(&l, &p, false);
        let line = s.lines().find(|x| x.contains(&desc)).unwrap();
        assert!(line.contains(" of it 1 recipe"), "{line}");
        let piped = roots(&l, &p, true);
        let line = piped.lines().find(|x| x.contains(&desc)).unwrap();
        assert!(line.contains("\t1\t"), "{line}");
        assert_eq!(line.split('\t').count(), 9, "{line}");
        let doc = report::holder_doc(&l, h);
        assert_eq!(holder_cols(&doc)[6], "1");
    }

    #[test]
    fn the_text_warns_with_the_apps_mark() {
        let mut l = trek_core::fixture::loaded();
        l.roots_error = Some("permission denied".into());
        let p = Painter {
            color: false,
            truecolor: false,
        };
        let s = status(&l, &p, false);
        assert!(s.contains("▲ could not read GC roots"), "{s}");
    }

    /// A root another kind keeps too says what, as the app's frees page.
    #[test]
    fn roots_say_what_keeps_a_root_that_frees_nothing() {
        let l = trek_core::fixture::with_firefox_kept_by_a_result();
        let p = Painter {
            color: false,
            truecolor: false,
        };
        let s = super::roots(&l, &p, false);
        let line = s.lines().find(|l| l.contains("ff/result")).unwrap();
        assert!(
            line.ends_with("frees nothing: the system generations keep it too"),
            "{s}"
        );
        // Piped and in JSON, the same words, at the line's end.
        let piped = super::roots(&l, &p, true);
        let line = piped.lines().find(|l| l.contains("ff/result")).unwrap();
        assert!(
            line.ends_with("\tfrees nothing: the system generations keep it too"),
            "{line}"
        );
        let doc = report::roots_doc(&l);
        let h = doc
            .holders
            .iter()
            .find(|h| h.description.contains("ff/result"));
        let why = h.unwrap().frees_nothing.as_deref();
        assert_eq!(
            why,
            Some("frees nothing: the system generations keep it too")
        );
        let frees = doc.holders.iter().find(|h| !h.held_elsewhere).unwrap();
        assert_eq!(frees.frees_nothing, None);
    }

    #[test]
    fn roots_being_built_arent_called_stale() {
        let l = trek_core::fixture::loaded();
        let ctx = trek_core::roots::Context::default();
        let mut roots = l.roots;
        let not_yet = |n: &str| format!("/nix/store/{}-{n}", "z".repeat(32));
        roots.push(trek_core::roots::classify(
            "{censored}",
            not_yet("building"),
            &ctx,
        ));
        roots.push(trek_core::roots::classify(
            "/homes/a/x/result",
            not_yet("gone"),
            &ctx,
        ));
        let l = Loaded::from_parts(l.snapshot, roots, l.system);
        let p = Painter {
            color: false,
            truecolor: false,
        };
        let s = super::roots(&l, &p, false);
        assert!(
            s.contains("1 root points at a path being built or fetched right now"),
            "{s}"
        );
        assert!(
            s.contains("1 root points at a path that isn't in the store: a stale link"),
            "{s}"
        );
    }

    #[test]
    fn piped_compare_tells_added_from_removed_and_names_the_kernel() {
        let l = trek_core::fixture::loaded();
        let h = trek_core::history::history(&l);
        let pair = trek_core::compare::Pair::new(&h[0], 1, 2).unwrap();
        let mut doc = report::compare_doc(&l, &pair);
        let change = |old: Option<&str>, new: Option<&str>| trek_core::update::Change {
            name: "nixos-help".into(),
            old: old.map(String::from),
            new: new.map(String::from),
            yours: None,
            origin: None,
            dependency: false,
            inside: None,
            brought: vec![],
            bytes: None,
            via: None,
            was_there: false,
            bytes_before: None,
            bytes_after: None,
            path: None,
        };
        doc.changes = vec![change(None, Some("")), change(Some(""), None)];
        doc.kernel = Some(("6.12.1".into(), "6.12.2".into()));
        // Only the lines this is about.
        (doc.more, doc.rebuilt_names, doc.pieces) = (vec![], vec![], vec![]);
        let p = Painter {
            color: false,
            truecolor: false,
        };
        let lines: Vec<String> = compare(&doc, "", &p, true)
            .lines()
            .map(String::from)
            .collect();
        assert_eq!(
            lines,
            [
                "nixos-help\t\tadded\tpackage",
                "nixos-help\tremoved\t\tpackage",
                "kernel\t6.12.1\t6.12.2\tkernel",
                "closure\t280010000\t290010000\tclosure_bytes",
            ]
        );
    }

    fn rebuild_doc(applied: Option<bool>, problems: &[&str]) -> report::PreviewDoc {
        let preview = trek_core::update::Preview {
            problems: problems.iter().map(|s| s.to_string()).collect(),
            rebuild: Some(trek_core::rebuild::Rebuild {
                applied,
                ..Default::default()
            }),
            ..Default::default()
        };
        let check = trek_core::update::Check {
            targets: vec![trek_core::update::Target::rebuild()],
            ..Default::default()
        };
        report::PreviewDoc::new(check, Some("rebuild".into()), Some(preview), None)
    }

    /// "1 more store change", as the app says it, not "1 … changes".
    #[test]
    fn more_store_changes_count_as_the_app_does() {
        let p = Painter {
            color: false,
            truecolor: false,
        };
        let c = trek_core::update::Change {
            name: "unit-foo.service".into(),
            ..Default::default()
        };
        for (n, said) in [
            (1, "1 more store change, without versions"),
            (2, "2 more store changes, without versions"),
        ] {
            let mut o = String::new();
            rebuilt_and_more(&mut o, &p, 20, (0, 0, &[]), &[], &vec![c.clone(); n]);
            assert_eq!(o.lines().next(), Some(said), "{o}");
        }
    }

    /// What the cost finds beyond the preview, piped as on the screen:
    /// once, not again when the preview names it already.
    #[test]
    fn piped_a_change_the_cost_finds_too_is_said_once() {
        use trek_core::update::Change;
        let change = |name: &str| Change {
            name: name.into(),
            old: Some("1".into()),
            new: Some("2".into()),
            ..Change::default()
        };
        let p = trek_core::update::Preview {
            changes: vec![change("nss")],
            ..Default::default()
        };
        let cost = trek_core::cost::Cost {
            dependencies: vec![change("nss"), change("nspr")],
            ..Default::default()
        };
        let check = trek_core::update::Check::sample();
        let doc = report::PreviewDoc::new(
            check,
            Some("nixos-unstable".into()),
            Some(p),
            Some(Ok(cost)),
        );
        let p = Painter {
            color: false,
            truecolor: false,
        };
        let piped = preview(&doc, &p, true);
        let lines = |s: &str, name: &str| s.lines().filter(|l| l.starts_with(name)).count();
        assert_eq!(lines(&piped, "nss\t"), 1, "{piped}");
        assert_eq!(lines(&piped, "nspr\t"), 1, "{piped}");
        let text = preview(&doc, &p, false);
        let said = text
            .lines()
            .filter(|l| l.trim_start().starts_with("~ nss "));
        assert_eq!(said.count(), 1, "{text}");
    }

    /// What only a package of yours needs is yours, in each face as in the
    /// app: chromium, which your chromium-libsecret wraps, and nss inside
    /// your firefox; not nspr, which nothing of yours alone needs.
    #[test]
    fn what_only_yours_needs_is_yours_in_every_face() {
        use trek_core::update::{Change, mark_yours};
        let change = |name: &str, yours: Option<bool>, dependency: bool| Change {
            name: name.into(),
            old: Some("1".into()),
            new: Some("2".into()),
            yours,
            dependency,
            ..Change::default()
        };
        let mut p = trek_core::update::Preview {
            changes: vec![
                change("chromium-libsecret", Some(true), false),
                change("chromium", None, true),
                Change {
                    inside: Some("firefox".into()),
                    ..change("nss", None, true)
                },
                change("nspr", None, true),
            ],
            ..Default::default()
        };
        let mine: std::collections::BTreeSet<String> = ["firefox".to_string()].into();
        let changes = p.changes.clone();
        mark_yours(&changes, &mut p.changes, Some(&mine));
        let doc = report::PreviewDoc::new(
            trek_core::update::Check::sample(),
            Some("nixos-unstable".into()),
            Some(p),
            None,
        );
        let json = serde_json::to_value(&doc).unwrap();
        let yours = |n: &str| {
            let c = json["preview"]["changes"].as_array().unwrap();
            c.iter().find(|c| c["name"] == n).unwrap()["yours"].clone()
        };
        assert_eq!(yours("chromium"), true);
        assert_eq!(yours("nss"), true);
        assert!(yours("nspr").is_null());
        let p = Painter {
            color: false,
            truecolor: false,
        };
        let piped = preview(&doc, &p, true);
        let kind = |n: &str| {
            let l = piped
                .lines()
                .find(|l| l.starts_with(&format!("{n}\t")))
                .unwrap();
            l.split('\t').nth(3).unwrap().to_string()
        };
        assert_eq!(
            [kind("chromium"), kind("nss"), kind("nspr")],
            ["yours", "yours", "dependency"]
        );
        let text = preview(&doc, &p, false);
        let at = |s: &str| text.find(s).unwrap_or_else(|| panic!("{s}:\n{text}"));
        assert!(at("chromium ") < at("everything else"), "{text}");
        assert!(at("nss ") < at("everything else"), "{text}");
        assert!(at("nspr ") > at("everything else"), "{text}");
    }

    #[test]
    fn a_guess_among_several_nixpkgs_says_so() {
        let mut check = trek_core::update::Check::sample();
        check.have.of_several = vec!["nixpkgs-stable".into(), "nixpkgs-unstable".into()];
        let doc = report::PreviewDoc::new(check, None, None, None);
        let p = Painter {
            color: false,
            truecolor: false,
        };
        let s = preview(&doc, &p, false);
        let said = "▲ a guess: nixpkgs-stable, one of 2 in your flake";
        assert!(s.contains(said), "{s}");
    }

    #[test]
    fn a_channel_guessed_from_the_version_is_said_in_every_form() {
        let said = "couldn't read root's channel list: assuming nixos-25.11 \
                    (a -small channel would look the same)";
        let p = Painter {
            color: false,
            truecolor: false,
        };
        let mut check = trek_core::update::Check::sample();
        // Read from a list, or a flake: not a word.
        let doc = report::PreviewDoc::new(check.clone(), None, None, None);
        assert!(!preview(&doc, &p, false).contains("root's channel list"));
        assert!(!preview(&doc, &p, true).contains("channel_guessed"));
        check.have.channel_guessed = true;
        let doc = report::PreviewDoc::new(check, None, None, None);
        let text = preview(&doc, &p, false);
        assert!(text.contains(&format!("▲ {said}")), "{text}");
        // Piped: a last line of its own kind, and the words on stderr.
        let piped = preview(&doc, &p, true);
        let last = piped.lines().last().unwrap();
        assert_eq!(last, "nixos-25.11\t\t\tchannel_guessed", "{piped}");
        let notes = preview_notes(&doc, Kind::Latest, true);
        assert!(notes.contains(&said.to_string()), "{notes:?}");
        let json = serde_json::to_value(&doc).unwrap();
        assert_eq!(json["have"]["channel_guessed"], true);
    }

    #[test]
    fn what_channels_nixos_org_didnt_answer_is_said_in_every_form() {
        let mut check = trek_core::update::Check::sample();
        let gone = "couldn't ask about nixos-unstable: channels.nixos.org answered 503";
        check.unreached = vec![gone.into()];
        check.targets.retain(|t| t.kind != Kind::Unstable);
        let doc = report::PreviewDoc::new(check, None, None, None);
        let p = Painter {
            color: false,
            truecolor: false,
        };
        assert!(preview(&doc, &p, false).contains(&format!("▲ {gone}")));
        let notes = preview_notes(&doc, Kind::Latest, true);
        assert!(notes.contains(&gone.to_string()), "{notes:?}");
        let json = serde_json::to_value(&doc).unwrap();
        assert_eq!(json["unreached"][0], gone);
    }

    #[test]
    fn piped_an_ended_release_isnt_called_the_latest() {
        // 25.11, the latest of it, gets no more updates; 26.11 is out.
        let mut check = trek_core::update::Check::sample();
        check.latest = Some(true);
        check.ended = true;
        check.targets.retain(|t| t.kind != Kind::Latest);
        let doc = report::PreviewDoc::new(check.clone(), None, None, None);
        let notes = preview_notes(&doc, Kind::Latest, true);
        assert_eq!(
            notes,
            [
                "that release gets no more updates",
                "NixOS 26.11 is out: nix-trek preview --release",
            ]
        );
        // The screen says the same.
        let p = Painter {
            color: false,
            truecolor: false,
        };
        let s = preview(&doc, &p, false);
        assert!(
            s.contains("▲ that release gets no more updates\nNixOS 26.11 is out"),
            "{s}"
        );
        // An update found on it is warned about too.
        let doc = report::PreviewDoc::new(
            check.clone(),
            Some("nixos-unstable".into()),
            Some(Default::default()),
            None,
        );
        let notes = preview_notes(&doc, Kind::Unstable, true);
        assert!(
            notes.contains(&"that release gets no more updates".into()),
            "{notes:?}"
        );
        // Not ended: the latest is the latest.
        check.ended = false;
        let doc = report::PreviewDoc::new(check, None, None, None);
        let notes = preview_notes(&doc, Kind::Latest, true);
        assert_eq!(notes[0], "that's the latest");
    }

    #[test]
    fn files_git_doesnt_know_beyond_those_named_are_counted() {
        let mut doc = rebuild_doc(Some(false), &[]);
        let r = doc.preview.as_mut().unwrap().rebuild.as_mut().unwrap();
        r.unknown_to_git = vec!["new.nix".into()];
        r.unknown_to_git_total = 4;
        let p = Painter {
            color: false,
            truecolor: false,
        };
        let s = preview(&doc, &p, false);
        assert!(
            s.contains("▲ + 3 more files Git doesn't know (git status)"),
            "{s}"
        );
        let notes = preview_notes(&doc, Kind::Rebuild, true);
        assert!(
            notes.contains(&"+ 3 more files Git doesn't know (git status)".into()),
            "{notes:?}"
        );
        let json = serde_json::to_value(&doc).unwrap();
        assert_eq!(json["preview"]["rebuild"]["unknown_to_git_total"], 4);
    }

    #[test]
    fn a_piped_rebuild_says_what_it_comes_to() {
        let p = Painter {
            color: false,
            truecolor: false,
        };
        let notes = |d: &report::PreviewDoc| preview_notes(d, Kind::Rebuild, true);
        // The same system.
        let same = rebuild_doc(Some(true), &[]);
        assert_eq!(notes(&same), ["nothing would change"]);
        assert_eq!(preview(&same, &p, true), "nothing\t\t\toutcome\n");
        // A config that wouldn't build isn't "nothing would change".
        let broken = rebuild_doc(None, &["my assertion"]);
        assert_eq!(notes(&broken), ["your config wouldn't build"]);
        assert_eq!(
            preview(&broken, &p, true),
            "would_not_build\t\t\toutcome\nmy assertion\t\t\tproblem\n"
        );
        let s = preview(&broken, &p, false);
        assert!(
            s.contains("▲ your config wouldn't build\n  my assertion\n"),
            "{s}"
        );
        assert!(!s.contains("would change"), "{s}");
        // A new group: something changes, though nothing can be named.
        let group = rebuild_doc(Some(false), &[]);
        assert_eq!(notes(&group), [UNNAMED]);
        assert_eq!(
            preview(&group, &p, true),
            format!("unnamed\t\t\toutcome\n{UNNAMED}\t\t\tother\n")
        );
        let s = preview(&group, &p, false);
        assert!(s.contains("with a rebuild, something would change"), "{s}");
        assert!(!s.contains("0 packages"), "{s}");
    }

    /// A store and roots whose every name a stranger could choose has an
    /// escape or a mark that turns text around in it: none of that
    /// reaches the terminal, whatever nix-trek says of them.
    #[test]
    fn no_escape_in_a_name_reaches_the_terminal() {
        use trek_core::fuzz::safe_to_print;
        use trek_core::roots::Context;
        use trek_core::store::Snapshot;
        let evil = "\u{1b}]0;pwned\u{7}\u{1b}[2J\u{202e}\u{9b}31m";
        let base = |c: char, n: &str| format!("{}-{n}", c.to_string().repeat(32));
        let at = |c: char, n: &str| format!("/nix/store/{}", base(c, n));
        // As nix path-info says them, signed by a cache with a name of its own.
        let path = |c: char, n: &str, refs: &[(char, &str)]| {
            let refs: Vec<String> = refs.iter().map(|&(c, n)| at(c, n)).collect();
            let sig = format!("cache{evil}-1:x");
            let info = serde_json::json!({"narSize": 1 << 20, "registrationTime": 1_700_000_000,
                "references": refs, "signatures": [sig]});
            (at(c, n), info)
        };
        let name = format!("hello{evil}-2.12");
        let lib = format!("lib{evil}");
        let all: serde_json::Map<String, serde_json::Value> = [
            path('a', "nixos-system-1", &[('h', &name), ('g', &lib)]),
            path('h', &name, &[('g', &lib)]),
            path('g', &lib, &[]),
            path('j', &format!("junk{evil}"), &[]),
            path('s', "source", &[]),
        ]
        .into_iter()
        .collect();
        let json = serde_json::to_vec(&all).unwrap();
        let snap = Snapshot::from_raw(trek_core::store::parse_path_info_json(&json).unwrap(), &[]);
        let ctx = Context {
            home: Some("/homes/alice".into()),
            ..Default::default()
        };
        // As Nix prints them.
        let held = [
            (
                "/nix/var/nix/profiles/system-1-link".to_string(),
                at('a', "nixos-system-1"),
            ),
            ("/run/current-system".into(), at('a', "nixos-system-1")),
            (format!("/homes/alice/x{evil}/result"), at('h', &name)),
            (
                format!("/homes/bob{evil}/.local/state/nix/profiles/p{evil}-2-link"),
                at('g', &lib),
            ),
            (
                format!("/nix/var/nix/profiles/per-user/b{evil}/profile-3-link"),
                at('h', &name),
            ),
            ("{censored}".into(), at('h', &name)),
            (format!("/tmp/other{evil}"), at('g', &lib)),
        ];
        let said: Vec<String> = held.iter().map(|(l, t)| format!("{l} -> {t}\n")).collect();
        let held = trek_core::roots::parse_roots(&said.concat(), &ctx);
        let mut system = trek_core::fixture::system();
        system.current_system = Some(at('a', "nixos-system-1"));
        let mut l = Loaded::from_parts(snap, held, system);
        l.ctx = ctx;
        let p = Painter {
            color: false,
            truecolor: false,
        };
        let mut said: Vec<(&str, String)> = Vec::new();
        for plain in [false, true] {
            said.push(("status", status(&l, &p, plain)));
            said.push(("roots", roots(&l, &p, plain)));
            let sh = trek_core::sharing::sharing(&l.snapshot, &l.analysis);
            said.push(("together", together(&l, &sh, &p, plain)));
            for garbage in [false, true] {
                let doc = report::paths_doc(&l, garbage, None);
                said.push(("paths", paths(&doc, &p, plain)));
            }
            let (_, doc) = report::cleanup_doc(&l, Some(0), true);
            said.push(("cleanup", cleanup(&doc, Some(0), true, &p, plain)));
            for id in 0..l.snapshot.len() as u32 {
                let mut e = trek_core::explore::Explorer::new(&l.snapshot);
                let doc = report::why_doc(&l, &mut e, id, &[]).with_all_routes(&l);
                said.push(("why", why(&doc, &p, plain)));
                let doc = report::impact_doc(&l, id);
                said.push(("impact", impact(&l, id, &doc, &p, plain)));
                for all in [false, true] {
                    let doc = report::closure_doc(&l, &mut e, id, all);
                    said.push(("closure", closure(&doc, &p, plain)));
                }
                let doc = report::compare_paths_doc(&l, 0, id);
                said.push(("compare", compare(&doc, "t", &p, plain)));
            }
            let doc = report::find_doc(&l, None, "hello");
            said.push(("find", find(&doc, &p, plain)));
        }
        for (what, s) in said {
            assert!(safe_to_print(&s), "{what}: {s:?}");
        }
    }

    /// Random stores (cycles, paths that refer to themselves, twins, odd
    /// names, recipes) held by random roots of every kind: every command's
    /// text, on a terminal and piped, is made without a panic.
    #[test]
    fn fuzzed_stores_are_described_safely() {
        use trek_core::fuzz::{Rng, safe_to_print};
        use trek_core::store::{RawPath, Snapshot};
        let names = [
            "nixos-system-1",
            "hello-2.12",
            "hello-2.12",
            "glibc-2.40",
            "x.drv",
            "source",
            "home-manager-generation",
            "system-path",
            "user-environment",
            "a-1-man",
            "",
            "nixos-system-x-25.11",
            "python3.13-numpy-2.5",
            "home-manager-path",
        ];
        let links = [
            "/nix/var/nix/profiles/system-{}-link",
            "/run/current-system",
            "/run/booted-system",
            "{censored}",
            "/proc/1/exe",
            "/homes/alice/r/result",
            "/homes/alice/.local/state/nix/profiles/profile-{}-link",
            "/nix/var/nix/profiles/per-user/bob/channels-{}-link",
            "/homes/alice/.direnv/flake-profile-{}-link",
            "/homes/alice/.local/state/home-manager/gcroots/current-home",
            "/tmp/x",
        ];
        let p = Painter {
            color: false,
            truecolor: false,
        };
        let mut rng = Rng::new(121);
        for _ in 0..100 {
            let n = 1 + rng.below(12);
            let base = |i: usize| format!("{:0>32}", i);
            let raw: Vec<RawPath> = (0..n)
                .map(|i| RawPath {
                    name: format!("{}-{}", base(i), rng.pick(&names)),
                    nar_size: rng.u64() % 1_000_000,
                    registration_time: (rng.u64() % 2_000_000_000) as i64,
                    deriver: rng
                        .one_in(3)
                        .then(|| format!("{}-x.drv", base(rng.below(n)))),
                    references: (0..rng.below(4))
                        .map(|_| format!("{}-r", base(rng.below(n))))
                        .collect(),
                    came_from: Default::default(),
                })
                .collect();
            let snap = Snapshot::from_raw(raw, &[]);
            let mut said = String::new();
            for _ in 0..rng.below(8) {
                let link = rng.pick(&links).replace("{}", &rng.below(5).to_string());
                said += &format!("{link} -> /nix/store/{}-x\n", base(rng.below(n)));
            }
            let ctx = trek_core::roots::Context {
                home: Some("/homes/alice".into()),
                ..Default::default()
            };
            let held = trek_core::roots::parse_roots(&said, &ctx);
            let mut system = trek_core::fixture::system();
            system.current_system = Some(format!("/nix/store/{}-x", base(rng.below(n))));
            let mut l = Loaded::from_parts(snap, held, system);
            l.ctx = ctx;
            let mut out: Vec<String> = Vec::new();
            for plain in [false, true] {
                out.push(status(&l, &p, plain));
                out.push(roots(&l, &p, plain));
                let sh = trek_core::sharing::sharing(&l.snapshot, &l.analysis);
                out.push(together(&l, &sh, &p, plain));
                let doc = report::paths_doc(&l, rng.one_in(2), Some(rng.below(5)));
                out.push(paths(&doc, &p, plain));
                let (_, doc) = report::cleanup_doc(&l, Some(rng.below(3) as u64), rng.one_in(2));
                out.push(cleanup(&doc, Some(0), true, &p, plain));
                let mut e = trek_core::explore::Explorer::new(&l.snapshot);
                for id in 0..l.snapshot.len() as u32 {
                    let doc = report::why_doc(&l, &mut e, id, &[]).with_all_routes(&l);
                    out.push(why(&doc, &p, plain));
                    out.push(impact(&l, id, &report::impact_doc(&l, id), &p, plain));
                    out.push(closure(
                        &report::closure_doc(&l, &mut e, id, true),
                        &p,
                        plain,
                    ));
                    if let Some(doc) = report::build_doc(&l, &mut e, id, rng.one_in(2)) {
                        out.push(build(&doc, &p, plain));
                    }
                    let other = rng.below(n) as u32;
                    out.push(compare(
                        &report::compare_paths_doc(&l, id, other),
                        "t",
                        &p,
                        plain,
                    ));
                }
            }
            assert!(out.iter().all(|o| safe_to_print(o)));
        }
    }

    /// As the root's ◆, a path's ● and the words saying what keeps it
    /// are painted as the engine's state for it, as the app paints them
    /// (`state_style`): kept by one kind of root green, by several yellow,
    /// garbage red: a kept user is coloured too, and `paths` doesn't dim
    /// what keeps each path.
    #[test]
    fn every_path_is_painted_as_its_state() {
        let l = trek_core::fixture::loaded();
        let p = Painter {
            color: true,
            truecolor: true,
        };
        let state = |path: &str| {
            let v = l.snapshot.lookup(path).unwrap();
            match l.analysis.mask[v as usize].count_ones() {
                0 => Token::Garbage,
                1 => Token::Live,
                _ => Token::Shared,
            }
        };
        let mut seen = std::collections::HashSet::new();
        let mut check_users = |text: &str| {
            let mut users = false;
            for line in text.lines() {
                let plain = unpainted(line);
                if plain.starts_with("USED DIRECTLY BY") {
                    users = true;
                    continue;
                }
                if !users || !plain.starts_with("  ● ") {
                    users = false;
                    continue;
                }
                let path = plain.rsplit("  ").next().unwrap();
                let tok = state(path);
                assert!(
                    line.contains(&p.paint(tok, "●")),
                    "{path}: want {tok:?} in {line:?}"
                );
                seen.insert(format!("{tok:?}"));
            }
        };
        let mut e = trek_core::explore::Explorer::new(&l.snapshot);
        for v in 0..l.snapshot.len() as u32 {
            check_users(&why(&report::why_doc(&l, &mut e, v, &[]), &p, false));
            check_users(&impact(&l, v, &report::impact_doc(&l, v), &p, false));
        }
        for t in ["Garbage", "Live"] {
            assert!(seen.contains(t), "no {t} user in the fixture");
        }
        let mut seen = std::collections::HashSet::new();
        // `paths`: a line per path, after the heading, in the doc's order.
        let doc = report::paths_doc(&l, false, None);
        let text = paths(&doc, &p, false);
        for (x, line) in doc.paths.iter().zip(text.lines().skip(1)) {
            let tok = state(&x.path);
            let words = match tok {
                Token::Garbage => "garbage".to_string(),
                _ => x
                    .kept_by
                    .iter()
                    .map(|c| c.label())
                    .collect::<Vec<_>>()
                    .join(", "),
            };
            assert!(line.contains(&p.paint(tok, &words)), "{}: {line:?}", x.path);
            seen.insert(format!("{tok:?}"));
        }
        for t in ["Garbage", "Live", "Shared"] {
            assert!(seen.contains(t), "no {t} path in the fixture");
        }
    }

    /// The text without its colours.
    fn unpainted(s: &str) -> String {
        let mut out = String::new();
        let mut it = s.chars();
        while let Some(c) = it.next() {
            if c == '\x1b' {
                for c in it.by_ref() {
                    if c == 'm' {
                        break;
                    }
                }
            } else {
                out.push(c);
            }
        }
        out
    }

    /// Shape says what a thing is, colour its state (docs/design/design.md's rule 4):
    /// every root the text prints, on every page that lists roots, is a
    /// `◉` when it is a generation and a `◆` when not, as the engine
    /// shapes it, painted as the engine says that root is (the current
    /// generation blue, one that frees nothing alone dim, the rest green),
    /// as the app's `holder_style` paints it: the route's root, the root a
    /// path is itself and impact's list too, not green whatever they are.
    #[test]
    fn every_root_mark_is_painted_as_its_state() {
        let l = trek_core::fixture::loaded();
        let p = Painter {
            color: true,
            truecolor: true,
        };
        let a = &l.analysis;
        // Each root's words and its colour, from the engine; longest
        // first, so "generation 1" doesn't match "generation 12".
        let mut want: Vec<(String, Token, &str)> = (0..a.holders.len())
            .map(|i| {
                let h = &a.holders[i];
                let tok = match (
                    h.roots.iter().any(|&r| l.roots[r].current),
                    h.held_elsewhere,
                ) {
                    (true, _) => Token::Current,
                    (false, true) => Token::Muted,
                    (false, false) => Token::Live,
                };
                let mark = h.shape(&l.roots).mark();
                (report::describe_holder(&l, i), tok, mark)
            })
            .collect();
        want.sort_by_key(|w| std::cmp::Reverse(w.0.len()));
        let mut seen = std::collections::HashSet::new();
        let mut check = |text: &str| {
            for line in text.lines().filter(|l| l.contains('◆') || l.contains('◉')) {
                let plain = unpainted(line);
                let (_, after) = (plain.split_once("◆ "))
                    .or_else(|| plain.split_once("◉ "))
                    .unwrap();
                let (desc, tok, mark) = want
                    .iter()
                    .find(|(d, ..)| after.starts_with(d.as_str()))
                    .unwrap_or_else(|| panic!("no root is {after:?}"));
                assert!(
                    line.contains(&p.paint(*tok, *mark)),
                    "{desc}: want {mark} in {tok:?} in {line:?}"
                );
                seen.insert(format!("{tok:?}"));
                seen.insert(mark.to_string());
            }
        };
        check(&roots(&l, &p, false));
        let mut e = trek_core::explore::Explorer::new(&l.snapshot);
        for v in 0..l.snapshot.len() as u32 {
            check(&why(
                &report::why_doc(&l, &mut e, v, &[]).with_all_routes(&l),
                &p,
                false,
            ));
            check(&why(&report::why_doc(&l, &mut e, v, &[]), &p, false));
            check(&impact(&l, v, &report::impact_doc(&l, v), &p, false));
        }
        // The fixture has all three, and both shapes, so each is checked.
        for t in ["Current", "Muted", "Live", "◆", "◉"] {
            assert!(seen.contains(t), "no {t} root in the fixture");
        }
    }

    /// A group's ■ is the state of what it keeps, from the engine's mask:
    /// on `together` each group's, on `status` each kind's (one kind
    /// green, several yellow, garbage red).
    #[test]
    fn every_group_mark_is_painted_as_its_state() {
        let l = trek_core::fixture::loaded();
        let p = Painter {
            color: true,
            truecolor: true,
        };
        let by_mask = |m: u8| match m.count_ones() {
            0 => Token::Garbage,
            1 => Token::Live,
            _ => Token::Shared,
        };
        let sh = trek_core::sharing::sharing(&l.snapshot, &l.analysis);
        let text = together(&l, &sh, &p, false);
        // A line per group, in order.
        let marks: Vec<&str> = text.lines().filter(|t| t.contains('■')).collect();
        assert_eq!(marks.len(), sh.groups.len(), "{text}");
        let mut seen = std::collections::HashSet::new();
        for (g, line) in sh.groups.iter().zip(&marks) {
            let tok = by_mask(l.analysis.mask[g.biggest as usize]);
            assert!(line.contains(&p.paint(tok, "■")), "want {tok:?}: {line:?}");
            seen.insert(format!("{tok:?}"));
        }
        // The fixture's groups are all of several kinds.
        assert!(!seen.is_empty(), "{text}");
        // Status: each kind's own bucket green, shared yellow, garbage red.
        let text = status(&l, &p, false);
        for b in report::status(&l).breakdown.iter().filter(|b| b.bytes > 0) {
            let tok = match b.bucket {
                "only" => Token::Live,
                "shared" => Token::Shared,
                _ => Token::Garbage,
            };
            let line = text
                .lines()
                .find(|t| unpainted(t).contains(&format!("■ {}", b.label)))
                .unwrap_or_else(|| panic!("{}: {text}", b.label));
            assert!(line.contains(&p.paint(tok, "■")), "want {tok:?}: {line:?}");
        }
    }

    /// Without colour, `together` still says each group's state, in the
    /// engine's word, and never points at a colour that isn't there.
    #[test]
    fn together_names_each_state_without_colour() {
        let l = trek_core::fixture::loaded();
        let p = Painter {
            color: false,
            truecolor: false,
        };
        let sh = trek_core::sharing::sharing(&l.snapshot, &l.analysis);
        let text = together(&l, &sh, &p, false);
        let words: Vec<&str> = text.split(|c: char| !c.is_alphabetic()).collect();
        for colour in ["green", "yellow", "red"] {
            assert!(!words.contains(&colour), "{colour} in: {text}");
        }
        let lines: Vec<&str> = text.lines().filter(|t| t.contains('■')).collect();
        assert_eq!(lines.len(), sh.groups.len(), "{text}");
        for (g, line) in sh.groups.iter().zip(&lines) {
            let want = format!("■ {:<6}", report::group_state(&l, g));
            assert!(line.contains(&want), "want {want:?}: {line:?}");
        }
        assert!(text.contains(report::GROUP_STATES), "{text}");
    }

    /// `roots` says in its text the Nix commands its JSON carries.
    #[test]
    fn roots_text_shows_the_commands_its_json_has() {
        let l = trek_core::fixture::loaded();
        let p = Painter {
            color: false,
            truecolor: false,
        };
        let text = roots(&l, &p, false);
        let doc = report::roots_doc(&l);
        assert!(!doc.commands.is_empty());
        for c in doc.commands.iter().filter_map(|c| c.command.as_deref()) {
            assert!(text.contains(c), "{c} not in: {text}");
        }
    }
}
