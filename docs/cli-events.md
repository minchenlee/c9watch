# CLI events: `watch` and `wait`

`c9watch watch` streams one JSON event per line while sessions change.
`c9watch wait` blocks until one session meets a condition, prints that one
event, and exits. Both use the same event rules (`src-tauri/core/src/cli/watch.rs`),
so a script can switch between them without new parsing.

Neither command needs Herdr, tmux, or a terminal. Use them in place of
reading a terminal pane in a loop.

## Event line

Every line is a complete JSON object. Field definitions as JSON Schema:
`c9watch schema watch` and `c9watch schema wait` ([schema/watch.schema.json](schema/watch.schema.json));
what the contract promises: [cli-contract.md](cli-contract.md).

| Field | Type | In | Meaning |
|---|---|---|---|
| `schema` | number | all | Format version. Now `1`. It changes only for a breaking change; new fields can appear without a change. |
| `event` | string | all | `started`, `status_changed`, `stopped`, or `alert` (`watch` only, when an `--alert-*` flag is given). |
| `sessionId` | string | all | The agent's own session id. Two agents can use the same id. |
| `sessionKey` | string | all | `provider:sessionId`. Unique. Use this to tell sessions apart. |
| `timestamp` | string | all | RFC 3339 time of the poll. |
| `status` | string | `started`, `status_changed`, `alert` | `Working`, `NeedsAttention`, `WaitingForInput`, or `Connecting`. |
| `previousStatus` | string | `status_changed`, `stopped` | Status in the previous poll (an uncertain `Connecting` too). |
| `provider` | string | `started`, `status_changed`, `alert` | The session's provider key, the same values as `provider` in `c9watch list` ([cli.md](cli.md)). New providers add values. |
| `session` | object | `started`, `status_changed` | The session as `c9watch list` shows it (`--compact` gives the short form; `wait` always uses the short form). |
| `rule` | string | `alert` | `stalled`, `waiting`, `cost`, or `error`. See [Alerts](#alerts). |
| `since` | string | `alert` (`stalled`, `waiting`, `error`) | RFC 3339 time of the session's last record: what the rule counts from. |
| `minutes` | number | `alert` (`stalled`, `waiting`) | The threshold given to the flag. |
| `costUsd` | number | `alert` (`cost`) | The session's cost in US dollars when the alert fired. |
| `thresholdUsd` | number | `alert` (`cost`) | The threshold given to `--alert-cost`. |

### Events

| Event | When |
|---|---|
| `started` | The session is seen for the first time. `watch --changes-only` skips these. |
| `status_changed` | `status` or the pending tool (`session.pendingToolName`) changed since the previous poll. The status can stay the same when only the tool changed. |
| `stopped` | The session is no longer in the live list (the process ended, or the session went stale). Sent once. |
| `alert` | An alert rule turned on with a `watch --alert-*` flag fired for the session. See [Alerts](#alerts). |

Statuses:

| Status | Meaning |
|---|---|
| `Working` | The agent runs tools or thinks. |
| `NeedsAttention` | The agent waits for you: a permission prompt or a question. |
| `WaitingForInput` | The agent finished its turn and waits for your next prompt. |
| `Connecting` | The session is starting, or has had no activity yet. Also used when c9watch cannot understand the status: then `session.statusCertainty` is `uncertain`. |

An uncertain status meets no `needs-input` or `done` condition, and a change
between certain and uncertain is a `status_changed` event. `wait --until done`
remembers the last certain status across an uncertain spell: `Working`, then
uncertain, then `WaitingForInput` meets it, as `Working` then
`WaitingForInput` would. A wait that starts while the status is uncertain is
met when the status becomes certain and is not `Working`.

### Example

The `session` object is shortened here.

```json
{"schema":1,"event":"status_changed","sessionId":"2503881a-33cc-4544-b71d-4f5f4ba6fe5e","sessionKey":"claudeCode:2503881a-33cc-4544-b71d-4f5f4ba6fe5e","status":"NeedsAttention","previousStatus":"Working","provider":"claudeCode","session":{"id":"2503881a-…","status":"NeedsAttention","pendingToolName":"Bash","projectPath":"/Users/me/spark","sessionName":"spark"},"timestamp":"2026-10-14T14:50:02+00:00"}
{"schema":1,"event":"stopped","sessionId":"2503881a-33cc-4544-b71d-4f5f4ba6fe5e","sessionKey":"claudeCode:2503881a-33cc-4544-b71d-4f5f4ba6fe5e","previousStatus":"WaitingForInput","timestamp":"2026-10-14T15:02:40+00:00"}
```

## `watch`

```bash
c9watch watch                          # started burst, then changes, every 2 s
c9watch watch --json                   # same output; --json is accepted for scripts
c9watch watch --compact --changes-only # only changes, short session objects
c9watch watch --project myapp -i 5     # one project, every 5 s
```

Output is always NDJSON. `--json` changes nothing.

### Alerts

`watch` adds `alert` lines when you turn on alert rules with flags. With no
`--alert-*` flag there are no `alert` lines and the output is as before.
The flags are the only source: `watch` does not read the app's settings, and
the app does not need to run.

| Flag | `rule` | Fires when |
|---|---|---|
| `--alert-stalled <MINUTES>` (1–180) | `stalled` | A `Working` session has written no new record for this many minutes. |
| `--alert-waiting <MINUTES>` (1–1440) | `waiting` | A session has been `NeedsAttention` or `WaitingForInput` for this many minutes, counted from its last record. |
| `--alert-cost <USD>` (0.01–10000) | `cost` | The session's cost goes over this many US dollars. Costs are read every 60 s, the way `c9watch cost` reads them (see below). |
| `--alert-error` | `error` | The session's last turn ended with an error and it is `WaitingForInput`. |

A value out of its bounds is a usage error: exit 2, the argument parser's
text on stderr ([cli-contract.md](cli-contract.md#exit-codes)).

Each alert is sent at most once per episode: when its condition turns true
between two polls. A condition that is already true at the first poll is
not sent. A new record starts a new episode, so a session that works again
and then stops again can alert again; the same episode never alerts twice.
`cost` alerts once per session. Not every provider has the data for every
rule; see [alerts.md](alerts.md).

With `--alert-cost`, `watch` reads every 60 s what `c9watch cost` reads:
the Claude Code transcripts under `~/.claude/projects` (the changed ones,
not subagent transcripts), the Codex rollouts under `~/.codex/sessions`
(the changed ones), and every Pi transcript. It writes
`~/.claude/cost-cache.json` and `~/.codex/c9watch-archive-cache.json` when
a transcript changed, as `c9watch cost` does. A failed read is logged and
no `cost` alert is sent until the next read succeeds. Details in
[alerts.md](alerts.md#cost-reads). An `alert` line carries no `session`
object and no conversation text: join it with `list` by `sessionKey`.

```bash
c9watch watch --changes-only --alert-waiting 30 --alert-error
```

```json
{"schema":1,"event":"alert","rule":"waiting","sessionId":"019a2b3c-…","sessionKey":"codex:019a2b3c-…","provider":"codex","status":"WaitingForInput","since":"2026-10-14T14:20:02+00:00","minutes":30,"timestamp":"2026-10-14T14:50:04+00:00"}
{"schema":1,"event":"alert","rule":"cost","sessionId":"2503881a-…","sessionKey":"claudeCode:2503881a-…","provider":"claudeCode","status":"Working","costUsd":5.42,"thresholdUsd":5.0,"timestamp":"2026-10-14T15:01:12+00:00"}
```

## `wait`

```bash
c9watch wait <session> --until <condition> [--timeout <seconds>] [--interval <seconds>]
```

`<session>` is a session key (`codex:…`), a session id, or a unique prefix of
either, like the other commands. It must match exactly one **live** session
(one that `c9watch list` shows).

| Condition | Met when |
|---|---|
| `needs-input` | The status is `NeedsAttention` or `WaitingForInput`. Met at once if it already is. |
| `done` | The status changes from `Working` to anything else, or the session stops. **Met at once if the session is not `Working` at the start** (including `Connecting`, unless it is uncertain). An uncertain spell in between is skipped: see [Status values](#status-values). |
| `ended` (alias `stopped`) | A `stopped` event. |
| `any-change` | Any `status_changed` or `stopped` event after the first poll. |

When the condition is met, `wait` prints the event that met it (one line,
short `session` object). When it is met at once, that event is `started`.

| Exit code | Meaning |
|---|---|
| `0` | The condition is met. The event is on stdout. |
| `2` | Usage error (a bad flag or value), text from the argument parser on stderr. |
| `4` | No live session matches, or more than one does. The error is JSON on stderr. (Up to v0.12.0 this was `2`.) |
| `3` | The session stopped while waiting for `needs-input`. The `stopped` event is on stdout. |
| `124` | `--timeout` ran out (same code as `timeout(1)`). Nothing on stdout. |
| `1` | Other error, such as the session list cannot be read. JSON on stderr. |

Timing: one poll reads every session, so it takes about as long as
`c9watch list` (about 2–4 s with 30+ sessions in a release build; a debug
build is about ten times slower). `--timeout` is exact even while a poll is
running. With a timeout shorter than one poll, `wait` exits `124` before it
can check the session.

## `wait --children`

```bash
c9watch wait <session> --children --until done [--timeout <seconds>] [--interval <seconds>]
c9watch wait <session> --children --until ended
```

Waits for a whole tree: the addressed session and everything under it, as
[`c9watch tree`](cli.md#tree--who-started-whom) links them. To wait for a
tree from its top, address its root.

- **Which node.** `<session>` is resolved like plain `wait`: it must match
  exactly one live session. That session and its descendants are waited for,
  not its parent or siblings.
- **Members.** At every poll: the addressed session; every live session that
  records a member as its parent (`teammate.leadSessionId`, `parentThreadId`,
  `rootSessionId` or `launchedBy`, whether or not that parent is still live); and the
  Claude Code subagents of member sessions. A member stays a member after it
  stops.
- **`done`.** Met at the first poll where no member session is `Working` and
  no member subagent is `running` (a `stale` one, below, does not count). As
  with plain `done`, it is met at once when nothing in the tree works at the
  start; `Connecting` does not count as working. A live member whose status
  c9watch cannot tell (`statusCertainty: uncertain`) is not done either: the
  wait goes on until its status is certain and not `Working`, as for plain
  `done` (roadmap M2).
- **`ended`.** Met when no member session is live and no member subagent is
  running (again, `stale` ones do not count).
- **A subagent call that never gets a result.** A call is `running` until its
  result is in the parent's transcript. If the parent's transcript shows a
  turn boundary after the call (a prompt, an interrupt line, an end of turn;
  the rules of the activity timeline), the parent went on without the result:
  the call is `stale` and not waited for. A call that really runs keeps the
  parent's turn open, so nothing of that kind follows it.
- **A child that appears later** (a new teammate, thread or subagent) becomes
  a member while the wait goes on, and is waited for. A child that starts
  after the condition was met is not.
- **A child that vanishes** (its session stops, or a subagent leaves the list)
  no longer works. A child that outlives its parent is still waited for.
- Other conditions (`needs-input`, `any-change`) are an error with
  `--children` (exit `1`).

When the condition is met, one line is printed:

```json
{"schema":1,"event":"tree_done","sessionId":"<id>","sessionKey":"claudeCode:<id>","nodes":[{"key":"claudeCode:<id>","type":"session","status":"WaitingForInput"},{"key":"claudeCode:<id>#toolu_01","type":"subagent","subagentStatus":"completed"},{"key":"claudeCode:<teammate id>","type":"session","stopped":true,"previousStatus":"Working"}],"timestamp":"2026-10-14T15:02:40+00:00"}
```

| Field | Meaning |
|---|---|
| `event` | `tree_done` (`--until done`) or `tree_ended` (`--until ended`) |
| `sessionId`, `sessionKey` | The addressed session |
| `nodes` | Every member seen, the addressed session first, then by `key`. Sessions: `status`, or `stopped: true` with `previousStatus`. Subagents: `subagentStatus` (`running`, `completed`), plus `stale: true` for a stale call, or `stopped: true` |

Exit codes: `0` met (the line is on stdout), `4` no single live session
matches (also when `<session>` is a subagent key, which is not a session),
`124` timeout (nothing on stdout), `1` other errors, `2` usage errors (as for
every command). Exit `3` is not used. Each poll also reads the subagents of the live Claude Code sessions, so
a poll takes a little longer than `c9watch list`.

Limits: a Claude Code subagent is known only from its parent's transcript,
so it is followed only while the parent session is live, and a completed
subagent leaves the list 60 seconds after it completes. A call that never
gets a result is still waited for while its parent's transcript shows nothing
after it (a session that hangs or crashes mid-call, with no later prompt or
end of turn); pass `--timeout` so such a wait ends. A session that records no
parent (Pi; Claude Code started by a program that is not a detected agent
session; a Codex thread started from Claude Code) is never a member unless it
is the one addressed.

## Shell example: notify me when a session needs me

```bash
#!/bin/sh
# Usage: notify-when-needed.sh <session>
session="$1"
event=$(c9watch wait "$session" --until needs-input)
case $? in
  0)
    name=$(printf '%s' "$event" | jq -r '.session.sessionName')
    status=$(printf '%s' "$event" | jq -r '.status')
    osascript -e "display notification \"$name: $status\" with title \"c9watch\""
    ;;
  3) echo "session ended before it needed you" ;;
  4) echo "no single live session matches $session" >&2; exit 4 ;;
esac
```

Wait for a worker to finish its turn, for up to 10 minutes:

```bash
c9watch wait codex:01a13add --until done --timeout 600 || echo "still working"
```
