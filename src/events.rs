//! Turns lines of a Claude Code session log into things the game cares about.

use std::collections::HashMap;

use serde_json::Value;

use crate::waiting::fingerprint;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    Working,
    Done,
    NeedsYou,
    Edited(String),
    Ran(String),
    Committed,
    ChecksFailed,
    ChecksPassed,
}

struct Tool {
    fingerprint: u64,
    /// Only for commands whose result says how they went.
    command: Option<String>,
}

/// Remembers tools that have started but not finished.
#[derive(Default)]
pub struct Parser {
    open: HashMap<String, Tool>,
    /// Fingerprints of the tools that finished on the last line.
    pub finished: Vec<u64>,
    /// Whether the last line was the user talking or interrupting.
    pub user_spoke: bool,
}

impl Parser {
    pub fn parse(&mut self, line: &str) -> Vec<Event> {
        let mut events = Vec::new();
        self.finished.clear();
        self.user_spoke = false;
        let Ok(entry) = serde_json::from_str::<Value>(line) else {
            return events;
        };
        let content = &entry["message"]["content"];
        let blocks = content.as_array().map(Vec::as_slice).unwrap_or_default();
        match entry["type"].as_str() {
            Some("assistant") => {
                for block in blocks.iter().filter(|b| b["type"] == "tool_use") {
                    self.tool_started(block, &mut events);
                }
                if entry["message"]["stop_reason"] == "end_turn" {
                    events.push(Event::Done);
                }
            }
            Some("user") => {
                let text = content.as_str().or_else(|| blocks.iter().find_map(|b| b["text"].as_str()));
                if let Some(text) = text {
                    self.user_spoke = true;
                    let interrupted = text.starts_with("[Request interrupted");
                    events.push(if interrupted { Event::Done } else { Event::Working });
                }
                for block in blocks.iter().filter(|b| b["type"] == "tool_result") {
                    self.tool_finished(block, &mut events);
                }
            }
            _ => {}
        }
        events
    }

    pub fn is_open(&self, fingerprint: u64) -> bool {
        self.open.values().any(|tool| tool.fingerprint == fingerprint)
    }

    fn tool_started(&mut self, block: &Value, events: &mut Vec<Event>) {
        let input = &block["input"];
        let name = block["name"].as_str().unwrap_or_default();
        if let Some(id) = block["id"].as_str() {
            // A background command reports back before it has finished
            let judged = name == "Bash" && input["run_in_background"] != true;
            let command = input["command"].as_str().filter(|_| judged).map(str::to_owned);
            self.open.insert(id.to_owned(), Tool { fingerprint: fingerprint(name, input), command });
        }
        match name {
            "AskUserQuestion" | "ExitPlanMode" => {
                events.push(Event::NeedsYou);
            }
            "Edit" | "Write" | "MultiEdit" | "NotebookEdit" => {
                events.push(Event::Working);
                let path = input["file_path"].as_str().or_else(|| input["notebook_path"].as_str());
                if let Some(path) = path {
                    events.push(Event::Edited(label(base_name(path), 18)));
                }
            }
            "Bash" => {
                events.push(Event::Working);
                if let Some(command) = input["command"].as_str() {
                    events.push(Event::Ran(command_name(command)));
                }
            }
            _ => events.push(Event::Working),
        }
    }

    fn tool_finished(&mut self, block: &Value, events: &mut Vec<Event>) {
        events.push(Event::Working);
        let tool = block["tool_use_id"].as_str().and_then(|id| self.open.remove(id));
        let Some(tool) = tool else { return };
        self.finished.push(tool.fingerprint);
        let Some(command) = tool.command else { return };
        let errored = block["is_error"] == true;
        events.extend(check_result(&command, errored, &block["content"]));
        if !errored && is_commit(&command) {
            events.push(Event::Committed);
        }
    }
}

/// Text that is safe to draw: a log could hold terminal control codes.
pub fn label(text: &str, max: usize) -> String {
    let clean: String = text.chars().filter(|c| (' '..='~').contains(c)).take(max).collect();
    if clean.trim().is_empty() { "?".into() } else { clean }
}

pub fn base_name(path: &str) -> &str {
    path.trim_end_matches(['/', '\\']).rsplit(['/', '\\']).next().unwrap_or(path)
}

