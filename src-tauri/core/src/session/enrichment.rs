use crate::session::owners::global_provider_source_owners;
use crate::session::source::{
    AgentKind, DetectedSession, DetectionDiagnostics, ProviderFilter, SessionIdentity, SessionKind,
    SessionProvider, SessionSurface, SourceHealth,
};
use crate::session::status::StatusCertainty;
use crate::session::SessionStatus;
use chrono::{DateTime, Utc};
use serde::Serialize;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// Combined session information
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Session {
    pub id: String,
    /// Provider-scoped identity used by frontend selection and backend maps.
    pub session_key: String,
    pub pid: u32,
    pub session_name: String,
    pub custom_title: Option<String>,
    /// Codex's current UI thread name from ~/.codex/session_index.jsonl.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub codex_title: Option<String>,
    /// Cursor's current UI composer name from state.vscdb.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cursor_title: Option<String>,
    /// Claude Code's auto-generated title (`ai-title` in the session JSONL).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ai_title: Option<String>,
    pub project_path: String,
    pub git_branch: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reasoning_effort: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub turn_started_at_ms: Option<i64>,
    pub first_prompt: String,
    pub summary: Option<String>,
    pub message_count: u32,
    pub modified: String,
    pub status: SessionStatus,
    /// Health of the source observation, independent of the session status.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_health: Option<SourceHealth>,
    /// `uncertain` when c9watch cannot tell the status (roadmap M2 case
    /// (b)); `status` is then `Connecting`. Left out when certain.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status_certainty: Option<StatusCertainty>,
    /// Why the status is uncertain. Left out when certain.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status_certainty_reason: Option<String>,
    pub latest_message: String,
    /// Assistant text only, bounded during enrichment for native notification previews.
    #[serde(skip)]
    pub notification_preview: Option<String>,
    pub pending_tool_name: Option<String>,
    /// The input/arguments of the pending tool (when status is NeedsAttention)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pending_tool_input: Option<serde_json::Value>,
    /// What the session needs from the user (tool name only, never arguments).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub waiting_for: Option<crate::session::away::WaitingFor>,
    /// One-line, tag-free preview of the last assistant text.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_assistant_message: Option<String>,
    /// Claude Code transcript backing this card, for the away-activity index.
    #[serde(skip)]
    pub transcript_path: Option<PathBuf>,
    /// The agent-team link of a teammate session: its name, team and lead.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub teammate: Option<crate::session::teammates::TeammateLink>,
    /// User-set name from `claude agents` (Ctrl+T background-pinned sessions).
    /// Only populated by the CLI backend; legacy backend leaves this None.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub official_name: Option<String>,
    /// Session start time in ms since epoch (from `claude agents --json`).
    /// Only populated by the CLI backend; legacy backend leaves this None.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub started_at_ms: Option<i64>,
    pub provider: SessionProvider,
    pub surface: SessionSurface,
    /// Interactive vs. background-pinned (`claude agents --json`'s `kind`).
    /// Providers other than Claude Code always report `Interactive`.
    pub kind: SessionKind,
    /// Raw `entrypoint` from `~/.claude/sessions/<pid>.json` (e.g. "cli", "sdk-cli",
    /// "claude-vscode", "mcp", "remote_desktop"...). Only the CLI backend populates
    /// this; `None` covers the legacy backend and non-Claude-Code providers.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub entrypoint: Option<String>,
    pub agent_kind: AgentKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent_thread_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub root_session_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent_nickname: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent_role: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub internal_kind: Option<String>,
    /// Native target guarantee; absent means no verified exact native target.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub open_target: Option<crate::actions::OpenTarget>,
    pub can_open: bool,
    pub can_stop: bool,
    pub can_rename: bool,
    /// The last turn ended with an error marker in the record (Claude Code:
    /// an API error message; Pi: `stopReason: "error"`). Read by the alert
    /// rules only; not in the JSON.
    #[serde(skip)]
    pub turn_ended_with_error: bool,
    /// Time of the last user or assistant record in the transcript, in ms
    /// since the epoch (Claude Code only). The alert rules count from it
    /// and name their episodes by it: `modified` can come from a
    /// `sessions-index.json` entry that current Claude Code no longer
    /// updates, and the file time also moves for lines that are not
    /// messages (a rename's `custom-title`, `permission-mode`, ...). Not in
    /// the JSON, so `list` is unchanged.
    #[serde(skip)]
    pub last_message_ms: Option<i64>,
    /// Modification time of the transcript file, in ms since the epoch
    /// (Claude Code only): the last write of any kind. Only the `stalled`
    /// alert clock reads it. Not in the JSON.
    #[serde(skip)]
    pub transcript_modified_ms: Option<i64>,
}

