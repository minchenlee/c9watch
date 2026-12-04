//! `c9watch index update|status|clear`: the local index (M14).
//!
//! The index keeps session metadata, per-day cost and the activity summary
//! after a harness deletes its transcripts. `history`, `cost` and
//! `activity` read it and never write it; only `index update` and
//! `index clear --yes` do.

use super::print_json;
use crate::session::local_index::import::{run_import, ImportOptions};
use crate::session::local_index::{default_index_path, IndexError, LocalIndex, SCHEMA_VERSION};
use clap::Subcommand;
use std::path::Path;

#[derive(Subcommand, Debug, Clone, PartialEq, Eq)]
pub enum IndexCommand {
    /// Read the harness folders into the index now
    ///
    /// Adds or updates every session the harness folders still hold, marks
    /// the ones whose records are gone, then applies the retention. Prints
    /// what changed as counts. Creates the index when there is none.
    Update,
    /// Show where the index is, its size and what it holds (never creates it)
    Status,
    /// Delete every session from the index (needs --yes)
    ///
    /// Keeps the retention setting. The harness folders and their caches
    /// are not touched.
    Clear {
        /// Confirm the deletion
        #[arg(long)]
        yes: bool,
    },
}

/// The error `index clear` without `--yes` prints.
pub(super) const CLEAR_NEEDS_YES: &str =
    "index clear deletes every session from the local index: run `c9watch index clear --yes` to confirm";

pub(super) fn cmd_index(command: IndexCommand, pretty: bool) -> Result<(), String> {
    let index_path = default_index_path()
        .ok_or("No data directory on this system: the local index has no location")?;
    let output = match command {
        IndexCommand::Update => {
            let home = dirs::home_dir().ok_or("Failed to get home directory")?;
            let cost_cache = home.join(".claude").join("cost-cache.json");
            let now_ms = chrono::Utc::now().timestamp_millis();
            index_update(&home, &cost_cache, &index_path, now_ms)?
        }
        IndexCommand::Status => index_status(&index_path)?,
        IndexCommand::Clear { yes } => index_clear(&index_path, yes)?,
    };
    print_json(&super::contract::versioned(&output), pretty)
}

fn index_error(error: IndexError) -> String {
    error.to_string()
}

/// `index update`: both import passes, without a time budget.
fn index_update(
    home: &Path,
    cost_cache: &Path,
    index_path: &Path,
    now_ms: i64,
) -> Result<serde_json::Value, String> {
    let mut index = LocalIndex::open(index_path).map_err(index_error)?;
    let report = run_import(
        home,
        cost_cache,
        &mut index,
        now_ms,
        &ImportOptions::default(),
    )
    .map_err(index_error)?;
    serde_json::to_value(report).map_err(|e| e.to_string())
}

/// `index status`: the stats with `exists: true`, or `{exists: false,
/// path}` when there is no index file. Read only.
fn index_status(index_path: &Path) -> Result<serde_json::Value, String> {
    let index = match LocalIndex::open_read_only(index_path) {
        Ok(index) => index,
        Err(IndexError::NotFound(_)) => {
            return Ok(serde_json::json!({ "exists": false, "path": index_path }))
        }
        Err(error) => return Err(index_error(error)),
    };
    let mut stats = index.stats().map_err(index_error)?;
    // This handle is read only by choice; report whether the file is
    // (written by a newer build), as a writer would see it.
    stats.read_only = index.schema_version() > SCHEMA_VERSION;
    let mut value = serde_json::to_value(stats).map_err(|e| e.to_string())?;
    if let Some(object) = value.as_object_mut() {
        object.insert("exists".to_string(), serde_json::json!(true));
    }
    Ok(value)
}

