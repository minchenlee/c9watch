# Adding a provider

How to add a harness (a coding agent whose sessions c9watch shows) since
the adapter contract (roadmap M7). It lists every file a new provider
touches, so the count can be checked against roadmap M9 ("12 files or
fewer"). The list was checked by adding a sixth provider to a scratch
copy of the code and running the tests (see "How the list was checked").

## The contract

Everything c9watch does with a provider's sessions goes through one
adapter, in `src-tauri/core/src/session/adapters/`:

- `ProviderAdapter` (in `adapters/mod.rs`) is the trait. Only `provider()`
  and `capabilities()` are required. Every other method has a default that
  matches a capability left off.
- `Capabilities` declares what the provider supports. Every flag is
  optional: a provider can be shown with nothing but supplied rows.
- The registry (`adapters::registry()`) lists the adapters in display
  order. Detection, supplied rows, cards, conversations, History, deep
  search, cost, the local index, activity, `tasks`, `tree`, session
  references, the record health rules (M2), the alert rules (M11), `stop`,
  rename, `doctor`, `unreadableSources` and the app's poll all walk it or
  ask it. None of them names a provider.
- Data that describes the harness rather than code stays in
  `src-tauri/core/src/harness/registry.json` (M2): label, binaries, version
  probe, data roots, record files, known record types, verified version,
  corpus folder. `ProviderAdapter::harness()` reads it. Tests pin the two
  lists to the same providers in the same order. `dataRoot` and
  `recordFiles` take one string or a list: every pattern is looked for
  under every root.
- A detected session keeps the provider's own data in
  `DetectedSession::payload` (`ProviderPayload::new(value)`, read back with
  `payload.get::<T>()`). Do not add a `<p>_summary` field: the four that
  exist (Codex, Cursor, Pi, OpenCode) are from before M7.

| Method | Capability | Default when off |
|---|---|---|
| `detect_checked` (CLI, web) and `detect_polled` (app poll) | `detection` | finds nothing |
| `polled_error` | `detection`, a provider that always answers the poll | no error |
| `supplied_sessions` (rows with no process: reported to c9watch) | any; asked whether or not `detection` is on | none |
| `enrich` (the card) | always called | the detected fields, status `Connecting` |
| `enrich_pass` (what `enrich` shares across one pass, from every session of the pass; read with `EnrichContext::pass_state`) | any | nothing |
| `conversation` | `conversation` | error: no conversation |
| `activity`, `activity_session_ids` (M13) | `activity` | not supported, no ids |
| `history`, `search` (History, `search`) | `history` | not asked |
| `cost_records` (Cost tab, `cost`, the `cost` alert) | `cost` | not asked |
| `index_sessions` (local index, M14) | `history` | not asked |
| `stored_id`, `old_stored_cost_lacks_cache_writes` (local index) | `history` or `cost` | the id as is; no |
| `reference_ids`, `is_full_session_reference` (`tasks`, `view`, `activity` references) | any | no ids |
| `tasks` (`tasks`, `taskProgress`) | `tasks` | empty |
| `full_first_prompt` (`--full` output) | any | the card's prompt |
| `subagent_calls` (`tree`, `wait --children`) | `subagent_calls` | none |
| `record_type_name`, `observe_status_record`, `unreadable_record_is_uncertain` (M2) | record files | the record's `type`; no status rule; a bad line makes the status uncertain |
| `detection_failure_reason`, `readable_root_problem`, `doctor_checks` | any | the generic reason; none; nothing added |
| `badge_label` (frontend badge, macOS widget) | always | the harness label in capitals |
| `harness` (the registry entry) | not a reports-only provider (`Capabilities::reports_only`) | the provider's `registry.json` entry |

These capabilities are read by code: `detection`, `conversation`,
`activity`, `review`, `cost`, `history`, `tasks`, `subagent_calls`, `error_marker`
and `record_times` (the alert rules), `wait_start` (the `waiting` alert
rule), `stop`, `rename`, `c9watch_titles`
and `primary`. These are only declared for now: `open`, `subagents`,
`waiting_signal` and `hooks`. Every capability of every provider is
written out in `every_capability_is_pinned`, so flipping one fails a
test. Whether one session can be opened, stopped or renamed is still its
own `canOpen`, `canStop` and `canRename`, which detection sets.

`primary` is Claude Code, and only one provider has it. It is the poll's
swappable backend (CLI or legacy). Its diagnostics are the list's, and
the app keeps its last cards while only it fails. A new provider leaves
it off.

### Providers the contract has to fit

- **`Reported` (M10, `adapters/reported.rs`)**: no transcript, no
  conversation; a hook reports its sessions to c9watch (`c9watch report`,
  `docs/report.md`). `data_sources: &[Reports]`, `detection: false`, and
  `supplied_sessions` returns the reported rows
  (`DetectedSession::read_only`: pid 0, no open, stop or rename; the
  row in the payload). The list, `watch` and the app's poll ask every
  registered provider for supplied rows and enrich them through its
  `enrich`. Also checked by the fake provider test
  `a_reported_provider_without_detection_gets_cards`. Three additions to
  the contract came from it (decisions doc, M10, "Ported onto the
  adapter contract"):
  - A reports-only provider (`Capabilities::reports_only`) is not a
    harness and has no `registry.json` entry, so `doctor` never lists
    it. It is registered after every harness; generic code that reads
    harness entries (`unreadable_sources_with`) skips it, and
    `adapters_follow_the_harness_registry` compares the other adapters
    with the registry. It is not in `SessionProvider::ALL` (no
    `--provider` value); `ProviderFilter::ALL` includes it, a filter of
    named providers does not. The frontend lists keep it out of
    `PROVIDERS` and add it after the registry
    (`scripts/test-provider-registry.mjs`, `REPORTS_ONLY`).
  - `wait_start`: while a reported session waits, its alert clock is the
    wait's start. The `waiting` alert rule needs `record_times` or
    `wait_start`; `stalled` still needs `record_times`.
  - `enrich_pass` and `EnrichContext::reports`: the reports read once per
    enrichment, and per-provider state built from every session of the pass.
    Codex uses both to show a thread's own reported wait, which an
    ancestor thread's prompt ends; Cursor uses the reports only.
- **OpenCode from its database (M8, done)**: `data_sources:
  &[Database, Server]`, reading in `detect_checked` and `detect_polled`
  through a shared source in `owners.rs` (`session/opencode_db.rs`). The
  database's checks (locked, unknown layout) are adapter methods
  (`readable_root_problem`, `doctor_checks`). Whether an indexed session's
  source still exists is the adapter method `source_state`: the default
  checks the file; OpenCode checks the session's row in the database, and
  answers "unknown" while the database cannot be read (test
  `a_database_source_is_gone_when_its_row_is_gone`). OpenCode has no
  `history`, `cost_records` or `index_sessions` yet.
- **GitHub Copilot CLI (M9)**: a file-based provider, `data_sources:
  &[Files]`, `recordFiles` in the registry. Every method it needs exists.
- **Grok Build**: records in more than one folder. `dataRoot` and
  `recordFiles` are lists, and `data_sources` has one entry per source.
  The index sweep, doctor's record scan and root check, and History
  through `harness::record_roots` read every root. The shown root and the
  compatibility page join them with ", ". Grok Build's capture mode
  depends on the Monitor hint (`monitorHint`, the owner decision for
  Cursor), which is registry data.

## Files a new provider touches

What a file-based provider with detection, a card, a conversation,
corpus, a `list` golden and an accuracy-matrix row touches. The paths
are for `<p>`, the provider's key (for example `copilot`).

### Rust (4 files)

1. `src-tauri/core/src/session/source.rs`: the `SessionProvider`
   variant, `ALL`, `as_key`, `label`, the `ProviderFilter::ALL` mask, and
   the label list in `provider_labels_are_product_names`. In the core
   crate, `as_key` and `label` are the only exhaustive matches.
2. `src-tauri/core/src/harness/registry.json`: the harness entry (label,
   `shortLabel`, optional `helpLabel`, `treeLinks` (what `tree` links,
   "no links" without subagents), binaries, version probe,
   `dataRoot`, `recordFiles`, `knownRecordTypes`, `verifiedVersion`,
   `corpusDir`, `monitorHint`, `features` (as the `activity` and `review`
   capabilities say), `resumeCommand` (only one you have run: without it
   the app offers the session ID)). The frontend's provider lists, the badge
   texts, the `c9watch --help` line and the `--provider` flag help are
   read from it.
3. `src-tauri/core/src/session/adapters/<p>.rs`: the adapter. It holds
   the reader (detection), the card, the conversation, History and cost
   if any, and the record rules, and its own tests, including the corpus
   replay that writes the `list` golden (item 7). A provider with a lot
   of code can use a folder, `adapters/<p>/mod.rs` and more, like
   `codex/`. That is more files, so keep it to one for M9.
4. `src-tauri/core/src/session/adapters/mod.rs`: `mod <p>;`, one line in
   the registry list, and the provider's row in the tests that write the
   values out (`every_capability_is_pinned`,
   `badge_labels_are_the_frontend_and_widget_labels`, and
   `descriptive_capabilities_have_their_reasons` if it has a waiting
   signal or subagents). The order is display order, and it must match
   `SessionProvider::ALL` and `registry.json` (tested).

### Tests and fixed data (4 files)

5. `src-tauri/core/tests/corpus/<p>/manifest.json`: the corpus manifest
   (M3). The daily version check and the manifest test read the provider
   list from the harness registry, so neither needs editing.
6. `src-tauri/core/tests/corpus/<p>/home/…`: one sanitized record file.
   It must be real, never made up. Synthetic fixtures go under
   `tests/fixtures/` and are labelled synthetic.
7. `src-tauri/core/tests/fixtures/cli-golden/list-<p>.json`: the
   provider's `list` golden (new file).
8. `src-tauri/core/tests/fixtures/cli-golden/doctor.json`: `doctor` lists
   every provider in the registry, so the golden gains a row.

A provider with no real record yet has `"corpusDir": null` in the
registry instead of items 5 and 6. It must then be a preview with an
empty `verifiedVersion` (`verified_versions_match_the_corpus_manifests`),
so `doctor` shows it unverified; the corpus tests skip it, and the daily
version check lists it as "not checked". Its `list` golden comes from a
fixture under `tests/fixtures/` labelled synthetic (one file, in place of
the two corpus files).

### Docs (7 files)

9. `docs/accuracy-matrix.md`: the provider's row.
10. `src-tauri/core/src/session/accuracy_matrix.rs`: the cells behind that
    row. A test compares the doc with this table.
11. `website/src/content/docs/compatibility.md`: the harness table, the
    agent and key lists and the CLI coverage table, rendered from
    `registry.json` and the adapters' capabilities; and a line about the
    agent in the agents table and the TL;DR.
12. `docs/cli.md`: the agent and key lists, the "Provider coverage"
    table and the providers that can show `NeedsAttention` (rendered).
13. `skills/c9watch-cli/SKILL.md`: the same lists, table and
    `NeedsAttention` sentence (rendered).
14. `docs/alerts.md`: the rule × provider table (rendered from
    `AlertRule::supports`) and the provider's line under "Per provider".
15. `website/src/content/docs/how-it-works.md`: the agent list
    (rendered), and the provider's row in "Providers" and its status rule.

The rendered parts sit between `<!-- harness:… -->` markers.
`harness::doc_lists::doc_lists_match_the_registry` fails when one is out of
date and prints the text; `UPDATE_DOCS=1` rewrites them in place. Only the
renderings change for a new provider; the prose around them does not name
the providers one by one.

### Frontend (0 files)

`src/lib/provider.ts` (`PROVIDERS`, badge, filter and short labels),
`src/lib/types.ts` (`SessionProvider`), `src/lib/session-tree.ts` and
`src/lib/session-utils.ts` (the stale notice) read `registry.json`. The
node tests that load these modules alone inline that JSON import
(`scripts/typescript-fixture.mjs`). `scripts/test-provider-registry.mjs`
checks that a provider added to the registry reaches all four with no
edit. A provider with no colour of its own gets the muted badge, in the
app (`ProviderBadge.svelte`) as in the macOS widget (`Theme.swift`).

### Only in some cases

- `docs/cli-contract.md`: its rendered list of `list` goldens replayed
  from real records changes when the provider gets a `corpusDir` and its
  corpus golden, not when it starts with a synthetic one.
- `src-tauri/core/src/session/owners.rs`: a provider whose source keeps
  incremental parsing state shared between the app's poll and the
  commands (as Codex, Cursor and Pi do) adds a slot there. An adapter
  that keeps its source in a static in its own file, or reads without
  state, does not. The rename guard (`has_non_claude_session`) asks every
  other provider through its adapter's `reference_ids`, so a provider
  without a slot is in it with no edit.
- `src-tauri/core/src/harness/mod.rs`: only if the new entry leaves
  `monitorHint` on. `cursor_and_opencode_are_left_out_of_the_hint`
  lists the hinted providers (an owner decision).
- `src-tauri/core/src/harness/doctor.rs`: only for a check that needs
  something from the environment that `DoctorEnv` does not hold yet (as
  OpenCode's server check holds `opencode_server`). The check itself is
  the adapter's `doctor_checks`.
- `src-tauri/core/src/session/source.rs` again for a new
  `SessionSurface`, only if the provider's sessions need one (most use
  `Unknown` or `Cli`).
- `macos-widget/Widget/Theme.swift` and
  `src/lib/components/ProviderBadge.svelte`: a badge colour of its own.
  Without one the badge is muted (`textMuted`, `--text-muted`).
- `src/lib/session-tree.ts`: it names Claude Code where Agent calls hang
  (`providerOf(session) === 'claudeCode'`), the mirror of the
  `subagent_calls` capability. A second provider with subagent calls
  edits that line.
- The headlines of `README.md`, `website/src/content/docs/index.mdx` and
  `features.md` name the supported agents only (OpenCode, a preview, is
  not in them: the owner's choice). A provider that becomes supported is
  added there.
- Nothing else names the providers one by one: the `history`, `search`
  and `cost` help lines are built from the capabilities
  (`harness::help_with_providers`), the schemas describe `provider` as an
  open set, and `docs/cli-contract.md` and `SKILLS.md` do not list them.
  The `list` golden check (`cli::contract`) reads the `list-<provider>.json` of every registry provider that has one.

### The count

**15 files** (items 1 to 15), against the M9 target of 12. Following
the roadmap, the provider's PR also records its choices in
`docs/roadmap-2026-12-decisions.md`: 16. Without a real record (see
above) it is one fewer file and one more fixture: still 15.

Items 11 to 15 are docs that say, for each provider, what it supports.
Four of them were hand-written lists before (see the decisions record,
M9 preparation); they are now rendered, so they cannot go stale, but each
still changes when a provider is added. Fewer files would mean fewer
docs that describe the providers, not less work.

The fake provider (`SessionProvider::Fake`, test builds only) is
registered with nothing but an adapter and its own harness entry, and
reaches every part of the contract listed above.

Before M7, a new provider also had to edit these, for the build, a test
or a correct answer: `session/enrichment.rs`, `session/conversation.rs`,
`session/state.rs`, `session/record_health.rs`,
`session/local_index/import.rs`, `session/alerts.rs`,
`session/corpus_replay.rs` and `scripts/harness-drift.mjs`. After the
first M7 pass these still named providers and are now behind adapter
methods: `session/history.rs`, `session/cost.rs`, `cli/cost.rs`,
`session/local_index/{mod,read}.rs`, `cli/session_ref.rs`, `cli/tree.rs`,
`session/tree.rs`, `cli/session_json.rs`, the stop and `tasks` checks in
`cli/mod.rs`, `session/mod.rs` (rename), `harness/mod.rs`,
`harness/doctor.rs` and `src-tauri/src/macos_widget.rs`. Before M9's
preparation (branch `feature/provider-lists-from-registry`) the four
frontend files above and the `--help` line in `cli/mod.rs` were edited
too (16 files).

### Where generic code still names one product

These are about one product and stay as they are:

- `c9watch self` (`cli/mod.rs`) walks the process tree for a `claude`
  process: it finds the calling Claude Code session, by definition.
- The stop refusal ("only a Claude Code session can be stopped") and
  the `tasks` refusal ("tasks are only available for Claude Code") read
  the `stop` and `tasks` capabilities, but their wording names Claude
  Code, the only provider with them. A second provider with `stop` or
  `tasks` changes the wording (and the `stop-not-claude-code` golden).
- `DetectedSession::with_legacy_defaults` and serde's default provider
  are Claude Code: payloads from before providers existed.
- `HistoryEntry` has `codex_title` and `cursor_title`, and `Session`
  has `codex_title` and `cursor_title`: JSON fields of the output
  contract. A new provider's harness title goes in `custom_title` or
  `ai_title`, or needs a new field (a contract change).
- The Memory tab (`session/memory.rs`) reads Claude Code's and Codex's
  memory files. It is not part of the adapter contract.
- `session/detector_cli.rs`, `session/codex.rs`, `cursor.rs`, `pi.rs`
  and `opencode.rs` are the providers' readers, outside `adapters/`
  because many tests address them there.

## Steps

1. Read the harness's records. Put a sanitized real record under
   `tests/corpus/<p>/` with its manifest (see `tests/corpus/README.md`).
2. Add the variant in `source.rs` and the entry in `registry.json`.
3. Write `adapters/<p>.rs`. Start from `Capabilities::NONE`, set
   `data_sources`, and turn on only what the provider really has.
   Implement `detect_checked` and `detect_polled` (usually one source
   shared through `ProviderSourceOwners`, or one the adapter keeps
   itself), then `enrich`, then `conversation`, History and cost if the
   provider has them, and the record rules if the status reads records.
   Keep detection data for the card in `DetectedSession::payload`.
4. Register it in `adapters/mod.rs` and add its rows to the pinning tests
   there.
5. Run the core tests (`cargo test -p c9watch-core --no-default-features
   --features cli`). These failures say what is missing:
   - `adapters_follow_the_harness_registry` and
     `every_provider_has_one_registry_entry_in_provider_order`: the
     adapter, the registry entry and `ALL` disagree.
   - `data_sources_match_the_harness_registry`: `Files` in
     `data_sources` needs `recordFiles`, and the reverse.
   - `every_capability_is_pinned`, `alert_rules_follow_the_capabilities`,
     `exactly_one_provider_is_primary` and
     `only_the_primary_provider_stops_and_renames`: the capabilities.
   - `short_labels_are_distinct_short_capitals`: the registry's
     `shortLabel`.
   - `compatibility_page_matches_the_registry`: the website table.
   - `doc_lists_match_the_registry`: the rendered lists and tables of
     items 11 to 15; run it with `UPDATE_DOCS=1` to rewrite them.
   - The corpus replay writes `list-<p>.json` when run with
     `UPDATE_GOLDEN=1` (see `core/tests/support/corpus.rs`). Read the
     file before committing it.
6. Add the accuracy-matrix cells and row, and run
   `node --test scripts/test-provider-registry.mjs` (no frontend file
   changes; the test checks that the registry reaches every list).

`src-tauri/core/src/session/adapters/fake_provider_tests.rs` registers
`SessionProvider::Fake` (a variant of test builds only) with only an
adapter and its own synthetic harness entry with two data roots. It
checks detection and supplied rows, the payload slot, cards, the
conversation, History, deep search, cost, the local index across both
roots, the badge label, the alert rules, record health, stop and
unreadable sources through the registry in use. A provider that is not
registered is never read, and a capability left off makes the generic
code skip it.

## How the list was checked

A sixth provider (`Grok`, two data roots, detection only, `monitorHint`
off) was added to a scratch copy, touching only items 1 to 3 and the
registry line of item 4. It compiled with no other change. The core
tests and the CLI goldens then failed only where this list says a file
is touched:

- item 1: `provider_labels_are_product_names`;
- item 4: `every_capability_is_pinned`,
  `badge_labels_are_the_frontend_and_widget_labels`;
- the `--help` line (then item 5 of 16):
  `help_names_every_provider_and_current_statuses`, now built from the
  registry;
- the corpus (items 5 and 6 now; no corpus in the simulation):
  `every_corpus_record_type_is_known`,
  `verified_versions_match_the_corpus_manifests`,
  `every_manifest_names_its_latest_version_source`;
- item 8: `doctor_matches_the_golden_output`;
- item 11: `compatibility_page_matches_the_registry`.

Three tests that listed the five providers by hand were made to read the
registry instead, so they need no edit: the doctor corpus test, the
failed-detection test, and the registry's data-root form test. Items 9
and 10 are not forced by a test (the accuracy matrix test compares the
doc with the table, and both can leave a provider out); M9 asks for the
row.

That simulation was made on M7, when the count was 16. M9's preparation
removed five files from the list: the `--help` line and the
`--provider` flag help are built from the registry (`harness::cli_about`,
`harness::provider_flag_help`), and the four frontend files read the
registry. `scripts/test-provider-registry.mjs` adds a sixth provider to
a copy of the registry and checks that it reaches `PROVIDERS`, the short
label, the stale notice and the tree with no edit.

A review of M9 found the docs that still named the five providers by hand
(`docs/cli.md`, the CLI skill, `SKILLS.md`, `docs/alerts.md`, the
how-it-works page, `README.md`, the schemas' "Known values", the "4 of 5"
notes of `docs/cli-contract.md`) and two places in code (the `self`-schema
check of four `list` goldens, the rename guard). Left alone, a new
provider would have made them wrong or incomplete. They now render from
the registry, read the capabilities, or are worded without a list; the
count above includes the docs that change as renderings.
