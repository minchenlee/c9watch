//! Replays hook event files through `c9watch report` (roadmap M10).
//!
//! Every `tests/fixtures/hook-events/<set>/manifest.json` lists cases: a file
//! of hook payloads (one JSON object per line, as the harness writes it to
//! the hook's stdin) and the status c9watch must show after each line. Each
//! line goes through [`report::ingest`], the entry `c9watch report --from`
//! uses, into a temp report folder; then the adapter's session for the same
//! id is detected and enriched with those reports.
//!
//! The adapter fixture is built for the session id the events carry: a Codex
//! rollout or a Cursor transcript that stays mid-turn, held open by an
//! injected harness process, or a Grok Build 1.x session mid-turn whose
//! injected process is live. Nothing reads the real `~/.codex`, `~/.cursor`,
//! `~/.grok` or the real report folder.
//!
//! Sets:
//! - `captured-2026-12-04`: real Codex CLI 0.174.0 hook payloads from the
//!   owner's Mac, sanitized (see its `capture-notes.json`). Its expected
//!   statuses come from the capture notes (what Codex showed, what the owner
//!   did), not from running this code.
//! - `synthetic-from-docs`: payloads written by hand from the documentation,
//!   NOT captured; only the Cursor case is left (the Codex cases were
//!   replaced by the captured set).
//! - `synthetic-grok-build`: Grok Build 1.x payloads written by hand from
//!   its hook guide (open-source grok-build 2bdd1d6), NOT captured.
//!
//! An expected value is a status, `notWaitingForApproval` (no approval
//! prompt showed; after a turn end the idle status is the adapter's, which
//! the fixture keeps mid-turn), or `null`: not asserted, and then listed
//! with its reason in the case's `notAsserted`.

use super::agent_liveness::{OpenFileEvidence, OpenFileProbe};
use super::enrichment::enrich_detected_sessions_with_reports;
use super::report::{self, Harness, ReportSnapshot};
use super::source::{DetectionDiagnostics, SessionSource};
use super::SessionStatus;
use serde::Deserialize;
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Manifest {
    origin: String,
    cases: Vec<Case>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Case {
    name: String,
    harness: String,
    file: String,
    /// One entry per line, for the session the first line names.
    expected_status: Vec<Option<String>>,
    /// One list per line for other sessions the events name (a Codex
    /// subagent's thread), by session id.
    #[serde(default)]
    expected_status_of: BTreeMap<String, Vec<Option<String>>>,
    /// Why each `null` entry is not asserted.
    #[serde(default)]
    not_asserted: Vec<NotAsserted>,
    /// Lines where the expected (true) status is known to differ from what
    /// c9watch shows, and what it shows instead.
    #[serde(default)]
    known_mismatch: Vec<KnownMismatch>,
}

#[derive(Deserialize)]
struct NotAsserted {
    session: String,
    /// `"14"` or `"30-46"` (1-based line numbers).
    lines: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct KnownMismatch {
    session: String,
    lines: String,
    /// The status c9watch shows there today.
    adapter_shows: SessionStatus,
}

/// Whether `lines` (`"14"` or `"30-46"`) holds the 1-based `line`.
fn covers(lines: &str, line: usize) -> bool {
    let (a, b) = lines.split_once('-').unwrap_or((lines, lines));
    (a.parse::<usize>().unwrap()..=b.parse::<usize>().unwrap()).contains(&line)
}

/// Whether a row's status meets the manifest. With a known mismatch
/// (`adapter_shows`), the row must show exactly that and the expected status
/// must not hold, so the list fails when it goes stale either way.
fn check(
    want: &Expect,
    shows: &SessionStatus,
    adapter_shows: Option<&SessionStatus>,
) -> Result<(), String> {
    let holds = match want {
        Expect::Status(status) => shows == status,
        Expect::NotWaitingForApproval => *shows != SessionStatus::NeedsAttention,
    };
    match adapter_shows {
        Some(known) if shows != known => Err(format!(
            "listed as a known mismatch showing {known:?}, shows {shows:?}; if c9watch now \
             shows the expected status, remove the entry"
        )),
        Some(_) if holds => Err("a known mismatch that is no mismatch".into()),
        Some(_) => Ok(()),
        None if holds => Ok(()),
        None => Err(format!("expected {want:?}, shows {shows:?}")),
    }
}

/// What one manifest entry asserts.
#[derive(Debug, Clone, PartialEq)]
enum Expect {
    Status(SessionStatus),
    NotWaitingForApproval,
}

fn expect(case: &str, value: &Option<String>) -> Option<Expect> {
    let value = value.as_deref()?;
    Some(if value == "notWaitingForApproval" {
        Expect::NotWaitingForApproval
    } else {
        Expect::Status(
            serde_json::from_value(serde_json::Value::from(value))
                .unwrap_or_else(|e| panic!("{case}: {value}: {e}")),
        )
    })
}

impl Case {
    /// Every session the case asserts, with its expectations: the one the
    /// first line names first.
    fn sessions(&self, first_id: &str) -> Vec<(String, Vec<Option<Expect>>)> {
        let parse =
            |list: &Vec<Option<String>>| list.iter().map(|v| expect(&self.name, v)).collect();
        let mut out = vec![(first_id.to_string(), parse(&self.expected_status))];
        for (id, list) in &self.expected_status_of {
            out.push((id.to_ascii_lowercase(), parse(list)));
        }
        out
    }

    fn waits_anywhere(&self) -> bool {
        std::iter::once(&self.expected_status)
            .chain(self.expected_status_of.values())
            .flatten()
            .any(|v| v.as_deref() == Some("NeedsAttention"))
    }
}

fn sets_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/hook-events")
}

fn manifests() -> Vec<(PathBuf, Manifest)> {
    let mut sets: Vec<PathBuf> = std::fs::read_dir(sets_root())
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.join("manifest.json").is_file())
        .collect();
    sets.sort();
    sets.into_iter()
        .map(|dir| {
            let text = std::fs::read_to_string(dir.join("manifest.json")).unwrap();
            let manifest: Manifest =
                serde_json::from_str(&text).unwrap_or_else(|e| panic!("{}: {e}", dir.display()));
            (dir, manifest)
        })
        .collect()
}

