//! Approval prompts. The session log does not show them, so `snakewhile setup` adds a Claude Code
//! hook that runs `snakewhile hook`, which leaves a marker here for the game to find.

use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};
use std::{env, fs};

use serde_json::Value;

const KEEP: Duration = Duration::from_secs(24 * 60 * 60);

/// Where snakewhile keeps its own files.
pub fn home() -> Option<PathBuf> {
    Some(env::home_dir()?.join(".snakewhile"))
}

pub fn folder() -> Option<PathBuf> {
    Some(home()?.join("waiting"))
}

/// Identifies a tool call without keeping what it does. FNV-1a, so every version agrees.
pub fn fingerprint(tool: &str, input: &Value) -> u64 {
    let mut input = input.clone();
    input.sort_all_objects();
    format!("{tool}\n{input}")
        .bytes()
        .fold(0xcbf2_9ce4_8422_2325, |hash, byte| (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3))
}

#[derive(Debug, PartialEq, Eq)]
pub struct Marker {
    pub fingerprint: u64,
    /// Set when a helper agent is asking, whose steps are in a log of their own.
    pub helper: Option<String>,
}

impl Marker {
    pub fn read(path: &Path) -> Option<Self> {
        let text = fs::read_to_string(path).ok()?;
        let (fingerprint, helper) = text.strip_suffix('\n')?.split_once(' ')?;
        Some(Self {
            fingerprint: u64::from_str_radix(fingerprint, 16).ok()?,
            helper: is_id(helper).then(|| helper.to_owned()),
        })
    }
}

/// Ids become file names, so nothing that could point elsewhere is allowed.
fn is_id(text: &str) -> bool {
    !text.is_empty() && text.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
}

/// Runs inside Claude Code: says nothing and never fails, so it cannot affect the prompt.
pub fn hook() {
    let mut input = String::new();
    if let Some(folder) = folder()
        && io::stdin().read_to_string(&mut input).is_ok()
        && let Ok(request) = serde_json::from_str(&input)
    {
        let _ = mark(&folder, &request);
    }
}

fn mark(folder: &Path, request: &Value) -> io::Result<()> {
    let Some(session) = request["session_id"].as_str().filter(|id| is_id(id)) else { return Ok(()) };
    fs::create_dir_all(folder)?;
    for old in fs::read_dir(folder)?.flatten() {
        let modified = old.metadata().and_then(|m| m.modified());
        if modified.is_ok_and(|at| SystemTime::now().duration_since(at).unwrap_or_default() > KEEP) {
            let _ = fs::remove_file(old.path());
        }
    }
    let tool = request["tool_name"].as_str().unwrap_or_default();
    let helper = request["agent_id"].as_str().unwrap_or_default();
    fs::write(folder.join(session), format!("{:x} {helper}\n", fingerprint(tool, &request["tool_input"])))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_marker_survives_the_trip_and_holds_no_command() {
        let folder = env::temp_dir().join(format!("snakewhile-{}-marker", std::process::id()));
        let input = json!({"command": "rm secret", "description": "x"});
        mark(
            &folder,
            &json!({"session_id": "s-1", "tool_name": "Bash", "tool_input": input, "agent_id": "a1"}),
        )
        .unwrap();
        let same = json!({"description": "x", "command": "rm secret"});
        let marker = Marker::read(&folder.join("s-1")).unwrap();
        assert_eq!(marker, Marker { fingerprint: fingerprint("Bash", &same), helper: Some("a1".into()) });
        assert!(!fs::read_to_string(folder.join("s-1")).unwrap().contains("secret"));

        mark(&folder, &json!({"session_id": "../escape"})).unwrap();
        mark(&folder, &json!({})).unwrap();
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 1);
    }

    #[test]
    fn a_half_written_marker_is_not_believed() {
        let path = env::temp_dir().join(format!("snakewhile-{}-half", std::process::id()));
        for text in ["", "12ab", "12ab ", "zz \n"] {
            fs::write(&path, text).unwrap();
            assert_eq!(Marker::read(&path), None, "{text:?}");
        }
    }
}
