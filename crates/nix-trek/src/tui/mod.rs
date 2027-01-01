//! The full-screen app.

mod app;
mod cleanup;
mod clipboard;
mod compare;
mod config;
mod find;
mod help;
mod home;
mod inspector;
mod keys;
mod lists;
mod map;
mod menu;
mod narrow;
mod prompt;
mod rows;
mod source;
pub(crate) mod theme;
mod timeline;
mod treemap;
mod ui;
mod update;

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use ratatui::crossterm::event::{
    self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent,
    MouseEventKind,
};
use trek_core::roots::Sudo;
use trek_core::store::LoadOptions;

use app::App;
use theme::Theme;

/// `flake`: the `flake` setting, and where it came from.
pub fn run(
    opts: LoadOptions,
    color: bool,
    sudo: bool,
    flake: (&str, crate::settings::Origin),
) -> Result<(), String> {
    if sudo {
        match sudo_validate() {
            SudoGot::Yes => {}
            SudoGot::No => return Err("sudo did not succeed".into()),
            SudoGot::Forgets => return Err(format!("{FORGETS}: nix-trek roots --sudo")),
        }
    }
    for (name, value) in off_the_terminal(std::env::var_os("SSH_ASKPASS")) {
        // SAFETY: no other thread has been started yet, so nothing can be
        // reading the environment meanwhile.
        unsafe { std::env::set_var(name, value) };
    }
    // Before the first thread: each reading's history gets its pools.
    trek_core::history::memory_pools();
    end_as_ctrl_c();
    when_the_terminal_goes();
    // crossterm drops every colour when NO_COLOR is set, writing `ESC[;m`,
    // which also drops bold and reverse: the selection would vanish. An
    // explicit `--color always` wins, as in the text.
    if color {
        ratatui::crossterm::style::force_color_output(true);
    }
    let theme = Theme::new(color, crate::style::truecolor());
    let mut app = App::new(opts, theme, sudo, flake);
    let mut terminal = start();
    let result = event_loop(&mut terminal, &mut app);
    stop();
    if let Some(s) = app.cleanup_left() {
        eprint!("{s}");
    }
    // Nix reading a config for a page nobody will see.
    trek_core::children::stop_all();
    // A download ends with nix-trek (curl's output has nowhere to go);
    // what had come is no use to anyone.
    if let Some(f) = &app.fetching {
        f.abandon();
    }
    result
}

/// How long a message stays.
const TOAST: Duration = Duration::from_millis(2600);
/// How long to wait for a key before looking at the rest again: briefly
/// while a page waits for its data, a spinner's frame while one turns.
fn wait(data_coming: bool, animating: bool) -> Duration {
    if data_coming {
        ANSWER
    } else if animating {
        SPIN
    } else {
        Duration::from_secs(2)
    }
}

/// How long a spinner shows each frame.
const SPIN: Duration = Duration::from_millis(90);
/// How soon an answer on its way is drawn once it comes.
const ANSWER: Duration = Duration::from_millis(10);

/// Takes the terminal. A paste comes as one piece of text, never as keys: a
/// `y` in it mustn't answer a question. Drawing only draws what changed, so
/// the screen starts blank: a terminal with no screen of its own for apps
/// (GNU screen as it comes, tmux with `alternate-screen off`) would show
/// what was there before through every gap.
fn start() -> ratatui::DefaultTerminal {
    let mut terminal = ratatui::init();
    let _ = terminal.clear();
    let _ = ratatui::crossterm::execute!(std::io::stdout(), event::EnableBracketedPaste);
    mouse(true);
    // A panic puts the terminal back (ratatui's hook), the mouse too: left
    // on, every move would type into the shell. Once, however often the
    // terminal is taken back (after sudo).
    static HOOKED: std::sync::Once = std::sync::Once::new();
    HOOKED.call_once(|| {
        let was = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            mouse(false);
            let _ = ratatui::crossterm::execute!(std::io::stdout(), event::DisableBracketedPaste);
            was(info);
        }));
    });
    terminal
}

