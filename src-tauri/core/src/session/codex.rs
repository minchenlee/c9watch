use super::cache::{hash_bytes, hash_sample, FileVersion, FNV_OFFSET_BASIS};
use chrono::{DateTime, Local};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use std::time::SystemTime;

use super::agent_liveness::{
    codex_rollout_key, open_file_alive_flags, OpenFileCandidate, OpenFileProbe,
    SysinfoCodexOpenFileProbe,
};
use super::parser::MessageType;
use super::rollout_file::{self, RolloutReader};
use super::source::{
    AgentKind, DetectedSession, DetectionDiagnostics, SessionDetectorError, SessionProvider,
    SessionSource, SessionSurface,
};

/// Rollouts do not expose a supported process-liveness API. Keep recently idle
/// roots long enough to remain useful, but apply finite ceilings so crashed or
/// closed sessions eventually age out.
pub(crate) const IDLE_FRESHNESS_SECS: u64 = 30 * 60;
pub(crate) const WORKING_FRESHNESS_SECS: u64 = 4 * 60 * 60;
const LINKED_PARENT_CEILING_SECS: u64 = 24 * 60 * 60;
// Discovery only needs to cover sessions that could survive the active-session
// freshness filter. Older linked parents are resolved on demand through the
// filename index below, so parsing every rollout from the last 24 hours only
// increases memory without making another session visible.
const DISCOVERY_RECENT_SECS: u64 = WORKING_FRESHNESS_SECS;
const FULL_DISCOVERY_INTERVAL_SECS: u64 = 60;
// The monitor only renders 100 chars of the first prompt and 200 chars of the
// latest message. Keep enough content for those exact views while full
// conversations continue to be parsed on demand.
const MONITOR_MESSAGE_CHARS: usize = 200;
const MONITOR_HEADER_CAPTURE_BYTES: usize = 4096;
/// Tool-call records are read in full only to look for an approval marker.
/// Larger calls (big patches) are skipped; they never carry one in practice.
const MONITOR_TOOL_CALL_CAPTURE_BYTES: usize = 64 * 1024;
/// Codex persists no record for an approval request (`rollout/src/policy.rs`
/// lists `ExecApprovalRequest` as transient), only the tool call before it.
/// An escalated `exec_command` that is approved answers within the yield
/// clamp (`MAX_YIELD_TIME_MS = 30_000`, `core/src/unified_exec/mod.rs:73-77`
/// in codex 0.162.1; run C in
/// `docs/research/codex-approval-signal-2026-10.md` saw 31.0 s). A call still
/// unanswered after this long is waiting for the user. Heuristic: the clock
/// starts at the call, not at the approval, so approval delay + yield over
/// this window shows NeedsAttention briefly after the user already approved.
pub(crate) const CODEX_ESCALATION_APPROVAL_DELAY_MS: i64 = 35_000;
const FILE_SIGNATURE_SAMPLE_BYTES: u64 = 4096;
// The 64-bit prefix digest keeps replacement detection bounded; a theoretical
// digest collision is preferable to retaining the previous transcript bytes.
const CODEX_SESSION_INDEX_FILENAME: &str = "session_index.jsonl";

#[derive(Debug, Deserialize)]
struct CodexSessionIndexEntry {
    #[serde(default)]
    id: String,
    #[serde(default)]
    thread_name: Option<String>,
}

type CodexThreadTitleStamp = FileVersion;

/// Codex keeps its UI thread names in a small append-only index separate from
/// the rollout transcript. Cache the parsed map, but invalidate it whenever
/// the index file changes so title updates appear without re-reading it for
/// every detected session.
static CODEX_THREAD_TITLE_CACHE: LazyLock<
    Mutex<Option<(CodexThreadTitleStamp, HashMap<String, String>)>>,
> = LazyLock::new(|| Mutex::new(None));

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum CodexLifecycle {
    Working,
    #[default]
    Idle,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CodexMessage {
    pub timestamp: String,
    pub role: String,
    pub message_type: MessageType,
    pub content: String,
    #[serde(skip)]
    content_identity: MessageIdentity,
    #[serde(skip)]
    title_candidate: bool,
}

impl PartialEq for CodexMessage {
    fn eq(&self, other: &Self) -> bool {
        self.timestamp == other.timestamp
            && self.role == other.role
            && self.message_type == other.message_type
            && self.content == other.content
            && self.content_identity == other.content_identity
    }
}

impl Eq for CodexMessage {}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
struct MessageIdentity {
    content_len: usize,
    content_hash: u64,
}

#[derive(Debug, Clone, Default)]
pub struct CodexRolloutSummary {
    pub thread_id: String,
    pub cwd: PathBuf,
    pub surface: SessionSurface,
    pub agent_kind: AgentKind,
    pub parent_thread_id: Option<String>,
    pub root_session_id: Option<String>,
    pub agent_path: Option<String>,
    pub agent_nickname: Option<String>,
    pub agent_role: Option<String>,
    pub internal_kind: Option<String>,
    pub lifecycle: CodexLifecycle,
    pub messages: Vec<CodexMessage>,
    pub started_at_ms: Option<i64>,
    pub last_timestamp: String,
    pub model: Option<String>,
    pub reasoning_effort: Option<String>,
    pub turn_started_at_ms: Option<i64>,
    /// `session_meta.originator` (`codex-tui`, `codex_exec`, `Codex Desktop`…).
    pub originator: String,
    /// `session_meta.source` when it is a plain string (`cli`, `vscode`…).
    pub source: String,
    /// The last record is a tool call that may be waiting for the user.
    pub pending_action: Option<CodexPendingAction>,
    /// What Codex's managed app-server daemon says about this thread, when
    /// it has the thread loaded (`codex_daemon`). Set on each detection
    /// pass; `None` means the rollout alone decides.
    pub daemon_status: Option<super::codex_daemon::CodexDaemonStatus>,
}

/// Why the last tool call may be waiting for the user.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CodexPendingKind {
    /// `request_user_input` / `request_permissions`: waits by definition.
    UserInput,
    /// Escalated command: waits for approval, or runs after approval.
    Escalation,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CodexPendingAction {
    pub kind: CodexPendingKind,
    pub tool_name: String,
    /// Record timestamp of the call; `None` when it could not be parsed.
    pub since_ms: Option<i64>,
}

impl CodexRolloutSummary {
    /// The turn is blocked on the user (approval or question) at `now_ms`.
    pub fn needs_attention_at(&self, now_ms: i64) -> bool {
        self.pending_tool_name(now_ms).is_some()
    }

    /// Name of the tool that waits for the user at `now_ms`.
    pub fn pending_tool_name(&self, now_ms: i64) -> Option<&str> {
        use super::codex_daemon::CodexDaemonStatus as Daemon;
        if self.lifecycle != CodexLifecycle::Working {
            return None;
        }
        // The daemon knows whether a prompt is open: no guess.
        match self.daemon_status {
            Some(Daemon::WaitingOnApproval) => {
                return Some(
                    self.pending_action
                        .as_ref()
                        .map_or("approval", |action| action.tool_name.as_str()),
                )
            }
            Some(Daemon::WaitingOnUserInput) => {
                return Some(
                    self.pending_action
                        .as_ref()
                        .filter(|action| action.kind == CodexPendingKind::UserInput)
                        .map_or("request_user_input", |action| action.tool_name.as_str()),
                )
            }
            Some(Daemon::Active | Daemon::Idle) => return None,
            None => {}
        }
        let action = self.pending_action.as_ref()?;
        let waiting = match action.kind {
            CodexPendingKind::UserInput => true,
            CodexPendingKind::Escalation => action.since_ms.is_some_and(|since| {
                now_ms.saturating_sub(since) >= CODEX_ESCALATION_APPROVAL_DELAY_MS
            }),
        };
        waiting.then_some(action.tool_name.as_str())
    }

    pub fn first_prompt(&self) -> Option<&str> {
        self.messages
            .iter()
            .find(|message| message.role == "user" && message.title_candidate)
            .map(|message| message.content.as_str())
    }

    pub fn latest_message(&self) -> Option<&str> {
        self.messages
            .iter()
            .rev()
            .find(|message| {
                matches!(
                    message.message_type,
                    MessageType::User | MessageType::Assistant
                )
            })
            .map(|message| message.content.as_str())
    }
}

/// Parse Codex's local session index. The file can contain multiple records
/// for one session as its title changes, so the last valid record wins.
pub(crate) fn parse_codex_thread_titles(content: &str) -> HashMap<String, String> {
    let mut titles = HashMap::new();
    for line in content.lines() {
        let Ok(entry) = serde_json::from_str::<CodexSessionIndexEntry>(line) else {
            continue;
        };
        let session_id = entry.id.trim();
        if session_id.is_empty() {
            continue;
        }
        match entry
            .thread_name
            .map(|title| title.trim().to_string())
            .filter(|title| !title.is_empty())
        {
            Some(title) => {
                titles.insert(session_id.to_string(), title);
            }
            None => {
                titles.remove(session_id);
            }
        }
    }
    titles
}

fn codex_session_index_path() -> Option<PathBuf> {
    dirs::home_dir().map(|home| home.join(".codex").join(CODEX_SESSION_INDEX_FILENAME))
}

fn read_codex_thread_titles(path: &Path) -> HashMap<String, String> {
    fs::read_to_string(path)
        .map(|content| parse_codex_thread_titles(&content))
        .unwrap_or_default()
}

/// Read the Codex UI title for a session, if the local Codex index provides
/// one. This is intentionally best-effort because the index is an internal
/// local file rather than a documented provider API.
pub(crate) fn get_cached_codex_thread_title(session_id: &str) -> Option<String> {
    if session_id.trim().is_empty() {
        return None;
    }
    let path = codex_session_index_path()?;
    let stamp = match FileVersion::read(&path) {
        Ok(stamp) => stamp,
        Err(_) => {
            if let Ok(mut cache) = CODEX_THREAD_TITLE_CACHE.lock() {
                *cache = None;
            }
            return None;
        }
    };

    if let Ok(mut cache) = CODEX_THREAD_TITLE_CACHE.lock() {
        let cache_is_current = cache.as_ref().is_some_and(|(cached_stamp, _)| {
            *cached_stamp == stamp && stamp.supports_unchanged_fast_path()
        });
        if !cache_is_current {
            *cache = Some((stamp, read_codex_thread_titles(&path)));
        }
        return cache
            .as_ref()
            .and_then(|(_, titles)| titles.get(session_id).cloned());
    }

    read_codex_thread_titles(&path).remove(session_id)
}

type FileStamp = FileVersion;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct FileSignature {
    prefix_hash: u64,
    checkpoint_hash: u64,
}

#[derive(Debug, Clone)]
struct CacheEntry {
    stamp: FileStamp,
    offset: u64,
    signature: FileSignature,
    logical_prefix_hash: u64,
    summary: CodexRolloutSummary,
}

// ── Kept between CLI runs ───────────────────────────────────────────

/// Name of the monitor cache's section in `session::scan_store`. The number
/// is the version of what a monitor summary holds: bump it when a rollout
/// line is read differently.
const STORE_SECTION: &str = "codexMonitorSummaries.v1";

/// One [`CacheEntry`] as the store writes it.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct StoredRollout {
    path: PathBuf,
    len: u64,
    modified_ns: u64,
    changed_ns: u64,
    identity: u64,
    offset: u64,
    prefix_hash: u64,
    checkpoint_hash: u64,
    logical_prefix_hash: u64,
    summary: StoredSummary,
}

/// [`CodexRolloutSummary`] as the store writes it, field for field.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct StoredSummary {
    thread_id: String,
    cwd: PathBuf,
    surface: SessionSurface,
    agent_kind: AgentKind,
    parent_thread_id: Option<String>,
    root_session_id: Option<String>,
    agent_path: Option<String>,
    agent_nickname: Option<String>,
    agent_role: Option<String>,
    internal_kind: Option<String>,
    working: bool,
    messages: Vec<StoredMessage>,
    started_at_ms: Option<i64>,
    last_timestamp: String,
    model: Option<String>,
    reasoning_effort: Option<String>,
    turn_started_at_ms: Option<i64>,
    originator: String,
    source: String,
    pending_action: Option<StoredPendingAction>,
}

/// [`CodexMessage`] with the two fields its own JSON leaves out.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct StoredMessage {
    timestamp: String,
    role: String,
    message_type: MessageType,
    content: String,
    content_len: usize,
    content_hash: u64,
    title_candidate: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct StoredPendingAction {
    user_input: bool,
    tool_name: String,
    since_ms: Option<i64>,
}

impl StoredSummary {
    fn of(summary: &CodexRolloutSummary) -> Self {
        // Every field is named, so a new one does not compile until it is
        // stored too.
        let CodexRolloutSummary {
            thread_id,
            cwd,
            surface,
            agent_kind,
            parent_thread_id,
            root_session_id,
            agent_path,
            agent_nickname,
            agent_role,
            internal_kind,
            lifecycle,
            messages,
            started_at_ms,
            last_timestamp,
            model,
            reasoning_effort,
            turn_started_at_ms,
            originator,
            source,
            pending_action,
            // What the daemon said at one moment; asked again each time.
            daemon_status: _,
        } = summary.clone();
        Self {
            thread_id,
            cwd,
            surface,
            agent_kind,
            parent_thread_id,
            root_session_id,
            agent_path,
            agent_nickname,
            agent_role,
            internal_kind,
            working: lifecycle == CodexLifecycle::Working,
            messages: messages
                .into_iter()
                .map(|message| {
                    let CodexMessage {
                        timestamp,
                        role,
                        message_type,
                        content,
                        content_identity,
                        title_candidate,
                    } = message;
                    StoredMessage {
                        timestamp,
                        role,
                        message_type,
                        content,
                        content_len: content_identity.content_len,
                        content_hash: content_identity.content_hash,
                        title_candidate,
                    }
                })
                .collect(),
            started_at_ms,
            last_timestamp,
            model,
            reasoning_effort,
            turn_started_at_ms,
            originator,
            source,
            pending_action: pending_action.map(|action| StoredPendingAction {
                user_input: action.kind == CodexPendingKind::UserInput,
                tool_name: action.tool_name,
                since_ms: action.since_ms,
            }),
        }
    }

    fn into_summary(self) -> CodexRolloutSummary {
        CodexRolloutSummary {
            thread_id: self.thread_id,
            cwd: self.cwd,
            surface: self.surface,
            agent_kind: self.agent_kind,
            parent_thread_id: self.parent_thread_id,
            root_session_id: self.root_session_id,
            agent_path: self.agent_path,
            agent_nickname: self.agent_nickname,
            agent_role: self.agent_role,
            internal_kind: self.internal_kind,
            daemon_status: None,
            lifecycle: if self.working {
                CodexLifecycle::Working
            } else {
                CodexLifecycle::Idle
            },
            messages: self
                .messages
                .into_iter()
                .map(|message| CodexMessage {
                    timestamp: message.timestamp,
                    role: message.role,
                    message_type: message.message_type,
                    content: message.content,
                    content_identity: MessageIdentity {
                        content_len: message.content_len,
                        content_hash: message.content_hash,
                    },
                    title_candidate: message.title_candidate,
                })
                .collect(),
            started_at_ms: self.started_at_ms,
            last_timestamp: self.last_timestamp,
            model: self.model,
            reasoning_effort: self.reasoning_effort,
            turn_started_at_ms: self.turn_started_at_ms,
            originator: self.originator,
            source: self.source,
            pending_action: self.pending_action.map(|action| CodexPendingAction {
                kind: if action.user_input {
                    CodexPendingKind::UserInput
                } else {
                    CodexPendingKind::Escalation
                },
                tool_name: action.tool_name,
                since_ms: action.since_ms,
            }),
        }
    }
}

impl CodexSessionSource {
    /// The cache for the store: the entries a later process can check
    /// against their file (a strong stamp).
    fn stored_rollouts(&self) -> Vec<StoredRollout> {
        let mut stored: Vec<StoredRollout> = self
            .cache
            .iter()
            .filter(|(_, entry)| entry.stamp.supports_unchanged_fast_path())
            .filter_map(|(path, entry)| {
                Some(StoredRollout {
                    path: path.clone(),
                    len: entry.stamp.len,
                    modified_ns: u64::try_from(entry.stamp.modified_nanos).ok()?,
                    changed_ns: u64::try_from(entry.stamp.changed_nanos).ok()?,
                    identity: entry.stamp.identity,
                    offset: entry.offset,
                    prefix_hash: entry.signature.prefix_hash,
                    checkpoint_hash: entry.signature.checkpoint_hash,
                    logical_prefix_hash: entry.logical_prefix_hash,
                    summary: StoredSummary::of(&entry.summary),
                })
            })
            .collect();
        stored.sort_by(|a, b| a.path.cmp(&b.path));
        stored
    }

    /// Starts the cache from stored entries. `summary_for_once` then treats
    /// each like an entry of its own: used as is for the same stamp, added
    /// to after its prefix is checked for a grown file, read again
    /// otherwise.
    fn seed_cache(&mut self, stored: Vec<StoredRollout>) {
        for rollout in stored {
            self.cache.entry(rollout.path).or_insert(CacheEntry {
                stamp: FileStamp {
                    len: rollout.len,
                    modified_nanos: u128::from(rollout.modified_ns),
                    changed_nanos: u128::from(rollout.changed_ns),
                    identity: rollout.identity,
                },
                offset: rollout.offset,
                signature: FileSignature {
                    prefix_hash: rollout.prefix_hash,
                    checkpoint_hash: rollout.checkpoint_hash,
                },
                logical_prefix_hash: rollout.logical_prefix_hash,
                summary: rollout.summary.into_summary(),
            });
        }
    }
}

#[derive(Default)]
pub struct CodexSessionSource {
    sessions_root: PathBuf,
    cache: HashMap<PathBuf, CacheEntry>,
    archive_index: HashMap<String, Vec<PathBuf>>,
    last_full_discovery: Option<SystemTime>,
    /// When true, parse complete JSONL lines instead of the compact monitor path.
    capture_tool_messages: bool,
    /// When true (and using the full-parse path), keep Codex tool use/result records.
    include_tools: bool,
    /// Rollouts that `codex` processes hold open; `None` keeps the
    /// mtime-only behaviour.
    process_probe: Option<Box<dyn OpenFileProbe>>,
    /// The cache started from `session::scan_store` and is saved there.
    stored: bool,
    /// The cache holds a parse the store does not.
    store_dirty: bool,
    /// Codex's managed app-server daemon, asked about Working threads;
    /// `None` keeps the rollout-only behaviour.
    daemon_probe: Option<Box<dyn super::codex_daemon::CodexDaemonProbe>>,
    #[cfg(test)]
    parse_count: usize,
    #[cfg(test)]
    reset_count: usize,
}

impl CodexSessionSource {
    pub fn new() -> Result<Self, SessionDetectorError> {
        let home = dirs::home_dir().ok_or(SessionDetectorError::HomeDirectoryNotFound)?;
        let mut source = Self::at_root(super::codex_archive::default_sessions_root(&home))
            .with_process_probe(Box::new(SysinfoCodexOpenFileProbe::new()))
            .with_daemon_default();
        // The user's own monitor source starts from what the last command
        // saved; a rollout is still checked against its file before use.
        if let Some(entries) = super::scan_store::take_section::<Vec<StoredRollout>>(STORE_SECTION)
        {
            source.seed_cache(entries);
        }
        source.stored = super::scan_store::is_enabled();
        Ok(source)
    }

    pub(crate) fn with_process_probe(mut self, probe: Box<dyn OpenFileProbe>) -> Self {
        self.process_probe = Some(probe);
        self
    }

    /// Ask the managed daemon of the Codex home that holds this source's
    /// `sessions` folder.
    fn with_daemon_default(self) -> Self {
        let Some(codex_home) = self.sessions_root.parent().map(Path::to_path_buf) else {
            return self;
        };
        self.with_daemon_probe(Box::new(super::codex_daemon::SocketDaemonProbe::new(
            &codex_home,
        )))
    }

    pub(crate) fn with_daemon_probe(
        mut self,
        probe: Box<dyn super::codex_daemon::CodexDaemonProbe>,
    ) -> Self {
        self.daemon_probe = Some(probe);
        self
    }

    pub fn at_root(sessions_root: PathBuf) -> Self {
        Self {
            sessions_root,
            cache: HashMap::new(),
            archive_index: HashMap::new(),
            last_full_discovery: None,
            capture_tool_messages: false,
            include_tools: false,
            process_probe: None,
            stored: false,
            store_dirty: false,
            daemon_probe: None,
            #[cfg(test)]
            parse_count: 0,
            #[cfg(test)]
            reset_count: 0,
        }
    }

    pub(crate) fn contains_session_id(&self, session_id: &str) -> bool {
        collect_rollout_paths(&self.sessions_root)
            .iter()
            .any(|path| thread_id_from_rollout_filename(path).as_deref() == Some(session_id))
    }

