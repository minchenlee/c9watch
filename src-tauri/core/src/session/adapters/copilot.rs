//! GitHub Copilot CLI (roadmap M9): one folder per session under
//! `~/.copilot/session-state/<session-id>/`, whose `events.jsonl` is the
//! session's event log. Read only; preview, not verified.
//!
//! Where this comes from. The location is GitHub's documentation
//! (docs.github.com, "GitHub Copilot CLI configuration directory" and
//! "About GitHub Copilot CLI session data", read 2026-12-04). The record
//! shape is the session event schema shipped in the npm package
//! `@github/copilot` 1.0.121 (`schemas/session-events.schema.json` and
//! `copilot-sdk/generated/session-events.d.ts`), read without running it.
//! No real Copilot CLI record has been read: the corpus has none yet
//! (`corpusDir: null` in the harness registry) and the tests use a
//! synthetic fixture (`tests/fixtures/copilot-synthetic.json`), so what
//! follows is the schema's word, not an observation.
//!
//! Each line is `{type, data, id, timestamp, parentId, agentId?, ...}`.
//! Events the schema marks `ephemeral` are "not persisted to the session
//! event log on disk" (among them `session.idle`, `assistant.idle` and
//! `user_input.requested`), so the status reads only these:
//!
//! - `user.message`, `assistant.turn_start`, a pending
//!   `tool.execution_start` or an `assistant.message` with tool requests:
//!   working;
//! - `assistant.turn_end` after a message with no tool request, `abort`,
//!   `session.task_complete` or `session.error`: the turn ended (idle;
//!   `session.error` also marks the turn as ended with an error);
//! - a `permission.requested` with no `permission.completed` for its
//!   `requestId`, or a pending `ask_user` tool: needs the user;
//! - `session.shutdown`: the session ended, no row;
//! - `session.start`, `session.resume`: idle, nothing pending.
//!
//! Events of a subagent (with `agentId`, or a turn with `parentToolCallId`)
//! do not move the main agent's turn; their permission requests do (the
//! user still has to answer). A record of a status type whose fields are
//! not what the schema says makes the status uncertain (roadmap M2 case
//! (b)) until a record that is understood follows.
//!
//! Liveness: no process evidence. Whether the CLI keeps `events.jsonl`
//! open, and the name of its per-session in-use lock, are not confirmed, so
//! a session is shown while its log was written in the last 30 minutes
//! (idle) or 4 hours (working or waiting), and not after `session.shutdown`.
//! A killed Copilot CLI therefore stays listed until that window ends (an
//! accuracy-matrix gap).

use super::{Capabilities, DataSource, Detection, ProviderAdapter};
use crate::session::conversation::{Conversation, ConversationMessage};
use crate::session::enrichment::{
    base_session, nickname_or_project, truncate_string, with_certainty, EnrichContext, Session,
};
use crate::session::owners::ProviderSourceOwners;
use crate::session::record_health::{describe, RecordHealth};
use crate::session::source::{
    health_from_last_timestamp, DetectedSession, DetectionDiagnostics, ProviderPayload,
    SessionIdentity, SessionProvider, SessionSurface,
};
use crate::session::{MessageType, SessionStatus};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use std::time::SystemTime;

/// An idle session is listed while its log was written this recently.
const IDLE_WINDOW_SECS: u64 = 30 * 60;
/// A working or waiting session is listed this long after its last write.
const ACTIVE_WINDOW_SECS: u64 = 4 * 60 * 60;
/// The tool Copilot asks the user a question with.
const ASK_USER_TOOL: &str = "ask_user";
/// Summaries kept between polls, by log path.
const MAX_CACHED: usize = 128;

pub(crate) struct CopilotAdapter;

