use super::*;

const T0: i64 = 1_800_000_000_000;
const CODEX_ID: &str = "019f0000-0000-7000-8000-00000000aaaa";

fn codex(dir: &Path, payload: serde_json::Value, now_ms: i64) {
    ingest(Harness::Codex, payload.to_string().as_bytes(), dir, now_ms).unwrap();
}

fn codex_event(name: &str, extra: serde_json::Value) -> serde_json::Value {
    let mut v = serde_json::json!({
        "session_id": CODEX_ID,
        "transcript_path": format!("/home/u/.codex/sessions/2026/12/04/rollout-2026-12-04T10-00-00-{CODEX_ID}.jsonl"),
        "cwd": "/home/u/project",
        "hook_event_name": name,
        "model": "m",
    });
    v.as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    v
}

fn load_one(dir: &Path, now_ms: i64) -> ReportRecord {
    let snapshot = ReportSnapshot::load(dir, now_ms);
    assert_eq!(snapshot.records.len(), 1, "{:?}", snapshot.records);
    snapshot.records[0].clone()
}

#[test]
fn codex_approval_enters_and_leaves_waiting() {
    let tmp = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
    let dir = tmp.path().join("reports");
    codex(
        &dir,
        codex_event("SessionStart", serde_json::json!({"source": "startup"})),
        T0,
    );
    codex(
        &dir,
        codex_event(
            "UserPromptSubmit",
            serde_json::json!({"prompt": "secret prompt"}),
        ),
        T0 + 1,
    );
    codex(
        &dir,
        codex_event(
            "PreToolUse",
            serde_json::json!({"tool_name": "Bash",
        "tool_use_id": "call_1", "tool_input": {"command": "secret command"}}),
        ),
        T0 + 2,
    );
    let r = load_one(&dir, T0 + 2);
    assert!(r.waits.is_empty(), "an ordinary tool event is not a wait");
    assert_eq!(r.status(), Some(SessionStatus::Working));

    codex(
        &dir,
        codex_event(
            "PermissionRequest",
            serde_json::json!({"tool_name": "Bash",
        "tool_input": {"command": "secret command", "description": null}}),
        ),
        T0 + 3,
    );
    let r = load_one(&dir, T0 + 3);
    assert_eq!(r.status(), Some(SessionStatus::NeedsAttention));
    assert_eq!(r.waits[0].tool_name.as_deref(), Some("Bash"));

    // Another tool's result does not answer the Bash approval.
    codex(
        &dir,
        codex_event(
            "PostToolUse",
            serde_json::json!({"tool_name": "apply_patch",
        "tool_use_id": "call_0", "tool_response": "secret output"}),
        ),
        T0 + 4,
    );
    assert_eq!(
        load_one(&dir, T0 + 4).status(),
        Some(SessionStatus::NeedsAttention)
    );

    codex(
        &dir,
        codex_event(
            "PostToolUse",
            serde_json::json!({"tool_name": "Bash",
        "tool_use_id": "call_1", "tool_response": "secret output"}),
        ),
        T0 + 5,
    );
    let r = load_one(&dir, T0 + 5);
    assert_eq!(r.status(), Some(SessionStatus::Working));
    assert_eq!(r.progress_ms, Some(T0 + 5));

    codex(
        &dir,
        codex_event(
            "Stop",
            serde_json::json!({"last_assistant_message": "secret reply",
        "stop_hook_active": false}),
        ),
        T0 + 6,
    );
    assert_eq!(
        load_one(&dir, T0 + 6).status(),
        Some(SessionStatus::WaitingForInput)
    );

    // Nothing from the payloads but state was stored.
    let bytes = std::fs::read(dir.join(file_name("codex", CODEX_ID))).unwrap();
    let text = String::from_utf8(bytes).unwrap();
    for secret in ["secret", "/home/u", "\"m\""] {
        assert!(!text.contains(secret), "{secret} leaked into {text}");
    }
}

/// Lines of a captured Codex 0.174.0 file (tests/fixtures/hook-events/
/// captured-2026-12-04), 1-based.
fn captured(file: &str, lines: &[usize]) -> Vec<serde_json::Value> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/hook-events/captured-2026-12-04/codex")
        .join(file);
    let text = std::fs::read_to_string(path).unwrap();
    let all: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    lines
        .iter()
        .map(|n| serde_json::from_str(all[n - 1]).unwrap())
        .collect()
}

/// A main-thread wait ends at the main thread's next model request (the
/// captured approved case: PostToolUse, then PreModelRequest, both without
/// `agent_id`), and a subagent's model request does not end it.
///
/// Recombined from captured payloads (not a captured sequence):
/// approval-approved.jsonl lines 1-6 (the
/// main thread's PermissionRequest, no `agent_id`), then the subagent's
/// PreModelRequest from subagent-denied-then-approved.jsonl line 24 moved
/// onto that session (its `session_id` and `transcript_path` set to the
/// main session, as a payload without a rollout path would be keyed). Codex
/// can run a subagent while the main thread waits; that was not captured
/// on its own. Round 3 let any model request end waits without an agent
/// id, which would have dropped this real wait; the captures show every
/// subagent PermissionRequest carries its `agent_id`, so that rule went.
#[test]
fn a_main_thread_wait_survives_a_subagents_model_request() {
    let tmp = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
    let dir = tmp.path().join("reports");
    let main = captured("approval-approved.jsonl", &[1, 2, 3, 4, 5, 6, 8]);
    for (i, payload) in main[..6].iter().enumerate() {
        codex(&dir, payload.clone(), T0 + i as i64);
    }
    let one = |now| ReportSnapshot::load(&dir, now).records[0].clone();
    assert_eq!(one(T0 + 5).status(), Some(SessionStatus::NeedsAttention));

    let mut sub = captured("subagent-denied-then-approved.jsonl", &[24]).remove(0);
    assert!(
        sub["agent_id"].is_string(),
        "the captured line is a subagent's"
    );
    sub["session_id"] = main[0]["session_id"].clone();
    sub["transcript_path"] = main[0]["transcript_path"].clone();
    codex(&dir, sub, T0 + 10);
    let r = one(T0 + 10);
    assert_eq!(r.status(), Some(SessionStatus::NeedsAttention), "{r:?}");

    // The main thread's own next model request (line 8) ends it.
    codex(&dir, main[6].clone(), T0 + 11);
    assert_eq!(one(T0 + 11).status(), Some(SessionStatus::Working));
}

const CAPTURED_PARENT: &str = "00000000-0000-7000-8000-000000000027";
const CAPTURED_CHILD: &str = "00000000-0000-7000-8000-000000000034";

/// The captured parent and subagent as a detection pass lists them: both
/// live and mid-turn, the subagent spawned by the parent.
fn captured_threads() -> HashMap<String, CodexThread> {
    HashMap::from([
        (CAPTURED_PARENT.to_string(), CodexThread::default()),
        (
            CAPTURED_CHILD.to_string(),
            CodexThread {
                parent: Some(CAPTURED_PARENT.to_string()),
                turn_ended_at_ms: None,
            },
        ),
    ])
}

/// The wait the row of `id` shows, for a test's thread map.
fn wait_of<'a>(
    reports: &'a ReportSnapshot,
    threads: &HashMap<String, CodexThread>,
    id: &str,
) -> Option<&'a ReportWait> {
    codex_wait(reports, &CodexThreads::new(threads.clone()), id).wait
}

/// Whether the row of `session` shows a reported wait.
fn row_waits(
    dir: &Path,
    now_ms: i64,
    threads: &HashMap<String, CodexThread>,
    session: &str,
) -> bool {
    wait_of(&ReportSnapshot::load(dir, now_ms), threads, session).is_some()
}

/// Feeds `payloads` (line `n` at `T0 + n`) and returns, per row, whether it
/// shows a wait after the last one: (parent, subagent).
fn rows_after(payloads: &[(usize, serde_json::Value)]) -> (bool, bool) {
    let tmp = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
    let dir = tmp.path().join("reports");
    let mut now = T0;
    for (n, payload) in payloads {
        // A second apart, past `CLEAR_SKEW_MS`.
        now = T0 + *n as i64 * 1000;
        codex(&dir, payload.clone(), now);
    }
    let threads = captured_threads();
    (
        row_waits(&dir, now, &threads, CAPTURED_PARENT),
        row_waits(&dir, now, &threads, CAPTURED_CHILD),
    )
}

/// Lines (1-based) of subagent-denied-then-approved.jsonl after which the
/// row of `session` shows a wait, feeding `lines` in order.
fn waits_after_each(lines: &[usize], session: &str) -> Vec<usize> {
    let tmp = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
    let dir = tmp.path().join("reports");
    let threads = captured_threads();
    let all = captured("subagent-denied-then-approved.jsonl", lines);
    let mut out = Vec::new();
    for (payload, n) in all.into_iter().zip(lines) {
        codex(&dir, payload, T0 + *n as i64);
        if row_waits(&dir, T0 + *n as i64, &threads, session) {
            out.push(*n);
        }
    }
    out
}

/// The subagent lines before its first prompt is answered (1-14), as
/// `(line, payload)` for [`rows_after`].
fn subagent_waiting() -> Vec<(usize, serde_json::Value)> {
    let lines: Vec<usize> = (1..=14).collect();
    lines
        .iter()
        .copied()
        .zip(captured("subagent-denied-then-approved.jsonl", &lines))
        .collect()
}

/// A main-thread payload of another captured file, moved onto the captured
/// parent (its `session_id` and `transcript_path`), as line `n`.
fn on_parent(file: &str, line: usize, n: usize) -> (usize, serde_json::Value) {
    let parent = captured("subagent-denied-then-approved.jsonl", &[1]).remove(0);
    let mut payload = captured(file, &[line]).remove(0);
    assert!(payload.get("agent_id").is_none(), "a main-thread line");
    payload["session_id"] = parent["session_id"].clone();
    payload["transcript_path"] = parent["transcript_path"].clone();
    (n, payload)
}

/// The subagent case as captured (Codex 0.174.0), every line in order: its
/// PermissionRequest carries `agent_id` and names its own rollout, so the
/// wait is on the subagent's record and shows on the subagent's row only;
/// the parent's row never shows it. The parent's own model requests and its
/// Stop (line 46, before the approval) leave it; only the subagent's next
/// PreModelRequest ends it (line 24 after the silent denial, line 47 after
/// the approval).
#[test]
fn a_captured_subagent_wait_ends_only_at_its_own_model_request() {
    let every: Vec<usize> = (1..=52).collect();
    let mut want: Vec<usize> = (14..=23).collect();
    want.extend(30..=46);
    assert_eq!(waits_after_each(&every, CAPTURED_CHILD), want);
    assert!(waits_after_each(&every, CAPTURED_PARENT).is_empty());
}

/// Each event writes one record: the subagent's wait is on its own record
/// only, never copied to the parent's file, so no failed second write can
/// leave it on one side.
#[test]
fn a_subagents_wait_is_written_to_its_own_record_only() {
    let tmp = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
    let dir = tmp.path().join("reports");
    for (n, payload) in subagent_waiting() {
        codex(&dir, payload, T0 + n as i64);
    }
    let snapshot = ReportSnapshot::load(&dir, T0 + 14);
    let waits = |id: &str| {
        snapshot
            .records
            .iter()
            .find(|r| r.session_id == id)
            .map(|r| r.waits.len())
    };
    assert_eq!(waits(CAPTURED_CHILD), Some(1));
    assert_eq!(waits(CAPTURED_PARENT), Some(0));
}

/// Recombined from captured lines (not a captured sequence): a subagent
/// that stops (SubagentStop, keyed to the parent, naming the subagent's
/// rollout in `agent_transcript_path`) ends its wait. The
/// subagent file up to its first PermissionRequest (line 14), then its
/// SubagentStop (line 52), as when a subagent is closed after a silent
/// denial and never continues.
#[test]
fn recombined_a_subagents_stop_ends_its_wait() {
    let mut lines: Vec<usize> = (1..=14).collect();
    lines.push(52);
    assert!(waits_after_each(&lines, CAPTURED_PARENT).is_empty());
    assert_eq!(waits_after_each(&lines, CAPTURED_CHILD), [14]);
}

/// Recombined from captured lines: the subagent's own PostToolUse (line 48)
/// right after its PermissionRequest (line 14) ends its wait, without a
/// model request in between.
#[test]
fn recombined_a_subagents_tool_result_ends_its_wait() {
    let mut payloads = subagent_waiting();
    payloads.push((
        48,
        captured("subagent-denied-then-approved.jsonl", &[48]).remove(0),
    ));
    assert_eq!(rows_after(&payloads), (false, false));
}

/// Recombined from captured lines: while the subagent waits (lines 1-14),
/// the main thread runs a Bash command of its own with no prompt
/// (approval-approved.jsonl lines 5 and 7, PreToolUse and PostToolUse, moved
/// onto the parent). The main thread's PostToolUse has no `agent_id` and
/// must not end the subagent's Bash wait.
#[test]
fn recombined_a_main_thread_tool_result_leaves_a_subagents_wait() {
    let mut payloads = subagent_waiting();
    payloads.push(on_parent("approval-approved.jsonl", 5, 15));
    payloads.push(on_parent("approval-approved.jsonl", 7, 16));
    assert_eq!(rows_after(&payloads), (false, true));
}

