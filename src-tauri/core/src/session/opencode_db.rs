//! OpenCode 2 sessions read from OpenCode's own database (roadmap M8).
//!
//! No configuration: the database is `opencode/opencode.db` under
//! `$XDG_DATA_HOME` (else `~/.local/share`), the harness registry's
//! `dataRoot`. It is opened read-only (`SQLITE_OPEN_READ_ONLY`, a short
//! busy timeout) and nothing is written to it. Conversation text is read on
//! request only and never stored.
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
//! - Permission prompts are not in the database (`permission.asked` is an
//!   ephemeral event), so a session waiting for an approval reads as
//!   working: the accuracy matrix lists it as a gap.
//!
//! Liveness: a claim counts only while an `opencode` process runs that
//! already ran when the session was last written (the same start-time rule
//! as Pi, `pi_liveness`). No `opencode` process: no session is listed.

use super::conversation::{Conversation, ConversationMessage};
use super::opencode::OpenCodeSummary;
use super::pi_liveness::{PiProcessClass, PiProcessEvidence, PiProcessRow, PROCESS_GRACE_MS};
use super::SessionSurface;
use super::{AgentKind, DetectedSession, MessageType, SessionProvider, SessionStatus};
use rusqlite::{Connection, OpenFlags, OptionalExtension};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// An idle session is listed while it was active this recently (the same
/// window as the HTTP reader).
pub(crate) const IDLE_FRESHNESS_MS: i64 = super::opencode::IDLE_FRESHNESS_MS;
/// Sessions read in one pass, newest first.
const MAX_SESSIONS: usize = 512;
const MAX_CONVERSATION_MESSAGES: usize = 10_000;
const MAX_LATEST_CHARS: usize = 200;
const MAX_TOOL_CHARS: usize = 2_000;
/// How long a read waits for a writer before the database counts as locked.
const BUSY_TIMEOUT: Duration = Duration::from_millis(200);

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
    /// OpenCode 2 tables without a column this reader needs.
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

