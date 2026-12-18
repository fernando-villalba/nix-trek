//! Your config: what each of your files sets. Reading it is
//! `trek_core::config`'s job.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use trek_core::config::{File, Idle, Setting, Value, YourConfig, plain_text, read_config};
use trek_core::format::{ago, cut_words, ellipsize, plural};
use trek_core::inputs::{Copies, Flake, Input, Worry};
use trek_core::load::now;
use unicode_width::UnicodeWidthStr;

use super::app::{App, Link, Msg, Row, Tab, View};
use super::help::wrap;
use super::inspector::CardLine;
use super::inspector::kv;
use super::theme::Theme;

/// As far as it has been read.
#[derive(Default)]
pub struct Page {
    pub read: Option<Arc<YourConfig>>,
    /// Why the last reading failed. It stays until one works, so the page
    /// doesn't jump while it's read again.
    pub error: Option<String>,
    pub reading: bool,
    /// When the last reading began.
    pub tried: Option<SystemTime>,
    /// The times on the files known then: after a failure, one edited since
    /// has another.
    seen: Vec<Option<SystemTime>>,
    /// After a failure, how long from `tried` until it's tried again with
    /// no file known edited.
    rest: Duration,
    /// What it's made from, if it's a flake.
    pub flake: Option<Arc<Flake>>,
    /// What's shown was kept from an earlier run, read then (Unix
    /// seconds): it's shown as of then until a reading now replaces it.
    pub kept_at: Option<u64>,
    /// Headings and lists opened or closed by hand, and which: by file,
    /// whose (Home Manager's) and name, so a reading again keeps them,
    /// whatever their count comes to.
    opened: HashMap<String, bool>,
}

/// More than this many settings under a heading, or things in a list,
/// and it starts closed.
pub const OPEN_UP_TO: usize = 5;

/// What opens and closes: a heading, or a list, by its file, the user
/// whose Home Manager sets it, and its name.
fn key(f: &File, name: &str) -> String {
    let under = |s: &&Setting| {
        let rest = s.name.strip_prefix(name);
        rest.is_some_and(|r| r.is_empty() || r.starts_with('.'))
    };
    let home = f
        .settings
        .iter()
        .find(under)
        .and_then(|s| s.home.as_deref());
    format!("{}\u{0}{}\u{0}{name}", f.name, home.unwrap_or(""))
}

impl Page {
    /// Whether a heading or list of `n` is open.
    pub fn is_open(&self, f: &File, name: &str, n: usize) -> bool {
        self.open_at(&key(f, name), n)
    }

    /// The same, by its `key`: as opened or closed by hand, else open
    /// when it's short.
    fn open_at(&self, key: &str, n: usize) -> bool {
        self.opened.get(key).copied().unwrap_or(n <= OPEN_UP_TO)
    }

    pub fn flip(&mut self, f: &File, name: &str, n: usize) {
        let key = key(f, name);
        let open = self.open_at(&key, n);
        self.opened.insert(key, !open);
    }

    /// Everything that opens, and how many it has.
    fn foldable(&self) -> Vec<(String, usize)> {
        let Some(c) = &self.read else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for f in &c.files {
            for (_, n, name) in f.groups() {
                out.push((key(f, &name), n));
            }
            for s in f.settings.iter().filter(|s| long_list(s)) {
                out.push((key(f, &s.name), s.value.items.len()));
            }
        }
        out
    }

    /// Whether anything opens: a heading, or a long list.
    pub fn has_folds(&self) -> bool {
        !self.foldable().is_empty()
    }

    /// Whether everything that opens is open.
    pub fn all_open(&self) -> bool {
        let all = self.foldable();
        !all.is_empty() && all.iter().all(|(k, n)| self.open_at(k, *n))
    }

    /// Opens everything, or, when it all is, closes everything.
    pub fn flip_all(&mut self) {
        let open = !self.all_open();
        self.opened = self
            .foldable()
            .into_iter()
            .map(|(k, _)| (k, open))
            .collect();
    }
}

/// A list too long to read on its row: it opens into a row for each.
pub fn long_list(s: &Setting) -> bool {
    s.value.kind == "list" && s.value.items.len() > OPEN_UP_TO
}

/// How long a config that can't be read waits at least to be read again,
/// when none of its files known has changed: the mistake may be in one it
/// brings in that isn't known yet. Longer when reading it takes long: ten
/// times as long as the reading that failed (several evaluations, half a
/// minute each on a slow laptop), so Nix isn't kept at it while you mend it.
const RETRY: Duration = Duration::from_secs(10);

impl Page {
    fn begin(&mut self, now: SystemTime) {
        self.reading = true;
        self.tried = Some(now);
        self.seen = self.read.as_ref().map(|c| c.times()).unwrap_or_default();
    }

    /// The reading begun at `tried` failed, at `now`.
    fn failed(&mut self, e: String, now: SystemTime) {
        let took = self.tried.and_then(|t| now.duration_since(t).ok());
        self.rest = (took.unwrap_or_default() * 10).clamp(RETRY, Duration::from_secs(600));
        self.error = Some(e);
    }

    /// Whether to read it again: a file was edited since it was read, or,
    /// when that failed, since it was tried (by the times on the files, not
    /// the clock: a file can carry a time still to come), or a while has
    /// passed.
    pub fn due(&self, now: SystemTime) -> bool {
        if self.reading {
            return false;
        }
        match (&self.error, self.tried) {
            (Some(_), Some(at)) => {
                let edited = self.read.as_ref().is_some_and(|c| c.times() != self.seen);
                edited
                    || now
                        .duration_since(at)
                        .is_ok_and(|d| d >= self.rest.max(RETRY))
            }
            (Some(_), None) => false,
            (None, _) => self.read.as_ref().is_some_and(|c| c.is_stale()),
        }
    }
}

