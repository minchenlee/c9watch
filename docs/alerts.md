# Alert rules

Four rules that watch a live session and send an alert through the existing
notifications (roadmap M11). Every rule is off until the user turns it on:
in the app under Settings › Notifications › Alert rules, or with a
`c9watch watch --alert-*` flag ([cli-events.md](cli-events.md#alerts)).

The decision is one pure function, `AlertState::evaluate` in
`src-tauri/core/src/session/alerts.rs`. It reads no clock and no file: the
caller passes the sessions of one poll, the costs and the time.

## Rules, data and providers

"Last record" is the session's `modified` time, the one `c9watch list`
prints.

| Rule | Fires when | Data source | Claude Code | Codex | Cursor | Pi | OpenCode |
|---|---|---|---|---|---|---|---|
| `stalled` | `Working`, and the last record is at least N minutes old (N 1–180, default 15) | status and last record | yes: transcript file time (`sessions-index.json` entry on versions that write one) | yes: time of the last rollout line | yes: transcript file time | yes: time of the last message | not applicable (1) |
| `waiting` | `NeedsAttention` or `WaitingForInput`, and the last record is at least N minutes old (N 1–1440, default 30) | status and last record | yes | yes | yes | yes | not applicable (1) |
| `cost` | the session's cost is over N US dollars (N 0.01–10000, default 5) | the priced cost records of the session, read as the Cost tab reads them, every 60 s | yes | yes, when the model has a price | not applicable: no cost data | yes | not applicable (2) |
| `error` | `WaitingForInput`, and the last turn ended with an error | the harness's own error marker on the last message | yes (3) | not applicable (4) | not applicable (5) | yes (6) | not applicable (7) |

1. OpenCode is a preview read over HTTP. What its time field means has not
   been checked against its records. Waits for the database reader (M8).
2. c9watch reads no OpenCode cost. The OpenCode 2 database has a `cost`
   column (corpus sample); the reader is M8.
3. Claude Code writes the message it shows for a failed model request with
   `isApiErrorMessage: true` (model `<synthetic>`, `stop_reason:
   "stop_sequence"`). Checked in the Claude Code 2.1.336 binary on
   2026-12-04. Only an error on the last user or assistant message counts:
   a retry that went through writes a later message. No record in the
   corpus or on the build machine has one; the tests use lines made from
   that shape.
4. Codex does not write its error events to the rollout: `EventMsg::Error`
   and `StreamError` are "transient, non-durable" in
   `codex-rs/rollout/src/policy.rs` (main, read on 2026-12-04).
   `turn_aborted` is written, but it marks an interrupt, not an error.
5. No error field was found in Cursor transcripts or in c9watch's Cursor
   reader.
6. Pi writes `stopReason: "error"` (with `errorMessage`) on the assistant
   message of a failed request (`StopReason` in `@earendil-works/pi-ai`
   1.8.0). `"aborted"` is an interrupt and does not count. No record in the
   corpus has one; the tests use lines made from that type.
7. The OpenCode 2 database records a failed turn (an `idle` row with
   `outcome: "failed"`, after an assistant row with `finish: "error"`, in
   the corpus sample), but c9watch does not read that database until M8.

## When an alert is sent

- Once per episode: when the condition turns true between two polls of the
  same watcher (the app, or one `watch` process). Repeated polls do not send
  it again.
- A condition that is already true when the watcher first sees the session,
  or right after the rule is turned on or its threshold changed, is
  recorded without an alert. Starting the app does not send an alert for
  every session that has waited for hours.
- The rule re-arms when the condition is false at a poll, or when a newer
  last record starts a new episode (`stalled`, `waiting`, `error`). `cost`
  sends once per session until its threshold changes.
- A session missing from a few polls (a provider that did not answer) keeps
  what was sent. A session not seen for an hour is forgotten.

## Sessions c9watch is not sure about

- Only a source marked fresh counts. `waiting` also accepts a stale one:
  a waiting session writes nothing, and Codex, Cursor and Pi mark an idle
  record stale after 30 minutes. A partial, unavailable or unknown source
  never alerts, and leaves what was known as it was.
- `Connecting` never alerts (`cost` aside, which does not look at status).
  A future "uncertain" status (M2) is to be treated the same way: the
  status-based rules fire only on `Working`, `NeedsAttention` and
  `WaitingForInput`.
- In the app, while Claude Code detection fails, the kept Claude Code
  cards are left out of the rules.

## What an alert shows

- Notification (macOS): the same title as the other notifications, and
  `{alert} · {provider} · {project}`. No preview text, whatever the detail
  setting. It goes through the master switch, the sound and the cooldown of
  the other notifications.
- Web clients: the same broadcast as the other notifications, with the body
  `{session name}: {alert}` and an `alert` field naming the rule.
- `watch`: an `alert` line ([cli-events.md](cli-events.md#alerts)) with no
  `session` object.

The alert lines: `No new activity for {n} min`, `Waiting for you for {n}
min`, `Cost over ${amount}`, `Turn ended with an error`.

## Settings

The rules are saved with the notification preferences
(`notifications.json`, key `alerts`): `stalled`, `stalledMinutes`,
`waiting`, `waitingMinutes`, `cost`, `costUsd`, `error`. A missing key
takes its default. Saving checks every threshold against its bounds, on
or off.
