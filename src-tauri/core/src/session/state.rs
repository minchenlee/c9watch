// src-tauri/core/src/session/state.rs
use super::adapters::{self, Detection};
use super::owners::{global_provider_source_owners, ProviderSourceOwners};
use super::source::{
    DetectedSession, DetectionDiagnostics, SessionDetectorError, SessionProvider, SessionSource,
};
use super::{create_session_source, mode_from_env, BackendMode};
use crate::session::detector::LegacySessionSource;
use crate::session::detector_cli::CliSessionSource;
use std::time::{Duration, Instant};

const DOWNGRADE_THRESHOLD: u32 = 5;

/// How often Auto mode, while on the legacy backend, probes whether
/// `claude agents --json` works again. Each probe spawns `claude` twice, so it
/// runs on this interval rather than every poll (#138).
const LEGACY_RECHECK_INTERVAL: Duration = Duration::from_secs(5 * 60);

type Clock = Box<dyn Fn() -> Instant + Send>;
type CliProbe = Box<dyn Fn() -> bool + Send>;
type SourceFactory = Box<dyn Fn(bool) -> Box<dyn SessionSource> + Send>;

fn backend_source(supports_cli: bool) -> Box<dyn SessionSource> {
    if supports_cli {
        Box::new(CliSessionSource::new())
    } else {
        Box::new(LegacySessionSource::new().expect("legacy ctor"))
    }
}

#[cfg(test)]
type ProviderResult = Option<(Vec<DetectedSession>, DetectionDiagnostics)>;

/// [`merge_detections`] of the five providers before M7, for the tests
/// written against it.
#[cfg(test)]
pub(crate) fn merge_provider_results<E>(
    claude_result: Result<(Vec<DetectedSession>, DetectionDiagnostics), E>,
    codex_result: ProviderResult,
    cursor_result: ProviderResult,
    pi_result: ProviderResult,
    opencode_sessions: Vec<DetectedSession>,
) -> Result<(Vec<DetectedSession>, DetectionDiagnostics), E> {
    let mut others: Vec<Detection> = [codex_result, cursor_result, pi_result]
        .into_iter()
        .flatten()
        .map(Detection::from)
        .collect();
    others.push(Detection::sessions_only(opencode_sessions));
    merge_detections(claude_result, others)
}

/// Merge one detection pass of every provider into one result: the
/// primary provider's (Claude Code) and the `others` that answered, in
/// display order.
///
/// On primary success the sessions are ordered primary, then the others,
/// and the primary diagnostics win. On primary failure the others become
/// the fallback: the sessions of detectors without diagnostics first (as
/// OpenCode's were), then the others; the first diagnostics win, a later
/// one applies only while `claude_processes_found` is still 0. An empty
/// fallback returns the primary error.
pub(crate) fn merge_detections<E>(
    primary_result: Result<(Vec<DetectedSession>, DetectionDiagnostics), E>,
    others: Vec<Detection>,
) -> Result<(Vec<DetectedSession>, DetectionDiagnostics), E> {
    match primary_result {
        Ok((mut sessions, diagnostics)) => {
            for found in others {
                sessions.extend(found.sessions);
            }
            Ok((sessions, diagnostics))
        }
        Err(e) => {
            let (with, without): (Vec<_>, Vec<_>) =
                others.into_iter().partition(|f| f.diagnostics.is_some());
            let mut fallback: Vec<DetectedSession> =
                without.into_iter().flat_map(|f| f.sessions).collect();
            let mut diagnostics = DetectionDiagnostics::default();
            for found in with {
                fallback.extend(found.sessions);
                if diagnostics.claude_processes_found == 0 {
                    if let Some(extra) = found.diagnostics {
                        diagnostics = extra;
                    }
                }
            }
            if !fallback.is_empty() {
                return Ok((fallback, diagnostics));
            }
            Err(e)
        }
    }
}

pub struct DetectorState {
    source: Box<dyn SessionSource>,
    consecutive_failures: u32,
    mode: BackendMode,
    provider_sources: ProviderSourceOwners,
    /// When the backend was last chosen: start, downgrade, or recheck.
    last_backend_check: Instant,
    now: Clock,
    probe_cli: CliProbe,
    make_source: SourceFactory,
    /// Providers that did not answer the last `detect`.
    failed: Vec<SessionProvider>,
    /// The providers polled: the live registry outside tests.
    registry: &'static adapters::Registry,
}

