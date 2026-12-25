use super::project_name_from_path;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// A raw line from ~/.claude/history.jsonl
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawHistoryLine {
    #[serde(default)]
    display: String,
    #[serde(default)]
    timestamp: u64,
    #[serde(default)]
    project: String,
    #[serde(default)]
    session_id: String,
}

/// A deduplicated, enriched history entry returned to the frontend
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct HistoryEntry {
    pub session_id: String,
    /// The git repository `project` is in (`session::repo`): read from the
    /// folder while it exists, kept in the local index after.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repo_root: Option<String>,
    /// The linked worktree's folder name, when `project` was one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worktree: Option<String>,
    /// The tree of related sessions this one is in, from the relations the
    /// local index kept (`local_index::relations`). Absent for a session
    /// with no known relation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tree: Option<super::local_index::relations::TreeMembership>,
    pub display: String,
    pub timestamp: u64,
    pub project: String,
    pub project_name: String,
    pub custom_title: Option<String>,
    /// Codex's current UI thread name from ~/.codex/session_index.jsonl.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub codex_title: Option<String>,
    /// Cursor's current UI composer name from state.vscdb.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cursor_title: Option<String>,
    /// Claude Code's auto-generated title (`ai-title` in the session JSONL).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ai_title: Option<String>,
    #[serde(default = "default_provider")]
    pub provider: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub surface: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_kind: Option<String>,
    /// Set on a row from the local index whose source records are gone
    /// (M14). Left out of the JSON when false.
    #[serde(default, skip_serializing_if = "is_false")]
    pub source_gone: bool,
}

fn is_false(value: &bool) -> bool {
    !*value
}

fn default_provider() -> String {
    "claudeCode".to_string()
}

/// Accumulated state per session during dedup: earliest and latest prompt entries.
struct SessionAccum {
    first: RawHistoryLine,
    last: RawHistoryLine,
}

/// Parse JSONL text into deduplicated HistoryEntry vec, sorted by last activity (newest first).
/// Shows the latest prompt's display text and uses the latest timestamp for sorting.
pub fn parse_history_jsonl(content: &str) -> Vec<HistoryEntry> {
    let mut by_session: HashMap<String, SessionAccum> = HashMap::new();

    for line in content.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        if let Ok(raw) = serde_json::from_str::<RawHistoryLine>(line) {
            if raw.session_id.is_empty() {
                continue;
            }
            let ts = raw.timestamp;
            match by_session.get_mut(&raw.session_id) {
                Some(accum) => {
                    if ts < accum.first.timestamp {
                        accum.first = raw;
                    } else if ts >= accum.last.timestamp {
                        accum.last = raw;
                    }
                }
                None => {
                    let sid = raw.session_id.clone();
                    by_session.insert(
                        sid,
                        SessionAccum {
                            last: raw.clone(),
                            first: raw,
                        },
                    );
                }
            }
        }
    }

    let mut entries: Vec<HistoryEntry> = by_session
        .into_values()
        .map(|accum| {
            let project_name = project_name_from_path(&accum.first.project);
            HistoryEntry {
                session_id: accum.first.session_id,
                repo_root: None,
                worktree: None,
                tree: None,
                display: accum.last.display,
                timestamp: accum.last.timestamp,
                project: accum.first.project,
                project_name,
                custom_title: None,
                codex_title: None,
                cursor_title: None,
                ai_title: None,
                provider: default_provider(),
                surface: None,
                agent_kind: None,
                source_gone: false,
            }
        })
        .collect();

    entries.sort_by(|a, b| b.timestamp.cmp(&a.timestamp));
    entries
}

/// Read ~/.claude/history.jsonl and return deduplicated entries sorted newest first.
/// Custom titles from session-monitor-titles.json are applied when available.
/// Sessions whose records are gone come from the local index at its
/// default path (read only, never created here).
pub fn get_history() -> Result<Vec<HistoryEntry>, String> {
    let home_dir = dirs::home_dir().ok_or("Failed to get home directory")?;
    let index_path = super::local_index::default_index_path();
    get_history_with_index(&home_dir, index_path.as_deref())
}

/// [`get_history_in`], then the sessions of the local index at
/// `index_path` whose records are gone, marked `source_gone` (see
/// [`super::local_index::read`]). `None`, a missing index or an unreadable
/// one: the live entries as they are.
pub fn get_history_with_index(
    home_dir: &Path,
    index_path: Option<&Path>,
) -> Result<Vec<HistoryEntry>, String> {
    let entries = get_history_in(home_dir)?;
    let mut entries = super::local_index::read::merge_history(entries, index_path);
    super::local_index::read::annotate_history(&mut entries, index_path);
    Ok(entries)
}

/// `get_history` for the user home `home_dir`.
pub fn get_history_in(home_dir: &Path) -> Result<Vec<HistoryEntry>, String> {
    get_history_with(super::adapters::registry(), home_dir)
}

/// [`get_history_in`] from the providers of `registry` with the `history`
/// capability, in display order, newest first. A provider's error is the
/// whole call's.
pub(crate) fn get_history_with(
    registry: &super::adapters::Registry,
    home_dir: &Path,
) -> Result<Vec<HistoryEntry>, String> {
    let mut entries = Vec::new();
    for adapter in registry.adapters().filter(|a| a.capabilities().history) {
        entries.extend(adapter.history(home_dir)?);
    }
    // Sessions of one millisecond by provider and id, so two runs print
    // the same order.
    entries.sort_by(|left, right| {
        right
            .timestamp
            .cmp(&left.timestamp)
            .then_with(|| left.provider.cmp(&right.provider))
            .then_with(|| left.session_id.cmp(&right.session_id))
    });
    Ok(entries)
}

/// Claude Code's History: `~/.claude/history.jsonl`, rows whose transcript
/// exists, with their native titles.
pub(crate) fn claude_history_entries(home_dir: &Path) -> Result<Vec<HistoryEntry>, String> {
    let path = home_dir.join(".claude").join("history.jsonl");
    let projects_dir = home_dir.join(".claude").join("projects");
    Ok(if path.exists() {
        let content = std::fs::read_to_string(&path)
            .map_err(|e| format!("Failed to read history.jsonl: {e}"))?;
        filter_and_enrich(parse_history_jsonl(&content), &projects_dir, true)
    } else {
        Vec::new()
    })
}

pub(crate) fn codex_history_entries(home_dir: &std::path::Path) -> Vec<HistoryEntry> {
    super::codex_archive::load_default_listing(home_dir)
        .into_iter()
        .filter(|snapshot| !snapshot.is_internal())
        .map(|snapshot| {
            let project_name = project_name_from_path(&snapshot.cwd);
            let codex_title = super::codex::get_cached_codex_thread_title(&snapshot.thread_id);
            HistoryEntry {
                session_id: snapshot.thread_id,
                repo_root: None,
                worktree: None,
                tree: None,
                display: snapshot.display,
                timestamp: snapshot.updated_at_ms.max(snapshot.created_at_ms),
                project: snapshot.cwd,
                project_name,
                custom_title: None,
                codex_title,
                cursor_title: None,
                ai_title: None,
                provider: "codex".to_string(),
                surface: Some(snapshot.surface.as_str().to_string()),
                agent_kind: Some(snapshot.agent_kind.as_str().to_string()),
                source_gone: false,
            }
        })
        .collect()
}