/// Clicks and the wheel, reported (1000, as SGR's 1006 writes them), or
/// not. Not movement (1002, 1003): the app does nothing while the mouse
/// only passes over it. Taking the mouse keeps the terminal's own text
/// selection from it (shift-drag still has it, Option-drag in iTerm2, Fn in
/// Terminal.app); `y` copies what's picked.
fn mouse(on: bool) {
    use std::io::Write;
    let codes: &[u8] = match on {
        true => b"\x1b[?1000h\x1b[?1006h",
        false => b"\x1b[?1006l\x1b[?1000l",
    };
    let mut out = std::io::stdout();
    let _ = out.write_all(codes).and_then(|()| out.flush());
}

/// Gives the terminal back, blank, for the same terminals: the prompt
/// mustn't come back in the middle of the app's last frame.
fn stop() {
    use ratatui::crossterm::{cursor::MoveTo, terminal::Clear, terminal::ClearType};
    mouse(false);
    let _ = ratatui::crossterm::execute!(
        std::io::stdout(),
        event::DisableBracketedPaste,
        Clear(ClearType::All),
        MoveTo(0, 0)
    );
    ratatui::restore();
}

/// What the programs the app starts need, so that none takes the terminal
/// from it: git asking for a username (a private flake input), or ssh for a
/// passphrase or about a host key, would draw over the app and take keys
/// meant for it, even send them off as a password. They fail instead, and
/// the page says why. ssh asks a program of yours if you have one (it shows
/// a window of its own); else `false`, which answers nothing.
fn off_the_terminal(
    askpass: Option<std::ffi::OsString>,
) -> Vec<(&'static str, std::ffi::OsString)> {
    vec![
        ("GIT_TERMINAL_PROMPT", "0".into()),
        ("SSH_ASKPASS_REQUIRE", "force".into()),
        (
            "SSH_ASKPASS",
            askpass
                .filter(|a| !a.is_empty())
                .unwrap_or_else(|| "false".into()),
        ),
    ]
}

/// Set when nix-trek is told to end (SIGTERM, or SIGINT from `kill`: ctrl-c
/// on the keyboard comes as a key).
static TOLD_TO_END: AtomicBool = AtomicBool::new(false);

/// Being told to end does what ctrl-c does: the terminal is given back as
/// it was, and a cleanup under way first finishes its step, which may be
/// writing the boot menu. Not SIGHUP: when the terminal has gone, there is
/// nothing to give back, and the default ends nix-trek at once.
fn end_as_ctrl_c() {
    extern "C" fn told(_: i32) {
        TOLD_TO_END.store(true, Ordering::Relaxed);
    }
    for s in [libc::SIGINT, libc::SIGTERM] {
        // SAFETY: the handler only stores to an atomic.
        unsafe { libc::signal(s, told as *const () as libc::sighandler_t) };
    }
}

/// Ends nix-trek when its terminal goes away (a window closed) though
/// SIGHUP, which would have ended it, is ignored (`nohup`, a shell's
/// `trap '' HUP`): reading keys from a terminal that's gone never waits,
/// and the app would spin on it for ever. A cleanup under way is stopped
/// first, as ctrl-c does, and waited for: its step may be writing the boot
/// menu.
fn when_the_terminal_goes() {
    std::thread::spawn(|| {
        if !wait_for_hangup() {
            return;
        }
        if let Some(job) = cleanup::RUNNING.lock().unwrap().as_ref() {
            job.stop();
        }
        while cleanup::RUNNING.lock().unwrap().is_some() {
            std::thread::sleep(Duration::from_millis(100));
        }
        trek_core::children::stop_all();
        const HUNG_UP: i32 = 128 + libc::SIGHUP;
        std::process::exit(HUNG_UP);
    });
}

