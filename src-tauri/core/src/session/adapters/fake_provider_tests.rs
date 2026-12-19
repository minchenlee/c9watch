//! The roadmap's M7 check: a provider c9watch does not ship, registered
//! with only an adapter and a registry. Every part of the contract reaches
//! it through the registry in use: detection and supplied (reported) rows,
//! cards, the conversation, History, deep search, cost, the local index
//! with two data roots, the badge label, alert rules, record health and
//! stop. A provider that is not registered is never read, and a capability
//! left off makes the generic code skip the provider.
//!
//! The provider is `SessionProvider::Fake`, a variant that exists in test
//! builds only. Its harness entry and records are synthetic, written by
//! the tests into temp dirs; nothing here is a real record.

use super::claude_code::ClaudeCodeAdapter;
use super::{Capabilities, DataSource, Detection, ProviderAdapter, Registry};
use crate::harness::HarnessEntry;
use crate::session::alerts::AlertRule;
use crate::session::conversation::Conversation;
use crate::session::cost::SessionCostRecord;
use crate::session::enrichment::{
    base_session, detect_providers_with, enrich_detected_sessions_with, EnrichContext,
    ProviderDetectors, Session,
};
use crate::session::history::{DeepSearchHit, HistoryEntry, SearchQuery};
use crate::session::local_index::import::{entry, IndexPass};
use crate::session::local_index::{LocalIndex, SessionMetaInput, SourceRef};
use crate::session::owners::ProviderSourceOwners;
use crate::session::source::{
    DetectedSession, DetectionDiagnostics, ProviderFilter, ProviderPayload, SessionIdentity,
    SessionProvider, SessionSurface,
};
use crate::session::SessionStatus;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

const FAKE: SessionProvider = SessionProvider::Fake;
const LIVE_ID: &str = "fake-live-1";
const REPORTED_ID: &str = "fake-reported-1";

/// What the fake detector keeps for its card: the payload slot, not a
/// `fake_summary` field on `DetectedSession`.
#[derive(Debug)]
struct FakeSummary {
    prompt: String,
}

/// The synthetic harness entry: two data roots, one record file pattern.
static FAKE_HARNESS: LazyLock<HarnessEntry> = LazyLock::new(|| {
    serde_json::from_value(serde_json::json!({
        "provider": "fake",
        "label": "Fake",
        "shortLabel": "FK",
        "color": { "text": "#ffffff", "fill": "#999999" },
        "corpusDir": null,
        "support": "preview",
        "verifiedVersion": "",
        "verifiedLine": "exact",
        "verifiedLineReason": "synthetic",
        "binaries": [],
        "versionProbe": false,
        "recordVersion": null,
        "dataRoot": [".fake/a", ".fake/b"],
        "recordFiles": "*.jsonl",
        "knownRecordTypes": ["prompt", "usage"]
    }))
    .unwrap()
});

/// Everything the fake can do. `stop` and `error_marker` on, so the
/// generic checks for them have something to find; `record_times` off.
const FULL: Capabilities = Capabilities {
    data_sources: &[DataSource::Files, DataSource::Files],
    detection: true,
    conversation: true,
    history: true,
    cost: true,
    stop: true,
    error_marker: true,
    ..Capabilities::NONE
};

/// A provider that is only reported to c9watch: no detection, no files.
const REPORTS_ONLY: Capabilities = Capabilities {
    data_sources: &[DataSource::Reports],
    ..Capabilities::NONE
};

/// One adapter type; each static declares different capabilities, so a
/// method that is implemented but whose capability is off can be checked.
struct FakeAdapter {
    caps: Capabilities,
}

static FAKE_FULL: FakeAdapter = FakeAdapter { caps: FULL };
static FAKE_REPORTS: FakeAdapter = FakeAdapter { caps: REPORTS_ONLY };
/// The full fake with History and Cost turned off.
static FAKE_NO_HISTORY: FakeAdapter = FakeAdapter {
    caps: Capabilities {
        history: false,
        cost: false,
        ..FULL
    },
};
static CLAUDE: ClaudeCodeAdapter = ClaudeCodeAdapter;

