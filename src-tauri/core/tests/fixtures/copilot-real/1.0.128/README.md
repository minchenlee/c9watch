# Copilot CLI 1.0.128 — real session logs

Written by the real GitHub Copilot CLI 1.0.128 (npm `@github/copilot`, Linux
x64) on 2026-12-18. Only the model was fake: a local OpenAI-compatible stub
(`COPILOT_PROVIDER_BASE_URL`, `COPILOT_MODEL`, `COPILOT_OFFLINE=1`) that asks
for one `bash` call (`touch probe.txt`) and then answers "Done.".

Changes made for the fixture: paths rewritten to `/tmp/copilot-probe` and
`/tmp/copilot-home`; the text of `system.message` and `instruction.update`
(Copilot CLI's own prompt) replaced; `session.tool_baseline` cut to three
tools. Every record type, id, field and time is as written.

- `prompts-approved.jsonl`: interactive session. Turn 1: a shell prompt,
  answered "Yes" after 16 s (`permission.requested`, then
  `permission.completed` with `decisionSource: human_response`). Turn 2:
  the same, answered "Yes, and don't ask again for `touch` in this repo"
  (`approved-for-location`). Turn 3: the command, now allowed by that rule,
  runs with **no** `permission.requested` at all. Ends with
  `session.shutdown` (the TUI was closed).
- `prompt-open.jsonl`: `prompts-approved.jsonl` cut just after the first
  `permission.requested`, as the log stood while the prompt was on screen.
- `allow-all-killed.jsonl`: a session started with `--allow-all-tools`: the
  command runs with no `permission.requested`. The process was then killed
  with SIGKILL, so there is no `session.shutdown`.

Process evidence seen in the same runs: while a process has a session open,
its folder holds `inuse.<pid>.lock` (the pid as text) and `inuse.<pid>.hold`
(kept open by the process). A normal exit removes both; after SIGKILL both
stay behind.
