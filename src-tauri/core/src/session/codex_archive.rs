use super::cache::{hash_bytes, hash_sample, FileVersion, FNV_OFFSET_BASIS};
use super::rollout_file;
use super::source::{AgentKind, SessionSurface};
use crate::state_file::{self, Access};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

const CACHE_VERSION: u32 = 6;
const MAX_DISPLAY_CHARS: usize = 400;
const MAX_INDEXED_MESSAGES: usize = 20_000;
const MAX_INDEXED_MESSAGE_CHARS: usize = 16_384;
const MAX_INDEXED_MESSAGE_BYTES: usize = 2 * 1024 * 1024;
const FILE_ANCHOR_BYTES: usize = 256;
const MAX_REFRESH_ATTEMPTS: usize = 3;
const MAX_PROCESS_MESSAGE_BYTES: usize = 64 * 1024 * 1024;

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CodexTokenUsage {
    pub input_tokens: u64,
    pub cached_input_tokens: u64,
    pub output_tokens: u64,
    pub reasoning_output_tokens: u64,
    pub total_tokens: u64,
}

impl CodexTokenUsage {
    pub(crate) fn from_value(value: &Value) -> Self {
        Self {
            input_tokens: value
                .get("input_tokens")
                .and_then(Value::as_u64)
                .unwrap_or(0),
            cached_input_tokens: value
                .get("cached_input_tokens")
                .and_then(Value::as_u64)
                .unwrap_or(0),
            output_tokens: value
                .get("output_tokens")
                .and_then(Value::as_u64)
                .unwrap_or(0),
            reasoning_output_tokens: value
                .get("reasoning_output_tokens")
                .and_then(Value::as_u64)
                .unwrap_or(0),
            total_tokens: value
                .get("total_tokens")
                .and_then(Value::as_u64)
                .unwrap_or(0),
        }
    }

    pub(crate) fn is_zero(self) -> bool {
        self.input_tokens == 0
            && self.cached_input_tokens == 0
            && self.output_tokens == 0
            && self.reasoning_output_tokens == 0
            && self.total_tokens == 0
    }

    pub(crate) fn delta_from(self, previous: Self) -> Self {
        if self.total_tokens < previous.total_tokens {
            return self;
        }
        Self {
            input_tokens: self.input_tokens.saturating_sub(previous.input_tokens),
            cached_input_tokens: self
                .cached_input_tokens
                .saturating_sub(previous.cached_input_tokens),
            output_tokens: self.output_tokens.saturating_sub(previous.output_tokens),
            reasoning_output_tokens: self
                .reasoning_output_tokens
                .saturating_sub(previous.reasoning_output_tokens),
            total_tokens: self.total_tokens.saturating_sub(previous.total_tokens),
        }
    }

    pub(crate) fn add_assign(&mut self, other: Self) {
        self.input_tokens = self.input_tokens.saturating_add(other.input_tokens);
        self.cached_input_tokens = self
            .cached_input_tokens
            .saturating_add(other.cached_input_tokens);
        self.output_tokens = self.output_tokens.saturating_add(other.output_tokens);
        self.reasoning_output_tokens = self
            .reasoning_output_tokens
            .saturating_add(other.reasoning_output_tokens);
        self.total_tokens = self.total_tokens.saturating_add(other.total_tokens);
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CodexTokenDay {
    pub date: String,
    pub timestamp: String,
    pub model: String,
    pub usage: CodexTokenUsage,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "camelCase")]
struct ArchivedMessage {
    timestamp: String,
    role: String,
    text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "camelCase")]