/// Recombined from captured lines: one record holding a main-thread wait
/// and a subagent's (a subagent payload with no rollout path is keyed to its
/// `session_id`, the parent's). The main thread's PostToolUse for the same
/// tool ends only the main thread's wait; the subagent's own ends its own.
#[test]
fn recombined_a_tool_result_ends_only_a_wait_of_the_same_agent() {
    let tmp = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
    let dir = tmp.path().join("reports");
    let (_, main_ask) = on_parent("approval-approved.jsonl", 6, 1);
    let (_, main_done) = on_parent("approval-approved.jsonl", 7, 3);
    let mut sub = captured("subagent-denied-then-approved.jsonl", &[14, 48]);
    for payload in &mut sub {
        payload.as_object_mut().unwrap().remove("transcript_path");
    }
    let parent_waits = |now| {
        ReportSnapshot::load(&dir, now)
            .for_session(SessionProvider::Codex, CAPTURED_PARENT)
            .unwrap()
            .waits
            .clone()
    };
    // The subagent asks first, so its wait is the first with that tool name.
    codex(&dir, sub[0].clone(), T0 + 1);
    codex(&dir, main_ask, T0 + 2);
    assert_eq!(parent_waits(T0 + 2).len(), 2);
    codex(&dir, main_done, T0 + 3);
    let left = parent_waits(T0 + 3);
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].agent_id.as_deref(), Some(CAPTURED_CHILD));
    codex(&dir, sub[1].clone(), T0 + 4);
    assert!(parent_waits(T0 + 4).is_empty());
}

/// Recombined from captured lines: the main thread and the subagent both
/// wait on Bash (approval-approved.jsonl line 6 moved onto the parent);
/// the main thread's PostToolUse (line 7) ends only the main thread's wait.
#[test]
fn recombined_a_main_thread_tool_result_ends_only_its_own_wait() {
    let mut payloads = subagent_waiting();
    payloads.push(on_parent("approval-approved.jsonl", 6, 15));
    payloads.push(on_parent("approval-approved.jsonl", 7, 16));
    let tmp = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
    let dir = tmp.path().join("reports");
    for (n, payload) in &payloads {
        codex(&dir, payload.clone(), T0 + *n as i64);
    }
    let snapshot = ReportSnapshot::load(&dir, T0 + 16);
    let threads = captured_threads();
    assert!(wait_of(&snapshot, &threads, CAPTURED_PARENT).is_none());
    let child = wait_of(&snapshot, &threads, CAPTURED_CHILD).unwrap();
    assert_eq!(child.agent_id.as_deref(), Some(CAPTURED_CHILD));
    let parent_record = snapshot
        .for_session(SessionProvider::Codex, CAPTURED_PARENT)
        .unwrap();
    assert!(parent_record.waits.is_empty());
}

/// Recombined from captured lines, for what Codex does to a waiting
/// subagent when the parent gets a prompt, is interrupted, starts again or
/// ends: not captured. Rule: each ends the subagent's wait (a wait the user
/// can no longer see is never shown); Stop does not (the
/// captured parent's Stop came before the subagent's approval). A real
/// prompt hidden this way falls back to install-free detection on the
/// subagent's row (the 35 s escalation guess).
#[test]
fn recombined_the_parents_prompt_interrupt_start_or_end_ends_a_subagents_wait() {
    let enders = [
        (
            "UserPromptSubmit",
            on_parent("approval-approved.jsonl", 2, 15),
        ),
        ("Interrupt", on_parent("approval-denied.jsonl", 7, 15)),
        ("SessionStart", on_parent("approval-approved.jsonl", 1, 15)),
        ("SessionEnd", on_parent("approval-approved.jsonl", 11, 15)),
    ];
    for (name, ender) in enders {
        assert_eq!(ender.1["hook_event_name"], name);
        let mut payloads = subagent_waiting();
        payloads.push(ender);
        assert_eq!(rows_after(&payloads), (false, false), "{name}");
    }
    // Stop (captured parent line 46) leaves it.
    let mut payloads = subagent_waiting();
    payloads.push((
        46,
        captured("subagent-denied-then-approved.jsonl", &[46]).remove(0),
    ));
    assert_eq!(rows_after(&payloads), (false, true));
    // A subagent prompt that comes after the parent's interrupt shows again.
    let mut payloads = subagent_waiting();
    payloads.push(on_parent("approval-denied.jsonl", 7, 15));
    payloads.push((
        30,
        captured("subagent-denied-then-approved.jsonl", &[30]).remove(0),
    ));
    assert_eq!(rows_after(&payloads), (false, true));
}

/// A subagent's wait shows for at most [`SUBAGENT_WAIT_MAX_MS`] from when it
/// began, whatever else the parent does meanwhile (a denial inside a
/// subagent sends no event). Captured lines 1-14, then the parent keeps
/// working (its line 16, PreModelRequest, much later).
#[test]
fn a_subagents_wait_has_a_bounded_life() {
    let tmp = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
    let dir = tmp.path().join("reports");
    for (n, payload) in subagent_waiting() {
        codex(&dir, payload, T0 + n as i64);
    }
    let threads = captured_threads();
    let since = T0 + 14;
    let parent_line = captured("subagent-denied-then-approved.jsonl", &[16]).remove(0);
    codex(&dir, parent_line.clone(), since + SUBAGENT_WAIT_MAX_MS);
    assert!(row_waits(
        &dir,
        since + SUBAGENT_WAIT_MAX_MS,
        &threads,
        CAPTURED_CHILD
    ));
    codex(&dir, parent_line, since + SUBAGENT_WAIT_MAX_MS + 1);
    for row in [CAPTURED_PARENT, CAPTURED_CHILD] {
        assert!(!row_waits(
            &dir,
            since + SUBAGENT_WAIT_MAX_MS + 1,
            &threads,
            row
        ));
    }
}

/// The subagent's row while it waits, from the captured lines 1-46: the
/// parent's own turn has ended (Stop, line 46, before the approval), and
/// the subagent's wait still shows while its thread is listed and
/// mid-turn; the parent's row shows nothing. The listing and turn-end
/// values below are set by the test, not captured: the wait is dropped
/// when the subagent's thread is no longer listed, or when its own turn
/// ended after the wait began (if Codex records that after a silent
/// denial: not captured).
#[test]
fn a_subagents_wait_outlives_the_parents_turn_end() {
    let tmp = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
    let dir = tmp.path().join("reports");
    for (i, payload) in captured(
        "subagent-denied-then-approved.jsonl",
        &(1..=46).collect::<Vec<_>>(),
    )
    .into_iter()
    .enumerate()
    {
        codex(&dir, payload, T0 + i as i64);
    }
    let now = T0 + 60_000;
    let snapshot = ReportSnapshot::load(&dir, now);
    let mut threads = captured_threads();
    threads.get_mut(CAPTURED_PARENT).unwrap().turn_ended_at_ms = Some(now);
    assert!(wait_of(&snapshot, &threads, CAPTURED_PARENT).is_none());
    let wait = wait_of(&snapshot, &threads, CAPTURED_CHILD).unwrap();
    assert_eq!(
        overlay_wait(SessionStatus::Working, None, None, Some(wait), None).0,
        SessionStatus::NeedsAttention
    );
    let since = wait.since_ms;

    let mut child_ended = threads.clone();
    child_ended
        .get_mut(CAPTURED_CHILD)
        .unwrap()
        .turn_ended_at_ms = Some(since + TURN_END_GRACE_MS + 1);
    let mut child_gone = threads.clone();
    child_gone.remove(CAPTURED_CHILD);
    for threads in [&child_ended, &child_gone] {
        assert!(wait_of(&snapshot, threads, CAPTURED_CHILD).is_none());
    }
}

/// A captured subagent line with the subagent's id replaced by `to`.
fn as_subagent(line: usize, to: &str) -> serde_json::Value {
    let text = captured("subagent-denied-then-approved.jsonl", &[line])
        .remove(0)
        .to_string()
        .replace(CAPTURED_CHILD, to);
    serde_json::from_str(&text).unwrap()
}

/// The parent's prompt hides a subagent's wait only when the wait began
/// more than 250 ms before it: a tie, or a wait stamped up to 250 ms
/// earlier (another hook process), still shows. Recombined from captured
/// lines.
#[test]
fn a_parent_prompt_hides_a_subagent_wait_only_when_clearly_before_it() {
    assert_eq!(CLEAR_SKEW_MS, 250);
    let prompt_at = T0 + 10_000;
    for (since, shown) in [
        (prompt_at, true),
        (prompt_at + 1, true),
        (prompt_at - 250, true),
        (prompt_at - 251, false),
        (prompt_at - 5_000, false),
    ] {
        let tmp = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
        let dir = tmp.path().join("reports");
        for (n, payload) in subagent_waiting() {
            if n < 14 {
                codex(&dir, payload, T0 + n as i64);
            }
        }
        let ask = captured("subagent-denied-then-approved.jsonl", &[14]).remove(0);
        codex(&dir, ask, since);
        codex(
            &dir,
            on_parent("approval-approved.jsonl", 2, 0).1,
            prompt_at,
        );
        let now = prompt_at + 1;
        let threads = captured_threads();
        assert_eq!(
            row_waits(&dir, now, &threads, CAPTURED_CHILD),
            shown,
            "{}",
            since - prompt_at
        );
        assert!(!row_waits(&dir, now, &threads, CAPTURED_PARENT));
    }
}

/// A wait two levels down shows on the grandchild's row only, and the
/// root's prompt (an ancestor two levels up) ends it. Recombined: the
/// captured subagent's lines 8-14 moved onto a grandchild.
#[test]
fn a_grandchilds_wait_shows_on_its_own_row_and_any_ancestors_prompt_ends_it() {
    const GRAND: &str = "00000000-0000-7000-8000-0000000000aa";
    let tmp = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
    let dir = tmp.path().join("reports");
    for n in 8..=14 {
        codex(&dir, as_subagent(n, GRAND), T0 + n as i64);
    }
    let mut threads = captured_threads();
    threads.insert(
        GRAND.to_string(),
        CodexThread {
            parent: Some(CAPTURED_CHILD.to_string()),
            turn_ended_at_ms: None,
        },
    );
    let snapshot = ReportSnapshot::load(&dir, T0 + 14);
    assert!(wait_of(&snapshot, &threads, GRAND).is_some());
    assert!(wait_of(&snapshot, &threads, CAPTURED_CHILD).is_none());
    assert!(wait_of(&snapshot, &threads, CAPTURED_PARENT).is_none());
    codex(
        &dir,
        on_parent("approval-approved.jsonl", 2, 0).1,
        T0 + 5_000,
    );
    let snapshot = ReportSnapshot::load(&dir, T0 + 5_000);
    assert!(wait_of(&snapshot, &threads, GRAND).is_none());
}

/// A cycle in `parent_thread_id` does not loop; the wait shows on the
/// thread that asked only.
#[test]
fn a_parent_cycle_is_cut() {
    let tmp = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
    let dir = tmp.path().join("reports");
    for (n, payload) in subagent_waiting() {
        codex(&dir, payload, T0 + n as i64);
    }
    let mut threads = captured_threads();
    threads.get_mut(CAPTURED_PARENT).unwrap().parent = Some(CAPTURED_CHILD.to_string());
    let snapshot = ReportSnapshot::load(&dir, T0 + 14);
    assert!(wait_of(&snapshot, &threads, CAPTURED_CHILD).is_some());
    assert!(wait_of(&snapshot, &threads, CAPTURED_PARENT).is_none());
}

/// A few thousand listed threads (100 roots, each with a chain of 29
/// subagents) and a few waiting: every row is read fast.
#[test]
fn many_threads_are_read_fast() {
    let tmp = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
    let dir = tmp.path().join("reports");
    let mut threads = HashMap::new();
    let id = |root: usize, depth: usize| format!("00000000-0000-7000-8000-{root:06}{depth:06}");
    for root in 0..100 {
        for depth in 0..30 {
            threads.insert(
                id(root, depth),
                CodexThread {
                    parent: (depth > 0).then(|| id(root, depth - 1)),
                    turn_ended_at_ms: None,
                },
            );
        }
    }
    for root in 0..5 {
        codex(&dir, as_subagent(14, &id(root, 29)), T0);
    }
    let snapshot = ReportSnapshot::load(&dir, T0 + 1);
    let started = std::time::Instant::now();
    let threads = CodexThreads::new(threads);
    let shown = (0..100)
        .flat_map(|root| (0..30).map(move |depth| (root, depth)))
        .filter(|(root, depth)| {
            codex_wait(&snapshot, &threads, &id(*root, *depth))
                .wait
                .is_some()
        })
        .count();
    assert_eq!(shown, 5);
    assert!(
        started.elapsed() < std::time::Duration::from_secs(2),
        "{:?}",
        started.elapsed()
    );
    // No report read: nothing to do.
    let empty = ReportSnapshot::from_records(Vec::new(), T0);
    assert_eq!(
        codex_wait(&empty, &threads, &id(0, 29)),
        CodexWaits::default()
    );
}

/// A subagent's PermissionRequest with no rollout path is keyed to its
/// `session_id` (the parent's): the parent's row shows it as its own, and
/// that subagent's next model request (also keyed there) ends it.
/// Recombined from captured lines.
#[test]
fn a_subagent_request_without_a_rollout_path_shows_on_the_parent_as_its_own() {
    let tmp = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
    let dir = tmp.path().join("reports");
    let mut lines = captured("subagent-denied-then-approved.jsonl", &[1, 14, 24]);
    for payload in &mut lines[1..] {
        payload.as_object_mut().unwrap().remove("transcript_path");
    }
    codex(&dir, lines[0].clone(), T0);
    codex(&dir, lines[1].clone(), T0 + 1);
    let threads = captured_threads();
    let snapshot = ReportSnapshot::load(&dir, T0 + 1);
    assert!(wait_of(&snapshot, &threads, CAPTURED_PARENT).is_some());
    assert!(wait_of(&snapshot, &threads, CAPTURED_CHILD).is_none());
    codex(&dir, lines[2].clone(), T0 + 2);
    assert!(!row_waits(&dir, T0 + 2, &threads, CAPTURED_PARENT));
}

