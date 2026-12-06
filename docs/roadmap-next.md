# c9watch next roadmap: performance, harnesses, UX, long autonomous runs (draft)

> **Status (2026-12-06):** Proposal, waiting for Min's approval. Until then only measurement and behavior-neutral preparation; large changes, merges and releases wait for Min.
> Baseline: `main` at `2cdcda5` (50 commits unreleased since v0.12.0). The previous roadmap, `docs/roadmap-2026-12.md`, has most of M1–M14 passing their done conditions; its remaining items M3 (waiting on the scheduled run), M5 (cask) and M15 (waiting on "ship") stay as they are, and M6 stays skipped per Min. This document does not replace it; it is the next round after it.

## In one sentence

**Measure first, then pull the two biggest levers: event-driven detection (fixes performance and latency together) and a "needs you" inbox (UX). For harnesses, make the supported ones accurate first, then add only one or two new ones.**

Ordering principles: Min will move to a smaller AI plan later, so (1) highest impact first; (2) the large refactor that needs a strong model (R2) happens now; (3) every item is cut into small PRs with re-runnable done conditions, so a cheaper model can pick it up later.

## Long autonomous runs: how this roadmap is executed

Min's goal: a task handed to the agent can run for a long time without Min. This roadmap is written for that. The rules below apply once Min approves an item (R1, R2, …).

**What the agent may do on its own inside an approved item**
- Create branches and PRs, run tests and benchmarks, fix its own CI failures, and move to the next sub-task without asking.
- Make reversible choices not covered here, record them in `docs/roadmap-next-log.md` (same PR), and keep going.
- Get an independent review (a reviewer that did not write the code) on every PR before calling it done.

**When the agent stops and asks** (the "hard stops" of `docs/roadmap-2026-12.md` still apply)
- Merging, releases, tags, homebrew tap, anything external, spending money, keys.
- A change to an approved direction, UI layout, or on-screen status wording.
- The same failure three times in a row, or a sub-task taking more than twice its estimate.

**So the run doesn't stall on Min**
- Every sub-task has a done condition the agent can check by itself (a command, a test, a number from `scripts/bench`).
- Work that needs Min (Mac numbers, Mac screenshots, real harness recordings, merges) goes on a "needs Min" list in the log, and the agent continues with the next sub-task that does not depend on it. Mac work goes through Remote Control on Min's Mac when it is reachable.
- Unmerged work is stacked: the next PR branches from the previous one, so waiting for a merge doesn't block progress. Each PR stays small enough to review on its own.
- Progress lives in `docs/roadmap-next-log.md` (done, in progress, needs Min, decisions), so a fresh session can pick up after a context reset without asking anything.
- The agent reports to Min only when an item is finished, when it is blocked, or with a question; not after each PR.

**Fits a smaller AI plan later**: R1 and R2 are the large-context work and go first; R3–R6 are split into sub-tasks that a cheaper model can finish from the log and the done conditions.

---

## Already measured (2026-12-06, cloud Linux container, release CLI)

First pass, not Mac numbers, but enough to show the direction.

| What | Result | Notes |
|---|---|---|
| `c9watch list`, **no sessions at all** | 0.37–0.38 s, child peak memory ~120 MB | One `list` starts `claude` 4 times: `claude --version` twice and `claude agents --json` twice. All are Node processes; almost all the time and memory goes there. |
| `c9watch cost`, 2000 sessions, 399 MB of records | 0.47 s first run, 0.03 s second | The cache works. |
| `c9watch search`, same data | 0.64 s | Acceptable; real users may have several GB, to be measured again. |
| Desktop app polling | Full detection + enrichment every 3.5 s, no file watching | Status change to UI/notification can take 3.5 s or more; the app keeps working while idle. `claude agents --json` has a 120 s cache in the app, but it is refetched whenever the session list changes. |

Not yet measured, needs a Mac: app idle CPU and memory, 24 h memory growth, how often `claude` is actually started per minute, frontend redraw time at 50/200 sessions.

---

## Roadmap (in order)

Hours are estimated agent hours, not measured. "Needs a strong model" means it should be done before the plan downgrade.

### R1 Measurement baseline and quick performance fixes — ~1–2 days, impact: high, risk: low

