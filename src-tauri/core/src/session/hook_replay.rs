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
//! injected harness process. Nothing reads the real `~/.codex`, `~/.cursor`
//! or the real report folder.
//!
//! Sets:
//! - `captured-2026-12-04`: real Codex CLI 0.174.0 hook payloads from the
//!   owner's Mac, sanitized (see its `capture-notes.json`). Its expected
//!   statuses come from the capture notes (what Codex showed, what the owner
//!   did), not from running this code.
//! - `synthetic-from-docs`: payloads written by hand from the documentation,
//!   NOT captured; only the Cursor case is left (the Codex cases were
//!   replaced by the captured set).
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
    let day = tmp.join(chrono::Local::now().format("%Y/%m/%d").to_string());
    std::fs::create_dir_all(&day).unwrap();
    let line = |kind: &str, payload: serde_json::Value| {
        serde_json::json!({"timestamp": now_rfc3339(5), "type": kind, "payload": payload})
            .to_string()
    };
    let mut names = HashSet::new();
    for (i, id) in ids.iter().enumerate() {
        let name = format!("rollout-2026-12-04T10-00-00-{id}.jsonl");
        let source = if i == 0 {
            serde_json::json!("cli")
        } else {
            serde_json::json!({"subagent": {"thread_spawn": {"parent_thread_id": ids[0]}}})
        };
        let lines = [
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
        let path = day.join(&name);
        std::fs::write(&path, lines.join("\n") + "\n").unwrap();
        set_age(&path, Duration::from_secs(60));
        names.insert(name);
    }
    let mut source = super::codex::CodexSessionSource::at_root(tmp.to_path_buf())
        .with_process_probe(Box::new(FixedOpenFiles(OpenFileEvidence::Open(names))));
    source.detect().unwrap().0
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
    let harness = match case.harness.as_str() {
        "codex" => Harness::Codex,
        "cursor" => Harness::Cursor,
        other => panic!("{}: unknown harness {other}", case.name),
    };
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

    let tmp = tempfile::tempdir().unwrap();
    let reports_dir = tmp.path().join("reports");
    let ids: Vec<String> = expected.iter().map(|(id, _)| id.clone()).collect();
    let detected = match harness {
        Harness::Codex => codex_detected(tmp.path(), &ids),
        Harness::Cursor => cursor_detected(tmp.path(), &id),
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
            let harness = if case.harness == "codex" {
                Harness::Codex
            } else {
                Harness::Cursor
            };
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
            let asks = text.contains("\"PermissionRequest\"");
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

/// The captured subagent case through the whole pipeline: each approval
/// prompt of the subagent (lines 14 and 30) shows on the subagent's row and
/// (inherited, `attentionFrom: subagent`) on the parent's, and gives one
/// notification, one item needing attention and one `waiting` alert, all
/// on the subagent's row, the wait's owner.
#[test]
fn a_captured_subagent_prompt_notifies_counts_and_alerts_once() {
    use super::alerts::{run_alert_poll, AlertRules, AlertState};
    use super::transitions::{attention_inherited, notification_transitions};
    let parent = "00000000-0000-7000-8000-000000000027";
    let child = "00000000-0000-7000-8000-000000000034";
    let set = sets_root().join("captured-2026-12-04");
    let lines: Vec<String> =
        std::fs::read_to_string(set.join("codex/subagent-denied-then-approved.jsonl"))
            .unwrap()
            .lines()
            .map(str::to_string)
            .collect();
    let tmp = tempfile::tempdir().unwrap();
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
            .filter(|s| !attention_inherited(s))
            .map(|s| s.id.as_str())
            .collect();
        let both = sessions
            .iter()
            .filter(|s| s.status == SessionStatus::NeedsAttention)
            .count();
        if both > 0 {
            assert_eq!(both, 2, "line {}: both rows show the wait", i + 1);
            assert_eq!(needing, [child], "line {}: counted once", i + 1);
        }
        // The `waiting` alert, a minute later, for each prompt.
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

/// One notification, one count and one `waiting` alert per real prompt,
/// on the row that owns it, whatever else waits: the parent asks for its
/// own approval, then one subagent asks, then a second subagent asks while
/// the first waits; and a subagent whose parent is not listed (filtered
/// out, or hidden) asks. Recombined from captured lines (the main thread's
/// PermissionRequest of approval-approved.jsonl moved onto the parent, the
/// subagent's line 14 for each subagent).
#[test]
fn every_prompt_notifies_counts_and_alerts_once_on_its_owner() {
    use super::alerts::{run_alert_poll, AlertRules, AlertState};
    use super::transitions::{attention_inherited, notification_transitions};
    let parent = "00000000-0000-7000-8000-000000000027";
    let child = "00000000-0000-7000-8000-000000000034";
    let second = "00000000-0000-7000-8000-0000000000bb";
    let set = sets_root().join("captured-2026-12-04/codex");
    let line = |file: &str, n: usize| -> String {
        std::fs::read_to_string(set.join(file))
            .unwrap()
            .lines()
            .nth(n - 1)
            .unwrap()
            .to_string()
    };
    let main_ask = {
        let mut v: serde_json::Value =
            serde_json::from_str(&line("approval-approved.jsonl", 6)).unwrap();
        let p: serde_json::Value =
            serde_json::from_str(&line("subagent-denied-then-approved.jsonl", 1)).unwrap();
        v["session_id"] = p["session_id"].clone();
        v["transcript_path"] = p["transcript_path"].clone();
        v.to_string()
    };
    let child_ask = line("subagent-denied-then-approved.jsonl", 14);
    let second_ask = child_ask.replace(child, second);
    let rules = AlertRules {
        waiting: true,
        waiting_minutes: 1,
        ..AlertRules::default()
    };

    let run = |ids: &[&str], drop_parent: bool, events: &[&str]| {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("reports");
        let ids: Vec<String> = ids.iter().map(|s| s.to_string()).collect();
        let mut detected = codex_detected(tmp.path(), &ids);
        if drop_parent {
            detected.retain(|d| d.identity().is_some_and(|i| i.session_id != parent));
        }
        let mut prev = std::collections::HashMap::new();
        let mut alerts = AlertState::default();
        let (mut notified, mut alerted, mut counts) = (Vec::new(), Vec::new(), Vec::new());
        let start = chrono::Utc::now().timestamp_millis();
        let poll = |now: i64| {
            enrich_detected_sessions_with_reports(
                detected.clone(),
                DetectionDiagnostics::default(),
                &ReportSnapshot::load(&dir, now),
            )
            .unwrap()
            .0
        };
        let sessions = poll(start);
        notification_transitions(&mut prev, true, &sessions);
        run_alert_poll(&mut alerts, &rules, &sessions, None, start, |_, _| {});
        for (i, event) in events.iter().enumerate() {
            let now = start + (i as i64 + 1) * 1000;
            report::ingest(Harness::Codex, event.as_bytes(), &dir, now).unwrap();
            let sessions = poll(now);
            for s in notification_transitions(&mut prev, false, &sessions) {
                notified.push(s.id.clone());
            }
            counts.push(
                sessions
                    .iter()
                    .filter(|s| {
                        s.status == SessionStatus::NeedsAttention && !attention_inherited(s)
                    })
                    .count(),
            );
            run_alert_poll(&mut alerts, &rules, &sessions, None, now, |_, _| {});
        }
        // A minute after the last prompt: one alert per open wait.
        let later = start + (events.len() as i64 + 1) * 1000 + 61_000;
        run_alert_poll(&mut alerts, &rules, &poll(later), None, later, |s, _| {
            alerted.push(s.id.clone())
        });
        alerted.sort();
        (notified, counts, alerted)
    };

    // Parent waits for its own prompt, then two subagents ask in turn.
    let (notified, counts, alerted) = run(
        &[parent, child, second],
        false,
        &[&main_ask, &child_ask, &second_ask],
    );
    assert_eq!(notified, [parent, child, second]);
    assert_eq!(counts, [1, 2, 3]);
    let mut want = vec![parent.to_string(), child.to_string(), second.to_string()];
    want.sort();
    assert_eq!(alerted, want);

    // The parent is not listed: the subagent's own row still notifies.
    let (notified, counts, alerted) = run(&[parent, child], true, &[&child_ask]);
    assert_eq!(notified, [child]);
    assert_eq!(counts, [1]);
    assert_eq!(alerted, [child]);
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
