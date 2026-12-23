//! `snakewhile setup`: asks, then adds or removes the hook in Claude Code's settings.

use std::io::{self, IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::{env, fs};

use serde_json::{Map, Value, json};

use crate::{sessions, waiting};

const EVENT: &str = "PermissionRequest";

pub fn run(remove: bool) -> Result<(), String> {
    let settings = sessions::claude_folder().ok_or("could not find your home folder")?.join("settings.json");
    let home = waiting::home().ok_or("could not find your home folder")?;
    let program = home.join("bin").join(format!("snakewhile{}", env::consts::EXE_SUFFIX));
    if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
        return Err("setup needs a terminal, so it can ask first".into());
    }

    let shown = settings.display();
    let mut current = read(&settings)?;
    if remove {
        if !take_out(&mut current) {
            println!("Nothing to remove: snakewhile is not in {shown}");
            return Ok(());
        }
        if !confirm(&format!("Remove snakewhile's hook from {shown}?"))? {
            return Ok(());
        }
        // Claude Code may have changed the file while the question was open
        current = read(&settings)?;
        take_out(&mut current);
        write(&settings, &current)?;
        for folder in ["bin", "waiting"] {
            let _ = fs::remove_dir_all(home.join(folder));
        }
        println!("Removed. Your best score is still in {}", home.display());
        return Ok(());
    }

    if put_in(&mut current, &program)? {
        println!("Claude Code can tell snakewhile when it needs your approval, so the game can pause.\n");
        println!("This adds a hook to {shown}:\n");
        println!("{:#}\n", json!({"hooks": {EVENT: [entry(&program)]}}));
        println!("It only leaves a marker in {}.", home.display());
        println!("It never approves or denies anything, and never saves the command.\n");
        if !confirm("Add it?")? {
            return Ok(());
        }
    }
    install(&program).map_err(|e| format!("could not write {}: {e}", program.display()))?;
    current = read(&settings)?;
    if put_in(&mut current, &program)? {
        write(&settings, &current)?;
    }
    println!("Ready. The game now pauses when Claude Code asks for approval.");
    println!("If a session that is already open doesn't pause it, restart that session.");
    println!("To undo this, run: snakewhile setup --remove");
    Ok(())
}

/// Whether the hook is in the settings. Unreadable settings count as yes: setup could not help.
pub fn is_on() -> bool {
    let settings = sessions::claude_folder().map(|folder| read(&folder.join("settings.json")));
    let Some(Ok(settings)) = settings else { return true };
    let groups = settings["hooks"][EVENT].as_array().into_iter().flatten();
    groups.filter_map(|group| group["hooks"].as_array()).flatten().any(is_ours)
}

fn confirm(question: &str) -> Result<bool, String> {
    print!("{question} [y/N] ");
    let mut answer = String::new();
    io::stdout().flush().and_then(|()| io::stdin().read_line(&mut answer)).map_err(|e| e.to_string())?;
    let yes = matches!(answer.trim().to_ascii_lowercase().as_str(), "y" | "yes");
    if !yes {
        println!("Nothing changed.");
    }
    Ok(yes)
}

/// npx keeps programs in a cache it may clear, so the hook gets a copy that stays put.
fn install(program: &Path) -> io::Result<()> {
    fs::create_dir_all(program.parent().unwrap_or(program))?;
    let new = program.with_extension("new");
    fs::copy(env::current_exe()?, &new)?;
    fs::rename(new, program)
}

fn read(settings: &Path) -> Result<Value, String> {
    let text = match fs::read_to_string(settings) {
        Ok(text) => text,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(json!({})),
        Err(e) => return Err(format!("could not read {}: {e}", settings.display())),
    };
    if text.trim().is_empty() {
        return Ok(json!({}));
    }
    serde_json::from_str(&text)
        .map_err(|e| format!("{} is not valid JSON, so it was left alone: {e}", settings.display()))
}

