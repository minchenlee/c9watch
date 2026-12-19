//! Process-wide owners for provider-specific transcript sources.
//!
//! A source contains incremental parsing state, so creating one per caller
//! silently turns every poll/request into a cold parse.  The GUI detector and
//! the CLI/Web enrichment path therefore share these owners.  Provider
//! discovery and parsing remain separate; only the lifecycle of the mutable
//! source is shared.

use super::codex::CodexSessionSource;
use super::cursor::CursorSessionSource;
use super::opencode_db::OpencodeDbSource;
use super::pi::PiSessionSource;
use super::source::{DetectedSession, DetectionDiagnostics, SessionDetectorError, SessionSource};
use std::sync::{Arc, LazyLock, Mutex};

type SharedSource<T> = Arc<Mutex<Option<T>>>;

#[derive(Clone)]
pub struct ProviderSourceOwners {
    pub(crate) codex: SharedSource<CodexSessionSource>,
    pub(crate) cursor: SharedSource<CursorSessionSource>,
    pub(crate) pi: SharedSource<PiSessionSource>,
    /// oh-my-pi: Pi's reader on `~/.omp/agent/sessions`.
    pub(crate) omp: SharedSource<PiSessionSource>,
    /// OpenCode's database reader (M8), used when no server is configured.
    pub(crate) opencode_db: SharedSource<OpencodeDbSource>,
    initialize_defaults: bool,
}

impl ProviderSourceOwners {
    fn new() -> Self {
        Self {
            codex: Arc::new(Mutex::new(None)),
            cursor: Arc::new(Mutex::new(None)),
            pi: Arc::new(Mutex::new(None)),
            omp: Arc::new(Mutex::new(None)),
            opencode_db: Arc::new(Mutex::new(None)),
            initialize_defaults: true,
        }
    }

    fn with_source<T, R>(
        &self,
        slot: &SharedSource<T>,
        init: fn() -> Result<T, SessionDetectorError>,
        read: impl FnOnce(&mut T) -> R,
    ) -> Option<R> {
        let mut source = slot.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if source.is_none() && self.initialize_defaults {
            *source = init().ok();
        }
        source.as_mut().map(read)
    }

    pub(crate) fn detect_codex(&self) -> Option<(Vec<DetectedSession>, DetectionDiagnostics)> {
        self.with_source(&self.codex, CodexSessionSource::new, SessionSource::detect)?
            .ok()
    }

    pub(crate) fn detect_cursor(&self) -> Option<(Vec<DetectedSession>, DetectionDiagnostics)> {
        self.with_source(
            &self.cursor,
            CursorSessionSource::new,
            SessionSource::detect,
        )?
        .ok()
    }

    pub(crate) fn detect_pi(&self) -> Option<(Vec<DetectedSession>, DetectionDiagnostics)> {
        self.with_source(&self.pi, PiSessionSource::new, SessionSource::detect)?
            .ok()
    }

    pub(crate) fn detect_omp(&self) -> Option<(Vec<DetectedSession>, DetectionDiagnostics)> {
        self.with_source(&self.omp, PiSessionSource::new_omp, SessionSource::detect)?
            .ok()
    }

    /// Like `with_source(.., SessionSource::detect)`, but a source that
    /// cannot start or detect is an `Err` with the reason (M2 case (c)).
    /// Without a source (test owners) it is an empty success.
    fn detect_checked<T: SessionSource>(
        &self,
        slot: &SharedSource<T>,
        init: fn() -> Result<T, SessionDetectorError>,
    ) -> Result<(Vec<DetectedSession>, DetectionDiagnostics), String> {
        let mut source = slot.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if source.is_none() && self.initialize_defaults {
            *source = Some(init().map_err(|e| e.to_string())?);
        }
        match source.as_mut() {
            Some(source) => source.detect().map_err(|e| e.to_string()),
            None => Ok((Vec::new(), DetectionDiagnostics::default())),
        }
    }

    pub(crate) fn detect_codex_checked(
        &self,
    ) -> Result<(Vec<DetectedSession>, DetectionDiagnostics), String> {
        self.detect_checked(&self.codex, CodexSessionSource::new)
    }

