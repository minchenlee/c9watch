//! Claude Code: transcripts under `~/.claude/projects`, live sessions from
//! `claude agents --json` (or the legacy process scan), hooks, stop and
//! rename. The primary provider.

use super::{Capabilities, DataSource, ProviderAdapter};
use crate::session::source::SessionProvider;

pub(crate) struct ClaudeCodeAdapter;

impl ProviderAdapter for ClaudeCodeAdapter {
    fn provider(&self) -> SessionProvider {
        SessionProvider::ClaudeCode
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            data_source: DataSource::Files,
            detection: true,
            conversation: true,
            activity: true,
            cost: true,
            history: true,
            open: true,
            stop: true,
            rename: true,
            subagents: true,
            waiting_signal: true,
            hooks: true,
            error_marker: true,
            record_times: true,
            c9watch_titles: true,
            primary: true,
        }
    }
}
