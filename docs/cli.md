# c9watch CLI

A JSON-based CLI for monitoring and querying coding-agent sessions: Claude Code, Codex, Cursor Agent, Pi and OpenCode (preview). Designed for agent-to-agent workflows — all output is structured JSON on stdout, with no stderr noise.

Not every command covers every provider. See [Provider coverage](#provider-coverage).

## Quick Start

```bash
# Build from source
cd src-tauri && cargo build --release
# Binary at: target/release/c9watch

# Or use the debug build
cd src-tauri && cargo build
# Binary at: target/debug/c9watch
```

## Commands

### `status` — Quick Overview

One-line aggregate of all active sessions. The fastest way to check what's happening.

```bash
c9watch status
c9watch status --project c9watch
```

```json
{
  "total": 9,
  "byStatus": { "Working": 2, "WaitingForInput": 7 },
  "byProject": { "c9watch": 5, "agentcheck": 1, "liminchen": 2 },
  "needsPermission": []
}
```

`needsPermission` lists every session whose status is `NeedsAttention` (a permission prompt or a question). The field keeps its old name; the status value is `NeedsAttention`.
```json
{
  "needsPermission": [
    { "id": "46fe2af3-...", "sessionKey": "claudeCode:46fe2af3-...", "provider": "claudeCode", "sessionName": "c9watch", "pendingToolName": "Bash" }
  ]
}
```

### `list` — Active Sessions

Full details on every running session, from every provider.

```bash
c9watch list                                    # All sessions
c9watch list --project c9watch                  # Filter by project path
c9watch list --status Working                   # Filter by status
c9watch list --status NeedsAttention --compact  # Combine filters
c9watch list --compact --pretty                 # Readable compact output
c9watch list --provider codex                   # Read only Codex (see Provider Filter)
```

**Full output fields:**

| Field | Type | Description |
|-------|------|-------------|
| `id` | string | Session UUID |
| `pid` | number | Process ID |
| `status` | string | `Working`, `NeedsAttention`, `WaitingForInput`, `Connecting` (see [Status values](#status-values)) |
| `sessionName` | string | Project directory name |
| `projectPath` | string | Full filesystem path |
| `firstPrompt` | string | First user message (truncated to 100 chars) |
| `messageCount` | number | Total messages in session |
| `modified` | string | ISO 8601 last modification time |
| `latestMessage` | string | Most recent message content (omitted if empty) |
| `pendingToolName` | string | Tool waiting for approval (omitted if none) |
| `pendingToolInput` | object | Full input of pending tool (omitted if none) |
| `sourceHealth` | string | Source observation health: `fresh`, `stale`, `partial`, `unavailable`, `unknown` (omitted for older backends) |
| `customTitle` | string | User-set session name (omitted if none) |
| `gitBranch` | string | Git branch (omitted if unknown) |
| `summary` | string | Session summary (omitted if none) |
| `taskProgress` | object | `{total, completed, inProgress, currentTask}` (omitted if no tasks) |

Null/empty optional fields are omitted to save tokens.

Every session also has `provider` (`claudeCode`, `codex`, `cursor`, `pi`, `opencode`) and `sessionKey` (`provider:id`).

#### Status values

| Status | Meaning |
|---|---|
| `Working` | The agent runs tools or thinks. |
| `NeedsAttention` | The agent waits for you: a permission prompt or a question. |
| `WaitingForInput` | The agent finished its turn and waits for your next prompt (idle). |
| `Connecting` | The session is starting, or has had no activity yet. |

These are the only four values. `--status` matches them without regard to case. `watch` and `wait` use the same values ([cli-events.md](cli-events.md)).

**Compact output** (`--compact`) leaves out the conversation text and the per-session details: `firstPrompt`, `latestMessage`, `messageCount`, `modified`, `customTitle`, `gitBranch`, `summary`, `pendingToolInput` and `taskProgress`. It keeps identity and state: `id`, `pid`, `status`, `projectPath`, `sessionName`, `sessionKey`, `provider`, `surface`, `kind`, `agentKind`, `canOpen`, `canStop`, `canRename`, `sourceHealth`, `pendingToolName`, and, when they are set, `entrypoint`, the parent and subagent fields (`parentThreadId`, `rootSessionId`, `agentPath`, `agentNickname`, `agentRole`, `internalKind`, `teammate`) and the agent's own titles (`codexTitle`, `cursorTitle`, `aiTitle`).

### `view` — Read a Conversation

```bash
c9watch view <session-id>               # Full conversation
c9watch view <session-id> --last 5      # Last 5 messages
c9watch view 46fe --last 3 --pretty     # UUID prefix works
c9watch view codex:<session-id>         # Provider-scoped key disambiguates IDs
```

Each message includes:
- `timestamp` — ISO 8601
- `messageType` — `User`, `Assistant`, `Thinking`, `ToolUse`, `ToolResult`, `System`
- `content` — Sanitized text (system XML tags stripped)
- `images` — Base64 image blocks (if any, omitted if empty)

### `search` — Find Past Sessions

Full-text search across past sessions of Claude Code, Codex, Cursor Agent and Pi. Multi-word queries use AND matching.

```bash
c9watch search "backlog"
c9watch search "refactor parser" --project c9watch
```

```json
{
  "query": "backlog",
  "hits": [
    {
      "sessionId": "d8036d8f-...",
      "snippet": "we should add this to our backlog",
      "projectPath": "/Users/you/project",
      "modified": "2026-03-14T17:59:33+00:00",
      "provider": "codex",
      "surface": "cli",
      "agentKind": "root"
    }
  ]
}
```

Search covers Claude Code, Codex, Cursor Agent, and Pi history; it does not cover OpenCode. Each hit includes `provider`, `surface`, and `agentKind` so consumers can distinguish the source and session type.

### `history` — Past Sessions

Lists past sessions of Claude Code (`~/.claude/history.jsonl`), Codex, Cursor Agent and Pi, sorted newest first. OpenCode sessions are not in history.

```bash
c9watch history              # All history
c9watch history -n 10        # Last 10
```

Each entry includes `firstPrompt` (read from JSONL, not the raw `/resume` command) and `date` (ISO 8601).

### `watch` — Stream Status Changes

Streams newline-delimited JSON events. Each line is independently parseable.

```bash
c9watch watch                                    # Default: 2s interval, all sessions
c9watch watch -i 1 --project c9watch             # 1s interval, filtered
c9watch watch --compact                          # Minimal fields per event
c9watch watch --changes-only                     # Skip initial "started" burst
c9watch watch --compact --changes-only -i 1      # Optimal for agent polling
```

**Event types:** `started`, `status_changed`, `stopped`. Every line has `"schema": 1`, `event`, `sessionId`, `sessionKey`, and `timestamp`; see [cli-events.md](cli-events.md) for all fields. `--json` is accepted and changes nothing.

```json
{"schema": 1, "event": "status_changed", "sessionId": "46fe2af3-...", "sessionKey": "claudeCode:46fe2af3-...", "status": "NeedsAttention", "previousStatus": "Working", "session": {...}, "timestamp": "2026-03-16T12:00:00+00:00"}
```

**Tip:** Use `--changes-only` when you already have state from `list`. Use `--compact` to minimize context window usage.

### `wait` — Block Until a Session Changes

Waits until one live session meets a condition, prints that event, and exits.

```bash
c9watch wait abc123 --until needs-input            # NeedsAttention or WaitingForInput
c9watch wait codex:01a1 --until done --timeout 600 # Working -> anything else
c9watch wait abc123 --until ended                  # the session stops
c9watch wait abc123 --until any-change -i 1
```

Exit codes: `0` met, `2` no single live session matches, `3` stopped before `needs-input`, `124` timeout. `done` is met at once when the session is not Working. Details: [cli-events.md](cli-events.md).

### `tasks` — Session Tasks/Todos

Read tasks from `~/.claude/tasks/<session-id>/`. Claude Code only: a key of another provider is an error.

```bash
c9watch tasks <session-id>
c9watch tasks claudeCode:<session-id>   # Provider-scoped key
```

```json
{
  "sessionId": "...",
  "tasks": [
    { "id": "1", "subject": "Research API design", "status": "completed", "blocks": ["3"], "blockedBy": [] },
    { "id": "2", "subject": "Implement endpoints", "status": "in_progress", "blocks": [], "blockedBy": ["1"] }
  ],
  "total": 2,
  "completed": 1,
  "inProgress": 1,
  "pending": 0
}
```

### `stop` — Stop a Session

Stops a detected Claude Code session by PID. Sessions of other providers cannot be stopped.

```bash
c9watch stop <pid>
```

### `hooks` — Report Permission Prompts

```bash
c9watch hooks --install     # register c9watch hooks in ~/.claude/settings.json
c9watch hooks --uninstall   # remove them
```

With no flags, reads one Claude Code hook event from stdin; Claude Code runs it.
See [Claude Code hooks](claude-hooks.md).

## Provider Filter

`list`, `status`, `self`, `watch` and `wait` take `--provider <name>` to read
only some providers. Names are the `provider` keys of the JSON output:
`claudeCode`, `codex`, `cursor`, `pi`, `opencode`. Repeat the flag or separate
names with commas.

```bash
c9watch list --provider codex
c9watch watch --provider claudeCode,codex --changes-only
c9watch status --provider cursor --provider pi
```

A provider that is left out is not detected at all: c9watch does not read its
processes, registries, transcripts or title stores. Without the flag every
provider is read. An unknown name is an error that lists the valid names.
`self` finds the calling Claude Code session, so `self --provider` without
`claudeCode` is an error.

## Global Flags

| Flag | Description |
|------|-------------|
| `--pretty` | Pretty-print JSON output (useful for debugging, not for agent consumption) |
| `--help` / `-h` | Print help |
| `--version` / `-V` | Print version |

## Session ID Prefix Matching

All commands that accept a session ID support UUID prefix matching:

```bash
c9watch view 46fe          # Matches 46fe2af3-fd8e-43e3-bd6d-6c7800722cbf
c9watch tasks 5c54          # Matches 5c5426de-08b0-484a-b1ae-1df59ac84a39
```

`view`, `tasks`, and `cost --session` also accept the provider-scoped keys
emitted by `list` and `watch`: `claudeCode:<id>`, `codex:<id>`,
`cursor:<id>`, `pi:<id>`, or `opencode:<id>` (`cost` has no OpenCode data).
This is the explicit form to use when the same raw ID exists
under more than one provider.

If the prefix is ambiguous (matches multiple sessions), an error is returned. Prefix resolution scans transcript filenames directly — no process detection needed. OpenCode ids come from the configured server instead.

## Provider coverage

| Command | Claude Code | Codex | Cursor Agent | Pi | OpenCode (preview) |
|---|---|---|---|---|---|
| `list`, `status`, `watch`, `wait` | yes | yes | yes | yes | yes, when `C9WATCH_OPENCODE_URL` is set |
| `view` | yes | yes | yes | yes | yes, when `C9WATCH_OPENCODE_URL` is set |
| `history`, `search` | yes | yes | yes | yes | no |
| `cost` | yes | yes | no | yes | no |
| `tasks`, `stop`, `self` | yes | no | no | no | no |

`NeedsAttention` is not reported for every provider: Cursor Agent, Pi and OpenCode sessions never show it, and for Codex an approval of an escalated command is a 35-second heuristic. See [accuracy-matrix.md](accuracy-matrix.md).

### OpenCode (preview)

c9watch does not discover OpenCode. It reads one OpenCode HTTP server that you name: set `C9WATCH_OPENCODE_URL` (and `C9WATCH_OPENCODE_USERNAME` / `C9WATCH_OPENCODE_PASSWORD` if the server asks for Basic authentication) in the environment that runs `c9watch`. Without it, no OpenCode session is listed.

- Status comes from the server: `busy` is `Working`, `idle` is `WaitingForInput`, `retry`, an unknown status or an offline server is `Connecting`. A permission wait can still show `Working`.
- Sessions have `pid` 0 and `canOpen`, `canStop`, `canRename` all `false`.
- `view opencode:<session-id>` reads the conversation (text and tool results). There is no history, search, cost or tasks.
- OpenCode 2 is not read yet. Pointed at an OpenCode 2 server (checked with 2.0.15), `list` returns no OpenCode sessions and reports no error.

Details and limits: [opencode-preview.md](opencode-preview.md).

## Agent Workflow Examples

### Orchestrator polling loop
```bash
# Initial state
c9watch status
c9watch list --compact

# Watch for changes (minimal tokens)
c9watch watch --compact --changes-only -i 2 --project myproject
```

### Check if any session needs attention
```bash
c9watch status | jq '.needsPermission'
```

### Find what a session is working on
```bash
c9watch view 46fe --last 3
```

### Search across all projects
```bash
c9watch search "database migration" --project myapp
```

## Design Notes

- **All output is JSON** on stdout. Errors go to stderr as `{"error": "..."}` with exit code 1.
- **No stderr noise** — debug warnings are suppressed in CLI mode.
- **System XML tags** (e.g., `<local-command-caveat>`, `<system-reminder>`) are stripped from all text fields.
- **Write path** — `stop` signals a Claude Code process, and `hooks` / `usage-bridge` with `--install` (or `hooks --uninstall`) edit `~/.claude/settings.json` after a backup. No other command changes an agent's sessions or settings. c9watch does write its own caches and state: for example `history`, `search` and `cost` update `~/.codex/c9watch-archive-cache.json`, `hooks` (run by Claude Code) records prompt state, and `usage-bridge` records a usage snapshot. c9watch does not start sessions or send input to them.
