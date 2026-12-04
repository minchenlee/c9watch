//! Codex: rollout files under `~/.codex/sessions`. Read only: no open,
//! stop or rename.

use super::claude_code::enrich::enrich_claude_transcript;
use super::{Capabilities, DataSource, Detection, ProviderAdapter};
use crate::session::activity::RawActivity;
use crate::session::codex::CodexLifecycle;
use crate::session::conversation::{Conversation, ConversationMessage};
use crate::session::cost::SessionCostRecord;
use crate::session::enrichment::{
    assistant_preview_since_last_user, base_session, modified_or_started, nickname_or_project,
    truncate_string, EnrichContext, Session,
};
use crate::session::history::{DeepSearchHit, HistoryEntry, SearchQuery};
use crate::session::local_index::import::IndexPass;
use crate::session::owners::ProviderSourceOwners;
use crate::session::source::SessionProvider;
use crate::session::source::{health_from_last_timestamp, DetectedSession, SessionIdentity};
use crate::session::SessionStatus;
use std::path::Path;

pub(crate) mod activity;

pub(crate) struct CodexAdapter;

impl ProviderAdapter for CodexAdapter {
    fn provider(&self) -> SessionProvider {
        SessionProvider::Codex
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            data_sources: &[DataSource::Files],
            detection: true,
            conversation: true,
            activity: true,
            cost: true,
            history: true,
            subagents: true,
            // `request_user_input` is exact; an escalated command is a
            // 35 s heuristic (docs/accuracy-matrix.md).
            waiting_signal: true,
            record_times: true,
            ..Capabilities::NONE
        }
    }

    fn detect_checked(&self, owners: &ProviderSourceOwners) -> Result<Detection, String> {
        owners.detect_codex_checked().map(Detection::from)
    }

    fn detect_polled(&self, owners: &ProviderSourceOwners) -> Option<Detection> {
        owners.detect_codex().map(Detection::from)
    }

    /// Codex's lifecycle reads task_started / task_complete / turn_aborted
    /// only; other records never change it, so an unknown one is (a), not
    /// (b), and no record clears an uncertainty a bad line would set.
    fn unreadable_record_is_uncertain(&self) -> bool {
        false
    }

    fn history(&self, home: &Path) -> Result<Vec<HistoryEntry>, String> {
        Ok(crate::session::history::codex_history_entries(home))
    }

    fn search(&self, home: &Path, query: &SearchQuery<'_>) -> Result<Vec<DeepSearchHit>, String> {
        crate::session::history::codex_deep_search(home, query)
    }

    fn cost_records(
        &self,
        home: &Path,
        _cost_cache: &Path,
    ) -> Result<Vec<SessionCostRecord>, String> {
        Ok(crate::session::cost::codex_cost_records(home))
    }

    fn index_sessions(&self, home: &Path, pass: &mut IndexPass<'_>) {
        index_sessions(home, pass)
    }

    /// Thread ids are stored in lower case: the rollout file names give
    /// them so, and the live path matches them in any case.
    fn stored_id(&self, session_id: &str) -> String {
        session_id.to_ascii_lowercase()
    }

    fn reference_ids(&self, home: &Path, prefix: &str) -> Vec<String> {
        crate::session::codex_session_ids(home, prefix)
    }

    fn enrich(
        &self,
        detected: DetectedSession,
        identity: SessionIdentity,
        ctx: &EnrichContext,
    ) -> Option<Session> {
        let Some(summary) = detected.codex_summary.as_ref() else {
            // Not from this provider's reader: read as a Claude Code transcript,
            // as before the adapters.
            return enrich_claude_transcript(detected, identity, ctx);
        };
        let session_id = identity.session_id.as_str();
        let now_ms = ctx.now_ms();
        Some(Session {
            session_name: nickname_or_project(&detected),
            codex_title: crate::session::codex::get_cached_codex_thread_title(session_id),
            model: summary.model.clone(),
            reasoning_effort: summary.reasoning_effort.clone(),
            turn_started_at_ms: summary.turn_started_at_ms,
            first_prompt: summary
                .first_prompt()
                .map(|prompt| truncate_string(prompt, 100))
                .unwrap_or_else(|| "(No conversation yet)".to_string()),
            message_count: summary.messages.len() as u32,
            modified: modified_or_started(&summary.last_timestamp, detected.started_at_ms),
            status: codex_status(summary, now_ms),
            source_health: Some(health_from_last_timestamp(
                &summary.last_timestamp,
                if summary.lifecycle == CodexLifecycle::Working {
                    crate::session::codex::WORKING_FRESHNESS_SECS
                } else {
                    crate::session::codex::IDLE_FRESHNESS_SECS
                },
            )),
            latest_message: summary
                .latest_message()
                .map(|message| truncate_string(message, 200))
                .unwrap_or_default(),
            notification_preview: assistant_preview_since_last_user(
                summary
                    .messages
                    .iter()
                    .map(|m| (&m.message_type, m.content.as_str())),
            ),
            pending_tool_name: summary.pending_tool_name(now_ms).map(str::to_string),
            ..base_session(detected, identity)
        })
    }

    fn conversation(
        &self,
        _home: &Path,
        session_id: &str,
        include_tools: bool,
        on_progress: &mut dyn FnMut(u64, u64),
    ) -> Result<Conversation, String> {
        let messages = crate::session::codex::find_codex_conversation_with_progress(
            session_id,
            include_tools,
            on_progress,
        )?
        .into_iter()
        .map(|m| ConversationMessage::text(m.timestamp, m.message_type, m.content))
        .collect();
        Ok(Conversation {
            session_id: session_id.into(),
            provider: self.provider(),
            messages,
        })
    }

    fn activity(&self, home: &Path, session_id: &str) -> Result<RawActivity, String> {
        activity::extract(home, session_id)
    }

    fn activity_session_ids(&self, home: &Path, prefix: &str) -> Vec<String> {
        activity::thread_ids_under(home, prefix)
    }
}