impl DetectorState {
    pub fn new() -> Self {
        Self {
            source: create_session_source(),
            consecutive_failures: 0,
            mode: mode_from_env(),
            provider_sources: global_provider_source_owners(),
            last_backend_check: Instant::now(),
            now: Box::new(Instant::now),
            probe_cli: Box::new(super::probe_claude_supports_agents_json),
            make_source: Box::new(backend_source),
            failed: Vec::new(),
            registry: adapters::registry(),
        }
    }

    pub fn detect(
        &mut self,
    ) -> Result<(Vec<DetectedSession>, DetectionDiagnostics), SessionDetectorError> {
        if self.legacy_recheck_due() {
            self.recheck_and_maybe_swap();
        }
        let registry = self.registry;
        let primary = registry.primary().provider();
        let claude_result = self.source.detect();
        self.failed.clear();
        if claude_result.is_err() {
            self.failed.push(primary);
        }
        let mut others = Vec::new();
        let mut errors = Vec::new();
        for adapter in registry.adapters() {
            let provider = adapter.provider();
            if provider != primary && adapter.capabilities().detection {
                match adapter.detect_polled(&self.provider_sources) {
                    Some(found) => others.push(found),
                    None => self.failed.push(provider),
                }
                if let Some(error) = adapter.polled_error(&self.provider_sources) {
                    errors.push(crate::harness::detection_failure(provider, &error));
                }
            }
            // Rows the provider supplies without a process (`Reports`).
            let supplied = adapter.supplied_sessions();
            if !supplied.is_empty() {
                others.push(adapters::Detection::sessions_only(supplied));
            }
        }
        match &claude_result {
            Ok(_) => self.consecutive_failures = 0,
            Err(_) => {
                self.consecutive_failures += 1;
                if self.should_downgrade() {
                    self.downgrade_to_legacy();
                }
            }
        }
        let mut failures: Vec<_> = self
            .failed
            .iter()
            .map(|p| crate::harness::detection_failure(*p, ""))
            .collect();
        failures.extend(errors);
        merge_detections(claude_result, others).map(|(sessions, mut diagnostics)| {
            // Roadmap M2 case (c): name the sources that could not be read.
            diagnostics.unreadable_sources = crate::harness::unreadable_sources_with(
                registry,
                super::ProviderFilter::ALL,
                dirs::home_dir().as_deref(),
                failures,
            );
            (sessions, diagnostics)
        })
    }

    /// Providers that did not answer the last `detect`: an error, or a
    /// source that is missing or could not start. OpenCode always answers.
    /// A merged result without their sessions says nothing about them.
    pub fn failed_providers(&self) -> &[SessionProvider] {
        &self.failed
    }

    /// Auto mode on the legacy backend retries the CLI backend every
    /// `LEGACY_RECHECK_INTERVAL`, so a transient CLI failure doesn't leave the
    /// legacy heuristics in charge until the window next gains focus.
    fn legacy_recheck_due(&self) -> bool {
        self.mode == BackendMode::Auto
            && self.source.backend_name() == "legacy"
            && (self.now)().saturating_duration_since(self.last_backend_check)
                >= LEGACY_RECHECK_INTERVAL
    }

    fn should_downgrade(&self) -> bool {
        self.mode == BackendMode::Auto
            && self.source.backend_name() == "cli"
            && self.consecutive_failures >= DOWNGRADE_THRESHOLD
    }

    fn downgrade_to_legacy(&mut self) {
        self.source = (self.make_source)(false);
        self.consecutive_failures = 0;
        self.last_backend_check = (self.now)();
    }

    pub fn recheck_and_maybe_swap(&mut self) {
        if self.mode != BackendMode::Auto {
            return;
        }
        self.last_backend_check = (self.now)();
        let supports_cli = (self.probe_cli)();
        let want = if supports_cli { "cli" } else { "legacy" };
        if self.source.backend_name() != want {
            self.source = (self.make_source)(supports_cli);
            self.consecutive_failures = 0;
        }
    }

