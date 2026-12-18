//! Session fixtures for tests (moved from `session::enrichment` in M7).

use crate::session::enrichment::Session;
use crate::session::source::{
    AgentKind, SessionIdentity, SessionKind, SessionProvider, SessionSurface,
};
use crate::session::SessionStatus;

#[cfg(any(test, feature = "test-support"))]
impl Session {
    /// A Claude Code session `id` with `status`, for tests that need an
    /// enriched session without reading any provider files.
    pub fn fixture(id: &str, status: SessionStatus) -> Session {
        Session {
            id: id.to_string(),
            session_key: SessionIdentity::new(SessionProvider::ClaudeCode, id).key(),
            pid: 4242,
            session_name: format!("name-{}", id),
            custom_title: None,
            codex_title: None,
            cursor_title: None,
            ai_title: None,
            model: None,
            reasoning_effort: None,
            turn_started_at_ms: None,
            project_path: "/tmp/project".to_string(),
            repo_root: None,
            worktree: None,
            git_branch: None,
            first_prompt: "investigate".to_string(),
            summary: None,
            message_count: 3,
            modified: "2026-07-13T00:00:00Z".to_string(),
            status,
            source_health: None,
            status_certainty: None,
            status_certainty_reason: None,
            notification_preview: None,
            latest_message: String::new(),
            pending_tool_name: None,
            pending_tool_input: None,
            waiting_for: None,
            last_assistant_message: None,
            transcript_path: None,
            official_name: None,
            started_at_ms: Some(1_752_364_800_000),
            provider: SessionProvider::ClaudeCode,
            surface: SessionSurface::Cli,
            kind: SessionKind::Interactive,
            entrypoint: None,
            agent_kind: AgentKind::Root,
            parent_thread_id: None,
            root_session_id: None,
            agent_path: None,
            agent_nickname: None,
            agent_role: None,
            internal_kind: None,
            open_target: None,
            can_open: false,
            can_stop: false,
            can_rename: false,
            teammate: None,
            launched_by: None,
            message_peers: Vec::new(),
            ended_launches: Vec::new(),
            reported_source: None,
            turn_ended_with_error: false,
            last_message_ms: None,
            transcript_modified_ms: None,
        }
    }

    /// Populated Codex subagent used by the CLI and notification contract tests.
    pub fn codex_subagent_fixture() -> Self {
        let id = "child-thread";
        Self {
            session_key: SessionIdentity::new(SessionProvider::Codex, id).key(),
            pid: 0,
            session_name: "child".into(),
            codex_title: Some("Codex thread title".into()),
            provider: SessionProvider::Codex,
            surface: SessionSurface::App,
            agent_kind: AgentKind::Subagent,
            parent_thread_id: Some("parent-thread".into()),
            root_session_id: Some("root-thread".into()),
            agent_path: Some("/root/investigator".into()),
            agent_nickname: Some("Scout".into()),
            agent_role: Some("investigator".into()),
            internal_kind: Some("spawned".into()),
            ..Self::fixture(id, SessionStatus::Working)
        }
    }
}
