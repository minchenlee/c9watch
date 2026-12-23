//! Subagent detection by parsing parent session JSONL files.
//!
//! When Claude Code's Agent (a.k.a. Task) tool runs a subagent, the call appears in
//! the parent session's JSONL transcript as an assistant `tool_use` block with
//! `name = "Agent"` (or `"Task"` on some CC versions). The subagent's final output
//! comes back as a `tool_result` block referencing the same `tool_use_id`.
//!
//! While the subagent is running, the `tool_use` exists but no matching
//! `tool_result` has appeared yet — that's how we detect "running" subagents
//! without requiring users to install a hook.

use crate::session::cache::{
    build_from_line_batches, refresh_incremental_entry, FileVersion, IncrementalEntry,
};
use crate::session::parser::{parse_jsonl_entries, MessageContent, SessionEntry};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use std::time::Instant;

/// Status of a detected subagent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SubagentStatus {
    Running,
    Completed,
}

/// A subagent invocation found in a parent session's JSONL.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SubagentInfo {
    /// The Agent tool's `tool_use_id` — unique within the parent session.
    pub id: String,
    /// `subagent_type` from the Agent tool input (e.g. "general-purpose", "Explore").
    pub agent_type: String,
    /// Short description of the task (`description` field of Agent tool input).
    pub description: String,
    /// ISO-8601 timestamp when the tool_use was recorded.
    pub started_at: String,
    /// ISO-8601 timestamp when the tool_result was recorded (None if still running).
    pub completed_at: Option<String>,
    /// Parent session's UUID.
    pub parent_session_id: String,
    /// Running or Completed.
    pub status: SubagentStatus,
    /// The parent transcript shows a turn boundary after this call (a
    /// prompt, an interrupt line, an `end_turn` or a `turn_duration` line:
    /// `adapters::claude_code::activity::is_turn_boundary`), so the parent went on. Only
    /// meaningful while `status` is `Running`: such a call never got its
    /// result. `status` stays as it is for the rest of the app; only
    /// `c9watch tree` and `wait --children` read this. Not sent to the app
    /// (`skip_serializing`).
    #[serde(default, skip_serializing)]
    pub turn_ended_after: bool,
}

/// Tool names that indicate a subagent invocation.
/// Different CC versions use different names — match both.
const SUBAGENT_TOOL_NAMES: &[&str] = &["Agent", "Task"];

/// Parse a session JSONL file and extract subagent invocations.
fn extract_subagents_from_entries(
    entries: &[SessionEntry],
    parent_session_id: &str,
) -> Vec<SubagentInfo> {
    // First pass: collect tool_result IDs so we know which Agent calls are done.
    let mut completed_ids: HashMap<String, String> = HashMap::new(); // tool_use_id -> timestamp
    for entry in entries {
        if let SessionEntry::Assistant { base, message } = entry {
            for content in &message.content {
                if let MessageContent::ToolResult { tool_use_id, .. } = content {
                    completed_ids
                        .entry(tool_use_id.clone())
                        .or_insert(base.timestamp.clone());
                }
            }
        }
        // Tool results sometimes also appear inside user messages (the API
        // sends them back as user-role tool_result blocks). Those are parsed
        // into UserMessage with `is_tool_result = true`, but we lose the
        // tool_use_id mapping there. We handle that case via the raw JSON
        // pass below.
    }

    let mut subagents: Vec<SubagentInfo> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();

    for entry in entries {
        if let SessionEntry::Assistant { base, message } = entry {
            for content in &message.content {
                if let MessageContent::ToolUse { id, name, input } = content {
                    if !SUBAGENT_TOOL_NAMES.contains(&name.as_str()) {
                        continue;
                    }
                    if !seen.insert(id.clone()) {
                        continue;
                    }
                    let agent_type = input
                        .get("subagent_type")
                        .and_then(Value::as_str)
                        .unwrap_or("subagent")
                        .to_string();
                    let description = input
                        .get("description")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    let completed_at = completed_ids.get(id).cloned();
                    let status = if completed_at.is_some() {
                        SubagentStatus::Completed
                    } else {
                        SubagentStatus::Running
                    };
                    subagents.push(SubagentInfo {
                        id: id.clone(),
                        agent_type,
                        description,
                        started_at: base.timestamp.clone(),
                        completed_at,
                        parent_session_id: parent_session_id.to_string(),
                        status,
                        turn_ended_after: false,
                    });
                }
            }
        }
    }

    subagents
}

/// What the raw pass over transcript lines finds.
#[derive(Default)]
struct RawScan {
    /// tool_result blocks inside user messages, by `tool_use_id`. The typed
    /// parser collapses these into a single content string and drops the
    /// `tool_use_id`, so the raw JSON is re-scanned for the IDs.
    user_results: HashMap<String, String>,
    /// Subagent calls in these lines that a turn boundary in these lines
    /// follows (see `SubagentInfo::turn_ended_after`).
    passed_calls: HashSet<String>,
    /// Whether these lines hold a turn boundary at all.
    any_boundary: bool,
}

/// Second pass over raw JSONL lines (see [`RawScan`]); the turn boundaries
/// are read in the same pass, so they cost no extra parse.
///
/// Takes already-read lines (rather than a path) so callers that already have
/// the raw lines in hand — the full parse and the incremental cache below —
/// don't pay for a second file read of the same bytes.
fn scan_raw_lines(lines: &[String]) -> RawScan {
    let mut scan = RawScan::default();
    let mut calls_since_boundary: Vec<String> = Vec::new();
    for line in lines {
        let Ok(value) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        if super::adapters::claude_code::activity::is_turn_boundary(&value) {
            scan.any_boundary = true;
            scan.passed_calls.extend(calls_since_boundary.drain(..));
        }
        let entry_type = value.get("type").and_then(Value::as_str).unwrap_or("");
        let Some(content) = value
            .get("message")
            .and_then(|m| m.get("content"))
            .and_then(Value::as_array)
        else {
            continue;
        };
        if entry_type == "assistant" {
            for block in content {
                let name = block.get("name").and_then(Value::as_str).unwrap_or("");
                if block.get("type").and_then(Value::as_str) == Some("tool_use")
                    && SUBAGENT_TOOL_NAMES.contains(&name)
                {
                    if let Some(id) = block.get("id").and_then(Value::as_str) {
                        calls_since_boundary.push(id.to_string());
                    }
                }
            }
            continue;
        }
        if entry_type != "user" {
            continue;
        }
        let timestamp = value
            .get("timestamp")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        for block in content {
            if block.get("type").and_then(Value::as_str) == Some("tool_result") {
                if let Some(tool_use_id) = block.get("tool_use_id").and_then(Value::as_str) {
                    scan.user_results
                        .entry(tool_use_id.to_string())
                        .or_insert_with(|| timestamp.clone());
                }
            }
        }
    }
    scan
}

/// Builds subagent info from a full (or full-so-far) set of raw JSONL lines.
fn build_subagents_from_lines(session_id: &str, lines: &[String]) -> Vec<SubagentInfo> {
    let scan = scan_raw_lines(lines);
    let entries = parse_jsonl_entries(lines);
    let mut subagents = extract_subagents_from_entries(&entries, session_id);

    for sa in subagents.iter_mut() {
        sa.turn_ended_after = scan.passed_calls.contains(&sa.id);
        if sa.completed_at.is_none() {
            if let Some(ts) = scan.user_results.get(&sa.id) {
                sa.completed_at = Some(ts.clone());
                sa.status = SubagentStatus::Completed;
            }
        }
    }

    subagents
}

/// Folds newly-appended lines into an already-known subagent list: updates
/// any existing `Running` entry that just completed, and appends any brand
/// new Agent/Task invocations found in the new lines. Mirrors
/// `build_subagents_from_lines`'s completion rules, but only over the delta.
fn merge_new_subagents(
    existing: &mut Vec<SubagentInfo>,
    new_entries: &[SessionEntry],
    new_lines: &[String],
    parent_session_id: &str,
) {
    let mut newly_completed: HashMap<String, String> = HashMap::new();
    for entry in new_entries {
        if let SessionEntry::Assistant { base, message } = entry {
            for content in &message.content {
                if let MessageContent::ToolResult { tool_use_id, .. } = content {
                    newly_completed
                        .entry(tool_use_id.clone())
                        .or_insert(base.timestamp.clone());
                }
            }
        }
    }
    let scan = scan_raw_lines(new_lines);
    for (id, ts) in &scan.user_results {
        newly_completed
            .entry(id.clone())
            .or_insert_with(|| ts.clone());
    }

    for sa in existing.iter_mut() {
        // Every call already known comes before the new lines.
        if scan.any_boundary {
            sa.turn_ended_after = true;
        }
        if sa.status == SubagentStatus::Running {
            if let Some(ts) = newly_completed.get(&sa.id) {
                sa.completed_at = Some(ts.clone());
                sa.status = SubagentStatus::Completed;
            }
        }
    }

    let existing_ids: HashSet<String> = existing.iter().map(|s| s.id.clone()).collect();
    let mut seen: HashSet<String> = HashSet::new();
    for entry in new_entries {
        if let SessionEntry::Assistant { base, message } = entry {
            for content in &message.content {
                if let MessageContent::ToolUse { id, name, input } = content {
                    if !SUBAGENT_TOOL_NAMES.contains(&name.as_str()) {
                        continue;
                    }
                    if existing_ids.contains(id) || !seen.insert(id.clone()) {
                        continue;
                    }
                    let agent_type = input
                        .get("subagent_type")
                        .and_then(Value::as_str)
                        .unwrap_or("subagent")
                        .to_string();
                    let description = input
                        .get("description")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    let completed_at = newly_completed.get(id).cloned();
                    let status = if completed_at.is_some() {
                        SubagentStatus::Completed
                    } else {
                        SubagentStatus::Running
                    };
                    existing.push(SubagentInfo {
                        id: id.clone(),
                        agent_type,
                        description,
                        started_at: base.timestamp.clone(),
                        completed_at,
                        parent_session_id: parent_session_id.to_string(),
                        status,
                        turn_ended_after: scan.passed_calls.contains(id),
                    });
                }
            }
        }
    }
}

/// Returns subagent invocations for the given session JSONL path.
///
/// `session_id` is the parent session's UUID (used to populate `parent_session_id`).
pub fn active_subagents_for_path<P: AsRef<Path>>(
    session_id: &str,
    jsonl_path: P,
) -> Vec<SubagentInfo> {
    let path = jsonl_path.as_ref();
    build_from_line_batches(
        path,
        |lines| build_subagents_from_lines(session_id, lines),
        |subagents, new_lines| fold_new_subagents(subagents, new_lines, session_id),
    )
    .map(|(subagents, _offset)| subagents)
    .unwrap_or_default()
}

/// `merge_new_subagents` over raw appended lines.
fn fold_new_subagents(
    mut subagents: Vec<SubagentInfo>,
    new_lines: &[String],
    session_id: &str,
) -> Vec<SubagentInfo> {
    if !new_lines.is_empty() {
        let new_entries = parse_jsonl_entries(new_lines);
        merge_new_subagents(&mut subagents, &new_entries, new_lines, session_id);
    }
    subagents
}

/// Cached subagent state for one file: the version stamp and byte offset the
/// cache is current as of, plus the accumulated subagent list (`value`) as of
/// that offset.
type SubagentCacheEntry = IncrementalEntry<Vec<SubagentInfo>>;

/// Caches `active_subagents_for_path` results per file, so neither an
/// unchanged transcript nor the already-scanned prefix of a growing one gets
/// re-read and re-parsed on every poll. `all_subagents_by_session` walks
/// every session file under `~/.claude/projects/` on each call; without an
/// unchanged-file cache, that cost scales with a user's entire lifetime
/// history rather than active session count. And an actively-written session
/// (a real running subagent) changes on every poll by definition, so the
/// unchanged-file cache alone can't help it — incremental resumption below
/// is what keeps that case cheap too, instead of re-parsing the whole
/// transcript from byte zero every ~3.5s for as long as the session runs.
static SUBAGENT_CACHE: LazyLock<Mutex<HashMap<PathBuf, SubagentCacheEntry>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// Bound path-level cache growth. Per-file subagent vectors are still kept for
/// live sessions so append deltas can be folded cheaply; stale/non-live paths
/// are pruned after each directory walk below.
const SUBAGENT_CACHE_MAX_ENTRIES: usize = 512;

