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
c9watch v0.13 reads these agents: **Claude Code**, **Codex** (app and CLI), **Cursor Agent** (monitor-only), **Pi** (read-only), **OpenCode** (a preview that needs a manual server connection), **GitHub Copilot CLI** and **Grok Build CLI** (read-only previews, not yet checked against real records).
:::

*Applies to v0.13.0. Last checked on 2026-12-04.*

v0.13.0 is the next release. Four items on this page are not in v0.12.0: the CLI's `--provider` flag, running Claude Agent SDK programs in the session list, the GitHub Copilot CLI preview and the Grok Build CLI preview.

## Agents

| Agent | Status | What you get |
|---|---|---|
| Claude Code | Supported | Live status, needs-attention alerts, history, search, cost, memory files, tasks, subagents, agent-team teammates, JSON CLI. The only agent whose sessions you can stop or rename from c9watch. A running Claude Agent SDK program (Python or TypeScript) is listed when it writes a project transcript. An optional hook bridge reports permission prompts directly. |
| Codex (app and CLI) | Supported | Live status with a `CODEX` badge, subagents grouped under the parent, history, search, cost estimates. Shows working, idle and needs-you. A question or permission request shows at once; an approval for a command outside the sandbox shows after 35 s (a heuristic, because Codex does not record approval prompts). You cannot open, stop or rename a Codex session from c9watch. |
| Cursor Agent | Supported (monitor-only) | Root sessions and subagents in Monitor, History, search and the provider filter. No needs-you state and no cost data. You cannot open, stop or rename a Cursor session from c9watch. |
| Pi | Supported (read-only) | Monitor, History, conversation, search, Cost and CLI. Pi has no approval step, so there is no needs-you state. You cannot open, stop or rename a Pi session from c9watch. |
| OpenCode | Preview | Connect to one OpenCode server that you start with `opencode --port 4096`, in Settings → Integration (for the CLI, set `C9WATCH_OPENCODE_URL`). c9watch does not discover servers. You get session cards with the server's status, parent and child grouping, and the conversation. No needs-you state, history, search or cost, and you cannot open, stop or rename a session. See [the preview guide](https://github.com/minchenlee/c9watch/blob/main/docs/opencode-preview.md). |
| GitHub Copilot CLI | Preview | Session cards with a `COPILOT` badge, read from `~/.copilot/session-state`: working, idle and needs-you (a permission prompt or a question), and the conversation. c9watch has not yet been checked against a real Copilot CLI record, so no version is verified; a record it cannot read shows the status as unknown. No history, search or cost, subagents are not shown, and you cannot open, stop or rename a session. A Copilot CLI that was killed stays listed for up to 4 hours. |
| Grok Build CLI | Preview | Session cards with a `GROK BUILD` badge, for Grok Build 1.x (`~/.grok/sessions`) and 2.x (`~/.grok/agent-host`): working and idle, and for 1.x needs-you when a permission check stays open for 3 seconds (a heuristic). c9watch has not yet been checked against a real Grok Build record, so no version is verified; a record it cannot read shows the status as unknown. 2.x keeps no record of a wait for approval, so it has no needs-you state. No conversation, history, search or cost, subagents are not shown, and you cannot open, stop or rename a session. |

If your agent is not on this list, c9watch does not see it.

## Verified versions

c9watch reads each agent's own record files, and an agent update can change them. The table lists the last version of each agent that c9watch was checked against. A newer version in the same range is treated as verified. Run `c9watch doctor`, or open Settings › About & updates in the app, to compare it with the version you have installed.

<!-- harness-registry:start -->
| Agent | Status | Last verified version | Versions treated as verified | Records read from |
|---|---|---|---|---|
| Claude Code | Supported | 2.1.329 | 2.1.x | `~/.claude/projects` |
| Codex | Supported | 0.171.0 | 0.171.x | `~/.codex/sessions` |
| Cursor | Supported | Not verified yet | None | `~/.cursor/projects` |
| Pi | Supported | 1.3.0 | 1.3.x | `~/.pi/agent/sessions` |
| OpenCode | Preview | Not verified yet | None | The OpenCode server you connect |
| Copilot | Preview | Not verified yet | None | `~/.copilot/session-state` |
| Grok Build | Preview | Not verified yet | None | `~/.grok/sessions`, `~/.grok/agent-host/sessions` |
<!-- harness-registry:end -->