/// Drops the bodies of heredocs, which are files being written, not commands.
fn without_heredocs(command: &str) -> String {
    let mut kept = String::new();
    let mut until: Option<String> = None;
    for line in command.lines() {
        if let Some(end) = &until {
            if line.trim() == end {
                until = None;
            }
            continue;
        }
        kept.push_str(line);
        kept.push('\n');
        if let Some((_, rest)) = line.split_once("<<")
            && !rest.starts_with('<')
        {
            let word: String = rest
                .trim_start_matches('-')
                .trim_start()
                .chars()
                .filter(|c| !matches!(c, '\'' | '"' | '\\'))
                .take_while(|c| c.is_alphanumeric() || *c == '_')
                .collect();
            if !word.is_empty() {
                until = Some(word);
            }
        }
    }
    kept
}

/// Words that come before the real command, such as `until` or `X=1`.
fn leads_to_a_command(word: &str) -> bool {
    matches!(word, "if" | "elif" | "while" | "until" | "then" | "else" | "do" | "time" | "sudo" | "env")
        || word.split_once('=').is_some_and(|(name, _)| {
            !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        })
}

/// Words that start a piece of shell with no command in it.
fn is_shell_wording(word: &str) -> bool {
    matches!(word, "for" | "case" | "esac" | "done" | "fi" | "[" | "[[" | "}" | ")" | ":" | "true" | "false")
}

/// The words of each simple command in a shell line.
fn simple_commands(command: &str) -> Vec<Vec<String>> {
    without_heredocs(command)
        .split(['\n', ';', '|', '&'])
        .map(|part| {
            part.split_whitespace()
                .map(|w| w.trim_start_matches(['(', '{', '!']))
                .filter(|w| !w.is_empty())
                .skip_while(|w| leads_to_a_command(w))
                .map(str::to_owned)
                .collect::<Vec<_>>()
        })
        .filter(|words| !words.is_empty() && !words[0].starts_with('#') && !is_shell_wording(&words[0]))
        .collect()
}

pub fn command_name(command: &str) -> String {
    let commands = simple_commands(command);
    let dull =
        |w: &str| matches!(w, "cd" | "echo" | "printf" | "export" | "set" | "source" | "sleep" | "wait");
    let Some(words) = commands.iter().find(|w| !dull(&w[0])).or(commands.first()) else {
        return "command".into();
    };
    let program = base_name(&words[0]);
    let has_subcommand =
        matches!(program, "git" | "npm" | "pnpm" | "yarn" | "bun" | "cargo" | "go" | "gh" | "docker");
    match words.get(1) {
        Some(sub) if has_subcommand && sub.starts_with(|c: char| c.is_ascii_lowercase()) => {
            label(&format!("{program} {sub}"), 18)
        }
        _ => label(program, 18),
    }
}

fn is_check(command: &str) -> bool {
    const RUNNERS: [&str; 8] = ["vitest", "jest", "pytest", "tsc", "eslint", "biome", "mocha", "playwright"];
    let is_script = |w: &str| {
        ["test", "verify", "check", "typecheck", "lint"]
            .iter()
            .any(|s| w == *s || w.strip_prefix(s).is_some_and(|r| r.starts_with([':', '-'])))
    };
    simple_commands(command).iter().any(|words| {
        let mut rest = words[1..].iter().map(String::as_str);
        match base_name(&words[0]) {
            "cargo" => rest
                .find(|w| !w.starts_with(['-', '+']))
                .is_some_and(|w| matches!(w, "test" | "clippy" | "check" | "nextest")),
            "go" => matches!(rest.next(), Some("test" | "vet")),
            "node" => rest.any(|w| w == "--test"),
            "npm" | "pnpm" | "yarn" | "bun" | "npx" | "bunx" | "deno" => {
                while let Some(word) = rest.next() {
                    match word {
                        "--filter" | "-F" | "-C" | "--dir" | "--prefix" | "-w" => {
                            rest.next();
                        }
                        "run" | "exec" | "x" | "dlx" => {}
                        w if w.starts_with('-') => {}
                        w => return is_script(w) || RUNNERS.contains(&w),
                    }
                }
                false
            }
            program => RUNNERS.contains(&program),
        }
    })
}

fn is_commit(command: &str) -> bool {
    simple_commands(command).iter().any(|words| {
        let mut rest = words[1..].iter().map(String::as_str);
        if base_name(&words[0]) != "git" {
            return false;
        }
        while let Some(word) = rest.next() {
            match word {
                "-C" | "-c" => {
                    rest.next();
                }
                w if w.starts_with('-') => {}
                w => return w == "commit" && !rest.any(|w| w == "--dry-run"),
            }
        }
        false
    })
}

