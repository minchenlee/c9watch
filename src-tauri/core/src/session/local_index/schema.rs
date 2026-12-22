//! Schema of the local index and its forward-only migrations.
//!
//! The version lives in `PRAGMA user_version`. A migration only ever adds:
//! the index holds data that cannot be rebuilt once the harness has deleted
//! its transcripts, so no migration drops a table or rewrites rows, and a
//! database whose version is newer than [`SCHEMA_VERSION`] is opened
//! read-only and never touched (see `store.rs`).

use rusqlite::{Connection, TransactionBehavior};

/// Schema version this build writes. Bump it by appending to [`MIGRATIONS`].
pub const SCHEMA_VERSION: i64 = 3;

/// `MIGRATIONS[n]` takes a database from version `n` to version `n + 1`.
const MIGRATIONS: [&str; SCHEMA_VERSION as usize] = [V1, V2, V3];

/// Version 1: session metadata, per-day cost rows and settings.
///
/// Never holds conversation content: no prompt, `display`, `firstPrompt`,
/// cost `session_name`, message, activity event or command text.
pub const V1: &str = "
CREATE TABLE meta (
    key   TEXT PRIMARY KEY NOT NULL,
    value TEXT
);

CREATE TABLE sessions (
    provider             TEXT    NOT NULL,
    session_id           TEXT    NOT NULL,
    project              TEXT,
    project_name         TEXT,
    surface              TEXT,
    agent_kind           TEXT,
    parent_session_id    TEXT,
    title                TEXT,
    title_source         TEXT,
    started_ms           INTEGER,
    last_activity_ms     INTEGER,
    first_indexed_ms     INTEGER NOT NULL,
    updated_ms           INTEGER NOT NULL,
    source_path          TEXT,
    source_size          INTEGER,
    source_mtime_ns      INTEGER,
    source_gone_ms       INTEGER,
    activity_schema      INTEGER,
    activity_json        TEXT,
    activity_fingerprint TEXT,
    PRIMARY KEY (provider, session_id)
);
CREATE INDEX sessions_by_last_activity ON sessions (last_activity_ms);
CREATE INDEX sessions_by_provider ON sessions (provider, last_activity_ms);
CREATE INDEX sessions_gone ON sessions (source_gone_ms) WHERE source_gone_ms IS NOT NULL;

CREATE TABLE cost_days (
    provider                TEXT    NOT NULL,
    session_id              TEXT    NOT NULL,
    date                    TEXT    NOT NULL,
    model                   TEXT    NOT NULL,
    timestamp               TEXT    NOT NULL,
    cost                    REAL    NOT NULL,
    cost_available          INTEGER NOT NULL,
    input_tokens            INTEGER NOT NULL,
    cached_input_tokens     INTEGER NOT NULL,
    output_tokens           INTEGER NOT NULL,
    reasoning_output_tokens INTEGER NOT NULL,
    total_tokens            INTEGER NOT NULL,
    PRIMARY KEY (provider, session_id, date, model)
);
CREATE INDEX cost_days_by_date ON cost_days (date);
";

/// Version 2: the git repository of each session and the tool it ran in,
/// and the relations between sessions, so a session that is no longer live
/// keeps its place in its tree (who launched it, whose subagent or
/// teammate it was, who it exchanged agent messages with).
///
/// Ids and names only: still no conversation content.
pub const V2: &str = "
ALTER TABLE sessions ADD COLUMN repo_root TEXT;
ALTER TABLE sessions ADD COLUMN worktree TEXT;
ALTER TABLE sessions ADD COLUMN orchestrator_json TEXT;

CREATE TABLE relations (
    parent_provider TEXT    NOT NULL,
    parent_session  TEXT    NOT NULL,
    child_provider  TEXT    NOT NULL,
    child_session   TEXT    NOT NULL,
    kind            TEXT    NOT NULL,
    via             TEXT    NOT NULL,
    inferred        INTEGER NOT NULL DEFAULT 0,
    messages        INTEGER,
    first_seen_ms   INTEGER NOT NULL,
    last_seen_ms    INTEGER NOT NULL,
    PRIMARY KEY (parent_provider, parent_session, child_provider, child_session, kind)
);
CREATE INDEX relations_by_child ON relations (child_provider, child_session);
";

/// Version 3: the rule each cost row was counted by
/// ([`super::cost_counting`]). Rows written before are rule 1.
pub const V3: &str = "
ALTER TABLE cost_days ADD COLUMN counting INTEGER NOT NULL DEFAULT 1;
";

/// `PRAGMA user_version` of `conn`.
pub(super) fn user_version(conn: &Connection) -> rusqlite::Result<i64> {
    conn.query_row("PRAGMA user_version", [], |row| row.get(0))
}

/// Bring `conn` up to [`SCHEMA_VERSION`]. The caller has checked that the
/// version is not newer. The version is read again inside a write
/// transaction, so two processes that open a new file at once apply each
/// migration once.
pub(super) fn migrate(conn: &mut Connection) -> rusqlite::Result<()> {
    if user_version(conn)? == SCHEMA_VERSION {
        return Ok(());
    }
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let current = user_version(&tx)?;
    if !(0..SCHEMA_VERSION).contains(&current) {
        // Newer (another build migrated meanwhile) or nonsense: write nothing.
        return Ok(());
    }
    for migration in &MIGRATIONS[current as usize..] {
        tx.execute_batch(migration)?;
    }
    tx.pragma_update(None, "user_version", SCHEMA_VERSION)?;
    tx.commit()
}
