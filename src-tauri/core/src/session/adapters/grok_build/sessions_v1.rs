//! Grok Build 1.x: the open-source CLI (github.com/xai-org/grok-build,
//! commit 2bdd1d6). What follows was read from that source and checked
//! against real logs of the CLI built from it (1.0.45, run with a stub
//! model; `tests/fixtures/grok-build-real/1.0.45`): a check allowed without
//! asking gets its `permission_resolved` within milliseconds, an asked one
//! when the user answers; a clean exit removes the `active_sessions.json`
//! entry and a SIGKILL leaves it.
//!
//! - `~/.grok/active_sessions.json` lists the open TUI sessions:
//!   `[{session_id, pid, cwd, opened_at}]`. A clean exit removes the entry; a
//!   crash leaves it (`xai-grok-active-sessions`). A session is listed while
//!   its entry's pid runs and did not start after `opened_at` (a later start
//!   is another process that got the pid). Headless runs (`grok -p`) do not
//!   register and are not listed.
//! - `~/.grok/sessions/<encoded cwd>/<session id>/events.jsonl` is the
//!   session's event log, one `{"ts": RFC 3339, "type": snake_case, ...}`
//!   per line (`xai-grok-session-events`). The status reads `turn_started`,
//!   `turn_ended`, `permission_requested`, `permission_resolved`,
//!   `tool_started` and `yolo_toggled`; every other type only keeps a turn
//!   open.
//! - `summary.json` next to it gives the title and model.
//!
//! Waiting is a heuristic. `permission_requested` is written for every
//! permission check, before Grok Build decides whether to ask
//! (`acp_session_impl/tool_calls.rs:1824`), so an open request is not proof
//! of a prompt: it counts only after [`GRACE_MS`] without its
//! `permission_resolved`, and never while the turn runs in yolo mode, where
//! nothing is asked. The grace is longer than the `auto` mode classifier's
//! default timeout (30 s, `util/config/resolve/auto_mode.rs`): in `auto`
//! mode a live model call decides before anything is shown, and the record
//! does not say whether the session runs in `auto` or `ask` mode (only
//! `yolo_mode` is written), so every check waits the long grace. The mode
//! the user last picked is saved in `~/.grok/config.toml` (`[ui]
//! permission_mode`), but for every running session at once, and a launch
//! flag, an environment variable or a remote setting can override it, so it
//! does not tell one session's mode either.

use super::{detected, plain_id, rfc3339, GrokBuildAdapter, GrokCard, Processes};
use crate::session::record_health::{describe, RecordHealth};
use crate::session::source::{DetectedSession, SessionProvider};
use crate::session::SessionStatus;
use serde_json::Value;
use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use std::time::SystemTime;

/// How long a permission check stays open before it counts as a prompt the
/// user has to answer: past the `auto` mode classifier's 30 s default
/// timeout, the same 35 s as c9watch's Codex guess
/// (`CODEX_ESCALATION_APPROVAL_DELAY_MS`). A classifier timeout raised in
/// the config (up to 120 s) can still pass it.
pub(crate) const GRACE_MS: i64 = 35_000;
/// Entries of `active_sessions.json` read.
const MAX_ACTIVE: usize = 256;
/// The most of one `events.jsonl` read per poll (its end).
const MAX_EVENTS_BYTES: u64 = 8 << 20;
/// The most of `active_sessions.json` or `summary.json` read.
const MAX_JSON_BYTES: u64 = 1 << 20;
/// Entries of one folder listed.
const MAX_DIR_ENTRIES: usize = 20_000;
/// Summaries kept between polls, by log path.
const MAX_CACHED: usize = 128;
/// `turn_ended` outcomes (`TurnOutcomeLabel`).
const OUTCOMES: [&str; 4] = ["completed", "cancelled", "error", "interrupted"];

/// `~/.grok/sessions` under `home` (the registry's first `dataRoot`).
/// `GROK_HOME`, which moves the whole folder, is not followed.
pub(crate) fn sessions_root(home: &Path) -> PathBuf {
    crate::harness::data_root(
        crate::harness::entry(SessionProvider::GrokBuild),
        home,
        None,
    )
}