impl App {
    /// On the config page: reads it, at once.
    pub(super) fn want_settings(&mut self) {
        let free = self.config.is_some();
        // Home's config panel counts the settings of what an earlier run
        // read: a file, no Nix. It never starts a reading itself.
        if self.tab == Tab::Home {
            let c = &self.yours;
            if c.read.is_none()
                && c.tried.is_none()
                && !self.offline
                && let Some((k, at)) = self.config.as_ref().and_then(trek_core::config::kept)
            {
                self.yours.read = Some(Arc::new(k));
                self.yours.kept_at = Some(at);
            }
            return;
        }
        if self.tab != Tab::Config {
            return;
        }
        // What an earlier run read, at once, as of then.
        let c = &self.yours;
        // (Not in a test's app, which reads nothing of this machine's.)
        if c.read.is_none() && c.error.is_none() && c.tried.is_none() && !self.offline {
            let kept = self.config.as_ref().and_then(trek_core::config::kept);
            if let Some((k, at)) = kept {
                self.yours.read = Some(Arc::new(k));
                self.yours.kept_at = Some(at);
                self.rebuild_rows();
            } else if let Some(w) = self.config.as_ref().and_then(trek_core::config::written) {
                // Nothing kept: what the files say, until Nix has read them.
                self.yours.read = Some(Arc::new(w));
                self.rebuild_rows();
            }
        }
        // And read now, which replaces it.
        let c = &self.yours;
        // Nothing, or only what was kept or what the files say.
        let provisional = c.kept_at.is_some() || c.read.as_ref().is_some_and(|r| r.written_only);
        let unread = c.read.is_none() || provisional && c.tried.is_none();
        if free && unread && c.error.is_none() {
            self.read_settings();
        }
    }

    /// Reads it, or reads it again.
    pub(super) fn read_settings(&mut self) {
        let Some(config) = self.config.clone() else {
            return;
        };
        if self.yours.reading || self.offline {
            return;
        }
        self.yours.begin(SystemTime::now());
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let read = read_config(&config);
            let _ = tx.send(Msg::Settings(Box::new(read)));
        });
        self.rebuild_rows();
    }

    pub(super) fn got_settings(&mut self, r: Result<YourConfig, String>) {
        self.yours.reading = false;
        self.name_moved_selections();
        match r {
            Ok(c) => {
                self.yours.read = Some(Arc::new(c));
                self.yours.error = None;
                self.yours.kept_at = None;
            }
            Err(e) => self.yours.failed(e, SystemTime::now()),
        }
        self.rebuild_rows();
        self.select_named();
    }

    /// Called every couple of seconds: reads it again when it was edited.
    pub(super) fn watch_settings(&mut self) {
        if self.tab != Tab::Config {
            return;
        }
        if self.yours.flake.as_ref().is_some_and(|f| f.is_stale()) {
            let flake = self.config.as_ref().and_then(Flake::read);
            self.yours.flake = flake.map(Arc::new);
            self.rebuild_rows();
        }
        // On a kept reading, what an edit since touched, again: files can
        // be edited while it's on screen.
        if let Some(c) = self.yours.read.clone()
            && self.yours.kept_at.is_some()
            && let Some(edited) = trek_core::config::edited_now(&c)
            && Some(&edited) != c.edited.as_ref()
        {
            let mut c = (*c).clone();
            c.edited = Some(edited);
            self.yours.read = Some(Arc::new(c));
            self.rebuild_rows();
        }
        if self.yours.due(SystemTime::now()) {
            self.read_settings();
        }
    }

    pub fn setting(&self) -> Option<(&File, &Setting)> {
        match self.selected_row()? {
            Row::Setting(f, s, _) | Row::Idle(f, s) | Row::Item(f, s, _) => {
                self.yours.read.as_ref()?.setting(*f, *s)
            }
            Row::Bunch(f, first) => self.yours.read.as_ref()?.setting(*f, *first),
            _ => None,
        }
    }

    /// What the selected row opens and closes: its file, its name, and how
    /// many it has.
    fn fold_here(&self) -> Option<(usize, String, usize)> {
        let c = self.yours.read.as_ref()?;
        // A filter shows everything open: nothing to open or close.
        if self.filtered() {
            return None;
        }
        match *self.selected_row()? {
            Row::Bunch(f, first) => {
                let (_, n, name) = c
                    .files
                    .get(f)?
                    .groups()
                    .into_iter()
                    .find(|g| g.0 == first)?;
                Some((f, name, n))
            }
            Row::Setting(f, s, _) => {
                let (_, s) = c.setting(f, s)?;
                long_list(s).then(|| (f, s.name.clone(), s.value.items.len()))
            }
            _ => None,
        }
    }

    pub fn can_fold(&self) -> bool {
        self.fold_here().is_some()
    }

    /// The page shows a filter's rows, which are all open.
    pub fn filtered(&self) -> bool {
        !self.level().narrow.filter.trim().is_empty()
    }

    /// Whether the selected row is open, if it opens.
    pub fn is_folded_open(&self) -> Option<bool> {
        let (f, name, n) = self.fold_here()?;
        let file = self.yours.read.as_ref()?.files.get(f)?;
        Some(self.yours.is_open(file, &name, n))
    }

    /// Opens or closes the selected heading or list.
    pub(super) fn flip_fold(&mut self) {
        let Some((f, name, n)) = self.fold_here() else {
            return;
        };
        let Some(c) = self.yours.read.clone() else {
            return;
        };
        self.yours.flip(&c.files[f], &name, n);
        self.rebuild_rows();
    }

    /// ←: closes the selected heading or list when it's open; on what is
    /// under one, goes up to it. False when there is nothing of the kind.
    pub(super) fn close_fold(&mut self) -> bool {
        if self.level().view != View::Config || self.filtered() {
            return false;
        }
        if self.is_folded_open() == Some(true) {
            self.flip_fold();
            return true;
        }
        match self.up_from(self.level().selected) {
            Some(i) => {
                self.move_to(i);
                true
            }
            None => false,
        }
    }

    /// The row a row is under: a thing's list, a setting's heading.
    fn up_from(&self, at: usize) -> Option<usize> {
        let rows = &self.level().rows;
        match rows.get(at)? {
            Row::Item(f, s, _) => {
                let (f, s) = (*f, *s);
                rows[..at]
                    .iter()
                    .rposition(|r| matches!(r, Row::Setting(a, b, _) if (*a, *b) == (f, s)))
            }
            Row::Setting(_, _, said) if *said > 0 => {
                rows[..at].iter().rposition(|r| matches!(r, Row::Bunch(..)))
            }
            _ => None,
        }
    }

    /// `e`: opens every heading and list, or closes them all when they are.
    /// The cursor stays where it was, or, if that closed, goes to what it
    /// was under.
    pub(super) fn flip_all_folds(&mut self) {
        // Where it does nothing, it says where it would.
        let config = self.tabs().iter().position(|&t| t == Tab::Config);
        let not = match self.level().view == View::Config {
            true if self.yours.read.is_none() => {
                Some("nothing to open until your config is read".to_string())
            }
            true if self.filtered() => {
                Some("under a filter all that matches is open: esc clears it".into())
            }
            true if !self.yours.has_folds() => Some("nothing here opens or closes".into()),
            true => None,
            false => Some(match config {
                Some(i) => format!("e opens every heading, on the config page: {}", i + 1),
                None => "nothing here opens or closes all at once".into(),
            }),
        };
        if let Some(not) = not {
            return self.toast(not);
        }
        let at = self.level().selected;
        let mut names: Vec<String> = Vec::new();
        let mut here = Some(at);
        while let Some(i) = here {
            names.extend(self.level().rows.get(i).and_then(|r| self.row_name(r)));
            here = self.up_from(i);
        }
        self.yours.flip_all();
        self.rebuild_rows();
        let found = names.iter().find_map(|name| {
            let is = |r: &Row| self.row_name(r).as_ref() == Some(name);
            self.level().rows.iter().position(is)
        });
        if let Some(i) = found {
            self.move_to(i);
        }
    }
}

