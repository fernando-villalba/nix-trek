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
use trek_core::cleanup::{self, Choice, Failure, Group, Job, Plan, Progress, StepKind};
use trek_core::commands::Shown;
use trek_core::format::{ago, bytes, ellipsize, plural};
use trek_core::load::{Loaded, now};
use trek_core::roots::Sudo;
use unicode_width::UnicodeWidthStr;

use super::app::{App, Facts, GenRow, Link, Msg, Row, View};
use super::help::{wrap, wrap_exact};
use super::inspector::CardLine;
use super::theme::Theme;
use super::ui::{block, spinner};
use trek_core::projects::Project;

/// The cleanup under way, seen from outside the app: if the terminal goes
/// away, nix-trek waits for it to stop (`super::when_the_terminal_goes`).
pub(super) static RUNNING: std::sync::Mutex<Option<Arc<Job>>> = std::sync::Mutex::new(None);

/// The dialog over everything else, from the question to the result.
pub enum Cleaning {
    /// The question; how far down it is scrolled.
    Confirm(Plan, usize),
    Running(Plan, Arc<Job>),
    Over(Plan, Arc<Job>, Result<Progress, Failure>),
}

impl App {
    /// Why a generation is kept, as its card and a tick say it: for a
    /// profile of yours that could be removed by hand, that it won't be,
    /// and where to see how.
    pub fn refusal(&self, g: &GenRow, k: cleanup::Kept) -> String {
        match self.by_hand(g, k) {
            true => format!(
                "{}. If nothing uses it any more, c shows how to remove it.",
                cleanup::Kept::WONT
            ),
            false => k.refusal(),
        }
    }

    /// Whether a kept generation is the one in use of a profile you could
    /// remove by hand: nix-trek won't, rather than can't.
    pub fn by_hand(&self, g: &GenRow, k: cleanup::Kept) -> bool {
        let removable = self.data.as_ref().zip(self.history.get(g.profile));
        k == cleanup::Kept::InUse
            && removable.is_some_and(|(d, p)| trek_core::commands::remove_profile(d, p).is_some())
    }

    /// The choice a generation's row stands for.
    pub fn choice(&self, g: &GenRow) -> Option<&Choice> {
        choice(&self.choices, g)
    }

    /// What deleting a generation loses: what it has that none of the
    /// generations left after the cleanup has, those ticked going too.
    pub fn lost(&self, g: &GenRow) -> Option<Loss> {
        self.lost_of(g.profile, &[g.index])
    }

    /// What deleting a group of generations loses, all of them together.
    pub fn group_lost(&self, i: usize) -> Option<Loss> {
        let g = self.groups.groups.get(i)?;
        let members: Vec<usize> = g
            .members
            .iter()
            .filter_map(|&m| self.choices.get(m).map(|c| c.index))
            .collect();
        self.lost_of(g.profile, &members)
    }

    /// What the generations `these` of a profile have that none left after
    /// the cleanup has: they go, and so do the others ticked.
    fn lost_of(&self, profile: usize, these: &[usize]) -> Option<Loss> {
        let d = self.data.as_ref()?;
        let p = self.history.get(profile)?;
        let going = |i: usize| {
            let row = GenRow {
                profile,
                index: i,
                holder: p.generations[i].holder,
            };
            self.choice(&row)
                .is_some_and(|c| c.kept.is_none() && self.ticked.contains(&c.link))
        };
        Some(self.losses.of(d, p, these, going))
    }

    /// The group a generation's row is in.
    pub fn group_of(&self, g: &GenRow) -> Option<&Group> {
        let is = |c: &Choice| (c.profile, c.index) == (g.profile, g.index);
        self.groups.of(self.choices.iter().position(is)?)
    }

    /// A group's links, and how many of them are ticked.
    fn group_links(&self, i: usize) -> Option<(&Group, Vec<String>, usize)> {
        let g = self.groups.groups.get(i)?;
        let links = g.members.iter().filter_map(|&m| self.choices.get(m));
        let links: Vec<String> = links.map(|c| c.link.clone()).collect();
        let ticked = links.iter().filter(|l| self.ticked.contains(*l)).count();
        Some((g, links, ticked))
    }