/// Detect sessions and enrich them with status and conversation data.
/// Uses the configured backend (CLI or Legacy) via the factory.
pub fn detect_and_enrich_sessions() -> Result<(Vec<Session>, DetectionDiagnostics), String> {
    detect_and_enrich_sessions_for(ProviderFilter::ALL)
}

/// [`detect_and_enrich_sessions`] for only the providers in `filter`. A
/// provider left out is not detected at all (CLI `--provider`).
pub fn detect_and_enrich_sessions_for(
    filter: ProviderFilter,
) -> Result<(Vec<Session>, DetectionDiagnostics), String> {
    let (detected, diagnostics) = detect_providers(filter, &mut LiveDetectors)?;
    enrich_detected_sessions(detected, diagnostics)
}

pub(crate) type DetectResult = (Vec<DetectedSession>, DetectionDiagnostics);

/// One detection step per provider, so a test can see which ones run.
/// An `Err` is a source that could not be read (roadmap M2 case (c)).
pub(crate) trait ProviderDetectors {
    fn claude(&mut self) -> Result<DetectResult, String>;
    fn codex(&mut self) -> Result<DetectResult, String>;
    fn cursor(&mut self) -> Result<DetectResult, String>;
    fn pi(&mut self) -> Result<DetectResult, String>;
    fn opencode(&mut self) -> Result<Vec<DetectedSession>, String>;
}

/// The real detectors. Each one starts its own source, so a provider whose
/// step is not called is never read.
struct LiveDetectors;

impl ProviderDetectors for LiveDetectors {
    fn claude(&mut self) -> Result<DetectResult, String> {
        crate::session::create_session_source()
            .detect()
            .map_err(|error| error.to_string())
    }
    fn codex(&mut self) -> Result<DetectResult, String> {
        global_provider_source_owners().detect_codex_checked()
    }
    fn cursor(&mut self) -> Result<DetectResult, String> {
        global_provider_source_owners().detect_cursor_checked()
    }
    fn pi(&mut self) -> Result<DetectResult, String> {
        global_provider_source_owners().detect_pi_checked()
    }
    fn opencode(&mut self) -> Result<Vec<DetectedSession>, String> {
        super::opencode::detect_once()
    }
}

/// Run the detectors that `filter` includes, in the usual order, and merge
/// them. A left-out Claude Code counts as an empty success, so the other
/// providers keep their usual place and no Claude error is reported.
pub(crate) fn detect_providers(
    filter: ProviderFilter,
    detectors: &mut impl ProviderDetectors,
) -> Result<DetectResult, String> {
    detect_providers_in(filter, detectors, dirs::home_dir().as_deref())
}

/// [`detect_providers`] with the data roots checked under `home`.
pub(crate) fn detect_providers_in(
    filter: ProviderFilter,
    detectors: &mut impl ProviderDetectors,
    home: Option<&Path>,
) -> Result<DetectResult, String> {
    let mut failures = Vec::new();
    let claude_result = if filter.includes(SessionProvider::ClaudeCode) {
        detectors.claude()
    } else {
        Ok((Vec::new(), DetectionDiagnostics::default()))
    };
    if let Err(error) = &claude_result {
        failures.push(crate::harness::detection_failure(
            SessionProvider::ClaudeCode,
            error,
        ));
    }
    let mut answered = |provider, result: Result<DetectResult, String>| match result {
        Ok(result) => Some(result),
        Err(error) => {
            failures.push(crate::harness::detection_failure(provider, &error));
            None
        }
    };
    let codex_result = filter
        .includes(SessionProvider::Codex)
        .then(|| answered(SessionProvider::Codex, detectors.codex()))
        .flatten();
    let cursor_result = filter
        .includes(SessionProvider::Cursor)
        .then(|| answered(SessionProvider::Cursor, detectors.cursor()))
        .flatten();
    let pi_result = filter
        .includes(SessionProvider::Pi)
        .then(|| answered(SessionProvider::Pi, detectors.pi()))
        .flatten();
    let opencode_sessions = if filter.includes(SessionProvider::Opencode) {
        detectors.opencode().unwrap_or_else(|error| {
            failures.push(crate::harness::detection_failure(
                SessionProvider::Opencode,
                &error,
            ));
            Vec::new()
        })
    } else {
        Vec::new()
    };
    // Claude Code failing with nothing else listed is not an error of the
    // command: its source is named in `unreadableSources` and no session is
    // shown with a status (roadmap M2, case c). The GUI's poll keeps its own
    // error path (`DetectorState`), which drives the stale mark.
    let (sessions, mut diagnostics) = crate::session::state::merge_provider_results(
        claude_result,
        codex_result,
        cursor_result,
        pi_result,
        opencode_sessions,
    )
    .unwrap_or_default();
    diagnostics.unreadable_sources = crate::harness::unreadable_sources(filter, home, failures);
    Ok((sessions, diagnostics))
}