An agent marked "Not verified yet" has no verified version, so c9watch reports it as not verified. OpenCode stays unverified until c9watch reads OpenCode 2 (see Known limits); `c9watch doctor` and `c9watch list` report an OpenCode 2 database as unreadable when no server is connected.

When c9watch cannot understand an agent's records, it says so instead of guessing: the session's status shows as unknown, and it sends no notification for that session. When it cannot read an agent's records at all, that agent is listed as unreadable, not as a status.

## CLI

The `c9watch` CLI reads the same agents: <!-- harness:agents -->Claude Code, Codex, Cursor Agent, Pi, OpenCode (preview), GitHub Copilot CLI (preview) and Grok Build CLI (preview)<!-- /harness:agents -->. Each session has a `provider` key: <!-- harness:keys -->`claudeCode`, `codex`, `cursor`, `pi`, `opencode`, `copilot`, `grokBuild`<!-- /harness:keys -->. `list`, `status`, `watch` and `wait` take `--provider <name>` to read only the agents you name.

<!-- harness:coverage:start -->
| Command | Claude Code | Codex | Cursor Agent | Pi | OpenCode (preview) | GitHub Copilot CLI (preview) | Grok Build CLI (preview) |
|---|---|---|---|---|---|---|---|
| `list`, `status`, `watch`, `wait`, `tree`, `wait --children` | yes | yes | yes | yes | yes | yes | yes |
| `view` | yes | yes | yes | yes | yes | yes | no |
| `history`, `search` | yes | yes | yes | yes | no | no | no |
| `cost` | yes | yes | no | yes | no | no | no |
| `activity` | yes | yes | no | no | no | no | no |
| `tasks`, `stop`, `self` | yes | no | no | no | no | no | no |
<!-- harness:coverage:end -->

OpenCode's "yes" needs `C9WATCH_OPENCODE_URL`.

See [the CLI reference](https://github.com/minchenlee/c9watch/blob/main/docs/cli.md).

## Platforms

- Desktop app: macOS (Apple silicon and Intel).
- CLI: macOS (Apple silicon and Intel) and Linux (x86_64 and arm64).
- Windows: no release.

## Terminals and IDEs

c9watch finds sessions from the files and processes each agent leaves on your machine (see [How It Works](/how-it-works/)). You do not need a plugin. See [Features](/features/) for the terminals and IDEs it can focus.

## Known limits

- Codex: an approval prompt is detected by a heuristic and can be missed or shown late. See [the accuracy matrix](https://github.com/minchenlee/c9watch/blob/main/docs/accuracy-matrix.md).
- Cursor Agent: no needs-you state yet.
- Grok Build CLI: 1.x sessions started without the full-screen interface (`grok -p`) are not listed, and a 1.x needs-you state is a guess from a permission check that stays open. 2.x sessions under the strict or a custom sandbox profile are kept elsewhere and are not listed.
- OpenCode: a session that waits for a permission can still show as working. Sessions shown are the server's recent sessions, not proof that an OpenCode window is still open. OpenCode 2 is not read yet. Connected to an OpenCode 2 server (checked with 2.0.15), c9watch shows no OpenCode sessions and names no error, and `c9watch doctor` shows OpenCode as not verified. With no server connected, an OpenCode 2 database (`~/.local/share/opencode/opencode.db`) is reported as unreadable, by `c9watch doctor` and in the `unreadableSources` of `c9watch list`.
- Claude Code: a session in an app that another Claude Code session opened (for example with `open -a Terminal`) turns off its own registry entry and transcript. c9watch cannot show it; the Monitor tab counts these sessions and says how to fix it: quit that app and open it again from the Dock. See [the accuracy matrix](https://github.com/minchenlee/c9watch/blob/main/docs/accuracy-matrix.md#sessions-claude-code-hides).
- Pi: a session started in one project and resumed into another can show as ended until that Pi exits. An idle Pi in another folder can keep a killed card alive.
- Subscription usage meters cover Claude Code, Codex and Cursor. Claude Code needs an optional status-line bridge.
- The Claude Code hook bridge (`c9watch hooks --install`) is opt-in and not available on Windows. See [the hooks guide](https://github.com/minchenlee/c9watch/blob/main/docs/claude-hooks.md).
