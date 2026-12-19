use super::detector::encode_path_for_matching;
use super::hidden_sessions::HiddenSessionScanner;
use super::pid_check::{pid_was_reused, RecordedStart};
use super::pid_is_alive;
use super::source::{
    CliActivity, DetectedSession, DetectionDiagnostics, SessionDetectorError, SessionKind,
    SessionSource,
};
use super::teammates;
use serde::Deserialize;
use serde_json::{Map, Value};
use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant, SystemTime};
use wait_timeout::ChildExt;

#[derive(Deserialize, Debug, Clone)]
struct CliAgent {
    pid: u32,
    cwd: PathBuf,
    // `kind` was added alongside background-pinned sessions in CC 2.1.147.
    // 2.1.145–146 emit `claude agents --json` without it; default to "interactive".
    #[serde(default = "default_kind")]
    kind: String,
    #[serde(rename = "startedAt")]
    started_at: i64,
    #[serde(rename = "sessionId")]
    session_id: String,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    status: Option<String>,
}

fn default_kind() -> String {
    "interactive".to_string()
}

/// Longest a cached `claude agents --json` result is reused while the session
/// registry looks unchanged. Bounds staleness for anything the command reports
/// that doesn't touch `~/.claude/sessions/`.
const AGENTS_CACHE_MAX_AGE: Duration = Duration::from_secs(120);

/// Name, mtime and size of each `*.json` file in the session registry,
/// sorted by name. Claude Code rewrites a session's file on start, exit and
/// every status change, so an unchanged signature means the registry input to
/// `claude agents --json` is unchanged.
type RegistrySignature = Vec<(String, Option<SystemTime>, u64)>;

/// Registry record fields Claude Code rewrites on a status change. A change
/// confined to these is applied to the cached rows; a change to any other
/// field, including ones this detector doesn't know about, may affect the
/// CLI's eligibility rules and needs a fresh `claude agents --json` run.
const STATUS_FIELDS: &[&str] = &[
    "status",
    "statusUpdatedAt",
    "updatedAt",
    "name",
    "nameSource",
    "nameSince",
];

/// Process start time (seconds since the epoch) for each pid, absent for a
/// pid that isn't running.
pub(crate) type StartTimes = HashMap<u32, u64>;

struct AgentsCache {
    signature: RegistrySignature,
    /// Each registry file's record with `STATUS_FIELDS` removed, as read
    /// before the spawn that produced `agents`.
    records: HashMap<String, Value>,
    agents: Vec<CliAgent>,
    /// Start times of `agents`' pids when the CLI last validated them. A
    /// different start time means the pid was reused after a hard kill.
    start_times: StartTimes,
    fetched_at: Instant,
}

pub struct CliSessionSource {
    claude_bin: PathBuf,
    path_cache: HashMap<String, PathBuf>,
    /// When each live SDK agent last missed a full transcript scan. See
    /// `sdk_transcript_exists`.
    sdk_scan_misses: HashMap<String, Instant>,
    agents_cache: Option<AgentsCache>,
    /// Whether the next `agents` call may use the backend probe's output
    /// (`probe_agents_command`) instead of running the command again. Only
    /// the first call of a source may.
    probe_output_unused: bool,
    start_times: Box<dyn Fn(&[u32]) -> StartTimes + Send>,
    is_alive: fn(u32) -> bool,
    /// Home directory holding `.claude/`; `None` reads the real one (and
    /// honours `CLAUDE_CONFIG_DIR` for the registry). Tests point it at a
    /// tempdir.
    home: Option<PathBuf>,
    hidden: HiddenSessionScanner,
    /// Transcript headers read to find teammates' transcripts.
    teammate_headers: teammates::HeaderCache,
}

impl CliSessionSource {
    pub fn new() -> Self {
        // Relies on PATH lookup at spawn time. We don't pull in `which` as a
        // direct dep just for this — the probe already verified `claude` is on PATH.
        Self {
            claude_bin: PathBuf::from("claude"),
            path_cache: HashMap::new(),
            sdk_scan_misses: HashMap::new(),
            agents_cache: None,
            probe_output_unused: true,
            start_times: Box::new(process_start_times),
            is_alive: pid_is_alive,
            home: None,
            hidden: HiddenSessionScanner::new(process_start_times),
            teammate_headers: teammates::HeaderCache::default(),
        }
    }

    fn home(&self) -> Option<PathBuf> {
        self.home.clone().or_else(dirs::home_dir)
    }

    fn project_path_for_session(&mut self, cwd: &Path, session_id: &str) -> PathBuf {
        let home = self.home().unwrap_or_else(|| PathBuf::from("/"));
        lookup_with_cache(&home, &mut self.path_cache, cwd, session_id)
    }

    fn map_agent_to_session(
        &mut self,
        a: CliAgent,
        meta: PidMeta,
        process_start_secs: Option<u64>,
    ) -> DetectedSession {
        let project_path = self.project_path_for_session(&a.cwd, &a.session_id);
        DetectedSession {
            pid: a.pid,
            project_name: a
                .cwd
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
            session_id: Some(a.session_id),
            project_path,
            kind: match a.kind.as_str() {
                "interactive" => SessionKind::Interactive,
                "background" => SessionKind::Background,
                _ => SessionKind::Unknown,
            },
            entrypoint: meta.entrypoint,
            started_at_ms: Some(a.started_at),
            // A derived name says nothing about the work, so the card falls
            // back to the AI title or first prompt instead.
            official_name: a.name.filter(|_| !meta.name_derived),
            cli_activity: cli_activity(a.status.as_deref()),
            cli_reports_prompts: meta.version.is_some_and(reports_prompts_as_waiting),
            cwd: a.cwd,
            provider: super::source::SessionProvider::ClaudeCode,
            surface: super::source::SessionSurface::ClaudeCode,
            agent_kind: super::source::AgentKind::Root,
            parent_thread_id: None,
            root_session_id: None,
            agent_path: None,
            agent_nickname: None,
            agent_role: None,
            internal_kind: None,
            can_open: true,
            can_stop: true,
            can_rename: true,
            codex_summary: None,
            cursor_summary: None,
            pi_summary: None,
            opencode_summary: None,
            payload: None,
            process_start_secs,
            teammate: None,
            transcript_file: None,
        }
    }

    /// Live agent-team teammates whose own transcript is found (see
    /// `session::teammates`). `claude agents --json` lists none of them, so
    /// they come from the processes `hidden.scan` read. A teammate without a
    /// matching transcript is left out, never given another's, and so is a
    /// transcript that more than one process matches. `known` holds the
    /// session IDs already detected.
    fn teammate_sessions(
        &mut self,
        home: &Path,
        known: &std::collections::HashSet<String>,
    ) -> Vec<DetectedSession> {
        struct Claim {
            pid: u32,
            start: u64,
            link: teammates::TeammateLink,
            cwd: PathBuf,
            project_path: PathBuf,
            session_id: String,
            file: teammates::TranscriptFile,
        }
        let projects = home.join(".claude").join("projects");
        let mut seen = std::collections::HashSet::new();
        let mut claims = Vec::new();
        for (pid, start, facts) in self.hidden.teammates(home) {
            let Some(args) = facts.teammate.as_ref() else {
                continue;
            };
            let Some((link, cwds)) = teammates::link_for(home, args, facts.cwd.as_deref()) else {
                continue;
            };
            let headers = &mut self.teammate_headers;
            let hit = cwds.into_iter().find_map(|cwd| {
                let dir = fallback_path_under(home, &cwd);
                let (id, file) =
                    teammates::find_transcript(&dir, &projects, args, start, headers, &mut seen)?;
                Some((cwd, dir, id, file))
            });
            if let Some((cwd, project_path, session_id, file)) = hit {
                claims.push(Claim {
                    pid,
                    start,
                    link,
                    cwd,
                    project_path,
                    session_id,
                    file,
                });
            }
        }
        self.teammate_headers.retain(&seen);
        // Decided over all processes before any dedup: two teammates of the
        // same name that both match one transcript can't tell whose it is.
        let mut owners: HashMap<String, usize> = HashMap::new();
        for c in &claims {
            *owners.entry(c.session_id.clone()).or_default() += 1;
        }
        claims
            .into_iter()
            .filter(|c| owners[&c.session_id] == 1 && !known.contains(&c.session_id))
            .map(|c| DetectedSession {
                project_name: c
                    .cwd
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned(),
                started_at_ms: i64::try_from(c.start).ok().map(|s| s * 1000),
                // The card is named after the teammate.
                agent_nickname: Some(c.link.agent_name.clone()),
                // The lead runs the teammate's pane: c9watch neither opens,
                // stops nor renames it.
                can_open: false,
                can_stop: false,
                can_rename: false,
                process_start_secs: Some(c.start),
                teammate: Some(c.link),
                transcript_file: Some(c.file),
                ..DetectedSession::with_legacy_defaults(
                    c.pid,
                    c.cwd,
                    c.project_path,
                    Some(c.session_id),
                    String::new(),
                )
            })
            .collect()
    }

    /// `claude agents --json` rows, reusing the previous result while it is
    /// younger than `AGENTS_CACHE_MAX_AGE`, the session registry changed at
    /// most in `STATUS_FIELDS`, and every cached pid keeps its start time.
    /// Each spawn costs ~0.2s of CPU, so running it on every poll dominated
    /// c9watch's energy use.
    fn agents(&mut self) -> Result<Vec<CliAgent>, SessionDetectorError> {
        let dir = self.registry_dir();
        self.agents_in_registry(dir.as_deref())
    }

    fn registry_dir(&self) -> Option<PathBuf> {
        match &self.home {
            Some(home) => Some(sessions_dir(home)),
            None => registry_dir(
                dirs::home_dir().as_deref(),
                std::env::var_os("CLAUDE_CONFIG_DIR").as_deref(),
            ),
        }
    }