struct ArchivedTokenEvent {
    timestamp: String,
    model: String,
    usage: CodexTokenUsage,
    #[serde(default)]
    cumulative: bool,
    /// Cumulative counters restart independently for each rollout stream.
    /// Omitted from the on-disk cache because it is always the parent file path
    /// and was repeating ~100 bytes on every token event.
    #[serde(default, skip_serializing)]
    stream_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CodexRolloutSnapshot {
    pub thread_id: String,
    pub cwd: String,
    pub surface: SessionSurface,
    pub agent_kind: AgentKind,
    pub parent_thread_id: Option<String>,
    pub display: String,
    pub created_at_ms: u64,
    pub updated_at_ms: u64,
    pub token_days: Vec<CodexTokenDay>,
    pub path: PathBuf,
    #[serde(default)]
    paths: Vec<PathBuf>,
    #[serde(default)]
    messages_complete: bool,
    #[serde(default)]
    messages: Vec<ArchivedMessage>,
    #[serde(default)]
    token_events: Vec<ArchivedTokenEvent>,
}

impl CodexRolloutSnapshot {
    pub(crate) fn is_internal(&self) -> bool {
        self.agent_kind == AgentKind::Internal
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "camelCase")]
pub(crate) struct FileFingerprint {
    pub size: u64,
    pub modified_ns: u64,
    #[serde(default)]
    pub changed_ns: u64,
    #[serde(default)]
    pub identity: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CachedRollout {
    fingerprint: FileFingerprint,
    snapshot: CodexRolloutSnapshot,
    #[serde(default)]
    offset: u64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pending: Vec<u8>,
    #[serde(default)]
    current_model: String,
    #[serde(default)]
    indexed_message_bytes: usize,
    #[serde(default)]
    anchor: Vec<u8>,
    /// Stable hash of every byte in `[0, offset)`. The anchor is only a cheap
    /// early rejection; this hash is the correctness check for growing files.
    #[serde(default)]
    prefix_hash: u64,
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ArchiveCache {
    version: u32,
    files: HashMap<String, CachedRollout>,
}

#[derive(Clone, Copy)]
enum SnapshotView {
    Full,
    Listing,
}

struct ProcessArchive {
    cache: ArchiveCache,
    merged: Vec<CodexRolloutSnapshot>,
    /// Whether the listing file matches `merged`.
    listing_saved: bool,
}

static ARCHIVE_STATE: OnceLock<Mutex<HashMap<(PathBuf, PathBuf), ProcessArchive>>> =
    OnceLock::new();

fn archive_state() -> &'static Mutex<HashMap<(PathBuf, PathBuf), ProcessArchive>> {
    ARCHIVE_STATE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn fingerprint(path: &Path) -> Option<FileFingerprint> {
    let version = FileVersion::read(path).ok()?;
    Some(FileFingerprint {
        size: version.len,
        modified_ns: version.modified_nanos.min(u64::MAX as u128) as u64,
        changed_ns: version.changed_nanos.min(u64::MAX as u128) as u64,
        identity: version.identity,
    })
}

/// File name of the archive cache, next to the sessions root in `~/.codex`.
/// `default_cache_path` and `cached_thread_paths` must agree on it, or the
/// warm-cache fast path silently misses.
const ARCHIVE_CACHE_FILENAME: &str = "c9watch-archive-cache.json";

pub(crate) fn default_sessions_root(home: &Path) -> PathBuf {
    home.join(".codex").join("sessions")
}

pub(crate) fn default_cache_path(home: &Path) -> PathBuf {
    home.join(".codex").join(ARCHIVE_CACHE_FILENAME)
}

/// Every rollout under `root`, each in the form that counts
/// ([`rollout_file`]).
fn collect_rollouts(root: &Path) -> Vec<PathBuf> {
    if !root.exists() {
        return Vec::new();
    }
    let mut result = Vec::new();
    let mut pending = vec![(root.to_path_buf(), 0usize)];
    while let Some((directory, depth)) = pending.pop() {
        if depth > 5 {
            continue;
        }
        let Ok(entries) = std::fs::read_dir(directory) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                pending.push((path, depth + 1));
            } else if path
                .file_name()
                .and_then(|name| name.to_str())
                .and_then(rollout_file::plain_name)
                .is_some()
            {
                result.push(path);
            }
        }
    }
    rollout_file::keep_one_form(&mut result);
    result.sort();
    result
}

fn timestamp_ms(value: &str) -> u64 {
    chrono::DateTime::parse_from_rfc3339(value)
        .ok()
        .and_then(|timestamp| u64::try_from(timestamp.timestamp_millis()).ok())
        .unwrap_or(0)
}

fn timestamp_date(value: &str) -> String {
    value.get(..10).unwrap_or("unknown").to_string()
}

fn truncate(value: &str, limit: usize) -> String {
    let mut result: String = value.chars().take(limit).collect();
    if value.chars().count() > limit {
        result.push('…');
    }
    result
}

fn message_text(value: &Value) -> Option<(String, String)> {
    let payload = value.get("payload")?;
    match value.get("type").and_then(Value::as_str) {
        Some("event_msg") => {
            let (role, text) = super::codex::event_message_text(payload)?;
            if text.trim().is_empty() {
                return None;
            }
            Some((role.to_string(), text.to_string()))
        }
        Some("response_item") => super::codex::response_item_message_text(payload)
            .map(|(role, content, _)| (role, content)),
        _ => None,
    }
}

fn classify_session(
    source: &Value,
    originator: &str,
) -> (SessionSurface, AgentKind, Option<String>) {
    if matches!(originator, "Claude Code" | "Claude Cowork") {
        return classify_agent(source, SessionSurface::Integration);
    }
    let originator_lower = originator.to_ascii_lowercase();
    let surface = if originator_lower.contains("desktop") {
        SessionSurface::App
    } else if originator_lower.contains("tui") {
        SessionSurface::Cli
    } else if originator_lower.contains("exec") {
        SessionSurface::Exec
    } else {
        match source.as_str().unwrap_or_default() {
            "vscode" => SessionSurface::App,
            "cli" => SessionSurface::Cli,
            "exec" => SessionSurface::Exec,
            "appServer" | "app_server" => SessionSurface::Integration,
            _ => SessionSurface::Unknown,
        }
    };

    classify_agent(source, surface)
}

fn classify_agent(
    source: &Value,
    surface: SessionSurface,
) -> (SessionSurface, AgentKind, Option<String>) {
    let Some(subagent) = source.get("subagent") else {
        return (surface, AgentKind::Root, None);
    };
    if let Some(spawn) = subagent.get("thread_spawn") {
        let parent = spawn
            .get("parent_thread_id")
            .and_then(Value::as_str)
            .map(str::to_string);
        return (surface, AgentKind::Subagent, parent);
    }
    // User-spawned agents carry thread_spawn metadata. Every other subagent
    // source shape is a Codex-owned helper, including kinds added in the future.
    (surface, AgentKind::Internal, None)
}

#[derive(Default)]
struct DayAccum {
    timestamp: String,
    usage: CodexTokenUsage,
}

fn empty_cached(path: &Path, fingerprint: FileFingerprint) -> CachedRollout {
    CachedRollout {
        fingerprint,
        snapshot: CodexRolloutSnapshot {
            thread_id: String::new(),
            cwd: String::new(),
            surface: SessionSurface::Unknown,
            agent_kind: AgentKind::Root,
            parent_thread_id: None,
            display: String::new(),
            created_at_ms: 0,
            updated_at_ms: 0,
            token_days: Vec::new(),
            path: path.to_path_buf(),
            paths: vec![path.to_path_buf()],
            messages_complete: true,
            messages: Vec::new(),
            token_events: Vec::new(),
        },
        offset: 0,
        pending: Vec::new(),
        current_model: "unknown".to_string(),
        indexed_message_bytes: 0,
        anchor: Vec::new(),
        prefix_hash: FNV_OFFSET_BASIS,
    }
}

fn hash_file_prefix(path: &Path, length: u64) -> Option<u64> {
    let (hash, read) = hash_sample(File::open(path).ok()?, length).ok()?;
    (read == length).then_some(hash)
}

fn has_strong_fingerprint(fingerprint: FileFingerprint) -> bool {
    super::cache::has_strong_file_stamp(u128::from(fingerprint.changed_ns), fingerprint.identity)
}

fn refresh_rollout(
    path: &Path,
    initial_fingerprint: FileFingerprint,
    previous: Option<CachedRollout>,
) -> Option<CachedRollout> {
    let mut expected = initial_fingerprint;
    for _ in 0..MAX_REFRESH_ATTEMPTS {
        let cached = refresh_rollout_once(path, expected, previous.clone())?;
        let observed = fingerprint(path)?;
        if observed == expected {
            return Some(cached);
        }
        expected = observed;
    }
    None
}

/// Reads the lines of `reader` into `cached`, up to a last one that is not
/// complete.
fn read_archive_lines(cached: &mut CachedRollout, reader: impl Read) -> std::io::Result<()> {
    let mut reader = BufReader::new(reader);
    let mut line = Vec::new();
    loop {
        line.clear();
        let bytes = reader.read_until(b'\n', &mut line)?;
        if bytes == 0 {
            return Ok(());
        }
        let complete = line.last() == Some(&b'\n');
        match apply_archive_line(cached, &line) {
            Ok(()) => {}
            Err(_) if !complete => return Ok(()),
            Err(_) => {}
        }
        cached.offset += bytes as u64;
        cached.prefix_hash = hash_bytes(cached.prefix_hash, &line);
        // A huge tool result must not keep its scratch allocation for the
        // rest of the file. No transcript buffer is stored in CachedRollout.
        if line.capacity() > 64 * 1024 {
            line = Vec::new();
        }
    }
}

/// A compressed rollout, read whole: it never grows. One that is damaged
/// keeps what comes before the damage, so its thread stays listed and the
/// file is not read again on each refresh.
fn read_compressed_rollout(path: &Path, fingerprint: FileFingerprint) -> Option<CachedRollout> {
    let mut cached = empty_cached(path, fingerprint);
    let _ = read_archive_lines(&mut cached, rollout_file::open(path).ok()?);
    rebuild_token_days(&mut cached.snapshot);
    Some(cached)
}

fn refresh_rollout_once(
    path: &Path,
    fingerprint: FileFingerprint,
    previous: Option<CachedRollout>,
) -> Option<CachedRollout> {
    if rollout_file::is_compressed(path) {
        return read_compressed_rollout(path, fingerprint);
    }
    let mut file = File::open(path).ok()?;
    let mut reset = previous.as_ref().is_none_or(|cached| {
        !has_strong_fingerprint(fingerprint)
            || !has_strong_fingerprint(cached.fingerprint)
            || cached.prefix_hash == 0
            || fingerprint.identity != cached.fingerprint.identity
            || fingerprint.size < cached.offset
            || (fingerprint.size == cached.fingerprint.size
                && (fingerprint.modified_ns != cached.fingerprint.modified_ns
                    || fingerprint.changed_ns != cached.fingerprint.changed_ns))
    });
    if !reset {
        let cached = previous.as_ref()?;
        // The fixed-size anchor is useful for a cheap early rejection, but it
        // cannot detect a rewrite before the last 256 bytes. Verify the whole
        // cached prefix before appending so a middle rewrite cannot leave stale
        // messages or token totals in the archive cache.
        if !cached.anchor.is_empty() {
            let anchor_start = cached.offset.saturating_sub(cached.anchor.len() as u64);
            file.seek(SeekFrom::Start(anchor_start)).ok()?;
            let mut current = vec![0; cached.anchor.len()];
            if file.read_exact(&mut current).is_err() || current != cached.anchor {
                reset = true;
            }
        }
        if !reset
            && match hash_file_prefix(path, cached.offset) {
                Some(hash) => hash != cached.prefix_hash,
                None => true,
            }
        {
            reset = true;
        }
    }
    let mut cached = if reset {
        empty_cached(path, fingerprint)
    } else {
        previous?
    };
    // Older cache files may hold the unfinished suffix at EOF. Rewind it and
    // release its allocation; the authoritative file remains the source of truth.
    cached.offset = cached.offset.saturating_sub(cached.pending.len() as u64);
    cached.pending = Vec::new();
    file.seek(SeekFrom::Start(cached.offset)).ok()?;
    let remaining = fingerprint.size.saturating_sub(cached.offset);
    read_archive_lines(&mut cached, (&mut file).take(remaining)).ok()?;
    let anchor_len = FILE_ANCHOR_BYTES.min(cached.offset as usize);
    cached.anchor.resize(anchor_len, 0);
    file.seek(SeekFrom::Start(cached.offset - anchor_len as u64))
        .ok()?;
    file.read_exact(&mut cached.anchor).ok()?;
    cached.fingerprint = fingerprint;
    rebuild_token_days(&mut cached.snapshot);
    Some(cached)
}

#[derive(Deserialize)]
struct ArchiveLineHeader {
    #[serde(default)]
    timestamp: Value,
    #[serde(default, rename = "type")]
    event_type: Value,
    #[serde(default)]
    payload: Option<ArchivePayloadHeader>,
}

#[derive(Deserialize)]
struct ArchivePayloadHeader {
    #[serde(default, rename = "type")]
    kind: Value,
}

fn apply_archive_line(cached: &mut CachedRollout, line: &[u8]) -> Result<(), serde_json::Error> {
    // Validate every record but don't allocate tool outputs that the archive
    // never indexes. serde ignores the payload while reading this small header.
    let header: ArchiveLineHeader = serde_json::from_slice(line)?;
    if matches!(
        header.event_type.as_str(),
        Some("session_meta" | "event_msg" | "turn_context")
    ) || (header.event_type.as_str() == Some("response_item")
        && header
            .payload
            .as_ref()
            .is_some_and(|payload| payload.kind.as_str() == Some("message")))
    {
        let value = serde_json::from_slice::<Value>(line)?;
        apply_archive_event(cached, &value);
    } else {
        update_archive_timestamp(cached, header.timestamp.as_str().unwrap_or_default());
    }
    Ok(())
}

fn update_archive_timestamp(cached: &mut CachedRollout, timestamp: &str) {
    let millis = timestamp_ms(timestamp);
    if millis > 0 {
        if cached.snapshot.created_at_ms == 0 {
            cached.snapshot.created_at_ms = millis;
        }
        cached.snapshot.updated_at_ms = cached.snapshot.updated_at_ms.max(millis);
    }
}

fn apply_archive_event(cached: &mut CachedRollout, value: &Value) {
    let timestamp = value
        .get("timestamp")
        .and_then(Value::as_str)
        .unwrap_or_default();
    update_archive_timestamp(cached, timestamp);
    match value.get("type").and_then(Value::as_str) {
        Some("session_meta") => {
            let payload = value.get("payload").unwrap_or(&Value::Null);
            cached.snapshot.thread_id = payload
                .get("id")
                .or_else(|| payload.get("session_id"))
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            cached.snapshot.cwd = payload
                .get("cwd")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            let source = payload.get("source").unwrap_or(&Value::Null);
            let originator = payload
                .get("originator")
                .and_then(Value::as_str)
                .unwrap_or_default();
            (
                cached.snapshot.surface,
                cached.snapshot.agent_kind,
                cached.snapshot.parent_thread_id,
            ) = classify_session(source, originator);
        }
        Some("turn_context") => {
            let payload = value.get("payload").unwrap_or(&Value::Null);
            if let Some(model) = payload.get("model").and_then(Value::as_str) {
                cached.current_model = model.to_string();
            }
            if cached.snapshot.cwd.is_empty() {
                cached.snapshot.cwd = payload
                    .get("cwd")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
            }
        }
        Some("event_msg")
            if value.pointer("/payload/type").and_then(Value::as_str) == Some("token_count") =>
        {
            let cumulative = value
                .pointer("/payload/info/total_token_usage")
                .or_else(|| value.pointer("/payload/total_token_usage"));
            let (usage, is_cumulative) = if let Some(usage_value) = cumulative {
                (CodexTokenUsage::from_value(usage_value), true)
            } else {
                (
                    value
                        .pointer("/payload/info/last_token_usage")
                        .map(CodexTokenUsage::from_value)
                        .unwrap_or_default(),
                    false,
                )
            };
            if !usage.is_zero() {
                let event = ArchivedTokenEvent {
                    timestamp: timestamp.to_string(),
                    model: cached.current_model.clone(),
                    usage,
                    cumulative: is_cumulative,
                    stream_id: cached.snapshot.path.to_string_lossy().into_owned(),
                };
                if !cached.snapshot.token_events.contains(&event) {
                    cached.snapshot.token_events.push(event);
                }
            }
        }
        _ => {}
    }
    if let Some((role, text)) = message_text(value) {
        let trimmed = text.trim();
        let message = ArchivedMessage {
            timestamp: timestamp.to_string(),
            role: role.clone(),
            text: truncate(trimmed, MAX_INDEXED_MESSAGE_CHARS),
        };
        if !cached.snapshot.messages.contains(&message) {
            let text_is_complete = trimmed.chars().count() <= MAX_INDEXED_MESSAGE_CHARS;
            let fits = cached.snapshot.messages.len() < MAX_INDEXED_MESSAGES
                && cached
                    .indexed_message_bytes
                    .saturating_add(message.text.len())
                    <= MAX_INDEXED_MESSAGE_BYTES;
            if text_is_complete && fits {
                cached.indexed_message_bytes += message.text.len();
                cached.snapshot.messages.push(message);
            } else {
                cached.snapshot.messages_complete = false;
                if fits {
                    cached.indexed_message_bytes += message.text.len();
                    cached.snapshot.messages.push(message);
                }
            }
        }
        if role == "user" {
            cached.snapshot.display = truncate(text.trim(), MAX_DISPLAY_CHARS);
        }
    }
}

fn rebuild_token_days(snapshot: &mut CodexRolloutSnapshot) {
    let mut days: HashMap<(String, String), DayAccum> = HashMap::new();
    let mut previous_totals: HashMap<&str, CodexTokenUsage> = HashMap::new();
    let mut seen_events: HashSet<(String, String, CodexTokenUsage, bool)> = HashSet::new();
    for event in &snapshot.token_events {
        let usage = if event.cumulative {
            let previous_total = previous_totals
                .get(event.stream_id.as_str())
                .copied()
                .unwrap_or_default();
            let delta = event.usage.delta_from(previous_total);
            previous_totals.insert(event.stream_id.as_str(), event.usage);
            delta
        } else {
            event.usage
        };
        // Resumed rollout files can replay an authoritative prefix. Preserve the
        // per-stream cumulative baseline above, but count an identical event only once.
        if !seen_events.insert((
            event.timestamp.clone(),
            event.model.clone(),
            event.usage,
            event.cumulative,
        )) {
            continue;
        }
        let day = days
            .entry((timestamp_date(&event.timestamp), event.model.clone()))
            .or_default();
        if day.timestamp.is_empty() || event.timestamp < day.timestamp {
            day.timestamp = event.timestamp.clone();
        }
        day.usage.add_assign(usage);
    }
    snapshot.token_days = days
        .into_iter()
        .map(|((date, model), day)| CodexTokenDay {
            date,
            timestamp: day.timestamp,
            model,
            usage: day.usage,
        })
        .collect();
    snapshot.token_days.sort_by(|left, right| {
        left.date
            .cmp(&right.date)
            .then_with(|| left.model.cmp(&right.model))
    });
}

#[cfg(test)]
pub(crate) fn scan_rollout(path: &Path) -> Option<CodexRolloutSnapshot> {
    let fingerprint = fingerprint(path)?;
    let cached = refresh_rollout(path, fingerprint, None)?;
    (!cached.snapshot.thread_id.is_empty()).then_some(cached.snapshot)
}

fn write_cache(path: &Path, cache: &ArchiveCache) {
    write_cache_json(path, cache);
}

fn read_cache_file(path: &Path) -> ArchiveCache {
    let mut cache: ArchiveCache = File::open(path)
        .ok()
        .and_then(|file| serde_json::from_reader(BufReader::new(file)).ok())
        .filter(|cache: &ArchiveCache| cache.version == CACHE_VERSION)
        .unwrap_or_else(|| ArchiveCache {
            version: CACHE_VERSION,
            files: HashMap::new(),
        });
    for entry in cache.files.values_mut() {
        hydrate_stream_ids(entry);
        if !entry.pending.is_empty() {
            entry.offset = entry.offset.saturating_sub(entry.pending.len() as u64);
            entry.anchor.clear();
            entry.prefix_hash = 0;
        }
        entry.pending = Vec::new();
    }
    trim_message_cache(&mut cache, MAX_PROCESS_MESSAGE_BYTES);
    cache
}

/// Bound retained search excerpts across the whole archive, not only per file.
/// Evicted excerpts remain searchable through the existing exact disk fallback.
fn trim_message_cache(cache: &mut ArchiveCache, mut budget: usize) -> bool {
    let mut paths: Vec<_> = cache
        .files
        .iter()
        .map(|(path, entry)| (path.clone(), entry.snapshot.updated_at_ms))
        .collect();
    paths.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    let mut trimmed = false;
    for (path, _) in paths {
        let entry = cache.files.get_mut(&path).expect("known archive file");
        let bytes: usize = entry
            .snapshot
            .messages
            .iter()
            .map(|m| m.text.capacity())
            .sum();
        if bytes > budget {
            entry.snapshot.messages = Vec::new();
            entry.snapshot.messages_complete = false;
            entry.indexed_message_bytes = 0;
            trimmed = true;
        } else {
            budget -= bytes;
        }
    }
    trimmed
}

fn hydrate_stream_ids(cached: &mut CachedRollout) {
    if cached.snapshot.path.as_os_str().is_empty() {
        if let Some(path) = cached.snapshot.paths.first() {
            cached.snapshot.path = path.clone();
        }
    }
    let path = cached.snapshot.path.to_string_lossy().into_owned();
    if path.is_empty() {
        return;
    }
    for event in &mut cached.snapshot.token_events {
        if event.stream_id.is_empty() {
            event.stream_id = path.clone();
        }
    }
}

fn listing_snapshot(snapshot: &CodexRolloutSnapshot) -> CodexRolloutSnapshot {
    CodexRolloutSnapshot {
        thread_id: snapshot.thread_id.clone(),
        cwd: snapshot.cwd.clone(),
        surface: snapshot.surface,
        agent_kind: snapshot.agent_kind,
        parent_thread_id: snapshot.parent_thread_id.clone(),
        display: snapshot.display.clone(),
        created_at_ms: snapshot.created_at_ms,
        updated_at_ms: snapshot.updated_at_ms,
        token_days: snapshot.token_days.clone(),
        path: snapshot.path.clone(),
        paths: snapshot.paths.clone(),
        messages_complete: snapshot.messages_complete,
        messages: Vec::new(),
        token_events: Vec::new(),
    }
}

fn merge_all(cache: &ArchiveCache) -> Vec<CodexRolloutSnapshot> {
    let mut by_thread: HashMap<String, CodexRolloutSnapshot> = HashMap::new();
    for entry in cache.files.values() {
        let snapshot = entry.snapshot.clone();
        if let Some(existing) = by_thread.get_mut(&snapshot.thread_id) {
            merge_snapshot(existing, snapshot);
        } else {
            by_thread.insert(snapshot.thread_id.clone(), snapshot);
        }
    }
    by_thread.into_values().collect()
}

fn refresh_cache(cache: &mut ArchiveCache, root: &Path) -> bool {
    refresh_listed(cache, collect_rollouts(root))
}

/// Rollouts read at once when many changed: the first read of all of them,
/// or the read after Codex compressed a batch.
const REFRESH_WORKERS: usize = 4;

/// Brings `cache` up to date with the rollouts listed in `candidates`.
/// Returns whether an entry changed.
fn refresh_listed(cache: &mut ArchiveCache, candidates: Vec<PathBuf>) -> bool {
    let active_paths: HashSet<String> = candidates
        .iter()
        .map(|path| path.to_string_lossy().to_string())
        .collect();
    let before = cache.files.len();
    cache.files.retain(|path, _| active_paths.contains(path));
    let mut dirty = cache.files.len() != before;

    // The rollouts to read, each with the entry to go on from.
    let mut changed = Vec::new();
    for path in candidates {
        let key = path.to_string_lossy().to_string();
        let unchanged = fingerprint(&path).is_some_and(|current| {
            has_strong_fingerprint(current)
                && cache
                    .files
                    .get(&key)
                    .is_some_and(|entry| entry.fingerprint == current && entry.prefix_hash != 0)
        });
        if !unchanged {
            let previous = cache.files.remove(&key);
            dirty |= previous.is_some();
            changed.push((path, previous));
        }
    }
    for entry in read_listed(changed) {
        dirty = true;
        let key = entry.snapshot.path.to_string_lossy().into_owned();
        cache.files.insert(key, entry);
    }
    dirty
}

/// The entries of `rollouts`, read again on a few threads. One that is gone,
/// or that names no thread, has none.
fn read_listed(rollouts: Vec<(PathBuf, Option<CachedRollout>)>) -> Vec<CachedRollout> {
    let workers = std::thread::available_parallelism()
        .map_or(1, |cores| cores.get())
        .min(REFRESH_WORKERS)
        .min(rollouts.len());
    let queue = Mutex::new(rollouts.into_iter());
    let read_queued = || {
        let mut entries = Vec::new();
        loop {
            let next = queue
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .next();
            let Some((path, previous)) = next else {
                return entries;
            };
            entries.extend(read_listed_rollout(&path, previous));
        }
    };
    // Mostly one live session changed: no thread for that.
    if workers <= 1 {
        return read_queued();
    }
    std::thread::scope(|scope| {
        let workers: Vec<_> = (0..workers).map(|_| scope.spawn(read_queued)).collect();
        workers
            .into_iter()
            .flat_map(|worker| match worker.join() {
                Ok(entries) => entries,
                Err(panic) => std::panic::resume_unwind(panic),
            })
            .collect()
    })
}

fn read_listed_rollout(path: &Path, previous: Option<CachedRollout>) -> Option<CachedRollout> {
    let read = |path: &Path, previous| refresh_rollout(path, fingerprint(path)?, previous);
    // Codex may have switched it to its other form since it was listed.
    let mut entry = read(path, previous)
        .or_else(|| read(&rollout_file::other_form(path)?, None))
        .filter(|entry| !entry.snapshot.thread_id.is_empty())?;
    hydrate_stream_ids(&mut entry);
    Some(entry)
}

/// Version of the listing file's own layout.
const LISTING_VERSION: u32 = 1;

/// The merged listing as it was last computed from the cache, with the
/// fingerprint of every rollout it was computed from. It is a few hundred
/// bytes per session, where the cache holds message text and every token
/// event. A caller that only lists sessions (History, Cost, the review
/// queue) reads this file alone when no rollout changed since.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ArchiveListing {
    version: u32,
    cache_version: u32,
    files: HashMap<String, FileFingerprint>,
    merged: Vec<CodexRolloutSnapshot>,
}

