//! The poll: detect the sessions, enrich them, and act on what changed since
//! the last one. [`Poller::poll`] is one round of it.

use super::EngineHost;
use crate::session::alerts::{Alert, AlertRule, AlertState, CostReader};
use crate::session::enrichment::{enrich_detected_sessions, Session};
use crate::session::local_index::relations::LiveRecorder;
use crate::session::notification::NotificationText;
use crate::session::transitions::notification_transitions;
use crate::session::{DetectionDiagnostics, DetectorState, SessionProvider, SessionStatus};
use std::collections::hash_map::DefaultHasher;
use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

fn hash_serialized_session_payload(serialized: &str) -> u64 {
    let mut hasher = DefaultHasher::new();
    serialized.hash(&mut hasher);
    hasher.finish()
}

/// Return whether a serialized session payload should be emitted.
///
/// An empty array is a valid successful result and must compare differently
/// from a previously non-empty payload so the frontend can clear stale cards.
fn session_payload_changed(previous_hash: &mut Option<u64>, serialized: Option<&str>) -> bool {
    let current_hash = serialized.map(hash_serialized_session_payload);
    let changed = current_hash != *previous_hash;
    if changed {
        *previous_hash = current_hash;
    }
    changed
}

/// Failed polls in a row after which the session list is marked stale
/// (about 10 s at the 3.5 s poll interval). Auto mode switches to the legacy
/// backend after 5 CLI failures (`DOWNGRADE_THRESHOLD`), so there the mark
/// shows for a few polls and clears when the legacy backend answers.
/// ForceCli has no fallback: the mark stays until the CLI answers again.
const STALE_AFTER_FAILED_POLLS: u32 = 3;

/// Counts failed polls in a row and says when the stale mark changes.
#[derive(Debug, Default)]
struct StaleTracker {
    failed_polls: u32,
    stale: bool,
}

impl StaleTracker {
    /// Record one poll. Returns the new mark when it changes, else `None`.
    fn record(&mut self, refreshed: bool) -> Option<bool> {
        self.failed_polls = if refreshed {
            0
        } else {
            self.failed_polls.saturating_add(1)
        };
        let stale = self.failed_polls >= STALE_AFTER_FAILED_POLLS;
        if stale == self.stale {
            return None;
        }
        self.stale = stale;
        Some(stale)
    }
}

/// The diagnostics to publish when the list turns stale: the last good ones
/// (so the FDA banner and hidden-sessions notice keep their state), marked.
fn stale_diagnostics(last: Option<&DetectionDiagnostics>) -> DetectionDiagnostics {
    DetectionDiagnostics {
        sessions_stale: true,
        ..last.cloned().unwrap_or_default()
    }
}

/// The provider whose detection is the poll's backend (Claude Code, the
/// adapter with the `primary` capability): its cards are kept while only
/// it fails, and it is the one marked stale.
fn primary_provider() -> SessionProvider {
    crate::session::adapters::registry().primary().provider()
}

/// Keeps the last good Claude Code sessions for polls where Claude detection
/// fails but another provider answers. Without it those polls return only
/// the other providers' sessions, and every Claude card disappears.
#[derive(Debug, Default)]
struct ClaudeRetention {
    last: Vec<Session>,
    failures: StaleTracker,
}

/// What `ClaudeRetention::apply` did to one poll's sessions.
#[derive(Debug, PartialEq)]
struct Retained {
    /// Claude has failed for several polls in a row: mark the provider stale.
    stale: bool,
    /// Kept Claude cards were added. The poll must then be emitted even
    /// when its payload is unchanged: an action snapshot (stop, rename) or
    /// a page's first read runs its own detection without the kept cards.
    kept_cards: bool,
}

impl ClaudeRetention {
    /// Apply one good poll. When Claude failed, add the last good Claude
    /// sessions to `sessions`, marked `SourceHealth::Stale` so no card shows
    /// LIVE; otherwise remember the Claude sessions.
    fn apply(&mut self, sessions: &mut Vec<Session>, claude_failed: bool) -> Retained {
        self.failures.record(!claude_failed);
        let kept_cards = claude_failed && !self.last.is_empty();
        if claude_failed {
            // Once Claude Code stays unreadable (the stale mark), a kept
            // card's status is a guess: it is shown as uncertain and never
            // notifies (roadmap M2).
            let unreadable = self.failures.stale;
            sessions.extend(self.last.iter().cloned().map(|mut s| {
                s.source_health = Some(crate::session::source::SourceHealth::Stale);
                if unreadable {
                    crate::session::enrichment::mark_uncertain(
                        &mut s,
                        format!(
                            "{} could not be read for several polls",
                            primary_provider().label()
                        ),
                    );
                }
                s
            }));
        } else {
            let primary = primary_provider();
            self.last = sessions
                .iter()
                .filter(|s| s.provider == primary)
                .cloned()
                .collect();
        }
        Retained {
            stale: self.failures.stale,
            kept_cards,
        }
    }