/// Enrichment-only: takes already-detected sessions and adds JSONL-derived fields.
/// Split out so callers can drop a lock before doing slow JSONL parsing.
pub fn enrich_detected_sessions(
    detected_sessions: Vec<DetectedSession>,
    diagnostics: DetectionDiagnostics,
) -> Result<(Vec<Session>, DetectionDiagnostics), String> {
    let ctx = EnrichContext::new(Utc::now().timestamp_millis());
    let mut sessions = Vec::new();
    for detected in detected_sessions {
        // Get session ID - if not found, skip this session
        let Some(identity) = detected.identity() else {
            continue;
        };
        let adapter = crate::session::adapters::adapter(detected.provider);
        if let Some(session) = adapter.enrich(detected, identity, &ctx) {
            sessions.push(session);
        }
    }

    let mut sessions = dedup_newest_wins(sessions);
    fill_away_fields(&mut sessions);
    Ok((sessions, diagnostics))
}

/// What every adapter's `enrich` of one pass shares: the time of the pass
/// and c9watch's own names and titles, read once and only when a provider
/// with [`Capabilities::c9watch_titles`] asks for them.
///
/// [`Capabilities::c9watch_titles`]: crate::session::adapters::Capabilities::c9watch_titles
pub struct EnrichContext {
    now_ms: i64,
    titles: std::cell::OnceCell<(crate::session::CustomNames, crate::session::CustomTitles)>,
}

impl EnrichContext {
    pub(crate) fn new(now_ms: i64) -> Self {
        Self {
            now_ms,
            titles: std::cell::OnceCell::new(),
        }
    }

    /// The time of this pass, in ms since the epoch.
    pub fn now_ms(&self) -> i64 {
        self.now_ms
    }

    fn titles(
        &self,
        provider: SessionProvider,
    ) -> Option<&(crate::session::CustomNames, crate::session::CustomTitles)> {
        // c9watch's own names and titles apply only to the providers that
        // declare them, and live in `~/.claude`: never read otherwise.
        crate::session::adapters::capabilities(provider)
            .c9watch_titles
            .then(|| {
                self.titles.get_or_init(|| {
                    (
                        crate::session::CustomNames::load(),
                        crate::session::CustomTitles::load(),
                    )
                })
            })
    }

    /// c9watch's own name for a `provider` session.
    pub fn custom_name(&self, provider: SessionProvider, session_id: &str) -> Option<String> {
        self.titles(provider)
            .and_then(|(names, _)| names.get(session_id).cloned())
    }

    /// c9watch's own title for a `provider` session.
    pub fn custom_title(&self, provider: SessionProvider, session_id: &str) -> Option<String> {
        self.titles(provider)
            .and_then(|(_, titles)| titles.get(session_id).cloned())
    }
}

/// `session`, marked uncertain first when `uncertain` holds a reason (see
/// [`mark_uncertain`]).
pub(crate) fn with_certainty(uncertain: Option<String>, mut session: Session) -> Session {
    if let Some(reason) = uncertain {
        mark_uncertain(&mut session, reason);
    }
    session
}

/// Roadmap M2 case (b): c9watch cannot tell this session's status. The
/// status becomes `Connecting` (the four values are frozen) with
/// `statusCertainty: "uncertain"`, and nothing that claims the session
/// waits for the user is kept, so no "waiting for you" notification fires.
pub fn mark_uncertain(session: &mut Session, reason: String) {
    session.status = SessionStatus::Connecting;
    session.status_certainty = Some(StatusCertainty::Uncertain);
    session.status_certainty_reason = Some(reason);
    session.pending_tool_name = None;
    session.pending_tool_input = None;
    session.waiting_for = None;
}

