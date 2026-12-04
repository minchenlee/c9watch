//! The local index in the app (M14): the Settings commands and the
//! background import worker.
//!
//! Local only: these are Tauri commands of the main window. The WebSocket
//! server serves none of them, and the popover has no permission for them.
//!
//! One piece of work at a time: an import pass, a retention change and a
//! clear all take [`LocalIndexState::work`]. A pass that finds it taken
//! skips its turn, so nothing imports while a clear runs; a clear waits for
//! a running pass to end. Errors are logged; they never reach another
//! feature.
//!
//! Rows whose transcript is gone cannot be rebuilt, so every command that
//! removes rows needs `confirm: true`: a clear always, a retention change
//! when it would remove anything now ([`preview_at`] tells the UI how
//! much). A file that cannot be read as an index is never cleared,
//! replaced or deleted.

use crate::debug_log;
use crate::session::local_index::{
    self,
    import::{self, ImportOptions},
    IndexError, IndexStats, LocalIndex, DEFAULT_RETENTION_DAYS,
};
use serde::Serialize;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tauri::{AppHandle, Manager, State};

/// The first pass waits this long after launch, so it never competes with
/// the first session scan, history load and cost load.
pub const FIRST_PASS_DELAY: Duration = Duration::from_secs(90);
/// Time between passes, and after a pass that found a file it cannot write.
pub const PASS_INTERVAL: Duration = Duration::from_secs(3 * 60 * 60);
/// Time to the next pass while the activity pass has work left (a first
/// run over a large history), and after a pass skipped because the index
/// was busy (a clear, a retention change, another writer) or panicked.
pub const CATCH_UP_INTERVAL: Duration = Duration::from_secs(10 * 60);
/// Wall-clock budget of one activity pass.
pub const ACTIVITY_BUDGET: Duration = Duration::from_secs(20);

/// Shown (and returned as the error) when the file at the index path cannot
/// be read as an index: garbage, another database, unreadable.
pub const UNREADABLE_MESSAGE: &str = "The index file could not be read. c9watch left it untouched.";

/// What the Settings group shows. `stats` is `None` while there is no
/// index file (it is not created just to answer) and when the file cannot
/// be read (`unreadable`).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalIndexStatus {
    pub path: PathBuf,
    pub exists: bool,
    /// A file is there but cannot be read as an index. Left untouched.
    pub unreadable: bool,
    pub stats: Option<IndexStats>,
    /// The retention in effect: from the file, else the default. `None` =
    /// keep forever.
    pub retention_days: Option<u32>,
}

/// What a retention change would remove now.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RetentionPreview {
    pub sessions: u64,
    /// Of `sessions`, those whose transcript is gone: they cannot be
    /// restored.
    pub gone_sessions: u64,
}

/// Shared by the commands and the worker.
#[derive(Debug)]
pub struct LocalIndexState {
    path: Option<PathBuf>,
    work: Mutex<()>,
}

impl LocalIndexState {
    pub fn new(path: Option<PathBuf>) -> Self {
        Self {
            path,
            work: Mutex::new(()),
        }
    }

    fn path(&self) -> Result<&Path, String> {
        self.path
            .as_deref()
            .ok_or_else(|| "No data directory for the local index on this system".to_string())
    }

    /// Wait for the running piece of work, if any.
    fn lock_work(&self) -> MutexGuard<'_, ()> {
        self.work.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// `None` when another piece of work runs.
    fn try_lock_work(&self) -> Option<MutexGuard<'_, ()>> {
        match self.work.try_lock() {
            Ok(guard) => Some(guard),
            Err(std::sync::TryLockError::Poisoned(e)) => Some(e.into_inner()),
            Err(std::sync::TryLockError::WouldBlock) => None,
        }
    }
}

// ── Confirmation rules (pure) ───────────────────────────────────────

/// A clear removes everything: it always needs `confirm`.
pub fn check_clear_confirm(confirm: bool) -> Result<(), String> {
    if confirm {
        Ok(())
    } else {
        Err("Clearing the local index needs confirmation".into())
    }
}

/// A retention change that would remove sessions now needs `confirm`; one
/// that removes nothing does not. 0 days is refused.
pub fn check_retention_change(
    days: Option<u32>,
    removes: RetentionPreview,
    confirm: bool,
) -> Result<(), String> {
    if days == Some(0) {
        return Err(IndexError::InvalidRetention(0).to_string());
    }
    if removes.sessions > 0 && !confirm {
        return Err(format!(
            "This retention removes {} sessions now and needs confirmation",
            removes.sessions
        ));
    }
    Ok(())
}

