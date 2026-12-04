# Harness record corpus

Real records written by the coding agents that c9watch reads, with all private content removed.
One sample for each provider. Each provider folder has a `manifest.json` that says what the sample is.

| Provider | Sample | Harness version | Scenario |
|---|---|---|---|
| Claude Code | `claude-code/home/.claude/projects/...` | 2.1.329 | idle |
| Codex | `codex/home/.codex/sessions/...` | 0.171.0 | idle |
| Pi | `pi/home/.pi/agent/sessions/...` | not recorded | idle |
| Cursor | `cursor/home/.cursor/projects/...` | not recorded | idle |
| OpenCode | `opencode/opencode.sql` | 2.0.15 | idle |

## Layout

For the four file-based providers, `<provider>/home` mirrors the layout under the user's home
directory. A test can point `HOME` at it, or copy the file into a temp dir.
The session ids are unique across providers, so the four `home` trees can be merged into one.

OpenCode keeps its data in SQLite. The sample is SQL text, not a database file.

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

## Limits

- Live status depends on the clock and on the process table. These records are old on purpose,
  so a replay test must inject a live process, and must move the timestamps when it needs a
  "working" or "waiting" case.
- `expectedStatus` in the manifests comes from the idle row of `docs/accuracy-matrix.md`.
  No replay test exists yet.
- There is one sample for each provider and all of them are finished turns.
- The Pi and Cursor records do not say which harness version wrote them.
- The OpenCode sample cannot be replayed yet: c9watch reads OpenCode over HTTP today.
- To add or refresh a sample, sanitize a new record with the same rules and run the same checks.
  Do not commit a raw record.
