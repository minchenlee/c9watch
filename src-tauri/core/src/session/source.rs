use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use thiserror::Error;

use super::codex::CodexRolloutSummary;
use super::cursor::CursorTranscriptSummary;
use super::pi::PiTranscriptSummary;

#[derive(Error, Debug)]
pub enum SessionDetectorError {
    #[error("Failed to read directory: {0}")]
    DirectoryRead(#[from] std::io::Error),
    #[error("Failed to get home directory")]
    HomeDirectoryNotFound,
    #[error("Failed to refresh process information")]
    ProcessRefreshError,
    #[error("CLI subprocess failed: {0}")]
    CliFailed(String),
    #[error("CLI subprocess timed out after {0}ms")]
    Timeout(u128),
    #[error("Failed to parse CLI output: {0}")]
    Parse(String),
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum SessionKind {
    Interactive,
    Background,
    Unknown,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum CliActivity {
    Busy,
    Idle,
    /// Claude Code is blocked on the user: a permission prompt, dialog,
    /// elicitation or other input request.
    Waiting,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Default, PartialEq, Eq, Hash)]
#[serde(rename_all = "camelCase")]
pub enum SessionProvider {
    #[default]
    ClaudeCode,
    Codex,
    Cursor,
    Pi,
    Opencode,
    /// GitHub Copilot CLI (roadmap M9, preview).
    Copilot,
    /// xAI's Grok Build CLI, 1.x and 2.x (preview, synthetic records only).
    GrokBuild,
    /// oh-my-pi (`omp`), a fork of Pi that keeps Pi's session format
    /// (preview).
    Omp,
    /// Google's Antigravity CLI (`agy`, preview).
    Antigravity,
    /// A session of a source without a harness entry, known only from
    /// `c9watch report` (`adapters::reported`). Not in
    /// [`SessionProvider::ALL`], so it has no `--provider` value; listed only
    /// without `--provider` ([`ProviderFilter::ALL`]).
    Reported,
    /// A provider c9watch does not ship, for the tests of the adapter
    /// contract only (`session/adapters/fake_provider_tests.rs`). Not in
    /// [`SessionProvider::ALL`], the live registries or any build but the
    /// tests'.
    #[cfg(test)]
    Fake,
}

impl SessionProvider {
    /// Every provider, in declaration order.
    pub(crate) const ALL: [SessionProvider; 9] = [
        Self::ClaudeCode,
        Self::Codex,
        Self::Cursor,
        Self::Pi,
        Self::Opencode,
        Self::Copilot,
        Self::GrokBuild,
        Self::Omp,
        Self::Antigravity,
    ];

    /// Wire key, identical to the serde encoding (`claudeCode`, `codex`, ...).
    pub(crate) fn as_key(self) -> &'static str {
        match self {
            Self::ClaudeCode => "claudeCode",
            Self::Codex => "codex",
            Self::Cursor => "cursor",
            Self::Pi => "pi",
            Self::Opencode => "opencode",
            Self::Copilot => "copilot",
            Self::GrokBuild => "grokBuild",
            Self::Omp => "omp",
            Self::Antigravity => "antigravity",
            Self::Reported => "reported",
            #[cfg(test)]
            Self::Fake => "fake",
        }
    }

    /// The test-only providers [`SessionProvider::from_key`] also knows.
    #[cfg(test)]
    const TEST_ONLY: [SessionProvider; 1] = [Self::Fake];
    #[cfg(not(test))]
    const TEST_ONLY: [SessionProvider; 0] = [];

    /// Inverse of [`SessionProvider::as_key`]. Unknown keys return `None`.
    pub(crate) fn from_key(key: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .chain(Self::TEST_ONLY)
            .find(|provider| provider.as_key() == key)
    }

    /// Human-readable product name for user-facing text.
    pub fn label(self) -> &'static str {
        match self {
            Self::ClaudeCode => "Claude Code",
            Self::Codex => "Codex",
            Self::Cursor => "Cursor",
            Self::Pi => "Pi",
            Self::Opencode => "OpenCode",
            Self::Copilot => "Copilot",
            Self::GrokBuild => "Grok Build CLI",
            Self::Omp => "oh-my-pi",
            Self::Antigravity => "Antigravity",
            Self::Reported => "Reported",
            #[cfg(test)]
            Self::Fake => "Fake",
        }
    }

