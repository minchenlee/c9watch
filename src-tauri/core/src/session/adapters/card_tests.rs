//! Cards across providers: identity, dedup and the per-provider golden cards
//! (moved from `session::enrichment` in M7).

use crate::session::codex::CodexLifecycle;
use crate::session::cursor::CursorLifecycle;
use crate::session::enrichment::*;
use crate::session::pi::PiLifecycle;
use crate::session::source::*;
use crate::session::SessionStatus;
use std::path::PathBuf;

#[test]
fn provider_scoped_identity_keeps_same_id_from_codex_and_cursor() {
    let tmp = tempfile::tempdir().unwrap();
    let same_id = "same-provider-id";

    let mut codex = DetectedSession::with_legacy_defaults(
        0,
        PathBuf::from("/tmp/codex"),
        tmp.path().join("codex"),
        Some(same_id.to_string()),
        "codex".to_string(),
    );
    codex.provider = SessionProvider::Codex;
    codex.surface = SessionSurface::App;
    let mut codex_summary = crate::session::codex::CodexRolloutSummary::default();
    codex_summary.thread_id = same_id.to_string();
    codex.codex_summary = Some(codex_summary);

    let mut cursor = DetectedSession::with_legacy_defaults(
        0,
        PathBuf::from("/tmp/cursor"),
        tmp.path().join("cursor"),
        Some(same_id.to_string()),
        "cursor".to_string(),
    );
    cursor.provider = SessionProvider::Cursor;
    cursor.surface = SessionSurface::Cursor;
    let mut cursor_summary = crate::session::cursor::CursorTranscriptSummary::default();
    cursor_summary.session_id = same_id.to_string();
    cursor.cursor_summary = Some(cursor_summary);

    let mut pi = DetectedSession::with_legacy_defaults(
        0,
        PathBuf::from("/tmp/pi"),
        tmp.path().join("pi"),
        Some(same_id.to_string()),
        "pi".to_string(),
    );
    pi.provider = SessionProvider::Pi;
    pi.surface = SessionSurface::Cli;
    let mut pi_summary = crate::session::pi::PiTranscriptSummary::default();
    pi_summary.session_id = same_id.to_string();
    pi_summary.first_prompt = Some("pi prompt".to_string());
    pi.pi_summary = Some(pi_summary);

    let (sessions, _) =
        enrich_detected_sessions(vec![codex, cursor, pi], DetectionDiagnostics::default()).unwrap();

    assert_eq!(sessions.len(), 3);
    assert_eq!(sessions[0].session_key, "codex:same-provider-id");
    assert_eq!(sessions[1].session_key, "cursor:same-provider-id");
    assert_eq!(sessions[2].session_key, "pi:same-provider-id");
    assert_eq!(sessions[2].provider, SessionProvider::Pi);
    assert_eq!(sessions[0].source_health, Some(SourceHealth::Partial));
    assert_eq!(sessions[1].source_health, Some(SourceHealth::Partial));
    assert_eq!(sessions[2].source_health, Some(SourceHealth::Partial));
}

fn codex_detected(dir: &std::path::Path, last_timestamp: &str) -> DetectedSession {
    let mut detected = DetectedSession::with_legacy_defaults(
        0,
        PathBuf::from("/tmp/codex-dedup"),
        dir.join("codex"),
        Some("dup-thread".to_string()),
        "codex".to_string(),
    );
    detected.provider = SessionProvider::Codex;
    detected.surface = SessionSurface::App;
    let mut summary = crate::session::codex::CodexRolloutSummary::default();
    summary.thread_id = "dup-thread".to_string();
    summary.last_timestamp = last_timestamp.to_string();
    detected.codex_summary = Some(summary);
    detected
}