    /// The generation the selected row is, on whatever page.
    pub fn generation_row(&self) -> Option<GenRow> {
        let h = match self.selected_row()? {
            Row::Gen(g) => return Some(*g),
            Row::Holder(h) | Row::ByKind(crate::tui::app::KindRow { holder: h, .. }) => *h,
            _ => return None,
        };
        self.history.iter().enumerate().find_map(|(profile, p)| {
            let index = p.generations.iter().position(|g| g.holder == h)?;
            Some(GenRow {
                profile,
                index,
                holder: h,
            })
        })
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
            let projects = self.projects.iter();
            let projects: Vec<_> = projects.filter(|p| self.ticked.contains(&p.dir)).collect();
            self.plan = Some(cleanup::plan(d, &self.history, &ticked, &projects));
        }
        self.plan.as_ref()
    }

    pub fn planned(&self) -> Option<&Plan> {
        self.plan.as_ref()
    }

    /// How many generations and projects are ticked: a project with
    /// several links is one.
    pub fn ticked_count(&self) -> usize {
        let gens = self
            .choices
            .iter()
            .filter(|c| self.ticked.contains(&c.link));
        let projects = self
            .projects
            .iter()
            .filter(|p| self.ticked.contains(&p.dir));
        gens.count() + projects.count()
    }

    /// ⏎ or space on a generation or a project: tick it, or not any more.
    pub fn tick_selected(&mut self) {
        if let Some(Row::Project(i)) = self.selected_row()
            && let Some(dir) = self.projects.get(*i).map(|p| p.dir.clone())
        {
            if !self.ticked.remove(&dir) {
                self.ticked.insert(dir);
            }
            self.plan = None;
            return;
        }
        if let Some(Row::Gens(i)) = self.selected_row() {
            let Some((g, links, ticked)) = self.group_links(*i) else {
                return;
            };
            if g.newer {
                return self
                    .toast("these are newer than the one in use: tick them one by one".into());
            }
            if ticked == links.len() {
                self.ticked.retain(|t| !links.contains(t));
            } else {
                self.ticked.extend(links);
            }
            self.plan = None;
            return;
        }
        let Some(Row::Gen(g)) = self.selected_row() else {
            return;
        };
        let Some(c) = self.choice(g).cloned() else {
            return;
        };
        if let Some(k) = c.kept {
            return self.toast(self.refusal(g, k));
        }
        if !self.ticked.remove(&c.link) {
            self.ticked.insert(c.link);
        }
        self.plan = None;
    }

    /// Whether ⏎ on the cleanup page ticks the selected row: it's a project,
    /// or generations of which at least one may go.
    pub fn can_tick(&self) -> bool {
        match self.selected_row() {
            Some(Row::Project(_)) => true,
            Some(Row::Gens(i)) => self.group_links(*i).is_some_and(|(g, _, _)| {
                let members = g.members.iter().filter_map(|&m| self.choices.get(m));
                !g.newer && members.clone().any(|c| c.may_go())
            }),
            Some(Row::Gen(g)) => self.choice(g).is_some_and(|c| c.kept.is_none()),
            _ => false,
        }
    }

    /// Whether `a` has older generations to tick.
    pub fn has_older(&self) -> bool {
        !cleanup::older_than(&self.choices, 0).is_empty()
    }

    /// `a`: every older generation, or none.
    pub fn tick_all(&mut self) {
        let all = cleanup::older_than(&self.choices, 0).into_iter();
        let all: std::collections::BTreeSet<String> = all.map(|c| c.link.clone()).collect();
        let none = all.is_empty() || all.is_subset(&self.ticked);
        self.tick_generations(if none { Default::default() } else { all });
    }

    /// These generations and no others; projects stay as they are.
    fn tick_generations(&mut self, links: std::collections::BTreeSet<String>) {
        self.ticked
            .retain(|t| self.projects.iter().any(|p| p.dir == *t));
        self.ticked.extend(links);
        self.plan = None;
    }

    /// `x`: to the cleanup page, with the generation you were on ticked;
    /// there, on to the question.
    pub fn clean_up(&mut self) {
        if self.level().view == View::Cleanup {
            return self.ask_cleanup();
        }
        let on = self.generation_row();
        let project = self.selected_project();
        let theirs = project.is_none() && self.selected_is_a_project_link();
        self.push(View::Cleanup);
        if theirs {
            self.toast(
                "a cleanup here leaves that one alone: nix-trek can't be sure only you can \
                 change its folder"
                    .into(),
            );
        }
        if let Some(i) = project {
            let here = |r: &Row| *r == Row::Project(i);
            if let Some(at) = self.level().rows.iter().position(here) {
                self.move_to(at);
                if !self.ticked.contains(&self.projects[i].dir) {
                    self.tick_selected();
                }
            }
            return;
        }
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

    /// The selected root is a build result or dev shell.
    fn selected_is_a_project_link(&self) -> bool {
        let (
            Some(d),
            Some(Row::Holder(h) | Row::ByKind(crate::tui::app::KindRow { holder: h, .. })),
        ) = (self.data.as_ref(), self.selected_row())
        else {
            return false;
        };
        let kind = &trek_core::report::best_root(d, *h).kind;
        use trek_core::roots::RootKind;
        matches!(kind, RootKind::BuildResult | RootKind::DevShell)
    }

    /// The project the selected root is a link of.
    fn selected_project(&self) -> Option<usize> {
        let d = self.data.as_ref()?;
        let Some(Row::Holder(h) | Row::ByKind(crate::tui::app::KindRow { holder: h, .. })) =
            self.selected_row()
        else {
            return None;
        };
        let roots = &d.analysis.holders.get(*h)?.roots;
        let mut links = roots.iter().map(|&r| &d.roots[r].link);
        links.find_map(|l| self.projects.iter().position(|p| p.has(l)))
    }

    pub fn ask_cleanup(&mut self) {
        let Some(d) = &self.data else { return };
        if let Some(why) = cleanup::refusal(d) {
            return self.toast(format!("can't clean up: {why}"));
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

    /// After a reload: the question is about the store as it is now. If
    /// what it would run has changed (a generation ticked is in use by now,
    /// say), it's asked again from the top; with nothing left to do, it
    /// closes.
    pub fn recheck_question(&mut self) {
        let Some(Cleaning::Confirm(old, at)) = &self.cleaning else {
            return;
        };
        let runs = |p: &Plan| -> Vec<(Vec<String>, bool)> {
            p.steps.iter().map(|s| (s.argv.clone(), s.sudo)).collect()
        };
        let (before, at) = (runs(old), *at);
        let Some(now) = self.plan().cloned() else {
            return;
        };
        if now.is_empty() {
            self.cleaning = None;
            return self.toast("the store changed: there's nothing to clean up now".into());
        }
        let same = runs(&now) == before;
        self.cleaning = Some(Cleaning::Confirm(now, if same { at } else { 0 }));
        if !same {
            self.question_seen = false;
            self.toast("the store changed: this is the cleanup as it would be now".into());
        }
    }

    /// Runs what was agreed to. sudo, if it takes that, has already asked.
    pub fn start_cleanup(&mut self) {
        let Some(Cleaning::Confirm(plan, _)) = self.cleaning.take() else {
            return;
        };
        let job = Arc::new(Job::default());
        self.cleaning = Some(Cleaning::Running(plan.clone(), job.clone()));
        // A picture of it, not the thing itself; and never from a test,
        // whatever a test's app says: `cargo test` must stay safe to run
        // on anybody's machine.
        if self.pretend || cfg!(test) {
            return;
        }
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            *RUNNING.lock().unwrap() = Some(job.clone());
            let r = job.run(&plan, Sudo::NoPrompt);
            *RUNNING.lock().unwrap() = None;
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
            self.after_cleanup = self.load_seq + u64::from(self.again);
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
                    let at = at.saturating_add(1);
                    self.scroll_question(at);
                }
                KeyCode::Up | KeyCode::Char('k') => {
                    let at = at.saturating_sub(1);
                    self.scroll_question(at);
                }
                // Drawing keeps it within the question.
                KeyCode::PageDown => {
                    let at = at.saturating_add(self.question_page);
                    self.scroll_question(at);
                }
                KeyCode::PageUp => {
                    let at = at.saturating_sub(self.question_page);
                    self.scroll_question(at);
                }
                KeyCode::Home => self.scroll_question(0),
                KeyCode::End => self.scroll_question(usize::MAX),
                // Not ⏎: that opened this, and pressing it twice is easy.
                KeyCode::Char('y') if self.question_seen => {
                    if plan.sudo() && !self.pretend {
                        self.want_sudo_cleanup = true;
                    } else {
                        self.start_cleanup();
                    }
                }
                KeyCode::Char('c') => {
                    // Pasted, each line runs only if the one before worked.
                    let all: Option<Vec<String>> =
                        plan.steps.iter().map(|s| s.to_paste()).collect();
                    match all {
                        Some(all) => {
                            let copied = super::clipboard::copy(&all.join(" &&\n"));
                            self.toast(copied.said("the commands"));
                        }
                        None => self.toast(
                            "not copied: a name in them has a control character, which a paste can't carry"
                                .into(),
                        ),
                    }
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
    /// out, until its dialog is closed.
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

    /// What a cleanup did, to say once the screen is given back: one that
    /// didn't get to the end, and one that did after leaving while it ran.
    /// Nothing else would.
    pub fn cleanup_left(&self) -> Option<String> {
        match &self.cleaning {
            Some(Cleaning::Over(plan, job, Err(f))) if !self.pretend => {
                Some(crate::cli::cleanup_failure(plan, f, &job.progress()))
            }
            Some(Cleaning::Over(plan, _, Ok(done))) if self.leaving && !self.pretend => {
                Some(crate::cli::cleanup_done(plan, done))
            }
            _ => None,
        }
    }

    pub fn is_cleaning(&self) -> bool {
        matches!(self.cleaning, Some(Cleaning::Running(..)))
    }
}

use trek_core::cleanup::Loss;

/// What deleting loses, in full on a card, and what that means.
pub fn loss_card(this: &Loss, t: &Theme, w: usize, them: bool) -> Vec<CardLine<'static>> {
    use super::inspector::kv;
    use super::update::text;
    let it = if them { "them" } else { "it" };
    let mut out = Vec::new();
    if !this.packages.is_empty() {
        out.push(CardLine::heading(Span::styled(
            format!("deleting {it} loses, kept nowhere else"),
            t.heading(),
        )));
        for l in &this.packages {
            let have = match l.kept.is_empty() {
                true => "(you have none)".to_string(),
                false => format!("(you have {})", l.kept.join(", ")),
            };
            out.push(kv(t, &l.name, format!("{}  {have}", l.versions.join(", "))));
        }
        out.extend(text(
            t,
            "These come back only by building them again, from the nixpkgs they came from.",
            w,
        ));
        out.push(CardLine::from(""));
    }
    if !this.settings.is_empty() {
        out.push(CardLine::heading(Span::styled(
            format!("settings only in {it}"),
            t.heading(),
        )));
        out.extend(
            this.settings
                .iter()
                .map(|s| CardLine::from(format!("  {s}"))),
        );
        out.extend(text(
            t,
            &format!("No generation you keep has these as they are in {it}: deleting {it} means you can't go back to them. d on generations compares {it} with another."),
            w,
        ));
        out.push(CardLine::from(""));
    }
    if this.none() {
        let settings = match this.settings_compared {
            true => " and every service and file in /etc, as it is,",
            false => "",
        };
        out.extend(text(
            t,
            &format!("Nothing lost: every package in {it}, at its version,{settings} is in a generation you keep. Deleting {it} only means you can't go back to {it}."),
            w,
        ));
    }
    out
}

pub fn choice<'a>(choices: &'a [Choice], g: &GenRow) -> Option<&'a Choice> {
    choices
        .iter()
        .find(|c| (c.profile, c.index) == (g.profile, g.index))
}