    /// [`SessionProvider::from_key`] for user input: an unknown key is an
    /// error that names every valid key.
    pub fn parse_key(key: &str) -> Result<Self, String> {
        Self::from_key(key.trim()).ok_or_else(|| {
            let valid: Vec<&str> = Self::ALL.iter().map(|p| p.as_key()).collect();
            format!("unknown provider '{key}' (valid: {})", valid.join(", "))
        })
    }
}

/// The providers one detection pass reads (CLI `--provider`). A provider
/// left out is never detected: its processes, registries, transcripts and
/// title stores are not opened.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProviderFilter {
    mask: u16,
}

impl ProviderFilter {
    /// Every provider: the behaviour without `--provider`. The only filter
    /// that includes [`SessionProvider::Reported`], which has no
    /// `--provider` value.
    pub const ALL: Self = Self {
        mask: 0b11_1111_1111,
    };

    /// Only `providers`. An empty list means every provider.
    pub fn only(providers: impl IntoIterator<Item = SessionProvider>) -> Self {
        let mask = providers
            .into_iter()
            .fold(0, |mask, provider| mask | Self::bit(provider));
        if mask == 0 {
            Self::ALL
        } else {
            Self { mask }
        }
    }

    pub fn includes(self, provider: SessionProvider) -> bool {
        self.mask & Self::bit(provider) != 0
    }

    fn bit(provider: SessionProvider) -> u16 {
        1 << provider as u16
    }
}

impl Default for ProviderFilter {
    fn default() -> Self {
        Self::ALL
    }
}

/// Health of the source observation used to produce a session card.
///
/// This is deliberately separate from `SessionStatus`: a session can be
/// waiting for input while its source is fresh, partial, or unavailable.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum SourceHealth {
    Fresh,
    Stale,
    Partial,
    Unavailable,
    Unknown,
}

/// Classify a successfully read source by the age of its last event.
///
/// `stale_after_secs` should be the provider's own retention/freshness
/// window for the current lifecycle: an observation older than the window in
/// which the detector still surfaces the session may no longer reflect
/// reality, so it is `Stale` rather than `Fresh`.
pub fn health_from_last_timestamp(last_timestamp: &str, stale_after_secs: u64) -> SourceHealth {
    if last_timestamp.is_empty() {
        return SourceHealth::Partial;
    }
    let Ok(timestamp) = chrono::DateTime::parse_from_rfc3339(last_timestamp) else {
        return SourceHealth::Partial;
    };
    let age_secs = chrono::Utc::now()
        .signed_duration_since(timestamp.with_timezone(&chrono::Utc))
        .num_seconds()
        .max(0) as u64;
    if age_secs > stale_after_secs {
        SourceHealth::Stale
    } else {
        SourceHealth::Fresh
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Default, PartialEq, Eq, Hash)]
#[serde(rename_all = "camelCase")]
pub enum SessionSurface {
    #[default]
    ClaudeCode,
    App,
    Cli,
    Exec,
    Integration,
    Cursor,
    Unknown,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum AgentKind {
    #[default]
    Root,
    Subagent,
    Internal,
}

impl SessionSurface {
    /// Wire name, identical to the serde encoding.
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::ClaudeCode => "claudeCode",
            Self::App => "app",
            Self::Cli => "cli",
            Self::Exec => "exec",
            Self::Integration => "integration",
            Self::Cursor => "cursor",
            Self::Unknown => "unknown",
        }
    }
}