fn evict_oldest_subagent_cache_entries(cache: &mut HashMap<PathBuf, SubagentCacheEntry>) {
    while cache.len() > SUBAGENT_CACHE_MAX_ENTRIES {
        let Some(oldest_path) = cache
            .iter()
            .min_by_key(|(_, entry)| entry.last_access)
            .map(|(path, _)| path.clone())
        else {
            break;
        };
        cache.remove(&oldest_path);
    }
}

/// Same as `active_subagents_for_path`, but backed by `SUBAGENT_CACHE`.
/// Small prefixes are fully verified; large prefixes use fixed head/tail
/// guards between geometric checkpoints and a 60-second full-revalidation
/// deadline. The deadline is checked on lookup, not in the background, so a
/// large middle rewrite has a bounded consistency delay without making every
/// poll reparse the whole transcript.
fn cached_active_subagents_for_path(session_id: &str, path: &Path) -> Vec<SubagentInfo> {
    cached_active_subagents_for_path_at(session_id, path, Instant::now())
}

fn cached_active_subagents_for_path_at(
    session_id: &str,
    path: &Path,
    now: Instant,
) -> Vec<SubagentInfo> {
    let Ok(stamp) = FileVersion::read(path) else {
        if let Ok(mut cache) = SUBAGENT_CACHE.lock() {
            cache.remove(path);
        }
        return Vec::new();
    };

    let mut cache = match SUBAGENT_CACHE.lock() {
        Ok(cache) => cache,
        Err(_) => return active_subagents_for_path(session_id, path),
    };

    seed_subagent_cache_from_store(&mut cache, now);
    let before = cache.get(path).map(|entry| (entry.stamp, entry.offset));
    let Some(entry) = refresh_incremental_entry(
        cache.remove(path),
        path,
        stamp,
        now,
        |lines| build_subagents_from_lines(session_id, lines),
        |subagents, new_lines| fold_new_subagents(subagents, new_lines, session_id),
    ) else {
        return Vec::new();
    };
    if before != Some((entry.stamp, entry.offset)) {
        super::scan_store::mark_dirty();
    }
    let subagents = entry.value.clone();
    cache.insert(path.to_path_buf(), entry);
    evict_oldest_subagent_cache_entries(&mut cache);
    subagents
}

// ── Kept between CLI runs ───────────────────────────────────────────

/// Name of this cache's section in `session::scan_store`. The number is the
/// version of what a transcript's subagent list holds: bump it when that
/// changes.
pub(crate) const STORE_SECTION: &str = "claudeSubagents.v1";

/// A [`SubagentInfo`] as the store writes it: its JSON leaves
/// `turn_ended_after` out (`skip_serializing`), so it is kept beside it.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct StoredSubagent {
    info: SubagentInfo,
    turn_ended_after: bool,
}

type StoredSubagentEntries = Vec<(PathBuf, super::cache::StoredEntry<Vec<StoredSubagent>>)>;

fn stored_subagent_entries(cache: &HashMap<PathBuf, SubagentCacheEntry>) -> StoredSubagentEntries {
    let mut entries: StoredSubagentEntries = cache
        .iter()
        .filter_map(|(path, entry)| {
            let stored = entry.to_stored(|subagents| {
                subagents
                    .iter()
                    .map(|info| StoredSubagent {
                        info: info.clone(),
                        turn_ended_after: info.turn_ended_after,
                    })
                    .collect()
            })?;
            Some((path.clone(), stored))
        })
        .collect();
    entries.sort_by(|a, b| a.0.cmp(&b.0));
    entries
}

fn seed_subagent_cache(
    cache: &mut HashMap<PathBuf, SubagentCacheEntry>,
    entries: StoredSubagentEntries,
    now: Instant,
) {
    for (path, stored) in entries {
        cache.entry(path).or_insert_with(|| {
            IncrementalEntry::from_stored(
                stored,
                |subagents: Vec<StoredSubagent>| {
                    subagents
                        .into_iter()
                        .map(|stored| SubagentInfo {
                            turn_ended_after: stored.turn_ended_after,
                            ..stored.info
                        })
                        .collect()
                },
                now,
            )
        });
    }
}

/// This cache's section for the store: the entries of files that still
/// exist. `None` when the cache cannot be read.
pub(crate) fn stored_section() -> Option<serde_json::Value> {
    let cache = SUBAGENT_CACHE.lock().ok()?;
    let mut entries = stored_subagent_entries(&cache);
    drop(cache);
    entries.retain(|(path, _)| path.exists());
    serde_json::to_value(entries).ok()
}

/// Starts the cache from the stored section, once per process.
fn seed_subagent_cache_from_store(cache: &mut HashMap<PathBuf, SubagentCacheEntry>, now: Instant) {
    static SEEDED: std::sync::Once = std::sync::Once::new();
    SEEDED.call_once(|| {
        if let Some(entries) = super::scan_store::take_section(STORE_SECTION) {
            seed_subagent_cache(cache, entries, now);
        }
    });
}

/// Full transcript of a single subagent invocation — the prompt (Agent tool
/// input), the final result text, and usage stats when available.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SubagentTranscript {
    pub id: String,
    pub agent_type: String,
    pub description: String,
    pub parent_session_id: String,
    pub started_at: String,
    pub completed_at: Option<String>,
    pub status: SubagentStatus,
    /// Prompt sent to the subagent (from the Agent tool_use input).
    pub prompt: String,
    /// Final result text from the subagent, if completed. Concatenation of
    /// text blocks in the matching tool_result content array, preferring
    /// `toolUseResult.content[].text` when present.
    pub result: Option<String>,
    /// Internal agent id from `toolUseResult.agentId` (CC sub-agent handle).
    pub agent_id: Option<String>,
    pub total_tokens: Option<u64>,
    pub tool_uses: Option<u64>,
    pub duration_ms: Option<u64>,
}

/// Extract the prompt + result for a specific Agent tool_use id in a JSONL.
fn extract_transcript_from_file<P: AsRef<Path>>(
    path: P,
    parent_session_id: &str,
    subagent_id: &str,
) -> Option<SubagentTranscript> {
    use std::io::{BufRead, BufReader};

    // Read all raw lines once so we can do two passes without reopening.
    let file = fs::File::open(path.as_ref()).ok()?;
    let reader = BufReader::new(file);
    let lines: Vec<String> = reader.lines().map_while(Result::ok).collect();

    let mut agent_type = String::new();
    let mut description = String::new();
    let mut prompt = String::new();
    let mut started_at = String::new();
    let mut found_tool_use = false;

    // "Immediate" result from the tool_result block / toolUseResult sibling —
    // for async Agent/Task launches this is just a launch stub, but for
    // synchronous tool calls this is the final result.
    let mut immediate_result_text: Option<String> = None;
    let mut immediate_completed_at: Option<String> = None;
    let mut agent_id: Option<String> = None;
    let mut total_tokens: Option<u64> = None;
    let mut tool_uses: Option<u64> = None;
    let mut duration_ms: Option<u64> = None;

    // ── Pass 1: locate tool_use + immediate tool_result for this subagent_id.
    for line in &lines {
        if line.trim().is_empty() || !line.contains(subagent_id) {
            continue;
        }
        let Ok(value) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        let entry_type = value.get("type").and_then(Value::as_str).unwrap_or("");
        let timestamp = value
            .get("timestamp")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let content = value
            .get("message")
            .and_then(|m| m.get("content"))
            .and_then(Value::as_array);

        if entry_type == "assistant" {
            if let Some(blocks) = content {
                for block in blocks {
                    if block.get("type").and_then(Value::as_str) != Some("tool_use") {
                        continue;
                    }
                    if block.get("id").and_then(Value::as_str) != Some(subagent_id) {
                        continue;
                    }
                    let name = block.get("name").and_then(Value::as_str).unwrap_or("");
                    if !SUBAGENT_TOOL_NAMES.contains(&name) {
                        continue;
                    }
                    let input = block.get("input").cloned().unwrap_or(Value::Null);
                    agent_type = input
                        .get("subagent_type")
                        .and_then(Value::as_str)
                        .unwrap_or("subagent")
                        .to_string();
                    description = input
                        .get("description")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    prompt = input
                        .get("prompt")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    started_at = timestamp.clone();
                    found_tool_use = true;
                }
            }
        }

        let is_result_here = content
            .map(|blocks| {
                blocks.iter().any(|b| {
                    b.get("type").and_then(Value::as_str) == Some("tool_result")
                        && b.get("tool_use_id").and_then(Value::as_str) == Some(subagent_id)
                })
            })
            .unwrap_or(false);

        if is_result_here {
            immediate_completed_at = Some(timestamp.clone());

            let mut is_async_launch = false;
            if let Some(tur) = value.get("toolUseResult") {
                if tur.get("isAsync").and_then(Value::as_bool) == Some(true)
                    || tur.get("status").and_then(Value::as_str) == Some("async_launched")
                {
                    is_async_launch = true;
                }
                if let Some(a) = tur.get("agentId").and_then(Value::as_str) {
                    agent_id = Some(a.to_string());
                }
                if let Some(n) = tur.get("totalTokens").and_then(Value::as_u64) {
                    total_tokens = Some(n);
                }
                if let Some(n) = tur.get("totalToolUseCount").and_then(Value::as_u64) {
                    tool_uses = Some(n);
                }
                if let Some(n) = tur.get("totalDurationMs").and_then(Value::as_u64) {
                    duration_ms = Some(n);
                }
                if let Some(blocks) = tur.get("content").and_then(Value::as_array) {
                    let text = collect_text_blocks(blocks);
                    if !text.is_empty() {
                        immediate_result_text = Some(text);
                    }
                }
            }
            // For async launches, the immediate "completed_at" is just the
            // launch moment — don't treat it as the true completion.
            if is_async_launch {
                immediate_completed_at = None;
            }

            if immediate_result_text.is_none() {
                if let Some(blocks) = content {
                    for b in blocks {
                        if b.get("type").and_then(Value::as_str) != Some("tool_result")
                            || b.get("tool_use_id").and_then(Value::as_str) != Some(subagent_id)
                        {
                            continue;
                        }
                        let inner = b.get("content");
                        if let Some(arr) = inner.and_then(Value::as_array) {
                            let text = collect_text_blocks(arr);
                            if !text.is_empty() {
                                immediate_result_text = Some(text);
                            }
                        } else if let Some(s) = inner.and_then(Value::as_str) {
                            immediate_result_text = Some(s.to_string());
                        }
                    }
                }
            }
        }
    }

    if !found_tool_use {
        return None;
    }

    // If the immediate result looks like an async-launch stub, it will embed
    // the real agentId. Parse it so we can find the real final report later.
    if agent_id.is_none() {
        if let Some(text) = immediate_result_text.as_deref() {
            if let Some(parsed) = parse_agent_id_from_stub(text) {
                agent_id = Some(parsed);
            }
        }
    }

    // ── Pass 2: if we have an agent_id, look for the latest async result.
    // Async final reports arrive either as `queue-operation` events whose
    // `content` is a `<task-notification>` XML-ish block, or (less commonly)
    // as plain user-role messages containing the same block. Prefer
    // queue-operation events — they carry `<usage>` stats too.
    let mut async_result: Option<(String, String)> = None; // (timestamp, text)
    if let Some(aid) = agent_id.as_deref() {
        for line in &lines {
            if line.trim().is_empty() || !line.contains(aid) {
                continue;
            }
            let Ok(value) = serde_json::from_str::<Value>(line) else {
                continue;
            };
            let entry_type = value.get("type").and_then(Value::as_str).unwrap_or("");
            let timestamp = value
                .get("timestamp")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();

            // 2a. queue-operation events: content is a string containing
            //     `<task-notification>…</task-notification>`.
            if entry_type == "queue-operation" {
                let Some(content_str) = value.get("content").and_then(Value::as_str) else {
                    continue;
                };
                if !content_str.contains("<task-notification>") {
                    continue;
                }
                let matches_id = extract_tag(content_str, "task-id")
                    .map(|v| v == aid)
                    .unwrap_or(false)
                    || extract_tag(content_str, "tool-use-id")
                        .map(|v| v == subagent_id)
                        .unwrap_or(false);
                if !matches_id {
                    continue;
                }
                let result_body = extract_tag(content_str, "result").unwrap_or_default();
                if result_body.is_empty() {
                    continue;
                }
                // Populate stats from `<usage>` block.
                if let Some(usage) = extract_tag(content_str, "usage") {
                    let (tt, tu, dm) = extract_usage_stats(&usage);
                    if tt.is_some() {
                        total_tokens = tt;
                    }
                    if tu.is_some() {
                        tool_uses = tu;
                    }
                    if dm.is_some() {
                        duration_ms = dm;
                    }
                }
                async_result = match async_result {
                    Some((prev_ts, prev_text)) if prev_ts > timestamp => Some((prev_ts, prev_text)),
                    _ => Some((timestamp.clone(), result_body)),
                };
                continue;
            }

            // 2b. user-role messages that embed the notification text.
            if entry_type != "user" {
                continue;
            }
            let content = value.get("message").and_then(|m| m.get("content"));
            // Skip the launch tool_result itself.
            let is_launch_stub = content
                .and_then(Value::as_array)
                .map(|blocks| {
                    blocks.iter().any(|b| {
                        b.get("type").and_then(Value::as_str) == Some("tool_result")
                            && b.get("tool_use_id").and_then(Value::as_str) == Some(subagent_id)
                    })
                })
                .unwrap_or(false);
            if is_launch_stub {
                continue;
            }
            let text = extract_user_message_text(content);
            if text.is_empty() || !text.contains(aid) {
                continue;
            }

            // If the text contains a task-notification block, extract the
            // `<result>` body + usage stats. Otherwise fall back to the raw text.
            let (result_text, usage_from_tag) = if text.contains("<task-notification>") {
                let body = extract_tag(&text, "result").unwrap_or_else(|| text.clone());
                let usage = extract_tag(&text, "usage");
                (body, usage)
            } else {
                (text, None)
            };
            if let Some(usage) = usage_from_tag {
                let (tt, tu, dm) = extract_usage_stats(&usage);
                if tt.is_some() {
                    total_tokens = tt;
                }
                if tu.is_some() {
                    tool_uses = tu;
                }
                if dm.is_some() {
                    duration_ms = dm;
                }
            }
            async_result = match async_result {
                Some((prev_ts, prev_text)) if prev_ts > timestamp => Some((prev_ts, prev_text)),
                _ => Some((timestamp.clone(), result_text)),
            };
        }
    }

    let (result_text, completed_at) = match async_result {
        Some((ts, text)) => (Some(text), Some(ts)),
        None => (immediate_result_text, immediate_completed_at),
    };

    let status = if completed_at.is_some() {
        SubagentStatus::Completed
    } else {
        SubagentStatus::Running
    };

    Some(SubagentTranscript {
        id: subagent_id.to_string(),
        agent_type,
        description,
        parent_session_id: parent_session_id.to_string(),
        started_at,
        completed_at,
        status,
        prompt,
        result: result_text,
        agent_id,
        total_tokens,
        tool_uses,
        duration_ms,
    })
}

