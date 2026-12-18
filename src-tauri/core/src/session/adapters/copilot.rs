//! GitHub Copilot CLI (roadmap M9): one folder per session under
//! `~/.copilot/session-state/<session-id>/`, whose `events.jsonl` is the
//! session's event log. Read only; preview, not verified.
//!
//! Where this comes from. The location is GitHub's documentation
//! (docs.github.com, "GitHub Copilot CLI configuration directory" and
//! "About GitHub Copilot CLI session data", read 2026-12-04). The record
//! shape is the session event schema shipped in the npm package
//! `@github/copilot` 1.0.121 (`schemas/session-events.schema.json` and
//! `copilot-sdk/generated/session-events.d.ts`), read without running it.
//! The tests use a synthetic fixture (`tests/fixtures/copilot-synthetic.json`)
//! and, since 2026-12-18, real 1.0.128 logs written by the real CLI against
//! a stub model (`tests/fixtures/copilot-real/1.0.128`, see its README);
//! the corpus has none yet (`corpusDir: null` in the harness registry).
//!
//! Each line is `{type, data, id, timestamp, parentId, agentId?, ...}`.
//! Events the schema marks `ephemeral` are "not persisted to the session
//! event log on disk" (among them `session.idle`, `assistant.idle` and
//! `user_input.requested`), so the status reads only these:
//!
//! - `user.message`, `assistant.turn_start`, a pending
//!   `tool.execution_start` or an `assistant.message` with tool requests:
//!   working;
//! - `assistant.turn_end` after a message with no tool request, `abort`,
//!   `session.task_complete` or `session.error`: the turn ended (idle;
//!   `session.error` also marks the turn as ended with an error);
//! - a pending `ask_user` tool: needs the user;
//! - a `permission.requested` with no `permission.completed` for its
//!   `requestId`: needs the user. From 1.0.128 on at once (the real log
//!   writes no request for a command a rule or `--allow-all-tools`
//!   approves); for an older or unknown version only once it has been open
//!   for 35 s, working before (the schema does not say whether such
//!   requests are written). One with `resolvedByHook: true` asks nothing. `abort`, `session.error`, a
//!   main-agent `assistant.turn_end` or a new `user.message` ends every
//!   request still open;
//! - `session.shutdown`: the session ended, no row;
//! - `session.start`, `session.resume`: idle, nothing pending.
//!
//! Events of a subagent (with `agentId`, or a turn with `parentToolCallId`)
//! do not move the main agent's turn; their permission requests do (the
//! user still has to answer). A record of a status type whose fields are
//! not what the schema says makes the status uncertain (roadmap M2 case
//! (b)) until a record that is understood follows. So does a turn in
//! flight (working or waiting) with no write for 10 minutes; an idle
//! session stays certain. A log with no complete record is not listed.
//!
//! Liveness: a session is shown while its log was written in the last 30
//! minutes (idle) or 4 hours (working or waiting), and not after
//! `session.shutdown`. Within that window the session folder's in-use locks
//! decide when there are any: Copilot CLI writes `inuse.<pid>.lock` while a
//! process has the session open and removes it on a normal exit, so a lock
//! whose pid is gone, or now belongs to a process that started after the
//! lock was written, means the session's process was killed: not listed.
//! From 1.0.128 on a folder with no lock means the same once the log is 5 s
//! old: the next Copilot CLI to start removes the locks a killed one left.
//! A lock whose process runs also keeps a long silent turn certain. With no
//! lock (an older release) the window alone decides.
//!
//! Each poll reads a log from where the last read stopped; a log that is
//! shorter, another file (Unix: device and inode), or whose first 4 KiB or
//! last 256 bytes read changed, is read again whole. A line over 16 MiB is
//! counted as unreadable without being held. The cache keeps up to 1024
//! logs and drops the least recently used past that.
//!
//! Alerts: `stalled` is not supported (`silence_uncertain`: a silent turn
//! turns uncertain after 10 minutes, and uncertain never alerts), and a
//! `waiting` alert of 10 minutes or more never fires (docs/alerts.md,
//! note 9).
//!
//! `knownRecordTypes` in the harness registry is the set of persisted
//! event types of the bundled schema (89; ephemeral ones such as
//! `external_tool.completed` are left out, since they never reach the log).

use super::{Capabilities, DataSource, Detection, ProviderAdapter};
use crate::session::conversation::{Conversation, ConversationMessage};
use crate::session::enrichment::{
    base_session, nickname_or_project, truncate_string, with_certainty, EnrichContext, Session,
};
use crate::session::owners::ProviderSourceOwners;
use crate::session::record_health::{describe, RecordHealth};
use crate::session::source::{
    health_from_last_timestamp, DetectedSession, DetectionDiagnostics, ProviderPayload,
    SessionIdentity, SessionProvider, SessionSurface,
};
use crate::session::{MessageType, SessionStatus};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use std::time::SystemTime;

/// An idle session is listed while its log was written this recently.
const IDLE_WINDOW_SECS: u64 = 30 * 60;
/// A working or waiting session is listed this long after its last write.
const ACTIVE_WINDOW_SECS: u64 = 4 * 60 * 60;
/// The tool Copilot asks the user a question with.
const ASK_USER_TOOL: &str = "ask_user";
/// Logs kept between polls, by path; past this, the least recently used
/// goes. Well above the sessions a 4-hour window lists in practice; a
/// cache entry is the card's fields, 4 KiB of head and the turn state.
const MAX_CACHED: usize = 1024;
/// The bytes before the read offset compared to tell an appended log from
/// a rewritten one (with the head and, on Unix, the file's identity).
const TAIL_BYTES: usize = 256;
/// A permission request open this long counts as waiting for the user
/// (the same guess as Codex's `CODEX_ESCALATION_APPROVAL_DELAY_MS`).
pub(crate) const PERMISSION_GRACE_MS: i64 = 35_000;
/// The first Copilot CLI release seen to write `permission.requested` only
/// for a prompt the user has to answer (a real 1.0.128 log, 2026-12-18:
/// commands a rule or `--allow-all-tools` approves write no request). From
/// it on, an open request is a prompt at once.
const PROMPT_ONLY_REQUESTS_SINCE: (u64, u64, u64) = (1, 0, 128);
/// A process that started this long after the in-use lock was written
/// still counts as its owner (clock and file-time rounding).
const LOCK_START_MARGIN_MS: i64 = 5_000;
/// A 1.0.128 or later log this old with no in-use lock beside it belongs to
/// no running Copilot CLI.
const NO_LOCK_GRACE_SECS: u64 = 5;
/// A working or waiting session with no write for longer is uncertain.
pub(crate) const STALE_SECS: u64 = 10 * 60;
/// Why such a session is uncertain (roadmap M2 case (b)).
const STALE_REASON: &str = "Copilot CLI has written nothing for this turn in over 10 minutes";
/// The longest line held in memory; a longer one is unreadable.
const MAX_LINE_BYTES: usize = 16 * 1024 * 1024;
/// The bytes compared to tell an appended log from a new one.
const HEAD_BYTES: usize = 4096;

pub(crate) struct CopilotAdapter;

impl ProviderAdapter for CopilotAdapter {
    fn provider(&self) -> SessionProvider {
        SessionProvider::Copilot
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            data_sources: &[DataSource::Files],
            detection: true,
            conversation: true,
            waiting_signal: true,
            error_marker: true,
            record_times: true,
            // A wait counts from the time of the last event, as for the
            // other readers (`record_times`): no report gives its start.
            wait_start: false,
            // A turn with no write for 10 minutes turns uncertain
            // (`STALE_SECS`), so no `stalled` alert (M9 review, pass 2).
            silence_uncertain: true,
            ..Capabilities::NONE
        }
    }

    fn detect_checked(&self, _owners: &ProviderSourceOwners) -> Result<Detection, String> {
        let home = dirs::home_dir().ok_or("the home directory was not found")?;
        detect_under(&home).map(|sessions| Detection {
            sessions,
            diagnostics: Some(DetectionDiagnostics::default()),
        })
    }

    fn detect_polled(&self, _owners: &ProviderSourceOwners) -> Option<Detection> {
        let home = dirs::home_dir()?;
        detect_under(&home).ok().map(|sessions| Detection {
            sessions,
            diagnostics: Some(DetectionDiagnostics::default()),
        })
    }

    fn observe_status_record(&self, health: &mut RecordHealth, value: &Value) {
        let kind = value.get("type").and_then(Value::as_str);
        if !kind.is_some_and(is_status_type) {
            return;
        }
        health.uncertain = status_record_problem(value);
    }

    fn reference_ids(&self, home: &Path, prefix: &str) -> Vec<String> {
        self.reference_ids_checked(home, prefix).unwrap_or_default()
    }

    /// A session folder that cannot be listed is named, not read as "no
    /// such session"; a missing one holds no session.
    fn reference_ids_checked(&self, home: &Path, prefix: &str) -> Result<Vec<String>, String> {
        let mut ids: Vec<String> = session_logs(&sessions_root(home))?
            .into_iter()
            .map(|(id, _)| id)
            .filter(|id| id.starts_with(prefix))
            .collect();
        ids.sort();
        Ok(ids)
    }

    /// A recent session whose `events.jsonl` is there but cannot be read
    /// (not a file, no permission): its session is left out of the list,
    /// so `unreadableSources` names it.
    fn readable_root_problem(&self, root: &Path, shown_root: &str) -> Option<String> {
        let entries = std::fs::read_dir(root).ok()?;
        let now = SystemTime::now();
        let mut unreadable: Vec<String> = entries
            .flatten()
            .filter_map(|entry| {
                let id = entry.file_name().to_str()?.to_string();
                let log = entry.path().join("events.jsonl");
                // Metadata first: a log outside the listing window is not
                // listed either way, and is not opened.
                let meta = std::fs::metadata(&log).ok()?;
                let recent = meta
                    .modified()
                    .ok()
                    .and_then(|t| now.duration_since(t).ok())
                    .is_none_or(|d| d.as_secs() < ACTIVE_WINDOW_SECS);
                if !recent {
                    return None;
                }
                let readable = meta.is_file() && std::fs::File::open(&log).is_ok();
                (!readable).then_some(id)
            })
            .collect();
        unreadable.sort();
        match unreadable.as_slice() {
            [] => None,
            [id] => Some(format!("{shown_root}/{id}/events.jsonl could not be read.")),
            many => Some(format!(
                "{} session logs under {shown_root} could not be read.",
                many.len()
            )),
        }
    }

    /// `COPILOT_HOME` moves Copilot CLI's whole folder; c9watch reads only
    /// the default one, and says so.
    fn doctor_checks(&self, check: &mut crate::harness::doctor::DoctorChecks<'_>) {
        if check
            .env
            .copilot_home
            .as_ref()
            .is_some_and(|v| !v.is_empty())
        {
            check.reasons.push(crate::harness::doctor::Reason {
                code: "copilotHomeNotFollowed",
                message: format!(
                    "COPILOT_HOME is set, and c9watch does not follow it: it reads only {}.",
                    check.shown_root
                ),
            });
        }
    }

    /// The session's `events.jsonl` (`path`): gone when it or its session
    /// folder is missing, unknown when either cannot be read (a file where
    /// the folder should be, no permission). Copilot sessions are not in
    /// the local index yet (no `history`); this is what its sweep would
    /// ask.
    fn source_state(
        &self,
        path: &Path,
        _session_id: &str,
    ) -> crate::session::local_index::SourceState {
        crate::session::local_index::source_state(path)
    }

    fn enrich(
        &self,
        detected: DetectedSession,
        identity: SessionIdentity,
        _ctx: &EnrichContext,
    ) -> Option<Session> {
        let summary = detected
            .payload
            .as_ref()
            .and_then(|p| p.get::<CopilotSummary>())
            .cloned()?;
        let window = if summary.phase == Phase::Idle {
            IDLE_WINDOW_SECS
        } else {
            ACTIVE_WINDOW_SECS
        };
        let status = match summary.phase {
            Phase::Waiting => SessionStatus::NeedsAttention,
            Phase::Working if summary.message_count == 0 => SessionStatus::Connecting,
            Phase::Working => SessionStatus::Working,
            Phase::Idle | Phase::Ended => SessionStatus::WaitingForInput,
        };
        let uncertain = summary
            .health
            .uncertain
            .clone()
            .or_else(|| summary.stale.then(|| STALE_REASON.to_string()));
        Some(with_certainty(
            uncertain,
            Session {
                session_name: nickname_or_project(&detected),
                first_prompt: summary
                    .first_prompt
                    .as_deref()
                    .map(|p| truncate_string(p, 100))
                    .filter(|p| !p.trim().is_empty())
                    .unwrap_or_else(|| "(No conversation yet)".to_string()),
                model: summary.model.clone(),
                message_count: summary.message_count,
                modified: summary.last_timestamp.clone(),
                status,
                source_health: Some(health_from_last_timestamp(&summary.last_timestamp, window)),
                latest_message: summary
                    .latest_message
                    .as_deref()
                    .map(|m| truncate_string(m, 200))
                    .unwrap_or_default(),
                notification_preview: summary.latest_assistant.clone(),
                pending_tool_name: summary.pending_tool_name.clone(),
                turn_ended_with_error: summary.ended_with_error,
                ..base_session(detected, identity)
            },
        ))
    }

    fn conversation(
        &self,
        home: &Path,
        session_id: &str,
        include_tools: bool,
        on_progress: &mut dyn FnMut(u64, u64),
    ) -> Result<Conversation, String> {
        on_progress(0, 1);
        let messages = read_conversation(home, session_id, include_tools)?;
        on_progress(1, 1);
        Ok(Conversation {
            session_id: session_id.into(),
            provider: self.provider(),
            messages,
        })
    }
}