    #[cfg(test)]
    pub(crate) fn parse_count_for_test(&self) -> usize {
        self.parse_count
    }

    fn conversation_at_root(sessions_root: PathBuf, include_tools: bool) -> Self {
        Self {
            capture_tool_messages: true,
            include_tools,
            ..Self::at_root(sessions_root)
        }
    }

    fn candidate_day_dirs_at(&self, now: DateTime<Local>) -> Vec<PathBuf> {
        [now, now - chrono::Duration::days(1)]
            .into_iter()
            .map(|day| {
                self.sessions_root
                    .join(day.format("%Y").to_string())
                    .join(day.format("%m").to_string())
                    .join(day.format("%d").to_string())
            })
            .collect()
    }

    fn rollout_paths_at(&mut self, now: DateTime<Local>, wall_now: SystemTime) -> Vec<PathBuf> {
        let mut paths: HashSet<PathBuf> = self
            .cache
            .keys()
            .filter(|path| rollout_age_secs(path, wall_now) <= DISCOVERY_RECENT_SECS)
            .cloned()
            .collect();
        for day_dir in self.candidate_day_dirs_at(now) {
            let Ok(entries) = fs::read_dir(day_dir) else {
                continue;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                let is_rollout = path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(is_rollout_file_name);
                if path.is_file()
                    && is_rollout
                    && rollout_age_secs(&path, wall_now) <= DISCOVERY_RECENT_SECS
                {
                    paths.insert(path);
                }
            }
        }

        let discovery_due = self.last_full_discovery.is_none_or(|last| {
            wall_now.duration_since(last).unwrap_or_default().as_secs()
                >= FULL_DISCOVERY_INTERVAL_SECS
        });
        if discovery_due {
            let mut next_index = HashMap::new();
            for path in collect_rollout_paths(&self.sessions_root) {
                // Not written for a week, so neither live nor the parent
                // of a live thread.
                if rollout_file::is_compressed(&path) {
                    continue;
                }
                let age = rollout_age_secs(&path, wall_now);
                if age <= LINKED_PARENT_CEILING_SECS {
                    if let Some(thread_id) = thread_id_from_rollout_filename(&path) {
                        index_rollout_path(&mut next_index, thread_id, path.clone());
                    }
                }
                if age <= DISCOVERY_RECENT_SECS {
                    paths.insert(path);
                }
            }
            self.archive_index = next_index;
            self.last_full_discovery = Some(wall_now);
        }

        let mut paths: Vec<_> = paths.into_iter().collect();
        paths.sort();
        paths
    }

    fn summary_for(&mut self, path: &Path) -> Result<CodexRolloutSummary, std::io::Error> {
        self.summary_for_with_progress(path, None)
    }

    fn summary_for_with_progress(
        &mut self,
        path: &Path,
        mut on_progress: Option<&mut dyn FnMut(u64, u64)>,
    ) -> Result<CodexRolloutSummary, std::io::Error> {
        const MAX_READ_ATTEMPTS: usize = 3;

        for _ in 0..MAX_READ_ATTEMPTS {
            let stamp = file_stamp(path)?;
            // Reborrow the progress callback per attempt so the mutable
            // borrow does not span loop iterations.
            let summary = match on_progress.as_mut() {
                Some(cb) => self.summary_for_once(path, stamp, Some(&mut **cb))?,
                None => self.summary_for_once(path, stamp, None)?,
            };
            let after = file_stamp(path)?;
            if stamp == after {
                return Ok(summary);
            }
            // The writer changed the file while it was being parsed. Do not
            // expose a mixed summary; discard the entry and retry from a
            // stable boundary.
            self.cache.remove(path);
        }

        Err(std::io::Error::new(
            std::io::ErrorKind::Interrupted,
            format!("Codex rollout changed while reading: {}", path.display()),
        ))
    }

    fn summary_for_once(
        &mut self,
        path: &Path,
        stamp: FileStamp,
        mut on_progress: Option<&mut dyn FnMut(u64, u64)>,
    ) -> Result<CodexRolloutSummary, std::io::Error> {
        if let Some(entry) = self.cache.get(path) {
            if entry.stamp == stamp && stamp.supports_unchanged_fast_path() {
                if let Some(cb) = on_progress.as_mut() {
                    cb(stamp.len, stamp.len);
                }
                return Ok(entry.summary.clone());
            }
        }

        // A compressed rollout never grows and is read from its start.
        let compressed = rollout_file::is_compressed(path);
        let content_len = if compressed {
            rollout_file::content_len(path)
        } else {
            stamp.len
        };
        let previous = self.cache.get(path).cloned();
        let must_reset = match previous.as_ref() {
            None => true,
            Some(_) if compressed => true,
            Some(entry) => {
                let structurally_replaced = stamp.identity != entry.stamp.identity
                    || stamp.len < entry.offset
                    || stamp.len < entry.stamp.len
                    // A same-length rewrite is never an append. Reparse it
                    // even when bounded samples happen to match.
                    || stamp.len <= entry.stamp.len
                    || !stamp.supports_unchanged_fast_path();
                if structurally_replaced {
                    true
                } else {
                    match file_signature(path, entry.offset) {
                        Ok(signature) if signature != entry.signature => true,
                        Ok(_) => {
                            if entry.offset <= FILE_SIGNATURE_SAMPLE_BYTES {
                                false
                            } else {
                                // Matching bounded samples is only the cheap
                                // append fast path. Recheck the complete
                                // logical prefix before trusting the cached
                                // summary, so a same-inode rewrite in the
                                // middle cannot leave stale messages behind.
                                File::open(path)
                                    .and_then(|mut file| {
                                        hash_file_region(&mut file, 0, entry.offset)
                                    })
                                    .map(|hash| hash != entry.logical_prefix_hash)
                                    .unwrap_or(true)
                            }
                        }
                        Err(_) => true,
                    }
                }
            }
        };

        #[cfg(test)]
        if must_reset {
            self.reset_count += 1;
        }

        let mut entry = if must_reset {
            CacheEntry {
                stamp,
                offset: 0,
                signature: FileSignature::default(),
                logical_prefix_hash: FNV_OFFSET_BASIS,
                summary: CodexRolloutSummary::default(),
            }
        } else {
            previous.expect("cache entry exists")
        };

        let mut reader = BufReader::new(if compressed {
            rollout_file::open(path)?
        } else {
            let mut file = File::open(path)?;
            file.seek(SeekFrom::Start(entry.offset))?;
            RolloutReader::Plain(file)
        });
        if self.capture_tool_messages {
            let mut line = Vec::new();
            loop {
                let line_start = entry.offset;
                line.clear();
                let bytes_read = reader.read_until(b'\n', &mut line)?;
                if bytes_read == 0 {
                    break;
                }
                if line.last() != Some(&b'\n') {
                    // Keep the offset at the start of an incomplete record.
                    // The next poll rereads only this final line after it is
                    // resumed; no partial payload remains in the cache.
                    entry.offset = line_start;
                    break;
                }

                entry.offset = line_start + bytes_read as u64;
                entry.logical_prefix_hash = hash_bytes(entry.logical_prefix_hash, &line);
                apply_rollout_line(&mut entry.summary, &line, self.include_tools);
                if let Some(cb) = on_progress.as_mut() {
                    cb(entry.offset, content_len);
                }
            }
        } else {
            loop {
                let line_start = entry.offset;
                let record = read_monitor_line(&mut reader, entry.logical_prefix_hash)?;
                if record.bytes_read == 0 {
                    break;
                }
                if !record.complete {
                    entry.offset = line_start;
                    break;
                }

                entry.offset = line_start + record.bytes_read;
                entry.logical_prefix_hash = record.logical_prefix_hash;
                let Some(header) = record.header else {
                    continue;
                };
                track_pending_action(
                    &mut entry.summary,
                    header.event_type.as_deref(),
                    header.payload_type.as_deref(),
                    header.timestamp.as_deref(),
                    record.line.as_deref(),
                );
                let relevant = monitor_record_is_relevant(&header);
                if relevant {
                    let line = match record.line {
                        Some(line) => line,
                        None => read_line_at(path, line_start, record.bytes_read)?,
                    };
                    apply_monitor_line(&mut entry.summary, &line);
                } else if let Some(timestamp) = header.timestamp.as_deref() {
                    entry.summary.last_timestamp = timestamp.to_string();
                }
            }
        }
        entry.stamp = stamp;
        if !compressed {
            entry.signature = file_signature(path, entry.offset).unwrap_or_default();
        }
        #[cfg(test)]
        {
            self.parse_count += 1;
        }
        let summary = entry.summary.clone();
        self.cache.insert(path.to_path_buf(), entry);
        self.store_dirty = true;
        Ok(summary)
    }

    fn detect_at(
        &mut self,
        now: DateTime<Local>,
    ) -> Result<(Vec<DetectedSession>, DetectionDiagnostics), SessionDetectorError> {
        self.detect_at_with_clock(now, SystemTime::now())
    }

    fn detect_at_with_clock(
        &mut self,
        now: DateTime<Local>,
        wall_now: SystemTime,
    ) -> Result<(Vec<DetectedSession>, DetectionDiagnostics), SessionDetectorError> {
        let paths = self.rollout_paths_at(now, wall_now);
        let mut summaries = Vec::new();
        for path in &paths {
            let Ok(summary) = self.summary_for(path) else {
                continue;
            };
            if !summary.thread_id.is_empty() {
                index_rollout_path(
                    &mut self.archive_index,
                    summary.thread_id.clone(),
                    path.clone(),
                );
            }
            summaries.push((path.clone(), summary, rollout_age_secs(path, wall_now)));
        }
        let mut summaries = merge_live_rollout_summaries(summaries);

        // A root rollout can be quiet while a spawned child is actively writing.
        // Pull its immediate/root ancestors from the cached filename index and pin
        // them only up to a finite ceiling.
        let linked_parent_ids: HashSet<String> = summaries
            .iter()
            .filter(|(_, summary, age)| {
                summary.agent_kind == AgentKind::Subagent
                    && summary.lifecycle == CodexLifecycle::Working
                    && *age <= WORKING_FRESHNESS_SECS
            })
            .flat_map(|(_, summary, _)| {
                [
                    summary.parent_thread_id.clone(),
                    summary.root_session_id.clone(),
                ]
                .into_iter()
                .flatten()
            })
            .collect();
        let mut existing_paths: HashSet<PathBuf> =
            summaries.iter().map(|(path, _, _)| path.clone()).collect();
        for thread_id in &linked_parent_ids {
            let paths = self
                .archive_index
                .get(thread_id)
                .cloned()
                .unwrap_or_default();
            for path in paths {
                if existing_paths.contains(&path) {
                    continue;
                }
                let age = rollout_age_secs(&path, wall_now);
                if age > LINKED_PARENT_CEILING_SECS {
                    continue;
                }
                if let Ok(summary) = self.summary_for(&path) {
                    existing_paths.insert(path.clone());
                    summaries.push((path, summary, age));
                }
            }
        }
        summaries = merge_live_rollout_summaries(summaries);

        self.cache.retain(|path, _| existing_paths.contains(path));
        if self.stored && self.store_dirty {
            self.store_dirty = false;
            if let Ok(section) = serde_json::to_value(self.stored_rollouts()) {
                super::scan_store::put_section(STORE_SECTION, section);
            }
        }

        let mut fresh = Vec::new();
        for (path, summary, age_secs) in summaries {
            if summary.thread_id.is_empty() || summary.agent_kind == AgentKind::Internal {
                continue;
            }
            let freshness = if summary.lifecycle == CodexLifecycle::Working {
                WORKING_FRESHNESS_SECS
            } else {
                IDLE_FRESHNESS_SECS
            };
            let linked_parent = linked_parent_ids.contains(&summary.thread_id)
                && age_secs <= LINKED_PARENT_CEILING_SECS;
            if age_secs > freshness && !linked_parent {
                continue;
            }
            fresh.push((path, summary, linked_parent));
        }
        let alive = self.process_alive_flags(&fresh, wall_now);
        let daemon = self.daemon_statuses(&fresh, &alive);

        let mut sessions = Vec::new();
        for ((_path, mut summary, _), alive) in fresh.into_iter().zip(alive) {
            // An ended session leaves the monitor the same way an expired one
            // does; history still lists its rollout.
            if !alive {
                continue;
            }
            summary.daemon_status = daemon.get(&summary.thread_id).copied();

            let cwd = summary.cwd.clone();
            let project_name = cwd
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("Codex")
                .to_string();
            let base = DetectedSession::read_only(
                SessionProvider::Codex,
                summary.surface,
                cwd,
                summary.thread_id.clone(),
                project_name,
            );
            sessions.push(DetectedSession {
                started_at_ms: summary.started_at_ms,
                official_name: summary.agent_nickname.clone(),
                agent_kind: summary.agent_kind,
                parent_thread_id: summary.parent_thread_id.clone(),
                root_session_id: summary.root_session_id.clone(),
                agent_path: summary.agent_path.clone(),
                agent_nickname: summary.agent_nickname.clone(),
                agent_role: summary.agent_role.clone(),
                internal_kind: summary.internal_kind.clone(),
                codex_summary: Some(summary),
                ..base
            });
        }
        Ok((sessions, DetectionDiagnostics::default()))
    }
}

impl CodexSessionSource {
    /// The daemon's status of each live Working thread it has loaded. The
    /// daemon is asked only when such a thread exists.
    fn daemon_statuses(
        &mut self,
        fresh: &[(PathBuf, CodexRolloutSummary, bool)],
        alive: &[bool],
    ) -> HashMap<String, super::codex_daemon::CodexDaemonStatus> {
        let Some(probe) = self.daemon_probe.as_mut() else {
            return HashMap::new();
        };
        let working: HashSet<String> = fresh
            .iter()
            .zip(alive)
            .filter(|((_, summary, _), alive)| {
                **alive && summary.lifecycle == CodexLifecycle::Working
            })
            .map(|((_, summary, _), _)| summary.thread_id.clone())
            .collect();
        if working.is_empty() {
            return HashMap::new();
        }
        probe.statuses(&working)
    }

    /// For each fresh rollout, whether it stays alive under open-file
    /// evidence. A candidate is the tree of a terminal root (see
    /// `is_process_liveness_candidate`): the root plus the spawned
    /// sub-agents that name it. A tree ends, every rollout in it, when no
    /// `codex` process holds any of its rollouts open and none was written
    /// in the last 10 s. A working sub-agent that pins its parent past the
    /// freshness window does not exempt the tree: a TUI killed mid-spawn
    /// would otherwise stay for hours (issue #131). The process table is
    /// read only when a candidate exists.
    fn process_alive_flags(
        &mut self,
        fresh: &[(PathBuf, CodexRolloutSummary, bool)],
        wall_now: SystemTime,
    ) -> Vec<bool> {
        let mut alive = vec![true; fresh.len()];
        let candidate_roots: HashSet<&str> = fresh
            .iter()
            .filter(|(_, summary, _)| is_process_liveness_candidate(summary))
            .map(|(_, summary, _)| summary.thread_id.as_str())
            .collect();
        // Each rollout of a candidate tree, with the root it belongs to.
        let members: Vec<(usize, &str, String)> = fresh
            .iter()
            .enumerate()
            .filter_map(|(index, (path, summary, _))| {
                let root = codex_tree_root(summary);
                candidate_roots
                    .contains(root)
                    .then(|| Some((index, root, codex_rollout_key(path)?)))
                    .flatten()
            })
            .collect();
        let Some(probe) = self.process_probe.as_mut() else {
            return alive;
        };
        if members.is_empty() {
            return alive;
        }
        let evidence = probe.scan();
        let liveness: Vec<OpenFileCandidate<'_>> = members
            .iter()
            .map(|(index, _, key)| OpenFileCandidate {
                key,
                modified_ms: rollout_modified_ms(&fresh[*index].0),
            })
            .collect();
        let flags = open_file_alive_flags(&liveness, &evidence, system_time_ms(wall_now));
        let live_roots: HashSet<&str> = members
            .iter()
            .zip(&flags)
            .filter(|(_, flag)| **flag)
            .map(|((_, root, _), _)| *root)
            .collect();
        for (index, root, _) in &members {
            alive[*index] = live_roots.contains(root);
        }
        alive
    }
}

/// The root thread a rollout belongs to: its own id for a root, else the
/// root (or, failing that, the parent) its spawn record names. The parser
/// fills a missing `session_id` with the thread's own id, which names no
/// root, so that value falls through to the parent.
fn codex_tree_root(summary: &CodexRolloutSummary) -> &str {
    if summary.agent_kind == AgentKind::Root {
        return &summary.thread_id;
    }
    summary
        .root_session_id
        .as_deref()
        .filter(|root| *root != summary.thread_id)
        .or(summary.parent_thread_id.as_deref())
        .unwrap_or(&summary.thread_id)
}

/// Whether open-file evidence may end this rollout: terminal sessions only
/// (the TUI, including a TUI thread run by the app-server daemon, and
/// `codex exec`). Desktop and IDE threads keep the mtime rule, because their
/// app may unload a thread it still shows. Spawned sub-agents follow their
/// root.
fn is_process_liveness_candidate(summary: &CodexRolloutSummary) -> bool {
    summary.agent_kind == AgentKind::Root
        && matches!(summary.originator.as_str(), "codex-tui" | "codex_exec")
}

fn rollout_modified_ms(path: &Path) -> i64 {
    fs::metadata(path)
        .and_then(|metadata| metadata.modified())
        .map(system_time_ms)
        .unwrap_or(0)
}

fn system_time_ms(time: SystemTime) -> i64 {
    time.duration_since(SystemTime::UNIX_EPOCH)
        .map(|duration| duration.as_millis() as i64)
        .unwrap_or(0)
}

#[derive(Clone, Deserialize)]
struct RolloutEventHeader {
    timestamp: Option<String>,
    #[serde(rename = "type")]
    event_type: Option<String>,
    #[serde(skip)]
    payload_type: Option<String>,
}

struct JsonHeaderScanner<'a> {
    bytes: &'a [u8],
    position: usize,
}

impl<'a> JsonHeaderScanner<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, position: 0 }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.position).copied()
    }

    fn skip_whitespace(&mut self) {
        while self
            .peek()
            .is_some_and(|byte| matches!(byte, b' ' | b'\n' | b'\r' | b'\t'))
        {
            self.position += 1;
        }
    }

    fn read_string(&mut self) -> Option<String> {
        let start = self.position;
        if self.peek()? != b'"' {
            return None;
        }
        self.position += 1;
        while let Some(byte) = self.peek() {
            match byte {
                b'\\' => {
                    self.position += 1;
                    self.position += 1;
                }
                b'"' => {
                    self.position += 1;
                    return serde_json::from_slice(&self.bytes[start..self.position]).ok();
                }
                _ => self.position += 1,
            }
        }
        None
    }

    fn skip_string(&mut self) -> Option<()> {
        self.read_string().map(|_| ())
    }

    fn skip_value(&mut self) -> Option<()> {
        self.skip_whitespace();
        match self.peek()? {
            b'"' => self.skip_string(),
            b'{' => self.skip_object(),
            b'[' => self.skip_array(),
            _ => {
                while self.peek().is_some_and(|byte| {
                    !matches!(byte, b',' | b']' | b'}' | b' ' | b'\n' | b'\r' | b'\t')
                }) {
                    self.position += 1;
                }
                Some(())
            }
        }
    }

    fn skip_object(&mut self) -> Option<()> {
        if self.peek()? != b'{' {
            return None;
        }
        self.position += 1;
        self.skip_whitespace();
        if self.peek() == Some(b'}') {
            self.position += 1;
            return Some(());
        }
        loop {
            self.skip_whitespace();
            self.read_string()?;
            self.skip_whitespace();
            if self.peek()? != b':' {
                return None;
            }
            self.position += 1;
            self.skip_value()?;
            self.skip_whitespace();
            match self.peek()? {
                b',' => self.position += 1,
                b'}' => {
                    self.position += 1;
                    return Some(());
                }
                _ => return None,
            }
        }
    }

    fn skip_array(&mut self) -> Option<()> {
        if self.peek()? != b'[' {
            return None;
        }
        self.position += 1;
        self.skip_whitespace();
        if self.peek() == Some(b']') {
            self.position += 1;
            return Some(());
        }
        loop {
            self.skip_value()?;
            self.skip_whitespace();
            match self.peek()? {
                b',' => self.position += 1,
                b']' => {
                    self.position += 1;
                    return Some(());
                }
                _ => return None,
            }
        }
    }

    fn payload_type(&mut self) -> Option<String> {
        self.skip_whitespace();
        if self.peek()? != b'{' {
            self.skip_value()?;
            return None;
        }
        self.position += 1;
        self.skip_whitespace();
        if self.peek() == Some(b'}') {
            self.position += 1;
            return None;
        }
        loop {
            self.skip_whitespace();
            let key = self.read_string()?;
            self.skip_whitespace();
            if self.peek()? != b':' {
                return None;
            }
            self.position += 1;
            self.skip_whitespace();
            if key == "type" {
                return self.read_string();
            }
            self.skip_value()?;
            self.skip_whitespace();
            match self.peek()? {
                b',' => self.position += 1,
                b'}' => {
                    self.position += 1;
                    return None;
                }
                _ => return None,
            }
        }
    }
}

