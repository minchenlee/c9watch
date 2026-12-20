use crate::session::enrichment::enrich_detected_sessions;
pub use crate::session::enrichment::{detect_and_enrich_sessions, truncate_string, Session};
use crate::session::transitions::notification_transitions;

use crate::session::{DetectorState, SessionProvider, SessionStatus};
use std::collections::hash_map::DefaultHasher;
use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager};
#[cfg(not(target_os = "macos"))]
use tauri_plugin_notification::NotificationExt;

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
fn stale_diagnostics(
    last: Option<&crate::session::DetectionDiagnostics>,
) -> crate::session::DetectionDiagnostics {
    crate::session::DetectionDiagnostics {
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

/// Store `diagnostics` for late listeners and emit `diagnostic-update`.
fn publish_diagnostics(app_handle: &AppHandle, diagnostics: &crate::session::DetectionDiagnostics) {
    if let Some(latest) = app_handle.try_state::<LatestDiagnostics>() {
        if let Ok(mut latest) = latest.0.lock() {
            *latest = diagnostics.clone();
        }
    }
    if let Err(e) = app_handle.emit("diagnostic-update", diagnostics) {
        crate::debug_log::log_error(&format!("Failed to emit diagnostic-update: {}", e));
    }
}

/// The diagnostics from the latest poll, for pages that start listening for
/// `diagnostic-update` after it was emitted.
#[derive(Default)]
pub struct LatestDiagnostics(pub Mutex<crate::session::DetectionDiagnostics>);
/// Writes down the repository `HEAD` of each session seen for the first
/// time. Sessions already running at the first poll are only remembered:
/// their start was missed, and the base would already hold their work.
fn record_new_baselines(seen: &mut HashSet<String>, sessions: &[Session], first_cycle: bool) {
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
    let Some(path) = crate::session::changes::default_baselines_path() else {
        return;
    };
    thread::spawn(move || {
        if let Err(error) = crate::session::changes::record_baselines(&path, &fresh) {
            crate::debug_log::log_warn(&format!("Review base not written: {error}"));
        }
    });
}

/// Start the background polling loop
///
/// This function spawns a background thread that:
/// 1. Detects active sessions every 3.5 seconds, and sooner when a harness
///    writes a record (`session::file_events`)
/// 2. Enriches them with status information
/// 3. Tracks status transitions and fires notifications
/// 4. Emits "sessions-updated" events to the frontend
/// 5. Broadcasts session data to WebSocket clients
pub fn start_polling(
    app: AppHandle,
    detector: Arc<Mutex<DetectorState>>,
    sessions_tx: tokio::sync::broadcast::Sender<String>,
    notifications_tx: tokio::sync::broadcast::Sender<String>,
) {
    thread::spawn(move || {
        let app_handle = Arc::new(app);
        let poll_interval = Duration::from_millis(3500);

        // Track previous status for each session
        let mut previous_status: HashMap<String, SessionStatus> = HashMap::new();

        // Track last notification time per session to prevent duplicates.
        // If status flickers (Working → Ready → Working → Ready), this cooldown
        // ensures we don't fire the same notification twice within a short window.
        let mut last_notification_time: HashMap<String, Instant> = HashMap::new();
        let notification_cooldown = Duration::from_secs(30);

        // Track if this is the first poll cycle
        let mut is_first_cycle = true;

        let mut prev_diagnostics: Option<crate::session::DetectionDiagnostics> = None;
        let mut prev_sessions_hash: Option<u64> = None;
        // Marks the list stale after detection fails several polls in a
        // row; the cards stay (issue #131 follow-up).
        let mut stale_tracker = StaleTracker::default();
        // Keeps the Claude cards while only Claude detection fails.
        let mut claude_retention = ClaudeRetention::default();
        // Alert rules (M11): which alerts were sent, and the session costs,
        // read on their own thread only while the cost rule is on.
        let mut alert_state = crate::session::alerts::AlertState::default();
        // Sessions whose start c9watch saw: their repository's HEAD is
        // written down as the review's base (`baselines.json`).
        let mut baseline_seen: HashSet<String> = HashSet::new();
        // Writes the live sessions' relations, repository and tool into
        // the local index while they are live (`local_index::relations`).
        let mut live_recorder = crate::session::local_index::relations::LiveRecorder::default();
        let index_path = crate::session::local_index::default_index_path();
        let alert_costs = crate::session::alerts::CostReader::for_user_home()
            .map_err(|e| crate::debug_log::log_warn(&format!("Alert rules: {e}")))
            .ok();

        // Ends the wait between two polls when a harness writes a record.
        let mut file_events = crate::session::file_events::ChangeSignal::for_user_home();

        loop {
            // Lock the shared DetectorState only for the detection step itself,
            // then drop the guard BEFORE the slow enrichment pass so other call
            // sites (Tauri commands, focus handler) aren't blocked.
            let detect_result = {
                let mut state = match detector.lock() {
                    Ok(g) => g,
                    Err(poisoned) => poisoned.into_inner(),
                };
                let result = state.detect();
                let claude_failed = state.failed_providers().contains(&primary_provider());
                (result, claude_failed)
            };
            let (detect_result, claude_failed) = detect_result;

            let enriched = match detect_result {
                Ok((detected, diag)) => enrich_detected_sessions(detected, diag),
                Err(e) => Err(format!("Detect failed: {}", e)),
            };

            match enriched {
                Ok((mut sessions, mut diagnostics)) => {
                    // Claude failed but another provider answered: keep the
                    // last Claude cards, and after several failures mark
                    // them stale. The mark clears when Claude answers.
                    let retained = claude_retention.apply(&mut sessions, claude_failed);
                    if retained.stale {
                        diagnostics.stale_providers = vec![primary_provider()];
                    }
                    // A good poll clears the stale mark: `diagnostics` comes
                    // from detection with `sessions_stale` false, so it
                    // differs from a stale `prev_diagnostics` and is emitted.
                    stale_tracker.record(true);
                    // Track current session IDs to clean up stale entries
                    let current_session_ids: HashSet<String> =
                        sessions.iter().map(|s| s.session_key.clone()).collect();

                    crate::session::away::refresh_index(&sessions);
                    record_new_baselines(&mut baseline_seen, &sessions, is_first_cycle);
                    if let Some(path) = index_path.as_deref() {
                        let now_ms = chrono::Utc::now().timestamp_millis();
                        if let Err(e) = live_recorder.record(path, &sessions, now_ms) {
                            crate::debug_log::log_warn(&format!(
                                "[local-index] live relations not recorded: {e}"
                            ));
                        }
                    }

                    // Alert rules first: an error alert delivered natively
                    // replaces this poll's "Reply ready" for its session.
                    let alerts = evaluate_alerts(
                        &app_handle,
                        &mut alert_state,
                        alert_costs.as_ref(),
                        &sessions,
                        claude_failed,
                    );
                    let delivered_errors = send_native_alerts(&alerts, |session, alert| {
                        crate::notifications::notify_alert(&app_handle, session, alert)
                    });

                    // Process status transitions and fire notifications
                    for session in without_error_endings(
                        notification_transitions(&mut previous_status, is_first_cycle, &sessions),
                        &delivered_errors,
                    ) {
                        crate::notifications::notify(&app_handle, session);
                        // Check cooldown to prevent duplicate notifications
                        // from status flickering across poll cycles
                        let on_cooldown = last_notification_time
                            .get(&session.session_key)
                            .map(|t| t.elapsed() < notification_cooldown)
                            .unwrap_or(false);

                        if !on_cooldown {
                            fire_notification(&app_handle, &notifications_tx, session);
                            last_notification_time
                                .insert(session.session_key.clone(), Instant::now());
                        }
                    }
                    is_first_cycle = false;
                    last_notification_time.retain(|id, _| current_session_ids.contains(id));

                    for (session, alert) in &alerts {
                        fire_alert(&notifications_tx, session, alert);
                    }

                    // Serialize once; skip emit/broadcast when payload is unchanged
                    // so idle dashboards don't rerender every poll cycle.
                    let serialized = serde_json::to_string(&sessions).ok();
                    let changed =
                        session_payload_changed(&mut prev_sessions_hash, serialized.as_deref())
                            || retained.kept_cards;
                    if changed {
                        #[cfg(target_os = "macos")]
                        crate::macos_widget::publish(&sessions);
                        // A successful empty result is meaningful: it replaces
                        // stale cards after all process-backed sessions exit.
                        // Only the Err branch below retains the last payload.
                        if let Err(e) = app_handle.emit("sessions-updated", &sessions) {
                            crate::debug_log::log_error(&format!(
                                "Failed to emit sessions-updated: {}",
                                e
                            ));
                        }
                        if let Some(json) = serialized {
                            let _ = sessions_tx.send(json);
                        }
                    }

                    // Emit diagnostics only when changed
                    if prev_diagnostics.as_ref() != Some(&diagnostics) {
                        crate::debug_log::log_info(&format!(
                            "Poll: found {} claude processes, {} with CWD",
                            diagnostics.claude_processes_found, diagnostics.processes_with_cwd
                        ));
                        if diagnostics.fda_likely_needed {
                            crate::debug_log::log_warn(
                                "Full Disk Access likely needed: processes found but none have readable CWD",
                            );
                        }
                        publish_diagnostics(&app_handle, &diagnostics);
                        prev_diagnostics = Some(diagnostics);
                    }
                }
                Err(e) => {
                    crate::debug_log::log_error(&format!("Error detecting sessions: {}", e));
                    // Keep the last session list (an empty one would hide
                    // live sessions), but mark it stale after several
                    // failures so dead sessions are not trusted as live.
                    claude_retention.record_failed_poll();
                    if stale_tracker.record(false) == Some(true) {
                        let stale = stale_diagnostics(prev_diagnostics.as_ref());
                        publish_diagnostics(&app_handle, &stale);
                        prev_diagnostics = Some(stale);
                    }
                    // Continue polling even on error
                }
            }

            // Until the next poll is due, or sooner when a harness writes
            // a record (`session::file_events`).
            file_events.wait(poll_interval);
        }
    });
}

/// Fire a notification for a status transition
#[cfg_attr(target_os = "macos", allow(unused_variables))]
fn fire_notification(
    app_handle: &AppHandle,
    notifications_tx: &tokio::sync::broadcast::Sender<String>,
    session: &Session,
) {
    // Only NeedsAttention and WaitingForInput have a text; the caller's
    // transitions send no other status.
    let Some(text) = crate::session::notification::notification_text(session) else {
        return;
    };

    // Fire native notification via Tauri plugin
    // Note: Notifications work in production builds (.app) but may not appear in dev mode
    #[cfg(not(target_os = "macos"))]
    if let Err(e) = app_handle
        .notification()
        .builder()
        .title(&text.title)
        .body(&text.body)
        .show()
    {
        crate::debug_log::log_error(&format!("Failed to show notification: {}", e));
    }

    // Broadcast to WebSocket clients for web notifications
    let ws_notification = web_notification(session, text);
    if let Ok(json) = serde_json::to_string(&ws_notification) {
        let _ = notifications_tx.send(json);
    }
}

/// Evaluate the saved alert rules on this poll. The caller sends each
/// alert through the notifications: native (`notifications::notify_alert`,
/// with the master switch and cooldown), and the same broadcast to web
/// clients as a status notification ([`fire_alert`]).
///
/// While Claude detection fails, the kept Claude cards are left out: they
/// repeat an old poll. The rules keep what they knew about those sessions.
fn evaluate_alerts(
    app_handle: &AppHandle,
    state: &mut crate::session::alerts::AlertState,
    costs: Option<&crate::session::alerts::CostReader>,
    sessions: &[Session],
    claude_failed: bool,
) -> Vec<(Session, crate::session::alerts::Alert)> {
    let rules = crate::notifications::alert_rules(app_handle);
    if let Some(costs) = costs {
        costs.set_wanted(rules.cost);
    }
    let latest_costs = costs.and_then(|c| c.latest());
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
        state,
        &rules,
        evaluated,
        latest_costs.as_ref(),
        chrono::Utc::now().timestamp_millis(),
        |session, alert| alerts.push((session.clone(), alert.clone())),
    );
    alerts
}

/// Hand each alert to native delivery (`deliver`, which says whether it
/// was shown). Returns the session keys whose `error` alert was shown.
fn send_native_alerts(
    alerts: &[(Session, crate::session::alerts::Alert)],
    mut deliver: impl FnMut(&Session, &crate::session::alerts::Alert) -> bool,
) -> HashSet<String> {
    let mut shown = HashSet::new();
    for (session, alert) in alerts {
        if deliver(session, alert) && alert.rule == crate::session::alerts::AlertRule::Error {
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

/// The web broadcast of an alert. The native notification goes through
/// `notifications::notify_alert` on every platform.
fn fire_alert(
    notifications_tx: &tokio::sync::broadcast::Sender<String>,
    session: &Session,
    alert: &crate::session::alerts::Alert,
) {
    let text = crate::session::notification::alert_notification_text(session, alert);
    if let Ok(json) = serde_json::to_string(&web_alert(session, alert, text)) {
        let _ = notifications_tx.send(json);
    }
}

/// A status notification with the rule (`alert`, public) and the alert
/// line (`alertText`, metadata: only the rule and its threshold, never a
/// session name or conversation text), so a web client without access to
/// conversations, which gets no `body`, still gets the alert.
fn web_alert(
    session: &Session,
    alert: &crate::session::alerts::Alert,
    text: crate::session::notification::NotificationText,
) -> serde_json::Value {
    let mut json = web_notification(session, text);
    json["alert"] = serde_json::json!(alert.rule.as_str());
    json["alertText"] = serde_json::json!(alert.label());
    json
}

/// The notification the WS server broadcasts to web clients. The WS server
/// sends `redactedTitle` instead of `title` when remote clients may not see
/// conversation text (`title` can be the first prompt).
fn web_notification(
    session: &Session,
    text: crate::session::notification::NotificationText,
) -> serde_json::Value {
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
