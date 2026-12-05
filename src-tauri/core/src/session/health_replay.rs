//! Roadmap M2: the three cases of "c9watch does not understand the
//! harness", each replayed once from the fixed corpus.
//!
//! - (a) an unknown but harmless record type: counted, status as usual;
//! - (b) the data the status needs is not understood: the session is
//!   uncertain, never a confident status, and never notifies;
//! - (c) a whole source cannot be read: named as unreadable, no session
//!   from it is shown with a status.
//!
//! Each test copies a corpus `home` into a tempdir and changes the COPY at
//! run time (one appended line, one changed value, a folder replaced by a
//! file). Nothing under `tests/corpus/` is changed or added. Each checks
//! what `list` prints (the session JSON and `diagnostics`), what the
//! Monitor gets (the same `Session` and `DetectionDiagnostics` the app
//! serializes), the notification gate (`notification_transitions`), and
//! what `doctor` reports for the same home.

use super::adapters::Detection;
use super::enrichment::{
    detect_providers_in, enrich_detected_sessions, ProviderDetectors, Session,
};
use super::source::{DetectionDiagnostics, ProviderFilter, SessionProvider, SessionSource};
use super::{SessionStatus, StatusCertainty};
use crate::harness::doctor::{self, DoctorEnv, HarnessState};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

const CLAUDE_PID: u32 = 4_100_078;
const PROCESS_UPTIME_SECS: i64 = 2 * 60 * 60;

fn corpus_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/corpus")
}

fn manifest(provider_dir: &str) -> serde_json::Value {
    let text =
        std::fs::read_to_string(corpus_root().join(provider_dir).join("manifest.json")).unwrap();
    serde_json::from_str(&text).unwrap()
}

fn sample_str(manifest: &serde_json::Value, key: &str) -> String {
    manifest["samples"][0][key].as_str().unwrap().to_string()
}

/// The staged copy of a corpus `home` and its record.
struct Staged {
    _tmp: tempfile::TempDir,
    home: PathBuf,
    record: PathBuf,
    manifest: serde_json::Value,
}

fn stage(provider_dir: &str) -> Staged {
    let tmp = tempfile::tempdir().unwrap();
    let home = super::corpus_support::stage_home(&corpus_root(), provider_dir, tmp.path());
    let manifest = manifest(provider_dir);
    let file = sample_str(&manifest, "file");
    let record = home.join(file.strip_prefix("home/").unwrap());
    Staged {
        _tmp: tmp,
        home,
        record,
        manifest,
    }
}

impl Staged {
    /// Rewrites the copy of the record, then dates it a minute ago (every
    /// detector drops a transcript that was not written recently).
    fn change_record(&self, change: impl FnOnce(String) -> String) {
        let text = std::fs::read_to_string(&self.record).unwrap();
        std::fs::write(&self.record, change(text)).unwrap();
        self.age_record();
    }

    fn age_record(&self) {
        std::fs::File::options()
            .write(true)
            .open(&self.record)
            .unwrap()
            .set_modified(SystemTime::now() - Duration::from_secs(60))
            .unwrap();
    }

    fn session_id(&self) -> String {
        sample_str(&self.manifest, "sessionId")
    }

    /// The Claude Code session with a live process injected, through the
    /// legacy backend (the transcript decides the status), as
    /// `corpus_replay` replays it.
    fn claude_sessions(&self) -> Vec<Session> {
        let claude_dir = self.home.join(".claude");
        let start = chrono::Utc::now() - chrono::Duration::seconds(PROCESS_UPTIME_SECS);
        let sessions = claude_dir.join("sessions");
        std::fs::create_dir_all(&sessions).unwrap();
        let cwd = sample_str(&self.manifest, "cwd");
        std::fs::write(
            sessions.join(format!("{CLAUDE_PID}.json")),
            serde_json::json!({
                "pid": CLAUDE_PID, "sessionId": self.session_id(), "cwd": cwd,
                "startedAt": start.timestamp_millis() + 2000,
                "procStart": start.format("%a %b %e %H:%M:%S %Y").to_string(),
                "pidDomain": "darwin", "kind": "interactive", "entrypoint": "cli",
                "version": self.manifest["harnessVersion"], "status": "idle",
            })
            .to_string(),
        )
        .unwrap();
        let detected = super::detector::test_support::detect_with_processes(
            &claude_dir,
            &[(CLAUDE_PID, PathBuf::from(cwd), start.timestamp() as u64)],
        );
        enrich_detected_sessions(detected, DetectionDiagnostics::default())
            .unwrap()
            .0
    }