/// A row whose own wait is past the subagent cap says so (`own_capped`),
/// so it shows what c9watch shows with no hook rather than `Working`.
#[test]
fn a_capped_own_wait_is_flagged() {
    let tmp = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
    let dir = tmp.path().join("reports");
    for (n, payload) in subagent_waiting() {
        codex(&dir, payload, T0 + n as i64);
    }
    let threads = CodexThreads::new(captured_threads());
    let late = T0 + 14 + SUBAGENT_WAIT_MAX_MS + 1;
    // Keep the records fresh: the parent keeps working.
    codex(
        &dir,
        captured("subagent-denied-then-approved.jsonl", &[16]).remove(0),
        late,
    );
    let snapshot = ReportSnapshot::load(&dir, late);
    let child = codex_wait(&snapshot, &threads, CAPTURED_CHILD);
    assert!(child.wait.is_none() && child.own_capped);
    let parent = codex_wait(&snapshot, &threads, CAPTURED_PARENT);
    assert!(parent.wait.is_none() && !parent.own_capped);
}

/// A report never makes a card: the captured approval case, fed for a
/// Codex session the adapter does not list (a background session Codex
/// started itself, say), shows nothing, waiting or not.
#[test]
fn a_report_for_a_session_the_adapter_does_not_list_makes_no_card() {
    let tmp = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
    let dir = tmp.path().join("reports");
    for (i, payload) in captured("approval-approved.jsonl", &[1, 2, 3, 4, 5, 6])
        .into_iter()
        .enumerate()
    {
        codex(&dir, payload, T0 + i as i64);
    }
    let snapshot = ReportSnapshot::load(&dir, T0 + 10);
    assert_eq!(
        snapshot.records[0].status(),
        Some(SessionStatus::NeedsAttention)
    );
    assert!(snapshot.unregistered_sessions().is_empty());
    let (sessions, _) = crate::session::enrichment::enrich_detected_sessions_with_reports(
        Vec::new(),
        crate::session::source::DetectionDiagnostics::default(),
        &snapshot,
    )
    .unwrap();
    assert!(sessions.is_empty());
}

#[test]
fn a_wait_with_an_agent_id_ends_only_at_that_agents_model_request() {
    let ctx = Ctx {
        source: "codex".into(),
        session_id: CODEX_ID.into(),
        project_path: None,
    };
    let ask = Event::AskApproval {
        tool_name: Some("Bash".into()),
        agent_id: Some("sub-1".into()),
    };
    let r = apply(None, &ask, &ctx, T0).unwrap();
    let other = Event::ModelRequest {
        agent_id: Some("sub-2".into()),
    };
    let r = apply(Some(r), &other, &ctx, T0 + 1).unwrap();
    assert_eq!(r.waits.len(), 1);
    let own = Event::ModelRequest {
        agent_id: Some("sub-1".into()),
    };
    assert!(apply(Some(r), &own, &ctx, T0 + 2).unwrap().waits.is_empty());
}

#[test]
fn a_session_start_clears_waits() {
    let tmp = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
    let dir = tmp.path().join("reports");
    codex(
        &dir,
        codex_event(
            "PermissionRequest",
            serde_json::json!({"tool_name": "Bash"}),
        ),
        T0,
    );
    codex(
        &dir,
        codex_event("SessionStart", serde_json::json!({"source": "resume"})),
        T0 + 1,
    );
    assert!(load_one(&dir, T0 + 1).waits.is_empty());
}

/// Interrupt, Stop and a prompt end a main-thread wait; only Interrupt and
/// a prompt (not Stop) also end the subagents' waits
/// (`recombined_the_parents_prompt_interrupt_start_or_end_ends_a_subagents_wait`).
#[test]
fn interrupt_and_prompt_end_waits() {
    for ender in ["Interrupt", "Stop", "UserPromptSubmit"] {
        let tmp = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
        let dir = tmp.path().join("reports");
        codex(
            &dir,
            codex_event(
                "PermissionRequest",
                serde_json::json!({"tool_name": "Bash"}),
            ),
            T0,
        );
        codex(&dir, codex_event(ender, serde_json::json!({})), T0 + 1);
        assert!(load_one(&dir, T0 + 1).waits.is_empty(), "{ender}");
    }
}

#[test]
fn session_end_hides_and_only_a_new_start_revives() {
    let tmp = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
    let dir = tmp.path().join("reports");
    codex(
        &dir,
        codex_event(
            "PermissionRequest",
            serde_json::json!({"tool_name": "Bash"}),
        ),
        T0,
    );
    codex(
        &dir,
        codex_event("SessionEnd", serde_json::json!({"reason": "other"})),
        T0 + 1,
    );
    let r = load_one(&dir, T0 + 1);
    assert_eq!(r.status(), None);
    assert!(ReportSnapshot::load(&dir, T0 + 1)
        .for_session(SessionProvider::Codex, CODEX_ID)
        .is_none());
    // A late tool event does not bring it back.
    codex(
        &dir,
        codex_event("PostToolUse", serde_json::json!({"tool_name": "Bash"})),
        T0 + 2,
    );
    assert_eq!(load_one(&dir, T0 + 2).state, BaseState::Ended);
    codex(
        &dir,
        codex_event("SessionStart", serde_json::json!({"source": "resume"})),
        T0 + 3,
    );
    assert_eq!(
        load_one(&dir, T0 + 3).status(),
        Some(SessionStatus::WaitingForInput)
    );
}

#[test]
fn codex_session_id_comes_from_the_rollout_name_then_session_id() {
    let p = |v: serde_json::Value| serde_json::from_value::<HarnessPayload>(v).unwrap();
    let upper = CODEX_ID.to_ascii_uppercase();
    assert_eq!(
        harness_session_id(
            Harness::Codex,
            &p(serde_json::json!({"session_id": "thr_other",
            "transcript_path": format!("/x/rollout-2026-12-04T10-00-00-{upper}.jsonl")}))
        ),
        Some(CODEX_ID.to_string())
    );
    assert_eq!(
        harness_session_id(
            Harness::Codex,
            &p(serde_json::json!({"session_id": upper,
            "transcript_path": "/x/not-a-rollout.jsonl"}))
        ),
        Some(CODEX_ID.to_string())
    );
    assert_eq!(
        harness_session_id(
            Harness::Codex,
            &p(serde_json::json!({"session_id": "../etc"}))
        ),
        None
    );
    assert_eq!(
        harness_session_id(
            Harness::Cursor,
            &p(serde_json::json!({"conversation_id": "c1",
            "session_id": "s1"}))
        ),
        Some("c1".into())
    );
    assert_eq!(
        harness_session_id(Harness::Cursor, &p(serde_json::json!({"session_id": "s1"}))),
        Some("s1".into())
    );
}

#[test]
fn cursor_events_never_wait_and_permission_hooks_are_ignored() {
    let tmp = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
    let dir = tmp.path().join("reports");
    let send = |name: &str, now: i64| {
        let payload = serde_json::json!({"conversation_id": "conv-1", "generation_id": "g",
            "hook_event_name": name, "command": "secret command", "tool_name": "Shell",
            "workspace_roots": ["/secret/root"], "user_email": "secret@example.com"});
        ingest(Harness::Cursor, payload.to_string().as_bytes(), &dir, now).unwrap();
    };
    send("beforeShellExecution", T0);
    assert!(
        ReportSnapshot::load(&dir, T0).is_empty(),
        "permission hooks write nothing"
    );
    send("sessionStart", T0 + 1);
    send("afterShellExecution", T0 + 2);
    send("postToolUse", T0 + 3);
    let r = load_one(&dir, T0 + 3);
    assert_eq!(r.status(), Some(SessionStatus::Working));
    send("stop", T0 + 4);
    assert_eq!(
        load_one(&dir, T0 + 4).status(),
        Some(SessionStatus::WaitingForInput)
    );
    send("sessionEnd", T0 + 5);
    assert_eq!(load_one(&dir, T0 + 5).status(), None);
    let text = std::fs::read_to_string(dir.join(file_name("cursor", "conv-1"))).unwrap();
    assert!(!text.contains("secret"), "{text}");
}

/// Grok Build payloads (synthetic, from its hook guide): camelCase keys with
/// snake_case copies; only `permission_prompt` opens a wait, and an event
/// from inside a subagent changes nothing.
#[test]
fn grok_events_wait_only_on_a_permission_prompt() {
    let p = |v: serde_json::Value| serde_json::from_value::<HarnessPayload>(v).unwrap();
    let event = |v: serde_json::Value| harness_event(Harness::Grok, &p(v));
    assert_eq!(
        harness_session_id(
            Harness::Grok,
            &p(serde_json::json!({"sessionId": "g-1", "session_id": "g-1"}))
        ),
        Some("g-1".into())
    );
    assert_eq!(
        harness_session_id(Harness::Grok, &p(serde_json::json!({"session_id": "g-2"}))),
        Some("g-2".into())
    );
    assert_eq!(
        harness_session_id(Harness::Grok, &p(serde_json::json!({"sessionId": "g-3"}))),
        Some("g-3".into()),
        "camelCase only"
    );
    assert_eq!(
        harness_session_id(Harness::Grok, &p(serde_json::json!({"sessionId": "../x"}))),
        None
    );
    let prompt = |kind: &str| {
        event(serde_json::json!({"hook_event_name": "Notification",
            "hookEventName": "notification", "notificationType": kind}))
    };
    assert_eq!(
        prompt("permission_prompt"),
        Event::AskApproval {
            tool_name: None,
            agent_id: None
        }
    );
    assert_eq!(prompt("idle_prompt"), Event::TurnEnd);
    for other in ["task_complete", "agent_error", ""] {
        assert_eq!(prompt(other), Event::Ignore, "{other}");
    }
    let named = |name: &str| {
        event(
            serde_json::json!({"hook_event_name": name, "toolName": "run_terminal_command",
            "tool_name": "run_terminal_command"}),
        )
    };
    let done = Event::ToolDone {
        tool_name: Some("run_terminal_command".into()),
        agent_id: None,
    };
    for (name, want) in [
        ("SessionStart", Event::Start),
        ("UserPromptSubmit", Event::Prompt),
        ("PreToolUse", Event::Activity),
        ("PostToolUse", done.clone()),
        ("PostToolUseFailure", done.clone()),
        ("PermissionDenied", done),
        ("Stop", Event::TurnEnd),
        ("StopFailure", Event::TurnEnd),
        ("StopCancelled", Event::Interrupted),
        ("SessionEnd", Event::End),
        ("PermissionRequest", Event::Ignore),
        ("notification", Event::Ignore),
    ] {
        assert_eq!(named(name), want, "{name}");
    }
    let in_subagent = |name: &str| {
        event(
            serde_json::json!({"hook_event_name": name, "subagentType": "explore",
            "subagentId": "child-1", "notificationType": "permission_prompt"}),
        )
    };
    for name in [
        "Stop",
        "SessionEnd",
        "Notification",
        "UserPromptSubmit",
        "PreToolUse",
    ] {
        assert_eq!(in_subagent(name), Event::Ignore, "{name} inside a subagent");
    }
    // A subagent's tool result and its cancelled turn count, on a parent
    // that linked it ([`ingest`]).
    assert_eq!(
        in_subagent("PostToolUse"),
        Event::ToolDone {
            tool_name: None,
            agent_id: None
        }
    );
    assert_eq!(in_subagent("StopCancelled"), Event::Interrupted);
    // `SubagentStart` fires on the parent and carries `subagentType` too: it
    // is the parent's, not the subagent's. `SubagentStop` only unlinks.
    assert_eq!(in_subagent("SubagentStart"), Event::Activity);
    assert_eq!(named("SubagentStart"), Event::Activity);
    assert_eq!(in_subagent("SubagentStop"), Event::Ignore);

    let tmp = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
    let dir = tmp.path().join("reports");
    let send = |name: &str, kind: Option<&str>, now: i64| {
        let mut payload = serde_json::json!({"hook_event_name": name, "sessionId": "g-1",
            "session_id": "g-1", "cwd": "/secret/cwd", "prompt": "secret prompt",
            "toolInput": {"command": "secret command"}, "message": "secret message"});
        if let Some(kind) = kind {
            payload["notificationType"] = kind.into();
        }
        ingest(Harness::Grok, payload.to_string().as_bytes(), &dir, now).unwrap();
    };
    send("UserPromptSubmit", None, T0);
    send("Notification", Some("permission_prompt"), T0 + 1);
    let snapshot = ReportSnapshot::load(&dir, T0 + 1);
    assert!(
        snapshot.unregistered_sessions().is_empty(),
        "no row of its own"
    );
    let record = snapshot
        .for_session(SessionProvider::GrokBuild, "g-1")
        .unwrap();
    assert_eq!(record.open_waits().len(), 1);
    send("PostToolUse", None, T0 + 2);
    assert!(load_one(&dir, T0 + 2).open_waits().is_empty());
    let text = std::fs::read_to_string(dir.join(file_name("grok", "g-1"))).unwrap();
    assert!(!text.contains("secret"), "{text}");
}

#[test]
fn bad_payloads_record_nothing() {
    let tmp = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
    let dir = tmp.path().join("reports");
    assert!(ingest(Harness::Codex, &b"not json"[..], &dir, T0).is_err());
    assert!(ingest(
        Harness::Codex,
        serde_json::json!({"hook_event_name": "Stop"})
            .to_string()
            .as_bytes(),
        &dir,
        T0
    )
    .is_err());
    // An event that means nothing does not even need a session id.
    assert!(ingest(
        Harness::Codex,
        serde_json::json!({"hook_event_name": "Unknown"})
            .to_string()
            .as_bytes(),
        &dir,
        T0
    )
    .is_ok());
    assert!(ReportSnapshot::load(&dir, T0).is_empty());
}

#[test]
fn tool_names_are_kept_only_when_plain() {
    assert_eq!(
        clean_tool_name("mcp__server__tool"),
        Some("mcp__server__tool".into())
    );
    assert_eq!(clean_tool_name("Bash"), Some("Bash".into()));
    assert_eq!(clean_tool_name("rm -rf /"), None);
    assert_eq!(clean_tool_name(&"x".repeat(65)), None);
}

