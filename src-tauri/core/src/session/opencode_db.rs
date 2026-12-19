//! OpenCode 2 sessions read from OpenCode's own database (roadmap M8).
//!
//! No configuration: the database is `opencode/opencode.db` under
//! `$XDG_DATA_HOME` (else `~/.local/share`), the harness registry's
//! `dataRoot`. Conversation text is read on request only and never stored.
//!
//! What is touched: the database is opened read-only
//! (`SQLITE_OPEN_READ_ONLY`, a short busy timeout), and only while an
//! `opencode` process runs ([`open_while_running`]); `doctor` reads a
//! WAL-mode database (OpenCode's own) under the same rule and any other
//! database whether or not OpenCode runs ([`inspect`]). It is never opened
//! when that would create
//! a file: OpenCode keeps its database in WAL mode, and SQLite opening a
//! WAL database whose `-wal` and `-shm` files are missing creates both and,
//! read-only, cannot remove them. Such a database is "not read now"
//! ([`Opened::NotNow`]). With the side files present (OpenCode has the
//! database open), SQLite uses the `-shm` file as it does for every reader
//! (read marks), and no file is created; the database and `-wal` files are
//! not written.
//!
//! What the tables say (OpenCode 2.0.15, `packages/core/src/session/sql.ts`,
//! `store.ts`, `execution.ts` and `projector.ts` at tag `v2.0.15`):
//!
//! - `session_v2.time_suspended` is OpenCode's execution claim (the column
//!   name is historical). It is set in the same transaction as the
//!   "execution started" event and cleared by the turn's terminal event
//!   (succeeded, failed, interrupted). A claim with no live OpenCode is a
//!   turn whose process died; OpenCode resumes it at its next start.
//! - `session_v2.time_idle` and `idle_outcome` are written by the terminal
//!   event (`succeeded`, `failed` or `interrupted`).
//! - `parent_id` links a child session (a subagent) to its parent.
//! - Permission prompts and questions are not in the database
//!   (`permission.asked` is an ephemeral event): a session waiting for an
//!   approval reads as working here. OpenCode's local background service
//!   lists them, and [`OpencodeDbSource`] asks it about the directories
//!   with a turn in flight (`opencode_service`, OpenCode 2.6).
//! - Nothing is written to a session while a tool runs: a running tool's
//!   progress is kept in memory (`session/runner/publish-llm-event.ts`),
//!   and its message is written when the tool is called and when it ends.
//!
//! Liveness: a claim counts only while an `opencode` process runs that
//! already ran when the session was last written (the same start-time rule
//! as Pi, `pi_liveness`). No `opencode` process: no session is listed. A
//! claim with no write to the session or its child sessions for
//! [`STALE_CLAIM_MS`] is uncertain (roadmap M2 case (b)): a dead OpenCode
//! next to a live one (the shared `opencode serve` the TUI starts) leaves
//! its claim behind.

use super::conversation::{Conversation, ConversationMessage};
use super::opencode::OpenCodeSummary;
use super::pi_liveness::{PiProcessClass, PiProcessEvidence, PiProcessRow, PROCESS_GRACE_MS};
use super::SessionSurface;
use super::{AgentKind, DetectedSession, MessageType, SessionProvider, SessionStatus};
use rusqlite::{Connection, OpenFlags, OptionalExtension};
use serde_json::Value;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// An idle session is listed while it was active this recently (the same
/// window as the HTTP reader).
pub(crate) const IDLE_FRESHNESS_MS: i64 = super::opencode::IDLE_FRESHNESS_MS;
/// A turn in flight with no write to its session, or to a child session,
/// for this long is uncertain, not Working. OpenCode writes nothing while a
/// tool runs; its shell tool stops a foreground command after 2 minutes
/// unless the model sets a longer timeout (or none), and a permission wait
/// writes nothing. Ten minutes is five default shell timeouts.
pub(crate) const STALE_CLAIM_MS: i64 = 10 * 60 * 1000;
pub(crate) const STALE_CLAIM_REASON: &str =
    "OpenCode has written nothing for this turn in over 10 minutes";
/// The app's poll keeps the last cards while the database cannot be read;
/// after this many failed polls in a row their status is uncertain.
const UNCERTAIN_AFTER_FAILED_POLLS: u32 = 3;
pub(crate) const UNREADABLE_POLLS_REASON: &str =
    "the OpenCode database could not be read for several polls";
/// Sessions read in one pass, newest first.
const MAX_SESSIONS: usize = 512;
const MAX_CONVERSATION_MESSAGES: usize = 10_000;
const MAX_LATEST_CHARS: usize = 200;
/// Messages looked at for a card's latest text; SQLite extracts the text,
/// and stops at the first message that has some.
const LATEST_TEXT_MESSAGES: i64 = 8;
const MAX_TOOL_CHARS: usize = 2_000;
/// How long a read waits for a writer before the database counts as locked.
const BUSY_TIMEOUT: Duration = Duration::from_millis(200);
/// How long a process scan for `view`, references and the index sweep is
/// reused.
#[cfg(not(test))]
const PROCESS_SCAN_TTL: Duration = Duration::from_secs(2);

/// Marks an error string from this reader, so the adapter shows it as is
/// (it is already c9watch's own wording, with the shown root only).
pub(crate) const ERROR_MARKER: &str = "opencode-db: ";

/// The outcomes OpenCode 2.0.15 writes. Another value is a status c9watch
/// does not know (roadmap M2 case (b)).
const KNOWN_OUTCOMES: [&str; 3] = ["succeeded", "failed", "interrupted"];

/// Columns this reader needs. A database without one of them has a layout
/// c9watch does not know (case (c)).
const SESSION_COLUMNS: [&str; 11] = [
    "id",
    "parent_id",
    "directory",
    "title",
    "version",
    "time_created",
    "time_updated",
    "time_idle",
    "idle_outcome",
    "time_archived",
    "time_suspended",
];
const MESSAGE_COLUMNS: [&str; 6] = [
    "session_id",
    "type",
    "seq",
    "time_created",
    "time_updated",
    "data",
];
/// Why the database cannot be read (roadmap M2 case (c)).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DbProblem {
    /// A writer holds the lock longer than [`BUSY_TIMEOUT`].
    Locked,
    /// OpenCode 2 tables without a column this reader needs, or a row it
    /// reads with a value of another type.
    UnknownLayout,
    /// Not a database, or it cannot be opened.
    CannotOpen,
}

impl DbProblem {
    pub(crate) fn code(self) -> &'static str {
        match self {
            Self::Locked => "openCodeDatabaseLocked",
            Self::UnknownLayout => "openCodeDatabaseUnknown",
            Self::CannotOpen => "dataRootUnreadable",
        }
    }

    pub(crate) fn reason(self, shown_root: &str) -> String {
        match self {
            Self::Locked => format!(
                "{shown_root} is locked by another program; c9watch reads it again on the next check."
            ),
            Self::UnknownLayout => {
                format!("{shown_root} has an OpenCode database layout c9watch does not know.")
            }
            Self::CannotOpen => format!("{shown_root} could not be opened."),
        }
    }

    /// The error string detection returns ([`ERROR_MARKER`] + reason).
    fn error(self, shown_root: &str) -> String {
        format!("{ERROR_MARKER}{}", self.reason(shown_root))
    }
}

/// Why the database was not read now: OpenCode is not running (or has not
/// opened it). `view`, references and `doctor` say so.
pub(crate) fn not_now_reason(shown_root: &str) -> String {
    format!("c9watch reads {shown_root} only while OpenCode is running.")
}

fn problem(error: rusqlite::Error) -> DbProblem {
    if matches!(
        error,
        rusqlite::Error::InvalidColumnType(..)
            | rusqlite::Error::FromSqlConversionFailure(..)
            | rusqlite::Error::IntegralValueOutOfRange(..)
    ) {
        return DbProblem::UnknownLayout;
    }
    match error.sqlite_error_code() {
        Some(rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked) => {
            DbProblem::Locked
        }
        _ => DbProblem::CannotOpen,
    }
}

/// What the database holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Layout {
    /// OpenCode 2 tables with every column this reader needs.
    V2,
    /// No `session_v2` table (OpenCode 1): read through its server only.
    Other,
}

/// The database, opened or why not.
pub(crate) enum Opened {
    /// There is no database.
    Missing,
    /// Not read now: no `opencode` process runs, or opening it would create
    /// its WAL side files (OpenCode does not have it open).
    NotNow,
    Open(Connection),
}

fn side_file(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}

/// Whether opening `path` would create files next to it: a WAL-mode
/// database (header bytes 18 and 19 are 2) whose `-wal` or `-shm` file is
/// missing. Reads the 100-byte header only. `path` is resolved (no
/// symbolic link): SQLite keeps the side files next to the real file.
fn opening_would_create_files(path: &Path) -> Result<bool, DbProblem> {
    Ok(is_wal_database(path)?
        && !(side_file(path, "-wal").is_file() && side_file(path, "-shm").is_file()))
}

/// Whether `path` is a WAL-mode database (header bytes 18 and 19 are 2).
/// Reads the 20-byte start of the header only.
fn is_wal_database(path: &Path) -> Result<bool, DbProblem> {
    let mut header = Vec::with_capacity(20);
    std::fs::File::open(path)
        .and_then(|file| file.take(20).read_to_end(&mut header))
        .map_err(|_| DbProblem::CannotOpen)?;
    if header.len() < 20 || &header[..16] != b"SQLite format 3\0" {
        // Empty (SQLite reads it as an empty database) or not SQLite: no
        // side file is made; a file that is not a database fails to open.
        return Ok(false);
    }
    Ok(header[18] == 2 || header[19] == 2)
}

