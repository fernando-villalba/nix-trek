//! Your config: what each of your files sets. Reading it is
//! `trek_core::config`'s job.

use std::sync::Arc;

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use trek_core::config::{File, Idle, Setting, Value, YourConfig, plain_text, read_config};
use trek_core::format::{ellipsize, plural};
use trek_core::installed::Config;
use unicode_width::UnicodeWidthStr;

use super::app::{App, Asked, Link, Msg, Row, Tab};
use super::help::wrap;
use super::inspector::kv;
use super::theme::Theme;

/// As far as it has been read.
#[derive(Default)]
pub struct Page {
    pub read: Option<Arc<YourConfig>>,
    pub error: Option<String>,
    pub reading: bool,
}

impl App {
    /// On the config page: reads it, unless that takes asking first.
    pub(super) fn want_settings(&mut self) {
        let free = match self.config {
            Some(Config::File) => true,
            // Asked already.
            Some(Config::Flake { .. }) => self.asked == Asked::Done,
            None => false,
        };
        let c = &self.yours;
        if self.tab == Tab::Config && free && c.read.is_none() && c.error.is_none() {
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
        self.yours.reading = true;
        self.yours.error = None;
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(Msg::Settings(Box::new(read_config(&config))));
        });
        self.rebuild_rows();
    }

    pub(super) fn got_settings(&mut self, r: Result<YourConfig, String>) {
        self.yours.reading = false;
        self.name_selections();
        match r {
            Ok(c) => {
                self.yours.read = Some(Arc::new(c));
                self.yours.error = None;
            }
            Err(e) => self.yours.error = Some(e),
        }
        self.rebuild_rows();
        self.select_named();
    }

    /// Called every couple of seconds: reads it again when it was edited.
    pub(super) fn watch_settings(&mut self) {
        let stale = |c: &Arc<YourConfig>| c.is_stale();
        // An edit can be what fixes it, too.
        if self.tab == Tab::Config
            && !self.yours.reading
            && self.yours.read.as_ref().is_some_and(stale)
        {
            self.read_settings();
        }
    }

    pub fn setting(&self) -> Option<(&File, &Setting)> {
        match self.selected_row()? {
            Row::Setting(f, s, _) | Row::Idle(f, s) => self.yours.read.as_ref()?.setting(*f, *s),
            _ => None,
        }
    }
}

/// `ask`: reading it takes a key press.
pub fn rows(page: &Page, has_config: bool, ask: bool) -> Vec<Row> {
    let mut rows = Vec::new();
    if let Some(e) = &page.error {
        rows.push(Row::Said(e.clone()));
        rows.push(Row::Link(Link::ReadConfig));
        rows.push(Row::Note(String::new()));
    }
    let Some(c) = &page.read else {
        if !has_config {
            rows.push(Row::Note("there is no NixOS config to read".into()));
        } else if page.reading {
            rows.push(Row::Note("reading your config…".into()));
        } else if page.error.is_none() && ask {
            rows.push(Row::Link(Link::ReadConfig));
        }
        return rows;
    };
    let idle = c.idles();
    if !idle.is_empty() {
        let n = plural(idle.len() as u64, "setting", "settings");
        let note = match idle.len() {
            1 => format!("{n} seems to do nothing"),
            _ => format!("{n} seem to do nothing"),
        };
        rows.push(Row::divider("worth a look", &note));
        rows.extend(idle.into_iter().map(|(f, s)| Row::Idle(f, s)));
    }
    for (i, f) in c.files.iter().enumerate() {
        if !rows.is_empty() {
            rows.push(Row::Note(String::new()));
        }
        let n = plural(f.settings.len() as u64, "setting", "settings");
        // `nixos-generate-config` wrote it, and may again.
        let generated = f.name.ends_with("hardware-configuration.nix");
        let note = match (generated, f.settings.is_empty()) {
            (_, true) => "no settings of its own".into(),
            (true, _) => format!("{n}, found by NixOS's installer"),
            _ => n,
        };
        rows.push(Row::divider(&f.name, &note));
        let groups = f.groups();
        for s in 0..f.settings.len() {
            let group = groups.iter().find(|g| (g.0..g.0 + g.1).contains(&s));
            if let Some(g) = group.filter(|g| g.0 == s) {
                rows.push(Row::Note(g.2.clone()));
            }
            let said = group.map_or(0, |g| g.2.len() + 1);
            rows.push(Row::Setting(i, s, said));
        }
    }
    rows
}

/// The width of the names.
pub fn name_width(w: usize) -> usize {
    (w * 11 / 20).clamp(26, 56)
}

/// "networking.useDHCP        off". The first `said` of its name are in the
/// heading above it.
pub fn row(t: &Theme, s: &Setting, said: usize, w: usize) -> Line<'static> {
    let col = name_width(w);
    let indent = if said > 0 { "    " } else { "  " };
    let col = col + 2 - indent.len();
    let last = s.parts().last().map_or("", |l| *l);
    let path = s.name.get(said..s.name.len() - last.len());
    let path = path.unwrap_or_default();
    let last = ellipsize(last, col - 2);
    let path = match (col - 2).saturating_sub(last.width()) {
        0..4 => String::new(),
        room => ellipsize(path, room),
    };
    let gap = col.saturating_sub(path.width() + last.width());
    let room = w.saturating_sub(col + indent.len());
    let style = match s.idle {
        None => Style::default(),
        Some(_) => t.muted(),
    };
    let mut value = cut(&s.value.short(), room);
    if s.idle.is_some() {
        // Why is said at the top.
        let tag = format!("▲ {value}");
        value = cut(&tag, room);
    }
    let tag = if s.as_normal { "  as normal" } else { "" };
    let tag = match value.width() + tag.width() <= room {
        true => tag,
        false => "",
    };
    Line::from(vec![
        Span::raw(indent),
        Span::styled(path, t.muted()),
        Span::styled(last, t.heading()),
        Span::raw(" ".repeat(gap)),
        Span::styled(value, style),
        Span::styled(tag, t.muted()),
    ])
}

