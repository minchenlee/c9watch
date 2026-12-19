//! Google's Antigravity CLI (`agy`): preview. Read from what Antigravity
//! CLI 1.6.1 wrote on a Mac (2026-12-19), not from a published schema: the
//! binary is closed source.
//!
//! - Each conversation is a SQLite store (WAL) at
//!   `~/.gemini/antigravity-cli/conversations/<conversation id>.db`. Its
//!   `steps` table holds one row per step: `idx`, `step_type` (14 the
//!   user's input, 15 a model response, 101 a system message, 132 a tool
//!   call), `status` (1 created, 2 running, 3 done, 7 declined or failed,
//!   9 waiting for the user) and protobuf blobs. The `metadata` blob's
//!   field 1 is the step's creation time (`{1: seconds, 2: nanos}`) and,
//!   for a tool step, field 4 is the call (`{1: id, 2: tool name, 3:
//!   arguments}`). The user input's `step_payload` field 19 holds the
//!   prompt (`{2: text}`).
//! - `trajectory_metadata_blob`, row `main`: field 1 is the workspace
//!   (`{1: "file:///…"}`).
//! - `~/.gemini/antigravity-cli/presence/<conversation id>.lock`: an empty
//!   file that the `agy` process showing the conversation holds open. It
//!   stays on disk after the process ends, so only an open descriptor
//!   counts (no lock is taken on it).
//!
//! Status, from the step with the highest `idx`: waiting (9) is
//! `NeedsAttention` (an approval, or a question when the tool is
//! `ask_question`); a model response that is done, or a declined tool, is
//! idle; anything else that is created, running or done is `Working`. A
//! status c9watch does not know is uncertain (roadmap M2).
//!
//! A conversation is listed only while an `agy` process holds its presence
//! file open: one that was killed mid-step keeps its running step on disk,
//! and a clean exit leaves the last step done. When the open files cannot
//! be read, the conversations written in the last half hour are listed as
//! uncertain. Stores are opened read-only, never when that would create
//! their `-wal` or `-shm` files.

use super::{Capabilities, DataSource, Detection, ProviderAdapter};
use crate::session::enrichment::{
    base_session, nickname_or_project, truncate_string, with_certainty, EnrichContext, Session,
};
use crate::session::owners::ProviderSourceOwners;
use crate::session::source::{
    health_from_last_timestamp, DetectedSession, DetectionDiagnostics, ProviderPayload,
    SessionIdentity, SessionProvider, SessionSurface,
};
use crate::session::SessionStatus;
use rusqlite::{types::ValueRef, Connection, OpenFlags, OptionalExtension};
use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, SystemTime};

const STEP_RESPONSE: i64 = 15;
const STATUS_CREATED: i64 = 1;
const STATUS_RUNNING: i64 = 2;
const STATUS_DONE: i64 = 3;
const STATUS_DECLINED: i64 = 7;
const STATUS_WAITING: i64 = 9;

/// Conversations listed without process evidence: written this recently.
const UNKNOWN_LIVENESS_WINDOW_SECS: u64 = 30 * 60;
/// The card's source health window.
const ACTIVE_WINDOW_SECS: u64 = 4 * 60 * 60;
/// Stores read per poll.
const MAX_SESSIONS: usize = 32;
const MAX_DIR_ENTRIES: usize = 4_096;
const MAX_BLOB_BYTES: i64 = 1 << 20;
const MAX_PROMPT_CHARS: usize = 4_000;
const BUSY_TIMEOUT: Duration = Duration::from_millis(200);

const NO_LIVENESS: &str =
    "c9watch could not read which conversations agy has open, so this one may have ended";

pub(crate) struct AntigravityAdapter;

impl ProviderAdapter for AntigravityAdapter {
    fn provider(&self) -> SessionProvider {
        SessionProvider::Antigravity
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            data_sources: &[DataSource::Database],
            detection: true,
            // A tool step in status 9 is a prompt that waits for the user.
            waiting_signal: true,
            // `modified` is the store's last write.
            record_times: true,
            ..Capabilities::NONE
        }
    }

    fn detect_checked(&self, _owners: &ProviderSourceOwners) -> Result<Detection, String> {
        let home = dirs::home_dir().ok_or("the home directory was not found")?;
        Ok(Detection {
            sessions: detect_now(&home),
            diagnostics: Some(DetectionDiagnostics::default()),
        })
    }

    fn detect_polled(&self, _owners: &ProviderSourceOwners) -> Option<Detection> {
        let home = dirs::home_dir()?;
        Some(Detection {
            sessions: detect_now(&home),
            diagnostics: Some(DetectionDiagnostics::default()),
        })
    }

    fn reference_ids(&self, home: &Path, prefix: &str) -> Vec<String> {
        let mut ids: Vec<String> = conversation_ids(&conversations_root(home))
            .into_iter()
            .filter(|id| id.starts_with(prefix))
            .collect();
        ids.sort();
        ids
    }

    fn reference_ids_checked(&self, home: &Path, prefix: &str) -> Result<Vec<String>, String> {
        match std::fs::read_dir(conversations_root(home)) {
            Ok(_) => Ok(self.reference_ids(home, prefix)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
            Err(_) => Err("~/.gemini/antigravity-cli/conversations could not be listed.".into()),
        }
    }

    fn readable_root_problem(&self, root: &Path, _shown_root: &str) -> Option<String> {
        LAST_PROBLEM.lock().ok()?.get(root).cloned()
    }

    fn enrich(
        &self,
        detected: DetectedSession,
        identity: SessionIdentity,
        _ctx: &EnrichContext,
    ) -> Option<Session> {
        let card = detected
            .payload
            .as_ref()
            .and_then(|p| p.get::<AgyCard>())
            .cloned()?;
        Some(with_certainty(
            card.uncertain.clone(),
            Session {
                session_name: nickname_or_project(&detected),
                first_prompt: card
                    .first_prompt
                    .as_deref()
                    .map(|t| truncate_string(t, 100))
                    .unwrap_or_default(),
                message_count: card.messages,
                modified: card.modified.clone(),
                status: card.status.clone(),
                turn_started_at_ms: card.turn_started_at_ms,
                source_health: Some(health_from_last_timestamp(
                    &card.modified,
                    ACTIVE_WINDOW_SECS,
                )),
                pending_tool_name: card.pending_tool_name.clone(),
                ..base_session(detected, identity)
            },
        ))
    }
}