/// Drop entries whose session JSONL has been removed (via `/clear`, Claude Code
/// cleanup, or manual deletion) so the HISTORY tab never surfaces rows that
/// would open an empty overlay. Optionally resolves the native custom and AI
/// titles via the mtime-cached title reader.
///
/// Exposed so tests can exercise the filter without touching `~/.claude`.
pub(crate) fn filter_and_enrich(
    entries: Vec<HistoryEntry>,
    projects_dir: &std::path::Path,
    enrich_titles: bool,
) -> Vec<HistoryEntry> {
    let mut encoded_cache: HashMap<String, PathBuf> = HashMap::new();
    entries
        .into_iter()
        .filter_map(|mut entry| {
            let project_dir = encoded_cache
                .entry(entry.project.clone())
                .or_insert_with(|| {
                    let encoded = super::detector::encode_path_for_matching(&entry.project);
                    projects_dir.join(encoded)
                });
            let session_file = project_dir.join(format!("{}.jsonl", entry.session_id));
            if !session_file.exists() {
                return None;
            }
            if enrich_titles {
                let titles =
                    super::adapters::claude_code::enrich::get_cached_native_titles(&session_file);
                if titles.custom.is_some() {
                    entry.custom_title = titles.custom;
                }
                entry.ai_title = titles.ai;
            }
            Some(entry)
        })
        .collect()
}

/// A single deep-search hit: session ID + first matching snippet (truncated).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeepSearchHit {
    pub session_id: String,
    /// Up to 200 chars of context around the first keyword match, from the matching line.
    pub snippet: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub modified: Option<String>,
    #[serde(default = "default_provider")]
    pub provider: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub surface: Option<String>,
    #[serde(default = "default_agent_kind")]
    pub agent_kind: String,
}

fn default_agent_kind() -> String {
    "root".to_string()
}

fn codex_snapshot_metadata(
    snapshot: &super::codex_archive::CodexRolloutSnapshot,
) -> (Option<String>, Option<String>) {
    let project_path = (!snapshot.cwd.is_empty()).then(|| snapshot.cwd.clone());
    let timestamp_ms = snapshot.updated_at_ms.max(snapshot.created_at_ms);
    let modified = (timestamp_ms > 0)
        .then(|| chrono::DateTime::from_timestamp_millis(timestamp_ms as i64))
        .flatten()
        .map(|datetime| datetime.to_rfc3339())
        .or_else(|| {
            std::fs::metadata(&snapshot.path)
                .and_then(|metadata| metadata.modified())
                .ok()
                .map(|time| {
                    let datetime: chrono::DateTime<chrono::Utc> = time.into();
                    datetime.to_rfc3339()
                })
        });
    (project_path, modified)
}

/// Returns true if `haystack` contains `needle` according to the given mode flags.
/// - `case_sensitive = false`: both sides are lowercased (haystack is assumed pre-lowered when passed in).
/// - `whole_word = true`: the match must be flanked by non-alphanumeric chars (or the string ends).
pub(crate) fn phrase_match(haystack: &str, needle: &str, whole_word: bool) -> bool {
    if needle.is_empty() {
        return false;
    }
    if !whole_word {
        return haystack.contains(needle);
    }
    let nlen = needle.len();
    let mut start = 0usize;
    while let Some(rel) = haystack[start..].find(needle) {
        let pos = start + rel;
        // `pos` from str::find is always on a char boundary.
        let before_ok = haystack[..pos]
            .chars()
            .next_back()
            .is_none_or(|c| !c.is_alphanumeric());
        let after_ok = haystack[pos + nlen..]
            .chars()
            .next()
            .is_none_or(|c| !c.is_alphanumeric());
        if before_ok && after_ok {
            return true;
        }
        start = pos + 1;
    }
    false
}

/// Extract a short snippet from `text` centred around the first occurrence of the query.
/// `query_norm` is the case-normalised query (lowercased if case-insensitive, original if
/// case-sensitive). `text_norm` is the matching-form of `text`.
/// Returns at most 200 characters with the match roughly in the middle.
pub(crate) fn extract_snippet(text: &str, text_norm: &str, query_norm: &str) -> String {
    if query_norm.is_empty() {
        return text.chars().take(200).collect();
    }
    let Some(pos) = text_norm.find(query_norm) else {
        return text.chars().take(200).collect();
    };
    let word_len = query_norm.len();
    let half = 80usize;
    let start = pos.saturating_sub(half);
    let end = (pos + word_len + half).min(text.len());
    // Align to char boundaries
    let start = text
        .char_indices()
        .map(|(i, _)| i)
        .rfind(|&i| i <= start)
        .unwrap_or(0);
    let end = text
        .char_indices()
        .map(|(i, _)| i)
        .chain(std::iter::once(text.len()))
        .find(|&i| i >= end)
        .unwrap_or(text.len());

    let mut snippet = String::new();
    if start > 0 {
        snippet.push('…');
    }
    snippet.push_str(&text[start..end]);
    if end < text.len() {
        snippet.push('…');
    }
    snippet
}

/// Extract plain text content from a user or assistant JSONL line.
/// Returns `None` for metadata lines (summary, file-history-snapshot, etc.).
/// For user entries: returns the prompt string (skips tool-result arrays).
/// For assistant entries: concatenates all `text` content blocks.
fn extract_message_text(line: &str) -> Option<String> {
    use serde_json::Value;
    let obj: Value = serde_json::from_str(line).ok()?;
    let msg_type = obj.get("type").and_then(|v| v.as_str())?;

    match msg_type {
        "user" => {
            let content = obj.get("message")?.get("content")?;
            match content {
                Value::String(s) => Some(s.clone()),
                // Array content = tool results — not user-typed text, skip
                _ => None,
            }
        }
        "assistant" => {
            let blocks = obj.get("message")?.get("content")?.as_array()?;
            let text: String = blocks
                .iter()
                .filter_map(|b| {
                    if b.get("type").and_then(|t| t.as_str()) == Some("text") {
                        b.get("text")
                            .and_then(|t| t.as_str())
                            .map(|s| s.to_string())
                    } else {
                        None
                    }
                })
                .collect::<Vec<_>>()
                .join(" ");
            if text.is_empty() {
                None
            } else {
                Some(text)
            }
        }
        _ => None,
    }
}