/// "▲ networking.useDHCP      overruled by other.nix"
pub fn idle_row(t: &Theme, s: &Setting, w: usize) -> Line<'static> {
    let col = name_width(w);
    let name = ellipsize(&s.name, col - 4);
    let gap = col - 2 - name.width();
    let why = s.idle.as_ref().map(|i| i.short()).unwrap_or_default();
    Line::from(vec![
        Span::styled("  ▲ ", t.warn()),
        Span::styled(name, t.heading()),
        Span::raw(" ".repeat(gap)),
        Span::styled(cut(&why, w.saturating_sub(col + 2)), t.muted()),
    ])
}

/// As much as fits, from the start.
fn cut(s: &str, w: usize) -> String {
    if s.width() <= w {
        return s.to_string();
    }
    let mut out = String::new();
    for c in s.chars() {
        if out.width() + unicode_width::UnicodeWidthChar::width(c).unwrap_or(0) + 1 > w {
            break;
        }
        out.push(c);
    }
    format!("{}…", out.trim_end_matches([' ', ',']))
}

/// A setting, in full.
pub fn card(t: &Theme, c: &YourConfig, f: &File, s: &Setting, w: usize) -> Vec<Line<'static>> {
    let mut out: Vec<Line> = wrap(&s.name, w)
        .into_iter()
        .map(|l| Line::from(Span::styled(l, t.heading())))
        .collect();
    out.push(Line::from(""));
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
    let meaning = c.meaning(s);
    if let Some(m) = meaning {
        let others: Vec<&str> = m.set_by.iter().map(|o| o.as_str()).collect();
        let others: Vec<&str> = others.into_iter().filter(|o| *o != f.name).collect();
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
        out.push(Line::from(""));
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
                by.join(", ")
            ),
            t.warn(),
        ),
        Some(Idle::Off(switch)) => say(
            &format!("{switch} is off, so this probably does nothing."),
            t.warn(),
        ),
        None if s.as_normal => say(
            "That's what it is normally, so you may not need this line.",
            t.muted(),
        ),
        None => {}
    }
    match s.force {
        Some(n) if n < 100 => say(
            "It overrules what any other file says (mkForce).",
            t.muted(),
        ),
        Some(n) if n > 100 => say("Any other file can overrule it (mkDefault).", t.muted()),
        _ => {}
    }
    for p in meaning
        .map(|m| plain_text(&m.description))
        .unwrap_or_default()
    {
        say(&p, t.muted());
    }
    out
}

/// A paragraph, with what is between ** in bold.
fn rich(t: &Theme, s: &str, style: Style, w: usize) -> Vec<Line<'static>> {
    let marked = s.matches("**").count().is_multiple_of(2);
    let mut bold = false;
    let lines = wrap(s, w).into_iter();
    lines
        .map(|l| {
            if !marked {
                return Line::from(Span::styled(l, style));
            }
            let mut spans = Vec::new();
            for (i, part) in l.split("**").enumerate() {
                bold ^= i > 0;
                let style = if bold { t.heading() } else { style };
                spans.push(Span::styled(part.to_string(), style));
            }
            Line::from(spans)
        })
        .collect()
}

fn value_words(v: &Value) -> String {
    match v.kind.as_str() {
        "bool" => format!("{} ({})", v.short(), v.text),
        "list" if v.items.len() > 1 => format!("{} things: {}", v.text, v.short()),
        _ => v.short(),
    }
}

/// The file the selected setting is in, around it.
pub fn source_panel(f: &mut Frame, app: &App, area: Rect) {
    let t = &app.theme;
    let Some((file, s)) = app.setting() else {
        f.render_widget(super::ui::block(t, Line::default()), area);
        return;
    };
    let title = format!(" {} ", ellipsize(&file.name, area.width as usize - 6));
    let b = super::ui::block(t, Line::from(Span::styled(title, t.heading())));
    let inner = b.inner(area);
    f.render_widget(b, area);
    let lines = super::source::paint(t, &file.text);
    let (h, w) = (inner.height as usize, inner.width as usize);
    let at = s.line.map_or(0, |l| l.saturating_sub(1) as usize);
    // A third of the way down, and never past either end.
    let first = at.saturating_sub(h / 3).min(lines.len().saturating_sub(h));
    let digits = lines.len().to_string().len().max(2);
    let shown = lines.into_iter().enumerate().skip(first).take(h);
    let shown = shown.map(|(i, mut line)| {
        let here = s.line.is_some() && i == at;
        let style = if here { t.accent() } else { t.muted() };
        line.spans
            .insert(0, Span::styled(format!("{:>digits$}  ", i + 1), style));
        if here {
            let short = w.saturating_sub(line.width());
            line.push_span(" ".repeat(short));
            line = line.patch_style(t.selected());
        }
        line
    });
    f.render_widget(Paragraph::new(shown.collect::<Vec<_>>()), inner);
}
