# `c9watch report`: status from a hook (opt-in)

c9watch works without setup: it reads the files each harness writes. Some
states are not in those files. A Codex approval of an escalated command is a
35-second guess, a Codex approval with no marker (for example `apply_patch`
outside the writable folders) does not show, and a Cursor approval does not
show at all ([accuracy-matrix.md](accuracy-matrix.md)).

A hook is a command the harness runs on its own events. If you add one that
runs `c9watch report`, c9watch learns those states from the harness itself.

- **You choose.** c9watch never edits a harness config on its own. You add
  the lines below yourself, or for Codex run `c9watch report --install codex`
  yourself; you remove them the same way. Without them nothing changes.
- **Status only.** `report` prints nothing and, with `--from`, always exits 0,
  so the harness sees a hook that made no decision. It never approves or
  denies anything.
- **Nothing leaves the machine.** It writes one small file per session on
  this computer.
- **No conversation content.** From a hook event c9watch reads only the event
  name, the session id (and the rollout file names, for the ids), the tool
  name and the agent id. Prompts, commands, tool input and output, messages
  and every other field are skipped by the parser and never stored.

## Codex

Codex hooks are documented at <https://learn.chatgpt.com/docs/hooks>
(read 2026-12-04).

### With the install command

```bash
c9watch report --install codex --dry-run   # print what would be added; write nothing
c9watch report --install codex             # add it
c9watch report --uninstall codex --dry-run # print what would be removed
c9watch report --uninstall codex           # remove it
```

It runs only when you type it: not from the app, not at startup and not from
a hook event. It edits `$CODEX_HOME/hooks.json` (default
`~/.codex/hooks.json`):

- It prints the file path and every group it adds or removes, as JSON.
- It adds one group per event, the eight events listed below, running
  `'<full path of this c9watch>' report --from codex`. Other entries, other
  events and other keys keep their values. The file is written back as
  indented JSON, so spacing and the order of keys can change; the backup
  keeps the original bytes.
- It copies the previous file to `hooks.c9watch-backup.json` next to it
  before writing (replacing the backup of an earlier change, so there is
  only ever one), and writes the new file in one step. The file keeps its
  permission bits.
- It must run as the binary named `c9watch` (`c9watch.exe`): it recognises
  its entries by that name, so a renamed copy refuses to install.
- Running it again writes nothing. If c9watch moved, its old entries are
  replaced.
- `--uninstall` removes only the entries it wrote (same command, same
  shape, in a group without a `matcher`), and groups or events left empty
  by that. An entry you wrote by hand is left alone, even if it runs
  `report --from codex`; the output counts such entries. If nothing else is
  left (`{}`) and there is no c9watch backup next to it, install created the
  file, and uninstall removes it.
- It refuses, and leaves the file untouched, when the file is not valid
  JSON (comments included), is not a JSON object, has a `hooks` value that
  is not an object or an event value that is not a list, holds a number it
  could not write back exactly (`1.10`, `1e3`, a 30-digit integer), is over
  1 MiB, is a symlink or has other hard links, or changed while c9watch read
  it. It does not create `~/.codex`.

**Codex runs new or changed hooks only after you review them: open Codex and
run `/hooks` once after installing.**

### By hand

Add this to `~/.codex/hooks.json` (or merge the events into the file you
have), with the path of your `c9watch`:

```json
{
  "hooks": {
    "SessionStart":      [{ "hooks": [{ "type": "command", "command": "c9watch report --from codex", "timeout": 5 }] }],
    "UserPromptSubmit":  [{ "hooks": [{ "type": "command", "command": "c9watch report --from codex", "timeout": 5 }] }],
    "PermissionRequest": [{ "hooks": [{ "type": "command", "command": "c9watch report --from codex", "timeout": 5 }] }],
    "PostToolUse":       [{ "hooks": [{ "type": "command", "command": "c9watch report --from codex", "timeout": 5 }] }],
    "PreModelRequest":   [{ "hooks": [{ "type": "command", "command": "c9watch report --from codex", "timeout": 5 }] }],
    "Stop":              [{ "hooks": [{ "type": "command", "command": "c9watch report --from codex", "timeout": 5 }] }],
    "Interrupt":         [{ "hooks": [{ "type": "command", "command": "c9watch report --from codex" }] }],
    "SessionEnd":        [{ "hooks": [{ "type": "command", "command": "c9watch report --from codex" }] }]
  }
}
```