/// Search all session JSONL files under ~/.claude/projects/ for a query.
///
/// Matches the query as a literal substring (phrase match). When
/// `case_sensitive` is false the comparison is lowercased; when `whole_word`
/// is true the match must be flanked by non-alphanumeric chars.
/// Runs file reads concurrently using threads.
pub fn deep_search(
    query: &str,
    case_sensitive: bool,
    whole_word: bool,
) -> Result<Vec<DeepSearchHit>, String> {
    let home_dir = dirs::home_dir().ok_or("Failed to get home directory")?;
    deep_search_under(&home_dir, query, case_sensitive, whole_word)
}

pub fn deep_search_under(
    home_dir: &Path,
    query: &str,
    case_sensitive: bool,
    whole_word: bool,
) -> Result<Vec<DeepSearchHit>, String> {
    deep_search_with(
        super::adapters::registry(),
        home_dir,
        query,
        case_sensitive,
        whole_word,
    )
}

/// One deep search, as each provider's adapter receives it.
pub struct SearchQuery<'a> {
    /// The query as typed.
    pub raw: &'a str,
    /// The query to match: lowercased unless `case_sensitive`. Not empty.
    pub norm: &'a str,
    pub case_sensitive: bool,
    pub whole_word: bool,
}

/// [`deep_search_under`] over the providers of `registry` with the
/// `history` capability, sorted by provider key, then session id.
pub(crate) fn deep_search_with(
    registry: &super::adapters::Registry,
    home_dir: &Path,
    query: &str,
    case_sensitive: bool,
    whole_word: bool,
) -> Result<Vec<DeepSearchHit>, String> {
    let query_norm = if case_sensitive {
        query.to_string()
    } else {
        query.to_lowercase()
    };
    if query_norm.is_empty() {
        return Ok(vec![]);
    }
    let search = SearchQuery {
        raw: query,
        norm: &query_norm,
        case_sensitive,
        whole_word,
    };
    // The providers are searched at the same time and joined in their
    // order, so the result is the one a search of each in turn gives.
    let adapters: Vec<_> = registry
        .adapters()
        .filter(|a| a.capabilities().history)
        .collect();
    let search = &search;
    let found: Vec<Result<Vec<DeepSearchHit>, String>> = std::thread::scope(|scope| {
        let running: Vec<_> = adapters
            .iter()
            .map(|adapter| scope.spawn(move || adapter.search(home_dir, search)))
            .collect();
        running
            .into_iter()
            .map(|handle| {
                handle
                    .join()
                    .unwrap_or_else(|_| Err("a search thread panicked".to_string()))
            })
            .collect()
    });
    let mut result = Vec::new();
    for hits in found {
        result.extend(hits?);
    }
    result.sort_by(|left, right| {
        left.provider
            .cmp(&right.provider)
            .then_with(|| left.session_id.cmp(&right.session_id))
    });

    Ok(result)
}

/// Claude Code's deep search: every transcript under `~/.claude/projects/`,
/// user and assistant text only, read on threads.
pub(crate) fn claude_deep_search(
    home_dir: &Path,
    search: &SearchQuery<'_>,
) -> Result<Vec<DeepSearchHit>, String> {
    let projects_dir = home_dir.join(".claude").join("projects");
    let (case_sensitive, whole_word) = (search.case_sensitive, search.whole_word);
    let query_norm = search.norm.to_string();

    // Collect all candidate JSONL file paths
    let mut candidates: Vec<(String, std::path::PathBuf)> = Vec::new();
    if let Ok(project_entries) = std::fs::read_dir(&projects_dir) {
        for project_entry in project_entries.flatten() {
            let project_path = project_entry.path();
            if !project_path.is_dir() {
                continue;
            }
            if let Ok(files) = std::fs::read_dir(&project_path) {
                for file_entry in files.flatten() {
                    let file_path = file_entry.path();
                    if file_path.extension().and_then(|e| e.to_str()) == Some("jsonl") {
                        if let Some(stem) = file_path.file_stem().and_then(|s| s.to_str()) {
                            // Skip agent-* sidechains and non-UUID files
                            if !stem.starts_with("agent-") && stem.contains('-') {
                                candidates.push((stem.to_string(), file_path));
                            }
                        }
                    }
                }
            }
        }
    }

    // Search the files on a few threads. A file whose bytes cannot hold the
    // query is not parsed (`RawFilter`).
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Mutex;
    let matched: Mutex<Vec<DeepSearchHit>> = Mutex::new(Vec::new());
    let filter = RawFilter::for_query(&query_norm, case_sensitive);
    let next = AtomicUsize::new(0);
    let workers = std::thread::available_parallelism()
        .map_or(4, usize::from)
        .clamp(1, SEARCH_WORKERS_MAX)
        .min(candidates.len().max(1));
    std::thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| {
                while let Some((session_id, path)) =
                    candidates.get(next.fetch_add(1, Ordering::Relaxed))
                {
                    // An unreadable file is skipped here as it is below.
                    if filter
                        .as_ref()
                        .is_some_and(|f| !f.may_hold_file(path).unwrap_or(false))
                    {
                        continue;
                    }
                    if let Some(snippet) = first_matching_snippet_in_file(
                        path,
                        &query_norm,
                        case_sensitive,
                        whole_word,
                    ) {
                        matched.lock().unwrap().push(DeepSearchHit {
                            session_id: session_id.clone(),
                            snippet,
                            project_path: None,
                            modified: None,
                            provider: default_provider(),
                            surface: Some("claudeCode".to_string()),
                            agent_kind: default_agent_kind(),
                        });
                    }
                }
            });
        }
    });
    matched
        .into_inner()
        .map_err(|e| format!("Mutex poisoned: {e}"))
}

/// Files of one deep search read at once.
const SEARCH_WORKERS_MAX: usize = 8;

/// The snippet of the first user or assistant message of a Claude Code
/// transcript that holds `query_norm`. Only message text is searched:
/// metadata entries (summary, file-history-snapshot, ...) carry fields
/// like sessionId, cwd and gitBranch that would match most queries.
#[cfg(test)]
fn first_matching_snippet(
    content: &str,
    query_norm: &str,
    case_sensitive: bool,
    whole_word: bool,
) -> Option<String> {
    content
        .lines()
        .find_map(|line| line_snippet(line, query_norm, case_sensitive, whole_word))
        .flatten()
}

/// `Some` when the message of this transcript line holds `query_norm`:
/// its snippet, or `None` inside when the snippet is empty. The first
/// message that matches decides for the file.
fn line_snippet(
    line: &str,
    query_norm: &str,
    case_sensitive: bool,
    whole_word: bool,
) -> Option<Option<String>> {
    let text = extract_message_text(line)?;
    let norm = if case_sensitive {
        std::borrow::Cow::Borrowed(text.as_str())
    } else {
        std::borrow::Cow::Owned(text.to_lowercase())
    };
    if !phrase_match(&norm, query_norm, whole_word) {
        return None;
    }
    let snippet = extract_snippet(&text, &norm, query_norm);
    Some((!snippet.is_empty()).then_some(snippet))
}

