//! xAI's Grok Build CLI: preview, not verified. Two readers behind one
//! adapter, one per release line, both read only.
//!
//! - 1.x ([`sessions_v1`]), the open-source CLI (github.com/xai-org/grok-build,
//!   read at commit 2bdd1d6 on 2026-12-04): a session's `events.jsonl` under
//!   `~/.grok/sessions/<encoded cwd>/<session id>/` gives the status, and
//!   `~/.grok/active_sessions.json` plus the process table say whether the
//!   session's process still runs.
//! - 2.x ([`agent_host`]), the agent host bundled in Grok Build 2.0.9 (read
//!   from the published bundle without running it, 2026-12-04): each session
//!   is `~/.grok/agent-host/sessions/<session id>/` with a `meta.json` and a
//!   `session.sqlite`; the status is the last turn record of the session's
//!   root, and the host's own store (`~/.grok/agent-host/data.sqlite`) says
//!   which agent host process serves it.
//!
//! No real Grok Build record has been read: the corpus has none
//! (`corpusDir: null`), the tests run on records made by hand from those
//! sources (`tests/fixtures/grok-build-synthetic.json`), and nothing here is
//! an observation. `docs/roadmap-2026-12-decisions.md` ("Grok Build") lists
//! what a real capture has to settle.

mod agent_host;
mod sessions_v1;

#[cfg(test)]
pub(crate) use agent_host::STALE_RUN_MS;
#[cfg(test)]
pub(crate) use sessions_v1::GRACE_MS as V1_GRACE_MS;

use super::{Capabilities, DataSource, Detection, ProviderAdapter};
use crate::session::enrichment::{
    base_session, nickname_or_project, truncate_string, with_certainty, EnrichContext, Session,
};
use crate::session::owners::ProviderSourceOwners;
use crate::session::record_health::RecordHealth;
use crate::session::source::{
    health_from_last_timestamp, DetectedSession, DetectionDiagnostics, ProviderPayload,
    SessionIdentity, SessionProvider,
};
use crate::session::SessionStatus;
use serde_json::Value;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};

/// An idle session is listed while it was written this recently (2.x; a
/// 1.x session is listed while its process runs).
const IDLE_WINDOW_SECS: u64 = 30 * 60;
/// A working session is listed this long after its last write (2.x).
const ACTIVE_WINDOW_SECS: u64 = 4 * 60 * 60;

pub(crate) struct GrokBuildAdapter;