    pub(crate) fn detect_cursor_checked(
        &self,
    ) -> Result<(Vec<DetectedSession>, DetectionDiagnostics), String> {
        self.detect_checked(&self.cursor, CursorSessionSource::new)
    }

    pub(crate) fn detect_pi_checked(
        &self,
    ) -> Result<(Vec<DetectedSession>, DetectionDiagnostics), String> {
        self.detect_checked(&self.pi, PiSessionSource::new)
    }

    pub(crate) fn detect_omp_checked(
        &self,
    ) -> Result<(Vec<DetectedSession>, DetectionDiagnostics), String> {
        self.detect_checked(&self.omp, PiSessionSource::new_omp)
    }

    /// One pass of OpenCode's database reader. An `Err` is the reason the
    /// database could not be read (M2 case (c)). Without a source (test
    /// owners) it is an empty success.
    pub(crate) fn detect_opencode_db(&self) -> Result<Vec<DetectedSession>, String> {
        self.with_source(
            &self.opencode_db,
            OpencodeDbSource::new,
            OpencodeDbSource::detect,
        )
        .unwrap_or_else(|| Ok(Vec::new()))
    }

    /// One pass of the database reader for the app's poll: a pass that
    /// cannot read the database keeps the last sessions, marked stale
    /// ([`OpencodeDbSource::poll`]).
    pub(crate) fn poll_opencode_db(&self) -> Vec<DetectedSession> {
        self.with_source(
            &self.opencode_db,
            OpencodeDbSource::new,
            OpencodeDbSource::poll,
        )
        .unwrap_or_default()
    }

    /// Why the database reader's last pass could not read the database.
    pub(crate) fn opencode_db_error(&self) -> Option<String> {
        let source = self
            .opencode_db
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        source.as_ref().and_then(OpencodeDbSource::last_error)
    }

    pub(crate) fn detect_opencode(&self) -> Vec<DetectedSession> {
        if !self.initialize_defaults {
            return Vec::new();
        }
        super::opencode::detect()
    }

    pub(crate) fn has_non_claude_session(&self, session_id: &str) -> bool {
        self.detect_opencode().iter().any(|s| {
            s.session_id
                .as_deref()
                .is_some_and(|id| super::opencode::matches_session_reference(id, session_id))
        }) || self
            .with_source(&self.pi, PiSessionSource::new, |source| {
                source.contains_session_id(session_id)
            })
            .unwrap_or(false)
            || self
                .with_source(&self.codex, CodexSessionSource::new, |source| {
                    source.contains_session_id(session_id)
                })
                .unwrap_or(false)
            || self
                .with_source(&self.cursor, CursorSessionSource::new, |source| {
                    source.contains_session_id(session_id)
                })
                .unwrap_or(false)
            || self.other_provider_has_session(session_id)
    }

