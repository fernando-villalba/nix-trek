//! Cleaning up, on screen: the page where you tick what else may go, the
//! question before anything is deleted, and how far it has got. What
//! may go and what runs is decided in `trek_core::cleanup`.

use std::sync::Arc;

use ratatui::Frame;
use ratatui::crossterm::event::{KeyCode, KeyModifiers};
use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Clear, Paragraph};
use trek_core::cleanup::{self, Choice, Failure, Job, Plan, Progress, StepKind};
use trek_core::commands::Shown;
use trek_core::format::{age, bytes, ellipsize, plural};
use trek_core::load::{Loaded, now};
use trek_core::roots::Sudo;
use unicode_width::UnicodeWidthStr;

use super::app::{App, GenRow, Link, Msg, Row, View};
use super::help::wrap;
use super::theme::Theme;
use super::ui::block;

/// The dialog over everything else, from the question to the result.
pub enum Cleaning {
    /// The question; how far down it is scrolled.
    Confirm(Plan, usize),
    Running(Plan, Arc<Job>),
    Over(Plan, Arc<Job>, Result<Progress, Failure>),
}

impl App {
    /// The choice a generation's row stands for.
    pub fn choice(&self, g: &GenRow) -> Option<&Choice> {
        choice(&self.choices, g)
    }

    /// The cleanup as ticked, worked out when first asked for.
    pub fn plan(&mut self) -> Option<&Plan> {
        let d = self.data.as_ref()?;
        if self.plan.is_none() {
            let ticked: Vec<&Choice> = self
                .choices
                .iter()
                .filter(|c| self.ticked.contains(&c.link))
                .collect();
            self.plan = Some(cleanup::plan(d, &self.history, &ticked));
        }
        self.plan.as_ref()
    }

    pub fn planned(&self) -> Option<&Plan> {
        self.plan.as_ref()
    }

    /// ⏎ or space on a generation: tick it, or not any more.
    pub fn tick_selected(&mut self) {
        let Some(Row::Gen(g)) = self.selected_row() else {
            return;
        };
        let Some(c) = self.choice(g).cloned() else {
            return;
        };
        if let Some(k) = c.kept {
            return self.toast(format!("the {} generation can't be deleted", k.why()));
        }
        if !self.ticked.remove(&c.link) {
            self.ticked.insert(c.link);
        }
        self.plan = None;
    }

    fn links(&self, pick: impl Fn(&Choice) -> bool) -> std::collections::BTreeSet<String> {
        let picked = self.choices.iter().filter(|c| pick(c));
        picked.map(|c| c.link.clone()).collect()
    }

    /// `a`: every older generation, or none.
    pub fn tick_all(&mut self) {
        let all = self.links(|c| c.older_than(0));
        self.ticked = if all.is_empty() || all.is_subset(&self.ticked) {
            Default::default()
        } else {
            all
        };
        self.plan = None;
    }

    /// `d`: the ones older than a number of days, fewer days each time.
    pub fn tick_by_date(&mut self) {
        let mut sets = Vec::new();
        for days in [90, 30, 14, 7, 3, 1, 0] {
            let set = self.links(|c| c.older_than(days));
            if !set.is_empty() && sets.last().is_none_or(|(_, s)| *s != set) {
                sets.push((days, set));
            }
        }
        let next = match sets.iter().position(|(_, s)| *s == self.ticked) {
            Some(i) => sets.into_iter().nth(i + 1),
            None => sets.into_iter().next(),
        };
        let days = next.as_ref().map(|(d, _)| *d);
        self.ticked = next.map(|(_, s)| s).unwrap_or_default();
        self.plan = None;
        self.say_ticked(days);
    }

    fn say_ticked(&mut self, days: Option<u64>) {
        let n = plural(self.ticked.len() as u64, "generation", "generations");
        self.toast(match (self.ticked.len(), days) {
            (0, _) => "no generations ticked".into(),
            (_, Some(1)) => format!("ticked {n} over a day old"),
            (_, Some(d)) if d > 0 => format!("ticked {n} over {d} days old"),
            _ => format!("ticked every older generation: {n}"),
        });
    }

