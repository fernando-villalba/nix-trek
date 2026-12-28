//! The inspector: everything about the selection.

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use trek_core::analysis::Impact;
use trek_core::format::{ago, bytes, count, ellipsize, plural};
use trek_core::load::{Loaded, now};
use trek_core::report;
use trek_core::roots::{RootKind, tilde};
use trek_core::sharing::Sharing;
use unicode_width::UnicodeWidthStr;

use super::app::{App, Bucket, GenRow, Link, Row, View};
use super::theme::Theme;
use trek_core::installed::Config;

use super::rows::{holder_mark, state_style};
use super::ui::block;

/// Inspector labels: values start this many columns in, under the
/// arrowed lines ("↑ kept alive by") too.
pub(super) const LABEL: usize = 16;

/// A line of a card, and what it is: how it wraps, and whether it heads
/// what comes under it.
#[derive(Debug, Clone, Default)]
pub(super) struct CardLine<'a> {
    pub line: Line<'a>,
    /// How far in its rows after the first start, when it wraps.
    pub hang: usize,
    /// A heading: a card cut short doesn't end on one.
    pub heading: bool,
}

impl<'a> CardLine<'a> {
    pub(super) fn heading(line: impl Into<Line<'a>>) -> Self {
        CardLine {
            line: line.into(),
            hang: 0,
            heading: true,
        }
    }
}

impl<'a> From<Line<'a>> for CardLine<'a> {
    fn from(line: Line<'a>) -> Self {
        CardLine {
            line,
            hang: 0,
            heading: false,
        }
    }
}

impl<'a> From<Span<'a>> for CardLine<'a> {
    fn from(s: Span<'a>) -> Self {
        Line::from(s).into()
    }
}

impl<'a> From<Vec<Span<'a>>> for CardLine<'a> {
    fn from(s: Vec<Span<'a>>) -> Self {
        Line::from(s).into()
    }
}

impl<'a> From<&'a str> for CardLine<'a> {
    fn from(s: &'a str) -> Self {
        Line::from(s).into()
    }
}

impl From<String> for CardLine<'_> {
    fn from(s: String) -> Self {
        Line::from(s).into()
    }
}

/// A label and its value. Its label is `LABEL` wide: a value too long for
/// a line goes on under the value.
pub(super) fn kv<'a>(t: &Theme, k: &str, v: String) -> CardLine<'a> {
    CardLine {
        line: Line::from(vec![
            // A label as wide as the column still keeps a space before its value.
            Span::styled(format!("{k:<w$}", w = LABEL.max(k.width() + 1)), t.muted()),
            Span::raw(v),
        ]),
        hang: LABEL.max(k.width() + 1),
        heading: false,
    }
}