/// The page's rows: what goes by itself, every profile with something that
/// could, and the button, which the page keeps in view.
pub fn rows(d: &Loaded, facts: &Facts) -> Vec<Row> {
    let (history, choices) = (facts.history, facts.choices);
    if let Some(why) = cleanup::refusal(d) {
        // Selectable, so the details say all of it.
        return vec![Row::Said(format!("can't clean up: {why}"))];
    }
    // Read downwards: what goes, what else could, and the button.
    let mut rows = vec![Row::Bucket(super::app::Bucket::Garbage)];
    if let Some(b) = d.system.boot.as_ref().filter(|b| b.nearly_full()) {
        rows.push(Row::Said(format!(
            "{} is nearly full: old generations take room there",
            b.path
        )));
    }
    if let Some(name) = cleanup::runs_elsewhere(d) {
        rows.push(Row::Said(format!(
            "system generations aren't offered while one of {name} runs (nixos-rebuild -p)"
        )));
    }
    match (
        choices.iter().any(|c| c.may_go()),
        facts.projects.is_empty(),
    ) {
        (true, _) => rows.push(Row::Note(
            "tick any old generations you can do without".into(),
        )),
        (false, false) => rows.push(Row::Note("tick what you can do without".into())),
        _ => {}
    }
    let mut first = true;
    for (profile, p) in history.iter().enumerate() {
        let here = || choices.iter().filter(move |c| c.profile == profile);
        if !here().any(|c| c.may_go()) {
            continue;
        }
        if !first {
            rows.push(Row::Note(String::new()));
        }
        first = false;
        // With one group, its own row says it.
        let mine = facts.groups.groups.iter().enumerate();
        let mine: Vec<(usize, &Group)> = mine.filter(|(_, g)| g.profile == profile).collect();
        let mut note = match mine.len() {
            0 | 1 => String::new(),
            _ => together(facts, profile),
        };
        if here().any(|c| c.sudo) {
            let dot = if note.is_empty() { "" } else { " · " };
            note.push_str(dot);
            note.push_str("asks for sudo");
        }
        rows.push(Row::divider(&p.name, &note));
        let row = |c: &Choice| {
            Row::Gen(GenRow {
                profile,
                index: c.index,
                holder: p.generations[c.index].holder,
            })
        };
        rows.extend(here().filter(|c| !c.may_go()).map(row));
        for (i, g) in mine {
            if g.members.len() > 1 {
                rows.push(Row::Note(String::new()));
                rows.push(Row::Gens(i));
            }
            rows.extend(g.members.iter().map(|&m| row(&choices[m])));
        }
    }
    if !facts.projects.is_empty() {
        if !first {
            rows.push(Row::Note(String::new()));
        }
        rows.push(Row::divider(
            "links your builds left",
            "only these links go",
        ));
        rows.extend((0..facts.projects.len()).map(Row::Project));
    }
    rows.push(Row::Link(Link::CleanNow));
    rows
}

