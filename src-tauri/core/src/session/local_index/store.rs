//! The SQLite store behind [`LocalIndex`].
//!
//! Rules every function here keeps:
//! - Nothing deletes, truncates or rebuilds the database file. A file this
//!   build cannot read is an error; a file with a newer schema is opened
//!   read-only and every write returns [`IndexError::ReadOnly`].
//! - Each write is one `BEGIN IMMEDIATE` transaction and idempotent: running
//!   the same write twice leaves the same rows (`updated_ms` moves only when
//!   a stored value changes).
//! - Reads return errors, never panic; callers log them and use live data.

use super::clock::{self, Anchor, Candidate, ClockMeta, ClockStep};
use super::schema::{self, SCHEMA_VERSION};
use super::{
    title_source_is_storable, CostDayInput, IndexedActivity, IndexedCostDay, IndexedSession,
    SessionMetaInput, SourceRef, TitleSource, DEFAULT_RETENTION_DAYS,
};
use crate::session::activity::ActivitySummary;
use crate::session::source::{SessionIdentity, SessionProvider};
use rusqlite::{params, Connection, OpenFlags, OptionalExtension, TransactionBehavior};
use serde::Serialize;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Busy timeout of a handle from [`LocalIndex::open`]: writers wait this
/// long for another process's transaction.
pub const WRITE_BUSY_TIMEOUT: Duration = Duration::from_secs(5);

/// Busy timeout of a handle from [`LocalIndex::open_read_only`], short
/// enough for a request path.
pub const READ_BUSY_TIMEOUT: Duration = Duration::from_millis(100);

const DAY_MS: i64 = 24 * 60 * 60 * 1000;

const META_RETENTION_DAYS: &str = "retention_days";
const META_LAST_PRUNE_MS: &str = "last_prune_ms";
const META_LAST_IMPORT_MS: &str = "last_import_ms";
const META_CLOCK_ANCHOR_MS: &str = "clock_anchor_ms";
const META_CLOCK_CANDIDATE_FIRST_MS: &str = "clock_candidate_first_ms";
const META_CLOCK_CANDIDATE_LAST_MS: &str = "clock_candidate_last_ms";
const META_CLOCK_CANDIDATE_PASSES: &str = "clock_candidate_passes";

/// What a retention would remove now: the counts and a digest of the
/// sessions themselves ([`LocalIndex::preview_prunable`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PrunePreview {
    pub sessions: u64,
    /// Of `sessions`, those whose source is gone.
    pub gone_sessions: u64,
    /// SHA-256 (hex) over the sorted keys of the sessions removed: see
    /// [`prune_digest`]. Equal digests mean the same sessions.
    pub digest: String,
}

/// What [`LocalIndex::prune_expecting`] did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PruneOutcome {
    /// True when the retention was stored and the sessions removed; false
    /// when the sessions it would remove were not the confirmed ones and
    /// nothing changed.
    pub applied: bool,
    /// The sessions the retention removes at `now_ms` (removed when
    /// `applied`), read inside the transaction: the new preview to confirm
    /// when not applied.
    pub removes: PrunePreview,
}

/// Why an index operation failed. Callers log it and carry on with live
/// data; no variant is a reason to delete the file.
#[derive(Debug, thiserror::Error)]
pub enum IndexError {
    #[error("local index not found at {0}")]
    NotFound(PathBuf),
    #[error(
        "local index at {path} has schema version {found}, this build knows {supported}: \
         it is read-only here"
    )]
    ReadOnly {
        path: PathBuf,
        found: i64,
        supported: i64,
    },
    #[error("{0} is a database without a local index schema version: left as it is")]
    NotAnIndex(PathBuf),
    #[error("invalid local index retention: {0} days")]
    InvalidRetention(u32),
    #[error("local index I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("local index database error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("local index encoding error: {0}")]
    Json(#[from] serde_json::Error),
}

/// What `c9watch index status` and the Settings section show.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IndexStats {
    pub path: PathBuf,
    pub schema_version: i64,
    pub read_only: bool,
    pub sessions: u64,
    pub gone_sessions: u64,
    pub sessions_with_activity: u64,
    pub cost_days: u64,
    /// Oldest and newest `last_activity_ms` (else `started_ms`, else
    /// `first_indexed_ms`) over all rows.
    pub oldest_activity_ms: Option<i64>,
    pub newest_activity_ms: Option<i64>,
    /// The database file plus its `-wal` file.
    pub file_bytes: u64,
    /// `None` = keep forever.
    pub retention_days: Option<u32>,
    pub last_prune_ms: Option<i64>,
    pub last_import_ms: Option<i64>,
}

/// An open local index.
///
/// Not `Sync`: share one behind a `Mutex`, or open one per thread (several
/// handles, in one process or several, may write the same file).
pub struct LocalIndex {
    pub(super) conn: Connection,
    path: PathBuf,
    read_only: bool,
    schema_version: i64,
}

impl std::fmt::Debug for LocalIndex {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LocalIndex")
            .field("path", &self.path)
            .field("read_only", &self.read_only)
            .field("schema_version", &self.schema_version)
            .finish()
    }
}

impl LocalIndex {
    /// Open the index at `path` for reading and writing, creating it (and
    /// its directory, mode 0700, and the file, mode 0600) when missing, and
    /// migrating it to [`SCHEMA_VERSION`]. A database with a newer schema
    /// is opened read-only instead. A file that is not a database is an
    /// error and is left as it is.
    pub fn open(path: &Path) -> Result<Self, IndexError> {
        create_missing(path)?;
        let mut conn = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        conn.busy_timeout(WRITE_BUSY_TIMEOUT)?;
        let version = schema::user_version(&conn)?;
        if !(0..=SCHEMA_VERSION).contains(&version) {
            drop(conn);
            return Self::open_read_only_with(path, WRITE_BUSY_TIMEOUT);
        }
        if version == 0 {
            // Decided under the write lock: another process creating the
            // index at the same moment has either not started (no tables,
            // version 0) or finished (version set), never half-way.
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            if schema::user_version(&tx)? == 0 && has_any_table(&tx)? {
                // Some other database at this path: leave it alone.
                return Err(IndexError::NotAnIndex(path.to_path_buf()));
            }
            tx.commit()?;
        }
        // Erases deleted rows' bytes, so `clear` and `prune` leave no text.
        conn.pragma_update(None, "secure_delete", "ON")?;
        enable_wal(&conn)?;
        schema::migrate(&mut conn)?;
        let schema_version = schema::user_version(&conn)?;
        let read_only = schema_version != SCHEMA_VERSION;
        if !read_only {
            erase_refused_titles(&mut conn)?;
        }
        Ok(Self {
            conn,
            path: path.to_path_buf(),
            read_only,
            schema_version,
        })
    }