    fn agents_in_registry(
        &mut self,
        dir: Option<&Path>,
    ) -> Result<Vec<CliAgent>, SessionDetectorError> {
        let signature = dir.and_then(registry_signature);
        if let (Some(dir), Some(signature), Some(mut cache)) =
            (dir, &signature, self.agents_cache.take())
        {
            if self.cache_still_valid(dir, signature, &mut cache) {
                let agents = cache.agents.clone();
                self.agents_cache = Some(cache);
                return Ok(agents);
            }
        }
        self.agents_cache = None;
        let first_call = std::mem::replace(&mut self.probe_output_unused, false);
        let probed = (first_call && self.home.is_none() && self.claude_bin == Path::new("claude"))
            .then(|| take_probed_agents(dir, signature.as_ref()))
            .flatten();
        let (records, agents) = match probed {
            Some(probed) => probed,
            None => {
                // Taken before the spawn: a change that lands mid-spawn makes
                // the next poll's signature differ, so it's picked up then.
                let records = dir.map(registry_records).unwrap_or_default();
                (records, self.run_agents_command()?)
            }
        };
        if let Some(signature) = signature {
            let pids: Vec<u32> = agents.iter().map(|a| a.pid).collect();
            self.agents_cache = Some(AgentsCache {
                signature,
                records,
                start_times: (self.start_times)(&pids),
                agents: agents.clone(),
                fetched_at: Instant::now(),
            });
        }
        Ok(agents)
    }

    /// Brings `cache` up to date with `signature` without spawning the CLI,
    /// returning false when that isn't safe.
    fn cache_still_valid(
        &self,
        dir: &Path,
        signature: &RegistrySignature,
        cache: &mut AgentsCache,
    ) -> bool {
        if Instant::now().saturating_duration_since(cache.fetched_at) >= AGENTS_CACHE_MAX_AGE {
            return false;
        }
        if *signature != cache.signature {
            if !refresh_changed_rows(dir, cache, signature) {
                return false;
            }
            cache.signature = signature.clone();
        }
        if cache.agents.is_empty() {
            return true;
        }
        let pids: Vec<u32> = cache.agents.iter().map(|a| a.pid).collect();
        (self.start_times)(&pids) == cache.start_times
    }

    fn run_agents_command(&self) -> Result<Vec<CliAgent>, SessionDetectorError> {
        parse_cli_agents(&agents_command_output(
            &self.claude_bin,
            Duration::from_secs(2),
        )?)
    }
}

/// Runs `<claude_bin> agents --json` and returns what it printed.
fn agents_command_output(
    claude_bin: &Path,
    timeout: Duration,
) -> Result<Vec<u8>, SessionDetectorError> {
    let mut child = Command::new(claude_bin)
        .args(["agents", "--json"])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| SessionDetectorError::CliFailed(format!("spawn: {e}")))?;

    // Drain stdout on a background thread to avoid pipe-buffer deadlock
    // when the child writes more than the OS pipe buffer (typically 64KB).
    // The reader exits naturally when the child closes stdout (on exit or kill).
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| SessionDetectorError::CliFailed("stdout pipe missing".to_string()))?;
    let reader = std::thread::spawn(move || {
        let mut stdout = stdout;
        let mut buf = Vec::new();
        let _ = stdout.read_to_end(&mut buf);
        buf
    });

    let status = match child
        .wait_timeout(timeout)
        .map_err(|e| SessionDetectorError::CliFailed(format!("wait: {e}")))?
    {
        Some(s) => s,
        None => {
            let _ = child.kill();
            // Reap to avoid leaving a zombie on Unix; then join the reader
            // (kill closes the pipe so the reader exits naturally).
            let _ = child.wait();
            let _ = reader.join();
            return Err(SessionDetectorError::Timeout(timeout.as_millis()));
        }
    };

    let buf = reader
        .join()
        .map_err(|_| SessionDetectorError::CliFailed("stdout reader panicked".to_string()))?;

    if !status.success() {
        return Err(SessionDetectorError::CliFailed(format!(
            "exit code {status:?}"
        )));
    }
    Ok(buf)
}

/// How long the backend probe's `claude agents --json` output may stand in
/// for the first run of a new source.
const PROBE_REUSE: Duration = Duration::from_secs(5);

/// What the backend probe's `claude agents --json` printed, with the
/// registry as it was read before that run.
struct ProbedAgents {
    dir: Option<PathBuf>,
    signature: Option<RegistrySignature>,
    records: HashMap<String, Value>,
    stdout: Vec<u8>,
    ran_at: Instant,
}

static PROBED_AGENTS: std::sync::Mutex<Option<ProbedAgents>> = std::sync::Mutex::new(None);

/// Whether `claude agents --json` runs and prints a JSON array: the backend
/// probe. Its output is kept for [`PROBE_REUSE`], so the source the probe
/// selects does not run the same command again for its first detection.
pub(crate) fn probe_agents_command() -> bool {
    let dir = registry_dir(
        dirs::home_dir().as_deref(),
        std::env::var_os("CLAUDE_CONFIG_DIR").as_deref(),
    );
    let signature = dir.as_deref().and_then(registry_signature);
    let records = dir.as_deref().map(registry_records).unwrap_or_default();
    let ran_at = Instant::now();
    let Ok(stdout) = agents_command_output(Path::new("claude"), Duration::from_secs(3)) else {
        return false;
    };
    if serde_json::from_slice::<Vec<Value>>(&stdout).is_err() {
        return false;
    }
    let probed = ProbedAgents {
        dir,
        signature,
        records,
        stdout,
        ran_at,
    };
    *PROBED_AGENTS.lock().unwrap_or_else(|e| e.into_inner()) = Some(probed);
    true
}

/// The probe's rows and registry records, when the probe ran within
/// [`PROBE_REUSE`] on the same registry and the registry has not changed
/// since before it ran. The output is given out once.
fn take_probed_agents(
    dir: Option<&Path>,
    signature: Option<&RegistrySignature>,
) -> Option<(HashMap<String, Value>, Vec<CliAgent>)> {
    let probed = PROBED_AGENTS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .take()?;
    probed_agents_for(probed, dir, signature, Instant::now())
}

fn probed_agents_for(
    probed: ProbedAgents,
    dir: Option<&Path>,
    signature: Option<&RegistrySignature>,
    now: Instant,
) -> Option<(HashMap<String, Value>, Vec<CliAgent>)> {
    if now.saturating_duration_since(probed.ran_at) >= PROBE_REUSE
        || probed.dir.as_deref() != dir
        || probed.signature.as_ref() != signature
    {
        return None;
    }
    let agents = parse_cli_agents(&probed.stdout).ok()?;
    Some((probed.records, agents))
}

impl SessionSource for CliSessionSource {
    fn detect(
        &mut self,
    ) -> Result<(Vec<DetectedSession>, DetectionDiagnostics), SessionDetectorError> {
        let agents = self.agents()?;

        // `claude agents --json` is a registry Claude Code writes and prunes itself;
        // pruning runs in the agent's own exit path, so a hard kill (an external
        // SIGKILL, or a process wedged in an uninterruptible syscall no signal can
        // interrupt) can leave a stale entry pointing at a pid that no longer exists,
        // reported as busy/idle/waiting like any live agent. Drop those before they
        // ever reach status inference.
        let agents = filter_live_agents(agents, self.is_alive);
        let home = self.home();
        let pids: Vec<u32> = agents.iter().map(|a| a.pid).collect();
        let start_times = if pids.is_empty() {
            StartTimes::new()
        } else {
            (self.start_times)(&pids)
        };

        // Filter out SDK-driven agents that keep no transcript (e.g. sdk-ts from
        // Zed/IDE integrations). `claude agents --json` lists every live agent,
        // including programs built on the Agent SDK; those that do write a
        // project JSONL (the SDK's default) are monitored like any CLI session.
        // The per-pid metadata at ~/.claude/sessions/<pid>.json carries `entrypoint`.
        // If the file is missing or unreadable, keep the agent (older CC versions).
        // Read once per agent and reuse for both the filter decision and the
        // DetectedSession field, instead of reading the file twice.
        let now = Instant::now();
        self.sdk_scan_misses
            .retain(|id, _| agents.iter().any(|a| &a.session_id == id));
        let mut sessions: Vec<DetectedSession> = Vec::with_capacity(agents.len());
        for a in agents {
            let meta = home
                .as_deref()
                .map(|home| pid_meta_under(home, a.pid))
                .unwrap_or_default();
            // A live pid can still be a different process: after a hard
            // kill the OS may hand the pid to a newer one.
            let recorded = RecordedStart {
                started_at_ms: meta.start.started_at_ms.or(Some(a.started_at)),
                ..meta.start
            };
            let process_start = start_times.get(&a.pid).copied();
            if pid_was_reused(&recorded, process_start) {
                continue;
            }
            let (path_cache, misses) = (&mut self.path_cache, &mut self.sdk_scan_misses);
            let has_transcript = || {
                home.as_deref().is_some_and(|home| {
                    sdk_transcript_exists(home, path_cache, misses, &a.cwd, &a.session_id, now)
                })
            };
            if is_monitored_entrypoint(meta.entrypoint.as_deref(), has_transcript) {
                sessions.push(self.map_agent_to_session(a, meta, process_start));
            }
        }

        let hidden_claude_sessions = match (self.registry_dir(), home.as_deref()) {
            (Some(dir), Some(home)) => {
                let hidden = self.hidden.scan(&dir, home);
                let known = sessions
                    .iter()
                    .filter_map(|s| s.session_id.clone())
                    .collect();
                let teammates = self.teammate_sessions(home, &known);
                sessions.extend(teammates);
                hidden
            }
            _ => Vec::new(),
        };
        Ok((
            sessions,
            DetectionDiagnostics {
                hidden_claude_sessions,
                ..DetectionDiagnostics::default()
            },
        ))
    }

    fn backend_name(&self) -> &'static str {
        "cli"
    }
}

/// The session registry the spawned CLI reads: `$CLAUDE_CONFIG_DIR/sessions`
/// when set, `~/.claude/sessions` otherwise.
fn registry_dir(home: Option<&Path>, config_dir: Option<&std::ffi::OsStr>) -> Option<PathBuf> {
    match config_dir {
        Some(config_dir) => Some(Path::new(config_dir).join("sessions")),
        None => home.map(sessions_dir),
    }
}

fn sessions_dir(home: &Path) -> PathBuf {
    home.join(".claude").join("sessions")
}

