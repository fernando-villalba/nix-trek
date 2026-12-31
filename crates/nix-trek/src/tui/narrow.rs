//! Narrowing a page's list: the filter (`/`) and the order (`o`). Both work
//! on the rows a page has made, whatever the page.

use ratatui::text::{Line, Span};
use trek_core::commands;
use trek_core::format::{ellipsize, plural};
use trek_core::load::Loaded;
use trek_core::report;
use trek_core::sharing::Sharing;
use unicode_width::UnicodeWidthStr;

use super::app::{App, Facts, Link, Row, View};
use super::theme::Theme;

/// What a page's list is narrowed to.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Narrow {
    /// Words a row must have, all of them.
    pub filter: String,
    /// Which of the page's `orders`; the first is how it comes.
    pub order: usize,
    /// All there is, not the few: the why page's every route, not only
    /// the shortest (`a`); a search's every store path found, not a few.
    pub all: bool,
    /// The why page from a path rather than from the roots (`W`): why that
    /// path (its base name) needs the page's, as `why a --depends-on b`.
    pub from: Option<String>,
}

impl Narrow {
    /// The list isn't as it comes, so it must be all there.
    pub fn active(&self) -> bool {
        self.order > 0 || !self.filter.trim().is_empty()
    }
}

/// Whether a page's list can be filtered. Not where rows are ticked: what is
/// ticked out of sight would be deleted all the same.
pub fn can_filter(view: &View) -> bool {
    match view {
        View::Installed
        | View::Generations
        | View::Config
        | View::AllRoots
        | View::Category(_)
        | View::Group(..)
        | View::Shared
        | View::Garbage
        | View::Frees(..)
        | View::Needs(_)
        | View::NeedsAll(_)
        | View::Build(..) => true,
        View::Home
        | View::Space
        | View::Cleanup
        | View::Next
        | View::Compare(..)
        | View::Diff(..)
        | View::Why(_)
        | View::Search(_) => false,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Order {
    Name,
    Size,
    From,
    FreesAlone,
    WithDeps,
    OnlyVia,
}

impl Order {
    pub fn name(self) -> &'static str {
        match self {
            Order::Name => "name",
            Order::Size => "size",
            Order::From => "where it comes from",
            Order::FreesAlone => "what it frees alone",
            Order::WithDeps => "size with deps",
            Order::OnlyVia => "what it adds",
        }
    }
}

/// The orders a page's list can be in; the first is how it comes.
pub fn orders(view: &View) -> &'static [Order] {
    match view {
        // Biggest first: what's worth knowing about is what takes room.
        View::Installed => &[Order::Size, Order::Name, Order::From],
        View::AllRoots | View::Category(_) => &[Order::FreesAlone, Order::WithDeps, Order::Name],
        // As its columns: "adds", then "with deps".
        View::Needs(_) => &[Order::OnlyVia, Order::WithDeps, Order::Name],
        View::Garbage | View::Shared | View::Frees(..) | View::NeedsAll(_) => {
            &[Order::Size, Order::Name]
        }
        _ => &[],
    }
}

/// A page's rows, narrowed.
pub(super) fn narrow(
    mut rows: Vec<Row>,
    d: &Loaded,
    sh: Option<&Sharing>,
    facts: &Facts,
    view: &View,
    n: &Narrow,
) -> Vec<Row> {
    // Installed comes by name; its first order is the biggest first.
    if (n.order > 0 || matches!(view, View::Installed))
        && let Some(&o) = orders(view).get(n.order)
    {
        sort(&mut rows, d, facts, o);
    }
    let filter = n.filter.to_lowercase();
    let asked: Vec<&str> = filter.split_whitespace().collect();
    if asked.is_empty() || !can_filter(view) {
        return rows;
    }
    let matches = |r: &Row| {
        words(r, d, sh, facts).is_some_and(|w| {
            let w = w.to_lowercase();
            asked.iter().all(|a| w.contains(a))
        })
    };
    let mut rows = only(rows, matches);
    if rows.is_empty() {
        rows.push(Row::Note("nothing on this page matches".into()));
        // A setting you haven't set yet isn't on the page: say where they
        // all are. A plain address works over SSH too. Short, to fit: the
        // inspector has it whole, to open.
        if *view == View::Config {
            let url = options_url(&asked).replace("https://", "");
            rows.push(Row::Note(
                "not set yet? NixOS lists every setting at".into(),
            ));
            rows.push(Row::Note(url));
        }
        rows.push(Row::Link(Link::SearchFor));
    }
    rows
}

