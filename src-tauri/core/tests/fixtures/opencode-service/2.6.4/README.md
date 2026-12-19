# OpenCode 2.6.4 background service replies

Captured 2026-12-18 from a real `@opencode/cli` 2.6.4 (`opencode service start`,
then `opencode.exe serve --service`) on Linux. The model was a local stub
OpenAI-compatible server that answered with one `shell` tool call
(`touch probe.txt`) or one `question` tool call; no hosted model was used.
The session was created and prompted through the service's own HTTP API.

- `permission-pending.json`: `GET /api/permission/request?location[directory]=…`
  while the `shell` call waited for approval (rule `{"action":"*","effect":"ask"}`).
- `permission-after-reply.json`: the same request after
  `POST /api/session/<id>/permission/<request>/reply {"decision":"once"}`.
- `form-pending.json`: `GET /api/form?location[directory]=…` while the
  `question` tool waited for an answer.
- `service.json`: the shape of `$XDG_STATE_HOME/opencode/service.json`
  (mode 0600); the password is replaced.

The working directory is rewritten to `/tmp/oc-probe`. Ids are OpenCode's own
random ids from that run.