/// `None` when the directory can't be listed, which disables caching.
fn registry_signature(dir: &Path) -> Option<RegistrySignature> {
    let mut signature: RegistrySignature = std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            if !name.ends_with(".json") {
                return None;
            }
            let meta = entry.metadata().ok()?;
            Some((name, meta.modified().ok(), meta.len()))
        })
        .collect();
    signature.sort();
    Some(signature)
}

/// Each registry file's record with `STATUS_FIELDS` removed. Unreadable or
/// malformed files are left out, so any later change to them needs a spawn.
fn registry_records(dir: &Path) -> HashMap<String, Value> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return HashMap::new();
    };
    entries
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            if !name.ends_with(".json") {
                return None;
            }
            let record = read_record(&entry.path())?;
            Some((name, without_status_fields(record)))
        })
        .collect()
}

fn read_record(path: &Path) -> Option<Value> {
    serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()
}

fn without_status_fields(mut record: Value) -> Value {
    if let Some(object) = record.as_object_mut() {
        for field in STATUS_FIELDS {
            object.remove(*field);
        }
    }
    record
}

/// Applies `status` and `name` from registry files that changed between the
/// cached signature and `new` to the cached rows. Returns false, leaving the
/// cache possibly partially updated, when the change needs a full
/// `claude agents --json` run instead: files were added or removed, a changed
/// file is unreadable, it belongs to no cached row, a field outside
/// `STATUS_FIELDS` differs, or its `status` isn't one the CLI reports
/// verbatim (it maps registry `shell` to `busy`, for example).
fn refresh_changed_rows(dir: &Path, cache: &mut AgentsCache, new: &RegistrySignature) -> bool {
    let old = &cache.signature;
    if old.len() != new.len() || old.iter().zip(new).any(|(a, b)| a.0 != b.0) {
        return false;
    }
    for (_, entry) in old.iter().zip(new).filter(|(a, b)| a != b) {
        let Some(record) = read_record(&dir.join(&entry.0)) else {
            return false;
        };
        let status = match record.get("status").and_then(Value::as_str) {
            Some(status @ ("busy" | "idle")) => status.to_string(),
            _ => return false,
        };
        let name = record
            .get("name")
            .and_then(Value::as_str)
            .map(str::to_string);
        let pid = record.get("pid").and_then(Value::as_u64);
        if cache.records.get(&entry.0) != Some(&without_status_fields(record)) {
            return false;
        }
        let Some(agent) = cache
            .agents
            .iter_mut()
            .find(|a| Some(u64::from(a.pid)) == pid)
        else {
            return false;
        };
        agent.status = Some(status);
        agent.name = name;
    }
    true
}

pub(crate) fn process_start_times(pids: &[u32]) -> StartTimes {
    use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};
    let pids: Vec<Pid> = pids.iter().map(|&pid| Pid::from_u32(pid)).collect();
    let mut system = System::new();
    system.refresh_processes_specifics(
        ProcessesToUpdate::Some(&pids),
        true,
        ProcessRefreshKind::new(),
    );
    pids.iter()
        .filter_map(|&pid| Some((pid.as_u32(), system.process(pid)?.start_time())))
        .collect()
}

/// Drops any agent whose reported pid is no longer an actual running process.
/// Takes the liveness check as a parameter so tests can fake it without
/// spawning/killing real processes.
fn filter_live_agents(agents: Vec<CliAgent>, is_alive: impl Fn(u32) -> bool) -> Vec<CliAgent> {
    agents.into_iter().filter(|a| is_alive(a.pid)).collect()
}

/// Parse the Claude agent registry without allowing one known stopped
/// background entry to discard healthy live rows.
///
/// Claude Code can retain an observed background job row after its process has
/// gone away. The known contract from issue130 is `kind: "background"`,
/// `state: "blocked"`, and no usable `pid`; that row is not a session c9watch
/// can monitor or control, so it is omitted. The predicate is intentionally
/// narrow: other missing/invalid required fields remain parse errors rather
/// than silently accepting an unknown schema change.
fn parse_cli_agents(buf: &[u8]) -> Result<Vec<CliAgent>, SessionDetectorError> {
    let rows: Vec<Value> =
        serde_json::from_slice(buf).map_err(|e| SessionDetectorError::Parse(e.to_string()))?;
    let mut agents = Vec::with_capacity(rows.len());

    for (index, row) in rows.into_iter().enumerate() {
        let Some(object) = row.as_object() else {
            return Err(SessionDetectorError::Parse(format!(
                "agent row {index} is not an object"
            )));
        };

        match object.get("pid") {
            None | Some(Value::Null) if is_known_blocked_background(object) => continue,
            None | Some(Value::Null) => {
                return Err(SessionDetectorError::Parse(format!(
                    "agent row {index} is missing pid"
                )));
            }
            Some(_) => {}
        }

        let agent = serde_json::from_value::<CliAgent>(row)
            .map_err(|error| SessionDetectorError::Parse(format!("agent row {index}: {error}")))?;
        agents.push(agent);
    }

    Ok(agents)
}

fn is_known_blocked_background(object: &Map<String, Value>) -> bool {
    let is_background = object.get("kind").and_then(Value::as_str) == Some("background");
    let state = object.get("state").and_then(Value::as_str);
    is_background && state == Some("blocked")
}

/// `entrypoint` values of Agent SDK programs. Some (Zed/IDE integrations,
/// `persistSession: false`) never write project JSONLs — the thing the
/// entrypoint filter actually needs to exclude — while most SDK programs do,
/// so these are kept whenever their transcript exists. Everything else is
/// kept, including CLI-launched entrypoints we don't recognize yet: CC has already added new ones without
/// notice (e.g. "sdk-cli" for headless `claude -p`, alongside the interactive
/// "cli", as of 2.1.278) and a real CLI process writes a real transcript
/// regardless of which entrypoint label it gets, so failing open here is
/// safer than an allowlist that silently drops CLI runs on every CC bump.
const NON_MONITORED_SDK_ENTRYPOINTS: &[&str] = &["sdk-ts", "sdk-py"];

/// Fields c9watch reads from `~/.claude/sessions/<pid>.json`. Each is `None`
/// on a missing/unreadable/malformed file or missing field (older CC builds
/// didn't write this metadata).
#[derive(Debug, Default, PartialEq)]
struct PidMeta {
    /// Raw `entrypoint` (e.g. "cli", "sdk-cli", "claude-vscode", "mcp",
    /// "remote_desktop"...), for both the non-monitored-SDK filter and
    /// surfacing the raw value to the frontend. `None` is treated as "unknown,
    /// but still a real CLI process" rather than excluded.
    entrypoint: Option<String>,
    /// Claude Code version that wrote the file.
    version: Option<(u32, u32, u32)>,
    /// `procStart` / `startedAt` of the process that wrote the file.
    start: RecordedStart,
    /// `nameSource` is `"derived"`: Claude Code made the session name up
    /// (`<cwd>-<hex>`) rather than the user choosing it.
    name_derived: bool,
}

fn pid_meta_under(home: &Path, pid: u32) -> PidMeta {
    let path = sessions_dir(home).join(format!("{pid}.json"));
    let Some(value) = std::fs::read_to_string(&path)
        .ok()
        .and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
    else {
        return PidMeta::default();
    };
    let field = |name: &str| value.get(name).and_then(Value::as_str);
    PidMeta {
        entrypoint: field("entrypoint").map(str::to_string),
        version: field("version").and_then(super::parse_semver),
        start: RecordedStart::from_record(&value),
        name_derived: field("nameSource") == Some("derived"),
    }
}

fn cli_activity(status: Option<&str>) -> Option<CliActivity> {
    match status {
        Some("busy") => Some(CliActivity::Busy),
        Some("idle") => Some(CliActivity::Idle),
        Some("waiting") => Some(CliActivity::Waiting),
        _ => None,
    }
}

/// Permission prompts already reported `waiting` before 2.1.212, which added
/// the remaining sandbox, MCP-input and managed-settings prompts. From then
/// on, `busy`/`idle` mean nothing is waiting on the user.
fn reports_prompts_as_waiting(version: (u32, u32, u32)) -> bool {
    version >= (2, 1, 212)
}

/// Whether an agent with this resolved `entrypoint` should be monitored (kept
/// in the detected list): anything but `NON_MONITORED_SDK_ENTRYPOINTS`, and
/// those too when they have a transcript to read.
fn is_monitored_entrypoint(
    entrypoint: Option<&str>,
    has_transcript: impl FnOnce() -> bool,
) -> bool {
    match entrypoint {
        Some(ep) if NON_MONITORED_SDK_ENTRYPOINTS.contains(&ep) => has_transcript(),
        _ => true,
    }
}

/// Stateless resolver used by both production code (with real `home_dir()`) and
/// tests (with a tempdir as `home`). Encoded-cwd fast-path then directory scan.
fn resolve_project_path_under(home: &Path, cwd: &Path, session_id: &str) -> Option<PathBuf> {
    let projects_root = home.join(".claude").join("projects");
    let encoded = encode_path_for_matching(&cwd.to_string_lossy());
    let fast = projects_root.join(&encoded);
    if fast.join(format!("{session_id}.jsonl")).is_file() {
        return Some(fast);
    }
    let entries = std::fs::read_dir(&projects_root).ok()?;
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_dir() && p.join(format!("{session_id}.jsonl")).is_file() {
            return Some(p);
        }
    }
    None
}

fn fallback_path_under(home: &Path, cwd: &Path) -> PathBuf {
    let encoded = encode_path_for_matching(&cwd.to_string_lossy());
    home.join(".claude").join("projects").join(encoded)
}

/// How long an SDK agent with no transcript waits before the next full scan
/// of `~/.claude/projects`. The encoded-cwd directory is still checked on
/// every poll, so a transcript in the usual place shows up on the next poll;
/// only one in another project directory can take up to this long.
const SDK_TRANSCRIPT_RESCAN: Duration = Duration::from_secs(30);

