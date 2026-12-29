//! Finding packages: what is in the store, then all of nixpkgs, in one
//! search. The list of nixpkgs is downloaded only when asked for
//! (`trek_core::nixpkgs`).

use std::sync::Arc;

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Clear, Paragraph};
use trek_core::commands::{self, Way};
use trek_core::explore::search;
use trek_core::format::{ago, count, ellipsize, plural};
use trek_core::load::{Loaded, now};
use trek_core::nixpkgs::{DOWNLOAD, Fetch, Packages, Why};
use trek_core::report::{Have, here_mask, kept};
use unicode_width::UnicodeWidthStr;

use super::app::{App, CommandMenu, Link, MenuItem, Msg, ROW_LIMIT, Row, View};
use super::help::wrap;
use super::inspector::CardLine;
use super::theme::Theme;
use super::ui::block;

/// The list of nixpkgs: where it's at.
#[derive(Default)]
pub enum List {
    /// Not looked for yet.
    #[default]
    Unknown,
    /// Being read from the cache.
    Reading,
    /// There is none.
    Missing,
    Ready(Arc<Packages>),
}

/// Store results before "and 40 more", so nixpkgs' are in sight.
const FEW: usize = 8;
/// Nixpkgs results.
const MANY: usize = 100;

impl App {
    /// On the search page: reads the list, if an earlier run left one.
    pub fn want_list(&mut self) {
        self.read_list();
        self.first_list();
    }

    /// Reads the list an earlier run left, if there is one; downloads
    /// nothing (to pick among the store's own paths, say).
    pub fn read_list(&mut self) {
        if !matches!(self.list, List::Unknown) || self.offline {
            return;
        }
        if !Packages::here() {
            self.list = List::Missing;
            return;
        }
        self.list = List::Reading;
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let l = Packages::load().ok_or_else(String::new);
            let _ = tx.send(Msg::List(l.map(Box::new)));
        });
    }

    /// Reads what nixpkgs says the store's packages are off the list, if
    /// there is one, away from the screen: only their names' lines are
    /// kept (a few hundred KB, where the list is 12 MB).
    pub fn read_descriptions(&mut self) {
        let Some(d) = self.data.clone() else { return };
        // Only the last asked for is kept: one of a reading and one of a
        // download can cross, the older last.
        self.described_asked += 1;
        // Tests see only what they give it.
        if self.offline {
            return;
        }
        self.describing = true;
        let (seq, asked, tx) = (self.data_seq, self.described_asked, self.tx.clone());
        // Read for the search already, it's taken from there: not twice.
        let list = self.packages().cloned();
        std::thread::spawn(move || {
            use trek_core::describe::{Descriptions, names_in};
            let s = &d.snapshot;
            let names = names_in((0..s.len() as u32).map(|i| s.base_name(i)));
            let wanted = |n: &str| names.contains(n);
            let read = match list {
                Some(l) => Some(Descriptions::from_packages(&l, wanted)),
                None => Descriptions::read(wanted),
            };
            let _ = tx.send(Msg::Described(seq, asked, read.map(Arc::new)));
        });
    }

    /// A search of nixpkgs is what the search is for: without a list, the
    /// first one is got as it opens (its row says how it's going). Not as
    /// root, which keeps no files, and not for a picture.
    pub fn first_list(&mut self) {
        let root = self.data.as_ref().is_some_and(|d| d.system.is_root);
        if matches!(self.list, List::Missing) && !root && !self.pretend {
            self.get_list();
        }
    }

    /// Downloads the list, or a newer one: from the row that offers it and
    /// from `u`. One at a time.
    pub fn get_list(&mut self) {
        // Nothing is downloaded for a picture.
        if self.fetching.is_some() || self.pretend {
            return;
        }
        let Some(d) = &self.data else { return };
        let (nixos, root) = (d.system.nixos, d.system.is_root);
        let f = Arc::new(Fetch::default());
        self.fetching = Some(f.clone());
        self.list_error = None;
        self.rebuild_rows();
        // Tests see it start; nothing is asked of the network.
        if self.offline {
            return;
        }
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(Msg::List(f.run(nixos, root).map(Box::new)));
        });
    }

    pub fn got_list(&mut self, r: Result<Box<Packages>, String>) {
        let asked = self.fetching.take().is_some();
        match r {
            Ok(l) => {
                if asked {
                    let n = count(l.len() as u64);
                    self.toast(format!("{n} packages to search"));
                    // Shown above the row that tries again.
                    self.list_error = l.note.clone();
                }
                self.list = List::Ready(Arc::from(l));
                if asked {
                    self.read_descriptions();
                }
            }
            Err(e) => {
                if asked {
                    self.list_error = Some(e);
                }
                if !matches!(self.list, List::Ready(_)) {
                    self.list = List::Missing;
                }
            }
        }
        self.rebuild_rows();
    }

    pub fn packages(&self) -> Option<&Arc<Packages>> {
        match &self.list {
            List::Ready(l) => Some(l),
            _ => None,
        }
    }

    /// What is here, by name: worked out once for each reading.
    pub fn have(&mut self) -> Option<Arc<Have>> {
        if self.have.is_none() {
            let d = self.data.as_ref()?;
            self.have = Some(Arc::new(trek_core::report::have(d)));
        }
        self.have.clone()
    }

    /// The package of nixpkgs the cursor is on.
    pub fn found(&self) -> Option<(usize, &Why)> {
        match self.selected_row() {
            Some(Row::Found(i, why)) => Some((*i, why)),
            _ => None,
        }
    }

    /// The ways to get it.
    pub fn ways(&self) -> Vec<Way> {
        let (Some((i, why)), Some(d), Some(l)) = (self.found(), &self.data, self.packages()) else {
            return vec![];
        };
        let command = match why {
            Why::Command(c) => Some(c.as_str()),
            _ => None,
        };
        let rebuild = commands::rebuild("switch", self.config.as_ref(), self.machine());
        commands::ways(
            &d.system,
            &l.get(i),
            command,
            Some(&commands::sudo(&d.system, &rebuild)),
        )
    }

    /// ⏎ or `c` on it: pick a command to copy.
    pub fn ways_menu(&self) -> Option<CommandMenu> {
        let items: Vec<MenuItem> = self
            .ways()
            .into_iter()
            .map(|w| MenuItem {
                group: w.group.into(),
                label: w.kind.label(),
                shown: w.shown,
            })
            .collect();
        (!items.is_empty()).then_some(CommandMenu { items, selected: 0 })
    }
}