impl AgentKind {
    /// Wire name, identical to the serde encoding.
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Root => "root",
            Self::Subagent => "subagent",
            Self::Internal => "internal",
        }
    }
}

/// Stable identity for a detected session.
///
/// A provider owns the namespace of its session IDs. Keeping the provider in
/// the key prevents a Claude, Codex, and Cursor session with the same opaque
/// ID from sharing deduplication, status, or overlay state.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionIdentity {
    pub provider: SessionProvider,
    pub session_id: String,
}

impl SessionIdentity {
    pub fn new(provider: SessionProvider, session_id: impl Into<String>) -> Self {
        Self {
            provider,
            session_id: session_id.into(),
        }
    }

    /// Opaque UI/storage key. The provider prefix is explicit so callers do
    /// not have to infer a namespace from a raw session ID.
    pub fn key(&self) -> String {
        format!("{}:{}", self.provider.as_key(), self.session_id)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct DetectionDiagnostics {
    pub claude_processes_found: u32,
    pub processes_with_cwd: u32,
    pub fda_likely_needed: bool,
    /// Live Claude Code sessions that Claude Code itself keeps out of its
    /// registry, so c9watch can count them but not show them.
    #[serde(default)]
    pub hidden_claude_sessions: Vec<super::hidden_sessions::HiddenClaudeSession>,
    /// Detection has failed for several polls in a row, so the session list
    /// the UI shows is the last good one and may be out of date. The poll
    /// loop sets this; a detection pass never does. Left out of the JSON
    /// while false, so `c9watch list` output does not change.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub sessions_stale: bool,
    /// Providers whose detection has failed for several polls in a row while
    /// others still answer. Their sessions in the list are the last good
    /// ones and may be out of date. Set by the poll loop; left out of the
    /// JSON while empty.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stale_providers: Vec<SessionProvider>,
    /// Sources that exist but could not be read in this pass, with why
    /// (roadmap M2 case (c)). Left out of the JSON while empty.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unreadable_sources: Vec<crate::harness::UnreadableSource>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DetectedSession {
    pub pid: u32,
    pub cwd: PathBuf,
    pub project_path: PathBuf,
    pub session_id: Option<String>,
    pub project_name: String,
    pub kind: SessionKind,
    /// Raw `entrypoint` from `~/.claude/sessions/<pid>.json` (e.g. "cli", "sdk-cli",
    /// "claude-vscode", "mcp", "remote_desktop", ...). Only populated by the CLI
    /// backend; other providers/backends leave this `None`.
    #[serde(default)]
    pub entrypoint: Option<String>,
    pub started_at_ms: Option<i64>,
    pub official_name: Option<String>,
    pub cli_activity: Option<CliActivity>,
    /// Whether this Claude Code version reports every user-blocking prompt as
    /// `CliActivity::Waiting`, so `Busy`/`Idle` also mean no prompt is open.
    #[serde(default)]
    pub cli_reports_prompts: bool,
    #[serde(default)]
    pub provider: SessionProvider,
    #[serde(default)]
    pub surface: SessionSurface,
    #[serde(default)]
    pub agent_kind: AgentKind,
    #[serde(default)]
    pub parent_thread_id: Option<String>,
    #[serde(default)]
    pub root_session_id: Option<String>,
    #[serde(default)]
    pub agent_path: Option<String>,
    #[serde(default)]
    pub agent_nickname: Option<String>,
    #[serde(default)]
    pub agent_role: Option<String>,
    #[serde(default)]
    pub internal_kind: Option<String>,
    #[serde(default = "default_true")]
    pub can_open: bool,
    #[serde(default = "default_true")]
    pub can_stop: bool,
    #[serde(default = "default_true")]
    pub can_rename: bool,
    #[serde(skip)]
    pub codex_summary: Option<CodexRolloutSummary>,
    #[serde(skip)]
    pub cursor_summary: Option<CursorTranscriptSummary>,
    #[serde(skip)]
    pub pi_summary: Option<PiTranscriptSummary>,
    #[serde(skip)]
    pub opencode_summary: Option<super::opencode::OpenCodeSummary>,
    /// What the provider's detection keeps for its own adapter's card, of
    /// a type only that adapter knows (`ProviderPayload::get`). A new
    /// provider puts its detection summary here instead of adding a
    /// `<provider>_summary` field. Never in the JSON.
    #[serde(skip)]
    pub payload: Option<ProviderPayload>,
    /// Start time (seconds since the epoch) of `pid` when it was detected.
    /// Stop re-reads it before signalling, so a pid the OS has since handed
    /// to another process is never killed. `None` when the backend has no
    /// process behind the session.
    #[serde(skip)]
    pub process_start_secs: Option<u64>,
    /// The agent-team link of a teammate session. Only the CLI backend
    /// finds teammates.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub teammate: Option<super::teammates::TeammateLink>,
    /// The transcript file selection matched, for a teammate. Enrichment
    /// reads the transcript only while its path still names this file.
    #[serde(skip)]
    pub transcript_file: Option<super::teammates::TranscriptFile>,
}

fn default_true() -> bool {
    true
}

/// A provider's own detection data on a [`DetectedSession`], opaque to the
/// rest of the code. The adapter that put it there reads it back with
/// [`ProviderPayload::get`], naming its own type.
#[derive(Clone)]
pub struct ProviderPayload(std::sync::Arc<dyn std::any::Any + Send + Sync>);

impl ProviderPayload {
    pub fn new<T: std::any::Any + Send + Sync>(value: T) -> Self {
        Self(std::sync::Arc::new(value))
    }

    /// The payload as a `T`, if it is one.
    pub fn get<T: std::any::Any>(&self) -> Option<&T> {
        self.0.downcast_ref::<T>()
    }
}

impl std::fmt::Debug for ProviderPayload {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ProviderPayload(..)")
    }
}

impl DetectedSession {
    pub fn identity(&self) -> Option<SessionIdentity> {
        self.session_id
            .as_ref()
            .map(|id| SessionIdentity::new(self.provider, id.clone()))
    }

