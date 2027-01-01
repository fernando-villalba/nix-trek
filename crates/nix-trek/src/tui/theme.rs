//! Semantic colour tokens. Colour encodes state, never decoration: kept,
//! shared, garbage, current and warning each have one colour; everything else
//! is text, muted text, or a border.
//!
//! Which colour each is comes from a theme: a file in `themes/` (built in)
//! or in the user's `themes/` folder beside the config file, a line a
//! colour. Adding one is adding a file, its line in `BUILT_IN`, and its
//! name to `--help` and the setting's help; the tests check each of these,
//! and every theme's contrast.

use std::sync::RwLock;

use ratatui::style::{Color, Modifier, Style};

#[derive(Debug, Clone, Copy)]
pub struct Theme {
    pub color: bool,
    /// Drawn in true colour, not the 256.
    pub truecolor: bool,
    pub live: Color,
    pub shared: Color,
    pub garbage: Color,
    pub current: Color,
    pub warn: Color,
    pub muted: Color,
    pub border: Color,
    pub accent: Color,
    pub select_bg: Color,
    /// Muted text on the selection: `muted` there would be the faintest
    /// text on screen, on the very row being looked at.
    pub select_muted: Color,
    pub text: Color,
    /// Text on an accent background.
    pub on_accent: Color,
    /// The background the app paints under everything, which faded colours
    /// go toward; `Reset` for the terminal's own (the `terminal` theme).
    pub background: Color,
    /// Its red, green and blue, with or without true colour: what a
    /// 256-colour shade is worked out toward. `None` for the terminal's own.
    pub background_rgb: Option<(u8, u8, u8)>,
    /// The map's boxes: each state, strong (the biggest) and faint.
    pub map: [Color; 6],
    /// Words on a map box and on home's bars.
    pub ink: Color,
    /// The box the selection is in, when it isn't its own.
    pub within: Color,
    /// What's too small to draw, under a group's boxes; words on it.
    pub folded: Color,
    pub folded_ink: Color,
    /// Words on what the cursor isn't about.
    pub faded_ink: Color,
    /// Words on home's generation bars.
    pub bar_ink: Color,
}

/// The built-in themes, by name: each a file in `themes/`.
/// nix-trek's own first, then well-loved palettes, dark then light.
pub const BUILT_IN: [(&str, &str); 13] = [
    ("classic", include_str!("../../themes/classic.toml")),
    (
        "classic-light",
        include_str!("../../themes/classic-light.toml"),
    ),
    ("colorblind", include_str!("../../themes/colorblind.toml")),
    ("terminal", include_str!("../../themes/terminal.toml")),
    (
        "catppuccin-mocha",
        include_str!("../../themes/catppuccin-mocha.toml"),
    ),
    ("tokyo-night", include_str!("../../themes/tokyo-night.toml")),
    ("dracula", include_str!("../../themes/dracula.toml")),
    (
        "gruvbox-dark",
        include_str!("../../themes/gruvbox-dark.toml"),
    ),
    ("github-dark", include_str!("../../themes/github-dark.toml")),
    ("kanagawa", include_str!("../../themes/kanagawa.toml")),
    (
        "catppuccin-latte",
        include_str!("../../themes/catppuccin-latte.toml"),
    ),
    (
        "gruvbox-light",
        include_str!("../../themes/gruvbox-light.toml"),
    ),
    (
        "github-light",
        include_str!("../../themes/github-light.toml"),
    ),
];

/// Every colour a theme gives, in its file's words, in `Palette`'s order.
pub const KEYS: [&str; 25] = [
    "background",
    "text",
    "muted",
    "border",
    "accent",
    "on_accent",
    "select_bg",
    "select_muted",
    "kept",
    "shared",
    "garbage",
    "current",
    "warn",
    "map_kept",
    "map_kept_faint",
    "map_shared",
    "map_shared_faint",
    "map_garbage",
    "map_garbage_faint",
    "ink",
    "within",
    "folded",
    "folded_ink",
    "faded_ink",
    "bar_ink",
];

/// One colour of a theme.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Paint {
    /// True colour, and which of the 256 to use without it: the nearest
    /// unless the theme chose one.
    Rgb(u8, u8, u8, Option<u8>),
    /// One of the terminal's own colours, as its theme has it.
    Named(Color),
}

impl Paint {
    fn parse(v: &str) -> Option<Paint> {
        let mut words = v.split_whitespace();
        let first = words.next()?;
        let pick = match words.next() {
            Some(n) => Some(n.parse().ok()?),
            None => None,
        };
        if words.next().is_some() {
            return None;
        }
        if let Some(hex) = first.strip_prefix('#') {
            if hex.len() != 6 || !hex.is_ascii() {
                return None;
            }
            let byte = |i: usize| u8::from_str_radix(&hex[i..i + 2], 16).ok();
            return Some(Paint::Rgb(byte(0)?, byte(2)?, byte(4)?, pick));
        }
        if pick.is_some() {
            return None;
        }
        let named = match first {
            "default" => Color::Reset,
            "black" => Color::Black,
            "red" => Color::Red,
            "green" => Color::Green,
            "yellow" => Color::Yellow,
            "blue" => Color::Blue,
            "magenta" => Color::Magenta,
            "cyan" => Color::Cyan,
            "white" => Color::Gray,
            "bright-black" => Color::DarkGray,
            "bright-red" => Color::LightRed,
            "bright-green" => Color::LightGreen,
            "bright-yellow" => Color::LightYellow,
            "bright-blue" => Color::LightBlue,
            "bright-magenta" => Color::LightMagenta,
            "bright-cyan" => Color::LightCyan,
            "bright-white" => Color::White,
            _ => return None,
        };
        Some(Paint::Named(named))
    }

    /// As the terminal is told it: true colour, else one of the 256.
    fn color(self, truecolor: bool) -> Color {
        match self {
            Paint::Rgb(r, g, b, _) if truecolor => Color::Rgb(r, g, b),
            Paint::Rgb(r, g, b, pick) => Color::Indexed(pick.unwrap_or_else(|| nearest(r, g, b))),
            Paint::Named(c) => c,
        }
    }

    /// Its red, green and blue, when the theme says them.
    pub fn rgb(self) -> Option<(u8, u8, u8)> {
        match self {
            Paint::Rgb(r, g, b, _) => Some((r, g, b)),
            Paint::Named(_) => None,
        }
    }
}

