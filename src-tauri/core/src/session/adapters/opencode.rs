//! OpenCode (preview): sessions read from the HTTP API of a configured
//! OpenCode 1 server. M8 replaces this with a reader of the local database.

use super::claude_code::enrich::enrich_claude_transcript;
use super::{Capabilities, DataSource, Detection, ProviderAdapter};
use crate::session::conversation::Conversation;
use crate::session::enrichment::{base_session, with_certainty, EnrichContext, Session};
use crate::session::owners::ProviderSourceOwners;
use crate::session::source::SessionProvider;
use crate::session::source::{health_from_last_timestamp, DetectedSession, SessionIdentity};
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

    fn detect_checked(&self, _owners: &ProviderSourceOwners) -> Result<Detection, String> {
        crate::session::opencode::detect_once().map(Detection::sessions_only)
    }

    /// OpenCode always answers the poll; a failed read is
    /// [`ProviderAdapter::polled_error`].
    fn detect_polled(&self, owners: &ProviderSourceOwners) -> Option<Detection> {
        Some(Detection::sessions_only(owners.detect_opencode()))
    }

    fn polled_error(&self) -> Option<String> {
        crate::session::opencode::cached_error()
    }

    /// OpenCode has no record files.
    fn unreadable_record_is_uncertain(&self) -> bool {
        false
    }

    fn enrich(
        &self,
        detected: DetectedSession,
        identity: SessionIdentity,
        ctx: &EnrichContext,
    ) -> Option<Session> {
        let Some(summary) = detected.opencode_summary.as_ref() else {
            // Not from this provider's reader: read as a Claude Code transcript,
            // as before the adapters.
            return enrich_claude_transcript(detected, identity, ctx);
        };
        let uncertain = summary.uncertain.clone();
        Some(with_certainty(
            uncertain,
            Session {
                first_prompt: detected.official_name.clone().unwrap_or_default(),
                modified: summary.modified.clone(),
                status: summary.status.clone(),
                // The OpenCode preview is HTTP-polled, not transcript-backed; treat
                // the snapshot as fresh when it carries a timestamp, partial when not.
                // The window matches the detector's snapshot freshness bound.
                source_health: Some(health_from_last_timestamp(
                    &summary.modified,
                    (crate::session::opencode::IDLE_FRESHNESS_MS / 1000) as u64,
                )),
                latest_message: summary.diagnostic.clone(),
                ..base_session(detected, identity)
            },
        ))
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
