//! Grok Build 2.x: the agent host bundled in Grok Build 2.0.9, read from
//! the published bundle (`xai-grok-agent-host.cjs`) without running it. No
//! real store has been read; what follows is that bundle's word.
//!
//! - `~/.grok/agent-host/sessions/<session id>/meta.json`:
//!   `{schemaVersion: 1, sessionId, createdAtMs, updatedAtMs?, title?,
//!   isArchived, workspacePaths?, latestRootBlobIdHex, ...}`
//!   (`session-meta.js`). Under the strict and custom sandbox profiles the
//!   store is elsewhere (`~/.grok/daemon/run/<profile>`) and is not read.
//! - `session.sqlite` next to it (rollback journal, `journal_mode =
//!   TRUNCATE`): `ItemTable` holds `agentHost:sessionManifest`, JSON with
//!   `manifestVersion` (1 or 2) and `latestRootBlobIdHex`; `cursorDiskKV`
//!   holds the root at `agentKv:blob:<hex>`. Manifest 1: the root is an
//!   `agent.v1.ConversationStateStructure`. Manifest 2: `u32 LE header
//!   length | JSON header | that message without its turns`. Its field 52,
//!   `last_run`, is a `TurnRunRecord` whose field 2 is the `TurnRunStatus`
//!   (0 unspecified, 1 running, 2 completed, 3 failed, 4 interrupted).
//! - `~/.grok/agent-host/data.sqlite` (WAL): `ItemTable` keys
//!   `agentHostDaemon:sessionHost:<session id>:<pid>` name the agent host
//!   process that serves a session. Which store the daemon keeps these in
//!   is read from the bundle, not seen: when the keys are not there, a
//!   running turn is not shown (it reads as a host that is gone).
//!
//! Status: `completed` is idle; `running` with a live agent host is
//! working, with none the session is not listed (its process is gone);
//! everything else, and a store c9watch cannot read, is uncertain (roadmap
//! M2). No record says the host waits for the user: approval prompts are
//! not on disk, so 2.x never shows `NeedsAttention`.
//!
//! The stores follow M8's rules: opened read-only and only while an agent
//! host process may run; never when that would create a `-wal` or `-shm`
//! file (symbolic links resolved first); a lock or a layout c9watch does
//! not know makes the source unreadable; one odd session does not stop the
//! rest; at most [`MAX_SESSIONS`] stores are opened per poll, and only
//! when they changed.

use super::{
    detected, plain_id, rfc3339, GrokCard, Processes, ACTIVE_WINDOW_SECS, IDLE_WINDOW_SECS,
};
use crate::session::source::{DetectedSession, SessionProvider};
use crate::session::SessionStatus;
use rusqlite::{types::ValueRef, Connection, OpenFlags};
use serde_json::Value;
use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, SystemTime};

/// Session stores read per poll (the most recently written first).
const MAX_SESSIONS: usize = 32;
/// Session folders listed.
const MAX_DIR_ENTRIES: usize = 4_096;
const MAX_META_BYTES: u64 = 256 * 1024;
const MAX_MANIFEST_BYTES: i64 = 64 * 1024;
const MAX_ROOT_BYTES: i64 = 4 << 20;
const MAX_HOST_KEYS: i64 = 4_096;
const BUSY_TIMEOUT: Duration = Duration::from_millis(200);
const MANIFEST_KEY: &str = "agentHost:sessionManifest";
const BLOB_PREFIX: &str = "agentKv:blob:";
const HOST_PREFIX: &str = "agentHostDaemon:sessionHost:";
/// `ConversationStateStructure.last_run`.
const LAST_RUN_FIELD: u64 = 52;
const RUNNING: u64 = 1;
const COMPLETED: u64 = 2;
/// A running turn with no write for this long is uncertain, as OpenCode's
/// (`opencode_db::STALE_CLAIM_MS`): the agent host commits a new root at
/// every checkpoint, but how often a long tool run or a prompt writes is
/// not known.
pub(crate) const STALE_RUN_MS: i64 = 10 * 60 * 1000;
pub(crate) const STALE_RUN: &str =
    "Grok Build has written nothing for this turn in over 10 minutes";

/// `~/.grok/agent-host/sessions` under `home` (the registry's second
/// `dataRoot`).
pub(crate) fn sessions_root(home: &Path) -> PathBuf {
    let entry = crate::harness::entry(SessionProvider::GrokBuild);
    crate::harness::data_roots(entry, home, None)
        .into_iter()
        .nth(1)
        .unwrap_or_else(|| home.join(".grok/agent-host/sessions"))
}

fn global_store(home: &Path) -> PathBuf {
    let root = sessions_root(home);
    root.parent().unwrap_or(home).join("data.sqlite")
}

/// Why a store cannot be read (roadmap M2 case (c)).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DbProblem {
    Locked,
    UnknownLayout,
    CannotOpen,
}

impl DbProblem {
    fn reason(self, store: &str) -> String {
        match self {
            Self::Locked => format!(
                "{store} is locked by another program; c9watch reads it again on the next check."
            ),
            Self::UnknownLayout => {
                format!("{store} has a Grok Build layout c9watch does not know.")
            }
            Self::CannotOpen => format!("{store} could not be opened."),
        }
    }
}

