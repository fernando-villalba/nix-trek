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
    fn selected_link(&self) -> Option<String> {
        let (_, g) = self.selected_generation()?;
        Some(self.data.as_ref()?.roots.get(g.root)?.link.clone())
    }

    /// The generation `d` was pressed on, while the other is picked.
    pub fn is_picked(&self, g: &Generation) -> bool {
        let root = self.data.as_ref().and_then(|d| d.roots.get(g.root));
        root.is_some_and(|r| Some(&r.link) == self.picking.as_ref())
    }

    /// What it would be compared with unless you pick another: the one in
    /// use, else the one before, else (the oldest) the one after.
    pub fn compare_with(&self) -> Option<&Generation> {
        let Some(Row::Gen(row)) = self.selected_row() else {
            return None;
        };
        let p = self.history.get(row.profile)?;
        let this = p.generations.get(row.index)?;
        let other = |g: &&Generation| g.number != this.number;
        let newer = || p.generations.get(row.index.checked_sub(1)?);
        p.current()
            .filter(other)
            .or(p.generations.get(row.index + 1))
            .or_else(newer)
    }

    /// `d`: which generation to compare the selected one with. The cursor
    /// goes to the likeliest, and ⏎ takes the one it's on.
    pub fn compare(&mut self) {
        let Some(Row::Gen(row)) = self.selected_row().cloned() else {
            self.toast("select a generation to compare it with another (3: generations)".into());
            return;
        };
        let Some(with) = self.compare_with().map(|g| g.number) else {
            self.toast("there is no other generation to compare it with".into());
            return;
        };
        self.picking = self.selected_link();
        let is = |r: &Row| match r {
            Row::Gen(g) if g.profile == row.profile => {
                self.history[g.profile].generations[g.index].number == with
            }
            _ => false,
        };
        if let Some(at) = self.level().rows.iter().position(is) {
            self.move_to(at);
        }
    }

    /// The generation `d` was pressed on.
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

    /// ⏎ while picking: compare the two.
    pub fn compare_picked(&mut self) {
        let (Some((profile, first)), Some(Row::Gen(row))) = (self.picked(), self.selected_row())
        else {
            return;
        };
        let p = &self.history[row.profile];
        let other = &p.generations[row.index];
        if row.profile != profile {
            let s = format!("pick one of {}'s", self.history[profile].name);
            return self.toast(s);
        }
        if other.number == first.number {
            return self.toast("pick another one to compare it with".into());
        }
        let (a, b) = (first.number, other.number);
        let path = p.path.clone();
        self.picking = None;
        let view = View::Compare(path, a.min(b), a.max(b));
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
        Some(c) => {
            super::update::changes_and(&c.preview, facts.places, true, (&[], 0, &[]), facts.folds)
        }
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

/// Beside the generation `d` was pressed on.
pub fn mark_span(t: &Theme) -> Span<'static> {
    Span::styled("⇄ comparing  ", t.accent())
}
