//! The roadmap's M7 check: a provider c9watch does not ship, registered
//! with only an adapter and a registry. Detection, cards and conversations
//! reach it through the registry, and a provider that is not registered is
//! never read.
//!
//! `SessionProvider` is a closed enum, so the fake borrows the `Pi` slot;
//! a real new provider adds its variant in `session/source.rs` (see
//! `docs/adding-a-provider.md`). Nothing of Pi's own adapter runs here.

use super::claude_code::ClaudeCodeAdapter;
use super::{Capabilities, DataSource, Detection, ProviderAdapter, Registry};
use crate::session::conversation::Conversation;
use crate::session::enrichment::{
    base_session, detect_providers_with, enrich_detected_sessions_with, EnrichContext,
    ProviderDetectors, Session,
};
use crate::session::source::{
    DetectedSession, DetectionDiagnostics, ProviderFilter, SessionIdentity, SessionProvider,
};
use crate::session::SessionStatus;
use std::path::{Path, PathBuf};

const FAKE_ID: &str = "fake-session-1";

/// A file-based provider with a detector and a conversation, and nothing
/// else: no activity, cost, history, open, stop or rename.
struct FakeAdapter;

impl ProviderAdapter for FakeAdapter {
    fn provider(&self) -> SessionProvider {
        SessionProvider::Pi
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            data_sources: &[DataSource::Files],
            detection: true,
            conversation: true,
            ..Capabilities::NONE
        }
    }

    fn enrich(
        &self,
        detected: DetectedSession,
        identity: SessionIdentity,
        _ctx: &EnrichContext,
    ) -> Option<Session> {
        Some(Session {
            first_prompt: "a card from the fake adapter".to_string(),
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
        if session_id != FAKE_ID {
            return Err(format!("no fake session {session_id}"));
        }
        Ok(Conversation {
            session_id: session_id.to_string(),
            provider: self.provider(),
            messages: Vec::new(),
        })
    }
}

static FAKE: FakeAdapter = FakeAdapter;
static CLAUDE: ClaudeCodeAdapter = ClaudeCodeAdapter;

fn fake_registry() -> Registry {
    Registry::new(vec![&CLAUDE, &FAKE])
}

/// Records which providers were asked; the fake one finds one session.
#[derive(Default)]
struct Recording {
    asked: Vec<SessionProvider>,
}

impl ProviderDetectors for Recording {
    fn detect(&mut self, provider: SessionProvider) -> Result<Detection, String> {
        self.asked.push(provider);
        if provider != FAKE.provider() {
            return Ok(Detection::default());
        }
        let mut session = DetectedSession::with_legacy_defaults(
            7,
            PathBuf::from("/tmp"),
            PathBuf::from("/tmp/fake-project"),
            Some(FAKE_ID.to_string()),
            "fake-project".to_string(),
        );
        session.provider = provider;
        Ok((vec![session], DetectionDiagnostics::default()).into())
    }
}

#[test]
fn a_registered_fake_provider_is_detected_carded_and_read() {
    let registry = fake_registry();
    let home = tempfile::tempdir().unwrap();

    // Detection asks the registered providers only, in registry order.
    let mut detectors = Recording::default();
    let (detected, diagnostics) = detect_providers_with(
        &registry,
        ProviderFilter::ALL,
        &mut detectors,
        Some(home.path()),
    )
    .unwrap();
    assert_eq!(detectors.asked, [CLAUDE.provider(), FAKE.provider()]);
    assert_eq!(detected.len(), 1);

    // The card is the fake adapter's.
    let (sessions, _) = enrich_detected_sessions_with(&registry, detected, diagnostics).unwrap();
    assert_eq!(sessions.len(), 1);
    assert_eq!(sessions[0].id, FAKE_ID);
    assert_eq!(sessions[0].first_prompt, "a card from the fake adapter");
    assert_eq!(sessions[0].status, SessionStatus::WaitingForInput);

    // A conversation without a provider is found by probing the registry;
    // Claude Code has no such transcript under this home.
    let mut progress = |_: u64, _: u64| {};
    let conversation = registry
        .conversation(home.path(), FAKE_ID, None, false, &mut progress)
        .unwrap();
    assert_eq!(conversation.provider, FAKE.provider());
}

#[test]
fn capabilities_left_off_fall_back_to_the_defaults() {
    let registry = fake_registry();
    let fake = registry.get(FAKE.provider());
    let home = tempfile::tempdir().unwrap();
    assert!(fake.activity(home.path(), FAKE_ID).is_err());
    assert!(fake.activity_session_ids(home.path(), "").is_empty());
    assert_eq!(registry.primary().provider(), CLAUDE.provider());
    assert_eq!(
        registry.providers_with(|c| c.stop),
        [CLAUDE.provider()],
        "only the primary provider stops"
    );
    assert_eq!(
        registry.providers_with(|c| c.conversation),
        [CLAUDE.provider(), FAKE.provider()]
    );
}
