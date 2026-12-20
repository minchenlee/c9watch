# Status accuracy matrix

What the dashboard shows for each agent source in each situation. ✅ means a
test proves it today. ❌ means a known gap: the cell's test exists but is
`#[ignore]`d until the gap is fixed.

The table is generated from `MATRIX` in
`src-tauri/core/src/session/accuracy_matrix.rs`; the test `docs_table_matches_matrix`
fails when this page and the tests disagree. Each cell is one test named
`<source>_<scenario>` in that module (for example `claude_cli_pid_reuse`).
Run them with:

```sh
cd src-tauri
cargo test accuracy_matrix              # passing cells
cargo test accuracy_matrix -- --ignored # gap cells (expected to fail)
```

Scenarios:

- **working**: the agent is mid-turn.
- **waiting**: the agent waits on the user (a permission prompt, or `claude agents --json` reporting `waiting`).
- **idle**: the turn ended; the agent waits for the next prompt.
- **killed**: the process is gone (hard kill), its files remain.
- **pid reuse**: the process is gone and a newer process holds its pid. For Pi, a new `pi` in the same directory started after the old transcript's last write.
- **subagent**: a subagent of a working root session; the cell is the subagent's own row. A Claude Code subagent shows in its parent's subagent panel, so "hidden" is correct there.

Status names: `Working`, `NeedsAttention` (needs you), `WaitingForInput` (idle), `hidden` (no row).

Marks: ✅ proven by a test; ⚠️ proven by a test, but the detection is a heuristic with known errors; "(note)" proven by a test, with a limit listed under Notes; ❌ gap (ignored test); ➖ the situation does not exist for that source (no test).

The `(hook)` rows are the same situations with the opt-in hook the user adds
to the harness, running `c9watch report` (see [report.md](report.md)). The
rows without `(hook)` are what c9watch shows with no setup, and they stay as
they are. Every Codex (hook) cell rests on real hook events captured from
Codex CLI 0.174.0 on macOS
(`src-tauri/core/tests/fixtures/hook-events/captured-2026-12-04/`, ids
replaced by the fixture's): working and idle on `tools-without-approval`,
waiting, killed and pid reuse on `approval-approved` up to its
`PermissionRequest`, subagent on `subagent-denied-then-approved` up to the
subagent's first tool call. The Cursor (hook) cells use payloads written
from Cursor's documentation, never captured; see
[hook-capture-guide.md](hook-capture-guide.md). Codex (hook) × waiting shows
at once (the escalated call in the test is 1 s old, far inside the 35 s
guess). Known limits: Codex has no hook event for "the user approved"; the
wait ends at the tool's `PostToolUse` or that agent's next model request, so
after an approval a long command can show NeedsAttention until it first
returns (at most Codex's 30 s yield). A denial inside a subagent sends no
event: the wait ends at that subagent's next model request (about 13-23 s
later in the capture).

Cursor (hook) is no longer a target: Cursor is being replaced by Grok Build
(owner decision, 2026-12-04). The row stays because `report --from cursor`
still exists and is tested never to invent a wait; its waiting cell stays a
gap. The Grok Build 1.x (hook) cells feed real hook events captured from
Grok Build 1.0.45, built from its open-source code and run against a stub
model (`src-tauri/core/tests/fixtures/hook-events/captured-grok-build-1.0.45/`),
on the synthetic 1.x session records of the row above; its waiting cell is
the hook's doing (the permission check is a second old, far inside the 35 s
guess). Grok Build 2.x is closed source; its hook events are not captured
yet, so it has no hook row.

Codex and Cursor killed / pid reuse: an Agent CLI session ends when no agent process holds its transcript open and it was not written in the last 10 s (`session/agent_liveness.rs`). The cells inject the open-file evidence.

Antigravity CLI (preview): `agy` is closed source. Its cells run on conversation stores made by the tests in the layout a real Antigravity CLI 1.6.1 wrote on a Mac on 2026-12-19 (the `steps` table and its protobuf fields, recorded for a running command, an approval prompt, a question, a declined command, an idle conversation, a killed `agy` and a clean exit), so the row is labelled "synthetic stores": the real stores hold the user's home path and system prompt and are not committed. A step in status 9 is a prompt; a conversation is listed only while an `agy` process holds its `presence/<id>.lock` open, which is what the killed and pid-reuse cells read.