/// The database opened read-only, unless that would create a file.
/// Whether OpenCode runs is not asked here: `doctor` asks it in
/// [`inspect`], everything else uses [`open_while_running`].
pub(crate) fn open(path: &Path) -> Result<Opened, DbProblem> {
    // The real file: a symbolic link (to the file or a parent folder) is
    // resolved once, and the side-file check and the open use the result.
    // A dangling link is no database.
    let path = match std::fs::canonicalize(path) {
        Ok(resolved) => resolved,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Opened::Missing),
        Err(_) => return Err(DbProblem::CannotOpen),
    };
    match std::fs::metadata(&path) {
        Ok(meta) if meta.is_file() => {}
        Ok(_) => return Err(DbProblem::CannotOpen),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Opened::Missing),
        Err(_) => return Err(DbProblem::CannotOpen),
    }
    if opening_would_create_files(&path)? {
        return Ok(Opened::NotNow);
    }
    let conn = Connection::open_with_flags(
        &path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(problem)?;
    conn.busy_timeout(BUSY_TIMEOUT).map_err(problem)?;
    Ok(Opened::Open(conn))
}

/// Whether the database may be opened: an `opencode` process runs, or the
/// process table could not be read.
fn opencode_may_be_running(processes: &OpencodeProcesses) -> bool {
    match processes {
        OpencodeProcesses::Unavailable => true,
        OpencodeProcesses::Live(starts) => !starts.is_empty(),
    }
}

/// Whether an `opencode` process may be running now (see
/// [`open_while_running`]), for `doctor`.
pub(crate) fn may_be_running_now() -> bool {
    opencode_may_be_running(&current_processes())
}

/// [`open`], only while an `opencode` process runs. With none, the
/// database is not opened at all.
pub(crate) fn open_while_running(
    path: &Path,
    processes: &OpencodeProcesses,
) -> Result<Opened, DbProblem> {
    if !opencode_may_be_running(processes) {
        return Ok(match std::fs::metadata(path) {
            Ok(_) => Opened::NotNow,
            Err(_) => Opened::Missing,
        });
    }
    open(path)
}

fn columns(conn: &Connection, table: &str) -> Result<Vec<String>, DbProblem> {
    let mut stmt = conn
        .prepare(&format!("PRAGMA table_info(\"{table}\")"))
        .map_err(problem)?;
    let names = stmt
        .query_map([], |row| row.get::<_, String>(1))
        .map_err(problem)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(problem)?;
    Ok(names)
}

/// The layout of an open database.
pub(crate) fn layout(conn: &Connection) -> Result<Layout, DbProblem> {
    let sessions = columns(conn, "session_v2")?;
    if sessions.is_empty() {
        return Ok(Layout::Other);
    }
    let messages = columns(conn, "session_message")?;
    let has_all = |have: &[String], need: &[&str]| need.iter().all(|c| have.iter().any(|h| h == c));
    if !(has_all(&sessions, &SESSION_COLUMNS) && has_all(&messages, &MESSAGE_COLUMNS)) {
        return Err(DbProblem::UnknownLayout);
    }
    // The values' types are checked on the rows actually read
    // ([`read_rows`]): an odd archived or old row costs nothing.
    Ok(Layout::V2)
}

/// What `doctor` read from the database.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Inspected {
    Missing,
    /// Not read: opening it would create its WAL side files (OpenCode is
    /// not running).
    NotNow,
    /// The layout, and the OpenCode version of the newest session.
    Read(Layout, Option<String>),
}

/// What `doctor` reads: the layout, and the OpenCode version of the newest
/// session. Never when opening the database would create a file, and a
/// WAL-mode database (OpenCode's own) only while OpenCode may be running
/// (`opencode_running`): with OpenCode closed, side files it left behind
/// would be rewritten (SQLite's first connection rebuilds the `-shm`
/// index), a change in OpenCode's folder. A database in another journal
/// mode is read either way: reading it writes nothing.
pub(crate) fn inspect(path: &Path, opencode_running: bool) -> Result<Inspected, DbProblem> {
    if !opencode_running {
        match std::fs::canonicalize(path) {
            Ok(resolved) if resolved.is_file() && is_wal_database(&resolved)? => {
                return Ok(Inspected::NotNow)
            }
            _ => {}
        }
    }
    let conn = match open(path)? {
        Opened::Missing => return Ok(Inspected::Missing),
        Opened::NotNow => return Ok(Inspected::NotNow),
        Opened::Open(conn) => conn,
    };
    let layout = layout(&conn)?;
    if layout == Layout::V2 {
        // The rows a detection pass would read now: a value of another
        // type there is an unknown layout, for `doctor` as for `list`.
        let now = chrono::Utc::now().timestamp_millis();
        read_rows(&conn, now.saturating_sub(IDLE_FRESHNESS_MS))?;
    }
    let version = match layout {
        Layout::V2 => conn
            .query_row(
                "SELECT CASE WHEN typeof(version) = 'text' THEN version END FROM session_v2 \
                 ORDER BY time_updated DESC, id DESC LIMIT 1",
                [],
                |row| row.get::<_, Option<String>>(0),
            )
            .optional()
            .map_err(problem)?
            .flatten(),
        Layout::Other => None,
    };
    Ok(Inspected::Read(layout, version))
}

/// Live `opencode` processes: their start times (ms; `None` when unknown),
/// or no usable evidence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum OpencodeProcesses {
    /// Listing failed, or a candidate could not be attributed: claims are
    /// trusted and idle sessions are listed by their freshness alone.
    Unavailable,
    Live(Vec<Option<i64>>),
}

/// Source of process evidence. Injected so tests never read the real table.
pub(crate) trait OpencodeProcessProbe: Send {
    fn scan(&mut self) -> OpencodeProcesses;
}

/// Process names that may be OpenCode and need argv to decide. OpenCode 2
/// ships a compiled binary named `opencode`; the npm package starts it
/// through a Node shim. The `@opencode/cli` 2.6 npm package installs the
/// binary itself as `bin/opencode.exe` on every platform, so its background
/// service runs as `opencode.exe serve --service`.
fn is_opencode_candidate_name(name: &str) -> bool {
    is_opencode_binary_name(name) || matches!(name, "node" | "bun")
}

fn is_opencode_binary_name(name: &str) -> bool {
    name == "opencode" || name == "opencode.exe" || name.starts_with("opencode-")
}

fn is_opencode_arg(arg: &str) -> bool {
    is_opencode_binary_name(super::pi_liveness::basename(arg))
}

/// One process row, in the Pi probe's terms: an OpenCode process is a
/// `Pi { cwd: Some("") }` row (the cwd plays no part here).
fn classify_opencode_process(row: &PiProcessRow<'_>) -> PiProcessClass {
    if !is_opencode_candidate_name(row.name) {
        return PiProcessClass::NotPi;
    }
    let is_opencode = is_opencode_binary_name(row.name)
        || row.argv.first().is_some_and(|arg| is_opencode_arg(arg))
        || row.argv.get(1).is_some_and(|arg| is_opencode_arg(arg));
    if is_opencode {
        return PiProcessClass::Pi {
            cwd: Some(String::new()),
            started_ms: row.started_ms,
        };
    }
    if row.argv.is_empty() && row.same_user {
        return PiProcessClass::Unknown;
    }
    PiProcessClass::NotPi
}

fn processes_from_evidence(evidence: PiProcessEvidence) -> OpencodeProcesses {
    match evidence {
        PiProcessEvidence::Unavailable => OpencodeProcesses::Unavailable,
        PiProcessEvidence::Live(map) => {
            OpencodeProcesses::Live(map.into_values().flatten().collect())
        }
    }
}

#[cfg(test)]
thread_local! {
    static TEST_PROCESSES: std::cell::RefCell<Option<OpencodeProcesses>> =
        const { std::cell::RefCell::new(None) };
}

/// Tests: the process evidence set on this thread by
/// [`test_support::with_processes`].
#[cfg(test)]
fn test_processes() -> Option<OpencodeProcesses> {
    TEST_PROCESSES.with(|t| t.borrow().clone())
}

#[cfg(not(test))]
fn test_processes() -> Option<OpencodeProcesses> {
    None
}

/// sysinfo-backed probe (the Pi probe's scan with OpenCode's names).
pub(crate) struct SysinfoOpencodeProbe {
    system: sysinfo::System,
}

impl SysinfoOpencodeProbe {
    pub(crate) fn new() -> Self {
        Self {
            system: sysinfo::System::new(),
        }
    }
}

impl OpencodeProcessProbe for SysinfoOpencodeProbe {
    fn scan(&mut self) -> OpencodeProcesses {
        if let Some(processes) = test_processes() {
            return processes;
        }
        processes_from_evidence(super::pi_liveness::scan_processes(
            &mut self.system,
            is_opencode_candidate_name,
            classify_opencode_process,
        ))
    }
}

/// The `opencode` processes now, for the readers outside the poll (`view`,
/// references, the index sweep). One scan is reused for a moment, so a
/// sweep over many sessions scans once.
pub(crate) fn current_processes() -> OpencodeProcesses {
    if let Some(processes) = test_processes() {
        return processes;
    }
    scan_now()
}