/// What the search page is made of, beyond the store.
pub struct Facts<'a> {
    pub list: &'a List,
    pub fetching: bool,
    pub error: Option<&'a str>,
}

/// `all`: every store result, rather than a few.
pub fn rows(d: &Loaded, f: &Facts, q: &str, all: bool) -> (Vec<Row>, Option<usize>) {
    let mut rows = Vec::new();
    let asked = !q.trim().is_empty();
    if asked {
        let (hits, total) = search(&d.snapshot, &d.analysis, q, ROW_LIMIT);
        let n = plural(total as u64, "result", "results");
        rows.push(Row::divider("in your store", &n));
        // A few, recipes last (search sorts them so), and every one when
        // they fit: one result and "show them all 7" would leave the rest
        // of the list blank. One over the limit would only swap a row for
        // a row.
        let few = match hits.len() {
            _ if all => hits.len(),
            n if n <= FEW + 1 => n,
            _ => FEW,
        };
        rows.extend(hits[..few].iter().map(|&p| Row::Path(p)));
        if hits.len() > few {
            rows.push(Row::Link(Link::AllFound(hits.len(), total)));
        } else if total > hits.len() {
            let more = count((total - hits.len()) as u64);
            rows.push(Row::Note(format!("… and {more} more")));
        } else if total == 0 {
            rows.push(Row::Note("nothing with that name".into()));
        }
    } else {
        rows.push(Row::Note("a name:     firefox".into()));
        rows.push(Row::Note("a command:  pg_isready".into()));
        rows.push(Row::Note("a purpose:  image viewer".into()));
    }
    rows.push(Row::Note(String::new()));

    let get = |rows: &mut Vec<Row>| {
        if let Some(e) = f.error {
            rows.push(Row::Note(e.into()));
        }
        rows.push(Row::Link(Link::GetList));
    };
    match f.list {
        List::Unknown | List::Reading => {
            rows.push(Row::divider("all of nixpkgs", "reading the list…"));
        }
        List::Missing => {
            rows.push(Row::divider("all of nixpkgs", ""));
            get(&mut rows);
        }
        List::Ready(l) => {
            let (hits, total) = l.search(q, MANY);
            let found = match asked {
                true => plural(total as u64, "result", "results"),
                false => format!("{} packages", count(l.len() as u64)),
            };
            let get_row = l.stale() || f.fetching || f.error.is_some();
            // How old it is: here, or beside the row that gets a newer one
            // (`get_age`), which has room for it when this hasn't.
            let note = match l.age_days() {
                _ if get_row && !f.fetching => found,
                0 => format!("{found} · today's list"),
                _ => format!(
                    "{found} · list from {}",
                    ago(now().saturating_sub(l.checked))
                ),
            };
            rows.push(Row::divider("all of nixpkgs", &note));
            if get_row {
                get(&mut rows);
            }
            let shown = hits.len();
            rows.extend(hits.into_iter().map(|h| Row::Found(h.index, h.why)));
            if total > shown {
                let more = count((total - shown) as u64);
                rows.push(Row::Note(format!(
                    "… and {more} more: another word would narrow it down"
                )));
            } else if asked && total == 0 {
                rows.push(Row::Note("nothing like that".into()));
            }
        }
    }
    (rows, None)
}

