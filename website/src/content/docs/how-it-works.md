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

c9watch is a native macOS desktop app built with Tauri (Rust + Svelte), plus a `c9watch` CLI for macOS and Linux. It finds sessions by reading local files and OS processes. It has no telemetry and needs no API key. Finding and reading sessions makes one kind of network call: to the OpenCode server you connect, if you connect one. Two other parts of the desktop app use the network: the subscription usage meters (for Cursor, a request to Cursor's API) and the update check.

## Architecture overview

The app has two layers: a Rust backend that handles process scanning, file parsing, and system integration, and a Svelte frontend that reactively renders the UI. They communicate via Tauri's IPC bridge (commands and events).

### Project structure

```
c9watch/
├── src/                        # SvelteKit frontend
│   ├── routes/
│   │   ├── (app)/              # Main dashboard (monitor, history, cost tabs)
│   │   └── popover/            # Tray popover window
│   └── lib/
│       ├── components/         # Svelte components
│       ├── stores/             # Reactive state management
│       ├── demo/               # Demo mode with mock data
│       ├── api.ts              # Tauri command wrappers
│       └── types.ts            # TypeScript type definitions
└── src-tauri/
    ├── src/                    # Desktop shell (Tauri)
    │   ├── lib.rs              # App setup, tray icon, NSPanel popover
    │   ├── polling.rs          # Background session detection loop
    │   ├── notifications.rs    # Desktop notifications
    │   └── web_server.rs       # WebSocket server for mobile clients
    └── core/src/               # c9watch-core: session readers and the CLI (no Tauri)
        ├── cli/                # The `c9watch` commands
        ├── actions.rs          # Stop/open session, IDE detection
        └── session/
            ├── adapters/       # One adapter per agent (the provider contract)
            ├── detector_cli.rs # Claude Code: `claude agents --json` registry
            ├── detector.rs     # Claude Code: process scan (older Claude Code)
            ├── parser.rs       # Claude Code JSONL parsing
            ├── status.rs       # Status from Claude Code transcript entries
            ├── codex.rs        # Codex rollouts
            ├── cursor.rs       # Cursor Agent transcripts
            ├── pi.rs           # Pi transcripts
            ├── opencode.rs     # OpenCode HTTP server (preview)
            ├── enrichment.rs   # Merges every provider into one session list
            ├── history.rs      # Session history index and deep search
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
| OpenCode (preview) | `opencode` | The HTTP API of one OpenCode server you connect (Settings → Integration, or `C9WATCH_OPENCODE_URL`) | The server lists it as busy or retrying, or as idle and updated in the last 30 minutes. c9watch does not look for OpenCode processes or files. |
| GitHub Copilot CLI (preview) | `copilot` | `events.jsonl` in each folder of `~/.copilot/session-state/` | How recently the log was written: 30 minutes when idle, 4 hours when working or waiting for you, and not after the session ended (`session.shutdown`). c9watch does not look for Copilot processes, so a killed Copilot CLI stays listed until then. |
| Grok Build CLI (preview) | `grokBuild` | 1.x: `events.jsonl` in `~/.grok/sessions/*/<session>/`. 2.x: `meta.json` and `session.sqlite` (read-only) in `~/.grok/agent-host/sessions/<session>/` | 1.x: the session is in `~/.grok/active_sessions.json` and its process runs. 2.x: an agent host process runs; a running turn needs the host that serves it; an idle session is listed for 30 minutes after its last write. |

What each agent supports (history, cost, needs-you alerts, stop) is on the [Compatibility](/compatibility/) page.

## Live monitoring

The desktop app runs a background polling loop (every 3.5 seconds). The CLI runs the same detection once for each `list` or `status` call, and every 2 seconds by default for `watch` and `wait`. Each pass:

1. **Detect** — Each provider's reader lists its live sessions, as in the table above. The CLI's `--provider` flag skips the readers you leave out.
2. **Read the latest state** — For file-based agents, the newest transcript entries give the current conversation state. For OpenCode, the server reports it.
3. **Determine the status** — One of four values, the same in the app and in the CLI's JSON:
   - **Working** (`Working`) — the agent is generating a response or running a tool
   - **Needs Attention** (`NeedsAttention`) — the agent waits for you: a permission prompt or a question
   - **Idle** (`WaitingForInput`) — the turn ended and the agent waits for your next prompt
   - **Connecting** (`Connecting`) — the session is starting, or has no activity yet
4. **Push** — The desktop app emits the session list as Tauri events, which the Svelte frontend subscribes to. `watch` prints one JSON line per change.

How the status is decided depends on the agent:

- **Claude Code** — from `claude agents --json` (busy, idle, waiting) and the transcript. The optional hook bridge reports permission prompts directly.
- **Codex** — from the rollout's turn lifecycle. A question or permission request shows at once. An approval for an escalated command is a heuristic: a tool call with no later record for 35 seconds.
- **Cursor Agent** — from the records in the transcript: a message record means working, a `turn_ended` record means idle. `state.vscdb` can also mark a chat as generating, which counts as working. The transcript's modification time only decides when the card expires. No needs-attention state: no approval signal is known in the transcript.
- **Pi** — working while a tool call is pending, while the last message is the user's, or while the last message is less than 2 minutes old; otherwise idle. No needs-attention state: Pi has no approval step.
- **OpenCode** — from the server's status: `busy` is Working, `idle` is idle, `retry`, an unknown status or an offline server is Connecting. No needs-attention state.
- **GitHub Copilot CLI** (preview) — from the events in `events.jsonl`, read as GitHub's published event schema describes them (not yet checked against a real record): a prompt, a turn or a running tool is Working; an `ask_user` question, or a permission request still open after 35 seconds, is Needs Attention (a guess: a request that a rule approves looks the same until it is answered); the end of a turn that asks for no tool, an interrupt or an error is idle. An event c9watch cannot read, or a turn with nothing written for 10 minutes, makes the status unknown.
- **Grok Build CLI** (preview, not yet checked against a real record) — 1.x: from `events.jsonl`, read as the open-source Grok Build describes it: a turn that started and has not ended is Working; a permission check still open after 35 seconds, outside yolo mode, is Needs Attention (a guess: Grok Build writes the check before it decides whether to ask, and in auto mode a model decides first, for up to 30 seconds by default); an ended turn is idle. 2.x: from the last turn record in `session.sqlite`: completed is idle, running is Working while its agent host runs. Any other record, a store c9watch cannot read, or a 2.x turn with nothing written for 10 minutes, makes the status unknown. 2.x writes no record of a wait for approval, so it has no Needs Attention state.

The [accuracy matrix](https://github.com/minchenlee/c9watch/blob/main/docs/accuracy-matrix.md) lists what a test proves for each agent in each situation (OpenCode is not in the matrix yet).

By default the UI puts sessions that need attention first. Each session card shows metadata from the session data, such as the model name, project path and git branch.

## IDE detection

When you click "Open" on a session, c9watch needs to find the parent terminal or IDE. This works for Claude Code sessions only; no other agent's sessions can be opened from c9watch. It does this by:

1. Walking up the process tree from the agent's process to find the parent application
2. Matching the parent binary name against a known list of terminals and IDEs
3. For JetBrains IDEs, checking three resolution tiers: Toolbox scripts directory, user Applications, and system Applications

From v0.13.0, c9watch then goes to the exact place inside that application when the application has a way to do it:

- **Terminal.app, iTerm2, Ghostty 1.4+**: it matches the session's tty to a tab and selects that tab.
- **tmux and Herdr**: it reads the pane id from the session's environment, selects that pane, and then brings the terminal that shows the tmux or Herdr client to the front.
- **WezTerm and kitty**: it reads the pane or window id from the session's environment and asks the terminal's own CLI to focus it. kitty needs its remote control turned on.
- **VS Code, Cursor, Zed, JetBrains**: it opens the project window. It does not select the integrated terminal.
- **Warp and other terminals**: it brings the application to the front.

See [Where Open takes you](/features/#where-open-takes-you) for the table.

Currently supported: VS Code, Zed, iTerm2, Ghostty, tmux, Terminal.app, Antigravity, and 15 JetBrains IDEs (IntelliJ IDEA, PhpStorm, WebStorm, PyCharm, GoLand, CLion, Rider, RubyMine, DataGrip, Android Studio, Aqua, Fleet, RustRover, and their CE variants).

## Session history

The history feature works in two stages:

1. **Index loading** — Reads `~/.claude/history.jsonl` for Claude Code, and the session files of Codex, Cursor Agent and Pi, to get one list of past sessions with their metadata (project, title, timestamp), newest first
2. **Deep search** — When you type a search query, the transcripts of those four agents are scanned for matching content. This is debounced to avoid excessive I/O.

OpenCode sessions are not in history or search.

Search results include context snippets with keyword highlighting. Clicking a result opens the full conversation viewer and scrolls to the matching message with a highlight animation.

## Cost tracking

The cost tracker covers Claude Code, Codex and Pi. Cursor Agent and OpenCode have no cost data. It parses the token usage recorded in each transcript to extract:

- Model name
- Input and output token counts
- Cache read/write token counts

Claude Code and Codex costs are computed using per-model pricing tables maintained in `session/cost.rs`. Pi costs are the amounts Pi records in its own transcript, so no price table is used for Pi. To avoid re-scanning unchanged files on every dashboard open, results are cached by file `mtime` — only modified files are re-parsed.

## Tray popover

The menu bar popover uses a native macOS `NSPanel` (not a web view) configured with:

- `NSWindowStyleMask.nonactivatingPanel` — doesn't steal focus from your terminal
- `NSWindowLevel.popUpMenu` — appears above full-screen apps
- Custom positioning relative to the tray icon

The popover content is a separate Svelte route (`/popover`) loaded in a second Tauri webview, with its own optimized layout for the smaller window size.

## Mobile / Web client

c9watch includes a WebSocket server (powered by `tokio-tungstenite`) that broadcasts session updates to connected clients. When you scan the QR code:

1. The app detects your local IP address
2. Generates a one-time auth token
3. Encodes both into a QR code URL
4. Your phone's browser connects via WebSocket and receives real-time updates

## Tech stack

| Layer | Technology |
|---|---|
| Desktop framework | [Tauri 2](https://v2.tauri.app/) |
| Frontend | [SvelteKit](https://svelte.dev/) + [Svelte 5](https://svelte.dev/docs/svelte/overview) |
| Backend | Rust |
| Process discovery | [sysinfo](https://crates.io/crates/sysinfo) |
| WebSocket server | [tokio-tungstenite](https://crates.io/crates/tokio-tungstenite) |
| Design system | Vercel Noir (true black, [Geist](https://vercel.com/font) fonts) |
