//! The `:` line: the command line's verbs, typed in the app, open the page
//! that answers them (`:why ripgrep` is the why page `w` would open on
//! ripgrep). Nothing runs: it's a way to a page by its name, so what's
//! learnt in one face works in the other.

use super::app::{App, Tab, View};
use super::theme::Theme;
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Clear, Paragraph};
use trek_core::report::Resolved;
use unicode_width::UnicodeWidthStr;

/// What's being typed after `:`, and which suggestion is picked.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Prompt {
    pub text: String,
    pub pick: usize,
    /// ↑↓ chose a suggestion: Enter takes it, as Tab would, then goes.
    pub chosen: bool,
    /// What fits the text, worked out once a key, not once a frame.
    pub found: Vec<Suggestion>,
}

/// What a verb takes after it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Takes {
    Nothing,
    /// A store path or a name, as the command line takes them.
    Path,
    /// Words, as typed.
    Words,
    /// Two generations of the system (`6 7`), or one and the one in use.
    Generations,
    /// A theme's name.
    Theme,
}

#[derive(Debug, Clone, Copy)]
enum Does {
    Why,
    Needs,
    Closure,
    Build,
    Find,
    Compare,
    Cleanup,
    Roots,
    Preview,
    Tab(Tab),
    Help,
    Theme,
    Quit,
}

struct Verb {
    name: &'static str,
    /// Other words for it: `q` is `quit`, as in vim.
    also: &'static [&'static str],
    takes: Takes,
    does: Does,
    says: &'static str,
}

/// The command line's verbs, where the app has a page for them, and the
/// app's own pages by name. In the order they're offered.
const VERBS: &[Verb] = &[
    Verb {
        name: "why",
        also: &["impact"],
        takes: Takes::Path,
        does: Does::Why,
        says: "why it is here, and what keeps it",
    },
    Verb {
        name: "needs",
        also: &[],
        takes: Takes::Path,
        does: Does::Needs,
        says: "what it needs directly",
    },
    Verb {
        name: "closure",
        also: &[],
        takes: Takes::Path,
        does: Does::Closure,
        says: "everything it needs, at every level",
    },
    Verb {
        name: "build",
        also: &[],
        takes: Takes::Path,
        does: Does::Build,
        says: "what building it takes",
    },
    Verb {
        name: "find",
        also: &["search"],
        takes: Takes::Words,
        does: Does::Find,
        says: "search your store and all of nixpkgs",
    },
    Verb {
        name: "compare",
        also: &[],
        takes: Takes::Generations,
        does: Does::Compare,
        says: "what changed between two generations",
    },
    Verb {
        name: "cleanup",
        also: &["clean"],
        takes: Takes::Nothing,
        does: Does::Cleanup,
        says: "what a cleanup would delete (it asks first)",
    },
    Verb {
        name: "roots",
        also: &[],
        takes: Takes::Nothing,
        does: Does::Roots,
        says: "every GC root, with what it frees alone",
    },
    Verb {
        name: "preview",
        also: &[],
        takes: Takes::Nothing,
        does: Does::Preview,
        says: "what an update would change",
    },
    Verb {
        name: "home",
        also: &["status"],
        takes: Takes::Nothing,
        does: Does::Tab(Tab::Home),
        says: "the store at a glance",
    },
    Verb {
        name: "installed",
        also: &[],
        takes: Takes::Nothing,
        does: Does::Tab(Tab::Installed),
        says: "what is installed, and who asked for it",
    },
    Verb {
        name: "generations",
        also: &[],
        takes: Takes::Nothing,
        does: Does::Tab(Tab::Generations),
        says: "each profile's generations",
    },
    Verb {
        name: "space",
        also: &["paths"],
        takes: Takes::Nothing,
        does: Does::Tab(Tab::Space),
        says: "where the space goes",
    },
    Verb {
        name: "config",
        also: &[],
        takes: Takes::Nothing,
        does: Does::Tab(Tab::Config),
        says: "what each file of your config sets",
    },
    Verb {
        name: "theme",
        also: &[],
        takes: Takes::Theme,
        does: Does::Theme,
        says: "the colours, for now (Tab lists them)",
    },
    Verb {
        name: "help",
        also: &[],
        takes: Takes::Nothing,
        does: Does::Help,
        says: "every key",
    },
    Verb {
        name: "quit",
        also: &["q"],
        takes: Takes::Nothing,
        does: Does::Quit,
        says: "leave nix-trek",
    },
];