static FULL_REGISTRY: LazyLock<Registry> =
    LazyLock::new(|| Registry::new(vec![&CLAUDE, &FAKE_FULL]));
static REPORTS_REGISTRY: LazyLock<Registry> =
    LazyLock::new(|| Registry::new(vec![&CLAUDE, &FAKE_REPORTS]));
static NO_HISTORY_REGISTRY: LazyLock<Registry> =
    LazyLock::new(|| Registry::new(vec![&CLAUDE, &FAKE_NO_HISTORY]));
static CLAUDE_ONLY: LazyLock<Registry> = LazyLock::new(|| Registry::new(vec![&CLAUDE]));

/// The detected session: pid 7, with its payload.
fn live_session() -> DetectedSession {
    let mut session = DetectedSession::with_legacy_defaults(
        7,
        PathBuf::from("/tmp"),
        PathBuf::from("/tmp/fake-project"),
        Some(LIVE_ID.to_string()),
        "fake-project".to_string(),
    );
    session.provider = FAKE;
    session.payload = Some(ProviderPayload::new(FakeSummary {
        prompt: "from the payload".to_string(),
    }));
    session
}

/// The fake's record files under both roots, as (id, path).
fn record_files(adapter: &dyn ProviderAdapter, home: &Path) -> Vec<(String, PathBuf)> {
    let roots = crate::harness::record_roots(adapter.harness(), home, None);
    let mut files: Vec<(String, PathBuf)> =
        crate::harness::record_files_under(adapter.harness(), &roots, 100)
            .into_iter()
            .filter_map(|path| {
                let id = path.file_stem()?.to_str()?.to_string();
                Some((id, path))
            })
            .collect();
    files.sort();
    files
}

fn line_of(path: &Path, kind: &str) -> Option<serde_json::Value> {
    std::fs::read_to_string(path)
        .ok()?
        .lines()
        .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
        .find(|v| v["type"] == kind)
}

impl ProviderAdapter for FakeAdapter {
    fn provider(&self) -> SessionProvider {
        FAKE
    }

    fn capabilities(&self) -> Capabilities {
        self.caps
    }

