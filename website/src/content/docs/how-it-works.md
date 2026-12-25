---
title: How It Works
description: How c9watch reads Claude Code, Codex and other coding-agent sessions — session registries, transcript files, status rules, IDE detection, and the Tauri architecture.
head:
  - tag: script
    attrs:
      type: application/ld+json
    content: '{"@context":"https://schema.org","@type":"BreadcrumbList","itemListElement":[{"@type":"ListItem","position":1,"name":"Home","item":"https://c9watch.mclee.dev"},{"@type":"ListItem","position":2,"name":"How It Works","item":"https://c9watch.mclee.dev/how-it-works/"}]}'
---

:::note[TL;DR]
c9watch reads these coding agents: <!-- harness:agents -->Claude Code, Codex, Cursor Agent, Pi, OpenCode, GitHub Copilot CLI (preview), Grok Build CLI (preview), oh-my-pi (preview) and Antigravity CLI (agy) (preview)<!-- /harness:agents -->. All of them are found from the files, databases and processes they leave on your machine, with no setup. OpenCode is read from its own database, read-only; an OpenCode server you connect is read instead. A Rust core turns what it reads into one session list for the desktop app and the CLI.
:::

c9watch is a native macOS desktop app built with Tauri (Rust + Svelte), plus a `c9watch` CLI for macOS and Linux. It finds sessions by reading local files and OS processes. It has no telemetry and needs no API key. Finding and reading sessions makes no request to the internet. It asks two services on your own machine, Codex's daemon and OpenCode's background service, whether a session waits for you; an OpenCode server you connect yourself is the exception and can be anywhere. Two other parts of the desktop app use the network: the subscription usage meters (for Cursor, a request to Cursor's API) and the update check.

## Architecture overview

The app has two layers: a Rust backend that handles process scanning, file parsing, and system integration, and a Svelte frontend that reactively renders the UI. They communicate via Tauri's IPC bridge (commands and events).

### Project structure

```
c9watch/
├── src/                        # SvelteKit frontend
│   ├── routes/
│   │   ├── (app)/              # Main window (Monitor, Review, History, Cost, Memory, Settings)
│   │   └── popover/            # Tray popover window
│   └── lib/
│       ├── components/         # Svelte components
│       ├── stores/             # Reactive state
│       ├── data/               # Data layer: Tauri, WebSocket and demo transports
│       └── types.ts            # TypeScript types
└── src-tauri/
    ├── src/                    # Desktop shell (Tauri): windows, tray, notifications, WebSocket server
    └── core/src/               # c9watch-core: used by the app and the CLI (no Tauri)
        ├── cli/                # The `c9watch` commands
        ├── engine/             # Poll loop and index worker
        ├── harness/            # Registry of supported agents
        ├── jump.rs             # Goes to a session's terminal tab or pane
        └── session/
            ├── adapters/       # One adapter per agent (the provider contract)
            ├── enrichment.rs   # Merges every agent into one session list
            ├── file_events.rs  # Notices when an agent writes
            ├── activity.rs     # What a session did
            ├── review.rs       # Review cards
            ├── local_index/    # What stays after transcripts are deleted
            ├── history.rs      # Past sessions and deep search
            └── cost.rs         # Cost aggregation
```

## Providers

Each agent keeps its sessions in a different place, so c9watch has one reader for each. Every session carries a `provider` key, which the CLI prints and `--provider` filters on.

| Agent | `provider` | Where c9watch reads sessions | How it knows a session is live |
|---|---|---|---|
| Claude Code | `claudeCode` | `claude agents --json`, `~/.claude/sessions/`, and the transcripts in `~/.claude/projects/` | Claude Code's own registry, checked against the running process. Older Claude Code versions without `claude agents --json` are found by a process scan. |
| Codex (app and CLI) | `codex` | Rollout files in `~/.codex/sessions/`, plain or compressed by Codex (`.jsonl.zst`) | For terminal sessions, a Codex process holds the rollout open, or the rollout was written in the last 10 seconds; otherwise how recently it was written. |
| Cursor Agent | `cursor` | Transcripts in `~/.cursor/projects/*/agent-transcripts/`; `state.vscdb` (read-only) for the title, folder and model | For the Agent CLI, a process holds its chat store open, or the transcript was written in the last 10 seconds; otherwise how recently the transcript was written. |
| Pi | `pi` | Transcripts in `~/.pi/agent/sessions/` | How recently the transcript was written, limited by the number of `pi` processes running in the same folder. |
| OpenCode | `opencode` | OpenCode's own database, `~/.local/share/opencode/opencode.db`, read-only. An OpenCode 1 server you connect (Settings → Integration, or `C9WATCH_OPENCODE_URL`) is read instead. | An `opencode` process runs, and the session has a turn in flight or was written in the last 30 minutes. |
| GitHub Copilot CLI (preview) | `copilot` | `events.jsonl` in each folder of `~/.copilot/session-state/` | The session's lock file names a running Copilot process. Older versions without that file: 30 minutes after the last write when idle, 4 hours when working or waiting for you. |
| Grok Build CLI (preview) | `grokBuild` | 1.x: `events.jsonl` in `~/.grok/sessions/*/<session>/`. 2.x: `meta.json` and `session.sqlite` (read-only) in `~/.grok/agent-host/sessions/<session>/` | 1.x: the session is in `~/.grok/active_sessions.json` and its process runs. 2.x: an agent host process runs; a running turn needs the host that serves it; an idle session is listed for 30 minutes after its last write. |
| oh-my-pi (preview) | `omp` | Transcripts in `~/.omp/agent/sessions/` | As for Pi, with `omp` processes. |
| Antigravity CLI (preview) | `antigravity` | One database per conversation in `~/.gemini/antigravity-cli/conversations/`, read-only | An `agy` process has the conversation open. |

A program c9watch has no reader for can report its own status with [`c9watch report`](https://github.com/minchenlee/c9watch/blob/main/docs/report.md); Qwen Code is supported that way (preview).

What each agent supports (history, cost, needs-you alerts, stop) is on the [Compatibility](/compatibility/) page.

## Live monitoring

The desktop app watches the folders the agents write to and looks again as soon as one changes, at most twice a second. A poll every 3.5 seconds covers what a file change does not show, such as a process that ended. While the app runs, the CLI's `list`, `status` and `tree` get their answer from it. Otherwise the CLI runs the same detection once for each `list` or `status` call, and every 2 seconds by default for `watch` and `wait`. Each pass:

1. **Detect** — Each provider's reader lists its live sessions, as in the table above. The CLI's `--provider` flag skips the readers you leave out.
2. **Read the latest state** — For file-based agents, the newest transcript entries give the current conversation state. For OpenCode and Antigravity CLI, their databases do.
3. **Determine the status** — One of four values, the same in the app and in the CLI's JSON:
   - **Working** (`Working`) — the agent is generating a response or running a tool
   - **Needs Attention** (`NeedsAttention`) — the agent waits for you: a permission prompt or a question
   - **Idle** (`WaitingForInput`) — the turn ended and the agent waits for your next prompt
   - **Connecting** (`Connecting`) — the session is starting, or c9watch cannot tell its status; the app shows the second case as Unknown
4. **Push** — The desktop app emits the session list as Tauri events, which the Svelte frontend subscribes to. `watch` prints one JSON line per change.

How the status is decided depends on the agent:

- **Claude Code** — from `claude agents --json` (busy, idle, waiting) and the transcript. The optional hook bridge reports permission prompts directly.
- **Codex** — from the rollout's turn lifecycle. A question or permission request shows at once. Codex writes no record while an approval is open, so c9watch asks Codex's background daemon, which runs the plain `codex` terminal sessions. Sessions outside it (`codex exec`, the IDE extension, the desktop app) use a heuristic: an escalated command with no later record for 35 seconds.
- **Cursor Agent** — from the records in the transcript: a message record means working, a `turn_ended` record means idle. `state.vscdb` can also mark a chat as generating, which counts as working. The transcript's modification time only decides when the card expires. No needs-attention state: no approval signal is known in the transcript.
- **Pi** — working while a tool call is pending, while the last message is the user's, or while the last message is less than 2 minutes old; otherwise idle. No needs-attention state: Pi has no approval step.
- **OpenCode** — from the database: a turn in flight is Working, a finished turn is idle. A permission prompt or a question is not in the database, so c9watch asks OpenCode's local background service about it. A TUI started with `--standalone` does not register that service, and its prompts show as Working.
- **GitHub Copilot CLI** (preview) — from the events in `events.jsonl`: a prompt, a turn or a running tool is Working; an `ask_user` question or an open permission request is Needs Attention (before Copilot CLI 1.0.128, a permission request counts only after 35 seconds); the end of a turn, an interrupt or an error is idle. An event c9watch cannot read makes the status unknown.
- **Grok Build CLI** (preview, not yet checked against a real record) — 1.x: from `events.jsonl`, read as the open-source Grok Build describes it: a turn that started and has not ended is Working; a permission check still open after 35 seconds, outside yolo mode, is Needs Attention (a guess: Grok Build writes the check before it decides whether to ask, and in auto mode a model decides first, for up to 30 seconds by default); an ended turn is idle. 2.x: from the last turn record in `session.sqlite`: completed is idle, running is Working while its agent host runs. Any other record, a store c9watch cannot read, or a 2.x turn with nothing written for 10 minutes, makes the status unknown. 2.x writes no record of a wait for approval, so it has no Needs Attention state.
- **oh-my-pi** (preview) — as Pi, but it writes a record when it waits for you, so an open tool approval or an `ask` question is Needs Attention.
- **Antigravity CLI** (preview) — from the last step of the conversation: a step that waits for an approval or an answer is Needs Attention, a running step is Working, an answered prompt is idle.

The [accuracy matrix](https://github.com/minchenlee/c9watch/blob/main/docs/accuracy-matrix.md) lists what a test proves for each agent in each situation.

By default the UI puts sessions that need attention first. Each session card shows metadata from the session data, such as the model name, project path and git branch.

## IDE detection

When you click "Open" on a session, c9watch needs to find the parent terminal or IDE. This works for Claude Code sessions only; no other agent's sessions can be opened from c9watch. It does this by:

1. Walking up the process tree from the agent's process to find the parent application
2. Matching the parent binary name against a known list of terminals and IDEs
3. For JetBrains IDEs, checking three resolution tiers: Toolbox scripts directory, user Applications, and system Applications

c9watch then goes to the exact place inside that application when the application has a way to do it:

- **Terminal.app, iTerm2, Ghostty 1.4+**: it matches the session's tty to a tab and selects that tab.
- **tmux and Herdr**: it reads the pane id from the session's environment, selects that pane, and then brings the terminal that shows the tmux or Herdr client to the front.
- **WezTerm and kitty**: it reads the pane or window id from the session's environment and asks the terminal's own CLI to focus it. kitty needs its remote control turned on.
- **VS Code, Cursor, Zed, JetBrains**: it opens the project window. It does not select the integrated terminal.
- **Warp and other terminals**: it brings the application to the front.

See [Where Open takes you](/features/#where-open-takes-you) for the table.

JetBrains IDEs it knows: IntelliJ IDEA, PyCharm, WebStorm, PhpStorm, GoLand, CLion, Rider, RubyMine, RustRover, DataGrip, Android Studio, Aqua and Fleet.

## Session history

The history feature works in two stages:

1. **List** — Past sessions of Claude Code, Codex, Cursor Agent, Pi and oh-my-pi are listed with their project, title and time, newest first.
2. **Deep search** — As you type, the transcripts of those agents are searched too. A file that does not contain the text is skipped without being parsed.

A result opens the conversation at the matching message. OpenCode, Copilot CLI, Grok Build CLI and Antigravity CLI sessions are not in history or search.

Agents delete old transcripts, so the app also fills a [local index](https://github.com/minchenlee/c9watch/blob/main/docs/local-index.md), a SQLite file in its data folder. It keeps each session's metadata, cost per day and activity summary, and never prompts, messages or command text. A session whose transcript is gone stays in History with a "Transcript removed" badge.

## Review cards

For Claude Code and Codex, c9watch reads what a session did from its records: prompts, file edits, commands, subagents and waits, in time order. The review card applies fixed rules to that list, for example "the last test run failed and the agent's last message says the tests pass". A test result comes from the exit status and from the summary the test tool printed. When neither says it, the result stays unknown. No model is asked, and nothing is sent anywhere. The Changes view compares the session's files with the commit that was checked out when the session started, using your local git. The rules are listed in [the CLI reference](https://github.com/minchenlee/c9watch/blob/main/docs/cli.md#review--check-a-session-before-you-trust-it).

## Cost tracking

The cost tracker covers Claude Code, Codex, Pi and oh-my-pi. The other agents have no cost data. It reads the token usage recorded in each transcript: model, input, output, and cache reads and writes. A message counts once, and a subagent's usage counts toward the session that started it.

Claude Code and Codex costs come from per-model price tables in `session/cost.rs`. Pi and oh-my-pi record their own cost, so no price table is used. Files that did not change are not read again, and of a large Claude Code transcript that grew, only the new part is.

## Tray popover

The menu bar popover is a native macOS `NSPanel` configured with:

- `NSWindowStyleMask.nonactivatingPanel` — doesn't steal focus from your terminal
- `NSWindowLevel.popUpMenu` — appears above full-screen apps
- Custom positioning relative to the tray icon

The popover content is a separate Svelte route (`/popover`) loaded in a second Tauri webview, with its own optimized layout for the smaller window size.

## Phone or another browser

c9watch includes a WebSocket server (`tokio-tungstenite`) on port 9210. It listens on this Mac only until you turn on LAN access in Settings → Remote access. Then:

1. Connect Mobile shows a one-time code, valid for 5 minutes, and a QR code that carries it
2. The device exchanges the code for a token and keeps the token
3. The device receives session cards in real time. Conversations and opening a terminal are separate settings, off by default

LAN traffic is plain `ws://` and not encrypted. See [the remote access guide](https://github.com/minchenlee/c9watch/blob/main/docs/mobile-migration-c0h.md).

## Tech stack

| Layer | Technology |
|---|---|
| Desktop framework | [Tauri 2](https://v2.tauri.app/) |
| Frontend | [SvelteKit](https://svelte.dev/) + [Svelte 5](https://svelte.dev/docs/svelte/overview) |
| Backend | Rust |
| Process discovery | [sysinfo](https://crates.io/crates/sysinfo) |
| WebSocket server | [tokio-tungstenite](https://crates.io/crates/tokio-tungstenite) |
| Design system | Vercel Noir (true black, [Geist](https://vercel.com/font) fonts) |