/// `~/.grok/active_sessions.json`.
pub(crate) fn active_file(home: &Path) -> PathBuf {
    let root = sessions_root(home);
    root.parent().unwrap_or(home).join("active_sessions.json")
}

/// One open session of `active_sessions.json`.
#[derive(Debug, Clone)]
struct Active {
    session_id: String,
    pid: u32,
    cwd: String,
    opened_at_ms: Option<i64>,
}

fn parse_ms(ts: &str) -> Option<i64> {
    chrono::DateTime::parse_from_rfc3339(ts)
        .ok()
        .map(|t| t.timestamp_millis())
}

fn read_bounded(path: &Path, limit: u64) -> std::io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    std::fs::File::open(path)?
        .take(limit)
        .read_to_end(&mut bytes)?;
    Ok(bytes)
}

/// The entries of `active_sessions.json`. A missing file is no session; a
/// file that cannot be read or parsed is a problem (no 1.x session is
/// listed); an entry without one of its fields is left out.
fn read_active(home: &Path, problems: &mut Vec<String>) -> Vec<Active> {
    let path = active_file(home);
    let bytes = match read_bounded(&path, MAX_JSON_BYTES) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Vec::new(),
        Err(_) => {
            problems.push("~/.grok/active_sessions.json could not be read.".into());
            return Vec::new();
        }
    };
    // Grok Build reads an empty file as no sessions.
    if bytes.iter().all(u8::is_ascii_whitespace) {
        return Vec::new();
    }
    let Ok(Value::Array(entries)) = serde_json::from_slice::<Value>(&bytes) else {
        problems.push(
            "~/.grok/active_sessions.json has a Grok Build layout c9watch does not know.".into(),
        );
        return Vec::new();
    };
    entries
        .iter()
        .filter_map(|entry| {
            Some(Active {
                session_id: entry.get("session_id")?.as_str()?.to_string(),
                pid: u32::try_from(entry.get("pid")?.as_u64()?).ok()?,
                cwd: entry.get("cwd")?.as_str()?.to_string(),
                opened_at_ms: entry
                    .get("opened_at")
                    .and_then(Value::as_str)
                    .and_then(parse_ms),
            })
        })
        .filter(|a| plain_id(&a.session_id) && a.pid != 0)
        .take(MAX_ACTIVE)
        .collect()
}

fn subdirs(dir: &Path) -> impl Iterator<Item = PathBuf> {
    std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .take(MAX_DIR_ENTRIES)
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .map(|e| e.path())
}

/// `~/.grok/sessions/<encoded cwd>/<id>`, found by listing (the encoding of
/// a long cwd is a hash c9watch does not recompute).
fn session_dir(root: &Path, id: &str) -> Option<PathBuf> {
    if !plain_id(id) {
        return None;
    }
    subdirs(root).map(|b| b.join(id)).find(|p| p.is_dir())
}

/// Every 1.x session id under `home`, read from folder names only.
pub(crate) fn session_ids(home: &Path) -> Vec<String> {
    subdirs(&sessions_root(home))
        .flat_map(|bucket| subdirs(&bucket).collect::<Vec<_>>())
        .take(MAX_DIR_ENTRIES)
        .filter_map(|p| Some(p.file_name()?.to_str()?.to_string()))
        .filter(|id| plain_id(id))
        .collect()
}

/// What one `events.jsonl` says.
#[derive(Debug, Clone, Default)]
pub(crate) struct EventsSummary {
    pub(crate) turn_open: bool,
    pub(crate) yolo: bool,
    /// Permission checks with no `permission_resolved`: tool, time.
    pub(crate) pending: Vec<(String, Option<i64>)>,
    pub(crate) last_ts: String,
    pub(crate) turn_started_ms: Option<i64>,
    pub(crate) model: Option<String>,
    pub(crate) ended_with_error: bool,
    pub(crate) turns: u32,
    pub(crate) health: RecordHealth,
}

/// The event types the status reads.
pub(crate) fn is_status_type(kind: &str) -> bool {
    matches!(
        kind,
        "turn_started"
            | "turn_ended"
            | "permission_requested"
            | "permission_resolved"
            | "tool_started"
            | "yolo_toggled"
    )
}