    /// Open an existing index for reading only, with a short busy timeout:
    /// for request paths. Never creates or changes anything;
    /// [`IndexError::NotFound`] when there is no file yet.
    pub fn open_read_only(path: &Path) -> Result<Self, IndexError> {
        Self::open_read_only_with(path, READ_BUSY_TIMEOUT)
    }

    fn open_read_only_with(path: &Path, busy: Duration) -> Result<Self, IndexError> {
        match std::fs::metadata(path) {
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Err(IndexError::NotFound(path.to_path_buf()))
            }
            Err(error) => return Err(error.into()),
        }
        let conn = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        conn.busy_timeout(busy)?;
        let schema_version = schema::user_version(&conn)?;
        Ok(Self {
            conn,
            path: path.to_path_buf(),
            read_only: true,
            schema_version,
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Whether writes are refused (opened read-only, or a newer schema).
    pub fn is_read_only(&self) -> bool {
        self.read_only
    }

    /// `PRAGMA user_version` of the file.
    pub fn schema_version(&self) -> i64 {
        self.schema_version
    }

    /// Whether the v1 tables exist (a read-only handle on a file that was
    /// never migrated has none: its reads return nothing).
    fn has_tables(&self) -> bool {
        self.schema_version >= 1
    }

    /// Whether the v2 tables (`relations`) exist.
    pub(super) fn has_v2_tables(&self) -> bool {
        self.schema_version >= 2
    }

    pub(super) fn writer(&mut self) -> Result<&mut Connection, IndexError> {
        if self.read_only {
            return Err(IndexError::ReadOnly {
                path: self.path.clone(),
                found: self.schema_version,
                supported: SCHEMA_VERSION,
            });
        }
        Ok(&mut self.conn)
    }

    // ── Writes ──────────────────────────────────────────────────────

    /// Insert or merge the metadata of one session. A `None` or empty field
    /// never replaces a stored value; `started_ms` keeps the earliest and
    /// `last_activity_ms` the latest; `first_indexed_ms` is set once. The
    /// gone mark and the activity summary are not touched. Returns whether
    /// a row changed.
    pub fn upsert_session(
        &mut self,
        input: &SessionMetaInput,
        now_ms: i64,
    ) -> Result<bool, IndexError> {
        let tx = self
            .writer()?
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let existing = select_row(&tx, &input.identity)?;
        let mut row = existing
            .clone()
            .unwrap_or_else(|| SessionRow::new(&input.identity, now_ms));
        row.merge(input);
        if existing.as_ref() == Some(&row) {
            return Ok(false);
        }
        row.updated_ms = now_ms;
        write_row(&tx, &row)?;
        tx.commit()?;
        Ok(true)
    }

    /// Store the activity summary of a session (creating a bare row when
    /// there is none) with the importer's opaque `fingerprint`.
    /// `waiting_since` is cleared and `files_changed` capped, see
    /// [`IndexedActivity::from_summary`]. Returns whether a row changed.
    pub fn set_activity(
        &mut self,
        identity: &SessionIdentity,
        summary: &ActivitySummary,
        fingerprint: &str,
        now_ms: i64,
    ) -> Result<bool, IndexError> {
        let json = serde_json::to_string(&IndexedActivity::from_summary(summary))?;
        let tx = self
            .writer()?
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let existing = select_row(&tx, identity)?;
        let mut row = existing
            .clone()
            .unwrap_or_else(|| SessionRow::new(identity, now_ms));
        row.activity_schema = Some(i64::from(super::STORED_SUMMARY_VERSION));
        row.activity_json = Some(json);
        row.activity_fingerprint = Some(fingerprint.to_string());
        if existing.as_ref() == Some(&row) {
            return Ok(false);
        }
        row.updated_ms = now_ms;
        write_row(&tx, &row)?;
        tx.commit()?;
        Ok(true)
    }

    /// Merge the live cost rows `days` of one session into the stored ones
    /// (creating a bare session row when there is none). Days with the same
    /// (date, model) are summed, as `cost` aggregation would.
    ///
    /// The unit of replacement is the date, never a mix of models from both
    /// sides (so a day whose primary model changed is not counted twice):
    /// for every date in `days`, the stored rows of that date are replaced
    /// by the live ones, unless the stored day's total tokens (summed over
    /// its models) are greater than the live day's ([`stored_day_wins`]):
    /// a session-day's usage only grows unless one of its source files was
    /// deleted, so the larger day is the more complete one. Equal totals
    /// take the live rows. Stored dates that `days` does not name are kept,
    /// except rows counted by an older rule ([`CostDayInput::is_outdated`]):
    /// those go as soon as the session has live rows, which cannot be
    /// compared with them. No other stored day is deleted here, only by [`LocalIndex::prune`] and [`LocalIndex::clear`]: the live set
    /// shrinks when one of several source files of a session is deleted or
    /// a folder cannot be read for a moment, and the index must not shrink
    /// with it. Returns whether a row changed.
    pub fn merge_cost_days(
        &mut self,
        identity: &SessionIdentity,
        days: &[CostDayInput],
        now_ms: i64,
    ) -> Result<bool, IndexError> {
        if days.is_empty() {
            return Ok(false);
        }
        let merged = merge_days(days);
        let tx = self
            .writer()?
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let stored_all = select_cost_days(&tx, identity)?;
        let (outdated, current): (Vec<_>, Vec<_>) = stored_all
            .into_iter()
            .partition(|day| day.is_outdated(identity.provider));
        let stored_totals = day_totals(&current);
        let live_totals = day_totals(&merged);
        // The dates whose live rows replace the stored ones: every live
        // date, unless the stored day used more tokens (see above).
        let live_dates: std::collections::BTreeSet<String> = live_totals
            .iter()
            .filter(|(date, live)| !stored_day_wins(stored_totals.get(*date).copied(), **live))
            .map(|(date, _)| date.to_string())
            .collect();
        drop(live_totals);
        let merged: Vec<CostDayInput> = merged
            .into_iter()
            .filter(|day| live_dates.contains(&day.date))
            .collect();
        let stored: Vec<CostDayInput> = current
            .iter()
            .filter(|day| live_dates.contains(&day.date))
            .cloned()
            .collect();
        if outdated.is_empty() && same_days(&stored, &merged) {
            return Ok(false);
        }
        let provider = identity.provider.as_key();
        for date in live_dates
            .iter()
            .chain(outdated.iter().map(|day| &day.date))
        {
            tx.execute(
                "DELETE FROM cost_days WHERE provider = ?1 AND session_id = ?2 AND date = ?3",
                params![provider, identity.session_id, date],
            )?;
        }
        {
            let mut insert = tx.prepare(
                "INSERT INTO cost_days (provider, session_id, date, model, timestamp, cost, \
                 cost_available, input_tokens, cached_input_tokens, output_tokens, \
                 reasoning_output_tokens, total_tokens, counting) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
            )?;
            for day in &merged {
                insert.execute(params![
                    provider,
                    identity.session_id,
                    day.date,
                    day.model,
                    day.timestamp,
                    day.cost,
                    day.cost_available,
                    to_sql_int(day.input_tokens),
                    to_sql_int(day.cached_input_tokens),
                    to_sql_int(day.output_tokens),
                    to_sql_int(day.reasoning_output_tokens),
                    to_sql_int(day.total_tokens),
                    day.counting,
                ])?;
            }
        }
        let mut row =
            select_row(&tx, identity)?.unwrap_or_else(|| SessionRow::new(identity, now_ms));
        row.updated_ms = now_ms;
        write_row(&tx, &row)?;
        tx.commit()?;
        Ok(true)
    }

    /// Record that the session's source is gone. Keeps the first gone time.
    /// Returns whether a row changed (`false` when unknown or already gone).
    pub fn mark_source_gone(
        &mut self,
        identity: &SessionIdentity,
        now_ms: i64,
    ) -> Result<bool, IndexError> {
        let changed = self.writer()?.execute(
            "UPDATE sessions SET source_gone_ms = ?3, updated_ms = ?3 \
             WHERE provider = ?1 AND session_id = ?2 AND source_gone_ms IS NULL",
            params![identity.provider.as_key(), identity.session_id, now_ms],
        )?;
        Ok(changed > 0)
    }

    /// Record that the session's source exists again.
    pub fn mark_source_present(
        &mut self,
        identity: &SessionIdentity,
        now_ms: i64,
    ) -> Result<bool, IndexError> {
        let changed = self.writer()?.execute(
            "UPDATE sessions SET source_gone_ms = NULL, updated_ms = ?3 \
             WHERE provider = ?1 AND session_id = ?2 AND source_gone_ms IS NOT NULL",
            params![identity.provider.as_key(), identity.session_id, now_ms],
        )?;
        Ok(changed > 0)
    }

    /// Set the retention. `None` keeps everything forever; `Some(0)` is
    /// refused.
    pub fn set_retention_days(&mut self, days: Option<u32>) -> Result<(), IndexError> {
        if days == Some(0) {
            return Err(IndexError::InvalidRetention(0));
        }
        set_meta(
            self.writer()?,
            META_RETENTION_DAYS,
            days.map(|d| d.to_string()),
        )
    }

    /// Record when an import pass finished.
    pub fn set_last_import_ms(&mut self, ms: i64) -> Result<(), IndexError> {
        set_meta(self.writer()?, META_LAST_IMPORT_MS, Some(ms.to_string()))
    }

    /// Decide, in one transaction, whether an import pass at `now_ms` may
    /// prune, and record the clock state (anchor or candidate) for the next
    /// pass. See [`super::clock`] for the rule. Never deletes anything.
    pub fn advance_prune_clock(&mut self, now_ms: i64) -> Result<ClockStep, IndexError> {
        let tx = self
            .writer()?
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let anchor = match get_meta(&tx, META_CLOCK_ANCHOR_MS)? {
            None => Anchor::Missing,
            Some(value) => match value.and_then(|v| v.trim().parse::<i64>().ok()) {
                Some(ms) => Anchor::At(ms),
                None => Anchor::Unreadable,
            },
        };
        let meta_ms = |key| -> Result<Option<i64>, IndexError> {
            Ok(get_meta(&tx, key)?
                .flatten()
                .and_then(|v| v.trim().parse::<i64>().ok()))
        };
        // A candidate without its pass count (an earlier build) restarts.
        let candidate = match (
            meta_ms(META_CLOCK_CANDIDATE_FIRST_MS)?,
            meta_ms(META_CLOCK_CANDIDATE_LAST_MS)?,
            meta_ms(META_CLOCK_CANDIDATE_PASSES)?.and_then(|n| u32::try_from(n).ok()),
        ) {
            (Some(first), Some(last), Some(passes)) => Some(Candidate {
                first,
                last,
                passes,
            }),
            _ => None,
        };
        let has_rows: bool = tx.query_row("SELECT EXISTS (SELECT 1 FROM sessions)", [], |row| {
            row.get(0)
        })?;
        let step = clock::step(
            ClockMeta {
                anchor,
                candidate,
                has_rows,
            },
            now_ms,
        );
        if let Some(anchor) = step.new_anchor {
            set_meta(&tx, META_CLOCK_ANCHOR_MS, Some(anchor.to_string()))?;
        }
        let candidate = step.new_candidate;
        set_meta(
            &tx,
            META_CLOCK_CANDIDATE_FIRST_MS,
            candidate.map(|c| c.first.to_string()),
        )?;
        set_meta(
            &tx,
            META_CLOCK_CANDIDATE_LAST_MS,
            candidate.map(|c| c.last.to_string()),
        )?;
        set_meta(
            &tx,
            META_CLOCK_CANDIDATE_PASSES,
            candidate.map(|c| c.passes.to_string()),
        )?;
        tx.commit()?;
        Ok(step)
    }

    /// The trusted clock of the pruning rule (see [`super::clock`]).
    pub fn clock_anchor_ms(&self) -> Result<Option<i64>, IndexError> {
        self.meta_i64(META_CLOCK_ANCHOR_MS)
    }

    /// Delete the sessions (and their cost rows) whose last activity
    /// (else start, else first-indexed time) is older than the retention
    /// before `now_ms`. A row exactly at the cutoff stays. Gone and present
    /// sources are treated alike: retention is about age, and an importer
    /// skips sources older than [`LocalIndex::retention_cutoff_ms`].
    /// Returns the number of sessions removed. Records `last_prune_ms`.
    pub fn prune(&mut self, now_ms: i64) -> Result<usize, IndexError> {
        let tx = self
            .writer()?
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let removed = match cutoff(read_retention(&tx)?, now_ms) {
            None => 0,
            Some(cutoff) => delete_older_than(&tx, cutoff)?,
        };
        set_meta(&tx, META_LAST_PRUNE_MS, Some(now_ms.to_string()))?;
        tx.commit()?;
        Ok(removed)
    }

    /// Set the retention to `days` (`None` = forever) and prune by it at
    /// `now_ms`, but only if it removes exactly the sessions the user
    /// confirmed: `expected_digest` is the [`PrunePreview::digest`] of the
    /// preview they saw ([`LocalIndex::preview_prunable`]). Reading the
    /// sessions, storing the retention and deleting happen in one
    /// `BEGIN IMMEDIATE` transaction, so an import that adds, removes or
    /// ages rows between the preview and this call cannot make it delete a
    /// session that was not shown. When the sessions differ, nothing
    /// changes (the retention neither) and the outcome carries the new
    /// preview with `applied: false`. `Some(0)` is refused. Records
    /// `last_prune_ms` when applied.
    pub fn prune_expecting(
        &mut self,
        now_ms: i64,
        days: Option<u32>,
        expected_digest: &str,
    ) -> Result<PruneOutcome, IndexError> {
        if days == Some(0) {
            return Err(IndexError::InvalidRetention(0));
        }
        let tx = self
            .writer()?
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let cutoff = cutoff(days, now_ms);
        let removes = preview_older_than(&tx, cutoff)?;
        if removes.digest != expected_digest {
            return Ok(PruneOutcome {
                applied: false,
                removes,
            });
        }
        set_meta(&tx, META_RETENTION_DAYS, days.map(|d| d.to_string()))?;
        if let Some(cutoff) = cutoff {
            delete_older_than(&tx, cutoff)?;
        }
        set_meta(&tx, META_LAST_PRUNE_MS, Some(now_ms.to_string()))?;
        tx.commit()?;
        Ok(PruneOutcome {
            applied: true,
            removes,
        })
    }

    /// How many sessions, and how many of them gone, [`LocalIndex::prune`]
    /// would remove at `now_ms` if the retention were `days` (`None` =
    /// forever). Read-only. Same age rule as `prune`.
    pub fn count_prunable(&self, now_ms: i64, days: Option<u32>) -> Result<(u64, u64), IndexError> {
        let Some(cutoff) = cutoff(days, now_ms) else {
            return Ok((0, 0));
        };
        if !self.has_tables() {
            return Ok((0, 0));
        }
        count_older_than(&self.conn, cutoff)
    }

    /// [`LocalIndex::count_prunable`] with the digest of the sessions, for a
    /// preview the user confirms before [`LocalIndex::prune_expecting`].
    /// Read-only.
    pub fn preview_prunable(
        &self,
        now_ms: i64,
        days: Option<u32>,
    ) -> Result<PrunePreview, IndexError> {
        if !self.has_tables() {
            return preview_older_than(&self.conn, None);
        }
        preview_older_than(&self.conn, cutoff(days, now_ms))
    }

    /// Delete every session and cost row; keep `meta` (retention and the
    /// other settings). Then give the space back (checkpoint, `VACUUM`).
    /// Returns the number of sessions removed.
    ///
    /// The rows are gone for every reader at once, but their bytes are
    /// erased from disk only when the checkpoint and `VACUUM` succeed, and
    /// those need every other connection (another process's read included)
    /// to have ended its transaction. While one is open, earlier copies of
    /// the pages stay in the `-wal` file and in unvacuumed pages of the
    /// database; they are overwritten by a later checkpoint (any writer's,
    /// or a second `clear`) once the other readers have closed. Both steps
    /// are best effort and never make `clear` fail.
    pub fn clear(&mut self) -> Result<usize, IndexError> {
        let conn = self.writer()?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute("DELETE FROM cost_days", [])?;
        tx.execute("DELETE FROM relations", [])?;
        let removed = tx.execute("DELETE FROM sessions", [])?;
        tx.commit()?;
        let _ = checkpoint(conn);
        let _ = conn.execute_batch("VACUUM");
        let _ = checkpoint(conn);
        Ok(removed)
    }

    // ── Reads ───────────────────────────────────────────────────────

    /// One session by key.
    pub fn get_session(
        &self,
        identity: &SessionIdentity,
    ) -> Result<Option<IndexedSession>, IndexError> {
        if !self.has_tables() {
            return Ok(None);
        }
        Ok(select_row_of(&self.conn, identity, self.schema_version)?
            .and_then(SessionRow::into_indexed))
    }

    /// Every session, most recent activity first.
    pub fn list_sessions(&self) -> Result<Vec<IndexedSession>, IndexError> {
        self.select_sessions("")
    }

    /// The sessions whose source is gone, most recent activity first.
    pub fn list_gone_sessions(&self) -> Result<Vec<IndexedSession>, IndexError> {
        self.select_sessions("WHERE source_gone_ms IS NOT NULL")
    }

    fn select_sessions(&self, filter: &str) -> Result<Vec<IndexedSession>, IndexError> {
        if !self.has_tables() {
            return Ok(Vec::new());
        }
        let columns = read_columns(self.schema_version);
        let sql = format!(
            "SELECT {columns} FROM sessions {filter} \
             ORDER BY COALESCE(last_activity_ms, started_ms, first_indexed_ms) DESC, \
             provider, session_id"
        );
        let mut statement = self.conn.prepare(&sql)?;
        let rows = statement.query_map([], SessionRow::from_sql)?;
        let mut sessions = Vec::new();
        for row in rows {
            if let Some(session) = row?.into_indexed() {
                sessions.push(session);
            }
        }
        Ok(sessions)
    }

    /// The cost rows of `identities`, in that order, each session's rows by
    /// date then model.
    pub fn cost_days_for(
        &self,
        identities: &[SessionIdentity],
    ) -> Result<Vec<IndexedCostDay>, IndexError> {
        if !self.has_tables() {
            return Ok(Vec::new());
        }
        // One query per chunk of sessions, not one per session: the read
        // path asks for every gone session at once.
        let mut by_session: std::collections::HashMap<SessionIdentity, Vec<CostDayInput>> =
            std::collections::HashMap::new();
        for chunk in identities.chunks(COST_DAYS_CHUNK) {
            let values = vec!["(?, ?)"; chunk.len()].join(", ");
            let columns = cost_day_columns(self.schema_version);
            let sql = format!(
                "SELECT provider, session_id, {columns} FROM cost_days \
                 WHERE (provider, session_id) IN (VALUES {values}) \
                 ORDER BY provider, session_id, date, model"
            );
            let mut statement = self.conn.prepare(&sql)?;
            let keys: Vec<(&str, &str)> = chunk
                .iter()
                .map(|identity| (identity.provider.as_key(), identity.session_id.as_str()))
                .collect();
            let params: Vec<&dyn rusqlite::ToSql> = keys
                .iter()
                .flat_map(|(provider, id)| {
                    [provider as &dyn rusqlite::ToSql, id as &dyn rusqlite::ToSql]
                })
                .collect();
            let mut rows = statement.query(params.as_slice())?;
            while let Some(row) = rows.next()? {
                let provider: String = row.get(0)?;
                let Some(provider) = SessionProvider::from_key(&provider) else {
                    continue;
                };
                let identity = SessionIdentity::new(provider, row.get::<_, String>(1)?);
                by_session
                    .entry(identity)
                    .or_default()
                    .push(cost_day_from_sql(row, 2)?);
            }
        }
        let mut days = Vec::new();
        for identity in identities {
            if let Some(session_days) = by_session.remove(identity) {
                days.extend(session_days.into_iter().map(|day| IndexedCostDay {
                    identity: identity.clone(),
                    day,
                }));
            }
        }
        Ok(days)
    }

    /// The retention: `None` = forever. [`DEFAULT_RETENTION_DAYS`] while
    /// the setting was never written; an unreadable value means forever
    /// (pruning too little is the safe mistake).
    pub fn retention_days(&self) -> Result<Option<u32>, IndexError> {
        if !self.has_tables() {
            return Ok(Some(DEFAULT_RETENTION_DAYS));
        }
        read_retention(&self.conn)
    }

    /// Rows whose last activity is before this time are pruned at `now_ms`.
    pub fn retention_cutoff_ms(&self, now_ms: i64) -> Result<Option<i64>, IndexError> {
        Ok(cutoff(self.retention_days()?, now_ms))
    }

    pub fn last_import_ms(&self) -> Result<Option<i64>, IndexError> {
        self.meta_i64(META_LAST_IMPORT_MS)
    }

    pub fn last_prune_ms(&self) -> Result<Option<i64>, IndexError> {
        self.meta_i64(META_LAST_PRUNE_MS)
    }

    fn meta_i64(&self, key: &str) -> Result<Option<i64>, IndexError> {
        if !self.has_tables() {
            return Ok(None);
        }
        Ok(get_meta(&self.conn, key)?
            .flatten()
            .and_then(|value| value.parse().ok()))
    }

    /// Counts and sizes for status displays.
    pub fn stats(&self) -> Result<IndexStats, IndexError> {
        let file_bytes = file_len(&self.path) + file_len(&wal_path(&self.path));
        let mut stats = IndexStats {
            path: self.path.clone(),
            schema_version: self.schema_version,
            read_only: self.read_only,
            sessions: 0,
            gone_sessions: 0,
            sessions_with_activity: 0,
            cost_days: 0,
            oldest_activity_ms: None,
            newest_activity_ms: None,
            file_bytes,
            retention_days: self.retention_days()?,
            last_prune_ms: self.last_prune_ms()?,
            last_import_ms: self.last_import_ms()?,
        };
        if !self.has_tables() {
            return Ok(stats);
        }
        let (sessions, gone, with_activity, oldest, newest) = self.conn.query_row(
            "SELECT COUNT(*), COUNT(source_gone_ms), COUNT(activity_json), \
             MIN(COALESCE(last_activity_ms, started_ms, first_indexed_ms)), \
             MAX(COALESCE(last_activity_ms, started_ms, first_indexed_ms)) FROM sessions",
            [],
            |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, i64>(2)?,
                    row.get::<_, Option<i64>>(3)?,
                    row.get::<_, Option<i64>>(4)?,
                ))
            },
        )?;
        let cost_days: i64 = self
            .conn
            .query_row("SELECT COUNT(*) FROM cost_days", [], |row| row.get(0))?;
        stats.sessions = from_sql_int(sessions);
        stats.gone_sessions = from_sql_int(gone);
        stats.sessions_with_activity = from_sql_int(with_activity);
        stats.cost_days = from_sql_int(cost_days);
        stats.oldest_activity_ms = oldest;
        stats.newest_activity_ms = newest;
        Ok(stats)
    }

    /// Every row of every table, as text, for tests that compare states.
    #[cfg(test)]
    pub(super) fn dump(&self) -> Vec<String> {
        let mut out = Vec::new();
        for (table, order) in [
            ("meta", "key"),
            ("sessions", "provider, session_id"),
            ("cost_days", "provider, session_id, date, model"),
        ] {
            let mut statement = self
                .conn
                .prepare(&format!("SELECT * FROM {table} ORDER BY {order}"))
                .unwrap();
            let columns = statement.column_count();
            let rows = statement
                .query_map([], |row| {
                    let mut cells = vec![table.to_string()];
                    for i in 0..columns {
                        let value: rusqlite::types::Value = row.get(i)?;
                        cells.push(format!("{value:?}"));
                    }
                    Ok(cells.join("|"))
                })
                .unwrap();
            out.extend(rows.map(Result::unwrap));
        }
        out
    }
}