#[test]
fn sources_are_checked() {
    assert!(check_source("aider").is_ok());
    assert!(check_source("my-agent-2").is_ok());
    for bad in ["", "Aider", "a/b", "-x", "a.b", &"x".repeat(33)] {
        assert!(check_source(bad).is_err(), "{bad}");
    }
    for reserved in ["claude-code", "pi", "opencode", "reported"] {
        assert!(check_source(reserved).is_err(), "{reserved}");
    }
    assert!(clean_id("abc-1.2_3").is_some());
    for bad in ["", ".hidden", "a/b", "a b", &"x".repeat(129)] {
        assert!(clean_id(bad).is_none(), "{bad}");
    }
    assert!(clean_project_path("/work/p").is_some());
    assert!(clean_project_path("relative").is_none());
    assert!(clean_project_path("/a\nb").is_none());
}

fn flag(dir: &Path, source: &str, session: &str, state: ReportState, tool: Option<&str>, now: i64) {
    let ctx = Ctx {
        source: source.into(),
        session_id: session.into(),
        project_path: Some("/work/agent-project".into()),
    };
    update(dir, &ctx, |current| {
        Some(apply_state(
            current,
            state,
            tool.map(str::to_string),
            &ctx,
            now,
        ))
    })
    .unwrap();
}

#[test]
fn unregistered_sources_expire_and_end() {
    let tmp = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
    let dir = tmp.path().join("reports");
    flag(&dir, "aider", "s1", ReportState::Waiting, Some("Bash"), T0);
    flag(
        &dir,
        "aider",
        "s1",
        ReportState::Waiting,
        Some("Bash"),
        T0 + 10,
    );
    let r = load_one(&dir, T0 + 10);
    assert_eq!(r.waits[0].since_ms, T0, "a repeated state keeps its start");

    let sessions = ReportSnapshot::load(&dir, T0 + 10).unregistered_sessions();
    assert_eq!(sessions.len(), 1);
    let s = &sessions[0];
    assert_eq!(s.session_key, "reported:aider/s1");
    assert_eq!(s.status, SessionStatus::NeedsAttention);
    assert_eq!(s.pending_tool_name.as_deref(), Some("Bash"));
    assert_eq!(s.project_path, "/work/agent-project");
    assert_eq!(s.session_name, "agent-project");
    assert_eq!(s.reported_source.as_deref(), Some("aider"));

    // Just inside, then just past the time limit.
    let last = T0 + 10;
    assert_eq!(
        ReportSnapshot::load(&dir, last + UNREGISTERED_TTL_MS)
            .unregistered_sessions()
            .len(),
        1
    );
    assert!(ReportSnapshot::load(&dir, last + UNREGISTERED_TTL_MS + 1)
        .unregistered_sessions()
        .is_empty());

    flag(&dir, "aider", "s1", ReportState::Ended, None, T0 + 20);
    assert!(ReportSnapshot::load(&dir, T0 + 20)
        .unregistered_sessions()
        .is_empty());
    // Adapter sources never become rows of their own.
    flag(&dir, "codex", CODEX_ID, ReportState::Waiting, None, T0 + 30);
    assert!(ReportSnapshot::load(&dir, T0 + 30)
        .unregistered_sessions()
        .is_empty());
}

/// A reported row reaches the list through the `Reported` adapter
/// (`supplied_sessions`, then `enrich`) unchanged: the same JSON as the
/// report's own row, with the away fields every card gets.
#[test]
fn reported_rows_pass_through_the_adapter_unchanged() {
    let tmp = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
    let dir = tmp.path().join("reports");
    flag(&dir, "aider", "s1", ReportState::Waiting, Some("Bash"), T0);
    flag(&dir, "goose", "s2", ReportState::Working, None, T0 + 5);
    let snapshot = ReportSnapshot::load(&dir, T0 + 10);
    let rows = snapshot.unregistered_sessions();
    assert_eq!(rows.len(), 2);
    let detected = crate::session::adapters::reported::supplied(rows.clone());
    assert!(detected.iter().all(|d| d.pid == 0 && !d.can_stop));
    let (cards, _) = crate::session::enrichment::enrich_detected_sessions_with_reports(
        detected,
        crate::session::DetectionDiagnostics::default(),
        &snapshot,
    )
    .unwrap();
    let json = |s: &[Session]| serde_json::to_value(s).unwrap();
    assert_eq!(json(&cards), json(&rows));
    assert_eq!(
        cards.iter().map(|c| c.last_message_ms).collect::<Vec<_>>(),
        rows.iter().map(|r| r.last_message_ms).collect::<Vec<_>>()
    );
}

#[test]
fn adapter_reports_go_stale_after_a_day() {
    let tmp = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
    let dir = tmp.path().join("reports");
    codex(
        &dir,
        codex_event(
            "PermissionRequest",
            serde_json::json!({"tool_name": "Bash"}),
        ),
        T0,
    );
    let at = |now| ReportSnapshot::load(&dir, now);
    assert!(at(T0 + ADAPTER_TTL_MS)
        .for_session(SessionProvider::Codex, CODEX_ID)
        .is_some());
    assert!(at(T0 + ADAPTER_TTL_MS + 1)
        .for_session(SessionProvider::Codex, CODEX_ID)
        .is_none());
    assert!(at(T0)
        .for_session(SessionProvider::Codex, &CODEX_ID.to_ascii_uppercase())
        .is_some());
    assert!(at(T0)
        .for_session(SessionProvider::Cursor, CODEX_ID)
        .is_none());
}

#[test]
fn overlay_combines_with_install_free_detection() {
    let tmp = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
    let dir = tmp.path().join("reports");
    codex(
        &dir,
        codex_event(
            "PermissionRequest",
            serde_json::json!({"tool_name": "Bash"}),
        ),
        T0,
    );
    let waiting = load_one(&dir, T0);
    let w = SessionStatus::Working;
    // A wait shows at once.
    assert_eq!(
        overlay(w.clone(), None, Some(&waiting), None, None),
        (SessionStatus::NeedsAttention, Some("Bash".into()))
    );
    // The transcript says the turn ended after the wait began: the wait is over.
    assert_eq!(
        overlay(
            SessionStatus::WaitingForInput,
            None,
            Some(&waiting),
            Some(T0 + 5_000),
            None
        )
        .0,
        SessionStatus::WaitingForInput
    );
    // ...but not within the grace time.
    assert_eq!(
        overlay(
            SessionStatus::WaitingForInput,
            None,
            Some(&waiting),
            Some(T0 + 1_000),
            None
        )
        .0,
        SessionStatus::NeedsAttention
    );
    // No report: unchanged.
    assert_eq!(
        overlay(
            SessionStatus::NeedsAttention,
            Some("exec_command".into()),
            None,
            None,
            Some(T0)
        ),
        (SessionStatus::NeedsAttention, Some("exec_command".into()))
    );
    codex(
        &dir,
        codex_event("PostToolUse", serde_json::json!({"tool_name": "Bash"})),
        T0 + 40_000,
    );
    let moved_on = load_one(&dir, T0 + 40_000);
    // The escalation guess for a call before the last progress yields.
    assert_eq!(
        overlay(
            SessionStatus::NeedsAttention,
            Some("exec_command".into()),
            Some(&moved_on),
            None,
            Some(T0)
        ),
        (SessionStatus::Working, None)
    );
    // A guess for a call after the last progress stands.
    assert_eq!(
        overlay(
            SessionStatus::NeedsAttention,
            Some("exec_command".into()),
            Some(&moved_on),
            None,
            Some(T0 + 50_000)
        ),
        (SessionStatus::NeedsAttention, Some("exec_command".into()))
    );
}

#[cfg(unix)]
#[test]
fn store_is_private_and_refuses_links() {
    use std::os::unix::fs::PermissionsExt;
    let tmp = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
    let dir = tmp.path().join("data").join("reports");
    flag(&dir, "aider", "s1", ReportState::Working, None, T0);
    let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&dir) & 0o077, 0, "folder is 0700");
    assert_eq!(
        mode(&dir.join(file_name("aider", "s1"))) & 0o077,
        0,
        "file is 0600"
    );

    // A linked folder is refused for writes and reads nothing.
    let linked = tmp.path().join("linked");
    std::os::unix::fs::symlink(&dir, &linked).unwrap();
    let ctx = Ctx {
        source: "aider".into(),
        session_id: "s2".into(),
        project_path: None,
    };
    assert!(update(&linked, &ctx, |_| Some(ReportRecord::new(
        "aider", "s2", T0
    )))
    .is_err());
    assert!(ReportSnapshot::load(&linked, T0).is_empty());

    // A linked state file is not read.
    std::fs::write(tmp.path().join("other.json"), b"{}").unwrap();
    std::os::unix::fs::symlink(
        tmp.path().join("other.json"),
        dir.join(file_name("aider", "s3")),
    )
    .unwrap();
    assert_eq!(ReportSnapshot::load(&dir, T0).records.len(), 1);
}

#[test]
fn files_with_another_schema_or_name_are_ignored() {
    let tmp = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
    let dir = tmp.path().join("reports");
    flag(&dir, "aider", "s1", ReportState::Working, None, T0);
    let good = std::fs::read_to_string(dir.join(file_name("aider", "s1"))).unwrap();
    std::fs::write(dir.join(file_name("aider", "s2")), &good).unwrap();
    std::fs::write(
        dir.join(file_name("aider", "s3")),
        good.replace("\"schema\":1", "\"schema\":2")
            .replace("s1", "s3"),
    )
    .unwrap();
    let records = ReportSnapshot::load(&dir, T0).records;
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].session_id, "s1");
}

#[cfg(unix)]
#[test]
fn stale_files_are_pruned_on_write() {
    let tmp = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
    let dir = tmp.path().join("reports");
    flag(&dir, "aider", "old", ReportState::Working, None, T0);
    let old = dir.join(file_name("aider", "old"));
    std::fs::File::options()
        .write(true)
        .open(&old)
        .unwrap()
        .set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(8 * 24 * 3600))
        .unwrap();
    let now = chrono::Utc::now().timestamp_millis();
    flag(&dir, "aider", "new", ReportState::Working, None, now);
    assert!(!old.exists());
    assert!(dir.join(file_name("aider", "new")).exists());
}

#[test]
fn stale_files_are_pruned_on_read_too() {
    let tmp = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
    let dir = tmp.path().join("reports");
    flag(&dir, "aider", "old", ReportState::Working, None, T0);
    let old = dir.join(file_name("aider", "old"));
    std::fs::File::options()
        .write(true)
        .open(&old)
        .unwrap()
        .set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(8 * 24 * 3600))
        .unwrap();
    assert!(ReportSnapshot::load(&dir, T0).is_empty());
    assert!(!old.exists());
}

#[test]
fn a_waiting_session_is_never_crowded_out_by_name_order() {
    let tmp = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
    let dir = tmp.path().join("reports");
    // Sorts last by name, and is older than every other report.
    flag(
        &dir,
        "zzz",
        "victim",
        ReportState::Waiting,
        Some("shell"),
        T0,
    );
    for i in 0..(MAX_FILES_READ + 40) {
        flag(
            &dir,
            "aaa",
            &format!("s{i}"),
            ReportState::Working,
            None,
            T0 + 1 + i as i64,
        );
    }
    let now = T0 + 10_000;
    let snapshot = ReportSnapshot::load(&dir, now);
    assert_eq!(snapshot.records.len(), MAX_FILES_READ);
    let listed = snapshot.unregistered_sessions();
    let victim = listed
        .iter()
        .find(|s| s.id == "zzz/victim")
        .expect("waiting session listed");
    assert_eq!(victim.status, SessionStatus::NeedsAttention);
    // After the waits, the newest reports are kept: the oldest quiet ones go.
    assert!(listed
        .iter()
        .any(|s| s.id == format!("aaa/s{}", MAX_FILES_READ + 39)));
    assert!(!listed.iter().any(|s| s.id == "aaa/s0"));
}

#[test]
fn a_report_far_in_the_future_is_dropped_and_removed() {
    let tmp = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
    let dir = tmp.path().join("reports");
    flag(
        &dir,
        "aider",
        "skew",
        ReportState::Working,
        None,
        T0 + FUTURE_SKEW_MS,
    );
    flag(
        &dir,
        "aider",
        "far",
        ReportState::Working,
        None,
        T0 + FUTURE_SKEW_MS + 1,
    );
    let snapshot = ReportSnapshot::load(&dir, T0);
    let ids: Vec<_> = snapshot
        .unregistered_sessions()
        .into_iter()
        .map(|s| s.id)
        .collect();
    assert_eq!(ids, ["aider/skew"], "a small skew counts as now");
    assert!(dir.join(file_name("aider", "skew")).exists());
    assert!(!dir.join(file_name("aider", "far")).exists());
    // Records given directly (no file) follow the same rule.
    let far = ReportRecord::new("aider", "x", T0 + FUTURE_SKEW_MS + 1);
    assert!(ReportSnapshot::from_records(vec![far], T0)
        .unregistered_sessions()
        .is_empty());
}

#[test]
fn ids_that_differ_only_in_case_get_their_own_files() {
    assert_ne!(file_name("aider", "ABC"), file_name("aider", "abc"));
    assert_eq!(
        file_name("aider", "ABC").to_ascii_lowercase(),
        file_name("aider", "ABC"),
        "names are lower case, so a case-insensitive file system cannot merge them"
    );
    let tmp = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
    let dir = tmp.path().join("reports");
    flag(
        &dir,
        "aider",
        "ABC",
        ReportState::Waiting,
        Some("shell"),
        T0,
    );
    flag(&dir, "aider", "abc", ReportState::Idle, None, T0 + 1);
    let mut ids: Vec<_> = ReportSnapshot::load(&dir, T0 + 2)
        .unregistered_sessions()
        .into_iter()
        .map(|s| (s.id, s.status))
        .collect();
    ids.sort_by(|a, b| a.0.cmp(&b.0));
    assert_eq!(
        ids,
        [
            ("aider/ABC".to_string(), SessionStatus::NeedsAttention),
            ("aider/abc".to_string(), SessionStatus::WaitingForInput)
        ]
    );
}