    /// `x`: to the cleanup page, with the generation you were on ticked;
    /// there, on to the question.
    pub fn clean_up(&mut self) {
        if self.level().view == View::Cleanup {
            return self.ask_cleanup();
        }
        let on = match self.selected_row() {
            Some(Row::Gen(g)) => Some(*g),
            _ => None,
        };
        self.push(View::Cleanup);
        let Some(g) = on else { return };
        if let Some(at) = self.level().rows.iter().position(|r| *r == Row::Gen(g)) {
            self.move_to(at);
            if !self
                .choice(&g)
                .is_some_and(|c| self.ticked.contains(&c.link))
            {
                self.tick_selected();
            }
        }
    }

    pub fn ask_cleanup(&mut self) {
        if self.data.as_ref().is_none_or(|d| d.roots_error.is_some()) {
            return;
        }
        match self.plan() {
            Some(p) if !p.is_empty() => {
                let p = p.clone();
                self.toast = None;
                self.question_seen = false;
                self.cleaning = Some(Cleaning::Confirm(p, 0));
            }
            _ => self.toast("nothing to clean up: tick a generation to free more".into()),
        }
    }

    /// Runs what was agreed to. sudo, if it takes that, has already asked.
    pub fn start_cleanup(&mut self) {
        let Some(Cleaning::Confirm(plan, _)) = self.cleaning.take() else {
            return;
        };
        let job = Arc::new(Job::default());
        self.cleaning = Some(Cleaning::Running(plan.clone(), job.clone()));
        // A picture of it, not the thing itself.
        if self.pretend {
            return;
        }
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let r = job.run(&plan, Sudo::NoPrompt);
            let _ = tx.send(Msg::Cleaned(Box::new(r)));
        });
    }

    pub fn cleaned(&mut self, r: Result<Progress, Failure>) {
        if let Some(Cleaning::Running(plan, job)) = self.cleaning.take() {
            self.cleaning = Some(Cleaning::Over(plan, job, r));
        }
        if self.leaving {
            self.quit = true;
        } else if !self.pretend {
            self.reload();
        }
    }

    /// The commands need a password, and the question has been answered.
    pub fn sudo_commands(&self) -> Vec<String> {
        match &self.cleaning {
            Some(Cleaning::Confirm(p, _)) => {
                let steps = p.steps.iter().filter(|s| s.sudo);
                steps.map(|s| s.command()).collect()
            }
            _ => vec![],
        }
    }

    fn scroll_question(&mut self, to: usize) {
        if let Some(Cleaning::Confirm(_, at)) = &mut self.cleaning {
            *at = to;
        }
    }

    pub fn cleaning_key(&mut self, code: KeyCode, mods: KeyModifiers) {
        let quit = code == KeyCode::Char('c') && mods.contains(KeyModifiers::CONTROL);
        match &self.cleaning {
            Some(Cleaning::Running(plan, job)) => {
                if self.pretend {
                    let p = part_way(plan, 1.0);
                    self.cleaned(Ok(p));
                } else if quit || code == KeyCode::Esc {
                    // Not before it has stopped: it could be writing the
                    // boot menu.
                    job.stop();
                    self.leaving |= quit;
                }
            }
            _ if quit => self.quit = true,
            Some(Cleaning::Confirm(plan, at)) => match code {
                KeyCode::Down | KeyCode::Char('j') => {
                    let at = at + 1;
                    self.scroll_question(at);
                }
                KeyCode::Up | KeyCode::Char('k') => {
                    let at = at.saturating_sub(1);
                    self.scroll_question(at);
                }
                // Not ⏎: that opened this, and pressing it twice is easy.
                KeyCode::Char('y') if self.question_seen => {
                    if plan.sudo() && !self.pretend {
                        self.want_sudo_cleanup = true;
                    } else {
                        self.start_cleanup();
                    }
                }
                KeyCode::Char('c') => {
                    let all: Vec<String> = plan.steps.iter().map(|s| s.command()).collect();
                    let via = super::clipboard::copy(&all.join("\n"));
                    self.toast(format!("copied the commands ({via})"));
                }
                KeyCode::Esc | KeyCode::Char('n' | 'q') => self.cleaning = None,
                _ => {}
            },
            _ => {
                if matches!(
                    code,
                    KeyCode::Esc | KeyCode::Enter | KeyCode::Char('q' | ' ')
                ) {
                    self.cleaning = None;
                }
            }
        }
    }

    /// The paths a cleanup has deleted so far, by id: the map leaves them
    /// out. None once the store has been read again.
    pub fn gone(&self) -> Option<Vec<bool>> {
        let d = self.data.as_ref()?;
        let mut v = vec![false; d.snapshot.len()];
        match &self.cleaning {
            Some(Cleaning::Running(p, _)) if self.pretend => {
                let some = p.paths.iter().enumerate().filter(|(i, _)| i % 5 > 2);
                some.for_each(|(_, &p)| v[p as usize] = true);
            }
            Some(Cleaning::Running(_, job) | Cleaning::Over(_, job, _)) => {
                for name in &job.progress().gone {
                    if let Some(p) = d.snapshot.lookup(name) {
                        v[p as usize] = true;
                    }
                }
            }
            _ => return None,
        }
        Some(v)
    }

    pub fn is_cleaning(&self) -> bool {
        matches!(self.cleaning, Some(Cleaning::Running(..)))
    }
}