const SESSION_STORE: &str = "A Grok Build session store under ~/.grok/agent-host/sessions";
const HOST_STORE: &str = "~/.grok/agent-host/data.sqlite";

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

fn side_file(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}

/// The store at `path` opened read-only. `Ok(None)`: there is none, or
/// opening it would create its `-wal` and `-shm` files (a WAL database no
/// process has open). Symbolic links are resolved before the side files
/// are looked for: SQLite keeps them next to the real file.
fn open(path: &Path) -> Result<Option<Connection>, DbProblem> {
    let path = match std::fs::canonicalize(path) {
        Ok(resolved) => resolved,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(DbProblem::CannotOpen),
    };
    if !std::fs::metadata(&path).is_ok_and(|m| m.is_file()) {
        return Err(DbProblem::CannotOpen);
    }
    let mut header = Vec::with_capacity(20);
    std::fs::File::open(&path)
        .and_then(|f| f.take(20).read_to_end(&mut header))
        .map_err(|_| DbProblem::CannotOpen)?;
    if header.len() < 20 || &header[..16] != b"SQLite format 3\0" {
        return Err(DbProblem::UnknownLayout);
    }
    let wal = header[18] == 2 || header[19] == 2;
    if wal && !(side_file(&path, "-wal").is_file() && side_file(&path, "-shm").is_file()) {
        return Ok(None);
    }
    let conn = Connection::open_with_flags(
        &path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(problem)?;
    conn.busy_timeout(BUSY_TIMEOUT).map_err(problem)?;
    Ok(Some(conn))
}

/// The value of `key` in `table`, at most `limit` bytes. A value over the
/// limit, or of a type no store writes, is a layout c9watch does not know.
fn item(
    conn: &Connection,
    table: &str,
    key: &str,
    limit: i64,
) -> Result<Option<Vec<u8>>, DbProblem> {
    let sql = format!(
        "SELECT octet_length(value), CASE WHEN octet_length(value) <= ?2 THEN value END \
         FROM {table} WHERE key = ?1"
    );
    let mut stmt = conn.prepare(&sql).map_err(|e| match problem(e) {
        // No such table: not a store of this layout.
        DbProblem::CannotOpen => DbProblem::UnknownLayout,
        other => other,
    })?;
    let mut rows = stmt.query(rusqlite::params![key, limit]).map_err(problem)?;
    let Some(row) = rows.next().map_err(problem)? else {
        return Ok(None);
    };
    match row.get_ref(1).map_err(problem)? {
        ValueRef::Blob(bytes) | ValueRef::Text(bytes) => Ok(Some(bytes.to_vec())),
        _ => Err(DbProblem::UnknownLayout),
    }
}

/// One `TurnRunRecord`, as far as the status needs it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct TurnRun {
    pub(crate) status: u64,
    pub(crate) started_at_ms: Option<i64>,
}

// ── Protocol buffers, just enough ───────────────────────────────────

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

enum Field<'a> {
    Varint(u64),
    Bytes(&'a [u8]),
    Fixed,
}

/// Walks the fields of one message, in order, without keeping them (a
/// root of many small fields allocates nothing). An error: not a message
/// this reader can walk (a group, a truncated or overlong field).
fn walk<'a>(
    buf: &'a [u8],
    mut each: impl FnMut(u64, Field<'a>) -> Result<(), DbProblem>,
) -> Result<(), DbProblem> {
    let bad = DbProblem::UnknownLayout;
    let mut at = 0;
    while at < buf.len() {
        let key = varint(buf, &mut at).ok_or(bad)?;
        let field = match key & 7 {
            0 => Field::Varint(varint(buf, &mut at).ok_or(bad)?),
            1 | 5 => {
                at += if key & 7 == 1 { 8 } else { 4 };
                if at > buf.len() {
                    return Err(bad);
                }
                Field::Fixed
            }
            2 => {
                let len = usize::try_from(varint(buf, &mut at).ok_or(bad)?).map_err(|_| bad)?;
                let end = at
                    .checked_add(len)
                    .filter(|end| *end <= buf.len())
                    .ok_or(bad)?;
                let bytes = &buf[at..end];
                at = end;
                Field::Bytes(bytes)
            }
            _ => return Err(bad),
        };
        each(key >> 3, field)?;
    }
    Ok(())
}

/// `last_run` of a `ConversationStateStructure` (the last one, as a
/// decoder merges them). `Ok(None)`: the message has none.
pub(crate) fn last_run(structure: &[u8]) -> Result<Option<TurnRun>, DbProblem> {
    let mut record = None;
    walk(structure, |n, f| {
        if let (LAST_RUN_FIELD, Field::Bytes(b)) = (n, f) {
            record = Some(b);
        }
        Ok(())
    })?;
    let Some(record) = record else {
        return Ok(None);
    };
    let mut run = TurnRun::default();
    walk(record, |n, f| {
        match (n, f) {
            (2, Field::Varint(v)) => run.status = v,
            (3, Field::Varint(v)) => run.started_at_ms = i64::try_from(v).ok(),
            (2 | 3, _) => return Err(DbProblem::UnknownLayout),
            _ => {}
        }
        Ok(())
    })?;
    Ok(Some(run))
}