impl ProviderAdapter for CopilotAdapter {
    fn provider(&self) -> SessionProvider {
        SessionProvider::Copilot
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            data_sources: &[DataSource::Files],
            detection: true,
            conversation: true,
            waiting_signal: true,
            error_marker: true,
            record_times: true,
            // A wait counts from the time of the last event, as for the
            // other readers (`record_times`): no report gives its start.
            wait_start: false,
            ..Capabilities::NONE
        }
    }

    fn detect_checked(&self, _owners: &ProviderSourceOwners) -> Result<Detection, String> {
        let home = dirs::home_dir().ok_or("the home directory was not found")?;
        detect_under(&home).map(|sessions| Detection {
            sessions,
            diagnostics: Some(DetectionDiagnostics::default()),
        })
    }

    fn detect_polled(&self, _owners: &ProviderSourceOwners) -> Option<Detection> {
        let home = dirs::home_dir()?;
        detect_under(&home).ok().map(|sessions| Detection {
            sessions,
            diagnostics: Some(DetectionDiagnostics::default()),
        })
    }

    fn observe_status_record(&self, health: &mut RecordHealth, value: &Value) {
        let kind = value.get("type").and_then(Value::as_str);
        if !kind.is_some_and(is_status_type) {
            return;
        }
        health.uncertain = status_record_problem(value);
    }

    fn reference_ids(&self, home: &Path, prefix: &str) -> Vec<String> {
        self.reference_ids_checked(home, prefix).unwrap_or_default()
    }

    /// A session folder that cannot be listed is named, not read as "no
    /// such session"; a missing one holds no session.
    fn reference_ids_checked(&self, home: &Path, prefix: &str) -> Result<Vec<String>, String> {
        let mut ids: Vec<String> = session_logs(&sessions_root(home))?
            .into_iter()
            .map(|(id, _)| id)
            .filter(|id| id.starts_with(prefix))
            .collect();
        ids.sort();
        Ok(ids)
    }

    /// The session's `events.jsonl` (`path`): gone when it or its session
    /// folder is missing, unknown when either cannot be read (a file where
    /// the folder should be, no permission). Copilot sessions are not in
    /// the local index yet (no `history`); this is what its sweep would
    /// ask.
    fn source_state(
        &self,
        path: &Path,
        _session_id: &str,
    ) -> crate::session::local_index::SourceState {
        crate::session::local_index::source_state(path)
    }

    fn enrich(
        &self,
        detected: DetectedSession,
        identity: SessionIdentity,
        _ctx: &EnrichContext,
    ) -> Option<Session> {
        let summary = detected
            .payload
            .as_ref()
            .and_then(|p| p.get::<CopilotSummary>())
            .cloned()?;
        let window = if summary.phase == Phase::Idle {
            IDLE_WINDOW_SECS
        } else {
            ACTIVE_WINDOW_SECS
        };
        let status = match summary.phase {
            Phase::Waiting => SessionStatus::NeedsAttention,
            Phase::Working if summary.message_count == 0 => SessionStatus::Connecting,
            Phase::Working => SessionStatus::Working,
            Phase::Idle | Phase::Ended => SessionStatus::WaitingForInput,
        };
        Some(with_certainty(
            summary.health.uncertain.clone(),
            Session {
                session_name: nickname_or_project(&detected),
                first_prompt: summary
                    .first_prompt
                    .as_deref()
                    .map(|p| truncate_string(p, 100))
                    .filter(|p| !p.trim().is_empty())
                    .unwrap_or_else(|| "(No conversation yet)".to_string()),
                model: summary.model.clone(),
                message_count: summary.message_count,
                modified: summary.last_timestamp.clone(),
                status,
                source_health: Some(health_from_last_timestamp(&summary.last_timestamp, window)),
                latest_message: summary
                    .latest_message
                    .as_deref()
                    .map(|m| truncate_string(m, 200))
                    .unwrap_or_default(),
                notification_preview: summary.latest_assistant.clone(),
                pending_tool_name: summary.pending_tool_name.clone(),
                turn_ended_with_error: summary.ended_with_error,
                ..base_session(detected, identity)
            },
        ))
    }

    fn conversation(
        &self,
        home: &Path,
        session_id: &str,
        include_tools: bool,
        on_progress: &mut dyn FnMut(u64, u64),
    ) -> Result<Conversation, String> {
        on_progress(0, 1);
        let messages = read_conversation(home, session_id, include_tools)?;
        on_progress(1, 1);
        Ok(Conversation {
            session_id: session_id.into(),
            provider: self.provider(),
            messages,
        })
    }
}

// ── Reading ─────────────────────────────────────────────────────────

/// `~/.copilot/session-state` under `home` (the registry's `dataRoot`).
/// `COPILOT_HOME`, which moves the whole folder, is not followed.
pub(crate) fn sessions_root(home: &Path) -> PathBuf {
    crate::harness::data_root(crate::harness::entry(SessionProvider::Copilot), home, None)
}

/// `(session id, events.jsonl)` of every session folder under `root`.
/// `Ok(empty)` when the folder does not exist; `Err` when it exists and
/// cannot be listed.
fn session_logs(root: &Path) -> Result<Vec<(String, PathBuf)>, String> {
    let entries = match std::fs::read_dir(root) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(_) => return Err("GitHub Copilot CLI's session folder could not be read".into()),
    };
    Ok(entries
        .flatten()
        .filter_map(|entry| {
            let id = entry.file_name().to_str()?.to_string();
            let log = entry.path().join("events.jsonl");
            log.is_file().then_some((id, log))
        })
        .collect())
}

/// The live sessions under `home`: logs written within their window and
/// not ended.
pub(crate) fn detect_under(home: &Path) -> Result<Vec<DetectedSession>, String> {
    detect_at(home, SystemTime::now())
}