impl ProviderAdapter for GrokBuildAdapter {
    fn provider(&self) -> SessionProvider {
        SessionProvider::GrokBuild
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            // `~/.grok/sessions` (1.x record files), then the 2.x session
            // stores: the order of the registry's `dataRoot`.
            data_sources: &[DataSource::Files, DataSource::Database],
            detection: true,
            // 1.x only, and a heuristic (`sessions_v1`): 2.x keeps no wait
            // on disk.
            waiting_signal: true,
            error_marker: true,
            record_times: true,
            // A running 2.x turn with no write for 10 minutes turns
            // uncertain (`STALE_RUN_MS`), as Copilot's silent turn does, so
            // a `stalled` alert (15 minutes by default) would never fire for
            // 2.x. One capability covers both versions: no `stalled` for
            // Grok Build rather than one that works for 1.x only.
            silence_uncertain: true,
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

    fn observe_status_record(&self, health: &mut RecordHealth, value: &Value) {
        if let Some(problem) = sessions_v1::status_record_problem(value) {
            health.uncertain = Some(problem);
        } else if value
            .get("type")
            .and_then(Value::as_str)
            .is_some_and(sessions_v1::is_status_type)
        {
            health.uncertain = None;
        }
    }

    fn reference_ids(&self, home: &Path, prefix: &str) -> Vec<String> {
        let mut ids = sessions_v1::session_ids(home);
        ids.extend(agent_host::session_ids(home));
        ids.retain(|id| id.starts_with(prefix));
        ids.sort();
        ids.dedup();
        ids
    }

    /// [`ProviderAdapter::reference_ids`], or why a session folder that
    /// exists could not be listed. A missing folder holds no session.
    fn reference_ids_checked(&self, home: &Path, prefix: &str) -> Result<Vec<String>, String> {
        for (root, shown) in [
            (sessions_v1::sessions_root(home), "~/.grok/sessions"),
            (
                agent_host::sessions_root(home),
                "~/.grok/agent-host/sessions",
            ),
        ] {
            match std::fs::read_dir(&root) {
                Ok(_) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(_) => return Err(format!("{shown} could not be listed.")),
            }
        }
        Ok(self.reference_ids(home, prefix))
    }

    /// Whether a session's source still exists, decided by its session
    /// folder (`path` is the folder or a file in it): gone only when the
    /// folder is missing; unknown when it cannot be read or is not a folder.
    /// A 2.x folder is present only with its `meta.json`; without it the
    /// answer is unknown, never gone. No store is opened. Grok Build
    /// sessions are not in the local index yet (no `history`); this is what
    /// its sweep would ask.
    fn source_state(
        &self,
        path: &Path,
        session_id: &str,
    ) -> crate::session::local_index::SourceState {
        use crate::session::local_index::{source_state, SourceState};
        let named = |p: &Path| p.file_name().and_then(|n| n.to_str()) == Some(session_id);
        let dir = if named(path) {
            path
        } else {
            match path.parent() {
                Some(parent) if named(parent) => parent,
                _ => return source_state(path),
            }
        };
        match std::fs::metadata(dir) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => SourceState::Missing,
            Ok(meta) if meta.is_dir() => {
                let in_agent_host = dir
                    .parent()
                    .and_then(Path::parent)
                    .and_then(Path::file_name)
                    .is_some_and(|n| n == "agent-host");
                if in_agent_host && source_state(&dir.join("meta.json")) != SourceState::Present {
                    SourceState::Unknown
                } else {
                    SourceState::Present
                }
            }
            _ => SourceState::Unknown,
        }
    }

    /// A session store or the host's store that is locked or has a layout
    /// c9watch does not know, as the last detection of this home found it
    /// (roadmap M2 case (c)). Detection does not stop for it: the sessions
    /// it concerns are listed as uncertain, and the stores are not opened a
    /// second time here.
    fn readable_root_problem(&self, root: &Path, _shown_root: &str) -> Option<String> {
        LAST_PROBLEM.lock().ok()?.get(root).cloned()
    }

    fn enrich(
        &self,
        detected: DetectedSession,
        identity: SessionIdentity,
        ctx: &EnrichContext,
    ) -> Option<Session> {
        let mut card = detected
            .payload
            .as_ref()
            .and_then(|p| p.get::<GrokCard>())
            .cloned()?;
        // A `c9watch report --from grok` on the session: a reported wait
        // shows at once, unless the records say the turn ended after it and
        // no wait may outlast the turn (an unpaired wait, or one with a
        // subagent's call pending).
        let report = ctx
            .reports()
            .for_session(SessionProvider::GrokBuild, &identity.session_id);
        let idle = card.status == SessionStatus::WaitingForInput
            && report.is_none_or(|r| !r.has_wait_past_turn());
        let (status, pending_tool_name) = crate::session::report::overlay(
            card.status.clone(),
            card.pending_tool_name.clone(),
            report,
            idle.then(|| crate::session::report::rfc3339_ms(&card.modified))
                .flatten(),
            None,
        );
        card.status = status;
        card.pending_tool_name = pending_tool_name;
        let window = if card.status == SessionStatus::WaitingForInput {
            IDLE_WINDOW_SECS
        } else {
            ACTIVE_WINDOW_SECS
        };
        Some(with_certainty(
            card.uncertain.clone(),
            Session {
                session_name: nickname_or_project(&detected),
                // As for OpenCode: no prompt is read, the title stands in.
                first_prompt: card
                    .title
                    .as_deref()
                    .map(|t| truncate_string(t, 100))
                    .unwrap_or_default(),
                model: card.model.clone(),
                message_count: card.turns,
                modified: card.modified.clone(),
                status: card.status.clone(),
                turn_started_at_ms: card.turn_started_at_ms,
                source_health: Some(health_from_last_timestamp(&card.modified, window)),
                pending_tool_name: card.pending_tool_name.clone(),
                turn_ended_with_error: card.ended_with_error,
                ..base_session(detected, identity)
            },
        ))
    }
}

