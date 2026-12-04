//! Event contract shared by `c9watch watch` and `c9watch wait`.
//!
//! [`diff_sessions`] compares the previous poll with the current one and
//! returns the events. [`wait_outcome`] decides whether a `wait` condition is
//! met by one event. Both are pure; the polling loops live in `cli/mod.rs`.
//! The JSON fields are documented in `docs/cli-events.md`.

use crate::session::SessionStatus;
use clap::ValueEnum;
use std::collections::{HashMap, HashSet};

/// Version of the event line format. Bump only for breaking changes; new
/// fields can be added without a bump.
pub const EVENT_SCHEMA: u32 = 1;

/// Exit code when `wait --timeout` runs out (same as `timeout(1)`).
pub const EXIT_TIMEOUT: i32 = 124;
/// Exit code when the session reference matches no live session, or more than
/// one. 2 until v0.12.0 (the same as a usage error); 4 from contract v1.
pub const EXIT_NOT_FOUND: i32 = 4;
/// Exit code when the session stops before a `needs-input` condition is met.
pub const EXIT_ENDED_FIRST: i32 = 3;

/// What `watch` and `wait` know about one session in one poll.
#[derive(Debug, Clone, PartialEq)]
pub struct Snapshot {
    pub key: String,
    pub id: String,
    pub status: SessionStatus,
    pub pending_tool: Option<String>,
    /// c9watch cannot tell the status (`statusCertainty: "uncertain"`).
    pub uncertain: bool,
    /// The last status that was certain, kept across uncertain polls by
    /// [`diff_sessions`] (as the notification gate keeps it). Set `None`
    /// when building a snapshot.
    pub last_certain: Option<SessionStatus>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EventKind {
    /// First time the session is seen.
    Started,
    /// Status or pending tool changed.
    StatusChanged,
    /// The session is no longer active.
    Stopped,
}

impl EventKind {
    pub fn as_str(self) -> &'static str {
        match self {
            EventKind::Started => "started",
            EventKind::StatusChanged => "status_changed",
            EventKind::Stopped => "stopped",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Change {
    pub kind: EventKind,
    pub key: String,
    pub id: String,
    /// Current status; `None` for `stopped`.
    pub status: Option<SessionStatus>,
    /// Status in the previous poll; `None` for `started`.
    pub previous_status: Option<SessionStatus>,
    /// The current status is uncertain: it meets no `done` or
    /// `needs-input` condition.
    pub uncertain: bool,
    /// The last certain status before this poll; `None` when there was
    /// none. `wait --until done` reads it, so a session that went from
    /// Working through an uncertain spell to idle is done.
    pub previous_certain: Option<SessionStatus>,
}

/// Compare the previous poll with `current` and update `prev` in place.
///
/// Events come in the order of `current`, then `stopped` events sorted by key.
/// With `include_started = false` a new session is recorded silently.
pub fn diff_sessions(
    prev: &mut HashMap<String, Snapshot>,
    current: Vec<Snapshot>,
    include_started: bool,
) -> Vec<Change> {
    let mut changes = Vec::new();
    let mut seen = HashSet::new();
    for mut snap in current {
        seen.insert(snap.key.clone());
        let previous_certain = prev.get(&snap.key).and_then(|old| old.last_certain.clone());
        snap.last_certain = if snap.uncertain {
            previous_certain.clone()
        } else {
            Some(snap.status.clone())
        };
        match prev.get(&snap.key) {
            None if include_started => changes.push(Change {
                kind: EventKind::Started,
                key: snap.key.clone(),
                id: snap.id.clone(),
                status: Some(snap.status.clone()),
                previous_status: None,
                uncertain: snap.uncertain,
                previous_certain: None,
            }),
            None => {}
            Some(old)
                if old.status != snap.status
                    || old.pending_tool != snap.pending_tool
                    || old.uncertain != snap.uncertain =>
            {
                changes.push(Change {
                    kind: EventKind::StatusChanged,
                    key: snap.key.clone(),
                    id: snap.id.clone(),
                    status: Some(snap.status.clone()),
                    previous_status: Some(old.status.clone()),
                    uncertain: snap.uncertain,
                    previous_certain,
                })
            }
            Some(_) => {}
        }
        prev.insert(snap.key.clone(), snap);
    }

    let mut gone: Vec<String> = prev
        .keys()
        .filter(|key| !seen.contains(*key))
        .cloned()
        .collect();
    gone.sort();
    for key in gone {
        if let Some(old) = prev.remove(&key) {
            changes.push(Change {
                kind: EventKind::Stopped,
                key,
                id: old.id,
                status: None,
                previous_status: Some(old.status),
                uncertain: false,
                previous_certain: old.last_certain,
            });
        }
    }
    changes
}

/// Event line for `watch` and `wait`. `session` is the session payload
/// (compact or full); `provider` comes from the live session when known.
pub fn event_json(
    change: &Change,
    provider: Option<serde_json::Value>,
    session: Option<serde_json::Value>,
    timestamp: &str,
) -> serde_json::Value {
    let mut line = serde_json::json!({
        "schema": EVENT_SCHEMA,
        "event": change.kind.as_str(),
        "sessionId": change.id,
        "sessionKey": change.key,
        "timestamp": timestamp,
    });
    let obj = line.as_object_mut().expect("json object");
    if let Some(status) = &change.status {
        obj.insert("status".into(), serde_json::json!(status));
    }
    if let Some(previous) = &change.previous_status {
        obj.insert("previousStatus".into(), serde_json::json!(previous));
    }
    if let Some(provider) = provider {
        obj.insert("provider".into(), provider);
    }
    if let Some(session) = session {
        obj.insert("session".into(), session);
    }
    line
}

/// `watch` flags that turn on the alert rules (`alert` lines). Every rule
/// is off unless its flag is given. They do not read the app's settings.
#[derive(clap::Args, Debug, Clone, Default)]
pub struct AlertArgs {
    /// Add an `alert` line when a Working session has written no new record
    /// for this many minutes (1-180)
    #[arg(long, value_name = "MINUTES", value_parser = parse_alert_stalled)]
    pub alert_stalled: Option<u32>,

    /// Add an `alert` line when a session has waited for you for this many
    /// minutes (1-1440)
    #[arg(long, value_name = "MINUTES", value_parser = parse_alert_waiting)]
    pub alert_waiting: Option<u32>,

    /// Add an `alert` line when a session's cost goes over this many US
    /// dollars (0.01-10000; Claude Code, Codex and Pi). Reads the cost
    /// records every 60 s, as `c9watch cost` does
    #[arg(long, value_name = "USD", value_parser = parse_alert_cost)]
    pub alert_cost: Option<f64>,

    /// Add an `alert` line when a turn ends with an error (Claude Code, Pi)
    #[arg(long)]
    pub alert_error: bool,
}

/// `--alert-stalled`: whole minutes within the rule's bounds. Anything else
/// is a usage error (exit 2, contract v1), reported by the argument parser.
fn parse_alert_stalled(value: &str) -> Result<u32, String> {
    parse_minutes(value, crate::session::alerts::STALLED_MINUTES)
}

/// `--alert-waiting`: as [`parse_alert_stalled`], with its own bounds.
fn parse_alert_waiting(value: &str) -> Result<u32, String> {
    parse_minutes(value, crate::session::alerts::WAITING_MINUTES)
}

fn parse_minutes(value: &str, range: std::ops::RangeInclusive<u32>) -> Result<u32, String> {
    value
        .trim()
        .parse::<u32>()
        .ok()
        .filter(|minutes| range.contains(minutes))
        .ok_or_else(|| {
            format!(
                "expected whole minutes from {} to {}",
                range.start(),
                range.end()
            )
        })
}

/// `--alert-cost`: US dollars within the rule's bounds.
fn parse_alert_cost(value: &str) -> Result<f64, String> {
    use crate::session::alerts::{COST_USD_MAX, COST_USD_MIN};
    value
        .trim()
        .parse::<f64>()
        .ok()
        .filter(|usd| usd.is_finite() && (COST_USD_MIN..=COST_USD_MAX).contains(usd))
        .ok_or_else(|| format!("expected US dollars from {COST_USD_MIN} to {COST_USD_MAX}"))
}

impl AlertArgs {
    /// The rules these flags turn on, checked against their bounds (the
    /// flags' parsers already did; this keeps the two in step).
    pub fn rules(&self) -> Result<crate::session::alerts::AlertRules, String> {
        let defaults = crate::session::alerts::AlertRules::default();
        let rules = crate::session::alerts::AlertRules {
            stalled: self.alert_stalled.is_some(),
            stalled_minutes: self.alert_stalled.unwrap_or(defaults.stalled_minutes),
            waiting: self.alert_waiting.is_some(),
            waiting_minutes: self.alert_waiting.unwrap_or(defaults.waiting_minutes),
            cost: self.alert_cost.is_some(),
            cost_usd: self.alert_cost.unwrap_or(defaults.cost_usd),
            error: self.alert_error,
        };
        rules.validate()?;
        Ok(rules)
    }
}

/// The cost reader of `watch --alert-cost`: the user's home and the
/// Claude Code cost cache that `c9watch cost` uses.
pub fn alert_cost_reader() -> Result<crate::session::alerts::CostReader, String> {
    let reader = crate::session::alerts::CostReader::for_user_home()?;
    reader.set_wanted(true);
    Ok(reader)
}

/// The condition `wait --until` waits for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum Until {
    /// The session is not Working. Met at once when it is not Working already.
    Done,
    /// The session needs you: NeedsAttention or WaitingForInput.
    NeedsInput,
    /// The session stops (a `stopped` event).
    #[value(alias = "stopped")]
    Ended,
    /// Any `status_changed` or `stopped` event after the first poll.
    AnyChange,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WaitOutcome {
    /// The condition is met: print the event, exit 0.
    Met,
    /// The session stopped first and can never meet the condition: print the
    /// event, exit [`EXIT_ENDED_FIRST`].
    EndedFirst,
}

/// Whether `change` (an event of the waited-for session) ends a `wait`.
pub fn wait_outcome(until: Until, change: &Change) -> Option<WaitOutcome> {
    let needs_input = matches!(
        change.status,
        Some(SessionStatus::NeedsAttention | SessionStatus::WaitingForInput)
    );
    let not_working = change
        .status
        .as_ref()
        .is_some_and(|s| *s != SessionStatus::Working);
    // An uncertain status says nothing about the session (roadmap M2).
    let needs_input = needs_input && !change.uncertain;
    let not_working = not_working && !change.uncertain;
    let met = match (until, change.kind) {
        (Until::NeedsInput, EventKind::Started | EventKind::StatusChanged) => needs_input,
        (Until::NeedsInput, EventKind::Stopped) => return Some(WaitOutcome::EndedFirst),
        (Until::Done, EventKind::Started) => not_working,
        // From Working, or from a session that has been uncertain since the
        // wait started (a certain non-Working start meets `done` at once).
        // The last certain status counts, not the uncertain poll before.
        (Until::Done, EventKind::StatusChanged) => {
            not_working && matches!(change.previous_certain, None | Some(SessionStatus::Working))
        }
        // A session that stops has stopped working.
        (Until::Done, EventKind::Stopped) => true,
        (Until::Ended, kind) => kind == EventKind::Stopped,
        (Until::AnyChange, kind) => kind != EventKind::Started,
    };
    met.then_some(WaitOutcome::Met)
}

/// Resolve a `wait` reference against the live sessions.
///
/// Accepts the same forms as the other commands: a provider-scoped key
/// (`codex:abc…`), a full session id, or a unique prefix of either. A
/// `provider:` prefix limits the match to that provider's keys.
pub fn resolve_live_session(reference: &str, live: &[Snapshot]) -> Result<String, String> {
    let reference = reference.trim();
    if reference.is_empty() {
        return Err("session reference is empty".to_string());
    }
    if let Some(s) = live
        .iter()
        .find(|s| s.key == reference || s.id == reference)
    {
        return Ok(s.key.clone());
    }
    let matches: Vec<&Snapshot> = live
        .iter()
        .filter(|s| s.key.starts_with(reference) || s.id.starts_with(reference))
        .collect();
    match matches.as_slice() {
        [one] => Ok(one.key.clone()),
        [] => Err(format!("No live session matches '{}'", reference)),
        many => Err(format!(
            "Ambiguous session reference '{}' matches {} live sessions",
            reference,
            many.len()
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use SessionStatus::*;

    fn snap(key: &str, status: SessionStatus) -> Snapshot {
        Snapshot {
            key: key.into(),
            id: key.rsplit(':').next().unwrap().into(),
            status,
            pending_tool: None,
            uncertain: false,
            last_certain: None,
        }
    }

    fn change(kind: EventKind, prev: Option<SessionStatus>, now: Option<SessionStatus>) -> Change {
        Change {
            kind,
            key: "claudeCode:a".into(),
            id: "a".into(),
            status: now,
            previous_status: prev.clone(),
            uncertain: false,
            previous_certain: prev,
        }
    }

    /// Roadmap M2: an uncertain status (`Connecting` with
    /// `statusCertainty: "uncertain"`) meets neither `done` nor
    /// `needs-input`, and turning uncertain is a change `watch` reports.
    #[test]
    fn an_uncertain_status_meets_no_done_or_needs_input() {
        for kind in [EventKind::Started, EventKind::StatusChanged] {
            let mut c = change(kind, Some(Working), Some(Connecting));
            c.uncertain = true;
            assert_eq!(wait_outcome(Until::Done, &c), None, "{kind:?}");
            assert_eq!(wait_outcome(Until::NeedsInput, &c), None, "{kind:?}");
            c.uncertain = false;
            assert_eq!(wait_outcome(Until::Done, &c), Some(WaitOutcome::Met));
        }
        let mut prev = HashMap::new();
        diff_sessions(&mut prev, vec![snap("claudeCode:a", Connecting)], true);
        let mut unsure = snap("claudeCode:a", Connecting);
        unsure.uncertain = true;
        let changes = diff_sessions(&mut prev, vec![unsure], true);
        assert_eq!(changes.len(), 1);
        assert!(changes[0].uncertain);
    }

    /// Review of M2: `wait --until done` is met when a session goes from
    /// Working through an uncertain spell to idle, and when a wait started
    /// while uncertain sees a certain non-Working status; not when the
    /// session comes back Working.
    #[test]
    fn done_is_met_after_an_uncertain_spell() {
        let unsure = |status| {
            let mut s = snap("claudeCode:a", status);
            s.uncertain = true;
            s
        };
        let done = |changes: Vec<Change>| {
            changes
                .iter()
                .any(|c| wait_outcome(Until::Done, c) == Some(WaitOutcome::Met))
        };
        let mut prev = HashMap::new();
        assert!(!done(diff_sessions(
            &mut prev,
            vec![snap("claudeCode:a", Working)],
            true
        )));
        assert!(!done(diff_sessions(
            &mut prev,
            vec![unsure(Connecting)],
            true
        )));
        let idle = diff_sessions(&mut prev, vec![snap("claudeCode:a", WaitingForInput)], true);
        assert_eq!(idle[0].previous_status, Some(Connecting));
        assert_eq!(idle[0].previous_certain, Some(Working));
        assert!(done(idle));

        let mut prev = HashMap::new();
        assert!(!done(diff_sessions(
            &mut prev,
            vec![unsure(Connecting)],
            true
        )));
        assert!(done(diff_sessions(
            &mut prev,
            vec![snap("claudeCode:a", WaitingForInput)],
            true
        )));

        let mut prev = HashMap::new();
        diff_sessions(&mut prev, vec![snap("claudeCode:a", Working)], true);
        diff_sessions(&mut prev, vec![unsure(Connecting)], true);
        assert!(!done(diff_sessions(
            &mut prev,
            vec![snap("claudeCode:a", Working)],
            true
        )));
    }

    #[test]
    fn first_poll_emits_started_unless_changes_only() {
        let mut prev = HashMap::new();
        let events = diff_sessions(&mut prev, vec![snap("claudeCode:a", Working)], true);
        assert_eq!(
            events,
            vec![change(EventKind::Started, None, Some(Working))]
        );

        let mut quiet = HashMap::new();
        assert!(diff_sessions(&mut quiet, vec![snap("claudeCode:a", Working)], false).is_empty());
        assert!(
            quiet.contains_key("claudeCode:a"),
            "state is still recorded"
        );
    }

    #[test]
    fn same_status_emits_nothing() {
        let mut prev = HashMap::new();
        diff_sessions(&mut prev, vec![snap("claudeCode:a", Working)], true);
        assert!(diff_sessions(&mut prev, vec![snap("claudeCode:a", Working)], true).is_empty());
    }

    #[test]
    fn status_or_pending_tool_change_emits_status_changed() {
        let mut prev = HashMap::new();
        diff_sessions(&mut prev, vec![snap("claudeCode:a", Working)], true);
        let events = diff_sessions(&mut prev, vec![snap("claudeCode:a", NeedsAttention)], true);
        assert_eq!(
            events,
            vec![change(
                EventKind::StatusChanged,
                Some(Working),
                Some(NeedsAttention)
            )]
        );

        let mut with_tool = snap("claudeCode:a", NeedsAttention);
        with_tool.pending_tool = Some("Bash".into());
        let events = diff_sessions(&mut prev, vec![with_tool], true);
        assert_eq!(
            events,
            vec![change(
                EventKind::StatusChanged,
                Some(NeedsAttention),
                Some(NeedsAttention)
            )]
        );
    }

    #[test]
    fn a_session_that_disappears_emits_stopped_once() {
        let mut prev = HashMap::new();
        diff_sessions(
            &mut prev,
            vec![
                snap("codex:b", Working),
                snap("claudeCode:a", WaitingForInput),
            ],
            true,
        );
        let events = diff_sessions(&mut prev, vec![], true);
        assert_eq!(
            events
                .iter()
                .map(|e| (e.kind, e.key.as_str()))
                .collect::<Vec<_>>(),
            vec![
                (EventKind::Stopped, "claudeCode:a"),
                (EventKind::Stopped, "codex:b")
            ]
        );
        assert_eq!(events[0].previous_status, Some(WaitingForInput));
        assert_eq!(events[0].status, None);
        assert!(diff_sessions(&mut prev, vec![], true).is_empty());
    }

    #[test]
    fn same_id_from_two_providers_are_separate_sessions() {
        let mut prev = HashMap::new();
        let events = diff_sessions(
            &mut prev,
            vec![snap("claudeCode:x", Working), snap("codex:x", Working)],
            true,
        );
        assert_eq!(events.len(), 2);
    }

    #[test]
    fn event_json_has_schema_and_keeps_existing_fields() {
        let line = event_json(
            &change(
                EventKind::StatusChanged,
                Some(Working),
                Some(WaitingForInput),
            ),
            Some(serde_json::json!("claudeCode")),
            Some(serde_json::json!({"id": "a"})),
            "2026-10-14T00:00:00Z",
        );
        assert_eq!(
            line,
            serde_json::json!({
                "schema": 1,
                "event": "status_changed",
                "sessionId": "a",
                "sessionKey": "claudeCode:a",
                "status": "WaitingForInput",
                "previousStatus": "Working",
                "provider": "claudeCode",
                "session": {"id": "a"},
                "timestamp": "2026-10-14T00:00:00Z",
            })
        );
        let stopped = event_json(
            &change(EventKind::Stopped, Some(Working), None),
            None,
            None,
            "t",
        );
        assert_eq!(
            stopped,
            serde_json::json!({
                "schema": 1,
                "event": "stopped",
                "sessionId": "a",
                "sessionKey": "claudeCode:a",
                "previousStatus": "Working",
                "timestamp": "t",
            })
        );
    }

    #[test]
    fn alert_lines_use_the_event_schema_version() {
        assert_eq!(crate::session::alerts::ALERT_EVENT_SCHEMA, EVENT_SCHEMA);
    }

    #[derive(clap::Parser)]
    struct Flags {
        #[command(flatten)]
        alerts: AlertArgs,
    }

    fn rules_from(args: &[&str]) -> Result<crate::session::alerts::AlertRules, String> {
        use clap::Parser;
        let mut argv = vec!["watch"];
        argv.extend_from_slice(args);
        Flags::try_parse_from(argv)
            .map_err(|e| e.to_string())?
            .alerts
            .rules()
    }

    #[test]
    fn no_alert_flag_means_every_rule_off() {
        let rules = rules_from(&[]).unwrap();
        assert!(!rules.any());
        assert_eq!(rules, crate::session::alerts::AlertRules::default());
    }

    #[test]
    fn alert_flags_turn_on_their_rules_with_checked_thresholds() {
        let rules = rules_from(&[
            "--alert-stalled",
            "20",
            "--alert-waiting",
            "45",
            "--alert-cost",
            "2.5",
            "--alert-error",
        ])
        .unwrap();
        assert!(rules.stalled && rules.waiting && rules.cost && rules.error);
        assert_eq!(
            (rules.stalled_minutes, rules.waiting_minutes, rules.cost_usd),
            (20, 45, 2.5)
        );
        let only_error = rules_from(&["--alert-error"]).unwrap();
        assert!(only_error.error && !only_error.stalled && !only_error.cost);
        for bad in [
            &["--alert-stalled", "0"][..],
            &["--alert-stalled", "181"],
            &["--alert-stalled", "1.5"],
            &["--alert-waiting", "1441"],
            &["--alert-cost", "0"],
            &["--alert-cost", "NaN"],
            &["--alert-cost", "inf"],
            &["--alert-waiting", "-5"],
        ] {
            assert!(rules_from(bad).is_err(), "{bad:?}");
            // A usage error from the argument parser: exit 2 (contract v1).
            let mut argv = vec!["watch"];
            argv.extend_from_slice(bad);
            let Err(err) = <Flags as clap::Parser>::try_parse_from(argv) else {
                panic!("the parser accepted {bad:?}");
            };
            assert_eq!(err.exit_code(), 2, "{bad:?}");
        }
    }

    #[test]
    fn needs_input_matches_attention_and_waiting() {
        for status in [NeedsAttention, WaitingForInput] {
            for kind in [EventKind::Started, EventKind::StatusChanged] {
                assert_eq!(
                    wait_outcome(
                        Until::NeedsInput,
                        &change(kind, Some(Working), Some(status.clone()))
                    ),
                    Some(WaitOutcome::Met)
                );
            }
        }
        for status in [Working, Connecting] {
            assert_eq!(
                wait_outcome(
                    Until::NeedsInput,
                    &change(EventKind::Started, None, Some(status))
                ),
                None
            );
        }
        assert_eq!(
            wait_outcome(
                Until::NeedsInput,
                &change(EventKind::Stopped, Some(Working), None)
            ),
            Some(WaitOutcome::EndedFirst)
        );
    }

    #[test]
    fn done_is_working_to_not_working_or_not_working_at_start() {
        let met = Some(WaitOutcome::Met);
        assert_eq!(
            wait_outcome(
                Until::Done,
                &change(EventKind::Started, None, Some(WaitingForInput))
            ),
            met
        );
        assert_eq!(
            wait_outcome(
                Until::Done,
                &change(EventKind::Started, None, Some(Working))
            ),
            None
        );
        assert_eq!(
            wait_outcome(
                Until::Done,
                &change(
                    EventKind::StatusChanged,
                    Some(Working),
                    Some(NeedsAttention)
                )
            ),
            met
        );
        // A tool change while idle is not "done": it never was Working.
        assert_eq!(
            wait_outcome(
                Until::Done,
                &change(
                    EventKind::StatusChanged,
                    Some(WaitingForInput),
                    Some(NeedsAttention)
                )
            ),
            None
        );
        assert_eq!(
            wait_outcome(
                Until::Done,
                &change(EventKind::Stopped, Some(Working), None)
            ),
            met
        );
    }

    #[test]
    fn ended_and_any_change() {
        let started = change(EventKind::Started, None, Some(WaitingForInput));
        let changed = change(EventKind::StatusChanged, Some(Working), Some(Working));
        let stopped = change(EventKind::Stopped, Some(Working), None);
        assert_eq!(wait_outcome(Until::Ended, &started), None);
        assert_eq!(wait_outcome(Until::Ended, &changed), None);
        assert_eq!(wait_outcome(Until::Ended, &stopped), Some(WaitOutcome::Met));
        assert_eq!(wait_outcome(Until::AnyChange, &started), None);
        assert_eq!(
            wait_outcome(Until::AnyChange, &changed),
            Some(WaitOutcome::Met)
        );
        assert_eq!(
            wait_outcome(Until::AnyChange, &stopped),
            Some(WaitOutcome::Met)
        );
    }

    #[test]
    fn until_accepts_stopped_as_an_alias_of_ended() {
        assert_eq!(Until::from_str("stopped", false), Ok(Until::Ended));
        assert_eq!(Until::from_str("needs-input", false), Ok(Until::NeedsInput));
        assert_eq!(Until::from_str("any-change", false), Ok(Until::AnyChange));
    }

    #[test]
    fn resolve_live_session_by_key_id_or_unique_prefix() {
        let live = vec![
            snap("claudeCode:6d4bf9af-1946", Working),
            snap("codex:6d4c0000-aaaa", Working),
            snap("claudeCode:e9f09eb1-206e", Working),
        ];
        assert_eq!(
            resolve_live_session("claudeCode:6d4bf9af-1946", &live).unwrap(),
            "claudeCode:6d4bf9af-1946"
        );
        assert_eq!(
            resolve_live_session("e9f09eb1-206e", &live).unwrap(),
            "claudeCode:e9f09eb1-206e"
        );
        assert_eq!(
            resolve_live_session("e9f0", &live).unwrap(),
            "claudeCode:e9f09eb1-206e"
        );
        assert_eq!(
            resolve_live_session("codex:6d4", &live).unwrap(),
            "codex:6d4c0000-aaaa"
        );
        assert!(resolve_live_session("6d4", &live)
            .unwrap_err()
            .contains("Ambiguous"));
        assert!(resolve_live_session("ffff", &live)
            .unwrap_err()
            .contains("No live session"));
        assert!(resolve_live_session("", &live).is_err());
    }
}