    pub fn backend_name(&self) -> &'static str {
        self.source.backend_name()
    }
}

#[cfg(any(test, feature = "test-support"))]
impl DetectorState {
    /// Test-only constructor that injects an explicit source + mode.
    pub fn for_test(source: Box<dyn SessionSource>, mode: BackendMode) -> Self {
        Self {
            source,
            consecutive_failures: 0,
            mode,
            provider_sources: ProviderSourceOwners::from_test_sources(None, None, None),
            last_backend_check: Instant::now(),
            now: Box::new(Instant::now),
            probe_cli: Box::new(|| false),
            failed: Vec::new(),
            registry: adapters::registry(),
            make_source: Box::new(|cli| {
                Box::new(TestSource {
                    name: if cli { "cli" } else { "legacy" },
                })
            }),
        }
    }

    /// Test-only: replace the clock, the CLI probe, and the backend factory.
    pub fn with_test_backends(mut self, now: Clock, probe_cli: CliProbe) -> Self {
        self.last_backend_check = now();
        self.now = now;
        self.probe_cli = probe_cli;
        self
    }

    /// Test-only: the provider sources the poll reads.
    #[cfg(test)]
    pub(crate) fn with_provider_sources(mut self, owners: ProviderSourceOwners) -> Self {
        self.provider_sources = owners;
        self
    }

    /// Test-only: poll the providers of `registry` instead of the live ones.
    pub fn with_registry(mut self, registry: &'static adapters::Registry) -> Self {
        self.registry = registry;
        self
    }

    /// Test-only helper to replace the underlying source mid-test (e.g. to
    /// schedule a fresh batch of failures via a new FakeSource instance).
    pub fn replace_source(&mut self, src: Box<dyn SessionSource>) {
        self.source = src;
        self.consecutive_failures = 0;
    }
}

/// Backend the test factory hands out on a swap: always succeeds, empty.
#[cfg(any(test, feature = "test-support"))]
struct TestSource {
    name: &'static str,
}

#[cfg(any(test, feature = "test-support"))]
impl SessionSource for TestSource {
    fn detect(
        &mut self,
    ) -> Result<(Vec<DetectedSession>, DetectionDiagnostics), SessionDetectorError> {
        Ok((Vec::new(), DetectionDiagnostics::default()))
    }
    fn backend_name(&self) -> &'static str {
        self.name
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::sync::Arc;

    struct FakeSource {
        name: &'static str,
        fail_next: Cell<u32>,
    }

    impl FakeSource {
        fn new(name: &'static str, fails: u32) -> Self {
            Self {
                name,
                fail_next: Cell::new(fails),
            }
        }
    }