    /// The providers with no source here (a provider whose adapter keeps
    /// its state in its own file, or none) answer through the adapter's
    /// `reference_ids`, so a new one is in the rename guard with no edit.
    /// The four above keep their own sources' answer.
    fn other_provider_has_session(&self, session_id: &str) -> bool {
        if !self.initialize_defaults {
            return false;
        }
        dirs::home_dir().is_some_and(|home| other_provider_has_session_under(&home, session_id))
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn from_test_sources(
        codex: Option<CodexSessionSource>,
        cursor: Option<CursorSessionSource>,
        pi: Option<PiSessionSource>,
    ) -> Self {
        Self {
            codex: Arc::new(Mutex::new(codex)),
            cursor: Arc::new(Mutex::new(cursor)),
            pi: Arc::new(Mutex::new(pi)),
            omp: Arc::new(Mutex::new(None)),
            opencode_db: Arc::new(Mutex::new(None)),
            initialize_defaults: false,
        }
    }

    /// Tests: read OpenCode from `source` instead of finding nothing.
    #[cfg(test)]
    pub(crate) fn with_opencode_db(self, source: OpencodeDbSource) -> Self {
        *self
            .opencode_db
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(source);
        self
    }
}

/// Whether a provider with no source in [`ProviderSourceOwners`] (and not
/// the primary one) has a session whose whole id is `session_id` under
/// `home`, by its adapter's `reference_ids`.
pub(crate) fn other_provider_has_session_under(home: &std::path::Path, session_id: &str) -> bool {
    use super::source::SessionProvider as P;
    if session_id.is_empty() {
        return false;
    }
    super::adapters::registry().adapters().any(|adapter| {
        let caps = adapter.capabilities();
        // A reports-only provider keeps no files under `home`.
        !caps.primary
            && !caps.reports_only()
            && !matches!(
                adapter.provider(),
                P::Codex | P::Cursor | P::Pi | P::Opencode
            )
            && adapter
                .reference_ids(home, session_id)
                .iter()
                .any(|id| id == session_id)
    })
}

static GLOBAL_PROVIDER_SOURCE_OWNERS: LazyLock<ProviderSourceOwners> =
    LazyLock::new(ProviderSourceOwners::new);

pub fn global_provider_source_owners() -> ProviderSourceOwners {
    GLOBAL_PROVIDER_SOURCE_OWNERS.clone()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[test]
    fn cloned_owners_share_each_provider_source() {
        let owners = ProviderSourceOwners::new();
        let clone = owners.clone();

        assert!(Arc::ptr_eq(&owners.codex, &clone.codex));
        assert!(Arc::ptr_eq(&owners.cursor, &clone.cursor));
        assert!(Arc::ptr_eq(&owners.pi, &clone.pi));
    }

    #[test]
    fn global_owner_clones_share_each_provider_source() {
        let detector_owner = global_provider_source_owners();
        let enrichment_owner = global_provider_source_owners();

        assert!(Arc::ptr_eq(&detector_owner.codex, &enrichment_owner.codex));
        assert!(Arc::ptr_eq(
            &detector_owner.cursor,
            &enrichment_owner.cursor
        ));
        assert!(Arc::ptr_eq(&detector_owner.pi, &enrichment_owner.pi));
    }

    #[test]
    fn independent_test_owners_do_not_share_state() {
        let left = ProviderSourceOwners::new();
        let right = ProviderSourceOwners::new();

        assert!(!Arc::ptr_eq(&left.codex, &right.codex));
        assert!(!Arc::ptr_eq(&left.cursor, &right.cursor));
        assert!(!Arc::ptr_eq(&left.pi, &right.pi));
    }

    #[test]
    fn test_owners_without_sources_do_not_initialize_production_roots() {
        let owners = ProviderSourceOwners::from_test_sources(None, None, None);

        assert!(owners.detect_codex().is_none());
        assert!(owners.detect_cursor().is_none());
        assert!(owners.detect_pi().is_none());
        assert!(owners.codex.lock().unwrap().is_none());
        assert!(owners.cursor.lock().unwrap().is_none());
        assert!(owners.pi.lock().unwrap().is_none());
    }

    #[test]
    fn shared_cursor_owner_detects_a_synthetic_fixture() {
        const SESSION_ID: &str = "aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa";
        let temp = tempfile::tempdir().unwrap();
        let transcript_dir = temp
            .path()
            .join("demo-project")
            .join("agent-transcripts")
            .join(SESSION_ID);
        std::fs::create_dir_all(&transcript_dir).unwrap();
        std::fs::write(
            transcript_dir.join(format!("{SESSION_ID}.jsonl")),
            r#"{"role":"user","message":{"content":[{"type":"text","text":"<user_query>shared owner fixture</user_query>"}]}}
"#,
        )
        .unwrap();

        let owners = ProviderSourceOwners::from_test_sources(
            None,
            Some(CursorSessionSource::at_root(temp.path().to_path_buf())),
            None,
        );
        let first = owners.detect_cursor().unwrap().0;
        let parses_after_first = owners
            .cursor
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .parse_count_for_test();
        let second = owners.clone().detect_cursor().unwrap().0;
        let parses_after_second = owners
            .cursor
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .parse_count_for_test();

        assert_eq!(first.len(), 1);
        assert_eq!(second.len(), 1);
        assert_eq!(parses_after_first, parses_after_second);
        assert_eq!(first[0].session_id, Some(SESSION_ID.to_string()));
        assert_eq!(second[0].session_id, Some(SESSION_ID.to_string()));
        assert!(owners.has_non_claude_session(SESSION_ID));
        assert!(!owners.has_non_claude_session("missing-cursor-session"));
    }

    #[test]
    fn shared_codex_owner_detects_a_synthetic_fixture() {
        const SESSION_ID: &str = "bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbbb";
        let temp = tempfile::tempdir().unwrap();
        let now = chrono::Local::now();
        let day = temp.path().join(now.format("%Y/%m/%d").to_string());
        std::fs::create_dir_all(&day).unwrap();
        let path = day.join(format!("rollout-synthetic-{SESSION_ID}.jsonl"));
        let event = |event_type: &str, payload: serde_json::Value| {
            serde_json::json!({
                "timestamp": now.to_rfc3339(),
                "type": event_type,
                "payload": payload,
            })
            .to_string()
        };
        std::fs::write(
            &path,
            format!(
                "{}\n{}\n",
                event(
                    "session_meta",
                    serde_json::json!({
                        "id": SESSION_ID,
                        "cwd": "/tmp/synthetic-codex",
                        "source": "cli",
                        "originator": "codex-tui"
                    })
                ),
                event("event_msg", serde_json::json!({"type": "task_started"}))
            ),
        )
        .unwrap();

        let owners = ProviderSourceOwners::from_test_sources(
            Some(CodexSessionSource::at_root(temp.path().to_path_buf())),
            None,
            None,
        );
        let first = owners.detect_codex().unwrap().0;
        let parses_after_first = owners
            .codex
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .parse_count_for_test();
        let second = owners.clone().detect_codex().unwrap().0;
        let parses_after_second = owners
            .codex
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .parse_count_for_test();

        assert_eq!(first.len(), 1);
        assert_eq!(second.len(), 1);
        assert_eq!(parses_after_first, parses_after_second);
        assert_eq!(first[0].session_id, Some(SESSION_ID.to_string()));
        assert_eq!(second[0].session_id, Some(SESSION_ID.to_string()));
        assert!(owners.has_non_claude_session(SESSION_ID));
        assert!(!owners.has_non_claude_session("missing-codex-session"));
    }

    #[test]
    fn shared_pi_owner_detects_a_synthetic_fixture() {
        const SESSION_ID: &str = "cccccccc-cccc-cccc-cccc-cccccccccccc";
        let temp = tempfile::tempdir().unwrap();
        let cwd_dir = temp.path().join("encoded-cwd");
        std::fs::create_dir_all(&cwd_dir).unwrap();
        std::fs::write(
            cwd_dir.join(format!("2026-09-03T00-00-00-000Z_{SESSION_ID}.jsonl")),
            format!(
                concat!(
                    r#"{{"type":"session","session":{{"id":"{id}","timestamp":1756857600000,"cwd":"/tmp/synthetic-pi"}}}}"#,
                    "\n",
                    r#"{{"type":"message","message":{{"role":"user","content":[{{"type":"text","text":"shared owner fixture"}}]}}}}"#,
                    "\n",
                ),
                id = SESSION_ID,
            ),
        )
        .unwrap();

        let owners = ProviderSourceOwners::from_test_sources(
            None,
            None,
            Some(crate::session::pi::PiSessionSource::at_root(
                temp.path().to_path_buf(),
            )),
        );
        let sessions = owners.detect_pi().unwrap().0;
        assert_eq!(sessions.len(), 1);
        assert_eq!(sessions[0].session_id, Some(SESSION_ID.to_string()));
        assert_eq!(sessions[0].provider, crate::session::SessionProvider::Pi);
        assert!(owners.has_non_claude_session(SESSION_ID));
        assert!(!owners.has_non_claude_session("missing-pi-session"));
    }
}
