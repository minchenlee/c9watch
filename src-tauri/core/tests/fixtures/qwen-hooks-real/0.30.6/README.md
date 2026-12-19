# Qwen Code 0.30.6 real hook payloads

Captured 2026-12-18 in a Linux container from Qwen Code 0.30.6 (`npm i @qwen-code/qwen-code`,
`--auth-type openai` against a local stub OpenAI-compatible model, so every prompt and answer is
made up). `~/.qwen/settings.json` ran one command hook on each event, saving its stdin payload.

One payload per line, in the order they arrived. Kept only `hook_event_name`, `session_id`,
`timestamp`, `permission_mode`, `notification_type`, `tool_name`, `source`, `reason`,
`stop_hook_active` and, for `PostToolBatch`, each call's `tool_name` and `status`; `cwd` is
rewritten to `/tmp/qwen-probe`. Prompts, tool input and output, messages and the transcript path
are dropped.

- `prompt-approved.jsonl`: `ask` mode, a `touch` command prompted and approved (`PostToolBatch`
  was not hooked in this run), then `/exit`.
- `declined-then-yolo.jsonl`: `ask` mode, an `rm` command prompted and declined ("No"); then yolo
  mode: two commands Qwen Code refused itself (`sleep`) and one 6 s Python run.

Findings: `PermissionRequest` fires only when a prompt is shown; `Notification` `idle_prompt`
fires right after every `PreToolUse` (also in yolo mode, while the tool runs) and after each turn;
a declined prompt sends no `Stop`, only a `PostToolBatch` with status `cancelled`.
