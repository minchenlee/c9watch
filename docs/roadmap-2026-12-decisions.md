# Roadmap 2026-12: decisions

Choices an agent made while working on `docs/roadmap-2026-12.md` that the
owner can revert. One section for each milestone.

## M1

2026-12-04. Docs, website content, the CLI skill and CLI help text. No
behaviour change.

- **The compatibility page says v0.13.0 before v0.13.0 is released.** The
  milestone check requires `Applies to v0.13`, and the page is on `main`
  before the release. The page therefore has one sentence that names what
  is not in v0.12.0 (`--provider`, Agent SDK programs in the list). Remove
  that sentence when v0.13.0 is released.
- **One error message changed** so the first-layer check passes (it greps
  the whole of `cli/mod.rs`, not only the help text): `tasks are only
  available for Claude Code sessions; …` is now `tasks are only available
  for Claude Code; …`. No test or golden asserted the old text. The exit
  code and the JSON error shape are the same.
- **Help text of Claude Code-only commands still names Claude Code**, with
  the limit stated: `usage-bridge`, `hooks`, `self`, `stop`, `tasks`. These
  commands work only for Claude Code in the code, so naming all providers
  there would be wrong. `history`, `search` and `cost` now list the
  providers they cover.
- **`list --status` help lists the four real values** (`Working`,
  `NeedsAttention`, `WaitingForInput`, `Connecting`). It had `NeedsPermission`
  as an example; the roadmap listed that name only for `docs/cli.md`.
- **A new unit test guards the help text**
  (`help_names_every_provider_and_current_statuses` in `cli/mod.rs`): the
  top-level help names all five providers, no help page says `Claude Code
  sessions` or `NeedsPermission`, and `list --help` names every serialized
  status value.
- **The `needsPermission` field of `c9watch status` keeps its name** (JSON is
  frozen, roadmap decision 10). `docs/cli.md` and the skill now say that it
  lists the sessions whose status is `NeedsAttention`.
- **The skill had `Idle` as a status value.** No such value is serialized;
  it is now the same four values as `docs/cli.md`. `Connecting` was missing
  from the skill and is added.
- **Added beyond the listed scope, because they were wrong next to the lines
  M1 changes:** a provider coverage table and an OpenCode section in
  `docs/cli.md`; a short `wait` section in the skill; the stale `spawn`
  line in the design notes of `docs/cli.md`; the project structure and the
  polling interval (3.5 s in the app, not 2 s) on the how-it-works page;
  Linux arm64 on the compatibility page's CLI platforms.
- **Not changed (out of M1 scope, still stale):** `website/…/features.md`
  ("polls every 2 seconds", "Codex shows Working and Ready only"); the
  "Mobile / Web client" section of how-it-works (it describes tokens in a
  QR code; v0.12.0 uses pairing codes); the `description` in `package.json`
  and `src-tauri/Cargo.toml`; `docs/cli.md` has no `self` or `cost` section.
- **Runtime strings left stale, for M4's contract work:** the error in
  `cli/session_ref.rs` "No session found matching prefix … across Claude
  Code, Codex, and Cursor" omits Pi and OpenCode; the error in `cmd_stop`
  (`cli/mod.rs`) says "PID or worker session id/prefix" though only a PID
  is accepted.
- **How the first-layer check was met:** partly by the docs and help
  changes, and partly by two things a reader should know: the reworded
  runtime error above, and `concat!` in the help test so that the test
  does not hold the phrase it forbids.
- **`--compact` help and docs no longer say "only" six fields.**
  `compact_session` emits about twenty; the output is unchanged. The
  `watch --compact` help line had the same error and is fixed too.