    fn harness(&self) -> &'static HarnessEntry {
        &FAKE_HARNESS
    }

    fn detect_polled(&self, _owners: &ProviderSourceOwners) -> Option<Detection> {
        Some(Detection::sessions_only(vec![live_session()]))
    }

    fn supplied_sessions(&self) -> Vec<DetectedSession> {
        vec![DetectedSession::read_only(
            FAKE,
            SessionSurface::Unknown,
            PathBuf::from("/tmp/reported"),
            REPORTED_ID.to_string(),
            "reported".to_string(),
        )]
    }

    fn enrich(
        &self,
        detected: DetectedSession,
        identity: SessionIdentity,
        ctx: &EnrichContext,
    ) -> Option<Session> {
        // No c9watch titles for this provider: never read.
        assert_eq!(ctx.custom_name(FAKE, &identity.session_id), None);
        let prompt = detected
            .payload
            .as_ref()
            .and_then(|p| p.get::<FakeSummary>())
            .map_or_else(|| "reported".to_string(), |s| s.prompt.clone());
        Some(Session {
            first_prompt: prompt,
            status: SessionStatus::WaitingForInput,
            ..base_session(detected, identity)
        })
    }

    fn conversation(
        &self,
        _home: &Path,
        session_id: &str,
        _include_tools: bool,
        _on_progress: &mut dyn FnMut(u64, u64),
    ) -> Result<Conversation, String> {
        if session_id != LIVE_ID {
            return Err(format!("no fake session {session_id}"));
        }
        Ok(Conversation {
            session_id: session_id.to_string(),
            provider: self.provider(),
            messages: Vec::new(),
        })
    }

    fn history(&self, home: &Path) -> Result<Vec<HistoryEntry>, String> {
        Ok(record_files(self, home)
            .into_iter()
            .map(|(id, path)| {
                let prompt = line_of(&path, "prompt").unwrap_or_default();
                HistoryEntry {
                    session_id: id,
                    repo_root: None,
                    worktree: None,
                    tree: None,
                    display: prompt["text"].as_str().unwrap_or_default().to_string(),
                    timestamp: prompt["ts"].as_u64().unwrap_or_default(),
                    project: "/tmp/fake-project".to_string(),
                    project_name: "fake-project".to_string(),
                    custom_title: None,
                    codex_title: None,
                    cursor_title: None,
                    ai_title: None,
                    provider: FAKE.as_key().to_string(),
                    surface: None,
                    agent_kind: None,
                    source_gone: false,
                }
            })
            .collect())
    }

    fn search(&self, home: &Path, query: &SearchQuery<'_>) -> Result<Vec<DeepSearchHit>, String> {
        Ok(record_files(self, home)
            .into_iter()
            .filter(|(_, path)| {
                std::fs::read_to_string(path).is_ok_and(|text| text.contains(query.norm))
            })
            .map(|(id, _)| DeepSearchHit {
                session_id: id,
                snippet: query.raw.to_string(),
                project_path: None,
                modified: None,
                provider: FAKE.as_key().to_string(),
                surface: None,
                agent_kind: "root".to_string(),
            })
            .collect())
    }

    fn cost_records(
        &self,
        home: &Path,
        _cost_cache: &Path,
    ) -> Result<Vec<SessionCostRecord>, String> {
        Ok(record_files(self, home)
            .into_iter()
            .filter_map(|(id, path)| {
                let usage = line_of(&path, "usage")?;
                Some(SessionCostRecord {
                    session_id: id,
                    repo_root: None,
                    worktree: None,
                    project: "/tmp/fake-project".to_string(),
                    project_name: "fake-project".to_string(),
                    model: "fake-model".to_string(),
                    provider: FAKE.as_key().to_string(),
                    surface: None,
                    agent_kind: None,
                    cost: usage["cost"].as_f64().unwrap_or_default(),
                    cost_available: true,
                    input_tokens: 10,
                    cached_input_tokens: 0,
                    output_tokens: 5,
                    reasoning_output_tokens: 0,
                    total_tokens: 15,
                    timestamp: "2026-01-01T00:00:00Z".to_string(),
                    date: "2026-01-01".to_string(),
                    session_name: String::new(),
                    source_gone: false,
                })
            })
            .collect())
    }

    fn index_sessions(&self, home: &Path, pass: &mut IndexPass<'_>) {
        let history = self.history(home).unwrap_or_default();
        let paths = record_files(self, home);
        for row in history {
            let Some(mut meta) = SessionMetaInput::from_history_entry(&row) else {
                continue;
            };
            meta.source = paths
                .iter()
                .find(|(id, _)| *id == row.session_id)
                .and_then(|(_, path)| SourceRef::stat(path));
            entry(pass.found, meta.identity.clone()).merge(meta);
        }
    }
}

/// Records which providers were asked; the fake one finds its live session.
#[derive(Default)]
struct Recording {
    asked: Vec<SessionProvider>,
}

impl ProviderDetectors for Recording {
    fn detect(&mut self, provider: SessionProvider) -> Result<Detection, String> {
        self.asked.push(provider);
        if provider != FAKE {
            return Ok(Detection::default());
        }
        Ok((vec![live_session()], DetectionDiagnostics::default()).into())
    }
}

/// `home` with one fake record file under each data root.
fn fake_home() -> tempfile::TempDir {
    let home = tempfile::tempdir().unwrap();
    for (root, id, text, ts, cost) in [
        (
            ".fake/a",
            "fake-a",
            "alpha prompt",
            1_767_225_600_000u64,
            0.25,
        ),
        (
            ".fake/b",
            "fake-b",
            "beta prompt",
            1_767_225_700_000u64,
            0.5,
        ),
    ] {
        let dir = home.path().join(root);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join(format!("{id}.jsonl")),
            format!(
                "{}\n{}\n",
                serde_json::json!({"type": "prompt", "text": text, "ts": ts}),
                serde_json::json!({"type": "usage", "cost": cost}),
            ),
        )
        .unwrap();
    }
    home
}

fn only_claude_and_fake() -> ProviderFilter {
    ProviderFilter::only([SessionProvider::ClaudeCode, FAKE])
}