/// Whether an SDK agent has a transcript, without scanning every project
/// directory on every poll. Agents that never write one (Zed/IDE
/// integrations, `persistSession: false`) stay live for hours, and a full
/// scan costs one `stat` per project directory. Order: the path cache, then
/// the encoded-cwd directory (one `stat`), then a full scan at most once per
/// `SDK_TRANSCRIPT_RESCAN`. A hit goes into `path_cache`, so mapping the
/// session does not resolve it again.
fn sdk_transcript_exists(
    home: &Path,
    path_cache: &mut HashMap<String, PathBuf>,
    misses: &mut HashMap<String, Instant>,
    cwd: &Path,
    session_id: &str,
    now: Instant,
) -> bool {
    let file = format!("{session_id}.jsonl");
    if let Some(dir) = path_cache.get(session_id) {
        if dir.join(&file).is_file() {
            return true;
        }
        path_cache.remove(session_id);
    }
    let fast = fallback_path_under(home, cwd);
    let found = if fast.join(&file).is_file() {
        Some(fast)
    } else if misses
        .get(session_id)
        .is_some_and(|at| now.saturating_duration_since(*at) < SDK_TRANSCRIPT_RESCAN)
    {
        return false;
    } else {
        resolve_project_path_under(home, cwd, session_id)
    };
    match found {
        Some(dir) => {
            misses.remove(session_id);
            path_cache.insert(session_id.to_string(), dir);
            true
        }
        None => {
            misses.insert(session_id.to_string(), now);
            false
        }
    }
}

/// Cache-aware resolver. Verifies stale cache entries (jsonl gone) and re-resolves.
/// Falls back to `fallback_path_under` when resolution fails so enrichment has SOMETHING
/// to try (and skip cleanly when JSONL never appears).
fn lookup_with_cache(
    home: &Path,
    cache: &mut HashMap<String, PathBuf>,
    cwd: &Path,
    session_id: &str,
) -> PathBuf {
    if let Some(cached) = cache.get(session_id).cloned() {
        if cached.join(format!("{session_id}.jsonl")).is_file() {
            return cached;
        }
        cache.remove(session_id);
    }
    if let Some(resolved) = resolve_project_path_under(home, cwd, session_id) {
        cache.insert(session_id.to_string(), resolved.clone());
        return resolved;
    }
    fallback_path_under(home, cwd)
}

/// Test doubles shared with `accuracy_matrix`.
#[cfg(test)]
pub(crate) mod test_support {
    use super::*;

    /// A fake `claude` that prints the first line of `cli-output.json` from
    /// its invocation path's directory. Each test gets a symlink to one shared
    /// script: macOS scans every newly written executable on first exec, one
    /// at a time system-wide, so a fresh script per test slows every other
    /// test that execs a fresh file.
    #[cfg(unix)]
    pub(crate) fn fixture_cli(dir: &Path) -> CliSessionSource {
        use std::os::unix::fs::PermissionsExt;
        static SCRIPT: std::sync::OnceLock<tempfile::TempDir> = std::sync::OnceLock::new();
        let shared = SCRIPT.get_or_init(|| {
            let dir = tempfile::tempdir().unwrap();
            let script = dir.path().join("claude-fixture");
            // Only shell builtins; no installed CLI, PATH lookup, home
            // directory, or global environment mutation.
            std::fs::write(
                &script,
                "#!/bin/sh\nIFS= read -r row < \"${0%/*}/cli-output.json\"\nprintf '%s\\n' \"$row\"\n",
            )
            .unwrap();
            std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o700)).unwrap();
            dir
        });
        let link = dir.join("claude-fixture");
        std::os::unix::fs::symlink(shared.path().join("claude-fixture"), &link).unwrap();
        let mut source = CliSessionSource::new();
        source.claude_bin = link;
        source.start_times = Box::new(|pids| pids.iter().map(|&pid| (pid, 1)).collect());
        // Never read the real process table from a test.
        source.hidden =
            HiddenSessionScanner::with_reader(|_| StartTimes::new(), |_| HashMap::new());
        source
    }

    /// Points `source` at a fake home and fakes the process table: `alive`
    /// decides liveness, `start_times` reports each pid's start time.
    pub(crate) fn with_process_table(
        mut source: CliSessionSource,
        home: PathBuf,
        alive: fn(u32) -> bool,
        start_times: impl Fn(&[u32]) -> StartTimes + Send + 'static,
    ) -> CliSessionSource {
        source.home = Some(home);
        source.is_alive = alive;
        source.start_times = Box::new(start_times);
        source
    }
}

#[cfg(test)]
mod tests {
    use super::test_support::*;
    use super::*;

    #[test]
    fn process_start_times_reports_running_pids_only() {
        let me = std::process::id();
        let times = process_start_times(&[me, u32::MAX - 1]);
        assert!(times.contains_key(&me));
        assert!(!times.contains_key(&(u32::MAX - 1)));
    }

    #[test]
    fn registry_dir_follows_claude_config_dir() {
        let home = Path::new("/home/u");
        assert_eq!(
            registry_dir(Some(home), None),
            Some(PathBuf::from("/home/u/.claude/sessions"))
        );
        assert_eq!(
            registry_dir(Some(home), Some(std::ffi::OsStr::new("/cfg"))),
            Some(PathBuf::from("/cfg/sessions"))
        );
    }

    #[cfg(unix)]
    #[test]
    fn configured_registry_does_not_reuse_empty_default_registry_cache() {
        let tmp = tempfile::tempdir().unwrap();
        let default_dir = sessions_dir(tmp.path());
        std::fs::create_dir_all(&default_dir).unwrap();
        let configured = tmp.path().join("configured");
        std::fs::create_dir_all(configured.join("sessions")).unwrap();
        let dir = registry_dir(Some(tmp.path()), Some(configured.as_os_str()));
        let mut source = fixture_cli(tmp.path());
        let output = tmp.path().join("cli-output.json");
        std::fs::write(&output, "[]\n").unwrap();
        assert!(source
            .agents_in_registry(dir.as_deref())
            .unwrap()
            .is_empty());
        // CLI discovers a session in its configured registry; the default
        // registry remains present and unchanged.
        write_registry_row(&configured.join("sessions"), 1, ROW_A_IDLE, 0);
        std::fs::write(&output, full_schema_json().replace('\n', "") + "\n").unwrap();
        assert_eq!(source.agents_in_registry(dir.as_deref()).unwrap().len(), 2);
    }

    fn probed(signature: Option<RegistrySignature>, stdout: &str, ran_at: Instant) -> ProbedAgents {
        ProbedAgents {
            dir: Some(PathBuf::from("/registry")),
            signature,
            records: HashMap::from([("1.json".to_string(), serde_json::json!({"pid": 1}))]),
            stdout: stdout.as_bytes().to_vec(),
            ran_at,
        }
    }

    #[test]
    fn probe_output_stands_in_only_for_an_unchanged_registry_and_a_recent_run() {
        let dir = Path::new("/registry");
        let signature: RegistrySignature = vec![("1.json".to_string(), None, 10)];
        let now = Instant::now();

        let (records, agents) = probed_agents_for(
            probed(Some(signature.clone()), full_schema_json(), now),
            Some(dir),
            Some(&signature),
            now,
        )
        .expect("same registry, just run");
        assert_eq!(agents.len(), 2);
        assert!(records.contains_key("1.json"));

        // The registry changed since before the probe ran.
        let changed: RegistrySignature = vec![("1.json".to_string(), None, 11)];
        assert!(probed_agents_for(
            probed(Some(signature.clone()), full_schema_json(), now),
            Some(dir),
            Some(&changed),
            now,
        )
        .is_none());
        // Another registry folder.
        assert!(probed_agents_for(
            probed(Some(signature.clone()), full_schema_json(), now),
            Some(Path::new("/other")),
            Some(&signature),
            now,
        )
        .is_none());
        // Too long ago.
        assert!(probed_agents_for(
            probed(Some(signature.clone()), full_schema_json(), now),
            Some(dir),
            Some(&signature),
            now + PROBE_REUSE,
        )
        .is_none());
        // Rows the detector cannot read: the command runs again and reports it.
        assert!(probed_agents_for(
            probed(Some(signature.clone()), r#"[{"cwd":"/tmp/a"}]"#, now),
            Some(dir),
            Some(&signature),
            now,
        )
        .is_none());
    }

    #[test]
    fn a_source_with_its_own_claude_or_home_never_takes_the_probe_output() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(tmp.path().join("cli-output.json"), "[]\n").unwrap();
        let mut source = fixture_cli(tmp.path());
        assert!(source.probe_output_unused);
        assert!(source.agents_in_registry(None).unwrap().is_empty());
        assert!(!source.probe_output_unused, "only the first call may");
    }

