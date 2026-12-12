//! Two generations side by side: what differs is `trek_core::compare`'s job.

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
    /// The reading it is about, the profile and the generations.
    key: (u64, String, u32, u32),
    pub preview: Preview,
}

impl Compared {
    /// Whether this is what a page compares.
    fn is_about(&self, view: &View) -> bool {
        let (_, path, old, new) = &self.key;
        matches!(view, View::Compare(p, o, n) if (path, old, new) == (p, o, n))
    }

    /// The same, in reading `seq`.
    fn is_for(&self, seq: u64, view: &View) -> bool {
        self.key.0 == seq && self.is_about(view)
    }
}

impl App {
    /// `space` on a generation: the one to compare others with.
    pub fn mark(&mut self) {
        let Some(link) = self.selected_link() else {
            return;
        };
        self.marked = match self.marked.take() {
            Some(m) if m == link => None,
            _ => Some(link),
        };
    }

    fn selected_link(&self) -> Option<String> {
        let (_, g) = self.selected_generation()?;
        Some(self.data.as_ref()?.roots.get(g.root)?.link.clone())
    }

    pub fn is_marked(&self, g: &Generation) -> bool {
        let root = self.data.as_ref().and_then(|d| d.roots.get(g.root));
        root.is_some_and(|r| Some(&r.link) == self.marked.as_ref())
    }

    /// Which generation the selected one would be compared with: the marked
    /// one, else the one in use, else the one before, else (the oldest) the
    /// one after.
    pub fn compare_with(&self) -> Option<&Generation> {
        let Some(Row::Gen(row)) = self.selected_row() else {
            return None;
        };
        let p = self.history.get(row.profile)?;
        let this = p.generations.get(row.index)?;
        let other = |g: &&Generation| g.number != this.number;
        let marked = p.generations.iter().find(|g| self.is_marked(g));
        let newer = || p.generations.get(row.index.checked_sub(1)?);
        marked
            .filter(other)
            .or(p.current().filter(other))
            .or(p.generations.get(row.index + 1))
            .or_else(newer)
    }

    /// `d`: how the selected generation differs from another.
    pub fn compare(&mut self) {
        let (Some((_, this)), Some(Row::Gen(row))) =
            (self.selected_generation(), self.selected_row())
        else {
            self.toast("select a generation to compare it with another (3: generations)".into());
            return;
        };
        let Some(with) = self.compare_with() else {
            self.toast("there is no other generation to compare it with".into());
            return;
        };
        let (a, b) = (this.number, with.number);
        let profile = self.history[row.profile].path.clone();
        self.marked = None;
        let view = View::Compare(profile, a.min(b), a.max(b));
        self.work_out(&view);
        self.push(view);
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
        let (View::Compare(path, old, new), Some(d)) = (view, self.data.clone()) else {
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
        let key = (seq, path.clone(), *old, *new);
        if let Some(preview) = self.pair(view).map(|p| p.compare(&d)) {
            self.compared.push(Compared { key, preview });
        }
    }

    /// What a page compares, if it's worked out.
    pub(super) fn compared_for(&self, view: &View) -> Option<&Compared> {
        let seq = self.data_seq;
        self.compared.iter().find(|c| c.is_for(seq, view))
    }

    /// The generations on screen, when they are being compared.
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
        Some(c) => super::update::changes(&c.preview, facts.places, true),
        None => vec![Row::Note("one of these generations is gone".into())],
    }
}

/// What the two are, when nothing is selected.
pub fn card(app: &App) -> Option<Vec<CardLine<'static>>> {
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
        let made = g.created.map(|c| ago(now().saturating_sub(c)));
        let mut v = made.unwrap_or_default();
        if g.current {
            v.push_str(" (current)");
        }
        let label = format!("{} made", g.number);
        out.push(super::inspector::kv(t, &label, v));
    }
    let c = app.compared_for(&app.level().view);
    let n = c.map_or(0, |c| c.preview.changes.len());
    let n = plural(n as u64, "package", "packages");
    out.push(super::inspector::kv(t, "differ", n));
    Some(out)
}

/// "⇄ " before a marked generation's changes.
pub fn mark_span(t: &Theme) -> Span<'static> {
    Span::styled("⇄ marked  ", t.accent())
}
