//! Codex: rollout files under `~/.codex/sessions`. Read only: no open,
//! stop or rename.

use super::{Capabilities, DataSource, ProviderAdapter};
use crate::session::source::SessionProvider;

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
}
