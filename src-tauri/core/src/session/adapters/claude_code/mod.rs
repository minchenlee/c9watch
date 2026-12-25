//! Claude Code: transcripts under `~/.claude/projects`, live sessions from
//! `claude agents --json` (or the legacy process scan), hooks, stop and
//! rename. The primary provider.

use super::{Capabilities, DataSource, Detection, ProviderAdapter};
use crate::session::activity::RawActivity;
use crate::session::conversation::{Conversation, ConversationMessage};
use crate::session::cost::SessionCostRecord;
use crate::session::enrichment::{EnrichContext, Session};
use crate::session::history::{DeepSearchHit, HistoryEntry, SearchQuery};
use crate::session::local_index::import::IndexPass;
use crate::session::owners::ProviderSourceOwners;
use crate::session::parser::{message_rows_with_progress, MessageRow};
use crate::session::record_health::{describe, RecordHealth};
use crate::session::review_subagents::SubagentActivity;
use crate::session::source::{DetectedSession, SessionIdentity, SessionProvider};
use crate::session::{find_claude_session_file_under, MessageType};
use enrich::enrich_claude_transcript;
use serde_json::Value;
use std::path::Path;

pub(crate) mod activity;
mod bash;
pub(crate) mod enrich;
mod index;

pub(crate) struct ClaudeCodeAdapter;

/// Stop reasons of the Messages API that Claude Code writes. Each one means
/// the turn stopped or a tool call follows; any other value is (b).
const CLAUDE_STOP_REASONS: &[&str] = &[
    "end_turn",
    "tool_use",
    "max_tokens",
    "stop_sequence",
    "pause_turn",
    "refusal",
    "model_context_window_exceeded",
];

impl ProviderAdapter for ClaudeCodeAdapter {
    fn provider(&self) -> SessionProvider {
        SessionProvider::ClaudeCode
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
            open: true,
            stop: true,
            rename: true,
            tasks: true,
            subagents: true,
            subagent_calls: true,
            waiting_signal: true,
            hooks: true,
            error_marker: true,
            record_times: true,
            wait_start: false,
            silence_uncertain: false,
            c9watch_titles: true,
            primary: true,
        }
    }

    fn detect_checked(&self, _owners: &ProviderSourceOwners) -> Result<Detection, String> {
        crate::session::create_session_source()
            .detect()
            .map(Detection::from)
            .map_err(|error| error.to_string())
    }

    fn observe_status_record(&self, health: &mut RecordHealth, value: &Value) {
        let kind = value.get("type").and_then(Value::as_str);
        if !matches!(kind, Some("user" | "assistant")) {
            return;
        }
        let kind = kind.unwrap_or_default();
        if serde_json::from_value::<crate::session::SessionEntry>(value.clone()).is_err() {
            health.uncertain = Some(format!("a Claude Code {kind} record c9watch cannot read"));
            return;
        }
        if kind == "assistant" {
            match value.pointer("/message/stop_reason") {
                None | Some(Value::Null) => {}
                Some(Value::String(reason)) if CLAUDE_STOP_REASONS.contains(&reason.as_str()) => {}
                Some(other) => {
                    health.uncertain =
                        Some(format!("the stop reason {}", describe(other.as_str())));
                    return;
                }
            }
        }
        health.uncertain = None;
    }

    fn history(&self, home: &Path) -> Result<Vec<HistoryEntry>, String> {
        crate::session::history::claude_history_entries(home)
    }

    fn search(&self, home: &Path, query: &SearchQuery<'_>) -> Result<Vec<DeepSearchHit>, String> {
        crate::session::history::claude_deep_search(home, query)
    }

    fn cost_records(
        &self,
        home: &Path,
        cost_cache: &Path,
    ) -> Result<Vec<SessionCostRecord>, String> {
        crate::session::cost::claude_cost_records(home, cost_cache)
    }

    fn index_sessions(&self, home: &Path, pass: &mut IndexPass<'_>) {
        index::index_sessions(home, pass)
    }

    /// Summaries stored before the version that added cache writes did not
    /// count them for Claude Code.
    fn old_stored_cost_lacks_cache_writes(&self) -> bool {
        true
    }

    /// Transcripts under `~/.claude/projects/*/`, subagent files left out.
    fn reference_ids(&self, home: &Path, prefix: &str) -> Vec<String> {
        claude_reference_ids(home, prefix)
    }

    fn tasks(&self, session_id: &str) -> Result<Vec<Value>, String> {
        crate::session::tasks::read_session_tasks(session_id)
    }

    fn full_first_prompt(&self, session_id: &str) -> Option<String> {
        let session_file = crate::session::find_claude_session_file(session_id)?;
        enrich::get_first_prompt_from_jsonl_raw(&session_file)
    }

    fn subagent_calls(
        &self,
        live_ids: &std::collections::HashSet<String>,
    ) -> crate::session::tree::SubagentsByParent {
        crate::session::all_subagents_by_session(live_ids)
    }

    fn enrich(
        &self,
        detected: DetectedSession,
        identity: SessionIdentity,
        ctx: &EnrichContext,
    ) -> Option<Session> {
        enrich_claude_transcript(detected, identity, ctx)
    }

    fn conversation(
        &self,
        home: &Path,
        session_id: &str,
        include_tools: bool,
        on_progress: &mut dyn FnMut(u64, u64),
    ) -> Result<Conversation, String> {
        claude_conversation(home, session_id, include_tools, on_progress)
    }

    fn activity(&self, home: &Path, session_id: &str) -> Result<RawActivity, String> {
        activity::extract(home, session_id)
    }

    fn subagents(
        &self,
        home: &Path,
        session_id: &str,
        activity: &RawActivity,
    ) -> Vec<SubagentActivity> {
        activity::subagents(home, session_id, activity)
    }

    fn activity_session_ids(&self, home: &Path, prefix: &str) -> Vec<String> {
        activity::session_ids_under(home, prefix)
    }
}

