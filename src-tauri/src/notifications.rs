//! macOS notification preferences and content. Web notifications remain independent.
use crate::session::alerts::{Alert, AlertRule, AlertRules};
use crate::session::{is_question_tool, Session, SessionStatus};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::Mutex,
    time::{Duration, Instant},
};
use tauri::{AppHandle, Manager};
#[cfg(not(target_os = "macos"))]
use tauri_plugin_notification::NotificationExt;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Preferences {
    pub enabled: bool,
    pub reply_ready: bool,
    pub questions: bool,
    pub permissions: bool,
    pub detail: Detail,
    pub sound: bool,
    pub cooldown_seconds: u64,
    /// Alert rules (roadmap M11). Every rule is off by default.
    pub alerts: AlertRules,
}
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub enum Detail {
    Brief,
    #[default]
    Detailed,
}
impl Default for Preferences {
    fn default() -> Self {
        Self {
            enabled: true,
            reply_ready: true,
            questions: true,
            permissions: true,
            detail: Detail::Detailed,
            sound: false,
            cooldown_seconds: 30,
            alerts: AlertRules::default(),
        }
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Event {
    Reply,
    Question,
    Permission,
    Alert(AlertRule),
}
impl Event {
    fn from_session(s: &Session) -> Option<Self> {
        match s.status {
            SessionStatus::WaitingForInput => Some(Self::Reply),
            SessionStatus::NeedsAttention => {
                Some(if is_question_tool(s.pending_tool_name.as_deref()) {
                    Self::Question
                } else {
                    Self::Permission
                })
            }
            _ => None,
        }
    }
    /// The event's line in the body. Alerts build theirs from the alert
    /// (`alert_content`), so they have none here.
    fn label(self) -> &'static str {
        match self {
            Self::Reply => "Reply ready",
            Self::Question => "Your response needed",
            Self::Permission => "Permission needed",
            Self::Alert(_) => "",
        }
    }
    fn enabled(self, p: &Preferences) -> bool {
        p.enabled
            && match self {
                Self::Reply => p.reply_ready,
                Self::Question => p.questions,
                Self::Permission => p.permissions,
                Self::Alert(rule) => p.alerts.enabled(rule),
            }
    }
}
struct StateData {
    prefs: Preferences,
    sent: HashMap<(String, Event), Instant>,
}
pub struct NotificationState {
    path: PathBuf,
    data: Mutex<StateData>,
    #[cfg(target_os = "macos")]
    delivery: std::sync::mpsc::SyncSender<Delivery>,
}
#[cfg(target_os = "macos")]
struct Delivery {
    title: String,
    body: String,
    sound: bool,
}

/// Native delivery must not share the async executor used by transcript scans.
/// A bounded queue also keeps a burst of session events from growing without limit.
#[cfg(target_os = "macos")]
fn delivery_worker(identifier: String) -> Result<std::sync::mpsc::SyncSender<Delivery>, String> {
    let (tx, rx) = std::sync::mpsc::sync_channel::<Delivery>(64);
    std::thread::Builder::new()
        .name("native-notifications".into())
        .spawn(move || {
            // macOS permits setting the process application identifier only once.
            if let Err(error) = notify_rust::set_application(&identifier) {
                crate::debug_log::log_error(&format!(
                    "Native notification initialization failed: {error}"
                ));
                return;
            }
            for item in rx {
                let result = (|| -> Result<(), String> {
                    let mut notification = notify_rust::Notification::new();
                    notification.summary(&item.title).body(&item.body);
                    if item.sound {
                        notification.sound_name("Glass");
                    }
                    notification.show().map_err(|e| e.to_string())?;
                    Ok(())
                })();
                if let Err(error) = result {
                    crate::debug_log::log_error(&format!(
                        "Native notification delivery failed: {error}"
                    ));
                }
            }
        })
        .map_err(|e| e.to_string())?;
    Ok(tx)
}
pub fn initialize(app: &AppHandle) -> Result<(), String> {
    let path = app
        .path()
        .app_config_dir()
        .map_err(|e| e.to_string())?
        .join("notifications.json");
    let prefs = match std::fs::read(&path) {
        Ok(bytes) => load_preferences(&bytes),
        Err(_) => Preferences::default(),
    };
    app.manage(NotificationState {
        #[cfg(target_os = "macos")]
        delivery: delivery_worker(app.config().identifier.clone())?,
        path,
        data: Mutex::new(StateData {
            prefs,
            sent: HashMap::new(),
        }),
    });
    Ok(())
}
/// Read saved preferences. `alerts` is read on its own and leniently
/// (`AlertRules::from_saved`): a bad alert value turns only its rule off and
/// is logged, and never resets the other preferences.
fn load_preferences(bytes: &[u8]) -> Preferences {
    let parsed = serde_json::from_slice::<serde_json::Value>(bytes).and_then(|mut value| {
        let alerts = value
            .as_object_mut()
            .and_then(|obj| obj.remove("alerts"))
            .unwrap_or(serde_json::Value::Null);
        let mut prefs = serde_json::from_value::<Preferences>(value)?;
        let (rules, problems) = AlertRules::from_saved(&alerts);
        for problem in problems {
            crate::debug_log::log_warn(&format!("Notification preferences: {problem}"));
        }
        prefs.alerts = rules;
        Ok(prefs)
    });
    parsed.unwrap_or_else(|e| {
        crate::debug_log::log_error(&format!("Invalid notification preferences: {e}"));
        Preferences::default()
    })
}
#[tauri::command]
pub fn get_notification_preferences(
    state: tauri::State<'_, NotificationState>,
) -> Result<Preferences, String> {
    Ok(state.data.lock().map_err(|e| e.to_string())?.prefs.clone())
}
#[tauri::command]
pub fn save_notification_preferences(
    state: tauri::State<'_, NotificationState>,
    preferences: Preferences,
) -> Result<Preferences, String> {
    if preferences.cooldown_seconds > 600 {
        return Err("Cooldown must be between 0 and 600 seconds".into());
    }
    preferences.alerts.validate()?;
    let mut data = state.data.lock().map_err(|e| e.to_string())?;
    std::fs::create_dir_all(state.path.parent().ok_or("Missing preferences directory")?)
        .map_err(|e| e.to_string())?;
    let tmp = state.path.with_extension("json.tmp");
    std::fs::write(
        &tmp,
        serde_json::to_vec_pretty(&preferences).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    std::fs::rename(tmp, &state.path).map_err(|e| e.to_string())?;
    data.prefs = preferences.clone();
    Ok(preferences)
}
fn compact(s: &str, limit: usize) -> String {
    let clean = s.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut result: String = clean.chars().take(limit).collect();
    if clean.chars().count() > limit {
        result.push('…');
    }
    result
}
/// An alert's title and body: the same title as a status notification,
/// and `{alert} · {provider} · {project}`. Never a preview, whatever the
/// detail setting.
fn alert_content(s: &Session, alert: &Alert) -> (String, String) {
    let (title, _) = content(s, Event::Alert(alert.rule), Detail::Brief);
    let project = std::path::Path::new(&s.project_path)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or(&s.session_name);
    let body = format!(
        "{} · {} · {}",
        alert.label(),
        s.provider.label(),
        compact(project, 40)
    );
    (title, body)
}
fn content(s: &Session, event: Event, detail: Detail) -> (String, String) {
    let name = s
        .custom_title
        .as_deref()
        .or(s.codex_title.as_deref())
        .or(s.cursor_title.as_deref())
        .or(s.ai_title.as_deref())
        .filter(|v| !v.trim().is_empty())
        .unwrap_or(&s.first_prompt);
    let title = compact(
        if name.trim().is_empty() {
            &s.session_name
        } else {
            name
        },
        80,
    );
    let provider = s.provider.label();
    let project = std::path::Path::new(&s.project_path)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or(&s.session_name);
    let mut body = format!(
        "{} · {} · {}",
        event.label(),
        provider,
        compact(project, 40)
    );
    if detail == Detail::Detailed {
        let preview = match event {
            Event::Reply => s.notification_preview.clone().unwrap_or_default(),
            Event::Question => s
                .pending_tool_input
                .as_ref()
                .and_then(|v| v.get("questions"))
                .and_then(|v| v.as_array())
                .map(|qs| {
                    qs.iter()
                        .filter_map(|q| q.get("question")?.as_str())
                        .collect::<Vec<_>>()
                        .join("; ")
                })
                .filter(|v| !v.is_empty())
                .unwrap_or_else(|| s.notification_preview.clone().unwrap_or_default()),
            Event::Permission => {
                let input = s
                    .pending_tool_input
                    .as_ref()
                    .and_then(|v| {
                        ["command", "file_path", "path", "description"]
                            .iter()
                            .find_map(|k| v.get(*k).and_then(|v| v.as_str()))
                    })
                    .unwrap_or("");
                format!(
                    "{}{}{}",
                    s.pending_tool_name.as_deref().unwrap_or("Tool approval"),
                    if input.is_empty() { "" } else { ": " },
                    input
                )
            }
            Event::Alert(_) => String::new(),
        };
        if !preview.trim().is_empty() {
            body.push_str(&format!("\n{}", compact(&preview, 240)));
        }
    }
    (title, body)
}
fn show(app: &AppHandle, title: &str, body: &str, sound: bool) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        app.state::<NotificationState>()
            .delivery
            .try_send(Delivery {
                title: title.into(),
                body: body.into(),
                sound,
            })
            .map_err(|e| format!("Native notification queue unavailable: {e}"))
    }
    #[cfg(not(target_os = "macos"))]
    {
        let mut notification = app.notification().builder().title(title).body(body);
        if sound {
            notification = notification.sound("Glass");
        }
        notification.show().map_err(|e| e.to_string())
    }
}
fn on_cooldown(
    sent: &HashMap<(String, Event), Instant>,
    key: &(String, Event),
    seconds: u64,
) -> bool {
    sent.get(key)
        .is_some_and(|t| t.elapsed() < Duration::from_secs(seconds))
}
pub fn notify(app: &AppHandle, session: &Session) {
    if !cfg!(target_os = "macos") {
        return;
    }
    let Some(event) = Event::from_session(session) else {
        return;
    };
    let state = app.state::<NotificationState>();
    let Ok(mut data) = state.data.lock() else {
        return;
    };
    if let Err(e) = send_notification(
        &mut data,
        &session.session_key,
        event,
        |detail| content(session, event, detail),
        |title, body, sound| show(app, title, body, sound),
    ) {
        crate::debug_log::log_error(&format!("Notification failed: {e}"));
    }
}
/// The saved alert rules, for the poll. Default (all off) when the state
/// is not there.
pub fn alert_rules(app: &AppHandle) -> AlertRules {
    app.try_state::<NotificationState>()
        .and_then(|state| state.data.lock().ok().map(|d| d.prefs.alerts.clone()))
        .unwrap_or_default()
}
/// Send one alert (roadmap M11) as a native notification, through the same
/// preferences (master switch, rule, sound) and cooldown as the macOS
/// status notifications. Returns whether it was handed to the system: not
/// when the switch, the rule or the cooldown held it back, or delivery
/// failed. The rules can only be turned on in Settings on macOS (the only
/// platform the app ships for); elsewhere they are off unless
/// `notifications.json` is edited, and then this same gate applies.
pub fn notify_alert(app: &AppHandle, session: &Session, alert: &Alert) -> bool {
    let state = app.state::<NotificationState>();
    let Ok(mut data) = state.data.lock() else {
        return false;
    };
    match send_alert(&mut data, session, alert, |title, body, sound| {
        show(app, title, body, sound)
    }) {
        Ok(delivered) => delivered,
        Err(e) => {
            crate::debug_log::log_error(&format!("Alert notification failed: {e}"));
            false
        }
    }
}
fn send_alert(
    data: &mut StateData,
    session: &Session,
    alert: &Alert,
    deliver: impl FnOnce(&str, &str, bool) -> Result<(), String>,
) -> Result<bool, String> {
    let mut delivered = false;
    send_notification(
        data,
        &session.session_key,
        Event::Alert(alert.rule),
        |_| alert_content(session, alert),
        |title, body, sound| {
            deliver(title, body, sound)?;
            delivered = true;
            Ok(())
        },
    )?;
    Ok(delivered)
}
// Both native sources share the saved preference and successful-delivery
// history. There is no additional fixed GUI cooldown for core events.
fn send_notification(
    data: &mut StateData,
    session_key: &str,
    event: Event,
    make_content: impl FnOnce(Detail) -> (String, String),
    deliver: impl FnOnce(&str, &str, bool) -> Result<(), String>,
) -> Result<(), String> {
    if !event.enabled(&data.prefs) {
        return Ok(());
    }
    data.sent
        .retain(|_, time| time.elapsed() < Duration::from_secs(600));
    let key = (session_key.to_string(), event);
    if on_cooldown(&data.sent, &key, data.prefs.cooldown_seconds) {
        return Ok(());
    }
    let (title, body) = make_content(data.prefs.detail);
    deliver(&title, &body, data.prefs.sound)?;
    data.sent.insert(key, Instant::now());
    Ok(())
}