/// Why there's no config, and how to say where it is: `lead` comes
/// before the ways.
pub fn no_config_rows(why: &str, lead: &str) -> Vec<Row> {
    let [flag, setting] = crate::settings::NAME_CONFIG;
    vec![
        Row::Said(why.into()),
        Row::Note(format!("  {lead}")),
        Row::Note(format!("    {flag}")),
        Row::Note(format!("    or {setting}")),
    ]
}

/// `no_config`: why there's none, on NixOS. `ask`: there is a config, and
/// reading it takes a key press. `fold`: headings and lists may be closed;
/// a filter looks in all of them.
pub fn rows(page: &Page, no_config: &str, ask: bool, fold: bool) -> Vec<Row> {
    let mut rows = Vec::new();
    if page.read.as_ref().is_some_and(|c| c.written_only) {
        rows.push(Row::Note(match page.reading {
            true => "as your files write it · Nix is reading it…".into(),
            false => "as your files write it: Nix hasn't read it".into(),
        }));
        if !page.reading && page.error.is_none() {
            rows.push(Row::Link(Link::ReadConfig));
        }
    }
    if page.kept_at.is_some() {
        // Said when it's drawn: how long ago grows.
        rows.push(Row::Kept);
        if !page.reading && page.error.is_none() {
            rows.push(Row::Link(Link::ReadConfig));
        }
    }
    if let Some(e) = &page.error {
        rows.push(Row::Said(e.clone()));
        // While it's read again, what it says then is the next thing.
        if page.reading {
            rows.push(Row::Note(READING.into()));
        } else {
            rows.push(Row::Link(Link::ReadConfig));
        }
        rows.push(Row::Note(String::new()));
    }
    // What's odd comes first, whatever it is.
    let flake = page.flake.as_ref();
    let idle = page.read.as_ref().map(|c| c.idles()).unwrap_or_default();
    let mut odd = Vec::new();
    if let Some(f) = flake {
        let worries = f.inputs.iter().enumerate();
        odd.extend(
            worries
                .filter(|(_, i)| i.worry.is_some())
                .map(|(i, _)| Row::Worry(i)),
        );
        odd.extend((0..f.copies.len()).map(Row::Copies));
    }
    let of_flake = odd.len();
    odd.extend(idle.iter().map(|&(f, s)| Row::Idle(f, s)));
    if !odd.is_empty() {
        let n = idle.len() as u64;
        let nothing = match n {
            1 => "1 setting seems to do nothing".to_string(),
            _ => format!("{n} settings seem to do nothing"),
        };
        let note = match (of_flake, n) {
            (0, _) => nothing,
            (_, 0) => String::new(),
            _ => format!("{} to check", odd.len()),
        };
        rows.push(Row::divider("worth a look", &note));
        rows.extend(odd);
    }
    let gap = |rows: &mut Vec<Row>| {
        if !rows.is_empty() {
            rows.push(Row::Note(String::new()));
        }
    };
    if let Some(f) = flake {
        gap(&mut rows);
        let n = plural(f.inputs.len() as u64, "input", "inputs");
        rows.push(Row::divider("what your flake is made from", &n));
        rows.extend(f.problem.clone().map(Row::Said));
        rows.extend((0..f.inputs.len()).map(Row::Input));
    }
    let Some(c) = &page.read else {
        if !no_config.is_empty() {
            rows.extend(no_config_rows(no_config, "say where yours is:"));
        } else if page.reading && page.error.is_none() {
            gap(&mut rows);
            rows.push(Row::Note(READING.into()));
        } else if page.error.is_none() && ask {
            gap(&mut rows);
            rows.push(Row::Link(Link::ReadConfig));
        }
        return rows;
    };
    if let Some(p) = &c.problem {
        gap(&mut rows);
        rows.push(Row::divider("part of your config can't be read", ""));
        rows.push(Row::Said(p.clone()));
    }
    for (i, f) in c.files.iter().enumerate() {
        gap(&mut rows);
        let n = plural(f.settings.len() as u64, "setting", "settings");
        // `nixos-generate-config` wrote it, and may again.
        let generated = f.name.ends_with("hardware-configuration.nix");
        let note = match (generated, f.settings.is_empty()) {
            (_, true) => "no settings of its own".into(),
            (true, _) => format!("{n}, found by NixOS's installer"),
            _ => n,
        };
        let note = match f.home() {
            Some(who) => format!("{note}, Home Manager for {who}"),
            None => note,
        };
        rows.push(Row::divider(&f.name, &note));
        let open = |name: &str, n: usize| !fold || page.is_open(f, name, n);
        // Each setting's heading, and whether that is open: asked once a
        // heading, not once a setting (`is_open` looks through the file).
        let mut headings = vec![None; f.settings.len()];
        for (start, n, name) in f.groups() {
            let shown = open(&name, n);
            let said = name.len() + 1;
            headings[start..start + n].fill(Some((start, shown, said)));
        }
        for (s, &group) in headings.iter().enumerate() {
            if group.is_some_and(|(start, _, _)| start == s) {
                rows.push(Row::Bunch(i, s));
            }
            if group.is_some_and(|(_, shown, _)| !shown) {
                continue;
            }
            let said = group.map_or(0, |(_, _, said)| said);
            rows.push(Row::Setting(i, s, said));
            let setting = &f.settings[s];
            if long_list(setting) && open(&setting.name, setting.value.items.len()) {
                let items = setting.value.items.len();
                rows.extend((0..items).map(|k| Row::Item(i, s, k)));
                // Nix gives the first 60.
                let all: usize = setting.value.text.parse().unwrap_or(items);
                if all > items {
                    rows.push(Row::More(all - items));
                }
            }
        }
    }
    if !c.missing.is_empty() {
        gap(&mut rows);
        rows.push(Row::divider("not shown here", ""));
        let missing = c.missing.iter();
        rows.extend(missing.map(|m| Row::Note(m.describe().into())));
    }
    rows
}