impl Session {
    /// Whether c9watch cannot tell this session's status (M2 case (b)).
    pub fn is_uncertain(&self) -> bool {
        self.status_certainty == Some(StatusCertainty::Uncertain)
    }
}

/// Card fields that come straight from the detected session, plus empty
/// defaults. Provider branches override the fields they compute
/// (name, prompt, counts, status, health, previews) with struct-update syntax.
pub(crate) fn base_session(detected: DetectedSession, identity: SessionIdentity) -> Session {
    Session {
        session_key: identity.key(),
        id: identity.session_id,
        pid: detected.pid,
        session_name: detected.project_name,
        custom_title: None,
        codex_title: None,
        cursor_title: None,
        ai_title: None,
        model: None,
        reasoning_effort: None,
        turn_started_at_ms: None,
        project_path: detected.cwd.to_string_lossy().to_string(),
        git_branch: None,
        first_prompt: String::new(),
        summary: None,
        message_count: 0,
        modified: String::new(),
        status: SessionStatus::Connecting,
        source_health: None,
        status_certainty: None,
        status_certainty_reason: None,
        latest_message: String::new(),
        notification_preview: None,
        pending_tool_name: None,
        pending_tool_input: None,
        waiting_for: None,
        last_assistant_message: None,
        transcript_path: None,
        teammate: detected.teammate,
        official_name: detected.official_name,
        started_at_ms: detected.started_at_ms,
        provider: detected.provider,
        surface: detected.surface,
        kind: detected.kind,
        entrypoint: detected.entrypoint,
        agent_kind: detected.agent_kind,
        parent_thread_id: detected.parent_thread_id,
        root_session_id: detected.root_session_id,
        agent_path: detected.agent_path,
        agent_nickname: detected.agent_nickname,
        agent_role: detected.agent_role,
        internal_kind: detected.internal_kind,
        open_target: crate::actions::session_open_target(
            detected.pid,
            detected.process_start_secs,
            detected.can_open,
        ),
        can_open: detected.can_open,
        can_stop: detected.can_stop,
        can_rename: detected.can_rename,
        turn_ended_with_error: false,
        last_message_ms: None,
        transcript_modified_ms: None,
    }
}

/// The agent nickname, else the project name: the name of a card that has
/// no c9watch name.
pub(crate) fn nickname_or_project(detected: &DetectedSession) -> String {
    detected
        .agent_nickname
        .clone()
        .unwrap_or_else(|| detected.project_name.clone())
}

/// The transcript's last timestamp, or the start time when it has none yet.
pub(crate) fn modified_or_started(last_timestamp: &str, started_at_ms: Option<i64>) -> String {
    if last_timestamp.is_empty() {
        started_at_ms
            .and_then(DateTime::<Utc>::from_timestamp_millis)
            .map(|timestamp| timestamp.to_rfc3339())
            .unwrap_or_default()
    } else {
        last_timestamp.to_string()
    }
}

/// Status of a transcript-backed provider: an empty working transcript is
/// still connecting.
pub(crate) fn transcript_status(working: bool, empty: bool) -> SessionStatus {
    if !working {
        SessionStatus::WaitingForInput
    } else if empty {
        SessionStatus::Connecting
    } else {
        SessionStatus::Working
    }
}

/// Newest non-blank assistant text after the last user message, truncated
/// for a notification preview. Takes `(message_type, content)` in order.
pub(crate) fn assistant_preview_since_last_user<'a>(
    messages: impl DoubleEndedIterator<Item = (&'a crate::session::MessageType, &'a str)>,
) -> Option<String> {
    messages
        .rev()
        .take_while(|(message_type, _)| **message_type != crate::session::MessageType::User)
        .find(|(message_type, content)| {
            **message_type == crate::session::MessageType::Assistant && !content.trim().is_empty()
        })
        .map(|(_, content)| truncate_string(content, 240))
}

/// Derive the card's away fields from what enrichment already computed.
fn fill_away_fields(sessions: &mut [Session]) {
    for session in sessions.iter_mut() {
        session.waiting_for = crate::session::away::waiting_for(
            &session.status,
            session.pending_tool_name.as_deref(),
        );
        session.last_assistant_message =
            crate::session::away::last_assistant_line(session.notification_preview.as_deref());
    }
}

/// Parse an RFC3339 `modified` stamp as an instant. Timezone offsets are
/// normalized, so `00:30:00+02:00` correctly compares earlier than
/// `23:00:00Z` — something a lexicographic string compare gets wrong.
fn modified_instant(modified: &str) -> Option<chrono::DateTime<chrono::Utc>> {
    chrono::DateTime::parse_from_rfc3339(modified)
        .ok()
        .map(|ts| ts.with_timezone(&chrono::Utc))
}