/// The message inside a root of manifest version `version`.
fn structure_of(root: &[u8], version: u64) -> Result<&[u8], DbProblem> {
    match version {
        1 => Ok(root),
        2 => {
            let len: [u8; 4] = root
                .get(..4)
                .and_then(|b| b.try_into().ok())
                .ok_or(DbProblem::UnknownLayout)?;
            let end = 4usize
                .checked_add(u32::from_le_bytes(len) as usize)
                .filter(|end| *end <= root.len())
                .ok_or(DbProblem::UnknownLayout)?;
            let header: Value =
                serde_json::from_slice(&root[4..end]).map_err(|_| DbProblem::UnknownLayout)?;
            if header.get("version").and_then(Value::as_u64) != Some(1) {
                return Err(DbProblem::UnknownLayout);
            }
            Ok(&root[end..])
        }
        _ => Err(DbProblem::UnknownLayout),
    }
}

/// The last turn record of the session store at `path`. `Ok(None)` with no
/// manifest or no `last_run` yet.
fn read_last_run(path: &Path) -> Result<Option<TurnRun>, DbProblem> {
    let Some(conn) = open(path)? else {
        return Err(DbProblem::CannotOpen);
    };
    let Some(manifest) = item(&conn, "ItemTable", MANIFEST_KEY, MAX_MANIFEST_BYTES)? else {
        return Ok(None);
    };
    let manifest: Value =
        serde_json::from_slice(&manifest).map_err(|_| DbProblem::UnknownLayout)?;
    let version = manifest
        .get("manifestVersion")
        .and_then(Value::as_u64)
        .ok_or(DbProblem::UnknownLayout)?;
    let hex = manifest
        .get("latestRootBlobIdHex")
        .and_then(Value::as_str)
        .filter(|h| !h.is_empty() && h.len() <= 128 && h.bytes().all(|b| b.is_ascii_hexdigit()))
        .ok_or(DbProblem::UnknownLayout)?;
    let root = item(
        &conn,
        "cursorDiskKV",
        &format!("{BLOB_PREFIX}{hex}"),
        MAX_ROOT_BYTES,
    )?
    .ok_or(DbProblem::UnknownLayout)?;
    last_run(structure_of(&root, version)?)
}

/// Session id → the pids of the agent hosts that say they serve it.
fn host_pids(home: &Path) -> Result<HashMap<String, Vec<u32>>, DbProblem> {
    let Some(conn) = open(&global_store(home))? else {
        // No store, or a WAL store no process has open: no host serves.
        return Ok(HashMap::new());
    };
    let mut stmt = conn
        .prepare("SELECT key FROM ItemTable WHERE key >= ?1 AND key < ?2 LIMIT ?3")
        .map_err(|e| match problem(e) {
            DbProblem::CannotOpen => DbProblem::UnknownLayout,
            other => other,
        })?;
    // `;` follows `:`: every key under the prefix.
    let end = format!("{};", HOST_PREFIX.trim_end_matches(':'));
    let keys = stmt
        .query_map(rusqlite::params![HOST_PREFIX, end, MAX_HOST_KEYS], |row| {
            row.get::<_, String>(0)
        })
        .map_err(problem)?;
    let mut hosts: HashMap<String, Vec<u32>> = HashMap::new();
    for key in keys {
        let key = key.map_err(problem)?;
        let mut parts = key[HOST_PREFIX.len()..].split(':');
        // One key c9watch cannot read is left out.
        if let (Some(id), Some(Ok(pid))) = (parts.next(), parts.next().map(str::parse::<u32>)) {
            hosts.entry(id.to_string()).or_default().push(pid);
        }
    }
    Ok(hosts)
}

/// What `meta.json` gives.
#[derive(Debug, Clone)]
struct Meta {
    id: String,
    cwd: String,
    title: Option<String>,
    created_at_ms: Option<i64>,
    /// The later of `updatedAtMs` and the store's last write.
    written_ms: i64,
}

fn read_meta(dir: &Path, id: &str) -> Option<Meta> {
    let mut bytes = Vec::new();
    std::fs::File::open(dir.join("meta.json"))
        .ok()?
        .take(MAX_META_BYTES)
        .read_to_end(&mut bytes)
        .ok()?;
    let meta: Value = serde_json::from_slice(&bytes).ok()?;
    if meta.get("schemaVersion").and_then(Value::as_u64) != Some(1)
        || meta.get("sessionId").and_then(Value::as_str) != Some(id)
        || meta.get("isArchived").and_then(Value::as_bool) == Some(true)
    {
        return None;
    }
    let ms = |key: &str| meta.get(key).and_then(Value::as_i64);
    let store_ms = std::fs::metadata(dir.join("session.sqlite"))
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok())
        .and_then(|d| i64::try_from(d.as_millis()).ok());
    Some(Meta {
        id: id.to_string(),
        cwd: meta
            .get("workspacePaths")
            .and_then(Value::as_array)
            .and_then(|p| p.first())
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
        title: meta
            .get("title")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .map(str::to_string),
        created_at_ms: ms("createdAtMs"),
        written_ms: [ms("updatedAtMs"), ms("createdAtMs"), store_ms]
            .into_iter()
            .flatten()
            .max()?,
    })
}

