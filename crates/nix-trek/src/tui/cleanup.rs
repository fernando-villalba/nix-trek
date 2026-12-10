//! Cleaning up, on screen: the page where you tick what else may go, the
//! question before anything is deleted, and the panda who eats it. What
//! may go and what runs is decided in `trek_core::cleanup`.

use std::sync::Arc;

use ratatui::Frame;
use ratatui::crossterm::event::{KeyCode, KeyModifiers};
use ratatui::layout::Rect;
use ratatui::style::{Color, Style};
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
    Confirm(Plan),
    Running(Plan, Arc<Job>),
    Over(Plan, Result<Progress, Failure>),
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
            let what = format!("generation {} stays ({})", c.number, k.why());
            return self.toast(what);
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
        self.say_ticked(None);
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
                self.cleaning = Some(Cleaning::Confirm(p));
            }
            _ => self.toast("nothing to clean up: tick a generation to free more".into()),
        }
    }

    /// Runs what was agreed to. sudo, if it takes that, has already asked.
    pub fn start_cleanup(&mut self) {
        let Some(Cleaning::Confirm(plan)) = self.cleaning.take() else {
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
        if let Some(Cleaning::Running(plan, _)) = self.cleaning.take() {
            self.cleaning = Some(Cleaning::Over(plan, r));
        }
        if !self.pretend {
            self.reload();
        }
    }

    /// The commands need a password, and the question has been answered.
    pub fn sudo_commands(&self) -> Vec<String> {
        match &self.cleaning {
            Some(Cleaning::Confirm(p)) => {
                let steps = p.steps.iter().filter(|s| s.sudo);
                steps.map(|s| s.command()).collect()
            }
            _ => vec![],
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
                    job.stop();
                    self.quit |= quit;
                }
            }
            _ if quit => self.quit = true,
            Some(Cleaning::Confirm(plan)) => match code {
                // Not ⏎: that opened this, and pressing it twice is easy.
                KeyCode::Char('y') => {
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

    pub fn is_cleaning(&self) -> bool {
        matches!(self.cleaning, Some(Cleaning::Running(..)))
    }
}

pub fn choice<'a>(choices: &'a [Choice], g: &GenRow) -> Option<&'a Choice> {
    choices
        .iter()
        .find(|c| (c.profile, c.index) == (g.profile, g.index))
}

