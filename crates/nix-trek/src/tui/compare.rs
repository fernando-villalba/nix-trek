//! Two generations, or any two store paths, side by side: what differs is
//! `trek_core::compare`'s job.

use ratatui::text::Span;
use trek_core::compare::Pair;
use trek_core::format::{ago, plural};
use trek_core::history::Generation;
use trek_core::load::now;
use trek_core::update::Preview;

use super::app::{App, Facts, Row, View};
use super::inspector::CardLine;
use super::theme::Theme;

/// What a comparison found. Working it out reads the store, so it's kept
/// while its page is in the trail.
pub struct Compared {
    /// The reading it is about, and the page.
    key: (u64, View),
    pub preview: Preview,
}

impl Compared {
    /// Whether this is what a page compares.
    fn is_about(&self, view: &View) -> bool {
        self.key.1 == *view
    }

    /// The same, in reading `seq`.
    fn is_for(&self, seq: u64, view: &View) -> bool {
        self.key.0 == seq && self.is_about(view)
    }
}

/// What `d` can compare: a generation (its profile's place in the history,
/// its number, and its store path), or a store path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Side {
    Gen(usize, u32, u32),
    Path(u32),
}

impl Side {
    fn path(self) -> u32 {
        match self {
            Side::Gen(_, _, p) | Side::Path(p) => p,
        }
    }
}

impl App {
    fn selected_link(&self) -> Option<String> {
        let (_, g) = self.selected_generation()?;
        Some(self.data.as_ref()?.roots.get(g.root)?.link.clone())
    }

    /// The generation marked to compare.
    pub fn is_picked(&self, g: &Generation) -> bool {
        let root = self.data.as_ref().and_then(|d| d.roots.get(g.root));
        root.is_some_and(|r| Some(&r.link) == self.picking.as_ref())
    }

    /// The store paths this page's rows stand for, with the first row of
    /// each. Not generations: they are compared as generations.
    pub fn comparable(&self) -> Vec<(usize, u32)> {
        if !can_compare_here(&self.level().view) {
            return vec![];
        }
        let mut seen = std::collections::HashSet::new();
        let rows = self.level().rows.iter().enumerate();
        let path = |(i, r): (usize, &Row)| match r {
            Row::Gen(_) | Row::Gens(_) => None,
            r => self.path_of(r).map(|p| (i, p)),
        };
        rows.filter_map(path)
            .filter(|(_, p)| seen.insert(*p))
            .collect()
    }

    /// What the selection is, to `d`.
    fn selected_side(&self) -> Option<Side> {
        let d = self.data.as_ref()?;
        match self.selected_row()? {
            Row::Gen(row) => {
                let g = self.history.get(row.profile)?.generations.get(row.index)?;
                let target = d.analysis.holders.get(g.holder)?.target;
                Some(Side::Gen(row.profile, g.number, target))
            }
            r if can_compare_here(&self.level().view) => self.path_of(r).map(Side::Path),
            _ => None,
        }
    }

    /// What is marked to compare.
    fn marked_side(&self) -> Option<Side> {
        if let Some((profile, g)) = self.picked() {
            let d = self.data.as_ref()?;
            let target = d.analysis.holders.get(g.holder)?.target;
            return Some(Side::Gen(profile, g.number, target));
        }
        self.picked_path().map(Side::Path)
    }

    /// The store path marked to compare (not a generation).
    pub fn picked_path(&self) -> Option<u32> {
        let d = self.data.as_ref()?;
        d.snapshot.lookup(self.picking_path.as_deref()?)
    }

    /// The store path of what's marked: a generation's system, or the path.
    pub fn marked_path(&self) -> Option<u32> {
        self.marked_side().map(Side::path)
    }

    /// What's marked, named for the bottom line: "nix-tree-0.7.0",
    /// "system 7".
    pub fn marked_label(&self) -> Option<String> {
        let d = self.data.as_ref()?;
        Some(match self.marked_side()? {
            Side::Gen(profile, n, _) => format!("{} {n}", self.history[profile].name),
            Side::Path(p) => label(&d.snapshot, p),
        })
    }

