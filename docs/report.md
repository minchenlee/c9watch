# `c9watch report`: status from a hook (opt-in)

c9watch works without setup: it reads the files each harness writes. Some
states are not in those files. A Codex approval of an escalated command is a
35-second guess, a Codex approval with no marker (for example `apply_patch`
outside the writable folders) does not show, and a Cursor approval does not
show at all ([accuracy-matrix.md](accuracy-matrix.md)).

A hook is a command the harness runs on its own events. If you add one that
runs `c9watch report`, c9watch learns those states from the harness itself.

- **You choose.** c9watch never edits a harness config. You add the lines
  below yourself and remove them the same way. Without them nothing changes.
- **Status only.** `report` prints nothing and, with `--from`, always exits 0,
  so the harness sees a hook that made no decision. It never approves or
  denies anything.
- **Nothing leaves the machine.** It writes one small file per session on
  this computer.
- **No conversation content.** From a hook event c9watch reads only the event
  name, the session id (and the rollout file name, for the id), the tool
  name and the agent id. Prompts, commands, tool input and output, messages
  and every other field are skipped by the parser and never stored.

## Codex

Codex hooks are documented at <https://learn.chatgpt.com/docs/hooks>
(read 2026-12-04). Add this to `~/.codex/hooks.json` (or merge the events
into the file you have), with the path of your `c9watch`:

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

What each event does:

| Event | Effect |
|---|---|
| `PermissionRequest` | the session waits for you (`NeedsAttention`, with the tool name) |
| `PostToolUse` | ends a wait for the same tool name |
| `PreModelRequest` | ends the waits of that agent (the model got its tool results: approved or denied) |
| `UserPromptSubmit`, `Stop`, `Interrupt` | end every wait |
| `SessionStart`, `SessionEnd` | start and end; whether the session is listed is still decided from its files and process |

Known limit: Codex has no event for "the user approved". After you approve a
long command, the wait ends when the command first returns (its
`PostToolUse`), at most Codex's 30-second yield later.

## Cursor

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

## Other harnesses

A harness c9watch has no adapter for can report with flags:

```bash
c9watch report --source my-agent --session "$SESSION_ID" --state working
c9watch report --source my-agent --session "$SESSION_ID" --state waiting --tool shell
c9watch report --source my-agent --session "$SESSION_ID" --state idle
c9watch report --source my-agent --session "$SESSION_ID" --state ended
```

- `--source`: 1–32 of `a-z`, `0-9`, `-`. `codex` and `cursor` apply to those
  adapters' sessions; `claude`, `claude-code`, `claudecode`, `pi`, `opencode`
  and `reported` are refused (Claude Code reports through `c9watch hooks`).
- `--session`: 1–128 of `A-Z`, `a-z`, `0-9`, `_`, `.`, `-`.
- `--tool` (only with `waiting`): a tool name, at most 64 of `A-Z`, `a-z`,
  `0-9`, `_`, `.`, `:`, `-`.
- `--project`: an absolute path; default the current folder.

A bad argument exits 1 with a JSON error on stderr and writes nothing.

`c9watch list` (also `status`, `watch`, `wait`) then shows the session with
`provider: "reported"`, `id: "<source>/<session>"`, `reportedSource`, the
status and `pendingToolName`. It is not shown with `--provider`, and the
desktop app does not show it yet. It disappears when it reports `ended`, or
6 hours after its last report.

## Where it is stored

One JSON file per session, `<source>.<session>.json`, in
`com.minchenlee.c9watch/reports/` under the data folder (macOS:
`~/Library/Application Support`, Linux: `$XDG_DATA_HOME` or
`~/.local/share`). The folder is created 0700 and files 0600; links are
refused; each write holds a file lock. A file holds the source, session id,
state, the times it changed, the open waits (tool name, agent id, time) and,
for another harness, the project path. Files untouched for 7 days are
deleted at the next report. Delete the folder at any time to forget every
report.

## How reports combine with the files c9watch reads

- A report changes a Codex or Cursor session only while c9watch lists it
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
- The desktop app applies Codex and Cursor reports too (a Codex approval
  shows and notifies at once); it does not list sessions of other sources.