/// Waits until the terminal keys come from has gone: true then, false if
/// that can't be told. A key waiting to be read wakes it too; the app reads
/// it in a moment, so it looks again after that.
fn wait_for_hangup() -> bool {
    loop {
        let mut p = libc::pollfd {
            fd: libc::STDIN_FILENO,
            events: libc::POLLIN,
            revents: 0,
        };
        // SAFETY: one pollfd, which lives across the call.
        let n = unsafe { libc::poll(&mut p, 1, -1) };
        if n < 0 {
            if std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted {
                continue;
            }
            return false;
        }
        if p.revents & (libc::POLLHUP | libc::POLLERR | libc::POLLNVAL) != 0 {
            return true;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Acts on being told to end, once the loop comes round.
fn if_told_to_end(app: &mut App) {
    if TOLD_TO_END.swap(false, Ordering::Relaxed) {
        on_key(
            app,
            KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL),
        );
    }
}

/// Hands back to the system what glibc keeps after a reading is replaced:
/// the reading before is freed, but without this the memory stays the
/// process's, and each refresh would leave it bigger.
pub(crate) fn give_back_memory() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    {
        // SAFETY: only returns free memory to the system.
        unsafe { libc::malloc_trim(0) };
    }
}

fn event_loop(terminal: &mut ratatui::DefaultTerminal, app: &mut App) -> Result<(), String> {
    let mut dirty = true;
    let mut next_spin = Instant::now() + SPIN;
    while !app.quit {
        if_told_to_end(app);
        while let Ok(msg) = app.rx.try_recv() {
            app.on_msg(msg);
            dirty = true;
        }
        if let Some((_, at)) = &app.toast
            && at.elapsed() >= TOAST
        {
            app.toast = None;
            dirty = true;
        }
        if dirty {
            terminal
                .draw(|f| ui::draw(f, app))
                .map_err(|e| e.to_string())?;
            dirty = false;
        }
        if app.want_sudo {
            app.want_sudo = false;
            stop();
            println!("nix-trek: reading GC roots with sudo, to name the programs Nix hides.");
            println!("Only this runs elevated:  sudo nix-store --gc --print-roots\n");
            let got = sudo_validate();
            *terminal = start();
            match got {
                SudoGot::Yes => {
                    app.sudo = Sudo::NoPrompt;
                    app.reload_asked();
                    app.toast("reading roots with sudo…".into());
                }
                SudoGot::No => app.toast("sudo did not succeed; nothing changed".into()),
                SudoGot::Forgets => app.toast(format!("{FORGETS}: nix-trek roots --sudo")),
            }
            dirty = true;
            continue;
        }
        if app.want_sudo_cleanup {
            app.want_sudo_cleanup = false;
            stop();
            println!("\nnix-trek: part of the cleanup needs sudo. Only this runs elevated:\n");
            for c in app.sudo_commands() {
                println!("  {c}");
            }
            println!("\nctrl-c goes back without deleting anything.\n");
            let got = sudo_validate();
            *terminal = start();
            if got == SudoGot::Yes {
                // The store may have changed while sudo asked: then the
                // question is asked again.
                while let Ok(msg) = app.rx.try_recv() {
                    app.on_msg(msg);
                }
                if app.question_seen {
                    app.start_cleanup();
                }
            } else if got == SudoGot::Forgets {
                app.toast(format!(
                    "{FORGETS}, and nothing was deleted: nix-trek cleanup"
                ));
            } else {
                app.toast("sudo did not succeed; nothing was deleted".into());
            }
            dirty = true;
            continue;
        }
        // Wake often only while something moves (a spinner), or an answer
        // is on its way; a message only needs taking away when its time is
        // up. Answers come down a channel that waiting for a key can't
        // watch, so while a page waits for its data, look every few
        // milliseconds; longer work only needs its spinner turned.
        let animating = app.busy();
        if !animating {
            next_spin = Instant::now() + SPIN;
        }
        let timeout = wait(app.loading || app.waiting(), animating);
        let toast_left = app
            .toast
            .as_ref()
            .map(|(_, at)| TOAST.saturating_sub(at.elapsed()));
        let timeout = toast_left.map_or(timeout, |left| timeout.min(left));
        if event::poll(timeout).map_err(|e| e.to_string())? {
            match event::read().map_err(|e| e.to_string())? {
                Event::Key(k) if k.kind != KeyEventKind::Release => {
                    on_key(app, k);
                    dirty = true;
                }
                Event::Paste(text) => {
                    on_paste(app, &text);
                    dirty = true;
                }
                Event::Mouse(m) => {
                    dirty = on_mouse(app, m);
                }
                Event::Resize(..) => dirty = true,
                _ => {}
            }
        }
        // The spinner keeps its own pace, however often the loop wakes.
        if animating && Instant::now() >= next_spin {
            next_spin = Instant::now() + SPIN;
            app.spinner = app.spinner.wrapping_add(1);
            dirty = true;
        }
        let was_loading = app.loading;
        app.tick();
        if app.loading != was_loading {
            dirty = true;
        }
    }
    Ok(())
}

/// What asking sudo got.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SudoGot {
    Yes,
    No,
    /// The password was right, but sudo asks for it every time here
    /// (`timestamp_timeout=0`), so `sudo -n` later fails.
    Forgets,
}

