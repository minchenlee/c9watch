---
title: Features
description: "Everything c9watch can do: live status of your coding agents, a review card for what they did, search through past sessions, cost, and a JSON CLI."
head:
  - tag: script
    attrs:
      type: application/ld+json
    content: '{"@context":"https://schema.org","@type":"BreadcrumbList","itemListElement":[{"@type":"ListItem","position":1,"name":"Home","item":"https://c9watch.mclee.dev"},{"@type":"ListItem","position":2,"name":"Features","item":"https://c9watch.mclee.dev/features/"}]}'
---

:::note[TL;DR]
c9watch shows every coding-agent session on your machine: which one works, which one waits for you and for what. When a session says it is done, a review card shows what it changed and how its last test run ended. Past sessions are searchable, with what they cost. A desktop app is for you, a JSON CLI is for your agents, and both read the same sessions. No plugin and no setup.
:::

Claude Code and Codex get every feature on this page unless it says otherwise. The [Compatibility](/compatibility/) page lists what works for each of the other agents. The data in the pictures is made up.

## Works with what you already use

Start an agent from any terminal or IDE: VS Code, Zed, Ghostty, iTerm2, tmux, Terminal.app, a JetBrains IDE. c9watch finds the session from the files and the process the agent leaves on your machine, so you change no workflow and install no extension. New sessions appear within seconds and ended ones leave.

## Monitor

Every session has a status:

- **Working**: the agent is generating a response or running a tool
- **Needs Attention**: a tool needs your approval, or the agent asked you a question
- **Idle**: the agent waits for your next prompt
- **Unknown**: c9watch cannot tell, and says so instead of guessing

Sessions that need you come first.

![Monitor tab: sessions grouped by status, the ones that need you on top](/screenshots/monitor-tab.webp)

### What a session waits for

The card shows the command, file or question the agent is stopped on. Open it for the whole request, with the options of a question, and a button that takes you to the terminal to answer. Claude Code cards also say what happened while you were away: files edited, commands run, subagents finished.

### Views

- **Cards**, grouped by project or by status
- **Dense**: one tile per project, one row per session, with adjustable text size
- **Tree**: who started whom, from the links the agents record

Sort by attention, project or last activity. Settings → Monitor chooses what the cards show. Sessions in linked git worktrees group under their repository, with the worktree's name beside the branch.

![Dense view with 17 sessions in six projects](/screenshots/monitor-dense.webp)

### Find and keys

`/` finds a session. `N` opens the next one that waits for you, also from inside a conversation. Arrow keys move between sessions, `O` goes to the terminal, `?` lists every key.

## Conversation viewer

Open any session, live or past, to read the full conversation with formatted markdown, code blocks and inline images. Tool calls can be shown or hidden. The side panel has the messages, the agent's todos, its subagents and a summary of the session: files changed, commands run, time spent waiting for you, cost. `⌘F` searches inside the conversation.

The **Timeline** beside it lists every prompt, edit, command, subagent and wait in order, with durations and failures (Claude Code and Codex).

![Conversation viewer with a pending approval at the bottom](/screenshots/conversation-viewer.webp)

## Review

An agent can say "all tests pass" after a run that failed. The Review tab has a card for each recent Claude Code and Codex session:

- how the last test run ended, read from its exit status and its output, so `npm test | tail` counts too
- the files the agent edited, with line counts, and files that changed without a record of it
- the commands it ran
- flags, for example success claimed after a failing test run, a test that was skipped, files edited after the last passing run, a secret that was touched, or a force push to `main`
- notes: ordinary work that is good to know, such as an edit outside the project or a force push to another branch

What subagents ran and edited counts too, and is marked as theirs.

The flags are rules over the session's own records; no model is asked. Click one to open the timeline at that moment. No flag is not a pass, and the card never says that the work is right. It says what the record shows, for example "The last test run passed after the last code edit", or what is still open. You can edit the lists of sensitive paths and dangerous commands in Settings → Review.

![Review tab: the agent said the work was done, but the last test run failed](/screenshots/review-tab.webp)

### Changes

The git diff of everything the session changed, or of each edit on its own. Flagged edits are marked. Open a file in your editor, or in the diff tool git is set up with.

![Changes view: the diff of one file, with the edit made after the failing test run marked](/screenshots/review-changes.webp)

## Session control

- **Open** the terminal tab, pane or IDE window where the session runs
- **Stop** a session. c9watch asks first, and offers the resume command afterwards
- **Rename** a session
- **Resume** a past session: copy its command from History

Open, stop and rename work for Claude Code sessions.

### Where Open takes you

Open works for Claude Code sessions. c9watch has no process to focus for the other agents.

