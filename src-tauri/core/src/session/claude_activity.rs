//! Claude Code half of the activity timeline: reads one session transcript
//! and returns the facts `activity::assemble` turns into the timeline.
//!
//! See the contract in `session/activity.rs`.
//!
//! Not written yet: both functions return an empty [`RawActivity`], so
//! `c9watch activity claudeCode:<id>` prints an empty timeline.

use super::activity::RawActivity;
use std::path::Path;

/// The activity of the Claude Code session `session_id`, read from the
/// transcript under `home/.claude/projects`.
pub(crate) fn extract(home: &Path, session_id: &str) -> Result<RawActivity, String> {
    let _ = (home, session_id);
    Ok(extract_from_lines(std::iter::empty::<&str>()))
}

/// [`extract`] over the transcript's lines, one JSON record each, in file
/// order. The seam for unit tests.
pub(crate) fn extract_from_lines(lines: impl IntoIterator<Item = impl AsRef<str>>) -> RawActivity {
    let _ = lines.into_iter().count();
    RawActivity::default()
}