// ── Files ───────────────────────────────────────────────────────────

/// Create the index's directory (0700) and an empty file (0600) when they
/// are missing. Existing ones are left as they are: the directory is the
/// app's data directory, which also holds other files.
fn create_missing(path: &Path) -> std::io::Result<()> {
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        if !parent.exists() {
            let mut builder = std::fs::DirBuilder::new();
            builder.recursive(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::DirBuilderExt;
                builder.mode(0o700);
            }
            builder.create(parent)?;
        }
    }
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    match options.open(path) {
        Ok(_) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => Ok(()),
        Err(error) => Err(error),
    }
}

fn wal_path(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push("-wal");
    PathBuf::from(name)
}

fn file_len(path: &Path) -> u64 {
    std::fs::metadata(path).map(|m| m.len()).unwrap_or(0)
}

fn has_any_table(conn: &Connection) -> rusqlite::Result<bool> {
    conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE type = 'table')",
        [],
        |row| row.get(0),
    )
}

/// Switch to WAL. The switch needs a moment of exclusive access, and SQLite
/// answers BUSY at once (without the busy handler) while another connection
/// holds a lock, as when two processes create the index together: retry
/// until [`WRITE_BUSY_TIMEOUT`].
fn enable_wal(conn: &Connection) -> rusqlite::Result<()> {
    let deadline = std::time::Instant::now() + WRITE_BUSY_TIMEOUT;
    loop {
        match conn.query_row("PRAGMA journal_mode = WAL", [], |row| {
            row.get::<_, String>(0)
        }) {
            Ok(_) => return Ok(()),
            Err(rusqlite::Error::SqliteFailure(error, _))
                if matches!(
                    error.code,
                    rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked
                ) && std::time::Instant::now() < deadline =>
            {
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(error) => return Err(error),
        }
    }
}

fn checkpoint(conn: &Connection) -> rusqlite::Result<()> {
    conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))
}

