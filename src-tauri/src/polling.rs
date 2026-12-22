//! The app's end of the engine (`c9watch_core::engine`): it hands what the
//! engine finds to the windows, the system notifications, the desktop widget
//! and the web clients.

pub use crate::session::enrichment::{detect_and_enrich_sessions, Session};

use crate::session::alerts::{Alert, AlertRules};
use crate::session::DetectionDiagnostics;
use c9watch_core::engine::EngineHost;
use std::sync::Mutex;
use tauri::{AppHandle, Emitter, Manager};

/// The diagnostics from the latest poll, for pages that start listening for
/// `diagnostic-update` after it was emitted.
#[derive(Default)]
pub struct LatestDiagnostics(pub Mutex<DetectionDiagnostics>);

/// The Tauri app as the engine's host.
pub struct AppHost {
    pub app: AppHandle,
    /// Session lists for web clients.
    pub sessions_tx: tokio::sync::broadcast::Sender<String>,
    /// Notifications for web clients.
    pub notifications_tx: tokio::sync::broadcast::Sender<String>,
}

impl EngineHost for AppHost {
    fn alert_rules(&self) -> AlertRules {
        crate::notifications::alert_rules(&self.app)
    }

    fn alert(&self, session: &Session, alert: &Alert) -> bool {
        crate::notifications::notify_alert(&self.app, session, alert)
    }

    fn status_changed(&self, session: &Session) {
        crate::notifications::notify(&self.app, session);
    }

    /// macOS has its own notifications, with preferences
    /// ([`Self::status_changed`]).
    #[cfg(not(target_os = "macos"))]
    fn notification(&self, text: &crate::session::notification::NotificationText) {
        use tauri_plugin_notification::NotificationExt;
        if let Err(e) = self
            .app
            .notification()
            .builder()
            .title(&text.title)
            .body(&text.body)
            .show()
        {
            crate::debug_log::log_error(&format!("Failed to show notification: {e}"));
        }
    }

    fn web_notification(&self, json: String) {
        let _ = self.notifications_tx.send(json);
    }

    fn sessions_changed(&self, sessions: &[Session], json: Option<String>) {
        #[cfg(target_os = "macos")]
        crate::macos_widget::publish(sessions);
        if let Err(e) = self.app.emit("sessions-updated", sessions) {
            crate::debug_log::log_error(&format!("Failed to emit sessions-updated: {e}"));
        }
        if let Some(json) = json {
            let _ = self.sessions_tx.send(json);
        }
    }

    fn diagnostics_changed(&self, diagnostics: &DetectionDiagnostics) {
        if let Some(latest) = self.app.try_state::<LatestDiagnostics>() {
            if let Ok(mut latest) = latest.0.lock() {
                *latest = diagnostics.clone();
            }
        }
        if let Err(e) = self.app.emit("diagnostic-update", diagnostics) {
            crate::debug_log::log_error(&format!("Failed to emit diagnostic-update: {e}"));
        }
    }
}
