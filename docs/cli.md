# c9watch CLI

A JSON-based CLI for monitoring and querying coding-agent sessions: Claude Code, Codex, Cursor Agent, Pi and OpenCode (preview). Designed for agent-to-agent workflows — all output is structured JSON on stdout, with no stderr noise.

Not every command covers every provider. See [Provider coverage](#provider-coverage).

**Contract v1.** What a script can rely on (fields, the `schema` number, exit
codes, how outputs change) is in [cli-contract.md](cli-contract.md). Every JSON
object a command prints on stdout has `"schema": 1`; `history` and `cost --daily`/`--weekly`
print a bare array as before, and `{"schema": 1, "items": [...]}` with
`--envelope`. `c9watch schema <command>` prints the JSON Schema of a command's
output (the files in [`schema/`](schema/)).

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
  "schema": 1,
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

The output is one object: `schema` (`1`), `sessions` (the sessions below) and
`diagnostics` (what detection saw). Schema: `c9watch schema list`.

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
c9watch history --envelope   # {"schema": 1, "items": [...]}
```

Each entry includes `firstPrompt` (read from JSONL, not the raw `/resume` command) and `date` (ISO 8601).

The output is a JSON array, as before contract v1, so `c9watch history | jq '.[]'`
keeps working. `--envelope` prints the same entries as
`{"schema": 1, "items": [...]}`.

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

### `activity` — What a Session Did

Prints the activity timeline of one session: prompts, file edits, commands,
subagents, waits for the user and turn ends, in time order, with a summary and
the cost. It reads the session's records on this machine.

```bash
c9watch activity claudeCode:<session-id>       # Session key from `list` / `watch`
c9watch activity codex:019a                    # Key with an ID prefix
c9watch activity 019a --compact                # Bare prefix, no command text
```

**Providers.** Claude Code (the transcript under `~/.claude/projects/`) and
Codex (every rollout file of the thread under `~/.codex/sessions/`). Cursor,
Pi and OpenCode are not supported: the command exits 1 with
`activity is not supported for Cursor sessions (supported: Claude Code, Codex)`
(`Pi`, `OpenCode` likewise). An OpenCode key is not resolved at all, so no
server is contacted.

**Session reference.** A session key (`claudeCode:<id>`, `codex:<id>`), a bare
ID, or a unique prefix of either.

- A key looks only at that provider's files. A bare ID or prefix looks at both
  Claude Code and Codex.
- An ID that equals one session's ID is that session, even when longer IDs
  start with it.
- A key whose ID matches no file but is at least 32 characters long is passed
  on to the reader, which reports `No Claude Code transcript found for session <id>`
  or `Codex session <id> not found`.
- A bare ID of 32 characters or more that matches nothing:
  `No session found matching '<id>'; pass a session key such as claudeCode:<id> or codex:<id>`.
- A shorter reference that matches nothing:
  `No session found matching prefix '<ref>' across Claude Code and Codex`
  (or `across Claude Code` / `across Codex` with a key).
- A reference that matches several sessions:
  `Ambiguous session ID prefix '<ref>' matches <n> sessions across …`. An ID
  that exists under both providers needs a key.
- An empty reference:
  `Empty session reference; pass a session key such as claudeCode:<id> or codex:<id>`.
  A key with no ID (`codex:`):
  `No session id after 'codex:'; pass a session key such as codex:<id>`.
- Codex IDs are matched in any letter case and printed in lower case.

Errors are printed as `{"error": "..."}` on stderr with exit code 1.

`activity` only reads and writes nothing. It does not use the lookup of `view`
and `tasks`: that one can write the Codex cache
`~/.codex/c9watch-archive-cache.json`. `activity` lists record file names only
(Claude Code `~/.claude/projects/<project>/<id>.jsonl`, not `agent-*` files;
Codex rollout file names).

**Output.** One JSON object. `schema` is `1`; new fields may be added without a
new schema number. Fields without a value are left out. Excerpt from the Codex
golden file (`src-tauri/core/tests/fixtures/cli-golden/activity-codex.json`):

```json
{
  "schema": 1,
  "sessionKey": "codex:00000000-0000-7000-8000-000000010001",
  "sessionId": "00000000-0000-7000-8000-000000010001",
  "provider": "codex",
  "projectPath": "/Users/dev/project",
  "summary": {
    "startedAt": "2026-01-01T00:00:00.000Z",
    "endedAt": "2026-01-01T00:02:53.743Z",
    "turns": 1,
    "filesChanged": [
      "src/file-1.md"
    ],
    "fileEdits": 1,
    "commands": 17,
    "subagents": 0,
    "waits": 0,
    "waitMs": 0,
    "waitingSince": "2026-01-01T00:02:53.743Z",
    "activeMs": 173739,
    "cost": {
      "cost": null,
      "costAvailable": false,
      "model": "gpt-6.2-sol",
      "inputTokens": 1195948,
      "cachedInputTokens": 1085568,
      "cacheWriteTokens": 0,
      "outputTokens": 6366,
      "reasoningOutputTokens": 1474,
      "totalTokens": 1202314
    }
  },
  "events": [
    {
      "seq": 0,
      "timestamp": "2026-01-01T00:00:02.258Z",
      "kind": "prompt"
    },
    {
      "seq": 1,
      "timestamp": "2026-01-01T00:00:06.830Z",
      "kind": "command",
      "tool": "CommandExecution",
      "recordedAs": "execution"
    },
    ...
    {
      "seq": 17,
      "timestamp": "2026-01-01T00:02:40.938Z",
      "kind": "fileEdit",
      "tool": "apply_patch",
      "op": "add",
      "path": "src/file-1.md",
      "callId": "call_00010015"
    },
    ...
  ]
}
```

Top level: `schema`, `sessionKey` (`provider:id`, as `list` prints it),
`sessionId`, `provider`, `projectPath` (as recorded; omitted when unknown),
`summary`, `events`.

`summary`:

| Field | Meaning |
|-------|---------|
| `startedAt`, `endedAt` | Time of the first and last record |
| `turns` | Number of `prompt` events |
| `filesChanged` | Distinct paths of the file edits that did not fail, sorted |
| `fileEdits` | Number of file edits that did not fail |
| `commands`, `subagents` | Number of `command` and `subagent` events |
| `waits`, `waitMs` | Number of closed `wait` events and the sum of their durations |
| `waitingSince` | Omitted unless the record ends with the agent waiting for the user: the time of the last turn end, or of a question with no answer, with no prompt and no agent action after it. It describes the record only, not whether the session is still running. |
| `activeMs` | Sum of the turn durations |
| `cost` | Cost of the whole session (below). Omitted when the records hold no token usage. |

`summary` never holds command text or descriptions.

**Cost block** (`summary.cost`, and `cost` on a `turnEnd`):

| Field | Claude Code | Codex |
|-------|-------------|-------|
| `cost` | USD, or `null` when a counted model has no price. Always printed. | same |
| `costAvailable` | `true` when `cost` is a number | same |
| `model` | Model with the most `totalTokens`; on a tie, the one read first | same |
| `inputTokens` | Input neither read from nor written to the cache | All input, cached input included |
| `cachedInputTokens` | Cache reads (not part of `inputTokens`) | Cached input (part of `inputTokens`) |
| `cacheWriteTokens` | Cache writes (not part of `inputTokens`) | Always `0`: Codex records no cache writes |
| `outputTokens` | Output | Output, reasoning included |
| `reasoningOutputTokens` | Always `0`: not recorded apart from the output | Reasoning output (part of `outputTokens`) |
| `totalTokens` | `inputTokens + outputTokens` (cache reads and writes not included) | `total_tokens` as recorded |

Prices are the ones `c9watch cost` uses. Claude Code usage is counted once per
message ID; `c9watch cost` counts every transcript line, so its numbers for the
same session can be higher. Where `c9watch cost` prints `0` with
`costAvailable: false` for a model without a price, `activity` prints `null`.

**Events.** Every event has `seq` (position from 0), `timestamp` (RFC 3339, as
recorded; for a tool call, the time of the call) and `kind`, plus `callId`
when it comes from a tool call. Events are sorted by time, then by the order
they were read.

| `kind` | Fields |
|--------|--------|
| `prompt` | none. The prompt text is never included. |
| `fileEdit` | `tool`, `op` (`add`, `edit`, `write`, `delete`, `move`), `path` (absolute for Claude Code, as written in the patch for Codex; for a move, the new path), `fromPath` (move only), `status` (`ok`, `error`, `pending`; only when known). A patch that touches three files is three events with one `callId`. |
| `command` | `tool`, `command`, `truncated`, `durationMs`, `status`, `recordedAs` (below) |
| `subagent` | `agentType`, `description`, `endedAt`, `durationMs`, `status`, `childSessionKey` (Codex: the child thread's key). Each only when known. |
| `wait` | `reason` (`input`: from a turn end to the next prompt; `question`: from a question tool call to its answer), `durationMs`, `endedAt`. Only closed waits; an open wait is `summary.waitingSince`. |
| `turnEnd` | `durationMs`, `cost` (this turn), `aborted` (`true` when the user stopped the turn; omitted when false) |

`command` fields:

- `command`: the command as one line, system tags removed, cut at 200
  characters. Omitted when the records do not give the command as one plain
  string.
- `truncated`: `true` when `command` was cut; omitted otherwise.
- `durationMs`, `status`: only when the records hold the command's result.
- `recordedAs`: omitted for a tool call record (the usual case). Codex only:
  `execution` for a record Codex writes when a command has finished (the
  timestamp is then the end of the command), `scriptCallSite` for a
  `tools.exec_command(...)` call found in a code-mode script (a call site, not
  a run: no result, no duration, no status).

A Codex shell tool call (`exec_command`, `shell`, ...) and the execution record
with its call ID are one event, the record. A tool call with no record (the
command is still running, was killed, or the rollout has no records) is an
event of its own, without a status until its output is read. A record that is
left out (`user_shell`, `unified_exec_interaction`, or one without a timestamp)
pairs with no call.

A Claude Code command, from `activity-claude-code.json`:

```json
{
  "seq": 1,
  "timestamp": "2026-01-01T00:00:19.563Z",
  "kind": "command",
  "tool": "Bash",
  "command": "redacted-command-1",
  "durationMs": 6805,
  "status": "ok",
  "callId": "toolu_00000025"
}
```

**`--compact`** drops the command text, `truncated` and subagent
descriptions. Paths, tool names, `agentType`, times, counts and cost stay. The
same event in `activity-claude-code-compact.json`:

```json
{
  "seq": 1,
  "timestamp": "2026-01-01T00:00:19.563Z",
  "kind": "command",
  "tool": "Bash",
  "durationMs": 6805,
  "status": "ok",
  "callId": "toolu_00000025"
}
```

Without `--compact`, command text and subagent descriptions are printed, as
`view` prints tool input.

**Known limits.**

- Codex commands come from the execution records and from shell tool calls
  that have no record. A command run from a code-mode script is dispatched
  with a new ID that no record of the script holds, so script call sites
  (`recordedAs: "scriptCallSite"`) are used only in a rollout file without
  records; in a file with records, a script command that is still running is
  not shown until its record is written.
- A script is read, never run; a command has text only when its `cmd` is one
  plain string literal. Every `/` that can be a division or the start of a
  regular expression is read both ways (up to 32 readings in all). A script
  that needs more readings gives no call at all. When the readings do not all
  find the same calls, only the commands that every reading finds at the same
  place are kept, without text, and questions and patches of that script are
  dropped: a call is missed rather than guessed.
- Codex file edits come from `apply_patch` patches. Text that looks like a
  patch is never printed as a command.
- `cost` is `null` when a model has no price in c9watch. The tokens are still
  reported.
- `waitingSince` says what the record shows. A session that was closed while
  it waited keeps it.
- Codex subagents: only rollout files named for a day from the day before the
  parent's first record to the day after its last are searched. Their events
  have no description, end or status.
- Claude Code: an interrupted turn is detected from a user line whose whole
  text, with system tags such as `<system-reminder>` removed and trimmed, is
  `[Request interrupted by user]` or `[Request interrupted by user for tool use]`
  (not `isMeta`, not a compaction summary, and not right after a turn end with
  nothing since). Only the first form is in a record we have (Claude Code
  2.1.336). A prompt the user types that is exactly one of these forms cannot
  be told from the marker: during a turn it ends the turn as aborted, and
  right after a finished turn it is neither a prompt nor a turn end. Stop
  hooks that keep a turn going are not handled.
- Cursor, Pi and OpenCode have no timeline.

### `stop` — Stop a Session

Stops a detected Claude Code session, named by its PID or by its session key.
Sessions of other providers cannot be stopped.

```bash
c9watch stop <pid>                       # PID from `list`
c9watch stop claudeCode:<session-id>     # session key from `list` / `watch`
```

```json
{"schema": 1, "stopped": true, "pid": 4242, "sessionKey": "claudeCode:46fe2af3-..."}
```

`sessionKey` is printed only for the key form. The key must be a whole Claude
Code key (no prefix). A key of another provider is refused without reading any
process:
`only Claude Code sessions can be stopped; 'codex:<id>' is a Codex session`.
In both forms c9watch sends SIGTERM only to a session its own detection reports
as a stoppable Claude Code session (`canStop` in `list`), and only while the
process has the start time detection saw: a PID that now belongs to another
process is refused (`The process has changed since it was detected; not stopping it`).
Refusals exit 1 with `{"error": "..."}` on stderr.

### `schema` — Field Definitions

```bash
c9watch schema list          # JSON Schema of `list`
c9watch schema watch         # one `watch` line
c9watch schema error         # the {"error": ...} object on stderr
```

Prints the JSON Schema (draft 2020-12) of a command's output, the file
`docs/schema/<command>.schema.json` as it is in the repository. Names: `list`,
`status`, `self`, `view`, `history`, `search`, `stop`, `watch`, `wait`, `tasks`,
`activity`, `cost`, `error`. Another name is a usage error (exit 2).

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

`activity` takes the same forms (`claudeCode:<id>`, `codex:<id>`, a bare ID or
prefix) but resolves them on its own, without writing anything; see
[`activity`](#activity--what-a-session-did).

If the prefix is ambiguous (matches multiple sessions), an error is returned. Prefix resolution scans transcript filenames directly — no process detection needed. OpenCode ids come from the configured server instead.

## Provider coverage

| Command | Claude Code | Codex | Cursor Agent | Pi | OpenCode (preview) |
|---|---|---|---|---|---|
| `list`, `status`, `watch`, `wait` | yes | yes | yes | yes | yes, when `C9WATCH_OPENCODE_URL` is set |
| `view` | yes | yes | yes | yes | yes, when `C9WATCH_OPENCODE_URL` is set |
| `history`, `search` | yes | yes | yes | yes | no |
| `cost` | yes | yes | no | yes | no |
| `activity` | yes | yes | no | no | no |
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

### See what a session changed and ran
```bash
c9watch activity codex:<session-id> --compact | jq '.summary'
```

### Search across all projects
```bash
c9watch search "database migration" --project myapp
```

## Design Notes

- **All output is JSON** on stdout. Errors go to stderr as `{"error": "..."}` with exit code 1. Usage errors (an unknown command or flag, a missing argument) are text from the argument parser on stderr, with exit code 2.
- **An unknown command never opens the app.** In the desktop app's binary, any first argument that does not start with `-` is a CLI command; the app opens only with no argument.
- **No stderr noise** — debug warnings are suppressed in CLI mode.
- **System XML tags** (e.g., `<local-command-caveat>`, `<system-reminder>`) are stripped from all text fields.
- **Write path** — `stop` signals a Claude Code process, and `hooks` / `usage-bridge` with `--install` (or `hooks --uninstall`) edit `~/.claude/settings.json` after a backup. No other command changes an agent's sessions or settings. c9watch does write its own caches and state: for example `history`, `search` and `cost` update `~/.codex/c9watch-archive-cache.json`, `hooks` (run by Claude Code) records prompt state, and `usage-bridge` records a usage snapshot. c9watch does not start sessions or send input to them.