struct FixedOpenFiles(OpenFileEvidence);

impl OpenFileProbe for FixedOpenFiles {
    fn scan(&mut self) -> OpenFileEvidence {
        self.0.clone()
    }
}

fn set_age(path: &Path, age: Duration) {
    std::fs::File::options()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(SystemTime::now() - age)
        .unwrap();
}

fn now_rfc3339(ago_secs: i64) -> String {
    (chrono::Utc::now() - chrono::Duration::seconds(ago_secs)).to_rfc3339()
}

/// Codex sessions that are mid-turn, with no pending tool call: `ids[0]`,
/// and each other id as a subagent thread spawned by it.
fn codex_detected(tmp: &Path, ids: &[String]) -> Vec<super::source::DetectedSession> {
    let threads: Vec<(&str, Option<&str>, bool)> = ids
        .iter()
        .enumerate()
        .map(|(i, id)| (id.as_str(), (i > 0).then(|| ids[0].as_str()), false))
        .collect();
    codex_tree_detected(tmp, &threads)
}

/// Codex threads `(id, parent, idle)`: a root when `parent` is `None`, else
/// a subagent thread spawned by `parent`; mid-turn, or with its turn
/// complete when `idle`. Rollout lines are stamped 5 s ago.
fn codex_tree_detected(
    tmp: &Path,
    threads: &[(&str, Option<&str>, bool)],
) -> Vec<super::source::DetectedSession> {
    let day = tmp.join(chrono::Local::now().format("%Y/%m/%d").to_string());
    std::fs::create_dir_all(&day).unwrap();
    let line = |kind: &str, payload: serde_json::Value| {
        serde_json::json!({"timestamp": now_rfc3339(5), "type": kind, "payload": payload})
            .to_string()
    };
    let mut names = HashSet::new();
    for (id, parent, idle) in threads {
        let name = format!("rollout-2026-12-04T10-00-00-{id}.jsonl");
        let source = match parent {
            None => serde_json::json!("cli"),
            Some(parent) => {
                serde_json::json!({"subagent": {"thread_spawn": {"parent_thread_id": parent}}})
            }
        };
        let mut lines = vec![
            line(
                "session_meta",
                serde_json::json!({"id": id, "cwd": "/tmp/hook-replay-codex", "source": source,
                    "originator": "codex-tui"}),
            ),
            line(
                "event_msg",
                serde_json::json!({"type": "user_message", "message": "hello"}),
            ),
            line("event_msg", serde_json::json!({"type": "task_started"})),
        ];
        if *idle {
            lines.push(line(
                "event_msg",
                serde_json::json!({"type": "task_complete"}),
            ));
        }
        let path = day.join(&name);
        std::fs::write(&path, lines.join("\n") + "\n").unwrap();
        set_age(&path, Duration::from_secs(60));
        names.insert(name);
    }
    let mut source = super::codex::CodexSessionSource::at_root(tmp.to_path_buf())
        .with_process_probe(Box::new(FixedOpenFiles(OpenFileEvidence::Open(names))));
    source.detect().unwrap().0
}

/// A Grok Build 1.x session `id` that is mid-turn (a tool started 30 s
/// ago, no permission check open), its process live since an hour ago.
fn grok_detected(tmp: &Path, id: &str) -> Vec<super::source::DetectedSession> {
    use super::adapters::grok_build::test_support::{event, processes, write_v1_session};
    let now_ms = chrono::Utc::now().timestamp_millis();
    let pid = 43_003;
    let events = [
        event(
            "turn_started",
            now_ms,
            60_000,
            serde_json::json!({"session_id": id, "turn_number": 1, "model_id": "m",
                "yolo_mode": false, "conversation_message_count": 1,
                "session_relationship": "primary", "schema_version": "1.0"}),
        ),
        event(
            "tool_started",
            now_ms,
            30_000,
            serde_json::json!({"tool_name": "run_terminal_cmd"}),
        ),
    ];
    let home = tmp.join("home");
    write_v1_session(&home, id, pid, now_ms, 120_000, &events);
    let table = processes(&[(pid, (now_ms / 1000 - 3600) as u64, false)]);
    super::adapters::grok_build::detect_with(&home, now_ms, &table)
}

fn harness_of(case: &Case) -> Harness {
    match case.harness.as_str() {
        "codex" => Harness::Codex,
        "cursor" => Harness::Cursor,
        "grok" => Harness::Grok,
        other => panic!("{}: unknown harness {other}", case.name),
    }
}

