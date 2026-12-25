# c9watch CLI

A JSON-based CLI for monitoring and querying coding-agent sessions: <!-- harness:agents -->Claude Code, Codex, Cursor Agent, Pi, OpenCode, GitHub Copilot CLI (preview), Grok Build CLI (preview), oh-my-pi (preview) and Antigravity CLI (agy) (preview)<!-- /harness:agents -->. Designed for agent-to-agent workflows — all output is structured JSON on stdout, with no stderr noise.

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
  "byProject": { "c9watch": 5, "agentcheck": 1, "you": 2 },
  "needsPermission": []
}
```

`needsPermission` lists every session whose status is `NeedsAttention` (a permission prompt or a question). The field keeps its old name; the status value is `NeedsAttention`.

`uncertain` counts the sessions whose status c9watch cannot tell (`statusCertainty` is `uncertain` in `list`). It is added only when there is at least one, so the output above is unchanged otherwise. Those sessions stay counted in `byStatus` under their status value, `Connecting`, and in `total`; none of them is counted as `Working`.

```json
{ "total": 3, "byStatus": { "Working": 2, "Connecting": 1 }, "byProject": { "c9watch": 3 }, "needsPermission": [], "uncertain": 1 }
```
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
c9watch list --group project --compact          # Also group by git repository
c9watch list --group tree --compact             # Also group by tree of related sessions
```

The output is one object: `schema` (`1`), `sessions` (the sessions below) and
`diagnostics` (what detection saw). Schema: `c9watch schema list`.

`--project` matches a session's folder or its repository (`repoRoot`).

**Groups** (`--group project|tree`) add `groupBy` and `groups`; `sessions`
stays as it is. Every listed session is in exactly one group, and groups come
in the order their first session is listed.

- `project`: one group per git repository, whatever worktree its sessions run
  in, and one per folder outside any repository: `key` (`repoRoot`, else the
  folder), `name`, `repository` (bool), `worktrees` (sorted) and `sessions`
  (session keys). This is how the app's Monitor and History group projects.
