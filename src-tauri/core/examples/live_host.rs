//! The part of the app that answers `c9watch list`, `status` and `tree`,
//! without the window: a detector that polls every 3.5 s and when a record
//! changes, as the app's does, and the socket of `c9watch_core::cli::live`.
//!
//! For timing those commands against a running app on a machine with no
//! GUI. It listens on the same socket as the app, so do not run it beside
//! the app.
//!
//! ```text
//! cargo run --release -p c9watch-core --features cli --example live_host
//! ```

use c9watch_core::cli::live;
use c9watch_core::session::enrichment::enrich_detected_sessions;
use c9watch_core::session::file_events::ChangeSignal;
use c9watch_core::session::DetectorState;
use std::sync::{Arc, Mutex};
use std::time::Duration;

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
    // `C9WATCH_HOST_LOG=1` prints a line for each poll.
    let log = std::env::var_os("C9WATCH_HOST_LOG").is_some();
    let started = std::time::Instant::now();
    let mut file_events = ChangeSignal::for_user_home();
    let mut woke = false;
    loop {
        if log {
            let reason = if woke { "file event" } else { "timer" };
            println!("poll {:.2} {reason}", started.elapsed().as_secs_f64());
        }
        let detected = detector.lock().unwrap().detect();
        if let Ok((detected, diagnostics)) = detected {
            if let Ok((sessions, _)) = enrich_detected_sessions(detected, diagnostics) {
                c9watch_core::session::away::refresh_index(&sessions);
            }
        }
        woke = file_events.wait(Duration::from_millis(3500));
    }
}