- **The docs now say the OpenCode preview does not read OpenCode 2.** The
  owner found on a Mac on 2026-12-04 (not re-checked in the build
  container): c9watch 0.12.0 pointed at the server of OpenCode 2.0.15
  lists no sessions, exits 0 and gives no diagnostic, because that server
  answers the paths c9watch reads with an HTML page and keeps its API under
  `/api/`. `session/opencode.rs` has one commit on `main` since v0.12.0
  (#268), a one-line deletion, so `main` is taken to behave the same. One sentence was added to `docs/cli.md`, the skill
  and the compatibility page. M2 is to turn this case into a visible
  "cannot read" state and M8 is to read OpenCode 2.

## M3

Dated 2026-12-04.

- **"Last verified version" is `harnessVersion` in each corpus manifest.** It is the version that wrote the record, and the replay test checks it against the record. No second field. To move it forward, replace the record.
- **`latestVersionSource` is a new manifest field.** It names the public source of the latest released version, so the manifest stays the only place that lists a provider. Sources checked from the build container on 2026-12-04: npm `@anthropic-ai/claude-code`, `@openai/codex`, `@earendil-works/pi-coding-agent`, `@opencode/cli`, and the Cursor CLI installer at `https://cursor.com/install`.
- **OpenCode is compared with `@opencode/cli`, not `opencode-ai`.** The record is OpenCode 2.0.15. `opencode-ai` only publishes OpenCode 1 (latest 1.19.6); OpenCode's own installer says OpenCode 2 ships as `@opencode/cli`.
- **Pi is compared with `@earendil-works/pi-coding-agent`.** `@mariozechner/pi-coding-agent` stopped at 0.73.1 and is marked deprecated in favour of it.
- **Cursor's latest version is read from the download URL in the installer script.** Cursor publishes no npm package (`cursor-agent` on npm belongs to someone else). If the script changes shape, the table shows "unknown".
- **Pi and Cursor show "not recorded".** Their records do not say the harness version, so the table cannot say whether they are behind.
- **"How far behind" is a version-part difference, not a count of releases.** The table says `minor +3` or `patch +7`: the first part of the version that differs, and by how much. The roadmap's wording for the owner is 「落後幾版」 (how many versions behind); this table does not give that number. Counting releases needs the full registry document, which is tens of megabytes for some packages. Left as is on purpose.
- **Versions that are not semantic versions get no major/minor/patch words.** Cursor's builds are dated (`2026.12.02-8b70b6c`); the table says "behind (newer build)", "behind (different build)" or "same". A pre-release counts as behind the release with the same numbers.
- **What turns the workflow red:** a script error, a missing or malformed manifest, a version source that has changed for good, or a corpus test that failed or did not run. "Changed for good" is HTTP 404 or 410, or an HTTP 200 reply with no version in it (for example the Cursor installer changes shape). Without this a dead source would show "unknown" every day and stay green.
- **What stays green:** behind, "not recorded", and a lookup that fails for a passing reason (timeout, network error, HTTP 5xx or 429 after 3 tries), even when all five fail that way on one day. Each failed lookup prints a `::warning::` annotation and a line in the summary. (First version: all five failing was red. Changed after review.)
- **Only version-shaped strings are accepted** from a manifest or a reply (`/^\d[0-9A-Za-z.+-]*$/`, at most 64 characters), package names and dist-tags are checked before they go into a URL, and text written to the summary is escaped.
- **The workflow reads the required test names from `replayTests` in the manifests** and requires each one to have passed. `cargo test <filter>` exits 0 when the filter matches nothing, and a name pattern would accept one Claude Code test where two are named. A manifest that names a test that does not exist fails the run. The "Corpus replay" block is written to the summary on failure too, naming the tests that failed or did not run.
- **`scripts/test-harness-drift.mjs` runs on pull requests**: one file name added to the existing `node --test` list in `ci.yml`.
- **Runner: `ubuntu-latest`, Rust 1.95.0** (the pin in `ci.yml`), core crate only (`cargo test -p c9watch-core --lib corpus_replay`). The core builds without the GUI libraries; it needs `libssl-dev`. No harness is installed and no secret is used; `permissions` is `contents: read`.
- **Schedule: 05:17 UTC daily**, plus `workflow_dispatch`. Not triggered by pull requests: the same tests already run in `ci.yml` through `cargo test`.
- **The replay tests are a module inside the core crate** (`src/session/corpus_replay.rs`), not a file under `tests/`. The seams that inject a process table (`with_process_probe`, `detector::test_support`) are `pub(crate)`.
- **Two functions became `pub(crate)`** so the test can read a conversation under a temp home: `codex::find_codex_conversation_under_with_progress` and `pi::read_pi_conversation_under_with_tools`. No behaviour changed.
- **Clock control is the file's modification time**, set to one minute ago on a copy. The record's content and its timestamps are not changed.
- **What the samples prove is limited.** All five are idle sessions with old timestamps. For Claude Code this mostly proves that the record parses and that there is no pending tool at the end; it does not exercise the "working" or "waiting for permission" paths. Left as is: the corpus has no such record.
- **A future pending-tool sample needs more isolation.** `enrich_detected_sessions` reads the user's real settings through `PermissionChecker`, and hook state under the real home. With idle samples this cannot change the result. A sample that ends on a pending tool would depend on them, so its test must first isolate `PermissionChecker` and the hooks state from the real `HOME`.
- **OpenCode has no status replay.** The test loads the SQL and checks the rows. Mapping the rows to the HTTP replies in the test would be a guess at what the OpenCode server does, and the HTTP status comes from the running server. `expectedStatus` stays `null` and the test fails if it is set. This waits for M8.
- **The owner confirmed the deferral on 2026-12-04.** A capture of real OpenCode HTTP replies could not be made (see the next item), so the OpenCode status replay waits for M8. Until then the M3 acceptance item "every corpus has a test that replays it" holds for four of five providers.
- **Facts the owner found on a Mac on 2026-12-04** (not re-checked in the build container):
  1. The local OpenCode sessions were all written by OpenCode 2.0.15 (the `session_v2` table). The server of OpenCode 1.18.32 does not list them: `/session` returns `[]`.
  2. `serve` of OpenCode 2.0.15 answers `/global/health`, `/session` and `/session/status` with HTTP 200 and `text/html`. Its API is under `/api/` and needs a password. `/api/session` returns `{data: [{id, projectID, agent, model, cost, tokens, outcome, time, title, location}], cursor: {previous, next}}`. There is no `/api/global/health`.
  3. c9watch 0.12.0 pointed at a 2.0.15 server: `list` returns no sessions, exits 0 and gives no diagnostic. This is a case of "the whole source cannot be read" that M2 has to cover.
- **The Cursor replay does not compare the project path.** The transcript has no cwd, and the core decodes the folder name against the local file system, so the result differs by machine.
- **The Cursor sample is replayed as an Agent CLI chat** (an empty chat store folder and open-file evidence are injected), as `accuracy_matrix` does. The record does not say which surface wrote it. The chat folder is `chats/<md5 of the cwd>/<session id>/`; the core lists every folder under `chats/` and uses only the session id, so the hash in the folder name does not affect the result.
- **The manifests gained `replayTests`** (test names), and OpenCode's gained `sessionId`, `cwd` and `statusReplay`. These describe the sample; no record file changed.

## M13

Dated 2026-12-04.

### Output

- **`ACTIVITY_SCHEMA = 1`, one JSON object** with `schema`, `sessionKey`, `sessionId`, `provider`, `projectPath`, `summary` and `events`. The field names `events` and `kind` are the ones in the roadmap check. New fields can be added without a new schema number.
- **Event kinds:** `prompt`, `fileEdit`, `command`, `subagent`, `wait`, `turnEnd`. A prompt carries no text. A Codex `write_stdin` is not a command; Read, Skill and web tools are not events. Subagent transcripts are not read.
- **Command text is one line, system tags removed, cut at 200 characters** (`COMMAND_MAX_CHARS`), with `truncated: true` when cut. Subagent descriptions and `agentType` are cleaned and cut the same way.
- **Empty values are left out**: a command whose text is unknown has no `command` field (not `""`); `truncated` and `aborted` are left out when false; `recordedAs` is left out for a tool call record.
- **An open wait is `summary.waitingSince`, never a duration**, so the output does not depend on the clock. It describes the record, not whether the session is alive. Permission waits are not in v1.
- **`--compact` drops command text, `truncated` and subagent descriptions** and keeps `agentType`, which `gateway/session_fields.json` classes as metadata (`agentType`, `agentRole`). Without `--compact` the local CLI prints command text, as `view` prints tool input. `summary` never holds command text or descriptions.
- **Paths as recorded:** absolute for Claude Code, as written in the patch (relative) for Codex.
- **Cursor, Pi and OpenCode get an error**, exit 1: `activity is not supported for <provider> sessions (supported: Claude Code, Codex)`.

### Session reference

- **`activity` resolves the reference itself and writes nothing.** It lists only file names: Claude Code `~/.claude/projects/<project>/<id>.jsonl` (not `agent-*`) and Codex rollout file names. It does not use the shared resolver of `view` and `tasks`, because that one lists Codex threads through the archive, which writes `~/.codex/c9watch-archive-cache.json`, and probes OpenCode over HTTP. `cli::activity::tests::activity_writes_nothing` and the `cli_golden` cases compare the home directory before and after.
- **Rules:** a key looks only at its provider; an exact ID wins over longer IDs that start with it; a key with an ID of 32 characters or more that matches no file is passed to the reader (which reports that it found no session); a bare ID of that length that matches nothing asks for a key; an ID found under both providers is ambiguous; an empty reference, or a key with no ID (`codex:`), is an error. Codex IDs match in any letter case and are printed in lower case, as `codex.rs` gives them.

### Codex

- **Execution records are a command source** (`event_msg` `item_completed` with a `CommandExecution` item, `recordedAs: "execution"`, timestamp = when the command ended; `duration` is a serde `std::time::Duration`, `{"secs", "nanos"}`). `user_shell` and `unified_exec_interaction` records are left out, and so are records without a timestamp.
- **A shell tool call and its record are paired by id.** In Codex 0.171 the record's `id` is the call id of the tool call that ran the command (`ToolEventCtx::call_id`), which for a `function_call` is its `call_id`. A paired call is dropped (the record is the event); a call with no record (running, killed, or a rollout without records) stays, without a status until its output is read. Only a record that is given pairs: a left-out record with the call's id (`user_shell`, no timestamp) no longer removes the call. This replaces "never both in one file", which made a running command vanish.
- **Script call sites are not paired:** Codex dispatches each `tools.exec_command` of a script with a new id, `exec-<uuid>` (`core/src/tools/code_mode/delegate.rs`), that no record of the script holds. So in a rollout file with records the call sites are not counted, and in a file without records they are (`recordedAs: "scriptCallSite"`). Known limit: a script command still running in a file with records is not shown until its record is written. The corpus sample (only scripts; record items sanitized to `type`) still gives its 17 records: the script with two call sites and one record, and the record outside any script, come out as the 17 records.
- **An `apply_patch` heredoc given to `exec_command` starts no process** (`intercept_apply_patch` applies it and returns before the command starts), so it has a `FileChange` item and no `CommandExecution`: one patch is not also a command. A record whose command looks like `apply_patch` means a process ran; it is a command without text.
- **Scripts are read as tokens, never run.** A call site has text only when `cmd` is one plain string literal. Whether a `/` starts a regular expression cannot be told from the token before it (`o.in / 2`, `of / 2`), so every `/` is read both ways (at most 32 readings; a script that needs more gives no call at all, since a call kept from a partial set of readings may be one that does not run), except where only one reading is possible: no other `/` later on its line (division), and the start of the code or after `( [ { , ; : ? = ! ~ & | ^ * % < >`, which cannot end an operand (regular expression). When all readings were followed and find the same calls (place, kind, text, patch), those are the calls. Otherwise only commands that every reading finds at the same place are given, without text; questions and patches are dropped. Nothing found by only one reading is given. A property test over generated scripts, some long enough to pass the cap, checks that no text is ever wrong, that no more calls are given than there are, and that every call given, with or without text, is at the place of a true call of the same kind.
- **Scripts are ES modules** (`code-mode-runtime` `evaluate_main_module` compiles them with `compile_module`): `<!--` and `-->` are not comments; a `#!` first line is skipped.
- **File edits come from patches**: an `apply_patch` call, the argument vector `["apply_patch", "<patch>"]`, a shell heredoc `apply_patch <<'EOF' … EOF`, or `tools.apply_patch("…")` in a script; one event per file header. `FileChange` items are not read (their paths are absolute while patch paths are relative, and the corpus keeps none of their fields).
- **Text that looks like a patch is never printed as a command** (`apply_patch`, `applypatch` or `*** Begin Patch` outside the forms above gives a command without text).
- **Child subagent threads are searched only in rollout files named for a day from the day before the parent's first record to the day after its last**, reading only the first line of each file. Their events have no description, end or status.
- **Every rollout file is opened with `open_regular`** (a FIFO or a link is not read). Claude Code transcripts too.
- **Several rollout files of one thread:** a repeated line or call id counts once; token totals become differences per file, as in `codex_archive`. A turn rolled back later stays in the timeline.

### Claude Code

- **An interrupted turn ends as `aborted`** on a `user` line whose whole text, with system tags removed (as for prompts) and trimmed, is `[Request interrupted by user]` or `[Request interrupted by user for tool use]`, read after the `isMeta` and compaction-summary filters, and ignored right after a turn end with no prompt or assistant line since. A typed prompt that only starts with the marker is a prompt. Known limit: a typed prompt that is exactly a marker form cannot be told from the marker; during a turn it ends the turn as aborted, and right after a finished turn it is neither a prompt nor a turn end. Evidence: one local Claude Code 2.1.336 transcript has the first form as one text block; no record in the repository has either, so only synthetic tests cover them. The "for tool use" form is not in any record we have.
- **Turn ends:** `system`/`turn_duration` wins; an `end_turn` message is held back and becomes a turn end without a duration only when no `turn_duration` follows.
- **Known limits, left as is for want of a record:** Stop hooks that keep a turn going or end it (`stop_hook_summary` adds nothing), and lines flagged `isVisibleInTranscriptOnly` (treated like any other line).

### Cost

- **One model is named**: the one with the most `totalTokens`; on a tie, the one read first (`primary_model`).
- **`cost` is `null` with `costAvailable: false` when a counted model has no price.** Tokens are still reported. The `cost` command prints `0` with `costAvailable: false` for the same case; here it is `null` so that it cannot be added up by mistake. No price was added.
- **`cacheWriteTokens`** is a field of its own (Claude Code `cache_creation_input_tokens`; always 0 for Codex). The meaning of each token field per provider is in `docs/cli.md`.
- **Claude Code usage is counted once per `message.id`**; `cost.rs` counts every line and was not changed (its price functions were only made `pub(crate)`). On the corpus sample the two differ: 30 assistant lines, 16 message ids (manifest `usage.perLine` and `usage.perMessageId`).
- **The Claude Code golden's cost (7.56810825 USD) uses the generic `claude-opus` price** in `cost.rs` (15 / 75 / 18.75 / 1.50 USD per million tokens for input / output / cache write / cache read), because the sample's model has no entry of its own. **The Codex golden's model has no price**, so its `cost` is `null`.

### Corpus and tests

- **The manifests gained an `activity` block of counted fields only**, counted in the record with jq, not taken from c9watch output. Claude Code: `basis`, `replayTest`, `startedAt`, `endedAt`, `prompts`, `metaUserLines`, `commands`, `fileEdits`, `filesChanged`, `errorResults`, `subagents`, `waits`, `turnEnds`, `turnEndTimestamp`, `turnDurationMs`, `usage` (`model`, `assistantLines`, `messageIds`, `perLine`, `perMessageId`, `costUsd`, `costBasis`). Codex: `basis`, `prompts`, `promptTimestamps`, `commands`, `commandTexts`, `commandRecords`, `commandSource`, `commandExecutionRecords`, `commandExecutionTimestamps`, `commandExecutionItemFields`, `fileChangeRecords`, `fileEdits`, `turnEnds`, `turnDurationMs`, `subagents`, `waits`, `startedAt`, `endedAt`, `model`, `modelHasPrice`, `tokens`. No record file changed and no record was invented.
- **The Codex golden's commands have no text** because the sanitized `CommandExecution` items keep only `type`.
- **The corpus has no subagent, no question, no closed wait and no second turn.** Those paths, interrupted turns, and execution records next to script call sites are covered by synthetic inline tests (most named `synthetic_*`), not by `tests/corpus/`.
- **The goldens are raw output** (`activity-claude-code.json`, `activity-codex.json` and their `-compact` twins), compared byte for byte by `src-tauri/tests/cli_golden.rs` and the core tests, without the timestamp normalization of the other goldens.

### UI direction changed by the owner, 2026-12-04

The owner changed the direction of the M13 UI after the first version (an
event list in the Activity panel) was built. The five points:

1. Core, CLI and goldens are not touched.
2. The Activity panel loses its event list and keeps only the summary: files, commands, subagents, waits, cost, and "Waiting since".
3. Duration, failure and the changed files' paths go on the existing tool rows of the conversation, not in a second list.
4. A horizontal timeline is a separate PR by another agent, on another branch.
5. This entry.

- **Removed:** the event list, turn headings, the "earlier events" paging, row text and glyphs per event kind, the two-line clamp with click/Enter to open, the focusable scroll region, the event count in the panel header, the remembered open/closed state (`c9watch.activityPanelCollapsed`), and their helpers (`groupByTurn`, `timelineRows`, `latestRows`, `countEventRows`, `earlierEventsLabel`, `describeEvent`, `kindLabel`) and tests. The store (`stores/activity.ts`), the types and the Tauri command stay for the timeline PR. The demo timeline of `demo-5` stays: the panel shows only when a session has events.
- **The panel now:** the same header as the Todos and Subagents panels (title `Activity`, no count), open by default and collapsible like them, not remembered (they are not either). Below it the summary line and, only when `summary.waitingSince` is present and parses, `Waiting since {time}`, in the time format of the conversation's messages, with the date first when it is not today (as the History list writes older days, in `en-US` like the app's other dates). A session with no events shows no panel.
- **"Waiting since" is back by the owner's instruction.** It replaces the earlier coordinator decision that removed "Waiting for you since". It describes the record (it ends with the agent waiting for the user), not whether the session still runs; no other status wording was added.
- **Tool rows:** with tools shown, a tool row of the expanded card's conversation gains, before its time and in the time's muted style, the call's duration, a red `failed` mark, and the files the call changed that the row's text does not name already (relative to the project). A row with nothing to add renders as before (no element is added). The history overlay, remote clients and providers without activity are unchanged.
- **Matching rule:** by id only, never by order. The conversation's tool row text is `[{tool}] {id} - {input}` (core `parser.rs` for Claude Code, `codex.rs` for Codex, where the id is the item's `call_id`, else its `id`, else `unknown`); the id is read from that text (`toolUseIdOf`). Activity `command` and `fileEdit` events carry `callId`. An id with exactly one command gives its duration and failure; an id whose events are all file edits gives their paths and a failure if any failed; an id with several commands, or commands and edits, gives nothing; `unknown` and events without `callId` are never matched.
- **Coverage:**
  - Claude Code: every Bash command and file edit tool call has its `tool_use` id as `callId`, the same id as the row, so all match. Duration comes only when the records hold the command's result; the Edit/Write input names the file, so a path is rarely added (only when the input does not hold it).
  - Codex: a shell `function_call` and its execution record share the call id (`ToolEventCtx::call_id`), so executed commands with a record match their row and give duration and failure. `apply_patch` edits carry the patch call's id and match its row; the patch text names the files, so usually only a failure is added. A script (`exec`) with one call site matches the script's row but has no status or duration, so nothing is added; a script with several calls gives nothing. Execution records of script calls have ids (`exec-<uuid>`) that no row has: no match. The sanitized corpus keeps no id on execution items, so its 17 commands match nothing.
  - Cursor, Pi, OpenCode: no activity, no change.