/// One session's card, as either reader made it.
#[derive(Debug, Clone)]
pub(crate) struct GrokCard {
    pub(crate) status: SessionStatus,
    /// Why the status cannot be told (roadmap M2 case (b)).
    pub(crate) uncertain: Option<String>,
    pub(crate) title: Option<String>,
    pub(crate) model: Option<String>,
    /// RFC 3339 time of the last record.
    pub(crate) modified: String,
    pub(crate) turn_started_at_ms: Option<i64>,
    pub(crate) pending_tool_name: Option<String>,
    pub(crate) ended_with_error: bool,
    pub(crate) turns: u32,
}

/// The processes c9watch saw, for both readers.
#[derive(Debug, Clone)]
pub(crate) enum Processes {
    /// The process table could not be read.
    Unavailable,
    /// pid → what c9watch knows of it.
    Live(HashMap<u32, ProcessInfo>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ProcessInfo {
    /// Start time, seconds since the epoch.
    pub(crate) start_secs: Option<u64>,
    /// The process may be a Grok Build 2.x agent host (not confirmed on a
    /// real machine): named `grok`, `grok-…` or `…agent-host…`, or a `node`
    /// or `bun` whose arguments name the agent host script
    /// (`xai-grok-agent-host.cjs`, the daemon the 2.0.9 binary spawns).
    pub(crate) agent_host: bool,
}

impl Processes {
    /// Whether `pid` runs and started no later than `started_by_ms` (+5 s):
    /// a later start is another process that got the pid. With no process
    /// table, `kill(pid, 0)` answers and reuse cannot be told.
    pub(crate) fn alive(&self, pid: u32, started_by_ms: Option<i64>) -> bool {
        match self {
            Self::Unavailable => crate::session::pid_check::pid_is_alive(pid),
            Self::Live(table) => table.get(&pid).is_some_and(|p| {
                let recorded = crate::session::pid_check::RecordedStart {
                    proc_start_secs: None,
                    started_at_ms: started_by_ms,
                };
                !crate::session::pid_check::pid_was_reused(&recorded, p.start_secs)
            }),
        }
    }

    /// Whether `pid`, named by a `sessionHost` key of a session last
    /// written at `written_ms`, still serves it: it runs and started no
    /// later than that write (+5 s), so it is not another process that got
    /// the pid since. The name is not required: the daemon that writes the
    /// keys is a bundled `node` whose arguments may not be readable. Only
    /// when the start time is unknown must it look like an agent host. With
    /// no process table, `kill(pid, 0)` answers.
    pub(crate) fn serves(&self, pid: u32, written_ms: i64) -> bool {
        match self {
            Self::Unavailable => crate::session::pid_check::pid_is_alive(pid),
            Self::Live(table) => table.get(&pid).is_some_and(|p| match p.start_secs {
                Some(_) => self.alive(pid, Some(written_ms)),
                None => p.agent_host,
            }),
        }
    }

    /// M8's rule: the 2.x stores are opened only while an agent host may
    /// run (one does, or the process table could not be read).
    pub(crate) fn agent_host_may_run(&self) -> bool {
        match self {
            Self::Unavailable => true,
            Self::Live(table) => table.values().any(|p| p.agent_host),
        }
    }
}

fn is_agent_host_name(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    name == "grok" || name.starts_with("grok-") || name.contains("agent-host")
}

/// [`is_agent_host_name`], or a JavaScript runtime running the agent host
/// script (the research's process map: `node …/xai-grok-agent-host.cjs`).
fn is_agent_host_process(name: &str, cmd: &[&str]) -> bool {
    if is_agent_host_name(name) {
        return true;
    }
    let runtime = matches!(
        name.to_ascii_lowercase().trim_end_matches(".exe"),
        "node" | "nodejs" | "bun"
    );
    runtime
        && cmd.iter().skip(1).any(|arg| {
            crate::session::pi_liveness::basename(arg)
                .to_ascii_lowercase()
                .contains("agent-host")
        })
}

/// One scan of the process table: names, start times and, to tell a
/// `node` agent host, arguments (read once per process; no working
/// folders, nothing kept). The `System` is kept so sysinfo adds new pids
/// only.
fn scan_processes() -> Processes {
    use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, UpdateKind};
    static SYSTEM: LazyLock<Mutex<sysinfo::System>> =
        LazyLock::new(|| Mutex::new(sysinfo::System::new()));
    if !sysinfo::IS_SUPPORTED_SYSTEM {
        return Processes::Unavailable;
    }
    let Ok(mut system) = SYSTEM.lock() else {
        return Processes::Unavailable;
    };
    system.refresh_processes_specifics(
        ProcessesToUpdate::All,
        true,
        ProcessRefreshKind::new().with_cmd(UpdateKind::OnlyIfNotSet),
    );
    // The table always holds c9watch itself; empty means it failed.
    if system.processes().is_empty() {
        return Processes::Unavailable;
    }
    Processes::Live(
        system
            .processes()
            .iter()
            .map(|(pid, process)| {
                (
                    pid.as_u32(),
                    ProcessInfo {
                        start_secs: Some(process.start_time()).filter(|s| *s > 0),
                        agent_host: process.name().to_str().is_some_and(|name| {
                            let cmd: Vec<&str> =
                                process.cmd().iter().filter_map(|a| a.to_str()).collect();
                            is_agent_host_process(name, &cmd)
                        }),
                    },
                )
            })
            .collect(),
    )
}

/// The last problem detection found per home, by the home's first data
/// root (`readable_root_problem`).
static LAST_PROBLEM: LazyLock<Mutex<HashMap<PathBuf, String>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

fn detect_now(home: &Path) -> Vec<DetectedSession> {
    let now_ms = chrono::Utc::now().timestamp_millis();
    // No Grok Build data: the process table is not read.
    if !sessions_v1::active_file(home).exists() && !agent_host::sessions_root(home).exists() {
        record_problem(home, None);
        return Vec::new();
    }
    detect_with(home, now_ms, &scan_processes())
}

/// Both readers' live sessions under `home` at `now_ms`, with `processes`
/// as the process table.
pub(crate) fn detect_with(home: &Path, now_ms: i64, processes: &Processes) -> Vec<DetectedSession> {
    let mut problems = Vec::new();
    let mut sessions = sessions_v1::detect(home, now_ms, processes, &mut problems);
    sessions.extend(agent_host::detect(home, now_ms, processes, &mut problems));
    record_problem(home, problems.into_iter().next());
    sessions.sort_by(|a, b| a.session_id.cmp(&b.session_id));
    sessions
}

fn record_problem(home: &Path, problem: Option<String>) {
    let root = sessions_v1::sessions_root(home);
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

/// A detected session of either reader.
fn detected(id: String, cwd: &str, started_at_ms: Option<i64>, card: GrokCard) -> DetectedSession {
    let project_name = crate::session::project_name_from_path(cwd);
    let base = DetectedSession::read_only(
        SessionProvider::GrokBuild,
        crate::session::source::SessionSurface::Cli,
        PathBuf::from(cwd),
        id,
        project_name,
    );
    DetectedSession {
        started_at_ms,
        payload: Some(ProviderPayload::new(card)),
        ..base
    }
}

/// RFC 3339 (milliseconds, UTC) of `ms`.
fn rfc3339(ms: i64) -> String {
    chrono::DateTime::from_timestamp_millis(ms)
        .map(|t| t.to_rfc3339_opts(chrono::SecondsFormat::Millis, true))
        .unwrap_or_default()
}

/// Whether `id` can name a session folder: no separator, not hidden.
fn plain_id(id: &str) -> bool {
    !id.is_empty() && !id.contains(['/', '\\']) && !id.starts_with('.') && id.len() <= 128
}

#[cfg(test)]
pub(crate) mod test_support {
    //! Synthetic Grok Build data for the tests: written by hand from the
    //! sources named in `tests/fixtures/grok-build-synthetic.json`, never
    //! by Grok Build.
    pub(crate) use super::agent_host::test_support::*;
    pub(crate) use super::sessions_v1::test_support::*;
    use super::{ProcessInfo, Processes};
    use std::collections::HashMap;

    pub(crate) fn fixture() -> serde_json::Value {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/grok-build-synthetic.json");
        serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
    }

    /// A process table of `(pid, start secs, agent host)`.
    pub(crate) fn processes(rows: &[(u32, u64, bool)]) -> Processes {
        Processes::Live(
            rows.iter()
                .map(|&(pid, start, agent_host)| {
                    (
                        pid,
                        ProcessInfo {
                            start_secs: Some(start),
                            agent_host,
                        },
                    )
                })
                .collect::<HashMap<_, _>>(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::test_support::*;
    use super::*;
    use crate::session::enrichment::enrich_detected_sessions;

    #[test]
    fn the_fixture_is_labelled_synthetic_and_unverified() {
        let f = fixture();
        assert_eq!(f["origin"], "synthetic");
        assert_eq!(f["realRecord"], false);
        for line in ["v1", "v2"] {
            let built = f["builtFrom"][line].as_str().unwrap();
            assert!(!built.is_empty(), "{line}");
        }
        let entry = crate::harness::entry(SessionProvider::GrokBuild);
        assert_eq!(entry.corpus_dir, None);
        assert_eq!(entry.verified_version, "");
        assert!(!entry.version_probe);
        assert!(!entry.monitor_hint);
        assert_eq!(entry.support, crate::harness::Support::Preview);
    }

    /// Both synthetic sessions through detection, the card and `c9watch
    /// list`'s output, compared with
    /// `tests/fixtures/cli-golden/list-grokBuild.json`.
    #[test]
    fn synthetic_fixture_replays_to_the_list_golden() {
        let f = fixture();
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().join("home");
        let now_ms = f["nowMs"].as_i64().unwrap();
        write_v1_fixture(&home, &f["v1"]);
        write_v2_fixture(&home, &f["v2"]);
        let table = processes(&fixture_processes(&f));
        let detected = detect_with(&home, now_ms, &table);
        assert_eq!(detected.len(), 2);
        let (sessions, _) =
            enrich_detected_sessions(detected, DetectionDiagnostics::default()).unwrap();
        assert_eq!(sessions.len(), 2);
        for (line, session) in [("v1", &f["v1"]), ("v2", &f["v2"])] {
            let id = session["sessionId"].as_str().unwrap();
            let card = sessions.iter().find(|s| s.id == id).expect(line);
            assert_eq!(card.provider, SessionProvider::GrokBuild);
            assert_eq!(
                serde_json::to_value(&card.status).unwrap(),
                session["expectedStatus"],
                "{line}"
            );
            assert_eq!(card.project_path, session["cwd"].as_str().unwrap());
            assert!(!card.can_open && !card.can_stop && !card.can_rename);
            assert!(!card.is_uncertain(), "{line}");
        }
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
            crate::session::corpus_support::check_raw_golden(&golden, "list-grokBuild", &text);
        }
    }

    #[test]
    fn every_fixture_record_type_is_known_and_understood() {
        let f = fixture();
        let health = v1_health(&f["v1"]["events"]);
        assert!(health.records > 0);
        assert!(health.unknown_types.is_empty(), "{health:?}");
        assert_eq!(health.unreadable_records, 0);
        assert_eq!(health.uncertain, None);
    }

    #[test]
    fn nothing_is_read_without_grok_build_data() {
        let tmp = tempfile::tempdir().unwrap();
        assert!(detect_now(tmp.path()).is_empty());
        assert!(GrokBuildAdapter
            .readable_root_problem(&sessions_v1::sessions_root(tmp.path()), "")
            .is_none());
    }

    #[test]
    fn reference_ids_come_from_both_lines_without_opening_a_store() {
        let f = fixture();
        let tmp = tempfile::tempdir().unwrap();
        write_v1_fixture(tmp.path(), &f["v1"]);
        write_v2_fixture(tmp.path(), &f["v2"]);
        let v1 = f["v1"]["sessionId"].as_str().unwrap().to_string();
        let v2 = f["v2"]["sessionId"].as_str().unwrap().to_string();
        let mut both = vec![v1.clone(), v2.clone()];
        both.sort();
        assert_eq!(GrokBuildAdapter.reference_ids(tmp.path(), ""), both);
        assert_eq!(GrokBuildAdapter.reference_ids(tmp.path(), &v1[..6]), [v1]);
        assert!(crate::session::owners::other_provider_has_session_under(
            tmp.path(),
            &v2
        ));
    }

    #[test]
    fn source_state_follows_the_session_folder_and_never_guesses_gone() {
        use crate::session::local_index::SourceState;
        let f = fixture();
        let tmp = tempfile::tempdir().unwrap();
        write_v1_fixture(tmp.path(), &f["v1"]);
        write_v2_fixture(tmp.path(), &f["v2"]);
        let v1 = f["v1"]["sessionId"].as_str().unwrap();
        let v2 = f["v2"]["sessionId"].as_str().unwrap();
        let state = |path: &Path, id: &str| GrokBuildAdapter.source_state(path, id);
        let v1_dir = sessions_v1::sessions_root(tmp.path())
            .join(f["v1"]["bucket"].as_str().unwrap())
            .join(v1);
        let v2_dir = agent_host::sessions_root(tmp.path()).join(v2);
        assert_eq!(
            state(&v1_dir.join("events.jsonl"), v1),
            SourceState::Present
        );
        assert_eq!(
            state(&v2_dir.join("session.sqlite"), v2),
            SourceState::Present
        );
        assert_eq!(state(&v2_dir, v2), SourceState::Present);
        // A 2.x folder without its meta.json: unknown, not gone.
        std::fs::remove_file(v2_dir.join("meta.json")).unwrap();
        assert_eq!(
            state(&v2_dir.join("session.sqlite"), v2),
            SourceState::Unknown
        );
        // Folders that are gone.
        std::fs::remove_dir_all(&v1_dir).unwrap();
        assert_eq!(
            state(&v1_dir.join("events.jsonl"), v1),
            SourceState::Missing
        );
        std::fs::remove_dir_all(&v2_dir).unwrap();
        assert_eq!(
            state(&v2_dir.join("session.sqlite"), v2),
            SourceState::Missing
        );
        // A file where the folder should be.
        std::fs::write(&v2_dir, b"").unwrap();
        assert_eq!(
            state(&v2_dir.join("session.sqlite"), v2),
            SourceState::Unknown
        );
    }

    #[cfg(unix)]
    #[test]
    fn reference_ids_checked_names_an_unlistable_folder() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempfile::tempdir().unwrap();
        assert_eq!(
            GrokBuildAdapter.reference_ids_checked(tmp.path(), ""),
            Ok(vec![])
        );
        let root = agent_host::sessions_root(tmp.path());
        std::fs::create_dir_all(&root).unwrap();
        std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o000)).unwrap();
        let listable = std::fs::read_dir(&root).is_ok(); // root ignores modes
        let result = GrokBuildAdapter.reference_ids_checked(tmp.path(), "");
        std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o755)).unwrap();
        if !listable {
            assert_eq!(
                result,
                Err("~/.grok/agent-host/sessions could not be listed.".to_string())
            );
        }
    }

    #[test]
    fn processes_tell_reuse_and_agent_hosts() {
        let table = processes(&[(10, 1_000, false), (11, 2_000, true)]);
        assert!(table.alive(10, Some(1_000_000)));
        // Started 100 s after the record said it had.
        assert!(!table.alive(10, Some(900_000)));
        assert!(!table.alive(12, None));
        assert!(table.agent_host_may_run());
        assert!(!processes(&[(10, 1, false)]).agent_host_may_run());
        assert!(Processes::Unavailable.agent_host_may_run());
        assert!(is_agent_host_name("grok") && is_agent_host_name("xai-grok-agent-host"));
        assert!(!is_agent_host_name("groker") && !is_agent_host_name("node"));
    }

    /// The 1.x approval guess at its bound, through the reader and the card:
    /// a permission check open 35 s (the literal, not `GRACE_MS`) shows
    /// NeedsAttention, one open 34.999 s still shows Working.
    #[test]
    fn a_1x_permission_check_shows_as_a_prompt_from_35_seconds() {
        use crate::session::enrichment::enrich_detected_sessions_with_reports;
        use crate::session::report::ReportSnapshot;
        let now = chrono::Utc::now().timestamp_millis();
        let id = "01b6e4c2-0000-7000-8000-0000000000d2";
        let status_after = |open_ms: i64| {
            let tmp = tempfile::tempdir().unwrap();
            let home = tmp.path().join("home");
            let start = serde_json::json!({"session_id": id, "turn_number": 1,
                "model_id": "m", "yolo_mode": false, "conversation_message_count": 1,
                "session_relationship": "primary", "schema_version": "1.0"});
            let events = [
                event("turn_started", now, 100_000, start),
                event(
                    "permission_requested",
                    now,
                    open_ms,
                    serde_json::json!({"tool_name": "run_terminal_cmd"}),
                ),
            ];
            write_v1_session(&home, id, 4_243, now, 120_000, &events);
            let table = processes(&[(4_243, (now / 1000 - 3600) as u64, false)]);
            let (sessions, _) = enrich_detected_sessions_with_reports(
                detect_with(&home, now, &table),
                DetectionDiagnostics::default(),
                &ReportSnapshot::from_records(Vec::new(), now),
            )
            .unwrap();
            sessions.into_iter().find(|s| s.id == id).unwrap().status
        };
        assert_eq!(status_after(35_000), SessionStatus::NeedsAttention);
        assert_eq!(status_after(34_999), SessionStatus::Working);
        assert_eq!(status_after(3_000), SessionStatus::Working);
    }

    /// A reported wait on a 1.x session through the card: it shows at once
    /// unless the records say the turn ended more than 2 s after it began
    /// and it cannot be a linked subagent's prompt.
    #[test]
    fn a_reported_wait_shows_unless_the_turn_ended_after_it() {
        use crate::session::enrichment::enrich_detected_sessions_with_reports;
        use crate::session::report::{BaseState, ReportRecord, ReportSnapshot, ReportWait};
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().join("home");
        let now = chrono::Utc::now().timestamp_millis();
        let id = "01b6e4c2-0000-7000-8000-0000000000d1";
        let start = serde_json::json!({"session_id": id, "turn_number": 1, "model_id": "m",
            "yolo_mode": false, "conversation_message_count": 1,
            "session_relationship": "primary", "schema_version": "1.0"});
        // The turn ended 10 s ago.
        let events = [
            event("turn_started", now, 60_000, start),
            event(
                "turn_ended",
                now,
                10_000,
                serde_json::json!({"outcome": "completed"}),
            ),
        ];
        write_v1_session(&home, id, 4_242, now, 120_000, &events);
        let table = processes(&[(4_242, (now / 1000 - 3600) as u64, false)]);
        let record = |session: &str, since: i64| ReportRecord {
            schema: crate::session::report::REPORT_SCHEMA,
            source: "grok".into(),
            session_id: session.into(),
            state: BaseState::Working,
            state_since_ms: since,
            updated_ms: now,
            progress_ms: None,
            waits: vec![ReportWait {
                tool_name: None,
                agent_id: None,
                since_ms: since,
                calls: Vec::new(),
                unpaired: false,
            }],
            subagent_waits_cleared_ms: None,
            project_path: None,
            grok: Default::default(),
        };
        let card = |records: Vec<ReportRecord>| {
            let snapshot = ReportSnapshot::from_records(records, now);
            let (sessions, _) = enrich_detected_sessions_with_reports(
                detect_with(&home, now, &table),
                DetectionDiagnostics::default(),
                &snapshot,
            )
            .unwrap();
            sessions.into_iter().find(|s| s.id == id).unwrap()
        };
        // Opened 30 s ago, before the turn ended: over.
        let s = card(vec![record(id, now - 30_000)]);
        assert_eq!(s.status, SessionStatus::WaitingForInput);
        // Opened 5 s ago, after the turn ended: shown.
        let s = card(vec![record(id, now - 5_000)]);
        assert_eq!(s.status, SessionStatus::NeedsAttention);
        assert!(!s.is_uncertain());
        // A record of another session changes nothing.
        let s = card(vec![record("other", now - 5_000)]);
        assert_eq!(s.status, SessionStatus::WaitingForInput);
        // Opened before the turn ended, but it may still be a linked
        // subagent's prompt (one of its candidate calls is a subagent's and
        // has no result): shown.
        let mut r = record(id, now - 30_000);
        r.waits[0].calls = vec!["c0ffee000001".into()];
        r.grok.pending_calls = vec![crate::session::report::PendingCall {
            call: "c0ffee000001".into(),
            agent: Some("0badf00d".into()),
        }];
        let s = card(vec![r.clone()]);
        assert_eq!(s.status, SessionStatus::NeedsAttention);
        // The same with the parent's own call: over.
        r.grok.pending_calls[0].agent = None;
        let s = card(vec![r]);
        assert_eq!(s.status, SessionStatus::WaitingForInput);
    }

    /// The daemon that writes the `sessionHost` keys is a `node` running the
    /// agent host script: it counts as an agent host by its arguments, and
    /// serves a session by its start time whatever its name.
    #[test]
    fn a_node_agent_host_counts_and_a_reused_pid_does_not() {
        let script = "/Users/u/.grok/bin/host-dist/bin/xai-grok-agent-host.cjs";
        assert!(is_agent_host_process("node", &["node", script, "--listen"]));
        assert!(is_agent_host_process("bun", &["bun", script]));
        assert!(is_agent_host_process("agent-host-2.0.9-darwin-arm64", &[]));
        assert!(!is_agent_host_process(
            "node",
            &["node", "/srv/app/server.js"]
        ));
        assert!(!is_agent_host_process("node", &["node"]));
        assert!(!is_agent_host_process("python3", &["python3", script]));

        // Written at 1_000_000 ms (1_000 s).
        let written = 1_000_000;
        // A `node` daemon (not named like a host) started before the write.
        let table = processes(&[(20, 900, false)]);
        assert!(table.serves(20, written));
        // Started within the 5 s margin after it: still the host.
        assert!(processes(&[(20, 1_005, false)]).serves(20, written));
        // Started later: another process got the pid.
        assert!(!processes(&[(20, 1_006, true)]).serves(20, written));
        assert!(!table.serves(21, written), "gone");
        // Start time unknown: only a process that looks like a host counts.
        let unknown = |agent_host| {
            Processes::Live(HashMap::from([(
                22,
                ProcessInfo {
                    start_secs: None,
                    agent_host,
                },
            )]))
        };
        assert!(unknown(true).serves(22, written));
        assert!(!unknown(false).serves(22, written));
    }
}
