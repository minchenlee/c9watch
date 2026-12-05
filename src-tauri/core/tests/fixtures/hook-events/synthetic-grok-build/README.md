# Hook events: SYNTHETIC Grok Build payloads, written from the documentation

**These payloads were not captured from a running Grok Build.** They were
written by hand on 2026-12-04, because no Grok Build install or subscription
is available to the project. Sources, read only (nothing was run):

- The Grok Build 1.x hook guide, open-source grok-build at commit
  2bdd1d6a6369de0e8c68132ea4539e9abd9e14a8,
  `crates/codegen/xai-grok-pager/docs/user-guide/10-hooks.md`.
- The hook envelope in the same commit,
  `crates/codegen/xai-grok-hooks/src/event.rs` (`HookEventEnvelope`,
  `to_hook_json`): camelCase keys, with snake_case copies of `sessionId`,
  `toolName` and a few others, and `hook_event_name` holding the PascalCase
  event name.
- The order of tool events in the same commit,
  `crates/codegen/xai-grok-shell/src/session/acp_session_impl/tool_calls.rs`
  (a call's `PreToolUse` is awaited before its permission check, lines
  1633-1659 before 1824 and 1840-1847) and `hook_dispatch.rs` (results carry
  the same `toolUseId`). `manifest.json` lists every file and line used.

Field names follow those sources; values (ids, paths, times, text) are made
up. Real payloads may differ in fields the sources do not show and in event
order. They are kept apart from the captured Codex events
(`../captured-2026-12-04/`) and from the Cursor set (`../synthetic-from-docs/`).

They are not corpus records and do not belong under `tests/corpus/`.
`src/session/hook_replay.rs` replays every set in `../*/manifest.json`. To
replace them with real captures, follow `tests/corpus/README.md`, section
"Capturing a Grok Build record".