/// A Cursor Agent CLI session `id` that is mid-turn.
fn cursor_detected(tmp: &Path, id: &str) -> Vec<super::source::DetectedSession> {
    let dir = tmp
        .join("hook-replay-cursor")
        .join("agent-transcripts")
        .join(id);
    std::fs::create_dir_all(&dir).unwrap();
    let transcript = dir.join(format!("{id}.jsonl"));
    let user = serde_json::json!({"role": "user", "message": {"content": [{"type": "text",
        "text": "<user_query>\nfix it\n</user_query>"}]}});
    let assistant = serde_json::json!({"role": "assistant", "message": {"content": [
        {"type": "text", "text": "on it"}]}});
    std::fs::write(&transcript, format!("{user}\n{assistant}\n")).unwrap();
    set_age(&transcript, Duration::from_secs(60));
    let chats = tmp.join("cli-chats");
    std::fs::create_dir_all(chats.join("0b5e5d5b0ec0f4f2f7f5a1c3b0d0c0de").join(id)).unwrap();
    let mut source = super::cursor::CursorSessionSource::at_root(tmp.to_path_buf())
        .with_process_probe(
            Box::new(FixedOpenFiles(OpenFileEvidence::Open(HashSet::from([
                id.to_string()
            ])))),
            chats,
        );
    source.detect().unwrap().0
}

fn replay(set: &Path, case: &Case) {
    let harness = harness_of(case);
    let lines = event_lines(set, case);
    let first: report::HarnessPayload = serde_json::from_str(&lines[0]).unwrap();
    let id = report::harness_session_id(harness, &first)
        .unwrap_or_else(|| panic!("{}: the first event names no session", case.name));
    let expected = case.sessions(&id);
    for (session, list) in &expected {
        assert_eq!(
            lines.len(),
            list.len(),
            "{} ({session}): one expected entry per event line",
            case.name
        );
    }

    let tmp = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
    let reports_dir = tmp.path().join("reports");
    let ids: Vec<String> = expected.iter().map(|(id, _)| id.clone()).collect();
    let detected = match harness {
        Harness::Codex => codex_detected(tmp.path(), &ids),
        Harness::Cursor => cursor_detected(tmp.path(), &id),
        Harness::Grok => grok_detected(tmp.path(), &id),
        // No adapter: its rows are tested in `cli::report`.
        Harness::Qwen => unreachable!("no replay set for Qwen Code"),
    };
    let start = chrono::Utc::now().timestamp_millis();
    let mut asserted = 0;
    for (i, line) in lines.iter().enumerate() {
        let now = start + i as i64;
        report::ingest(harness, line.as_bytes(), &reports_dir, now)
            .unwrap_or_else(|e| panic!("{} line {}: {e}", case.name, i + 1));
        let reports = ReportSnapshot::load(&reports_dir, now);
        let (sessions, _) = enrich_detected_sessions_with_reports(
            detected.clone(),
            DetectionDiagnostics::default(),
            &reports,
        )
        .unwrap();
        for (session_id, list) in &expected {
            let Some(want) = &list[i] else { continue };
            let session = sessions
                .iter()
                .find(|s| s.id == *session_id)
                .unwrap_or_else(|| {
                    panic!(
                        "{} line {}: session {session_id} not listed",
                        case.name,
                        i + 1
                    )
                });
            let at = format!(
                "{} line {} ({}), session {session_id}",
                case.name,
                i + 1,
                first_event_name(line)
            );
            let mismatch = case
                .known_mismatch
                .iter()
                .find(|m| m.session.eq_ignore_ascii_case(session_id) && covers(&m.lines, i + 1));
            if let Err(e) = check(want, &session.status, mismatch.map(|m| &m.adapter_shows)) {
                panic!("{at}: {e}");
            }
            asserted += 1;
        }
    }
    assert!(asserted > 0, "{}: nothing asserted", case.name);
}

fn event_lines(set: &Path, case: &Case) -> Vec<String> {
    std::fs::read_to_string(set.join(&case.file))
        .unwrap()
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(str::to_string)
        .collect()
}

fn first_event_name(line: &str) -> String {
    serde_json::from_str::<report::HarnessPayload>(line)
        .ok()
        .and_then(|p| p.hook_event_name)
        .unwrap_or_default()
}

#[test]
fn hook_event_files_replay_to_the_expected_status() {
    let sets = manifests();
    assert!(!sets.is_empty(), "no hook event sets");
    let mut harnesses = HashSet::new();
    for (dir, manifest) in &sets {
        assert!(!manifest.cases.is_empty(), "{}: no cases", dir.display());
        for case in &manifest.cases {
            harnesses.insert(case.harness.clone());
            replay(dir, case);
        }
    }
    // Cursor is no longer a target (replaced by Grok Build); Codex must stay.
    assert!(harnesses.contains("codex"));
}

/// The captured set is replayed, covers the five scenarios M10 needs from
/// real data, and every entry it does not assert says why.
#[test]
fn the_captured_codex_set_is_replayed_and_explains_what_it_skips() {
    let sets = manifests();
    let (dir, captured) = sets
        .iter()
        .find(|(_, m)| m.origin == "captured")
        .expect("a captured hook event set");
    let files: HashSet<&str> = captured.cases.iter().map(|c| c.file.as_str()).collect();
    for needed in [
        "codex/approval-approved.jsonl",
        "codex/approval-denied.jsonl",
        "codex/apply-patch-approval.jsonl",
        "codex/tools-without-approval.jsonl",
        "codex/subagent-denied-then-approved.jsonl",
    ] {
        assert!(files.contains(needed), "{needed} is not replayed");
    }
    for (dir, manifest) in &sets {
        for case in &manifest.cases {
            let lines = event_lines(dir, case);
            let first: report::HarnessPayload = serde_json::from_str(&lines[0]).unwrap();
            let harness = harness_of(case);
            let id = report::harness_session_id(harness, &first).unwrap();
            for (session, list) in case.sessions(&id) {
                for (i, value) in list.iter().enumerate() {
                    if value.is_some() {
                        continue;
                    }
                    let line = i + 1;
                    let listed = case.not_asserted.iter().any(|n| {
                        n.session.eq_ignore_ascii_case(&session) && covers(&n.lines, line)
                    });
                    assert!(
                        listed,
                        "{}: line {line} of {session} is not asserted and not explained",
                        case.name
                    );
                }
            }
        }
    }
    let _ = dir;
}