/// The age rule of pruning: sessions whose last activity (else start,
/// else first-indexed time) is before `cutoff`, and how many are gone.
fn count_older_than(conn: &Connection, cutoff: i64) -> Result<(u64, u64), IndexError> {
    let (sessions, gone) = conn.query_row(
        "SELECT COUNT(*), COUNT(source_gone_ms) FROM sessions \
         WHERE COALESCE(last_activity_ms, started_ms, first_indexed_ms) < ?1",
        params![cutoff],
        |row| Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?)),
    )?;
    Ok((from_sql_int(sessions), from_sql_int(gone)))
}

/// The sessions [`count_older_than`] counts, as a [`PrunePreview`]. `None`
/// (keep forever) removes nothing.
fn preview_older_than(conn: &Connection, cutoff: Option<i64>) -> Result<PrunePreview, IndexError> {
    let mut keys: Vec<(String, String)> = Vec::new();
    let mut gone_sessions = 0;
    if let Some(cutoff) = cutoff {
        let mut statement = conn.prepare(
            "SELECT provider, session_id, source_gone_ms IS NOT NULL FROM sessions \
             WHERE COALESCE(last_activity_ms, started_ms, first_indexed_ms) < ?1",
        )?;
        let mut rows = statement.query(params![cutoff])?;
        while let Some(row) = rows.next()? {
            keys.push((row.get(0)?, row.get(1)?));
            if row.get::<_, bool>(2)? {
                gone_sessions += 1;
            }
        }
    }
    Ok(PrunePreview {
        sessions: keys.len() as u64,
        gone_sessions,
        digest: prune_digest(keys),
    })
}

