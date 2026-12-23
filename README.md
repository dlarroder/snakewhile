# snakewhile

Snake for your terminal, fed by what your coding agent is doing.

```sh
npx snakewhile
```

Run it in a second terminal while Claude Code works. There is nothing to set up.

```text
● working 2m 14s  shop  score 18  best 42
┌────────────────────────────────────────────┐
│                                            │
│     ██████████            ◆ auth.ts        │
│             ██                             │
│             ██████        ◆ git status     │
│   ▓▓▓▓▓▓                                   │
│   ▓▓▓▓▓▓                  ★ commit         │
│                •                           │
└────────────────────────────────────────────┘
edited auth.ts  space pause · R restart · Q quit
```

| Your agent | Your game |
| --- | --- |
| Runs a command | Food worth 2 |
| Edits a file | Food worth 3 |
| Commits | A star worth 10 |
| Fails its tests or checks | A wall goes up |
| Passes them | The walls come down, for 5 points |
| Finishes, or asks you something | The game pauses and beeps |

There is always a crumb worth 1, for when your agent is thinking.

## Keys

Arrows or WASD move, Space pauses, Enter resumes, R restarts, Tab watches your next agent, Q quits.

No agent running? Try `npx snakewhile --demo`.

## Privacy

It reads the session logs Claude Code keeps in `~/.claude/projects` (or `$CLAUDE_CONFIG_DIR`). It never changes them or your settings, never goes online, and only shows file names and short command names. Your best score is saved in `~/.snakewhile`.

## Limits

- Claude Code only, for now.
- It cannot tell when Claude Code is waiting for you to approve a command.
- The log format is not a public interface, so a Claude Code update could break it.

MIT