#[tauri::command]
pub fn test_native_notification(
    app: AppHandle,
    state: tauri::State<'_, NotificationState>,
) -> Result<(), String> {
    if !cfg!(target_os = "macos") {
        return Err("Available on macOS only".into());
    }
    let data = state.data.lock().map_err(|e| e.to_string())?;
    let body = if data.prefs.detail == Detail::Detailed {
        "Reply ready · Codex · c9watch\nNotification preview is ready. Your selected sound and detail settings are applied."
    } else {
        "Reply ready · Codex · c9watch"
    };
    show(&app, "c9watch · Test notification", body, data.prefs.sound)
}
#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    #[test]
    fn detailed_reply_and_brief_privacy() {
        let mut s = Session::codex_subagent_fixture();
        s.status = SessionStatus::WaitingForInput;
        s.notification_preview = Some("Tests passed. Ready for review.".into());
        let (title, body) = content(&s, Event::Reply, Detail::Detailed);
        assert_eq!(title, "Codex thread title");
        assert!(body.contains("Codex · project"));
        assert!(body.contains("Tests passed"));
        assert!(!content(&s, Event::Reply, Detail::Brief)
            .1
            .contains("Tests passed"));
        assert!(!body.contains("Finished working"));
    }
    #[test]
    fn questions_and_permissions_include_actionable_content() {
        let mut s = Session::codex_subagent_fixture();
        s.status = SessionStatus::NeedsAttention;
        s.pending_tool_name = Some("AskUserQuestion".into());
        s.pending_tool_input =
            Some(serde_json::json!({"questions":[{"question":"Which branch should I use?"}]}));
        assert_eq!(Event::from_session(&s), Some(Event::Question));
        assert!(content(&s, Event::Question, Detail::Detailed)
            .1
            .contains("Which branch"));
        s.pending_tool_name = Some("Bash".into());
        s.pending_tool_input =
            Some(serde_json::json!({"command":"cargo test", "secret":"never dump unknown fields"}));
        assert_eq!(Event::from_session(&s), Some(Event::Permission));
        let body = content(&s, Event::Permission, Detail::Detailed).1;
        assert!(body.contains("Bash: cargo test"));
        assert!(!body.contains("secret"));
        s.pending_tool_name = Some("Edit".into());
        s.pending_tool_input = Some(serde_json::json!({"file_path": "/tmp/project/file.rs"}));
        assert!(content(&s, Event::Permission, Detail::Detailed)
            .1
            .contains("Edit: /tmp/project/file.rs"));
    }
    #[test]
    fn absent_reply_does_not_use_activity_or_old_prompt() {
        let mut s = Session::codex_subagent_fixture();
        s.latest_message = "private thinking".into();
        assert!(!content(&s, Event::Reply, Detail::Detailed)
            .1
            .contains("private thinking"));
    }

    #[test]
    fn cooldown_is_per_provider_session_and_event() {
        let sent = HashMap::from([(("codex:same".into(), Event::Reply), Instant::now())]);
        assert!(on_cooldown(&sent, &("codex:same".into(), Event::Reply), 30));
        assert!(!on_cooldown(
            &sent,
            &("codex:same".into(), Event::Permission),
            30
        ));
        assert!(!on_cooldown(
            &sent,
            &("claudeCode:same".into(), Event::Reply),
            30
        ));
        assert!(!on_cooldown(&sent, &("codex:same".into(), Event::Reply), 0));
    }
    #[test]
    fn native_delivery_uses_saved_cooldown_without_a_fixed_minimum() {
        let mut data = StateData {
            prefs: serde_json::from_str(r#"{"cooldownSeconds":120,"sound":true}"#).unwrap(),
            sent: HashMap::from([(
                ("codex:same".into(), Event::Reply),
                Instant::now() - Duration::from_secs(45),
            )]),
        };
        let mut delivered = 0;
        let mut send = |data: &mut StateData, key: &str, event| {
            send_notification(
                data,
                key,
                event,
                |detail| {
                    assert_eq!(detail, Detail::Detailed);
                    ("title".into(), "body".into())
                },
                |_, _, sound| {
                    assert!(sound);
                    delivered += 1;
                    Ok(())
                },
            )
            .unwrap();
        };
        send(&mut data, "codex:same", Event::Reply); // user's 120 s, not 30 s
        send(&mut data, "codex:same", Event::Permission); // separate event
        send(&mut data, "claudeCode:same", Event::Reply); // separate provider
        data.sent.insert(
            ("codex:same".into(), Event::Reply),
            Instant::now() - Duration::from_secs(121),
        );
        send(&mut data, "codex:same", Event::Reply);
        data.prefs.cooldown_seconds = 0;
        send(&mut data, "codex:same", Event::Reply);
        send(&mut data, "codex:same", Event::Reply);
        data.prefs.cooldown_seconds = 600;
        data.sent.insert(
            ("codex:same".into(), Event::Reply),
            Instant::now() - Duration::from_secs(599),
        );
        send(&mut data, "codex:same", Event::Reply);
        data.sent.insert(
            ("codex:same".into(), Event::Reply),
            Instant::now() - Duration::from_secs(601),
        );
        send(&mut data, "codex:same", Event::Reply);
        assert_eq!(delivered, 6);
    }

    #[test]
    fn failed_native_delivery_does_not_start_cooldown() {
        let mut data = StateData {
            prefs: Preferences::default(),
            sent: HashMap::new(),
        };
        assert!(send_notification(
            &mut data,
            "codex:same",
            Event::Reply,
            |_| ("title".into(), "body".into()),
            |_, _, _| Err("queue full".into()),
        )
        .is_err());
        assert!(data.sent.is_empty());
        data.prefs.enabled = false;
        send_notification(
            &mut data,
            "codex:same",
            Event::Reply,
            |_| panic!("disabled notifications must not read content"),
            |_, _, _| panic!("disabled notifications must not deliver"),
        )
        .unwrap();
        assert!(data.sent.is_empty());
    }

    #[test]
    fn partial_settings_keep_defaults() {
        let p: Preferences = serde_json::from_str(r#"{"enabled":false}"#).unwrap();
        assert!(!p.enabled);
        assert!(p.questions);
        assert_eq!(p.cooldown_seconds, 30);
    }
    fn waiting_alert(session: &Session) -> Alert {
        Alert {
            rule: AlertRule::Waiting,
            session_key: session.session_key.clone(),
            session_id: session.id.clone(),
            provider: session.provider,
            status: session.status.clone(),
            since_ms: Some(0),
            minutes: Some(30),
            cost_usd: None,
            threshold_usd: None,
        }
    }

    #[test]
    fn alert_content_has_the_usual_title_and_no_preview() {
        let mut s = Session::codex_subagent_fixture();
        s.status = SessionStatus::WaitingForInput;
        s.notification_preview = Some("private reply text".into());
        s.project_path = "/Users/me/c9watch".into();
        let (title, body) = alert_content(&s, &waiting_alert(&s));
        assert_eq!(title, "Codex thread title");
        assert_eq!(body, "Waiting for you for 30 min · Codex · c9watch");
        assert!(!body.contains("private"));
    }

    #[test]
    fn alerts_are_off_by_default_and_follow_their_rule_and_the_master_switch() {
        let mut p = Preferences::default();
        for rule in AlertRule::ALL {
            assert!(!Event::Alert(rule).enabled(&p), "{rule:?}");
        }
        p.alerts.waiting = true;
        assert!(Event::Alert(AlertRule::Waiting).enabled(&p));
        assert!(!Event::Alert(AlertRule::Cost).enabled(&p));
        p.enabled = false;
        assert!(!Event::Alert(AlertRule::Waiting).enabled(&p));
        let saved: Preferences = serde_json::from_str(r#"{"enabled":true}"#).unwrap();
        assert_eq!(
            saved.alerts,
            AlertRules::default(),
            "older files keep working"
        );
    }

    #[test]
    fn an_alert_reaches_native_delivery_once_per_cooldown_and_never_when_off() {
        let s = Session::codex_subagent_fixture();
        let alert = waiting_alert(&s);
        let mut data = StateData {
            prefs: Preferences::default(),
            sent: HashMap::new(),
        };
        let mut delivered = Vec::new();
        let mut send = |data: &mut StateData| {
            send_alert(data, &s, &alert, |title, body, _| {
                delivered.push((title.to_string(), body.to_string()));
                Ok(())
            })
            .unwrap()
        };
        assert!(!send(&mut data)); // the rule is off
        data.prefs.alerts.waiting = true;
        data.prefs.enabled = false;
        assert!(!send(&mut data)); // the master switch is off
        data.prefs.enabled = true;
        assert!(send(&mut data));
        assert!(!send(&mut data)); // within the cooldown
        assert_eq!(delivered.len(), 1);
        assert!(delivered[0].1.starts_with("Waiting for you for 30 min"));
    }

    #[test]
    fn a_bad_alert_value_turns_off_only_its_rule_and_keeps_other_preferences() {
        let saved = br#"{"enabled":false,"sound":true,"cooldownSeconds":90,"detail":"brief",
            "alerts":{"stalled":true,"stalledMinutes":0,"waiting":true,"waitingMinutes":20,
                      "cost":true,"costUsd":"lots","error":true}}"#;
        let p = load_preferences(saved);
        assert!(!p.enabled && p.sound);
        assert_eq!(p.cooldown_seconds, 90);
        assert_eq!(p.detail, Detail::Brief);
        assert!(!p.alerts.stalled && p.alerts.stalled_minutes == 15);
        assert!(p.alerts.waiting && p.alerts.waiting_minutes == 20);
        assert!(!p.alerts.cost && p.alerts.cost_usd == 5.0);
        assert!(p.alerts.error);
        // `alerts` of the wrong type: every rule off, the rest kept.
        let p = load_preferences(br#"{"sound":true,"alerts":"on"}"#);
        assert!(p.sound);
        assert_eq!(p.alerts, AlertRules::default());
        // Without `alerts`, and a broken file, as before.
        assert_eq!(
            load_preferences(br#"{"enabled":false}"#),
            Preferences {
                enabled: false,
                ..Preferences::default()
            }
        );
        assert_eq!(load_preferences(b"{not json"), Preferences::default());
        // What Settings saves is still read strictly and checked.
        assert!(serde_json::from_slice::<Preferences>(saved.as_slice()).is_err());
        let out_of_range: Preferences =
            serde_json::from_str(r#"{"alerts":{"stalledMinutes":0}}"#).unwrap();
        assert!(out_of_range.alerts.validate().is_err());
    }

    #[test]
    fn unicode_preview_is_bounded() {
        assert_eq!(compact("  你好\n世界 ", 4), "你好 世…");
    }
    #[test]
    fn event_filters_are_independent() {
        let mut p = Preferences::default();
        p.reply_ready = false;
        assert!(!Event::Reply.enabled(&p));
        assert!(Event::Permission.enabled(&p));
        p.enabled = false;
        assert!(!Event::Question.enabled(&p));
    }
}