/// What a toast says when sudo forgets at once; then a terminal command,
/// where sudo can ask.
const FORGETS: &str = "sudo asks for the password every time on this machine, so do this from a \
                       terminal";

/// Asks sudo for credentials on the plain terminal; later reads use `sudo -n`,
/// so it then checks that they work without asking (`-v`, not a command:
/// sudoers may allow only some).
///
/// Ctrl-c at the password goes to every program on the terminal, so nix-trek
/// must survive it. With a handler rather than by ignoring it: sudo starts
/// with the default again, and stops.
fn sudo_validate() -> SudoGot {
    extern "C" fn nothing(_: i32) {}
    let handler = nothing as *const () as libc::sighandler_t;
    // SAFETY: the handler does nothing, which is safe at any moment.
    let before = unsafe { libc::signal(libc::SIGINT, handler) };
    let status = std::process::Command::new("sudo").arg("-v").status();
    // SAFETY: what `signal` just said was there.
    unsafe { libc::signal(libc::SIGINT, before) };
    if !status.is_ok_and(|s| s.success()) {
        return SudoGot::No;
    }
    let again = std::process::Command::new("sudo")
        .args(["-n", "-v"])
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
    match again.is_ok_and(|s| s.success()) {
        true => SudoGot::Yes,
        false => SudoGot::Forgets,
    }
}

/// How soon a second click at the same place is a double-click's.
const DOUBLE: Duration = Duration::from_millis(400);

/// A click or the wheel, as the keys that do the same: the wheel moves as
/// ↑↓ do, in whatever takes keys; a click picks what the last frame drew
/// there. With a box over the page (help, a menu, the `:` line), only what
/// it drew counts: a heading, a command or a suggestion is picked and
/// taken as Enter takes it; anywhere else does nothing. Not while a
/// question or a filter is open, which only the keys answer. Whether it
/// changed anything to draw.
fn on_mouse(app: &mut App, m: MouseEvent) -> bool {
    use app::Hit;
    let key = |code| KeyEvent::new(code, KeyModifiers::NONE);
    match m.kind {
        MouseEventKind::ScrollDown => on_key(app, key(KeyCode::Down)),
        MouseEventKind::ScrollUp => on_key(app, key(KeyCode::Up)),
        MouseEventKind::Down(MouseButton::Left) => {
            if app.cleaning.is_some() || app.typing {
                return false;
            }
            // Any click puts away a message, as any key does, wherever.
            let said = app.toast.take().is_some();
            // A double-click's second click, where the first did more
            // than pick: on nothing (not on what the first opened).
            let now = std::time::Instant::now();
            if let Some((at, x, y)) = app.took
                && (x, y) == (m.column, m.row)
                && now.duration_since(at) < DOUBLE
            {
                app.took = None;
                return said;
            }
            let over = app.help.is_some() || app.prompt.is_some() || app.command.is_some();
            let mine = |h: &Hit| {
                let on_box = matches!(
                    h,
                    Hit::Over | Hit::HelpTopic(_) | Hit::MenuItem(_) | Hit::Suggestion(_)
                );
                on_box == over || matches!(h, Hit::Message)
            };
            let at = ratatui::layout::Position::new(m.column, m.row);
            let hit = app
                .hits
                .iter()
                .rev()
                .find(|(r, h)| r.contains(at) && mine(h));
            let took = match hit.map(|&(_, h)| h) {
                Some(Hit::HelpTopic(i)) => {
                    if let Some(help) = &mut app.help {
                        help.selected = i;
                    }
                    on_key(app, key(KeyCode::Enter));
                    true
                }
                Some(Hit::MenuItem(i)) => {
                    if let Some(menu) = &mut app.command {
                        menu.selected = i;
                    }
                    on_key(app, key(KeyCode::Enter));
                    true
                }
                Some(Hit::Suggestion(i)) => {
                    if let Some(p) = &mut app.prompt {
                        (p.pick, p.chosen) = (i, true);
                    }
                    on_key(app, key(KeyCode::Enter));
                    true
                }
                Some(Hit::Over) | None => return said,
                Some(h) => app.click(h),
            };
            app.took = took.then_some((now, m.column, m.row));
        }
        _ => return false,
    }
    true
}