/// Parse `agentId: <hex>` out of an async-launch stub tool_result body.
/// Accepts the common forms: `agentId: abc123`, `agent_id: abc123`,
/// `"agentId":"abc123"`. Returns the first hex-ish run after the key.
fn parse_agent_id_from_stub(text: &str) -> Option<String> {
    const KEYS: &[&str] = &["agentId", "agent_id"];
    for key in KEYS {
        let mut search_from = 0usize;
        while let Some(rel) = text[search_from..].find(key) {
            let idx = search_from + rel + key.len();
            // Advance past any quote/colon/space/equals chars.
            let rest = text[idx..].trim_start_matches([':', '=', ' ', '\t', '"', '\'']);
            let candidate: String = rest
                .chars()
                .take_while(|c| c.is_ascii_hexdigit() || *c == '-' || *c == '_')
                .collect();
            // Minimum 6 chars of hex-like id to reduce false positives.
            if candidate.chars().filter(|c| c.is_ascii_hexdigit()).count() >= 6 {
                return Some(candidate);
            }
            search_from = idx;
        }
    }
    None
}

/// Concatenate user-message text content. Handles both plain string form
/// (`content: "..."`) and structured block form (`content: [{type:text, text:"..."}]`).
fn extract_user_message_text(content: Option<&Value>) -> String {
    let Some(content) = content else {
        return String::new();
    };
    if let Some(s) = content.as_str() {
        return s.to_string();
    }
    if let Some(blocks) = content.as_array() {
        let mut out = String::new();
        for b in blocks {
            // Skip tool_result blocks — those are handled separately.
            if b.get("type").and_then(Value::as_str) == Some("tool_result") {
                continue;
            }
            if let Some(t) = b.get("text").and_then(Value::as_str) {
                if !out.is_empty() {
                    out.push_str("\n\n");
                }
                out.push_str(t);
            }
        }
        return out;
    }
    String::new()
}

/// Extract the inner body of the first `<tag>…</tag>` found in `haystack`.
/// Non-greedy: stops at the first matching close tag. Returns `None` if the
/// tag is not present or unclosed.
pub(crate) fn extract_tag(haystack: &str, tag: &str) -> Option<String> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let start = haystack.find(&open)? + open.len();
    let rest = &haystack[start..];
    let end = rest.find(&close)?;
    Some(rest[..end].to_string())
}

fn collect_text_blocks(blocks: &[Value]) -> String {
    let mut out = String::new();
    for b in blocks {
        if b.get("type").and_then(Value::as_str) == Some("text") {
            if let Some(t) = b.get("text").and_then(Value::as_str) {
                if !out.is_empty() {
                    out.push_str("\n\n");
                }
                out.push_str(t);
            }
        }
    }
    out
}

fn extract_usage_stats(usage_str: &str) -> (Option<u64>, Option<u64>, Option<u64>) {
    let total_tokens = extract_tag(usage_str, "total_tokens").and_then(|s| s.parse::<u64>().ok());
    let tool_uses = extract_tag(usage_str, "tool_uses").and_then(|s| s.parse::<u64>().ok());
    let duration_ms = extract_tag(usage_str, "duration_ms").and_then(|s| s.parse::<u64>().ok());
    (total_tokens, tool_uses, duration_ms)
}

/// Locate a parent session's JSONL under `~/.claude/projects/*/` and extract
/// the transcript for the named subagent tool_use id.
pub fn get_subagent_transcript(
    parent_session_id: &str,
    subagent_id: &str,
) -> Option<SubagentTranscript> {
    let home = dirs::home_dir()?;
    let projects_dir = home.join(".claude").join("projects");
    let project_iter = fs::read_dir(&projects_dir).ok()?;
    for project_entry in project_iter.flatten() {
        let project_path = project_entry.path();
        if !project_path.is_dir() {
            continue;
        }
        let Ok(file_iter) = fs::read_dir(&project_path) else {
            continue;
        };
        for file_entry in file_iter.flatten() {
            let path = file_entry.path();
            if path.extension().and_then(|s| s.to_str()) != Some("jsonl") {
                continue;
            }
            let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            if stem != parent_session_id {
                continue;
            }
            // A subagent launched inside another tool call (a REPL call) has
            // no Agent/Task call in the parent transcript: `tree` lists it
            // from its meta file (`nested_subagents`), so read it there too.
            return extract_transcript_from_file(&path, parent_session_id, subagent_id).or_else(
                || {
                    nested_subagent_transcript(
                        &project_path.join(parent_session_id).join("subagents"),
                        parent_session_id,
                        subagent_id,
                    )
                },
            );
        }
    }
    None
}

/// A subagent's `subagents/agent-<id>.meta.json`, as Claude Code writes
/// it next to `agent-<id>.jsonl` (seen in 2.1.337). Only the fields read.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct AgentMeta {
    agent_type: Option<String>,
    description: Option<String>,
    /// The id the subagent was launched under: `toolu_…` for an Agent/Task
    /// call, `repl_…` for one started inside a REPL call.
    tool_use_id: Option<String>,
    /// The parent transcript's tool call the launch happened in (the REPL
    /// call), when it is not `tool_use_id` itself.
    enclosing_tool_use_id: Option<String>,
    /// The subagent that started this one, when it was not the main agent.
    parent_agent_id: Option<String>,
    finished: Option<bool>,
}

/// How a subagent was started, from the meta file beside its transcript.
pub(crate) struct SubagentStart(AgentMeta);

impl SubagentStart {
    pub fn read(transcript: &Path) -> Option<Self> {
        let text = fs::read_to_string(transcript.with_extension("meta.json")).ok()?;
        serde_json::from_str(&text).ok().map(Self)
    }

    /// What it was asked to do, else its type.
    pub fn label(&self) -> Option<String> {
        let texts = [&self.0.description, &self.0.agent_type];
        let label = texts.into_iter().flatten().find(|t| !t.trim().is_empty());
        label.cloned()
    }

    /// The one of `calls` that started it, or that started the subagent it
    /// belongs to. `others`: the subagents of the session, by agent id.
    pub fn call_in(
        &self,
        calls: &HashSet<&str>,
        others: &HashMap<String, SubagentStart>,
    ) -> Option<String> {
        let mut meta = &self.0;
        // Not more steps than there are subagents: no way around in a ring.
        for _ in 0..=others.len() {
            let ids = [&meta.tool_use_id, &meta.enclosing_tool_use_id];
            let mut ids = ids.into_iter().flatten();
            if let Some(id) = ids.find(|id| calls.contains(id.as_str())) {
                return Some(id.clone());
            }
            meta = &others.get(meta.parent_agent_id.as_deref()?)?.0;
        }
        None
    }
}

/// The transcript of the nested subagent (see [`nested_subagents`]) whose
/// meta file has `toolUseId` `subagent_id`: the prompt is the text of the
/// first user record of `agent-<id>.jsonl`, the result the text of its
/// last assistant record once the meta file says `finished`. Totals are
/// not recorded for these.
pub(crate) fn nested_subagent_transcript(
    subagents_dir: &Path,
    parent_session_id: &str,
    subagent_id: &str,
) -> Option<SubagentTranscript> {
    let entries = fs::read_dir(subagents_dir).ok()?;
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(agent_id) = name
            .to_str()
            .and_then(|n| n.strip_prefix("agent-"))
            .and_then(|n| n.strip_suffix(".meta.json"))
        else {
            continue;
        };
        let Some(meta) = fs::read_to_string(entry.path())
            .ok()
            .and_then(|text| serde_json::from_str::<AgentMeta>(&text).ok())
        else {
            continue;
        };
        if meta.tool_use_id.as_deref() != Some(subagent_id) {
            continue;
        }
        let transcript = subagents_dir.join(format!("agent-{agent_id}.jsonl"));
        let records: Vec<Value> = fs::read_to_string(&transcript)
            .ok()?
            .lines()
            .filter_map(|line| serde_json::from_str(line).ok())
            .collect();
        let text_of = |record: &Value| -> String {
            match &record["message"]["content"] {
                Value::String(text) => text.clone(),
                Value::Array(blocks) => blocks
                    .iter()
                    .filter(|b| b["type"] == "text")
                    .filter_map(|b| b["text"].as_str())
                    .collect::<Vec<_>>()
                    .join("\n"),
                _ => String::new(),
            }
        };
        let prompt = records
            .iter()
            .find(|r| r["type"] == "user")
            .map(text_of)
            .unwrap_or_default();
        let finished = meta.finished == Some(true);
        let result = finished
            .then(|| {
                records
                    .iter()
                    .rev()
                    .filter(|r| r["type"] == "assistant")
                    .map(text_of)
                    .find(|text| !text.is_empty())
            })
            .flatten();
        let started_at = first_timestamp(&transcript).unwrap_or_default();
        let completed_at = finished
            .then(|| last_timestamp(&transcript).or_else(|| Some(started_at.clone())))
            .flatten();
        return Some(SubagentTranscript {
            id: subagent_id.to_string(),
            agent_type: meta
                .agent_type
                .filter(|t| !t.is_empty())
                .unwrap_or_else(|| "subagent".to_string()),
            description: meta.description.unwrap_or_default(),
            parent_session_id: parent_session_id.to_string(),
            started_at,
            completed_at,
            status: if finished {
                SubagentStatus::Completed
            } else {
                SubagentStatus::Running
            },
            prompt,
            result,
            agent_id: Some(agent_id.to_string()),
            total_tokens: None,
            tool_uses: None,
            duration_ms: None,
        });
    }
    None
}

/// An unfinished nested subagent whose transcript was not written for this
/// long is not listed: it was stopped without its meta file being updated.
const NESTED_UNFINISHED_STALE_SECONDS: u64 = 600;

