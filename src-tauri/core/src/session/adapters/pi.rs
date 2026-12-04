//! Pi: session files under `~/.pi/agent/sessions`. Read only; no approval
//! step and no subagents.

use super::claude_code::enrich::enrich_claude_transcript;
use super::{Capabilities, DataSource, Detection, ProviderAdapter};
use crate::session::conversation::{Conversation, ConversationMessage};
use crate::session::cost::SessionCostRecord;
use crate::session::enrichment::{
    base_session, modified_or_started, nickname_or_project, transcript_status, truncate_string,
    with_certainty, EnrichContext, Session,
};
use crate::session::history::{DeepSearchHit, HistoryEntry, SearchQuery};
use crate::session::local_index::import::IndexPass;
use crate::session::local_index::import::{entry, FoundMap};
use crate::session::local_index::{SessionMetaInput, SourceRef};
use crate::session::owners::ProviderSourceOwners;
use crate::session::pi::PiLifecycle;
use crate::session::record_health::{describe, RecordHealth};
use crate::session::source::SessionProvider;
use crate::session::source::{health_from_last_timestamp, DetectedSession, SessionIdentity};
use serde_json::Value;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

pub(crate) struct PiAdapter;

impl ProviderAdapter for PiAdapter {
    fn provider(&self) -> SessionProvider {
        SessionProvider::Pi
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            data_sources: &[DataSource::Files],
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

    /// `message:<role>` for a message, else `type`.
    fn record_type_name(&self, value: &Value) -> Option<String> {
        let raw_type = value.get("type").and_then(Value::as_str);
        if raw_type == Some("message") {
            return Some(format!(
                "message:{}",
                value
                    .pointer("/message/role")
                    .and_then(Value::as_str)
                    .unwrap_or("")
            ));
        }
        raw_type.map(str::to_string)
    }

    fn observe_status_record(&self, health: &mut RecordHealth, value: &Value) {
        if value.get("type").and_then(Value::as_str) == Some("message") {
            let role = value.pointer("/message/role").and_then(Value::as_str);
            match role {
                Some("user" | "assistant" | "toolResult" | "system") => health.uncertain = None,
                // Pi 1.3.0 writes a `!command` result (`bashExecution`,
                // often the last record of a turn) and extension
                // messages (`custom`): known, and neither sets nor
                // clears uncertainty, as they say nothing about the
                // turn.
                Some("bashExecution" | "custom") => {}
                other => {
                    health.uncertain =
                        Some(format!("a Pi message with the role {}", describe(other)))
                }
            }
        }
    }

    fn history(&self, home: &Path) -> Result<Vec<HistoryEntry>, String> {
        Ok(crate::session::pi::pi_history_entries(home))
    }

    fn search(&self, home: &Path, query: &SearchQuery<'_>) -> Result<Vec<DeepSearchHit>, String> {
        Ok(crate::session::pi::pi_deep_search(
            home,
            query.raw,
            query.case_sensitive,
            query.whole_word,
        ))
    }

    fn cost_records(
        &self,
        home: &Path,
        _cost_cache: &Path,
    ) -> Result<Vec<SessionCostRecord>, String> {
        Ok(crate::session::pi::pi_cost_records(home))
    }

    fn index_sessions(&self, home: &Path, pass: &mut IndexPass<'_>) {
        index_sessions(home, pass)
    }

    fn reference_ids(&self, home: &Path, prefix: &str) -> Vec<String> {
        crate::session::pi_session_ids(home, prefix)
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

/// Pi: the sessions History lists, plus the cost sessions found above.
/// Source: the transcript whose file name carries the id.
pub(crate) fn index_sessions(home: &Path, pass: &mut IndexPass<'_>) {
    let found: &mut FoundMap = pass.found;
    for history in crate::session::pi::pi_history_entries(home) {
        let Some(mut meta) = SessionMetaInput::from_history_entry(&history) else {
            continue;
        };
        // Pi's History timestamp is the session start.
        meta.started_ms = meta.last_activity_ms;
        entry(found, meta.identity.clone()).merge(meta);
    }
    let mut paths: HashMap<String, PathBuf> = HashMap::new();
    for (id, path) in crate::session::pi::pi_transcript_paths(home) {
        paths.entry(id).or_insert(path);
    }
    for ((provider, session_id), session) in found.iter_mut() {
        if *provider == SessionProvider::Pi.as_key() && session.meta.source.is_none() {
            session.meta.source = paths.get(session_id).and_then(|p| SourceRef::stat(p));
        }
    }
}
