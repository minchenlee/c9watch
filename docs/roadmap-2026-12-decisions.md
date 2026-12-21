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

## M2

Dated 2026-12-04. Harness health: `c9watch doctor`, the registry it reads,
uncertain and unreadable status, a Settings group, a Monitor hint and the
compatibility table.

### Owner answers (2026-12-04), as built

1. **UI:** a "Harnesses" group in Settings › About & updates, not a new nav
   item. The Monitor shows one line when a harness is not verified or a source
   cannot be read. An uncertain session shows the existing word "Unknown"
   (dense view: the existing "UNKNOWN"), muted, never a confident status. No
   existing status word changed. Every new string is listed below and awaits
   owner approval.
2. **`verifiedLine` is per provider** (`exact`, `minor` or `major`, in
   `src-tauri/core/src/harness/registry.json` with a reason each):
   - Claude Code `minor` (2.1.x): it ships patch releases almost daily on
     one record format; c9watch has read 2.1.145 to 2.1.329 with the same
     parser. A new minor version is checked again.
   - Codex `minor` (0.171.x): on 0.x each minor release is a feature release
     and has changed the rollout records before; patch releases are fixes.
   - Cursor `exact`, with no version: its builds are dated
     (2026.10.14-0f9edde), so only the same build counts, and the version
     that wrote the corpus record is not known.
   - Pi `minor` (1.3.x): its records carry a session format version, not the
     harness version; a minor release can add record types, patches are
     fixes.
   - OpenCode `minor`, with no version (`verifiedVersion: ""`) until M8
     (owner, second answers below): c9watch reads OpenCode only through an
     OpenCode 1 server today, and the corpus sample (2.0.15) is OpenCode 2
     data it cannot read.