/// How many suggestions show above the line.
const SHOWN: usize = 6;

/// What a word means as a verb: its name or another word for it, else
/// the one verb it begins (`:wh ripgrep`); several it begins, which.
enum Meant {
    One(&'static Verb),
    Several(Vec<&'static str>),
    None,
}

/// A suggestion: what Tab puts on the line, and what it's shown as.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Suggestion {
    pub text: String,
    pub shown: String,
    pub says: String,
}

impl App {
    pub fn start_prompt(&mut self) {
        self.prompt = Some(Prompt::default());
        self.refresh_prompt();
    }

    /// The verbs this machine has a page for: no config page off NixOS.
    fn verbs_here(&self) -> impl Iterator<Item = &'static Verb> + '_ {
        let tabs = self.tabs();
        VERBS.iter().filter(move |v| match v.does {
            Does::Tab(t) => tabs.contains(&t),
            _ => true,
        })
    }

    fn verb(&self, word: &str) -> Meant {
        let words = |v: &Verb| {
            std::iter::once(v.name)
                .chain(v.also.iter().copied())
                .collect::<Vec<_>>()
        };
        if let Some(v) = self.verbs_here().find(|v| words(v).contains(&word)) {
            return Meant::One(v);
        }
        let starts: Vec<&'static Verb> = self
            .verbs_here()
            .filter(|v| !word.is_empty() && words(v).iter().any(|w| w.starts_with(word)))
            .collect();
        match starts.as_slice() {
            [] => Meant::None,
            [one] => Meant::One(one),
            all => Meant::Several(all.iter().map(|v| v.name).collect()),
        }
    }

    /// Works out what fits the line again, after it changed.
    fn refresh_prompt(&mut self) {
        let found = self.suggestions();
        if let Some(p) = &mut self.prompt {
            p.found = found;
            p.pick = p.pick.min(p.found.len().saturating_sub(1));
        }
    }