/// Pasted text is something typed, where something is being typed; anywhere
/// else it's nothing.
fn on_paste(app: &mut App, text: &str) {
    if app.prompt.is_some() {
        return app.prompt_paste(text);
    }
    if app.typing && app.cleaning.is_none() && app.command.is_none() {
        let line = text.lines().next().unwrap_or_default();
        let printable: String = line.chars().filter(|c| !c.is_control()).collect();
        app.edit_text(|q| q.push_str(&printable));
    }
}

fn on_key(app: &mut App, k: KeyEvent) {
    let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
    let shift = k.modifiers.contains(KeyModifiers::SHIFT);
    // With ctrl or alt, a letter means something else; only ctrl-c is ours.
    let other = k
        .modifiers
        .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT);
    // ctrl-d and ctrl-u half a page, as in vim and less.
    if other && !(ctrl && matches!(k.code, KeyCode::Char('c' | 'd' | 'u'))) {
        return;
    }
    // A message lasts until the next key, if not its `TOAST`: it never sits
    // over what you've moved on to.
    app.toast = None;
    if app.cleaning.is_some() {
        return app.cleaning_key(k.code, k.modifiers);
    }
    if let Some(help) = &mut app.help {
        match k.code {
            KeyCode::Char('c') if ctrl => app.quit = true,
            KeyCode::Char('?') | KeyCode::Esc | KeyCode::Char('q') => app.help = None,
            KeyCode::Down | KeyCode::Char('j') => help.down(),
            KeyCode::Up | KeyCode::Char('k') => help.up(),
            KeyCode::Enter | KeyCode::Char(' ') => help.toggle(),
            KeyCode::Right | KeyCode::Char('l') => help.set_open(true),
            KeyCode::Left | KeyCode::Char('h') => help.set_open(false),
            _ => {}
        }
        return;
    }
    if app.prompt.is_some() {
        match k.code {
            KeyCode::Char('c') if ctrl => app.quit = true,
            _ if ctrl => {}
            code => app.prompt_key(code),
        }
        return;
    }
    if app.typing {
        match k.code {
            KeyCode::Char('c') if ctrl => app.quit = true,
            _ if ctrl => {}
            KeyCode::Char(c) => app.edit_text(|q| q.push(c)),
            KeyCode::Backspace => app.edit_text(|q| {
                q.pop();
            }),
            KeyCode::Down => app.move_by(1),
            KeyCode::Up => app.move_by(-1),
            KeyCode::Enter => app.done_typing(),
            KeyCode::Esc => app.cancel_typing(),
            _ => {}
        }
        return;
    }
    if let Some(menu) = &mut app.command {
        match k.code {
            KeyCode::Char('c') if ctrl => app.quit = true,
            _ if ctrl => {}
            KeyCode::Down | KeyCode::Char('j') => menu.move_by(1),
            KeyCode::Up | KeyCode::Char('k') => menu.move_by(-1),
            // `c` opened it, so `c` closes it, as esc does; ⏎ or y copies.
            KeyCode::Char('y') | KeyCode::Enter => {
                let cmd = menu.current().and_then(|i| i.shown.command.clone());
                let Some(c) = cmd else {
                    app.command = None;
                    return;
                };
                let copied = clipboard::copy(&c);
                // Where it may not be there to paste, it can still be read.
                if copied.sure() {
                    app.command = None;
                }
                app.toast(copied.said("the command"));
            }
            KeyCode::Esc | KeyCode::Char('q') | KeyCode::Char('c') => app.command = None,
            _ => {}
        }
        return;
    }
    match k.code {
        KeyCode::Char('c') if ctrl => app.quit = true,
        KeyCode::Char('d') if ctrl => app.move_by((app.page / 2).max(1) as isize),
        KeyCode::Char('u') if ctrl => app.move_by(-((app.page / 2).max(1) as isize)),
        KeyCode::Char('q') => app.quit = true,
        KeyCode::Char(':') => app.start_prompt(),
        KeyCode::Char('?') => app.help = Some(help::Help::default()),
        // Shift ↑↓ or J K: the inspector, when it's there. Some terminals
        // keep shift PgUp/PgDn, and the Linux console shift ↑↓, for
        // themselves: J and K always reach it.
        KeyCode::Down | KeyCode::Char('J')
            if (shift || k.code != KeyCode::Down) && app.inspector_drawn =>
        {
            app.inspector_scroll += 1
        }
        KeyCode::Up | KeyCode::Char('K')
            if (shift || k.code != KeyCode::Up) && app.inspector_drawn =>
        {
            app.inspector_scroll = app.inspector_scroll.saturating_sub(1)
        }
        // Said rather than done nothing: where they'd work.
        KeyCode::Char('J' | 'K') => app.toast(match app.level().view {
            app::View::Home => "no details to scroll on home".into(),
            _ => "J K scroll the details, when they're shown: i shows them".into(),
        }),
        KeyCode::PageDown if shift && app.inspector_drawn => app.inspector_scroll += 10,
        KeyCode::PageUp if shift && app.inspector_drawn => {
            app.inspector_scroll = app.inspector_scroll.saturating_sub(10)
        }
        KeyCode::Down | KeyCode::Char('j') => app.move_by(1),
        KeyCode::Up | KeyCode::Char('k') => app.move_by(-1),
        KeyCode::PageDown => app.move_by(app.page as isize),
        KeyCode::PageUp => app.move_by(-(app.page as isize)),
        KeyCode::Home | KeyCode::Char('g') => app.move_to(0),
        KeyCode::End | KeyCode::Char('G') => app.move_to(usize::MAX),
        KeyCode::Enter | KeyCode::Right | KeyCode::Char('l') => app.open(),
        // On your config, ← closes what is open, or goes up to it.
        KeyCode::Left | KeyCode::Char('h') if app.tab == app::Tab::Config && app.close_fold() => {}
        KeyCode::Left | KeyCode::Char('h') if app.close_change_fold() => {}
        KeyCode::Esc | KeyCode::Left | KeyCode::Backspace | KeyCode::Char('h') => app.back(),
        KeyCode::Char(c @ '1'..='9') => {
            if let Some(&tab) = app.tabs().get(c as usize - '1' as usize) {
                app.switch_tab(tab);
            }
        }
        KeyCode::Tab | KeyCode::BackTab => {
            let tabs = app.tabs();
            let n = tabs.len();
            let at = tabs.iter().position(|&t| t == app.tab).unwrap_or(0);
            let step = if k.code == KeyCode::Tab { 1 } else { n - 1 };
            app.switch_tab(tabs[(at + step) % n]);
        }
        KeyCode::Char('w') => app.open_why(),
        KeyCode::Char('W') => app.open_why_from(),
        KeyCode::Char('f') => app.open_frees(),
        KeyCode::Char('a') => app.toggle_all(),
        KeyCode::Char('b') => app.open_build(),
        KeyCode::Char('x') => app.clean_up(),
        KeyCode::Char('u') if find::can_update(app) => app.get_list(),
        KeyCode::Char('u') => app.toast(find::why_no_update(app).into()),
        KeyCode::Char(' ') if app.level().view == app::View::Cleanup => app.open(),
        KeyCode::Char(' ') => app.toast("space ticks what goes, on the clean-up page: x".into()),
        KeyCode::Char('d') => app.compare(),
        KeyCode::Char('/') => app.start_filter(),
        KeyCode::Char('s') => app.start_search(),
        KeyCode::Char('o') => app.next_order(),
        KeyCode::Char('e') => app.flip_all_folds(),
        // Home has neither a map to swap nor an inspector to hide.
        KeyCode::Char('i') if app.level().view == app::View::Home => {}
        // The width of the last frame, as the key bar has it.
        KeyCode::Char('i') => {
            let auto = app.width >= ui::INSPECTOR_MIN_WIDTH;
            app.inspector = Some(!app.inspector.unwrap_or(auto));
        }
        KeyCode::Char('m') if app.has_map_pane() => app.map_hidden = Some(app.map_shown()),
        KeyCode::Char('m') => app.toast(match app.level().view {
            app::View::Config => "no map here: the file is beside the list".into(),
            _ => "no map on this page: m shows or hides one where there is".into(),
        }),
        KeyCode::Char('r') => {
            app.refresh();
            app.toast("refreshing…".into());
        }
        KeyCode::Char('c') => match menu::command_menu(app) {
            Some(m) => app.command = Some(m),
            None if app.data.is_none() => app.toast("still reading the store".into()),
            None => app.toast("no Nix command for what's here".into()),
        },
        KeyCode::Char('y') => match menu::path_to_copy(app) {
            Some(p) => {
                let said = clipboard::copy(&p).said(&p);
                app.toast(said);
            }
            None => app.toast("select a root or a path to copy it".into()),
        },
        _ => {}
    }
}