/// SHA-256, in lower-case hex, over the keys sorted, each written as
/// `provider`, a 0 byte, `session_id`, a 0 byte. The empty set has the
/// digest of no bytes.
pub fn prune_digest(mut keys: Vec<(String, String)>) -> String {
    use sha2::{Digest, Sha256};
    keys.sort();
    let mut hasher = Sha256::new();
    for (provider, session_id) in &keys {
        hasher.update(provider.as_bytes());
        hasher.update([0]);
        hasher.update(session_id.as_bytes());
        hasher.update([0]);
    }
    format!("{:x}", hasher.finalize())
}

/// Delete the sessions [`count_older_than`] counts, and their cost rows.
fn delete_older_than(conn: &Connection, cutoff: i64) -> Result<usize, IndexError> {
    conn.execute(
        "DELETE FROM cost_days WHERE EXISTS (SELECT 1 FROM sessions s \
         WHERE s.provider = cost_days.provider AND s.session_id = cost_days.session_id \
         AND COALESCE(s.last_activity_ms, s.started_ms, s.first_indexed_ms) < ?1)",
        params![cutoff],
    )?;
    let removed = conn.execute(
        "DELETE FROM sessions \
         WHERE COALESCE(last_activity_ms, started_ms, first_indexed_ms) < ?1",
        params![cutoff],
    )?;
    // A relation goes with the last of its two sessions, or by its own age
    // when neither was ever indexed.
    conn.execute(
        "DELETE FROM relations WHERE last_seen_ms < ?1 \
         AND NOT EXISTS (SELECT 1 FROM sessions s \
             WHERE s.provider = relations.parent_provider AND s.session_id = relations.parent_session) \
         AND NOT EXISTS (SELECT 1 FROM sessions s \
             WHERE s.provider = relations.child_provider AND s.session_id = relations.child_session)",
        params![cutoff],
    )?;
    Ok(removed)
}