/// "as it was 2 hours ago · reading it again…": worked out when drawn.
pub fn kept_note(page: &Page) -> String {
    let Some(at) = page.kept_at else {
        return String::new();
    };
    let ago = ago(now().saturating_sub(at));
    match page.reading {
        true => format!("as it was {ago} · reading it again…"),
        false => format!("as it was {ago}"),
    }
}

/// What a reading under way says.
const READING: &str = "reading your config…";

/// The width of the names.
pub fn name_width(w: usize) -> usize {
    (w * 11 / 20).clamp(26, 56)
}

/// "networking.useDHCP        off". The first `said` of its name are in the
/// heading above it. `fold`: a list that opens, and whether it is open.
/// `unsure`: not what it comes to now, so dim, with what to say of it: an
/// edit since a kept reading may have changed it ("edited since"), or it's
/// only as written, before Nix has read it ("").
pub fn row(
    t: &Theme,
    s: &Setting,
    said: usize,
    fold: Option<bool>,
    unsure: Option<&'static str>,
    w: usize,
) -> Line<'static> {
    let col = name_width(w);
    let indent = match (said > 0, fold) {
        (true, None) => "    ",
        (false, None) => "  ",
        (true, Some(open)) => {
            if open {
                "  ▾ "
            } else {
                "  ▸ "
            }
        }
        (false, Some(open)) => {
            if open {
                "▾ "
            } else {
                "▸ "
            }
        }
    };
    let col = col + 2 - indent.width();
    let last = s.parts().last().map_or("", |l| *l);
    let path = s.name.get(said..s.name.len() - last.len());
    let path = path.unwrap_or_default();
    // Why is said at the top.
    let mark = if s.idle.is_some() { "▲ " } else { "" };
    let short = match fold {
        // Its items are the rows below.
        Some(true) => s.value.count(),
        Some(false) => s.value.counted(),
        None => s.value.short(),
    };
    let short = format!("{mark}{short}");
    // A short value leaves its name more than the column: the start of a
    // long name is what tells it from the rows around it.
    let name_room = (col - 2).max(w.saturating_sub(indent.width() + short.width() + 2));
    let last = ellipsize(last, name_room);
    let path = match name_room.saturating_sub(last.width()) {
        0..4 => String::new(),
        room => trek_core::format::dotted_start(path, room),
    };
    let gap = col.saturating_sub(path.width() + last.width()).max(2);
    let room = w.saturating_sub(indent.width() + path.width() + last.width() + gap);
    let style = match s.idle {
        None if unsure.is_none() => Style::default(),
        _ => t.muted(),
    };
    // The mark in a warning's colour, as on the row up top that says why;
    // the value as the rest.
    let value = cut_words(&short, room);
    let (mark, value) = match value.strip_prefix(mark).filter(|_| !mark.is_empty()) {
        Some(rest) => (Span::styled(mark, t.warn()), rest.to_string()),
        None => (Span::raw(""), value),
    };
    // Said in full where it fits, else in a word.
    let tags: &[&str] = match (unsure, s.as_normal) {
        (Some(""), _) => &[],
        (Some("edited since"), _) => &["  edited since"],
        (Some(_), _) => &[],
        (None, true) => &["  already the default", "  default"],
        (None, false) => &[],
    };
    let tag = tags
        .iter()
        .find(|tag| value.width() + tag.width() <= room)
        .copied()
        .unwrap_or("");
    Line::from(vec![
        Span::styled(indent, t.muted()),
        Span::styled(path, t.muted()),
        Span::styled(last, t.heading()),
        Span::raw(" ".repeat(gap)),
        mark,
        Span::styled(value, style),
        Span::styled(tag, t.muted()),
    ])
}