    /// A poll that returned nothing at all also counts as a Claude failure.
    fn record_failed_poll(&mut self) {
        self.failures.record(false);
    }
}

/// Writes down the repository `HEAD` of each session seen for the first
/// time. Sessions already running at the first poll are only remembered:
/// their start was missed, and the base would already hold their work.
fn record_new_baselines(
    path: Option<&PathBuf>,
    seen: &mut HashSet<String>,
    sessions: &[Session],
    first_cycle: bool,
) {
    let fresh: Vec<(String, std::path::PathBuf)> = sessions
        .iter()
        .filter(|session| seen.insert(session.session_key.clone()))
        .filter(|session| !session.project_path.is_empty())
        .map(|session| {
            (
                session.session_key.clone(),
                std::path::PathBuf::from(&session.project_path),
            )
        })
        .collect();
    if first_cycle || fresh.is_empty() {
        return;
    }
    let Some(path) = path.cloned() else {
        return;
    };
    thread::spawn(move || {
        if let Err(error) = crate::session::changes::record_baselines(&path, &fresh) {
            crate::debug_log::log_warn(&format!("Review base not written: {error}"));
        }
    });
}

/// The same status notification of one session is not sent twice within this
/// time, however often its status flickers.
const NOTIFICATION_COOLDOWN: Duration = Duration::from_secs(30);

/// What the poll remembers from one round to the next.
pub(super) struct Poller<H> {
    detector: Arc<Mutex<DetectorState>>,
    host: Arc<H>,
    previous_status: HashMap<String, SessionStatus>,
    last_notification: HashMap<String, Instant>,
    first_cycle: bool,
    diagnostics: Option<DetectionDiagnostics>,
    sessions_hash: Option<u64>,
    /// Marks the list stale after detection fails several polls in a row;
    /// the cards stay (issue #131 follow-up).
    stale: StaleTracker,
    /// Keeps the Claude cards while only Claude detection fails.
    retention: ClaudeRetention,
    /// Alert rules (M11): which alerts were sent, and the session costs,
    /// read on their own thread only while the cost rule is on.
    alerts: AlertState,
    alert_costs: Option<CostReader>,
    /// Sessions whose start c9watch saw: their repository's HEAD is written
    /// down as the review's base (`baselines.json`).
    baseline_seen: HashSet<String>,
    baselines_path: Option<PathBuf>,
    /// Writes the live sessions' relations, repository and tool into the
    /// local index while they are live (`local_index::relations`).
    live_recorder: LiveRecorder,
    index_path: Option<PathBuf>,
}

impl<H: EngineHost> Poller<H> {
    pub(super) fn new(
        detector: Arc<Mutex<DetectorState>>,
        host: Arc<H>,
        index_path: Option<PathBuf>,
    ) -> Self {
        Self {
            detector,
            host,
            previous_status: HashMap::new(),
            last_notification: HashMap::new(),
            first_cycle: true,
            diagnostics: None,
            sessions_hash: None,
            stale: StaleTracker::default(),
            retention: ClaudeRetention::default(),
            alerts: AlertState::default(),
            alert_costs: CostReader::for_user_home()
                .map_err(|e| crate::debug_log::log_warn(&format!("Alert rules: {e}")))
                .ok(),
            baseline_seen: HashSet::new(),
            baselines_path: crate::session::changes::default_baselines_path(),
            live_recorder: LiveRecorder::default(),
            index_path,
        }
    }

    /// One round: detect, enrich and [`Self::apply`].
    pub(super) fn poll(&mut self) {
        let started_ms = chrono::Utc::now().timestamp_millis();
        // The shared detector is locked for the detection only, not for the
        // slow enrichment, so its other users (commands, the window's focus
        // handler) are not blocked.
        let (detected, claude_failed) = {
            let mut state = self.detector.lock().unwrap_or_else(|e| e.into_inner());
            let result = state.detect();
            let claude_failed = state.failed_providers().contains(&primary_provider());
            (result, claude_failed)
        };
        let enriched = match detected {
            Ok((detected, diagnostics)) => enrich_detected_sessions(detected, diagnostics),
            Err(e) => Err(format!("Detect failed: {e}")),
        };
        self.apply(started_ms, enriched, claude_failed);
    }