// ── Reading ─────────────────────────────────────────────────────────

/// `~/.copilot/session-state` under `home` (the registry's `dataRoot`).
/// `COPILOT_HOME`, which moves the whole folder, is not followed.
pub(crate) fn sessions_root(home: &Path) -> PathBuf {
    crate::harness::data_root(crate::harness::entry(SessionProvider::Copilot), home, None)
}

/// `(session id, events.jsonl)` of every session folder under `root`.
/// `Ok(empty)` when the folder does not exist; `Err` when it exists and
/// cannot be listed.
fn session_logs(root: &Path) -> Result<Vec<(String, PathBuf)>, String> {
    let entries = match std::fs::read_dir(root) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(_) => return Err("GitHub Copilot CLI's session folder could not be read".into()),
    };
    Ok(entries
        .flatten()
        .filter_map(|entry| {
            let id = entry.file_name().to_str()?.to_string();
            let log = entry.path().join("events.jsonl");
            log.is_file().then_some((id, log))
        })
        .collect())
}

/// The live sessions under `home`: logs written within their window and
/// not ended.
pub(crate) fn detect_under(home: &Path) -> Result<Vec<DetectedSession>, String> {
    detect_at(home, SystemTime::now(), &mut process_start)
}

fn detect_at(
    home: &Path,
    now: SystemTime,
    start: &mut dyn FnMut(u32) -> ProcessStart,
) -> Result<Vec<DetectedSession>, String> {
    static CACHE: LazyLock<Mutex<LogCache>> = LazyLock::new(|| Mutex::new(LogCache::default()));
    let now_ms = system_ms(now);
    let mut sessions = Vec::new();
    let mut seen = HashSet::new();
    for (id, log) in session_logs(&sessions_root(home))? {
        let Ok(meta) = std::fs::metadata(&log) else {
            continue;
        };
        let age = meta
            .modified()
            .ok()
            .and_then(|t| now.duration_since(t).ok())
            .map_or(u64::MAX, |d| d.as_secs());
        if age >= ACTIVE_WINDOW_SECS {
            continue;
        }
        let cached = CACHE.lock().ok().and_then(|mut c| c.logs.remove(&log));
        // A log that cannot be read is left out here and named by
        // `readable_root_problem`.
        let Ok(read) = read_log(&log, &meta, cached) else {
            continue;
        };
        let written_ms = meta.modified().ok().map_or(now_ms, system_ms);
        let mut summary = read.state.view(now_ms, written_ms);
        let empty = read.state.summary.health.records == 0;
        if let Ok(mut cache) = CACHE.lock() {
            cache.insert(log.clone(), read);
        }
        seen.insert(log.clone());
        // No complete record yet: nothing to show (decision record, M9).
        if empty {
            continue;
        }
        let window = match summary.phase {
            Phase::Ended => continue,
            Phase::Idle => IDLE_WINDOW_SECS,
            Phase::Working | Phase::Waiting => ACTIVE_WINDOW_SECS,
        };
        if age >= window {
            continue;
        }
        let owner = match log.parent() {
            Some(dir) => lock_owner(dir, start),
            None => LockOwner::Unknown,
        };
        // The Copilot CLI that had the session open is gone (killed, or
        // its pid reused): the session ended. From 1.0.128 on a folder with
        // no lock means the same, once the log is a few seconds old (a
        // Copilot CLI starting next removes the locks a killed one left,
        // and writes its own just after the log's first record).
        let unlocked = owner == LockOwner::NoLock
            && requests_are_prompts(summary.copilot_version.as_deref())
            && age >= NO_LOCK_GRACE_SECS;
        if owner == LockOwner::Gone || unlocked {
            continue;
        }
        // A turn in flight with no write for this long may belong to a
        // Copilot CLI that is gone: uncertain, not Working or waiting,
        // unless a lock shows its process still runs.
        summary.stale =
            summary.phase != Phase::Idle && age > STALE_SECS && owner != LockOwner::Running;
        let cwd = summary.cwd.clone().unwrap_or_default();
        let project_name = crate::session::project_name_from_path(&cwd);
        let base = DetectedSession::read_only(
            SessionProvider::Copilot,
            SessionSurface::Cli,
            PathBuf::from(&cwd),
            id,
            project_name,
        );
        sessions.push(DetectedSession {
            started_at_ms: summary.started_at_ms,
            payload: Some(ProviderPayload::new(summary)),
            ..base
        });
    }
    if let Ok(mut cache) = CACHE.lock() {
        let root = sessions_root(home);
        cache
            .logs
            .retain(|path, _| !path.starts_with(&root) || seen.contains(path));
    }
    sessions.sort_by(|a, b| a.session_id.cmp(&b.session_id));
    Ok(sessions)
}

