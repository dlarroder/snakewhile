//! Finds Claude Code session logs and follows them as they grow. Read-only.

use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use serde_json::Value;

use crate::events::{Event, Parser, base_name, label};

const TAIL: u64 = 400_000;
const RECENT: Duration = Duration::from_secs(10 * 60);
const MAX_SESSIONS: usize = 6;

pub fn logs_folder() -> Option<PathBuf> {
    let config = std::env::var_os("CLAUDE_CONFIG_DIR")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| Some(std::env::home_dir()?.join(".claude")))?;
    Some(config.join("projects"))
}

/// Logs changed in the last ten minutes, newest first, or failing that the newest one.
pub fn recent(folder: &Path) -> Vec<PathBuf> {
    let mut logs: Vec<(SystemTime, PathBuf)> = entries(folder)
        .flat_map(|project| entries(&project))
        .filter(|path| path.extension().is_some_and(|e| e == "jsonl"))
        .filter_map(|path| Some((fs::metadata(&path).ok()?.modified().ok()?, path)))
        .collect();
    logs.sort_by(|a, b| b.cmp(a));
    let now = SystemTime::now();
    let active =
        logs.iter().take_while(|(at, _)| now.duration_since(*at).unwrap_or_default() < RECENT).count();
    logs.truncate(active.clamp(1, MAX_SESSIONS));
    logs.into_iter().map(|(_, path)| path).collect()
}

fn entries(folder: &Path) -> impl Iterator<Item = PathBuf> + use<> {
    fs::read_dir(folder).into_iter().flatten().flatten().map(|e| e.path())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Working,
    Idle,
    NeedsYou,
}

impl State {
    pub fn from_event(event: &Event) -> Option<Self> {
        match event {
            Event::Working => Some(Self::Working),
            Event::Done => Some(Self::Idle),
            Event::NeedsYou => Some(Self::NeedsYou),
            _ => None,
        }
    }
}

pub struct Follower {
    pub path: PathBuf,
    pub folder: String,
    pub state: State,
    parser: Parser,
    offset: u64,
    partial: Vec<u8>,
}

impl Follower {
    /// Starts at the end of the log, reading back just far enough to know the agent's state.
    pub fn open(path: &Path) -> io::Result<Self> {
        let size = fs::metadata(path)?.len();
        let mut follower = Self {
            path: path.to_owned(),
            folder: "unknown".into(),
            state: State::Idle,
            parser: Parser::default(),
            offset: size.saturating_sub(TAIL),
            partial: Vec::new(),
        };
        follower.poll();
        Ok(follower)
    }

    pub fn poll(&mut self) -> Vec<Event> {
        let Ok(size) = fs::metadata(&self.path).map(|m| m.len()) else {
            return Vec::new();
        };
        if size < self.offset {
            self.offset = 0;
            self.partial.clear();
        }
        if size == self.offset || self.read_new().is_err() {
            return Vec::new();
        }
        let Some(end) = self.partial.iter().rposition(|&b| b == b'\n') else {
            return Vec::new();
        };
        let rest = self.partial.split_off(end + 1);
        let lines = std::mem::replace(&mut self.partial, rest);
        let mut events = Vec::new();
        for line in String::from_utf8_lossy(&lines).lines() {
            events.extend(self.parser.parse(line));
            if line.contains("\"cwd\"")
                && let Ok(entry) = serde_json::from_str::<Value>(line)
                && let Some(cwd) = entry["cwd"].as_str()
            {
                self.folder = label(base_name(cwd), 24);
            }
        }
        if let Some(state) = events.iter().rev().find_map(State::from_event) {
            self.state = state;
        }
        events
    }

    fn read_new(&mut self) -> io::Result<()> {
        let mut file = File::open(&self.path)?;
        file.seek(SeekFrom::Start(self.offset))?;
        self.offset += file.read_to_end(&mut self.partial)? as u64;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("snakewhile-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn append(path: &Path, text: &str) {
        let mut file = File::options().append(true).create(true).open(path).unwrap();
        file.write_all(text.as_bytes()).unwrap();
    }

    const PROMPT: &str = r#"{"type":"user","cwd":"/home/me/shop","message":{"content":"hi"}}"#;
    const DONE: &str = r#"{"type":"assistant","message":{"stop_reason":"end_turn","content":[]}}"#;

    #[test]
    fn starts_with_the_current_state_and_no_old_events() {
        let log = temp("start").join("a.jsonl");
        append(&log, &format!("{PROMPT}\n"));
        let mut follower = Follower::open(&log).unwrap();
        assert_eq!((follower.state, follower.folder.as_str()), (State::Working, "shop"));
        assert!(follower.poll().is_empty());
    }

    #[test]
    fn a_line_written_in_two_pieces_is_read_once_whole() {
        let log = temp("pieces").join("a.jsonl");
        append(&log, &format!("{PROMPT}\n"));
        let mut follower = Follower::open(&log).unwrap();
        append(&log, &DONE[..20]);
        assert!(follower.poll().is_empty());
        append(&log, &format!("{}\n", &DONE[20..]));
        assert_eq!(follower.poll(), [Event::Done]);
        assert_eq!(follower.state, State::Idle);
    }

    #[test]
    fn a_replaced_or_deleted_log_is_handled() {
        let log = temp("replaced").join("a.jsonl");
        append(&log, &format!("{PROMPT}\n{PROMPT}\n"));
        let mut follower = Follower::open(&log).unwrap();
        fs::write(&log, format!("{DONE}\n")).unwrap();
        assert_eq!(follower.poll(), [Event::Done]);
        fs::remove_file(&log).unwrap();
        assert!(follower.poll().is_empty());
    }

    #[test]
    fn finds_only_logs_and_copes_with_no_folder() {
        let root = temp("find");
        fs::create_dir_all(root.join("project/session/subagents")).unwrap();
        append(&root.join("project/a.jsonl"), "x");
        append(&root.join("project/notes.md"), "x");
        append(&root.join("project/session/subagents/b.jsonl"), "x");
        assert_eq!(recent(&root), [root.join("project/a.jsonl")]);
        assert!(recent(&root.join("missing")).is_empty());
    }
}