/// Subagents of `parent_session_id` that no Agent/Task call in the parent
/// transcript shows: those launched inside another tool call, such as a
/// REPL call (Mac acceptance, 2026-12-05: the subagent files existed, but
/// `tree` and `activity` found none). Read from `subagents_dir`'s
/// `agent-<id>.meta.json` files; a meta file whose `toolUseId` or
/// `enclosingToolUseId` is in `known` (the calls already found) is left
/// out, so an ordinary Agent call is never listed twice. The start is the
/// first record of `agent-<id>.jsonl`, the end its last record once the
/// meta file says `finished`. `id` is the `toolUseId`.
///
/// `skip_finished_before`: a finished subagent whose transcript was last
/// written before then is not read at all (the poll's retention window).
pub(crate) fn nested_subagents(
    subagents_dir: &Path,
    parent_session_id: &str,
    known: &HashSet<String>,
    skip_finished_before: Option<std::time::SystemTime>,
) -> Vec<SubagentInfo> {
    let Ok(entries) = fs::read_dir(subagents_dir) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(agent_id) = name
            .to_str()
            .and_then(|n| n.strip_prefix("agent-"))
            .and_then(|n| n.strip_suffix(".meta.json"))
        else {
            continue;
        };
        let Ok(text) = fs::read_to_string(entry.path()) else {
            continue;
        };
        let Ok(meta) = serde_json::from_str::<AgentMeta>(&text) else {
            continue;
        };
        let Some(id) = meta.tool_use_id.filter(|id| !id.is_empty()) else {
            continue;
        };
        if known.contains(&id)
            || meta
                .enclosing_tool_use_id
                .as_ref()
                .is_some_and(|enclosing| known.contains(enclosing))
        {
            continue;
        }
        let transcript = subagents_dir.join(format!("agent-{agent_id}.jsonl"));
        let modified = fs::metadata(&transcript).and_then(|m| m.modified()).ok();
        let finished = meta.finished == Some(true);
        let stale = |before: std::time::SystemTime| modified.is_none_or(|m| m < before);
        if finished && skip_finished_before.is_some_and(stale) {
            continue;
        }
        if !finished {
            let cutoff = std::time::SystemTime::now()
                - std::time::Duration::from_secs(NESTED_UNFINISHED_STALE_SECONDS);
            if stale(cutoff) {
                continue;
            }
        }
        let Some(started_at) = first_timestamp(&transcript) else {
            continue;
        };
        let completed_at = if finished {
            last_timestamp(&transcript).or_else(|| Some(started_at.clone()))
        } else {
            None
        };
        out.push(SubagentInfo {
            id,
            agent_type: meta
                .agent_type
                .filter(|t| !t.is_empty())
                .unwrap_or_else(|| "subagent".to_string()),
            description: meta.description.unwrap_or_default(),
            started_at,
            status: if finished {
                SubagentStatus::Completed
            } else {
                SubagentStatus::Running
            },
            completed_at,
            parent_session_id: parent_session_id.to_string(),
            turn_ended_after: false,
        });
    }
    out.sort_by(|a, b| a.started_at.cmp(&b.started_at).then(a.id.cmp(&b.id)));
    out
}

fn record_timestamp(line: &str) -> Option<String> {
    serde_json::from_str::<Value>(line)
        .ok()?
        .get("timestamp")?
        .as_str()
        .filter(|t| !t.is_empty())
        .map(str::to_string)
}

/// The timestamp of the first record of `path` that has one (the first 20
/// lines are looked at).
fn first_timestamp(path: &Path) -> Option<String> {
    use std::io::{BufRead, BufReader};
    let file = crate::session::cache::open_regular(path).ok()?;
    BufReader::new(file)
        .lines()
        .take(20)
        .map_while(Result::ok)
        .find_map(|line| record_timestamp(&line))
}

/// The timestamp of the last record of `path` that has one, read from the
/// file's last 64 KiB.
fn last_timestamp(path: &Path) -> Option<String> {
    use std::io::{Read, Seek, SeekFrom};
    const TAIL: u64 = 64 * 1024;
    let mut file = crate::session::cache::open_regular(path).ok()?;
    let len = file.metadata().ok()?.len();
    file.seek(SeekFrom::Start(len.saturating_sub(TAIL))).ok()?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).ok()?;
    String::from_utf8_lossy(&bytes)
        .lines()
        .rev()
        .find_map(record_timestamp)
}

/// How long a completed subagent stays relevant after finishing. Mirrors the
/// frontend's own `COMPLETED_RETENTION_MS` (`src/lib/stores/subagents.ts`),
/// which discards anything older on receipt anyway — filtering here means
/// the backend doesn't build and JSON-serialize an entry, over IPC, on every
/// poll, for every subagent a session has EVER run. A session can easily
/// carry decades of history-old completed subagents that are otherwise never
/// dropped from `all_subagents_by_session`'s output.
const COMPLETED_RETENTION_SECONDS: i64 = 60;

/// True for a running subagent, or one that completed within the retention
/// window. An unparseable `completed_at` is treated as expired (not
/// relevant), matching both `status.rs`'s `is_entry_recent` convention and
/// the frontend's actual behavior (`new Date(bad).getTime()` is `NaN`, and
/// any comparison against `NaN` is `false`).
fn is_relevant(sa: &SubagentInfo, now: DateTime<Utc>) -> bool {
    match sa.status {
        SubagentStatus::Running => true,
        SubagentStatus::Completed => match sa.completed_at.as_deref() {
            Some(ts) => match DateTime::parse_from_rfc3339(ts) {
                Ok(completed) => {
                    now.signed_duration_since(completed.with_timezone(&Utc))
                        .num_seconds()
                        < COMPLETED_RETENTION_SECONDS
                }
                Err(_) => false,
            },
            None => false,
        },
    }
}

/// True if this path's last-cached subagent snapshot still has an entry worth
/// checking when the parent is not currently live. Running entries are only
/// retained while their parent is live; otherwise a crashed/stopped parent
/// could remain visible forever just because its last transcript row lacked a
/// completion result. Recently completed entries remain eligible for the
/// frontend retention window after the parent disappears.
fn cache_has_relevant_entry(path: &Path, now: DateTime<Utc>, parent_is_live: bool) -> bool {
    let Ok(cache) = SUBAGENT_CACHE.lock() else {
        return false;
    };
    cache.get(path).is_some_and(|entry| {
        entry.value.iter().any(|sa| {
            is_relevant(sa, now) && (parent_is_live || sa.status == SubagentStatus::Completed)
        })
    })
}

/// Remove cache entries that can no longer affect the next response. A live
/// parent keeps its snapshot so a future append can be read incrementally;
/// non-live parents keep only recently completed rows for the explicit UI
/// retention window. Missing paths are removed as well. This is a bounded
/// retention policy, not a correctness shortcut for file invalidation.
fn prune_subagent_cache(
    cache: &mut HashMap<PathBuf, SubagentCacheEntry>,
    seen_paths: &HashSet<PathBuf>,
    live_session_ids: &HashSet<String>,
    now: DateTime<Utc>,
) {
    cache.retain(|path, entry| {
        if !seen_paths.contains(path) {
            return false;
        }
        let parent_is_live = path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .is_some_and(|stem| live_session_ids.contains(stem));
        parent_is_live
            || entry
                .value
                .iter()
                .any(|sa| sa.status == SubagentStatus::Completed && is_relevant(sa, now))
    });
    evict_oldest_subagent_cache_entries(cache);
}

/// Build a map of provider-scoped parent identity -> subagents for all Claude
/// sessions found under `~/.claude/projects/`. Caller filters/joins as needed.
///
/// `live_session_ids` is the caller's already-known set of currently-live
/// Claude Code session ids (the frontend has this on hand from its own
/// `sessions` store on every call, since a subagent refresh is triggered by
/// that store changing) — used only to decide which files are worth a
/// stat/cache-lookup at all. Deriving this set independently in here would
/// mean spawning a second `claude agents --json` per poll on top of the one
/// the main session-polling loop already does.
///
/// Only running subagents, and completed ones still within the retention
/// window, are included — see `is_relevant`.
pub fn all_subagents_by_session(
    live_session_ids: &HashSet<String>,
) -> HashMap<String, Vec<SubagentInfo>> {
    let mut out: HashMap<String, Vec<SubagentInfo>> = HashMap::new();
    let Some(home) = dirs::home_dir() else {
        return out;
    };
    let projects_dir = home.join(".claude").join("projects");
    let Ok(project_iter) = fs::read_dir(&projects_dir) else {
        return out;
    };
    let now = Utc::now();
    let mut seen_paths = HashSet::new();
    for project_entry in project_iter.flatten() {
        let project_path = project_entry.path();
        if !project_path.is_dir() {
            continue;
        }
        let Ok(file_iter) = fs::read_dir(&project_path) else {
            continue;
        };
        for file_entry in file_iter.flatten() {
            let path = file_entry.path();
            if path.extension().and_then(|s| s.to_str()) != Some("jsonl") {
                continue;
            }
            seen_paths.insert(path.clone());
            let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
                continue;
            };

            // Skip the stat/cache-lookup entirely for a session that's
            // neither currently live nor already known to have something
            // relevant — this is what keeps the cost of this function
            // bounded by active session count instead of a user's entire
            // lifetime history of session files.
            let parent_is_live = live_session_ids.contains(stem);
            if !parent_is_live && !cache_has_relevant_entry(&path, now, false) {
                continue;
            }

            let mut subs = cached_active_subagents_for_path(stem, &path);
            if parent_is_live {
                let known: HashSet<String> = subs.iter().map(|sa| sa.id.clone()).collect();
                let retention = std::time::SystemTime::now()
                    - std::time::Duration::from_secs(COMPLETED_RETENTION_SECONDS as u64 + 5);
                subs.extend(nested_subagents(
                    &project_path.join(stem).join("subagents"),
                    stem,
                    &known,
                    Some(retention),
                ));
            }
            let subs: Vec<SubagentInfo> =
                subs.into_iter().filter(|sa| is_relevant(sa, now)).collect();
            if !subs.is_empty() {
                out.insert(format!("claudeCode:{stem}"), subs);
            }
        }
    }
    if let Ok(mut cache) = SUBAGENT_CACHE.lock() {
        prune_subagent_cache(&mut cache, &seen_paths, live_session_ids, now);
    }
    out
}

/// Synthetic subagent files for tests: made up, shaped as Claude Code
/// 2.1.337 writes them (`agent-<id>.meta.json` next to `agent-<id>.jsonl`).
#[cfg(test)]
pub(crate) mod nested_test_support {
    use std::path::Path;