/// Codex status from the rollout lifecycle plus the pending tool call.
fn codex_status(
    summary: &crate::session::codex::CodexRolloutSummary,
    now_ms: i64,
) -> SessionStatus {
    if summary.needs_attention_at(now_ms) {
        SessionStatus::NeedsAttention
    } else if summary.lifecycle == CodexLifecycle::Working {
        SessionStatus::Working
    } else {
        SessionStatus::WaitingForInput
    }
}

use crate::session::local_index::import::{entry, FoundMap};
use crate::session::local_index::{SessionMetaInput, SourceRef};
/// Codex: the threads History lists (internal ones excluded), from the same
/// archive listing History and Cost read. Source: the newest rollout file.
pub(crate) fn index_sessions(home: &Path, pass: &mut IndexPass<'_>) {
    let found: &mut FoundMap = pass.found;
    for snapshot in crate::session::codex_archive::load_default_listing(home) {
        if snapshot.is_internal() || snapshot.thread_id.is_empty() {
            continue;
        }
        let positive = |ms: u64| i64::try_from(ms).ok().filter(|ms| *ms > 0);
        let meta = SessionMetaInput {
            project: (!snapshot.cwd.is_empty()).then(|| snapshot.cwd.clone()),
            project_name: Some(crate::session::project_name_from_path(&snapshot.cwd))
                .filter(|name| !name.is_empty()),
            surface: Some(snapshot.surface.as_str().to_string()),
            agent_kind: Some(snapshot.agent_kind.as_str().to_string()),
            parent_session_id: snapshot.parent_thread_id.clone(),
            started_ms: positive(snapshot.created_at_ms),
            last_activity_ms: positive(snapshot.updated_at_ms.max(snapshot.created_at_ms)),
            source: SourceRef::stat(&snapshot.path),
            ..SessionMetaInput::new(SessionIdentity::new(
                SessionProvider::Codex,
                snapshot.thread_id.clone(),
            ))
        };
        entry(found, meta.identity.clone()).merge(meta);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codex_pending_user_input_maps_to_needs_attention() {
        use crate::session::codex::{
            CodexPendingAction, CodexPendingKind, CodexRolloutSummary,
            CODEX_ESCALATION_APPROVAL_DELAY_MS,
        };
        let mut summary = CodexRolloutSummary {
            lifecycle: CodexLifecycle::Working,
            ..Default::default()
        };
        assert_eq!(codex_status(&summary, 0), SessionStatus::Working);
        summary.pending_action = Some(CodexPendingAction {
            kind: CodexPendingKind::Escalation,
            tool_name: "exec".into(),
            since_ms: Some(0),
        });
        assert_eq!(codex_status(&summary, 1_000), SessionStatus::Working);
        assert_eq!(
            codex_status(&summary, CODEX_ESCALATION_APPROVAL_DELAY_MS),
            SessionStatus::NeedsAttention
        );
        summary.lifecycle = CodexLifecycle::Idle;
        assert_eq!(
            codex_status(&summary, CODEX_ESCALATION_APPROVAL_DELAY_MS),
            SessionStatus::WaitingForInput
        );
    }
}
