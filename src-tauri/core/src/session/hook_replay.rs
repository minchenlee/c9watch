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
//! Today the only set is `synthetic-from-docs`: payloads written by hand from
//! the documentation, NOT captured from a running harness. The M10
//! acceptance asks for real captures; see docs/hook-capture-guide.md.

use super::agent_liveness::{OpenFileEvidence, OpenFileProbe};
use super::enrichment::enrich_detected_sessions_with_reports;
use super::report::{self, Harness, ReportSnapshot};
use super::source::{DetectionDiagnostics, SessionSource};
use super::SessionStatus;
use serde::Deserialize;
use std::collections::HashSet;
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
    expected_status: Vec<SessionStatus>,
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

/// A Codex session `id` that is mid-turn, with no pending tool call.
fn codex_detected(tmp: &Path, id: &str) -> Vec<super::source::DetectedSession> {
    let day = tmp.join(chrono::Local::now().format("%Y/%m/%d").to_string());
    std::fs::create_dir_all(&day).unwrap();
    let name = format!("rollout-2026-12-04T10-00-00-{id}.jsonl");
    let line = |kind: &str, payload: serde_json::Value| {
        serde_json::json!({"timestamp": now_rfc3339(5), "type": kind, "payload": payload})
            .to_string()
    };
    let lines = [
        line(
            "session_meta",
            serde_json::json!({"id": id, "cwd": "/tmp/hook-replay-codex", "source": "cli",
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
    let mut source = super::codex::CodexSessionSource::at_root(tmp.to_path_buf())
        .with_process_probe(Box::new(FixedOpenFiles(OpenFileEvidence::Open(
            HashSet::from([name]),
        ))));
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
    let text = std::fs::read_to_string(set.join(&case.file)).unwrap();
    let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    assert_eq!(
        lines.len(),
        case.expected_status.len(),
        "{}: one expected status per event line",
        case.name
    );
    let first: report::HarnessPayload = serde_json::from_str(lines[0]).unwrap();
    let id = report::harness_session_id(harness, &first)
        .unwrap_or_else(|| panic!("{}: the first event names no session", case.name));

    let tmp = tempfile::tempdir().unwrap();
    let reports_dir = tmp.path().join("reports");
    let detected = match harness {
        Harness::Codex => codex_detected(tmp.path(), &id),
        Harness::Cursor => cursor_detected(tmp.path(), &id),
    };
    let start = chrono::Utc::now().timestamp_millis();
    for (i, (line, expected)) in lines.iter().zip(&case.expected_status).enumerate() {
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
        let session = sessions
            .iter()
            .find(|s| s.id == id)
            .unwrap_or_else(|| panic!("{} line {}: session {id} not listed", case.name, i + 1));
        assert_eq!(
            &session.status,
            expected,
            "{} line {} ({}): status",
            case.name,
            i + 1,
            first_event_name(line)
        );
    }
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
            let waits = case
                .expected_status
                .contains(&SessionStatus::NeedsAttention);
            assert_eq!(
                asks, waits,
                "{}: a wait only where approval is asked",
                case.name
            );
            if waits {
                assert_ne!(
                    case.expected_status.last(),
                    Some(&SessionStatus::NeedsAttention),
                    "{}: the wait must end",
                    case.name
                );
            }
        }
    }
}