/// `changes`: what a generation changed too.
pub(super) fn draw_inspector(f: &mut Frame, app: &mut App, area: Rect, changes: bool) {
    let t = app.theme;
    let b = block(&t, Line::from(Span::styled(" inspector ", t.muted())));
    let inner = b.inner(area);
    f.render_widget(b, area);
    // A page about one path with nothing to select on it (it needs
    // nothing): the inspector stays on that path.
    let row = app.selected_row().cloned().or_else(|| {
        let d = app.data.as_ref()?;
        match &app.level().view {
            View::Needs(b)
            | View::NeedsAll(b)
            | View::Why(b)
            | View::Frees(b, _)
            | View::Build(b, _) => d.snapshot.lookup(b).map(Row::Path),
            _ => None,
        }
    });
    let impact = match row {
        Some(ref r) if r.path().is_some() => app.impact_of(r.path().unwrap()).cloned(),
        _ => None,
    };
    let have = match row {
        Some(Row::Found(..)) => app.have(),
        _ => None,
    };
    let inside = match row {
        Some(ref r) => r.path().and_then(|p| app.inside_of(p).cloned()),
        None => None,
    };
    let Some(d) = &app.data else { return };
    let w = inner.width as usize;
    let lines = match &row {
        None => super::compare::card(app)
            .unwrap_or_else(|| vec![CardLine::from(Span::styled("nothing selected", t.muted()))]),
        Some(r) if !r.selectable() => vec![],
        Some(Row::Found(i, why)) => match app.packages() {
            Some(l) => super::find::card(&t, l, *i, why, have.as_deref(), w),
            None => vec![],
        },
        Some(Row::Link(Link::GetList)) => {
            super::find::list_card(&t, app.packages().map(|l| &**l), w)
        }
        Some(Row::Link(Link::CleanNow)) => app
            .planned()
            .map(|p| {
                let tick = super::cleanup::tickable(&app.choices);
                super::cleanup::card(&t, p, tick, w)
            })
            .unwrap_or_default(),
        Some(Row::Change(i, _)) => match app.change(*i) {
            Some(c) => super::update::change_card(&t, c, app.compared_labels(), w),
            None => vec![],
        },
        Some(Row::Bunch(i, first)) => match app.yours.read.as_ref().and_then(|c| c.files.get(*i)) {
            Some(f) => super::config::bunch_card(&t, f, *first, w),
            None => vec![],
        },
        Some(Row::Setting(i, j, _) | Row::Idle(i, j) | Row::Item(i, j, _)) => {
            let c = app.yours.read.as_ref();
            let mut card = match c.and_then(|c| Some((c, c.setting(*i, *j)?))) {
                Some((c, (f, s))) => super::config::card(&t, c, f, s, w),
                None => vec![],
            };
            // Not what it comes to now: said where it's looked at.
            let edited = c
                .and_then(|c| c.edited.as_ref())
                .is_some_and(|e| e.contains(&(*i, *j)));
            let said = match (
                app.yours.kept_at.is_some(),
                edited,
                c.is_some_and(|c| c.written_only),
            ) {
                (_, _, true) => {
                    Some("As written: Nix hasn't read it yet, so not what it comes to.".to_string())
                }
                (true, true, false) => Some(format!(
                    "{}. Edited since, so it may be something else now.",
                    first_up(&super::config::kept_note(&app.yours))
                )),
                (true, false, false) => Some(format!(
                    "{}.",
                    first_up(&super::config::kept_note(&app.yours))
                )),
                _ => None,
            };
            if let Some(said) = said {
                card.insert(card.len().min(1), CardLine::from(""));
                card.insert(card.len().min(1), para(&t, &said));
            }
            card
        }
        Some(Row::Input(i) | Row::Worry(i)) => {
            match app.yours.flake.as_ref().and_then(|f| f.inputs.get(*i)) {
                Some(i) => super::config::input_card(&t, i, w),
                None => vec![],
            }
        }
        Some(Row::Copies(i)) => match app.yours.flake.as_ref().and_then(|f| f.copies.get(*i)) {
            Some(c) => super::config::copies_card(&t, c, w),
            None => vec![],
        },
        Some(Row::Piece(i)) => match app.piece(*i) {
            Some(p) => super::update::piece_card(&t, p, app.is_comparison(), w),
            None => vec![],
        },
        Some(Row::Brings(i)) => match app.change(*i) {
            Some(c) => {
                let n = c.brought.len();
                let mut out = vec![
                    CardLine::heading(Span::styled(
                        match c.new {
                            Some(_) => format!("{n} more {} needs", c.name),
                            None => format!("{n} {} needed", c.name),
                        },
                        t.heading(),
                    )),
                    CardLine::from(""),
                ];
                let why = match c.new {
                    Some(_) => format!(
                        "They came with {}, and nothing else here needs them. Enter lists them; ← closes the list. The map lights them.",
                        c.name
                    ),
                    None => format!(
                        "They went with {}: nothing else needed them. Enter lists them; ← closes the list.",
                        c.name
                    ),
                };
                out.extend(super::update::text(&t, &why, w));
                out
            }
            None => vec![],
        },
        Some(Row::Brought(i, j)) => match app.change(*i) {
            Some(c) => match c.brought.get(*j) {
                Some(b) => {
                    let mut out = super::update::change_card(&t, b, app.compared_labels(), w);
                    let why = match c.new {
                        Some(_) => format!("Needed by {} alone: it came with it.", c.name),
                        None => format!("Needed by {} alone: it went with it.", c.name),
                    };
                    out.extend(super::update::text(&t, &why, w));
                    out
                }
                None => vec![],
            },
            None => vec![],
        },
        Some(Row::Elsewhere) => {
            let mut out = vec![
                CardLine::heading(Span::styled("more store changes", t.heading())),
                CardLine::from(""),
            ];
            out.extend(super::update::text(
                &t,
                "The rest of what nix store diff-closures lists: what has no version, such as unit files, settings, wrappers and scripts, and the systems themselves. Services and files in /etc below are some of these, by the names they have on the system. Enter lists them; ← closes the list.",
                w,
            ));
            out
        }
        Some(Row::ElsewhereOne(j)) => match app.elsewhere(*j) {
            Some(c) => super::update::change_card(&t, c, app.compared_labels(), w),
            None => vec![],
        },
        Some(Row::RebuiltOne(name)) => {
            let mut out = vec![
                CardLine::heading(Span::styled(name.clone(), t.heading())),
                CardLine::from(""),
            ];
            if let Some(s) = app.shown_preview().and_then(|p| p.rebuilt_size(name)) {
                out.push(kv(&t, "size", s.words()));
                out.push(CardLine::from(""));
            }
            out.extend(super::update::text(
                &t,
                "Rebuilt at the same version, because something it uses changed: a new copy on disk that works as the old one did.",
                w,
            ));
            out
        }
        Some(Row::Rebuilt(said)) => {
            let mut out = vec![
                CardLine::heading(Span::styled("rebuilt, same version", t.heading())),
                CardLine::from(""),
            ];
            out.extend(super::update::text(&t, said, w));
            out.push(CardLine::from(""));
            let why = match app.is_comparison() {
                true => {
                    "Each was built again because something it uses changed. Their new copies take room on disk; how they work is the same. Enter lists them; the map lights them."
                }
                false => {
                    "Each would be built again because something it uses changes: a new copy on disk, working as it does now. Enter lists them; the map lights them as they are now."
                }
            };
            out.extend(super::update::text(&t, why, w));
            out
        }
        Some(Row::Gens(i)) => super::cleanup::group_card(&t, app, *i, w),
        Some(Row::Project(i)) => match app.projects.get(*i) {
            Some(p) => {
                let ticked = app.ticked.contains(&p.dir);
                super::cleanup::project_card(&t, d, p, ticked, w)
            }
            None => vec![],
        },
        Some(Row::Fact(label, value)) => super::update::fact_card(&t, label, value, w),
        Some(Row::Said(s)) => super::update::said_card(s, w),
        Some(Row::Link(Link::Next)) => super::update::next_card(app, w),
        Some(Row::Link(Link::Preview(i))) => super::update::target_card(app, *i, w),
        Some(Row::Link(Link::Cost)) => super::update::cost_card(&t, w),
        Some(Row::Link(Link::LookForUpdate)) => super::update::look_card(&t, w),
        Some(Row::Link(Link::Cleanup)) => vec![para(
            &t,
            "Collect the garbage, and delete any older generations you choose. It shows you everything first.",
        )],
        Some(Row::Link(Link::Roots)) => vec![para(
            &t,
            "A root tells Nix to keep something. This lists them all, with what you would get back by removing each.",
        )],
        Some(Row::Link(Link::InUse)) => vec![para(
            &t,
            "Nix never deletes what a program is using, and while Nix is at work, what it's working on. Each of these can go once nothing uses it.",
        )],
        Some(Row::Link(Link::SearchFor)) => {
            let mut card = vec![para(
                &t,
                "The filter only looks at this page. A search looks through everything in your store, and all of nixpkgs.",
            )];
            // The config page lists only what you set.
            if app.level().view == View::Config {
                let filter = app.level().narrow.filter.to_lowercase();
                let words: Vec<&str> = filter.split_whitespace().collect();
                card.push(CardLine::from(""));
                card.push(para(
                    &t,
                    "A setting you haven't set isn't on this page. NixOS lists every one, with what it does:",
                ));
                card.push(CardLine::from(super::narrow::options_url(&words)));
            }
            card
        }
        Some(Row::Link(Link::ShowPrograms)) => vec![para(
            &t,
            "Nix keeps whatever a running program uses, but only tells the administrator which program it is. This runs sudo nix-store --gc --print-roots (sudo may ask for your password) to have Nix list them. Nothing else runs with it.",
        )],
        Some(Row::Link(Link::Sharing)) => vec![para(
            &t,
            "Much of the store is needed by several roots at once. This shows which roots share what: none of it can go until all of them do.",
        )],
        Some(Row::Link(Link::ReadConfig)) => vec![
            para(
                &t,
                if app.level().view == View::Config && app.yours.kept_at.is_some() {
                    "What's shown is as your config was when nix-trek last read it, kept from then so the page has something at once. This reads it now."
                } else if app.level().view == View::Config {
                    "Shows what each file of your config sets, so nix-trek has Nix read it."
                } else if app
                    .places
                    .iter()
                    .all(|p| p.kind != trek_core::installed::Kind::System)
                {
                    "Who asked for what is as your config said when it was last read. Reading it again shows what you've changed since and isn't applied yet."
                } else {
                    "NixOS puts what you asked for and its own packages in one list. Your config says which is which, so nix-trek has Nix read it."
                },
            ),
            CardLine::from(""),
            para(
                &t,
                match app.config {
                    Some(Config::Flake { .. }) => {
                        "Your config is a flake, so Nix first copies its files into the store, as a rebuild does: in Git, the ones Git knows. Nothing is built; what it needs that isn't here yet is downloaded, as a rebuild would."
                    }
                    _ => {
                        "Nothing is built or changed; what it needs that isn't here yet is downloaded, as a rebuild would. It takes a few seconds."
                    }
                },
            ),
        ],
        Some(Row::Package(r)) => {
            let Some(i) = app.places.get(r.place).and_then(|p| p.items.get(r.index)) else {
                return;
            };
            let mut card = match r.path {
                Some(p) => path_card(&t, d, p, impact.as_ref(), w),
                None => vec![
                    CardLine::heading(Span::styled(i.name.clone(), t.heading())),
                    CardLine::from(""),
                    para(
                        &t,
                        "Your config has it, but the running system doesn't. The next rebuild installs it.",
                    ),
                    CardLine::from(""),
                ],
            };
            // A wrapper your config makes around a package: which.
            if let Some(w) = i.wraps {
                let line = kv(&t, "wraps", d.snapshot.display_name(w).to_string());
                card.insert(card.len().min(2), line);
            }
            // The list counts all its parts; this card is about one of them.
            if i.paths.len() > 1 {
                if r.path.is_some() && !card.is_empty() {
                    let name = match i.version.as_str() {
                        "" => i.name.clone(),
                        v => format!("{} {v}", i.name),
                    };
                    let glyph = card[0].line.spans.first().cloned();
                    let mut head: Vec<Span> = glyph.into_iter().collect();
                    head.push(Span::styled(name, t.heading()));
                    card[0] = CardLine::heading(head);
                }
                let n = plural(i.paths.len() as u64, "path", "paths");
                let mut lines = vec![kv(&t, "all its parts", format!("{} ({n})", bytes(i.bytes)))];
                lines.extend(parts(&t, d, &i.paths, r.path, w));
                lines.push(CardLine::from(""));
                let at = card.len().min(2);
                card.splice(at..at, lines);
            }
            if r.path.is_some() && i.takes > i.bytes {
                let line = kv(
                    &t,
                    "takes up",
                    format!("{}, with what only it needs", bytes(i.takes)),
                );
                card.insert(card.len().min(2), line);
            }
            if let Some(o) = &i.origin {
                // First: it's what the page is about.
                let at = if r.path.is_some() { 2 } else { card.len() };
                let mut why: Vec<CardLine> =
                    o.long().into_iter().map(|(k, v)| kv(&t, k, v)).collect();
                if r.path.is_some() {
                    why.push(CardLine::from(""));
                }
                card.splice(at..at, why);
            }
            card
        }
        Some(Row::Bucket(b)) => bucket_card(&t, d, *b, w),
        Some(
            Row::Holder(i)
            | Row::ByKind(crate::tui::app::KindRow { holder: i, .. })
            | Row::Gen(GenRow { holder: i, .. }),
        ) => {
            // A generation's, whether on its page or among the roots.
            let this = app.generation_row().and_then(|g| {
                let p = app.history.get(g.profile)?;
                let g = p.generations.get(g.index)?;
                Some((g.created, p.deleted_before(g)))
            });
            let (made, gap) = this.unwrap_or_default();
            let mut card = holder_card(&t, d, *i, made, gap, w);
            // A generation's row draws it as a generation: so does its card.
            if let Some(Row::Gen(g)) = &row
                && let Some(it) = app
                    .history
                    .get(g.profile)
                    .and_then(|p| p.generations.get(g.index))
                && let Some(mark) = card.first_mut().and_then(|c| c.line.spans.first_mut())
            {
                let (dot, style) = super::rows::gen_mark(&t, it);
                *mark = Span::styled(format!("{dot} "), style);
            }
            if app.level().view == View::Cleanup
                && let Some(Row::Gen(g)) = &row
                && let Some(c) = app.choice(g)
            {
                let (s, style) = match c.kept {
                    Some(k) => (app.refusal(g, k), t.live()),
                    None if app.ticked.contains(&c.link) => {
                        ("ticked: it will be deleted".into(), t.garbage())
                    }
                    None if !c.older => (
                        "newer than the one in use: you went back from it".into(),
                        t.muted(),
                    ),
                    None => ("⏎ ticks it".into(), t.muted()),
                };
                card.insert(1, CardLine::from(Span::styled(s, style)));
                // What deleting it loses, in full: the row says how much.
                if c.kept.is_none() {
                    let mut more = vec![CardLine::from("")];
                    more.extend(super::cleanup::loss_card(
                        &app.lost(g).unwrap_or_default(),
                        &t,
                        w,
                        false,
                    ));
                    let at = card
                        .iter()
                        .rposition(|l| {
                            let s = l.line.to_string();
                            s.starts_with("with deps") || s.starts_with("with others")
                        })
                        .map_or(card.len(), |i| i + 1);
                    card.splice(at..at, more);
                }
                for l in &mut card {
                    if let Some(s) = without_x(&l.line.to_string()) {
                        *l = CardLine::from(s);
                    }
                }
                // Not what the keys do here.
                if card
                    .last()
                    .is_some_and(|l| l.line.to_string().starts_with('⏎'))
                {
                    card.pop();
                }
            }
            if let Some(sh) = &app.sharing {
                let n = (0..sh.groups.len())
                    .filter(|&g| sh.holders(g).contains(*i) || sh.running(g).contains(*i))
                    .count();
                if n > 0 && matches!(app.level().view, View::AllRoots) {
                    let at = card
                        .iter()
                        .position(|l| {
                            l.line
                                .spans
                                .first()
                                .is_some_and(|s| s.content.starts_with("with others"))
                        })
                        .map_or(card.len(), |i| i + 1);
                    card.insert(
                        at,
                        kv(
                            &t,
                            "in groups",
                            format!(
                                "{} (marked ❯ in the list)",
                                plural(n as u64, "group", "groups")
                            ),
                        ),
                    );
                }
            }
            if let Some(Row::Gen(at)) = &row
                && let Some(p) = app.history.get(at.profile)
                && let Some(g) = p.generations.get(at.index)
                && changes
            {
                let at = card
                    .iter()
                    .position(|l| {
                        l.line
                            .spans
                            .first()
                            .is_some_and(|s| s.content.starts_with("with others"))
                    })
                    .map_or(card.len(), |i| i + 1);
                // All of it: the inspector scrolls.
                card.splice(
                    at..at,
                    super::home::change_card(
                        &t,
                        g,
                        p.before(g),
                        w,
                        43,
                        trek_core::installed::your_names(&app.places).as_ref(),
                    ),
                );
            }
            card
        }
        Some(Row::Group(g)) => match &app.sharing {
            Some(sh) => group_card(&t, d, sh, *g as usize, w),
            None => vec![],
        },
        Some(r) => match r.path() {
            Some(p) => {
                let mut card = path_card(&t, d, p, impact.as_ref(), w);
                // Files put in the store as they were: what fills them.
                if let Some(inside) = inside.as_ref().filter(|v| !v.is_empty()) {
                    card.push(CardLine::from(""));
                    card.push(CardLine::from(Span::styled("biggest inside", t.muted())));
                    let nw = inside
                        .iter()
                        .map(|(n, _)| n.width())
                        .max()
                        .unwrap_or(0)
                        .min(w / 2);
                    for (name, size) in inside {
                        card.push(CardLine::from(format!(
                            "  {:<nw$}  {}",
                            trek_core::format::ellipsize(name, nw),
                            trek_core::format::bytes(*size)
                        )));
                    }
                }
                let items = || app.places.iter().flat_map(|p| &p.items);
                let origin = items()
                    .filter(|i| i.paths.contains(&p))
                    .find_map(|i| i.origin.as_ref());
                // Not listed itself, but inside something that is: a wrapper
                // your config makes around it (vscodium inside
                // vscodium-libsecret), its only user.
                let wrapper = || {
                    let s = &d.snapshot;
                    let mut users = d.analysis.gc_preds.succ(p).iter().copied();
                    let users: Vec<u32> = users
                        .by_ref()
                        .filter(|&u| u != p && s.refs.succ(u).contains(&p))
                        .take(2)
                        .collect();
                    let [u] = users[..] else { return None };
                    let item = items().find(|i| i.paths.contains(&u))?;
                    Some((s.display_name(u).to_string(), item.origin.as_ref()?))
                };
                let why = match origin {
                    Some(o) => Some((None, o)),
                    None => wrapper().map(|(w, o)| (Some(w), o)),
                };
                let listed = why.is_some();
                if let Some((inside, o)) = why {
                    let inside = inside.map(|w| kv(&t, "inside", w));
                    let mut why: Vec<CardLine> = inside
                        .into_iter()
                        .chain(o.long().into_iter().map(|(k, v)| kv(&t, k, v)))
                        .collect();
                    why.push(CardLine::from(""));
                    card.splice(2..2, why);
                }
                // One output of an installed package: the others beside it.
                if let Some(i) = items().find(|i| i.paths.len() > 1 && i.paths.contains(&p)) {
                    let name = match i.version.as_str() {
                        "" => i.name.clone(),
                        v => format!("{} {v}", i.name),
                    };
                    // Under what says who listed it, or first.
                    let at = match listed {
                        true => card
                            .iter()
                            .skip(2)
                            .position(|l| l.line.width() == 0)
                            .map_or(2, |n| n + 2),
                        false => 2,
                    };
                    let mut lines = vec![kv(&t, "part of", format!("{name}, {}", bytes(i.bytes)))];
                    lines.extend(parts(&t, d, &i.paths, Some(p), w));
                    if !listed {
                        lines.push(CardLine::from(""));
                    }
                    card.splice(at..at, lines);
                }
                card
            }
            None => vec![],
        },
    };
    // Under its name, the full store path of the path the card is about,
    // whatever the card: what tells two of one name apart, so the lists
    // don't have to.
    let mut lines = lines;
    if let Some(p) = row.as_ref().and_then(|r| app.path_of(r))
        && lines.first().is_some_and(|l| l.heading)
    {
        lines.insert(1, full_path(&t, d, p));
        // Between the two, what it is, in nixpkgs' words.
        if let Some(said) = nixpkgs_line(app, &t, d.snapshot.base_name(p), w) {
            lines.insert(1, said);
        }
    }
    let lines = lines.into_iter().flat_map(|l| {
        let rows = wrap_line(l.line, w, l.hang);
        rows.into_iter().map(move |r| (r, l.heading))
    });
    let mut lines: Vec<(Line, bool)> = lines.collect();
    let room = inner.height as usize;
    // Scrolled with shift ↑↓, for what it shows now only.
    app.inspector_drawn = true;
    // By what it is, not where: a re-read or a filter moves rows.
    let named = app.selected_row().and_then(|r| app.row_name(r));
    // A row with no name, by where it is.
    let named = named.or_else(|| Some(format!("#{}", app.level().selected)));
    let showing = Some((app.level().view.clone(), named));
    if app.scrolled_for != showing {
        (app.scrolled_for, app.inspector_scroll) = (showing, 0);
    }
    app.inspector_scroll = app.inspector_scroll.min(lines.len().saturating_sub(room));
    if app.inspector_scroll > 0 {
        lines.drain(..app.inspector_scroll);
        let up = Line::from(Span::styled(" ↑ more ", t.muted())).right_aligned();
        let top = Rect {
            x: area.x + 1,
            y: area.y,
            width: area.width.saturating_sub(2),
            height: 1,
        };
        f.render_widget(Paragraph::new(up), top);
    }
    if lines.len() > room {
        lines = cut(
            lines,
            room,
            |(_, heading)| *heading,
            |(l, _)| l.width() == 0,
        );
        // On the frame, as the lists say so.
        let more = format!(" {} ", super::ui::more_below("shift ↓ or J"));
        let more = Line::from(Span::styled(more, t.muted())).right_aligned();
        let bottom = Rect {
            x: area.x + 1,
            y: area.bottom().saturating_sub(1),
            width: area.width.saturating_sub(2),
            height: 1,
        };
        f.render_widget(Paragraph::new(more), bottom);
    }
    let lines: Vec<Line> = lines.into_iter().map(|(l, _)| l).collect();
    f.render_widget(Paragraph::new(lines), inner);
}