/// "all 7 old ones: 12.5 GiB together", for a profile with several.
pub fn together(facts: &Facts, profile: usize) -> String {
    facts.groups.together(profile)
}

/// "packages from 19 November"
fn group_title(g: &Group) -> String {
    const MONTHS: [&str; 12] = [
        "January",
        "February",
        "March",
        "April",
        "May",
        "June",
        "July",
        "August",
        "September",
        "October",
        "November",
        "December",
    ];
    if g.newer {
        return "newer than the one in use".into();
    }
    if g.as_now {
        return "same versions as now".into();
    }
    let Some(release) = &g.release else {
        return "older generations".into();
    };
    let from = match cleanup::release_day(release) {
        Some((y, m, d)) => {
            let day = format!("{d} {}", MONTHS[m as usize - 1]);
            match u64::from(y) == year_of(now()) {
                true => day,
                false => format!("{day} {y}"),
            }
        }
        None => format!("NixOS {release}"),
    };
    format!("packages from {from}")
}

/// The year (UTC) of a moment in Unix seconds, by the calendar: an
/// average year's length is a day out either side of New Year.
fn year_of(secs: u64) -> u64 {
    // Days since 1 March of year 0, in 400-year eras (Howard Hinnant's
    // civil_from_days).
    let z = secs / 86_400 + 719_468;
    let (era, doe) = (z / 146_097, z % 146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    // From March: the months after December are the next year's.
    let january_or_february = (5 * doy + 2) / 153 >= 10;
    era * 400 + yoe + u64::from(january_or_february)
}

fn all_go(n: usize) -> String {
    match n {
        2 => "both go".into(),
        n => format!("all {n} go"),
    }
}

/// "[ ] packages from 19 November    all 5 go   12.4 GiB"
pub fn group_row(t: &Theme, app: &App, i: usize, w: usize) -> Line<'static> {
    let Some((g, links, ticked)) = app.group_links(i) else {
        return Line::default();
    };
    let (mark, style) = match ticked {
        _ if g.newer => ("   ", t.muted()),
        0 => ("[ ]", t.muted()),
        n if n == links.len() => ("[x]", t.garbage()),
        _ => ("[-]", t.garbage()),
    };
    // What deleting all of it loses, after its name.
    let lost = app.group_lost(i).unwrap_or_default();
    let words = lost.words();
    let said = if lost.none() { t.muted() } else { t.warn() };
    let title = group_title(g);
    let title_width = title.width();
    let mut left = vec![
        Span::styled(format!("  {mark} "), style),
        Span::styled(title, t.heading()),
    ];
    let mut right = vec![(Span::raw(bytes(g.frees)), 12)];
    if super::rows::clean_cols(w).len() > 1 {
        right.insert(0, (Span::styled(all_go(links.len()), t.muted()), 9));
    }
    // Whole or not at all: its rows say it too, and the card in full.
    let used: usize = 6 + title_width + right.iter().map(|(_, cw)| cw + 2).sum::<usize>();
    if used + words.width() + 2 <= w {
        left.push(Span::styled(format!("  {words}"), said));
    }
    super::rows::columns(left, right, w)
}