    /// What fits what's typed: verbs, then for a verb that takes a path the
    /// store's names, live and biggest first; for `compare`, generations.
    pub fn suggestions(&self) -> Vec<Suggestion> {
        let Some(p) = &self.prompt else { return vec![] };
        let text = p.text.trim_start();
        let Some((word, rest)) = text.split_once(' ') else {
            return self
                .verbs_here()
                .filter(|v| {
                    v.name.starts_with(text)
                        || v.also
                            .iter()
                            .any(|a| a.starts_with(text) && !text.is_empty())
                })
                .map(|v| Suggestion {
                    // A space after one that takes something, to type it.
                    text: match v.takes {
                        Takes::Nothing => v.name.to_string(),
                        _ => format!("{} ", v.name),
                    },
                    shown: v.name.to_string(),
                    says: v.says.to_string(),
                })
                .collect();
        };
        let Meant::One(v) = self.verb(word) else {
            return vec![];
        };
        let rest = rest.trim_start();
        match v.takes {
            // The word being typed: after `why systemd --depends-on `, what
            // it depends on, the rest kept.
            Takes::Path => {
                let why = matches!(v.does, Does::Why);
                // After a whole name and a space: the flag that asks why it
                // needs something, where it goes.
                let first = rest.trim();
                if why
                    && rest.ends_with(' ')
                    && first.split_whitespace().count() == 1
                    && !first.starts_with('-')
                {
                    return vec![Suggestion {
                        text: format!("{} {first} --depends-on ", v.name),
                        shown: "--depends-on …".into(),
                        says: "why it needs something: the route from it".into(),
                    }];
                }
                let (before, last) = match rest.rsplit_once(' ') {
                    Some((b, l)) if why && b.contains("--depends-on") => (format!("{b} "), l),
                    _ => (String::new(), rest),
                };
                // A name after the flag and a space: the line is whole.
                let after = before.split_once("--depends-on").map(|(_, t)| t.trim());
                if last.starts_with('-')
                    || (last.is_empty() && after.is_some_and(|t| !t.is_empty()))
                {
                    return vec![];
                }
                // After the flag, only what the start needs: nothing else
                // can be the answer.
                let among = self.needed_by(&before);
                self.names_like_among(last, among.as_deref())
                    .into_iter()
                    .map(|(name, says)| Suggestion {
                        text: format!("{} {before}{name}", v.name),
                        shown: name,
                        says,
                    })
                    .collect()
            }
            Takes::Generations => self
                .system_generations(rest)
                .into_iter()
                .map(|(n, says)| Suggestion {
                    text: format!("{} {}", v.name, n),
                    shown: n,
                    says,
                })
                .collect(),
            Takes::Theme => {
                let dir = crate::settings::themes_dir();
                crate::tui::theme::names(dir.as_deref())
                    .into_iter()
                    .filter(|n| n.starts_with(rest))
                    .map(|n| Suggestion {
                        text: format!("{} {n}", v.name),
                        says: crate::tui::theme::made_for(&n, dir.as_deref()).to_string(),
                        shown: n,
                    })
                    .collect()
            }
            Takes::Words | Takes::Nothing => vec![],
        }
    }

    /// What the path named before `--depends-on` in `before` needs, by
    /// number: where the name after it can be. `None` when there's no
    /// such path, or the start comes after the flag.
    fn needed_by(&self, before: &str) -> Option<Vec<bool>> {
        let d = self.data.as_ref()?;
        let (start, _) = before.split_once("--depends-on")?;
        let start = start.trim();
        if start.is_empty() {
            return None;
        }
        let Resolved::Found { path, .. } = trek_core::report::resolve(d, start) else {
            return None;
        };
        Some(trek_core::report::needed_by(d, path))
    }

    /// The store's names beginning `typed` (without hashes; a name several
    /// paths share once), live first, then the biggest, with their size.
    /// With `among`, only the paths it says (by number).
    fn names_like_among(&self, typed: &str, among: Option<&[bool]>) -> Vec<(String, String)> {
        let Some(d) = &self.data else { return vec![] };
        let s = &d.snapshot;
        // Per key, over every path: no copy of a name unless it fits.
        let fits = |name: &str| {
            name.len() >= typed.len()
                && name.as_bytes()[..typed.len()].eq_ignore_ascii_case(typed.as_bytes())
        };
        let mut found: std::collections::HashMap<&str, (bool, u64)> =
            std::collections::HashMap::new();
        for i in 0..s.len() as u32 {
            let name = trek_core::store::name_of(s.base_name(i));
            let left_out = among.is_some_and(|a| !a[i as usize]);
            if left_out || !fits(name) || name.ends_with(".drv") {
                continue;
            }
            let live = d.analysis.mask[i as usize] != 0;
            let size = s.nar_size[i as usize];
            let e = found.entry(name).or_insert((live, size));
            *e = (e.0 || live, e.1.max(size));
        }
        let mut all: Vec<_> = found.into_iter().collect();
        let order = |a: &(&str, (bool, u64)), b: &(&str, (bool, u64))| {
            (b.1.0, b.1.1, a.0).cmp(&(a.1.0, a.1.1, b.0))
        };
        // The first few in order; the rest needn't be.
        if all.len() > SHOWN {
            all.select_nth_unstable_by(SHOWN, order);
            all.truncate(SHOWN);
        }
        all.sort_by(order);
        all.into_iter()
            .take(SHOWN)
            .map(|(name, (live, size))| {
                let says = trek_core::format::bytes(size);
                (
                    name.to_string(),
                    if live {
                        says
                    } else {
                        format!("{says}, garbage")
                    },
                )
            })
            .collect()
    }