#[test]
fn duplicate_observation_keeps_newest_session() {
    let tmp = tempfile::tempdir().unwrap();
    let old_ts = (chrono::Utc::now() - chrono::Duration::hours(3)).to_rfc3339();
    let new_ts = chrono::Utc::now().to_rfc3339();

    // Stale observation first, fresh re-observation second.
    let (sessions, _) = enrich_detected_sessions(
        vec![
            codex_detected(tmp.path(), &old_ts),
            codex_detected(tmp.path(), &new_ts),
        ],
        DetectionDiagnostics::default(),
    )
    .unwrap();
    assert_eq!(sessions.len(), 1);
    assert_eq!(sessions[0].session_key, "codex:dup-thread");
    assert_eq!(sessions[0].modified, new_ts);

    // Order must not matter: fresh first, stale reconnect second.
    let (sessions, _) = enrich_detected_sessions(
        vec![
            codex_detected(tmp.path(), &new_ts),
            codex_detected(tmp.path(), &old_ts),
        ],
        DetectionDiagnostics::default(),
    )
    .unwrap();
    assert_eq!(sessions.len(), 1);
    assert_eq!(sessions[0].modified, new_ts);
}

#[test]
fn duplicate_observation_handles_offsets_and_malformed_timestamps() {
    let tmp = tempfile::tempdir().unwrap();
    // Different instants in different offsets: 00:30Z beats 00:00Z either
    // way round. (A lexicographic compare would also pass this; the
    // equivalent-instant case below is what pins offset normalization.)
    let earlier_z = "2026-07-13T00:00:00Z";
    let later_offset = "2026-07-13T02:30:00+02:00";
    for (first, second, winner) in [
        (earlier_z, later_offset, later_offset),
        (later_offset, earlier_z, later_offset),
    ] {
        let (sessions, _) = enrich_detected_sessions(
            vec![
                codex_detected(tmp.path(), first),
                codex_detected(tmp.path(), second),
            ],
            DetectionDiagnostics::default(),
        )
        .unwrap();
        assert_eq!(sessions.len(), 1);
        assert_eq!(sessions[0].modified, winner);
    }
    // Same instant, different offsets: exact tie keeps the first
    // observation in both orders. Only an instant comparison gets this
    // right — lexicographically the strings differ.
    let same_z = "2026-07-13T00:00:00Z";
    let same_offset = "2026-07-13T02:00:00+02:00";
    for (first, second) in [(same_z, same_offset), (same_offset, same_z)] {
        let (sessions, _) = enrich_detected_sessions(
            vec![
                codex_detected(tmp.path(), first),
                codex_detected(tmp.path(), second),
            ],
            DetectionDiagnostics::default(),
        )
        .unwrap();
        assert_eq!(sessions.len(), 1);
        assert_eq!(sessions[0].modified, first);
    }

    // Malformed always loses to a real timestamp.
    let (sessions, _) = enrich_detected_sessions(
        vec![
            codex_detected(tmp.path(), "not-a-timestamp"),
            codex_detected(tmp.path(), earlier_z),
        ],
        DetectionDiagnostics::default(),
    )
    .unwrap();
    assert_eq!(sessions.len(), 1);
    assert_eq!(sessions[0].modified, earlier_z);

    // Both malformed, or exact tie: first observation is kept.
    for stamps in [["bad-a", "bad-b"], [earlier_z, earlier_z]] {
        let (sessions, _) = enrich_detected_sessions(
            vec![
                codex_detected(tmp.path(), stamps[0]),
                codex_detected(tmp.path(), stamps[1]),
            ],
            DetectionDiagnostics::default(),
        )
        .unwrap();
        assert_eq!(sessions.len(), 1);
        assert_eq!(sessions[0].modified, stamps[0]);
    }
}