/// The synthetic set must say what it is: its folder name and its
/// manifest both name it synthetic, so it is never taken for a capture.
#[test]
fn synthetic_sets_are_labelled() {
    for (dir, manifest) in manifests() {
        let folder = dir.file_name().unwrap().to_string_lossy().to_string();
        assert_eq!(
            folder.starts_with("synthetic"),
            manifest.origin.starts_with("synthetic"),
            "{folder}: folder name and manifest origin disagree"
        );
        assert!(
            manifest.origin == "synthetic-from-docs" || manifest.origin == "captured",
            "{folder}: origin must be synthetic-from-docs or captured"
        );
    }
    assert!(
        !Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/corpus/hook-events")
            .exists(),
        "hook events are not corpus records"
    );
}

/// Every case that enters a wait also leaves it, and a case with no
/// approval never waits: the acceptance in one place.
#[test]
fn waits_are_entered_left_and_never_invented() {
    for (dir, manifest) in manifests() {
        for case in &manifest.cases {
            let text = std::fs::read_to_string(dir.join(&case.file)).unwrap();
            // Codex `PermissionRequest`; Grok Build `Notification` of type
            // `permission_prompt`.
            let asks =
                text.contains("\"PermissionRequest\"") || text.contains("\"permission_prompt\"");
            assert_eq!(
                asks,
                case.waits_anywhere(),
                "{}: a wait only where approval is asked",
                case.name
            );
            for list in
                std::iter::once(&case.expected_status).chain(case.expected_status_of.values())
            {
                let last = list.iter().rev().flatten().next();
                assert_ne!(
                    last.map(String::as_str),
                    Some("NeedsAttention"),
                    "{}: the wait must end",
                    case.name
                );
            }
        }
    }
}

/// Grok Build's bound on a wait (docs/report.md, "How long a wait can
/// show"): from every state a Grok Build case reaches, after each of its
/// lines, the root sessions' own `Stop`, a new prompt and `Stop`, with no
/// subagent event in between and more than [`report::SUBAGENT_SILENCE_MS`]
/// after the last event, leave no wait open anywhere.
#[test]
fn no_grok_wait_outlives_its_bound_from_any_replayed_state() {
    let mut states = 0;
    for (dir, manifest) in manifests() {
        for case in manifest.cases.iter().filter(|c| c.harness == "grok") {
            let lines = event_lines(&dir, case);
            for k in 1..=lines.len() {
                let tmp =
                    tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
                let reports_dir = tmp.path().join("reports");
                let start = 1_800_000_000_000_i64;
                let mut roots = Vec::new();
                let mut children = HashSet::new();
                for (i, line) in lines[..k].iter().enumerate() {
                    report::ingest(
                        Harness::Grok,
                        line.as_bytes(),
                        &reports_dir,
                        start + i as i64,
                    )
                    .unwrap();
                    let payload: report::HarnessPayload = serde_json::from_str(line).unwrap();
                    let id = report::harness_session_id(Harness::Grok, &payload).unwrap();
                    if let Some(child) = payload.subagent_id.clone() {
                        children.insert(child);
                    }
                    if payload.subagent_type.is_some()
                        && payload.hook_event_name.as_deref() != Some("SubagentStart")
                    {
                        children.insert(id.clone());
                    }
                    if !roots.contains(&id) {
                        roots.push(id);
                    }
                }
                roots.retain(|id| !children.contains(id));
                let after = start + k as i64 + report::SUBAGENT_SILENCE_MS + 1;
                for (n, name) in ["Stop", "UserPromptSubmit", "Stop"].iter().enumerate() {
                    for root in &roots {
                        let line = serde_json::json!({"hook_event_name": name, "sessionId": root})
                            .to_string();
                        report::ingest(
                            Harness::Grok,
                            line.as_bytes(),
                            &reports_dir,
                            after + n as i64,
                        )
                        .unwrap();
                    }
                }
                let reports = ReportSnapshot::load(&reports_dir, after + 3);
                for root in &roots {
                    if let Some(record) =
                        reports.for_session(super::SessionProvider::GrokBuild, root)
                    {
                        assert!(
                            record.open_waits().is_empty(),
                            "{} after line {k}: {root} still waits: {record:?}",
                            case.name
                        );
                    }
                }
                states += 1;
            }
        }
    }
    assert!(states > 50, "only {states} states replayed");
}