    /// The system's generations whose number begins `typed`, newest first.
    fn system_generations(&self, typed: &str) -> Vec<(String, String)> {
        let last = typed
            .split_whitespace()
            .last()
            .filter(|_| !typed.ends_with(' '))
            .unwrap_or("");
        let before = typed.strip_suffix(last).unwrap_or("").trim_end();
        let Some(p) = trek_core::compare::find_profile(&self.history, None) else {
            return vec![];
        };
        p.generations
            .iter()
            .filter(|g| g.number.to_string().starts_with(last))
            .take(SHOWN)
            .map(|g| {
                let n = match before {
                    "" => g.number.to_string(),
                    b => format!("{b} {}", g.number),
                };
                let says = match (g.current, g.booted) {
                    (true, _) => "in use".to_string(),
                    (_, true) => "booted".to_string(),
                    _ => String::new(),
                };
                (n, says)
            })
            .collect()
    }

    /// The key pressed while the line is open.
    pub fn prompt_key(&mut self, code: ratatui::crossterm::event::KeyCode) {
        self.prompt_key_only(code);
        self.preview_theme();
    }

    /// While `:theme`'s suggestions are open, the app in the theme picked
    /// among them, so moving through them shows each, as a theme picker
    /// does: a theme is seen to be judged. Closing the line any way but
    /// taking one (Esc, or rubbing it out) puts back the theme before.
    fn preview_theme(&mut self) {
        // Once one is picked or a name begun: `:theme ` alone doesn't
        // turn the app into the first suggestion's theme.
        let picked = self.prompt.as_ref().and_then(|p| {
            let typed = p.text.strip_prefix("theme ")?;
            let s = p.found.get(p.pick)?;
            let name = s.text.strip_prefix("theme ")?.trim();
            let begun = p.chosen || !typed.trim().is_empty();
            (begun && !name.is_empty()).then(|| name.to_string())
        });
        let dir = crate::settings::themes_dir();
        let theme = picked.and_then(|n| crate::tui::theme::resolve(&n, dir.as_deref()).ok());
        match theme {
            Some(p) => {
                self.theme_before.get_or_insert(self.theme);
                self.theme = super::theme::Theme::of(&p, self.theme.color, self.theme.truecolor);
            }
            // None picked, or one that can't be read: the theme before.
            None => {
                if let Some(before) = self.theme_before.take() {
                    self.theme = before;
                }
            }
        }
    }

    fn prompt_key_only(&mut self, code: ratatui::crossterm::event::KeyCode) {
        use ratatui::crossterm::event::KeyCode;
        let Some(p) = &mut self.prompt else { return };
        let n = p.found.len();
        match code {
            KeyCode::Esc => self.prompt = None,
            KeyCode::Enter => {
                // A theme shown is the one taken: what's seen, not what's
                // typed (`:theme gruvbox` shows gruvbox-dark).
                if p.chosen || self.theme_before.is_some() {
                    self.take_suggestion();
                    // A verb that takes something: still to type it.
                    if self.prompt.as_ref().is_some_and(|p| p.text.ends_with(' ')) {
                        return self.refresh_prompt();
                    }
                }
                self.run_prompt();
            }
            KeyCode::Tab | KeyCode::Right => {
                self.take_suggestion();
                self.refresh_prompt();
            }
            KeyCode::Down => {
                p.pick = (p.pick + 1).min(n.saturating_sub(1));
                p.chosen = n > 0;
            }
            KeyCode::Up => {
                p.pick = p.pick.saturating_sub(1);
                p.chosen = n > 0;
            }
            KeyCode::Backspace => {
                if p.text.pop().is_none() {
                    // Rubbed out to nothing, as vim: closed.
                    self.prompt = None;
                } else {
                    (p.pick, p.chosen) = (0, false);
                    self.refresh_prompt();
                }
            }
            KeyCode::Char(c) => {
                p.text.push(c);
                (p.pick, p.chosen) = (0, false);
                self.refresh_prompt();
            }
            _ => {}
        }
    }