Codex asks you to review new hooks once (`/hooks`). The hooks are not
`async` on purpose: Codex then runs them in order, so a late event cannot
reopen a wait. `report` takes a few milliseconds and waits at most 250 ms
for its file lock.

If `c9watch` is not on your `PATH`, use the full path, for example
`/Applications/c9watch.app/Contents/MacOS/c9watch report --from codex`.

To remove it, delete these entries from `~/.codex/hooks.json`.
(`--uninstall codex` removes only entries that `--install codex` wrote.)

What each event does:

| Event | Effect |
|---|---|
| `PermissionRequest` | the session waits for you (`NeedsAttention`, with the tool name) |
| `PostToolUse` | ends a wait of the same agent (none = the main thread) for the same tool name |
| `PreModelRequest` | ends the waits of the same agent (none = the main thread): the model got its tool results, approved or denied |
| `Stop` | ends the main thread's waits; a subagent's wait stays |
| `Interrupt` | ends every wait, the subagents' too (Codex sends only this when you deny from the main thread's prompt) |
| `SubagentStop` | ends that subagent's waits |
| `UserPromptSubmit` | ends every wait, the subagents' too |
| `SessionStart`, `SessionEnd` | start and end; each ends every wait, the subagents' too; whether the session is listed is still decided from its files and process |

These rules come from real events captured from Codex CLI 0.174.0
(`src-tauri/core/tests/fixtures/hook-events/captured-2026-12-04/`), which
the tests replay. Some were not captured and are marked so below.

**Subagents.** A subagent's events carry its `agent_id` and name the
subagent's own rollout, so `report` writes them to the subagent's thread
only, and the wait shows on the subagent's own row only. The parent's row
is not changed by it. The subagent's row is presented, notifies and is
counted exactly as when c9watch guesses an approval prompt without the
hook (after 35 s); the hook only makes that status exact and immediate.
Its `waiting` alert counts from when its wait began.

A subagent event with no `transcript_path` cannot be put on the
subagent's thread: `report` keys it to its `session_id`, the parent's
thread. Its wait then shows on the parent's row as the parent's own. It
ends at the subagent's next event keyed the same way, at the parent's
next prompt, interrupt, start or end, at that agent's turn end, or after
1 hour; a `SubagentStop` alone does not end it.

A subagent's wait ends when:

- that subagent's tool returns (`PostToolUse`, same tool) or it makes its
  next model request (`PreModelRequest`; captured);
- it stops (`SubagentStop`; not captured while a wait was open);
- its thread is no longer listed, or its own turn ends in its rollout
  after the wait began (not captured);
- the parent gets a prompt, is interrupted, starts again or ends (not
  captured: what Codex does to a waiting subagent then is unknown, so
  c9watch ends the wait rather than risk showing a prompt that is gone);
- 1 hour has passed since the wait began (a subagent that was denied and
  never continues sends nothing more). If the prompt is in fact still
  open, the row then shows what c9watch shows with no hook (never a
  hook-based `Working`), and a `waiting` alert over 60 minutes cannot fire
  for it.

A wait that begins at the same moment as the parent's prompt, or up to a
quarter of a second before it (the two events come from different hook
processes), is not ended by that prompt.

The parent's `Stop` does not end it: Codex can end the parent's turn while
a subagent still waits (captured).

Known limit: when you deny a subagent's request, Codex sends no event. The
wait ends at that subagent's next model request; in the capture that came
about 13-23 s after the denial, so the subagent's row showed
`NeedsAttention` that much longer.

**Background sessions.** Codex can start sessions by itself (for example to
update its memories), and a project or user hook fires for them too.
c9watch does not filter them: no field in the captured events marks them
reliably. They cause no false "waiting": a Codex report only changes the
status of a session c9watch already lists from its files, never adds one,
and such sessions run without approval prompts. `report` still writes a
small state file for them (no content), deleted after 7 days.

Known limit: Codex has no event for "the user approved". After you approve a
long command, the wait ends when the command first returns (its
`PostToolUse`), at most Codex's 30-second yield later.

## Cursor

Cursor is being replaced by Grok Build (owner decision, 2026-12-04), so
Cursor is no longer a target and has no install command. `report --from
cursor` stays because it is harmless: its tool and stop events never open a
wait. Grok Build support comes once real Grok Build hook events have been
captured.