    fn doctor(&self) -> doctor::DoctorReport {
        doctor::report(&DoctorEnv {
            install_dirs: Vec::new(),
            home: self.home.clone(),
            xdg_data_home: None,
            path_var: None,
            probe_timeout: Duration::from_secs(2),
            opencode_server: None,
            copilot_home: None,
            opencode_running: false,
        })
    }
}

fn provider_health(report: &doctor::DoctorReport, p: SessionProvider) -> &doctor::ProviderHealth {
    report.providers.iter().find(|h| h.provider == p).unwrap()
}

/// What `c9watch list` prints for one session (the compact form; the full
/// form starts from it).
#[cfg(feature = "cli")]
fn list_json(session: &Session) -> serde_json::Value {
    crate::cli::session_json::compact_session(session)
}

/// Whether the notification gate fires for `session` after a poll that
/// saw it Working.
fn notifies_after_working(session: &Session) -> bool {
    let mut prev = HashMap::from([(session.session_key.clone(), SessionStatus::Working)]);
    !super::transitions::notification_transitions(&mut prev, false, std::slice::from_ref(session))
        .is_empty()
}

/// (a) One record of a type c9watch does not know, after the turn ended:
/// counted by `doctor`, and the status is the corpus's expected status.
#[test]
fn unknown_record_type_is_counted_and_the_status_is_unchanged() {
    let staged = stage("claude-code");
    staged.change_record(|text| text + "{\"type\":\"c9watch-replay-unknown-type\"}\n");

    let sessions = staged.claude_sessions();
    let session = sessions
        .iter()
        .find(|s| s.id == staged.session_id())
        .unwrap();
    assert_eq!(
        session.status,
        SessionStatus::WaitingForInput,
        "status as usual"
    );
    assert_eq!(session.status_certainty, None);
    assert!(
        notifies_after_working(session),
        "a finished turn still notifies"
    );
    let json = serde_json::to_value(session).unwrap();
    assert!(
        json.get("statusCertainty").is_none(),
        "Monitor payload: {json}"
    );
    #[cfg(feature = "cli")]
    assert!(list_json(session).get("statusCertainty").is_none());

    let report = staged.doctor();
    let claude = provider_health(&report, SessionProvider::ClaudeCode);
    assert_eq!(
        claude
            .unknown_record_types
            .get("c9watch-replay-unknown-type"),
        Some(&1)
    );
    assert_eq!(claude.uncertain_sessions, 0);
    assert_eq!(
        claude.state,
        HarnessState::Verified,
        "(a) does not change the state"
    );
    assert!(claude
        .reasons
        .iter()
        .any(|r| r.code == "unknownRecordTypes"));
}

/// (b) The last assistant record ends with a stop reason c9watch does not
/// know. Without the change the record replays to WaitingForInput; with
/// it the session is uncertain: `Connecting` plus `statusCertainty`, no
/// "waiting for" fields, and no notification.
#[test]
fn status_not_understood_is_uncertain_and_never_notifies() {
    let staged = stage("claude-code");
    staged.change_record(|text| {
        let needle = "\"stop_reason\":\"end_turn\"";
        let at = text
            .rfind(needle)
            .expect("the corpus turn ends with end_turn");
        format!(
            "{}\"stop_reason\":\"c9watch_replay_unknown\"{}",
            &text[..at],
            &text[at + needle.len()..]
        )
    });

    let sessions = staged.claude_sessions();
    let session = sessions
        .iter()
        .find(|s| s.id == staged.session_id())
        .unwrap();
    assert_eq!(session.status, SessionStatus::Connecting);
    assert_eq!(session.status_certainty, Some(StatusCertainty::Uncertain));
    assert_eq!(
        session.status_certainty_reason.as_deref(),
        Some("the stop reason \"c9watch_replay_unknown\"")
    );
    assert_eq!(session.waiting_for, None);
    assert_eq!(session.pending_tool_name, None);
    assert!(
        !notifies_after_working(session),
        "no \"waiting for you\" notification"
    );

    let json = serde_json::to_value(session).unwrap();
    assert_eq!(json["status"], "Connecting");
    assert_eq!(json["statusCertainty"], "uncertain");
    #[cfg(feature = "cli")]
    {
        let listed = list_json(session);
        assert_eq!(listed["status"], "Connecting");
        assert_eq!(listed["statusCertainty"], "uncertain");
        assert!(listed["statusCertaintyReason"].is_string());
    }

    let report = staged.doctor();
    let claude = provider_health(&report, SessionProvider::ClaudeCode);
    assert_eq!(claude.uncertain_sessions, 1);
    assert!(claude.unknown_record_types.is_empty());
    assert!(claude.reasons.iter().any(|r| r.code == "uncertainSessions"));
}