/// Renders frames as plain text, for tests and for reviewing layouts
/// without a terminal: `NIX_TREK_SNAPSHOT=120x40 NIX_TREK_KEYS="enter,down" nix-trek`.
/// Each key in the comma-separated list is applied, and a frame printed
/// after the last one (or after every key with a trailing `,print`).
pub fn snapshot(
    opts: LoadOptions,
    size: &str,
    keys: &str,
    flake: (&str, crate::settings::Origin),
) -> Result<String, String> {
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    let (w, h) = size.split_once('x').ok_or("size must look like 120x40")?;
    let (w, h): (u16, u16) = (
        w.parse().map_err(|_| "bad width")?,
        h.parse().map_err(|_| "bad height")?,
    );
    // `NIX_TREK_SNAPSHOT_COLOR=1`: with colours, as escape codes; `=256`, as
    // a terminal without true colour draws them. With NO_COLOR set, as the
    // app draws without colour (bold, reverse), as it would in a terminal.
    let asked = std::env::var("NIX_TREK_SNAPSHOT_COLOR").ok();
    let no_color = std::env::var_os("NO_COLOR").is_some_and(|v| !v.is_empty());
    let (escapes, color, truecolor) = snapshot_modes(asked.as_deref(), no_color);
    // `NIX_TREK_TIMINGS=1`: how long the reading took to arrive and be
    // taken in, and each key and the frame after it, on stderr.
    let timings = std::env::var_os("NIX_TREK_TIMINGS").is_some();
    let started = std::time::Instant::now();
    let took = |what: &str, t: std::time::Instant| {
        if timings {
            eprintln!("timings: {what} {:?}", t.elapsed());
        }
    };
    let mut app = App::new(opts, Theme::new(color, truecolor), false, flake);
    // Pictures only, whatever keys it's given.
    app.pretend = true;
    // Wait for the background load, then for the sharing map that follows.
    match app.rx.recv_timeout(Duration::from_secs(120)) {
        Ok(m) => {
            took("reading arrived", started);
            let t = std::time::Instant::now();
            app.on_msg(m);
            took("reading taken in", t);
        }
        Err(_) => return Err("timed out loading".into()),
    }
    // Both come on threads of their own, in either order: what nixpkgs
    // says the packages are is read off the list beside the map.
    while app.data.is_some() && (app.sharing.is_none() || !(app.described_read || app.offline)) {
        match app.rx.recv_timeout(Duration::from_secs(120)) {
            Ok(m) => {
                let map = matches!(m, app::Msg::Sharing(..));
                if map {
                    took("sharing map arrived", started);
                }
                let t = std::time::Instant::now();
                app.on_msg(m);
                if map {
                    took("sharing map taken in", t);
                }
            }
            Err(_) => {
                return Err(
                    "timed out working out the sharing map, or reading the list of nixpkgs".into(),
                );
            }
        }
    }
    let mut term = Terminal::new(TestBackend::new(w, h)).map_err(|e| e.to_string())?;
    let mut out = String::new();
    let mut frame = |app: &mut App, out: &mut String| -> Result<(), String> {
        term.draw(|f| ui::draw(f, app)).map_err(|e| e.to_string())?;
        let buf = term.backend().buffer().clone();
        for y in 0..buf.area.height {
            let mut line = String::new();
            for x in 0..buf.area.width {
                if escapes {
                    line.push_str(&escape(buf[(x, y)].style()));
                }
                line.push_str(buf[(x, y)].symbol());
            }
            out.push_str(line.trim_end());
            out.push('\n');
        }
        out.push('\n');
        Ok(())
    };
    let keys: Vec<&str> = keys
        .split(',')
        .map(str::trim)
        .filter(|k| !k.is_empty())
        .collect();
    for k in &keys {
        let code = match *k {
            // Until the update page's work is done, or ten minutes.
            "wait" => {
                let until = std::time::Instant::now() + Duration::from_secs(600);
                while app.update.busy() && std::time::Instant::now() < until {
                    if let Ok(m) = app.rx.recv_timeout(Duration::from_millis(200)) {
                        app.on_msg(m);
                    }
                }
                continue;
            }
            "print" => {
                frame(&mut app, &mut out)?;
                continue;
            }
            "enter" => KeyCode::Enter,
            "esc" => KeyCode::Esc,
            "down" => KeyCode::Down,
            "up" => KeyCode::Up,
            "tab" => KeyCode::Tab,
            "home" => KeyCode::Home,
            "end" => KeyCode::End,
            "pagedown" => KeyCode::PageDown,
            "pageup" => KeyCode::PageUp,
            "space" => KeyCode::Char(' '),
            c if c.chars().count() == 1 => KeyCode::Char(c.chars().next().unwrap()),
            other => return Err(format!("unknown key `{other}`")),
        };
        let t = std::time::Instant::now();
        on_key(&mut app, KeyEvent::new(code, KeyModifiers::NONE));
        took(&format!("key {k}"), t);
        // Some keys depend on what the last frame showed.
        let t = std::time::Instant::now();
        frame(&mut app, &mut String::new())?;
        took(&format!("frame after {k}"), t);
        // The frame after a key that has the config read shows the result.
        while app.asked == app::Asked::Reading
            || matches!(app.list, find::List::Reading)
            || app.update.busy()
            || app.yours.reading
        {
            match app.rx.recv_timeout(Duration::from_secs(300)) {
                Ok(m) => app.on_msg(m),
                Err(_) => return Err("timed out reading".into()),
            }
        }
    }
    if keys.last() != Some(&"print") {
        frame(&mut app, &mut out)?;
    }
    Ok(out)
}

