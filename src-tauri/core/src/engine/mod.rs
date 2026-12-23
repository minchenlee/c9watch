//! The engine: the background work of c9watch while it runs. It polls for
//! sessions, decides what to notify about and keeps the local index up to
//! date. It shows nothing: an [`EngineHost`] does.
//!
//! The desktop app (`src-tauri/src/polling.rs`) and the soak test
//! (`examples/soak_host.rs`) run this same code.

pub mod index;
mod poll;

use crate::session::alerts::{Alert, AlertRules};
use crate::session::enrichment::Session;
use crate::session::notification::NotificationText;
use crate::session::{DetectionDiagnostics, DetectorState};
use index::LocalIndexState;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Time between two polls when no harness writes a record.
pub const POLL_INTERVAL: Duration = Duration::from_millis(3500);

/// Who the engine works for: it is told what there is to show. Called on the
/// engine's poll thread, in the order things happened; the next poll waits
/// for it. A method that is not implemented drops what it is told.
pub trait EngineHost: Send + Sync + 'static {
    /// The user's alert rules, asked on every poll. Default: all off.
    fn alert_rules(&self) -> AlertRules {
        AlertRules::default()
    }

    /// Show one alert. Returns whether it was shown: a shown error alert
    /// replaces "Reply ready" for its session.
    fn alert(&self, _session: &Session, _alert: &Alert) -> bool {
        false
    }

    /// A session now needs the user, or its turn ended. Sent every time, for
    /// a host with a cooldown of its own.
    fn status_changed(&self, _session: &Session) {}

    /// The text of the same event, at most once in 30 s for a session.
    fn notification(&self, _text: &NotificationText) {}

    /// The JSON of a notification or an alert for web clients. It holds
    /// conversation text: `gateway` removes that for clients without access.
    fn web_notification(&self, _json: String) {}

    /// The session list changed. `json` is `sessions` as sent to web
    /// clients.
    fn sessions_changed(&self, sessions: &[Session], json: Option<String>);

    /// The diagnostics changed, the stale marks included.
    fn diagnostics_changed(&self, _diagnostics: &DetectionDiagnostics) {}

    /// A poll that found the sessions ended, changed or not. `notified` is
    /// how many sessions it had a status notification for.
    fn polled(&self, _started_ms: i64, _sessions: &[Session], _notified: usize) {}
}

/// How often the engine works.
#[derive(Debug, Clone, Copy)]
pub struct Schedule {
    /// Between two polls; a harness that writes a record ends the wait.
    pub poll: Duration,
    /// Between two passes over the local index.
    pub index: Duration,
}

impl Default for Schedule {
    /// The app's.
    fn default() -> Self {
        Self {
            poll: POLL_INTERVAL,
            index: index::PASS_INTERVAL,
        }
    }
}

/// Starts the poll thread and the local index worker. `index` is shared with
/// whoever changes the index on the user's request.
pub fn start(
    detector: Arc<Mutex<DetectorState>>,
    index: Arc<LocalIndexState>,
    host: impl EngineHost,
    schedule: Schedule,
) {
    let index_path = index.path().ok().map(Into::into);
    index::start(index, schedule.index);
    std::thread::spawn(move || {
        let mut poller = poll::Poller::new(detector, Arc::new(host), index_path);
        // Ends the wait between two polls when a harness writes a record.
        let mut file_events = crate::session::file_events::ChangeSignal::for_user_home();
        loop {
            poller.poll();
            file_events.wait(schedule.poll);
        }
    });
}