/// "▸ programs.zsh            6 settings: enable, enableCompletion, …": a
/// heading over settings whose names start the same, which opens.
/// `all`: everything is shown open (a filter's rows).
pub fn bunch_row(
    t: &Theme,
    page: &Page,
    f: &File,
    first: usize,
    all: bool,
    w: usize,
) -> Line<'static> {
    let Some((_, n, name)) = f.groups().into_iter().find(|g| g.0 == first) else {
        return Line::default();
    };
    let open = all || page.is_open(f, &name, n);
    let col = name_width(w) + 2;
    let mark = if open { "▾ " } else { "▸ " };
    let full = name.len();
    let name = trek_core::format::dotted(&name, col.saturating_sub(4));
    let gap = col.saturating_sub(2 + name.width()).max(2);
    let count = plural(n as u64, "setting", "settings");
    let said = match open {
        true => count,
        false => {
            let rest = |s: &Setting| s.name.get(full + 1..).unwrap_or(&s.name).to_string();
            let names: Vec<String> = f.settings[first..first + n].iter().map(rest).collect();
            format!("{count}: {}", names.join(", "))
        }
    };
    let room = w.saturating_sub(2 + name.width() + gap);
    Line::from(vec![
        Span::styled(mark, t.muted()),
        Span::styled(name, t.muted()),
        Span::raw(" ".repeat(gap)),
        Span::styled(cut_words(&said, room), t.muted()),
    ])
}

/// A heading's card: what is under it.
pub fn bunch_card(t: &Theme, f: &File, first: usize, w: usize) -> Vec<CardLine<'static>> {
    let Some((_, n, name)) = f.groups().into_iter().find(|g| g.0 == first) else {
        return Vec::new();
    };
    let mut out = vec![CardLine::heading(Span::styled(name.clone(), t.heading()))];
    out.push(CardLine::from(""));
    out.push(kv(t, "in", f.name.clone()));
    out.push(kv(t, "settings", plural(n as u64, "setting", "settings")));
    out.push(CardLine::from(""));
    for s in &f.settings[first..first + n] {
        let rest = s.name.get(name.len() + 1..).unwrap_or(&s.name);
        out.push(CardLine::from(cut_words(
            &format!("{rest}  {}", s.value.short()),
            w,
        )));
    }
    out
}

/// One thing in an open list: "nautilus     51.1", under its setting.
pub fn item_row(t: &Theme, s: &Setting, k: usize, grouped: bool, w: usize) -> Line<'static> {
    let Some(item) = s.value.items.get(k) else {
        return Line::default();
    };
    let item = trek_core::roots::printable(item.trim().lines().next().unwrap_or(""));
    let indent = if grouped { "      " } else { "    " };
    let col = name_width(w) + 2 - indent.len();
    let (name, version) = trek_core::history::package(&item);
    let (name, version) = match version.is_empty() {
        true => (item.clone(), String::new()),
        false => (name, version),
    };
    let name = ellipsize(
        &name,
        col.saturating_sub(2)
            .max(w.saturating_sub(indent.len() + version.width() + 2)),
    );
    let gap = col.saturating_sub(name.width()).max(2);
    let room = w.saturating_sub(indent.len() + name.width() + gap);
    Line::from(vec![
        Span::raw(indent),
        Span::raw(name),
        Span::raw(" ".repeat(gap)),
        Span::styled(cut_words(&version, room), t.muted()),
    ])
}

/// "▲ networking.useDHCP      overruled by other.nix"
pub fn idle_row(t: &Theme, s: &Setting, w: usize) -> Line<'static> {
    let why = s.idle.as_ref().map(|i| i.short()).unwrap_or_default();
    odd_row(t, &s.name, &why, w)
}

fn odd_row(t: &Theme, name: &str, why: &str, w: usize) -> Line<'static> {
    let col = name_width(w);
    let name = trek_core::format::dotted(name, col - 4);
    let gap = (col - 2).saturating_sub(name.width());
    Line::from(vec![
        Span::styled("  ▲ ", t.warn()),
        Span::styled(name, t.heading()),
        Span::raw(" ".repeat(gap)),
        Span::styled(cut_words(why, w.saturating_sub(col + 2)), t.muted()),
    ])
}

/// "nixpkgs           nixos-unstable · 3 weeks ago"
pub fn input_row(t: &Theme, i: &Input, w: usize) -> Line<'static> {
    // In a narrow list, level with nothing: names are short, dates aren't.
    let col = if w < 60 { 20 } else { name_width(w) };
    let name = ellipsize(&i.name, col - 2);
    let gap = col.saturating_sub(name.width());
    let mut about: Vec<String> = Vec::new();
    about.extend(i.branch.clone());
    if i.pinned {
        about.push("one version, on purpose".into());
    }
    about.extend(i.date.map(|d| ago(now().saturating_sub(d))));
    if about.is_empty() {
        about.push(i.from.clone());
    }
    Line::from(vec![
        Span::raw("  "),
        Span::styled(name, t.heading()),
        Span::raw(" ".repeat(gap)),
        Span::raw(cut_words(&about.join(" · "), w.saturating_sub(col + 2))),
    ])
}

pub fn worry_row(t: &Theme, i: &Input, w: usize) -> Line<'static> {
    let why = match i.worry {
        Some(Worry::Ended) => "gets no more updates",
        _ => "hasn't been updated for a while",
    };
    odd_row(t, &i.name, why, w)
}

pub fn copies_row(t: &Theme, c: &Copies, w: usize) -> Line<'static> {
    let why = format!("{} versions of it", c.all.len());
    odd_row(t, &c.what, &why, w)
}