#[test]
fn provider_health_wiring_marks_stale_codex_and_pi() {
    let tmp = tempfile::tempdir().unwrap();
    let old_ts = (chrono::Utc::now() - chrono::Duration::hours(5)).to_rfc3339();
    let fresh_ts = chrono::Utc::now().to_rfc3339();

    // Idle Codex rollout older than the 30-minute idle window is stale.
    let stale_codex = codex_detected(tmp.path(), &old_ts);
    // Idle Pi transcript older than the 30-minute idle window is stale.
    let mut pi = DetectedSession::with_legacy_defaults(
        0,
        PathBuf::from("/tmp/pi-stale"),
        tmp.path().join("pi"),
        Some("stale-pi".to_string()),
        "pi".to_string(),
    );
    pi.provider = SessionProvider::Pi;
    pi.surface = SessionSurface::Cli;
    let mut pi_summary = crate::session::pi::PiTranscriptSummary::default();
    pi_summary.session_id = "stale-pi".to_string();
    pi_summary.last_timestamp = old_ts.clone();
    pi.pi_summary = Some(pi_summary);
    // Fresh Pi transcript stays fresh.
    let mut pi_fresh = DetectedSession::with_legacy_defaults(
        0,
        PathBuf::from("/tmp/pi-fresh"),
        tmp.path().join("pi-fresh"),
        Some("fresh-pi".to_string()),
        "pi".to_string(),
    );
    pi_fresh.provider = SessionProvider::Pi;
    pi_fresh.surface = SessionSurface::Cli;
    let mut pi_fresh_summary = crate::session::pi::PiTranscriptSummary::default();
    pi_fresh_summary.session_id = "fresh-pi".to_string();
    pi_fresh_summary.last_timestamp = fresh_ts;
    pi_fresh_summary.message_count = 1;
    pi_fresh.pi_summary = Some(pi_fresh_summary);

    let (sessions, _) = enrich_detected_sessions(
        vec![stale_codex, pi, pi_fresh],
        DetectionDiagnostics::default(),
    )
    .unwrap();
    assert_eq!(sessions.len(), 3);
    assert_eq!(sessions[0].source_health, Some(SourceHealth::Stale));
    assert_eq!(sessions[1].source_health, Some(SourceHealth::Stale));
    assert_eq!(sessions[2].source_health, Some(SourceHealth::Fresh));
}

/// Every detected-derived field set to a distinct value so a golden diff
/// shows any field that is dropped or swapped. `pid` is nonzero with
/// `can_open` false, so no process lookup runs for `open_target`.
fn golden_detected(provider: SessionProvider, surface: SessionSurface) -> DetectedSession {
    let mut detected = DetectedSession::with_legacy_defaults(
        4242,
        PathBuf::from("/golden/cwd"),
        PathBuf::from("/golden/project-path"),
        Some("golden-id".to_string()),
        "golden-project".to_string(),
    );
    detected.provider = provider;
    detected.surface = surface;
    detected.kind = SessionKind::Background;
    detected.entrypoint = Some("golden-entry".to_string());
    detected.started_at_ms = Some(1_600_000_000_000);
    detected.official_name = Some("golden-official".to_string());
    detected.agent_kind = AgentKind::Subagent;
    detected.parent_thread_id = Some("golden-parent".to_string());
    detected.root_session_id = Some("golden-root".to_string());
    detected.agent_path = Some("golden/agent/path".to_string());
    detected.agent_nickname = Some("golden-nick".to_string());
    detected.agent_role = Some("golden-role".to_string());
    detected.internal_kind = Some("golden-internal".to_string());
    detected.can_open = false;
    detected.can_stop = true;
    detected.can_rename = false;
    detected
}

/// Enrich one detected session; returns the serialized card (with the
/// on-disk Codex title cache masked) and the skipped notification preview.
fn golden_enrich(detected: DetectedSession) -> (serde_json::Value, Option<String>) {
    let (sessions, _) =
        enrich_detected_sessions(vec![detected], DetectionDiagnostics::default()).unwrap();
    assert_eq!(sessions.len(), 1);
    let session = &sessions[0];
    assert!(session.transcript_path.is_none());
    let mut value = serde_json::to_value(session).unwrap();
    value.as_object_mut().unwrap().remove("codexTitle");
    (value, session.notification_preview.clone())
}

fn golden_codex_message(role: &str, content: &str) -> crate::session::codex::CodexMessage {
    serde_json::from_value(serde_json::json!({
        "timestamp": "2020-01-01T00:00:00Z",
        "role": role,
        "messageType": if role == "user" { "User" } else { "Assistant" },
        "content": content,
    }))
    .unwrap()
}