    pub(crate) fn write_agent(
        subagents_dir: &Path,
        agent_id: &str,
        tool_use_id: &str,
        enclosing: Option<&str>,
        finished: Option<bool>,
        timestamps: &[&str],
    ) {
        std::fs::create_dir_all(subagents_dir).unwrap();
        let mut meta = serde_json::json!({
            "agentType": "scout",
            "isBuiltIn": false,
            "description": "synthetic helper",
            "toolUseId": tool_use_id,
            "spawnDepth": 1,
            "requestShape": "background",
        });
        if let Some(enclosing) = enclosing {
            meta["enclosingToolUseId"] = enclosing.into();
        }
        if let Some(finished) = finished {
            meta["finished"] = finished.into();
        }
        std::fs::write(
            subagents_dir.join(format!("agent-{agent_id}.meta.json")),
            meta.to_string(),
        )
        .unwrap();
        let lines: Vec<String> = timestamps
            .iter()
            .map(|ts| {
                serde_json::json!({
                    "type": "user", "agentId": agent_id, "isSidechain": true,
                    "parentUuid": null, "sessionId": "parent", "timestamp": ts,
                    "message": {"role": "user", "content": "synthetic"},
                })
                .to_string()
            })
            .collect();
        std::fs::write(
            subagents_dir.join(format!("agent-{agent_id}.jsonl")),
            lines.join("\n") + "\n",
        )
        .unwrap();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::time::Duration;
    use tempfile::NamedTempFile;

    fn write_jsonl(lines: &[&str]) -> NamedTempFile {
        let mut f = NamedTempFile::new().unwrap();
        for line in lines {
            writeln!(f, "{}", line).unwrap();
        }
        f
    }

    #[test]
    fn detects_running_subagent() {
        let line = r#"{"type":"assistant","uuid":"u1","timestamp":"2026-01-01T00:00:00Z","sessionId":"s1","message":{"id":"m1","role":"assistant","model":"claude","content":[{"type":"tool_use","id":"toolu_running","name":"Agent","input":{"subagent_type":"general-purpose","description":"do thing","prompt":"..."}}],"stop_reason":null,"stop_sequence":null}}"#;
        let f = write_jsonl(&[line]);
        let subs = active_subagents_for_path("s1", f.path());
        assert_eq!(subs.len(), 1);
        assert_eq!(subs[0].status, SubagentStatus::Running);
        assert_eq!(subs[0].agent_type, "general-purpose");
        assert_eq!(subs[0].description, "do thing");
        assert_eq!(subs[0].id, "toolu_running");
        assert_eq!(subs[0].parent_session_id, "s1");
        assert!(subs[0].completed_at.is_none());
    }

    #[test]
    fn detects_completed_subagent_via_user_tool_result() {
        // tool_use in assistant turn, then tool_result in user turn (the
        // standard CC pattern).
        let assistant = r#"{"type":"assistant","uuid":"u1","timestamp":"2026-01-01T00:00:00Z","sessionId":"s1","message":{"id":"m1","role":"assistant","model":"claude","content":[{"type":"tool_use","id":"toolu_done","name":"Agent","input":{"subagent_type":"Explore","description":"explore"}}],"stop_reason":null,"stop_sequence":null}}"#;
        let user = r#"{"type":"user","uuid":"u2","timestamp":"2026-01-01T00:01:00Z","sessionId":"s1","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"toolu_done","content":"all done"}]}}"#;
        let f = write_jsonl(&[assistant, user]);
        let subs = active_subagents_for_path("s1", f.path());
        assert_eq!(subs.len(), 1);
        assert_eq!(subs[0].status, SubagentStatus::Completed);
        assert_eq!(
            subs[0].completed_at.as_deref(),
            Some("2026-01-01T00:01:00Z")
        );
    }

    #[test]
    fn matches_task_tool_name_too() {
        // Some CC versions use "Task" instead of "Agent".
        let line = r#"{"type":"assistant","uuid":"u1","timestamp":"2026-01-01T00:00:00Z","sessionId":"s1","message":{"id":"m1","role":"assistant","model":"claude","content":[{"type":"tool_use","id":"toolu_task","name":"Task","input":{"subagent_type":"Explore","description":"task variant"}}],"stop_reason":null,"stop_sequence":null}}"#;
        let f = write_jsonl(&[line]);
        let subs = active_subagents_for_path("s1", f.path());
        assert_eq!(subs.len(), 1);
        assert_eq!(subs[0].agent_type, "Explore");
    }

    #[test]
    fn completion_in_a_later_read_batch_still_counts() {
        // Start and result sit more than one read batch apart, so the cold
        // read sees them in different batches.
        let start = r#"{"type":"assistant","uuid":"u1","timestamp":"2026-01-01T00:00:00Z","sessionId":"s1","message":{"id":"m1","role":"assistant","model":"claude","content":[{"type":"tool_use","id":"toolu_far","name":"Agent","input":{"subagent_type":"Explore","description":"far"}}],"stop_reason":null,"stop_sequence":null}}"#;
        let done = r#"{"type":"user","uuid":"u2","timestamp":"2026-01-01T00:09:00Z","sessionId":"s1","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"toolu_far","content":"ok"}]}}"#;
        let pad = format!(r#"{{"type":"system","pad":"{}"}}"#, "x".repeat(4096));
        let pads = crate::session::cache::LINE_BATCH_BYTES / pad.len() + 1;
        let mut lines = vec![start];
        lines.extend(std::iter::repeat_n(pad.as_str(), pads));
        lines.push(done);
        let f = write_jsonl(&lines);

        let subs = active_subagents_for_path("s1", f.path());

        assert_eq!(subs.len(), 1);
        assert_eq!(subs[0].status, SubagentStatus::Completed);
        assert_eq!(
            subs[0].completed_at.as_deref(),
            Some("2026-01-01T00:09:00Z")
        );
    }

    #[test]
    fn ignores_non_subagent_tool_uses() {
        let line = r#"{"type":"assistant","uuid":"u1","timestamp":"2026-01-01T00:00:00Z","sessionId":"s1","message":{"id":"m1","role":"assistant","model":"claude","content":[{"type":"tool_use","id":"toolu_bash","name":"Bash","input":{"command":"ls"}}],"stop_reason":null,"stop_sequence":null}}"#;
        let f = write_jsonl(&[line]);
        let subs = active_subagents_for_path("s1", f.path());
        assert!(subs.is_empty());
    }

    #[test]
    fn handles_multiple_concurrent_subagents() {
        let line = r#"{"type":"assistant","uuid":"u1","timestamp":"2026-01-01T00:00:00Z","sessionId":"s1","message":{"id":"m1","role":"assistant","model":"claude","content":[{"type":"tool_use","id":"a1","name":"Agent","input":{"subagent_type":"x","description":"one"}},{"type":"tool_use","id":"a2","name":"Agent","input":{"subagent_type":"y","description":"two"}}],"stop_reason":null,"stop_sequence":null}}"#;
        let user = r#"{"type":"user","uuid":"u2","timestamp":"2026-01-01T00:01:00Z","sessionId":"s1","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"a1","content":"done"}]}}"#;
        let f = write_jsonl(&[line, user]);
        let subs = active_subagents_for_path("s1", f.path());
        assert_eq!(subs.len(), 2);
        let by_id: HashMap<&str, &SubagentInfo> = subs.iter().map(|s| (s.id.as_str(), s)).collect();
        assert_eq!(by_id["a1"].status, SubagentStatus::Completed);
        assert_eq!(by_id["a2"].status, SubagentStatus::Running);
    }

    /// Synthetic lines for the turn-boundary tests.
    const CALL_OLD: &str = r#"{"type":"assistant","uuid":"u1","timestamp":"2026-01-01T00:00:01Z","sessionId":"s1","message":{"id":"m1","role":"assistant","model":"claude","content":[{"type":"tool_use","id":"toolu_old","name":"Agent","input":{"subagent_type":"Explore","description":"dangling"}}],"stop_reason":"tool_use","stop_sequence":null}}"#;
    const NEXT_PROMPT: &str = r#"{"type":"user","uuid":"u2","timestamp":"2026-01-01T01:00:00Z","sessionId":"s1","message":{"role":"user","content":"next prompt"}}"#;
    const END_TURN: &str = r#"{"type":"assistant","uuid":"u3","timestamp":"2026-01-01T01:00:01Z","sessionId":"s1","message":{"id":"m2","role":"assistant","model":"claude","content":[{"type":"text","text":"done"}],"stop_reason":"end_turn","stop_sequence":null}}"#;
    const CALL_NEW: &str = r#"{"type":"assistant","uuid":"u4","timestamp":"2026-01-01T01:00:02Z","sessionId":"s1","message":{"id":"m3","role":"assistant","model":"claude","content":[{"type":"tool_use","id":"toolu_new","name":"Task","input":{"subagent_type":"Plan","description":"live"}}],"stop_reason":"tool_use","stop_sequence":null}}"#;

    fn by_id(subs: &[SubagentInfo]) -> HashMap<String, (SubagentStatus, bool)> {
        subs.iter()
            .map(|s| (s.id.clone(), (s.status, s.turn_ended_after)))
            .collect()
    }

    /// A call with no result that a later prompt or `end_turn` follows is
    /// marked; its status stays `Running` for the rest of the app. A call
    /// after the last boundary is not marked.
    #[test]
    fn a_turn_boundary_after_a_call_marks_it_and_keeps_its_status() {
        let f = write_jsonl(&[CALL_OLD, NEXT_PROMPT, END_TURN, CALL_NEW]);
        let subs = by_id(&active_subagents_for_path("s1", f.path()));
        assert_eq!(subs["toolu_old"], (SubagentStatus::Running, true));
        assert_eq!(subs["toolu_new"], (SubagentStatus::Running, false));
        // Either boundary alone is enough.
        for boundary in [NEXT_PROMPT, END_TURN] {
            let f = write_jsonl(&[CALL_OLD, boundary]);
            let subs = by_id(&active_subagents_for_path("s1", f.path()));
            assert_eq!(subs["toolu_old"], (SubagentStatus::Running, true));
        }
        // A tool result, a sidechain end_turn and the prompt before the call
        // are not boundaries after it.
        let side = END_TURN.replace(
            r#""type":"assistant""#,
            r#""isSidechain":true,"type":"assistant""#,
        );
        let f = write_jsonl(&[NEXT_PROMPT, CALL_OLD, &side]);
        let subs = by_id(&active_subagents_for_path("s1", f.path()));
        assert_eq!(subs["toolu_old"], (SubagentStatus::Running, false));
        // The field is not sent to the app.
        let json = serde_json::to_value(active_subagents_for_path("s1", f.path())).unwrap();
        assert!(json[0].get("turnEndedAfter").is_none());
    }

    /// The incremental read marks a call when the boundary arrives in a
    /// later append, as a cold read of the whole file does.
    #[test]
    fn a_turn_boundary_in_a_later_append_marks_the_call() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("synthetic-boundary.jsonl");
        std::fs::write(&path, format!("{CALL_OLD}\n")).unwrap();
        let subs = by_id(&cached_active_subagents_for_path("s1", &path));
        assert_eq!(subs["toolu_old"], (SubagentStatus::Running, false));

        let mut file = std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap();
        writeln!(file, "{NEXT_PROMPT}\n{CALL_NEW}").unwrap();
        drop(file);
        let subs = by_id(&cached_active_subagents_for_path("s1", &path));
        assert_eq!(subs["toolu_old"], (SubagentStatus::Running, true));
        assert_eq!(subs["toolu_new"], (SubagentStatus::Running, false));
        let cold = by_id(&active_subagents_for_path("s1", &path));
        assert_eq!(subs, cold);
    }

    fn subagent_info(status: SubagentStatus, completed_at: Option<&str>) -> SubagentInfo {
        SubagentInfo {
            id: "a1".to_string(),
            agent_type: "x".to_string(),
            description: "d".to_string(),
            started_at: "2026-01-01T00:00:00Z".to_string(),
            completed_at: completed_at.map(str::to_string),
            parent_session_id: "s1".to_string(),
            status,
            turn_ended_after: false,
        }
    }

    #[test]
    fn is_relevant_running_is_always_relevant_regardless_of_age() {
        let sa = subagent_info(SubagentStatus::Running, None);
        assert!(is_relevant(&sa, Utc::now()));
    }

    #[test]
    fn is_relevant_recently_completed_is_relevant() {
        let now = Utc::now();
        let completed_at = (now - chrono::Duration::seconds(30)).to_rfc3339();
        let sa = subagent_info(SubagentStatus::Completed, Some(&completed_at));
        assert!(is_relevant(&sa, now));
    }

    #[test]
    fn is_relevant_old_completion_is_not_relevant() {
        let now = Utc::now();
        let completed_at = (now - chrono::Duration::seconds(300)).to_rfc3339();
        let sa = subagent_info(SubagentStatus::Completed, Some(&completed_at));
        assert!(!is_relevant(&sa, now));
    }

    #[test]
    fn is_relevant_completed_with_no_timestamp_is_not_relevant() {
        let sa = subagent_info(SubagentStatus::Completed, None);
        assert!(!is_relevant(&sa, Utc::now()));
    }

    #[test]
    fn is_relevant_completed_with_unparseable_timestamp_is_not_relevant() {
        let sa = subagent_info(SubagentStatus::Completed, Some("not-a-timestamp"));
        assert!(!is_relevant(&sa, Utc::now()));
    }

    #[test]
    fn cache_has_relevant_entry_requires_live_parent_for_running_rows() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("relevance-check.jsonl");
        let now = Utc::now();

        // Never scanned -- nothing cached, not relevant.
        assert!(!cache_has_relevant_entry(&path, now, false));

        // A running subagent populates the cache via the real lookup path.
        std::fs::write(
            &path,
            format!("{}\n", r#"{"type":"assistant","uuid":"u1","timestamp":"2026-01-01T00:00:00Z","sessionId":"s1","message":{"id":"m1","role":"assistant","model":"claude","content":[{"type":"tool_use","id":"a1","name":"Agent","input":{"subagent_type":"x","description":"one"}}],"stop_reason":null,"stop_sequence":null}}"#),
        )
        .unwrap();
        let _ = cached_active_subagents_for_path("s1", &path);
        assert!(!cache_has_relevant_entry(&path, now, false));
        assert!(cache_has_relevant_entry(&path, now, true));
    }

    #[test]
    fn cached_lookup_reuses_result_until_file_changes() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("synthetic-cache.jsonl");
        std::fs::write(
            &path,
            format!("{}\n", r#"{"type":"assistant","uuid":"u1","timestamp":"2026-01-01T00:00:00Z","sessionId":"s1","message":{"id":"m1","role":"assistant","model":"claude","content":[{"type":"tool_use","id":"toolu_cache","name":"Agent","input":{"subagent_type":"x","description":"d"}}],"stop_reason":null,"stop_sequence":null}}"#),
        )
        .unwrap();

        let subs = cached_active_subagents_for_path("s1", &path);
        assert_eq!(subs.len(), 1);
        assert_eq!(subs[0].status, SubagentStatus::Running);

        // Second lookup with no file change should return the cached result.
        let subs = cached_active_subagents_for_path("s1", &path);
        assert_eq!(subs.len(), 1);
        assert_eq!(subs[0].status, SubagentStatus::Running);

        // Appending a completing tool_result changes the file's version
        // stamp, so the next lookup must re-parse rather than serve stale
        // cached data.
        let mut file = std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap();
        writeln!(
            file,
            r#"{{"type":"user","uuid":"u2","timestamp":"2026-01-01T00:01:00Z","sessionId":"s1","message":{{"role":"user","content":[{{"type":"tool_result","tool_use_id":"toolu_cache","content":"done"}}]}}}}"#
        )
        .unwrap();
        drop(file);

        let subs = cached_active_subagents_for_path("s1", &path);
        assert_eq!(subs.len(), 1);
        assert_eq!(subs[0].status, SubagentStatus::Completed);
    }

    #[test]
    fn cached_lookup_unchanged_fast_path_skips_validation_until_deadline() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("unchanged-budget.jsonl");
        let line = r#"{"type":"assistant","uuid":"u1","timestamp":"2026-01-01T00:00:00Z","sessionId":"s1","message":{"id":"m1","role":"assistant","model":"claude","content":[{"type":"tool_use","id":"budget-agent","name":"Agent","input":{"subagent_type":"x","description":"budget"}}],"stop_reason":null,"stop_sequence":null}}"#;
        std::fs::write(&path, format!("{line}\n")).unwrap();
        assert!(FileVersion::read(&path)
            .unwrap()
            .supports_unchanged_fast_path());

        let t0 = Instant::now();
        assert_eq!(
            cached_active_subagents_for_path_at("s1", &path, t0).len(),
            1
        );
        assert_eq!(
            SUBAGENT_CACHE
                .lock()
                .unwrap()
                .get(&path)
                .unwrap()
                .last_prefix_validation_bytes,
            0
        );

        // An unchanged strong stamp before the deadline must not hash even a
        // small exact-prefix file on the production cache path.
        assert_eq!(
            cached_active_subagents_for_path_at("s1", &path, t0 + Duration::from_secs(1)).len(),
            1
        );
        assert_eq!(
            SUBAGENT_CACHE
                .lock()
                .unwrap()
                .get(&path)
                .unwrap()
                .last_prefix_validation_bytes,
            0
        );

        // At the deadline the unchanged file is fully verified.
        assert_eq!(
            cached_active_subagents_for_path_at(
                "s1",
                &path,
                t0 + crate::session::cache::PREFIX_FULL_REVALIDATION_INTERVAL
                    + Duration::from_secs(1),
            )
            .len(),
            1
        );
        let cache = SUBAGENT_CACHE.lock().unwrap();
        let entry = cache.get(&path).unwrap();
        assert_eq!(
            entry.last_prefix_validation_bytes,
            entry.offset * 2,
            "deadline must perform a full small-prefix validation"
        );
    }