    /// What `d` does on the selection: "compare" (or, with nothing marked,
    /// mark it to), "forget" (it's the one marked), or nothing.
    pub fn d_does(&self) -> Option<&'static str> {
        let here = self.selected_side()?;
        match self.marked_side() {
            Some(m) if m == here => Some("forget"),
            _ => Some("compare"),
        }
    }

    /// `d`: marks what's selected to compare; on another, anywhere,
    /// compares the two; on the marked one again, forgets it. Two
    /// generations of a profile compare as generations; anything else as
    /// two store paths.
    pub fn compare(&mut self) {
        let Some(d) = self.data.clone() else { return };
        let Some(here) = self.selected_side() else {
            let say = match self.marked_label() {
                Some(m) => format!("d on a generation or a store path compares it with {m}"),
                None => "d compares two generations, or two store paths: select one".into(),
            };
            return self.toast(say);
        };
        let Some(marked) = self.marked_side() else {
            match here {
                Side::Gen(..) => self.picking = self.selected_link(),
                Side::Path(p) => self.picking_path = Some(d.snapshot.full_path(p)),
            }
            return;
        };
        self.stop_picking();
        if marked == here {
            return;
        }
        let view = match (marked, here) {
            (Side::Gen(pa, a, _), Side::Gen(pb, b, _)) if pa == pb => {
                View::Compare(self.history[pa].path.clone(), a.min(b), a.max(b))
            }
            _ if marked.path() == here.path() => {
                let s = d.snapshot.full_path(here.path());
                return self.toast(format!("both are {s}: nothing differs"));
            }
            _ => {
                let s = &d.snapshot;
                let (old, new) = trek_core::compare::in_order(s, marked.path(), here.path());
                View::Diff(s.full_path(old), s.full_path(new))
            }
        };
        self.work_out(&view);
        self.push(view);
    }

    /// The generation marked to compare.
    pub fn picked(&self) -> Option<(usize, &Generation)> {
        let link = self.picking.as_ref()?;
        let d = self.data.as_ref()?;
        self.history.iter().enumerate().find_map(|(i, p)| {
            let g = p
                .generations
                .iter()
                .find(|g| d.roots.get(g.root).map(|r| &r.link) == Some(link))?;
            Some((i, g))
        })
    }

    /// Forgets what's marked.
    pub fn stop_picking(&mut self) {
        self.picking = None;
        self.picking_path = None;
    }

    /// Whether something is marked to compare.
    pub fn is_picking(&self) -> bool {
        self.marked_side().is_some()
    }

    /// The two store paths a comparison page is about, older first.
    pub(super) fn compared_paths(&self, view: &View) -> Option<(u32, u32)> {
        let d = self.data.as_ref()?;
        match view {
            View::Compare(..) => {
                let pair = self.pair(view)?;
                Some((pair.target(d, pair.old), pair.target(d, pair.new)))
            }
            View::Diff(old, new) => Some((d.snapshot.lookup(old)?, d.snapshot.lookup(new)?)),
            _ => None,
        }
    }

    pub(super) fn pair(&self, view: &View) -> Option<Pair<'_>> {
        let View::Compare(path, old, new) = view else {
            return None;
        };
        let p = self.history.iter().find(|p| p.path == *path)?;
        Pair::new(p, *old, *new)
    }

    /// Compares what a page is about, unless that is done.
    pub(super) fn work_out(&mut self, view: &View) {
        let (View::Compare(..) | View::Diff(..), Some(d)) = (view, self.data.clone()) else {
            return;
        };
        let seq = self.data_seq;
        // Only those of pages still in the trail, of this reading.
        let stack = &self.stack;
        let kept = |c: &Compared| stack.iter().any(|l| c.is_for(seq, &l.view));
        self.compared.retain(|c| kept(c) || c.is_for(seq, view));
        if self.compared_for(view).is_some() {
            return;
        }
        let key = (seq, view.clone());
        let preview = match view {
            View::Diff(..) => self
                .compared_paths(view)
                .map(|(old, new)| trek_core::compare::paths(&d, old, new)),
            _ => self.pair(view).map(|p| p.compare(&d)),
        };
        if let Some(preview) = preview {
            self.compared.push(Compared { key, preview });
        }
    }

    /// What a page compares, if it's worked out.
    pub(super) fn compared_for(&self, view: &View) -> Option<&Compared> {
        let seq = self.data_seq;
        self.compared.iter().find(|c| c.is_for(seq, view))
    }

    /// Whether the page compares two generations, or two paths.
    pub fn is_comparison(&self) -> bool {
        matches!(self.level().view, View::Compare(..) | View::Diff(..))
    }

    /// What the page on screen compares found, if it compares.
    pub fn compared_here(&self) -> Option<&Compared> {
        self.is_comparison()
            .then(|| self.compared_for(&self.level().view))
            .flatten()
    }

    /// What the two compared are called, older first: "3" and "5" (the
    /// generations), or as the engine calls two paths: "the older" and
    /// "the newer" for two of one package, else their names.
    pub fn compared_labels(&self) -> Option<(String, String)> {
        let view = &self.level().view;
        match view {
            View::Compare(_, old, new) => Some((old.to_string(), new.to_string())),
            View::Diff(..) => {
                let (old, new) = self.compared_paths(view)?;
                let s = &self.data.as_ref()?.snapshot;
                Some(trek_core::compare::sides(s, old, new))
            }
            _ => None,
        }
    }

    /// The generations on screen, when they are being compared.
    #[cfg(test)]
    pub fn comparing(&self) -> Option<(u32, u32)> {
        match self.level().view {
            View::Compare(_, old, new) => Some((old, new)),
            _ => None,
        }
    }
}

