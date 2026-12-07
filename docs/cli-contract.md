# c9watch CLI contract v1

What a script or an agent can rely on when it reads the output of `c9watch`.
Contract v1 starts with the release after v0.12.0. The commands themselves
are described in [cli.md](cli.md); the `watch`/`wait` event line in
[cli-events.md](cli-events.md).

## Inventory: what each command prints

| Command | stdout | `schema` | Promised | Schema file |
|---|---|---|---|---|
| `list` | one JSON object | `1` | yes | [list](schema/list.schema.json) |
| `status` | one JSON object | `1` | yes | [status](schema/status.schema.json) |
| `self` | one JSON object (a `list` session, full form) | `1` | yes | [self](schema/self.schema.json) |
| `view` | one JSON object | `1` | yes | [view](schema/view.schema.json) |
| `history` | a JSON array; `{schema, items}` with `--envelope` | only with `--envelope` | yes | [history](schema/history.schema.json) |
| `search` | one JSON object | `1` | yes | [search](schema/search.schema.json) |
| `stop` | one JSON object | `1` | yes | [stop](schema/stop.schema.json) |
| `watch` | NDJSON: one JSON object per line, until stopped | `1` on every line | yes | [watch](schema/watch.schema.json) |
| `wait` | one NDJSON line (exit 0 and 3), nothing otherwise | `1` | yes | [wait](schema/wait.schema.json) |
| `wait --children` | one NDJSON line, a `tree_done` or `tree_ended` event with `nodes` (exit 0), nothing otherwise | `1` | yes | [wait](schema/wait.schema.json) |
| `tasks` | one JSON object | `1` | yes | [tasks](schema/tasks.schema.json) |
| `activity` | one JSON object | `1` | yes | [activity](schema/activity.schema.json) |
| `review` | one JSON object: a session's card, or the queue without a session | `1` | yes | [review](schema/review.schema.json) |
| `cost` | one JSON object (no flag, `--project`/`--since`, `--session`/`--session-prefix`); a JSON array with `--daily` or `--weekly`, `{schema, items}` with `--envelope` | on objects; arrays only with `--envelope` | yes | [cost](schema/cost.schema.json) |
| `index status`, `index update`, `index clear --yes` | one JSON object (`status` without an index: `{exists: false, path}`) | `1` | yes | [index](schema/index.schema.json) |
| `doctor` | one JSON object | `1` | yes | [doctor](schema/doctor.schema.json) |
| `tree` | one JSON object | `1` | yes | [tree](schema/tree.schema.json) |
| `schema <command>` | the schema file, as text (it is JSON) | none: the file is the definition | the file content is what `docs/schema/` holds | — |
| any command, on failure | stderr: one JSON object `{"error": "..."}`, exit 1 (`wait`: exit 4 when no single live session matches) | none | the shape, not the wording | [error](schema/error.schema.json) |
| usage errors (unknown command or flag, missing argument) | stderr: text from the argument parser, exit 2 | — | only the non-zero exit code | — |
| `--help`, `--version` | text | — | no | — |
| `hooks`, `usage-bridge` | text for Claude Code's hook and status-line protocols, and one line of text for `--install`/`--uninstall` | — | no: they serve Claude Code, not scripts | — |
| `report --from <harness>` | nothing; always exit 0, whatever the input (a hook must never decide anything) | — | the empty stdout and exit 0 | — |
| `report --source … --session … --state …` | nothing; exit 0, `1` with the JSON error when the state cannot be written, `2` for an invalid value | — | the empty stdout and the exit codes | — |
| `report --install codex`, `--uninstall codex` (`--dry-run`) | text: what is or would be added or removed | — | no: text for a person | — |

`--pretty` changes only the whitespace of JSON output.

## What is promised

For each promised output:

- **The fields named in its schema file keep their name, type and meaning.**
  `c9watch schema <command>` prints the file; the files are in
  [`docs/schema/`](schema/) (JSON Schema, draft 2020-12). A file's `$id`
  (`https://raw.githubusercontent.com/minchenlee/c9watch/main/docs/schema/v1/<command>.schema.json`)
  is an identifier that names the schema number, not where the file is:
  while `1` is the current number, the v1 files live at
  `docs/schema/<command>.schema.json`. When an output gets a new schema
  number, its v1 file is kept under `docs/schema/v1/` and the new file takes
  its place in `docs/schema/`.
- **`schema` is `1`.** A JSON object output carries it as a field. An array
  output (`history`, `cost --daily`, `cost --weekly`) stays a bare array, so
  `c9watch history | jq '.[]'` keeps working; `--envelope` prints
  `{"schema": 1, "items": [...]}` with the same items. The NDJSON lines of
  `watch` and `wait` and the `activity` object had `schema: 1` before v1.