    pub fn identity_key(&self) -> Option<String> {
        self.identity().map(|identity| identity.key())
    }

    /// Legacy backend doesn't fill the new (Phase 2) fields. Helper enforces the defaults.
    pub fn with_legacy_defaults(
        pid: u32,
        cwd: PathBuf,
        project_path: PathBuf,
        session_id: Option<String>,
        project_name: String,
    ) -> Self {
        Self {
            pid,
            cwd,
            project_path,
            session_id,
            project_name,
            kind: SessionKind::Interactive,
            entrypoint: None,
            started_at_ms: None,
            official_name: None,
            cli_activity: None,
            cli_reports_prompts: false,
            provider: SessionProvider::ClaudeCode,
            surface: SessionSurface::ClaudeCode,
            agent_kind: AgentKind::Root,
            parent_thread_id: None,
            root_session_id: None,
            agent_path: None,
            agent_nickname: None,
            agent_role: None,
            internal_kind: None,
            can_open: true,
            can_stop: true,
            can_rename: true,
            codex_summary: None,
            cursor_summary: None,
            pi_summary: None,
            opencode_summary: None,
            payload: None,
            process_start_secs: None,
            teammate: None,
            transcript_file: None,
        }
    }

    /// Session found from files or an HTTP snapshot rather than a process c9watch
    /// controls: pid 0, `project_path` equal to `cwd`, and no open, stop or
    /// rename. Callers set provider-specific fields with struct-update syntax.
    pub fn read_only(
        provider: SessionProvider,
        surface: SessionSurface,
        cwd: PathBuf,
        session_id: String,
        project_name: String,
    ) -> Self {
        Self {
            provider,
            surface,
            can_open: false,
            can_stop: false,
            can_rename: false,
            ..Self::with_legacy_defaults(0, cwd.clone(), cwd, Some(session_id), project_name)
        }
    }
}

pub trait SessionSource: Send {
    fn detect(
        &mut self,
    ) -> Result<(Vec<DetectedSession>, DetectionDiagnostics), SessionDetectorError>;
    fn backend_name(&self) -> &'static str;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn provider_filter_all_and_empty_include_every_provider() {
        for filter in [
            ProviderFilter::ALL,
            ProviderFilter::default(),
            ProviderFilter::only([]),
        ] {
            for provider in SessionProvider::ALL {
                assert!(filter.includes(provider), "{filter:?} {provider:?}");
            }
        }
    }