/// The listing file beside the default cache of `home`.
#[cfg(test)]
pub(crate) fn default_listing_path(home: &Path) -> PathBuf {
    listing_path(&default_cache_path(home))
}

fn listing_path(cache_path: &Path) -> PathBuf {
    cache_path.with_extension("listing.json")
}

/// The cache holds conversation text; only the user reads it.
fn write_cache_json<T: Serialize>(path: &Path, value: &T) {
    if let Ok(bytes) = serde_json::to_vec(value) {
        let _ = state_file::write_cache(path, &bytes, Access::Private);
    }
}

/// Writes the listing file for `archive`. Only rollouts the next refresh
/// would leave alone are named, so one that has to be read again makes the
/// listing miss.
fn write_listing(cache_path: &Path, archive: &ProcessArchive) {
    // No sessions: nothing to list, and no `.codex` folder to make for it.
    if archive.merged.is_empty() {
        return;
    }
    let listing = ArchiveListing {
        version: LISTING_VERSION,
        cache_version: CACHE_VERSION,
        files: archive
            .cache
            .files
            .iter()
            .filter(|(_, entry)| entry.prefix_hash != 0)
            .map(|(path, entry)| (path.clone(), entry.fingerprint))
            .collect(),
        merged: archive.merged.clone(),
    };
    write_cache_json(&listing_path(cache_path), &listing);
}

/// How many changed rollouts a listing is brought up to date for by reading
/// them again. Past this the cache is loaded, which also saves the result.
const MAX_LISTING_RESCANS: usize = 8;

/// `listing` brought up to date with the rollouts under `root`, without the
/// cache. A rollout whose fingerprint is unchanged keeps its row, which is
/// the condition under which `refresh_cache` leaves it alone. A changed or
/// new rollout (a live session's, typically) is read again in full when its
/// thread has no other rollout. Anything else returns `None`: a removed
/// rollout, a thread spread over several rollouts, or too many changes.
fn current_listing(root: &Path, listing: &ArchiveListing) -> Option<Vec<CodexRolloutSnapshot>> {
    if listing.version != LISTING_VERSION
        || listing.cache_version != CACHE_VERSION
        || listing.merged.is_empty()
    {
        return None;
    }
    let candidates = collect_rollouts(root);
    let mut changed = Vec::new();
    let mut unchanged = 0usize;
    for path in &candidates {
        let current = fingerprint(path)?;
        let same = has_strong_fingerprint(current)
            && listing
                .files
                .get(path.to_string_lossy().as_ref())
                .is_some_and(|stored| *stored == current);
        if same {
            unchanged += 1;
        } else {
            changed.push((path, current));
        }
    }
    let known_changed = changed
        .iter()
        .filter(|(path, _)| listing.files.contains_key(path.to_string_lossy().as_ref()))
        .count();
    // Every rollout the listing names must still be there.
    if unchanged + known_changed != listing.files.len() || changed.len() > MAX_LISTING_RESCANS {
        return None;
    }
    let mut merged = listing.merged.clone();
    for (path, current) in changed {
        // Rows that were computed from this rollout, alone or with others.
        let mut rows = merged
            .iter()
            .enumerate()
            .filter(|(_, row)| row.path == *path || row.paths.iter().any(|other| other == path));
        let previous = rows.next().map(|(index, _)| index);
        if rows.next().is_some() {
            return None;
        }
        if let Some(index) = previous {
            let row = &merged[index];
            if row.path != *path || row.paths.iter().any(|other| other != path) {
                return None;
            }
        }
        let fresh = match refresh_rollout(path, current, None) {
            Some(mut cached) if !cached.snapshot.thread_id.is_empty() => {
                hydrate_stream_ids(&mut cached);
                Some(listing_snapshot(&cached.snapshot))
            }
            _ => None,
        };
        // Another rollout of the same thread means a merge, which needs
        // the message text the listing does not hold.
        if let Some(fresh) = &fresh {
            let shared = merged
                .iter()
                .enumerate()
                .any(|(index, row)| Some(index) != previous && row.thread_id == fresh.thread_id);
            if shared {
                return None;
            }
        }
        match (previous, fresh) {
            (Some(index), Some(fresh)) => merged[index] = fresh,
            (Some(index), None) => {
                merged.remove(index);
            }
            (None, Some(fresh)) => merged.push(fresh),
            (None, None) => {}
        }
    }
    Some(merged)
}

fn read_listing_file(cache_path: &Path) -> Option<ArchiveListing> {
    let file = File::open(listing_path(cache_path)).ok()?;
    serde_json::from_reader(BufReader::new(file)).ok()
}

/// What the listing fast path keeps per `(root, cache)` pair: the listing
/// file as parsed, and the rows it last gave out (for `cached_thread_paths`).
struct ListingMemo {
    stored: ArchiveListing,
    current: Vec<CodexRolloutSnapshot>,
}

static LISTING_STATE: OnceLock<Mutex<HashMap<(PathBuf, PathBuf), ListingMemo>>> = OnceLock::new();

fn listing_state() -> &'static Mutex<HashMap<(PathBuf, PathBuf), ListingMemo>> {
    LISTING_STATE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// The listing without loading the cache, or `None` when the cache is needed.