/// A group of generations, in full.
pub fn group_card(t: &Theme, app: &App, i: usize, w: usize) -> Vec<CardLine<'static>> {
    use super::inspector::kv;
    let Some((g, links, ticked)) = app.group_links(i) else {
        return vec![];
    };
    let n = links.len();
    let title = text(&group_title(g), t.heading(), w).into_iter();
    let mut out: Vec<CardLine> = title.map(CardLine::heading).collect();
    out.push(CardLine::from(match ticked {
        0 if g.newer => Span::styled("tick them one by one", t.muted()),
        0 => Span::styled(format!("⏎ ticks all {n}"), t.muted()),
        k if k == n => Span::styled("ticked: they will all be deleted", t.garbage()),
        k => Span::styled(format!("{k} of {n} ticked"), t.garbage()),
    }));
    out.push(CardLine::from(""));
    let numbers = g.members.iter().filter_map(|&m| app.choices.get(m));
    let numbers: Vec<String> = numbers.map(|c| c.number.to_string()).collect();
    out.push(kv(
        t,
        "frees",
        format!("{} if {}", bytes(g.frees), all_go(n)),
    ));
    out.push(kv(t, "generations", numbers.join(", ")));
    out.push(CardLine::from(""));
    // What deleting all of them loses, kept nowhere else.
    out.extend(loss_card(
        &app.group_lost(i).unwrap_or_default(),
        t,
        w,
        true,
    ));
    out.push(CardLine::from(""));
    out.extend(super::update::text(
        t,
        "What generations share stays until the last one that needs it goes. So deleting a few \
         of these can free much less than deleting them all. The button shows the total for \
         what you have ticked.",
        w,
    ));
    if g.as_now {
        out.push(CardLine::from(""));
        out.extend(super::update::text(
            t,
            "The generation in use comes from the same packages, so much of what these need \
             stays anyway.",
            w,
        ));
    }
    out
}

/// "free 3.2 GiB"
pub fn offer(p: &Plan) -> String {
    match p.bytes {
        _ if p.is_empty() => "nothing to clean up".into(),
        0 if p.generations > 0 => format!(
            "delete {}",
            plural(p.generations as u64, "generation", "generations")
        ),
        0 if p.links > 0 => format!("remove {}", plural(p.links as u64, "link", "links")),
        // Garbage that takes no room.
        0 if !p.paths.is_empty() => {
            format!("delete {}", plural(p.paths.len() as u64, "path", "paths"))
        }
        0 if p.deletes_nothing() && p.unfinished => "finish the last cleanup".into(),
        0 if p.deletes_nothing() => "bring the boot menu up to date".into(),
        b => format!("free {}", bytes(b)),
    }
}

/// How long ago, or nothing when it isn't known.
pub fn made(created: Option<u64>) -> String {
    created
        .map(|c| ago(now().saturating_sub(c)))
        .unwrap_or_default()
}

/// Which generations ticking would add to a cleanup, in words: "older
/// generations", or only "generations" when just newer ones may go (after
/// going back). `None` when none may.
pub fn tickable(choices: &[Choice]) -> Option<&'static str> {
    let may = choices.iter().filter(|c| c.may_go());
    match may.map(|c| c.older).max() {
        Some(true) => Some("older generations"),
        Some(false) => Some("generations"),
        None => None,
    }
}