fn problem(error: rusqlite::Error) -> DbProblem {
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

/// The database opened read-only. `Ok(None)` when it does not exist.
pub(crate) fn open(path: &Path) -> Result<Option<Connection>, DbProblem> {
    match std::fs::metadata(path) {
        Ok(meta) if meta.is_file() => {}
        Ok(_) => return Err(DbProblem::CannotOpen),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(DbProblem::CannotOpen),
    }
    let conn = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(problem)?;
    conn.busy_timeout(BUSY_TIMEOUT).map_err(problem)?;
    Ok(Some(conn))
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
    if has_all(&sessions, &SESSION_COLUMNS) && has_all(&messages, &MESSAGE_COLUMNS) {
        Ok(Layout::V2)
    } else {
        Err(DbProblem::UnknownLayout)
    }
}

/// What `doctor` reads: the layout, and the OpenCode version of the newest
/// session. `Ok(None)` when there is no database.
pub(crate) fn inspect(path: &Path) -> Result<Option<(Layout, Option<String>)>, DbProblem> {
    let Some(conn) = open(path)? else {
        return Ok(None);
    };
    let layout = layout(&conn)?;
    let version = match layout {
        Layout::V2 => conn
            .query_row(
                "SELECT version FROM session_v2 ORDER BY time_updated DESC, id DESC LIMIT 1",
                [],
                |row| row.get::<_, String>(0),
            )
            .optional()
            .map_err(problem)?,
        Layout::Other => None,
    };
    Ok(Some((layout, version)))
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
/// through a Node shim.
fn is_opencode_candidate_name(name: &str) -> bool {
    name == "opencode" || name.starts_with("opencode-") || matches!(name, "node" | "bun")
}

fn is_opencode_arg(arg: &str) -> bool {
    let base = super::pi_liveness::basename(arg);
    base == "opencode" || base.starts_with("opencode-")
}

/// One process row, in the Pi probe's terms: an OpenCode process is a
/// `Pi { cwd: Some("") }` row (the cwd plays no part here).
fn classify_opencode_process(row: &PiProcessRow<'_>) -> PiProcessClass {
    if !is_opencode_candidate_name(row.name) {
        return PiProcessClass::NotPi;
    }
    let is_opencode = row.name == "opencode"
        || row.name.starts_with("opencode-")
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
        processes_from_evidence(super::pi_liveness::scan_processes(
            &mut self.system,
            is_opencode_candidate_name,
            classify_opencode_process,
        ))
    }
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

/// The text of the newest user or assistant message, cut short. Shown on
/// the card only; never stored.
fn latest_text(conn: &Connection, id: &str) -> Result<String, DbProblem> {
    let mut stmt = conn
        .prepare(
            "SELECT type, data FROM session_message \
             WHERE session_id = ?1 AND type IN ('user', 'assistant') \
             ORDER BY seq DESC LIMIT 8",
        )
        .map_err(problem)?;
    let rows = stmt
        .query_map([id], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })
        .map_err(problem)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(problem)?;
    for (kind, data) in rows {
        let Ok(data) = serde_json::from_str::<Value>(&data) else {
            continue;
        };
        let text = match kind.as_str() {
            "user" => data["text"].as_str().map(str::to_string),
            _ => data["content"].as_array().and_then(|parts| {
                parts
                    .iter()
                    .rev()
                    .filter(|part| part["type"] == "text")
                    .find_map(|part| part["text"].as_str().map(str::to_string))
            }),
        };
        if let Some(text) = text.filter(|t| !t.trim().is_empty()) {
            return Ok(super::sanitize::truncate_chars(
                text.trim(),
                MAX_LATEST_CHARS,
            ));
        }
    }
    Ok(String::new())
}

fn timestamp(ms: i64) -> String {
    chrono::DateTime::from_timestamp_millis(ms)
        .map(|t| t.to_rfc3339())
        .unwrap_or_default()
}

/// One detection pass over the database at `db`, at `now_ms`, with
/// `processes` as the process evidence. No database, or an OpenCode 1
/// database: no sessions. With no `opencode` process: no sessions, after
/// the layout is checked (an unknown layout is reported either way).
pub(crate) fn detect_in(
    db: &Path,
    processes: &OpencodeProcesses,
    now_ms: i64,
) -> Result<Vec<DetectedSession>, DbProblem> {
    let Some(conn) = open(db)? else {
        return Ok(Vec::new());
    };
    if layout(&conn)? == Layout::Other {
        return Ok(Vec::new());
    }
    if matches!(processes, OpencodeProcesses::Live(starts) if starts.is_empty()) {
        return Ok(Vec::new());
    }
    let since = now_ms.saturating_sub(IDLE_FRESHNESS_MS);
    let mut sessions = Vec::new();
    for row in read_rows(&conn, since)? {
        let last_write = row.last_write_ms();
        let (status, uncertain) = match (&row.time_suspended, row.idle_outcome.as_deref()) {
            (Some(_), _) if claim_is_live(last_write, processes) => (SessionStatus::Working, None),
            // A turn whose OpenCode is gone: not listed (killed, or a new
            // OpenCode that has not resumed it yet).
            (Some(_), _) => continue,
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
            diagnostic: latest_text(&conn, &row.id)?,
            uncertain,
        });
        sessions.push(detected);
    }
    Ok(sessions)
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
    last_error: Option<String>,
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
        Ok(Self::at(db, shown, Box::new(SysinfoOpencodeProbe::new())))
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
            last_error: None,
            now_ms: None,
        }
    }

    /// Tests: run every pass at `now_ms` instead of the real clock.
    #[cfg(test)]
    pub(crate) fn with_clock(mut self, now_ms: i64) -> Self {
        self.now_ms = Some(now_ms);
        self
    }

    /// One pass now. The error is the reason, marked with [`ERROR_MARKER`].
    pub(crate) fn detect(&mut self) -> Result<Vec<DetectedSession>, String> {
        let now = self
            .now_ms
            .unwrap_or_else(|| chrono::Utc::now().timestamp_millis());
        self.detect_at(now)
    }

    pub(crate) fn detect_at(&mut self, now_ms: i64) -> Result<Vec<DetectedSession>, String> {
        let processes = self.probe.scan();
        let result = detect_in(&self.db, &processes, now_ms).map_err(|p| p.error(&self.shown_root));
        self.last_error = result.as_ref().err().cloned();
        result
    }

    /// Why the last pass could not read the database.
    pub(crate) fn last_error(&self) -> Option<String> {
        self.last_error.clone()
    }
}

