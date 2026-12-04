//! Reported: sessions of a source without a harness entry, known only from
//! `c9watch report` (docs/report.md). c9watch reads none of their files and
//! finds no process: the rows are the reports' own, supplied on every pass
//! ([`ProviderAdapter::supplied_sessions`]). Read only: no conversation, no
//! activity, history, cost, index or search, and no open, stop or rename.
//!
//! Not in `harness/registry.json` (so `doctor` and the unreadable-source
//! check never name it) and not in `SessionProvider::ALL` (no `--provider`
//! value): its rows are listed only without `--provider`.

use super::{Capabilities, DataSource, ProviderAdapter};
use crate::harness::HarnessEntry;
use crate::session::conversation::Conversation;
use crate::session::enrichment::{EnrichContext, Session};
use crate::session::source::{
    DetectedSession, ProviderPayload, SessionIdentity, SessionProvider, SessionSurface,
};
use std::path::{Path, PathBuf};

/// What `view`, `activity` and the expanded card say for a reported
/// session.
pub(crate) const NO_CONVERSATION: &str =
    "a reported session has no conversation: c9watch keeps only its status";

pub(crate) struct ReportedAdapter;

impl ProviderAdapter for ReportedAdapter {
    fn provider(&self) -> SessionProvider {
        SessionProvider::Reported
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            data_sources: &[DataSource::Reports],
            // The report says when the session waits for the user, and
            // since when: the `waiting` alert counts from that start.
            waiting_signal: true,
            wait_start: true,
            ..Capabilities::NONE
        }
    }

    /// A reports-only provider has no harness entry; generic code never
    /// asks for it ([`Capabilities::reports_only`]).
    fn harness(&self) -> &'static HarnessEntry {
        unreachable!("a reported session has no harness entry")
    }

    /// No source name: the badge's fallback text. The card shows the
    /// source name the report gave (`reportedSource`) when it has one.
    fn badge_label(&self) -> String {
        "REPORTED".to_string()
    }

    /// The sessions the reports under the data folder list now. Unit tests
    /// never read that folder.
    fn supplied_sessions(&self) -> Vec<DetectedSession> {
        supplied(crate::session::report::live_snapshot().unregistered_sessions())
    }

    /// The row the report gave, as it was read for this pass.
    fn enrich(
        &self,
        detected: DetectedSession,
        _identity: SessionIdentity,
        _ctx: &EnrichContext,
    ) -> Option<Session> {
        detected
            .payload
            .as_ref()
            .and_then(|payload| payload.get::<Session>())
            .cloned()
    }

    /// A reported row has no source file: the local index's gone sweep
    /// never decides that one is gone (M8's `source_state`).
    fn source_state(
        &self,
        _path: &Path,
        _session_id: &str,
    ) -> crate::session::local_index::SourceState {
        crate::session::local_index::SourceState::Unknown
    }

    fn conversation(
        &self,
        _home: &Path,
        _session_id: &str,
        _include_tools: bool,
        _on_progress: &mut dyn FnMut(u64, u64),
    ) -> Result<Conversation, String> {
        Err(NO_CONVERSATION.into())
    }
}

/// The detected sessions that carry `rows`, in order, each with its row as
/// the payload.
pub(crate) fn supplied(rows: Vec<Session>) -> Vec<DetectedSession> {
    rows.into_iter()
        .map(|row| {
            let detected = DetectedSession::read_only(
                SessionProvider::Reported,
                SessionSurface::Unknown,
                PathBuf::from(&row.project_path),
                row.id.clone(),
                row.session_name.clone(),
            );
            DetectedSession {
                payload: Some(ProviderPayload::new(row)),
                ..detected
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::local_index::SourceState;

    /// M8's adapter methods on a reports-only provider: a reported row is
    /// never marked gone, and resolving a reference never fails on it.
    #[test]
    fn a_reported_row_is_never_gone_and_never_fails_a_reference() {
        let tmp = tempfile::tempdir().unwrap();
        let missing = tmp.path().join("no-such-file");
        assert_eq!(
            ReportedAdapter.source_state(&missing, "src/1"),
            SourceState::Unknown
        );
        assert_eq!(
            ReportedAdapter.reference_ids_checked(tmp.path(), "src"),
            Ok(Vec::new())
        );
    }
}