fn claude_reference_ids(home_dir: &Path, prefix: &str) -> Vec<String> {
    let projects_dir = home_dir.join(".claude").join("projects");
    let mut ids: Vec<String> = Vec::new();
    if let Ok(project_entries) = std::fs::read_dir(&projects_dir) {
        for project_entry in project_entries.flatten() {
            let project_path = project_entry.path();
            if !project_path.is_dir() {
                continue;
            }
            if let Ok(files) = std::fs::read_dir(&project_path) {
                for file_entry in files.flatten() {
                    let file_path = file_entry.path();
                    if file_path.extension().and_then(|e| e.to_str()) == Some("jsonl") {
                        if let Some(stem) = file_path.file_stem().and_then(|s| s.to_str()) {
                            if stem.starts_with(prefix)
                                && !stem.starts_with("agent-")
                                && !ids.iter().any(|id| id == stem)
                            {
                                ids.push(stem.to_string());
                            }
                        }
                    }
                }
            }
        }
    }
    ids
}

fn claude_conversation(
    home_dir: &Path,
    session_id: &str,
    include_tools: bool,
    on_progress: &mut dyn FnMut(u64, u64),
) -> Result<Conversation, String> {
    let Some(session_file) = find_claude_session_file_under(home_dir, session_id) else {
        return Err(format!(
            "Claude Code session {} not found in any project directory",
            session_id
        ));
    };

    let keep = |row: &MessageRow| {
        include_tools
            || !matches!(
                row.message_type,
                MessageType::ToolUse | MessageType::ToolResult
            )
    };
    let messages = message_rows_with_progress(&session_file, keep, on_progress)
        .map_err(|e| format!("Failed to parse session file: {}", e))?;
    let conversation_messages = messages
        .into_iter()
        .map(|row| ConversationMessage {
            timestamp: row.timestamp,
            message_type: row.message_type,
            content: row.content,
            images: row.images,
            tool_use_id: row.tool_use_id,
            is_error: row.is_error,
            tool_call: None,
            tool_result: None,
            sent_by: None,
        })
        .collect();

    Ok(Conversation {
        session_id: session_id.to_string(),
        provider: SessionProvider::ClaudeCode,
        messages: conversation_messages,
    })
}