| Session runs in | Open goes to |
|---|---|
| Terminal.app, iTerm2, WezTerm, tmux, Herdr | The exact tab or pane |
| kitty | The exact window if kitty's remote control is on, else the app |
| Ghostty 1.4+ | The exact tab |
| Ghostty 1.3 | The exact tab if only one tab is in that directory, else the app |
| VS Code, Cursor, Zed, JetBrains | The project window, not the terminal panel |
| Warp, others | The app only |

For tmux and Herdr, c9watch selects the pane and then brings the terminal that shows it to the front. A detached tmux session has no window to show.

Details, limits and how each row was checked: [the jump matrix](https://github.com/minchenlee/c9watch/blob/main/docs/jump-matrix.md).

## Tray popover

Click the c9watch icon in the menu bar for the same sessions without opening the main window. It appears above full-screen apps.

<img src="/screenshots/tray-popover.webp" width="360" alt="Tray popover with active sessions and plan limits" />

## Notifications

A native macOS notification when a session needs you. Settings → Notifications chooses which events count: a finished reply, a question, a permission prompt.

## Subscription usage

Meters in the toolbar and the popover show how much of your Claude Code, Codex and Cursor plan limits you have used, how far into the window you are, and when it resets. Claude Code needs an optional status-line bridge.

## Phone or another browser

You can watch your sessions from a phone or another browser on the same network. This is off by default. Turn on LAN access in Settings → Remote access, then pair the device with a QR code or a one-time code from Connect Mobile. A paired device sees session cards only; conversations and opening a terminal are separate settings. The traffic is not encrypted, so use it only on a network you trust.

## History

Every past session of Claude Code, Codex, Cursor Agent, Pi and oh-my-pi in one list. Type to filter by title, prompt and project, and to search inside the conversations; a result opens at the matching message. Narrow it to a period, or group it by project or by tree.

Agents delete old transcripts (Claude Code after 30 days by default). c9watch keeps a [local index](https://github.com/minchenlee/c9watch/blob/main/docs/local-index.md) with each session's metadata, cost and activity summary, and never what was said, so History and Cost still show the session. Retention and Clear are in Settings → Integration.

![History tab: results for "retry" across agents and projects](/screenshots/history-tab.webp)

## Cost

What Claude Code, Codex, Pi and oh-my-pi sessions cost, per day, week or month. Click a bar to see that day by model and by project. Models are listed by version, and a subagent's cost counts toward the session that started it.

Claude Code and Codex costs are estimates from the tokens in the session records and a price table. They are not your subscription bill. Pi records its own cost.

![Cost tab: spending by model and by day](/screenshots/cost-tab.webp)

### Token distance

Your tokens as a stack of rice, one grain each, next to 22 landmarks from a two-story house to the Moon. **Share** makes a PNG.

![Token distance: a stack of rice past Angel Falls](/screenshots/token-distance-visualizer.webp)

## Memory

The memory files of Claude Code and Codex, by project.

![Memory tab with the memory files of one project](/screenshots/memory-tab.webp)

## CLI for agents

The same `c9watch` binary is a command-line tool that prints JSON, so another agent or a script can use it.

```bash
c9watch list --compact                # Active sessions
c9watch list --provider codex         # Only these agents
c9watch wait <key> --until needs-input # Block until a session needs you
c9watch watch --compact               # Stream status changes (NDJSON)
c9watch tree --compact                # Who started whom
c9watch view <key> --last 5           # Read a conversation
c9watch search "fix the auth bug"     # Search past sessions
c9watch activity <key> --since 30m    # What a session did (Claude Code, Codex)
c9watch review <key>                  # Its review card (Claude Code, Codex)
c9watch review <key> --changes        # What it changed in git
c9watch cost --daily                  # Spending
c9watch usage                         # Plan limits
c9watch open <key>                    # Go to the session's terminal or pane
c9watch self                          # The calling agent's own session
c9watch doctor                        # Are your agents' versions checked and readable?
```

The output is a [versioned contract](https://github.com/minchenlee/c9watch/blob/main/docs/cli-contract.md): `c9watch schema <command>` prints the JSON Schema. Every command is in [the CLI reference](https://github.com/minchenlee/c9watch/blob/main/docs/cli.md).

Install the CLI standalone (no GUI dependencies) on macOS or Linux:

```bash
curl -fsSL https://raw.githubusercontent.com/minchenlee/c9watch/main/install-cli.sh | bash
```

c9watch also ships with a **Claude Code skill**. Install it to let Claude Code auto-discover and use the CLI:

```bash
ln -s /path/to/c9watch/skills/c9watch-cli ~/.claude/skills/c9watch-cli
```

## When something looks wrong

- **Your agent was updated.** Settings → About & updates, or `c9watch doctor`, says whether c9watch was checked with your version of each agent and can read its records.
- **Paths cannot be read.** macOS needs Full Disk Access for c9watch to read the working folder of some processes. A banner links to the setting.
- **A session is missing.** `Cmd+Shift+D` opens a panel with the detection log.