    #[test]
    fn provider_filter_only_includes_the_listed_providers() {
        let filter = ProviderFilter::only([SessionProvider::Codex, SessionProvider::Pi]);
        for provider in SessionProvider::ALL {
            let expected = matches!(provider, SessionProvider::Codex | SessionProvider::Pi);
            assert_eq!(filter.includes(provider), expected, "{provider:?}");
        }
        let repeated = ProviderFilter::only([SessionProvider::Cursor, SessionProvider::Cursor]);
        assert_eq!(repeated, ProviderFilter::only([SessionProvider::Cursor]));
    }

    #[test]
    fn parse_key_takes_the_json_provider_keys() {
        for provider in SessionProvider::ALL {
            let key = serde_json::to_value(provider).unwrap();
            assert_eq!(
                SessionProvider::parse_key(key.as_str().unwrap()),
                Ok(provider)
            );
        }
        assert_eq!(
            SessionProvider::parse_key(" codex "),
            Ok(SessionProvider::Codex)
        );
        let err = SessionProvider::parse_key("claude").unwrap_err();
        assert!(err.contains("'claude'"), "{err}");
        assert!(
            err.contains("claudeCode, codex, cursor, pi, opencode"),
            "{err}"
        );
    }

    #[test]
    fn surface_and_agent_kind_as_str_match_serde() {
        for surface in [
            SessionSurface::ClaudeCode,
            SessionSurface::App,
            SessionSurface::Cli,
            SessionSurface::Exec,
            SessionSurface::Integration,
            SessionSurface::Cursor,
            SessionSurface::Unknown,
        ] {
            assert_eq!(
                serde_json::to_value(surface).unwrap(),
                serde_json::Value::from(surface.as_str())
            );
        }
        for kind in [AgentKind::Root, AgentKind::Subagent, AgentKind::Internal] {
            assert_eq!(
                serde_json::to_value(kind).unwrap(),
                serde_json::Value::from(kind.as_str())
            );
        }
    }

    #[test]
    fn provider_keys_match_serde_and_round_trip() {
        for provider in SessionProvider::ALL {
            assert_eq!(
                serde_json::to_value(provider).unwrap(),
                serde_json::Value::from(provider.as_key())
            );
            assert_eq!(SessionProvider::from_key(provider.as_key()), Some(provider));
        }
        assert_eq!(SessionProvider::from_key("bogus"), None);
        assert_eq!(SessionProvider::from_key(""), None);
        assert_eq!(SessionProvider::from_key("ClaudeCode"), None);
    }

    /// `ALL` is written by hand. serde's derived error lists every variant
    /// in declaration order, so a variant missing from `ALL` fails here.
    /// `Reported` (sessions known only from `c9watch report`) is left out on
    /// purpose: it has no `--provider` value. The test-only variant (`Fake`)
    /// comes last and is not in `ALL`.
    #[test]
    fn provider_all_lists_every_serde_variant() {
        let err = serde_json::from_str::<SessionProvider>("\"__not_a_provider__\"")
            .unwrap_err()
            .to_string();
        let expected = SessionProvider::ALL
            .iter()
            .chain(&[SessionProvider::Reported])
            .chain(&SessionProvider::TEST_ONLY)
            .map(|p| format!("`{}`", p.as_key()))
            .collect::<Vec<_>>()
            .join(", ");
        assert!(
            err.contains(&format!("expected one of {expected} ")),
            "SessionProvider::ALL is out of sync with the enum: {err}"
        );
    }