/// The real Codex detector at a staged home, with the corpus rollout held
/// open by an injected live process; no other provider.
struct CodexAt(PathBuf);

struct OpenRollouts;

impl super::agent_liveness::OpenFileProbe for OpenRollouts {
    fn scan(&mut self) -> super::agent_liveness::OpenFileEvidence {
        let manifest = manifest("codex");
        let file = sample_str(&manifest, "file");
        let name = Path::new(&file)
            .file_name()
            .unwrap()
            .to_string_lossy()
            .into_owned();
        super::agent_liveness::OpenFileEvidence::Open([name].into())
    }
}

impl ProviderDetectors for CodexAt {
    fn detect(&mut self, provider: SessionProvider) -> Result<Detection, String> {
        if provider != SessionProvider::Codex {
            return Ok(Detection::default());
        }
        super::codex::CodexSessionSource::at_root(super::codex_archive::default_sessions_root(
            &self.0,
        ))
        .with_process_probe(Box::new(OpenRollouts))
        .detect()
        .map(Detection::from)
        .map_err(|e| e.to_string())
    }
}

/// (c) The Codex sessions folder of a staged corpus home is replaced by a
/// regular file (tests run as root, where `chmod 000` does not stop a
/// read). The detection lists no Codex session and names the source in
/// `diagnostics.unreadableSources`; `doctor` reports `unreadable`.
#[test]
fn unreadable_source_is_not_shown_as_a_status() {
    let staged = stage("codex");
    let filter = ProviderFilter::only([SessionProvider::Codex]);
    staged.age_record();
    let (detected, readable) = detect_providers_in(
        filter,
        &mut CodexAt(staged.home.clone()),
        Some(&staged.home),
    )
    .unwrap();
    assert!(readable.unreadable_sources.is_empty());
    let listed = enrich_detected_sessions(detected, readable).unwrap().0;
    let before = listed
        .iter()
        .find(|s| s.id == staged.session_id())
        .expect("listed while readable");
    assert_eq!(before.status, SessionStatus::WaitingForInput);
    assert_eq!(
        provider_health(&staged.doctor(), SessionProvider::Codex).state,
        HarnessState::Verified
    );

    let root = super::codex_archive::default_sessions_root(&staged.home);
    std::fs::rename(&root, staged.home.join("moved-sessions")).unwrap();
    std::fs::write(&root, "not a folder").unwrap();

    let (detected, diagnostics) = detect_providers_in(
        filter,
        &mut CodexAt(staged.home.clone()),
        Some(&staged.home),
    )
    .unwrap();
    let (sessions, diagnostics) = enrich_detected_sessions(detected, diagnostics).unwrap();
    assert!(
        sessions
            .iter()
            .all(|s| s.provider != SessionProvider::Codex),
        "no Codex session is shown with a status"
    );
    assert_eq!(diagnostics.unreadable_sources.len(), 1);
    assert_eq!(
        diagnostics.unreadable_sources[0].provider,
        SessionProvider::Codex
    );
    assert_eq!(
        diagnostics.unreadable_sources[0].reason,
        "~/.codex/sessions is not a folder."
    );
    let json = serde_json::to_value(&diagnostics).unwrap();
    assert_eq!(json["unreadableSources"][0]["provider"], "codex");
    let mut prev = HashMap::new();
    assert!(super::transitions::notification_transitions(&mut prev, false, &sessions).is_empty());

    let report = staged.doctor();
    let codex = provider_health(&report, SessionProvider::Codex);
    assert_eq!(codex.state, HarnessState::Unreadable);
    assert_eq!(codex.reasons[0].code, "dataRootUnreadable");
    assert_eq!(codex.files_scanned, 0);
}