/// A comparison's rows. Those of an earlier reading are gone by now: it's
/// worked out again first (`work_out`).
pub fn rows(facts: &Facts, view: &View) -> Vec<Row> {
    match facts.compared.iter().find(|c| c.is_about(view)) {
        // Two paths that need the same: not "a user, a group…", which is
        // what two systems hide.
        Some(c)
            if matches!(view, View::Diff(..)) && trek_core::compare::own_files_only(&c.preview) =>
        {
            let mut rows = vec![Row::Note(String::new())];
            rows.extend(trek_core::compare::OWN_FILES.map(|s| Row::Note(s.into())));
            if let Some(words) = c.preview.closure_words() {
                rows.push(Row::Note(words));
            }
            rows
        }
        Some(c) => {
            super::update::changes_and(&c.preview, facts.places, true, (&[], 0, &[]), facts.folds)
        }
        None if matches!(view, View::Diff(..)) => {
            vec![Row::Note("one of these is gone from the store".into())]
        }
        None => vec![Row::Note("one of these generations is gone".into())],
    }
}

/// Where `d` compares two paths: not where the rows are already a
/// comparison, or what to clean up.
fn can_compare_here(view: &View) -> bool {
    !matches!(
        view,
        View::Compare(..) | View::Diff(..) | View::Next | View::Cleanup | View::Generations
    )
}

/// What the two are, when nothing is selected.
pub fn card(app: &App) -> Option<Vec<CardLine<'static>>> {
    if matches!(app.level().view, View::Diff(..)) {
        return paths_card(app);
    }
    let t = &app.theme;
    let pair = app.pair(&app.level().view)?;
    let mut out = vec![
        CardLine::heading(Span::styled(
            format!(
                "{}, {} and {}",
                pair.profile.name, pair.old.number, pair.new.number
            ),
            t.heading(),
        )),
        CardLine::from(""),
    ];
    for g in [pair.old, pair.new] {
        let mut v = super::cleanup::made(g.created);
        if g.current {
            v.push_str(" (current)");
        }
        let label = format!("{} made", g.number);
        out.push(super::inspector::kv(t, &label, v));
    }
    out.push(differ(t, app.compared_for(&app.level().view)));
    Some(out)
}

/// "differ   3 packages"
fn differ(t: &Theme, c: Option<&Compared>) -> CardLine<'static> {
    let n = c.map_or(0, |c| c.preview.changes.len());
    super::inspector::kv(t, "differ", plural(n as u64, "package", "packages"))
}

/// Two store paths: what each is, when it came, and what it takes.
fn paths_card(app: &App) -> Option<Vec<CardLine<'static>>> {
    let t = &app.theme;
    let d = app.data.as_ref()?;
    let s = &d.snapshot;
    let view = &app.level().view;
    let (old, new) = app.compared_paths(view)?;
    let mut out = vec![
        CardLine::heading(Span::styled(
            trek_core::compare::title(s, old, new),
            t.heading(),
        )),
        CardLine::from(""),
    ];
    // "older" and "newer", or each one's name when neither is older.
    let (o, n) = trek_core::compare::sides(s, old, new);
    for (label, p) in [(o, old), (n, new)] {
        let label = label.strip_prefix("the ").unwrap_or(&label);
        let when = s.registration_time[p as usize];
        let came = match when > 0 {
            true => format!("added {}", ago(now().saturating_sub(when as u64))),
            false => "added at an unknown time".into(),
        };
        let size = trek_core::format::bytes(s.nar_size[p as usize]);
        out.push(super::inspector::kv(t, label, format!("{came} · {size}")));
    }
    let c = app.compared_for(view);
    out.push(differ(t, c));
    if let Some(c) = c
        && let (Some(b), Some(a)) = (
            c.preview.closure_bytes_before,
            c.preview.closure_bytes_after,
        )
    {
        let words = trek_core::format::resized(b, a);
        out.push(super::inspector::kv(t, "with all they need", words));
    }
    Some(out)
}

