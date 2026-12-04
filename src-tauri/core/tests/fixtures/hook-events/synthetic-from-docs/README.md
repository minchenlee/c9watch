# Hook events: SYNTHETIC, written from the documentation

**These payloads were not captured from a running harness.** They were
written by hand on 2026-12-04 from the hook documentation of each harness,
because the build container has neither Codex nor Cursor installed:

- Codex: <https://learn.chatgpt.com/docs/hooks> (redirected from
  <https://developers.openai.com/codex/hooks>).
- Cursor: <https://docs.grok.com/build/agents-window/hooks> (redirected
  from <https://cursor.com/docs/hooks>).

Field names follow those pages; values (ids, paths, text, versions) are
made up. Real payloads may differ in fields the docs do not list, in the
form of `session_id`, and in event order.

Only the Cursor case is left. The Codex cases were removed once real
Codex 0.174.0 payloads were captured (`../captured-2026-12-04/`), which
cover the same scenarios. Cursor is no longer a target and was never
captured.

They are not corpus records and do not belong under `tests/corpus/`.
`src/session/hook_replay.rs` replays every set in `../*/manifest.json`; the
manifest gives the status expected after each line. To replace them with
real captures, follow `docs/hook-capture-guide.md`.