#[test]
fn an_oversized_payload_is_read_to_the_end_and_ignored() {
    struct Counting<'a>(&'a [u8], usize);
    impl std::io::Read for Counting<'_> {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            let n = std::io::Read::read(&mut self.0, buf)?;
            self.1 += n;
            Ok(n)
        }
    }
    let tmp = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
    let dir = tmp.path().join("reports");
    let mut payload = codex_event(
        "PermissionRequest",
        serde_json::json!({"tool_name": "Bash"}),
    );
    payload["tool_input"] = serde_json::json!("x".repeat(10_000));
    let bytes = payload.to_string().into_bytes();
    let mut reader = Counting(&bytes, 0);
    assert!(ingest_limited(Harness::Codex, &mut reader, &dir, T0, 1_000).is_err());
    assert_eq!(reader.1, bytes.len(), "the whole input was read");
    assert!(ReportSnapshot::load(&dir, T0).is_empty());
}

#[test]
fn live_snapshot_is_empty_in_unit_tests() {
    assert!(live_snapshot().is_empty());
}

/// Alert rules on reported sessions (sources without an adapter): only
/// `waiting` applies, counted from the wait's own start, so a later report
/// that changes nothing does not restart it. A long `working` with no
/// report is not a stall, and no cost or error alert is ever sent.
#[test]
fn reported_sessions_alert_only_for_waiting_from_the_waits_start() {
    use crate::session::alerts::{AlertInput, AlertRule, AlertRules, AlertState};
    const MIN: i64 = 60_000;
    let record = |id: &str, state: BaseState, waits: Vec<ReportWait>, updated: i64| ReportRecord {
        schema: REPORT_SCHEMA,
        source: "my-agent".into(),
        session_id: id.into(),
        state,
        state_since_ms: T0,
        updated_ms: updated,
        progress_ms: None,
        waits,
        subagent_waits_cleared_ms: None,
        project_path: Some("/work/demo".into()),
        grok: Default::default(),
    };
    let wait = ReportWait {
        tool_name: Some("shell".into()),
        agent_id: None,
        since_ms: T0 + 2 * MIN,
        calls: Vec::new(),
        unpaired: false,
    };
    let rules = AlertRules {
        stalled: true,
        stalled_minutes: 15,
        waiting: true,
        waiting_minutes: 30,
        cost: true,
        cost_usd: 0.01,
        error: true,
    };
    let mut state = AlertState::default();
    let mut fired = Vec::new();
    for minute in [3, 20, 31, 33, 45, 55] {
        let now = T0 + minute * MIN;
        // The waiting session gets a report at minute 20 that changes nothing.
        let updated = if minute >= 20 {
            T0 + 20 * MIN
        } else {
            T0 + 2 * MIN
        };
        let records = vec![
            record("busy", BaseState::Working, Vec::new(), T0),
            record("asks", BaseState::Working, vec![wait.clone()], updated),
        ];
        let sessions = ReportSnapshot::from_records(records, now).unregistered_sessions();
        assert_eq!(sessions.len(), 2, "minute {minute}");
        let inputs: Vec<AlertInput> = sessions.iter().map(AlertInput::from_session).collect();
        let costs: std::collections::HashMap<String, f64> = sessions
            .iter()
            .map(|s| (s.session_key.clone(), 100.0))
            .collect();
        for alert in state.evaluate(&rules, &inputs, Some(&costs), now) {
            fired.push((
                minute,
                alert.rule,
                alert.session_key.clone(),
                alert.since_ms,
            ));
        }
    }
    assert_eq!(
        fired,
        [(
            33,
            AlertRule::Waiting,
            "reported:my-agent/asks".to_string(),
            Some(T0 + 2 * MIN)
        )]
    );
}

/// Sends one Grok Build payload (synthetic, shaped like the hook envelope of
/// grok-build 2bdd1d6) for session `id`.
fn grok_send(dir: &Path, id: &str, name: &str, extra: serde_json::Value, now: i64) {
    let mut payload = serde_json::json!({"hook_event_name": name, "sessionId": id,
        "cwd": "/work/project"});
    payload
        .as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    ingest(Harness::Grok, payload.to_string().as_bytes(), dir, now).unwrap();
}

fn grok_prompt(dir: &Path, id: &str, now: i64) {
    grok_send(
        dir,
        id,
        "Notification",
        serde_json::json!({"notificationType": "permission_prompt"}),
        now,
    );
}

/// A tool call's `PreToolUse` in session `id` (`child`: fired inside a
/// subagent, so it carries `subagentType`).
fn grok_pre(dir: &Path, id: &str, call: &str, child: bool, now: i64) {
    grok_tool(dir, id, "PreToolUse", call, child, now);
}

/// A tool call's `PostToolUse` in session `id`.
fn grok_post(dir: &Path, id: &str, call: &str, child: bool, now: i64) {
    grok_tool(dir, id, "PostToolUse", call, child, now);
}

fn grok_tool(dir: &Path, id: &str, name: &str, call: &str, child: bool, now: i64) {
    let mut extra = serde_json::json!({"toolName": "run_terminal_command",
        "toolUseId": call});
    if child {
        extra["subagentType"] = "explore".into();
    }
    grok_send(dir, id, name, extra, now);
}

/// The parent's `spawn_subagent` call, the `SubagentStart` it leads to and
/// the call's result: the subagent runs in the background.
fn grok_spawn(dir: &Path, parent: &str, child: &str, now: i64) {
    grok_spawn_call(dir, parent, child, now);
    grok_post(dir, parent, &format!("spawn-{child}"), false, now);
}

/// The parent's `spawn_subagent` call and its `SubagentStart`; the call
/// returns when the subagent is done (a foreground subagent).
fn grok_spawn_call(dir: &Path, parent: &str, child: &str, now: i64) {
    let call = format!("spawn-{child}");
    grok_send(
        dir,
        parent,
        "PreToolUse",
        serde_json::json!({"toolName": "spawn_subagent", "toolUseId": call}),
        now,
    );
    grok_send(
        dir,
        parent,
        "SubagentStart",
        serde_json::json!({"subagentType": "explore", "subagentId": child}),
        now,
    );
}

/// The open waits' start times of a Grok Build session.
fn grok_waits(dir: &Path, id: &str, now: i64) -> Vec<i64> {
    ReportSnapshot::load(dir, now)
        .for_session(SessionProvider::GrokBuild, id)
        .map(|r| r.open_waits().iter().map(|w| w.since_ms).collect())
        .unwrap_or_default()
}

fn grok_record(dir: &Path, id: &str, now: i64) -> ReportRecord {
    ReportSnapshot::load(dir, now)
        .for_session(SessionProvider::GrokBuild, id)
        .unwrap()
        .clone()
}

/// Grok Build, the session's own calls: a wait ends when every call pending
/// at its opening has a result; a result for a call started after it ends
/// nothing.
#[test]
fn a_grok_wait_ends_when_the_calls_pending_at_its_opening_have_results() {
    let tmp = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
    let dir = tmp.path().join("reports");
    let d = dir.as_path();
    grok_send(d, "parent-1", "UserPromptSubmit", serde_json::json!({}), T0);
    grok_pre(d, "parent-1", "call-1", false, T0 + 1);
    grok_pre(d, "parent-1", "call-2", false, T0 + 1);
    grok_prompt(d, "parent-1", T0 + 2);
    assert_eq!(grok_waits(d, "parent-1", T0 + 2), [T0 + 2]);
    assert_eq!(grok_record(d, "parent-1", T0 + 2).waits[0].calls.len(), 2);

    // A call started after the prompt opened cannot be the prompted one.
    grok_pre(d, "parent-1", "call-3", false, T0 + 3);
    grok_post(d, "parent-1", "call-3", false, T0 + 4);
    assert_eq!(grok_waits(d, "parent-1", T0 + 4), [T0 + 2]);

    // One of two candidates answered: the other may still be asking.
    grok_post(d, "parent-1", "call-1", false, T0 + 5);
    assert_eq!(grok_waits(d, "parent-1", T0 + 5), [T0 + 2]);
    // The answered prompt clears when its own call gets a result.
    grok_send(
        d,
        "parent-1",
        "PermissionDenied",
        serde_json::json!({"toolName": "run_terminal_command", "tool_use_id": "call-2"}),
        T0 + 6,
    );
    assert!(grok_waits(d, "parent-1", T0 + 6).is_empty());
    let record = grok_record(d, "parent-1", T0 + 6);
    assert_eq!(record.status(), Some(SessionStatus::Working));
    assert!(record.grok.pending_calls.is_empty());

    // Its own turn end ends its own calls and waits.
    grok_pre(d, "parent-1", "call-4", false, T0 + 7);
    grok_prompt(d, "parent-1", T0 + 8);
    grok_send(d, "parent-1", "Stop", serde_json::json!({}), T0 + 9);
    let record = grok_record(d, "parent-1", T0 + 9);
    assert!(record.waits.is_empty() && record.grok.pending_calls.is_empty());

    // The record keeps no tool call id and no folder.
    let text = std::fs::read_to_string(d.join(file_name("grok", "parent-1"))).unwrap();
    for secret in ["call-1", "call-4", "/work/project"] {
        assert!(!text.contains(secret), "{text}");
    }
}

/// Grok Build, parallel subagents: one is prompted while the other goes on
/// with tools that need no approval. The prompt stays until the calls that
/// were pending when it opened have results.
#[test]
fn a_grok_prompt_stays_while_a_parallel_subagent_finishes_tools() {
    let tmp = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
    let dir = tmp.path().join("reports");
    let d = dir.as_path();
    grok_send(d, "parent-1", "UserPromptSubmit", serde_json::json!({}), T0);
    grok_spawn(d, "parent-1", "child-1", T0 + 1);
    grok_spawn(d, "parent-1", "child-2", T0 + 1);
    let record = grok_record(d, "parent-1", T0 + 1);
    assert_eq!(record.grok.subagents, ["child-1", "child-2"]);
    assert!(record.grok.pending_calls.is_empty());

    grok_pre(d, "child-1", "a-1", true, T0 + 2);
    grok_pre(d, "child-2", "b-1", true, T0 + 2);
    grok_prompt(d, "parent-1", T0 + 3);
    assert_eq!(grok_record(d, "parent-1", T0 + 3).waits[0].calls.len(), 2);

    // child-2 finishes its pending call and more that need no approval.
    grok_post(d, "child-2", "b-1", true, T0 + 4);
    for n in 2..5 {
        let call = format!("b-{n}");
        grok_pre(d, "child-2", &call, true, T0 + 4 + n);
        grok_post(d, "child-2", &call, true, T0 + 4 + n);
    }
    assert_eq!(grok_waits(d, "parent-1", T0 + 9), [T0 + 3]);
    assert_eq!(
        grok_record(d, "parent-1", T0 + 9).status(),
        Some(SessionStatus::NeedsAttention)
    );
    // The prompted call (child-1's) gets its result: the prompt clears.
    grok_post(d, "child-1", "a-1", true, T0 + 10);
    assert!(grok_waits(d, "parent-1", T0 + 10).is_empty());
}

/// Grok Build: the parent's own prompt while a background subagent finishes
/// tools stays; the parent's turn end does not end a wait that may still be
/// a subagent's prompt.
#[test]
fn a_grok_parent_prompt_stays_while_a_background_subagent_works() {
    let tmp = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
    let dir = tmp.path().join("reports");
    let d = dir.as_path();
    grok_send(d, "parent-1", "UserPromptSubmit", serde_json::json!({}), T0);
    grok_spawn(d, "parent-1", "child-1", T0 + 1);
    grok_pre(d, "child-1", "a-1", true, T0 + 2);
    grok_pre(d, "parent-1", "own-1", false, T0 + 2);
    grok_prompt(d, "parent-1", T0 + 3);
    grok_post(d, "child-1", "a-1", true, T0 + 4);
    grok_pre(d, "child-1", "a-2", true, T0 + 5);
    grok_post(d, "child-1", "a-2", true, T0 + 6);
    assert_eq!(grok_waits(d, "parent-1", T0 + 6), [T0 + 3]);
    grok_post(d, "parent-1", "own-1", false, T0 + 7);
    assert!(grok_waits(d, "parent-1", T0 + 7).is_empty());

    // A prompt that may be the background subagent's outlives the parent's
    // turn end (and its later idle notification), until the subagent's call
    // has a result.
    grok_pre(d, "child-1", "a-3", true, T0 + 8);
    grok_pre(d, "parent-1", "own-2", false, T0 + 8);
    grok_prompt(d, "parent-1", T0 + 9);
    grok_post(d, "parent-1", "own-2", false, T0 + 10);
    grok_send(d, "parent-1", "Stop", serde_json::json!({}), T0 + 11);
    grok_send(
        d,
        "parent-1",
        "Notification",
        serde_json::json!({"notificationType": "idle_prompt"}),
        T0 + 12,
    );
    let record = grok_record(d, "parent-1", T0 + 12);
    assert_eq!(record.waits.len(), 1);
    assert_eq!(record.status(), Some(SessionStatus::NeedsAttention));
    assert!(record.has_wait_past_turn());
    grok_post(d, "child-1", "a-3", true, T0 + 13);
    let record = grok_record(d, "parent-1", T0 + 13);
    assert_eq!(record.status(), Some(SessionStatus::WaitingForInput));
}

