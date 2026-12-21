# c9watch roadmap (2026-12)

<!-- The "## Milestones" section: do not change its heading.
     Milestone format: - [ ] M<n> [Stage k] <title> — Done when: <a cheap, rerunnable check>
     When done, change it to - [x]; when blocked, add ⏸ and the reason at the end of the line. Indented lines add to the item above.
     The order of the lines is the order of the work. M numbers are fixed labels, not an order. -->

> **Status (2026-12-04):** the owner has answered the 19 "Decided in advance" questions. "Allowed without asking" and "Hard stops" are still proposals that the owner has not confirmed item by item; when unsure, treat an item as needing a question. The order and stages of the milestones were rearranged by the planner from the answers to questions 1 and 13, and the rearranged order has not had an independent review.

- Goal: be the tool people want for viewing, supervising and tracking what agents do, however the harnesses change; easy for people and easy for agents.
- Baseline: when this file was written, `main` was at `c52d253`, the latest release was v0.12.0, and main had 10 unreleased commits after it. Every "Scope" statement about the current state is as of that point; check it against the repo before starting.
- Review: this plan had 2 rounds of independent review. Changes after round 2 were not reviewed again. All work hours are estimates, not measurements.

## How to use this file

For agents working from this file. These rules are not anywhere else in the repo, so they are written here.

