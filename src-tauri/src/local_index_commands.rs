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

use crate::debug_log;
use crate::session::local_index::{
    self,
    import::{self, ImportOptions},
    IndexError, IndexStats, LocalIndex, DEFAULT_RETENTION_DAYS,
};
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tauri::{AppHandle, Manager, State};

/// The first pass waits this long after launch, so it never competes with
/// the first session scan, history load and cost load.
pub const FIRST_PASS_DELAY: Duration = Duration::from_secs(90);
/// Time between passes.
pub const PASS_INTERVAL: Duration = Duration::from_secs(3 * 60 * 60);
/// Time to the next pass while the activity pass has work left (a first
/// run over a large history), and after a pass skipped for a clear.
pub const CATCH_UP_INTERVAL: Duration = Duration::from_secs(10 * 60);
/// Wall-clock budget of one activity pass.
pub const ACTIVITY_BUDGET: Duration = Duration::from_secs(20);

/// What the Settings group shows. `stats` is `None` while there is no
/// index file (it is not created just to answer).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalIndexStatus {
    pub path: PathBuf,
    pub exists: bool,
    pub stats: Option<IndexStats>,
    /// The retention in effect: from the file, else the default. `None` =
    /// keep forever.
    pub retention_days: Option<u32>,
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

// ── Pure operations on an explicit path ─────────────────────────────

fn err(context: &str, error: IndexError) -> String {
    format!("{context}: {error}")
}

/// Status of the index at `path`. Never creates the file.
pub fn status_at(path: &Path) -> Result<LocalIndexStatus, String> {
    match LocalIndex::open_read_only(path) {
        Ok(index) => {
            let stats = index
                .stats()
                .map_err(|e| err("Failed to read the local index", e))?;
            Ok(LocalIndexStatus {
                path: path.to_path_buf(),
                exists: true,
                retention_days: stats.retention_days,
                stats: Some(stats),
            })
        }
        Err(IndexError::NotFound(_)) => Ok(LocalIndexStatus {
            path: path.to_path_buf(),
            exists: false,
            stats: None,
            retention_days: Some(DEFAULT_RETENTION_DAYS),
        }),
        Err(e) => Err(err("Failed to open the local index", e)),
    }
}

/// Set the retention (`None` = forever, `Some(0)` refused) and prune at
/// once, so the count shown afterwards matches the new setting.
pub fn set_retention_at(
    path: &Path,
    days: Option<u32>,
    now_ms: i64,
) -> Result<LocalIndexStatus, String> {
    if days == Some(0) {
        return Err(err("Refused", IndexError::InvalidRetention(0)));
    }
    let mut index = LocalIndex::open(path).map_err(|e| err("Failed to open the local index", e))?;
    index
        .set_retention_days(days)
        .map_err(|e| err("Failed to save the retention", e))?;
    index
        .prune(now_ms)
        .map_err(|e| err("Failed to apply the retention", e))?;
    drop(index);
    status_at(path)
}

/// Remove every session from the index at `path`. Without a file there is
/// nothing to clear, and none is created.
pub fn clear_at(path: &Path) -> Result<LocalIndexStatus, String> {
    match LocalIndex::open_read_only(path) {
        Err(IndexError::NotFound(_)) => return status_at(path),
        Err(e) => return Err(err("Failed to open the local index", e)),
        Ok(_) => {}
    }
    let mut index = LocalIndex::open(path).map_err(|e| err("Failed to open the local index", e))?;
    let removed = index
        .clear()
        .map_err(|e| err("Failed to clear the local index", e))?;
    drop(index);
    debug_log::log_info(&format!(
        "[local-index] cleared {removed} sessions on request"
    ));
    status_at(path)
}

/// What one pass leaves for the scheduler.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PassOutcome {
    /// Done; nothing left for the activity pass.
    Done,
    /// The activity pass stopped on its budget with work left.
    Pending,
    /// Skipped (another piece of work ran) or failed before any work.
    Skipped,
}

