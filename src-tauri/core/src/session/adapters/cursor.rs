//! Cursor: agent transcripts under `~/.cursor/projects`. Read only. To be
//! replaced by Grok Build (owner, 2026-12-04).

use super::claude_code::enrich::enrich_claude_transcript;
use super::{Capabilities, DataSource, Detection, ProviderAdapter};
use crate::session::conversation::{Conversation, ConversationMessage};
use crate::session::cursor::CursorLifecycle;
use crate::session::enrichment::{
    assistant_preview_since_last_user, base_session, modified_or_started, nickname_or_project,
    transcript_status, truncate_string, with_certainty, EnrichContext, Session,
};
use crate::session::owners::ProviderSourceOwners;
use crate::session::source::SessionProvider;
use crate::session::source::{health_from_last_timestamp, DetectedSession, SessionIdentity};
use std::path::Path;

pub(crate) struct CursorAdapter;

impl ProviderAdapter for CursorAdapter {
    fn provider(&self) -> SessionProvider {
        SessionProvider::Cursor
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            data_source: DataSource::Files,
            detection: true,
            conversation: true,
            history: true,
            subagents: true,
            record_times: true,
            ..Capabilities::NONE
        }
    }

    fn detect_checked(&self, owners: &ProviderSourceOwners) -> Result<Detection, String> {
        owners.detect_cursor_checked().map(Detection::from)
    }

    fn detect_polled(&self, owners: &ProviderSourceOwners) -> Option<Detection> {
        owners.detect_cursor().map(Detection::from)
    }

    fn enrich(
        &self,
        detected: DetectedSession,
        identity: SessionIdentity,
        ctx: &EnrichContext,
    ) -> Option<Session> {
        let Some(summary) = detected.cursor_summary.as_ref() else {
            // Not from this provider's reader: read as a Claude Code transcript,
            // as before the adapters.
            return enrich_claude_transcript(detected, identity, ctx);
        };
        let working = summary.lifecycle == CursorLifecycle::Working;
        let uncertain = summary.record_health.uncertain.clone();
        Some(with_certainty(
            uncertain,
            Session {
                session_name: nickname_or_project(&detected),
                custom_title: detected.official_name.clone(),
                cursor_title: summary.cursor_title.clone(),
                first_prompt: summary
                    .first_prompt()
                    .map(|prompt| truncate_string(prompt, 100))
                    .unwrap_or_else(|| "(No conversation yet)".to_string()),
                message_count: summary.messages.len() as u32,
                modified: modified_or_started(&summary.last_timestamp, detected.started_at_ms),
                status: transcript_status(working, summary.empty),
                source_health: Some(health_from_last_timestamp(
                    &summary.last_timestamp,
                    if working {
                        crate::session::cursor::WORKING_FRESHNESS_SECS
                    } else {
                        crate::session::cursor::IDLE_FRESHNESS_SECS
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
        let messages = crate::session::cursor::find_cursor_conversation_with_progress(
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
}