/// The captured subagent case through the whole pipeline, with the app's
/// own notification and alert code unchanged: each approval prompt of the
/// subagent (lines 14 and 30) shows on the subagent's row only and gives
/// one notification and one `waiting` alert, on that row. The parent's row
/// never shows NeedsAttention.
#[test]
fn a_captured_subagent_prompt_notifies_and_alerts_on_its_own_row() {
    use super::alerts::{run_alert_poll, AlertRules, AlertState};
    use super::transitions::notification_transitions;
    let parent = "00000000-0000-7000-8000-000000000027";
    let child = "00000000-0000-7000-8000-000000000034";
    let set = sets_root().join("captured-2026-12-04");
    let lines: Vec<String> =
        std::fs::read_to_string(set.join("codex/subagent-denied-then-approved.jsonl"))
            .unwrap()
            .lines()
            .map(str::to_string)
            .collect();
    let tmp = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
    let reports_dir = tmp.path().join("reports");
    let detected = codex_detected(tmp.path(), &[parent.to_string(), child.to_string()]);
    let rules = AlertRules {
        waiting: true,
        waiting_minutes: 1,
        ..AlertRules::default()
    };
    let mut alerts = AlertState::default();
    let mut prev = std::collections::HashMap::new();
    let mut notified = Vec::new();
    let mut alerted = Vec::new();
    let start = chrono::Utc::now().timestamp_millis();
    for (i, line) in lines.iter().enumerate() {
        let now = start + i as i64;
        report::ingest(Harness::Codex, line.as_bytes(), &reports_dir, now).unwrap();
        let (sessions, _) = enrich_detected_sessions_with_reports(
            detected.clone(),
            DetectionDiagnostics::default(),
            &ReportSnapshot::load(&reports_dir, now),
        )
        .unwrap();
        for s in notification_transitions(&mut prev, i == 0, &sessions) {
            notified.push((i + 1, s.id.clone()));
        }
        let needing: Vec<&str> = sessions
            .iter()
            .filter(|s| s.status == SessionStatus::NeedsAttention)
            .map(|s| s.id.as_str())
            .collect();
        assert!(needing.is_empty() || needing == [child], "line {}", i + 1);
        run_alert_poll(&mut alerts, &rules, &sessions, None, now, |_, _| {});
        run_alert_poll(
            &mut alerts,
            &rules,
            &sessions,
            None,
            now + 61_000,
            |s, _| alerted.push((i + 1, s.id.clone())),
        );
    }
    assert_eq!(notified, [(14, child.to_string()), (30, child.to_string())]);
    assert!(!alerted.is_empty());
    assert!(alerted.iter().all(|(_, id)| id == child), "{alerted:?}");
}

/// A Codex parent and its subagents through the whole pipeline (detection,
/// reports, the app's unchanged notification and alert code). Each listed
/// row is `(id, parent, idle)`; events are fed a second apart.
struct Pipeline {
    notified: Vec<String>,
    /// Per event, the rows showing NeedsAttention.
    needing: Vec<Vec<String>>,
    /// Per event, the parent row's status (the first listed root).
    root_status: Vec<SessionStatus>,
    alerted: Vec<String>,
}

fn run_pipeline(
    threads: &[(&str, Option<&str>, bool)],
    listed: &[&str],
    events: &[String],
) -> Pipeline {
    use super::alerts::{run_alert_poll, AlertRules, AlertState};
    use super::transitions::notification_transitions;
    let rules = AlertRules {
        waiting: true,
        waiting_minutes: 1,
        ..AlertRules::default()
    };
    let tmp = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
    let dir = tmp.path().join("reports");
    let mut detected = codex_tree_detected(tmp.path(), threads);
    detected.retain(|d| {
        d.identity()
            .is_some_and(|i| listed.contains(&i.session_id.as_str()))
    });
    let root = threads[0].0;
    let poll = |now: i64| {
        enrich_detected_sessions_with_reports(
            detected.clone(),
            DetectionDiagnostics::default(),
            &ReportSnapshot::load(&dir, now),
        )
        .unwrap()
        .0
    };
    let mut prev = std::collections::HashMap::new();
    let mut alerts = AlertState::default();
    let mut out = Pipeline {
        notified: Vec::new(),
        needing: Vec::new(),
        root_status: Vec::new(),
        alerted: Vec::new(),
    };
    let start = chrono::Utc::now().timestamp_millis();
    let sessions = poll(start);
    notification_transitions(&mut prev, true, &sessions);
    run_alert_poll(&mut alerts, &rules, &sessions, None, start, |_, _| {});
    for (i, event) in events.iter().enumerate() {
        let now = start + (i as i64 + 1) * 1000;
        report::ingest(Harness::Codex, event.as_bytes(), &dir, now).unwrap();
        let sessions = poll(now);
        out.notified.extend(
            notification_transitions(&mut prev, false, &sessions)
                .into_iter()
                .map(|s| s.id.clone()),
        );
        out.needing.push(
            sessions
                .iter()
                .filter(|s| s.status == SessionStatus::NeedsAttention)
                .map(|s| s.id.clone())
                .collect(),
        );
        if let Some(s) = sessions.iter().find(|s| s.id == root) {
            out.root_status.push(s.status.clone());
        }
        run_alert_poll(&mut alerts, &rules, &sessions, None, now, |_, _| {});
    }
    // A minute after the last event: one `waiting` alert per open wait.
    let later = start + (events.len() as i64 + 1) * 1000 + 60_000;
    run_alert_poll(&mut alerts, &rules, &poll(later), None, later, |s, _| {
        out.alerted.push(s.id.clone())
    });
    out.alerted.sort();
    out
}

const PARENT: &str = "00000000-0000-7000-8000-000000000027";
const CHILD: &str = "00000000-0000-7000-8000-000000000034";
const SECOND: &str = "00000000-0000-7000-8000-0000000000bb";
const GRAND: &str = "00000000-0000-7000-8000-0000000000cc";