/// One conversation's card.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct AgyCard {
    pub(crate) status: SessionStatus,
    /// Why the status cannot be told (roadmap M2 case (b)).
    pub(crate) uncertain: Option<String>,
    pub(crate) first_prompt: Option<String>,
    /// RFC 3339 time of the store's last write.
    pub(crate) modified: String,
    pub(crate) turn_started_at_ms: Option<i64>,
    pub(crate) pending_tool_name: Option<String>,
    pub(crate) messages: u32,
}

/// Which conversations a running `agy` shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Liveness {
    /// Conversation id → the pid that holds its presence file open.
    Known(BTreeMap<String, u32>),
    /// The process table or an `agy` process's open files could not be read.
    Unknown,
}

pub(crate) fn antigravity_root(home: &Path) -> PathBuf {
    let entry = crate::harness::entry(SessionProvider::Antigravity);
    crate::harness::data_roots(entry, home, None)
        .into_iter()
        .next()
        .and_then(|root| root.parent().map(Path::to_path_buf))
        .unwrap_or_else(|| home.join(".gemini/antigravity-cli"))
}

pub(crate) fn conversations_root(home: &Path) -> PathBuf {
    antigravity_root(home).join("conversations")
}

fn presence_root(home: &Path) -> PathBuf {
    antigravity_root(home).join("presence")
}

/// The last problem detection found per home, by its conversations folder.
static LAST_PROBLEM: LazyLock<Mutex<BTreeMap<PathBuf, String>>> =
    LazyLock::new(|| Mutex::new(BTreeMap::new()));

fn detect_now(home: &Path) -> Vec<DetectedSession> {
    // No Antigravity data: the process table is not read.
    if !conversations_root(home).is_dir() {
        record_problem(home, None);
        return Vec::new();
    }
    let liveness = scan_liveness(&presence_root(home));
    detect_with(home, SystemTime::now(), &liveness)
}

/// The live conversations under `home` at `now`, with `liveness` saying
/// which ones an `agy` process shows.
pub(crate) fn detect_with(
    home: &Path,
    now: SystemTime,
    liveness: &Liveness,
) -> Vec<DetectedSession> {
    let root = conversations_root(home);
    let candidates: Vec<(String, Option<u32>)> = match liveness {
        Liveness::Known(live) => live
            .iter()
            .filter(|(id, _)| plain_id(id))
            .map(|(id, pid)| (id.clone(), Some(*pid)))
            .collect(),
        Liveness::Unknown => {
            let mut recent: Vec<(SystemTime, String)> = conversation_ids(&root)
                .into_iter()
                .filter_map(|id| {
                    let written = last_write(&root.join(format!("{id}.db")))?;
                    let age = now.duration_since(written).unwrap_or_default();
                    (age.as_secs() <= UNKNOWN_LIVENESS_WINDOW_SECS).then_some((written, id))
                })
                .collect();
            recent.sort_by(|a, b| b.0.cmp(&a.0));
            recent.into_iter().map(|(_, id)| (id, None)).collect()
        }
    };
    let mut problem = None;
    let mut sessions = Vec::new();
    for (id, pid) in candidates.into_iter().take(MAX_SESSIONS) {
        let db = root.join(format!("{id}.db"));
        let (card, cwd) = match read_conversation(&db) {
            Ok(Some(read)) => read,
            // No store yet: agy has the conversation open but wrote no step.
            Ok(None) => (
                AgyCard {
                    status: SessionStatus::WaitingForInput,
                    uncertain: None,
                    first_prompt: None,
                    modified: rfc3339_of(last_write(&db).unwrap_or(now)),
                    turn_started_at_ms: None,
                    pending_tool_name: None,
                    messages: 0,
                },
                None,
            ),
            Err(reason) => {
                problem.get_or_insert_with(|| reason.clone());
                (
                    AgyCard {
                        status: SessionStatus::Connecting,
                        uncertain: Some(reason),
                        first_prompt: None,
                        modified: rfc3339_of(last_write(&db).unwrap_or(now)),
                        turn_started_at_ms: None,
                        pending_tool_name: None,
                        messages: 0,
                    },
                    None,
                )
            }
        };
        let mut card = card;
        if pid.is_none() && card.uncertain.is_none() {
            card.uncertain = Some(NO_LIVENESS.to_string());
        }
        sessions.push(detected(id, pid, cwd, card));
    }
    record_problem(home, problem);
    sessions.sort_by(|a, b| a.session_id.cmp(&b.session_id));
    sessions
}

fn record_problem(home: &Path, problem: Option<String>) {
    let root = conversations_root(home);
    if let Ok(mut last) = LAST_PROBLEM.lock() {
        match problem {
            Some(problem) => {
                last.insert(root, problem);
            }
            None => {
                last.remove(&root);
            }
        }
    }
}

