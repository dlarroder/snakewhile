# snakewhile: design

Snake for your terminal, fed by what your coding agent is doing. A fun break project, shipped on npm, that people actually use.

## What it does

- `npx snakewhile` in a second terminal pane follows the most recently active Claude Code session. No setup, and no settings changed.
- Food: crumb 1 point, command 2, edited file 3, commit 10. There is always a crumb.
- Failed checks raise a wall. Passing checks clear every wall for 5 points.
- The game pauses and beeps when the agent finishes or asks a question, and pauses when the terminal loses focus.
- Tab switches between agents. The best score is saved.

## Approaches

1. **Read the session log (chosen).** Claude Code writes one live. Needs no setup and cannot slow the agent, but cannot see when a command is waiting for approval, and the log format is not a public contract.
2. **Claude Code hooks.** Would see approval requests, but must edit the user's settings and run on every tool call. Could be added later as an option.

It ships as a standalone Rust program with prebuilt npm packages per platform, so users do not need Rust.

## Rules for the builder

- Never write to Claude's files, never use the network, never show prompts or command arguments: only file names and short command names.
- Strip control characters from anything read from a log before drawing it.
- Unknown or malformed log lines are ignored, never fatal.
- Always restore the terminal: on quit, crash and termination signals.

## Not in the first version

Other agents, opening by itself, other games, online scores.