fn detect_at(home: &Path, now: SystemTime) -> Result<Vec<DetectedSession>, String> {
    static CACHE: LazyLock<Mutex<HashMap<PathBuf, (FileStamp, CopilotSummary)>>> =
        LazyLock::new(|| Mutex::new(HashMap::new()));
    let mut sessions = Vec::new();
    let mut seen = Vec::new();
    for (id, log) in session_logs(&sessions_root(home))? {
        let Ok(meta) = std::fs::metadata(&log) else {
            continue;
        };
        let age = meta
            .modified()
            .ok()
            .and_then(|t| now.duration_since(t).ok())
            .map_or(u64::MAX, |d| d.as_secs());
        if age >= ACTIVE_WINDOW_SECS {
            continue;
        }
        let stamp = FileStamp::of(&meta);
        let cached = CACHE.lock().ok().and_then(|c| {
            c.get(&log)
                .filter(|(s, _)| *s == stamp)
                .map(|(_, v)| v.clone())
        });
        let summary = match cached {
            Some(summary) => summary,
            None => {
                let Ok(text) = std::fs::read(&log) else {
                    continue;
                };
                let summary = summarize(&String::from_utf8_lossy(&text));
                if let Ok(mut cache) = CACHE.lock() {
                    if cache.len() >= MAX_CACHED {
                        cache.clear();
                    }
                    cache.insert(log.clone(), (stamp, summary.clone()));
                }
                summary
            }
        };
        seen.push(log);
        let window = match summary.phase {
            Phase::Ended => continue,
            Phase::Idle => IDLE_WINDOW_SECS,
            Phase::Working | Phase::Waiting => ACTIVE_WINDOW_SECS,
        };
        if age >= window {
            continue;
        }
        let cwd = summary.cwd.clone().unwrap_or_default();
        let project_name = crate::session::project_name_from_path(&cwd);
        let base = DetectedSession::read_only(
            SessionProvider::Copilot,
            SessionSurface::Cli,
            PathBuf::from(&cwd),
            id,
            project_name,
        );
        sessions.push(DetectedSession {
            started_at_ms: summary.started_at_ms,
            payload: Some(ProviderPayload::new(summary)),
            ..base
        });
    }
    if let Ok(mut cache) = CACHE.lock() {
        cache.retain(|path, _| !path.starts_with(sessions_root(home)) || seen.contains(path));
    }
    sessions.sort_by(|a, b| a.session_id.cmp(&b.session_id));
    Ok(sessions)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FileStamp {
    len: u64,
    modified: Option<SystemTime>,
}

impl FileStamp {
    fn of(meta: &std::fs::Metadata) -> Self {
        Self {
            len: meta.len(),
            modified: meta.modified().ok(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Phase {
    /// Nothing pending; the turn ended or none started.
    #[default]
    Idle,
    Working,
    /// A permission prompt or an `ask_user` question is open.
    Waiting,
    /// `session.shutdown`.
    Ended,
}

/// What one session's log says, for the card.
#[derive(Debug, Clone, Default)]
pub(crate) struct CopilotSummary {
    phase: Phase,
    cwd: Option<String>,
    model: Option<String>,
    first_prompt: Option<String>,
    latest_message: Option<String>,
    latest_assistant: Option<String>,
    message_count: u32,
    last_timestamp: String,
    started_at_ms: Option<i64>,
    pending_tool_name: Option<String>,
    ended_with_error: bool,
    health: RecordHealth,
}

/// The state of the main agent's turn while the log is read.
#[derive(Default)]
struct Turn {
    phase: Phase,
    /// Main-agent tools started and not completed: call id → tool name.
    tools: BTreeMap<String, String>,
    /// Permission requests not completed: request id → what is asked.
    permissions: BTreeMap<String, String>,
    /// The last main-agent message asked for tools.
    wants_tools: bool,
}

fn data_str<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value.get("data")?.get(key)?.as_str()
}

/// Whether the event belongs to a subagent rather than the main agent.
fn is_subagent_event(value: &Value) -> bool {
    value
        .get("agentId")
        .and_then(Value::as_str)
        .is_some_and(|id| !id.is_empty())
        || data_str(value, "parentToolCallId").is_some_and(|id| !id.is_empty())
}

/// The event types the status reads.
fn is_status_type(kind: &str) -> bool {
    matches!(
        kind,
        "session.start"
            | "session.resume"
            | "session.shutdown"
            | "session.error"
            | "session.task_complete"
            | "user.message"
            | "assistant.turn_start"
            | "assistant.message"
            | "assistant.turn_end"
            | "tool.execution_start"
            | "tool.execution_complete"
            | "permission.requested"
            | "permission.completed"
            | "abort"
    )
}

/// Why a status record is not understood, or `None` when it is: the field
/// the status needs is missing or not of the schema's type.
fn status_record_problem(value: &Value) -> Option<String> {
    let kind = value.get("type").and_then(Value::as_str)?;
    let Some(data) = value.get("data").filter(|d| d.is_object()) else {
        return Some(format!(
            "a Copilot {} record without data",
            describe(Some(kind))
        ));
    };
    let need = |key: &str| data.get(key).and_then(Value::as_str).is_none();
    let missing = match kind {
        "tool.execution_start" => need("toolCallId") || need("toolName"),
        "tool.execution_complete" => need("toolCallId"),
        "permission.requested" | "permission.completed" => need("requestId"),
        "assistant.message" => data.get("toolRequests").is_some_and(|t| !t.is_array()),
        "session.shutdown" => need("shutdownType"),
        _ => false,
    };
    missing.then(|| {
        format!(
            "a Copilot {} record c9watch cannot read",
            describe(Some(kind))
        )
    })
}

/// Text of a user or assistant message.
fn content(value: &Value) -> Option<String> {
    data_str(value, "content")
        .map(str::trim)
        .filter(|c| !c.is_empty())
        .map(str::to_string)
}

/// Reads a whole log. A last line without its newline is still being
/// written and is left out.
fn summarize(text: &str) -> CopilotSummary {
    let complete = match text.rfind('\n') {
        Some(i) => &text[..i],
        None => "",
    };
    let mut summary = CopilotSummary::default();
    let mut turn = Turn::default();
    for line in complete.split('\n') {
        if line.trim().is_empty() {
            continue;
        }
        summary.health.observe_line_with(&CopilotAdapter, line);
        let Ok(value) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        if let Some(ts) = value.get("timestamp").and_then(Value::as_str) {
            summary.last_timestamp = ts.to_string();
        }
        if status_record_problem(&value).is_some() {
            continue;
        }
        apply(&mut summary, &mut turn, &value);
    }
    summary.phase = turn.phase;
    summary.pending_tool_name = None;
    if turn.phase == Phase::Ended {
        return summary;
    }
    if let Some(asked) = turn.permissions.values().next_back() {
        summary.phase = Phase::Waiting;
        summary.pending_tool_name = Some(asked.clone());
    } else if turn.tools.values().any(|t| t == ASK_USER_TOOL) {
        summary.phase = Phase::Waiting;
        // The name `away::waiting_for` reads as a question.
        summary.pending_tool_name = Some("Question".to_string());
    } else if !turn.tools.is_empty() {
        summary.phase = Phase::Working;
    }
    summary
}

fn apply(summary: &mut CopilotSummary, turn: &mut Turn, value: &Value) {
    let kind = value.get("type").and_then(Value::as_str).unwrap_or("");
    let subagent = is_subagent_event(value);
    match kind {
        "session.start" | "session.resume" => {
            if let Some(cwd) = value.pointer("/data/context/cwd").and_then(Value::as_str) {
                summary.cwd = Some(cwd.to_string());
            }
            if let Some(model) = data_str(value, "selectedModel") {
                summary.model = Some(model.to_string());
            }
            if kind == "session.start" {
                summary.started_at_ms = data_str(value, "startTime")
                    .and_then(|t| chrono::DateTime::parse_from_rfc3339(t).ok())
                    .map(|t| t.timestamp_millis());
            }
            // A new process: nothing of the old one is pending.
            *turn = Turn::default();
        }
        "session.shutdown" => turn.phase = Phase::Ended,
        "permission.requested" => {
            let id = data_str(value, "requestId").unwrap_or_default().to_string();
            let asked = value
                .pointer("/data/permissionRequest/kind")
                .and_then(Value::as_str)
                .unwrap_or("permission")
                .to_string();
            turn.permissions.insert(id, asked);
        }
        "permission.completed" => {
            if let Some(id) = data_str(value, "requestId") {
                turn.permissions.remove(id);
            }
        }
        _ if subagent => {}
        "user.message" => {
            if let Some(text) = content(value) {
                summary.first_prompt.get_or_insert_with(|| text.clone());
                summary.latest_message = Some(text);
            }
            summary.message_count += 1;
            summary.ended_with_error = false;
            turn.phase = Phase::Working;
        }
        "assistant.turn_start" => turn.phase = Phase::Working,
        "assistant.message" => {
            if let Some(text) = content(value) {
                summary.latest_message = Some(text.clone());
                summary.latest_assistant = Some(text);
            }
            if let Some(model) = data_str(value, "model") {
                summary.model = Some(model.to_string());
            }
            summary.message_count += 1;
            turn.wants_tools = value
                .pointer("/data/toolRequests")
                .and_then(Value::as_array)
                .is_some_and(|t| !t.is_empty());
            turn.phase = Phase::Working;
        }
        "tool.execution_start" => {
            let id = data_str(value, "toolCallId").unwrap_or_default();
            let name = data_str(value, "toolName").unwrap_or_default();
            turn.tools.insert(id.to_string(), name.to_string());
            turn.phase = Phase::Working;
        }
        "tool.execution_complete" => {
            if let Some(id) = data_str(value, "toolCallId") {
                turn.tools.remove(id);
            }
        }
        "assistant.turn_end" => {
            // The agent loop goes on after tools ran; it ends on a message
            // that asks for none.
            if !turn.wants_tools && turn.tools.is_empty() {
                turn.phase = Phase::Idle;
            }
        }
        "abort" | "session.task_complete" => {
            turn.tools.clear();
            turn.phase = Phase::Idle;
        }
        "session.error" => {
            turn.tools.clear();
            turn.phase = Phase::Idle;
            summary.ended_with_error = true;
        }
        _ => {}
    }
}

/// The conversation of `session_id` under `home`: the main agent's user and
/// assistant messages, and with `include_tools` its tool calls and results.
fn read_conversation(
    home: &Path,
    session_id: &str,
    include_tools: bool,
) -> Result<Vec<ConversationMessage>, String> {
    if session_id.is_empty() || session_id.contains(['/', '\\']) || session_id.starts_with('.') {
        return Err(format!("Copilot session {session_id} not found"));
    }
    let log = sessions_root(home).join(session_id).join("events.jsonl");
    let text = std::fs::read_to_string(&log)
        .map_err(|_| format!("Copilot session {session_id} not found"))?;
    let mut messages = Vec::new();
    for line in text.lines() {
        let Ok(value) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        if is_subagent_event(&value) {
            continue;
        }
        let timestamp = value
            .get("timestamp")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let (kind, text) = match value.get("type").and_then(Value::as_str) {
            Some("user.message") => (MessageType::User, content(&value)),
            Some("assistant.message") => (MessageType::Assistant, content(&value)),
            Some("tool.execution_start") if include_tools => (
                MessageType::ToolUse,
                data_str(&value, "toolName").map(str::to_string),
            ),
            Some("tool.execution_complete") if include_tools => (
                MessageType::ToolResult,
                value
                    .pointer("/data/result/content")
                    .or_else(|| value.pointer("/data/error/message"))
                    .and_then(Value::as_str)
                    .map(|t| truncate_string(t, 2000)),
            ),
            _ => continue,
        };
        if let Some(text) = text {
            messages.push(ConversationMessage::text(timestamp, kind, text));
        }
    }
    Ok(messages)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::enrichment::enrich_detected_sessions;
    use serde_json::json;
    use std::time::Duration;

    /// The synthetic fixture: made by hand from the 1.0.121 schema, never
    /// written by Copilot CLI (see its `origin`).
    fn fixture() -> Value {
        let path =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/copilot-synthetic.json");
        serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
    }

    fn lines(records: &[Value]) -> String {
        records
            .iter()
            .map(|r| serde_json::to_string(r).unwrap() + "\n")
            .collect()
    }

    /// Writes `records` as the log of `id` under `home`, written `age` ago.
    pub(crate) fn write_log(home: &Path, id: &str, records: &[Value], age: Duration) -> PathBuf {
        let log = sessions_root(home).join(id).join("events.jsonl");
        std::fs::create_dir_all(log.parent().unwrap()).unwrap();
        std::fs::write(&log, lines(records)).unwrap();
        std::fs::File::options()
            .write(true)
            .open(&log)
            .unwrap()
            .set_modified(SystemTime::now() - age)
            .unwrap();
        log
    }

    fn event(kind: &str, data: Value) -> Value {
        json!({"type": kind, "id": "e", "parentId": null, "timestamp": "2026-01-01T00:00:00Z", "data": data})
    }

    fn status_of(records: &[Value]) -> (Phase, Option<String>) {
        let s = summarize(&lines(records));
        (s.phase, s.pending_tool_name)
    }

    #[test]
    fn the_fixture_is_labelled_synthetic_and_unverified() {
        let f = fixture();
        assert_eq!(f["origin"], "synthetic");
        assert_eq!(f["realRecord"], false);
        assert!(f["builtFrom"]["package"]
            .as_str()
            .unwrap()
            .contains("@github/copilot"));
        let entry = crate::harness::entry(SessionProvider::Copilot);
        assert_eq!(entry.corpus_dir, None);
        assert_eq!(entry.verified_version, "");
        assert!(!entry.version_probe);
    }

    #[test]
    fn every_fixture_record_type_is_known_and_understood() {
        let f = fixture();
        let summary = summarize(&lines(f["records"].as_array().unwrap()));
        assert!(summary.health.records > 0);
        assert!(
            summary.health.unknown_types.is_empty(),
            "{:?}",
            summary.health
        );
        assert_eq!(summary.health.unreadable_records, 0);
        assert_eq!(summary.health.uncertain, None);
    }

    /// The fixture through detection, the card and `c9watch list`'s output,
    /// compared with `tests/fixtures/cli-golden/list-copilot.json`.
    #[test]
    fn synthetic_fixture_replays_to_the_list_golden() {
        let f = fixture();
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().join("home");
        let id = f["sessionId"].as_str().unwrap();
        write_log(
            &home,
            id,
            f["records"].as_array().unwrap(),
            Duration::from_secs(60),
        );
        let detected = detect_under(&home).unwrap();
        assert_eq!(detected.len(), 1);
        let (sessions, _) =
            enrich_detected_sessions(detected, DetectionDiagnostics::default()).unwrap();
        assert_eq!(sessions.len(), 1);
        let session = &sessions[0];
        assert_eq!(session.id, id);
        assert_eq!(session.provider, SessionProvider::Copilot);
        assert_eq!(
            serde_json::to_value(&session.status).unwrap(),
            f["expectedStatus"]
        );
        assert_eq!(session.project_path, f["cwd"].as_str().unwrap());
        assert!(!session.can_open && !session.can_stop && !session.can_rename);
        #[cfg(feature = "cli")]
        {
            let output = crate::cli::list_output(
                sessions,
                DetectionDiagnostics::default(),
                None,
                None,
                false,
            );
            let text = serde_json::to_string_pretty(&output).unwrap() + "\n";
            let golden = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/cli-golden");
            crate::session::corpus_support::check_raw_golden(&golden, "list-copilot", &text);
        }
    }

    #[test]
    fn the_fixture_conversation_has_its_messages_and_tools() {
        let f = fixture();
        let tmp = tempfile::tempdir().unwrap();
        let id = f["sessionId"].as_str().unwrap();
        write_log(
            tmp.path(),
            id,
            f["records"].as_array().unwrap(),
            Duration::ZERO,
        );
        let without = read_conversation(tmp.path(), id, false).unwrap();
        assert_eq!(
            without.len(),
            f["conversationMessages"].as_u64().unwrap() as usize
        );
        let with = read_conversation(tmp.path(), id, true).unwrap();
        let tools = with
            .iter()
            .filter(|m| m.message_type == MessageType::ToolUse)
            .count();
        assert_eq!(tools, f["toolCalls"].as_u64().unwrap() as usize);
        assert!(read_conversation(tmp.path(), "../x", false).is_err());
        assert!(read_conversation(tmp.path(), "missing", false).is_err());
        let refs = CopilotAdapter.reference_ids(tmp.path(), &id[..4]);
        assert_eq!(refs, [id.to_string()]);
    }

    #[test]
    fn statuses_follow_the_persisted_events() {
        let start = event(
            "session.start",
            json!({"sessionId": "s", "version": 1, "producer": "p", "copilotVersion": "1.0.121", "startTime": "2026-01-01T00:00:00Z"}),
        );
        let prompt = event("user.message", json!({"content": "synthetic"}));
        let asks_tool = event(
            "assistant.message",
            json!({"messageId": "m", "content": "", "toolRequests": [{"toolCallId": "c1", "name": "bash"}]}),
        );
        let tool = event(
            "tool.execution_start",
            json!({"toolCallId": "c1", "toolName": "bash"}),
        );
        let done = event(
            "tool.execution_complete",
            json!({"toolCallId": "c1", "success": true}),
        );
        let end = event("assistant.turn_end", json!({"turnId": "0"}));
        let reply = event(
            "assistant.message",
            json!({"messageId": "m2", "content": "done"}),
        );
        assert_eq!(status_of(std::slice::from_ref(&start)).0, Phase::Idle);
        assert_eq!(
            status_of(&[start.clone(), prompt.clone()]).0,
            Phase::Working
        );
        assert_eq!(
            status_of(&[
                start.clone(),
                prompt.clone(),
                asks_tool.clone(),
                tool.clone()
            ])
            .0,
            Phase::Working
        );
        // Tools ran, the turn ended, the loop goes on.
        assert_eq!(
            status_of(&[
                start.clone(),
                prompt.clone(),
                asks_tool.clone(),
                tool.clone(),
                done.clone(),
                end.clone()
            ])
            .0,
            Phase::Working
        );
        assert_eq!(
            status_of(&[start.clone(), prompt.clone(), reply.clone(), end.clone()]).0,
            Phase::Idle
        );
        // A permission prompt waits until it completes.
        let asked = event(
            "permission.requested",
            json!({"requestId": "r1", "permissionRequest": {"kind": "shell"}}),
        );
        let answered = event(
            "permission.completed",
            json!({"requestId": "r1", "result": {"kind": "approved"}}),
        );
        assert_eq!(
            status_of(&[
                start.clone(),
                prompt.clone(),
                asks_tool.clone(),
                tool.clone(),
                asked.clone()
            ]),
            (Phase::Waiting, Some("shell".into()))
        );
        assert_eq!(
            status_of(&[
                start.clone(),
                prompt.clone(),
                asks_tool.clone(),
                tool.clone(),
                asked.clone(),
                answered
            ])
            .0,
            Phase::Working
        );
        // A question to the user.
        let ask = event(
            "tool.execution_start",
            json!({"toolCallId": "c2", "toolName": "ask_user"}),
        );
        assert_eq!(
            status_of(&[start.clone(), prompt.clone(), ask]),
            (Phase::Waiting, Some("Question".into()))
        );
        // Interrupted, failed, ended.
        let abort = event("abort", json!({"reason": "user_initiated"}));
        assert_eq!(
            status_of(&[start.clone(), prompt.clone(), tool.clone(), abort]).0,
            Phase::Idle
        );
        let error = event(
            "session.error",
            json!({"errorType": "model", "message": "m"}),
        );
        let s = summarize(&lines(&[start.clone(), prompt.clone(), error]));
        assert_eq!(s.phase, Phase::Idle);
        assert!(s.ended_with_error);
        let shutdown = event("session.shutdown", json!({"shutdownType": "routine"}));
        assert_eq!(
            status_of(&[start.clone(), prompt.clone(), shutdown]).0,
            Phase::Ended
        );
        // A subagent's tool does not hold the main turn; its prompt does.
        let mut sub_tool = tool.clone();
        sub_tool["agentId"] = json!("agent-1");
        assert_eq!(
            status_of(&[
                start.clone(),
                prompt.clone(),
                reply.clone(),
                end.clone(),
                sub_tool
            ])
            .0,
            Phase::Idle
        );
        let mut sub_ask = asked.clone();
        sub_ask["agentId"] = json!("agent-1");
        assert_eq!(
            status_of(&[start.clone(), prompt, reply, end, sub_ask]).0,
            Phase::Waiting
        );
        // A resumed process has nothing pending.
        let resume = event(
            "session.resume",
            json!({"eventCount": 3, "resumeTime": "2026-01-01T00:00:00Z"}),
        );
        assert_eq!(status_of(&[start, asked, resume]).0, Phase::Idle);
    }

    #[test]
    fn a_status_record_c9watch_cannot_read_is_uncertain_until_a_known_one() {
        let start = event(
            "session.start",
            json!({"sessionId": "s", "version": 1, "producer": "p", "copilotVersion": "1.0.121", "startTime": "2026-01-01T00:00:00Z"}),
        );
        let odd = event("tool.execution_start", json!({"tool": "renamed field"}));
        let s = summarize(&lines(&[start.clone(), odd.clone()]));
        assert_eq!(
            s.health.uncertain.as_deref(),
            Some("a Copilot \"tool.execution_start\" record c9watch cannot read")
        );
        let prompt = event("user.message", json!({"content": "x"}));
        assert_eq!(
            summarize(&lines(&[start.clone(), odd, prompt]))
                .health
                .uncertain,
            None
        );
        // An unknown event type is counted, and does not make it uncertain.
        let new = event("assistant.brand_new", json!({}));
        let s = summarize(&lines(&[start, new]));
        assert_eq!(s.health.unknown_types.get("assistant.brand_new"), Some(&1));
        assert_eq!(s.health.uncertain, None);
        // A last line without its newline is still being written.
        let s = summarize("{\"type\":\"user.message\",\"data\":{\"con");
        assert_eq!(s.health.records, 0);
    }

    #[test]
    fn an_uncertain_session_is_not_shown_as_waiting() {
        let tmp = tempfile::tempdir().unwrap();
        let records = [
            event(
                "session.start",
                json!({"sessionId": "s", "version": 1, "producer": "p", "copilotVersion": "1.0.121", "startTime": "2026-01-01T00:00:00Z", "context": {"cwd": "/tmp/p"}}),
            ),
            event(
                "permission.requested",
                json!({"requestId": "r1", "permissionRequest": {"kind": "shell"}}),
            ),
            event("tool.execution_start", json!({"tool": "renamed field"})),
        ];
        write_log(tmp.path(), "s-1", &records, Duration::from_secs(5));
        let (sessions, _) = enrich_detected_sessions(
            detect_under(tmp.path()).unwrap(),
            DetectionDiagnostics::default(),
        )
        .unwrap();
        assert_eq!(sessions[0].status, SessionStatus::Connecting);
        assert_eq!(sessions[0].waiting_for, None);
        assert!(sessions[0].status_certainty_reason.is_some());
    }

    #[test]
    fn windows_and_shutdown_decide_what_is_listed() {
        let tmp = tempfile::tempdir().unwrap();
        let start = event(
            "session.start",
            json!({"sessionId": "s", "version": 1, "producer": "p", "copilotVersion": "1.0.121", "startTime": "2026-01-01T00:00:00Z"}),
        );
        let prompt = event("user.message", json!({"content": "x"}));
        let shutdown = event("session.shutdown", json!({"shutdownType": "routine"}));
        write_log(
            tmp.path(),
            "idle-old",
            std::slice::from_ref(&start),
            Duration::from_secs(IDLE_WINDOW_SECS + 5),
        );
        write_log(
            tmp.path(),
            "working-old",
            &[start.clone(), prompt.clone()],
            Duration::from_secs(IDLE_WINDOW_SECS + 5),
        );
        write_log(
            tmp.path(),
            "ended",
            &[start.clone(), shutdown],
            Duration::from_secs(5),
        );
        write_log(
            tmp.path(),
            "too-old",
            &[start, prompt],
            Duration::from_secs(ACTIVE_WINDOW_SECS + 5),
        );
        let ids: Vec<_> = detect_under(tmp.path())
            .unwrap()
            .into_iter()
            .filter_map(|d| d.session_id)
            .collect();
        assert_eq!(ids, ["working-old"]);
        assert_eq!(detect_under(&tmp.path().join("none")).unwrap().len(), 0);
    }

    /// A bare id that is a Copilot session's makes a bare rename ask for a
    /// provider (`ProviderSourceOwners::has_non_claude_session`).
    #[test]
    fn the_rename_guard_sees_copilot_sessions() {
        use crate::session::owners::other_provider_has_session_under;
        let tmp = tempfile::tempdir().unwrap();
        let start = event(
            "session.start",
            json!({"sessionId": "s", "version": 1, "producer": "p", "copilotVersion": "1.0.121", "startTime": "2026-01-01T00:00:00Z"}),
        );
        let id = "0b7e4c2a-0000-4000-8000-0000000000aa";
        write_log(tmp.path(), id, &[start], Duration::ZERO);
        assert!(other_provider_has_session_under(tmp.path(), id));
        assert!(!other_provider_has_session_under(tmp.path(), &id[..8]));
        assert!(!other_provider_has_session_under(tmp.path(), "missing"));
    }

    /// `source_state`: present with its log, gone with no session folder
    /// (or no log in it), unknown when a file stands where the folder
    /// should be.
    #[test]
    fn source_state_follows_the_session_folder() {
        use crate::session::local_index::SourceState;
        let tmp = tempfile::tempdir().unwrap();
        let id = "0b7e4c2a-0000-4000-8000-0000000000bb";
        let start = event(
            "session.start",
            json!({"sessionId": "s", "version": 1, "producer": "p", "copilotVersion": "1.0.121", "startTime": "2026-01-01T00:00:00Z"}),
        );
        write_log(tmp.path(), id, &[start], Duration::ZERO);
        let root = sessions_root(tmp.path());
        let log = root.join(id).join("events.jsonl");
        let state = |path: &Path| CopilotAdapter.source_state(path, id);
        assert_eq!(state(&log), SourceState::Present);
        assert_eq!(
            state(&root.join("gone").join("events.jsonl")),
            SourceState::Missing
        );
        std::fs::remove_file(&log).unwrap();
        assert_eq!(state(&log), SourceState::Missing);
        std::fs::write(root.join("a-file"), b"").unwrap();
        assert_eq!(
            state(&root.join("a-file").join("events.jsonl")),
            SourceState::Unknown
        );
    }

    /// `reference_ids_checked` names a session folder it cannot list; a
    /// missing one holds no session.
    #[test]
    fn reference_ids_checked_names_an_unreadable_folder() {
        let tmp = tempfile::tempdir().unwrap();
        assert_eq!(
            CopilotAdapter.reference_ids_checked(tmp.path(), ""),
            Ok(Vec::new())
        );
        let root = sessions_root(tmp.path());
        std::fs::create_dir_all(root.parent().unwrap()).unwrap();
        std::fs::write(&root, b"").unwrap();
        assert!(CopilotAdapter
            .reference_ids_checked(tmp.path(), "")
            .is_err());
        assert!(CopilotAdapter.reference_ids(tmp.path(), "").is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn an_unlistable_session_folder_is_an_error() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempfile::tempdir().unwrap();
        let root = sessions_root(tmp.path());
        std::fs::create_dir_all(&root).unwrap();
        std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o000)).unwrap();
        let listable = std::fs::read_dir(&root).is_ok(); // root ignores modes
        let result = detect_under(tmp.path());
        std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o755)).unwrap();
        if !listable {
            assert!(result.is_err());
        }
    }
}