/// The later modification time of a session folder's `meta.json` and
/// `session.sqlite` (ms), or `None` when it has neither. `meta.json` is
/// rewritten with `updatedAtMs`, so a session written recently has a recent
/// time here.
fn folder_written_ms(dir: &Path) -> Option<i64> {
    ["meta.json", "session.sqlite"]
        .iter()
        .filter_map(|name| std::fs::metadata(dir.join(name)).ok()?.modified().ok())
        .filter_map(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok())
        .filter_map(|d| i64::try_from(d.as_millis()).ok())
        .max()
}

/// Every 2.x session id under `home`, read from folder names only.
pub(crate) fn session_ids(home: &Path) -> Vec<String> {
    std::fs::read_dir(sessions_root(home))
        .into_iter()
        .flatten()
        .flatten()
        .take(MAX_DIR_ENTRIES)
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .filter_map(|e| e.file_name().to_str().map(str::to_string))
        .filter(|id| plain_id(id))
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FileStamp {
    len: u64,
    modified: Option<SystemTime>,
}

fn stamp(path: &Path) -> Option<FileStamp> {
    let meta = std::fs::metadata(path).ok()?;
    Some(FileStamp {
        len: meta.len(),
        modified: meta.modified().ok(),
    })
}

/// [`read_last_run`] from the cache while the store is unchanged. While its
/// rollback journal is not empty a write is under way: the last answer is
/// kept, or with none the store counts as locked.
fn cached_last_run(path: &Path) -> Result<Option<TurnRun>, DbProblem> {
    type Cache = HashMap<PathBuf, (Option<FileStamp>, Result<Option<TurnRun>, DbProblem>)>;
    static CACHE: LazyLock<Mutex<Cache>> = LazyLock::new(|| Mutex::new(HashMap::new()));
    let now = stamp(path);
    let journal_busy = std::fs::metadata(side_file(path, "-journal")).is_ok_and(|m| m.len() > 0);
    let mut cache = CACHE.lock().map_err(|_| DbProblem::CannotOpen)?;
    if let Some((was, result)) = cache.get(path) {
        if journal_busy || *was == now {
            return *result;
        }
    }
    if journal_busy {
        return Err(DbProblem::Locked);
    }
    let result = read_last_run(path);
    if cache.len() >= 256 {
        cache.clear();
    }
    cache.insert(path.to_path_buf(), (now, result));
    result
}

fn status_name(status: u64) -> String {
    match status {
        0 => "unspecified".into(),
        3 => "failed".into(),
        4 => "interrupted".into(),
        other => format!("{other}, which c9watch does not know"),
    }
}

/// The live 2.x sessions under `home` at `now_ms`.
pub(crate) fn detect(
    home: &Path,
    now_ms: i64,
    processes: &Processes,
    problems: &mut Vec<String>,
) -> Vec<DetectedSession> {
    // M8: with no agent host running, the stores are not opened at all.
    if !processes.agent_host_may_run() {
        return Vec::new();
    }
    let root = sessions_root(home);
    // File times first (no file is read), so a poll reads the `meta.json`
    // of at most the sessions it may list.
    let mut recent: Vec<(i64, String)> = session_ids(home)
        .into_iter()
        .filter_map(|id| Some((folder_written_ms(&root.join(&id))?, id)))
        .filter(|(ms, _)| now_ms - ms < ACTIVE_WINDOW_SECS as i64 * 1000)
        .collect();
    recent.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    recent.truncate(MAX_SESSIONS);
    let mut metas: Vec<Meta> = recent
        .into_iter()
        .filter_map(|(_, id)| read_meta(&root.join(&id), &id))
        .filter(|m| now_ms - m.written_ms < ACTIVE_WINDOW_SECS as i64 * 1000)
        .collect();
    metas.sort_by(|a, b| b.written_ms.cmp(&a.written_ms).then(a.id.cmp(&b.id)));
    metas.truncate(MAX_SESSIONS);
    let mut hosts: Option<Result<HashMap<String, Vec<u32>>, DbProblem>> = None;
    let mut sessions = Vec::new();
    for meta in metas {
        let age_ms = now_ms - meta.written_ms;
        let idle_window = age_ms < IDLE_WINDOW_SECS as i64 * 1000;
        let mut card = GrokCard {
            status: SessionStatus::WaitingForInput,
            uncertain: None,
            title: meta.title.clone(),
            model: None,
            modified: rfc3339(meta.written_ms),
            turn_started_at_ms: None,
            pending_tool_name: None,
            ended_with_error: false,
            turns: 0,
        };
        match cached_last_run(&root.join(&meta.id).join("session.sqlite")) {
            Ok(Some(run)) if run.status == COMPLETED => {
                if !idle_window {
                    continue;
                }
            }
            Ok(Some(run)) if run.status == RUNNING => {
                let hosts = hosts.get_or_insert_with(|| host_pids(home));
                match hosts {
                    Ok(hosts) => {
                        let served = hosts.get(&meta.id).is_some_and(|pids| {
                            pids.iter().any(|p| processes.serves(*p, meta.written_ms))
                        });
                        if !served {
                            // The host that ran the turn is gone.
                            continue;
                        }
                        card.status = SessionStatus::Working;
                        card.turn_started_at_ms = run.started_at_ms;
                        if age_ms > STALE_RUN_MS {
                            // A host that outlived a dead turn would keep
                            // it Working for hours.
                            card.uncertain = Some(STALE_RUN.into());
                        }
                    }
                    Err(e) => {
                        card.uncertain = Some(e.reason(HOST_STORE));
                    }
                }
            }
            Ok(Some(run)) => {
                if !idle_window {
                    continue;
                }
                card.ended_with_error = run.status == 3;
                card.uncertain = Some(format!(
                    "a Grok Build turn record with the status {}",
                    status_name(run.status)
                ));
            }
            Ok(None) => {
                if !idle_window {
                    continue;
                }
                card.uncertain = Some("no Grok Build turn record yet".into());
            }
            Err(e) => {
                let reason = e.reason(SESSION_STORE);
                problems.push(reason.clone());
                card.uncertain = Some(reason);
            }
        }
        sessions.push(detected(
            meta.id.clone(),
            &meta.cwd,
            meta.created_at_ms,
            card,
        ));
    }
    if let Some(Err(e)) = hosts {
        problems.push(e.reason(HOST_STORE));
    }
    sessions
}

#[cfg(test)]
pub(crate) mod test_support {
    use super::*;

    fn put_varint(out: &mut Vec<u8>, mut v: u64) {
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
        put_varint(out, field << 3);
        put_varint(out, v);
    }

    pub(crate) fn bytes_field(out: &mut Vec<u8>, field: u64, bytes: &[u8]) {
        put_varint(out, (field << 3) | 2);
        put_varint(out, bytes.len() as u64);
        out.extend_from_slice(bytes);
    }

    /// `TurnRunRecord` from the fixture's `lastRun`.
    pub(crate) fn turn_run(last_run: &Value) -> Vec<u8> {
        let mut out = Vec::new();
        if let Some(id) = last_run["runId"].as_str() {
            bytes_field(&mut out, 1, id.as_bytes());
        }
        let status = last_run["status"].as_u64().unwrap();
        if status != 0 {
            varint_field(&mut out, 2, status);
        }
        for (field, key) in [(3, "startedAtMs"), (4, "finishedAtMs"), (5, "attemptCount")] {
            if let Some(v) = last_run[key].as_u64() {
                varint_field(&mut out, field, v);
            }
        }
        out
    }

    /// A root of manifest `version` whose message holds `last_run` only.
    pub(crate) fn root(version: u64, header: &Value, last_run: Option<&Value>) -> Vec<u8> {
        let mut structure = Vec::new();
        if let Some(run) = last_run {
            bytes_field(&mut structure, LAST_RUN_FIELD, &turn_run(run));
        }
        if version == 1 {
            return structure;
        }
        let header = serde_json::to_vec(header).unwrap();
        let mut out = (header.len() as u32).to_le_bytes().to_vec();
        out.extend(header);
        out.extend(structure);
        out
    }

    pub(crate) fn kv_store(path: &Path, items: &[(&str, &str, Vec<u8>)]) {
        let conn = Connection::open(path).unwrap();
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS ItemTable (key TEXT UNIQUE ON CONFLICT REPLACE, value BLOB);
             CREATE TABLE IF NOT EXISTS cursorDiskKV (key TEXT UNIQUE ON CONFLICT REPLACE, value BLOB);",
        )
        .unwrap();
        for (table, key, value) in items {
            conn.execute(
                &format!("INSERT INTO {table} (key, value) VALUES (?1, ?2)"),
                rusqlite::params![key, value],
            )
            .unwrap();
        }
    }

    /// Writes one 2.x session of the fixture's shape under `home`: `meta`,
    /// `manifest`, `root` and `hostKeys`.
    pub(crate) fn write_v2_fixture(home: &Path, v2: &Value) {
        let id = v2["sessionId"].as_str().unwrap();
        let dir = sessions_root(home).join(id);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("meta.json"),
            serde_json::to_string(&v2["meta"]).unwrap(),
        )
        .unwrap();
        let manifest = &v2["manifest"];
        let version = manifest["manifestVersion"].as_u64().unwrap();
        let hex = manifest["latestRootBlobIdHex"].as_str().unwrap();
        let blob = format!("{BLOB_PREFIX}{hex}");
        let root_bytes = root(
            version,
            &v2["root"]["header"],
            Some(&v2["root"]["lastRun"]).filter(|r| !r.is_null()),
        );
        kv_store(
            &dir.join("session.sqlite"),
            &[
                (
                    "ItemTable",
                    MANIFEST_KEY,
                    serde_json::to_vec(manifest).unwrap(),
                ),
                ("cursorDiskKV", &blob, root_bytes),
            ],
        );
        let hosts: Vec<(&str, &str, Vec<u8>)> = v2["hostKeys"]
            .as_array()
            .map(|keys| {
                keys.iter()
                    .map(|k| ("ItemTable", k.as_str().unwrap(), b"0".to_vec()))
                    .collect()
            })
            .unwrap_or_default();
        kv_store(&global_store(home), &hosts);
        // The folder's write times are the fixture's, not the test's.
        let written_ms = v2["meta"]["updatedAtMs"]
            .as_u64()
            .or(v2["meta"]["createdAtMs"].as_u64())
            .unwrap();
        set_mtime(&dir.join("session.sqlite"), written_ms);
        set_mtime(&dir.join("meta.json"), written_ms);
    }

    /// Sets the modification time of `path` to `ms`.
    pub(crate) fn set_mtime(path: &Path, ms: u64) {
        std::fs::File::options()
            .write(true)
            .open(path)
            .unwrap()
            .set_modified(SystemTime::UNIX_EPOCH + Duration::from_millis(ms))
            .unwrap();
    }

    /// A 2.x session `id` written `ago_ms` before `now_ms` whose last turn
    /// has `status`, served by the agent host `host_pid` when given.
    pub(crate) fn write_v2_session(
        home: &Path,
        id: &str,
        now_ms: i64,
        ago_ms: i64,
        status: Option<u64>,
        host_pid: Option<u32>,
    ) {
        let v2 = serde_json::json!({
            "sessionId": id,
            "meta": {"schemaVersion": 1, "sessionId": id, "origin": "host-native",
                "createdAtMs": now_ms - ago_ms - 60_000, "updatedAtMs": now_ms - ago_ms,
                "isArchived": false, "workspacePaths": ["/tmp/grok-agent-host-fixture"],
                "latestRootBlobIdHex": "00ab"},
            "manifest": {"manifestVersion": 2, "latestRootBlobIdHex": "00ab"},
            "root": {"header": {"version": 1},
                "lastRun": status.map(|s| serde_json::json!({"status": s,
                    "startedAtMs": now_ms - ago_ms - 1_000}))},
            "hostKeys": host_pid.map(|p| vec![format!("{HOST_PREFIX}{id}:{p}")]),
        });
        write_v2_fixture(home, &v2);
    }
}

