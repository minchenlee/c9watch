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
prints, except for Claude Code: there it is the `timestamp` of the last
user or assistant record in the transcript. `modified` can come from a
`sessions-index.json` entry that current Claude Code no longer updates,
and the file time also moves for lines that are not messages (c9watch's
own rename appends a `custom-title` line; Claude Code writes
`permission-mode`, `last-prompt` and similar lines without a time). Those
lines never start a new episode. For the `stalled` clock only, any write
to the transcript counts as activity (see below). The message time is
used only by the rules (`AlertInput::from_session`); `list` is unchanged.

| Rule | Fires when | Data source |
|---|---|---|
| `stalled` | `Working`, and the last record, the last write to the transcript (Claude Code), and the moment this watcher saw the session turn `Working` are all at least N minutes old (N 1–180, default 15) | status and last record |
| `waiting` | `NeedsAttention` or `WaitingForInput`, and the last record is at least N minutes old (N 1–1440, default 30) | status and last record |
| `cost` | the session's cost is over N US dollars (N 0.01–10000, default 5) | the priced cost records of the session, read as the Cost tab reads them, every 60 s |
| `error` | `WaitingForInput`, and the last turn ended with an error | the harness's own error marker on the last message |

Which provider each rule supports follows from the provider's capabilities
(`AlertRule::supports`: `stalled` needs record times and a session that
stays `Working` while nothing is written, `waiting` record
times or the start of a wait, `cost` cost data, `error` an error marker).
The table is generated from them for the providers c9watch has a reader
for, and a test compares it with this page:

<!-- harness:alerts:start -->
| Rule | Claude Code | Codex | Cursor | Pi | OpenCode | Copilot | Grok Build CLI | oh-my-pi | Antigravity |
|---|---|---|---|---|---|---|---|---|---|
| `stalled` | yes | yes | yes | yes | not applicable | not applicable | not applicable | yes | yes |
| `waiting` | yes | yes | yes | yes | not applicable | yes | yes | yes | yes |
| `cost` | yes | yes | not applicable | yes | not applicable | not applicable | not applicable | yes | not applicable |
| `error` | yes | not applicable | not applicable | yes | not applicable | yes | yes | yes | not applicable |
<!-- harness:alerts:end -->

Per provider (the numbers point to the notes below):

- Claude Code: `stalled` reads the time of the last user or assistant
  record; `error` (3).
- Codex: `stalled` reads the time of the last rollout line; `cost` only
  when the model has a price; no `error` (4).
- Cursor: `stalled` reads the transcript file time; no cost data; no
  `error` (5).
- Pi: `stalled` reads the time of the last message; `error` (6).
- OpenCode: no `stalled` or `waiting` (1), no `cost` (2), no `error` (7).
- Copilot: no `stalled`, and `waiting` only under 10 minutes (9); no
  cost data; `error` (10). A preview read from the published event
  schema, not yet from a real record.
- Grok Build: no `stalled`, and a 2.x `waiting` only under 10 minutes
  (12); `waiting` reads the time of the last event (1.x) or the session's
  last write (2.x); no cost data; `error` (11). A preview read from Grok
  Build's source and bundle, not yet from a real record.
- Reported sessions (8), which have no reader and are not in the table:
  `waiting` only, from when the wait (or the state) began; no `stalled`
  (no activity data), no `cost` and no `error` (no cost or error data).

1. Since M8 c9watch reads OpenCode's database, and a session's `modified`
   is its last write there. The rule stays off for OpenCode (its
   `record_times` capability is off) until the owner decides to turn it
   on (M8 decisions, "Open for the owner").
2. c9watch reads no OpenCode cost. The OpenCode 2 database has a `cost`
   column (corpus sample); the M8 reader does not read it.
