//! Draws one frame as text with colour codes.

use crate::app::App;
use crate::game::Kind;
use crate::sessions::State;

const PLAIN: &str = "";
const DIM: &str = "2";

/// Which agent is being watched, for the status line.
pub struct Watching<'a> {
    pub folder: &'a str,
    pub others: usize,
}

type Span<'a> = (&'a str, String);

/// Lines of the frame, or `None` when the terminal is too small for the board.
pub fn frame(
    app: &App,
    watching: &Watching,
    (columns, lines): (u16, u16),
    colour: bool,
) -> Option<Vec<String>> {
    let game = &app.game;
    let width = game.cols as usize * 2;
    if (columns as usize) < width + 2 || (lines as usize) < game.rows as usize + 4 {
        return None;
    }
    let mut grid = vec![vec![(PLAIN, ' '); width]; game.rows as usize];
    let mut put = |x: i16, y: i16, shift: usize, style: &'static str, text: &str| {
        for (i, c) in text.chars().enumerate() {
            if let Some(cell) = grid[y as usize].get_mut(x as usize * 2 + shift + i) {
                *cell = (style, c);
            }
        }
    };
    for food in &game.food {
        put(food.at.0, food.at.1, 2, DIM, &food.label);
    }
    for food in &game.food {
        let (style, shape) = match food.kind {
            Kind::Crumb => (PLAIN, "•"),
            Kind::Command => ("36", "◆"),
            Kind::File => ("33", "◆"),
            Kind::Commit => ("1;95", "★"),
        };
        put(food.at.0, food.at.1, 0, style, shape);
    }
    for wall in &game.walls {
        put(wall.0, wall.1, 0, "31", "▓▓");
    }
    for (i, cell) in game.snake.iter().enumerate().rev() {
        let style = match (game.crashed, i) {
            (true, _) => "31",
            (_, 0) => "1;92",
            _ => "32",
        };
        put(cell.0, cell.1, 0, style, "██");
    }
    let message: Vec<String> = app.message().iter().flat_map(|text| wrap(text, width - 4)).collect();
    let widest = message.iter().map(|text| text.chars().count()).max().unwrap_or(0) + 2;
    let top = (game.rows - message.len() as i16) / 2;
    for (i, text) in message.iter().enumerate() {
        put(0, top + i as i16, (width - widest) / 2, "7", &format!("{text:^widest$}"));
    }

    let seconds = app.working_for().as_secs();
    let agent = match app.agent {
        State::Working => ("32", format!("● working {}m {:02}s", seconds / 60, seconds % 60)),
        State::Idle => (DIM, "○ idle".into()),
        State::NeedsYou => ("1;33", "● needs you".into()),
    };
    let next = if watching.others > 0 { format!(" · Tab +{}", watching.others) } else { String::new() };
    let keys = format!("space pause · R restart{next} · Q quit");
    let limit = width + 2;
    let mut out = vec![
        line(
            &[
                agent,
                (DIM, watching.folder.into()),
                ("1", format!("score {}", game.score)),
                (DIM, format!("best {}", app.best)),
            ],
            limit,
            colour,
        ),
        format!("┌{}┐", "─".repeat(width)),
    ];
    out.extend(grid.iter().map(|row| format!("│{}│", runs(row, colour))));
    out.push(format!("└{}┘", "─".repeat(width)));
    let note = if app.checks_failing { "31" } else { PLAIN };
    out.push(line(&[(note, app.note.clone()), (DIM, keys)], limit, colour));
    Some(out)
}

/// Breaks text between words. The words are all ours and short, so none needs splitting.
fn wrap(text: &str, limit: usize) -> Vec<String> {
    let mut lines = vec![String::new()];
    for word in text.split(' ') {
        let line = lines.last_mut().expect("starts with one line");
        if !line.is_empty() && line.chars().count() + 1 + word.chars().count() > limit {
            lines.push(word.into());
        } else {
            if !line.is_empty() {
                line.push(' ');
            }
            line.push_str(word);
        }
    }
    lines
}

fn paint(style: &str, text: &str, colour: bool) -> String {
    if style.is_empty() || !colour { text.into() } else { format!("\x1b[{style}m{text}\x1b[0m") }
}

fn line(spans: &[Span], limit: usize, colour: bool) -> String {
    let mut left = limit;
    let mut out = String::new();
    for (i, (style, text)) in spans.iter().enumerate() {
        let gap = if i > 0 { 2 } else { 0 };
        if left <= gap {
            break;
        }
        left -= gap;
        out.push_str(&" ".repeat(gap));
        let text: String = text.chars().take(left).collect();
        left -= text.chars().count();
        out.push_str(&paint(style, &text, colour));
    }
    out
}

fn runs(row: &[(&'static str, char)], colour: bool) -> String {
    row.chunk_by(|a, b| a.0 == b.0)
        .map(|run| paint(run[0].0, &run.iter().map(|c| c.1).collect::<String>(), colour))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::Input;
    use crate::events::Event;
    use crate::game::Direction;

    const HERE: Watching = Watching { folder: "shop", others: 1 };

    #[test]
    fn every_line_fits_the_terminal_whatever_its_size() {
        for size in [(38, 14), (60, 18), (80, 24), (200, 60)] {
            let mut app = App::new(size, 0, 3);
            app.agent_did(Event::Edited("a-very-long-name.tsx".into()));
            app.agent_did(Event::ChecksFailed);
            let lines = frame(&app, &HERE, size, false).unwrap();
            assert!(lines.len() <= size.1 as usize);
            assert!(lines.iter().all(|l| l.chars().count() <= size.0 as usize), "{size:?}");
            let board = &lines[1..lines.len() - 1];
            assert!(board.iter().all(|l| l.chars().count() == board[0].chars().count()));
        }
    }

    #[test]
    fn a_small_terminal_has_no_frame() {
        assert!(frame(&App::new((80, 24), 0, 3), &HERE, (79, 10), false).is_none());
        assert!(frame(&App::new((20, 5), 0, 3), &HERE, (20, 5), false).is_none());
    }

    #[test]
    fn shows_food_names_and_the_agents_state() {
        let size = (80, 24);
        let mut app = App::new(size, 9, 3);
        app.input(Input::Turn(Direction::Up), size);
        app.agent_did(Event::Working);
        app.agent_did(Event::Edited("auth.ts".into()));
        let text = frame(&app, &HERE, size, false).unwrap().join("\n");
        for part in [
            "◆ auth.ts",
            "● working 0m 00s",
            "shop",
            "score 0",
            "best 9",
            "edited auth.ts",
            "Tab +1 · Q quit",
        ] {
            assert!(text.contains(part), "{part}\n{text}");
        }
        assert!(!text.contains('\x1b'));
        assert!(frame(&app, &HERE, size, true).unwrap().join("").contains("\x1b[33m◆"));
    }

    #[test]
    fn a_long_message_wraps_instead_of_being_cut_off() {
        let size = (38, 14);
        let mut app = App::new(size, 0, 3);
        for i in 0..12 {
            app.agent_did(Event::Edited(format!("{i}.rs")));
            app.agent_did(Event::Ran("ls".into()));
        }
        app.agent_did(Event::Committed);
        app.input(Input::Resume, size);
        (0..60).for_each(|_| app.tick());
        let text = frame(&app, &HERE, size, false).unwrap().join("\n");
        for part in ["Crashed!", "Your agent edited 12 files, ran", "committed once.", "Enter to play again"]
        {
            assert!(text.contains(part), "{part}\n{text}");
        }
    }
}
