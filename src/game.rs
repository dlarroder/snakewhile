//! The rules of the game. Nothing here knows about terminals or agents.

use std::collections::VecDeque;
use std::time::Duration;

pub type Cell = (i16, i16);

const MAX_LABELLED: usize = 5;
const MAX_WALL_CELLS: usize = 24;
const MAX_TURNS: usize = 3;
const START_LENGTH: usize = 4;
const SLOWEST: u64 = 110;
const FASTEST: u64 = 65;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    Up,
    Down,
    Left,
    Right,
}

impl Direction {
    fn offset(self) -> Cell {
        match self {
            Self::Up => (0, -1),
            Self::Down => (0, 1),
            Self::Left => (-1, 0),
            Self::Right => (1, 0),
        }
    }

    fn opposite(self) -> Self {
        match self {
            Self::Up => Self::Down,
            Self::Down => Self::Up,
            Self::Left => Self::Right,
            Self::Right => Self::Left,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Crumb,
    Command,
    File,
    Commit,
}

impl Kind {
    pub fn points(self) -> u32 {
        match self {
            Self::Crumb => 1,
            Self::Command => 2,
            Self::File => 3,
            Self::Commit => 10,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Food {
    pub kind: Kind,
    pub label: String,
    pub at: Cell,
}

pub struct Game {
    pub cols: i16,
    pub rows: i16,
    /// Head first.
    pub snake: VecDeque<Cell>,
    pub food: Vec<Food>,
    pub walls: Vec<Cell>,
    pub score: u32,
    pub crashed: bool,
    direction: Direction,
    turns: VecDeque<Direction>,
    seed: u64,
}

impl Game {
    pub fn new(cols: i16, rows: i16, seed: u64) -> Self {
        let y = rows / 2;
        let mut game = Self {
            cols,
            rows,
            snake: (1..=START_LENGTH as i16).rev().map(|x| (x, y)).collect(),
            food: Vec::new(),
            walls: Vec::new(),
            score: 0,
            crashed: false,
            direction: Direction::Right,
            turns: VecDeque::new(),
            seed: seed | 1,
        };
        game.add_food(Kind::Crumb, "");
        game
    }

    fn random(&mut self, below: usize) -> usize {
        self.seed ^= self.seed << 13;
        self.seed ^= self.seed >> 7;
        self.seed ^= self.seed << 17;
        (self.seed >> 16) as usize % below
    }

    fn is_free(&self, cell: Cell) -> bool {
        !self.snake.contains(&cell) && !self.walls.contains(&cell) && !self.food.iter().any(|f| f.at == cell)
    }

    fn free_cell(&mut self, allowed: impl Fn(Cell) -> bool) -> Option<Cell> {
        let cells: Vec<Cell> = (0..self.rows)
            .flat_map(|y| (0..self.cols).map(move |x| (x, y)))
            .filter(|&c| allowed(c) && self.is_free(c))
            .collect();
        if cells.is_empty() {
            return None;
        }
        Some(cells[self.random(cells.len())])
    }

    pub fn add_food(&mut self, kind: Kind, label: &str) {
        let labelled = matches!(kind, Kind::Command | Kind::File);
        if labelled {
            if self.food.iter().any(|f| f.kind == kind && f.label == label) {
                return;
            }
            let is_labelled = |f: &Food| matches!(f.kind, Kind::Command | Kind::File);
            if self.food.iter().filter(|f| is_labelled(f)).count() >= MAX_LABELLED {
                let oldest = self
                    .food
                    .iter()
                    .position(|f| f.kind == Kind::Command)
                    .or_else(|| self.food.iter().position(is_labelled));
                if let Some(i) = oldest {
                    self.food.remove(i);
                }
            }
        }
        let room = self.cols - (label.chars().count() as i16 + 1) / 2;
        let spot = self.free_cell(|(x, _)| x < room).or_else(|| self.free_cell(|_| true));
        if let Some(at) = spot {
            self.food.push(Food { kind, label: label.to_owned(), at });
        }
    }

    pub fn add_wall(&mut self) {
        if self.walls.len() >= MAX_WALL_CELLS {
            return;
        }
        let (cols, rows) = (self.cols, self.rows);
        let (hx, hy) = self.snake[0];
        let corner = self.free_cell(|(x, y)| {
            x > 0 && y > 0 && x < cols - 3 && y < rows - 2 && (x - hx).abs() + (y - hy).abs() > 8
        });
        let Some((x, y)) = corner else { return };
        for cell in (0..2).flat_map(|dy| (0..3).map(move |dx| (x + dx, y + dy))) {
            if self.is_free(cell) {
                self.walls.push(cell);
            }
        }
    }

    /// Clears every wall and rewards the player, if there were any.
    pub fn clear_walls(&mut self) -> bool {
        let had_walls = !self.walls.is_empty();
        if had_walls {
            self.walls.clear();
            self.score += 5;
        }
        had_walls
    }

    pub fn turn(&mut self, direction: Direction) {
        let last = self.turns.back().copied().unwrap_or(self.direction);
        if self.turns.len() < MAX_TURNS && direction != last && direction != last.opposite() {
            self.turns.push_back(direction);
        }
    }

    /// Time between steps: a little less for everything eaten, down to a playable limit.
    pub fn pace(&self) -> Duration {
        let eaten = self.snake.len().saturating_sub(START_LENGTH) as u64;
        Duration::from_millis(SLOWEST.saturating_sub(eaten * 2).max(FASTEST))
    }

    pub fn step(&mut self) {
        if self.crashed {
            return;
        }
        if let Some(direction) = self.turns.pop_front() {
            self.direction = direction;
        }
        let (dx, dy) = self.direction.offset();
        let head = (self.snake[0].0 + dx, self.snake[0].1 + dy);
        let eaten = self.food.iter().position(|f| f.at == head);

        let tail = if eaten.is_none() { self.snake.pop_back() } else { None };
        let on_board = (0..self.cols).contains(&head.0) && (0..self.rows).contains(&head.1);
        if !on_board || self.snake.contains(&head) || self.walls.contains(&head) {
            self.snake.extend(tail);
            self.crashed = true;
            return;
        }
        self.snake.push_front(head);

        if let Some(i) = eaten {
            self.score += self.food.remove(i).kind.points();
            if !self.food.iter().any(|f| f.kind == Kind::Crumb) {
                self.add_food(Kind::Crumb, "");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn empty() -> Game {
        let mut game = Game::new(20, 12, 7);
        game.food.clear();
        game
    }

    #[test]
    fn eating_grows_the_snake_scores_and_leaves_a_crumb() {
        let mut game = empty();
        game.food.push(Food { kind: Kind::File, label: "a.rs".into(), at: (5, 6) });
        game.step();
        assert_eq!((game.snake.len(), game.score), (5, 3));
        assert_eq!(game.food.len(), 1);
        assert_eq!(game.food[0].kind, Kind::Crumb);
    }

    #[test]
    fn reversing_is_ignored_and_quick_turns_are_queued() {
        let mut game = empty();
        game.turn(Direction::Left);
        game.turn(Direction::Up);
        game.turn(Direction::Left);
        game.step();
        assert_eq!(game.snake[0], (4, 5));
        game.step();
        assert_eq!(game.snake[0], (3, 5));
    }

    #[test]
    fn edges_walls_and_itself_all_crash() {
        let mut edge = empty();
        (0..20).for_each(|_| edge.step());
        assert!(edge.crashed);
        assert_eq!(edge.snake.len(), 4);

        let mut wall = empty();
        wall.walls.push((5, 6));
        wall.step();
        assert!(wall.crashed);

        let mut own = empty();
        own.snake = [(5, 5), (5, 6), (4, 6), (4, 5), (4, 4), (5, 4)].into();
        own.direction = Direction::Up;
        own.turn(Direction::Left);
        own.step();
        assert!(own.crashed);
    }

    #[test]
    fn the_head_may_follow_its_own_tail() {
        let mut game = empty();
        game.snake = [(5, 5), (5, 6), (4, 6), (4, 5)].into();
        game.direction = Direction::Up;
        game.turn(Direction::Left);
        game.step();
        assert!(!game.crashed);
    }

    #[test]
    fn walls_keep_clear_of_the_head_and_food_is_capped() {
        for seed in 0..300 {
            let mut game = Game::new(20, 12, seed);
            (0..10).for_each(|_| game.add_wall());
            assert!(game.walls.iter().all(|w| (w.0 - 4).abs() + (w.1 - 6).abs() > 4));
            assert!(game.walls.len() < MAX_WALL_CELLS + 6);
            game.add_food(Kind::File, "keep.rs");
            (0..12).for_each(|n| game.add_food(Kind::Command, &format!("c{n}")));
            assert_eq!(game.food.iter().filter(|f| f.kind != Kind::Crumb).count(), 5);
            assert!(game.food.iter().any(|f| f.label == "keep.rs"));
        }
    }

    #[test]
    fn clearing_walls_only_pays_when_there_were_some() {
        let mut game = empty();
        assert!(!game.clear_walls());
        game.add_wall();
        assert!(game.clear_walls());
        assert_eq!(game.score, 5);
    }

    #[test]
    fn a_full_board_does_not_hang_or_panic() {
        let mut game = empty();
        game.snake = (0..12).flat_map(|y| (0..20).map(move |x| (x, y))).collect();
        game.add_food(Kind::Commit, "commit");
        game.add_wall();
        assert!(game.food.is_empty() && game.walls.is_empty());
    }

    #[test]
    fn eating_speeds_the_snake_up_to_a_limit() {
        let mut game = empty();
        assert_eq!(game.pace(), Duration::from_millis(110));
        game.snake.push_back((0, 0));
        assert_eq!(game.pace(), Duration::from_millis(108));
        game.snake.extend([(0, 0); 200]);
        assert_eq!(game.pace(), Duration::from_millis(65));
    }
}