pub fn choice<'a>(choices: &'a [Choice], g: &GenRow) -> Option<&'a Choice> {
    choices
        .iter()
        .find(|c| (c.profile, c.index) == (g.profile, g.index))
}

/// The page's rows: what goes by itself, every profile with something that
/// could, and the button, which the page keeps in view.
pub fn rows(d: &Loaded, history: &[trek_core::history::Profile], choices: &[Choice]) -> Vec<Row> {
    if d.roots_error.is_some() {
        return vec![Row::Note(
            "can't clean up: nix-trek couldn't read what Nix is keeping".into(),
        )];
    }
    // Read downwards: what goes, what else could, and the button.
    let mut rows = vec![Row::Bucket(super::app::Bucket::Garbage)];
    if choices.iter().any(|c| c.may_go()) {
        rows.push(Row::Note(String::new()));
        rows.push(Row::Note(
            "tick any old generations you can do without".into(),
        ));
    }
    for (profile, p) in history.iter().enumerate() {
        let here = || choices.iter().filter(move |c| c.profile == profile);
        if !here().any(|c| c.may_go()) {
            continue;
        }
        rows.push(Row::Note(String::new()));
        rows.push(Row::Section(p.name.clone()));
        rows.extend(here().map(|c| {
            Row::Gen(GenRow {
                profile,
                index: c.index,
                holder: p.generations[c.index].holder,
            })
        }));
    }
    rows.push(Row::Link(Link::CleanNow));
    rows
}

/// "free 3.2 GiB"
pub fn offer(p: &Plan) -> String {
    match (p.is_empty(), p.bytes) {
        (true, _) => "nothing to clean up".into(),
        (_, 0) => format!(
            "delete {}",
            plural(p.generations as u64, "generation", "generations")
        ),
        (_, b) => format!("free {}", bytes(b)),
    }
}

/// How long ago, or nothing when it isn't known.
pub fn made(created: Option<u64>) -> String {
    match created.map(|c| age(now().saturating_sub(c))) {
        Some(a) if a == "just now" => a,
        Some(a) => format!("{a} ago"),
        None => String::new(),
    }
}

/// The details of the button: what pressing it would do.
pub fn card(t: &Theme, p: &Plan, w: usize) -> Vec<Line<'static>> {
    let mut out = vec![Line::from(Span::styled("clean up", t.heading()))];
    let mut say = |s: &str| {
        out.push(Line::from(""));
        out.extend(
            wrap(s, w)
                .into_iter()
                .map(|l| Line::from(Span::styled(l, t.muted()))),
        );
    };
    if p.is_empty() {
        say("Everything in the store is needed by something, so there's nothing to delete.");
        say("Older generations keep things too. Tick some, and what only they need can go.");
        return out;
    }
    say(&format!(
        "Deletes {} that nothing you keep needs. What you have installed stays as it is, and \
         Nix can download or build the rest again if you ever want it.",
        plural(p.paths.len() as u64, "path", "paths")
    ));
    if p.generations == 0 {
        say("To free more, tick some older generations. You see every command before it runs.");
        return out;
    }
    out.push(Line::from(""));
    for (i, s) in p.steps.iter().enumerate() {
        out.extend(step_lines(t, &format!("{} ", i + 1), t.accent(), s, w));
    }
    out
}