/// Why a status record is not understood, or `None` when it is (or is not
/// a status record).
pub(crate) fn status_record_problem(value: &Value) -> Option<String> {
    let kind = value.get("type").and_then(Value::as_str)?;
    if !is_status_type(kind) {
        return None;
    }
    let text = |key: &str| value.get(key).and_then(Value::as_str);
    let flag = |key: &str| value.get(key).and_then(Value::as_bool);
    let readable = match kind {
        "turn_started" => flag("yolo_mode").is_some(),
        "yolo_toggled" => flag("enabled").is_some(),
        "turn_ended" => {
            let outcome = text("outcome");
            if outcome.is_some_and(|o| !OUTCOMES.contains(&o)) {
                return Some(format!(
                    "a Grok Build turn_ended record with the outcome {}",
                    describe(outcome)
                ));
            }
            outcome.is_some()
        }
        _ => text("tool_name").is_some(),
    };
    (!readable).then(|| {
        format!(
            "a Grok Build {} record c9watch cannot read",
            describe(Some(kind))
        )
    })
}

/// Reads a log's text. A last line without its newline is still being
/// written and is left out; a log cut at its start (more than
/// [`MAX_EVENTS_BYTES`]) loses its first, partial line.
pub(crate) fn summarize(text: &str, cut: bool) -> EventsSummary {
    let complete = match text.rfind('\n') {
        Some(i) => &text[..i],
        None => "",
    };
    let complete = if cut {
        complete.split_once('\n').map_or("", |(_, rest)| rest)
    } else {
        complete
    };
    let mut summary = EventsSummary::default();
    for line in complete.split('\n') {
        if line.trim().is_empty() {
            continue;
        }
        summary.health.observe_line_with(&GrokBuildAdapter, line);
        let Ok(value) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        if let Some(ts) = value.get("ts").and_then(Value::as_str) {
            summary.last_ts = ts.to_string();
        }
        if status_record_problem(&value).is_some() {
            continue;
        }
        apply(&mut summary, &value);
    }
    summary
}

fn apply(s: &mut EventsSummary, value: &Value) {
    let text = |key: &str| value.get(key).and_then(Value::as_str);
    let ts = text("ts").and_then(parse_ms);
    match text("type").unwrap_or_default() {
        "turn_started" => {
            s.turn_open = true;
            s.yolo = value.get("yolo_mode").and_then(Value::as_bool) == Some(true);
            s.pending.clear();
            s.turn_started_ms = ts;
            s.model = text("model_id").map(str::to_string).or(s.model.take());
            s.ended_with_error = false;
            s.turns += 1;
        }
        "yolo_toggled" => s.yolo = value.get("enabled").and_then(Value::as_bool) == Some(true),
        "permission_requested" => {
            s.turn_open = true;
            s.pending
                .push((text("tool_name").unwrap_or_default().to_string(), ts));
        }
        "permission_resolved" => {
            let tool = text("tool_name").unwrap_or_default();
            let at = s.pending.iter().position(|(t, _)| t == tool).unwrap_or(0);
            if at < s.pending.len() {
                s.pending.remove(at);
            }
        }
        "turn_ended" => {
            s.turn_open = false;
            s.pending.clear();
            s.ended_with_error = text("outcome") == Some("error");
        }
        // Written inside a turn only.
        "tool_started" | "tool_completed" | "phase_changed" | "first_token" | "loop_started"
        | "interjected" => s.turn_open = true,
        _ => {}
    }
}