#[cfg(not(test))]
fn scan_now() -> OpencodeProcesses {
    use std::sync::Mutex;
    use std::time::Instant;
    static LAST: Mutex<Option<(Instant, OpencodeProcesses)>> = Mutex::new(None);
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((at, processes)) = last.as_ref() {
        if at.elapsed() < PROCESS_SCAN_TTL {
            return processes.clone();
        }
    }
    let processes = SysinfoOpencodeProbe::new().scan();
    *last = Some((Instant::now(), processes.clone()));
    processes
}

/// Tests read no real process table: no `opencode` runs unless a test says
/// so.
#[cfg(test)]
fn scan_now() -> OpencodeProcesses {
    OpencodeProcesses::Live(Vec::new())
}

/// Whether a claim (a turn in flight) still has an OpenCode to run it: a
/// process that ran when the session was last written. A process started
/// later is a new OpenCode (or a reused pid) and cannot be the writer.
fn claim_is_live(last_write_ms: i64, processes: &OpencodeProcesses) -> bool {
    match processes {
        OpencodeProcesses::Unavailable => true,
        OpencodeProcesses::Live(starts) => starts.iter().any(|start| {
            start.is_none_or(|start| start <= last_write_ms.saturating_add(PROCESS_GRACE_MS))
        }),
    }
}

/// One `session_v2` row and the time of its last message.
struct Row {
    id: String,
    parent_id: Option<String>,
    directory: String,
    title: Option<String>,
    time_created: i64,
    time_updated: i64,
    time_idle: Option<i64>,
    idle_outcome: Option<String>,
    time_suspended: Option<i64>,
    last_message_ms: Option<i64>,
}

impl Row {
    fn last_write_ms(&self) -> i64 {
        [
            Some(self.time_updated),
            self.time_idle,
            self.time_suspended,
            self.last_message_ms,
        ]
        .into_iter()
        .flatten()
        .max()
        .unwrap_or(self.time_created)
    }
}

fn read_rows(conn: &Connection, since_ms: i64) -> Result<Vec<Row>, DbProblem> {
    let mut stmt = conn
        .prepare(
            "SELECT s.id, s.parent_id, s.directory, s.title, s.time_created, s.time_updated, \
                    s.time_idle, s.idle_outcome, s.time_suspended, \
                    (SELECT max(m.time_updated) FROM session_message m WHERE m.session_id = s.id) \
             FROM session_v2 s \
             WHERE s.time_archived IS NULL \
               AND (s.time_suspended IS NOT NULL OR s.time_updated >= ?1 OR s.time_idle >= ?1 \
                    OR s.id IN (SELECT session_id FROM session_message WHERE time_created >= ?1)) \
             ORDER BY s.time_updated DESC, s.id \
             LIMIT ?2",
        )
        .map_err(problem)?;
    let rows = stmt
        .query_map(rusqlite::params![since_ms, MAX_SESSIONS as i64], |row| {
            Ok(Row {
                id: row.get(0)?,
                parent_id: row.get(1)?,
                directory: row.get(2)?,
                title: row.get(3)?,
                time_created: row.get(4)?,
                time_updated: row.get(5)?,
                time_idle: row.get(6)?,
                idle_outcome: row.get(7)?,
                time_suspended: row.get(8)?,
                last_message_ms: row.get(9)?,
            })
        })
        .map_err(problem)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(problem)?;
    Ok(rows)
}

/// The last write to the child sessions of `id` (one level), or `None`.
/// A parent waiting for a subagent is not written while the child works.
fn children_last_write(conn: &Connection, id: &str) -> Result<Option<i64>, DbProblem> {
    conn.query_row(
        "SELECT max(t) FROM ( \
           SELECT max(c.time_updated, coalesce(c.time_idle, 0), coalesce(c.time_suspended, 0)) AS t \
             FROM session_v2 c WHERE c.parent_id = ?1 \
           UNION ALL \
           SELECT max(m.time_updated) FROM session_message m \
             WHERE m.session_id IN (SELECT c.id FROM session_v2 c WHERE c.parent_id = ?1))",
        [id],
        |row| row.get::<_, Option<i64>>(0),
    )
    .map_err(problem)
}

/// The text of the newest user or assistant message that has some, cut
/// short. Shown on the card only; never stored. SQLite extracts the text
/// from each message's JSON, newest first, and stops at the first that has
/// some: no message body is copied out of SQLite. A message of another
/// shape has no text: every JSON function is reached through a `CASE`
/// that has checked the value's type first (SQLite evaluates `CASE` in
/// order, but not the terms of an `AND`), so none can fail on it.
fn latest_text(conn: &Connection, id: &str) -> Result<String, DbProblem> {
    let text = conn
        .query_row(
            "SELECT t FROM ( \
               SELECT CASE WHEN NOT json_valid(m.data) THEN NULL \
                 WHEN m.type = 'user' THEN \
                   CASE WHEN json_type(m.data, '$.text') = 'text' \
                     THEN substr(trim(json_extract(m.data, '$.text')), 1, ?2) END \
                 WHEN json_type(m.data, '$.content') = 'array' THEN \
                   (SELECT x FROM ( \
                      SELECT p.key AS k, \
                        CASE WHEN p.type = 'object' THEN \
                          CASE WHEN json_type(p.value, '$.type') = 'text' \
                            AND json_type(p.value, '$.text') = 'text' \
                            AND json_extract(p.value, '$.type') = 'text' \
                            THEN substr(trim(json_extract(p.value, '$.text')), 1, ?2) END \
                        END AS x \
                      FROM json_each(m.data, '$.content') p) \
                    WHERE x IS NOT NULL AND x <> '' ORDER BY k DESC LIMIT 1) \
                 END AS t \
               FROM session_message m \
               WHERE m.session_id = ?1 AND m.type IN ('user', 'assistant') \
               ORDER BY m.seq DESC LIMIT ?3) \
             WHERE t IS NOT NULL AND t <> '' LIMIT 1",
            rusqlite::params![id, (MAX_LATEST_CHARS * 4) as i64, LATEST_TEXT_MESSAGES],
            |row| row.get::<_, Option<String>>(0),
        )
        .optional()
        .map_err(problem)?
        .flatten();
    Ok(text
        .map(|t| super::sanitize::truncate_chars(t.trim(), MAX_LATEST_CHARS))
        .unwrap_or_default())
}

fn timestamp(ms: i64) -> String {
    chrono::DateTime::from_timestamp_millis(ms)
        .map(|t| t.to_rfc3339())
        .unwrap_or_default()
}

/// One detection pass over the database at `db`, at `now_ms`, with
/// `processes` as the process evidence. With no `opencode` process the
/// database is not opened and no session is listed. No database, a
/// database OpenCode does not have open (WAL side files missing), or an
/// OpenCode 1 database: no sessions.
pub(crate) fn detect_in(
    db: &Path,
    processes: &OpencodeProcesses,
    now_ms: i64,
) -> Result<Vec<DetectedSession>, DbProblem> {
    let conn = match open_while_running(db, processes)? {
        Opened::Missing | Opened::NotNow => return Ok(Vec::new()),
        Opened::Open(conn) => conn,
    };
    if layout(&conn)? == Layout::Other {
        return Ok(Vec::new());
    }
    let since = now_ms.saturating_sub(IDLE_FRESHNESS_MS);
    let mut sessions = Vec::new();
    for row in read_rows(&conn, since)? {
        let mut last_write = row.last_write_ms();
        let (status, uncertain) = match (&row.time_suspended, row.idle_outcome.as_deref()) {
            (Some(_), _) => {
                if let Some(child) = children_last_write(&conn, &row.id)? {
                    last_write = last_write.max(child);
                }
                if !claim_is_live(last_write, processes) {
                    // A turn whose OpenCode is gone: not listed (killed, or
                    // a new OpenCode that has not resumed it yet).
                    continue;
                }
                if now_ms.saturating_sub(last_write) > STALE_CLAIM_MS {
                    (SessionStatus::Working, Some(STALE_CLAIM_REASON.to_string()))
                } else {
                    (SessionStatus::Working, None)
                }
            }
            (None, _) if last_write < since => continue,
            (None, None) => (SessionStatus::WaitingForInput, None),
            (None, Some(outcome)) if KNOWN_OUTCOMES.contains(&outcome) => {
                (SessionStatus::WaitingForInput, None)
            }
            (None, Some(_)) => (
                SessionStatus::Connecting,
                Some("a status OpenCode reported that c9watch does not know".to_string()),
            ),
        };
        let title = row.title.clone().unwrap_or_default();
        let mut detected = DetectedSession::read_only(
            SessionProvider::Opencode,
            SessionSurface::Unknown,
            PathBuf::from(&row.directory),
            row.id.clone(),
            title.clone(),
        );
        detected.official_name = Some(title);
        detected.started_at_ms = Some(row.time_created);
        detected.agent_kind = if row.parent_id.is_some() {
            AgentKind::Subagent
        } else {
            AgentKind::Root
        };
        detected.parent_thread_id = row.parent_id.clone();
        detected.opencode_summary = Some(OpenCodeSummary {
            modified: timestamp(last_write),
            status,
            // A message c9watch cannot take text from costs only the
            // card's text, never the read; a lock still fails it.
            diagnostic: match latest_text(&conn, &row.id) {
                Ok(text) => text,
                Err(DbProblem::Locked) => return Err(DbProblem::Locked),
                Err(_) => String::new(),
            },
            uncertain,
            stale: false,
        });
        sessions.push(detected);
    }
    Ok(sessions)
}