/// The first `room` of `lines`, for a card cut short. A heading or a gap
/// with nothing under it says nothing, and dropped it would leave rows
/// blank: the gap nearest the cut goes instead, and the next line comes
/// in, until the last says something. Only when no gap is left does a
/// bare heading go.
fn cut<T>(
    mut lines: Vec<T>,
    room: usize,
    heading: impl Fn(&T) -> bool,
    gap: impl Fn(&T) -> bool,
) -> Vec<T> {
    if lines.len() <= room {
        return lines;
    }
    let mut rest = lines.split_off(room).into_iter();
    let bare = |l: &[T]| l.last().is_some_and(|x| heading(x) || gap(x));
    while bare(&lines) {
        let Some(at) = lines.iter().rposition(&gap) else {
            break;
        };
        let Some(next) = rest.next() else { break };
        lines.remove(at);
        lines.push(next);
    }
    while bare(&lines) {
        lines.pop();
    }
    lines
}

/// A line in rows of `w` columns, broken between words, each word in its
/// own style; rows after the first start `indent` columns in. A word
/// longer than a row breaks where it must.
pub(super) fn wrap_line<'a>(line: Line<'a>, w: usize, indent: usize) -> Vec<Line<'a>> {
    if line.width() <= w || w == 0 {
        return vec![line];
    }
    let indent = indent.min(w / 2);
    let (style, alignment) = (line.style, line.alignment);
    let mut out: Vec<Line<'a>> = Vec::new();
    let mut row: Vec<Span<'a>> = Vec::new();
    let mut used = 0;
    for span in line.spans {
        for word in span.content.split_inclusive(' ') {
            let mut word = word.to_string();
            while !word.is_empty() {
                if used + word.trim_end().width() <= w {
                    used += word.width();
                    row.push(Span::styled(word, span.style));
                    break;
                }
                if used <= indent {
                    // Longer than a row: as much as fits, the rest below.
                    let (head, rest) = super::help::split_at_width(&word, w - used);
                    row.push(Span::styled(head.to_string(), span.style));
                    word = rest.to_string();
                } else {
                    word = word.trim_start().to_string();
                }
                out.push(Line::from(std::mem::take(&mut row)));
                row.push(Span::raw(" ".repeat(indent)));
                used = indent;
            }
        }
    }
    if used > indent || out.is_empty() {
        out.push(Line::from(row));
    }
    for l in &mut out {
        l.style = style;
        l.alignment = alignment;
    }
    out
}