/// Write `NULL` over every stored title whose source the title policy
/// refuses (all of them today), gone rows included: those are never
/// upserted again. Runs at every writable open; a no-op once done. With
/// `secure_delete` on, the old bytes are zeroed in the pages written; the
/// copies in the `-wal` file go at the next checkpoint (the last
/// connection's close runs one).
fn erase_refused_titles(conn: &mut Connection) -> Result<(), IndexError> {
    let storable: Vec<&str> = [
        TitleSource::Custom,
        TitleSource::HarnessName,
        TitleSource::Ai,
        TitleSource::Prompt,
    ]
    .into_iter()
    .filter(|source| title_source_is_storable(*source))
    .map(TitleSource::as_str)
    .collect();
    let keep = if storable.is_empty() {
        String::new()
    } else {
        let keys = storable
            .iter()
            .map(|key| format!("'{key}'"))
            .collect::<Vec<_>>()
            .join(", ");
        format!(" AND (title IS NULL OR title_source IS NULL OR title_source NOT IN ({keys}))")
    };
    let filter = format!("(title IS NOT NULL OR title_source IS NOT NULL){keep}");
    // Checked first, so an open takes the write lock only when there is
    // something to erase.
    let any: bool = conn.query_row(
        &format!("SELECT EXISTS (SELECT 1 FROM sessions WHERE {filter})"),
        [],
        |row| row.get(0),
    )?;
    if !any {
        return Ok(());
    }
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    tx.execute(
        &format!("UPDATE sessions SET title = NULL, title_source = NULL WHERE {filter}"),
        [],
    )?;
    tx.commit()?;
    Ok(())
}

// ── meta ────────────────────────────────────────────────────────────

/// `None` = no row; `Some(None)` = a row with a NULL value.
fn get_meta(conn: &Connection, key: &str) -> rusqlite::Result<Option<Option<String>>> {
    conn.query_row("SELECT value FROM meta WHERE key = ?1", [key], |row| {
        row.get::<_, Option<String>>(0)
    })
    .optional()
}

fn set_meta(conn: &Connection, key: &str, value: Option<String>) -> Result<(), IndexError> {
    conn.execute(
        "INSERT INTO meta (key, value) VALUES (?1, ?2) \
         ON CONFLICT (key) DO UPDATE SET value = excluded.value",
        params![key, value],
    )?;
    Ok(())
}

fn read_retention(conn: &Connection) -> Result<Option<u32>, IndexError> {
    Ok(match get_meta(conn, META_RETENTION_DAYS)? {
        None => Some(DEFAULT_RETENTION_DAYS),
        Some(value) => value
            .and_then(|v| v.trim().parse::<u32>().ok())
            .filter(|days| *days > 0),
    })
}

fn cutoff(retention_days: Option<u32>, now_ms: i64) -> Option<i64> {
    retention_days.map(|days| now_ms.saturating_sub(i64::from(days).saturating_mul(DAY_MS)))
}

// ── sessions rows ───────────────────────────────────────────────────

const SESSION_COLUMNS: &str = "provider, session_id, project, project_name, surface, agent_kind, \
     parent_session_id, title, title_source, started_ms, last_activity_ms, first_indexed_ms, \
     updated_ms, source_path, source_size, source_mtime_ns, source_gone_ms, activity_schema, \
     activity_json, activity_fingerprint, repo_root, worktree, orchestrator_json";

/// [`SESSION_COLUMNS`] for reading a file of schema `version`: a version-1
/// file (opened read-only, so never migrated) has no v2 columns.
fn read_columns(version: i64) -> &'static str {
    if version >= 2 {
        SESSION_COLUMNS
    } else {
        "provider, session_id, project, project_name, surface, agent_kind, \
         parent_session_id, title, title_source, started_ms, last_activity_ms, first_indexed_ms, \
         updated_ms, source_path, source_size, source_mtime_ns, source_gone_ms, activity_schema, \
         activity_json, activity_fingerprint, NULL, NULL, NULL"
    }
}

/// A `sessions` row as stored.
#[derive(Debug, Clone, PartialEq)]
struct SessionRow {
    provider: String,
    session_id: String,
    project: Option<String>,
    project_name: Option<String>,
    surface: Option<String>,
    agent_kind: Option<String>,
    parent_session_id: Option<String>,
    title: Option<String>,
    title_source: Option<String>,
    started_ms: Option<i64>,
    last_activity_ms: Option<i64>,
    first_indexed_ms: i64,
    updated_ms: i64,
    source_path: Option<String>,
    source_size: Option<i64>,
    source_mtime_ns: Option<i64>,
    source_gone_ms: Option<i64>,
    activity_schema: Option<i64>,
    activity_json: Option<String>,
    activity_fingerprint: Option<String>,
    repo_root: Option<String>,
    worktree: Option<String>,
    orchestrator_json: Option<String>,
}