/// The 256-colour palette's colour nearest to one: of its 6x6x6 cube or
/// its greys, as a terminal without true colour would draw it.
pub fn nearest(r: u8, g: u8, b: u8) -> u8 {
    let (lr, lg, lb) = (level(r), level(g), level(b));
    let cube = (LEVELS[lr], LEVELS[lg], LEVELS[lb]);
    let grey_at = ((r as i32 + g as i32 + b as i32) / 3 - 3).clamp(0, 233) / 10;
    let grey = 8 + 10 * grey_at.min(23);
    let far = |(x, y, z): (i32, i32, i32)| {
        (x - r as i32).pow(2) + (y - g as i32).pow(2) + (z - b as i32).pow(2)
    };
    match far((grey, grey, grey)) < far(cube) {
        true => (232 + grey_at.min(23)) as u8,
        false => (16 + 36 * lr + 6 * lg + lb) as u8,
    }
}

/// The levels of each part in the 256's 6x6x6 cube (16 to 231).
const LEVELS: [i32; 6] = [0, 95, 135, 175, 215, 255];

/// The cube's level nearest a part's value.
fn level(v: u8) -> usize {
    (0..6)
        .min_by_key(|&l| (LEVELS[l] - v as i32).abs())
        .unwrap_or(0)
}

/// The cube's colour nearest a colour (never a grey of the ramp, so two
/// shades of one hue stay that hue).
fn cube(r: u8, g: u8, b: u8) -> u8 {
    (16 + 36 * level(r) + 6 * level(g) + level(b)) as u8
}

/// A colour of the cube, as red, green and blue.
fn of_cube(i: u8) -> Option<(u8, u8, u8)> {
    let n = i.checked_sub(16).filter(|&n| n < 216)? as usize;
    let l = |x: usize| LEVELS[x] as u8;
    Some((l(n / 36), l(n / 6 % 6), l(n % 6)))
}

/// `a` taken toward `b` by `k`: 0 is `a`, 1 is `b`.
pub fn mix(a: (u8, u8, u8), b: (u8, u8, u8), k: f64) -> (u8, u8, u8) {
    let m = |p: u8, q: u8| (p as f64 * (1.0 - k) + q as f64 * k) as u8;
    (m(a.0, b.0), m(a.1, b.1), m(a.2, b.2))
}

/// An sRGB part (0 to 1) as linear light.
pub fn linear(c: f64) -> f64 {
    match c <= 0.04045 {
        true => c / 12.92,
        false => ((c + 0.055) / 1.055).powf(2.4),
    }
}

/// How bright an sRGB colour is to the eye (its luminance, Y: 0 to 1),
/// of parts 0 to 1.
pub fn luminance(r: f64, g: f64, b: f64) -> f64 {
    0.2126 * linear(r) + 0.7152 * linear(g) + 0.0722 * linear(b)
}

/// A theme as read from its file: a colour for each of `KEYS`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Palette {
    pub name: String,
    /// Made for a light background.
    pub light: bool,
    pub paints: [Paint; KEYS.len()],
}

impl Palette {
    /// A theme's file, a `key = "value"` line each (`#` starts a comment),
    /// or what's wrong with it, by line.
    pub fn parse(name: &str, text: &str) -> Result<Palette, String> {
        let mut found: [Option<Paint>; KEYS.len()] = [None; KEYS.len()];
        let mut light = None;
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        for (n, line) in text.lines().enumerate() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let at = |what: &str| format!("theme {name}, line {}: {what}", n + 1);
            let (key, value) = line
                .split_once('=')
                .ok_or_else(|| at("not key = \"value\""))?;
            let (key, value) = (key.trim(), value.trim());
            // As the config file beside it reads its values: quoted, with
            // a comment after if you like.
            if !value.starts_with(['"', '\'']) {
                return Err(at("the value needs quotes"));
            }
            let value = crate::settings::parse_value(value).map_err(|e| at(&e))?;
            let value = value.as_str();
            if key == "light" {
                if light.is_some() {
                    return Err(at("`light` is set twice"));
                }
                light = Some(match value {
                    "true" => true,
                    "false" => false,
                    _ => return Err(at("light is \"true\" or \"false\"")),
                });
                continue;
            }
            let Some(i) = KEYS.iter().position(|k| *k == key) else {
                return Err(at(&format!(
                    "no colour called `{key}` (they're {}, and light)",
                    KEYS.join(", ")
                )));
            };
            if found[i].is_some() {
                return Err(at(&format!("`{key}` is set twice")));
            }
            let paint = Paint::parse(value).ok_or_else(|| {
                at(&format!("`{value}`: a colour is \"#rrggbb\", \"#rrggbb 115\" or a terminal colour's name"))
            })?;
            found[i] = Some(paint);
        }
        let missing: Vec<&str> = (KEYS.iter().zip(&found))
            .filter(|(_, p)| p.is_none())
            .map(|(k, _)| *k)
            .collect();
        if !missing.is_empty() {
            return Err(format!("theme {name} has no {}", missing.join(", ")));
        }
        Ok(Palette {
            name: name.to_string(),
            light: light.unwrap_or(false),
            paints: found.map(|p| p.expect("none missing")),
        })
    }

    /// A built-in theme, by its name.
    pub fn built_in(name: &str) -> Option<Palette> {
        let (_, text) = BUILT_IN.iter().find(|(n, _)| *n == name)?;
        Some(Palette::parse(name, text).expect("the built-in themes are tested"))
    }

    /// Its colour of `key`.
    pub fn paint(&self, key: &str) -> Paint {
        let i = KEYS.iter().position(|k| *k == key).expect("one of KEYS");
        self.paints[i]
    }

    /// It has a background of its own, which the app paints; without
    /// one (`terminal`), the terminal's shows.
    pub fn has_background(&self) -> bool {
        self.paint("background").rgb().is_some()
    }

    /// Every colour its own, none the terminal's: all a picture can draw.
    pub fn all_its_own(&self) -> bool {
        self.paints.iter().all(|p| p.rgb().is_some())
    }
}

/// The theme this run uses: classic until `choose` says otherwise.
static CHOSEN: RwLock<Option<Palette>> = RwLock::new(None);

/// This run's theme, for every face to draw in.
pub fn choose(p: Palette) {
    *CHOSEN.write().unwrap_or_else(|e| e.into_inner()) = Some(p);
    *MADE.write().unwrap_or_else(|e| e.into_inner()) = [None, None];
}

/// This run's theme, made once for each of the 256 and true colour: the
/// text CLI asks for it a word at a time.
static MADE: RwLock<[Option<Theme>; 2]> = RwLock::new([None, None]);