- Add `scripts/bench/`: generate a fake home directory (N sessions × size per file, one Claude Code and one Codex shape), measure each CLI command's time, peak memory and number of child processes. Output JSON; CI runs it every time, reports only, never blocks (in the summary, like M3's drift table).
- Add a Mac measurement script (Min runs it once, or via Remote Control): app idle CPU average over 1 hour, memory, thread count, open files; `claude` launches per minute; latency from status change to notification (write a record line, time until `watch` emits the event).
- Quick fixes (no behavior change): ask `claude --version` only once per run (cache by executable path + mtime); call `claude agents --json` only once per run; don't call it when no Claude process is running.
- Done condition: `scripts/bench` produces a report in CI; `list` on an empty home starts `claude` at most once (counted in a test, not timed).

### R2 Event-driven detection — ~4–6 days, impact: highest, risk: medium, needs a strong model

- Watch each harness's record directories with macOS FSEvents (`notify` crate); detect process exit with kqueue `NOTE_EXIT`; re-enrich only sessions where something changed. Keep polling as a fallback, slowed to 15–30 s.
- The frontend receives only changed sessions (a diff), not the whole list every time.
- Payoff: notifications go from "up to 3.5 s" to under 1 s; near-zero work while idle; no linear slowdown with many sessions.
- Precondition: the previous round's corpus and goldens (M3, M4, M7) must be green before touching this; `list` on the same corpus must diff empty before and after.
- Done condition: latency test p95 < 1 s; Mac idle CPU average < 0.5% (measured with R1's script); corpus and golden tests pass unchanged.

### R3 Stability when c9watch runs for days — ~2–3 days, impact: high, risk: low

- 24-hour soak test: a fake harness keeps writing records and starting/stopping processes; record memory, open files and thread counts over time. Growth means a leak.
- Recover without restarting the app after sleep/wake, network loss, a record directory being deleted or moved, or a harness upgrading mid-run.
- Long-lived data (local index, Codex cache) has a size cap and cleanup.
- Done condition: soak test shows < 10% memory growth over 24 h and no growth in open files; sleep/wake has an automated replay test.

### R4 "Needs you" inbox and keyboard control — ~4–5 days, impact: high, risk: medium (UI change, needs a screenshot report)

- A list of waiting agents sorted by wait time: which agent is waiting, for how long, what it last asked; one click to jump back. The menu bar icon shows the count.
- A global shortcut brings up c9watch; ⌘K searches sessions (name, project, harness); arrow keys move between cards, Enter jumps back.
- Notification action buttons (jump back, remind me later).
- "While you were away" summary: after being away, show how many finished, how many failed, who is waiting, and what it cost.
- Per project rules: every UI change gets before/after screenshots at a normal Mac window size before merge.

### R5 Harnesses: accurate first, then one or two new ones — ~5–8 days, impact: medium-high

Close the gaps in supported harnesses first (❌/⚠️ in the accuracy matrix), because a wrong status hurts trust more than a missing harness:

1. **OpenCode "waiting for approval"** (currently ❌): check whether its database records permission requests.
2. **Cursor "waiting for approval"** (currently ❌).
3. **Codex no-install "waiting for approval"** (currently a 35-second guess): check whether newer records carry an explicit signal.

Then add new ones, suggested order:

| Order | Harness | Why | How | Blocked on |
|---|---|---|---|---|
| 1 | GitHub Copilot CLI (preview exists) | GA in April 2026, large user base | Adapter exists, needs a real record | Needs one real recording; Min has no subscription. Check whether the free plan includes the CLI |
| 2 | Google Antigravity CLI | Gemini CLI's individual plans moved here in June 2026; one ranking puts it first | Conversation files are encrypted, so go through `c9watch report` hooks (it has official hooks) | Check whether hook events can tell "waiting for you"; needs a real recording |
| 3 | Gemini CLI / Qwen Code | Similar formats, one adapter for two harnesses | Read local records | Whether Gemini CLI is still worth it depends on usage after Antigravity |
| Later | Amp, Factory Droid, Kiro, Aider, Goose | On demand | When someone asks | — |

Grok Build stays as is, waiting for the recording from Min's Mac.

### R6 For users whose agents run for a long time — ~3–4 days, impact: medium

- Alert rules (done in M11) gain "the same command keeps failing" and "no progress for a long time but still spending".
- The daily / while-away summary is also available from the CLI (`c9watch digest --since`) for agents and scripts.
- Jump to a specific tmux/Herdr pane (PR #154): it belongs to M6, which was skipped last round; whether to take it out on its own is Min's call.

---

## How success is measured

| Metric | Now | Target | Measured by |
|---|---|---|---|
| Status change to notification, p95 | ≤ 3.5 s + processing (not measured) | < 1 s | R1 script |
| App idle CPU average | Not measured | < 0.5% | Mac script |
| App memory (20 sessions) | Not measured | < 150 MB, < 10% growth over 24 h | Mac script, soak |
| `claude` launches for `list` on an empty home | 4 | ≤ 1 (0 when no Claude process) | Test |
| `list` cold start (with Claude) | 0.37 s (Linux) | < 0.1 s (cache hit) | bench |
| ❌/⚠️ cells in the accuracy matrix (supported rows) | ❌ 3, ⚠️ 2 | Every cell has a plan or says it can't be done | accuracy_matrix test |
| Harnesses with a real corpus | 5 | 7 | corpus manifest |
| Steps from a notification to the right session | Not measured | 1 | 3 fixed manual tasks |

## Competitors (summary)

- **Claude Code's built-in agent view** (research preview, May 2026): `claude agents` shows all background sessions on one screen, grouped into needs input / working / completed, and **you can answer right in the list**. Claude Code only. This is the most direct threat: people who only use Claude Code may not need c9watch. c9watch's difference: cross-harness, no install, doesn't care where a session was started, activity timeline, cost, and a CLI for agents.
- **Claude-Code-Agent-Monitor** (GitHub ★1.2k): Node + React web dashboard, hook-based, supports Claude Code, Codex, Cursor, has a Kanban board. Heavier than c9watch and needs hooks installed.
- **kibitz** (★491): decodes agent actions into a live feed.
- **purplemux, Gilvt, agent-console** and similar: terminal managers where sessions must be launched from them — the opposite of c9watch's no-lock-in position.
- **so-agentbar, WhereMyTokens, marmonitor**: small menu bar / tray / tmux status bar tools, Claude Code + Codex only.

Conclusion: c9watch leads on cross-harness, no install and accuracy, but has no clear edge on speed or on what you can do when an agent needs you. R2 and R4 address exactly those.

## Decisions for Min

1. **Is this order OK?** (R1 → R2 → R3 → R4 → R5 → R6)
2. **May the agent merge a non-UI PR by itself** when CI is green on the pinned head and an independent review has no open High/Medium finding? Without this, a long run stacks PRs and waits for Min at every merge. UI PRs would still wait for Min's screenshot review.
3. **Answer agents from the list?** Last round decided "no answering permissions". Claude Code's own agent view can answer, and that is its strongest point. Keeping it out means c9watch focuses on "tell you and take you back".
4. **New harness first: Antigravity CLI, or a real Copilot record?** Both need one real recording.
5. **Take PR #154 (jump to the tmux/Herdr pane) out of M6 and do it on its own?**

## Rules (carried over)

- Always branch and PR; no merging, releases, tags or homebrew tap changes without Min's approval.
- UI changes get before/after screenshots (normal Mac window size) before merge.
- Measurement scripts send no data anywhere; no telemetry.
- All PR text (title, description, comments) is in English.

## Sources

- Claude Code agent view: https://claude.com/blog/agent-view-in-claude-code , https://code.claude.com/docs/en/agent-view.md
- Antigravity CLI hooks: https://antigravity.google/docs/hooks?tab=cli ; encrypted conversation files: https://github.com/mjacobs/agy-reader
- CLI agent rankings (directional; mostly vendor blogs): https://www.morphllm.com/best-ai-cli-tools-2026 , https://devtoollab.com/blog/top-cli-ai-coding-agents
- Competitors: https://github.com/hoangsonww/Claude-Code-Agent-Monitor , https://amux.io/guides/best-claude-code-session-managers-2026/
