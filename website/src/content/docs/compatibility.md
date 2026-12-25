---
title: Compatibility — supported agents and terminals
description: Which coding agents c9watch supports in v0.13, what each one can do, and which terminals, IDEs and platforms work.
head:
  - tag: script
    attrs:
      type: application/ld+json
    content: '{"@context":"https://schema.org","@type":"BreadcrumbList","itemListElement":[{"@type":"ListItem","position":1,"name":"Home","item":"https://c9watch.mclee.dev"},{"@type":"ListItem","position":2,"name":"Compatibility","item":"https://c9watch.mclee.dev/compatibility/"}]}'
---

:::note[TL;DR]
c9watch v0.13 reads these agents: **Claude Code** and **Codex** (app and CLI) with every feature, **Cursor Agent**, **Pi** and **OpenCode** read-only, and **GitHub Copilot CLI**, **Grok Build CLI**, **oh-my-pi** and **Antigravity CLI** as read-only previews. None needs setup.
:::

*Applies to v0.13.0. Last checked on 2026-12-24.*

New since v0.12.0: the four previews, OpenCode without a server, and running Claude Agent SDK programs in the session list.

## Agents

| Agent | Status | What you get |
|---|---|---|
| Claude Code | Supported | Live status, needs-attention alerts, history, search, cost, review cards, memory files, tasks, subagents, agent-team teammates, JSON CLI. The only agent whose sessions you can stop or rename from c9watch. A running Claude Agent SDK program (Python or TypeScript) is listed when it writes a project transcript. An optional hook bridge reports permission prompts directly. |
| Codex (app and CLI) | Supported | Live status with a `CODEX` badge, subagents grouped under the parent, history, search, cost estimates, review cards, memory files. Shows working, idle and needs-you. A question or permission request shows at once; so does an approval in a plain `codex` terminal session. In other sessions (`codex exec`, the IDE extension, the desktop app) an approval for a command outside the sandbox shows after 35 s, a guess, because Codex does not record approval prompts. You cannot open, stop or rename a Codex session from c9watch. |
| Cursor Agent | Supported (monitor-only) | Root sessions and subagents in Monitor, History, search and the provider filter. No needs-you state and no cost data. You cannot open, stop or rename a Cursor session from c9watch. |
| Pi | Supported (read-only) | Monitor, History, conversation, search, Cost and CLI. Pi has no approval step, so there is no needs-you state. You cannot open, stop or rename a Pi session from c9watch. |
| OpenCode | Supported (read-only) | No setup: c9watch reads OpenCode 2's database (`~/.local/share/opencode/opencode.db`) read-only while OpenCode runs. Session cards with working, idle and needs-you status, parent and child grouping, and the conversation. Needs-you comes from OpenCode's local background service. No history, search or cost, and you cannot open, stop or rename a session. An OpenCode 1 server you connect in Settings → Integration (or with `C9WATCH_OPENCODE_URL`) is still read instead; see [the server guide](https://github.com/minchenlee/c9watch/blob/main/docs/opencode-preview.md). |
| GitHub Copilot CLI | Preview | Session cards with a `COPILOT` badge, read from `~/.copilot/session-state`: working, idle and needs-you (a question or a permission prompt), and the conversation. Before Copilot CLI 1.0.128, a permission prompt shows after 35 seconds. Checked against logs of a real Copilot CLI 1.0.128 with a stand-in model; no version is marked verified yet. No history, search or cost, subagents are not shown, and you cannot open, stop or rename a session. |
| Grok Build CLI | Preview | Session cards with a `GROK BUILD CLI` badge, for Grok Build 1.x (`~/.grok/sessions`) and 2.x (`~/.grok/agent-host`): working and idle, and for 1.x needs-you when a permission check stays open for 35 seconds (a guess: Grok Build writes the check before it decides whether to ask). c9watch has not yet been checked against a real Grok Build record, so no version is verified; a record it cannot read, or a 2.x turn with nothing written for 10 minutes, shows the status as unknown. 2.x keeps no record of a wait for approval, so it has no needs-you state. No conversation, history, search or cost, subagents are not shown, and you cannot open, stop or rename a session. |
| oh-my-pi | Preview | A fork of Pi (`omp`). Monitor with needs-you (a tool approval or a question), History, conversation, search, Cost and CLI. You cannot open, stop or rename a session from c9watch. |
| Antigravity CLI | Preview | Google's `agy`. Session cards with working, idle and needs-you (an approval or a question) while an `agy` has the conversation open. No conversation, history, search or cost, subagents are not shown, and you cannot open, stop or rename a session. |

Qwen Code can be listed through its hooks (preview), and any other program can report its own status with `c9watch report`. See [the report guide](https://github.com/minchenlee/c9watch/blob/main/docs/report.md). Without that, c9watch does not see an agent that is not on this list.

## Verified versions

c9watch reads each agent's own record files, and an agent update can change them. The table lists the last version of each agent that c9watch was checked against. A newer version in the same range is treated as verified. Run `c9watch doctor`, or open Settings › About & updates in the app, to compare it with the version you have installed.

<!-- harness-registry:start -->
| Agent | Status | Last verified version | Versions treated as verified | Records read from |
|---|---|---|---|---|
| Claude Code | Supported | 2.1.329 | 2.1.x | `~/.claude/projects` |
| Codex | Supported | 0.171.0 | 0.171.x | `~/.codex/sessions` |
| Cursor | Supported | Not verified yet | None | `~/.cursor/projects` |
| Pi | Supported | 1.3.0 | 1.3.x | `~/.pi/agent/sessions` |
| OpenCode | Supported | 2.0.15 | 2.0.x | `~/.local/share/opencode/opencode.db` (or under `$XDG_DATA_HOME`), read-only; or the OpenCode server you set |
| Copilot | Preview | Not verified yet | None | `~/.copilot/session-state` |
| Grok Build CLI | Preview | Not verified yet | None | `~/.grok/sessions`, `~/.grok/agent-host/sessions` |
| oh-my-pi | Preview | Not verified yet | None | `~/.omp/agent/sessions` |
| Antigravity | Preview | Not verified yet | None | `~/.gemini/antigravity-cli/conversations`, read-only |
<!-- harness-registry:end -->

An agent marked "Not verified yet" has no verified version, so c9watch reports it as not verified. For OpenCode, `c9watch doctor` reads the installed version from `opencode --version`, or from the newest session in its database.

When c9watch cannot understand an agent's records, it says so instead of guessing: the session's status shows as unknown, and it sends no notification for that session. When it cannot read an agent's records at all, that agent is listed as unreadable, not as a status.

## CLI

The `c9watch` CLI reads the same agents: <!-- harness:agents -->Claude Code, Codex, Cursor Agent, Pi, OpenCode, GitHub Copilot CLI (preview), Grok Build CLI (preview), oh-my-pi (preview) and Antigravity CLI (agy) (preview)<!-- /harness:agents -->. Each session has a `provider` key: <!-- harness:keys -->`claudeCode`, `codex`, `cursor`, `pi`, `opencode`, `copilot`, `grokBuild`, `omp`, `antigravity`<!-- /harness:keys -->. `list`, `status`, `watch` and `wait` take `--provider <name>` to read only the agents you name.

<!-- harness:coverage:start -->
| Command | Claude Code | Codex | Cursor Agent | Pi | OpenCode | GitHub Copilot CLI (preview) | Grok Build CLI (preview) | oh-my-pi (preview) | Antigravity CLI (agy) (preview) |
|---|---|---|---|---|---|---|---|---|---|
| `list`, `status`, `watch`, `wait` | yes | yes | yes | yes | yes | yes | yes | yes | yes |
| `tree`, `wait --children` | yes (subagents, teammates) | yes (threads) | yes (subagent chats) | yes (no links) | yes (child sessions) | yes (no links) | yes (no links) | yes (no links) | yes (no links) |
| `view` | yes | yes | yes | yes | yes | yes | no | yes | no |
| `history`, `search` | yes | yes | yes | yes | no | no | no | yes | no |
| `cost` | yes | yes | no | yes | no | no | no | yes | no |
| `activity` | yes | yes | no | no | no | no | no | no | no |
| `tasks`, `stop`, `self` | yes | no | no | no | no | no | no | no | no |
| `view --subagent` | yes | no | no | no | no | no | no | no | no |
| `open` | yes | no | no | no | no | no | no | no | no |
| `rename` | yes | no | no | no | no | no | no | no | no |
<!-- harness:coverage:end -->

See [the CLI reference](https://github.com/minchenlee/c9watch/blob/main/docs/cli.md).

## Platforms

- Desktop app: macOS (Apple silicon and Intel).
- CLI: macOS (Apple silicon and Intel) and Linux (x86_64 and arm64).
- Windows: no release.

## Terminals and IDEs

c9watch finds sessions from the files and processes each agent leaves on your machine (see [How It Works](/how-it-works/)). You do not need a plugin.

For a Claude Code session, **Open** goes to the exact tab or pane in Terminal.app, iTerm2, Ghostty 1.4+, WezTerm, tmux and Herdr, and to the project window in VS Code, Cursor, Zed and JetBrains IDEs. kitty needs its remote control turned on. Warp and other terminals only come to the front. See [Where Open takes you](/features/#where-open-takes-you) for each case.

## Known limits

- Codex: outside the plain `codex` terminal sessions, an approval prompt is detected by a heuristic and can be missed or shown late. See [the accuracy matrix](https://github.com/minchenlee/c9watch/blob/main/docs/accuracy-matrix.md).
- Cursor Agent: no needs-you state yet.
- Grok Build CLI: 1.x sessions started without the full-screen interface (`grok -p`) are not listed, and a 1.x needs-you state is a guess from a permission check that stays open. 2.x sessions under the strict or a custom sandbox profile are kept elsewhere and are not listed.
- OpenCode: a session started with `--standalone` or `--server` that waits for a permission shows as working, because OpenCode writes pending requests nowhere c9watch can read. A finished session stays listed for 30 minutes after its last write while OpenCode runs. If an OpenCode server crashes while its terminal window stays open, a turn it was running can still show as working. A turn with nothing written for 10 minutes is shown as uncertain. c9watch opens the database only while OpenCode runs and never creates a file next to it. A database that is locked or has a layout c9watch does not know is reported as unreadable, by `c9watch doctor` and in the `unreadableSources` of `c9watch list`. Connected to an OpenCode 2 server, c9watch reports that server as unreadable; disconnect it to read the database instead.
- Claude Code: a session in an app that another Claude Code session opened (for example with `open -a Terminal`) turns off its own registry entry and transcript. c9watch cannot show it; the Monitor tab counts these sessions and says how to fix it: quit that app and open it again from the Dock. See [the accuracy matrix](https://github.com/minchenlee/c9watch/blob/main/docs/accuracy-matrix.md#sessions-claude-code-hides).
- Pi: a session started in one project and resumed into another can show as ended until that Pi exits. An idle Pi in another folder can keep a killed card alive.
- Subscription usage meters cover Claude Code, Codex and Cursor. Claude Code needs an optional status-line bridge.
- The Claude Code hook bridge (`c9watch hooks --install`) is opt-in and not available on Windows. See [the hooks guide](https://github.com/minchenlee/c9watch/blob/main/docs/claude-hooks.md).