/// What nixpkgs says the package at `base` is, under its name: dim and
/// set in, which says it isn't the name nor the path (the words themselves
/// say they're a description, without a label to say whose), at most two
/// rows of `w`, cut at a word. Without the
/// list yet, how to get it, while it's coming, that it is. Nothing for
/// what isn't a package (no version in its name), nor what nixpkgs has
/// nothing to say of.
pub(super) fn nixpkgs_line<'a>(app: &App, t: &Theme, base: &str, w: usize) -> Option<CardLine<'a>> {
    trek_core::describe::name_and_version(base)?;
    let words = match &app.described {
        Some(d) => d.of(base)?.said(),
        None if app.fetching.is_some() => "getting the list of nixpkgs…".into(),
        // Got, and being read: offering it again would say it's not.
        None if app.describing => return None,
        None if app.described_read => format!(
            "u gets what packages are for (downloads {}, once)",
            trek_core::nixpkgs::DOWNLOAD
        ),
        None => return None,
    };
    const INDENT: usize = 2;
    let line = |s: String| CardLine {
        line: Line::from(vec![
            Span::raw(" ".repeat(INDENT)),
            Span::styled(s, t.muted()),
        ]),
        hang: INDENT,
        heading: false,
    };
    let rows = |c: &CardLine| wrap_line(c.line.clone(), w, c.hang).len();
    let mut max = words.width();
    let mut said = line(words.clone());
    while rows(&said) > 2 && max > 8 {
        max -= 4;
        said = line(trek_core::format::cut_words(&words, max));
    }
    Some(said)
}

/// A store path whole, muted: `/nix/store/<hash>-<name>`. It wraps when
/// narrow, as a word longer than a row does; cut, it would say nothing.
pub(super) fn full_path<'a>(t: &Theme, d: &Loaded, p: u32) -> CardLine<'a> {
    para(t, &d.snapshot.full_path(p))
}

pub(super) fn para<'a>(t: &Theme, s: &str) -> CardLine<'a> {
    Span::styled(s.to_string(), t.muted()).into()
}

pub(super) fn bucket_card<'a>(t: &Theme, d: &Loaded, b: Bucket, w: usize) -> Vec<CardLine<'a>> {
    let a = &d.analysis;
    let mut out = Vec::new();
    match b {
        Bucket::Only(c) => {
            let st = a.categories.iter().find(|x| x.category == c).unwrap();
            out.push(CardLine::heading(vec![
                Span::styled("■ ", t.live()),
                Span::styled(c.label(), t.heading()),
            ]));
            out.push(CardLine::from(""));
            out.push(kv(t, "size", bytes(st.only_bytes)));
            out.push(kv(t, "paths", count(st.only_paths as u64)));
            out.push(kv(t, "root links", count(st.roots as u64)));
            out.push(kv(t, "freed by", report::freed_by("only", Some(c)).into()));
            out.push(CardLine::from(""));
            let running = c == trek_core::roots::Category::RunningPrograms;
            out.push(para(
                t,
                &match c {
                    _ if running => report::RUNNING_ABOUT.to_string(),
                    trek_core::roots::Category::SystemGenerations => format!(
                        "Space that {} keep and nothing else does. Most of it belongs to the \
                         one you're running, which has to stay. x shows what could go.",
                        c.label()
                    ),
                    trek_core::roots::Category::ProfileGenerations => format!(
                        "Space that {} keep and nothing else does. That includes the ones in \
                         use. x shows what could go.",
                        c.label()
                    ),
                    _ => format!(
                        "Space that {} keep and nothing else does. Removing all of them would \
                         free it.",
                        c.label()
                    ),
                },
            ));
            let top: Vec<usize> = (0..a.holders.len())
                .filter(|&i| a.holders[i].is(c))
                .take(4)
                .collect();
            if !top.is_empty() {
                out.push(CardLine::from(""));
                out.push(CardLine::heading(Span::styled(
                    if running {
                        "biggest here (frees alone: they share the rest)"
                    } else {
                        "biggest here (frees alone)"
                    },
                    t.heading(),
                )));
                for i in top {
                    let h = &a.holders[i];
                    let label = ellipsize(&report::describe_holder(d, i), w.saturating_sub(11));
                    out.push(CardLine::from(vec![
                        Span::styled(format!("{:>9} ", bytes(h.frees_alone_bytes)), t.muted()),
                        Span::raw(label),
                    ]));
                }
            }
        }
        Bucket::Shared => {
            out.push(CardLine::heading(vec![
                Span::styled("■ ", t.shared()),
                Span::styled("shared by 2+ kinds of root", t.heading()),
            ]));
            out.push(CardLine::from(""));
            out.push(kv(t, "size", bytes(a.shared_bytes)));
            out.push(kv(t, "paths", count(a.shared_paths as u64)));
            out.push(kv(t, "freed by", report::freed_by("shared", None).into()));
            out.push(CardLine::from(""));
            out.push(para(t, "Kept by more than one kind of root, so removing any one kind frees none of it. Typically glibc, bash and the other basics everything needs."));
            push_biggest(t, d, &mut out, &a.biggest_shared, w);
        }
        Bucket::Garbage => {
            out.push(CardLine::heading(vec![
                Span::styled("■ ", t.garbage()),
                Span::styled("garbage", t.heading()),
            ]));
            out.push(CardLine::from(""));
            out.push(kv(t, "size", bytes(a.garbage_bytes)));
            out.push(kv(t, "paths", count(a.garbage_paths as u64)));
            out.push(kv(t, "freed by", report::freed_by("garbage", None).into()));
            out.push(CardLine::from(""));
            out.push(para(t, match d.keeps_open_shells() {
                true => "No root leads to these, so a cleanup deletes them and nothing in use is lost. Usually leftovers: build-time dependencies, removed generations, things you built or tried once.",
                false => "No root leads to these, so a cleanup deletes them. Usually leftovers: build-time dependencies, removed generations, things you built or tried once.",
            }));
            if !d.keeps_open_shells() {
                out.push(para(t, trek_core::cleanup::OPEN_SHELLS));
            }
            if d.system.menu_behind {
                out.push(para(
                    t,
                    "The boot menu may still list generations a cleanup deleted, which need \
                     some of this to start. A cleanup here brings the menu up to date first; a \
                     gc by itself doesn't.",
                ));
            }
            push_biggest(t, d, &mut out, &a.biggest_garbage, w);
        }
    }
    out
}