3. Claude Code writes the message it shows for a failed model request with
   `isApiErrorMessage: true` (model `<synthetic>`, `stop_reason:
   "stop_sequence"`). Checked in the Claude Code 2.1.336 binary on
   2026-12-04. Only an error on the last user or assistant message counts:
   a retry that went through writes a later message. Every failed request
   counts (server errors, rate-limit and usage-limit messages, refusals),
   except the exact text `API Error: Request was aborted.`: Claude Code
   writes that, with the same flag, when a request is cancelled on purpose
   (an interrupt, or an in-process teammate being parked), which is not a
   failure. No record in the corpus or on the build machine has one; the
   tests use lines made from that shape.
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
   the corpus sample). The M8 reader reads `idle_outcome` for the status
   only; the rule stays off for OpenCode (`error_marker` is off).
8. Sessions of a source with no adapter, known only from `c9watch report`
   ([report.md](report.md)). c9watch keeps their status and nothing else:
   no transcript, cost or error marker. A hook reports changes of state,
   not activity, so a long `working` with no report says nothing about a
   stall. `waiting` counts from the start of the oldest open wait
   (`NeedsAttention`), or from when the state last changed
   (`WaitingForInput`); a later report that changes nothing does not
   restart it. Such a session disappears 1 hour after its last report, so
   a `waiting` threshold over 60 minutes never fires for it. Reports on
   Codex or Cursor sessions do not change these rules: those sessions are
   Codex or Cursor rows. A Codex wait the hook reported counts from when the wait began.
   A Codex subagent's reported wait ends after 1 hour
   ([report.md](report.md)), so a `waiting` threshold over 60 minutes
   cannot fire for it.
9. c9watch reads no process evidence for Copilot CLI, so a turn with
   nothing written to `events.jsonl` for 10 minutes cannot be told from
   one whose process is gone: it shows as uncertain (`Connecting`), which
   never alerts. So `stalled` is not supported for Copilot (it would only
   count while the session stays `Working`), and a Copilot wait is shown
   for at most 10 minutes without a write: a `waiting` threshold of 10
   minutes or more never fires for it. The first "needs you"
   notification, 35 seconds into a permission request, still goes out.
   `waiting` counts from the time of the last event.
10. GitHub Copilot CLI's session event schema (`@github/copilot` 1.0.121)
   has a persisted `session.error` event; c9watch marks the turn as ended
   with an error when it reads one, until the next user message. No real
   record has one yet; the tests use events made from that schema.
11. Grok Build 1.x writes `turn_ended` with `outcome: "error"`
    (`TurnOutcomeLabel` in the open-source `xai-grok-session-events`,
    commit 2bdd1d6); c9watch marks the turn as ended with an error until
    the next `turn_started`. In 2.x a turn record with the status
    `failed` sets the same mark, and the status shows as unknown. No real
    record has either yet; the tests use records made from those sources.
12. A running Grok Build 2.x turn with nothing written for 10 minutes
    (`STALE_RUN_MS`) shows as uncertain (`Connecting`), which never
    alerts, as Copilot's (9): a `stalled` threshold of 10 minutes or more
    would never fire for 2.x. One capability covers 1.x and 2.x, so
    `stalled` is not supported for Grok Build. The same holds for a 2.x
    wait from `report --from grok`: the turn is still running, so with
    nothing written for 10 minutes the session shows as uncertain and a
    `waiting` threshold of 10 minutes or more does not fire for it. 1.x
    waits are not affected.

## When an alert is sent

- At most once per episode, per watcher (the app, or one `watch`
  process). An episode is the last record time the condition counts from
  (`stalled`, `waiting`, `error`); the `since` of a `watch` `alert` line is
  that time. An episode that fired never fires again: not when the status
  flips and comes back on the same record, not when a line that is not a
  message is written, and not when the clock steps back and forward. A
  newer last record is a new episode and can fire.
- `stalled` counts its clock from the latest of the last record, the last
  write of any kind to the transcript (Claude Code: the file's
  modification time), and the moment the watcher saw the session turn
  `Working` from another status. Any write is activity for the clock: a
  long tool run that writes only `progress` lines is not a stall, and a
  Claude Code session that shows `Working` for a few seconds after a write
  (a rename included) is not one either. The episode stays the last
  message, so a write that is not a message can only delay a stall alert
  by one threshold, never cause one or repeat one. A false stall is worse
  than a late one.
- An `error` ending with no record time has no name: it fires, and the
  next false check (the session working again) clears it, so the next
  error ending fires too. A status flip without a new turn can then alert
  again; this only happens when the record has no time.