/// A path, named short enough for the bottom line: "firefox-146.0",
/// "nix-trek (source)  1a2b…" when another has its name.
pub fn label(s: &trek_core::store::Snapshot, p: u32) -> String {
    let name = trek_core::format::brief(s.display_name(p), 28);
    trek_core::store::twin_label(&name, s.twin_hash(p))
}

/// The row of the path `d` was pressed on: ⇄ where its indent was.
pub fn marked<'a>(t: &Theme, mut line: ratatui::text::Line<'a>) -> ratatui::text::Line<'a> {
    let mark = Span::styled("⇄ ", t.accent());
    match line.spans.first_mut() {
        Some(first) if first.content.starts_with("  ") => {
            let rest = first.content[2..].to_string();
            *first = Span::styled(rest, first.style);
            line.spans.insert(0, mark);
        }
        _ => line.spans.insert(0, mark),
    }
    line
}

/// Beside the generation `d` was pressed on.
pub fn mark_span(t: &Theme) -> Span<'static> {
    Span::styled("⇄ marked  ", t.accent())
}

#[cfg(test)]
mod tests {
    use super::super::app::Tab;
    use super::*;

    #[test]
    fn two_generations_say_when_each_was_made_and_how_many_differ() {
        let l = trek_core::fixture::with_old_generation();
        let mut a = App::new_with(l, Theme::new(false, false));
        a.rebuild_rows();
        a.switch_tab(Tab::Generations);
        a.compare();
        a.move_by(1);
        a.compare();
        assert!(a.comparing().is_some());
        let lines = card(&a).unwrap();
        let s: Vec<String> = lines.iter().map(|l| l.line.to_string()).collect();
        let s = s.join("\n");
        assert!(s.contains("(current)"), "{s}");
        assert!(s.contains("1 made") && s.contains("2 made"), "{s}");
        let n = a.compared_here().unwrap().preview.changes.len() as u64;
        let line = s.lines().find(|l| l.starts_with("differ"));
        let line = line.unwrap_or_default();
        assert!(line.ends_with(&plural(n, "package", "packages")), "{s}");
    }

    /// Two paths that aren't versions of one package: neither is older,
    /// so the card and the change card call them by name, as the engine
    /// does; two versions of one are the older and the newer.
    #[test]
    fn two_different_paths_go_by_their_names() {
        let l = trek_core::fixture::loaded();
        let mut a = App::new_with(l, Theme::new(false, false));
        a.rebuild_rows();
        let d = a.data.clone().unwrap();
        let s = &d.snapshot;
        let id = |n: &str| {
            (0..s.len() as u32)
                .find(|&p| s.display_name(p) == n)
                .unwrap()
        };
        let diff = |o: &str, n: &str| View::Diff(s.full_path(id(o)), s.full_path(id(n)));
        let card_text = |a: &App| {
            let lines = card(a).unwrap();
            let s: Vec<String> = lines.iter().map(|l| l.line.to_string()).collect();
            s.join("\n")
        };
        let view = diff("nixos-system-1", "firefox-145.0");
        a.work_out(&view);
        a.push(view);
        let names = ("nixos-system".to_string(), "firefox".to_string());
        assert_eq!(a.compared_labels(), Some(names));
        let text = card_text(&a);
        assert!(!text.contains("older") && !text.contains("newer"), "{text}");
        assert!(text.lines().any(|l| l.starts_with("firefox ")), "{text}");
        let view = diff("firefox-145.0", "firefox-146.0");
        a.work_out(&view);
        a.push(view);
        let older = ("the older".to_string(), "the newer".to_string());
        assert_eq!(a.compared_labels(), Some(older));
        let text = card_text(&a);
        assert!(text.lines().any(|l| l.starts_with("older ")), "{text}");
    }

    #[test]
    fn two_of_one_name_are_labelled_as_every_page_labels_them() {
        use trek_core::store::{RawPath, Snapshot};
        let raw = |c: char| RawPath {
            came_from: Default::default(),
            name: format!("{}-nix-trek-source", c.to_string().repeat(32)),
            nar_size: 1,
            registration_time: 0,
            deriver: None,
            references: vec![],
        };
        let s = Snapshot::from_raw(vec![raw('a'), raw('b')], &[]);
        let a = s.lookup(&"a".repeat(32)).unwrap();
        assert_eq!(label(&s, a), "nix-trek-source  aaaa…");
    }
}