/// This run's theme, in colour, for the CLI's text.
pub fn chosen_theme(truecolor: bool) -> Theme {
    // A test's own theme isn't made once for all.
    #[cfg(test)]
    if HELD.with(|h| h.borrow().is_some()) {
        return Theme::of(&chosen(), true, truecolor);
    }
    let i = truecolor as usize;
    if let Some(t) = MADE.read().unwrap_or_else(|e| e.into_inner())[i] {
        return t;
    }
    let t = Theme::of(&chosen(), true, truecolor);
    MADE.write().unwrap_or_else(|e| e.into_inner())[i] = Some(t);
    t
}

#[cfg(test)]
thread_local! {
    /// A test's own theme: tests run side by side, and `choose` is for
    /// every thread.
    static HELD: std::cell::RefCell<Option<Palette>> = const { std::cell::RefCell::new(None) };
}

/// A test's theme, on its own thread, until what's returned is dropped.
#[cfg(test)]
pub fn hold(p: Palette) -> impl Drop {
    struct Held;
    impl Drop for Held {
        fn drop(&mut self) {
            HELD.with(|h| *h.borrow_mut() = None);
        }
    }
    HELD.with(|h| *h.borrow_mut() = Some(p));
    Held
}

/// This run's theme.
pub fn chosen() -> Palette {
    #[cfg(test)]
    if let Some(p) = HELD.with(|h| h.borrow().clone()) {
        return p;
    }
    if let Some(p) = CHOSEN.read().unwrap_or_else(|e| e.into_inner()).as_ref() {
        return p.clone();
    }
    // Before a run has chosen one (the tests): classic, whose colours
    // their expected output is in.
    let dark = Palette::built_in("classic").expect("classic is built in");
    choose(dark.clone());
    dark
}

/// What the terminal said of itself, when it was asked at the start.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Said {
    /// Its background is light; `None` when it didn't say.
    pub light: Option<bool>,
    /// It draws true colour: it took a 24-bit colour and gave it back.
    pub truecolor: bool,
}

static SAID: std::sync::OnceLock<Said> = std::sync::OnceLock::new();

/// Asks the terminal, once: later, what it said then. Before the app
/// reads keys, as the answers come in as keys.
pub fn ask_terminal() -> Said {
    *SAID.get_or_init(|| terminal_says().unwrap_or_default())
}

/// What the terminal said, if it was asked; nothing otherwise.
pub fn said() -> Said {
    SAID.get().copied().unwrap_or_default()
}

/// The theme a setting names: `auto` (light or dark as the terminal said
/// its background is; dark when it didn't), a built-in one, or the
/// user's own, a file of that name in `user`. What's wrong otherwise.
pub fn resolve(name: &str, user: Option<&std::path::Path>) -> Result<Palette, String> {
    if name == "auto" {
        let pick = if said().light == Some(true) {
            "github-light"
        } else {
            "github-dark"
        };
        return Ok(Palette::built_in(pick).expect("built in"));
    }
    if let Some(p) = Palette::built_in(name) {
        return Ok(p);
    }
    let mine = |n: &str| user.map(|d| d.join(format!("{n}.toml")));
    if let Some(file) = mine(name).filter(|f| f.is_file()) {
        let text = std::fs::read_to_string(&file)
            .map_err(|e| format!("couldn't read {}: {e}", file.display()))?;
        return Palette::parse(name, &text);
    }
    Err(format!(
        "no theme called `{name}`: it's one of {}",
        names(user).join(", ")
    ))
}

/// What a theme is for, in a few words: a dark terminal or a light one,
/// or any (its background is the terminal's).
pub fn made_for(name: &str, user: Option<&std::path::Path>) -> &'static str {
    if name == "auto" {
        return "dark or light, as the terminal is";
    }
    match resolve(name, user) {
        Ok(p) if !p.has_background() => "the terminal's own colours",
        Ok(p) if p.light => "light",
        Ok(_) => "dark",
        Err(_) => "can't be read",
    }
}

/// Every theme there is: `auto`, the built-in ones, then the user's own.
pub fn names(user: Option<&std::path::Path>) -> Vec<String> {
    let mut all: Vec<String> = std::iter::once("auto")
        .chain(BUILT_IN.iter().map(|(n, _)| *n))
        .map(String::from)
        .collect();
    let mut mine: Vec<String> = user
        .and_then(|d| std::fs::read_dir(d).ok())
        .into_iter()
        .flatten()
        .filter_map(|e| {
            let e = e.ok()?;
            if !e.path().is_file() {
                return None;
            }
            let n = e.file_name().into_string().ok()?;
            n.strip_suffix(".toml").map(String::from)
        })
        .filter(|n| !all.contains(n))
        .collect();
    mine.sort();
    all.extend(mine);
    all
}

/// What nix-trek asks the terminal, in one go (`BACKGROUND_Q`,
/// `TRUECOLOR_Q`, `ATTRIBUTES_Q`): its background (OSC 11,
/// ended by BEL, which every terminal ends its answer to properly), then
/// to give back a 24-bit colour it's set (DECRQSS), which it can only if
/// it draws true colour, then its device attributes (DA1), which every
/// terminal answers, last: that answer ends the wait, with no timeout
/// for a question a terminal doesn't answer.
const BACKGROUND_Q: &[u8] = b"\x1b]11;?\x07";
/// The true-colour part, attributes reset first (a bold left on by the
/// shell would come back in the answer), and after.
const TRUECOLOR_Q: &[u8] = b"\x1b[0m\x1b[48;2;1;2;3m\x1bP$qm\x1b\\\x1b[0m";
const ATTRIBUTES_Q: &[u8] = b"\x1b[c";

/// Asks the terminal through `/dev/tty`: only when it's there, nix-trek
/// is in its foreground, and the terminal is one that can take the
/// question (`asks`). Not Terminal.app about true colour: it prints that
/// question (Vim won't send it there either).
fn terminal_says() -> Option<Said> {
    use std::os::fd::AsRawFd;
    let var = |k: &str| std::env::var(k).unwrap_or_default();
    let tmux = !var("TMUX").is_empty();
    if !asks(&var("TERM"), tmux, !var("STY").is_empty() && !tmux) {
        return None;
    }
    let ask_truecolor = var("TERM_PROGRAM") != "Apple_Terminal";
    let tty = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open("/dev/tty")
        .ok()?;
    // Only in the terminal's foreground: from the background (`&`),
    // changing its settings would stop nix-trek (SIGTTOU).
    // SAFETY: plain calls on an open descriptor and this process.
    if unsafe { libc::tcgetpgrp(tty.as_raw_fd()) != libc::getpgrp() } {
        return None;
    }
    ask(tty, ask_truecolor)
}