/// What a snapshot draws, from `NIX_TREK_SNAPSHOT_COLOR` and whether
/// NO_COLOR is set: whether it writes escape codes, whether they carry
/// colours, and whether those are true colour. With NO_COLOR, the codes
/// carry bold, dim and reverse alone, as a terminal shows the app then:
/// the selection reversed, not lost.
fn snapshot_modes(asked: Option<&str>, no_color: bool) -> (bool, bool, bool) {
    let escapes = asked.is_some();
    let color = escapes && !no_color;
    (escapes, color, color && asked != Some("256"))
}

/// One of the terminal's own 16 colours, by its number; `None` for its
/// default.
pub(crate) fn ansi_number(c: ratatui::style::Color) -> Option<u8> {
    ANSI16.iter().position(|&a| a == c).map(|i| i as u8)
}

/// The terminal's 16 colours, by their number.
pub(crate) const ANSI16: [ratatui::style::Color; 16] = {
    use ratatui::style::Color as C;
    [
        C::Black,
        C::Red,
        C::Green,
        C::Yellow,
        C::Blue,
        C::Magenta,
        C::Cyan,
        C::Gray,
        C::DarkGray,
        C::LightRed,
        C::LightGreen,
        C::LightYellow,
        C::LightBlue,
        C::LightMagenta,
        C::LightCyan,
        C::White,
    ]
};

/// A cell's style as a terminal escape code.
fn escape(s: ratatui::style::Style) -> String {
    use ratatui::style::{Color, Modifier};
    let mut v = vec!["0".to_string()];
    for (c, base) in [(s.fg, 38), (s.bg, 48)] {
        match c {
            Some(Color::Rgb(r, g, b)) => v.push(format!("{base};2;{r};{g};{b}")),
            Some(Color::Indexed(i)) => v.push(format!("{base};5;{i}")),
            // The terminal's own 16 (the `terminal` theme), by number.
            Some(c) => {
                if let Some(i) = ansi_number(c) {
                    v.push(format!("{base};5;{i}"));
                }
            }
            None => {}
        }
    }
    for (m, code) in [
        (Modifier::BOLD, "1"),
        (Modifier::DIM, "2"),
        (Modifier::UNDERLINED, "4"),
        (Modifier::REVERSED, "7"),
    ] {
        if s.add_modifier.contains(m) {
            v.push(code.into());
        }
    }
    format!("\x1b[{}m", v.join(";"))
}

#[cfg(test)]
mod symbols;
#[cfg(test)]
mod tests;