/// The details of the button: what pressing it would do. `tick`: which
/// generations ticking would add (`tickable`).
pub fn card(t: &Theme, p: &Plan, tick: Option<&str>, w: usize) -> Vec<CardLine<'static>> {
    let mut out = vec![CardLine::heading(Span::styled("clean up", t.heading()))];
    let mut say = |s: &str| {
        out.push(CardLine::from(""));
        out.extend(
            wrap(s, w)
                .into_iter()
                .map(|l| CardLine::from(Span::styled(l, t.muted()))),
        );
    };
    if p.is_empty() {
        say("Everything in the store is needed by something, so there's nothing to delete.");
        // Only when one may go: otherwise there's nothing to tick.
        if let Some(which) = tick {
            let who = match which {
                "older generations" => "Older generations",
                _ => "Other generations",
            };
            say(&format!(
                "{who} keep things too. Tick some, and what only they need can go."
            ));
        }
        return out;
    }
    if p.unfinished {
        say(cleanup::UNFINISHED);
    }
    if p.menu_behind {
        say(cleanup::MENU_BEHIND);
    }
    if p.deletes_nothing() {
        say("Nothing else needs doing: everything in the store is needed by something.");
        return out;
    }
    say(&format!(
        "Deletes {} that nothing you keep needs. What you have installed stays as it is, and \
         Nix can download or build the rest again if you ever want it.",
        plural(p.paths.len() as u64, "path", "paths")
    ));
    if let Some(s) = lately(p) {
        say(&s);
    }
    if !p.open_shells_kept {
        say(cleanup::OPEN_SHELLS);
    }
    if p.generations + p.links == 0 {
        // Only when one may go: otherwise there's nothing to tick.
        say(&match tick {
            Some(which) => {
                format!("To free more, tick some {which}. You see every command before it runs.")
            }
            None => "You see every command before it runs.".into(),
        });
        return out;
    }
    out.push(CardLine::from(""));
    for (i, s) in p.steps.iter().enumerate() {
        let lines = step_lines(t, &format!("{} ", i + 1), t.accent(), s, w);
        out.extend(lines.into_iter().map(CardLine::from));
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
    for (i, what) in wrap_exact(&s.what, room).into_iter().enumerate() {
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
            StepKind::RemoveLinks => "let go",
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
        let p = super::ui::panes(body, app.inspector, app.map_shown());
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
        Some(Cleaning::Over(p, job, r)) => {
            // Measured by a reading made since; while one fails, not known.
            let left = match &app.data {
                Some(d) if !app.loading && app.data_seq >= app.after_cleanup => {
                    Left::Is(d.analysis.total_bytes)
                }
                _ if app.retry.is_some() && !app.loading => Left::Unknown,
                _ => Left::Measuring,
            };
            let done = job.progress();
            (
                "clean up",
                over(t, p, r, &done, left, inner),
                &[("⏎", "done")],
            )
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
        app.question_page = room.max(1);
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

/// Garbage that may be wanted again soon.
fn lately(p: &Plan) -> Option<String> {
    (p.recent_bytes > 100 << 20).then(|| {
        format!(
            "{} of it only came in the last day. If that was nix develop, nix shell or nix run, \
             the next time downloads it again.",
            bytes(p.recent_bytes)
        )
    })
}

fn confirm(t: &Theme, p: &Plan, w: usize) -> Vec<Line<'static>> {
    let frees = match p.bytes {
        _ if p.deletes_nothing() && p.unfinished => "Finishes the last cleanup".to_string(),
        _ if p.deletes_nothing() => "Deletes nothing".to_string(),
        0 => "Frees no space by itself".to_string(),
        b => format!("Frees {}", bytes(b)),
    };
    let what = match (p.generations, p.paths.len()) {
        _ if p.deletes_nothing() => String::new(),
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
    if p.unfinished {
        out.extend(text(cleanup::UNFINISHED, t.muted(), w));
    }
    if p.menu_behind {
        out.extend(text(cleanup::MENU_BEHIND, t.muted(), w));
    }
    if !p.open_shells_kept && !p.deletes_nothing() {
        out.extend(text(cleanup::OPEN_SHELLS, t.warn(), w));
    }
    if p.generations > 0 {
        let s = match p.generations {
            1 => "You can't go back to that generation afterwards.",
            _ => "You can't go back to those generations afterwards.",
        };
        out.extend(text(s, t.warn(), w));
    }
    if p.links > 0 {
        let s = "Only those links go: the folders and your files in them stay. What they kept is \
                 made again when you build.";
        out.extend(text(s, t.muted(), w));
    }
    if let Some(s) = lately(p) {
        out.extend(text(&s, t.muted(), w));
    }
    for (i, s) in p.steps.iter().enumerate() {
        out.push(Line::from(""));
        out.extend(step_lines(t, &format!("{}  ", i + 1), t.accent(), s, w));
        let command = format!("$ {}", s.command());
        for l in wrap_exact(&command, w.saturating_sub(4)) {
            out.push(Line::from(vec![
                Span::raw("   "),
                Span::styled(l, t.muted()),
            ]));
        }
    }
    if !p.deletes_nothing() || p.unfinished {
        out.push(Line::from(""));
        out.extend(text(
            "What you have installed isn't touched. The rest can be downloaded or built again.",
            t.muted(),
            w,
        ));
    }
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
        trek_core::format::count(now.paths as u64),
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
            let spin = format!("{} ", spinner(tick));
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
            let name = trek_core::store::name_of(base);
            let style = if i == 0 { Style::new() } else { t.muted() };
            out.push(Line::from(vec![
                Span::styled("− ", t.garbage()),
                Span::styled(ellipsize(name, w.saturating_sub(2)), style),
            ]));
        }
    }
    out
}

/// How big the store is after a cleanup, as far as is known.
enum Left {
    Is(u64),
    Measuring,
    /// Reading it again failed.
    Unknown,
}

fn over(
    t: &Theme,
    p: &Plan,
    r: &Result<Progress, Failure>,
    done: &Progress,
    store: Left,
    w: usize,
) -> Vec<Line<'static>> {
    let f = match r {
        Ok(_) if p.deletes_nothing() && !p.unfinished => {
            return vec![Line::from(vec![
                Span::styled("✓ ", t.live()),
                Span::styled("The boot menu is up to date.", t.heading()),
            ])];
        }
        Ok(done) => {
            let mut what = plural(done.paths as u64, "path", "paths");
            if p.generations > 0 {
                let g = plural(p.generations as u64, "generation", "generations");
                what = format!("{g} and {what}");
            }
            let now = match store {
                Left::Is(b) => Some(format!("Your Nix store is {} now.", bytes(b))),
                Left::Measuring => Some("Measuring your Nix store…".into()),
                Left::Unknown => None,
            };
            // What Nix had half deleted can't be counted.
            let head = match done.paths {
                0 if p.unfinished => "The last cleanup is finished".to_string(),
                _ => format!("{} freed", bytes(done.bytes)),
            };
            return vec![
                Line::from(vec![
                    Span::styled("✓ ", t.live()),
                    Span::styled(head, t.heading()),
                ]),
                Line::from(""),
                Line::from(format!("{what} deleted.")),
            ]
            .into_iter()
            .chain(now.map(Line::from))
            .collect();
        }
        Err(f) => f,
    };
    let step = &p.steps[f.step.min(p.steps.len() - 1)];
    let mut out = Vec::new();
    if f.stopped {
        out.push(Line::from(Span::styled("Stopped.", t.heading())));
    } else {
        out.extend(text(&format!("▲ It couldn't {}.", step.what), t.warn(), w));
    }
    out.push(Line::from(""));
    let steps: Vec<&str> = p.steps[..f.step].iter().map(|s| s.what.as_str()).collect();
    if !steps.is_empty() {
        let s = format!("Done before that: {}.", steps.join("; "));
        out.extend(text(&s, Style::new(), w));
    }
    if done.paths > 0 {
        let s = format!(
            "Freed {} before that: {}.",
            bytes(done.bytes),
            plural(done.paths as u64, "path", "paths")
        );
        out.extend(text(&s, Style::new(), w));
    }
    if let Some(menu) = p
        .menu_left(f.step)
        .filter(|_| f.stopped || step.kind != StepKind::BootMenu)
    {
        let s = format!("{} The command, to do it now:", crate::cli::MENU_LEFT);
        out.extend(text(&s, Style::new(), w));
        let command = wrap_exact(&format!("$ {}", menu.command()), w);
        out.extend(
            command
                .into_iter()
                .map(|l| Line::from(Span::styled(l, t.accent()))),
        );
        out.push(Line::from(""));
    }
    if f.stopped {
        out.extend(text(
            "What was deleted is gone; the rest is still here. Clean up again whenever you \
             like: it picks up where this left off.",
            t.muted(),
            w,
        ));
        return out;
    }
    if step.kind == StepKind::BootMenu {
        out.extend(text(
            "So nothing was deleted from the store, and every entry in the menu still works. The next cleanup tries this first. The command, to try it yourself:",
            Style::new(),
            w,
        ));
        let command = wrap_exact(&format!("$ {}", step.command()), w);
        out.extend(
            command
                .into_iter()
                .map(|l| Line::from(Span::styled(l, t.accent()))),
        );
    } else if step.kind != StepKind::Collect {
        out.extend(text("Nothing was deleted from the store.", Style::new(), w));
    }
    // What Nix said comes last: on a small screen it's what is cut.
    if !f.message.trim().is_empty() {
        out.push(Line::from(""));
        out.extend(text("What Nix said:", t.muted(), w));
        for l in f.message.lines() {
            out.extend(text(l, t.muted(), w));
        }
    }
    out
}