#[cfg(test)]
mod tests {
    use super::test_support::*;
    use super::*;
    use crate::session::adapters::grok_build::test_support::processes;
    use serde_json::json;

    const NOW: i64 = 1_800_000_000_000;
    const HOST: u32 = 7_001;

    fn host_running() -> Processes {
        processes(&[(HOST, 1, true)])
    }

    fn cards(home: &Path, procs: &Processes) -> (Vec<(String, GrokCard)>, Vec<String>) {
        let mut problems = Vec::new();
        let found = detect(home, NOW, procs, &mut problems)
            .into_iter()
            .map(|d| {
                let card = d
                    .payload
                    .as_ref()
                    .unwrap()
                    .get::<GrokCard>()
                    .unwrap()
                    .clone();
                (d.session_id.unwrap(), card)
            })
            .collect();
        (found, problems)
    }

    #[test]
    fn the_last_turn_record_gives_the_status() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path();
        write_v2_session(home, "done", NOW, 60_000, Some(COMPLETED), None);
        write_v2_session(home, "running", NOW, 5_000, Some(RUNNING), Some(HOST));
        write_v2_session(home, "orphan", NOW, 5_000, Some(RUNNING), Some(HOST + 1));
        write_v2_session(home, "failed", NOW, 5_000, Some(3), None);
        write_v2_session(home, "new", NOW, 5_000, None, None);
        write_v2_session(home, "old-idle", NOW, 31 * 60_000, Some(COMPLETED), None);
        let (found, problems) = cards(home, &host_running());
        assert!(problems.is_empty(), "{problems:?}");
        let get = |id: &str| found.iter().find(|(i, _)| i == id).map(|(_, c)| c);
        assert_eq!(get("done").unwrap().status, SessionStatus::WaitingForInput);
        assert_eq!(get("done").unwrap().uncertain, None);
        let running = get("running").unwrap();
        assert_eq!(running.status, SessionStatus::Working);
        assert_eq!(running.turn_started_at_ms, Some(NOW - 6_000));
        // Its host is gone (the pid runs no agent host).
        assert!(get("orphan").is_none());
        assert_eq!(
            get("failed").unwrap().uncertain.as_deref(),
            Some("a Grok Build turn record with the status failed")
        );
        assert!(get("failed").unwrap().ended_with_error);
        assert_eq!(
            get("new").unwrap().uncertain.as_deref(),
            Some("no Grok Build turn record yet")
        );
        assert!(get("old-idle").is_none());
        // With no agent host running, nothing is opened or listed.
        let (none, _) = cards(home, &processes(&[(HOST, 1, false)]));
        assert!(none.is_empty());
    }

    /// A running turn with no write for over 10 minutes is uncertain (its
    /// host may have outlived the turn); under 10 minutes it is Working. A
    /// host pid that started after the session's last write is another
    /// process: the turn is not shown.
    #[test]
    fn a_long_silent_turn_is_uncertain_and_a_reused_host_pid_does_not_serve() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path();
        write_v2_session(
            home,
            "busy",
            NOW,
            STALE_RUN_MS - 60_000,
            Some(RUNNING),
            Some(HOST),
        );
        write_v2_session(
            home,
            "silent",
            NOW,
            STALE_RUN_MS + 60_000,
            Some(RUNNING),
            Some(HOST),
        );
        let (found, _) = cards(home, &host_running());
        let get = |id: &str| found.iter().find(|(i, _)| i == id).map(|(_, c)| c.clone());
        let busy = get("busy").unwrap();
        assert_eq!(
            (busy.status, busy.uncertain),
            (SessionStatus::Working, None)
        );
        let silent = get("silent").unwrap();
        assert_eq!(silent.status, SessionStatus::Working);
        assert_eq!(silent.uncertain.as_deref(), Some(STALE_RUN));

        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path();
        write_v2_session(home, "s", NOW, 60_000, Some(RUNNING), Some(HOST));
        let written_secs = ((NOW - 60_000) / 1000) as u64;
        // A `node` daemon (no agent host name) that started before the write.
        let (found, _) = cards(
            home,
            &processes(&[(HOST, written_secs - 30, false), (1, 1, true)]),
        );
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].1.status, SessionStatus::Working);
        // The pid now belongs to a process started after the write.
        let (found, _) = cards(home, &processes(&[(HOST, written_secs + 30, true)]));
        assert!(found.is_empty(), "{found:?}");
    }

    /// At most 32 sessions are listed, the most recently written, chosen by
    /// file times before any `meta.json` is read.
    #[test]
    fn the_newest_sessions_are_listed_by_file_time() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path();
        for i in 0..40i64 {
            write_v2_session(
                home,
                &format!("s{i:02}"),
                NOW,
                1_000 + i * 1_000,
                Some(COMPLETED),
                None,
            );
        }
        let (found, _) = cards(home, &host_running());
        assert_eq!(found.len(), MAX_SESSIONS);
        assert!(found.iter().all(|(id, _)| id.as_str() < "s32"), "{found:?}");
    }

    /// The cut to [`MAX_SESSIONS`] comes before any `meta.json` is read: a
    /// 33rd folder by file time is not read, even when its `meta.json`
    /// says it was written last.
    #[test]
    fn a_folder_past_the_newest_32_by_file_time_is_not_read() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path();
        for i in 0..32i64 {
            write_v2_session(
                home,
                &format!("s{i:02}"),
                NOW,
                10_000 + i * 1_000,
                Some(COMPLETED),
                None,
            );
        }
        // Its meta says 1 s ago; its files say 2 hours ago.
        write_v2_session(home, "late", NOW, 1_000, Some(COMPLETED), None);
        let dir = sessions_root(home).join("late");
        let old = (NOW - 2 * 3_600_000) as u64;
        set_mtime(&dir.join("meta.json"), old);
        set_mtime(&dir.join("session.sqlite"), old);
        let (found, _) = cards(home, &host_running());
        assert_eq!(found.len(), MAX_SESSIONS);
        assert!(found.iter().all(|(id, _)| id != "late"), "{found:?}");
    }

    #[test]
    fn archived_odd_and_stale_sessions_are_left_out() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path();
        write_v2_session(home, "kept", NOW, 1_000, Some(COMPLETED), None);
        write_v2_session(home, "archived", NOW, 1_000, Some(COMPLETED), None);
        let meta = sessions_root(home).join("archived/meta.json");
        let mut value: Value = serde_json::from_slice(&std::fs::read(&meta).unwrap()).unwrap();
        value["isArchived"] = json!(true);
        std::fs::write(&meta, value.to_string()).unwrap();
        // An odd folder: no meta, a meta of another schema.
        std::fs::create_dir_all(sessions_root(home).join("no-meta")).unwrap();
        write_v2_session(home, "schema-9", NOW, 1_000, Some(COMPLETED), None);
        let meta = sessions_root(home).join("schema-9/meta.json");
        let mut value: Value = serde_json::from_slice(&std::fs::read(&meta).unwrap()).unwrap();
        value["schemaVersion"] = json!(9);
        std::fs::write(&meta, value.to_string()).unwrap();
        write_v2_session(
            home,
            "too-old",
            NOW,
            5 * 3_600_000,
            Some(RUNNING),
            Some(HOST),
        );
        let (found, problems) = cards(home, &host_running());
        let ids: Vec<_> = found.iter().map(|(id, _)| id.as_str()).collect();
        assert_eq!(ids, ["kept"]);
        assert!(problems.is_empty());
    }

    #[test]
    fn a_store_of_another_layout_is_uncertain_and_a_problem() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path();
        write_v2_session(home, "s", NOW, 1_000, Some(COMPLETED), None);
        let store = sessions_root(home).join("s/session.sqlite");
        std::fs::remove_file(&store).unwrap();
        kv_store(
            &store,
            &[(
                "ItemTable",
                MANIFEST_KEY,
                br#"{"manifestVersion": 3, "latestRootBlobIdHex": "00ab"}"#.to_vec(),
            )],
        );
        set_mtime(&store, (NOW - 1_000) as u64);
        let (found, problems) = cards(home, &host_running());
        assert_eq!(found.len(), 1);
        let reason = found[0].1.uncertain.clone().unwrap();
        assert!(reason.contains("layout c9watch does not know"), "{reason}");
        assert_eq!(problems, [reason]);
        // A file that is not SQLite.
        std::fs::write(&store, b"not a database at all, not twenty bytes").unwrap();
        assert_eq!(read_last_run(&store), Err(DbProblem::UnknownLayout));
    }

    #[test]
    fn a_write_under_way_keeps_the_last_answer() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path();
        write_v2_session(home, "s", NOW, 1_000, Some(COMPLETED), None);
        let store = sessions_root(home).join("s/session.sqlite");
        assert_eq!(cached_last_run(&store).unwrap().unwrap().status, COMPLETED);
        std::fs::write(side_file(&store, "-journal"), b"busy").unwrap();
        std::fs::write(&store, b"changed while the journal is hot").unwrap();
        assert_eq!(cached_last_run(&store).unwrap().unwrap().status, COMPLETED);
        let other = sessions_root(home).join("never-read.sqlite");
        std::fs::write(side_file(&other, "-journal"), b"busy").unwrap();
        assert_eq!(cached_last_run(&other), Err(DbProblem::Locked));
    }

    #[cfg(unix)]
    #[test]
    fn a_wal_store_without_its_side_files_is_never_opened() {
        let tmp = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
        let real = tmp.path().join("real");
        std::fs::create_dir_all(&real).unwrap();
        let db = real.join("data.sqlite");
        {
            let conn = Connection::open(&db).unwrap();
            conn.pragma_update(None, "journal_mode", "WAL").unwrap();
            conn.execute_batch("CREATE TABLE ItemTable (key TEXT, value BLOB);")
                .unwrap();
        }
        assert!(!side_file(&db, "-wal").exists());
        // Through a link to the folder: the side files are looked for next
        // to the real file.
        let link = tmp.path().join("link");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        assert!(open(&link.join("data.sqlite")).unwrap().is_none());
        assert!(!side_file(&db, "-wal").exists() && !side_file(&db, "-shm").exists());
        assert!(!side_file(&link.join("data.sqlite"), "-wal").exists());
        assert!(open(&real.join("missing.sqlite")).unwrap().is_none());
    }

    #[test]
    fn a_locked_host_store_makes_a_running_turn_uncertain() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path();
        write_v2_session(home, "s", NOW, 1_000, Some(RUNNING), Some(HOST));
        let writer = Connection::open(global_store(home)).unwrap();
        writer.execute_batch("BEGIN EXCLUSIVE;").unwrap();
        let (found, problems) = cards(home, &host_running());
        writer.execute_batch("COMMIT;").unwrap();
        assert_eq!(found.len(), 1);
        let reason = found[0].1.uncertain.clone().unwrap();
        assert!(
            reason.starts_with("~/.grok/agent-host/data.sqlite is locked"),
            "{reason}"
        );
        assert_eq!(problems, [reason]);
    }

    #[test]
    fn protocol_buffers_are_walked_and_odd_ones_refused() {
        let run = json!({"runId": "r", "status": 1, "startedAtMs": 1_700_000_000_000u64,
            "finishedAtMs": 1_700_000_000_500u64, "attemptCount": 1});
        let mut structure = Vec::new();
        // Fields before and after are skipped; the last `last_run` counts.
        bytes_field(&mut structure, 1, b"x");
        varint_field(&mut structure, 7, 300);
        structure.extend([0x0d, 1, 2, 3, 4]); // field 1, fixed32
        bytes_field(
            &mut structure,
            LAST_RUN_FIELD,
            &turn_run(&json!({"status": 2})),
        );
        bytes_field(&mut structure, LAST_RUN_FIELD, &turn_run(&run));
        assert_eq!(
            last_run(&structure).unwrap(),
            Some(TurnRun {
                status: 1,
                started_at_ms: Some(1_700_000_000_000)
            })
        );
        assert_eq!(last_run(&[]).unwrap(), None);
        // Truncated, overlong and group fields.
        assert_eq!(last_run(&[0x0a, 5, 1]), Err(DbProblem::UnknownLayout));
        let overlong = [[0x08].as_slice(), &[0xff; 11]].concat();
        assert_eq!(last_run(&overlong), Err(DbProblem::UnknownLayout));
        assert_eq!(last_run(&[0x0b]), Err(DbProblem::UnknownLayout));
        // A status that is not a number.
        let mut odd = Vec::new();
        let mut inner = Vec::new();
        bytes_field(&mut inner, 2, b"RUNNING");
        bytes_field(&mut odd, LAST_RUN_FIELD, &inner);
        assert_eq!(last_run(&odd), Err(DbProblem::UnknownLayout));
        // Version 2 roots: a header, then the message.
        let v2 = root(2, &json!({"version": 1}), Some(&run));
        assert_eq!(
            last_run(structure_of(&v2, 2).unwrap())
                .unwrap()
                .unwrap()
                .status,
            1
        );
        let bad = root(2, &json!({"version": 2}), Some(&run));
        assert_eq!(structure_of(&bad, 2), Err(DbProblem::UnknownLayout));
        assert_eq!(
            structure_of(&[9, 0, 0, 0, b'{'], 2),
            Err(DbProblem::UnknownLayout)
        );
        assert_eq!(structure_of(&v2, 3), Err(DbProblem::UnknownLayout));
    }
}
