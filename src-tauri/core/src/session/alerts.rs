//! Alert rules (roadmap M11): four conditions on a live session that the
//! user can turn on, each with its own threshold.
//!
//! | Rule | Condition |
//! |---|---|
//! | `stalled` | `Working`, and the last record is at least N minutes old |
//! | `waiting` | `NeedsAttention` or `WaitingForInput` for at least N minutes |
//! | `cost` | the session's cost is over N US dollars |
//! | `error` | `WaitingForInput`, and the last turn ended with an error |
//!
//! [`AlertState::evaluate`] is the one pure decision: it takes the rules,
//! the sessions of one poll, the costs and the time, and returns the alerts
//! to send. It reads no clock and no file, so tests replay it with a fake
//! clock. The app (`polling.rs`) and `c9watch watch` call it through
//! [`run_alert_poll`], each with its own state.
//!
//! An alert fires at most once per episode: when its condition turns true
//! between two polls of the same watcher, for an episode it has not fired
//! or recorded before. A condition that is already true the first time a
//! watcher sees the session, or right after the rule is turned on or its
//! threshold changed, is recorded without an alert. See `docs/alerts.md`.

use crate::session::enrichment::Session;
use crate::session::source::SourceHealth;
use crate::session::{SessionProvider, SessionStatus};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Bounds of the `stalled` threshold, in minutes. The upper bound stays
/// under the 4 h window after which a working Codex, Cursor or Pi record
/// is marked stale (and the rule stops looking at it).
pub const STALLED_MINUTES: std::ops::RangeInclusive<u32> = 1..=180;
/// Bounds of the `waiting` threshold, in minutes (up to one day).
pub const WAITING_MINUTES: std::ops::RangeInclusive<u32> = 1..=1440;
/// Bounds of the `cost` threshold, in US dollars.
pub const COST_USD_MIN: f64 = 0.01;
pub const COST_USD_MAX: f64 = 10_000.0;

/// A watcher forgets a session it has not seen for this long. A session
/// missing from a few polls (a provider that failed to answer) keeps its
/// state, so it does not alert again when it comes back.
pub const FORGET_AFTER_MS: i64 = 60 * 60 * 1000;

/// `schema` of the `alert` line: the version of `watch`'s event lines
/// (`cli::watch::EVENT_SCHEMA`; a test keeps the two equal).
pub const ALERT_EVENT_SCHEMA: u32 = 1;

/// One alert rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AlertRule {
    Stalled,
    Waiting,
    Cost,
    Error,
}

impl AlertRule {
    pub const ALL: [AlertRule; 4] = [Self::Stalled, Self::Waiting, Self::Cost, Self::Error];

    /// The `rule` value of the `alert` event.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Stalled => "stalled",
            Self::Waiting => "waiting",
            Self::Cost => "cost",
            Self::Error => "error",
        }
    }

    /// Whether c9watch has the data this rule needs for `provider`. A rule
    /// never fires for a provider it does not support (see the table in
    /// `docs/alerts.md`).
    pub fn supports(self, provider: SessionProvider) -> bool {
        use SessionProvider::*;
        match self {
            // OpenCode is a preview read over HTTP; what its time field
            // means has not been checked against the records.
            Self::Waiting => !matches!(provider, Opencode),
            // A reported session (`c9watch report`) has no transcript: a
            // hook reports state changes, not activity, so a long `working`
            // with no report is not a stall. `waiting` works for it, from
            // the wait's own start.
            Self::Stalled => !matches!(provider, Opencode | Reported),
            // `cost` reads the same records as the Cost tab.
            Self::Cost => matches!(provider, ClaudeCode | Codex | Pi),
            // Only these two write an error marker that c9watch reads.
            Self::Error => matches!(provider, ClaudeCode | Pi),
        }
    }
}

/// The user's alert rules. Every rule is off by default. Saved with the
/// notification preferences (`notifications.json`, key `alerts`); a
/// missing field takes its default.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AlertRules {
    pub stalled: bool,
    pub stalled_minutes: u32,
    pub waiting: bool,
    pub waiting_minutes: u32,
    pub cost: bool,
    pub cost_usd: f64,
    pub error: bool,
}

impl Default for AlertRules {
    fn default() -> Self {
        Self {
            stalled: false,
            stalled_minutes: 15,
            waiting: false,
            waiting_minutes: 30,
            cost: false,
            cost_usd: 5.0,
            error: false,
        }
    }
}

impl AlertRules {
    pub fn enabled(&self, rule: AlertRule) -> bool {
        match rule {
            AlertRule::Stalled => self.stalled,
            AlertRule::Waiting => self.waiting,
            AlertRule::Cost => self.cost,
            AlertRule::Error => self.error,
        }
    }

    /// Whether any rule is on.
    pub fn any(&self) -> bool {
        AlertRule::ALL.iter().any(|rule| self.enabled(*rule))
    }

    /// The setting of `rule` (on or off, and its threshold), to tell when
    /// it changed.
    fn setting(&self, rule: AlertRule) -> (bool, u64) {
        let threshold = match rule {
            AlertRule::Stalled => u64::from(self.stalled_minutes),
            AlertRule::Waiting => u64::from(self.waiting_minutes),
            AlertRule::Cost => self.cost_usd.to_bits(),
            AlertRule::Error => 0,
        };
        (self.enabled(rule), threshold)
    }

    /// Read saved rules without failing: a rule whose switch is not a
    /// boolean, or whose threshold is of the wrong type or out of bounds,
    /// falls back to its default threshold and OFF; a missing value takes
    /// its default. Returns the
    /// rules and one line per value that was replaced (for the log). Saving
    /// stays strict ([`AlertRules::validate`]).
    pub fn from_saved(value: &serde_json::Value) -> (Self, Vec<String>) {
        let defaults = Self::default();
        let mut rules = defaults.clone();
        let mut problems = Vec::new();
        let Some(obj) = value.as_object() else {
            if !value.is_null() {
                problems.push("alerts is not an object; every rule is off".to_string());
            }
            return (rules, problems);
        };
        let switch = |key: &str, problems: &mut Vec<String>| match obj.get(key) {
            None => false,
            Some(serde_json::Value::Bool(on)) => *on,
            Some(other) => {
                problems.push(format!("alerts.{key} is {other}, not true or false; off"));
                false
            }
        };
        let minutes = |key: &str,
                       range: &std::ops::RangeInclusive<u32>,
                       default: u32,
                       problems: &mut Vec<String>|
         -> Option<u32> {
            match obj.get(key) {
                None => Some(default),
                Some(v) => match v.as_u64().and_then(|m| u32::try_from(m).ok()) {
                    Some(m) if range.contains(&m) => Some(m),
                    _ => {
                        problems.push(format!(
                            "alerts.{key} is {v}, not {} to {}; default, rule off",
                            range.start(),
                            range.end()
                        ));
                        None
                    }
                },
            }
        };

        rules.stalled = switch("stalled", &mut problems);
        match minutes(
            "stalledMinutes",
            &STALLED_MINUTES,
            defaults.stalled_minutes,
            &mut problems,
        ) {
            Some(m) => rules.stalled_minutes = m,
            None => rules.stalled = false,
        }
        rules.waiting = switch("waiting", &mut problems);
        match minutes(
            "waitingMinutes",
            &WAITING_MINUTES,
            defaults.waiting_minutes,
            &mut problems,
        ) {
            Some(m) => rules.waiting_minutes = m,
            None => rules.waiting = false,
        }
        rules.cost = switch("cost", &mut problems);
        match obj.get("costUsd") {
            None => {}
            Some(v) => match v.as_f64() {
                Some(usd) if usd.is_finite() && (COST_USD_MIN..=COST_USD_MAX).contains(&usd) => {
                    rules.cost_usd = usd
                }
                _ => {
                    problems.push(format!(
                        "alerts.costUsd is {v}, not {COST_USD_MIN} to {COST_USD_MAX}; default, rule off"
                    ));
                    rules.cost = false;
                }
            },
        }
        rules.error = switch("error", &mut problems);
        (rules, problems)
    }