fn captured_line(file: &str, n: usize) -> String {
    std::fs::read_to_string(sets_root().join("captured-2026-12-04/codex").join(file))
        .unwrap()
        .lines()
        .nth(n - 1)
        .unwrap()
        .to_string()
}

/// approval-approved.jsonl's main-thread PermissionRequest (line 6) moved
/// onto the captured parent: the parent's own prompt.
fn parent_ask() -> String {
    let mut v: serde_json::Value =
        serde_json::from_str(&captured_line("approval-approved.jsonl", 6)).unwrap();
    let p: serde_json::Value =
        serde_json::from_str(&captured_line("subagent-denied-then-approved.jsonl", 1)).unwrap();
    v["session_id"] = p["session_id"].clone();
    v["transcript_path"] = p["transcript_path"].clone();
    v.to_string()
}

/// The captured subagent's PermissionRequest (line 14), moved onto `id`.
fn subagent_ask(id: &str) -> String {
    captured_line("subagent-denied-then-approved.jsonl", 14).replace(CHILD, id)
}

fn sorted(ids: &[&str]) -> Vec<String> {
    let mut v: Vec<String> = ids.iter().map(|s| s.to_string()).collect();
    v.sort();
    v
}

/// A subagent's prompt notifies once, on the subagent's row, and the
/// parent's row is not changed by it: parent working, parent idle, parent
/// already waiting for its own prompt. Recombined from captured lines.
#[test]
fn a_subagent_prompt_notifies_once_and_leaves_the_parent_row() {
    use SessionStatus::{NeedsAttention as Na, WaitingForInput as Idle, Working};
    for (idle, own_prompt, before) in [
        (false, false, Working),
        (true, false, Idle),
        (false, true, Na),
    ] {
        let mut events = Vec::new();
        if own_prompt {
            events.push(parent_ask());
        }
        events.push(subagent_ask(CHILD));
        let run = run_pipeline(
            &[(PARENT, None, idle), (CHILD, Some(PARENT), false)],
            &[PARENT, CHILD],
            &events,
        );
        let mut want = Vec::new();
        if own_prompt {
            want.push(PARENT.to_string());
        }
        want.push(CHILD.to_string());
        assert_eq!(run.notified, want, "parent {before:?}");
        assert_eq!(run.root_status.last(), Some(&before), "parent {before:?}");
        let mut waiting = vec![CHILD];
        if own_prompt {
            waiting.push(PARENT);
        }
        assert_eq!(
            sorted(
                &run.needing
                    .last()
                    .unwrap()
                    .iter()
                    .map(String::as_str)
                    .collect::<Vec<_>>()
            ),
            sorted(&waiting)
        );
        // The `waiting` rule also covers an idle parent (its own
        // WaitingForInput), as on main; nothing else alerts.
        let mut alerting = waiting.clone();
        if idle {
            alerting.push(PARENT);
        }
        assert_eq!(run.alerted, sorted(&alerting), "parent {before:?}");
    }
}

/// Every prompt notifies once on the row that asked: a second subagent
/// asking while the first waits, then the parent's own prompt while both
/// wait (the parent's row was never changed by them, so its own prompt is
/// a plain `Working → NeedsAttention`).
#[test]
fn a_second_subagent_and_the_parents_own_prompt_each_notify_once() {
    let run = run_pipeline(
        &[
            (PARENT, None, false),
            (CHILD, Some(PARENT), false),
            (SECOND, Some(PARENT), false),
        ],
        &[PARENT, CHILD, SECOND],
        &[subagent_ask(CHILD), subagent_ask(SECOND), parent_ask()],
    );
    assert_eq!(run.notified, [CHILD, SECOND, PARENT]);
    assert_eq!(
        run.needing.iter().map(Vec::len).collect::<Vec<_>>(),
        [1, 2, 3]
    );
    assert_eq!(
        run.root_status,
        [
            SessionStatus::Working,
            SessionStatus::Working,
            SessionStatus::NeedsAttention
        ]
    );
    assert_eq!(run.alerted, sorted(&[PARENT, CHILD, SECOND]));
}

/// Depth 2, and a subagent whose parent is not listed (a filter, a hidden
/// session): the row that asked notifies once; no other row changes.
#[test]
fn a_grandchild_or_an_orphan_subagent_notifies_once() {
    let run = run_pipeline(
        &[
            (PARENT, None, false),
            (CHILD, Some(PARENT), false),
            (GRAND, Some(CHILD), false),
        ],
        &[PARENT, CHILD, GRAND],
        &[subagent_ask(GRAND)],
    );
    assert_eq!(run.notified, [GRAND]);
    assert_eq!(run.needing, [vec![GRAND.to_string()]]);
    assert_eq!(run.alerted, [GRAND]);

    let run = run_pipeline(
        &[(PARENT, None, false), (CHILD, Some(PARENT), false)],
        &[CHILD],
        &[subagent_ask(CHILD)],
    );
    assert_eq!(run.notified, [CHILD]);
    assert_eq!(run.alerted, [CHILD]);
}