/// A setting, in full.
pub fn card(t: &Theme, c: &YourConfig, f: &File, s: &Setting, w: usize) -> Vec<CardLine<'static>> {
    let mut out: Vec<CardLine> = wrap(&s.name, w)
        .into_iter()
        .map(|l| CardLine::heading(Span::styled(l, t.heading())))
        .collect();
    out.push(CardLine::from(""));
    let room = w.saturating_sub(super::inspector::LABEL).max(8);
    let mut row = |label: &str, text: &str| {
        for (i, l) in wrap(text, room).into_iter().enumerate() {
            out.push(kv(t, if i == 0 { label } else { "" }, l));
        }
    };
    row("set to", &value_words(&s.value));
    if let Some(d) = c.normally(s) {
        row("normally", &d.short());
    }
    let at = s.line.map(|l| format!(", line {l}")).unwrap_or_default();
    row("in", &format!("{}{at}", f.name));
    if let Some(who) = &s.home {
        row("for", &format!("{who}, by Home Manager"));
    }
    let meaning = c.meaning(s);
    if let Some(m) = meaning {
        let others: Vec<&str> = m.set_by.iter().map(|o| o.as_str()).collect();
        let others: Vec<&str> = others
            .into_iter()
            .filter(|o| *o != f.name)
            // It may be this very setting, by the wrong name; and Nix
            // calls the file of a module that has none "flake.nix", which
            // can be this one brought in by `import`.
            .filter(|o| s.sure || (*o != "flake.nix" && !c.files.iter().any(|f| f.name == *o)))
            .collect();
        let what = match s.option.as_ref() == Some(&s.name) {
            true => "also set in",
            false => "",
        };
        if !what.is_empty() {
            for (i, o) in others.iter().take(3).enumerate() {
                row(if i == 0 { what } else { "" }, o);
            }
            if others.len() > 3 {
                row("", &format!("and {} more", others.len() - 3));
            }
        }
    }
    let mut say = |s: &str, style| {
        out.push(CardLine::from(""));
        out.extend(rich(t, s, style, w));
    };
    match &s.idle {
        Some(Idle::NotNow) => say(
            "It's inside an `if` that isn't true now, so it does nothing.",
            t.warn(),
        ),
        Some(Idle::Overruled(by)) => say(
            &format!(
                "It does nothing: {} insists more. A setting with mkForce beats one without, and \
                 any beats one with mkDefault.",
                match by.is_empty() {
                    true => "another setting".into(),
                    false => by.join(", "),
                }
            ),
            t.warn(),
        ),
        Some(Idle::Off(switch)) => say(
            &format!("{switch} is off, so this probably does nothing."),
            t.warn(),
        ),
        // Nix doesn't show what a line beats: a desktop's mkDefault, say.
        None if s.as_normal => say(
            "That's its default, unless a module you use changes that default (a desktop \
             does, for many); then this line is what keeps it so.",
            t.muted(),
        ),
        None => {}
    }
    // Of a setting that does nothing, it would be an empty boast. Under a
    // switch that's off, it may yet do something.
    let force = match s.idle {
        Some(Idle::NotNow | Idle::Overruled(_)) => None,
        _ => s.force,
    };
    match force {
        Some(n) if n < 100 => say(
            "It overrules what any other file says (mkForce).",
            t.muted(),
        ),
        Some(n) if n > 100 => say("Any other file can overrule it (mkDefault).", t.muted()),
        _ => {}
    }
    // What it's for. When only its option's is known, that's said: it's
    // about all of the option, not this part.
    let (about, whole) = match c.about(s) {
        Some(m) => (Some(m), true),
        None => (meaning, s.option.as_ref() == Some(&s.name)),
    };
    let about = about
        .map(|m| plain_text(&m.description))
        .unwrap_or_default();
    if let (false, Some(option), Some(_)) = (whole, &s.option, about.first()) {
        say(&format!("What {option} is for:"), t.muted());
    }
    for p in about {
        say(&p, t.muted());
    }
    out
}

/// One of a flake's inputs, in full.
pub fn input_card(t: &Theme, i: &Input, w: usize) -> Vec<CardLine<'static>> {
    let mut out = vec![
        CardLine::heading(Span::styled(i.name.clone(), t.heading())),
        CardLine::from(""),
    ];
    let room = w.saturating_sub(super::inspector::LABEL).max(8);
    let mut row = |label: &str, text: &str| {
        for (n, l) in wrap(text, room).into_iter().enumerate() {
            out.push(kv(t, if n == 0 { label } else { "" }, l));
        }
    };
    row("from", &i.from);
    if let Some(b) = &i.branch {
        row("branch", b);
    }
    if let Some(r) = &i.revision {
        let short: String = r.chars().take(12).collect();
        row("commit", &short);
    }
    if let Some(d) = i.date {
        row("made", &ago(now().saturating_sub(d)));
    }
    if !i.needs.is_empty() {
        let needs: Vec<String> = i
            .needs
            .iter()
            .map(|n| match &n.follows {
                Some(f) => format!("{} (your {f})", n.name),
                None => n.name.clone(),
            })
            .collect();
        row("needs", &needs.join(", "));
    }
    let mut say = |s: &str, style| {
        out.push(CardLine::from(""));
        out.extend(rich(t, s, style, w));
    };
    match i.worry {
        Some(Worry::Ended) => say(
            "That NixOS release gets no more updates, security fixes included. Time to move to \
             a newer one: page 3, \"next\", shows what that would change.",
            t.warn(),
        ),
        Some(Worry::Old) if i.pinned => say(
            "Your packages are from then, and so are their security holes. To move on, change \
             the version flake.nix gives it.",
            t.warn(),
        ),
        Some(Worry::Old) => say(
            "Your packages are from then, and so are their security holes. c has the command to \
             update it.",
            t.warn(),
        ),
        None => {}
    }
    match i.pinned {
        true => say(
            "flake.nix says which version, so updating doesn't change it.",
            t.muted(),
        ),
        false => say(
            "flake.lock keeps it at this version until you update it.",
            t.muted(),
        ),
    }
    out
}