    /// Check every threshold, on or off, against its bounds.
    pub fn validate(&self) -> Result<(), String> {
        if !STALLED_MINUTES.contains(&self.stalled_minutes) {
            return Err(format!(
                "No-activity alert must be from {} to {} minutes",
                STALLED_MINUTES.start(),
                STALLED_MINUTES.end()
            ));
        }
        if !WAITING_MINUTES.contains(&self.waiting_minutes) {
            return Err(format!(
                "Waiting alert must be from {} to {} minutes",
                WAITING_MINUTES.start(),
                WAITING_MINUTES.end()
            ));
        }
        if !(self.cost_usd.is_finite() && (COST_USD_MIN..=COST_USD_MAX).contains(&self.cost_usd)) {
            return Err(format!(
                "Cost alert must be from {COST_USD_MIN} to {COST_USD_MAX} USD"
            ));
        }
        Ok(())
    }
}

/// What a rule needs to know about one session in one poll.
#[derive(Debug, Clone, PartialEq)]
pub struct AlertInput {
    pub key: String,
    pub id: String,
    pub provider: SessionProvider,
    pub status: SessionStatus,
    pub source_health: Option<SourceHealth>,
    /// Time of the last record, in ms since the epoch: the last message
    /// for Claude Code, else `modified` (see [`AlertInput::from_session`]).
    /// Names the episodes. `None` when it is not known.
    pub last_record_ms: Option<i64>,
    /// Time of the last write to the transcript, whatever was written
    /// (Claude Code only). Only the `stalled` clock reads it: any write is
    /// activity, so a long tool run that writes only `progress` lines is
    /// not a stall, and a rename can only delay a stall alert.
    pub last_write_ms: Option<i64>,
    /// The last turn ended with an error marker (Claude Code: the last
    /// message is an API error message; Pi: `stopReason: "error"`).
    pub turn_ended_with_error: bool,
    /// A Codex subagent's wait that its parent's row shows: the `waiting`
    /// alert goes to the parent only
    /// ([`crate::session::transitions::attention_shown_by_parent`]).
    pub attention_shown_by_parent: bool,
}

impl AlertInput {
    /// The rule inputs of `session`. The record time is the time of the
    /// last message when the reader knows it (`last_message_ms`, Claude
    /// Code), else `modified`. For Claude Code, `modified` can come from a
    /// `sessions-index.json` entry that current Claude Code no longer
    /// updates, and the file time also moves when a line that is not a
    /// message is appended (c9watch's rename, `permission-mode`, ...); the
    /// last message is the real event. What `list` prints is not changed.
    pub fn from_session(session: &Session) -> Self {
        let modified_ms = chrono::DateTime::parse_from_rfc3339(&session.modified)
            .ok()
            .map(|t| t.timestamp_millis());
        Self {
            key: session.session_key.clone(),
            id: session.id.clone(),
            provider: session.provider,
            status: session.status.clone(),
            source_health: session.source_health,
            last_record_ms: session.last_message_ms.or(modified_ms),
            last_write_ms: session.transcript_modified_ms,
            turn_ended_with_error: session.turn_ended_with_error,
            attention_shown_by_parent: false,
        }
    }

    /// The inputs of a whole poll: as [`AlertInput::from_session`], and
    /// whether each session's wait is shown by its parent.
    pub fn from_sessions(sessions: &[Session]) -> Vec<Self> {
        sessions
            .iter()
            .map(|session| Self {
                attention_shown_by_parent: crate::session::transitions::attention_shown_by_parent(
                    session, sessions,
                ),
                ..Self::from_session(session)
            })
            .collect()
    }
}

/// One alert to send.
#[derive(Debug, Clone, PartialEq)]
pub struct Alert {
    pub rule: AlertRule,
    pub session_key: String,
    pub session_id: String,
    pub provider: SessionProvider,
    pub status: SessionStatus,
    /// The record time the condition counts from (`stalled`, `waiting`,
    /// `error`).
    pub since_ms: Option<i64>,
    /// The threshold in minutes (`stalled`, `waiting`).
    pub minutes: Option<u32>,
    /// The session's cost and the threshold, in US dollars (`cost`).
    pub cost_usd: Option<f64>,
    pub threshold_usd: Option<f64>,
}

impl Alert {
    /// The line of an alert in notifications. No conversation text.
    pub fn label(&self) -> String {
        match self.rule {
            AlertRule::Stalled => {
                format!("No new activity for {} min", self.minutes.unwrap_or(0))
            }
            AlertRule::Waiting => {
                format!("Waiting for you for {} min", self.minutes.unwrap_or(0))
            }
            AlertRule::Cost => format!("Cost over ${:.2}", self.threshold_usd.unwrap_or(0.0)),
            AlertRule::Error => "Turn ended with an error".to_string(),
        }
    }

    /// The `alert` event line of `watch` (`docs/cli-events.md`).
    pub fn event_json(&self, timestamp: &str) -> serde_json::Value {
        let mut line = serde_json::json!({
            "schema": ALERT_EVENT_SCHEMA,
            "event": "alert",
            "rule": self.rule.as_str(),
            "sessionId": self.session_id,
            "sessionKey": self.session_key,
            "provider": self.provider,
            "status": self.status,
            "timestamp": timestamp,
        });
        let obj = line.as_object_mut().expect("json object");
        if let Some(since) = self
            .since_ms
            .and_then(chrono::DateTime::from_timestamp_millis)
        {
            obj.insert("since".into(), serde_json::json!(since.to_rfc3339()));
        }
        if let Some(minutes) = self.minutes {
            obj.insert("minutes".into(), serde_json::json!(minutes));
        }
        if let Some(cost) = self.cost_usd {
            obj.insert("costUsd".into(), serde_json::json!(cost));
        }
        if let Some(threshold) = self.threshold_usd {
            obj.insert("thresholdUsd".into(), serde_json::json!(threshold));
        }
        line
    }
}

/// The name of an episode: the time of the last message record its
/// condition counts from (the last user or assistant record for Claude
/// Code, see [`AlertInput::from_session`]), or [`COST_EPISODE`] for `cost`.
/// `None`: an `error` ending with no record time, which has no name.
type Episode = Option<i64>;

/// What a watcher knows of one rule for one session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mark {
    /// Known, and nothing fired or was recorded since.
    Clear,
    /// The last episode that fired, or that was already true when the
    /// watcher started looking. A condition going false keeps it, so the
    /// same episode never fires twice: not when the status flips and comes
    /// back on the same record, and not when the clock steps back and
    /// forward. An episode with no name (`None`) is cleared by a false
    /// check instead, so the next error ending can fire.
    Settled(Episode),
}

/// The one episode of `cost`: a session alerts once for a threshold. A
/// threshold change resets the marks, so the new threshold can alert again.
const COST_EPISODE: i64 = 0;

/// What one watcher remembers between polls: which alerts it already sent.
#[derive(Debug, Default)]
pub struct AlertState {
    settings: Option<AlertRules>,
    marks: HashMap<(String, AlertRule), Mark>,
    last_seen_ms: HashMap<String, i64>,
    /// The last status seen of each session.
    last_status: HashMap<String, SessionStatus>,
    /// When this watcher saw a session turn `Working` (from another
    /// status). `stalled` counts from the later of this and the last
    /// record: a session that shows `Working` for a moment because a line
    /// that is not a message was written (a rename) has not stalled.
    working_since: HashMap<String, i64>,
}

/// The outcome of one rule for one session in one poll.
enum Check {
    /// The data cannot tell (unsupported provider, unhealthy source, cost
    /// not read yet): keep what was known.
    Unknown,
    False,
    True {
        episode: Episode,
        alert: Alert,
    },
}