/// [`first_matching_snippet`] of the transcript at `path`, read a line at
/// a time so a large file is never in memory whole. A file that cannot be
/// read or is not UTF-8 to its end gives `None`, as it did when the file
/// was read whole first: the lines after the match are still read.
fn first_matching_snippet_in_file(
    path: &Path,
    query_norm: &str,
    case_sensitive: bool,
    whole_word: bool,
) -> Option<String> {
    use std::io::BufRead;
    let file = std::fs::File::open(path).ok()?;
    let mut found: Option<Option<String>> = None;
    for line in std::io::BufReader::with_capacity(1 << 16, file).lines() {
        let line = line.ok()?;
        if found.is_none() {
            found = line_snippet(&line, query_norm, case_sensitive, whole_word);
        }
    }
    found.flatten()
}

/// How much of a file [`RawFilter::may_hold_file`] reads at a time.
const RAW_FILTER_CHUNK: usize = 1 << 20;

/// A test on a record file's raw bytes that is true whenever one of its
/// messages can hold the query, so a file it rejects needs no parsing.
/// Most files of a search hold no match, and parsing every line of every
/// file was nearly all of a search's time.
///
/// It looks for one piece of the query: the longest run of characters that
/// a JSON string holds as they are (letters, digits, some punctuation, and
/// characters of scripts without case such as Chinese). A run has no
/// space, because the text blocks of one message are joined with a space
/// that no file holds. Bytes that could hide the piece make the file pass:
/// a character whose lower case is an ASCII letter (the Kelvin sign, the
/// dotted capital I), any `\u` escape of a printable ASCII character, and
/// for a piece outside ASCII any `\u` escape of a character outside ASCII.
pub(crate) struct RawFilter {
    matcher: regex::bytes::Regex,
    /// The most bytes one match can have.
    longest: usize,
}

impl RawFilter {
    /// The filter for a query as it is matched (`norm`: lowercased unless
    /// `case_sensitive`). `None` when no piece of it can be looked for.
    pub(crate) fn for_query(norm: &str, case_sensitive: bool) -> Option<Self> {
        fn plain(c: char) -> bool {
            if c.is_ascii() {
                return c.is_ascii_alphanumeric() || "-_.,:;!?()[]{}@#$%^*+=~|".contains(c);
            }
            // No case in either direction, and never escaped by a writer
            // that keeps other characters as they are.
            !c.is_control()
                && !c.is_lowercase()
                && !c.is_uppercase()
                && c.to_lowercase().eq(std::iter::once(c))
                && c.to_uppercase().eq(std::iter::once(c))
                && !matches!(c, '\u{2028}' | '\u{2029}' | '\u{feff}')
                && !('\u{e000}'..='\u{f8ff}').contains(&c)
        }
        let piece = norm
            .split(|c: char| !plain(c))
            .max_by_key(|run| run.len())
            .filter(|run| run.len() >= 2)?;
        let mut pattern = String::from(if case_sensitive { "(?:" } else { "(?i:" });
        for byte in piece.bytes() {
            pattern.push_str(&format!("\\x{byte:02x}"));
        }
        pattern.push(')');
        if !case_sensitive {
            if piece.contains('k') {
                pattern.push_str("|\\xe2\\x84\\xaa|\\\\u212[aA]");
            }
            if piece.contains('i') {
                pattern.push_str("|\\xc4\\xb0|\\\\u0130");
            }
        }
        if piece.is_ascii() {
            // A writer may escape any character: `re\u0074ry` is `retry`.
            // No harness does for printable ASCII, so such a file is rare
            // and is simply parsed.
            pattern.push_str("|\\\\u00[2-7][0-9a-fA-F]");
        }
        if !piece.is_ascii() {
            // Any escaped character from U+0080 up.
            pattern.push_str(concat!(
                "|\\\\u(?:[1-9a-fA-F][0-9a-fA-F]{3}",
                "|0[1-9a-fA-F][0-9a-fA-F]{2}",
                "|00[89a-fA-F][0-9a-fA-F])"
            ));
        }
        let matcher = regex::bytes::RegexBuilder::new(&pattern)
            .unicode(false)
            .build()
            .ok()?;
        // The piece, or one of the short sequences added above.
        let longest = piece.len().max(8);
        Some(Self { matcher, longest })
    }

    /// Whether a message of the file with these bytes can hold the query.
    #[cfg(test)]
    pub(crate) fn may_hold(&self, bytes: &[u8]) -> bool {
        self.matcher.is_match(bytes)
    }

    /// [`may_hold`](Self::may_hold) for the file at `path`, read a piece
    /// at a time so a transcript of a gigabyte is never in memory whole.
    /// Each piece starts with the end of the one before, so a match across
    /// two pieces is seen.
    pub(crate) fn may_hold_file(&self, path: &Path) -> std::io::Result<bool> {
        self.may_hold_reader(std::fs::File::open(path)?, RAW_FILTER_CHUNK)
    }

    /// [`may_hold_file`](Self::may_hold_file) for a Codex rollout, plain or
    /// compressed.
    fn may_hold_rollout(&self, path: &Path) -> std::io::Result<bool> {
        self.may_hold_reader(super::rollout_file::open(path)?, RAW_FILTER_CHUNK)
    }

    fn may_hold_reader(
        &self,
        mut reader: impl std::io::Read,
        chunk: usize,
    ) -> std::io::Result<bool> {
        let keep = self.longest.saturating_sub(1);
        let mut buffer = vec![0u8; keep + chunk.max(1)];
        let mut held = 0usize;
        loop {
            let read = match reader.read(&mut buffer[held..]) {
                Ok(0) => return Ok(false),
                Ok(read) => read,
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(error) => return Err(error),
            };
            let filled = held + read;
            if self.matcher.is_match(&buffer[..filled]) {
                return Ok(true);
            }
            let start = filled.saturating_sub(keep);
            buffer.copy_within(start..filled, 0);
            held = filled - start;
        }
    }
}

/// The Codex threads of the archive listing with a rollout whose bytes can
/// hold the query. A rollout that cannot be read counts as one that can,
/// since the search then falls back on the text kept for it.
fn codex_threads_that_may_hold(
    home_dir: &Path,
    filter: &RawFilter,
) -> std::collections::HashSet<String> {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let listing: Vec<_> = super::codex_archive::load_default_listing(home_dir)
        .into_iter()
        .filter(|snapshot| !snapshot.is_internal())
        .collect();
    let found = std::sync::Mutex::new(std::collections::HashSet::new());
    let next = AtomicUsize::new(0);
    let workers = std::thread::available_parallelism()
        .map_or(4, usize::from)
        .clamp(1, SEARCH_WORKERS_MAX)
        .min(listing.len().max(1));
    std::thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| {
                while let Some(snapshot) = listing.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let may_hold = snapshot
                        .rollout_paths()
                        .any(|path| filter.may_hold_rollout(path).unwrap_or(true));
                    if may_hold {
                        found.lock().unwrap().insert(snapshot.thread_id.clone());
                    }
                }
            });
        }
    });
    found.into_inner().unwrap_or_default()
}

