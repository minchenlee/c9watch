# Roadmap 2026-12: decisions

Choices made while working on `docs/roadmap-2026-12.md` that can be reverted (rule 7 of that file).

## M3

Dated 2026-12-04.

- **"Last verified version" is `harnessVersion` in each corpus manifest.** It is the version that wrote the record, and the replay test checks it against the record. No second field. To move it forward, replace the record.
- **`latestVersionSource` is a new manifest field.** It names the public source of the latest released version, so the manifest stays the only place that lists a provider. Sources checked from the build container on 2026-12-04: npm `@anthropic-ai/claude-code`, `@openai/codex`, `@earendil-works/pi-coding-agent`, `@opencode/cli`, and the Cursor CLI installer at `https://cursor.com/install`.
- **OpenCode is compared with `@opencode/cli`, not `opencode-ai`.** The record is OpenCode 2.0.15. `opencode-ai` only publishes OpenCode 1 (latest 1.19.6); OpenCode's own installer says OpenCode 2 ships as `@opencode/cli`.
- **Pi is compared with `@earendil-works/pi-coding-agent`.** `@mariozechner/pi-coding-agent` stopped at 0.73.1 and is marked deprecated in favour of it.
- **Cursor's latest version is read from the download URL in the installer script.** Cursor publishes no npm package (`cursor-agent` on npm belongs to someone else). If the script changes shape, the table shows "unknown".
- **Pi and Cursor show "not recorded".** Their records do not say the harness version, so the table cannot say whether they are behind.
- **"How far behind" is the first version part that differs** (for example `minor +3`), not a count of releases. Counting releases needs the full registry document, which is tens of megabytes for some packages.
- **What turns the workflow red:** a script error, a missing or malformed manifest, every version lookup failing (then nothing was checked), or a failing corpus test. Behind, "not recorded" and a single failed lookup stay green. A lookup is tried 3 times.
- **The workflow also fails when no corpus test passed for a provider.** `cargo test <filter>` exits 0 when the filter matches nothing.
- **Runner: `ubuntu-latest`, Rust 1.95.0** (the pin in `ci.yml`), core crate only (`cargo test -p c9watch-core --lib corpus_replay`). The core builds without the GUI libraries; it needs `libssl-dev`. No harness is installed and no secret is used; `permissions` is `contents: read`.
- **Schedule: 05:17 UTC daily**, plus `workflow_dispatch`. Not triggered by pull requests: the same tests already run in `ci.yml` through `cargo test`.
- **The replay tests are a module inside the core crate** (`src/session/corpus_replay.rs`), not a file under `tests/`. The seams that inject a process table (`with_process_probe`, `detector::test_support`) are `pub(crate)`.
- **Two functions became `pub(crate)`** so the test can read a conversation under a temp home: `codex::find_codex_conversation_under_with_progress` and `pi::read_pi_conversation_under_with_tools`. No behaviour changed.
- **Clock control is the file's modification time**, set to one minute ago on a copy. The record's content and its timestamps are not changed.
- **OpenCode has no status replay.** The test loads the SQL and checks the rows. Mapping the rows to the HTTP replies in the test would be a guess at what the OpenCode server does, and the HTTP status comes from the running server. `expectedStatus` stays `null` and the test fails if it is set. This waits for M8.
- **The Cursor replay does not compare the project path.** The transcript has no cwd, and the core decodes the folder name against the local file system, so the result differs by machine.
- **The Cursor sample is replayed as an Agent CLI chat** (an empty chat store folder and open-file evidence are injected), as `accuracy_matrix` does. The record does not say which surface wrote it.
- **The manifests gained `replayTests`** (test names), and OpenCode's gained `sessionId`, `cwd` and `statusReplay`. These describe the sample; no record file changed.