fn system_ms(t: SystemTime) -> i64 {
    t.duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
struct FileStamp {
    len: u64,
    modified: Option<SystemTime>,
    /// The file's identity (device, inode) where the platform gives one:
    /// a log replaced by another file (a rename over it) is a new log.
    id: Option<(u64, u64)>,
}

impl FileStamp {
    fn of(meta: &std::fs::Metadata) -> Self {
        #[cfg(unix)]
        let id = {
            use std::os::unix::fs::MetadataExt;
            Some((meta.dev(), meta.ino()))
        };
        #[cfg(not(unix))]
        let id = None;
        Self {
            len: meta.len(),
            modified: meta.modified().ok(),
            id,
        }
    }
}

/// The logs read so far, with when each was last used.
#[derive(Default)]
struct LogCache {
    logs: HashMap<PathBuf, CachedLog>,
    /// Counts uses; an entry's `used` is the count at its last use.
    clock: u64,
}

impl LogCache {
    /// Keeps `read` for `log`; past [`MAX_CACHED`] entries the least
    /// recently used one goes (not all of them, so a poll over more logs
    /// than that still finds the others unchanged).
    fn insert(&mut self, log: PathBuf, mut read: CachedLog) {
        self.clock += 1;
        read.used = self.clock;
        self.logs.insert(log, read);
        while self.logs.len() > MAX_CACHED {
            let Some(oldest) = self
                .logs
                .iter()
                .min_by_key(|(_, c)| c.used)
                .map(|(p, _)| p.clone())
            else {
                break;
            };
            self.logs.remove(&oldest);
        }
    }
}

/// One log as last read: what its complete lines said, and where they end.
#[derive(Debug, Clone, Default)]
struct CachedLog {
    stamp: FileStamp,
    /// Bytes of complete lines read; the next read starts here.
    offset: u64,
    /// The first bytes of the log (at most [`HEAD_BYTES`]), to tell an
    /// appended log from a rewritten one.
    head: Vec<u8>,
    /// The bytes just before `offset` (at most [`TAIL_BYTES`]), for the
    /// same check at the other end of what was read.
    tail: Vec<u8>,
    /// [`LogCache::clock`] at the last use.
    used: u64,
    state: LogState,
}

#[cfg(test)]
thread_local! {
    /// Reads that did not come from the cache unchanged, on this thread.
    static READS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The `len` bytes of `file` that end at `end`.
fn bytes_before(file: &mut std::fs::File, end: u64, len: usize) -> std::io::Result<Vec<u8>> {
    use std::io::{Read, Seek, SeekFrom};
    let start = end.saturating_sub(len as u64);
    file.seek(SeekFrom::Start(start))?;
    let mut bytes = Vec::with_capacity(len);
    file.take(end - start).read_to_end(&mut bytes)?;
    Ok(bytes)
}

/// Whether `file` (with `stamp`) still starts with what `c` read: the same
/// file, at least as long, with the same first bytes and the same bytes
/// before the offset. A rewrite in place that keeps all three is not seen
/// (an accepted limit).
fn continues(c: &CachedLog, stamp: &FileStamp, file: &mut std::fs::File) -> std::io::Result<bool> {
    Ok(c.offset > 0
        && stamp.len >= c.offset
        && (c.stamp.id.is_none() || c.stamp.id == stamp.id)
        && head_of(file, c.head.len())? == c.head
        && bytes_before(file, c.offset, c.tail.len())? == c.tail)
}

/// Reads `log` from where `cached` stopped, or whole when there is no
/// cache or the log is not the one read before ([`continues`]). A line
/// longer than [`MAX_LINE_BYTES`] is counted as unreadable without being
/// held whole.
fn read_log(
    log: &Path,
    meta: &std::fs::Metadata,
    cached: Option<CachedLog>,
) -> std::io::Result<CachedLog> {
    use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
    let stamp = FileStamp::of(meta);
    let cached = match cached {
        Some(c) if c.stamp == stamp => return Ok(c),
        other => other,
    };
    #[cfg(test)]
    READS.with(|r| r.set(r.get() + 1));
    let mut file = std::fs::File::open(log)?;
    let mut entry = match cached {
        Some(c) if continues(&c, &stamp, &mut file)? => c,
        _ => CachedLog::default(),
    };
    file.seek(SeekFrom::Start(entry.offset))?;
    let mut reader = BufReader::new(file);
    let mut line = Vec::new();
    loop {
        line.clear();
        let n = (&mut reader)
            .take(MAX_LINE_BYTES as u64 + 1)
            .read_until(b'\n', &mut line)?;
        if line.last() == Some(&b'\n') {
            entry.offset += n as u64;
            line.pop();
            entry.state.read_line(&String::from_utf8_lossy(&line));
        } else if n > MAX_LINE_BYTES {
            // Too long to hold: skip to its end, and count it as one
            // unreadable record ("{" is not JSON) once it is complete.
            let mut skipped = n as u64;
            let complete = loop {
                line.clear();
                let m = (&mut reader).take(64 * 1024).read_until(b'\n', &mut line)?;
                skipped += m as u64;
                if m == 0 {
                    break false;
                }
                if line.last() == Some(&b'\n') {
                    break true;
                }
            };
            if !complete {
                break;
            }
            entry.offset += skipped;
            entry.state.read_line("{");
        } else {
            // The end of the log, or a last line still being written.
            break;
        }
    }
    let mut file = reader.into_inner();
    if entry.head.len() < HEAD_BYTES {
        let want = usize::try_from(entry.offset).map_or(HEAD_BYTES, |o| o.min(HEAD_BYTES));
        entry.head = head_of(&mut file, want)?;
    }
    entry.tail = bytes_before(&mut file, entry.offset, TAIL_BYTES)?;
    entry.stamp = stamp;
    Ok(entry)
}

/// The first `len` bytes of `file` (fewer if it is shorter).
fn head_of(file: &mut std::fs::File, len: usize) -> std::io::Result<Vec<u8>> {
    use std::io::{Read, Seek, SeekFrom};
    file.seek(SeekFrom::Start(0))?;
    let mut head = Vec::with_capacity(len);
    file.take(len as u64).read_to_end(&mut head)?;
    Ok(head)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Phase {
    /// Nothing pending; the turn ended or none started.
    #[default]
    Idle,
    Working,
    /// A permission prompt or an `ask_user` question is open.
    Waiting,
    /// `session.shutdown`.
    Ended,
}

/// What one session's log says, for the card.
#[derive(Debug, Clone, Default)]
pub(crate) struct CopilotSummary {
    phase: Phase,
    cwd: Option<String>,
    model: Option<String>,
    first_prompt: Option<String>,
    latest_message: Option<String>,
    latest_assistant: Option<String>,
    message_count: u32,
    last_timestamp: String,
    started_at_ms: Option<i64>,
    pending_tool_name: Option<String>,
    /// `copilotVersion` of the latest `session.start` or `session.resume`.
    copilot_version: Option<String>,
    ended_with_error: bool,
    health: RecordHealth,
    /// Working or waiting with no write for over [`STALE_SECS`].
    stale: bool,
}

/// The state of the main agent's turn while the log is read.
#[derive(Debug, Clone, Default)]
struct Turn {
    phase: Phase,
    /// Main-agent tools started and not completed: call id → tool name.
    tools: BTreeMap<String, String>,
    /// Permission requests not completed: request id → the request.
    permissions: BTreeMap<String, Permission>,
    /// The last main-agent message asked for tools.
    wants_tools: bool,
}

/// A permission request with no `permission.completed` yet.
#[derive(Debug, Clone)]
struct Permission {
    /// What is asked (`permissionRequest.kind`).
    asked: String,
    /// When it was asked (the record's `timestamp`), in ms.
    at_ms: Option<i64>,
}

/// What the complete lines of one log said so far.
#[derive(Debug, Clone, Default)]
struct LogState {
    summary: CopilotSummary,
    turn: Turn,
    /// The latest record time read so far, in ms.
    latest_record_ms: Option<i64>,
}

/// A record's `timestamp`, in ms.
fn record_ms(value: &Value) -> Option<i64> {
    value
        .get("timestamp")
        .and_then(Value::as_str)
        .and_then(|t| chrono::DateTime::parse_from_rfc3339(t).ok())
        .map(|t| t.timestamp_millis())
}

fn data_str<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value.get("data")?.get(key)?.as_str()
}

/// Whether the event belongs to a subagent rather than the main agent.
fn is_subagent_event(value: &Value) -> bool {
    value
        .get("agentId")
        .and_then(Value::as_str)
        .is_some_and(|id| !id.is_empty())
        || data_str(value, "parentToolCallId").is_some_and(|id| !id.is_empty())
}

/// The event types the status reads.
fn is_status_type(kind: &str) -> bool {
    matches!(
        kind,
        "session.start"
            | "session.resume"
            | "session.shutdown"
            | "session.error"
            | "session.task_complete"
            | "user.message"
            | "assistant.turn_start"
            | "assistant.message"
            | "assistant.turn_end"
            | "tool.execution_start"
            | "tool.execution_complete"
            | "permission.requested"
            | "permission.completed"
            | "abort"
    )
}

/// Why a status record is not understood, or `None` when it is: the field
/// the status needs is missing or not of the schema's type.
fn status_record_problem(value: &Value) -> Option<String> {
    let kind = value.get("type").and_then(Value::as_str)?;
    let Some(data) = value.get("data").filter(|d| d.is_object()) else {
        return Some(format!(
            "a Copilot {} record without data",
            describe(Some(kind))
        ));
    };
    let need = |key: &str| data.get(key).and_then(Value::as_str).is_none();
    let missing = match kind {
        "tool.execution_start" => need("toolCallId") || need("toolName"),
        "tool.execution_complete" => need("toolCallId"),
        "permission.requested" | "permission.completed" => need("requestId"),
        "assistant.message" => data.get("toolRequests").is_some_and(|t| !t.is_array()),
        "session.shutdown" => need("shutdownType"),
        _ => false,
    };
    missing.then(|| {
        format!(
            "a Copilot {} record c9watch cannot read",
            describe(Some(kind))
        )
    })
}

/// Text of a user or assistant message.
fn content(value: &Value) -> Option<String> {
    data_str(value, "content")
        .map(str::trim)
        .filter(|c| !c.is_empty())
        .map(str::to_string)
}

impl LogState {
    /// One complete line, without its newline.
    fn read_line(&mut self, line: &str) {
        if line.trim().is_empty() {
            return;
        }
        self.summary.health.observe_line_with(&CopilotAdapter, line);
        let Ok(value) = serde_json::from_str::<Value>(line) else {
            return;
        };
        if let Some(ts) = value.get("timestamp").and_then(Value::as_str) {
            self.summary.last_timestamp = ts.to_string();
        }
        let previous_ms = self.latest_record_ms;
        if let Some(at) = record_ms(&value) {
            self.latest_record_ms = Some(previous_ms.map_or(at, |p| p.max(at)));
        }
        if status_record_problem(&value).is_some() {
            return;
        }
        apply(&mut self.summary, &mut self.turn, &value, previous_ms);
    }

    /// The card at `now_ms`, for a log last written at `written_ms`. From
    /// Copilot CLI 1.0.128 on, an open permission request is a prompt at
    /// once ([`PROMPT_ONLY_REQUESTS_SINCE`]). For an older or unknown
    /// version it counts as waiting for the user only once it has been
    /// open for [`PERMISSION_GRACE_MS`]: the 1.0.121 schema does not say
    /// whether a request that a rule or the allow-all mode approves is
    /// written too.
    fn view(&self, now_ms: i64, written_ms: i64) -> CopilotSummary {
        let turn = &self.turn;
        let mut summary = self.summary.clone();
        let grace_ms = if requests_are_prompts(summary.copilot_version.as_deref()) {
            0
        } else {
            PERMISSION_GRACE_MS
        };
        summary.phase = turn.phase;
        summary.pending_tool_name = None;
        if turn.phase == Phase::Ended {
            return summary;
        }
        let due = turn.permissions.values().rfind(|p| {
            // A time after the log's last write (a clock ahead) counts
            // as that write, so the grace period still ends.
            let at = p.at_ms.map_or(written_ms, |at| at.min(written_ms));
            now_ms.saturating_sub(at) >= grace_ms
        });
        if let Some(permission) = due {
            summary.phase = Phase::Waiting;
            summary.pending_tool_name = Some(permission.asked.clone());
        } else if turn.tools.values().any(|t| t == ASK_USER_TOOL) {
            summary.phase = Phase::Waiting;
            // The name `away::waiting_for` reads as a question.
            summary.pending_tool_name = Some("Question".to_string());
        } else if !turn.tools.is_empty() || !turn.permissions.is_empty() {
            summary.phase = Phase::Working;
        }
        summary
    }
}

/// `major.minor.patch` of a `copilotVersion` (a pre-release suffix is
/// dropped).
fn parse_version(version: &str) -> Option<(u64, u64, u64)> {
    let core = version.trim().split(['-', '+']).next()?;
    let mut parts = core.split('.').map(|p| p.parse::<u64>().ok());
    Some((
        parts.next()??,
        parts.next()??,
        parts.next().flatten().unwrap_or(0),
    ))
}

/// Whether this Copilot CLI writes `permission.requested` only for a
/// prompt (see [`PROMPT_ONLY_REQUESTS_SINCE`]).
fn requests_are_prompts(version: Option<&str>) -> bool {
    version
        .and_then(parse_version)
        .is_some_and(|v| v >= PROMPT_ONLY_REQUESTS_SINCE)
}

/// What a session folder's in-use locks say about the Copilot CLI that
/// writes its log. Copilot CLI writes `inuse.<pid>.lock` (holding the pid)
/// and keeps `inuse.<pid>.hold` open while a process has the session open,
/// and removes both when it exits normally (real 1.0.128 runs,
/// 2026-12-18); a killed process leaves them behind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LockOwner {
    /// The folder holds no lock: no process has the session open (1.0.128
    /// and later), or the release writes none (older ones, not checked).
    NoLock,
    /// The process table could not be read: the log's age decides, as
    /// before.
    Unknown,
    /// A process named by a lock runs and started before the lock was
    /// written.
    Running,
    /// Every lock names a process that is gone, or one that started after
    /// its lock was written (the pid was reused).
    Gone,
}

/// A running process's start time, as [`LockOwner`] needs it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ProcessStart {
    /// No process has that pid.
    NotRunning,
    /// Running; its start time (ms) if known.
    Running(Option<i64>),
    /// The process table could not be read.
    Unknown,
}

