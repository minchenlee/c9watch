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
            data_sources: &[DataSource::Server],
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

    /// The sessions the server lists now (no freshness window applies to
    /// a reference).
    fn reference_ids(&self, _home: &Path, prefix: &str) -> Vec<String> {
        crate::session::opencode::detect_once()
            .unwrap_or_default()
            .into_iter()
            .filter_map(|s| s.session_id)
            .filter(|id| id.starts_with(prefix))
            .collect()
    }

    fn is_full_session_reference(&self, id: &str) -> bool {
        crate::session::opencode::is_full_session_reference(id)
    }

    /// The server errors are c9watch's own wording.
    fn detection_failure_reason(&self, error: &str) -> Option<String> {
        Some(crate::harness::doctor::opencode_server_reason(error).message)
    }

    /// Owner decision 8: an OpenCode 2 database with no server configured
    /// is unreadable, in `list` as in `doctor`.
    fn readable_root_problem(&self, root: &Path, shown_root: &str) -> Option<String> {
        (!crate::session::opencode::server_configured()
            && crate::harness::doctor::opencode_db_is_v2(root) == Ok(true))
        .then(|| crate::harness::doctor::opencode2_message(shown_root))
    }

    /// The configured server's health, or with none the database's shape.
    fn doctor_checks(&self, check: &mut crate::harness::doctor::DoctorChecks<'_>) {
        use crate::harness::doctor::{
            no_server_reason, opencode2_message, opencode_db_is_v2, opencode_server_reason, Reason,
            VersionSource,
        };
        use crate::harness::RootState;
        match &check.env.opencode_server {
            Some(Err(error)) => {
                *check.unreadable = true;
                check.reasons.push(opencode_server_reason(error));
            }
            Some(Ok(version)) => {
                if check.installed.is_none() {
                    *check.installed =
                        crate::harness::parse_version(version).map(|v| (v, VersionSource::Server));
                }
            }
            None if check.root_state == RootState::Readable => {
                match opencode_db_is_v2(check.root) {
                    Ok(true) => {
                        *check.unreadable = true;
                        check.reasons.push(Reason {
                            code: "openCode2WithoutServer",
                            message: opencode2_message(check.shown_root),
                        });
                    }
                    Ok(false) => check.reasons.push(no_server_reason()),
                    Err(()) => {
                        *check.unreadable = true;
                        check.reasons.push(Reason {
                            code: "dataRootUnreadable",
                            message: format!("{} could not be opened.", check.shown_root),
                        });
                    }
                }
            }
            None if check.binary_found => check.reasons.push(no_server_reason()),
            None => {}
        }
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
