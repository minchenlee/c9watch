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

## M5

2026-12-04. Docs and one manual-dispatch workflow. No change to the CLI,
the installers or the Homebrew tap.

- **Merge order: M5 goes in after M1 (PR 270) or together with it.** This
  branch is stacked on M1's branch, and the Claude Code guide's `curl`
  fetches `skills/c9watch-cli/SKILL.md` from `main`, which is the pre-M1
  skill until M1 is merged.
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