/// Sessions with a turn in flight that OpenCode's service lists as waiting
/// for a permission reply or a question answer: NeedsAttention. The service
/// is asked only about directories with a turn in flight.
fn mark_waiting(
    mut sessions: Vec<DetectedSession>,
    waits: &mut dyn super::opencode_service::OpencodeWaitProbe,
) -> Vec<DetectedSession> {
    let in_flight = |s: &DetectedSession| {
        s.opencode_summary
            .as_ref()
            .is_some_and(|summary| summary.status == SessionStatus::Working)
    };
    let directories: std::collections::BTreeSet<String> = sessions
        .iter()
        .filter(|s| in_flight(s))
        .map(|s| s.project_path.to_string_lossy().into_owned())
        .collect();
    if directories.is_empty() {
        return sessions;
    }
    let pending = waits.pending(&directories);
    for session in sessions.iter_mut() {
        if !in_flight(session)
            || !session
                .session_id
                .as_ref()
                .is_some_and(|id| pending.contains(id))
        {
            continue;
        }
        if let Some(summary) = &mut session.opencode_summary {
            summary.status = SessionStatus::NeedsAttention;
            // OpenCode itself says the prompt is open: no longer a guess
            // from a quiet turn.
            summary.uncertain = None;
        }
    }
    sessions
}

/// The database of the user home `home` (`$XDG_DATA_HOME` from the
/// environment), and as shown to the user.
pub(crate) fn database_path(home: &Path) -> (PathBuf, String) {
    let entry = crate::harness::entry(SessionProvider::Opencode);
    let xdg = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from);
    (
        crate::harness::data_root(entry, home, xdg.as_deref()),
        crate::harness::display_root(entry, home, xdg.as_deref()),
    )
}

/// The database reader with its process probe, kept across polls (one per
/// process, in `owners::ProviderSourceOwners`).
pub(crate) struct OpencodeDbSource {
    db: PathBuf,
    shown_root: String,
    probe: Box<dyn OpencodeProcessProbe>,
    /// Which sessions in flight wait for the user (OpenCode's service).
    waits: Box<dyn super::opencode_service::OpencodeWaitProbe>,
    last_error: Option<String>,
    /// The app's poll: the sessions of the last pass that read the
    /// database, and the failed passes since.
    last_good: Vec<DetectedSession>,
    failed_polls: u32,
    /// Tests: the clock of every pass.
    now_ms: Option<i64>,
}

impl OpencodeDbSource {
    /// The user's database (`$XDG_DATA_HOME` or `~/.local/share`), with the
    /// sysinfo process probe.
    pub(crate) fn new() -> Result<Self, super::source::SessionDetectorError> {
        let home =
            dirs::home_dir().ok_or(super::source::SessionDetectorError::HomeDirectoryNotFound)?;
        let (db, shown) = database_path(&home);
        Ok(Self::at(db, shown, Box::new(SysinfoOpencodeProbe::new()))
            .with_waits(Box::new(super::opencode_service::ServiceWaits::new(&home))))
    }

    pub(crate) fn at(
        db: PathBuf,
        shown_root: String,
        probe: Box<dyn OpencodeProcessProbe>,
    ) -> Self {
        Self {
            db,
            shown_root,
            probe,
            waits: Box::new(super::opencode_service::NoWaits),
            last_error: None,
            last_good: Vec::new(),
            failed_polls: 0,
            now_ms: None,
        }
    }

    /// Ask `waits` which sessions in flight wait for the user. Without
    /// it (the default of [`Self::at`]) none do.
    pub(crate) fn with_waits(
        mut self,
        waits: Box<dyn super::opencode_service::OpencodeWaitProbe>,
    ) -> Self {
        self.waits = waits;
        self
    }

    /// Tests: run every pass at `now_ms` instead of the real clock.
    #[cfg(test)]
    pub(crate) fn with_clock(mut self, now_ms: i64) -> Self {
        self.now_ms = Some(now_ms);
        self
    }

    fn now(&self) -> i64 {
        self.now_ms
            .unwrap_or_else(|| chrono::Utc::now().timestamp_millis())
    }

    /// One pass now (`list`, `status`, `watch`). The error is the reason,
    /// marked with [`ERROR_MARKER`]: no session is shown with a status.
    pub(crate) fn detect(&mut self) -> Result<Vec<DetectedSession>, String> {
        let now = self.now();
        self.detect_at(now)
    }

    pub(crate) fn detect_at(&mut self, now_ms: i64) -> Result<Vec<DetectedSession>, String> {
        let processes = self.probe.scan();
        let result = detect_in(&self.db, &processes, now_ms)
            .map(|sessions| mark_waiting(sessions, self.waits.as_mut()))
            .map_err(|p| p.error(&self.shown_root));
        self.last_error = result.as_ref().err().cloned();
        result
    }

    /// One pass of the app's poll. A pass that cannot read the database
    /// keeps the last cards, marked stale, as a failed read (the error is
    /// [`Self::last_error`]); after [`UNCERTAIN_AFTER_FAILED_POLLS`] such
    /// passes their status is uncertain (roadmap M2), so a card never
    /// vanishes or keeps a confident status over a lock.
    pub(crate) fn poll(&mut self) -> Vec<DetectedSession> {
        let now = self.now();
        match self.detect_at(now) {
            Ok(sessions) => {
                self.failed_polls = 0;
                self.last_good = sessions.clone();
                sessions
            }
            Err(_) => {
                self.failed_polls = self.failed_polls.saturating_add(1);
                let uncertain = self.failed_polls >= UNCERTAIN_AFTER_FAILED_POLLS;
                self.last_good
                    .iter()
                    .cloned()
                    .map(|mut session| {
                        if let Some(summary) = &mut session.opencode_summary {
                            summary.stale = true;
                            if uncertain {
                                summary.uncertain = Some(UNREADABLE_POLLS_REASON.to_string());
                            }
                        }
                        session
                    })
                    .collect()
            }
        }
    }

    /// Why the last pass could not read the database.
    pub(crate) fn last_error(&self) -> Option<String> {
        self.last_error.clone()
    }
}

/// Whether the session `id` is in the database at `db` (the local index's
/// gone sweep). Anything that cannot be read, or a database not read now
/// (no `opencode` process), is `Unknown`.
pub(crate) fn session_presence(
    db: &Path,
    id: &str,
    processes: &OpencodeProcesses,
) -> crate::session::local_index::SourceState {
    use crate::session::local_index::SourceState;
    let conn = match open_while_running(db, processes) {
        Ok(Opened::Open(conn)) => conn,
        Ok(Opened::Missing) => return SourceState::Missing,
        Ok(Opened::NotNow) | Err(_) => return SourceState::Unknown,
    };
    if layout(&conn) != Ok(Layout::V2) {
        return SourceState::Unknown;
    }
    match conn
        .query_row("SELECT 1 FROM session_v2 WHERE id = ?1", [id], |_| Ok(()))
        .optional()
    {
        Ok(Some(())) => SourceState::Present,
        Ok(None) => SourceState::Missing,
        Err(_) => SourceState::Unknown,
    }
}

/// Session ids in the database that start with `prefix` (resolving a
/// session reference). Archived sessions are left out. The error is why
/// the database was not read (the reason, unmarked).
pub(crate) fn session_ids_with_prefix(
    db: &Path,
    shown_root: &str,
    prefix: &str,
    processes: &OpencodeProcesses,
) -> Result<Vec<String>, String> {
    let conn = match open_while_running(db, processes).map_err(|p| p.reason(shown_root))? {
        Opened::Missing => return Ok(Vec::new()),
        // Not running is the normal state, not a read failure: a reference
        // that matches nothing says nothing about OpenCode then.
        Opened::NotNow => return Ok(Vec::new()),
        Opened::Open(conn) => conn,
    };
    if layout(&conn).map_err(|p| p.reason(shown_root))? != Layout::V2 {
        return Ok(Vec::new());
    }
    let mut stmt = conn
        .prepare(
            "SELECT id FROM session_v2 WHERE time_archived IS NULL AND substr(id, 1, ?2) = ?1 \
             ORDER BY id LIMIT 64",
        )
        .map_err(|e| problem(e).reason(shown_root))?;
    let ids = stmt
        .query_map(
            rusqlite::params![prefix, prefix.chars().count() as i64],
            |row| row.get::<_, String>(0),
        )
        .map_err(|e| problem(e).reason(shown_root))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| problem(e).reason(shown_root))?;
    Ok(ids)
}

