mod app;
mod events;
mod game;
mod render;
mod sessions;
mod setup;
mod waiting;

use std::fmt::Display;
use std::io::{self, IsTerminal, Write};
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use std::{env, fs, panic};

use crossterm::event::{self, DisableFocusChange, EnableFocusChange, KeyCode, KeyEventKind, KeyModifiers};
use crossterm::terminal::{self, EnterAlternateScreen, LeaveAlternateScreen};
use crossterm::{cursor, execute};

use app::{App, Input};
use events::Event;
use game::Direction;
use render::Watching;
use sessions::{Follower, State};

const POLL: Duration = Duration::from_millis(250);
const SCAN: Duration = Duration::from_secs(3);
const DEMO: Duration = Duration::from_millis(2500);

const HELP: &str = "\
Snake for your terminal, fed by what your coding agent is doing.

Run it in a second terminal while Claude Code works. It reads Claude Code's
session logs on this computer, and sends nothing anywhere.

Usage: snakewhile [--demo]
       snakewhile setup [--remove]

  setup          Pause the game when Claude Code asks for approval. Shows the
                 change to your Claude Code settings and asks first
  --demo         Play with a pretend agent
  -h, --help     Show this help
  -V, --version  Show the version

Food   • crumb 1   ◆ command 2   ◆ edited file 3   ★ commit 10
Walls  go up when checks fail and come down, for 5 points, when they pass
Speed  goes up a little with everything you eat
Keys   arrows or WASD move, space pauses, R restarts, Tab next agent, Q quits
";

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["hook"] => {
            waiting::hook();
            return ExitCode::SUCCESS;
        }
        ["setup"] => return finish(setup::run(false)),
        ["setup", "--remove"] => return finish(setup::run(true)),
        _ => {}
    }
    let mut demo = false;
    for arg in &args {
        match arg.as_str() {
            "--demo" => demo = true,
            "-h" | "--help" => {
                print!("{HELP}");
                return ExitCode::SUCCESS;
            }
            "-V" | "--version" => {
                println!("snakewhile {}", env!("CARGO_PKG_VERSION"));
                return ExitCode::SUCCESS;
            }
            other => {
                eprintln!("error: unknown option {other:?}. Try --help");
                return ExitCode::from(2);
            }
        }
    }
    if !io::stdout().is_terminal() || !io::stdin().is_terminal() {
        eprintln!("error: snakewhile needs a terminal to play in");
        return ExitCode::FAILURE;
    }
    finish(play(demo))
}

fn finish<E: Display>(result: Result<(), E>) -> ExitCode {
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("error: {error}");
            ExitCode::FAILURE
        }
    }
}

/// Puts the terminal back however the game ends.
struct Screen;

impl Screen {
    fn open() -> io::Result<Self> {
        terminal::enable_raw_mode()?;
        let screen = Self;
        execute!(
            io::stdout(),
            EnterAlternateScreen,
            terminal::DisableLineWrap,
            EnableFocusChange,
            cursor::Hide
        )?;
        let report = panic::take_hook();
        panic::set_hook(Box::new(move |info| {
            Self::close();
            report(info);
        }));
        Ok(screen)
    }

    fn close() {
        let _ = execute!(
            io::stdout(),
            DisableFocusChange,
            terminal::EnableLineWrap,
            cursor::Show,
            LeaveAlternateScreen
        );
        let _ = terminal::disable_raw_mode();
    }
}

impl Drop for Screen {
    fn drop(&mut self) {
        Self::close();
    }
}

/// The agents on this computer, and which one feeds the game.
#[derive(Default)]
struct Agents {
    followers: Vec<Follower>,
    current: usize,
}

impl Agents {
    /// Returns true when it starts watching its first agent.
    fn scan(&mut self) -> bool {
        let Some(folder) = sessions::claude_folder().map(|f| f.join("projects")) else { return false };
        let markers = waiting::folder();
        let recent = sessions::recent(&folder);
        let watched = self.followers.get(self.current).map(|f| f.path.clone());
        self.followers.retain(|f| recent.contains(&f.path) || Some(&f.path) == watched.as_ref());
        for path in recent {
            if !self.followers.iter().any(|f| f.path == path)
                && let Ok(follower) = Follower::open(&path, markers.as_deref())
            {
                self.followers.push(follower);
            }
        }
        let position = |test: &dyn Fn(&Follower) -> bool| self.followers.iter().position(test);
        self.current = match &watched {
            Some(path) => position(&|f| &f.path == path),
            None => position(&|f| f.state == State::Working),
        }
        .unwrap_or(0);
        watched.is_none() && !self.followers.is_empty()
    }

    fn poll(&mut self) -> Vec<Event> {
        let mut news = Vec::new();
        for (i, follower) in self.followers.iter_mut().enumerate() {
            let events = follower.poll();
            if i == self.current {
                news = events;
            }
        }
        news
    }

    fn next(&mut self) -> Option<State> {
        if self.followers.len() < 2 {
            return None;
        }
        self.current = (self.current + 1) % self.followers.len();
        self.state()
    }