/// Whether a terminal (its `TERM`) can take the question. Not GNU
/// screen (`screen`: it set `$STY`, whatever `TERM` it gives), which
/// answers the attributes before it passes the background on, so that
/// answer would come after, as keys (tmux, which also calls itself
/// `screen`, answers in order); not the Linux console or Emacs'
/// terminal, which know neither question and could print some of it.
fn asks(term: &str, tmux: bool, screen: bool) -> bool {
    let screen = screen || term.starts_with("screen") && !tmux;
    !(screen || term == "linux" || term == "dumb" || term.starts_with("eterm") || term.is_empty())
}

/// `terminal_says`' question and its answers, on a terminal. At most a
/// second: only a terminal that answers nothing takes it (a slow link's
/// answers come well within it).
fn ask(mut tty: std::fs::File, ask_truecolor: bool) -> Option<Said> {
    use std::io::{Read, Write};
    use std::os::fd::AsRawFd;
    let fd = tty.as_raw_fd();
    // SAFETY: a zeroed termios is a valid place for the current settings.
    let mut was: libc::termios = unsafe { std::mem::zeroed() };
    // SAFETY: fd is the open terminal; `was` has room for its settings.
    if unsafe { libc::tcgetattr(fd, &mut was) } != 0 {
        return None;
    }
    // Ctrl-C (or Ctrl-\, Ctrl-Z) while it waits would leave the terminal
    // without echo: they're ignored while it waits, so none can end it
    // with the terminal's settings changed.
    const STOPS: [libc::c_int; 3] = [libc::SIGINT, libc::SIGQUIT, libc::SIGTSTP];
    // SAFETY: setting signals to be ignored, and (below) as they were.
    let handlers = STOPS.map(|s| unsafe { libc::signal(s, libc::SIG_IGN) });
    let mut raw = was;
    raw.c_lflag &= !(libc::ICANON | libc::ECHO);
    // A read waits at most a tenth of a second for what's coming, by the
    // terminal's own timer: macOS's poll() doesn't work on terminals.
    raw.c_cc[libc::VMIN] = 0;
    raw.c_cc[libc::VTIME] = 1;
    // SAFETY: as above, with settings made from the terminal's own.
    unsafe { libc::tcsetattr(fd, libc::TCSANOW, &raw) };
    let mut question = BACKGROUND_Q.to_vec();
    if ask_truecolor {
        question.extend_from_slice(TRUECOLOR_Q);
    }
    question.extend_from_slice(ATTRIBUTES_Q);
    let asked = tty.write_all(&question).and_then(|()| tty.flush());
    let mut said = Vec::new();
    let end = std::time::Instant::now() + std::time::Duration::from_secs(1);
    while asked.is_ok() && std::time::Instant::now() < end && !answered(&said) {
        let mut buf = [0u8; 256];
        match tty.read(&mut buf) {
            Ok(n) => said.extend_from_slice(&buf[..n]),
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(_) => break,
        }
    }
    // An answer not all in by the deadline would come later, as keys or
    // into the shell: what has come of it is thrown away, and a little
    // more time given for the rest, then that too.
    if !answered(&said) {
        std::thread::sleep(std::time::Duration::from_millis(100));
        // SAFETY: the open terminal.
        unsafe { libc::tcflush(fd, libc::TCIFLUSH) };
    }
    // SAFETY: the terminal's settings as they were, and the signals.
    unsafe {
        libc::tcsetattr(fd, libc::TCSANOW, &was);
        for (s, h) in STOPS.iter().zip(handlers) {
            libc::signal(*s, h);
        }
    }
    Some(heard(&String::from_utf8_lossy(&said)))
}

/// What the terminal's answers say.
fn heard(said: &str) -> Said {
    Said {
        light: background_light(said),
        truecolor: gave_back_truecolor(said),
    }
}

/// The device attributes' answer (`ESC [ ? … c`) has come: the last one.
fn answered(said: &[u8]) -> bool {
    let s = String::from_utf8_lossy(said);
    s.rfind("\x1b[?").is_some_and(|i| s[i..].contains('c'))
}

/// From the terminal's answers: whether its background is light, as the
/// eye sees it (CIE L* over 50, of the linear colour; a plain sum of the
/// values calls mid greys wrong); `None` without one. In every form
/// terminals give it: `rgb:R/G/B` of one to four hex digits each,
/// urxvt's `rgba:R/G/B/A`, and `#rgb` to `#rrrrggggbbbb`.
fn background_light(said: &str) -> Option<bool> {
    let (_, rest) = said.split_once("]11;")?;
    let end = rest.find(['\x1b', '\x07']).unwrap_or(rest.len());
    let value = &rest[..end];
    let hex = |h: &str| -> Option<f64> {
        if h.is_empty() || h.len() > 4 {
            return None;
        }
        let v = u32::from_str_radix(h, 16).ok()? as f64;
        Some(v / ((1u32 << (4 * h.len())) - 1) as f64)
    };
    let parts: Vec<f64> =
        if let Some(v) = value.strip_prefix("rgba:").or(value.strip_prefix("rgb:")) {
            v.split('/').take(3).map(hex).collect::<Option<_>>()?
        } else {
            let v = value.strip_prefix('#')?;
            let n = v.len() / 3;
            if n == 0 || v.len() % 3 != 0 || !v.is_char_boundary(n) || !v.is_char_boundary(2 * n) {
                return None;
            }
            [&v[..n], &v[n..2 * n], &v[2 * n..]]
                .into_iter()
                .map(hex)
                .collect::<Option<_>>()?
        };
    let [r, g, b] = parts[..] else { return None };
    // L* = 116 Y^(1/3) - 16 is 50 where Y is 0.1842.
    Some(luminance(r, g, b) > 0.1842)
}

/// From the terminal's answers: it gave back the 24-bit colour it was
/// set (`ESC P 1 $ r 48:2::1:2:3 m`, in any of the forms: `;` or `:`, with
/// or without a colour space, xterm's reset first, `0` or `1` for valid
/// as the two readings of the manual have it); one that rounds it to its
/// 256 doesn't, nor one that refuses (an empty answer).
fn gave_back_truecolor(said: &str) -> bool {
    let Some((_, rest)) = said.split_once("$r") else {
        return false;
    };
    let Some(end) = rest.find('m') else {
        return false;
    };
    let n: Vec<&str> = rest[..end]
        .split([';', ':'])
        .filter(|p| !p.is_empty())
        .collect();
    n.windows(2).any(|w| w == ["48", "2"]) && n.ends_with(&["1", "2", "3"])
}

impl Theme {
    /// This run's theme (`chosen`).
    pub fn new(color: bool, truecolor: bool) -> Theme {
        Theme::of(&chosen(), color, truecolor)
    }

