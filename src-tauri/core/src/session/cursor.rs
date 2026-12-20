//! Cursor Agent session discovery from `~/.cursor/projects/*/agent-transcripts`.
//!
//! JSONL transcripts are the source of truth for discovery and liveness.
//! `state.vscdb` is an optional read-only overlay for title, cwd, and model.

use super::agent_liveness::{
    open_file_alive_flags, OpenFileCandidate, OpenFileProbe, SysinfoCursorOpenFileProbe,
};
use super::cache::{
    extend_prefix_snapshot, hash_file_prefix, next_full_verify_offset, validate_cached_prefix,
    FileVersion, PrefixSnapshot, PrefixValidationKind,
};
use super::parser::MessageType;
use super::sanitize::truncate_chars;
use super::source::{
    AgentKind, DetectedSession, DetectionDiagnostics, SessionDetectorError, SessionProvider,
    SessionSource, SessionSurface,
};
use serde::Deserialize;
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{BufRead, BufReader, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub(crate) const IDLE_FRESHNESS_SECS: u64 = 30 * 60;
pub(crate) const WORKING_FRESHNESS_SECS: u64 = 4 * 60 * 60;
const LINKED_PARENT_CEILING_SECS: u64 = 24 * 60 * 60;
const MONITOR_MESSAGE_CHARS: usize = 200;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum CursorLifecycle {
    Working,
    #[default]
    Idle,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CursorMessage {
    pub timestamp: String,
    pub role: String,
    pub message_type: MessageType,
    pub content: String,
}

#[derive(Debug, Clone, Default)]
pub struct CursorTranscriptSummary {
    pub session_id: String,
    pub cwd: PathBuf,
    pub agent_kind: AgentKind,
    pub parent_thread_id: Option<String>,
    pub root_session_id: Option<String>,
    /// Cursor's current UI composer name from state.vscdb.
    pub cursor_title: Option<String>,
    pub agent_nickname: Option<String>,
    pub agent_role: Option<String>,
    pub lifecycle: CursorLifecycle,
    pub messages: Vec<CursorMessage>,
    pub started_at_ms: Option<i64>,
    pub last_timestamp: String,
    pub empty: bool,
    /// Record types and status records c9watch does not understand (M2).
    pub record_health: super::record_health::RecordHealth,
}

impl CursorTranscriptSummary {
    pub fn first_prompt(&self) -> Option<&str> {
        self.messages
            .iter()
            .find(|message| message.role == "user")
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

type FileStamp = FileVersion;

#[derive(Debug, Clone)]
struct CacheEntry {
    stamp: FileStamp,
    offset: u64,
    /// Exact hash of the transcript bytes in `[0, offset)`, which can be
    /// extended over an append without re-reading the existing prefix, plus
    /// the bounded head/tail guard used between full prefix validations on
    /// large transcripts. Small transcripts always use exact verification.
    prefix: PrefixSnapshot,
    /// Large transcripts are fully revalidated after a geometrically bounded
    /// amount of growth. This keeps cumulative validation I/O linear in the
    /// transcript size while bounding the large-file rewrite detection window.
    next_full_verify_offset: u64,
    summary: CursorTranscriptSummary,
}

struct TranscriptRef {
    path: PathBuf,
    session_id: String,
    agent_kind: AgentKind,
    parent_thread_id: Option<String>,
    project_key: String,
}

#[derive(Default)]
/// Composer title/cwd overlay, loaded off the critical path.
///
/// Cursor's global `state.vscdb` can be gigabytes; a synchronous full-table
/// scan on every poll blocks first paint for minutes. The cache serves the
/// last good map (or an empty one on cold start) while a background thread
/// reloads on file change, with at most a 300ms compatibility grace wait.
struct ComposerCache {
    stamp: Option<ComposerDbStamp>,
    map: std::sync::Arc<HashMap<String, ComposerOverlay>>,
    pending: Option<
        std::sync::mpsc::Receiver<(Option<ComposerDbStamp>, HashMap<String, ComposerOverlay>)>,
    >,
}

pub struct CursorSessionSource {
    projects_root: PathBuf,
    vscdb_path: Option<PathBuf>,
    cache: HashMap<PathBuf, CacheEntry>,
    composer_cache: ComposerCache,
    /// Chat stores that Cursor Agent CLI processes hold open, and the CLI
    /// chat-store root (`~/.cursor/chats`); `None` keeps the mtime-only
    /// behaviour.
    process_evidence: Option<(Box<dyn OpenFileProbe>, PathBuf)>,
    #[cfg(test)]
    parse_count: u32,
    #[cfg(test)]
    prefix_verification_bytes: u64,
}

impl CursorSessionSource {
    pub fn new() -> Result<Self, SessionDetectorError> {
        let home = dirs::home_dir().ok_or(SessionDetectorError::HomeDirectoryNotFound)?;
        Ok(Self::at_roots(
            home.join(".cursor").join("projects"),
            default_vscdb_path(&home),
        )
        .with_process_probe(
            Box::new(SysinfoCursorOpenFileProbe::new()),
            home.join(".cursor").join("chats"),
        ))
    }

    pub(crate) fn with_process_probe(
        mut self,
        probe: Box<dyn OpenFileProbe>,
        chats_root: PathBuf,
    ) -> Self {
        self.process_evidence = Some((probe, chats_root));
        self
    }

    pub fn at_root(projects_root: PathBuf) -> Self {
        Self::at_roots(projects_root, None)
    }

    #[cfg(test)]
    pub(crate) fn parse_count_for_test(&self) -> u32 {
        self.parse_count
    }

    #[cfg(test)]
    pub(crate) fn prefix_verification_bytes_for_test(&self) -> u64 {
        self.prefix_verification_bytes
    }

    fn at_roots(projects_root: PathBuf, vscdb_path: Option<PathBuf>) -> Self {
        Self {
            projects_root,
            vscdb_path,
            cache: HashMap::new(),
            composer_cache: ComposerCache::default(),
            process_evidence: None,
            #[cfg(test)]
            parse_count: 0,
            #[cfg(test)]
            prefix_verification_bytes: 0,
        }
    }

    pub(crate) fn contains_session_id(&self, session_id: &str) -> bool {
        collect_transcript_refs(&self.projects_root)
            .iter()
            .any(|transcript| transcript.session_id == session_id)
    }

    #[cfg(test)]
    fn at_root_with_vscdb(projects_root: PathBuf, vscdb_path: PathBuf) -> Self {
        Self::at_roots(projects_root, Some(vscdb_path))
    }

    fn detect_at(
        &mut self,
        wall_now: SystemTime,
    ) -> Result<(Vec<DetectedSession>, DetectionDiagnostics), SessionDetectorError> {
        let refs = collect_transcript_refs(&self.projects_root);
        let mut live: Vec<(PathBuf, CursorTranscriptSummary, u64)> = Vec::new();
        let mut existing_paths = HashSet::new();

        for transcript in &refs {
            existing_paths.insert(transcript.path.clone());
            let age = file_age_secs(&transcript.path, wall_now);
            if age > LINKED_PARENT_CEILING_SECS {
                self.cache.remove(&transcript.path);
                continue;
            }
            let Ok(summary) = self.summary_for(&transcript.path, transcript) else {
                continue;
            };
            live.push((transcript.path.clone(), summary, age));
        }

        let composers = self.composer_overlays();
        for (_path, summary, _age) in &mut live {
            apply_composer_overlay(summary, composers.get(&summary.session_id));
        }

        let working_parent_ids: HashSet<String> = live
            .iter()
            .filter(|(_, summary, age)| {
                summary.agent_kind == AgentKind::Subagent
                    && summary.lifecycle == CursorLifecycle::Working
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

        let cacheable_paths: HashSet<PathBuf> = live
            .iter()
            .filter(|(_, _, age)| *age <= LINKED_PARENT_CEILING_SECS)
            .map(|(path, _, _)| path.clone())
            .collect();
        self.cache
            .retain(|path, _| existing_paths.contains(path) && cacheable_paths.contains(path));

        let mut fresh = Vec::new();
        for (path, summary, age_secs) in live {
            if summary.session_id.is_empty() {
                continue;
            }
            let freshness = if summary.lifecycle == CursorLifecycle::Working {
                WORKING_FRESHNESS_SECS
            } else {
                IDLE_FRESHNESS_SECS
            };
            let linked_parent = working_parent_ids.contains(&summary.session_id)
                && age_secs <= LINKED_PARENT_CEILING_SECS;
            if age_secs > freshness && !linked_parent {
                continue;
            }
            fresh.push((path, summary, linked_parent));
        }
        let alive = self.process_alive_flags(&fresh, wall_now);

        let mut sessions = Vec::new();
        for ((_path, summary, _), alive) in fresh.into_iter().zip(alive) {
            // An ended CLI chat leaves the monitor like an expired one.
            if !alive {
                continue;
            }

            let cwd = if summary.cwd.as_os_str().is_empty() {
                PathBuf::from("Cursor")
            } else {
                summary.cwd.clone()
            };
            let project_name = cwd
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("Cursor")
                .to_string();
            let base = DetectedSession::read_only(
                SessionProvider::Cursor,
                SessionSurface::Cursor,
                cwd,
                summary.session_id.clone(),
                project_name,
            );
            sessions.push(DetectedSession {
                started_at_ms: summary.started_at_ms,
                official_name: summary.agent_nickname.clone(),
                agent_kind: summary.agent_kind,
                parent_thread_id: summary.parent_thread_id.clone(),
                root_session_id: summary.root_session_id.clone(),
                agent_nickname: summary.agent_nickname.clone(),
                agent_role: summary.agent_role.clone(),
                cursor_summary: Some(summary),
                ..base
            });
        }
        Ok((sessions, DetectionDiagnostics::default()))
    }

    /// For each fresh transcript, whether it stays alive under open-file
    /// evidence. Only Agent CLI root chats are candidates: they have a store
    /// at `chats/<md5(cwd)>/<session-id>/`, which the CLI holds open while
    /// the chat is loaded. IDE chats keep the mtime rule. A candidate's
    /// subagents live and end with it: their work is in the root's store.
    /// A working subagent that pins its parent past the freshness window
    /// does not exempt the root: an Agent CLI killed mid-task would
    /// otherwise stay for hours (issue #131). Any transcript of the tree
    /// written in the last 10 s keeps it.
    fn process_alive_flags(
        &mut self,
        fresh: &[(PathBuf, CursorTranscriptSummary, bool)],
        wall_now: SystemTime,
    ) -> Vec<bool> {
        let mut alive = vec![true; fresh.len()];
        let Some((probe, chats_root)) = self.process_evidence.as_mut() else {
            return alive;
        };
        if !fresh
            .iter()
            .any(|(_, summary, _)| summary.agent_kind == AgentKind::Root)
        {
            return alive;
        }
        let cli_chats = cli_chat_ids(chats_root);
        let candidate_roots: HashSet<&str> = fresh
            .iter()
            .filter(|(_, summary, _)| {
                summary.agent_kind == AgentKind::Root && cli_chats.contains(&summary.session_id)
            })
            .map(|(_, summary, _)| summary.session_id.as_str())
            .collect();
        // Each transcript of a candidate tree, with the root it belongs to.
        let members: Vec<(usize, &str)> = fresh
            .iter()
            .enumerate()
            .filter_map(|(index, (_, summary, _))| {
                let root = cursor_tree_root(summary);
                candidate_roots.contains(root).then_some((index, root))
            })
            .collect();
        if members.is_empty() {
            return alive;
        }
        let evidence = probe.scan();
        // The store is the root's, so every member is checked against it.
        let liveness: Vec<OpenFileCandidate<'_>> = members
            .iter()
            .map(|&(index, root)| OpenFileCandidate {
                key: root,
                modified_ms: file_modified_ms(&fresh[index].0),
            })
            .collect();
        let now_ms = wall_now
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_millis() as i64)
            .unwrap_or(0);
        let flags = open_file_alive_flags(&liveness, &evidence, now_ms);
        let live_roots: HashSet<&str> = members
            .iter()
            .zip(&flags)
            .filter(|(_, flag)| **flag)
            .map(|(&(_, root), _)| root)
            .collect();
        for &(index, root) in &members {
            alive[index] = live_roots.contains(root);
        }
        alive
    }

    fn summary_for(
        &mut self,
        path: &Path,
        transcript: &TranscriptRef,
    ) -> Result<CursorTranscriptSummary, SessionDetectorError> {
        const MAX_READ_ATTEMPTS: usize = 3;

        for _ in 0..MAX_READ_ATTEMPTS {
            let (stamp, summary) = self.summary_for_once(path, transcript)?;
            let after = file_stamp(path)?;
            if stamp == after {
                return Ok(summary);
            }
            self.cache.remove(path);
        }

        Err(SessionDetectorError::Parse(format!(
            "Cursor transcript changed while reading: {}",
            path.display()
        )))
    }

    fn summary_for_once(
        &mut self,
        path: &Path,
        transcript: &TranscriptRef,
    ) -> Result<(FileStamp, CursorTranscriptSummary), SessionDetectorError> {
        let stamp = file_stamp(path)?;
        if let Some(cached) = self.cache.get(path) {
            if cached.stamp == stamp && stamp.supports_unchanged_fast_path() {
                return Ok((stamp, cached.summary.clone()));
            }
        }
        let (
            existing,
            start_offset,
            resumed_prefix,
            resumed_full_verification,
            inherited_next_full_verify_offset,
        ) = match self.cache.get(path) {
            Some(cached) if stamp.len > cached.offset => {
                // Cursor keeps its growth-only checkpoint rule: a full
                // validation is due for small prefixes or once the current
                // length reaches the scheduled checkpoint. Passing `now` as
                // the last full validation disables the shared 60 s
                // deadline, and 0 forces the checkpoint when it is due.
                let checkpoint = if stamp.len >= cached.next_full_verify_offset {
                    0
                } else {
                    cached.next_full_verify_offset
                };
                let now = Instant::now();
                match validate_cached_prefix(path, cached.prefix, checkpoint, now, now) {
                    Some(validation) => {
                        #[cfg(test)]
                        {
                            self.prefix_verification_bytes = self
                                .prefix_verification_bytes
                                .saturating_add(validation.bytes_read);
                        }
                        (
                            Some(cached.summary.clone()),
                            cached.offset,
                            Some(validation.snapshot),
                            validation.kind == PrefixValidationKind::Full,
                            Some(cached.next_full_verify_offset),
                        )
                    }
                    None => (None, 0, None, false, None),
                }
            }
            _ => (None, 0, None, false, None),
        };
        #[cfg(test)]
        {
            self.parse_count += 1;
        }
        let (mut summary, offset) =
            parse_transcript_range(path, transcript, true, start_offset, existing)?;
        if summary.cwd.as_os_str().is_empty() {
            summary.cwd = decode_cursor_project_key(&transcript.project_key);
        }
        let full_prefix_validation = resumed_prefix.is_none() || resumed_full_verification;
        let snapshot = if let Some(previous) = resumed_prefix {
            // Extend the verified prefix hash over the appended bytes instead
            // of re-hashing the whole range. Large files use a bounded guard
            // between geometrically scheduled full-prefix validations.
            extend_prefix_snapshot(path, start_offset, offset, previous).map_err(|_| {
                SessionDetectorError::Parse(format!(
                    "Cursor transcript suffix changed while hashing: {}",
                    path.display()
                ))
            })?
        } else {
            hash_file_prefix(path, offset).map_err(|_| {
                SessionDetectorError::Parse(format!(
                    "Cursor transcript prefix could not be hashed: {}",
                    path.display()
                ))
            })?
        };
        let next_full_verify_offset = if full_prefix_validation {
            next_full_verify_offset(offset)
        } else {
            inherited_next_full_verify_offset.unwrap_or_else(|| next_full_verify_offset(offset))
        };
        self.cache.insert(
            path.to_path_buf(),
            CacheEntry {
                stamp,
                offset,
                prefix: snapshot,
                next_full_verify_offset,
                summary: summary.clone(),
            },
        );
        Ok((stamp, summary))
    }
}

impl SessionSource for CursorSessionSource {
    fn detect(
        &mut self,
    ) -> Result<(Vec<DetectedSession>, DetectionDiagnostics), SessionDetectorError> {
        self.detect_at(SystemTime::now())
    }

    fn backend_name(&self) -> &'static str {
        "cursor-transcript"
    }
}

pub fn find_cursor_conversation_with_progress(
    session_id: &str,
    include_tools: bool,
    on_progress: &mut dyn FnMut(u64, u64),
) -> Result<Vec<CursorMessage>, String> {
    let home = dirs::home_dir().ok_or("Failed to get home directory")?;
    find_cursor_conversation_under(
        &home.join(".cursor").join("projects"),
        session_id,
        include_tools,
        on_progress,
    )
}

pub fn find_cursor_conversation_under(
    projects_root: &Path,
    session_id: &str,
    include_tools: bool,
    on_progress: &mut dyn FnMut(u64, u64),
) -> Result<Vec<CursorMessage>, String> {
    let Some(transcript) = collect_transcript_refs(projects_root)
        .into_iter()
        .find(|item| item.session_id == session_id)
    else {
        return Err(format!("Cursor session {session_id} not found"));
    };
    let total = fs::metadata(&transcript.path)
        .map(|meta| meta.len())
        .unwrap_or(0);
    on_progress(0, total);
    let mut summary = parse_transcript(&transcript.path, &transcript, false)
        .map_err(|error| error.to_string())?;
    on_progress(total, total);
    if !include_tools {
        summary
            .messages
            .retain(|message| !matches!(message.message_type, MessageType::ToolUse));
    }
    Ok(summary.messages)
}

pub fn cursor_history_entries(home_dir: &Path) -> Vec<crate::session::history::HistoryEntry> {
    let projects_root = home_dir.join(".cursor").join("projects");
    // Cursor's state.vscdb is a global, frequently multi-gigabyte database.
    // The overlay is only a title/cwd nicety, so never scan it on the History
    // request's critical path. The background loader fills the cache for the
    // next refresh; small databases still get a short compatibility grace wait.
    let composers = cursor_history_composer_overlays(default_vscdb_path(home_dir).as_deref());
    let entries: Vec<_> = collect_transcript_refs(&projects_root)
        .into_iter()
        .filter(|item| item.agent_kind == AgentKind::Root)
        .map(|item| {
            let display = cursor_history_first_prompt(&item.path)
                .unwrap_or_else(|| "(No conversation yet)".to_string());
            let mut cwd = decode_cursor_project_key(&item.project_key);
            let mut cursor_title = None;
            if let Some(overlay) = composers.get(&item.session_id) {
                if let Some(overlay_cwd) = &overlay.cwd {
                    cwd = overlay_cwd.clone();
                }
                cursor_title = overlay.name.clone();
            }
            let project_name = cwd
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("Cursor")
                .to_string();
            let timestamp = fs::metadata(&item.path)
                .ok()
                .and_then(|meta| meta.modified().ok())
                .and_then(system_time_millis)
                .unwrap_or(0)
                .max(0) as u64;
            crate::session::history::HistoryEntry {
                session_id: item.session_id,
                repo_root: None,
                worktree: None,
                tree: None,
                display,
                timestamp,
                project: cwd.to_string_lossy().into_owned(),
                project_name,
                custom_title: None,
                codex_title: None,
                cursor_title,
                ai_title: None,
                provider: "cursor".to_string(),
                surface: Some("cursor".to_string()),
                agent_kind: Some("root".to_string()),
                source_gone: false,
            }
        })
        .collect();

    // Cursor keeps a copy of a chat's transcript under every project folder it
    // has lived in (for example `empty-window` and then the real workspace).
    // History rows are keyed by session id, so keep only the newest copy.
    let mut newest: HashMap<String, crate::session::history::HistoryEntry> = HashMap::new();
    for entry in entries {
        match newest.get(&entry.session_id) {
            Some(kept) if kept.timestamp >= entry.timestamp => {}
            _ => {
                newest.insert(entry.session_id.clone(), entry);
            }
        }
    }
    newest.into_values().collect()
}

/// The transcript each [`cursor_history_entries`] row is read from, by
/// session id: the newest copy of each root chat. Names and metadata only;
/// for the local index, which records where a session's source lives.
pub(crate) fn cursor_root_transcript_paths(home_dir: &Path) -> HashMap<String, PathBuf> {
    let projects_root = home_dir.join(".cursor").join("projects");
    let mut newest: HashMap<String, (i64, PathBuf)> = HashMap::new();
    for item in collect_transcript_refs(&projects_root) {
        if item.agent_kind != AgentKind::Root {
            continue;
        }
        let modified = fs::metadata(&item.path)
            .ok()
            .and_then(|meta| meta.modified().ok())
            .and_then(system_time_millis)
            .unwrap_or(0);
        match newest.get(&item.session_id) {
            Some((kept, kept_path)) if (*kept, kept_path) >= (modified, &item.path) => {}
            _ => {
                newest.insert(item.session_id, (modified, item.path));
            }
        }
    }
    newest
        .into_iter()
        .map(|(id, (_, path))| (id, path))
        .collect()
}

/// Read only through the first user turn for a history row. The conversation
/// parser also indexes every message and tool result, which is unnecessary for
/// a row that only needs its first prompt and can dominate a large archive.
fn cursor_history_first_prompt(path: &Path) -> Option<String> {
    let file = File::open(path).ok()?;
    for line in BufReader::new(file).lines() {
        let Ok(line) = line else { continue };
        let Ok(value) = serde_json::from_str::<Value>(line.trim()) else {
            continue;
        };
        if value.get("role").and_then(Value::as_str) != Some("user") {
            continue;
        }
        let Some(blocks) = value.pointer("/message/content").and_then(Value::as_array) else {
            continue;
        };
        let raw = collect_text_blocks(blocks);
        let prompt = extract_user_query(&raw);
        if !prompt.is_empty() {
            return Some(prompt);
        }
    }
    None
}

#[derive(Default)]
struct HistoryComposerCache {
    stamp: Option<ComposerDbStamp>,
    map: std::sync::Arc<HashMap<String, ComposerOverlay>>,
    pending: Option<
        std::sync::mpsc::Receiver<(Option<ComposerDbStamp>, HashMap<String, ComposerOverlay>)>,
    >,
}

static HISTORY_COMPOSER_CACHE: std::sync::LazyLock<std::sync::Mutex<HistoryComposerCache>> =
    std::sync::LazyLock::new(|| std::sync::Mutex::new(HistoryComposerCache::default()));

fn cursor_history_composer_overlays(
    path: Option<&Path>,
) -> std::sync::Arc<HashMap<String, ComposerOverlay>> {
    let mut cache = HISTORY_COMPOSER_CACHE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    history_composer_overlays(&mut cache, path)
}

fn history_composer_overlays(
    cache: &mut HistoryComposerCache,
    path: Option<&Path>,
) -> std::sync::Arc<HashMap<String, ComposerOverlay>> {
    if composer_db_missing(path) {
        // Retire any pre-disappearance worker before accepting its result.
        *cache = HistoryComposerCache::default();
        return cache.map.clone();
    }
    if let Some(rx) = cache.pending.take() {
        match rx.try_recv() {
            Ok((stamp, map)) => {
                if stamp.is_some() && stamp == composer_db_stamp(path) {
                    cache.stamp = stamp;
                    cache.map = std::sync::Arc::new(map);
                }
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => cache.pending = Some(rx),
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {}
        }
    }
    let stamp = composer_db_stamp(path);
    if stamp == cache.stamp {
        return cache.map.clone();
    }
    if let Some(path) = path.filter(|path| path.is_file()) {
        if cache.pending.is_none() {
            let (tx, rx) = std::sync::mpsc::channel();
            cache.pending = Some(rx);
            let path = path.to_path_buf();
            std::thread::Builder::new()
                .name("cursor-history-composer-map".into())
                .spawn(move || {
                    if let Ok(snapshot) = load_composer_snapshot(&path, load_composer_map) {
                        let _ = tx.send(snapshot);
                    }
                })
                .ok();
        }
        // Preserve synchronous behavior for ordinary small databases and
        // tests; never make a multi-gigabyte database delay the request.
        let small = fs::metadata(path)
            .map(|meta| meta.len() <= 32 * 1024 * 1024)
            .unwrap_or(false);
        if small {
            if let Some(rx) = cache.pending.take() {
                match rx.recv_timeout(Duration::from_millis(100)) {
                    Ok((loaded_stamp, map)) => {
                        if loaded_stamp.is_some() && loaded_stamp == composer_db_stamp(Some(path)) {
                            cache.stamp = loaded_stamp;
                            cache.map = std::sync::Arc::new(map);
                        }
                    }
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout) => cache.pending = Some(rx),
                    Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {}
                }
            }
        }
    }
    // The database may also disappear during the compatibility grace wait.
    if composer_db_missing(path) {
        *cache = HistoryComposerCache::default();
    }
    cache.map.clone()
}

pub fn list_session_ids(home_dir: &Path, prefix: &str) -> Vec<String> {
    collect_transcript_refs(&home_dir.join(".cursor").join("projects"))
        .into_iter()
        .map(|item| item.session_id)
        .filter(|id| id.starts_with(prefix))
        .collect()
}

pub fn search_cursor_transcripts(
    home_dir: &Path,
    query_norm: &str,
    case_sensitive: bool,
    whole_word: bool,
    phrase_match: fn(&str, &str, bool) -> bool,
    extract_snippet: fn(&str, &str, &str) -> String,
) -> Vec<crate::session::history::DeepSearchHit> {
    let mut hits = Vec::new();
    let projects_root = home_dir.join(".cursor").join("projects");
    for item in collect_transcript_refs(&projects_root)
        .into_iter()
        .filter(|item| item.agent_kind == AgentKind::Root)
    {
        let Ok(summary) = parse_transcript(&item.path, &item, true) else {
            continue;
        };
        let cwd = if summary.cwd.as_os_str().is_empty() {
            decode_cursor_project_key(&item.project_key)
        } else {
            summary.cwd.clone()
        };
        for message in &summary.messages {
            let text = &message.content;
            let norm = if case_sensitive {
                text.clone()
            } else {
                text.to_lowercase()
            };
            if !phrase_match(&norm, query_norm, whole_word) {
                continue;
            }
            let snippet = extract_snippet(text, &norm, query_norm);
            if snippet.is_empty() {
                continue;
            }
            hits.push(crate::session::history::DeepSearchHit {
                session_id: item.session_id.clone(),
                snippet,
                project_path: Some(cwd.to_string_lossy().into_owned()),
                modified: Some(summary.last_timestamp.clone()),
                provider: "cursor".to_string(),
                surface: Some("cursor".to_string()),
                agent_kind: if item.agent_kind == AgentKind::Subagent {
                    "subagent".to_string()
                } else {
                    "root".to_string()
                },
            });
            break;
        }
    }
    hits
}

fn default_vscdb_path(home: &Path) -> Option<PathBuf> {
    #[cfg(target_os = "macos")]
    {
        Some(
            home.join("Library")
                .join("Application Support")
                .join("Cursor")
                .join("User")
                .join("globalStorage")
                .join("state.vscdb"),
        )
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = home;
        None
    }
}

/// The root chat a transcript belongs to: its own id for a root, else the
/// root (or, failing that, the parent) it names.
fn cursor_tree_root(summary: &CursorTranscriptSummary) -> &str {
    if summary.agent_kind == AgentKind::Root {
        return &summary.session_id;
    }
    summary
        .root_session_id
        .as_deref()
        .or(summary.parent_thread_id.as_deref())
        .unwrap_or(&summary.session_id)
}

/// Session ids of every Agent CLI chat (`chats/<hash>/<session-id>/`).
fn cli_chat_ids(chats_root: &Path) -> HashSet<String> {
    let mut ids = HashSet::new();
    let Ok(hash_dirs) = fs::read_dir(chats_root) else {
        return ids;
    };
    for hash_dir in hash_dirs.flatten() {
        let Ok(chats) = fs::read_dir(hash_dir.path()) else {
            continue;
        };
        for chat in chats.flatten() {
            if let Some(session_id) = chat.file_name().to_str() {
                ids.insert(session_id.to_string());
            }
        }
    }
    ids
}

fn file_modified_ms(path: &Path) -> i64 {
    fs::metadata(path)
        .and_then(|metadata| metadata.modified())
        .ok()
        .and_then(|modified| modified.duration_since(UNIX_EPOCH).ok())
        .map(|duration| duration.as_millis() as i64)
        .unwrap_or(0)
}

fn collect_transcript_refs(projects_root: &Path) -> Vec<TranscriptRef> {
    let Ok(projects) = fs::read_dir(projects_root) else {
        return Vec::new();
    };
    let mut refs = Vec::new();
    for project in projects.flatten() {
        let project_path = project.path();
        if !project_path.is_dir() {
            continue;
        }
        let Some(project_key) = project_path
            .file_name()
            .and_then(|name| name.to_str())
            .map(str::to_string)
        else {
            continue;
        };
        let transcripts = project_path.join("agent-transcripts");
        let Ok(sessions) = fs::read_dir(&transcripts) else {
            continue;
        };
        for session_dir in sessions.flatten() {
            let session_path = session_dir.path();
            if !session_path.is_dir() {
                continue;
            }
            let Some(parent_id) = session_path
                .file_name()
                .and_then(|name| name.to_str())
                .map(str::to_string)
            else {
                continue;
            };
            if !looks_like_uuid(&parent_id) {
                continue;
            }
            let parent_file = session_path.join(format!("{parent_id}.jsonl"));
            if parent_file.is_file() {
                refs.push(TranscriptRef {
                    path: parent_file,
                    session_id: parent_id.clone(),
                    agent_kind: AgentKind::Root,
                    parent_thread_id: None,
                    project_key: project_key.clone(),
                });
            }
            let subagents = session_path.join("subagents");
            let Ok(children) = fs::read_dir(&subagents) else {
                continue;
            };
            for child in children.flatten() {
                let child_path = child.path();
                if child_path.extension().and_then(|ext| ext.to_str()) != Some("jsonl") {
                    continue;
                }
                let Some(child_id) = child_path
                    .file_stem()
                    .and_then(|name| name.to_str())
                    .map(str::to_string)
                else {
                    continue;
                };
                if !looks_like_uuid(&child_id) {
                    continue;
                }
                refs.push(TranscriptRef {
                    path: child_path,
                    session_id: child_id,
                    agent_kind: AgentKind::Subagent,
                    parent_thread_id: Some(parent_id.clone()),
                    project_key: project_key.clone(),
                });
            }
        }
    }
    refs
}

/// The record health of one transcript, as the detector reads it.
#[cfg(test)]
pub(crate) fn summarize_for_test(path: &Path) -> super::record_health::RecordHealth {
    let transcript = TranscriptRef {
        path: path.to_path_buf(),
        session_id: "test".into(),
        agent_kind: AgentKind::Root,
        parent_thread_id: None,
        project_key: String::new(),
    };
    parse_transcript(path, &transcript, true)
        .unwrap()
        .record_health
}

fn parse_transcript(
    path: &Path,
    transcript: &TranscriptRef,
    compact: bool,
) -> Result<CursorTranscriptSummary, SessionDetectorError> {
    let (summary, _) = parse_transcript_range(path, transcript, compact, 0, None)?;
    Ok(summary)
}

fn parse_transcript_range(
    path: &Path,
    transcript: &TranscriptRef,
    compact: bool,
    start_offset: u64,
    existing: Option<CursorTranscriptSummary>,
) -> Result<(CursorTranscriptSummary, u64), SessionDetectorError> {
    let mut file = File::open(path)?;
    let metadata = fs::metadata(path)?;
    let modified = metadata.modified().ok().and_then(system_time_millis);
    let created = metadata.created().ok().and_then(system_time_millis);
    let last_timestamp = modified
        .and_then(chrono::DateTime::<chrono::Utc>::from_timestamp_millis)
        .map(|dt| dt.to_rfc3339())
        .unwrap_or_default();
    let mut saw_lifecycle = existing.is_some();
    let mut summary = existing.unwrap_or_else(|| CursorTranscriptSummary {
        session_id: transcript.session_id.clone(),
        agent_kind: transcript.agent_kind,
        parent_thread_id: transcript.parent_thread_id.clone(),
        root_session_id: Some(
            transcript
                .parent_thread_id
                .clone()
                .unwrap_or_else(|| transcript.session_id.clone()),
        ),
        started_at_ms: created.or(modified),
        last_timestamp: last_timestamp.clone(),
        ..CursorTranscriptSummary::default()
    });
    summary.last_timestamp = last_timestamp;

    file.seek(SeekFrom::Start(start_offset))?;
    let mut reader = BufReader::new(file);
    let mut offset = start_offset;
    loop {
        let mut buf = Vec::new();
        let bytes_read = reader.read_until(b'\n', &mut buf)?;
        if bytes_read == 0 {
            break;
        }
        if !buf.ends_with(b"\n") {
            break;
        }
        offset += bytes_read as u64;
        let Ok(line) = std::str::from_utf8(&buf) else {
            continue;
        };
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let Ok(value) = serde_json::from_str::<Value>(line) else {
            // Only complete lines get here (a cut last line stopped above).
            summary
                .record_health
                .observe_unreadable(SessionProvider::Cursor);
            continue;
        };
        summary
            .record_health
            .observe_value(super::SessionProvider::Cursor, &value);
        if apply_transcript_line(&mut summary, &value, compact) {
            saw_lifecycle = true;
        }
    }
    summary.empty = summary.messages.is_empty();
    if summary.empty && !saw_lifecycle {
        summary.lifecycle = CursorLifecycle::Working;
    }
    Ok((summary, offset))
}

fn apply_transcript_line(
    summary: &mut CursorTranscriptSummary,
    value: &Value,
    compact: bool,
) -> bool {
    if value.get("type").and_then(Value::as_str) == Some("turn_ended") {
        summary.lifecycle = CursorLifecycle::Idle;
        return true;
    }
    let Some(role) = value.get("role").and_then(Value::as_str) else {
        return false;
    };
    summary.lifecycle = CursorLifecycle::Working;
    let content_blocks = value
        .pointer("/message/content")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();

    match role {
        "user" => {
            let raw = collect_text_blocks(&content_blocks);
            let content = extract_user_query(&raw);
            if content.is_empty() {
                return true;
            }
            if summary.agent_kind == AgentKind::Subagent {
                if let Some(role_name) = infer_subagent_role(&content) {
                    if summary.agent_role.is_none() {
                        summary.agent_role = Some(role_name);
                    }
                }
            }
            push_monitor_message(summary, "user", MessageType::User, content, compact);
        }
        "assistant" => {
            let text = collect_text_blocks(&content_blocks);
            if !text.is_empty() {
                push_monitor_message(summary, "assistant", MessageType::Assistant, text, compact);
            }
            for block in &content_blocks {
                if block.get("type").and_then(Value::as_str) != Some("tool_use") {
                    continue;
                }
                let name = block.get("name").and_then(Value::as_str).unwrap_or("tool");
                let input = block.get("input").cloned().unwrap_or(Value::Null);
                if name == "Task" && summary.agent_kind == AgentKind::Subagent {
                    if let Some(subagent_type) = input.get("subagent_type").and_then(Value::as_str)
                    {
                        if summary.agent_role.is_none() {
                            summary.agent_role = Some(subagent_type.to_string());
                        }
                    }
                }
                let content = format!("{name} {}", compact_json(&input));
                push_monitor_message(summary, "assistant", MessageType::ToolUse, content, compact);
            }
        }
        _ => {}
    }
    true
}

fn push_monitor_message(
    summary: &mut CursorTranscriptSummary,
    role: &str,
    message_type: MessageType,
    content: String,
    compact: bool,
) {
    let content = if compact {
        truncate_chars(&content, MONITOR_MESSAGE_CHARS)
    } else {
        content
    };
    summary.messages.push(CursorMessage {
        timestamp: summary.last_timestamp.clone(),
        role: role.to_string(),
        message_type,
        content,
    });
}

fn collect_text_blocks(blocks: &[Value]) -> String {
    blocks
        .iter()
        .filter(|block| block.get("type").and_then(Value::as_str) == Some("text"))
        .filter_map(|block| block.get("text").and_then(Value::as_str))
        .collect::<Vec<_>>()
        .join("\n")
}

pub(crate) fn extract_user_query(text: &str) -> String {
    if let Some(start) = text.find("<user_query>") {
        let rest = &text[start + "<user_query>".len()..];
        if let Some(end) = rest.find("</user_query>") {
            return rest[..end].trim().to_string();
        }
        return rest.trim().to_string();
    }
    if let Some(end) = text.find("</timestamp>") {
        return text[end + "</timestamp>".len()..].trim().to_string();
    }
    text.trim().to_string()
}

fn infer_subagent_role(prompt: &str) -> Option<String> {
    let lower = prompt.to_lowercase();
    if lower.contains("subagent_type") {
        return None;
    }
    for marker in ["explore", "generalpurpose", "general-purpose", "bugbot"] {
        if lower.contains(marker) {
            return Some(marker.replace('-', ""));
        }
    }
    None
}

/// Cursor replaces every non-alphanumeric character in a project path with `-`,
/// including `/`, `.` and `_`. `/Users/first.last/pr/my_project` is stored as
/// `Users-first-last-pr-my-project`. Matching hyphen-joined names with `exists()`
/// therefore misses folders that used `.` or `_`.
fn encode_cursor_component(name: &str) -> String {
    name.chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect()
}

fn encoded_token_fits(rest: &str, token: &str) -> bool {
    !token.is_empty()
        && (rest == token
            || rest
                .strip_prefix(token)
                .is_some_and(|tail| tail.starts_with('-')))
}

pub(crate) fn decode_cursor_project_key(encoded: &str) -> PathBuf {
    if encoded.is_empty() {
        return PathBuf::from("/");
    }
    let root = PathBuf::from("/");
    let mut budget = DECODE_READ_DIR_BUDGET;
    if let Some(found) = resolve_cursor_key(&root, encoded, &mut budget) {
        return found;
    }
    // Nothing on disk spells the whole key: keep the longest directory prefix
    // that matches and append the rest unchanged.
    let mut current = root;
    let mut rest = encoded;
    while !rest.is_empty() {
        match cursor_key_candidates(&current, rest).into_iter().next() {
            Some((consumed, next)) => {
                current = next;
                rest = strip_separator(&rest[consumed..]);
            }
            None => {
                current = current.join(rest);
                break;
            }
        }
    }
    current
}

/// Upper bound on directories read while backtracking through one key.
const DECODE_READ_DIR_BUDGET: usize = 256;

fn strip_separator(rest: &str) -> &str {
    rest.strip_prefix('-').unwrap_or(rest)
}

/// Directories in `dir` whose encoded name starts `rest`, longest match first;
/// on a tie, a name that is already hyphenated wins.
fn cursor_key_candidates(dir: &Path, rest: &str) -> Vec<(usize, PathBuf)> {
    let mut found: Vec<(usize, bool, PathBuf)> = Vec::new();
    let Ok(entries) = fs::read_dir(dir) else {
        return probe_hyphenated_children(dir, rest);
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name_str) = name.to_str() else {
            continue;
        };
        let encoded_name = encode_cursor_component(name_str);
        let consumed = if encoded_token_fits(rest, &encoded_name) {
            encoded_name.len()
        } else if name_str != encoded_name && encoded_token_fits(rest, name_str) {
            name_str.len()
        } else {
            continue;
        };
        let path = dir.join(name_str);
        // A project path is made of directories; a sibling file such as
        // `foo.bar` must not swallow `foo/bar/project`.
        if !path.is_dir() {
            continue;
        }
        found.push((consumed, name_str == encoded_name, path));
    }
    found.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.cmp(&a.1)));
    found.into_iter().map(|(n, _, p)| (n, p)).collect()
}

/// For a directory that can be searched but not listed (mode 0711): try the
/// hyphen-joined prefixes of `rest` as names, longest first. Names with `.` or
/// `_` can't be recovered this way, but plain and hyphenated ones still can.
fn probe_hyphenated_children(dir: &Path, rest: &str) -> Vec<(usize, PathBuf)> {
    let parts: Vec<&str> = rest.split('-').collect();
    (1..=parts.len())
        .rev()
        .filter_map(|j| {
            let name = parts[..j].join("-");
            if name.is_empty() {
                return None;
            }
            let path = dir.join(&name);
            path.is_dir().then_some((name.len(), path))
        })
        .collect()
}

/// Depth-first search for a directory whose full path encodes to `rest`.
fn resolve_cursor_key(dir: &Path, rest: &str, budget: &mut usize) -> Option<PathBuf> {
    if *budget == 0 {
        return None;
    }
    *budget -= 1;
    for (consumed, next) in cursor_key_candidates(dir, rest) {
        let remaining = strip_separator(&rest[consumed..]);
        if remaining.is_empty() {
            return Some(next);
        }
        if let Some(found) = resolve_cursor_key(&next, remaining, budget) {
            return Some(found);
        }
    }
    None
}

fn looks_like_uuid(value: &str) -> bool {
    let bytes = value.as_bytes();
    bytes.len() == 36
        && bytes[8] == b'-'
        && bytes[13] == b'-'
        && bytes[18] == b'-'
        && bytes[23] == b'-'
}

fn file_stamp(path: &Path) -> Result<FileStamp, SessionDetectorError> {
    Ok(FileVersion::read(path)?)
}

fn file_age_secs(path: &Path, wall_now: SystemTime) -> u64 {
    fs::metadata(path)
        .and_then(|meta| meta.modified())
        .ok()
        .and_then(|modified| wall_now.duration_since(modified).ok())
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}

fn system_time_millis(time: SystemTime) -> Option<i64> {
    time.duration_since(UNIX_EPOCH)
        .ok()
        .map(|duration| duration.as_millis() as i64)
}

fn compact_json(value: &Value) -> String {
    serde_json::to_string(value).unwrap_or_default()
}

#[derive(Debug, Clone, Default)]
struct ComposerOverlay {
    name: Option<String>,
    cwd: Option<PathBuf>,
    agent_role: Option<String>,
    generating: bool,
}

fn apply_composer_overlay(
    summary: &mut CursorTranscriptSummary,
    overlay: Option<&ComposerOverlay>,
) {
    let Some(overlay) = overlay else {
        return;
    };
    if let Some(name) = overlay.name.clone() {
        summary.cursor_title = Some(name.clone());
        // Preserve the existing nickname projection for subagent labels and
        // older consumers while exposing the provider title separately.
        summary.agent_nickname = Some(name);
    }
    if let Some(cwd) = overlay.cwd.clone() {
        summary.cwd = cwd;
    }
    if let Some(role) = overlay.agent_role.clone() {
        summary.agent_role = Some(role);
    }
    if overlay.generating {
        summary.lifecycle = CursorLifecycle::Working;
    }
}

impl CursorSessionSource {
    /// Serve the composer overlay without a blocking full-table scan.
    ///
    /// Fast path: the database file is unchanged, reuse the cached map.
    /// Slow path: a background thread reloads; meanwhile serve the previous
    /// map (or empty on cold start). A short grace wait lets small databases
    /// resolve synchronously so titles don't flicker for typical users.
    fn composer_overlays(&mut self) -> std::sync::Arc<HashMap<String, ComposerOverlay>> {
        if composer_db_missing(self.vscdb_path.as_deref()) {
            // Drop the receiver too, so a previous worker cannot restore stale data.
            self.composer_cache = ComposerCache::default();
            return self.composer_cache.map.clone();
        }
        // Harvest a finished background reload, if any.
        if let Some(rx) = self.composer_cache.pending.take() {
            match rx.try_recv() {
                Ok((stamp, map)) => {
                    // Discard the result if the file moved on while loading.
                    if stamp.is_some() && stamp == composer_db_stamp(self.vscdb_path.as_deref()) {
                        self.composer_cache.stamp = stamp;
                        self.composer_cache.map = std::sync::Arc::new(map);
                    }
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    self.composer_cache.pending = Some(rx);
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {}
            }
        }
        let stamp = composer_db_stamp(self.vscdb_path.as_deref());
        if stamp == self.composer_cache.stamp {
            return self.composer_cache.map.clone();
        }
        if self.composer_cache.pending.is_none() {
            if let Some(path) = self.vscdb_path.clone() {
                let (tx, rx) = std::sync::mpsc::channel();
                self.composer_cache.pending = Some(rx);
                std::thread::Builder::new()
                    .name("cursor-composer-map".into())
                    .spawn(move || {
                        if let Ok(snapshot) = load_composer_snapshot(&path, load_composer_map) {
                            let _ = tx.send(snapshot);
                        }
                    })
                    .ok();
                // Grace wait: small databases finish immediately; huge ones
                // fall through and backfill on a later poll.
                if let Some(rx) = self.composer_cache.pending.take() {
                    match rx.recv_timeout(Duration::from_millis(300)) {
                        Ok((stamp, map)) => {
                            if stamp.is_some()
                                && stamp == composer_db_stamp(self.vscdb_path.as_deref())
                            {
                                self.composer_cache.stamp = stamp;
                                self.composer_cache.map = std::sync::Arc::new(map);
                            }
                        }
                        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                            self.composer_cache.pending = Some(rx);
                        }
                        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {}
                    }
                }
            }
        }
        if composer_db_missing(self.vscdb_path.as_deref()) {
            self.composer_cache = ComposerCache::default();
        }
        self.composer_cache.map.clone()
    }
}

// An unavailable stamp alone is not proof of deletion: preserve the last-good
// overlay on permission/metadata/read failures, and let the next poll retry.
fn composer_db_missing(path: Option<&Path>) -> bool {
    match path {
        None => true,
        Some(path) => {
            matches!(fs::metadata(path), Err(error) if error.kind() == std::io::ErrorKind::NotFound)
        }
    }
}

/// Two metadata reads, independent of database size. WAL commits can leave
/// the main database untouched; include WAL creation, writes and removal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ComposerDbStamp {
    database: FileVersion,
    wal: Option<FileVersion>,
}