    /// Typed text pasted in: its first line, without control characters.
    pub fn prompt_paste(&mut self, text: &str) {
        let Some(p) = &mut self.prompt else { return };
        let line = text.lines().next().unwrap_or_default();
        p.text.extend(line.chars().filter(|c| !c.is_control()));
        (p.pick, p.chosen) = (0, false);
        self.refresh_prompt();
        self.preview_theme();
    }

    /// The suggestion picked, on the line in place of what was typed.
    fn take_suggestion(&mut self) {
        let Some(p) = &mut self.prompt else { return };
        if let Some(s) = p.found.get(p.pick) {
            p.text = s.text.clone();
            (p.pick, p.chosen) = (0, false);
        }
    }

    /// Opens what the line asks for, or says why it can't.
    fn run_prompt(&mut self) {
        let Some(p) = self.prompt.take() else { return };
        let text = p.text.trim();
        if text.is_empty() {
            return;
        }
        if self.data.is_none() {
            return self.toast("still reading the store: in a moment".into());
        }
        let (word, rest) = text.split_once(' ').unwrap_or((text, ""));
        let rest = rest.trim();
        let v = match self.verb(word) {
            Meant::One(v) => v,
            Meant::Several(all) => {
                return self.toast(format!(":{word} could be :{}", all.join(", :")));
            }
            Meant::None => return self.toast(format!("no :{word}: : lists them, ? has every key")),
        };
        let example = |what: &str| {
            format!(
                ":{} needs {what}: :{} {}",
                v.name,
                v.name,
                match v.takes {
                    Takes::Generations => "6 7",
                    Takes::Words => "pg_isready",
                    _ => "ripgrep",
                }
            )
        };
        if v.takes == Takes::Nothing && !rest.is_empty() {
            return self.toast(format!(":{} takes nothing after it", v.name));
        }
        match v.does {
            Does::Why | Does::Needs | Does::Closure | Does::Build => {
                // `why A --depends-on B`, as the command line takes it: B
                // alone is from every root, the why page; from A, the why
                // page from it, as `W` opens it.
                let words: Vec<&str> = rest.split_whitespace().collect();
                let flag = words
                    .iter()
                    .position(|w| *w == "--depends-on" || w.starts_with("--depends-on="));
                let mut rest = rest;
                if let Some(at) = flag {
                    if !matches!(v.does, Does::Why) {
                        return self.toast(
                            "--depends-on goes with :why: :why systemd --depends-on openssl".into(),
                        );
                    }
                    let (on, taken) = match words[at].strip_prefix("--depends-on=") {
                        Some(on) => (Some(on).filter(|o| !o.is_empty()), 1),
                        None => (words.get(at + 1).copied(), 2),
                    };
                    let Some(on) = on else {
                        return self.toast(
                            "--depends-on needs what it depends on: :why systemd --depends-on openssl"
                                .into(),
                        );
                    };
                    let from: Vec<&str> = (words.iter().enumerate())
                        .filter(|(i, _)| *i < at || *i >= at + taken)
                        .map(|(_, w)| *w)
                        .collect();
                    // From a path: the why page from it, as `W` opens it.
                    if !from.is_empty() {
                        let Some(base) = self.resolve_for_prompt(&from.join(" ")) else {
                            return;
                        };
                        let Some(d) = self.data.clone() else { return };
                        let Some(a) = d.snapshot.lookup(&base) else {
                            return;
                        };
                        // The name after it means what that needs.
                        let b = match trek_core::report::resolve_needed_by(&d, on, a) {
                            Resolved::Found { path, .. } => path,
                            Resolved::Ambiguous(ids) => {
                                return self.toast(format!(
                                    "{} paths are called {on}: give its store path",
                                    ids.len()
                                ));
                            }
                            Resolved::NotFound => {
                                return self.toast(format!("nothing in the store is called {on}"));
                            }
                        };
                        return self.why_from(&d, a, b);
                    }
                    rest = on;
                }
                if rest.is_empty() {
                    return self.toast(example("a name or a store path"));
                }
                let Some(base) = self.resolve_for_prompt(rest) else {
                    return;
                };
                let view = match v.does {
                    Does::Why => View::Why(base),
                    Does::Needs => View::Needs(base),
                    Does::Closure => View::NeedsAll(base),
                    _ => View::Build(base, false),
                };
                if self.level().view != view {
                    self.push(view);
                }
            }
            Does::Find => {
                self.want_list();
                let view = View::Search(rest.to_string());
                if self.level().view != view {
                    self.push(view);
                }
            }
            Does::Compare => self.compare_named(rest),
            Does::Cleanup => self.clean_up(),
            Does::Roots => self.push(View::AllRoots),
            Does::Preview => self.open_next(),
            Does::Tab(t) => self.switch_tab(t),
            Does::Help => self.help = Some(super::help::Help::default()),
            Does::Theme => self.use_theme(rest),
            Does::Quit => self.quit = true,
        }
    }