/// The status a summary gives at `now_ms`, and the tool a prompt waits on.
pub(crate) fn status_at(s: &EventsSummary, now_ms: i64) -> (SessionStatus, Option<String>) {
    if !s.turn_open {
        return (SessionStatus::WaitingForInput, None);
    }
    match s.pending.first() {
        Some((tool, Some(at))) if !s.yolo && now_ms - at >= GRACE_MS => {
            (SessionStatus::NeedsAttention, Some(tool.clone()))
        }
        _ => (SessionStatus::Working, None),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FileStamp {
    len: u64,
    modified: Option<SystemTime>,
}

/// The summary of the log at `path`, from the cache while the file is
/// unchanged. `None`: no log (a session with no turn yet).
fn events_summary(path: &Path) -> Option<EventsSummary> {
    static CACHE: LazyLock<Mutex<HashMap<PathBuf, (FileStamp, EventsSummary)>>> =
        LazyLock::new(|| Mutex::new(HashMap::new()));
    let meta = std::fs::metadata(path).ok()?;
    let stamp = FileStamp {
        len: meta.len(),
        modified: meta.modified().ok(),
    };
    if let Some(hit) = CACHE.lock().ok().and_then(|c| {
        c.get(path)
            .filter(|(s, _)| *s == stamp)
            .map(|(_, v)| v.clone())
    }) {
        return Some(hit);
    }
    let mut file = std::fs::File::open(path).ok()?;
    let cut = stamp.len > MAX_EVENTS_BYTES;
    if cut {
        file.seek(SeekFrom::Start(stamp.len - MAX_EVENTS_BYTES))
            .ok()?;
    }
    let mut bytes = Vec::new();
    file.take(MAX_EVENTS_BYTES).read_to_end(&mut bytes).ok()?;
    let summary = summarize(&String::from_utf8_lossy(&bytes), cut);
    if let Ok(mut cache) = CACHE.lock() {
        if cache.len() >= MAX_CACHED {
            cache.clear();
        }
        cache.insert(path.to_path_buf(), (stamp, summary.clone()));
    }
    Some(summary)
}

/// Title and model from `summary.json`: the title from `/rename` or the
/// generated one (`generated_title`), else `session_summary`.
fn read_summary_json(dir: &Path) -> (Option<String>, Option<String>) {
    let Some(value) = read_bounded(&dir.join("summary.json"), MAX_JSON_BYTES)
        .ok()
        .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
    else {
        return (None, None);
    };
    let text = |key: &str| {
        value
            .get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .map(str::to_string)
    };
    (
        text("generated_title").or_else(|| text("session_summary")),
        text("current_model_id"),
    )
}

/// The live 1.x sessions under `home` at `now_ms`.
pub(crate) fn detect(
    home: &Path,
    now_ms: i64,
    processes: &Processes,
    problems: &mut Vec<String>,
) -> Vec<DetectedSession> {
    let root = sessions_root(home);
    let mut sessions: Vec<DetectedSession> = Vec::new();
    for active in read_active(home, problems) {
        if !processes.alive(active.pid, active.opened_at_ms)
            || sessions
                .iter()
                .any(|s| s.session_id.as_deref() == Some(&active.session_id))
        {
            continue;
        }
        let dir = session_dir(&root, &active.session_id);
        let summary = dir
            .as_ref()
            .and_then(|d| events_summary(&d.join("events.jsonl")))
            .unwrap_or_default();
        let (title, summary_model) = dir
            .as_deref()
            .map(read_summary_json)
            .unwrap_or((None, None));
        let (status, pending_tool_name) = status_at(&summary, now_ms);
        let modified = if summary.last_ts.is_empty() {
            active.opened_at_ms.map(rfc3339).unwrap_or_default()
        } else {
            summary.last_ts.clone()
        };
        let card = GrokCard {
            status,
            uncertain: summary.health.uncertain.clone(),
            title,
            model: summary.model.clone().or(summary_model),
            modified,
            turn_started_at_ms: summary
                .turn_open
                .then_some(summary.turn_started_ms)
                .flatten(),
            pending_tool_name,
            ended_with_error: summary.ended_with_error,
            turns: summary.turns,
        };
        sessions.push(detected(
            active.session_id,
            &active.cwd,
            active.opened_at_ms,
            card,
        ));
    }
    sessions
}

#[cfg(test)]
pub(crate) mod test_support {
    use super::*;

    pub(crate) fn lines(records: &[Value]) -> String {
        records
            .iter()
            .map(|r| serde_json::to_string(r).unwrap() + "\n")
            .collect()
    }

    /// Writes one 1.x session of the fixture's shape under `home`:
    /// `activeSessions`, `bucket`, `summary` and `events`.
    pub(crate) fn write_v1_fixture(home: &Path, v1: &Value) {
        let grok = active_file(home).parent().unwrap().to_path_buf();
        std::fs::create_dir_all(&grok).unwrap();
        std::fs::write(
            active_file(home),
            serde_json::to_string_pretty(&v1["activeSessions"]).unwrap(),
        )
        .unwrap();
        let dir = sessions_root(home)
            .join(v1["bucket"].as_str().unwrap())
            .join(v1["sessionId"].as_str().unwrap());
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("summary.json"),
            serde_json::to_string_pretty(&v1["summary"]).unwrap(),
        )
        .unwrap();
        std::fs::write(
            dir.join("events.jsonl"),
            lines(v1["events"].as_array().unwrap()),
        )
        .unwrap();
    }

    pub(crate) fn v1_health(events: &Value) -> RecordHealth {
        summarize(&lines(events.as_array().unwrap()), false).health
    }

    /// The fixture's process table rows.
    pub(crate) fn fixture_processes(f: &Value) -> Vec<(u32, u64, bool)> {
        f["processes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| {
                (
                    p["pid"].as_u64().unwrap() as u32,
                    p["startSecs"].as_u64().unwrap(),
                    p["agentHost"].as_bool().unwrap(),
                )
            })
            .collect()
    }

    /// One `events.jsonl` record `ago_ms` before `now_ms`.
    pub(crate) fn event(kind: &str, now_ms: i64, ago_ms: i64, fields: Value) -> Value {
        let mut record = serde_json::json!({"ts": rfc3339(now_ms - ago_ms), "type": kind});
        if let (Some(record), Value::Object(fields)) = (record.as_object_mut(), fields) {
            record.extend(fields);
        }
        record
    }

    /// Writes a 1.x session `id` whose process `pid` opened it `opened_ago_ms`
    /// before `now_ms`, with `events`.
    pub(crate) fn write_v1_session(
        home: &Path,
        id: &str,
        pid: u32,
        now_ms: i64,
        opened_ago_ms: i64,
        events: &[Value],
    ) {
        let v1 = serde_json::json!({
            "sessionId": id,
            "bucket": "%2Ftmp%2Fgrok-fixture",
            "activeSessions": [{"session_id": id, "pid": pid, "cwd": "/tmp/grok-fixture",
                "opened_at": rfc3339(now_ms - opened_ago_ms)}],
            "summary": {},
            "events": events,
        });
        write_v1_fixture(home, &v1);
    }
}

