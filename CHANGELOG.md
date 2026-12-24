# Changelog

All notable changes to c9watch are documented here.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added
- **Waiting sessions say what they wait for.** A card, a dense row and the menu bar popover show the command, file or question a session is stopped on. Its conversation shows the whole request, with the options of a question, and a button that takes you to the terminal to answer. Remote devices show the tool's name only.
- **Find.** A find box on the Monitor (`/` or ⌘F), find inside a conversation (⌘F, Enter for the next match), and in History: words in any order across title, prompt and project, a period filter, a result count, and the search is kept when you switch tabs.
- **Keyboard.** `N` opens the next session waiting for you, also from inside a conversation. Arrow keys move between sessions, `O` goes to the terminal, `?` lists every key. Tab moves the focus again instead of opening a session, and `1`–`9` follow the order on screen.
- **Rename in c9watch.** The rename button renames the session instead of telling you to type `/rename`.
- **Antigravity CLI (preview).** Conversations of Google's Antigravity CLI (`agy`) are listed from `~/.gemini/antigravity-cli/conversations`, read-only, while an `agy` has them open. A conversation shows Needs attention while a command or file write waits for your approval or an `ask_question` waits for your answer, Working while a step runs, and idle once the model has answered or you declined a tool. The provider key is `antigravity` (`--provider antigravity`). Checked against what a real agy 1.6.1 wrote; no version is marked verified yet.
- **Qwen Code through hooks (preview).** `c9watch report --from qwen` in Qwen Code's hooks lists its sessions with an exact wait for approval: Qwen Code's transcript cannot tell a prompt from a running tool, its `PermissionRequest` hook can. Checked against real Qwen Code 0.30.6 hook events. Rows of their own (`reportedSource: "qwen"`); setup in [docs/report.md](docs/report.md#qwen-code-preview).
- **oh-my-pi (preview).** Sessions of [oh-my-pi](https://github.com/can1357/oh-my-pi) (`omp`), a fork of Pi, are listed under `~/.omp/agent/sessions`, with History, search, cost and the conversation, as Pi's are. Unlike Pi, omp writes when it waits for your approval, so an omp session shows Needs attention while a tool approval or an `ask` question is open. The provider key is `omp` (`--provider omp`). Checked against a real omp 19.8.2 run; no version is marked verified yet.
- **Projects are git repositories.** Sessions in linked worktrees of one repository (Conductor, Orca, `claude --worktree` and other tools that make one worktree per task) now group under that repository in the Monitor, History and Cost, instead of one project per worktree folder. The worktree's name shows beside the branch. A folder outside any repository is its own project, as before. `list` and History entries carry `repoRoot` and `worktree`.
- **Relations are kept.** While sessions are live, the app writes who launched, spawned or messaged whom into the [local index](docs/local-index.md) (schema version 2, with the repository and the orchestration tool's id of each session), so History can still show them after the orchestration tool forgot them or was replaced. Only session keys are stored.
- **`c9watch list --group project|tree`** adds `groups`: the sessions by git repository, or by tree of related sessions. **`c9watch review <key> --tree`** prints the review cards of a session's whole tree with a summary. See [docs/cli.md](docs/cli.md#list--active-sessions).
- **REVIEW tab and `c9watch review`.** A review card for each recent Claude Code and Codex session: a verdict, rule-based flags, the files the agent edited with line counts, the commands it ran and a few facts. The result of a test or check run comes from its exit status and from what it printed, so `npm test | tail -20`, `cargo test || true` and a run in the background count as passed or failed, and the card quotes the summary line. A run whose output does not say stays unknown, never passed. What subagents ran and edited counts too, in the order it happened, and is marked as theirs. Flags: the agent claimed success after a failing test run, or ended on one; only a narrower test run passed after a failure; files were edited after the last passing run; the agent said done and no test ran; tests were skipped, or deleted while they were failing; a force push to `main`; `--no-verify` or `git commit -n`; a secret or a shell startup file was touched; and a dangerous command, such as `curl … | sh`, `sudo` or an `rm -rf` outside the project of something the session did not make. Ordinary work (an edit outside the project, a dependency or CI file, another `rm -rf`, `git reset --hard`, a force push to another branch), and working-tree files that changed during the session and that nothing in the records explains, are listed under Notes and are no flags. A session that only read the project gets no flag for a test that failed. No flag is not a pass, and the card never says that the work is tested. Without a flag its sentence says what the record shows of the last test run: that it passed after the last code edit, or what is open. A run in another checkout, or while the changes were put away with `git stash`, does not count; the tests of a run that failed must all have passed since, in the same way and no fewer of them, and none may be gone; what a subagent wrote in a git worktree of its own has to be tested too, there or where it was merged; a run of selected tests, of another language, or of an older build does not cover an edit; every test suite that the session ran has to pass again after it; and nothing may have changed files after the last run, or changed them back. When something that c9watch does not know for a test run can have run the tests again (`./scripts/verify.sh`), the card names it instead of raising a flag. Each flag, file and command opens the session's timeline at that moment, with the call's diff or output beside it. Flagged sessions come first; "only flagged" and "mark unflagged reviewed" help clear the list, and ↑/↓, Enter, m and Esc work from the keyboard. Monitor cards and History rows of a flagged session show a ▲ that opens its card. "Mark reviewed" (or `c9watch review <key> --mark`) moves a session to Reviewed until it has records you have not seen. Flags are rules over the session's records; no model is asked. The tab shortcuts are now ⌘1 Monitor, ⌘2 Review, ⌘3 History, ⌘4 Cost, ⌘5 Memory, ⌘6 Settings. See [docs/cli.md](docs/cli.md#review--check-a-session-before-you-trust-it).
- **`--provider` on `list`, `status`, `self`, `watch` and `wait`** reads only the providers you name, for example `c9watch list --provider codex` or `--provider claudeCode,codex`. A provider that is left out is not read at all, so a Codex-only call no longer scans Claude Code's files. Without the flag every provider is read, as before ([#259](https://github.com/minchenlee/c9watch/issues/259), suggested by [@Adineh55](https://github.com/Adineh55)).
- **`c9watch activity <key>`** prints what a Claude Code or Codex session did, in time order: prompts, file edits, commands, subagents, waits for you and turn ends, with a summary and the cost. For Codex the changed files come from the record it keeps of each patch it applied, so files a script changed are there and a patch that did not apply is not counted. The output has `"schema": 1`. `--compact` leaves out command text and subagent descriptions. It only reads the session's records and writes nothing. Cursor, Pi and OpenCode sessions get an error. See [docs/cli.md](docs/cli.md#activity--what-a-session-did).
- **Activity panel on the expanded card.** Claude Code and Codex sessions get an Activity panel beside the conversation with a summary: files changed, commands run, subagents, time waited, cost, and "Waiting since" when the record ends with the agent waiting for you. It is not shown on remote devices or in the narrow layout.
- **CLI contract v1** ([docs/cli-contract.md](docs/cli-contract.md)). Every JSON object the CLI prints has `"schema": 1`; new fields can appear without a new number, and a breaking change raises it. `history` and `cost --daily`/`--weekly` still print a bare array; `--envelope` prints `{"schema": 1, "items": [...]}`. JSON Schema files for every output are in `docs/schema/`.
- **`c9watch schema <command>`** prints the JSON Schema of a command's output.
- **`c9watch doctor`** reports, for each agent, the installed version, the version c9watch was verified with, and whether c9watch can read its records. The app shows the same report under Settings › About & updates, and the Monitor shows one line when an agent is not verified or its data cannot be read. A session whose status c9watch cannot tell is shown as Unknown (in its own group) and sends no notification; in the CLI it stays `Connecting` with `statusCertainty: "uncertain"`, `status` counts it in `uncertain`, and `list` names sources it cannot read in `diagnostics.unreadableSources`. See [docs/cli.md](docs/cli.md#doctor--harness-health).
- **`c9watch stop claudeCode:<session-id>`** stops a session by its key, as `list` prints it. The PID form works as before, and only a Claude Code session can be stopped.
- **`c9watch tree`** prints the live sessions as one JSON tree (`"schema": 1`; `c9watch schema tree` prints its JSON Schema): Claude Code subagents and agent-team teammates under the session that started them, Codex threads under their parent thread, from the links the providers record. **`c9watch wait --children`** waits until a session and everything under it is done; a subagent call its parent went on past without a result is marked `stale` and not waited for, and no single live match exits `4`, as plain `wait` does. The Monitor can show the same tree: pick **Tree** in the sort menu (desktop app). The default view is unchanged. See [docs/cli.md](docs/cli.md#tree--who-started-whom).
- **Tool rows show what the activity records.** With tools shown, a Claude Code or Codex tool row whose call id the activity knows gains its duration, a failure mark and the changed files the row does not already show. Other rows are unchanged.
- **Sessions stay in History and Cost after their transcripts are deleted.** c9watch keeps a local index (a SQLite file in its data folder) of each session's metadata, cost per day and activity summary, and never its prompts, messages or command text. History shows such a session with a "Transcript removed" badge; `history`, `cost` and `activity` mark it `"sourceGone": true`. The app fills the index in the background; `c9watch index update|status|clear --yes` does it from the CLI. Retention (365 days by default) and Clear index are in Settings › Integration. See [docs/local-index.md](docs/local-index.md).

### Fixed
- **Codex sessions older than a week no longer disappear.** Codex can compress the record of a session it has not written for seven days (`rollout-….jsonl.zst`) and delete the plain file. c9watch read only plain files, so such a session went missing from History, Cost and search or was marked "Transcript removed", its conversation and activity could not be opened, and it had no review card. Compressed records are now read everywhere a past session is, with the same result as before they were compressed. Up to four files are now read at once, so the first read of all records, or of a batch that was just compressed, is faster too: on a test home with 688 MB of them, 1.8 s to 0.6 s (0.8 s when compressed).
- **Renaming two sessions at the same moment keeps both titles.** The app and the CLI wrote the titles file in place and without a lock, so two renames at once could lose one title, or every saved title. A titles file that is broken (half written by an older version, say) is now set aside as `session-monitor-titles.json.unreadable-<time>` instead of being replaced.
- **Claude Code cost is counted correctly.** Cost could be far too high, or miss usage. Now: a message counts once (Claude Code writes one line per content block and repeats the usage on each, and every line was counted); Opus 5.6 and Sonnet 5.6 have their own prices instead of those of Opus 5 and Sonnet 5; one-hour cache writes cost twice the input price, not 1.25 times; subagents count towards the session that started them; runs of the advisor tool count, at the price of the advisor's model; and a session that used several models is split by model instead of booked on the most expensive one. `cost`, `activity`, the Cost tab, the review cards and the local index (schema version 3) all follow. The cost cache is rebuilt once. Days of sessions that only the local index still knows keep their old numbers.
- **The bar under each project in the Cost tab is visible again.** It had collapsed to an empty line.
- **OpenCode shows when it waits for you.** An OpenCode 2.6 session that waits for a permission reply or a question answer now shows as needs-you instead of Working. OpenCode keeps those prompts in memory only, so c9watch asks OpenCode's own local background service (found from its `service.json` registration file under `~/.local/state/opencode`, loopback only) about the folders with a turn in flight. A TUI started with `--standalone` keeps its prompts to itself and still shows Working.
- **OpenCode installed from npm is seen running.** The `@opencode/cli` 2.6 npm package runs as `opencode.exe`, which c9watch did not count as OpenCode, so its sessions could be hidden.
- **Codex approvals show at once, and only while they are open.** Codex writes nothing to its record while an approval or a question waits, so c9watch guessed: an escalated command with no answer for 35 s. A plain `codex` TUI runs in Codex's own background daemon, and c9watch now asks that daemon (over its local control socket, only while a Codex session is Working) whether the thread waits on approval or on your answer. The prompt shows at once, approvals the record has no mark for (such as `apply_patch`) are caught, and an approved command that runs past 35 s no longer shows as needs-you. Threads outside the daemon (`codex exec`, a TUI with `-c` or `--no-daemon`, IDE and desktop app) keep the 35 s guess.
- **Copilot CLI: prompts show at once, killed sessions leave.** Checked against logs from a real Copilot CLI 1.0.128: it writes `permission.requested` only for a prompt you have to answer, so from 1.0.128 on a Copilot session shows Needs attention as soon as the prompt opens instead of after 35 s (older versions keep the 35 s guess). A session whose Copilot CLI was killed is no longer listed for up to 4 hours: c9watch now reads the session's `inuse.<pid>.lock` and drops the session when that process is gone or its pid was reused.
- **Running Agent SDK programs show up.** A Python or TypeScript program built on the Claude Agent SDK (`sdk-py`, `sdk-ts`) is now listed in `list`, `watch` and the Monitor while it runs, with its waits, when it writes a project transcript (the SDK's default). Integrations that keep none, such as editors or `persistSession: false`, stay out as before.

### Changed
- Stopping a session asks first, and afterwards offers its resume command. A session that ends while you read it stays on screen, marked as ended. An open conversation follows new messages for every harness, not only OpenCode.
- A session that cannot be opened, a conversation that cannot be read and a conversation search that fails now say why. History offers a resume command only for harnesses that have a known one, and the session ID for the others.
- **Large sessions no longer slow c9watch down each time they grow.** Cost, History, Review and the open card's activity read only what a large Claude Code transcript gained, instead of the whole file again. Opening a large conversation reads it on several cores, and its navigation list draws only the items near the visible part. In the background, all providers share one look at the process table. The cost cache has a second file beside it, `cost-cache.resume.json`, which can be deleted.
- **Cost tab.** Models show with their version (Opus 5.5 and Opus 5.6 were both "Opus"), and Fable and Mythos have a color. The daily chart has every calendar day, so days without usage show as gaps, and a scale. Click a bar to see that day, week or month by model and by project.
- **Less work while the app is idle and at start.** For "launched by", the app listed every Claude Code project folder every 10 seconds; it now reopens a folder only when the folder changed. Cursor's composers are read with a key range, so a large `state.vscdb` is no longer scanned in full. The app removes `live.sock` when it quits.
- **`history`, `cost`, `review` and `search` on a large, long-used home.** On a home with thousands of project folders and transcripts of hundreds of megabytes, `history` looked through every project folder for each session, `history` and `review` read every transcript in full for its title, `cost` parsed every Pi transcript, and `search` read whole files into memory one provider after another. A transcript is now found from one scan of the project folders, titles and Pi cost records are kept in `scan-cache.json` until their file changes, and `search` reads files a piece at a time with the providers searched at once. On a test home of that shape (2,808 project folders, 5.4 GB of transcripts, one of 1.1 GB): `history` 4.4 s to 0.1 s, `cost` 2.0 s to 0.04 s, `review` 2.6 s to 0.06 s, `search` 6 s and 2.5 GB to 1.1 s and 24 to 250 MB.
- **`history` and `cost` print ties in a fixed order.** Sessions with the same timestamp, and projects or models with the same cost, came out in a different order from run to run.
- **The app reacts when a harness writes, not only every 3.5 s.** The app watches the folders the harnesses write (their record folders, Claude Code's `sessions` folder and the hook reports; FSEvents on macOS, inotify on Linux) and detects as soon as one changes, at most twice a second. A status change used to show up 1.75 s late on average. The 3.5 s poll stays for everything a file event does not cover, and nothing more runs while no harness writes. `C9WATCH_NO_FILE_EVENTS=1` keeps the fixed poll alone.
- **`c9watch search` and the app's deep search parse only the files that can match.** A Claude Code transcript or Codex rollout whose bytes do not hold the longest plain piece of the query is skipped without being parsed, the files are read on at most eight threads (one thread per file before), and Codex's kept message text is loaded only when a rollout can match. The results are the same. On a test home of 4,000 Claude Code and 800 Codex sessions a search went from 1.9 s to 0.17–0.32 s and from 260 MB to 40–120 MB.
- **`c9watch list`, `status` and `tree` are answered by the running app.** While the desktop app runs, these commands (without `--provider`) ask it over a Unix socket in c9watch's data folder (`live.sock`, your user only) instead of detecting on their own. The app runs a detection for the request with its warm detector and prints the output with the same code, so the answer is as fresh, agrees with the app, and takes about 10 ms instead of 200 ms with 30 live sessions on Linux (1 s before this release's other changes). Without the app, with another c9watch version, or with `C9WATCH_NO_APP=1`, the command detects on its own as before. Not on Windows. See [docs/cli.md](docs/cli.md#design-notes).
- **`c9watch list`, `status` and `tree` start fewer programs.** They read the process table with one `ps` instead of several per session, and run `claude --version` and `claude agents --json` once each instead of twice. With 30 live sessions on Linux, `list` went from about 1.0 s to 0.3 s. The output is unchanged.
- **`c9watch history`, `cost` and `review` no longer read the whole Codex archive cache.** A small listing file beside it (`~/.codex/c9watch-archive-cache.listing.json`) holds what a list of sessions needs, and is used when the rollouts are unchanged or only a few grew. With 800 Codex sessions on Linux, `history` went from about 170 ms to 35 ms and `cost` from 210 ms to 70 ms. The output is unchanged.
- **The review queue keeps its cards between runs.** `c9watch review` (no session) stores the cards it built in `review-cards.json` beside `reviewed.json` and builds a card again only when the session's record changed. It also runs `git status` for several repositories at once. With 40 sessions to review on Linux, the queue went from about 690 ms to 130 ms. The output is unchanged.
- **`c9watch list`, `status` and `tree` read only what the live sessions' records gained since the last run.** What they read (message counts, titles, subagent lists, agent-message counts, Codex's recent messages) is kept in `scan-cache.json` in c9watch's data folder, and used only for the same file or that file grown. These commands and `history`, `cost`, `search` and `review` also keep the last `claude --version` (`claude-version.json`) and skip that run while the `claude` file and `PATH` are unchanged. With 30 live sessions on Linux, `list` went from about 250 ms to 180 ms and `tree` from 335 ms to 200 ms. The output is unchanged; `doctor` and `activity` still write nothing.
- **The app's poll no longer parses the end of a transcript that did not change.** Each poll parsed the last 20 entries of every live Claude Code transcript again, which was three quarters of a steady poll's work; they are now kept until the file changes (up to 64 transcripts, tails under 256 KB). With 30 live sessions on Linux a steady poll does about a quarter of the work it did.
- **Breaking: `wait` exits `4` when no single live session matches.** It exited `2` up to v0.12.0, the same code as a usage error, so a script could not tell a typo in its flags from a session that is gone. The JSON error on stderr is unchanged. Scripts that test for `2` after `c9watch wait` need `4` (`docs/cli-events.md`, `scripts/examples/wait-for-turn.sh`).
- **Breaking: `list --status` with an unknown value is a usage error** (exit 2, the message names `Working`, `NeedsAttention`, `WaitingForInput` and `Connecting`). It used to print an empty list, so a misspelt or retired name such as `NeedsPermission` looked like "no such session". Matching is still case-insensitive.
- **An unknown command is an error.** `c9watch <unknown>` (a typo, or a command from a newer version) used to open the desktop app from the app's binary, so a script waited on a window. It now prints a usage error and exits with code 2. The app opens when `c9watch` gets no argument, or a first argument that starts with `-` and is not a CLI flag (as macOS passes when it starts the app).

### Removed
- **`c9watch api schema`.** It printed the schema of the removed engine protocol. `c9watch api` now reports an unknown command, like the other removed engine commands.

## [0.12.0] - 2026-11-24

### Added
- **Dense view** in Monitor: each project is a tile and each session is one row with its status, provider, message count, cost and age. Tiles that need you get an orange outline, and a tile moves only when its status group changes. **Compact** hides the preview line; **A− / A+** scales the text ([#164](https://github.com/minchenlee/c9watch/pull/164)).
- **Sort the Monitor** by Attention first (default), Project (A–Z) or Last active, in Project, Show All and Dense views. The choice is saved ([#247](https://github.com/minchenlee/c9watch/pull/247)).
- **Settings → Monitor** chooses what each card shows: model, reasoning effort, working time, Git branch, message count, cost or tokens, and session age ([#248](https://github.com/minchenlee/c9watch/pull/248)).
- **Agent-team teammates** show as their own sessions. The lead's card shows `LEAD N`, each teammate's card shows `MATE` ([#221](https://github.com/minchenlee/c9watch/pull/221)).
- **Claude Code's own session titles** (`ai-title`) name unnamed Claude Code sessions, instead of a derived name such as `c9watch-b5`. Names you set still come first. `c9watch list` adds `aiTitle` ([#166](https://github.com/minchenlee/c9watch/pull/166)).

### Fixed
- **Much less memory at launch.** Transcripts are read in small batches instead of whole files; on 3.9 GB of live transcripts the first refresh went from about 950 MB to 49 MB ([#185](https://github.com/minchenlee/c9watch/pull/185)).
- **The desktop window no longer grows while it stays open.** List reorders in the desktop app no longer leave an animation behind ([#251](https://github.com/minchenlee/c9watch/pull/251), thanks [@bnjdpn](https://github.com/bnjdpn)).
- **History opens fast.** The tab keeps its rows on refresh and draws 100 rows at a time ([#187](https://github.com/minchenlee/c9watch/pull/187)).

### Removed
- The preview agent engine, the PM orchestration commands, the c9p SDK and the extension host. They were never in a release; c9watch is monitoring only ([#209](https://github.com/minchenlee/c9watch/pull/209), [#250](https://github.com/minchenlee/c9watch/pull/250), [#252](https://github.com/minchenlee/c9watch/pull/252)).

### Security
These changes break old mobile clients, QR codes and bookmarks on purpose. See [docs/mobile-migration-c0h.md](docs/mobile-migration-c0h.md) before you upgrade.

- **Port 9210 listens on this Mac only.** LAN access is a new opt-in in **Settings → Remote access**. With it on, traffic is plain `ws://`, and the settings page says so.
- **Pairing codes replace tokens in URLs.** Connect Mobile shows a one-time 8-character code (5 minutes, single use) and a QR code that carries it in the URL fragment. A device sends its token in the first WebSocket frame, never in the URL. Old `?token=` URLs stop working; devices must pair again. **Forget paired devices** disconnects them all.
- **Remote devices see cards only by default.** Conversations (including the first prompt, latest messages and pending tool input in session pushes) and opening a terminal are separate opt-in settings.
- **The server checks `Host` on every route and `Origin` on the WebSocket upgrade**, and sends a strict content security policy. The desktop webview has a strict CSP too. Remote images in Markdown no longer load.
- **Stop resolves the session itself.** `session.stop{addr}` replaces `stopSession{pid}`; c9watch signals only a detected Claude Code session whose process start time still matches. A refused stop shows its reason. `openSession` also takes `{addr}` and uses the detected project path.
- **The access URL is no longer logged** or printed as a terminal QR code.
- **Notification titles use the project name** on a remote device without conversation access, so the first prompt does not appear in the title ([#191](https://github.com/minchenlee/c9watch/pull/191)).

## [0.11.1] - 2026-10-15

### Added
- **Hidden Claude Code sessions are counted.** A Claude Code session that runs in an app another Claude Code session opened (for example `open -a Terminal` from an agent) inherits `CLAUDE_CODE_CHILD_SESSION=1`, so Claude Code writes no registry entry and no transcript for it. c9watch cannot show these sessions. The Monitor tab now shows one line with how many there are and how to fix it (quit that app and open it again from the Dock); click it for each pid and folder. `c9watch list` reports them in `diagnostics.hiddenClaudeSessions`. See [docs/accuracy-matrix.md](docs/accuracy-matrix.md#sessions-claude-code-hides) ([#160](https://github.com/minchenlee/c9watch/pull/160)).

### Fixed
- **The web dashboard loads sessions again.** The `getSessions` WebSocket reply sent the session list and the detection diagnostics as one pair, so the web page received `[[...], {...}]` and failed on `projectPath`. The reply is now the plain session array. The bug was there since v0.5.0; the desktop app was not affected. Thanks to [@pax](https://github.com/pax) for the report and the fix ([#161](https://github.com/minchenlee/c9watch/issues/161), [#162](https://github.com/minchenlee/c9watch/pull/162)).

## [0.11.0] - 2026-10-15

### Added
- **`c9watch wait`.** Blocks until a live session needs you (`--until needs-input`), finishes its turn (`done`), stops (`ended`), or changes at all (`any-change`), then prints that event. `--timeout` exits 124 like `timeout(1)`; an unknown session exits 2. Scripts and orchestrator agents can use it in place of reading a terminal pane in a loop. See [docs/cli-events.md](docs/cli-events.md) ([#155](https://github.com/minchenlee/c9watch/pull/155)).
- **Stable `watch` event format.** Every `c9watch watch` line now has `"schema": 1`, a top-level `status`, and `previousStatus`. Existing fields are unchanged. `--json` is accepted as a no-op for scripts ([#155](https://github.com/minchenlee/c9watch/pull/155)).
- **"While you were away" summary on waiting cards.** A card that waits for you now shows what it waits for (for example "Approval: Bash" or "Question"; the tool name only, never its arguments), the last line the agent said, and what it did since you last opened it, pressed FOCUS, or left the c9watch window: files edited, commands run, subagents done, and tool calls. The counts come from the local transcript (no AI summary, no network) through a bounded index that reads only new bytes each poll. Claude Code only; other agents show "—" ([#156](https://github.com/minchenlee/c9watch/pull/156)).
- **Codex asks for you.** A Codex session that asks a question or requests permissions now shows as Needs Attention at once. A command that needs approval outside the sandbox shows as Needs Attention after 35 s; Codex does not record approval prompts, so this is a heuristic and can be late or wrong ([#157](https://github.com/minchenlee/c9watch/pull/157)).
- **Status accuracy matrix.** Each agent source × situation (working, waiting, idle, killed, pid reuse, subagent) is now a test. Known gaps are listed in [docs/accuracy-matrix.md](docs/accuracy-matrix.md) ([#157](https://github.com/minchenlee/c9watch/pull/157)).

### Fixed
- **Killed Codex CLI and Cursor Agent CLI sessions disappear on the next poll.** Before, a killed session could stay on the dashboard for 30 minutes to 4 hours. c9watch now checks whether an agent process still holds the transcript open ([#157](https://github.com/minchenlee/c9watch/pull/157)).
- **A reused pid no longer revives a dead session.** When a new process gets the pid of a dead session, c9watch compares the process start time with the session start time ([#157](https://github.com/minchenlee/c9watch/pull/157)).
- **The Codex quota reader reports the running c9watch version** instead of a hard-coded 0.10.0 ([#153](https://github.com/minchenlee/c9watch/pull/153)).

## [0.10.1] - 2026-10-14

### Fixed
- **Killed sessions no longer stay active.** A session killed outside c9watch (for example a `claude -p` stopped by a timeout wrapper) could keep showing as Needs Attention or Working when Auto mode had fallen back to the legacy detector. The legacy detector no longer hands a session that another process names (a registry row or `--resume <id>`) to a different live process in the same folder ([#148](https://github.com/minchenlee/c9watch/pull/148), [#131](https://github.com/minchenlee/c9watch/issues/131)).
- **Auto mode returns to the CLI detector on its own.** After falling back to the legacy detector, Auto mode now retries `claude agents --json` every 5 minutes instead of only when the window gains focus. The CLI detector and forced modes still never probe on a poll ([#148](https://github.com/minchenlee/c9watch/pull/148)).

## [0.10.0] - 2026-10-08

### Added
- **Cursor Agent monitoring (monitor-only).** Detect Cursor Agent root and
  subagent sessions, show their lifecycle and provider metadata, and include
  them in Monitor, History, conversation search, and the provider filter
  ([#120](https://github.com/minchenlee/c9watch/pull/120)).
- **Provider-scoped session identity.** Claude Code, Codex, and Cursor session
  IDs no longer collide across detection, enrichment, CLI output,
  notifications, and frontend selection
  ([#120](https://github.com/minchenlee/c9watch/pull/120)).
- **Pi Agent monitoring (read-only).** Monitor, History, conversation, search,
  Cost, and CLI support for Pi, with provider-reported cost data. Pi sessions
  cannot be opened, stopped, or renamed from c9watch
  ([#121](https://github.com/minchenlee/c9watch/pull/121)).
- **OpenCode monitoring (preview).** Connect c9watch to one OpenCode HTTP server
  you start yourself (`opencode --port 4096`) in Settings → Integration. Adds
  session cards, an OpenCode filter and badge, parent/child grouping, and
  on-demand conversation reads. It does not discover servers on its own. See
  [docs/opencode-preview.md](docs/opencode-preview.md)
  ([#127](https://github.com/minchenlee/c9watch/pull/127)).
- **Attention inbox and source health.** A deduplicated inbox on the Monitor
  page for sessions that wait for you, a per-session health badge (`fresh`,
  `stale`, `partial`, `unavailable`, `unknown`) so an old observation no longer
  looks live, and a declared return target for attention notifications
  ([#141](https://github.com/minchenlee/c9watch/pull/141)).
- **Subscription usage indicators.** Per-provider quota meters in the toolbar and
  tray for Claude Code, Codex, and Cursor, with reset times and a Settings →
  Usage page. Claude Code needs an optional status-line bridge
  ([#126](https://github.com/minchenlee/c9watch/pull/126)).
- **Elapsed-window marker under usage meters.** A small triangle shows how far
  through each quota window you are, and the reset line shows "N% elapsed"
  ([#140](https://github.com/minchenlee/c9watch/pull/140)).
- **Native notification settings.** Choose which events notify you, brief or
  detailed content, sound, and a per-session cooldown. Reply notifications show
  a short excerpt of the assistant's reply
  ([#125](https://github.com/minchenlee/c9watch/pull/125)).
- **Full-screen chat layout** in Monitor and History, and a resizable Monitor
  sidebar ([#126](https://github.com/minchenlee/c9watch/pull/126)).
- **Session kind and entrypoint badges.** Background-pinned Claude Code sessions
  show a `BG` badge. Sessions not launched from the plain `cli` entrypoint show
  that entrypoint ([#134](https://github.com/minchenlee/c9watch/pull/134)).
- **Claude Code hook bridge (opt-in).** `c9watch hooks --install` registers async
  hooks so Claude Code reports permission prompts directly. Hooks never delay
  Claude Code or affect permission decisions. `--uninstall` removes only
  c9watch's entries. Not available on Windows. See
  [docs/claude-hooks.md](docs/claude-hooks.md)
  ([#136](https://github.com/minchenlee/c9watch/pull/136)).

### Fixed
- **Needs Attention accuracy.** Running sub-agents no longer flag their parent
  session. c9watch now uses the `waiting` status that `claude agents --json`
  reports, and merges allow rules from user and project `settings.json`
  ([#136](https://github.com/minchenlee/c9watch/pull/136)).
- **Claude Code not found when launched from Finder, the Dock, or a login
  item.** c9watch adds the usual install directories to `PATH` at startup. The
  fallback scanner no longer matches Claude Desktop helper processes, so STOP can
  no longer kill one ([#139](https://github.com/minchenlee/c9watch/pull/139)).
- **Dead sessions in `claude agents --json`.** Entries whose process is gone are
  dropped before status inference. Rows with a missing PID no longer cause a
  parse error ([#132](https://github.com/minchenlee/c9watch/pull/132)).
- **Pi sessions end when the process ends.** A killed Pi session no longer shows
  LIVE for up to 4 hours. When the process evidence is unclear, the old
  freshness rule stays ([#141](https://github.com/minchenlee/c9watch/pull/141)).
- **Cursor detection** no longer blocks on the composer database. WAL changes
  invalidate the cache, failed composer loads retry, and stale overlays clear
  ([#141](https://github.com/minchenlee/c9watch/pull/141)).
- **Cursor transcript cache.** Appends verify the cached prefix, so a rewrite
  falls back to a full parse. An incomplete final line stays pending until it is
  complete ([#120](https://github.com/minchenlee/c9watch/pull/120)).
- **Codex archive memory and cache.** Bounded archive memory, released consumed
  buffers, and a persistent cache that detects same-length and middle rewrites
  ([#122](https://github.com/minchenlee/c9watch/pull/122),
  [#123](https://github.com/minchenlee/c9watch/pull/123)).
- **Codex conversation content** is kept across filtering and polling
  ([#124](https://github.com/minchenlee/c9watch/pull/124)).
- **Rename safety across providers.** Explicit Codex and Cursor rename targets
  are rejected. A request without a provider is rejected before writing when
  the raw ID exists under another provider
  ([#120](https://github.com/minchenlee/c9watch/pull/120)).
- **OpenCode conversation loading** is single-flight and bounded, and shows an
  explicit Retry error. Window transitions complete at once in the native app,
  so a hidden window no longer stalls animations
  ([#127](https://github.com/minchenlee/c9watch/pull/127)).

### Improved
- **Lower energy use.** c9watch no longer runs `claude agents --json` on every
  poll, holds updates while a window is hidden, and animates the status bar
  with `transform` and `opacity`. The contributor measured with `powermetrics`,
  against an earlier commit in the same PR (not against v0.9.0): energy use
  fell 97% with the dashboard open and 93% with it closed. The status bar no
  longer has a per-block glow or a left-to-right ripple
  ([#138](https://github.com/minchenlee/c9watch/pull/138)).
- **Less work per poll.** Subagent detection and message counts are cached per
  file and read incrementally, so old sessions are not re-parsed
  ([#133](https://github.com/minchenlee/c9watch/pull/133)).
- **Codex archive reads** reuse a cache, and conversation tools load on demand
  ([#122](https://github.com/minchenlee/c9watch/pull/122)).
- **History** reads the first prompt with a bound and scans history off the main
  thread ([#141](https://github.com/minchenlee/c9watch/pull/141)).

### Known limits
- OpenCode is a preview. It needs a manual server connection.
- Pi is read-only. It cannot be opened, stopped, or renamed from c9watch.
- Cursor is monitor-only.
- Codex shows working and idle only. It has no approval or question state.
- Pi: one process keeps at most one transcript. If pi writes in its own project
  and then `/resume`s into another project, the resumed card shows ended until
  that pi exits.
- Pi: an idle pi in another working directory, or a process whose start time
  cannot be read, can keep a killed card alive.
- Pi: a killed card can reappear for one poll if a node or bun process cannot be
  read.

## [0.9.0] - 2026-08-16

### Added
- **Codex App and CLI monitoring.** c9watch now detects both Codex surfaces,
  displays provider-aware `CODEX` badges, and groups Codex subagents under
  their parent sessions.
- **Shared provider filtering.** The `All | Claude Code | Codex` filter now
  applies to Monitor, History, Cost, and Memory, including provider-specific
  memory files and Codex model cost estimates.
- **Claude agent metadata backend.** Use `claude agents --json` when
  available, with a legacy fallback for older Claude Code installations.
- **User-controlled updates.** The new SETTINGS tab and update banner let
  users decide when an available app update is installed.
- **TODO side panel.** Conversation previews can show the session's TODO list
  without leaving the preview overlay.
- **PM `bg` backend.** PM workers can use `claude --bg` instead of
  `claude --print`, with automatic detection for newer Claude Code versions
  and `C9WATCH_WORKER_BACKEND=bg|print|auto` override support.
- `c9watch spawn --prompt <text>` is available when the `bg` backend is active.
- Added `EventStatus::Awaiting` and `InboxEvent::awaiting()` for workers that
  are waiting for user input.

### Changed
- **PM orchestration is now disabled by default.** Normal builds omit the PM
  CLI subcommands and hide the HUMANS/WORKERS toggle, worker badges, worker
  title prefix, and Workers panel. The implementation remains opt-in through
  the `pm-orchestration` Cargo feature and `PM_ORCHESTRATION_ENABLED` UI flag.
- **History search now defaults to phrase matching** and exposes
  case-sensitive and whole-word toggles.
- **The MEMORY tab uses an accordion layout** with improved reading size and
  animation.
- Added `Cmd+1` through `Cmd+4` shortcuts for tab navigation.

### Fixed
- Preserved Codex CLI search metadata and prefixes across search results.
- Dropped history entries whose JSONL files were cleared instead of showing
  unviewable stale cards.

### Improved
- **Lower memory usage for Codex session monitoring.** Incremental rollout
  parsing and bounded monitor representations reduce peak RSS by 65.8% on a
  controlled workload while preserving full conversation and tool details.
  ([#116](https://github.com/minchenlee/c9watch/pull/116))
- Opening a session now focuses the matching macOS Terminal/iTerm2 target by
  tty, and can focus the exact Supacode tab and surface when its coordinates
  are available.
- Added a dry-run-by-default utility for cleaning stale Cargo targets from
  other registered worktrees.

## [0.8.1] - 2026-04-20

### Fixed
- **`c9watch inbox`, `cost`, `adopt` launched the GUI instead of the CLI** — `src-tauri/src/main.rs` kept a hardcoded allowlist of subcommand names for dispatching to the CLI handler. The three subcommands added in v0.8.0 (`inbox`, `adopt`) and v0.7.0 extension (`cost`) weren't added to the list, so running them on a GUI-inclusive build fell through and launched the Tauri desktop app. Added all three to the allowlist.

## [0.8.0] - 2026-04-20

### Added
- **PM orchestration CLI** — spawn, send messages to, and manage child Claude Code worker sessions from a parent "PM" session. New commands: `c9watch spawn`, `send`, `workers`, `stop`, `adopt`, `inbox`, `tasks`. Workers show a "WORKER" badge on session cards; PMs show a "PM" badge with a Workers panel in the expanded overlay. ([#84](https://github.com/minchenlee/c9watch/pull/84))
- **Subagent visibility** — detect and display Task-tool subagents spawned inside any session. 2-row card layout with click-to-preview transcript and async completion resolution. ([#92](https://github.com/minchenlee/c9watch/pull/92))
- **Entry animations** — three-tier cascade pacing across MONITOR, HISTORY, MEMORY, and COST tabs plus overlay panel fly-ins. History preloaded at startup to avoid tab-switch lag. ([#93](https://github.com/minchenlee/c9watch/pull/93))
- **Cost per session** — new `c9watch cost --session <id>` and `--session-prefix <any>` CLI flags for per-session breakdown in JSON. ([#94](https://github.com/minchenlee/c9watch/pull/94))
- **USD/TOKENS toggle** in cost tab plus per-card cost pill on SessionCard and overlay charts. ([#85](https://github.com/minchenlee/c9watch/pull/85))
- **CLI auto-symlink** — installing the desktop app now symlinks the `c9watch` CLI into `~/.local/bin/` automatically. ([#83](https://github.com/minchenlee/c9watch/pull/83))

### Fixed
- **App icon padding** — added ~100px inset to `icon.png` master so macOS Sequoia no longer oversizes it in the Dock. Master restored to 1024×1024 after Tauri CLI downscale. ([#97](https://github.com/minchenlee/c9watch/pull/97))
- **debug_log test races** — serialized ring-buffer tests to prevent flaky CI. ([#82](https://github.com/minchenlee/c9watch/pull/82))

### Improved
- **Pink agent accent + de-duped nav header** — agent sessions now use pink for visual distinction; overlay navigation header consolidated. ([#90](https://github.com/minchenlee/c9watch/pull/90))
- **Shared UI utilities** — extracted `time-utils.ts`, `status-utils.ts`, unified preview state, and usage-stats helper from PR #92 for reuse across cards and overlay. ([#96](https://github.com/minchenlee/c9watch/pull/96))
- **Removed leaked internal planning docs** — repo now ignores `docs/superpowers/` by default. ([#89](https://github.com/minchenlee/c9watch/pull/89))

## [0.7.0] - 2026-04-06

### Added
- CLI for scriptable session management — `c9watch list`, `view`, `history`, `search`, `stop`, `watch` commands for agent-to-agent monitoring ([#75](https://github.com/minchenlee/c9watch/pull/75))
- Cost records split by date for accurate daily totals — sessions spanning midnight now attribute costs to the correct day ([#78](https://github.com/minchenlee/c9watch/pull/78))
- Session names in cost tab — display custom title or first user message alongside session ID ([#79](https://github.com/minchenlee/c9watch/pull/79))
- Conversation preview in cost tab — click any session row to open the conversation overlay ([#79](https://github.com/minchenlee/c9watch/pull/79))
- DATE/COST sort toggles in cost tab with ascending/descending order ([#79](https://github.com/minchenlee/c9watch/pull/79))
- History tab shows latest prompt text and native custom titles from JSONL files ([#80](https://github.com/minchenlee/c9watch/pull/80))

### Fixed
- Session detection on macOS now uses cmd args instead of binary path for more reliable process matching ([#77](https://github.com/minchenlee/c9watch/pull/77))
- PID-to-session mapping after `/clear` now uses session metadata for accuracy ([#73](https://github.com/minchenlee/c9watch/pull/73))
- Notification title now uses renamed session title instead of generic text ([#74](https://github.com/minchenlee/c9watch/pull/74))

### Improved
- History tab layout redesigned with CSS grid for better alignment ([#80](https://github.com/minchenlee/c9watch/pull/80))
- Session count shown per project in cost tab ([#79](https://github.com/minchenlee/c9watch/pull/79))

## [0.6.0] - 2026-03-23

### Added
- Session metadata improvements — richer session info display ([#65](https://github.com/minchenlee/c9watch/pull/65))
- NeedsPermission renamed to NeedsAttention with user question detection — sessions now surface when Claude asks the user a question, not just on permission requests ([#66](https://github.com/minchenlee/c9watch/pull/66))
- Draggable title bar and mobile responsive styling improvements ([#58](https://github.com/minchenlee/c9watch/pull/58))
- 5 new token distance milestones: Angel Falls, Mt. Vesuvius, Krubera Cave, Mt. Olympus, Mt. Etna ([#63](https://github.com/minchenlee/c9watch/pull/63))

### Fixed
- Cost pricing updated — Opus 4.5/4.6 corrected to $5/$25 (standard) and $30/$150 (fast), Haiku 4.5 to $1/$5; added cache versioning for automatic invalidation ([#64](https://github.com/minchenlee/c9watch/pull/64))
- Session titles no longer forced to uppercase with pixel font — improves readability of custom titles and prompts ([#67](https://github.com/minchenlee/c9watch/pull/67))
- History "newest" sort now uses last activity time instead of creation time ([#68](https://github.com/minchenlee/c9watch/pull/68))
- JetBrains IDE "Open" action now focuses existing window instead of opening a new one ([#69](https://github.com/minchenlee/c9watch/pull/69))

### Improved
- Website SEO & AEO optimization ([#59](https://github.com/minchenlee/c9watch/pull/59))

## [0.5.0] - 2026-03-14

### Added
- Memory tab with two-panel viewer for browsing Claude Code memory files and Claude command integration ([#41](https://github.com/minchenlee/c9watch/pull/41))
- FDA permission banner — heuristic detection when Full Disk Access is missing, with deep-link to System Settings ([#48](https://github.com/minchenlee/c9watch/pull/48))
- Debug console (`Cmd+Shift+D`) — hidden panel showing real-time diagnostic logs for troubleshooting session detection ([#48](https://github.com/minchenlee/c9watch/pull/48))
- Custom title and ACTIVE badge display in history tab ([#52](https://github.com/minchenlee/c9watch/pull/52))
- Multi-word AND search in history — search terms are combined with AND logic for more precise results ([#51](https://github.com/minchenlee/c9watch/pull/51))
- List item numbers in history session rows ([#50](https://github.com/minchenlee/c9watch/pull/50))
- Restore minimized terminal windows when clicking Open on a session ([#49](https://github.com/minchenlee/c9watch/pull/49))
- Thinking toggle restored in conversation preview ([#45](https://github.com/minchenlee/c9watch/pull/45))
- Product website at c9watch.mclee.dev ([#42](https://github.com/minchenlee/c9watch/pull/42))
- Website migrated to Starlight documentation framework ([#54](https://github.com/minchenlee/c9watch/pull/54))
- Token distance visualizer — full-screen animated overlay that converts token usage into a rice stack height with 17 real-world landmark milestones, native share sheet, and Instagram-ready PNG export ([#62](https://github.com/minchenlee/c9watch/pull/62))

### Fixed
- Path encoding mismatch — dots in directory names now correctly encoded as dashes for session matching ([#57](https://github.com/minchenlee/c9watch/pull/57))
- Path encoding aligned with Claude Code's algorithm — all non-alphanumeric characters replaced with dashes ([#48](https://github.com/minchenlee/c9watch/pull/48))
- Sliding window rendering for large conversations — prevents DOM overload ([#53](https://github.com/minchenlee/c9watch/pull/53))
- Cloudflare Workers deploy configuration for website ([#43](https://github.com/minchenlee/c9watch/pull/43))

## [0.4.0] - 2026-02-28

### Added
- Session history search tab — browse and search all past Claude Code sessions with instant metadata filter + debounced deep content search ([#33](https://github.com/minchenlee/c9watch/pull/33))
- Full conversation viewer overlay for history sessions with message rendering, tool toggle, message nav sidebar, and copyable RESUME command chip ([#33](https://github.com/minchenlee/c9watch/pull/33))
- Collapsible project groups in history BY PROJECT view with collapse/expand all ([#33](https://github.com/minchenlee/c9watch/pull/33))
- Search result snippets with keyword highlighting ([#33](https://github.com/minchenlee/c9watch/pull/33))
- Click a deep search result to scroll to and highlight the matching message in the conversation viewer ([#36](https://github.com/minchenlee/c9watch/pull/36))
- Inline image rendering for screenshots pasted in user messages ([#38](https://github.com/minchenlee/c9watch/pull/38))
- Cost tracker dashboard tab with daily, by-project, and by-model spending views ([#34](https://github.com/minchenlee/c9watch/pull/34))
- Rust cost backend with per-model pricing tables (Sonnet, Opus, Haiku) and mtime-based caching ([#34](https://github.com/minchenlee/c9watch/pull/34))
- Tab bar in native macOS title bar area with drag region and grip dots ([#33](https://github.com/minchenlee/c9watch/pull/33))

### Improved
- Drag dots handle shows hover brightness effect for better UX feedback ([#33](https://github.com/minchenlee/c9watch/pull/33))
- Removed non-functional thinking toggle — JSONL files never contain thinking blocks ([#38](https://github.com/minchenlee/c9watch/pull/38))

### Fixed
- Search highlight blink after animation fade, wrong message highlighted on deep search, and NavMap scroll targeting wrong element ([#37](https://github.com/minchenlee/c9watch/pull/37))

## [0.3.0] - 2026-02-27

### Added
- Native tray popover with session overview — click the menu bar icon to see all sessions at a glance ([#25](https://github.com/minchenlee/c9watch/pull/25))
- JetBrains IDE support: 15 IDEs (PhpStorm, IntelliJ IDEA, WebStorm, PyCharm, GoLand, CLion, Rider, RubyMine, DataGrip, Android Studio, Aqua, Fleet, RustRover) with 3-tier path resolution via Toolbox scripts dir, user Applications, and system Applications ([#26](https://github.com/minchenlee/c9watch/pull/26))

### Improved
- Test coverage increased from 53% to 65%
- Clippy warnings resolved and rustfmt applied throughout Rust codebase

## [0.2.1] - 2026-02-18

See [releases](https://github.com/minchenlee/c9watch/releases) for earlier changelogs.