pub(super) fn group_card<'a>(
    t: &Theme,
    d: &Loaded,
    sh: &Sharing,
    g: usize,
    w: usize,
) -> Vec<CardLine<'a>> {
    let gr = &sh.groups[g];
    let hs = sh.holders(g).to_vec();
    let run = sh.running(g).to_vec();
    let mut out = vec![
        CardLine::heading(vec![
            Span::styled(
                "■ ",
                super::rows::state_style(t, d.analysis.mask[gr.biggest as usize]),
            ),
            Span::styled(report::describe_group(d, sh, g), t.heading()),
        ]),
        CardLine::from(""),
        kv(t, "size", bytes(gr.bytes)),
        kv(t, "paths", count(gr.paths as u64)),
        kv(
            t,
            "biggest",
            report::group_name(d, gr)
                .split_once(" + ")
                .map_or(report::group_name(d, gr), |(n, _)| n.to_string()),
        ),
        kv(t, "kept by", plural(hs.len() as u64, "root", "roots")),
    ];
    if !run.is_empty() {
        // Not a number of programs: Nix doesn't say which hold what.
        let n = format!("{} in use by running programs", run.len());
        out.push(kv(t, "and", n));
    }
    out.push(CardLine::from(""));
    out.push(CardLine::from(if run.is_empty() {
        "Exactly these roots keep it. Removing all of them, and nothing else, frees it; removing only some frees none of it.".to_string()
    } else {
        "Exactly these roots keep it, and running programs use it. Removing all the roots frees it once those programs exit.".to_string()
    }));
    out.push(CardLine::from(""));
    out.push(CardLine::heading(Span::styled("kept by", t.heading())));
    const SHOWN: usize = 8;
    for &h in hs.iter().take(SHOWN) {
        out.push(CardLine::from(vec![
            {
                let (mark, style) = holder_mark(t, d, &d.analysis.holders[h]);
                Span::styled(format!("{mark} "), style)
            },
            Span::raw(ellipsize(
                &report::describe_holder(d, h),
                w.saturating_sub(2),
            )),
        ]));
    }
    if hs.len() > SHOWN {
        out.push(para(
            t,
            &format!("… and {} more (⏎ lists them)", hs.len() - SHOWN),
        ));
    }
    push_biggest(t, d, &mut out, &sh.biggest(&d.snapshot, g, 5), w);
    out.push(CardLine::from(""));
    out.push(para(t, "⏎ its roots and paths"));
    out
}

pub(super) fn push_biggest<'a>(
    t: &Theme,
    d: &Loaded,
    out: &mut Vec<CardLine<'a>>,
    paths: &[u32],
    w: usize,
) {
    if paths.is_empty() {
        return;
    }
    out.push(CardLine::from(""));
    out.push(CardLine::heading(Span::styled("biggest", t.heading())));
    let s = &d.snapshot;
    let shown = &paths[..paths.len().min(5)];
    // Two of one name here get the start of their hash, as home's panel
    // does; a name shown once, its name alone.
    for (&p, hash) in shown.iter().zip(s.twin_hashes_among(shown)) {
        out.push(CardLine::from(vec![
            Span::styled(format!("{:>9} ", bytes(s.nar_size[p as usize])), t.muted()),
            Span::raw(super::home::with_hash(
                s.display_name(p),
                hash,
                w.saturating_sub(11),
            )),
        ]));
    }
    let names = shown.iter().map(|&p| s.display_name(p));
    if let Some(n) = trek_core::store::source_note(names) {
        out.push(para(t, &n));
    }
}

/// What a process's /proc link says it does with the path.
fn proc_link_means(what: &str) -> &'static str {
    match what {
        "exe" => "runs it",
        "maps" => "has it loaded",
        "environ" => "names it in its environment",
        "cwd" => "works in it",
        "root" => "has it as its root folder",
        w if w.starts_with("fd/") => "has a file of it open",
        w if w.starts_with("map_files/") => "has it loaded",
        _ => "",
    }
}