#[cfg(test)]
mod tests {
    use super::test_support::*;
    use super::*;
    use crate::session::adapters::grok_build::test_support::processes;
    use serde_json::json;

    const NOW: i64 = 1_800_000_000_000;

    fn status(records: &[Value]) -> (SessionStatus, Option<String>) {
        status_at(&summarize(&lines(records), false), NOW)
    }

    fn started(ago: i64, yolo: bool) -> Value {
        event(
            "turn_started",
            NOW,
            ago,
            json!({"session_id": "s", "turn_number": 1, "model_id": "synthetic-model",
                "yolo_mode": yolo, "conversation_message_count": 1,
                "session_relationship": "primary", "schema_version": "1.0"}),
        )
    }

    fn asked(ago: i64) -> Value {
        event(
            "permission_requested",
            NOW,
            ago,
            json!({"tool_name": "run_terminal_cmd"}),
        )
    }

    #[test]
    fn statuses_follow_the_turn_and_the_permission_checks() {
        assert_eq!(status(&[]).0, SessionStatus::WaitingForInput);
        assert_eq!(status(&[started(100_000, false)]).0, SessionStatus::Working);
        // A check that is still open after the grace time waits.
        assert_eq!(
            status(&[started(100_000, false), asked(GRACE_MS)]),
            (
                SessionStatus::NeedsAttention,
                Some("run_terminal_cmd".into())
            )
        );
        // A fresh check is likely decided without asking.
        assert_eq!(
            status(&[started(100_000, false), asked(GRACE_MS - 1)]).0,
            SessionStatus::Working
        );
        // Nothing is asked in yolo mode.
        assert_eq!(
            status(&[started(100_000, true), asked(GRACE_MS)]).0,
            SessionStatus::Working
        );
        let toggled = event("yolo_toggled", NOW, 60_000, json!({"enabled": true}));
        assert_eq!(
            status(&[started(100_000, false), toggled, asked(GRACE_MS)]).0,
            SessionStatus::Working
        );
        let resolved = event(
            "permission_resolved",
            NOW,
            4_000,
            json!({"tool_name": "run_terminal_cmd", "decision": "allow", "wait_ms": 1000}),
        );
        assert_eq!(
            status(&[started(100_000, false), asked(GRACE_MS), resolved]).0,
            SessionStatus::Working
        );
        let ended = |outcome: &str| event("turn_ended", NOW, 1_000, json!({ "outcome": outcome }));
        for outcome in OUTCOMES {
            let s = summarize(
                &lines(&[started(100_000, false), asked(GRACE_MS), ended(outcome)]),
                false,
            );
            assert_eq!(status_at(&s, NOW).0, SessionStatus::WaitingForInput);
            assert_eq!(s.ended_with_error, outcome == "error");
        }
        // A tool event keeps a turn open when its start was cut off.
        let tool = event(
            "tool_started",
            NOW,
            1_000,
            json!({"tool_name": "read_file"}),
        );
        assert_eq!(status(&[tool]).0, SessionStatus::Working);
    }