/// "1 delete generations 3, 4 of the system    sudo". Never cut short:
/// it's what is about to be deleted.
fn step_lines(
    t: &Theme,
    mark: &str,
    style: Style,
    s: &cleanup::Step,
    w: usize,
) -> Vec<Line<'static>> {
    let tag = if s.sudo { "sudo" } else { "" };
    let room = w.saturating_sub(mark.width() + tag.width() + 2);
    let mut out = Vec::new();
    for (i, what) in wrap(&s.what, room).into_iter().enumerate() {
        let (mark, tag) = match i {
            0 => (mark.to_string(), tag),
            _ => (" ".repeat(mark.width()), ""),
        };
        let gap = w.saturating_sub(mark.width() + what.width() + tag.width());
        out.push(Line::from(vec![
            Span::styled(mark, style),
            Span::raw(what),
            Span::raw(" ".repeat(gap)),
            Span::styled(tag, t.warn()),
        ]));
    }
    out
}

/// Every step's command, for the `c` menu.
pub fn shown(p: &Plan) -> impl Iterator<Item = (&'static str, Shown)> + '_ {
    p.steps.iter().map(|s| {
        let label = match s.kind {
            StepKind::DeleteGenerations => "delete",
            StepKind::BootMenu => "menu",
            StepKind::Collect => "clean up",
        };
        (label, trek_core::commands::cleanup(s))
    })
}

// --- the dialog ---------------------------------------------------------------------

pub fn draw(f: &mut Frame, app: &mut App, area: Rect) {
    let t = &app.theme;
    // The question is in the middle. Once it's answered, out of the way of
    // the map, where things disappear.
    let pane = {
        let body = Rect {
            y: area.y + 1,
            height: area.height.saturating_sub(2),
            ..area
        };
        let p = super::ui::panes(body, app.inspector);
        p.about.filter(|_| p.map.is_some()).unwrap_or(p.list)
    };
    let asking = matches!(app.cleaning, Some(Cleaning::Confirm(..)));
    let w = if asking {
        88.min(area.width.saturating_sub(4))
    } else {
        pane.width
    };
    let inner = w.saturating_sub(4) as usize;
    let room = if asking { area.height } else { pane.height }.saturating_sub(4) as usize;
    let (title, mut lines, mut keys): (_, _, &[(&str, &str)]) = match &app.cleaning {
        None => return,
        Some(Cleaning::Confirm(p, _)) => (
            "clean up?",
            confirm(t, p, inner),
            &[
                ("y", "yes, clean up"),
                ("c", "copy the commands"),
                ("esc", "no"),
            ],
        ),
        Some(Cleaning::Running(p, job)) => {
            let now = if app.pretend {
                part_way(p, 0.4)
            } else {
                job.progress()
            };
            let keys: &[_] = if job.stopping() {
                &[("", "stopping…")]
            } else {
                &[("esc", "stop")]
            };
            (
                "cleaning up",
                running(t, p, &now, app.spinner, inner, room),
                keys,
            )
        }
        Some(Cleaning::Over(p, _, r)) => {
            let left = app.data.as_ref().filter(|_| !app.loading);
            let left = left.map(|d| d.analysis.total_bytes);
            ("clean up", over(t, p, r, left, inner), &[("⏎", "done")])
        }
    };
    // All of the question, before it can be answered.
    let mut seen = true;
    let mut scrolled = None;
    if let Some(Cleaning::Confirm(_, at)) = &app.cleaning
        && lines.len() > room
    {
        let last = lines.len() - room;
        let at = (*at).min(last);
        seen = at == last || app.question_seen;
        if !seen {
            keys = &[("↓", "read the rest"), ("esc", "no")];
        }
        lines = lines.into_iter().skip(at).take(room).collect();
        scrolled = Some(at);
    }
    let mut foot = vec![Span::raw(" ")];
    for (k, v) in keys {
        foot.push(Span::styled(k.to_string(), t.accent()));
        foot.push(Span::styled(format!(" {v}  "), t.muted()));
    }
    // What went wrong can take more than the pane has.
    let h = lines.len() as u16 + 4;
    let at = if !asking && h <= pane.height {
        pane
    } else {
        let h = h.min(area.height);
        Rect {
            x: if asking {
                area.x + (area.width - w) / 2
            } else {
                pane.x
            },
            y: area.y + (area.height - h) / 2,
            width: w,
            height: h,
        }
    };
    f.render_widget(Clear, at);
    let b = block(
        t,
        Line::from(Span::styled(format!(" {title} "), t.accent())),
    )
    .border_style(t.accent())
    .padding(ratatui::widgets::Padding::symmetric(1, 1))
    .title_bottom(Line::from(foot));
    f.render_widget(Paragraph::new(lines).block(b), at);
    if asking {
        app.question_seen |= seen;
        if let (Some(to), Some(Cleaning::Confirm(_, at))) = (scrolled, &mut app.cleaning) {
            *at = to;
        }
    }
}

fn text(s: &str, style: Style, w: usize) -> Vec<Line<'static>> {
    let lines = wrap(s, w).into_iter();
    lines.map(|l| Line::from(Span::styled(l, style))).collect()
}

