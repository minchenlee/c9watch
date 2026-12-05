# Harness record corpus

Real records written by the coding agents that c9watch reads, with all private content removed.
One sample for each provider. Each provider folder has a `manifest.json` that says what the sample is.

| Provider | Sample | Harness version | Scenario | Test |
|---|---|---|---|---|
| Claude Code | `claude-code/home/.claude/projects/...` | 2.1.329 | idle | status replay |
| Codex | `codex/home/.codex/sessions/...` | 0.171.0 | idle | status replay |
| Pi | `pi/home/.pi/agent/sessions/...` | 1.3.0 (inferred from the install time) | idle | status replay |
| Cursor | `cursor/home/.cursor/projects/...` | not recorded | idle | status replay |
| OpenCode | `opencode/opencode.sql` | 2.0.15 | idle | status replay (database reader, M8) |
| GitHub Copilot CLI | none yet (see "Capturing a Copilot CLI record" below) | — | — | none: `list-copilot.json` comes from a synthetic fixture outside this folder |
| Grok Build CLI | none yet (see "Capturing a Grok Build record" below) | — | — | none: `list-grokBuild.json` comes from a synthetic fixture outside this folder |

## Layout

For the four file-based providers, `<provider>/home` mirrors the layout under the user's home
directory. A test can point `HOME` at it, or copy the file into a temp dir.
The session ids are unique across providers, so the four `home` trees can be merged into one.

OpenCode keeps its data in SQLite. The sample is SQL text, not a database file.

## Replay tests

`src/session/corpus_replay.rs` (`cargo test -p c9watch-core --lib corpus_replay`) has one test
for each sample. The expectations are read from `manifest.json` when the test runs; a missing
or empty manifest, or a missing field, fails the test.

For Claude Code, Codex, Cursor and Pi the test:

1. copies `<provider>/home` into a temp dir and checks the copy of the record is byte-identical;
2. sets the copy's modification time to one minute ago (every detector drops a transcript that
   was not written recently). The timestamps inside the record are not changed;
3. injects a live agent process through the seams `src/session/accuracy_matrix.rs` uses: a
   process row and a `~/.claude/sessions/<pid>.json` row for Claude Code, open-file evidence for
   Codex and Cursor (plus an empty chat store folder for Cursor), a process probe for Pi;
4. runs the provider's real detector and `enrich_detected_sessions`, the code behind
   `c9watch list`, and compares the row with `sessionId`, `expectedStatus` and `cwd`;
5. runs it again without the live process and expects no row;
6. reads the conversation with the function behind `c9watch view` and compares the number of
   messages with `conversationMessages` and the number of tool calls with the sum of `toolCalls`.

It also checks `lines`, and that `harnessVersion` is the version written in the record (or,
when the record has none, that `harnessVersionSource` says how it was inferred).

Claude Code has a second test for the CLI backend (`claude agents --json`). There the status
word comes from the injected CLI row, so it only shows that the record is matched and listed.

The OpenCode test (roadmap M8) loads `opencode.sql` into a database at
`<temp home>/.local/share/opencode/opencode.db`, checks the row counts and the version column
against the manifest, and runs the real database reader (no server configured): with an injected
`opencode` process it compares the row with `sessionId`, `expectedStatus` and `cwd`, without one
it expects no row, and it reads the conversation with the function behind `c9watch view`. The
records are SQL rows, not a file with an mtime, so the clock is injected instead: the reader runs
one minute after the session's last write, read from the rows. A second test,
`opencode_record_is_the_same_session_in_list_and_the_monitor`, checks that the commands'
detection and the app's poll list the same session with the same status.

## Activity tests

The activity timeline (`c9watch activity <key>`, `src/session/activity.rs`) is replayed on the
Claude Code and Codex samples. The other providers have no activity extractor.