/// The page's rows: what goes by itself, then every profile with something
/// that could.
pub fn rows(d: &Loaded, history: &[trek_core::history::Profile], choices: &[Choice]) -> Vec<Row> {
    if d.roots_error.is_some() {
        return vec![Row::Note(
            "can't clean up: nix-trek couldn't read what Nix is keeping".into(),
        )];
    }
    let mut rows = vec![
        Row::Link(Link::CleanNow),
        Row::Bucket(super::app::Bucket::Dead),
    ];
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
        say("To free more, tick older generations below. You see every command before it runs.");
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

pub fn draw(f: &mut Frame, app: &App, area: Rect) {
    let t = &app.theme;
    let w = 88.min(area.width.saturating_sub(4));
    let inner = w.saturating_sub(4) as usize;
    let room = area.height.saturating_sub(4) as usize;
    let (title, lines, keys): (_, _, &[(&str, &str)]) = match &app.cleaning {
        None => return,
        Some(Cleaning::Confirm(p)) => (
            "clean up?",
            confirm(t, p, inner, room),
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
        Some(Cleaning::Over(p, r)) => {
            let left = app.data.as_ref().filter(|_| !app.loading);
            let left = left.map(|d| d.analysis.total_bytes);
            (
                "clean up",
                over(t, p, r, left, inner, room),
                &[("⏎", "done")],
            )
        }
    };
    let mut foot = vec![Span::raw(" ")];
    for (k, v) in keys {
        foot.push(Span::styled(k.to_string(), t.accent()));
        foot.push(Span::styled(format!(" {v}  "), t.muted()));
    }
    let h = (lines.len() as u16 + 4).min(area.height);
    let at = Rect {
        x: area.x + (area.width - w) / 2,
        y: area.y + (area.height - h) / 2,
        width: w,
        height: h,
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
}

fn text(s: &str, style: Style, w: usize) -> Vec<Line<'static>> {
    let lines = wrap(s, w).into_iter();
    lines.map(|l| Line::from(Span::styled(l, style))).collect()
}

fn confirm(t: &Theme, p: &Plan, w: usize, room: usize) -> Vec<Line<'static>> {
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
    out.push(Line::from(""));
    let mut said = Vec::new();
    if p.generations > 0 {
        let them = if p.generations == 1 {
            "that generation"
        } else {
            "those generations"
        };
        let mut l = text(
            &format!("You can't go back to {them} afterwards."),
            t.warn(),
            w,
        );
        said.append(&mut l);
    }
    said.extend(text(
        "What you have installed isn't touched. The rest can be downloaded or built again.",
        t.muted(),
        w,
    ));
    // The commands too, if they all fit.
    let commands: Vec<Vec<Line>> = p
        .steps
        .iter()
        .map(|s| {
            text(
                &format!("$ {}", s.command()),
                t.muted(),
                w.saturating_sub(4),
            )
        })
        .collect();
    let n: usize = commands.iter().map(|c| c.len()).sum();
    let full = out.len() + p.steps.len() * 2 + n + 1 + said.len() <= room;
    let roomy = out.len() + p.steps.len() * 2 + n + said.len() <= room;
    for (i, (s, c)) in p.steps.iter().zip(commands).enumerate() {
        out.extend(step_lines(t, &format!("{}  ", i + 1), t.accent(), s, w));
        if full {
            for mut l in c {
                l.spans.insert(0, Span::raw("   "));
                out.push(l);
            }
        }
        if roomy {
            out.push(Line::from(""));
        }
    }
    if !roomy {
        out.push(Line::from(""));
    }
    out.extend(said);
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
        last: "rustc-1.89.0".into(),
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
    let head = vec![
        Span::styled(format!("{} ", bytes(now.bytes)), t.heading()),
        Span::styled(
            format!("of {} freed   {:.0}%", bytes(p.bytes), k * 100.0),
            t.muted(),
        ),
    ];
    let count = format!(
        "{} of {}",
        now.paths,
        plural(p.paths.len() as u64, "path", "paths")
    );
    let last = match (collecting, now.last.is_empty()) {
        (false, _) => String::new(),
        (true, true) => "asking Nix what's still needed…".into(),
        (true, false) => now.last.clone(),
    };
    let eating = collecting && tick / 3 % 2 == 1;
    let mut out = with_panda(
        t,
        Some((1.0 - k, eating)),
        [head, vec![Span::styled(count, t.muted())]],
        &last,
        w,
        room,
        p.steps.len(),
    );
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
    out
}

fn over(
    t: &Theme,
    p: &Plan,
    r: &Result<Progress, Failure>,
    store: Option<u64>,
    w: usize,
    room: usize,
) -> Vec<Line<'static>> {
    let f = match r {
        Ok(done) => {
            let head = Span::styled(format!("{} freed", bytes(done.bytes)), t.heading());
            let mut what = plural(done.paths as u64, "path", "paths");
            if p.generations > 0 {
                let g = plural(p.generations as u64, "generation", "generations");
                what = format!("{g} and {what}");
            }
            let now = match store {
                Some(b) => format!("Your Nix store is {} now.", bytes(b)),
                None => "Measuring your Nix store…".into(),
            };
            return with_panda(
                t,
                None,
                [
                    vec![head],
                    vec![Span::styled(format!("{what} deleted"), t.muted())],
                ],
                &now,
                w,
                room,
                0,
            );
        }
        Err(f) => f,
    };
    let step = &p.steps[f.step.min(p.steps.len() - 1)];
    let mut out = Vec::new();
    if f.stopped {
        out.push(Line::from(Span::styled("Stopped.", t.heading())));
        out.push(Line::from(""));
        out.extend(text(
            "What was already deleted is gone; the rest is still here. You can clean up again whenever you like.",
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
            "So nothing was deleted from the store, and every entry in the menu still works. When you have sorted it out, refresh the menu yourself before cleaning up again:",
            Style::new(),
            w,
        ));
        out.extend(text(&format!("$ {}", step.command()), t.accent(), w));
    } else if step.kind != StepKind::Collect {
        out.extend(text("Nothing was deleted from the store.", Style::new(), w));
    }
    out
}

// --- the panda ------------------------------------------------------------------------

/// Two pixels to a cell, one above the other. W is white fur, K dark fur,
/// e an eye, n the nose, m the mouth.
const PANDA: [&str; 18] = [
    "...KK..........KK...",
    "..KKKK........KKKK..",
    "..KKKKWWWWWWWWKKKK..",
    "...KKWWWWWWWWWWKK...",
    "....WWWWWWWWWWWW....",
    "...WWKKKWWWWKKKWW...",
    "...WKKeKWWWWKeKKW...",
    "...WKKKKWWWWKKKKW...",
    "...WKKKWWnnWWKKKW...",
    "...WWWWWWnnWWWWWW...",
    "....WWWWWWWWWWWW....",
    ".....WWWWmmWWWW.....",
    "......WWWWWWWW......",
    "...KKKKKKKKKKKKKK...",
    "..KKKKWWWWWWWWKKKK..",
    "..KKKWWWWWWWWWWKKK..",
    "..KKKKWWWWWWWWKKKK..",
    "...KKKKK....KKKKK...",
];
const PANDA_W: usize = 20;
/// Where the bamboo goes in.
const MOUTH: (usize, usize) = (11, 11);