    /// `:theme <name>`: the colours from now on, for this run; the setting
    /// that keeps them is said, as nix-trek doesn't write the config file.
    fn use_theme(&mut self, name: &str) {
        let dir = crate::settings::themes_dir();
        if name.is_empty() {
            let all = crate::tui::theme::names(dir.as_deref()).join(", ");
            return self.toast(format!(":theme takes one of {all}"));
        }
        match crate::tui::theme::resolve(name, dir.as_deref()) {
            Ok(p) => {
                // The app's own: everything it draws, it draws in this.
                self.theme = super::theme::Theme::of(&p, self.theme.color, self.theme.truecolor);
                // Taken: no preview to put back.
                self.theme_before = None;
                self.rebuild_rows();
                let file = crate::settings::config_file()
                    .map_or("the config file".into(), |f| f.display().to_string());
                self.toast(format!(
                    "theme {name}, for now: theme = \"{name}\" in {file} keeps it (unless --theme or NIX_TREK_THEME says otherwise)"
                ));
            }
            Err(e) => self.toast(e),
        }
    }

    /// The path a name means, as the command line takes it. Several of one
    /// name: the search, to pick; none: said so.
    fn resolve_for_prompt(&mut self, q: &str) -> Option<String> {
        let d = self.data.clone()?;
        match trek_core::report::resolve(&d, q) {
            Resolved::Found { path, .. } => Some(d.snapshot.base_name(path).to_string()),
            Resolved::Ambiguous(ids) => {
                // To pick among the store's: nixpkgs' list isn't asked for.
                self.read_list();
                self.push(View::Search(q.to_string()));
                self.toast(format!("{} paths are called {q}: pick one", ids.len()));
                None
            }
            Resolved::NotFound => {
                self.toast(format!(
                    "nothing in the store is called {q}: s searches nixpkgs too"
                ));
                None
            }
        }
    }

