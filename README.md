<p align="center">
  <img src="src-tauri/icons/icon.png" width="120" alt="c9watch icon" />
</p>

<h1 align="center">c9watch</h1>

<p align="center">Monitor all your AI coding agent sessions in one place — Claude Code, Codex, Cursor Agent, OpenCode, Pi, GitHub Copilot CLI and Grok Build. A macOS dashboard and menu bar app for you, a JSON CLI for your agents.</p>

<p align="center"><a href="https://c9watch.mclee.dev">Website</a> · <a href="#install">Install</a> · <a href="https://c9watch.mclee.dev/compatibility/">Compatibility</a> · <a href="CHANGELOG.md">Changelog</a></p>

<p align="center"><b>Built with AI (Claude Code and Codex). A human sets direction, tests, and reviews.</b> <a href="#how-this-was-built">How this was built</a></p>

**c9watch** (short for **c**laude cod**e** watch, like k8s for Kubernetes) is a free, open-source Mac app for monitoring multiple Claude Code sessions at once, along with Codex, Cursor Agent, OpenCode, Pi, GitHub Copilot CLI and Grok Build CLI. It gives you a real-time view of every session running on your machine: a **desktop dashboard** and a **menu bar popover** for you, and a **JSON CLI** for your agents (macOS and Linux) — all watching the same sessions at the same time.

You see which agent needs permission, which one is working, and which one is idle. When an agent says it is done, the review card shows what it changed and how its last test run ended. Your agents can do the same — query session status, search past work, and check each other — all through the same tool.

