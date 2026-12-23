# snakewhile

Snake for your terminal, fed by what your coding agent is doing.

```sh
npx snakewhile
```

Run it in a second terminal while Claude Code works. There is nothing to set up.

![A snake eating files and commands as Claude Code works on this repo](https://raw.githubusercontent.com/dlarroder/snakewhile/main/docs/snakewhile.gif)

| Your agent | Your game |
| --- | --- |
| Runs a command | Food worth 2 |
| Edits a file | Food worth 3 |
| Commits | A star worth 10 |
| Fails its tests or checks | A wall goes up |
| Passes them | The walls come down, for 5 points |
| Finishes, or asks you something | The game pauses and beeps |

There is always a crumb worth 1, for when your agent is thinking. The snake speeds up as it eats, and when you crash you get a recap of what your agent did that round.

## Pause for approvals

The game can also pause when Claude Code asks for your approval. That needs a one-time setup:

```sh
npx snakewhile setup
```

It shows the hook it will add to your Claude Code settings and asks before saving. The hook only leaves a marker in `~/.snakewhile` for the game. It never approves or denies anything, and never saves the command. Undo it with `npx snakewhile setup --remove`.

## Keys

Arrows or WASD move, Space pauses, Enter resumes, R restarts, Tab watches your next agent, Q quits.

No agent running? Try `npx snakewhile --demo`.

## Privacy

It reads the session logs Claude Code keeps in `~/.claude/projects` (or `$CLAUDE_CONFIG_DIR`). It never changes them, never goes online, and only shows file names and short command names. Your settings change only if you run `setup` and say yes. Your best score is saved in `~/.snakewhile`.

## Limits

- Claude Code only, for now.
- It cannot tell when Claude Code is waiting for you to approve a command unless you run `setup`.
- The log format is not a public interface, so a Claude Code update could break it.

MIT