fn composer_db_stamp(path: Option<&Path>) -> Option<ComposerDbStamp> {
    let path = path?;
    let mut wal_path = path.as_os_str().to_os_string();
    wal_path.push("-wal");
    Some(ComposerDbStamp {
        database: FileVersion::read(path).ok()?,
        wal: FileVersion::read(Path::new(&wal_path)).ok(),
    })
}

fn load_composer_snapshot(
    path: &Path,
    load: impl FnOnce(&Path) -> Result<HashMap<String, ComposerOverlay>, rusqlite::Error>,
) -> Result<(Option<ComposerDbStamp>, HashMap<String, ComposerOverlay>), rusqlite::Error> {
    // Stamp before reading so harvest rejects a database changed during load.
    let stamp = composer_db_stamp(Some(path));
    let map = load(path)?;
    Ok((stamp, map))
}

fn load_composer_map(path: &Path) -> Result<HashMap<String, ComposerOverlay>, rusqlite::Error> {
    read_composer_overlays(path)
}

fn read_composer_overlays(
    path: &Path,
) -> Result<HashMap<String, ComposerOverlay>, rusqlite::Error> {
    let uri = format!("file:{}?mode=ro", path.display());
    let conn = rusqlite::Connection::open_with_flags(
        &uri,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_URI,
    )?;
    conn.busy_timeout(Duration::from_millis(50))?;
    let mut stmt =
        // A range on the key, which its index answers. `LIKE` read every
        // row of the table: 20 s on a database of 1.5 GB for 109 rows.
        // `;` is the character after `:`; the rows are the same, since a
        // key in another case is dropped below anyway.
        conn.prepare(
            "SELECT key, value FROM cursorDiskKV \
             WHERE key >= 'composerData:' AND key < 'composerData;'",
        )?;
    let rows = stmt.query_map([], |row| {
        let key: String = row.get(0)?;
        let value: String = row.get(1)?;
        Ok((key, value))
    })?;
    let mut map = HashMap::new();
    for row in rows {
        let row = row?;
        let Some(id) = row.0.strip_prefix("composerData:") else {
            continue;
        };
        if let Some(overlay) = parse_composer_overlay(&row.1) {
            map.insert(id.to_string(), overlay);
        }
    }
    Ok(map)
}