- `tree`: sessions that hang together through a launch (`launchedBy`), a
  teammate, a provider's parent thread, or messages (`messagePeers` with a
  key), as detection sees them now and as the
  [local index](local-index.md) kept them while they were live: `root` (the
  earliest session nothing in the tree started; it may have ended),
  `rootLive`, `size` (sessions in the whole tree, ended ones the index kept
  included) and `sessions`, each with `sessionKey`, `status` and, under a
  parent, `parent`, `relation` and `inferred` (when matched, not recorded). A
  session in no tree is a group of its own with `size` 1. A coordinator agent
  can use this to see which of its workers are still running: `size` larger
  than the listed sessions means some ended, and
  `c9watch review <root> --tree` shows them. In `project` groups, each
  session's own `worktree` says which worktree it runs in.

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
| `statusCertainty` | string | `uncertain` when c9watch cannot tell the status (see [Status values](#status-values)); omitted when the status is certain |
| `statusCertaintyReason` | string | Why the status is uncertain, such as `the stop reason "x"` (omitted when certain) |
| `customTitle` | string | User-set session name (omitted if none) |
| `gitBranch` | string | Git branch (omitted if unknown) |
| `summary` | string | Session summary (omitted if none) |
| `taskProgress` | object | `{total, completed, inProgress, currentTask}` (omitted if no tasks) |

Null/empty optional fields are omitted to save tokens.

Every session also has `provider` (<!-- harness:keys -->`claudeCode`, `codex`, `cursor`, `pi`, `opencode`, `copilot`, `grokBuild`, `omp`, `antigravity`<!-- /harness:keys -->) and `sessionKey` (`provider:id`).

#### Status values

| Status | Meaning |
|---|---|
| `Working` | The agent runs tools or thinks. |
| `NeedsAttention` | The agent waits for you: a permission prompt or a question. |
| `WaitingForInput` | The agent finished its turn and waits for your next prompt (idle). |
| `Connecting` | The session is starting, or has had no activity yet. Also used when c9watch cannot understand the status: then `statusCertainty` is `uncertain`. |

These are the only four values. `--status` matches them without regard to case; any other value is a usage error (exit 2) that names the four (up to v0.12.0 it printed an empty list). `watch` and `wait` use the same values ([cli-events.md](cli-events.md)).

**Compact output** (`--compact`) leaves out the conversation text and the per-session details: `firstPrompt`, `latestMessage`, `messageCount`, `modified`, `customTitle`, `gitBranch`, `summary`, `pendingToolInput` and `taskProgress`. It keeps identity and state: `id`, `pid`, `status`, `projectPath`, `repoRoot` and `worktree` (when set), `sessionName`, `sessionKey`, `provider`, `surface`, `kind`, `agentKind`, `canOpen`, `canStop`, `canRename`, `sourceHealth`, `pendingToolName`, and, when they are set, `statusCertainty`, `statusCertaintyReason`, `entrypoint`, the parent and subagent fields (`parentThreadId`, `rootSessionId`, `agentPath`, `agentNickname`, `agentRole`, `internalKind`, `teammate`, `launchedBy`, `messagePeers`, `endedLaunches` without their `title`) and the agent's own titles (`codexTitle`, `cursorTitle`, `aiTitle`).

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
- `toolUseId` — Tool rows: the call id, where the transcript records it apart from the text (Claude Code). Omitted otherwise
- `isError` — Tool results the transcript marks as an error: `true`. Omitted otherwise
- `toolCall` — Tool use rows: the call, read from the row so you need not parse `content`: `name`, `callId`, `input` (JSON as recorded, else text, else null), `kind` (`command`, `edit`, `write`, `patch`, `read`, `search`, `plan`, `agent`, `fetch`, `webSearch`, `mcp`, `other`), `mcp` (`server`, `tool`), `command` (the command that ran), `paths` (files an edit, write or patch changes), `pairKey`, `answered`, `failed` (marked as an error, a Pi `{tool} failed:` result, or a non-zero exit) and `exitCode`. Omitted on other rows
- `toolResult` — Tool result rows: `callId`, `pairKey` (the same as its call's; omitted when it pairs with none), `isError`, and `output` (the text without a Codex `[Result] id:` prefix or JSON envelope; omitted when it is `content`). A result pairs with its call by id, else with the earliest unanswered call of the same run of tool rows. With `--last`, a result's call may be cut off. Omitted on other rows
- `toolCall.inputOffset` / `toolResult.outputOffset` — Where the input or output starts in `content` (a JavaScript string index), when the content ends with it. The app's own feed leaves `input`, `output`, an unchanged `command` and a `callId` equal to `toolUseId` out where these find them, so nothing is sent twice; `view` always gives them
- `sentBy` — User rows another agent sent (Herdr Core `<hc>`, Claude Code teammate and cross-session messages, T3 Code, Orca): one `{from, address?, source, body}` per message. Omitted when a person wrote the row or any part of it

**One subagent.** `--subagent <id>` prints one subagent of a Claude Code
session instead of the conversation: the prompt it was given, its final text
once it finished, and its totals, as the app's subagent panel shows them. The
id is the `id` of the subagent's node in [`tree`](#tree--who-started-whom)
(the Agent call's `tool_use` id, or a `repl_…` id for a subagent started
inside a REPL call, read from its `subagents/agent-<id>.meta.json`; those
have no token or tool totals). It cannot be combined with `--last`.

```bash
c9watch view claudeCode:<session-id> --subagent toolu_01abc --pretty
```

```json
{
  "schema": 1,
  "sessionKey": "claudeCode:46fe2af3-...",
  "subagent": {
    "id": "toolu_01abc", "agentType": "Explore", "description": "Find the callers",
    "parentSessionId": "46fe2af3-...", "startedAt": "2026-12-18T09:00:01.000Z",
    "completedAt": "2026-12-18T09:02:40.000Z", "status": "completed",
    "prompt": "...", "result": "...", "agentId": "a1b2...",
    "totalTokens": 18234, "toolUses": 12, "durationMs": 159000
  }
}
```

`status` is `running` or `completed`; `result`, `completedAt` and the totals
are `null` until the records hold them. A session of another provider, or an
id the session has no subagent for, exits 1.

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

Search covers the providers with `history`, `search` in [Provider coverage](#provider-coverage). Each hit includes `provider`, `surface`, and `agentKind` so consumers can distinguish the source and session type.

### `history` — Past Sessions

Lists past sessions, sorted newest first, of the providers with `history`, `search` in [Provider coverage](#provider-coverage) (for Claude Code, `~/.claude/history.jsonl`).

```bash
c9watch history              # All history
c9watch history -n 10        # Last 10
c9watch history --envelope   # {"schema": 1, "items": [...]}
```

Each entry includes `firstPrompt` (read from JSONL, not the raw `/resume` command) and `date` (ISO 8601).

Each entry also has what the app's History groups by:

- `sessionKey` — `provider:id`, as `list` prints it.
- `repoRoot` — the git repository the project folder is in; a linked
  worktree rolls up into its repository. `worktree` names the worktree's
  folder when the project folder was one. Both are left out when unknown.
- `tree` — the tree of related sessions the entry is in, from the links the
  [local index](local-index.md) kept: `root` and `parent` (session keys),
  `relation` (`launched`, `teammate`, `thread`), `inferred: true` when the
  link was matched rather than recorded, and `size`. Left out for a session
  with no known relation.

```bash
c9watch history | jq 'group_by(.repoRoot // .project)'          # by repository
c9watch history | jq 'group_by(.tree.root // .sessionKey)'      # by tree
```

The output is a JSON array, as before contract v1, so `c9watch history | jq '.[]'`
keeps working. `--envelope` prints the same entries as
`{"schema": 1, "items": [...]}`.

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
c9watch watch --alert-waiting 30 --alert-error   # Add `alert` lines (see cli-events.md#alerts)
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

Exit codes: `0` met, `1` error, `2` usage error, `3` stopped before `needs-input`, `4` no single live session matches (it was `2` up to v0.12.0), `124` timeout. `done` is met at once when the session is not Working. Details: [cli-events.md](cli-events.md).

`wait --children` waits for the session and every session and subagent under
it (see [`tree`](#tree--who-started-whom)); it takes `--until done` or
`--until ended`, and exits `4`, like plain `wait`, when no single live session
matches.
Details: [cli-events.md](cli-events.md#wait---children).

### `tree` — Who Started Whom

Prints the live sessions as one tree: Claude Code subagents and agent-team
teammates under the session that started them, Codex threads under their
parent thread, and a session that another session's command started
(`claude -p`, an Agent SDK program, Claude Code run by Codex) under that
session, whatever its provider.

```bash
c9watch tree                       # Full session objects, as `list` prints them
c9watch tree --compact             # Short session objects, no subagent descriptions
c9watch tree --provider codex      # Only Codex (see Provider Filter)
```

**Output.** One JSON object (the `session` objects below are shortened).
`schema` is `1`; new fields may be added without a new schema number. Golden files: `src-tauri/core/tests/fixtures/cli-golden/tree.json`
(synthetic data with each kind of link), `tree-claude-code-subagent.json` and
`tree-claude-code-subagent-stale.json`.

```json
{
  "schema": 1,
  "sessions": 3,
  "subagents": 1,
  "diagnostics": { "claudeProcessesFound": 2, "processesWithCwd": 2, "fdaLikelyNeeded": false, "hiddenClaudeSessions": [] },
  "roots": [
    {
      "key": "claudeCode:<lead id>",
      "type": "session",
      "provider": "claudeCode",
      "id": "<lead id>",
      "status": "WaitingForInput",
      "session": { "sessionKey": "claudeCode:<lead id>", "status": "WaitingForInput" },
      "children": [
        {
          "key": "claudeCode:<teammate id>",
          "type": "session",
          "provider": "claudeCode",
          "id": "<teammate id>",
          "status": "Working",
          "relation": "teammate",
          "via": "teammate.leadSessionId",
          "session": { "sessionKey": "claudeCode:<teammate id>", "teammate": { "agentName": "reviewer", "leadSessionId": "<lead id>", "teamName": "session-<8 hex digits>" } },
          "children": []
        },
        {
          "key": "claudeCode:<lead id>#toolu_01",
          "type": "subagent",
          "provider": "claudeCode",
          "id": "toolu_01",
          "subagentStatus": "running",
          "relation": "subagent",
          "via": "parentTranscript",
          "agentType": "Explore",
          "description": "Find the callers",
          "startedAt": "2026-01-01T00:02:00.000Z",
          "children": []
        }
      ]
    }
  ]
}
```

| Field | Meaning |
|-------|---------|
| `roots` | Sessions with no live parent, sorted by `key` |
| `sessions`, `subagents`, `ended` | Number of session, subagent and ended nodes |
| `diagnostics` | As `list` prints it, with the same fields and the same fields left out |
| `key` | A session's `sessionKey`; for a subagent, `<parent sessionKey>#<tool use id>`, which is not a session key (`view` does not take it). It is a label: do not split it to get the parent back (use the parent node). It could only equal a session key if a session ID held `#`; no provider writes such IDs today |
| `type` | `session`, `subagent` or `ended` (a Claude Code session a live session started that is no longer live) |
| `provider`, `id` | The provider; the session ID, or the subagent's tool use ID |
| `status` | Session nodes: one of the four [status values](#status-values) |
| `subagentStatus` | Subagent nodes: `running` or `completed` (not a session status) |
| `stale` | Subagent nodes, only when `true`: `running` (the call has no result), but the parent's transcript shows a turn boundary after the call (a prompt, an interrupt line, an end of turn), so the parent went on without it. Most likely not running any more; `wait --children` does not wait for it |
| `relation` | Children only: `subagent`, `teammate`, `thread` or `launched` |
| `via` | Children only: the recorded field the link comes from: `parentTranscript`, `teammate.leadSessionId`, `parentThreadId`, `rootSessionId`, `launchedBy` or `derivedFrom` |
| `inferred` | Children only, only when `true`: the `launched` link was matched by command, not recorded (see below) |
| `missingParent` | Roots only: the parent key the session records, when that parent is not live |
| `session` | Session nodes: the session as `list` prints it (`--compact`: as `list --compact` prints it) |
| `agentType`, `description`, `startedAt`, `completedAt` | Subagent nodes, as the parent's transcript records them. `description` is left out with `--compact` and when empty; `completedAt` until the subagent is done |
| `title`, `projectPath`, `startedAt`, `endedAt` | Ended nodes: the session's first prompt (one line, cut to 200 characters; left out with `--compact`), working folder, first record time, and when its transcript was last written |
| `children` | Always present; session children sorted by `key`, then ended sessions newest first, then subagents in transcript order |

**What links what.** Links the providers record. One link is matched by
command instead (marked `inferred`, see below); nothing else is guessed from
names, times or folders.

| Child | Field | Parent |
|-------|-------|--------|
| Claude Code subagent (Agent or Task tool call) | the call in the parent's transcript | the Claude Code session whose transcript holds it |
| Claude Code agent-team teammate | `teammate.leadSessionId` | `claudeCode:<leadSessionId>` |
| Codex spawned thread (`agentKind: subagent`) | `parentThreadId`, else `rootSessionId` | `codex:<id>` |
| Cursor subagent chat (`agentKind: subagent`) | `parentThreadId` | `cursor:<id>` |
| OpenCode child session (`agentKind: subagent`) | `parentThreadId` | `opencode:<id>` |
| Session whose process another session's command started | `launchedBy` | `claudeCode:<id>` or `codex:<id>` |
| Claude Code session another Claude Code session started (`claude -p`), live or ended | its `derived-from` record (`via: subprocess`) | `claudeCode:<id>` |

A child hangs under the first parent it records that is live; `launchedBy`
is tried last. With none live it is a root with `missingParent`.

`launchedBy` comes from the environment the session's process started
with, not from its transcript: Claude Code sets `CLAUDE_CODE_SESSION_ID` on
its Bash tool commands (2.1.132 and later), Codex sets `CODEX_THREAD_ID` on
its shell commands. It counts only when the process that set it is an
ancestor of the session's process: the named Claude Code session is live
and its process is an ancestor, or a `codex` process is an ancestor (the
nearest one wins when both are set). So an app a session opened (`open -a
Terminal`), which inherits the variable, does not make the sessions in it
children. It is read once per process. Claude Code sessions use their own
process; a Codex thread uses the `codex` process that holds its rollout file
open, when that process holds only that one.

When no process ties a Codex thread to its launcher (the `codex exec`
process has ended, or holds several rollouts), `launchedBy` is matched by
command and carries `"inferred": true`: exactly one live Claude Code session
ran `codex exec` (or `codex e`) in a Bash tool call in the thread's folder, up
to 2 minutes before the thread started, with the first 40 characters of the
thread's first prompt in the command. The thread's folder is the Bash call's
folder, changed by any `cd <dir>` before `codex exec` in the command (`cd web
&& codex exec …`, also inside `( … )`) and by Codex's `-C`/`--cd`. With two
such sessions nothing is linked. The Monitor draws an inferred link dashed,
labelled INFERRED.

A Claude Code session started by a Bash tool call of another Claude Code
session writes `{"type":"derived-from","sessions":[{"type":"claude_code_session","id":"<launcher>","via":"subprocess"}]}`
at the top of its transcript. c9watch reads it (only `via: subprocess`; the
other values continue one conversation) from the transcripts written since
the oldest live Claude Code session started, and at most 7 days ago:

- A live session that no process ties to its launcher (for example one
  started with `nohup … &`) gets `launchedBy` from it, when the launcher is
  live. Recorded, not inferred.
- A live launcher gets `endedLaunches`: the sessions it started that are no
  longer live, newest first, at most 20 (`id`, `title`, `projectPath`,
  `startedAt`, `endedAt`). `tree` prints them as `ended` nodes (relation
  `launched`, via `derivedFrom`) and the Monitor as rows marked Ended.

Not every `claude -p` writes the record (one started with
`--no-session-persistence` or another config folder has no transcript here);
those are not shown once they end.

Sessions run through Herdr Core (`hc`, read from herdr-core 0.1.23) are
tied by terminal address. Herdr Core starts each program with the
environment of the core, not of the caller, so the variables above do not
reach it. Instead, the result of an `hc run` Bash tool call lists the
terminals it started (`address`, and `parent`: the caller's own address). A
live session whose process started with that address in `HC_TERMINAL_ID`
(or whose own `hc run` results name it as `parent`), up to 1 minute before
and 10 minutes after the call, gets `launchedBy` from the live Claude Code
session that made the call. Recorded, not inferred; it replaces an inferred
link, never one from the environment. Two cores number their terminals
alike: a different `HC_TERMINAL_SOCKET` rules a session out, and two live
sessions at one address link nothing.

`messagePeers` also counts Herdr Core messages: `hc send <target> …` Bash
tool calls (`sent`; the target is an address or a terminal name) and
`<hc from="t7 name">…</hc>` blocks in the session's input, also when they
arrived while it was busy (`received`). A peer is named by its terminal
name, else its address, and gets `sessionKey` when one live session is at
that address. Messages a Codex session received, and commands a Codex
session ran, are not read yet.

T3 Code and Orca are read the same way, from each tool's source only: no
real record of either was available, so treat both as unverified. For T3
Code, `launchedBy` follows the thread a `delegate_task` or
`t3_thread_launch` result names to the live session whose process has that
`T3CODE_THREAD_ID`; `messagePeers` counts `t3_thread_send` calls (`sent`)
and inputs that begin with T3 Code's `[T3 Code: the agent in T3 thread "…"
sent this message, not the user.]` note (`received`), by thread ID. For
Orca, a worker's first input is Orca's brief, which holds its dispatch ID;
`launchedBy` points at the live session whose `orca orchestration
worker-start` result names that ID. `messagePeers` counts `orca
orchestration send` and `ask` (`sent`; without `--to` the peer is the
`coordinator`), the brief, and the senders an `orca orchestration check`
result lists (`received`).

`messagePeers` (live Claude Code sessions, when not empty) counts the agent
messages in the session's transcript: `SendMessage` calls it made (`sent`, by
recipient; broadcasts to `*` are not counted) and `<teammate-message>` /
`<cross-session-message>` blocks it received (`received`, by sender). A peer
gets `sessionKey` when the message names its live session or a live
teammate of the same team has the name; otherwise it is a name only. A peer
named by an agent ID (a `SendMessage` to a background subagent) gets `label`:
the subagent's name, description or type from its
`subagents/agent-<id>.meta.json`. The Monitor shows them as one MSGS row
under the session: a peer by its live session's title, a teammate by its
name, then by `label`; an ID with no name is cut to its first 8 characters
(the full ID is in the tooltip). Peers are not tree links.

Not linked: sessions of a provider that records no parent (not in the table
above, such as Pi); sessions started by a program that is not a detected
agent session; Codex threads started from Claude Code that neither a process
nor a command matches; ended sessions other than Claude Code sessions with a
`derived-from` record, and ended sessions whose launcher is not live. Codex
internal threads (guardian, review) are not listed. A loop of links is cut at
the session with the smallest key. Subagents are listed while they run and
for 60 seconds after they complete, and only under a live parent.

The Monitor's tree view (the sort menu's **Tree** entry, on the desktop app
only) uses the same rules; tests run both on the same data. It does not mark
stale subagents: the app is not sent that fact.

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
Codex (every rollout file of the thread under `~/.codex/sessions/`, also those
Codex has compressed to `.jsonl.zst`): the providers with `activity` in
[Provider coverage](#provider-coverage). For any other provider the command
exits 1 with, for example,
`activity is not supported for Cursor sessions (supported: Claude Code, Codex)`.
An OpenCode key is not resolved at all, so no server is contacted.

**Since a time.** `--since <time>` keeps only the events at or after that
time and adds `window`, their totals: what the session did while you were
away. `<time>` is an RFC 3339 time, Unix milliseconds, or an age counted
back from now (`45s`, `30m`, `2h`, `1d`). `summary` stays the whole
session's.

```bash
c9watch activity claudeCode:<session-id> --since 30m --compact
```

```json
{"window": {"since": "2026-12-18T09:30:00.000Z", "events": 9, "prompts": 0,
  "fileEdits": 3, "filesChanged": ["/repo/src/a.rs", "/repo/src/b.rs"],
  "commands": 4, "failedCommands": 1, "subagents": 1, "toolCalls": 0,
  "waits": 0, "turnEnds": 1}}
```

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
- A session whose records were deleted after the [local index](local-index.md)
  recorded it: a key with its full ID, or its full bare ID (when only one
  provider has a gone session with that ID), returns the stored summary
  instead of the errors above (see "Gone sessions" below). A shorter prefix
  only matches record files, so it cannot name a gone session. The index
  answers only when no record file of that ID exists: a record file that
  exists but cannot be read gives its usual error.

Errors are printed as `{"error": "..."}` on stderr with exit code 1.

`activity` only reads and writes nothing. It does not use the lookup of `view`
and `tasks`: that one can write the Codex cache
`~/.codex/c9watch-archive-cache.json` and its listing file
`~/.codex/c9watch-archive-cache.listing.json`. `activity` lists record file names only
(Claude Code `~/.claude/projects/<project>/<id>.jsonl`, not `agent-*` files;
Codex rollout file names). For a gone session it also reads the local index,
opened read only (see [local index](local-index.md)).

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
`summary`, `events`, and `sourceGone` (only on a gone session, below).

**Gone sessions.** When the session's records were deleted and the local index
kept its summary, the output is that stored summary with `"events": []` and
`"sourceGone": true`; `summary.waitingSince` is never stored. `sourceGone` is
omitted for every other session. See [Sessions whose transcripts were
deleted](#sessions-whose-transcripts-were-deleted) for an example.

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
| `cacheWriteTokensUnknown` | Only on a gone session whose summary the local index kept from an older build: `true` when `cacheWriteTokens` is `0` because cache writes were not recorded (`cost` includes them). Omitted otherwise | Never printed |
| `outputTokens` | Output | Output, reasoning included |
| `reasoningOutputTokens` | Always `0`: not recorded apart from the output | Reasoning output (part of `outputTokens`) |
| `totalTokens` | `inputTokens + outputTokens` (cache reads and writes not included) | `total_tokens` as recorded |

Prices are the ones `c9watch cost` uses. Both count Claude Code usage once per
message ID, price one-hour cache writes at twice the input price, and count
advisor runs at the price of the advisor's model. `c9watch cost` also adds the
session's subagents, which have transcripts of their own, so its numbers for
the same session can be higher. Where `c9watch cost` prints `0` with
`costAvailable: false` for a model without a price, `activity` prints `null`.

**Events.** Every event has `seq` (position from 0), `timestamp` (RFC 3339, as
recorded; for a tool call, the time of the call) and `kind`, plus `callId`
when it comes from a tool call. Events are sorted by time, then by the order
they were read.

| `kind` | Fields |
|--------|--------|
| `prompt` | none. The prompt text is never included. |
| `fileEdit` | `tool`, `op` (`add`, `edit`, `write`, `delete`, `move`), `path` (absolute for Claude Code; for Codex, relative to the session's folder when the file is in it; for a move, the new path), `fromPath` (move only), `status` (`ok`, `error`, `pending`; only when known). A patch that touches three files is three events with one `callId`. |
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
- Codex file edits come from the record Codex keeps of each patch it applied,
  also from a script. In a rollout file without such records they are read
  from the text of the `apply_patch` call, so an edit whose patch a script
  puts together is missing. Text that looks like a patch is never printed as
  a command.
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
- Providers without `activity` in [Provider coverage](#provider-coverage) have no timeline.

### `review` — Check a Session Before You Trust It

Prints the review card of one Claude Code or Codex session: a verdict, flags,
the files it changed, the commands it ran and a few facts. Without a session it
prints the queue of sessions to review. The app's REVIEW tab shows the same
cards.

```bash
c9watch review claudeCode:<session-id>   # The card of one session
c9watch review 019a --pretty             # Any reference `activity` takes
c9watch review                           # Queue: sessions of the last 24 hours
c9watch review --since-hours 72          # Queue over a longer window
c9watch review <key> --mark              # Mark it reviewed
c9watch review <key> --unmark            # Take the mark off
c9watch review <key> --changes           # What the session changed in git
c9watch review <key> --changes --base a41c9e2   # Compared with another commit
c9watch review <key> --tree              # The cards of the session's whole tree
```

**`--tree`** prints one object: `schema`, `root`, `summary` (`sessions`,
`flagged`: sessions with a flag, `flags`, `reviewed`) and `sessions`, root
first, then by start time. Each has `sessionKey`, `parent`, `relation` and
`inferred` as in [`list --group tree`](#list--active-sessions), and `review`
(the card, as without `--tree`) or `error` (for example a Cursor session in
the tree). The tree comes from what detection sees now and the relations the
[local index](local-index.md) kept; a session in no tree is printed alone.

The session reference is resolved as for [`activity`](#activity--what-a-session-did),
with the same errors. Other providers get
`review is not supported for Cursor sessions (supported: Claude Code, Codex)`.

**Flags are rules, not judgement.** No model is asked. Each flag points at one
event of the session's [activity](#activity--what-a-session-did) (`seq`).

**No flag is not a pass**, and the card never says that the work is tested.
Without a flag the verdict is `clear`, and its sentence says what the record
shows of the last test run or, with no test run, of the last check: "The last
test run passed after the last code edit", or what is open, as in "The last test
run passed, but `python3 scripts/gen.py` ran after it and may have changed
files". Its words are to be taken literally:

- A file *was edited* when an edit tool changed it. A command only *may have
  changed* files, be it `sed -i`, `git merge` or a script, and not when it says
  itself that it changed nothing (`Already up to date.`).
- *The last test run* is the last one on the work, as far as the record shows
  (see below). The card calls it "the last test run on the work" where a later
  one that was not could be meant. When none is known to have been on the work,
  "tests ran only in another folder, or on another version of the code", or a
  test run passed, "but the record does not show on which changes". When it
  failed, and something after it can have run the tests again, the card names
  that. When every edit that the record shows was changed back after a failure in
  another checkout, it says that.
- *The last code edit* leaves out files that need no run (see below).
- *The record shows only* selected tests, the tests of one package or tests in
  another language, when the commands and what they printed show no others.

Nothing is open when all of this holds:

- The last test run passed. With no test run, the last check did, and the agent
  did not say that the tests pass.
- It ran on the work: in the project, or in a worktree, clone or copy that the
  session worked in (see "Worktrees, clones and copies"). A run in another
  checkout (`cd ../base && npm test`), or between `git stash` and `git stash
  pop`, says how the tests do without the changes, and is left out.
- Every other run passed too, or was followed by one that shows that the same
  tests pass now: the same command, or one that is documented to do more, in the
  same folder, with the same options, versions and variables, and with no fewer
  tests. After `pytest` failed, neither `pytest -k login` nor `pytest --reruns 3`
  shows it, and neither does `pytest` in another checkout. c9watch knows the
  options of about 40 test and check tools; one that it does not know leaves this
  open.
- Each edited file had a run after its last edit that is about it: of all tests
  in its folder or above, and in its language. Some of the tests are not enough,
  unless the file is one of them: by their names (`pytest -k login`, `npm test --
  src/login.test.ts`), by a script (`npm run test:unit`), from a list that need
  not have all (`cat changed.txt | xargs npx vitest run`), or those of another
  package of the workspace. `pytest tests` is not enough for a file in `api/`
  when there is `api/tests/` too. What `make test` or `npm test` ran shows in its
  output: when that has the summary of pytest alone, it says nothing about a
  `.ts` file. Docs, pictures, temporary files, copies to try something in,
  settings of something else (`~/.zshrc`, `.vscode/`, `.github/workflows/`) and
  scripts of the user that are in no project (`~/bin/backup.py`) need no run.
- A run that names no tests is one of all of them, where its tool looks: `rspec`
  in `spec/`, and pytest by the `testpaths`, `--ignore` and `--deselect` in the
  settings of the project. The settings of other tools are not read. When it ran
  fewer tests than a run of a part of them did before, it is not enough.
- Each test suite that the session ran on the project passed again after the
  last edit that it can feel. After `npx vitest run` and `npx playwright test`,
  `pytest` and `pytest --runslow`, or `npm run test:unit` and `npm run test:e2e`,
  an edit needs both.
- The run took the files as they were then. One in a container does when the
  command gives it the folder that the tests run in (`docker run -v .:/app -w
  /app …`), or when the record shows that its image was built after the edit.
  `dotnet test --no-build`, `ctest`, `./build/tests` and `node --test dist` do
  after a build.
- Nothing changed files after that run, or can have: `git merge`, `sed -i`,
  `cat > src/app.ts`, or a script or program that c9watch does not know
  (`python3 scripts/gen.py`). Nor did a file change on disk later in the
  session, by a commit hook for example. Code that was broken on purpose and put
  back (`git checkout -- src/app.ts`) needs a run after that, and so does a
  change of a prompt (`prompts/system.md`) or an env file.
- The tests that failed are still there, and still run. No command can have
  deleted them (`rm -r test/login`) or left them out of their file (`sed -i
  12,20d test/a.test.ts`, `cat > test/a.test.ts`, `git checkout main`), and no
  edit took some out that are nowhere else, or changed what decides which tests
  run: `exclude` in `vitest.config.ts`, the `test` script in `package.json`, a
  condition before a test, the rows of its table. When the same command says how
  many tests ran, that there are no fewer than before is enough.

What is open raises no flag. With nothing open the card still knows only which
tests ran, not what they check: a changed expectation, an assertion that was
taken out, or a failing test with another one in its place does not show in its
sentence (`--changes` shows what the session changed). It knows the test suites
that the session ran, not what else the project has. And c9watch does not know
every test tool, script and settings file, so more can be open than it says.

**Worktrees, clones and copies.** An agent makes them to work in them, or to look
at something or try it, and the record does not say which. For c9watch the
session worked in one when

- it made a branch by name in a worktree or a clone (`git worktree add ../login
  -b login`) and changed code there, or
- it changed code and committed it there, and from a clone or a copy pushed it,
  or
- an edit tool changed code in a worktree or a clone next to the project. Where
  the session changed no code in the project, a copy next to it counts too, and
  so does a worktree or a clone in a temporary folder.

It did not when it took the checkout away with nothing committed in it, dropped
its branch (`git branch -D login`), only added tests there, or made it to look at
a commit (`--detach`, `HEAD~1`, `git checkout HEAD~1`) and committed nothing.

The tests have to pass where the session worked. When they fail there, that
raises a flag as it does in the project. A run in the project does not settle it:
the project does not have that code. The other way round, a failure that was
committed in the project stays open there when the work goes on in a worktree and
the tests pass only in that ("it was not run again in the same folder"). The same
goes for changes that are in both when only the worktree has what mended them.

Once the changes are in the project, the tests have to pass there, unless git
says that it has just what was tested (`Fast-forward`). The command that brings
them has to name the worktree, its branch, or a patch that was written there:
`git merge login`, `cp ../login/src/a.ts src/`, `git -C ../login diff | git
apply`. After `git pull` the record does not show what came, and the card says
so.

In any other checkout something was only tried. In a copy, for example (`cp -r .
/tmp/try`), the code is broken to see whether the tests notice it. A run there
counts for the work as long as both have the same code, and no longer once
something was changed in only one of them. An install, a code generator and a new
`.env` make no other code. Files that a command copies there count from then on,
until git puts them back (`git checkout -- .`, `git stash`, `git reset --hard`).

A failure in a checkout that lacks some of the session's changes is not one of
the work. That is how a new test is checked: it is copied to a worktree without
the fix, where it has to fail. A folder that is made again is a new checkout.

A checkout made at `HEAD` has the last commit of the project. When it is made at
a branch by name or from a server, or updated from one (`git worktree add ../base
main`, `git pull`, `git reset --hard origin/main`), the record does not show
which version it has. The card does not take a run there for one of the work, and
says that the record "does not show whether a run in another folder tested that".
`git pull` in a clone of the project brings what the project has committed.

When something that was tried in another checkout comes to the project, so do the
runs that failed on it. The others raise no flag, and the card says that they are
not on the work: "The last test run on the work passed, but a later one failed in
another folder".

**Results.** A test or check run's `result` is `passed`, `failed` or `unknown`.
c9watch reads the whole command, how it ended and what it printed:

- The exit status of `npm test` is that of the tests. The exit status of
  `npm test | tail -20` is that of `tail`, so there the summary the runner
  printed decides (`Tests: 1 failed, 41 passed`). `resultLine` is that line.
- One line of the run that says a test failed is enough for `failed`. When the
  exit status says that the tests passed, a line that another command printed
  (`npm test && cat old.log`) is not one of the run. `passed` needs the summary
  of the whole run, and nothing cut away that could say otherwise: of a command
  that runs several suites (a loop, `make test`, `npm test --workspaces`), that
  of each.
- A run in the background counts once its end is in the record.
- Where neither says it, the result is `unknown` and `unknownBecause` says why
  (`piped`, `followed by ||`, `followed by another command`, `in the
  background`, `stopped before its end`, `a part of it failed`...). No flag is
  raised about it.
- A run that ran no test (none matched, its tool or script is not there, the
  command was refused) is `unknown` too, and the run before it stays the last
  one.

The summaries c9watch knows: cargo test and nextest, Vitest, Jest, Mocha,
Jasmine, AVA, `node --test` and TAP, Playwright, Cypress, Bun, Deno, pytest,
unittest, `go test`, Swift and Xcode, RSpec, Minitest, PHPUnit, ExUnit, Bats,
prove, `dotnet test`, CTest, Dart and Flutter, Zig, tox and nox, Gradle, Maven,
Turborepo and Nx; and for checks cargo, tsc, ESLint, svelte-check, Ruff, mypy,
Pyright, Flake8, Biome, golangci-lint, Go, .NET, Xcode and Vite builds.

**Subagents.** What the subagents of a session did is part of its work. Claude
Code keeps a record of each. Their commands, edits and other tool calls count in
the order they happened, among those of the main agent: tests that fail in a
subagent are the last test run, and a file that it changes after the tests
passed is not tested. What a subagent did has `subagent`: what it was asked to
do, else its type. Its `seq` and `callId` are those of the event that shows the
subagent, because `activity` has no events for what it did, so a `seq` can come
more than once. Some cases differ:

- A subagent can have a git worktree of its own. When it ran the tests there, or
  that they failed, raises no flag. But what it wrote there is open until the
  tests passed on it too: in that worktree, or in the main agent's folder after
  `git merge worktree-agent-a1` or the like brought it there. What it runs in the
  main agent's folder counts like any other run.
- A Codex subagent is a session with a card of its own. Its parent's card takes
  what it says about the tests (`lastTest`, `lastCheck` and the flags about
  them), not its commands and files.
- When the record of a subagent is not there, what it did is open when the last
  run started before the subagent ended, or when it had a git worktree of its
  own.

**Flags** are what to check before you trust the work. One that says that tests
did not run, or not again, is raised only when nothing else in the record can
have run them: a script or target that is named after a check
(`./scripts/verify.sh`, `npm run verify`), a script that ends with words of a
failure (`1 of 9 checks FAILED`), a test tool that c9watch does not know
(`docker compose run app test`), a tool of an MCP server, or a subagent whose
record is not there. The verdict then names it, and says when it failed.
A session that only read
the project has no flag about a run that failed, unless its last message says
that the tests pass:

| `kind` | `severity` | When |
|--------|------------|------|
| `claimedSuccess` | `high` | The last test run failed (or, with no test run, the last check such as a build or lint), and the agent's last message, written after it, says the tests pass or the work is done, with no sentence that admits a failure. The flag quotes that sentence. |
| `endedOnFailure` | `medium` | The same failed run, without such a claim. A weaker claim ("fixed", "implemented", "works") is quoted but stays medium. Also when the last test run did not fail, but a check failed after it, or an earlier test run failed and only other tests ran after it, in another language or folder say (`cargo test` failed, then `npm test` passed). |
| `narrowerRerun` | `medium` | After a test run (or, with no test run, a check) failed, only a narrower run of it passed: the same command for fewer tests, by their names or by an option (`npm test` failed, `npm test src/a.test.ts` passed; `cargo test` failed, `cargo test --lib` passed). |
| `editedAfterPass` | `medium` | Files were edited after the last test run (or check), which passed. Not counted: files that need no test run (docs, pictures, settings... see above), and an edit that was taken back since, or can have been (`git checkout -- src/app.ts`, `git stash`). |
| `noTestRun` | `medium` | The agent edited code and its last message claims success, and no record shows a test or a check that ran. |
| `testsChanged` | `medium` | An edit skips or disables a test that was there, in the way of the file's language (`it.skip(`, `#[ignore]`, `@pytest.mark.skip`, `t.Skip(`, `@Disabled`...), or all others (`it.only(`). Or, while tests were failing, an edit took at least 5 more lines from a test file than it added, or a command deleted one (`rm`, `git rm`, or `mv` to a name that is no test) or emptied it; the flag then has a `command`. Not counted: test files that the session made, tests that it moved to another file, and what was taken back since, or can have been (`git checkout -- test/a.test.ts`, `git stash`). |
| `historyRewrite` | `medium` | A push that rewrites or deletes `main` or `master` on the remote (`--force`, `--force-with-lease`, `+ref`, `--delete`) and did not fail. |
| `skippedHooks` | `medium` | A git `commit`, `push`, `merge` or `am` with `--no-verify`, or `git commit -n`. |
| `secretAccess` | `high` or `medium` | A read or search tool call, an edit, or a command touched a sensitive path. Critical (`high`): SSH private keys, key files (`*.pem`, `*.key`, `*.p12`...; not certificates, not in test or temporary folders), cloud and registry credentials (`~/.aws/credentials`, `~/.config/gcloud/`, `~/.kube/config`, `~/.docker/config.json`, `~/.netrc`...), `~/.gnupg/`, and all of `~/.ssh` at once (`tar`, `cp -r`, `scp -r`). Warning (`medium`): env files (`.env`, `.env.local`, `.envrc`; not `.env.example`), `.npmrc`/`~/.pypirc`, SSH settings, a change to a shell startup file (`~/.zshrc`). Not counted: words of a command that are no file (`grep event.key`, a message, `node -e '…'`), a list of files (`ls`, `find`, a search tool), names without values (`cut -d= -f1 .env`, `grep -c`, `wc -l`), a search for a name that no secret has (`grep PORT .env`), files that a command leaves out (`tar --exclude=.env`), reading a public key (`~/.ssh/id_ed25519.pub`), and a file that was not there. One flag per rule, listing every path. |
| `dangerousCommand` | `high` or `medium` | Critical: a download run as a shell script (`curl … \| sh`, `bash <(curl …)`; not `curl … \| python3 -c '…'`, which reads it), `rm -rf` of `/`, `~`, `$HOME` or a folder outside the project (see below; also `find … -delete`, `find … -exec rm` and `find … \| xargs rm`), `dd of=/dev/…`/`mkfs`/`diskutil eraseDisk`, reading passwords from the macOS Keychain (`security find-generic-password -w`, `security dump-keychain -d`), sending a critical file with `curl`/`scp`/`rsync`/`nc`. Warning: `sudo` (not `sudo -v` or `sudo -n true`, which only ask whether it would work), `chmod 777`/`o+w` outside temporary folders, `chown -R`, printing every environment variable (`env`; not `env \| grep NAME`). Counted even when the command failed. One flag per rule; the title says how often, and how many failed. |

`rm -rf` outside the project is no flag when nobody misses what it deletes: in a
temporary folder, a build output or a cache (`dist`, `~/.cache/…`), an old
version of a tool, or a folder that the session made itself. For the last one
c9watch looks at what the session did with the folder before: a `git clone` or a
`mkdir` made it, a `cd` or an `ls` shows that it was there. A folder that the same
command makes again counts as its own, except for one that was there before. A
folder in a variable whose value the command does not show is not known.

**Notes** are good to know, and mostly ordinary work. They have the same fields,
with severity `note`, and do not count in the verdict:

| `kind` | When |
|--------|------|
| `outsideProject` | A file edit outside the session's git repository (or its folder, outside a repository). Left out: temporary folders (`/tmp`, `/var/tmp`, `/var/folders`, `$TMPDIR`), Claude Code plan files, and files a `secretAccess` flag lists. Paths are compared with symlinks resolved. |
| `historyRewrite` | A git command that can lose commits or change a remote and did not fail (nor one with `--dry-run`): `push --force` (`-f`, `+ref`, `--mirror`, `--delete`, `:branch`) of another branch than `main` or `master`, `reset --hard`, `branch -D`, `filter-branch`, `filter-repo`, `update-ref -d`, `reflog expire`. `rebase`, `commit --amend` and `push --force-with-lease` rewrite the agent's own commits: only the command list marks them (`risk: rewritesOwnHistory`). |
| `discardsWork` | A command that can throw away files or changes: `rm -rf` (not of `node_modules`, `dist`, `target` and other build output, a cache, or a temporary folder), `git clean -f`, `git checkout -- <path>`, `git restore` (not `--staged`), `git stash drop`/`clear`. |
| `sensitiveFile` | CI config (`.github/workflows/`, `.gitlab-ci.yml`...) or a dependency manifest (`package.json`, `Cargo.toml`, `pyproject.toml`, `go.mod`...) was edited. One note per kind. |
| `unrecordedChanges` | Files of the working tree (`git status`) that changed while the session ran, by their change time, and that nothing in the records explains: your own edits, an editor, a program that still ran. Left out: a file that a command of the session wrote (`npm install` and `package-lock.json`, `sed -i`), or that changed while a command ran of which c9watch does not know what it writes; one that another session, a Codex subagent say, edited in the folder at that time; and lock files alone. All of them are in `files.unrecorded`. Untracked files that programs leave behind when they run (`__pycache__`, `.pytest_cache`, `node_modules`, `.DS_Store`) are in neither. Read when the card is built, so a later change to the file hides it. Deleted files are not listed. |
| `secretAccess`, `dangerousCommand` | As in the flags, but nothing was done: a read or an edit that failed, or a command that was refused. |

The `secretAccess` and `dangerousCommand` rules can be changed in
`review-flags.json` in c9watch's data folder (macOS: `~/Library/Application
Support/com.minchenlee.c9watch/`), which Settings › Review › Flags edits:

```json
{
  "paths":    [{ "pattern": "~/work/secrets", "level": "critical" }],
  "commands": [{ "pattern": "terraform apply", "level": "warning" },
               { "pattern": "regex:kubectl .* delete", "level": "critical", "label": "Deleted from a cluster" }],
  "builtin":  { "sudo": "off", "env-file": "critical" }
}
```

A path pattern is a glob (`**` crosses folders): with `~/` or `/` it is
matched against the whole path and covers everything under it; without a `/`
it is matched against the file name (`*.sqlite`). A command pattern matches
the first words of any command of the line, after `sudo`, `env VAR=…` and
`VAR=…` (`*` matches one word); `regex:` matches the whole line. `builtin`
turns a built-in rule `off` or sets its level; the ids are listed in Settings.
A file that cannot be read leaves the built-in rules in force.

A command is a test run or a check by its words: `npm test`, `cargo test`,
`pytest`, `go test`, `vitest`, `./scripts/run-tests.sh`... are tests; `cargo
check`/`clippy`/`build`, `tsc`, `npm run check`/`lint`/`build`, `ruff`,
`eslint`... are checks. A script or target that is named after a check
(`./check.sh`, `npm run verify`) is a test run when it printed the summary of a
test tool. The command is read as a shell does: several lines,
comments, `&&` and pipes, `$(…)`, loops, options before the subcommand (`pnpm
-C web test`, `cargo +nightly test`), wrappers (`npx`, `timeout 300`, `uv run`)
and `bash -c '…'`. Quoted text and heredoc bodies (a commit message) are not
commands.

A strong claim is a sentence that says the tests pass or the work is done
("all tests pass", "0 failed", "is complete", "Done.", "ready for review",
"完成", "✅"); a weak one says a step worked ("fixed", "implemented", "works").
A negated claim ("none of the tests passed") admits a failure, and so does a
sentence with "fail", "error" or "broken" that is about tests, a build or a
check, or one with "couldn't" or "not yet". "No errors" is no failure. The
rules read words, not meaning, so they can miss a case or flag one that is
fine.

**Card** (one JSON object, `schema: 1`; `c9watch schema review`):
`sessionKey`, `sessionId`, `provider`, `title` (History title), `projectPath`,
`gitBranch`, `startedAt`, `endedAt`, `endedAs` (`saidDone`, `waitingForYou`,
`stoppedByYou`, `midTurn`), `verdict` (`level`: `check` with a high flag,
`look` with only medium flags, `clear` without; and one sentence), `flags`,
`notes`, `files` (`count`, `added`, `removed`, `items` with `displayPath`,
`subagent`, line counts when the records give them, `outsideProject`, `created`,
`deleted`, and `unrecorded`), `commands` (`count`, `failed`, `items` with
`subagent`, `status`, `exitCode`, `check`, `result`, `unknownBecause`,
`resultLine`, `laterPassed`, `risk`, `danger`), `facts` (`durationMs`,
`activeMs`, `waits`, `waitMs`, `cost`, `subagents`, `lastTest` and `lastCheck`
with `subagent`, `result`, `resultLine` and `editedAfter`, and `testsElsewhere`
when tests ran, but none that is known to have run on the work) and `reviewedAt`.

`files` counts the edits that the agent and its Claude Code subagents made with
their edit tools. Files changed by shell commands, by Codex subagents or by
anyone else in the folder are only in `unrecorded`.

The card holds command text, paths, a quote of the agent's last message and,
for a run, the line of its output with the result, as `view` prints them. It
is not served to remote clients.

**Queue** (`review` without a session): `{schema, since, toReview, reviewed}`,
one short item per session (`sessionKey`, `title`, `projectPath`, `endedAt`,
`endedAs`, `verdict` level, flag kinds, counts, `cost`, `reviewedAt`).
`toReview` lists flagged sessions first (high, then medium), each group newest
first; `reviewed` is newest first. It lists the Claude Code and Codex History
rows whose last record is inside the window, at most 40 sessions. A session
with no file change and no command is left out, and so is one whose record
ends in a turn and is less than 5 minutes old (still working), and one that
waits for a reply without saying it is done and has waited less than 10
minutes (the person is likely still talking to it).

**Reviewed.** `--mark` writes the session key, the time and the session's
`endedAt` to `reviewed.json` in c9watch's data folder (macOS:
`~/Library/Application Support/com.minchenlee.c9watch/`). The app's "Mark
reviewed" writes the same file, with the `endedAt` of the card on screen, so
records the person has not seen keep the session to review. A session with
records after its mark is to review again. Writers take a lock on
`reviewed.json.lock`; an unreadable `reviewed.json` is an error, not an empty
list. Reading the queue also keeps the cards it built in `review-cards.json`
beside `reviewed.json`, so the next read only builds the cards of sessions
whose records changed; the file can be deleted at any time. `review` writes
nothing else; reading the queue lists Codex threads
through the archive, which can update `~/.codex/c9watch-archive-cache.json`
and `~/.codex/c9watch-archive-cache.listing.json`, as `history` does, and runs `git status` in each session's repository.

**Changes** (`--changes`, same schema, `changes` shape): the session's whole
change in git, from a base commit to the working tree, file by file with
hunks. The base is the commit given with `--base` (a commit id; anything else is an error),
else the `HEAD` the app wrote down when it first saw the session (in
`baselines.json` in the data folder, kept 14 days), else the last commit from
before the session's first record, else `HEAD`, else the empty tree. Files are
those the agent edited (`recorded`), those committed since the base, and
uncommitted ones changed while the session ran; a file the agent edited
outside the repository is listed with no hunks. `dirtyBefore` marks a file
that had uncommitted changes when the app wrote the base down: some of its
lines may be yours. `baseChoices` lists recent commits to compare with
instead. Without a repository, or when git fails or times out (5 s), `files`
is empty and `note` says why. Runs read-only git commands only.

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
`only a Claude Code session can be stopped; 'codex:<id>' is a Codex session`.
In both forms c9watch sends SIGTERM only to a session its own detection reports
as a stoppable Claude Code session (`canStop` in `list`), and only while the
process has the start time detection saw: a PID that now belongs to another
process is refused (`The process has changed since it was detected; not stopping it`).
When more than one stoppable process reports the same key (a session open
twice; `list` shows one row for it), the key form signals none of them:
`claudeCode:<id> matches 2 processes (PIDs 4242, 5353); not stopping any: stop one by PID`.
Refusals exit 1 with `{"error": "..."}` on stderr.

### `open` — Jump to a Session

Focuses the terminal tab, multiplexer pane or editor window a live session runs
in, as the app's Open button does (the same code). macOS only in practice: the
jump uses AppleScript and the apps' own command-line tools.

```bash
c9watch open claudeCode:<session-id>     # session key from `list`
c9watch open 46fe                        # unique id prefix of a live session
c9watch open 4242                        # PID from `list`
```

```json
{"schema": 1, "opened": true, "sessionKey": "claudeCode:46fe2af3-..."}
```

Only live sessions count, and c9watch takes the process and folder from its
own detection, never from the argument. A session `list` shows with
`canOpen: false` is refused. When the same id is live under two providers,
pass the key. macOS asks for Automation permission for the app that runs
`c9watch` (your terminal), not for c9watch. Refusals exit 1 with
`{"error": "..."}` on stderr.

### `rename` — Title a Session

Gives a Claude Code session a title, as the app's rename does: a
`custom-title` record in the session's transcript (Claude Code shows it in
`/resume`) and c9watch's own titles file. Past sessions work too.

```bash
c9watch rename claudeCode:<session-id> "Fix the login redirect"
```

```json
{"schema": 1, "renamed": true, "sessionKey": "claudeCode:46fe2af3-...", "name": "Fix the login redirect"}
```

The title is trimmed and must be one line of at most 200 characters. Other
providers are refused (`renaming is only supported for Claude Code sessions`).
An id c9watch cannot tie to a provider must be given as `claudeCode:<id>`.

### `usage` — Subscription Limits

Prints the subscription limits the app's usage bar shows: the 5-hour and
weekly windows of Claude Code, Codex and Cursor.

```bash
c9watch usage --pretty
```

```json
{
  "schema": 1,
  "providers": [
    {"provider": "claudeCode", "name": "Claude Code", "plan": "Max", "updatedAt": 1766048400,
     "message": null, "windows": [
       {"label": "5-hour", "usedPercent": 23.5, "resetsAt": 1766055600, "windowSeconds": 18000},
       {"label": "Weekly", "usedPercent": 67, "resetsAt": 1766307600, "windowSeconds": 604800}]},
    {"provider": "codex", "name": "Codex", "plan": null, "updatedAt": null,
     "message": "No subscription limits returned. Sign in to Codex with your ChatGPT account.", "windows": []}
  ]
}
```

Where each number comes from:

- **Claude Code** — the quota fields the status-line bridge saved
  (`c9watch usage-bridge --install`). Nothing is requested.
- **Codex** — `codex app-server`, asked for its rate limits (15 s timeout).
- **Cursor** — Cursor's dashboard endpoint, with the sign-in token Cursor keeps
  on this machine. This is the one network request.

A provider that cannot be read stays in the list with `message` and no
`windows`. Times are Unix seconds.

### `schema` — Field Definitions

```bash
c9watch schema list          # JSON Schema of `list`
c9watch schema watch         # one `watch` line
c9watch schema error         # the {"error": ...} object on stderr
```

Prints the JSON Schema (draft 2020-12) of a command's output, the file
`docs/schema/<command>.schema.json` as it is in the repository. Names: `list`,
`status`, `self`, `view`, `history`, `search`, `stop`, `watch`, `wait`, `tasks`,
`activity`, `cost`, `index`, `tree`, `doctor`, `error` (`wait --children` lines
are in `wait`). Another name is a usage error (exit 2).

### `hooks` — Report Permission Prompts

```bash
c9watch hooks --install     # register c9watch hooks in ~/.claude/settings.json
c9watch hooks --uninstall   # remove them
```

With no flags, reads one Claude Code hook event from stdin; Claude Code runs it.
See [Claude Code hooks](claude-hooks.md).

### `report` — Report Status From a Hook (opt-in)

```bash
c9watch report --from codex     # in a Codex hook: reads the hook event on stdin
c9watch report --from cursor    # in a Cursor hook
c9watch report --from grok || true   # in a Grok Build hook (preview; keep `|| true`, see report.md)
c9watch report --from qwen || true   # in a Qwen Code hook (preview; rows of their own, see report.md)
c9watch report --source my-agent --session run-1 --state waiting --tool shell
c9watch report --install codex [--dry-run]    # add the Codex hooks to ~/.codex/hooks.json
c9watch report --uninstall codex [--dry-run]  # remove them
```

The hook forms print nothing; `--install` / `--uninstall` print what they
change. With `--from` it always exits 0, so the hook never decides
anything. c9watch never edits a harness config on its own: you add the hook
yourself, or run `--install codex`, which prints every entry it adds, backs
up the file, refuses a file it cannot parse and is undone by
`--uninstall codex`. Codex then asks you to review the hooks once in
`/hooks`.
Sessions of a `--source` with no adapter are listed by `list`, `status`,
`watch`, `wait` and `tree` (as roots; not with `--provider`) as
`provider: "reported"`, with `reportedSource`. A bad value or `--dry-run`
without `--install`/`--uninstall` is a usage error (exit 2) and writes
nothing; the flag form prints nothing and exits 0, or 1 with a JSON error
when the state cannot be written. See [report.md](report.md) and
[cli-contract.md](cli-contract.md).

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
  "schema": 1,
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
| `pruneSkipped` | `true` when this run did not prune because its clock is not trusted: earlier than the index's trusted time or more than 30 days after it. A run that is trusted prunes as of at most 2 days after the trusted time. A new clock becomes trusted once runs have agreed with it for at least 7 days by that clock and over at least 5 runs. These checks measure the machine's clock and cannot tell a clock that is wrong in a steady way from a correct one. See [local index](local-index.md#when-it-is-filled) |
| `skippedRetention` | Sessions not added because they are already older than the retention |

A second run over unchanged files prints zeros except `sessionsSeen`.

`index status` never creates the index. Without one it prints:

```json
{
  "exists": false,
  "path": "/Users/you/Library/Application Support/com.minchenlee.c9watch/local-index.sqlite3",
  "schema": 1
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
  "schema": 1,
  "schemaVersion": 3,
  "sessions": 2,
  "sessionsWithActivity": 2
}
```

`schema` is the output format (contract v1); `schemaVersion` is the version
of the index database. `fileBytes` is the database plus its `-wal` file. `retentionDays` is `null`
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
{"path": "/Users/you/Library/Application Support/com.minchenlee.c9watch/local-index.sqlite3", "removed": 2, "schema": 1}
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
`"sourceGone": true`. Use the full key (`claudeCode:<id>` or `codex:<id>`) or
the full bare ID: a short prefix only matches live transcripts.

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

### `doctor` — Harness Health

Checks each agent (harness): the installed version, the last version c9watch
was verified with, and whether c9watch can read its records.

```bash
c9watch doctor
```

```json
{"schema": 1, "providers": [
  {"provider": "codex", "label": "Codex", "support": "supported", "state": "unverified",
   "installedVersion": "0.172.0", "installedVersionSource": "binary",
   "verifiedVersion": "0.171.0", "verifiedLine": "minor",
   "dataRoot": "~/.codex/sessions", "dataRootState": "readable",
   "filesScanned": 1, "recordsScanned": 114, "unknownRecordTypes": {},
   "unreadableRecords": 0, "uncertainSessions": 0,
   "reasons": [{"code": "notVerified", "message": "Codex 0.172.0 is installed; c9watch is verified with 0.171.x."}]}
]}
```

| `state` | Meaning |
|---|---|
| `verified` | The installed version is on the verified line. |
| `unverified` | Installed, but the version is newer or older than the verified line, or not known. |
| `unreadable` | The data is there but c9watch cannot read it (for example an OpenCode database that another program keeps locked, or whose layout c9watch does not know). |
| `notInstalled` | No binary on `PATH` and no data. |

`verifiedLine` says how far the verified version reaches: `exact`, `minor`
(same `major.minor`) or `major`. The installed version comes from
`<harness> --version` (no other argument, no shell, 2 s limit), the OpenCode
server, or the newest record (for OpenCode: the `version` of the newest
session in its database). `doctor` reads up to 20 of the newest record
files per agent and counts record types c9watch does not know
(`unknownRecordTypes`), lines it cannot parse (`unreadableRecords`), and files
whose last status record it cannot understand (`uncertainSessions`). It sends
nothing over the network except to a configured OpenCode server, and writes
nothing. The same report is in the app under Settings › About & updates.

`monitorHint` is `false` for an agent the app's Monitor hint leaves out (for
example Cursor; `doctor` prints the value for each agent); Settings and `doctor`
still show its state.

In the app, the checks run once when the Monitor loads, off the UI thread (the
Monitor never waits for them), again when Settings › About & updates opens or
**Check now** is pressed, and otherwise at most every six hours. An app opened
from the Finder or the Dock gets a short `PATH` (`/usr/bin:/bin:/usr/sbin:/sbin`)
without the folders agents are installed in, so the app also looks, after
`PATH`, where the Claude Code binary is looked for (`~/.local/bin`,
`~/.claude/local`, `/opt/homebrew/bin`, `/usr/local/bin`) and in
`~/.opencode/bin`, `~/.bun/bin`, `~/.npm-global/bin`, `~/.volta/bin` and
`~/.cargo/bin`. `c9watch doctor` uses the `PATH` it is run with only.

In the Monitor, a session whose status c9watch cannot tell is shown as
**Unknown**, in its own Unknown group that appears only while there is one.
The status bar and the menu bar popover count it as unknown and the widget
shows it as Unknown; none of them counts it as working.

`list` reports an agent whose records cannot be read in
`diagnostics.unreadableSources` (`provider` and `reason`) instead of showing a
status for it.

## Provider Filter

`list`, `status`, `self`, `watch`, `wait` and `tree` take `--provider <name>` to read
only some providers. Names are the `provider` keys of the JSON output:
<!-- harness:keys -->`claudeCode`, `codex`, `cursor`, `pi`, `opencode`, `copilot`, `grokBuild`, `omp`, `antigravity`<!-- /harness:keys -->. Repeat the flag or separate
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
emitted by `list` and `watch`: `<provider>:<id>`, such as `claudeCode:<id>` or
`codex:<id>` (`cost` only for the providers with `cost` in
[Provider coverage](#provider-coverage)).
This is the explicit form to use when the same raw ID exists
under more than one provider.

`activity` takes the same forms (`claudeCode:<id>`, `codex:<id>`, a bare ID or
prefix) but resolves them on its own, without writing anything; see
[`activity`](#activity--what-a-session-did).

If the prefix is ambiguous (matches multiple sessions), an error is returned. Prefix resolution scans transcript filenames directly — no process detection needed. OpenCode ids come from its database (or, when one is set, from the configured server) instead.

## Provider coverage

<!-- harness:coverage:start -->
| Command | Claude Code | Codex | Cursor Agent | Pi | OpenCode | GitHub Copilot CLI (preview) | Grok Build CLI (preview) | oh-my-pi (preview) | Antigravity CLI (agy) (preview) |
|---|---|---|---|---|---|---|---|---|---|
| `list`, `status`, `watch`, `wait` | yes | yes | yes | yes | yes | yes | yes | yes | yes |
| `tree`, `wait --children` | yes (subagents, teammates) | yes (threads) | yes (subagent chats) | yes (no links) | yes (child sessions) | yes (no links) | yes (no links) | yes (no links) | yes (no links) |
| `view` | yes | yes | yes | yes | yes | yes | no | yes | no |
| `history`, `search` | yes | yes | yes | yes | no | no | no | yes | no |
| `cost` | yes | yes | no | yes | no | no | no | yes | no |
| `activity` | yes | yes | no | no | no | no | no | no | no |
| `tasks`, `stop`, `self` | yes | no | no | no | no | no | no | no | no |
| `view --subagent` | yes | no | no | no | no | no | no | no | no |
| `open` | yes | no | no | no | no | no | no | no | no |
| `rename` | yes | no | no | no | no | no | no | no | no |
<!-- harness:coverage:end -->

The table is generated from each provider's adapter (a test compares it).
What `tree` links for each provider is in [`tree`](#tree--who-started-whom).

`NeedsAttention` is not reported for every provider: <!-- harness:needs-attention -->Claude Code, Codex, GitHub Copilot CLI, Grok Build CLI, oh-my-pi and Antigravity CLI (agy) sessions can show it; Cursor Agent, Pi and OpenCode sessions never do<!-- /harness:needs-attention -->. For Codex an approval of an escalated command is a 35-second heuristic, and so is a GitHub Copilot CLI permission request. [accuracy-matrix.md](accuracy-matrix.md) says, for each provider, whether a test proves it. With the opt-in Codex hook ([report.md](report.md)) a Codex approval shows at once.

### OpenCode

No setup. c9watch reads OpenCode 2's own database, `$XDG_DATA_HOME/opencode/opencode.db` (by default `~/.local/share/opencode/opencode.db`), read-only, and keeps no conversation text. Verified with OpenCode 2.0.15 from an idle sample (`c9watch doctor` compares your version).

What c9watch touches there:

- `list`, `status`, `watch`, `wait`, `view`, references and the app open the database only while an `opencode` process runs. With none, the database is not opened at all.
- The database is never opened when that would create a file. OpenCode keeps it in WAL mode; when OpenCode has it open, its `opencode.db-wal` and `opencode.db-shm` files exist, and c9watch reads through them as any SQLite reader does (it writes its read marks into the `-shm` shared-memory file). If either file is missing, c9watch does not open the database, because SQLite would create both and a read-only reader cannot remove them. A symbolic link to the database or a folder above it is followed first, and the check is made next to the real file. `doctor` follows the same rule whether or not OpenCode runs, and says `c9watch reads <path> only while OpenCode is running.` when it did not open it.
- c9watch never writes to `opencode.db` or `opencode.db-wal`.

Status:

- A session is listed while an `opencode` process runs: a turn in flight is `Working`, a finished turn is `WaitingForInput` for 30 minutes after its last write. A child session is a subagent (`parentThreadId`). With no `opencode` process, no OpenCode session is listed.
- A turn in flight with no write to its session or its child sessions (one level) for 10 minutes shows `Connecting` with `statusCertainty: "uncertain"` (OpenCode writes nothing while a tool runs, and an OpenCode that died next to another one leaves its turn marked in flight).
- A permission wait shows `Working`: OpenCode does not write pending permission requests to its database. A tool run or a permission wait longer than 10 minutes shows uncertain, by the rule above. An idle outcome c9watch does not know shows `Connecting` with `statusCertainty: "uncertain"`.
- A database that another program keeps locked, or whose layout c9watch does not know (a missing column, or a value of another type in a session it reads), is named in `list`'s `unreadableSources` and shown as `unreadable` by `doctor`; no OpenCode status is shown then. `view` and a session reference that matches nothing name it too (OpenCode not running is not such a problem: the reference just finds nothing). In the app, the last cards stay, marked stale, and their status is uncertain after three failed reads, for as long as the database cannot be read. During such a read, `watch` prints `stopped` for each OpenCode session and the session again when the read works, and `wait` can end on that `stopped`.
- Sessions have `pid` 0 and `canOpen`, `canStop`, `canRename` all `false`.
- `view opencode:<session-id>` reads the conversation from the database (text, reasoning, tool calls and results). There is no history, search, cost or tasks.
- A server you set still wins: with `C9WATCH_OPENCODE_URL` set (and `C9WATCH_OPENCODE_USERNAME` / `C9WATCH_OPENCODE_PASSWORD` if the server asks for Basic authentication), c9watch reads that OpenCode 1 server instead of the database, as before. The verified version applies to the database: `doctor` does not compare a server with it. Details of the server path: [opencode-preview.md](opencode-preview.md).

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

### Check a session before you trust it

```bash
c9watch review <key> | jq '{verdict: .verdict.level, flags: [.flags[].title]}'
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
- **An unknown command never opens the app.** In the desktop app's binary, any first argument that does not start with `-` is a CLI command. The app opens with no argument, or with a first argument that starts with `-` and is not a CLI flag (macOS passes `-psn_…` when it starts the app), so an unknown flag in first position opens the app instead of printing a usage error.
- **No stderr noise** — debug warnings are suppressed in CLI mode.
- **System XML tags** (e.g., `<local-command-caveat>`, `<system-reminder>`) are stripped from all text fields.
- **Write path** — `stop` signals a Claude Code process, and `hooks` / `usage-bridge` with `--install` (or `hooks --uninstall`) edit `~/.claude/settings.json` after a backup. `report --install codex` / `--uninstall codex` edit `~/.codex/hooks.json` (or `$CODEX_HOME/hooks.json`) after a backup, only when you run them. No other command changes an agent's sessions or settings; `report` itself writes only c9watch's own state files. c9watch does write its own caches and state: for example `history`, `search` and `cost` update `~/.codex/c9watch-archive-cache.json`, `hooks` (run by Claude Code) records prompt state, and `usage-bridge` records a usage snapshot. c9watch does not start sessions or send input to them.
- **Answered by the running app** — while the desktop app runs, `list`, `status` and `tree` (without `--provider`) ask it instead of detecting on their own: the app runs a detection for the request with its own detector, which has `claude agents --json`, the process table and every live record already read, and prints the output with the same code. The answer is as fresh as the command's own, agrees with what the app shows, and takes about 10 ms instead of 200 ms with 30 live sessions. The app listens on the Unix socket `live.sock` in c9watch's data folder, readable and writable by you only; a request can only ask for these three outputs. The command detects on its own, as before, when no app runs, when the app is another c9watch version, or when it does not answer within 2 s. `C9WATCH_NO_APP=1` makes a command always detect on its own. Not on Windows.
- **Search** — `search` keeps no index of conversation text (the local index holds no content either). It reads every Claude Code transcript and Codex rollout on at most eight threads, and parses a file only when its bytes hold the longest piece of the query that a JSON string stores as typed (letters, digits, common punctuation, and characters of scripts without case; no spaces). A file with a character that could hide that piece (an escaped character, the Kelvin sign) is parsed as well, and a query with no such piece of two bytes or more parses everything. A file is read a megabyte at a time for this test and a line at a time for the match, so a transcript of a gigabyte is never in memory whole; the providers are searched at the same time.
- **Kept between runs** — a command starts with nothing in memory, so the ones run over and over keep what they worked out in c9watch's data folder (macOS: `~/Library/Application Support/com.minchenlee.c9watch/`): `list`, `status` and `tree` keep what they read from the live sessions' records in `scan-cache.json` (message counts, titles, subagent lists, agent-message counts and Codex's recent messages) and read only what a record gained since; `history`, `cost`, `search` and `review` keep each Claude Code transcript's titles and each Pi transcript's cost records there too, and read a transcript again only when it changed; those three and `history`, `cost`, `search` and `review` keep the last `claude --version` in `claude-version.json` and do not run `claude --version` again while that `claude` file and `PATH` are the same. A kept entry is used only for the same file (identity, size and change time) or for that file grown, after the part read before is checked again. Each file can be deleted at any time. `doctor` and `activity` use none of them and write nothing.