/// A project, in full.
pub fn project_card(
    t: &Theme,
    d: &Loaded,
    p: &Project,
    ticked: bool,
    w: usize,
) -> Vec<CardLine<'static>> {
    use super::inspector::kv;
    let tilde = |s: &str| trek_core::roots::tilde(s, &d.ctx);
    let mut out = vec![CardLine::heading(Span::styled(
        tilde(p.name()),
        t.heading(),
    ))];
    out.push(CardLine::from(match ticked {
        true => Span::styled("ticked: these links will be removed", t.garbage()),
        false => Span::styled("⏎ ticks it", t.muted()),
    }));
    out.push(CardLine::from(""));
    out.push(kv(t, "removes", p.what()));
    out.push(kv(t, "made", made(p.made)));
    out.push(kv(t, "frees alone", bytes(p.frees)));
    out.push(CardLine::from(""));
    out.extend(super::update::text(
        t,
        "Only the links below go: they tell Nix to keep what was built here. The folder and \
         your files in it stay, and Nix makes it all again the next time you build it or open \
         its shell.",
        w,
    ));
    out.push(CardLine::from(""));
    for l in p.links.iter().take(6) {
        out.push(CardLine::from(ellipsize(&tilde(l), w)));
    }
    if p.links.len() > 6 {
        let more = format!("… and {} more", p.links.len() - 6);
        out.push(CardLine::from(Span::styled(more, t.muted())));
    }
    out
}