/// Whether the session `id` is in the database at `db` (the local index's
/// gone sweep). Anything that cannot be read is `Unknown`.
pub(crate) fn session_presence(db: &Path, id: &str) -> crate::session::local_index::SourceState {
    use crate::session::local_index::SourceState;
    let conn = match open(db) {
        Ok(Some(conn)) => conn,
        Ok(None) => return SourceState::Missing,
        Err(_) => return SourceState::Unknown,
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
/// session reference). Archived sessions are left out.
pub(crate) fn session_ids_with_prefix(db: &Path, prefix: &str) -> Vec<String> {
    let Ok(Some(conn)) = open(db) else {
        return Vec::new();
    };
    if layout(&conn) != Ok(Layout::V2) {
        return Vec::new();
    }
    let Ok(mut stmt) = conn.prepare(
        "SELECT id FROM session_v2 WHERE time_archived IS NULL AND substr(id, 1, ?2) = ?1 \
         ORDER BY id LIMIT 64",
    ) else {
        return Vec::new();
    };
    stmt.query_map(
        rusqlite::params![prefix, prefix.chars().count() as i64],
        |row| row.get::<_, String>(0),
    )
    .map(|rows| rows.filter_map(Result::ok).collect())
    .unwrap_or_default()
}

/// The conversation of `id`: user text, assistant text and reasoning, and
/// with `include_tools` each tool call and its result.
pub(crate) fn conversation(
    db: &Path,
    id: &str,
    include_tools: bool,
) -> Result<Conversation, String> {
    let shown = db.display().to_string();
    let conn = open(db)
        .map_err(|p| p.reason(&shown))?
        .ok_or_else(|| "OpenCode has no database to read".to_string())?;
    if layout(&conn).map_err(|p| p.reason(&shown))? != Layout::V2 {
        return Err("The OpenCode database holds no OpenCode 2 sessions".into());
    }
    let exists = conn
        .query_row("SELECT 1 FROM session_v2 WHERE id = ?1", [id], |_| Ok(()))
        .optional()
        .map_err(|e| problem(e).reason(&shown))?;
    if exists.is_none() {
        return Err(format!("OpenCode session {id} not found"));
    }
    let mut stmt = conn
        .prepare(
            "SELECT type, time_created, data FROM session_message WHERE session_id = ?1 \
             ORDER BY seq LIMIT ?2",
        )
        .map_err(|e| problem(e).reason(&shown))?;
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
        .map_err(|e| problem(e).reason(&shown))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| problem(e).reason(&shown))?;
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

    const NOW: i64 = 1_800_000_000_000;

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

    fn live(start: i64) -> OpencodeProcesses {
        OpencodeProcesses::Live(vec![Some(start)])
    }

    fn statuses(db: &Path, processes: &OpencodeProcesses) -> Vec<(String, SessionStatus)> {
        detect_in(db, processes, NOW)
            .unwrap()
            .into_iter()
            .map(|s| {
                (
                    s.session_id.clone().unwrap(),
                    s.opencode_summary.unwrap().status,
                )
            })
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
        let mut got = statuses(&db, &live(NOW - 3_600_000));
        got.sort_by(|a, b| a.0.cmp(&b.0));
        assert_eq!(
            got,
            [
                ("ses_busy".to_string(), SessionStatus::Working),
                ("ses_idle".to_string(), SessionStatus::WaitingForInput),
            ]
        );
        // No OpenCode process: nothing is listed.
        assert!(statuses(&db, &OpencodeProcesses::Live(vec![])).is_empty());
        // A process that started after the last write cannot hold the claim.
        let later = statuses(&db, &live(NOW - 1_000));
        assert_eq!(
            later,
            [("ses_idle".to_string(), SessionStatus::WaitingForInput)]
        );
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
    fn an_unknown_layout_is_reported_even_with_no_process() {
        let tmp = tempfile::tempdir().unwrap();
        let db = tmp.path().join("opencode.db");
        Connection::open(&db)
            .unwrap()
            .execute_batch("CREATE TABLE session_v2 (id TEXT, directory TEXT); CREATE TABLE session_message (id TEXT);")
            .unwrap();
        assert_eq!(
            detect_in(&db, &OpencodeProcesses::Live(vec![]), NOW).unwrap_err(),
            DbProblem::UnknownLayout
        );
        assert_eq!(inspect(&db).unwrap_err(), DbProblem::UnknownLayout);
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
        assert_eq!(inspect(&db).unwrap(), Some((Layout::Other, None)));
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
            "~/.local/share/opencode/opencode.db".into(),
            Box::new(FixedProcesses(live(NOW - 3_600_000))),
        );
        let error = source.detect_at(NOW).unwrap_err();
        assert_eq!(
            error,
            "opencode-db: ~/.local/share/opencode/opencode.db is locked by another program; \
             c9watch reads it again on the next check."
        );
        drop(writer);
        assert_eq!(statuses(&db, &live(NOW - 3_600_000)).len(), 1);
    }

    #[test]
    fn reading_writes_nothing() {
        let tmp = tempfile::tempdir().unwrap();
        let db = synthetic_db(
            tmp.path(),
            &session_row("ses_idle", None, NOW - 60_000, "idle_outcome='succeeded'"),
        );
        let before = std::fs::read(&db).unwrap();
        let names = || {
            let mut n: Vec<_> = std::fs::read_dir(tmp.path())
                .unwrap()
                .map(|e| e.unwrap().file_name())
                .collect();
            n.sort();
            n
        };
        let listed = names();
        assert_eq!(statuses(&db, &live(NOW - 3_600_000)).len(), 1);
        conversation(&db, "ses_idle", true).unwrap();
        assert_eq!(session_ids_with_prefix(&db, "ses_i"), ["ses_idle"]);
        assert_eq!(std::fs::read(&db).unwrap(), before);
        assert_eq!(names(), listed);
    }

    #[test]
    fn presence_of_a_session_in_the_database() {
        let tmp = tempfile::tempdir().unwrap();
        let db = synthetic_db(
            tmp.path(),
            &session_row("ses_here", None, NOW, "idle_outcome='succeeded'"),
        );
        assert_eq!(session_presence(&db, "ses_here"), SourceState::Present);
        assert_eq!(session_presence(&db, "ses_gone"), SourceState::Missing);
        assert_eq!(
            session_presence(&tmp.path().join("missing.db"), "ses_here"),
            SourceState::Missing
        );
        std::fs::write(tmp.path().join("garbage.db"), b"not a database at all").unwrap();
        assert_eq!(
            session_presence(&tmp.path().join("garbage.db"), "ses_here"),
            SourceState::Unknown
        );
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
