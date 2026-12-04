//! OpenCode (preview): sessions read from the HTTP API of a configured
//! OpenCode 1 server. M8 replaces this with a reader of the local database.

use super::{Capabilities, DataSource, ProviderAdapter};
use crate::session::source::SessionProvider;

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
}