#[test]
fn a_registered_fake_provider_is_detected_carded_and_read() {
    let registry: &Registry = &FULL_REGISTRY;
    let home = tempfile::tempdir().unwrap();

    // Detection asks the registered providers only, in registry order. The
    // supplied row comes with the detected one.
    let mut detectors = Recording::default();
    let (detected, diagnostics) = detect_providers_with(
        registry,
        only_claude_and_fake(),
        &mut detectors,
        Some(home.path()),
    )
    .unwrap();
    assert_eq!(detectors.asked, [SessionProvider::ClaudeCode, FAKE]);
    assert_eq!(detected.len(), 2);

    // The cards are the fake adapter's, read from its payload.
    let (sessions, _) = enrich_detected_sessions_with(registry, detected, diagnostics).unwrap();
    let mut cards: Vec<(&str, &str)> = sessions
        .iter()
        .map(|s| (s.id.as_str(), s.first_prompt.as_str()))
        .collect();
    cards.sort();
    assert_eq!(
        cards,
        [(LIVE_ID, "from the payload"), (REPORTED_ID, "reported")]
    );
    assert!(sessions
        .iter()
        .all(|s| s.status == SessionStatus::WaitingForInput));

    // A conversation without a provider is found by probing the registry;
    // Claude Code has no such transcript under this home.
    let mut progress = |_: u64, _: u64| {};
    let conversation = registry
        .conversation(home.path(), LIVE_ID, None, false, &mut progress)
        .unwrap();
    assert_eq!(conversation.provider, FAKE);

    // Left out of the filter, the fake is neither detected nor asked for
    // supplied rows.
    let mut detectors = Recording::default();
    let (detected, _) = detect_providers_with(
        registry,
        ProviderFilter::only([SessionProvider::ClaudeCode]),
        &mut detectors,
        Some(home.path()),
    )
    .unwrap();
    assert_eq!(detectors.asked, [SessionProvider::ClaudeCode]);
    assert!(detected.is_empty());
}

/// `Reports` with no detection: the generic list path still shows the
/// supplied rows as cards, and the detector is never asked.
#[test]
fn a_reported_provider_without_detection_gets_cards() {
    let registry: &Registry = &REPORTS_REGISTRY;
    let home = tempfile::tempdir().unwrap();
    let mut detectors = Recording::default();
    let (detected, diagnostics) = detect_providers_with(
        registry,
        only_claude_and_fake(),
        &mut detectors,
        Some(home.path()),
    )
    .unwrap();
    assert_eq!(detectors.asked, [SessionProvider::ClaudeCode]);
    let (sessions, _) = enrich_detected_sessions_with(registry, detected, diagnostics).unwrap();
    assert_eq!(sessions.len(), 1);
    assert_eq!(sessions[0].id, REPORTED_ID);
    assert_eq!(sessions[0].pid, 0);
    assert!(!sessions[0].can_stop);
}

/// The app's poll (`DetectorState`) asks the registry in use: the fake's
/// polled detection and its supplied row are merged after the primary.
#[test]
fn the_poll_reads_the_registry_in_use() {
    use crate::session::SessionSource;
    use crate::session::{BackendMode, DetectorState};
    struct Empty;
    impl SessionSource for Empty {
        fn detect(
            &mut self,
        ) -> Result<
            (Vec<DetectedSession>, DetectionDiagnostics),
            crate::session::source::SessionDetectorError,
        > {
            Ok((Vec::new(), DetectionDiagnostics::default()))
        }
        fn backend_name(&self) -> &'static str {
            "cli"
        }
    }
    let mut state = DetectorState::for_test(Box::new(Empty), BackendMode::Auto)
        .with_registry(&REPORTS_REGISTRY);
    let (sessions, _) = state.detect().unwrap();
    let ids: Vec<_> = sessions
        .iter()
        .filter_map(|s| s.session_id.clone())
        .collect();
    assert_eq!(ids, [REPORTED_ID]);

    let mut state =
        DetectorState::for_test(Box::new(Empty), BackendMode::Auto).with_registry(&FULL_REGISTRY);
    let (sessions, _) = state.detect().unwrap();
    let ids: Vec<_> = sessions
        .iter()
        .filter_map(|s| s.session_id.clone())
        .collect();
    assert_eq!(ids, [LIVE_ID, REPORTED_ID]);
    assert!(state.failed_providers().is_empty());
}