GitHub Copilot CLI (preview): its cells run on records made by hand from the session event schema of `@github/copilot` 1.0.121, so the row is labelled "synthetic records". A ✅ there means c9watch reads that schema as intended. Since 2026-12-18 the reader is also tested on real 1.0.128 logs written by the real CLI against a stub model (`src-tauri/core/tests/fixtures/copilot-real/1.0.128`): they set the waiting rule (a request is written only for a real prompt) and the in-use lock the killed and pid-reuse cells read. The `list` golden comes from `src-tauri/core/tests/fixtures/copilot-synthetic.json`, which is labelled synthetic too.

Grok Build CLI (preview): no real Grok Build record has been read yet. The 1.x cells run on records made by hand from the open-source CLI (github.com/xai-org/grok-build, commit 2bdd1d6), and the 2.x cells on session stores made by hand from the agent host bundled in Grok Build 2.0.9; both rows are labelled "synthetic records", and a ✅ there means c9watch reads those sources as intended, not that Grok Build writes what they say. The process tables are injected. The `list` golden (`list-grokBuild.json`) comes from `src-tauri/core/tests/fixtures/grok-build-synthetic.json`, which is labelled synthetic too.

<!-- accuracy-matrix:start -->
| Source | working | waiting | idle | killed | pid reuse | subagent |
|---|---|---|---|---|---|---|
| Claude Code (CLI backend) | ✅ Working | ✅ NeedsAttention | ✅ WaitingForInput | ✅ hidden | ✅ hidden | ✅ hidden |
| Claude Code (legacy backend) | ✅ Working | ✅ NeedsAttention | ✅ WaitingForInput | ✅ hidden | ✅ hidden | ✅ hidden |
| Codex | ✅ Working | ⚠️ NeedsAttention (heuristic) | ✅ WaitingForInput | ✅ hidden | ✅ hidden | ✅ Working |
| Codex (hook) | ✅ Working | ✅ NeedsAttention | ✅ WaitingForInput | ✅ hidden | ✅ hidden | ✅ Working |
| Cursor | ✅ Working | ❌ gap (want NeedsAttention) | ✅ WaitingForInput | ✅ hidden | ✅ hidden | ✅ Working |
| Cursor (hook) | ✅ Working | ❌ gap (want NeedsAttention) | ✅ WaitingForInput | ✅ hidden | ✅ hidden | ✅ Working |
| Pi | ✅ Working | ➖ n/a | ✅ WaitingForInput | ✅ hidden | ✅ hidden | ➖ n/a |
| OpenCode | ✅ Working (note) | ✅ NeedsAttention (note) | ✅ WaitingForInput | ✅ hidden | ⚠️ hidden (heuristic) | ✅ Working |
| GitHub Copilot CLI (synthetic records) | ✅ Working (note) | ✅ NeedsAttention (note) | ✅ WaitingForInput | ✅ hidden (note) | ✅ hidden (note) | ➖ n/a |
| Grok Build 1.x (synthetic records) | ✅ Working | ⚠️ NeedsAttention (heuristic) | ✅ WaitingForInput | ✅ hidden | ✅ hidden | ❌ gap (want Working) |
| Grok Build 1.x (hook) | ✅ Working | ✅ NeedsAttention | ✅ WaitingForInput | ✅ hidden | ✅ hidden | ❌ gap (want Working) |
| Grok Build 2.x (synthetic records) | ✅ Working (note) | ❌ gap (want NeedsAttention) | ✅ WaitingForInput | ✅ hidden | ✅ hidden | ❌ gap (want Working) |
| Antigravity CLI (synthetic stores) | ✅ Working | ✅ NeedsAttention | ✅ WaitingForInput | ✅ hidden | ✅ hidden | ❌ gap (want Working) |

Gaps (each is an `#[ignore = "route1-B: …"]` test):