    /// `:compare 6 7`, or `:compare 6` with the one in use, of the system.
    fn compare_named(&mut self, rest: &str) {
        let numbers: Vec<u32> = rest
            .split_whitespace()
            .filter_map(|w| w.parse().ok())
            .collect();
        let words = rest.split_whitespace().count();
        if numbers.is_empty() || numbers.len() > 2 || numbers.len() != words {
            return self.toast(":compare needs one or two generations: :compare 6 7".into());
        }
        let Some(p) = trek_core::compare::find_profile(&self.history, None) else {
            return self.toast("no generations of the system to compare".into());
        };
        let a = numbers[0];
        let Some(b) = numbers.get(1).copied().or(p.current().map(|g| g.number)) else {
            return self.toast("say which two: it isn't known which is in use".into());
        };
        if let Some(e) = trek_core::compare::not_two(p, a, b) {
            return self.toast(e);
        }
        if trek_core::compare::Pair::new(p, a, b).is_none() {
            let all: Vec<String> = p.generations.iter().map(|g| g.number.to_string()).collect();
            return self.toast(format!("{} has {}", p.name, all.join(", ")));
        }
        let view = View::Compare(p.path.clone(), a.min(b), a.max(b));
        if self.level().view != view {
            self.work_out(&view);
            self.push(view);
        }
    }
}

/// The line in place of the key bar, and its suggestions above it.
/// Draws the line and what fits it; gives back where the line and each
/// suggestion are, to be clicked.
pub fn draw(f: &mut Frame, app: &App, t: &Theme, keys: Rect) -> Vec<(Rect, super::app::Hit)> {
    let Some(p) = &app.prompt else { return vec![] };
    let line = Line::from(vec![
        Span::styled(":", t.accent()),
        Span::styled(p.text.clone(), t.heading()),
        Span::styled("█", t.accent()),
    ]);
    f.render_widget(Clear, keys);
    f.render_widget(Paragraph::new(line), keys);
    let all = &p.found;
    let mut hits = vec![(keys, super::app::Hit::Over)];
    if all.is_empty() {
        return hits;
    }
    // Six at a time, moving with the one picked; as wide as all of them,
    // so it doesn't change as it moves.
    let first = p.pick.saturating_sub(SHOWN - 1);
    let shown: Vec<&Suggestion> = all.iter().skip(first).take(SHOWN).collect();
    let name_w = all
        .iter()
        .map(|s| s.shown.width())
        .max()
        .unwrap_or(0)
        .min(40);
    let says_w = all.iter().map(|s| s.says.width()).max().unwrap_or(0);
    // A box of its own, as the command menu: over the page, not of it.
    let inner_w = (name_w + 2 + says_w).max(24);
    let w = (inner_w + 4).min(keys.width as usize);
    let h = shown.len() as u16 + 2;
    let area = Rect {
        x: keys.x,
        y: keys.y.saturating_sub(h),
        width: w as u16,
        height: h,
    };
    f.render_widget(Clear, area);
    let mut b = super::ui::block(t, Line::from(Span::styled(" go to ", t.muted())));
    // More than fit: where the one picked is, as a list says it.
    if all.len() > SHOWN {
        let at = format!(" {}/{} ", p.pick + 1, all.len());
        b = b.title_bottom(Line::from(Span::styled(at, t.muted())).right_aligned());
    }
    let inner = b.inner(area);
    f.render_widget(b, area);
    let room = inner.width as usize;
    let lines: Vec<Line> = shown
        .iter()
        .enumerate()
        .map(|(i, s)| {
            let name = trek_core::format::ellipsize(&s.shown, name_w);
            // By columns, not characters: a wide one takes two.
            let name = format!("{name}{}", " ".repeat(name_w.saturating_sub(name.width())));
            let says = trek_core::format::cut_words(&s.says, room.saturating_sub(name_w + 2));
            let used = name_w + 2 + says.width();
            let spans = vec![
                Span::styled(name, t.heading()),
                Span::styled(format!("  {says}"), t.muted()),
                Span::raw(" ".repeat(room.saturating_sub(used))),
            ];
            match first + i == p.pick {
                true => Line::from(spans).style(t.selected()),
                false => Line::from(spans),
            }
        })
        .collect();
    f.render_widget(Paragraph::new(lines), inner);
    hits.push((area, super::app::Hit::Over));
    for i in 0..shown.len() {
        let at = Rect {
            y: inner.y + i as u16,
            height: 1,
            ..inner
        };
        hits.push((at, super::app::Hit::Suggestion(first + i)));
    }
    hits
}