/// (b) for Cursor and Pi, which read every line themselves: a message with
/// a role c9watch does not know, appended to a copy of the corpus record,
/// makes the session uncertain; a last line still being written does not.
#[test]
fn cursor_and_pi_unknown_roles_are_uncertain_but_a_cut_last_line_is_not() {
    let cursor = stage("cursor");
    cursor.change_record(|text| text + "{\"role\":\"assist");
    let health = super::cursor::summarize_for_test(&cursor.record);
    assert_eq!(health.uncertain, None);
    cursor.change_record(|text| {
        let cut = text.rfind('\n').unwrap() + 1;
        text[..cut].to_string() + "{\"role\":\"narrator\"}\n"
    });
    let health = super::cursor::summarize_for_test(&cursor.record);
    assert_eq!(
        health.uncertain.as_deref(),
        Some("a Cursor message with the role \"narrator\"")
    );

    let pi = stage("pi");
    pi.change_record(|text| text + "{\"type\":\"message\",\"mess");
    let summary = super::pi::summarize_pi_transcript(&pi.record).unwrap();
    assert_eq!(summary.record_health.uncertain, None);
    assert_eq!(summary.record_health.unreadable_records, 0);
    pi.change_record(|text| {
        let cut = text.rfind('\n').unwrap() + 1;
        text[..cut].to_string() + "{\"type\":\"message\",\"message\":{\"role\":\"oracle\"}}\n"
    });
    let summary = super::pi::summarize_pi_transcript(&pi.record).unwrap();
    assert_eq!(
        summary.record_health.uncertain.as_deref(),
        Some("a Pi message with the role \"oracle\"")
    );
}

/// Review of M2: Pi 1.3.0 writes `bashExecution` and `custom` messages and
/// several entry types the first version did not know. The lines come from
/// `tests/fixtures/pi-synthetic/` (synthetic-from-source, shapes taken from
/// the Pi 1.3.0 package), appended to a copy of the corpus record. They are
/// known types, and the two roles neither set nor clear uncertainty.
#[test]
fn pi_bash_execution_and_entry_types_are_known() {
    let extra = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/pi-synthetic/bash-execution-and-entries.jsonl"),
    )
    .unwrap();
    let pi = stage("pi");
    pi.change_record(|text| text + &extra);
    let summary = super::pi::summarize_pi_transcript(&pi.record).unwrap();
    assert_eq!(summary.record_health.uncertain, None);
    assert!(
        summary.record_health.unknown_types.is_empty(),
        "{:?}",
        summary.record_health.unknown_types
    );
    let report = pi.doctor();
    let health = provider_health(&report, SessionProvider::Pi);
    assert_eq!(health.uncertain_sessions, 0);
    assert!(health.unknown_record_types.is_empty());

    // After a message c9watch cannot read, a bash result does not clear it.
    let bash = extra.lines().next().unwrap().to_string();
    pi.change_record(|text| {
        text + "{\"type\":\"message\",\"message\":{\"role\":\"oracle\"}}\n" + &bash + "\n"
    });
    let summary = super::pi::summarize_pi_transcript(&pi.record).unwrap();
    assert_eq!(
        summary.record_health.uncertain.as_deref(),
        Some("a Pi message with the role \"oracle\"")
    );
}

/// The real Claude Code legacy detector at a staged home, with an injected
/// live process; no other provider.
struct ClaudeAt(PathBuf, String);

impl ProviderDetectors for ClaudeAt {
    fn detect(&mut self, provider: SessionProvider) -> Result<Detection, String> {
        if provider != SessionProvider::ClaudeCode {
            return Ok(Detection::default());
        }
        let start = chrono::Utc::now() - chrono::Duration::seconds(PROCESS_UPTIME_SECS);
        super::detector::test_support::try_detect_with_processes(
            &self.0.join(".claude"),
            &[(CLAUDE_PID, PathBuf::from(&self.1), start.timestamp() as u64)],
        )
        .map(|sessions| (sessions, DetectionDiagnostics::default()).into())
    }
}