impl AlertState {
    /// Decide the alerts of one poll. `costs` maps session keys to their
    /// cost in US dollars; `None` means the costs are not read (yet).
    ///
    /// Rules:
    /// - An alert fires when its condition is true now for an episode that
    ///   neither fired nor was recorded before.
    /// - A condition already true when the watcher first sees the session,
    ///   or when the rule was just turned on or changed, is recorded
    ///   without an alert.
    /// - An episode never fires twice, whatever happens between (the
    ///   condition going false and true again on the same record, the clock
    ///   stepping back). A new episode (a newer record time) can fire.
    /// - `cost` has one episode per threshold. A session missing from a
    ///   cost read is unknown, not under the threshold.
    /// - Sessions not seen for [`FORGET_AFTER_MS`] are forgotten.
    pub fn evaluate(
        &mut self,
        rules: &AlertRules,
        sessions: &[AlertInput],
        costs: Option<&HashMap<String, f64>>,
        now_ms: i64,
    ) -> Vec<Alert> {
        for rule in AlertRule::ALL {
            let changed = self
                .settings
                .as_ref()
                .is_none_or(|old| old.setting(rule) != rules.setting(rule));
            if changed || !rules.enabled(rule) {
                self.marks.retain(|(_, r), _| *r != rule);
            }
        }
        self.settings = Some(rules.clone());

        let mut alerts = Vec::new();
        for session in sessions {
            self.last_seen_ms.insert(session.key.clone(), now_ms);
            let was = self
                .last_status
                .insert(session.key.clone(), session.status.clone());
            if session.status != SessionStatus::Working {
                self.working_since.remove(&session.key);
            } else if was.is_some_and(|was| was != SessionStatus::Working) {
                self.working_since.insert(session.key.clone(), now_ms);
            }
            let working_since = self.working_since.get(&session.key).copied();
            for rule in AlertRule::ALL {
                if !rules.enabled(rule) {
                    continue;
                }
                let mark_key = (session.key.clone(), rule);
                match check(rule, rules, session, working_since, costs, now_ms) {
                    Check::Unknown => {}
                    Check::False => {
                        let mark = self.marks.entry(mark_key).or_insert(Mark::Clear);
                        if *mark == Mark::Settled(None) {
                            *mark = Mark::Clear;
                        }
                    }
                    Check::True { episode, alert } => {
                        match self.marks.insert(mark_key, Mark::Settled(episode)) {
                            // Seen for the first time: record, do not send.
                            None => {}
                            Some(Mark::Settled(last)) if last == episode => {}
                            Some(_) => alerts.push(alert),
                        }
                    }
                }
            }
        }

        let forget_before = now_ms.saturating_sub(FORGET_AFTER_MS);
        self.last_seen_ms.retain(|_, seen| *seen >= forget_before);
        let seen = &self.last_seen_ms;
        self.marks.retain(|(key, _), _| seen.contains_key(key));
        self.last_status.retain(|key, _| seen.contains_key(key));
        self.working_since.retain(|key, _| seen.contains_key(key));
        alerts
    }
}

fn minutes_ms(minutes: u32) -> i64 {
    i64::from(minutes) * 60 * 1000
}

fn check(
    rule: AlertRule,
    rules: &AlertRules,
    s: &AlertInput,
    working_since: Option<i64>,
    costs: Option<&HashMap<String, f64>>,
    now_ms: i64,
) -> Check {
    if !rule.supports(s.provider) {
        return Check::Unknown;
    }
    // Only a fresh source is trusted. `waiting` also takes a stale one:
    // a session that waits writes nothing, and most providers mark an idle
    // record stale after 30 minutes.
    let healthy = match s.source_health {
        Some(SourceHealth::Fresh) => true,
        Some(SourceHealth::Stale) => rule == AlertRule::Waiting,
        _ => false,
    };
    if !healthy {
        return Check::Unknown;
    }
    let alert = |since_ms, minutes, cost_usd, threshold_usd| Alert {
        rule,
        session_key: s.key.clone(),
        session_id: s.id.clone(),
        provider: s.provider,
        status: s.status.clone(),
        since_ms,
        minutes,
        cost_usd,
        threshold_usd,
    };
    // True once `minutes` have passed since `from`. The episode and the
    // alert's `since` are the last record, the real event.
    let after = |minutes: u32, from: Option<i64>| -> Check {
        match (s.last_record_ms, from) {
            (Some(since), Some(from)) if now_ms.saturating_sub(from) >= minutes_ms(minutes) => {
                Check::True {
                    episode: Some(since),
                    alert: alert(Some(since), Some(minutes), None, None),
                }
            }
            (Some(_), Some(_)) => Check::False,
            _ => Check::Unknown,
        }
    };
    match rule {
        AlertRule::Stalled => match s.status {
            SessionStatus::Working => after(
                rules.stalled_minutes,
                // The clock starts at the latest sign of activity: the last
                // message, any write to the transcript, or turning Working.
                // The episode stays the last message, so a write that is
                // not a message never fires the same stall again.
                s.last_record_ms.map(|since| {
                    since
                        .max(s.last_write_ms.unwrap_or(i64::MIN))
                        .max(working_since.unwrap_or(i64::MIN))
                }),
            ),
            _ => Check::False,
        },
        AlertRule::Waiting => match s.status {
            SessionStatus::NeedsAttention if s.attention_shown_by_parent => Check::False,
            SessionStatus::NeedsAttention | SessionStatus::WaitingForInput => {
                after(rules.waiting_minutes, s.last_record_ms)
            }
            _ => Check::False,
        },
        AlertRule::Cost => {
            let Some(costs) = costs else {
                return Check::Unknown;
            };
            match costs.get(&s.key) {
                // Not in this read (not priced yet, or a read that missed
                // it): unknown, not under the threshold.
                None => Check::Unknown,
                Some(cost) if *cost > rules.cost_usd => Check::True {
                    episode: Some(COST_EPISODE),
                    alert: alert(None, None, Some(*cost), Some(rules.cost_usd)),
                },
                Some(_) => Check::False,
            }
        }
        AlertRule::Error => {
            if s.status == SessionStatus::WaitingForInput && s.turn_ended_with_error {
                // Named by the time of the error message; with no time the
                // ending has no name, and a false check clears it.
                Check::True {
                    episode: s.last_record_ms,
                    alert: alert(s.last_record_ms, None, None, None),
                }
            } else {
                Check::False
            }
        }
    }
}

/// One alert poll: evaluate `sessions` and hand each alert, with its
/// session, to `deliver`. This is the entry the app's notifications and
/// `c9watch watch` share.
pub fn run_alert_poll(
    state: &mut AlertState,
    rules: &AlertRules,
    sessions: &[Session],
    costs: Option<&HashMap<String, f64>>,
    now_ms: i64,
    mut deliver: impl FnMut(&Session, &Alert),
) {
    if !rules.any() {
        // Still called, so the marks of turned-off rules are dropped.
        state.evaluate(rules, &[], costs, now_ms);
        return;
    }
    let inputs = AlertInput::from_sessions(sessions);
    for alert in state.evaluate(rules, &inputs, costs, now_ms) {
        if let Some(session) = sessions.iter().find(|s| s.session_key == alert.session_key) {
            deliver(session, &alert);
        }
    }
}

/// The cost of each session, in US dollars, keyed by session key
/// (`provider:id`): the sum of its priced records, read the way the Cost
/// tab reads them (Claude Code through the cost cache at `cache_path`,
/// Codex, Pi). Sessions with no priced record are left out.
pub fn session_costs(home: &Path, cache_path: &Path) -> Result<HashMap<String, f64>, String> {
    let records = crate::session::cost::session_records_in(home, cache_path)?;
    Ok(sum_costs(&records))
}

fn sum_costs(records: &[crate::session::cost::SessionCostRecord]) -> HashMap<String, f64> {
    let mut costs: HashMap<String, f64> = HashMap::new();
    for record in records.iter().filter(|r| r.cost_available) {
        *costs
            .entry(format!("{}:{}", record.provider, record.session_id))
            .or_default() += record.cost;
    }
    costs
}

/// How often [`CostReader`] reads the costs while the cost rule is on.
pub const COST_REFRESH: Duration = Duration::from_secs(60);

/// The costs a [`CostReader`] last read, and whether the read after them
/// failed (then they are stale and [`CostReader::latest`] withholds them).
#[derive(Debug, Default)]
struct CostSnapshot {
    costs: Option<HashMap<String, f64>>,
    stale: bool,
    /// Bumped each time reading is turned off. A read that started under an
    /// older generation is dropped when it finishes, so costs read before
    /// the rule was turned off never come back after it is turned on.
    generation: u64,
}

/// Reads [`session_costs`] on a thread of its own, every [`COST_REFRESH`]
/// while it is wanted, so a slow first scan never holds up a poll.
///
/// Each read is the Cost tab's read (see `docs/alerts.md`): it updates
/// `~/.claude/cost-cache.json` and `~/.codex/c9watch-archive-cache.json`
/// when transcripts changed. A read that fails or panics is logged; the last
/// costs are then stale (every `cost` check is unknown) until the next read,
/// one [`COST_REFRESH`] later, succeeds.
#[derive(Clone)]
pub struct CostReader {
    latest: Arc<Mutex<CostSnapshot>>,
    wanted: Arc<AtomicBool>,
}

