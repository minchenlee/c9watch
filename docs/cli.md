# c9watch CLI

A JSON-based CLI for monitoring and querying Claude Code sessions. Designed for agent-to-agent workflows — all output is structured JSON on stdout, with no stderr noise.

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

When a session needs permission, `needsPermission` includes the session ID and pending tool:
```json
{
  "needsPermission": [
    { "id": "46fe2af3-...", "sessionName": "c9watch", "pendingToolName": "Bash" }
  ]
}
```

### `list` — Active Sessions

Full details on every running Claude Code session.

```bash
c9watch list                                    # All sessions
c9watch list --project c9watch                  # Filter by project path
c9watch list --status Working                   # Filter by status
c9watch list --status NeedsPermission --compact # Combine filters
c9watch list --compact --pretty                 # Readable compact output
c9watch list --provider codex                   # Read only Codex (see Provider Filter)
```

**Full output fields:**

| Field | Type | Description |
|-------|------|-------------|
| `id` | string | Session UUID |
| `pid` | number | Process ID |
| `status` | string | `Working`, `WaitingForInput`, `NeedsPermission`, `Connecting` |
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

**Compact output** (`--compact`) includes only: `id`, `pid`, `status`, `projectPath`, `sessionName`, `pendingToolName`.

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

Full-text search across all session JSONL files. Multi-word queries use AND matching.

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

Search covers Claude Code, Codex, and Cursor history. Each hit includes `provider`, `surface`, and `agentKind` so consumers can distinguish the source and session type.

### `history` — Past Sessions

Lists sessions from `~/.claude/history.jsonl`, sorted newest first.

```bash
c9watch history              # All history
c9watch history -n 10        # Last 10
```

Each entry includes `firstPrompt` (read from JSONL, not the raw `/resume` command) and `date` (ISO 8601).