fn listing_without_cache(
    root: &Path,
    cache_path: &Path,
    key: &(PathBuf, PathBuf),
) -> Option<Vec<CodexRolloutSnapshot>> {
    let mut memos = listing_state()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(memo) = memos.get_mut(key) {
        if let Some(current) = current_listing(root, &memo.stored) {
            memo.current = current.clone();
            return Some(current);
        }
    }
    // Another process may have written a newer listing since.
    let stored = read_listing_file(cache_path)?;
    match current_listing(root, &stored) {
        Some(current) => {
            memos.insert(
                key.clone(),
                ListingMemo {
                    stored,
                    current: current.clone(),
                },
            );
            Some(current)
        }
        None => {
            memos.remove(key);
            None
        }
    }
}

fn load_snapshots_with(
    root: &Path,
    cache_path: &Path,
    view: SnapshotView,
) -> Vec<CodexRolloutSnapshot> {
    let key = (root.to_path_buf(), cache_path.to_path_buf());
    let mut state = archive_state()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    // A listing asked for before this process loaded the cache: the stored
    // listing answers it when no rollout changed, and the cache (message
    // text, token events) stays on disk.
    if matches!(view, SnapshotView::Listing) && !state.contains_key(&key) {
        if let Some(merged) = listing_without_cache(root, cache_path, &key) {
            return merged;
        }
    }
    let archive = state.entry(key).or_insert_with(|| ProcessArchive {
        cache: read_cache_file(cache_path),
        merged: Vec::new(),
        listing_saved: false,
    });
    let refreshed = refresh_cache(&mut archive.cache, root);
    let trimmed = trim_message_cache(&mut archive.cache, MAX_PROCESS_MESSAGE_BYTES);
    let dirty = refreshed || trimmed;
    if dirty || archive.merged.is_empty() {
        // Keep only listing metadata in the second index. Full text and token
        // events already live in cache.files; cloning them here doubles retention.
        archive.merged = merge_all(&archive.cache)
            .iter()
            .map(listing_snapshot)
            .collect();
        if dirty {
            write_cache(cache_path, &archive.cache);
        }
    }
    if dirty || !archive.listing_saved {
        write_listing(cache_path, archive);
        archive.listing_saved = true;
    }
    match view {
        SnapshotView::Full => merge_all(&archive.cache),
        SnapshotView::Listing => archive.merged.clone(),
    }
}

pub(crate) fn load_snapshots(root: &Path, cache_path: &Path) -> Vec<CodexRolloutSnapshot> {
    load_snapshots_with(root, cache_path, SnapshotView::Full)
}

pub(crate) fn load_listing_snapshots(root: &Path, cache_path: &Path) -> Vec<CodexRolloutSnapshot> {
    load_snapshots_with(root, cache_path, SnapshotView::Listing)
}

/// Fast path for conversation loading when History/Cost already warmed the archive.
pub(crate) fn cached_thread_paths(sessions_root: &Path, thread_id: &str) -> Option<Vec<PathBuf>> {
    let cache_path = sessions_root.parent()?.join(ARCHIVE_CACHE_FILENAME);
    let key = (sessions_root.to_path_buf(), cache_path);
    let state = archive_state()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let listings = listing_state()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let merged = match state.get(&key) {
        Some(archive) => &archive.merged,
        None => &listings.get(&key)?.current,
    };
    let snapshot = merged.iter().find(|item| item.thread_id == thread_id)?;
    let mut paths = snapshot.paths.clone();
    if !paths.contains(&snapshot.path) {
        paths.push(snapshot.path.clone());
    }
    Some(paths)
}

fn merge_snapshot(existing: &mut CodexRolloutSnapshot, incoming: CodexRolloutSnapshot) {
    let incoming_is_newer = (incoming.updated_at_ms, incoming.path.as_os_str())
        > (existing.updated_at_ms, existing.path.as_os_str());
    let fallback_display = if incoming_is_newer && !incoming.display.is_empty() {
        incoming.display.clone()
    } else {
        existing.display.clone()
    };
    existing.created_at_ms = match (existing.created_at_ms, incoming.created_at_ms) {
        (0, created) | (created, 0) => created,
        (left, right) => left.min(right),
    };
    existing.updated_at_ms = existing.updated_at_ms.max(incoming.updated_at_ms);
    existing.messages_complete &= incoming.messages_complete;
    if existing.paths.is_empty() {
        existing.paths.push(existing.path.clone());
    }
    for path in incoming.paths.iter().chain(std::iter::once(&incoming.path)) {
        if !existing.paths.contains(path) {
            existing.paths.push(path.clone());
        }
    }
    let mut indexed_bytes: usize = existing
        .messages
        .iter()
        .map(|message| message.text.len())
        .sum();
    for message in incoming.messages {
        if !existing.messages.contains(&message)
            && existing.messages.len() < MAX_INDEXED_MESSAGES
            && indexed_bytes.saturating_add(message.text.len()) <= MAX_INDEXED_MESSAGE_BYTES
        {
            indexed_bytes += message.text.len();
            existing.messages.push(message);
        }
    }
    existing
        .messages
        .sort_by(|left, right| left.timestamp.cmp(&right.timestamp));
    for event in incoming.token_events {
        if !existing.token_events.contains(&event) {
            existing.token_events.push(event);
        }
    }
    existing
        .token_events
        .sort_by(|left, right| left.timestamp.cmp(&right.timestamp));
    if incoming_is_newer {
        existing.cwd = incoming.cwd;
        existing.surface = incoming.surface;
        existing.agent_kind = incoming.agent_kind;
        existing.parent_thread_id = incoming.parent_thread_id;
        existing.path = incoming.path;
    }
    existing.display = if existing.messages_complete {
        existing
            .messages
            .iter()
            .rev()
            .find(|message| message.role == "user")
            .map(|message| truncate(message.text.trim(), MAX_DISPLAY_CHARS))
            .unwrap_or(fallback_display)
    } else {
        fallback_display
    };
    rebuild_token_days(existing);
}

pub(crate) fn load_default_snapshots(home: &Path) -> Vec<CodexRolloutSnapshot> {
    load_snapshots(&default_sessions_root(home), &default_cache_path(home))
}

pub(crate) fn load_default_listing(home: &Path) -> Vec<CodexRolloutSnapshot> {
    load_listing_snapshots(&default_sessions_root(home), &default_cache_path(home))
}

impl CodexRolloutSnapshot {
    /// Every rollout file this thread was read from.
    pub(crate) fn rollout_paths(&self) -> impl Iterator<Item = &PathBuf> {
        self.paths.iter().chain(std::iter::once(&self.path))
    }
}