/// Collapse duplicate provider-scoped identities, newest observation wins.
///
/// The same session can appear in multiple project dirs (or be re-observed
/// after reconnect/reuse). Timestamps compare as instants, so differing
/// RFC3339 offsets order correctly. An unparseable timestamp always loses to
/// a parseable one; when neither parses (or the instants tie), the first
/// observation is kept for determinism. Cross-provider identities never
/// collide because the key is namespaced by provider.
fn dedup_newest_wins(sessions: Vec<Session>) -> Vec<Session> {
    let mut index: HashMap<String, usize> = HashMap::new();
    let mut out: Vec<Session> = Vec::with_capacity(sessions.len());
    for session in sessions {
        match index.get(&session.session_key) {
            Some(&i) => {
                let keep_existing = match (
                    modified_instant(&out[i].modified),
                    modified_instant(&session.modified),
                ) {
                    // Both parse: newest instant wins; exact ties keep the
                    // first observation for determinism.
                    (Some(existing), Some(incoming)) => existing >= incoming,
                    // Unparseable stamps always lose to a real timestamp.
                    (None, Some(_)) => false,
                    (Some(_), None) => true,
                    // Neither parses: keep the first observation.
                    (None, None) => true,
                };
                if !keep_existing {
                    out[i] = session;
                }
            }
            None => {
                index.insert(session.session_key.clone(), out.len());
                out.push(session);
            }
        }
    }
    out
}