/// What a holder is, and what you could do about it (said, never done).
pub(super) fn verdict(d: &Loaded, i: usize) -> String {
    let h = &d.analysis.holders[i];
    let roots: Vec<_> = h.roots.iter().map(|&r| &d.roots[r]).collect();
    let current = roots.iter().any(|r| r.current);
    if h.held_elsewhere {
        let others = d.analysis.also_kept_by(h);
        let running = h.is(trek_core::roots::Category::RunningPrograms);
        // Another root at this very path: name it, it's what to remove too.
        let same = report::also_links(d, i);
        if !same.is_empty() {
            let who: Vec<String> = same.iter().map(|a| a.description.clone()).collect();
            let verb = match running {
                true => "Stopping it",
                false => "Removing these links",
            };
            return format!(
                "{verb} frees nothing alone: {} at this same path. Removing both frees what they keep together.",
                trek_core::format::and_list_verb(&who, "points", "point"),
            );
        }
        return match (running, others.is_empty()) {
            (true, true) => "Stopping it frees nothing by itself: other running programs use this same path. No other kind of root keeps it, so it goes once they all stop (a reboot does it).".into(),
            (true, false) => format!(
                "Stopping it frees nothing: {} keep this same path.",
                report::kinds_words(&others)
            ),
            (false, true) => "Removing these links frees nothing: other roots of this kind keep this path too.".into(),
            (false, false) => format!(
                "Removing these links frees nothing: {} keep this path too.",
                report::kinds_words(&others)
            ),
        };
    }
    let best = report::best_root(d, i);
    match &best.kind {
        RootKind::SystemGeneration { .. } | RootKind::CurrentSystem | RootKind::BootedSystem => {
            use trek_core::history::{Standing, standing};
            match standing(d, i) {
                Standing::Current => {
                    "The running system. It can't go until you switch to another generation.".into()
                }
                Standing::Running => {
                    "The running system, though the system profile points to another now. It \
                     can't go while it runs."
                        .into()
                }
                Standing::StartsNext => {
                    "What this machine starts at the next restart. It can't go until you choose \
                     another."
                        .into()
                }
                Standing::Other if roots.iter().any(|r| r.kind == RootKind::BootedSystem) => {
                    "The system this machine booted. It stays until you boot another.".into()
                }
                Standing::Other if trek_core::commands::goes_to_systems(&d.system) => {
                    "An old system generation, kept so you can go back (c says how). x adds it to a cleanup.".into()
                }
                Standing::Other => {
                    "An old system generation, kept so you can go back. x adds it to a cleanup."
                        .into()
                }
            }
        }
        RootKind::ProfileGeneration { .. } => {
            use trek_core::cleanup::{Access, access};
            if current {
                "This profile as it is now: what is installed.".into()
            } else if trek_core::roots::private(&best.link) {
                // Its profile link can't be read, so neither can which is in use.
                "A generation of somebody else's profile: which one they use is private.".into()
            } else {
                let how = access(best, &d.ctx, d.system.is_root);
                if how == Access::Mine {
                    "An old generation, kept so you can go back (c says how). x adds it to a cleanup.".into()
                } else if how == Access::Sudo {
                    "An old generation, kept so you can go back (c says how). x adds it to a cleanup, which asks for sudo.".into()
                } else {
                    let profile = trek_core::roots::profile_of(&best.link).unwrap_or(&best.link);
                    let path = tilde(profile, &d.ctx);
                    format!(
                        "An old generation of a profile you don't own. Its owner (or root) can remove old ones: `nix profile wipe-history --profile {path}`."
                    )
                }
            }
        }
        RootKind::HomeManagerGeneration { .. } => {
            if current {
                "Home Manager as it is now.".into()
            } else {
                "An old Home Manager generation, kept so you can go back (c says how). x adds it to a cleanup."
                    .into()
            }
        }
        RootKind::CurrentHome => {
            "Home Manager's own link to the generation in use. It moves when you switch to another."
                .into()
        }
        RootKind::ChannelsGeneration { .. } => {
            "The nixpkgs sources a channel provides (`<nixpkgs>`).".into()
        }
        RootKind::BuildResult | RootKind::DevShell
            if !roots.iter().any(|r| trek_core::projects::removable(&r.link)) =>
        {
            let what = match best.kind {
                RootKind::BuildResult => "A result link from a build",
                _ => "A dev shell",
            };
            format!(
                "{what}, in a folder nix-trek can't be sure only you can change (another \
                 person's, one others can write to, or one reached through a link), so a \
                 cleanup here leaves it alone."
            )
        }
        RootKind::BuildResult => {
            "A result link from a build. Without it, a cleanup can delete what it holds. x adds it to one.".into()
        }
        RootKind::DevShell => {
            "A dev shell, kept so that it opens at once. It's made again when you need it. x adds it to a cleanup.".into()
        }
        RootKind::RunningProgram => {
            if roots.iter().any(|r| r.hidden) && d.can_name_programs() {
                "In use by a running program; freed once it exits. The list of roots, under space, can say which: it takes sudo."
                    .into()
            } else {
                "In use by a running program; freed once it exits.".into()
            }
        }
        RootKind::NixCache => "Nix's own cache. Nix recreates it when needed.".into(),
        RootKind::Other => "nix-trek can't tell why this root exists.".into(),
    }
}

/// A verdict without what `x` does elsewhere, for the cleanup page, where
/// `x` cleans up and ⏎ ticks: "…go back (c says how)." `None` if it has
/// nothing of that.
fn without_x(verdict: &str) -> Option<String> {
    let at = verdict.find(" x adds it to a cleanup")?;
    Some(verdict[..at].to_string())
}

/// "8.5 MiB (36 paths, 1,601 recipes)". The recipes for what a root keeps
/// go with it, so it can free more paths than it needs.
fn frees_alone(h: &trek_core::analysis::Holder) -> String {
    let mut what = plural((h.frees_alone_paths - h.recipes) as u64, "path", "paths");
    if h.recipes > 0 {
        what.push_str(&format!(
            ", {}",
            plural(h.recipes as u64, "recipe", "recipes")
        ));
    }
    format!("{} ({what})", bytes(h.frees_alone_bytes))
}

/// `made`: when, for a generation; `gap`: the generations deleted just
/// older than it ("5–6 deleted between 4 and 7").
pub(super) fn holder_card<'a>(
    t: &Theme,
    d: &Loaded,
    i: usize,
    made: Option<u64>,
    gap: Option<String>,
    w: usize,
) -> Vec<CardLine<'a>> {
    let h = &d.analysis.holders[i];
    let desc = report::describe_holder(d, i);
    // Under it, the inspector puts the full path of what it points at.
    let mut out = vec![CardLine::heading(vec![
        {
            let (mark, style) = holder_mark(t, d, h);
            Span::styled(format!("{mark} "), style)
        },
        Span::styled(desc.clone(), t.heading()),
    ])];
    // Whether it can go comes first: on a short pane it's what is read.
    out.push(CardLine::from(verdict(d, i)));
    // Nix keeps what it was made from too, unless told not to.
    if h.frees_alone_bytes > h.closure_bytes {
        out.push(para(
            t,
            "It frees more than \"with deps\", as the recipes it was made from go too.",
        ));
    }
    out.push(CardLine::from(""));
    if let Some(made) = made {
        out.push(kv(t, "made", ago(now().saturating_sub(made))));
    }
    if let Some(gap) = gap {
        out.push(CardLine::from(Span::styled(gap, t.muted())));
    }
    out.extend([kv(t, "frees alone", frees_alone(h))]);
    // What frees alone counts beyond "with deps", by itself.
    if h.recipes_bytes > 0 {
        out.push(kv(t, "of it recipes", bytes(h.recipes_bytes)));
    }
    out.extend([
        kv(
            t,
            "with deps",
            format!(
                "{} ({})",
                bytes(h.closure_bytes),
                plural(h.closure_paths as u64, "path", "paths")
            ),
        ),
        kv(t, "with others", bytes(h.shares_bytes)),
        CardLine::from(""),
        CardLine::heading(Span::styled(
            if h.roots.len() == 1 {
                "link".to_string()
            } else {
                format!("{} links (all must go to free it)", h.roots.len())
            },
            t.heading(),
        )),
    ]);
    // One line a link, but /proc's grouped by process, a table under each.
    // Hundreds of programs can hold one path, so only so many lines.
    const LINES: usize = 40;
    let mut lines: Vec<(String, Vec<String>, bool)> = Vec::new();
    for &r in &h.roots {
        let root = &d.roots[r];
        // `{censored}`, or what Nix says on macOS even to root: `{lsof}`.
        if root.link.starts_with('{') {
            let hidden = match d.can_name_programs() {
                true => "a running program (only sudo can name it)",
                false => "a running program, which Nix can't name here",
            };
            lines.push((hidden.into(), vec![], false));
            continue;
        }
        let guessed = root.attribution == trek_core::roots::Attribution::Inferred;
        let proc = root.link.strip_prefix("/proc/").and_then(|rest| {
            let (pid, what) = rest.split_once('/')?;
            pid.bytes()
                .all(|b| b.is_ascii_digit())
                .then(|| (format!("/proc/{pid}"), what.to_string()))
        });
        match proc {
            Some((pid, what)) => match lines.iter_mut().find(|l| l.0 == pid) {
                Some(l) => l.1.push(what),
                None => lines.push((pid, vec![what], guessed)),
            },
            None => lines.push((tilde(&root.link, &d.ctx), vec![], guessed)),
        }
    }
    // A process's links as a table: the link, then what it means.
    let link_w = lines
        .iter()
        .flat_map(|(pid, parts, _)| parts.iter().map(move |p| pid.width() + 1 + p.width()))
        .max()
        .unwrap_or(0)
        .min(w / 2);
    let mut drawn = 0;
    let mut left = 0;
    for (head, parts, guessed) in &lines {
        let need = 1 + parts.len();
        if drawn + need > LINES {
            left += 1;
            continue;
        }
        drawn += need;
        let mut spans = match parts.is_empty() {
            true => vec![Span::raw(ellipsize(head, w.saturating_sub(2)))],
            false => {
                let pid = head.trim_start_matches("/proc/");
                vec![Span::raw(format!("process {pid}"))]
            }
        };
        if *guessed {
            spans.push(Span::styled(" (kind guessed from its name)", t.muted()));
        }
        out.push(CardLine::from(spans));
        for what in parts {
            let link = ellipsize(&format!("{head}/{what}"), link_w);
            let room = w.saturating_sub(link_w + 4);
            out.push(CardLine::from(vec![
                Span::raw(format!("  {link:link_w$}  ")),
                Span::styled(ellipsize(proc_link_means(what), room), t.muted()),
            ]));
        }
    }
    if left > 0 {
        out.push(para(t, &format!("… and {left} more")));
    }
    if h.frees_alone_paths > 0 {
        out.push(CardLine::from(""));
        out.push(para(
            t,
            "⏎ what it needs · f what removing it frees · w why",
        ));
    }
    out
}