    fn full_schema_json() -> &'static str {
        r#"[
          {"pid":1,"cwd":"/tmp/a","kind":"interactive","startedAt":100,"sessionId":"sid-a","status":"busy"},
          {"pid":2,"cwd":"/tmp/b","kind":"background","startedAt":200,"sessionId":"sid-b","name":"my-bg","status":"idle"}
        ]"#
    }

    #[test]
    fn parse_cli_output_full_schema() {
        let agents = parse_cli_agents(full_schema_json().as_bytes()).unwrap();
        assert_eq!(agents.len(), 2);
        assert_eq!(agents[0].pid, 1);
        assert_eq!(agents[0].session_id, "sid-a");
        assert_eq!(agents[1].name.as_deref(), Some("my-bg"));
    }

    #[test]
    fn map_agent_to_session_preserves_entrypoint() {
        let mut source = CliSessionSource::new();
        let session = source.map_agent_to_session(
            CliAgent {
                pid: std::process::id(),
                cwd: PathBuf::from("/tmp/entrypoint-fixture"),
                kind: "interactive".to_string(),
                started_at: 1,
                session_id: "entrypoint-session".to_string(),
                name: None,
                status: None,
            },
            PidMeta {
                entrypoint: Some("sdk-cli".to_string()),
                version: Some((2, 1, 280)),
                start: RecordedStart::default(),
                name_derived: false,
            },
            Some(7),
        );

        assert_eq!(session.entrypoint.as_deref(), Some("sdk-cli"));
        assert!(session.cli_reports_prompts);
        assert_eq!(session.process_start_secs, Some(7));
    }

    #[test]
    fn cli_activity_maps_waiting() {
        assert_eq!(cli_activity(Some("waiting")), Some(CliActivity::Waiting));
        assert_eq!(cli_activity(Some("busy")), Some(CliActivity::Busy));
        assert_eq!(cli_activity(Some("idle")), Some(CliActivity::Idle));
        assert_eq!(cli_activity(Some("on_fire")), None);
    }

    #[test]
    fn prompts_reported_as_waiting_from_2_1_212() {
        assert!(!reports_prompts_as_waiting((2, 1, 211)));
        assert!(reports_prompts_as_waiting((2, 1, 212)));
        assert!(reports_prompts_as_waiting((2, 2, 0)));
    }

    #[test]
    fn pid_meta_reads_version() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join(".claude").join("sessions");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("9.json"),
            r#"{"pid":9,"entrypoint":"cli","version":"2.1.280","status":"waiting","waitingFor":"permission prompt"}"#,
        )
        .unwrap();
        assert_eq!(
            pid_meta_under(tmp.path(), 9),
            PidMeta {
                entrypoint: Some("cli".to_string()),
                version: Some((2, 1, 280)),
                start: RecordedStart::default(),
                name_derived: false,
            }
        );
    }

    #[test]
    fn map_agent_to_session_drops_derived_name_and_keeps_user_name() {
        let mut source = CliSessionSource::new();
        let mut map = |name_derived| {
            source
                .map_agent_to_session(
                    CliAgent {
                        pid: std::process::id(),
                        cwd: PathBuf::from("/tmp/name-fixture"),
                        kind: "interactive".to_string(),
                        started_at: 1,
                        session_id: "name-session".to_string(),
                        name: Some("name-fixture-b5".to_string()),
                        status: None,
                    },
                    PidMeta {
                        name_derived,
                        ..PidMeta::default()
                    },
                    None,
                )
                .official_name
        };
        assert_eq!(map(true), None);
        assert_eq!(map(false).as_deref(), Some("name-fixture-b5"));
    }

    #[test]
    fn pid_meta_reads_derived_name_source() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join(".claude").join("sessions");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("7.json"),
            r#"{"pid":7,"name":"proj-b5","nameSource":"derived"}"#,
        )
        .unwrap();
        std::fs::write(
            dir.join("8.json"),
            r#"{"pid":8,"name":"Chosen","nameSource":"user"}"#,
        )
        .unwrap();
        assert!(pid_meta_under(tmp.path(), 7).name_derived);
        assert!(!pid_meta_under(tmp.path(), 8).name_derived);
    }

    #[test]
    fn parse_cli_output_missing_status_yields_none_in_mapping() {
        let json = r#"[{"pid":1,"cwd":"/tmp","kind":"interactive","startedAt":1,"sessionId":"x"}]"#;
        let agents = parse_cli_agents(json.as_bytes()).unwrap();
        assert!(agents[0].status.is_none());
        let mapped_activity = match agents[0].status.as_deref() {
            Some("busy") => Some(CliActivity::Busy),
            Some("idle") => Some(CliActivity::Idle),
            _ => None,
        };
        assert!(mapped_activity.is_none());
    }

    #[test]
    fn parse_cli_output_busy_yields_some_busy() {
        let json = r#"[{"pid":1,"cwd":"/tmp","kind":"interactive","startedAt":1,"sessionId":"x","status":"busy"}]"#;
        let agents = parse_cli_agents(json.as_bytes()).unwrap();
        let mapped = match agents[0].status.as_deref() {
            Some("busy") => Some(CliActivity::Busy),
            Some("idle") => Some(CliActivity::Idle),
            _ => None,
        };
        assert_eq!(mapped, Some(CliActivity::Busy));
    }

    #[test]
    fn parse_cli_output_unknown_status_yields_none() {
        let json = r#"[{"pid":1,"cwd":"/tmp","kind":"interactive","startedAt":1,"sessionId":"x","status":"on_fire"}]"#;
        let agents = parse_cli_agents(json.as_bytes()).unwrap();
        let mapped = match agents[0].status.as_deref() {
            Some("busy") => Some(CliActivity::Busy),
            Some("idle") => Some(CliActivity::Idle),
            _ => None,
        };
        assert!(mapped.is_none());
    }

    #[test]
    fn parse_cli_output_unknown_kind_yields_unknown() {
        let json = r#"[{"pid":1,"cwd":"/tmp","kind":"chimera","startedAt":1,"sessionId":"x"}]"#;
        let agents = parse_cli_agents(json.as_bytes()).unwrap();
        let mapped_kind = match agents[0].kind.as_str() {
            "interactive" => SessionKind::Interactive,
            "background" => SessionKind::Background,
            _ => SessionKind::Unknown,
        };
        assert_eq!(mapped_kind, SessionKind::Unknown);
    }

    #[test]
    fn parse_cli_output_missing_kind_defaults_to_interactive() {
        // CC 2.1.145–146 emit `claude agents --json` without the `kind` field.
        let json = r#"[{"pid":1,"cwd":"/tmp","startedAt":1,"sessionId":"x"}]"#;
        let agents = parse_cli_agents(json.as_bytes()).unwrap();
        assert_eq!(agents[0].kind, "interactive");
    }

    fn cache_with(signature: RegistrySignature, fetched_at: Instant) -> AgentsCache {
        AgentsCache {
            signature,
            records: HashMap::new(),
            agents: parse_cli_agents(full_schema_json().as_bytes()).unwrap(),
            start_times: HashMap::new(),
            fetched_at,
        }
    }

    #[test]
    fn registry_signature_lists_only_json_files_sorted() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(tmp.path().join("20.json"), "{}").unwrap();
        std::fs::write(tmp.path().join("10.json"), "{\"a\":1}").unwrap();
        std::fs::write(tmp.path().join("10.abc.key"), "secret").unwrap();
        let names: Vec<String> = registry_signature(tmp.path())
            .unwrap()
            .into_iter()
            .map(|(name, _, len)| format!("{name}:{len}"))
            .collect();
        assert_eq!(names, ["10.json:7", "20.json:2"]);
    }

    #[test]
    fn registry_signature_is_none_for_missing_dir() {
        let tmp = tempfile::tempdir().unwrap();
        assert!(registry_signature(&tmp.path().join("absent")).is_none());
    }

    #[test]
    fn registry_signature_changes_on_rewrite_add_and_remove() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("10.json");
        std::fs::write(&file, r#"{"status":"idle"}"#).unwrap();
        let initial = registry_signature(tmp.path()).unwrap();
        assert_eq!(registry_signature(tmp.path()).unwrap(), initial);

        std::fs::write(&file, r#"{"status":"busy"}"#).unwrap();
        let t = SystemTime::now() + Duration::from_secs(5);
        std::fs::File::options()
            .write(true)
            .open(&file)
            .unwrap()
            .set_modified(t)
            .unwrap();
        let rewritten = registry_signature(tmp.path()).unwrap();
        assert_ne!(rewritten, initial);

        std::fs::write(tmp.path().join("20.json"), "{}").unwrap();
        let added = registry_signature(tmp.path()).unwrap();
        assert_ne!(added, rewritten);

        std::fs::remove_file(tmp.path().join("20.json")).unwrap();
        assert_eq!(registry_signature(tmp.path()).unwrap(), rewritten);
    }

    #[test]
    fn cache_expires_after_max_age() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(tmp.path().join("10.json"), "{}").unwrap();
        let signature = registry_signature(tmp.path()).unwrap();
        let source = CliSessionSource::new();

        let mut fresh = cache_with(signature.clone(), Instant::now());
        fresh.agents.clear();
        assert!(source.cache_still_valid(tmp.path(), &signature, &mut fresh));

        let Some(expired_at) = Instant::now().checked_sub(AGENTS_CACHE_MAX_AGE) else {
            return;
        };
        let mut expired = cache_with(signature.clone(), expired_at);
        expired.agents.clear();
        assert!(!source.cache_still_valid(tmp.path(), &signature, &mut expired));
    }

    /// Writes a registry file for one of `full_schema_json`'s rows and bumps its
    /// mtime so the signature changes even within one timestamp tick.
    fn write_registry_row(dir: &Path, pid: u32, body: &str, bump_secs: u64) {
        let file = dir.join(format!("{pid}.json"));
        std::fs::write(&file, body).unwrap();
        std::fs::File::options()
            .write(true)
            .open(&file)
            .unwrap()
            .set_modified(SystemTime::now() + Duration::from_secs(bump_secs))
            .unwrap();
    }

    const ROW_A_IDLE: &str = r#"{"pid":1,"cwd":"/tmp/a","kind":"interactive","startedAt":100,"sessionId":"sid-a","status":"idle","entrypoint":"cli"}"#;

    /// A registry with one live row whose CLI fixture output can then be
    /// changed to tell whether the next lookup spawned the CLI.
    #[cfg(unix)]
    fn cached_row_a(tmp: &Path) -> (CliSessionSource, PathBuf, PathBuf) {
        let registry = tmp.join("sessions");
        std::fs::create_dir(&registry).unwrap();
        write_registry_row(&registry, 1, ROW_A_IDLE, 0);
        let output = tmp.join("cli-output.json");
        std::fs::write(&output, format!("[{ROW_A_IDLE}]\n")).unwrap();
        let mut source = fixture_cli(tmp);
        assert_eq!(source.agents_in_registry(Some(&registry)).unwrap().len(), 1);
        std::fs::write(&output, "[]\n").unwrap();
        (source, registry, output)
    }

    #[cfg(unix)]
    #[test]
    fn unchanged_registry_and_start_times_reuse_cached_rows() {
        let tmp = tempfile::tempdir().unwrap();
        let (mut source, registry, _) = cached_row_a(tmp.path());
        assert_eq!(source.agents_in_registry(Some(&registry)).unwrap().len(), 1);
    }

    #[cfg(unix)]
    #[test]
    fn reused_pid_requeries_cli_even_with_unchanged_registry() {
        let tmp = tempfile::tempdir().unwrap();
        let (mut source, registry, _) = cached_row_a(tmp.path());
        let signature = registry_signature(&registry).unwrap();

        // Same pid, different process: the CLI rejects the stale record.
        source.start_times = Box::new(|pids| pids.iter().map(|&pid| (pid, 2)).collect());
        assert_eq!(registry_signature(&registry).unwrap(), signature);
        assert!(source
            .agents_in_registry(Some(&registry))
            .unwrap()
            .is_empty());
        // The rejected row must not resurrect on another unchanged poll.
        assert!(source
            .agents_in_registry(Some(&registry))
            .unwrap()
            .is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn dead_pid_requeries_cli() {
        let tmp = tempfile::tempdir().unwrap();
        let (mut source, registry, _) = cached_row_a(tmp.path());
        source.start_times = Box::new(|_| HashMap::new());
        assert!(source
            .agents_in_registry(Some(&registry))
            .unwrap()
            .is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn status_only_registry_change_applies_in_place() {
        let tmp = tempfile::tempdir().unwrap();
        let (mut source, registry, _) = cached_row_a(tmp.path());
        write_registry_row(
            &registry,
            1,
            &ROW_A_IDLE.replace(
                r#""status":"idle""#,
                r#""status":"busy","name":"renamed","updatedAt":5,"statusUpdatedAt":5"#,
            ),
            5,
        );
        let agents = source.agents_in_registry(Some(&registry)).unwrap();
        assert_eq!(agents.len(), 1);
        assert_eq!(agents[0].status.as_deref(), Some("busy"));
        assert_eq!(agents[0].name.as_deref(), Some("renamed"));
    }

    #[cfg(unix)]
    #[test]
    fn shell_status_change_requeries_cli() {
        let tmp = tempfile::tempdir().unwrap();
        let (mut source, registry, output) = cached_row_a(tmp.path());
        write_registry_row(
            &registry,
            1,
            &ROW_A_IDLE.replace(r#""status":"idle""#, r#""status":"shell""#),
            5,
        );
        // The CLI reports a registry `shell` status as `busy`.
        std::fs::write(
            &output,
            format!(
                "[{}]\n",
                ROW_A_IDLE.replace(r#""status":"idle""#, r#""status":"busy""#)
            ),
        )
        .unwrap();
        let agents = source.agents_in_registry(Some(&registry)).unwrap();
        assert_eq!(agents.len(), 1);
        assert_eq!(agents[0].status.as_deref(), Some("busy"));
    }

    #[cfg(unix)]
    #[test]
    fn added_registry_file_requeries_cli() {
        let tmp = tempfile::tempdir().unwrap();
        let (mut source, registry, _) = cached_row_a(tmp.path());
        write_registry_row(&registry, 2, ROW_A_IDLE, 5);
        assert!(source
            .agents_in_registry(Some(&registry))
            .unwrap()
            .is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn changed_registry_requeries_cli_when_record_is_parked() {
        let tmp = tempfile::tempdir().unwrap();
        let registry = tmp.path().join("sessions");
        std::fs::create_dir(&registry).unwrap();
        write_registry_row(&registry, 1, ROW_A_IDLE, 0);
        let output = tmp.path().join("cli-output.json");
        std::fs::write(&output, format!("[{ROW_A_IDLE}]\n")).unwrap();
        let mut source = fixture_cli(tmp.path());
        assert_eq!(source.agents_in_registry(Some(&registry)).unwrap().len(), 1);

        write_registry_row(
            &registry,
            1,
            &ROW_A_IDLE.replace(
                r#""status":"idle""#,
                r#""status":"idle","parkedJobId":"job""#,
            ),
            5,
        );
        // Claude excludes parked interactive records even while their pid,
        // session id, cwd, kind and start time remain unchanged.
        std::fs::write(&output, "[]\n").unwrap();
        assert!(source
            .agents_in_registry(Some(&registry))
            .unwrap()
            .is_empty());
    }

    /// 2026-10-14T13:35:57Z.
    const PROC_START: u64 = 1_791_984_957;
    const LIVE_ROW: &str = r#"{"pid":41,"cwd":"/tmp/reuse","kind":"interactive","startedAt":1791984959765,"sessionId":"sid-reuse","status":"idle"}"#;

    /// A CLI source whose fake `claude agents --json` lists `LIVE_ROW`, with
    /// `registry` as pid 41's `~/.claude/sessions/41.json`, pid 41 alive and
    /// started at `actual_start`.
    #[cfg(unix)]
    fn reuse_fixture(tmp: &Path, registry: &str, actual_start: u64) -> CliSessionSource {
        let sessions = sessions_dir(tmp);
        std::fs::create_dir_all(&sessions).unwrap();
        std::fs::write(sessions.join("41.json"), registry).unwrap();
        std::fs::write(tmp.join("cli-output.json"), format!("[{LIVE_ROW}]\n")).unwrap();
        with_process_table(
            fixture_cli(tmp),
            tmp.to_path_buf(),
            |_| true,
            move |pids| pids.iter().map(|&pid| (pid, actual_start)).collect(),
        )
    }

    #[cfg(unix)]
    fn detected_ids(source: &mut CliSessionSource) -> Vec<String> {
        let (sessions, _) = source.detect().unwrap();
        sessions.into_iter().filter_map(|s| s.session_id).collect()
    }

    /// A live Claude Code process with only a `.key` file and the inherited
    /// child-session marker is listed in the diagnostics, not as a session.
    #[cfg(unix)]
    #[test]
    fn detect_reports_child_marker_sessions_in_diagnostics() {
        use crate::session::hidden_sessions::{HiddenReason, ProcessFacts};
        let tmp = tempfile::tempdir().unwrap();
        let mut source = reuse_fixture(tmp.path(), REGISTRY_WITH_PROC_START, PROC_START);
        std::fs::write(sessions_dir(tmp.path()).join("77.abc.key"), "").unwrap();
        source.hidden = HiddenSessionScanner::with_reader(
            |pids| pids.iter().map(|&pid| (pid, 1)).collect(),
            |pids| {
                pids.iter()
                    .map(|&pid| {
                        let facts = ProcessFacts {
                            argv0: Some("claude".into()),
                            cwd: Some(PathBuf::from("/tmp/hidden")),
                            same_user: true,
                            child_marker: true,
                            ..ProcessFacts::default()
                        };
                        (pid, facts)
                    })
                    .collect()
            },
        );
        let (sessions, diagnostics) = source.detect().unwrap();
        assert_eq!(sessions.len(), 1);
        let hidden = &diagnostics.hidden_claude_sessions;
        assert_eq!(hidden.len(), 1);
        assert_eq!(hidden[0].pid, 77);
        assert_eq!(hidden[0].cwd.as_deref(), Some("/tmp/hidden"));
        assert_eq!(hidden[0].reason, HiddenReason::ChildSessionMarker);
    }

    thread_local! {
        /// The home `teammate_facts` puts the Claude Code executable under,
        /// or `None` for a process that only claims to be Claude Code.
        static TEAMMATE_HOME: std::cell::RefCell<Option<PathBuf>> =
            const { std::cell::RefCell::new(None) };
    }

    /// A teammate process of an agent team: argv from a real teammate, a
    /// `.key` file and no `.json`.
    #[cfg(unix)]
    fn teammate_facts(pids: &[u32]) -> HashMap<u32, crate::session::hidden_sessions::ProcessFacts> {
        let exe = TEAMMATE_HOME.with(|h| h.borrow().clone()).map_or_else(
            || PathBuf::from("/opt/homebrew/bin/node"),
            |home| home.join(".local/share/claude/versions/2.1.314"),
        );
        let argv: Vec<std::ffi::OsString> = [
            "/Users/me/.local/share/claude/versions/2.1.314",
            "--agent-id",
            "p10-multi-cwd@session-52d94f40",
            "--agent-name",
            "p10-multi-cwd",
            "--team-name",
            "session-52d94f40",
            "--agent-color",
            "orange",
            "--parent-session-id",
            "52d94f40-632b-43c7-a783-f31783dfe57f",
            "--permission-mode",
            "auto",
        ]
        .into_iter()
        .map(Into::into)
        .collect();
        pids.iter()
            .map(|&pid| {
                let facts = crate::session::hidden_sessions::ProcessFacts {
                    exe: Some(exe.clone()),
                    argv0: Some("claude".into()),
                    cwd: Some(PathBuf::from("/Users/me/repo")),
                    same_user: true,
                    teammate: teammates::parse_argv(&argv),
                    ..Default::default()
                };
                (pid, facts)
            })
            .collect()
    }

    const TEAMMATE_START: u64 = 1_700_000_000;
    const TEAMMATE_SID: &str = "497be973-fd8e-44d8-a7f4-ac9333b204ea";

    #[cfg(unix)]
    fn teammate_fixture(tmp: &Path, with_transcript: bool) -> CliSessionSource {
        TEAMMATE_HOME.with(|h| *h.borrow_mut() = Some(tmp.to_path_buf()));
        let mut source = reuse_fixture(tmp, REGISTRY_WITH_PROC_START, PROC_START);
        std::fs::write(sessions_dir(tmp).join("72402.07c53a83.key"), "").unwrap();
        let team = tmp.join(".claude/teams/session-52d94f40");
        std::fs::create_dir_all(&team).unwrap();
        std::fs::write(
            team.join("config.json"),
            r#"{"name":"session-52d94f40","leadSessionId":"52d94f40-632b-43c7-a783-f31783dfe57f","leadProcess":{"pid":16405},"members":[{"agentId":"team-lead@session-52d94f40","name":"team-lead","agentType":"team-lead","cwd":"/Users/me/repo","backendType":"in-process"},{"agentId":"p10-multi-cwd@session-52d94f40","name":"p10-multi-cwd","agentType":"general-purpose","tmuxPaneId":"%12","cwd":"/Users/me/repo","backendType":"tmux","isActive":true}]}"#,
        )
        .unwrap();
        let project = tmp.join(".claude/projects/-Users-me-repo");
        std::fs::create_dir_all(&project).unwrap();
        if with_transcript {
            let ts = chrono::DateTime::from_timestamp(TEAMMATE_START as i64 + 5, 0)
                .unwrap()
                .to_rfc3339();
            std::fs::write(
                project.join(format!("{TEAMMATE_SID}.jsonl")),
                format!(
                    "{{\"type\":\"mode\",\"mode\":\"normal\",\"sessionId\":\"{TEAMMATE_SID}\"}}\n\
                     {{\"type\":\"user\",\"sessionId\":\"{TEAMMATE_SID}\",\"timestamp\":\"{ts}\",\"agentName\":\"p10-multi-cwd\",\"teamName\":\"session-52d94f40\",\"message\":{{\"role\":\"user\",\"content\":\"go\"}}}}\n"
                ),
            )
            .unwrap();
        }
        source.hidden = HiddenSessionScanner::with_reader(
            |pids| pids.iter().map(|&pid| (pid, TEAMMATE_START)).collect(),
            teammate_facts,
        );
        source
    }

    /// `claude agents --json` doesn't list a teammate. Detection finds it from
    /// its argv and transcript, links it to its lead, and leaves it out of the
    /// hidden-session diagnostics.
    #[cfg(unix)]
    #[test]
    fn detect_lists_a_live_teammate_with_its_lead() {
        let tmp = tempfile::tempdir().unwrap();
        let mut source = teammate_fixture(tmp.path(), true);
        let (sessions, diagnostics) = source.detect().unwrap();
        assert!(diagnostics.hidden_claude_sessions.is_empty());
        let mate = sessions
            .iter()
            .find(|s| s.pid == 72402)
            .expect("the teammate is a session");
        assert_eq!(mate.session_id.as_deref(), Some(TEAMMATE_SID));
        assert_eq!(
            mate.project_path,
            tmp.path().join(".claude/projects/-Users-me-repo")
        );
        assert_eq!(mate.cwd, PathBuf::from("/Users/me/repo"));
        assert_eq!(mate.process_start_secs, Some(TEAMMATE_START));
        assert_eq!(mate.agent_nickname.as_deref(), Some("p10-multi-cwd"));
        assert!(!mate.can_open && !mate.can_stop && !mate.can_rename);
        assert_eq!(
            mate.teammate,
            Some(teammates::TeammateLink {
                agent_name: "p10-multi-cwd".into(),
                team_name: "session-52d94f40".into(),
                lead_session_id: "52d94f40-632b-43c7-a783-f31783dfe57f".into(),
                agent_type: Some("general-purpose".into()),
            })
        );
        // The CLI's own row is still there, without a link.
        assert!(sessions.iter().any(|s| s.pid == 41 && s.teammate.is_none()));
    }

    /// Before its first transcript entry, a teammate has no session: it is
    /// never given another session's transcript.
    #[cfg(unix)]
    #[test]
    fn a_teammate_without_its_transcript_is_not_listed() {
        let tmp = tempfile::tempdir().unwrap();
        let mut source = teammate_fixture(tmp.path(), false);
        let (sessions, _) = source.detect().unwrap();
        assert!(sessions.iter().all(|s| s.pid != 72402));
    }

    /// A process with a teammate's argv and argv0 `claude` but another
    /// executable gets no link or card.
    #[cfg(unix)]
    #[test]
    fn a_teammate_argv_on_another_executable_is_not_listed() {
        let tmp = tempfile::tempdir().unwrap();
        let mut source = teammate_fixture(tmp.path(), true);
        TEAMMATE_HOME.with(|h| *h.borrow_mut() = None);
        let (sessions, _) = source.detect().unwrap();
        assert!(sessions.iter().all(|s| s.teammate.is_none()));
    }

    /// Two live processes of the same teammate that both match one
    /// transcript: neither gets it.
    #[cfg(unix)]
    #[test]
    fn a_transcript_two_teammate_processes_match_goes_to_neither() {
        let tmp = tempfile::tempdir().unwrap();
        let mut source = teammate_fixture(tmp.path(), true);
        std::fs::write(sessions_dir(tmp.path()).join("72403.07c53a84.key"), "").unwrap();
        let (sessions, _) = source.detect().unwrap();
        assert!(sessions.iter().all(|s| s.teammate.is_none()));
    }

    const REGISTRY_WITH_PROC_START: &str = r#"{"pid":41,"sessionId":"sid-reuse","startedAt":1791984959765,"procStart":"Wed Oct 14 13:35:57 2026","entrypoint":"cli","version":"2.1.299","status":"idle"}"#;

    #[cfg(unix)]
    #[test]
    fn detect_drops_an_agent_whose_pid_now_belongs_to_a_newer_process() {
        let tmp = tempfile::tempdir().unwrap();
        let mut source = reuse_fixture(tmp.path(), REGISTRY_WITH_PROC_START, PROC_START + 3600);
        assert!(detected_ids(&mut source).is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn detect_keeps_an_agent_whose_process_start_matches() {
        let tmp = tempfile::tempdir().unwrap();
        let mut source = reuse_fixture(tmp.path(), REGISTRY_WITH_PROC_START, PROC_START);
        assert_eq!(detected_ids(&mut source), ["sid-reuse"]);
    }

    /// Each detected session carries its pid's start time from the process
    /// table, so stop can tell the process apart from a later one with the
    /// same pid.
    #[cfg(unix)]
    #[test]
    fn detect_records_the_process_start_time() {
        let tmp = tempfile::tempdir().unwrap();
        let mut source = reuse_fixture(tmp.path(), REGISTRY_WITH_PROC_START, PROC_START);
        let (sessions, _) = source.detect().unwrap();
        assert_eq!(sessions[0].process_start_secs, Some(PROC_START));
    }

    /// Older Claude Code writes no `procStart`; the CLI row's `startedAt`
    /// still bounds the start, and a matching process is kept.
    #[cfg(unix)]
    #[test]
    fn detect_without_proc_start_keeps_the_original_process() {
        let tmp = tempfile::tempdir().unwrap();
        let mut source = reuse_fixture(
            tmp.path(),
            r#"{"pid":41,"sessionId":"sid-reuse","entrypoint":"cli"}"#,
            PROC_START,
        );
        assert_eq!(detected_ids(&mut source), ["sid-reuse"]);
    }

    /// A start time c9watch can't read (sysinfo has no row) is no evidence.
    #[cfg(unix)]
    #[test]
    fn detect_keeps_an_agent_with_an_unknown_start_time() {
        let tmp = tempfile::tempdir().unwrap();
        let mut source = reuse_fixture(tmp.path(), REGISTRY_WITH_PROC_START, 0);
        source.start_times = Box::new(|_| HashMap::new());
        let (sessions, _) = source.detect().unwrap();
        assert_eq!(sessions[0].session_id.as_deref(), Some("sid-reuse"));
        assert_eq!(sessions[0].process_start_secs, None);
    }

    #[test]
    fn filter_live_agents_drops_dead_pids() {
        let agents = parse_cli_agents(full_schema_json().as_bytes()).unwrap();
        assert_eq!(agents.len(), 2);
        // sid-a's pid (1) reported alive, sid-b's pid (2) reported dead.
        let filtered = filter_live_agents(agents, |pid| pid == 1);
        assert_eq!(filtered.len(), 1);
        assert_eq!(filtered[0].session_id, "sid-a");
    }

    #[test]
    fn filter_live_agents_keeps_all_when_all_alive() {
        let agents = parse_cli_agents(full_schema_json().as_bytes()).unwrap();
        let filtered = filter_live_agents(agents, |_| true);
        assert_eq!(filtered.len(), 2);
    }

    #[test]
    fn filter_live_agents_drops_all_when_none_alive() {
        let agents = parse_cli_agents(full_schema_json().as_bytes()).unwrap();
        let filtered = filter_live_agents(agents, |_| false);
        assert!(filtered.is_empty());
    }

    #[test]
    fn parse_cli_output_empty_array() {
        let agents = parse_cli_agents(b"[]").unwrap();
        assert!(agents.is_empty());
    }

    #[test]
    fn parse_cli_output_skips_known_blocked_background_and_keeps_live_rows() {
        let json = r#"[
          {"id":"stopped","cwd":"/tmp/stopped","kind":"background","startedAt":1,"sessionId":"stopped","state":"blocked"},
          {"pid":7,"cwd":"/tmp/live","kind":"interactive","startedAt":2,"sessionId":"live","status":"idle"}
        ]"#;
        let agents = parse_cli_agents(json.as_bytes()).unwrap();
        assert_eq!(agents.len(), 1);
        assert_eq!(agents[0].pid, 7);
        assert_eq!(agents[0].session_id, "live");
    }

    #[test]
    fn parse_cli_output_missing_pid_on_unknown_shape_is_an_error() {
        let json =
            r#"[{"cwd":"/tmp/unknown","kind":"interactive","startedAt":1,"sessionId":"unknown"}]"#;
        let error = parse_cli_agents(json.as_bytes()).unwrap_err();
        assert!(error.to_string().contains("agent row 0 is missing pid"));
    }

    #[test]
    fn parse_cli_output_invalid_live_row_is_an_error() {
        let json = r#"[{"pid":"not-a-number","cwd":"/tmp/live","kind":"interactive","startedAt":1,"sessionId":"live"}]"#;
        let error = parse_cli_agents(json.as_bytes()).unwrap_err();
        assert!(error.to_string().contains("agent row 0"));
    }

    #[test]
    fn parse_cli_output_malformed_returns_err() {
        let result: Result<Vec<CliAgent>, _> = serde_json::from_str("not json");
        assert!(result.is_err());
    }

    #[test]
    fn resolve_project_path_finds_via_fast_path() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path();
        let cwd = PathBuf::from("/Users/test/proj");
        let session_id = "sess-fast";
        let encoded = encode_path_for_matching(&cwd.to_string_lossy());
        let proj_dir = home.join(".claude").join("projects").join(&encoded);
        std::fs::create_dir_all(&proj_dir).unwrap();
        std::fs::write(proj_dir.join(format!("{session_id}.jsonl")), b"").unwrap();

        let result = resolve_project_path_under(home, &cwd, session_id);
        assert_eq!(result.as_deref(), Some(proj_dir.as_path()));
    }

    #[test]
    fn resolve_project_path_falls_back_to_scan_when_encoding_mismatches() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path();
        let cwd = PathBuf::from("/Users/test/proj");
        let session_id = "sess-scan";
        let wrong_dir = home
            .join(".claude")
            .join("projects")
            .join("totally-different-dir");
        std::fs::create_dir_all(&wrong_dir).unwrap();
        std::fs::write(wrong_dir.join(format!("{session_id}.jsonl")), b"").unwrap();

        let result = resolve_project_path_under(home, &cwd, session_id);
        assert_eq!(result.as_deref(), Some(wrong_dir.as_path()));
    }

    #[test]
    fn resolve_project_path_returns_none_when_jsonl_missing_everywhere() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path();
        let cwd = PathBuf::from("/Users/test/proj");
        let result = resolve_project_path_under(home, &cwd, "absent");
        assert!(result.is_none());
    }

    #[test]
    fn path_cache_returns_cached_value_when_jsonl_still_exists() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path();
        let cwd = PathBuf::from("/Users/test/proj");
        let session_id = "cache-hit";
        let encoded = encode_path_for_matching(&cwd.to_string_lossy());
        let proj_dir = home.join(".claude").join("projects").join(&encoded);
        std::fs::create_dir_all(&proj_dir).unwrap();
        std::fs::write(proj_dir.join(format!("{session_id}.jsonl")), b"").unwrap();

        let mut cache: HashMap<String, PathBuf> = HashMap::new();
        cache.insert(session_id.to_string(), proj_dir.clone());

        let result = lookup_with_cache(home, &mut cache, &cwd, session_id);
        assert_eq!(result, proj_dir);
        assert_eq!(cache.len(), 1, "cache size unchanged on hit");
    }

    /// Combines `pid_meta_under` + `is_monitored_entrypoint`, mirroring
    /// what `detect()`'s filter_map does per-agent.
    fn is_cli_entrypoint_under(home: &Path, pid: u32) -> bool {
        is_monitored_entrypoint(pid_meta_under(home, pid).entrypoint.as_deref(), || false)
    }

    fn write_session_meta(home: &Path, pid: u32, entrypoint: Option<&str>) {
        let dir = home.join(".claude").join("sessions");
        std::fs::create_dir_all(&dir).unwrap();
        let body = match entrypoint {
            Some(ep) => format!(r#"{{"pid":{pid},"entrypoint":"{ep}"}}"#),
            None => format!(r#"{{"pid":{pid}}}"#),
        };
        std::fs::write(dir.join(format!("{pid}.json")), body).unwrap();
    }

    #[test]
    fn entrypoint_filter_keeps_cli() {
        let tmp = tempfile::tempdir().unwrap();
        write_session_meta(tmp.path(), 1, Some("cli"));
        assert!(is_cli_entrypoint_under(tmp.path(), 1));
    }

    #[test]
    fn entrypoint_filter_drops_sdk_ts() {
        let tmp = tempfile::tempdir().unwrap();
        write_session_meta(tmp.path(), 2, Some("sdk-ts"));
        assert!(!is_cli_entrypoint_under(tmp.path(), 2));
    }

    #[test]
    fn entrypoint_filter_drops_sdk_py() {
        let tmp = tempfile::tempdir().unwrap();
        write_session_meta(tmp.path(), 3, Some("sdk-py"));
        assert!(!is_cli_entrypoint_under(tmp.path(), 3));
    }

    #[test]
    fn entrypoint_filter_keeps_sdk_agents_that_write_a_transcript() {
        // Agent SDK programs write a project JSONL by default; those are real
        // sessions to monitor. Without one (persistSession: false, IDE
        // integrations) they stay filtered.
        let tmp = tempfile::tempdir().unwrap();
        let cwd = Path::new("/work/agent");
        let sid = "11111111-2222-4333-8444-555555555555";
        for (pid, ep) in [(4, "sdk-py"), (5, "sdk-ts")] {
            write_session_meta(tmp.path(), pid, Some(ep));
            let ep = pid_meta_under(tmp.path(), pid).entrypoint;
            let has = || resolve_project_path_under(tmp.path(), cwd, sid).is_some();
            assert!(
                !is_monitored_entrypoint(ep.as_deref(), has),
                "{pid} without transcript"
            );
        }
        let proj = tmp
            .path()
            .join(".claude")
            .join("projects")
            .join(encode_path_for_matching(&cwd.to_string_lossy()));
        std::fs::create_dir_all(&proj).unwrap();
        std::fs::write(proj.join(format!("{sid}.jsonl")), b"{}\n").unwrap();
        for pid in [4, 5] {
            let ep = pid_meta_under(tmp.path(), pid).entrypoint;
            let has = || resolve_project_path_under(tmp.path(), cwd, sid).is_some();
            assert!(
                is_monitored_entrypoint(ep.as_deref(), has),
                "{pid} with transcript"
            );
        }
    }

    #[test]
    fn sdk_transcript_lookup_scans_projects_at_most_once_per_interval() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path();
        let projects = home.join(".claude").join("projects");
        std::fs::create_dir_all(&projects).unwrap();
        let cwd = Path::new("/work/agent");
        let sid = "11111111-2222-4333-8444-555555555555";
        let (mut cache, mut misses) = (HashMap::new(), HashMap::new());
        let t0 = Instant::now();

        // First miss scans and is remembered.
        assert!(!sdk_transcript_exists(
            home,
            &mut cache,
            &mut misses,
            cwd,
            sid,
            t0
        ));
        assert_eq!(misses.get(sid), Some(&t0));

        // A transcript in another project directory is not seen until the
        // interval has passed: no full scan in between.
        let other = projects.join("-elsewhere");
        std::fs::create_dir_all(&other).unwrap();
        std::fs::write(other.join(format!("{sid}.jsonl")), b"{}\n").unwrap();
        let soon = t0 + SDK_TRANSCRIPT_RESCAN / 2;
        assert!(!sdk_transcript_exists(
            home,
            &mut cache,
            &mut misses,
            cwd,
            sid,
            soon
        ));
        assert_eq!(misses.get(sid), Some(&t0), "no rescan inside the interval");
        let later = t0 + SDK_TRANSCRIPT_RESCAN;
        assert!(sdk_transcript_exists(
            home,
            &mut cache,
            &mut misses,
            cwd,
            sid,
            later
        ));
        assert_eq!(cache.get(sid), Some(&other));
        assert!(misses.is_empty());
    }

    #[test]
    fn sdk_transcript_lookup_checks_the_cwd_directory_every_poll() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path();
        let cwd = Path::new("/work/agent");
        let sid = "11111111-2222-4333-8444-555555555555";
        let (mut cache, mut misses) = (HashMap::new(), HashMap::new());
        let t0 = Instant::now();
        assert!(!sdk_transcript_exists(
            home,
            &mut cache,
            &mut misses,
            cwd,
            sid,
            t0
        ));

        // The usual place is checked even inside the rescan interval.
        let fast = fallback_path_under(home, cwd);
        std::fs::create_dir_all(&fast).unwrap();
        std::fs::write(fast.join(format!("{sid}.jsonl")), b"{}\n").unwrap();
        let soon = t0 + Duration::from_secs(1);
        assert!(sdk_transcript_exists(
            home,
            &mut cache,
            &mut misses,
            cwd,
            sid,
            soon
        ));
        assert_eq!(cache.get(sid), Some(&fast));

        // A cached transcript that is gone is a miss again.
        std::fs::remove_file(fast.join(format!("{sid}.jsonl"))).unwrap();
        assert!(!sdk_transcript_exists(
            home,
            &mut cache,
            &mut misses,
            cwd,
            sid,
            soon
        ));
        assert!(!cache.contains_key(sid));
    }

    #[test]
    fn entrypoint_filter_keeps_sdk_cli() {
        // "sdk-cli" is CC 2.1.278's entrypoint for headless `claude -p`
        // launches (e.g. scheduled jobs) — a real CLI process that writes
        // a real transcript, not a third-party SDK integration.
        let tmp = tempfile::tempdir().unwrap();
        write_session_meta(tmp.path(), 6, Some("sdk-cli"));
        assert!(is_cli_entrypoint_under(tmp.path(), 6));
    }

    #[test]
    fn entrypoint_filter_keeps_unrecognized_value() {
        // Fail open on any future entrypoint value we don't know about yet,
        // rather than requiring this excludelist to be updated on every CC
        // release that adds one.
        let tmp = tempfile::tempdir().unwrap();
        write_session_meta(tmp.path(), 7, Some("some-future-entrypoint"));
        assert!(is_cli_entrypoint_under(tmp.path(), 7));
    }

    #[test]
    fn entrypoint_filter_keeps_when_meta_missing() {
        let tmp = tempfile::tempdir().unwrap();
        assert!(is_cli_entrypoint_under(tmp.path(), 999));
    }

    #[test]
    fn entrypoint_filter_keeps_when_field_missing() {
        let tmp = tempfile::tempdir().unwrap();
        write_session_meta(tmp.path(), 4, None);
        assert!(is_cli_entrypoint_under(tmp.path(), 4));
    }

    #[test]
    fn entrypoint_filter_keeps_when_meta_malformed() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join(".claude").join("sessions");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("5.json"), "not json").unwrap();
        assert!(is_cli_entrypoint_under(tmp.path(), 5));
    }

    #[test]
    fn pid_entrypoint_returns_raw_value() {
        let tmp = tempfile::tempdir().unwrap();
        write_session_meta(tmp.path(), 8, Some("claude-vscode"));
        assert_eq!(
            pid_meta_under(tmp.path(), 8).entrypoint,
            Some("claude-vscode".to_string())
        );
    }

    #[test]
    fn pid_entrypoint_none_when_meta_missing() {
        let tmp = tempfile::tempdir().unwrap();
        assert_eq!(pid_meta_under(tmp.path(), 999), PidMeta::default());
    }

    #[test]
    fn path_cache_evicts_stale_entry_when_jsonl_gone() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path();
        let cwd = PathBuf::from("/Users/test/proj");
        let session_id = "stale";
        let stale_dir = home.join(".claude").join("projects").join("old-location");
        std::fs::create_dir_all(&stale_dir).unwrap();
        let mut cache: HashMap<String, PathBuf> = HashMap::new();
        cache.insert(session_id.to_string(), stale_dir.clone());

        let _result = lookup_with_cache(home, &mut cache, &cwd, session_id);
        assert!(!cache.contains_key(session_id));
    }
}