/// Several versions of one thing.
pub fn copies_card(t: &Theme, c: &Copies, w: usize) -> Vec<CardLine<'static>> {
    let title = format!("{} versions of {}", c.all.len(), c.what);
    let mut out = vec![
        CardLine::heading(Span::styled(title, t.heading())),
        CardLine::from(""),
    ];
    for copy in &c.all {
        let who = match copy.path.as_slice() {
            [name] if *name == c.what => "yours".to_string(),
            [name] => format!("your {name}"),
            [of @ .., _] => format!("{}'s", of.join("'s ")),
            [] => String::new(),
        };
        let mut about: Vec<String> = Vec::new();
        about.extend(copy.revision.as_ref().map(|r| r.chars().take(12).collect()));
        about.extend(copy.date.map(|d| ago(now().saturating_sub(d))));
        out.push(kv(
            t,
            &ellipsize(&who, super::inspector::LABEL - 1),
            about.join(" · "),
        ));
    }
    let mut say = |s: &str, style| {
        out.push(CardLine::from(""));
        out.extend(rich(t, s, style, w));
    };
    say(
        match c.what.as_str() {
            "nixpkgs" => {
                "Each one Nix uses is another download and about 200 MiB, and makes reading \
                 your config slower."
            }
            _ => "Each one Nix uses is another download.",
        },
        t.muted(),
    );
    let lines: Vec<&String> = c.all.iter().filter_map(|c| c.instead.as_ref()).collect();
    if !lines.is_empty() {
        say("To make do with yours, add to flake.nix:", t.muted());
        out.push(CardLine::from(""));
        for l in lines {
            out.extend(wrap(l, w).into_iter().map(CardLine::from));
        }
        out.push(CardLine::from(""));
        let but = "Not always better: whoever wrote it tested it with theirs, and may offer it \
                   ready-built only that way.";
        out.extend(rich(t, but, t.muted(), w));
    }
    out
}

/// A paragraph, with what is between ** in bold.
fn rich(t: &Theme, s: &str, style: Style, w: usize) -> Vec<CardLine<'static>> {
    let marked = s.matches("**").count().is_multiple_of(2);
    let mut bold = false;
    let lines = wrap(s, w).into_iter();
    lines
        .map(|l| {
            if !marked {
                return CardLine::from(Span::styled(l, style));
            }
            let mut spans = Vec::new();
            for (i, part) in l.split("**").enumerate() {
                bold ^= i > 0;
                let style = if bold { t.heading() } else { style };
                spans.push(Span::styled(part.to_string(), style));
            }
            CardLine::from(spans)
        })
        .collect()
}

fn value_words(v: &Value) -> String {
    match v.kind.as_str() {
        "bool" => format!("{} ({})", v.short(), v.text),
        "list" if v.items.len() == 1 && v.items[0].starts_with("a ") => v.counted(),
        "list" if v.items.len() > 1 => v.counted(),
        _ => v.short(),
    }
}

/// The file the selection is in: its name, its text, and the line.
pub fn source(app: &App) -> Option<(&str, &str, Option<u32>)> {
    let flake = app.yours.flake.as_ref();
    let input = match app.selected_row() {
        Some(Row::Input(i) | Row::Worry(i)) => flake.and_then(|f| f.inputs.get(*i)?.line),
        _ => None,
    };
    let of_flake = matches!(
        app.selected_row(),
        Some(Row::Input(_) | Row::Worry(_) | Row::Copies(_))
    );
    // A thing in a list: its own line, when the file writes it out.
    let item = match app.selected_row() {
        Some(Row::Item(_, _, k)) => Some(*k),
        _ => None,
    };
    match (app.setting(), flake) {
        (Some((file, s)), _) => {
            let line = item.and_then(|k| s.item_lines.get(k).copied()).or(s.line);
            Some((file.name.as_str(), file.text.as_str(), line))
        }
        (None, Some(f)) if of_flake => Some(("flake.nix", f.text.as_str(), input)),
        _ => None,
    }
}

