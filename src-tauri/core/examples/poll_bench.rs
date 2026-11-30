//! Repeatable timing of the GUI background poll, without the GUI.
//!
//! One iteration runs the same steps as `start_polling` in
//! `src-tauri/src/polling.rs`, minus the Tauri emit and notifications:
//! detect, enrich, workers overlay, away index, serialize. The detector
//! state lives across iterations, as it does in the app, so iteration 1 is
//! the cold poll and the rest are steady state.
//!
//! Run (reads the real `~/.claude`, `~/.codex`, ...; writes nothing):
//!
//! ```text
//! cargo run --release -p c9watch-core --example poll_bench -- [polls] [sleep_ms] [dump.json]
//! ```
//!
//! `dump.json` gets the session list of the last poll, to compare the output
//! of two builds field by field.
//!
//! Output: one line per poll (ms per step), then a summary with the median
//! and p95 of the steady-state polls, CPU time per poll (`getrusage`, this
//! process plus its child processes) and peak RSS.

use c9watch_core::session::enrichment::enrich_detected_sessions;
use c9watch_core::session::DetectorState;
use std::time::{Duration, Instant};

fn rusage(who: libc::c_int) -> libc::rusage {
    let mut usage = std::mem::MaybeUninit::<libc::rusage>::uninit();
    // SAFETY: `getrusage` fills the struct; both `who` values are valid.
    unsafe {
        libc::getrusage(who, usage.as_mut_ptr());
        usage.assume_init()
    }
}

/// User + system CPU time of this process plus its waited-for children.
/// The children matter: a poll that spawns `ps` or `claude` spends most of
/// its CPU there.
fn cpu_ms() -> f64 {
    let tv = |t: libc::timeval| t.tv_sec as f64 * 1000.0 + t.tv_usec as f64 / 1000.0;
    [libc::RUSAGE_SELF, libc::RUSAGE_CHILDREN]
        .into_iter()
        .map(rusage)
        .map(|u| tv(u.ru_utime) + tv(u.ru_stime))
        .sum()
}

fn max_rss_mb() -> f64 {
    let usage = rusage(libc::RUSAGE_SELF);
    // macOS reports bytes, Linux kilobytes.
    if cfg!(target_os = "macos") {
        usage.ru_maxrss as f64 / (1024.0 * 1024.0)
    } else {
        usage.ru_maxrss as f64 / 1024.0
    }
}

fn percentile(sorted: &[f64], p: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let idx = ((sorted.len() as f64 - 1.0) * p).round() as usize;
    sorted[idx]
}

fn main() {
    let mut args = std::env::args().skip(1);
    let polls: usize = args.next().and_then(|a| a.parse().ok()).unwrap_or(20);
    let sleep_ms: u64 = args.next().and_then(|a| a.parse().ok()).unwrap_or(0);
    let dump = args.next();
    let mut last_json = String::new();

    let mut detector = DetectorState::new();
    let mut wall = Vec::with_capacity(polls);
    let mut cpu = Vec::with_capacity(polls);
    let mut sessions_seen = 0;

    println!("poll  detect_ms  enrich_ms  overlay_ms  away_ms  json_ms  total_ms  cpu_ms  sessions  json_bytes");
    for i in 1..=polls {
        let cpu0 = cpu_ms();
        let t0 = Instant::now();
        let detected = detector.detect();
        let t1 = Instant::now();
        let enriched = match detected {
            Ok((detected, diag)) => enrich_detected_sessions(detected, diag),
            Err(e) => Err(format!("Detect failed: {e}")),
        };
        let t2 = Instant::now();
        let (mut sessions, _diag) = match enriched {
            Ok(v) => v,
            Err(e) => {
                println!("{i:>4}  error: {e}");
                continue;
            }
        };
        c9watch_core::session::workers::apply_workers_overlay(&mut sessions);
        let t3 = Instant::now();
        c9watch_core::session::away::refresh_index(&sessions);
        let t4 = Instant::now();
        let json = serde_json::to_string(&sessions).unwrap_or_default();
        let t5 = Instant::now();
        let cpu1 = cpu_ms();

        let ms = |a: Instant, b: Instant| (b - a).as_secs_f64() * 1000.0;
        println!(
            "{i:>4}  {:>9.2}  {:>9.2}  {:>10.2}  {:>7.2}  {:>7.2}  {:>8.2}  {:>6.2}  {:>8}  {:>10}",
            ms(t0, t1),
            ms(t1, t2),
            ms(t2, t3),
            ms(t3, t4),
            ms(t4, t5),
            ms(t0, t5),
            cpu1 - cpu0,
            sessions.len(),
            json.len(),
        );
        if i > 1 {
            wall.push(ms(t0, t5));
            cpu.push(cpu1 - cpu0);
        }
        sessions_seen = sessions.len();
        last_json = json;
        if sleep_ms > 0 {
            std::thread::sleep(Duration::from_millis(sleep_ms));
        }
    }

    if let Some(path) = dump {
        if let Err(e) = std::fs::write(&path, &last_json) {
            eprintln!("could not write {path}: {e}");
        }
    }

    wall.sort_by(|a, b| a.total_cmp(b));
    cpu.sort_by(|a, b| a.total_cmp(b));
    println!(
        "summary steady_polls={} sessions={} wall_median_ms={:.2} wall_p95_ms={:.2} cpu_median_ms={:.2} cpu_p95_ms={:.2} max_rss_mb={:.1}",
        wall.len(),
        sessions_seen,
        percentile(&wall, 0.5),
        percentile(&wall, 0.95),
        percentile(&cpu, 0.5),
        percentile(&cpu, 0.95),
        max_rss_mb(),
    );
}
