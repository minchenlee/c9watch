//! The app's background work without the window, for soak tests
//! (`scripts/soak/`): the poll loop of `src-tauri/src/polling.rs` (detect,
//! enrich, away index, review bases, live relations, notification
//! transitions), the local index import worker, and the socket that answers
//! `c9watch list`, `status` and `tree`.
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
use c9watch_core::session::enrichment::enrich_detected_sessions;
use c9watch_core::session::file_events::ChangeSignal;
use c9watch_core::session::local_index::{self, import, LocalIndex};
use c9watch_core::session::transitions::notification_transitions;
use c9watch_core::session::DetectorState;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

fn env_u64(name: &str, default: u64) -> u64 {
    std::env::var(name)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

/// One pass of the app's local index worker (`local_index_commands::run_pass`).
fn import_pass(home: &std::path::Path, index_path: &std::path::Path) {
    if let Some(dir) = index_path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let Ok(mut index) = LocalIndex::open(index_path) else {
        return;
    };
    let cost_cache = home.join(".claude").join("cost-cache.json");
    let now = now_ms();
    let _ = import::import_metadata(home, &cost_cache, &mut index, now);
    let options = import::ImportOptions {
        activity_budget: Some(Duration::from_secs(20)),
        ..import::ImportOptions::default()
    };
    let _ = import::import_activity(home, &mut index, now, &options);
    let _ = index.set_last_import_ms(now);
}

fn main() {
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

    let poll = Duration::from_millis(env_u64("C9WATCH_SOAK_POLL_MS", 3500));
    let import_every = Duration::from_secs(env_u64("C9WATCH_SOAK_IMPORT_S", 3 * 60 * 60));
    let log = std::env::var_os("C9WATCH_HOST_LOG").is_some();
    let state_file = std::env::var_os("C9WATCH_SOAK_STATE").map(PathBuf::from);
    let home: Option<PathBuf> = dirs::home_dir();
    let index_path = local_index::default_index_path();
    let baselines_path = c9watch_core::session::changes::default_baselines_path();

    if let (Some(home), Some(index_path)) = (home.clone(), index_path.clone()) {
        std::thread::spawn(move || loop {
            std::thread::sleep(import_every.min(Duration::from_secs(90)));
            import_pass(&home, &index_path);
            std::thread::sleep(import_every.saturating_sub(Duration::from_secs(90)));
        });
    }

    let review_every = Duration::from_secs(env_u64("C9WATCH_SOAK_REVIEW_S", 300));
    let review_window_ms = env_u64("C9WATCH_SOAK_REVIEW_WINDOW_S", 86_400) as i64 * 1000;
    if let Some(home) = home.clone() {
        // `get_review_queue`, which the main window calls on a timer.
        std::thread::spawn(move || loop {
            std::thread::sleep(review_every);
            let store = c9watch_core::session::review::default_store_path()
                .and_then(|p| c9watch_core::session::review::ReviewStore::read(&p).ok())
                .unwrap_or_default();
            if let Some(cards) = c9watch_core::session::review::default_cards_path() {
                let now = now_ms();
                let _ = c9watch_core::session::review::review_queue_keeping_cards(
                    &home,
                    &store,
                    now - review_window_ms,
                    now,
                    &cards,
                );
            }
        });
    }

    let started = Instant::now();
    let mut file_events = ChangeSignal::for_user_home();
    let mut previous_status = HashMap::new();
    let mut baseline_seen: HashSet<String> = HashSet::new();
    let mut live_recorder = local_index::relations::LiveRecorder::default();
    let mut first_cycle = true;
    let mut polls: u64 = 0;
    loop {
        let poll_started_ms = now_ms();
        let detected = detector.lock().unwrap_or_else(|e| e.into_inner()).detect();
        if let Ok((detected, diagnostics)) = detected {
            if let Ok((sessions, _)) = enrich_detected_sessions(detected, diagnostics) {
                c9watch_core::session::away::refresh_index(&sessions);
                // `polling::record_new_baselines`
                let fresh: Vec<(String, PathBuf)> = sessions
                    .iter()
                    .filter(|s| baseline_seen.insert(s.session_key.clone()))
                    .filter(|s| !s.project_path.is_empty())
                    .map(|s| (s.session_key.clone(), PathBuf::from(&s.project_path)))
                    .collect();
                if !first_cycle && !fresh.is_empty() {
                    if let Some(path) = baselines_path.as_deref() {
                        let _ = c9watch_core::session::changes::record_baselines(path, &fresh);
                    }
                }
                if let Some(path) = index_path.as_deref() {
                    let _ = live_recorder.record(path, &sessions, now_ms());
                }
                let notified =
                    notification_transitions(&mut previous_status, first_cycle, &sessions).len();
                let state =
                    serde_json::json!({ "startedMs": poll_started_ms, "sessions": &sessions });
                if let (Some(path), Ok(json)) = (&state_file, serde_json::to_string(&state)) {
                    let tmp = path.with_extension("tmp");
                    if std::fs::write(&tmp, json).is_ok() {
                        let _ = std::fs::rename(&tmp, path);
                    }
                }
                first_cycle = false;
                if log {
                    println!(
                        "poll {} {:.2} sessions={} notified={notified}",
                        polls,
                        started.elapsed().as_secs_f64(),
                        sessions.len()
                    );
                }
            }
        }
        polls += 1;
        file_events.wait(poll);
    }
}