impl CostReader {
    pub fn spawn(home: PathBuf, cache_path: PathBuf) -> Self {
        Self::spawn_with(COST_REFRESH, move || session_costs(&home, &cache_path))
    }

    /// A reader with its own interval and read function.
    fn spawn_with(
        refresh: Duration,
        read: impl Fn() -> Result<HashMap<String, f64>, String> + Send + 'static,
    ) -> Self {
        let reader = Self {
            latest: Arc::new(Mutex::new(CostSnapshot::default())),
            wanted: Arc::new(AtomicBool::new(false)),
        };
        let worker = reader.clone();
        let _ = std::thread::Builder::new()
            .name("alert-costs".into())
            .spawn(move || {
                let mut last: Option<Instant> = None;
                loop {
                    if !worker.wanted.load(Ordering::SeqCst) {
                        last = None;
                    } else if last.is_none_or(|t| t.elapsed() >= refresh) {
                        last = Some(Instant::now());
                        let generation = worker.generation();
                        if !worker.store(generation, read_catching(&read)) {
                            // Dropped (turned off meanwhile): read again at
                            // the next tick if it is wanted again.
                            last = None;
                        }
                    }
                    std::thread::sleep(Duration::from_secs(1));
                }
            });
        reader
    }

    fn generation(&self) -> u64 {
        self.latest
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .generation
    }

    /// Keep the result of a read that started under `generation`, unless
    /// reading was turned off since. Returns whether it was kept.
    fn store(&self, generation: u64, read: Result<HashMap<String, f64>, String>) -> bool {
        let mut latest = self
            .latest
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if latest.generation != generation || !self.wanted.load(Ordering::SeqCst) {
            return false;
        }
        match read {
            Ok(costs) => {
                latest.costs = Some(costs);
                latest.stale = false;
            }
            Err(e) => {
                crate::debug_log::log_warn(&format!(
                    "Alert rules: could not read costs, so the cost rule is not being checked until a read succeeds: {e}"
                ));
                latest.stale = true;
            }
        }
        true
    }

    /// A reader of the user's home, with the Claude Code cost cache the Cost
    /// tab and `c9watch cost` use (`~/.claude/cost-cache.json`). It reads
    /// nothing until [`CostReader::set_wanted`] turns it on.
    pub fn for_user_home() -> Result<Self, String> {
        let home = dirs::home_dir().ok_or("Failed to get home directory")?;
        let cache = home.join(".claude").join("cost-cache.json");
        Ok(Self::spawn(home, cache))
    }

    /// Turn reading on or off. Turned off, the last costs are dropped.
    pub fn set_wanted(&self, wanted: bool) {
        self.wanted.store(wanted, Ordering::SeqCst);
        if !wanted {
            let mut latest = self
                .latest
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            *latest = CostSnapshot {
                generation: latest.generation.wrapping_add(1),
                ..CostSnapshot::default()
            };
        }
    }

    /// The last costs read, or `None` before the first read and while the
    /// last read failed.
    pub fn latest(&self) -> Option<HashMap<String, f64>> {
        let latest = self
            .latest
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if latest.stale {
            None
        } else {
            latest.costs.clone()
        }
    }
}