- `session::adapters::claude_code::activity::tests::corpus_record_gives_the_expected_timeline`
  and `session::adapters::codex::activity::tests::corpus_record_gives_the_expected_timeline`
  run the extractor
  on a copy of `<provider>/home` and compare the result with the `activity` block of the
  sample in `manifest.json`. That block was counted in the record with jq, not taken from
  c9watch output. Asserted: start and end time, number of prompts (and for Codex their
  timestamps), the commands (Claude Code: the command texts in order; Codex: one event per
  `CommandExecution` execution record, at `commandExecutionTimestamps`, with no text because the
  sanitized items keep only `type`, see `commandSource`), the file edits and changed files,
  the turn end (time and duration; not aborted), and the token totals, the model and, where the
  model has a price, the cost (Claude Code `usage.perMessageId`, cache writes included; Codex
  `tokens`, `modelHasPrice`).
- `src-tauri/tests/cli_golden.rs` runs the CLI-only binary on the same homes, with and without
  `--compact`, and compares the output with `tests/fixtures/cli-golden/activity-*.json`. It
  checks that `--compact` output has no command text and no descriptions, and that the home
  directory is byte-identical afterwards (no `~/.codex/c9watch-archive-cache.json`).
  `cli::activity::tests::activity_writes_nothing` does the same for every kind of session
  reference, with both homes merged.

Each sample is one turn with no subagent, no question and no closed wait, so the replay asserts
zero subagents, zero waits and one turn end. Subagents, questions, closed waits, second turns,
interrupted turns and execution records next to script call sites are covered only by
synthetic inline tests in `src/session/activity.rs`, `src/session/adapters/claude_code/activity.rs`
and `src/session/adapters/codex/activity.rs` (most are named `synthetic_*`), whose records are
made up and say so. No
made-up record is added to this corpus.

## `list` goldens