/// `(pid, lock written at ms)` of each `inuse.<pid>.lock` in `dir`.
fn session_locks(dir: &Path) -> Vec<(u32, Option<i64>)> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name();
            let pid = name
                .to_str()?
                .strip_prefix("inuse.")?
                .strip_suffix(".lock")?
                .parse::<u32>()
                .ok()
                .filter(|pid| *pid > 0)?;
            let written = entry
                .metadata()
                .ok()
                .and_then(|m| m.modified().ok())
                .map(system_ms);
            Some((pid, written))
        })
        .collect()
}

/// [`LockOwner`] of a session folder, with `start` telling a process's
/// start time.
fn lock_owner(dir: &Path, start: &mut dyn FnMut(u32) -> ProcessStart) -> LockOwner {
    let locks = session_locks(dir);
    if locks.is_empty() {
        return LockOwner::NoLock;
    }
    let mut unknown = false;
    for (pid, written) in locks {
        match start(pid) {
            ProcessStart::NotRunning => {}
            ProcessStart::Unknown => unknown = true,
            ProcessStart::Running(started) => match (started, written) {
                (Some(started), Some(written))
                    if started > written.saturating_add(LOCK_START_MARGIN_MS) => {}
                _ => return LockOwner::Running,
            },
        }
    }
    if unknown {
        LockOwner::Unknown
    } else {
        LockOwner::Gone
    }
}

/// Start times from the process table, read only for the pids asked
/// about (sysinfo; `kill(pid, 0)` where it is not supported).
fn process_start(pid: u32) -> ProcessStart {
    use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate};
    static SYSTEM: LazyLock<Mutex<sysinfo::System>> =
        LazyLock::new(|| Mutex::new(sysinfo::System::new()));
    if !sysinfo::IS_SUPPORTED_SYSTEM {
        return if crate::session::pid_check::pid_is_alive(pid) {
            ProcessStart::Running(None)
        } else {
            ProcessStart::NotRunning
        };
    }
    let Ok(mut system) = SYSTEM.lock() else {
        return ProcessStart::Unknown;
    };
    let pid = Pid::from_u32(pid);
    system.refresh_processes_specifics(
        ProcessesToUpdate::Some(&[pid]),
        true,
        ProcessRefreshKind::new(),
    );
    match system.process(pid) {
        None => ProcessStart::NotRunning,
        Some(process) => ProcessStart::Running(
            Some(process.start_time())
                .filter(|s| *s > 0)
                .map(|s| (s as i64).saturating_mul(1000)),
        ),
    }
}

/// Reads a whole log as at `now_ms`, written then. A last line without its
/// newline is still being written and is left out.
#[cfg(test)]
fn summarize_at(text: &str, now_ms: i64) -> CopilotSummary {
    let complete = match text.rfind('\n') {
        Some(i) => &text[..i],
        None => "",
    };
    let mut state = LogState::default();
    for line in complete.split('\n') {
        state.read_line(line);
    }
    state.view(now_ms, now_ms)
}

/// [`summarize_at`] now.
#[cfg(test)]
fn summarize(text: &str) -> CopilotSummary {
    summarize_at(text, system_ms(SystemTime::now()))
}

/// One understood record; `previous_ms` is the latest time of the records
/// before it.
fn apply(summary: &mut CopilotSummary, turn: &mut Turn, value: &Value, previous_ms: Option<i64>) {
    let kind = value.get("type").and_then(Value::as_str).unwrap_or("");
    let subagent = is_subagent_event(value);
    match kind {
        "session.start" | "session.resume" => {
            if let Some(cwd) = value.pointer("/data/context/cwd").and_then(Value::as_str) {
                summary.cwd = Some(cwd.to_string());
            }
            if let Some(model) = data_str(value, "selectedModel") {
                summary.model = Some(model.to_string());
            }
            summary.copilot_version = data_str(value, "copilotVersion").map(str::to_string);
            if kind == "session.start" {
                summary.started_at_ms = data_str(value, "startTime")
                    .and_then(|t| chrono::DateTime::parse_from_rfc3339(t).ok())
                    .map(|t| t.timestamp_millis());
            }
            // A new process: nothing of the old one is pending.
            *turn = Turn::default();
        }
        "session.shutdown" => turn.phase = Phase::Ended,
        // Already answered by a `permissionRequest` hook: nothing for the
        // user to do (schema: "requires no client action").
        "permission.requested"
            if value
                .pointer("/data/resolvedByHook")
                .and_then(Value::as_bool)
                == Some(true) => {}
        "permission.requested" => {
            let id = data_str(value, "requestId").unwrap_or_default().to_string();
            let asked = value
                .pointer("/data/permissionRequest/kind")
                .and_then(Value::as_str)
                .unwrap_or("permission")
                .to_string();
            // Not before the record it follows: a time far in the past
            // would skip the grace period. (Not after the log's last write
            // either: `LogState::view` caps it there.)
            let at_ms = record_ms(value).map(|at| previous_ms.map_or(at, |p| at.max(p)));
            turn.permissions.insert(id, Permission { asked, at_ms });
        }
        "permission.completed" => {
            if let Some(id) = data_str(value, "requestId") {
                turn.permissions.remove(id);
            }
        }
        _ if subagent => {}
        "user.message" => {
            if let Some(text) = content(value) {
                summary.first_prompt.get_or_insert_with(|| text.clone());
                summary.latest_message = Some(text);
            }
            summary.message_count += 1;
            summary.ended_with_error = false;
            // The user typed again: no prompt of theirs is still open.
            turn.permissions.clear();
            turn.phase = Phase::Working;
        }
        "assistant.turn_start" => turn.phase = Phase::Working,
        "assistant.message" => {
            if let Some(text) = content(value) {
                summary.latest_message = Some(text.clone());
                summary.latest_assistant = Some(text);
            }
            if let Some(model) = data_str(value, "model") {
                summary.model = Some(model.to_string());
            }
            summary.message_count += 1;
            turn.wants_tools = value
                .pointer("/data/toolRequests")
                .and_then(Value::as_array)
                .is_some_and(|t| !t.is_empty());
            turn.phase = Phase::Working;
        }
        "tool.execution_start" => {
            let id = data_str(value, "toolCallId").unwrap_or_default();
            let name = data_str(value, "toolName").unwrap_or_default();
            turn.tools.insert(id.to_string(), name.to_string());
            turn.phase = Phase::Working;
        }
        "tool.execution_complete" => {
            if let Some(id) = data_str(value, "toolCallId") {
                turn.tools.remove(id);
            }
        }
        "assistant.turn_end" => {
            // The agent loop goes on after tools ran; it ends on a message
            // that asks for none.
            if !turn.wants_tools && turn.tools.is_empty() {
                turn.phase = Phase::Idle;
            }
            // A turn of the main agent ended: no request of it is open.
            turn.permissions.clear();
        }
        "abort" | "session.task_complete" => {
            turn.tools.clear();
            turn.permissions.clear();
            turn.phase = Phase::Idle;
        }
        "session.error" => {
            turn.tools.clear();
            turn.permissions.clear();
            turn.phase = Phase::Idle;
            summary.ended_with_error = true;
        }
        _ => {}
    }
}