fn write(settings: &Path, value: &Value) -> Result<(), String> {
    // Follow a link, as in a dotfiles repo, instead of replacing it
    let target = fs::canonicalize(settings).unwrap_or_else(|_| settings.to_owned());
    let new = target.with_extension("json.snakewhile");
    let save = || -> io::Result<()> {
        fs::create_dir_all(target.parent().unwrap_or(&target))?;
        fs::write(&new, format!("{value:#}\n"))?;
        if let Ok(old) = fs::metadata(&target) {
            fs::set_permissions(&new, old.permissions())?;
        }
        fs::rename(&new, &target)
    };
    save().map_err(|e| {
        let _ = fs::remove_file(&new);
        format!("could not save {}: {e}", settings.display())
    })
}

fn entry(program: &Path) -> Value {
    json!({"hooks": [{"type": "command", "command": program, "args": ["hook"], "async": true}]})
}

fn is_ours(hook: &Value) -> bool {
    let program = hook["command"].as_str().map(PathBuf::from).unwrap_or_default();
    hook["args"] == json!(["hook"]) && program.file_stem().is_some_and(|name| name == "snakewhile")
}

/// Returns false when the hook is already there.
fn put_in(settings: &mut Value, program: &Path) -> Result<bool, String> {
    let wrong = "has a \"hooks\" setting snakewhile does not understand, so it was left alone";
    let list = settings
        .as_object_mut()
        .map(|s| s.entry("hooks").or_insert_with(|| Value::Object(Map::new())))
        .and_then(Value::as_object_mut)
        .map(|hooks| hooks.entry(EVENT).or_insert_with(|| json!([])))
        .and_then(Value::as_array_mut)
        .ok_or_else(|| format!("settings.json {wrong}"))?;
    let there = list.iter().filter_map(|group| group["hooks"].as_array()).flatten();
    if there.filter(|hook| is_ours(hook)).any(|hook| hook["command"] == json!(program)) {
        return Ok(false);
    }
    list.push(entry(program));
    Ok(true)
}

/// Returns false when there was nothing to take out. Leaves no empty lists behind.
fn take_out(settings: &mut Value) -> bool {
    let Some(hooks) = settings.get_mut("hooks").and_then(Value::as_object_mut) else { return false };
    let Some(list) = hooks.get_mut(EVENT).and_then(Value::as_array_mut) else { return false };
    let mut found = false;
    list.retain_mut(|group| {
        let Some(inner) = group.get_mut("hooks").and_then(Value::as_array_mut) else { return true };
        let before = inner.len();
        inner.retain(|hook| !is_ours(hook));
        found |= inner.len() < before;
        inner.len() == before || !inner.is_empty()
    });
    if found && list.is_empty() {
        hooks.shift_remove(EVENT);
        if hooks.is_empty() {
            settings.as_object_mut().map(|s| s.shift_remove("hooks"));
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adding_twice_changes_nothing_and_removing_restores_the_file() {
        let program = Path::new("/home/me/.snakewhile/bin/snakewhile");
        for text in [
            r#"{"theme":"dark","agent":1}"#,
            r#"{"z":1,"hooks":{"Stop":[],"PermissionRequest":[{"matcher":"Bash","hooks":[{"type":"command","command":"mine"}]}]},"a":2}"#,
        ] {
            let mut settings: Value = serde_json::from_str(text).unwrap();
            assert_eq!(put_in(&mut settings, program), Ok(true));
            assert_eq!(put_in(&mut settings, program), Ok(false));
            assert!(take_out(&mut settings));
            assert!(!take_out(&mut settings));
            assert_eq!(settings.to_string(), text);
        }
    }

    #[test]
    fn unexpected_settings_are_refused() {
        for text in ["[]", r#"{"hooks":[]}"#, r#"{"hooks":{"PermissionRequest":{}}}"#] {
            assert!(put_in(&mut serde_json::from_str(text).unwrap(), Path::new("/x/snakewhile")).is_err());
        }
    }

    #[test]
    fn a_broken_file_is_reported_and_a_missing_one_is_empty() {
        let path = env::temp_dir().join(format!("snakewhile-{}-settings.json", std::process::id()));
        assert_eq!(read(&path), Ok(json!({})));
        fs::write(&path, "{ // note\n}").unwrap();
        assert!(read(&path).unwrap_err().contains("left alone"));
        write(&path, &json!({"b": 1, "a": 2})).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "{\n  \"b\": 1,\n  \"a\": 2\n}\n");
    }
}