Claude Code and Codex get everything. Cursor Agent, Pi and OpenCode are read-only. GitHub Copilot CLI, Grok Build CLI, oh-my-pi and Antigravity CLI are read-only previews. See [Compatibility](https://c9watch.mclee.dev/compatibility/) for what each one supports.

From the same author: [rmdv](https://rmdv.mclee.dev)

## Demo

![c9watch demo: an agent asks for permission, its review card, a search through past sessions, and the cost of one day](docs/screenshots/demo.gif)

## Works with everything. Tied to nothing.

Unlike other Claude Code management tools that require you to launch sessions from within their app, **c9watch doesn't care where you start your sessions**. It discovers them automatically by scanning running processes at the OS level.

Start Claude Code or Codex from any terminal or IDE you already use -- VS Code, Zed, iTerm2, Antigravity, you name it -- and c9watch picks them all up. No plugins to install. No workflows to change. No vendor lock-in.

Just open c9watch and see everything.

## Lightweight and fast.

Built with **Tauri**, **Rust**, and **Svelte** -- not Electron. The app binary is small, memory usage is minimal, and the UI stays snappy. Rust handles process scanning and file parsing at native speed. Svelte compiles away the framework overhead. You're already running multiple Claude Code agents eating up resources -- your monitoring tool shouldn't add to the pile.

## Install

### Desktop app (macOS)

With [Homebrew](https://brew.sh):

```bash
brew install --cask minchenlee/tap/c9watch
```

The cask installs the app only. To use the CLI, symlink it: `ln -s /Applications/c9watch.app/Contents/MacOS/c9watch ~/.local/bin/c9watch`.

Or with the install script, which also sets up the CLI:

```bash
curl -fsSL https://raw.githubusercontent.com/minchenlee/c9watch/main/install.sh | bash
```

This installs the app to `/Applications` and symlinks the CLI to `~/.local/bin/c9watch`, so both the GUI and `c9watch list`, `c9watch view`, etc. work out of the box.

Or grab the latest `.dmg` from the [Releases](https://github.com/minchenlee/c9watch/releases) page (you'll need to symlink the CLI manually: `ln -s /Applications/c9watch.app/Contents/MacOS/c9watch ~/.local/bin/c9watch`).

### CLI only (macOS & Linux)

```bash
curl -fsSL https://raw.githubusercontent.com/minchenlee/c9watch/main/install-cli.sh | bash
```

Installs to `~/.local/bin` by default. Use `| bash -s -- --global` to install to `/usr/local/bin` instead.

### Build from source

Prerequisites: [Rust](https://rustup.rs/), [Node.js](https://nodejs.org/) (v18+), and the [Tauri CLI](https://v2.tauri.app/start/prerequisites/).

```bash
git clone https://github.com/minchenlee/c9watch.git
cd c9watch
npm install
npm run tauri build       # Desktop app → src-tauri/target/release/bundle/macos/
```

To build just the CLI (no Node.js or Tauri CLI needed):

```bash
cd src-tauri
cargo build --release --no-default-features --features cli
# Binary → target/release/c9watch
```

## Screenshots

The data in these pictures is made up.

### Monitor -- see what needs your attention first

Sessions that wait for you come first, with the command, file or question they are stopped on.

![Monitor tab: sessions grouped by status, the ones that need you on top](docs/screenshots/monitor-tab.png)

### Review -- check a session before you trust it

A card for each recent Claude Code and Codex session: how the last test run ended, what the agent and its subagents changed, and what deserves a look. The flags are rules over the session's records; no model is asked. The card states facts, such as "The last test run passed after the last code edit". It never says that the work is right.

![Review tab: the agent said the work was done, but the last test run failed](docs/screenshots/review-tab.png)

### Changes -- read the diff of a session

Everything a session changed in git, as a whole or edit by edit. Open a file in your editor or your diff tool.

![Changes view: the diff of one file, with the edit made after the failing test run marked](docs/screenshots/review-changes.png)

### Conversation viewer -- inspect any session

The full conversation with formatted markdown, code blocks and inline images, the request the agent waits on, its todos, and a timeline of what it did.

![Conversation viewer with a pending approval at the bottom](docs/screenshots/conversation-viewer.png)

### History -- browse and search past sessions

Search titles, prompts and projects as you type, and the text of every past conversation.

![History tab: results for "retry" across agents and projects](docs/screenshots/history-tab.png)

### Cost -- track your spending

Spending per day, week or month, by model and by project. Click a bar to see that day.

![Cost tab](docs/screenshots/cost-tab.png)

### Dense view -- every session on one screen

One tile per project, one row per session.

![Monitor in Dense view with 17 sessions in six projects](docs/screenshots/monitor-dense.png)

### Tray popover -- monitor without opening the dashboard

Every active session and its status, from the menu bar.

<img src="docs/screenshots/tray-popover.png" width="360" alt="Tray popover">

### Memory -- browse memory files

The memory files of Claude Code and Codex, by project.

![Memory tab](docs/screenshots/memory-tab.png)

### Token distance -- visualize your usage

Your total tokens as a stack of rice next to real-world landmarks. Share it as a PNG.

![Token distance visualizer](docs/screenshots/token-distance-visualizer.png)

## CLI

The same `c9watch` binary doubles as a CLI for scriptable session management. All output is JSON, designed for piping into `jq` or consumption by other coding agents.

```bash
# List active sessions
c9watch list
c9watch list --project myapp --status Working --compact
# Read only some providers (keys: c9watch list --help); also on status, self, watch, wait
c9watch list --provider codex

# Aggregate status summary
c9watch status

# View a conversation (prefix matching works)
c9watch view abc123 --last 5 --pretty
# Use the provider-scoped key from `c9watch list` when IDs collide
c9watch view codex:<session-id> --last 5

# Browse and search history
c9watch history -n 20
c9watch search "fix the auth bug" --project myapp

# Check a session before you trust it: verdict, flags, files, commands (Claude Code and Codex)
c9watch review claudeCode:<session-id> --pretty
# ...and what it changed in git
c9watch review claudeCode:<session-id> --changes

# Who started whom: subagents, teammates and child threads as one tree
c9watch tree --compact

# Identify the calling agent's own session
c9watch self

# Stop a Claude Code session
c9watch stop claudeCode:<session-id>

# Watch for status changes (NDJSON stream, see docs/cli-events.md)
c9watch watch --interval 2 --compact --changes-only

# Block until a session needs you, finishes, or ends (exit 124 on timeout)
c9watch wait abc123 --until needs-input --timeout 600

# View tasks/todos for a session
c9watch tasks abc123

# What a session did: file edits, commands, subagents, waits, cost (Claude Code and Codex)
c9watch activity codex:<session-id> --compact
# ...only since 30 minutes ago, with totals ("while you were away")
c9watch activity codex:<session-id> --since 30m --compact

# One subagent of a Claude Code session (id from `c9watch tree`)
c9watch view claudeCode:<session-id> --subagent <id>

# Jump to the session's terminal or pane, rename it, check plan limits
c9watch open claudeCode:<session-id>
c9watch rename claudeCode:<session-id> "Fix the login redirect"
c9watch usage

# Cost breakdown, including per-session lookup
c9watch cost --daily
c9watch cost --session abc12345 --pretty
c9watch cost --session codex:<session-id> --pretty
c9watch cost --session-prefix abc

# Is each agent's version one c9watch was checked with, and are its records readable?
c9watch doctor
```

Use `--pretty` on any command for human-readable JSON. The output format is [a versioned contract](docs/cli-contract.md): every object has `"schema": 1`, and `c9watch schema <command>` prints its JSON Schema. While the desktop app runs, `list`, `status` and `tree` get their answer from it in about 10 ms. The `watch` command streams newline-delimited JSON events (`started`, `status_changed`, `stopped`) for real-time monitoring.

c9watch ships with a [Claude Code skill](skills/c9watch-cli/SKILL.md) that teaches Claude how to use the CLI. Install it to let Claude Code monitor sibling sessions, search past work, and coordinate with other agents:

```bash
ln -s /path/to/c9watch/skills/c9watch-cli ~/.claude/skills/c9watch-cli
```

See [SKILLS.md](SKILLS.md) for more install options.

## Features

**See what is going on**

- **Auto-discovery** -- Finds sessions started from any terminal or IDE, with no plugin, extension or setup
- **What it waits for** -- A waiting card shows the command, file or question the agent is stopped on; open it for the whole request and a button that takes you to the terminal to answer
- **While you were away** -- A waiting Claude Code card counts the files edited, commands run and subagents finished since you last looked, from the transcript on your machine
- **Views** -- Cards by project or status, a Dense view with one row per session, or a tree of who started whom. Sort by attention, project or last activity, and choose what the cards show
- **Projects are git repositories** -- Sessions in linked worktrees group under their repository, with the worktree's name beside the branch
- **Subagents and teammates** -- Subagents with click-to-read transcripts; Claude Code agent-team teammates as sessions of their own, linked to their lead
- **Find and keys** -- `/` finds a session, `N` opens the next one that waits for you, `O` goes to its terminal, `?` lists every key
- **Tray popover and notifications** -- The same sessions from the menu bar, and a native notification when one needs you
- **Subscription usage** -- Quota meters for Claude Code, Codex and Cursor in the toolbar and tray, with an elapsed-time marker for each window
- **Phone or another browser** -- Off by default. Turn on LAN access in Settings → Remote access and pair the device with a one-time code. Conversations and opening a terminal from the device are separate opt-ins. LAN traffic is plain `ws://`, so use it only on a network you trust. See [docs/mobile-migration-c0h.md](docs/mobile-migration-c0h.md)

**Check the work**

- **Review card** -- For each recent Claude Code and Codex session: the last test run, the files changed, the commands run, and flags such as success claimed after a failing test, a test that was skipped, or files edited after the last passing run. Ordinary work worth knowing, such as an edit outside the project, is a note, not a flag. No flag is not a pass: the card then says only what the record shows of the last test run. You can [edit the lists](docs/cli.md#review--check-a-session-before-you-trust-it) of sensitive paths and dangerous commands
- **Changes** -- The git diff of a whole session or of each edit, with your editor and diff tool one click away
- **Timeline and activity** -- Every prompt, edit, command, subagent and wait in time order, with durations, failures and cost (Claude Code and Codex)

**Look back**

- **History** -- Browse and search past sessions, down to the matching message. Resume one with a copied command
- **Kept after cleanup** -- Agents delete old transcripts. A [local index](docs/local-index.md) keeps each session's metadata, cost and activity summary (never what was said), so History and Cost still show it
- **Cost** -- Claude Code, Codex, Pi and oh-my-pi, by day, project and model version, subagents included
- **Memory viewer** -- The memory files of Claude Code and Codex
- **Token distance** -- Your token usage as a rice stack towering past 22 real-world landmarks

**Know how far to trust it**

- **Status accuracy matrix** -- Every agent × situation cell (working, waiting, idle, killed, pid reuse, subagent) is backed by a test; known gaps are listed in [docs/accuracy-matrix.md](docs/accuracy-matrix.md)
- **Version check** -- `c9watch doctor` and Settings → About & updates say whether your version of each agent is one c9watch was checked with. A status c9watch cannot tell shows as Unknown instead of a guess
- **Hooks** _(opt-in)_ -- `c9watch hooks --install` lets Claude Code report permission prompts directly ([docs/claude-hooks.md](docs/claude-hooks.md)); other agents, or your own, can use [`c9watch report`](docs/report.md)

### Where Open takes you

For Claude Code sessions (other agents have no process to focus yet):

| Session runs in | Open goes to |
|---|---|
| Terminal.app, iTerm2, WezTerm, tmux, Herdr | The exact tab or pane |
| kitty | The exact window if kitty's remote control is on, else the app |
| Ghostty 1.4+ | The exact tab |
| Ghostty 1.3 | The exact tab if only one tab is in that directory, else the app |
| VS Code, Cursor, Zed, JetBrains | The project window, not the terminal panel |
| Warp, others | The app only |

Details, limits, and how each cell was checked: [docs/jump-matrix.md](docs/jump-matrix.md).

## How it works

**Live monitoring** -- c9watch watches the folders the agents write to and looks again as soon as one changes, at most twice a second, and every 3.5 seconds in any case. Each agent has its own reader: Claude Code's session registry (`claude agents --json`) and transcripts, Codex rollouts, OpenCode's database, and so on. The newest records decide the status:

- **Working** -- the agent is generating a response or running a tool
- **Needs Attention** -- a tool needs your approval, or the agent asked you a question
- **Idle** -- the agent waits for your next prompt

**History and cost** -- Read from the same records. Token counts become dollars through per-model price tables, and files that did not change are not read again.

Everything stays on your machine: no telemetry, no account, no API key. The app uses the network for the update check and the plan-limit meters. [How It Works](https://c9watch.mclee.dev/how-it-works/) has the details for each agent.

## Tech stack

| Layer | Technology |
|-------|-----------|
| Desktop framework | [Tauri 2](https://v2.tauri.app/) |
| Frontend | [SvelteKit](https://svelte.dev/) + [Svelte 5](https://svelte.dev/docs/svelte/overview) |
| Backend | Rust |
| Process discovery | [sysinfo](https://crates.io/crates/sysinfo) |
| Design system | Vercel Noir (true black, [Geist](https://vercel.com/font) fonts) |

## Development

```bash
npm install
npm run tauri dev
```

This starts both the Vite dev server (hot-reload for the frontend) and the Tauri Rust backend.

### Project structure

```
c9watch/
├── src/                        # SvelteKit frontend
│   ├── routes/
│   │   ├── (app)/              # Main window (Monitor, Review, History, Cost, Memory, Settings)
│   │   └── popover/            # Tray popover window
│   └── lib/
│       ├── components/         # Svelte components
│       ├── stores/             # Reactive state
│       ├── data/               # Data layer: Tauri, WebSocket and demo transports
│       └── types.ts            # TypeScript types
├── src-tauri/
│   ├── src/                    # Desktop shell (Tauri): windows, tray, notifications, WebSocket server
│   └── core/src/               # c9watch-core, no Tauri: used by the app and the CLI
│       ├── cli/                # The `c9watch` commands
│       ├── engine/             # Poll loop and index worker
│       ├── harness/            # Registry of supported agents
│       ├── session/            # Session readers, status, history, cost, review
│       └── jump.rs             # Goes to a session's terminal tab or pane
├── website/                    # c9watch.mclee.dev (Astro)
└── tests/visual/               # Screenshot tests; site/ makes the pictures above
```

## Demo mode

Press `Cmd+D` to toggle demo mode, which loads simulated sessions with animated status transitions. Useful for testing the UI without running real Claude Code sessions.

## How this was built

c9watch is developed mostly with AI coding agents: Claude Code (Anthropic) and Codex (OpenAI). Most of the code in this repository was written by them. The repository is open; read the code and judge it on its merits. Pull requests from outside contributors (listed below) are their own work.

<details>
<summary>About the process</summary>

My role is direction, not authorship:

- Product direction: deciding what to build, what not to build, and why
- Testing: running the app every day with my own sessions, finding bugs, checking that features behave
- Review: reading the generated code and the diffs before they land
- Measurement: numbers in the release notes come from real runs; where a number comes from a contributor or a single machine, the notes say so

I'm disclosing this because it's true, and so that anyone who prefers to avoid AI-built software can decide for themselves. If something is wrong, [open an issue](https://github.com/minchenlee/c9watch/issues).

</details>

## Contributing

Contributions are welcome! Please read [CONTRIBUTING.md](CONTRIBUTING.md) for guidelines on:
- Setting up the development environment
- Coding standards and commit message format
- Pull request process
- Platform-specific contributions (Windows, Linux)

## Contributors

Thanks to these wonderful people who have contributed to c9watch:

<!-- ALL-CONTRIBUTORS-LIST:START - Do not remove or modify this section -->
<!-- prettier-ignore-start -->
<!-- markdownlint-disable -->
<table>
  <tbody>
    <tr>
      <td align="center" valign="top" width="14.28%"><a href="https://github.com/minchenlee"><img src="https://github.com/minchenlee.png?s=100" width="100px;" alt="Min-Chen Lee"/><br /><sub><b>Min-Chen Lee</b></sub></a><br /><a href="#code-minchenlee" title="Code">💻</a> <a href="#doc-minchenlee" title="Documentation">📖</a> <a href="#design-minchenlee" title="Design">🎨</a></td>
      <td align="center" valign="top" width="14.28%"><a href="https://github.com/cynaptic"><img src="https://github.com/cynaptic.png?s=100" width="100px;" alt="Ray Lee"/><br /><sub><b>Ray Lee</b></sub></a><br /><a href="#code-cynaptic" title="Code">💻</a> <a href="#platform-cynaptic" title="Platform">📦</a></td>
      <td align="center" valign="top" width="14.28%"><a href="https://github.com/grimmerk"><img src="https://github.com/grimmerk.png?s=100" width="100px;" alt="Grimmer Kang"/><br /><sub><b>Grimmer Kang</b></sub></a><br /><a href="#code-grimmerk" title="Code">💻</a></td>
      <td align="center" valign="top" width="14.28%"><a href="https://github.com/stanimir93"><img src="https://github.com/stanimir93.png?s=100" width="100px;" alt="Stanimir"/><br /><sub><b>Stanimir</b></sub></a><br /><a href="#code-stanimir93" title="Code">💻</a></td>
      <td align="center" valign="top" width="14.28%"><a href="https://github.com/josh-dev-cho"><img src="https://github.com/josh-dev-cho.png?s=100" width="100px;" alt="josh.dev"/><br /><sub><b>josh.dev</b></sub></a><br /><a href="#code-josh-dev-cho" title="Code">💻</a></td>
      <td align="center" valign="top" width="14.28%"><a href="https://github.com/maxyharr"><img src="https://github.com/maxyharr.png?s=100" width="100px;" alt="Max Harris"/><br /><sub><b>Max Harris</b></sub></a><br /><a href="#code-maxyharr" title="Code">💻</a></td>
      <td align="center" valign="top" width="14.28%"><a href="https://github.com/vladan-me"><img src="https://github.com/vladan-me.png?s=100" width="100px;" alt="Vladan"/><br /><sub><b>Vladan</b></sub></a><br /><a href="#code-vladan-me" title="Code">💻</a></td>
    </tr>
    <tr>
      <td align="center" valign="top" width="14.28%"><a href="https://github.com/ajonesw"><img src="https://github.com/ajonesw.png?s=100" width="100px;" alt="Alex Jones-Wolsey"/><br /><sub><b>Alex Jones-Wolsey</b></sub></a><br /><a href="#code-ajonesw" title="Code">💻</a></td>
      <td align="center" valign="top" width="14.28%"><a href="https://github.com/jeff-carey"><img src="https://github.com/jeff-carey.png?s=100" width="100px;" alt="Jeff Carey"/><br /><sub><b>Jeff Carey</b></sub></a><br /><a href="#code-jeff-carey" title="Code">💻</a></td>
      <td align="center" valign="top" width="14.28%"><a href="https://github.com/mamedium"><img src="https://github.com/mamedium.png?s=100" width="100px;" alt="Mamed"/><br /><sub><b>Mamed</b></sub></a><br /><a href="#code-mamedium" title="Code">💻</a></td>
      <td align="center" valign="top" width="14.28%"><a href="https://github.com/boogle42"><img src="https://github.com/boogle42.png?s=100" width="100px;" alt="Jamie Goodfellow"/><br /><sub><b>Jamie Goodfellow</b></sub></a><br /><a href="#code-boogle42" title="Code">💻</a></td>
      <td align="center" valign="top" width="14.28%"><a href="https://github.com/pax"><img src="https://github.com/pax.png?s=100" width="100px;" alt="Alex Popescu"/><br /><sub><b>Alex Popescu</b></sub></a><br /><a href="#code-pax" title="Code">💻</a></td>
      <td align="center" valign="top" width="14.28%"><a href="https://github.com/bnjdpn"><img src="https://github.com/bnjdpn.png?s=100" width="100px;" alt="Benjamin Dupin"/><br /><sub><b>Benjamin Dupin</b></sub></a><br /><a href="#code-bnjdpn" title="Code">💻</a></td>
      <td align="center" valign="top" width="14.28%"><a href="https://github.com/Adineh55"><img src="https://github.com/Adineh55.png?s=100" width="100px;" alt="Mohammad Adineh"/><br /><sub><b>Mohammad Adineh</b></sub></a><br /><a href="#code-Adineh55" title="Code">💻</a></td>
    </tr>
  </tbody>
</table>

<!-- markdownlint-restore -->
<!-- prettier-ignore-end -->

<!-- ALL-CONTRIBUTORS-LIST:END -->

See [CONTRIBUTORS.md](CONTRIBUTORS.md) for the full list and contribution details.

## License

MIT