/// The conversation of `session_id` under `home`: the main agent's user and
/// assistant messages, and with `include_tools` its tool calls and results.
fn read_conversation(
    home: &Path,
    session_id: &str,
    include_tools: bool,
) -> Result<Vec<ConversationMessage>, String> {
    if session_id.is_empty() || session_id.contains(['/', '\\']) || session_id.starts_with('.') {
        return Err(format!("Copilot session {session_id} not found"));
    }
    let log = sessions_root(home).join(session_id).join("events.jsonl");
    let text = std::fs::read_to_string(&log)
        .map_err(|_| format!("Copilot session {session_id} not found"))?;
    let mut messages = Vec::new();
    for line in text.lines() {
        let Ok(value) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        if is_subagent_event(&value) {
            continue;
        }
        let timestamp = value
            .get("timestamp")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let (kind, text) = match value.get("type").and_then(Value::as_str) {
            Some("user.message") => (MessageType::User, content(&value)),
            Some("assistant.message") => (MessageType::Assistant, content(&value)),
            Some("tool.execution_start") if include_tools => (
                MessageType::ToolUse,
                data_str(&value, "toolName").map(str::to_string),
            ),
            Some("tool.execution_complete") if include_tools => (
                MessageType::ToolResult,
                value
                    .pointer("/data/result/content")
                    .or_else(|| value.pointer("/data/error/message"))
                    .and_then(Value::as_str)
                    .map(|t| truncate_string(t, 2000)),
            ),
            _ => continue,
        };
        if let Some(text) = text {
            messages.push(ConversationMessage::text(timestamp, kind, text));
        }
    }
    Ok(messages)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::enrichment::enrich_detected_sessions;
    use serde_json::json;
    use std::time::Duration;

    /// The synthetic fixture: made by hand from the 1.0.121 schema, never
    /// written by Copilot CLI (see its `origin`).
    fn fixture() -> Value {
        let path =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/copilot-synthetic.json");
        serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
    }

    fn lines(records: &[Value]) -> String {
        records
            .iter()
            .map(|r| serde_json::to_string(r).unwrap() + "\n")
            .collect()
    }

    /// Writes `records` as the log of `id` under `home`, written `age` ago.
    pub(crate) fn write_log(home: &Path, id: &str, records: &[Value], age: Duration) -> PathBuf {
        let log = sessions_root(home).join(id).join("events.jsonl");
        std::fs::create_dir_all(log.parent().unwrap()).unwrap();
        std::fs::write(&log, lines(records)).unwrap();
        std::fs::File::options()
            .write(true)
            .open(&log)
            .unwrap()
            .set_modified(SystemTime::now() - age)
            .unwrap();
        log
    }

    fn event(kind: &str, data: Value) -> Value {
        json!({"type": kind, "id": "e", "parentId": null, "timestamp": "2026-01-01T00:00:00Z", "data": data})
    }

    fn status_of(records: &[Value]) -> (Phase, Option<String>) {
        let s = summarize(&lines(records));
        (s.phase, s.pending_tool_name)
    }

    #[test]
    fn the_fixture_is_labelled_synthetic_and_unverified() {
        let f = fixture();
        assert_eq!(f["origin"], "synthetic");
        assert_eq!(f["realRecord"], false);
        assert!(f["builtFrom"]["package"]
            .as_str()
            .unwrap()
            .contains("@github/copilot"));
        let entry = crate::harness::entry(SessionProvider::Copilot);
        assert_eq!(entry.corpus_dir, None);
        assert_eq!(entry.verified_version, "");
        assert!(!entry.version_probe);
    }

    #[test]
    fn every_fixture_record_type_is_known_and_understood() {
        let f = fixture();
        let summary = summarize(&lines(f["records"].as_array().unwrap()));
        assert!(summary.health.records > 0);
        assert!(
            summary.health.unknown_types.is_empty(),
            "{:?}",
            summary.health
        );
        assert_eq!(summary.health.unreadable_records, 0);
        assert_eq!(summary.health.uncertain, None);
    }

    /// The fixture through detection, the card and `c9watch list`'s output,
    /// compared with `tests/fixtures/cli-golden/list-copilot.json`.
    #[test]
    fn synthetic_fixture_replays_to_the_list_golden() {
        let f = fixture();
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().join("home");
        let id = f["sessionId"].as_str().unwrap();
        write_log(
            &home,
            id,
            f["records"].as_array().unwrap(),
            Duration::from_secs(60),
        );
        let detected = detect_under(&home).unwrap();
        assert_eq!(detected.len(), 1);
        let (sessions, _) =
            enrich_detected_sessions(detected, DetectionDiagnostics::default()).unwrap();
        assert_eq!(sessions.len(), 1);
        let session = &sessions[0];
        assert_eq!(session.id, id);
        assert_eq!(session.provider, SessionProvider::Copilot);
        assert_eq!(
            serde_json::to_value(&session.status).unwrap(),
            f["expectedStatus"]
        );
        assert_eq!(session.project_path, f["cwd"].as_str().unwrap());
        assert!(!session.can_open && !session.can_stop && !session.can_rename);
        #[cfg(feature = "cli")]
        {
            let output = crate::cli::list_output(
                sessions,
                DetectionDiagnostics::default(),
                None,
                None,
                false,
            );
            let text = serde_json::to_string_pretty(&output).unwrap() + "\n";
            let golden = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/cli-golden");
            crate::session::corpus_support::check_raw_golden(&golden, "list-copilot", &text);
        }
    }

    #[test]
    fn the_fixture_conversation_has_its_messages_and_tools() {
        let f = fixture();
        let tmp = tempfile::tempdir().unwrap();
        let id = f["sessionId"].as_str().unwrap();
        write_log(
            tmp.path(),
            id,
            f["records"].as_array().unwrap(),
            Duration::ZERO,
        );
        let without = read_conversation(tmp.path(), id, false).unwrap();
        assert_eq!(
            without.len(),
            f["conversationMessages"].as_u64().unwrap() as usize
        );
        let with = read_conversation(tmp.path(), id, true).unwrap();
        let tools = with
            .iter()
            .filter(|m| m.message_type == MessageType::ToolUse)
            .count();
        assert_eq!(tools, f["toolCalls"].as_u64().unwrap() as usize);
        assert!(read_conversation(tmp.path(), "../x", false).is_err());
        assert!(read_conversation(tmp.path(), "missing", false).is_err());
        let refs = CopilotAdapter.reference_ids(tmp.path(), &id[..4]);
        assert_eq!(refs, [id.to_string()]);
    }

    #[test]
    fn statuses_follow_the_persisted_events() {
        let start = event(
            "session.start",
            json!({"sessionId": "s", "version": 1, "producer": "p", "copilotVersion": "1.0.121", "startTime": "2026-01-01T00:00:00Z"}),
        );
        let prompt = event("user.message", json!({"content": "synthetic"}));
        let asks_tool = event(
            "assistant.message",
            json!({"messageId": "m", "content": "", "toolRequests": [{"toolCallId": "c1", "name": "bash"}]}),
        );
        let tool = event(
            "tool.execution_start",
            json!({"toolCallId": "c1", "toolName": "bash"}),
        );
        let done = event(
            "tool.execution_complete",
            json!({"toolCallId": "c1", "success": true}),
        );
        let end = event("assistant.turn_end", json!({"turnId": "0"}));
        let reply = event(
            "assistant.message",
            json!({"messageId": "m2", "content": "done"}),
        );
        assert_eq!(status_of(std::slice::from_ref(&start)).0, Phase::Idle);
        assert_eq!(
            status_of(&[start.clone(), prompt.clone()]).0,
            Phase::Working
        );
        assert_eq!(
            status_of(&[
                start.clone(),
                prompt.clone(),
                asks_tool.clone(),
                tool.clone()
            ])
            .0,
            Phase::Working
        );
        // Tools ran, the turn ended, the loop goes on.
        assert_eq!(
            status_of(&[
                start.clone(),
                prompt.clone(),
                asks_tool.clone(),
                tool.clone(),
                done.clone(),
                end.clone()
            ])
            .0,
            Phase::Working
        );
        assert_eq!(
            status_of(&[start.clone(), prompt.clone(), reply.clone(), end.clone()]).0,
            Phase::Idle
        );
        // A permission prompt waits until it completes.
        let asked = event(
            "permission.requested",
            json!({"requestId": "r1", "permissionRequest": {"kind": "shell"}}),
        );
        let answered = event(
            "permission.completed",
            json!({"requestId": "r1", "result": {"kind": "approved"}}),
        );
        assert_eq!(
            status_of(&[
                start.clone(),
                prompt.clone(),
                asks_tool.clone(),
                tool.clone(),
                asked.clone()
            ]),
            (Phase::Waiting, Some("shell".into()))
        );
        assert_eq!(
            status_of(&[
                start.clone(),
                prompt.clone(),
                asks_tool.clone(),
                tool.clone(),
                asked.clone(),
                answered
            ])
            .0,
            Phase::Working
        );
        // A question to the user.
        let ask = event(
            "tool.execution_start",
            json!({"toolCallId": "c2", "toolName": "ask_user"}),
        );
        assert_eq!(
            status_of(&[start.clone(), prompt.clone(), ask]),
            (Phase::Waiting, Some("Question".into()))
        );
        // Interrupted, failed, ended.
        let abort = event("abort", json!({"reason": "user_initiated"}));
        assert_eq!(
            status_of(&[start.clone(), prompt.clone(), tool.clone(), abort]).0,
            Phase::Idle
        );
        let error = event(
            "session.error",
            json!({"errorType": "model", "message": "m"}),
        );
        let s = summarize(&lines(&[start.clone(), prompt.clone(), error]));
        assert_eq!(s.phase, Phase::Idle);
        assert!(s.ended_with_error);
        let shutdown = event("session.shutdown", json!({"shutdownType": "routine"}));
        assert_eq!(
            status_of(&[start.clone(), prompt.clone(), shutdown]).0,
            Phase::Ended
        );
        // A subagent's tool does not hold the main turn; its prompt does.
        let mut sub_tool = tool.clone();
        sub_tool["agentId"] = json!("agent-1");
        assert_eq!(
            status_of(&[
                start.clone(),
                prompt.clone(),
                reply.clone(),
                end.clone(),
                sub_tool
            ])
            .0,
            Phase::Idle
        );
        let mut sub_ask = asked.clone();
        sub_ask["agentId"] = json!("agent-1");
        assert_eq!(
            status_of(&[start.clone(), prompt, reply, end, sub_ask]).0,
            Phase::Waiting
        );
        // A resumed process has nothing pending.
        let resume = event(
            "session.resume",
            json!({"eventCount": 3, "resumeTime": "2026-01-01T00:00:00Z"}),
        );
        assert_eq!(status_of(&[start, asked, resume]).0, Phase::Idle);
    }

    #[test]
    fn a_status_record_c9watch_cannot_read_is_uncertain_until_a_known_one() {
        let start = event(
            "session.start",
            json!({"sessionId": "s", "version": 1, "producer": "p", "copilotVersion": "1.0.121", "startTime": "2026-01-01T00:00:00Z"}),
        );
        let odd = event("tool.execution_start", json!({"tool": "renamed field"}));
        let s = summarize(&lines(&[start.clone(), odd.clone()]));
        assert_eq!(
            s.health.uncertain.as_deref(),
            Some("a Copilot \"tool.execution_start\" record c9watch cannot read")
        );
        let prompt = event("user.message", json!({"content": "x"}));
        assert_eq!(
            summarize(&lines(&[start.clone(), odd, prompt]))
                .health
                .uncertain,
            None
        );
        // An unknown event type is counted, and does not make it uncertain.
        let new = event("assistant.brand_new", json!({}));
        let s = summarize(&lines(&[start, new]));
        assert_eq!(s.health.unknown_types.get("assistant.brand_new"), Some(&1));
        assert_eq!(s.health.uncertain, None);
        // A last line without its newline is still being written.
        let s = summarize("{\"type\":\"user.message\",\"data\":{\"con");
        assert_eq!(s.health.records, 0);
    }

    #[test]
    fn an_uncertain_session_is_not_shown_as_waiting() {
        let tmp = tempfile::tempdir().unwrap();
        let records = [
            event(
                "session.start",
                json!({"sessionId": "s", "version": 1, "producer": "p", "copilotVersion": "1.0.121", "startTime": "2026-01-01T00:00:00Z", "context": {"cwd": "/tmp/p"}}),
            ),
            event(
                "permission.requested",
                json!({"requestId": "r1", "permissionRequest": {"kind": "shell"}}),
            ),
            event("tool.execution_start", json!({"tool": "renamed field"})),
        ];
        write_log(tmp.path(), "s-1", &records, Duration::from_secs(5));
        let (sessions, _) = enrich_detected_sessions(
            detect_under(tmp.path()).unwrap(),
            DetectionDiagnostics::default(),
        )
        .unwrap();
        assert_eq!(sessions[0].status, SessionStatus::Connecting);
        assert_eq!(sessions[0].waiting_for, None);
        assert!(sessions[0].status_certainty_reason.is_some());
    }

    #[test]
    fn windows_and_shutdown_decide_what_is_listed() {
        let tmp = tempfile::tempdir().unwrap();
        let start = event(
            "session.start",
            json!({"sessionId": "s", "version": 1, "producer": "p", "copilotVersion": "1.0.121", "startTime": "2026-01-01T00:00:00Z"}),
        );
        let prompt = event("user.message", json!({"content": "x"}));
        let shutdown = event("session.shutdown", json!({"shutdownType": "routine"}));
        write_log(
            tmp.path(),
            "idle-old",
            std::slice::from_ref(&start),
            Duration::from_secs(IDLE_WINDOW_SECS + 5),
        );
        write_log(
            tmp.path(),
            "working-old",
            &[start.clone(), prompt.clone()],
            Duration::from_secs(IDLE_WINDOW_SECS + 5),
        );
        write_log(
            tmp.path(),
            "ended",
            &[start.clone(), shutdown],
            Duration::from_secs(5),
        );
        write_log(
            tmp.path(),
            "too-old",
            &[start, prompt],
            Duration::from_secs(ACTIVE_WINDOW_SECS + 5),
        );
        let ids: Vec<_> = detect_under(tmp.path())
            .unwrap()
            .into_iter()
            .filter_map(|d| d.session_id)
            .collect();
        assert_eq!(ids, ["working-old"]);
        assert_eq!(detect_under(&tmp.path().join("none")).unwrap().len(), 0);
    }

    fn start() -> Value {
        event(
            "session.start",
            json!({"sessionId": "s", "version": 1, "producer": "p", "copilotVersion": "1.0.121", "startTime": "2026-01-01T00:00:00Z", "context": {"cwd": "/tmp/p"}}),
        )
    }

    fn asked() -> Value {
        event(
            "permission.requested",
            json!({"requestId": "r1", "permissionRequest": {"kind": "shell"}}),
        )
    }

    /// The ms of the test events' `timestamp`.
    fn event_ms() -> i64 {
        chrono::DateTime::parse_from_rfc3339("2026-01-01T00:00:00Z")
            .unwrap()
            .timestamp_millis()
    }

    /// M9 review (HIGH): a permission request that a later record shows is
    /// over does not stay pending.
    #[test]
    fn a_permission_request_ends_with_its_turn() {
        let prompt = event("user.message", json!({"content": "x"}));
        let tool = event(
            "tool.execution_start",
            json!({"toolCallId": "c1", "toolName": "bash"}),
        );
        let head = [start(), prompt.clone(), tool, asked()];
        let with = |tail: &[Value]| {
            let mut records = head.to_vec();
            records.extend_from_slice(tail);
            summarize(&lines(&records))
        };
        let s = with(&[]);
        assert_eq!(s.phase, Phase::Waiting);
        let abort = event("abort", json!({"reason": "user_initiated"}));
        let s = with(&[abort]);
        assert_eq!((s.phase, s.pending_tool_name), (Phase::Idle, None));
        let error = event(
            "session.error",
            json!({"errorType": "model", "message": "m"}),
        );
        let s = with(&[error]);
        assert_eq!((s.phase, s.pending_tool_name), (Phase::Idle, None));
        assert!(s.ended_with_error);
        let reply = event(
            "assistant.message",
            json!({"messageId": "m2", "content": "done"}),
        );
        let end = event("assistant.turn_end", json!({"turnId": "0"}));
        // The request is over; the tool it was for has no completion, so
        // the turn still reads as working (uncertain after 10 minutes).
        let s = with(&[reply.clone(), end.clone()]);
        assert_eq!((s.phase, s.pending_tool_name), (Phase::Working, None));
        let done = event(
            "tool.execution_complete",
            json!({"toolCallId": "c1", "success": false}),
        );
        let s = with(&[done, reply, end]);
        assert_eq!((s.phase, s.pending_tool_name), (Phase::Idle, None));
        // The user typed again.
        assert_eq!(with(&[prompt]).phase, Phase::Working);
        // A request a hook already answered asks nothing of the user.
        let mut hooked = asked();
        hooked["data"]["resolvedByHook"] = json!(true);
        let mut records = head[..3].to_vec();
        records.push(hooked);
        assert_eq!(summarize(&lines(&records)).phase, Phase::Working);
    }

    /// M9 review (HIGH): a request a rule approves is written too, so one
    /// counts as waiting only after 35 s.
    #[test]
    fn a_permission_request_waits_only_after_the_grace_period() {
        let text = lines(&[start(), asked()]);
        let at = event_ms();
        let soon = summarize_at(&text, at + PERMISSION_GRACE_MS - 1);
        assert_eq!((soon.phase, soon.pending_tool_name), (Phase::Working, None));
        let later = summarize_at(&text, at + PERMISSION_GRACE_MS);
        assert_eq!(
            (later.phase, later.pending_tool_name),
            (Phase::Waiting, Some("shell".into()))
        );
        // With no readable time, the log's last write counts.
        let mut untimed = asked();
        untimed.as_object_mut().unwrap().remove("timestamp");
        let mut state = LogState::default();
        for line in lines(&[start(), untimed]).lines() {
            state.read_line(line);
        }
        assert_eq!(state.view(at, at - 1000).phase, Phase::Working);
        assert_eq!(
            state.view(at, at - PERMISSION_GRACE_MS).phase,
            Phase::Waiting
        );
    }

    fn listed(home: &Path) -> Vec<Session> {
        enrich_detected_sessions(detect_under(home).unwrap(), DetectionDiagnostics::default())
            .unwrap()
            .0
    }

    /// M9 review (MEDIUM 1): a turn in flight with no write for over 10
    /// minutes is uncertain; an ended turn stays idle and certain.
    #[test]
    fn a_long_silent_turn_is_uncertain_and_an_idle_one_is_not() {
        let tmp = tempfile::tempdir().unwrap();
        let prompt = event("user.message", json!({"content": "x"}));
        let reply = event(
            "assistant.message",
            json!({"messageId": "m2", "content": "done"}),
        );
        let end = event("assistant.turn_end", json!({"turnId": "0"}));
        let old = Duration::from_secs(STALE_SECS + 5);
        write_log(tmp.path(), "a-working", &[start(), prompt.clone()], old);
        write_log(
            tmp.path(),
            "b-waiting",
            &[start(), prompt.clone(), asked()],
            old,
        );
        write_log(
            tmp.path(),
            "c-idle",
            &[start(), prompt.clone(), reply, end],
            old,
        );
        write_log(
            tmp.path(),
            "d-recent",
            &[start(), prompt],
            Duration::from_secs(STALE_SECS - 5),
        );
        let sessions = listed(tmp.path());
        let by_id = |id: &str| sessions.iter().find(|s| s.id == id).unwrap();
        for id in ["a-working", "b-waiting"] {
            let s = by_id(id);
            assert_eq!(s.status, SessionStatus::Connecting, "{id}");
            assert!(s.is_uncertain(), "{id}");
            assert_eq!(s.status_certainty_reason.as_deref(), Some(STALE_REASON));
            assert_eq!(s.pending_tool_name, None);
        }
        let idle = by_id("c-idle");
        assert_eq!(idle.status, SessionStatus::WaitingForInput);
        assert!(!idle.is_uncertain());
        let recent = by_id("d-recent");
        assert_eq!(recent.status, SessionStatus::Working);
        assert!(!recent.is_uncertain());
    }

    fn read_whole(log: &Path) -> CachedLog {
        read_log(log, &std::fs::metadata(log).unwrap(), None).unwrap()
    }

    fn set_age(log: &Path, age: Duration) {
        std::fs::File::options()
            .write(true)
            .open(log)
            .unwrap()
            .set_modified(SystemTime::now() - age)
            .unwrap();
    }

    /// M9 review (MEDIUM 3): an appended log is read from where the last
    /// read stopped; a shorter or rewritten one is read again whole.
    #[test]
    fn the_cache_follows_appends_and_rewrites() {
        use std::io::Write;
        let tmp = tempfile::tempdir().unwrap();
        let prompt = event("user.message", json!({"content": "x"}));
        let log = write_log(
            tmp.path(),
            "s-1",
            &[start(), prompt.clone()],
            Duration::from_secs(30),
        );
        let first = read_whole(&log);
        assert_eq!(first.state.summary.health.records, 2);
        assert_eq!(first.offset, std::fs::metadata(&log).unwrap().len());
        assert_eq!(listed(tmp.path())[0].status, SessionStatus::Working);

        // Appended, with a last line still being written.
        let reply = event(
            "assistant.message",
            json!({"messageId": "m2", "content": "done"}),
        );
        let end = event("assistant.turn_end", json!({"turnId": "0"}));
        let mut file = std::fs::File::options().append(true).open(&log).unwrap();
        file.write_all(lines(&[reply, end]).as_bytes()).unwrap();
        file.write_all(b"{\"type\":\"user.mes").unwrap();
        drop(file);
        set_age(&log, Duration::from_secs(20));
        let meta = std::fs::metadata(&log).unwrap();
        let next = read_log(&log, &meta, Some(first.clone())).unwrap();
        assert_eq!(next.state.summary.health.records, 4);
        assert_eq!(next.offset + 17, meta.len());
        assert_eq!(listed(tmp.path())[0].status, SessionStatus::WaitingForInput);

        // A rewritten log with the same first bytes' length but other
        // content, longer than what was read: read whole.
        let other = event("user.message", json!({"content": "y"}));
        let mut other_start = start();
        other_start["id"] = json!("f");
        write_log(
            tmp.path(),
            "s-1",
            &[other_start, other.clone(), other.clone(), other],
            Duration::from_secs(10),
        );
        let meta = std::fs::metadata(&log).unwrap();
        let rewritten = read_log(&log, &meta, Some(next.clone())).unwrap();
        assert_eq!(rewritten.state.summary.health.records, 4);
        assert_eq!(rewritten.state.summary.message_count, 3);
        assert_eq!(listed(tmp.path())[0].status, SessionStatus::Working);

        // A shorter log: read whole.
        write_log(tmp.path(), "s-1", &[start()], Duration::from_secs(5));
        let meta = std::fs::metadata(&log).unwrap();
        let shorter = read_log(&log, &meta, Some(rewritten)).unwrap();
        assert_eq!(shorter.state.summary.health.records, 1);
        assert_eq!(listed(tmp.path())[0].status, SessionStatus::WaitingForInput);
    }

    /// A line too long to hold counts as one unreadable record.
    #[test]
    fn an_overlong_line_is_unreadable_and_skipped() {
        use std::io::Write;
        let tmp = tempfile::tempdir().unwrap();
        let log = write_log(tmp.path(), "s-1", &[start()], Duration::ZERO);
        let mut file = std::fs::File::options().append(true).open(&log).unwrap();
        file.write_all(&vec![b'x'; MAX_LINE_BYTES + 10]).unwrap();
        file.write_all(b"\n").unwrap();
        file.write_all(lines(&[event("user.message", json!({"content": "x"}))]).as_bytes())
            .unwrap();
        drop(file);
        let read = read_whole(&log);
        assert_eq!(read.state.summary.health.records, 3);
        assert_eq!(read.state.summary.health.unreadable_records, 1);
        assert_eq!(read.state.summary.message_count, 1);
        assert_eq!(read.offset, std::fs::metadata(&log).unwrap().len());
    }

    /// M9 review (LOW): a log with no complete record is not listed.
    #[test]
    fn an_empty_log_is_left_out() {
        let tmp = tempfile::tempdir().unwrap();
        write_log(tmp.path(), "empty", &[], Duration::ZERO);
        let log = write_log(tmp.path(), "partial", &[], Duration::ZERO);
        std::fs::write(&log, b"{\"type\":\"session.st").unwrap();
        assert!(detect_under(tmp.path()).unwrap().is_empty());
    }

    /// M9 review (LOW): a session whose `events.jsonl` cannot be read is
    /// named as an unreadable source.
    #[test]
    fn an_unreadable_log_is_an_unreadable_source() {
        let tmp = tempfile::tempdir().unwrap();
        let root = sessions_root(tmp.path());
        write_log(tmp.path(), "fine", &[start()], Duration::ZERO);
        assert_eq!(CopilotAdapter.readable_root_problem(&root, "~/r"), None);
        std::fs::create_dir_all(root.join("odd").join("events.jsonl")).unwrap();
        assert_eq!(
            CopilotAdapter
                .readable_root_problem(&root, "~/r")
                .as_deref(),
            Some("~/r/odd/events.jsonl could not be read.")
        );
        std::fs::create_dir_all(root.join("odd2").join("events.jsonl")).unwrap();
        assert_eq!(
            CopilotAdapter
                .readable_root_problem(&root, "~/r")
                .as_deref(),
            Some("2 session logs under ~/r could not be read.")
        );
        // As `list` reports it.
        let unreadable = crate::harness::unreadable_sources_with(
            crate::session::adapters::registry(),
            crate::session::ProviderFilter::ALL,
            Some(tmp.path()),
            Vec::new(),
        );
        let copilot: Vec<_> = unreadable
            .iter()
            .filter(|u| u.provider == SessionProvider::Copilot)
            .map(|u| u.reason.as_str())
            .collect();
        assert_eq!(
            copilot,
            ["2 session logs under ~/.copilot/session-state could not be read."]
        );
        // The sessions that can be read are still listed.
        assert_eq!(detect_under(tmp.path()).unwrap().len(), 1);
    }

    /// M9 review (LOW): `doctor` says when `COPILOT_HOME` is set.
    #[test]
    fn doctor_says_copilot_home_is_not_followed() {
        use crate::harness::doctor::{report, DoctorEnv};
        let tmp = tempfile::tempdir().unwrap();
        let env = |copilot_home: Option<&str>| DoctorEnv {
            home: tmp.path().to_path_buf(),
            xdg_data_home: None,
            path_var: None,
            install_dirs: Vec::new(),
            probe_timeout: Duration::from_secs(2),
            opencode_server: None,
            copilot_home: copilot_home.map(Into::into),
            opencode_running: false,
        };
        let reasons = |copilot_home| {
            report(&env(copilot_home))
                .providers
                .into_iter()
                .find(|p| p.provider == SessionProvider::Copilot)
                .unwrap()
                .reasons
        };
        assert!(reasons(None)
            .iter()
            .all(|r| r.code != "copilotHomeNotFollowed"));
        let set = reasons(Some("/elsewhere"));
        let reason = set
            .iter()
            .find(|r| r.code == "copilotHomeNotFollowed")
            .unwrap();
        assert_eq!(
            reason.message,
            "COPILOT_HOME is set, and c9watch does not follow it: it reads only \
             ~/.copilot/session-state."
        );
    }

    /// An RFC 3339 time `ago` before now.
    fn ago_rfc3339(ago: Duration) -> String {
        (chrono::Utc::now() - chrono::Duration::from_std(ago).unwrap())
            .to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
    }

    fn at(mut record: Value, time: &str) -> Value {
        record["timestamp"] = json!(time);
        record
    }

    /// Pass-2 review, Medium: a Copilot wait is shown for at most 10
    /// minutes without a write, so a `waiting` alert of 10 minutes or more
    /// never fires for it, and `stalled` is not supported at all.
    #[test]
    fn a_waiting_alert_fires_only_before_the_wait_turns_uncertain() {
        use crate::session::alerts::{AlertInput, AlertRule, AlertRules, AlertState};
        assert!(!AlertRule::Stalled.supports(SessionProvider::Copilot));
        assert!(AlertRule::Waiting.supports(SessionProvider::Copilot));
        let alerts_at = |age_min: u64, threshold: u32| {
            let tmp = tempfile::tempdir().unwrap();
            let age = Duration::from_secs(age_min * 60);
            let time = ago_rfc3339(age);
            let records = [
                at(start(), &time),
                at(event("user.message", json!({"content": "x"})), &time),
                at(asked(), &time),
            ];
            write_log(tmp.path(), "s-1", &records, age);
            let session = listed(tmp.path()).remove(0);
            let input = AlertInput::from_session(&session);
            let rules = AlertRules {
                waiting: true,
                waiting_minutes: threshold,
                ..AlertRules::default()
            };
            let mut state = AlertState::default();
            let since = input.last_record_ms.unwrap();
            // Seen first while the wait was young, then now.
            assert!(state
                .evaluate(&rules, std::slice::from_ref(&input), None, since + 1000)
                .is_empty());
            let now = system_ms(SystemTime::now());
            let fired = state.evaluate(&rules, &[input], None, now);
            (session.status, fired.len())
        };
        assert_eq!(alerts_at(9, 9), (SessionStatus::NeedsAttention, 1));
        assert_eq!(alerts_at(9, 10), (SessionStatus::NeedsAttention, 0));
        assert_eq!(alerts_at(11, 10), (SessionStatus::Connecting, 0));
        assert_eq!(alerts_at(11, 1), (SessionStatus::Connecting, 0));
    }

    /// Pass-2 review, Low 1: a request time ahead of the log's last write
    /// counts as that write; one before the record it follows counts as
    /// that record's time.
    #[test]
    fn a_permission_request_time_is_clamped() {
        let base = event_ms();
        let time = |ms: i64| {
            chrono::DateTime::from_timestamp_millis(ms)
                .unwrap()
                .to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
        };
        let state_of = |records: &[Value]| {
            let mut state = LogState::default();
            for line in lines(records).lines() {
                state.read_line(line);
            }
            state
        };
        // An hour ahead: waiting 35 s after the last write.
        let ahead = state_of(&[
            at(start(), &time(base)),
            at(asked(), &time(base + 3_600_000)),
        ]);
        let written = base + 1000;
        assert_eq!(
            ahead.view(written + PERMISSION_GRACE_MS - 1, written).phase,
            Phase::Working
        );
        assert_eq!(
            ahead.view(written + PERMISSION_GRACE_MS, written).phase,
            Phase::Waiting
        );
        // A day behind the record before it: the grace counts from that
        // record.
        let behind = state_of(&[
            at(start(), &time(base)),
            at(asked(), &time(base - 86_400_000)),
        ]);
        let written = base + 1000;
        assert_eq!(
            behind.view(base + PERMISSION_GRACE_MS - 1, written).phase,
            Phase::Working
        );
        assert_eq!(
            behind.view(base + PERMISSION_GRACE_MS, written).phase,
            Phase::Waiting
        );
    }

    /// A `session.start` longer than [`HEAD_BYTES`], so two logs can share
    /// their first 4 KiB.
    fn long_start() -> Value {
        let mut s = start();
        s["data"]["padding"] = json!("p".repeat(HEAD_BYTES + 100));
        s
    }

    /// Pass-2 review, Low 2: a log rewritten at the same size or larger,
    /// with the same first 4 KiB, is read again whole.
    #[test]
    fn a_rewrite_with_the_same_head_is_read_again() {
        let tmp = tempfile::tempdir().unwrap();
        let first = event("user.message", json!({"content": "first prompt"}));
        let other = event("user.message", json!({"content": "other prompt"}));
        let log = write_log(
            tmp.path(),
            "s-1",
            &[long_start(), first.clone()],
            Duration::from_secs(30),
        );
        let read = read_whole(&log);
        assert_eq!(
            read.state.summary.first_prompt.as_deref(),
            Some("first prompt")
        );
        // Same size, another body.
        write_log(
            tmp.path(),
            "s-1",
            &[long_start(), other.clone()],
            Duration::from_secs(20),
        );
        let meta = std::fs::metadata(&log).unwrap();
        assert_eq!(meta.len(), read.offset);
        let same_size = read_log(&log, &meta, Some(read.clone())).unwrap();
        assert_eq!(
            same_size.state.summary.first_prompt.as_deref(),
            Some("other prompt")
        );
        assert_eq!(same_size.state.summary.message_count, 1);
        // Larger, another body.
        write_log(
            tmp.path(),
            "s-1",
            &[long_start(), other.clone(), other],
            Duration::from_secs(10),
        );
        let meta = std::fs::metadata(&log).unwrap();
        let larger = read_log(&log, &meta, Some(read.clone())).unwrap();
        assert_eq!(
            larger.state.summary.first_prompt.as_deref(),
            Some("other prompt")
        );
        assert_eq!(larger.state.summary.message_count, 2);
        // Replaced by another file with the very same bytes up to the
        // offset and more after: a new file (Unix), read whole.
        #[cfg(unix)]
        {
            let read = read_whole(&log);
            let replacement = log.with_extension("new");
            let mut bytes = std::fs::read(&log).unwrap();
            bytes.extend_from_slice(lines(&[event("abort", json!({}))]).as_bytes());
            std::fs::write(&replacement, &bytes).unwrap();
            std::fs::rename(&replacement, &log).unwrap();
            let meta = std::fs::metadata(&log).unwrap();
            let before = READS.with(|r| r.get());
            let mut stale = read.clone();
            // Poison the cached state: a whole read does not keep it.
            stale.state.summary.message_count = 99;
            let replaced = read_log(&log, &meta, Some(stale)).unwrap();
            assert_eq!(READS.with(|r| r.get()), before + 1);
            assert_eq!(replaced.state.summary.message_count, 2);
            // An append to the same file keeps the cached state.
            let mut file = std::fs::File::options().append(true).open(&log).unwrap();
            std::io::Write::write_all(&mut file, lines(&[event("abort", json!({}))]).as_bytes())
                .unwrap();
            drop(file);
            let meta = std::fs::metadata(&log).unwrap();
            let mut kept = replaced.clone();
            kept.state.summary.message_count = 99;
            let appended = read_log(&log, &meta, Some(kept)).unwrap();
            assert_eq!(appended.state.summary.message_count, 99);
        }
    }

    /// Pass-2 review, Low 3: more logs than the cache once held are not
    /// read again while they do not change.
    #[test]
    fn many_unchanged_logs_are_not_read_again() {
        let tmp = tempfile::tempdir().unwrap();
        let n = 140;
        for i in 0..n {
            write_log(
                tmp.path(),
                &format!("s-{i:03}"),
                &[start()],
                Duration::from_secs(60),
            );
        }
        let reads = || READS.with(|r| r.get());
        let before = reads();
        assert_eq!(detect_under(tmp.path()).unwrap().len(), n);
        assert_eq!(reads(), before + n);
        assert_eq!(detect_under(tmp.path()).unwrap().len(), n);
        assert_eq!(reads(), before + n);
        // Past the cap, the least recently used entry goes, not all.
        let mut cache = LogCache::default();
        for i in 0..=MAX_CACHED {
            cache.insert(PathBuf::from(format!("/l/{i}")), CachedLog::default());
        }
        assert_eq!(cache.logs.len(), MAX_CACHED);
        assert!(!cache.logs.contains_key(Path::new("/l/0")));
        assert!(cache.logs.contains_key(Path::new("/l/1")));
    }

    /// Pass-2 review, Low 4: a log outside the listing window is not
    /// checked.
    #[test]
    fn an_old_unreadable_log_is_not_reported() {
        let tmp = tempfile::tempdir().unwrap();
        let root = sessions_root(tmp.path());
        let odd = root.join("old").join("events.jsonl");
        std::fs::create_dir_all(&odd).unwrap();
        std::fs::File::open(&odd)
            .unwrap()
            .set_modified(SystemTime::now() - Duration::from_secs(ACTIVE_WINDOW_SECS + 60))
            .unwrap();
        assert_eq!(CopilotAdapter.readable_root_problem(&root, "~/r"), None);
    }

    /// A bare id that is a Copilot session's makes a bare rename ask for a
    /// provider (`ProviderSourceOwners::has_non_claude_session`).
    #[test]
    fn the_rename_guard_sees_copilot_sessions() {
        use crate::session::owners::other_provider_has_session_under;
        let tmp = tempfile::tempdir().unwrap();
        let start = event(
            "session.start",
            json!({"sessionId": "s", "version": 1, "producer": "p", "copilotVersion": "1.0.121", "startTime": "2026-01-01T00:00:00Z"}),
        );
        let id = "0b7e4c2a-0000-4000-8000-0000000000aa";
        write_log(tmp.path(), id, &[start], Duration::ZERO);
        assert!(other_provider_has_session_under(tmp.path(), id));
        assert!(!other_provider_has_session_under(tmp.path(), &id[..8]));
        assert!(!other_provider_has_session_under(tmp.path(), "missing"));
    }

    /// `source_state`: present with its log, gone with no session folder
    /// (or no log in it), unknown when a file stands where the folder
    /// should be.
    #[test]
    fn source_state_follows_the_session_folder() {
        use crate::session::local_index::SourceState;
        let tmp = tempfile::tempdir().unwrap();
        let id = "0b7e4c2a-0000-4000-8000-0000000000bb";
        let start = event(
            "session.start",
            json!({"sessionId": "s", "version": 1, "producer": "p", "copilotVersion": "1.0.121", "startTime": "2026-01-01T00:00:00Z"}),
        );
        write_log(tmp.path(), id, &[start], Duration::ZERO);
        let root = sessions_root(tmp.path());
        let log = root.join(id).join("events.jsonl");
        let state = |path: &Path| CopilotAdapter.source_state(path, id);
        assert_eq!(state(&log), SourceState::Present);
        assert_eq!(
            state(&root.join("gone").join("events.jsonl")),
            SourceState::Missing
        );
        std::fs::remove_file(&log).unwrap();
        assert_eq!(state(&log), SourceState::Missing);
        std::fs::write(root.join("a-file"), b"").unwrap();
        assert_eq!(
            state(&root.join("a-file").join("events.jsonl")),
            SourceState::Unknown
        );
    }

    /// `reference_ids_checked` names a session folder it cannot list; a
    /// missing one holds no session.
    #[test]
    fn reference_ids_checked_names_an_unreadable_folder() {
        let tmp = tempfile::tempdir().unwrap();
        assert_eq!(
            CopilotAdapter.reference_ids_checked(tmp.path(), ""),
            Ok(Vec::new())
        );
        let root = sessions_root(tmp.path());
        std::fs::create_dir_all(root.parent().unwrap()).unwrap();
        std::fs::write(&root, b"").unwrap();
        assert!(CopilotAdapter
            .reference_ids_checked(tmp.path(), "")
            .is_err());
        assert!(CopilotAdapter.reference_ids(tmp.path(), "").is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn an_unlistable_session_folder_is_an_error() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempfile::tempdir().unwrap();
        let root = sessions_root(tmp.path());
        std::fs::create_dir_all(&root).unwrap();
        std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o000)).unwrap();
        let listable = std::fs::read_dir(&root).is_ok(); // root ignores modes
        let result = detect_under(tmp.path());
        std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o755)).unwrap();
        if !listable {
            assert!(result.is_err());
        }
    }

    fn real_log(name: &str) -> String {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/copilot-real/1.0.128")
            .join(name);
        std::fs::read_to_string(path).unwrap()
    }

    /// The time of the last record of a log, in ms.
    fn last_record_ms(text: &str) -> i64 {
        text.lines()
            .filter_map(|l| serde_json::from_str::<Value>(l).ok())
            .filter_map(|v| record_ms(&v))
            .max()
            .unwrap()
    }

    #[test]
    fn versions_from_1_0_128_write_requests_only_for_prompts() {
        assert_eq!(parse_version("1.0.128"), Some((1, 0, 128)));
        assert_eq!(parse_version("1.1.0-beta.2"), Some((1, 1, 0)));
        assert_eq!(parse_version("2.0"), Some((2, 0, 0)));
        assert_eq!(parse_version("x"), None);
        assert!(requests_are_prompts(Some("1.0.128")));
        assert!(requests_are_prompts(Some("1.2.0")));
        assert!(!requests_are_prompts(Some("1.0.127")));
        assert!(!requests_are_prompts(Some("1.0.121")));
        assert!(!requests_are_prompts(None));
    }

    /// Every record type of the real 1.0.128 logs is one the registry
    /// knows, and each log reads without a record c9watch cannot place.
    #[test]
    fn real_1_0_128_logs_use_known_record_types() {
        let known = crate::harness::entry(SessionProvider::Copilot)
            .known_record_types
            .clone();
        for name in [
            "prompts-approved.jsonl",
            "allow-all-killed.jsonl",
            "prompt-open.jsonl",
        ] {
            let text = real_log(name);
            for line in text.lines() {
                let value: Value = serde_json::from_str(line).unwrap();
                let kind = value["type"].as_str().unwrap();
                assert!(known.iter().any(|k| k == kind), "{name}: {kind}");
            }
            let summary = summarize_at(&text, last_record_ms(&text));
            assert!(summary.health.unknown_types.is_empty(), "{name}");
            assert_eq!(summary.health.unreadable_records, 0, "{name}");
            assert_eq!(summary.health.uncertain, None, "{name}");
        }
    }

    /// A real 1.0.128 prompt is waiting as soon as its request is written;
    /// the answered, rule-allowed and allow-all logs end idle or ended.
    #[test]
    fn real_1_0_128_logs_replay_to_their_statuses() {
        let open = real_log("prompt-open.jsonl");
        let at = last_record_ms(&open);
        let summary = summarize_at(&open, at);
        assert_eq!(summary.phase, Phase::Waiting);
        assert_eq!(summary.pending_tool_name.as_deref(), Some("shell"));
        assert_eq!(summary.copilot_version.as_deref(), Some("1.0.128"));

        let approved = real_log("prompts-approved.jsonl");
        let summary = summarize_at(&approved, last_record_ms(&approved));
        assert_eq!(summary.phase, Phase::Ended);

        let killed = real_log("allow-all-killed.jsonl");
        let summary = summarize_at(&killed, last_record_ms(&killed));
        assert_eq!(summary.phase, Phase::Idle);
        assert_eq!(summary.pending_tool_name, None);

        // The same open request in a log from an older release still waits
        // out the grace period.
        let older = open.replace(
            "\"copilotVersion\":\"1.0.128\"",
            "\"copilotVersion\":\"1.0.121\"",
        );
        assert_eq!(summarize_at(&older, at).phase, Phase::Working);
        assert_eq!(
            summarize_at(&older, at + PERMISSION_GRACE_MS).phase,
            Phase::Waiting
        );
    }

    fn write_lock(dir: &Path, pid: u32, age: Duration) {
        let lock = dir.join(format!("inuse.{pid}.lock"));
        std::fs::write(&lock, pid.to_string()).unwrap();
        std::fs::File::options()
            .write(true)
            .open(&lock)
            .unwrap()
            .set_modified(SystemTime::now() - age)
            .unwrap();
    }

    #[test]
    fn in_use_locks_tell_a_running_process_from_a_gone_one() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let now = system_ms(SystemTime::now());
        let mut table = |pid: u32| match pid {
            // Started an hour ago: owns a lock written since.
            10 => ProcessStart::Running(Some(now - 3_600_000)),
            // Started a minute ago: a reused pid for an older lock.
            11 => ProcessStart::Running(Some(now - 60_000)),
            12 => ProcessStart::Running(None),
            13 => ProcessStart::Unknown,
            _ => ProcessStart::NotRunning,
        };
        assert_eq!(lock_owner(dir, &mut table), LockOwner::NoLock);
        std::fs::write(dir.join("inuse.10.hold"), "").unwrap();
        std::fs::write(dir.join("inuse.x.lock"), "").unwrap();
        assert_eq!(lock_owner(dir, &mut table), LockOwner::NoLock);

        write_lock(dir, 99, Duration::from_secs(600));
        assert_eq!(lock_owner(dir, &mut table), LockOwner::Gone);
        write_lock(dir, 11, Duration::from_secs(600));
        assert_eq!(lock_owner(dir, &mut table), LockOwner::Gone);
        write_lock(dir, 10, Duration::from_secs(600));
        assert_eq!(lock_owner(dir, &mut table), LockOwner::Running);

        let other = tempfile::tempdir().unwrap();
        write_lock(other.path(), 12, Duration::from_secs(600));
        assert_eq!(lock_owner(other.path(), &mut table), LockOwner::Running);
        let unknown = tempfile::tempdir().unwrap();
        write_lock(unknown.path(), 99, Duration::from_secs(600));
        write_lock(unknown.path(), 13, Duration::from_secs(600));
        assert_eq!(lock_owner(unknown.path(), &mut table), LockOwner::Unknown);
    }

    /// A killed Copilot CLI leaves its lock behind: its session is no
    /// longer listed. One whose process runs stays, and a long silent
    /// turn is not uncertain then.
    #[test]
    fn a_session_whose_locked_process_is_gone_is_not_listed() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path();
        let records = |version: &str| {
            vec![
                json!({"type": "session.start", "id": "1", "parentId": null, "timestamp": "2026-01-01T00:00:00Z",
                    "data": {"sessionId": "s", "version": 1, "producer": "p", "copilotVersion": version,
                        "startTime": "2026-01-01T00:00:00Z", "context": {"cwd": "/tmp/p"}}}),
                event("user.message", json!({"content": "go"})),
                event(
                    "tool.execution_start",
                    json!({"toolCallId": "c", "toolName": "bash"}),
                ),
            ]
        };
        let now = SystemTime::now();
        let now_ms = system_ms(now);
        let mut gone = |_: u32| ProcessStart::NotRunning;
        let mut running = |_: u32| ProcessStart::Running(Some(now_ms - 3_600_000));
        let stale = |sessions: &[DetectedSession]| {
            sessions[0]
                .payload
                .as_ref()
                .unwrap()
                .get::<CopilotSummary>()
                .unwrap()
                .stale
        };

        // An older release with no lock: listed, and uncertain after 10
        // silent minutes.
        let log = write_log(home, "s", &records("1.0.121"), Duration::from_secs(20 * 60));
        let sessions = detect_at(home, now, &mut gone).unwrap();
        assert_eq!(sessions.len(), 1);
        assert!(stale(&sessions));

        // 1.0.128 with no lock: no process has it open.
        write_log(home, "s", &records("1.0.128"), Duration::from_secs(20 * 60));
        assert!(detect_at(home, now, &mut gone).unwrap().is_empty());
        // ... unless the log is only just written (the lock follows).
        write_log(home, "s", &records("1.0.128"), Duration::from_secs(1));
        assert_eq!(detect_at(home, now, &mut gone).unwrap().len(), 1);

        // A lock left by a killed process hides it; one whose process runs
        // keeps it listed and certain.
        write_log(home, "s", &records("1.0.121"), Duration::from_secs(20 * 60));
        let dir = log.parent().unwrap();
        write_lock(dir, 4242, Duration::from_secs(30 * 60));
        assert!(detect_at(home, now, &mut gone).unwrap().is_empty());
        let sessions = detect_at(home, now, &mut running).unwrap();
        assert_eq!(sessions.len(), 1);
        assert!(!stale(&sessions));
    }
}