    #[test]
    fn cached_lookup_handles_missing_file() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("does-not-exist.jsonl");
        assert!(cached_active_subagents_for_path("s1", &path).is_empty());
    }

    #[test]
    fn cached_lookup_incremental_append_adds_new_subagent_and_completes_old_one() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("incremental.jsonl");
        std::fs::write(
            &path,
            format!("{}\n", r#"{"type":"assistant","uuid":"u1","timestamp":"2026-01-01T00:00:00Z","sessionId":"s1","message":{"id":"m1","role":"assistant","model":"claude","content":[{"type":"tool_use","id":"a1","name":"Agent","input":{"subagent_type":"x","description":"one"}}],"stop_reason":null,"stop_sequence":null}}"#),
        )
        .unwrap();

        let subs = cached_active_subagents_for_path("s1", &path);
        assert_eq!(subs.len(), 1);
        assert_eq!(subs[0].status, SubagentStatus::Running);

        // Append: complete a1, AND launch a brand-new second subagent, in one
        // batch of new bytes — exercises both merge paths at once.
        let mut file = std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap();
        writeln!(
            file,
            r#"{{"type":"user","uuid":"u2","timestamp":"2026-01-01T00:01:00Z","sessionId":"s1","message":{{"role":"user","content":[{{"type":"tool_result","tool_use_id":"a1","content":"done"}}]}}}}"#
        ).unwrap();
        writeln!(
            file,
            r#"{{"type":"assistant","uuid":"u3","timestamp":"2026-01-01T00:02:00Z","sessionId":"s1","message":{{"id":"m2","role":"assistant","model":"claude","content":[{{"type":"tool_use","id":"a2","name":"Agent","input":{{"subagent_type":"y","description":"two"}}}}],"stop_reason":null,"stop_sequence":null}}}}"#
        ).unwrap();
        drop(file);

        let subs = cached_active_subagents_for_path("s1", &path);
        let by_id: HashMap<&str, &SubagentInfo> = subs.iter().map(|s| (s.id.as_str(), s)).collect();
        assert_eq!(subs.len(), 2);
        assert_eq!(by_id["a1"].status, SubagentStatus::Completed);
        assert_eq!(by_id["a2"].status, SubagentStatus::Running);

        // A second, independent incremental step on top of the first must
        // still work: complete a2 without disturbing a1.
        let mut file = std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap();
        writeln!(
            file,
            r#"{{"type":"user","uuid":"u4","timestamp":"2026-01-01T00:03:00Z","sessionId":"s1","message":{{"role":"user","content":[{{"type":"tool_result","tool_use_id":"a2","content":"done too"}}]}}}}"#
        ).unwrap();
        drop(file);

        let subs = cached_active_subagents_for_path("s1", &path);
        let by_id: HashMap<&str, &SubagentInfo> = subs.iter().map(|s| (s.id.as_str(), s)).collect();
        assert_eq!(subs.len(), 2);
        assert_eq!(by_id["a1"].status, SubagentStatus::Completed);
        assert_eq!(by_id["a2"].status, SubagentStatus::Completed);
    }

    #[test]
    fn cached_lookup_reparses_same_inode_equal_length_rewrite() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("same-length-rewrite.jsonl");
        let first = r#"{"type":"assistant","uuid":"u1","timestamp":"2026-01-01T00:00:00Z","sessionId":"s1","message":{"id":"m1","role":"assistant","model":"claude","content":[{"type":"tool_use","id":"a1","name":"Agent","input":{"subagent_type":"x","description":"one"}}],"stop_reason":null,"stop_sequence":null}}"#;
        let replacement = first.replace("a1", "b1");
        assert_eq!(first.len(), replacement.len());
        std::fs::write(&path, format!("{first}\n")).unwrap();
        let before = FileVersion::read(&path).unwrap();
        assert_eq!(cached_active_subagents_for_path("s1", &path)[0].id, "a1");

        std::fs::write(&path, format!("{replacement}\n")).unwrap();
        let after = FileVersion::read(&path).unwrap();
        #[cfg(unix)]
        assert_eq!(
            before.identity, after.identity,
            "rewrite should keep the inode"
        );

        let subs = cached_active_subagents_for_path("s1", &path);
        assert_eq!(subs.len(), 1);
        assert_eq!(subs[0].id, "b1");
    }

    #[test]
    fn cached_lookup_large_middle_rewrite_revalidates_after_deadline() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("large-middle-rewrite.jsonl");
        let filler = format!(r#"{{"type":"system","padding":"{}"}}"#, "x".repeat(1024));
        let filler_line = format!("{filler}\n");
        let middle_old = r#"{"type":"assistant","uuid":"u1","timestamp":"2026-01-01T00:00:00Z","sessionId":"s1","message":{"id":"m1","role":"assistant","model":"claude","content":[{"type":"tool_use","id":"agent-old","name":"Agent","input":{"subagent_type":"x","description":"middle"}}],"stop_reason":null,"stop_sequence":null}}"#;
        let middle_new = middle_old.replace("agent-old", "agent-new");
        assert_eq!(middle_old.len(), middle_new.len());

        let mut original = String::new();
        while original.len() < 2 * 1024 * 1024 {
            original.push_str(&filler_line);
        }
        let middle_offset = original.len();
        original.push_str(middle_old);
        original.push('\n');
        while original.len()
            < crate::session::cache::EXACT_PREFIX_VERIFY_LIMIT as usize + 256 * 1024
        {
            original.push_str(&filler_line);
        }
        std::fs::write(&path, &original).unwrap();
        let before = FileVersion::read(&path).unwrap();
        assert!(before.len > crate::session::cache::EXACT_PREFIX_VERIFY_LIMIT);

        let t0 = Instant::now();
        let initial = cached_active_subagents_for_path_at("s1", &path, t0);
        assert_eq!(initial.len(), 1);
        assert_eq!(initial[0].id, "agent-old");

        let mut rewritten = original.clone();
        rewritten.replace_range(middle_offset..middle_offset + middle_old.len(), &middle_new);
        rewritten.push_str(&filler_line);
        std::fs::write(&path, &rewritten).unwrap();
        let after = FileVersion::read(&path).unwrap();
        #[cfg(unix)]
        assert_eq!(
            before.identity, after.identity,
            "rewrite should keep the inode"
        );
        assert!(after.len > before.len);

        // The fixed guard intentionally misses this middle rewrite until the
        // bounded consistency deadline, so the early lookup still exposes the
        // cached identity while only reading the append delta.
        let early = cached_active_subagents_for_path_at("s1", &path, t0 + Duration::from_secs(1));
        assert_eq!(early.len(), 1);
        assert_eq!(early[0].id, "agent-old");

        let fresh = cached_active_subagents_for_path_at(
            "s1",
            &path,
            t0 + crate::session::cache::PREFIX_FULL_REVALIDATION_INTERVAL + Duration::from_secs(1),
        );
        assert_eq!(fresh.len(), 1);
        assert_eq!(fresh[0].id, "agent-new");
    }

    #[test]
    fn cached_lookup_reparses_same_inode_shrink_after_partial_line() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("shrink-after-partial.jsonl");
        let first = r#"{"type":"assistant","uuid":"u1","timestamp":"2026-01-01T00:00:00Z","sessionId":"s1","message":{"id":"m1","role":"assistant","model":"claude","content":[{"type":"tool_use","id":"a1","name":"Agent","input":{"subagent_type":"x","description":"one"}}],"stop_reason":null,"stop_sequence":null}}"#;
        let replacement = first.replace("a1", "b1");
        std::fs::write(&path, format!("{first}\nold trailing bytes")).unwrap();
        assert_eq!(cached_active_subagents_for_path("s1", &path)[0].id, "a1");

        // The new length is still at least the previous complete-line offset,
        // which is why checking `len >= offset` alone is insufficient.
        std::fs::write(&path, format!("{replacement}\nX")).unwrap();
        let subs = cached_active_subagents_for_path("s1", &path);
        assert_eq!(subs.len(), 1);
        assert_eq!(subs[0].id, "b1");
    }

    #[test]
    fn cached_lookup_retries_partial_completion_line() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("partial-completion.jsonl");
        let assistant = r#"{"type":"assistant","uuid":"u1","timestamp":"2026-01-01T00:00:00Z","sessionId":"s1","message":{"id":"m1","role":"assistant","model":"claude","content":[{"type":"tool_use","id":"a1","name":"Agent","input":{"subagent_type":"x","description":"one"}}],"stop_reason":null,"stop_sequence":null}}"#;
        let completion = r#"{"type":"user","uuid":"u2","timestamp":"2026-01-01T00:01:00Z","sessionId":"s1","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"a1","content":"done"}]}}"#;
        std::fs::write(&path, format!("{assistant}\n")).unwrap();
        assert_eq!(
            cached_active_subagents_for_path("s1", &path)[0].status,
            SubagentStatus::Running
        );

        let mut file = std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap();
        write!(file, "{completion}").unwrap();
        drop(file);
        assert_eq!(
            cached_active_subagents_for_path("s1", &path)[0].status,
            SubagentStatus::Running
        );

        let mut file = std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap();
        writeln!(file).unwrap();
        drop(file);
        assert_eq!(
            cached_active_subagents_for_path("s1", &path)[0].status,
            SubagentStatus::Completed
        );
    }

    #[test]
    fn subagent_cache_prunes_non_live_running_entries() {
        let tmp = tempfile::tempdir().unwrap();
        let stale_path = tmp.path().join("stale-running.jsonl");
        let recent_path = tmp.path().join("recent-completed.jsonl");
        let now = Utc::now();
        let completed_at = (now - chrono::Duration::seconds(30)).to_rfc3339();
        let mut cache = HashMap::new();
        cache.insert(
            stale_path.clone(),
            SubagentCacheEntry {
                stamp: FileVersion {
                    len: 1,
                    modified_nanos: 1,
                    changed_nanos: 1_000_000_001,
                    identity: 1,
                },
                offset: 1,
                value: vec![subagent_info(SubagentStatus::Running, None)],
                prefix: None,
                next_full_verify_offset: 0,
                last_full_validation_at: Instant::now(),
                last_prefix_validation_bytes: 0,
                last_access: Instant::now(),
            },
        );
        cache.insert(
            recent_path.clone(),
            SubagentCacheEntry {
                stamp: FileVersion {
                    len: 2,
                    modified_nanos: 1,
                    changed_nanos: 1_000_000_001,
                    identity: 2,
                },
                offset: 2,
                value: vec![subagent_info(
                    SubagentStatus::Completed,
                    Some(&completed_at),
                )],
                prefix: None,
                next_full_verify_offset: 0,
                last_full_validation_at: Instant::now(),
                last_prefix_validation_bytes: 0,
                last_access: Instant::now(),
            },
        );
        let seen = HashSet::from([stale_path.clone(), recent_path.clone()]);
        let live = HashSet::new();
        prune_subagent_cache(&mut cache, &seen, &live, now);
        assert!(!cache.contains_key(&stale_path));
        assert!(cache.contains_key(&recent_path));
    }

    #[test]
    fn subagent_cache_evicts_oldest_paths() {
        let mut cache = HashMap::new();
        for i in 0..=SUBAGENT_CACHE_MAX_ENTRIES {
            cache.insert(
                PathBuf::from(format!("/synthetic/subagent-{i}.jsonl")),
                SubagentCacheEntry {
                    stamp: FileVersion {
                        len: i as u64,
                        modified_nanos: 1,
                        changed_nanos: 1_000_000_001,
                        identity: i as u64 + 1,
                    },
                    offset: i as u64,
                    value: Vec::new(),
                    prefix: None,
                    next_full_verify_offset: 0,
                    last_full_validation_at: Instant::now(),
                    last_prefix_validation_bytes: 0,
                    last_access: Instant::now()
                        - std::time::Duration::from_secs(
                            (SUBAGENT_CACHE_MAX_ENTRIES - i + 1) as u64,
                        ),
                },
            );
        }
        evict_oldest_subagent_cache_entries(&mut cache);
        assert_eq!(cache.len(), SUBAGENT_CACHE_MAX_ENTRIES);
        assert!(!cache.contains_key(&PathBuf::from("/synthetic/subagent-0.jsonl")));
    }

    #[test]
    fn cached_lookup_falls_back_to_full_reparse_when_file_replaced() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("replaced.jsonl");
        std::fs::write(
            &path,
            format!("{}\n", r#"{"type":"assistant","uuid":"u1","timestamp":"2026-01-01T00:00:00Z","sessionId":"s1","message":{"id":"m1","role":"assistant","model":"claude","content":[{"type":"tool_use","id":"a1","name":"Agent","input":{"subagent_type":"x","description":"one"}}],"stop_reason":null,"stop_sequence":null}}"#),
        )
        .unwrap();
        let subs = cached_active_subagents_for_path("s1", &path);
        assert_eq!(subs.len(), 1);
        assert_eq!(subs[0].id, "a1");

        // Delete and recreate at the same path with entirely different
        // content — a different inode, so this must NOT be treated as a
        // grown/appended version of the old file.
        std::fs::remove_file(&path).unwrap();
        std::fs::write(
            &path,
            format!("{}\n", r#"{"type":"assistant","uuid":"u9","timestamp":"2026-01-01T00:00:00Z","sessionId":"s1","message":{"id":"m9","role":"assistant","model":"claude","content":[{"type":"tool_use","id":"b1","name":"Agent","input":{"subagent_type":"z","description":"replaced"}}],"stop_reason":null,"stop_sequence":null}}"#),
        )
        .unwrap();

        let subs = cached_active_subagents_for_path("s1", &path);
        assert_eq!(subs.len(), 1);
        assert_eq!(subs[0].id, "b1");
    }

    #[test]
    fn extract_transcript_completed_with_tool_use_result_stats() {
        // Assistant turn: Agent tool_use with prompt + description + subagent_type.
        let assistant = r#"{"type":"assistant","uuid":"u1","timestamp":"2026-01-01T00:00:00Z","sessionId":"s1","message":{"id":"m1","role":"assistant","model":"claude","content":[{"type":"tool_use","id":"toolu_t","name":"Agent","input":{"subagent_type":"Explore","description":"find it","prompt":"go look for X"}}],"stop_reason":null,"stop_sequence":null}}"#;
        // User turn: tool_result block + rich toolUseResult sibling with stats.
        let user = r#"{"type":"user","uuid":"u2","timestamp":"2026-01-01T00:02:00Z","sessionId":"s1","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"toolu_t","content":[{"type":"text","text":"found X at file.rs"}]}]},"toolUseResult":{"status":"completed","agentId":"agent_abc","content":[{"type":"text","text":"found X at file.rs"}],"totalTokens":1234,"totalToolUseCount":5,"totalDurationMs":9876}}"#;
        let f = write_jsonl(&[assistant, user]);
        let tr = extract_transcript_from_file(f.path(), "s1", "toolu_t").unwrap();
        assert_eq!(tr.id, "toolu_t");
        assert_eq!(tr.agent_type, "Explore");
        assert_eq!(tr.description, "find it");
        assert_eq!(tr.prompt, "go look for X");
        assert_eq!(tr.status, SubagentStatus::Completed);
        assert_eq!(tr.result.as_deref(), Some("found X at file.rs"));
        assert_eq!(tr.agent_id.as_deref(), Some("agent_abc"));
        assert_eq!(tr.total_tokens, Some(1234));
        assert_eq!(tr.tool_uses, Some(5));
        assert_eq!(tr.duration_ms, Some(9876));
        assert_eq!(tr.completed_at.as_deref(), Some("2026-01-01T00:02:00Z"));
    }

    #[test]
    fn extract_transcript_running_has_no_result() {
        let assistant = r#"{"type":"assistant","uuid":"u1","timestamp":"2026-01-01T00:00:00Z","sessionId":"s1","message":{"id":"m1","role":"assistant","model":"claude","content":[{"type":"tool_use","id":"toolu_r","name":"Agent","input":{"subagent_type":"general-purpose","description":"running","prompt":"please do"}}],"stop_reason":null,"stop_sequence":null}}"#;
        let f = write_jsonl(&[assistant]);
        let tr = extract_transcript_from_file(f.path(), "s1", "toolu_r").unwrap();
        assert_eq!(tr.status, SubagentStatus::Running);
        assert!(tr.result.is_none());
        assert!(tr.completed_at.is_none());
        assert_eq!(tr.prompt, "please do");
    }

    #[test]
    fn extract_transcript_falls_back_to_tool_result_block_when_no_sibling() {
        let assistant = r#"{"type":"assistant","uuid":"u1","timestamp":"2026-01-01T00:00:00Z","sessionId":"s1","message":{"id":"m1","role":"assistant","model":"claude","content":[{"type":"tool_use","id":"toolu_fallback","name":"Agent","input":{"subagent_type":"x","description":"d","prompt":"p"}}],"stop_reason":null,"stop_sequence":null}}"#;
        // No toolUseResult sibling; content is a string.
        let user = r#"{"type":"user","uuid":"u2","timestamp":"2026-01-01T00:01:00Z","sessionId":"s1","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"toolu_fallback","content":"plain string result"}]}}"#;
        let f = write_jsonl(&[assistant, user]);
        let tr = extract_transcript_from_file(f.path(), "s1", "toolu_fallback").unwrap();
        assert_eq!(tr.result.as_deref(), Some("plain string result"));
        assert_eq!(tr.status, SubagentStatus::Completed);
        assert!(tr.total_tokens.is_none());
    }

    #[test]
    fn extract_transcript_returns_none_for_unknown_id() {
        let assistant = r#"{"type":"assistant","uuid":"u1","timestamp":"2026-01-01T00:00:00Z","sessionId":"s1","message":{"id":"m1","role":"assistant","model":"claude","content":[{"type":"tool_use","id":"toolu_present","name":"Agent","input":{"subagent_type":"x","description":"d","prompt":"p"}}],"stop_reason":null,"stop_sequence":null}}"#;
        let f = write_jsonl(&[assistant]);
        let tr = extract_transcript_from_file(f.path(), "s1", "toolu_missing");
        assert!(tr.is_none());
    }

    #[test]
    fn extract_transcript_uses_later_async_notification_over_launch_stub() {
        // Pattern for async Task/Agent: immediate tool_result is a launch
        // stub with "agentId: <hex>", then later a user-role message arrives
        // with the real final report referencing that agentId.
        let assistant = r#"{"type":"assistant","uuid":"u1","timestamp":"2026-01-01T00:00:00Z","sessionId":"s1","message":{"id":"m1","role":"assistant","model":"claude","content":[{"type":"tool_use","id":"toolu_async","name":"Task","input":{"subagent_type":"general-purpose","description":"long job","prompt":"go"}}],"stop_reason":null,"stop_sequence":null}}"#;
        // Launch stub — agentId embedded in the text.
        let launch_stub = r#"{"type":"user","uuid":"u2","timestamp":"2026-01-01T00:00:01Z","sessionId":"s1","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"toolu_async","content":"Async agent launched successfully.\nagentId: abc123def456"}]}}"#;
        let unrelated = r#"{"type":"assistant","uuid":"u3","timestamp":"2026-01-01T00:00:30Z","sessionId":"s1","message":{"id":"m2","role":"assistant","model":"claude","content":[{"type":"text","text":"meanwhile"}],"stop_reason":null,"stop_sequence":null}}"#;
        // Final report — plain user message, text references agentId.
        let final_report = r#"{"type":"user","uuid":"u4","timestamp":"2026-01-01T00:05:00Z","sessionId":"s1","message":{"role":"user","content":[{"type":"text","text":"<task-notification>agent abc123def456 completed: here is the final report content.</task-notification>"}]}}"#;
        let f = write_jsonl(&[assistant, launch_stub, unrelated, final_report]);
        let tr = extract_transcript_from_file(f.path(), "s1", "toolu_async").unwrap();
        assert_eq!(tr.status, SubagentStatus::Completed);
        assert_eq!(tr.agent_id.as_deref(), Some("abc123def456"));
        let result = tr.result.as_deref().unwrap_or("");
        assert!(
            result.contains("final report content"),
            "expected final report, got: {result}"
        );
        assert!(
            !result.starts_with("Async agent launched"),
            "should not use launch stub, got: {result}"
        );
        assert_eq!(tr.completed_at.as_deref(), Some("2026-01-01T00:05:00Z"));
    }

    #[test]
    fn parse_agent_id_from_stub_variants() {
        assert_eq!(
            parse_agent_id_from_stub("Async agent launched successfully.\nagentId: abc123def"),
            Some("abc123def".to_string())
        );
        assert_eq!(
            parse_agent_id_from_stub("\"agentId\":\"deadbeef\""),
            Some("deadbeef".to_string())
        );
        assert_eq!(parse_agent_id_from_stub("no id here"), None);
    }

    #[test]
    fn extract_transcript_async_queue_operation_final_report() {
        // Async launch: stub carries isAsync:true + agentId in toolUseResult.
        let assistant = r#"{"type":"assistant","uuid":"u1","timestamp":"2026-01-01T00:00:00Z","sessionId":"s1","message":{"id":"m1","role":"assistant","model":"claude","content":[{"type":"tool_use","id":"toolu_01MzKTSB","name":"Task","input":{"subagent_type":"general-purpose","description":"long","prompt":"go"}}],"stop_reason":null,"stop_sequence":null}}"#;
        let launch_stub = r#"{"type":"user","uuid":"u2","timestamp":"2026-01-01T00:00:01Z","sessionId":"s1","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"toolu_01MzKTSB","content":[{"type":"text","text":"Async agent launched successfully.\nagentId: a106ed7b5288e9506"}]}]},"toolUseResult":{"isAsync":true,"status":"async_launched","agentId":"a106ed7b5288e9506","description":"long","prompt":"go","outputFile":"/tmp/x","canReadOutputFile":true}}"#;
        let unrelated = r#"{"type":"assistant","uuid":"u3","timestamp":"2026-01-01T00:00:30Z","sessionId":"s1","message":{"id":"m2","role":"assistant","model":"claude","content":[{"type":"text","text":"meanwhile"}],"stop_reason":null,"stop_sequence":null}}"#;
        let queue_op = r#"{"type":"queue-operation","operation":"enqueue","timestamp":"2026-01-01T00:05:00Z","sessionId":"s1","content":"<task-notification>\n<task-id>a106ed7b5288e9506</task-id>\n<tool-use-id>toolu_01MzKTSB</tool-use-id>\n<output-file>/tmp/x</output-file>\n<status>completed</status>\n<summary>done</summary>\n<result>FINAL REPORT HERE</result>\n<usage><total_tokens>47440</total_tokens><tool_uses>0</tool_uses><duration_ms>28873</duration_ms></usage>\n</task-notification>"}"#;
        let f = write_jsonl(&[assistant, launch_stub, unrelated, queue_op]);
        let tr = extract_transcript_from_file(f.path(), "s1", "toolu_01MzKTSB").unwrap();
        assert_eq!(tr.agent_id.as_deref(), Some("a106ed7b5288e9506"));
        assert_eq!(tr.result.as_deref(), Some("FINAL REPORT HERE"));
        assert_eq!(tr.total_tokens, Some(47440));
        assert_eq!(tr.tool_uses, Some(0));
        assert_eq!(tr.duration_ms, Some(28873));
        assert_eq!(tr.status, SubagentStatus::Completed);
        assert_eq!(tr.completed_at.as_deref(), Some("2026-01-01T00:05:00Z"));
    }

    #[test]
    fn extract_transcript_async_stub_only_is_still_running() {
        // Launch stub present, no completion event yet → Running + no stats.
        let assistant = r#"{"type":"assistant","uuid":"u1","timestamp":"2026-01-01T00:00:00Z","sessionId":"s1","message":{"id":"m1","role":"assistant","model":"claude","content":[{"type":"tool_use","id":"toolu_01MzKTSB","name":"Task","input":{"subagent_type":"general-purpose","description":"long","prompt":"go"}}],"stop_reason":null,"stop_sequence":null}}"#;
        let launch_stub = r#"{"type":"user","uuid":"u2","timestamp":"2026-01-01T00:00:01Z","sessionId":"s1","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"toolu_01MzKTSB","content":[{"type":"text","text":"Async agent launched successfully.\nagentId: a106ed7b5288e9506"}]}]},"toolUseResult":{"isAsync":true,"status":"async_launched","agentId":"a106ed7b5288e9506"}}"#;
        let f = write_jsonl(&[assistant, launch_stub]);
        let tr = extract_transcript_from_file(f.path(), "s1", "toolu_01MzKTSB").unwrap();
        assert_eq!(tr.agent_id.as_deref(), Some("a106ed7b5288e9506"));
        assert_eq!(tr.status, SubagentStatus::Running);
        assert!(tr.completed_at.is_none());
        assert!(tr.total_tokens.is_none());
        // Still exposes the launch stub text as a provisional result.
        let result = tr.result.as_deref().unwrap_or("");
        assert!(result.contains("Async agent launched"));
    }

    #[test]
    fn extract_transcript_async_user_message_with_task_notification() {
        // Event 3 pattern: completion arrives as a type:"user" message whose
        // text contains the full <task-notification> block.
        let assistant = r#"{"type":"assistant","uuid":"u1","timestamp":"2026-01-01T00:00:00Z","sessionId":"s1","message":{"id":"m1","role":"assistant","model":"claude","content":[{"type":"tool_use","id":"toolu_async","name":"Task","input":{"subagent_type":"general-purpose","description":"long","prompt":"go"}}],"stop_reason":null,"stop_sequence":null}}"#;
        let launch_stub = r#"{"type":"user","uuid":"u2","timestamp":"2026-01-01T00:00:01Z","sessionId":"s1","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"toolu_async","content":"Async agent launched successfully.\nagentId: abc123def456"}]},"toolUseResult":{"isAsync":true,"status":"async_launched","agentId":"abc123def456"}}"#;
        let user_with_tn = r#"{"type":"user","uuid":"u3","timestamp":"2026-01-01T00:06:00Z","sessionId":"s1","message":{"role":"user","content":[{"type":"text","text":"<task-notification>\n<task-id>abc123def456</task-id>\n<tool-use-id>toolu_async</tool-use-id>\n<status>completed</status>\n<result>USER-ROUTED REPORT</result>\n<usage><total_tokens>100</total_tokens><tool_uses>2</tool_uses><duration_ms>5000</duration_ms></usage>\n</task-notification>"}]}}"#;
        let f = write_jsonl(&[assistant, launch_stub, user_with_tn]);
        let tr = extract_transcript_from_file(f.path(), "s1", "toolu_async").unwrap();
        assert_eq!(tr.agent_id.as_deref(), Some("abc123def456"));
        assert_eq!(tr.result.as_deref(), Some("USER-ROUTED REPORT"));
        assert_eq!(tr.total_tokens, Some(100));
        assert_eq!(tr.tool_uses, Some(2));
        assert_eq!(tr.duration_ms, Some(5000));
        assert_eq!(tr.status, SubagentStatus::Completed);
    }

    #[test]
    fn extract_tag_helper() {
        assert_eq!(extract_tag("<a>foo</a>", "a"), Some("foo".to_string()));
        assert_eq!(
            extract_tag("x<result>multi\nline\nbody</result>y", "result"),
            Some("multi\nline\nbody".to_string())
        );
        assert_eq!(extract_tag("<a>foo", "a"), None);
        assert_eq!(extract_tag("nothing here", "a"), None);
    }

    #[test]
    fn empty_or_missing_file_returns_empty() {
        let f = NamedTempFile::new().unwrap();
        let subs = active_subagents_for_path("s1", f.path());
        assert!(subs.is_empty());
        let subs = active_subagents_for_path("s1", "/nonexistent/path.jsonl");
        assert!(subs.is_empty());
    }

    /// Mac acceptance (2026-12-05): a subagent launched inside a REPL call
    /// has no Agent/Task call in the parent transcript; its meta file
    /// names it. One that an Agent call already shows is not listed again.
    #[test]
    fn nested_subagent_transcript_reads_the_meta_file_and_its_records() {
        use super::nested_test_support::write_agent;
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("parent/subagents");
        write_agent(
            &dir,
            "a1",
            "repl_1",
            Some("toolu_repl"),
            Some(true),
            &["2026-01-01T00:00:00Z", "2026-01-01T00:00:09Z"],
        );
        let reply = serde_json::json!({
            "type": "assistant", "timestamp": "2026-01-01T00:00:10Z",
            "message": {"role": "assistant", "content": [{"type": "text", "text": "done: 3 callers"}]}
        });
        let mut text = std::fs::read_to_string(dir.join("agent-a1.jsonl")).unwrap();
        text.push_str(&format!("{reply}\n"));
        std::fs::write(dir.join("agent-a1.jsonl"), text).unwrap();

        let t = nested_subagent_transcript(&dir, "parent", "repl_1").unwrap();
        assert_eq!(t.id, "repl_1");
        assert_eq!(t.agent_id.as_deref(), Some("a1"));
        assert_eq!(t.agent_type, "scout");
        assert_eq!(t.prompt, "synthetic");
        assert_eq!(t.result.as_deref(), Some("done: 3 callers"));
        assert_eq!(t.status, SubagentStatus::Completed);
        assert_eq!(t.started_at, "2026-01-01T00:00:00Z");
        assert_eq!(t.completed_at.as_deref(), Some("2026-01-01T00:00:10Z"));
        assert!(nested_subagent_transcript(&dir, "parent", "repl_9").is_none());
    }

    #[test]
    fn nested_subagents_come_from_meta_files() {
        use super::nested_test_support::write_agent;
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("parent/subagents");
        let now = Utc::now();
        let ts = |secs_ago: i64| (now - chrono::Duration::seconds(secs_ago)).to_rfc3339();
        // Launched in a REPL call, finished.
        write_agent(
            &dir,
            "a1",
            "repl_1",
            Some("toolu_repl"),
            Some(true),
            &[&ts(30), &ts(20), &ts(10)],
        );
        // An ordinary Agent call the transcript already shows.
        write_agent(&dir, "a2", "toolu_agent", None, Some(true), &[&ts(30)]);
        // Inside a call that is itself a known subagent call.
        write_agent(
            &dir,
            "a3",
            "repl_3",
            Some("toolu_agent"),
            Some(true),
            &[&ts(30)],
        );
        // Still running.
        write_agent(
            &dir,
            "a4",
            "repl_4",
            Some("toolu_repl"),
            Some(false),
            &[&ts(5)],
        );
        // No meta file: not read.
        std::fs::write(dir.join("agent-a5.jsonl"), "{}\n").unwrap();
        let known: HashSet<String> = ["toolu_agent".to_string()].into();
        let found = nested_subagents(&dir, "parent", &known, None);
        let ids: Vec<&str> = found.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids, ["repl_1", "repl_4"]);
        let done = &found[0];
        assert_eq!(done.status, SubagentStatus::Completed);
        assert_eq!(done.agent_type, "scout");
        assert_eq!(done.description, "synthetic helper");
        assert_eq!(done.parent_session_id, "parent");
        assert_eq!(done.started_at, ts(30));
        assert_eq!(done.completed_at.as_deref(), Some(ts(10).as_str()));
        assert!(is_relevant(done, now));
        let running = &found[1];
        assert_eq!(running.status, SubagentStatus::Running);
        assert_eq!(running.completed_at, None);

        // The poll's window: a finished one whose transcript is older is
        // not read.
        let later = std::time::SystemTime::now() + std::time::Duration::from_secs(60);
        let ids: Vec<String> = nested_subagents(&dir, "parent", &known, Some(later))
            .into_iter()
            .map(|s| s.id)
            .collect();
        assert_eq!(ids, ["repl_4"]);

        // A running one not written for over ten minutes is left out.
        let old = std::time::SystemTime::now() - std::time::Duration::from_secs(3600);
        std::fs::File::options()
            .write(true)
            .open(dir.join("agent-a4.jsonl"))
            .unwrap()
            .set_modified(old)
            .unwrap();
        let ids: Vec<String> = nested_subagents(&dir, "parent", &known, None)
            .into_iter()
            .map(|s| s.id)
            .collect();
        assert_eq!(ids, ["repl_1"]);
        // No folder: nothing.
        assert!(nested_subagents(&tmp.path().join("none"), "p", &known, None).is_empty());
    }
}