fn golden_cursor_message(role: &str, content: &str) -> crate::session::cursor::CursorMessage {
    crate::session::cursor::CursorMessage {
        timestamp: "2020-01-01T00:00:00Z".to_string(),
        role: role.to_string(),
        message_type: if role == "user" {
            crate::session::MessageType::User
        } else {
            crate::session::MessageType::Assistant
        },
        content: content.to_string(),
    }
}

#[test]
fn golden_codex_session_card() {
    let mut detected = golden_detected(SessionProvider::Codex, SessionSurface::App);
    detected.codex_summary = Some(crate::session::codex::CodexRolloutSummary {
        thread_id: "golden-id".to_string(),
        lifecycle: CodexLifecycle::Working,
        messages: vec![
            golden_codex_message("user", "codex question"),
            golden_codex_message("assistant", "codex answer one"),
            golden_codex_message("assistant", "  "),
        ],
        last_timestamp: "2020-01-02T03:04:05Z".to_string(),
        ..Default::default()
    });
    let (value, preview) = golden_enrich(detected);
    assert_eq!(
        value,
        serde_json::json!({
            "agentKind": "subagent",
            "agentNickname": "golden-nick",
            "agentPath": "golden/agent/path",
            "agentRole": "golden-role",
            "canOpen": false,
            "canRename": false,
            "canStop": true,
            "customTitle": null,
            "entrypoint": "golden-entry",
            "firstPrompt": "(No conversation yet)",
            "gitBranch": null,
            "id": "golden-id",
            "internalKind": "golden-internal",
            "kind": "background",
            "lastAssistantMessage": "codex answer one",
            "latestMessage": "  ",
            "messageCount": 3,
            "modified": "2020-01-02T03:04:05Z",
            "officialName": "golden-official",
            "parentThreadId": "golden-parent",
            "pendingToolName": null,
            "pid": 4242,
            "projectPath": "/golden/cwd",
            "provider": "codex",
            "rootSessionId": "golden-root",
            "sessionKey": "codex:golden-id",
            "sessionName": "golden-nick",
            "sourceHealth": "stale",
            "startedAtMs": 1_600_000_000_000_i64,
            "status": "Working",
            "summary": null,
            "surface": "app"
        })
    );
    assert_eq!(preview.as_deref(), Some("codex answer one"));
}

#[test]
fn golden_cursor_session_card() {
    let mut detected = golden_detected(SessionProvider::Cursor, SessionSurface::Cursor);
    detected.cursor_summary = Some(crate::session::cursor::CursorTranscriptSummary {
        session_id: "golden-id".to_string(),
        cursor_title: Some("golden-cursor-title".to_string()),
        lifecycle: CursorLifecycle::Working,
        messages: vec![
            golden_cursor_message("user", "cursor question"),
            golden_cursor_message("assistant", "cursor answer"),
        ],
        last_timestamp: String::new(),
        empty: false,
        ..Default::default()
    });
    let (value, preview) = golden_enrich(detected);
    assert_eq!(
        value,
        serde_json::json!({
            "agentKind": "subagent",
            "agentNickname": "golden-nick",
            "agentPath": "golden/agent/path",
            "agentRole": "golden-role",
            "canOpen": false,
            "canRename": false,
            "canStop": true,
            "cursorTitle": "golden-cursor-title",
            "customTitle": "golden-official",
            "entrypoint": "golden-entry",
            "firstPrompt": "cursor question",
            "gitBranch": null,
            "id": "golden-id",
            "internalKind": "golden-internal",
            "kind": "background",
            "lastAssistantMessage": "cursor answer",
            "latestMessage": "cursor answer",
            "messageCount": 2,
            "modified": "2020-09-13T12:26:40+00:00",
            "officialName": "golden-official",
            "parentThreadId": "golden-parent",
            "pendingToolName": null,
            "pid": 4242,
            "projectPath": "/golden/cwd",
            "provider": "cursor",
            "rootSessionId": "golden-root",
            "sessionKey": "cursor:golden-id",
            "sessionName": "golden-nick",
            "sourceHealth": "partial",
            "startedAtMs": 1_600_000_000_000_i64,
            "status": "Working",
            "summary": null,
            "surface": "cursor"
        })
    );
    assert_eq!(preview.as_deref(), Some("cursor answer"));
}