/// The panda on the left, what there is to say on the right. `bamboo`: how
/// much is left to eat (1 is all of it), and whether the mouth is open.
fn with_panda(
    t: &Theme,
    bamboo: Option<(f64, bool)>,
    say: [Vec<Span<'static>>; 2],
    last: &str,
    w: usize,
    room: usize,
    more: usize,
) -> Vec<Line<'static>> {
    let h = PANDA.len() / 2;
    let gap = 2;
    let side = w.saturating_sub(PANDA_W + gap);
    let left = bamboo.map_or(0.0, |(l, _)| l);
    let [head, count] = say;
    if !t.color || room < h + more + 1 || side < 24 {
        // No room, or no colours, for a proper one.
        let face = match bamboo {
            Some((_, true)) => "(•o•) ",
            Some(_) => "(•ᴥ•) ",
            None => "(^ᴥ^) ",
        };
        let mut first = vec![Span::styled(face, t.heading())];
        first.extend(head);
        let mut out = vec![Line::from(first)];
        if bamboo.is_some() {
            let n = (w as f64 * (1.0 - left)).round() as usize;
            out.push(Line::from(vec![
                Span::styled("━".repeat(n), t.live()),
                Span::styled("─".repeat(w - n.min(w)), t.border()),
            ]));
        }
        let mut line = count;
        line.push(Span::styled(
            format!("   {}", ellipsize(last, w.saturating_sub(30))),
            t.muted(),
        ));
        out.push(Line::from(line));
        return out;
    }
    let true_color = matches!(t.text, Color::Rgb(..));
    let c = |r, g, b, i| {
        if true_color {
            Color::Rgb(r, g, b)
        } else {
            Color::Indexed(i)
        }
    };
    let fur = c(238, 238, 242, 255);
    let dark = c(74, 78, 98, 239);
    let ink = c(28, 30, 38, 234);
    let pixel = |x: usize, y: usize| -> Option<Color> {
        match PANDA[y].as_bytes()[x] {
            b'W' => Some(fur),
            b'K' => Some(dark),
            // Asleep, or just very pleased.
            b'e' if bamboo.is_none() => Some(dark),
            b'e' => Some(fur),
            b'n' => Some(ink),
            b'm' => Some(match bamboo {
                Some((_, true)) => ink,
                _ => c(200, 150, 160, 174),
            }),
            _ => None,
        }
    };
    // From the mouth to the edge.
    let stalk = w.saturating_sub(MOUTH.0);
    let uneaten = match bamboo {
        Some((l, _)) if l > 0.0 => ((stalk as f64 * l).round() as usize).max(1),
        _ => 0,
    };
    let stem = |x: usize| -> Option<Color> {
        let i = x.checked_sub(MOUTH.0)?;
        (i < uneaten).then(|| match i % 8 {
            7 => c(190, 225, 140, 150),
            _ => c(120, 185, 95, 107),
        })
    };
    let mut out = Vec::new();
    let mut say: Vec<Option<Vec<Span>>> = vec![None; h];
    say[1] = Some(head);
    say[2] = Some(count);
    say[7] = Some(vec![Span::styled(ellipsize(last, side), t.muted())]);
    for (row, words) in say.into_iter().enumerate() {
        let mut spans = Vec::new();
        let has_stem = row == MOUTH.1 / 2;
        let width = if has_stem { w } else { PANDA_W };
        for x in 0..width {
            let at = |y| if x < PANDA_W { pixel(x, y) } else { None };
            let stem = if has_stem { stem(x) } else { None };
            let (top, bottom) = (at(row * 2), stem.or(at(row * 2 + 1)));
            spans.push(match (top, bottom) {
                (None, None) => Span::raw(" "),
                (Some(a), None) => Span::styled("▀", Style::new().fg(a)),
                (None, Some(b)) => Span::styled("▄", Style::new().fg(b)),
                (Some(a), Some(b)) => Span::styled("▀", Style::new().fg(a).bg(b)),
            });
        }
        if let Some(words) = words {
            spans.push(Span::raw(" ".repeat(gap)));
            spans.extend(words);
        }
        out.push(Line::from(spans));
    }
    out
}