    /// Acts on what one round found. `claude_failed`: another provider
    /// answered, Claude Code did not.
    fn apply(
        &mut self,
        started_ms: i64,
        enriched: Result<(Vec<Session>, DetectionDiagnostics), String>,
        claude_failed: bool,
    ) {
        let (mut sessions, mut diagnostics) = match enriched {
            Ok(found) => found,
            Err(e) => {
                crate::debug_log::log_error(&format!("Error detecting sessions: {e}"));
                // Keep the last session list (an empty one would hide live
                // sessions), but mark it stale after several failures so
                // dead sessions are not trusted as live.
                self.retention.record_failed_poll();
                if self.stale.record(false) == Some(true) {
                    let stale = stale_diagnostics(self.diagnostics.as_ref());
                    self.host.diagnostics_changed(&stale);
                    self.diagnostics = Some(stale);
                }
                return;
            }
        };
        // Claude failed but another provider answered: keep the last Claude
        // cards, and after several failures mark them stale. The mark clears
        // when Claude answers.
        let retained = self.retention.apply(&mut sessions, claude_failed);
        if retained.stale {
            diagnostics.stale_providers = vec![primary_provider()];
        }
        // A good poll clears the stale mark: `diagnostics` comes from
        // detection with `sessions_stale` false, so it differs from the
        // stale one and is sent.
        self.stale.record(true);

        crate::session::away::refresh_index(&sessions);
        record_new_baselines(
            self.baselines_path.as_ref(),
            &mut self.baseline_seen,
            &sessions,
            self.first_cycle,
        );
        if let Some(path) = self.index_path.as_deref() {
            let now_ms = chrono::Utc::now().timestamp_millis();
            if let Err(e) = self.live_recorder.record(path, &sessions, now_ms) {
                crate::debug_log::log_warn(&format!(
                    "[local-index] live relations not recorded: {e}"
                ));
            }
        }

        let notified = self.notify(&sessions, claude_failed);
        self.first_cycle = false;

        // Serialize once; an unchanged payload is not sent, so idle
        // dashboards don't rerender on every poll.
        let serialized = serde_json::to_string(&sessions).ok();
        // A successful empty result is meaningful: it replaces stale cards
        // after all process-backed sessions exit. Only a failed poll keeps
        // the last payload.
        if session_payload_changed(&mut self.sessions_hash, serialized.as_deref())
            || retained.kept_cards
        {
            self.host.sessions_changed(&sessions, serialized);
        }
        if self.diagnostics.as_ref() != Some(&diagnostics) {
            crate::debug_log::log_info(&format!(
                "Poll: found {} claude processes, {} with CWD",
                diagnostics.claude_processes_found, diagnostics.processes_with_cwd
            ));
            if diagnostics.fda_likely_needed {
                crate::debug_log::log_warn(
                    "Full Disk Access likely needed: processes found but none have readable CWD",
                );
            }
            self.host.diagnostics_changed(&diagnostics);
            self.diagnostics = Some(diagnostics);
        }
        self.host.polled(started_ms, &sessions, notified);
    }

    /// Sends this round's alerts and status notifications. Returns how many
    /// status changes there were to notify about.
    fn notify(&mut self, sessions: &[Session], claude_failed: bool) -> usize {
        // Alert rules first: an error alert delivered natively replaces this
        // poll's "Reply ready" for its session.
        let alerts = self.evaluate_alerts(sessions, claude_failed);
        let delivered_errors =
            send_native_alerts(&alerts, |session, alert| self.host.alert(session, alert));

        let transitions = without_error_endings(
            notification_transitions(&mut self.previous_status, self.first_cycle, sessions),
            &delivered_errors,
        );
        for session in &transitions {
            self.host.status_changed(session);
            let on_cooldown = self
                .last_notification
                .get(&session.session_key)
                .is_some_and(|t| t.elapsed() < NOTIFICATION_COOLDOWN);
            if on_cooldown {
                continue;
            }
            // Only NeedsAttention and WaitingForInput have a text; the
            // transitions hold no other status.
            if let Some(text) = crate::session::notification::notification_text(session) {
                self.host.notification(&text);
                self.host
                    .web_notification(web_notification(session, text).to_string());
            }
            self.last_notification
                .insert(session.session_key.clone(), Instant::now());
        }
        let current: HashSet<&str> = sessions.iter().map(|s| s.session_key.as_str()).collect();
        self.last_notification
            .retain(|key, _| current.contains(key.as_str()));

        for (session, alert) in &alerts {
            let text = crate::session::notification::alert_notification_text(session, alert);
            self.host
                .web_notification(web_alert(session, alert, text).to_string());
        }
        transitions.len()
    }