fn scan_monitor_header(bytes: &[u8]) -> Option<RolloutEventHeader> {
    let mut scanner = JsonHeaderScanner::new(bytes);
    scanner.skip_whitespace();
    if scanner.peek()? != b'{' {
        return None;
    }
    scanner.position += 1;

    let mut timestamp = None;
    let mut event_type = None;
    let mut payload_type = None;
    loop {
        scanner.skip_whitespace();
        let key = scanner.read_string()?;
        scanner.skip_whitespace();
        if scanner.peek()? != b':' {
            return None;
        }
        scanner.position += 1;
        scanner.skip_whitespace();
        match key.as_str() {
            "timestamp" => timestamp = Some(scanner.read_string()?),
            "type" => {
                event_type = Some(scanner.read_string()?);
                if event_type.as_deref() != Some("response_item") {
                    return Some(RolloutEventHeader {
                        timestamp,
                        event_type,
                        payload_type,
                    });
                }
            }
            "payload" if event_type.as_deref() == Some("response_item") => {
                payload_type = scanner.payload_type();
                return Some(RolloutEventHeader {
                    timestamp,
                    event_type,
                    payload_type,
                });
            }
            _ => scanner.skip_value()?,
        }

        scanner.skip_whitespace();
        match scanner.peek()? {
            b',' => scanner.position += 1,
            b'}' => {
                return Some(RolloutEventHeader {
                    timestamp,
                    event_type,
                    payload_type,
                });
            }
            _ => return None,
        }
    }
}

fn monitor_record_is_relevant(header: &RolloutEventHeader) -> bool {
    match header.event_type.as_deref() {
        Some("session_meta" | "event_msg" | "turn_context") => true,
        Some("response_item") => header.payload_type.as_deref() == Some("message"),
        _ => false,
    }
}

fn monitor_record_is_tool_call(header: &RolloutEventHeader) -> bool {
    header.event_type.as_deref() == Some("response_item")
        && header
            .payload_type
            .as_deref()
            .is_some_and(is_tool_call_payload)
}

fn is_tool_call_payload(payload_type: &str) -> bool {
    matches!(payload_type, "function_call" | "custom_tool_call")
}

/// Keep `summary.pending_action` equal to "the last record is a tool call
/// that may wait for the user". Codex writes the call, then nothing until
/// the user answers, so any later record (except the token record written
/// right after every call) means the call is no longer waiting.
fn track_pending_action(
    summary: &mut CodexRolloutSummary,
    event_type: Option<&str>,
    payload_type: Option<&str>,
    timestamp: Option<&str>,
    line: Option<&[u8]>,
) {
    match event_type {
        Some("token_usage_record") => {}
        Some("response_item") if payload_type.is_some_and(is_tool_call_payload) => {
            summary.pending_action =
                line.and_then(|line| pending_action_from_call(line, timestamp));
        }
        _ => summary.pending_action = None,
    }
}

/// Classify one tool-call record. Code mode wraps every tool in an `exec`
/// script, so the script text is searched as well as the tool name.
fn pending_action_from_call(line: &[u8], timestamp: Option<&str>) -> Option<CodexPendingAction> {
    let value = serde_json::from_slice::<Value>(line).ok()?;
    let payload = value.get("payload")?;
    let tool_name = payload
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let body = payload
        .get("arguments")
        .or_else(|| payload.get("input"))
        .and_then(Value::as_str)
        .unwrap_or_default();
    let asks_user = matches!(tool_name, "request_user_input" | "request_permissions")
        || body.contains("tools.request_user_input(")
        || body.contains("tools.request_permissions(");
    let kind = if asks_user {
        CodexPendingKind::UserInput
    } else if body.contains("require_escalated") {
        CodexPendingKind::Escalation
    } else {
        return None;
    };
    Some(CodexPendingAction {
        kind,
        tool_name: tool_name.to_string(),
        since_ms: timestamp.and_then(parse_timestamp_millis),
    })
}

fn apply_rollout_line(summary: &mut CodexRolloutSummary, line: &[u8], capture_tool_messages: bool) {
    // The monitor scanner populates payload_type separately; its serde-skipped
    // field cannot classify a response_item in the full conversation reader.
    #[derive(Deserialize)]
    struct PayloadHeader {
        #[serde(rename = "type")]
        kind: Option<String>,
    }
    #[derive(Deserialize)]
    struct ConversationHeader {
        timestamp: Option<String>,
        #[serde(rename = "type")]
        event_type: Option<String>,
        payload: Option<PayloadHeader>,
    }
    let Ok(header) = serde_json::from_slice::<ConversationHeader>(line) else {
        return;
    };
    if let Some(timestamp) = header.timestamp.as_deref() {
        summary.last_timestamp = timestamp.to_string();
    }
    let event_type = header.event_type.as_deref();
    track_pending_action(
        summary,
        event_type,
        header.payload.as_ref().and_then(|p| p.kind.as_deref()),
        header.timestamp.as_deref(),
        Some(line),
    );
    let relevant = match event_type {
        Some("session_meta" | "event_msg" | "turn_context") => true,
        // Message response items are user-visible even when tool records are
        // filtered out. Tool-shaped response items only need the full path.
        Some("response_item") => {
            capture_tool_messages
                || header.payload.as_ref().and_then(|p| p.kind.as_deref()) == Some("message")
        }
        _ => false,
    };
    if !relevant {
        return;
    }
    let Ok(value) = serde_json::from_slice::<Value>(line) else {
        return;
    };
    apply_rollout_event_with_tools(summary, &value, capture_tool_messages, false);
}

fn apply_monitor_line(summary: &mut CodexRolloutSummary, line: &[u8]) {
    let Ok(value) = serde_json::from_slice::<Value>(line) else {
        return;
    };
    apply_rollout_event_with_tools(summary, &value, false, true);
}

fn truncate_monitor_message(message: &str) -> String {
    let mut chars = message.chars();
    let truncated: String = chars.by_ref().take(MONITOR_MESSAGE_CHARS).collect();
    if chars.next().is_some() {
        format!("{truncated}...")
    } else {
        truncated
    }
}

fn message_identity(content: &str) -> MessageIdentity {
    let content_hash = hash_bytes(FNV_OFFSET_BASIS, content.as_bytes());
    MessageIdentity {
        content_len: content.len(),
        content_hash,
    }
}

fn push_codex_message(
    summary: &mut CodexRolloutSummary,
    timestamp: &str,
    role: &str,
    message_type: MessageType,
    content: String,
    compact_for_monitor: bool,
    title_candidate: bool,
) {
    let content_identity = message_identity(&content);
    if let Some(existing) = summary.messages.iter_mut().find(|message| {
        message.timestamp == timestamp
            && message.role == role
            && message.message_type == message_type
            && message.content_identity == content_identity
    }) {
        existing.title_candidate |= title_candidate;
        return;
    }
    let content = if compact_for_monitor {
        truncate_monitor_message(&content)
    } else {
        content
    };
    summary.messages.push(CodexMessage {
        timestamp: timestamp.to_string(),
        role: role.to_string(),
        message_type,
        content,
        content_identity,
        title_candidate,
    });
}

/// Sort messages into display order, then drop adjacent duplicates.
///
/// `dedup_codex_messages` only removes adjacent duplicates, so every caller
/// must use this exact sort first.
fn sort_and_dedup_messages(messages: &mut Vec<CodexMessage>) {
    messages.sort_by(|left, right| {
        left.timestamp
            .cmp(&right.timestamp)
            .then_with(|| left.role.cmp(&right.role))
            .then_with(|| left.content.cmp(&right.content))
            .then_with(|| left.content_identity.cmp(&right.content_identity))
    });
    dedup_codex_messages(messages);
}

fn dedup_codex_messages(messages: &mut Vec<CodexMessage>) {
    let mut deduplicated: Vec<CodexMessage> = Vec::with_capacity(messages.len());
    for message in messages.drain(..) {
        if let Some(existing) = deduplicated.last_mut() {
            if existing == &message {
                existing.title_candidate |= message.title_candidate;
                continue;
            }
        }
        deduplicated.push(message);
    }
    *messages = deduplicated;
}

type LiveRolloutSummary = (PathBuf, CodexRolloutSummary, u64);

fn merge_live_rollout_summaries(summaries: Vec<LiveRolloutSummary>) -> Vec<LiveRolloutSummary> {
    let mut merged: HashMap<String, LiveRolloutSummary> = HashMap::new();
    let mut thread_order = Vec::new();
    let mut unidentified = Vec::new();
    for incoming in summaries {
        if incoming.1.thread_id.is_empty() {
            unidentified.push(incoming);
            continue;
        }
        match merged.entry(incoming.1.thread_id.clone()) {
            std::collections::hash_map::Entry::Vacant(entry) => {
                thread_order.push(entry.key().clone());
                entry.insert(incoming);
            }
            std::collections::hash_map::Entry::Occupied(mut entry) => {
                merge_live_rollout_summary(entry.get_mut(), incoming);
            }
        }
    }
    unidentified.extend(
        thread_order
            .into_iter()
            .filter_map(|thread_id| merged.remove(&thread_id)),
    );
    unidentified
}

fn merge_live_rollout_summary(existing: &mut LiveRolloutSummary, mut incoming: LiveRolloutSummary) {
    let existing_timestamp = parse_timestamp_millis(&existing.1.last_timestamp).unwrap_or(i64::MIN);
    let incoming_timestamp = parse_timestamp_millis(&incoming.1.last_timestamp).unwrap_or(i64::MIN);
    let incoming_is_newer = incoming_timestamp > existing_timestamp
        || (incoming_timestamp == existing_timestamp
            && (incoming.2 < existing.2 || (incoming.2 == existing.2 && incoming.0 > existing.0)));

    let started_at_ms = match (existing.1.started_at_ms, incoming.1.started_at_ms) {
        (Some(left), Some(right)) => Some(left.min(right)),
        (left @ Some(_), None) => left,
        (None, right) => right,
    };
    let mut messages = std::mem::take(&mut existing.1.messages);
    messages.append(&mut incoming.1.messages);
    sort_and_dedup_messages(&mut messages);

    if incoming_is_newer {
        *existing = incoming;
    }
    existing.1.started_at_ms = started_at_ms;
    existing.1.messages = messages;
}

fn rollout_age_secs(path: &Path, wall_now: SystemTime) -> u64 {
    fs::metadata(path)
        .and_then(|metadata| metadata.modified())
        .ok()
        .map(|modified| {
            wall_now
                .duration_since(modified)
                .unwrap_or_default()
                .as_secs()
        })
        .unwrap_or(u64::MAX)
}

fn index_rollout_path(index: &mut HashMap<String, Vec<PathBuf>>, thread_id: String, path: PathBuf) {
    let paths = index.entry(thread_id).or_default();
    if !paths.contains(&path) {
        paths.push(path);
        paths.sort();
    }
}

struct MonitorLine {
    bytes_read: u64,
    complete: bool,
    logical_prefix_hash: u64,
    header: Option<RolloutEventHeader>,
    line: Option<Vec<u8>>,
}

/// A JSONL reader that stops at one newline. It retains only a small prefix
/// until the header identifies a relevant record; ignored records drain with a
/// fixed buffer, while relevant records are captured for one semantic parse.
struct JsonlLineReader<'a, R> {
    reader: &'a mut BufReader<R>,
    bytes_read: u64,
    logical_prefix_hash: u64,
    complete: bool,
    eof: bool,
    captured: Vec<u8>,
    capture_all: bool,
    capture_limit: usize,
    capture_overflowed: bool,
}

impl<'a, R: Read> JsonlLineReader<'a, R> {
    fn new(reader: &'a mut BufReader<R>, logical_prefix_hash: u64) -> Self {
        Self {
            reader,
            bytes_read: 0,
            logical_prefix_hash,
            complete: false,
            eof: false,
            captured: Vec::new(),
            capture_all: false,
            capture_limit: usize::MAX,
            capture_overflowed: false,
        }
    }

    /// Consume the rest of the line, capturing it when `capture_limit` is set.
    /// A line longer than the limit is dropped (`capture_overflowed`).
    fn drain_to_newline(&mut self, capture_limit: Option<usize>) -> io::Result<()> {
        if let Some(limit) = capture_limit {
            self.capture_all = true;
            self.capture_limit = limit;
        } else {
            self.captured.clear();
            self.capture_overflowed = true;
        }
        let mut scratch = [0u8; 4096];
        while !self.complete && !self.eof {
            if self.read(&mut scratch)? == 0 {
                break;
            }
        }
        Ok(())
    }
}

impl<R: Read> Read for JsonlLineReader<'_, R> {
    fn read(&mut self, output: &mut [u8]) -> io::Result<usize> {
        if output.is_empty() || self.complete || self.eof {
            return Ok(0);
        }

        let buffer = self.reader.fill_buf()?;
        if buffer.is_empty() {
            self.eof = true;
            return Ok(0);
        }

        let newline = buffer.iter().position(|byte| *byte == b'\n');
        let available = newline.map_or(buffer.len(), |position| position + 1);
        let bytes_to_copy = available.min(output.len());
        output[..bytes_to_copy].copy_from_slice(&buffer[..bytes_to_copy]);
        self.reader.consume(bytes_to_copy);
        if !self.capture_overflowed {
            if self.capture_all {
                if self.captured.len() + bytes_to_copy > self.capture_limit {
                    self.captured.clear();
                    self.capture_overflowed = true;
                } else {
                    self.captured.extend_from_slice(&output[..bytes_to_copy]);
                }
            } else {
                let remaining_capacity =
                    MONITOR_HEADER_CAPTURE_BYTES.saturating_sub(self.captured.len());
                let capture_len = bytes_to_copy.min(remaining_capacity);
                self.captured.extend_from_slice(&output[..capture_len]);
                if capture_len < bytes_to_copy {
                    self.capture_overflowed = true;
                }
            }
        }
        self.bytes_read += bytes_to_copy as u64;
        self.logical_prefix_hash = hash_bytes(self.logical_prefix_hash, &output[..bytes_to_copy]);
        if newline.is_some_and(|position| bytes_to_copy == position + 1) {
            self.complete = true;
        }
        Ok(bytes_to_copy)
    }
}

fn read_monitor_line(
    reader: &mut BufReader<impl Read>,
    logical_prefix_hash: u64,
) -> io::Result<MonitorLine> {
    let mut line_reader = JsonlLineReader::new(reader, logical_prefix_hash);
    // Read only a bounded prefix while a byte scanner identifies the outer
    // event type and, for response_item records, the payload type. This keeps
    // large reasoning/tool records out of serde_json::Value on the monitor
    // path while still allowing message records through for titles/previews.
    let mut probe = [0u8; MONITOR_HEADER_CAPTURE_BYTES];
    let mut header = None;
    while !line_reader.complete && line_reader.bytes_read < MONITOR_HEADER_CAPTURE_BYTES as u64 {
        if line_reader.read(&mut probe)? == 0 {
            break;
        }
        header = scan_monitor_header(&line_reader.captured);
        if header.is_some() {
            break;
        }
    }
    if header.is_none() {
        header = scan_monitor_header(&line_reader.captured);
    }
    let relevant = header.as_ref().is_some_and(monitor_record_is_relevant);
    let tool_call = !relevant && header.as_ref().is_some_and(monitor_record_is_tool_call);
    let capture_limit = if relevant {
        Some(usize::MAX)
    } else if tool_call {
        Some(MONITOR_TOOL_CALL_CAPTURE_BYTES)
    } else {
        None
    };
    line_reader.drain_to_newline(capture_limit)?;
    let line = if (relevant || tool_call) && line_reader.complete && !line_reader.capture_overflowed
    {
        Some(std::mem::take(&mut line_reader.captured))
    } else {
        None
    };
    Ok(MonitorLine {
        bytes_read: line_reader.bytes_read,
        complete: line_reader.complete,
        logical_prefix_hash: line_reader.logical_prefix_hash,
        header,
        line,
    })
}

fn read_line_at(path: &Path, offset: u64, bytes: u64) -> io::Result<Vec<u8>> {
    // Rare fallback for a relevant record whose header appears beyond the
    // bounded capture prefix. Ordinary records are captured and parsed once.
    let mut file = File::open(path)?;
    file.seek(SeekFrom::Start(offset))?;
    let mut line = Vec::new();
    file.take(bytes).read_to_end(&mut line)?;
    Ok(line)
}

/// Read only bounded samples from the already parsed logical prefix. The
/// sample end must not move when a file grows, otherwise an ordinary append
/// would look like a replacement for small rollouts.
fn file_signature(path: &Path, logical_len: u64) -> io::Result<FileSignature> {
    let mut file = File::open(path)?;
    let file_len = file.metadata()?.len();
    let logical_end = logical_len.min(file_len);
    let prefix_len = logical_end.min(FILE_SIGNATURE_SAMPLE_BYTES);
    let prefix_hash = hash_file_region(&mut file, 0, prefix_len)?;
    let checkpoint_end = logical_end;
    let checkpoint_start = checkpoint_end.saturating_sub(FILE_SIGNATURE_SAMPLE_BYTES);
    let checkpoint_hash = hash_file_region(
        &mut file,
        checkpoint_start,
        checkpoint_end.saturating_sub(checkpoint_start),
    )?;
    Ok(FileSignature {
        prefix_hash,
        checkpoint_hash,
    })
}

fn hash_file_region(file: &mut File, start: u64, len: u64) -> io::Result<u64> {
    file.seek(SeekFrom::Start(start))?;
    hash_sample(file, len).map(|(hash, _)| hash)
}

/// Every rollout under `root`, each in the form that counts
/// ([`rollout_file`]).
///
/// A full discovery reads directory entries and metadata only. It is throttled
/// by `FULL_DISCOVERY_INTERVAL_SECS`; JSONL content is parsed only for recently
/// modified paths and linked ancestors.
pub(crate) fn collect_rollout_paths(root: &Path) -> Vec<PathBuf> {
    let mut paths = Vec::new();
    let mut pending = vec![(root.to_path_buf(), 0usize)];
    while let Some((directory, depth)) = pending.pop() {
        if depth > 4 {
            continue;
        }
        let Ok(entries) = fs::read_dir(directory) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                pending.push((path, depth + 1));
            } else if plain_file_name(&path).is_some_and(is_rollout_file_name) {
                paths.push(path);
            }
        }
    }
    rollout_file::keep_one_form(&mut paths);
    paths
}

/// The name of the rollout at `path` in its plain form.
fn plain_file_name(path: &Path) -> Option<&str> {
    rollout_file::plain_name(path.file_name()?.to_str()?)
}

/// Whether a file name is a plain Codex rollout, the only form a live
/// thread has: `rollout-<timestamp>-<thread-id>.jsonl`.
pub(crate) fn is_rollout_file_name(name: &str) -> bool {
    name.starts_with("rollout-") && name.ends_with(".jsonl")
}

fn thread_rollout_suffix(thread_id: &str) -> String {
    format!("-{thread_id}.jsonl")
}

fn path_matches_thread(path: &Path, suffix: &str) -> bool {
    plain_file_name(path).is_some_and(|name| name.starts_with("rollout-") && name.ends_with(suffix))
}

fn collect_thread_rollouts(sessions_root: &Path, suffix: &str) -> Vec<PathBuf> {
    collect_rollout_paths(sessions_root)
        .into_iter()
        .filter(|path| path_matches_thread(path, suffix))
        .collect()
}

/// Cache is only a seed. Always walk so resume/compaction fragments outside
/// today/yesterday are not dropped just because an older cached path still exists.
fn resolve_thread_rollout_paths(sessions_root: &Path, thread_id: &str) -> Vec<PathBuf> {
    resolve_thread_rollout_paths_with_cache(
        sessions_root,
        thread_id,
        super::codex_archive::cached_thread_paths(sessions_root, thread_id),
    )
}

fn resolve_thread_rollout_paths_with_cache(
    sessions_root: &Path,
    thread_id: &str,
    cached: Option<Vec<PathBuf>>,
) -> Vec<PathBuf> {
    let suffix = thread_rollout_suffix(thread_id);
    let mut paths = cached.unwrap_or_default();
    for path in collect_thread_rollouts(sessions_root, &suffix) {
        if !paths.iter().any(|existing| existing == &path) {
            paths.push(path);
        }
    }
    paths.retain(|path| path.is_file());
    rollout_file::keep_one_form(&mut paths);
    paths.sort();
    paths
}

