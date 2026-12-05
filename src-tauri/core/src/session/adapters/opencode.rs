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

    /// OpenCode always answers the poll: a failed read keeps the last
    /// cards, stale and then uncertain (the server's and the database's
    /// readers alike), and the reason is
    /// [`ProviderAdapter::polled_error`].
    fn detect_polled(&self, owners: &ProviderSourceOwners) -> Option<Detection> {
        if crate::session::opencode::server_configured() {
            return Some(Detection::sessions_only(owners.detect_opencode()));
        }
        Some(Detection::sessions_only(owners.poll_opencode_db()))
    }

    fn polled_error(&self, owners: &ProviderSourceOwners) -> Option<String> {
        if crate::session::opencode::server_configured() {
            return crate::session::opencode::cached_error();
        }
        owners.opencode_db_error()
    }

    /// OpenCode has no record files.
    fn unreadable_record_is_uncertain(&self) -> bool {
        false
    }

    fn reference_ids(&self, home: &Path, prefix: &str) -> Vec<String> {
        self.reference_ids_checked(home, prefix).unwrap_or_default()
    }

    /// The sessions the server lists now, or with no server the sessions in
    /// the database under `home` (no freshness window applies to a
    /// reference). The database is read only while OpenCode runs; the
    /// error says why it was not read.
    fn reference_ids_checked(&self, home: &Path, prefix: &str) -> Result<Vec<String>, String> {
        if !crate::session::opencode::server_configured() {
            let (db, shown) = crate::session::opencode_db::database_path(home);
            return crate::session::opencode_db::session_ids_with_prefix(
                &db,
                &shown,
                prefix,
                &crate::session::opencode_db::current_processes(),
            );
        }
        Ok(crate::session::opencode::detect_once()
            .unwrap_or_default()
            .into_iter()
            .filter_map(|s| s.session_id)
            .filter(|id| id.starts_with(prefix))
            .collect())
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

    // No `readable_root_problem`: a database that is locked or has a
    // layout c9watch does not know (roadmap M2 case (c)) is reported by
    // detection, which every caller of the root check runs for OpenCode;
    // checking again would open the database twice per poll.

    /// A session's source is a row of the database, not the file: the
    /// session is gone when its row is (the local index's gone sweep, M7's
    /// open item). Read only while OpenCode runs; otherwise `Unknown`.
    fn source_state(&self, path: &Path, session_id: &str) -> SourceState {
        crate::session::opencode_db::session_presence(
            path,
            session_id,
            &crate::session::opencode_db::current_processes(),
        )
    }

    /// The configured server's health, or with none the database's layout
    /// and the OpenCode version of its newest session. The verified
    /// version applies to the database: a server is never compared with
    /// it.
    fn doctor_checks(&self, check: &mut crate::harness::doctor::DoctorChecks<'_>) {
        use crate::harness::doctor::{
            no_server_reason, opencode_server_reason, Reason, VersionSource,
        };
        use crate::harness::RootState;
        use crate::session::opencode_db::{inspect, not_now_reason, Inspected, Layout};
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
                *check.not_verified = Some(server_not_verified_message());
            }
            None if check.root_state == RootState::Readable => {
                match inspect(check.root, check.env.opencode_running) {
                    Ok(Inspected::Read(Layout::V2, version)) => {
                        let Some(version) =
                            version.as_deref().and_then(crate::harness::parse_version)
                        else {
                            return;
                        };
                        // The data c9watch reads comes from the database, so the
                        // version that wrote it is the one checked. The first
                        // `opencode` on the search path can be another install
                        // (Homebrew's OpenCode 1 next to ~/.opencode/bin's 2).
                        match check.installed.as_ref() {
                            Some((same, _)) if *same == version => {}
                            Some((binary, VersionSource::Binary)) => {
                                check.reasons.push(Reason {
                                code: "openCodeBinaryDiffers",
                                message: format!(
                                    "The opencode found first on the search path is {binary}; the database was last written by OpenCode {version}, which is the version checked."
                                ),
                            });
                                *check.installed = Some((version, VersionSource::Record));
                            }
                            _ => *check.installed = Some((version, VersionSource::Record)),
                        }
                    }
                    // OpenCode is not running and opening its WAL database
                    // would create files next to it: not read now.
                    Ok(Inspected::NotNow) => check.reasons.push(Reason {
                        code: "openCodeDatabaseNotChecked",
                        message: not_now_reason(check.shown_root),
                    }),
                    Ok(Inspected::Read(Layout::Other, _)) | Ok(Inspected::Missing) => {
                        check.reasons.push(no_server_reason())
                    }
                    Err(problem) => {
                        *check.unreadable = true;
                        check.reasons.push(Reason {
                            code: problem.code(),
                            message: problem.reason(check.shown_root),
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
                // OpenCode is read from its database or its server, not a
                // transcript; the snapshot is fresh when its last write is
                // recent, partial when it has no time. The window matches
                // the detectors' freshness bound.
                // A card the poll kept over a failed read is stale.
                source_health: Some(if summary.stale {
                    crate::session::source::SourceHealth::Stale
                } else {
                    health_from_last_timestamp(
                        &summary.modified,
                        (crate::session::opencode::IDLE_FRESHNESS_MS / 1000) as u64,
                    )
                }),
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
        let (db, shown) = crate::session::opencode_db::database_path(home);
        crate::session::opencode_db::conversation(
            &db,
            &shown,
            session_id,
            include_tools,
            &crate::session::opencode_db::current_processes(),
        )
    }
}

/// Why an OpenCode server is not compared with the verified version: that
/// version was checked against OpenCode's database, not its server.
fn server_not_verified_message() -> String {
    let entry = crate::harness::entry(SessionProvider::Opencode);
    format!(
        "c9watch is verified with OpenCode {} read from its database; the OpenCode server you set is not verified.",
        crate::harness::doctor::verified_range(entry)
    )
}
