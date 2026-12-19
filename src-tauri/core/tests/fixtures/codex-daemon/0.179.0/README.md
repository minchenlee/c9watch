# Codex 0.179.0 managed daemon replies

Captured 2026-12-18 from a real Codex CLI 0.179.0 (`npm i @openai/codex`) on
Linux: a plain `codex` TUI in tmux, which ran its thread in the managed
`codex app-server --listen unix:// --managed-daemon`. The model was a local
stub Responses API server that answered with one `exec_command` call carrying
`sandbox_permissions: "require_escalated"`; no hosted model was used.

Requests were sent as JSON-RPC over a WebSocket on
`$CODEX_HOME/app-server-control/app-server-control.sock`
(`initialize`, `initialized`, `thread/loaded/list`, `thread/read`).

- `loaded-list.json`: `thread/loaded/list`.
- `read-waiting-on-approval.json`: `thread/read` while the TUI showed
  "Would you like to run the following command?".
- `read-active-after-approval.json`: `thread/read` 38 s after an escalated
  `sleep 50 && …` call that was approved after about 14 s (the case the old
  35 s guess showed as needs-you).
- `read-idle.json`: `thread/read` after the turn ended.

Paths are rewritten to `/tmp/codex-home` and `/tmp/codex-probe`. Ids are the
run's own.
