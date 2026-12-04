//! Codex: rollout files under `~/.codex/sessions`. Read only: no open,
//! stop or rename.

use super::{Capabilities, DataSource, ProviderAdapter};
use crate::session::activity::RawActivity;
use crate::session::conversation::{Conversation, ConversationMessage};
use crate::session::source::SessionProvider;
use std::path::Path;

pub(crate) mod activity;

pub(crate) struct CodexAdapter;

impl ProviderAdapter for CodexAdapter {
    fn provider(&self) -> SessionProvider {
        SessionProvider::Codex
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            data_source: DataSource::Files,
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
