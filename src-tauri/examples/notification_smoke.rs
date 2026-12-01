//! Opt-in native macOS smoke test. Run only inside a separate QA bundle.
//! Emits exactly three notifications; disabled and duplicate attempts must stay silent.
use c9watch_lib::{
    notifications::{self, Preferences},
    session::{Session, SessionStatus},
};
use std::time::Duration;
use tauri::Manager;
fn main() {
    assert!(
        std::env::args().any(|arg| arg == "--native-smoke"),
        "Pass --native-smoke to explicitly send test notifications"
    );
    tauri::Builder::default()
        .plugin(tauri_plugin_notification::init())
        .setup(|app| {
            notifications::initialize(app.handle()).map_err(std::io::Error::other)?;
            let handle = app.handle().clone();
            std::thread::spawn(move || {
                let run = || -> Result<(), String> {
                    let mut session = Session::codex_subagent_fixture();
                    session.session_key = "codex:notification-native-smoke".into();
                    session.status = SessionStatus::WaitingForInput;
                    session.notification_preview = Some("Native reply preview: the requested change is ready for review.".into());
                    session.custom_title = Some("Notification QA · MUST NOT APPEAR".into());
                    let mut prefs = Preferences { enabled: false, ..Preferences::default() };
                    notifications::save_notification_preferences(handle.state(), prefs.clone())?;
                    notifications::notify(&handle, &session);
                    prefs.enabled = true; prefs.reply_ready = false;
                    notifications::save_notification_preferences(handle.state(), prefs.clone())?;
                    notifications::notify(&handle, &session);
                    prefs.reply_ready = true;
                    notifications::save_notification_preferences(handle.state(), prefs.clone())?;
                    session.custom_title = Some("Notification QA · Reply".into());
                    notifications::notify(&handle, &session);
                    notifications::notify(&handle, &session); // same event: suppressed
                    std::thread::sleep(Duration::from_secs(7));
                    session.status = SessionStatus::NeedsAttention;
                    session.pending_tool_name = Some("AskUserQuestion".into());
                    session.pending_tool_input = Some(serde_json::json!({"questions":[{"question":"Which branch should I use?"}]}));
                    session.custom_title = Some("Notification QA · Question".into());
                    notifications::notify(&handle, &session); // distinct event: no reply cooldown
                    notifications::notify(&handle, &session);
                    std::thread::sleep(Duration::from_secs(7));
                    session.pending_tool_name = Some("Bash".into());
                    session.pending_tool_input = Some(serde_json::json!({"command":"cargo test --lib"}));
                    session.custom_title = Some("Notification QA · Permission".into());
                    notifications::notify(&handle, &session);
                    notifications::notify(&handle, &session);
                    prefs.questions = false; prefs.permissions = false;
                    notifications::save_notification_preferences(handle.state(), prefs)?;
                    session.session_key = "codex:notification-filter-smoke".into(); // no existing cooldown
                    session.custom_title = Some("Notification QA · MUST NOT APPEAR".into());
                    notifications::notify(&handle, &session);
                    session.pending_tool_name = Some("AskUserQuestion".into());
                    notifications::notify(&handle, &session);
                    notifications::save_notification_preferences(handle.state(), Preferences::default())?;
                    std::thread::sleep(Duration::from_secs(7));
                    Ok(())
                };
                match run() {
                    Ok(()) => { println!("SMOKE COMPLETE: expect exactly Reply, Question, Permission; no duplicates or MUST NOT APPEAR"); handle.exit(0); }
                    Err(error) => { eprintln!("SMOKE FAILED: {error}"); handle.exit(1); }
                }
            });
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("native smoke app failed");
}