/// Where NixOS lists every setting, searched for these words. Each word is
/// escaped: a `+`, `&` or `#` in one would otherwise change the query.
pub fn options_url(words: &[&str]) -> String {
    let words: Vec<String> = words.iter().map(|w| commands::url_escape(w)).collect();
    format!("https://search.nixos.org/options?query={}", words.join("+"))
}

/// The rows that match, each under the headings it had.
fn only(rows: Vec<Row>, matches: impl Fn(&Row) -> bool) -> Vec<Row> {
    let mut out = Vec::new();
    // The heading above, and the smaller one under it, until they're needed.
    let (mut heading, mut group) = (None, None);
    for r in rows {
        if r.is_heading() {
            (heading, group) = (Some(r), None);
            continue;
        }
        match r {
            Row::Note(ref s) => group = (!s.is_empty()).then_some(r),
            // A heading over settings: kept for those under it that match,
            // or shown itself when its name does.
            Row::Bunch(..) if !matches(&r) => group = Some(r),
            r => {
                // It says its whole name: the group above isn't its own.
                let under =
                    matches!(r, Row::Setting(_, _, said) if said > 0) || matches!(r, Row::Item(..));
                if !under {
                    group = None;
                }
                if !matches(&r) {
                    continue;
                }
                if let Some(h) = heading.take() {
                    if !out.is_empty() {
                        out.push(Row::Note(String::new()));
                    }
                    out.push(h);
                }
                out.extend(group.take());
                out.push(r);
            }
        }
    }
    out
}

/// What a row can be found by; `None` if it's never found.
fn words(r: &Row, d: &Loaded, sh: Option<&Sharing>, facts: &Facts) -> Option<String> {
    let s = &d.snapshot;
    Some(match r {
        Row::Package(p) => {
            let i = facts.places.get(p.place)?.items.get(p.index)?;
            let mut w = format!("{} {}", i.name, i.version);
            if let Some(o) = &i.origin {
                w.push(' ');
                w.push_str(&o.short());
                for (_, v) in o.long() {
                    w.push(' ');
                    w.push_str(&v);
                }
            }
            w
        }
        Row::Gen(g) => {
            let p = facts.history.get(g.profile)?;
            let g = p.generations.get(g.index)?;
            let mut w = vec![p.name.clone(), g.number.to_string()];
            if g.starts_next {
                w.push("starts next".into());
            } else if g.current {
                w.push("current".into());
            }
            if g.running && !g.current {
                w.push("running".into());
            }
            if g.booted {
                w.push("booted".into());
            }
            if let Some(c) = &g.change {
                w.extend(c.added.iter().chain(&c.removed).cloned());
                w.extend(
                    c.under
                        .iter()
                        .map(|u| format!("{} {} {}", u.name, u.old, u.new)),
                );
                let updated = c.updated.iter();
                w.extend(updated.map(|(name, old, new)| format!("{name} {old} {new}")));
                w.extend(c.pieces.iter().map(|p| p.name.clone()));
            }
            w.extend(super::home::quiet_words(g));
            w.join(" ")
        }
        Row::Holder(h) | Row::ByKind(crate::tui::app::KindRow { holder: h, .. }) => {
            let holder = d.analysis.holders.get(*h)?;
            let mut w = report::describe_holder(d, *h);
            w.push(' ');
            w.push_str(s.display_name(holder.target));
            for &r in &holder.roots {
                w.push(' ');
                w.push_str(&d.roots[r].link);
            }
            w
        }
        Row::Group(g) => {
            let sh = sh?;
            let name = report::group_name(d, sh.groups.get(*g as usize)?);
            format!("{name} {}", report::describe_group(d, sh, *g as usize))
        }
        Row::Setting(f, i, _) | Row::Idle(f, i) => {
            let (f, i) = facts.yours.read.as_ref()?.setting(*f, *i)?;
            let v = &i.value;
            format!("{} {} {} {}", f.name, i.name, v.text, v.items.join(" "))
        }
        Row::Item(f, i, k) => {
            let (f, i) = facts.yours.read.as_ref()?.setting(*f, *i)?;
            format!("{} {} {}", f.name, i.name, i.value.items.get(*k)?)
        }
        Row::Bunch(f, first) => {
            let f = facts.yours.read.as_ref()?.files.get(*f)?;
            let (_, n, name) = f.groups().into_iter().find(|g| g.0 == *first)?;
            let names: Vec<&str> = f.settings[*first..*first + n]
                .iter()
                .map(|s| s.name.as_str())
                .collect();
            format!("{} {name} {}", f.name, names.join(" "))
        }
        Row::Input(i) | Row::Worry(i) => {
            let i = facts.yours.flake.as_ref()?.inputs.get(*i)?;
            format!("{} {}", i.name, i.from)
        }
        Row::Copies(i) => facts.yours.flake.as_ref()?.copies.get(*i)?.what.clone(),
        r => s.display_name(r.path()?).to_string(),
    })
}