// ── Operations on an explicit path ──────────────────────────────────

fn err(context: &str, error: IndexError) -> String {
    format!("{context}: {error}")
}

/// Whether an open error means the file is there but is not an index this
/// build can use (as opposed to busy or missing).
fn is_unusable_file(error: &IndexError) -> bool {
    match error {
        IndexError::NotFound(_) => false,
        IndexError::Sqlite(e) => !matches!(
            e.sqlite_error_code(),
            Some(rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked)
        ),
        _ => true,
    }
}

/// Open the existing index read-only. `Ok(None)` when there is no file;
/// an unreadable file is an error carrying [`UNREADABLE_MESSAGE`].
fn open_existing(path: &Path) -> Result<Option<LocalIndex>, String> {
    match LocalIndex::open_read_only(path) {
        Ok(index) => {
            // A garbage file opens; reading it fails.
            index.stats().map_err(|e| unreadable(path, e))?;
            Ok(Some(index))
        }
        Err(IndexError::NotFound(_)) => Ok(None),
        Err(e) => Err(unreadable(path, e)),
    }
}

fn unreadable(path: &Path, error: IndexError) -> String {
    debug_log::log_warn(&format!(
        "[local-index] {} cannot be read: {error}",
        path.display()
    ));
    UNREADABLE_MESSAGE.to_string()
}

/// Status of the index at `path`. Never creates or changes the file.
pub fn status_at(path: &Path) -> LocalIndexStatus {
    let missing = || LocalIndexStatus {
        path: path.to_path_buf(),
        exists: false,
        unreadable: false,
        stats: None,
        retention_days: Some(DEFAULT_RETENTION_DAYS),
    };
    let unusable = || LocalIndexStatus {
        path: path.to_path_buf(),
        exists: true,
        unreadable: true,
        stats: None,
        retention_days: None,
    };
    match LocalIndex::open_read_only(path) {
        Ok(index) => match index.stats() {
            Ok(stats) => LocalIndexStatus {
                path: path.to_path_buf(),
                exists: true,
                unreadable: false,
                retention_days: stats.retention_days,
                stats: Some(stats),
            },
            Err(_) => unusable(),
        },
        Err(IndexError::NotFound(_)) => missing(),
        Err(_) => unusable(),
    }
}

/// What setting the retention to `days` would remove at `now_ms`. Never
/// creates the file.
pub fn preview_at(path: &Path, days: Option<u32>, now_ms: i64) -> Result<RetentionPreview, String> {
    if days == Some(0) {
        return Err(IndexError::InvalidRetention(0).to_string());
    }
    let Some(index) = open_existing(path)? else {
        return Ok(RetentionPreview::default());
    };
    let (sessions, gone_sessions) = index
        .count_prunable(now_ms, days)
        .map_err(|e| err("Failed to read the local index", e))?;
    Ok(RetentionPreview {
        sessions,
        gone_sessions,
    })
}

/// Set the retention (`None` = forever) and prune at once, so the count
/// shown afterwards matches the new setting. Refused when it would remove
/// sessions and `confirm` is false, and on a file that cannot be read.
pub fn set_retention_at(
    path: &Path,
    days: Option<u32>,
    confirm: bool,
    now_ms: i64,
) -> Result<LocalIndexStatus, String> {
    let removes = preview_at(path, days, now_ms)?;
    check_retention_change(days, removes, confirm)?;
    let mut index = LocalIndex::open(path).map_err(|e| {
        if is_unusable_file(&e) {
            unreadable(path, e)
        } else {
            err("Failed to open the local index", e)
        }
    })?;
    index
        .set_retention_days(days)
        .map_err(|e| err("Failed to save the retention", e))?;
    index
        .prune(now_ms)
        .map_err(|e| err("Failed to apply the retention", e))?;
    drop(index);
    Ok(status_at(path))
}

/// Remove every session from the index at `path`. Without a file there is
/// nothing to clear, and none is created. A file that cannot be read as an
/// index is left as it is.
pub fn clear_at(path: &Path, confirm: bool) -> Result<LocalIndexStatus, String> {
    check_clear_confirm(confirm)?;
    if open_existing(path)?.is_none() {
        return Ok(status_at(path));
    }
    let mut index = LocalIndex::open(path).map_err(|e| {
        if is_unusable_file(&e) {
            unreadable(path, e)
        } else {
            err("Failed to open the local index", e)
        }
    })?;
    let removed = index
        .clear()
        .map_err(|e| err("Failed to clear the local index", e))?;
    drop(index);
    debug_log::log_info(&format!(
        "[local-index] cleared {removed} sessions on request"
    ));
    Ok(status_at(path))
}