fn confirm(t: &Theme, p: &Plan, w: usize) -> Vec<Line<'static>> {
    let frees = match p.bytes {
        0 => "Frees no space by itself".to_string(),
        b => format!("Frees {}", bytes(b)),
    };
    let what = match (p.generations, p.paths.len()) {
        (0, n) => plural(n as u64, "path", "paths"),
        (g, n) => format!(
            "{} and {}",
            plural(g as u64, "generation", "generations"),
            plural(n as u64, "path", "paths")
        ),
    };
    let mut out = vec![Line::from(vec![
        Span::styled(frees, t.heading()),
        Span::styled(format!("   {what}"), t.muted()),
    ])];
    if p.generations > 0 {
        let s = match p.generations {
            1 => "You can't go back to that generation afterwards.",
            _ => "You can't go back to those generations afterwards.",
        };
        out.extend(text(s, t.warn(), w));
    }
    for (i, s) in p.steps.iter().enumerate() {
        out.push(Line::from(""));
        out.extend(step_lines(t, &format!("{}  ", i + 1), t.accent(), s, w));
        let command = format!("$ {}", s.command());
        for mut l in text(&command, t.muted(), w.saturating_sub(4)) {
            l.spans.insert(0, Span::raw("   "));
            out.push(l);
        }
    }
    out.push(Line::from(""));
    out.extend(text(
        "What you have installed isn't touched. The rest can be downloaded or built again.",
        t.muted(),
        w,
    ));
    out
}

/// What a run looks like `k` of the way through, for pictures of it.
fn part_way(p: &Plan, k: f64) -> Progress {
    Progress {
        step: if k < 1.0 {
            p.steps.len() - 1
        } else {
            p.steps.len()
        },
        bytes: (p.bytes as f64 * k) as u64,
        paths: (p.paths.len() as f64 * k) as usize,
        gone: vec![],
    }
}

const SPINNER: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];

