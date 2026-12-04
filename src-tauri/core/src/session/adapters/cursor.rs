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
use crate::session::history::{DeepSearchHit, HistoryEntry, SearchQuery};
use crate::session::local_index::import::IndexPass;
use crate::session::local_index::import::{entry, FoundMap};
use crate::session::local_index::{SessionMetaInput, SourceRef};
use crate::session::owners::ProviderSourceOwners;
use crate::session::record_health::{describe, RecordHealth};
use crate::session::source::SessionProvider;
use crate::session::source::{health_from_last_timestamp, DetectedSession, SessionIdentity};
use serde_json::Value;
use std::path::Path;

pub(crate) struct CursorAdapter;

impl ProviderAdapter for CursorAdapter {
    fn provider(&self) -> SessionProvider {
        SessionProvider::Cursor
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            data_sources: &[DataSource::Files],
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

    /// The role, or `type` when there is none.
    fn record_type_name(&self, value: &Value) -> Option<String> {
        value
            .get("role")
            .and_then(Value::as_str)
            .or(value.get("type").and_then(Value::as_str))
            .map(str::to_string)
    }

    fn observe_status_record(&self, health: &mut RecordHealth, value: &Value) {
        if let Some(role) = value.get("role") {
            health.uncertain = match role.as_str() {
                Some("user" | "assistant") => None,
                _ => Some(format!(
                    "a Cursor message with the role {}",
                    describe(role.as_str())
                )),
            };
        } else if value.get("type").and_then(Value::as_str) == Some("turn_ended") {
            health.uncertain = None;
        }
    }

    fn history(&self, home: &Path) -> Result<Vec<HistoryEntry>, String> {
        Ok(crate::session::cursor::cursor_history_entries(home))
    }

    fn search(&self, home: &Path, query: &SearchQuery<'_>) -> Result<Vec<DeepSearchHit>, String> {
        Ok(crate::session::cursor::search_cursor_transcripts(
            home,
            query.norm,
            query.case_sensitive,
            query.whole_word,
            crate::session::history::phrase_match,
            crate::session::history::extract_snippet,
        ))
    }

    fn index_sessions(&self, home: &Path, pass: &mut IndexPass<'_>) {
        index_sessions(home, pass)
    }

    fn reference_ids(&self, home: &Path, prefix: &str) -> Vec<String> {
        crate::session::cursor_session_ids(home, prefix)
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
        // A `c9watch report` on the session: a reported wait shows at once.
        let (status, pending_tool_name) = crate::session::report::overlay(
            transcript_status(working, summary.empty),
            None,
            ctx.reports()
                .for_session(SessionProvider::Cursor, &identity.session_id),
            (!working)
                .then(|| crate::session::report::rfc3339_ms(&summary.last_timestamp))
                .flatten(),
            None,
        );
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
                status,
                pending_tool_name,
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

/// Cursor: the root chats History lists. Source: the newest transcript copy,
/// the one History reads. Cursor has no cost data.
pub(crate) fn index_sessions(home: &Path, pass: &mut IndexPass<'_>) {
    let found: &mut FoundMap = pass.found;
    let paths = crate::session::cursor::cursor_root_transcript_paths(home);
    for history in crate::session::cursor::cursor_history_entries(home) {
        let Some(mut meta) = SessionMetaInput::from_history_entry(&history) else {
            continue;
        };
        meta.source = paths
            .get(&history.session_id)
            .and_then(|p| SourceRef::stat(p));
        entry(found, meta.identity.clone()).merge(meta);
    }
}

#[cfg(test)]
mod tests {
    use crate::session::enrichment::enrich_detected_sessions;
    use crate::session::source::SessionSource;

    #[test]
    fn synthetic_cursor_detection_and_enrichment_uses_fixture_cursor_root() {
        const SESSION_ID: &str = "aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa";
        let tmp = tempfile::tempdir().unwrap();
        let transcript_dir = tmp
            .path()
            .join("projects")
            .join("demo-project")
            .join("agent-transcripts")
            .join(SESSION_ID);
        std::fs::create_dir_all(&transcript_dir).unwrap();
        std::fs::write(
            transcript_dir.join(format!("{SESSION_ID}.jsonl")),
            r#"{"role":"user","message":{"content":[{"type":"text","text":"<user_query>synthetic Cursor fixture</user_query>"}]}}
"#,
        )
        .unwrap();

        let mut source =
            crate::session::cursor::CursorSessionSource::at_root(tmp.path().join("projects"));
        let (detected, diagnostics) = source.detect().unwrap();
        let (sessions, _) = enrich_detected_sessions(detected, diagnostics).unwrap();

        assert_eq!(sessions.len(), 1);
        assert_eq!(sessions[0].id, SESSION_ID);
        assert_eq!(
            sessions[0].provider,
            crate::session::SessionProvider::Cursor
        );
        assert_eq!(sessions[0].first_prompt, "synthetic Cursor fixture");
    }
}