/// Run one cost read, turning a panic into an error so the reader thread
/// lives on.
fn read_catching(
    read: &impl Fn() -> Result<HashMap<String, f64>, String>,
) -> Result<HashMap<String, f64>, String> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(read)).unwrap_or_else(|panic| {
        let what = panic
            .downcast_ref::<&str>()
            .map(|s| s.to_string())
            .or_else(|| panic.downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "unknown".into());
        Err(format!("the read panicked: {what}"))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::SessionIdentity;

    const MIN: i64 = 60 * 1000;
    /// The fake clock's start.
    const T0: i64 = 1_767_225_600_000; // 2026-01-01T00:00:00Z

    fn input(id: &str, provider: SessionProvider, status: SessionStatus) -> AlertInput {
        AlertInput {
            key: SessionIdentity::new(provider, id).key(),
            id: id.into(),
            provider,
            status,
            source_health: Some(SourceHealth::Fresh),
            last_record_ms: Some(T0),
            last_write_ms: None,
            turn_ended_with_error: false,
            attention_shown_by_parent: false,
        }
    }

    fn all_on() -> AlertRules {
        AlertRules {
            stalled: true,
            waiting: true,
            cost: true,
            error: true,
            ..AlertRules::default()
        }
    }

    fn rules_of(alerts: &[Alert]) -> Vec<(&str, AlertRule)> {
        alerts
            .iter()
            .map(|a| (a.session_key.as_str(), a.rule))
            .collect()
    }

    #[test]
    fn every_rule_is_off_by_default_and_missing_fields_take_defaults() {
        let rules = AlertRules::default();
        assert!(!rules.any());
        assert_eq!(rules.validate(), Ok(()));
        let partial: AlertRules = serde_json::from_str(r#"{"waiting":true}"#).unwrap();
        assert!(partial.waiting);
        assert_eq!(partial.waiting_minutes, 30);
        assert!(!partial.stalled && !partial.cost && !partial.error);
        assert_eq!(
            serde_json::to_value(AlertRules::default()).unwrap(),
            serde_json::json!({
                "stalled": false, "stalledMinutes": 15,
                "waiting": false, "waitingMinutes": 30,
                "cost": false, "costUsd": 5.0,
                "error": false,
            })
        );
    }

    #[test]
    fn thresholds_are_checked_against_their_bounds() {
        let ok = |f: fn(&mut AlertRules)| {
            let mut rules = AlertRules::default();
            f(&mut rules);
            rules.validate()
        };
        assert!(ok(|r| r.stalled_minutes = 0).is_err());
        assert!(ok(|r| r.stalled_minutes = 181).is_err());
        assert!(ok(|r| r.stalled_minutes = 180).is_ok());
        assert!(ok(|r| r.waiting_minutes = 0).is_err());
        assert!(ok(|r| r.waiting_minutes = 1441).is_err());
        assert!(ok(|r| r.waiting_minutes = 1).is_ok());
        assert!(ok(|r| r.cost_usd = 0.0).is_err());
        assert!(ok(|r| r.cost_usd = f64::NAN).is_err());
        assert!(ok(|r| r.cost_usd = f64::INFINITY).is_err());
        assert!(ok(|r| r.cost_usd = 10_000.01).is_err());
        assert!(ok(|r| r.cost_usd = 0.01).is_ok());
    }

    #[test]
    fn saved_rules_are_read_leniently_one_rule_at_a_time() {
        let read = |v: serde_json::Value| AlertRules::from_saved(&v);
        // Good values pass as they are.
        let good = serde_json::json!({
            "stalled": true, "stalledMinutes": 20, "waiting": true, "waitingMinutes": 60,
            "cost": true, "costUsd": 2.5, "error": true,
        });
        let (rules, problems) = read(good.clone());
        assert_eq!(rules, serde_json::from_value::<AlertRules>(good).unwrap());
        assert!(problems.is_empty());
        // Missing values take their defaults, silently.
        assert_eq!(read(serde_json::json!({})), (AlertRules::default(), vec![]));
        assert_eq!(
            read(serde_json::Value::Null),
            (AlertRules::default(), vec![])
        );
        // An out-of-range threshold turns only its own rule off.
        let (rules, problems) = read(serde_json::json!({
            "stalled": true, "stalledMinutes": 999, "waiting": true, "waitingMinutes": 45,
            "cost": true, "costUsd": -1, "error": true,
        }));
        assert!(!rules.stalled && rules.stalled_minutes == 15);
        assert!(rules.waiting && rules.waiting_minutes == 45);
        assert!(!rules.cost && rules.cost_usd == 5.0);
        assert!(rules.error);
        assert_eq!(problems.len(), 2, "{problems:?}");
        assert_eq!(rules.validate(), Ok(()));
        // Wrong types.
        let (rules, problems) = read(serde_json::json!({
            "stalled": "yes", "waiting": true, "waitingMinutes": "30", "costUsd": 1e9,
        }));
        assert_eq!(rules, AlertRules::default());
        assert_eq!(problems.len(), 3, "{problems:?}");
        let (rules, problems) = read(serde_json::json!([1]));
        assert_eq!(rules, AlertRules::default());
        assert_eq!(problems.len(), 1);
    }

    #[test]
    fn provider_support_matches_the_documented_table() {
        use SessionProvider::*;
        let table = [
            (AlertRule::Stalled, [true, true, true, true, false, false]),
            (AlertRule::Waiting, [true, true, true, true, false, true]),
            (AlertRule::Cost, [true, true, false, true, false, false]),
            (AlertRule::Error, [true, false, false, true, false, false]),
        ];
        for (rule, row) in table {
            for (provider, expected) in [ClaudeCode, Codex, Cursor, Pi, Opencode, Reported]
                .iter()
                .zip(row)
            {
                assert_eq!(rule.supports(*provider), expected, "{rule:?} {provider:?}");
            }
        }
    }

    #[test]
    fn an_unsupported_provider_or_unhealthy_source_never_fires() {
        let mut state = AlertState::default();
        let rules = all_on();
        let mut open = input(
            "o",
            SessionProvider::Opencode,
            SessionStatus::WaitingForInput,
        );
        let mut partial = input("p", SessionProvider::ClaudeCode, SessionStatus::Working);
        partial.source_health = Some(SourceHealth::Partial);
        let mut stale_working = input("s", SessionProvider::Codex, SessionStatus::Working);
        stale_working.source_health = Some(SourceHealth::Stale);
        let mut none = input("n", SessionProvider::ClaudeCode, SessionStatus::Working);
        none.source_health = None;
        for poll in 0..5 {
            let sessions = [
                open.clone(),
                partial.clone(),
                stale_working.clone(),
                none.clone(),
            ];
            let now = T0 + poll * 60 * MIN;
            assert!(state.evaluate(&rules, &sessions, None, now).is_empty());
            open.last_record_ms = Some(now);
            partial.last_record_ms = Some(now);
        }
    }

    /// One subagent prompt, shown on the parent's row and the subagent's:
    /// one `waiting` alert, the parent's.
    #[test]
    fn a_subagents_wait_alerts_once_on_its_parent() {
        use crate::session::source::AgentKind;
        let codex = |id: &str, parent: Option<&str>| {
            let mut s = Session::fixture(id, SessionStatus::NeedsAttention);
            s.provider = SessionProvider::Codex;
            s.session_key = format!("codex:{id}");
            s.source_health = Some(SourceHealth::Fresh);
            s.last_message_ms = Some(T0);
            if let Some(parent) = parent {
                s.agent_kind = AgentKind::Subagent;
                s.parent_thread_id = Some(parent.into());
            }
            s
        };
        let sessions = [codex("p", None), codex("c", Some("p"))];
        let inputs = AlertInput::from_sessions(&sessions);
        assert_eq!(
            inputs
                .iter()
                .map(|i| i.attention_shown_by_parent)
                .collect::<Vec<_>>(),
            [false, true]
        );
        let mut state = AlertState::default();
        let rules = AlertRules {
            waiting: true,
            waiting_minutes: 45,
            ..AlertRules::default()
        };
        assert!(state.evaluate(&rules, &inputs, None, T0 + MIN).is_empty());
        let fired = state.evaluate(&rules, &inputs, None, T0 + 45 * MIN);
        assert_eq!(rules_of(&fired), [("codex:p", AlertRule::Waiting)]);
        // Alone (the parent not listed), the subagent's row alerts.
        let alone = AlertInput::from_sessions(&sessions[1..]);
        let mut state = AlertState::default();
        assert!(state.evaluate(&rules, &alone, None, T0 + MIN).is_empty());
        let fired = state.evaluate(&rules, &alone, None, T0 + 45 * MIN);
        assert_eq!(rules_of(&fired), [("codex:c", AlertRule::Waiting)]);
    }

    #[test]
    fn a_stale_waiting_session_still_counts_for_the_waiting_rule() {
        let mut state = AlertState::default();
        let rules = AlertRules {
            waiting: true,
            waiting_minutes: 45,
            ..AlertRules::default()
        };
        let mut s = input("a", SessionProvider::Codex, SessionStatus::WaitingForInput);
        assert!(state
            .evaluate(&rules, std::slice::from_ref(&s), None, T0 + MIN)
            .is_empty());
        s.source_health = Some(SourceHealth::Stale);
        let fired = state.evaluate(&rules, std::slice::from_ref(&s), None, T0 + 45 * MIN);
        assert_eq!(rules_of(&fired), [("codex:a", AlertRule::Waiting)]);
    }

    #[test]
    fn already_true_when_first_seen_or_turned_on_is_recorded_without_an_alert() {
        let mut state = AlertState::default();
        let rules = AlertRules {
            waiting: true,
            ..AlertRules::default()
        };
        let s = input(
            "a",
            SessionProvider::ClaudeCode,
            SessionStatus::WaitingForInput,
        );
        // Waiting for 2 hours at the first poll: no alert, now or later.
        assert!(state
            .evaluate(&rules, std::slice::from_ref(&s), None, T0 + 120 * MIN)
            .is_empty());
        assert!(state
            .evaluate(&rules, std::slice::from_ref(&s), None, T0 + 121 * MIN)
            .is_empty());
        // A threshold change re-seeds the rule.
        let longer = AlertRules {
            waiting_minutes: 60,
            ..rules.clone()
        };
        assert!(state
            .evaluate(&longer, std::slice::from_ref(&s), None, T0 + 122 * MIN)
            .is_empty());
    }

    #[test]
    fn a_session_missing_for_a_while_keeps_its_marks_and_is_forgotten_after_an_hour() {
        let mut state = AlertState::default();
        let rules = AlertRules {
            waiting: true,
            ..AlertRules::default()
        };
        let s = input(
            "a",
            SessionProvider::ClaudeCode,
            SessionStatus::WaitingForInput,
        );
        assert!(state
            .evaluate(&rules, std::slice::from_ref(&s), None, T0 + MIN)
            .is_empty());
        let fired = state.evaluate(&rules, std::slice::from_ref(&s), None, T0 + 30 * MIN);
        assert_eq!(fired.len(), 1);
        // Gone from two polls (a provider did not answer), then back.
        assert!(state.evaluate(&rules, &[], None, T0 + 31 * MIN).is_empty());
        assert!(state.evaluate(&rules, &[], None, T0 + 32 * MIN).is_empty());
        assert!(state
            .evaluate(&rules, std::slice::from_ref(&s), None, T0 + 33 * MIN)
            .is_empty());
        // Gone for more than an hour: forgotten, then seen as new.
        assert!(state.evaluate(&rules, &[], None, T0 + 100 * MIN).is_empty());
        assert!(state.marks.is_empty() && state.last_seen_ms.is_empty());
        assert!(state
            .evaluate(&rules, &[s], None, T0 + 101 * MIN)
            .is_empty());
    }

    /// Alerts per poll for one session's inputs at the given times.
    fn fired_per_poll(
        rules: &AlertRules,
        polls: &[(AlertInput, Option<HashMap<String, f64>>, i64)],
    ) -> Vec<usize> {
        let mut state = AlertState::default();
        polls
            .iter()
            .map(|(s, costs, now)| {
                state
                    .evaluate(rules, std::slice::from_ref(s), costs.as_ref(), *now)
                    .len()
            })
            .collect()
    }

    #[test]
    fn a_status_flip_on_the_same_record_does_not_fire_the_episode_again() {
        let stalled = AlertRules {
            stalled: true,
            ..AlertRules::default()
        };
        let w = |status| input("a", SessionProvider::ClaudeCode, status);
        let fired = fired_per_poll(
            &stalled,
            &[
                (w(SessionStatus::Working), None, T0 + MIN),
                (w(SessionStatus::Working), None, T0 + 15 * MIN), // fires
                (w(SessionStatus::NeedsAttention), None, T0 + 16 * MIN),
                (w(SessionStatus::Working), None, T0 + 17 * MIN),
                (w(SessionStatus::Connecting), None, T0 + 18 * MIN),
                (w(SessionStatus::Working), None, T0 + 19 * MIN),
            ],
        );
        assert_eq!(fired, [0, 1, 0, 0, 0, 0]);

        let waiting = AlertRules {
            waiting: true,
            ..AlertRules::default()
        };
        let q = |status| input("q", SessionProvider::Codex, status);
        let fired = fired_per_poll(
            &waiting,
            &[
                (q(SessionStatus::WaitingForInput), None, T0 + MIN),
                (q(SessionStatus::WaitingForInput), None, T0 + 30 * MIN), // fires
                (q(SessionStatus::Working), None, T0 + 31 * MIN),
                (q(SessionStatus::WaitingForInput), None, T0 + 32 * MIN),
            ],
        );
        assert_eq!(fired, [0, 1, 0, 0]);
    }

    #[test]
    fn a_clock_stepping_back_and_forward_does_not_fire_the_episode_again() {
        let rules = AlertRules {
            stalled: true,
            ..AlertRules::default()
        };
        let s = input("a", SessionProvider::ClaudeCode, SessionStatus::Working);
        let fired = fired_per_poll(
            &rules,
            &[
                (s.clone(), None, T0 + MIN),
                (s.clone(), None, T0 + 15 * MIN), // fires
                (s.clone(), None, T0 - 5 * MIN),  // the clock stepped back
                (s, None, T0 + 16 * MIN),
            ],
        );
        assert_eq!(fired, [0, 1, 0, 0]);
    }

    #[test]
    fn cost_fires_once_per_threshold_and_a_missing_read_is_unknown() {
        let rules = AlertRules {
            cost: true,
            ..AlertRules::default()
        };
        let s = input("c", SessionProvider::ClaudeCode, SessionStatus::Working);
        let read = |v: Option<f64>| {
            Some(
                v.map(|v| HashMap::from([("claudeCode:c".to_string(), v)]))
                    .unwrap_or_default(),
            )
        };
        let fired = fired_per_poll(
            &rules,
            &[
                (s.clone(), read(Some(1.0)), T0),
                (s.clone(), read(Some(6.0)), T0 + MIN), // fires
                (s.clone(), read(None), T0 + 2 * MIN),  // missing from a read
                (s.clone(), read(Some(6.0)), T0 + 3 * MIN),
                (s.clone(), read(Some(4.0)), T0 + 4 * MIN), // dips
                (s.clone(), read(Some(6.5)), T0 + 5 * MIN),
            ],
        );
        assert_eq!(fired, [0, 1, 0, 0, 0, 0]);
        // A session missing from the first read is unknown, so a later read
        // under the threshold arms it and crossing fires.
        let fired = fired_per_poll(
            &rules,
            &[
                (s.clone(), read(None), T0),
                (s.clone(), read(Some(1.0)), T0 + MIN),
                (s.clone(), read(Some(6.0)), T0 + 2 * MIN),
            ],
        );
        assert_eq!(fired, [0, 0, 1]);
        // Missing, then known only once over the threshold: nothing was
        // known before, so it is recorded as already true (the first-seen
        // rule; an open question for the owner).
        let fired = fired_per_poll(
            &rules,
            &[(s.clone(), read(None), T0), (s, read(Some(7.0)), T0 + MIN)],
        );
        assert_eq!(fired, [0, 0]);
    }

    #[test]
    fn the_record_time_is_the_last_message_when_known() {
        let mut s = Session::fixture("a", SessionStatus::Working);
        s.modified = "2026-01-01T00:00:00+00:00".into();
        assert_eq!(AlertInput::from_session(&s).last_record_ms, Some(T0));
        // An index entry frozen behind a transcript that kept growing.
        s.last_message_ms = Some(T0 + 20 * MIN);
        assert_eq!(
            AlertInput::from_session(&s).last_record_ms,
            Some(T0 + 20 * MIN)
        );
        // A file time moved by a line that is not a message.
        s.modified = "2026-01-01T01:00:00+00:00".into();
        assert_eq!(
            AlertInput::from_session(&s).last_record_ms,
            Some(T0 + 20 * MIN)
        );
        s.last_message_ms = None;
        assert_eq!(
            AlertInput::from_session(&s).last_record_ms,
            Some(T0 + 60 * MIN)
        );
        // `list` prints `modified` only.
        let json = serde_json::to_value(&s).unwrap();
        assert!(!json.to_string().contains("lastMessage"));
    }

    #[test]
    fn a_failed_or_panicking_cost_read_marks_the_costs_stale() {
        // A reader with no thread, driven by hand.
        let reader = CostReader {
            latest: Arc::new(Mutex::new(CostSnapshot::default())),
            wanted: Arc::new(AtomicBool::new(true)),
        };
        reader.store(
            0,
            read_catching(&|| Ok(HashMap::from([("pi:a".to_string(), 1.0)]))),
        );
        assert_eq!(reader.latest().unwrap().get("pi:a"), Some(&1.0));
        let panicked =
            read_catching(&|| -> Result<HashMap<String, f64>, String> { panic!("bad record") });
        assert_eq!(panicked, Err("the read panicked: bad record".to_string()));
        reader.store(0, panicked);
        assert_eq!(reader.latest(), None, "stale costs are not used");
        assert!(crate::debug_log::get_logs()
            .iter()
            .any(|entry| entry.message.contains("the cost rule is not being checked")));
        reader.store(0, Err("io".into()));
        assert_eq!(reader.latest(), None);
        reader.store(0, Ok(HashMap::from([("pi:a".to_string(), 2.0)])));
        assert_eq!(reader.latest().unwrap().get("pi:a"), Some(&2.0));
        reader.set_wanted(false);
        assert_eq!(reader.latest(), None);
    }

    /// A read still running when the rule is turned off is dropped when it
    /// finishes, also after the rule is turned on again.
    #[test]
    fn a_read_that_finishes_after_the_rule_is_turned_off_is_dropped() {
        let gate = Arc::new(std::sync::Barrier::new(2));
        let g = gate.clone();
        let reads = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let r = reads.clone();
        let reader = CostReader::spawn_with(Duration::from_secs(3600), move || {
            if r.fetch_add(1, Ordering::SeqCst) == 0 {
                g.wait(); // started
                g.wait(); // may finish
                Ok(HashMap::from([("pi:a".to_string(), 9.0)]))
            } else {
                Ok(HashMap::from([("pi:a".to_string(), 1.0)]))
            }
        });
        reader.set_wanted(true);
        gate.wait();
        reader.set_wanted(false);
        reader.set_wanted(true);
        gate.wait();
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(reader.latest(), None, "the old read is dropped");
        // The next read (a new generation) is kept.
        let start = Instant::now();
        while reader.latest().is_none() && start.elapsed() < Duration::from_secs(10) {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(reader.latest().unwrap().get("pi:a"), Some(&1.0));
        reader.set_wanted(false);
    }

    #[test]
    fn the_cost_reader_thread_survives_a_panicking_read() {
        let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let seen = calls.clone();
        let reader = CostReader::spawn_with(Duration::ZERO, move || {
            if seen.fetch_add(1, Ordering::SeqCst) == 0 {
                panic!("first read fails");
            }
            Ok(HashMap::from([("pi:a".to_string(), 3.0)]))
        });
        reader.set_wanted(true);
        let start = Instant::now();
        while reader.latest().is_none() && start.elapsed() < Duration::from_secs(20) {
            std::thread::sleep(Duration::from_millis(20));
        }
        // The panic did not end the thread: the next tick read again.
        assert!(calls.load(Ordering::SeqCst) >= 2);
        assert_eq!(reader.latest().unwrap().get("pi:a"), Some(&3.0));
        reader.set_wanted(false);
    }

    /// A line that is not a message (a rename's `custom-title`, Claude
    /// Code's `permission-mode`, ...) moves the file time but not the last
    /// message: the same error ending and the same wait do not alert again,
    /// and the brief `Working` the file time causes is not a stall.
    #[test]
    fn a_line_that_is_not_a_message_does_not_start_a_new_episode() {
        let all = AlertRules {
            stalled: true,
            waiting: true,
            error: true,
            ..AlertRules::default()
        };
        let mut state = AlertState::default();
        let mut poll = |status, error, now| {
            let mut s = input("a", SessionProvider::ClaudeCode, status);
            s.turn_ended_with_error = error;
            // The last message stays at T0 throughout.
            state
                .evaluate(&all, &[s], None, now)
                .iter()
                .map(|a| a.rule)
                .collect::<Vec<_>>()
        };
        use SessionStatus::*;
        assert!(poll(Working, false, T0 - MIN).is_empty());
        assert_eq!(poll(WaitingForInput, true, T0 + 10_000), [AlertRule::Error]);
        assert_eq!(
            poll(WaitingForInput, true, T0 + 30 * MIN),
            [AlertRule::Waiting]
        );
        // A rename at T0 + 40 min: `Working` for one poll from the file
        // time, then waiting again with the same error.
        assert!(poll(Working, true, T0 + 40 * MIN).is_empty(), "not a stall");
        assert!(poll(WaitingForInput, true, T0 + 40 * MIN + 10_000).is_empty());
        assert!(poll(WaitingForInput, true, T0 + 80 * MIN).is_empty());
    }

    /// Any write to the transcript restarts the `stalled` clock, but not
    /// the episode: a tool run writing only `progress` lines is not a
    /// stall, and a stall that fired does not fire again after a write.
    #[test]
    fn any_transcript_write_restarts_the_stall_clock_but_not_the_episode() {
        let rules = AlertRules {
            stalled: true,
            ..AlertRules::default()
        };
        let w = |write: i64| {
            let mut s = input("a", SessionProvider::ClaudeCode, SessionStatus::Working);
            s.last_write_ms = Some(write);
            s
        };
        // Last message 20 min old, file written 1 min ago: no stall.
        let fired = fired_per_poll(
            &rules,
            &[
                (w(T0), None, T0 + MIN),
                (w(T0 + 19 * MIN), None, T0 + 20 * MIN),
            ],
        );
        assert_eq!(fired, [0, 0]);
        // The file as old as the message: fires once. Then a write that is
        // not a message and 15 more quiet minutes: the same episode, so no
        // second alert.
        let fired = fired_per_poll(
            &rules,
            &[
                (w(T0), None, T0 + MIN),
                (w(T0), None, T0 + 20 * MIN),
                (w(T0), None, T0 + 21 * MIN),
                (w(T0 + 22 * MIN), None, T0 + 22 * MIN),
                (w(T0 + 22 * MIN), None, T0 + 37 * MIN),
                (w(T0 + 22 * MIN), None, T0 + 60 * MIN),
            ],
        );
        assert_eq!(fired, [0, 1, 0, 0, 0, 0]);
    }

    #[test]
    fn stalled_counts_from_when_the_session_turned_working() {
        let rules = AlertRules {
            stalled: true,
            ..AlertRules::default()
        };
        let w = |status| input("a", SessionProvider::ClaudeCode, status);
        let fired = fired_per_poll(
            &rules,
            &[
                (w(SessionStatus::WaitingForInput), None, T0 + MIN),
                // Working again with no new message (the file time moved).
                (w(SessionStatus::Working), None, T0 + 60 * MIN),
                (w(SessionStatus::Working), None, T0 + 74 * MIN),
                (w(SessionStatus::Working), None, T0 + 75 * MIN), // 15 min working
                (w(SessionStatus::Working), None, T0 + 76 * MIN),
            ],
        );
        assert_eq!(fired, [0, 0, 0, 1, 0]);
    }

    #[test]
    fn error_endings_without_a_record_time_each_alert() {
        let rules = AlertRules {
            error: true,
            ..AlertRules::default()
        };
        let e = |status, error| {
            let mut s = input("a", SessionProvider::Pi, status);
            s.last_record_ms = None;
            s.turn_ended_with_error = error;
            s
        };
        let fired = fired_per_poll(
            &rules,
            &[
                (e(SessionStatus::Working, false), None, T0),
                (e(SessionStatus::WaitingForInput, true), None, T0 + MIN),
                (e(SessionStatus::WaitingForInput, true), None, T0 + 2 * MIN),
                (e(SessionStatus::Working, false), None, T0 + 3 * MIN),
                (e(SessionStatus::WaitingForInput, true), None, T0 + 4 * MIN),
            ],
        );
        assert_eq!(fired, [0, 1, 0, 0, 1]);
    }

    #[test]
    fn sum_costs_adds_priced_records_per_session_key() {
        let record = |provider: &str, id: &str, cost: f64, priced: bool| {
            crate::session::cost::SessionCostRecord {
                session_id: id.into(),
                project: String::new(),
                project_name: String::new(),
                model: String::new(),
                provider: provider.into(),
                surface: None,
                agent_kind: None,
                cost,
                cost_available: priced,
                input_tokens: 0,
                cached_input_tokens: 0,
                output_tokens: 0,
                reasoning_output_tokens: 0,
                total_tokens: 0,
                timestamp: String::new(),
                date: String::new(),
                session_name: String::new(),
                source_gone: false,
            }
        };
        let costs = sum_costs(&[
            record("claudeCode", "a", 1.5, true),
            record("claudeCode", "a", 2.0, true),
            record("codex", "a", 4.0, true),
            record("pi", "b", 9.0, false),
        ]);
        assert_eq!(costs.get("claudeCode:a"), Some(&3.5));
        assert_eq!(costs.get("codex:a"), Some(&4.0));
        assert_eq!(costs.get("pi:b"), None, "an unpriced record has no cost");
    }

    /// Check an `alert` line against the field table in
    /// `docs/cli-events.md`: exactly these keys, with these types.
    fn assert_alert_schema(line: &serde_json::Value) {
        let obj = line.as_object().expect("an object");
        let rule = obj["rule"].as_str().expect("rule is a string");
        let mut expected = vec![
            "schema",
            "event",
            "rule",
            "sessionId",
            "sessionKey",
            "provider",
            "status",
            "timestamp",
        ];
        expected.extend(match rule {
            "stalled" | "waiting" => vec!["since", "minutes"],
            "cost" => vec!["costUsd", "thresholdUsd"],
            "error" => vec!["since"],
            other => panic!("unknown rule {other}"),
        });
        let mut keys: Vec<&str> = obj.keys().map(String::as_str).collect();
        keys.sort_unstable();
        expected.sort_unstable();
        assert_eq!(keys, expected, "{line}");
        assert_eq!(obj["schema"], 1);
        assert_eq!(obj["event"], "alert");
        for key in ["sessionId", "sessionKey", "timestamp"] {
            assert!(obj[key].is_string(), "{key} in {line}");
        }
        let provider = obj["provider"].as_str().unwrap();
        assert!(SessionProvider::from_key(provider).is_some(), "{line}");
        let status: SessionStatus = serde_json::from_value(obj["status"].clone()).unwrap();
        assert_ne!(status, SessionStatus::Connecting);
        if let Some(since) = obj.get("since") {
            chrono::DateTime::parse_from_rfc3339(since.as_str().unwrap()).unwrap();
        }
        if let Some(minutes) = obj.get("minutes") {
            assert!(minutes.as_u64().is_some_and(|m| m >= 1), "{line}");
        }
        for key in ["costUsd", "thresholdUsd"] {
            if let Some(v) = obj.get(key) {
                assert!(v.as_f64().is_some_and(f64::is_finite), "{key} in {line}");
            }
        }
    }

    /// One scripted poll: the time, the sessions and the costs.
    struct Poll {
        at: i64,
        sessions: Vec<Session>,
        costs: Option<HashMap<String, f64>>,
    }

    /// What the notification entry received: rule, key, the event line
    /// and the notification text.
    type Delivered = (
        AlertRule,
        String,
        serde_json::Value,
        crate::session::notification::NotificationText,
    );

    fn replay(rules: &AlertRules, polls: &[Poll]) -> Vec<Vec<Delivered>> {
        let mut state = AlertState::default();
        polls
            .iter()
            .map(|poll| {
                let mut got = Vec::new();
                run_alert_poll(
                    &mut state,
                    rules,
                    &poll.sessions,
                    poll.costs.as_ref(),
                    poll.at,
                    |session, alert| {
                        assert_eq!(session.session_key, alert.session_key);
                        got.push((
                            alert.rule,
                            alert.session_key.clone(),
                            alert.event_json("2026-01-01T00:00:00+00:00"),
                            crate::session::notification::alert_notification_text(session, alert),
                        ))
                    },
                );
                got
            })
            .collect()
    }

    fn session(
        id: &str,
        provider: SessionProvider,
        status: SessionStatus,
        modified_ms: i64,
    ) -> Session {
        let mut s = Session::fixture(id, status);
        s.provider = provider;
        s.session_key = SessionIdentity::new(provider, id).key();
        s.source_health = Some(SourceHealth::Fresh);
        s.modified = chrono::DateTime::from_timestamp_millis(modified_ms)
            .unwrap()
            .to_rfc3339();
        s
    }

    fn poll(at: i64, sessions: Vec<Session>) -> Poll {
        Poll {
            at,
            sessions,
            costs: None,
        }
    }

    /// The M11 acceptance replay. For each rule, with a fake clock: it
    /// fires once when its condition turns true; repeated polls of the same
    /// episode do not send it again; a new episode sends it again; with
    /// the rule off nothing is sent; every line matches the documented
    /// fields; and the notification entry (`run_alert_poll`'s `deliver`,
    /// which the app and `watch` use) received it with its text.
    #[test]
    fn alert_rules_replay() {
        use SessionProvider::*;
        use SessionStatus::*;
        let working = |m| session("w", ClaudeCode, Working, m);
        let waiting = |m| session("q", Codex, WaitingForInput, m);
        let errored = |m, error| {
            let mut s = session("e", Pi, WaitingForInput, m);
            s.turn_ended_with_error = error;
            s
        };
        let costly = |cost: f64| Poll {
            at: T0,
            sessions: vec![session("c", ClaudeCode, Working, T0)],
            costs: Some(HashMap::from([("claudeCode:c".to_string(), cost)])),
        };

        let scripts: Vec<(AlertRule, AlertRules, Vec<Poll>, Vec<usize>)> = vec![
            (
                AlertRule::Stalled,
                AlertRules {
                    stalled: true,
                    stalled_minutes: 15,
                    ..AlertRules::default()
                },
                vec![
                    poll(T0 + MIN, vec![working(T0)]),
                    poll(T0 + 14 * MIN, vec![working(T0)]),
                    poll(T0 + 15 * MIN, vec![working(T0)]), // fires
                    poll(T0 + 16 * MIN, vec![working(T0)]),
                    poll(T0 + 40 * MIN, vec![working(T0)]),
                    // A new record re-arms; 15 quiet minutes fire again.
                    poll(T0 + 41 * MIN, vec![working(T0 + 41 * MIN)]),
                    poll(T0 + 56 * MIN, vec![working(T0 + 41 * MIN)]), // fires
                    poll(T0 + 57 * MIN, vec![working(T0 + 41 * MIN)]),
                ],
                vec![2, 6],
            ),
            (
                AlertRule::Waiting,
                AlertRules {
                    waiting: true,
                    waiting_minutes: 30,
                    ..AlertRules::default()
                },
                vec![
                    poll(T0 + MIN, vec![waiting(T0)]),
                    poll(T0 + 30 * MIN, vec![waiting(T0)]), // fires
                    poll(T0 + 31 * MIN, vec![waiting(T0)]),
                    poll(T0 + 90 * MIN, vec![waiting(T0)]),
                    // The user answered: working, then waiting again.
                    poll(
                        T0 + 91 * MIN,
                        vec![session("q", Codex, Working, T0 + 91 * MIN)],
                    ),
                    poll(T0 + 92 * MIN, vec![waiting(T0 + 92 * MIN)]),
                    poll(T0 + 122 * MIN, vec![waiting(T0 + 92 * MIN)]), // fires
                    poll(T0 + 123 * MIN, vec![waiting(T0 + 92 * MIN)]),
                ],
                vec![1, 6],
            ),
            (
                AlertRule::Cost,
                AlertRules {
                    cost: true,
                    cost_usd: 5.0,
                    ..AlertRules::default()
                },
                vec![
                    // Costs not read yet: nothing is known.
                    poll(T0, vec![session("c", ClaudeCode, Working, T0)]),
                    costly(1.0),
                    costly(5.0),
                    costly(5.01), // fires
                    costly(7.0),
                    costly(9.0),
                ],
                vec![3],
            ),
            (
                AlertRule::Error,
                AlertRules {
                    error: true,
                    ..AlertRules::default()
                },
                vec![
                    poll(T0 + MIN, vec![errored(T0, false)]),
                    poll(T0 + 2 * MIN, vec![errored(T0 + 2 * MIN, true)]), // fires
                    poll(T0 + 3 * MIN, vec![errored(T0 + 2 * MIN, true)]),
                    poll(T0 + 9 * MIN, vec![errored(T0 + 2 * MIN, true)]),
                    // The next turn fails too, without a clean poll between.
                    poll(T0 + 10 * MIN, vec![errored(T0 + 10 * MIN, true)]), // fires
                    poll(T0 + 11 * MIN, vec![errored(T0 + 10 * MIN, true)]),
                ],
                vec![1, 4],
            ),
        ];

        for (rule, on, polls, firing) in scripts {
            let got = replay(&on, &polls);
            for (i, delivered) in got.iter().enumerate() {
                let expected = usize::from(firing.contains(&i));
                assert_eq!(
                    delivered.len(),
                    expected,
                    "{rule:?} poll {i}: {delivered:?}"
                );
                for (r, key, line, text) in delivered {
                    assert_eq!(*r, rule);
                    assert_eq!(line["rule"], rule.as_str());
                    assert_eq!(line["sessionKey"], key.as_str());
                    assert_alert_schema(line);
                    let session = &polls[i].sessions[0];
                    assert_eq!(text.title, "investigate", "the usual title");
                    assert_eq!(text.redacted_title, "project");
                    assert!(text
                        .body
                        .starts_with(&format!("{}: ", session.session_name)));
                    let alert_line = text.body.split_once(": ").unwrap().1;
                    assert!(!alert_line.contains("investigate"), "no prompt text");
                }
            }

            // The same polls with the rule off: nothing reaches the entry.
            let off = replay(&AlertRules::default(), &polls);
            assert!(off.iter().all(Vec::is_empty), "{rule:?} off: {off:?}");
            // And with every other rule on, this rule's alerts are gone.
            let mut others = all_on();
            match rule {
                AlertRule::Stalled => others.stalled = false,
                AlertRule::Waiting => others.waiting = false,
                AlertRule::Cost => others.cost = false,
                AlertRule::Error => others.error = false,
            }
            let rest = replay(&others, &polls);
            assert!(
                rest.iter().flatten().all(|(r, ..)| *r != rule),
                "{rule:?} off among others"
            );
        }
    }

    #[test]
    fn alert_lines_match_the_documented_examples() {
        let alert = Alert {
            rule: AlertRule::Waiting,
            session_key: "codex:019a".into(),
            session_id: "019a".into(),
            provider: SessionProvider::Codex,
            status: SessionStatus::WaitingForInput,
            since_ms: Some(T0),
            minutes: Some(30),
            cost_usd: None,
            threshold_usd: None,
        };
        assert_eq!(
            alert.event_json("2026-01-01T00:30:02+00:00"),
            serde_json::json!({
                "schema": 1, "event": "alert", "rule": "waiting",
                "sessionId": "019a", "sessionKey": "codex:019a",
                "provider": "codex", "status": "WaitingForInput",
                "since": "2026-01-01T00:00:00+00:00", "minutes": 30,
                "timestamp": "2026-01-01T00:30:02+00:00",
            })
        );
        let cost = Alert {
            rule: AlertRule::Cost,
            provider: SessionProvider::ClaudeCode,
            session_key: "claudeCode:2503".into(),
            session_id: "2503".into(),
            status: SessionStatus::Working,
            since_ms: None,
            minutes: None,
            cost_usd: Some(5.42),
            threshold_usd: Some(5.0),
        };
        assert_eq!(
            cost.event_json("t"),
            serde_json::json!({
                "schema": 1, "event": "alert", "rule": "cost",
                "sessionId": "2503", "sessionKey": "claudeCode:2503",
                "provider": "claudeCode", "status": "Working",
                "costUsd": 5.42, "thresholdUsd": 5.0, "timestamp": "t",
            })
        );
    }

    #[test]
    fn labels_carry_no_conversation_text() {
        let base = Alert {
            rule: AlertRule::Stalled,
            session_key: "claudeCode:a".into(),
            session_id: "a".into(),
            provider: SessionProvider::ClaudeCode,
            status: SessionStatus::Working,
            since_ms: Some(T0),
            minutes: Some(15),
            cost_usd: None,
            threshold_usd: None,
        };
        assert_eq!(base.label(), "No new activity for 15 min");
        let waiting = Alert {
            rule: AlertRule::Waiting,
            minutes: Some(30),
            ..base.clone()
        };
        assert_eq!(waiting.label(), "Waiting for you for 30 min");
        let cost = Alert {
            rule: AlertRule::Cost,
            cost_usd: Some(5.126),
            threshold_usd: Some(5.0),
            ..base.clone()
        };
        assert_eq!(cost.label(), "Cost over $5.00");
        let error = Alert {
            rule: AlertRule::Error,
            ..base
        };
        assert_eq!(error.label(), "Turn ended with an error");
    }
}