fn detected(id: String, pid: Option<u32>, cwd: Option<String>, card: AgyCard) -> DetectedSession {
    let cwd = cwd.unwrap_or_default();
    let project_name = crate::session::project_name_from_path(&cwd);
    let base = DetectedSession::read_only(
        SessionProvider::Antigravity,
        SessionSurface::Cli,
        PathBuf::from(&cwd),
        id,
        project_name,
    );
    DetectedSession {
        pid: pid.unwrap_or(0),
        payload: Some(ProviderPayload::new(card)),
        ..base
    }
}

/// The conversation ids of the stores in `root` (`<id>.db`).
fn conversation_ids(root: &Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(root) else {
        return Vec::new();
    };
    entries
        .flatten()
        .take(MAX_DIR_ENTRIES)
        .filter_map(|e| {
            let name = e.file_name().into_string().ok()?;
            let id = name.strip_suffix(".db")?;
            plain_id(id).then(|| id.to_string())
        })
        .collect()
}

/// Whether `id` can name a store: no separator, not hidden.
fn plain_id(id: &str) -> bool {
    !id.is_empty() && !id.contains(['/', '\\']) && !id.starts_with('.') && id.len() <= 128
}

fn side_file(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}

/// The later of the store's and its `-wal`'s modification times: agy
/// writes the log first, the store at a checkpoint.
fn last_write(db: &Path) -> Option<SystemTime> {
    let time = |p: &Path| std::fs::metadata(p).and_then(|m| m.modified()).ok();
    match (time(db), time(&side_file(db, "-wal"))) {
        (Some(a), Some(b)) => Some(a.max(b)),
        (a, b) => a.or(b),
    }
}

