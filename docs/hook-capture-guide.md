# Capturing real hook events for the `report` replay tests

The M10 acceptance asks for replays of **real** hook events from Codex and
a second harness. The second harness is now Grok Build, which replaces
Cursor (owner decision, 2026-12-04). c9watch has a Grok Build adapter in
preview (provider `grokBuild`, `report --from grok`), written from the
open-source CLI.
Codex is done: the owner captured Codex CLI 0.174.0 on a Mac
(`src-tauri/core/tests/fixtures/hook-events/captured-2026-12-04/`), and the
tests replay those files; the hand-written Codex cases were removed. Grok
Build 1.x was captured on 2026-12-18 from the open-source CLI built from
source (1.0.45) and run against a stub model in a Linux container
(`src-tauri/core/tests/fixtures/hook-events/captured-grok-build-1.0.45/`:
ask mode, a declined, an unprompted and an approved call); auto mode,
subagents and the closed 2.x were not captured. Whether that capture meets
the acceptance item is the owner's call. The hand-written cases left are Cursor's, in
`src-tauri/core/tests/fixtures/hook-events/synthetic-from-docs/`, and Grok
Build's, in `src-tauri/core/tests/fixtures/hook-events/synthetic-grok-build/`
(labelled synthetic; they do not count for the acceptance).

This guide is for a Mac with Codex installed. Section 3 (Cursor) is kept for
reference only; for Grok Build, capture the same way: its terminal UI reads
hooks from `~/.grok/hooks/*.json` in the same shape as Codex's, with
Claude Code-style event names (<https://docs.grok.com/build/features/hooks>,
read 2026-12-04). Its hook guide in the open-source CLI says a
`Notification` of type `permission_prompt` fires when a permission prompt
is shown; note whether it arrives, with which session id when a subagent
asks, and which permission mode the session ran in (capture once in Ask
mode and once in Auto mode). The capture steps for Grok Build's own files
are in `src-tauri/core/tests/corpus/README.md`. Codex takes about 20
minutes.

To install the Codex hooks that `report` needs (not the capture hook below),
`c9watch report --install codex` is enough; see [report.md](report.md). Nothing here changes c9watch; the capture hook only writes files in
your home folder.

## 1. A capture hook

Save as `~/c9watch-hook-capture/capture.sh` and `chmod +x` it:

```sh
#!/bin/sh
# Usage: capture.sh codex|cursor
# Appends the hook payload from stdin as one JSON line, and the time it
# arrived (ms) as one line of a matching .times file. Prints nothing, so the
# hook makes no decision.
dir="$HOME/c9watch-hook-capture"
mkdir -p "$dir"
/usr/bin/python3 -c '
import json, sys, time
payload = json.load(sys.stdin)
with open(sys.argv[1] + ".jsonl", "a") as f:
    f.write(json.dumps(payload, separators=(",", ":")) + "\n")
with open(sys.argv[1] + ".times", "a") as f:
    f.write("%d %s\n" % (time.time() * 1000, payload.get("hook_event_name", "")))
' "$dir/$1"
exit 0
```

## 2. Codex

1. Note the version: `codex --version`.
2. Add `~/c9watch-hook-capture/capture.sh codex` as a hook for **every**
   event in <https://learn.chatgpt.com/docs/hooks>: `SessionStart`,
   `SessionEnd`, `SubagentStart`, `SubagentStop`, `PreToolUse`,
   `PermissionRequest`, `PostToolUse`, `PreModelRequest`,
   `PostModelRequest`, `PreCompact`, `PostCompact`, `UserPromptSubmit`,
   `Stop`, `Interrupt` (same shape as in [report.md](report.md), not
   `async`). Approve them in `/hooks`.
