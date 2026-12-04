//! Pi: session files under `~/.pi/agent/sessions`. Read only; no approval
//! step and no subagents.

use super::{Capabilities, DataSource, ProviderAdapter};
use crate::session::conversation::{Conversation, ConversationMessage};
use crate::session::source::SessionProvider;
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