/// Codex's deep search: the rollouts of the archive listing (internal
/// threads excluded), on up to four threads.
pub(crate) fn codex_deep_search(
    home_dir: &Path,
    search: &SearchQuery<'_>,
) -> Result<Vec<DeepSearchHit>, String> {
    use std::sync::{Arc, Mutex};
    let (case_sensitive, whole_word) = (search.case_sensitive, search.whole_word);
    let query_norm = Arc::new(search.norm.to_string());
    // The threads whose rollouts can hold the query, from the listing and
    // the rollouts' bytes (`RawFilter`). The message text, which is most of
    // the archive cache, is loaded only when there is such a thread.
    let may_match = RawFilter::for_query(search.norm, case_sensitive)
        .map(|filter| codex_threads_that_may_hold(home_dir, &filter));
    if may_match.as_ref().is_some_and(|threads| threads.is_empty()) {
        return Ok(Vec::new());
    }
    let codex_snapshots: Vec<_> = super::codex_archive::load_default_snapshots(home_dir)
        .into_iter()
        .filter(|snapshot| !snapshot.is_internal())
        .filter(|snapshot| {
            may_match
                .as_ref()
                .is_none_or(|threads| threads.contains(&snapshot.thread_id))
        })
        .collect();
    let codex_matched: Arc<Mutex<Vec<DeepSearchHit>>> = Arc::new(Mutex::new(Vec::new()));
    let candidates = Arc::new(codex_snapshots);
    let next = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let worker_count = candidates.len().min(4);
    let handles: Vec<_> = (0..worker_count)
        .map(|_| {
            let candidates = Arc::clone(&candidates);
            let next = Arc::clone(&next);
            let matched = Arc::clone(&codex_matched);
            let query_norm = Arc::clone(&query_norm);
            std::thread::spawn(move || loop {
                let index = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                let Some(snapshot) = candidates.get(index) else {
                    break;
                };
                if let Some(text) = super::codex_archive::search_rollout(
                    snapshot,
                    query_norm.as_str(),
                    case_sensitive,
                    whole_word,
                    phrase_match,
                ) {
                    let normalized = if case_sensitive {
                        text.clone()
                    } else {
                        text.to_lowercase()
                    };
                    let snippet = extract_snippet(&text, &normalized, query_norm.as_str());
                    if !snippet.is_empty() {
                        let (project_path, modified) = codex_snapshot_metadata(snapshot);
                        matched.lock().unwrap().push(DeepSearchHit {
                            session_id: snapshot.thread_id.clone(),
                            snippet,
                            project_path,
                            modified,
                            provider: "codex".to_string(),
                            surface: Some(snapshot.surface.as_str().to_string()),
                            agent_kind: snapshot.agent_kind.as_str().to_string(),
                        });
                    }
                }
            })
        })
        .collect();
    for handle in handles {
        let _ = handle.join();
    }
    let result = Arc::try_unwrap(codex_matched)
        .map_err(|_| "Codex search Arc unwrap failed")?
        .into_inner()
        .map_err(|error| format!("Codex search mutex poisoned: {error}"))?;
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_history_jsonl_empty() {
        let result = parse_history_jsonl("");
        assert!(result.is_empty());
    }

    #[test]
    fn test_parse_history_jsonl_single_entry() {
        let jsonl = r#"{"display":"Hello world","timestamp":1000,"project":"/Users/you/myproject","sessionId":"abc-123"}"#;
        let result = parse_history_jsonl(jsonl);
        assert_eq!(result.len(), 1);
        assert_eq!(result[0].session_id, "abc-123");
        assert_eq!(result[0].display, "Hello world");
        assert_eq!(result[0].project_name, "myproject");
        assert_eq!(result[0].timestamp, 1000);
    }

    #[test]
    fn test_parse_history_jsonl_deduplicates_by_session_id() {
        let jsonl = concat!(
            r#"{"display":"First prompt","timestamp":1000,"project":"/p/proj","sessionId":"abc"}"#,
            "\n",
            r#"{"display":"Second prompt","timestamp":2000,"project":"/p/proj","sessionId":"abc"}"#,
        );
        let result = parse_history_jsonl(jsonl);
        assert_eq!(result.len(), 1);
        // Display shows latest prompt, timestamp reflects last activity
        assert_eq!(result[0].display, "Second prompt");
        assert_eq!(result[0].timestamp, 2000);
    }

    #[test]
    fn test_parse_history_jsonl_sorted_newest_first() {
        let jsonl = concat!(
            r#"{"display":"Old","timestamp":1000,"project":"/p/a","sessionId":"aaa"}"#,
            "\n",
            r#"{"display":"New","timestamp":3000,"project":"/p/b","sessionId":"bbb"}"#,
            "\n",
            r#"{"display":"Mid","timestamp":2000,"project":"/p/c","sessionId":"ccc"}"#,
        );
        let result = parse_history_jsonl(jsonl);
        assert_eq!(result.len(), 3);
        assert_eq!(result[0].timestamp, 3000);
        assert_eq!(result[1].timestamp, 2000);
        assert_eq!(result[2].timestamp, 1000);
    }

    #[test]
    fn test_parse_history_jsonl_skips_empty_session_id() {
        let jsonl = concat!(
            r#"{"display":"No session","timestamp":1000,"project":"/p/a","sessionId":""}"#,
            "\n",
            r#"{"display":"Has session","timestamp":2000,"project":"/p/b","sessionId":"valid-id"}"#,
        );
        let result = parse_history_jsonl(jsonl);
        assert_eq!(result.len(), 1);
        assert_eq!(result[0].session_id, "valid-id");
    }

    #[test]
    fn test_parse_history_jsonl_skips_malformed_lines() {
        let jsonl = "not json at all\n{\"display\":\"ok\",\"timestamp\":1,\"project\":\"/p\",\"sessionId\":\"s1\"}";
        let result = parse_history_jsonl(jsonl);
        assert_eq!(result.len(), 1);
    }

    #[test]
    fn test_extract_message_text_user_prompt() {
        let line = r#"{"type":"user","uuid":"u1","timestamp":"2025-01-01T00:00:00Z","message":{"role":"user","content":"Hello world"}}"#;
        assert_eq!(extract_message_text(line), Some("Hello world".to_string()));
    }

    #[test]
    fn test_extract_message_text_user_tool_result_skipped() {
        // Tool-result arrays should be skipped (not user-typed text)
        let line = r#"{"type":"user","uuid":"u1","timestamp":"2025-01-01T00:00:00Z","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"x","content":"result"}]}}"#;
        assert_eq!(extract_message_text(line), None);
    }

    #[test]
    fn test_extract_message_text_assistant() {
        let line = r#"{"type":"assistant","uuid":"a1","timestamp":"2025-01-01T00:00:00Z","message":{"role":"assistant","model":"claude","id":"m1","content":[{"type":"text","text":"Sure, I can help."}]}}"#;
        assert_eq!(
            extract_message_text(line),
            Some("Sure, I can help.".to_string())
        );
    }

    #[test]
    fn test_extract_message_text_metadata_skipped() {
        // Summary/metadata lines should return None
        let line = r#"{"type":"summary","summary":"A session","leafUuid":"x","sessionId":"abc","cwd":"/home"}"#;
        assert_eq!(extract_message_text(line), None);
    }

    #[test]
    fn test_project_name_derived_from_path() {
        let jsonl = r#"{"display":"x","timestamp":1,"project":"/Users/you/Documents/GitHub/c9watch","sessionId":"s1"}"#;
        let result = parse_history_jsonl(jsonl);
        assert_eq!(result[0].project_name, "c9watch");
    }

    #[test]
    fn test_filter_and_enrich_drops_missing_jsonl() {
        use std::fs;
        let tmp = tempfile::tempdir().expect("tempdir");
        let projects_dir = tmp.path();

        // Two entries share the same project. Create JSONL for the first only.
        let project = "/p/myproj";
        let encoded = super::super::detector::encode_path_for_matching(project);
        let project_dir = projects_dir.join(&encoded);
        fs::create_dir_all(&project_dir).unwrap();
        fs::write(project_dir.join("keep-sid.jsonl"), "").unwrap();
        // Deliberately do not create drop-sid.jsonl.

        let entries = vec![
            HistoryEntry {
                session_id: "keep-sid".into(),
                repo_root: None,
                worktree: None,
                tree: None,
                display: "kept".into(),
                timestamp: 2,
                project: project.into(),
                project_name: "myproj".into(),
                custom_title: None,
                codex_title: None,
                cursor_title: None,
                ai_title: None,
                provider: default_provider(),
                surface: None,
                agent_kind: None,
                source_gone: false,
            },
            HistoryEntry {
                session_id: "drop-sid".into(),
                repo_root: None,
                worktree: None,
                tree: None,
                display: "cleared".into(),
                timestamp: 1,
                project: project.into(),
                project_name: "myproj".into(),
                custom_title: None,
                codex_title: None,
                cursor_title: None,
                ai_title: None,
                provider: default_provider(),
                surface: None,
                agent_kind: None,
                source_gone: false,
            },
        ];

        let out = filter_and_enrich(entries, projects_dir, false);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].session_id, "keep-sid");
    }

    #[test]
    fn test_filter_and_enrich_reads_native_custom_and_ai_titles() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let project = "/p/titled";
        let encoded = super::super::detector::encode_path_for_matching(project);
        let project_dir = tmp.path().join(&encoded);
        std::fs::create_dir_all(&project_dir).unwrap();
        std::fs::write(
            project_dir.join("ai-only.jsonl"),
            r#"{"type":"ai-title","aiTitle":"generated","sessionId":"ai-only"}"#,
        )
        .unwrap();
        std::fs::write(
            project_dir.join("both.jsonl"),
            concat!(
                r#"{"type":"ai-title","aiTitle":"generated too","sessionId":"both"}"#,
                "\n",
                r#"{"type":"custom-title","customTitle":"renamed","sessionId":"both"}"#,
            ),
        )
        .unwrap();
        let entry = |session_id: &str| HistoryEntry {
            session_id: session_id.into(),
            repo_root: None,
            worktree: None,
            tree: None,
            display: "prompt".into(),
            timestamp: 1,
            project: project.into(),
            project_name: "titled".into(),
            custom_title: None,
            codex_title: None,
            cursor_title: None,
            ai_title: None,
            provider: default_provider(),
            surface: None,
            agent_kind: None,
            source_gone: false,
        };

        let out = filter_and_enrich(vec![entry("ai-only"), entry("both")], tmp.path(), true);
        assert_eq!(out[0].custom_title, None);
        assert_eq!(out[0].ai_title.as_deref(), Some("generated"));
        assert_eq!(out[1].custom_title.as_deref(), Some("renamed"));
        assert_eq!(out[1].ai_title.as_deref(), Some("generated too"));
    }

    #[test]
    fn test_filter_and_enrich_drops_all_when_projects_dir_empty() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let entries = vec![HistoryEntry {
            session_id: "orphan".into(),
            repo_root: None,
            worktree: None,
            tree: None,
            display: "x".into(),
            timestamp: 1,
            project: "/p/gone".into(),
            project_name: "gone".into(),
            custom_title: None,
            codex_title: None,
            cursor_title: None,
            ai_title: None,
            provider: default_provider(),
            surface: None,
            agent_kind: None,
            source_gone: false,
        }];
        let out = filter_and_enrich(entries, tmp.path(), false);
        assert!(out.is_empty());
    }

    #[test]
    fn codex_history_includes_app_cli_and_normal_subagents_but_not_guardians() {
        let home = tempfile::tempdir().unwrap();
        let sessions = home.path().join(".codex/sessions/2026/07/13");
        std::fs::create_dir_all(&sessions).unwrap();
        let fixtures = [
            (
                "app.jsonl",
                r#"{"timestamp":"2026-07-13T01:00:00Z","type":"session_meta","payload":{"id":"app-history","cwd":"/tmp/app","source":"vscode","originator":"Codex Desktop"}}
{"timestamp":"2026-07-13T01:01:00Z","type":"event_msg","payload":{"type":"user_message","message":"app request"}}"#,
            ),
            (
                "cli.jsonl",
                r#"{"timestamp":"2026-07-13T02:00:00Z","type":"session_meta","payload":{"id":"cli-history","cwd":"/tmp/cli","source":"cli","originator":"codex-tui"}}
{"timestamp":"2026-07-13T02:01:00Z","type":"event_msg","payload":{"type":"user_message","message":"cli request"}}"#,
            ),
            (
                "child.jsonl",
                r#"{"timestamp":"2026-07-13T03:00:00Z","type":"session_meta","payload":{"id":"child-history","cwd":"/tmp/app","originator":"Codex Desktop","source":{"subagent":{"thread_spawn":{"parent_thread_id":"app-history","depth":1}}}}}"#,
            ),
            (
                "guardian.jsonl",
                r#"{"timestamp":"2026-07-13T04:00:00Z","type":"session_meta","payload":{"id":"guardian-history","cwd":"/tmp/app","originator":"Codex Desktop","source":{"subagent":{"other":"guardian"}}}}"#,
            ),
        ];
        for (name, content) in fixtures {
            std::fs::write(sessions.join(name), content).unwrap();
        }

        let entries = codex_history_entries(home.path());
        assert_eq!(entries.len(), 3);
        let app = entries
            .iter()
            .find(|entry| entry.session_id == "app-history")
            .unwrap();
        assert_eq!(app.provider, "codex");
        assert_eq!(app.surface.as_deref(), Some("app"));
        assert_eq!(app.display, "app request");
        let cli = entries
            .iter()
            .find(|entry| entry.session_id == "cli-history")
            .unwrap();
        assert_eq!(cli.surface.as_deref(), Some("cli"));
        assert_eq!(cli.display, "cli request");
        assert!(entries
            .iter()
            .any(|entry| entry.agent_kind.as_deref() == Some("subagent")));
        assert!(!entries
            .iter()
            .any(|entry| entry.session_id == "guardian-history"));
    }

    // ── phrase_match ────────────────────────────────────────────────

    #[test]
    fn test_phrase_match_substring_default() {
        // Plain substring — case-insensitive caller lowercases both sides.
        assert!(phrase_match(
            "hello claude code world",
            "claude code",
            false
        ));
        // Two words present but not as a phrase → no match
        assert!(!phrase_match(
            "claude is here and code is there",
            "claude code",
            false
        ));
    }

    #[test]
    fn test_phrase_match_case_sensitive_caller_controls_case() {
        // Helper itself is byte-level; the case_sensitive flag at the caller
        // decides whether to lowercase inputs. Verify that the raw compare
        // distinguishes case when caller does NOT lowercase.
        assert!(phrase_match("HELLO CLAUDE CODE", "CLAUDE CODE", false));
        assert!(!phrase_match("HELLO CLAUDE CODE", "claude code", false));
    }

    #[test]
    fn test_phrase_match_whole_word() {
        // whole-word ON: "cat" must not match "concatenate"
        assert!(!phrase_match("the concatenate function", "cat", true));
        assert!(phrase_match("the cat sat on the mat", "cat", true));
        // Edge of string
        assert!(phrase_match("cat", "cat", true));
        assert!(phrase_match("cat.", "cat", true));
        assert!(phrase_match(".cat", "cat", true));
        // Numeric boundary also counts as alphanumeric
        assert!(!phrase_match("cats123", "cats", true));
    }

    #[test]
    fn test_phrase_match_empty_needle_false() {
        assert!(!phrase_match("anything", "", false));
        assert!(!phrase_match("anything", "", true));
    }

    #[test]
    fn test_phrase_match_multiple_occurrences_with_whole_word() {
        // Earlier occurrence is a non-boundary hit; later one is a match.
        assert!(phrase_match("catalog, then cat", "cat", true));
    }
}