The Claude Code, Codex, Cursor and Pi replay tests also print the replayed row the way
`c9watch list` does (`cli::list_output`, full form) and compare it with
`tests/fixtures/cli-golden/list-<provider>.json` (roadmap M4). Replaced before the comparison:
`modified` (the copy's mtime; for OpenCode, the last write in the rows) and, for Cursor, the
project path and name, which depend on the machine (see Limits). The CLI build runs them
(`--features cli`). OpenCode's golden is `list-opencode.json` (M8).

`src-tauri/tests/cli_golden.rs` merges the four `home` trees into one, sets every file's mtime to
2026-01-01T00:00:00Z, and runs `history`, `search`, `view`, `cost` and `stop` on it; their goldens
are `history*.json`, `search.json`, `view-*.json`, `cost-*.json` and `stop-*.json`. The task list
used by `tasks.json` is written by that test; it is not a corpus record.

## Daily version check

`.github/workflows/harness-drift.yml` runs once a day. It runs `scripts/harness-drift.mjs`,
which compares `harnessVersion` in each manifest (the last version c9watch is verified against)
with the latest released version, and writes a table to the job summary. Then it runs the
replay tests and requires every test named in a manifest's `replayTests` to have passed.

A harness that is behind does not fail the workflow. A lookup that fails for a passing reason
(timeout, network error, HTTP 5xx) does not either; it shows as "unknown" with a warning. The
workflow fails when a source has changed for good (HTTP 404 or 410, or a reply with no version
in it), because then the check would stay blind until someone fixes `latestVersionSource`.

`latestVersionSource` in each manifest says where the latest version is looked up. All sources
are public and need no account:

| Provider | Source |
|---|---|
| Claude Code | npm `@anthropic-ai/claude-code` |
| Codex | npm `@openai/codex` |
| Pi | npm `@earendil-works/pi-coding-agent` (`@mariozechner/pi-coding-agent` is deprecated) |
| OpenCode | npm `@opencode/cli` (OpenCode 2; `opencode-ai` only has OpenCode 1) |
| Cursor | the version in the download URL of `https://cursor.com/install` (the Cursor CLI installer; there is no npm package from Cursor) |

To move "last verified" forward, replace the record with one written by the newer version and
update the manifest. Do not edit `harnessVersion` alone: the replay test compares it with the
record.

Run the check locally with `node scripts/harness-drift.mjs`.

## What "sanitized" means

The sanitizer is closed-world: it copies a field only when the field is on an explicit list.

- Kept as recorded: entry types, roles, stop reasons, built-in tool names, model ids, harness
  versions, token counts, costs, durations and other numbers.
- Replaced: every prompt, reply, tool output, command, file content, title and branch name
  (`redacted ...`), every path (`/Users/dev/project/src/file-N.ext`, the extension is kept),
  every id (counters, same shape), every timestamp (shifted so the record starts at
  2026-01-01T00:00:00Z; the gaps between entries are real).
- Dropped: every field that is not on the list. For entry types the core does not parse, the
  line is kept with its `type` only. System prompts, tool definitions, instructions, account
  ids and git remotes are gone.
- Kept markers: wrapper tags the parsers look for (`<user_query>`, `<timestamp>`,
  `<system-reminder>` and similar) stay, with redacted content. A trailing `?` is kept.
- Codex code mode: each `exec` script is replaced by a skeleton with the same `tools.*`
  calls in the same order.

## What was checked

- Every string in the corpus is an allowlisted value or a generated placeholder.
- No string from the original records appears in the corpus, apart from the allowlisted values.
- c9watch 0.12.0 `view` returns the same number of messages, in the same order of message
  types, for the original and for the sanitized record (Claude Code 47, Codex 33, Pi 9, Cursor 25).
- `opencode.sql` loads into an empty SQLite database.
- The replay tests above pass on Linux (2026-12-04).

## Limits

- Live status depends on the clock and on the process table. These records are old on purpose,
  so the replay tests inject a live process and a recent modification time. A "working" or
  "waiting" case would also need the timestamps inside the record moved; no test does that.
- `expectedStatus` in the manifests comes from the idle row of `docs/accuracy-matrix.md`.
- There is one sample for each provider and all of them are finished turns.
- The Pi and Cursor records do not say which harness version wrote them. For Pi the owner
  inferred 1.3.0 from the install time (`harnessVersionSource` says so), so the daily check
  compares it; Cursor stays "not recorded" and the daily check cannot say whether it is behind.
- The OpenCode sample is an idle session. The columns read for a turn in flight
  (`time_suspended`) and for subagents (`parent_id`) are covered only by synthetic rows in
  `src/session/opencode_db.rs` and `src/session/accuracy_matrix.rs`, whose layout is the
  sample's DDL and whose values are made up. No captured OpenCode database has a turn in
  flight yet.
- The Cursor transcript has no cwd. Without Cursor's `state.vscdb`, c9watch decodes the folder
  name against the local file system, so the project path it shows for this sample depends on
  the machine. The replay test does not check it.
- The Cursor sample is replayed as an Agent CLI chat (a chat store folder is injected). The
  record does not say whether it came from the Agent CLI or from the IDE.
- To add or refresh a sample, sanitize a new record with the same rules and run the same checks.
  Do not commit a raw record.

## Capturing a Copilot CLI record

GitHub Copilot CLI has no sample yet (`corpusDir: null` in `src-tauri/core/src/harness/registry.json`),
so c9watch reads it from its published event schema only and reports it as not verified. A sample
needs a Mac (or any machine) with Copilot CLI signed in to a GitHub account that has Copilot. Do
not use a work repository.

1. `copilot --version`. Write the version down; it goes into the manifest as `harnessVersion`.
2. Make an empty folder (`mkdir ~/c9-copilot-capture && cd ~/c9-copilot-capture && git init`)
   and run `copilot` there. In one session:
   - ask something it answers with text only (an idle turn);
   - ask it to run a shell command, and leave the permission prompt open for a moment;
   - ask it to ask you a question before it goes on (the `ask_user` tool), and answer it;
   - end with `/exit`.
3. While the permission prompt is open, from a second terminal (`<id>` is the newest folder:
   `ls -t ~/.copilot/session-state | head -1`):
   - `cp ~/.copilot/session-state/<id>/events.jsonl /tmp/copilot-waiting.jsonl` (the waiting case);
   - `ls -la ~/.copilot/session-state/<id>/` (the file names show the in-use lock, `inuse.…`);
   - `lsof -c copilot | grep session-state` (whether Copilot keeps `events.jsonl` open).
4. After `/exit`: `ls -la` the folder again and copy `events.jsonl` (the idle and ended case).
   Optional: start a second session, `kill -9` its process, and `ls -la` its folder (whether the
   lock stays behind after a crash).
5. Sanitize each copy with the rules in "What sanitized means" before it leaves the machine.
   For Copilot that means: keep `type`, the id shapes, `parentId` links, `agentId`, `ephemeral`,
   `copilotVersion`, `producer`, `version`, model ids, tool names (`toolName`, `name` in
   `toolRequests`), the permission `kind`, `success`, `shutdownType`, `errorType`, `reason` and the
   numbers; replace `content`, `arguments`, `result`, `error.message`, `fullCommandText`, every
   path (`context.cwd`, `gitRoot`) and `branch`, `repository` and every title; shift the
   timestamps so the record starts at 2026-01-01T00:00:00Z; drop every other field.
   `workspace.yaml` and `session-store.db` are not needed and must not be committed.
6. Put the sanitized file under `copilot/home/.copilot/session-state/<id>/events.jsonl`, write
   `copilot/manifest.json` like the others (with the `ls` and `lsof` findings in `notes`), set
   `corpusDir` to `"copilot"` in the registry, and add the replay test. Only then can
   `verifiedVersion` be set.

## Capturing a Grok Build record

Grok Build CLI has no sample yet (`corpusDir: null` in `src-tauri/core/src/harness/registry.json`),
so c9watch reads it from the open-source 1.x code (github.com/xai-org/grok-build, commit 2bdd1d6)
and from the agent host bundled in the 2.0.9 package, and reports it as not verified. Every
Grok Build test today runs on records made by hand (`tests/fixtures/grok-build-synthetic.json`,
`tests/fixtures/hook-events/synthetic-grok-build/`); none of them may be moved into this folder.
A sample needs a Mac with Grok Build signed in. Do not use a work repository.

Before you start: `grok --version` (it goes into the manifest as `harnessVersion`),
`echo "$GROK_HOME"` (c9watch reads `~/.grok` only), and `ls ~/.grok`.

### Grok Build 1.x

1. Make an empty folder (`mkdir ~/c9-grok-capture && cd ~/c9-grok-capture && git init`) and run
   `grok` there (the full-screen interface, not yolo mode). Write down the permission mode
   (Ask or Auto) the session runs in: the records do not say. Do the steps below once in Ask
   mode and once in Auto mode, each in its own session. In one session:
   - ask something it answers with text only (an idle turn);
   - ask it to run a shell command, and leave the permission prompt open for at least 60 s
     (in Auto mode, also note whether a prompt appeared at all, and after how long);
   - ask for something that starts a subagent;
   - start a long command and press Ctrl+C;
   - end with `/exit`.
2. While the permission prompt is open, from a second terminal (`<id>` is the newest session:
   `ls -t ~/.grok/sessions/*/ | head`):
   - `cp ~/.grok/active_sessions.json /tmp/grok-active.json`;
   - `cp ~/.grok/sessions/<folder>/<id>/events.jsonl /tmp/grok-waiting.jsonl`, and write down
     the clock time the prompt appeared;
   - `ps -o pid,lstart,comm,args -p <pid>` with the pid from `active_sessions.json`.
3. After `/exit`: copy `events.jsonl` and `summary.json` of the session again, and of the
   subagent's session (its `summary.json` names the parent), and `active_sessions.json`.
4. Run `grok -p "say hi"` (no full-screen interface) and, while it runs, copy
   `active_sessions.json` again.
5. Optional, hook events: add `~/.grok/hooks/c9-capture.json` with a hook for every event in
   `docs/report.md` (Grok Build section) whose command is
   `sh -c 'cat >> ~/c9-grok-capture/hooks.jsonl; echo >> ~/c9-grok-capture/hooks.jsonl'`,
   repeat step 1, then delete the hook file. These payloads hold prompts and tool input: they
   are sanitized like the records.

### Grok Build 2.x

1. In the same kind of empty folder, start a 2.x session and run the same turns as for 1.x.
2. While a turn runs, and again while a permission prompt is open:
   - `ps -axo pid,lstart,comm,args | grep -i grok` (the agent host's process name);
   - `ls -la ~/.grok/agent-host ~/.grok/agent-host/sessions/<id>`;
   - copy `~/.grok/agent-host/sessions/<id>/meta.json`, and the session store with
     `sqlite3 ~/.grok/agent-host/sessions/<id>/session.sqlite ".backup /tmp/grok-session.sqlite"`
     (or copy it while Grok Build is closed). The session stores use journal mode TRUNCATE, so
     there are no `-wal` and `-shm` files to copy, and a plain `cp` while the agent host writes
     can catch a torn file;
   - `sqlite3 -readonly ~/.grok/agent-host/data.sqlite "select key from ItemTable where key like 'agentHostDaemon:sessionHost:%'"`.
     Run only this query on `data.sqlite`; do not copy it. It holds
     `agentHostDaemon:blobEncryptionKey`, the key to the stored blobs: it must never leave the
     Mac and must never be committed.
3. After the session ends: copy the session folder again, and `kill -9` the agent host of a
   second session to see what stays behind (`ls -la` its folder).
4. Start one session under the strict sandbox profile (`GROK_SANDBOX=strict`) and
   `ls -la ~/.grok/daemon/run/`.

### Sanitizing

Sanitize every copy with the rules in "What sanitized means" before it leaves the machine.

- `events.jsonl`: keep `type`, `outcome`, `tool_name`, `yolo_mode`, `model_id`, `turn_number`,
  `session_relationship`, `schema_version` and the numbers; replace every text, command, path
  and id (same shapes); shift `ts` so the record starts at 2026-01-01T00:00:00Z; drop every
  other field.
- `active_sessions.json`: keep the shape; replace `cwd` and the ids, shift `opened_at`, keep `pid`
  only in the notes.
- `summary.json`: keep `parent_session_id` (as a replaced id) and the field names;
  replace `generated_title` and `session_summary` with `redacted title`.
- `meta.json`: keep `schemaVersion`, `isArchived`, the id shapes and the times (shifted).
- SQLite stores: the root blob holds the whole conversation. No sanitizer for it exists yet. Do
  not commit a store. Keep the copies on the Mac until a sanitizer that keeps only the manifest
  row, the blob header and the turn record (field 52: status, start time) has been written and
  checked like the others.
- Hook payloads: keep `hook_event_name`, `hookEventName`, `notificationType`, `toolName`,
  `subagentType`, `subagentId` (replaced like the other ids, consistently), `permissionMode`,
  `reason`, `error` and the id shapes; drop everything else.

### What each capture settles

- 1.x process name and `ps` start time: whether the pid check and its 5 s start-time margin
  hold.
- 1.x `permission_requested` time against the clock time the prompt appeared, in Ask and in
  Auto mode: the 35 s grace (in Auto mode a model call decides first, 30 s timeout by default).
- `grok -p`: whether a session without the full-screen interface is in `active_sessions.json`
  (c9watch lists only those that are).
- 2.x process names and start times: whether the pid in the `sessionHost` key is the agent host
  (c9watch accepts a live pid that started no later than the session's last write, and names
  `grok`, `grok-*`, a name containing `agent-host`, or `node`/`bun` running an `agent-host`
  script), and how often a long running turn writes (10 minutes of silence shows uncertain).
- 2.x `data.sqlite` keys: whether the `sessionHost` keys live there (assumed).
- 2.x root blob: whether field 52 (the last turn record) is written, and with which statuses.
- 2.x strict profile: where its store lives (c9watch does not read `daemon/run/` yet).
- Hook payloads: whether `permission_prompt` names the tool, which session id a subagent's
  prompt carries, whether the parent's `SubagentStart` `subagentId` is the subagent's own session
  id (c9watch links them by it), and the order of `StopCancelled` against the next prompt.

Put the sanitized files under `grok-build/home/.grok/...`, write `grok-build/manifest.json` like
the others (with the `ps`, `ls` and timing findings in `notes`), set `corpusDir` to
`"grok-build"` in the registry, and add the replay test. Only then can `verifiedVersion` be set.
Real hook payloads go to a new `tests/fixtures/hook-events/captured-<date>/` set, not here.