    impl SessionSource for FakeSource {
        fn detect(
            &mut self,
        ) -> Result<(Vec<DetectedSession>, DetectionDiagnostics), SessionDetectorError> {
            let n = self.fail_next.get();
            if n > 0 {
                self.fail_next.set(n - 1);
                return Err(SessionDetectorError::CliFailed("fake".into()));
            }
            Ok((Vec::new(), DetectionDiagnostics::default()))
        }
        fn backend_name(&self) -> &'static str {
            self.name
        }
    }

    #[test]
    fn detect_success_resets_counter() {
        let mut s = DetectorState::for_test(Box::new(FakeSource::new("cli", 0)), BackendMode::Auto);
        s.consecutive_failures = 3;
        let _ = s.detect().unwrap();
        assert_eq!(s.consecutive_failures, 0);
    }

    #[test]
    fn detect_failure_increments_counter() {
        let mut s = DetectorState::for_test(Box::new(FakeSource::new("cli", 1)), BackendMode::Auto);
        let _ = s.detect();
        assert_eq!(s.consecutive_failures, 1);
    }

    #[test]
    fn five_failures_in_auto_cli_mode_swap_to_legacy() {
        let mut s = DetectorState::for_test(Box::new(FakeSource::new("cli", 5)), BackendMode::Auto);
        for _ in 0..5 {
            let _ = s.detect();
        }
        assert_eq!(s.backend_name(), "legacy");
        assert_eq!(s.consecutive_failures, 0);
    }

    #[test]
    fn force_cli_mode_never_downgrades() {
        let mut s =
            DetectorState::for_test(Box::new(FakeSource::new("cli", 20)), BackendMode::ForceCli);
        for _ in 0..20 {
            let _ = s.detect();
        }
        assert_eq!(s.backend_name(), "cli");
    }

    #[test]
    fn legacy_backend_failures_do_not_swap() {
        let mut s =
            DetectorState::for_test(Box::new(FakeSource::new("legacy", 10)), BackendMode::Auto);
        for _ in 0..10 {
            let _ = s.detect();
        }
        assert_eq!(s.backend_name(), "legacy");
    }

    #[test]
    fn counter_resets_on_success_between_failures() {
        let mut s = DetectorState::for_test(Box::new(FakeSource::new("cli", 3)), BackendMode::Auto);
        for _ in 0..3 {
            let _ = s.detect();
        }
        let _ = s.detect();
        assert_eq!(s.consecutive_failures, 0);
        s.replace_source(Box::new(FakeSource::new("cli", 3)));
        for _ in 0..3 {
            let _ = s.detect();
        }
        assert_eq!(s.backend_name(), "cli");
    }

    fn session(name: &str) -> DetectedSession {
        DetectedSession::with_legacy_defaults(
            0,
            std::path::PathBuf::from("/tmp"),
            std::path::PathBuf::from("/tmp"),
            Some(name.to_string()),
            name.to_string(),
        )
    }

    fn diag(found: u32, with_cwd: u32) -> DetectionDiagnostics {
        DetectionDiagnostics {
            claude_processes_found: found,
            processes_with_cwd: with_cwd,
            ..Default::default()
        }
    }

    fn provider(name: &str, d: DetectionDiagnostics) -> ProviderResult {
        Some((vec![session(name)], d))
    }

    fn ids(sessions: &[DetectedSession]) -> Vec<String> {
        sessions
            .iter()
            .map(|s| s.session_id.clone().unwrap())
            .collect()
    }

    #[test]
    fn merge_ok_orders_claude_codex_cursor_pi_opencode() {
        let (sessions, d) = merge_provider_results::<()>(
            Ok((vec![session("claude")], diag(7, 1))),
            provider("codex", diag(1, 1)),
            provider("cursor", diag(2, 2)),
            provider("pi", diag(3, 3)),
            vec![session("opencode")],
        )
        .unwrap();
        assert_eq!(
            ids(&sessions),
            ["claude", "codex", "cursor", "pi", "opencode"]
        );
        assert_eq!(d, diag(7, 1));
    }

    #[test]
    fn merge_err_codex_diagnostics_win() {
        let (sessions, d) = merge_provider_results(
            Err("boom"),
            provider("codex", diag(4, 1)),
            provider("cursor", diag(5, 2)),
            provider("pi", diag(6, 3)),
            vec![session("opencode")],
        )
        .unwrap();
        assert_eq!(ids(&sessions), ["opencode", "codex", "cursor", "pi"]);
        assert_eq!(d, diag(4, 1));
    }

    #[test]
    fn merge_err_cursor_and_pi_apply_only_while_no_processes_found() {
        // Codex reports 0 processes: cursor replaces it.
        let (_, d) = merge_provider_results(
            Err("boom"),
            provider("codex", diag(0, 9)),
            provider("cursor", diag(5, 2)),
            provider("pi", diag(6, 3)),
            Vec::new(),
        )
        .unwrap();
        assert_eq!(d, diag(5, 2));

        // Cursor also reports 0: pi replaces it.
        let (_, d) = merge_provider_results(
            Err("boom"),
            None,
            provider("cursor", diag(0, 2)),
            provider("pi", diag(6, 3)),
            Vec::new(),
        )
        .unwrap();
        assert_eq!(d, diag(6, 3));
    }

    #[test]
    fn merge_err_with_empty_fallback_returns_err() {
        let empty = Some((Vec::new(), diag(3, 3)));
        let result = merge_provider_results(Err("boom"), empty, None, None, Vec::new());
        assert_eq!(result.unwrap_err(), "boom");
    }

    /// A fake clock the test advances by hand, and a probe that counts calls.
    fn fake_backends(
        cli_works: bool,
    ) -> (
        std::sync::Arc<std::sync::Mutex<Instant>>,
        Arc<AtomicU32>,
        Clock,
        CliProbe,
    ) {
        let clock = Arc::new(std::sync::Mutex::new(Instant::now()));
        let probes = Arc::new(AtomicU32::new(0));
        let now = {
            let clock = clock.clone();
            Box::new(move || *clock.lock().unwrap()) as Clock
        };
        let probe = {
            let probes = probes.clone();
            Box::new(move || {
                probes.fetch_add(1, Ordering::Relaxed);
                cli_works
            }) as CliProbe
        };
        (clock, probes, now, probe)
    }

    fn advance(clock: &std::sync::Mutex<Instant>, by: Duration) {
        let mut t = clock.lock().unwrap();
        *t += by;
    }

    fn downgraded_state(
        cli_works: bool,
    ) -> (
        DetectorState,
        Arc<std::sync::Mutex<Instant>>,
        Arc<AtomicU32>,
    ) {
        let (clock, probes, now, probe) = fake_backends(cli_works);
        let mut s = DetectorState::for_test(Box::new(FakeSource::new("cli", 5)), BackendMode::Auto)
            .with_test_backends(now, probe);
        for _ in 0..5 {
            let _ = s.detect();
        }
        assert_eq!(s.backend_name(), "legacy");
        (s, clock, probes)
    }

    #[test]
    fn legacy_after_downgrade_rechecks_cli_after_interval_and_swaps_back() {
        let (mut s, clock, probes) = downgraded_state(true);

        advance(&clock, LEGACY_RECHECK_INTERVAL);
        let _ = s.detect();

        assert_eq!(probes.load(Ordering::Relaxed), 1);
        assert_eq!(s.backend_name(), "cli");
    }

    #[test]
    fn legacy_does_not_probe_cli_on_every_poll() {
        let (mut s, clock, probes) = downgraded_state(true);

        for _ in 0..10 {
            advance(&clock, Duration::from_secs(20));
            let _ = s.detect();
        }

        assert_eq!(probes.load(Ordering::Relaxed), 0);
        assert_eq!(s.backend_name(), "legacy");
    }

    #[test]
    fn failed_recheck_stays_legacy_and_waits_another_interval() {
        let (mut s, clock, probes) = downgraded_state(false);

        advance(&clock, LEGACY_RECHECK_INTERVAL);
        let _ = s.detect();
        advance(&clock, LEGACY_RECHECK_INTERVAL / 2);
        let _ = s.detect();

        assert_eq!(probes.load(Ordering::Relaxed), 1);
        assert_eq!(s.backend_name(), "legacy");

        advance(&clock, LEGACY_RECHECK_INTERVAL / 2);
        let _ = s.detect();
        assert_eq!(probes.load(Ordering::Relaxed), 2);
    }

    #[test]
    fn cli_backend_never_probes_on_detect() {
        let (clock, probes, now, probe) = fake_backends(true);
        let mut s = DetectorState::for_test(Box::new(FakeSource::new("cli", 0)), BackendMode::Auto)
            .with_test_backends(now, probe);

        for _ in 0..3 {
            advance(&clock, LEGACY_RECHECK_INTERVAL);
            let _ = s.detect();
        }

        assert_eq!(probes.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn force_legacy_never_probes_on_detect() {
        let (clock, probes, now, probe) = fake_backends(true);
        let mut s = DetectorState::for_test(
            Box::new(FakeSource::new("legacy", 0)),
            BackendMode::ForceLegacy,
        )
        .with_test_backends(now, probe);

        advance(&clock, LEGACY_RECHECK_INTERVAL * 2);
        let _ = s.detect();

        assert_eq!(probes.load(Ordering::Relaxed), 0);
        assert_eq!(s.backend_name(), "legacy");
    }

    #[test]
    fn recheck_no_swap_in_force_modes() {
        let mut s = DetectorState::for_test(
            Box::new(FakeSource::new("cli", 0)),
            BackendMode::ForceLegacy,
        );
        s.recheck_and_maybe_swap();
        assert_eq!(s.backend_name(), "cli");
    }
}