impl SessionRow {
    fn new(identity: &SessionIdentity, now_ms: i64) -> Self {
        Self {
            provider: identity.provider.as_key().to_string(),
            session_id: identity.session_id.clone(),
            project: None,
            project_name: None,
            surface: None,
            agent_kind: None,
            parent_session_id: None,
            title: None,
            title_source: None,
            started_ms: None,
            last_activity_ms: None,
            first_indexed_ms: now_ms,
            updated_ms: now_ms,
            source_path: None,
            source_size: None,
            source_mtime_ns: None,
            source_gone_ms: None,
            activity_schema: None,
            activity_json: None,
            activity_fingerprint: None,
            repo_root: None,
            worktree: None,
            orchestrator_json: None,
        }
    }

    fn from_sql(row: &rusqlite::Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            provider: row.get(0)?,
            session_id: row.get(1)?,
            project: row.get(2)?,
            project_name: row.get(3)?,
            surface: row.get(4)?,
            agent_kind: row.get(5)?,
            parent_session_id: row.get(6)?,
            title: row.get(7)?,
            title_source: row.get(8)?,
            started_ms: row.get(9)?,
            last_activity_ms: row.get(10)?,
            first_indexed_ms: row.get(11)?,
            updated_ms: row.get(12)?,
            source_path: row.get(13)?,
            source_size: row.get(14)?,
            source_mtime_ns: row.get(15)?,
            source_gone_ms: row.get(16)?,
            activity_schema: row.get(17)?,
            activity_json: row.get(18)?,
            activity_fingerprint: row.get(19)?,
            repo_root: row.get(20)?,
            worktree: row.get(21)?,
            orchestrator_json: row.get(22)?,
        })
    }

    /// Apply the merge rule of [`LocalIndex::upsert_session`].
    fn merge(&mut self, input: &SessionMetaInput) {
        fn set(slot: &mut Option<String>, value: &Option<String>) {
            if let Some(value) = value.as_ref().filter(|v| !v.is_empty()) {
                *slot = Some(value.clone());
            }
        }
        set(&mut self.project, &input.project);
        set(&mut self.project_name, &input.project_name);
        set(&mut self.surface, &input.surface);
        set(&mut self.agent_kind, &input.agent_kind);
        set(&mut self.parent_session_id, &input.parent_session_id);
        // The worktree is only known with its repository: a repository
        // without one is the main checkout.
        if input.repo_root.as_ref().is_some_and(|r| !r.is_empty()) {
            self.repo_root = input.repo_root.clone();
            self.worktree = input.worktree.clone().filter(|w| !w.is_empty());
        }
        if let Some(tool) = input.orchestrator.as_ref() {
            self.orchestrator_json = serde_json::to_string(tool).ok();
        }
        // `IndexTitle` already passed the policy; checked again here so the
        // store alone keeps it.
        if let Some(title) = input
            .title
            .as_ref()
            .filter(|t| title_source_is_storable(t.source()))
        {
            self.title = Some(title.text().to_string());
            self.title_source = Some(title.source().as_str().to_string());
        }
        // A title an earlier, wider policy stored goes at this write: the
        // row then differs, so the upsert rewrites it (and `secure_delete`
        // zeroes the old cell).
        if self.storable_title().0.is_none() {
            self.title = None;
            self.title_source = None;
        }
        self.started_ms = match (self.started_ms, input.started_ms) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        self.last_activity_ms = match (self.last_activity_ms, input.last_activity_ms) {
            (Some(a), Some(b)) => Some(a.max(b)),
            (a, b) => a.or(b),
        };
        if let Some(source) = input.source.as_ref().filter(|s| !s.path.is_empty()) {
            let same_path = self.source_path.as_deref() == Some(source.path.as_str());
            let size = source.size.map(to_sql_int);
            self.source_size = size.or(if same_path { self.source_size } else { None });
            self.source_mtime_ns = source.mtime_ns.or(if same_path {
                self.source_mtime_ns
            } else {
                None
            });
            self.source_path = Some(source.path.clone());
        }
    }

    /// The stored title and its source, when the policy allows that source;
    /// `(None, None)` otherwise.
    fn storable_title(&self) -> (Option<&String>, Option<&String>) {
        let storable = self
            .title_source
            .as_deref()
            .and_then(TitleSource::parse)
            .is_some_and(title_source_is_storable);
        if storable && self.title.is_some() {
            (self.title.as_ref(), self.title_source.as_ref())
        } else {
            (None, None)
        }
    }

    /// `None` for a provider this build does not know.
    fn into_indexed(self) -> Option<IndexedSession> {
        let provider = SessionProvider::from_key(&self.provider)?;
        let title_source = self.title_source.as_deref().and_then(TitleSource::parse);
        // A title stored under a wider policy is not shown under this one.
        let title = self
            .title
            .filter(|_| title_source.is_some_and(title_source_is_storable));
        let (activity, activity_unreadable) =
            match (self.activity_schema, self.activity_json.as_deref()) {
                (Some(version), Some(json))
                    if version <= i64::from(super::STORED_SUMMARY_VERSION) =>
                {
                    let activity = IndexedActivity::from_stored_json(json, version, provider);
                    let unreadable = activity.is_none();
                    (activity, unreadable)
                }
                _ => (None, false),
            };
        Some(IndexedSession {
            identity: SessionIdentity::new(provider, self.session_id),
            project: self.project,
            project_name: self.project_name,
            surface: self.surface,
            agent_kind: self.agent_kind,
            parent_session_id: self.parent_session_id,
            title_source: title.as_ref().and(title_source),
            title,
            started_ms: self.started_ms,
            last_activity_ms: self.last_activity_ms,
            first_indexed_ms: self.first_indexed_ms,
            updated_ms: self.updated_ms,
            source: self.source_path.map(|path| SourceRef {
                path,
                size: self.source_size.map(from_sql_int),
                mtime_ns: self.source_mtime_ns,
            }),
            source_gone_ms: self.source_gone_ms,
            activity,
            activity_unreadable,
            activity_fingerprint: self.activity_fingerprint,
            repo_root: self.repo_root,
            worktree: self.worktree,
            orchestrator: self
                .orchestrator_json
                .as_deref()
                .and_then(|json| serde_json::from_str(json).ok()),
        })
    }
}

fn select_row(
    conn: &Connection,
    identity: &SessionIdentity,
) -> rusqlite::Result<Option<SessionRow>> {
    select_row_of(conn, identity, SCHEMA_VERSION)
}

/// [`select_row`] from a file of schema `version`.
fn select_row_of(
    conn: &Connection,
    identity: &SessionIdentity,
    version: i64,
) -> rusqlite::Result<Option<SessionRow>> {
    let columns = read_columns(version);
    conn.query_row(
        &format!("SELECT {columns} FROM sessions WHERE provider = ?1 AND session_id = ?2"),
        params![identity.provider.as_key(), identity.session_id],
        SessionRow::from_sql,
    )
    .optional()
}