/// History, deep search and cost read both data roots through the
/// adapter; with the capability off the same adapter is not asked.
#[test]
fn history_search_and_cost_go_through_the_adapter() {
    let home = fake_home();
    let cache = home.path().join("cost-cache.json");

    let history = crate::session::history::get_history_with(&FULL_REGISTRY, home.path()).unwrap();
    let ids: Vec<&str> = history.iter().map(|h| h.session_id.as_str()).collect();
    // Newest first, one session per data root.
    assert_eq!(ids, ["fake-b", "fake-a"]);

    let hits = crate::session::history::deep_search_with(
        &FULL_REGISTRY,
        home.path(),
        "beta",
        false,
        false,
    )
    .unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].session_id, "fake-b");
    assert_eq!(hits[0].provider, "fake");

    let costs =
        crate::session::cost::session_records_with(&FULL_REGISTRY, home.path(), &cache).unwrap();
    let mut by_id: Vec<(String, f64)> = costs
        .iter()
        .map(|c| (c.session_id.clone(), c.cost))
        .collect();
    by_id.sort_by(|a, b| a.0.cmp(&b.0));
    assert_eq!(
        by_id,
        [("fake-a".to_string(), 0.25), ("fake-b".to_string(), 0.5)]
    );

    // History and cost off: the generic code skips the provider.
    let registry: &Registry = &NO_HISTORY_REGISTRY;
    assert!(
        crate::session::history::get_history_with(registry, home.path())
            .unwrap()
            .is_empty()
    );
    assert!(
        crate::session::history::deep_search_with(registry, home.path(), "beta", false, false)
            .unwrap()
            .is_empty()
    );
    assert!(
        crate::session::cost::session_records_with(registry, home.path(), &cache)
            .unwrap()
            .is_empty()
    );
}

/// The local index imports the fake's sessions from both data roots, with
/// their cost, and marks one gone when its file under the second root goes.
#[test]
fn the_local_index_imports_from_two_data_roots() {
    use crate::session::local_index::import::import_metadata_with;
    let home = fake_home();
    let tmp = tempfile::tempdir().unwrap();
    let cache = tmp.path().join("cost-cache.json");
    let mut index =
        LocalIndex::open(&crate::session::local_index::index_path_in(tmp.path())).unwrap();
    const NOW: i64 = 1_767_312_000_000;

    import_metadata_with(&FULL_REGISTRY, home.path(), &cache, &mut index, NOW).unwrap();
    let rows = index.list_sessions().unwrap();
    let mut fake: Vec<_> = rows
        .iter()
        .filter(|r| r.identity.provider == FAKE)
        .map(|r| {
            (
                r.identity.session_id.clone(),
                r.source.as_ref().map(|s| s.path.clone()),
            )
        })
        .collect();
    fake.sort();
    let path = |root: &str, id: &str| {
        Some(
            home.path()
                .join(root)
                .join(format!("{id}.jsonl"))
                .display()
                .to_string(),
        )
    };
    assert_eq!(
        fake,
        [
            ("fake-a".to_string(), path(".fake/a", "fake-a")),
            ("fake-b".to_string(), path(".fake/b", "fake-b")),
        ]
    );
    let days = index
        .cost_days_for(&[SessionIdentity::new(FAKE, "fake-b")])
        .unwrap();
    assert_eq!(days.len(), 1);

    // The second root's file goes: that session's source is gone.
    std::fs::remove_file(home.path().join(".fake/b/fake-b.jsonl")).unwrap();
    let report =
        import_metadata_with(&FULL_REGISTRY, home.path(), &cache, &mut index, NOW + 1).unwrap();
    assert_eq!(report.marked_gone, 1);
    let gone: Vec<_> = index
        .list_gone_sessions()
        .unwrap()
        .into_iter()
        .map(|r| r.identity.session_id)
        .collect();
    assert_eq!(gone, ["fake-b"]);
}