/// Sorts the things in a list; headings stay where they are.
fn sort(rows: &mut [Row], d: &Loaded, facts: &Facts, o: Order) {
    let kind = |r: &Row| match r {
        Row::Package(_) => 1,
        Row::Holder(_) | Row::ByKind(_) => 2,
        Row::Path(_) => 3,
        Row::Dep(_) => 4,
        _ => 0,
    };
    for run in rows.chunk_by_mut(|a, b| kind(a) == kind(b)) {
        if kind(&run[0]) > 0 {
            run.sort_by_cached_key(|r| key(r, d, facts, o));
        }
    }
}

/// What a row is sorted by: the biggest first, then by name.
fn key(r: &Row, d: &Loaded, facts: &Facts, o: Order) -> (std::cmp::Reverse<u64>, String) {
    let s = &d.snapshot;
    let item = |p: &super::app::PkgRow| facts.places.get(p.place)?.items.get(p.index);
    let size = match (o, r) {
        (Order::Size, Row::Package(p)) => item(p).map_or(0, |i| i.takes),
        (Order::Size, Row::Path(p)) => s.nar_size[*p as usize],
        (Order::OnlyVia, Row::Dep(dep)) => dep.only_via_bytes,
        (Order::WithDeps, Row::Dep(dep)) => dep.closure_bytes,
        (
            Order::FreesAlone,
            Row::Holder(h) | Row::ByKind(crate::tui::app::KindRow { holder: h, .. }),
        ) => d.analysis.holders[*h].frees_alone_bytes,
        (
            Order::WithDeps,
            Row::Holder(h) | Row::ByKind(crate::tui::app::KindRow { holder: h, .. }),
        ) => d.analysis.holders[*h].closure_bytes,
        _ => 0,
    };
    let name = match r {
        Row::Package(p) => {
            let name = item(p).map_or("", |i| &i.name);
            match (o, item(p).and_then(|i| i.origin.as_ref())) {
                (Order::From, Some(from)) => format!("{} {name}", from.short()),
                // Not known: last.
                (Order::From, None) => format!("\u{10ffff} {name}"),
                _ => name.to_string(),
            }
        }
        Row::Holder(h) | Row::ByKind(crate::tui::app::KindRow { holder: h, .. }) => {
            report::describe_holder(d, *h)
        }
        r => r.path().map_or("", |p| s.display_name(p)).to_string(),
    };
    (std::cmp::Reverse(size), name.to_lowercase())
}

impl App {
    /// The order the list is in, if it isn't how it comes.
    pub fn order(&self) -> Option<Order> {
        let l = self.level();
        let o = orders(&l.view).get(l.narrow.order).copied();
        o.filter(|_| l.narrow.order > 0)
    }

    /// `/` is being typed, rather than a search.
    pub fn filtering(&self) -> bool {
        self.typing && can_filter(&self.level().view)
    }

    /// `/`: filters the list on screen. Where nothing filters, it says so
    /// and points at `s`: one key, one meaning, on every page.
    pub fn start_filter(&mut self) {
        if self.data.is_none() {
            return;
        }
        if !can_filter(&self.level().view) {
            let what = match self.level().view {
                View::Search(_) => "/ filters a list; s changes the search",
                View::Cleanup => "no filter here: what's ticked out of sight would go too",
                _ => "nothing to filter here: s searches everything",
            };
            self.toast(what.into());
            return;
        }
        self.typing = true;
    }