    /// Reported sessions are listed without `--provider` only: no
    /// `--provider` value names them, and a filter of named providers
    /// leaves them out.
    #[test]
    fn only_the_unfiltered_pass_includes_reported_sessions() {
        assert!(ProviderFilter::ALL.includes(SessionProvider::Reported));
        assert!(ProviderFilter::only([]).includes(SessionProvider::Reported));
        for provider in SessionProvider::ALL {
            assert!(!ProviderFilter::only([provider]).includes(SessionProvider::Reported));
        }
        assert!(SessionProvider::parse_key("reported").is_err());
    }

    #[test]
    fn provider_labels_are_product_names() {
        let labels: Vec<_> = SessionProvider::ALL.iter().map(|p| p.label()).collect();
        assert_eq!(
            labels,
            [
                "Claude Code",
                "Codex",
                "Cursor",
                "Pi",
                "OpenCode",
                "Copilot",
                "Grok Build CLI",
                "oh-my-pi",
                "Antigravity"
            ]
        );
    }

    #[test]
    fn identity_key_uses_provider_key_prefix() {
        assert_eq!(
            SessionIdentity::new(SessionProvider::ClaudeCode, "abc").key(),
            "claudeCode:abc"
        );
        assert_eq!(
            SessionIdentity::new(SessionProvider::Opencode, "ses_1").key(),
            "opencode:ses_1"
        );
    }

    #[test]
    fn session_kind_serializes_as_lowercase() {
        assert_eq!(
            serde_json::to_string(&SessionKind::Interactive).unwrap(),
            "\"interactive\""
        );
        assert_eq!(
            serde_json::to_string(&SessionKind::Background).unwrap(),
            "\"background\""
        );
        assert_eq!(
            serde_json::to_string(&SessionKind::Unknown).unwrap(),
            "\"unknown\""
        );
    }

    #[test]
    fn cli_activity_serializes_as_lowercase() {
        assert_eq!(
            serde_json::to_string(&CliActivity::Busy).unwrap(),
            "\"busy\""
        );
        assert_eq!(
            serde_json::to_string(&CliActivity::Idle).unwrap(),
            "\"idle\""
        );
    }

    #[test]
    fn health_from_last_timestamp_classifies_age() {
        assert_eq!(
            super::health_from_last_timestamp("", 60),
            super::SourceHealth::Partial
        );
        assert_eq!(
            super::health_from_last_timestamp("not-a-timestamp", 60),
            super::SourceHealth::Partial
        );
        let now = chrono::Utc::now().to_rfc3339();
        assert_eq!(
            super::health_from_last_timestamp(&now, 3600),
            super::SourceHealth::Fresh
        );
        // Comfortable margins on both sides of the threshold so the wall clock
        // cannot flip the assertion mid-test.
        let old = (chrono::Utc::now() - chrono::Duration::hours(3)).to_rfc3339();
        assert_eq!(
            super::health_from_last_timestamp(&old, 3600),
            super::SourceHealth::Stale
        );
        assert_eq!(
            super::health_from_last_timestamp(&old, 4 * 3600),
            super::SourceHealth::Fresh
        );
    }

    #[test]
    fn source_health_serializes_as_camel_case() {
        assert_eq!(
            serde_json::to_string(&SourceHealth::Fresh).unwrap(),
            "\"fresh\""
        );
        assert_eq!(
            serde_json::to_string(&SourceHealth::Unavailable).unwrap(),
            "\"unavailable\""
        );
    }