    /// Logs of a real Grok Build 1.0.45 session (open-source CLI built from
    /// grok-build 2bdd1d6, stub model; see the fixtures' README).
    fn real_v1(case: &str) -> (EventsSummary, i64) {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/grok-build-real/1.0.45")
            .join(case)
            .join("events.jsonl");
        let s = summarize(&std::fs::read_to_string(path).unwrap(), false);
        let last = parse_ms(&s.last_ts).unwrap();
        (s, last)
    }

    #[test]
    fn real_1_0_45_logs_read_as_the_source_said() {
        // A prompt open since the last record: a check, not yet a prompt
        // until the grace passes (the record does not say ask or auto).
        let (open, last) = real_v1("prompt-open");
        assert!(open.health.unknown_types.is_empty(), "{:?}", open.health);
        assert_eq!(open.health.uncertain, None);
        assert!(!open.yolo);
        assert_eq!(open.model.as_deref(), Some("m"));
        assert_eq!(status_at(&open, last + 1_000).0, SessionStatus::Working);
        assert_eq!(
            status_at(&open, last + GRACE_MS),
            (
                SessionStatus::NeedsAttention,
                Some("run_terminal_command".into())
            )
        );
        // Checks allowed without asking were resolved within milliseconds;
        // the answered prompt closed its check and the turn ended.
        let (answered, last) = real_v1("answered");
        assert!(answered.health.unknown_types.is_empty());
        assert!(answered.pending.is_empty());
        assert_eq!(
            status_at(&answered, last + GRACE_MS).0,
            SessionStatus::WaitingForInput
        );
    }

    #[test]
    fn real_1_0_45_registry_lists_the_session_while_its_process_runs() {
        let tmp = tempfile::tempdir().unwrap();
        let real =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/grok-build-real/1.0.45");
        std::fs::create_dir_all(active_file(tmp.path()).parent().unwrap()).unwrap();
        std::fs::copy(real.join("active_sessions.json"), active_file(tmp.path())).unwrap();
        let dir = sessions_root(tmp.path())
            .join("%2Ftmp%2Fgrok-probe")
            .join("01a28a1d-4e6a-73c3-b68f-30b278831524");
        std::fs::create_dir_all(&dir).unwrap();
        for file in ["events.jsonl", "summary.json"] {
            std::fs::copy(real.join("prompt-open").join(file), dir.join(file)).unwrap();
        }
        let (_, last) = real_v1("prompt-open");
        let now = last + GRACE_MS;
        let opened = parse_ms("2026-12-18T17:05:06.217Z").unwrap();
        let live = processes(&[(30572, (opened / 1000 - 1) as u64, false)]);
        let mut problems = Vec::new();
        let found = detect(tmp.path(), now, &live, &mut problems);
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(found.len(), 1);
        let card = found[0]
            .payload
            .as_ref()
            .unwrap()
            .get::<GrokCard>()
            .unwrap();
        assert_eq!(card.status, SessionStatus::NeedsAttention);
        assert_eq!(
            card.pending_tool_name.as_deref(),
            Some("run_terminal_command")
        );
        // A SIGKILL leaves the entry; the dead pid hides it.
        assert!(detect(tmp.path(), now, &processes(&[]), &mut problems).is_empty());
    }

