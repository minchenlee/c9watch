//! The app's background work without the window, for soak tests
//! (`scripts/soak/`): the engine the app runs (`c9watch_core::engine`: the
//! poll and the local index worker), and the socket that answers
//! `c9watch list`, `status` and `tree`. The alert rules are all on, except
//! cost, so their state is part of the test.
//!
//! It listens on the same socket as the app, so do not run it beside the
//! app.
//!
//! ```text
//! cargo run --release -p c9watch-core --features cli --example soak_host
//! ```
//!
//! - `C9WATCH_SOAK_POLL_MS`: time between two polls (default 3500, the
//!   app's). A shorter one runs days of polls in hours.
//! - `C9WATCH_SOAK_IMPORT_S`: time between two local index passes (default
//!   10800, the app's).
//! - `C9WATCH_SOAK_REVIEW_S`: time between two reads of the review queue
//!   (default 300, the app's while the REVIEW tab is closed), over the last
//!   `C9WATCH_SOAK_REVIEW_WINDOW_S` seconds (default 86400, the app's).
//! - `C9WATCH_SOAK_STATE`: a file that gets each poll's session list (what
//!   the app would show) and when that poll started, for comparing with
//!   what the soak test expects.
//! - `C9WATCH_HOST_LOG=1` prints a line for each poll.

use c9watch_core::cli::live;
use c9watch_core::engine::{self, index::LocalIndexState, EngineHost, Schedule};
use c9watch_core::session::alerts::AlertRules;
use c9watch_core::session::enrichment::Session;
use c9watch_core::session::{local_index, DetectorState};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

fn env_u64(name: &str, default: u64) -> u64 {
    std::env::var(name)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

/// Writes down each poll instead of showing it.
struct SoakHost {
    log: bool,
    state_file: Option<PathBuf>,
    started: Instant,
    polls: AtomicU64,
}

impl EngineHost for SoakHost {
    fn alert_rules(&self) -> AlertRules {
        AlertRules {
            stalled: true,
            waiting: true,
            error: true,
            ..AlertRules::default()
        }
    }

    fn sessions_changed(&self, _: &[Session], _: Option<String>) {}

    fn polled(&self, started_ms: i64, sessions: &[Session], notified: usize) {
        let state = serde_json::json!({ "startedMs": started_ms, "sessions": sessions });
        if let (Some(path), Ok(json)) = (&self.state_file, serde_json::to_vec(&state)) {
            use c9watch_core::state_file::{write_cache, Access};
            let _ = write_cache(path, &json, Access::Keep);
        }
        let poll = self.polls.fetch_add(1, Ordering::Relaxed);
        if self.log {
            println!(
                "poll {poll} {:.2} sessions={} notified={notified}",
                self.started.elapsed().as_secs_f64(),
                sessions.len()
            );
        }
    }
}

fn main() {
    // The poll runs on its own thread: a panic there must end the soak.
    let report = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |panic| {
        report(panic);
        std::process::abort();
    }));
    let Some(socket) = live::default_socket_path() else {
        eprintln!("no data folder");
        std::process::exit(1);
    };
    let detector = Arc::new(Mutex::new(DetectorState::new()));
    if let Err(error) = live::serve(&socket, live::detect_with(detector.clone())) {
        eprintln!("{}: {error}", socket.display());
        std::process::exit(1);
    }
    println!("listening on {}", socket.display());

    let schedule = Schedule {
        poll: Duration::from_millis(env_u64("C9WATCH_SOAK_POLL_MS", 3500)),
        index: Duration::from_secs(env_u64("C9WATCH_SOAK_IMPORT_S", 3 * 60 * 60)),
    };
    let host = SoakHost {
        log: std::env::var_os("C9WATCH_HOST_LOG").is_some(),
        state_file: std::env::var_os("C9WATCH_SOAK_STATE").map(PathBuf::from),
        started: Instant::now(),
        polls: AtomicU64::new(0),
    };
    let home: Option<PathBuf> = dirs::home_dir();
    let index = Arc::new(LocalIndexState::new(local_index::default_index_path()));
    engine::start(detector, index, host, schedule);

    let review_every = Duration::from_secs(env_u64("C9WATCH_SOAK_REVIEW_S", 300));
    let review_window_ms = env_u64("C9WATCH_SOAK_REVIEW_WINDOW_S", 86_400) as i64 * 1000;
    // `get_review_queue`, which the main window calls on a timer.
    loop {
        std::thread::sleep(review_every);
        let store = c9watch_core::session::review::default_store_path()
            .and_then(|p| c9watch_core::session::review::ReviewStore::read(&p).ok())
            .unwrap_or_default();
        let cards = c9watch_core::session::review::default_cards_path();
        if let (Some(home), Some(cards)) = (&home, cards) {
            let now = chrono::Utc::now().timestamp_millis();
            let _ = c9watch_core::session::review::review_queue_keeping_cards(
                home,
                &store,
                now - review_window_ms,
                now,
                &cards,
            );
        }
    }
}