#[derive(Debug, Deserialize)]
struct ComposerDataFile {
    name: Option<String>,
    #[serde(rename = "workspaceIdentifier")]
    workspace_identifier: Option<WorkspaceIdentifier>,
    #[serde(rename = "subagentInfo")]
    subagent_info: Option<SubagentInfoFile>,
    #[serde(rename = "generatingBubbleIds")]
    generating_bubble_ids: Option<Vec<Value>>,
}

#[derive(Debug, Deserialize)]
struct WorkspaceIdentifier {
    uri: Option<WorkspaceUri>,
}

#[derive(Debug, Deserialize)]
struct WorkspaceUri {
    #[serde(rename = "fsPath")]
    fs_path: Option<String>,
}

#[derive(Debug, Deserialize)]
struct SubagentInfoFile {
    #[serde(rename = "subagentTypeName")]
    subagent_type_name: Option<String>,
}

fn parse_composer_overlay(raw: &str) -> Option<ComposerOverlay> {
    let data: ComposerDataFile = serde_json::from_str(raw).ok()?;
    Some(ComposerOverlay {
        name: data.name.filter(|name| !name.is_empty()),
        cwd: data
            .workspace_identifier
            .and_then(|workspace| workspace.uri)
            .and_then(|uri| uri.fs_path)
            .map(PathBuf::from),
        agent_role: data
            .subagent_info
            .and_then(|info| info.subagent_type_name)
            .filter(|name| !name.is_empty()),
        generating: data
            .generating_bubble_ids
            .is_some_and(|ids| !ids.is_empty()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::cache::{EXACT_PREFIX_VERIFY_LIMIT, PREFIX_GUARD_BYTES};
    use std::io::Write;
    use std::time::{Duration, Instant};

    const PARENT: &str = "aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa";
    const CHILD_RUNNING: &str = "bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbbb";
    const CHILD_DONE: &str = "cccccccc-cccc-cccc-cccc-cccccccccccc";

    fn write_jsonl(path: &Path, lines: &[&str]) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        let mut file = File::create(path).unwrap();
        for line in lines {
            writeln!(file, "{line}").unwrap();
        }
    }

    fn user_line(text: &str) -> String {
        format!(
            r#"{{"role":"user","message":{{"content":[{{"type":"text","text":"<timestamp>Wednesday, Aug 19, 2026, 9:31 PM (UTC+8)</timestamp>\n<user_query>\n{text}\n</user_query>"}}]}}}}"#
        )
    }

    fn assistant_line(text: &str) -> String {
        format!(
            r#"{{"role":"assistant","message":{{"content":[{{"type":"text","text":"{text}"}}]}}}}"#
        )
    }

    fn tool_line(name: &str, extra: &str) -> String {
        format!(
            r#"{{"role":"assistant","message":{{"content":[{{"type":"tool_use","name":"{name}","input":{extra}}}]}}}}"#
        )
    }

    // ── Open-file evidence (Agent CLI) ────────────────────────────────

    use crate::session::agent_liveness::OpenFileEvidence;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    /// md5("/w/demo"), as the CLI names the chat-store directory.
    const CLI_CHAT_HASH: &str = "1b8f22aeabcb398013648f7154e8d9ac";

    struct FakeProbe {
        evidence: OpenFileEvidence,
        scans: Arc<AtomicUsize>,
    }

    impl OpenFileProbe for FakeProbe {
        fn scan(&mut self) -> OpenFileEvidence {
            self.scans.fetch_add(1, Ordering::SeqCst);
            self.evidence.clone()
        }
    }

    /// Agent CLI processes hold these chat stores open.
    fn open_chats(ids: &[&str]) -> OpenFileEvidence {
        OpenFileEvidence::Open(ids.iter().map(|id| id.to_string()).collect())
    }

    /// One root chat written `age` ago; `cli` adds its Agent CLI chat store.
    fn liveness_source(
        tmp: &Path,
        cli: bool,
        working: bool,
        age: Duration,
        evidence: OpenFileEvidence,
    ) -> (CursorSessionSource, Arc<AtomicUsize>) {
        let projects = tmp.join("projects");
        let chats = tmp.join("chats");
        fs::create_dir_all(&chats).unwrap();
        let path = layout(&projects, "w-demo").join(format!("{PARENT}.jsonl"));
        let mut lines = vec![user_line("hi")];
        if !working {
            lines.push(r#"{"type":"turn_ended","status":"success"}"#.to_string());
        }
        let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
        write_jsonl(&path, &lines);
        File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_times(std::fs::FileTimes::new().set_modified(SystemTime::now() - age))
            .unwrap();
        if cli {
            fs::create_dir_all(chats.join(CLI_CHAT_HASH).join(PARENT)).unwrap();
        }
        let scans = Arc::new(AtomicUsize::new(0));
        let source = CursorSessionSource::at_root(projects).with_process_probe(
            Box::new(FakeProbe {
                evidence,
                scans: scans.clone(),
            }),
            chats,
        );
        (source, scans)
    }

    const MINUTE: Duration = Duration::from_secs(60);

    #[test]
    fn killed_agent_cli_chat_ends_within_a_few_polls() {
        for working in [false, true] {
            // Another Agent CLI (possibly on the reused pid) holds its own chat.
            let tmp = tempfile::tempdir().unwrap();
            let (mut source, _) = liveness_source(
                tmp.path(),
                true,
                working,
                MINUTE,
                open_chats(&["other-chat"]),
            );
            let (sessions, _) = source.detect_at(SystemTime::now()).unwrap();
            assert!(sessions.is_empty(), "working={working}");
        }
    }

    /// Issue #131 for Cursor: an Agent CLI killed while a subagent works.
    /// The working child used to pin its parent past the open-file check, so
    /// both cards stayed for hours. The tree ends with its chat store.
    #[test]
    fn killed_agent_cli_with_a_working_subagent_ends_the_whole_tree() {
        for (evidence, visible) in [(open_chats(&["other-chat"]), 0), (open_chats(&[PARENT]), 2)] {
            let tmp = tempfile::tempdir().unwrap();
            let (mut source, _) = liveness_source(tmp.path(), true, false, MINUTE, evidence);
            let child = layout(&tmp.path().join("projects"), "w-demo")
                .join("subagents")
                .join(format!("{CHILD_RUNNING}.jsonl"));
            write_jsonl(
                &child,
                &[&user_line("still going"), &assistant_line("working")],
            );
            File::options()
                .write(true)
                .open(&child)
                .unwrap()
                .set_times(std::fs::FileTimes::new().set_modified(SystemTime::now() - MINUTE))
                .unwrap();
            let (sessions, _) = source.detect_at(SystemTime::now()).unwrap();
            assert_eq!(sessions.len(), visible, "{:?}", session_ids_of(&sessions));
        }
    }

    fn session_ids_of(sessions: &[DetectedSession]) -> Vec<String> {
        sessions
            .iter()
            .filter_map(|session| session.session_id.clone())
            .collect()
    }

    #[test]
    fn live_agent_cli_keeps_its_chat() {
        let tmp = tempfile::tempdir().unwrap();
        let (mut source, _) =
            liveness_source(tmp.path(), true, false, 20 * MINUTE, open_chats(&[PARENT]));
        let (sessions, _) = source.detect_at(SystemTime::now()).unwrap();
        assert_eq!(sessions.len(), 1);
    }

    #[test]
    fn ide_chat_or_missing_evidence_keeps_the_mtime_rule() {
        let tmp = tempfile::tempdir().unwrap();
        let (mut source, scans) =
            liveness_source(tmp.path(), false, false, MINUTE, open_chats(&[]));
        let (sessions, _) = source.detect_at(SystemTime::now()).unwrap();
        assert_eq!(sessions.len(), 1, "IDE chat has no chat store");
        assert_eq!(scans.load(Ordering::SeqCst), 0, "no candidate, no scan");

        let tmp = tempfile::tempdir().unwrap();
        let (mut source, _) = liveness_source(
            tmp.path(),
            true,
            false,
            MINUTE,
            OpenFileEvidence::Unavailable,
        );
        let (sessions, _) = source.detect_at(SystemTime::now()).unwrap();
        assert_eq!(sessions.len(), 1);

        let tmp = tempfile::tempdir().unwrap();
        let (mut source, _) = liveness_source(
            tmp.path(),
            true,
            false,
            Duration::from_secs(2),
            open_chats(&[]),
        );
        let (sessions, _) = source.detect_at(SystemTime::now()).unwrap();
        assert_eq!(sessions.len(), 1, "written within the grace window");
    }

    fn layout(root: &Path, project_key: &str) -> PathBuf {
        let transcripts = root
            .join(project_key)
            .join("agent-transcripts")
            .join(PARENT);
        fs::create_dir_all(transcripts.join("subagents")).unwrap();
        transcripts
    }

    // Background caches are allowed to return the previous map during the
    // grace wait. Test eventual data rather than scheduler speed under --lib.
    fn wait_for_composer_map(
        mut load: impl FnMut() -> std::sync::Arc<HashMap<String, ComposerOverlay>>,
        ready: impl Fn(&HashMap<String, ComposerOverlay>) -> bool,
    ) -> std::sync::Arc<HashMap<String, ComposerOverlay>> {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let map = load();
            if ready(&map) {
                return map;
            }
            assert!(Instant::now() < deadline, "composer map did not recover");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn wait_for_composer_title(
        load: impl FnMut() -> std::sync::Arc<HashMap<String, ComposerOverlay>>,
        expected: &str,
    ) {
        wait_for_composer_map(load, |map| {
            map.get("test").and_then(|overlay| overlay.name.as_deref()) == Some(expected)
        });
    }

    fn composer_test_db(path: &Path) -> rusqlite::Connection {
        let conn = rusqlite::Connection::open(path).unwrap();
        conn.execute(
            "CREATE TABLE cursorDiskKV (key TEXT PRIMARY KEY, value TEXT)",
            [],
        )
        .unwrap();
        conn.execute(
            r#"INSERT INTO cursorDiskKV VALUES ('composerData:test', '{"name":"before"}')"#,
            [],
        )
        .unwrap();
        conn
    }

    #[test]
    fn composer_stamp_detects_wal_only_commit() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("state.vscdb");
        let conn = composer_test_db(&path);
        conn.execute_batch("PRAGMA journal_mode=WAL; PRAGMA wal_autocheckpoint=0;")
            .unwrap();
        let mut source =
            CursorSessionSource::at_root_with_vscdb(temp.path().to_path_buf(), path.clone());
        let mut history = HistoryComposerCache::default();
        wait_for_composer_title(|| source.composer_overlays(), "before");
        wait_for_composer_title(
            || history_composer_overlays(&mut history, Some(&path)),
            "before",
        );
        let main_before = FileVersion::read(&path).unwrap();
        let before = composer_db_stamp(Some(&path));
        conn.execute("UPDATE cursorDiskKV SET value = '{\"name\":\"after\"}'", [])
            .unwrap();
        assert_eq!(FileVersion::read(&path).unwrap(), main_before);
        assert_ne!(composer_db_stamp(Some(&path)), before);
        wait_for_composer_title(|| source.composer_overlays(), "after");
        wait_for_composer_title(
            || history_composer_overlays(&mut history, Some(&path)),
            "after",
        );
    }

    #[test]
    fn live_composer_cache_retries_busy_read_without_database_change() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("state.vscdb");
        let conn = composer_test_db(&path);
        let mut source =
            CursorSessionSource::at_root_with_vscdb(temp.path().to_path_buf(), path.clone());
        conn.execute_batch("BEGIN EXCLUSIVE;").unwrap();
        let locked_stamp = composer_db_stamp(Some(&path));
        assert!(source.composer_overlays().is_empty());
        assert!(source.composer_cache.stamp.is_none());
        conn.execute_batch("ROLLBACK;").unwrap();
        assert_eq!(composer_db_stamp(Some(&path)), locked_stamp);
        wait_for_composer_title(|| source.composer_overlays(), "before");
        assert_eq!(source.composer_cache.stamp, locked_stamp);
    }

    #[test]
    fn composer_snapshot_uses_version_before_read_and_discards_interleaved_change() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("state.vscdb");
        let conn = composer_test_db(&path);
        let before = composer_db_stamp(Some(&path));
        let snapshot = load_composer_snapshot(&path, |path| {
            let map = load_composer_map(path)?;
            conn.execute("UPDATE cursorDiskKV SET value = '{\"name\":\"after\"}'", [])
                .unwrap();
            Ok(map)
        })
        .unwrap();
        assert_eq!(snapshot.0, before);
        assert_ne!(snapshot.0, composer_db_stamp(Some(&path)));
        let (tx, rx) = std::sync::mpsc::channel();
        tx.send(snapshot.clone()).unwrap();
        let mut source =
            CursorSessionSource::at_root_with_vscdb(temp.path().to_path_buf(), path.clone());
        source.composer_cache.pending = Some(rx);
        wait_for_composer_title(|| source.composer_overlays(), "after");
        let (tx, rx) = std::sync::mpsc::channel();
        tx.send(snapshot).unwrap();
        let mut cache = HistoryComposerCache {
            pending: Some(rx),
            ..Default::default()
        };
        wait_for_composer_title(
            || history_composer_overlays(&mut cache, Some(&path)),
            "after",
        );
    }

    #[test]
    fn history_composer_cache_retries_busy_read_without_database_change() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("state.vscdb");
        let conn = composer_test_db(&path);
        let mut cache = HistoryComposerCache::default();
        conn.execute_batch("BEGIN EXCLUSIVE;").unwrap();
        let locked_stamp = composer_db_stamp(Some(&path));
        assert!(history_composer_overlays(&mut cache, Some(&path)).is_empty());
        // Harvest the failed worker while the lock is still held.
        for _ in 0..20 {
            history_composer_overlays(&mut cache, Some(&path));
            if cache.stamp.is_some() || cache.pending.is_none() {
                break;
            }
        }
        assert!(cache.pending.is_none());
        assert!(cache.stamp.is_none());
        conn.execute_batch("ROLLBACK;").unwrap();
        assert_eq!(composer_db_stamp(Some(&path)), locked_stamp);
        wait_for_composer_title(
            || history_composer_overlays(&mut cache, Some(&path)),
            "before",
        );
        assert_eq!(cache.stamp, locked_stamp);
    }

    #[test]
    fn composer_caches_preserve_last_good_map_on_failure_and_cache_genuine_empty() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("state.vscdb");
        let conn = composer_test_db(&path);
        let mut source =
            CursorSessionSource::at_root_with_vscdb(temp.path().to_path_buf(), path.clone());
        let mut history = HistoryComposerCache::default();
        wait_for_composer_title(|| source.composer_overlays(), "before");
        wait_for_composer_title(
            || history_composer_overlays(&mut history, Some(&path)),
            "before",
        );
        let good_stamp = source.composer_cache.stamp;
        conn.execute("DELETE FROM cursorDiskKV", []).unwrap();
        conn.execute_batch("BEGIN EXCLUSIVE;").unwrap();
        assert_eq!(
            source.composer_overlays()["test"].name.as_deref(),
            Some("before")
        );
        assert_eq!(
            history_composer_overlays(&mut history, Some(&path))["test"]
                .name
                .as_deref(),
            Some("before")
        );
        assert_eq!(source.composer_cache.stamp, good_stamp);
        assert_eq!(history.stamp, good_stamp);
        conn.execute_batch("ROLLBACK;").unwrap();
        assert!(
            wait_for_composer_map(|| source.composer_overlays(), |map| map.is_empty()).is_empty()
        );
        assert!(wait_for_composer_map(
            || history_composer_overlays(&mut history, Some(&path)),
            |map| map.is_empty()
        )
        .is_empty());
        assert_eq!(source.composer_cache.stamp, composer_db_stamp(Some(&path)));
        assert_eq!(history.stamp, composer_db_stamp(Some(&path)));
        assert!(source.composer_cache.pending.is_none());
        assert!(history.pending.is_none());
    }

    #[test]
    fn live_composer_cache_clears_missing_db_and_reverts_overlay_working() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("state.vscdb");
        let conn = composer_test_db(&path);
        conn.execute(
            "UPDATE cursorDiskKV SET key = ?1, value = ?2",
            rusqlite::params![
                format!("composerData:{PARENT}"),
                r#"{"name":"stale title","workspaceIdentifier":{"uri":{"fsPath":"/stale/cwd"}},"generatingBubbleIds":["pending"]}"#
            ],
        ).unwrap();
        drop(conn);
        let transcripts = layout(temp.path(), "demo-project");
        write_jsonl(
            &transcripts.join(format!("{PARENT}.jsonl")),
            &[
                &user_line("finished"),
                r#"{"type":"turn_ended","status":"success"}"#,
            ],
        );
        let mut source =
            CursorSessionSource::at_root_with_vscdb(temp.path().to_path_buf(), path.clone());
        wait_for_composer_map(
            || source.composer_overlays(),
            |map| map.contains_key(PARENT),
        );
        let (warm, _) = source.detect().unwrap();
        assert_eq!(warm.len(), 1);
        assert_eq!(warm[0].cwd, PathBuf::from("/stale/cwd"));
        assert_eq!(
            warm[0]
                .cursor_summary
                .as_ref()
                .unwrap()
                .cursor_title
                .as_deref(),
            Some("stale title")
        );
        assert_eq!(
            warm[0].cursor_summary.as_ref().unwrap().lifecycle,
            CursorLifecycle::Working
        );

        let transcript_cwd = source.cache[&transcripts.join(format!("{PARENT}.jsonl"))]
            .summary
            .cwd
            .clone();
        fs::remove_file(&path).unwrap();
        for _ in 0..2 {
            let (sessions, _) = source.detect().unwrap();
            assert_eq!(sessions.len(), 1);
            assert_eq!(sessions[0].cwd, transcript_cwd);
            let summary = sessions[0].cursor_summary.as_ref().unwrap();
            assert_eq!(summary.cursor_title, None);
            assert_eq!(summary.agent_nickname, None);
            assert_eq!(summary.lifecycle, CursorLifecycle::Idle);
            assert!(source.composer_cache.map.is_empty());
            assert!(source.composer_cache.stamp.is_none());
            assert!(source.composer_cache.pending.is_none());
        }
    }

    #[test]
    fn history_composer_cache_clears_missing_db_title_and_cwd() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("state.vscdb");
        let conn = composer_test_db(&path);
        conn.execute(
            "UPDATE cursorDiskKV SET value = ?1",
            [r#"{"name":"stale title","workspaceIdentifier":{"uri":{"fsPath":"/stale/cwd"}}}"#],
        )
        .unwrap();
        drop(conn);
        let mut cache = HistoryComposerCache::default();
        let warm = wait_for_composer_map(
            || history_composer_overlays(&mut cache, Some(&path)),
            |map| map.contains_key("test"),
        );
        assert_eq!(warm["test"].name.as_deref(), Some("stale title"));
        assert_eq!(warm["test"].cwd, Some(PathBuf::from("/stale/cwd")));

        fs::remove_file(&path).unwrap();
        for _ in 0..2 {
            assert!(history_composer_overlays(&mut cache, Some(&path)).is_empty());
            assert!(cache.stamp.is_none());
            assert!(cache.pending.is_none());
        }
        // Reappearance must load the new database, not hit a None == None cache.
        let conn = composer_test_db(&path);
        conn.execute(
            "UPDATE cursorDiskKV SET value = '{\"name\":\"returned\"}'",
            [],
        )
        .unwrap();
        drop(conn);
        wait_for_composer_title(
            || history_composer_overlays(&mut cache, Some(&path)),
            "returned",
        );
    }

    #[test]
    fn composer_caches_retire_pending_results_across_db_disappearance() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("state.vscdb");
        let conn = composer_test_db(&path);
        drop(conn);
        let mut source =
            CursorSessionSource::at_root_with_vscdb(temp.path().to_path_buf(), path.clone());
        let mut history = HistoryComposerCache::default();
        wait_for_composer_title(|| source.composer_overlays(), "before");
        wait_for_composer_title(
            || history_composer_overlays(&mut history, Some(&path)),
            "before",
        );
        let snapshot = (
            source.composer_cache.stamp,
            (*source.composer_cache.map).clone(),
        );
        let (live_tx, live_rx) = std::sync::mpsc::channel();
        let (history_tx, history_rx) = std::sync::mpsc::channel();
        source.composer_cache.pending = Some(live_rx);
        history.pending = Some(history_rx);

        fs::remove_file(&path).unwrap();
        assert!(source.composer_overlays().is_empty());
        assert!(history_composer_overlays(&mut history, Some(&path)).is_empty());
        assert!(source.composer_cache.pending.is_none());
        assert!(history.pending.is_none());
        // A delayed worker from the old generation no longer has a receiver.
        assert!(live_tx.send(snapshot.clone()).is_err());
        assert!(history_tx.send(snapshot).is_err());
        let conn = composer_test_db(&path);
        conn.execute(
            "UPDATE cursorDiskKV SET value = '{\"name\":\"returned\"}'",
            [],
        )
        .unwrap();
        drop(conn);
        wait_for_composer_title(|| source.composer_overlays(), "returned");
        wait_for_composer_title(
            || history_composer_overlays(&mut history, Some(&path)),
            "returned",
        );
    }

    #[cfg(unix)]
    #[test]
    fn composer_caches_preserve_last_good_map_on_non_missing_metadata_error() {
        let temp = tempfile::tempdir().unwrap();
        let storage = temp.path().join("storage");
        fs::create_dir(&storage).unwrap();
        let path = storage.join("state.vscdb");
        let conn = composer_test_db(&path);
        drop(conn);
        let mut source =
            CursorSessionSource::at_root_with_vscdb(temp.path().to_path_buf(), path.clone());
        let mut history = HistoryComposerCache::default();
        wait_for_composer_title(|| source.composer_overlays(), "before");
        wait_for_composer_title(
            || history_composer_overlays(&mut history, Some(&path)),
            "before",
        );
        let good_stamp = source.composer_cache.stamp;
        let saved = temp.path().join("saved-storage");
        fs::rename(&storage, &saved).unwrap();
        fs::write(&storage, b"not a directory").unwrap();
        assert_eq!(
            fs::metadata(&path).unwrap_err().kind(),
            std::io::ErrorKind::NotADirectory
        );
        // An unstamped result cannot displace the last-good map merely because
        // both its stamp and the failed metadata read return None.
        let mut unstamped = HashMap::new();
        unstamped.insert(
            "test".to_string(),
            ComposerOverlay {
                name: Some("unstamped".to_string()),
                ..Default::default()
            },
        );
        let (live_tx, live_rx) = std::sync::mpsc::channel();
        let (history_tx, history_rx) = std::sync::mpsc::channel();
        live_tx.send((None, unstamped.clone())).unwrap();
        history_tx.send((None, unstamped)).unwrap();
        source.composer_cache.pending = Some(live_rx);
        history.pending = Some(history_rx);
        assert_eq!(
            source.composer_overlays()["test"].name.as_deref(),
            Some("before")
        );
        assert_eq!(
            history_composer_overlays(&mut history, Some(&path))["test"]
                .name
                .as_deref(),
            Some("before")
        );
        assert_eq!(source.composer_cache.stamp, good_stamp);
        assert_eq!(history.stamp, good_stamp);

        fs::remove_file(&storage).unwrap();
        fs::rename(&saved, &storage).unwrap();
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.execute(
            "UPDATE cursorDiskKV SET value = '{\"name\":\"returned\"}'",
            [],
        )
        .unwrap();
        drop(conn);
        wait_for_composer_title(|| source.composer_overlays(), "returned");
        wait_for_composer_title(
            || history_composer_overlays(&mut history, Some(&path)),
            "returned",
        );
    }

    #[test]
    fn extracts_user_query_and_strips_wrapper() {
        let raw = "<timestamp>Wednesday, Aug 19, 2026, 9:31 PM (UTC+8)</timestamp>\n<user_query>\nFix the overlay\n</user_query>";
        assert_eq!(extract_user_query(raw), "Fix the overlay");
    }

    #[test]
    fn last_turn_ended_is_idle_even_with_earlier_turns() {
        let tmp = tempfile::tempdir().unwrap();
        let session_dir = layout(tmp.path(), "demo-project");
        write_jsonl(
            &session_dir.join(format!("{PARENT}.jsonl")),
            &[
                &user_line("first"),
                &assistant_line("working"),
                r#"{"type":"turn_ended","status":"success"}"#,
                &user_line("second"),
                &assistant_line("done"),
                r#"{"type":"turn_ended","status":"success"}"#,
            ],
        );
        let mut source = CursorSessionSource::at_root(tmp.path().to_path_buf());
        let (sessions, _) = source.detect().unwrap();
        assert_eq!(sessions.len(), 1);
        assert_eq!(sessions[0].agent_kind, AgentKind::Root);
        assert_eq!(
            sessions[0].cursor_summary.as_ref().unwrap().lifecycle,
            CursorLifecycle::Idle
        );
        assert_eq!(
            sessions[0]
                .cursor_summary
                .as_ref()
                .unwrap()
                .first_prompt()
                .unwrap(),
            "first"
        );
    }

    #[test]
    fn running_subagent_without_turn_ended_is_working_and_pins_parent() {
        let tmp = tempfile::tempdir().unwrap();
        let session_dir = layout(tmp.path(), "demo-project");
        write_jsonl(
            &session_dir.join(format!("{PARENT}.jsonl")),
            &[
                &user_line("parent prompt"),
                &tool_line(
                    "Task",
                    r#"{"subagent_type":"explore","description":"scan"}"#,
                ),
                r#"{"type":"turn_ended","status":"success"}"#,
            ],
        );
        write_jsonl(
            &session_dir
                .join("subagents")
                .join(format!("{CHILD_RUNNING}.jsonl")),
            &[
                &user_line("Explore the codebase"),
                &tool_line("Grep", r#"{"pattern":"cursor"}"#),
            ],
        );
        write_jsonl(
            &session_dir
                .join("subagents")
                .join(format!("{CHILD_DONE}.jsonl")),
            &[
                &user_line("Done already"),
                &assistant_line("finished"),
                r#"{"type":"turn_ended","status":"success"}"#,
            ],
        );

        let mut source = CursorSessionSource::at_root(tmp.path().to_path_buf());
        let (sessions, _) = source.detect().unwrap();
        assert_eq!(sessions.len(), 3);
        let running = sessions
            .iter()
            .find(|session| session.session_id.as_deref() == Some(CHILD_RUNNING))
            .unwrap();
        assert_eq!(running.agent_kind, AgentKind::Subagent);
        assert_eq!(running.parent_thread_id.as_deref(), Some(PARENT));
        assert_eq!(
            running.cursor_summary.as_ref().unwrap().lifecycle,
            CursorLifecycle::Working
        );
        let done = sessions
            .iter()
            .find(|session| session.session_id.as_deref() == Some(CHILD_DONE))
            .unwrap();
        assert_eq!(
            done.cursor_summary.as_ref().unwrap().lifecycle,
            CursorLifecycle::Idle
        );
    }

    #[test]
    fn idle_sessions_age_out_but_working_child_keeps_parent() {
        let tmp = tempfile::tempdir().unwrap();
        let session_dir = layout(tmp.path(), "demo-project");
        write_jsonl(
            &session_dir.join(format!("{PARENT}.jsonl")),
            &[
                &user_line("parent"),
                r#"{"type":"turn_ended","status":"success"}"#,
            ],
        );
        write_jsonl(
            &session_dir
                .join("subagents")
                .join(format!("{CHILD_RUNNING}.jsonl")),
            &[&user_line("still going"), &assistant_line("working")],
        );

        let mut source = CursorSessionSource::at_root(tmp.path().to_path_buf());
        let stale = SystemTime::now() + Duration::from_secs(IDLE_FRESHNESS_SECS + 60);
        let (sessions, _) = source.detect_at(stale).unwrap();
        let ids: HashSet<_> = sessions
            .iter()
            .filter_map(|session| session.session_id.clone())
            .collect();
        assert!(ids.contains(PARENT), "working child should pin idle parent");
        assert!(ids.contains(CHILD_RUNNING));
    }

    #[test]
    fn conversation_tools_off_drops_tool_use() {
        let tmp = tempfile::tempdir().unwrap();
        let session_dir = layout(tmp.path(), "demo-project");
        write_jsonl(
            &session_dir.join(format!("{PARENT}.jsonl")),
            &[
                &user_line("hello"),
                &tool_line("Grep", r#"{"pattern":"x"}"#),
                &assistant_line("done"),
            ],
        );
        let with_tools =
            find_cursor_conversation_under(tmp.path(), PARENT, true, &mut |_, _| {}).unwrap();
        let without_tools =
            find_cursor_conversation_under(tmp.path(), PARENT, false, &mut |_, _| {}).unwrap();
        assert!(with_tools
            .iter()
            .any(|message| message.message_type == MessageType::ToolUse));
        assert!(without_tools
            .iter()
            .all(|message| message.message_type != MessageType::ToolUse));
        assert_eq!(without_tools[0].content, "hello");
    }

    #[test]
    fn decode_prefers_existing_path_segments() {
        let tmp = tempfile::tempdir().unwrap();
        let real = tmp.path().join("GitHub").join("c9watch");
        fs::create_dir_all(&real).unwrap();
        let encoded = format!(
            "{}-GitHub-c9watch",
            tmp.path()
                .strip_prefix("/")
                .unwrap()
                .to_string_lossy()
                .replace('/', "-")
        );
        let decoded = decode_cursor_project_key(&encoded);
        assert_eq!(decoded, real);
    }

    #[test]
    fn jsonl_only_still_works_when_vscdb_missing() {
        let tmp = tempfile::tempdir().unwrap();
        let session_dir = layout(tmp.path(), "demo-project");
        write_jsonl(
            &session_dir.join(format!("{PARENT}.jsonl")),
            &[&user_line("no db"), &assistant_line("ok")],
        );
        let mut source = CursorSessionSource::at_root_with_vscdb(
            tmp.path().to_path_buf(),
            tmp.path().join("missing.vscdb"),
        );
        let (sessions, _) = source.detect().unwrap();
        assert_eq!(sessions.len(), 1);
        assert_eq!(sessions[0].provider, SessionProvider::Cursor);
        assert!(!sessions[0].can_open);
        assert!(!sessions[0].can_stop);
        assert!(!sessions[0].can_rename);
        assert_eq!(sessions[0].pid, 0);
        assert_eq!(sessions[0].cwd, sessions[0].project_path);
    }

    #[test]
    fn vscdb_overlay_fills_title_cwd_and_can_promote_working() {
        let tmp = tempfile::tempdir().unwrap();
        let session_dir = layout(tmp.path(), "demo-project");
        write_jsonl(
            &session_dir.join(format!("{PARENT}.jsonl")),
            &[
                &user_line("named chat"),
                r#"{"type":"turn_ended","status":"success"}"#,
            ],
        );
        let db_path = tmp.path().join("state.vscdb");
        let conn = rusqlite::Connection::open(&db_path).unwrap();
        conn.execute(
            "CREATE TABLE cursorDiskKV (key TEXT PRIMARY KEY, value TEXT)",
            [],
        )
        .unwrap();
        let payload = serde_json::json!({
            "name": "Research Cursor agent sessions",
            "workspaceIdentifier": {"uri": {"fsPath": "/tmp/real-cwd"}},
            "generatingBubbleIds": ["bubble-1"],
            "status": "aborted"
        });
        conn.execute(
            "INSERT INTO cursorDiskKV (key, value) VALUES (?1, ?2)",
            rusqlite::params![format!("composerData:{PARENT}"), payload.to_string()],
        )
        .unwrap();
        drop(conn);

        let mut source = CursorSessionSource::at_root_with_vscdb(tmp.path().to_path_buf(), db_path);
        let (sessions, _) = source.detect().unwrap();
        assert_eq!(sessions.len(), 1);
        assert_eq!(
            sessions[0].agent_nickname.as_deref(),
            Some("Research Cursor agent sessions")
        );
        assert_eq!(
            sessions[0]
                .cursor_summary
                .as_ref()
                .unwrap()
                .cursor_title
                .as_deref(),
            Some("Research Cursor agent sessions")
        );
        assert_eq!(sessions[0].cwd, PathBuf::from("/tmp/real-cwd"));
        assert_eq!(
            sessions[0].cursor_summary.as_ref().unwrap().lifecycle,
            CursorLifecycle::Working
        );
    }

    #[test]
    fn aborted_status_without_generating_ids_does_not_force_working() {
        let overlay = parse_composer_overlay(
            r#"{"name":"x","status":"aborted","generatingBubbleIds":[],"unfinishedRunAt":1}"#,
        )
        .unwrap();
        assert!(!overlay.generating);
        let mut summary = CursorTranscriptSummary {
            lifecycle: CursorLifecycle::Idle,
            ..CursorTranscriptSummary::default()
        };
        apply_composer_overlay(&mut summary, Some(&overlay));
        assert_eq!(summary.lifecycle, CursorLifecycle::Idle);
    }

    #[test]
    fn stale_idle_root_without_working_child_is_hidden() {
        let tmp = tempfile::tempdir().unwrap();
        let session_dir = layout(tmp.path(), "demo-project");
        write_jsonl(
            &session_dir.join(format!("{PARENT}.jsonl")),
            &[
                &user_line("old chat"),
                r#"{"type":"turn_ended","status":"success"}"#,
            ],
        );
        let mut source = CursorSessionSource::at_root(tmp.path().to_path_buf());
        let stale = SystemTime::now() + Duration::from_secs(IDLE_FRESHNESS_SECS + 60);
        let (sessions, _) = source.detect_at(stale).unwrap();
        assert!(sessions.is_empty());
    }

    #[test]
    fn cache_evicts_transcripts_past_visibility_ceiling() {
        let tmp = tempfile::tempdir().unwrap();
        let session_dir = layout(tmp.path(), "demo-project");
        let path = session_dir.join(format!("{PARENT}.jsonl"));
        write_jsonl(
            &path,
            &[
                &user_line("old chat"),
                r#"{"type":"turn_ended","status":"success"}"#,
            ],
        );

        let mut source = CursorSessionSource::at_root(tmp.path().to_path_buf());
        let (sessions, _) = source.detect().unwrap();
        assert_eq!(sessions.len(), 1);
        assert!(source.cache.contains_key(&path));

        let stale = SystemTime::now() + Duration::from_secs(LINKED_PARENT_CEILING_SECS + 60);
        let (sessions, _) = source.detect_at(stale).unwrap();
        assert!(sessions.is_empty());
        assert!(source.cache.is_empty());
        let parse_count = source.parse_count;

        let later = stale + Duration::from_secs(60);
        let (sessions, _) = source.detect_at(later).unwrap();
        assert!(sessions.is_empty());
        assert_eq!(source.parse_count, parse_count);
    }

    #[test]
    fn decode_keeps_hyphenated_directory_names() {
        let tmp = tempfile::tempdir().unwrap();
        let real = tmp.path().join("my-app");
        fs::create_dir_all(&real).unwrap();
        let encoded = format!(
            "{}-my-app",
            tmp.path()
                .strip_prefix("/")
                .unwrap()
                .to_string_lossy()
                .replace('/', "-")
        );
        assert_eq!(decode_cursor_project_key(&encoded), real);
    }

    fn encode_cursor_path(path: &Path) -> String {
        path.strip_prefix("/")
            .unwrap()
            .to_string_lossy()
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
            .collect()
    }

    #[test]
    fn decode_recovers_dots_and_underscores() {
        let tmp = tempfile::tempdir().unwrap();
        let real = tmp.path().join("first.last").join("pr").join("my_project");
        fs::create_dir_all(&real).unwrap();
        assert_eq!(decode_cursor_project_key(&encode_cursor_path(&real)), real);
    }

    #[test]
    fn decode_ignores_files_and_backtracks_past_a_dead_end() {
        let tmp = tempfile::tempdir().unwrap();
        let real = tmp.path().join("foo").join("bar").join("project");
        fs::create_dir_all(&real).unwrap();
        // A file that encodes the same as `foo/bar` must not be picked.
        fs::write(tmp.path().join("foo.bar"), "").unwrap();
        assert_eq!(decode_cursor_project_key(&encode_cursor_path(&real)), real);
        // A directory `foo_bar` without `project` inside is a dead end.
        fs::remove_file(tmp.path().join("foo.bar")).unwrap();
        fs::create_dir_all(tmp.path().join("foo_bar")).unwrap();
        assert_eq!(decode_cursor_project_key(&encode_cursor_path(&real)), real);
    }

    #[cfg(unix)]
    #[test]
    fn decode_walks_through_a_directory_that_cannot_be_listed() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempfile::tempdir().unwrap();
        let shared = tmp.path().join("shared");
        let real = shared.join("team").join("project");
        fs::create_dir_all(&real).unwrap();
        fs::set_permissions(&shared, fs::Permissions::from_mode(0o711)).unwrap();
        let listable = fs::read_dir(&shared).is_ok(); // root ignores the mode
        let decoded = decode_cursor_project_key(&encode_cursor_path(&real));
        fs::set_permissions(&shared, fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(decoded, real, "listable={listable}");
    }

    #[test]
    fn decode_falls_back_when_no_directory_matches() {
        assert_eq!(
            decode_cursor_project_key("zz-c9watch-missing-project-key"),
            PathBuf::from("/zz-c9watch-missing-project-key")
        );
    }

    #[test]
    fn empty_transcript_is_marked_empty_working() {
        let tmp = tempfile::tempdir().unwrap();
        let session_dir = layout(tmp.path(), "demo-project");
        write_jsonl(&session_dir.join(format!("{PARENT}.jsonl")), &[]);
        let mut source = CursorSessionSource::at_root(tmp.path().to_path_buf());
        let (sessions, _) = source.detect().unwrap();
        assert_eq!(sessions.len(), 1);
        let summary = sessions[0].cursor_summary.as_ref().unwrap();
        assert!(summary.empty);
        assert_eq!(summary.lifecycle, CursorLifecycle::Working);
        let (enriched, _) = crate::session::enrichment::enrich_detected_sessions(
            sessions,
            DetectionDiagnostics::default(),
        )
        .unwrap();
        assert_eq!(
            enriched[0].status,
            crate::session::SessionStatus::Connecting
        );
    }

    #[test]
    fn history_lists_roots_not_subagents() {
        let tmp = tempfile::tempdir().unwrap();
        let projects = tmp.path().join(".cursor").join("projects");
        let session_dir = layout(&projects, "demo-project");
        write_jsonl(
            &session_dir.join(format!("{PARENT}.jsonl")),
            &[&user_line("root prompt")],
        );
        write_jsonl(
            &session_dir
                .join("subagents")
                .join(format!("{CHILD_RUNNING}.jsonl")),
            &[&user_line("child prompt")],
        );
        let entries = cursor_history_entries(tmp.path());
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].session_id, PARENT);
        assert_eq!(entries[0].provider, "cursor");
        assert_eq!(entries[0].display, "root prompt");
        assert!(
            entries[0].timestamp > 0,
            "history should sort by last write, not birth"
        );
    }

    #[test]
    fn history_keeps_newest_copy_of_a_chat_in_two_projects() {
        let tmp = tempfile::tempdir().unwrap();
        let projects = tmp.path().join(".cursor").join("projects");
        let old_path = layout(&projects, "empty-window").join(format!("{PARENT}.jsonl"));
        let new_path = layout(&projects, "real-project").join(format!("{PARENT}.jsonl"));
        write_jsonl(&old_path, &[&user_line("root prompt")]);
        write_jsonl(&new_path, &[&user_line("root prompt")]);
        let set_mtime = |path: &Path, secs: u64| {
            File::options()
                .write(true)
                .open(path)
                .unwrap()
                .set_modified(UNIX_EPOCH + Duration::from_secs(secs))
                .unwrap();
        };
        set_mtime(&old_path, 1_000);
        set_mtime(&new_path, 2_000);

        let entries = cursor_history_entries(tmp.path());
        assert_eq!(entries.len(), 1, "one row per chat: {entries:?}");
        assert_eq!(entries[0].timestamp, 2_000_000);
        assert!(
            !entries[0].project.contains("empty"),
            "{}",
            entries[0].project
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn history_applies_cursor_composer_title_overlay() {
        let tmp = tempfile::tempdir().unwrap();
        let projects = tmp.path().join(".cursor").join("projects");
        let session_dir = layout(&projects, "demo-project");
        write_jsonl(
            &session_dir.join(format!("{PARENT}.jsonl")),
            &[&user_line("root prompt")],
        );

        let db_path = default_vscdb_path(tmp.path()).unwrap();
        fs::create_dir_all(db_path.parent().unwrap()).unwrap();
        let conn = rusqlite::Connection::open(&db_path).unwrap();
        conn.execute(
            "CREATE TABLE cursorDiskKV (key TEXT PRIMARY KEY, value TEXT)",
            [],
        )
        .unwrap();
        let payload = serde_json::json!({"name": "Cursor auto title"});
        conn.execute(
            "INSERT INTO cursorDiskKV (key, value) VALUES (?1, ?2)",
            rusqlite::params![format!("composerData:{PARENT}"), payload.to_string()],
        )
        .unwrap();
        drop(conn);

        let entries = cursor_history_entries(tmp.path());
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].custom_title, None);
        assert_eq!(
            entries[0].cursor_title.as_deref(),
            Some("Cursor auto title")
        );
    }

    #[test]
    fn incremental_cache_reuses_unchanged_file_and_appends() {
        let tmp = tempfile::tempdir().unwrap();
        let session_dir = layout(tmp.path(), "demo-project");
        let path = session_dir.join(format!("{PARENT}.jsonl"));
        write_jsonl(&path, &[&user_line("hello"), &assistant_line("working")]);
        let mut source = CursorSessionSource::at_root(tmp.path().to_path_buf());
        let (first, _) = source.detect().unwrap();
        assert_eq!(
            first[0].cursor_summary.as_ref().unwrap().lifecycle,
            CursorLifecycle::Working
        );
        let parsed = source.parse_count;
        let _ = source.detect().unwrap();
        assert_eq!(
            source.parse_count, parsed,
            "unchanged file must be a cache hit"
        );

        let mut file = fs::OpenOptions::new().append(true).open(&path).unwrap();
        writeln!(file, r#"{{"type":"turn_ended","status":"success"}}"#).unwrap();
        drop(file);

        let (second, _) = source.detect().unwrap();
        assert!(source.parse_count > parsed);
        let summary = second[0].cursor_summary.as_ref().unwrap();
        assert_eq!(summary.lifecycle, CursorLifecycle::Idle);
        assert_eq!(
            summary
                .messages
                .iter()
                .filter(|message| message.role == "user")
                .count(),
            1,
            "append must not duplicate earlier records"
        );
    }

    #[test]
    fn deleted_and_renamed_transcripts_are_removed_from_cache() {
        let tmp = tempfile::tempdir().unwrap();
        let session_dir = layout(tmp.path(), "demo-project");
        let path = session_dir.join(format!("{PARENT}.jsonl"));
        write_jsonl(&path, &[&user_line("will disappear")]);

        let mut source = CursorSessionSource::at_root(tmp.path().to_path_buf());
        let (sessions, _) = source.detect().unwrap();
        assert_eq!(sessions.len(), 1);
        assert!(source.cache.contains_key(&path));

        fs::remove_file(&path).unwrap();
        let (sessions, _) = source.detect().unwrap();
        assert!(sessions.is_empty());
        assert!(!source.cache.contains_key(&path));

        let renamed_dir = tmp
            .path()
            .join("demo-project")
            .join("agent-transcripts")
            .join(CHILD_DONE);
        fs::rename(&session_dir, &renamed_dir).unwrap();
        let renamed_path = renamed_dir.join(format!("{CHILD_DONE}.jsonl"));
        write_jsonl(&renamed_path, &[&user_line("renamed session")]);

        let (sessions, _) = source.detect().unwrap();
        assert_eq!(sessions.len(), 1);
        assert_eq!(sessions[0].session_id.as_deref(), Some(CHILD_DONE));
        assert!(!source.cache.contains_key(&path));
        assert!(source.cache.contains_key(&renamed_path));
    }

    #[test]
    fn large_transcript_incremental_parse_matches_full_parse() {
        let tmp = tempfile::tempdir().unwrap();
        let session_dir = layout(tmp.path(), "demo-project");
        let path = session_dir.join(format!("{PARENT}.jsonl"));
        let mut lines = vec![user_line("large transcript")];
        for index in 0..8_192 {
            lines.push(assistant_line(&format!("synthetic message {index}")));
        }
        let line_refs: Vec<&str> = lines.iter().map(String::as_str).collect();
        write_jsonl(&path, &line_refs);

        let mut source = CursorSessionSource::at_root(tmp.path().to_path_buf());
        let (first, _) = source.detect().unwrap();
        let initial = first[0].cursor_summary.as_ref().unwrap().messages.len();
        assert_eq!(initial, 8_193);

        let appended = assistant_line("synthetic appended message");
        let mut file = fs::OpenOptions::new().append(true).open(&path).unwrap();
        writeln!(file, "{appended}").unwrap();
        drop(file);

        let (incremental, _) = source.detect().unwrap();
        let mut fresh = CursorSessionSource::at_root(tmp.path().to_path_buf());
        let (full, _) = fresh.detect().unwrap();
        let incremental_messages = &incremental[0].cursor_summary.as_ref().unwrap().messages;
        let full_messages = &full[0].cursor_summary.as_ref().unwrap().messages;
        assert_eq!(incremental_messages.len(), full_messages.len());
        for (incremental, full) in incremental_messages.iter().zip(full_messages) {
            assert_eq!(incremental.role, full.role);
            assert_eq!(incremental.message_type, full.message_type);
            assert_eq!(incremental.content, full.content);
        }
        assert_eq!(
            incremental[0]
                .cursor_summary
                .as_ref()
                .unwrap()
                .messages
                .len(),
            initial + 1
        );
    }

    #[test]
    fn large_append_prefix_validation_has_a_bounded_read_budget() {
        let tmp = tempfile::tempdir().unwrap();
        let session_dir = layout(tmp.path(), "demo-project");
        let path = session_dir.join(format!("{PARENT}.jsonl"));
        let filler = "x".repeat(1024);
        let line = format!(r#"{{"type":"synthetic_padding","padding":"{filler}"}}"#);
        let line_count = (EXACT_PREFIX_VERIFY_LIMIT as usize / line.len()) + 128;
        let lines = vec![line; line_count];
        let refs: Vec<&str> = lines.iter().map(String::as_str).collect();
        write_jsonl(&path, &refs);

        let mut source = CursorSessionSource::at_root(tmp.path().to_path_buf());
        source.detect().unwrap();
        let cached = source.cache.get(&path).unwrap();
        assert!(cached.offset > EXACT_PREFIX_VERIFY_LIMIT);

        let before = source.prefix_verification_bytes_for_test();
        for index in 0..16 {
            let mut file = fs::OpenOptions::new().append(true).open(&path).unwrap();
            writeln!(file, r#"{{"type":"synthetic_append","index":{index}}}"#).unwrap();
            drop(file);
            source.detect().unwrap();
        }
        let verified = source.prefix_verification_bytes_for_test() - before;
        let max_expected = 16 * PREFIX_GUARD_BYTES * 2;
        assert!(
            verified <= max_expected,
            "large append validation read {verified} bytes, expected at most {max_expected}"
        );
    }

    #[test]
    fn large_append_reaches_checkpoint_and_detects_middle_rewrite() {
        let tmp = tempfile::tempdir().unwrap();
        let session_dir = layout(tmp.path(), "demo-project");
        let path = session_dir.join(format!("{PARENT}.jsonl"));
        let padding = "x".repeat(16 * 1024);
        let padding_line = format!(r#"{{"type":"synthetic_padding","padding":"{padding}"}}"#);
        let middle_old = user_line("middle old");
        let middle_new = user_line("middle new");
        assert_eq!(middle_old.len(), middle_new.len());

        let mut file = File::create(&path).unwrap();
        writeln!(file, "{}", user_line("head")).unwrap();
        for _ in 0..160 {
            writeln!(file, "{padding_line}").unwrap();
        }
        let middle_offset = file.stream_position().unwrap();
        writeln!(file, "{middle_old}").unwrap();
        for _ in 0..160 {
            writeln!(file, "{padding_line}").unwrap();
        }
        drop(file);

        let mut source = CursorSessionSource::at_root(tmp.path().to_path_buf());
        let (initial, _) = source.detect().unwrap();
        let initial_summary = initial[0].cursor_summary.as_ref().unwrap();
        assert!(initial_summary
            .messages
            .iter()
            .any(|message| message.content == "middle old"));
        let initial_checkpoint = source.cache.get(&path).unwrap().next_full_verify_offset;
        assert!(source.cache.get(&path).unwrap().offset > EXACT_PREFIX_VERIFY_LIMIT);

        for index in 0..8 {
            let mut append = fs::OpenOptions::new().append(true).open(&path).unwrap();
            writeln!(append, r#"{{"type":"synthetic_append","index":{index}}}"#).unwrap();
            drop(append);
            source.detect().unwrap();
        }
        assert_eq!(
            source.cache.get(&path).unwrap().next_full_verify_offset,
            initial_checkpoint,
            "guard-only appends must not move the scheduled full checkpoint"
        );

        let mut rewrite = fs::OpenOptions::new().write(true).open(&path).unwrap();
        rewrite.seek(SeekFrom::Start(middle_offset)).unwrap();
        rewrite.write_all(middle_new.as_bytes()).unwrap();
        drop(rewrite);

        let mut detected_rewrite = false;
        for _ in 8..96 {
            let mut append = fs::OpenOptions::new().append(true).open(&path).unwrap();
            writeln!(append, "{padding_line}").unwrap();
            drop(append);
            let (sessions, _) = source.detect().unwrap();
            let summary = sessions[0].cursor_summary.as_ref().unwrap();
            if summary
                .messages
                .iter()
                .any(|message| message.content == "middle new")
            {
                detected_rewrite = true;
                break;
            }
        }
        assert!(
            detected_rewrite,
            "a middle rewrite must be detected when the fixed checkpoint is reached"
        );
    }

    #[test]
    fn concurrent_torn_write_is_ignored_then_committed_once() {
        let tmp = tempfile::tempdir().unwrap();
        let session_dir = layout(tmp.path(), "demo-project");
        let path = session_dir.join(format!("{PARENT}.jsonl"));
        write_jsonl(&path, &[&user_line("before concurrent write")]);

        let mut source = CursorSessionSource::at_root(tmp.path().to_path_buf());
        source.detect().unwrap();

        let assistant = assistant_line("concurrent assistant");
        let split = assistant.len() / 2;
        let (partial_ready_tx, partial_ready_rx) = std::sync::mpsc::channel();
        let (continue_tx, continue_rx) = std::sync::mpsc::channel();
        let (complete_tx, complete_rx) = std::sync::mpsc::channel();
        let writer_path = path.clone();
        let writer = std::thread::spawn(move || {
            let mut file = fs::OpenOptions::new()
                .append(true)
                .open(writer_path)
                .unwrap();
            file.write_all(&assistant.as_bytes()[..split]).unwrap();
            file.flush().unwrap();
            partial_ready_tx.send(()).unwrap();
            continue_rx.recv().unwrap();
            file.write_all(&assistant.as_bytes()[split..]).unwrap();
            writeln!(file).unwrap();
            file.flush().unwrap();
            complete_tx.send(()).unwrap();
        });

        partial_ready_rx.recv().unwrap();
        let (during_write, _) = source.detect().unwrap();
        assert_eq!(
            during_write[0]
                .cursor_summary
                .as_ref()
                .unwrap()
                .messages
                .len(),
            1
        );
        continue_tx.send(()).unwrap();
        complete_rx.recv().unwrap();
        writer.join().unwrap();

        let (after_write, _) = source.detect().unwrap();
        let messages = &after_write[0].cursor_summary.as_ref().unwrap().messages;
        assert_eq!(messages.len(), 2);
        assert_eq!(
            messages
                .iter()
                .filter(|message| message.content == "concurrent assistant")
                .count(),
            1
        );
    }

    #[test]
    fn turn_ended_only_file_stays_idle_not_connecting() {
        let tmp = tempfile::tempdir().unwrap();
        let session_dir = layout(tmp.path(), "demo-project");
        write_jsonl(
            &session_dir.join(format!("{PARENT}.jsonl")),
            &[r#"{"type":"turn_ended","status":"success"}"#],
        );
        let mut source = CursorSessionSource::at_root(tmp.path().to_path_buf());
        let (sessions, _) = source.detect().unwrap();
        let summary = sessions[0].cursor_summary.as_ref().unwrap();
        assert!(summary.empty);
        assert_eq!(summary.lifecycle, CursorLifecycle::Idle);
        let (enriched, _) = crate::session::enrichment::enrich_detected_sessions(
            sessions,
            DetectionDiagnostics::default(),
        )
        .unwrap();
        assert_eq!(
            enriched[0].status,
            crate::session::SessionStatus::WaitingForInput
        );
    }

    #[test]
    fn rewrite_replaces_cached_messages_instead_of_merging() {
        let tmp = tempfile::tempdir().unwrap();
        let session_dir = layout(tmp.path(), "demo-project");
        let path = session_dir.join(format!("{PARENT}.jsonl"));
        write_jsonl(&path, &[&user_line("old prompt"), &assistant_line("old")]);
        let mut source = CursorSessionSource::at_root(tmp.path().to_path_buf());
        let (first, _) = source.detect().unwrap();
        assert_eq!(
            first[0].cursor_summary.as_ref().unwrap().first_prompt(),
            Some("old prompt")
        );

        write_jsonl(&path, &[&user_line("replaced")]);
        let (second, _) = source.detect().unwrap();
        let summary = second[0].cursor_summary.as_ref().unwrap();
        assert_eq!(summary.first_prompt(), Some("replaced"));
        assert_eq!(
            summary
                .messages
                .iter()
                .filter(|message| message.role == "user")
                .count(),
            1
        );
    }

    #[test]
    fn same_length_rewrite_with_preserved_mtime_is_not_a_cache_hit() {
        let tmp = tempfile::tempdir().unwrap();
        let session_dir = layout(tmp.path(), "demo-project");
        let path = session_dir.join(format!("{PARENT}.jsonl"));
        let old = user_line("old prompt");
        let fresh = user_line("new prompt");
        assert_eq!(old.len(), fresh.len());
        write_jsonl(&path, &[&old]);
        let original_modified = fs::metadata(&path).unwrap().modified().unwrap();

        let mut source = CursorSessionSource::at_root(tmp.path().to_path_buf());
        let (first, _) = source.detect().unwrap();
        assert_eq!(
            first[0].cursor_summary.as_ref().unwrap().first_prompt(),
            Some("old prompt")
        );

        write_jsonl(&path, &[&fresh]);
        let file = fs::OpenOptions::new().write(true).open(&path).unwrap();
        file.set_modified(original_modified).unwrap();
        drop(file);

        let (second, _) = source.detect().unwrap();
        assert_eq!(
            second[0].cursor_summary.as_ref().unwrap().first_prompt(),
            Some("new prompt")
        );
    }

    #[test]
    fn suffix_hash_failure_is_reported_instead_of_cached() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("missing-transcript.jsonl");
        fs::write(&path, b"{}\n").unwrap();
        let previous = hash_file_prefix(&path, 3).unwrap();
        fs::remove_file(&path).unwrap();

        assert!(extend_prefix_snapshot(&path, 3, 4, previous).is_err());
    }

    #[test]
    fn truncated_then_rewritten_longer_matches_full_parse() {
        let tmp = tempfile::tempdir().unwrap();
        let session_dir = layout(tmp.path(), "demo-project");
        let path = session_dir.join(format!("{PARENT}.jsonl"));
        write_jsonl(
            &path,
            &[&user_line("old prompt"), &assistant_line("old answer")],
        );

        let mut source = CursorSessionSource::at_root(tmp.path().to_path_buf());
        let (first, _) = source.detect().unwrap();
        assert_eq!(
            first[0].cursor_summary.as_ref().unwrap().first_prompt(),
            Some("old prompt")
        );
        let cached_offset = source.cache.get(&path).unwrap().offset;

        // Truncate and rewrite with content that is LONGER than the cached offset.
        write_jsonl(
            &path,
            &[
                &user_line("fresh prompt"),
                &assistant_line("fresh answer"),
                r#"{"type":"turn_ended","status":"success"}"#,
            ],
        );
        let new_len = fs::metadata(&path).unwrap().len();
        assert!(new_len > cached_offset, "fixture must exceed cached offset");

        let (second, _) = source.detect().unwrap();
        let summary = second[0].cursor_summary.as_ref().unwrap();

        // Ground truth: a fresh source doing a full parse of the same file.
        let mut fresh = CursorSessionSource::at_root(tmp.path().to_path_buf());
        let (expected_sessions, _) = fresh.detect().unwrap();
        let expected = expected_sessions[0].cursor_summary.as_ref().unwrap();

        assert_eq!(
            summary.messages, expected.messages,
            "no stale messages may survive a truncate+rewrite"
        );
        assert_eq!(summary.first_prompt(), Some("fresh prompt"));
        assert_eq!(summary.lifecycle, expected.lifecycle);
        assert_eq!(summary.lifecycle, CursorLifecycle::Idle);
    }

    #[test]
    fn partial_line_is_ignored_until_fully_written() {
        let tmp = tempfile::tempdir().unwrap();
        let session_dir = layout(tmp.path(), "demo-project");
        let path = session_dir.join(format!("{PARENT}.jsonl"));
        write_jsonl(&path, &[&user_line("hello")]);

        let mut source = CursorSessionSource::at_root(tmp.path().to_path_buf());
        let (first, _) = source.detect().unwrap();
        assert_eq!(first[0].cursor_summary.as_ref().unwrap().messages.len(), 1);

        // A torn write: bytes beyond the last complete line must not advance
        // the cached offset nor produce a message.
        let partial = assistant_line("half written");
        fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap()
            .write_all(&partial.as_bytes()[..partial.len() / 2])
            .unwrap();

        let (torn, _) = source.detect().unwrap();
        assert_eq!(torn[0].cursor_summary.as_ref().unwrap().messages.len(), 1);

        let (second, _) = source.detect().unwrap();
        assert_eq!(second[0].cursor_summary.as_ref().unwrap().messages.len(), 1);

        // Complete the line; it must appear exactly once.
        let mut file = fs::OpenOptions::new().append(true).open(&path).unwrap();
        file.write_all(&partial.as_bytes()[partial.len() / 2..])
            .unwrap();
        writeln!(file).unwrap();
        drop(file);

        let (third, _) = source.detect().unwrap();
        let messages = &third[0].cursor_summary.as_ref().unwrap().messages;
        assert_eq!(messages.len(), 2);
        assert_eq!(
            messages
                .iter()
                .filter(|message| message.content == "half written")
                .count(),
            1
        );
    }

    #[test]
    fn parent_task_tool_does_not_become_root_agent_role() {
        let tmp = tempfile::tempdir().unwrap();
        let session_dir = layout(tmp.path(), "demo-project");
        write_jsonl(
            &session_dir.join(format!("{PARENT}.jsonl")),
            &[
                &user_line("parent prompt"),
                &tool_line(
                    "Task",
                    r#"{"subagent_type":"explore","description":"scan"}"#,
                ),
                r#"{"type":"turn_ended","status":"success"}"#,
            ],
        );
        let mut source = CursorSessionSource::at_root(tmp.path().to_path_buf());
        let (sessions, _) = source.detect().unwrap();
        assert!(sessions[0].agent_role.is_none());
    }
}