#[cfg(test)]
mod raw_filter_tests {
    use super::*;

    fn user(text: &str) -> String {
        serde_json::json!({"type": "user", "message": {"role": "user", "content": text}})
            .to_string()
    }

    fn assistant(blocks: &[&str]) -> String {
        let content: Vec<_> = blocks
            .iter()
            .map(|text| serde_json::json!({"type": "text", "text": text}))
            .collect();
        serde_json::json!({"type": "assistant", "message": {"role": "assistant", "content": content}})
            .to_string()
    }

    fn tool_result(text: &str) -> String {
        serde_json::json!({"type": "user", "message": {"role": "user", "content": [
            {"type": "tool_result", "tool_use_id": "t1", "content": text}
        ]}})
        .to_string()
    }

    /// The sessions a search finds, with and without the raw filter.
    fn found(files: &[(&str, String)], query: &str, case_sensitive: bool) -> Vec<String> {
        let home = tempfile::tempdir().unwrap();
        let project = home.path().join(".claude/projects/-p");
        std::fs::create_dir_all(&project).unwrap();
        for (id, content) in files {
            std::fs::write(project.join(format!("{id}.jsonl")), content).unwrap();
        }
        let norm = if case_sensitive {
            query.to_string()
        } else {
            query.to_lowercase()
        };
        let mut unfiltered: Vec<String> = files
            .iter()
            .filter(|(_, content)| {
                first_matching_snippet(content, &norm, case_sensitive, false).is_some()
            })
            .map(|(id, _)| id.to_string())
            .collect();
        unfiltered.sort();
        let search = SearchQuery {
            raw: query,
            norm: &norm,
            case_sensitive,
            whole_word: false,
        };
        let mut hits: Vec<String> = claude_deep_search(home.path(), &search)
            .unwrap()
            .into_iter()
            .map(|hit| hit.session_id)
            .collect();
        hits.sort();
        assert_eq!(hits, unfiltered, "query {query:?}");
        hits
    }