fn running(
    t: &Theme,
    p: &Plan,
    now: &Progress,
    tick: usize,
    w: usize,
    room: usize,
) -> Vec<Line<'static>> {
    let k = if p.bytes > 0 {
        now.bytes as f64 / p.bytes as f64
    } else {
        now.paths as f64 / p.paths.len().max(1) as f64
    };
    let k = k.clamp(0.0, 1.0);
    let collecting = p
        .steps
        .get(now.step)
        .is_none_or(|s| s.kind == StepKind::Collect);
    let pct = format!("{:.0}%", k * 100.0);
    let freed = format!("{} of {} freed", bytes(now.bytes), bytes(p.bytes));
    let gap = w.saturating_sub(freed.width() + pct.width());
    let full = (w as f64 * k).round() as usize;
    let count = format!(
        "{} of {}",
        now.paths,
        plural(p.paths.len() as u64, "path", "paths")
    );
    let mut out = vec![
        Line::from(vec![
            Span::styled(freed, t.heading()),
            Span::raw(" ".repeat(gap)),
            Span::styled(pct, t.heading()),
        ]),
        Line::from(vec![
            Span::styled("━".repeat(full), t.accent()),
            Span::styled("─".repeat(w - full), t.border()),
        ]),
        Line::from(Span::styled(count, t.muted())),
    ];
    if p.steps.len() > 1 {
        out.push(Line::from(""));
        for (i, s) in p.steps.iter().enumerate() {
            let spin = format!("{} ", SPINNER[tick % SPINNER.len()]);
            let (mark, style) = match i.cmp(&now.step) {
                std::cmp::Ordering::Less => ("✓ ", t.live()),
                std::cmp::Ordering::Equal => (spin.as_str(), t.accent()),
                std::cmp::Ordering::Greater => ("· ", t.muted()),
            };
            out.extend(step_lines(t, mark, style, s, w));
        }
    }
    // What's going, the latest first, in what room is left.
    let rest = room.saturating_sub(out.len() + 1);
    if collecting && rest > 0 {
        out.push(Line::from(""));
        if now.gone.is_empty() {
            let s = "asking Nix what's still needed…";
            out.push(Line::from(Span::styled(s, t.muted())));
        }
        for (i, base) in now.gone.iter().rev().take(rest).enumerate() {
            let name = base.get(33..).unwrap_or(base);
            let style = if i == 0 { Style::new() } else { t.muted() };
            out.push(Line::from(vec![
                Span::styled("− ", t.garbage()),
                Span::styled(ellipsize(name, w.saturating_sub(2)), style),
            ]));
        }
    }
    out
}

fn over(
    t: &Theme,
    p: &Plan,
    r: &Result<Progress, Failure>,
    store: Option<u64>,
    w: usize,
) -> Vec<Line<'static>> {
    let f = match r {
        Ok(done) => {
            let mut what = plural(done.paths as u64, "path", "paths");
            if p.generations > 0 {
                let g = plural(p.generations as u64, "generation", "generations");
                what = format!("{g} and {what}");
            }
            let now = match store {
                Some(b) => format!("Your Nix store is {} now.", bytes(b)),
                None => "Measuring your Nix store…".into(),
            };
            return vec![
                Line::from(vec![
                    Span::styled("✓ ", t.live()),
                    Span::styled(format!("{} freed", bytes(done.bytes)), t.heading()),
                ]),
                Line::from(""),
                Line::from(format!("{what} deleted.")),
                Line::from(now),
            ];
        }
        Err(f) => f,
    };
    let step = &p.steps[f.step.min(p.steps.len() - 1)];
    let mut out = Vec::new();
    if f.stopped {
        out.push(Line::from(Span::styled("Stopped.", t.heading())));
        out.push(Line::from(""));
        out.extend(text(
            "What was already deleted is gone; the rest is still here. Clean up again whenever you like: it picks up where this left off.",
            t.muted(),
            w,
        ));
        return out;
    }
    out.push(Line::from(Span::styled(
        format!("▲ It couldn't {}.", step.what),
        t.warn(),
    )));
    out.push(Line::from(""));
    for l in f.message.lines() {
        out.extend(text(l, t.muted(), w));
    }
    out.push(Line::from(""));
    let done: Vec<&str> = p.steps[..f.step].iter().map(|s| s.what.as_str()).collect();
    if !done.is_empty() {
        let s = format!("Done before that: {}.", done.join("; "));
        out.extend(text(&s, Style::new(), w));
    }
    if step.kind == StepKind::BootMenu {
        out.extend(text(
            "So nothing was deleted from the store, and every entry in the menu still works. The next cleanup tries this first. The command, to try it yourself:",
            Style::new(),
            w,
        ));
        out.extend(text(&format!("$ {}", step.command()), t.accent(), w));
    } else if step.kind != StepKind::Collect {
        out.extend(text("Nothing was deleted from the store.", Style::new(), w));
    }
    out
}
