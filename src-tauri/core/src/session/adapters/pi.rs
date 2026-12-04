//! Pi: session files under `~/.pi/agent/sessions`. Read only; no approval
//! step and no subagents.

use super::claude_code::enrich::enrich_claude_transcript;
use super::{Capabilities, DataSource, Detection, ProviderAdapter};
use crate::session::conversation::{Conversation, ConversationMessage};
use crate::session::enrichment::{
    base_session, modified_or_started, nickname_or_project, transcript_status, truncate_string,
    with_certainty, EnrichContext, Session,
};
use crate::session::owners::ProviderSourceOwners;
use crate::session::pi::PiLifecycle;
use crate::session::source::SessionProvider;
use crate::session::source::{health_from_last_timestamp, DetectedSession, SessionIdentity};
use std::path::Path;

pub(crate) struct PiAdapter;

impl ProviderAdapter for PiAdapter {
    fn provider(&self) -> SessionProvider {
        SessionProvider::Pi
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            data_source: DataSource::Files,
            detection: true,
            conversation: true,
            cost: true,
            history: true,
            error_marker: true,
            record_times: true,
            ..Capabilities::NONE
        }
    }

    fn detect_checked(&self, owners: &ProviderSourceOwners) -> Result<Detection, String> {
        owners.detect_pi_checked().map(Detection::from)
    }

    fn detect_polled(&self, owners: &ProviderSourceOwners) -> Option<Detection> {
        owners.detect_pi().map(Detection::from)
    }

    fn enrich(
        &self,
        detected: DetectedSession,
        identity: SessionIdentity,
        ctx: &EnrichContext,
    ) -> Option<Session> {
        let Some(summary) = detected.pi_summary.as_ref() else {
            // Not from this provider's reader: read as a Claude Code transcript,
            // as before the adapters.
            return enrich_claude_transcript(detected, identity, ctx);
        };
        let working = summary.lifecycle == PiLifecycle::Working;
        let uncertain = summary.record_health.uncertain.clone();
        Some(with_certainty(
            uncertain,
            Session {
                session_name: nickname_or_project(&detected),
                first_prompt: summary
                    .first_prompt
                    .as_deref()
                    .map(|prompt| truncate_string(prompt, 100))
                    .filter(|prompt| !prompt.trim().is_empty())
                    .unwrap_or_else(|| "(No conversation yet)".to_string()),
                model: summary.model.clone(),
                reasoning_effort: summary.reasoning_effort.clone(),
                message_count: summary.message_count as u32,
                modified: modified_or_started(&summary.last_timestamp, detected.started_at_ms),
                status: transcript_status(working, summary.empty),
                source_health: Some(health_from_last_timestamp(
                    &summary.last_timestamp,
                    if working {
                        crate::session::pi::PI_FRESHNESS_WORKING_SECS
                    } else {
                        crate::session::pi::PI_FRESHNESS_IDLE_SECS
                    },
                )),
                latest_message: summary
                    .latest_snippet
                    .as_deref()
                    .map(|message| truncate_string(message, 200))
                    .unwrap_or_default(),
                notification_preview: summary.latest_assistant_text.clone(),
                pending_tool_name: summary.pending_tool_name.clone(),
                turn_ended_with_error: summary.ended_with_error,
                ..base_session(detected, identity)
            },
        ))
    }

    fn conversation(
        &self,
        _home: &Path,
        session_id: &str,
        include_tools: bool,
        on_progress: &mut dyn FnMut(u64, u64),
    ) -> Result<Conversation, String> {
        // Pi reads in one pass and reports completion only after a successful read.
        on_progress(0, 1);
        let rows = crate::session::pi::read_pi_conversation_with_tools(session_id, include_tools)?;
        on_progress(1, 1);
        let messages = rows
            .into_iter()
            .map(|m| ConversationMessage::text(m.timestamp, m.message_type, m.content))
            .collect();
        Ok(Conversation {
            session_id: session_id.into(),
            provider: self.provider(),
            messages,
        })
    }
}