/// The `waiting` alert for a reported wait counts from the wait's own
/// start (`last_message_ms`), not from the rollout's last line (5 s
/// earlier here): with a 1-minute rule it does not fire 59 s after the
/// prompt, and fires at 60 s.
#[test]
fn a_reported_wait_alerts_from_its_own_start() {
    use super::alerts::{run_alert_poll, AlertRules, AlertState};
    let rules = AlertRules {
        waiting: true,
        waiting_minutes: 1,
        ..AlertRules::default()
    };
    let tmp = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
    let dir = tmp.path().join("reports");
    let detected = codex_tree_detected(
        tmp.path(),
        &[(PARENT, None, false), (CHILD, Some(PARENT), false)],
    );
    let poll = |now: i64| {
        enrich_detected_sessions_with_reports(
            detected.clone(),
            DetectionDiagnostics::default(),
            &ReportSnapshot::load(&dir, now),
        )
        .unwrap()
        .0
    };
    let since = chrono::Utc::now().timestamp_millis();
    report::ingest(Harness::Codex, subagent_ask(CHILD).as_bytes(), &dir, since).unwrap();
    let child = poll(since).into_iter().find(|s| s.id == CHILD).unwrap();
    assert_eq!(child.last_message_ms, Some(since));
    let mut alerts = AlertState::default();
    let mut fired = Vec::new();
    for at in [0, 59_000, 60_000, 61_000] {
        run_alert_poll(
            &mut alerts,
            &rules,
            &poll(since + at),
            None,
            since + at,
            |s, a| fired.push((at, s.id.clone(), a.since_ms)),
        );
    }
    assert_eq!(fired, [(60_000, CHILD.to_string(), Some(since))]);
}

/// One synthetic Grok Build payload (shaped like the hook envelope of
/// grok-build 2bdd1d6) for session `id`.
fn grok_line(id: &str, name: &str, extra: serde_json::Value) -> String {
    let mut payload = serde_json::json!({"hook_event_name": name, "sessionId": id,
        "session_id": id, "cwd": "/work/project"});
    payload
        .as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    payload.to_string()
}

/// Grok Build sessions `ids` (1.x, mid-turn, each in its own home) fed
/// `events` a second apart through the reports and the app's unchanged
/// notification code: the rows notified, and per event the rows showing
/// NeedsAttention.
fn grok_pipeline(ids: &[&str], events: &[String]) -> (Vec<String>, Vec<Vec<String>>) {
    use super::transitions::notification_transitions;
    let tmp = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
    let dir = tmp.path().join("reports");
    let mut detected = Vec::new();
    for (i, id) in ids.iter().enumerate() {
        let home = tmp.path().join(format!("h{i}"));
        detected.extend(grok_detected(&home, id));
    }
    let poll = |now: i64| {
        enrich_detected_sessions_with_reports(
            detected.clone(),
            DetectionDiagnostics::default(),
            &ReportSnapshot::load(&dir, now),
        )
        .unwrap()
        .0
    };
    let mut prev = std::collections::HashMap::new();
    let start = chrono::Utc::now().timestamp_millis();
    let first = poll(start);
    assert_eq!(first.len(), ids.len());
    notification_transitions(&mut prev, true, &first);
    let (mut notified, mut needing) = (Vec::new(), Vec::new());
    for (i, event) in events.iter().enumerate() {
        let now = start + (i as i64 + 1) * 1000;
        report::ingest(Harness::Grok, event.as_bytes(), &dir, now).unwrap();
        let sessions = poll(now);
        // A subagent never becomes a row of its own.
        assert_eq!(sessions.len(), ids.len(), "event {}", i + 1);
        notified.extend(
            notification_transitions(&mut prev, false, &sessions)
                .into_iter()
                .map(|s| s.id.clone()),
        );
        needing.push(
            sessions
                .iter()
                .filter(|s| s.status == SessionStatus::NeedsAttention)
                .map(|s| s.id.clone())
                .collect(),
        );
    }
    (notified, needing)
}

const GROK_P: &str = "01b6e4c2-0000-7000-8000-0000000000b1";
const GROK_Q: &str = "01b6e4c2-0000-7000-8000-0000000000b2";
const GROK_C: &str = "01b6e4c2-0000-7000-8000-0000000000c1";
const GROK_D: &str = "01b6e4c2-0000-7000-8000-0000000000c2";

/// The parent's `spawn_subagent` call (`PreToolUse`), the `SubagentStart`
/// it leads to and the call's result (a background subagent).
fn grok_spawn(parent: &str, child: &str) -> [String; 3] {
    let call = format!("spawn-{child}");
    [
        grok_line(
            parent,
            "PreToolUse",
            serde_json::json!({"toolName": "spawn_subagent", "toolUseId": call}),
        ),
        grok_line(
            parent,
            "SubagentStart",
            serde_json::json!({"subagentType": "explore", "subagentId": child}),
        ),
        grok_line(
            parent,
            "PostToolUse",
            serde_json::json!({"toolName": "spawn_subagent", "toolUseId": call}),
        ),
    ]
}

fn grok_ask(id: &str) -> String {
    grok_line(
        id,
        "Notification",
        serde_json::json!({"notificationType": "permission_prompt"}),
    )
}

/// A tool event of a call of session `id` (`child`: inside a subagent).
fn grok_call(id: &str, name: &str, call: &str, child: bool) -> String {
    let mut extra = serde_json::json!({"toolName": "run_terminal_command",
        "toolUseId": call});
    if child {
        extra["subagentType"] = "explore".into();
    }
    grok_line(id, name, extra)
}

fn grok_pre(id: &str, call: &str, child: bool) -> String {
    grok_call(id, "PreToolUse", call, child)
}

fn grok_post(id: &str, call: &str, child: bool) -> String {
    grok_call(id, "PostToolUse", call, child)
}

