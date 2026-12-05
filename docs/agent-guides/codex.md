# c9watch for Codex

How an agent running in Codex uses the `c9watch` CLI to see the other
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
x86_64 and arm64). The v0.12.0 Linux builds need OpenSSL 3
(`libssl.so.3`); the arm64 build also needs glibc 2.39 or newer (for
example Ubuntu 24.04). If you installed the macOS app instead, the CLI is
the app's own binary, `c9watch.app/Contents/MacOS/c9watch`; see the
[README](../../README.md) for linking it onto your `PATH`.

## 2. Give this guide to Codex

You choose whether and where to add it; c9watch never edits Codex files.
Codex reads `AGENTS.md` files as instructions
([Codex docs: AGENTS.md](https://learn.chatgpt.com/docs/agent-configuration/agents-md)):

- For every project: add section 3 to `~/.codex/AGENTS.md` (or
  `$CODEX_HOME/AGENTS.md` if you set `CODEX_HOME`).
- For one project: add section 3 to `AGENTS.md` at the project root.

In each of these places Codex reads `AGENTS.override.md` instead of
`AGENTS.md` when both exist, so if you have an override file, add the
section there. Codex reads these files when a run or TUI session starts,
so start a new session after editing. Codex stops adding instruction
files once their combined size reaches `project_doc_max_bytes` (32 KiB by
default).

## 3. Instructions for the agent

Copy from here to the end of the file.

### c9watch

`c9watch` is a CLI that shows the coding-agent sessions running on this
machine: Claude Code, Codex, Cursor Agent, Pi, and (preview) OpenCode,
GitHub Copilot CLI and Grok Build.
Commands print JSON on stdout (`watch` prints one JSON object per line;
`--version` and `--help` print text); errors are `{"error": "..."}` on
stderr with a non-zero exit code. Use it to see what sibling sessions are
doing, to wait for one of them, and to find past work. It does not start
sessions or send input to them.

**Session key.** Each session has a `provider` (`claudeCode`, `codex`,
`cursor`, `pi`, `opencode`, `copilot`, `grokBuild`) and a `sessionKey` of
the form `provider:id`,
for example `codex:019a…`. Pass the `sessionKey` to `view`, `wait` and
`cost --session`. `view` and `wait` also take a unique id prefix;
`cost --session` takes a prefix of 8 or more characters
(`cost --session-prefix` for shorter ones).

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
c9watch list --compact                            # live sessions, without conversation text
c9watch list --provider codex --compact           # only Codex sessions
c9watch view codex:<id> --last 5                  # last 5 messages of one session
c9watch wait codex:<id> --until needs-input --timeout 600
c9watch wait codex:<id> --until done --timeout 600
c9watch watch --compact --changes-only -i 2       # NDJSON stream; runs until stopped
c9watch history -n 10                             # past sessions, newest first
c9watch search "database migration" -n 5          # every word must match
c9watch cost --daily --since 2026-01-01           # spend per day
```

- `list` shows only live sessions. `history` and `search` show past ones.
- `--provider` needs c9watch v0.13.0 or newer. v0.12.0, the latest release
  when this guide was written, rejects it (`unexpected argument
  '--provider'`, exit 2). Check with `c9watch --version`; on v0.12.0 leave
  the flag out and keep the entries whose `provider` field is `codex`.
- `wait` blocks until one live session meets the condition, prints that
  event and exits: `0` met, `4` no single live session matches (`2` on v0.12.0), `3` the
  session stopped before `needs-input`, `124` timeout.
  `--until needs-input` is met when the session is `NeedsAttention` or
  `WaitingForInput` (its turn ended). `--until done` is met when the
  session leaves `Working` for any status, including a permission prompt,
  or stops; it is met at the first check if the session is not `Working`.
  The first check can take several seconds on a machine with many
  sessions, and a shorter `--timeout` exits `124` before it runs. Prefer
  `wait` over polling `list` in a loop.
- `watch` never exits by itself; run it in the background or with a
  timeout.
- Prefer `--compact` and `view --last N`; full output carries conversation
  text and costs tokens.

**Codex sessions in c9watch.**

| Works | Does not work |
|---|---|
| `list`, `status`, `watch`, `wait`, `view`, `history`, `search`, `cost` | `self`, `tasks`, `stop` |

- `NeedsAttention` for Codex is partly a guess. A `request_user_input`
  question is exact. Approval of an escalated command shows only after
  about 35 seconds without a new record, and can briefly show after the
  user already approved. Other approval prompts (for example `apply_patch`
  outside the writable roots) stay `Working`.
- Codex subagents are listed as their own sessions.
- Codex sessions cannot be stopped, opened or renamed through c9watch.

**Finding your own session.** c9watch cannot identify the calling Codex
session (`self` works only for Claude Code).
`c9watch list --provider codex --project "$PWD" --compact` lists the Codex
sessions whose project path contains the current folder. On v0.12.0 run
`c9watch list --project "$PWD" --compact` and keep the entries whose
`provider` is `codex`. Run it from the
folder where the session was started: from a subfolder it finds nothing,
and a parent folder also matches sessions in other subfolders. Another
session in the same folder looks the same, so do not treat one match as
proof, and do not `wait` on a session that may be your own.