- `cost` sends once per session for a threshold: a later dip under it, or
  a cost read that misses the session, does not send it again. Changing
  the threshold starts over. A session missing from a cost read is
  unknown, not under the threshold.
- A condition that is already true when the watcher first sees the session,
  or right after the rule is turned on or its threshold changed, is
  recorded without an alert. Starting the app does not send an alert for
  every session that has waited for hours. This also hides, for now (an
  open question for the owner): a session already over the cost threshold
  when the first cost read arrives; a source that turns fresh while the
  condition already holds; and turning a rule on, or lowering a threshold,
  while the condition holds.
- A session missing from a few polls (a provider that did not answer) keeps
  what was sent. A session not seen for an hour is forgotten.
- In the app, when the `error` alert of a session is shown as a native
  notification, the "Reply ready" notification of that session in the same
  poll is not sent: one turn notifies once. If the alert is not shown (the
  master switch or the rule off, its cooldown, a failed delivery), "Reply
  ready" goes as usual. With the `error` rule off, nothing changes.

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

- Native notification (macOS): the same title as the other notifications,
  and `{alert} · {provider} · {project}`. No preview text, whatever the
  detail setting. It goes through the master switch, the sound and the
  cooldown of the other notifications. The desktop app is for macOS, and
  Settings › Notifications (where the rules are turned on) is shown only
  there. On other platforms the rules stay off unless `notifications.json`
  is edited by hand; the same switch and cooldown then apply.
- Web clients: the same broadcast as the other notifications, with the body
  `{session name}: {alert}`, an `alert` field naming the rule and an
  `alertText` field with the alert line alone. `alert` is a public field
  and `alertText` a metadata field in `gateway/session_fields.json`: the
  alert line holds only the rule and its threshold, never a session name,
  title or conversation text. A client without access to conversations
  gets no `body` (it is a conversation field, as for every notification)
  and no session title, but still gets `alert`, `alertText` and the
  project-name title.
- `watch`: an `alert` line ([cli-events.md](cli-events.md#alerts)) with no
  `session` object.

The alert lines: `No new activity for {n} min`, `Waiting for you for {n}
min`, `Cost over ${amount}`, `Turn ended with an error`.

## Settings

The rules are saved with the notification preferences
(`notifications.json`, key `alerts`): `stalled`, `stalledMinutes`,
`waiting`, `waitingMinutes`, `cost`, `costUsd`, `error`. A missing key
takes its default. Saving checks every threshold against its bounds, on
or off. Loading checks them too, one rule at a time: a value of the wrong
type or out of bounds turns that rule off with its default threshold and
is logged; the other rules and the other notification preferences are
kept.

## Cost reads

While the `cost` rule is on (app) or `--alert-cost` is given (`watch`), a
thread reads the costs every 60 seconds, the way the Cost tab does:

- Claude Code: lists `~/.claude/projects/*/*.jsonl` and reads the files
  whose modification time changed since the last read; the results are
  kept in `~/.claude/cost-cache.json`, which is written when a file
  changed (the app uses the Cost tab's file; `watch` the one `c9watch cost`
  uses, the same path). Subagent transcripts are not counted, as in the
  Cost tab.
- Codex: lists the rollouts under `~/.codex/sessions` and reads the
  changed ones, through the archive cache
  `~/.codex/c9watch-archive-cache.json`, which is written when a rollout
  changed. The read holds the Codex archive lock (shared with History, the
  Cost tab and opening a Codex conversation) while it checks the rollouts;
  those wait for it meanwhile. Shortening that is not cheap (the cache is
  refreshed in place), so it is a known cost.
- Pi: reads every Pi transcript in full (Pi has no cost cache).

A read that fails or panics is logged ("could not read costs, so the cost
rule is not being checked until a read succeeds"); the costs are then
unknown (no `cost` alert, and nothing re-arms) until the next read, a
minute later, succeeds. The thread lives on. A read that fails every time
therefore turns the `cost` rule off in effect, and the app does not show
this anywhere but the log (an open question for the owner). A read still
running when the rule is turned off is dropped when it finishes.
