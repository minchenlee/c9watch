# oh-my-pi 19.8.2 — real session log

Written by the real oh-my-pi (`omp`, npm `@oh-my-pi/pi-coding-agent` 19.8.2,
run with bun on Linux) on 2026-12-18. Only the model was fake: a local
OpenAI-compatible stub (`~/.omp/agent/models.yml` provider with
`api: openai-completions`) that asks for one `bash` call
(`touch probe.txt`) and then answers "Done.". `tools.approvalMode` was
`always-ask` (omp's default is `yolo`, which asks nothing).

Changes made for the fixture: paths rewritten to `/tmp/omp-probe` and
`/tmp/omp-home`; the `committed-head` record's `systemPrompt` and `wire`
(omp's own prompt and request body) replaced. Every record type, id, field
and time is as written, including the padded `title` slot that omp keeps as
the first line.

- `sessions/--tmp-omp-probe-proj--/…jsonl`: the whole session. Turn 1: a
  shell prompt answered "No" (`tool_approval_resolved` with
  `approved: false`). Turn 2: no tool. Turn 3: a prompt answered "Yes"
  after 11 s, then the tool result and "Done.".
- `prompt-open.jsonl`: the same log cut just after turn 3's
  `tool_approval_requested`, as it stood while the prompt was on screen.