// ── The worker ──────────────────────────────────────────────────────

/// What one pass leaves for the scheduler.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PassOutcome {
    /// Done; nothing left for the activity pass.
    Done,
    /// The activity pass stopped on its budget with work left.
    Pending,
    /// Skipped: the index was busy (another piece of work, another writer)
    /// or the pass panicked. Worth trying again soon.
    Skipped,
    /// The file is there but this build cannot write it (not an index,
    /// unreadable, or a newer schema). Trying again soon would not help.
    Unwritable(String),
}

/// One import pass over the harness folders under `home` into the index at
/// `index_path`: metadata first, then activity within the budget. Errors
/// are logged, except [`PassOutcome::Unwritable`], which the caller logs
/// once.
pub fn run_pass(
    home: &Path,
    cost_cache_path: &Path,
    index_path: &Path,
    now_ms: i64,
) -> PassOutcome {
    let mut index = match LocalIndex::open(index_path) {
        Ok(index) => index,
        Err(e) if is_unusable_file(&e) => {
            return PassOutcome::Unwritable(format!("{} cannot be used: {e}", index_path.display()))
        }
        Err(e) => {
            debug_log::log_warn(&format!("[local-index] import skipped: {e}"));
            return PassOutcome::Skipped;
        }
    };
    if index.is_read_only() {
        return PassOutcome::Unwritable(format!(
            "{} was written by a newer c9watch and is read-only here",
            index_path.display()
        ));
    }
    if let Err(e) = import::import_metadata(home, cost_cache_path, &mut index, now_ms) {
        debug_log::log_warn(&format!("[local-index] metadata pass failed: {e}"));
    }
    let options = ImportOptions {
        activity_budget: Some(ACTIVITY_BUDGET),
        ..ImportOptions::default()
    };
    let pending = match import::import_activity(home, &mut index, now_ms, &options) {
        Ok(report) => report.activity_pending,
        Err(e) => {
            debug_log::log_warn(&format!("[local-index] activity pass failed: {e}"));
            false
        }
    };
    if let Err(e) = index.set_last_import_ms(now_ms) {
        debug_log::log_warn(&format!("[local-index] failed to record the pass: {e}"));
    }
    if pending {
        PassOutcome::Pending
    } else {
        PassOutcome::Done
    }
}

/// Run `pass`; a panic inside it is logged and counts as skipped, so the
/// worker thread lives on.
pub fn guarded_pass(pass: impl FnOnce() -> PassOutcome) -> PassOutcome {
    match catch_unwind(AssertUnwindSafe(pass)) {
        Ok(outcome) => outcome,
        Err(panic) => {
            let message = panic
                .downcast_ref::<&str>()
                .map(|s| s.to_string())
                .or_else(|| panic.downcast_ref::<String>().cloned())
                .unwrap_or_else(|| "unknown panic".into());
            debug_log::log_error(&format!("[local-index] import pass panicked: {message}"));
            PassOutcome::Skipped
        }
    }
}

/// Time to the pass after one that ended with `outcome`.
pub fn next_delay(outcome: &PassOutcome) -> Duration {
    match outcome {
        PassOutcome::Done | PassOutcome::Unwritable(_) => PASS_INTERVAL,
        PassOutcome::Pending | PassOutcome::Skipped => CATCH_UP_INTERVAL,
    }
}

/// Logs an unwritable file once per app run, not on every pass.
#[derive(Debug, Default)]
pub struct UnwritableLog {
    logged: bool,
}

impl UnwritableLog {
    /// The message to log for `outcome`, if any.
    pub fn note(&mut self, outcome: &PassOutcome) -> Option<String> {
        match outcome {
            PassOutcome::Unwritable(reason) if !self.logged => {
                self.logged = true;
                Some(format!(
                    "[local-index] import stopped: {reason}; the file is left as it is"
                ))
            }
            _ => None,
        }
    }
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|d| i64::try_from(d.as_millis()).ok())
        .unwrap_or(0)
}

// ── App wiring ──────────────────────────────────────────────────────