/// One import pass over the harness folders under `home` into the index at
/// `index_path`: metadata first, then activity within the budget. Errors
/// are logged.
pub fn run_pass(
    home: &Path,
    cost_cache_path: &Path,
    index_path: &Path,
    now_ms: i64,
) -> PassOutcome {
    let mut index = match LocalIndex::open(index_path) {
        Ok(index) => index,
        Err(e) => {
            debug_log::log_warn(&format!("[local-index] import skipped: {e}"));
            return PassOutcome::Skipped;
        }
    };
    if index.is_read_only() {
        debug_log::log_warn(&format!(
            "[local-index] import skipped: {} is read-only for this build",
            index_path.display()
        ));
        return PassOutcome::Skipped;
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

/// Time to the pass after one that ended with `outcome`.
pub fn next_delay(outcome: PassOutcome) -> Duration {
    match outcome {
        PassOutcome::Done => PASS_INTERVAL,
        PassOutcome::Pending | PassOutcome::Skipped => CATCH_UP_INTERVAL,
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
    let mut delay = FIRST_PASS_DELAY;
    loop {
        std::thread::sleep(delay);
        let outcome = match state.try_lock_work() {
            Some(_guard) => run_pass(&home, &cost_cache_path, &index_path, now_ms()),
            None => PassOutcome::Skipped,
        };
        delay = next_delay(outcome);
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

/// Counts, size and retention for the Settings group.
#[tauri::command]
pub async fn get_local_index_status(
    state: State<'_, Arc<LocalIndexState>>,
) -> Result<LocalIndexStatus, String> {
    with_state(&state, |state| status_at(state.path()?)).await
}

/// `days`: `None` keeps everything forever; 0 is refused.
#[tauri::command]
pub async fn set_local_index_retention(
    state: State<'_, Arc<LocalIndexState>>,
    days: Option<u32>,
) -> Result<LocalIndexStatus, String> {
    with_state(&state, move |state| {
        let path = state.path()?.to_path_buf();
        let _work = state.lock_work();
        set_retention_at(&path, days, now_ms())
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
    if !confirm {
        return Err("Clearing the local index needs confirmation".into());
    }
    with_state(&state, |state| {
        let path = state.path()?.to_path_buf();
        let _work = state.lock_work();
        clear_at(&path)
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn index_path(dir: &tempfile::TempDir) -> PathBuf {
        local_index::index_path_in(dir.path())
    }

    #[test]
    fn status_without_a_file_does_not_create_it() {
        let dir = tempfile::tempdir().unwrap();
        let path = index_path(&dir);
        let status = status_at(&path).unwrap();
        assert!(!status.exists);
        assert!(status.stats.is_none());
        assert_eq!(status.retention_days, Some(DEFAULT_RETENTION_DAYS));
        assert!(!path.exists());
        assert!(!path.parent().unwrap().exists());
    }

    #[test]
    fn clear_without_a_file_does_not_create_it() {
        let dir = tempfile::tempdir().unwrap();
        let path = index_path(&dir);
        assert!(!clear_at(&path).unwrap().exists);
        assert!(!path.exists());
    }

    #[test]
    fn retention_is_saved_and_zero_refused() {
        let dir = tempfile::tempdir().unwrap();
        let path = index_path(&dir);
        assert!(set_retention_at(&path, Some(0), 0).is_err());
        assert!(!path.exists());
        let status = set_retention_at(&path, Some(90), 0).unwrap();
        assert!(status.exists);
        assert_eq!(status.retention_days, Some(90));
        assert_eq!(status.stats.as_ref().unwrap().retention_days, Some(90));
        let status = set_retention_at(&path, None, 0).unwrap();
        assert_eq!(status.retention_days, None);
        assert_eq!(status_at(&path).unwrap().retention_days, None);
    }

    #[test]
    fn clear_keeps_the_retention() {
        let dir = tempfile::tempdir().unwrap();
        let path = index_path(&dir);
        set_retention_at(&path, Some(730), 0).unwrap();
        let status = clear_at(&path).unwrap();
        assert!(status.exists);
        assert_eq!(status.stats.unwrap().sessions, 0);
        assert_eq!(status.retention_days, Some(730));
    }

    #[test]
    fn a_pass_over_an_empty_home_records_itself() {
        let home = tempfile::tempdir().unwrap();
        let data = tempfile::tempdir().unwrap();
        let path = index_path(&data);
        let cache = home.path().join(".claude").join("cost-cache.json");
        let outcome = run_pass(home.path(), &cache, &path, 1_700_000_000_000);
        assert_ne!(outcome, PassOutcome::Skipped);
        let stats = status_at(&path).unwrap().stats.unwrap();
        assert_eq!(stats.last_import_ms, Some(1_700_000_000_000));
        // The import never writes the harness folders' caches.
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
        assert_eq!(next_delay(PassOutcome::Done), PASS_INTERVAL);
        assert_eq!(next_delay(PassOutcome::Pending), CATCH_UP_INTERVAL);
        assert_eq!(next_delay(PassOutcome::Skipped), CATCH_UP_INTERVAL);
        assert!(FIRST_PASS_DELAY < CATCH_UP_INTERVAL && CATCH_UP_INTERVAL < PASS_INTERVAL);
    }
}