- Cursor × waiting: no approval signal is known in the Cursor transcript (records are role messages and `turn_ended`); not yet checked whether a pending `tool_use` is written before the prompt
- Cursor (hook) × waiting: no documented Cursor hook event marks a wait for approval (cursor.com/docs/hooks, read 2026-12-04). `beforeShellExecution` and `beforeMCPExecution` run before every command, approved or not, and are permission hooks that `report` must not be
- Grok Build 1.x (synthetic records) × subagent: a Grok Build subagent runs as its own session that names its parent (1.x: `summary.json` `parent_session_id`; 2.x: a child session of the agent host), and c9watch does not link it from the files: a 1.x subagent session is not listed, and a 2.x one probably lists as a separate top-level row (its `meta.json` has no parent field; not checked)
- Grok Build 1.x (hook) × subagent: a Grok Build subagent runs as its own session that names its parent (1.x: `summary.json` `parent_session_id`; 2.x: a child session of the agent host), and c9watch does not link it from the files: a 1.x subagent session is not listed, and a 2.x one probably lists as a separate top-level row (its `meta.json` has no parent field; not checked)
- Grok Build 2.x (synthetic records) × waiting: Grok Build 2.x keeps no wait for approval on disk: the 2.0.9 agent host's stores hold the turn record (`running`) and nothing that says a prompt is open, so the session shows Working
- Grok Build 2.x (synthetic records) × subagent: a Grok Build subagent runs as its own session that names its parent (1.x: `summary.json` `parent_session_id`; 2.x: a child session of the agent host), and c9watch does not link it from the files: a 1.x subagent session is not listed, and a 2.x one probably lists as a separate top-level row (its `meta.json` has no parent field; not checked)
- Antigravity CLI (synthetic stores) × subagent: no Antigravity CLI subagent (`invoke_subagent`) has been recorded yet, so where its steps are kept is not known and c9watch does not list it

Heuristic cells (the test passes; known errors):

- Codex × waiting: when the thread runs in Codex's managed app-server daemon (a plain `codex` TUI), c9watch asks the daemon (`thread/read` status `waitingOnApproval` / `waitingOnUserInput` over `$CODEX_HOME/app-server-control/app-server-control.sock`; checked against a real Codex CLI 0.179.0 run) and shows the prompt at once, with neither error below. Otherwise (a TUI with `-c`, `--profile`, `--no-daemon`, `codex exec`, IDE or desktop app) an escalated tool call with no later record for 35 s (`CODEX_ESCALATION_APPROVAL_DELAY_MS`) counts as waiting for approval. Known errors of that guess: (a) after the user approves, approval delay + the command's 30 s yield can pass 35 s and show NeedsAttention for a short time; (b) approvals without a marker (`apply_patch` outside the writable roots, untrusted-mode prompts) stay Working. `request_user_input` is exact. See docs/research/codex-approval-signal-2026-10.md
- OpenCode × pid reuse: OpenCode writes no pid. A turn in flight (the `time_suspended` claim) counts only while an `opencode` process runs that started before the session's last write (10 s grace). Known errors: (a) an OpenCode that dies mid-turn while another keeps running (the shared `opencode serve` the TUI starts, or a TUI that outlives its server) leaves its claim: Working until nothing was written to the session or its child sessions for 10 minutes, then uncertain; (b) a turn that a new OpenCode resumes at start is hidden until its first write
- Grok Build 1.x (synthetic records) × waiting: Grok Build 1.x writes `permission_requested` for every permission check, before it decides whether to ask (open-source grok-build 2bdd1d6, `acp_session_impl/tool_calls.rs:1824`). In `auto` mode a model call decides first, with a 30 s default timeout (`util/config/resolve/auto_mode.rs`), and the record does not say whether the session runs in `auto` or `ask` mode. So a check still open after 35 s (`GRACE_MS`, as the Codex guess) with no `permission_resolved`, outside yolo mode, counts as a prompt. Known errors: (a) a prompt shows only 35 s after it opened, and one answered sooner is never shown; (b) a classifier timeout raised in the config (up to 120 s) or a slow hook can show NeedsAttention for a check that was never shown. Real 1.0.45 logs (built from that source) match: a check allowed without asking is resolved within milliseconds, and the mode the user picks is saved only in the shared `~/.grok/config.toml`, not per session

Notes (the test passes; a limit to know):