    fn state(&self) -> Option<State> {
        self.followers.get(self.current).map(|f| f.state)
    }
}

fn play(demo: bool) -> io::Result<()> {
    let stop = Arc::new(AtomicBool::new(false));
    #[cfg(unix)]
    for signal in [signal_hook::consts::SIGTERM, signal_hook::consts::SIGHUP] {
        signal_hook::flag::register(signal, Arc::clone(&stop))?;
    }

    let seed = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos() as u64;
    let colour = env::var_os("NO_COLOR").is_none_or(|v| v.is_empty());
    let saved = if demo { 0 } else { load_best() };
    let mut size = terminal::size()?;
    let mut app = App::new(size, saved, seed);
    if !demo && !setup::is_on() {
        app.tip = Some("Tip: npx snakewhile setup lets it pause for approvals");
    }
    let mut agents = Agents::default();
    let mut pretend = demo_events();

    let screen = Screen::open()?;
    let start = Instant::now();
    let (mut step, mut poll, mut scan, mut act) = (start, start, start, start + DEMO);
    let mut shown = Vec::new();

    while !stop.load(Ordering::Relaxed) {
        let now = Instant::now();
        let mut news = Vec::new();
        if demo && now >= act {
            act = now + DEMO;
            news.extend(pretend.next());
        }
        if !demo && now >= scan {
            scan = now + SCAN;
            if agents.scan()
                && let Some(state) = agents.state()
            {
                app.watch(state);
            }
        }
        if !demo && now >= poll {
            poll = now + POLL;
            news = agents.poll();
        }
        for event in news {
            if app.agent_did(event) {
                print!("\x07");
            }
        }
        if now >= step {
            step = now + app.game.pace();
            app.tick();
        }

        let watching = Watching {
            folder: match agents.followers.get(agents.current) {
                _ if demo => "demo",
                Some(follower) => &follower.folder,
                None => "no Claude Code session found",
            },
            others: agents.followers.len().saturating_sub(1),
        };
        let frame = render::frame(&app, &watching, size, colour)
            .unwrap_or_else(|| vec!["Make this terminal bigger, or press R to refit the board.".into()]);
        if frame != shown {
            let text = frame.join("\x1b[K\r\n");
            write!(io::stdout(), "\x1b[?2026h\x1b[H{text}\x1b[K\x1b[J\x1b[?2026l")?;
            io::stdout().flush()?;
            shown = frame;
        }

        if !event::poll(step.saturating_duration_since(Instant::now()))? {
            continue;
        }
        match event::read()? {
            event::Event::Resize(columns, lines) => {
                size = (columns, lines);
                app.lost_focus();
                shown.clear();
            }
            event::Event::FocusLost => app.lost_focus(),
            event::Event::Key(key) if key.kind != KeyEventKind::Release => {
                let input = match key.code {
                    KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => break,
                    KeyCode::Char('q' | 'Q') => break,
                    KeyCode::Up | KeyCode::Char('w' | 'W') => Input::Turn(Direction::Up),
                    KeyCode::Down | KeyCode::Char('s' | 'S') => Input::Turn(Direction::Down),
                    KeyCode::Left | KeyCode::Char('a' | 'A') => Input::Turn(Direction::Left),
                    KeyCode::Right | KeyCode::Char('d' | 'D') => Input::Turn(Direction::Right),
                    KeyCode::Char(' ') => Input::Pause,
                    KeyCode::Enter => Input::Resume,
                    KeyCode::Char('r' | 'R') => Input::Restart,
                    KeyCode::Tab => {
                        if let Some(state) = agents.next() {
                            app.watch(state);
                        }
                        continue;
                    }
                    _ => continue,
                };
                app.input(input, size);
            }
            _ => {}
        }
    }

    drop(screen);
    let best = app.best.max(app.game.score);
    if !demo && best > saved {
        save_best(best);
    }
    Ok(())
}

fn best_file() -> Option<PathBuf> {
    Some(waiting::home()?.join("best"))
}

fn load_best() -> u32 {
    best_file()
        .and_then(|path| fs::read_to_string(path).ok())
        .and_then(|text| text.trim().parse().ok())
        .unwrap_or(0)
}

fn save_best(best: u32) {
    if let Some(path) = best_file()
        && let Some(folder) = path.parent()
    {
        // A lost high score is not worth an error on the way out
        let _ = fs::create_dir_all(folder).and_then(|()| fs::write(&path, format!("{best}\n")));
    }
}

fn demo_events() -> impl Iterator<Item = Event> {
    let ran = |s: &str| Event::Ran(s.into());
    let edited = |s: &str| Event::Edited(s.into());
    vec![
        Event::Working,
        ran("rg"),
        edited("auth.ts"),
        ran("pnpm test"),
        Event::ChecksFailed,
        edited("login.tsx"),
        Event::ChecksFailed,
        edited("auth.test.ts"),
        ran("pnpm test"),
        Event::ChecksPassed,
        ran("git commit"),
        Event::Committed,
        Event::NeedsYou,
        Event::Working,
        edited("README.md"),
        Event::Done,
    ]
    .into_iter()
    .cycle()
}