/// The badge text (frontend, macOS widget) comes from the harness label.
#[test]
fn the_badge_label_comes_from_the_harness_entry() {
    assert_eq!(FAKE_FULL.badge_label(), "FAKE");
    assert_eq!(FAKE_FULL.harness().label, FAKE.label());
}

/// Alert rules, stop and record health read the registry in use.
#[test]
fn alert_rules_stop_and_record_health_use_the_registry_in_use() {
    let registry: &Registry = &FULL_REGISTRY;
    assert!(AlertRule::Cost.supports_in(registry, FAKE));
    assert!(AlertRule::Error.supports_in(registry, FAKE));
    assert!(!AlertRule::Stalled.supports_in(registry, FAKE));
    assert!(!AlertRule::Waiting.supports_in(registry, FAKE));
    for rule in AlertRule::ALL {
        assert!(!rule.supports_in(&CLAUDE_ONLY, FAKE), "{rule:?}");
        assert!(!rule.supports_in(&REPORTS_REGISTRY, FAKE), "{rule:?}");
    }

    // Stop: the capability, a session that allows it, and a process.
    assert!(crate::actions::is_stoppable_in(registry, &live_session()));
    let reported = FAKE_FULL.supplied_sessions().remove(0);
    assert!(!crate::actions::is_stoppable_in(registry, &reported));
    assert!(!crate::actions::is_stoppable_in(
        &REPORTS_REGISTRY,
        &live_session()
    ));
    assert!(!crate::actions::is_stoppable_in(
        &CLAUDE_ONLY,
        &live_session()
    ));

    // Record health: the fake's known record types, from its harness entry.
    let mut file = tempfile::tempfile().unwrap();
    use std::io::{Seek, Write};
    writeln!(file, r#"{{"type":"prompt"}}"#).unwrap();
    writeln!(file, r#"{{"type":"mystery"}}"#).unwrap();
    writeln!(file, "not json").unwrap();
    writeln!(file, r#"{{"type":"usage"}}"#).unwrap();
    file.rewind().unwrap();
    let health = crate::session::record_health::scan_tail_with(&FAKE_FULL, file, 1 << 20).unwrap();
    assert_eq!(health.records, 4);
    assert_eq!(health.unreadable_records, 1);
    assert_eq!(
        health.unknown_types.into_iter().collect::<Vec<_>>(),
        [("mystery".to_string(), 1)]
    );
    // The default: a line that is not JSON makes the status uncertain
    // until a record that is understood follows. The fake reads no status,
    // so the last record does not clear it.
    assert!(health.uncertain.is_some());
}

/// Unreadable sources come from the adapter's harness entry: with two
/// roots, one that is a file is unreadable.
#[test]
fn unreadable_sources_read_the_adapters_harness_entries() {
    let home = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(home.path().join(".fake")).unwrap();
    std::fs::write(home.path().join(".fake/b"), "").unwrap();
    let out = crate::harness::unreadable_sources_with(
        &FULL_REGISTRY,
        only_claude_and_fake(),
        Some(home.path()),
        Vec::new(),
    );
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].provider, FAKE);
    assert_eq!(out[0].reason, "~/.fake/b is not a folder.");
}

#[test]
fn capabilities_left_off_fall_back_to_the_defaults() {
    let registry: &Registry = &FULL_REGISTRY;
    let fake = registry.get(FAKE);
    let home = tempfile::tempdir().unwrap();
    assert!(fake.activity(home.path(), LIVE_ID).is_err());
    assert!(fake.activity_session_ids(home.path(), "").is_empty());
    assert!(fake.tasks(LIVE_ID).unwrap().is_empty());
    assert!(fake.subagent_calls(&Default::default()).is_empty());
    assert_eq!(registry.primary().provider(), SessionProvider::ClaudeCode);
    assert_eq!(
        registry.providers_with(|c| c.conversation),
        [SessionProvider::ClaudeCode, FAKE]
    );
    assert_eq!(
        registry.providers_with(|c| c.stop),
        [SessionProvider::ClaudeCode, FAKE]
    );
}