/// A package's outputs, biggest first, one line each: what the output is
/// for in plain words, and its size. `this` is the one the card is about.
fn parts<'a>(
    t: &Theme,
    d: &Loaded,
    paths: &[u32],
    this: Option<u32>,
    w: usize,
) -> Vec<CardLine<'a>> {
    let s = &d.snapshot;
    let names: Vec<String> = paths
        .iter()
        .map(|&p| s.display_name(p).to_string())
        .collect();
    // What the names share, to a dash or a whole name: "sqlite-3.50.4"
    // of "sqlite-3.50.4-bin" and "-man". Nix calls the one without more "out".
    let Some(first) = names.first() else {
        return vec![];
    };
    let mut base = first.len();
    for n in &names {
        base = base.min(
            first
                .bytes()
                .zip(n.bytes())
                .take_while(|(a, b)| a == b)
                .count(),
        );
    }
    if !names.iter().any(|n| n.len() == base) {
        base = first[..base].rfind('-').unwrap_or(0);
    }
    let base = &first[..base];
    let mut rows: Vec<(u64, String, &str, bool)> = paths
        .iter()
        .zip(&names)
        .map(|(&p, n)| {
            let out = match n.strip_prefix(base).map(|x| x.trim_start_matches('-')) {
                Some("") | None => "out".to_string(),
                Some(x) => x.to_string(),
            };
            let what = match out.as_str() {
                "out" => "the package itself",
                "bin" => "its commands",
                "lib" => "its libraries",
                "dev" => "for building against it",
                "man" => "its manual pages",
                "doc" | "devdoc" => "its documentation",
                "info" => "its info manual",
                "static" => "its static libraries",
                "debug" => "for debuggers",
                _ => "",
            };
            (s.nar_size[p as usize], out, what, Some(p) == this)
        })
        .collect();
    rows.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    let ow = rows
        .iter()
        .map(|r| r.1.width())
        .max()
        .unwrap_or(0)
        .min(w / 4);
    let ww = rows.iter().map(|r| r.2.width()).max().unwrap_or(0);
    rows.into_iter()
        .map(|(size, out, what, here)| {
            let mut spans = vec![
                Span::raw(format!(
                    "  {:<ow$}  ",
                    trek_core::format::ellipsize(&out, ow)
                )),
                Span::styled(format!("{what:<ww$}  "), t.muted()),
                Span::raw(format!("{:>9}", bytes(size))),
            ];
            if here {
                let mark = match 2 + ow + 2 + ww + 2 + 9 + 17 <= w {
                    true => "  ← details below",
                    false => " ←",
                };
                spans.push(Span::styled(mark, t.muted()));
            }
            CardLine::from(Line::from(spans))
        })
        .collect()
}

pub(super) fn path_card<'a>(
    t: &Theme,
    d: &Loaded,
    p: u32,
    imp: Option<&Impact>,
    w: usize,
) -> Vec<CardLine<'a>> {
    let s = &d.snapshot;
    let m = d.analysis.mask[p as usize];
    let (glyph, style) = ("●", state_style(t, m));
    let mut out = vec![
        // A name too long loses its middle, as on a root's card: wrapped,
        // it would go under its mark and break mid-word.
        CardLine::heading(vec![
            Span::styled(format!("{glyph} "), style),
            Span::styled(
                ellipsize(s.display_name(p), w.saturating_sub(2)),
                t.heading(),
            ),
        ]),
        CardLine::from(""),
        kv(t, "alone", bytes(s.nar_size[p as usize])),
    ];
    if s.renamed(p) {
        let real = trek_core::store::name_of(s.base_name(p));
        out.push(kv(t, "Nix calls it", real.to_string()));
    }
    if let Some(what) = s.what_it_is(p) {
        out.push(kv(t, "what it is", what.into()));
    }
    let Some(i) = imp else { return out };
    out.push(kv(
        t,
        "with deps",
        format!(
            "{} ({})",
            bytes(i.closure_bytes),
            plural(i.closure_paths as u64, "path", "paths")
        ),
    ));
    let reg = s.registration_time[p as usize];
    if reg > 0 {
        out.push(kv(t, "added", ago(now().saturating_sub(reg as u64))));
    }
    // Nix writes recipes itself: that says nothing.
    if !s.is_derivation(p) {
        let from = s.came_from(p).describe().to_string();
        out.push(kv(t, "came from", from));
    }
    // Where it sits in the graph, each line with its direction: up to the
    // roots (any depth), up one step to its parents, down one step to its
    // children. These are three different counts; labelling the direction
    // keeps "used by 4" from being read against a list of 2 children.
    let parents = d
        .analysis
        .gc_preds
        .succ(p)
        .iter()
        .filter(|&&u| u != p && s.refs.succ(u).binary_search(&p).is_ok())
        .count();
    let children = s.refs.succ(p).iter().filter(|&&c| c != p).count();
    let rel = |arrow: &str, k: &str, v: String, hint: &str| {
        let v_w = v.width();
        CardLine::from(vec![
            Span::styled(format!("{arrow} "), t.accent()),
            Span::styled(format!("{k:<w$}", w = LABEL - 2), t.muted()),
            Span::raw(v),
            // Only beside its line, never wrapped under it.
            Span::styled(
                if LABEL + v_w + 2 + hint.width() <= w {
                    format!("  {hint}")
                } else {
                    String::new()
                },
                t.muted(),
            ),
        ])
    };
    out.push(CardLine::from(""));
    out.push(if i.garbage {
        CardLine::from(vec![
            Span::styled("↑ ", t.accent()),
            Span::styled(format!("{:<w$}", "kept alive by", w = LABEL - 2), t.muted()),
            Span::styled("nothing: garbage", t.garbage()),
        ])
    } else {
        rel(
            "↑",
            "kept alive by",
            format!(
                "{}, at any depth",
                plural(i.held_by.len() as u64, "root", "roots")
            ),
            "",
        )
    });
    out.push(rel(
        "↑",
        "used by",
        format!("{} directly", plural(parents as u64, "path", "paths")),
        "w why",
    ));
    out.push(rel(
        "↓",
        "needs",
        format!("{} directly", plural(children as u64, "path", "paths")),
        "⏎ open",
    ));
    out.push(CardLine::from(""));
    if i.garbage {
        out.push(para(
            t,
            "A cleanup would delete it: nothing keeps it alive.",
        ));
        return out;
    }
    out.push(CardLine::heading(Span::styled(
        "the roots that keep it",
        t.heading(),
    )));
    // By kind, under the words of its "kept by", so each has its roots.
    let groups = report::by_kind(
        i.held_by
            .iter()
            .map(|&h| (d.analysis.holders[h].category, h)),
    );
    let label = groups.iter().map(|g| g.0.short().len()).max().unwrap_or(0) + 2;
    let all: usize = groups.iter().map(|g| g.1.len()).sum();
    let mut shown = 0;
    'kinds: for (c, roots) in &groups {
        for (n, &h) in roots.iter().enumerate() {
            if shown == 6 && all > 6 {
                break 'kinds;
            }
            shown += 1;
            let (mark, hs) = holder_mark(t, d, &d.analysis.holders[h]);
            let word = if n == 0 { c.short() } else { "" };
            let room = w.saturating_sub(label + 2);
            out.push(CardLine::from(vec![
                Span::styled(format!("{word:<label$}"), t.muted()),
                Span::styled(format!("{mark} "), hs),
                Span::raw(ellipsize(&report::describe_holder(d, h), room)),
            ]));
        }
    }
    if all > shown {
        out.push(para(
            t,
            &format!("… and {} more · w lists them", all - shown),
        ));
    }
    out.push(CardLine::from(""));
    if let Some(how) = report::in_use_now(d, i.path, &i.held_by) {
        out.push(para(t, how.says()));
        return out;
    }
    out.push(CardLine::from(vec![
        Span::raw(if i.held_by.len() == 1 {
            "removing that root frees "
        } else {
            "removing all of those roots frees "
        }),
        Span::styled(bytes(i.frees_bytes), t.heading()),
    ]));
    out.push(para(
        t,
        "estimate: what a cleanup could delete. A rebuild without it may keep some.",
    ));
    out
}

