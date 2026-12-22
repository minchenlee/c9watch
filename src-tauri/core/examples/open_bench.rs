//! Repeatable timing of opening one Claude Code session in the app: the
//! conversation (without and with tool rows), its JSON, and the activity.
//!
//! Run (reads only):
//!
//! ```text
//! cargo run --release -p c9watch-core --example open_bench -- <session-id>...
//! ```

use c9watch_core::session::activity::session_activity;
use c9watch_core::session::conversation::get_conversation_data_for_provider_with_progress;
use c9watch_core::session::SessionProvider;
use std::time::Instant;

fn main() {
    println!("session   tools  read_ms  json_ms  json_mb  rows");
    for id in std::env::args().skip(1) {
        for tools in [false, true, false, true] {
            let start = Instant::now();
            let conversation = get_conversation_data_for_provider_with_progress(
                &id,
                Some(SessionProvider::ClaudeCode),
                tools,
                &mut |_, _| {},
            );
            let read = start.elapsed().as_secs_f64() * 1000.0;
            match conversation {
                Ok(conversation) => {
                    let start = Instant::now();
                    let json = serde_json::to_string(&conversation).unwrap_or_default();
                    println!(
                        "{:.8}  {tools:<5}  {read:>7.1}  {:>7.1}  {:>7.2}  {}",
                        id,
                        start.elapsed().as_secs_f64() * 1000.0,
                        json.len() as f64 / 1e6,
                        conversation.messages.len()
                    );
                }
                Err(error) => println!("{id:.8}  {tools}  error: {error}"),
            }
        }
        for _ in 0..2 {
            let start = Instant::now();
            let activity = session_activity(&id, SessionProvider::ClaudeCode);
            let read = start.elapsed().as_secs_f64() * 1000.0;
            let bytes = activity
                .and_then(|a| serde_json::to_string(&a).map_err(|e| e.to_string()))
                .map(|json| json.len())
                .unwrap_or_default();
            println!(
                "{id:.8}  activity  {read:>7.1}  json_mb {:.2}",
                bytes as f64 / 1e6
            );
        }
    }
}