/// What the row that downloads says.
pub fn get_label(app_list: &List, fetching: Option<&Fetch>) -> String {
    match (fetching.map(Fetch::progress), app_list) {
        (Some(k), _) if k >= 1.0 => "unpacking the list…".into(),
        (Some(k), _) => format!("downloading the list… {:.0}%", k * 100.0),
        (None, List::Ready(_)) => "update the list".into(),
        // Whole in the narrowest list beside a map (46 columns at 100).
        (None, _) => format!("search nixpkgs too: downloads {DOWNLOAD}, once"),
    }
}

/// How old the list is, beside the row that gets a newer one: the heading
/// loses it first when there's no room, and an old list is when it counts.
pub fn get_age(app_list: &List, fetching: Option<&Fetch>) -> Option<String> {
    match (fetching, app_list) {
        (None, List::Ready(l)) => Some(format!(
            "list from {}",
            ago(now().saturating_sub(l.checked))
        )),
        _ => None,
    }
}

/// "○ postgresql_17 17.12   has the command pg_isready". `here`: the
/// kinds of root that keep it, when it's in the store; its `●` and "in
/// your store" in their state's colour, kept or shared.
pub fn row(
    t: &Theme,
    l: &Packages,
    i: usize,
    why: &Why,
    here: Option<u8>,
    w: usize,
) -> Line<'static> {
    let p = l.get(i);
    let (dot, style) = match here {
        Some(mask) => ("●", super::rows::state_style(t, mask)),
        None => ("○", t.muted()),
    };
    // What would stop it, where "in your store" goes when it's here.
    let warning = p.warnings().into_iter().find(|w| w.refused);
    let (tag, tag_style) = match (here, warning) {
        (Some(_), _) => ("in your store".to_string(), style),
        (None, Some(w)) => (format!("▲ {}", w.tag), t.warn()),
        (None, None) => (String::new(), t.live()),
    };
    let room = w.saturating_sub(4 + if tag.is_empty() { 0 } else { tag.width() + 2 });
    // Names line up what's said about them, unless they're long: in every
    // row, with a tag at its end or without.
    let col = (w.saturating_sub(4) * 2 / 5).clamp(18, 44);
    let attr = ellipsize(p.attr, room);
    let mut left = attr.width();
    let mut spans = vec![Span::styled(format!("  {dot} "), style), Span::raw(attr)];
    if !p.version.is_empty() && left + 1 + p.version.width() <= col {
        spans.push(Span::styled(format!(" {}", p.version), t.muted()));
        left += 1 + p.version.width();
    }
    // Two spaces at least, and what's said starts in one column.
    let gap = (col + 2).saturating_sub(left).max(2);
    let said = room.saturating_sub(left + gap);
    if said >= 12 {
        let (s, style) = match why {
            Why::Command(c) => (format!("has the command {c}"), t.accent()),
            _ => (p.about.to_string(), t.muted()),
        };
        // To the last whole word: the rest is in the details.
        let s = trek_core::format::cut_words(&s, said);
        left += gap + s.width();
        spans.push(Span::raw(" ".repeat(gap)));
        spans.push(Span::styled(s, style));
    }
    // To the edge, for the highlight.
    let used = 4 + left + tag.width();
    spans.push(Span::raw(" ".repeat(w.saturating_sub(used))));
    spans.push(Span::styled(tag, tag_style));
    Line::from(spans)
}

