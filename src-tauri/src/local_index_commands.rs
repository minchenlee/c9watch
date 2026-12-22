//! The Settings commands of the local index (M14). The work itself, and the
//! background import, are `c9watch_core::engine::index`.
//!
//! Local only: these are Tauri commands of the main window. The WebSocket
//! server serves none of them, and the popover has no permission for them.

use crate::session::local_index::read::GoneActivity;
use c9watch_core::engine::index::{
    check_clear_confirm, clear_at, gone_activity_at, now_ms, preview_at, set_retention_at,
    status_at, LocalIndexState, LocalIndexStatus, RetentionChange, RetentionPreview,
};
use std::sync::Arc;
use tauri::State;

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

/// `days`: `None` keeps everything forever; 0 is refused.
/// `expected_digest` is the `digest` of the preview the user confirmed (or
/// of a preview that removed nothing); `confirm` is needed when that
/// preview removed sessions. Applies only when exactly those sessions
/// would go now; otherwise changes nothing and returns the new preview
/// (`applied: false`).
#[tauri::command]
pub async fn set_local_index_retention(
    state: State<'_, Arc<LocalIndexState>>,
    days: Option<u32>,
    confirm: bool,
    expected_digest: String,
) -> Result<RetentionChange, String> {
    with_state(&state, move |state| {
        let path = state.path()?.to_path_buf();
        let _work = state.lock_work();
        set_retention_at(&path, days, confirm, &expected_digest, now_ms())
    })
    .await
}

/// What the index kept of the activity of a History session whose
/// transcript is gone: the summary, nothing (`notKept`), or `unreadable`
/// (the index or the stored summary could not be read; logged). The
/// History overlay of a removed transcript tells the three apart. Never
/// creates or writes the file.
#[tauri::command]
pub async fn get_gone_session_activity(
    state: State<'_, Arc<LocalIndexState>>,
    session_id: String,
    provider: crate::session::SessionProvider,
) -> Result<GoneActivity, String> {
    with_state(&state, move |state| {
        Ok(gone_activity_at(state.path().ok(), provider, &session_id))
    })
    .await
}

/// Remove everything from the index. Refused unless `confirm` is true: the
/// Settings group asks before it sends it.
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