#[test]
fn golden_opencode_session_card() {
    let mut detected = golden_detected(SessionProvider::Opencode, SessionSurface::Cli);
    detected.opencode_summary = Some(crate::session::opencode::OpenCodeSummary {
        modified: "2020-01-02T03:04:05Z".to_string(),
        status: SessionStatus::Working,
        diagnostic: "opencode diagnostic".to_string(),
        uncertain: None,
        stale: false,
    });
    let (value, preview) = golden_enrich(detected);
    assert_eq!(
        value,
        serde_json::json!({
            "agentKind": "subagent",
            "agentNickname": "golden-nick",
            "agentPath": "golden/agent/path",
            "agentRole": "golden-role",
            "canOpen": false,
            "canRename": false,
            "canStop": true,
            "customTitle": null,
            "entrypoint": "golden-entry",
            "firstPrompt": "golden-official",
            "gitBranch": null,
            "id": "golden-id",
            "internalKind": "golden-internal",
            "kind": "background",
            "latestMessage": "opencode diagnostic",
            "messageCount": 0,
            "modified": "2020-01-02T03:04:05Z",
            "officialName": "golden-official",
            "parentThreadId": "golden-parent",
            "pendingToolName": null,
            "pid": 4242,
            "projectPath": "/golden/cwd",
            "provider": "opencode",
            "rootSessionId": "golden-root",
            "sessionKey": "opencode:golden-id",
            "sessionName": "golden-project",
            "sourceHealth": "stale",
            "startedAtMs": 1_600_000_000_000_i64,
            "status": "Working",
            "summary": null,
            "surface": "cli"
        })
    );
    assert_eq!(preview.as_deref(), None);
}

#[test]
fn golden_pi_session_card() {
    let mut detected = golden_detected(SessionProvider::Pi, SessionSurface::Cli);
    let mut summary = crate::session::pi::PiTranscriptSummary::default();
    summary.session_id = "golden-id".to_string();
    summary.first_prompt = Some("   ".to_string());
    summary.latest_snippet = Some("pi snippet".to_string());
    summary.latest_assistant_text = Some("pi assistant text".to_string());
    summary.message_count = 7;
    summary.lifecycle = PiLifecycle::Working;
    summary.empty = true;
    summary.pending_tool_name = Some("pi-tool".to_string());
    summary.last_timestamp = "2020-01-02T03:04:05Z".to_string();
    detected.pi_summary = Some(summary);
    let (value, preview) = golden_enrich(detected);
    assert_eq!(
        value,
        serde_json::json!({
            "agentKind": "subagent",
            "agentNickname": "golden-nick",
            "agentPath": "golden/agent/path",
            "agentRole": "golden-role",
            "canOpen": false,
            "canRename": false,
            "canStop": true,
            "customTitle": null,
            "entrypoint": "golden-entry",
            "firstPrompt": "(No conversation yet)",
            "gitBranch": null,
            "id": "golden-id",
            "internalKind": "golden-internal",
            "kind": "background",
            "lastAssistantMessage": "pi assistant text",
            "latestMessage": "pi snippet",
            "messageCount": 7,
            "modified": "2020-01-02T03:04:05Z",
            "officialName": "golden-official",
            "parentThreadId": "golden-parent",
            "pendingToolName": "pi-tool",
            "pid": 4242,
            "projectPath": "/golden/cwd",
            "provider": "pi",
            "rootSessionId": "golden-root",
            "sessionKey": "pi:golden-id",
            "sessionName": "golden-nick",
            "sourceHealth": "stale",
            "startedAtMs": 1_600_000_000_000_i64,
            "status": "Connecting",
            "summary": null,
            "surface": "cli"
        })
    );
    assert_eq!(preview.as_deref(), Some("pi assistant text"));
}
