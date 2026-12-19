# Grok Build 1.0.45 real logs

Recorded 2026-12-18 from the open-source Grok Build CLI (github.com/xai-org/grok-build,
commit 2bdd1d6, `cargo build --release -p xai-grok-pager-bin`, version 1.0.45) in a Linux
container. The model was a local stub OpenAI-compatible server (`[model.mock]` in
`~/.grok/config.toml`), so every prompt and answer is made up; nothing private is in the logs.

One TUI session (`ask` mode, then `auto-review` and back):

1. `touch probe.txt` ran without a prompt: `permission_requested` and `permission_resolved`
   (`wait_ms` 2) one millisecond apart.
2. A `rm -f … && curl …` command opened a prompt; answered "Yes, proceed" 25 s later.
3. The same in `auto-review` mode: the classifier (the stub) gave no verdict, so a prompt opened.
4. Again in `ask` mode.

- `prompt-open/` — `events.jsonl` and `summary.json` copied while the prompt of step 4 was open.
- `answered/` — the same files after answering it (turn ended).
- `active_sessions.json` — the registry while the TUI ran. After `kill -9` the entry stayed;
  after `/exit` it was removed.

Paths were rewritten (`/tmp/grok-probe`, `/home/u/.grok`) and the install ids in
`summary.json` zeroed.
