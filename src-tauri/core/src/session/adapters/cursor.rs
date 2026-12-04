//! Cursor: agent transcripts under `~/.cursor/projects`. Read only. To be
//! replaced by Grok Build (owner, 2026-12-04).

use super::{Capabilities, DataSource, ProviderAdapter};
use crate::session::source::SessionProvider;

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
}