/// "[x] ~/src/moo   2 build links: result, result-man    3 months ago   5.0 MiB"
pub fn project_row(t: &Theme, d: &Loaded, p: &Project, ticked: bool, w: usize) -> Line<'static> {
    let (mark, style) = match ticked {
        true => ("[x]", t.garbage()),
        false => ("[ ]", t.muted()),
    };
    let name = trek_core::roots::tilde(p.name(), &d.ctx);
    let what = p.what();
    let mut right = vec![(Span::raw(bytes(p.frees)), 12)];
    let room = |right: &[(Span, usize)]| {
        let taken: usize = right.iter().map(|(_, cw)| cw + 2).sum();
        w.saturating_sub("  [ ] ".width() + name.width() + "  ".width() + taken + 1)
    };
    // When it was made gives way to what goes.
    let dated = [
        (Span::styled(made(p.made), t.muted()), 14),
        right[0].clone(),
    ];
    if super::rows::clean_cols(w).len() > 1 && what.width() <= room(&dated) {
        right = dated.to_vec();
    }
    // What goes, by name: the links, not the folder they are in. Names
    // give way first, then the count; a word is never cut.
    let room = room(&right);
    let names = p.link_names();
    let mut said = String::new();
    if !names.is_empty() {
        let mut all = format!("{what}: {}", names[0]);
        for (i, n) in names.iter().enumerate().skip(1) {
            let rest = names.len() - i;
            let more = format!(" +{rest}");
            if all.width() + 2 + n.width() + if rest > 1 { more.width() } else { 0 } > room {
                all.push_str(&more);
                break;
            }
            all.push_str(", ");
            all.push_str(n);
        }
        if all.width() <= room {
            said = all;
        }
    }
    if said.is_empty() && what.width() <= room {
        said = what;
    }
    let mut left = vec![
        Span::styled(format!("  {mark} "), style),
        Span::styled(name, t.heading()),
    ];
    if !said.is_empty() {
        left.push(Span::styled(format!("  {said}"), t.muted()));
    }
    super::rows::columns(left, right, w)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_progress_counts_with_thousands_marked() {
        let t = Theme::new(true, true);
        let mut plan = Plan::default();
        plan.paths = vec![0; 13_266];
        let now = Progress {
            step: 0,
            bytes: 0,
            paths: 5_306,
            gone: vec![],
        };
        let lines = running(&t, &plan, &now, 0, 80, 20);
        let text: String = lines.iter().map(|l| l.to_string() + "\n").collect();
        assert!(text.contains("5,306 of 13,266 paths"), "{text}");
    }

    #[test]
    fn nothing_lost_says_what_was_compared() {
        let t = Theme::new(false, false);
        let said = |loss: &Loss, them| {
            let lines = loss_card(loss, &t, 400, them);
            lines.iter().map(|l| l.line.to_string()).collect::<String>()
        };
        let mut loss = Loss::default();
        assert_eq!(
            said(&loss, false),
            "Nothing lost: every package in it, at its version, is in a generation you keep. \
             Deleting it only means you can't go back to it."
        );
        loss.settings_compared = true;
        assert_eq!(
            said(&loss, true),
            "Nothing lost: every package in them, at its version, and every service and file in \
             /etc, as it is, is in a generation you keep. Deleting them only means you can't go \
             back to them."
        );
        loss.settings = vec!["nginx.service".into()];
        let s = said(&loss, true);
        assert!(
            s.contains("settings only in them") && !s.contains("Nothing lost"),
            "{s}"
        );
    }

    #[test]
    fn the_year_turns_at_new_year() {
        // 2024-12-31 23:00 and 2025-01-01 00:00 UTC: an average year's
        // length put the first in 2025.
        assert_eq!(year_of(1_735_686_000), 2024);
        assert_eq!(year_of(1_735_689_600), 2025);
        // 1970-01-01, a leap day, and the day after.
        assert_eq!(year_of(0), 1970);
        assert_eq!(year_of(951_782_400), 2000);
        assert_eq!(year_of(1_709_164_800 + 86_400), 2024);
        assert_eq!(year_of(4_102_444_800 - 1), 2099);
    }

    #[test]
    fn garbage_that_takes_no_room_says_what_goes() {
        let mut plan = Plan::default();
        plan.paths = vec![0, 1];
        assert_eq!(offer(&plan), "delete 2 paths");
    }
}