/// The details of a package.
pub fn card(
    t: &Theme,
    l: &Packages,
    i: usize,
    why: &Why,
    have: Option<&Have>,
    w: usize,
) -> Vec<CardLine<'static>> {
    let p = l.get(i);
    let kept = have.and_then(|h| kept(h, &p));
    let mut out = vec![
        CardLine::heading(vec![
            Span::styled(p.attr.to_string(), t.heading()),
            Span::styled(format!(" {}", p.version), t.muted()),
        ]),
        CardLine::from(""),
    ];
    let mut say = |s: &str, style: Style| {
        out.extend(
            wrap(s, w)
                .into_iter()
                .map(|s| CardLine::from(Span::styled(s, style))),
        );
    };
    if !p.about.is_empty() {
        say(&format!("{}.", p.about.trim_end_matches('.')), Style::new());
    }
    for w in p.warnings() {
        say(&format!("▲ {}", w.said), t.warn());
    }
    out.push(CardLine::from(""));
    // By name and version: another build of them can't be told apart.
    let others: Vec<&str> = kept
        .into_iter()
        .flatten()
        .map(|(v, _)| v.as_str())
        .collect();
    let not = |s: String| {
        CardLine::from(vec![
            Span::styled("○ ", t.muted()),
            Span::styled(s, t.muted()),
        ])
    };
    out.push(match others.as_slice() {
        _ if others.contains(&p.version) => CardLine::from(vec![
            Span::styled(
                "● ",
                super::rows::state_style(
                    t,
                    kept.and_then(|k| k.get(p.version)).copied().unwrap_or(0),
                ),
            ),
            Span::raw("this version is in your store"),
        ]),
        [] => not("not installed here".into()),
        [one] => not(format!("your store has {one}, not this version")),
        [.., last] => not(format!(
            "your store has {} and {last}, not this version",
            others[..others.len() - 1].join(", ")
        )),
    });
    let mut all: Vec<&str> = p.commands().collect();
    if let Why::Command(c) = why
        && let Some(at) = all.iter().position(|x| x == c)
    {
        let c = all.remove(at);
        all.insert(0, c);
    }
    if !all.is_empty() {
        out.push(CardLine::from(""));
        let n = plural(all.len() as u64, "command", "commands");
        out.push(CardLine::heading(Span::styled(n, t.heading())));
        const SHOWN: usize = 24;
        let mut s = all[..all.len().min(SHOWN)].join("  ");
        if all.len() > SHOWN {
            s.push_str(&format!("  … and {} more", all.len() - SHOWN));
        }
        for (n, line) in wrap(&s, w).into_iter().enumerate() {
            // The one you were looking for stands out.
            let first = all[0];
            let matched = matches!(why, Why::Command(_));
            let line = match line.strip_prefix(first).filter(|_| n == 0 && matched) {
                Some(rest) => CardLine::from(vec![
                    Span::styled(first.to_string(), t.accent()),
                    Span::styled(rest.to_string(), t.muted()),
                ]),
                None => CardLine::from(Span::styled(line, t.muted())),
            };
            out.push(line);
        }
    }
    out
}

