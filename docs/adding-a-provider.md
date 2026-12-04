# Adding a provider

How to add a harness (a coding agent whose sessions c9watch shows) since
the adapter contract (roadmap M7). It lists every file a new provider
touches, so the count can be checked against roadmap M9 ("12 files or
fewer").

## The contract

Everything c9watch does with a provider's sessions goes through one
adapter, in `src-tauri/core/src/session/adapters/`:

- `ProviderAdapter` (in `adapters/mod.rs`) is the trait. Only `provider()`
  and `capabilities()` are required. Every other method has a default that
  matches a capability left off.
- `Capabilities` declares what the provider supports. Every flag is
  optional: a provider can be shown with nothing but detection.
- The registry (`adapters::registry()`) lists the adapters in display order.
  Detection, cards, conversations, activity, the record health rules (M2),
  the alert rules (M11), `stop` and the app's poll all walk it. None of
  them names a provider.
- Data that describes the harness rather than code stays in
  `src-tauri/core/src/harness/registry.json` (M2): label, binaries, version
  probe, data root, record files, known record types, verified version,
  corpus folder. `ProviderAdapter::harness()` reads it. Tests pin the two
  lists to the same providers in the same order.

| Method | Capability | Default when off |
|---|---|---|
| `detect_checked` (CLI, web) and `detect_polled` (app poll) | `detection` | finds nothing |
| `polled_error` | `detection`, a provider that always answers the poll | no error |
| `enrich` (the card) | always called | the detected fields, status `Connecting` |
| `conversation` | `conversation` | error: no conversation |
| `activity`, `activity_session_ids` (M13) | `activity` | not supported, no ids |
| `record_type_name`, `observe_status_record`, `unreadable_record_is_uncertain` (M2) | record files | the record's `type`; no status rule; a bad line makes the status uncertain |

These capabilities are read by code: `detection`, `conversation`,
`activity`, `cost`, `error_marker` and `record_times` (the alert rules),
`stop`, `c9watch_titles` and `primary`. These are only declared for now,
and tests pin them: `open`, `rename`, `history`, `subagents`,
`waiting_signal` and `hooks`. Whether one session can be opened, stopped
or renamed is still its own `canOpen`, `canStop` and `canRename`, which
detection sets.

`primary` is Claude Code, and only one provider has it. It is the poll's
swappable backend (CLI or legacy). Its diagnostics are the list's, and
the app keeps its last cards while only it fails. A new provider leaves
it off.

### Providers the contract has to fit

- **A provider with no transcript and no conversation**, such as the
  `Reported` pseudo-provider from PR #281, which only receives what the
  harness reports to c9watch. It uses `data_source: Reports` and turns on
  no other capability. It overrides `enrich` only. With `conversation`,
  `activity`, `stop`, `rename` and `open` off, the defaults answer "not
  supported".
- **A provider read from a database** (OpenCode without a server, M8) uses
  `data_source: Database`. It reads in `detect_checked` and
  `detect_polled`.
- **A file-based provider** (GitHub Copilot CLI, M9; Grok Build) uses
  `data_source: Files` with `recordFiles` set in the harness registry.
  Then the local index (M14) finds its sources under `dataRoot`, and the
  record health rules apply.

## Files a new provider touches

What a file-based provider with detection, a card, a conversation,
corpus, a `list` golden and an accuracy-matrix row touches. The paths
are for `<p>`, the provider's key (for example `copilot`).

### Rust (5 files)

1. `src-tauri/core/src/session/source.rs`: the `SessionProvider`
   variant, `ALL`, `as_key`, `label`, and the `ProviderFilter::ALL`
   mask. The compiler lists every match. Since M7 the only ones are
   `as_key` and `label`, both in this file.
2. `src-tauri/core/src/harness/registry.json`: the harness entry (label,
   binaries, version probe, `dataRoot`, `recordFiles`,
   `knownRecordTypes`, `verifiedVersion`, `corpusDir`).
3. `src-tauri/core/src/session/adapters/<p>.rs`: the adapter. It holds
   the reader (detection), the card, the conversation and the record
   rules, and its own tests, including the corpus replay that writes the
   `list` golden (item 8). A provider with a lot of code can use a
   folder, `adapters/<p>/mod.rs` and more, like `codex/`. That is more
   files, so keep it to one for M9.
4. `src-tauri/core/src/session/adapters/mod.rs`: `mod <p>;` and one line
   in the registry list. The order is display order, and it must match
   `SessionProvider::ALL` and `registry.json` (tested).
5. `src-tauri/core/src/cli/mod.rs`: the top-level `about` line of
   `c9watch --help`. A test asserts that it names every provider's label.

### Tests and fixed data (4 files)

6. `src-tauri/core/tests/corpus/<p>/manifest.json`: the corpus manifest
   (M3). The daily version check and the manifest test now read the
   provider list from the harness registry, so neither needs editing.
7. `src-tauri/core/tests/corpus/<p>/home/…`: one sanitized record file.
   It must be real, never made up. Synthetic fixtures go under
   `tests/fixtures/` and are labelled synthetic.
8. `src-tauri/core/tests/fixtures/cli-golden/list-<p>.json`: the
   provider's `list` golden (new file).
9. `src-tauri/core/tests/fixtures/cli-golden/doctor.json`: `doctor` lists
   every provider in the registry, so the golden gains a row.

### Docs (3 files)

10. `docs/accuracy-matrix.md`: the provider's row.
11. `src-tauri/core/src/session/accuracy_matrix.rs`: the cells behind that
    row. A test compares the doc with this table.
12. `website/src/content/docs/compatibility.md`: the harness table, which
    is rendered from `registry.json`. A test compares them.

### Frontend (4 files)

13. `src/lib/types.ts`: the `SessionProvider` union.
14. `src/lib/provider.ts`: the `PROVIDERS` list (badge and filter
    labels) and `providerShortLabel`.
15. `src/lib/session-tree.ts`: its own provider list. The node test loads
    the module alone, so it cannot import one.
16. `src/lib/session-utils.ts`: the provider names in the stale notice.
    The node tests load this module alone too.

Optional: `src/lib/components/ProviderBadge.svelte` (a badge colour)
and the agent guides.

### The count

**16 files, against the M9 target of 12.** Items 1 to 12 are 12 files:
the Rust side, the corpus, the goldens and the docs fit the target. The
4 frontend files are the gap. Before M7, a new provider also had to
edit these, for the build, a test or a correct answer:
`session/enrichment.rs` (a detector method, the merge call and the
card), `session/conversation.rs`, `session/state.rs` (the poll's
detection and merge), `session/record_health.rs` and
`session/local_index/import.rs` (exhaustive matches),
`session/alerts.rs` (which rules apply), `session/corpus_replay.rs` and
`scripts/harness-drift.mjs` (their provider lists).

A provider whose source is shared between the poll and the commands
through `session/owners.rs` (like Codex, Cursor and Pi) adds a slot
there: one more file. An adapter that keeps its source itself, in a
static in its own file, does not.

The frontend files cannot fold into one without one of these:

- The backend sends each provider's labels (a list from the registry),
  and the frontend stops keeping its own lists.
- The node test loader resolves imports between `src/lib` modules.

Both change the frontend, which M7 does not. See "Open for the owner" in
the M7 section of `docs/roadmap-2026-12-decisions.md`.

## Steps

1. Read the harness's records. Put a sanitized real record under
   `tests/corpus/<p>/` with its manifest (see `tests/corpus/README.md`).
2. Add the variant in `source.rs` and the entry in `registry.json`.
3. Write `adapters/<p>.rs`. Start from `Capabilities::NONE`, set
   `data_source`, and turn on only what the provider really has.
   Implement `detect_checked` and `detect_polled` (usually one source
   shared through `ProviderSourceOwners`, or one the adapter keeps
   itself), then `enrich`, then `conversation`, and the record rules if
   the status reads records.
4. Register it in `adapters/mod.rs`.
5. Run the core tests (`cargo test -p c9watch-core --no-default-features
   --features cli`). These failures say what is missing:
   - `adapters_follow_the_harness_registry` and
     `every_provider_has_one_registry_entry_in_provider_order`: the
     adapter, the registry entry and `ALL` disagree.
   - `data_sources_match_the_harness_registry`: `data_source: Files`
     needs `recordFiles`, and the reverse.
   - `alert_rules_follow_the_capabilities`, `exactly_one_provider_is_primary`
     and `only_the_primary_provider_stops_and_renames`: the capabilities.
   - `help_names_every_provider_and_current_statuses`: the `about` line.
   - `compatibility_page_matches_the_registry`: the website table.
   - The corpus replay writes `list-<p>.json` when run with
     `UPDATE_GOLDEN=1` (see `core/tests/support/corpus.rs`). Read the
     file before committing it.
6. Add the accuracy-matrix cells and row, then the frontend files.

`src-tauri/core/src/session/adapters/fake_provider_tests.rs` registers a
fake provider with only an adapter and a registry. Detection, cards and
conversations reach it, and providers that are not registered are never
read.