3. Run each scenario in a fresh session in a scratch folder, then quit Codex
   and rename the capture file to the scenario name
   (`mv codex.jsonl codex-approved.jsonl`, same for `.times`):
   - **approved**: default sandbox; ask for a command that needs escalation
     (for example writing outside the folder). Wait 10 s at the prompt, then
     approve.
   - **denied**: the same, then deny.
   - **apply-patch**: ask it to edit a file outside the writable folders, so
     the patch asks for approval. Wait 10 s, approve.
   - **no-approval**: ask it to list files and read one (no prompt).
   - **interrupt** (optional): interrupt a turn with Esc while it waits for
     approval.
   - **subagent** (optional): a prompt that spawns a subagent.
   - **memories** (optional): with memories enabled and the capture hook
     on, let Codex start its background memory session, and keep its
     events in a separate file. c9watch does not filter these sessions
     today because no captured field marks every one of their events.

   Rules c9watch follows today without a capture (tested only on captured
   lines put together in a new order). A capture of each would test them
   directly; each needs a subagent waiting at its approval prompt first:
   - **interrupt while a subagent waits**: press Esc in the parent (not at
     the subagent's prompt); note what arrives, and whether the subagent's
     prompt stays up.
   - **prompt while a subagent waits**: send the parent a new prompt, if
     Codex lets you.
   - **main-thread tool while a subagent waits**: let the main thread run a
     command of its own (no approval) meanwhile.
   - **two prompts at once**: a second subagent asks while the first
     waits, and the parent asks for its own approval while a subagent
     waits; note where each prompt shows in the TUI and in which order
     they are answered.
   - **a subagent of a subagent asks**: note which `session_id`,
     `transcript_path` and `agent_id` its events carry.
   - **subagent denied, never continues**: deny the subagent's prompt and
     do not send it a follow-up; wait a few minutes, then end the session.
     Note whether its rollout records a turn end, and whether
     `SubagentStop` comes.
   - **bypassPermissions / memory session**: see **memories** above; also a
     session started with `--dangerously-bypass-approvals-and-sandbox` or
     `-a never`, to see which events carry `permission_mode`.
   - **subagent-denied**: a prompt that makes a subagent run a command that
     needs approval. Wait 10 s, then deny. Note which events arrive after
     the denial, and with which `agent_id`. (Codex 0.174.0, captured in
     `captured-2026-12-04/`: the subagent's `PermissionRequest` carries
     its `agent_id`, the denial sends no event, and the wait ends at that
     subagent's next `PreModelRequest`.)
4. Check by hand, and write down for the owner: does `PermissionRequest`
   fire for each prompt, including `apply_patch`? Is the hook's
   `session_id` the same id as in the rollout file name
   (`rollout-…-<id>.jsonl` under `~/.codex/sessions`)? Does any event arrive
   between the approval and the command's end?

## 3. Cursor

1. Note the version (Cursor: About; CLI: `cursor-agent --version`).
2. Add `~/c9watch-hook-capture/capture.sh cursor` to `~/.cursor/hooks.json`
   for the events in [report.md](report.md), **and also** for
   `beforeShellExecution` and `beforeMCPExecution`, but only for this
   capture: for those two, change the script's last line to
   `echo '{"permission":"ask"}'`, so Cursor shows its normal prompt (that
   is Cursor's documented "ask" answer; do not leave it installed). Remove
   them afterwards.
3. Scenarios, in the Cursor app and in the Cursor CLI if you use it:
   - **approval**: a command Cursor asks you to approve. Wait 10 s, approve.
   - **tools-and-stop**: a turn with a command that runs without a prompt,
     a file edit, and a reply.
4. From the `.times` file, write down whether any event arrives when the
   approval prompt appears, other than `beforeShellExecution` (which runs
   before every command). This decides whether the Cursor (hook) × waiting
   gap can be closed.

## 4. Remove private content

The payloads hold prompts, commands, file contents, paths and your e-mail.
Replace them before committing, keeping the JSON shape and every field
name:

- `prompt`, `command`, `tool_input`, `tool_response`, `tool_output`,
  `output`, `text`, `last_assistant_message`, `edits`, `content`,
  `attachments`, `summary`, `description`, `task`: fake text of any length.
- `cwd`, `workspace_roots`, `transcript_path`, `file_path`,
  `agent_transcript_path`: `/Users/example/project/...`, keeping the rollout
  file name pattern `rollout-<date>T<time>-<id>.jsonl`.
- `user_email`: `user@example.com`.
- Keep `hook_event_name`, `session_id`, `conversation_id`, `turn_id`,
  `tool_name`, `tool_use_id`, `agent_id`, `agent_type`, `source`, `reason`,
  `status`, `permission_mode` as captured (ids are random, not personal).

When you are done, delete `~/c9watch-hook-capture` (and remove the capture
hooks): the raw files hold your prompts, commands and file contents.

## 5. Put them in the repository

1. Folder: `src-tauri/core/tests/fixtures/hook-events/captured-<YYYY-MM-DD>/`
   with `codex/<scenario>.jsonl` and `cursor/<scenario>.jsonl`.
2. `manifest.json` in that folder, like the synthetic one, with
   `"origin": "captured"`, and per case `harnessVersion` (from step 2.1 or
   3.1) and `expectedStatus`: one status per line, what c9watch must show
   after that event. The replay keeps the session's transcript mid-turn,
   so outside a wait the status is `Working`; `NeedsAttention` from a
   `PermissionRequest` until the event that ends the wait.
3. Run `cargo test -p c9watch-core --no-default-features --features cli hook_replay`
   from `src-tauri`. `synthetic_sets_are_labelled` checks that a folder
   named `captured-…` says `captured`.
4. Remove `synthetic-from-docs/` (or keep it as a documentation example; it
   stays labelled synthetic), and add the capture facts from steps 2.4 and
   3.4 to `docs/roadmap-2026-12-decisions.md` under M10.