/// Grok Build: how a linked subagent's turn ends its calls, and what is
/// never counted.
#[test]
fn a_linked_grok_subagent_ends_only_its_own_pending_calls() {
    let tmp = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
    let dir = tmp.path().join("reports");
    let d = dir.as_path();
    grok_send(d, "parent-1", "UserPromptSubmit", serde_json::json!({}), T0);
    grok_spawn(d, "parent-1", "child-1", T0 + 1);

    // Scenario A: a subagent's prompt is answered and the subagent goes
    // on; then a second real prompt opens: it shows, and the earlier result
    // cannot have answered it.
    grok_pre(d, "child-1", "a-1", true, T0 + 2);
    grok_prompt(d, "parent-1", T0 + 3);
    grok_post(d, "child-1", "a-1", true, T0 + 4);
    assert!(grok_waits(d, "parent-1", T0 + 4).is_empty());
    grok_pre(d, "child-1", "a-2", true, T0 + 5);
    grok_prompt(d, "parent-1", T0 + 6);
    assert_eq!(grok_waits(d, "parent-1", T0 + 6), [T0 + 6]);

    // A child's denial carries no `subagentType`; its id is linked, and
    // its call id pairs.
    grok_tool(d, "child-1", "PermissionDenied", "a-2", false, T0 + 7);
    assert!(grok_waits(d, "parent-1", T0 + 7).is_empty());

    // A declined subagent prompt cancels the subagent's turn: its calls end.
    grok_pre(d, "child-1", "a-3", true, T0 + 8);
    grok_prompt(d, "parent-1", T0 + 9);
    grok_send(
        d,
        "child-1",
        "StopCancelled",
        serde_json::json!({"subagentType": "explore", "reason": "permission_rejected"}),
        T0 + 10,
    );
    assert!(grok_waits(d, "parent-1", T0 + 10).is_empty());

    // Other subagent events change nothing.
    grok_pre(d, "child-1", "a-4", true, T0 + 11);
    grok_prompt(d, "parent-1", T0 + 12);
    for name in ["UserPromptSubmit", "Notification", "SessionEnd", "Stop"] {
        grok_send(
            d,
            "child-1",
            name,
            serde_json::json!({"subagentType": "explore",
                "notificationType": "permission_prompt"}),
            T0 + 13,
        );
    }
    assert_eq!(grok_waits(d, "parent-1", T0 + 13), [T0 + 12]);

    // SubagentStop (fired in the child, its own id): its turn is over, its
    // calls end, and it is unlinked.
    grok_send(
        d,
        "child-1",
        "SubagentStop",
        serde_json::json!({"subagentType": "explore", "subagentId": "child-1",
            "phase": "gate"}),
        T0 + 15,
    );
    let record = grok_record(d, "parent-1", T0 + 15);
    assert!(record.grok.subagents.is_empty() && record.waits.is_empty());
    assert!(record.grok.pending_calls.is_empty());

    // Only the parent has a record.
    let names: Vec<String> = std::fs::read_dir(d)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(names, [file_name("grok", "parent-1")]);
    assert!(ReportSnapshot::load(d, T0 + 15)
        .unregistered_sessions()
        .is_empty());
}

/// Grok Build, a foreground subagent: the parent's `spawn_subagent` call is
/// pending when the subagent's prompt opens, and nothing shows it passed its
/// own check (`SubagentStart` names no call; workflows start subagents too),
/// so the prompt shows until that call returns: too long, never hidden.
#[test]
fn a_foreground_grok_subagents_prompt_shows_until_the_spawn_call_returns() {
    let tmp = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
    let dir = tmp.path().join("reports");
    let d = dir.as_path();
    grok_send(d, "parent-1", "UserPromptSubmit", serde_json::json!({}), T0);
    grok_spawn_call(d, "parent-1", "child-1", T0 + 1);
    grok_pre(d, "child-1", "a-1", true, T0 + 2);
    grok_prompt(d, "parent-1", T0 + 3);
    grok_post(d, "child-1", "a-1", true, T0 + 4);
    grok_send(
        d,
        "child-1",
        "SubagentStop",
        serde_json::json!({"subagentType": "explore", "subagentId": "child-1",
            "phase": "gate"}),
        T0 + 5,
    );
    assert_eq!(grok_waits(d, "parent-1", T0 + 5), [T0 + 3]);
    // The spawn call itself may be the one asking: it ends at its result.
    grok_post(d, "parent-1", "spawn-child-1", false, T0 + 6);
    assert!(grok_waits(d, "parent-1", T0 + 6).is_empty());
}

/// Grok Build, nested subagents: a subagent's own subagent (its
/// `SubagentStart` fires on the subagent) is linked on the same parent, so
/// its pending calls keep the parent's prompt open; no record is written
/// for the subagent.
#[test]
fn a_nested_grok_subagent_counts_on_the_top_parent() {
    let tmp = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
    let dir = tmp.path().join("reports");
    let d = dir.as_path();
    grok_send(d, "parent-1", "UserPromptSubmit", serde_json::json!({}), T0);
    grok_spawn(d, "parent-1", "child-1", T0 + 1);
    // child-1 spawns child-2 (its spawn call is child-1's, in the
    // background).
    grok_pre(d, "child-1", "spawn-2", true, T0 + 2);
    grok_send(
        d,
        "child-1",
        "SubagentStart",
        serde_json::json!({"subagentType": "explore", "subagentId": "child-2"}),
        T0 + 2,
    );
    grok_post(d, "child-1", "spawn-2", true, T0 + 2);
    assert_eq!(
        grok_record(d, "parent-1", T0 + 2).grok.subagents,
        ["child-1", "child-2"]
    );
    grok_pre(d, "parent-1", "own-1", false, T0 + 3);
    grok_pre(d, "child-2", "c-1", true, T0 + 3);
    grok_prompt(d, "parent-1", T0 + 4);
    grok_post(d, "parent-1", "own-1", false, T0 + 5);
    assert_eq!(grok_waits(d, "parent-1", T0 + 5), [T0 + 4]);
    grok_post(d, "child-2", "c-1", true, T0 + 6);
    assert!(grok_waits(d, "parent-1", T0 + 6).is_empty());
    let names: Vec<String> = std::fs::read_dir(d)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(names, [file_name("grok", "parent-1")]);
}

/// Grok Build without `PreToolUse` hooked: a wait carries no calls and ends
/// as before, on the session's own tool result, never on a subagent's. With
/// too many calls pending (order 3 of the review), the record is unsure: the
/// prompt carries no calls and the dropped call's result does not end it.
#[test]
fn a_grok_wait_without_known_calls_ends_only_on_the_sessions_own_events() {
    let tmp = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
    let dir = tmp.path().join("reports");
    let d = dir.as_path();
    grok_send(d, "parent-1", "UserPromptSubmit", serde_json::json!({}), T0);
    grok_send(
        d,
        "parent-1",
        "SubagentStart",
        serde_json::json!({"subagentType": "explore", "subagentId": "child-1"}),
        T0 + 1,
    );
    grok_prompt(d, "parent-1", T0 + 2);
    grok_post(d, "child-1", "a-1", true, T0 + 3);
    grok_tool(d, "child-1", "PermissionDenied", "a-2", false, T0 + 3);
    assert_eq!(grok_waits(d, "parent-1", T0 + 3), [T0 + 2]);
    grok_send(d, "parent-1", "PostToolUse", serde_json::json!({}), T0 + 4);
    assert!(grok_waits(d, "parent-1", T0 + 4).is_empty());
    grok_subagent_stop(d, "child-1", T0 + 4);

    // Too many calls: the oldest is dropped and waits carry none until the
    // list is empty again.
    for n in 0..=MAX_PENDING_CALLS {
        grok_pre(d, "parent-1", &format!("c-{n}"), false, T0 + 5);
    }
    let record = grok_record(d, "parent-1", T0 + 5);
    assert!(record.grok.unsure);
    assert_eq!(record.grok.pending_calls.len(), MAX_PENDING_CALLS);
    grok_prompt(d, "parent-1", T0 + 6);
    let record = grok_record(d, "parent-1", T0 + 6);
    assert!(record.waits[0].calls.is_empty() && record.waits[0].unpaired);
    // The dropped call's result, then every other call's.
    for n in 0..=MAX_PENDING_CALLS {
        grok_post(d, "parent-1", &format!("c-{n}"), false, T0 + 7);
    }
    assert_eq!(grok_waits(d, "parent-1", T0 + 7), [T0 + 6]);
    grok_send(d, "parent-1", "Stop", serde_json::json!({}), T0 + 8);
    let record = grok_record(d, "parent-1", T0 + 8);
    assert!(!record.grok.unsure && record.grok.pending_calls.is_empty());
    assert!(record.waits.is_empty());
}

/// Grok Build: a result whose `PreToolUse` was not seen, the session's own
/// or a linked subagent's, means a call was missed: every open wait turns
/// unpaired and only the turn being over ends it.
#[test]
fn an_unpaired_grok_result_keeps_the_prompt_until_the_turn_is_over() {
    for child in [false, true] {
        let tmp = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
        let dir = tmp.path().join("reports");
        let d = dir.as_path();
        grok_send(d, "parent-1", "UserPromptSubmit", serde_json::json!({}), T0);
        grok_spawn(d, "parent-1", "child-1", T0 + 1);
        grok_pre(d, "parent-1", "own-1", false, T0 + 2);
        grok_prompt(d, "parent-1", T0 + 3);
        let id = if child { "child-1" } else { "parent-1" };
        grok_post(d, id, "never-started", child, T0 + 4);
        let record = grok_record(d, "parent-1", T0 + 4);
        assert!(
            record.grok.unsure && record.waits[0].unpaired,
            "child={child}"
        );
        grok_post(d, "parent-1", "own-1", false, T0 + 5);
        assert_eq!(grok_waits(d, "parent-1", T0 + 5), [T0 + 3], "child={child}");
        // A new prompt while unsure is unpaired too.
        grok_pre(d, "parent-1", "own-2", false, T0 + 6);
        grok_prompt(d, "parent-1", T0 + 7);
        grok_post(d, "parent-1", "own-2", false, T0 + 8);
        assert_eq!(grok_waits(d, "parent-1", T0 + 8), [T0 + 3, T0 + 7]);
        // The turn ends with a subagent still linked: the waits stay until
        // that subagent stops.
        grok_send(d, "parent-1", "Stop", serde_json::json!({}), T0 + 9);
        assert_eq!(grok_waits(d, "parent-1", T0 + 9), [T0 + 3, T0 + 7]);
        grok_subagent_stop(d, "child-1", T0 + 10);
        let record = grok_record(d, "parent-1", T0 + 10);
        assert!(
            record.waits.is_empty() && !record.grok.unsure,
            "child={child}"
        );
    }
}

fn grok_subagent_stop(dir: &Path, child: &str, now: i64) {
    grok_send(
        dir,
        child,
        "SubagentStop",
        serde_json::json!({"subagentType": "explore", "subagentId": child, "phase": "gate"}),
        now,
    );
}

/// Holds the exclusive lock of `id`'s Grok Build record for `ms` from
/// another thread.
fn hold_grok_lock(dir: &Path, id: &str, ms: u64) -> std::thread::JoinHandle<()> {
    let file = std::fs::File::open(dir.join(file_name("grok", id))).unwrap();
    let guard = crate::claude_hooks::lock(file, true).unwrap();
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(ms));
        drop(guard);
    })
}

/// Order 1 of the review: the parent's record is busy past the lookup's
/// budget while a subagent's `PreToolUse` arrives. The call is not known,
/// so the loss is noted; the prompt is unpaired and the parent's own result
/// does not end it. A short hold is waited out and the call pairs.
#[test]
fn a_busy_grok_parent_during_a_subagent_call_never_hides_its_prompt() {
    let tmp = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
    let dir = tmp.path().join("reports");
    let d = dir.as_path();
    grok_send(d, "parent-1", "UserPromptSubmit", serde_json::json!({}), T0);
    grok_spawn(d, "parent-1", "child-1", T0 + 1);
    // Short: the lookup and the write wait for it.
    let holder = hold_grok_lock(d, "parent-1", 150);
    grok_pre(d, "child-1", "a-1", true, T0 + 2);
    holder.join().unwrap();
    let record = grok_record(d, "parent-1", T0 + 2);
    assert_eq!(record.grok.pending_calls.len(), 1);
    assert!(!record.grok.unsure);
    assert!(!d.join(GROK_LOSSES_FILE).exists());

    // Long: the lookup gives up; the loss is noted.
    grok_pre(d, "parent-1", "own-1", false, T0 + 3);
    let holder = hold_grok_lock(d, "parent-1", 1_500);
    grok_pre(d, "child-1", "a-2", true, T0 + 4);
    holder.join().unwrap();
    assert!(d.join(GROK_LOSSES_FILE).exists());
    grok_prompt(d, "parent-1", T0 + 5);
    let record = grok_record(d, "parent-1", T0 + 5);
    assert!(record.grok.unsure && record.waits[0].unpaired);
    grok_post(d, "parent-1", "own-1", false, T0 + 6);
    grok_post(d, "child-1", "a-1", true, T0 + 6);
    assert_eq!(grok_waits(d, "parent-1", T0 + 6), [T0 + 5]);
}

/// A subagent's `PermissionDenied` carries no `subagentType`: with its
/// parent busy, c9watch cannot tell whether it is a subagent's, so the loss
/// is noted even though the event is then kept as the session's own.
/// A linked subagent's `PreToolUse` with no call id is a call c9watch
/// cannot pair: the parent turns unsure.
#[test]
fn a_grok_event_c9watch_cannot_place_makes_the_parent_unsure() {
    let tmp = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
    let dir = tmp.path().join("reports");
    let d = dir.as_path();
    grok_send(d, "parent-1", "UserPromptSubmit", serde_json::json!({}), T0);
    grok_spawn(d, "parent-1", "child-1", T0 + 1);
    grok_send(
        d,
        "child-1",
        "PreToolUse",
        serde_json::json!({"toolName": "run_terminal_command", "subagentType": "explore"}),
        T0 + 2,
    );
    assert!(grok_record(d, "parent-1", T0 + 2).grok.unsure);
    assert!(!d.join(GROK_LOSSES_FILE).exists());

    let holder = hold_grok_lock(d, "parent-1", 1_500);
    grok_send(
        d,
        "child-1",
        "PermissionDenied",
        serde_json::json!({"toolName": "run_terminal_command", "toolUseId": "a-1"}),
        T0 + 3,
    );
    holder.join().unwrap();
    assert!(d.join(GROK_LOSSES_FILE).exists());
}

