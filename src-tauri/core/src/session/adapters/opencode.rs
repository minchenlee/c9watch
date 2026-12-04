//! OpenCode: sessions read from OpenCode's own database, read-only, with no
//! configuration (roadmap M8, `session::opencode_db`). When the user has
//! configured an OpenCode server (Settings or `C9WATCH_OPENCODE_URL`), that
//! server is read instead, as before M8 (`session::opencode`).

use super::claude_code::enrich::enrich_claude_transcript;
use super::{Capabilities, DataSource, Detection, ProviderAdapter};
use crate::session::conversation::Conversation;
use crate::session::enrichment::{base_session, with_certainty, EnrichContext, Session};
use crate::session::local_index::SourceState;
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
            data_sources: &[DataSource::Database, DataSource::Server],
            detection: true,
            conversation: true,
            subagents: true,
            ..Capabilities::NONE
        }
    }

    fn detect_checked(&self, owners: &ProviderSourceOwners) -> Result<Detection, String> {
        if crate::session::opencode::server_configured() {
            return crate::session::opencode::detect_once().map(Detection::sessions_only);
        }
        owners.detect_opencode_db().map(Detection::sessions_only)
    }

    /// OpenCode always answers the poll; a failed read is
    /// [`ProviderAdapter::polled_error`].
    fn detect_polled(&self, owners: &ProviderSourceOwners) -> Option<Detection> {
        if crate::session::opencode::server_configured() {
            return Some(Detection::sessions_only(owners.detect_opencode()));
        }
        Some(Detection::sessions_only(
            owners.detect_opencode_db().unwrap_or_default(),
        ))
    }

    fn polled_error(&self) -> Option<String> {
        if crate::session::opencode::server_configured() {
            return crate::session::opencode::cached_error();
        }
        crate::session::owners::global_provider_source_owners().opencode_db_error()
    }

    /// OpenCode has no record files.
    fn unreadable_record_is_uncertain(&self) -> bool {
        false
    }

    /// The sessions the server lists now, or with no server the sessions in
    /// the database under `home` (no freshness window applies to a
    /// reference).
    fn reference_ids(&self, home: &Path, prefix: &str) -> Vec<String> {
        if !crate::session::opencode::server_configured() {
            let (db, _) = crate::session::opencode_db::database_path(home);
            return crate::session::opencode_db::session_ids_with_prefix(&db, prefix);
        }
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

    /// The database reader's and the server's errors are c9watch's own
    /// wording.
    fn detection_failure_reason(&self, error: &str) -> Option<String> {
        if let Some(reason) = error.strip_prefix(crate::session::opencode_db::ERROR_MARKER) {
            return Some(reason.to_string());
        }
        Some(crate::harness::doctor::opencode_server_reason(error).message)
    }

    /// With no server, a database that is locked or has a layout c9watch
    /// does not know (roadmap M2 case (c)). Detection reports the same
    /// problem; this names it when detection was not asked.
    fn readable_root_problem(&self, root: &Path, shown_root: &str) -> Option<String> {
        if crate::session::opencode::server_configured() {
            return None;
        }
        crate::session::opencode_db::inspect(root)
            .err()
            .map(|problem| problem.reason(shown_root))
    }

    /// A session's source is a row of the database, not the file: the
    /// session is gone when its row is (the local index's gone sweep, M7's
    /// open item).
    fn source_state(&self, path: &Path, session_id: &str) -> SourceState {
        crate::session::opencode_db::session_presence(path, session_id)
    }

    /// The configured server's health, or with none the database's layout
    /// and the OpenCode version of its newest session.
    fn doctor_checks(&self, check: &mut crate::harness::doctor::DoctorChecks<'_>) {
        use crate::harness::doctor::{
            no_server_reason, opencode_server_reason, Reason, VersionSource,
        };
        use crate::harness::RootState;
        use crate::session::opencode_db::{inspect, Layout};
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
            None if check.root_state == RootState::Readable => match inspect(check.root) {
                Ok(Some((Layout::V2, version))) => {
                    if check.installed.is_none() {
                        *check.installed = version
                            .as_deref()
                            .and_then(crate::harness::parse_version)
                            .map(|v| (v, VersionSource::Record));
                    }
                }
                Ok(Some((Layout::Other, _))) | Ok(None) => check.reasons.push(no_server_reason()),
                Err(problem) => {
                    *check.unreadable = true;
                    check.reasons.push(Reason {
                        code: problem.code(),
                        message: problem.reason(check.shown_root),
                    });
                }
            },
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
                // OpenCode is read from its database or its server, not a
                // transcript; the snapshot is fresh when its last write is
                // recent, partial when it has no time. The window matches
                // the detectors' freshness bound.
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
        home: &Path,
        session_id: &str,
        include_tools: bool,
        _on_progress: &mut dyn FnMut(u64, u64),
    ) -> Result<Conversation, String> {
        if crate::session::opencode::server_configured() {
            return crate::session::opencode::conversation(session_id, include_tools);
        }
        let (db, _) = crate::session::opencode_db::database_path(home);
        crate::session::opencode_db::conversation(&db, session_id, include_tools)
    }
}