/// What downloading would get, for the row that does it.
pub fn list_card(t: &Theme, l: Option<&Packages>, w: usize) -> Vec<CardLine<'static>> {
    let mut out = Vec::new();
    let mut say = |s: &str| {
        out.extend(
            wrap(s, w)
                .into_iter()
                .map(|s| CardLine::from(Span::styled(s, t.muted()))),
        );
        out.push(CardLine::from(""));
    };
    match l {
        None => say(&format!(
            "Nothing on this machine knows every package there is, or the commands in them. \
             This downloads two lists that do ({DOWNLOAD}). After that, searching is instant \
             and works offline.",
        )),
        Some(l) => say(&format!(
            "The list here describes {}, as it was {}. Packages may have newer versions \
             since. If nothing has changed, nothing is downloaded.",
            l.channel,
            ago(now().saturating_sub(l.checked))
        )),
    }
    say(
        "From channels.nixos.org, the packages. From github.com, the commands: nix-index-database, made by people in the Nix community.",
    );
    say("Kept in nix-trek's own cache, not in the Nix store.");
    out
}

/// The map's place, when the cursor is on a package that isn't here: what
/// to type to get it.
pub fn ways_panel(f: &mut Frame, app: &App, area: Rect) {
    let t = &app.theme;
    let (Some((i, _)), Some(l)) = (app.found(), app.packages()) else {
        return;
    };
    let title = Line::from(vec![
        Span::styled(" how to get ", t.muted()),
        Span::styled(format!("{} ", l.get(i).attr), t.heading()),
    ]);
    let b = block(t, title);
    let inner = b.inner(area);
    let (w, mut room) = (inner.width as usize, inner.height as usize);
    // What would stop the commands working, first: on a small screen this
    // is all there is of the details. (That it isn't free, they say.)
    let mut out: Vec<Line> = Vec::new();
    for warning in l.get(i).warnings().iter().filter(|w| w.refused) {
        let said = wrap(&format!("▲ {}", warning.said), w);
        out.extend(
            said.into_iter()
                .map(|s| Line::from(Span::styled(s, t.warn()))),
        );
    }
    if !out.is_empty() && room > out.len() + 2 {
        out.push(Line::from(""));
    }
    room = room.saturating_sub(out.len());
    let ways = app.ways();
    let groups = |ways: &[Way]| {
        let mut g: Vec<&str> = ways.iter().map(|w| w.group).collect();
        g.dedup();
        g.len()
    };
    let command = |w: &Way, width: usize| {
        let c = w.shown.command.clone().unwrap_or_default();
        wrap(&c, width)
    };
    // As much as fits: air, then the headings, then the last ways go.
    let lines: usize = ways.iter().map(|x| command(x, w - 2).len()).sum();
    let headed = room >= lines + groups(&ways);
    let airy = room >= (lines + groups(&ways) * 2).saturating_sub(1);
    let what = |x: &Way| wrap(&x.shown.what, w - 2);
    let said: usize = ways.iter().map(|x| what(x).len() + 1).sum();
    let explained = room >= lines + groups(&ways) * 2 + said;
    let mut last = "";
    // Where each way ends, to tell how many are seen whole.
    let mut ends = Vec::new();
    for way in &ways {
        if headed && way.group != last {
            if airy && !explained && !last.is_empty() {
                out.push(Line::from(""));
            }
            out.push(Line::from(Span::styled(way.group, t.muted())));
            last = way.group;
        }
        let width = if headed { w - 2 } else { w };
        for c in command(way, width) {
            let pad = if headed { "  " } else { "" };
            out.push(Line::from(vec![
                Span::raw(pad),
                Span::styled(c, t.heading()),
            ]));
        }
        if explained {
            for s in what(way) {
                out.push(Line::from(Span::styled(format!("  {s}"), t.muted())));
            }
            out.push(Line::from(""));
        }
        ends.push(out.len());
    }
    let seen = ends.iter().filter(|&&e| e <= inner.height as usize).count();
    // Those that don't fit are in the menu ⏎ opens: it says how many.
    let these = match seen < ways.len() {
        true => format!(" copy one of all {} ", ways.len()),
        false => " copy one of these ".into(),
    };
    let foot = Line::from(vec![
        Span::raw(" "),
        Span::styled("⏎", t.accent()),
        Span::styled(these, t.muted()),
    ]);
    f.render_widget(Clear, area);
    f.render_widget(b.title_bottom(foot), area);
    f.render_widget(Paragraph::new(out), inner);
}