- **Read policy (after review):** one read when a Claude Code or Codex card opens. After that, refreshes on session changes only while something on screen uses them: with tools shown (the tool rows carry the facts) as before, one read in flight across cards, at least 5 s after the end of the last read or ten times its length, capped at 60 s; with tools hidden and the summary panel open, at least 30 s after the end of the last read (or the longer usual pause); with tools hidden and the panel collapsed, none; with no panel yet (no events), slow refreshes for a working session until its first events arrive, none for others. None while the window is hidden. Nothing is read in the narrow layout (the side column is hidden; the tool rows then show nothing extra) or for remote clients (the WebSocket transport returns nothing). The expanded card subscribes, not the panel.
- **Clock times use the conversation view's format** (`formatMessageTime`, shared from `time-utils`).
- **Shared `formatDurationMs` rounding fix:** values are rounded to the unit shown before splitting, so no "60.0s" or "1m 60s". Tool-row durations use it, as the subagent preview does.
- **On-screen strings** (the owner approves wording):
  - Panel: `Activity` (title); the summary line, parts joined by ` · `: `{n} file changed` / `{n} files changed`, `{n} command` / `{n} commands`, `{n} subagent` / `{n} subagents`, `waited {duration}` (`1h 5m` from an hour up), the cost or `USD pricing unavailable` (the wording of `ConversationMetadata`); `No activity` when no part applies; `Waiting since {time}` (for example `Waiting since 03:07 PM`), or `Waiting since {date} {time}` on another day (for example `Waiting since 1/1/2026 12:05 AM`).
  - Tool rows: the duration in the summary's format (`450ms`, `12.0s`, `1m 5s`, `2h 0m`), the paths of the changed files the row does not already name as a whole path (also as JSON escapes it), and `failed`, joined by ` · `.
  - Removed with the list: `Activity timeline`, `Turn {n}`, `{n} earlier event(s)`, the row labels (`Added`, `Edited`, `Wrote`, `Deleted`, `Moved`, `Changed`, `Ran`, `Ran a command`, `(command text not recorded)`, `Subagent`, `Waited for you`, `Waited on a question`, `Turn ended`, `Turn interrupted`, `Prompt`, readable unknown kinds, `Event`), the row facts `pending`, `running`, `{n} tokens`, and the glyphs.