/// Truncate a string to a maximum length (character-safe for UTF-8)
pub fn truncate_string(s: &str, max_chars: usize) -> String {
    let char_count = s.chars().count();
    if char_count <= max_chars {
        s.to_string()
    } else {
        let truncated: String = s.chars().take(max_chars).collect();
        format!("{}...", truncated)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_truncate_string_no_truncation() {
        assert_eq!(truncate_string("hello", 10), "hello");
    }

    #[test]
    fn test_truncate_string_exact_boundary() {
        assert_eq!(truncate_string("hello", 5), "hello");
    }

    #[test]
    fn test_truncate_string_over_boundary() {
        assert_eq!(truncate_string("hello world", 5), "hello...");
    }

    #[test]
    fn test_truncate_string_empty() {
        assert_eq!(truncate_string("", 10), "");
    }

    #[test]
    fn test_truncate_string_zero_max() {
        assert_eq!(truncate_string("hello", 0), "...");
        assert!(!truncate_string("hello", 0).contains('h'));
    }

    #[test]
    fn test_truncate_string_single_char_limit() {
        assert_eq!(truncate_string("hello", 1), "h...");
    }

    #[test]
    fn test_truncate_string_utf8_accented() {
        assert_eq!(truncate_string("héllo", 3), "hél...");
    }

    #[test]
    fn test_truncate_string_utf8_cjk() {
        assert_eq!(truncate_string("你好世界", 2), "你好...");
    }

    #[test]
    fn test_truncate_string_utf8_emoji() {
        assert_eq!(truncate_string("Hello 👋 World", 7), "Hello 👋...");
    }
}

#[cfg(test)]
mod provider_filter_tests {
    use super::*;

    /// Records which detectors ran; each returns one session of its provider.
    #[derive(Default)]
    struct Recording {
        called: Vec<SessionProvider>,
    }

    fn one(provider: SessionProvider) -> Vec<DetectedSession> {
        let mut session = DetectedSession::with_legacy_defaults(
            1,
            PathBuf::from("/tmp"),
            PathBuf::from("/tmp/proj"),
            Some(format!("{}-id", provider.as_key())),
            "proj".to_string(),
        );
        session.provider = provider;
        vec![session]
    }

    impl Recording {
        fn run(&mut self, provider: SessionProvider) -> DetectResult {
            self.called.push(provider);
            (one(provider), DetectionDiagnostics::default())
        }
    }

    impl ProviderDetectors for Recording {
        fn claude(&mut self) -> Result<DetectResult, String> {
            Ok(self.run(SessionProvider::ClaudeCode))
        }
        fn codex(&mut self) -> Result<DetectResult, String> {
            Ok(self.run(SessionProvider::Codex))
        }
        fn cursor(&mut self) -> Result<DetectResult, String> {
            Ok(self.run(SessionProvider::Cursor))
        }
        fn pi(&mut self) -> Result<DetectResult, String> {
            Ok(self.run(SessionProvider::Pi))
        }
        fn opencode(&mut self) -> Result<Vec<DetectedSession>, String> {
            Ok(self.run(SessionProvider::Opencode).0)
        }
    }

    fn providers(sessions: &[DetectedSession]) -> Vec<SessionProvider> {
        sessions.iter().map(|s| s.provider).collect()
    }

    #[test]
    fn every_detector_runs_without_a_filter() {
        let mut detectors = Recording::default();
        let (sessions, _) = detect_providers(ProviderFilter::ALL, &mut detectors).unwrap();
        assert_eq!(detectors.called, SessionProvider::ALL);
        assert_eq!(providers(&sessions), SessionProvider::ALL);
    }

    #[test]
    fn a_left_out_provider_is_never_detected() {
        let mut detectors = Recording::default();
        let filter = ProviderFilter::only([SessionProvider::Codex]);
        let (sessions, _) = detect_providers(filter, &mut detectors).unwrap();
        assert_eq!(detectors.called, [SessionProvider::Codex]);
        assert_eq!(providers(&sessions), [SessionProvider::Codex]);
    }

    #[test]
    fn several_providers_keep_the_usual_order() {
        let mut detectors = Recording::default();
        let filter = ProviderFilter::only([SessionProvider::Opencode, SessionProvider::ClaudeCode]);
        let (sessions, _) = detect_providers(filter, &mut detectors).unwrap();
        let expected = [SessionProvider::ClaudeCode, SessionProvider::Opencode];
        assert_eq!(detectors.called, expected);
        assert_eq!(providers(&sessions), expected);
    }

    /// Without Claude Code, no sessions is an empty result, not the error
    /// a failed Claude detection gives.
    #[test]
    fn no_sessions_without_claude_is_not_an_error() {
        struct Empty;
        impl ProviderDetectors for Empty {
            fn claude(&mut self) -> Result<DetectResult, String> {
                panic!("claude detector called")
            }
            fn codex(&mut self) -> Result<DetectResult, String> {
                Ok((Vec::new(), DetectionDiagnostics::default()))
            }
            fn cursor(&mut self) -> Result<DetectResult, String> {
                panic!("cursor detector called")
            }
            fn pi(&mut self) -> Result<DetectResult, String> {
                panic!("pi detector called")
            }
            fn opencode(&mut self) -> Result<Vec<DetectedSession>, String> {
                panic!("opencode detector called")
            }
        }
        let filter = ProviderFilter::only([SessionProvider::Codex]);
        let (sessions, _) = detect_providers(filter, &mut Empty).unwrap();
        assert!(sessions.is_empty());
    }

    /// Roadmap M2 case (c): a provider whose detection fails is named in
    /// `unreadableSources`; the others still list their sessions.
    #[test]
    fn a_failed_provider_is_an_unreadable_source() {
        struct Failing(Recording);
        impl ProviderDetectors for Failing {
            fn claude(&mut self) -> Result<DetectResult, String> {
                self.0.claude()
            }
            fn codex(&mut self) -> Result<DetectResult, String> {
                Err("Failed to read directory: permission denied".into())
            }
            fn cursor(&mut self) -> Result<DetectResult, String> {
                self.0.cursor()
            }
            fn pi(&mut self) -> Result<DetectResult, String> {
                self.0.pi()
            }
            fn opencode(&mut self) -> Result<Vec<DetectedSession>, String> {
                Err(crate::session::opencode::MALFORMED_RESPONSE.into())
            }
        }
        let (sessions, diagnostics) =
            detect_providers(ProviderFilter::ALL, &mut Failing(Recording::default())).unwrap();
        assert_eq!(
            providers(&sessions),
            [
                SessionProvider::ClaudeCode,
                SessionProvider::Cursor,
                SessionProvider::Pi
            ]
        );
        let unreadable: Vec<_> = diagnostics
            .unreadable_sources
            .iter()
            .map(|u| u.provider)
            .collect();
        assert_eq!(
            unreadable,
            [SessionProvider::Codex, SessionProvider::Opencode]
        );
        assert_eq!(
            diagnostics.unreadable_sources[0].reason,
            "Codex could not be read."
        );
        assert!(diagnostics.unreadable_sources[1]
            .reason
            .contains("OpenCode 2"));
        let json = serde_json::to_value(&diagnostics).unwrap();
        assert_eq!(json["unreadableSources"][0]["provider"], "codex");
    }
}