/// "As it was …": a note begun as a sentence.
fn first_up(s: &str) -> String {
    let mut c = s.chars();
    c.next()
        .map_or_else(String::new, |f| f.to_uppercase().chain(c).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_paths_name_fits_beside_its_mark() {
        let d = trek_core::fixture::loaded();
        let t = Theme::new(true, true);
        let p = (0..d.snapshot.len() as u32)
            .find(|&p| d.snapshot.display_name(p).width() > 12)
            .unwrap();
        let card = path_card(&t, &d, p, None, 12);
        let head = card[0].line.to_string();
        assert!(head.starts_with("● "), "{head}");
        assert!(head.width() <= 12 && head.contains('…'), "{head}");
    }

    #[test]
    fn a_card_cut_short_ends_on_a_line_that_says_something() {
        let card = |s: &str| s.split('|').map(String::from).collect::<Vec<_>>();
        let cut = |s: &str, room| {
            let heading = |l: &String| l.starts_with('#');
            cut(card(s), room, heading, |l: &String| l.is_empty()).join("|")
        };
        // A heading at the cut: the gap above it goes, its first line comes.
        assert_eq!(cut("#a|1|2||#b|3|4", 5), "#a|1|2|#b|3");
        // A gap at the cut, a heading next: both gaps up to it go.
        assert_eq!(cut("#a|1||2||#b|3|4", 5), "#a|1|2|#b|3");
        // No gap to spare: the bare heading goes, as before.
        assert_eq!(cut("#a|1|#b|3", 3), "#a|1");
        assert_eq!(cut("#a|1|2", 5), "#a|1|2");
    }

    #[test]
    fn only_the_running_system_is_called_running() {
        let d = trek_core::fixture::after_boot();
        let of = |n: &str| {
            let i = (0..d.analysis.holders.len())
                .find(|&i| report::describe_holder(&d, i).starts_with(n))
                .unwrap();
            verdict(&d, i)
        };
        assert!(
            of("system, generation 3").starts_with("What this machine starts at the next restart")
        );
        assert!(of("system, generation 2").starts_with("The running system, though"));
    }

    #[test]
    fn a_path_added_a_moment_ago_says_just_now() {
        let mut d = trek_core::fixture::loaded();
        d.snapshot.registration_time[0] = now() as i64 - 5;
        let imp = trek_core::analysis::impact(&d.snapshot, &d.analysis, 0);
        let card: String = path_card(&Theme::new(true, true), &d, 0, Some(&imp), 60)
            .iter()
            .map(|l| l.line.to_string() + "\n")
            .collect();
        let added = card.lines().find(|l| l.starts_with("added")).expect(&card);
        assert!(added.ends_with("just now"), "{added}");
    }

    #[test]
    fn on_the_cleanup_page_a_generation_doesnt_offer_x() {
        // Every way a generation's verdict can say what x does.
        for (v, then) in [
            (
                "An old generation, kept so you can go back (c says how). x adds it to a cleanup.",
                "An old generation, kept so you can go back (c says how).",
            ),
            (
                "An old generation, kept so you can go back (c says how). x adds it to a cleanup, which asks for sudo.",
                "An old generation, kept so you can go back (c says how).",
            ),
            (
                "An old system generation, kept so you can go back. x adds it to a cleanup.",
                "An old system generation, kept so you can go back.",
            ),
        ] {
            assert_eq!(without_x(v).as_deref(), Some(then));
        }
        assert_eq!(without_x("Home Manager as it is now."), None);
    }

    #[test]
    fn a_profile_in_your_home_is_yours() {
        for (link, says) in [
            ("/homes/me/proj/my-shell-1-link", "x adds it to a cleanup."),
            (
                "/nix/var/nix/profiles/per-user/bob/profile-1-link",
                "a profile you don't own",
            ),
        ] {
            let mut d = trek_core::fixture::with_root_at(link);
            d.ctx.home = Some("/homes/me".into());
            let i = (0..d.analysis.holders.len())
                .find(|&i| report::best_root(&d, i).link == link)
                .unwrap();
            let v = verdict(&d, i);
            assert!(v.contains(says), "{link}: {v}");
        }
    }

    #[test]
    fn a_result_a_cleanup_cant_take_isnt_offered() {
        let Some(dir) = trek_core::fixture::owned_scratch("result") else {
            return;
        };
        let link = dir.join("result");
        let _ = std::fs::remove_file(&link);
        std::os::unix::fs::symlink("/nix/store/x", &link).unwrap();
        let link = link.to_string_lossy().into_owned();
        let said = |link: &str| {
            let d = trek_core::fixture::with_root_at(link);
            let i = (0..d.analysis.holders.len())
                .find(|&i| report::best_root(&d, i).link == link)
                .unwrap();
            verdict(&d, i)
        };
        // Yours, but reached through a linked folder.
        std::os::unix::fs::symlink(&dir, dir.join("through")).unwrap();
        let through = dir.join("through/result").to_string_lossy().into_owned();
        let (mine, theirs, linked) = (said(&link), said("/srv/bob/proj/result"), said(&through));
        let _ = std::fs::remove_dir_all(&dir);
        assert!(mine.ends_with("x adds it to one."), "{mine}");
        for v in [theirs, linked] {
            assert!(v.contains("can't be sure only you can change"), "{v}");
            assert!(!v.contains("isn't yours"), "{v}");
        }
    }

    #[test]
    fn somebody_elses_hidden_profile_isnt_called_old() {
        use std::os::unix::fs::PermissionsExt;
        let dir = trek_core::fixture::scratch("private");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o000)).unwrap();
        let link = dir.join("profile-2-link").to_string_lossy().into_owned();
        let d = trek_core::fixture::with_root_at(&link);
        let i = (0..d.analysis.holders.len())
            .find(|&i| report::best_root(&d, i).link == link)
            .unwrap();
        let v = verdict(&d, i);
        // Root reads anything: nothing is private to it.
        let private = trek_core::roots::private(&link);
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        if private {
            assert!(v.contains("which one they use is private"), "{v}");
        }
    }

    #[test]
    fn a_long_value_goes_on_under_itself() {
        let t = Theme::new(true, true);
        let line = kv(
            &t,
            "frees alone",
            "8.6 MiB (118 paths, 1,534 recipes)".into(),
        );
        let rows: Vec<String> = wrap_line(line.line, 36, line.hang)
            .iter()
            .map(|l| l.to_string())
            .collect();
        assert_eq!(
            rows,
            [
                "frees alone     8.6 MiB (118 paths, ",
                &format!("{}1,534 recipes)", " ".repeat(LABEL))
            ]
        );
        // A word longer than a row breaks; nothing is lost.
        let long = Line::from("/nix/store/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa-hello");
        let rows = wrap_line(long, 20, 0);
        assert_eq!(rows.len(), 3);
        let all: String = rows.iter().map(|l| l.to_string()).collect();
        assert_eq!(all, "/nix/store/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa-hello");
    }

    #[test]
    fn a_hidden_program_says_who_can_name_it() {
        let t = Theme::new(false, false);
        let mut d = trek_core::fixture::loaded();
        d.roots[0].link = "{lsof}".into();
        let i = (0..d.analysis.holders.len())
            .find(|&i| d.analysis.holders[i].roots.contains(&0))
            .unwrap();
        let card = |d: &Loaded| -> String {
            let lines = holder_card(&t, d, i, None, None, 80);
            lines.iter().map(|l| l.line.to_string() + "\n").collect()
        };
        // macOS: Nix says `{lsof}` even to root.
        d.ctx.read_proc = false;
        let s = card(&d);
        assert!(
            s.contains("which Nix can't name here") && !s.contains("sudo"),
            "{s}"
        );
        d.ctx.read_proc = true;
        assert!(card(&d).contains("only sudo can name it"));
    }
}