### Visual baseline

- **The new visual tests' baselines can only be made on macOS** (WebKit on the `visual-classic` runner image): `overlay-activity.png` (the panel) and `overlay-activity-tool-rows.png` (tool rows with facts, from a harness conversation whose ids match the sample). Until a PNG is committed, each test checks its content and skips the screenshot with a reason and a CI `::warning::` line. No committed baseline changed.
- **`.github/workflows/visual-baseline.yml` is manual dispatch only**, writes only missing PNGs, commits nothing and uploads them as an artifact. GitHub offers a manual workflow only once its file is on the default branch, so it can run only after this reaches `main`.

### Open for the owner

Listed, not decided:

- Prices for models that have none (the Codex sample's model, and any Claude Code model outside the families in `cost.rs`). Until then `cost` is `null`.
- Whether `activity` should print command text by default, or only with a flag.
- Real corpus records with a subagent and with a second turn (today only synthetic tests cover them), and one with an interrupted turn.
- `cost.rs` counts Claude Code usage on every transcript line, while one message is written as several lines with the same usage (corpus sample: 30 lines, 16 message ids). `activity` counts once per message id, so the two can show different costs for one session. Changing `cost.rs` would move numbers users already see.
- The on-screen strings above.

## M4

Dated 2026-12-04. CLI contract v1. The inventory and the rules are in
`docs/cli-contract.md`.

### Outputs

- **Every JSON object on stdout gets `schema: 1`**: `list`, `status`, `self`,
  `view`, `search`, `stop`, `tasks`, and the three object forms of `cost`
  (no flag, `--project`/`--since`, `--session`). `watch`, `wait` and
  `activity` already had it. One constant, `cli::contract::OUTPUT_SCHEMA`;
  each output's number can move on its own later.
- **`self` gets `schema` inside the session object** (it prints one session).
  Its schema is the `list` session plus `schema`.
- **`view` and `cost` (no flag) keep their field order** and get `schema`
  first (`contract::versioned`, a serde `flatten` wrapper). Field order is not
  promised.
- **Array outputs:** `history`, `cost --daily`, `cost --weekly`. The roadmap
  names `history`; the two `cost` forms are arrays too, so they get
  `--envelope` as well. `--envelope` on a `cost` form that prints an object
  is accepted and changes nothing (a script can always pass it).
- **The error object (`{"error": ...}` on stderr) has a schema file
  (`error.schema.json`) and no `schema` field.** Adding one would change every
  error line and the `wait-missing` golden; the shape is promised, the wording
  is not.
- **Not promised:** `hooks` and `usage-bridge` (text for Claude Code's hook
  and status-line protocols, and one text line for `--install`), `--help`,
  `--version`, and the text of usage errors.
- **Status values in the schema files are an `enum` of the four frozen
  values; every other set of values (provider, surface, kind, agentKind,
  sourceHealth, event kinds, activity kinds) is a plain string with the known
  values in its description**, because adding a value there is allowed
  without a new schema number (and M9 adds a provider). `schema` is `const: 1`.
- **Deprecation rule (decision 9, "keep old fields for at least 2 minor
  versions")** is written as: marked `"deprecated": true` in the schema file
  and in the changelog, printed for at least 2 minor releases after that,
  removed with a new schema number.

### Schema files and their check

- **One file per command in `docs/schema/<command>.schema.json`**, JSON
  Schema draft 2020-12, plus `error.schema.json`. Each file is
  self-contained: shared definitions (`session`, `status`, `provider`,
  `teammate`, `taskProgress`) are copied into each file that uses them, and
  `shared_definitions_are_the_same_in_every_file` fails if the copies
  differ. `$id` is the raw GitHub URL of the file on `main`.
- **The files are open** (no `additionalProperties: false`), so a newer
  c9watch with more fields still validates against an older file. The test
  also validates every golden against a closed copy (every object that lists
  properties rejects other properties), so a field cannot be printed without
  being named in the schema file.
- **Validator: the `jsonschema` crate, 0.45, as a dev-dependency of the core,
  default features off** (no network or file resolution). 0.45 is the newest
  release that adds packages to `Cargo.lock` without changing the version of
  any existing package (0.46 and later raise `regex`, `regex-automata`,
  `regex-syntax` and `zmij`, which the app uses). It does not change
  `serde_json`'s features. A hand-rolled checker was not used: a checker that
  ignores a keyword passes silently.
- **Placeholders in goldens** (`"<PID>"`, `"<TIME>"`) are turned back into a
  number and a time before validation; `<ROOT>` and `<MACHINE>` are strings
  in any case.
- **`c9watch schema <name>`** prints the file compiled in with
  `include_str!`, byte for byte (`--pretty` changes nothing). Names: the
  twelve commands that print JSON, and `error`. An unknown name is a clap
  usage error (exit 2), like an unknown command.

### Goldens

- **`list.json` is now the printed object itself (normalized), not the
  `{"exit", "stdout", "stderr"}` record.** The roadmap check is
  `jq -e '.schema == 1'` on `list.json`, which reads the top level; with the
  record it would read the record. The test asserts exit 0 and an empty
  stderr instead of storing them. The list object in it is byte-identical to
  before apart from `"schema": 1`. The other wrapped goldens keep their form.
- **Existing goldens that changed:** `list.json` (above),
  `list-compact.json`, `list-status-match.json`, `list-status-none.json`,
  `list-project-none.json`, `status.json`, `status-project.json` (one line
  each: `"schema": 1`). Not changed: `wait-done.json`, `wait-missing.json`,
  `watch-started.json`, the four `activity*.json`, `mail-*.txt`.
- **New `list` goldens per provider, `list-claude-code.json`,
  `list-codex.json`, `list-cursor.json`, `list-pi.json`**, made in the core's
  corpus replay tests (`session::corpus_replay`), not by the binary: Codex,
  Cursor and Pi need an injected process probe that only the core's test
  seams offer. They print the replayed rows with `cli::list_output`, the
  function `c9watch list` uses (it was split out of `cmd_list` for this).
  Normalized: `modified` (the copy's mtime) and, for Cursor, `projectPath`
  and `sessionName` (`<MACHINE>`, decoded against the local file system, as
  in M3). Known limit: `full_session` still reads the first prompt and the
  task list under the real `$HOME` for a Claude Code session; the corpus
  session id is not there, so the record's own first prompt is used.
- **Names follow the corpus folders** (`list-claude-code.json`), as the M8
  and M9 checks expect `list-opencode.json` and `list-copilot.json`.
- **New goldens from the binary on the merged corpus homes:** `history`,
  `history-envelope`, `search`, `view-claude-code`, `view-codex`, `tasks`,
  `cost-daily`, `cost-daily-envelope`, `cost-weekly-envelope`,
  `cost-session` (the Pi sample), `stop-not-claude-code`. Every file's mtime
  is set to 2026-01-01T00:00:00Z so that `history` and `search` do not
  depend on the clock; Cursor's project fields are `<MACHINE>`. The task
  list of `tasks.json` is written by the test (no task in the corpus). No
  `cost` golden without a flag: its rows carry model display names that
  change with the price table.

### OpenCode `list` golden: not made

- **Stopped on this item, as instructed.** The OpenCode corpus sample is
  SQL from OpenCode 2.0.15 (`session_v2`). c9watch reads OpenCode only over
  the HTTP API of OpenCode 1 (`/session`, `/session/status`), and the owner
  found that a 2.0.15 server answers those paths with an HTML page (M3
  decisions). A loopback server that serves the corpus rows in the OpenCode 1
  shape would have to make up the `/session/status` answer (the status) and
  the shape of a reply that no OpenCode 2 server gives: that is inventing a
  record. The faithful result for this sample today is "no OpenCode session"
  (what c9watch lists against 2.0.15), which is not a golden of an OpenCode
  row. Left for the owner; M8 (reading the database) gives the sample a real
  replay and its `list-opencode.json`.

### `stop`

- **Forms:** a PID (as before), or an exact key `claudeCode:<session-id>`
  (`provider` as `--provider` takes it). No prefix: stopping is not undoable.
- **A key of another provider is refused before detection runs**
  (`only Claude Code sessions can be stopped; '<key>' is a <Provider> session`).
  A key with an unknown provider is the `--provider` error; `claudeCode:` with
  no id is an error.
- **The key form uses `actions::stop_session_by_key`** (the one the app
  uses): the PID comes from c9watch's own detection; the session must be
  Claude Code with `canStop`; the process start time must match what
  detection saw. `stop_session_by_key_with`, `stop_session_by_pid_with` and
  `send_sigterm` became `pub(crate)` so the CLI tests can inject the process
  table and the signal.
- **Output:** `{schema, stopped, pid}` as before, plus `sessionKey` for the
  key form.
- **The error texts changed:** "stop target required (PID or worker session
  id/prefix)" and "expected a numeric PID" (left stale in M1) now name the
  two forms.

### Unknown subcommand

- **Rule in the GUI build:** no argument opens the app; a first argument that
  starts with `-` and is not a CLI flag (`--help`, `-h`, `--version`, `-V`,
  `--pretty`) opens the app; anything else goes to the CLI parser, which
  rejects an unknown command with exit 2. An empty first argument (`c9watch ""`,
  a script with an empty variable) is now an error too; it used to open the
  app. Kept: unknown flags open the app, because macOS has passed `-psn_…`
  to apps, and the app does not read its own arguments (checked: no
  `env::args` in the GUI crate, no autostart or deep-link plugin).
- **`--pretty` as the first argument now goes to the CLI** (`c9watch --pretty
  status`); it used to open the app.
- **The decision is one function, `cli::entry(args, gui_available)`**,
  returning `Gui`, `Run(cli)` or `Exit(clap::Error)`; `main.rs` only acts on
  it. `unknown_subcommand_exits_nonzero` calls it; nothing is started.
  `is_cli_invocation` and `CLI_COMMANDS` stay (the existing tests use them),
  and `schema` was added to `CLI_COMMANDS`.
- **Usage errors stay clap's text on stderr with exit 2**, as for a bad flag
  before; not the JSON error object with exit 1. Documented as "only the
  non-zero exit code is promised".

### Docs

- `NeedsPermission` is gone as a status name from the docs and the skill
  (the skill's "there is no `Idle` or `NeedsPermission` value" now says no
  other value is printed; a code comment in `enrichment.rs` said
  NeedsPermission). The `needsPermission` field of `status` keeps its name.
  `CHANGELOG.md` history entries that mention the old name are left.
- The example script is `scripts/examples/wait-for-turn.sh`; the
  `cli_golden` test `example_wait_script_runs` runs it against the binary
  (skipped without `jq`).
- `website/` is not changed: its `c9watch stop <pid>` line is still right.

### Open for the owner

- The OpenCode `list` golden (above).
- Whether `--envelope` on a `cost` form that prints an object should be an
  error instead of being accepted.
- Whether the desktop binary should also refuse unknown flags (today they
  open the app, for `-psn_…`).