- **Status values are frozen.** `status`, `previousStatus` and the keys of
  `byStatus` are one of `Working`, `NeedsAttention`, `WaitingForInput`,
  `Connecting`. No other value is printed. A new value would be a breaking
  change.
- **`Connecting` is also the value for "no confident status".** A session
  c9watch cannot classify with confidence is printed as `Connecting`, not as
  a new value. Additive fields may accompany it to say so
  (`statusCertainty: "uncertain"` and `statusCertaintyReason` on a session
  in `list`, `self`, `watch` and `wait`, omitted when the status is certain;
  `status` adds `uncertain`, the count, omitted when 0; roadmap M2). They do
  not change the status value: such a session is still counted under
  `Connecting` in `byStatus`.
- **A source that cannot be read is not a status.** `list` names it in
  `diagnostics.unreadableSources` (`provider`, `reason`; left out when empty)
  and shows no session for it with a status (roadmap M2).
- **Field names that look old stay.** `status` prints `needsPermission`: the
  sessions whose status is `NeedsAttention`. The field keeps that name; the
  status value is `NeedsAttention`.
- **Exit codes** are part of the contract (table below). Each code has one
  meaning across commands; `2` is only a usage error.
- **An unknown command never opens the app.** Any first argument that does
  not start with `-` is a command; an unknown one is a usage error (exit 2).
  The desktop app opens only when `c9watch` gets no argument, or a first
  argument that starts with `-` and is not a CLI flag.
- **Records whose source is gone.** With the local index
  ([local-index.md](local-index.md)), `history`, `cost` (its records and
  `--session`) and `activity` can print sessions whose transcript was deleted;
  they carry `sourceGone: true` (the field is absent otherwise). The `cost`
  of a gone session's `activity` can carry `cacheWriteTokensUnknown: true`
  when the index kept a summary that did not record cache writes.
  `index update` reports `pruneSkipped` and the other counts named in its
  schema.
- **`watch` event kinds.** `started`, `status_changed`, `stopped`, and
  `alert` (roadmap M11, printed only with an `--alert-*` flag). An `alert`
  line has `rule` (`stalled`, `waiting`, `cost`, `error`), `since`
  (`stalled`, `waiting`, `error`), `minutes` (`stalled`, `waiting`),
  `costUsd` and `thresholdUsd` (`cost`), and no `session` object; all are
  in the [watch](schema/watch.schema.json) schema. `wait` never prints an
  `alert` line. An `--alert-*` value out of its bounds is a usage error
  (exit 2). Details in [cli-events.md](cli-events.md#alerts).

Not promised: the order of fields in an object, whitespace, the wording of
error messages, help text, and the values of fields the schema marks as
free text (prompts, snippets, titles).

### Exit codes

| Code | Meaning | Commands |
|---|---|---|
| `0` | Success (`wait`: the condition is met; the event is on stdout) | all |
| `1` | Error: one JSON object `{"error": "..."}` on stderr | all |
| `2` | Usage error: text from the argument parser on stderr (an unknown command or flag, a missing or invalid argument, such as `list --status` with a value that is not one of the four statuses) | all |
| `3` | The session stopped before `needs-input`; the `stopped` event is on stdout | `wait` (not with `--children`) |
| `4` | No live session matches, or more than one does (with `--children`, also a subagent key: it is not a session); JSON error on stderr | `wait`, `wait --children` |
| `124` | `--timeout` ran out; nothing on stdout | `wait`, `wait --children` |

`watch` runs until it is stopped; `hooks` and `usage-bridge` follow Claude
Code's protocols and are not promised. Changed in v1: `wait`'s "no single
live session matches" was `2` up to v0.12.0, the same code as a usage
error; it is `4` now. `list --status <value>` with a value that is not one
of the four statuses printed an empty list (exit 0) up to v0.12.0; it is a
usage error now, and the message names the four values. Matching stays
case-insensitive.

## Known behaviour

- `--envelope` on a `cost` form that prints an object (no flag,
  `--project`/`--since`, `--session`) is accepted and changes nothing.
- The desktop binary keeps opening the app for a first argument that starts
  with `-` and is not a CLI flag: macOS passes `-psn_…` when it starts the
  app. An unknown flag in that position therefore opens the app instead of
  printing a usage error; an unknown command (no leading `-`) never does.
- Routing changes in the desktop build that came with v1: `--pretty` as the
  only argument is a usage error (exit 2; it used to open the app),
  `--pretty` before a command runs the command, and `help` prints the help
  (exit 0).
- `--pretty` has no effect on `watch` and `wait`: they always print one
  compact JSON object per line.
- `index clear` without `--yes` changes nothing and prints an error (exit 1).
- `report` adds sessions of sources without an adapter to `list`,
  `status`, `self`'s session shape, `watch`, `wait` and `tree` (as roots):
  `provider: "reported"`, `id: "<source>/<session>"`, `pid: 0`,
  `reportedSource`. Additive in v1 (a new value of the open provider set, a
  new field); not shown with `--provider`. `view` and `activity` on one
  exit 1 ("a reported session has no conversation").
- `report --source grok` changed meaning with the Grok Build adapter
  (provider `grokBuild`, preview): before, `grok` was a source without an
  adapter and its sessions were listed as `provider: "reported"`, `id:
  "grok/<session>"` with the given `projectPath`. Now a `grok` report
  applies to the Grok Build session of that id, like `codex` and `cursor`:
  the `reported` row for it is no longer listed, `--project` is not used
  for it, and a `grok` report whose session c9watch does not see on disk
  shows nowhere. `report --from grok` reads Grok Build hook events
  (`docs/report.md`).
- The `list` goldens replayed from real records today: <!-- harness:list-goldens -->`list-claude-code.json`, `list-codex.json`, `list-cursor.json`, `list-pi.json` and `list-opencode.json`<!-- /harness:list-goldens -->
  (a test keeps this list to the files). OpenCode's (`list-opencode.json`,
  added in M8) comes from its corpus database rows, read by the database
  reader. A new provider need not have one; one with no real record yet
  may have a golden from a synthetic fixture (below).