    /// Evaluates the saved alert rules on this poll. While Claude detection
    /// fails, the kept Claude cards are left out: they repeat an old poll.
    /// The rules keep what they knew about those sessions.
    fn evaluate_alerts(
        &mut self,
        sessions: &[Session],
        claude_failed: bool,
    ) -> Vec<(Session, Alert)> {
        let rules = self.host.alert_rules();
        if let Some(costs) = &self.alert_costs {
            costs.set_wanted(rules.cost);
        }
        let latest_costs = self.alert_costs.as_ref().and_then(|c| c.latest());
        let fresh: Vec<Session>;
        let evaluated = if claude_failed && rules.any() {
            let primary = primary_provider();
            fresh = sessions
                .iter()
                .filter(|s| s.provider != primary)
                .cloned()
                .collect();
            &fresh[..]
        } else {
            sessions
        };
        let mut alerts = Vec::new();
        crate::session::alerts::run_alert_poll(
            &mut self.alerts,
            &rules,
            evaluated,
            latest_costs.as_ref(),
            chrono::Utc::now().timestamp_millis(),
            |session, alert| alerts.push((session.clone(), alert.clone())),
        );
        alerts
    }
}

/// Hand each alert to native delivery (`deliver`, which says whether it
/// was shown). Returns the session keys whose `error` alert was shown.
fn send_native_alerts(
    alerts: &[(Session, Alert)],
    mut deliver: impl FnMut(&Session, &Alert) -> bool,
) -> HashSet<String> {
    let mut shown = HashSet::new();
    for (session, alert) in alerts {
        if deliver(session, alert) && alert.rule == AlertRule::Error {
            shown.insert(alert.session_key.clone());
        }
    }
    shown
}

/// The status notifications of this poll, less "Reply ready" for a session
/// whose `error` alert was shown natively in the same poll: the alert says
/// more, and one turn should not notify twice. An error alert that was not
/// shown (rule or master switch off, cooldown, failed delivery) drops
/// nothing, and with the error rule off nothing changes.
fn without_error_endings<'a>(
    transitions: Vec<&'a Session>,
    shown_errors: &HashSet<String>,
) -> Vec<&'a Session> {
    transitions
        .into_iter()
        .filter(|session| {
            session.status != SessionStatus::WaitingForInput
                || !shown_errors.contains(&session.session_key)
        })
        .collect()
}

/// A status notification with the rule (`alert`, public) and the alert
/// line (`alertText`, metadata: only the rule and its threshold, never a
/// session name or conversation text), so a web client without access to
/// conversations, which gets no `body`, still gets the alert.
fn web_alert(session: &Session, alert: &Alert, text: NotificationText) -> serde_json::Value {
    let mut json = web_notification(session, text);
    json["alert"] = serde_json::json!(alert.rule.as_str());
    json["alertText"] = serde_json::json!(alert.label());
    json
}