    pub fn of(p: &Palette, color: bool, truecolor: bool) -> Theme {
        let c = |key: &str| p.paint(key).color(truecolor);
        Theme {
            color,
            truecolor,
            live: c("kept"),
            shared: c("shared"),
            garbage: c("garbage"),
            current: c("current"),
            warn: c("warn"),
            muted: c("muted"),
            border: c("border"),
            accent: c("accent"),
            select_bg: c("select_bg"),
            select_muted: c("select_muted"),
            text: c("text"),
            on_accent: c("on_accent"),
            background: c("background"),
            background_rgb: p.paint("background").rgb(),
            map: [
                c("map_kept"),
                c("map_kept_faint"),
                c("map_shared"),
                c("map_shared_faint"),
                c("map_garbage"),
                c("map_garbage_faint"),
            ],
            ink: c("ink"),
            within: c("within"),
            folded: c("folded"),
            folded_ink: c("folded_ink"),
            faded_ink: c("faded_ink"),
            bar_ink: c("bar_ink"),
        }
    }

    /// `a` taken toward the background by `k` (0 to 1), in true colour or
    /// the 256's cube (as the cube has it); else, or with the terminal's
    /// own background, `a` as it is.
    pub fn toward_background(&self, a: Color, k: f64) -> Color {
        let Some(bg) = self.background_rgb else {
            return a;
        };
        match a {
            Color::Rgb(r, g, b) => {
                let (r, g, b) = mix((r, g, b), bg, k);
                Color::Rgb(r, g, b)
            }
            // Without true colour, the same shade as the cube has it.
            Color::Indexed(i) => match of_cube(i) {
                Some(c) => {
                    let (r, g, b) = mix(c, bg, k);
                    Color::Indexed(cube(r, g, b))
                }
                None => a,
            },
            _ => a,
        }
    }

    fn fg(&self, c: Color) -> Style {
        if self.color {
            Style::new().fg(c)
        } else {
            Style::new()
        }
    }

    pub fn live(&self) -> Style {
        self.fg(self.live)
    }
    pub fn shared(&self) -> Style {
        self.fg(self.shared)
    }
    pub fn garbage(&self) -> Style {
        self.fg(self.garbage)
    }
    pub fn current(&self) -> Style {
        self.fg(self.current).add_modifier(Modifier::BOLD)
    }
    pub fn warn(&self) -> Style {
        self.fg(self.warn).add_modifier(Modifier::BOLD)
    }
    pub fn muted(&self) -> Style {
        if self.color {
            Style::new().fg(self.muted)
        } else {
            Style::new().add_modifier(Modifier::DIM)
        }
    }
    pub fn border(&self) -> Style {
        if self.color {
            Style::new().fg(self.border)
        } else {
            Style::new().add_modifier(Modifier::DIM)
        }
    }
    /// Plain text, in its own colour where there is colour.
    pub fn text(&self) -> Style {
        self.fg(self.text)
    }
    pub fn heading(&self) -> Style {
        // Its own colour: in a panel's title it would take the border's.
        self.fg(self.text).add_modifier(Modifier::BOLD)
    }
    /// The page you are on, in the header.
    pub fn pill(&self) -> Style {
        if self.color {
            Style::new()
                .fg(self.on_accent)
                .bg(self.accent)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::new().add_modifier(Modifier::REVERSED)
        }
    }
    pub fn accent(&self) -> Style {
        self.fg(self.accent).add_modifier(Modifier::BOLD)
    }
    pub fn selected(&self) -> Style {
        if self.color {
            Style::new().bg(self.select_bg).add_modifier(Modifier::BOLD)
        } else {
            Style::new().add_modifier(Modifier::REVERSED)
        }
    }

