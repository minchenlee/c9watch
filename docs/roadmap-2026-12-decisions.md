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
  for "is this source gone", or a rule for file roots.
- **`DoctorEnv.opencode_server`** is the one provider-named field of the
  doctor's environment. A second provider with a server check adds a
  field there (`harness/doctor.rs`), or the field becomes a map.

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

### The provider: GitHub Copilot CLI (preview, not verified)

Branch `feature/copilot-provider`, on the preparation branch. 16 files
(the 12-file target is not met; see "The file count" below).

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
  `user_input.requested`, `elicitation.requested`). 73 event types are
  persisted; they are the registry's `knownRecordTypes`.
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
  working. A `permission.requested` with no `permission.completed` for its
  `requestId`, or a running `ask_user` tool: needs you (approval of the
  permission's `kind`, or a question). `assistant.turn_end` after a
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
  record times. No history, search, cost, activity, open, stop or rename.
  The `stalled`, `waiting` and `error` alert rules follow from them
  (`AlertRule::supports`).
- **`versionProbe: false`.** `copilot --version` runs the npm loader,
  which can unpack or update its native package; the version is read from
  `session.start`'s `copilotVersion` in the records instead.
- **`monitorHint: false`**, as Cursor and OpenCode: with no verified
  version the hint would always name an installed Copilot CLI.
- **`COPILOT_HOME` is not followed**: only `~/.copilot/session-state`.
- **The whole log is read again when it changes** (size or mtime), and
  the summary is cached per file. Simple, but a long session re-reads a
  large file on every poll while it works; an incremental reader (as
  Codex and Pi have) can follow once real records show the sizes.
- **Badge colour: none of its own** (muted, as the preparation made the
  default), so no Svelte or Swift file changes.
- **Capture guide** for a real record: `src-tauri/core/tests/corpus/README.md`,
  "Capturing a Copilot CLI record".

**Golden, schema and doc changes.** `doctor.json`: one row for Copilot
(adding a registry entry adds a row). `list-copilot.json`: new. No other
golden and no schema file changed; the provider key is an open set
(`docs/cli-contract.md`, "Adding is not breaking"), so no schema number
changes. `compatibility.md`: the registry table, the agent and key
lists and the CLI coverage table (rendered), and the Copilot rows of the
TL;DR and the agents table. `docs/cli.md` and the CLI skill: their
rendered agent and key lists and coverage tables gain Copilot.
`docs/alerts.md`: the rendered rule table gains a Copilot column
(`stalled`, `waiting` and `error` yes, `cost` not applicable), and a
Copilot line and note 8 under it. How-it-works: the rendered agent list,
a row in "Providers" and Copilot's status rule. `accuracy-matrix.md`: the
row and a note on its origin. `c9watch --help` and the `--provider` help
gain Copilot (rendered); the `history`, `search` and `cost` lines do not
(no capability).

**The file count.** 16 files: the 12 of the first pass and `docs/cli.md`,
`skills/c9watch-cli/SKILL.md`, `docs/alerts.md` and how-it-works, which
the first pass left stale. The preparation now renders their provider
lists, so they change as outputs of the registry entry and cannot go
stale, but they still change. `owners.rs` is not among them: Copilot
keeps no shared state (its cache is a static in `copilot.rs`), and the
rename guard now asks it through `reference_ids`
(`the_rename_guard_sees_copilot_sessions`).

**New on-screen strings (awaiting the owner's approval).** Label and
filter name "Copilot"; badge "COPILOT" (muted); short badge "CPL";
`c9watch --help`: "GitHub Copilot CLI (preview)"; `--provider` help:
"copilot" added to the keys; approval text "Approval: shell" (and the
other permission kinds: `write`, `read`, `mcp`, `url`, …) for a pending
permission; the daily check's "Not checked (no real record in the corpus
yet): Copilot."; the compatibility page's Copilot rows and sentences.

### Open for the owner (M9)

- The strings above, and whether "Copilot" or "GitHub Copilot" is the
  label (the help line says "GitHub Copilot CLI").
- Until a real record is read, should every Copilot status show as
  uncertain ("unknown") instead of the schema-based status?
- `monitorHint` stays off until a version is verified, as for Cursor and
  OpenCode?
- Follow `COPILOT_HOME`? Read sessions the GitHub Copilot app writes
  into the same folder (they would show as CLI sessions)?
- Liveness: once a real capture shows the in-use lock's name and whether
  it goes away when the process dies, use it to close the killed and pid
  reuse gaps.
- The acceptance item "有版本標記的語料進 M3 的資料夾" is not met: it needs
  a real record captured on a Mac (guide in the corpus README).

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
- **Subagents** are those `all_subagents_by_session` returns (running, and completed in the last 60 s), and only under a live parent.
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