/// Splits a shell line into its commands, each with the separator that follows it.
fn steps(command: &str) -> Vec<(String, &'static str)> {
    let command = without_heredocs(command).replace("2>&1", "").replace("&>", ">");
    let mut steps = Vec::new();
    let mut rest = command.trim();
    while !rest.is_empty() {
        let end = rest.find(['\n', ';', '|', '&']).unwrap_or(rest.len());
        let (step, tail) = rest.split_at(end);
        let separator =
            ["&&", "||", "|", "&", ";", "\n"].into_iter().find(|s| tail.starts_with(s)).unwrap_or("");
        steps.push((step.to_owned(), separator));
        rest = tail[separator.len()..].trim_start();
    }
    steps
}

/// How a check went, or nothing when a failure could have gone unseen.
fn check_result(command: &str, errored: bool, content: &Value) -> Option<Event> {
    if !is_check(command) {
        return None;
    }
    let text = match content {
        Value::String(text) => text.clone(),
        Value::Array(parts) => parts.iter().filter_map(|p| p["text"].as_str()).collect::<Vec<_>>().join("\n"),
        _ => String::new(),
    };
    let text = without_colors(&text);
    if errored || reports_failure(&text) {
        return Some(Event::ChecksFailed);
    }
    let steps = steps(command);
    let checks: Vec<usize> = (0..steps.len()).filter(|&i| is_check(&steps[i].0)).collect();
    // `test && next` fails when the test does, unlike `test | next` or `test; next`
    let decides = |i: usize| steps[i..].iter().all(|(_, separator)| matches!(*separator, "&&" | ""));
    let prints_exit_code = |i: usize| {
        matches!(steps[i].1, ";" | "\n") && steps.get(i + 1).is_some_and(|(next, _)| next.contains("$?"))
    };
    let mut passed = !checks.is_empty() && checks.iter().all(|&i| decides(i));
    if checks.iter().any(|&i| prints_exit_code(i)) {
        let codes = printed_exit_codes(&text);
        if codes.iter().any(|&code| code > 0) {
            return Some(Event::ChecksFailed);
        }
        passed |= !codes.is_empty() && checks.iter().all(|&i| decides(i) || prints_exit_code(i));
    }
    passed |= reports_success(&text) && !checks.iter().any(|&i| may_hide_a_failure(&steps[i..]));
    passed.then_some(Event::ChecksPassed)
}

/// Whether a check is piped into something that could drop the line about a failure.
fn may_hide_a_failure(steps: &[(String, &str)]) -> bool {
    let piped = steps.iter().take_while(|(_, separator)| *separator == "|").count();
    let filters = &steps[1..steps.len().min(piped + 1)];
    let looks_for_failures = filters.iter().any(|(step, _)| {
        let step = step.to_ascii_lowercase();
        step.contains("fail") || step.contains("error")
    });
    filters.iter().any(|(step, _)| match step.split_whitespace().next() {
        Some("head" | "sed" | "awk") => true,
        Some("grep" | "rg" | "egrep") => !looks_for_failures,
        _ => false,
    })
}

/// Drops color codes, which would otherwise stick to the numbers after them.
fn without_colors(text: &str) -> String {
    let mut parts = text.split("\u{1b}[");
    let mut plain = parts.next().unwrap_or_default().to_owned();
    for part in parts {
        plain.push_str(
            part.trim_start_matches(|c: char| c.is_ascii_digit() || c == ';').get(1..).unwrap_or(""),
        );
    }
    plain
}

fn words(line: &str) -> Vec<&str> {
    line.split(|c: char| !c.is_ascii_alphanumeric()).filter(|w| !w.is_empty()).collect()
}

fn is_count(word: &str) -> bool {
    word.parse::<u32>().is_ok_and(|n| n > 0)
}

/// The codes printed by the likes of `echo "exit $?"`.
fn printed_exit_codes(text: &str) -> Vec<u32> {
    text.lines()
        .filter_map(|line| match words(line).as_slice() {
            [.., exit, code] if exit.eq_ignore_ascii_case("exit") => code.parse().ok(),
            _ => None,
        })
        .collect()
}

/// Looks for a pass in the output, for when the exit code belongs to another command.
fn reports_success(text: &str) -> bool {
    text.lines().any(|line| {
        let words = words(line);
        words.windows(2).any(|pair| {
            is_count(pair[0]) && matches!(pair[1], "passed" | "passing" | "pass")
                || pair[0] == "0" && matches!(pair[1], "errors" | "problems")
        }) || matches!(words[..], ["pass", n] | ["Checked", n, "file" | "files", ..] if is_count(n))
    })
}

