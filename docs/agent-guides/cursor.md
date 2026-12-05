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
x86_64 and arm64). The v0.12.0 Linux builds need OpenSSL 3
(`libssl.so.3`); the arm64 build also needs glibc 2.39 or newer (for
example Ubuntu 24.04). If you installed the macOS app instead, the CLI is
the app's own binary, `c9watch.app/Contents/MacOS/c9watch`; see the
[README](../../README.md) for linking it onto your `PATH`.

## 2. Give this guide to Cursor

You choose whether and where to add it; c9watch never edits Cursor files.

On 2026-12-04, Cursor's documentation was not available as such: Cursor
was renamed Grok Build (announced on
[grok.com, 30 Nov 2026](https://grok.com/news/cursor-is-now-grok-build)),
and the Cursor rules page
([cursor.com/docs/context/rules](https://cursor.com/docs/context/rules))
redirected to the Grok Build documentation of its Agents Window and its
terminal interface (the `grok` TUI). No documentation of the Cursor Agent
CLI (`agent`, `cursor-agent`) was found. What that page documents:

- Project rules in `.cursor/rules/`. Project rules must use the `.mdc`
  extension; their front matter has `description`, `globs` and
  `alwaysApply`. A rule with a `description` and `alwaysApply: false` is
  pulled in when the agent judges it relevant. To use this, save section 3
  as `.cursor/rules/c9watch.mdc` starting with:

  ```
  ---
  description: Use the c9watch CLI to see, wait for and search other coding-agent sessions on this machine
  alwaysApply: false
  ---
  ```

- `AGENTS.md` in the project root, plain Markdown with no front matter.
  To use this, add section 3 to it.

Whether the Cursor Agent CLI reads `.cursor/rules` or `AGENTS.md` is not
confirmed.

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
for example `cursor:6f1c…`. Pass the `sessionKey` to `view`, `wait` and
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
- `--provider` needs c9watch v0.13.0 or newer. v0.12.0, the latest release
  when this guide was written, rejects it (`unexpected argument
  '--provider'`, exit 2). Check with `c9watch --version`; on v0.12.0 leave
  the flag out and keep the entries whose `provider` field is `cursor`.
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
- Cursor subagents are listed as their own sessions. A parent chat with a
  `Working` subagent can stay listed for up to 24 hours.
- Cursor sessions cannot be stopped, opened or renamed through c9watch.

**Finding your own session.** c9watch cannot identify the calling Cursor
session (`self` works only for Claude Code).
`c9watch list --provider cursor --project "$PWD" --compact` lists the Cursor
sessions whose project path contains the current folder. On v0.12.0 run
`c9watch list --project "$PWD" --compact` and keep the entries whose
`provider` is `cursor`. Run it from the
folder where the session was started: from a subfolder it finds nothing,
and a parent folder also matches sessions in other subfolders. Another
session in the same folder looks the same, so do not treat one match as
proof, and do not `wait` on a session that may be your own.
Cursor sessions may show a project path that does not match the real
folder: without Cursor's own state, c9watch guesses the path from an
encoded folder name.
