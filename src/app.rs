//! What the player sees and does: the game, plus the state of the agent feeding it.

use std::collections::HashSet;
use std::time::{Duration, Instant};

use crate::events::Event;
use crate::game::{Direction, Game, Kind};
use crate::sessions::State;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Input {
    Turn(Direction),
    Pause,
    Resume,
    Restart,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pause {
    Start,
    Player,
    Agent(State),
}

impl Pause {
    pub fn message(self) -> &'static str {
        match self {
            Self::Start => "Arrow keys or WASD to start",
            Self::Player => "Paused. Enter to play",
            Self::Agent(State::Idle) => "Your agent finished. Enter to keep playing",
            Self::Agent(State::NeedsYou) => "Your agent needs you. Enter to keep playing",
            Self::Agent(State::Working) => "Your agent is working again. Enter to play",
        }
    }
}

/// What the agent got done during one round.
#[derive(Default)]
struct Tally {
    files: HashSet<String>,
    commands: u32,
    commits: u32,
    fixes: u32,
}

impl Tally {
    fn sentence(&self) -> String {
        let count = |n: u32, one: &str, many: &str| match n {
            0 => None,
            1 => Some(one.to_owned()),
            _ => Some(many.replace('#', &n.to_string())),
        };
        let parts: Vec<String> = [
            count(self.files.len() as u32, "edited 1 file", "edited # files"),
            count(self.commands, "ran 1 command", "ran # commands"),
            count(self.fixes, "fixed failing checks", "fixed failing checks # times"),
            count(self.commits, "committed once", "committed # times"),
        ]
        .into_iter()
        .flatten()
        .collect();
        match parts.split_last() {
            None => "Your agent was busy thinking.".into(),
            Some((last, [])) => format!("Your agent {last}."),
            Some((last, rest)) => format!("Your agent {} and {last}.", rest.join(", ")),
        }
    }
}

pub struct App {
    pub game: Game,
    pub pause: Option<Pause>,
    pub note: String,
    pub checks_failing: bool,
    pub agent: State,
    pub best: u32,
    /// Shown before the first round.
    pub tip: Option<&'static str>,
    tally: Tally,
    best_before: u32,
    working_since: Instant,
    seed: u64,
}

impl App {
    pub fn new(size: (u16, u16), best: u32, seed: u64) -> Self {
        let (cols, rows) = board(size);
        Self {
            game: Game::new(cols, rows, seed),
            pause: Some(Pause::Start),
            note: "waiting for your agent".into(),
            checks_failing: false,
            agent: State::Idle,
            best,
            tip: None,
            tally: Tally::default(),
            best_before: best,
            working_since: Instant::now(),
            seed,
        }
    }

    pub fn working_for(&self) -> Duration {
        self.working_since.elapsed()
    }

    /// The message over the board, one paragraph per item.
    pub fn message(&self) -> Vec<String> {
        if self.game.crashed {
            let score = self.game.score;
            let best = if score > self.best_before { " New best!" } else { "" };
            return vec![
                format!("Crashed! You scored {score}.{best}"),
                self.tally.sentence(),
                "Enter to play again".into(),
            ];
        }
        let tip = self.tip.filter(|_| self.pause == Some(Pause::Start));
        self.pause.map(|pause| pause.message().to_owned()).into_iter().chain(tip.map(str::to_owned)).collect()
    }

    /// Switches to another agent without treating its current state as news.
    pub fn watch(&mut self, state: State) {
        self.agent = state;
        self.working_since = Instant::now();
        self.checks_failing = false;
        self.game.walls.clear();
        self.note = "waiting for your agent".into();
        if matches!(self.pause, Some(Pause::Agent(_))) {
            self.pause = Some(Pause::Player);
        }
    }

    /// Returns true when the player should be alerted.
    pub fn agent_did(&mut self, event: Event) -> bool {
        if let Some(state) = State::from_event(&event) {
            if state == self.agent {
                return false;
            }
            self.agent = state;
            if state == State::Working {
                self.working_since = Instant::now();
                if matches!(self.pause, Some(Pause::Agent(_))) {
                    self.pause = Some(Pause::Agent(state));
                }
                return false;
            }
            if self.pause != Some(Pause::Start) {
                self.pause = Some(Pause::Agent(state));
            }
            return true;
        }
        if !self.game.crashed {
            match &event {
                Event::Edited(name) => _ = self.tally.files.insert(name.clone()),
                Event::Ran(_) => self.tally.commands += 1,
                Event::Committed => self.tally.commits += 1,
                Event::ChecksPassed if self.checks_failing => self.tally.fixes += 1,
                _ => {}
            }
        }
        match event {
            Event::Edited(name) => {
                self.game.add_food(Kind::File, &name);
                self.note = format!("edited {name}");
            }
            Event::Ran(name) => {
                self.game.add_food(Kind::Command, &name);
                self.note = format!("ran {name}");
            }
            Event::Committed => {
                self.game.add_food(Kind::Commit, "commit");
                self.note = "committed: grab the star".into();
            }
            Event::ChecksFailed => {
                self.checks_failing = true;
                self.game.add_wall();
                self.note = "checks failed: a wall went up".into();
            }
            Event::ChecksPassed => {
                self.checks_failing = false;
                self.note = if self.game.clear_walls() {
                    "checks passed: walls down, +5".into()
                } else {
                    "checks passed".into()
                };
            }
            Event::Working | Event::Done | Event::NeedsYou => {}
        }
        false
    }

