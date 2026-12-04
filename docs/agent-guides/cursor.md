# c9watch for Cursor

How an agent running in Cursor uses the `c9watch` CLI to see the other
coding-agent sessions on the same machine. The guides for
[Claude Code](claude-code.md), [Codex](codex.md), [Cursor](cursor.md) and
[Pi](pi.md) share one structure; only the parts about the harness differ.
Full reference: [`docs/cli.md`](../cli.md).

## 1. Install the CLI

```bash
curl -fsSL https://raw.githubusercontent.com/minchenlee/c9watch/main/install-cli.sh | bash
command -v c9watch && c9watch --version
```

The script installs the latest release to `~/.local/bin` (macOS, Linux
x86_64 and arm64). The v0.12.0 Linux builds need glibc 2.39 or newer (for
example Ubuntu 24.04). If you installed the macOS app instead, the CLI is the
app's own binary, `c9watch.app/Contents/MacOS/c9watch`; see the
[README](../../README.md) for linking it onto your `PATH`.

## 2. Give this guide to Cursor

You choose whether and where to add it; c9watch never edits Cursor files.
Cursor's rules page ([cursor.com/docs/context/rules](https://cursor.com/docs/context/rules),
which on 2026-12-04 redirected to the Grok Build documentation) describes
two places:

- A project rule: save section 3 as `.cursor/rules/c9watch.mdc`. Project
  rules must use the `.mdc` extension and start with front matter. With a
  `description` and `alwaysApply: false`, the agent pulls the rule in when
  it judges it relevant:

  ```
  ---
  description: Use the c9watch CLI to see, wait for and search other coding-agent sessions on this machine
  alwaysApply: false
  ---
  ```

- `AGENTS.md` at the project root, as plain Markdown with no front matter.

The same page says its terminal interface reads `*.md` files (not `.mdc`)
from `.cursor/rules/`, and `AGENTS.md`. Whether your version of the Cursor
Agent CLI reads these files was not confirmed when this guide was written;
`AGENTS.md` is the place both are documented to read.

## 3. Instructions for the agent

Copy from here to the end of the file.

### c9watch

`c9watch` is a CLI that shows the coding-agent sessions running on this
machine: Claude Code, Codex, Cursor Agent, Pi and OpenCode (preview).
Every command prints JSON on stdout; errors are `{"error": "..."}` on
stderr with a non-zero exit code. Use it to see what sibling sessions are
doing, to wait for one of them, and to find past work. It does not start
sessions or send input to them.

**Session key.** Each session has a `provider` (`claudeCode`, `codex`,
`cursor`, `pi`, `opencode`) and a `sessionKey` of the form `provider:id`,
for example `cursor:6f1c…`. Pass the `sessionKey` to `view`, `wait` and
`cost --session`; a unique id prefix also works.

**Status.** There are exactly four values:

| Status | Meaning |
|---|---|
| `Working` | The agent runs tools or thinks. |
| `NeedsAttention` | The agent waits for the user: a permission prompt or a question. |
| `WaitingForInput` | The agent finished its turn and waits for the next prompt. |
| `Connecting` | The session is starting, or has had no activity yet. |

**Commands.**

```bash
c9watch status                                    # counts; needsPermission lists NeedsAttention sessions
c9watch list --compact                            # live sessions, identity and status only
c9watch list --provider cursor --compact          # only Cursor sessions
c9watch view cursor:<id> --last 5                 # last 5 messages of one session
c9watch wait cursor:<id> --until needs-input --timeout 600
c9watch wait cursor:<id> --until done --timeout 600
c9watch watch --compact --changes-only -i 2       # NDJSON stream; runs until stopped
c9watch history -n 10                             # past sessions, newest first
c9watch search "database migration" -n 5          # every word must match
c9watch cost --daily --since 2026-01-01           # spend per day
```

- `list` shows only live sessions. `history` and `search` show past ones.
- `wait` blocks until one live session meets the condition, prints that
  event and exits: `0` met, `2` no single live session matches, `3` the
  session stopped before `needs-input`, `124` timeout. `--until done` is met
  at once if the session is not `Working`. Prefer `wait` over polling
  `list` in a loop.
- `watch` never exits by itself; run it in the background or with a
  timeout.
- Prefer `--compact` and `view --last N`; full output carries conversation
  text and costs tokens.

**Cursor sessions in c9watch.**

| Works | Does not work |
|---|---|
| `list`, `status`, `watch`, `wait`, `view`, `history`, `search` | `cost`, `self`, `tasks`, `stop` |

- Cursor sessions never show `NeedsAttention`: c9watch knows no approval
  signal in the Cursor transcript, so a session waiting for approval can
  look `Working`.
- `cost` has no Cursor data; its totals leave Cursor sessions out.
- A Cursor session without an Agent CLI chat store (for example an editor
  chat) has no process to check. It stays in `list` while its transcript
  was written in the last 30 minutes (4 hours while `Working`), even after
  the chat ended.
- Cursor subagents are listed as their own sessions.
- Cursor sessions cannot be stopped, opened or renamed through c9watch.

**Finding your own session.** c9watch cannot identify the calling Cursor
session (`self` works only for Claude Code). `c9watch list --provider cursor
--project "$PWD" --compact` narrows the list to Cursor sessions whose
project path contains the current folder, but another Cursor session in the
same folder looks the same; do not treat one match as proof.