/// `index clear`: refused without `yes` (nothing is opened); with it, the
/// number of sessions removed. A missing index stays missing.
fn index_clear(index_path: &Path, yes: bool) -> Result<serde_json::Value, String> {
    if !yes {
        return Err(CLEAR_NEEDS_YES.to_string());
    }
    let removed = match std::fs::symlink_metadata(index_path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => 0,
        _ => LocalIndex::open(index_path)
            .and_then(|mut index| index.clear())
            .map_err(index_error)?,
    };
    Ok(serde_json::json!({ "removed": removed, "path": index_path }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::{Cli, Commands};
    use crate::session::local_index::{index_path_in, SessionMetaInput};
    use crate::session::source::{SessionIdentity, SessionProvider};
    use clap::Parser;

    fn parse(args: &[&str]) -> IndexCommand {
        match Cli::try_parse_from(args).unwrap().command {
            Commands::Index { command } => command,
            _ => panic!("{args:?} is not an index command"),
        }
    }

    #[test]
    fn index_subcommands_parse() {
        assert_eq!(parse(&["c9watch", "index", "update"]), IndexCommand::Update);
        assert_eq!(parse(&["c9watch", "index", "status"]), IndexCommand::Status);
        assert_eq!(
            parse(&["c9watch", "index", "clear"]),
            IndexCommand::Clear { yes: false }
        );
        assert_eq!(
            parse(&["c9watch", "index", "clear", "--yes"]),
            IndexCommand::Clear { yes: true }
        );
        assert!(Cli::try_parse_from(["c9watch", "index"]).is_err());
        assert!(Cli::try_parse_from(["c9watch", "index", "drop"]).is_err());
        assert!(crate::cli::is_cli_invocation("index"));
    }

    #[test]
    fn status_of_a_missing_index_says_so_and_creates_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let path = index_path_in(dir.path());
        let value = index_status(&path).unwrap();
        assert_eq!(
            value,
            serde_json::json!({ "exists": false, "path": path.display().to_string() })
        );
        assert!(!path.exists());
        assert!(!path.parent().unwrap().exists());
    }

    fn index_with_one_session(path: &Path) {
        let mut index = LocalIndex::open(path).unwrap();
        let input = SessionMetaInput::new(SessionIdentity::new(SessionProvider::Codex, "t1"));
        index.upsert_session(&input, 1).unwrap();
    }

    #[test]
    fn status_reports_the_stats() {
        let dir = tempfile::tempdir().unwrap();
        let path = index_path_in(dir.path());
        index_with_one_session(&path);
        let value = index_status(&path).unwrap();
        assert_eq!(value["exists"], true);
        assert_eq!(value["sessions"], 1);
        assert_eq!(value["goneSessions"], 0);
        assert_eq!(value["readOnly"], false);

        // A file from a newer build is read only for this one.
        rusqlite::Connection::open(&path)
            .unwrap()
            .pragma_update(None, "user_version", SCHEMA_VERSION + 1)
            .unwrap();
        let value = index_status(&path).unwrap();
        assert_eq!(value["readOnly"], true);
        assert_eq!(value["sessions"], 1);
    }

    #[test]
    fn clear_needs_yes_and_changes_nothing_without_it() {
        let dir = tempfile::tempdir().unwrap();
        let path = index_path_in(dir.path());
        // Missing index: refused, still missing.
        assert_eq!(index_clear(&path, false).unwrap_err(), CLEAR_NEEDS_YES);
        assert!(!path.exists());
        // With --yes on a missing index: nothing removed, nothing created.
        let value = index_clear(&path, true).unwrap();
        assert_eq!(value["removed"], 0);
        assert!(!path.exists());

        index_with_one_session(&path);
        assert_eq!(index_clear(&path, false).unwrap_err(), CLEAR_NEEDS_YES);
        assert_eq!(index_status(&path).unwrap()["sessions"], 1);
        let value = index_clear(&path, true).unwrap();
        assert_eq!(value["removed"], 1);
        assert_eq!(index_status(&path).unwrap()["sessions"], 0);
    }

    #[test]
    fn update_creates_the_index_and_prints_the_report() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("home");
        std::fs::create_dir_all(&home).unwrap();
        let path = index_path_in(&dir.path().join("data"));
        let value = index_update(&home, &home.join("cost-cache.json"), &path, 1_000).unwrap();
        // The whole shape: counts and flags only, nothing else.
        assert_eq!(
            value,
            serde_json::json!({
                "sessionsSeen": 0,
                "sessionsChanged": 0,
                "costSessionsChanged": 0,
                "activityExtracted": 0,
                "markedGone": 0,
                "pruned": 0,
                "activityPending": false,
                "skippedRetention": 0,
                "markedPresent": 0,
                "activityFailed": 0,
                "activityDeferred": 0,
                "pruneSkipped": false,
            })
        );
        assert!(path.exists());

        // A clock before the previous update: pruning is skipped.
        let value = index_update(&home, &home.join("cost-cache.json"), &path, 500).unwrap();
        assert_eq!(value["pruneSkipped"], true);
    }
}