3. **Pi** `harnessVersion` is "1.3.0" with a `harnessVersionSource` saying it
   was inferred from the install time, not from the record (the owner,
   2026-12-04). The corpus README says so, and `corpus_replay` accepts a
   version without a record field when its source starts with "inferred".
   **Cursor** stays without a version: `doctor` reports `verifiedVersion: ""`
   and, when Cursor data or the binary is present, `state: "unverified"`
   ("No version of Cursor is verified yet.").
   - **Grok Build (owner decision, 2026-12-04):** the Cursor agent CLI is
     being discontinued and becomes Grok Build. Grok Build becomes a new
     provider that replaces Cursor. **Not done in M2:** Cursor is neither
     removed nor renamed, and stays as above (`verifiedVersion: ""`,
     `unverified`). No Grok Build record exists in the corpus yet, and a
     provider change belongs with the adapter contract (M7/M9).
   - **Is replacing a provider a data change? Partly.** Everything `doctor`,
     the Settings group, the Monitor hint and the compatibility table show
     comes from one registry entry (label, binaries, `--version` switch,
     record-version field, data root, record file pattern, known record
     types, verified version and line). Adding Grok Build there is data. The
     record reader and the `SessionProvider` enum variant (with
     `SessionProvider::ALL`, the UI's provider names and badges) are code;
     a test requires one registry entry per `SessionProvider`, in order.
     Making those data too is M7/M9 work.
4. **`--version` probes** (my reading; the owner can revert it): `doctor`
   runs `<binary> --version` and nothing else, found on `PATH` (absolute
   directories only, executable files only), no shell, a 2 s timeout after
   which the child is killed, at most 4 KiB of stdout read, and a version
   taken from the output by pattern. The switch is per provider
   (`versionProbe` in the registry; on for all five). Tests never run a real
   harness: they put fake scripts on a temp `PATH` and check that the only
   argument was `--version` (`cli_golden`, `harness::tests`). When the GUI
   runs it is in the owner's second answers below. The probe runs in its own
   process group; at the deadline the whole group is killed, also when the
   binary has exited but left a background child holding stdout (review of
   M2). The version is taken from the line that names the binary when there
   is one (`Node.js v22.11.0` then `claude 2.1.329` gives 2.1.329), else the
   first version in the output.
5. **Uncertain status** is `status: "Connecting"` plus the additive
   `statusCertainty: "uncertain"` and `statusCertaintyReason`, both omitted
   when the status is certain. `docs/cli.md` and `docs/cli-events.md` say that
   Connecting can also mean "status not understood" (small edits only).
   `gateway/session_fields.json` classes `statusCertainty` as public and the
   reason as metadata.
6. **Local only:** `doctor` sends nothing over the network (except a health
   request to an OpenCode server the user configured) and writes nothing; CI
   writes nothing. The roadmap line says the M3 daily check should write
   lagging versions into `doctor`; with answer 6 it does not, and `doctor`
   does not show the latest upstream version.
7. **Kept Claude Code cards** turn uncertain once Claude Code stays unreadable
   (the existing stale mark after several failed polls), with the reason
   "Claude Code could not be read for several polls" (`polling.rs`).
8. **An OpenCode 2 database with no server configured** is `unreadable`
   ("~/.local/share/opencode/opencode.db holds OpenCode 2 data, which c9watch
   cannot read yet."). The check opens the database read-only and looks for
   the `session_v2` table.

### The three cases

- **(a) Unknown harmless record types** are counted (`unknownRecordTypes`,
  per type, at most 32 names, then `(other)`; a record with no type is
  `(none)`) and the status is as usual. Test:
  `unknown_record_type_is_counted_and_the_status_is_unchanged` (a Claude Code
  corpus copy with one appended line).
- **(b) Data needed for the status that c9watch cannot read** makes the
  session uncertain: Connecting, no pending tool, no `waitingFor`, no
  notification (the notification gate skips it and keeps the last certain
  status), and `wait` meets neither `done` nor `needs-input` while it lasts.
  `wait --until done` keeps the last certain status across the spell:
  Working, uncertain, then WaitingForInput meets it; a wait started while
  uncertain is met when the status becomes certain and not Working (review
  of M2; test `done_is_met_after_an_uncertain_spell`). Sources: a
  Claude Code stop reason c9watch does not know, or a status-bearing Claude
  Code record that does not parse; a Cursor or Pi message with an unknown
  role; an OpenCode status kind it does not know or a server that stopped
  answering. Only the last status-bearing record counts, and a cut last line
  (no newline yet) is never uncertain. Test:
  `status_not_understood_is_uncertain_and_never_notifies` (the last `end_turn`
  of a Claude Code copy replaced by an unknown stop reason), plus
  `cursor_and_pi_unknown_roles_are_uncertain_but_a_cut_last_line_is_not`
  (extra, not in the plan).
- **Codex has no (b) case.** Unknown Codex events do not change its
  lifecycle (it is driven by the events it knows), so they are case (a). A
  Codex line that is not JSON is counted (`unreadableRecords`) but does not
  make the session uncertain: no Codex record would ever clear it (review of
  M2; test `a_codex_line_that_is_not_json_does_not_make_it_uncertain`).
- **Pi records that say nothing about the turn** are known and neither set
  nor clear uncertainty: messages with the role `bashExecution` (a
  `!command` result) or `custom` (extensions). The entry types `compaction`,
  `branch_summary`, `custom_message`, `label`, `session_info`, `usage` and
  `context_edit` are known too. Test `pi_bash_execution_and_entry_types_are_known`,
  on a record written from Pi's source, not captured
  (`src-tauri/core/tests/fixtures/pi-synthetic/`, outside the corpus).
- **Claude Code's own report wins.** When the status came from Claude Code
  itself (a hook prompt, `claude agents` reporting waiting, or a CLI that
  reports prompts with activity present), the transcript tail is not scanned
  for (b).
- **(c) A source that cannot be read** is listed in
  `diagnostics.unreadableSources` (`provider`, `reason`) and shows no status:
  in `list`, in the GUI poll (failed providers, the OpenCode server error,
  data roots that cannot be listed) and in `doctor` (`unreadable`). Test:
  `unreadable_source_is_not_shown_as_a_status` (the Codex sessions folder of a
  corpus copy replaced by a file; tests run as root, so `chmod 000` cannot
  be used), and `unreadable_claude_source_is_not_shown_as_a_status`: with
  nothing else listed, an unreadable `~/.claude/projects` makes `list` return
  no sessions and the source in `unreadableSources`, not an error (review of
  M2). The GUI poll keeps its own error path, which drives the stale mark.
  An OpenCode 2 database with no server configured is listed in
  `unreadableSources` by `list` as well as by `doctor` (test
  `opencode_2_database_without_a_server_is_an_unreadable_source`).
- The replays copy the corpus to a temp home and change the copy at run time;
  nothing was added under `tests/corpus/`.

### Other choices

- **Field names** differ a little from the plan: `filesScanned` and
  `dataRootState` (`missing`, `readable`, `unreadable`).
- **State order** in `doctor`: `unreadable` beats `notInstalled`, which beats
  `verified`, which beats `unverified`. A harness with data but no binary and
  no version in its records is `unverified`.
- **`doctor` scans** the 20 newest record files per provider: the last 1 MiB
  of each for counts and (b), the first 64 KiB for the record version. The
  live poll scans the last 256 KiB of a Claude Code transcript.
- **`doctor.json` golden:** HOME is the merged corpus homes plus an OpenCode 2
  database built from the corpus SQL; `PATH` holds only fake `claude`
  (2.1.329), `codex` (0.172.0, so one provider is `unverified`) and `pi`
  (1.3.0). Claude Code and Pi are `verified`, Codex and Cursor `unverified`,
  OpenCode `unreadable`.
- **`watch` and `wait`:** a change between certain and uncertain is a
  `status_changed` event.
- **New Tauri command `get_harness_doctor`** (main window only): handler,
  build manifest, `capabilities/default.json`, and the `mainOnly` set of
  `scripts/test-ipc-contract.mjs`. Remote clients and demo mode get `null`, so
  the group and the hint do not show there.
- **An uncertain card has its own Unknown group** (owner, second answers
  below), never the Working column or the Working count.
- **Compatibility page:** `website/src/content/docs/compatibility.md` gains a
  "Verified versions" section. For an agent with no record files (OpenCode)
  the "Records read from" column says "The OpenCode server you connect",
  since c9watch reads only the server; the database is checked, never read
  for a status. The table between
  `<!-- harness-registry:start -->` and `<!-- harness-registry:end -->` is
  rendered from the registry, and `compatibility_page_matches_the_registry`
  fails when they differ (the accuracy-matrix pattern). M1's prose is
  unchanged; two short paragraphs around the table are new.
- **Visual tests:** the IPC mock answers `get_harness_doctor` with a report
  that has nothing to say, so existing Monitor screenshots do not change. The
  About screenshot changes (new group). A new test,
  `harness health › harness hint and an uncertain status`, checks the hint and
  the card and stops before its screenshot until a macOS baseline
  (`monitor-harness-attention.png`) is committed.

### Owner answers, second round (2026-12-04), as built

1. **Unknown group.** An uncertain session leaves the Working group: the
   Monitor shows an "Unknown" group, last, only while at least one session
   is uncertain, so a Monitor without one is unchanged (the Classic visual
   suite passes against the base snapshots). The same holds for the status
   bar (a fourth "UNKNOWN" share and legend item, only when there is one),
   the menu bar popover (an unknown block and a muted dot), the dense board,
   and the macOS widget ("Unknown", counted in none of its totals). `c9watch
   status` gains `uncertain` (the count), omitted when 0, so every existing
   golden is byte-identical; `byStatus` still counts status values, so an
   uncertain session stays under `Connecting`. `status` has no working
   field; no uncertain session is counted as `Working` anywhere. Tests:
   `status_counts_uncertain_sessions_only_when_there_are_some`,
   `an_uncertain_session_is_unknown_and_not_working` (widget),
   `scripts/test-status-buckets.mjs`, `scripts/test-dense-layout.mjs`, and
   the visual test `harness health`.
2. **Cursor is left out of the Monitor hint** through a registry flag
   (`monitorHint: false` with `monitorHintReason`); `doctor` reports
   `monitorHint` per provider. Cursor still shows "Not verified" in Settings
   and in `doctor`. Tests: `cursor_and_opencode_are_left_out_of_the_hint_and_not_verified`,
   `scripts/test-harness-health.mjs`.
3. **When the GUI probes.** Once when the Monitor loads, off the UI thread
   (`spawn_blocking`; the Monitor never waits for it), again when Settings ›
   About & updates opens or Check now is pressed, and otherwise at most every
   6 hours (`DoctorCache`, `APP_REPORT_MAX_AGE`; one check at a time, a
   forced one waits for a running one). A macOS app started from the Finder
   or the Dock gets a short `PATH` (`/usr/bin:/bin:/usr/sbin:/sbin`), so the
   app also looks, after `PATH`, in the folders the Claude Code probe uses
   (`claude_path::candidate_dirs`) and in `~/.opencode/bin`, `~/.bun/bin`,
   `~/.npm-global/bin`, `~/.volta/bin` and `~/.cargo/bin`. `c9watch doctor`
   uses its own `PATH` only. Tests:
   `the_app_cache_runs_the_checks_only_when_asked_or_old`,
   `the_app_looks_in_install_dirs_after_path`.
4. **OpenCode `verifiedVersion` is `""` until M8.** The M2 first-layer check
   accepts an empty string.
5. The round-1 strings below are approved as written.

### New on-screen strings (approved by the owner, 2026-12-04)

Settings › About & updates: "Harnesses"; column heads "Harness", "Installed",
"Verified", "State"; states "Verified", "Not verified", "Cannot read", "Not
installed"; " (preview)" after a label; "—" for no version; "Could not check:
{error}". "Check now" and "Checking…" are existing strings reused.

Monitor hint (one line): "c9watch is not verified with {Codex 0.172.0,
Cursor}: a status may be wrong. See Settings › About & updates." An
unreadable source puts its reason first, in the same line.

Card: "Unknown" / "UNKNOWN" (existing) with the tooltip "Status not
understood: {reason}".

Reasons from the backend (shown in the Settings group, the hint and the
tooltip):
- "{Label} {installed} is installed; c9watch is verified with {range}."
- "The installed version could not be found; c9watch is verified with {range}."
- "No version of {Label} is verified yet."
- "{root} could not be opened." / "{root} is not a folder." / "{root} could
  not be listed."
- "{Label} could not be read."
- "{root} holds OpenCode 2 data, which c9watch cannot read yet."
- "c9watch reads OpenCode through its server, and none is configured."
- "The OpenCode server answered in a form c9watch cannot read. OpenCode 2 is
  not supported yet."
- "The OpenCode server could not be read: {error}."
- "{n} records of a type c9watch does not know. Status is shown as usual."
  (singular "record")
- "{n} records could not be read." (singular "record")
- "{n} sessions have a status c9watch cannot tell." ("1 session has a status
  …")
- uncertain reasons: "the stop reason \"{x}\"", "a Claude Code {kind} record
  c9watch cannot read", "a Cursor message with the role \"{x}\"", "a Pi
  message with the role \"{x}\"", "a record c9watch cannot read", "a status
  OpenCode reported that c9watch does not know", "the OpenCode server stopped
  answering", "Claude Code could not be read for several polls".

### New on-screen strings (second round, awaiting owner approval)

- Monitor group title: "Unknown".
- Status bar legend: "UNKNOWN".
- macOS widget status: "Unknown".
- Tooltip fallback when no reason is known: "Status not understood: unknown
  reason".
- The expanded card's header shows the card's word, "Unknown", with the same
  tooltip (it showed "Connecting").

### Questions for the owner

- **OpenCode is left out of the Monitor hint until M8** (my reading of the
  review of M2, not an owner answer): with no OpenCode version verified, the
  hint would name every installed OpenCode, as it did Cursor. Settings and
  `doctor` still show it, and `list` still names an unreadable OpenCode 2
  database. There is no dismiss control. Keep, or show it?
- A harness left out of the hint is left out entirely, also when its source
  cannot be read (an OpenCode 2 database). Should an unreadable source still
  be named in the hint?

### Merge of M4 (CLI contract v1)

- **`doctor` is a contract v1 output.** It prints `schema: 1` through
  `contract::versioned`, like `list`; the report struct no longer carries
  its own number, and the app's `get_harness_doctor` returns it without
  `schema` (nothing in the UI read it). `docs/schema/doctor.schema.json`
  (same `$id` pattern) is served by `c9watch schema doctor`, listed in
  `docs/cli-contract.md`, and the `doctor.json` golden is validated against
  it (published and closed copies). The golden's bytes did not change.
- **M2's fields are in the schema files as optional properties:**
  `statusCertainty` and `statusCertaintyReason` on the session of `list`,
  `self`, `watch` and `wait`; `diagnostics.unreadableSources` in `list`;
  `uncertain` in `status`. The paragraph of `docs/cli-contract.md` that
  called them planned now says they are printed.
- Exit codes are main's: `wait` with no single match exits 4, and
  `list --status <bad>` is a usage error (2). M2 changed neither.

### Merge of M12 (tree, `wait --children`)

- **`tree.schema.json` names M2's fields** as optional: `statusCertainty`
  and `statusCertaintyReason` on a node's session, and
  `diagnostics.unreadableSources`. Test:
  `m2_fields_are_named_in_the_schema_files` (now with `tree`).
- **`wait --children` treats an uncertain member as not done**, as plain
  `wait --until done` does: the tree is done once every live member session
  is certain and not Working (`TreeSession` reads `statusCertainty`). So the
  printed line never holds an uncertain member, and `wait`'s `treeNode`
  gains no field. Test: `an_uncertain_child_keeps_the_tree_waiting`.
- The app's tree view shows an uncertain session as "Unknown", muted, with
  the card's tooltip (an existing string).

## M3

Dated 2026-12-04.

- **"Last verified version" is `harnessVersion` in each corpus manifest.** It is the version that wrote the record, and the replay test checks it against the record. No second field. To move it forward, replace the record.
- **`latestVersionSource` is a new manifest field.** It names the public source of the latest released version, so the manifest stays the only place that lists a provider. Sources checked from the build container on 2026-12-04: npm `@anthropic-ai/claude-code`, `@openai/codex`, `@earendil-works/pi-coding-agent`, `@opencode/cli`, and the Cursor CLI installer at `https://cursor.com/install`.
- **OpenCode is compared with `@opencode/cli`, not `opencode-ai`.** The record is OpenCode 2.0.15. `opencode-ai` only publishes OpenCode 1 (latest 1.19.6); OpenCode's own installer says OpenCode 2 ships as `@opencode/cli`.
- **Pi is compared with `@earendil-works/pi-coding-agent`.** `@mariozechner/pi-coding-agent` stopped at 0.73.1 and is marked deprecated in favour of it.
- **Cursor's latest version is read from the download URL in the installer script.** Cursor publishes no npm package (`cursor-agent` on npm belongs to someone else). If the script changes shape, the table shows "unknown".
- **Pi and Cursor show "not recorded".** Their records do not say the harness version, so the table cannot say whether they are behind.
- **"How far behind" is a version-part difference, not a count of releases.** The table says `minor +3` or `patch +7`: the first part of the version that differs, and by how much. The roadmap's wording for the owner is "how many versions behind"; this table does not give that number. Counting releases needs the full registry document, which is tens of megabytes for some packages. Left as is on purpose.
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
  (`only a Claude Code session can be stopped; '<key>' is a <Provider> session`).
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

### Answered by the owner

- **OpenCode `list` golden:** stays not made. "A `list` golden for every
  provider" is 4 of 5 until M8; `docs/cli-contract.md` says so.
- **`--envelope` on a `cost` form that prints an object** stays accepted and
  changes nothing; documented as known behaviour.
- **Unknown flags in first position** keep opening the app (macOS
  `-psn_…`); documented as known behaviour.
- **Uncertain status (M2, not implemented here):** an uncertain session is
  `status: "Connecting"` plus additive `statusCertainty: "uncertain"` and
  `statusCertaintyReason`, omitted when certain. The contract says
  `Connecting` is the value for "no confident status" and that these fields
  may accompany it; they are not in the schema files until M2 prints them.

### Merge of M14 (local index)

- **`index status|update|clear` outputs get `schema: 1`** (`cmd_index` wraps
  them with `versioned`), and `docs/schema/index.schema.json` describes the
  four object forms (`{exists: false, path}`, an existing index, the
  update counts with `pruneSkipped`, `{removed, path}`). Its `$defs` are
  named `indexMissing`, `indexStatus`, `indexUpdate`, `indexClear` so they
  do not collide with the shared `status` definition. `index clear` without
  `--yes` is the error object (exit 1).
- **Additive M14 fields in the schemas:** `sourceGone` on `history` entries,
  `cost` records and `cost --session`, and `activity`;
  `cacheWriteTokensUnknown` in the activity `cost`.
- **Goldens:** `index-status-missing`, `index-gone-cost` and
  `index-gone-cost-session` gain the `schema` line only. New:
  `index-status` (`fileBytes` set to 0: it depends on the SQLite build),
  `index-clear`, `index-update` (an empty home, so no count depends on the
  clock against the retention). The goldens `index-gone-<command>` are
  validated against `<command>`'s schema.

### Review fixes

- **`stop <key>` with a key two processes report** (a session open twice:
  `list` collapses them to one row, newest wins, but the key form signalled
  the first raw detected process). Owner's decision: when more than one
  stoppable detected session matches the key, signal none, and the error
  says the key matches N processes, lists the PIDs and says to stop by PID.
  One match behaves as before. Only the CLI's key form (no expected PID) is
  changed; the app's stop passes the card's PID and is unchanged. Test:
  `stop_by_key_refuses_a_key_two_processes_report` (both orders; each PID
  can still be stopped by PID).
- **Versioned `$id`.** Every schema's `$id` is now
  `https://raw.githubusercontent.com/minchenlee/c9watch/main/docs/schema/v1/<cmd>.schema.json`,
  an identifier that names the schema number. The files stay at
  `docs/schema/<cmd>.schema.json` (the roadmap check reads that path) while
  1 is current; when an output gets a new number its v1 file is kept under
  `docs/schema/v1/`. `every_schema_file_is_a_json_schema_with_a_matching_id`
  checks the exact identifier.
- **`self.schema.json` lists its fields** (the `list` session's properties
  and required fields, plus `schema`) instead of `allOf` of the session and
  `{schema}`, so the closed copy can check it. No golden runs `self` (it
  needs a Claude Code parent process); `real_sessions_match_the_self_schema`
  checks the corpus sessions of the four per-provider `list` goldens as
  `self` objects, and the shared-definitions test checks that `self`'s
  fields are `list`'s session plus `schema`.
- **`stop` takes no prefix:** `stop_refuses_unknown_and_malformed_targets`
  now has a prefix of a live key (a prefix-matching mutant survived before).
- **Written down as known behaviour** (contract and here): `--pretty` alone
  is a usage error in the desktop build (exit 2; it used to open the app;
  the owner keeps it, document only); `help` prints the help; `--pretty`
  has no effect on `watch` and `wait`. The routing cases are in
  `the_app_opens_only_without_a_command`.

### Owner decisions before v1 is frozen (2026-12-04)

- **`wait`: "no single live session matches" exits `4`** (was `2` up to
  v0.12.0, the same as a usage error). `0` met, `1` error, `2` usage error
  (clap), `3` stopped before `needs-input`, `124` timeout stay. `4` was
  unused: the CLI's only exit codes are `watch::EXIT_*`, `1` from the error
  path and clap's `0`/`2`. The stderr JSON is unchanged. A deliberate
  change, marked breaking in the CHANGELOG; the exit-code table for every
  command is in `docs/cli-contract.md`. Updated: `watch::EXIT_NOT_FOUND`,
  the golden `wait-missing.json` (`exit` 2 → 4), `example_wait_script_runs`
  (the script's missing-session exit, 2 → 4), `scripts/examples/wait-for-turn.sh`,
  `docs/cli.md`, `docs/cli-events.md` (table and shell example), the skill,
  and the `wait`/`error` schema descriptions. Not changed: the CHANGELOG
  entry for v0.12.0 and its copy in `website/src/content/docs/changelog.md`
  (history: "an unknown session exits 2" was true then). The M12 branch
  (`wait --children`) uses 4 as well.
- **`list --status <value>` with a value that is not one of the four is a
  usage error** (exit 2, clap's text naming the four values), matched
  case-insensitively as before (`parse_status_filter`). Reading of the
  owner's words: "an error instead of a silent empty list"; a usage error
  is the code for a bad argument value, so `2`, not `1`. `list` is the only
  command with `--status` (`watch` and `status` have none). Tests:
  `list_status_takes_only_the_four_values` (each value in four letter
  cases, five bad values); golden `list-status-unknown.json`
  (`--status NeedsPermission`: exit 2, the message). `list-status-none`
  still means a valid status no live session has (`Working`; the stand-in
  session is `Connecting`), exit 0 and an empty list, unchanged.
- `docs/cli.md` lists `index` among the names `schema` takes.

## M5

2026-12-04. Docs and one manual-dispatch workflow. No change to the CLI,
the installers or the Homebrew tap.

- **Merge order: M5 goes in after M1 (PR 270).** M1 is merged, so the
  Claude Code guide's `curl` of `skills/c9watch-cli/SKILL.md` from `main`
  gets the post-M1 skill.
- **One guide per harness in `docs/agent-guides/`, with one structure:**
  install the CLI, how the user adds the guide to the harness, then a
  block of instructions for the agent. The block is the same text in all
  four except the provider name in examples, a table of what works for
  that harness, and how the agent finds its own session. Claude Code keeps
  the existing skill as its native form; its guide points at it and does
  not replace it.
- **How each guide is added (always by the user, never by an installer):**
  Codex `~/.codex/AGENTS.md` (or `AGENTS.override.md`) or the project
  `AGENTS.md`; Cursor `.cursor/rules/c9watch.mdc` or the project
  `AGENTS.md`; Pi `~/.pi/agent/AGENTS.md`, the project `AGENTS.md`, or a
  skill in `~/.pi/agent/skills/`. Read from the harnesses' docs on
  2026-12-04.
- **Cursor is now Grok Build.** On 2026-12-04, cursor.com said "Cursor is
  now Grok Build" (announcement on grok.com dated 30 Nov 2026: the Cursor
  app becomes the Grok Build desktop app, the Grok Build TUI `grok` its
  terminal product, and automations calling `agent` keep working). The
  Cursor docs URLs (`cursor.com/docs/context/rules`,
  `cursor.com/docs/cli/using`) redirect to docs.grok.com, which documents
  Grok Build's Agents Window and TUI, not the Cursor Agent CLI. The Cursor
  guide takes only the `.cursor/rules/*.mdc` front matter and the root
  `AGENTS.md` from that page, and says that whether the Cursor Agent CLI
  reads either is not confirmed. **Unknown:** whether Grok Build or `grok`
  still writes `~/.cursor/projects/*/agent-transcripts`, which c9watch's
  Cursor detection reads. If it does not, c9watch stops seeing these
  sessions; this needs checking against a current install (M8 or later).
- **"Finding your own session" for Codex, Cursor and Pi** gives
  `list --provider <p> --project "$PWD"` as a way to narrow the list. The
  guides say that `--project` is a substring match (run it from the folder
  the session started in), that one match is not proof, and not to `wait`
  on a session that may be the agent's own. No harness-specific session id
  variable is documented because none was verified.
- **Linux requirements in the guides** are read from the published v0.12.0
  tarballs with `readelf -d` / `readelf -V`: both builds need OpenSSL 3
  (`libssl.so.3`, `libcrypto.so.3`); the aarch64 build requires
  `GLIBC_2.39`. The x86_64 build references `GLIBC_2.39` only as a weak
  version (its hard minimum read from the binary is 2.34, not run-tested),
  so the guides name glibc 2.39 for arm64 only.
- **`.github/workflows/cli-install-arm64.yml`** runs the published
  `install-cli.sh` on `ubuntu-24.04-arm` and then `c9watch list`. It tests
  whatever release is latest when it is dispatched. It runs only on manual
  dispatch, needs no secrets and checks out nothing. A `workflow_dispatch`
  workflow can be started only once the file is on the default branch.
  Delete the file after the one run if it is not wanted.
- **The cask change is not made.** Changing `minchenlee/homebrew-tap` is a
  hard stop. The proposed stanza is
  `binary "#{appdir}/c9watch.app/Contents/MacOS/c9watch"`, given to the
  owner in the M5 report.
- **Finding for the owner, not fixed in M5: the app binary on PATH opens
  the GUI for anything it does not know.** `src-tauri/src/main.rs` routes
  to the CLI only when the first argument is a known subcommand, a
  reserved engine command, `-h`/`--help` or `-V`/`--version`. Once the cask
  links `Contents/MacOS/c9watch`, a bare `c9watch`, a typo such as
  `c9watch lsit`, or `c9watch --pretty list` (a global flag first; the
  skill says `--pretty` works "on any command") opens the app instead of
  printing an error. The CLI-only build from `install-cli.sh` does not have
  this problem. M4 covers unknown subcommands exiting non-zero.
- **`SKILLS.md` links the new guides.**
- **`--provider` is marked as needing v0.13.0.** Found by the owner on a Mac
  (2026-12-04): the guides install the latest release, v0.12.0, which
  rejects `--provider` (exit 2); the flag is on `main` only. Each guide now
  says so and gives the v0.12.0 form (`list --project "$PWD" --compact`,
  then keep the entries of the wanted `provider`). Remove the note once
  v0.13.0 is released. The guides were first checked with a CLI built from
  the branch, not with the release; that is why this was missed.
- **`wait` "met at once" reworded.** The owner measured about 7.5 s for the
  first check with 24 sessions; a `--timeout` shorter than that exits 124
  before any check. The guides now say "at the first check" and warn about
  short timeouts.
- **`wait` exit code after M4.** The guides now give `4` for "no single live session matches", with `2` noted for v0.12.0 (M4 gave this case its own code; owner decision, 2026-12-04).
- **The cask line, given by the owner (2026-12-04).** `binary "#{appdir}/c9watch.app/Contents/MacOS/c9watch"`. The owner adds it to `minchenlee/homebrew-tap` with the release that carries M4 (CLI contract v1), not before: until then the installed app does not have the M4 entry rule, so a user would not get a working `c9watch` on PATH from it. M5's box is ticked after that; the guides do not depend on it.

## M6

- **Skipped for now (owner, 2026-12-04).** The macOS widget release work and the two old PRs (#154, #152) are not started; the owner said to pass over M6. It stays unticked and is not a blocker for the other milestones.

## M7

Dated 2026-12-04. The provider adapter contract. How to add a provider,
with the files it touches: `docs/adding-a-provider.md`.

### Design

- **`SessionProvider` stays a closed enum.** The adapters are keyed by
  it, and its wire keys, labels and filter bits stay where they were
  (`session/source.rs`). A provider registered at run time, or a string
  key, would change every JSON output and the `--provider` parsing.
  Since M7 the enum's own `as_key` and `label` are the only exhaustive
  matches on it in the core crate (checked by adding a sixth variant in
  a scratch copy, and by the test-only `Fake` variant, which needs arms
  only there). The first pass claimed this for the whole code, wrongly:
  the GUI crate's macOS-only `macos_widget::provider_label` was a third
  exhaustive match, which a Linux build does not compile. It now reads
  `adapters::badge_label`, the harness label in capitals (the same five
  strings, tested). The widget's Swift `Theme.providerColor` switches on
  that label with a default colour, so it needs no edit; a node test
  checks that it colours only real badge labels. The other
  `#[cfg(target_os = "macos")]` blocks hold no per-provider list.
- **The adapters live in `src-tauri/core/src/session/adapters/`**: one
  file per provider, or a folder for the larger ones (`claude_code/`,
  `codex/`). `mod.rs` holds the trait (`ProviderAdapter`), the
  capabilities (`Capabilities`, `DataSource`) and the registry. The
  registry is a static list in display order, not a plugin mechanism.
- **Harness data stays in `harness/registry.json` (M2).** It holds the
  label, binaries, version probe, data root, record files, known record
  types and corpus folder. An adapter reads it through `harness()`.
  Tests pin the adapter list to the registry and to
  `SessionProvider::ALL`, in the same order
  (`adapters_follow_the_harness_registry`). They also pin `Files` in
  `data_sources` to `recordFiles` being set
  (`data_sources_match_the_harness_registry`). The local index's source
  folder and the daily version check's provider list and labels now
  come from the registry too.
- **Every capability is optional.** The defaults are "not supported", so
  a provider with only supplied rows and a card works, such as the
  `Reported` pseudo-provider from PR #281 (no transcript, no
  conversation, Open/Stop/Rename off). `open`, `subagents`,
  `waiting_signal` and `hooks` are declared, but no code reads them yet.
  Every capability of every provider is written out in
  `every_capability_is_pinned`. A session's own `canOpen`, `canStop`
  and `canRename` still decide its buttons.
- **One provider is `primary`: Claude Code.** It is the poll's swappable
  backend (CLI or legacy). On success its diagnostics are the list's;
  on failure the others become the fallback, and in the app the last
  Claude Code cards are kept and later marked stale. Stop, rename, open,
  hooks and c9watch's own names and titles belong to it alone (tested).
  `polling.rs` asks the registry for the primary provider instead of
  naming Claude Code. The uncertain reason is built from its label, so
  the text is unchanged.
- **Detection has two methods.** `detect_checked` serves a command (CLI,
  web): an `Err` names an unreadable source (M2 case c).
  `detect_polled` serves the app's poll: `None` is a provider that did
  not answer. They match the two paths that existed before:
  `*_checked` versus the plain `detect_*` of `ProviderSourceOwners`.
  Folding them into one would change what the poll reports for a source
  that cannot start. `polled_error` carries OpenCode's cached read
  error.
- **The merge rules did not change.** `state::merge_detections` merges
  any number of providers:
  - On primary success, the sessions come in display order.
  - On primary failure, the sessions of detectors without diagnostics
    come first (OpenCode's did). The first diagnostics win, and a later
    one applies while `claude_processes_found` is 0.
  - `merge_provider_results` stays, test-only, as a wrapper, so the
    state tests did not change.
- **A detected session whose provider summary is missing is still read
  as a Claude Code transcript**, as before M7. The Codex, Cursor, Pi
  and OpenCode adapters fall back to `enrich_claude_transcript`.
- **c9watch's own names and titles are read lazily.** `EnrichContext`
  loads them once per pass, only when an adapter with `c9watch_titles`
  asks. Before M7 they were read whenever a Claude Code session was
  present, and only Claude Code used them, so the output is the same.
- **The M13 activity extraction moved into the adapters.**
  `claude_activity.rs` and `codex_activity.rs` became
  `adapters/claude_code/activity.rs` and `adapters/codex/activity.rs`.
  `c9watch activity` lists `activity_providers()`, the providers with
  the `activity` capability, and the "not supported" text joins their
  labels: the same text as before.
- **The M2 record rules moved into the adapters.** Each adapter now
  supplies `record_type_name`, `observe_status_record` and
  `unreadable_record_is_uncertain`. The rules moved verbatim.
- **The alert rules and `stop` read the capabilities.** The alert rules
  use `record_times`, `cost` and `error_marker`; `stop` uses the `stop`
  capability. They give the same answer for every provider (tested
  before the change).
- **The three files the M7 check counts were kept, not renamed**:
  `enrichment.rs`, `conversation.rs` and `polling.rs`. The check's paths
  are unchanged. Counts of `SessionProvider::` (occurrences, `git grep -o`
  over `*.rs`; the first pass's figures were miscounted and are replaced
  here):
  - The three files: 0 (from 83 at the start of the work; the roadmap
    counted 71 when it was written).
  - The whole repo: 395 at the end of the review fixes; 455 on
    `origin/main` (af5d940) and 392 after the first pass (13d3504). The
    rise since the first pass is test code: the fake provider and the
    capability tables.
  - The adapter folder: 94.
  - Outside the adapter folder, in code that is not a test: 25. Of
    these, 11 are `from_key`, `parse_key` or `label` used as functions
    (no provider named); 10 are in the providers' own readers
    (`detector_cli.rs`, `codex.rs`, `cursor.rs`, `pi.rs`,
    `opencode.rs`); 2 are the Memory tab (`memory.rs`: Claude Code and
    Codex memory files); 1 is `c9watch self` (it finds the calling
    Claude Code process); 1 is the legacy default provider of
    `DetectedSession::with_legacy_defaults`. `docs/adding-a-provider.md`
    ("Where generic code still names one product") lists them.
  No alias, glob import or macro hides the enum. Tests that compared
  providers moved with the code they test:
  - The Claude Code card tests went to `adapters/claude_code/enrich.rs`.
  - The cross-provider card tests went to `adapters/card_tests.rs`.
  - The provider-filter tests went to `adapters/detection_tests.rs`.
  - The synthetic Cursor enrichment test went to `adapters/cursor.rs`.
- **The fake provider test** (`adapters/fake_provider_tests.rs`)
  registers Claude Code plus `SessionProvider::Fake`, a variant that
  exists only under `#[cfg(test)]` (not in `ALL`, `ProviderFilter::ALL`
  or the live registries; `from_key` knows it in tests). The first pass
  borrowed the `Pi` slot; the review asked for a real variant. The fake
  has its own synthetic harness entry (two data roots) and is reached
  through the registry in use for detection and supplied rows, the
  payload slot, cards, the conversation, History, deep search, cost,
  the local index and its gone sweep across both roots, the badge
  label, the alert rules, record health, stop and unreadable sources. A
  Reports-only variant gets cards without detection; with History and
  Cost off, the generic code does not ask it.

### Review fixes (second pass)

The review found no behaviour difference but parts of the contract that
a new provider would still have had to edit generic code for. Fixed on
the same branch, after merging `origin/main` (#282):

- **History, deep search, cost and the local index** go through adapter
  methods (`history`, `search`, `cost_records`, `index_sessions`,
  `stored_id`, `old_stored_cost_lacks_cache_writes`). The generic code
  loops over the adapters with the `history` or `cost` capability; one
  that says no is not asked. The per-provider bodies moved unchanged:
  the index collectors into the adapters; the History, search and cost
  readers stayed where their tests are and are called from the
  adapters. `cost --session <p>:<id>` scopes providers with record files
  (the same set: all but OpenCode).
- **A payload slot**: `DetectedSession::payload` holds a provider's own
  detection data (`ProviderPayload`, `Arc<dyn Any>`, read back by type,
  never serialised). The four existing `*_summary` fields stay: moving
  them is churn with no behaviour change. `owners.rs` keeps its typed
  slots: a generic slot map would be cheap to add but only matters for
  a provider whose source keeps state shared between the poll and the
  commands, so the guide lists the file as conditional instead.
- **Supplied sessions**: `supplied_sessions` gives rows with no process
  and no detection pass. `detect_providers_with` and
  `DetectorState::detect` ask every registered provider in the filter,
  detected or not, and the rows are enriched like detected ones. Every
  shipped adapter supplies none.
- **More than one data root**: `dataRoot` and `recordFiles` take one
  string or a list (`harness::OneOrMany`). One value writes back as a
  string, so `registry.json` is unchanged, and the doctor and
  compatibility outputs for one root are byte-identical (the `doctor`
  golden and the compatibility page test pass unchanged). With several
  roots: every pattern is looked for under every root, a root that
  cannot be read wins in the root check, and the shown root and the
  compatibility page join the roots with ", ". `Capabilities::data_source`
  became `data_sources`, a list.
- **Remaining provider names**, each moved behind a capability or an
  adapter method: the stop refusal and rename (`stop`, `rename`),
  `tasks` and `taskProgress` (a new `tasks` capability and method),
  `--full` first prompts (`full_first_prompt`), `tree` and `wait
  --children` (a new `subagent_calls` capability and method: the
  existing `subagents` capability is also on for Codex, Cursor and
  OpenCode, whose children are sessions, so it could not decide where
  Agent calls hang without changing the shared tree cases), session
  references (`reference_ids`, `is_full_session_reference`), and
  OpenCode's detection reason, OpenCode 2 root check and doctor checks
  (`detection_failure_reason`, `readable_root_problem`,
  `doctor_checks`). The refusal texts are unchanged and still name
  Claude Code, the one provider with `stop` and `tasks`.
- **The registry in use** reaches the shared reads that went to the
  live registry: `EnrichContext` (c9watch titles), `AlertRule::supports_in`,
  `actions::is_stoppable_in`, record health with an adapter (its harness
  entry's known record types), `harness::unreadable_sources_with`, and
  `DetectorState` (`with_registry` in tests). The live entry points
  pass the live registry.
- **Capabilities pinned**: `every_capability_is_pinned` writes out every
  flag of every provider (a new field does not compile until listed);
  `descriptive_capabilities_have_their_reasons` pins the ones no code
  reads yet with why. Flipping Pi's `history`, `subagents` or
  `waiting_signal` now fails (checked).
- **Test double**: the provider-filter tests' `Recording` returns
  OpenCode's sessions without diagnostics, as the real adapter does.
- **Stale paths**: the corpus README, `activity.replayTest` in
  `claude-code/manifest.json` (line 37) and `activity.basis` in
  `codex/manifest.json` (line 36) named the activity replay tests'
  modules from before the move. Only those strings changed.
- **Frontend lists pinned**: `scripts/test-provider-registry.mjs` (in
  CI's node line) checks `provider.ts`, `types.ts`, `session-tree.ts`,
  `session-utils.ts` and the widget's `Theme.providerColor` against
  `registry.json`, order and membership. The four frontend copies stay:
  the modules are loaded alone as data URLs by other node tests and
  keep no runtime imports.
- **Tests made to read the registry** instead of listing five
  providers, so a sixth needs no edit there: the doctor corpus test's
  provider count, the failed-detection test's answering providers,
  `provider_all_lists_every_serde_variant` (which allows the test-only
  variant after `ALL`), and the shared tree check now asks the
  `subagent_calls` capability.

### Tests changed (first pass; assertions unchanged)

- `ProviderDetectors` is now one method, `detect(provider)`, instead of
  one method per provider. Its test doubles were rewritten to match:
  `Recording`, `Empty` and `Failing` in the provider-filter tests, and
  `CodexAt` and `ClaudeAt` in `health_replay.rs`. Their assertions did
  not change.
- In `polling.rs`, the retention tests build their cards with `kept()`
  (the primary provider) and `other()` (the first provider that is not
  primary, Codex). The `stale_providers` JSON test uses the primary
  provider. The session keys and JSON they assert (`claudeCode:a`,
  `codex:b`, `["claudeCode"]`) did not change.
- No golden, corpus file or schema file changed.

### The M9 file count

`docs/adding-a-provider.md` lists **16 files** for a new file-based
provider (re-counted after the review fixes by adding a sixth provider
to a scratch copy; the tests that failed are listed in the guide):
- 5 Rust: `source.rs`, `registry.json`, the adapter, `adapters/mod.rs`,
  and the `--help` about line.
- 4 fixed data: the corpus manifest and record, `list-<p>.json`,
  `doctor.json`.
- 3 docs: the accuracy matrix doc and its Rust table, the compatibility
  page.
- 4 frontend: `types.ts`, `provider.ts`, `session-tree.ts`,
  `session-utils.ts`.

The first 12 meet the M9 target. The frontend keeps its own provider
lists, and two of those modules are loaded alone by node tests, so they
cannot import one list. M7 changes no frontend code.

### Open for the owner

- **The M9 target of 12 files.** It is reachable only if the frontend
  stops keeping its own provider lists. Two ways:
  - The backend sends each provider's labels.
  - The node test loader resolves imports between `src/lib` modules.

  The alternative is to count the M9 PR without generated docs and
  goldens. Doing nothing (the choice that changes least) leaves M9 at
  16.
- **Declared-only capabilities.** `open`, `subagents`,
  `waiting_signal` and `hooks` are not read by code yet. The UI could
  hide a provider's Open button from `open` once a provider like
  `Reported` arrives. M7 left the buttons on the per-session flags.
- **Refusal wording.** The `stop` and `tasks` refusals read the
  capabilities but still say "Claude Code" (the `stop-not-claude-code`
  golden pins one). A second provider with `stop` or `tasks` needs new
  wording, which changes that golden.
- **Output fields named for one provider.** `codexTitle` and
  `cursorTitle` (History and session JSON) are contract fields. A new
  provider's harness title uses `customTitle` or `aiTitle`, or needs a
  new field.
- **M8's sweep of a database source.** The local index marks a source
  gone only when its provider's data roots can be listed; a root that
  is a file (OpenCode's database) cannot. M8 needs an adapter method
  for "is this source gone", or a rule for file roots. (Resolved in M8:
  the adapter method `source_state`; see M8.)
- **`DoctorEnv.opencode_server`** is the one provider-named field of the
  doctor's environment. A second provider with a server check adds a
  field there (`harness/doctor.rs`), or the field becomes a map.

## M8

Dated 2026-12-04. OpenCode with no configuration, read from its own
database, and formally supported (owner decision 6).

### What OpenCode 2 writes (read from its source)

Read from OpenCode's public source at tag `v2.0.15`
(`github.com/anomalyco/opencode`, commit `6f3639d`), the version that
wrote the corpus sample. Not observed on a running OpenCode.

- `session_v2.time_suspended` is OpenCode's execution claim (the column
  name is historical; `packages/core/src/session/store.ts` `claim` and
  `release`). It is written in the same transaction as the "execution
  started" event and cleared by the turn's terminal event
  (`session/execution.ts`). A claim with no live process is a turn
  whose process died; OpenCode resumes it at its next start
  (`session/execution/restart.ts`).
- `time_idle` and `idle_outcome` (`succeeded`, `failed`,
  `interrupted`) are written by the terminal event
  (`session/projector.ts` `projectIdle`).
- `parent_id` links a child session to its parent (`session/sql.ts`).
- Nothing is written to a session while a tool runs: a running tool's
  progress is kept in memory (`session/runner/publish-llm-event.ts`
  `progress`), and the message is written when the tool is called and
  when it ends (`session/message-updater.ts`). The shell tool stops a
  foreground command after 2 minutes unless the model sets another
  timeout, or none (`tool/plugin/shell.ts`, `DEFAULT_TIMEOUT_MS`).
  `session_v2.time_updated` is not bumped by message writes; message
  rows have their own `time_updated`.
- A pending permission request is kept in memory only:
  `permission.asked` is an ephemeral event
  (`packages/schema/src/permission.ts`), and `permission.ts` keeps a
  `Map` of pending requests. The database has no waiting signal.

### Design

- **Reader:** `src-tauri/core/src/session/opencode_db.rs`. The database
  is the registry's `dataRoot` (`$XDG_DATA_HOME/opencode/opencode.db`,
  else `~/.local/share/...`). Opened with `SQLITE_OPEN_READ_ONLY` and a
  200 ms busy timeout. Conversation text is read when asked (`view`, the
  expanded card) and never stored. The card's latest message is
  extracted by SQLite (`json_extract`), newest message first, stopping
  at the first with text, and kept for the card only.
- **What is touched (corrected after review):** OpenCode keeps its
  database in WAL mode. SQLite opening a WAL database whose `-wal` and
  `-shm` files are missing creates both, and a read-only connection
  cannot remove them. So (1) every reader except `doctor` (detection,
  the poll, `view`, references, the index sweep's `source_state`) opens
  the database only while an `opencode` process runs (or the process
  table cannot be read); with none it is not opened at all; (2) no
  reader opens it when that would create a file: the 100-byte header
  says WAL mode (bytes 18 and 19 are 2) and either side file is
  missing. `doctor` follows (2), and since the Mac acceptance of
  2026-12-05 also (1) for a WAL-mode database: with OpenCode closed but
  its side files left behind, SQLite's first connection rebuilt the
  `-shm` index and changed its mtime (seen on the owner's Mac; test
  `doctor_leaves_leftover_side_files_alone_while_opencode_is_closed`).
  A database in another journal mode is read either way (reading it
  writes nothing). When not read, `doctor` says
  `c9watch reads <path> only while OpenCode is running.` (code
  `openCodeDatabaseNotChecked`). With OpenCode running, SQLite uses the
  `-shm` shared-memory file as for any reader; no file is created, and
  `opencode.db` and `-wal` are not written. Also since then, the version
  in the database wins over the first `opencode` on `PATH` (another
  install, such as Homebrew's OpenCode 1 next to `~/.opencode/bin`'s 2),
  and `doctor` names both (code `openCodeBinaryDiffers`). `immutable=1` is not used. Tests:
  `with_no_opencode_running_a_wal_database_is_left_byte_for_byte`,
  `with_opencode_running_a_wal_database_gets_no_new_file`,
  `reading_a_rollback_journal_database_writes_nothing`,
  `doctor_does_not_open_a_closed_wal_database`. Known edge: if OpenCode
  closes the database while c9watch reads it, OpenCode (not the last
  connection) leaves its side files in place; c9watch does not delete
  them.
- **Status:** a claim (`time_suspended` set) is `Working`; no claim is
  `WaitingForInput`. An `idle_outcome` other than the three known
  values is M2 case (b): `Connecting` with `statusCertainty:
  "uncertain"` and the existing reason "a status OpenCode reported that
  c9watch does not know". A child session is a subagent with
  `parentThreadId` set to its parent.
- **Liveness:** a process probe for `opencode` (process name `opencode`
  or `opencode-*`, or `node`/`bun` with an `opencode` argv; the Pi
  probe's scan reused). No `opencode` process: no OpenCode session is
  listed. A claim counts only while an `opencode` process runs that
  started before the session's last write (10 s grace, the Pi rule).
  When the process table cannot be read, claims are trusted and idle
  sessions are listed by freshness, as Pi does.
- **A claim with no write for 10 minutes is uncertain (after review):**
  OpenCode's TUI starts a shared `opencode serve` that outlives it, and
  a standalone OpenCode that dies mid-turn leaves its claim; the start
  time rule cannot tell it from a live turn while any `opencode` runs.
  So a claim with no write to the session (its row, its messages) or to
  its child sessions (one level: their rows and messages; a parent is
  not written while its subagent works) for more than 10 minutes
  (`STALE_CLAIM_MS`) is M2 case (b): `Connecting`, `statusCertainty:
  "uncertain"`, reason "OpenCode has written nothing for this turn in
  over 10 minutes". Why 10 minutes: nothing is written while a tool
  runs, and the shell tool's default timeout is 2 minutes; 10 minutes
  is five default timeouts. A command the model gives a longer timeout,
  or a permission wait, turns uncertain after 10 minutes (not a wrong
  confident status). Test
  `a_claim_with_no_write_for_too_long_is_uncertain` (both sides of the
  bound, and a parent kept Working by its child's write).
- **Freshness:** a finished session is listed for 30 minutes after its
  last write (the HTTP reader's window). The last write is the latest of
  the session's `time_updated`, `time_idle`, `time_suspended` and its
  messages' `time_updated`. At most 512 sessions per pass, newest first.
- **The server path stays.** When the user has set a server (Settings ›
  Integration or `C9WATCH_OPENCODE_URL`), that server is read instead,
  exactly as before M8: detection, `view`, references and `doctor`.
  With none set, the database is read. The two are not merged.
- **Shared source:** the reader and its probe live in
  `ProviderSourceOwners` (`opencode_db`), like Codex, Cursor and Pi, so
  the app's poll and the commands use one probe.
  `ProviderAdapter::polled_error` now takes the owners the poll uses
  (it read the global owners before the review).
- **A failed read in the app's poll (after review):** the poll keeps
  the last cards, marked stale (source health `stale`), names the
  database in `unreadableSources`, and after 3 failed polls in a row
  shows their status as uncertain ("the OpenCode database could not be
  read for several polls"), as the server path does when its server
  stops answering. Before, a lock made the cards vanish for that poll.
  The kept status is never notified on; a Working → idle change across
  a lock still notifies once the database reads again (the transition
  map keeps the last status). `list` and the other commands still show
  no OpenCode status on a failed read. Tests
  `the_poll_keeps_the_last_cards_while_the_database_is_locked`, and the
  poll path in
  `opencode_record_is_the_same_session_in_list_and_the_monitor`.
- **One open per poll (after review):** OpenCode no longer implements
  `readable_root_problem`; detection reports the database's problems,
  and every caller of the root check runs OpenCode's detection. The
  card's latest text is extracted inside SQLite and the search stops at
  the newest message with text (it copied up to 8 whole messages per
  session into Rust and parsed them). Measured once (release build, 20
  sessions of 8 assistant messages, each with 1.5 MB of tool output and
  a short reply): before, 118 ms and 240 MB of message bodies copied
  into Rust per pass; after, 71 ms and at most 800 characters per
  session (SQLite still parses the newest message). Test
  `the_latest_text_is_the_newest_message_with_text`.
- **Capabilities:** `data_sources` is `[Database, Server]`. Everything
  else is unchanged: `detection`, `conversation`, `subagents`.
  `record_times`, `error_marker` and `cost` stay off, so no alert rule
  applies to OpenCode yet (see Open for the owner).
- **Card fields:** `surface` is `unknown` (the database does not say
  which OpenCode client ran the session). `sessionName` and
  `firstPrompt` are the session title, as on the server path.
- **Case (c):** a database a writer keeps locked past the busy timeout,
  a `session_v2` or `session_message` table without a column the reader
  needs, a value of another type in a `session_v2` row a pass reads
  (checked with `typeof` on those rows only, after review pass 2), or a
  file that does not open, is an unreadable source in `list`, the app's
  poll and `doctor`, with a reason; no OpenCode status is shown. With no
  `opencode` running only `doctor` checks it. `view` names the problem,
  and a session reference that matches nothing names a read failure (not
  OpenCode not running, after review pass 2) after the "No
  session found" text, which now lists the providers searched from the
  registry ("across Claude Code, Codex, Cursor, Pi and OpenCode"; it
  said "across Claude Code, Codex, and Cursor"). An
  OpenCode 1 database (no `session_v2`) with no server: no sessions, and
  `doctor` keeps "c9watch reads OpenCode through its server, and none
  is configured." Tests:
  `opencode_database_with_an_unknown_layout_is_an_unreadable_source`,
  `a_locked_opencode_database_is_an_unreadable_source`,
  `an_opencode_database_that_cannot_be_read_is_unreadable`,
  `a_locked_database_is_locked_not_empty`.
- **M2 owner decision 8 is replaced:** an OpenCode 2 database with no
  server set is read, not unreadable. The reason code
  `openCode2WithoutServer` and its sentence are no longer printed
  (`doctor.schema.json`'s description says so). New codes:
  `openCodeDatabaseLocked`, `openCodeDatabaseUnknown`.
- **`doctor`:** the installed version comes from `opencode --version`,
  else from the `version` column of the newest session
  (`installedVersionSource: "record"`). With a server set, the server's
  version is not compared with the verified version (that was checked
  against the database): OpenCode is `unverified` with "c9watch is
  verified with OpenCode 2.0.x read from its database; the OpenCode
  server you set is not verified." (`DoctorChecks::not_verified`).
- **Registry:** OpenCode is `support: "supported"`, `verifiedVersion:
  "2.0.15"` (the corpus manifest's `harnessVersion`, as for the other
  providers; the real sample replays to its status; the reason text says
  the sample is idle only), `verifiedLine: "minor"` (OpenCode runs
  database migrations; a minor release can change the layout), and
  `monitorHint` off, as before M8, until the owner decides (see Open for
  the owner).
- **M7's open item (gone sweep of a file root)** is resolved with an
  adapter method, `ProviderAdapter::source_state(path, session_id)`.
  The default checks the file, as before. OpenCode answers for the
  session's row: missing database or missing row is gone; a database
  that cannot be read (locked, unknown layout) is unknown and decides
  nothing. The sweep and the read path (`read::source_is_missing`) both
  ask the adapter. Test
  `a_database_source_is_gone_when_its_row_is_gone`. OpenCode itself
  has no `history` or `index_sessions` yet, so no OpenCode row is
  indexed today; the method is ready for it.
- **Accuracy matrix:** an OpenCode row. Working, idle, killed and
  subagent are ✅. Waiting is a gap (❌, ignored test): no signal in the
  database. Pid reuse is ⚠️ (heuristic): (a) a terminal window that
  outlives its crashed server keeps the dead turn Working; (b) a turn a
  new OpenCode resumes at start is hidden until its first write. The
  cells use synthetic rows on the sample's DDL.
- **Monitor path:** `opencode_record_is_the_same_session_in_list_and_the_monitor`
  runs the corpus database through the commands' detection and through
  `DetectorState::detect` (the app's poll) with the same owners, and
  compares id, status and project.

### Review pass 2

- **A message of any shape costs only the card's text (finding 1):**
  `latest_text` reaches every JSON function through a `CASE` that has
  checked the value's type first (SQLite evaluates a `CASE` in order,
  not the terms of an `AND`): a user message's `text` must be a string,
  an assistant message's `content` an array, and only its object parts
  with a string `type` of `text` and a string `text` count. Any other
  error there gives the card no text and never fails the read; a lock
  still fails it. Test `a_message_of_any_shape_never_fails_the_read`
  (string, object, array of strings, mixed array, null, number, deeply
  nested, missing `content`, a top-level array and string, a user
  message whose `text` is an object; each as its own session and as the
  newest message over a good one).
- **Symbolic links (finding 2):** the database path is resolved once
  (`std::fs::canonicalize`) and the side-file check and the open both
  use the real file, where SQLite keeps `-wal` and `-shm`. Before, a
  link to the database was never read when OpenCode ran, and stray side
  files next to a link (none at the real file) let it be opened and
  create files. A dangling link is no database. With no `opencode`
  running the check follows links. Test
  `a_symlinked_database_is_checked_at_its_real_file` (link to the file,
  link to a parent folder, stray side files next to the link, dangling
  link).
- **Type check on the rows read (finding 6):** the layout check no
  longer scans every `session_v2` row; the rows a pass reads are
  checked (`read_rows`), and `doctor` runs that read too. An odd value
  in an archived or old row no longer hides the other sessions. Test
  `an_odd_row_that_is_not_read_costs_nothing`.
- **Not running is not a read failure (finding 7):** a reference that
  matches nothing while no `opencode` runs gets the plain "No session
  found" text, with no OpenCode reason. Test
  `a_reference_while_opencode_is_not_running_is_no_error`.
- **Matrix note (finding 8):** the OpenCode Working cell is "✅ Working
  (note)": a tool run or permission wait with no write for over 10
  minutes shows uncertain. The matrix gained a `note` kind of cell and a
  Notes section. Test
  `opencode_long_turn_note_matches_the_stale_claim_limit` keeps the note
  in step with `STALE_CLAIM_MS`.
- **Known, not changed:** (finding 4) while the database stays
  unreadable the poll keeps its last cards with no expiry: they show
  stale, then after 3 failed polls uncertain ("the OpenCode database
  could not be read for several polls"), until a read succeeds; a
  session that ended meanwhile then drops. (Finding 5) only one level of
  child sessions counts toward a parent's last write: a grandchild's
  work alone turns the root uncertain after 10 minutes; that is the
  conservative side (uncertain, not a wrong Working or idle).
- **`watch`/`wait` during a lock (finding 3):** not fixed; see Open for
  the owner.

### Corpus, goldens and fixtures

- `opencode.sql` is unchanged. `opencode/manifest.json` changed:
  `expectedStatus` `WaitingForInput` (with its basis), `statusReplay`
  removed, `replayTests` names the new replay test
  (`opencode_record_replays_to_the_expected_status`, which replaces
  `opencode_sample_loads_and_matches_its_manifest` and keeps its row
  checks), and `conversationMessages` (36) and `toolCalls` (`shell`:
  12), counted in the rows with sqlite3 and a JSON parser.
- The replay injects the clock (one minute after the last write in the
  rows) instead of an mtime, and an `opencode` process through the
  probe.
- **Synthetic data:** no fixture folder was added. Tests that need a
  turn in flight, a child session, an unknown outcome, an unknown layout
  or a lock build rows inline (`opencode_db.rs`, `accuracy_matrix.rs`,
  `health_replay.rs`, `harness/doctor.rs`), on the corpus sample's DDL
  (OpenCode 2.0.15), with made-up values; the helpers say so. Nothing
  was added under `tests/corpus/`.
- **Goldens:** `list-opencode.json` is new (the M8 check's file).
  `doctor.json` changed in the OpenCode entry only: `support`,
  `state` (`unreadable` → `verified`),
  `installedVersion` and its source (`2.0.15`, `record`),
  `verifiedVersion` and `reasons` (the OpenCode 2 reason is gone). Every
  other golden is byte-identical. `real_sessions_match_the_self_schema`
  now checks five `list` goldens.

### Docs and CLI text changed

- `--help` about line: "… Pi and OpenCode" (was "OpenCode (preview)").
- `docs/cli.md` (OpenCode section, coverage table, `doctor`),
  `docs/cli-contract.md`, `docs/opencode-preview.md` (a note that it
  describes the server path), `docs/adding-a-provider.md`,
  `docs/alerts.md` (footnotes 1, 2, 7), `docs/schema/doctor.schema.json`
  (description only), the corpus README, `skills/c9watch-cli/SKILL.md`,
  `SKILLS.md`, `README.md` (two lines; the first sentence is
  unchanged, owner decision 19), and the website's compatibility and
  how-it-works pages. The compatibility table's OpenCode row is
  generated from the registry.

### New on-screen strings (awaiting owner approval)

Reasons from the backend (Settings › About & updates, the Monitor,
`unreadableSources`, `statusCertaintyReason`, CLI errors):
- "{root} is locked by another program; c9watch reads it again on the
  next check."
- "{root} has an OpenCode database layout c9watch does not know."
- "c9watch reads {root} only while OpenCode is running." (`doctor`,
  `view`)
- "OpenCode has written nothing for this turn in over 10 minutes"
  (uncertain status)
- "the OpenCode database could not be read for several polls"
  (uncertain status of a kept card)
- "c9watch is verified with OpenCode 2.0.x read from its database; the
  OpenCode server you set is not verified." (`doctor`, server set)
- "The OpenCode server answered in a form c9watch cannot read. With no
  server set, c9watch reads OpenCode 2 from its database." (replaces
  "… OpenCode 2 is not supported yet.", which became false)
- Removed: "{root} holds OpenCode 2 data, which c9watch cannot read
  yet."

CLI only: "No session found matching prefix '…' across Claude Code,
Codex, Cursor, Pi and OpenCode" (the provider list was "Claude Code,
Codex, and Cursor"), followed by "; {reason}" for a source that could
not be read; "Ambiguous session ID prefix '…' matches n sessions across
…" with the same list. `--help` about line: "… Pi and OpenCode" (was
"OpenCode (preview)").

Data-driven, existing wording: Settings no longer shows " (preview)"
after OpenCode.

Not changed (needs the owner): Settings › Integration's OpenCode panel
still says "OpenCode PREVIEW" and "Connect to the server used by your
OpenCode session. …". With M8 that reads as if a server were needed.
Proposed: heading "OpenCode server (optional)", first line "c9watch
reads OpenCode from its database with no setup. Connect a server only
to read an OpenCode 1 server instead."

### Open for the owner

- **Monitor hint for OpenCode** (the M2 question, kept open after
  review): `monitorHint` stays off. Turned on, with 2.0.15 verified
  from an idle sample and 2.4.x current, the hint would name almost
  every installed OpenCode. Turn it on with `monitorHint: true` once a
  newer, fuller sample is verified.
- **The 10-minute bound on a claim** (`STALE_CLAIM_MS`): shorter shows a
  dead turn as uncertain sooner but also a long command or a permission
  wait; longer keeps a dead turn Working longer. Only one level of
  child sessions counts (review pass 2, finding 5: known, conservative).
- **`watch` and `wait` print `stopped` during a lock (review pass 2,
  finding 3):** the commands read through the one-shot detection, which
  drops a provider whose source fails that read (and names it). So
  while another program holds the OpenCode database locked past the
  200 ms busy timeout, `watch` prints `stopped` for each OpenCode
  session and, when the lock clears, a new event for each as it comes
  back; `wait --until done|ended` ends early with exit 0 on that false
  `stopped`. The same holds for any provider whose source fails one
  read. The fix is in the shared command polling (`poll_sessions` and
  `diff_sessions`: keep the last snapshot of a provider named
  unreadable in that read), not in the OpenCode adapter or the owners,
  and it changes `watch` output for every provider; not done in M8.
- **Kept cards over a failed poll:** 3 failed polls (about 10 s) before
  the kept status turns uncertain, as Claude Code's retention does.
- **A configured OpenCode 2 server** still wins over the database and
  is reported unreadable. Falling back to the database in that case is
  a small change; not done, to keep the server path as it was.
- **Alert rules for OpenCode** (`stalled`, `waiting`, `error`): the
  database has what they need (`modified` is the last write; a failed
  turn is `idle_outcome: failed`), but the capabilities stay off.
- **`verifiedVersion` 2.0.15** rests on a real idle sample. The claim
  and child-session columns are read from the source, not from a
  captured database.
- **Process names** come from the source and the npm package layout,
  not from a Mac's process table.

### What the owner should capture or check on a Mac

1. With OpenCode 2.x running a long turn (a slow shell command): a copy
   of `~/.local/share/opencode/opencode.db` (plus `-wal`), sanitized
   like the sample, where the session row has `time_suspended` set.
   Then the same after the turn ends. That gives a real working sample.
2. A session that spawned a subagent (a child row with `parent_id`).
3. While OpenCode waits for a permission: whether anything in the
   database changes (expected: nothing; the matrix keeps the gap).
4. `ps -axo pid,lstart,comm,args | grep -i opencode` with the TUI open:
   the process names, and whether the server is a separate process.
5. On screen: OpenCode sessions appear in the Monitor with no setting;
   the Settings › About & updates row shows OpenCode verified (or not)
   and without " (preview)".
6. With OpenCode closed: `ls -la ~/.local/share/opencode/` before and
   after `c9watch list` and `c9watch doctor` shows no new file and no
   changed time. With OpenCode open: no new file next to the database.
7. During a shell command longer than 10 minutes (`sleep 700` with a
   long timeout): whether OpenCode writes anything to the session
   (expected: nothing, so the card turns uncertain at 10 minutes).

## M9

Dated 2026-12-04. GitHub Copilot CLI as the sixth harness, on the
adapter contract (M7).

### Preparation: the provider lists come from the registry

Branch `feature/provider-lists-from-registry`, before the provider. No
behaviour change: no CLI golden, schema, `--help` text, label or badge
changed for the five providers; the frontend builds and type-checks.
It answers M7's "Open for the owner" item on the 12-file target with the
second of the two ways named there (the node test loader resolves an
import), for JSON only.

- **The frontend reads `src-tauri/core/src/harness/registry.json`.**
  `provider.ts` builds `PROVIDERS` (id, badge label = label in
  capitals, filter label = label, short label) from it; `session-tree.ts`
  takes its provider keys and `session-utils.ts` its stale-notice names
  from it; `types.ts` types `SessionProvider` from it. Vite bundles the
  JSON (about 9 KB). Revert: put the four lists back.
- **`SessionProvider` is now `string` to the type checker.** A JSON
  import types its strings as `string`, so a typo like `'codx'` is no
  longer a type error. The runtime behaviour is the same (unknown keys
  still fall back to Claude Code). Kept because the alternative, a
  hand-written union, is one more file per provider. Revert: the union
  in `types.ts`.
- **The node test loader inlines relative `.json` imports**
  (`scripts/typescript-fixture.mjs`, `jsonModuleUrl`): the file is read
  and served as a data URL whose default export is the parsed value,
  never run as code. Three tests that transpiled `provider.ts` by hand
  (`test-attention-return`, `test-preview-loader`, `test-data-client`)
  now use the same loader or resolve the JSON next to the module.
- **New registry fields.** `shortLabel` (required: CC, CDX, CUR, PI, OC,
  the values `providerShortLabel` had) and `helpLabel` (optional: only
  Cursor has one, "Cursor Agent"). A test checks the short labels are
  distinct capitals of 2 or 3 letters.
- **The `--help` about line is built from the registry**
  (`harness::cli_about`): `helpLabel` or label, "(preview)" for a
  preview harness, joined with commas and "and". A test pins the first
  five entries to the text M1 wrote, byte for byte, so a sixth entry
  appends to it and the test needs no edit. The `--provider` flag help of
  the detection commands (`harness::provider_flag_help`) lists the
  registry keys the same way; its first five are pinned to the old text,
  and `list`, `self`, `status`, `wait` and `watch --help` print the same
  bytes as before.
- **`corpusDir` may be `null`**: a harness with no real record yet. Then
  the registry entry must be a preview with an empty `verifiedVersion`
  (tested), so `doctor` can only show it unverified. The corpus tests
  skip it, and the daily version check (`scripts/harness-drift.mjs`)
  writes "Not checked (no real record in the corpus yet): <label>." under
  its table instead of failing on a missing manifest. The five providers
  keep their folders, so the check's output is unchanged for them. Its
  tests pass the list to `renderSummary` (empty where they pin the whole
  text), and `test-opencode-provider.mjs` pins the order of the first
  five providers only, so a sixth entry needs no test edit there.
- **The app badge's base colour is muted.** Claude Code's amber moved
  from `.provider-badge` to `.provider-badge.claudeCode`; the five
  providers look the same (every session maps to one of them), and a
  provider with no colour of its own is muted, as in the macOS widget
  (`Theme.providerColor` falls back to `textMuted`). Before, it would
  have been amber, Claude Code's colour.
- **Docs that named the five providers by hand** (review of M9: a count
  of 12 reached by leaving them stale was not acceptable). Each is now
  rendered, read from the capabilities, or worded without a list:
  - Rendered between `<!-- harness:… -->` markers and checked by
    `harness::doc_lists` (`UPDATE_DOCS=1` rewrites them): the agent list,
    the key list and the command × provider coverage table in
    `docs/cli.md`, `skills/c9watch-cli/SKILL.md` and the compatibility
    page (whose CLI table was hand-written); the agent list of
    how-it-works; the rule × provider table of `docs/alerts.md`, from
    `AlertRule::supports`. The coverage table says "yes"/"no"; the
    details its cells had (OpenCode needs `C9WATCH_OPENCODE_URL`, what
    `tree` links) are sentences under it. The alert table's per-cell
    details moved to a "Per provider" list under it.
  - Worded without a list: sentences in `docs/cli.md` and the skill that
    said which providers have History, `activity`, `NeedsAttention`, a
    Monitor hint or can be opened now point at the coverage table or the
    accuracy matrix; `SKILLS.md`, the README's key list and agent
    summary, how-it-works' "cannot be opened" line, the compatibility
    page's "not verified" line and "five agents".
  - `docs/schema/*.json`: `provider` is described as an open set ("such
    as claudeCode or codex … `c9watch list --help` names the providers
    this build reads"), and `pid` as "0 when c9watch has no local process
    for the session (for example OpenCode)". This changes what
    `c9watch schema <name>` prints (description text only; no field,
    type or schema number); no golden changes.
  - `docs/cli-contract.md`: the "4 of 5 providers" notes no longer count.
  - `cli/contract.rs`: the `self`-schema check reads every
    `list-<provider>.json` of every registry provider that has one instead
    of four named ones (renamed
    `list_golden_sessions_match_the_self_schema`, since a golden may come
    from a synthetic fixture).
  - `cli/mod.rs`: the `history`, `search` and `cost` help lines are built
    from the capabilities (`harness::help_with_providers`). Every
    command's `--help` prints the same bytes as 71501b0 (compared command
    by command).
  - `session/owners.rs`: the rename guard (`has_non_claude_session`)
    also asks each provider without a source slot, through its adapter's
    `reference_ids`, whether it has the exact id. The four providers with
    a slot keep their own answer, so nothing changes for them.
  - Left as they are: the headlines of `README.md`, `index.mdx` and
    `features.md` name the supported agents only (OpenCode, a preview,
    was already left out), so a preview provider is not missing there.
- **New count: 15 files for a provider, 16 with this decisions record**
  (`docs/adding-a-provider.md`, "The count"). The corpus manifest and
  record (or the synthetic fixture), the two goldens, the accuracy matrix
  doc and its table, and five docs whose renderings change: the
  compatibility page, `docs/cli.md`, the skill, `docs/alerts.md` and
  how-it-works (which also needs the provider's own row and status
  rule).
- **Room for a reports-only provider (M10).** The doc renderings, the
  frontend lists and the help lines iterate `registry.json` entries, so
  a provider that is in the adapter registry but not in `registry.json`
  is in none of them; the frontend can append it after the registry's
  providers where it belongs (`types.ts`, the stale notice).
- **Merged with M10.** `reported` is a reports-only provider, outside
  `registry.json`. Its rows, help, `doctor`, `--provider`, `PROVIDERS` and
  every rendered list and table leave it out, as they iterate the
  registry. The lists of every provider a card can have are the
  registry's then the reports-only ones: `SessionProvider` (`types.ts`),
  `STALE_PROVIDER_NAMES` and `providerShortLabel` (`REP`) name
  `reported` after the registry's; `scripts/test-provider-registry.mjs`
  keeps M10's `REPORTS_ONLY` checks, now on the derived lists. The
  generated alert table is `AlertRule::supports` for registry providers
  only; reported sessions keep their own line and note 8 in
  `docs/alerts.md`. The rename guard (`owners.rs`) skips reports-only
  providers. The schemas name `reported` next to the open provider set.
- **Merged with M8.** OpenCode is supported in `registry.json`, so the
  rendered agent lists and coverage headers name it "OpenCode", not
  "OpenCode (preview)", and `c9watch --help` matches M8's hand-written
  line byte for byte (the tests that pin the first five providers now
  expect that text). Text that changed with it: the agent lists of
  `docs/cli.md`, the CLI skill, `compatibility.md` and how-it-works; the
  coverage headers of `docs/cli.md`, the skill and `compatibility.md`; the
  sentences "OpenCode's "yes" needs `C9WATCH_OPENCODE_URL`" (cli.md,
  compatibility) and "holds only when it is configured" (skill) are gone,
  being no longer true. The headline rule (headlines list supported
  agents only) now lets OpenCode in: `README.md` takes M8's sentence, and
  the compatibility TL;DR keeps "reads these agents" with M8's OpenCode
  wording. M8's per-provider `tree` row in `docs/cli.md` is folded into
  the generated detection row; what `tree` links for each provider stays
  in the `tree` section. The self-schema check requires `list-opencode`
  among the corpus goldens.
- **Review fixes (prep).** The coverage tables have M8's `tree`,
  `wait --children` row back, rendered: "yes (<treeLinks>)" from a
  registry field `treeLinks` (docs only; "no links" exactly when the
  adapter has no `subagents`, tested). The providers that can or never
  show `NeedsAttention` are rendered from `waiting_signal` in `docs/cli.md`
  and the CLI skill (which no longer points at a file an installed skill
  does not have). `docs/cli-contract.md` names the `list` goldens replayed
  from real records today (rendered: registry entries with a `corpusDir`
  whose golden exists, so a synthetic one does not change it) and says a
  new provider need not have one. The self-schema check asserts at least
  one session per golden. `session_ref`'s scope test pins the first five
  providers' wording, like the other pinned tests. The schemas' `provider`
  description already points at `c9watch list --help`; unchanged.

### The provider: GitHub Copilot CLI (preview, not verified)

Branch `feature/copilot-provider`, on main with the preparation
(merged as 9a14339). 23 files against main (the 12-file target is not
met; see "The file count" below).

**What the sources say (read 2026-12-04).**

- GitHub's docs: the configuration directory is `~/.copilot`
  (`COPILOT_HOME` replaces it); `session-state/` holds one folder per
  session with its event log `events.jsonl`; `session-store.db` is a
  SQLite index; hooks are agentStop, errorOccurred, notification,
  permissionRequest, postToolUse, postToolUseFailure, preCompact,
  preToolUse, sessionEnd, sessionStart, subagentStart, subagentStop,
  userPromptSubmitted and userPromptTransformed
  (docs.github.com: `cli-config-dir-reference`, `cli-hooks-reference`,
  `copilot-cli/chronicle`).
- The npm package `@github/copilot` 1.0.121, read without running it (no
  login, no account): its `schemas/session-events.schema.json` and
  `copilot-sdk/generated/session-events.d.ts` give the line shape
  (`{type, data, id, timestamp, parentId, agentId?, ephemeral?}`) and
  mark some events `ephemeral`, "not persisted to the session event log
  on disk" (among them `session.idle`, `assistant.idle`,
  `user_input.requested`, `elicitation.requested`). The schema's
  `SessionEvent` union has 89 persisted event types; they are the
  registry's `knownRecordTypes` (the first pass listed 73 and included
  the ephemeral `external_tool.completed`; fixed in the review).
- Not confirmed anywhere: whether a real `events.jsonl` matches the
  schema line for line, whether Copilot CLI keeps it open, and the name of
  the per-session in-use lock (the binary registers one with the pid; its
  file name starts with `inuse.`). No real record has been read.

Nothing there contradicts the roadmap: the records are local files, as
planned. Hooks were not used (c9watch does not install them).

**Choices (each revertible).**

- **No corpus, a synthetic fixture.** `corpusDir: null`,
  `verifiedVersion: ""`, `support: preview`, so `doctor` shows Copilot
  unverified (its golden row: `notInstalled` on the test machine). The
  `list` golden (`list-copilot.json`) comes from
  `src-tauri/core/tests/fixtures/copilot-synthetic.json`: ten records made
  by hand from the 1.0.121 schema (each checked against it), with
  `"origin": "synthetic"`, `"realRecord": false` and what it was built
  from; every text in it says "not from a real session". A test checks
  those labels and that the registry entry stays unverified. The
  accuracy-matrix row is labelled "GitHub Copilot CLI (synthetic
  records)" and the page says what a ✅ there means.
- **Status from the persisted events only.** `user.message`,
  `assistant.turn_start`, a started tool or a message that asks for tools:
  working. A running `ask_user` tool: needs you (a question). A
  `permission.requested` with no `permission.completed` for its
  `requestId`: needs you (approval of the permission's `kind`) once it has
  been open 35 s, working before; see "Review fixes" below for why and
  for what ends a request. `assistant.turn_end` after a
  message that asks for no tool, `abort`, `session.task_complete`,
  `session.error`: idle (`session.error` also sets the error marker the
  `error` alert reads). `session.shutdown`: no row. `session.start` and
  `session.resume` clear what was pending. Events with `agentId` (a
  subagent) do not move the main turn, but their permission prompts do.
- **"Not understood" over a guess.** A status record whose fields are not
  the schema's (no `toolCallId`, `requestId`, `shutdownType`, …) makes
  the status uncertain (M2 case (b)): the card shows it as unknown and no
  notification goes out, until a record that is understood follows. A
  line that is not JSON counts as unreadable; an unknown type is counted
  for `doctor`. Not done: marking every Copilot status uncertain until a
  real record is read (open below).
- **Liveness from the log's age, no process evidence.** Listed while
  `events.jsonl` was written in the last 30 min (idle) or 4 h (working,
  needs you). A killed
  Copilot CLI stays listed until then: two ❌ gaps in the accuracy matrix
  (killed, pid reuse) with ignored tests.
- **Subagents: not applicable in the matrix, not shown.** A Copilot
  subagent has no session of its own; its events go into the parent's
  log. `subagents` stays off.
- **Capabilities:** detection, conversation, waiting signal, error marker,
  record times, and (since the second review) `silence_uncertain`. No
  history, search, cost, activity, open, stop or rename. The `waiting`
  and `error` alert rules follow from them (`AlertRule::supports`);
  `stalled` does not (see "Review pass 2").
- **`versionProbe: false`.** `copilot --version` runs the npm loader,
  which can unpack or update its native package; the version is read from
  `session.start`'s `copilotVersion` in the records instead.
- **`monitorHint: true`** (changed in the review; the first pass had it
  off, as Cursor and OpenCode): while no version is verified, the hint
  names an installed Copilot CLI and says a status may be wrong (open
  below).
- **`COPILOT_HOME` is not followed**: only `~/.copilot/session-state`.
  `doctor` says so when the variable is set (reason
  `copilotHomeNotFollowed`).
- **Each log is read from where the last read stopped** (review fix; the
  first pass re-read the whole file on every change): the cache keeps
  the offset after the last complete line, the first 4 KiB, and the turn
  state, so an appended log costs only the new lines. A log that is
  shorter than the offset, or whose first 4 KiB changed, is read again
  whole. A line over 16 MiB counts as one unreadable record and is
  skipped without being held in memory.
- **Badge colour: none of its own** (muted, as the preparation made the
  default), so no Svelte or Swift file changes.
- **Capture guide** for a real record: `src-tauri/core/tests/corpus/README.md`,
  "Capturing a Copilot CLI record".

**Golden, schema and doc changes.** `doctor.json`: one row for Copilot
(adding a registry entry adds a row; `monitorHint: true` since the
review). `list-copilot.json`: new. No other golden changed; of the schema
files only the description of `doctor.schema.json`'s reason `code` (its
list of known values) changed. The provider key is an open set
(`docs/cli-contract.md`, "Adding is not breaking"), so no schema number
changes. `compatibility.md`: the registry table, the agent and key
lists and the CLI coverage table (rendered), and the Copilot rows of the
TL;DR and the agents table. `docs/cli.md` and the CLI skill: their
rendered agent and key lists and coverage tables gain Copilot.
`docs/alerts.md`: the rendered rule table gains a Copilot column
(`waiting` and `error` yes; `stalled` and `cost` not applicable), and a
Copilot line and notes 9 and 10 under it. How-it-works: the rendered agent list,
a row in "Providers" and Copilot's status rule. `accuracy-matrix.md`: the
row and a note on its origin. `c9watch --help` and the `--provider` help
gain Copilot (rendered); the `history`, `search` and `cost` lines do not
(no capability).

**The file count.** 23 files (`git diff --name-only origin/main...HEAD`
after the second review). The second review adds three:
`session/alerts.rs` (`stalled` reads the new `silence_uncertain`
capability; its support table test gains the Copilot column),
`adapters/claude_code/mod.rs` (its capability list is written out field
by field, so the new field is set to false there), and
`docs/cli-events.md` (its `provider` row listed five keys; it now points
to `c9watch list`'s values instead, so it needs no edit per provider).
Before that, 20 after the first review: 16 before M8, 17 after it, 16 again once the
preparation stopped pinning the whole scope list in
`cli/session_ref.rs`; the review fixes add four: `harness/mod.rs` (its
test of which harnesses the Monitor hint names gains Copilot; pinning
only the first five there, as `session_ref.rs` does, would save it),
`harness/doctor.rs` and `session/health_replay.rs` (`DoctorEnv` gains
`copilot_home`, so tests set it rather than read the process), and
`docs/schema/doctor.schema.json` (the reason code
`copilotHomeNotFollowed` in its list of known values). The 16 are the 12
of the first pass and `docs/cli.md`,
`skills/c9watch-cli/SKILL.md`, `docs/alerts.md` and how-it-works, which
the first pass left stale. The preparation now renders their provider
lists, so they change as outputs of the registry entry and cannot go
stale, but they still change. `owners.rs` is not among them: Copilot
keeps no shared state (its cache is a static in `copilot.rs`), and the
rename guard now asks it through `reference_ids`
(`the_rename_guard_sees_copilot_sessions`).

**Merged with M10.** `SessionProvider::Copilot` comes before `Reported`
(a harness, then the reports-only provider), so `Reported`'s filter bit
moves up one and `ProviderFilter::ALL` gains a bit (`0b111_1111`); the
adapter registry lists Copilot before Reported, whose rows come last.
Copilot sets `wait_start: false` on purpose: its `waiting` alert counts
from the time of its last event (`record_times`), as for the other
readers, and no report gives a wait's start (pinned in
`every_capability_is_pinned` and `descriptive_capabilities_have_their_reasons`).
Copilot's alert notes are 9 and 10, after M10's note 8 on reported
sessions.

**Merged with M8.** Copilot comes after OpenCode in the accuracy matrix
(`Source`, nine rows) and keeps its plain cells, gaps and `n/a` cell next
to OpenCode's `note` cell kind. Of M8's new adapter methods Copilot
overrides two: `reference_ids_checked` names a session folder it cannot
list (a missing one holds no session), and `source_state` is the
session's `events.jsonl`: gone when it or its folder is missing, unknown
when either cannot be read (tests
`reference_ids_checked_names_an_unreadable_folder`,
`source_state_follows_the_session_folder`; Copilot is not in the local
index yet, so nothing asks it today). `polled_error` is inherited
(Copilot's poll answers nothing when its folder cannot be read);
`doctor_checks` is Copilot's own since the review (`COPILOT_HOME`). M8's
scope text ("No session found matching prefix … across …", built from
the registry) now ends "OpenCode and Copilot"; the preparation's review
fix pins only the first five there, so `cli/session_ref.rs` no longer
changes here.

**Review fixes (M9 review, step 2).**

- **A permission request is not a confident wait on its own.** A request
  that a permission rule or the allow-all mode approves is written to the
  log too, and nothing on disk tells it from one the user must answer
  until its `permission.completed`. So a request counts as needs-you only
  after 35 s open (`PERMISSION_GRACE_MS`, the same guess as Codex's
  `CODEX_ESCALATION_APPROVAL_DELAY_MS`), timed from the record's
  `timestamp` (the log's last write when it has none). The matrix's
  waiting cell is a ⚠️ heuristic with its known errors, not ✅. A
  request with `resolvedByHook: true` ("requires no client action") is
  ignored. `abort`, `session.error`, `session.task_complete`, a
  main-agent `assistant.turn_end` and a new `user.message` end every
  open request (tests `a_permission_request_ends_with_its_turn`,
  `a_permission_request_waits_only_after_the_grace_period`). In the
  sequence prompt, tool, request, reply, `turn_end` the tool still has no
  completion, so the session reads as working (not waiting) and turns
  uncertain after 10 minutes.
- **A long silent turn is uncertain.** Working or waiting with no write
  to `events.jsonl` for over 10 minutes (`STALE_SECS`) shows as
  `Connecting` with `statusCertainty: "uncertain"` (M2's path, no
  notification), since a Copilot CLI that is gone looks the same. Idle
  after `turn_end` stays certain (test
  `a_long_silent_turn_is_uncertain_and_an_idle_one_is_not`). The matrix's
  working cell carries this as a `note`.
- **Incremental reads**, above (tests
  `the_cache_follows_appends_and_rewrites`,
  `an_overlong_line_is_unreadable_and_skipped`).
- **An unreadable `events.jsonl`** (not a file, no permission) of a
  session written in the last 4 hours is named in `list`'s
  `unreadableSources`; its session is left out of the list (test
  `an_unreadable_log_is_an_unreadable_source`).
- **An empty `events.jsonl`** (no complete record): left out of the
  list, not shown as uncertain. Copilot writes `session.start` first, so
  a log with no complete line is one being created; showing it uncertain
  would flash an unknown card for every new session. Revertible: list it
  uncertain instead (test `an_empty_log_is_left_out`).
- **`list-copilot.json`** shows its synthetic origin in its content: the
  project path is `/Users/dev/synthetic-copilot` (session name
  `synthetic-copilot`), next to the "(not from a real session)" texts.
- **Passing the M9 command is not M9 done.** The first-layer check of M9
  in the roadmap passes on this branch, but the acceptance item
  "version-tagged corpus records are in the M3 folder" stays NOT MET: no real Copilot CLI
  record is in the corpus, and every test of the reader runs on records
  made by hand from the schema.

**Review pass 2 (2026-12-04).**

- **`stalled` is not supported for Copilot; `waiting` is capped at 10
  minutes.** A Copilot turn with nothing written for 10 minutes turns
  uncertain (`Connecting`), and `Connecting` never alerts, so a `stalled`
  alert (default 15 minutes) and a `waiting` alert at 10 minutes or more
  (default 30) could never fire, while `docs/alerts.md` said both were
  supported. Coordinator's decision, revertible (open below): a new
  capability `silence_uncertain` ("a silent session cannot be told from
  a dead one"), on for Copilot only, and `AlertRule::Stalled` needs
  `record_times` and not `silence_uncertain` (`session/alerts.rs`). It is
  pinned in `every_capability_is_pinned` and
  `descriptive_capabilities_have_their_reasons`; no other provider
  changes. The generated alert table now shows `stalled` "not applicable"
  for Copilot, as for any provider a rule does not cover, and an enabled
  `stalled` rule never checks a Copilot session. `waiting` stays: note 9
  of `docs/alerts.md` and the accuracy-matrix notes say a Copilot wait is
  shown for at most 10 minutes without a write, so a threshold of 10
  minutes or more never fires for it (the first "needs you" notification
  at 35 s still does). Test
  `a_waiting_alert_fires_only_before_the_wait_turns_uncertain` pins 9
  minutes (fires at a 9-minute threshold) and 11 minutes (`Connecting`,
  fires at no threshold).
- **Permission request times are clamped**: not before the latest record
  time read before the request (a far-past time would skip the grace),
  not after the log's last write (a time ahead would never reach
  needs-you). Test `a_permission_request_time_is_clamped`.
- **A rewritten log is told from an appended one** by three checks, all
  cheap: the first 4 KiB, the 256 bytes before the saved offset, and on
  Unix the file's device and inode (a log replaced by a rename is a new
  file). Any mismatch reads the log again whole. A rewrite in place that
  keeps all three is still not seen (accepted). Test
  `a_rewrite_with_the_same_head_is_read_again` (same size, larger, and
  replaced by a rename).
- **The cache evicts the least recently used log** past 1024 entries,
  instead of clearing all of them past 128 (which made every poll re-read
  every log once more than 128 sessions were listed). Test
  `many_unchanged_logs_are_not_read_again` (140 logs, the second poll
  reads none).
- **`readable_root_problem` checks only logs inside the 4-hour window**,
  by their metadata, before opening any. Test
  `an_old_unreadable_log_is_not_reported`.
- **`docs/cli-events.md`**: its `provider` row listed five keys (on main
  already); it now says the values are those of `provider` in `c9watch
  list`, so no provider needs to edit it.

**New on-screen strings (awaiting the owner's approval).** Label and
filter name "Copilot"; badge "COPILOT" (muted); short badge "CPL";
`c9watch --help`: "GitHub Copilot CLI (preview)"; `--provider` help:
"copilot" added to the keys; approval text "Approval: shell" (and the
other permission kinds: `write`, `read`, `mcp`, `url`, …) for a pending
permission; the daily check's "Not checked (no real record in the corpus
yet): Copilot."; the compatibility page's Copilot rows and sentences.
From the review: the uncertain reason "Copilot CLI has written nothing
for this turn in over 10 minutes"; the `unreadableSources` reasons
"~/.copilot/session-state/<id>/events.jsonl could not be read." and
"<n> session logs under ~/.copilot/session-state could not be read.";
`doctor`'s "COPILOT_HOME is set, and c9watch does not follow it: it
reads only ~/.copilot/session-state."; and, with `monitorHint` on, the
existing Monitor notice now printed for Copilot: "c9watch is not
verified with Copilot[ <version>]: a status may be wrong. See Settings ›
About & updates." (or, when a Copilot source cannot be read, its
`unreadableSources` reason followed by "See Settings › About &
updates.").

### Open for the owner (M9)

- The strings above, and whether "Copilot" or "GitHub Copilot" is the
  label (the help line says "GitHub Copilot CLI").
- Until a real record is read, should every Copilot status show as
  uncertain ("unknown") instead of the schema-based status?
- `monitorHint` is on for Copilot while it is unverified (review
  decision), so an installed Copilot CLI makes the Monitor print "c9watch
  is not verified with Copilot[ <version>]: a status may be wrong. See
  Settings › About & updates." Keep it, or turn it off as for Cursor and
  OpenCode?
- The 35 s grace for a permission request, and 10 minutes before a
  silent turn turns uncertain: keep these numbers?
- Alerts for Copilot (coordinator's decision, revertible): `stalled` not
  supported (`silence_uncertain`), `waiting` supported but never firing
  at 10 minutes or more. The alternative is a longer silence limit for
  Copilot, which keeps a dead Copilot CLI shown as working or waiting
  for longer.
- Follow `COPILOT_HOME`? Read sessions the GitHub Copilot app writes
  into the same folder (they would show as CLI sessions)?
- Liveness: once a real capture shows the in-use lock's name and whether
  it goes away when the process dies, use it to close the killed and pid
  reuse gaps.
- The acceptance item "version-tagged corpus records are in the M3 folder" is not met: it needs
  a real record captured on a Mac (guide in the corpus README).

## M10

Dated 2026-12-04. Built in a Linux container with neither Codex nor Cursor
installed: no real hook event was captured in the first rounds. The owner
later captured Codex events on a Mac; what they showed and what changed is
under "Captured Codex events" below, which supersedes the earlier
assumptions it names.

### What the harness docs say (read 2026-12-04)

- **Codex** — <https://developers.openai.com/codex/hooks> redirects (308) to
  <https://learn.chatgpt.com/docs/hooks>. Config: `hooks.json` in
  `~/.codex/` (or `/etc/codex/`, a trusted project's `.codex/`), or `[hooks]`
  in `config.toml`; event → matcher group → handlers (`type: "command"`,
  `command`, `timeout`, `async`). Hooks are on by default (`[features] hooks
  = false` turns them off; `codex_hooks` is a deprecated alias); non-managed
  hooks must be trusted in `/hooks`. 14 events: `SessionStart`,
  `SessionEnd`, `SubagentStart`, `SubagentStop`, `PreToolUse`,
  `PermissionRequest`, `PostToolUse`, `PreModelRequest`,
  `PostModelRequest`, `PreCompact`, `PostCompact`, `UserPromptSubmit`,
  `Stop`, `Interrupt`. Common stdin fields: `session_id`, `transcript_path`,
  `cwd`, `hook_event_name`, `model`. `PermissionRequest` adds `turn_id`,
  `tool_name`, `tool_input` (with `description`), `permission_mode` — **no
  `tool_use_id`**; it "runs when Codex is about to ask for approval, such as
  a shell escalation or managed-network approval" and not for commands that
  need none; its matcher names `Bash`, `apply_patch` (also `Edit`/`Write`)
  and MCP tools. `PostToolUse` adds `tool_use_id` and `tool_response`.
  `PreModelRequest`/`PostModelRequest` add `agent_id`/`agent_type` when
  available. `session_id` is "Current Codex session id. Subagent hooks use
  the parent session id"; the page's example value is `thr_123`. No event
  says "the user approved". The page warns that "some specialized tool paths
  can opt out of the default hook path". `SessionEnd` and `Interrupt`
  default to a 1 s timeout (max 3); `async: true` runs a hook in the
  background (up to eight). `notify` is not on that page; secondary sources
  say the external `notify` program gets only `agent-turn-complete`, so it
  was not used.
- **Cursor** — <https://cursor.com/docs/hooks> (and `/docs/agent/hooks`,
  `/docs/hooks.md`) redirect (308) to
  <https://docs.grok.com/build/agents-window/hooks>, a page titled for
  "Grok Build's Agents Window" that still uses `~/.cursor/hooks.json`,
  `CURSOR_*` and `cursor_version`. Config `{"version": 1, "hooks": {<event>:
  [{"command": …}]}}`. Common fields: `conversation_id`, `generation_id`,
  `model`, `model_id`, `model_params`, `hook_event_name`, `cursor_version`,
  `workspace_roots`, `user_email`, `transcript_path`. Events: `preToolUse`,
  `postToolUse`, `postToolUseFailure`, `subagentStart`, `subagentStop`,
  `beforeShellExecution`, `afterShellExecution`, `beforeMCPExecution`,
  `afterMCPExecution`, `beforeReadFile`, `afterFileEdit`,
  `beforeSubmitPrompt`, `afterAgentResponse`, `afterAgentThought`, `stop`
  (`status`: `completed`/`aborted`/`error`), `sessionStart` (`session_id`,
  …), `sessionEnd` (`reason`: `completed`/`aborted`/`error`/`window_close`/
  `user_close`), `preCompact`, tab and `workspaceOpen` events. **No event
  marks a wait for approval.** `beforeShellExecution`/`beforeMCPExecution`
  run "before any shell command or MCP tool is executed" and return a
  permission (`allow`/`deny`/`ask`); `afterShellExecution.duration`
  "excludes approval wait time", so the before-hook fires before the
  prompt, but for every command. Permission hooks "block on invalid JSON or
  a schema mismatch". The page's Terminal UI section links to
  <https://docs.grok.com/build/features/hooks> (PascalCase events,
  `~/.grok/hooks/*.json`, fields `hookEventName`/`sessionId`/`cwd`/…, has a
  `Notification` event but no approval event). The Cursor forum thread
  <https://forum.cursor.com/t/cursor-cli-hooks/148511> (January 2026, users,
  no staff answer) reports that the Cursor CLI fires only the shell, MCP and
  file-edit hooks, not `stop`.

### Where the docs disagree with the roadmap

- **Cursor: the roadmap assumes a hook can report "waiting for approval".
  The docs have no such event.** So `Cursor (hook) × waiting` stays a gap
  (an ignored test), and the M10 first-layer check, which greps
  `^\| Cursor \(hook\) .*✅ NeedsAttention`, cannot pass honestly. Not
  closed with a guess ("a `beforeShellExecution` with no
  `afterShellExecution` for N s"): that is the same kind of heuristic the
  hook was meant to replace, it would show every long command as waiting,
  and `beforeShellExecution` is a permission hook that `report` must not
  be. For the owner.
- **Cursor's docs now live under a Grok product name** (redirect above).
  Whether the Cursor app and Cursor CLI still follow that page was not
  checked.
- **Codex: "unmarked approvals such as `apply_patch` outside writable
  roots"** are covered only if `PermissionRequest` fires for them; the docs
  list `apply_patch` as a matcher value but do not say it for that case.
  The synthetic set assumed it does. **Confirmed** by the captures:
  `PermissionRequest` fired for an `apply_patch` outside the writable roots
  (`captured-2026-12-04/codex/apply-patch-approval.jsonl`).
- **Codex: leaving a wait has no event.** The hook knows a wait ended only
  at the tool's `PostToolUse`, the next `PreModelRequest`, or a turn end.

### Design

- **Opt-in by documentation, no installer.** `docs/report.md` lists the
  lines the user adds to `~/.codex/hooks.json` and `~/.cursor/hooks.json`.
  No install button or command, no settings change by c9watch, so no new
  on-screen string. (The Claude Code bridge has `hooks --install`; an
  installer for these could come later, behind the owner's approval.)
- **`c9watch report --from codex|cursor`** reads one payload on stdin,
  prints nothing, exits 0 even on error (errors go to the debug log), so it
  never makes a decision. Hooks are documented without `async`, so Codex
  orders them; the lock budget is 250 ms (the Claude bridge's).
- **`c9watch report --source S --session ID --state working|waiting|idle|ended [--tool T] [--project P]`**
  for a harness without an adapter. Bad arguments exit 1 with the usual
  JSON error and write nothing.
- **Storage:** `dirs::data_dir()/com.minchenlee.c9watch/reports/<source>.<session>.json`,
  next to the local index. The IO helpers of `claude_hooks.rs`
  (`safe_directory`, `safe_file`, `lock`, `lock_writer`, `bounded_read`) were
  made `pub(crate)` and reused: no symbolic link in any path component,
  regular single-link files, folder 0700, files 0600, `flock`, 16 KiB per
  file, at most 512 files read. Files untouched 7 days are deleted at the
  next write (by the real clock; the first version used the injected clock
  and deleted fresh files in tests).
- **Accepted fields.** `HarnessPayload` names only `hook_event_name`,
  `session_id`, `conversation_id`, `transcript_path`, `tool_name`,
  `agent_id`; serde skips the rest. `transcript_path` is read only for the
  rollout id and not stored. Stored: source, session id, base state, state
  and update times, last "progress" time, open waits (tool name, agent id,
  time), and for an unregistered source the project path. Tool names
  outside `[A-Za-z0-9_.:-]{1,64}` are dropped (the wait still counts). A
  payload larger than 64 MiB fails to parse and is ignored.
- **Identity.** Codex: the UUID in the `transcript_path` rollout file name
  when it has the rollout shape, else `session_id`; lower-cased, as the
  Codex adapter keys threads. Cursor: `conversation_id`, else `session_id`.
  Unregistered: `id = "<source>/<session>"`, `sessionKey =
  "reported:<source>/<session>"`.
- **Event mapping.** Codex: `PermissionRequest` opens a wait;
  `PostToolUse` closes the first wait with the same tool name (no call id
  exists on the request); `PreModelRequest` closes the waits of the same
  `agent_id` (none = main thread); `UserPromptSubmit`, `Stop`, `Interrupt`
  close all; `SessionEnd` ends. (Changed after the captures: see "Captured
  Codex events" below.) `PreToolUse`, `PostModelRequest`,
  subagent and compact events only mark the session busy. Cursor:
  `sessionStart`, the `after*`/`post*` events, `stop`, `sessionEnd`;
  permission hooks (`preToolUse`, `beforeShellExecution`,
  `beforeMCPExecution`, `beforeReadFile`) are ignored, and
  `beforeSubmitPrompt` is not used either (its output may be read as a
  decision). After `ended`, only a start or a prompt revives a record.
- **Combining with install-free detection** (Codex and Cursor only):
  reports apply only to sessions the adapter lists (liveness, killed and
  pid reuse stay the adapter's) and only for 24 h after the last report. An
  open wait → `NeedsAttention` with the wait's tool name, unless the
  transcript says the turn ended more than 2 s after the wait began. The
  Codex 35 s guess gives way when the report's last progress (tool result,
  model request, prompt, turn end) is after the escalated call; with no
  such event the guess stands, so approval paths that skip hooks still
  show. `request_user_input`/`request_permissions` are unchanged. `ended`
  on an adapter session changes nothing. Known imprecision: with parallel
  tool calls, another tool's result after the escalated call also counts as
  progress, and a `PostToolUse` closes the first wait with the same tool
  name, not necessarily the call it belongs to (Codex gives the request no
  call id).
- **Unregistered sources** are a new `SessionProvider::Reported`
  (`"reported"`), deliberately not in `SessionProvider::ALL`: `--provider
  reported` is not accepted, and these rows are added only by the CLI's
  pass without `--provider` (`detect_and_enrich_sessions_for`). The app's
  pass (`detect_and_enrich_sessions`, `enrich_detected_sessions`) applies
  Codex/Cursor reports but adds no such rows, so the frontend sees no new
  provider value. Expiry: `ended`, or 6 h without a report. Rows: pid 0,
  surface `unknown`, cannot open/stop/rename, empty prompt, `modified` =
  last report time, `sessionName` = project folder name or the source.
  `view`/`activity` refuse them.
- **New output field:** `reportedSource` on sessions (compact and full),
  omitted when unset. No existing golden changed.
- **Tests never read the real data folder:** `live_snapshot()` returns no
  reports under `cfg(test)`; tests use temp folders through
  `enrich_detected_sessions_with_reports`. The binary test
  `src-tauri/tests/cli_report.rs` sets `HOME` and `XDG_DATA_HOME`.
- **The GUI crate's own tests** (not `cfg(test)` for the core) still read
  the real report folder when they enrich; they only read it.

### Tests

- Matrix: rows `Codex (hook)` (all ✅, waiting fixture with a 1 s old call
  so only the hook can show it; `codex_hook_waiting_is_the_hooks_doing`
  checks it is Working without the hook) and `Cursor (hook)` (waiting ❌,
  ignored with the reason above). The install-free Codex ⚠️ and Cursor ❌
  cells are unchanged. `codex_escalation_guess_yields_to_hook_progress`.
- Replay: `session/hook_replay.rs` reads every
  `tests/fixtures/hook-events/<set>/manifest.json`, feeds each line through
  `report::ingest` and checks the status after each line. The only set is
  `synthetic-from-docs/` (4 Codex cases, 1 Cursor case), labelled
  synthetic in its folder name, manifest and README;
  `synthetic_sets_are_labelled` checks the label. (Later: the Codex cases
  were replaced by the captured set; see "Captured Codex events".)
- End to end: `unregistered_source_reports_end_to_end` (core, flag form →
  `list` JSON, status updates, `ended`, expiry with an injected clock) and
  `src-tauri/tests/cli_report.rs` (the real binary: report, list, ended;
  modes; a harness payload stays out of the file).

### Strings

- No new on-screen (app) string. New CLI text only: the `report` help
  lines and its error messages (`invalid source …`, `source '…' cannot
  report here …`, `invalid session …`, `--tool goes with --state waiting`,
  `invalid tool name …`, `--project must be an absolute path`, `cannot
  locate the app data folder`), and `a reported session has no
  conversation: c9watch keeps only its status` from `view`.

### Open for the owner (first round)

- Cursor waiting: accept the gap, or approve a heuristic on
  `beforeShellExecution` (which needs `report` to answer a permission hook
  with "no decision" JSON), or wait for a Cursor approval event.
- Whether the desktop app should list `reported` sessions (needs a
  provider badge, a new on-screen label).
- Whether to offer an installer for the Codex/Cursor hook lines (it would
  edit the harness config on an explicit user action, like `hooks
  --install`).
- The numbers: 24 h for adapter reports, 6 h for unregistered sources, 2 s
  grace, 7-day pruning.

### Owner answers, 2026-12-04, and what changed

**Cursor is dropped; the second harness is Grok Build, pending.** Cursor is
being replaced by Grok Build as a provider. Grok Build is not implemented in
this round: no real Grok Build records or hook events exist yet. From its
docs (read only, not run): its terminal UI reads hooks from
`~/.grok/hooks/*.json` in the Codex/Claude Code shape with Claude Code-style
event names, and no event is documented for "waiting for approval"; whether
`Notification` fires during an approval is unverified.

- `report --from cursor` is kept: it is harmless and tested. Its tool and
  stop events never open a wait (`cursor_events_never_wait_and_permission_hooks_are_ignored`,
  replay case `cursor-tools-and-stop`), and it ignores Cursor's permission
  hooks. It gets no installer.
- Roadmap M10 check changed (rule 7, recorded here). Old:
  `… grep … '^\| Cursor \(hook\) .*✅ NeedsAttention' …`. New: the Codex
  (hook) grep and the end-to-end test as before, plus
  `fn the_codex_installer_runs_only_on_its_command_and_is_removable` in
  `src-tauri/tests` and a hook-event set with `"origin": "captured"`. The
  last part fails until real captures are committed, so the check cannot
  pass on synthetic events. The scope and acceptance text now say the
  second harness is Grok Build, added (row, check) once the owner's Mac has
  captured its events.
- Accuracy matrix: the `Cursor (hook)` row stays with its waiting cell a
  gap (❌), so no all-✅ Cursor (hook) row is claimed; a paragraph says
  Cursor is no longer a target. No Grok Build row yet.
- `hook_event_files_replay_to_the_expected_status` now requires a Codex
  case only (it required Codex and Cursor), so a captured set without
  Cursor can replace the synthetic one.

**Opt-in installer for Codex.** Naming: `c9watch report --install codex`,
`--uninstall codex`, each with `--dry-run`. It sits on `report` because the
hooks it writes run `report`; `install`/`uninstall` match `hooks --install`
/ `--uninstall`, and the value names the harness so another can be added.
The dry run is the status form (it says "already installed" or lists what
it would add or remove). Code: `src-tauri/core/src/codex_hooks_install.rs`.

- Modelled on `c9watch hooks --install` (`claude_hooks.rs` +
  `claude_usage::update_settings`): backup to
  `hooks.c9watch-backup-<uuid>.json` next to the file, atomic write,
  idempotent, refuses a symlinked file, removes only entries it recognises
  as its own (quoted absolute path of an executable named `c9watch`, then
  ` report --from codex`, and exactly the shape it writes), drops groups and
  events left empty by that, replaces its entries for another c9watch path.
- Differences from `hooks --install`: it prints the file path and every
  group added or removed as JSON; it also refuses a `hooks` value that is
  not an object, an event value that is not a list, a file over 1 MiB or a
  file that is not a regular file, and a file that changed between reading
  and writing; it does not create `~/.codex`; it counts hand-written
  entries that run `report --from codex` and leaves them alone.
- File: `$CODEX_HOME/hooks.json`, else `~/.codex/hooks.json` (Codex's own
  rule; the rest of c9watch reads `~/.codex`).
- It never runs implicitly: only the explicit command reaches it, not the
  app, not startup, not `report --from` or the flag form. No app button in
  this round.
- The output and docs say Codex runs new or changed hooks only after the
  user reviews them in `/hooks`.
- The file is rewritten as indented JSON; key order can change (serde_json
  without `preserve_order`; turning that on would change other outputs).
  The backup keeps the original bytes.
- Tests (temp folders, never the real home):
  `codex_hooks_install::tests` (12: fresh file, existing file with other
  hooks and backup, installed twice, another c9watch path, malformed files
  ×5 for install and uninstall, uninstall leaves other and hand-written
  entries, a shared group keeps the user's entry, uninstall with no file,
  no `.codex` folder, symlinked file, dry-run uninstall, file changed after
  planning) and, through the real binary with a temp `HOME`,
  `the_codex_installer_runs_only_on_its_command_and_is_removable`.

New CLI strings (no on-screen app strings): the `--install`,
`--uninstall`, `--dry-run` help lines; `Codex hooks file: <path>`;
`c9watch's Codex hooks are already installed. Nothing written.`;
`No c9watch Codex hooks in this file. Nothing written.`;
`The file does not exist. Nothing written.`;
`Removes c9watch entries for another c9watch path:`;
`Removes these entries (other entries stay as they are):`;
`Adds one group to each of these events under "hooks" (other entries stay as they are):`;
`Dry run: nothing written.`; `Written. The previous file is saved as <path>`;
`Written. There was no file before.`;
`Note: <n> other hook(s) in this file already run `report --from codex`; c9watch did not write them and leaves them as they are.`;
`Codex runs new or changed hooks only after you review them: open Codex and run /hooks once.`;
`To remove them: c9watch report --uninstall codex`; errors `<path> is a
symlink; c9watch leaves it untouched. Add the hooks by hand
(docs/report.md)`, `<path> is not a regular file`, `<path> is over 1 MiB;
c9watch leaves it untouched`, `<path> is not valid JSON; …`, `… is not a
JSON object; …`, `… has a `hooks` value that is not an object; …`, `… has a
`hooks.<event>` value that is not a list; …`, `<dir> does not exist; is
Codex installed? Nothing written`, `<path> changed while c9watch was
reading it; nothing written. Try again`, `Cannot locate the c9watch
executable`, `--dry-run goes with --install or --uninstall`.

### Owner answers, 2026-12-04 (later): reported sessions in the app, 1 hour

**The desktop app lists `reported` sessions** (sources without an
adapter) in the Monitor, like the CLI.

- Backend: `enrich_detected_sessions` (the app's poll, `get_sessions`, the
  web gateway's `getSessions`) now appends
  `ReportSnapshot::unregistered_sessions()`, as the CLI's pass without
  `--provider` already did. No new Tauri command, so no registration
  changed. A reported row now also carries `waitingFor` (approval with the
  tool, attention or input), derived like every enriched card's, so the
  card shows `APPROVAL: <TOOL>`.
- Frontend: `reported` is a known provider (`provider.ts`) but not in the
  `PROVIDERS` registry, so the provider filter has no entry for it: the
  cards show under "All providers" only. Before this, an unknown provider
  was read as Claude Code, so a reported row must not reach the app without
  this change. `canSessionAction` answers false for open, stop and rename
  for a reported session whatever the payload says, and true for
  `conversation`, so the card can be opened.
- Card: an ordinary `SessionCard` with the existing status wording. The
  badge (`ProviderBadge`, new prop `reportedSource`) shows the source name
  as given, in the existing badge shape with neutral colours and an
  ellipsis past 24 characters; a source that does not match `report`'s own
  rule (1-32 of `a-z`, `0-9`, `-`, `reportedSourceOf`) falls back to
  `REPORTED`. The card title falls back to the id `<source>/<session>`
  (a reported session has no prompt or title). Dense rows show `REP` with
  the source as tooltip. The popover shows the same badge and title; its
  row cannot be opened (no Open).
- Opening the card: `ReportedSessionOverlay.svelte`, the pattern of
  `HistoryGoneOverlay`: header with the badge and session name, one note,
  rows Project, Status, Tool, Last active, Session. No conversation is
  requested (`get_conversation` is not called; the test checks it).
- Notifications: unchanged rules (`notification_transitions`, cooldown).
  The macOS notification body names the provider label `Reported`; the
  non-macOS title is empty-or-first-prompt as for any card without a
  title (a reported session has none).
- Remote web client: sees the same cards. `gateway/session_fields.json`
  gains `reported` in `SessionProvider` (before, a reported row's provider
  would have been projected to null) and `reportedSource` classed
  `metadata` (a name the user's hook chose, like `pendingToolName`), so a
  client at the `public` ceiling sees the card without the source name
  (badge `REPORTED`), and one at `metadata` or above sees it. Below
  `metadata` the card's `id` and `sessionKey` are also replaced by an
  opaque stable value (`reported-<16 hex of a hash>`, see the review round
  below), since the id is `<source>/<session>`.
- Tests: `gateway::redaction` ›
  `a_reported_card_keeps_its_provider_and_shows_its_source_from_metadata_up`
  (gui feature), `scripts/test-opencode-provider.mjs` (provider rules, capability
  override, source sanitizing), Classic visual `monitor.spec.ts` ›
  `reported session` (two tests: card with badge and no actions; overlay
  with the kept rows and no conversation read). Both use
  `snapOrSkipWithoutBaseline`: `monitor-reported.png` and
  `monitor-reported-overlay.png` need the macOS "Visual baseline" workflow.
  Harness option `reportedSession`, fixture `reportedSession`.

New on-screen strings, **awaiting the owner's approval**:
- badge: the source name as given; fallback `REPORTED`; dense row `REP`;
  macOS notification provider `Reported` (label of `SessionProvider::Reported`).
- overlay note: `This session is reported by a hook (c9watch report).
  c9watch keeps only its status, never the conversation.`
- overlay row labels `Status`, `Tool`, `Session` (new) and `Project`,
  `Last active` (existing, from the History "Transcript removed" overlay);
  values reuse the existing status labels (`Approval Required` …) and the
  card's time format.
- card title: the id `<source>/<session>` (data, not wording).

**Time limit:** a session of a source without an adapter disappears 1 hour
after its last report (was 6 h): `UNREGISTERED_TTL_MS`. The 24 h limit
for reports on Codex/Cursor sessions and the 7-day file pruning stay.
Tests use the constant, so they follow it; `docs/report.md` says 1 hour.

### Review round, 2026-12-04

An independent review of `63e42aa` found one High, two Medium and ten Low
items. Each behaviour fix has a test that fails without it.

- **H1** The macOS widget's `provider_label` had no arm for `Reported`, so
  the macOS build would fail. It now answers `REPORTED`, the widget's title
  falls back to the id `<source>/<session>` (as the app's card does), and
  Swift `Theme.providerColor` gives `REPORTED` the secondary text colour.
  No other `cfg`-gated match on the provider exists in the app crate or
  the widget. The module is gated to macOS; here it was compiled and its 8
  tests run on Linux by lifting that gate in a local, uncommitted copy of
  `lib.rs` (`every_provider_has_the_badge_label` covers the new arm). The
  Swift change is not compiled here.
- **M1** Reading scans the whole folder, drops stale files, then keeps at
  most 512 records: sessions with an open wait first, then the newest. The
  write path prunes the whole folder too, and reads prune as well. Test:
  `a_waiting_session_is_never_crowded_out_by_name_order`,
  `stale_files_are_pruned_on_read_too`. Caps stated in `docs/report.md`.
- **M2** (superseded by the captures, see "Captured Codex events") This
  round assumed that Codex `PermissionRequest` carries no agent id, and so
  made any `PreModelRequest` end every wait without an agent id. The
  captures showed the premise false (a subagent's `PermissionRequest` has
  `agent_id`); the rule was removed.
- **L1** `report --install codex` refuses when the running executable is
  not named `c9watch` / `c9watch.exe` (it recognises its entries by name).
- **L2** Installer: one backup `hooks.c9watch-backup.json` (the output says
  it replaces an earlier one); the file keeps its permission bits; a file
  with other hard links is refused; a number that would not be written back
  exactly is refused; uninstall removes the file when install created it
  and only `{}` is left (no c9watch backup next to it); a group with a
  `matcher` is never treated as c9watch's; write errors name "the Codex
  hooks file" / "the Codex hooks backup" instead of the usage snapshot.
- **L3** Below the `metadata` ceiling a reported card's `id` / `sessionKey`
  are opaque (`reported-<hash>` / `reported:reported-<hash>`), stable
  across polls. Test:
  `below_metadata_a_reported_card_has_an_opaque_stable_id`.
- **L4** Not changed: a waiting reported session also disappears 1 hour
  after its last report. Listed below for the owner.
- **L5** A report dated up to 5 minutes ahead counts as age 0; one further
  ahead is not used and its file is removed at the next read.
- **L6** State file names are `<source>.<session lower case>.<8 hex of a
  hash of the exact id>.json`, so ids that differ only in case never share
  a file on a case-insensitive file system.
- **L7** `SessionStart` clears open waits.
- **L8** A payload past the 64 MiB limit is read to the end (the harness
  never sees a broken pipe) and ignored.
- **L9** Left as documented.
- **L10** Comments in `report.rs` / `source.rs` say the app lists reported
  sessions; `docs/cli.md` "Write path" names the Codex installer (explicit
  command only) and "Prints nothing" is qualified; `view` / `activity` on a
  reported key or id answer "a reported session has no conversation";
  `report --dry-run` alone reaches its own error; the capture guide tells
  the owner to delete `~/c9watch-hook-capture` afterwards.

New CLI strings in this round, **awaiting the owner's approval**:
- `a reported session has no conversation: c9watch keeps only its status`
- `This executable is named '<name>', not c9watch, … Nothing written.`
- `<file> has other hard links; c9watch leaves it untouched…`
- `<file> has a number c9watch could not write back exactly (<number>)…`
- `Written. The previous file is saved as <path> (replacing an earlier
  c9watch backup, if any).`
- `Removed the file: install had created it and nothing else is in it.`
- error labels `the Codex hooks file`, `the Codex hooks backup` (in
  `Cannot create <label>` and similar).
- macOS widget badge `REPORTED`.

### Merged with M4 (CLI contract v1) and M12 (tree)

- `report` prints no JSON: the hook and flag forms print nothing, and
  `--install` / `--uninstall` print text for a person, like `hooks` and
  `usage-bridge`. So there is no `report` schema file; `docs/cli-contract.md`
  lists the three forms with what is promised (empty stdout, exit codes).
- Exit codes follow the contract table. An invalid `--source`, `--session`,
  `--tool`, `--project` or `--state` value, `--tool` without
  `--state waiting`, and `--dry-run` without `--install`/`--uninstall` are
  usage errors (exit 2, parser text), checked before anything is read or
  written; they were JSON errors with exit 1 before. A state that cannot be
  written stays exit 1. `report --from` still always exits 0. `report` looks
  nothing up, so exit 4 does not apply. Tests:
  `cli::report::tests::invalid_report_arguments_are_usage_errors`,
  `cli_report` › `a_bad_flag_report_is_a_usage_error_and_writes_nothing`.
- Schema files (additive in v1): the shared `provider` definition names
  `reported` in every file that has it, the shared session definition
  gains `reportedSource` (`list`, `self`, `tree`, `wait`, `watch`), and
  `pid` says 0 also for reported sessions. Test:
  `cli::report::tests::reported_rows_match_the_schema_files` (list compact
  and full, self, tree; published and closed copies).
- `tree` shows a reported session as a root without children (it has no
  parent fields). Test: `cli_report` › `tree_shows_a_reported_session_as_a_root`.

### Merged with M2 (doctor, uncertain status) and M11 (alert rules)

- `Reported` is not a harness: it has no entry in `harness/registry.json`
  on purpose (the registry lists `SessionProvider::ALL`, which leaves it
  out). So `doctor`, `unreadableSources` and the Monitor hint never name
  it; `harness::entry` says so. The record-health reader treats it as
  having no records. Test:
  `harness::doctor::tests::reported_sessions_are_not_a_harness`.
  `doctor.schema.json`'s shared `provider` definition names `reported` like
  the others (the files must agree) and says `doctor` never lists it.
- A reported status is what the hook stated: `statusCertainty` is never
  set, so a reported card is never in the Unknown group and the widget
  never shows it as "Unknown". Reported rows are appended after
  `push_with_certainty`, which applies to adapter rows only; the Cursor
  row keeps both the report overlay and the certainty wrapper.
- Alert rules, by the data that exists (`AlertRule::supports`,
  `docs/alerts.md` note 8): `waiting` applies, counted from the start of
  the oldest open wait, or from the last change of state for
  `WaitingForInput` (a reported row's `last_message_ms`), so a later report
  that changes nothing does not restart it. `stalled` does not apply (a
  hook reports changes of state, not activity: a long `working` would be a
  false stall), nor `cost` and `error` (no data). Test:
  `session::report::tests::reported_sessions_alert_only_for_waiting_from_the_waits_start`
  (all rules on, a cost of $100 given for each key: one `waiting` alert
  only, at the right time), and the provider table test has a Reported
  column. Since a reported session disappears 1 hour after its last
  report, a `waiting` threshold over 60 minutes never fires for it.

### Captured Codex events, 2026-12-04

The owner captured real hook payloads from **Codex CLI 0.174.0 on macOS**
(launched with `-a on-request -s workspace-write`, `approvals_reviewer =
"user"`, `memories.enabled = false`), sanitized with a closed allowlist
(ids replaced by counters, paths and text replaced; event names, tool
names, `agent_id`, `permission_mode`, numbers kept). Folder:
`src-tauri/core/tests/fixtures/hook-events/captured-2026-12-04/`. `capture-notes.json` there has the timelines (arrival
offset per line) and the findings; the `.jsonl` files and the notes are
the records and are not edited. (The notes' `status` field still says
there is no manifest; it predates `manifest.json`.)

What the captures showed, against what c9watch assumed:

- **Confirmed.** `PermissionRequest` fires for every approval prompt,
  `Bash` (escalated command) and `apply_patch` (file outside the writable
  roots). The hook `session_id` of the main thread is the id in the
  rollout file name. Approved: no event arrives between `PermissionRequest`
  and the tool's `PostToolUse`. `PermissionRequest` has no `tool_use_id`
  (`PreToolUse`/`PostToolUse` have one).
- **Wrong: "PermissionRequest has no agent_id".** A subagent's
  `PermissionRequest` carries `agent_id` and `agent_type`, like all its
  events. Its `session_id` is the parent's, and its `transcript_path` is
  the **subagent's** rollout (so `report` keys it to the subagent's
  thread, which the Codex adapter lists as a child of the parent).
  `SubagentStop` is keyed to the parent and names the subagent's rollout
  in `agent_transcript_path`.
- **Denied on the main thread** (Esc at the prompt): Codex interrupts the
  turn; the only event is `Interrupt` (no `PostToolUse`, no
  `PreModelRequest`, no `Stop`). `approval-denied.jsonl` line 7.
- **Denied inside a subagent**: no event at all. The subagent's next
  `PreModelRequest` (same `agent_id`) came about 13-23 s after the denial,
  when the parent sent it a follow-up (`subagent-denied-then-approved.jsonl`
  lines 14 → 24).
- **The parent's turn can end before a subagent's approval**: `Stop` at
  line 46, the subagent's approval at about line 47, its `PostToolUse` at
  48, `SubagentStop` at 52.

What changed in the adapter (`session/report.rs`, `enrichment.rs`). The
first version (d647204) copied a subagent's waits onto the parent's
record; an independent review found that a main-thread `PostToolUse`
ended the copy, that the parent's prompt, interrupt or start cleared the
copy but not the subagent's record (the rows disagreed), that the copy
never aged out while the parent kept working, that a failed second write
could leave a wait on one side, and that one prompt notified twice. The
rules below are the version kept after the later reviews: a subagent's
wait is the subagent's row's only (8 says what was tried and removed).

1. **Round-3 rule removed.** "Any `PreModelRequest` ends every wait with no
   agent id" rested on the false premise. Its cost was real: a subagent's
   model request would end a real main-thread wait (test
   `a_main_thread_wait_survives_a_subagents_model_request`, recombined from
   captured lines, fails under the old rule). Now a `PreModelRequest`
   ends only the waits of the same agent (none = main thread). That is
   how a subagent's silent denial ends (captured lines 14 → 24).
2. **`PostToolUse` ends a wait of the same agent only** (none matches only
   none), for the same tool name. Before, it took the first wait with that
   tool name, whoever's it was. Tests (recombined):
   `recombined_a_tool_result_ends_only_a_wait_of_the_same_agent` (one
   record holding both waits),
   `recombined_a_main_thread_tool_result_leaves_a_subagents_wait`,
   `recombined_a_main_thread_tool_result_ends_only_its_own_wait`,
   `recombined_a_subagents_tool_result_ends_its_wait`.
3. **One record per event.** A subagent's events key to its own thread's
   record (their `transcript_path` is the subagent's rollout), and nothing
   is copied to the parent's record. `SubagentStop`, keyed to the parent,
   writes only the subagent's record (named by `agent_transcript_path`). So
   no failed second write can leave a wait on one side (test
   `a_subagents_wait_is_written_to_its_own_record_only`).
4. **A wait shows on the row whose record holds it, only**
   (`report::codex_wait`). A subagent's wait is on the subagent's record, so
   it shows on the subagent's row; the parent's row is not changed by it.
   The detection pass's `parent_thread_id` is used only to find the
   thread's ancestors for rule 6.
5. **How a wait ends**, every way:
   - main thread: its `PostToolUse` (same tool) or `PreModelRequest`, its
     `Stop`, `Interrupt` (captured: the only event of a main-thread
     denial), a prompt, a start, the session's end; its turn ending in the
     rollout more than 2 s after the wait began;
   - subagent: its own `PostToolUse` (same tool) or `PreModelRequest`
     (captured, lines 47 and 24), its `SubagentStop` (recombined: not
     captured while a wait was open); its thread no longer listed, or its
     own turn ending in its rollout after the wait began (not captured);
     **the parent's (or any ancestor's) prompt, `Interrupt`, start or end**
     (not captured; see 6); after **1 hour** (see 7);
   - not: the parent's `Stop` (captured: line 46 comes before the
     subagent's approval), the parent's own model requests or tool results.
6. **An ancestor's prompt, interrupt, start or end ends its subagents'
   waits** (`subagent_waits_cleared_ms` on the ancestor's record). What
   Codex does to a waiting subagent then is not captured. A wait is ended
   only when it began more than `CLEAR_SKEW_MS` (250 ms) before that event:
   the two come from different hook processes, so a tie or a small skew
   never hides a new prompt (test
   `a_parent_prompt_hides_a_subagent_wait_only_when_clearly_before_it`,
   with the literal values: the tie, 250 ms and 251 ms). This rule cannot
   leave a false "waiting"; it can hide a prompt that is in fact still up,
   until the subagent asks again (a new `PermissionRequest` shows at once)
   or, for an escalated command, the install-free 35 s guess on the
   subagent's row shows it. Keeping the wait instead could leave a false
   "waiting" for up to an hour. Tests:
   `recombined_the_parents_prompt_interrupt_start_or_end_ends_a_subagents_wait`
   (also checks that `Stop` does not, so treating `Interrupt` as `Stop`
   fails it), and two levels up:
   `a_grandchilds_wait_shows_on_its_own_row_and_any_ancestors_prompt_ends_it`.
   The ancestors are worked out once per poll, only when a report was read;
   the walk stops at 32 levels and at a cycle in `parent_thread_id`
   (`a_parent_cycle_is_cut`, `many_threads_are_read_fast`).
7. **A subagent's wait shows for at most 1 hour from when it began**
   (`SUBAGENT_WAIT_MAX_MS`), counted from the wait itself, not from the
   last report: a subagent denied that never continues sends nothing more,
   and its thread can stay listed. **Open for the owner** (the number).
   When the cap hides the wait, the row shows what c9watch shows with no
   hook, never a hook-based `Working` (`CodexWaits::own_capped`, test
   `a_capped_own_wait_is_flagged`); a `waiting` alert threshold over 60
   minutes cannot fire for a subagent's prompt (docs/alerts.md). Test:
   `a_subagents_wait_has_a_bounded_life`. A main-thread wait keeps the
   existing 24 h limit of a Codex report.
8. **The app's notifications, alerts and counts are unchanged.** The
   subagent's row is presented, notified and counted exactly as on main
   when the install-free 35 s guess shows a child thread's prompt; M10
   only makes that row's status exact and immediate. No special case in
   `transitions.rs`, `alerts.rs`, the stores, `status-utils.ts`, the widget
   or the CLI. One exception, in the Codex overlay: a row's reported wait
   sets `last_message_ms` to the wait's start, so the `waiting` alert
   counts from the wait, not from the rollout's last line (test
   `hook_replay::a_reported_wait_alerts_from_its_own_start`). Tests
   (pipeline: detection, reports, the unchanged notification and alert
   code): `a_captured_subagent_prompt_notifies_and_alerts_on_its_own_row`
   (the captured file: notifications at lines 14 and 30, on the subagent;
   the parent never shows NeedsAttention),
   `a_subagent_prompt_notifies_once_and_leaves_the_parent_row` (parent
   working, idle, waiting for its own prompt),
   `a_second_subagent_and_the_parents_own_prompt_each_notify_once`,
   `a_grandchild_or_an_orphan_subagent_notifies_once` (depth 2; the parent
   not listed); through the binary, `cli_report` ›
   `a_grandchilds_prompt_shows_on_its_own_row_only`.
   - **Tried and removed.** Three rounds showed a subagent's wait on its
     parent's row too (Codex shows the prompt in the parent's TUI, and the
     app nests the subagent in the parent's card), first with the parent
     notifying, then with the subagent notifying and the parent marked
     `attentionFrom`. Each round fixed one counting or notification gap
     and opened another (no notification when the parent was idle or
     already waiting, the parent's own prompt not notifying while it
     showed a subagent's, nested rows missing from the Monitor and popover
     counts). It is removed; see "Open for the owner".
   - A subagent event with no `transcript_path` is keyed to its
     `session_id` (the parent's thread): its wait shows on the parent as
     the parent's own, and ends with that subagent's next event keyed the
     same way (test
     `a_subagent_request_without_a_rollout_path_shows_on_the_parent_as_its_own`).
9. **The parent's turn end does not hide a subagent's wait** (captured:
   Stop before the approval). Test
   `a_subagents_wait_outlives_the_parents_turn_end` (captured lines 1-46;
   the listing and turn-end values are set by the test).

Replay (`session/hook_replay.rs`,
`hook_event_files_replay_to_the_expected_status`, and through the real
binary `cli_report` › `captured_codex_hook_files_run_end_to_end`): all five
captured files, with `captured-2026-12-04/manifest.json` (`"origin":
"captured"`, `harnessVersion` `0.174.0`). Expected statuses come from the
timelines in the notes, not from what the adapter printed. The replay
fixture is a mid-turn rollout, so after `Stop`, `Interrupt` or `SessionEnd`
only "not waiting for approval" is asserted.

- **Known mismatch** (manifest `knownMismatch`, checked by the replay:
  c9watch must still show `NeedsAttention` there, so the entry fails when
  it goes stale either way): `subagent-denied-then-approved.jsonl` lines
  15-23, the subagent. The notes settle them: the request was
  denied with Esc about 10 s after the prompt, so nothing waited
  (`notWaitingForApproval`). No event marks that denial; c9watch shows
  `NeedsAttention` until line 24 (40678 ms), about 13-23 s late.
- **Not asserted** (manifest `notAsserted`): the same file, lines 1-7 for
  the subagent (it did not exist yet).
- The parent's row is "not waiting for approval" throughout: the parent
  never asks for approval in that capture (the prompts at lines 14 and 30
  are the subagent's).

Cases covered by real data: approved (`approval-approved`), denied on the
main thread (`approval-denied`), `apply_patch` (`apply-patch-approval`),
tools with no approval (`tools-without-approval`), subagent denied then
approved, with the parent's `Stop` before the approval
(`subagent-denied-then-approved`). Rules tested only on recombined captured
lines (named `recombined_…`): `SubagentStop` ending a wait, a subagent's
`PostToolUse` alone, a main-thread tool run while a subagent waits, the
parent's prompt / interrupt / start / end while a subagent waits. The
overlay's turn-end and listing rules use captured lines with set values.
`docs/hook-capture-guide.md` lists the captures that would test these
directly. Not captured either: an interrupt with no prompt open, a subagent
run with no approval.

The synthetic Codex cases (`synthetic-from-docs/codex/`) were removed: the
captures cover the same four scenarios. The Cursor case stays there,
labelled synthetic (Cursor was never captured).

Accuracy matrix: the `Codex (hook)` cells now feed captured 0.174.0
events (ids replaced by the fixture's): working and idle from
`tools-without-approval` (lines 1-6, 1-9), waiting, killed and pid reuse
from `approval-approved` (lines 1-6), subagent from
`subagent-denied-then-approved` (lines 1-13). The `Cursor (hook)` cells
stay on payloads written from Cursor's docs.

**Background memory sessions.** The notes say a project-level hook also
fired for a background session Codex started by itself (cwd
`~/.codex/memories`, `permission_mode` `bypassPermissions`) while memories
were enabled, and that those events were left out of the files. Decision:
**no filter.**

- The mark is not reliable in the captures. No memory-session event is in
  them, so neither field can be checked. Within the captured files,
  `permission_mode` is missing on 44 of 92 lines (every `PreModelRequest`,
  `PostModelRequest` and `SessionEnd`), so a filter on it could not
  recognise those events. `cwd` is on every line, but a path under
  `~/.codex/memories` is a guess about where Codex puts that session, not
  a documented mark.
- What happens today, with no filter: a Codex report never makes a card by
  itself; it only changes the status of a session the Codex adapter
  already lists (test
  `a_report_for_a_session_the_adapter_does_not_list_makes_no_card`, with
  captured lines). A session in `bypassPermissions` mode is never asked for
  approval, so no `PermissionRequest` comes and no wait opens; it cannot
  show a false "waiting". The cost: `report` writes a small state file for
  it (source, id, state, times; no content), deleted after 7 days
  untouched.
- The option the owner leaned to (drop identified memory sessions, keep
  nothing on disk) can be added once a capture with memories enabled shows
  a field that marks every one of their events.

Version: the captures are from Codex 0.174.0; `harness/registry.json`
verifies Codex record files at 0.171.0 (minor line). The registry is not
changed: it is about rollout records, which these captures do not test.

**Grok Build was not captured** (not installed on the capture machine, per
the notes' `notCaptured`). M10 stays ⏸ for it: the roadmap's M10 line
asks for real hook-event replays from Grok Build as well ("Grok Build once its events are
captured"), and for its hook row in the accuracy matrix and in the check.
None of that exists.

### Ported onto the adapter contract (M7), 2026-12-04

M7 merged into main (adapter contract, `docs/adding-a-provider.md`). The
merge took main's generic code (`activity.rs`, `alerts.rs`,
`conversation.rs`, `local_index/import.rs`, `record_health.rs`,
`enrichment.rs`, the macOS widget's badge) and moved M10's provider
branches into adapters:

- `Reported` is an adapter (`session/adapters/reported.rs`):
  `data_sources: &[Reports]`, `detection: false`, `waiting_signal` and
  `wait_start` on, everything else off (no conversation, activity,
  history, cost, index or search; no open, stop or rename). Pinned in
  `every_capability_is_pinned`. Its rows come through
  `supplied_sessions` (the report's own row in the payload) and its
  `enrich` returns that row as it is (test
  `reported_rows_pass_through_the_adapter_unchanged`). Its conversation
  is the error `view` and `activity` already gave. Badge `REPORTED`
  (`badge_label`), which the widget shows as before; the widget's title
  falls back to the id for a reports-only provider, as before for
  `Reported`. It is registered after every harness, so its rows still
  come last, sorted by key.
- The Codex report overlay is in the Codex adapter's `enrich`, the
  Cursor one in Cursor's, with the same code: the wait on the owner's
  row only, no relay, the PostToolUse, Stop, Interrupt, SubagentStop,
  ancestor-clear and 1 h cap rules, and the alert clock
  (`last_message_ms`) from the row's own wait. `enrichment.rs` names no
  provider.

What the contract could not express, and the minimal extensions (each
tested):

1. **A provider that is not a harness.** The contract asked every
   adapter for its `registry.json` entry (`harness()`), and tests pinned
   the adapters to that registry. `Reported` is not a harness and must
   not show in `doctor`. Added `Capabilities::reports_only()`
   (`data_sources == [Reports]`): such a provider has no entry, generic
   code that reads entries skips it (`unreadable_sources_with`; the
   others are gated on capabilities it lacks), and
   `adapters_follow_the_harness_registry` compares the other adapters
   with the registry and pins the reports-only list to `[Reported]`,
   last. Test: `no_harness_entry_is_asked_of_a_reports_only_provider`
   (and doctor's `reported_sessions_are_not_a_harness`).
   `SessionProvider::ALL` still leaves it out (no `--provider` value);
   `ProviderFilter::ALL` now includes it, and any filter of named
   providers leaves it out, which replaces the branch's
   `ProviderFilter::is_all` (test
   `only_the_unfiltered_pass_includes_reported_sessions`).
2. **The `waiting` alert without record times.** The alert rules read
   `record_times` for both `stalled` and `waiting`; `Reported` supports
   `waiting` (from the wait's own start) but not `stalled`. Added the
   capability `wait_start`; `waiting` needs `record_times` or
   `wait_start` (`alert_rules_follow_the_capabilities`,
   `provider_support_matches_the_documented_table`).
3. **A card that depends on other sessions of the pass, and the
   reports.** The Codex overlay needs the reports and the tree of listed
   Codex threads. Added `EnrichContext::reports()` (read once per enrichment;
   none in unit tests) and `ProviderAdapter::enrich_pass`, which builds a
   provider's state for the pass from every detected session, read back
   with `EnrichContext::pass_state`. Codex builds its thread tree there,
   only when a report was read, as before. Tested by the pipeline tests
   in `hook_replay.rs`, `accuracy_matrix.rs` and `report_tests.rs`,
   unchanged.

The frontend's provider lists (`scripts/test-provider-registry.mjs`):
`Reported` is not in `PROVIDERS` (no filter entry) but is a provider a
card can have. The test now has a `REPORTS_ONLY` list (`reported`,
label `Reported`) that the full lists (`types.ts` `SessionProvider`,
`STALE_PROVIDER_NAMES`, the widget's colours) add after the registry's,
and checks that `provider.ts` knows it with its badge. No harness entry
was added.

One change in the app that comes with the contract: the poll now gets
reported rows from detection, so when only the primary provider's
detection fails and reported rows exist, the poll no longer freezes
the whole list. It lists the reported rows and the other providers'
cards, and still keeps the last Claude Code cards: they lose the live
mark from the first failed poll, become uncertain after the usual
number of failed polls, and `staleProviders` names `claudeCode` in
place of the whole-list stale mark. Reported waits that start during
the outage notify. A notice that came from the last Claude Code
diagnostics (Full Disk Access, hidden sessions) is not shown during the
outage. This is the path main already takes whenever another provider
has a session; with no reports the poll is unchanged. In that failure
case the CLI's `list` and `tree` put reported rows before Codex, Cursor
and Pi rows.

The report folder is read twice in a pass: once by the Reported
adapter's `supplied_sessions` and once for `EnrichContext::reports()`.
A report written between the two reads shows in one and not the other
for that pass; no status is wrong because of it. Open: read it once.

### Still unmet

The roadmap's M10 line carries the same list after its ⏸.

- The second harness (Grok Build): not captured (not installed on the
  capture machine), so no adapter, hook row, replay or check. This is what
  keeps M10 ⏸.
- Not blocking the ⏸, but not done: baselines for the two new visual
  tests (macOS workflow); the Swift widget change is not compiled here
  (macOS CI); the new on-screen strings await the owner's approval.

### Open for the owner

- Approval of the new on-screen strings above (both lists).
- A waiting reported session disappears 1 hour after its last report, like
  any other reported session (review L4). Keep, or keep waiting sessions
  longer?
- A subagent's silent denial shows as waiting for about 13-23 s in the
  capture (until its next model request). Accept, or capture more to find
  another end signal?
- The 1-hour limit on a subagent's wait (item 7 above), and the rule that
  the parent's prompt, interrupt, start or end ends its subagents' waits
  (item 6; not captured).
- Showing a subagent's prompt on its parent's card and in the top-level
  counts was tried and removed (item 8): every way of counting it once
  left a case with no notification or a wrong count. Doing it needs the
  extra captures in `docs/hook-capture-guide.md` (two prompts at once, a
  subagent of a subagent, an interrupt or a prompt while a subagent
  waits) and an owner decision on which row notifies and counts.
- Pre-existing on main, unchanged here: the Monitor's summary and the
  popover count top-level rows only (`visibleTopLevelSessionIds` in
  `+page.svelte`'s `filteredSessions` and the popover's `sessions`), so a
  nested Codex child's prompt, by the hook or by the 35 s guess, is not in
  those numbers. The attention inbox and count (`attentionCount`,
  `attentionInbox`) and the macOS widget count every row.
- Memory sessions: capture once with memories enabled (hooks on) if a
  filter is wanted; see above.
- Optional: an app button for the Codex installer (needs new on-screen
  strings).

## M11

Dated 2026-12-04. Alert rules. Design and provider table in
`docs/alerts.md`; the `alert` line in `docs/cli-events.md`.

### Data sources (first step)

| Rule | Data source | Claude Code | Codex | Cursor | Pi | OpenCode |
|---|---|---|---|---|---|---|
| `stalled` (Working, no new record for N min) | status and last record time (`modified`; for Claude Code the time of the last user or assistant record) | yes | yes | yes | yes | not applicable |
| `waiting` (waiting for the user N min) | status and last record time | yes | yes | yes | yes | not applicable |
| `cost` (session cost over N USD) | priced cost records, `cost::session_records_in` (the Cost tab's reader), every 60 s | yes | yes (priced models only) | not applicable | yes | not applicable |
| `error` (turn ended with an error) | the harness's error marker on the last message | yes | not applicable | not applicable | yes | not applicable |

- **The "ended with an error" signal was investigated, not guessed.**
  Claude Code: `isApiErrorMessage: true` on the synthetic assistant message
  of a failed model request, read in the Claude Code 2.1.336 binary
  installed on the build machine. Pi: `stopReason: "error"` (type
  `StopReason` in `@earendil-works/pi-ai` 1.8.0, fetched from npm). Codex:
  its error events are not written to the rollout
  (`codex-rs/rollout/src/policy.rs` on main, fetched from GitHub on
  2026-12-04), so not applicable. Cursor: nothing found. OpenCode: the
  OpenCode 2 database does record failures (corpus sample: `finish:
  "error"`, then an `idle` row with `outcome: "failed"`), but c9watch does
  not read that database before M8, so not applicable for now.
- **No corpus record has an error ending** for Claude Code or Pi (and none
  in this machine's own Claude Code transcripts). The tests use lines made
  from the shapes above and are named `synthetic_*`. No record was added to
  `tests/corpus/`.
- **"Ended with an error" means the last turn**, not the process: c9watch
  cannot see a process's exit status. The rule fires when the status is
  `WaitingForInput` and the last user or assistant message carries the
  marker; a retry that succeeded writes a later message.
- **OpenCode is not applicable for `stalled` and `waiting`** although its
  sessions have a `modified` time: it is a preview over HTTP, and what that
  time means was not checked against records. Revisit in M8.
- **The waiting time is counted from the last record**, not from the M13
  `waitingSince` (Claude Code and Codex only, and a full transcript read per
  poll). When an agent stops to wait, its last record is when it stopped.

### Design

- **One pure function:** `AlertState::evaluate(rules, inputs, costs,
  now_ms)` in `core/src/session/alerts.rs`. The app's poll and `watch` both
  call it through `run_alert_poll`, which hands each alert to a `deliver`
  callback (the notification entry).
- **De-duplication:** per (session key, rule) a mark holding the last
  episode that fired (or was already true when first seen). The episode is
  the last record time (`stalled`, `waiting`, `error`) or one fixed value
  (`cost`). An alert fires only when the condition is true for an episode
  other than the one in the mark; a false condition keeps the mark, so the
  same episode never fires twice (a status flip on the same record, a clock
  stepping back: review findings, fixed). A condition already true when a
  session is first seen, or right after its rule is turned on or its
  threshold changed, is recorded without an alert (as the status
  notifications seed their first poll). Unknown data (no cost read yet, a
  session missing from a cost read, a failed read, unhealthy source,
  unsupported provider) leaves the mark as it was. Sessions unseen for an
  hour are forgotten; shorter gaps (a provider that did not answer) keep
  the marks.
- **`cost` fires once per session per threshold**, even if the cost dips
  under it and rises again.
- **Last record time for Claude Code:** the `timestamp` of the last user
  or assistant record (new skipped field `Session.last_message_ms`, from
  `status::last_message_time_ms`, set in the Claude Code branch of
  `enrichment.rs`; used in `AlertInput::from_session`). Not the file time:
  `sessions-index.json` can be frozen, and the file time moves for lines
  that are not messages (c9watch's rename appends `custom-title`; Claude
  Code writes `permission-mode`, `mode`, `last-prompt`, `cost-state`,
  `bridge-session` lines), which re-fired the same error and wait (second
  review). Episodes are named by that time, and `since` in the `alert`
  line is it. `list` output is unchanged.
- **The `stalled` clock counts from the latest of the last message, the
  transcript file time (new skipped field `Session.transcript_modified_ms`,
  Claude Code; `AlertInput::last_write_ms`) and when the watcher saw the
  session turn `Working`.** Any write is activity for the clock, so a long
  tool run writing only `progress` lines is not a stall, and the few
  seconds of `Working` after a write (`recently_modified(8)`) are not one
  either. The episode stays the last message time, so such a write can
  only delay a stall alert by one threshold, never cause or repeat one: a
  false alert is worse than a hidden stall. `waiting` and `error` use the
  message time only.
- **An `error` ending with no record time** is cleared by the next false
  check, so a second such ending fires (it used to share one episode).
- **The error marker excludes `API Error: Request was aborted.`**, which
  Claude Code also flags as an API error when a request is cancelled on
  purpose (an interrupt, a parked in-process teammate). Other API errors
  count: server errors, rate-limit and usage-limit messages, refusals.
- **An error alert replaces "Reply ready"** for its session in the same
  poll, only when the alert was shown natively (not held back by the
  switch, the rule, the cooldown or a failed delivery). With the error rule
  off nothing changes.
- **`>=` for minutes, `>` for cost:** "at least N minutes"; "over N USD".
- **Defaults: every rule off** (hard stop: no change to the default
  interface). Thresholds when turned on: 15 min, 30 min, 5 USD.
- **Bounds:** `stalled` 1–180 min (under the 4 h window after which a
  working Codex, Cursor or Pi record is stale); `waiting` 1–1440 min;
  `cost` 0.01–10000 USD. Checked on save (all thresholds, on or off), by
  the `watch` flags, and in the form.
- **Uncertain or stale sessions:** only a `Fresh` source counts; `waiting`
  also takes `Stale` (Codex, Cursor and Pi mark an idle record stale after
  30 minutes). `Partial`, `Unavailable`, `Unknown` and no health never
  alert. `Connecting` never alerts on the status rules. In the app, kept
  Claude Code cards (Claude detection failing) are left out.
- **Costs are read on a thread of their own**, every 60 s and only while
  the cost rule is on, so the first full scan does not hold up a poll. It
  writes `~/.claude/cost-cache.json` and `~/.codex/c9watch-archive-cache.json`
  as the Cost tab and `c9watch cost` do, holds the Codex archive lock while
  it checks the rollouts (a known cost; see `docs/alerts.md`), and reads
  every Pi transcript. A failed or panicking read is logged ("the cost rule
  is not being checked") and makes the costs unknown until the next read
  succeeds; the thread lives on. A read still running when the rule is
  turned off is dropped (a generation counter), so old costs never come
  back when it is turned on again.
  Subagent transcripts are not counted, as in the Cost tab.
- **Settings live in `notifications.json`** under `alerts`, through the
  existing `get_notification_preferences` / `save_notification_preferences`
  commands. No new Tauri command, so no new registrations. Saving is
  strict; loading reads `alerts` leniently, one rule at a time (a bad value
  turns that rule off with its default threshold, logged), and never resets
  the other preferences.
- **Alerts use the existing notification path:** native through the master
  switch, sound and cooldown (`Event::Alert(rule)` beside the three status
  events). The desktop app is for macOS and its Settings › Notifications is
  shown only there, so the rules can be turned on only on macOS; on other
  platforms they are off unless `notifications.json` is edited by hand, and
  then the same gate applies. The web broadcast with an added `alert` field
  (the rule, class public) and `alertText` (the alert line alone, class
  metadata) in `gateway/session_fields.json`, so a web client without
  conversation access, which gets no `body`, still gets the alert. The
  alert line carries only the rule and its threshold; the session name is
  only in `body`.

### CLI

- **`watch` takes flags and does not read the app's settings:**
  `--alert-stalled <MINUTES>`, `--alert-waiting <MINUTES>`, `--alert-cost
  <USD>`, `--alert-error`. Without them nothing changes (no `alert` line,
  no cost read), so existing scripts and the goldens are unaffected, and
  the CLI never depends on the app (or a macOS config path).
- **The `alert` line** (`schema: 1`, `event: "alert"`): `rule`,
  `sessionId`, `sessionKey`, `provider`, `status`, `timestamp`; `since`
  and `minutes` (`stalled`, `waiting`), `since` (`error`), `costUsd` and
  `thresholdUsd` (`cost`). No `session` object: alerts carry no
  conversation text. `wait` is unchanged.
- **`--changes-only` and `--compact` do not change alert lines.**

### On-screen strings awaiting the owner's approval

- Settings › Notifications, a new group at the end of the form: `Alert
  rules`; `Each rule is off until you turn it on. Cost: Claude Code, Codex
  and Pi. Errors: Claude Code and Pi.`; `No new activity while working
  for` … `min`; `Waiting for you for` … `min`; `Session cost over` …
  `USD`; `Turn ended with an error`; the existing `On` / `Off`; errors
  `Enter whole minutes from 1 to 180.`, `Enter whole minutes from 1 to
  1440.`, `Enter an amount from 0.01 to 10000.`; accessible names of the
  two rule switches whose text differs from their label: `No new activity
  while working` and `Waiting for you` (the cost and error switches reuse
  `Session cost over` and `Turn ended with an error`). Each error message
  is tied to its field with `aria-describedby`, and the field is marked
  `aria-invalid` while the value is out of bounds.
- Notification lines: `No new activity for {n} min`, `Waiting for you for
  {n} min`, `Cost over ${amount}` (two decimals), `Turn ended with an
  error`. macOS body `{line} · {provider} · {project}`; web body `{session
  name}: {line}`, and `alertText` `{line}` for clients without
  conversation access. Titles are the existing ones.
- Save errors (only reachable by bypassing the form):
  `No-activity alert must be from 1 to 180 minutes`, `Waiting alert must
  be from 1 to 1440 minutes`, `Cost alert must be from 0.01 to 10000 USD`.
  The `watch` flags are checked by the argument parser instead (contract
  v1, M4): a value out of bounds is a usage error, exit 2, with the
  parser's text (`expected whole minutes from 1 to 180`, `expected US
  dollars from 0.01 to 10000`); not promised wording. The `alert` line and
  its fields are additive entries in `docs/schema/watch.schema.json`
  (checked by `cli::contract` test `alert_lines_match_the_watch_schema`)
  and listed in `docs/cli-contract.md`.

### Not done / open for the owner

- The screen check of the Settings group and a real notification need a
  Mac. The group sits below the fold of the 900×600 `settings-notifications`
  screenshot.
- Real records that end with an error, for Claude Code and Pi, to replace
  the synthetic lines.
- Codex and Cursor `error`, and OpenCode for all rules: no data today.
- Whether the first poll should also alert on conditions already true (now:
  no). Besides a session that was already waiting when the app started,
  this also hides: a session already over the cost threshold when the
  first cost read finishes; a source that turns fresh while the condition
  already holds; and turning a rule on, or lowering a threshold, while the
  condition holds.
- The on-screen strings above.
- Show in the app when cost reads keep failing: today only the log says
  that the cost rule is not being checked.

## M12

Dated 2026-12-04.

### What links what (read from the code first)

| Child | Field on the child | Parent | Where it is produced |
|---|---|---|---|
| Claude Code subagent (Agent or Task tool call) | none: the `tool_use` in the parent's transcript, done when its `tool_result` appears | the Claude Code session whose transcript holds the call | `session/subagents.rs` (`all_subagents_by_session`) |
| Claude Code agent-team teammate | `teammate.leadSessionId` (from the process's `--parent-session-id`) | `claudeCode:<leadSessionId>` | `session/teammates.rs`, `detector_cli.rs` (`teammate_sessions`) |
| Codex spawned thread | `agentKind: subagent` with `parentThreadId` (`source.subagent.thread_spawn.parent_thread_id`) and `rootSessionId` (`session_id`) | `codex:<id>` | `session/codex.rs` (`apply_session_meta`) |
| Cursor subagent chat | `agentKind: subagent`, `parentThreadId` (the folder `agent-transcripts/<parent>/subagents/<child>.jsonl`) | `cursor:<id>` | `session/cursor.rs` |
| OpenCode child session | `agentKind: subagent`, `parentThreadId` (the server's `parentID`, scoped by directory) | `opencode:<id>` | `session/opencode.rs` |

Not linkable, so never a child: Pi (every session is a root); Claude Code
sessions started by another program (Agent SDK, `claude -p`): they record no
parent; a Codex thread started from Claude Code (`originator: Claude Code`,
`surface: integration`): it does not name the Claude Code session; any link
across providers; Codex internal threads (guardian, review), which detection
does not list. A Claude Code subagent's own transcript
(`<session>/subagents/agent-<id>.jsonl`) is not a session in `list`, so a
subagent is a node of its own kind, not a session. `agentPath` is read but
not used for links: it names a place in the agent tree, not a session id.

### CLI

- **`c9watch tree` is one JSON object** `{schema: 1, roots, sessions, subagents, diagnostics}` (`diagnostics` added after review); nodes have `key`, `type`, `provider`, `id`, `status` or `subagentStatus`, `relation` and `via` (children), `missingParent` (roots), `session` or the subagent fields, and `children` (always present). `TREE_SCHEMA = 1`, additive like the other schemas.
- **Subagent keys are `<parent sessionKey>#<tool use id>`.** They are not session keys; `view` does not take them.
- **`subagentStatus` is its own field** (`running`, `completed`, as `SubagentInfo` serializes it), so the four session status values are untouched.
- **`--compact`** prints `list --compact`'s session object and drops subagent descriptions; without it the session object is `list`'s full form. No text form: no other command has one, and `--pretty` stays pretty-printed JSON.
- **`--provider`** is accepted, as on the other detection commands. No `--project`.
- **A child hangs under the first live parent it records**, in this order: `teammate.leadSessionId`, `parentThreadId`, `rootSessionId`. A Codex thread whose parent has stopped hangs under its root. With none live, it is a root with `missingParent` (the first recorded parent).
- **Order:** roots and child sessions by key (byte order); subagents after child sessions, in transcript order. A loop of links is cut at the smallest key.
- **Subagents** are those `all_subagents_by_session` returns (running, and completed in the last 60 s), and only under a live parent. Since the Mac acceptance of 2026-12-05 this includes subagents launched inside another tool call (a REPL call, Claude Code 2.1.337), which no Agent/Task call shows: read from `<session>/subagents/agent-<id>.meta.json` (`toolUseId`, `enclosingToolUseId`, `agentType`, `description`, `finished`), skipping any whose `toolUseId` or `enclosingToolUseId` is an Agent/Task call already found. `activity` counts them too. An unfinished one not written for 10 minutes is left out.
- **No new Tauri command.** The Monitor builds its tree in TypeScript (`src/lib/session-tree.ts`) from the sessions and subagents it already has; `scripts/test-session-tree.mjs` checks it against the Rust golden. Chosen over a shared Rust function behind a new IPC command so that the default view makes no new calls and remote clients need nothing new. The cost is two copies of the rules, pinned by that test.

### `wait --children`

- **Addressed node:** the one live session `<session>` resolves to, as plain `wait`. Its subtree is waited for, not its parent.
- **Members:** the addressed session; any live session that records a member as parent (live or not); subagents of member Claude Code sessions. Sticky: a member that stops stays a member (stopped).
- **`done`:** no member session `Working` and no member subagent `running`, in one poll; met at once when that is so at the start (as plain `done`). `Connecting` is not working.
- **`ended`:** no member session live and no member subagent running. `needs-input` and `any-change` with `--children` are an error (exit 1): what they would mean for a tree is not defined.
- **Exit codes:** 0, 4 (no single live session matches; also a subagent key, which is not a session), 124, 1; 2 only for usage errors, as for every command; 3 is not used. 4 follows the owner's decision of 2026-12-04, which M4 made for plain `wait`; since the merge of main, both use the one constant `watch::EXIT_NOT_FOUND`.
- **Contract v1 (merge of main, after M4).** `tree` gets `schema` from `contract::versioned`, like the other object outputs, and its schema is `docs/schema/tree.schema.json` (`c9watch schema tree`). Its `$defs` for sessions, statuses and diagnostics are copies of `list.schema.json`'s, as the other schema files do. `wait --children` lines stay in `wait.schema.json`: `nodes` and `$defs/treeNode` were added, and the event list names `tree_done` and `tree_ended`; no new schema number, as new fields and event kinds are additive. `cli-golden/tree.json` now has `schema` first, as `tree` prints it.
- **Output:** one line, `event: tree_done` or `tree_ended`, with `sessionId`, `sessionKey`, `nodes` (every member seen) and `timestamp`; `schema` is the event schema (1).
- **Known limits:** a child that starts after the condition was met is not waited for; a Claude Code subagent is seen only while its parent is live (its running entries are dropped with the parent).

### Fixed data

- **The roadmap's fixed data is synthetic**: `src-tauri/core/tests/fixtures/synthetic-tree/input.json` (marked `_synthetic`). The corpus under `tests/corpus/` has no subagent, teammate or Codex child thread, and nothing was added there. It holds a Claude Code lead with two subagents and a teammate, a teammate whose lead is not live, a Codex root with a child thread and a thread whose parent is gone (linked by `rootSessionId`), a running subagent of a session that is not live, and a Pi session.
- **`cli-golden/tree.json`** is that data through `tree_json` (compact session objects), written by the core test `session::tree::tests::synthetic_tree_matches_the_golden`, not by running the binary: a live teammate needs a real teammate process. `cli-golden/tree-claude-code-subagent.json` and `wait-children-done.json` come from the real binary in `cli_golden.rs`, with a synthetic transcript written by the test.
- **Golden files written by `UPDATE_GOLDEN=1`** for the M12 goldens only (`tree.json`, `tree-claude-code-subagent.json`, `tree-claude-code-subagent-stale.json`, `wait-children-stale.json`, `wait-children-done.json`); no golden from before M12 changed.
- **Shared rule cases** (after review): `synthetic-tree/cases.json`, 17 hand-written cases with their expected trees, run by both `session::tree::tests::shared_cases_give_the_expected_trees` and `scripts/test-session-tree.mjs`.

### Monitor

- **Opt-in, offered as a fourth entry of the sort menu, `Tree`.** It is the only place that adds no pixels to the default screen: a new view button would widen the header on every Monitor screen. Picking a view button leaves the tree; the choice is remembered in `monitorSort` like the other entries. This puts a view in a menu labelled "Sort sessions" (see open questions). After review: choosing the tree keeps the list sort, and leaving it (a sort or a view button) brings that sort back; it is saved in `monitorSortBeforeTree`, and a `monitorSort` of `tree` saved by the first version still loads (`src/lib/monitor-sort.ts`).
- **Desktop only (after review).** The remote web client is not offered `Tree`: it receives no subagents (the store is desktop-only) and its session payload may leave out teammate links, so its tree would show less than the desktop's. A `tree` saved on a remote client loads as its list sort. One condition, `monitorSortOptions(desktop)`, tested in `scripts/test-session-tree.mjs`.
- **The tree view lists child sessions as rows of their own**; the other views keep nesting Codex child threads in their parent's card, unchanged. Roots follow the attention order of the other views; children follow the tree's order.
- **Subagent polling** runs only while the tree view is shown (the component subscribes, not the page).
- **Status words are the existing ones** (`getSessionStatusLabel`, `getSubagentStatusLabel`); `MATE` is the card's existing teammate badge.
- **`missingParent` is not shown on screen** (it would need a new string).
- **New visual test** `monitor tab › tree view: children under the session that started them` uses `snapOrSkipWithoutBaseline` (`monitor-tree.png`, macOS baseline still to be made). Its extra fixture sessions (`tests/visual/classic/fixtures/tree.ts`) are served only with the harness option `tree`.

### On-screen strings (the owner approves wording)

- Sort menu option: `Tree`.
- Relation badges on child rows: `SUBAGENT`, `THREAD` (new); `MATE` (already on cards).
- Accessible name of the list: `Session tree`.
- Everything else on a row is existing text: the session title, provider badge, project name, `getSessionStatusLabel` / `getSubagentStatusLabel` words, a subagent's description and agent type, and the connector glyphs `├─` / `└─`.

### Open for the owner

- Where the tree view is offered: in the sort menu (no change to the default screen) or as a fourth view button (changes the header on every screen, so a change to the default interface).
- Whether the on-screen strings above are right.
- Whether `wait --children` should also accept `needs-input` ("tell me when anything in the tree needs me").
- The macOS visual baseline `monitor-tree.png`, and the screen check on a Mac.
- Known and left as they are (review L3): the Compact toggle stays in the header while the tree is shown, where it changes nothing; the StatusBar count still counts top-level sessions only, not the child sessions and subagents the tree shows.

### After the independent review (2026-12-04)

- **Stale subagent calls (M1).** A Claude Code subagent call is `running` until its `tool_result`; one that never gets it stayed `running` for good, so `wait --children --until done` never ended. `subagents.rs` keeps that status for the rest of the app. In the same raw pass over the transcript it already makes (no extra read or parse), it now also notes whether a turn boundary follows the call: `SubagentInfo::turn_ended_after`, not sent to the app (`skip_serializing`). The signal is `claude_activity::is_turn_boundary`, the activity timeline's own rules, read line by line: a non-sidechain line that is a prompt (a `user` line, not `isMeta` or a compaction summary, with no `tool_result`, whose text is not system content), an interrupt line, an assistant line with `stop_reason: "end_turn"`, or a `system` `turn_duration` line. A test checks that it agrees with the timeline line by line. `tree` prints such a call with `subagentStatus: "running"` and `stale: true` (left out when false); `wait --children` does not wait for it, for `done` or `ended`. A call that really runs keeps the parent's turn open, so no boundary follows it. Not mirrored in the Monitor: the app is not sent the field, so the tree view shows such a call as running, like the cards. Limit: a parent that hangs or crashes mid-call, with nothing written after it, still leaves its call `running`; the docs recommend `--timeout`.
- **Golden test rebuilt (M1).** `tree_and_wait_children_follow_a_running_subagent` now shows that the boundary, not the age, decides: the same 2026-01-01 call is waited for (exit 124), then a later prompt and `end_turn` without a result make it `stale` (`tree-claude-code-subagent-stale.json`, `wait-children-stale.json`, exit 0), a new call after that is waited for again (124), and its result ends the wait (`wait-children-done.json`).
- **Key order (L4).** The TypeScript copy compares keys in code point order, which is the UTF-8 byte order Rust uses; it used UTF-16 code units, which put characters above U+FFFF before U+E000..U+FFFF.
- **`diagnostics` (L6).** `tree` prints `list`'s `diagnostics` object, same shape and omission rules.
- **Subagent keys (L5).** `<parent key>#<tool use id>` is a label: not parsed back (`#` may be in a tool use id), and it could equal a session key only if a session id held `#`, which no provider's ids in the corpus do (Claude Code and Codex write UUIDs).
- **Depth (L5).** Building the tree, rendering it and dropping it no longer recurse (tested at 3,000 levels in a 2 MiB test-thread stack). Printing and dropping the nested JSON value recurse inside serde_json (tested at 500 levels there; the CLI runs on the main thread). The TypeScript copy recurses; JavaScript's stack takes thousands of levels.
- **Accessibility (L2).** The tree view is nested lists (`ul` > `li` > `ul`), so assistive technology reads each row's level, position and count; a row whose title opens the conversation is a native button in the tab order, shows the dense board's focus mark (an inset `--border-focus` line on the row) and opens with Enter. No new visible strings. Found while testing, not changed (it is the default Monitor's behaviour): on the Monitor, Tab and Shift+Tab are the app's shortcut that opens the first session needing attention (`handleKeydown` in `+page.svelte`), so while any session waits, Tab does not move focus through the Monitor at all, in any view. Open for the owner.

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

### Horizontal timeline (separate PR)

Dated 2026-12-04. Owner's instruction: the horizontal timeline is its own PR, its data uses the activity contract; reference branch `feature/session-timeline-polish` (`SessionTimeline.svelte`, `src/lib/timeline.ts`).

- **Placement as in the reference:** a `Conversation` / `Timeline` switch; the timeline takes the conversation's place (the conversation stays mounted, hidden, so its scroll is kept); its event inspector takes the Navigation panel's place in the side column. History has no timeline (nor in the reference).
- **Switch in the side column, not the header (owner, 2026-12-04):** the header was crowded, so the switch is the fixed first row of the right-hand side column, above Navigation / Subagents / the activity summary (or the event inspector while the timeline is open): full column width, two equal tabs, sticky while the column scrolls; when a tab is too narrow for its label and counts (the column near its 240 px minimum, large counts), its counts go together onto a second line. The header is back to its layout before the switch. Shown only when the Timeline tab exists and no subagent preview is open; the narrow layout has no side column and no switch.
- **Data:** only the activity the expanded card already holds from the activity store (`$lib/stores/activity`, unchanged); no second subscription, no second IPC path, no conversation fallback, no runtime subagent or worker merge (the reference added those). Mapping in `timelineFromActivity` (rules at the top of `src/lib/timeline.ts`): turns are prompt → turn end segments; an aborted turn is `interrupted`; an open turn spans to its last event, has no duration, and is `running` only when it is the last turn of a working session; an event without a duration is a point (a label-wide clip at its time, duration `—`); an end before its start counts as missing; an open wait (`waitingSince`) is not shown; unknown kinds and unparsable times are left out.
- **Tracks renamed to what the contract holds:** `Turns`, `Commands`, `Files`, `Agents`, `Waits` (the reference: Conversation, Commands & tools, Files, Agents, Attention). Waits use the muted bar, not the reference's red Attention colour; red stays for failed events. A `Waits` filter chip was added (the reference hid Attention's chip).
- **Read policy unchanged:** the card's own subscription and refresh (see "UI direction changed by the owner") feed the timeline. While the Timeline is the visible view of a wide card, refreshes are `fast`, as with the tool rows shown (`activityRefreshFor`'s `timelineOpen`), whatever the summary panel does, so a live timeline keeps updating; the narrow layout still reads nothing; otherwise the pace is the base's (fast with tool rows, slow with only the summary panel open, none when it is collapsed). The narrow layout reads nothing, so it has no Timeline tab; remote clients get no activity, so no tab either.
- **Layout changes from the reference (after review):**
  - *Compression:* the reference compressed every stretch over two minutes to 30 s. Here a stretch is compressed only when no recorded span covers it (a span with a known start and end: a closed turn, a command or subagent with a duration, a wait; an open turn's end is only its last event, so it does not count). Inside a span the time is to scale, so a 30-minute command is never drawn narrower than a 119 s one. Every compressed stretch keeps its `+{d} idle` marker.
  - *Clip placement:* a clip always starts at its time. When the last clips' labels run past the scale's end, the canvas grows on the right to fit them. The reference cut them to no width; the first version of this PR moved them left.
  - *Large sessions:* lanes are first fit as in the reference, in O(n log n) with heaps. The event under the playhead is found by binary search over precomputed positions. Layout does not depend on the playhead. Only clips near the viewport are drawn (horizontally and vertically, 800 px beyond each side), plus the selected and the focused clip. Tab order is track by track, left to right among the drawn clips. Left and right arrows on a clip move to the previous or next clip of its track, drawn or not.
  - *Times:* clock times use en-US (`03:07 PM`, the conversation's helper; with seconds in clip labels and the playback time). When a session runs over more than one calendar day, a ruler tick that starts a new day carries the date (`Jan 3 08:00 AM`). The inspector and the content text use one duration formatter (`formatActivityDuration`).
- **Running rule:** a `pending` call is `running` only when it belongs to the last turn, that turn has no turn end yet, and the session is working; otherwise it reads `Pending`. A subagent's content text says `running` exactly when its status is `Running`. The mapping never throws on any JSON: a time a Date cannot hold (a huge duration) counts as missing.
- **Space:** Space plays and pauses the replay only when focus is on the page itself or inside the canvas and playback area (the canvas can take focus). It never acts on a button, link, `summary`, tab, `[role=button]`, field or editable text, which keep Space for themselves.
- **A subagent preview** replaces the visible view only; the session's saved Conversation/Timeline choice stays and comes back when the preview closes.
- **Left out:** the reference's Result tab and "Open in conversation" link (the contract has no tool output and no message index), its conversation-derived "Partial coverage" mode, loading and error states (the store gives a value or nothing), the mobile filter sheet and the non-docked inspector (never shown here), and folding the chat tools while the timeline is open.
- **No new colours or fonts.** All tokens exist in `src/app.css`; the reference's literal `rgba(255, 255, 255, 0.1)` and `0.03` hovers are kept.
- **New on-screen strings** (the owner approves wording): tabs `Conversation`, `Timeline` with counts (the Timeline tab shows the event count and, only when there are failed events, their count in red), `Session preview mode`; tab names for screen readers `Conversation, {n} message(s)`, `Timeline, {n} event(s)` plus `, {n} error(s)` when there are any; toolbar `All`, `Turns`, `Cmds`, `Files`, `Agents`, `Waits`, `Errors`, `SEARCH EVENTS…`, `All actors`; tracks `Turns`, `Commands`, `Files`, `Agents`, `Waits`, `{n}/{m} event(s)`; `+{duration} idle`; `No events match the current filters.`, `Clear filters`; playback `1×` `4×` `16×`, `Follow live`, `Live` (its short form, in the markup but hidden at every width this layout has); ruler dates `Jan 3`; inspector `Event`, `Recorded`, tabs `summary` `payload` `schema` `timing`, `Metadata`, `Kind`, `Title`, `Hierarchy`, `Status`, `Actor`, `Tool`, `Content`, `Payload`, `Timing`, `Started`, `Duration`, `Source`, `Session timestamps`, `In progress`, `—`, `Recorded paths`, `Files`, `From tool arguments; this does not prove the final filesystem state.`, `c9watch's short description of this tool, not a provider schema.`, `Select an event to inspect`; three tool descriptions, for the tools the contract records: `Execute a shell command and return stdout/stderr.`, `Write file contents. The path comes from recorded tool arguments.`, `Change files by replacing text or applying a patch. A patch can also add and delete files.`; kinds `TURN`, `COMMAND`, `FILE`, `AGENT`, `WAIT`; hierarchy `Turn {n}`, `Turn {n} › Command|File|Subagent|Wait`, `Session › …`; statuses `Recorded`, `Running`, `Success`, `Error`, `Pending`, `Interrupted`; clips and inspector content `Turn {n}`, `Turn ended`, `Turn interrupted`, `Waited for you`, `Waited on a question`, `Subagent`, `(command text not recorded)`, `failed`, `running`, durations and the turn's cost (`USD pricing unavailable` when unpriced), joined by ` · ` (these were the panel's list wording, removed from the panel, now kept in `src/lib/timeline.ts`). Screen-reader labels as in the reference; the canvas region is `Timeline canvas. Scroll horizontally to view all events.` and `{a} of {n} timeline event(s) visible.`
- **Open questions for the owner** (kept as ported, not changed in review): points (events without a duration) drawn as label-wide clips; `Recorded` as the neutral status, script call sites included; the inspector tab name `schema`; the vertical wheel always zooming (inherited); chat tools not folded while the timeline is open; the `Waits` chip; the track names; the narrow layout (no Timeline tab).
- **Visual baselines:** `tests/visual/classic/timeline.spec.ts` adds `overlay-timeline` and `overlay-timeline-inspect`, compared only once made on macOS (skip with a warning until then). `overlay-activity.png` and `overlay-activity-tool-rows.png` (neither committed yet) show the switch at the top of the side column. No committed baseline changes.

## M14

Dated 2026-12-04.

- **Storage is one SQLite file** at `dirs::data_dir()/com.minchenlee.c9watch/local-index.sqlite3`, through the existing `rusqlite` (bundled) dependency. The folder name is the Tauri bundle identifier, so it is the app's `app_data_dir()` (a test reads `tauri.conf.json`; on macOS it is also where the settings JSON lives). When the folder is missing it is created with mode 0700; the file is created with mode 0600. An existing folder keeps its mode. Every function takes the path as an argument, so tests use temp paths only.
- **The index is not a cache.** Nothing deletes or rebuilds the file. Migrations are forward-only on `PRAGMA user_version` and only add. A file with a newer version opens read-only: it is read, and every write returns an error. A database without the index's version that already has tables, or a file that is not a database, is an error and is left as it is.
- **WAL, busy timeouts, `secure_delete`.** WAL mode; 5 s busy timeout for writers, 100 ms for the read-only handle that request paths use; each write is one `BEGIN IMMEDIATE` transaction. `secure_delete` is on for writers, so deleted rows are zeroed. `clear` deletes the rows, then checkpoints (TRUNCATE), runs `VACUUM`, and checkpoints again, best effort.
- **What is stored:** per session the key, project and project name, surface, agent kind, parent id, a title column (empty: see the title policy), start and last-activity times, the source path with size and mtime, the gone time, and the M13 activity summary (with `waitingSince` cleared and `filesChanged` capped at 500 paths plus the full count); per session, day and model the cost row of `SessionCostRecord` without `session_name`; `meta` with the retention and the last prune and import times. **Never stored:** prompts, `display`, `firstPrompt`, cost `session_name`, messages, tool input or output, activity events, command text, subagent descriptions. The write API has no field for them.
- **Title policy: no title is stored (pending the owner).** Every title field is `conversation` class in `gateway/session_fields.json`, and decision 7 names "title" without saying which. The first version stored Claude Code `custom-title` as "typed by the user". The review checked Claude Code 2.1.42 (`cli.js` of the npm package): its one `custom-title` writer has three callers, and the record does not say which wrote it:
  1. `/rename <name>`, and renaming in the resume picker: the text the user typed.
  2. `/rename` with no argument: a kebab-case name a model generates from the conversation.
  3. `/fork` with no name: the first user message, cut to 100 characters, plus " (Fork)", so prompt text.

  So `custom-title` can hold prompt text, which decision 7 forbids. Conservative default: `title_source_is_storable` returns false for every source (Claude Code `custom-title`, AI titles, Codex thread names and Cursor chat names, prompt prefixes). The enum, `IndexTitle`, the `title`/`title_source` columns and the switch stay. The import does not read the transcript for `custom-title` (the code path stays behind the switch). A stored title from an earlier build is never read back. Every writable open runs one `UPDATE sessions SET title = NULL, title_source = NULL` over the titles the policy refuses (all today), gone rows included, which are never upserted (checked with a `SELECT` first, so a normal open takes no write lock); an upsert also writes `NULL` over it. The text leaves the files when the last connection closes: that checkpoint copies the new pages into the database (`secure_delete` on) and removes the `-wal`. c9watch's fallback files `~/.claude/session-monitor-titles.json` and `session-monitor-names.json` are not read either: they come from a fixed path under the real home (`custom_names.rs`), not the home the import reads. Gone rows show no title: History shows the project and "Prompt not kept", the gone overlay is headed with the project name; the CLI prints `sessionName: ""` in `cost`, and the app's Cost tab falls back to the session id prefix. **Open question for the owner:** store `custom-title` anyway (most are typed, and accept that `/fork` and `/rename` without a name put prompt-derived or generated text there), or keep no title. Turning it on is one line in `title_source_is_storable`, plus a test update.
- **Retention default: 365 days (pending the owner).** Counted from the last activity, else the start, else the first-indexed time. `NULL` keeps forever; 0 is refused. The default applies while the setting was never written.
- **Pruning goes by age only**, gone and present sessions alike: a session older than the retention is removed even if its transcript still exists (it still shows from the transcript). A session exactly at the cutoff stays. An import does not add a session that is already older than the retention. Pruning is `prune(now_ms)` with the clock passed in.
- **`merge_cost_days` replaces cost rows per date and never drops a stored day** (was `replace_cost_days`, which replaced a session's rows as a whole; changed after the review). Rows with the same date and model are summed first. Per (session, date), the day's total tokens (summed over models) are compared, live against stored: the stored rows stay when the stored total is greater, otherwise the live rows replace them (equal totals take live). The whole day is replaced or kept, never a mix of models from both sides, so a day whose primary model changed is not counted twice. Stored dates the live list does not name are kept. This covers a Codex thread whose two rollout files share a date, one of them deleted: the live day shrinks, the stored day stays. Known imprecision: the kept day is the larger of the two, not their union; a day that lost one file and gained usage in the other keeps whichever side is larger. A stored day goes away only through `prune` and `clear`: the live set of a session shrinks when one of its source files is deleted (a Codex thread with two rollout files) or a folder cannot be read for a moment. An empty list is a no-op. The comparison counts costs equal within 1e-9 of the larger cost (absolute below 1 USD): the Claude Code cost cache reads costs back a few ULPs off, and without this a second import over unchanged files rewrote the rows.
- **Upsert merge rules.** A `None` or empty value never replaces a stored one (the title is the exception: a title whose source the policy refuses is written as `NULL` at the next upsert). `started_ms` keeps the earliest and `last_activity_ms` the latest value seen; `first_indexed_ms` is written once. A new source path replaces the old one; size and mtime are kept only when the path is the same. Upserts never touch the gone mark or the activity summary.
- **Import design.** A metadata pass reads the sessions History and Cost show today with their own loaders (Claude Code, Codex, Cursor, Pi; OpenCode has neither and is skipped), writes metadata and cost rows, marks a session gone when its recorded source path is NotFound (present again when it is back), prunes, and records the import time. An activity pass then reads the summaries of Claude Code and Codex sessions whose source fingerprint (path, size, mtime, stored summary version) changed, oldest source first, within an optional time budget that always lets one source through. Sources modified within 10 minutes of the pass are left for a later pass. A source the extractor cannot read is counted and retried next pass (no fingerprint is written). If a provider's root folder exists but cannot be listed, none of its sessions is marked gone (the listing is injected in tests, which run as root). A Claude Code session that only the cost cache still knows (its transcript is in no project folder) is recorded with the path its transcript would have, `projects/<encoded cwd>/<id>.jsonl`, so the sweep marks it gone and the read rule shows it, and its cost survives a rebuild of the cost cache; that path never replaces a source an earlier pass found; a record without a cwd gets no source (never marked gone). On a pass whose clock is plausible (see the clock entry), record times later than the clock are clamped to it, so one future timestamp cannot pin a row past the retention; on any other pass nothing is clamped, sessions are not skipped for age, and rows are written with the later of the clock and the anchor, so a clock reset to the past dates nothing back. The Claude Code `custom-title` is not read while the title policy stores none; when it does, it is read again only when the transcript's size or mtime changed (it parses the whole file). Gone and present are decided by one function for the import and the read path (`source_state`): it follows symbolic links, so a link whose target is deleted is gone on both sides.
- **Files an import writes besides the index:** the Claude Code cost cache (at the caller's path: `~/.claude/cost-cache.json` for the app and `index update`) when a transcript changed, and `~/.codex/c9watch-archive-cache.json` when a rollout changed, through the loaders History and Cost already use. No new kind of content goes into either.
- **Read rule.** A row from the index is added to History, Cost or Activity only when its `provider:id` is absent from the live result, it carries the gone mark, and its recorded source path is NotFound right now (an existing or uncheckable path is not brought back). Known limit, not handled: the per-date rules assume live loaders and stored rows date a usage alike (today the UTC `YYYY-MM-DD` prefix of the record timestamp for every loader, pinned by `every_loader_dates_records_by_the_utc_prefix_of_the_timestamp`); if a loader's bucketing changed, a fully live session would get its old stored dates added beside the same usage under the new dates. Cost adds a per-date rule for a session that is partly live: its stored days whose date none of its live records has are added, marked `sourceGone`, with the session fields of a live record; a date present on both sides is taken whole from the side with more total tokens, as in `merge_cost_days` (equal takes live), and stored rows that win are marked `sourceGone`. Consequences: a deletion is visible only after the next import; a live cost day wins over the stored one unless it has fewer tokens (the Claude Code cost cache keeps records of deleted transcripts); the cost merge looks the gone sessions up in a map and fetches their days in chunked queries (it was quadratic: about 14 s at 20,000 gone sessions in a debug build); the activity fallback runs only after the live lookup failed, for a gone row whose source is NotFound; a gone session is reachable in `activity` by its full `provider:id` key only, not by a short prefix; readers never create or write the index, wait at most 100 ms for a writer, and log and return live data when it is busy or unreadable.
- **The activity fallback answers only for an ID absent from the live data** (changed after review). `session_activity_with_index` reads the live transcript first; on an error it asks the index only when `session_ids_in` lists no record file with that exact ID. A transcript that exists but cannot be read keeps its own error, so a stored summary never stands in for a session that is still on disk. The index lookup lowercases a Codex ID (`stored_id` in `read.rs`), as the import stores it, so `codex:<ID in upper case>` reaches a gone session like the live lookup does.
- **Stored summaries carry their own version (`STORED_SUMMARY_VERSION = 2`, the `activity_schema` column), apart from the `activity` output's `ACTIVITY_SCHEMA = 1`** (added after review). Version 1 summaries were written before the M13 review fixes: Claude Code cache-write tokens were not recorded (the cost included them), and the cost `model` came from an earlier rule. The version is part of the activity fingerprint, so a summary whose transcript still exists is read again at the next import. One whose transcript is gone cannot be. Choice, the least wrong one that only adds: show it, drop its cost `model` (not a fact), and for Claude Code keep the required `cacheWriteTokens: 0` with a new `cacheWriteTokensUnknown: true` (omitted when false, so the output schema and the goldens are unchanged). Codex records no cache writes, so its 0 stands. Rejected: hiding old summaries (loses data the user kept) and estimating the cache writes from the cost (a made-up number). A stored `activity_json` that does not parse is logged (`log::warn!`) and reported as unreadable, not as "not kept".
- **The gone overlay tells "no summary kept" from "could not be read"** (changed after review). It calls `get_gone_session_activity`, which returns `found`, `notKept`, or `unreadable` with a reason (the index could not be opened or read, or the stored summary does not parse). `notKept` shows the existing "No activity summary was kept for this session."; `unreadable` (and a failed request) shows the existing "The activity summary could not be read." No new on-screen string was added, so none awaits owner approval from this change.
- **Pruning trusts only an anchored clock, and follows it at most 2 days per pass (redesigned twice after review; the numbers are revertible choices).** Rule: scheduled pruning must not delete rows because the clock was wrong for a while. The first guard compared with `last_import_ms`, which every pass moved, so the second pass at a wrong clock pruned everything, and a pass with the clock reset to 1970 clamped record times down so a later normal pass pruned them. The second version adopted any clock that held for 7 days, so a few passes far apart (29-day jumps) could move pruning by months, and stored extreme values overflowed. Now (`local_index/clock.rs`, one `BEGIN IMMEDIATE` transaction in `LocalIndex::advance_prune_clock`): `meta.clock_anchor_ms` is the trusted clock. A pass is plausible when `anchor <= now <= anchor + 30 days` (`CLOCK_STEP_MS`); it prunes at `min(now, anchor + 2 days)` (`PRUNE_ADVANCE_MS`) and moves the anchor there, so one pass moves pruning by at most 2 days. Any other pass (no anchor in an index that has rows, an unreadable or out-of-range anchor, `now < anchor`, `now > anchor + 30 days`) never prunes and never moves the anchor. A pass that does not prune at its own clock (implausible, or plausible but held back) records a candidate (`clock_candidate_first_ms`, `clock_candidate_last_ms`, `clock_candidate_passes`), extended when `candidate_last <= now <= candidate_last + 30 days`, restarted otherwise; a candidate without its pass count restarts. A candidate that spans 7 days on its own clock (`CLOCK_ADOPT_MS`) over at least 5 passes (`CLOCK_ADOPT_PASSES`) is adopted (anchor = now); an implausible adopting pass prunes nothing, a plausible one prunes at its capped time. The first pass of an empty index sets the anchor. Times outside `0..=MAX_SANE_MS` (year 9999) are unreadable, and all arithmetic is checked. **These guards measure the machine's clock, not real time:** a clock that is wrong in a steady way for 7 days and 5 passes is believed; what they bound is the pace. A correct clock converges while passes are at most 30 days apart; passes always more than 30 days apart never prune (the safe side), so the docs tell CLI-only users to run `index update` at least monthly, better weekly. The cap holds against the anchor before each pass; right after an adoption, pruning can jump to the adopted clock. The import's age skip and its clamping use the same pass decision. `last_import_ms` is display only. `prune(now_ms)` is unchanged. 30 days: a normal gap between passes, short of most retentions; 2 days: a daily pass is never held back; 7 days and 5 passes: long enough to notice a wrong clock, short against a 90-day retention.
- **Creating the index from two processes at once works.** The "database without our version that has tables" check runs inside a `BEGIN IMMEDIATE` transaction, and the switch to WAL is retried while SQLite answers BUSY (it does not wait on the busy handler), up to the 5 s writer timeout.
- **A confirmed retention change removes exactly the sessions the user confirmed, or nothing** (was: no more than the confirmed counts; changed after review, since a swap of one session for another with the same counts passed). Between the Settings preview and the change, an import (the app's or `c9watch index update`) can add or remove rows. The preview (`LocalIndex::preview_prunable(now_ms, days)` → `PrunePreview{sessions, gone_sessions, digest}`) carries `prune_digest`: SHA-256, in hex, over the sorted `provider\0session_id\0` keys of the sessions it would remove (the empty set has the digest of no bytes). `LocalIndex::prune_expecting(now_ms, days, expected_digest)` computes the same digest, and only when it is equal stores the retention and prunes, all in one `BEGIN IMMEDIATE` transaction; otherwise it changes nothing (the retention neither) and returns the new preview with `applied: false`, for a new confirmation. It uses the wall clock: the user saw the list. This makes `sha2` a dependency of the core in every build (it was only in the GUI build); `Cargo.lock` is unchanged.
- **The Claude Code cost cache is replaced, not rewritten.** `cost.rs` `replace_file` writes a temp file `.{name}.{uuid}.tmp` created 0600, gives it the old file's mode when there is one (never more permissive than before), and renames it over the target; a symbolic link at the cache path is followed and its target replaced; temp files of that name older than an hour (a crash between write and rename) are removed on each write. Behaviour change: before the atomic write, a new cache was created by `fs::write`, so 0666 minus the umask (usually 0644); a new cache is now 0600. It holds 40-character prompt prefixes, so the narrower mode is deliberate.
- **CLI choices.** `index update|status|clear`. `clear` needs `--yes`; without it, it exits 1 with an error on stderr and opens nothing. `clear --yes` on a missing index prints `removed: 0` and creates nothing. `status` never creates the index and prints `{exists: false, path}` when there is none. In `status`, `readOnly` means "written by a newer build", as a writer would see it, not that the status handle is read-only. There is no CLI command for the retention. `index update` has no time budget.
- **Read-only opens may leave files behind.** A reader of a WAL database leaves an empty `-wal` and a `-shm` (mode 0600) next to the file; their bytes and the database's are unchanged.
- **The existing Claude Code cost cache is not changed.** `~/.claude/cost-cache.json` keeps the first 40 characters of the first prompt as `session_name` when a session has no title. That predates M14 and is outside decision 7's limit on what c9watch stores; reported to the owner, not changed here.
- **Full-text search does not survive** a transcript cleanup: it reads the transcripts, and keeping their text would break decision 7.
- **A session History never listed can appear there once gone** (left as is, for the owner). The index takes Claude Code sessions from Cost too, so a session with cost records but no `history.jsonl` line (History drops those) is indexed; once its transcript is gone, History shows it with `sourceGone`. Checked with the CLI on a temp copy of the corpus on 2026-12-04.
- **App and Settings (WP3).**
  - *Where:* a "History index" group at the end of Settings › Integration (no new Settings section): Integration is where c9watch describes what it reads from the harness folders, and like the index it exists in the desktop app only. The committed `settings-integration.png` is unchanged: the group is below the fold of the 900×600 screenshot.
  - *Commands (main window only, never served over WebSocket; the popover has no permission):* `get_local_index_status` → `{path, exists, unreadable, stats: IndexStats | null, retentionDays}`; `preview_local_index_retention(days)` → `{sessions, goneSessions, digest}` that the retention would remove now; `set_local_index_retention(days, confirm, expectedDigest)` → `{applied, removes: {sessions, goneSessions, digest}, status}` (`null` = forever, 0 refused; stores the retention and prunes at once through `prune_expecting`, so with `applied: false` nothing changed); `clear_local_index(confirm)`; `get_gone_session_activity(sessionId, provider)` → `{state: "found", activity} | {state: "notKept"} | {state: "unreadable", reason}` for the History overlay of a removed transcript (added after review). None of the reads creates the file. The confirm rules are pure functions with unit tests (`check_clear_confirm`, `check_retention_change`). Remote clients get `null` status and no other index call; demo mode serves a fixed status.
  - *Confirmations:* Clear always needs `confirm: true`; a retention change needs it when the digest the user confirmed is not the digest of nothing (the preview, the same age rule as `prune`); a longer one, or one the preview found to remove nothing, is sent with that empty digest and no confirm. When the sessions that would go at the change are not the ones confirmed (an import added or removed rows in between, even with the same counts), nothing changes and the UI asks the same question again with the new counts. The UI asks first in both cases; focus moves to Cancel and back to the originating button, Escape cancels, and hiding the section drops an open question.
  - *Unreadable file:* status reports `unreadable: true`; preview, retention and clear refuse with "The index file could not be read. c9watch left it untouched." and never open it for writing, delete or replace it.
  - *Worker:* a background thread, first pass 90 s after launch, then every 3 h; every 10 min while the activity pass has work left or after a pass skipped because the index was busy or the pass panicked (caught and logged); every 3 h, logged once per run, when the file cannot be written (not an index, unreadable, newer schema). Each pass: `import_metadata`, then `import_activity` with a 20 s budget and the 10-minute quiet window. Errors are logged only. The Claude Code cost cache path is the one the Cost tab uses; its write is now a temp file plus rename (see the cost cache entry).
  - *Lock:* one mutex for passes, retention changes and clears; a pass skips its turn when it is taken, a clear or retention change waits for a running pass.
  - *History:* rows with `sourceGone` get a quiet "Transcript removed" badge and "Prompt not kept" in place of the prompt; opening one loads no conversation and shows the kept metadata and activity summary.
  - *On-screen strings:* Settings: "History index"; "Kept on this computer"; "Keeps sessions in History and Cost after their transcripts are deleted: the session list, cost per day and an activity summary. Conversation text is never kept."; "File"; "Kept"; "{n} sessions · {size}" / "1 session · {size}" / "Nothing kept yet"; "Keep sessions for"; "Older sessions are removed from the index." (+ " Now: {n} days." for a value set elsewhere); "Saving…"; "90 days", "1 year", "2 years", "Forever"; "Remove {n} sessions older than {period}?" (period "90 days", "1 year", "2 years"; "Remove 1 session older than {period}?"); "{m} of them have no transcript and cannot be restored." ("1 of them has …"; "It has no transcript and cannot be restored." when one session is removed); "Remove", "Cancel"; "Clear index"; "Removes everything the index kept. Sessions whose transcripts are still on disk are added back at the next update."; "Remove all {n} sessions from the index?" ("Remove the 1 session from the index?"); "Clear", "Clearing…"; "This index was written by a newer c9watch and is read-only here."; "The index file could not be read. c9watch left it untouched." History: "Transcript removed"; "Prompt not kept"; "The transcript of this session was removed. c9watch kept this summary; it never keeps the conversation itself."; "Project", "Last active" (the History list's own relative time), "Activity", "Turns", "Active time", "Files changed", "and {n} more"; "No activity summary was kept for this session."; "The activity summary could not be read."; close button label "Close".
  - *Outstanding:* two new macOS baselines, `history-gone.png` and `history-gone-overlay.png` (their tests check content and stop before the screenshot until the PNGs are committed from the macOS runner).

## Grok Build

Owner decision (2026-12-04, option A): Grok Build CLI is added as a provider
without a subscription or a machine to run it on. The readers are written from
sources that were read, never run; every record the tests use is made by hand
and labelled synthetic; `doctor` shows Grok Build unverified. Cursor is not
removed or changed.

### What was read, and what is assumed

- **1.x** (the open-source CLI, github.com/xai-org/grok-build, commit
  2bdd1d6): the session list `~/.grok/active_sessions.json` (`session_id`,
  `pid`, `cwd`, `opened_at`); the session folder
  `~/.grok/sessions/<url-encoded cwd>/<id>/` with `events.jsonl` and
  `summary.json`; the event types and fields (58 known types in the
  registry). `permission_requested` is written for every permission check,
  before Grok Build decides whether to ask (`acp_session_impl/tool_calls.rs:1824`);
  the prompter's own `events.jsonl` writer is a no-op on the shell path.
- **2.x** (the agent host bundled in the Grok Build 2.0.9 package, read as
  data in an empty folder, never run, no login): the store is
  `<grok home>/agent-host` (launcher help: "or `<grok home>/daemon/run/<profile>`
  under strict and custom profiles"); sessions under
  `sessions/<id>/session.sqlite` and `meta.json`; the global store
  `data.sqlite`; the table DDL (`ItemTable`, `cursorDiskKV`, both
  `key TEXT UNIQUE ON CONFLICT REPLACE, value BLOB`); the session manifest
  (versions 1 and 2) and the root blob (`u32le header length | JSON header |
  protobuf`), whose field 52 is the last turn record (status, start time).
- **Hooks** (1.x hook guide `xai-grok-pager/docs/user-guide/10-hooks.md` and
  `xai-grok-hooks/src/event.rs`, same commit): camelCase payload keys with
  snake_case copies of some (`sessionId` → `session_id`, `toolName` →
  `tool_name`), `hook_event_name` holding the PascalCase name; a
  `Notification` of type `permission_prompt` fires only while a permission
  UI waits, and from the session that owns the permission manager (a
  subagent's prompt fires on the parent); `Notification` carries no tool
  name. `SubagentStart` is fired by the parent when it handles
  `SubagentSpawned` (`acp_session_impl/updates.rs:654-746`), and its
  `subagentId` is the child session's id (`extensions/notification.rs:737-741`,
  "same as child session ID"); `SubagentStop` is the subagent's own turn end,
  fired in the subagent with `subagentId` = its own id
  (`acp_session_impl/stop_gate.rs:208-215`); `PermissionDenied` carries no
  `subagentType` (`event.rs:523-532`); `StopCancelled` fires inside a
  subagent for its own declined permission (hook guide).
- **Assumed, not read anywhere:** the process names (1.x: the pid in the
  session list; 2.x: the agent host is a `node` running the bundled
  `xai-grok-agent-host.cjs`, per the 2.0.9 package layout, so c9watch does
  not require a name, see below); that the `agentHostDaemon:sessionHost:<id>:<pid>` keys live
  in `data.sqlite` (the code sets them through `this.store.items`); that 2.x
  writes field 52 for every turn; that the session id a hook sends is the
  id of the session folder; whether 2.x runs the 1.x hooks.

### What each reader shows

- **1.x:** a session is listed while its pid is alive and did not start more
  than 5 s after `opened_at` (pid reuse). Working while a `turn_started` has
  no `turn_ended`. NeedsAttention when a `permission_requested` has stayed
  open 35 s (`GRACE_MS`) outside yolo mode (a heuristic, ⚠️ in the matrix).
  Why 35 s: in `auto` mode a model call decides each check before anything
  is shown, with a 30 s default timeout (minimum 1 s, maximum 120 s;
  `xai-grok-shell/src/util/config/resolve/auto_mode.rs`), and `events.jsonl`
  records only `yolo_mode`, not whether the session runs in `auto` or `ask`
  mode, so the mode cannot be used. Known errors: a prompt shows only 35 s
  after it opened, one answered sooner never shows, and a classifier timeout
  raised past 35 s (or a slow hook) can show NeedsAttention for a check that
  was never shown. An empty `active_sessions.json` means no sessions (as
  Grok Build reads it). Idle after
  `turn_ended`; the outcome `error` marks the turn as ended with an error.
  **Uncertain:** a status record c9watch cannot read ("a Grok Build
  {type} record c9watch cannot read"), an unknown outcome ("a Grok Build
  turn_ended record with the outcome {outcome}"), and an unreadable or
  unknown session list (pushed as a problem).
- **2.x:** a session is considered while written within 4 h (at most 32):
  the session folders are ranked by the modification time of `meta.json` and
  `session.sqlite` first, so a poll reads at most 32 `meta.json` files and
  their stores. The root blob is decoded by a streaming walk that keeps only
  field 52 (no field list is built). Completed: idle, listed while written
  within 30 min. Running: Working while the pid in its `sessionHost` key
  serves it, hidden when it does not. A pid serves when it is alive and
  started no later than the session's last write (5 s margin, the pid reuse
  rule); when its start time is unknown, when its name is `grok`, `grok-*`,
  contains `agent-host`, or is `node`/`bun` with an argument naming an
  `agent-host` script. The name alone is not required because the agent
  host is a bundled `node`. `~/.grok/agent-host/daemon.json` (`pid`,
  `startTime`, ...) is not read: the units of `startTime` were not
  confirmed. Remaining uncertainty: a pid reused by an unrelated process
  that started before the session's last write (within 5 s) still counts;
  and the stores are opened only while a process that looks like an agent
  host by the name and argument rule runs (the M8 rule), so an agent host
  under a name and arguments c9watch does not recognise lists no 2.x
  session at all.
  A running turn with no write for over 10 minutes (`STALE_RUN_MS`) is
  uncertain ("Grok Build has written nothing for this turn in over 10
  minutes"), like OpenCode's stale claim: how often the agent host writes
  during a long tool run or an open prompt is not known.
  **Uncertain:** failed, interrupted, unspecified or unknown statuses ("a
  Grok Build turn record with the status {status}"), no turn record ("no
  Grok Build turn record yet"), and any store problem (locked, unknown
  layout, cannot be opened; the M8 safe-open rules).
- **Hook (`report --from grok`):** opt-in, no installer. A
  `permission_prompt` opens a wait that shows NeedsAttention at once; a
  tool result, a turn end (`Stop`, `StopFailure`, `idle_prompt`),
  `StopCancelled`, a prompt or the session's end closes it.
  **Subagents (pass 2 of the review; the pass-1 folder tag was wrong and is
  gone, nothing of the folder is stored).** The parent's `SubagentStart`
  names the child session (`subagentId`); the parent's record keeps the ids
  of the subagents it started (`subagents`, at most 16, newest kept;
  removed at the child's `SubagentStop`, not used once the parent's record
  ended). A linked subagent's own `SubagentStart` links its subagent on the
  same parent (nesting is allowed: grok-build 2bdd1d6,
  `agent/subagent/handle_request.rs:783-788`). A subagent's event never
  changes a record of its own; a subagent with no linked parent is ignored;
  no parent is guessed by folder or process.
  **Which result ends a wait (pass 3: tool-call order).** The pass-2 rule
  (a linked subagent's result ends the parent's oldest wait) could hide a
  real open prompt (parallel subagents, or the parent's own prompt while a
  subagent works in the background), so it is gone. Source, grok-build
  2bdd1d6, `xai-grok-shell/src/session/acp_session_impl/tool_calls.rs`: a
  call's `PreToolUse` gate is awaited (1633-1659) before
  `permission_requested` (1824) and the permission request (1840-1847);
  `PreToolUse` carries the model's call id as `toolUseId` (1310,
  2789-2806), and so do `PermissionDenied` (1451, 1934-1938),
  `PostToolUse` and `PostToolUseFailure` (`hook_dispatch.rs:328`, 396). So
  a `permission_prompt` is about a call that had a `PreToolUse` and no
  result when it opened. The record keeps those pending calls
  (`pendingCalls`: 12 hex of SHA-256 of session id and call id, plus 8 hex
  of the subagent's id; at most 16, past that the oldest is dropped and
  `pendingOverflow` is set until the list empties). A wait stores the calls
  pending at its opening (`calls`) and ends when ALL of them have a result;
  a result for a call started after the wait opened, or whose `PreToolUse`
  was not seen, ends nothing. Why all and not "the oldest pending": the
  prompt names no call, and nothing in the code read shows that with
  parallel subagents or parallel tool calls the prompt is for the oldest
  pending call; the prompted call is always among the calls pending at the
  opening, so waiting for all of them can show a prompt too long but never
  hides one. A subagent's `SubagentStop` or `StopCancelled` ends its
  pending calls. The session's own `Stop`/`StopFailure`/`idle_prompt`,
  `UserPromptSubmit` or `StopCancelled` ends its own calls but keeps a
  wait that still has a subagent's call pending (on the record and on the
  card, where the transcript's turn end would otherwise end it). Rejected:
  treating the parent's `spawn_subagent` call as past its check once a
  `SubagentStart` arrives: `SubagentStart` names no call (`event.rs:551-558`)
  and workflows also start subagents (`handle_request.rs:1046`), so it
  could hide the spawn call's own prompt. Fallback, a wait opened with no
  known pending call (`PreToolUse` not hooked, or overflow): it ends at the
  session's own tool result, prompt, turn end, interrupt or end as before;
  a subagent's result never ends it. `PreToolUse` is now in the documented
  config: `report` prints nothing and exits 0, which Grok Build takes as no
  decision (`xai-grok-hooks/src/runner/command.rs:780-787`,
  `dispatcher.rs:334-343`, `tool_calls.rs:1347`); exit 2 would deny the
  call (`command.rs:788-798`), which `report --from grok` never returns.
  The pass-2 config also lacked `SubagentStart` and `SubagentStop`; both are
  added. Known errors, all shown too long, none hidden: several candidate
  calls keep an answered prompt until all have results; a foreground
  subagent's answered prompt shows until the parent's spawn call returns; a
  candidate that never gets a result (for example a call blocked by another
  `PreToolUse` hook: no result event, `acp_session/hooks.rs:189-206`) keeps
  it until the turn ends, the subagent stops, or the session ends; without
  `PreToolUse` a subagent's answered prompt shows until the parent's own
  next event. Codex and Cursor records are unchanged (every new field is
  left out of their files; the 101 replayed Codex and Cursor lines give
  byte-identical report files before and after). Payloads in
  `tests/fixtures/hook-events/synthetic-grok-build/` (origin
  `synthetic-from-docs`, sources and lines in its manifest); no
  `Grok Build (hook)` matrix row until a capture.
  **Pass 4 of the review (the pass-3 claim "none hidden" was wrong).**
  Three orders hid an open prompt: a busy parent record (the lookup read
  without waiting, so a subagent's `PreToolUse` was dropped and the
  parent's own result ended the wait); a `PreToolUse` that could not be
  written (the wait's calls missed the prompted one); overflow (the
  dropped call's result ended a wait with no calls). Also `SubagentStop`
  unlinked a subagent whose stop another hook blocked, or that was woken
  again, and its later calls were ignored. Rule now: when c9watch cannot be
  sure which call a prompt is about, the record is unsure and every wait is
  unpaired (`unsure`, `unpaired`): no tool result ends it, only the
  session's own turn end, prompt or interrupt with no subagent running and
  no unknown subagent, the last running subagent's stop after the turn is
  over, or a start or end. Unsure when: more than 16 calls pending (the
  oldest is dropped; `pendingOverflow` is gone), a result for a call not
  seen starting once a `PreToolUse` was seen, a prompt opening with no
  call pending after a `PreToolUse` was seen, a subagent `PreToolUse` with
  no call id, an event that could not be recorded, a subagent with no known
  parent. The parent lookup and every Grok Build write wait up to 1 s each
  for a busy record (`GROK_LOCK_BUDGET`; the hook limit is 5 s; Codex and
  Cursor writes keep 250 ms). An event that still cannot be recorded, and
  a subagent with no known parent, is noted in `grok-losses.state` (times,
  session ids of lost prompts and unknown subagents; 32 losses and 16 of
  each list at most; 24 h, unknown subagents 1 h); each Grok Build record
  takes the note in at its next write, and the reader at every read: all
  waits turn unpaired, a wait a tool result ended after the lost event
  began opens again (`endedWaits`, ends of the last 60 s, trimmed only
  after new losses are taken in), and a lost prompt opens an unpaired wait.
  `SubagentStop` moves the subagent to `stoppedSubagents`; its next event
  or `SubagentStart` links it again. Tests: one per order, the woken
  subagent, the subagent call before its `SubagentStart`, a parent lock held
  from another thread (150 ms: paired; 1.5 s: noted and unpaired), a loss
  noted late, and a session whose next event comes long after. Mutations
  of each rule fail a test. Still not covered, listed in docs/report.md:
  an event lost with no trace (hook killed, losses file not writable), a
  lost `permission_prompt` (1.x falls back to the 35 s file guess), the
  config without `PreToolUse` (a prompt ends at the session's own next
  result, which may be another call's), and more than 32 losses before a
  session takes them in.
  **Exit 2 on a downgrade (pass 4).** Grok Build reads exit 2 as deny
  (`PreToolUse`), block the prompt (`UserPromptSubmit`) and block the stop
  (`Stop`, `SubagentStop`), and a c9watch without `--from grok` exits 2. So
  every documented command is `c9watch report --from grok || true`
  (commands with a space run through `sh -c`, `runner/command.rs:169-170`);
  checked with `sh -c`: an old binary (exit 2) and a missing one (127) give
  exit 0 with empty stdout. A warning block in docs/report.md says why the
  guard stays, and `every_documented_grok_hook_command_keeps_its_guard`
  pins it in every doc. The website shows no hook config. **Codex hooks
  have the same exposure** (found by the pass-4 review; Codex's own exit-2
  handling was not re-read here): the `--install codex` entries
  (`UserPromptSubmit`, `PermissionRequest`, `Stop` among them) and the
  documented Codex lines run `c9watch report --from codex` with no guard,
  so a c9watch older than `--from codex` exits 2 in them. Not changed here
  (main's installer and docs); for the owner.
  **`report` skips the `claude` PATH check (pass 4).** `main` ran
  `claude --version` before every command (341 ms with a normal `claude`,
  2 s with a hung shim, per hook event). `report` spawns no program and
  reads no `PATH` (`--install` writes the running executable's path), so
  `Entry::needs_claude_path` is false for it alone; every other command and
  the GUI still run the check first. Measured with a `claude` shim that
  sleeps 2 s: `report --from grok` 11 ms, `--version` 2019 ms. This speeds
  Codex and Cursor hooks too.
  **Pass 5 (a wait that never cleared).** A subagent's turn ends with
  exactly one of `SubagentStop`, `StopFailure` and `StopCancelled`
  (grok-build 2bdd1d6, `acp_session_impl/turn_end_hooks.rs:1-3`); c9watch
  unlinked it only at `SubagentStop`, so after a `StopFailure` (ignored) or
  `StopCancelled` (calls ended, child kept) the child stayed linked and an
  unsure record never settled. Now all three unlink it (moved to
  `stoppedSubagents`, pending calls ended; its next event links it again).
  The parent's `StopCancelled` with `reason: "user_interrupt"` unlinks every
  subagent: the user's Stop or Esc cancels every non-workflow subagent of
  the session, background ones too (`xai-grok-tools`
  `grok_build/task/coordinator.rs:1531-1562`), and they report no turn end
  of their own for it (`turn_end_hooks.rs:294-295`). Other cancel reasons
  and the parent's normal turn end unlink nothing: background subagents
  keep running, and foreground ones whose caller is gone or whose budget
  ran out are moved to the background (`coordinator.rs:1631-1637`,
  1670-1675). Workflow subagents survive the interrupt and are linked again
  at their next event. Every list now ends: linked and stopped subagents and
  their pending calls 1 h after the last event of any subagent of the
  session (`subagentsSeenMs`, `SUBAGENT_SILENCE_MS`, applied on every write
  and every read); subagents with no known parent 1 h after they were
  noted; losses 24 h; ended waits 60 s; own pending calls at the session's
  own turn end. A losses file that cannot be read was "unknown subagent"
  for as long as it stayed unreadable; the event that finds it now notes a
  loss, which rewrites it. Bound, in docs/report.md ("How long a wait can
  show"): past 1 h without a subagent event of the session and without an
  unplaced subagent anywhere, the session's next turn end, prompt or
  interrupt leaves no wait open. Tests: the bound from every state of every
  synthetic case after each line (`hook_replay.rs`) and from nine
  hand-made states (unknown subagent, lost `PreToolUse`, overflow,
  background subagent asking, woken subagent, nesting, unreadable losses
  file, subagent cancelled mid-call, no `PreToolUse`); the review's Esc
  case for `StopCancelled`, `StopFailure` and the interrupt alone; only
  `user_interrupt` unlinks; the silence bound on card and record; and the
  four surviving mutants (a prompt with nothing pending after a
  `PreToolUse` is unpaired; an unreadable losses file counts as an unknown
  subagent; the last `SubagentStop` settles only an idle parent, both
  directions; a lost prompt is noted and shown). Every mutation of the new
  rules fails a test. Removed: the subagent branch that ended its calls on
  its own `StopCancelled` (now the turn-end path). Not adopted: ending
  every unsure wait at the session's own turn end whatever its subagents
  do, which would hide a background subagent's prompt (the
  background-subagent and no-pending-call tests). Not done (the Low): a new
  record still takes in the last 24 h of losses and may start unsure until
  its first turn ends; ignoring losses from before its first event is not
  sound, since one may be its own lost event (two parallel `PreToolUse` of
  a new session racing for its new file), recorded only in the losses
  file. New residual hiding cases, listed in docs/report.md: a subagent's
  prompt unanswered for over 1 h after the subagents' last event, and a
  workflow subagent's prompt open across the parent's interrupt (not
  checked whether that can happen). `HarnessPayload` reads Grok Build's
  `reason` as any JSON value (never stored), so no other harness's payload
  stops parsing; the Codex and Cursor replay is byte-identical.
  **Recorded, not changed:** `SubagentStart` is not awaited before the
  subagent runs, so its first `PreToolUse` can come first; that event finds
  no parent and is treated as an unknown subagent (unsure) until the
  `SubagentStart` links it (tested). A data folder that is a symlink makes
  `report` refuse to write (main's safe-open rule), with no message, since
  `--from` exits 0 whatever happens.

### Changes to shared files

- `harness/registry.json`: a `grokBuild` entry, `support: "preview"`,
  `verifiedVersion: ""`, `monitorHint: false`, `corpusDir: null`.
- Goldens: new `list-grokBuild.json`; `doctor.json` gains a `grokBuild` row
  (`notInstalled`). No schema change.
- `SessionProvider::ALL` grows to 8 (the filter mask is `u16`); the pinned
  provider scope text in `cli/session_ref.rs` names Grok Build.
- `report --from` accepts `grok`; `grok` is now an adapter source, so a
  `--source grok` flag report changes the Grok Build session instead of
  making a row of its own.
- Main moved to 49d7b62 (Copilot, with `Capabilities::silence_uncertain`);
  merged normally, with each file re-merged against aabe5a5 (the Copilot
  commit this branch already had) so the diff against main is Grok Build
  only. `grokBuild` sets `silence_uncertain` on purpose: a running 2.x
  turn with no write for 10 minutes turns uncertain (`STALE_RUN_MS`), the
  problem the Copilot review found, so a `stalled` alert (15 minutes by
  default) would never fire for 2.x; one capability covers 1.x and 2.x, so
  Grok Build has no `stalled` rather than one that works for 1.x only. A
  2.x wait from the hook is limited the same way (`waiting` under 10
  minutes). Pinned in `every_capability_is_pinned` and the
  `silence_uncertain` list; docs/alerts.md notes 11 and 12 (main's note 10
  was Copilot's, so Grok Build's error note is now 11).
- Pass 4 touches two things outside Grok Build, both asked for by the
  review: `main` skips the `claude` PATH check for `report`
  (`Entry::needs_claude_path`), and `claude_hooks::lock_writer` now calls
  `lock_within` (same 250 ms budget and error text for Codex, Cursor and
  the Claude Code hook bridge).

### Open for the owner

- **Strings for approval:** label "Grok Build", short label "GRK", help
  label "Grok Build CLI", badge "GROK BUILD"; the scope text "Claude Code,
  Codex, Cursor, Pi, OpenCode, Copilot and Grok Build"; the uncertainty
  reasons above; the problems "~/.grok/active_sessions.json could not be
  read.", "~/.grok/active_sessions.json has a Grok Build layout c9watch
  does not know.", "{store} is locked by another program; c9watch reads it
  again on the next check.", "{store} has a Grok Build layout c9watch does
  not know.", "{store} could not be opened." (store: "A Grok Build session
  store under ~/.grok/agent-host/sessions" or
  "~/.grok/agent-host/data.sqlite"), "~/.grok/sessions could not be
  listed.", "~/.grok/agent-host/sessions could not be listed."; the
  compatibility and how-it-works lines.
- **Should every Grok Build status show uncertain until a real record is
  read?** Today only the cases above are uncertain; the rest show as the
  readers decide, with the provider marked preview and unverified.
- **When Cursor is retired.** It stays as it is.
- **FAILED as uncertain** (2.x), rather than idle with an error mark.
- **The 35 s grace** for a 1.x permission check (see above for why).
- **New uncertainty reason:** "Grok Build has written nothing for this
  turn in over 10 minutes" (2.x). The pass-1 reason about a subagent "in
  this folder" was removed with the folder tag.
- **The subagent rule** above (a linked subagent's result ends its parent's
  oldest wait) and its known error.
- **`messageCount` is the number of turns** (no message is read).
- **The binary name `grok`** for `doctor` (no version probe).
- **Limits:** `$GROK_HOME` is not read (only `~/.grok`); sessions under the
  strict or a custom sandbox profile (`daemon/run/<profile>`) are not listed;
  1.x sessions started with `grok -p` are not listed if they are not in the
  session list; 1.x subagent sessions are not listed; 2.x subagent child
  sessions probably list as separate top-level rows (their `meta.json` has
  no parent field, so c9watch cannot tell them from a top-level session;
  not checked).
- **Downgrade only:** a build from before this branch reading a report
  folder written by this one shows a Grok Build record (for example a
  parent with a linked subagent) as a `reported` row, because `grok` was
  not an adapter source there. Unreleased, so only a downgrade meets it.
- **Grok Build runs other harnesses' hooks** (verified in the source:
  open-source grok-build 2bdd1d6, `xai-grok-hooks/src/discovery.rs:342-384`
  and `compat.rs:298`; `[compat.claude]` and `[compat.cursor]` `hooks =
  true` by default). It runs the hooks in `~/.claude/settings.json` and
  `~/.cursor/hooks.json`. For a user with c9watch's Claude Code hook bridge
  installed, that means one blocking `c9watch hooks` process per Grok Build
  event, and stray state files under `c9watch/hooks/<grok session id>.json`.
  It does not change the status of any Claude Code session (those files
  name ids no Claude Code session has), and it already happens on main,
  before this adapter. Nothing was changed for it; the owner decides
  whether `c9watch hooks` should recognise and skip Grok Build payloads.
- **A cancelled turn's report can arrive late** (the hook guide: it is
  dispatched off the command loop). `report` does not track `promptId`, so a
  late `StopCancelled` can end a newer wait. Known, not fixed.
- **1.x unregister is best effort.** Grok Build removes a session from
  `active_sessions.json` on a best-effort basis, so after `/new` the old
  session can stay listed while the process lives (same pid). Known, not
  fixed.
- **The 1.x `events.jsonl` read is not incremental.** A changed file is read
  again (up to 8 MiB), and the result is cached by the file's stamp, so an
  unchanged file is not read. An incremental read was left for later.

### Unmet until a real capture

Everything marked assumed above; `verifiedVersion`, `corpusDir` and a corpus
sample; a `Grok Build (hook)` matrix row and a captured hook-event set; the
1.x process name and start time, the `permission_requested` timing in Ask
and in Auto mode, `grok -p` sessions, the 2.x agent host's process name and
how often a long turn writes, where the `sessionHost` keys
live, field 52, and the strict profile's store. How to capture:
`src-tauri/core/tests/corpus/README.md`, "Capturing a Grok Build record".