/// `u` gets the list of nixpkgs, or a newer one, from any page: the
/// search searches it, the inspector says what packages are for with it.
pub fn can_update(app: &App) -> bool {
    !matches!(app.list, List::Reading) && app.fetching.is_none() && app.data.is_some()
}

/// Whether `u` is worth showing in the key bar: on a search, or where
/// the inspector offers the list to say what the package selected is for.
/// It works everywhere; elsewhere it would mean nothing there.
pub fn update_shown(app: &App, width: u16) -> bool {
    if matches!(app.level().view, View::Search(_)) {
        return true;
    }
    if !app.inspector_shown(width) {
        return false;
    }
    let offered = app.described.is_none() && app.described_read;
    let package = || {
        let d = app.data.as_ref()?;
        let p = app.selected_row().and_then(|r| app.path_of(r))?;
        trek_core::describe::name_and_version(d.snapshot.base_name(p))
    };
    offered && package().is_some()
}

/// Why `u` gets nothing now.
pub fn why_no_update(app: &App) -> &'static str {
    match () {
        _ if app.fetching.is_some() => "already getting the list of nixpkgs",
        _ if app.data.is_none() => "still reading the store",
        _ => "still reading the list of nixpkgs",
    }
}

/// The kinds of root that keep package `i`, when this version is here.
pub fn here(have: Option<&Arc<Have>>, l: &Packages, i: usize) -> Option<u8> {
    have.and_then(|h| here_mask(h, &l.get(i)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_said_lines_up() {
        let t = Theme::new(false, false);
        // At 100 columns names line up at 38: one short of it, one at it,
        // and one past it.
        let row = |name: &str| format!("{name}\t{name}\t\t\t\t\tsaid");
        let l = Packages::of(&[
            &row(&"a".repeat(37)),
            &row(&"b".repeat(38)),
            &row(&"c".repeat(39)),
        ]);
        let at = |i: usize| {
            let line = row_text(&row_of(&t, &l, i));
            line.find("said").unwrap()
        };
        assert_eq!(at(0), at(1));
        assert!(at(2) > at(1));
        // A tag at the end ("▲ broken") moves nothing.
        let l = Packages::of(&[&row("a"), "b\tb\t\t\t\tb\tsaid"]);
        assert_eq!(at_in(&t, &l, 0), at_in(&t, &l, 1));
    }

    fn at_in(t: &Theme, l: &Packages, i: usize) -> usize {
        row_text(&row_of(t, l, i)).find("said").unwrap()
    }

    fn row_of(t: &Theme, l: &Packages, i: usize) -> Line<'static> {
        row(t, l, i, &Why::About, None, 100)
    }

    /// "in your store" and its `●` say the state of what's here, as a
    /// path's `●` does: kept by one kind of root, or shared by two.
    #[test]
    fn in_your_store_is_in_its_states_colour() {
        let t = Theme::new(true, true);
        let l = Packages::of(&["hello\thello\t2.12\t\t\t\tsaid"]);
        for (mask, want) in [(0b01, t.live()), (0b11, t.shared())] {
            let line = row(&t, &l, 0, &Why::About, Some(mask), 100);
            let style = |s: &str| {
                line.spans
                    .iter()
                    .find(|x| x.content.contains(s))
                    .unwrap()
                    .style
            };
            assert_eq!(style("in your store"), want, "{mask:b}");
            assert_eq!(style("●"), want, "{mask:b}");
        }
    }

    fn row_text(l: &Line) -> String {
        l.spans.iter().map(|s| s.content.as_ref()).collect()
    }
}