fn write_row(conn: &Connection, row: &SessionRow) -> rusqlite::Result<()> {
    // Every write leaves out a title the policy refuses.
    let (title, title_source) = row.storable_title();
    conn.execute(
        &format!(
            "INSERT INTO sessions ({SESSION_COLUMNS}) VALUES \
             (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, \
             ?21, ?22, ?23) \
             ON CONFLICT (provider, session_id) DO UPDATE SET \
             project = excluded.project, project_name = excluded.project_name, \
             surface = excluded.surface, agent_kind = excluded.agent_kind, \
             parent_session_id = excluded.parent_session_id, title = excluded.title, \
             title_source = excluded.title_source, started_ms = excluded.started_ms, \
             last_activity_ms = excluded.last_activity_ms, updated_ms = excluded.updated_ms, \
             source_path = excluded.source_path, source_size = excluded.source_size, \
             source_mtime_ns = excluded.source_mtime_ns, source_gone_ms = excluded.source_gone_ms, \
             activity_schema = excluded.activity_schema, activity_json = excluded.activity_json, \
             activity_fingerprint = excluded.activity_fingerprint, \
             repo_root = excluded.repo_root, worktree = excluded.worktree, \
             orchestrator_json = excluded.orchestrator_json"
        ),
        params![
            row.provider,
            row.session_id,
            row.project,
            row.project_name,
            row.surface,
            row.agent_kind,
            row.parent_session_id,
            title,
            title_source,
            row.started_ms,
            row.last_activity_ms,
            row.first_indexed_ms,
            row.updated_ms,
            row.source_path,
            row.source_size,
            row.source_mtime_ns,
            row.source_gone_ms,
            row.activity_schema,
            row.activity_json,
            row.activity_fingerprint,
            row.repo_root,
            row.worktree,
            row.orchestrator_json,
        ],
    )?;
    Ok(())
}

// ── cost_days rows ──────────────────────────────────────────────────

fn select_cost_days(
    conn: &Connection,
    identity: &SessionIdentity,
) -> rusqlite::Result<Vec<CostDayInput>> {
    let mut statement = conn.prepare_cached(&format!(
        "SELECT {} FROM cost_days WHERE provider = ?1 AND session_id = ?2 \
         ORDER BY date, model",
        cost_day_columns(SCHEMA_VERSION)
    ))?;
    let rows = statement.query_map(
        params![identity.provider.as_key(), identity.session_id],
        |row| cost_day_from_sql(row, 0),
    )?;
    rows.collect()
}

/// Sessions per query in [`LocalIndex::cost_days_for`]: two parameters
/// each, well under SQLite's parameter limit.
const COST_DAYS_CHUNK: usize = 400;

/// The columns [`cost_day_from_sql`] reads, from a file of schema
/// `version`: a file opened read-only is not migrated, and every row of one
/// older than version 3 was counted by rule 1.
fn cost_day_columns(version: i64) -> &'static str {
    if version >= 3 {
        "date, model, timestamp, cost, cost_available, input_tokens, cached_input_tokens, \
         output_tokens, reasoning_output_tokens, total_tokens, counting"
    } else {
        "date, model, timestamp, cost, cost_available, input_tokens, cached_input_tokens, \
         output_tokens, reasoning_output_tokens, total_tokens, 1"
    }
}

/// A [`cost_day_columns`] row starting at column `at`.
fn cost_day_from_sql(row: &rusqlite::Row<'_>, at: usize) -> rusqlite::Result<CostDayInput> {
    Ok(CostDayInput {
        date: row.get(at)?,
        model: row.get(at + 1)?,
        timestamp: row.get(at + 2)?,
        cost: row.get(at + 3)?,
        cost_available: row.get(at + 4)?,
        input_tokens: from_sql_int(row.get(at + 5)?),
        cached_input_tokens: from_sql_int(row.get(at + 6)?),
        output_tokens: from_sql_int(row.get(at + 7)?),
        reasoning_output_tokens: from_sql_int(row.get(at + 8)?),
        total_tokens: from_sql_int(row.get(at + 9)?),
        counting: row.get(at + 10)?,
    })
}

/// Total tokens per date, summed over models.
pub(crate) fn day_totals(days: &[CostDayInput]) -> BTreeMap<&str, u64> {
    let mut totals: BTreeMap<&str, u64> = BTreeMap::new();
    for day in days {
        let total = totals.entry(day.date.as_str()).or_default();
        *total = total.saturating_add(day.total_tokens);
    }
    totals
}

/// Whether a stored day is kept instead of the live day of the same date:
/// only when it has strictly more tokens. The kept day is the larger of the
/// two, not their union: the cost of a deleted source that was never the
/// larger part of a shared day is not added.
pub(crate) fn stored_day_wins(stored_total: Option<u64>, live_total: u64) -> bool {
    stored_total.is_some_and(|stored| stored > live_total)
}

/// Sum days with the same (date, model); sorted like [`select_cost_days`].
fn merge_days(days: &[CostDayInput]) -> Vec<CostDayInput> {
    let mut merged: BTreeMap<(String, String), CostDayInput> = BTreeMap::new();
    for day in days {
        match merged.entry((day.date.clone(), day.model.clone())) {
            std::collections::btree_map::Entry::Vacant(slot) => {
                slot.insert(day.clone());
            }
            std::collections::btree_map::Entry::Occupied(mut slot) => {
                let into = slot.get_mut();
                if day.timestamp < into.timestamp {
                    into.timestamp = day.timestamp.clone();
                }
                into.cost += day.cost;
                into.cost_available |= day.cost_available;
                into.input_tokens = into.input_tokens.saturating_add(day.input_tokens);
                into.cached_input_tokens = into
                    .cached_input_tokens
                    .saturating_add(day.cached_input_tokens);
                into.output_tokens = into.output_tokens.saturating_add(day.output_tokens);
                into.reasoning_output_tokens = into
                    .reasoning_output_tokens
                    .saturating_add(day.reasoning_output_tokens);
                into.total_tokens = into.total_tokens.saturating_add(day.total_tokens);
            }
        }
    }
    merged.into_values().collect()
}

/// Whether two day lists are the same, with costs equal to within a
/// billionth (relative). The Claude Code cost cache stores costs as JSON
/// and serde_json's default float parsing does not round-trip exactly: the
/// same day reads back a few ULPs off once it comes from the cache, which
/// must not count as a change.
fn same_days(left: &[CostDayInput], right: &[CostDayInput]) -> bool {
    left.len() == right.len()
        && left.iter().zip(right).all(|(a, b)| {
            let scale = a.cost.abs().max(b.cost.abs()).max(1.0);
            (a.cost - b.cost).abs() <= scale * 1e-9
                && CostDayInput {
                    cost: b.cost,
                    ..a.clone()
                } == *b
        })
}

fn to_sql_int(value: u64) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}

fn from_sql_int(value: i64) -> u64 {
    u64::try_from(value).unwrap_or(0)
}