/// Manage the shared state and start the worker thread.
pub fn start(app: &AppHandle) {
    let state = Arc::new(LocalIndexState::new(local_index::default_index_path()));
    app.manage(state.clone());
    let home = app.path().home_dir().ok();
    let spawned = std::thread::Builder::new()
        .name("local-index".into())
        .spawn(move || worker(state, home));
    if let Err(e) = spawned {
        debug_log::log_error(&format!("[local-index] worker not started: {e}"));
    }
}

fn worker(state: Arc<LocalIndexState>, home: Option<PathBuf>) {
    let (Some(home), Ok(index_path)) = (home, state.path().map(Path::to_path_buf)) else {
        debug_log::log_warn("[local-index] no home or data directory: worker stopped");
        return;
    };
    // The same cost cache the Cost tab uses (`session::get_cost_data`).
    let cost_cache_path = home.join(".claude").join("cost-cache.json");
    let mut unwritable = UnwritableLog::default();
    let mut delay = FIRST_PASS_DELAY;
    loop {
        std::thread::sleep(delay);
        let outcome = match state.try_lock_work() {
            Some(_guard) => {
                guarded_pass(|| run_pass(&home, &cost_cache_path, &index_path, now_ms()))
            }
            None => PassOutcome::Skipped,
        };
        if let Some(message) = unwritable.note(&outcome) {
            debug_log::log_warn(&message);
        }
        delay = next_delay(&outcome);
    }
}

async fn with_state<T: Send + 'static>(
    state: &Arc<LocalIndexState>,
    job: impl FnOnce(&LocalIndexState) -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    let state = state.clone();
    tauri::async_runtime::spawn_blocking(move || job(&state))
        .await
        .map_err(|e| format!("Local index task failed: {e}"))?
}

/// Counts, size and retention for the Settings group. Never creates the
/// file.
#[tauri::command]
pub async fn get_local_index_status(
    state: State<'_, Arc<LocalIndexState>>,
) -> Result<LocalIndexStatus, String> {
    with_state(&state, |state| Ok(status_at(state.path()?))).await
}

/// What [`set_local_index_retention`] with `days` would remove now. Never
/// creates the file.
#[tauri::command]
pub async fn preview_local_index_retention(
    state: State<'_, Arc<LocalIndexState>>,
    days: Option<u32>,
) -> Result<RetentionPreview, String> {
    with_state(&state, move |state| {
        preview_at(state.path()?, days, now_ms())
    })
    .await
}

/// `days`: `None` keeps everything forever; 0 is refused. Needs `confirm`
/// when the change removes sessions now.
#[tauri::command]
pub async fn set_local_index_retention(
    state: State<'_, Arc<LocalIndexState>>,
    days: Option<u32>,
    confirm: bool,
) -> Result<LocalIndexStatus, String> {
    with_state(&state, move |state| {
        let path = state.path()?.to_path_buf();
        let _work = state.lock_work();
        set_retention_at(&path, days, confirm, now_ms())
    })
    .await
}