    /// A key pressed while typing a filter or a search.
    pub fn edit_text(&mut self, edit: impl FnOnce(&mut String)) {
        if !self.filtering() {
            return self.edit_search(edit);
        }
        if let Some(l) = self.stack.last_mut() {
            edit(&mut l.narrow.filter);
        }
        self.relist();
    }

    /// ⏎ while typing. A filter keeps no spaces at its ends: spaces alone
    /// narrow nothing, so they leave no filter on.
    pub fn done_typing(&mut self) {
        if self.filtering()
            && let Some(l) = self.stack.last_mut()
        {
            l.narrow.filter = l.narrow.filter.trim().to_string();
        }
        self.typing = false;
        if self.selected_row() == Some(&Row::Link(Link::SearchFor)) {
            self.open();
        }
    }

    /// Esc while typing.
    pub fn cancel_typing(&mut self) {
        if !self.filtering() {
            return self.cancel_search();
        }
        self.typing = false;
        self.clear_filter();
    }

    /// Shows the whole list again, with the cursor on what it was on.
    /// False if it was all there.
    pub fn clear_filter(&mut self) -> bool {
        if self.level().narrow.filter.is_empty() {
            return false;
        }
        self.name_selections();
        if let Some(l) = self.stack.last_mut() {
            l.narrow.filter.clear();
        }
        let on = self.level().on_row();
        self.relist();
        if let Some(l) = self.stack.last_mut() {
            l.put_on(on);
        }
        self.select_named();
        true
    }

    /// `o`: the list in its next order, the cursor on the row it was on.
    pub fn next_order(&mut self) {
        let all = orders(&self.level().view);
        if all.is_empty() {
            return self.toast("this list has only one order".into());
        }
        let on = self.selected_row().and_then(|r| self.row_name(r));
        if let Some(l) = self.stack.last_mut() {
            l.narrow.order = (l.narrow.order + 1) % all.len();
        }
        self.relist();
        let rows = &self.level().rows;
        let at = on.and_then(|on| {
            rows.iter()
                .position(|r| self.row_name(r) == Some(on.clone()))
        });
        if let Some(at) = at {
            self.move_to(at);
        }
        let now = all[self.level().narrow.order];
        self.toast(format!("sorted by {}", now.name()));
    }
}

/// Whether a row of a filtered list is one that matched. Not the link
/// that searches everywhere, nor a heading over settings: one is kept
/// over those under it that match, and it matches only when they do.
pub fn is_match(r: &Row) -> bool {
    r.selectable() && !matches!(r, Row::Link(Link::SearchFor) | Row::Bunch(..))
}

fn found(rows: &[Row]) -> String {
    let n = rows.iter().filter(|r| is_match(r)).count();
    plural(n as u64, "match", "matches")
}

/// Beside a page's name: " / shell.nix  9 matches".
pub fn crumb(t: &Theme, filter: &str, rows: &[Row]) -> Vec<Span<'static>> {
    vec![
        Span::styled("  / ", t.accent()),
        Span::styled(ellipsize(filter, 24), t.heading()),
        Span::styled(format!("  {}", found(rows)), t.muted()),
    ]
}

/// The line over a list that is being filtered.
pub fn heading(t: &Theme, filter: &str, typing: bool, rows: &[Row], w: usize) -> Line<'static> {
    let cursor = if typing { "█" } else { "" };
    let found = found(rows);
    let text = format!("{}{cursor}", ellipsize(filter, w.saturating_sub(24)));
    let mut spans = vec![
        Span::styled("  / ", t.accent()),
        Span::styled(text.clone(), t.heading()),
    ];
    if !filter.trim().is_empty() {
        let used = 4 + text.width() + found.width();
        spans.push(Span::raw(" ".repeat(w.saturating_sub(used).max(2))));
        spans.push(Span::styled(found, t.muted()));
    }
    Line::from(spans)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_options_address_keeps_each_word_whole() {
        let url = |w: &[&str]| options_url(w).replace("https://search.nixos.org/options", "");
        assert_eq!(url(&["hardware", "bluetooth"]), "?query=hardware+bluetooth");
        assert_eq!(url(&["services.nginx"]), "?query=services.nginx");
        // What would end the query, or join two words, is escaped.
        assert_eq!(url(&["c++", "a&b", "#x"]), "?query=c%2B%2B+a%26b+%23x");
    }
}