    #[test]
    fn the_filter_never_hides_a_file_the_search_would_match() {
        let files = [
            ("a-plain", format!("{}\n", user("please retry the upload"))),
            ("b-upper", format!("{}\n", user("Please RETRY The Upload"))),
            // The two text blocks are joined with a space the file lacks.
            ("c-blocks", format!("{}\n", assistant(&["first retry", "the upload now"]))),
            // Only in a tool result: not message text.
            ("d-tool", format!("{}\n", tool_result("retry the upload"))),
            // The Kelvin sign lowercases to `k`, the dotted capital I to `i`.
            ("e-kelvin", format!("{}\n", user("size 12\u{212a}b bac\u{212a}up"))),
            ("f-dotted", format!("{}\n", user("\u{130}ndex rebuilt"))),
            ("g-cjk", format!("{}\n", user("幫我修正上傳的錯誤 retry"))),
            // The same text, written with escapes.
            ("h-escaped", "{\"type\":\"user\",\"message\":{\"role\":\"user\",\"content\":\"\\u4fee\\u6b63 done\"}}\n".to_string()),
            // An ASCII letter written as an escape.
            ("h2-ascii-escape", "{\"type\":\"user\",\"message\":{\"role\":\"user\",\"content\":\"please re\\u0074ry it\"}}\n".to_string()),
            ("i-quote", format!("{}\n", user("say \"retry\" and a\\b path"))),
            ("j-none", format!("{}\n", user("nothing to see"))),
            // Windows line ends, and a last line without one.
            ("k-crlf", format!("{}\r\n{}", user("first line"), user("retry at the end"))),
        ];
        let files: Vec<(&str, String)> = files.iter().map(|(id, c)| (*id, c.clone())).collect();

        assert_eq!(
            found(&files, "retry", false),
            [
                "a-plain",
                "b-upper",
                "c-blocks",
                "g-cjk",
                "h2-ascii-escape",
                "i-quote",
                "k-crlf"
            ]
        );
        assert_eq!(
            found(&files, "retry", true),
            [
                "a-plain",
                "c-blocks",
                "g-cjk",
                "h2-ascii-escape",
                "i-quote",
                "k-crlf"
            ]
        );
        assert_eq!(
            found(&files, "retry the upload", false),
            ["a-plain", "b-upper", "c-blocks"]
        );
        assert_eq!(found(&files, "backup", false), ["e-kelvin"]);
        assert_eq!(found(&files, "12kb", false), ["e-kelvin"]);
        // Its lower case is `i` and a combining dot, so only that matches.
        assert_eq!(found(&files, "index", false), Vec::<String>::new());
        assert_eq!(found(&files, "i\u{307}ndex", false), ["f-dotted"]);
        assert_eq!(found(&files, "\u{130}ndex", false), ["f-dotted"]);
        assert_eq!(found(&files, "修正", false), ["g-cjk", "h-escaped"]);
        assert_eq!(found(&files, "修正上傳", false), ["g-cjk"]);
        assert_eq!(found(&files, "\"retry\"", false), ["i-quote"]);
        assert_eq!(found(&files, "a\\b", false), ["i-quote"]);
        assert_eq!(found(&files, "no such text", false), Vec::<String>::new());
        assert_eq!(found(&files, "é", false), Vec::<String>::new());
    }

