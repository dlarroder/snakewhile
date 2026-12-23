//! Finds Claude Code session logs and follows them as they grow. Read-only.

use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use serde_json::Value;

use crate::events::{Event, Parser, base_name, label};
use crate::waiting::Marker;

const TAIL: u64 = 400_000;
const RECENT: Duration = Duration::from_secs(10 * 60);
const MAX_SESSIONS: usize = 6;

pub fn claude_folder() -> Option<PathBuf> {
    std::env::var_os("CLAUDE_CONFIG_DIR")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| Some(std::env::home_dir()?.join(".claude")))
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

/// The folder the session started in. Later lines follow the agent around as it changes folder.
fn project(log: &Path) -> Option<String> {
    let start = BufReader::new(File::open(log).ok()?.take(TAIL));
    start.lines().map_while(Result::ok).filter(|line| line.contains("\"cwd\"")).find_map(|line| {
        let entry: Value = serde_json::from_str(&line).ok()?;
        Some(label(base_name(entry["cwd"].as_str()?), 24))
    })
}

/// A log being read as it grows.
struct Log {
    path: PathBuf,
    parser: Parser,
    offset: u64,
    partial: Vec<u8>,
}

impl Log {
    fn near_the_end(path: PathBuf) -> Self {
        let size = fs::metadata(&path).map_or(0, |m| m.len());
        Self { path, parser: Parser::default(), offset: size.saturating_sub(TAIL), partial: Vec::new() }
    }

    /// The whole lines added since last time.
    fn new_lines(&mut self) -> String {
        let Ok(size) = fs::metadata(&self.path).map(|m| m.len()) else {
            return String::new();
        };
        if size < self.offset {
            self.offset = 0;
            self.partial.clear();
        }
        if size == self.offset || self.read_new().is_err() {
            return String::new();
        }
        let Some(end) = self.partial.iter().rposition(|&b| b == b'\n') else {
            return String::new();
        };
        let rest = self.partial.split_off(end + 1);
        let lines = std::mem::replace(&mut self.partial, rest);
        String::from_utf8_lossy(&lines).into_owned()
    }

    fn read_new(&mut self) -> io::Result<()> {
        let mut file = File::open(&self.path)?;
        file.seek(SeekFrom::Start(self.offset))?;
        self.offset += file.read_to_end(&mut self.partial)? as u64;
        Ok(())
    }

    /// Whether the last line read shows that an approval prompt has been answered.
    fn answers(&self, fingerprint: u64) -> bool {
        let finished = &self.parser.finished;
        finished.contains(&fingerprint) || (!finished.is_empty() && !self.parser.is_open(fingerprint))
    }
}

/// An approval prompt that is still on screen.
struct Prompt {
    fingerprint: u64,
    /// The log of the helper agent that is asking, when it isn't the main one.
    helper: Option<Log>,
}

pub struct Follower {
    pub path: PathBuf,
    pub folder: String,
    pub state: State,
    log: Log,
    prompt: Option<Prompt>,
    marker: Option<PathBuf>,
    marked: Option<SystemTime>,
}

impl Follower {
    /// Starts at the end of the log, reading back just far enough to know the agent's state.
    /// `markers` is the folder where the hook reports approval prompts.
    pub fn open(path: &Path, markers: Option<&Path>) -> io::Result<Self> {
        let written = fs::metadata(path)?.modified().ok();
        let mut follower = Self {
            path: path.to_owned(),
            folder: project(path).unwrap_or_else(|| "unknown".into()),
            state: State::Idle,
            log: Log::near_the_end(path.to_owned()),
            prompt: None,
            marker: markers.zip(path.file_stem()).map(|(folder, session)| folder.join(session)),
            marked: None,
        };
        follower.read_log();
        // The prompt may have been answered long ago: believe it only if its tool is still open,
        // or if the log has not caught up with it yet
        if let Some(prompt) = follower.new_prompt() {
            let log = prompt.helper.as_ref().unwrap_or(&follower.log);
            if log.parser.is_open(prompt.fingerprint) || follower.marked > written {
                follower.prompt = Some(prompt);
                follower.state = State::NeedsYou;
            }
        }
        Ok(follower)
    }

    pub fn poll(&mut self) -> Vec<Event> {
        let mut events = Vec::new();
        // Before the logs, so an answer that is already there counts
        if let Some(prompt) = self.new_prompt() {
            self.prompt = Some(prompt);
            events.push(Event::NeedsYou);
        }
        if let Some(Prompt { fingerprint, helper: Some(helper) }) = &mut self.prompt {
            let answered = helper.new_lines().lines().fold(false, |answered, line| {
                helper.parser.parse(line);
                answered || helper.answers(*fingerprint)
            });
            if answered {
                self.prompt = None;
                events.push(Event::Working);
            }
        }
        events.extend(self.read_log());
        if let Some(state) = events.iter().rev().find_map(State::from_event) {
            self.state = state;
        }
        events
    }

    fn new_prompt(&mut self) -> Option<Prompt> {
        let path = self.marker.as_ref()?;
        let modified = fs::metadata(path).and_then(|m| m.modified()).ok()?;
        if self.marked == Some(modified) {
            return None;
        }
        let marker = Marker::read(path)?;
        self.marked = Some(modified);
        let helpers = self.path.with_extension("").join("subagents");
        let helper = marker.helper.map(|id| {
            let mut log = Log::near_the_end(helpers.join(format!("agent-{id}.jsonl")));
            // Catch up now, so earlier steps are not taken for an answer
            for line in log.new_lines().lines() {
                log.parser.parse(line);
            }
            log
        });
        Some(Prompt { fingerprint: marker.fingerprint, helper })
    }