    pub fn input(&mut self, input: Input, size: (u16, u16)) {
        match input {
            Input::Turn(direction) => {
                if self.pause == Some(Pause::Start) {
                    self.pause = None;
                }
                if self.pause.is_none() {
                    self.game.turn(direction);
                }
            }
            Input::Pause if self.pause.is_none() => self.pause = Some(Pause::Player),
            Input::Pause => self.pause = None,
            Input::Resume if self.game.crashed => self.restart(size),
            Input::Resume => self.pause = None,
            Input::Restart => self.restart(size),
        }
    }

    pub fn lost_focus(&mut self) {
        if self.pause.is_none() && !self.game.crashed {
            self.pause = Some(Pause::Player);
        }
    }

    pub fn tick(&mut self) {
        if self.pause.is_none() {
            self.game.step();
            self.best = self.best.max(self.game.score);
        }
    }

    fn restart(&mut self, size: (u16, u16)) {
        self.best = self.best.max(self.game.score);
        self.best_before = self.best;
        self.tally = Tally::default();
        self.seed = self.seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        let (cols, rows) = board(size);
        self.game = Game::new(cols, rows, self.seed);
        if self.checks_failing {
            self.game.add_wall();
        }
        self.pause = None;
    }
}

/// The biggest comfortable board for a terminal. Cells are two columns wide.
fn board((columns, lines): (u16, u16)) -> (i16, i16) {
    let cols = (columns.saturating_sub(2) / 2).clamp(18, 36);
    let rows = lines.saturating_sub(4).clamp(10, 20);
    (cols as i16, rows as i16)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: (u16, u16) = (80, 24);

    fn playing() -> App {
        let mut app = App::new(SIZE, 0, 1);
        app.agent_did(Event::Working);
        app.input(Input::Turn(Direction::Up), SIZE);
        app
    }

    #[test]
    fn finishing_pauses_and_alerts_once() {
        let mut app = playing();
        assert!(app.agent_did(Event::Done));
        assert_eq!(app.pause, Some(Pause::Agent(State::Idle)));
        app.input(Input::Resume, SIZE);
        assert!(!app.agent_did(Event::Done));
        assert_eq!(app.pause, None);
    }

    #[test]
    fn work_restarting_never_unpauses_the_game() {
        let mut app = playing();
        app.agent_did(Event::NeedsYou);
        app.agent_did(Event::Working);
        assert_eq!(app.pause, Some(Pause::Agent(State::Working)));
    }

    #[test]
    fn walls_follow_the_checks_across_a_restart() {
        let mut app = playing();
        app.agent_did(Event::ChecksFailed);
        app.input(Input::Restart, SIZE);
        assert!(!app.game.walls.is_empty());
        app.agent_did(Event::ChecksPassed);
        assert!(app.game.walls.is_empty());
        assert_eq!(app.game.score, 5);
        app.input(Input::Restart, SIZE);
        assert!(app.game.walls.is_empty());
        assert_eq!(app.best, 5);
    }

    #[test]
    fn arrows_start_the_game_but_do_not_unpause_it() {
        let mut app = playing();
        app.input(Input::Pause, SIZE);
        app.input(Input::Turn(Direction::Left), SIZE);
        assert_eq!(app.pause, Some(Pause::Player));
        let head = app.game.snake[0];
        app.tick();
        assert_eq!(app.game.snake[0], head);
    }

    fn crash(app: &mut App) -> Vec<String> {
        app.input(Input::Resume, SIZE);
        (0..60).for_each(|_| app.tick());
        app.message()
    }

    #[test]
    fn crashing_recaps_the_round() {
        let mut app = playing();
        for event in [
            Event::Edited("a.rs".into()),
            Event::Edited("a.rs".into()),
            Event::Edited("b.rs".into()),
            Event::Ran("cargo test".into()),
            Event::ChecksFailed,
            Event::ChecksPassed,
            Event::ChecksPassed,
            Event::Committed,
        ] {
            app.agent_did(event);
        }
        let message = crash(&mut app);
        assert!(message[0].ends_with("New best!"), "{message:?}");
        assert_eq!(
            message[1],
            "Your agent edited 2 files, ran 1 command, fixed failing checks and committed once."
        );
        app.agent_did(Event::Ran("ls".into()));
        assert_eq!(app.message(), message);
        app.input(Input::Restart, SIZE);
        app.best = 999;
        app.best_before = 999;
        let next = crash(&mut app);
        assert!(!next[0].contains("best"));
        assert_eq!(next[1], "Your agent was busy thinking.");
    }

    #[test]
    fn the_tip_is_only_on_the_start_screen() {
        let mut app = App::new(SIZE, 0, 1);
        app.tip = Some("tip");
        assert_eq!(app.message().last().unwrap(), "tip");
        app.input(Input::Turn(Direction::Up), SIZE);
        app.input(Input::Pause, SIZE);
        assert_eq!(app.message().len(), 1);
    }
}