#[cfg(test)]
mod store_tests {
    use super::*;

    #[test]
    fn stored_subagents_keep_the_field_their_json_leaves_out() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("s1.jsonl");
        let line = r#"{"type":"assistant","uuid":"u1","timestamp":"2026-01-01T00:00:00Z","sessionId":"s1","message":{"id":"m1","role":"assistant","model":"claude","content":[{"type":"tool_use","id":"toolu_running","name":"Agent","input":{"subagent_type":"general-purpose","description":"do thing","prompt":"..."}}],"stop_reason":null,"stop_sequence":null}}"#;
        std::fs::write(&path, format!("{line}\n")).unwrap();
        let now = Instant::now();
        let stamp = FileVersion::read(&path).unwrap();
        let mut entry = refresh_incremental_entry(
            None,
            path.as_path(),
            stamp,
            now,
            |lines| build_subagents_from_lines("s1", lines),
            |subagents, lines| fold_new_subagents(subagents, lines, "s1"),
        )
        .unwrap();
        assert_eq!(entry.value.len(), 1);
        entry.value[0].turn_ended_after = true;
        let cache = HashMap::from([(path.clone(), entry)]);

        let stored = stored_subagent_entries(&cache);
        if !stamp.supports_unchanged_fast_path() {
            assert!(stored.is_empty());
            return;
        }
        let text = serde_json::to_string(&stored).unwrap();
        let stored: StoredSubagentEntries = serde_json::from_str(&text).unwrap();
        let mut later = HashMap::new();
        seed_subagent_cache(&mut later, stored, now);
        let subagent = &later[&path].value[0];
        assert!(subagent.turn_ended_after);
        assert_eq!(subagent.id, "toolu_running");
        assert_eq!(subagent.description, "do thing");
        assert_eq!(subagent.status, SubagentStatus::Running);
    }
}