/// Remove everything from the index. Refused unless `confirm` is true: the
/// Settings group asks twice before it sends it.
#[tauri::command]
pub async fn clear_local_index(
    state: State<'_, Arc<LocalIndexState>>,
    confirm: bool,
) -> Result<LocalIndexStatus, String> {
    check_clear_confirm(confirm)?;
    with_state(&state, move |state| {
        let path = state.path()?.to_path_buf();
        let _work = state.lock_work();
        clear_at(&path, confirm)
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::local_index::{SessionMetaInput, SourceRef};
    use crate::session::SessionIdentity;
    use crate::session::SessionProvider;

    const DAY: i64 = 24 * 60 * 60 * 1000;
    const NOW: i64 = 1_000 * DAY;

    fn index_path(dir: &tempfile::TempDir) -> PathBuf {
        local_index::index_path_in(dir.path())
    }

    /// An index with one present session `days_old[0]` days old, and so on;
    /// sessions at odd positions are gone.
    fn seeded(path: &Path, days_old: &[i64]) {
        let mut index = LocalIndex::open(path).unwrap();
        index.set_retention_days(None).unwrap();
        for (i, age) in days_old.iter().enumerate() {
            let identity = SessionIdentity::new(SessionProvider::ClaudeCode, format!("s{i}"));
            let meta = SessionMetaInput {
                last_activity_ms: Some(NOW - age * DAY),
                source: Some(SourceRef {
                    path: format!("/nowhere/s{i}.jsonl"),
                    size: None,
                    mtime_ns: None,
                }),
                ..SessionMetaInput::new(identity.clone())
            };
            index.upsert_session(&meta, 1).unwrap();
            if i % 2 == 1 {
                index.mark_source_gone(&identity, 2).unwrap();
            }
        }
    }

    fn garbage(path: &Path) -> Vec<u8> {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let bytes = b"not a database, but somebody's file".to_vec();
        std::fs::write(path, &bytes).unwrap();
        bytes
    }

    #[test]
    fn status_without_a_file_does_not_create_it() {
        let dir = tempfile::tempdir().unwrap();
        let path = index_path(&dir);
        let status = status_at(&path);
        assert!(!status.exists);
        assert!(!status.unreadable);
        assert!(status.stats.is_none());
        assert_eq!(status.retention_days, Some(DEFAULT_RETENTION_DAYS));
        assert!(!path.exists());
        assert!(!path.parent().unwrap().exists());
    }

    #[test]
    fn clear_without_a_file_does_not_create_it() {
        let dir = tempfile::tempdir().unwrap();
        let path = index_path(&dir);
        assert!(!clear_at(&path, true).unwrap().exists);
        assert!(!path.exists());
    }

    #[test]
    fn clear_needs_confirm() {
        assert!(check_clear_confirm(false).is_err());
        assert!(check_clear_confirm(true).is_ok());
        let dir = tempfile::tempdir().unwrap();
        let path = index_path(&dir);
        seeded(&path, &[1, 2]);
        assert!(clear_at(&path, false).is_err());
        assert_eq!(status_at(&path).stats.unwrap().sessions, 2);
        assert_eq!(clear_at(&path, true).unwrap().stats.unwrap().sessions, 0);
    }

    #[test]
    fn retention_change_rule() {
        let none = RetentionPreview::default();
        let some = RetentionPreview {
            sessions: 3,
            gone_sessions: 1,
        };
        assert!(check_retention_change(Some(0), none, true).is_err());
        assert!(check_retention_change(Some(90), none, false).is_ok());
        assert!(check_retention_change(None, none, false).is_ok());
        assert!(check_retention_change(Some(90), some, false).is_err());
        assert!(check_retention_change(Some(90), some, true).is_ok());
    }

    #[test]
    fn a_shorter_retention_that_removes_sessions_needs_confirm() {
        let dir = tempfile::tempdir().unwrap();
        let path = index_path(&dir);
        // Kept forever: 10, 100, 400 and 800 days old; 100 and 800 are gone.
        seeded(&path, &[10, 100, 400, 800]);
        assert_eq!(
            preview_at(&path, Some(90), NOW).unwrap(),
            RetentionPreview {
                sessions: 3,
                gone_sessions: 2
            }
        );
        // Refused without confirm, and nothing changed.
        assert!(set_retention_at(&path, Some(90), false, NOW).is_err());
        let status = status_at(&path);
        assert_eq!(status.retention_days, None);
        assert_eq!(status.stats.unwrap().sessions, 4);
        // A change that removes nothing needs no confirm.
        assert_eq!(preview_at(&path, Some(1000), NOW).unwrap().sessions, 0);
        let status = set_retention_at(&path, Some(1000), false, NOW).unwrap();
        assert_eq!(status.retention_days, Some(1000));
        assert_eq!(status.stats.unwrap().sessions, 4);
        // Confirmed: removed.
        let status = set_retention_at(&path, Some(365), true, NOW).unwrap();
        assert_eq!(status.retention_days, Some(365));
        assert_eq!(status.stats.unwrap().sessions, 2);
        // A longer one again removes nothing.
        assert!(set_retention_at(&path, None, false, NOW).is_ok());
    }

    #[test]
    fn preview_never_creates_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = index_path(&dir);
        assert_eq!(
            preview_at(&path, Some(90), NOW).unwrap(),
            RetentionPreview::default()
        );
        assert!(preview_at(&path, Some(0), NOW).is_err());
        assert!(!path.exists());
        assert!(!path.parent().unwrap().exists());
    }

    #[test]
    fn retention_is_saved_and_zero_refused() {
        let dir = tempfile::tempdir().unwrap();
        let path = index_path(&dir);
        assert!(set_retention_at(&path, Some(0), true, 0).is_err());
        assert!(!path.exists());
        let status = set_retention_at(&path, Some(90), false, 0).unwrap();
        assert!(status.exists);
        assert_eq!(status.retention_days, Some(90));
        assert_eq!(status.stats.as_ref().unwrap().retention_days, Some(90));
        let status = set_retention_at(&path, None, false, 0).unwrap();
        assert_eq!(status.retention_days, None);
        assert_eq!(status_at(&path).retention_days, None);
    }

    #[test]
    fn clear_keeps_the_retention() {
        let dir = tempfile::tempdir().unwrap();
        let path = index_path(&dir);
        set_retention_at(&path, Some(730), false, 0).unwrap();
        let status = clear_at(&path, true).unwrap();
        assert!(status.exists);
        assert_eq!(status.stats.unwrap().sessions, 0);
        assert_eq!(status.retention_days, Some(730));
    }

    #[test]
    fn an_unreadable_file_is_reported_and_never_touched() {
        let dir = tempfile::tempdir().unwrap();
        let path = index_path(&dir);
        let bytes = garbage(&path);
        let status = status_at(&path);
        assert!(status.exists && status.unreadable && status.stats.is_none());
        assert_eq!(clear_at(&path, true).unwrap_err(), UNREADABLE_MESSAGE);
        assert_eq!(
            set_retention_at(&path, Some(90), true, NOW).unwrap_err(),
            UNREADABLE_MESSAGE
        );
        assert_eq!(
            preview_at(&path, Some(90), NOW).unwrap_err(),
            UNREADABLE_MESSAGE
        );
        assert_eq!(std::fs::read(&path).unwrap(), bytes);
    }

    #[test]
    fn a_pass_on_an_unwritable_file_waits_long_and_logs_once() {
        let home = tempfile::tempdir().unwrap();
        let data = tempfile::tempdir().unwrap();
        let path = index_path(&data);
        let bytes = garbage(&path);
        let cache = home.path().join(".claude").join("cost-cache.json");
        let outcome = run_pass(home.path(), &cache, &path, NOW);
        assert!(matches!(outcome, PassOutcome::Unwritable(_)), "{outcome:?}");
        assert_eq!(next_delay(&outcome), PASS_INTERVAL);
        let mut log = UnwritableLog::default();
        assert!(log.note(&outcome).is_some());
        assert!(log
            .note(&run_pass(home.path(), &cache, &path, NOW))
            .is_none());
        assert!(log.note(&PassOutcome::Done).is_none());
        assert_eq!(std::fs::read(&path).unwrap(), bytes);
    }

    #[test]
    fn a_panicking_pass_is_caught_and_skipped() {
        let outcome = guarded_pass(|| panic!("injected"));
        assert_eq!(outcome, PassOutcome::Skipped);
        assert_eq!(next_delay(&outcome), CATCH_UP_INTERVAL);
        assert_eq!(guarded_pass(|| PassOutcome::Done), PassOutcome::Done);
    }

    #[test]
    fn a_pass_over_an_empty_home_records_itself() {
        let home = tempfile::tempdir().unwrap();
        let data = tempfile::tempdir().unwrap();
        let path = index_path(&data);
        let cache = home.path().join(".claude").join("cost-cache.json");
        let outcome = run_pass(home.path(), &cache, &path, 1_700_000_000_000);
        assert_eq!(outcome, PassOutcome::Done);
        let stats = status_at(&path).stats.unwrap();
        assert_eq!(stats.last_import_ms, Some(1_700_000_000_000));
        // With no transcripts there is no cost cache to write.
        assert!(!cache.exists());
    }

    #[test]
    fn work_is_one_at_a_time() {
        let state = LocalIndexState::new(None);
        let held = state.lock_work();
        assert!(state.try_lock_work().is_none());
        drop(held);
        assert!(state.try_lock_work().is_some());
        assert!(state.path().is_err());
    }

    #[test]
    fn schedule() {
        assert_eq!(next_delay(&PassOutcome::Done), PASS_INTERVAL);
        assert_eq!(next_delay(&PassOutcome::Pending), CATCH_UP_INTERVAL);
        assert_eq!(next_delay(&PassOutcome::Skipped), CATCH_UP_INTERVAL);
        assert_eq!(
            next_delay(&PassOutcome::Unwritable(String::new())),
            PASS_INTERVAL
        );
        assert!(FIRST_PASS_DELAY < CATCH_UP_INTERVAL && CATCH_UP_INTERVAL < PASS_INTERVAL);
    }
}