    #[test]
    fn a_codex_search_finds_the_same_threads_with_the_filter() {
        let home = tempfile::tempdir().unwrap();
        let day = home.path().join(".codex/sessions/2026/07/13");
        std::fs::create_dir_all(&day).unwrap();
        let rollout = |id: &str, message: serde_json::Value| {
            let lines = [
                serde_json::json!({"timestamp": "2026-07-13T01:00:00Z", "type": "session_meta",
                    "payload": {"id": id, "cwd": "/tmp/p", "source": "cli", "originator": "codex-tui"}}),
                message,
            ];
            let text: Vec<String> = lines.iter().map(|line| line.to_string()).collect();
            std::fs::write(
                day.join(format!("rollout-2026-07-13T01-00-00-{id}.jsonl")),
                text.join("\n"),
            )
            .unwrap();
        };
        rollout(
            "t-event",
            serde_json::json!({"timestamp": "2026-07-13T01:01:00Z", "type": "event_msg",
                "payload": {"type": "user_message", "message": "Please RETRY the upload"}}),
        );
        rollout(
            "t-parts",
            serde_json::json!({"timestamp": "2026-07-13T01:01:00Z", "type": "response_item",
                "payload": {"type": "message", "role": "assistant", "content": [
                    {"type": "output_text", "text": "修正 first"},
                    {"type": "output_text", "text": "retry later"}]}}),
        );
        rollout(
            "t-other",
            serde_json::json!({"timestamp": "2026-07-13T01:01:00Z", "type": "event_msg",
                "payload": {"type": "user_message", "message": "nothing here"}}),
        );
        let found = |query: &str| {
            let norm = query.to_lowercase();
            let search = SearchQuery {
                raw: query,
                norm: &norm,
                case_sensitive: false,
                whole_word: false,
            };
            let mut ids: Vec<String> = codex_deep_search(home.path(), &search)
                .unwrap()
                .into_iter()
                .map(|hit| hit.session_id)
                .collect();
            ids.sort();
            ids
        };
        assert_eq!(found("retry"), ["t-event", "t-parts"]);
        assert_eq!(found("retry the upload"), ["t-event"]);
        assert_eq!(found("修正"), ["t-parts"]);
        assert_eq!(found("nothing"), ["t-other"]);
        assert_eq!(found("absent text"), Vec::<String>::new());
        // No piece to look for: every thread is still searched.
        assert_eq!(found("e"), ["t-event", "t-other", "t-parts"]);
    }

    #[test]
    fn a_file_that_is_not_utf8_to_its_end_gives_no_hit() {
        let dir = tempfile::tempdir().unwrap();
        let good = dir.path().join("good.jsonl");
        let bad = dir.path().join("bad.jsonl");
        let line = format!("{}\n", user("please retry"));
        std::fs::write(&good, &line).unwrap();
        let mut bytes = line.clone().into_bytes();
        bytes.extend_from_slice(b"\xff\xfe not text\n");
        std::fs::write(&bad, bytes).unwrap();
        assert!(first_matching_snippet_in_file(&good, "retry", false, false).is_some());
        assert_eq!(
            first_matching_snippet_in_file(&bad, "retry", false, false),
            None
        );
        assert_eq!(
            first_matching_snippet_in_file(&dir.path().join("gone.jsonl"), "retry", false, false),
            None
        );
    }

    #[test]
    fn a_file_read_in_pieces_gives_the_answer_of_the_whole_file() {
        let texts = [
            "nothing to find in here at all",
            "the needle sits here: retry-upload and more text after it",
            "RETRY-UPLOAD at the very start",
            "at the very end retry-upload",
            "kelvin \u{212a} sign",
            "an escape \\u4fee\\u6b63 in the bytes",
        ];
        for query in ["retry-upload", "修正", "backup", "zz"] {
            let filter = RawFilter::for_query(query, false).unwrap();
            for text in texts {
                let whole = filter.may_hold(text.as_bytes());
                for chunk in [1, 2, 3, 5, 7, 16, 1024] {
                    let pieces = filter
                        .may_hold_reader(std::io::Cursor::new(text.as_bytes()), chunk)
                        .unwrap();
                    assert_eq!(pieces, whole, "{query:?} in {text:?} by {chunk}");
                }
            }
        }
    }

    #[test]
    fn the_filter_looks_for_the_longest_piece_that_is_stored_as_typed() {
        let holds = |query: &str, case_sensitive: bool, bytes: &str| {
            RawFilter::for_query(query, case_sensitive).map(|f| f.may_hold(bytes.as_bytes()))
        };
        assert_eq!(holds("upload", false, "the UPLOAD failed"), Some(true));
        assert_eq!(holds("upload", true, "the UPLOAD failed"), Some(false));
        assert_eq!(holds("upload", false, "nothing here"), Some(false));
        // The longest piece decides; the rest is left to the real match.
        assert_eq!(holds("a retry of", false, "one retry only"), Some(true));
        assert_eq!(holds("say \"retry\"", false, "retry"), Some(true));
        // A cased letter outside ASCII is not looked for as typed.
        assert_eq!(holds("été", false, "ÉTÉ"), None);
        assert_eq!(holds("café-bar", false, "CAFÉ-BAR"), Some(true));
        // Nothing to look for: every file is read.
        assert!(RawFilter::for_query("a", false).is_none());
        assert!(RawFilter::for_query("\" \"", false).is_none());
        // An escape of a character outside ASCII lets a CJK piece pass.
        assert_eq!(holds("修正", false, "plain ascii"), Some(false));
        assert_eq!(holds("修正", false, "\\u4fee\\u6b63"), Some(true));
        assert_eq!(holds("修正", false, "\\u001b[0m only"), Some(false));
    }
}