/// The thread id in a rollout's file name, in either form.
pub(crate) fn thread_id_from_rollout_filename(path: &Path) -> Option<String> {
    let name = path.file_name()?.to_str()?;
    let stem = Path::new(rollout_file::plain_name(name).unwrap_or(name))
        .file_stem()?
        .to_str()?;
    if stem.len() < 36 {
        return None;
    }
    let candidate = &stem[stem.len() - 36..];
    uuid::Uuid::parse_str(candidate)
        .ok()
        .map(|id| id.to_string())
}

fn file_stamp(path: &Path) -> io::Result<FileStamp> {
    FileVersion::read(path)
}

impl SessionSource for CodexSessionSource {
    fn detect(
        &mut self,
    ) -> Result<(Vec<DetectedSession>, DetectionDiagnostics), SessionDetectorError> {
        self.detect_at(Local::now())
    }

    fn backend_name(&self) -> &'static str {
        "codex-rollout"
    }
}

fn parse_timestamp_millis(timestamp: &str) -> Option<i64> {
    DateTime::parse_from_rfc3339(timestamp)
        .ok()
        .map(|timestamp| timestamp.timestamp_millis())
}

#[cfg(test)]
fn apply_rollout_event(summary: &mut CodexRolloutSummary, value: &Value) {
    apply_rollout_event_with_tools(summary, value, false, true);
}

fn apply_rollout_event_with_tools(
    summary: &mut CodexRolloutSummary,
    value: &Value,
    capture_tool_messages: bool,
    compact_for_monitor: bool,
) {
    let timestamp = value
        .get("timestamp")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if !timestamp.is_empty() {
        summary.last_timestamp = timestamp.to_string();
    }
    let event_type = value.get("type").and_then(Value::as_str);
    let Some(payload) = value.get("payload") else {
        return;
    };
    match event_type {
        Some("session_meta") => apply_session_meta(summary, timestamp, payload),
        Some("turn_context") => {
            let model = payload.get("model").and_then(Value::as_str);
            let effort = payload.get("effort").and_then(Value::as_str);
            summary.model = model
                .filter(|value| !value.trim().is_empty())
                .map(str::to_owned);
            summary.reasoning_effort = effort
                .filter(|value| !value.trim().is_empty())
                .map(str::to_owned);
        }
        Some("event_msg") => apply_event_message(summary, timestamp, payload, compact_for_monitor),
        Some("response_item") => {
            apply_response_item(summary, timestamp, payload, capture_tool_messages)
        }
        _ => {}
    }
}

fn apply_session_meta(summary: &mut CodexRolloutSummary, timestamp: &str, payload: &Value) {
    summary.started_at_ms = parse_timestamp_millis(timestamp).or_else(|| {
        payload
            .get("timestamp")
            .and_then(Value::as_str)
            .and_then(parse_timestamp_millis)
    });
    summary.thread_id = payload
        .get("id")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    summary.cwd = payload
        .get("cwd")
        .and_then(Value::as_str)
        .map(PathBuf::from)
        .unwrap_or_default();
    summary.parent_thread_id = payload
        .get("parent_thread_id")
        .and_then(Value::as_str)
        .map(str::to_string);
    summary.root_session_id = payload
        .get("session_id")
        .and_then(Value::as_str)
        .map(str::to_string)
        .or_else(|| Some(summary.thread_id.clone()));
    summary.agent_path = payload
        .get("agent_path")
        .and_then(Value::as_str)
        .map(str::to_string);
    summary.agent_nickname = payload
        .get("agent_nickname")
        .and_then(Value::as_str)
        .map(str::to_string);

    let originator = payload
        .get("originator")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let source = payload.get("source").unwrap_or(&Value::Null);
    summary.surface = classify_surface(source, originator);
    summary.originator = originator.to_string();
    summary.source = source.as_str().unwrap_or_default().to_string();
    summary.agent_kind = AgentKind::Root;

    if let Some(subagent) = source.get("subagent") {
        if let Some(spawn) = subagent.get("thread_spawn") {
            summary.agent_kind = AgentKind::Subagent;
            summary.parent_thread_id = spawn
                .get("parent_thread_id")
                .and_then(Value::as_str)
                .map(str::to_string)
                .or(summary.parent_thread_id.take());
            summary.agent_path = spawn
                .get("agent_path")
                .and_then(Value::as_str)
                .map(str::to_string)
                .or(summary.agent_path.take());
            summary.agent_nickname = spawn
                .get("agent_nickname")
                .and_then(Value::as_str)
                .map(str::to_string)
                .or(summary.agent_nickname.take());
            summary.agent_role = spawn
                .get("agent_role")
                .and_then(Value::as_str)
                .map(str::to_string);
        } else if let Some(kind) = subagent.get("other").and_then(Value::as_str) {
            summary.agent_kind = AgentKind::Internal;
            summary.internal_kind = Some(kind.to_string());
        } else if let Some(kind) = subagent.as_str() {
            summary.agent_kind = AgentKind::Internal;
            summary.internal_kind = Some(kind.to_string());
        }
    }
}

fn classify_surface(source: &Value, originator: &str) -> SessionSurface {
    if matches!(originator, "Claude Code" | "Claude Cowork") {
        return SessionSurface::Integration;
    }
    match source.as_str() {
        Some("vscode") => SessionSurface::App,
        Some("cli") => SessionSurface::Cli,
        Some("exec") => SessionSurface::Exec,
        _ if originator == "Codex Desktop" => SessionSurface::App,
        _ if originator == "codex-tui" => SessionSurface::Cli,
        _ if originator == "codex_exec" => SessionSurface::Exec,
        _ => SessionSurface::Unknown,
    }
}

fn apply_event_message(
    summary: &mut CodexRolloutSummary,
    timestamp: &str,
    payload: &Value,
    compact_for_monitor: bool,
) {
    if let Some((role, content)) = event_message_text(payload) {
        push_codex_message(
            summary,
            timestamp,
            role,
            if role == "user" {
                MessageType::User
            } else {
                MessageType::Assistant
            },
            content.to_string(),
            compact_for_monitor,
            role == "user"
                && !crate::session::parser::is_system_content(content)
                && !is_codex_context_message(content),
        );
        return;
    }
    match payload.get("type").and_then(Value::as_str) {
        Some("task_started") => {
            summary.lifecycle = CodexLifecycle::Working;
            summary.turn_started_at_ms = parse_timestamp_millis(timestamp);
        }
        Some("task_complete" | "turn_aborted") => {
            summary.lifecycle = CodexLifecycle::Idle;
            summary.turn_started_at_ms = None;
        }
        Some("thread_rolled_back") => {
            let turns = payload
                .get("num_turns")
                .and_then(Value::as_u64)
                .unwrap_or(1) as usize;
            rollback_messages(&mut summary.messages, turns);
            summary.lifecycle = CodexLifecycle::Idle;
            summary.turn_started_at_ms = None;
        }
        _ => {}
    }
}

fn response_item_value(value: Option<&Value>) -> String {
    let Some(value) = value else {
        return String::new();
    };
    if let Some(text) = value.as_str() {
        return serde_json::from_str::<Value>(text)
            .ok()
            .and_then(|parsed| serde_json::to_string_pretty(&parsed).ok())
            .unwrap_or_else(|| text.to_string());
    }
    serde_json::to_string_pretty(value).unwrap_or_default()
}

fn response_item_id(payload: &Value) -> &str {
    payload
        .get("call_id")
        .or_else(|| payload.get("id"))
        .and_then(Value::as_str)
        .unwrap_or("unknown")
}

fn response_item_content_text(content: &Value) -> Option<String> {
    match content {
        Value::String(text) => Some(text.clone()),
        Value::Array(blocks) => {
            let mut texts = Vec::new();
            for block in blocks {
                let text = match block {
                    Value::String(text) => Some(text.as_str()),
                    Value::Object(object) => {
                        let kind = object.get("type").and_then(Value::as_str);
                        let is_text_block = kind.is_none()
                            || matches!(
                                kind,
                                Some("input_text" | "output_text" | "text" | "refusal")
                            );
                        if is_text_block {
                            object.get("text").and_then(Value::as_str)
                        } else {
                            None
                        }
                    }
                    _ => None,
                };
                if let Some(text) = text.filter(|text| !text.is_empty()) {
                    texts.push(text);
                }
            }
            (!texts.is_empty()).then(|| texts.join("\n"))
        }
        Value::Object(object) => object
            .get("text")
            .and_then(Value::as_str)
            .map(str::to_string),
        _ => None,
    }
}

const CODEX_CONTEXT_PREFIXES: &[&str] = &[
    "<app-context>",
    "<recommended_plugins>",
    "<environment_context>",
    "<permissions instructions>",
    "<collaboration_mode>",
    "<apps_instructions>",
    "<plugins_instructions>",
    "<skills_instructions>",
    "# AGENTS.md instructions",
    "## Memory",
    "# Memory",
];

fn is_codex_context_message(content: &str) -> bool {
    let trimmed = content.trim_start();
    CODEX_CONTEXT_PREFIXES
        .iter()
        .any(|prefix| trimmed.starts_with(prefix))
}

fn response_item_title_candidate(payload: &Value, role: &str, content: &str) -> bool {
    if role != "user" {
        return false;
    }
    payload
        .get("internal_chat_message_metadata_passthrough")
        .and_then(|metadata| metadata.get("content_item_kinds"))
        .and_then(Value::as_array)
        .map(|kinds| {
            kinds
                .iter()
                .filter_map(Value::as_str)
                .any(|kind| kind == "user.text")
        })
        .unwrap_or(!is_codex_context_message(content))
}

/// Role and text of an `event_msg` `user_message` / `agent_message` payload.
///
/// Does not filter empty text; callers decide what to do with it.
pub(crate) fn event_message_text(payload: &Value) -> Option<(&'static str, &str)> {
    let role = match payload.get("type").and_then(Value::as_str)? {
        "user_message" => "user",
        "agent_message" => "assistant",
        _ => return None,
    };
    let content = payload.get("message").and_then(Value::as_str)?;
    Some((role, content))
}

pub(crate) fn response_item_message_text(payload: &Value) -> Option<(String, String, bool)> {
    if payload.get("type").and_then(Value::as_str) != Some("message") {
        return None;
    }
    let role = match payload.get("role").and_then(Value::as_str) {
        Some("user") => "user",
        Some("assistant") => "assistant",
        // Developer messages are runtime instructions, not user-facing
        // conversation content.
        _ => return None,
    };
    let content = response_item_content_text(payload.get("content")?)?;
    if content.trim().is_empty() {
        return None;
    }
    let title_candidate = response_item_title_candidate(payload, role, &content);
    Some((role.to_string(), content, title_candidate))
}

fn apply_response_item(
    summary: &mut CodexRolloutSummary,
    timestamp: &str,
    payload: &Value,
    capture_tool_messages: bool,
) {
    let Some(kind) = payload.get("type").and_then(Value::as_str) else {
        return;
    };
    let (message_type, role, content) = match kind {
        "message" => {
            let Some((role, content, title_candidate)) = response_item_message_text(payload) else {
                return;
            };
            push_codex_message(
                summary,
                timestamp,
                &role,
                if role == "user" {
                    MessageType::User
                } else {
                    MessageType::Assistant
                },
                content,
                !capture_tool_messages,
                title_candidate,
            );
            return;
        }
        _ if !capture_tool_messages => return,
        "function_call" | "custom_tool_call" => {
            let name = payload
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("tool");
            let details =
                response_item_value(payload.get("arguments").or_else(|| payload.get("input")));
            (
                MessageType::ToolUse,
                "tool_use",
                format!("[{name}] {} - {details}", response_item_id(payload)),
            )
        }
        "function_call_output" | "custom_tool_call_output" => {
            let output = response_item_value(payload.get("output"));
            (
                MessageType::ToolResult,
                "tool_result",
                format!("[Result] {}: {output}", response_item_id(payload)),
            )
        }
        "web_search_call" => {
            let details = response_item_value(payload.get("action"));
            (
                MessageType::ToolUse,
                "tool_use",
                format!("[web_search] {} - {details}", response_item_id(payload)),
            )
        }
        "tool_search_call" => {
            let details = response_item_value(payload.get("arguments"));
            (
                MessageType::ToolUse,
                "tool_use",
                format!("[tool_search] {} - {details}", response_item_id(payload)),
            )
        }
        "tool_search_output" => {
            let output = response_item_value(payload.get("tools"));
            (
                MessageType::ToolResult,
                "tool_result",
                format!("[Result] {}: {output}", response_item_id(payload)),
            )
        }
        "image_generation_call" => {
            let details = response_item_value(payload.get("revised_prompt"));
            (
                MessageType::ToolUse,
                "tool_use",
                format!(
                    "[image_generation] {} - {details}",
                    response_item_id(payload)
                ),
            )
        }
        _ => return,
    };
    push_codex_message(
        summary,
        timestamp,
        role,
        message_type,
        content,
        false,
        false,
    );
}

fn rollback_messages(messages: &mut Vec<CodexMessage>, turns: usize) {
    let mut users_removed = 0;
    while users_removed < turns {
        let Some(message) = messages.pop() else {
            break;
        };
        if message.role == "user" {
            users_removed += 1;
        }
    }
}

pub fn find_codex_conversation_with_progress(
    thread_id: &str,
    include_tools: bool,
    on_progress: &mut dyn FnMut(u64, u64),
) -> Result<Vec<CodexMessage>, String> {
    let home = dirs::home_dir().ok_or("Failed to get home directory")?;
    find_codex_conversation_under_with_progress(
        &super::codex_archive::default_sessions_root(&home),
        thread_id,
        include_tools,
        on_progress,
    )
}