/// Order 2 of the review: a `PreToolUse` that could not be written (the
/// record busy past the write budget) is noted; the prompt opened after it
/// takes the loss in and is unpaired, so another call's result does not end
/// it.
#[test]
fn a_lost_grok_pre_tool_use_never_lets_another_result_hide_its_prompt() {
    let tmp = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
    let dir = tmp.path().join("reports");
    let d = dir.as_path();
    grok_send(d, "parent-1", "UserPromptSubmit", serde_json::json!({}), T0);
    grok_pre(d, "parent-1", "call-a", false, T0 + 1);
    let holder = hold_grok_lock(d, "parent-1", 2_300);
    let payload = serde_json::json!({"hook_event_name": "PreToolUse", "sessionId": "parent-1",
        "toolName": "run_terminal_command", "toolUseId": "call-b"});
    let written = ingest(Harness::Grok, payload.to_string().as_bytes(), d, T0 + 2);
    assert!(written.is_err());
    holder.join().unwrap();
    let record = grok_record(d, "parent-1", T0 + 2);
    assert_eq!(record.grok.pending_calls.len(), 1, "call-b was lost");
    grok_prompt(d, "parent-1", T0 + 3);
    let record = grok_record(d, "parent-1", T0 + 3);
    assert!(record.waits[0].unpaired && record.waits[0].calls.is_empty());
    grok_post(d, "parent-1", "call-a", false, T0 + 4);
    assert_eq!(grok_waits(d, "parent-1", T0 + 4), [T0 + 3]);
    grok_send(d, "parent-1", "Stop", serde_json::json!({}), T0 + 5);
    assert!(grok_waits(d, "parent-1", T0 + 5).is_empty());
}

/// A loss noted after a tool result ended a wait, from an event that began
/// before that result: the wait opens again, unpaired. A lost prompt opens
/// an unpaired wait at its own time.
#[test]
fn a_grok_loss_noted_late_opens_the_wait_a_result_ended_again() {
    let tmp = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
    let dir = tmp.path().join("reports");
    let d = dir.as_path();
    grok_send(d, "parent-1", "UserPromptSubmit", serde_json::json!({}), T0);
    grok_pre(d, "parent-1", "call-a", false, T0 + 1);
    grok_prompt(d, "parent-1", T0 + 3);
    grok_post(d, "parent-1", "call-a", false, T0 + 5);
    assert!(grok_waits(d, "parent-1", T0 + 5).is_empty());
    // The `PreToolUse` of call-b began at T0 + 2 and gave up later.
    change_losses(d, T0 + 6, |l| l.losses.push(T0 + 2));
    // The card shows it at once, before the session's next event.
    assert_eq!(grok_waits(d, "parent-1", T0 + 6), [T0 + 3]);
    grok_send(d, "parent-1", "PreCompact", serde_json::json!({}), T0 + 7);
    let record = grok_record(d, "parent-1", T0 + 7);
    assert_eq!(grok_waits(d, "parent-1", T0 + 7), [T0 + 3]);
    assert!(record.waits[0].unpaired);
    // A loss from before that end's own start reopens nothing new; a lost
    // prompt of this session opens a wait at its time.
    change_losses(d, T0 + 8, |l| {
        l.losses.push(T0 + 8);
        l.prompts.push(LostPrompt {
            session: "parent-1".into(),
            ms: T0 + 8,
        });
    });
    grok_send(d, "parent-1", "PreCompact", serde_json::json!({}), T0 + 9);
    assert_eq!(grok_waits(d, "parent-1", T0 + 9), [T0 + 3, T0 + 8]);
    // Another session's lost prompt is not this one's.
    grok_send(
        d,
        "parent-2",
        "UserPromptSubmit",
        serde_json::json!({}),
        T0 + 9,
    );
    assert!(grok_waits(d, "parent-2", T0 + 9).is_empty());
    // The turn is over with no subagent: settled.
    grok_send(d, "parent-1", "Stop", serde_json::json!({}), T0 + 10);
    let record = grok_record(d, "parent-1", T0 + 10);
    assert!(record.waits.is_empty() && !record.grok.unsure);
}

/// A session whose next event comes long after a loss was noted still
/// reopens the wait that loss may have ended: the ended-wait memory is
/// trimmed only after the new losses are taken in.
#[test]
fn a_grok_loss_reopens_its_wait_however_late_the_next_event_comes() {
    let tmp = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
    let dir = tmp.path().join("reports");
    let d = dir.as_path();
    grok_send(d, "parent-1", "UserPromptSubmit", serde_json::json!({}), T0);
    grok_pre(d, "parent-1", "call-a", false, T0 + 1);
    grok_prompt(d, "parent-1", T0 + 3);
    grok_post(d, "parent-1", "call-a", false, T0 + 5);
    change_losses(d, T0 + 6, |l| l.losses.push(T0 + 2));
    let later = T0 + 5 + 2 * ENDED_WAIT_MEMORY_MS;
    assert_eq!(grok_waits(d, "parent-1", later), [T0 + 3]);
    grok_send(d, "parent-1", "PreCompact", serde_json::json!({}), later);
    let record = grok_record(d, "parent-1", later);
    assert_eq!(grok_waits(d, "parent-1", later), [T0 + 3]);
    assert!(record.waits[0].unpaired && record.grok.ended_waits.is_empty());
}

/// A stopped subagent woken again (its stop blocked by another hook, or
/// woken by a message): its next event links it again, so its calls count.
#[test]
fn a_woken_grok_subagent_is_linked_again() {
    let tmp = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
    let dir = tmp.path().join("reports");
    let d = dir.as_path();
    grok_send(d, "parent-1", "UserPromptSubmit", serde_json::json!({}), T0);
    grok_spawn(d, "parent-1", "child-1", T0 + 1);
    grok_subagent_stop(d, "child-1", T0 + 2);
    let record = grok_record(d, "parent-1", T0 + 2);
    assert!(record.grok.subagents.is_empty());
    assert_eq!(record.grok.stopped_subagents, ["child-1"]);
    grok_pre(d, "child-1", "a-1", true, T0 + 3);
    let record = grok_record(d, "parent-1", T0 + 3);
    assert_eq!(record.grok.subagents, ["child-1"]);
    assert!(record.grok.stopped_subagents.is_empty() && !record.grok.unsure);
    grok_pre(d, "parent-1", "own-1", false, T0 + 4);
    grok_prompt(d, "parent-1", T0 + 5);
    grok_post(d, "parent-1", "own-1", false, T0 + 6);
    assert_eq!(grok_waits(d, "parent-1", T0 + 6), [T0 + 5]);
    grok_post(d, "child-1", "a-1", true, T0 + 7);
    assert!(grok_waits(d, "parent-1", T0 + 7).is_empty());
    assert!(!d.join(GROK_LOSSES_FILE).exists());
}

/// `SubagentStart` is not awaited before the subagent runs: its first
/// `PreToolUse` can come before the link. That call is not known, so the
/// loss is noted and the parent is unsure; the prompt stays past the
/// parent's own result and turn end until the subagent stops.
#[test]
fn a_grok_subagent_call_before_its_start_never_hides_a_prompt() {
    let tmp = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
    let dir = tmp.path().join("reports");
    let d = dir.as_path();
    grok_send(d, "parent-1", "UserPromptSubmit", serde_json::json!({}), T0);
    grok_pre(d, "parent-1", "spawn-child-1", false, T0 + 1);
    grok_pre(d, "child-1", "a-1", true, T0 + 2);
    grok_send(
        d,
        "parent-1",
        "SubagentStart",
        serde_json::json!({"subagentType": "explore", "subagentId": "child-1"}),
        T0 + 3,
    );
    grok_post(d, "parent-1", "spawn-child-1", false, T0 + 3);
    let record = grok_record(d, "parent-1", T0 + 3);
    assert!(record.grok.unsure);
    assert_eq!(record.grok.subagents, ["child-1"]);
    grok_pre(d, "parent-1", "own-1", false, T0 + 4);
    grok_prompt(d, "parent-1", T0 + 5);
    grok_post(d, "parent-1", "own-1", false, T0 + 6);
    grok_send(d, "parent-1", "Stop", serde_json::json!({}), T0 + 7);
    assert_eq!(grok_waits(d, "parent-1", T0 + 7), [T0 + 5]);
    // a-1's result proves nothing about the prompt either.
    grok_post(d, "child-1", "a-1", true, T0 + 8);
    assert_eq!(grok_waits(d, "parent-1", T0 + 8), [T0 + 5]);
    grok_subagent_stop(d, "child-1", T0 + 9);
    assert!(grok_waits(d, "parent-1", T0 + 9).is_empty());
    // The start linked it, so it is no orphan any more.
    let losses = std::fs::read_to_string(d.join(GROK_LOSSES_FILE)).unwrap();
    assert!(!losses.contains("child-1"), "{losses}");
}

/// A subagent no parent ever linked: its events are not counted, but every
/// Grok Build record turns unsure, and its prompt (on some parent) stays
/// past that parent's turn end until the subagent stops and the parent
/// moves on.
#[test]
fn an_unknown_grok_subagent_makes_every_record_unsure() {
    let tmp = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
    let dir = tmp.path().join("reports");
    let d = dir.as_path();
    grok_send(d, "parent-1", "UserPromptSubmit", serde_json::json!({}), T0);
    grok_send(d, "parent-2", "UserPromptSubmit", serde_json::json!({}), T0);
    grok_pre(d, "child-9", "z-1", true, T0 + 1);
    grok_pre(d, "parent-1", "own-1", false, T0 + 2);
    grok_prompt(d, "parent-1", T0 + 3);
    grok_post(d, "parent-1", "own-1", false, T0 + 4);
    grok_send(d, "parent-1", "Stop", serde_json::json!({}), T0 + 5);
    assert_eq!(grok_waits(d, "parent-1", T0 + 5), [T0 + 3]);
    grok_send(d, "parent-2", "PreCompact", serde_json::json!({}), T0 + 5);
    assert!(grok_record(d, "parent-2", T0 + 5).grok.unsure);
    // No record for the subagent.
    assert!(!d.join(file_name("grok", "child-9")).exists());
    grok_subagent_stop(d, "child-9", T0 + 6);
    grok_send(
        d,
        "parent-1",
        "Notification",
        serde_json::json!({"notificationType": "idle_prompt"}),
        T0 + 7,
    );
    assert!(grok_waits(d, "parent-1", T0 + 7).is_empty());
}

/// Two Grok Build sessions in one folder: a subagent of one never ends a
/// wait of the other (scenario B of the review).
#[test]
fn two_grok_sessions_in_one_folder_do_not_affect_each_other() {
    let tmp = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
    let dir = tmp.path().join("reports");
    let d = dir.as_path();
    grok_spawn(d, "parent-1", "child-1", T0);
    grok_spawn(d, "parent-2", "child-2", T0 + 1);
    grok_pre(d, "child-1", "a-1", true, T0 + 2);
    grok_pre(d, "child-2", "b-1", true, T0 + 2);
    grok_prompt(d, "parent-1", T0 + 2);
    grok_post(d, "child-2", "b-1", true, T0 + 3);
    assert_eq!(grok_waits(d, "parent-1", T0 + 3), [T0 + 2]);
    grok_pre(d, "child-2", "b-2", true, T0 + 4);
    grok_prompt(d, "parent-2", T0 + 4);
    grok_post(d, "child-1", "a-1", true, T0 + 5);
    assert!(grok_waits(d, "parent-1", T0 + 5).is_empty());
    assert_eq!(grok_waits(d, "parent-2", T0 + 5), [T0 + 4]);
}

/// Codex and Cursor records never carry the Grok Build field, whatever the
/// payload says.
#[test]
fn codex_and_cursor_records_carry_no_grok_fields() {
    let tmp = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
    let dir = tmp.path().join("reports");
    codex(
        &dir,
        codex_event(
            "UserPromptSubmit",
            serde_json::json!({"subagentType": "x", "subagentId": "y"}),
        ),
        T0,
    );
    codex(
        &dir,
        codex_event(
            "PreToolUse",
            serde_json::json!({"toolUseId": "t-1", "tool_use_id": "t-1"}),
        ),
        T0,
    );
    let payload = serde_json::json!({"conversation_id": "conv-1",
        "hook_event_name": "sessionStart", "cwd": "/work/project", "subagentType": "x",
        "subagentId": "y", "toolUseId": "t-1"});
    ingest(Harness::Cursor, payload.to_string().as_bytes(), &dir, T0).unwrap();
    let mut files = 0;
    for entry in std::fs::read_dir(&dir).unwrap().flatten() {
        let text = std::fs::read_to_string(entry.path()).unwrap();
        for field in [
            "subagents",
            "stoppedSubagents",
            "pendingCalls",
            "preSeen",
            "unsure",
            "lossSeenMs",
            "endedWaits",
            "calls",
            "unpaired",
        ] {
            assert!(!text.contains(field), "{text}");
        }
        files += 1;
    }
    assert_eq!(files, 2);
}

/// A subagent's turn end that is not `SubagentStop`, as Grok Build sends it
/// from inside the subagent.
fn grok_child_turn_end(dir: &Path, child: &str, name: &str, reason: &str, now: i64) {
    grok_send(
        dir,
        child,
        name,
        serde_json::json!({"subagentType": "explore", "reason": reason, "error": reason}),
        now,
    );
}

fn grok_interrupt(dir: &Path, id: &str, reason: &str, now: i64) {
    grok_send(
        dir,
        id,
        "StopCancelled",
        serde_json::json!({"reason": reason, "cancelledBy": "user"}),
        now,
    );
}

/// The session's own `Stop`, a new prompt and `Stop`, with no subagent
/// event in between: after it no wait of `id` is open.
fn grok_turns_clear(dir: &Path, id: &str, now: i64) {
    grok_send(dir, id, "Stop", serde_json::json!({}), now);
    grok_send(dir, id, "UserPromptSubmit", serde_json::json!({}), now + 1);
    grok_send(dir, id, "Stop", serde_json::json!({}), now + 2);
    assert!(
        grok_waits(dir, id, now + 2).is_empty(),
        "{id}: {:?}",
        grok_record(dir, id, now + 2)
    );
}