1. Work in file order, one milestone at a time. Each milestone gets its own branch (`feature/…`, `fix/…`, `docs/…`) and one PR.
2. Do not push to main directly. Do not push tags or publish releases. Whether a PR is merged follows the owner's instructions in that session; with no instruction, do not merge.
3. `git add` only explicit paths; never `git add -A`.
4. "Done when" has two layers. The first layer is the command on the milestone line: cheap and rerunnable; it also fails when the command errors, a file is missing, or the output is empty or null. It is necessary, not sufficient. The second layer is the indented "Acceptance": a reviewer who did not write the code checks every item, and the box is ticked only when all of them hold. Passing only the first layer is not done.
5. Run "Done when" from the repo root, using only read-only commands (`git show`, `git grep`, `git cat-file`, `gh`, `codesign -d`), reading `origin/main`. Run `git fetch -q origin main` first. To check a commit that is not merged yet, replace `origin/main` in the command with that SHA or `HEAD`. Tick the box only after the PR is merged into main and both layers pass. A non-zero exit can mean not done yet, or an environment problem (no network, no `gh` or `jq`); read the output to tell which.
6. Do not run the app build of `c9watch` to try new subcommands: when it does not recognize the first argument it opens the app instead of reporting an error (tested when this file was written). "Done when" checks never run the app.
7. Choices you make yourself that can be reverted go into `docs/roadmap-2026-12-decisions.md` (in the same PR); then keep going.
8. When you hit a "Hard stop": stop and ask the owner, add ⏸ and the reason at the end of that milestone's line, and move on to the next milestone it does not affect.
9. The desktop app is macOS only. The items below need a Mac or the owner. In an environment without macOS, do the parts you can (core, CLI, tests, type checks), list the missing acceptance items in the PR description, and do not tick the box:
    - All of M6 (signing, the installed app, manual verification of #154).
    - The homebrew tap and `brew` acceptance of M5; the release of M15.
    - The second half of the M3 check (needs the workflow merged into main and one scheduled run).
    - The screen acceptance of M2, M8, M9, M11, M12, M13 and M14.
10. Checkpoints: come back after each stage and give the owner a one-page report (what was done, results of both acceptance layers, what is still missing). A release happens only when the owner says 「發」 ("ship").
11. This file is currently only on the branch `docs/roadmap-2026-12`. Branches made from main cannot see it; the owner decides whether to merge it into main with a PR first.

## Milestones

- [ ] M1 [Stage 1] Docs and CLI help match the current state — Done when: `c=$(git show origin/main:website/src/content/docs/compatibility.md) && h=$(git show origin/main:src-tauri/core/src/cli/mod.rs) && test -n "$h" && grep -q 'Applies to v0\.13' <<<"$c" && { grep -q 'Claude Code sessions' <<<"$h"; test $? -eq 1; }`
    - Scope: the compatibility page says v0.11.1; `--help` still says "Claude Code sessions"; how-it-works only covers Claude Code; `docs/cli.md` says `NeedsPermission` in 2 places; the CLI skill's status values do not match `docs/cli.md`, and it does not say how well OpenCode is supported.
    - Acceptance: the compatibility page's version and provider list match the next release (v0.13); how-it-works covers 5 providers; no line of `--help` mentions only Claude Code; the skill and `docs/cli.md` use the same status values; the skill says how well OpenCode is supported.
    - Show the owner: the website's compatibility page, `c9watch --help`. Agent time 3–4 h.
- [ ] M3 [Stage 1] Regression corpus and daily version check — Done when: `(for p in claude-code codex cursor pi opencode; do git cat-file -e origin/main:src-tauri/core/tests/corpus/$p/manifest.json || exit 1; done) && r=$(gh run list -R minchenlee/c9watch --workflow harness-drift.yml --branch main --event schedule --limit 1 --json conclusion --jq '.[0].conclusion') && test "$r" = success`
    - Scope: for each provider, at least 1 real record with a version tag and private content removed, plus the expected status (`manifest.json` records the harness version and the expected result). Today only Claude Code has file samples (`tests/fixtures/cc_*`, 22 files: 13 screen samples, 4 records, 5 others). The depth of the daily check follows the answer to question 4: compare version numbers, and rerun the tests on the corpus; no harness installed in CI, no keys.
    - Acceptance: each corpus record has a test that really replays it and compares the expected status; the daily check compares each harness's latest version with its "last verified version" and writes how far behind it is in the CI summary (and into `doctor` once M2 is done). When a harness is behind, the workflow still succeeds; red only means the check itself is broken. The reviewer notes that run's ID and commit, checks that it is the latest commit on main, and that the summary has the version-lag table.
    - Note: the second half of this check waits for the workflow to be merged into main and to run once on schedule (up to a day), and it needs `gh`. The corpus must be made from real records with identifying details removed; when there is no real record for a harness, stop and ask the owner, and do not make one up as a real record.
    - Show the owner: the "which harness is how many versions behind" table in the CI summary. Agent time 10–14 h.
- [ ] M13 [Stage 1] Activity timeline — Done when: `j=$(git show origin/main:src-tauri/core/tests/fixtures/cli-golden/activity-codex.json) && jq -e '.schema == 1 and (.events | length) >= 3 and any(.events[]; .kind == "command") and any(.events[]; .kind == "fileEdit")' <<<"$j" >/dev/null && git cat-file -e origin/main:src-tauri/core/tests/fixtures/cli-golden/activity-claude-code.json`
    - Scope, per the answer to question 8 (go deep, Claude Code and Codex first). For each session, in time order: which files changed, which commands ran, which subagents started, how long it waited for the user, and what it cost. Today there is only a "count while you were away" summary, only for Claude Code, and no timeline. New command `c9watch activity <key>`; its output carries `schema: 1` from the first version (like `watch` and `wait`), without waiting for M4. The field names in the check (`events`, `kind`) are a proposal; if they are renamed when work starts, change this check in the same PR and record it in the decision log.
    - Order: question 1 chose C, so this comes before the adapter contract (M7). Write the extraction once for each of the two providers, in that provider's module; M7 then moves it into the adapter (the time is counted in M7).
    - Acceptance: call the real `activity` entry point on both providers' corpus (M3) and check the order of events, files, commands, subagents, waiting time and cost; command arguments follow the existing privacy rules; both goldens are compared by the `cli_golden` tests.
    - Show the owner: the timeline when a session card is expanded (screen acceptance on a Mac). Agent time 16–24 h.
- [ ] M14 [Stage 1] Still findable past the retention period — Done when: `git grep -q 'fn history_survives_transcript_cleanup' origin/main -- src-tauri/core && git cat-file -e origin/main:docs/local-index.md`
    - Scope, per the answer to question 7: c9watch keeps its own long-term index and activity summaries, not conversation content. First step: list each provider's current history, search, and "after the source is deleted" behavior (today history and full-text search combine Claude Code, Codex, Cursor and Pi; Claude Code deletes records after 30 days by default; the retention of the other 3 has not been checked; the existing Codex speed-up cache `~/.codex/c9watch-archive-cache.json` contains message text, and whether it survives the source being deleted has not been checked).
    - Acceptance: that test really does "import → delete the source file → reopen", after which the history list, cost and activity summary can still be read; retention days and "clear" each have a test; the docs say what is stored, where, and how to delete it.
    - Show the owner: the retention days and clear button in Settings (screen acceptance on a Mac). Agent time 14–20 h.
- [ ] M2 [Stage 2] Harness health check: `c9watch doctor` and the compatibility table — Done when: `j=$(git show origin/main:src-tauri/core/tests/fixtures/cli-golden/doctor.json) && jq -e '(.providers | length) >= 5 and (.providers | map(.provider) | unique | length) == (.providers | length) and all(.providers[]; (.provider | type == "string" and length > 0) and (.verifiedVersion | type == "string") and (.state | IN("verified", "unverified", "unreadable", "notInstalled")))' <<<"$j" >/dev/null && git grep -q 'fn unreadable_source_is_not_shown_as_a_status' origin/main -- src-tauri/core`
    - Scope: each provider reports the version on the machine, the last verified version, and a state. Tell 3 cases apart: (a) an unknown but harmless record type: count it and show it, status as usual; (b) data needed to decide the status cannot be read: that session shows "uncertain", never a status that looks certain; (c) the whole source cannot be read: mark it "unreadable". At this point the M3 daily check also writes lagging versions into `doctor`.
    - Acceptance: replay (a), (b) and (c) once each with fixed corpus records; Monitor, `list` and notifications all reflect them ("uncertain" sessions send no "waiting for you" notification); the `doctor.json` golden is compared by the `cli_golden` tests; Settings has a section for it; Monitor shows a one-line hint for "unverified"; the compatibility page is generated from the same data.
    - Show the owner: the output of `c9watch doctor` and that Settings section (screen acceptance on a Mac). Agent time 10–14 h.
- [ ] M4 [Stage 2] CLI contract v1 — Done when: `j=$(git show origin/main:src-tauri/core/tests/fixtures/cli-golden/list.json) && jq -e '.schema == 1' <<<"$j" >/dev/null && git cat-file -e origin/main:docs/schema/list.schema.json && git grep -q 'fn unknown_subcommand_exits_nonzero' origin/main -- src-tauri`
    - Scope, per the answers to questions 9 and 10 (v1 is set in this milestone; JSON status values are frozen as they are now). First step: list whether each command's output is an object, an array, NDJSON or text. Rules: object outputs (`list`, `status`…) get a `schema` field, added only, never changed; array outputs (for example `history`, which prints a bare array today) keep their shape, with an opt-in `--envelope` that prints `{schema, items}`; NDJSON (`watch`) already has `schema` on every line. M13's `activity` already carries `schema: 1`; this milestone adds its schema file.
    - Scope (continued): `c9watch schema <command>` prints the field definitions; `stop` also accepts `provider:id` as an address, with the same set of stoppable sessions (today only Claude Code sessions can be stopped); unknown subcommands report an error and exit non-zero (today the GUI build opens the app and scripts hang).
    - Acceptance: every promised output has a schema file, and the goldens are validated against it; `c9watch schema <command>` is run once for every command; all 5 providers have a `list` golden; existing script patterns (for example `history | jq '.[]'`) do not break; `stop` is tested with both the old PID and the new `provider:id`, including the cases it should refuse (not Claude Code, PID reused); "unknown subcommand" is checked with a unit test of the entry point, without opening the app; the docs keep only one set of status names (remove `NeedsPermission`).
    - Show the owner: `docs/cli-contract.md` and an example script written with `wait`. Agent time 14–18 h.
- [ ] M7 [Stage 2] Provider adapter contract — Done when: `(for f in src-tauri/core/src/session/enrichment.rs src-tauri/core/src/session/conversation.rs src-tauri/src/polling.rs; do git cat-file -e origin/main:$f || exit 1; done) && git cat-file -e origin/main:docs/adding-a-provider.md && n=$(git grep -c 'SessionProvider::' origin/main -- src-tauri/core/src/session/enrichment.rs src-tauri/core/src/session/conversation.rs src-tauri/src/polling.rs | awk -F: '{s+=$NF} END {print s+0}') && test "${n:-99}" -le 10`
    - Scope: one trait plus a capability declaration (can it jump back, stop, rename; does it have a waiting signal, subagents, cost, history, activity; does its data come from files or a database) plus a registry. Each provider's branches move into its own adapter. When this file was written these 3 files had 71 lines containing `SessionProvider::` (38 + 19 + 14). Also write a "How to add a provider" page (the answer to question 18). Also move M13's activity extraction for both providers into the adapters.
    - Acceptance: the M3 corpus tests, the M4 goldens and the M13 `activity` goldens all pass before and after the refactor, with no golden file changed; one test registers a fake provider, touching only the adapter folder and the registry. This check requires the 3 files to still exist; if the refactor renames or moves them, change this check's paths in the same PR and record it in the decision log, and the reviewer counts lines across all of `src-tauri/` outside the adapter folder instead.
    - Show the owner: `c9watch list` on the same corpus before and after the refactor, with an empty diff; plus that docs page. Agent time 24–36 h, plus 8–12 h to move M13. The largest item in the whole roadmap.
- [ ] M8 [Stage 3] OpenCode with no setup (promoted to full support) — Done when: `t=$(git show origin/main:docs/accuracy-matrix.md) && grep -q -E '^\| OpenCode .*✅ Working' <<<"$t" && git cat-file -e origin/main:src-tauri/core/tests/fixtures/cli-golden/list-opencode.json`
    - Scope, per the answer to question 6 (read the local database directly, no setup, promote to full support). Rewrite OpenCode on the new contract: open the local database read-only; add an OpenCode row to the accuracy table. The accuracy table doc is compared by the tests in `accuracy_matrix.rs`, so a new row always has matching tests.
    - Acceptance: in an isolated environment with no server URL set, using a database corpus record, the scan entry point finds the given session with the right status, and the same session appears in Monitor; when OpenCode has locked the database or its schema is unknown, it goes through M2's "cannot be read".
    - Show the owner: open OpenCode and it appears in Monitor with no setup (screen acceptance on a Mac). Agent time 10–14 h.
- [ ] M9 [Stage 3] Add a 6th harness on the new contract — Done when: `j=$(git show origin/main:src-tauri/core/tests/fixtures/cli-golden/list-copilot.json) && jq -e '(.sessions | length) >= 1 and all(.sessions[]; .provider == "copilot" and (.status | type == "string"))' <<<"$j" >/dev/null && t=$(git show origin/main:docs/accuracy-matrix.md) && grep -q -E '^\| (GitHub )?Copilot' <<<"$t"`
    - Scope, per the answer to question 5: GitHub Copilot CLI. First step: reread the official Copilot CLI docs to confirm where its records are and which hook events it has. At planning time this part came from secondhand notes and was not reread; if it does not match the docs, stop and ask the owner.
    - Acceptance: the PR that adds this provider changes at most 12 files (`gh pr view <PR> --json files --jq '.files | length'`); version-tagged corpus records are in the M3 folder; every cell of the accuracy table has a test or says plainly that it does not apply.
    - Show the owner: open Copilot CLI and the session appears in Monitor (screen acceptance on a Mac). Agent time 12–18 h.
- [ ] M5 [Stage 3] The CLI works once installed — Done when: `k=$(gh api repos/minchenlee/homebrew-tap/contents/Casks/c9watch.rb --jq .content) && d=$(base64 -d <<<"$k") && grep -q -E '^[[:space:]]*binary "' <<<"$d" && (for a in claude-code codex cursor pi; do git cat-file -e origin/main:docs/agent-guides/$a.md || exit 1; done)`
    - Scope: after a brew install, `c9watch` is on PATH right away (today the cask only has `app`, and the symlink is manual); one usage guide each for Claude Code, Codex, Cursor and Pi (today only Claude Code has a skill). The Linux arm64 CLI has been published since v0.12.0; this milestone only adds one real install check on arm64 Linux (the answer to question 11).
    - Acceptance: in a clean environment, after `brew install --cask` of the candidate cask, `command -v c9watch` prints a path; on arm64 Linux, install with `install-cli.sh` and run `c9watch list` (CI's arm runner or a container); every example command in the 4 guides has been run once as written.
    - Note: changing the homebrew tap is an outward-facing action (hard stop); the owner does it, or it is done after the owner agrees. The `brew` acceptance is done on a Mac. This check needs `gh`. Agent time 5–7 h.
- [ ] M6 [Stage 3] The macOS widget in the released app; finish #154 and #152 — Done when: `X="${APP:-/Applications/c9watch.app}/Contents/PlugIns/c9watch-widget.appex"; test -d "$X" && s=$(codesign -dvv "$X" 2>&1) && grep -q 'Authority=Developer ID Application' <<<"$s" && e=$(codesign -d --entitlements - "$X" 2>/dev/null) && grep -q 'application-groups' <<<"$e"`
    - Scope, per the answers to questions 12 and 16. Widget: signing, the app group name, CI packaging. Try signing once in CI first; stop and ask the owner when it touches the Apple Developer account. This check only reads signing information and does not run the app; it runs on a Mac, and a candidate build is checked with `APP=<path>`.
    - Scope (continued): #154 (jump to the right tmux / Herdr pane; Ghostty only when it is the only tab) and #152 (recording mode) both conflicted with main when this file was written; update the branches first, then verify again. #154 does not solve #56: Warp, kitty and WezTerm still only reach the app. #152 only filters Monitor, the tray, notifications and the CLI, not History, Cost or Memory.
    - Acceptance: the widget is in the app produced by the release workflow, its signature is valid (`codesign --verify --strict` and `spctl -a`), the app and the widget share the same app group, and it shows data from a known snapshot; the owner completes the manual verification table for #154 (opens windows, about 15 minutes); for #152, check one by one that Monitor, the tray, notifications and the CLI filter, and the docs say plainly that History, Cost and Memory do not.
    - Note: all of this milestone needs a Mac, and part of it needs the owner. Sessions without macOS skip it. Agent time 6–10 h (widget) + 8–12 h (the two PRs, including resolving conflicts).
- [ ] M10 [Stage 4] A general report entry point (opt-in) — Done when: `t=$(git show origin/main:docs/accuracy-matrix.md) && grep -q -E '^\| Codex \(hook\) .*✅ NeedsAttention' <<<"$t" && grep -q -E '^\| Grok Build 1\.x \(hook\) .*✅ NeedsAttention' <<<"$t" && git grep -q 'fn unregistered_source_reports_end_to_end' origin/main -- src-tauri/core && git grep -q 'fn the_codex_installer_runs_only_on_its_command_and_is_removable' origin/main -- src-tauri/tests && git grep -q '"origin": "captured"' origin/main -- src-tauri/core/tests/fixtures/hook-events` (changed on 2026-12-04: removed the `Cursor (hook)` cell, added the install command's test and a set of really captured events; the reason is in the decisions file under `## M10`) ⏸ Blocked on Grok Build: real Codex 0.174.0 events were captured and replayed (`captured-2026-12-04`), but Grok Build has not been captured yet (it is not installed on the capture Mac), so its adapter, replay, hook row and check do not exist yet. Also not done, but not blocking: baseline images for two new visual tests (macOS workflow), the Swift widget change not compiled on macOS, and new screen text waiting for the owner's approval (same as "Still unmet" under `## M10` in the decisions file)
    - Scope, per the answer to question 3 (the user chooses to install it; it only reports status and never answers; no install stays the default). `c9watch report`: a harness hook reports "waiting for approval / done / ended" with a one-line command. Codex first; the second is Grok Build (the owner decided on 2026-12-04 that it replaces Cursor), connected after real Grok Build hook events are captured on the owner's Mac, at which point its hook row is added to the accuracy table and to this check. Codex also has an opt-in install command `c9watch report --install codex` (writes `~/.codex/hooks.json` only when the user runs it; supports `--uninstall` and `--dry-run`). Today's gaps: Codex's escalated-permission commands rely on a 35-second guess, and unmarked approvals (for example `apply_patch` writing outside the writable area) are invisible; Cursor's waiting is not visible at all. (Codex's `request_user_input` and `request_permissions` are already real-time today.)
    - Acceptance: replay real hook events (Codex; Grok Build once its events are captured) through `report` to the same session's status: it enters waiting, leaves waiting after approval, and ordinary tool events are not misreported. Also a source with no adapter appears in `list` through `report` alone: it has an identity, its status updates, and it disappears when it ends or expires. The two no-install cells of the accuracy table (⚠️, ❌) stay as they are, with hook rows added separately.
    - Show the owner: Codex with the hook installed asks for approval and c9watch shows it right away. Agent time 16–22 h.
- [ ] M11 [Stage 4] Alert rules — Done when: `d=$(git show origin/main:docs/cli-events.md) && grep -q '"event":"alert"' <<<"$d" && git grep -q 'fn alert_rules_replay' origin/main -- src-tauri/core`
    - Scope, per the answer to question 2 (view, notify, jump back, stop, plus alert rules; no answering permissions). 4 rules, each can be turned off: working but no new record for N minutes, waiting for the user for more than N minutes, a single session's cost over a set amount, and ending with an error. They use the existing notifications, and `watch` gets a new `alert` event. First step: list each rule's data source and the providers it supports (today cost exists only for Claude Code, Codex and Pi; the "ended with an error" signal has not been investigated). Providers with no data say plainly "not applicable".
    - Acceptance: replay the 4 rules with a fake clock and check each one: it fires, it does not fire when turned off, repeated polling does not send it twice, and the event matches the schema; the notification entry point receives it.
    - Show the owner: the alert rules section in Settings and one real notification (on a Mac). Agent time 12–16 h.
- [ ] M12 [Stage 4] Relationship tree: `c9watch tree` — Done when: `j=$(git show origin/main:src-tauri/core/tests/fixtures/cli-golden/tree.json) && jq -e '.schema == 1 and (.roots | length) >= 1 and any(.roots[]; (.children // []) | length >= 1)' <<<"$j" >/dev/null`
    - Scope: combine subagents, agent-team teammates and Codex threads into one tree. Monitor can show it as a tree; `wait --children` waits until a whole tree is done. The fields all exist today (`parentThreadId`, `rootSessionId`, `teammate`); they are just not combined.
    - Acceptance: fixed data with one subagent, one teammate and one Codex thread, where the CLI and Monitor show the same parent-child relations; `wait --children` keeps waiting while a child is still working.
    - Show the owner: Monitor's tree view (screen acceptance on a Mac). Agent time 10–14 h.
- [ ] M15 [Stage 5] v1.0: a stability promise — Done when: `n=$(gh release view v1.0.0 -R minchenlee/c9watch --json assets --jq '.assets | length') && test "${n:-0}" -ge 1`
    - Entry conditions (checked one by one by a reviewer before the release and written into the acceptance report): (1) every provider listed as fully supported in the compatibility table is "verified"; (2) 30 days in a row with no new "wrong status" issue (`gh issue list -R minchenlee/c9watch --state all --limit 200 --search "created:>=<date>"`, sorted by hand); (3) no breaking change in `docs/schema/` within two months (`git log --since="2 months ago" -- docs/schema/`).
    - This check passes only after the release. Releasing is a hard stop and the owner's decision. Agent time 6–8 h, plus 30 days of waiting.

## Decided in advance

<!-- The owner answered these 19 questions on 2026-12-04. Only the questions and the decisions are kept here. -->

1. **Order of the main themes**
   - Decision: C — tracking first (activity timeline, long-term history).
   - Effect: the milestone order becomes M1 → M3 → M13 → M14 → M2 → M4 → M7 → the rest. Cost: version alerts (M2) come later; M13's code has to be moved once more in M7 (an estimated extra 8–12 h).

2. **How far "supervising" goes**
   - Decision: B — view, notify, jump back, stop (scope unchanged), plus "alert rules" (stuck, waiting too long, spending too much, ending with an error). No answering permissions.

3. **A general report entry point (opt-in hooks)**
   - Decision: B — build a general c9watch report. The user chooses to install it. It only reports status and never answers. No install stays the default.

4. **How deep the version check goes**
   - Decision: A — compare version numbers daily, and rerun the tests on the corpus. Free.

5. **The next harness to support**
   - Decision: A — GitHub Copilot CLI.

6. **Whether to promote OpenCode to full support**
   - Decision: A — read the local database directly instead, with no setup, and promote it to full support.

7. **Tracking: whether c9watch stores its own data**
   - Decision: B — keep only an index and summaries long term, not conversation content: each session's title, project, time, cost, which files changed, and how many commands ran.

8. **Tracking: deep or broad**
   - Decision: A — deep: each session's activity timeline, how long it waited for the user, and what it cost. Claude Code and Codex first. Do not compete on how many agents the history browser supports.

9. **When the CLI contract is set**
   - Decision: A — set the v1 contract in M4: outputs carry a version number and machine-readable field definitions. Breaking changes bump the version number, and old fields stay for at least 2 minor versions.

10. **Status names**
   - Decision: A — freeze the JSON values as they are now, and only remove the outdated NeedsPermission from the docs. Screen wording is handled separately, not in this roadmap.

11. **Platforms**
   - Decision: A — keep things as they are: the desktop app is macOS only, the CLI is macOS and Linux. Only add one real install check on arm64 Linux. Windows waits until there is a contributor.

12. **When the macOS widget goes public**
   - Decision: A — schedule it in M6. Try signing once in CI first. When it needs something done on the Apple Developer website, stop and ask the owner.

13. **Release cadence and version numbers**
   - Decision: B — release only when a stage is done.
   - Effect: one checkpoint per stage, 5 in total. The first release is still v0.13.0, released only when all of stage 1 is done; it also includes the unreleased commits on main. Later version numbers are decided at release time.

14. **Agents that are not local**
   - Decision: A — local only until v1.0.

15. **The 3 old mobile / web issues**
   - Decision: A — keep the feature but do not invest in it. Close the 3 issues, each with a one-sentence explanation.
   - Effect: #11, #15 and #16 are closed, each with a one-sentence explanation. This is an outward-facing action that is in no milestone; the owner sees the comment text first, and the owner sends it or it is sent after the owner agrees.

16. **Two unmerged PRs: #152, #154**
   - Decision: A — #154 is finished in M6 (the "jump back" part of supervising). #152 is updated and merged.

17. **How results are measured**
   - Decision: A — public numbers only, plus the maintainer's own usage log (once a week, "how many times c9watch was wrong this week").

18. **Whether others can add providers**
   - Decision: A — once the adapter contract is done, write a "How to add a provider" page and accept PRs.

19. **The one-sentence public positioning**
   - Decision: A — keep the current first sentence of the README. After the adapter contract (M7) is done, rewrite it from the "verified harness list". Do not say "any harness". The owner decides the wording.

## Allowed without asking

<!-- Proposal; the owner has not confirmed it item by item. Things an agent may decide by itself, and that can be reverted. -->

- Bug fixes, refactors, tests, corpus, internal docs. Opening branches and PRs.
- Package choices within the tech stack (free, needing no account), file structure, internal naming, the internal design of the adapter contract.
- CLI: adding new fields and new commands (add only, never change).
- Corpus: only records with private content removed. Paths, prompts and file contents replaced with fake data.
- Drafts of docs and interface text. UI drafts go to the owner at the checkpoint.
- Anything not written here: pick a revertible approach, record it in the decision log, and keep going.

## Hard stops

<!-- Proposal; the owner has not confirmed it item by item. Stop and ask the owner when you hit one. -->

- Releasing: pushing tags, publishing GitHub releases, changing the homebrew tap.
- Pushing to main directly.
- Spending money; calling paid APIs with no daily cap; putting keys into CI; anything on the Apple Developer account.
- Outward-facing: posting, sending email, publishing pages, opening, replying to or closing issues on GitHub, commenting to outside contributors on PRs.
- Deleting data that cannot be rebuilt.
- Keys, permissions, accounts.
- Changing a direction or scope the owner agreed to, including: bringing back "answering permissions", "messaging" or "spawn"; UI rearrangement; changing the status wording on screen; changing the default interface.
- Changing the user's harness config files automatically at install time. Hooks are always installed by the user's own choice.
- c9watch keeping conversation content long term (beyond the answer to question 7). The existing Codex speed-up cache (`~/.codex/c9watch-archive-cache.json`) does not count, but its content must not grow.
- Breaking changes after CLI contract v1 is set.
- Adding telemetry.

## Why this order

**Stage 1 "Foundations and tracking": M1, M3, M13, M14 (about 43–62 h). Release v0.13.0 when done.**
- M1 Docs and CLI help match the current state: the cheapest, and every item is a case of "what it says differs from what it does".
- M3 Regression corpus and daily version check: with a corpus, M13's timeline and the later adapter refactor (M7) have something to replay.
- M13 Activity timeline: the literal meaning of "tracking what agents do". Question 1 chose tracking first, so it moves up here.
- M14 Still findable past the retention period: M13's summaries have to exist first, so there is something to keep.

**Stage 2 "Tell the truth, set the contract, change the architecture": M2, M4, M7 (about 56–80 h).**
- M2 Harness health check: the first condition of the goal. The accuracy table verifies Pi 0.87.1, Pi is already at 1.3.0, and nothing tells the user.
- M4 CLI contract v1: it has to be frozen before refactoring the adapters and adding new providers, so the output before and after the refactor can be compared word for word.
- M7 Provider adapter contract: adding a provider used to touch 26–70 files and 2,277–6,952 lines. Without changing the architecture, "connecting a new harness" is a month of work every time.

**Stage 3 "Easy to connect, easy to install": M8, M9, M5, M6 (about 41–61 h).**
- M8 OpenCode with no setup: validate the contract with a harness that is already half supported, which is less risky than adding a new one directly.
- M9 Add a 6th harness on the new contract: this is the proof of "connecting a new harness", told in numbers (how many files changed).
- M5 The CLI works once installed: the first step of "easy for agents" is that agents can find the command.
- M6 The macOS widget in the released app, finish #154 and #152: "easy for people" work that is already 90% done. M5, M6 and M7 do not depend on each other; a session with a Mac can do them early.

**Stage 4 "Supervising": M10, M11, M12 (about 38–52 h).**
- M10 A general report entry point: harness file formats are internal and change; hooks are each vendor's documented interface. Walk on two legs: reading files with no install, plus opt-in hooks.
- M11 Alert rules: "supervising" today has only two notifications, "waiting for you" and "reply ready". Being stuck and overspending are the two other most common ways things go wrong.
- M12 Relationship tree: once agents launch agents, "who launched whom" is needed to understand what is going on.

**Stage 5 "Dependable" (v1.0): M15 (about 6–8 h, plus 30 days of waiting).**
- M15: 1.0 means others can depend on it. The conditions are all measurable.

The 5 ordering rules:
1. Tracking first (the answer to question 1): M13 and M14 before M2.
2. Corpus first, then features that will be refactored: M3 before M13 and M7.
3. Set the contract before touching the architecture: M4 before M7.
4. Validate the new architecture with something already half supported: M8 before M9.
5. Supervising features come after the adapters: M10–M12 all use "each provider declares its capabilities".

Total (estimated, not measured): about 180–260 hours of agent time. Owner: 5 stage acceptances; plus about 15 minutes of manual verification for #154 in M6, and about 20 minutes if widget signing needs the Apple Developer website.

## What we will not do

- No "answering permissions", messaging, spawn or orchestration (decided in #250; reconfirmed by question 2).
- No MCP server. The agent interface is the CLI only.
- No plugin system (#252 removed it; question 18).
- No competing on "how many agents the history browser supports" (tools already support 50+; question 8).
- No cloud sessions or multi-machine aggregation (until v1.0; question 14).
- No Windows version and no Linux desktop app (question 11).
- No investment in mobile / web (question 15).
- No launcher, worktree management or terminal multiplexing.
- No UI rearrangement and no new look (not in this roadmap).
- No OTel receiver and no ACP client. OTel has no real-time "waiting for you" signal. ACP is for "sessions I started", and cannot watch sessions others started (official docs read on 2026-12-04).
- No long-term storage of conversation content and no telemetry (questions 7 and 17). The existing Codex speed-up cache stays as it is.

## Risks

| Risk | Effect | Response |
|---|---|---|
| A harness moves session data to the cloud, encrypts it, or changes the format | Reading files stops working | M2 lets c9watch say "cannot be read"; M10 adds a documented hook entry point |
| A harness is renamed or replaced by a new generation | Provider names and detection rules go stale | Keep names and rules in data files, not hard-coded; the daily version check |
| Version alerts (M2) come after tracking | During stage 1, a harness update that breaks detection still goes unnoticed | M3's daily version comparison ships first; M2 is the first item of stage 2 |
| M13 is built before the adapter contract | Activity extraction has to be moved once more in M7 | Each provider's extraction stays in its own provider module; M7 is guarded by M13's goldens |
| Harnesses build good multi-session views of their own | People who use only one harness do not need c9watch | Hold on to 3 things: cross-harness, a CLI for agents, a public accuracy table |
| Hook-based tools in the same space reach cross-harness plus answering first | The "needs you" part loses out | Do not compete on answering. Compete on no install, accuracy and the activity timeline |
| The adapter refactor (M7) breaks status detection | Accuracy regresses | Only start once the corpus (M3) and contract goldens (M4) exist |
| One person maintaining 6 or more providers | Cannot keep up with updates | Automate the version check; accept outside provider PRs; do not chase breadth |
| Every release needs the owner's approval | The pace depends on the owner | One checkpoint per stage, with a one-page report |
| Estimates are not measured | The schedule will slip | Update this file with actual hours at the end of each stage |

## How results are measured

| Sub-goal | Metric | When this file was written | Target |
|---|---|---|---|
| Keep up with updates | Number of "unverified" providers in `doctor`; days behind | No such number | ≤ 1; each ≤ 14 days |
| Keep up with updates | Whether "uncertain" is shown when something cannot be read | No such state | All 3 cases have replay tests (M2) |
| Connect new harnesses | Files changed to add a provider | 26–70 files | ≤ 12 files |
| Viewing | Accuracy table (5 source rows × 6 cases = 30 cells; Claude Code has 2 rows; no OpenCode row) | ✅ 26, ⚠️ 1, ❌ 1, not applicable 2 (the 2 not-applicable cells have no tests) | No-install rows: no regression, add an OpenCode row. Rows with a hook installed (new): all ✅. The no-install ⚠️ and ❌ do not go away because of hooks; list them separately |
| Supervising | New "wrong status" issues per month | 5 of 14 issues are of this kind | 0 for 30 days in a row |
| Tracking | Providers with an activity timeline | 0 (count summary: 1, Claude Code) | ≥ 2 |
| Tracking | Data still findable after the source is deleted | None | Index and activity summaries (question 7) |
| Easy for people | Steps from install to seeing the first session | 2 (install, open); the widget has to be built by hand | 2; widget built in |
| Easy for agents | Breaking CLI changes; whether unknown subcommands exit non-zero | No contract; opens the app | 0; exits non-zero |
| People and agents can really do it (no telemetry) | At the end of each stage, run 3 fixed tasks and record them: (1) a person finds the right session from a notification; (2) an agent that has never seen c9watch does `list` → `wait` from the docs alone; (3) a person and an agent each look at an "uncertain" session and can tell c9watch is not sure (after M2) | No records | All 3 tasks succeed; record the reason when one fails |
| People want to use it | Stars, downloads per release in 30 days, outside PRs | 139 stars; v0.11.1 downloaded 602 times in total | Observe only, no target (question 17) |