Cursor's hook page (<https://cursor.com/docs/hooks>, which on 2026-12-04
redirects to <https://docs.grok.com/build/agents-window/hooks>) documents
**no event for "waiting for your approval"**. So the Cursor hook cannot
show a Cursor approval today; the accuracy matrix keeps that cell as a gap.
It does report turns and session ends. To try it, add to
`~/.cursor/hooks.json`:

```json
{
  "version": 1,
  "hooks": {
    "sessionStart":        [{ "command": "c9watch report --from cursor" }],
    "postToolUse":         [{ "command": "c9watch report --from cursor" }],
    "postToolUseFailure":  [{ "command": "c9watch report --from cursor" }],
    "afterShellExecution": [{ "command": "c9watch report --from cursor" }],
    "afterMCPExecution":   [{ "command": "c9watch report --from cursor" }],
    "afterFileEdit":       [{ "command": "c9watch report --from cursor" }],
    "afterAgentResponse":  [{ "command": "c9watch report --from cursor" }],
    "stop":                [{ "command": "c9watch report --from cursor" }],
    "sessionEnd":          [{ "command": "c9watch report --from cursor" }]
  }
}
```

Do not add it to `preToolUse`, `beforeShellExecution`, `beforeMCPExecution`
or `beforeReadFile`. Those are permission hooks: Cursor reads their output
as a decision and, per its docs, blocks on output that is not valid JSON.
`report` ignores those events anyway.

A Cursor forum thread (January 2026) reports that the Cursor CLI runs only
some of these hooks; this was not checked here.

## Grok Build (preview)

`report --from grok` reads Grok Build 1.x hook events. It was written from
the hook guide and hook code of the open-source CLI
(github.com/xai-org/grok-build, commit 2bdd1d6,
`crates/codegen/xai-grok-pager/docs/user-guide/10-hooks.md`), read
2026-12-04, and checked on 2026-12-18 against real hook events of that CLI
built from source (1.0.45, a stub model, ask mode:
`src-tauri/core/tests/fixtures/hook-events/captured-grok-build-1.0.45/`).
They match the hand-written payloads
(`src-tauri/core/tests/fixtures/hook-events/synthetic-grok-build/`), which
still cover subagents; auto mode was not captured. There is no install
command. Whether Grok Build 2.x runs these hooks is not known.

Per that guide, a `Notification` of type `permission_prompt` "fires only
when a permission UI is actually waiting", so the hook can show a Grok Build
approval at once, where the files alone give a 35-second guess (1.x) or
nothing (2.x).

Add a file such as `~/.grok/hooks/c9watch.json`:

```json
{
  "hooks": {
    "SessionStart":       [{ "hooks": [{ "type": "command", "command": "c9watch report --from grok || true" }] }],
    "UserPromptSubmit":   [{ "hooks": [{ "type": "command", "command": "c9watch report --from grok || true" }] }],
    "Notification":       [{ "hooks": [{ "type": "command", "command": "c9watch report --from grok || true" }] }],
    "PreToolUse":         [{ "hooks": [{ "type": "command", "command": "c9watch report --from grok || true" }] }],
    "PostToolUse":        [{ "hooks": [{ "type": "command", "command": "c9watch report --from grok || true" }] }],
    "PostToolUseFailure": [{ "hooks": [{ "type": "command", "command": "c9watch report --from grok || true" }] }],
    "PermissionDenied":   [{ "hooks": [{ "type": "command", "command": "c9watch report --from grok || true" }] }],
    "Stop":               [{ "hooks": [{ "type": "command", "command": "c9watch report --from grok || true" }] }],
    "StopFailure":        [{ "hooks": [{ "type": "command", "command": "c9watch report --from grok || true" }] }],
    "StopCancelled":      [{ "hooks": [{ "type": "command", "command": "c9watch report --from grok || true" }] }],
    "SubagentStart":      [{ "hooks": [{ "type": "command", "command": "c9watch report --from grok || true" }] }],
    "SubagentStop":       [{ "hooks": [{ "type": "command", "command": "c9watch report --from grok || true" }] }],
    "SessionEnd":         [{ "hooks": [{ "type": "command", "command": "c9watch report --from grok || true" }] }]
  }
}
```