/// The review's case: Esc during a foreground subagent. Its turn end
/// (`StopCancelled`, or `StopFailure`) and the parent's user interrupt
/// unlink it, so a later unsure prompt ends at the next turn end instead of
/// staying for hours.
#[test]
fn a_grok_subagent_ended_by_stop_cancelled_or_failure_never_keeps_a_wait() {
    for end in ["StopCancelled", "StopFailure", "none"] {
        let tmp = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
        let dir = tmp.path().join("reports");
        let d = dir.as_path();
        grok_send(d, "parent-1", "UserPromptSubmit", serde_json::json!({}), T0);
        grok_spawn_call(d, "parent-1", "c", T0 + 1);
        grok_pre(d, "c", "a-1", true, T0 + 2);
        if end != "none" {
            grok_child_turn_end(d, "c", end, "user_interrupt", T0 + 3);
            let record = grok_record(d, "parent-1", T0 + 3);
            assert!(record.grok.subagents.is_empty(), "{end}");
            assert_eq!(record.grok.stopped_subagents, ["c"], "{end}");
            assert!(
                record.grok.pending_calls.iter().all(|p| p.agent.is_none()),
                "{end}"
            );
        }
        grok_interrupt(d, "parent-1", "user_interrupt", T0 + 4);
        let record = grok_record(d, "parent-1", T0 + 4);
        assert!(record.grok.subagents.is_empty(), "{end}");
        assert!(record.grok.pending_calls.is_empty(), "{end}");
        // A later turn: a result with no `PreToolUse` makes the record
        // unsure; the prompt is answered; the turn ends.
        grok_send(
            d,
            "parent-1",
            "UserPromptSubmit",
            serde_json::json!({}),
            T0 + 5,
        );
        grok_pre(d, "parent-1", "own-1", false, T0 + 6);
        grok_post(d, "parent-1", "unseen", false, T0 + 7);
        grok_prompt(d, "parent-1", T0 + 8);
        assert!(
            grok_record(d, "parent-1", T0 + 8).waits[0].unpaired,
            "{end}"
        );
        grok_post(d, "parent-1", "own-1", false, T0 + 9);
        grok_send(d, "parent-1", "Stop", serde_json::json!({}), T0 + 10);
        let record = grok_record(d, "parent-1", T0 + 10);
        assert!(
            record.waits.is_empty() && !record.grok.unsure,
            "{end}: {record:?}"
        );
    }
}

/// Only the user's interrupt cancels the subagents
/// (`coordinator.rs:1531-1562`); a turn cancelled for a declined
/// permission leaves a background subagent running and linked.
#[test]
fn only_a_grok_user_interrupt_unlinks_the_subagents() {
    let tmp = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
    let dir = tmp.path().join("reports");
    let d = dir.as_path();
    grok_send(d, "parent-1", "UserPromptSubmit", serde_json::json!({}), T0);
    grok_spawn(d, "parent-1", "bg", T0 + 1);
    grok_pre(d, "bg", "b-1", true, T0 + 2);
    grok_prompt(d, "parent-1", T0 + 3);
    grok_interrupt(d, "parent-1", "permission_rejected", T0 + 4);
    let record = grok_record(d, "parent-1", T0 + 4);
    assert_eq!(record.grok.subagents, ["bg"]);
    assert_eq!(grok_waits(d, "parent-1", T0 + 4), [T0 + 3]);
    grok_interrupt(d, "parent-1", "user_interrupt", T0 + 5);
    let record = grok_record(d, "parent-1", T0 + 5);
    assert!(record.grok.subagents.is_empty() && record.waits.is_empty());
    assert_eq!(record.grok.stopped_subagents, ["bg"]);
    // A workflow's subagent survives the interrupt: its next event links it
    // again.
    grok_pre(d, "bg", "b-2", true, T0 + 6);
    assert_eq!(grok_record(d, "parent-1", T0 + 6).grok.subagents, ["bg"]);
}

/// A background subagent waiting on a prompt sends nothing; the prompt
/// shows for at most [`SUBAGENT_SILENCE_MS`] after the subagents' last
/// event, on the card at once and on the record at the next write.
#[test]
fn a_silent_grok_subagent_keeps_its_wait_only_up_to_the_bound() {
    let tmp = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
    let dir = tmp.path().join("reports");
    let d = dir.as_path();
    grok_send(d, "parent-1", "UserPromptSubmit", serde_json::json!({}), T0);
    grok_spawn(d, "parent-1", "bg", T0 + 1);
    grok_pre(d, "bg", "b-1", true, T0 + 2);
    grok_prompt(d, "parent-1", T0 + 3);
    grok_send(d, "parent-1", "Stop", serde_json::json!({}), T0 + 4);
    let edge = T0 + 2 + SUBAGENT_SILENCE_MS;
    assert_eq!(grok_waits(d, "parent-1", edge), [T0 + 3]);
    assert!(grok_waits(d, "parent-1", edge + 1).is_empty());
    grok_send(d, "parent-1", "PreCompact", serde_json::json!({}), edge + 1);
    let record = grok_record(d, "parent-1", edge + 1);
    assert!(record.waits.is_empty() && record.grok.subagents.is_empty());
    assert!(record.grok.stopped_subagents.is_empty() && record.grok.pending_calls.is_empty());
}

/// Every state these tests reach, then the session's own `Stop`, prompt and
/// `Stop` past the bound with no subagent event in between: no wait stays.
#[test]
fn no_grok_wait_outlives_its_bound_from_the_hand_made_states() {
    type Build = fn(&Path) -> i64;
    let states: [(&str, Build); 9] = [
        ("unknown subagent", |d| {
            grok_send(d, "p", "UserPromptSubmit", serde_json::json!({}), T0);
            grok_pre(d, "orphan", "z-1", true, T0 + 1);
            grok_pre(d, "p", "own-1", false, T0 + 2);
            grok_prompt(d, "p", T0 + 3);
            T0 + 3
        }),
        ("lost PreToolUse", |d| {
            grok_send(d, "p", "UserPromptSubmit", serde_json::json!({}), T0);
            let holder = hold_grok_lock(d, "p", 2_300);
            let line = serde_json::json!({"hook_event_name": "PreToolUse", "sessionId": "p",
                "toolUseId": "lost"});
            let _ = ingest(Harness::Grok, line.to_string().as_bytes(), d, T0 + 1);
            holder.join().unwrap();
            grok_prompt(d, "p", T0 + 2);
            T0 + 2
        }),
        ("overflow", |d| {
            grok_send(d, "p", "UserPromptSubmit", serde_json::json!({}), T0);
            for i in 0..=MAX_PENDING_CALLS {
                grok_pre(d, "p", &format!("c{i}"), false, T0 + 1);
            }
            grok_prompt(d, "p", T0 + 2);
            T0 + 2
        }),
        ("background subagent asking", |d| {
            grok_send(d, "p", "UserPromptSubmit", serde_json::json!({}), T0);
            grok_spawn(d, "p", "bg", T0 + 1);
            grok_pre(d, "bg", "b-1", true, T0 + 2);
            grok_prompt(d, "p", T0 + 3);
            T0 + 3
        }),
        ("woken subagent, unsure", |d| {
            grok_send(d, "p", "UserPromptSubmit", serde_json::json!({}), T0);
            grok_spawn(d, "p", "c", T0 + 1);
            grok_subagent_stop(d, "c", T0 + 2);
            grok_pre(d, "c", "a-1", true, T0 + 3);
            grok_post(d, "c", "unseen", true, T0 + 4);
            grok_prompt(d, "p", T0 + 5);
            T0 + 5
        }),
        ("nested subagents", |d| {
            grok_send(d, "p", "UserPromptSubmit", serde_json::json!({}), T0);
            grok_spawn(d, "p", "c", T0 + 1);
            grok_send(
                d,
                "c",
                "SubagentStart",
                serde_json::json!({"subagentType": "explore", "subagentId": "g"}),
                T0 + 2,
            );
            grok_pre(d, "g", "g-1", true, T0 + 3);
            grok_prompt(d, "p", T0 + 4);
            T0 + 4
        }),
        ("unreadable losses file", |d| {
            grok_send(d, "p", "UserPromptSubmit", serde_json::json!({}), T0);
            std::fs::write(d.join(GROK_LOSSES_FILE), b"not json").unwrap();
            grok_prompt(d, "p", T0 + 1);
            T0 + 1
        }),
        ("subagent cancelled mid-call", |d| {
            grok_send(d, "p", "UserPromptSubmit", serde_json::json!({}), T0);
            grok_spawn_call(d, "p", "c", T0 + 1);
            grok_pre(d, "c", "a-1", true, T0 + 2);
            grok_prompt(d, "p", T0 + 3);
            grok_child_turn_end(d, "c", "StopCancelled", "permission_rejected", T0 + 4);
            T0 + 4
        }),
        ("no PreToolUse hooked", |d| {
            grok_send(d, "p", "UserPromptSubmit", serde_json::json!({}), T0);
            grok_prompt(d, "p", T0 + 1);
            grok_prompt(d, "p", T0 + 2);
            T0 + 2
        }),
    ];
    for (name, build) in states {
        let tmp = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
        let dir = tmp.path().join("reports");
        let d = dir.as_path();
        let last = build(d);
        assert!(
            !grok_waits(d, "p", last).is_empty(),
            "{name}: no wait to clear"
        );
        grok_turns_clear(d, "p", last + SUBAGENT_SILENCE_MS + 1);
    }
}

/// A prompt with nothing pending, once a `PreToolUse` was seen, is unpaired
/// (its call's `PreToolUse` was missed), so it outlasts the turn end while
/// a subagent runs.
#[test]
fn a_grok_prompt_with_no_pending_call_after_pre_tool_use_is_unpaired() {
    let tmp = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
    let dir = tmp.path().join("reports");
    let d = dir.as_path();
    grok_send(d, "parent-1", "UserPromptSubmit", serde_json::json!({}), T0);
    grok_spawn(d, "parent-1", "bg", T0 + 1);
    grok_pre(d, "parent-1", "own-1", false, T0 + 2);
    grok_post(d, "parent-1", "own-1", false, T0 + 3);
    grok_prompt(d, "parent-1", T0 + 4);
    assert!(grok_record(d, "parent-1", T0 + 4).waits[0].unpaired);
    grok_send(d, "parent-1", "Stop", serde_json::json!({}), T0 + 5);
    assert_eq!(grok_waits(d, "parent-1", T0 + 5), [T0 + 4]);
}

/// A losses file that cannot be read counts as a subagent with no known
/// parent (a turn end does not settle), and the event that found it
/// rewrites it, so the next turn end does.
#[test]
fn an_unreadable_grok_losses_file_blocks_one_settle_and_is_repaired() {
    let tmp = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
    let dir = tmp.path().join("reports");
    let d = dir.as_path();
    grok_send(d, "parent-1", "UserPromptSubmit", serde_json::json!({}), T0);
    grok_pre(d, "parent-1", "own-1", false, T0 + 1);
    grok_post(d, "parent-1", "unseen", false, T0 + 2);
    grok_prompt(d, "parent-1", T0 + 3);
    std::fs::write(d.join(GROK_LOSSES_FILE), b"not json").unwrap();
    grok_send(d, "parent-1", "Stop", serde_json::json!({}), T0 + 4);
    assert_eq!(grok_waits(d, "parent-1", T0 + 4), [T0 + 3]);
    assert!(matches!(read_losses(d, GROK_LOCK_BUDGET), Losses::Read(_)));
    grok_send(d, "parent-1", "Stop", serde_json::json!({}), T0 + 5);
    assert!(grok_waits(d, "parent-1", T0 + 5).is_empty());
}

/// The last subagent's stop settles the parent only once the parent's own
/// turn is over: while it still runs, its unsure prompt may be its own.
#[test]
fn the_last_grok_subagent_stop_settles_only_an_idle_parent() {
    for parent_idle in [false, true] {
        let tmp = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
        let dir = tmp.path().join("reports");
        let d = dir.as_path();
        grok_send(d, "parent-1", "UserPromptSubmit", serde_json::json!({}), T0);
        grok_spawn(d, "parent-1", "bg", T0 + 1);
        grok_pre(d, "parent-1", "own-1", false, T0 + 2);
        grok_post(d, "parent-1", "unseen", false, T0 + 3);
        grok_prompt(d, "parent-1", T0 + 4);
        if parent_idle {
            grok_send(d, "parent-1", "Stop", serde_json::json!({}), T0 + 5);
        }
        grok_subagent_stop(d, "bg", T0 + 6);
        let waits = grok_waits(d, "parent-1", T0 + 6);
        if parent_idle {
            assert!(waits.is_empty(), "the turn is over and no subagent is left");
        } else {
            assert_eq!(waits, [T0 + 4], "the parent's own prompt may still be open");
        }
    }
}

/// A prompt that could not be written is noted, and the session's next
/// write opens an unpaired wait at its time.
#[test]
fn a_lost_grok_prompt_is_noted_and_shown() {
    let tmp = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
    let dir = tmp.path().join("reports");
    let d = dir.as_path();
    grok_send(d, "parent-1", "UserPromptSubmit", serde_json::json!({}), T0);
    let holder = hold_grok_lock(d, "parent-1", 2_300);
    let line = serde_json::json!({"hook_event_name": "Notification", "sessionId": "parent-1",
        "notificationType": "permission_prompt"});
    assert!(ingest(Harness::Grok, line.to_string().as_bytes(), d, T0 + 1).is_err());
    holder.join().unwrap();
    grok_send(d, "parent-1", "PreCompact", serde_json::json!({}), T0 + 2);
    assert_eq!(grok_waits(d, "parent-1", T0 + 2), [T0 + 1]);
}