    #[test]
    fn a_status_record_c9watch_cannot_read_is_uncertain_until_a_known_one() {
        let odd = event("turn_ended", NOW, 1_000, json!({"outcome": "brand_new"}));
        let s = summarize(&lines(&[started(5_000, false), odd.clone()]), false);
        assert_eq!(
            s.health.uncertain.as_deref(),
            Some("a Grok Build turn_ended record with the outcome \"brand_new\"")
        );
        let missing = event("permission_requested", NOW, 1_000, json!({}));
        assert_eq!(
            summarize(&lines(&[missing]), false)
                .health
                .uncertain
                .as_deref(),
            Some("a Grok Build \"permission_requested\" record c9watch cannot read")
        );
        let s = summarize(&lines(&[odd, started(500, false)]), false);
        assert_eq!(s.health.uncertain, None);
        // An unknown type is counted and does not make it uncertain.
        let new = event("brand_new_event", NOW, 1, json!({}));
        let s = summarize(&lines(&[started(5_000, false), new]), false);
        assert_eq!(s.health.unknown_types.get("brand_new_event"), Some(&1));
        assert_eq!(s.health.uncertain, None);
        // A last line without its newline is still being written; a cut
        // log loses its first line.
        assert_eq!(
            summarize("{\"ts\":\"x\",\"type\":\"turn_st", false)
                .health
                .records,
            0
        );
        let text = lines(&[started(5_000, false), started(4_000, false)]);
        assert_eq!(summarize(&text, true).health.records, 1);
    }

    #[test]
    fn a_session_is_listed_while_its_process_runs() {
        let tmp = tempfile::tempdir().unwrap();
        let start_secs = (NOW / 1000 - 60) as u64;
        write_v1_session(
            tmp.path(),
            "s-1",
            4242,
            NOW,
            30_000,
            &[started(10_000, false)],
        );
        let mut problems = Vec::new();
        let live = processes(&[(4242, start_secs, false)]);
        let found = detect(tmp.path(), NOW, &live, &mut problems);
        assert_eq!(found.len(), 1);
        assert!(problems.is_empty());
        let card = found[0]
            .payload
            .as_ref()
            .unwrap()
            .get::<GrokCard>()
            .unwrap();
        assert_eq!(card.status, SessionStatus::Working);
        assert_eq!(card.model.as_deref(), Some("synthetic-model"));
        // Killed: the pid is gone.
        assert!(detect(tmp.path(), NOW, &processes(&[]), &mut problems).is_empty());
        // Reused: the pid's process started after the session opened.
        let reused = processes(&[(4242, (NOW / 1000) as u64, false)]);
        assert!(detect(tmp.path(), NOW, &reused, &mut problems).is_empty());
        assert!(problems.is_empty());
    }

    #[test]
    fn an_unreadable_registry_is_a_problem_and_an_odd_entry_is_skipped() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(active_file(tmp.path()).parent().unwrap()).unwrap();
        std::fs::write(active_file(tmp.path()), "{\"not\": \"a list\"}").unwrap();
        let mut problems = Vec::new();
        let live = processes(&[(4242, 1, false)]);
        assert!(detect(tmp.path(), NOW, &live, &mut problems).is_empty());
        assert_eq!(problems.len(), 1);
        // Grok Build reads an empty file as no sessions: no problem.
        for empty in ["", "\n  "] {
            std::fs::write(active_file(tmp.path()), empty).unwrap();
            let mut problems = Vec::new();
            assert!(detect(tmp.path(), NOW, &live, &mut problems).is_empty());
            assert!(problems.is_empty(), "{empty:?}: {problems:?}");
        }
        std::fs::write(
            active_file(tmp.path()),
            json!([{"session_id": "s-2", "pid": "not a number", "cwd": "/x"},
                {"session_id": "s-3", "pid": 4242, "cwd": "/x",
                 "opened_at": "2027-01-15T08:00:00.000Z"}])
            .to_string(),
        )
        .unwrap();
        let mut problems = Vec::new();
        let found = detect(tmp.path(), NOW, &live, &mut problems);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].session_id.as_deref(), Some("s-3"));
        assert!(problems.is_empty());
    }
}