/// The conversation of `id`: user text, assistant text and reasoning, and
/// with `include_tools` each tool call and its result.
pub(crate) fn conversation(
    db: &Path,
    shown: &str,
    id: &str,
    include_tools: bool,
    processes: &OpencodeProcesses,
) -> Result<Conversation, String> {
    let conn = match open_while_running(db, processes).map_err(|p| p.reason(shown))? {
        Opened::Missing => return Err("OpenCode has no database to read".to_string()),
        Opened::NotNow => return Err(not_now_reason(shown)),
        Opened::Open(conn) => conn,
    };
    if layout(&conn).map_err(|p| p.reason(shown))? != Layout::V2 {
        return Err("The OpenCode database holds no OpenCode 2 sessions".into());
    }
    let exists = conn
        .query_row("SELECT 1 FROM session_v2 WHERE id = ?1", [id], |_| Ok(()))
        .optional()
        .map_err(|e| problem(e).reason(shown))?;
    if exists.is_none() {
        return Err(format!("OpenCode session {id} not found"));
    }
    let mut stmt = conn
        .prepare(
            "SELECT type, time_created, data FROM session_message WHERE session_id = ?1 \
             ORDER BY seq LIMIT ?2",
        )
        .map_err(|e| problem(e).reason(shown))?;
    let rows = stmt
        .query_map(
            rusqlite::params![id, (MAX_CONVERSATION_MESSAGES + 1) as i64],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, String>(2)?,
                ))
            },
        )
        .map_err(|e| problem(e).reason(shown))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| problem(e).reason(shown))?;
    if rows.len() > MAX_CONVERSATION_MESSAGES {
        return Err("OpenCode conversation exceeds 10000 messages".into());
    }
    let mut messages = Vec::new();
    for (kind, created, data) in rows {
        let Ok(data) = serde_json::from_str::<Value>(&data) else {
            continue;
        };
        let time = timestamp(created);
        let mut push = |message_type: MessageType, content: String| {
            if !content.trim().is_empty() {
                messages.push(ConversationMessage::text(
                    time.clone(),
                    message_type,
                    content,
                ));
            }
        };
        match kind.as_str() {
            "user" => push(
                MessageType::User,
                data["text"].as_str().unwrap_or_default().to_string(),
            ),
            "assistant" => {
                for part in data["content"].as_array().into_iter().flatten() {
                    match part["type"].as_str() {
                        Some("text") => push(
                            MessageType::Assistant,
                            part["text"].as_str().unwrap_or_default().to_string(),
                        ),
                        Some("reasoning") => push(
                            MessageType::Thinking,
                            part["text"].as_str().unwrap_or_default().to_string(),
                        ),
                        Some("tool") if include_tools => {
                            let name = part["name"].as_str().unwrap_or("tool");
                            let input = part["state"]
                                .get("input")
                                .map(|v| serde_json::to_string(v).unwrap_or_default())
                                .unwrap_or_default();
                            push(
                                MessageType::ToolUse,
                                super::sanitize::truncate_chars(
                                    &format!("{name} {input}"),
                                    MAX_TOOL_CHARS,
                                ),
                            );
                            let output: String = part["state"]["content"]
                                .as_array()
                                .into_iter()
                                .flatten()
                                .filter_map(|c| c["text"].as_str())
                                .collect::<Vec<_>>()
                                .join("\n");
                            let status = part["state"]["status"].as_str().unwrap_or("pending");
                            let body = if output.is_empty() {
                                format!("({status})")
                            } else {
                                output
                            };
                            push(
                                MessageType::ToolResult,
                                super::sanitize::truncate_chars(
                                    &format!("{name}: {body}"),
                                    MAX_TOOL_CHARS,
                                ),
                            );
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
    Ok(Conversation {
        session_id: id.into(),
        provider: SessionProvider::Opencode,
        messages,
    })
}

#[cfg(test)]
pub(crate) mod test_support {
    use super::*;

    /// A probe that returns fixed evidence.
    pub(crate) struct FixedProcesses(pub OpencodeProcesses);

    impl OpencodeProcessProbe for FixedProcesses {
        fn scan(&mut self) -> OpencodeProcesses {
            self.0.clone()
        }
    }

    /// Run `f` with `processes` as the process evidence of this thread's
    /// readers that do not take a probe (`view`, references, the index
    /// sweep, and the shared owners' sysinfo probe).
    pub(crate) fn with_processes<R>(processes: OpencodeProcesses, f: impl FnOnce() -> R) -> R {
        let _set = set_processes(processes);
        f()
    }

    /// Sets this thread's process evidence until the guard is dropped.
    pub(crate) fn set_processes(processes: OpencodeProcesses) -> ProcessesSet {
        TEST_PROCESSES.with(|t| *t.borrow_mut() = Some(processes));
        ProcessesSet
    }

    pub(crate) struct ProcessesSet;

    impl Drop for ProcessesSet {
        fn drop(&mut self) {
            TEST_PROCESSES.with(|t| *t.borrow_mut() = None);
        }
    }

    /// The OpenCode 2.0.15 DDL of `session_v2` and `session_message`, taken
    /// from the corpus sample (`tests/corpus/opencode/opencode.sql`), with no
    /// rows. Synthetic tests insert their own rows, which are made up.
    pub(crate) fn corpus_ddl() -> String {
        let sql = std::fs::read_to_string(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/corpus/opencode/opencode.sql"),
        )
        .unwrap();
        sql.lines()
            .filter(|line| !line.starts_with("INSERT INTO"))
            .collect::<Vec<_>>()
            .join("\n")
    }
}

#[cfg(test)]
mod tests {
    use super::test_support::*;
    use super::*;
    use crate::session::local_index::SourceState;
    use std::collections::BTreeSet;

    const NOW: i64 = 1_800_000_000_000;
    const SHOWN: &str = "~/.local/share/opencode/opencode.db";

    /// A database with the corpus DDL and made-up rows (synthetic).
    fn synthetic_db(dir: &Path, rows: &str) -> PathBuf {
        let db = dir.join("opencode.db");
        let conn = Connection::open(&db).unwrap();
        conn.execute_batch(&corpus_ddl()).unwrap();
        conn.execute_batch(
            "INSERT INTO project (id, worktree, time_created, time_updated, sandboxes) \
             VALUES ('prj_synthetic', '/tmp/synthetic', 0, 0, '[]');",
        )
        .unwrap();
        conn.execute_batch(rows).unwrap();
        db
    }

    fn session_row(id: &str, parent: Option<&str>, updated: i64, extra: &str) -> String {
        let (cols, vals) = match extra.split_once('=') {
            Some((c, v)) => (format!(", {c}"), format!(", {v}")),
            None => (String::new(), String::new()),
        };
        format!(
            "INSERT INTO session_v2 (id, project_id, parent_id, slug, directory, title, version, \
             time_created, time_updated{cols}) VALUES ('{id}', 'prj_synthetic', {}, 's', \
             '/tmp/synthetic', 'synthetic', '2.0.15', {}, {updated}{vals});",
            parent.map_or("NULL".to_string(), |p| format!("'{p}'")),
            updated - 60_000,
        )
    }

    /// A synthetic message row of session `session` (made-up text).
    fn message_row(id: &str, session: &str, seq: i64, kind: &str, at: i64, data: &str) -> String {
        format!(
            "INSERT INTO session_message (id, session_id, type, seq, time_created, time_updated, data) \
             VALUES ('{id}', '{session}', '{kind}', {seq}, {at}, {at}, '{data}');"
        )
    }

    fn live(start: i64) -> OpencodeProcesses {
        OpencodeProcesses::Live(vec![Some(start)])
    }

    fn found(
        db: &Path,
        processes: &OpencodeProcesses,
        now: i64,
    ) -> Vec<(String, SessionStatus, Option<String>)> {
        let mut got: Vec<_> = detect_in(db, processes, now)
            .unwrap()
            .into_iter()
            .map(|s| {
                let summary = s.opencode_summary.unwrap();
                (s.session_id.unwrap(), summary.status, summary.uncertain)
            })
            .collect();
        got.sort_by(|a, b| a.0.cmp(&b.0));
        got
    }

    fn statuses(db: &Path, processes: &OpencodeProcesses) -> Vec<(String, SessionStatus)> {
        found(db, processes, NOW)
            .into_iter()
            .map(|(id, status, _)| (id, status))
            .collect()
    }

    #[test]
    fn synthetic_claim_is_working_idle_is_waiting_and_old_idle_is_hidden() {
        let tmp = tempfile::tempdir().unwrap();
        let db = synthetic_db(
            tmp.path(),
            &[
                session_row(
                    "ses_busy",
                    None,
                    NOW - 60_000,
                    "time_suspended=1799999930000",
                ),
                session_row("ses_idle", None, NOW - 60_000, "idle_outcome='succeeded'"),
                session_row(
                    "ses_old",
                    None,
                    NOW - 2 * IDLE_FRESHNESS_MS,
                    "idle_outcome='failed'",
                ),
            ]
            .concat(),
        );
        assert_eq!(
            statuses(&db, &live(NOW - 3_600_000)),
            [
                ("ses_busy".to_string(), SessionStatus::Working),
                ("ses_idle".to_string(), SessionStatus::WaitingForInput),
            ]
        );
        // No OpenCode process: nothing is listed.
        assert!(statuses(&db, &OpencodeProcesses::Live(vec![])).is_empty());
        // A process that started after the last write cannot hold the claim.
        assert_eq!(
            statuses(&db, &live(NOW - 1_000)),
            [("ses_idle".to_string(), SessionStatus::WaitingForInput)]
        );
    }

    /// An archived session is never listed, not even with a claim.
    #[test]
    fn an_archived_session_is_not_listed() {
        let tmp = tempfile::tempdir().unwrap();
        let db = synthetic_db(
            tmp.path(),
            &[
                session_row("ses_kept", None, NOW - 60_000, "idle_outcome='succeeded'"),
                session_row("ses_archived", None, NOW - 60_000, "time_archived=1799999950000"),
                session_row(
                    "ses_archived_busy",
                    None,
                    NOW - 60_000,
                    "time_suspended=1799999950000",
                ),
                "UPDATE session_v2 SET time_archived = 1799999950000 WHERE id = 'ses_archived_busy';"
                    .to_string(),
            ]
            .concat(),
        );
        assert_eq!(
            statuses(&db, &live(NOW - 3_600_000)),
            [("ses_kept".to_string(), SessionStatus::WaitingForInput)]
        );
        assert_eq!(
            session_ids_with_prefix(&db, SHOWN, "ses_", &live(NOW - 3_600_000)).unwrap(),
            ["ses_kept"]
        );
    }

    /// Finding 2 of the M8 review: a claim with no write for longer than
    /// [`STALE_CLAIM_MS`] is uncertain, not a confident Working; a write to
    /// a child session (a subagent at work) counts for its parent.
    #[test]
    fn a_claim_with_no_write_for_too_long_is_uncertain() {
        let tmp = tempfile::tempdir().unwrap();
        let claimed_at = NOW - 60 * 60 * 1000;
        let db = synthetic_db(
            tmp.path(),
            &[
                session_row(
                    "ses_quiet",
                    None,
                    claimed_at,
                    &format!("time_suspended={claimed_at}"),
                ),
                session_row(
                    "ses_parent",
                    None,
                    claimed_at,
                    &format!("time_suspended={claimed_at}"),
                ),
                session_row(
                    "ses_child",
                    Some("ses_parent"),
                    claimed_at,
                    &format!("time_suspended={claimed_at}"),
                ),
                message_row(
                    "msg_child",
                    "ses_child",
                    1,
                    "assistant",
                    NOW - 60_000,
                    r#"{"content":[{"type":"text","text":"synthetic"}]}"#,
                ),
            ]
            .concat(),
        );
        let process = live(claimed_at - 1_000);
        // Just inside the bound: Working.
        let inside = found(&db, &process, claimed_at + STALE_CLAIM_MS);
        assert!(
            inside
                .iter()
                .all(|(_, status, uncertain)| *status == SessionStatus::Working
                    && uncertain.is_none())
        );
        // Just past it: uncertain, except the parent whose child wrote.
        let past = found(&db, &process, NOW);
        assert_eq!(
            past,
            [
                ("ses_child".to_string(), SessionStatus::Working, None),
                ("ses_parent".to_string(), SessionStatus::Working, None),
                (
                    "ses_quiet".to_string(),
                    SessionStatus::Working,
                    Some(STALE_CLAIM_REASON.to_string())
                ),
            ]
        );
        let edge = found(&db, &process, claimed_at + STALE_CLAIM_MS + 1);
        assert_eq!(edge[2].2.as_deref(), Some(STALE_CLAIM_REASON));
    }

    #[test]
    fn synthetic_unknown_outcome_is_uncertain() {
        let tmp = tempfile::tempdir().unwrap();
        let db = synthetic_db(
            tmp.path(),
            &session_row(
                "ses_x",
                None,
                NOW - 1_000,
                "idle_outcome='paused-by-future'",
            ),
        );
        let found = detect_in(&db, &live(NOW - 3_600_000), NOW).unwrap();
        let summary = found[0].opencode_summary.as_ref().unwrap();
        assert_eq!(summary.status, SessionStatus::Connecting);
        assert!(summary.uncertain.is_some());
    }

    #[test]
    fn an_unknown_layout_is_reported_while_opencode_runs() {
        let tmp = tempfile::tempdir().unwrap();
        let db = tmp.path().join("opencode.db");
        Connection::open(&db)
            .unwrap()
            .execute_batch("CREATE TABLE session_v2 (id TEXT, directory TEXT); CREATE TABLE session_message (id TEXT);")
            .unwrap();
        assert_eq!(
            detect_in(&db, &live(0), NOW).unwrap_err(),
            DbProblem::UnknownLayout
        );
        // With no OpenCode running the database is not opened at all.
        assert!(detect_in(&db, &OpencodeProcesses::Live(vec![]), NOW)
            .unwrap()
            .is_empty());
        assert_eq!(inspect(&db, true).unwrap_err(), DbProblem::UnknownLayout);
    }

    /// Finding 5 of the M8 review: a value of another type is an unknown
    /// layout for `list` and `doctor` alike, not "could not be opened".
    #[test]
    fn a_column_of_another_type_is_an_unknown_layout() {
        let tmp = tempfile::tempdir().unwrap();
        let db = synthetic_db(
            tmp.path(),
            &session_row("ses_odd", None, NOW - 1_000, "time_suspended='yes'"),
        );
        assert_eq!(
            detect_in(&db, &live(0), NOW).unwrap_err(),
            DbProblem::UnknownLayout
        );
        assert_eq!(inspect(&db, true).unwrap_err(), DbProblem::UnknownLayout);
    }

    #[test]
    fn an_opencode_1_database_and_no_database_list_nothing() {
        let tmp = tempfile::tempdir().unwrap();
        assert!(detect_in(&tmp.path().join("none.db"), &live(0), NOW)
            .unwrap()
            .is_empty());
        let db = tmp.path().join("v1.db");
        Connection::open(&db)
            .unwrap()
            .execute_batch("CREATE TABLE session (id TEXT PRIMARY KEY);")
            .unwrap();
        assert!(detect_in(&db, &live(0), NOW).unwrap().is_empty());
        assert_eq!(
            inspect(&db, true).unwrap(),
            Inspected::Read(Layout::Other, None)
        );
    }

    #[test]
    fn a_locked_database_is_locked_not_empty() {
        let tmp = tempfile::tempdir().unwrap();
        let db = synthetic_db(
            tmp.path(),
            &session_row(
                "ses_busy",
                None,
                NOW - 5_000,
                "time_suspended=1799999990000",
            ),
        );
        let writer = Connection::open(&db).unwrap();
        writer
            .execute_batch("PRAGMA locking_mode = EXCLUSIVE; BEGIN EXCLUSIVE;")
            .unwrap();
        assert_eq!(
            detect_in(&db, &live(NOW - 3_600_000), NOW).unwrap_err(),
            DbProblem::Locked
        );
        let mut source = OpencodeDbSource::at(
            db.clone(),
            SHOWN.into(),
            Box::new(FixedProcesses(live(NOW - 3_600_000))),
        );
        let error = source.detect_at(NOW).unwrap_err();
        assert_eq!(
            error,
            "opencode-db: ~/.local/share/opencode/opencode.db is locked by another program; \
             c9watch reads it again on the next check."
        );
        // `view` and references name the lock too (finding 4).
        let processes = live(NOW - 3_600_000);
        let lock = DbProblem::Locked.reason(SHOWN);
        assert_eq!(
            session_ids_with_prefix(&db, SHOWN, "ses_", &processes).unwrap_err(),
            lock
        );
        assert_eq!(
            conversation(&db, SHOWN, "ses_busy", true, &processes).unwrap_err(),
            lock
        );
        assert_eq!(
            session_presence(&db, "ses_busy", &processes),
            SourceState::Unknown
        );
        drop(writer);
        assert_eq!(statuses(&db, &processes).len(), 1);
    }

    /// Finding 3 of the M8 review: the app's poll keeps the last cards
    /// over a lock, stale, then uncertain; they never vanish.
    #[test]
    fn the_poll_keeps_the_last_cards_while_the_database_is_locked() {
        let tmp = tempfile::tempdir().unwrap();
        let db = synthetic_db(
            tmp.path(),
            &session_row(
                "ses_busy",
                None,
                NOW - 5_000,
                "time_suspended=1799999990000",
            ),
        );
        let mut source = OpencodeDbSource::at(
            db.clone(),
            SHOWN.into(),
            Box::new(FixedProcesses(live(NOW - 3_600_000))),
        )
        .with_clock(NOW);
        let first = source.poll();
        assert_eq!(first.len(), 1);
        assert!(!first[0].opencode_summary.as_ref().unwrap().stale);
        let writer = Connection::open(&db).unwrap();
        writer
            .execute_batch("PRAGMA locking_mode = EXCLUSIVE; BEGIN EXCLUSIVE;")
            .unwrap();
        for poll in 1..=UNCERTAIN_AFTER_FAILED_POLLS {
            let kept = source.poll();
            assert_eq!(kept.len(), 1, "poll {poll}");
            let summary = kept[0].opencode_summary.as_ref().unwrap();
            assert!(summary.stale);
            assert_eq!(summary.status, SessionStatus::Working);
            assert_eq!(
                summary.uncertain.as_deref(),
                (poll >= UNCERTAIN_AFTER_FAILED_POLLS).then_some(UNREADABLE_POLLS_REASON)
            );
            assert!(source.last_error().is_some());
        }
        drop(writer);
        let back = source.poll();
        assert!(!back[0].opencode_summary.as_ref().unwrap().stale);
        assert!(back[0]
            .opencode_summary
            .as_ref()
            .unwrap()
            .uncertain
            .is_none());
        assert!(source.last_error().is_none());
    }

    /// Names, sizes, modification times and bytes of every file in `dir`.
    fn snapshot(dir: &Path) -> Vec<(std::ffi::OsString, u64, std::time::SystemTime, Vec<u8>)> {
        let mut files: Vec<_> = std::fs::read_dir(dir)
            .unwrap()
            .map(|e| {
                let e = e.unwrap();
                let meta = e.metadata().unwrap();
                (
                    e.file_name(),
                    meta.len(),
                    meta.modified().unwrap(),
                    std::fs::read(e.path()).unwrap(),
                )
            })
            .collect();
        files.sort();
        files
    }

    /// A WAL-mode database, as OpenCode keeps it, closed (its side files
    /// removed by the last connection).
    fn wal_db(dir: &Path) -> PathBuf {
        let db = synthetic_db(
            dir,
            &[
                session_row("ses_idle", None, NOW - 60_000, "idle_outcome='succeeded'"),
                message_row(
                    "msg_1",
                    "ses_idle",
                    1,
                    "user",
                    NOW - 60_000,
                    r#"{"text":"synthetic"}"#,
                ),
            ]
            .concat(),
        );
        let conn = Connection::open(&db).unwrap();
        conn.execute_batch("PRAGMA journal_mode = WAL;").unwrap();
        drop(conn);
        assert!(!side_file(&db, "-wal").exists());
        assert!(!side_file(&db, "-shm").exists());
        db
    }

    /// Every reader of the database, with `processes`.
    fn read_everything(db: &Path, processes: &OpencodeProcesses) {
        let _ = detect_in(db, processes, NOW);
        let _ = conversation(db, SHOWN, "ses_idle", true, processes);
        let _ = session_ids_with_prefix(db, SHOWN, "ses_", processes);
        let _ = session_presence(db, "ses_idle", processes);
        let _ = inspect(db, true);
    }

    /// Finding 1 of the M8 review: with no OpenCode running, a WAL
    /// database is not touched: no file is created and nothing changes.
    #[test]
    fn with_no_opencode_running_a_wal_database_is_left_byte_for_byte() {
        let tmp = tempfile::tempdir().unwrap();
        let db = wal_db(tmp.path());
        let before = snapshot(tmp.path());
        std::thread::sleep(Duration::from_millis(20));
        read_everything(&db, &OpencodeProcesses::Live(vec![]));
        // A process that is not OpenCode's writer (side files missing): the
        // database is not opened either.
        read_everything(&db, &live(0));
        read_everything(&db, &OpencodeProcesses::Unavailable);
        assert_eq!(snapshot(tmp.path()), before);
        assert_eq!(inspect(&db, true).unwrap(), Inspected::NotNow);
        assert_eq!(
            conversation(
                &db,
                SHOWN,
                "ses_idle",
                true,
                &OpencodeProcesses::Live(vec![])
            )
            .unwrap_err(),
            not_now_reason(SHOWN)
        );
        assert_eq!(
            session_presence(&db, "ses_idle", &OpencodeProcesses::Live(vec![])),
            SourceState::Unknown
        );
    }

    /// Finding 1: while OpenCode has the WAL database open (its side files
    /// exist), reading creates no file and leaves the database and its
    /// `-wal` file unchanged.
    #[test]
    fn with_opencode_running_a_wal_database_gets_no_new_file() {
        let tmp = tempfile::tempdir().unwrap();
        let db = wal_db(tmp.path());
        // OpenCode's connection: it keeps the side files while open.
        let opencode = Connection::open(&db).unwrap();
        opencode
            .execute_batch(&message_row(
                "msg_2",
                "ses_idle",
                2,
                "assistant",
                NOW - 30_000,
                r#"{"content":[{"type":"text","text":"synthetic reply"}]}"#,
            ))
            .unwrap();
        let names = |dir: &Path| {
            let mut n: Vec<_> = std::fs::read_dir(dir)
                .unwrap()
                .map(|e| e.unwrap().file_name())
                .collect();
            n.sort();
            n
        };
        let listed = names(tmp.path());
        let main = std::fs::read(&db).unwrap();
        let wal = std::fs::read(side_file(&db, "-wal")).unwrap();
        let processes = live(NOW - 3_600_000);
        assert_eq!(statuses(&db, &processes).len(), 1);
        let latest = detect_in(&db, &processes, NOW).unwrap()[0]
            .opencode_summary
            .clone()
            .unwrap()
            .diagnostic;
        assert_eq!(latest, "synthetic reply");
        conversation(&db, SHOWN, "ses_idle", true, &processes).unwrap();
        assert_eq!(
            session_ids_with_prefix(&db, SHOWN, "ses_i", &processes).unwrap(),
            ["ses_idle"]
        );
        assert_eq!(
            session_presence(&db, "ses_idle", &processes),
            SourceState::Present
        );
        assert!(matches!(
            inspect(&db, true).unwrap(),
            Inspected::Read(Layout::V2, _)
        ));
        assert_eq!(names(tmp.path()), listed);
        assert_eq!(std::fs::read(&db).unwrap(), main);
        assert_eq!(std::fs::read(side_file(&db, "-wal")).unwrap(), wal);
        drop(opencode);
    }

    #[test]
    fn reading_a_rollback_journal_database_writes_nothing() {
        let tmp = tempfile::tempdir().unwrap();
        let db = synthetic_db(
            tmp.path(),
            &session_row("ses_idle", None, NOW - 60_000, "idle_outcome='succeeded'"),
        );
        let before = snapshot(tmp.path());
        let processes = live(NOW - 3_600_000);
        assert_eq!(statuses(&db, &processes).len(), 1);
        conversation(&db, SHOWN, "ses_idle", true, &processes).unwrap();
        assert_eq!(
            session_ids_with_prefix(&db, SHOWN, "ses_i", &processes).unwrap(),
            ["ses_idle"]
        );
        inspect(&db, true).unwrap();
        assert_eq!(snapshot(tmp.path()), before);
    }

    /// The card's latest text: the newest message with text, user or
    /// assistant; messages without text are passed over.
    #[test]
    fn the_latest_text_is_the_newest_message_with_text() {
        let tmp = tempfile::tempdir().unwrap();
        let big = "x".repeat(1_000_000);
        let db = synthetic_db(
            tmp.path(),
            &[
                session_row("ses_idle", None, NOW - 60_000, "idle_outcome='succeeded'"),
                message_row("m1", "ses_idle", 1, "user", NOW - 60_000, r#"{"text":"first ask"}"#),
                message_row(
                    "m2",
                    "ses_idle",
                    2,
                    "assistant",
                    NOW - 50_000,
                    &format!(
                        r#"{{"content":[{{"type":"text","text":"older reply"}},{{"type":"tool","state":{{"content":[{{"type":"text","text":"{big}"}}]}}}},{{"type":"text","text":"  newest reply  "}}]}}"#
                    ),
                ),
                message_row(
                    "m3",
                    "ses_idle",
                    3,
                    "assistant",
                    NOW - 40_000,
                    r#"{"content":[{"type":"reasoning","text":"thinking"}]}"#,
                ),
                message_row("m4", "ses_idle", 4, "assistant", NOW - 30_000, "not json"),
            ]
            .concat(),
        );
        let conn = Connection::open(&db).unwrap();
        assert_eq!(latest_text(&conn, "ses_idle").unwrap(), "newest reply");
        assert_eq!(latest_text(&conn, "ses_none").unwrap(), "");
    }

    /// Finding 6 of the M8 review: the index sweep decides nothing when the
    /// database cannot be opened, or is not read now.
    #[test]
    fn presence_of_a_session_in_the_database() {
        let tmp = tempfile::tempdir().unwrap();
        let db = synthetic_db(
            tmp.path(),
            &session_row("ses_here", None, NOW, "idle_outcome='succeeded'"),
        );
        let running = live(0);
        assert_eq!(
            session_presence(&db, "ses_here", &running),
            SourceState::Present
        );
        assert_eq!(
            session_presence(&db, "ses_gone", &running),
            SourceState::Missing
        );
        assert_eq!(
            session_presence(&tmp.path().join("missing.db"), "ses_here", &running),
            SourceState::Missing
        );
        std::fs::write(tmp.path().join("garbage.db"), b"not a database at all").unwrap();
        assert_eq!(
            session_presence(&tmp.path().join("garbage.db"), "ses_here", &running),
            SourceState::Unknown
        );
        let folder = tmp.path().join("folder.db");
        std::fs::create_dir(&folder).unwrap();
        assert_eq!(
            session_presence(&folder, "ses_here", &running),
            SourceState::Unknown
        );
        assert_eq!(
            session_presence(&db, "ses_here", &OpencodeProcesses::Live(vec![])),
            SourceState::Unknown
        );
    }

    /// Pass-2 review, finding 1: a message of any valid JSON shape never
    /// fails the read; a session whose messages have no text just has
    /// none, and the other sessions keep theirs.
    #[test]
    fn a_message_of_any_shape_never_fails_the_read() {
        let shapes = [
            ("string", r#"{"content":"a string"}"#),
            ("object", r#"{"content":{"type":"text","text":"hi"}}"#),
            ("strings", r#"{"content":["a","b"]}"#),
            (
                "mixed",
                r#"{"content":["a",1,null,[2],{"type":"text"},{"type":"text","text":3},{"type":5,"text":"x"},{"text":"no type"}]}"#,
            ),
            ("null", r#"{"content":null}"#),
            ("number", r#"{"content":7}"#),
            (
                "nested",
                r#"{"content":[[[{"type":"text","text":"deep"}]]],"x":{"y":{"z":[1,{"a":[]}]}}}"#,
            ),
            ("missing", r#"{"other":true}"#),
            ("top-level array", r#"[1,2,3]"#),
            ("top-level string", r#""just a string""#),
            ("user object text", r#"{"text":{"not":"a string"}}"#),
        ];
        let tmp = tempfile::tempdir().unwrap();
        let mut rows = vec![
            session_row("ses_good", None, NOW - 60_000, "idle_outcome='succeeded'"),
            message_row(
                "m_good",
                "ses_good",
                1,
                "assistant",
                NOW - 60_000,
                r#"{"content":[{"type":"text","text":"fine"}]}"#,
            ),
        ];
        for (i, (_, data)) in shapes.iter().enumerate() {
            let id = format!("ses_odd{i}");
            rows.push(session_row(
                &id,
                None,
                NOW - 60_000,
                "idle_outcome='succeeded'",
            ));
            let kind = if data.contains("user object") || data.contains("\"text\":{") {
                "user"
            } else {
                "assistant"
            };
            rows.push(message_row(
                &format!("m_odd{i}"),
                &id,
                1,
                kind,
                NOW - 60_000,
                data,
            ));
        }
        let db = synthetic_db(tmp.path(), &rows.concat());
        let found = detect_in(&db, &live(NOW - 3_600_000), NOW).unwrap();
        assert_eq!(found.len(), shapes.len() + 1);
        for session in &found {
            let id = session.session_id.as_deref().unwrap();
            let text = &session.opencode_summary.as_ref().unwrap().diagnostic;
            if id == "ses_good" {
                assert_eq!(text, "fine");
            } else {
                assert_eq!(text, "", "{id}");
            }
        }
        // Each shape alone, as the newest message over a good one.
        let conn = Connection::open(&db).unwrap();
        for (i, (name, data)) in shapes.iter().enumerate() {
            conn.execute_batch(&message_row(
                &format!("m_over{i}"),
                "ses_good",
                10 + i as i64,
                "assistant",
                NOW - 30_000,
                data,
            ))
            .unwrap();
            assert_eq!(latest_text(&conn, "ses_good").unwrap(), "fine", "{name}");
            conn.execute(
                "DELETE FROM session_message WHERE id = ?1",
                [format!("m_over{i}")],
            )
            .unwrap();
        }
    }

    /// Pass-2 review, finding 6: an odd value in a row no pass reads (an
    /// archived or an old session) does not hide the other sessions.
    #[test]
    fn an_odd_row_that_is_not_read_costs_nothing() {
        let tmp = tempfile::tempdir().unwrap();
        let db = synthetic_db(
            tmp.path(),
            &[
                session_row("ses_live", None, NOW - 60_000, "idle_outcome='succeeded'"),
                session_row("ses_archived", None, NOW - 60_000, "time_suspended='yes'"),
                "UPDATE session_v2 SET time_archived = 1 WHERE id = 'ses_archived';".to_string(),
                session_row(
                    "ses_old",
                    None,
                    NOW - 2 * IDLE_FRESHNESS_MS,
                    "idle_outcome='succeeded'",
                ),
                "UPDATE session_v2 SET title = 42, directory = 7 WHERE id = 'ses_old';".to_string(),
            ]
            .concat(),
        );
        assert_eq!(
            statuses(&db, &live(NOW - 3_600_000)),
            [("ses_live".to_string(), SessionStatus::WaitingForInput)]
        );
        assert!(matches!(
            inspect(&db, true).unwrap(),
            Inspected::Read(Layout::V2, _)
        ));
    }

    /// Pass-2 review, finding 7: OpenCode not running is not a read
    /// failure; a reference that matches nothing says nothing about it.
    #[test]
    fn a_reference_while_opencode_is_not_running_is_no_error() {
        let tmp = tempfile::tempdir().unwrap();
        let db = synthetic_db(
            tmp.path(),
            &session_row("ses_idle", None, NOW - 60_000, "idle_outcome='succeeded'"),
        );
        assert_eq!(
            session_ids_with_prefix(&db, SHOWN, "ses_", &OpencodeProcesses::Live(vec![])),
            Ok(Vec::new())
        );
    }

    /// Pass-2 review, finding 2: a database reached through a symbolic
    /// link (to the file, or a parent folder) is read where SQLite keeps
    /// its side files, next to the real file; stray side files next to the
    /// link do not count; a dangling link is no database.
    #[cfg(unix)]
    #[test]
    fn a_symlinked_database_is_checked_at_its_real_file() {
        use std::os::unix::fs::symlink;
        let tmp = tempfile::tempdir().unwrap();
        let real_dir = tmp.path().join("real");
        std::fs::create_dir(&real_dir).unwrap();
        let real = wal_db(&real_dir);
        let processes = live(NOW - 3_600_000);

        // A link to the file. OpenCode holds the real file open.
        let links = tmp.path().join("links");
        std::fs::create_dir(&links).unwrap();
        let link = links.join("opencode.db");
        symlink(&real, &link).unwrap();
        let opencode = Connection::open(&real).unwrap();
        opencode
            .execute_batch("SELECT count(*) FROM session_v2;")
            .unwrap();
        assert!(side_file(&real, "-wal").exists() && side_file(&real, "-shm").exists());
        let before = (snapshot(&links), snapshot(&real_dir).len());
        assert_eq!(statuses(&link, &processes).len(), 1);
        conversation(&link, SHOWN, "ses_idle", true, &processes).unwrap();
        assert!(matches!(
            inspect(&link, true).unwrap(),
            Inspected::Read(Layout::V2, _)
        ));
        assert_eq!((snapshot(&links), snapshot(&real_dir).len()), before);

        // A link to a parent folder.
        let parent_link = tmp.path().join("parent-link");
        symlink(&real_dir, &parent_link).unwrap();
        assert_eq!(
            statuses(&parent_link.join("opencode.db"), &processes).len(),
            1
        );
        drop(opencode);
        assert!(!side_file(&real, "-wal").exists());

        // Stray side files next to the link, none at the real file: not
        // opened, and nothing is created at the real file.
        std::fs::write(side_file(&link, "-wal"), b"").unwrap();
        std::fs::write(side_file(&link, "-shm"), b"").unwrap();
        let before = (snapshot(&links), snapshot(&real_dir));
        assert!(statuses(&link, &processes).is_empty());
        assert_eq!(inspect(&link, true).unwrap(), Inspected::NotNow);
        assert_eq!((snapshot(&links), snapshot(&real_dir)), before);

        // A dangling link.
        let dangling = links.join("dangling.db");
        symlink(tmp.path().join("gone.db"), &dangling).unwrap();
        assert!(statuses(&dangling, &processes).is_empty());
        assert_eq!(inspect(&dangling, true).unwrap(), Inspected::Missing);
        assert_eq!(
            conversation(&dangling, SHOWN, "ses_idle", true, &processes).unwrap_err(),
            "OpenCode has no database to read"
        );
        assert_eq!(
            session_presence(&dangling, "ses_idle", &processes),
            SourceState::Missing
        );
    }

    #[test]
    fn the_service_turns_only_sessions_in_flight_into_needs_attention() {
        struct Says(Vec<&'static str>, Vec<BTreeSet<String>>);
        impl crate::session::opencode_service::OpencodeWaitProbe for Says {
            fn pending(&mut self, dirs: &BTreeSet<String>) -> std::collections::HashSet<String> {
                self.1.push(dirs.clone());
                self.0.iter().map(|s| s.to_string()).collect()
            }
        }
        let session = |id: &str, dir: &str, status: SessionStatus, uncertain: Option<&str>| {
            let mut d = DetectedSession::read_only(
                SessionProvider::Opencode,
                SessionSurface::Unknown,
                PathBuf::from(dir),
                id.to_string(),
                String::new(),
            );
            d.opencode_summary = Some(OpenCodeSummary {
                modified: String::new(),
                status,
                diagnostic: String::new(),
                uncertain: uncertain.map(str::to_string),
                stale: false,
            });
            d
        };
        let sessions = vec![
            session("ses_busy", "/a", SessionStatus::Working, None),
            session(
                "ses_quiet",
                "/b",
                SessionStatus::Working,
                Some(STALE_CLAIM_REASON),
            ),
            session("ses_other", "/b", SessionStatus::Working, None),
            session("ses_idle", "/c", SessionStatus::WaitingForInput, None),
        ];
        let mut probe = Says(vec!["ses_busy", "ses_quiet", "ses_idle"], Vec::new());
        let out = mark_waiting(sessions, &mut probe);
        let got: Vec<_> = out
            .iter()
            .map(|s| {
                let summary = s.opencode_summary.as_ref().unwrap();
                (summary.status.clone(), summary.uncertain.is_some())
            })
            .collect();
        assert_eq!(
            got,
            vec![
                (SessionStatus::NeedsAttention, false),
                (SessionStatus::NeedsAttention, false),
                (SessionStatus::Working, false),
                (SessionStatus::WaitingForInput, false),
            ]
        );
        // Only the directories with a turn in flight were asked about.
        assert_eq!(
            probe.1,
            vec![BTreeSet::from(["/a".to_string(), "/b".to_string()])]
        );

        // Nothing in flight: the service is not asked.
        let mut probe = Says(vec![], Vec::new());
        mark_waiting(
            vec![session(
                "ses_idle",
                "/c",
                SessionStatus::WaitingForInput,
                None,
            )],
            &mut probe,
        );
        assert!(probe.1.is_empty());
    }

    #[test]
    fn opencode_processes_are_recognised_by_name_and_argv() {
        let row = |name: &'static str, argv: &'static [&'static str]| PiProcessRow {
            name,
            argv,
            cwd: None,
            started_ms: Some(5),
            same_user: true,
        };
        let is = |class: PiProcessClass| matches!(class, PiProcessClass::Pi { .. });
        assert!(is(classify_opencode_process(&row("opencode", &[]))));
        // The @opencode/cli 2.6.4 npm package's background service, as seen
        // in a real run: `…/@opencode/cli/bin/opencode.exe serve --service`.
        assert!(is(classify_opencode_process(&row(
            "opencode.exe",
            &[
                "/x/node_modules/@opencode/cli/bin/opencode.exe",
                "serve",
                "--service"
            ]
        ))));
        assert!(!is(classify_opencode_process(&row("opencodex", &[]))));
        assert!(is(classify_opencode_process(&row(
            "node",
            &["node", "/usr/lib/node_modules/@opencode/cli/bin/opencode"]
        ))));
        assert!(!is(classify_opencode_process(&row(
            "node",
            &["node", "server.js"]
        ))));
        assert_eq!(
            classify_opencode_process(&row("node", &[])),
            PiProcessClass::Unknown
        );
        assert_eq!(
            classify_opencode_process(&row("zsh", &[])),
            PiProcessClass::NotPi
        );
    }
}
