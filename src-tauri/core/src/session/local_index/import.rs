//! Filling the local index from the harness folders (M14 WP1).
//!
//! This file fixes the entry points that the CLI (`c9watch index update`)
//! and the app's background worker call. The bodies are filled in by the
//! import work package.

use super::{IndexError, LocalIndex};
use serde::Serialize;
use std::path::Path;
use std::time::Duration;

/// Sources modified within this window are skipped by the activity pass: a
/// session that is still being written is read again on a later pass.
pub const DEFAULT_QUIET_WINDOW_MS: i64 = 10 * 60 * 1000;

/// Limits for one import pass.
#[derive(Debug, Clone)]
pub struct ImportOptions {
    /// Wall-clock budget of the activity pass; `None` means no limit.
    pub activity_budget: Option<Duration>,
    /// See [`DEFAULT_QUIET_WINDOW_MS`].
    pub quiet_window_ms: i64,
}

impl Default for ImportOptions {
    fn default() -> Self {
        Self {
            activity_budget: None,
            quiet_window_ms: DEFAULT_QUIET_WINDOW_MS,
        }
    }
}

/// What one pass did. Counts only; never names or content.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportReport {
    pub sessions_seen: u64,
    pub sessions_changed: u64,
    pub cost_sessions_changed: u64,
    pub activity_extracted: u64,
    pub marked_gone: u64,
    pub pruned: u64,
    /// True when the activity pass stopped on its budget with work left.
    pub activity_pending: bool,
}

/// The cheap pass: session metadata and per-day cost rows for every session
/// the harness folders under `home` still hold, gone marks for indexed
/// sessions whose source file no longer exists, then retention pruning.
pub fn import_metadata(
    _home: &Path,
    _cost_cache_path: &Path,
    _index: &mut LocalIndex,
    _now_ms: i64,
) -> Result<ImportReport, IndexError> {
    Ok(ImportReport::default())
}

/// The slow pass: activity summaries for indexed sessions whose source
/// changed since the stored fingerprint, oldest source first.
pub fn import_activity(
    _home: &Path,
    _index: &mut LocalIndex,
    _now_ms: i64,
    _options: &ImportOptions,
) -> Result<ImportReport, IndexError> {
    Ok(ImportReport::default())
}

/// Both passes, metadata first; the reports are added together.
pub fn run_import(
    home: &Path,
    cost_cache_path: &Path,
    index: &mut LocalIndex,
    now_ms: i64,
    options: &ImportOptions,
) -> Result<ImportReport, IndexError> {
    let mut report = import_metadata(home, cost_cache_path, index, now_ms)?;
    let activity = import_activity(home, index, now_ms, options)?;
    report.activity_extracted += activity.activity_extracted;
    report.activity_pending = activity.activity_pending;
    Ok(report)
}
