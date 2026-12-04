//! Pi: session files under `~/.pi/agent/sessions`. Read only; no approval
//! step and no subagents.

use super::{Capabilities, DataSource, ProviderAdapter};
use crate::session::source::SessionProvider;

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
}
