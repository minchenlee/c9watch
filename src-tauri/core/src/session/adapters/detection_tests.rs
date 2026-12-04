//! Detection through the adapters: which detectors a provider filter runs,
//! in which order, and what a failed one reports (moved from
//! `session::enrichment` in M7; the detectors are one method per provider
//! now, the assertions are unchanged).

use super::Detection;
use crate::session::enrichment::{detect_providers, DetectResult, ProviderDetectors};
use crate::session::source::{
    DetectedSession, DetectionDiagnostics, ProviderFilter, SessionProvider,
};
use std::path::PathBuf;

/// Records which detectors ran; each returns one session of its provider.
#[derive(Default)]
struct Recording {
    called: Vec<SessionProvider>,
}

fn one(provider: SessionProvider) -> Vec<DetectedSession> {
    let mut session = DetectedSession::with_legacy_defaults(
        1,
        PathBuf::from("/tmp"),
        PathBuf::from("/tmp/proj"),
        Some(format!("{}-id", provider.as_key())),
        "proj".to_string(),
    );
    session.provider = provider;
    vec![session]
}

impl Recording {
    fn run(&mut self, provider: SessionProvider) -> DetectResult {
        self.called.push(provider);
        (one(provider), DetectionDiagnostics::default())
    }
}

impl ProviderDetectors for Recording {
    /// As the real adapters do: OpenCode's detector reports no diagnostics
    /// (`Detection::sessions_only`), the others do.
    fn detect(&mut self, provider: SessionProvider) -> Result<Detection, String> {
        let (sessions, diagnostics) = self.run(provider);
        Ok(if provider == SessionProvider::Opencode {
            Detection::sessions_only(sessions)
        } else {
            (sessions, diagnostics).into()
        })
    }
}

fn providers(sessions: &[DetectedSession]) -> Vec<SessionProvider> {
    sessions.iter().map(|s| s.provider).collect()
}

#[test]
fn every_detector_runs_without_a_filter() {
    let mut detectors = Recording::default();
    let (sessions, _) = detect_providers(ProviderFilter::ALL, &mut detectors).unwrap();
    assert_eq!(detectors.called, SessionProvider::ALL);
    assert_eq!(providers(&sessions), SessionProvider::ALL);
}

#[test]
fn a_left_out_provider_is_never_detected() {
    let mut detectors = Recording::default();
    let filter = ProviderFilter::only([SessionProvider::Codex]);
    let (sessions, _) = detect_providers(filter, &mut detectors).unwrap();
    assert_eq!(detectors.called, [SessionProvider::Codex]);
    assert_eq!(providers(&sessions), [SessionProvider::Codex]);
}

#[test]
fn several_providers_keep_the_usual_order() {
    let mut detectors = Recording::default();
    let filter = ProviderFilter::only([SessionProvider::Opencode, SessionProvider::ClaudeCode]);
    let (sessions, _) = detect_providers(filter, &mut detectors).unwrap();
    let expected = [SessionProvider::ClaudeCode, SessionProvider::Opencode];
    assert_eq!(detectors.called, expected);
    assert_eq!(providers(&sessions), expected);
}

/// Without Claude Code, no sessions is an empty result, not the error
/// a failed Claude detection gives.
#[test]
fn no_sessions_without_claude_is_not_an_error() {
    struct Empty;
    impl ProviderDetectors for Empty {
        fn detect(&mut self, provider: SessionProvider) -> Result<Detection, String> {
            if provider != SessionProvider::Codex {
                panic!("{} detector called", provider.as_key())
            }
            Ok((Vec::new(), DetectionDiagnostics::default()).into())
        }
    }
    let filter = ProviderFilter::only([SessionProvider::Codex]);
    let (sessions, _) = detect_providers(filter, &mut Empty).unwrap();
    assert!(sessions.is_empty());
}

/// Roadmap M2 case (c): a provider whose detection fails is named in
/// `unreadableSources`; the others still list their sessions.
#[test]
fn a_failed_provider_is_an_unreadable_source() {
    struct Failing(Recording);
    impl ProviderDetectors for Failing {
        fn detect(&mut self, provider: SessionProvider) -> Result<Detection, String> {
            match provider {
                SessionProvider::Codex => Err("Failed to read directory: permission denied".into()),
                SessionProvider::Opencode => {
                    Err(crate::session::opencode::MALFORMED_RESPONSE.into())
                }
                _ => self.0.detect(provider),
            }
        }
    }
    let (sessions, diagnostics) =
        detect_providers(ProviderFilter::ALL, &mut Failing(Recording::default())).unwrap();
    // Every provider but the two that failed, in display order.
    let answered: Vec<_> = SessionProvider::ALL
        .into_iter()
        .filter(|p| !matches!(p, SessionProvider::Codex | SessionProvider::Opencode))
        .collect();
    assert_eq!(providers(&sessions), answered);
    let unreadable: Vec<_> = diagnostics
        .unreadable_sources
        .iter()
        .map(|u| u.provider)
        .collect();
    assert_eq!(
        unreadable,
        [SessionProvider::Codex, SessionProvider::Opencode]
    );
    assert_eq!(
        diagnostics.unreadable_sources[0].reason,
        "Codex could not be read."
    );
    assert!(diagnostics.unreadable_sources[1]
        .reason
        .contains("OpenCode 2"));
    let json = serde_json::to_value(&diagnostics).unwrap();
    assert_eq!(json["unreadableSources"][0]["provider"], "codex");
}