A session whose transcript was deleted after the [local index](local-index.md)
recorded it is still listed, with `"sourceGone": true`, empty `display` and
`firstPrompt`, and no title (the index stores none). See
[Sessions whose transcripts were deleted](#sessions-whose-transcripts-were-deleted).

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

Read tasks from `~/.claude/tasks/<session-id>/`.

```bash
c9watch tasks <session-id>
c9watch tasks cursor:<session-id>       # Provider-scoped key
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

Stops a detected Claude Code session by PID.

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

### `index` — Local Index

The [local index](local-index.md) keeps session metadata, cost per day and
the activity summary after a harness deletes its transcripts. It never keeps
prompts, messages or command text. `history`, `cost` and `activity` read it
and never write it; only these commands (and the desktop app) do.

```bash
c9watch index update       # read the harness folders into the index now
c9watch index status       # where it is and what it holds
c9watch index clear --yes  # delete every session from it
```

`index update` creates the index when there is none, adds or updates every
session the harness folders still hold, marks the ones whose transcript is
gone, applies the retention, and reads activity summaries with no time limit.
It prints counts only:

```json
{
  "activityDeferred": 0,
  "activityExtracted": 2,
  "activityFailed": 0,
  "activityPending": false,
  "costSessionsChanged": 2,
  "markedGone": 0,
  "markedPresent": 0,
  "pruneSkipped": false,
  "pruned": 0,
  "sessionsChanged": 2,
  "sessionsSeen": 2,
  "skippedRetention": 0
}
```

| Field | Meaning |
|-------|---------|
| `sessionsSeen` | Sessions History or Cost shows today |
| `sessionsChanged`, `costSessionsChanged` | Sessions whose metadata or cost rows were added or changed |
| `activityExtracted` | Activity summaries read and stored |
| `activityDeferred` | Transcripts modified in the last 10 minutes, left for a later run |
| `activityFailed` | Transcripts that could not be read; tried again next run |
| `activityPending` | Always `false` here (no time limit) |
| `markedGone`, `markedPresent` | Sessions whose transcript was found gone, or back |
| `pruned` | Sessions removed for being older than the retention |
| `pruneSkipped` | `true` when this run did not prune because its clock is not trusted: earlier than the index's trusted time or more than 30 days after it. A clock that stays in its new place for 7 days of runs becomes trusted, and the run after that prunes. See [local index](local-index.md#when-it-is-filled) |
| `skippedRetention` | Sessions not added because they are already older than the retention |

A second run over unchanged files prints zeros except `sessionsSeen`.

`index status` never creates the index. Without one it prints:

```json
{
  "exists": false,
  "path": "/Users/you/Library/Application Support/com.minchenlee.c9watch/local-index.sqlite3"
}
```

With one:

```json
{
  "costDays": 2,
  "exists": true,
  "fileBytes": 45056,
  "goneSessions": 2,
  "lastImportMs": 1796361896759,
  "lastPruneMs": 1796361896759,
  "newestActivityMs": 1767225773743,
  "oldestActivityMs": 1767225618618,
  "path": "/Users/you/Library/Application Support/com.minchenlee.c9watch/local-index.sqlite3",
  "readOnly": false,
  "retentionDays": 365,
  "schemaVersion": 1,
  "sessions": 2,
  "sessionsWithActivity": 2
}
```

`fileBytes` is the database plus its `-wal` file. `retentionDays` is `null`
when sessions are kept forever. `readOnly` is `true` when the file was
written by a newer c9watch: it is still read, but this version does not
write it.

`index clear` deletes every session and cost row and keeps the retention.
It does not touch the harness folders or their caches. Without `--yes` it
changes nothing, prints this on stderr and exits 1:

```json
{"error": "index clear deletes every session from the local index: run `c9watch index clear --yes` to confirm"}
```

With `--yes`:

```json
{"path": "/Users/you/Library/Application Support/com.minchenlee.c9watch/local-index.sqlite3", "removed": 2}
```

#### Sessions whose transcripts were deleted

A session from the index appears in `history`, `cost` and `activity` only when
it is missing from the live data, an import marked it gone, and its
transcript does not exist now. Its output carries `"sourceGone": true`; the
field is left out for every other session, so output for live sessions is
unchanged.

`history` (the row has no prompt and no title):

```json
{
  "agentKind": "root",
  "date": "2025-11-02T10:00:00+00:00",
  "display": "",
  "firstPrompt": "",
  "project": "/work/app",
  "projectName": "app",
  "provider": "claudeCode",
  "sessionId": "aaaaaaaa-0000-4000-8000-000000000001",
  "sourceGone": true,
  "surface": "cli",
  "timestamp": 1762077600000
}
```

`cost`: each record of the session in `dailyCosts[].sessions` and
`projectCosts[].sessions` has `"sourceGone": true`, and the totals include it.
`sessionName` is empty. For a session that still has live cost records,
only the days missing from them are added from the index, and a day present
in both comes from the side with more tokens, taken whole (from the index,
its records have `"sourceGone": true`).

`cost --session <key>` adds `"sourceGone": true` to the breakdown:

```json
{
  "byDay": [
    { "cost": 1.25, "date": "2025-11-02", "model": "claude-sonnet-4-5", "totalTokens": 1300 }
  ],
  "earliest": "2025-11-02T09:50:00Z",
  "latest": "2025-11-02T09:50:00Z",
  "models": ["claude-sonnet-4-5"],
  "project": "/work/app",
  "projectName": "app",
  "provider": "claudeCode",
  "sessionId": "aaaaaaaa-0000-4000-8000-000000000001",
  "sessionName": "",
  "sourceGone": true,
  "totalCost": 1.25,
  "totalTokens": 1300,
  "turns": 1
}
```

`activity <key>` returns the stored summary with `"events": []` and
`"sourceGone": true`. Use the full key (`claudeCode:<id>` or `codex:<id>`): a
short prefix only matches live transcripts.

```json
{
  "events": [],
  "projectPath": "/work/app",
  "provider": "claudeCode",
  "schema": 1,
  "sessionId": "aaaaaaaa-0000-4000-8000-000000000001",
  "sessionKey": "claudeCode:aaaaaaaa-0000-4000-8000-000000000001",
  "sourceGone": true,
  "summary": {
    "activeMs": 120000,
    "commands": 4,
    "endedAt": "2025-11-02T10:00:00Z",
    "fileEdits": 3,
    "filesChanged": ["/work/app/src/main.rs"],
    "startedAt": "2025-11-02T09:50:00Z",
    "subagents": 0,
    "turns": 2,
    "waitMs": 0,
    "waits": 0
  }
}
```

A session deleted after the last import is missing until the next one runs.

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
emitted by `list` and `watch`: `claudeCode:<id>`, `codex:<id>`, or
`cursor:<id>`. This is the explicit form to use when the same raw ID exists
under more than one provider.

If the prefix is ambiguous (matches multiple sessions), an error is returned. Prefix resolution scans JSONL filenames directly — no process detection needed.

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
- **Write path** — `spawn` starts new sessions. All other commands are read-only. Claude Code's stdin for sessions not managed by c9watch is owned by the terminal process that launched them.
