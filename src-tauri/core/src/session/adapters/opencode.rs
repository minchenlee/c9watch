//! OpenCode (preview): sessions read from the HTTP API of a configured
//! OpenCode 1 server. M8 replaces this with a reader of the local database.

use super::{Capabilities, DataSource, ProviderAdapter};
use crate::session::conversation::Conversation;
use crate::session::source::SessionProvider;
use std::path::Path;

pub(crate) struct OpencodeAdapter;

impl ProviderAdapter for OpencodeAdapter {
    fn provider(&self) -> SessionProvider {
        SessionProvider::Opencode
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            data_source: DataSource::Server,
            detection: true,
            conversation: true,
            subagents: true,
            ..Capabilities::NONE
        }
    }

    fn conversation(
        &self,
        _home: &Path,
        session_id: &str,
        include_tools: bool,
        _on_progress: &mut dyn FnMut(u64, u64),
    ) -> Result<Conversation, String> {
        crate::session::opencode::conversation(session_id, include_tools)
    }
}