/// (c) for Claude Code, the review's case: with no other provider's
/// sessions, an unreadable `~/.claude/projects` is not an error of `list`.
/// No session is shown; the source is named in `unreadableSources`.
#[test]
fn unreadable_claude_source_is_not_shown_as_a_status() {
    let staged = stage("claude-code");
    let cwd = sample_str(&staged.manifest, "cwd");
    let filter = ProviderFilter::only([SessionProvider::ClaudeCode]);
    let projects = staged.home.join(".claude/projects");
    std::fs::rename(&projects, staged.home.join("moved-projects")).unwrap();
    std::fs::write(&projects, "not a folder").unwrap();

    let (detected, diagnostics) = detect_providers_in(
        filter,
        &mut ClaudeAt(staged.home.clone(), cwd),
        Some(&staged.home),
    )
    .expect("an unreadable source is not an error");
    let (sessions, diagnostics) = enrich_detected_sessions(detected, diagnostics).unwrap();
    assert!(sessions.is_empty());
    assert_eq!(diagnostics.unreadable_sources.len(), 1);
    assert_eq!(
        diagnostics.unreadable_sources[0].provider,
        SessionProvider::ClaudeCode
    );
    assert_eq!(
        provider_health(&staged.doctor(), SessionProvider::ClaudeCode).state,
        HarnessState::Unreadable
    );
}

/// OpenCode's real detection (the adapter, with no server configured) on
/// the database at `.0`, with an `opencode` process running.
struct OpencodeAt(super::owners::ProviderSourceOwners);

impl OpencodeAt {
    fn new(db: PathBuf) -> Self {
        use super::opencode_db::{
            test_support::FixedProcesses, OpencodeDbSource, OpencodeProcesses,
        };
        Self(
            super::owners::ProviderSourceOwners::from_test_sources(None, None, None)
                .with_opencode_db(OpencodeDbSource::at(
                    db,
                    "~/.local/share/opencode/opencode.db".into(),
                    Box::new(FixedProcesses(OpencodeProcesses::Live(vec![Some(0)]))),
                )),
        )
    }
}

impl ProviderDetectors for OpencodeAt {
    fn detect(&mut self, provider: SessionProvider) -> Result<Detection, String> {
        if provider != SessionProvider::Opencode {
            return Ok(Detection::default());
        }
        super::adapters::adapter(provider).detect_checked(&self.0)
    }
}

/// The OpenCode unreadable sources of `list` for a home whose OpenCode
/// database is built by `make` (no server configured, OpenCode running).
fn opencode_unreadable_sources(make: impl FnOnce(&rusqlite::Connection)) -> Vec<String> {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let db = home.join(".local/share/opencode/opencode.db");
    std::fs::create_dir_all(db.parent().unwrap()).unwrap();
    let conn = rusqlite::Connection::open(&db).unwrap();
    make(&conn);
    assert!(!super::opencode::server_configured());
    let filter = ProviderFilter::only([SessionProvider::Opencode]);
    let (_, diagnostics) =
        detect_providers_in(filter, &mut OpencodeAt::new(db.clone()), Some(&home)).unwrap();
    drop(conn);
    diagnostics
        .unreadable_sources
        .into_iter()
        .map(|u| u.reason)
        .collect()
}

/// M8 (owner decision 6): an OpenCode 2 database with no server configured
/// is read, so it is not an unreadable source any more (M2 owner decision
/// 8 is replaced). The corpus database is read.
#[test]
fn opencode_2_database_without_a_server_is_read() {
    let sql = std::fs::read_to_string(corpus_root().join("opencode/opencode.sql")).unwrap();
    assert_eq!(
        opencode_unreadable_sources(|conn| conn.execute_batch(&sql).unwrap()),
        Vec::<String>::new()
    );
}

/// M8: a database whose OpenCode 2 tables lack a column c9watch reads is
/// case (c), in `list` as in `doctor`, never an empty or confident list.
#[test]
fn opencode_database_with_an_unknown_layout_is_an_unreadable_source() {
    assert_eq!(
        opencode_unreadable_sources(|conn| conn
            .execute_batch(
                "CREATE TABLE session_v2 (id TEXT PRIMARY KEY, directory TEXT); \
                 CREATE TABLE session_message (id TEXT PRIMARY KEY);"
            )
            .unwrap()),
        ["~/.local/share/opencode/opencode.db has an OpenCode database layout c9watch does not know."]
    );
}

/// M8: a database a writer keeps locked is case (c) while it lasts.
#[test]
fn a_locked_opencode_database_is_an_unreadable_source() {
    let sql = std::fs::read_to_string(corpus_root().join("opencode/opencode.sql")).unwrap();
    assert_eq!(
        opencode_unreadable_sources(|conn| {
            conn.execute_batch(&sql).unwrap();
            conn.execute_batch("PRAGMA locking_mode = EXCLUSIVE; BEGIN EXCLUSIVE;")
                .unwrap();
        }),
        ["~/.local/share/opencode/opencode.db is locked by another program; c9watch reads it again on the next check."]
    );
}