/// Grok Build scenario A: the parent waits on a subagent's prompt, it is
/// answered and the subagent goes on (the wait ends at that call's result),
/// then a second real prompt opens: it shows NeedsAttention and notifies
/// once, until the result of the call it was about.
#[test]
fn a_grok_prompt_after_an_answered_subagent_prompt_shows_and_notifies_once() {
    let mut events = grok_spawn(GROK_P, GROK_C).to_vec();
    events.extend([
        grok_pre(GROK_C, "a-1", true),
        grok_ask(GROK_P),
        grok_post(GROK_C, "a-1", true),
        grok_pre(GROK_C, "a-2", true),
        grok_ask(GROK_P),
        grok_post(GROK_C, "a-2", true),
    ]);
    let (notified, needing) = grok_pipeline(&[GROK_P], &events);
    let p = || vec![GROK_P.to_string()];
    let none = Vec::new;
    assert_eq!(
        needing,
        [
            none(),
            none(),
            none(),
            none(),
            p(),
            none(),
            none(),
            p(),
            none()
        ]
    );
    // One notification per real prompt: the second one notifies on its own.
    assert_eq!(notified, [GROK_P, GROK_P]);
}

/// Grok Build scenario B: a subagent of another Grok Build session in the
/// same folder goes on while the parent waits: the parent's prompt still
/// shows and notifies once, and the other session is not touched.
#[test]
fn a_grok_subagent_of_another_session_does_not_hide_a_prompt() {
    let mut events = grok_spawn(GROK_P, GROK_C).to_vec();
    events.extend(grok_spawn(GROK_Q, GROK_D));
    events.extend([
        grok_pre(GROK_C, "a-1", true),
        grok_pre(GROK_D, "b-1", true),
        grok_ask(GROK_P),
        grok_post(GROK_D, "b-1", true),
        grok_pre(GROK_D, "b-2", true),
        grok_post(GROK_D, "b-2", true),
        grok_post(GROK_C, "a-1", true),
    ]);
    let (notified, needing) = grok_pipeline(&[GROK_P, GROK_Q], &events);
    let p = || vec![GROK_P.to_string()];
    let none = Vec::new;
    let mut expected = vec![none(); 8];
    expected.extend([p(), p(), p(), p(), none()]);
    assert_eq!(needing, expected);
    assert_eq!(notified, [GROK_P]);
}

/// Grok Build, parallel subagents: one is prompted while the other finishes
/// tools that need no approval: the row stays NeedsAttention, notified
/// once, until the prompted call has its result.
#[test]
fn a_grok_prompt_stays_while_a_parallel_subagent_finishes_tools() {
    let mut events = grok_spawn(GROK_P, GROK_C).to_vec();
    events.extend(grok_spawn(GROK_P, GROK_D));
    events.extend([
        grok_pre(GROK_C, "a-1", true),
        grok_pre(GROK_D, "b-1", true),
        grok_ask(GROK_P),
        grok_post(GROK_D, "b-1", true),
        grok_pre(GROK_D, "b-2", true),
        grok_post(GROK_D, "b-2", true),
        grok_post(GROK_C, "a-1", true),
    ]);
    let (notified, needing) = grok_pipeline(&[GROK_P], &events);
    let p = || vec![GROK_P.to_string()];
    let none = Vec::new;
    let mut expected = vec![none(); 8];
    expected.extend([p(), p(), p(), p(), none()]);
    assert_eq!(needing, expected);
    assert_eq!(notified, [GROK_P]);
}

/// Grok Build: the parent's own prompt while a background subagent finishes
/// tools stays, notified once, until the parent's own call has its result.
#[test]
fn a_grok_parent_prompt_stays_while_a_background_subagent_works() {
    let mut events = grok_spawn(GROK_P, GROK_C).to_vec();
    events.extend([
        grok_pre(GROK_C, "a-1", true),
        grok_pre(GROK_P, "own-1", false),
        grok_ask(GROK_P),
        grok_post(GROK_C, "a-1", true),
        grok_pre(GROK_C, "a-2", true),
        grok_post(GROK_C, "a-2", true),
        grok_post(GROK_P, "own-1", false),
    ]);
    let (notified, needing) = grok_pipeline(&[GROK_P], &events);
    let p = || vec![GROK_P.to_string()];
    let none = Vec::new;
    assert_eq!(
        needing,
        [
            none(),
            none(),
            none(),
            none(),
            none(),
            p(),
            p(),
            p(),
            p(),
            none()
        ]
    );
    assert_eq!(notified, [GROK_P]);
}

/// The manifest check, each way it can pass or fail.
#[test]
fn the_manifest_check_fails_on_a_stale_or_false_entry() {
    use SessionStatus::{NeedsAttention as Na, Working};
    let na = Expect::Status(Na);
    let not_approval = Expect::NotWaitingForApproval;
    assert!(check(&na, &Na, None).is_ok());
    assert!(check(&na, &Working, None).is_err());
    assert!(check(&not_approval, &Working, None).is_ok());
    assert!(check(&not_approval, &Na, None).is_err());
    // Known mismatch: shows what is listed, and the expected status fails.
    assert!(check(&not_approval, &Na, Some(&Na)).is_ok());
    assert!(check(&na, &Working, Some(&Working)).is_ok());
    // Stale: now shows something else, or the expected status holds.
    assert!(check(&not_approval, &Working, Some(&Na)).is_err());
    assert!(check(&na, &Na, Some(&Na)).is_err());
}

#[test]
fn line_ranges_take_one_line_or_a_span() {
    assert!(covers("24", 24) && !covers("24", 23) && !covers("24", 25));
    assert!(covers("15-23", 15) && covers("15-23", 23) && !covers("15-23", 24));
}