    /// A list's row as selected: its muted words lighter, to stay readable
    /// on the selection's background.
    pub fn select<'a>(&self, mut line: ratatui::text::Line<'a>) -> ratatui::text::Line<'a> {
        if self.color {
            for s in &mut line.spans {
                if s.style.fg == Some(self.muted) {
                    s.style.fg = Some(self.select_muted);
                }
            }
        }
        line.patch_style(self.selected())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::text::{Line, Span};

    /// Every built-in theme, parsed.
    fn every_theme() -> Vec<Palette> {
        BUILT_IN
            .iter()
            .map(|(n, _)| Palette::built_in(n).unwrap())
            .collect()
    }

    /// An sRGB part, 0 to 255, as linear light.
    fn lin(c: u8) -> f64 {
        linear(c as f64 / 255.0)
    }

    /// WCAG's contrast ratio: 1 (none) to 21.
    fn contrast(a: (u8, u8, u8), b: (u8, u8, u8)) -> f64 {
        let y = |(r, g, b): (u8, u8, u8)| {
            luminance(r as f64 / 255.0, g as f64 / 255.0, b as f64 / 255.0)
        };
        let (x, y) = (y(a), y(b));
        (x.max(y) + 0.05) / (x.min(y) + 0.05)
    }

    /// CIE Lab, of sRGB (D65).
    fn lab((r, g, b): (u8, u8, u8)) -> (f64, f64, f64) {
        let (r, g, b) = (lin(r), lin(g), lin(b));
        let x = (0.4124 * r + 0.3576 * g + 0.1805 * b) / 0.95047;
        let y = 0.2126 * r + 0.7152 * g + 0.0722 * b;
        let z = (0.0193 * r + 0.1192 * g + 0.9505 * b) / 1.08883;
        let f = |t: f64| {
            if t > 0.008856 {
                t.cbrt()
            } else {
                7.787 * t + 16.0 / 116.0
            }
        };
        (
            116.0 * f(y) - 16.0,
            500.0 * (f(x) - f(y)),
            200.0 * (f(y) - f(z)),
        )
    }

    /// How far apart two colours look (CIE76).
    fn apart(a: (u8, u8, u8), b: (u8, u8, u8)) -> f64 {
        let (p, q) = (lab(a), lab(b));
        ((p.0 - q.0).powi(2) + (p.1 - q.1).powi(2) + (p.2 - q.2).powi(2)).sqrt()
    }

    /// A colour as someone with no green (deuteranopia) or no red
    /// (protanopia) cones sees it: Machado, Oliveira and Fernandes (2009),
    /// at full severity, in linear RGB.
    fn as_seen_without(cone: char, (r, g, b): (u8, u8, u8)) -> (u8, u8, u8) {
        let back = |c: f64| {
            let c = c.clamp(0.0, 1.0);
            let s = if c <= 0.0031308 {
                12.92 * c
            } else {
                1.055 * c.powf(1.0 / 2.4) - 0.055
            };
            (s * 255.0).round() as u8
        };
        let m = match cone {
            'd' => [
                [0.367322, 0.860646, -0.227968],
                [0.280085, 0.672501, 0.047413],
                [-0.011820, 0.042940, 0.968881],
            ],
            _ => [
                [0.152286, 1.052583, -0.204868],
                [0.114503, 0.786281, 0.099216],
                [-0.003882, -0.048116, 1.051998],
            ],
        };
        let v = [lin(r), lin(g), lin(b)];
        let row = |i: usize| back(m[i][0] * v[0] + m[i][1] * v[1] + m[i][2] * v[2]);
        (row(0), row(1), row(2))
    }

    fn rgb(p: &Palette, key: &str) -> Option<(u8, u8, u8)> {
        p.paint(key).rgb()
    }

    /// Every file in themes/ is built in, and every built-in one is a file
    /// there: a new theme is a file and its line in `BUILT_IN`.
    #[test]
    fn every_theme_file_is_built_in() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("themes");
        let files = std::fs::read_dir(&dir).expect("themes/ is read");
        let mut on_disk: Vec<String> = files
            .filter_map(|e| {
                e.ok()?
                    .file_name()
                    .into_string()
                    .ok()?
                    .strip_suffix(".toml")
                    .map(String::from)
            })
            .collect();
        on_disk.sort();
        let mut built: Vec<String> = BUILT_IN.iter().map(|(n, _)| n.to_string()).collect();
        built.sort();
        assert_eq!(on_disk, built);
    }

    /// Words read on what they're drawn on, in every theme that says its
    /// colours (the `terminal` one's are the terminal's to choose).
    #[test]
    fn every_theme_is_readable() {
        for p in every_theme() {
            let Some(bg) = rgb(&p, "background") else {
                continue;
            };
            let on = |fg: &str, back: (u8, u8, u8), least: f64| {
                let c = contrast(rgb(&p, fg).unwrap(), back);
                assert!(
                    c >= least,
                    "{}: {fg} on its background is {c:.2}, under {least}",
                    p.name
                );
            };
            on("text", bg, 7.0);
            on("muted", bg, 3.0);
            for state in ["kept", "shared", "garbage", "current", "warn", "accent"] {
                on(state, bg, 3.0);
            }
            let sel = rgb(&p, "select_bg").unwrap();
            on("text", sel, 4.5);
            on("select_muted", sel, 3.0);
            on("on_accent", rgb(&p, "accent").unwrap(), 4.5);
            on("folded_ink", rgb(&p, "folded").unwrap(), 4.5);
            for shade in KEYS.iter().filter(|k| k.starts_with("map_")) {
                on("ink", rgb(&p, shade).unwrap(), 3.0);
            }
            on("ink", rgb(&p, "within").unwrap(), 3.0);
            // A box the cursor isn't about: dim, but its words still read.
            let t = Theme::of(&p, true, true);
            for &c in &t.map {
                let Color::Rgb(r, g, b) = t.toward_background(c, 0.66) else {
                    panic!("{}: true colour", p.name)
                };
                on("faded_ink", (r, g, b), 2.3);
            }
            // Home's bars: the running one's and what's new, taken toward
            // the background as far as their rows take them.
            for c in [t.current, t.accent] {
                for k in [0.38, 0.70] {
                    let Color::Rgb(r, g, b) = t.toward_background(c, k) else {
                        panic!("{}: true colour", p.name)
                    };
                    on("bar_ink", (r, g, b), 3.0);
                }
            }
        }
    }

    /// Each state looks unlike the others, in words and on the map; in
    /// the colour-blind theme, also as red-green colour blindness sees it.
    #[test]
    fn every_theme_tells_its_states_apart() {
        for p in every_theme() {
            let all = |keys: &[&str],
                       least: f64,
                       seen: &dyn Fn((u8, u8, u8)) -> (u8, u8, u8),
                       how: &str| {
                for (i, a) in keys.iter().enumerate() {
                    for b in &keys[i + 1..] {
                        let (Some(x), Some(y)) = (rgb(&p, a), rgb(&p, b)) else {
                            assert_ne!(p.paint(a), p.paint(b), "{}: {a} and {b}", p.name);
                            continue;
                        };
                        let d = apart(seen(x), seen(y));
                        assert!(
                            d >= least,
                            "{}{how}: {a} and {b} are {d:.1} apart, under {least}",
                            p.name
                        );
                    }
                }
            };
            let states = ["kept", "shared", "garbage", "current"];
            let map = ["map_kept", "map_shared", "map_garbage"];
            all(&states, 25.0, &|c| c, "");
            all(&["warn", "shared", "garbage"], 12.0, &|c| c, "");
            all(&map, 20.0, &|c| c, "");
            for cone in ['d', 'p'] {
                let seen = |c| as_seen_without(cone, c);
                if p.name == "colorblind" {
                    all(&states, 20.0, &seen, " without a cone");
                    all(&map, 15.0, &seen, " without a cone");
                }
                // Every theme: kept and garbage, in words and on the map,
                // apart as red-green colour blindness sees them (1 man in
                // 20 or so), if less than the colour-blind theme keeps
                // them (github-dark, in its own colours, is the least).
                all(&["kept", "garbage"], 8.0, &seen, " without a cone");
                all(&["map_kept", "map_garbage"], 8.0, &seen, " without a cone");
                all(
                    &["map_kept_faint", "map_garbage_faint"],
                    8.0,
                    &seen,
                    " without a cone",
                );
            }
        }
    }

    /// Without true colour each state, and each box's part, is still its
    /// own colour of the 256: the nearest can make two one.
    #[test]
    fn every_theme_keeps_its_states_apart_in_the_256() {
        for p in every_theme() {
            let t = Theme::of(&p, true, false);
            let distinct = |what: &str, cs: &[Color]| {
                for (i, a) in cs.iter().enumerate() {
                    assert!(!cs[i + 1..].contains(a), "{}: {what} {cs:?}", p.name);
                }
            };
            distinct("states", &[t.live, t.shared, t.garbage, t.current]);
            distinct("warn", &[t.warn, t.shared, t.garbage]);
            distinct("map", &[t.map[0], t.map[2], t.map[4]]);
            // The box the selection is in, the selection's own, and one
            // the cursor isn't about (the selection's grey, in the 256).
            distinct("within", &[t.within, t.accent, t.select_bg]);
            let tc = Theme::of(&p, true, true);
            distinct("within", &[tc.within, tc.accent, tc.select_bg]);
            // No box of one state the colour of another's, faint or not.
            for (i, a) in t.map.iter().enumerate() {
                for (j, b) in t.map.iter().enumerate() {
                    assert!(
                        i / 2 == j / 2 || a != b,
                        "{}: map {i} and {j} are {a:?}",
                        p.name
                    );
                }
            }
            // And kept and garbage apart, as red-green colour blindness
            // sees the 256's colours (the terminal's own 16 are its to
            // choose).
            if !p.all_its_own() {
                continue;
            }
            let rgb = |c: Color| match c {
                Color::Indexed(i @ 232..) => {
                    let v = 8 + 10 * (i - 232);
                    (v, v, v)
                }
                Color::Indexed(i) => of_cube(i).expect("a colour of the cube or the greys"),
                c => panic!("{c:?}"),
            };
            for (k, g) in [(0, 4), (1, 5)] {
                for cone in ['d', 'p'] {
                    let d = apart(
                        as_seen_without(cone, rgb(t.map[k])),
                        as_seen_without(cone, rgb(t.map[g])),
                    );
                    assert!(
                        d >= 8.0,
                        "{}: map {k} and {g} in the 256 are {d:.1} apart without a cone",
                        p.name
                    );
                }
            }
        }
    }

    /// The 256 picks: a theme's own where it gives one (classic's were picked
    /// by eye), the palette's nearest where it doesn't.
    #[test]
    fn a_colour_without_true_colour_is_the_nearest_of_the_256() {
        assert_eq!(nearest(122, 200, 160), 115);
        assert_eq!(nearest(230, 180, 90), 179);
        assert_eq!(nearest(0, 0, 0), 16);
        assert_eq!(nearest(128, 128, 128), 244);
        let t = Theme::of(&Palette::built_in("classic").unwrap(), true, false);
        assert_eq!(t.live, Color::Indexed(115));
        assert_eq!(t.map[0], Color::Indexed(29));
        // With true colour, its own.
        let t = Theme::of(&Palette::built_in("classic").unwrap(), true, true);
        assert_eq!(t.live, Color::Rgb(122, 200, 160));
        // The terminal's own colours are its own either way.
        let t = Theme::of(&Palette::built_in("terminal").unwrap(), true, true);
        assert_eq!((t.live, t.text), (Color::Green, Color::Reset));
    }

    /// A theme file that's wrong says where and how.
    #[test]
    fn a_wrong_theme_says_what_is_wrong() {
        let dark = BUILT_IN[0].1;
        let err = |text: &str| Palette::parse("mine", text).unwrap_err();
        assert!(err(&dark.replace("kept = \"#7ac8a0 115\"\n", "")).contains("has no kept"));
        assert!(err(&format!("{dark}\nkept = \"#000000\"")).contains("`kept` is set twice"));
        assert!(
            err(&format!("{dark}\nsparkle = \"#000000\"")).contains("no colour called `sparkle`")
        );
        assert!(err(&dark.replace("#7ac8a0 115", "greenish")).contains("a colour is"));
        assert!(err(&dark.replace("\"#7ac8a0 115\"", "#7ac8a0")).contains("needs quotes"));
        assert!(err("kept").contains("line 1: not key"));
    }

    /// Your own theme: a file in themes/, chosen by its name; a name
    /// that's neither says which there are.
    #[test]
    fn your_own_theme_is_a_file_of_its_name() {
        let dir = std::env::temp_dir().join(format!("nix-trek-themes-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("mine.toml"), BUILT_IN[1].1).unwrap();
        // A folder isn't a theme, whatever its name.
        std::fs::create_dir_all(dir.join("odd.toml")).unwrap();
        let p = resolve("mine", Some(&dir));
        let names = names(Some(&dir));
        let err = resolve("nope", Some(&dir));
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(p.unwrap().name, "mine");
        let mut all: Vec<&str> = std::iter::once("auto")
            .chain(BUILT_IN.map(|(n, _)| n))
            .collect();
        all.push("mine");
        assert_eq!(names, all);
        assert!(
            err.unwrap_err()
                .contains(&format!("one of {}", all.join(", ")))
        );
        // A name of the built-in ones is theirs.
        assert_eq!(
            resolve("classic-light", None).unwrap().name,
            "classic-light"
        );
    }

    /// Asked on a real terminal, the answer is read. The terminal is a
    /// pseudo-terminal answered from its other end as a light one would,
    /// and the asking is done as nix-trek does it, through `/dev/tty`: a
    /// copy of these tests made the pseudo-terminal's own (a new session,
    /// the terminal its controlling one), so `/dev/tty` is it. On its own
    /// name, macOS's poll() works; on `/dev/tty` it doesn't, which is what
    /// nix-trek opens.
    #[test]
    fn a_light_terminal_is_asked_and_heard() {
        use std::io::{Read, Write};
        use std::os::fd::FromRawFd;
        use std::os::unix::process::CommandExt;
        if std::env::var_os("NIX_TREK_TEST_ASK").is_some() {
            return;
        }
        let (mut master, mut slave) = (0, 0);
        // SAFETY: two descriptors to be filled; no name, settings or size.
        let made = unsafe {
            libc::openpty(
                &mut master,
                &mut slave,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            )
        };
        assert_eq!(made, 0, "a pseudo-terminal");
        // SAFETY: each descriptor was just opened, and is owned here alone.
        let (mut term, tty) = unsafe {
            (
                std::fs::File::from_raw_fd(master),
                std::fs::File::from_raw_fd(slave),
            )
        };
        let mut child = std::process::Command::new(std::env::current_exe().unwrap());
        child
            .args([
                "--exact",
                "tui::theme::tests::asked_in_a_copy",
                "--test-threads=1",
            ])
            .env("NIX_TREK_TEST_ASK", "1")
            // A terminal it asks, wherever the tests run (CI may have none).
            .env("TERM", "xterm-256color")
            .env_remove("TMUX")
            .env_remove("STY")
            .env_remove("TERM_PROGRAM")
            .stdin(tty.try_clone().unwrap())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        // SAFETY: only setsid and ioctl between fork and exec, both safe
        // there: the pseudo-terminal becomes the copy's own terminal.
        unsafe {
            child.pre_exec(|| {
                if libc::setsid() < 0 || libc::ioctl(0, libc::TIOCSCTTY as _, 0) < 0 {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }
        let mut child = child.spawn().expect("the copy starts");
        drop(tty);
        let mut asked = Vec::new();
        let mut buf = [0u8; 64];
        while !asked.ends_with(b"\x1b[c") {
            let n = term.read(&mut buf).unwrap();
            assert!(n > 0, "the copy asked nothing");
            asked.extend_from_slice(&buf[..n]);
        }
        // A moment late, as over a network, then in two pieces.
        std::thread::sleep(std::time::Duration::from_millis(30));
        term.write_all(b"\x1b]11;rgb:ffff/ffff/").unwrap();
        std::thread::sleep(std::time::Duration::from_millis(30));
        term.write_all(b"ffff\x07\x1bP1$r48:2::1:2:3m\x1b\\\x1b[?62;22c")
            .unwrap();
        let status = child.wait().unwrap();
        assert!(
            status.success(),
            "the copy didn't hear a light terminal: {status}"
        );
    }

    /// `a_light_terminal_is_asked_and_heard`'s copy, on its own terminal:
    /// asks it, as nix-trek does.
    #[test]
    fn asked_in_a_copy() {
        if std::env::var_os("NIX_TREK_TEST_ASK").is_none() {
            return;
        }
        let said = terminal_says();
        let light = Said {
            light: Some(true),
            truecolor: true,
        };
        assert_eq!(said, Some(light));
    }

    /// Help and `settings` name every built-in theme: a new one is a
    /// file, its line in `BUILT_IN`, and its name there.
    #[test]
    fn help_names_every_theme() {
        let setting = crate::settings::SETTINGS
            .iter()
            .find(|s| s.key == "theme")
            .unwrap();
        for (name, _) in BUILT_IN {
            assert!(crate::HELP.contains(name), "--help has no {name}");
            assert!(setting.help.contains(name), "settings has no {name}");
        }
    }

    /// What each theme is for, as `:theme` and help group them.
    #[test]
    fn each_theme_says_what_its_for() {
        let of = |n| made_for(n, None);
        assert_eq!(of("classic"), "dark");
        assert_eq!(of("github-dark"), "dark");
        assert_eq!(of("colorblind"), "dark");
        assert_eq!(of("classic-light"), "light");
        assert_eq!(of("terminal"), "the terminal's own colours");
        assert_eq!(of("auto"), "dark or light, as the terminal is");
    }

    /// What the terminal answers about its background: light or dark, in
    /// any of the forms terminals send it; nothing said, nothing known.
    #[test]
    fn the_terminals_background_is_read_from_its_answer() {
        let light = |s: &str| background_light(s);
        assert_eq!(
            light("\x1b]11;rgb:ffff/ffff/ffff\x1b\\\x1b[?62c"),
            Some(true)
        );
        assert_eq!(light("\x1b]11;rgb:2828/2c2c/3434\x07"), Some(false));
        assert_eq!(light("\x1b]11;rgb:fa/fb/fc\x1b\\"), Some(true));
        // urxvt's, with its opacity; and the # forms.
        assert_eq!(light("\x1b]11;rgba:ffff/ffff/ffff/e6e6\x07"), Some(true));
        assert_eq!(light("\x1b]11;#fafbfc\x07"), Some(true));
        assert_eq!(light("\x1b]11;#000\x07"), Some(false));
        assert_eq!(light("\x1b]11;#282c3\x07"), None, "not of three parts");
        assert_eq!(light("\x1b]11;#00000000000\x07"), None);
        // Greys as the eye sees them: its middle (L* 50) is #777, so
        // #7a7a7a is light, though under half in its values (which a
        // plain sum of them called dark); #666 is dark.
        assert_eq!(light("\x1b]11;rgb:7a/7a/7a\x07"), Some(true));
        assert_eq!(light("\x1b]11;rgb:66/66/66\x07"), Some(false));
        // A saturated blue, bright in its values, is dark to the eye.
        assert_eq!(light("\x1b]11;rgb:30/60/ff\x07"), Some(false));
        assert_eq!(light("\x1b[?62;22c"), None);
        assert_eq!(light("\x1b]11;rgb:zz/00/00\x07"), None);
        assert_eq!(light("\x1b]11;rgb:fffff/0/0\x07"), None, "over four digits");
        assert!(answered(b"\x1b]11;rgb:0/0/0\x07\x1b[?62;22c"));
        assert!(!answered(b"\x1b]11;rgb:0/0/0\x07"));
    }

    /// Asked only where the question can be taken.
    #[test]
    fn some_terminals_arent_asked() {
        assert!(asks("xterm-ghostty", false, false));
        assert!(asks("screen-256color", true, false), "tmux");
        assert!(!asks("screen-256color", false, false), "GNU screen");
        assert!(!asks("xterm-256color", false, true), "GNU screen, as xterm");
        assert!(!asks("linux", false, false));
        assert!(!asks("eterm-color", false, false));
        assert!(!asks("dumb", false, false));
        assert!(!asks("", false, false));
    }

    /// True colour only when the terminal gave back the 24-bit colour, in
    /// any of its forms; not when it rounded it, nor refused the question.
    #[test]
    fn true_colour_is_what_the_terminal_gave_back() {
        let gave = |s: &str| gave_back_truecolor(s);
        assert!(gave("\x1bP1$r48:2::1:2:3m\x1b\\"));
        assert!(gave("\x1bP1$r48:2:1:2:3m\x1b\\"));
        assert!(
            gave("\x1bP1$r0;48:2::1:2:3m\x1b\\"),
            "xterm's, the reset first"
        );
        assert!(gave("\x1bP1$r48;2;1;2;3m\x1b\\"));
        assert!(!gave("\x1bP1$r48;5;16m\x1b\\"), "rounded to the 256");
        assert!(!gave("\x1bP0$r\x1b\\"), "refused");
        assert!(gave("\x1bP0$r48;2;1;2;3m\x1b\\"), "0 for valid");
        assert!(gave("\x1bP1$r1;48:2::1:2:3m\x1b\\"), "a bold left on");
        assert!(!gave("\x1b[?62;22c"), "not asked about");
        let all = heard("\x1b]11;rgb:0/0/0\x07\x1bP1$r48:2::1:2:3m\x1b\\\x1b[?62c");
        assert_eq!(
            all,
            Said {
                light: Some(false),
                truecolor: true
            }
        );
    }

    #[test]
    fn warn_has_a_colour_of_its_own() {
        // The CLI's painter takes its colours from here (see style.rs).
        for truecolor in [true, false] {
            let t = Theme::new(true, truecolor);
            assert!(t.warn != t.shared && t.warn != t.garbage);
        }
    }

    #[test]
    fn muted_words_on_the_selection_are_lighter() {
        let t = Theme::new(true, true);
        let line = Line::from(vec![Span::raw("git"), Span::styled("2.51", t.muted())]);
        let line = t.select(line);
        assert_eq!(line.spans[1].style.fg, Some(t.select_muted));
        assert_eq!(line.style.bg, Some(t.select_bg));
        // Without colour there is nothing to lighten.
        let t = Theme::new(false, false);
        let line = t.select(Line::from(Span::styled("2.51", t.muted())));
        assert!(line.style.add_modifier.contains(Modifier::REVERSED));
    }
}