/// Looks for a failure in the output itself, because `test | tail` hides it from the exit code.
fn reports_failure(text: &str) -> bool {
    text.lines().any(|line| {
        if line.contains("error TS") {
            return true;
        }
        let words = words(line);
        words.windows(2).any(|pair| {
            is_count(pair[0])
                && matches!(
                    pair[1],
                    "failed" | "failing" | "failures" | "failure" | "fail" | "errors" | "error"
                )
        }) || matches!(words[..], ["fail", n] if is_count(n))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn start(name: &str, input: Value) -> String {
        json!({"type": "assistant", "message": {"stop_reason": "tool_use", "content": [
            {"type": "tool_use", "id": "t", "name": name, "input": input}]}})
        .to_string()
    }

    fn finish(is_error: bool, content: Value) -> String {
        json!({"type": "user", "message": {"content": [
            {"type": "tool_result", "tool_use_id": "t", "is_error": is_error, "content": content}]}})
        .to_string()
    }

    fn outcome(command: &str, is_error: bool, output: &str) -> Vec<Event> {
        let mut parser = Parser::default();
        parser.parse(&start("Bash", json!({"command": command})));
        parser.parse(&finish(is_error, json!(output))).split_off(1)
    }

    #[test]
    fn edits_and_commands_become_food() {
        let mut parser = Parser::default();
        assert_eq!(
            parser.parse(&start("Edit", json!({"file_path": "/a/b/auth.ts"}))),
            [Event::Working, Event::Edited("auth.ts".into())]
        );
        assert_eq!(
            parser.parse(&start("Bash", json!({"command": "cd x && git status --short"}))),
            [Event::Working, Event::Ran("git status".into())]
        );
        assert_eq!(parser.parse(&start("Read", json!({}))), [Event::Working]);
    }

    #[test]
    fn the_agents_state_is_followed() {
        let mut parser = Parser::default();
        assert_eq!(parser.parse(&start("AskUserQuestion", json!({}))), [Event::NeedsYou]);
        let end = json!({"type": "assistant", "message": {"stop_reason": "end_turn", "content": []}});
        assert_eq!(parser.parse(&end.to_string()), [Event::Done]);
        let prompt = json!({"type": "user", "message": {"content": "hello"}});
        assert_eq!(parser.parse(&prompt.to_string()), [Event::Working]);
        let stop = json!({"type": "user", "message": {"content": [{"type": "text", "text": "[Request interrupted by user]"}]}});
        assert_eq!(parser.parse(&stop.to_string()), [Event::Done]);
    }

    #[test]
    fn check_results_come_from_the_exit_code_or_the_output() {
        assert_eq!(outcome("pnpm test", true, ""), [Event::ChecksFailed]);
        assert_eq!(outcome("pnpm test", false, "Tests  12 passed"), [Event::ChecksPassed]);
        assert_eq!(outcome("cargo test", false, "ok. 3 passed; 0 failed; 0 ignored"), [Event::ChecksPassed]);
        for output in [
            "Tests  2 failed | 10 passed",
            "test result: FAILED. 3 passed; 1 failed;",
            "a.ts(1,2): error TS2322: nope",
            "Found 3 errors in 2 files.",
            "# fail 1",
        ] {
            assert_eq!(outcome("pnpm test | tail -5", false, output), [Event::ChecksFailed], "{output}");
        }
    }

    #[test]
    fn a_hidden_exit_code_is_not_a_pass() {
        for (command, output) in [
            ("pnpm test | tail -1", "Duration 2.1s"),
            ("pnpm test; echo done", "done"),
            ("pnpm test || true", ""),
            ("pnpm lint\npnpm test", ""),
            ("pnpm test &", ""),
            // What was cut off could hold the failure
            ("cargo test 2>&1 | head -50", "test result: ok. 3 passed; 0 failed"),
            ("pnpm test | grep passing", "12 passing"),
            ("pnpm test | sed -n '1,20p'", "12 passed"),
            // This is the exit code of `tail`
            ("pnpm test | tail -1; echo \"exit $?\"", "exit 0"),
        ] {
            assert!(outcome(command, false, output).is_empty(), "{command}");
        }
    }

    #[test]
    fn a_pass_can_be_seen_in_the_output() {
        for (command, output) in [
            ("pnpm test 2>&1 | tail -5", "Tests  12 passed (12)"),
            ("bun test | tail -4", " 12 pass\n 0 fail"),
            ("pnpm test | tail -5", "\u{1b}[2m Tests \u{1b}[22m \u{1b}[1m\u{1b}[32m12 passed\u{1b}[39m"),
            ("npx biome check . | tail -3", "Checked 9 files in 9ms. No fixes applied."),
            ("node --test | tail -8", "# pass 4\n# fail 0"),
            ("cargo test; echo done", "ok. 3 passed; 0 failed"),
            ("pnpm test | grep -E \"passed|failed\"", "12 passed"),
            ("npx oxlint; pnpm lint | tail -3", "Found 2 warnings and 0 errors."),
            ("pnpm verify > log 2>&1; echo \"verify exit $?\"; tail -3 log", "verify exit 0\nbye"),
        ] {
            assert_eq!(outcome(command, false, output), [Event::ChecksPassed], "{command}");
        }
    }

    #[test]
    fn a_visible_exit_code_is_a_pass() {
        for command in ["cd a && pnpm test 2>&1", "cd a\npnpm test\n", "pnpm lint && pnpm test && echo ok"] {
            assert_eq!(outcome(command, false, ""), [Event::ChecksPassed], "{command}");
        }
    }

    #[test]
    fn more_failures_are_seen_in_the_output() {
        for (command, output) in [
            ("bun test | tail -4", " 11 pass\n 1 fail"),
            ("pnpm test | tail -5", "\u{1b}[31m2 failed\u{1b}[39m | \u{1b}[32m12 passed\u{1b}[39m"),
            ("npx biome check . | tail -3", "Checked 9 files in 9ms. No fixes applied.\nFound 2 errors."),
            ("node --test | tail -8", "ℹ pass 4\nℹ fail 1"),
            ("pnpm verify > log 2>&1; echo \"verify exit $?\"", "verify exit 1"),
            ("pnpm test; echo \"exit=$?\"", "exit=2"),
        ] {
            assert_eq!(outcome(command, false, output), [Event::ChecksFailed], "{command}");
        }
    }

    #[test]
    fn checks_are_recognised() {
        for yes in [
            "pnpm --filter @a/b typecheck",
            "npm run test:unit",
            "npx vitest run",
            "bun run verify",
            "cargo +nightly clippy",
            "node --test a.mjs",
            "CI=1 go test ./...",
            "pnpm exec tsc",
        ] {
            assert!(is_check(yes), "{yes}");
        }
        for no in [
            "npm install",
            "git checkout main",
            "ls test",
            "echo test",
            "cat > a.sh <<'EOF'\nnpm test\nEOF",
            "bun run testimonials",
        ] {
            assert!(!is_check(no), "{no}");
        }
    }

    #[test]
    fn only_real_successful_commits_count() {
        assert_eq!(outcome("git add . && git -C x commit -m 'y'", false, ""), [Event::Committed]);
        assert_eq!(outcome("git commit -m \"$(cat <<'EOF'\nfix\nEOF\n)\"", false, ""), [Event::Committed]);
        assert!(outcome("git commit -m y", true, "").is_empty());
        assert!(outcome("git log --grep commit", false, "").is_empty());
    }

    #[test]
    fn background_commands_are_not_judged() {
        let mut parser = Parser::default();
        parser.parse(&start("Bash", json!({"command": "pnpm test", "run_in_background": true})));
        assert_eq!(parser.parse(&finish(false, json!("running"))), [Event::Working]);
    }

    #[test]
    fn odd_lines_are_harmless() {
        let mut parser = Parser::default();
        for line in [
            "",
            "{broken",
            "[]",
            "null",
            "{\"type\":\"user\"}",
            "{\"type\":\"assistant\",\"message\":{\"content\":[1,null]}}",
        ] {
            assert!(parser.parse(line).is_empty(), "{line}");
        }
        assert_eq!(command_name(""), "command");
        assert_eq!(label("\u{1b}[2Jevil\u{7}", 18), "[2Jevil");
        assert_eq!(label("日本", 18), "?");
        assert_eq!(base_name("C:\\a\\b.rs"), "b.rs");
    }

    #[test]
    fn food_is_named_after_a_command_not_shell_wording() {
        for (command, name) in [
            ("until [ -s out.txt ]; do sleep 2; done; cat out.txt", "cat"),
            ("for f in *.rs; do rustfmt $f; done", "rustfmt"),
            ("if ! CI=1 npm test; then echo no; fi", "npm test"),
            ("sudo env A=1 make install", "make"),
            ("sleep 5", "sleep"),
            ("[ -f x ]", "command"),
        ] {
            assert_eq!(command_name(command), name, "{command}");
        }
        assert!(is_check("if ! CI=1 npm test; then exit 1; fi"));
    }
}