/// The notification the WS server broadcasts to web clients. The WS server
/// sends `redactedTitle` instead of `title` when remote clients may not see
/// conversation text (`title` can be the first prompt).
fn web_notification(session: &Session, text: NotificationText) -> serde_json::Value {
    serde_json::json!({
        "title": text.title,
        "redactedTitle": text.redacted_title,
        "body": text.body,
        "sessionId": session.id,
        "sessionKey": session.session_key,
        "provider": session.provider,
        "pid": session.pid,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::alerts::AlertRules;
    use crate::session::enrichment::truncate_string;
    use std::sync::MutexGuard;

    /// Writes down what the engine tells its host.
    #[derive(Default)]
    struct Recorder {
        rules: AlertRules,
        calls: Mutex<Vec<String>>,
    }

    impl Recorder {
        fn note(&self, call: String) {
            self.calls.lock().unwrap().push(call);
        }
        fn take(&self) -> Vec<String> {
            std::mem::take(&mut self.calls.lock().unwrap())
        }
    }

    impl EngineHost for Recorder {
        fn alert_rules(&self) -> AlertRules {
            self.rules.clone()
        }
        fn alert(&self, session: &Session, alert: &Alert) -> bool {
            self.note(format!("alert {} {}", session.id, alert.rule.as_str()));
            true
        }
        fn status_changed(&self, session: &Session) {
            self.note(format!("status {}", session.id));
        }
        fn web_notification(&self, json: String) {
            let json: serde_json::Value = serde_json::from_str(&json).unwrap();
            let kind = if json["alert"].is_null() {
                "status"
            } else {
                "alert"
            };
            self.note(format!(
                "web {kind} {}",
                json["sessionId"].as_str().unwrap()
            ));
        }
        fn sessions_changed(&self, sessions: &[Session], json: Option<String>) {
            assert_eq!(json, serde_json::to_string(sessions).ok());
            let ids: Vec<_> = sessions.iter().map(|s| s.id.as_str()).collect();
            self.note(format!("sessions {}", ids.join(",")));
        }
        fn diagnostics_changed(&self, diagnostics: &DetectionDiagnostics) {
            self.note(format!(
                "diagnostics stale={} providers={}",
                diagnostics.sessions_stale,
                diagnostics.stale_providers.len()
            ));
        }
        fn polled(&self, _: i64, sessions: &[Session], notified: usize) {
            self.note(format!("polled {} {notified}", sessions.len()));
        }
    }

    /// A poller that writes no file. The guard keeps the away index, which a
    /// poll prunes, from its own tests.
    fn poller(rules: AlertRules) -> (Poller<Recorder>, Arc<Recorder>, MutexGuard<'static, ()>) {
        let index = crate::session::away::TEST_INDEX
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let host = Arc::new(Recorder {
            rules,
            ..Recorder::default()
        });
        let detector = Arc::new(Mutex::new(DetectorState::new()));
        let mut poller = Poller::new(detector, host.clone(), None);
        poller.baselines_path = None;
        poller.alert_costs = None;
        (poller, host, index)
    }

    fn found(sessions: &[Session]) -> Result<(Vec<Session>, DetectionDiagnostics), String> {
        Ok((sessions.to_vec(), DetectionDiagnostics::default()))
    }

    #[test]
    fn the_host_hears_only_what_changed() {
        let (mut poller, host, _index) = poller(AlertRules::default());
        let working = [Session::fixture("a", SessionStatus::Working)];
        let waiting = [Session::fixture("a", SessionStatus::NeedsAttention)];

        poller.apply(0, found(&working), false);
        assert_eq!(
            host.take(),
            [
                "sessions a",
                "diagnostics stale=false providers=0",
                "polled 1 0"
            ]
        );
        poller.apply(0, found(&working), false);
        assert_eq!(host.take(), ["polled 1 0"]);

        poller.apply(0, found(&waiting), false);
        assert_eq!(
            host.take(),
            ["status a", "web status a", "sessions a", "polled 1 1"]
        );
        // The status flickers: the host is told, web clients are not again.
        poller.apply(0, found(&working), false);
        host.take();
        poller.apply(0, found(&waiting), false);
        assert_eq!(host.take(), ["status a", "sessions a", "polled 1 1"]);

        // Every session ended: an empty list is a change too.
        poller.apply(0, found(&[]), false);
        assert_eq!(host.take(), ["sessions ", "polled 0 0"]);
    }

    #[test]
    fn failing_detection_keeps_the_cards_and_marks_them() {
        let (mut poller, host, _index) = poller(AlertRules::default());
        let sessions = [Session::fixture("a", SessionStatus::Working)];
        poller.apply(0, found(&sessions), false);
        host.take();

        // Nothing answers: no list is sent, the third failure marks it.
        for _ in 0..2 {
            poller.apply(0, Err("down".into()), false);
        }
        assert!(host.take().is_empty());
        poller.apply(0, Err("down".into()), false);
        assert_eq!(host.take(), ["diagnostics stale=true providers=0"]);

        // Only Claude Code fails: its card stays in the list.
        poller.apply(0, found(&[]), true);
        assert_eq!(
            host.take(),
            [
                "sessions a",
                "diagnostics stale=false providers=1",
                "polled 1 0"
            ]
        );
    }

    #[test]
    fn an_error_alert_goes_out_instead_of_reply_ready() {
        let rules = AlertRules {
            error: true,
            ..AlertRules::default()
        };
        let (mut poller, host, _index) = poller(rules);
        let mut session = Session::fixture("a", SessionStatus::Working);
        session.source_health = Some(crate::session::source::SourceHealth::Fresh);
        poller.apply(0, found(&[session.clone()]), false);
        host.take();
        session.status = SessionStatus::WaitingForInput;
        session.turn_ended_with_error = true;
        poller.apply(0, found(&[session]), false);
        assert_eq!(
            host.take(),
            ["alert a error", "web alert a", "sessions a", "polled 1 0"]
        );
    }

    /// The web notification is the pre-move JSON, built from the same
    /// `notification_text` the engine's `notification.*` data uses.
    #[test]
    fn web_notification_keeps_its_shape_and_uses_project_for_redacted_title() {
        let mut s = Session::fixture("a", SessionStatus::NeedsAttention);
        s.pending_tool_name = Some("Bash".into());
        let text = crate::session::notification::notification_text(&s).unwrap();
        assert_eq!(
            web_notification(&s, text),
            serde_json::json!({
                "title": "investigate",
                "redactedTitle": "project",
                "body": "🔐 name-a: Needs permission for Bash",
                "sessionId": "a",
                "sessionKey": "claudeCode:a",
                "provider": "claudeCode",
                "pid": 4242,
            })
        );
    }

    /// An alert goes to web clients as a status notification does, with the
    /// rule added; its body holds the session name and the alert line only.
    #[test]
    fn web_alert_is_a_notification_with_the_rule() {
        let s = Session::fixture("a", SessionStatus::WaitingForInput);
        let alert = crate::session::alerts::Alert {
            rule: crate::session::alerts::AlertRule::Error,
            session_key: s.session_key.clone(),
            session_id: s.id.clone(),
            provider: s.provider,
            status: s.status.clone(),
            since_ms: None,
            minutes: None,
            cost_usd: None,
            threshold_usd: None,
        };
        let text = crate::session::notification::alert_notification_text(&s, &alert);
        assert_eq!(
            web_alert(&s, &alert, text),
            serde_json::json!({
                "title": "investigate",
                "redactedTitle": "project",
                "body": "name-a: Turn ended with an error",
                "sessionId": "a",
                "sessionKey": "claudeCode:a",
                "provider": "claudeCode",
                "pid": 4242,
                "alert": "error",
                "alertText": "Turn ended with an error",
            })
        );
    }

    /// An error ending notifies once: the `error` alert, not also "Reply
    /// ready". With the error rule off, "Reply ready" is sent as before.
    #[test]
    fn an_error_alert_replaces_reply_ready_for_its_session_in_that_poll() {
        use crate::session::alerts::{AlertRules, AlertState};
        let mut working = Session::fixture("a", SessionStatus::Working);
        working.source_health = Some(crate::session::source::SourceHealth::Fresh);
        let mut errored = Session::fixture("a", SessionStatus::WaitingForInput);
        errored.turn_ended_with_error = true;
        errored.source_health = Some(crate::session::source::SourceHealth::Fresh);
        let mut other = Session::fixture("b", SessionStatus::WaitingForInput);
        other.source_health = Some(crate::session::source::SourceHealth::Fresh);
        let other_working = Session::fixture("b", SessionStatus::Working);
        let polls = [
            vec![working.clone(), other_working.clone()],
            vec![errored.clone(), other.clone()],
        ];

        let sent = |rules: AlertRules, shown: bool| {
            let mut previous = HashMap::new();
            let mut state = AlertState::default();
            let mut sent = Vec::new();
            for (i, sessions) in polls.iter().enumerate() {
                let mut alerts = Vec::new();
                crate::session::alerts::run_alert_poll(
                    &mut state,
                    &rules,
                    sessions,
                    None,
                    1_767_225_600_000 + i as i64 * 60_000,
                    |s, a| alerts.push((s.clone(), a.clone())),
                );
                let shown_errors = send_native_alerts(&alerts, |_, _| shown);
                let replies: Vec<String> = without_error_endings(
                    notification_transitions(&mut previous, i == 0, sessions),
                    &shown_errors,
                )
                .iter()
                .map(|s| s.session_key.clone())
                .collect();
                sent.push((replies, alerts.len()));
            }
            sent
        };

        let error_on = AlertRules {
            error: true,
            ..AlertRules::default()
        };
        let on = sent(error_on.clone(), true);
        assert_eq!(on[1], (vec!["claudeCode:b".to_string()], 1));
        // The alert was not shown (switch off, cooldown, failure): the
        // "Reply ready" still goes.
        let held = sent(error_on, false);
        assert_eq!(
            held[1],
            (
                vec!["claudeCode:a".to_string(), "claudeCode:b".to_string()],
                1
            )
        );
        let off = sent(AlertRules::default(), true);
        assert_eq!(
            off[1],
            (
                vec!["claudeCode:a".to_string(), "claudeCode:b".to_string()],
                0
            )
        );
    }

    #[test]
    fn stale_mark_turns_on_after_failed_polls_in_a_row() {
        let mut tracker = StaleTracker::default();
        for _ in 1..STALE_AFTER_FAILED_POLLS {
            assert_eq!(tracker.record(false), None, "too few failures");
        }
        assert_eq!(tracker.record(false), Some(true), "the Nth failure marks");
        assert_eq!(tracker.record(false), None, "no repeat while stale");
        assert_eq!(tracker.record(true), Some(false), "a good poll clears");
        assert_eq!(tracker.record(true), None);
    }

    fn with_provider(id: &str, provider: SessionProvider) -> Session {
        let mut s = Session::fixture(id, SessionStatus::Working);
        s.provider = provider;
        s.session_key = crate::session::SessionIdentity::new(provider, id).key();
        s
    }

    fn keys(sessions: &[Session]) -> Vec<&str> {
        sessions.iter().map(|s| s.session_key.as_str()).collect()
    }

    /// A card of the primary provider (Claude Code), whose cards are kept.
    fn kept(id: &str) -> Session {
        with_provider(id, primary_provider())
    }

    /// A card of the first other provider (Codex), which still answers.
    fn other(id: &str) -> Session {
        let other = crate::session::adapters::registry()
            .adapters()
            .find(|a| !a.capabilities().primary)
            .expect("a provider that is not primary")
            .provider();
        with_provider(id, other)
    }

    #[test]
    fn claude_cards_stay_while_only_claude_detection_fails() {
        let mut keep = ClaudeRetention::default();
        let mut good = vec![kept("a"), other("b")];
        assert!(!keep.apply(&mut good, false).stale);

        // Claude fails; Codex still answers. The Claude card stays.
        for poll in 1..=STALE_AFTER_FAILED_POLLS {
            let mut partial = vec![other("b")];
            let stale = keep.apply(&mut partial, true).stale;
            assert_eq!(keys(&partial), ["codex:b", "claudeCode:a"], "poll {poll}");
            assert_eq!(stale, poll == STALE_AFTER_FAILED_POLLS, "poll {poll}");
            // Roadmap M2: a kept card is uncertain once Claude stays unreadable.
            assert_eq!(partial[1].is_uncertain(), stale, "poll {poll}");
            if stale {
                assert_eq!(partial[1].status, SessionStatus::Connecting);
                let mut prev =
                    HashMap::from([(partial[1].session_key.clone(), SessionStatus::Working)]);
                assert!(notification_transitions(&mut prev, false, &partial[1..]).is_empty());
            }
        }

        // Claude answers again: its fresh list replaces the kept one.
        let mut back = vec![kept("c")];
        assert!(!keep.apply(&mut back, false).stale, "the mark clears");
        assert_eq!(keys(&back), ["claudeCode:c"]);
        let mut partial = vec![];
        keep.apply(&mut partial, true);
        assert_eq!(keys(&partial), ["claudeCode:c"], "the new list is kept");
    }

    #[test]
    fn kept_claude_cards_never_show_live_and_are_always_emitted() {
        let mut keep = ClaudeRetention::default();
        let mut good = vec![kept("a")];
        good[0].source_health = Some(crate::session::source::SourceHealth::Fresh);
        let first = keep.apply(&mut good, false);
        assert!(!first.kept_cards);
        assert_eq!(
            good[0].source_health,
            Some(crate::session::source::SourceHealth::Fresh)
        );

        let mut partial = vec![other("b")];
        let retained = keep.apply(&mut partial, true);
        assert!(retained.kept_cards, "emit even if the payload is unchanged");
        assert_eq!(
            partial[1].source_health,
            Some(crate::session::source::SourceHealth::Stale),
            "a kept card is not LIVE"
        );

        let mut nothing_kept = ClaudeRetention::default();
        let mut partial = vec![other("b")];
        assert!(!nothing_kept.apply(&mut partial, true).kept_cards);
    }

    #[test]
    fn polls_that_returned_nothing_count_toward_the_claude_mark() {
        let mut keep = ClaudeRetention::default();
        let mut good = vec![kept("a")];
        keep.apply(&mut good, false);
        for _ in 1..STALE_AFTER_FAILED_POLLS {
            keep.record_failed_poll();
        }
        let mut partial = vec![other("b")];
        assert!(
            keep.apply(&mut partial, true).stale,
            "third failure in a row"
        );
        assert_eq!(keys(&partial), ["codex:b", "claudeCode:a"]);
    }

    #[test]
    fn stale_providers_are_left_out_of_the_json_while_empty() {
        let fresh = serde_json::to_value(crate::session::DetectionDiagnostics::default()).unwrap();
        assert!(fresh.get("staleProviders").is_none());
        let marked = crate::session::DetectionDiagnostics {
            stale_providers: vec![primary_provider()],
            ..Default::default()
        };
        let json = serde_json::to_value(&marked).unwrap();
        assert_eq!(json["staleProviders"], serde_json::json!(["claudeCode"]));
    }

    #[test]
    fn a_good_poll_restarts_the_failure_count() {
        let mut tracker = StaleTracker::default();
        for _ in 1..STALE_AFTER_FAILED_POLLS {
            assert_eq!(tracker.record(false), None);
        }
        assert_eq!(tracker.record(true), None, "was never stale");
        for _ in 1..STALE_AFTER_FAILED_POLLS {
            assert_eq!(tracker.record(false), None, "count started over");
        }
        assert_eq!(tracker.record(false), Some(true));
    }

    #[test]
    fn stale_diagnostics_keep_the_last_good_ones_and_mark_them() {
        let last = crate::session::DetectionDiagnostics {
            claude_processes_found: 2,
            processes_with_cwd: 0,
            fda_likely_needed: true,
            ..Default::default()
        };
        let stale = stale_diagnostics(Some(&last));
        assert!(stale.sessions_stale);
        assert!(stale.fda_likely_needed, "the FDA banner keeps its state");
        assert_eq!(stale.claude_processes_found, 2);
        assert!(stale_diagnostics(None).sessions_stale);

        let json = serde_json::to_value(&stale).unwrap();
        assert_eq!(json["sessionsStale"], true, "the frontend reads camelCase");
        let fresh = serde_json::to_value(crate::session::DetectionDiagnostics::default()).unwrap();
        assert!(
            fresh.get("sessionsStale").is_none(),
            "left out while false, so CLI JSON is unchanged"
        );
    }

    #[test]
    fn empty_session_payload_after_nonempty_payload_is_emitted_as_change() {
        let nonempty = serde_json::to_string(&serde_json::json!([
            {"sessionKey": "claudeCode:stale", "status": "working"}
        ]))
        .unwrap();
        let empty = serde_json::to_string(&serde_json::json!([])).unwrap();
        let mut previous_hash = None;

        assert!(session_payload_changed(
            &mut previous_hash,
            Some(nonempty.as_str())
        ));
        assert!(session_payload_changed(
            &mut previous_hash,
            Some(empty.as_str())
        ));
        assert!(!session_payload_changed(
            &mut previous_hash,
            Some(empty.as_str())
        ));
        assert_eq!(empty, "[]");
    }

    #[test]
    fn test_truncate_string_no_truncation() {
        assert_eq!(truncate_string("hello", 10), "hello");
    }

    #[test]
    fn test_truncate_string_exact_boundary() {
        assert_eq!(truncate_string("hello", 5), "hello");
    }

    #[test]
    fn test_truncate_string_over_boundary() {
        assert_eq!(truncate_string("hello world", 5), "hello...");
    }

    #[test]
    fn test_truncate_string_empty() {
        assert_eq!(truncate_string("", 10), "");
    }

    #[test]
    fn test_truncate_string_zero_max() {
        assert_eq!(truncate_string("hello", 0), "...");
        assert!(!truncate_string("hello", 0).contains('h'));
    }

    #[test]
    fn test_truncate_string_single_char_limit() {
        assert_eq!(truncate_string("hello", 1), "h...");
    }

    #[test]
    fn test_truncate_string_utf8_accented() {
        // "héllo" has 5 chars — truncating to 3 gives "hél..."
        assert_eq!(truncate_string("héllo", 3), "hél...");
    }

    #[test]
    fn test_truncate_string_utf8_cjk() {
        // Each CJK char is 1 Unicode scalar value
        assert_eq!(truncate_string("你好世界", 2), "你好...");
    }

    #[test]
    fn test_truncate_string_utf8_emoji() {
        // Emoji counts as 1 char in .chars()
        assert_eq!(truncate_string("Hello 👋 World", 7), "Hello 👋...");
    }
}
