//! Codex half of the activity timeline: reads the rollout files of one
//! thread and returns the facts `activity::assemble` turns into the
//! timeline.
//!
//! See the contract in `session/activity.rs`.
//!
//! Not written yet: both functions return an empty [`RawActivity`], so
//! `c9watch activity codex:<id>` prints an empty timeline.

use super::activity::RawActivity;
use std::path::Path;

/// The activity of the Codex thread `session_id`, read from the rollout
/// files under `home/.codex/sessions`.
pub(crate) fn extract(home: &Path, session_id: &str) -> Result<RawActivity, String> {
    extract_under(
        &super::codex_archive::default_sessions_root(home),
        session_id,
    )
}

/// [`extract`] with the rollout files read under `sessions_root`.
pub(crate) fn extract_under(sessions_root: &Path, thread_id: &str) -> Result<RawActivity, String> {
    let _ = (sessions_root, thread_id);
    Ok(RawActivity::default())
}