pub(crate) fn search_rollout<F>(
    snapshot: &CodexRolloutSnapshot,
    query: &str,
    case_sensitive: bool,
    whole_word: bool,
    phrase_match: F,
) -> Option<String>
where
    F: Fn(&str, &str, bool) -> bool,
{
    let matches = |text: &str| {
        let normalized = if case_sensitive {
            Cow::Borrowed(text)
        } else {
            Cow::Owned(text.to_lowercase())
        };
        phrase_match(&normalized, query, whole_word)
    };

    if snapshot.messages_complete {
        return snapshot
            .messages
            .iter()
            .find(|message| matches(&message.text))
            .map(|message| message.text.clone());
    }

    // The persisted message cache is intentionally bounded. For an incomplete
    // snapshot, stream the authoritative message records from every merged
    // rollout so deep search remains exact without retaining unbounded text.
    let mut searched = HashSet::new();
    let mut all_paths_read = true;
    for path in snapshot.paths.iter().chain(std::iter::once(&snapshot.path)) {
        if !searched.insert(path) {
            continue;
        }
        let Ok(file) = rollout_file::open(path) else {
            all_paths_read = false;
            continue;
        };
        for line in BufReader::new(file).lines().map_while(Result::ok) {
            let Ok(value) = serde_json::from_str::<Value>(&line) else {
                continue;
            };
            let Some((_, text)) = message_text(&value) else {
                continue;
            };
            if matches(&text) {
                return Some(text);
            }
        }
    }
    if all_paths_read {
        return None;
    }

    // If a rollout disappeared after caching, retain the previous best-effort
    // behavior for its cached excerpts rather than dropping all searchability.
    snapshot
        .messages
        .iter()
        .find(|message| matches(&message.text))
        .map(|message| message.text.clone())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn write_rollout(path: &Path, lines: &[&str]) {
        std::fs::write(path, lines.join("\n")).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn the_cache_is_private_whatever_the_old_file_was() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("cache.json");
        std::fs::write(&path, "old").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        write_cache(&path, &ArchiveCache::default());
        let mode = std::fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }

    #[test]
    fn v6_cache_json_round_trips_byte_identically() {
        // A cache written before surface/agentKind became enums must parse and
        // re-serialize unchanged, so CACHE_VERSION does not need a bump.
        let json = concat!(
            r#"{"version":6,"files":{"/tmp/a.jsonl":{"#,
            r#""fingerprint":{"size":10,"modifiedNs":20,"changedNs":30,"identity":40},"#,
            r#""snapshot":{"threadId":"t-1","cwd":"/tmp/app","surface":"app","#,
            r#""agentKind":"subagent","parentThreadId":"p-1","display":"hi","#,
            r#""createdAtMs":1,"updatedAtMs":2,"tokenDays":[],"path":"/tmp/a.jsonl","#,
            r#""paths":["/tmp/a.jsonl"],"messagesComplete":true,"messages":[],"tokenEvents":[]},"#,
            r#""offset":10,"currentModel":"gpt-5","indexedMessageBytes":0,"anchor":[1,2],"#,
            r#""prefixHash":99}}}"#
        );
        let cache: ArchiveCache = serde_json::from_str(json).unwrap();
        assert_eq!(cache.version, CACHE_VERSION);
        let entry = &cache.files["/tmp/a.jsonl"];
        assert_eq!(entry.snapshot.surface, SessionSurface::App);
        assert_eq!(entry.snapshot.agent_kind, AgentKind::Subagent);
        assert_eq!(serde_json::to_string(&cache).unwrap(), json);

        for (surface, kind) in [
            ("cli", "root"),
            ("exec", "internal"),
            ("integration", "root"),
            ("unknown", "root"),
        ] {
            let json = json
                .replace(r#""surface":"app""#, &format!(r#""surface":"{surface}""#))
                .replace(
                    r#""agentKind":"subagent""#,
                    &format!(r#""agentKind":"{kind}""#),
                );
            let cache: ArchiveCache = serde_json::from_str(&json).unwrap();
            assert_eq!(serde_json::to_string(&cache).unwrap(), json);
        }
    }

    #[test]
    fn parses_app_cli_subagent_and_internal_metadata() {
        let directory = tempfile::tempdir().unwrap();
        let app = directory.path().join("app.jsonl");
        write_rollout(
            &app,
            &[
                r#"{"timestamp":"2026-07-13T01:00:00Z","type":"session_meta","payload":{"id":"app-1","cwd":"/tmp/app","source":"vscode","originator":"Codex Desktop"}}"#,
            ],
        );
        let cli = directory.path().join("cli.jsonl");
        write_rollout(
            &cli,
            &[
                r#"{"timestamp":"2026-07-13T01:00:00Z","type":"session_meta","payload":{"id":"cli-1","cwd":"/tmp/cli","source":"cli","originator":"codex-tui"}}"#,
            ],
        );
        let child = directory.path().join("child.jsonl");
        write_rollout(
            &child,
            &[
                r#"{"timestamp":"2026-07-13T01:00:00Z","type":"session_meta","payload":{"id":"child-1","cwd":"/tmp/app","originator":"Codex Desktop","source":{"subagent":{"thread_spawn":{"parent_thread_id":"app-1","depth":1}}}}}"#,
            ],
        );
        let guardian = directory.path().join("guardian.jsonl");
        write_rollout(
            &guardian,
            &[
                r#"{"timestamp":"2026-07-13T01:00:00Z","type":"session_meta","payload":{"id":"guardian-1","cwd":"/tmp/app","originator":"Codex Desktop","source":{"subagent":{"other":"guardian"}}}}"#,
            ],
        );
        let future_internal = directory.path().join("future-internal.jsonl");
        write_rollout(
            &future_internal,
            &[
                r#"{"timestamp":"2026-07-13T01:00:00Z","type":"session_meta","payload":{"id":"future-internal-1","cwd":"/tmp/app","originator":"Codex Desktop","source":{"subagent":{"other":"new_helper_kind"}}}}"#,
            ],
        );
        let integration = directory.path().join("integration.jsonl");
        write_rollout(
            &integration,
            &[
                r#"{"timestamp":"2026-07-13T01:00:00Z","type":"session_meta","payload":{"id":"integration-1","cwd":"/tmp/app","source":"vscode","originator":"Claude Code"}}"#,
            ],
        );

        assert_eq!(scan_rollout(&app).unwrap().surface, SessionSurface::App);
        assert_eq!(scan_rollout(&cli).unwrap().surface, SessionSurface::Cli);
        let child = scan_rollout(&child).unwrap();
        assert_eq!(child.agent_kind, AgentKind::Subagent);
        assert_eq!(child.parent_thread_id.as_deref(), Some("app-1"));
        assert!(scan_rollout(&guardian).unwrap().is_internal());
        assert!(scan_rollout(&future_internal).unwrap().is_internal());
        assert_eq!(
            scan_rollout(&integration).unwrap().surface,
            SessionSurface::Integration
        );
    }

    #[test]
    fn token_totals_use_cumulative_deltas_and_include_reasoning() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("tokens.jsonl");
        write_rollout(
            &path,
            &[
                r#"{"timestamp":"2026-07-13T01:00:00Z","type":"session_meta","payload":{"id":"token-1","cwd":"/tmp/p","source":"cli","originator":"codex-tui"}}"#,
                r#"{"timestamp":"2026-07-13T01:01:00Z","type":"turn_context","payload":{"model":"gpt-5.4"}}"#,
                r#"{"timestamp":"2026-07-13T01:02:00Z","type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":{"input_tokens":100,"cached_input_tokens":40,"output_tokens":30,"reasoning_output_tokens":10,"total_tokens":130}}}}"#,
                r#"{"timestamp":"2026-07-13T01:03:00Z","type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":{"input_tokens":250,"cached_input_tokens":100,"output_tokens":70,"reasoning_output_tokens":25,"total_tokens":320}}}}"#,
            ],
        );
        let snapshot = scan_rollout(&path).unwrap();
        assert_eq!(snapshot.token_days.len(), 1);
        let usage = snapshot.token_days[0].usage;
        assert_eq!(usage.input_tokens, 250);
        assert_eq!(usage.cached_input_tokens, 100);
        assert_eq!(usage.output_tokens, 70);
        assert_eq!(usage.reasoning_output_tokens, 25);
        assert_eq!(usage.total_tokens, 320);
    }

    #[test]
    fn partial_line_is_ignored_and_size_change_invalidates_cache() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().join("sessions");
        std::fs::create_dir_all(&root).unwrap();
        let path = root.join("partial.jsonl");
        std::fs::write(
            &path,
            concat!(
                r#"{"timestamp":"2026-07-13T01:00:00Z","type":"session_meta","payload":{"id":"partial-1","cwd":"/tmp/p","source":"cli","originator":"codex-tui"}}"#,
                "\n{\"timestamp\":\"incomplete"
            ),
        )
        .unwrap();
        let cache = directory.path().join("cache.json");
        let first = load_snapshots(&root, &cache);
        assert_eq!(first.len(), 1);
        assert!(first[0].display.is_empty());

        std::fs::write(
            &path,
            concat!(
                r#"{"timestamp":"2026-07-13T01:00:00Z","type":"session_meta","payload":{"id":"partial-1","cwd":"/tmp/p","source":"cli","originator":"codex-tui"}}"#,
                "\n",
                r#"{"timestamp":"2026-07-13T01:01:00Z","type":"event_msg","payload":{"type":"user_message","message":"completed prompt"}}"#
            ),
        )
        .unwrap();
        let second = load_snapshots(&root, &cache);
        assert_eq!(second[0].display, "completed prompt");
    }

    #[test]
    fn response_item_messages_are_used_as_display() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("messages.jsonl");
        write_rollout(
            &path,
            &[
                r#"{"timestamp":"2026-07-13T01:00:00Z","type":"session_meta","payload":{"id":"message-1","cwd":"/tmp/p","source":"cli","originator":"codex-tui"}}"#,
                r#"{"timestamp":"2026-07-13T01:01:00Z","type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"private duplicate"}]}}"#,
                r#"{"timestamp":"2026-07-13T01:02:00Z","type":"event_msg","payload":{"type":"user_message","message":"real request"}}"#,
            ],
        );
        let snapshot = scan_rollout(&path).unwrap();
        assert_eq!(snapshot.display, "real request");
        assert_eq!(snapshot.messages.len(), 2);
    }

    #[test]
    fn deep_search_includes_response_item_messages_without_the_rollout_file() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("search.jsonl");
        write_rollout(
            &path,
            &[
                r#"{"timestamp":"2026-07-13T01:00:00Z","type":"session_meta","payload":{"id":"search-1","cwd":"/tmp/p","source":"cli","originator":"codex-tui"}}"#,
                r#"{"timestamp":"2026-07-13T01:01:00Z","type":"response_item","payload":{"type":"message","role":"assistant","content":[{"type":"output_text","text":"private needle"}]}}"#,
                r#"{"timestamp":"2026-07-13T01:03:00Z","type":"event_msg","payload":{"type":"agent_message","message":"visible needle"}}"#,
            ],
        );
        let snapshot = scan_rollout(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        let hit = search_rollout(&snapshot, "private", false, false, |text, query, _| {
            text.contains(query)
        });
        assert_eq!(hit.as_deref(), Some("private needle"));
    }

    #[test]
    fn deep_search_falls_back_to_full_authoritative_message_text() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("long-search.jsonl");
        let message = format!(
            "{} needle-beyond-index",
            "x".repeat(MAX_INDEXED_MESSAGE_CHARS + 32)
        );
        let lines = [
            serde_json::json!({
                "timestamp":"2026-07-13T01:00:00Z", "type":"session_meta",
                "payload":{"id":"long-search-1","cwd":"/tmp/p","source":"cli","originator":"codex-tui"}
            })
            .to_string(),
            serde_json::json!({
                "timestamp":"2026-07-13T01:01:00Z", "type":"event_msg",
                "payload":{"type":"agent_message","message":message}
            })
            .to_string(),
        ];
        std::fs::write(&path, lines.join("\n")).unwrap();

        let snapshot = scan_rollout(&path).unwrap();
        assert!(!snapshot.messages[0].text.contains("needle-beyond-index"));
        let hit = search_rollout(
            &snapshot,
            "needle-beyond-index",
            false,
            false,
            |text, query, _| text.contains(query),
        );
        assert!(hit.is_some_and(|text| text.ends_with("needle-beyond-index")));
    }

    #[test]
    fn deep_search_does_not_use_truncation_as_a_word_boundary() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("whole-word-search.jsonl");
        let message = format!(
            "{} needleSuffix",
            "x".repeat(MAX_INDEXED_MESSAGE_CHARS - " needle".chars().count())
        );
        let lines = [
            serde_json::json!({
                "timestamp":"2026-07-13T01:00:00Z", "type":"session_meta",
                "payload":{"id":"whole-word-1","cwd":"/tmp/p","source":"cli","originator":"codex-tui"}
            })
            .to_string(),
            serde_json::json!({
                "timestamp":"2026-07-13T01:01:00Z", "type":"event_msg",
                "payload":{"type":"agent_message","message":message}
            })
            .to_string(),
        ];
        std::fs::write(&path, lines.join("\n")).unwrap();

        let snapshot = scan_rollout(&path).unwrap();
        assert!(snapshot.messages[0].text.ends_with("needle…"));
        let hit = search_rollout(
            &snapshot,
            "needle",
            false,
            true,
            |text, query, whole_word| {
                let Some(index) = text.find(query) else {
                    return false;
                };
                !whole_word
                    || text[index + query.len()..]
                        .chars()
                        .next()
                        .is_none_or(|character| !character.is_alphanumeric())
            },
        );
        assert!(hit.is_none());
    }

    fn mixed_case_rollout(directory: &Path) -> (PathBuf, CodexRolloutSnapshot) {
        let path = directory.join("case-search.jsonl");
        write_rollout(
            &path,
            &[
                r#"{"timestamp":"2026-07-13T01:00:00Z","type":"session_meta","payload":{"id":"case-1","cwd":"/tmp/p","source":"cli","originator":"codex-tui"}}"#,
                r#"{"timestamp":"2026-07-13T01:01:00Z","type":"event_msg","payload":{"type":"agent_message","message":"Mixed NEEDLE Text"}}"#,
            ],
        );
        let snapshot = scan_rollout(&path).unwrap();
        (path, snapshot)
    }

    /// Records each haystack the matcher sees and matches on substring.
    fn recording_matcher(
        seen: &std::cell::RefCell<Vec<String>>,
    ) -> impl Fn(&str, &str, bool) -> bool + '_ {
        move |text, query, _| {
            seen.borrow_mut().push(text.to_string());
            text.contains(query)
        }
    }

    #[test]
    fn deep_search_normalizes_case_but_returns_original_text_on_every_path() {
        let directory = tempfile::tempdir().unwrap();
        let (path, complete) = mixed_case_rollout(directory.path());
        assert!(complete.messages_complete);
        let mut incomplete = complete.clone();
        incomplete.messages_complete = false;

        // Complete cache path and disk-stream path.
        for snapshot in [&complete, &incomplete] {
            let seen = std::cell::RefCell::new(Vec::new());
            let hit = search_rollout(snapshot, "needle", false, false, recording_matcher(&seen));
            assert_eq!(hit.as_deref(), Some("Mixed NEEDLE Text"));
            assert_eq!(seen.borrow().as_slice(), ["mixed needle text"]);

            let seen = std::cell::RefCell::new(Vec::new());
            let hit = search_rollout(snapshot, "needle", true, false, recording_matcher(&seen));
            assert!(hit.is_none());
            assert_eq!(seen.borrow().as_slice(), ["Mixed NEEDLE Text"]);
        }

        // Fallback path: the rollout disappeared, so cached excerpts are used.
        std::fs::remove_file(&path).unwrap();
        let seen = std::cell::RefCell::new(Vec::new());
        let hit = search_rollout(
            &incomplete,
            "needle",
            false,
            false,
            recording_matcher(&seen),
        );
        assert_eq!(hit.as_deref(), Some("Mixed NEEDLE Text"));
        assert_eq!(seen.borrow().as_slice(), ["mixed needle text"]);
        let hit = search_rollout(&incomplete, "NEEDLE", true, false, |text, query, _| {
            text.contains(query)
        });
        assert_eq!(hit.as_deref(), Some("Mixed NEEDLE Text"));
    }

    #[test]
    fn deep_search_passes_whole_word_flag_to_the_matcher() {
        let directory = tempfile::tempdir().unwrap();
        let (_path, snapshot) = mixed_case_rollout(directory.path());
        for whole_word in [false, true] {
            let hit = search_rollout(
                &snapshot,
                "needle",
                false,
                whole_word,
                |text, query, flag| flag == whole_word && text.contains(query),
            );
            assert_eq!(hit.as_deref(), Some("Mixed NEEDLE Text"));
        }
    }

    #[test]
    fn cached_thread_paths_hits_the_cache_written_at_default_cache_path() {
        let home = tempfile::tempdir().unwrap();
        let root = default_sessions_root(home.path());
        std::fs::create_dir_all(&root).unwrap();
        let path = root.join("rollout-2026-07-13T01-00-00-warm.jsonl");
        write_rollout(
            &path,
            &[
                r#"{"timestamp":"2026-07-13T01:00:00Z","type":"session_meta","payload":{"id":"warm","cwd":"/tmp/warm","source":"cli","originator":"codex-tui"}}"#,
                r#"{"timestamp":"2026-07-13T01:01:00Z","type":"event_msg","payload":{"type":"user_message","message":"warm prompt"}}"#,
            ],
        );

        load_snapshots(&root, &default_cache_path(home.path()));

        assert_eq!(cached_thread_paths(&root, "warm"), Some(vec![path]));
        assert_eq!(cached_thread_paths(&root, "missing"), None);
    }

    #[test]
    fn duplicate_thread_ids_merge_unique_messages_and_token_usage() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().join("sessions");
        std::fs::create_dir_all(&root).unwrap();
        write_rollout(
            &root.join("old.jsonl"),
            &[
                r#"{"timestamp":"2026-07-13T01:00:00Z","type":"session_meta","payload":{"id":"duplicate","cwd":"/tmp/old","source":"cli","originator":"codex-tui"}}"#,
                r#"{"timestamp":"2026-07-13T01:01:00Z","type":"event_msg","payload":{"type":"user_message","message":"older prompt"}}"#,
                r#"{"timestamp":"2026-07-13T01:02:00Z","type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":{"input_tokens":100,"output_tokens":20,"total_tokens":120}}}}"#,
            ],
        );
        write_rollout(
            &root.join("new.jsonl"),
            &[
                r#"{"timestamp":"2026-07-13T02:00:00Z","type":"session_meta","payload":{"id":"duplicate","cwd":"/tmp/new","source":"cli","originator":"codex-tui"}}"#,
                r#"{"timestamp":"2026-07-13T01:02:00Z","type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":{"input_tokens":100,"output_tokens":20,"total_tokens":120}}}}"#,
                r#"{"timestamp":"2026-07-13T02:01:00Z","type":"event_msg","payload":{"type":"user_message","message":"newer prompt"}}"#,
                r#"{"timestamp":"2026-07-13T02:02:00Z","type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":{"input_tokens":150,"output_tokens":30,"total_tokens":180}}}}"#,
            ],
        );
        let snapshots = load_snapshots(&root, &directory.path().join("cache.json"));
        assert_eq!(snapshots.len(), 1);
        assert_eq!(snapshots[0].cwd, "/tmp/new");
        assert_eq!(snapshots[0].display, "newer prompt");
        assert_eq!(snapshots[0].messages.len(), 2);
        assert_eq!(snapshots[0].token_days[0].usage.total_tokens, 180);
    }

    #[test]
    fn duplicate_thread_rollouts_keep_independent_cumulative_baselines() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().join("sessions");
        std::fs::create_dir_all(&root).unwrap();
        write_rollout(
            &root.join("old.jsonl"),
            &[
                r#"{"timestamp":"2026-07-13T01:00:00Z","type":"session_meta","payload":{"id":"resumed","cwd":"/tmp/p","source":"cli","originator":"codex-tui"}}"#,
                r#"{"timestamp":"2026-07-13T01:00:30Z","type":"turn_context","payload":{"model":"gpt-5.6-sol"}}"#,
                r#"{"timestamp":"2026-07-13T01:01:00Z","type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":{"input_tokens":80,"output_tokens":20,"total_tokens":100}}}}"#,
            ],
        );
        write_rollout(
            &root.join("resumed.jsonl"),
            &[
                r#"{"timestamp":"2026-07-13T02:00:00Z","type":"session_meta","payload":{"id":"resumed","cwd":"/tmp/p","source":"cli","originator":"codex-tui"}}"#,
                r#"{"timestamp":"2026-07-13T02:00:30Z","type":"turn_context","payload":{"model":"gpt-5.6-luna"}}"#,
                r#"{"timestamp":"2026-07-13T02:01:00Z","type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":{"input_tokens":120,"output_tokens":30,"total_tokens":150}}}}"#,
            ],
        );

        let snapshots = load_snapshots(&root, &directory.path().join("cache.json"));
        assert_eq!(snapshots.len(), 1);
        assert_eq!(snapshots[0].token_days.len(), 2);
        let sol = snapshots[0]
            .token_days
            .iter()
            .find(|day| day.model == "gpt-5.6-sol")
            .unwrap();
        assert_eq!(sol.usage.input_tokens, 80);
        assert_eq!(sol.usage.output_tokens, 20);
        let luna = snapshots[0]
            .token_days
            .iter()
            .find(|day| day.model == "gpt-5.6-luna")
            .unwrap();
        assert_eq!(luna.usage.input_tokens, 120);
        assert_eq!(luna.usage.output_tokens, 30);
        assert_eq!(
            snapshots[0]
                .token_days
                .iter()
                .map(|day| day.usage.total_tokens)
                .sum::<u64>(),
            250
        );
    }

    #[test]
    fn incremental_cache_retains_prior_events_and_resets_after_truncation() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().join("sessions");
        std::fs::create_dir_all(&root).unwrap();
        let path = root.join("incremental.jsonl");
        write_rollout(
            &path,
            &[
                r#"{"timestamp":"2026-07-13T01:00:00Z","type":"session_meta","payload":{"id":"incremental","cwd":"/tmp/old","source":"cli","originator":"codex-tui"}}"#,
                r#"{"timestamp":"2026-07-13T01:01:00Z","type":"event_msg","payload":{"type":"user_message","message":"first"}}"#,
            ],
        );
        let cache_path = directory.path().join("cache.json");
        load_snapshots(&root, &cache_path);
        let first_size = std::fs::metadata(&path).unwrap().len();
        use std::io::Write;
        let mut file = std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap();
        writeln!(
            file,
            "\n{{\"timestamp\":\"2026-07-13T01:02:00Z\",\"type\":\"event_msg\",\"payload\":{{\"type\":\"user_message\",\"message\":\"second\"}}}}"
        )
        .unwrap();
        let appended = load_snapshots(&root, &cache_path);
        assert_eq!(appended[0].messages.len(), 2);
        let cache: ArchiveCache =
            serde_json::from_slice(&std::fs::read(&cache_path).unwrap()).unwrap();
        assert!(cache.files.values().next().unwrap().offset > first_size);

        write_rollout(
            &path,
            &[
                r#"{"timestamp":"2026-07-13T03:00:00Z","type":"session_meta","payload":{"id":"incremental","cwd":"/tmp/new","source":"cli","originator":"codex-tui"}}"#,
                r#"{"timestamp":"2026-07-13T03:01:00Z","type":"event_msg","payload":{"type":"user_message","message":"replacement"}}"#,
            ],
        );
        let truncated = load_snapshots(&root, &cache_path);
        assert_eq!(truncated[0].display, "replacement");
        assert_eq!(truncated[0].messages.len(), 1);
    }

    #[test]
    fn archive_cache_invalidates_same_length_rewrite_with_preserved_mtime() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().join("sessions");
        std::fs::create_dir_all(&root).unwrap();
        let path = root.join("same-length.jsonl");
        let old_prompt = "old prompt";
        let new_prompt = "new prompt";
        let session = r#"{"timestamp":"2026-07-13T01:00:00Z","type":"session_meta","payload":{"id":"same-length","cwd":"/tmp/p","source":"cli","originator":"codex-tui"}}"#;
        let old_message = format!(
            r#"{{"timestamp":"2026-07-13T01:01:00Z","type":"event_msg","payload":{{"type":"user_message","message":"{old_prompt}"}}}}"#
        );
        let new_message = format!(
            r#"{{"timestamp":"2026-07-13T01:01:00Z","type":"event_msg","payload":{{"type":"user_message","message":"{new_prompt}"}}}}"#
        );
        assert_eq!(old_message.len(), new_message.len());
        std::fs::write(&path, format!("{session}\n{old_message}")).unwrap();
        let original_modified = std::fs::metadata(&path).unwrap().modified().unwrap();
        let cache_path = directory.path().join("cache.json");
        assert_eq!(load_snapshots(&root, &cache_path)[0].display, old_prompt);

        std::fs::write(&path, format!("{session}\n{new_message}")).unwrap();
        std::fs::File::open(&path)
            .unwrap()
            .set_modified(original_modified)
            .unwrap();
        let refreshed = load_snapshots(&root, &cache_path);
        assert_eq!(refreshed[0].display, new_prompt);
    }

    #[test]
    fn archive_cache_detects_middle_rewrite_before_anchor_on_append() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().join("sessions");
        std::fs::create_dir_all(&root).unwrap();
        let path = root.join("middle-rewrite.jsonl");
        let old_prompt = format!("old prompt {}", "a".repeat(96));
        let new_prompt = format!("new prompt {}", "b".repeat(96));
        assert_eq!(old_prompt.len(), new_prompt.len());
        let session = r#"{"timestamp":"2026-07-13T01:00:00Z","type":"session_meta","payload":{"id":"middle-rewrite","cwd":"/tmp/p","source":"cli","originator":"codex-tui"}}"#;
        let old_message = format!(
            r#"{{"timestamp":"2026-07-13T01:01:00Z","type":"event_msg","payload":{{"type":"user_message","message":"{old_prompt}"}}}}"#
        );
        let stable_tail = format!(
            r#"{{"timestamp":"2026-07-13T01:02:00Z","type":"event_msg","payload":{{"type":"agent_message","message":"{}"}}}}"#,
            "stable tail ".repeat(48)
        );
        assert!(stable_tail.len() > FILE_ANCHOR_BYTES);
        std::fs::write(&path, format!("{session}\n{old_message}\n{stable_tail}")).unwrap();
        let cache_path = directory.path().join("cache.json");
        assert_eq!(load_snapshots(&root, &cache_path)[0].display, old_prompt);

        let new_message = format!(
            r#"{{"timestamp":"2026-07-13T01:01:00Z","type":"event_msg","payload":{{"type":"user_message","message":"{new_prompt}"}}}}"#
        );
        assert_eq!(old_message.len(), new_message.len());
        std::fs::write(&path, format!("{session}\n{new_message}\n{stable_tail}")).unwrap();
        use std::io::Write;
        let mut file = std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap();
        writeln!(
            file,
            r#"{{"timestamp":"2026-07-13T01:03:00Z","type":"event_msg","payload":{{"type":"agent_message","message":"appended"}}}}"#
        )
        .unwrap();

        let refreshed = load_snapshots(&root, &cache_path);
        assert_eq!(refreshed[0].display, new_prompt);
        assert!(refreshed[0]
            .messages
            .iter()
            .any(|message| message.text == new_prompt));
        assert!(!refreshed[0]
            .messages
            .iter()
            .any(|message| message.text == old_prompt));
    }

    #[test]
    fn process_listing_does_not_duplicate_full_archive_and_eviction_keeps_search_exact() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().join("sessions");
        std::fs::create_dir(&root).unwrap();
        let path = root.join("session.jsonl");
        write_rollout(
            &path,
            &[
                r#"{"type":"session_meta","payload":{"id":"bounded","cwd":"/tmp","source":"cli"}}"#,
                r#"{"type":"event_msg","payload":{"type":"user_message","message":"needle"}}"#,
            ],
        );
        let cache_path = directory.path().join("cache.json");
        load_listing_snapshots(&root, &cache_path);
        let mut state = archive_state().lock().unwrap();
        let archive = state.get_mut(&(root.clone(), cache_path.clone())).unwrap();
        assert!(archive
            .merged
            .iter()
            .all(|s| s.messages.is_empty() && s.token_events.is_empty()));
        assert!(trim_message_cache(&mut archive.cache, 0));
        let snapshot = &archive.cache.files.values().next().unwrap().snapshot;
        assert!(!snapshot.messages_complete);
        assert!(snapshot.messages.is_empty());
        assert_eq!(
            search_rollout(snapshot, "needle", true, false, |text, query, _| text
                .contains(query))
            .as_deref(),
            Some("needle")
        );
    }

    #[test]
    fn merged_evicted_fragments_preserve_the_listing_prompt() {
        let directory = tempfile::tempdir().unwrap();
        let mut old = empty_cached(
            &directory.path().join("old"),
            FileFingerprint {
                size: 0,
                modified_ns: 0,
                changed_ns: 0,
                identity: 0,
            },
        )
        .snapshot;
        old.thread_id = "same".into();
        old.display = "old prompt".into();
        old.updated_at_ms = 1;
        old.messages_complete = false;
        let mut new = old.clone();
        new.updated_at_ms = 2;
        new.display = "new prompt".into();
        merge_snapshot(&mut old, new);
        assert_eq!(old.display, "new prompt");
    }

    #[test]
    fn incomplete_record_is_reread_without_retaining_a_large_pending_buffer() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("pending.jsonl");
        let header = "{\"type\":\"session_meta\",\"payload\":{\"id\":\"partial\"}}\n";
        std::fs::write(&path, format!("{header}{{\"type\":\"event_msg\",\"payload\":{{\"type\":\"user_message\",\"message\":\"{}", "x".repeat(1024*1024))).unwrap();
        let cached = refresh_rollout(&path, fingerprint(&path).unwrap(), None).unwrap();
        assert_eq!(cached.offset, header.len() as u64);
        assert_eq!(cached.pending.capacity(), 0);
        let mut file = File::options().append(true).open(&path).unwrap();
        file.write_all(b"\"}}\n").unwrap();
        drop(file);
        let complete = refresh_rollout(&path, fingerprint(&path).unwrap(), Some(cached)).unwrap();
        assert!(!complete.snapshot.display.is_empty());
        assert_eq!(complete.offset, std::fs::metadata(&path).unwrap().len());
        assert_eq!(complete.pending.capacity(), 0);
    }

    #[test]
    fn archive_does_not_retain_consumed_transcript_buffers() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("large.jsonl");
        let mut file = File::create(&path).unwrap();
        writeln!(
            file,
            "{{\"type\":\"session_meta\",\"payload\":{{\"id\":\"large\",\"cwd\":\"/tmp\",\"source\":\"cli\"}}}}"
        )
        .unwrap();
        let line = format!(
            "{{\"type\":\"response_item\",\"payload\":{{\"output\":\"{}\"}}}}\n",
            "x".repeat(2048)
        );
        for _ in 0..4096 {
            file.write_all(line.as_bytes()).unwrap();
        }
        drop(file);
        let cached = refresh_rollout(&path, fingerprint(&path).unwrap(), None).unwrap();
        assert!(cached.pending.is_empty());
        assert!(
            cached.pending.capacity() <= 64 * 1024,
            "consumed transcript retained {} bytes",
            cached.pending.capacity()
        );
    }

    #[test]
    fn unchanged_reload_does_not_rewrite_cache() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().join("sessions");
        std::fs::create_dir_all(&root).unwrap();
        write_rollout(
            &root.join("stable.jsonl"),
            &[
                r#"{"timestamp":"2026-07-13T01:00:00Z","type":"session_meta","payload":{"id":"stable","cwd":"/tmp/p","source":"cli","originator":"codex-tui"}}"#,
                r#"{"timestamp":"2026-07-13T01:01:00Z","type":"event_msg","payload":{"type":"user_message","message":"hello"}}"#,
            ],
        );
        let cache_path = directory.path().join("cache.json");
        load_snapshots(&root, &cache_path);
        let first = std::fs::read(&cache_path).unwrap();
        let sentinel = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000);
        File::options()
            .write(true)
            .open(&cache_path)
            .unwrap()
            .set_times(std::fs::FileTimes::new().set_modified(sentinel))
            .unwrap();
        let second = load_snapshots(&root, &cache_path);
        assert_eq!(
            std::fs::metadata(&cache_path).unwrap().modified().unwrap(),
            sentinel
        );
        assert_eq!(second[0].display, "hello");
        let after = std::fs::read(&cache_path).unwrap();
        assert_eq!(
            first, after,
            "unchanged rollouts must not rewrite the archive cache"
        );
    }

    #[test]
    fn process_cache_survives_deleted_cache_file() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().join("sessions");
        std::fs::create_dir_all(&root).unwrap();
        write_rollout(
            &root.join("cached.jsonl"),
            &[
                r#"{"timestamp":"2026-07-13T01:00:00Z","type":"session_meta","payload":{"id":"cached","cwd":"/tmp/p","source":"cli","originator":"codex-tui"}}"#,
                r#"{"timestamp":"2026-07-13T01:01:00Z","type":"event_msg","payload":{"type":"user_message","message":"keep me"}}"#,
            ],
        );
        let cache_path = directory.path().join("cache.json");
        load_snapshots(&root, &cache_path);
        std::fs::remove_file(&cache_path).unwrap();
        let second = load_snapshots(&root, &cache_path);
        assert_eq!(second[0].display, "keep me");
        assert!(
            !cache_path.exists(),
            "memory hit must not rewrite an unchanged cache"
        );
    }

    fn meta_line(id: &str) -> String {
        format!(
            r#"{{"timestamp":"2026-07-13T01:00:00Z","type":"session_meta","payload":{{"id":"{id}","cwd":"/tmp/p","source":"cli","originator":"codex-tui"}}}}"#
        )
    }

    fn user_line(minute: u32, text: &str) -> String {
        format!(
            r#"{{"timestamp":"2026-07-13T01:{minute:02}:00Z","type":"event_msg","payload":{{"type":"user_message","message":"{text}"}}}}"#
        )
    }

    fn tokens_line(minute: u32, total: u64) -> String {
        format!(
            r#"{{"timestamp":"2026-07-13T01:{minute:02}:30Z","type":"event_msg","payload":{{"type":"token_count","info":{{"total_token_usage":{{"input_tokens":{total},"output_tokens":0,"total_tokens":{total}}}}}}}}}"#
        )
    }

    fn write_lines(path: &Path, lines: &[String]) {
        let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
        write_rollout(path, &lines);
    }

    /// What a later process starts with: the files on disk and nothing else.
    fn forget_process_state(root: &Path, cache_path: &Path) {
        let key = (root.to_path_buf(), cache_path.to_path_buf());
        archive_state().lock().unwrap().remove(&key);
        listing_state().lock().unwrap().remove(&key);
    }

    fn cache_is_loaded(root: &Path, cache_path: &Path) -> bool {
        let key = (root.to_path_buf(), cache_path.to_path_buf());
        archive_state().lock().unwrap().contains_key(&key)
    }

    fn by_thread(mut rows: Vec<CodexRolloutSnapshot>) -> Vec<CodexRolloutSnapshot> {
        rows.sort_by(|left, right| left.thread_id.cmp(&right.thread_id));
        // The cache merges a thread's rollouts in hash-map order.
        for row in &mut rows {
            row.paths.sort();
        }
        rows
    }

    /// The listing a process computes from the rollouts alone.
    fn listing_from_scratch(root: &Path) -> Vec<CodexRolloutSnapshot> {
        let scratch = tempfile::tempdir().unwrap();
        by_thread(load_listing_snapshots(
            root,
            &scratch.path().join("cache.json"),
        ))
    }

    fn listing_fixture() -> (tempfile::TempDir, PathBuf, PathBuf) {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().join("sessions");
        std::fs::create_dir_all(&root).unwrap();
        for id in ["one", "two", "three"] {
            write_lines(
                &root.join(format!("{id}.jsonl")),
                &[
                    meta_line(id),
                    user_line(1, &format!("prompt {id}")),
                    tokens_line(1, 10),
                ],
            );
        }
        let cache_path = directory.path().join(ARCHIVE_CACHE_FILENAME);
        (directory, root, cache_path)
    }

    #[test]
    fn a_later_process_lists_from_the_listing_file_without_the_cache() {
        let (_directory, root, cache_path) = listing_fixture();
        let first = by_thread(load_listing_snapshots(&root, &cache_path));
        assert_eq!(first.len(), 3);
        assert!(listing_path(&cache_path).exists());

        forget_process_state(&root, &cache_path);
        // Without the cache file, only the listing can answer without a rescan.
        std::fs::remove_file(&cache_path).unwrap();
        let second = by_thread(load_listing_snapshots(&root, &cache_path));
        assert_eq!(second, first);
        assert!(!cache_is_loaded(&root, &cache_path));
        assert!(!cache_path.exists());
        assert_eq!(
            cached_thread_paths(&root, "two"),
            Some(vec![root.join("two.jsonl")])
        );

        // A third call reuses the parsed listing even if the file is gone.
        std::fs::remove_file(listing_path(&cache_path)).unwrap();
        let third = by_thread(load_listing_snapshots(&root, &cache_path));
        assert_eq!(third, first);
        assert!(!cache_is_loaded(&root, &cache_path));
    }

    #[test]
    fn the_listing_file_follows_a_rollout_that_grew_and_a_new_one() {
        let (_directory, root, cache_path) = listing_fixture();
        load_listing_snapshots(&root, &cache_path);
        forget_process_state(&root, &cache_path);

        write_lines(
            &root.join("two.jsonl"),
            &[
                meta_line("two"),
                user_line(1, "prompt two"),
                tokens_line(1, 10),
                user_line(5, "a later prompt"),
                tokens_line(5, 25),
            ],
        );
        write_lines(
            &root.join("four.jsonl"),
            &[meta_line("four"), user_line(2, "prompt four")],
        );
        let listed = by_thread(load_listing_snapshots(&root, &cache_path));
        assert!(!cache_is_loaded(&root, &cache_path));
        assert_eq!(listed.len(), 4);
        assert_eq!(listed, listing_from_scratch(&root));
        let two = listed.iter().find(|row| row.thread_id == "two").unwrap();
        assert_eq!(two.display, "a later prompt");
        assert_eq!(two.token_days[0].usage.total_tokens, 25);
    }

    #[test]
    fn the_listing_file_is_not_trusted_after_a_rollout_is_removed() {
        let (_directory, root, cache_path) = listing_fixture();
        load_listing_snapshots(&root, &cache_path);
        forget_process_state(&root, &cache_path);

        std::fs::remove_file(root.join("three.jsonl")).unwrap();
        let listed = by_thread(load_listing_snapshots(&root, &cache_path));
        assert!(cache_is_loaded(&root, &cache_path));
        assert_eq!(listed, listing_from_scratch(&root));
        assert_eq!(listed.len(), 2);

        // The cache path wrote a listing that matches again.
        forget_process_state(&root, &cache_path);
        assert_eq!(
            by_thread(load_listing_snapshots(&root, &cache_path)),
            listed
        );
        assert!(!cache_is_loaded(&root, &cache_path));
    }

    #[test]
    fn the_listing_file_is_not_trusted_for_a_thread_spread_over_rollouts() {
        let (_directory, root, cache_path) = listing_fixture();
        load_listing_snapshots(&root, &cache_path);
        forget_process_state(&root, &cache_path);

        // A second rollout of thread "one": merging needs the message text.
        write_lines(
            &root.join("one-resumed.jsonl"),
            &[meta_line("one"), user_line(9, "resumed prompt")],
        );
        let listed = by_thread(load_listing_snapshots(&root, &cache_path));
        assert!(cache_is_loaded(&root, &cache_path));
        assert_eq!(listed, listing_from_scratch(&root));
        assert_eq!(listed.len(), 3);

        // And a change to either rollout of that thread loads the cache too.
        forget_process_state(&root, &cache_path);
        write_lines(
            &root.join("one-resumed.jsonl"),
            &[
                meta_line("one"),
                user_line(9, "resumed prompt"),
                user_line(12, "one more"),
            ],
        );
        let listed = by_thread(load_listing_snapshots(&root, &cache_path));
        assert!(cache_is_loaded(&root, &cache_path));
        assert_eq!(listed, listing_from_scratch(&root));
    }

    #[test]
    fn a_listing_from_another_layout_version_is_ignored() {
        let (_directory, root, cache_path) = listing_fixture();
        let first = by_thread(load_listing_snapshots(&root, &cache_path));
        forget_process_state(&root, &cache_path);
        let path = listing_path(&cache_path);
        let text = std::fs::read_to_string(&path).unwrap();
        let needle = format!(r#""version":{LISTING_VERSION},"#);
        assert!(text.contains(&needle));
        std::fs::write(&path, text.replace(&needle, r#""version":0,"#)).unwrap();
        let second = by_thread(load_listing_snapshots(&root, &cache_path));
        assert!(cache_is_loaded(&root, &cache_path));
        assert_eq!(second, first);
    }

    #[test]
    fn listing_snapshots_omit_search_index_but_keep_cost_fields() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().join("sessions");
        std::fs::create_dir_all(&root).unwrap();
        write_rollout(
            &root.join("listed.jsonl"),
            &[
                r#"{"timestamp":"2026-07-13T01:00:00Z","type":"session_meta","payload":{"id":"listed","cwd":"/tmp/p","source":"cli","originator":"codex-tui"}}"#,
                r#"{"timestamp":"2026-07-13T01:01:00Z","type":"turn_context","payload":{"model":"gpt-5.4"}}"#,
                r#"{"timestamp":"2026-07-13T01:02:00Z","type":"event_msg","payload":{"type":"user_message","message":"prompt text"}}"#,
                r#"{"timestamp":"2026-07-13T01:03:00Z","type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":{"input_tokens":10,"output_tokens":4,"total_tokens":14}}}}"#,
            ],
        );
        let cache_path = directory.path().join("cache.json");
        let listing = load_listing_snapshots(&root, &cache_path);
        assert_eq!(listing[0].display, "prompt text");
        assert!(listing[0].messages.is_empty());
        assert!(listing[0].token_events.is_empty());
        assert_eq!(listing[0].token_days[0].usage.total_tokens, 14);

        let full = load_snapshots(&root, &cache_path);
        assert_eq!(full[0].messages.len(), 1);
        assert_eq!(full[0].token_events.len(), 1);
    }

    #[test]
    #[ignore]
    fn real_home_archive_load_timing() {
        let home = dirs::home_dir().expect("home directory");
        let sessions = default_sessions_root(&home);
        if !sessions.exists() {
            return;
        }
        let started = std::time::Instant::now();
        let first = load_default_listing(&home);
        let first_elapsed = started.elapsed();
        let started = std::time::Instant::now();
        let second = load_default_listing(&home);
        let second_elapsed = started.elapsed();
        let started = std::time::Instant::now();
        let full = load_default_snapshots(&home);
        let full_elapsed = started.elapsed();
        let messages: usize = full.iter().map(|snapshot| snapshot.messages.len()).sum();
        eprintln!(
            "codex archive listing {} sessions: first {first_elapsed:?}, second {second_elapsed:?}; full {} messages in {full_elapsed:?}",
            first.len(),
            messages
        );
        assert_eq!(first.len(), second.len());
        assert_eq!(first.len(), full.len());
        assert!(
            second_elapsed * 4 < first_elapsed || second_elapsed.as_millis() < 200,
            "warm listing should reuse the process cache (first {first_elapsed:?}, second {second_elapsed:?})"
        );
    }

    #[test]
    fn token_stream_id_is_not_persisted_and_still_merges_independent_streams() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().join("sessions");
        std::fs::create_dir_all(&root).unwrap();
        write_rollout(
            &root.join("old.jsonl"),
            &[
                r#"{"timestamp":"2026-07-13T01:00:00Z","type":"session_meta","payload":{"id":"resumed","cwd":"/tmp/p","source":"cli","originator":"codex-tui"}}"#,
                r#"{"timestamp":"2026-07-13T01:00:30Z","type":"turn_context","payload":{"model":"gpt-5.6-sol"}}"#,
                r#"{"timestamp":"2026-07-13T01:01:00Z","type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":{"input_tokens":80,"output_tokens":20,"total_tokens":100}}}}"#,
            ],
        );
        write_rollout(
            &root.join("new.jsonl"),
            &[
                r#"{"timestamp":"2026-07-13T02:00:00Z","type":"session_meta","payload":{"id":"resumed","cwd":"/tmp/p","source":"cli","originator":"codex-tui"}}"#,
                r#"{"timestamp":"2026-07-13T02:00:30Z","type":"turn_context","payload":{"model":"gpt-5.6-luna"}}"#,
                r#"{"timestamp":"2026-07-13T02:01:00Z","type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":{"input_tokens":120,"output_tokens":30,"total_tokens":150}}}}"#,
            ],
        );
        let cache_path = directory.path().join("cache.json");
        load_snapshots(&root, &cache_path);
        // Simulate a fresh process so this exercises stream-id hydration from disk.
        archive_state()
            .lock()
            .unwrap()
            .remove(&(root.clone(), cache_path.clone()));
        let snapshots = load_snapshots(&root, &cache_path);
        let json = String::from_utf8(std::fs::read(&cache_path).unwrap()).unwrap();
        assert!(
            !json.contains("streamId"),
            "per-event stream ids must not bloat the on-disk cache"
        );
        assert_eq!(
            snapshots[0]
                .token_days
                .iter()
                .map(|day| day.usage.total_tokens)
                .sum::<u64>(),
            250
        );
    }

    // ── Compressed rollouts (`rollout_file`) ───────────────────────────

    /// `row` without where it was read from.
    fn content(row: &CodexRolloutSnapshot) -> CodexRolloutSnapshot {
        let mut row = row.clone();
        row.path = PathBuf::new();
        row.paths.clear();
        for event in &mut row.token_events {
            event.stream_id.clear();
        }
        row
    }

    #[test]
    fn a_thread_stays_the_same_when_codex_compresses_it_and_turns_it_back() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().join("sessions");
        std::fs::create_dir_all(&root).unwrap();
        let cache_path = directory.path().join("cache.json");
        let path = root.join("rollout-one.jsonl");
        let mut lines = vec![
            meta_line("one"),
            user_line(1, "first prompt"),
            tokens_line(2, 100),
            user_line(3, "second prompt"),
            tokens_line(4, 250),
        ];
        write_lines(&path, &lines);
        let load = || {
            let rows = load_snapshots(&root, &cache_path);
            assert_eq!(rows.len(), 1);
            let listed = load_listing_snapshots(&root, &cache_path);
            assert_eq!(listed, [listing_snapshot(&rows[0])]);
            rows.into_iter().next().unwrap()
        };
        let plain = load();
        assert_eq!(plain.display, "second prompt");
        assert_eq!(plain.messages.len(), 2);
        assert_eq!(plain.token_days[0].usage.total_tokens, 250);

        // In the process that knew the plain file, and in one that starts now.
        let compressed = rollout_file::test_support::compress_for_test(&path);
        for _ in 0..2 {
            let row = load();
            assert_eq!(content(&row), content(&plain));
            assert_eq!(row.path, compressed);
            assert_eq!(row.paths, std::slice::from_ref(&compressed));
            forget_process_state(&root, &cache_path);
        }

        // Resumed: the plain file is back with more lines. The compressed
        // one is still there for a moment and counts for nothing.
        lines.push(user_line(5, "third prompt"));
        lines.push(tokens_line(6, 300));
        write_lines(&path, &lines);
        for _ in 0..2 {
            let row = load();
            assert_eq!(row.display, "third prompt");
            assert_eq!(row.messages.len(), 3);
            assert_eq!(row.token_days[0].usage.total_tokens, 300);
            assert_eq!(row.paths, std::slice::from_ref(&path));
            let _ = std::fs::remove_file(&compressed);
        }
    }

    /// Codex compresses in the background, also while the archive reads.
    #[test]
    fn a_rollout_switched_after_it_was_listed_keeps_its_thread() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().join("sessions");
        std::fs::create_dir_all(&root).unwrap();
        let (one, two) = (root.join("one.jsonl"), root.join("two.jsonl"));
        write_lines(&one, &[meta_line("one"), user_line(1, "hello")]);
        write_lines(&two, &[meta_line("two"), user_line(1, "hello")]);
        let mut cache = ArchiveCache::default();
        assert!(refresh_cache(&mut cache, &root));

        let listed = collect_rollouts(&root);
        let compressed = rollout_file::test_support::compress_for_test(&one);
        std::fs::remove_file(&two).unwrap();
        assert!(refresh_listed(&mut cache, listed));
        let files: Vec<&String> = cache.files.keys().collect();
        assert_eq!(files, [compressed.to_str().unwrap()]);
        assert_eq!(merge_all(&cache)[0].thread_id, "one");

        // The same in the other direction.
        let listed = collect_rollouts(&root);
        write_lines(&one, &[meta_line("one"), user_line(1, "hello")]);
        std::fs::remove_file(&compressed).unwrap();
        assert!(refresh_listed(&mut cache, listed));
        let files: Vec<&String> = cache.files.keys().collect();
        assert_eq!(files, [one.to_str().unwrap()]);
        assert!(!refresh_cache(&mut cache, &root));
    }

    #[test]
    fn a_damaged_compressed_rollout_keeps_its_thread_and_is_read_once() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().join("sessions");
        std::fs::create_dir_all(&root).unwrap();
        let path = root.join("damaged.jsonl");
        let mut lines = vec![meta_line("damaged")];
        lines.extend((0..20_000).map(|n| user_line(n % 60, &format!("prompt {}", n * 7919))));
        write_lines(&path, &lines);
        let compressed = rollout_file::test_support::compress_for_test(&path);
        let bytes = std::fs::read(&compressed).unwrap();
        std::fs::write(&compressed, &bytes[..bytes.len() / 2]).unwrap();
        // A file with no thread in it, and one that is not compressed at all.
        write_lines(&root.join("empty.jsonl"), &[]);
        std::fs::write(root.join("other.jsonl.zst"), "not compressed").unwrap();

        let mut cache = ArchiveCache::default();
        assert!(refresh_cache(&mut cache, &root));
        let rows = merge_all(&cache);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].thread_id, "damaged");
        assert!(rows[0].messages.len() > 1_000);
        // Nothing changed, so the cache is not written again.
        assert!(!refresh_cache(&mut cache, &root));
    }

    #[test]
    fn search_reads_a_compressed_rollout_beyond_the_text_kept_of_it() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().join("sessions");
        std::fs::create_dir_all(&root).unwrap();
        let path = root.join("long.jsonl");
        let long = format!(
            "{} needle at the end",
            "x".repeat(MAX_INDEXED_MESSAGE_CHARS)
        );
        write_lines(&path, &[meta_line("long"), user_line(1, &long)]);
        rollout_file::test_support::compress_for_test(&path);
        let rows = load_snapshots(&root, &directory.path().join("cache.json"));
        assert!(!rows[0].messages_complete);
        let find = |query: &str| {
            search_rollout(&rows[0], query, false, false, |text, query, _| {
                text.contains(query)
            })
        };
        assert_eq!(find("needle"), Some(long));
        assert_eq!(find("haystack"), None);
    }

    /// Many rollouts are read on several threads: the same rows as one at
    /// a time.
    #[test]
    fn many_new_rollouts_give_one_row_each() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().join("sessions");
        std::fs::create_dir_all(&root).unwrap();
        for n in 0..40u64 {
            let path = root.join(format!("rollout-{n:02}.jsonl"));
            let id = format!("thread-{n:02}");
            let prompt = format!("prompt {n}");
            write_lines(
                &path,
                &[meta_line(&id), user_line(1, &prompt), tokens_line(2, n + 1)],
            );
            if n % 2 == 0 {
                rollout_file::test_support::compress_for_test(&path);
            }
        }
        let rows = by_thread(load_snapshots(&root, &directory.path().join("cache.json")));
        assert_eq!(rows.len(), 40);
        for (n, row) in rows.iter().enumerate() {
            assert_eq!(row.thread_id, format!("thread-{n:02}"));
            assert_eq!(row.display, format!("prompt {n}"));
            assert_eq!(row.token_days[0].usage.total_tokens, n as u64 + 1);
        }
    }
}