fn rfc3339_of(time: SystemTime) -> String {
    chrono::DateTime::<chrono::Utc>::from(time).to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

// ── The store ───────────────────────────────────────────────────────

const LOCKED: &str = "An Antigravity conversation store is locked by another program; c9watch \
reads it again on the next check.";
const UNKNOWN_LAYOUT: &str =
    "An Antigravity conversation store has a layout c9watch does not know.";
const CANNOT_OPEN: &str = "An Antigravity conversation store could not be opened.";

fn sql_problem(error: rusqlite::Error) -> String {
    match error.sqlite_error_code() {
        Some(rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked) => {
            LOCKED.into()
        }
        _ if matches!(
            error,
            rusqlite::Error::InvalidColumnType(..)
                | rusqlite::Error::FromSqlConversionFailure(..)
                | rusqlite::Error::IntegralValueOutOfRange(..)
                | rusqlite::Error::SqlInputError { .. }
        ) =>
        {
            UNKNOWN_LAYOUT.into()
        }
        _ if error.to_string().contains("no such") => UNKNOWN_LAYOUT.into(),
        _ => CANNOT_OPEN.into(),
    }
}

/// The store at `path` opened read-only. `Ok(None)`: there is none, or
/// opening it would create its `-wal` and `-shm` files.
fn open(path: &Path) -> Result<Option<Connection>, String> {
    let path = match std::fs::canonicalize(path) {
        Ok(resolved) => resolved,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(CANNOT_OPEN.into()),
    };
    if !std::fs::metadata(&path).is_ok_and(|m| m.is_file()) {
        return Err(CANNOT_OPEN.into());
    }
    let mut header = Vec::with_capacity(20);
    std::fs::File::open(&path)
        .and_then(|f| f.take(20).read_to_end(&mut header))
        .map_err(|_| CANNOT_OPEN.to_string())?;
    if header.is_empty() {
        // Created, nothing written yet.
        return Ok(None);
    }
    if header.len() < 20 || &header[..16] != b"SQLite format 3\0" {
        return Err(UNKNOWN_LAYOUT.into());
    }
    let wal = header[18] == 2 || header[19] == 2;
    if wal && !(side_file(&path, "-wal").is_file() && side_file(&path, "-shm").is_file()) {
        // A clean exit checkpoints the log and removes it; opening the
        // store now would create the side files. Read it without them.
        let uri = format!(
            "file:{}?immutable=1",
            path.to_string_lossy()
                .replace('%', "%25")
                .replace('?', "%3f")
                .replace('#', "%23")
        );
        let conn = Connection::open_with_flags(
            uri,
            OpenFlags::SQLITE_OPEN_READ_ONLY
                | OpenFlags::SQLITE_OPEN_NO_MUTEX
                | OpenFlags::SQLITE_OPEN_URI,
        )
        .map_err(sql_problem)?;
        return Ok(Some(conn));
    }
    let conn = Connection::open_with_flags(
        &path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(sql_problem)?;
    conn.busy_timeout(BUSY_TIMEOUT).map_err(sql_problem)?;
    Ok(Some(conn))
}

/// A blob column of one row, at most [`MAX_BLOB_BYTES`].
fn blob(conn: &Connection, sql: &str) -> Result<Option<Vec<u8>>, String> {
    conn.query_row(sql, [MAX_BLOB_BYTES], |row| {
        Ok(match row.get_ref(0)? {
            ValueRef::Blob(b) | ValueRef::Text(b) => Some(b.to_vec()),
            _ => None,
        })
    })
    .optional()
    .map(Option::flatten)
    .map_err(sql_problem)
}

/// The card and workspace of the store at `db`. `Ok(None)`: no store yet.
pub(crate) fn read_conversation(db: &Path) -> Result<Option<(AgyCard, Option<String>)>, String> {
    let Some(conn) = open(db)? else {
        return Ok(None);
    };
    let last: Option<(i64, i64, Option<Vec<u8>>)> = conn
        .query_row(
            "SELECT step_type, status, CASE WHEN octet_length(metadata) <= ?1 THEN metadata END \
             FROM steps ORDER BY idx DESC LIMIT 1",
            [MAX_BLOB_BYTES],
            |row| {
                let meta = match row.get_ref(2)? {
                    ValueRef::Blob(b) => Some(b.to_vec()),
                    _ => None,
                };
                Ok((row.get(0)?, row.get(1)?, meta))
            },
        )
        .optional()
        .map_err(sql_problem)?;
    let messages: i64 = conn
        .query_row(
            "SELECT count(*) FROM steps WHERE step_type IN (14, 15)",
            [],
            |row| row.get(0),
        )
        .map_err(sql_problem)?;
    let first_prompt = blob(
        &conn,
        "SELECT CASE WHEN octet_length(step_payload) <= ?1 THEN step_payload END \
         FROM steps WHERE step_type = 14 ORDER BY idx LIMIT 1",
    )?
    .as_deref()
    .and_then(prompt_of);
    let turn_started_at_ms = blob(
        &conn,
        "SELECT CASE WHEN octet_length(metadata) <= ?1 THEN metadata END \
         FROM steps WHERE step_type = 14 ORDER BY idx DESC LIMIT 1",
    )?
    .as_deref()
    .and_then(created_ms);
    let workspace = blob(
        &conn,
        "SELECT CASE WHEN octet_length(data) <= ?1 THEN data END \
         FROM trajectory_metadata_blob WHERE id = 'main'",
    )
    .unwrap_or(None)
    .as_deref()
    .and_then(workspace_of);
    drop(conn);

    let (status, uncertain, pending_tool_name) = match &last {
        None => (SessionStatus::WaitingForInput, None, None),
        Some((step_type, status, meta)) => {
            status_of(*step_type, *status, meta.as_deref().and_then(tool_name_of))
        }
    };
    let modified = last_write(db).map(rfc3339_of).unwrap_or_default();
    Ok(Some((
        AgyCard {
            status,
            uncertain,
            first_prompt,
            modified,
            turn_started_at_ms,
            pending_tool_name,
            messages: u32::try_from(messages).unwrap_or(u32::MAX),
        },
        workspace,
    )))
}

/// The status of a conversation whose last step is `step_type` in
/// `status`, with `tool` the step's tool, if it calls one.
pub(crate) fn status_of(
    step_type: i64,
    status: i64,
    tool: Option<String>,
) -> (SessionStatus, Option<String>, Option<String>) {
    match status {
        STATUS_WAITING => (SessionStatus::NeedsAttention, None, tool),
        STATUS_DONE if step_type == STEP_RESPONSE => (SessionStatus::WaitingForInput, None, None),
        // The user declined the tool: the turn ends there.
        STATUS_DECLINED => (SessionStatus::WaitingForInput, None, None),
        STATUS_CREATED | STATUS_RUNNING | STATUS_DONE => (SessionStatus::Working, None, None),
        other => (
            SessionStatus::Connecting,
            Some(format!(
                "Antigravity wrote a step status c9watch does not know ({other}, step type {step_type})"
            )),
            None,
        ),
    }
}

// ── Protobuf ────────────────────────────────────────────────────────

fn varint(buf: &[u8], at: &mut usize) -> Option<u64> {
    let mut value = 0u64;
    for shift in (0..64).step_by(7) {
        let byte = *buf.get(*at)?;
        *at += 1;
        value |= u64::from(byte & 0x7f) << shift;
        if byte & 0x80 == 0 {
            return Some(value);
        }
    }
    None
}

/// A field's value: a varint or the bytes of a length-delimited field.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Field<'a> {
    Varint(u64),
    Bytes(&'a [u8]),
    Other,
}

/// Every top-level field of `buf`, in order; `None` if it is not a
/// protobuf message.
pub(crate) fn fields(buf: &[u8]) -> Option<Vec<(u64, Field<'_>)>> {
    let mut out = Vec::new();
    let mut at = 0;
    while at < buf.len() {
        let key = varint(buf, &mut at)?;
        let (number, wire) = (key >> 3, key & 7);
        if number == 0 {
            return None;
        }
        let value = match wire {
            0 => Field::Varint(varint(buf, &mut at)?),
            1 => {
                at = at.checked_add(8).filter(|&e| e <= buf.len())?;
                Field::Other
            }
            2 => {
                let len = usize::try_from(varint(buf, &mut at)?).ok()?;
                let end = at.checked_add(len).filter(|&e| e <= buf.len())?;
                let bytes = &buf[at..end];
                at = end;
                Field::Bytes(bytes)
            }
            5 => {
                at = at.checked_add(4).filter(|&e| e <= buf.len())?;
                Field::Other
            }
            _ => return None,
        };
        out.push((number, value));
    }
    Some(out)
}

fn bytes_field(buf: &[u8], number: u64) -> Option<&[u8]> {
    fields(buf)?.into_iter().find_map(|(n, v)| match v {
        Field::Bytes(b) if n == number => Some(b),
        _ => None,
    })
}

fn varint_field(buf: &[u8], number: u64) -> Option<u64> {
    fields(buf)?.into_iter().find_map(|(n, v)| match v {
        Field::Varint(x) if n == number => Some(x),
        _ => None,
    })
}

fn string_at(buf: &[u8], path: &[u64]) -> Option<String> {
    let mut cur = buf;
    for &n in path {
        cur = bytes_field(cur, n)?;
    }
    String::from_utf8(cur.to_vec()).ok()
}

/// The tool a step's `metadata` names (field 4, the call; its field 2).
pub(crate) fn tool_name_of(metadata: &[u8]) -> Option<String> {
    string_at(metadata, &[4, 2]).filter(|s| !s.is_empty() && s.len() <= 128)
}

/// The step's creation time in ms (`metadata` field 1).
pub(crate) fn created_ms(metadata: &[u8]) -> Option<i64> {
    let stamp = bytes_field(metadata, 1)?;
    let secs = i64::try_from(varint_field(stamp, 1)?).ok()?;
    let nanos = i64::try_from(varint_field(stamp, 2).unwrap_or(0)).ok()?;
    secs.checked_mul(1000)?.checked_add(nanos / 1_000_000)
}

/// The prompt of a user input step (`step_payload` field 19, its field 2).
pub(crate) fn prompt_of(payload: &[u8]) -> Option<String> {
    let text = string_at(payload, &[19, 2])?;
    let text = text.trim();
    (!text.is_empty()).then(|| text.chars().take(MAX_PROMPT_CHARS).collect())
}

/// The workspace folder of `trajectory_metadata_blob` `main` (field 1,
/// its field 1: a `file://` URI).
pub(crate) fn workspace_of(data: &[u8]) -> Option<String> {
    let uri = string_at(data, &[1, 1])?;
    let path = uri.strip_prefix("file://")?;
    let path = percent_decode(path)?;
    path.starts_with('/').then_some(path)
}

fn percent_decode(s: &str) -> Option<String> {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = std::str::from_utf8(bytes.get(i + 1..i + 3)?).ok()?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

// ── Liveness ────────────────────────────────────────────────────────

/// Whether a process is an `agy` that shows conversations (not its
/// background updater).
fn is_agy_process(name: &str, cmd: &[&str]) -> bool {
    let name = name.to_ascii_lowercase();
    let name = name.trim_end_matches(".exe");
    let by_name = name == "agy"
        || cmd
            .first()
            .is_some_and(|a| crate::session::pi_liveness::basename(a) == "agy");
    by_name && !cmd.contains(&"--bg-updater")
}

/// The conversation of a presence file `path` under `presence`.
fn presence_id(presence: &Path, path: &Path) -> Option<String> {
    if path.parent()? != presence {
        return None;
    }
    let id = path.file_name()?.to_str()?.strip_suffix(".lock")?;
    plain_id(id).then(|| id.to_string())
}

/// Which conversations the running `agy` processes hold open.
fn scan_liveness(presence: &Path) -> Liveness {
    use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, UpdateKind};
    static SYSTEM: LazyLock<Mutex<sysinfo::System>> =
        LazyLock::new(|| Mutex::new(sysinfo::System::new()));
    if !sysinfo::IS_SUPPORTED_SYSTEM {
        return Liveness::Unknown;
    }
    let Ok(mut system) = SYSTEM.lock() else {
        return Liveness::Unknown;
    };
    system.refresh_processes_specifics(
        ProcessesToUpdate::All,
        true,
        ProcessRefreshKind::new().with_cmd(UpdateKind::OnlyIfNotSet),
    );
    if system.processes().is_empty() {
        return Liveness::Unknown;
    }
    // The presence folder as the processes see it (symbolic links resolved).
    let presence = std::fs::canonicalize(presence).unwrap_or_else(|_| presence.to_path_buf());
    let mut live = BTreeMap::new();
    for (pid, process) in system.processes() {
        let Some(name) = process.name().to_str() else {
            continue;
        };
        let cmd: Vec<&str> = process.cmd().iter().filter_map(|a| a.to_str()).collect();
        if !is_agy_process(name, &cmd) {
            continue;
        }
        let Ok(paths) = crate::session::open_files::open_file_paths(pid.as_u32()) else {
            return Liveness::Unknown;
        };
        live.extend(live_ids(&presence, &paths, pid.as_u32()));
    }
    Liveness::Known(live)
}

fn live_ids(presence: &Path, paths: &[PathBuf], pid: u32) -> Vec<(String, u32)> {
    paths
        .iter()
        .filter_map(|p| presence_id(presence, p).map(|id| (id, pid)))
        .collect()
}

#[cfg(test)]
pub(crate) mod test_support {
    //! Synthetic Antigravity stores: the schema and protobuf field numbers
    //! are those Antigravity CLI 1.6.1 wrote on a Mac (2026-12-19); the
    //! values are made up. No real store is committed: real ones hold the
    //! user's home path and system prompt.
    use rusqlite::Connection;
    use std::path::Path;

    pub(crate) fn varint(out: &mut Vec<u8>, mut v: u64) {
        loop {
            let byte = (v & 0x7f) as u8;
            v >>= 7;
            if v == 0 {
                out.push(byte);
                return;
            }
            out.push(byte | 0x80);
        }
    }

    pub(crate) fn varint_field(out: &mut Vec<u8>, field: u64, v: u64) {
        varint(out, field << 3);
        varint(out, v);
    }

    pub(crate) fn bytes_field(out: &mut Vec<u8>, field: u64, bytes: &[u8]) {
        varint(out, (field << 3) | 2);
        varint(out, bytes.len() as u64);
        out.extend_from_slice(bytes);
    }

    fn stamp(ms: i64) -> Vec<u8> {
        let mut t = Vec::new();
        varint_field(&mut t, 1, (ms / 1000) as u64);
        varint_field(&mut t, 2, ((ms % 1000) * 1_000_000) as u64);
        t
    }

    /// One step's `metadata`: its creation time and, for a tool step, the
    /// call.
    pub(crate) fn metadata(created_ms: i64, tool: Option<&str>) -> Vec<u8> {
        let mut m = Vec::new();
        bytes_field(&mut m, 1, &stamp(created_ms));
        varint_field(&mut m, 3, 2);
        if let Some(tool) = tool {
            let mut call = Vec::new();
            bytes_field(&mut call, 1, b"call_1000000000000000001");
            bytes_field(&mut call, 2, tool.as_bytes());
            bytes_field(&mut call, 3, b"{}");
            bytes_field(&mut m, 4, &call);
        }
        m
    }

    /// A user input's `step_payload`.
    pub(crate) fn prompt_payload(text: &str) -> Vec<u8> {
        let mut inner = Vec::new();
        bytes_field(&mut inner, 2, text.as_bytes());
        let mut p = Vec::new();
        varint_field(&mut p, 1, 14);
        varint_field(&mut p, 4, 3);
        bytes_field(&mut p, 19, &inner);
        p
    }

    pub(crate) fn workspace_blob(uri: &str) -> Vec<u8> {
        let mut ws = Vec::new();
        bytes_field(&mut ws, 1, uri.as_bytes());
        bytes_field(&mut ws, 2, uri.as_bytes());
        let mut b = Vec::new();
        bytes_field(&mut b, 1, &ws);
        b
    }

    /// A step: `(step_type, status, tool, prompt)`.
    pub(crate) type Step<'a> = (i64, i64, Option<&'a str>, Option<&'a str>);

    /// Writes `<home>/.gemini/antigravity-cli/conversations/<id>.db` with
    /// the 1.6.1 schema and `steps`, created a second apart from `t0_ms`.
    pub(crate) fn write_store(home: &Path, id: &str, workspace: &str, t0_ms: i64, steps: &[Step]) {
        let dir = super::conversations_root(home);
        std::fs::create_dir_all(&dir).unwrap();
        let conn = Connection::open(dir.join(format!("{id}.db"))).unwrap();
        conn.execute_batch(
            "CREATE TABLE `trajectory_meta` (`trajectory_id` text,`cascade_id` text,`trajectory_type` integer,`source` integer,PRIMARY KEY (`trajectory_id`));
             CREATE TABLE `steps` (`idx` integer,`step_type` integer NOT NULL DEFAULT 0,`status` integer NOT NULL DEFAULT 0,`has_subtrajectory` numeric NOT NULL DEFAULT false,`metadata` blob,`error_details` blob,`permissions` blob,`task_details` blob,`render_info` blob,`step_payload` blob,`step_format` integer NOT NULL DEFAULT 0,PRIMARY KEY (`idx`));
             CREATE INDEX `idx_steps_status` ON `steps`(`status`);
             CREATE INDEX `idx_steps_step_type` ON `steps`(`step_type`);
             CREATE TABLE `gen_metadata` (`idx` integer,`data` blob,`size` integer NOT NULL DEFAULT 0,PRIMARY KEY (`idx`));
             CREATE TABLE `executor_metadata` (`idx` integer,`data` blob,PRIMARY KEY (`idx`));
             CREATE TABLE `parent_references` (`idx` integer,`data` blob,PRIMARY KEY (`idx`));
             CREATE TABLE `trajectory_metadata_blob` (`id` text DEFAULT \"main\",`data` blob,PRIMARY KEY (`id`));
             CREATE TABLE `battle_mode_infos` (`idx` integer,`data` blob,PRIMARY KEY (`idx`));",
        )
        .unwrap();
        conn.execute(
            "INSERT INTO trajectory_meta VALUES ('5531ce47-0000-4000-8000-000000000001', ?1, 4, 17)",
            [id],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO trajectory_metadata_blob VALUES ('main', ?1)",
            [workspace_blob(&format!("file://{workspace}"))],
        )
        .unwrap();
        for (idx, (step_type, status, tool, prompt)) in steps.iter().enumerate() {
            let created = t0_ms + idx as i64 * 1000;
            let payload = prompt.map(prompt_payload);
            conn.execute(
                "INSERT INTO steps (idx, step_type, status, metadata, step_payload) VALUES (?1, ?2, ?3, ?4, ?5)",
                rusqlite::params![idx as i64, step_type, status, metadata(created, *tool), payload],
            )
            .unwrap();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::test_support::*;
    use super::*;
    use crate::session::enrichment::enrich_detected_sessions;

    const ID: &str = "a530a1a5-0000-4000-8000-000000000001";
    const T0: i64 = 1_797_700_000_000;

    fn live(ids: &[(&str, u32)]) -> Liveness {
        Liveness::Known(ids.iter().map(|(id, pid)| (id.to_string(), *pid)).collect())
    }

    fn card_of(steps: &[Step]) -> AgyCard {
        let tmp = tempfile::tempdir().unwrap();
        write_store(tmp.path(), ID, "/tmp/agy-probe", T0, steps);
        let detected = detect_with(tmp.path(), SystemTime::now(), &live(&[(ID, 4242)]));
        assert_eq!(detected.len(), 1);
        detected[0]
            .payload
            .as_ref()
            .unwrap()
            .get::<AgyCard>()
            .unwrap()
            .clone()
    }

    const PROMPT: Step = (14, 3, None, Some("Run this exact shell command: sleep 30"));
    const RESPONSE: Step = (15, 3, None, None);

    #[test]
    fn statuses_follow_the_last_step_as_1_6_1_wrote_them() {
        // a: a command running.
        let c = card_of(&[PROMPT, RESPONSE, (132, 2, Some("run_command"), None)]);
        assert_eq!(c.status, SessionStatus::Working);
        // b: a command waiting for approval.
        let c = card_of(&[PROMPT, RESPONSE, (132, 9, Some("run_command"), None)]);
        assert_eq!(c.status, SessionStatus::NeedsAttention);
        assert_eq!(c.pending_tool_name.as_deref(), Some("run_command"));
        // d: a question.
        let c = card_of(&[PROMPT, RESPONSE, (132, 9, Some("ask_question"), None)]);
        assert_eq!(c.status, SessionStatus::NeedsAttention);
        assert!(crate::session::is_question_tool(
            c.pending_tool_name.as_deref()
        ));
        // d2: a file write waiting for approval.
        let c = card_of(&[PROMPT, RESPONSE, (132, 9, Some("write_file"), None)]);
        assert_eq!(c.pending_tool_name.as_deref(), Some("write_file"));
        // c: declined, the turn ends.
        let c = card_of(&[PROMPT, RESPONSE, (132, 7, Some("run_command"), None)]);
        assert_eq!(c.status, SessionStatus::WaitingForInput);
        // e: the model answered.
        let c = card_of(&[
            PROMPT,
            RESPONSE,
            (132, 3, Some("run_command"), None),
            RESPONSE,
        ]);
        assert_eq!(c.status, SessionStatus::WaitingForInput);
        assert_eq!(c.messages, 3);
        // A tool done, the model not yet answered; a fresh prompt; a system
        // message mid-turn.
        let c = card_of(&[PROMPT, RESPONSE, (132, 3, Some("run_command"), None)]);
        assert_eq!(c.status, SessionStatus::Working);
        assert_eq!(card_of(&[PROMPT]).status, SessionStatus::Working);
        assert_eq!(
            card_of(&[PROMPT, (101, 3, None, None)]).status,
            SessionStatus::Working
        );
        // A status c9watch does not know.
        let c = card_of(&[PROMPT, (132, 5, Some("run_command"), None)]);
        assert_eq!(c.status, SessionStatus::Connecting);
        assert!(c.uncertain.is_some());
        // No step yet.
        assert_eq!(card_of(&[]).status, SessionStatus::WaitingForInput);
    }

    #[test]
    fn the_card_has_the_prompt_workspace_and_turn_start() {
        let tmp = tempfile::tempdir().unwrap();
        let second: Step = (14, 3, None, Some("second prompt"));
        write_store(
            tmp.path(),
            ID,
            "/tmp/agy%20probe",
            T0,
            &[
                PROMPT,
                RESPONSE,
                second,
                (132, 2, Some("run_command"), None),
            ],
        );
        let detected = detect_with(tmp.path(), SystemTime::now(), &live(&[(ID, 4242)]));
        let d = &detected[0];
        assert_eq!(d.cwd, PathBuf::from("/tmp/agy probe"));
        assert_eq!(d.pid, 4242);
        let card = d.payload.as_ref().unwrap().get::<AgyCard>().unwrap();
        assert_eq!(
            card.first_prompt.as_deref(),
            Some("Run this exact shell command: sleep 30")
        );
        assert_eq!(card.turn_started_at_ms, Some(T0 + 2000));
        let (sessions, _) =
            enrich_detected_sessions(detected, DetectionDiagnostics::default()).unwrap();
        let s = &sessions[0];
        assert_eq!(s.provider, SessionProvider::Antigravity);
        assert_eq!(s.status, SessionStatus::Working);
        assert_eq!(s.first_prompt, "Run this exact shell command: sleep 30");
        assert!(!s.can_open && !s.can_stop && !s.can_rename);
        assert!(!s.is_uncertain());
    }

    /// f and g: a killed agy leaves its running step, a clean exit its done
    /// response; neither holds the presence file, so neither is listed.
    #[test]
    fn only_conversations_an_agy_holds_open_are_listed() {
        let tmp = tempfile::tempdir().unwrap();
        let killed = "a530a1a5-0000-4000-8000-00000000000f";
        let exited = "d899c3dd-0000-4000-8000-00000000000a";
        write_store(
            tmp.path(),
            killed,
            "/tmp/agy-probe",
            T0,
            &[PROMPT, RESPONSE, (132, 2, Some("run_command"), None)],
        );
        write_store(
            tmp.path(),
            exited,
            "/tmp/agy-probe",
            T0,
            &[PROMPT, RESPONSE],
        );
        write_store(tmp.path(), ID, "/tmp/agy-probe", T0, &[PROMPT, RESPONSE]);
        let detected = detect_with(tmp.path(), SystemTime::now(), &live(&[(ID, 7)]));
        let ids: Vec<_> = detected
            .iter()
            .map(|d| d.session_id.clone().unwrap())
            .collect();
        assert_eq!(ids, [ID.to_string()]);
        assert!(detect_with(tmp.path(), SystemTime::now(), &live(&[])).is_empty());
    }

    #[test]
    fn without_open_files_recent_conversations_are_uncertain() {
        let tmp = tempfile::tempdir().unwrap();
        write_store(tmp.path(), ID, "/tmp/agy-probe", T0, &[PROMPT, RESPONSE]);
        let now = SystemTime::now();
        let detected = detect_with(tmp.path(), now, &Liveness::Unknown);
        assert_eq!(detected.len(), 1);
        let card = detected[0]
            .payload
            .as_ref()
            .unwrap()
            .get::<AgyCard>()
            .unwrap();
        assert_eq!(card.uncertain.as_deref(), Some(NO_LIVENESS));
        let later = now + Duration::from_secs(UNKNOWN_LIVENESS_WINDOW_SECS + 60);
        assert!(detect_with(tmp.path(), later, &Liveness::Unknown).is_empty());
    }

    #[test]
    fn a_store_that_is_not_sqlite_is_uncertain_and_named() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = conversations_root(tmp.path());
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join(format!("{ID}.db")),
            b"not a database at all, really",
        )
        .unwrap();
        let detected = detect_with(tmp.path(), SystemTime::now(), &live(&[(ID, 1)]));
        let card = detected[0]
            .payload
            .as_ref()
            .unwrap()
            .get::<AgyCard>()
            .unwrap();
        assert_eq!(card.status, SessionStatus::Connecting);
        assert_eq!(card.uncertain.as_deref(), Some(UNKNOWN_LAYOUT));
        assert_eq!(
            AntigravityAdapter
                .readable_root_problem(&dir, "")
                .as_deref(),
            Some(UNKNOWN_LAYOUT)
        );
        // An open but empty store: agy has not written yet.
        std::fs::write(dir.join(format!("{ID}.db")), b"").unwrap();
        let detected = detect_with(tmp.path(), SystemTime::now(), &live(&[(ID, 1)]));
        let card = detected[0]
            .payload
            .as_ref()
            .unwrap()
            .get::<AgyCard>()
            .unwrap();
        assert_eq!(card.status, SessionStatus::WaitingForInput);
        assert!(card.uncertain.is_none());
    }

    /// A clean exit checkpoints the log and removes `-wal` and `-shm`: the
    /// store is read without creating them, also under a folder whose name
    /// SQLite's URI syntax would cut (`#`, `?`, `%`).
    #[test]
    fn a_wal_store_without_side_files_is_read_in_place() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().join("odd #1 ?x %41");
        write_store(&home, ID, "/tmp/agy-probe", T0, &[PROMPT, RESPONSE]);
        let db = conversations_root(&home).join(format!("{ID}.db"));
        let conn = Connection::open(&db).unwrap();
        let mode: String = conn
            .query_row("PRAGMA journal_mode=WAL", [], |r| r.get(0))
            .unwrap();
        assert_eq!(mode, "wal");
        drop(conn);
        assert!(!side_file(&db, "-wal").exists() && !side_file(&db, "-shm").exists());
        let (card, cwd) = read_conversation(&db).unwrap().unwrap();
        assert_eq!(card.status, SessionStatus::WaitingForInput);
        assert_eq!(cwd.as_deref(), Some("/tmp/agy-probe"));
        assert!(!side_file(&db, "-wal").exists() && !side_file(&db, "-shm").exists());
    }

    #[test]
    fn nothing_is_read_without_antigravity_data() {
        let tmp = tempfile::tempdir().unwrap();
        assert!(detect_now(tmp.path()).is_empty());
        assert!(AntigravityAdapter.reference_ids(tmp.path(), "").is_empty());
        assert_eq!(
            AntigravityAdapter.reference_ids_checked(tmp.path(), ""),
            Ok(vec![])
        );
    }

    #[test]
    fn reference_ids_are_the_stores() {
        let tmp = tempfile::tempdir().unwrap();
        write_store(tmp.path(), ID, "/tmp/x", T0, &[PROMPT]);
        assert_eq!(AntigravityAdapter.reference_ids(tmp.path(), "a530"), [ID]);
        assert!(AntigravityAdapter
            .reference_ids(tmp.path(), "zz")
            .is_empty());
    }

    #[test]
    fn agy_processes_and_presence_files() {
        assert!(is_agy_process("agy", &["agy"]));
        assert!(is_agy_process("node", &["/Users/u/.local/bin/agy", "chat"]));
        assert!(!is_agy_process("agy", &["agy", "--bg-updater"]));
        assert!(!is_agy_process("agyx", &["agyx"]));
        let presence = Path::new("/h/.gemini/antigravity-cli/presence");
        let paths = [
            presence.join(format!("{ID}.lock")),
            presence.join("notes.txt"),
            PathBuf::from("/elsewhere/x.lock"),
        ];
        assert_eq!(live_ids(presence, &paths, 9), [(ID.to_string(), 9)]);
    }

    /// Real 1.6.1 blobs decode: the `metadata` of the run_command step that
    /// was running when agy was killed (f-killed, idx 17), cut after its
    /// call, and the workspace blob of a conversation (g-clean-exited). No
    /// home path is in either.
    #[test]
    fn real_1_6_1_blobs_decode() {
        let meta =
            hex("0a0c08e0cf99d90610c0c6ee8c02180222140a0563616c6c5f120b72756e5f636f6d6d616e64");
        assert_eq!(tool_name_of(&meta).as_deref(), Some("run_command"));
        assert_eq!(created_ms(&meta).map(|ms| ms / 1000), Some(1_797_679_072));
        let ws = hex("0a300a1566696c653a2f2f2f746d702f6167792d70726f6265121566696c653a2f2f2f746d702f6167792d70726f62651a00");
        assert_eq!(workspace_of(&ws).as_deref(), Some("/tmp/agy-probe"));
        let payload = hex("080e20039a010412026869");
        assert_eq!(prompt_of(&payload).as_deref(), Some("hi"));
        assert!(fields(&[0x0a, 0x05, 0x01]).is_none());
    }

    fn hex(s: &str) -> Vec<u8> {
        (0..s.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
            .collect()
    }
}