> **Keep `|| true` on every line.** Grok Build reads exit code 2 from a
> hook as a decision: on `PreToolUse` it denies the tool, on
> `UserPromptSubmit` it blocks your prompt, on `Stop` and `SubagentStop` it
> blocks the stop (grok-build 2bdd1d6, `xai-grok-hooks`
> `runner/command.rs:788-798`). `report --from grok` never exits 2, but a
> c9watch without Grok Build support does: `--from grok` is a usage error
> there (exit 2). Without the guard, going back to such a version, or a
> second c9watch earlier on `PATH`, would deny every tool call and block
> every prompt until you remove the file. Grok Build runs a command that
> contains a space through `sh -c` (`runner/command.rs:169-170`), so
> `|| true` turns that exit 2, and a missing `c9watch` (127), into exit 0
> with nothing on stdout, which Grok Build takes as no decision. Checked
> with `sh -c` for both cases (stdout stays empty; the error goes to
> stderr). A test keeps the guard on every documented command.

`PreToolUse` is how c9watch knows which tool calls a prompt can be about
(below). Grok Build reads a `PreToolUse` hook's output as a decision, but
`report` prints nothing and exits 0, which Grok Build takes as no decision:
its own permission check runs as without the hook (grok-build 2bdd1d6,
`xai-grok-hooks` `runner/command.rs:780-787` and `dispatcher.rs:334-343`;
`tool_calls.rs:1347`). It costs one short run of `report` before each tool
call; Grok Build waits for it (at most 5 s by default, then goes on).
`report` does not look for `claude` on `PATH` first, as the other commands
do, so a slow or hung `claude` does not slow each hook run. Without
`PreToolUse`, prompts end as described at the end of this section.

Grok Build also runs the hooks in `~/.claude/settings.json` and
`~/.cursor/hooks.json` by default (`[compat.claude]` and `[compat.cursor]`
`hooks = true`; open-source grok-build 2bdd1d6, `xai-grok-hooks`
`discovery.rs:342-384`, `compat.rs:298`). So the Claude Code hook bridge
(`c9watch hooks`) and a Cursor `report --from cursor` line also receive
Grok Build events; see the decisions log (Grok Build, open for the owner).

What each event means: a `permission_prompt` notification opens a wait; a
tool result (`PostToolUse`, `PostToolUseFailure`, `PermissionDenied`) of
the call it is about, a turn end (`Stop`, `StopFailure`, the `idle_prompt`
notification), an interrupt or declined prompt (`StopCancelled`), a new
prompt or the session's end closes it. Not known until a capture: whether
the `permission_prompt` notification names the tool (the hook code sends
none, so the card shows no tool name).

Which result ends a wait. The notification names no tool call, so c9watch
uses the order of events. In the hook code (grok-build 2bdd1d6,
`xai-grok-shell` `acp_session_impl/tool_calls.rs`), a call's `PreToolUse`
hook is awaited before its permission check (lines 1633-1659, before
1824 and 1840-1847), and the call's id is on its `PreToolUse` (1310,
2789-2806), `PermissionDenied` (1451, 1934-1938), `PostToolUse` and
`PostToolUseFailure` (`hook_dispatch.rs:328`, 396). So a prompt is about a
call that had a `PreToolUse` and no result when the prompt opened. The wait
keeps those calls (a hash of each id, at most 16 pending) and ends when
every one of them has a result: until then any of them may be the one still
asking. A result for a call that started after the prompt opened ends
nothing. A turn end, new prompt or interrupt of the session ends its own
calls.