    fn read_log(&mut self) -> Vec<Event> {
        let mut events = Vec::new();
        for line in self.log.new_lines().lines() {
            let mut found = self.log.parser.parse(line);
            if let Some(prompt) = &self.prompt {
                let over = self.log.parser.user_spoke
                    || found.contains(&Event::Done)
                    || (prompt.helper.is_none() && self.log.answers(prompt.fingerprint));
                if over {
                    self.prompt = None;
                } else {
                    // Other tools can carry on while one waits
                    found.retain(|event| *event != Event::Working);
                }
            }
            events.extend(found);
        }
        if let Some(state) = events.iter().rev().find_map(State::from_event) {
            self.state = state;
        }
        events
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
        let mut follower = Follower::open(&log, None).unwrap();
        assert_eq!((follower.state, follower.folder.as_str()), (State::Working, "shop"));
        assert!(follower.poll().is_empty());
    }

    #[test]
    fn a_line_written_in_two_pieces_is_read_once_whole() {
        let log = temp("pieces").join("a.jsonl");
        append(&log, &format!("{PROMPT}\n"));
        let mut follower = Follower::open(&log, None).unwrap();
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
        let mut follower = Follower::open(&log, None).unwrap();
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

    fn tool(id: &str, command: &str) -> String {
        format!(
            r#"{{"type":"assistant","message":{{"stop_reason":"tool_use","content":[{{"type":"tool_use","id":"{id}","name":"Bash","input":{{"command":"{command}"}}}}]}}}}"#
        ) + "\n"
    }

    fn result(id: &str) -> String {
        format!(
            r#"{{"type":"user","message":{{"content":[{{"type":"tool_result","tool_use_id":"{id}"}}]}}}}"#
        ) + "\n"
    }

    fn ask(markers: &Path, command: &str, helper: &str) {
        let print = crate::waiting::fingerprint("Bash", &serde_json::json!({"command": command}));
        fs::write(markers.join("a"), format!("{print:x} {helper}\n")).unwrap();
    }

    #[test]
    fn a_prompt_lasts_until_its_own_tool_finishes() {
        let dir = temp("prompt");
        let log = dir.join("a.jsonl");
        append(&log, &format!("{PROMPT}\n{}{}", tool("1", "ls"), tool("2", "rm x")));
        let mut follower = Follower::open(&log, Some(&dir)).unwrap();
        ask(&dir, "rm x", "");
        assert_eq!(follower.poll(), [Event::NeedsYou]);
        append(&log, &result("1"));
        assert!(follower.poll().is_empty());
        assert_eq!(follower.state, State::NeedsYou);
        assert_eq!(Follower::open(&log, Some(&dir)).unwrap().state, State::NeedsYou);
        append(&log, &result("2"));
        assert_eq!(follower.poll(), [Event::Working]);
        assert_eq!(Follower::open(&log, Some(&dir)).unwrap().state, State::Working);
    }

    #[test]
    fn a_prompt_is_noticed_before_its_tool_reaches_the_log() {
        let dir = temp("early");
        let log = dir.join("a.jsonl");
        append(&log, &format!("{PROMPT}\n"));
        let mut follower = Follower::open(&log, Some(&dir)).unwrap();
        ask(&dir, "rm x", "");
        assert_eq!(follower.poll(), [Event::NeedsYou]);
        append(&log, &tool("2", "rm x"));
        assert_eq!(follower.poll(), [Event::Ran("rm".into())]);
        assert_eq!(follower.state, State::NeedsYou);
        append(&log, r#"{"type":"user","message":{"content":"[Request interrupted by user]"}}"#);
        append(&log, "\n");
        assert_eq!(follower.poll(), [Event::Done]);
    }

    #[test]
    fn a_helper_agents_prompt_is_answered_in_its_own_log() {
        let dir = temp("helper");
        let log = dir.join("a.jsonl");
        append(&log, &format!("{PROMPT}\n{}", tool("1", "ls")));
        let helpers = dir.join("a/subagents");
        fs::create_dir_all(&helpers).unwrap();
        let markers = temp("helper-markers");
        append(&helpers.join("agent-h1.jsonl"), &(tool("8", "ls") + &result("8")));
        append(&helpers.join("agent-h1.jsonl"), &tool("9", "rm x"));
        let mut follower = Follower::open(&log, Some(&markers)).unwrap();
        ask(&markers, "rm x", "h1");
        assert_eq!(follower.poll(), [Event::NeedsYou]);
        append(&log, &result("1"));
        assert!(follower.poll().is_empty());
        append(&helpers.join("agent-h1.jsonl"), &result("9"));
        assert_eq!(follower.poll(), [Event::Working]);
    }

    #[test]
    fn opening_the_game_between_the_prompt_and_its_log_line_still_shows_it() {
        let dir = temp("between");
        let log = dir.join("a.jsonl");
        append(&log, &format!("{PROMPT}\n"));
        std::thread::sleep(Duration::from_millis(20));
        ask(&dir, "rm x", "");
        let mut follower = Follower::open(&log, Some(&dir)).unwrap();
        assert_eq!(follower.state, State::NeedsYou);
        append(&log, &tool("2", "rm x"));
        follower.poll();
        assert_eq!(follower.state, State::NeedsYou);
    }

    #[test]
    fn the_project_name_stays_when_the_agent_changes_folder() {
        let log = temp("folder").join("a.jsonl");
        append(&log, &format!("{{}}\n{PROMPT}\n{}\n", PROMPT.replace("/home/me/shop", "/tmp/elsewhere")));
        let mut follower = Follower::open(&log, None).unwrap();
        append(&log, &(PROMPT.replace("/home/me/shop", "/tmp/again") + "\n"));
        follower.poll();
        assert_eq!(follower.folder, "shop");
    }
}