- OpenCode × working: OpenCode writes nothing while a tool runs or a permission request waits. A turn in flight with no write to the session or its child sessions for 10 minutes (`STALE_CLAIM_MS`) shows as uncertain, not Working: a tool run or a permission wait longer than that shows uncertain until OpenCode writes again (the shell tool's own timeout is 2 minutes by default)
- OpenCode × waiting: OpenCode keeps a pending permission request or question in memory only; the database shows the turn as in flight. c9watch asks OpenCode's local background service, found from its registration file `service.json` under `$XDG_STATE_HOME/opencode` (`GET /api/permission/request` and `GET /api/form` per directory with a turn in flight; checked against a real OpenCode 2.6.4 run, `tests/fixtures/opencode-service/2.6.4`). A TUI started with `--standalone` or `--server` runs a server that writes no registration file, so its prompts still show Working
- GitHub Copilot CLI (synthetic records) × working: a turn in flight with no write to `events.jsonl` for 10 minutes (`STALE_SECS`) shows as uncertain, not Working, unless the session's `inuse.<pid>.lock` names a running process (a session folder with no lock, from an older release, cannot tell a long tool run from a Copilot CLI that is gone). An ended turn (Idle) stays certain. Hence no `stalled` alert for Copilot (docs/alerts.md, note 9)
- GitHub Copilot CLI (synthetic records) × waiting: a `permission.requested` with no `permission.completed` is a prompt at once from Copilot CLI 1.0.128 on: a real 1.0.128 log writes no request for a command that a permission rule or `--allow-all-tools` approves. For an older or unknown `copilotVersion` it counts only after 35 s (`PERMISSION_GRACE_MS`), since the 1.0.121 schema does not say whether such requests are written. One with `resolvedByHook` never counts, and `abort`, `session.error`, a main-agent `assistant.turn_end` or a new `user.message` ends it. A pending `ask_user` tool is a question and counts at once. A wait with no write for 10 minutes shows as uncertain unless the session's lock shows its process runs
- GitHub Copilot CLI (synthetic records) × killed: a Copilot CLI that has the session open writes `inuse.<pid>.lock` in its session folder and removes it on a normal exit (real 1.0.128 runs); a lock whose process is gone, or whose pid now belongs to a process that started after the lock was written, hides the session; so does a 1.0.128 or later log with no lock beside it, once it is 5 s old (the next Copilot CLI to start removes a killed one's locks). An older release with no lock keeps the old rule: listed until its log is 30 min (idle) or 4 h (working or waiting) old, or until `session.shutdown`
- GitHub Copilot CLI (synthetic records) × pid reuse: a Copilot CLI that has the session open writes `inuse.<pid>.lock` in its session folder and removes it on a normal exit (real 1.0.128 runs); a lock whose process is gone, or whose pid now belongs to a process that started after the lock was written, hides the session; so does a 1.0.128 or later log with no lock beside it, once it is 5 s old (the next Copilot CLI to start removes a killed one's locks). An older release with no lock keeps the old rule: listed until its log is 30 min (idle) or 4 h (working or waiting) old, or until `session.shutdown`
- Grok Build 2.x (synthetic records) × working: a running Grok Build 2.x turn counts only while a process named by the session's `sessionHost` key runs and started no later than the session's last write (5 s margin; the name is not required, as the daemon is a bundled `node`). With no write for 10 minutes (`STALE_RUN_MS`) it shows as uncertain, not Working: a tool run or a prompt longer than that shows uncertain until Grok Build writes again (how often the agent host writes during a long tool run is not known). Hence no `stalled` alert for Grok Build, and a 2.x `waiting` alert of 10 minutes or more never fires (docs/alerts.md, note 12)

Not applicable (no test):

- Pi × waiting: Pi 0.87.1 has no approval step: tools run with the process's OS permissions (pi-coding-agent docs/security.md:33, docs/how-pi-works.md:49), and the transcript has only user, assistant and toolResult messages (pi.rs:8-10). Only an extension can ask the user (docs/extensions.md:7); c9watch does not model extensions
- Pi × subagent: Pi 0.87.1 has no built-in subagents (none in its docs); every Pi session is a root (pi.rs:317)
- GitHub Copilot CLI (synthetic records) × subagent: a Copilot CLI subagent has no session of its own: its events go into the parent's `events.jsonl` with an `agentId` (session event schema of @github/copilot 1.0.121), and they do not move the parent's status (copilot.rs)
<!-- accuracy-matrix:end -->

## Sessions Claude Code hides

An app that a Claude Code process launched (with `open` or `osascript`)
inherits `CLAUDE_CODE_CHILD_SESSION=1`. Every `claude` you start in that app
treats itself as a child session: it shows "Transcript saving is off —
inherited CLAUDE_CODE_CHILD_SESSION marker", writes only
`~/.claude/sessions/<pid>.<hash>.key`, and writes no `<pid>.json` and no
transcript. `claude agents --json` does not list it.

c9watch has nothing to read for these sessions, so it cannot show them as
cards. It counts them instead: a live Claude Code process with a `.key` file,
no `.json` file, and the marker in its environment. The Monitor tab shows one
line ("N Claude Code sessions are hidden by Claude Code itself …"; click it
for each pid and folder), and `c9watch list` reports them in
`diagnostics.hiddenClaudeSessions`. The line is not shown when there are none.

Fix: quit the app and open it again from the Dock or Finder, so it does not
inherit the marker. For one shell, `env -u CLAUDE_CODE_CHILD_SESSION -u CLAUDECODE claude`
also works.

A `.key` file without a `.json` file and without the marker is not counted;
the cause is not known.