Subagents. In the hook code (grok-build 2bdd1d6), `SubagentStart` fires on
the parent session and its `subagentId` is the subagent's own session id;
a subagent's turn ends with exactly one of `SubagentStop`, `StopFailure`
and `StopCancelled`, fired in the subagent
(`acp_session_impl/turn_end_hooks.rs:1-3`, `stop_gate.rs:208-215`); every
other event
of a subagent carries the subagent's session id (and `subagentType`, except
`PermissionDenied`). A subagent's approval prompt arrives on the parent:
only the session that owns the permission manager sends
`permission_prompt`. So c9watch keeps, on the parent's record, the ids of
the subagents it started (from `SubagentStart`, at most 16), and their
pending calls count like the parent's own: a prompt that opens while
subagent calls are pending waits for those too. Any turn end of a
subagent (`SubagentStop`, `StopFailure`, or `StopCancelled`, which is also
sent when its prompt is declined) ends its pending calls and unlinks it.
So does the parent's own `StopCancelled` with the reason `user_interrupt`
(Stop or Esc): it cancels every subagent of the session that a workflow
does not own, background ones too (`xai-grok-tools`
`grok_build/task/coordinator.rs:1531-1562`), and a subagent reports no turn
end of its own for that (`turn_end_hooks.rs:294-295`). An unlinked
subagent is not forgotten: another hook can block its stop, it can be woken
again, or (a workflow's) survive the interrupt, and its next event links it
again. The parent's normal turn end does not unlink anything: a
background subagent keeps running, and a foreground one whose caller is
gone or whose time budget ran out is moved to the background
(`coordinator.rs:1631-1637`, 1670-1675). A subagent's own `SubagentStart`
links its subagent on the same parent. A wait that may still be a
subagent's prompt (one of its calls is a subagent's and has no result)
outlives the parent's own turn end, on the record and on the card. A
subagent's events never make a row of their own.

How long a wait can show. A subagent waiting on a prompt sends nothing, so
c9watch cannot tell it from one whose turn end it missed. When no subagent
of a session (linked or unlinked) has sent an event for 1 hour, c9watch
forgets them, and a wait that only their pending calls kept ends (on the
card at the next read, on the record at its next write). The bound: once
no subagent of the session has sent an event for 1 hour and no subagent
c9watch could not place (in any Grok Build session) has been seen for 1
hour, the session's next turn end, prompt or interrupt leaves no wait
open, whatever c9watch missed before. Tests replay a turn end, a new
prompt and a turn end of the session past that time, with no subagent
event in between, from every state the synthetic cases (after each line)
and the unit tests reach, and find no wait left. With no event of the
session at all, its record is dropped after 24 hours.

When c9watch cannot tell which call a prompt is about, the wait is
*unpaired*: no tool result ends it, only the session's own turn being over
(a turn end, a new prompt or an interrupt) while no subagent is running or
unknown, the last running subagent's stop after the turn is over, or the
session's start or end. That is the case:

- when more than 16 calls are pending (the list is full);
- when a prompt opens with no call pending although a `PreToolUse` has
  been seen for that session (the prompted call's was missed);
- when a tool result comes for a call c9watch did not see start, once a
  `PreToolUse` has been seen for that session;
- when a subagent's `PreToolUse` carries no call id;
- when an event could not be recorded: a record stayed busy past 1 s (the
  write, and the lookup of a subagent's parent, wait up to 1 s each; the
  hook's own limit is 5 s);
- when a subagent sends an event and c9watch has no record of its
  `SubagentStart` (for example, the hook was added while it ran).
- when the losses file (below) cannot be read; the event that finds it
  so rewrites it.

An event that could not be recorded, and a subagent with no known parent,
is noted in a small file next to the records (`grok-losses.state`: times
and session ids only, kept for at most 24 hours). Every Grok Build session
takes the note in: its waits turn unpaired, and a wait a tool result ended
after the lost event began shows again, on the card at the next read and on
the record at the session's next event. A prompt that could not be
recorded opens an unpaired wait at its time.

Known errors that show a prompt too long:

- With several calls pending when a prompt opens (parallel subagents, or a
  background subagent while the parent asks), the prompt shows until all of
  them have a result, even after it was answered.
- A foreground subagent's prompt, once answered, shows until the subagent
  is done: the parent's `spawn_subagent` call was pending when the prompt
  opened and may itself be the one asking. `SubagentStart` names no call,
  and subagents also start from workflows
  (`agent/subagent/handle_request.rs:1046`), so it does not prove the spawn
  call passed its check.
- A pending call that never gets a result keeps its prompt showing until
  the session's turn ends or, for a subagent's call, until the subagent's
  turn ends, the parent is interrupted, or the bound above applies.
  For example a call another `PreToolUse` hook blocks: the hook code sends
  no result event for it (`acp_session/hooks.rs:189-206`).
- An unpaired wait shows until the turn is over, even after it was
  answered. One noted loss makes every Grok Build session's waits unpaired
  (a lost event does not say whose it was), until each session's turn is
  over.
- `SubagentStart` is not awaited before the subagent runs, so a subagent's
  first `PreToolUse` can come before it: c9watch then knows no parent for
  it and treats it as above (unsure, linked at its `SubagentStart`).
- A subagent with no known parent keeps every Grok Build session's turn
  end from settling its unpaired waits until that subagent stops, starts
  again under a known parent, or an hour passes.
- A losses file that cannot be read counts as a subagent with no known
  parent until the next Grok Build event rewrites it.
- A new session's record takes in the losses of the last 24 hours, so it
  can start unsure until its first turn is over: a loss from before its
  first event may be one of its own events (two parallel `PreToolUse` of a
  new session racing for its new file), and only the file records it.

Known errors that can still hide a prompt (not covered):

- An event that leaves no trace: the hook is killed (its 5 s limit) before
  it notes anything, or the losses file itself cannot be written (a full
  disk, a busy file past 1 s). c9watch cannot tell that anything was
  missed, and a tool result can end the wait of a call it never saw.
- A `permission_prompt` notification that is lost without a trace shows no
  wait at all; Grok Build 1.x then falls back to the 35-second file guess.
- Without `PreToolUse` in the config, a prompt carries no calls and ends
  at the session's own next tool result (as before), never at a
  subagent's result. That result may be another call's, so the prompt can
  hide while still waiting. A subagent's prompt that is answered then shows
  until the parent's spawn call returns.
- More than 32 losses noted before a session takes them in: only the
  newest 32 are kept, so a wait a tool result ended after a dropped loss
  but before the oldest kept one is not shown again.
- A subagent's prompt left unanswered for more than 1 hour after the last
  event of the session's subagents is no longer shown (the bound above).
- A workflow's subagent survives the parent's interrupt; if a prompt of
  it stays open across the interrupt (not checked), it is not shown again
  until the subagent's next event.

## Qwen Code (preview)

c9watch has no Qwen Code reader: its transcript cannot tell a tool waiting
for approval from one running (checked with Qwen Code 0.30.6). Its hooks
can, so `report --from qwen` lists Qwen Code sessions from hook events
alone, as rows of their own (`provider: "reported"`, `reportedSource:
"qwen"`, like [other harnesses](#other-harnesses)), with the project from
the event's `cwd`. There is no install command.

Checked against real hook payloads of Qwen Code 0.30.6 (2026-12-18, a stub
model; `src-tauri/core/tests/fixtures/qwen-hooks-real/0.30.6/`):

- `PermissionRequest` fires only when Qwen Code shows an approval prompt
  (never in yolo mode, never for a tool a rule allows): the row shows
  NeedsAttention at once, with the tool name.
- `PostToolUse` (or `PostToolUseFailure`, `PermissionDenied`) ends the
  wait; `Stop` or `StopFailure` ends the turn; `SessionEnd` removes the row.
- A declined prompt ends the turn with no `Stop`, only a `PostToolBatch`
  whose call is `cancelled`: that ends the turn too.
- `Notification` is ignored: its `permission_prompt` repeats
  `PermissionRequest`, and its `idle_prompt` also fires right after every
  `PreToolUse`, while the tool still runs.

Known gaps: a turn interrupted with Esc while the model answers sends no
event c9watch reads, so the row shows Working until the next prompt or
for an hour; a session that is killed stays listed for an hour (no process
is checked); subagent events are not read.

Add this to `~/.qwen/settings.json` (merge it into the `hooks` you have):

```json
{
  "hooks": {
    "SessionStart":       [{ "matcher": "", "hooks": [{ "type": "command", "command": "c9watch report --from qwen || true" }] }],
    "UserPromptSubmit":   [{ "matcher": "", "hooks": [{ "type": "command", "command": "c9watch report --from qwen || true" }] }],
    "PreToolUse":         [{ "matcher": "", "hooks": [{ "type": "command", "command": "c9watch report --from qwen || true" }] }],
    "PermissionRequest":  [{ "matcher": "", "hooks": [{ "type": "command", "command": "c9watch report --from qwen || true" }] }],
    "PostToolUse":        [{ "matcher": "", "hooks": [{ "type": "command", "command": "c9watch report --from qwen || true" }] }],
    "PostToolUseFailure": [{ "matcher": "", "hooks": [{ "type": "command", "command": "c9watch report --from qwen || true" }] }],
    "PostToolBatch":      [{ "matcher": "", "hooks": [{ "type": "command", "command": "c9watch report --from qwen || true" }] }],
    "Stop":               [{ "matcher": "", "hooks": [{ "type": "command", "command": "c9watch report --from qwen || true" }] }],
    "StopFailure":        [{ "matcher": "", "hooks": [{ "type": "command", "command": "c9watch report --from qwen || true" }] }],
    "SessionEnd":         [{ "matcher": "", "hooks": [{ "type": "command", "command": "c9watch report --from qwen || true" }] }]
  }
}
```

## Other harnesses

A harness c9watch has no adapter for can report with flags:

```bash
c9watch report --source my-agent --session "$SESSION_ID" --state working
c9watch report --source my-agent --session "$SESSION_ID" --state waiting --tool shell
c9watch report --source my-agent --session "$SESSION_ID" --state idle
c9watch report --source my-agent --session "$SESSION_ID" --state ended
```

- `--source`: 1–32 of `a-z`, `0-9`, `-`. `codex`, `cursor` and `grok` apply
  to those adapters' sessions (`qwen` is what `--from qwen` writes); `claude`, `claude-code`, `claudecode`, `pi`, `opencode`
  and `reported` are refused (Claude Code reports through `c9watch hooks`).
- `--session`: 1–128 of `A-Z`, `a-z`, `0-9`, `_`, `.`, `-`.
- `--tool` (only with `waiting`): a tool name, at most 64 of `A-Z`, `a-z`,
  `0-9`, `_`, `.`, `:`, `-`.
- `--project`: an absolute path; default the current folder.

A bad argument (or `--tool` without `waiting`) is a usage error: exit 2,
the argument parser's text on stderr, nothing written. A state that cannot
be written exits 1 with a JSON error on stderr.

`c9watch list` (also `status`, `watch`, `wait`, `tree`) then shows the session with
`provider: "reported"`, `id: "<source>/<session>"`, `reportedSource`, the
status, `pendingToolName` and `waitingFor`. It is not shown with
`--provider`. It disappears when it reports `ended`, or 1 hour after its last
report.

The desktop app lists it in the Monitor as an ordinary card with the usual
status words. The badge shows the source name as given (where a provider
name normally is); the card title is `<source>/<session>`. It has no Open,
Stop or Rename. Opening the card shows only what c9watch keeps (project,
status, waiting tool, last report, id); there is no conversation. Its
notifications follow the same rules as every card's. It appears under "All
providers" only: the provider filter has no entry for it. A remote web
client sees it like the desktop: `reportedSource` is classed `metadata` in
`gateway/session_fields.json`, like `pendingToolName` and `projectPath`.

## Where it is stored

One JSON file per session, `<source>.<session in lower case>.<8 hex of a
hash of the exact session id>.json` (two ids that differ only in case get
two files, also on a file system that ignores case), in
`com.minchenlee.c9watch/reports/` under the data folder (macOS:
`~/Library/Application Support`, Linux: `$XDG_DATA_HOME` or
`~/.local/share`). The folder is created 0700 and files 0600; links are
refused; each write holds a file lock. A file holds the source, session id,
state, the times it changed, the open waits (tool name, agent id, time) and,
for another harness, the project path. Files untouched for 7 days are
deleted at the next report or read. A report dated more than 5 minutes
after now (a clock that moved) is not used, and its file is deleted at the
next read; one up to 5 minutes ahead counts as just now. Delete the folder
at any time to forget every report.

Limits: a state file is at most 16 KiB with at most 32 open waits. Each
read scans the whole folder and uses at most 512 records: sessions with an
open wait first, then the most recently reported. A hook payload is parsed
up to 64 MiB (Codex `PostToolUse` carries the tool output); a larger one is
read to the end, discarded and ignored.

## How reports combine with the files c9watch reads

- A report changes a Codex, Cursor or Grok Build session only while c9watch lists it
  from its files and process, and only for 24 hours after the last report.
  So a killed session still disappears, even with a wait left open.
- An open wait shows `NeedsAttention` at once. It ends early if the
  session's file says the turn ended more than 2 s after the wait began.
- With the Codex hook, the 35-second guess for an escalated command gives
  way once the hook saw the session move on after that command (a tool
  result, a new model request, a prompt or a turn end). Without any hook
  event after the command, the guess still applies.
- Codex's own `request_user_input` and `request_permissions` keep showing
  as before.
- The desktop app applies Codex, Cursor and Grok Build reports too (a Codex approval
  shows and notifies at once), and lists sessions of other sources (above).
