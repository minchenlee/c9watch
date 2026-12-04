//! Cursor: agent transcripts under `~/.cursor/projects`. Read only. To be
//! replaced by Grok Build (owner, 2026-12-04).

use super::{Capabilities, DataSource, ProviderAdapter};
use crate::session::conversation::{Conversation, ConversationMessage};
use crate::session::source::SessionProvider;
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