## How outputs change

- **Adding is not breaking.** A new field, a new optional flag, a new
  command, a new value of an open set (provider, surface, `kind`,
  `agentKind`, `sourceHealth`, `watch` event kinds, `activity` event kinds)
  needs no new schema number. Read fields by name and ignore the ones you do
  not know; skip `watch` lines whose `event` you do not know and `activity`
  events whose `kind` you do not know. The schema files are open (they allow
  fields they do not name) for this reason.
- **Breaking changes raise that output's `schema` number**: removing or
  renaming a field, changing its type or meaning, a new status value, an
  array output that becomes an object. Each output has its own number; a
  change to `list` does not change `activity`.
- **Deprecation.** A field that is going away is first marked deprecated in
  its schema file (`"deprecated": true`) and in the changelog. It is still
  printed for at least 2 minor releases after that, and the output's `schema`
  number goes up when it is removed.
- A breaking change to a contract v1 output needs the owner's approval
  (`docs/roadmap-2026-12.md`, hard stops).

## Session addressing

Commands that take one session accept a session key `provider:id` (as `list`
and `watch` print it in `sessionKey`), a session ID, or a unique prefix
(details per command in [cli.md](cli.md)).

`stop` takes a PID (the form from before v1) or a key. It accepts only an
exact Claude Code key (`claudeCode:<session-id>`): what can be stopped did not
change, and a key of another provider is refused before any process is read.
In both forms c9watch signals only a session its own detection reports as a
stoppable Claude Code session, and only while that process has the start time
detection saw (a PID that now belongs to another process is refused). When
more than one stoppable process reports the same key, the key form signals
none of them and the error names their PIDs (`... matches N processes (PIDs
...); not stopping any: stop one by PID`); one match behaves as above.

## How the contract is checked

- Every JSON golden file in `src-tauri/core/tests/fixtures/cli-golden/` is
  validated against its schema file by
  `cli::contract::tests::every_golden_matches_its_schema` (validator: the
  `jsonschema` crate). It is validated twice: against the published file,
  and against a closed copy that rejects fields the file does not name, so a
  new field cannot be printed without being added to the schema.
- `src-tauri/tests/cli_golden.rs` runs the CLI binary and compares
  `list`, `status`, `watch`, `wait`, `history`, `search`, `view`, `tasks`,
  `cost`, `stop`, `activity`, `index`, `tree`, `doctor` and `wait --children`
  with the goldens, and checks that
  `c9watch schema <name>` prints each file in `docs/schema/` byte for byte.
- `list` has a golden `list-<provider>.json` for each provider whose corpus
  record can be replayed (from `session::corpus_replay`). A provider with no
  real record yet gets its golden from a fixture under `tests/fixtures/`
  labelled synthetic, made in its adapter's tests; the provider is then
  unverified (`doctor`). OpenCode's was added in M8 (see
  [roadmap-2026-12-decisions.md](roadmap-2026-12-decisions.md#m8)). Every
  per-provider golden is also checked as `self` objects
  (`cli::contract::tests::list_golden_sessions_match_the_self_schema`).
- Reported rows are checked against the `list`, `self` and `tree` files
  (published and closed) by `cli::report::tests::reported_rows_match_the_schema_files`.
- The unit test `cli::dispatch_tests::unknown_subcommand_exits_nonzero`
  checks the app/CLI decision of the binary's entry function without
  starting anything.

## Example

[`scripts/examples/wait-for-turn.sh`](../scripts/examples/wait-for-turn.sh)
waits until a session finishes its turn and prints what it changed, using
only promised fields and exit codes.
