# c9watch for Pi

How an agent running in Pi uses the `c9watch` CLI to see the other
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

## 2. Give this guide to Pi

You choose whether and where to add it; c9watch never edits Pi files. Pi
reads `AGENTS.md` (or `CLAUDE.md`) context files from its agent directory,
the working directory and its parent directories
([Pi docs: configuration](https://docs.pi.dev/latest/configuration.md)):

- For every project: add section 3 to `~/.pi/agent/AGENTS.md` (the agent
  directory is `~/.pi/agent` unless you set `PI_CODING_AGENT_DIR`).
- For one project: add section 3 to `AGENTS.md` at the project root.

Or install it as a Pi skill
([Pi docs: skills](https://docs.pi.dev/latest/skills)): save section 3 as
`~/.pi/agent/skills/c9watch/SKILL.md` with front matter that has a `name`
(`c9watch`) and a `description` (what the skill does and when to use it);
Pi does not load a skill without a description. Load it with
`/skill:c9watch`.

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
for example `pi:019a…`. Pass the `sessionKey` to `view`, `wait` and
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
c9watch list --provider pi --compact              # only Pi sessions
c9watch view pi:<id> --last 5                     # last 5 messages of one session
c9watch wait pi:<id> --until needs-input --timeout 600
c9watch wait pi:<id> --until done --timeout 600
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

**Pi sessions in c9watch.**

| Works | Does not work |
|---|---|
| `list`, `status`, `watch`, `wait`, `view`, `history`, `search`, `cost` | `self`, `tasks`, `stop` |

- Pi sessions never show `NeedsAttention`: Pi has no approval step, so a
  Pi session is `Working`, `WaitingForInput` or `Connecting`.
  `wait --until needs-input` is met when the session waits for its next
  prompt.
- Pi has no built-in subagents; every Pi session is a root session.
- Pi sessions cannot be stopped, opened or renamed through c9watch.

**Finding your own session.** c9watch cannot identify the calling Pi
session (`self` works only for Claude Code). `c9watch list --provider pi
--project "$PWD" --compact` narrows the list to Pi sessions whose project
path contains the current folder, but another Pi session in the same
folder looks the same; do not treat one match as proof.