    #[test]
    fn detected_session_defaults_for_legacy_backend_have_kind_interactive() {
        let d = DetectedSession::with_legacy_defaults(
            42,
            PathBuf::from("/tmp"),
            PathBuf::from("/tmp/proj"),
            Some("uuid".to_string()),
            "tmp".to_string(),
        );
        assert!(matches!(d.kind, SessionKind::Interactive));
        assert_eq!(d.started_at_ms, None);
        assert!(d.official_name.is_none());
        assert!(d.cli_activity.is_none());
        assert_eq!(d.provider, SessionProvider::ClaudeCode);
        assert_eq!(d.surface, SessionSurface::ClaudeCode);
        assert_eq!(d.agent_kind, AgentKind::Root);
        assert!(d.can_open && d.can_stop && d.can_rename);
        assert_eq!(d.process_start_secs, None);
    }

    #[test]
    fn process_start_secs_is_not_serialized() {
        let mut d = DetectedSession::with_legacy_defaults(
            42,
            PathBuf::from("/tmp"),
            PathBuf::from("/tmp/proj"),
            Some("uuid".to_string()),
            "tmp".to_string(),
        );
        let before = serde_json::to_value(&d).unwrap();
        d.process_start_secs = Some(1_791_984_957);
        assert_eq!(serde_json::to_value(&d).unwrap(), before);
    }

    #[test]
    fn read_only_session_has_pid_zero_cwd_as_project_and_no_actions() {
        let d = DetectedSession::read_only(
            SessionProvider::Pi,
            SessionSurface::Cli,
            PathBuf::from("/tmp/proj"),
            "uuid".to_string(),
            "proj".to_string(),
        );
        let mut expected = DetectedSession::with_legacy_defaults(
            0,
            PathBuf::from("/tmp/proj"),
            PathBuf::from("/tmp/proj"),
            Some("uuid".to_string()),
            "proj".to_string(),
        );
        expected.provider = SessionProvider::Pi;
        expected.surface = SessionSurface::Cli;
        expected.can_open = false;
        expected.can_stop = false;
        expected.can_rename = false;
        assert_eq!(
            serde_json::to_value(&d).unwrap(),
            serde_json::to_value(&expected).unwrap()
        );
        assert!(d.codex_summary.is_none() && d.cursor_summary.is_none());
        assert!(d.pi_summary.is_none() && d.opencode_summary.is_none());
        assert!(d.payload.is_none());
        assert_eq!(d.process_start_secs, None);
    }

    #[test]
    fn provider_surface_and_agent_kind_use_frontend_contract_values() {
        assert_eq!(
            serde_json::to_string(&SessionProvider::ClaudeCode).unwrap(),
            "\"claudeCode\""
        );
        assert_eq!(
            serde_json::to_string(&SessionProvider::Codex).unwrap(),
            "\"codex\""
        );
        assert_eq!(
            serde_json::to_string(&SessionProvider::Cursor).unwrap(),
            "\"cursor\""
        );
        assert_eq!(
            serde_json::to_string(&SessionProvider::Pi).unwrap(),
            "\"pi\""
        );
        assert_eq!(
            serde_json::to_string(&SessionSurface::Cursor).unwrap(),
            "\"cursor\""
        );
        assert_eq!(
            serde_json::to_string(&SessionSurface::Integration).unwrap(),
            "\"integration\""
        );
        assert_eq!(
            serde_json::to_string(&AgentKind::Subagent).unwrap(),
            "\"subagent\""
        );
    }

    #[test]
    fn session_identity_namespaces_provider_ids() {
        let id = "same-session-id";
        let claude = SessionIdentity::new(SessionProvider::ClaudeCode, id);
        let codex = SessionIdentity::new(SessionProvider::Codex, id);
        let cursor = SessionIdentity::new(SessionProvider::Cursor, id);
        let pi = SessionIdentity::new(SessionProvider::Pi, id);

        assert_ne!(claude, codex);
        assert_ne!(codex, cursor);
        assert_ne!(cursor, pi);
        assert_eq!(claude.key(), "claudeCode:same-session-id");
        assert_eq!(codex.key(), "codex:same-session-id");
        assert_eq!(cursor.key(), "cursor:same-session-id");
        assert_eq!(pi.key(), "pi:same-session-id");
    }
}
