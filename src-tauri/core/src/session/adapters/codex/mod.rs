//! Codex: rollout files under `~/.codex/sessions`, plain or compressed
//! (`session::rollout_file`). Read only: no open, stop or rename.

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
use crate::session::local_index::{source_state, SourceState};
use crate::session::owners::ProviderSourceOwners;
use crate::session::report::{CodexThread, CodexThreads, CodexWaits, ReportRecord};
use crate::session::review_subagents::SubagentActivity;
use crate::session::source::SessionProvider;
use crate::session::source::{
    health_from_last_timestamp, DetectedSession, ProviderPayload, SessionIdentity,
};
use crate::session::SessionStatus;
use std::collections::HashMap;
use std::path::Path;

pub(crate) mod activity;
mod shell_output;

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
            review: true,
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
        let no_threads;
        let threads = match ctx.pass_state(self.provider()).and_then(|p| p.get()) {
            Some(threads) => threads,
            None => {
                no_threads = CodexThreads::new(HashMap::new());
                &no_threads
            }
        };
        let reports = ctx.reports();
        let reported = codex_status_reported(
            summary,
            now_ms,
            reports.for_session(SessionProvider::Codex, session_id),
            crate::session::report::codex_wait(reports, threads, session_id),
        );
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
            status: reported.status,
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
            pending_tool_name: reported.pending_tool_name,
            // The `waiting` alert counts from the start of the row's own
            // reported wait.
            last_message_ms: reported.own_wait_since_ms,
            ..base_session(detected, identity)
        })
    }

    /// The listed Codex threads, their parents and when their turn ended: a
    /// thread shows its own reported wait, which its ancestors' prompts can
    /// end (`report::codex_wait`). Not built when no report was read.
    fn enrich_pass(
        &self,
        detected: &[DetectedSession],
        ctx: &EnrichContext,
    ) -> Option<ProviderPayload> {
        if ctx.reports().is_empty() {
            return None;
        }
        let threads: HashMap<String, CodexThread> = detected
            .iter()
            .filter_map(|d| {
                let summary = d.codex_summary.as_ref()?;
                let id = d.identity()?.session_id.to_ascii_lowercase();
                let parent = d
                    .parent_thread_id
                    .as_deref()
                    .or(summary.parent_thread_id.as_deref())
                    .map(str::to_ascii_lowercase)
                    .filter(|parent| *parent != id);
                Some((
                    id,
                    CodexThread {
                        parent,
                        turn_ended_at_ms: codex_turn_ended_at_ms(summary),
                    },
                ))
            })
            .collect();
        Some(ProviderPayload::new(CodexThreads::new(threads)))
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

    /// The rollout at `path` in either form: when Codex compresses it or
    /// turns it back, the session is not gone.
    fn source_state(&self, path: &Path, _session_id: &str) -> SourceState {
        match source_state(path) {
            SourceState::Missing => crate::session::rollout_file::other_form(path)
                .map_or(SourceState::Missing, |other| source_state(&other)),
            state => state,
        }
    }

    fn activity(&self, home: &Path, session_id: &str) -> Result<RawActivity, String> {
        activity::extract(home, session_id)
    }

    fn subagents(
        &self,
        home: &Path,
        _session_id: &str,
        activity: &RawActivity,
    ) -> Vec<SubagentActivity> {
        activity::subagents(home, activity)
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

/// [`codex_status`] and the pending tool, with a `c9watch report` applied:
/// a reported wait shows at once, and the escalation guess yields to a
/// report that saw the session move on after the call.
fn codex_status_reported(
    summary: &crate::session::codex::CodexRolloutSummary,
    now_ms: i64,
    report: Option<&ReportRecord>,
    waits: CodexWaits<'_>,
) -> CodexReported {
    let pending = summary.pending_tool_name(now_ms).map(str::to_string);
    let heuristic_since_ms = summary
        .pending_action
        .as_ref()
        .filter(|action| {
            pending.is_some()
                && action.kind == crate::session::codex::CodexPendingKind::Escalation
                // The daemon's word is not a guess a report must override.
                && summary.daemon_status.is_none()
        })
        .and_then(|action| action.since_ms);
    let base = codex_status(summary, now_ms);
    // An own wait past the subagent cap: what c9watch shows with no hook
    // (never a hook-based `Working`).
    let (status, pending_tool_name) = if waits.own_capped && waits.wait.is_none() {
        (base, pending)
    } else {
        crate::session::report::overlay_wait(base, pending, report, waits.wait, heuristic_since_ms)
    };
    CodexReported {
        own_wait_since_ms: waits
            .wait
            .filter(|_| status == SessionStatus::NeedsAttention)
            .map(|w| w.since_ms),
        status,
        pending_tool_name,
    }
}

/// A Codex row's status once `c9watch report` is applied.
struct CodexReported {
    status: SessionStatus,
    pending_tool_name: Option<String>,
    /// The start of the row's own reported wait, when it shows one.
    own_wait_since_ms: Option<i64>,
}

/// When the rollout shows the turn ended, if it did.
fn codex_turn_ended_at_ms(summary: &crate::session::codex::CodexRolloutSummary) -> Option<i64> {
    (summary.lifecycle != CodexLifecycle::Working)
        .then(|| crate::session::report::rfc3339_ms(&summary.last_timestamp))
        .flatten()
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
