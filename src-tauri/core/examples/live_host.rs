//! The part of the app that answers `c9watch list`, `status` and `tree`,
//! without the window: a detector that polls every 3.5 s, as the app's
//! does, and the socket of `c9watch_core::cli::live`.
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
    loop {
        let detected = detector.lock().unwrap().detect();
        if let Ok((detected, diagnostics)) = detected {
            if let Ok((sessions, _)) = enrich_detected_sessions(detected, diagnostics) {
                c9watch_core::session::away::refresh_index(&sessions);
            }
        }
        std::thread::sleep(Duration::from_millis(3500));
    }
}