/// The file the selected setting is in, around it.
pub fn source_panel(f: &mut Frame, app: &App, area: Rect) {
    let t = &app.theme;
    let Some((name, text, line)) = source(app) else {
        f.render_widget(super::ui::block(t, Line::default()), area);
        return;
    };
    let title = format!(
        " {} ",
        ellipsize(name, (area.width as usize).saturating_sub(6))
    );
    let b = super::ui::block(t, Line::from(Span::styled(title, t.heading())));
    let inner = b.inner(area);
    f.render_widget(b, area);
    let lines = super::source::paint(t, text);
    let (h, w) = (inner.height as usize, inner.width as usize);
    let at = line.map_or(0, |l| l.saturating_sub(1) as usize);
    // A third of the way down, and never past either end.
    let first = at.saturating_sub(h / 3).min(lines.len().saturating_sub(h));
    let digits = lines.len().to_string().len().max(2);
    let shown = lines.into_iter().enumerate().skip(first).take(h);
    let marked = line.is_some();
    let shown = shown.map(|(i, mut line)| {
        let here = marked && i == at;
        let style = if here { t.accent() } else { t.muted() };
        line.spans
            .insert(0, Span::styled(format!("{:>digits$}  ", i + 1), style));
        if here {
            let short = w.saturating_sub(line.width());
            line.push_span(" ".repeat(short));
            line = t.select(line);
        }
        line
    });
    f.render_widget(Paragraph::new(shown.collect::<Vec<_>>()), inner);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_old_input_pinned_in_flake_nix_says_to_change_flake_nix() {
        let text = |pinned| -> String {
            let i = Input {
                name: "nixpkgs".into(),
                pinned,
                worry: Some(Worry::Old),
                ..Input::default()
            };
            let lines = input_card(&Theme::new(false, false), &i, 200);
            let lines = lines.iter().map(|l| l.line.to_string()).collect::<Vec<_>>();
            lines.join(" ")
        };
        let pinned = text(true);
        assert!(
            pinned.contains("change the version flake.nix gives it"),
            "{pinned}"
        );
        assert!(!pinned.contains("c has the command"), "{pinned}");
        assert!(!pinned.contains("until you update it"), "{pinned}");
        assert!(text(false).contains("c has the command to update it"));
    }

    #[test]
    fn copies_of_your_own_go_by_their_names() {
        let copy = |path: &[&str]| trek_core::inputs::Copy {
            path: path.iter().map(|p| p.to_string()).collect(),
            revision: None,
            date: None,
            instead: None,
        };
        let c = Copies {
            what: "nixpkgs".into(),
            all: vec![
                copy(&["nixpkgs"]),
                copy(&["unstable"]),
                copy(&["hm", "nixpkgs"]),
            ],
        };
        let lines = copies_card(&Theme::new(false, false), &c, 80);
        let text: Vec<String> = lines.iter().map(|l| l.line.to_string()).collect();
        let text = text.join("\n");
        assert!(text.contains("yours "), "{text}");
        assert!(text.contains("your unstable"), "{text}");
        assert!(text.contains("hm's"), "{text}");
    }

    #[test]
    fn a_config_that_cant_be_read_is_tried_again_now_and_then() {
        let now = SystemTime::now();
        let mut p = Page {
            read: Some(Arc::new(YourConfig::default())),
            error: Some("syntax error".into()),
            ..Page::default()
        };
        p.begin(now);
        // The error stays while it's read again.
        assert!(p.error.is_some());
        assert!(!p.due(now));
        p.reading = false;
        // Not over and over, but in a while.
        assert!(!p.due(now + Duration::from_secs(2)));
        assert!(p.due(now + RETRY));
        // Nor when it was never read.
        p.read = None;
        assert!(p.due(now + RETRY));
        // A reading that took half a minute to fail rests five.
        p.begin(now);
        p.reading = false;
        p.failed("undefined variable".into(), now + Duration::from_secs(30));
        assert!(!p.due(now + Duration::from_secs(60)));
        assert!(p.due(now + Duration::from_secs(300)));
    }

    #[test]
    fn a_config_that_cant_be_read_is_read_again_when_a_file_is_edited() {
        let dir = std::env::temp_dir().join(format!("trek-failed-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("configuration.nix");
        std::fs::write(&path, "{ }").unwrap();
        let set = |at| {
            let f = std::fs::File::options().write(true).open(&path).unwrap();
            f.set_modified(at).unwrap();
        };
        let now = SystemTime::now();
        // It carries a time still to come, and was edited since it was last
        // read whole: that's what failed, so not again until it's edited.
        set(now + Duration::from_secs(3600));
        let mut file = File::default();
        file.path = path.clone();
        let mut p = Page {
            read: Some(Arc::new(YourConfig {
                files: vec![file],
                ..YourConfig::default()
            })),
            error: Some("syntax error".into()),
            ..Page::default()
        };
        p.begin(now);
        p.reading = false;
        assert!(!p.due(now + Duration::from_secs(2)));
        set(now + Duration::from_secs(7200));
        assert!(p.due(now + Duration::from_secs(2)));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_closed_headings_names_are_cut_whole() {
        let t = Theme::new(false, false);
        let mut c = trek_core::config::sample();
        let one = c.files[0].settings[0].clone();
        let names = [
            "uid",
            "extraGroups",
            "isNormalUser",
            "home",
            "shell",
            "packages",
        ];
        c.files[0].settings = names
            .iter()
            .map(|n| Setting {
                name: format!("users.users.kristofferjensen.{n}"),
                ..one.clone()
            })
            .collect();
        let line = bunch_row(&t, &Page::default(), &c.files[0], 0, false, 56).to_string();
        let said = line.split_once("settings: ").map(|(_, s)| s).unwrap_or("");
        let said = said.trim_end().trim_end_matches('…');
        assert!(!said.is_empty(), "{line}");
        for name in said.split(", ") {
            assert!(names.contains(&name), "{name} in {line}");
        }
    }

    /// A setting that does nothing is marked ▲ in a warning's colour, as
    /// the row up top that says why marks it: not grey with its value.
    #[test]
    fn an_idle_settings_mark_is_a_warnings_colour() {
        let t = Theme::new(true, true);
        let mut c = trek_core::config::sample();
        let s = &mut c.files[0].settings[0];
        s.idle = Some(trek_core::config::Idle::NotNow);
        for w in [120, 60] {
            let line = row(&t, s, 0, None, None, w);
            let mark = line.spans.iter().find(|x| x.content.contains('▲'));
            let mark = mark.unwrap_or_else(|| panic!("{line}"));
            assert_eq!(mark.style.fg, Some(t.warn), "{w}: {line}");
            let up_top = idle_row(&t, s, w);
            let theirs = up_top
                .spans
                .iter()
                .find(|x| x.content.contains('▲'))
                .unwrap();
            assert_eq!(theirs.style.fg, mark.style.fg, "{w}");
        }
    }

    #[test]
    fn a_long_list_says_how_many_once() {
        let t = Theme::new(false, false);
        let mut c = trek_core::config::sample();
        let s = &mut c.files[0].settings[0];
        s.value = serde_json::from_value(serde_json::json!(
            {"kind": "list", "text": "62", "items": ["vim", "git"]}
        ))
        .unwrap();
        let line = row(&t, s, 0, Some(false), None, 120).to_string();
        assert!(line.contains("62 items: vim, git …"), "{line}");
        assert!(!line.contains("more"), "{line}");
        let card: Vec<String> = card(&t, &c, &c.files[0], &c.files[0].settings[0], 80)
            .iter()
            .map(|l| l.line.to_string())
            .collect();
        let card = card.join("\n");
        assert!(card.contains("62 items: vim, git …"), "{card}");
        assert!(!card.contains("more"), "{card}");
    }

    #[test]
    fn a_long_name_beside_a_short_value_says_what_tells_it_apart() {
        let t = Theme::new(true, true);
        let mut c = trek_core::config::sample();
        let s = &mut c.files[0].settings[0];
        s.name = "systemd.services.systemd-oomd.serviceConfig.WatchdogSec".into();
        let said = "systemd.services.".len();
        let line = row(&t, s, said, None, None, 48).to_string();
        assert!(
            line.contains("systemd-oomd.serviceConfig.WatchdogSec"),
            "{line}"
        );
        // Where even that doesn't fit, the start stays, cut after a dot.
        let line = row(&t, s, said, None, None, 34).to_string();
        assert!(line.contains("systemd-oomd.…WatchdogSec"), "{line}");
    }
}