pub(crate) fn find_codex_conversation_under_with_progress(
    sessions_root: &Path,
    thread_id: &str,
    include_tools: bool,
    on_progress: &mut dyn FnMut(u64, u64),
) -> Result<Vec<CodexMessage>, String> {
    let paths = resolve_thread_rollout_paths(sessions_root, thread_id);
    if paths.is_empty() {
        return Err(format!("Codex session {thread_id} not found"));
    }

    let mut source =
        CodexSessionSource::conversation_at_root(sessions_root.to_path_buf(), include_tools);
    let mut messages = Vec::new();
    let mut parsed_any = false;
    let mut last_error = None;
    let file_lens: Vec<u64> = paths
        .iter()
        .map(|path| rollout_file::content_len(path))
        .collect();
    let total = file_lens.iter().copied().fold(0, u64::saturating_add);
    on_progress(0, total);
    let mut read_acc = 0u64;
    for (path, file_len) in paths.into_iter().zip(file_lens) {
        match source.summary_for_with_progress(
            &path,
            Some(&mut |file_read, _file_total| {
                on_progress(read_acc.saturating_add(file_read.min(file_len)), total);
            }),
        ) {
            Ok(mut summary) => {
                parsed_any = true;
                messages.append(&mut summary.messages);
            }
            Err(error) => last_error = Some(error.to_string()),
        }
        read_acc = read_acc.saturating_add(file_len);
        on_progress(read_acc, total);
    }
    if !parsed_any {
        return Err(last_error.unwrap_or_else(|| format!("Codex session {thread_id} not found")));
    }
    sort_and_dedup_messages(&mut messages);
    Ok(messages)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;
    use std::io::Write;
    use std::time::Duration;
    use tempfile::TempDir;

    type Classified<'a> = (SessionSurface, AgentKind, Option<&'a str>);

    #[cfg(unix)]
    fn file_identity(metadata: &fs::Metadata) -> u64 {
        use std::os::unix::fs::MetadataExt;
        metadata.ino()
    }

    #[cfg(not(unix))]
    fn file_identity(_metadata: &fs::Metadata) -> u64 {
        0
    }

    fn find_codex_conversation_under(
        sessions_root: &Path,
        thread_id: &str,
        include_tools: bool,
    ) -> Result<Vec<CodexMessage>, String> {
        find_codex_conversation_under_with_progress(
            sessions_root,
            thread_id,
            include_tools,
            &mut |_, _| {},
        )
    }

    #[test]
    fn live_and_archive_session_meta_classifiers_pin_known_divergences() {
        // Pins today's MONITOR (apply_session_meta) vs HISTORY/COST
        // (codex_archive) split. Unifying the two classifiers needs an owner
        // decision; until then a change to either output must update this table.
        let rows: &[(&str, Classified, Classified)] = &[
            (
                r#"{"id":"a","source":"vscode","originator":"Codex Desktop"}"#,
                (SessionSurface::App, AgentKind::Root, Some("a")),
                (SessionSurface::App, AgentKind::Root, Some("a")),
            ),
            (
                r#"{"id":"a","source":"cli","originator":"codex-tui"}"#,
                (SessionSurface::Cli, AgentKind::Root, Some("a")),
                (SessionSurface::Cli, AgentKind::Root, Some("a")),
            ),
            (
                r#"{"id":"a","source":"vscode","originator":"Claude Code"}"#,
                (SessionSurface::Integration, AgentKind::Root, Some("a")),
                (SessionSurface::Integration, AgentKind::Root, Some("a")),
            ),
            (
                r#"{"id":"a","originator":"Codex Desktop","source":{"subagent":{"thread_spawn":{"parent_thread_id":"p"}}}}"#,
                (SessionSurface::App, AgentKind::Subagent, Some("a")),
                (SessionSurface::App, AgentKind::Subagent, Some("a")),
            ),
            (
                r#"{"id":"a","originator":"Codex Desktop","source":{"subagent":{"other":"guardian"}}}"#,
                (SessionSurface::App, AgentKind::Internal, Some("a")),
                (SessionSurface::App, AgentKind::Internal, Some("a")),
            ),
            // Divergence 1: live checks source before originator; the archive
            // checks a case-insensitive originator substring first.
            (
                r#"{"id":"a","source":"cli","originator":"Codex Desktop"}"#,
                (SessionSurface::Cli, AgentKind::Root, Some("a")),
                (SessionSurface::App, AgentKind::Root, Some("a")),
            ),
            // Divergence 2: appServer maps to integration only in the archive.
            (
                r#"{"id":"a","source":"appServer","originator":"other"}"#,
                (SessionSurface::Unknown, AgentKind::Root, Some("a")),
                (SessionSurface::Integration, AgentKind::Root, Some("a")),
            ),
            // Divergence 3: an unknown subagent shape is internal only in the
            // archive; live keeps it as root.
            (
                r#"{"id":"a","originator":"Codex Desktop","source":{"subagent":{"future_shape":{}}}}"#,
                (SessionSurface::App, AgentKind::Root, Some("a")),
                (SessionSurface::App, AgentKind::Internal, Some("a")),
            ),
            // Divergence 4: without `id`, only the archive falls back to
            // `session_id` for the thread id.
            (
                r#"{"session_id":"s","source":"cli","originator":"codex-tui"}"#,
                (SessionSurface::Cli, AgentKind::Root, None),
                (SessionSurface::Cli, AgentKind::Root, Some("s")),
            ),
        ];
        let directory = tempfile::tempdir().unwrap();
        for (index, (payload_json, expected_live, expected_archive)) in rows.iter().enumerate() {
            let payload: Value = serde_json::from_str(payload_json).unwrap();
            let mut summary = CodexRolloutSummary::default();
            apply_session_meta(&mut summary, "2026-07-13T01:00:00Z", &payload);
            let live_id = (!summary.thread_id.is_empty()).then_some(summary.thread_id.as_str());
            assert_eq!(
                (summary.surface, summary.agent_kind, live_id),
                *expected_live,
                "live classifier: {payload_json}"
            );

            let path = directory.path().join(format!("rollout-{index}.jsonl"));
            std::fs::write(
                &path,
                format!(
                    r#"{{"timestamp":"2026-07-13T01:00:00Z","type":"session_meta","payload":{payload_json}}}"#
                ),
            )
            .unwrap();
            let snapshot = super::super::codex_archive::scan_rollout(&path).unwrap();
            let archive_id =
                (!snapshot.thread_id.is_empty()).then_some(snapshot.thread_id.as_str());
            assert_eq!(
                (snapshot.surface, snapshot.agent_kind, archive_id),
                *expected_archive,
                "archive classifier: {payload_json}"
            );
        }
    }

    fn event(timestamp: &str, event_type: &str, payload: Value) -> String {
        ordered_event(timestamp, event_type, payload)
    }

    fn ordered_event(timestamp: &str, event_type: &str, payload: Value) -> String {
        format!(
            r#"{{"timestamp":{},"type":{},"payload":{}}}"#,
            serde_json::to_string(timestamp).unwrap(),
            serde_json::to_string(event_type).unwrap(),
            serde_json::to_string(&payload).unwrap()
        )
    }

    #[test]
    fn monitor_tracks_model_and_effort_from_the_latest_turn_context() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("rollout.jsonl");
        let mut source = CodexSessionSource::at_root(temp.path().to_path_buf());
        let first = event(
            "2026-07-13T00:00:00Z",
            "turn_context",
            serde_json::json!({"model": "gpt-6.1-sol", "effort": "high"}),
        );
        fs::write(&path, format!("{first}\n")).unwrap();
        let summary = source.summary_for(&path).unwrap();
        assert_eq!(summary.model.as_deref(), Some("gpt-6.1-sol"));
        assert_eq!(summary.reasoning_effort.as_deref(), Some("high"));

        let next = event(
            "2026-07-13T00:01:00Z",
            "turn_context",
            serde_json::json!({"model": "gpt-6.1-luna", "effort": null}),
        );
        use std::io::Write as _;
        let mut file = fs::OpenOptions::new().append(true).open(&path).unwrap();
        writeln!(file, "{next}").unwrap();
        let summary = source.summary_for(&path).unwrap();
        assert_eq!(summary.model.as_deref(), Some("gpt-6.1-luna"));
        assert_eq!(summary.reasoning_effort, None);
    }

    #[test]
    fn monitor_tracks_the_start_of_each_active_turn() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("rollout.jsonl");
        let mut source = CodexSessionSource::at_root(temp.path().to_path_buf());
        let first = "2026-07-13T00:00:00Z";
        let second = "2026-07-13T00:02:00Z";
        let mut file = fs::File::create(&path).unwrap();

        for (timestamp, kind, expected) in [
            (first, "task_started", parse_timestamp_millis(first)),
            (
                "2026-07-13T00:00:30Z",
                "token_count",
                parse_timestamp_millis(first),
            ),
            ("2026-07-13T00:01:00Z", "task_complete", None),
            (second, "task_started", parse_timestamp_millis(second)),
            ("2026-07-13T00:03:00Z", "turn_aborted", None),
        ] {
            use std::io::Write as _;
            let line = event(timestamp, "event_msg", serde_json::json!({"type": kind}));
            writeln!(file, "{line}").unwrap();
            let summary = source.summary_for(&path).unwrap();
            assert_eq!(summary.turn_started_at_ms, expected, "{kind}");
        }
    }

    fn root_fixture(source: Value, originator: &str) -> Vec<String> {
        vec![
            event(
                "2026-07-13T00:00:00Z",
                "session_meta",
                serde_json::json!({
                    "id": "root-id", "cwd": "/tmp/project", "source": source,
                    "originator": originator
                }),
            ),
            event(
                "2026-07-13T00:00:01Z",
                "event_msg",
                serde_json::json!({"type": "user_message", "message": "hello"}),
            ),
            event(
                "2026-07-13T00:00:02Z",
                "event_msg",
                serde_json::json!({"type": "task_started"}),
            ),
        ]
    }

    fn write_lines(path: &Path, lines: &[String], final_newline: bool) {
        let mut file = File::create(path).unwrap();
        for (index, line) in lines.iter().enumerate() {
            if index > 0 {
                writeln!(file).unwrap();
            }
            write!(file, "{line}").unwrap();
        }
        if final_newline {
            writeln!(file).unwrap();
        }
    }

    fn set_modified_age(path: &Path, wall_now: SystemTime, age: Duration) {
        let modified = wall_now.checked_sub(age).unwrap();
        File::options()
            .write(true)
            .open(path)
            .unwrap()
            .set_times(std::fs::FileTimes::new().set_modified(modified))
            .unwrap();
    }

    fn session_ids(sessions: &[DetectedSession]) -> HashSet<&str> {
        sessions
            .iter()
            .filter_map(|session| session.session_id.as_deref())
            .collect()
    }

    #[test]
    fn codex_thread_title_index_uses_latest_valid_record() {
        let titles = parse_codex_thread_titles(
            r#"
            {"id":"session-a","thread_name":"old title","updated_at":"2026-09-02T01:00:00Z"}
            not-json
            {"id":"session-b","thread_name":"  Keep this title  "}
            {"id":"session-a","thread_name":"new title","updated_at":"2026-09-02T02:00:00Z"}
            {"id":"session-b","thread_name":""}
            "#,
        );

        assert_eq!(titles.get("session-a"), Some(&"new title".to_string()));
        assert!(!titles.contains_key("session-b"));
    }

    #[test]
    fn parses_app_and_cli_roots() {
        let temp = TempDir::new().unwrap();
        let app = temp.path().join("app.jsonl");
        let cli = temp.path().join("cli.jsonl");
        write_lines(
            &app,
            &root_fixture(Value::String("vscode".into()), "Codex Desktop"),
            true,
        );
        write_lines(
            &cli,
            &root_fixture(Value::String("cli".into()), "codex-tui"),
            true,
        );
        let mut source = CodexSessionSource::at_root(temp.path().to_path_buf());
        assert_eq!(
            source.summary_for(&app).unwrap().surface,
            SessionSurface::App
        );
        assert_eq!(
            source.summary_for(&cli).unwrap().surface,
            SessionSurface::Cli
        );
    }

    #[test]
    fn parses_spawned_guardian_review_and_integration_sources() {
        let mut spawned = CodexRolloutSummary::default();
        apply_session_meta(
            &mut spawned,
            "2026-07-13T00:00:00Z",
            &serde_json::json!({
                "id": "child", "cwd": "/tmp", "originator": "Codex Desktop",
                "session_id": "root", "source": {"subagent": {"thread_spawn": {
                    "parent_thread_id": "parent", "agent_path": "/root/a",
                    "agent_nickname": "Ada", "agent_role": "reviewer"
                }}}
            }),
        );
        assert_eq!(spawned.agent_kind, AgentKind::Subagent);
        assert_eq!(spawned.parent_thread_id.as_deref(), Some("parent"));
        assert_eq!(spawned.root_session_id.as_deref(), Some("root"));

        let mut guardian = CodexRolloutSummary::default();
        apply_session_meta(
            &mut guardian,
            "2026-07-13T00:00:00Z",
            &serde_json::json!({
                "id": "g", "cwd": "/tmp", "originator": "Codex Desktop",
                "source": {"subagent": {"other": "guardian"}}
            }),
        );
        assert_eq!(guardian.agent_kind, AgentKind::Internal);
        assert_eq!(guardian.internal_kind.as_deref(), Some("guardian"));

        let mut review = CodexRolloutSummary::default();
        apply_session_meta(
            &mut review,
            "2026-07-13T00:00:00Z",
            &serde_json::json!({
                "id": "r", "cwd": "/tmp", "originator": "codex_exec",
                "source": {"subagent": "review"}
            }),
        );
        assert_eq!(review.agent_kind, AgentKind::Internal);
        assert_eq!(review.internal_kind.as_deref(), Some("review"));

        assert_eq!(
            classify_surface(&Value::String("exec".into()), "Claude Code"),
            SessionSurface::Integration
        );
    }

    #[test]
    fn lifecycle_complete_aborted_and_rollback_are_ordered() {
        let mut summary = CodexRolloutSummary::default();
        for kind in [
            "task_started",
            "task_complete",
            "task_started",
            "turn_aborted",
        ] {
            apply_event_message(&mut summary, "", &serde_json::json!({"type": kind}), false);
        }
        assert_eq!(summary.lifecycle, CodexLifecycle::Idle);
        for (role, message) in [
            ("user_message", "one"),
            ("agent_message", "answer"),
            ("user_message", "two"),
        ] {
            apply_event_message(
                &mut summary,
                "",
                &serde_json::json!({"type": role, "message": message}),
                false,
            );
        }
        apply_event_message(
            &mut summary,
            "",
            &serde_json::json!({"type": "thread_rolled_back", "num_turns": 1}),
            false,
        );
        assert_eq!(summary.messages.len(), 2);
        assert_eq!(summary.lifecycle, CodexLifecycle::Idle);
    }

    #[test]
    fn a_stored_cache_entry_is_a_hit_for_the_same_file_and_grows_with_it() {
        let temp = TempDir::new().unwrap();
        let path = temp.path().join("rollout-test.jsonl");
        let lines = root_fixture(Value::String("cli".into()), "codex-tui");
        write_lines(&path, &lines[..2], true);
        let mut first = CodexSessionSource::at_root(temp.path().to_path_buf());
        let built = first.summary_for(&path).unwrap();
        let stored = first.stored_rollouts();
        if !FileVersion::read(&path)
            .unwrap()
            .supports_unchanged_fast_path()
        {
            assert!(stored.is_empty(), "a weak stamp is not stored");
            return;
        }
        assert_eq!(stored.len(), 1);

        // Through JSON, as the store keeps it, into another source.
        let text = serde_json::to_string(&stored).unwrap();
        let stored: Vec<StoredRollout> = serde_json::from_str(&text).unwrap();
        let mut later = CodexSessionSource::at_root(temp.path().to_path_buf());
        later.seed_cache(stored);
        let summary = later.summary_for(&path).unwrap();
        assert_eq!(later.parse_count, 0, "the same file is not read again");
        assert_eq!(format!("{summary:?}"), format!("{built:?}"));

        // The file grew: only the new line is read, on top of the stored part.
        let mut file = fs::OpenOptions::new().append(true).open(&path).unwrap();
        writeln!(file, "{}", lines[2]).unwrap();
        drop(file);
        let grown = later.summary_for(&path).unwrap();
        assert_eq!(later.parse_count, 1);
        assert_eq!(later.reset_count, 0, "the stored prefix is kept");
        let mut scratch = CodexSessionSource::at_root(temp.path().to_path_buf());
        assert_eq!(
            format!("{grown:?}"),
            format!("{:?}", scratch.summary_for(&path).unwrap())
        );

        // Another file at the same path: the stored entry is not used.
        let stored = later.stored_rollouts();
        fs::remove_file(&path).unwrap();
        write_lines(&path, &lines[..1], true);
        let mut replaced = CodexSessionSource::at_root(temp.path().to_path_buf());
        replaced.seed_cache(stored);
        let summary = replaced.summary_for(&path).unwrap();
        assert_eq!(replaced.reset_count, 1);
        assert!(summary.messages.is_empty());
    }

    #[test]
    fn incremental_cache_handles_hits_partial_lines_and_truncation() {
        let temp = TempDir::new().unwrap();
        let path = temp.path().join("rollout-test.jsonl");
        let lines = root_fixture(Value::String("cli".into()), "codex-tui");
        write_lines(&path, &lines[..2], true);
        let mut source = CodexSessionSource::at_root(temp.path().to_path_buf());
        assert_eq!(source.summary_for(&path).unwrap().messages.len(), 1);
        assert_eq!(source.parse_count, 1);
        assert_eq!(source.summary_for(&path).unwrap().messages.len(), 1);
        assert_eq!(source.parse_count, 1, "unchanged files must be cache hits");

        let partial = event(
            "2026-07-13T00:00:03Z",
            "event_msg",
            serde_json::json!({"type":"agent_message","message":"partial"}),
        );
        let split = partial.len() / 2;
        let mut file = fs::OpenOptions::new().append(true).open(&path).unwrap();
        write!(file, "{}", &partial[..split]).unwrap();
        drop(file);
        assert_eq!(source.summary_for(&path).unwrap().messages.len(), 1);
        let mut file = fs::OpenOptions::new().append(true).open(&path).unwrap();
        writeln!(file, "{}", &partial[split..]).unwrap();
        drop(file);
        assert_eq!(source.summary_for(&path).unwrap().messages.len(), 2);

        write_lines(&path, &lines[..1], true);
        assert_eq!(source.summary_for(&path).unwrap().messages.len(), 0);

        let mut file = fs::OpenOptions::new().append(true).open(&path).unwrap();
        writeln!(file, "{{not-json}}").unwrap();
        writeln!(
            file,
            "{}",
            event(
                "2026-07-13T00:00:04Z",
                "event_msg",
                serde_json::json!({"type":"agent_message","message":"recovered"}),
            )
        )
        .unwrap();
        drop(file);
        let summary = source.summary_for(&path).unwrap();
        assert_eq!(summary.messages.len(), 1);
        assert_eq!(summary.latest_message(), Some("recovered"));
        assert_eq!(summary.last_timestamp, "2026-07-13T00:00:04Z");
    }

    #[test]
    fn same_length_rewrite_with_preserved_mtime_is_not_a_cache_hit() {
        let temp = TempDir::new().unwrap();
        let path = temp.path().join("rollout-same-length.jsonl");
        let meta = event(
            "2026-07-13T00:00:00Z",
            "session_meta",
            serde_json::json!({
                "id":"same-length", "cwd":"/tmp/project", "source":"cli",
                "originator":"codex-tui"
            }),
        );
        let old = event(
            "2026-07-13T00:00:01Z",
            "event_msg",
            serde_json::json!({"type":"user_message","message":"old prompt"}),
        );
        let fresh = event(
            "2026-07-13T00:00:01Z",
            "event_msg",
            serde_json::json!({"type":"user_message","message":"new prompt"}),
        );
        assert_eq!(old.len(), fresh.len());
        write_lines(&path, &[meta.clone(), old], true);
        let original_modified = fs::metadata(&path).unwrap().modified().unwrap();

        let mut source = CodexSessionSource::at_root(temp.path().to_path_buf());
        assert_eq!(
            source.summary_for(&path).unwrap().first_prompt(),
            Some("old prompt")
        );

        write_lines(&path, &[meta, fresh], true);
        let file = fs::OpenOptions::new().write(true).open(&path).unwrap();
        file.set_modified(original_modified).unwrap();
        drop(file);

        assert_eq!(
            source.summary_for(&path).unwrap().first_prompt(),
            Some("new prompt")
        );
    }

    #[test]
    fn small_append_reuses_cached_prefix_without_resetting() {
        let temp = TempDir::new().unwrap();
        let path = temp.path().join("rollout-small.jsonl");
        let lines = root_fixture(Value::String("cli".into()), "codex-tui");
        write_lines(&path, &lines, true);
        assert!(fs::metadata(&path).unwrap().len() < FILE_SIGNATURE_SAMPLE_BYTES);

        let mut source = CodexSessionSource::at_root(temp.path().to_path_buf());
        assert_eq!(source.summary_for(&path).unwrap().messages.len(), 1);
        assert_eq!(source.reset_count, 1);

        let appended = event(
            "2026-07-13T00:00:03Z",
            "event_msg",
            serde_json::json!({"type":"agent_message","message":"appended"}),
        );
        let mut file = fs::OpenOptions::new().append(true).open(&path).unwrap();
        writeln!(file, "{appended}").unwrap();
        drop(file);

        let summary = source.summary_for(&path).unwrap();
        assert_eq!(summary.messages.len(), 2);
        assert_eq!(summary.latest_message(), Some("appended"));
        assert_eq!(
            source.reset_count, 1,
            "a small append must not reparse the prefix"
        );
    }

    #[test]
    fn middle_same_inode_rewrite_that_grows_discards_stale_summary() {
        let temp = TempDir::new().unwrap();
        let path = temp.path().join("rollout-middle-rewrite.jsonl");
        let old_middle = "old-middle-".to_string() + &"m".repeat(5000);
        let new_middle = "new-middle-".to_string() + &"n".repeat(5000);
        let lines = vec![
            event(
                "2026-07-13T00:00:00Z",
                "session_meta",
                serde_json::json!({
                    "id":"middle-rewrite", "cwd":"/tmp/project", "source":"cli",
                    "originator":"codex-tui"
                }),
            ),
            event(
                "2026-07-13T00:00:01Z",
                "prefix_padding",
                serde_json::json!({"padding":"p".repeat(6000)}),
            ),
            event(
                "2026-07-13T00:00:02Z",
                "event_msg",
                serde_json::json!({"type":"user_message","message":old_middle.clone()}),
            ),
            event(
                "2026-07-13T00:00:03Z",
                "suffix_padding",
                serde_json::json!({"padding":"s".repeat(6000)}),
            ),
            event(
                "2026-07-13T00:00:04Z",
                "event_msg",
                serde_json::json!({"type":"task_complete"}),
            ),
        ];
        write_lines(&path, &lines, true);

        let old_middle_preview = truncate_monitor_message(&old_middle);
        let new_middle_preview = truncate_monitor_message(&new_middle);
        let mut source = CodexSessionSource::at_root(temp.path().to_path_buf());
        let old_summary = source.summary_for(&path).unwrap();
        assert_eq!(old_summary.first_prompt().unwrap(), old_middle_preview);
        let old_length = fs::metadata(&path).unwrap().len();
        let old_inode = file_identity(&fs::metadata(&path).unwrap());

        let mut rewritten = fs::read(&path).unwrap();
        let old_middle_offset = rewritten
            .windows(old_middle.len())
            .position(|window| window == old_middle.as_bytes())
            .unwrap();
        assert!(old_middle_offset as u64 >= FILE_SIGNATURE_SAMPLE_BYTES);
        assert!(
            old_length - (old_middle_offset + old_middle.len()) as u64
                >= FILE_SIGNATURE_SAMPLE_BYTES
        );
        rewritten[old_middle_offset..old_middle_offset + old_middle.len()]
            .copy_from_slice(new_middle.as_bytes());
        assert_eq!(rewritten.len() as u64, old_length);
        let mut file = fs::OpenOptions::new()
            .write(true)
            .truncate(true)
            .open(&path)
            .unwrap();
        file.write_all(&rewritten).unwrap();
        writeln!(
            file,
            "{}",
            event(
                "2026-07-13T00:00:05Z",
                "event_msg",
                serde_json::json!({"type":"agent_message","message":"growth"}),
            )
        )
        .unwrap();
        drop(file);

        let metadata = fs::metadata(&path).unwrap();
        assert!(metadata.len() > old_length);
        assert_eq!(file_identity(&metadata), old_inode);
        let summary = source.summary_for(&path).unwrap();
        assert_eq!(summary.first_prompt().unwrap(), new_middle_preview);
        assert!(!summary
            .messages
            .iter()
            .any(|message| message.content == old_middle_preview));
        assert_eq!(summary.latest_message(), Some("growth"));
        assert_eq!(source.reset_count, 2);
    }

    #[test]
    fn same_inode_replacement_that_grows_discards_stale_summary() {
        let temp = TempDir::new().unwrap();
        let path = temp.path().join("rollout-replaced.jsonl");
        let original = root_fixture(Value::String("cli".into()), "codex-tui");
        write_lines(&path, &original, true);
        let mut source = CodexSessionSource::at_root(temp.path().to_path_buf());
        let original_summary = source.summary_for(&path).unwrap();
        let original_metadata = fs::metadata(&path).unwrap();

        let replacement = vec![
            event(
                "2026-07-13T01:00:00Z",
                "session_meta",
                serde_json::json!({
                    "id":"replacement-id", "cwd":"/tmp/project", "source":"cli",
                    "originator":"codex-tui"
                }),
            ),
            event(
                "2026-07-13T01:00:01Z",
                "event_msg",
                serde_json::json!({
                    "type":"user_message",
                    "message":"replacement prompt with a longer body than before"
                }),
            ),
            event(
                "2026-07-13T01:00:02Z",
                "event_msg",
                serde_json::json!({"type":"task_started"}),
            ),
        ];
        write_lines(&path, &replacement, true);
        let replacement_metadata = fs::metadata(&path).unwrap();
        assert!(replacement_metadata.len() > original_metadata.len());
        assert_eq!(
            file_identity(&original_metadata),
            file_identity(&replacement_metadata),
            "the fixture must exercise a same-inode rewrite"
        );

        let summary = source.summary_for(&path).unwrap();
        assert_ne!(summary.thread_id, original_summary.thread_id);
        assert_eq!(summary.thread_id, "replacement-id");
        assert_eq!(
            summary.first_prompt(),
            Some("replacement prompt with a longer body than before")
        );
        assert!(!summary
            .messages
            .iter()
            .any(|message| message.content == "hello"));
    }

    #[test]
    fn day_candidates_include_today_and_yesterday_across_midnight() {
        let source = CodexSessionSource::at_root(PathBuf::from("/sessions"));
        let now = Local
            .with_ymd_and_hms(2026, 7, 13, 0, 0, 1)
            .single()
            .unwrap();
        let dirs = source.candidate_day_dirs_at(now);
        assert!(dirs[0].ends_with("2026/07/13"));
        assert!(dirs[1].ends_with("2026/07/12"));
    }

    #[test]
    fn discovery_does_not_parse_rollouts_older_than_visible_working_ceiling() {
        let temp = TempDir::new().unwrap();
        let now = Local::now();
        let wall_now = SystemTime::now();
        let day = temp.path().join(now.format("%Y/%m/%d").to_string());
        fs::create_dir_all(&day).unwrap();

        let recent = day.join("rollout-recent.jsonl");
        write_lines(
            &recent,
            &[
                event(
                    "2026-07-13T00:00:00Z",
                    "session_meta",
                    serde_json::json!({"id":"recent","cwd":"/tmp/project","source":"cli","originator":"codex-tui"}),
                ),
                event(
                    "2026-07-13T00:00:01Z",
                    "event_msg",
                    serde_json::json!({"type":"task_started"}),
                ),
            ],
            true,
        );
        set_modified_age(&recent, wall_now, Duration::from_secs(60));

        const STALE_ID: &str = "019f58e8-afcb-7681-bf1b-585420b500c3";
        let stale = day.join(format!("rollout-stale-{STALE_ID}.jsonl"));
        write_lines(
            &stale,
            &[
                event(
                    "2026-07-13T00:00:00Z",
                    "session_meta",
                    serde_json::json!({"id":STALE_ID,"cwd":"/tmp/project","source":"cli","originator":"codex-tui"}),
                ),
                event(
                    "2026-07-13T00:00:01Z",
                    "event_msg",
                    serde_json::json!({"type":"task_started"}),
                ),
            ],
            true,
        );
        set_modified_age(
            &stale,
            wall_now,
            Duration::from_secs(WORKING_FRESHNESS_SECS + 1),
        );

        let mut source = CodexSessionSource::at_root(temp.path().to_path_buf());
        let (sessions, _) = source.detect_at_with_clock(now, wall_now).unwrap();

        assert_eq!(session_ids(&sessions), HashSet::from(["recent"]));
        assert_eq!(
            source.parse_count, 1,
            "stale rollout content must not be parsed"
        );
        assert!(source.archive_index.contains_key(STALE_ID));
    }

    #[test]
    fn monitor_compacts_message_content_but_conversation_keeps_full_text() {
        let temp = TempDir::new().unwrap();
        let path = temp.path().join("rollout-long.jsonl");
        let long_message = "x".repeat(32 * 1024);
        write_lines(
            &path,
            &[
                event(
                    "2026-07-13T00:00:00Z",
                    "session_meta",
                    serde_json::json!({"id":"long","cwd":"/tmp/project","source":"cli","originator":"codex-tui"}),
                ),
                event(
                    "2026-07-13T00:00:01Z",
                    "event_msg",
                    serde_json::json!({"type":"agent_message","message":long_message}),
                ),
            ],
            true,
        );

        let mut monitor = CodexSessionSource::at_root(temp.path().to_path_buf());
        let monitor_summary = monitor.summary_for(&path).unwrap();
        assert_eq!(
            monitor_summary.latest_message().unwrap().chars().count(),
            MONITOR_MESSAGE_CHARS + 3
        );
        assert!(monitor_summary.latest_message().unwrap().ends_with("..."));

        let mut conversation =
            CodexSessionSource::conversation_at_root(temp.path().to_path_buf(), false);
        let conversation_summary = conversation.summary_for(&path).unwrap();
        assert_eq!(
            conversation_summary.latest_message().unwrap(),
            "x".repeat(32 * 1024)
        );

        let unicode = "🦀".repeat(MONITOR_MESSAGE_CHARS + 10);
        let mut unicode_summary = CodexRolloutSummary::default();
        apply_rollout_event(
            &mut unicode_summary,
            &serde_json::json!({
                "timestamp":"2026-07-13T00:00:02Z", "type":"event_msg",
                "payload":{"type":"agent_message","message":unicode}
            }),
        );
        let compacted = unicode_summary.latest_message().unwrap();
        assert_eq!(compacted.chars().count(), MONITOR_MESSAGE_CHARS + 3);
        assert_eq!(
            compacted.strip_suffix("...").unwrap().chars().count(),
            MONITOR_MESSAGE_CHARS
        );
        assert!(compacted
            .strip_suffix("...")
            .unwrap()
            .chars()
            .all(|character| character == '🦀'));
    }

    #[test]
    fn filtered_valid_records_still_update_activity_timestamp() {
        let temp = TempDir::new().unwrap();
        let path = temp.path().join("rollout-filtered.jsonl");
        write_lines(
            &path,
            &[
                event(
                    "2026-07-13T00:00:00Z",
                    "session_meta",
                    serde_json::json!({"id":"filtered","cwd":"/tmp/project","source":"cli","originator":"codex-tui"}),
                ),
                event(
                    "2026-07-13T00:00:01Z",
                    "response_item",
                    serde_json::json!({
                        "type":"message", "role":"assistant",
                        "content":[{"type":"output_text","text":"large duplicate"}]
                    }),
                ),
                event(
                    "2026-07-13T00:00:02Z",
                    "token_count",
                    serde_json::json!({"info":{"input_tokens":999999}}),
                ),
            ],
            true,
        );

        let mut source = CodexSessionSource::at_root(temp.path().to_path_buf());
        let summary = source.summary_for(&path).unwrap();
        assert_eq!(summary.last_timestamp, "2026-07-13T00:00:02Z");
        assert_eq!(summary.messages.len(), 1);
        assert_eq!(summary.latest_message(), Some("large duplicate"));
    }

    #[test]
    fn monitor_skips_oversized_ignored_records_without_retaining_the_body() {
        let temp = TempDir::new().unwrap();
        let path = temp.path().join("rollout-oversized-ignored.jsonl");
        write_lines(
            &path,
            &[
                event(
                    "2026-07-13T00:00:00Z",
                    "session_meta",
                    serde_json::json!({"id":"oversized","cwd":"/tmp/project","source":"cli","originator":"codex-tui"}),
                ),
                event(
                    "2026-07-13T00:00:01Z",
                    "response_item",
                    serde_json::json!({
                        "type":"reasoning",
                        "encrypted_content":"r".repeat(128 * 1024)
                    }),
                ),
                event(
                    "2026-07-13T00:00:02Z",
                    "event_msg",
                    serde_json::json!({"type":"task_started"}),
                ),
            ],
            true,
        );

        let mut source = CodexSessionSource::at_root(temp.path().to_path_buf());
        let summary = source.summary_for(&path).unwrap();
        assert_eq!(summary.last_timestamp, "2026-07-13T00:00:02Z");
        assert!(summary.messages.is_empty());
        assert_eq!(
            source.cache.get(&path).unwrap().offset,
            fs::metadata(&path).unwrap().len()
        );
    }

    #[test]
    fn monitor_header_peek_consumes_one_record_and_preserves_offsets() {
        let temp = TempDir::new().unwrap();
        let path = temp.path().join("rollout-header-peek.jsonl");
        let ignored = ordered_event(
            "2026-07-13T00:00:00Z",
            "response_item",
            serde_json::json!({
                "type":"reasoning",
                "encrypted_content":"r".repeat(32 * 1024)
            }),
        );
        let relevant = ordered_event(
            "2026-07-13T00:00:01Z",
            "event_msg",
            serde_json::json!({"type":"task_started"}),
        );
        write_lines(&path, &[ignored.clone(), relevant.clone()], true);
        let first_line = format!("{ignored}\n");
        let second_line = format!("{relevant}\n");

        let mut reader = BufReader::new(File::open(&path).unwrap());
        let first = read_monitor_line(&mut reader, FNV_OFFSET_BASIS).unwrap();
        assert!(first.complete);
        assert_eq!(first.bytes_read, first_line.len() as u64);
        assert_eq!(
            first
                .header
                .as_ref()
                .and_then(|header| header.event_type.as_deref()),
            Some("response_item")
        );
        assert!(first.line.is_none());

        let second = read_monitor_line(&mut reader, first.logical_prefix_hash).unwrap();
        assert!(second.complete);
        assert_eq!(second.bytes_read, second_line.len() as u64);
        assert_eq!(
            second
                .header
                .as_ref()
                .and_then(|header| header.event_type.as_deref()),
            Some("event_msg")
        );
        assert_eq!(second.line.as_deref(), Some(second_line.as_bytes()));
        assert_eq!(
            first.bytes_read + second.bytes_read,
            fs::metadata(&path).unwrap().len()
        );
        assert_eq!(
            second.logical_prefix_hash,
            hash_bytes(
                hash_bytes(FNV_OFFSET_BASIS, first_line.as_bytes()),
                second_line.as_bytes()
            )
        );
    }

    #[test]
    fn duplicate_live_rollouts_merge_into_the_newest_thread_state() {
        let temp = TempDir::new().unwrap();
        let now = Local::now();
        let day = temp.path().join(now.format("%Y/%m/%d").to_string());
        fs::create_dir_all(&day).unwrap();
        let old_path = day.join("rollout-2026-07-13T00-00-00-duplicate.jsonl");
        write_lines(
            &old_path,
            &[
                event(
                    "2026-07-13T00:00:00Z",
                    "session_meta",
                    serde_json::json!({"id":"duplicate","cwd":"/tmp/project","source":"cli","originator":"codex-tui"}),
                ),
                event(
                    "2026-07-13T00:00:01Z",
                    "event_msg",
                    serde_json::json!({"type":"user_message","message":"older prompt"}),
                ),
                event(
                    "2026-07-13T00:00:02Z",
                    "event_msg",
                    serde_json::json!({"type":"task_complete"}),
                ),
            ],
            true,
        );
        let new_path = day.join("rollout-2026-07-13T01-00-00-duplicate.jsonl");
        write_lines(
            &new_path,
            &[
                event(
                    "2026-07-13T01:00:00Z",
                    "session_meta",
                    serde_json::json!({"id":"duplicate","cwd":"/tmp/project","source":"cli","originator":"codex-tui"}),
                ),
                event(
                    "2026-07-13T01:00:01Z",
                    "event_msg",
                    serde_json::json!({"type":"user_message","message":"newer prompt"}),
                ),
                event(
                    "2026-07-13T01:00:02Z",
                    "event_msg",
                    serde_json::json!({"type":"task_started"}),
                ),
            ],
            true,
        );

        let wall_now = SystemTime::now();
        set_modified_age(&old_path, wall_now, Duration::from_secs(60));
        set_modified_age(&new_path, wall_now, Duration::from_secs(1));
        let mut source = CodexSessionSource::at_root(temp.path().to_path_buf());
        let (sessions, _) = source.detect_at_with_clock(now, wall_now).unwrap();

        assert_eq!(sessions.len(), 1);
        let summary = sessions[0].codex_summary.as_ref().unwrap();
        assert_eq!(summary.lifecycle, CodexLifecycle::Working);
        assert_eq!(summary.messages.len(), 2);
        assert_eq!(summary.latest_message(), Some("newer prompt"));
    }

    #[test]
    fn discovers_recently_modified_rollout_in_old_creation_directory() {
        let temp = TempDir::new().unwrap();
        let old_day = temp.path().join("2025/01/02");
        fs::create_dir_all(&old_day).unwrap();
        let path =
            old_day.join("rollout-2025-01-02T00-00-00-019f58e8-afcb-7681-bf1b-585420b500c3.jsonl");
        let mut lines = root_fixture(Value::String("cli".into()), "codex-tui");
        lines.push(event(
            "2026-07-13T00:00:03Z",
            "event_msg",
            serde_json::json!({"type":"task_complete"}),
        ));
        write_lines(&path, &lines, true);

        let mut source = CodexSessionSource::at_root(temp.path().to_path_buf());
        let (sessions, _) = source
            .detect_at_with_clock(Local::now(), SystemTime::now())
            .unwrap();
        assert!(session_ids(&sessions).contains("root-id"));
    }

    #[test]
    fn retains_idle_root_beyond_ninety_seconds_with_finite_ceiling() {
        let temp = TempDir::new().unwrap();
        let now = Local::now();
        let wall_now = SystemTime::now();
        let day = temp.path().join(now.format("%Y/%m/%d").to_string());
        fs::create_dir_all(&day).unwrap();
        let path = day.join("rollout-idle-root.jsonl");
        let mut lines = root_fixture(Value::String("vscode".into()), "Codex Desktop");
        lines.push(event(
            "2026-07-13T00:00:03Z",
            "event_msg",
            serde_json::json!({"type":"task_complete"}),
        ));
        write_lines(&path, &lines, true);
        set_modified_age(&path, wall_now, Duration::from_secs(5 * 60));

        let mut source = CodexSessionSource::at_root(temp.path().to_path_buf());
        let (sessions, _) = source.detect_at_with_clock(now, wall_now).unwrap();
        assert!(session_ids(&sessions).contains("root-id"));
    }

    #[test]
    fn retains_long_working_turn() {
        let temp = TempDir::new().unwrap();
        let now = Local::now();
        let wall_now = SystemTime::now();
        let day = temp.path().join(now.format("%Y/%m/%d").to_string());
        fs::create_dir_all(&day).unwrap();
        let path = day.join("rollout-working-root.jsonl");
        write_lines(
            &path,
            &root_fixture(Value::String("cli".into()), "codex-tui"),
            true,
        );
        set_modified_age(&path, wall_now, Duration::from_secs(30 * 60));

        let mut source = CodexSessionSource::at_root(temp.path().to_path_buf());
        let (sessions, _) = source.detect_at_with_clock(now, wall_now).unwrap();
        assert!(session_ids(&sessions).contains("root-id"));
    }

    #[test]
    fn active_child_pins_stale_root_but_not_forever() {
        const ROOT: &str = "019f58e8-afcb-7681-bf1b-585420b500c3";
        const CHILD: &str = "019f5986-4549-79e1-a409-0d09dcb7044c";
        let temp = TempDir::new().unwrap();
        let now = Local::now();
        let wall_now = SystemTime::now();
        let day = temp.path().join(now.format("%Y/%m/%d").to_string());
        fs::create_dir_all(&day).unwrap();
        let root_path = day.join(format!("rollout-2026-07-13T00-00-00-{ROOT}.jsonl"));
        write_lines(
            &root_path,
            &[
                event(
                    "2026-07-13T00:00:00Z",
                    "session_meta",
                    serde_json::json!({"id":ROOT,"cwd":"/tmp/project","source":"vscode","originator":"Codex Desktop"}),
                ),
                event(
                    "2026-07-13T00:00:01Z",
                    "event_msg",
                    serde_json::json!({"type":"task_complete"}),
                ),
            ],
            true,
        );
        set_modified_age(&root_path, wall_now, Duration::from_secs(2 * 60 * 60));
        let child_path = day.join(format!("rollout-2026-07-13T01-00-00-{CHILD}.jsonl"));
        write_lines(
            &child_path,
            &[
                event(
                    "2026-07-13T01:00:00Z",
                    "session_meta",
                    serde_json::json!({
                        "id":CHILD,"session_id":ROOT,"cwd":"/tmp/project",
                        "originator":"Codex Desktop","source":{"subagent":{"thread_spawn":{
                            "parent_thread_id":ROOT,"depth":1,"agent_path":"/root/child"
                        }}}
                    }),
                ),
                event(
                    "2026-07-13T01:00:01Z",
                    "event_msg",
                    serde_json::json!({"type":"task_started"}),
                ),
            ],
            true,
        );

        let mut source = CodexSessionSource::at_root(temp.path().to_path_buf());
        let (sessions, _) = source.detect_at_with_clock(now, wall_now).unwrap();
        let ids = session_ids(&sessions);
        assert!(ids.contains(ROOT));
        assert!(ids.contains(CHILD));

        set_modified_age(
            &root_path,
            wall_now,
            Duration::from_secs(LINKED_PARENT_CEILING_SECS + 1),
        );
        let mut source = CodexSessionSource::at_root(temp.path().to_path_buf());
        let (sessions, _) = source.detect_at_with_clock(now, wall_now).unwrap();
        assert!(!session_ids(&sessions).contains(ROOT));
    }

    #[test]
    fn active_child_keeps_all_linked_parent_fragments_within_ceiling() {
        const ROOT: &str = "019f58e8-afcb-7681-bf1b-585420b500c3";
        const CHILD: &str = "019f5986-4549-79e1-a409-0d09dcb7044c";
        let temp = TempDir::new().unwrap();
        let now = Local::now();
        let wall_now = SystemTime::now();
        let day = temp.path().join(now.format("%Y/%m/%d").to_string());
        fs::create_dir_all(&day).unwrap();

        let first_parent = day.join(format!("rollout-2026-07-13T00-00-00-{ROOT}.jsonl"));
        write_lines(
            &first_parent,
            &[
                event(
                    "2026-07-13T00:00:00Z",
                    "session_meta",
                    serde_json::json!({"id":ROOT,"cwd":"/tmp/project","source":"cli","originator":"codex-tui"}),
                ),
                event(
                    "2026-07-13T00:00:01Z",
                    "event_msg",
                    serde_json::json!({"type":"user_message","message":"first fragment"}),
                ),
                event(
                    "2026-07-13T00:00:02Z",
                    "event_msg",
                    serde_json::json!({"type":"task_complete"}),
                ),
            ],
            true,
        );
        set_modified_age(&first_parent, wall_now, Duration::from_secs(6 * 60 * 60));

        let resumed_parent = day.join(format!("rollout-2026-07-13T01-00-00-{ROOT}.jsonl"));
        write_lines(
            &resumed_parent,
            &[
                event(
                    "2026-07-13T01:00:00Z",
                    "session_meta",
                    serde_json::json!({"id":ROOT,"cwd":"/tmp/project","source":"cli","originator":"codex-tui"}),
                ),
                event(
                    "2026-07-13T01:00:01Z",
                    "event_msg",
                    serde_json::json!({"type":"agent_message","message":"resumed fragment"}),
                ),
                event(
                    "2026-07-13T01:00:02Z",
                    "event_msg",
                    serde_json::json!({"type":"task_complete"}),
                ),
            ],
            true,
        );
        set_modified_age(&resumed_parent, wall_now, Duration::from_secs(5 * 60 * 60));

        let child = day.join(format!("rollout-2026-07-13T02-00-00-{CHILD}.jsonl"));
        write_lines(
            &child,
            &[
                event(
                    "2026-07-13T02:00:00Z",
                    "session_meta",
                    serde_json::json!({
                        "id":CHILD,"session_id":ROOT,"cwd":"/tmp/project",
                        "originator":"Codex Desktop","source":{"subagent":{"thread_spawn":{
                            "parent_thread_id":ROOT,"agent_path":"/root/child"
                        }}}
                    }),
                ),
                event(
                    "2026-07-13T02:00:01Z",
                    "event_msg",
                    serde_json::json!({"type":"task_started"}),
                ),
            ],
            true,
        );
        set_modified_age(&child, wall_now, Duration::from_secs(60));

        let mut source = CodexSessionSource::at_root(temp.path().to_path_buf());
        let (sessions, _) = source.detect_at_with_clock(now, wall_now).unwrap();
        let root = sessions
            .iter()
            .find(|session| session.session_id.as_deref() == Some(ROOT))
            .and_then(|session| session.codex_summary.as_ref())
            .unwrap();

        assert_eq!(source.archive_index.get(ROOT).unwrap().len(), 2);
        assert_eq!(root.messages.len(), 2);
        assert_eq!(root.messages[0].content, "first fragment");
        assert_eq!(root.messages[1].content, "resumed fragment");

        // A parent fragment exactly at the linked-parent ceiling must remain
        // discoverable through the existing index/cache on a later poll.
        set_modified_age(
            &first_parent,
            wall_now,
            Duration::from_secs(LINKED_PARENT_CEILING_SECS),
        );
        let (sessions, _) = source.detect_at_with_clock(now, wall_now).unwrap();
        let root = sessions
            .iter()
            .find(|session| session.session_id.as_deref() == Some(ROOT))
            .and_then(|session| session.codex_summary.as_ref())
            .unwrap();
        assert_eq!(
            source.archive_index.get(ROOT).unwrap(),
            &vec![first_parent.clone(), resumed_parent.clone()]
        );
        assert!(source.cache.contains_key(&first_parent));
        assert!(source.cache.contains_key(&resumed_parent));
        assert_eq!(root.messages.len(), 2);
        assert_eq!(root.messages[0].content, "first fragment");
        assert_eq!(root.messages[1].content, "resumed fragment");
    }

    #[test]
    fn monitor_dedup_keeps_long_messages_with_identical_visible_prefixes() {
        let temp = TempDir::new().unwrap();
        let now = Local::now();
        let day = temp.path().join(now.format("%Y/%m/%d").to_string());
        fs::create_dir_all(&day).unwrap();
        let prefix = "p".repeat(MONITOR_MESSAGE_CHARS);

        for suffix in ["A", "B"] {
            let path = day.join(format!(
                "rollout-2026-07-13T00-00-01-{suffix}-duplicate.jsonl"
            ));
            write_lines(
                &path,
                &[
                    event(
                        "2026-07-13T00:00:00Z",
                        "session_meta",
                        serde_json::json!({"id":"same-prefix","cwd":"/tmp/project","source":"cli","originator":"codex-tui"}),
                    ),
                    event(
                        "2026-07-13T00:00:01Z",
                        "event_msg",
                        serde_json::json!({"type":"agent_message","message":format!("{prefix}{suffix}")}),
                    ),
                ],
                true,
            );
        }

        let mut source = CodexSessionSource::at_root(temp.path().to_path_buf());
        let (sessions, _) = source.detect_at(now).unwrap();
        let summary = sessions[0].codex_summary.as_ref().unwrap();
        assert_eq!(summary.messages.len(), 2);
        assert_eq!(summary.messages[0].timestamp, "2026-07-13T00:00:01Z");
        assert_eq!(summary.messages[1].timestamp, "2026-07-13T00:00:01Z");
        assert_eq!(summary.messages[0].role, "assistant");
        assert_eq!(summary.messages[1].role, "assistant");
        assert_eq!(summary.messages[0].message_type, MessageType::Assistant);
        assert_eq!(summary.messages[1].message_type, MessageType::Assistant);
        assert_eq!(summary.messages[0].content, summary.messages[1].content);
        assert_ne!(
            summary.messages[0].content_identity, summary.messages[1].content_identity,
            "full-content identity must keep identical compact previews distinct"
        );
        assert!(summary
            .messages
            .iter()
            .any(|message| message.content.ends_with("p...")));
    }

    #[test]
    fn response_item_messages_are_included_in_conversations() {
        let mut summary = CodexRolloutSummary::default();
        apply_rollout_event(
            &mut summary,
            &serde_json::json!({
                "timestamp":"2026-07-13T00:00:00Z", "type":"response_item",
                "payload":{"type":"message","role":"user","content":[
                    {"type":"input_text","text":"injected"}
                ]}
            }),
        );
        assert_eq!(summary.messages.len(), 1);
        assert_eq!(summary.messages[0].role, "user");
        assert_eq!(summary.messages[0].message_type, MessageType::User);
        assert_eq!(summary.messages[0].content, "injected");
    }

    #[test]
    fn response_item_messages_join_text_blocks_and_ignore_non_display_roles() {
        let mut summary = CodexRolloutSummary::default();
        apply_rollout_event(
            &mut summary,
            &serde_json::json!({
                "timestamp":"2026-07-13T00:00:00Z", "type":"response_item",
                "payload":{"type":"message","role":"assistant","content":[
                    {"type":"output_text","text":"first"},
                    {"type":"input_image","image_url":"data:image/png;base64,ignored"},
                    {"type":"output_text","text":"second"}
                ]}
            }),
        );
        apply_rollout_event(
            &mut summary,
            &serde_json::json!({
                "timestamp":"2026-07-13T00:00:01Z", "type":"response_item",
                "payload":{"type":"message","role":"developer","content":[
                    {"type":"input_text","text":"hidden instructions"}
                ]}
            }),
        );

        assert_eq!(summary.messages.len(), 1);
        assert_eq!(summary.messages[0].message_type, MessageType::Assistant);
        assert_eq!(summary.messages[0].content, "first\nsecond");
    }

    #[test]
    fn response_item_tool_calls_are_filterable_conversation_messages() {
        let mut summary = CodexRolloutSummary::default();
        apply_rollout_event_with_tools(
            &mut summary,
            &serde_json::json!({
                "timestamp":"2026-07-13T00:00:01Z", "type":"response_item",
                "payload":{"type":"function_call","name":"exec_command","call_id":"call-1","arguments":"{\"cmd\":\"pwd\"}"}
            }),
            true,
            false,
        );
        apply_rollout_event_with_tools(
            &mut summary,
            &serde_json::json!({
                "timestamp":"2026-07-13T00:00:02Z", "type":"response_item",
                "payload":{"type":"function_call_output","call_id":"call-1","output":"/tmp/project"}
            }),
            true,
            false,
        );

        assert_eq!(summary.messages.len(), 2);
        assert_eq!(summary.messages[0].message_type, MessageType::ToolUse);
        assert!(summary.messages[0].content.contains("exec_command"));
        assert!(summary.messages[0].content.contains("pwd"));
        assert_eq!(summary.messages[1].message_type, MessageType::ToolResult);
        assert!(summary.messages[1].content.contains("/tmp/project"));
    }

    #[test]
    fn monitor_parses_codex_response_item_message_with_metadata() {
        let temp = TempDir::new().unwrap();
        let path = temp.path().join("rollout-codex-message.jsonl");
        write_lines(
            &path,
            &[
                event(
                    "2026-07-13T00:00:00Z",
                    "session_meta",
                    serde_json::json!({
                        "id":"codex-message", "cwd":"/tmp/project",
                        "source":"vscode", "originator":"Codex Desktop"
                    }),
                ),
                event(
                    "2026-07-13T00:00:00Z",
                    "response_item",
                    serde_json::json!({
                        "type":"message", "id":"context-1", "role":"user",
                        "content":[{"type":"input_text", "text":"<recommended_plugins> injected context"}],
                        "internal_chat_message_metadata_passthrough":{
                            "turn_id":"turn-1",
                            "content_item_kinds":["plugins.recommendations"]
                        }
                    }),
                ),
                event(
                    "2026-07-13T00:00:01Z",
                    "response_item",
                    serde_json::json!({
                        "type":"message", "id":"msg-1", "role":"user",
                        "content":[{"type":"input_text", "text":"first prompt"}],
                        "internal_chat_message_metadata_passthrough":{
                            "turn_id":"turn-1", "content_item_kinds":["user.text"]
                        }
                    }),
                ),
            ],
            true,
        );

        let mut source = CodexSessionSource::at_root(temp.path().to_path_buf());
        let summary = source.summary_for(&path).unwrap();
        assert_eq!(summary.first_prompt(), Some("first prompt"));
        assert_eq!(summary.messages.len(), 2);
    }

    #[test]
    fn detector_hides_internal_agents_and_exposes_read_only_capabilities() {
        let temp = TempDir::new().unwrap();
        let now = Local::now();
        let day = temp
            .path()
            .join(now.format("%Y").to_string())
            .join(now.format("%m").to_string())
            .join(now.format("%d").to_string());
        fs::create_dir_all(&day).unwrap();
        let root_path = day.join("rollout-root-id.jsonl");
        write_lines(
            &root_path,
            &root_fixture(Value::String("vscode".into()), "Codex Desktop"),
            true,
        );
        let guardian_path = day.join("rollout-guardian-id.jsonl");
        write_lines(
            &guardian_path,
            &[event(
                "2026-07-13T00:00:00Z",
                "session_meta",
                serde_json::json!({
                    "id":"guardian-id", "cwd":"/tmp/project", "originator":"Codex Desktop",
                    "source":{"subagent":{"other":"guardian"}}
                }),
            )],
            true,
        );

        let mut source = CodexSessionSource::at_root(temp.path().to_path_buf());
        let (sessions, _) = source.detect_at(now).unwrap();
        assert_eq!(sessions.len(), 1);
        assert_eq!(sessions[0].provider, SessionProvider::Codex);
        assert_eq!(sessions[0].agent_kind, AgentKind::Root);
        assert_eq!(
            sessions[0].started_at_ms,
            parse_timestamp_millis("2026-07-13T00:00:00Z")
        );
        assert!(!sessions[0].can_open);
        assert!(!sessions[0].can_stop);
        assert!(!sessions[0].can_rename);
    }

    #[test]
    fn conversation_lookup_supports_mixed_message_formats_and_deduplicates_exact_overlap() {
        let temp = TempDir::new().unwrap();
        let day = temp.path().join("2026/07/13");
        fs::create_dir_all(&day).unwrap();
        let path = day.join("rollout-2026-07-13T00-00-00-thread-id.jsonl");
        let mut lines = root_fixture(Value::String("cli".into()), "codex-tui");
        lines.push(event(
            "2026-07-13T00:00:01Z",
            "response_item",
            serde_json::json!({
                "type":"message", "role":"user",
                "content":[{"type":"input_text", "text":"hello"}]
            }),
        ));
        lines.push(event(
            "2026-07-13T00:00:04Z",
            "response_item",
            serde_json::json!({
                "type":"message", "role":"assistant",
                "content":[{"type":"output_text", "text":"injected"}]
            }),
        ));
        write_lines(&path, &lines, true);
        let messages = find_codex_conversation_under(temp.path(), "thread-id", true).unwrap();
        assert_eq!(messages.len(), 2);
        assert_eq!(messages[0].content, "hello");
        assert_eq!(messages[1].content, "injected");
    }

    #[test]
    fn conversation_lookup_includes_codex_tool_messages() {
        let temp = TempDir::new().unwrap();
        let day = temp.path().join("2026/07/13");
        fs::create_dir_all(&day).unwrap();
        let path = day.join("rollout-2026-07-13T00-00-00-thread-id.jsonl");
        let mut lines = root_fixture(Value::String("cli".into()), "codex-tui");
        lines.push(event(
            "2026-07-13T00:00:04Z",
            "response_item",
            serde_json::json!({"type":"custom_tool_call", "name":"view_image", "call_id":"call-1", "input":"{\"path\":\"/tmp/image.png\"}"}),
        ));
        lines.push(event(
            "2026-07-13T00:00:05Z",
            "response_item",
            serde_json::json!({"type":"custom_tool_call_output", "call_id":"call-1", "output":"ok"}),
        ));
        write_lines(&path, &lines, true);

        let messages = find_codex_conversation_under(temp.path(), "thread-id", true).unwrap();
        assert_eq!(messages.len(), 3);
        assert_eq!(messages[1].message_type, MessageType::ToolUse);
        assert_eq!(messages[2].message_type, MessageType::ToolResult);

        let without_tools = find_codex_conversation_under(temp.path(), "thread-id", false).unwrap();
        assert_eq!(without_tools.len(), 1);
        assert_eq!(without_tools[0].content, "hello");
    }

    #[test]
    fn hidden_tools_preserves_response_item_only_conversation() {
        let temp = TempDir::new().unwrap();
        let day = temp.path().join("2026/07/13");
        fs::create_dir_all(&day).unwrap();
        let path = day.join("rollout-2026-07-13T00-00-00-thread-id.jsonl");
        let lines = vec![
            event("2026-07-13T00:00:00Z", "session_meta", serde_json::json!({"id":"thread-id","cwd":"/tmp"})),
            event("2026-07-13T00:00:01Z", "response_item", serde_json::json!({"type":"message","role":"user","content":[{"type":"input_text","text":"question"}]})),
            // serde's map order puts payload before type: both orders must work.
            serde_json::json!({"type":"response_item","timestamp":"2026-07-13T00:00:02Z","payload":{"type":"message","role":"assistant","content":[{"type":"output_text","text":"answer"}]}}).to_string(),
            event("2026-07-13T00:00:03Z", "response_item", serde_json::json!({"type":"function_call_output","call_id":"tool","output":"hidden output"})),
        ];
        write_lines(&path, &lines, true);
        for _ in 0..2 {
            let messages = find_codex_conversation_under(temp.path(), "thread-id", false).unwrap();
            assert_eq!(
                messages
                    .iter()
                    .map(|m| m.content.as_str())
                    .collect::<Vec<_>>(),
                vec!["question", "answer"]
            );
        }
        assert_eq!(
            find_codex_conversation_under(temp.path(), "thread-id", true)
                .unwrap()
                .len(),
            3
        );
    }

    #[test]
    fn conversation_lookup_reports_byte_progress() {
        let temp = TempDir::new().unwrap();
        let day = temp.path().join("2026/07/13");
        fs::create_dir_all(&day).unwrap();
        let path = day.join("rollout-2026-07-13T00-00-00-thread-id.jsonl");
        let lines = root_fixture(Value::String("cli".into()), "codex-tui");
        write_lines(&path, &lines, true);
        let total = fs::metadata(&path).unwrap().len();

        let mut reports = Vec::new();
        let messages = find_codex_conversation_under_with_progress(
            temp.path(),
            "thread-id",
            false,
            &mut |read, reported_total| reports.push((read, reported_total)),
        )
        .unwrap();

        assert_eq!(messages.len(), 1);
        assert!(!reports.is_empty());
        assert_eq!(reports[0], (0, total));
        assert_eq!(*reports.last().unwrap(), (total, total));
        assert!(reports.windows(2).all(|pair| pair[0].0 <= pair[1].0));
        assert!(reports.iter().all(|(_, reported)| *reported == total));
    }

    const COMPRESSED_THREAD: &str = "01a139cc-0000-7000-8000-00000000c0de";

    /// A thread with one rollout, written now, in the day folder of `now`.
    fn thread_of_today(root: &Path, now: DateTime<Local>, lines: &[String]) -> PathBuf {
        let day = root.join(now.format("%Y/%m/%d").to_string());
        fs::create_dir_all(&day).unwrap();
        let name = format!("rollout-2026-07-13T00-00-00-{COMPRESSED_THREAD}.jsonl");
        write_lines(&day.join(&name), lines, true);
        day.join(name)
    }

    fn prompts(messages: &[CodexMessage]) -> Vec<&str> {
        messages.iter().map(|m| m.content.as_str()).collect()
    }

    #[test]
    fn a_compressed_conversation_reads_the_same_with_its_progress() {
        let temp = TempDir::new().unwrap();
        let mut lines = root_fixture(Value::String("cli".into()), "codex-tui");
        // Longer than one read of the file.
        lines.extend((0..5_000).map(|n| {
            event(
                "2026-07-13T00:00:03Z",
                "event_msg",
                serde_json::json!({"type":"agent_message","message":format!("step {}", n * 7919)}),
            )
        }));
        let path = thread_of_today(temp.path(), Local::now(), &lines);
        let total = fs::metadata(&path).unwrap().len();
        let read = || {
            let mut reports = Vec::new();
            let messages = find_codex_conversation_under_with_progress(
                temp.path(),
                COMPRESSED_THREAD,
                true,
                &mut |read, reported_total| reports.push((read, reported_total)),
            )
            .unwrap();
            assert_eq!(reports[0], (0, total));
            assert_eq!(*reports.last().unwrap(), (total, total));
            assert!(reports.windows(2).all(|pair| pair[0].0 <= pair[1].0));
            assert!(reports.len() > lines.len());
            messages
        };
        let plain = read();
        assert_eq!(plain.len(), 5_001);
        let compressed = rollout_file::test_support::compress_for_test(&path);
        assert!(fs::metadata(&compressed).unwrap().len() < total);
        assert_eq!(read(), plain);

        // Resumed, with the compressed file not removed yet: the plain one
        // counts, and nothing is there twice.
        lines.push(event(
            "2026-07-13T00:00:04Z",
            "event_msg",
            serde_json::json!({"type":"user_message","message":"resumed"}),
        ));
        write_lines(&path, &lines, true);
        let resumed = find_codex_conversation_under(temp.path(), COMPRESSED_THREAD, true).unwrap();
        assert_eq!(resumed.len(), 5_002);
        assert_eq!(prompts(&resumed).last(), Some(&"resumed"));
    }

    /// Part of a conversation is never shown as if it was all of it.
    #[test]
    fn a_damaged_compressed_conversation_is_an_error() {
        let temp = TempDir::new().unwrap();
        let lines = root_fixture(Value::String("cli".into()), "codex-tui");
        let path = thread_of_today(temp.path(), Local::now(), &lines);
        let compressed = rollout_file::test_support::compress_for_test(&path);
        let bytes = fs::read(&compressed).unwrap();
        fs::write(&compressed, &bytes[..bytes.len() - 8]).unwrap();
        let result = find_codex_conversation_under(temp.path(), COMPRESSED_THREAD, true);
        assert!(result.is_err());
    }

    #[test]
    fn a_compressed_thread_is_known_but_never_live() {
        let temp = TempDir::new().unwrap();
        let now = Local::now();
        let lines = root_fixture(Value::String("vscode".into()), "Codex Desktop");
        let path = thread_of_today(temp.path(), now, &lines);
        let live = |source: &mut CodexSessionSource| source.detect_at(now).unwrap().0.len();
        let mut source = CodexSessionSource::at_root(temp.path().to_path_buf());
        assert_eq!(live(&mut source), 1);

        rollout_file::test_support::compress_for_test(&path);
        assert_eq!(live(&mut source), 0);
        let mut source = CodexSessionSource::at_root(temp.path().to_path_buf());
        assert_eq!(live(&mut source), 0);
        assert_eq!(source.parse_count_for_test(), 0);
        assert!(source.contains_session_id(COMPRESSED_THREAD));
        assert_eq!(collect_rollout_paths(temp.path()).len(), 1);
    }

    #[test]
    fn conversation_lookup_unions_cached_paths_with_recent_day_files() {
        let temp = TempDir::new().unwrap();
        let old_day = temp.path().join("2026/07/12");
        fs::create_dir_all(&old_day).unwrap();
        let old_path = old_day.join("rollout-2026-07-12T23-00-00-thread-id.jsonl");
        write_lines(
            &old_path,
            &root_fixture(Value::String("cli".into()), "codex-tui"),
            true,
        );

        let now = Local::now();
        let today = temp
            .path()
            .join(now.format("%Y").to_string())
            .join(now.format("%m").to_string())
            .join(now.format("%d").to_string());
        fs::create_dir_all(&today).unwrap();
        let new_path = today.join("rollout-today-thread-id.jsonl");
        write_lines(
            &new_path,
            &[event(
                "2026-08-19T00:00:04Z",
                "event_msg",
                serde_json::json!({"type":"user_message","message":"resumed"}),
            )],
            true,
        );

        let resolved = resolve_thread_rollout_paths_with_cache(
            temp.path(),
            "thread-id",
            Some(vec![old_path.clone()]),
        );
        assert!(resolved.contains(&old_path));
        assert!(resolved.contains(&new_path));
    }

    #[test]
    fn conversation_lookup_falls_back_to_walk_when_cached_paths_are_gone() {
        let temp = TempDir::new().unwrap();
        let old_day = temp.path().join("2026/07/12");
        fs::create_dir_all(&old_day).unwrap();
        let old_path = old_day.join("rollout-2026-07-12T23-00-00-thread-id.jsonl");
        write_lines(
            &old_path,
            &root_fixture(Value::String("cli".into()), "codex-tui"),
            true,
        );

        let resolved = resolve_thread_rollout_paths_with_cache(
            temp.path(),
            "thread-id",
            Some(vec![old_day.join("deleted.jsonl")]),
        );
        assert_eq!(resolved, vec![old_path]);
    }

    #[test]
    fn conversation_lookup_walks_for_fragments_outside_cached_days() {
        let temp = TempDir::new().unwrap();
        let cached_day = temp.path().join("2026/07/12");
        let later_day = temp.path().join("2026/07/14");
        fs::create_dir_all(&cached_day).unwrap();
        fs::create_dir_all(&later_day).unwrap();
        let cached_path = cached_day.join("rollout-2026-07-12T23-00-00-thread-id.jsonl");
        let later_path = later_day.join("rollout-2026-07-14T01-00-00-thread-id.jsonl");
        write_lines(
            &cached_path,
            &root_fixture(Value::String("cli".into()), "codex-tui"),
            true,
        );
        write_lines(
            &later_path,
            &[event(
                "2026-07-14T01:00:00Z",
                "event_msg",
                serde_json::json!({"type":"user_message","message":"later fragment"}),
            )],
            true,
        );

        let resolved = resolve_thread_rollout_paths_with_cache(
            temp.path(),
            "thread-id",
            Some(vec![cached_path.clone()]),
        );
        assert!(resolved.contains(&cached_path));
        assert!(resolved.contains(&later_path));
    }

    #[test]
    fn conversation_lookup_merges_resumed_rollout_fragments() {
        let temp = TempDir::new().unwrap();
        let old_day = temp.path().join("2026/07/12");
        let new_day = temp.path().join("2026/07/13");
        fs::create_dir_all(&old_day).unwrap();
        fs::create_dir_all(&new_day).unwrap();
        let old_path = old_day.join("rollout-2026-07-12T23-00-00-thread-id.jsonl");
        write_lines(
            &old_path,
            &[
                event(
                    "2026-07-12T23:00:00Z",
                    "session_meta",
                    serde_json::json!({"id":"thread-id","cwd":"/tmp/project","source":"cli","originator":"codex-tui"}),
                ),
                event(
                    "2026-07-12T23:00:01Z",
                    "event_msg",
                    serde_json::json!({"type":"user_message","message":"first prompt"}),
                ),
            ],
            true,
        );
        let new_path = new_day.join("rollout-2026-07-13T01-00-00-thread-id.jsonl");
        write_lines(
            &new_path,
            &[
                event(
                    "2026-07-13T01:00:00Z",
                    "session_meta",
                    serde_json::json!({"id":"thread-id","cwd":"/tmp/project","source":"cli","originator":"codex-tui"}),
                ),
                event(
                    "2026-07-12T23:00:01Z",
                    "event_msg",
                    serde_json::json!({"type":"user_message","message":"first prompt"}),
                ),
                event(
                    "2026-07-13T01:00:01Z",
                    "event_msg",
                    serde_json::json!({"type":"agent_message","message":"resumed answer"}),
                ),
            ],
            true,
        );

        let messages = find_codex_conversation_under(temp.path(), "thread-id", true).unwrap();
        assert_eq!(messages.len(), 2);
        assert_eq!(messages[0].content, "first prompt");
        assert_eq!(messages[1].content, "resumed answer");
    }

    // ── Pending user action (approval / question) ─────────────────────

    const PENDING_T0: &str = "2026-07-13T00:00:10Z";

    fn pending_fixture(tool_call: Value) -> Vec<String> {
        let mut lines = root_fixture(Value::String("cli".into()), "codex-tui");
        lines.push(event(PENDING_T0, "response_item", tool_call));
        // Codex writes a token record right after the call; it must not
        // count as the tool's answer.
        lines.push(event(
            "2026-07-13T00:00:10.030Z",
            "token_usage_record",
            serde_json::json!({}),
        ));
        lines
    }

    fn escalated_exec_call() -> Value {
        // Shape recorded live from codex-cli 0.162.1 (code mode).
        serde_json::json!({
            "type": "custom_tool_call", "call_id": "call_esc", "name": "exec",
            "input": "const r = await tools.exec_command({cmd:\"touch probe2.txt\",sandbox_permissions:\"require_escalated\",justification:\"Allow?\",\"yield_time_ms\":10000}); text(r.output);\n"
        })
    }

    fn at(offset_secs: i64) -> i64 {
        parse_timestamp_millis(PENDING_T0).unwrap() + offset_secs * 1000
    }

    fn summary_from(lines: &[String]) -> (TempDir, PathBuf, CodexSessionSource) {
        let temp = TempDir::new().unwrap();
        let path = temp.path().join("rollout-pending.jsonl");
        write_lines(&path, lines, true);
        let source = CodexSessionSource::at_root(temp.path().to_path_buf());
        (temp, path, source)
    }

    #[test]
    fn escalated_call_needs_attention_only_after_approval_delay() {
        let (_temp, path, mut source) = summary_from(&pending_fixture(escalated_exec_call()));
        let summary = source.summary_for(&path).unwrap();
        assert_eq!(summary.lifecycle, CodexLifecycle::Working);
        assert!(!summary.needs_attention_at(at(34)), "34 s: still Working");
        assert!(summary.needs_attention_at(at(36)), "36 s: NeedsAttention");
        assert_eq!(summary.pending_tool_name(at(36)), Some("exec"));
        assert_eq!(summary.pending_tool_name(at(34)), None);
    }

    #[test]
    fn the_daemon_decides_instead_of_the_35_second_guess() {
        use crate::session::codex_daemon::CodexDaemonStatus as Daemon;
        let (_temp, path, mut source) = summary_from(&pending_fixture(escalated_exec_call()));
        let mut summary = source.summary_for(&path).unwrap();
        // An open prompt shows at once.
        summary.daemon_status = Some(Daemon::WaitingOnApproval);
        assert_eq!(summary.pending_tool_name(at(1)), Some("exec"));
        // Approved and still running past 35 s (approval delay + the 30 s
        // yield): no NeedsAttention, as the real 0.179.0 daemon reported.
        summary.daemon_status = Some(Daemon::Active);
        assert!(!summary.needs_attention_at(at(60)));
        summary.daemon_status = Some(Daemon::Idle);
        assert!(!summary.needs_attention_at(at(60)));
        // Not loaded in the daemon: the guess, as before.
        summary.daemon_status = None;
        assert!(summary.needs_attention_at(at(36)));

        // An approval the rollout carries no marker for (a plain call).
        let plain = serde_json::json!({
            "type": "function_call", "call_id": "call_patch", "name": "apply_patch",
            "arguments": "{}"
        });
        let (_temp, path, mut source) = summary_from(&pending_fixture(plain));
        let mut summary = source.summary_for(&path).unwrap();
        assert_eq!(summary.lifecycle, CodexLifecycle::Working);
        assert!(!summary.needs_attention_at(at(600)));
        summary.daemon_status = Some(Daemon::WaitingOnApproval);
        assert_eq!(summary.pending_tool_name(at(1)), Some("approval"));
        summary.daemon_status = Some(Daemon::WaitingOnUserInput);
        assert_eq!(summary.pending_tool_name(at(1)), Some("request_user_input"));
    }

    #[test]
    fn detection_asks_the_daemon_only_about_live_working_threads() {
        use crate::session::codex_daemon::{CodexDaemonProbe, CodexDaemonStatus as Daemon};
        use std::sync::{Arc, Mutex};
        struct Fake(Arc<Mutex<Vec<HashSet<String>>>>);
        impl CodexDaemonProbe for Fake {
            fn statuses(&mut self, ids: &HashSet<String>) -> HashMap<String, Daemon> {
                self.0.lock().unwrap().push(ids.clone());
                ids.iter()
                    .map(|id| (id.clone(), Daemon::WaitingOnApproval))
                    .collect()
            }
        }
        let asked = Arc::new(Mutex::new(Vec::new()));
        let (temp, _path, source) = summary_from(&pending_fixture(escalated_exec_call()));
        let mut source = source.with_daemon_probe(Box::new(Fake(asked.clone())));
        let now = Local::now();
        let (sessions, _) = source.detect_at_with_clock(now, SystemTime::now()).unwrap();
        drop(temp);
        assert_eq!(sessions.len(), 1);
        let summary = sessions[0].codex_summary.as_ref().unwrap();
        assert_eq!(summary.daemon_status, Some(Daemon::WaitingOnApproval));
        assert_eq!(
            *asked.lock().unwrap(),
            vec![HashSet::from(["root-id".to_string()])]
        );
    }

    #[test]
    fn tool_output_after_escalated_call_returns_to_working_at_once() {
        let mut lines = pending_fixture(escalated_exec_call());
        let (_temp, path, mut source) = summary_from(&lines);
        assert!(source
            .summary_for(&path)
            .unwrap()
            .needs_attention_at(at(60)));
        // Incremental append of the tool output (the cached prefix is reused).
        let output = event(
            "2026-07-13T00:01:10Z",
            "response_item",
            serde_json::json!({"type": "custom_tool_call_output", "call_id": "call_esc", "output": "ok"}),
        );
        let mut file = fs::OpenOptions::new().append(true).open(&path).unwrap();
        writeln!(file, "{output}").unwrap();
        drop(file);
        let summary = source.summary_for(&path).unwrap();
        assert_eq!(summary.lifecycle, CodexLifecycle::Working);
        assert!(!summary.needs_attention_at(at(61)));
        assert!(!summary.needs_attention_at(at(3600)));
        // A full reparse agrees with the incremental path.
        lines.push(output);
        let (_temp, path, mut fresh) = summary_from(&lines);
        assert!(!fresh
            .summary_for(&path)
            .unwrap()
            .needs_attention_at(at(3600)));
    }

    #[test]
    fn request_user_input_needs_attention_at_once() {
        let call = serde_json::json!({
            "type": "function_call", "call_id": "call_q", "name": "request_user_input",
            "arguments": "{\"questions\":[]}"
        });
        let (_temp, path, mut source) = summary_from(&pending_fixture(call));
        let summary = source.summary_for(&path).unwrap();
        assert!(summary.needs_attention_at(at(0)));
        assert_eq!(summary.pending_tool_name(at(0)), Some("request_user_input"));

        // Code mode wraps the same tool inside an `exec` script.
        let call = serde_json::json!({
            "type": "custom_tool_call", "call_id": "call_q2", "name": "exec",
            "input": "const a = await tools.request_user_input({questions: []}); text(a);"
        });
        let (_temp, path, mut source) = summary_from(&pending_fixture(call));
        assert!(source.summary_for(&path).unwrap().needs_attention_at(at(1)));
    }

    #[test]
    fn plain_tool_calls_and_finished_turns_never_need_attention() {
        let plain = serde_json::json!({
            "type": "function_call", "call_id": "call_p", "name": "exec_command",
            "arguments": "{\"cmd\":\"cargo build\",\"yield_time_ms\":30000}"
        });
        let (_temp, path, mut source) = summary_from(&pending_fixture(plain));
        assert!(!source
            .summary_for(&path)
            .unwrap()
            .needs_attention_at(at(3600)));

        // A turn that ends (aborted while the approval was open) clears it.
        let mut lines = pending_fixture(escalated_exec_call());
        lines.push(event(
            "2026-07-13T00:00:20Z",
            "event_msg",
            serde_json::json!({"type": "turn_aborted"}),
        ));
        let (_temp, path, mut source) = summary_from(&lines);
        let summary = source.summary_for(&path).unwrap();
        assert_eq!(summary.lifecycle, CodexLifecycle::Idle);
        assert!(!summary.needs_attention_at(at(3600)));
    }

    #[test]
    fn oversized_tool_call_is_skipped_without_breaking_offsets() {
        let huge = serde_json::json!({
            "type": "custom_tool_call", "call_id": "call_big", "name": "apply_patch",
            "input": format!("require_escalated {}", "x".repeat(MONITOR_TOOL_CALL_CAPTURE_BYTES * 2))
        });
        let mut lines = pending_fixture(huge);
        lines.push(event(
            "2026-07-13T00:00:11Z",
            "event_msg",
            serde_json::json!({"type": "agent_message", "message": "after"}),
        ));
        let (_temp, path, mut source) = summary_from(&lines);
        let summary = source.summary_for(&path).unwrap();
        assert!(!summary.needs_attention_at(at(3600)));
        assert_eq!(summary.latest_message(), Some("after"));
    }

    #[test]
    fn sort_and_dedup_messages_removes_non_adjacent_duplicates() {
        fn message(
            timestamp: &str,
            role: &str,
            content: &str,
            title_candidate: bool,
        ) -> CodexMessage {
            CodexMessage {
                timestamp: timestamp.to_string(),
                role: role.to_string(),
                message_type: if role == "user" {
                    MessageType::User
                } else {
                    MessageType::Assistant
                },
                content: content.to_string(),
                content_identity: message_identity(content),
                title_candidate,
            }
        }
        let mut messages = vec![
            message("2026-07-13T00:00:02Z", "assistant", "answer", false),
            message("2026-07-13T00:00:01Z", "user", "prompt", false),
            message("2026-07-13T00:00:02Z", "assistant", "answer", false),
            message("2026-07-13T00:00:01Z", "user", "prompt", true),
        ];
        sort_and_dedup_messages(&mut messages);
        let contents: Vec<&str> = messages.iter().map(|m| m.content.as_str()).collect();
        assert_eq!(contents, vec!["prompt", "answer"]);
        assert!(messages[0].title_candidate);
        assert!(!messages[1].title_candidate);
    }

    #[test]
    fn event_message_text_maps_roles_and_keeps_empty_text() {
        let text = |payload: Value| event_message_text(&payload).map(|(r, c)| (r, c.to_string()));
        assert_eq!(
            text(serde_json::json!({"type":"user_message","message":"hi"})),
            Some(("user", "hi".to_string()))
        );
        assert_eq!(
            text(serde_json::json!({"type":"agent_message","message":"yo"})),
            Some(("assistant", "yo".to_string()))
        );
        assert_eq!(
            text(serde_json::json!({"type":"agent_message","message":"  "})),
            Some(("assistant", "  ".to_string()))
        );
        assert_eq!(text(serde_json::json!({"type":"user_message"})), None);
        assert_eq!(
            text(serde_json::json!({"type":"task_started","message":"x"})),
            None
        );
        assert_eq!(text(serde_json::json!({"message":"x"})), None);
    }

    // ── Open-file evidence (agent_liveness) ───────────────────────────

    use crate::session::agent_liveness::OpenFileEvidence;
    use std::collections::HashSet;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex as StdMutex};

    const ROLLOUT_KEY: &str = "rollout-liveness.jsonl";

    struct FakeProbe {
        evidence: Arc<StdMutex<OpenFileEvidence>>,
        scans: Arc<AtomicUsize>,
    }

    impl OpenFileProbe for FakeProbe {
        fn scan(&mut self) -> OpenFileEvidence {
            self.scans.fetch_add(1, Ordering::SeqCst);
            self.evidence.lock().unwrap().clone()
        }
    }

    /// Some `codex` process holds the rollout open.
    fn held_open() -> OpenFileEvidence {
        OpenFileEvidence::Open(HashSet::from([ROLLOUT_KEY.to_string()]))
    }

    /// `codex` processes run, but none holds the rollout (other rollouts are
    /// open, as on a machine with unrelated TUIs).
    fn not_open() -> OpenFileEvidence {
        OpenFileEvidence::Open(HashSet::from([
            "rollout-2026-10-14T17-44-45-other.jsonl".to_string()
        ]))
    }

    struct LivenessCase {
        _temp: TempDir,
        path: PathBuf,
        source: CodexSessionSource,
        evidence: Arc<StdMutex<OpenFileEvidence>>,
        scans: Arc<AtomicUsize>,
        now: DateTime<Local>,
        wall_now: SystemTime,
    }

    /// One root rollout written `age` ago, with `idle` choosing whether the
    /// turn has completed, observed through `evidence`.
    fn liveness_case(
        source_kind: &str,
        originator: &str,
        idle: bool,
        age: Duration,
        evidence: OpenFileEvidence,
    ) -> LivenessCase {
        let temp = TempDir::new().unwrap();
        let now = Local::now();
        let wall_now = SystemTime::now();
        let day = temp.path().join(now.format("%Y/%m/%d").to_string());
        fs::create_dir_all(&day).unwrap();
        let path = day.join(ROLLOUT_KEY);
        let mut lines = root_fixture(Value::String(source_kind.into()), originator);
        if idle {
            lines.push(event(
                "2026-07-13T00:00:03Z",
                "event_msg",
                serde_json::json!({"type":"task_complete"}),
            ));
        }
        write_lines(&path, &lines, true);
        set_modified_age(&path, wall_now, age);
        let scans = Arc::new(AtomicUsize::new(0));
        let evidence = Arc::new(StdMutex::new(evidence));
        let source = CodexSessionSource::at_root(temp.path().to_path_buf()).with_process_probe(
            Box::new(FakeProbe {
                evidence: evidence.clone(),
                scans: scans.clone(),
            }),
        );
        LivenessCase {
            _temp: temp,
            path,
            source,
            evidence,
            scans,
            now,
            wall_now,
        }
    }

    impl LivenessCase {
        fn visible(&mut self) -> bool {
            let (sessions, _) = self
                .source
                .detect_at_with_clock(self.now, self.wall_now)
                .unwrap();
            session_ids(&sessions).contains("root-id")
        }

        fn set_evidence(&self, evidence: OpenFileEvidence) {
            *self.evidence.lock().unwrap() = evidence;
        }
    }

    const MINUTE: Duration = Duration::from_secs(60);

    #[test]
    fn killed_cli_session_ends_within_a_few_polls() {
        // Idle in-process TUI, process gone: ended instead of lingering 30 min.
        let mut case = liveness_case("cli", "codex-tui", true, MINUTE, not_open());
        assert!(!case.visible());
        // In-process TUI killed mid-turn: ended instead of lingering 4 hours.
        let mut case = liveness_case("cli", "codex-tui", false, MINUTE, not_open());
        assert!(!case.visible());
        // `codex exec` that exited.
        let mut case = liveness_case("exec", "codex_exec", false, MINUTE, not_open());
        assert!(!case.visible());
        // No `codex` process at all.
        let mut case = liveness_case(
            "cli",
            "codex-tui",
            true,
            MINUTE,
            OpenFileEvidence::Open(HashSet::new()),
        );
        assert!(!case.visible());
    }

    /// Issue #131 for Codex: a `codex` TUI killed while a spawned sub-agent
    /// works. The working child pinned its parent past the open-file check
    /// and was never checked itself, so both cards stayed for hours. The
    /// tree now ends when no rollout in it is open or freshly written, and
    /// stays while any of them is held open.
    #[test]
    fn killed_tui_with_a_working_subagent_ends_the_whole_tree() {
        const CHILD_KEY: &str = "rollout-liveness-child.jsonl";
        for (evidence, visible) in [
            (not_open(), 0),
            (held_open(), 2),
            (
                OpenFileEvidence::Open(HashSet::from([CHILD_KEY.to_string()])),
                2,
            ),
        ] {
            let mut case = liveness_case("cli", "codex-tui", false, MINUTE, evidence);
            let child = case.path.with_file_name(CHILD_KEY);
            write_lines(
                &child,
                &[
                    event(
                        "2026-07-13T00:00:05Z",
                        "session_meta",
                        serde_json::json!({
                            "id":"child-id","session_id":"root-id","cwd":"/tmp/project",
                            "originator":"codex-tui","source":{"subagent":{"thread_spawn":{
                                "parent_thread_id":"root-id","depth":1,"agent_path":"/root/child"
                            }}}
                        }),
                    ),
                    event(
                        "2026-07-13T00:00:06Z",
                        "event_msg",
                        serde_json::json!({"type":"task_started"}),
                    ),
                ],
                true,
            );
            set_modified_age(&child, case.wall_now, MINUTE);
            let (sessions, _) = case
                .source
                .detect_at_with_clock(case.now, case.wall_now)
                .unwrap();
            assert_eq!(sessions.len(), visible, "{:?}", session_ids(&sessions));
        }
    }

    /// A spawn record without `session_id` still joins its parent's tree.
    #[test]
    fn subagent_without_a_root_id_follows_its_parent() {
        const CHILD_KEY: &str = "rollout-liveness-child.jsonl";
        for (evidence, visible) in [
            (not_open(), 0),
            (
                OpenFileEvidence::Open(HashSet::from([CHILD_KEY.to_string()])),
                2,
            ),
        ] {
            let mut case = liveness_case("cli", "codex-tui", false, MINUTE, evidence);
            let child = case.path.with_file_name(CHILD_KEY);
            write_lines(
                &child,
                &[
                    event(
                        "2026-07-13T00:00:05Z",
                        "session_meta",
                        serde_json::json!({
                            "id":"child-id","cwd":"/tmp/project",
                            "originator":"codex-tui","source":{"subagent":{"thread_spawn":{
                                "parent_thread_id":"root-id","depth":1
                            }}}
                        }),
                    ),
                    event(
                        "2026-07-13T00:00:06Z",
                        "event_msg",
                        serde_json::json!({"type":"task_started"}),
                    ),
                ],
                true,
            );
            set_modified_age(&child, case.wall_now, MINUTE);
            let (sessions, _) = case
                .source
                .detect_at_with_clock(case.now, case.wall_now)
                .unwrap();
            assert_eq!(sessions.len(), visible, "{:?}", session_ids(&sessions));
        }
    }

    #[test]
    fn process_holding_the_rollout_keeps_its_session() {
        let mut case = liveness_case("cli", "codex-tui", true, 20 * MINUTE, held_open());
        assert!(case.visible());
        let mut case = liveness_case("exec", "codex_exec", false, 3 * 60 * MINUTE, held_open());
        assert!(case.visible());
    }

    #[test]
    fn reused_pid_or_restarted_tui_does_not_keep_a_killed_session() {
        // A new `codex` (possibly on the old pid, in the same cwd) holds its
        // own rollout, not the killed one.
        let mut case = liveness_case("cli", "codex-tui", true, MINUTE, not_open());
        assert!(!case.visible());
    }

    #[test]
    fn daemon_turn_survives_its_tui_until_the_turn_ends() {
        // A plain TUI runs its thread in the app-server daemon (source
        // "vscode"). After the TUI is killed the daemon keeps the turn
        // running and the rollout open, with no write for 30 minutes.
        let mut case = liveness_case("vscode", "codex-tui", false, 30 * MINUTE, held_open());
        assert!(case.visible());
        assert_eq!(case.scans.load(Ordering::SeqCst), 1);

        // The turn completes; with no client left the daemon unloads the
        // thread and closes the rollout.
        let mut file = fs::OpenOptions::new()
            .append(true)
            .open(&case.path)
            .unwrap();
        writeln!(
            file,
            "{}",
            event(
                "2026-07-13T00:10:00Z",
                "event_msg",
                serde_json::json!({"type":"task_complete"})
            )
        )
        .unwrap();
        drop(file);
        set_modified_age(&case.path, case.wall_now, Duration::from_secs(2));
        case.set_evidence(not_open());
        assert!(case.visible(), "the final write is within the grace window");
        set_modified_age(&case.path, case.wall_now, MINUTE);
        assert!(!case.visible());
    }

    #[test]
    fn desktop_and_ide_threads_keep_the_mtime_rule() {
        let mut case = liveness_case("vscode", "Codex Desktop", true, MINUTE, not_open());
        assert!(case.visible());
        let mut case = liveness_case("vscode", "codex_vscode", true, MINUTE, not_open());
        assert!(case.visible());
        assert_eq!(
            case.scans.load(Ordering::SeqCst),
            0,
            "no candidate, no scan"
        );
    }

    #[test]
    fn missing_evidence_or_a_fresh_write_keeps_the_session() {
        let mut case = liveness_case(
            "cli",
            "codex-tui",
            true,
            MINUTE,
            OpenFileEvidence::Unavailable,
        );
        assert!(case.visible());
        let mut case = liveness_case("cli", "codex-tui", true, Duration::from_secs(2), not_open());
        assert!(case.visible(), "written within the grace window");
        // Evidence never extends past the freshness window.
        let mut case = liveness_case("cli", "codex-tui", true, 31 * MINUTE, held_open());
        assert!(!case.visible());
    }
}
