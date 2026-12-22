//! The Claude Code card: status, prompt, counts, previews and titles read
//! from a Claude Code transcript, plus the live hook state. Moved out of
//! `session::enrichment` in M7.

use crate::claude_hooks::{HookSessionState, PendingPermission};
use crate::session::cache::{
    build_from_line_batches, refresh_incremental_entry, FileVersion, IncrementalEntry,
};
#[cfg(test)]
use crate::session::enrichment::enrich_detected_sessions;
use crate::session::enrichment::{
    base_session, truncate_string, with_certainty, EnrichContext, Session,
};
use crate::session::parser::parse_last_n_entries_from;
use crate::session::parser::NativeTitles;
use crate::session::permissions::PermissionChecker;
#[cfg(test)]
use crate::session::source::{AgentKind, SessionSurface};
use crate::session::source::{
    CliActivity, DetectedSession, SessionIdentity, SessionProvider, SourceHealth,
};
use crate::session::status::{
    determine_status_with, get_pending_tool_input_with, get_pending_tool_name_with,
};
use crate::session::{parse_sessions_index, SessionEntry, SessionStatus};
use chrono::{DateTime, Utc};
use std::collections::HashMap;
use std::fs::File;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Instant;

/// Cache for native titles, keyed by file path.
/// The stamp includes size and, on Unix, change time and inode.  Mtime alone
/// can be coarse or unchanged for an in-place rewrite, which would otherwise
/// let a stale title survive in the history view.
type NativeTitleStamp = FileVersion;

/// Stores the file stamp and cached title to avoid re-scanning JSONL files
/// every poll cycle while still falling back safely on weak metadata systems.
static NATIVE_TITLE_CACHE: LazyLock<Mutex<HashMap<std::path::PathBuf, CachedTitles>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

#[derive(Debug, Clone, PartialEq)]
struct CachedTitles {
    stamp: NativeTitleStamp,
    titles: NativeTitles,
    /// The offset after the last complete line of a large transcript, and
    /// the `prefix_guard_words` up to there: when it grew, only the new
    /// lines are read.
    resume: Option<(u64, Vec<u64>)>,
}

/// Transcripts from this size on are read on from [`CachedTitles::resume`].
const TITLES_RESUME_MIN_BYTES: u64 = 1024 * 1024;

fn titles_resume(file: &File, stamp: NativeTitleStamp) -> Option<(u64, Vec<u64>)> {
    if stamp.len < TITLES_RESUME_MIN_BYTES || !stamp.supports_unchanged_fast_path() {
        return None;
    }
    let offset = crate::session::cache::complete_lines_len(file, stamp.len).ok()?;
    let guard = crate::session::cache::prefix_guard_words(file, offset)?;
    Some((offset, guard))
}

/// The titles of a transcript that only grew since `cached`: the last entry
/// of each kind wins, so the lines before are not needed again. `None` when
/// it has to be read from its start.
fn titles_read_on(
    file: &File,
    stamp: NativeTitleStamp,
    cached: &CachedTitles,
) -> Option<(NativeTitles, bool)> {
    let (offset, guard) = cached.resume.as_ref()?;
    if !crate::session::cache::can_incrementally_read(cached.stamp, stamp)
        || crate::session::cache::prefix_guard_words(file, *offset).as_ref() != Some(guard)
    {
        return None;
    }
    let file = file.try_clone().ok()?;
    crate::session::parser::native_titles_after(file, *offset, cached.titles.clone()).ok()
}

/// Look up the native custom and AI titles for a session JSONL, using a strong
/// file stamp when the platform provides one and a safe re-scan otherwise.
pub(crate) fn get_cached_native_titles(path: &Path) -> NativeTitles {
    get_cached_native_titles_with(path, crate::session::parser::native_titles_from)
}

fn get_cached_native_titles_with(
    path: &Path,
    read_titles: impl FnOnce(File) -> std::io::Result<(NativeTitles, bool)>,
) -> NativeTitles {
    native_titles_cached(path, path, read_titles)
}

/// The native titles of the transcript at `path` (the cache key), read from
/// `source`: the path, or a pinned descriptor for it. The stamp and, on a
/// miss, the titles come from one open file, so a path that flips to
/// another file mid-read can't cache one file's titles under another's
/// stamp.
fn native_titles_cached(
    path: &Path,
    source: impl crate::session::cache::Source,
    read_titles: impl FnOnce(File) -> std::io::Result<(NativeTitles, bool)>,
) -> NativeTitles {
    let opened = source.open().ok();
    let stamp = opened
        .as_ref()
        .and_then(|f| FileVersion::from_metadata(&f.metadata().ok()?).ok());
    let (Some(file), Some(stamp)) = (opened, stamp) else {
        if let Ok(mut cache) = NATIVE_TITLE_CACHE.lock() {
            cache.remove(path);
        }
        return NativeTitles::default();
    };

    if let Ok(mut cache) = NATIVE_TITLE_CACHE.lock() {
        seed_titles_from_store(&mut cache);
        let cached = cache.get(path);
        if let Some(cached) = cached {
            if cached.stamp == stamp && stamp.supports_unchanged_fast_path() {
                return cached.titles.clone();
            }
        }
        let resume = titles_resume(&file, stamp);
        // Cache miss or stale — read on, or re-scan
        let (titles, complete) =
            match cached.and_then(|cached| titles_read_on(&file, stamp, cached)) {
                Some(titles) => titles,
                None => match read_titles(file) {
                    Ok(titles) => titles,
                    Err(_) => {
                        cache.remove(path);
                        return NativeTitles::default();
                    }
                },
            };
        let entry = CachedTitles {
            stamp,
            titles: titles.clone(),
            // Nothing after the line that ended the scan may count later.
            resume: resume.filter(|_| complete),
        };
        cache.insert(path.to_path_buf(), entry);
        if stamp.supports_unchanged_fast_path() {
            crate::session::scan_store::mark_dirty();
        }
        titles
    } else {
        // Mutex poisoned — fallback to direct read
        read_titles(file).unwrap_or_default().0
    }
}

/// Name of the native title cache's section in `session::scan_store`.
/// `history` and the review queue read the titles of every transcript,
/// which without the store meant reading every transcript in full on each
/// run.
pub(crate) const TITLES_SECTION: &str = "claudeNativeTitles.v1";

/// One transcript's titles as the store writes them, with the stamp of the
/// file they were read from: length, modification and change time in
/// nanoseconds, identity.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct StoredTitles {
    path: std::path::PathBuf,
    stamp: (u64, u64, u64, u64),
    #[serde(default, skip_serializing_if = "Option::is_none")]
    custom: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    ai: Option<String>,
    /// [`CachedTitles::resume`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    resume: Option<(u64, Vec<u64>)>,
}

fn seed_titles(cache: &mut HashMap<std::path::PathBuf, CachedTitles>, stored: Vec<StoredTitles>) {
    for entry in stored {
        let (len, modified_nanos, changed_nanos, identity) = entry.stamp;
        let stamp = FileVersion {
            len,
            modified_nanos: modified_nanos.into(),
            changed_nanos: changed_nanos.into(),
            identity,
        };
        // Only a stamp the unchanged fast path trusts is ever compared.
        if !stamp.supports_unchanged_fast_path() {
            continue;
        }
        cache.entry(entry.path).or_insert(CachedTitles {
            stamp,
            titles: NativeTitles {
                custom: entry.custom,
                ai: entry.ai,
            },
            resume: entry.resume,
        });
    }
}

/// Starts the title cache from the stored section, once per process.
fn seed_titles_from_store(cache: &mut HashMap<std::path::PathBuf, CachedTitles>) {
    static SEEDED: std::sync::Once = std::sync::Once::new();
    SEEDED.call_once(|| {
        if let Some(stored) = crate::session::scan_store::take_section(TITLES_SECTION) {
            seed_titles(cache, stored);
        }
    });
}

fn stored_titles(cache: &HashMap<std::path::PathBuf, CachedTitles>) -> Vec<StoredTitles> {
    let mut stored: Vec<StoredTitles> = cache
        .iter()
        .filter(|(_, cached)| cached.stamp.supports_unchanged_fast_path())
        .filter_map(|(path, cached)| {
            let CachedTitles {
                stamp,
                titles,
                resume,
            } = cached;
            Some(StoredTitles {
                path: path.clone(),
                stamp: (
                    stamp.len,
                    u64::try_from(stamp.modified_nanos).ok()?,
                    u64::try_from(stamp.changed_nanos).ok()?,
                    stamp.identity,
                ),
                custom: titles.custom.clone(),
                ai: titles.ai.clone(),
                resume: resume.clone(),
            })
        })
        .collect();
    stored.sort_by(|a, b| a.path.cmp(&b.path));
    stored
}

/// The title cache's section for the store: the entries of files that
/// still exist. `None` when the cache cannot be read.
pub(crate) fn stored_titles_section() -> Option<serde_json::Value> {
    let cache = NATIVE_TITLE_CACHE.lock().ok()?;
    let mut stored = stored_titles(&cache);
    drop(cache);
    stored.retain(|entry| entry.path.exists());
    serde_json::to_value(stored).ok()
}

/// Combines the existing heuristic-based SessionStatus with the CLI activity signal.
///
/// `Waiting` means Claude Code itself is showing a prompt, so it always wins.
/// When `reports_prompts` (the Claude Code version reports every prompt as
/// `Waiting`), `Busy`/`Idle` also rule out a prompt: `Busy` overrides any
/// NeedsAttention inferred from the transcript or hooks, and `Idle` overrides
/// one that stands for a prompt. A trailing text question (`pending_tool` of
/// "Question") leaves Claude Code idle, so it stays NeedsAttention while idle.
/// Otherwise CLI activity never overrides NeedsAttention or Connecting and only
/// refines Working vs WaitingForInput.
pub fn merge_cli_activity(
    heuristic: SessionStatus,
    cli: Option<CliActivity>,
    reports_prompts: bool,
    pending_tool: Option<&str>,
) -> SessionStatus {
    let text_question = pending_tool == Some("Question");
    match (&heuristic, cli) {
        (_, Some(CliActivity::Waiting)) => return SessionStatus::NeedsAttention,
        (SessionStatus::NeedsAttention, Some(CliActivity::Busy)) if reports_prompts => {
            return SessionStatus::Working;
        }
        (SessionStatus::NeedsAttention, Some(CliActivity::Idle))
            if reports_prompts && !text_question =>
        {
            return SessionStatus::WaitingForInput;
        }
        _ => {}
    }
    let has_pending_tool = pending_tool.is_some();
    match (heuristic, cli) {
        (SessionStatus::NeedsAttention, _) => SessionStatus::NeedsAttention,
        (SessionStatus::Connecting, _) => SessionStatus::Connecting,
        (heuristic, None) => heuristic,
        (SessionStatus::WaitingForInput, Some(CliActivity::Busy)) => SessionStatus::Working,
        (SessionStatus::Working, Some(CliActivity::Idle)) if !has_pending_tool => {
            SessionStatus::WaitingForInput
        }
        (heuristic, _) => heuristic,
    }
}

/// The card of a session read from a Claude Code transcript: Claude Code's
/// own sessions, and (as before the adapters) any detected session that
/// carries no summary of its provider's reader. `None` skips it.
pub(crate) fn enrich_claude_transcript(
    mut detected: DetectedSession,
    identity: SessionIdentity,
    ctx: &EnrichContext,
) -> Option<Session> {
    let session_id = identity.session_id.as_str();
    {
        // A teammate's transcript was picked through a pinned directory. It
        // is read only through the descriptor that proves the path still
        // names the file selection matched, never reopened by name; a
        // swapped dir or file is skipped. The index is not read; a subagent
        // transcript only through the checked dir, for a hook prompt.
        let pinned = match &detected.transcript_file {
            Some(file) => {
                let path = detected.project_path.join(format!("{}.jsonl", session_id));
                let pinned = detected.project_path.parent().and_then(|projects| {
                    crate::session::teammates::still_names(&path, projects, file)
                })?;
                Some(Pinned(pinned))
            }
            None => None,
        };

        // Try to parse sessions-index.json to get basic info (optional)
        let index_path = detected.project_path.join("sessions-index.json");
        let sessions_index = match pinned {
            Some(_) => None,
            None => parse_sessions_index(&index_path).ok(),
        };

        // Find the matching entry in the index (if index exists)
        let session_entry = sessions_index.as_ref().and_then(|index| {
            index
                .entries
                .iter()
                .find(|entry| entry.session_id == session_id)
        });

        let (first_prompt, summary, message_count, modified, git_branch) = match session_entry {
            Some(entry) => {
                // Guard: if sessions-index first_prompt is a system command, try JSONL fallback
                let fp = if crate::session::parser::is_system_content(&entry.first_prompt) {
                    let session_file_path =
                        detected.project_path.join(format!("{}.jsonl", session_id));
                    get_first_prompt_from_jsonl(&session_file_path)
                        .unwrap_or_else(|| entry.first_prompt.clone())
                } else {
                    entry.first_prompt.clone()
                };
                (
                    fp,
                    entry.summary.clone(),
                    entry.message_count,
                    entry.modified.clone(),
                    Some(entry.git_branch.clone()),
                )
            }
            None => {
                // Session not in index or index doesn't exist - use fallback values
                let session_file_path = detected.project_path.join(format!("{}.jsonl", session_id));

                // Try to get first prompt from JSONL file
                let first_prompt = match &pinned {
                    Some(p) => p.read(first_prompt_from).map(|s| truncate_string(&s, 100)),
                    None => get_first_prompt_from_jsonl(&session_file_path),
                }
                .unwrap_or_else(|| {
                    if detected.started_at_ms.is_some() {
                        "(No conversation yet)".to_string()
                    } else {
                        "(Active session)".to_string()
                    }
                });

                // Count messages in the file
                let message_count = match &pinned {
                    Some(p) => count_messages_cached(&session_file_path, &p.0, Instant::now()),
                    None => count_messages_in_jsonl(&session_file_path),
                };

                // Get file modification time. Fall back to started_at_ms for
                // CLI-sourced placeholder sessions (no JSONL yet) so the frontend
                // doesn't choke on `new Date("").getTime()` → NaN when sorting.
                let modified = transcript_metadata(&pinned, &session_file_path)
                    .and_then(|m| m.modified())
                    .ok()
                    .map(|t| {
                        let datetime: DateTime<Utc> = t.into();
                        datetime.to_rfc3339()
                    })
                    .or_else(|| {
                        detected.started_at_ms.and_then(|ms| {
                            DateTime::<Utc>::from_timestamp_millis(ms).map(|dt| dt.to_rfc3339())
                        })
                    })
                    .unwrap_or_default();

                (first_prompt, None, message_count, modified, None)
            }
        };

        // Parse the session JSONL file to determine status and get latest message.
        // A missing file is expected here, not an error: `detected.project_path` can
        // be a guessed-but-unverified path (CLI backend's `fallback_path_under`, for
        // a session whose JSONL hasn't been flushed yet, or that never gets one), and
        // the sibling lookups just above (`get_first_prompt_from_jsonl`,
        // `count_messages_in_jsonl`) already treat "no file" as silently empty rather
        // than logging. Only warn when the file exists but fails to open/parse.
        let session_file_path = detected.project_path.join(format!("{}.jsonl", session_id));
        let transcript_is_file = pinned.is_some() || session_file_path.is_file();
        let recently_modified = |secs| match &pinned {
            Some(p) => p.0.metadata().is_ok_and(|m| modified_within(&m, secs)),
            None => is_file_recently_modified(&session_file_path, secs),
        };
        let entries = if transcript_is_file {
            let parsed = match &pinned {
                Some(p) => p
                    .read(|f| parse_last_n_entries_from(f, 20).ok())
                    .map(Arc::new)
                    .ok_or_else(|| "unreadable".to_string()),
                None => tail_entries_cached(&session_file_path, Instant::now()),
            };
            match parsed {
                Ok(entries) => entries,
                Err(e) => {
                    crate::debug_log::log_warn(&format!(
                        "Failed to parse session file for {}: {}",
                        session_id, e
                    ));
                    Arc::default()
                }
            }
        } else {
            Arc::default()
        };

        // Hooks are complementary: missing events or schema errors must never
        // turn an empty state file into approval of every pending transcript tool.
        let hook_state = crate::claude_hooks::session_state(session_id);
        let checker = PermissionChecker::cached_for(Some(&detected.cwd));
        let hook_prompt = hook_state.as_ref().and_then(|state| match &pinned {
            Some(p) => pinned_hook_prompt(state, &detected.project_path, session_id, p),
            None => open_hook_prompt(state, &session_file_path),
        });

        let pending_tool_name = match &hook_prompt {
            Some(prompt) => Some(prompt.tool_name.clone()),
            None => get_pending_tool_name_with(&entries, &checker),
        };

        let heuristic_status = if hook_prompt.is_some() {
            SessionStatus::NeedsAttention
        } else if entries.is_empty() {
            SessionStatus::Connecting
        } else {
            let raw_status = determine_status_with(&entries, &checker);
            // Override WaitingForInput if the JSONL file was recently modified.
            if raw_status == SessionStatus::WaitingForInput && recently_modified(8) {
                SessionStatus::Working
            } else {
                raw_status
            }
        };
        let status = merge_cli_activity(
            heuristic_status,
            detected.cli_activity,
            detected.cli_reports_prompts,
            pending_tool_name.as_deref(),
        );
        // Roadmap M2 case (b): the last status record is not understood.
        // Claude Code's own signals (a hook prompt, `claude agents` that
        // reports every prompt) still decide; a guess from the transcript
        // does not.
        let status_from_claude_code = hook_prompt.is_some()
            || detected.cli_activity == Some(CliActivity::Waiting)
            || (detected.cli_reports_prompts && detected.cli_activity.is_some());
        let uncertain = if transcript_is_file && !status_from_claude_code {
            let scan = |file: File| {
                crate::session::record_health::scan_tail(
                    SessionProvider::ClaudeCode,
                    file,
                    crate::session::record_health::LIVE_TAIL_BYTES,
                )
                .ok()
            };
            match &pinned {
                Some(p) => p.read(scan),
                None => File::open(&session_file_path).ok().and_then(scan),
            }
            .and_then(|health| health.uncertain)
        } else {
            None
        };

        let model = entries.iter().rev().find_map(|entry| match entry {
            SessionEntry::Assistant { message, .. }
                if !message.model.trim().is_empty() && message.model != "<synthetic>" =>
            {
                Some(message.model.clone())
            }
            _ => None,
        });
        let latest_message = get_latest_message_from_entries(&entries);
        let notification_preview = notification_preview_from_entries(&entries);
        let pending_tool_input = match &hook_prompt {
            Some(prompt) if prompt.agent_id.is_none() => match &pinned {
                Some(p) => p.read(|f| crate::claude_hooks::prompt_input_in(prompt, f)),
                None => crate::claude_hooks::prompt_input(prompt, &session_file_path),
            },
            Some(_) => None,
            None => get_pending_tool_input_with(&entries, &checker),
        };

        // Skip empty sessions (0 messages) UNLESS CLI-sourced — `claude agents --json`
        // confirms the agent is live even when no project JSONL exists (SDK-based
        // interactive sessions never write to ~/.claude/projects/). Render a
        // placeholder card so the dashboard count matches `claude agents --json`.
        let cli_sourced = detected.started_at_ms.is_some();
        let source_health = if !transcript_is_file {
            if cli_sourced {
                SourceHealth::Partial
            } else {
                SourceHealth::Unavailable
            }
        } else if entries.is_empty() {
            SourceHealth::Partial
        } else if recently_modified(24 * 60 * 60) {
            SourceHealth::Fresh
        } else {
            SourceHealth::Stale
        };
        if message_count == 0 && !cli_sourced {
            return None;
        }

        // Use custom name if available, otherwise use detected project name
        if let Some(name) = ctx.custom_name(detected.provider, session_id) {
            detected.project_name = name;
        }

        // Get custom title: Claude Code native /rename takes priority over c9watch's own.
        // They come from the same incremental cache entry as the message count.
        let native_titles = match &pinned {
            Some(p) => live_native_titles(&session_file_path, &p.0, Instant::now()),
            None => live_native_titles(&session_file_path, &session_file_path, Instant::now()),
        };
        let custom_title = native_titles
            .custom
            .or_else(|| ctx.custom_title(detected.provider, session_id));

        Some(with_certainty(
            uncertain,
            Session {
                custom_title,
                ai_title: native_titles.ai,
                model,
                git_branch,
                first_prompt,
                summary,
                message_count,
                modified,
                status,
                source_health: Some(source_health),
                latest_message,
                notification_preview,
                pending_tool_name,
                pending_tool_input,
                last_message_ms: crate::session::status::last_message_time_ms(&entries),
                transcript_modified_ms: transcript_metadata(&pinned, &session_file_path)
                    .and_then(|m| m.modified())
                    .ok()
                    .map(|t| DateTime::<Utc>::from(t).timestamp_millis()),
                transcript_path: transcript_is_file.then_some(session_file_path),
                turn_ended_with_error: crate::session::status::turn_ended_with_api_error(&entries),
                ..base_session(detected, identity)
            },
        ))
    }
}

/// A hook prompt remains evidence unless the exact correlated call has a result.
/// A bounded/missing transcript cannot establish resolution by absence.
fn open_hook_prompt(state: &HookSessionState, session_file: &Path) -> Option<PendingPermission> {
    state
        .pending
        .iter()
        .find(|prompt| {
            let transcript = match &prompt.agent_id {
                None => Some(session_file.to_path_buf()),
                Some(agent_id) => subagent_transcript(session_file, agent_id),
            };
            transcript.is_none_or(|path| crate::claude_hooks::prompt_is_open(prompt, &path))
        })
        .cloned()
}

/// [`open_hook_prompt`] for a pinned transcript: the session's own prompt
/// is checked through its descriptor, a subagent's through the subagent
/// transcript opened relative to the checked project dir. One that can't
/// be read counts as open.
fn pinned_hook_prompt(
    state: &HookSessionState,
    project_dir: &Path,
    session_id: &str,
    pinned: &Pinned,
) -> Option<PendingPermission> {
    state
        .pending
        .iter()
        .find(|prompt| match &prompt.agent_id {
            None => pinned
                .read(|f| Some(crate::claude_hooks::prompt_is_open_in(prompt, f)))
                .unwrap_or(true),
            Some(agent_id) => project_dir
                .parent()
                .and_then(|projects| {
                    crate::session::teammates::open_subagent_transcript(
                        project_dir,
                        projects,
                        &pinned.0,
                        session_id,
                        agent_id,
                    )
                })
                .is_none_or(|f| crate::claude_hooks::prompt_is_open_in(prompt, f)),
        })
        .cloned()
}

/// `<project>/<session>/subagents/agent-<id>.jsonl` for `<project>/<session>.jsonl`.
fn subagent_transcript(session_file: &Path, agent_id: &str) -> Option<PathBuf> {
    if agent_id.is_empty()
        || !agent_id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return None;
    }
    let session_dir = session_file.with_extension("");
    Some(
        session_dir
            .join("subagents")
            .join(format!("agent-{agent_id}.jsonl")),
    )
}

/// Checks if a file was modified within the last N seconds
pub fn is_file_recently_modified(path: &Path, seconds: u64) -> bool {
    std::fs::metadata(path).is_ok_and(|m| modified_within(&m, seconds))
}

fn modified_within(metadata: &std::fs::Metadata, seconds: u64) -> bool {
    metadata
        .modified()
        .ok()
        .and_then(|modified| modified.elapsed().ok())
        .is_some_and(|elapsed| elapsed.as_secs() < seconds)
}

/// A teammate's transcript, opened once and checked. Each read starts from
/// a copy of the descriptor rewound to the start, never from the path.
struct Pinned(File);

impl Pinned {
    fn read<T>(&self, read: impl FnOnce(File) -> Option<T>) -> Option<T> {
        use std::io::{Seek, SeekFrom};
        let mut file = self.0.try_clone().ok()?;
        file.seek(SeekFrom::Start(0)).ok()?;
        read(file)
    }
}

fn transcript_metadata(pinned: &Option<Pinned>, path: &Path) -> std::io::Result<std::fs::Metadata> {
    match pinned {
        Some(p) => p.0.metadata(),
        None => std::fs::metadata(path),
    }
}

/// Extract the first user prompt from a session JSONL file (truncated to 100 chars).
pub fn get_first_prompt_from_jsonl(path: &Path) -> Option<String> {
    get_first_prompt_from_jsonl_raw(path).map(|s| truncate_string(&s, 100))
}

/// Extract the first user prompt from a session JSONL file (full text, no truncation).
pub fn get_first_prompt_from_jsonl_raw(path: &Path) -> Option<String> {
    first_prompt_from(crate::session::cache::open_regular(path).ok()?)
}

/// [`get_first_prompt_from_jsonl_raw`] of an open file.
fn first_prompt_from(file: File) -> Option<String> {
    let reader = BufReader::new(file);

    for line in reader.lines().map_while(Result::ok).take(50) {
        if let Ok(value) = serde_json::from_str::<serde_json::Value>(&line) {
            if value.get("type").and_then(|t| t.as_str()) == Some("user") {
                if let Some(message) = value.get("message") {
                    if let Some(content) = message.get("content") {
                        if let Some(text) = content.as_str() {
                            // Skip system-generated local command messages
                            if crate::session::parser::is_system_content(text) {
                                continue;
                            }
                            return Some(text.to_string());
                        } else if let Some(arr) = content.as_array() {
                            for item in arr {
                                if item.get("type").and_then(|t| t.as_str()) == Some("text") {
                                    if let Some(text) = item.get("text").and_then(|t| t.as_str()) {
                                        return Some(text.to_string());
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    None
}

/// Extract the latest message content from session entries
pub fn get_latest_message_from_entries(entries: &[crate::session::parser::SessionEntry]) -> String {
    if entries.is_empty() {
        return String::new();
    }

    for entry in entries.iter().rev() {
        match entry {
            crate::session::parser::SessionEntry::User { message, .. } => {
                // Skip tool result entries and system-generated command messages
                if message.is_tool_result
                    || crate::session::parser::is_system_content(&message.content)
                {
                    continue;
                }
                return truncate_string(&message.content, 200);
            }
            crate::session::parser::SessionEntry::Assistant { message, .. } => {
                for content in message.content.iter().rev() {
                    match content {
                        crate::session::parser::MessageContent::Text { text } => {
                            return truncate_string(text, 200);
                        }
                        crate::session::parser::MessageContent::Thinking { thinking, .. } => {
                            return truncate_string(thinking, 200);
                        }
                        crate::session::parser::MessageContent::ToolUse { name, .. } => {
                            return format!("Executing {}...", name);
                        }
                        _ => continue,
                    }
                }
            }
            _ => continue,
        }
    }

    String::new()
}

/// Counts user/assistant messages among the given raw JSONL lines.
/// Skips system-injected user messages (local commands, slash commands, etc.)
#[cfg(test)]
fn count_messages_in_lines(lines: &[String]) -> u32 {
    lines.iter().filter(|line| line_is_message(line)).count() as u32
}

/// Whether one transcript line counts as a message: an `assistant` entry, or
/// a `user` entry whose `message.content` is not system-injected text (a
/// `user` entry with any other content shape, such as tool results, counts).
///
/// Reads only `type` and `message.content` and skips every other value
/// without building it. A cold count reads every line of every live
/// transcript (1.8 GB for 35 sessions), and building a `serde_json::Value`
/// for each line was most of that time.
fn line_is_message(line: &str) -> bool {
    serde_json::from_str::<CountedLine>(line).is_ok_and(|line| line.0)
}

struct CountedLine(bool);

impl<'de> serde::Deserialize<'de> for CountedLine {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct LineVisitor;
        impl<'de> serde::de::Visitor<'de> for LineVisitor {
            type Value = CountedLine;

            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("a transcript entry object")
            }

            // The last duplicate of a key wins, as in `serde_json::Value`.
            fn visit_map<A: serde::de::MapAccess<'de>>(
                self,
                mut map: A,
            ) -> Result<Self::Value, A::Error> {
                let mut entry_type: Option<std::borrow::Cow<'de, str>> = None;
                let mut content: Option<std::borrow::Cow<'de, str>> = None;
                while let Some(key) = map.next_key::<std::borrow::Cow<'de, str>>()? {
                    match key.as_ref() {
                        "type" => entry_type = map.next_value::<StrOrOther<'de>>()?.0,
                        "message" => content = map.next_value::<MessageContentStr<'de>>()?.0,
                        _ => {
                            map.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(CountedLine(match entry_type.as_deref() {
                    Some("assistant") => true,
                    Some("user") => !content
                        .as_deref()
                        .is_some_and(crate::session::parser::is_system_content),
                    _ => false,
                }))
            }
        }
        deserializer.deserialize_map(LineVisitor)
    }
}

/// The methods of a visitor that accepts every JSON value and yields
/// `$other` for all of them except the kinds the visitor handles itself.
macro_rules! other_json_values {
    ($other:expr; $($scalar:ident($ty:ty)),*) => {
        $(fn $scalar<E: serde::de::Error>(self, _: $ty) -> Result<Self::Value, E> {
            Ok($other)
        })*

        fn visit_unit<E: serde::de::Error>(self) -> Result<Self::Value, E> {
            Ok($other)
        }

        fn visit_seq<A: serde::de::SeqAccess<'de>>(
            self,
            mut seq: A,
        ) -> Result<Self::Value, A::Error> {
            while seq.next_element::<serde::de::IgnoredAny>()?.is_some() {}
            Ok($other)
        }
    };
}

/// A JSON string, or `None` for a value of any other kind.
struct StrOrOther<'a>(Option<std::borrow::Cow<'a, str>>);

impl<'de> serde::Deserialize<'de> for StrOrOther<'de> {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> serde::de::Visitor<'de> for V {
            type Value = StrOrOther<'de>;

            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("any JSON value")
            }

            fn visit_borrowed_str<E: serde::de::Error>(
                self,
                v: &'de str,
            ) -> Result<Self::Value, E> {
                Ok(StrOrOther(Some(std::borrow::Cow::Borrowed(v))))
            }

            fn visit_str<E: serde::de::Error>(self, v: &str) -> Result<Self::Value, E> {
                Ok(StrOrOther(Some(std::borrow::Cow::Owned(v.to_owned()))))
            }

            fn visit_map<A: serde::de::MapAccess<'de>>(
                self,
                mut map: A,
            ) -> Result<Self::Value, A::Error> {
                while map
                    .next_entry::<serde::de::IgnoredAny, serde::de::IgnoredAny>()?
                    .is_some()
                {}
                Ok(StrOrOther(None))
            }

            other_json_values!(StrOrOther(None); visit_bool(bool), visit_i64(i64), visit_u64(u64), visit_f64(f64));
        }
        deserializer.deserialize_any(V)
    }
}

/// The `content` of a `message` object when it is a string; `None` when
/// `message` is not an object or its `content` is missing or not a string.
struct MessageContentStr<'a>(Option<std::borrow::Cow<'a, str>>);

impl<'de> serde::Deserialize<'de> for MessageContentStr<'de> {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> serde::de::Visitor<'de> for V {
            type Value = MessageContentStr<'de>;

            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("any JSON value")
            }

            fn visit_map<A: serde::de::MapAccess<'de>>(
                self,
                mut map: A,
            ) -> Result<Self::Value, A::Error> {
                let mut content = None;
                while let Some(key) = map.next_key::<std::borrow::Cow<'de, str>>()? {
                    if key == "content" {
                        content = map.next_value::<StrOrOther<'de>>()?.0;
                    } else {
                        map.next_value::<serde::de::IgnoredAny>()?;
                    }
                }
                Ok(MessageContentStr(content))
            }

            other_json_values!(MessageContentStr(None); visit_bool(bool), visit_i64(i64), visit_u64(u64), visit_f64(f64), visit_str(&str));
        }
        deserializer.deserialize_any(V)
    }
}

/// What one pass over a transcript's lines yields for the session list.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct TranscriptFacts {
    message_count: u32,
    /// Titles from the complete lines. A last line with no newline yet is
    /// not in here; `live_native_titles` reads it on top.
    titles: NativeTitles,
}

impl TranscriptFacts {
    fn from_lines(lines: &[String]) -> Self {
        Self::default().with_lines(lines)
    }

    fn with_lines(mut self, lines: &[String]) -> Self {
        for line in lines {
            if line_is_message(line) {
                self.message_count += 1;
            }
            self.titles.apply_line(line);
        }
        self
    }
}

/// Cached facts for one file: the version stamp and byte offset the facts
/// (`value`) are current as of.
type TranscriptFactsCacheEntry = IncrementalEntry<TranscriptFacts>;

/// A live session's transcript grows every poll by definition, so a plain
/// unchanged-file cache can't help it — this also tracks the scanned byte
/// offset so a growing file only has its newly-appended lines read,
/// instead of the whole transcript being re-read from byte zero every ~3.5s
/// for as long as the session stays active. Same shape as
/// `session::subagents::SUBAGENT_CACHE`.
///
/// The message count and the native titles share one entry: one read and
/// one prefix validation serve both. Before, the titles had their own cache
/// that re-read the whole file whenever it changed, which for a working
/// session is every poll (141 ms per poll for a 364 MB transcript).
static TRANSCRIPT_FACTS_CACHE: LazyLock<Mutex<HashMap<PathBuf, TranscriptFactsCacheEntry>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// Cache entries are cheap, but a long-running process can see more
/// transcript paths than the active session set. Keep the optimization
/// bounded instead of retaining every path for the process lifetime.
const TRANSCRIPT_FACTS_CACHE_MAX_ENTRIES: usize = 512;

fn evict_oldest_transcript_facts_entries(cache: &mut HashMap<PathBuf, TranscriptFactsCacheEntry>) {
    while cache.len() > TRANSCRIPT_FACTS_CACHE_MAX_ENTRIES {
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

/// Count user/assistant messages in a JSONL file, using
/// `TRANSCRIPT_FACTS_CACHE` so an unchanged file isn't re-read, and a grown
/// one only has its new bytes counted rather than the whole file re-scanned.
/// Small cached prefixes are fully verified; large prefixes use fixed
/// head/tail guards between geometric checkpoints, plus a 60-second
/// full-revalidation deadline. The deadline is enforced on the next lookup
/// after it expires, not by a background task, so large middle rewrites have
/// a bounded consistency delay without turning every poll into a
/// full-history scan.
pub fn count_messages_in_jsonl(path: &Path) -> u32 {
    count_messages_in_jsonl_at(path, Instant::now())
}

fn count_messages_in_jsonl_at(path: &Path, now: Instant) -> u32 {
    count_messages_cached(path, path, now)
}

/// The message count of the transcript at `path` (the cache key), read
/// from `source`: the path itself, or a pinned descriptor for it.
fn count_messages_cached(
    path: &Path,
    source: impl crate::session::cache::Source,
    now: Instant,
) -> u32 {
    transcript_facts_cached(path, source, now).map_or(0, |(facts, _)| facts.message_count)
}

/// The native titles of a live session's transcript at `path` (the cache
/// key), read from `source`. They come from the same incremental entry as
/// the message count, so a transcript that grew has only its new lines
/// read. The titles follow that entry's consistency rule (see
/// `count_messages_in_jsonl`): a rewrite in the middle of a large
/// transcript can take up to 60 seconds to show.
///
/// Two cases keep the result of a whole-file scan:
/// - a last line with no newline yet is read on top of the cached titles;
/// - a transcript the incremental reader cannot read (a line that is not
///   UTF-8) is scanned whole, as before.
fn live_native_titles(
    path: &Path,
    source: impl crate::session::cache::Source,
    now: Instant,
) -> NativeTitles {
    let Some((facts, unread_tail)) = transcript_facts_cached(path, source, now) else {
        return native_titles_cached(path, source, crate::session::parser::native_titles_from);
    };
    let mut titles = facts.titles;
    if let Some(tail) = unread_tail {
        titles.apply_line(&tail);
    }
    titles
}

/// The cached facts of the transcript at `path`, brought up to date from
/// `source`, and the text after the last complete line when there is any.
/// `None` when the file cannot be opened or read.
fn transcript_facts_cached(
    path: &Path,
    source: impl crate::session::cache::Source,
    now: Instant,
) -> Option<(TranscriptFacts, Option<String>)> {
    // The stamp and every read below come from one open file: a path that
    // flips to another file can't pair one file's lines with another's stamp
    // in the shared cache.
    let Ok((file, stamp)) = source.open().and_then(|f| {
        let stamp = FileVersion::from_metadata(&f.metadata()?)?;
        Ok((f, stamp))
    }) else {
        if let Ok(mut cache) = TRANSCRIPT_FACTS_CACHE.lock() {
            cache.remove(path);
        }
        return None;
    };

    let mut cache = match TRANSCRIPT_FACTS_CACHE.lock() {
        Ok(cache) => cache,
        Err(_) => {
            let (facts, offset) = build_from_line_batches(
                &file,
                TranscriptFacts::from_lines,
                TranscriptFacts::with_lines,
            )
            .ok()?;
            let tail = unread_tail(&file, offset, stamp.len);
            return Some((facts, tail));
        }
    };

    seed_facts_cache_from_store(&mut cache, now);
    let before = cache.get(path).map(|entry| (entry.stamp, entry.offset));
    let entry = refresh_incremental_entry(
        cache.remove(path),
        &file,
        stamp,
        now,
        TranscriptFacts::from_lines,
        TranscriptFacts::with_lines,
    )?;
    if before != Some((entry.stamp, entry.offset)) {
        crate::session::scan_store::mark_dirty();
    }
    let facts = entry.value.clone();
    let offset = entry.offset;
    cache.insert(path.to_path_buf(), entry);
    evict_oldest_transcript_facts_entries(&mut cache);
    drop(cache);
    Some((facts, unread_tail(&file, offset, stamp.len)))
}

/// The text from `offset` to the end of the file, when the file is longer
/// than `offset`: the last line while it has no newline yet. `None` when
/// there is no such text or it is not UTF-8.
fn unread_tail(file: &File, offset: u64, len: u64) -> Option<String> {
    use std::io::{Read, Seek, SeekFrom};
    if len <= offset {
        return None;
    }
    let mut file = file.try_clone().ok()?;
    file.seek(SeekFrom::Start(offset)).ok()?;
    let mut tail = String::new();
    file.take(len - offset).read_to_string(&mut tail).ok()?;
    Some(tail)
}

// ── The last entries of an unchanged transcript ─────────────────────

/// How many last entries the session list reads from a transcript.
const TAIL_ENTRIES: usize = 20;

/// Tails kept, and the size (as JSON text) up to which one is kept: a tail
/// of long tool results is read again rather than held in memory.
const TAIL_CACHE_MAX_ENTRIES: usize = 64;
const TAIL_CACHE_MAX_BYTES: usize = 256 * 1024;

struct TailCacheEntry {
    stamp: FileVersion,
    entries: Arc<Vec<SessionEntry>>,
    last_access: Instant,
}

/// The parsed last [`TAIL_ENTRIES`] entries of each transcript, with the
/// file stamp they were read at. Most live sessions wait for input most of
/// the time, and every poll parsed the same twenty lines of each again
/// (three quarters of a steady poll's CPU). A transcript whose stamp moved
/// is read again, as before.
static TAIL_CACHE: LazyLock<Mutex<HashMap<PathBuf, TailCacheEntry>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// `parse_last_n_entries(path, TAIL_ENTRIES)`, answered from [`TAIL_CACHE`]
/// while the file's stamp is the one the entries were read at.
fn tail_entries_cached(path: &Path, now: Instant) -> Result<Arc<Vec<SessionEntry>>, String> {
    let file = crate::session::cache::open_regular(path)
        .map_err(|e| format!("Failed to open JSONL file: {}", e))?;
    // The stamp and the lines come from one open file.
    let stamp = file
        .metadata()
        .ok()
        .and_then(|meta| FileVersion::from_metadata(&meta).ok())
        .filter(|stamp| stamp.supports_unchanged_fast_path());
    if let (Some(stamp), Ok(mut cache)) = (stamp, TAIL_CACHE.lock()) {
        if let Some(entry) = cache.get_mut(path) {
            if entry.stamp == stamp {
                entry.last_access = now;
                return Ok(Arc::clone(&entry.entries));
            }
        }
    }
    let lines = crate::session::parser::read_last_n_lines_from(
        file.try_clone().map_err(|e| e.to_string())?,
        TAIL_ENTRIES,
    )?;
    let bytes: usize = lines.iter().map(String::len).sum();
    let entries = Arc::new(crate::session::parser::parse_jsonl_entries(&lines));
    // A file that changed while it was read is not kept: the lines may be
    // of either state.
    let unchanged = stamp.filter(|stamp| {
        file.metadata()
            .ok()
            .and_then(|meta| FileVersion::from_metadata(&meta).ok())
            == Some(*stamp)
    });
    if let Ok(mut cache) = TAIL_CACHE.lock() {
        match unchanged {
            Some(stamp) if bytes <= TAIL_CACHE_MAX_BYTES => {
                cache.insert(
                    path.to_path_buf(),
                    TailCacheEntry {
                        stamp,
                        entries: Arc::clone(&entries),
                        last_access: now,
                    },
                );
                while cache.len() > TAIL_CACHE_MAX_ENTRIES {
                    let Some(oldest) = cache
                        .iter()
                        .min_by_key(|(_, entry)| entry.last_access)
                        .map(|(path, _)| path.clone())
                    else {
                        break;
                    };
                    cache.remove(&oldest);
                }
            }
            _ => {
                cache.remove(path);
            }
        }
    }
    Ok(entries)
}

// ── Kept between CLI runs ───────────────────────────────────────────

/// Name of this cache's section in `session::scan_store`. The number is the
/// version of what [`TranscriptFacts`] counts: bump it when that changes.
pub(crate) const STORE_SECTION: &str = "claudeTranscriptFacts.v1";

/// [`TranscriptFacts`] as the store writes it.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct StoredFacts {
    message_count: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    custom_title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    ai_title: Option<String>,
}

type StoredFactsEntries = Vec<(PathBuf, crate::session::cache::StoredEntry<StoredFacts>)>;

fn stored_facts_entries(cache: &HashMap<PathBuf, TranscriptFactsCacheEntry>) -> StoredFactsEntries {
    let mut entries: StoredFactsEntries = cache
        .iter()
        .filter_map(|(path, entry)| {
            let stored = entry.to_stored(|facts| StoredFacts {
                message_count: facts.message_count,
                custom_title: facts.titles.custom.clone(),
                ai_title: facts.titles.ai.clone(),
            })?;
            Some((path.clone(), stored))
        })
        .collect();
    entries.sort_by(|a, b| a.0.cmp(&b.0));
    entries
}

fn seed_facts_cache(
    cache: &mut HashMap<PathBuf, TranscriptFactsCacheEntry>,
    entries: StoredFactsEntries,
    now: Instant,
) {
    for (path, stored) in entries {
        cache.entry(path).or_insert_with(|| {
            IncrementalEntry::from_stored(
                stored,
                |facts| TranscriptFacts {
                    message_count: facts.message_count,
                    titles: NativeTitles {
                        custom: facts.custom_title,
                        ai: facts.ai_title,
                    },
                },
                now,
            )
        });
    }
}

/// This cache's section for the store: the entries of files that still
/// exist. `None` when the cache cannot be read.
pub(crate) fn stored_section() -> Option<serde_json::Value> {
    let cache = TRANSCRIPT_FACTS_CACHE.lock().ok()?;
    let mut entries = stored_facts_entries(&cache);
    drop(cache);
    entries.retain(|(path, _)| path.exists());
    serde_json::to_value(entries).ok()
}

/// Starts the cache from the stored section, once per process.
fn seed_facts_cache_from_store(
    cache: &mut HashMap<PathBuf, TranscriptFactsCacheEntry>,
    now: Instant,
) {
    static SEEDED: std::sync::Once = std::sync::Once::new();
    SEEDED.call_once(|| {
        if let Some(entries) = crate::session::scan_store::take_section(STORE_SECTION) {
            seed_facts_cache(cache, entries, now);
        }
    });
}

/// Never expose thinking, tool results, or a previous turn as a reply preview.
fn notification_preview_from_entries(entries: &[crate::session::SessionEntry]) -> Option<String> {
    use crate::session::{MessageContent, SessionEntry};
    for entry in entries.iter().rev() {
        match entry {
            SessionEntry::User { message, .. }
                if !message.is_tool_result
                    && !crate::session::parser::is_system_content(&message.content) =>
            {
                return None
            }
            SessionEntry::Assistant { message, .. } => {
                let text = message
                    .content
                    .iter()
                    .filter_map(|part| match part {
                        MessageContent::Text { text } if !text.trim().is_empty() => {
                            Some(text.as_str())
                        }
                        _ => None,
                    })
                    .collect::<Vec<_>>()
                    .join(" ");
                if !text.is_empty() {
                    return Some(truncate_string(&text, 240));
                }
            }
            _ => {}
        }
    }
    None
}

#[cfg(test)]
mod merge_tests {
    use super::*;
    use crate::session::source::CliActivity;
    use crate::session::SessionStatus;

    #[test]
    fn merge_preserves_needs_attention_when_busy() {
        let merged = merge_cli_activity(
            SessionStatus::NeedsAttention,
            Some(CliActivity::Busy),
            false,
            None,
        );
        assert_eq!(merged, SessionStatus::NeedsAttention);
    }

    #[test]
    fn merge_preserves_needs_attention_when_idle() {
        let merged = merge_cli_activity(
            SessionStatus::NeedsAttention,
            Some(CliActivity::Idle),
            false,
            None,
        );
        assert_eq!(merged, SessionStatus::NeedsAttention);
    }

    #[test]
    fn merge_preserves_connecting() {
        let merged = merge_cli_activity(
            SessionStatus::Connecting,
            Some(CliActivity::Busy),
            false,
            None,
        );
        assert_eq!(merged, SessionStatus::Connecting);
    }

    #[test]
    fn merge_busy_promotes_waiting_to_working() {
        let merged = merge_cli_activity(
            SessionStatus::WaitingForInput,
            Some(CliActivity::Busy),
            false,
            None,
        );
        assert_eq!(merged, SessionStatus::Working);
    }

    #[test]
    fn merge_idle_downgrades_working_without_pending_tool() {
        let merged =
            merge_cli_activity(SessionStatus::Working, Some(CliActivity::Idle), false, None);
        assert_eq!(merged, SessionStatus::WaitingForInput);
    }

    #[test]
    fn merge_idle_keeps_working_when_pending_tool() {
        let merged = merge_cli_activity(
            SessionStatus::Working,
            Some(CliActivity::Idle),
            false,
            Some("Bash"),
        );
        assert_eq!(merged, SessionStatus::Working);
    }

    #[test]
    fn merge_none_returns_heuristic_unchanged() {
        let merged = merge_cli_activity(SessionStatus::Working, None, false, None);
        assert_eq!(merged, SessionStatus::Working);
        let merged = merge_cli_activity(SessionStatus::WaitingForInput, None, false, Some("Bash"));
        assert_eq!(merged, SessionStatus::WaitingForInput);
    }

    #[test]
    fn merge_waiting_always_needs_attention() {
        for heuristic in [
            SessionStatus::Working,
            SessionStatus::WaitingForInput,
            SessionStatus::Connecting,
        ] {
            let merged = merge_cli_activity(heuristic, Some(CliActivity::Waiting), false, None);
            assert_eq!(merged, SessionStatus::NeedsAttention);
        }
    }

    #[test]
    fn merge_busy_clears_inferred_needs_attention_when_prompts_reported() {
        let merged = merge_cli_activity(
            SessionStatus::NeedsAttention,
            Some(CliActivity::Busy),
            true,
            Some("Bash"),
        );
        assert_eq!(merged, SessionStatus::Working);
    }

    #[test]
    fn merge_idle_clears_inferred_needs_attention_when_prompts_reported() {
        let merged = merge_cli_activity(
            SessionStatus::NeedsAttention,
            Some(CliActivity::Idle),
            true,
            None,
        );
        assert_eq!(merged, SessionStatus::WaitingForInput);
    }

    #[test]
    fn merge_keeps_needs_attention_without_cli_activity() {
        let merged = merge_cli_activity(SessionStatus::NeedsAttention, None, true, Some("Bash"));
        assert_eq!(merged, SessionStatus::NeedsAttention);
    }

    #[test]
    fn merge_idle_keeps_text_question_needing_attention() {
        let merged = merge_cli_activity(
            SessionStatus::NeedsAttention,
            Some(CliActivity::Idle),
            true,
            Some("Question"),
        );
        assert_eq!(merged, SessionStatus::NeedsAttention);
    }

    #[test]
    fn merge_busy_clears_text_question() {
        let merged = merge_cli_activity(
            SessionStatus::NeedsAttention,
            Some(CliActivity::Busy),
            true,
            Some("Question"),
        );
        assert_eq!(merged, SessionStatus::Working);
    }

    #[test]
    fn merge_idle_clears_inferred_prompt_even_with_pending_tool() {
        let merged = merge_cli_activity(
            SessionStatus::NeedsAttention,
            Some(CliActivity::Idle),
            true,
            Some("Bash"),
        );
        assert_eq!(merged, SessionStatus::WaitingForInput);
    }
}

#[cfg(test)]
mod placeholder_tests {
    use super::*;
    use crate::session::source::{DetectedSession, DetectionDiagnostics, SessionKind};
    use std::io::Write;
    use std::path::PathBuf;
    use std::time::Duration;

    /// The alert rules count from the last message, not from the file time:
    /// a line that is not a message (c9watch's rename writes `custom-title`)
    /// moves the file time but not `last_message_ms`.
    #[test]
    fn claude_sessions_carry_the_time_of_their_last_message() {
        let tmp = tempfile::tempdir().unwrap();
        let project = tmp.path().join("-tmp-proj");
        std::fs::create_dir_all(&project).unwrap();
        let id = "22222222-3333-4444-5555-666666666666";
        let mut file = std::fs::File::create(project.join(format!("{id}.jsonl"))).unwrap();
        for line in [
            r#"{"type":"user","uuid":"u1","timestamp":"2026-01-01T00:00:00Z","message":{"role":"user","content":"hi"}}"#,
            r#"{"type":"assistant","uuid":"u2","timestamp":"2026-01-01T00:00:02Z","message":{"id":"m2","model":"<synthetic>","role":"assistant","stop_reason":"stop_sequence","stop_sequence":"","type":"message","usage":{"input_tokens":0,"output_tokens":0},"content":[{"type":"text","text":"API Error: 500"}]},"isApiErrorMessage":true}"#,
            r#"{"type":"custom-title","customTitle":"renamed","sessionId":"22222222-3333-4444-5555-666666666666"}"#,
        ] {
            writeln!(file, "{line}").unwrap();
        }
        drop(file);
        let detected = DetectedSession {
            pid: 12346,
            cwd: PathBuf::from("/tmp/proj"),
            project_path: project,
            session_id: Some(id.to_string()),
            project_name: "proj".to_string(),
            kind: SessionKind::Interactive,
            entrypoint: None,
            started_at_ms: None,
            official_name: None,
            cli_activity: None,
            cli_reports_prompts: false,
            provider: SessionProvider::ClaudeCode,
            surface: SessionSurface::ClaudeCode,
            agent_kind: AgentKind::Root,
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
            process_start_secs: None,
            teammate: None,
            transcript_file: None,
        };
        let (sessions, _) =
            enrich_detected_sessions(vec![detected], DetectionDiagnostics::default()).unwrap();
        assert_eq!(sessions.len(), 1);
        let s = &sessions[0];
        assert_eq!(s.last_message_ms, Some(1_767_225_602_000));
        assert!(s.turn_ended_with_error);
        // `modified` is still the file time, as `list` prints it, and the
        // stall clock gets the file time too.
        let modified = DateTime::parse_from_rfc3339(&s.modified).unwrap();
        assert!(modified.timestamp_millis() > 1_767_225_602_000);
        assert_eq!(s.transcript_modified_ms, Some(modified.timestamp_millis()));
    }

    #[test]
    fn cli_placeholder_session_has_valid_modified_from_started_at_ms() {
        // CLI-sourced session with no JSONL → must still produce parseable RFC3339
        // `modified` so `new Date(modified).getTime()` doesn't yield NaN on the
        // frontend (which would scramble sort/group ordering).
        let tmp = tempfile::tempdir().unwrap();
        let detected = DetectedSession {
            pid: 12345,
            cwd: PathBuf::from("/tmp/nonexistent"),
            project_path: tmp.path().join("never-existed"),
            session_id: Some("11111111-2222-3333-4444-555555555555".to_string()),
            project_name: "nonexistent".to_string(),
            kind: SessionKind::Interactive,
            entrypoint: None,
            started_at_ms: Some(1_700_000_000_000),
            official_name: None,
            cli_activity: None,
            cli_reports_prompts: false,
            provider: SessionProvider::ClaudeCode,
            surface: SessionSurface::ClaudeCode,
            agent_kind: AgentKind::Root,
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
            process_start_secs: None,
            teammate: None,
            transcript_file: None,
        };
        let (sessions, _) =
            enrich_detected_sessions(vec![detected], DetectionDiagnostics::default()).unwrap();
        assert_eq!(sessions.len(), 1, "CLI placeholder should be emitted");
        let s = &sessions[0];
        assert!(!s.modified.is_empty(), "modified must not be empty");
        let parsed = DateTime::parse_from_rfc3339(&s.modified);
        assert!(
            parsed.is_ok(),
            "modified must parse as RFC3339, got: {}",
            s.modified
        );
        assert_eq!(s.started_at_ms, Some(1_700_000_000_000));
        assert_eq!(s.source_health, Some(SourceHealth::Partial));

        // A JSONL that simply hasn't been flushed yet is an expected state for a
        // freshly-detected CLI session, not an error — it shouldn't spam the log
        // on every ~3.5s poll for as long as the session is running.
        assert!(
            !crate::debug_log::get_logs().iter().any(|entry| entry
                .message
                .contains("11111111-2222-3333-4444-555555555555")),
            "missing JSONL must not log a warning"
        );
    }

    #[test]
    fn away_fields_are_filled_without_leaking_tool_arguments_or_paths() {
        let tmp = tempfile::tempdir().unwrap();
        let id = "aaaaaaaa-2222-3333-4444-555555555555";
        let lines = [
            serde_json::json!({"type": "user", "uuid": "u1", "timestamp": "2026-10-14T10:00:00Z",
                "message": {"role": "user", "content": "run the tests"}}),
            serde_json::json!({"type": "assistant", "uuid": "a1", "timestamp": "2026-10-14T10:00:05Z",
                "message": {"model": "m", "id": "msg1", "role": "assistant", "content": [{"type": "text",
                    "text": "<system-reminder>hidden</system-reminder>All tests pass,\nready for review."}]}}),
            serde_json::json!({"type": "assistant", "uuid": "a2", "timestamp": "2026-10-14T10:00:06Z",
                "message": {"model": "m", "id": "msg2", "role": "assistant", "content": [{"type": "tool_use", "id": "t1",
                    "name": "Bash", "input": {"command": "cat ~/.secret-token"}}]}}),
        ];
        let body: String = lines.iter().map(|l| format!("{l}\n")).collect();
        std::fs::write(tmp.path().join(format!("{id}.jsonl")), body).unwrap();
        let detected = DetectedSession {
            pid: 12346,
            cwd: PathBuf::from("/tmp/nonexistent"),
            project_path: tmp.path().to_path_buf(),
            session_id: Some(id.to_string()),
            project_name: "nonexistent".to_string(),
            kind: SessionKind::Interactive,
            entrypoint: None,
            started_at_ms: Some(1_700_000_000_000),
            official_name: None,
            cli_activity: None,
            cli_reports_prompts: false,
            provider: SessionProvider::ClaudeCode,
            surface: SessionSurface::ClaudeCode,
            agent_kind: AgentKind::Root,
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
            process_start_secs: None,
            teammate: None,
            transcript_file: None,
        };
        let (sessions, _) =
            enrich_detected_sessions(vec![detected], DetectionDiagnostics::default()).unwrap();
        let s = &sessions[0];
        assert_eq!(
            s.last_assistant_message.as_deref(),
            Some("All tests pass, ready for review.")
        );
        assert_eq!(
            s.waiting_for,
            crate::session::away::waiting_for(&s.status, s.pending_tool_name.as_deref())
        );
        assert_eq!(
            s.transcript_path.as_deref(),
            Some(tmp.path().join(format!("{id}.jsonl")).as_path())
        );
        let json = serde_json::to_value(s).unwrap();
        assert_eq!(
            json["lastAssistantMessage"],
            "All tests pass, ready for review."
        );
        // The away fields name the tool only; arguments stay in their
        // existing field (pendingToolInput) and are not copied anywhere new.
        let away = format!("{}{}", json["waitingFor"], json["lastAssistantMessage"]);
        assert!(
            !away.contains("secret-token"),
            "tool arguments copied: {away}"
        );
        let text = json.to_string();
        assert!(!text.contains("transcriptPath"));
        assert!(!text.contains(&tmp.path().to_string_lossy().to_string()));
    }

    #[test]
    fn legacy_session_without_jsonl_still_skipped() {
        // Legacy backend leaves started_at_ms = None. Without JSONL, no message
        // count, no real data — keep dropping these to avoid the legacy ghost-pid bug.
        let tmp = tempfile::tempdir().unwrap();
        let detected = DetectedSession::with_legacy_defaults(
            42,
            PathBuf::from("/tmp/legacy"),
            tmp.path().join("legacy-empty"),
            Some("aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee".to_string()),
            "legacy".to_string(),
        );
        let (sessions, _) =
            enrich_detected_sessions(vec![detected], DetectionDiagnostics::default()).unwrap();
        assert!(
            sessions.is_empty(),
            "legacy empty-JSONL session must be skipped"
        );
    }

    /// Codex r3: a teammate whose transcript path no longer names the file
    /// selection matched is skipped, and a FIFO under a transcript's name
    /// never blocks enrichment of any session.
    #[cfg(unix)]
    #[test]
    fn enrichment_skips_a_swapped_teammate_transcript_and_never_blocks() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("projects").join("-repo");
        std::fs::create_dir_all(&dir).unwrap();
        let id = "aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee";
        let path = dir.join(format!("{id}.jsonl"));
        std::fs::write(
            &path,
            "{\"type\":\"user\",\"timestamp\":\"2026-11-03T00:00:00.000Z\",\"message\":{\"content\":\"hi\"}}\n",
        )
        .unwrap();
        let teammate = |file| DetectedSession {
            started_at_ms: Some(1),
            transcript_file: Some(file),
            ..DetectedSession::with_legacy_defaults(
                42,
                PathBuf::from("/tmp/repo"),
                dir.clone(),
                Some(id.to_string()),
                "repo".to_string(),
            )
        };
        let enrich = |d| {
            enrich_detected_sessions(vec![d], DetectionDiagnostics::default())
                .unwrap()
                .0
                .len()
        };
        let dir_meta = std::fs::metadata(&dir).unwrap();
        let same = crate::session::teammates::transcript_file_of(
            (
                std::os::unix::fs::MetadataExt::dev(&dir_meta),
                std::os::unix::fs::MetadataExt::ino(&dir_meta),
            ),
            &File::open(&path).unwrap(),
        )
        .unwrap();
        assert_eq!(enrich(teammate(same.clone())), 1);
        let other = crate::session::teammates::TranscriptFile {
            ino: same.ino + 1,
            ..same.clone()
        };
        assert_eq!(enrich(teammate(other)), 0);
        // The same file found in another dir.
        let moved = crate::session::teammates::TranscriptFile {
            dir: (same.dir.0, same.dir.1 + 1),
            ..same.clone()
        };
        assert_eq!(enrich(teammate(moved)), 0);
        // A FIFO in place of any session's transcript: the CLI placeholder
        // still renders, and nothing waits for a writer.
        std::fs::remove_file(&path).unwrap();
        let c = std::ffi::CString::new(path.to_str().unwrap()).unwrap();
        // SAFETY: `c` is a valid NUL-terminated path.
        assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
        let plain = DetectedSession {
            started_at_ms: Some(1),
            ..DetectedSession::with_legacy_defaults(
                42,
                PathBuf::from("/tmp/repo"),
                dir.clone(),
                Some(id.to_string()),
                "repo".to_string(),
            )
        };
        assert_eq!(enrich(plain), 1);
        assert_eq!(enrich(teammate(same)), 0);
    }

    #[test]
    fn native_title_cache_retries_after_read_failure_without_file_change() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("read-failure.jsonl");
        std::fs::write(
            &path,
            br#"{"type":"custom-title","customTitle":"recovered","sessionId":"s"}"#,
        )
        .unwrap();
        assert_eq!(
            get_cached_native_titles_with(&path, |_| {
                Err(std::io::Error::other("injected read failure"))
            }),
            NativeTitles::default()
        );
        assert_eq!(
            get_cached_native_titles(&path).custom.as_deref(),
            Some("recovered")
        );
    }

    /// The path flips to another file mid-read: the titles cached under
    /// the first file's stamp are its own, so a reader pinned to the new
    /// file is not served them.
    #[test]
    fn a_replaced_path_caches_titles_from_the_file_it_stamped() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("flip.jsonl");
        let next = tmp.path().join("next.jsonl");
        std::fs::write(
            &path,
            r#"{"type":"custom-title","customTitle":"a","sessionId":"s"}"#,
        )
        .unwrap();
        std::fs::write(
            &next,
            r#"{"type":"custom-title","customTitle":"b","sessionId":"s"}"#,
        )
        .unwrap();
        let titles = get_cached_native_titles_with(&path, |file| {
            std::fs::rename(&next, &path)?;
            crate::session::parser::native_titles_from(file)
        });
        assert_eq!(titles.custom.as_deref(), Some("a"));

        let pinned = std::fs::File::open(&path).unwrap();
        let titles = native_titles_cached(&path, &pinned, |file| {
            crate::session::parser::native_titles_from(file)
        });
        assert_eq!(titles.custom.as_deref(), Some("b"));
    }

    #[test]
    fn native_title_cache_invalidates_on_transcript_change_and_delete() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("synthetic-claude.jsonl");
        let mut file = std::fs::File::create(&path).unwrap();
        writeln!(
            file,
            r#"{{"type":"custom-title","customTitle":"first","sessionId":"synthetic"}}"#
        )
        .unwrap();
        drop(file);

        assert_eq!(
            get_cached_native_titles(&path).custom.as_deref(),
            Some("first")
        );
        assert_eq!(
            get_cached_native_titles(&path).custom.as_deref(),
            Some("first")
        );

        let mut file = std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap();
        writeln!(
            file,
            r#"{{"type":"custom-title","customTitle":"second","sessionId":"synthetic"}}"#
        )
        .unwrap();
        drop(file);

        assert_eq!(
            get_cached_native_titles(&path).custom.as_deref(),
            Some("second")
        );
        std::fs::remove_file(&path).unwrap();
        assert_eq!(get_cached_native_titles(&path), NativeTitles::default());
    }

    #[test]
    fn count_messages_in_jsonl_counts_and_caches() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("count.jsonl");
        std::fs::write(
            &path,
            concat!(
                r#"{"type":"user","message":{"content":"hello"}}"#,
                "\n",
                r#"{"type":"assistant","message":{"content":"hi"}}"#,
                "\n",
            ),
        )
        .unwrap();

        assert_eq!(count_messages_in_jsonl(&path), 2);
        // Same file, unchanged -- must return the cached count, not recount.
        assert_eq!(count_messages_in_jsonl(&path), 2);
    }

    #[test]
    fn count_messages_in_jsonl_unchanged_fast_path_skips_validation_until_deadline() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("count-unchanged-budget.jsonl");
        std::fs::write(
            &path,
            format!("{}\n", r#"{"type":"user","message":{"content":"hello"}}"#),
        )
        .unwrap();
        assert!(FileVersion::read(&path)
            .unwrap()
            .supports_unchanged_fast_path());

        let t0 = Instant::now();
        assert_eq!(count_messages_in_jsonl_at(&path, t0), 1);
        assert_eq!(
            TRANSCRIPT_FACTS_CACHE
                .lock()
                .unwrap()
                .get(&path)
                .unwrap()
                .last_prefix_validation_bytes,
            0
        );

        // An unchanged strong stamp before the deadline must be a true
        // zero-content-I/O fast path, including for a small exact-prefix file.
        assert_eq!(
            count_messages_in_jsonl_at(&path, t0 + Duration::from_secs(1)),
            1
        );
        assert_eq!(
            TRANSCRIPT_FACTS_CACHE
                .lock()
                .unwrap()
                .get(&path)
                .unwrap()
                .last_prefix_validation_bytes,
            0
        );

        // The same unchanged file is fully verified once the injectable clock
        // crosses the deadline; no wall-clock sleep is needed.
        assert_eq!(
            count_messages_in_jsonl_at(
                &path,
                t0 + crate::session::cache::PREFIX_FULL_REVALIDATION_INTERVAL
                    + Duration::from_secs(1),
            ),
            1
        );
        let cache = TRANSCRIPT_FACTS_CACHE.lock().unwrap();
        let entry = cache.get(&path).unwrap();
        assert_eq!(
            entry.last_prefix_validation_bytes,
            entry.offset * 2,
            "deadline must perform a full small-prefix validation"
        );
    }

    #[test]
    fn count_messages_in_jsonl_counts_only_new_lines_on_append() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("count-incremental.jsonl");
        std::fs::write(
            &path,
            format!("{}\n", r#"{"type":"user","message":{"content":"one"}}"#),
        )
        .unwrap();
        assert_eq!(count_messages_in_jsonl(&path), 1);

        let mut file = std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap();
        writeln!(
            file,
            r#"{{"type":"assistant","message":{{"content":"two"}}}}"#
        )
        .unwrap();
        writeln!(
            file,
            r#"{{"type":"assistant","message":{{"content":"three"}}}}"#
        )
        .unwrap();
        drop(file);

        assert_eq!(count_messages_in_jsonl(&path), 3);
    }

    /// Codex r5: a pinned transcript's count goes through the same cache,
    /// keyed by its path and stamped from the descriptor, and an append is
    /// read from the cached offset instead of from the start.
    #[test]
    fn a_pinned_count_is_cached_and_read_incrementally() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("count-pinned.jsonl");
        std::fs::write(
            &path,
            format!("{}\n", r#"{"type":"user","message":{"content":"one"}}"#),
        )
        .unwrap();
        let pinned = std::fs::File::open(&path).unwrap();
        let t0 = Instant::now();
        assert_eq!(count_messages_cached(&path, &pinned, t0), 1);
        let first_offset = TRANSCRIPT_FACTS_CACHE.lock().unwrap()[&path].offset;
        let mut file = std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap();
        writeln!(
            file,
            r#"{{"type":"assistant","message":{{"content":"two"}}}}"#
        )
        .unwrap();
        drop(file);
        assert_eq!(count_messages_cached(&path, &pinned, t0), 2);
        let entry_offset = TRANSCRIPT_FACTS_CACHE.lock().unwrap()[&path].offset;
        assert!(entry_offset > first_offset);
        // A different file now at the path does not change what the pinned
        // descriptor counts.
        std::fs::remove_file(&path).unwrap();
        std::fs::write(&path, "").unwrap();
        assert_eq!(count_messages_cached(&path, &pinned, t0), 2);
    }

    #[test]
    fn count_messages_in_jsonl_reparses_same_inode_equal_length_rewrite() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("count-rewrite.jsonl");
        let original = concat!(
            r#"{"type":"user","message":{"content":"one"}}"#,
            "\n",
            r#"{"type":"assistant","message":{"content":"two"}}"#,
            "\n",
        );
        std::fs::write(&path, original).unwrap();
        let before = FileVersion::read(&path).unwrap();
        assert_eq!(count_messages_in_jsonl(&path), 2);

        // Rewrite in place with exactly the same byte length but only one
        // counted message. This must not be mistaken for an empty append.
        let replacement_line = r#"{"type":"assistant","message":{"content":"new"}}"#;
        let replacement = format!(
            "{}{}\n",
            replacement_line,
            " ".repeat(original.len() - replacement_line.len() - 1)
        );
        assert_eq!(replacement.len(), original.len());
        std::fs::write(&path, replacement).unwrap();
        let after = FileVersion::read(&path).unwrap();
        #[cfg(unix)]
        assert_eq!(
            before.identity, after.identity,
            "rewrite should keep the inode"
        );

        assert_eq!(count_messages_in_jsonl(&path), 1);
    }

    #[test]
    fn count_messages_in_jsonl_retries_partial_trailing_line() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("count-partial.jsonl");
        let first = r#"{"type":"user","message":{"content":"one"}}"#;
        let second = r#"{"type":"assistant","message":{"content":"two"}}"#;
        std::fs::write(&path, format!("{first}\n")).unwrap();
        assert_eq!(count_messages_in_jsonl(&path), 1);

        let mut file = std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap();
        write!(file, "{second}").unwrap();
        drop(file);
        assert_eq!(count_messages_in_jsonl(&path), 1);

        let mut file = std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap();
        writeln!(file).unwrap();
        drop(file);
        assert_eq!(count_messages_in_jsonl(&path), 2);
    }

    #[test]
    fn count_messages_in_jsonl_skips_system_injected_user_messages() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("count-system.jsonl");
        std::fs::write(
            &path,
            format!(
                "{}\n",
                r#"{"type":"user","message":{"content":"<command-name>/exit</command-name>"}}"#
            ),
        )
        .unwrap();
        assert_eq!(count_messages_in_jsonl(&path), 0);
    }

    #[test]
    fn count_messages_in_jsonl_missing_file_returns_zero() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("does-not-exist.jsonl");
        assert_eq!(count_messages_in_jsonl(&path), 0);
    }

    #[test]
    fn count_messages_in_jsonl_falls_back_to_full_recount_when_file_replaced() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("count-replaced.jsonl");
        std::fs::write(
            &path,
            concat!(
                r#"{"type":"user","message":{"content":"a"}}"#,
                "\n",
                r#"{"type":"assistant","message":{"content":"b"}}"#,
                "\n",
            ),
        )
        .unwrap();
        assert_eq!(count_messages_in_jsonl(&path), 2);

        std::fs::remove_file(&path).unwrap();
        std::fs::write(
            &path,
            format!(
                "{}\n",
                r#"{"type":"user","message":{"content":"replaced"}}"#
            ),
        )
        .unwrap();
        assert_eq!(count_messages_in_jsonl(&path), 1);
    }

    #[test]
    fn count_messages_in_jsonl_large_middle_rewrite_revalidates_after_deadline() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("count-large-middle-rewrite.jsonl");
        let filler = format!(r#"{{"type":"system","padding":"{}"}}"#, "x".repeat(1024));
        let filler_line = format!("{filler}\n");
        let first_message = r#"{"type":"user","message":{"content":"first"}}"#;
        let middle_old = r#"{"type":"assistant","message":{"content":"middle"}}"#;
        let middle_new = middle_old.replace("\"assistant\"", "\"system   \"");
        assert_eq!(middle_old.len(), middle_new.len());

        let mut original = format!("{first_message}\n");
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
        assert_eq!(count_messages_in_jsonl_at(&path, t0), 2);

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

        // The bounded guard deliberately does not inspect the middle. This
        // is the documented, short-lived stale window before the deadline.
        assert_eq!(
            count_messages_in_jsonl_at(&path, t0 + Duration::from_secs(1)),
            2
        );

        // No wall-clock sleep: the injectable clock forces the deadline and
        // the full prefix validation must discover the changed assistant row.
        assert_eq!(
            count_messages_in_jsonl_at(
                &path,
                t0 + crate::session::cache::PREFIX_FULL_REVALIDATION_INTERVAL
                    + Duration::from_secs(1),
            ),
            1
        );
    }

    #[test]
    fn message_count_cache_evicts_oldest_paths() {
        let mut cache = HashMap::new();
        for i in 0..=TRANSCRIPT_FACTS_CACHE_MAX_ENTRIES {
            let path = PathBuf::from(format!("/synthetic/message-count-{i}.jsonl"));
            cache.insert(
                path,
                TranscriptFactsCacheEntry {
                    stamp: FileVersion {
                        len: i as u64,
                        modified_nanos: 1,
                        changed_nanos: 1_000_000_001,
                        identity: i as u64 + 1,
                    },
                    offset: i as u64,
                    value: TranscriptFacts {
                        message_count: i as u32,
                        titles: NativeTitles::default(),
                    },
                    prefix: None,
                    next_full_verify_offset: 0,
                    last_full_validation_at: Instant::now(),
                    last_prefix_validation_bytes: 0,
                    last_access: Instant::now()
                        - std::time::Duration::from_secs(
                            (TRANSCRIPT_FACTS_CACHE_MAX_ENTRIES - i + 1) as u64,
                        ),
                },
            );
        }
        evict_oldest_transcript_facts_entries(&mut cache);

        assert_eq!(cache.len(), TRANSCRIPT_FACTS_CACHE_MAX_ENTRIES);
        assert!(!cache.contains_key(&PathBuf::from("/synthetic/message-count-0.jsonl")));
    }
}

#[cfg(test)]
mod repair_regressions {
    use super::*;

    fn fixture() -> tempfile::TempDir {
        // macOS exposes its temporary root through /var -> /private/var.
        // Fixtures use a real parent; product IO must still reject symlinks.
        let parent = std::env::temp_dir().canonicalize().unwrap();
        tempfile::tempdir_in(parent).unwrap()
    }
    fn pending(id: Option<&str>, agent: Option<&str>) -> HookSessionState {
        serde_json::from_value(serde_json::json!({"pending":[{"toolName":"Bash","agentId":agent,"requestedAt":1,"toolUseId":id}]})).unwrap()
    }
    const CALL: &str = r#"{"type":"assistant","uuid":"u1","timestamp":"2026-09-23T00:00:00Z","message":{"model":"m","id":"msg1","role":"assistant","content":[{"type":"tool_use","id":"old","name":"Bash","input":{"command":"make"}}]}}"#;
    const DONE: &str = r#"{"type":"user","uuid":"u2","timestamp":"2026-09-23T00:00:01Z","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"old","content":"done"}]}}"#;
    #[test]
    fn unresolved_call_outside_fifty_line_tail_remains_attention() {
        let dir = fixture();
        let path = dir.path().join("s1.jsonl");
        let progress = "{\"type\":\"progress\"}\n".repeat(60);
        std::fs::write(&path, format!("{CALL}\n{progress}")).unwrap();
        assert!(
            open_hook_prompt(&pending(Some("old"), None), &path).is_some(),
            "tail absence was treated as resolution"
        );
    }
    #[test]
    fn malformed_or_truncated_transcript_is_uncertain_not_resolved() {
        let dir = fixture();
        let path = dir.path().join("s1.jsonl");
        std::fs::write(&path, "malformed\n").unwrap();
        assert!(open_hook_prompt(&pending(Some("old"), None), &path).is_some());
        std::fs::write(
            &path,
            format!("{}\n{CALL}\n", "{\"type\":\"progress\"}\n".repeat(40_000)),
        )
        .unwrap();
        assert!(open_hook_prompt(&pending(Some("old"), None), &path).is_some());
    }
    #[test]
    fn resolved_old_call_does_not_attach_to_new_bash_call() {
        let dir = fixture();
        let path = dir.path().join("s1.jsonl");
        std::fs::write(
            &path,
            format!("{CALL}\n{DONE}\n{}\n", CALL.replace("\"old\"", "\"new\"")),
        )
        .unwrap();
        assert!(
            open_hook_prompt(&pending(Some("old"), None), &path).is_none(),
            "resolved request attached to a newer Bash"
        );
    }
    #[test]
    fn uncorrelated_prompt_does_not_acquire_an_unrelated_calls_arguments() {
        let dir = fixture();
        let path = dir.path().join("s1.jsonl");
        std::fs::write(&path, CALL).unwrap();
        let p = pending(None, None).pending.remove(0);
        assert!(crate::claude_hooks::prompt_input(&p, &path).is_none());
        let p = pending(Some("old"), None).pending.remove(0);
        assert_eq!(
            crate::claude_hooks::prompt_input(&p, &path).unwrap()["command"],
            "make",
            "bound tool input must stay exposed"
        );
    }
    #[test]
    fn genuine_subagent_prompt_is_preserved_and_its_exact_result_resolves_it() {
        let dir = fixture();
        let path = dir.path().join("s1.jsonl");
        let sub = dir.path().join("s1/subagents");
        std::fs::create_dir_all(&sub).unwrap();
        let child = sub.join("agent-a1.jsonl");
        std::fs::write(&child, CALL).unwrap();
        assert!(open_hook_prompt(&pending(Some("old"), Some("a1")), &path).is_some());
        std::fs::write(&child, format!("{CALL}\n{DONE}\n")).unwrap();
        assert!(open_hook_prompt(&pending(Some("old"), Some("a1")), &path).is_none());
    }
    #[test]
    fn cli_precedence_and_idle_text_questions_stay_unchanged() {
        assert_eq!(
            merge_cli_activity(
                SessionStatus::Working,
                Some(CliActivity::Waiting),
                true,
                None
            ),
            SessionStatus::NeedsAttention
        );
        assert_eq!(
            merge_cli_activity(
                SessionStatus::NeedsAttention,
                Some(CliActivity::Busy),
                true,
                Some("Bash")
            ),
            SessionStatus::Working
        );
        assert_eq!(
            merge_cli_activity(
                SessionStatus::NeedsAttention,
                Some(CliActivity::Idle),
                true,
                Some("Bash")
            ),
            SessionStatus::WaitingForInput
        );
        assert_eq!(
            merge_cli_activity(
                SessionStatus::NeedsAttention,
                Some(CliActivity::Idle),
                true,
                Some("Question")
            ),
            SessionStatus::NeedsAttention
        );
        assert_eq!(
            merge_cli_activity(SessionStatus::NeedsAttention, None, false, Some("Bash")),
            SessionStatus::NeedsAttention
        );
    }
}

#[cfg(test)]
mod notification_preview_tests {
    use super::*;
    #[test]
    fn skips_thinking_and_stops_at_new_user_turn() {
        let assistant: crate::session::SessionEntry = serde_json::from_str(r#"{"type":"assistant","uuid":"a","timestamp":"2026-09-06T00:00:00Z","message":{"role":"assistant","model":"test","id":"msg-test","content":[{"type":"text","text":"Visible reply"},{"type":"thinking","thinking":"Private thought"}]}}"#).unwrap();
        assert_eq!(
            notification_preview_from_entries(std::slice::from_ref(&assistant)).as_deref(),
            Some("Visible reply")
        );
        let user = serde_json::from_str(
            r#"{"type":"user","uuid":"u","timestamp":"2026-09-06T00:01:00Z","message":{"role":"user","content":"Next request"}}"#,
        )
        .unwrap();
        assert_eq!(notification_preview_from_entries(&[assistant, user]), None);
    }
}

#[cfg(test)]
mod hook_prompt_tests {
    use super::*;

    fn fixture() -> tempfile::TempDir {
        // macOS exposes its temporary root through /var -> /private/var.
        // Fixtures use a real parent; product IO must still reject symlinks.
        let parent = std::env::temp_dir().canonicalize().unwrap();
        tempfile::tempdir_in(parent).unwrap()
    }

    const PENDING_BASH: &str = r#"{"type":"assistant","uuid":"u1","timestamp":"2026-09-23T00:00:00Z","message":{"model":"m","id":"msg1","role":"assistant","content":[{"type":"tool_use","id":"toolu_b","name":"Bash","input":{"command":"make"}}],"stop_reason":null,"stop_sequence":null}}"#;
    const BASH_RESULT: &str = r#"{"type":"user","uuid":"u2","timestamp":"2026-09-23T00:00:01Z","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"toolu_b","content":"The user doesn't want to proceed","is_error":true}]}}"#;

    fn prompt(agent_id: Option<&str>, tool_name: &str) -> PendingPermission {
        PendingPermission {
            agent_id: agent_id.map(str::to_owned),
            tool_name: tool_name.to_owned(),
            requested_at: 1,
            tool_use_id: Some("toolu_b".into()),
        }
    }

    fn state(pending: Vec<PendingPermission>) -> HookSessionState {
        HookSessionState {
            pending,
            ..Default::default()
        }
    }

    #[test]
    fn main_thread_prompt_needs_matching_unresolved_call() {
        let dir = fixture();
        let file = dir.path().join("s1.jsonl");
        std::fs::write(&file, format!("{PENDING_BASH}\n")).unwrap();

        let open = open_hook_prompt(&state(vec![prompt(None, "Bash")]), &file);
        assert_eq!(open.map(|p| p.tool_name), Some("Bash".to_string()));
        // A different call id absent from this window is uncertain, not resolved.
        let mut other = prompt(None, "Write");
        other.tool_use_id = Some("missing-call".into());
        assert!(open_hook_prompt(&state(vec![other]), &file).is_some());

        // A rejected dialog fires no hook, but the transcript records the result.
        std::fs::write(&file, format!("{PENDING_BASH}\n{BASH_RESULT}\n")).unwrap();
        assert_eq!(
            open_hook_prompt(&state(vec![prompt(None, "Bash")]), &file),
            None
        );
    }

    #[test]
    fn subagent_prompt_checks_the_subagent_transcript() {
        let dir = fixture();
        let file = dir.path().join("s1.jsonl");
        std::fs::write(&file, "").unwrap();
        let pending = state(vec![prompt(Some("a1"), "Bash")]);

        // No subagent transcript on disk: trust the hook.
        assert!(open_hook_prompt(&pending, &file).is_some());

        let subagents = dir.path().join("s1").join("subagents");
        std::fs::create_dir_all(&subagents).unwrap();
        let transcript = subagents.join("agent-a1.jsonl");
        std::fs::write(&transcript, format!("{PENDING_BASH}\n")).unwrap();
        assert!(open_hook_prompt(&pending, &file).is_some());
        std::fs::write(&transcript, format!("{PENDING_BASH}\n{BASH_RESULT}\n")).unwrap();
        assert!(open_hook_prompt(&pending, &file).is_none());
    }

    /// A teammate's lost completion hook: the subagent transcript, opened
    /// through the checked dir, resolves the prompt.
    #[cfg(unix)]
    #[test]
    fn a_pinned_subagent_prompt_checks_the_subagent_transcript() {
        let root = fixture();
        let projects = root.path().join("projects");
        let project = projects.join("p");
        std::fs::create_dir_all(&project).unwrap();
        let file = project.join("s1.jsonl");
        std::fs::write(&file, "").unwrap();
        let pinned = Pinned(std::fs::File::open(&file).unwrap());
        let pending = state(vec![prompt(Some("a1"), "Bash")]);
        let open = || pinned_hook_prompt(&pending, &project, "s1", &pinned);

        // No subagent transcript on disk: the prompt stays open.
        assert!(open().is_some());

        let subagents = project.join("s1").join("subagents");
        std::fs::create_dir_all(&subagents).unwrap();
        let transcript = subagents.join("agent-a1.jsonl");
        std::fs::write(&transcript, format!("{PENDING_BASH}\n")).unwrap();
        assert!(open().is_some());
        std::fs::write(&transcript, format!("{PENDING_BASH}\n{BASH_RESULT}\n")).unwrap();
        assert!(open().is_none());

        // A symlinked component is not followed: the prompt stays open.
        let elsewhere = root.path().join("elsewhere");
        std::fs::rename(project.join("s1"), &elsewhere).unwrap();
        std::os::unix::fs::symlink(&elsewhere, project.join("s1")).unwrap();
        assert!(open().is_some());
        std::fs::remove_file(project.join("s1")).unwrap();
        std::fs::rename(&elsewhere, project.join("s1")).unwrap();
        std::os::unix::fs::symlink(
            subagents.join("agent-a1.jsonl"),
            subagents.join("agent-a2.jsonl"),
        )
        .unwrap();
        let other = state(vec![prompt(Some("a2"), "Bash")]);
        assert!(pinned_hook_prompt(&other, &project, "s1", &pinned).is_some());

        // A transcript from another project dir is not checked against it.
        let other_project = projects.join("q");
        std::fs::create_dir_all(&other_project).unwrap();
        assert!(pinned_hook_prompt(&pending, &other_project, "s1", &pinned).is_some());
    }

    #[test]
    fn subagent_ids_cannot_escape_the_session_directory() {
        assert_eq!(subagent_transcript(Path::new("/p/s1.jsonl"), "../x"), None);
        assert_eq!(
            subagent_transcript(Path::new("/p/s1.jsonl"), "a1"),
            Some(PathBuf::from("/p/s1/subagents/agent-a1.jsonl"))
        );
    }
}

#[cfg(test)]
mod message_count_tests {
    use super::count_messages_in_lines;

    /// The count as it was made before `line_is_message`: every line built
    /// as a `serde_json::Value`. The reference for the test below.
    fn count_messages_with_value(lines: &[String]) -> u32 {
        let mut count = 0u32;
        for line in lines {
            if let Ok(value) = serde_json::from_str::<serde_json::Value>(line) {
                if let Some(msg_type) = value.get("type").and_then(|t| t.as_str()) {
                    match msg_type {
                        "assistant" => count += 1,
                        "user" => {
                            // Skip system-injected user messages
                            if let Some(content) = value
                                .get("message")
                                .and_then(|m| m.get("content"))
                                .and_then(|c| c.as_str())
                            {
                                if !crate::session::parser::is_system_content(content) {
                                    count += 1;
                                }
                            } else {
                                // Array content (tool results) — still count them
                                count += 1;
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
        count
    }

    #[test]
    fn counts_match_the_value_based_count_line_by_line() {
        let lines = [
            r#"{"type":"assistant","message":{"content":[{"type":"text","text":"hi"}]}}"#,
            r#"{"type":"user","message":{"role":"user","content":"Hello"}}"#,
            r#"{"type":"user","message":{"content":"<local-command-stdout>x</local-command-stdout>"}}"#,
            r#"{"type":"user","message":{"content":"<command-name>/clear</command-name>"}}"#,
            r#"{"type":"user","message":{"content":[{"type":"tool_result","content":"ok"}]}}"#,
            r#"{"type":"user"}"#,
            r#"{"type":"user","message":null}"#,
            r#"{"type":"user","message":"text"}"#,
            r#"{"type":"user","message":[1,2]}"#,
            r#"{"type":"user","message":{"content":null}}"#,
            r#"{"type":"user","message":{"content":7}}"#,
            r#"{"type":"user","message":{"content":{"a":[1,{"b":2}]}}}"#,
            r#"{"message":{"content":"Hello"},"type":"user"}"#,
            r#"{"message":{"content":"<command-name>/x</command-name>"},"uuid":"u","type":"user"}"#,
            // Escapes: the content is compared after unescaping.
            r#"{"type":"user","message":{"content":"\u003ccommand-name\u003e/x"}}"#,
            r#"{"type":"user","message":{"content":"line\nbreak \"quoted\" \ud83d\ude00"}}"#,
            // Duplicate keys: the last one wins.
            r#"{"type":"summary","type":"assistant"}"#,
            r#"{"type":"assistant","type":"summary"}"#,
            r#"{"type":"user","message":{"content":"Hello"},"message":{"content":"<command-name>/x</command-name>"}}"#,
            r#"{"type":"user","message":{"content":"<command-name>/x</command-name>","content":"Hello"}}"#,
            // Other entry types and other shapes.
            r#"{"type":"summary","summary":"s"}"#,
            r#"{"type":"system","content":"x"}"#,
            r#"{"type":"custom-title","customTitle":"t"}"#,
            r#"{"type":"file-history-snapshot","snapshot":{"a":{"b":[true,false,null,1.5,-2,3e4]}}}"#,
            r#"{"type":7}"#,
            r#"{"type":null}"#,
            r#"{"type":["assistant"]}"#,
            r#"{"type":{"assistant":1}}"#,
            r#"{"Type":"assistant"}"#,
            r#"{}"#,
            r#"[]"#,
            r#"["assistant"]"#,
            r#""assistant""#,
            r#"42"#,
            r#"null"#,
            r#"true"#,
            // Not JSON, or not one complete JSON value.
            r#""#,
            r#"   "#,
            r#"{"type":"assistant""#,
            r#"{"type":"assistant"} trailing"#,
            r#"{"type":"assistant"}{"type":"assistant"}"#,
            r#"{"type":"assistant",}"#,
            r#"{type:"assistant"}"#,
            r#"{"type":"assistant","x":tru}"#,
            r#"{"type":"assistant","x":"unterminated}"#,
            r#"{"type":"assistant","x":[1,2}"#,
            r#"  {"type" : "assistant" , "message" : { "content" : "a" } }  "#,
        ];
        for line in lines {
            let one = [line.to_string()];
            assert_eq!(
                count_messages_in_lines(&one),
                count_messages_with_value(&one),
                "line: {line}"
            );
        }
        let all: Vec<String> = lines.iter().map(|l| l.to_string()).collect();
        assert_eq!(
            count_messages_in_lines(&all),
            count_messages_with_value(&all)
        );
        assert!(count_messages_in_lines(&all) > 5);
    }
}

/// Timing of one enrichment pass over a transcript that grows between
/// polls, as a working session's does. Not a test: it needs a real
/// transcript and prints numbers.
///
/// ```text
/// C9_BENCH_TRANSCRIPT=<path to a .jsonl> cargo test --release -p c9watch-core \
///     --no-default-features --features cli growing_transcript_bench -- --ignored --nocapture
/// ```
#[cfg(test)]
mod growing_transcript_bench {
    use std::io::Write;
    use std::time::Instant;

    #[test]
    #[ignore = "benchmark: set C9_BENCH_TRANSCRIPT to a transcript file"]
    fn growing_transcript_bench() {
        let Some(source) = std::env::var_os("C9_BENCH_TRANSCRIPT") else {
            eprintln!("C9_BENCH_TRANSCRIPT is not set");
            return;
        };
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("bench.jsonl");
        std::fs::copy(&source, &path).unwrap();
        let size_mb = std::fs::metadata(&path).unwrap().len() as f64 / 1e6;

        let read = |path: &std::path::Path| {
            let t = Instant::now();
            let count = super::count_messages_in_jsonl(path);
            let titles = super::live_native_titles(path, path, Instant::now());
            (t.elapsed().as_secs_f64() * 1000.0, count, titles)
        };
        let (cold_ms, count, titles) = read(&path);
        println!("transcript {size_mb:.1} MB, {count} messages, titles {titles:?}");
        println!("cold read: {cold_ms:.2} ms");
        let (same_ms, ..) = read(&path);
        println!("unchanged file: {same_ms:.3} ms");

        let mut grown = Vec::new();
        for i in 0..10 {
            let mut file = std::fs::OpenOptions::new()
                .append(true)
                .open(&path)
                .unwrap();
            writeln!(
                file,
                r#"{{"type":"assistant","uuid":"bench-{i}","message":{{"content":[]}}}}"#
            )
            .unwrap();
            drop(file);
            let (ms, new_count, _) = read(&path);
            assert_eq!(new_count, count + i + 1);
            grown.push(ms);
        }
        grown.sort_by(|a, b| a.total_cmp(b));
        println!(
            "after one appended line: median {:.3} ms, max {:.3} ms",
            grown[grown.len() / 2],
            grown[grown.len() - 1]
        );
    }
}

#[cfg(test)]
mod live_native_titles_tests {
    use super::*;
    use std::io::Write;

    const USER: &str = r#"{"type":"user","message":{"content":"one"}}"#;

    fn title(kind: &str, field: &str, value: &str) -> String {
        format!(r#"{{"type":"{kind}","{field}":"{value}","sessionId":"s"}}"#)
    }

    fn append(path: &Path, text: &str) {
        let mut file = std::fs::OpenOptions::new().append(true).open(path).unwrap();
        file.write_all(text.as_bytes()).unwrap();
    }

    fn whole_file_scan(path: &Path) -> NativeTitles {
        crate::session::parser::native_titles_from(File::open(path).unwrap())
            .unwrap()
            .0
    }

    /// A transcript that grows has only its new lines read: the cached
    /// offset moves forward and the titles match a scan of the whole file.
    #[test]
    fn appended_titles_are_read_from_the_cached_offset() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("live-titles-append.jsonl");
        std::fs::write(
            &path,
            format!(
                "{USER}\n{}\n{}\n",
                title("custom-title", "customTitle", "first"),
                title("ai-title", "aiTitle", "auto"),
            ),
        )
        .unwrap();
        let t0 = Instant::now();
        let titles = live_native_titles(&path, &path, t0);
        assert_eq!(titles.custom.as_deref(), Some("first"));
        assert_eq!(titles.ai.as_deref(), Some("auto"));
        let first_offset = TRANSCRIPT_FACTS_CACHE.lock().unwrap()[&path].offset;
        assert_eq!(first_offset, std::fs::metadata(&path).unwrap().len());

        append(
            &path,
            &format!(
                "{USER}\n{}\n",
                title("custom-title", "customTitle", "second")
            ),
        );
        let titles = live_native_titles(&path, &path, t0);
        assert_eq!(titles, whole_file_scan(&path));
        assert_eq!(titles.custom.as_deref(), Some("second"));
        assert_eq!(titles.ai.as_deref(), Some("auto"));
        let entry_offset = TRANSCRIPT_FACTS_CACHE.lock().unwrap()[&path].offset;
        assert!(entry_offset > first_offset);
        // The same entry serves the message count.
        assert_eq!(count_messages_in_jsonl_at(&path, t0), 2);
    }

    /// A title on a last line with no newline yet shows at once, as it did
    /// with the whole-file scan, and is not kept as a complete line.
    #[test]
    fn a_title_on_an_unterminated_last_line_is_read() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("live-titles-tail.jsonl");
        std::fs::write(
            &path,
            format!("{USER}\n{}", title("custom-title", "customTitle", "tail")),
        )
        .unwrap();
        let t0 = Instant::now();
        let titles = live_native_titles(&path, &path, t0);
        assert_eq!(titles, whole_file_scan(&path));
        assert_eq!(titles.custom.as_deref(), Some("tail"));
        assert_eq!(
            TRANSCRIPT_FACTS_CACHE.lock().unwrap()[&path].value.titles,
            NativeTitles::default()
        );

        // The line completes and another title follows.
        append(
            &path,
            &format!("\n{}\n", title("custom-title", "customTitle", "next")),
        );
        let titles = live_native_titles(&path, &path, t0);
        assert_eq!(titles, whole_file_scan(&path));
        assert_eq!(titles.custom.as_deref(), Some("next"));
    }

    /// The incremental reader refuses a transcript with a line that is not
    /// UTF-8. The titles then come from the whole-file scan, which keeps
    /// the titles before that line.
    #[test]
    fn a_transcript_with_a_non_utf8_line_keeps_the_scanned_titles() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("live-titles-bytes.jsonl");
        let mut bytes =
            format!("{}\n", title("custom-title", "customTitle", "before")).into_bytes();
        bytes.extend_from_slice(b"\xff\xfe not utf-8\n");
        bytes.extend_from_slice(
            format!("{}\n", title("custom-title", "customTitle", "after")).as_bytes(),
        );
        std::fs::write(&path, bytes).unwrap();
        let titles = live_native_titles(&path, &path, Instant::now());
        assert_eq!(titles, whole_file_scan(&path));
        assert_eq!(titles.custom.as_deref(), Some("before"));
    }

    /// A different, shorter file at the same path is read from its start.
    #[test]
    fn a_replaced_transcript_gets_its_own_titles() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("live-titles-replace.jsonl");
        std::fs::write(
            &path,
            format!(
                "{USER}\n{USER}\n{}\n",
                title("custom-title", "customTitle", "old")
            ),
        )
        .unwrap();
        let t0 = Instant::now();
        assert_eq!(
            live_native_titles(&path, &path, t0).custom.as_deref(),
            Some("old")
        );
        std::fs::remove_file(&path).unwrap();
        std::fs::write(&path, format!("{USER}\n")).unwrap();
        assert_eq!(
            live_native_titles(&path, &path, t0),
            NativeTitles::default()
        );
        assert_eq!(count_messages_in_jsonl_at(&path, t0), 1);
    }
}

/// A cache must not keep an ended session on screen (issue #131).
///
/// Each test runs two polls through the production path, with one detector
/// kept across them: `DetectorState::detect` (the Claude CLI source with its
/// real liveness check) and then `enrich_detected_sessions`. The fake
/// `claude agents --json` lists two sessions with real processes and a
/// transcript each. The first poll warms the cache under test. Then one
/// process is killed and reaped, while its registry row and its transcript
/// stay, as after a hard kill. The next poll must list only the other
/// session.
#[cfg(all(test, unix))]
mod ended_session_tests {
    use super::*;
    use crate::session::detector::encode_path_for_matching;
    use crate::session::detector_cli::test_support::{fixture_cli, with_process_table};
    use crate::session::{pid_is_alive, BackendMode, DetectorState};

    const ACTIVE: [SessionStatus; 3] = [
        SessionStatus::Working,
        SessionStatus::NeedsAttention,
        SessionStatus::WaitingForInput,
    ];
    /// When both fake sessions started, seconds since the epoch.
    const STARTED_SECS: u64 = 1_791_984_957;

    struct Fixture {
        _tmp: tempfile::TempDir,
        detector: DetectorState,
        ended: std::process::Child,
        kept: std::process::Child,
        ended_transcript: PathBuf,
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            for child in [&mut self.ended, &mut self.kept] {
                let _ = child.kill();
                let _ = child.wait();
            }
        }
    }

    fn running_process() -> std::process::Child {
        std::process::Command::new("sleep")
            .arg("300")
            .spawn()
            .expect("sleep should start")
    }

    fn write_transcript(home: &Path, cwd: &str, id: &str) -> PathBuf {
        let lines = [
            serde_json::json!({"type": "user", "uuid": "u1", "timestamp": "2026-10-14T10:00:00Z",
                "message": {"role": "user", "content": "run the tests"}}),
            serde_json::json!({"type": "custom-title", "customTitle": format!("title {id}"), "sessionId": id}),
            serde_json::json!({"type": "assistant", "uuid": "a1", "timestamp": "2026-10-14T10:00:05Z",
                "message": {"model": "m", "id": "msg1", "role": "assistant",
                    "content": [{"type": "tool_use", "id": "t1", "name": "Bash",
                        "input": {"command": "cargo test"}}]}}),
        ];
        let dir = home
            .join(".claude")
            .join("projects")
            .join(encode_path_for_matching(cwd));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(format!("{id}.jsonl"));
        let body: String = lines.iter().map(|l| format!("{l}\n")).collect();
        std::fs::write(&path, body).unwrap();
        path
    }

    /// `tag` keeps the session ids and paths of one test apart from the
    /// other's: the caches under test are process-wide.
    fn fixture(tag: &str) -> Fixture {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().join("home");
        let ended = running_process();
        let kept = running_process();
        let rows: Vec<serde_json::Value> = [("ended", ended.id()), ("kept", kept.id())]
            .into_iter()
            .map(|(name, pid)| {
                let cwd = format!("/tmp/c9watch-131-{tag}-{name}");
                let id = format!("sid-131-{tag}-{name}");
                write_transcript(&home, &cwd, &id);
                serde_json::json!({
                    "pid": pid, "cwd": cwd, "kind": "interactive",
                    "startedAt": STARTED_SECS * 1000 + 2000,
                    "sessionId": id, "status": "busy",
                })
            })
            .collect();
        std::fs::write(
            tmp.path().join("cli-output.json"),
            serde_json::Value::Array(rows).to_string() + "\n",
        )
        .unwrap();
        let ended_transcript = home
            .join(".claude")
            .join("projects")
            .join(encode_path_for_matching(&format!(
                "/tmp/c9watch-131-{tag}-ended"
            )))
            .join(format!("sid-131-{tag}-ended.jsonl"));
        // The real liveness check; only the start times are fixed.
        let source = with_process_table(fixture_cli(tmp.path()), home, pid_is_alive, |pids| {
            pids.iter().map(|&pid| (pid, STARTED_SECS)).collect()
        });
        Fixture {
            detector: DetectorState::for_test(Box::new(source), BackendMode::ForceCli),
            ended,
            kept,
            ended_transcript,
            _tmp: tmp,
        }
    }

    fn poll(detector: &mut DetectorState) -> Vec<Session> {
        let (detected, diagnostics) = detector.detect().expect("detect should work");
        enrich_detected_sessions(detected, diagnostics).unwrap().0
    }

    fn active_pids(sessions: &[Session]) -> Vec<u32> {
        let mut pids: Vec<u32> = sessions
            .iter()
            .filter(|s| ACTIVE.contains(&s.status))
            .map(|s| s.pid)
            .collect();
        pids.sort_unstable();
        pids
    }

    fn end(child: &mut std::process::Child) {
        child.kill().expect("kill should work");
        // Reaped, so the pid is gone and not a zombie.
        child.wait().expect("wait should work");
    }

    fn sorted(mut pids: Vec<u32>) -> Vec<u32> {
        pids.sort_unstable();
        pids
    }

    #[test]
    fn open_target_cache_does_not_keep_an_ended_session_active() {
        let mut fx = fixture("target");
        let (ended, kept) = (fx.ended.id(), fx.kept.id());

        let first = poll(&mut fx.detector);
        assert_eq!(active_pids(&first), sorted(vec![ended, kept]), "{first:?}");
        assert!(first.iter().all(|s| s.open_target.is_some()));
        assert!(crate::actions::open_target_cache_has(ended));

        end(&mut fx.ended);
        let next = poll(&mut fx.detector);
        assert_eq!(active_pids(&next), vec![kept], "{next:?}");
        assert!(next.iter().all(|s| s.pid != ended));
    }

    #[test]
    fn transcript_facts_cache_does_not_keep_an_ended_session_active() {
        let mut fx = fixture("facts");
        let (ended, kept) = (fx.ended.id(), fx.kept.id());

        let first = poll(&mut fx.detector);
        assert_eq!(active_pids(&first), sorted(vec![ended, kept]), "{first:?}");
        let card = first.iter().find(|s| s.pid == ended).unwrap();
        assert_eq!(card.message_count, 2);
        assert_eq!(
            card.custom_title.as_deref(),
            Some("title sid-131-facts-ended")
        );
        let cached = || {
            TRANSCRIPT_FACTS_CACHE
                .lock()
                .unwrap()
                .contains_key(&fx.ended_transcript)
        };
        assert!(cached());

        end(&mut fx.ended);
        // The transcript and its cache entry stay; the session does not.
        assert!(fx.ended_transcript.is_file());
        assert!(cached());
        let next = poll(&mut fx.detector);
        assert_eq!(active_pids(&next), vec![kept], "{next:?}");
        assert!(next.iter().all(|s| s.pid != ended));
    }
}

#[cfg(test)]
mod store_tests {
    use super::*;

    #[test]
    fn stored_transcript_facts_come_back_as_they_were() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("s1.jsonl");
        std::fs::write(
            &path,
            concat!(
                r#"{"type":"user","message":{"role":"user","content":"hi"}}"#,
                "\n",
                r#"{"type":"custom-title","customTitle":"Named by hand","sessionId":"s1"}"#,
                "\n",
            ),
        )
        .unwrap();
        let now = Instant::now();
        let stamp = FileVersion::read(&path).unwrap();
        let entry = refresh_incremental_entry(
            None,
            path.as_path(),
            stamp,
            now,
            TranscriptFacts::from_lines,
            TranscriptFacts::with_lines,
        )
        .unwrap();
        let facts = entry.value.clone();
        assert_eq!(facts.message_count, 1);
        assert_eq!(facts.titles.custom.as_deref(), Some("Named by hand"));
        let mut cache = HashMap::from([(path.clone(), entry)]);

        let stored = stored_facts_entries(&cache);
        if !stamp.supports_unchanged_fast_path() {
            assert!(stored.is_empty());
            return;
        }
        let text = serde_json::to_string(&stored).unwrap();
        let stored: StoredFactsEntries = serde_json::from_str(&text).unwrap();

        // An entry the process already has wins over the stored one.
        cache.get_mut(&path).unwrap().value.message_count = 7;
        seed_facts_cache(&mut cache, stored.clone(), now);
        assert_eq!(cache[&path].value.message_count, 7);

        let mut later = HashMap::new();
        seed_facts_cache(&mut later, stored, now);
        assert_eq!(later[&path].value, facts);
        assert_eq!(later[&path].stamp, stamp);
    }
}

#[cfg(test)]
mod tail_cache_tests {
    use super::*;
    use std::io::Write;

    fn user_line(text: &str) -> String {
        serde_json::json!({
            "type": "user", "uuid": text, "timestamp": "2026-01-08T15:23:03.096Z",
            "sessionId": "s1", "message": {"role": "user", "content": text}
        })
        .to_string()
    }

    #[test]
    fn an_unchanged_transcript_is_not_parsed_again_and_a_grown_one_is() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("s1.jsonl");
        std::fs::write(&path, format!("{}\n", user_line("one"))).unwrap();
        let now = Instant::now();
        let first = tail_entries_cached(&path, now).unwrap();
        assert_eq!(first.len(), 1);
        let again = tail_entries_cached(&path, now).unwrap();
        let strong = FileVersion::read(&path)
            .unwrap()
            .supports_unchanged_fast_path();
        assert_eq!(Arc::ptr_eq(&first, &again), strong);

        let mut file = std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap();
        writeln!(file, "{}", user_line("two")).unwrap();
        drop(file);
        let grown = tail_entries_cached(&path, now).unwrap();
        assert_eq!(grown.len(), 2);
        assert_eq!(
            grown.len(),
            crate::session::parse_last_n_entries(&path, TAIL_ENTRIES)
                .unwrap()
                .len()
        );

        // A tail too large to keep is read each time.
        let big = temp.path().join("big.jsonl");
        std::fs::write(
            &big,
            format!("{}\n", user_line(&"x".repeat(TAIL_CACHE_MAX_BYTES + 1))),
        )
        .unwrap();
        let first = tail_entries_cached(&big, now).unwrap();
        let again = tail_entries_cached(&big, now).unwrap();
        assert_eq!(first.len(), 1);
        assert!(!Arc::ptr_eq(&first, &again));

        assert!(tail_entries_cached(&temp.path().join("missing.jsonl"), now).is_err());
    }

    #[test]
    fn stored_titles_come_back_only_under_the_same_strong_stamp() {
        let strong = FileVersion {
            len: 10,
            modified_nanos: 1_700_000_000_123_456_789,
            changed_nanos: 1_700_000_000_123_456_789,
            identity: 42,
        };
        let weak = FileVersion {
            identity: 0,
            ..strong
        };
        let titles = NativeTitles {
            custom: Some("renamed".to_string()),
            ai: None,
        };
        let cached = |stamp| CachedTitles {
            stamp,
            titles: titles.clone(),
            resume: Some((8, vec![1, u64::MAX])),
        };
        let mut cache = HashMap::new();
        cache.insert(std::path::PathBuf::from("/p/a.jsonl"), cached(strong));
        cache.insert(std::path::PathBuf::from("/p/b.jsonl"), cached(weak));

        let json = serde_json::to_value(stored_titles(&cache)).unwrap();
        let stored: Vec<StoredTitles> = serde_json::from_value(json).unwrap();
        assert_eq!(stored.len(), 1, "a weak stamp is not stored");

        let mut seeded = HashMap::new();
        seed_titles(&mut seeded, stored);
        assert_eq!(
            seeded.get(std::path::Path::new("/p/a.jsonl")),
            Some(&cached(strong))
        );
    }

    /// A large transcript that only grew is not read from its start again;
    /// one that was rewritten is.
    #[test]
    fn titles_of_a_grown_large_transcript_are_read_on() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("t.jsonl");
        let title =
            |t: &str| format!(r#"{{"type":"custom-title","customTitle":"{t}","sessionId":"s"}}"#);
        let pad = format!(
            r#"{{"pad":"{}"}}"#,
            "x".repeat(TITLES_RESUME_MIN_BYTES as usize)
        );
        std::fs::write(
            &path,
            format!("{}\n{pad}\n{}", title("a"), &title("b")[..20]),
        )
        .unwrap();
        let custom = |may_rescan: bool| {
            let titles = get_cached_native_titles_with(&path, |file| {
                assert!(may_rescan, "read from the start again");
                crate::session::parser::native_titles_from(file)
            });
            titles.custom.unwrap()
        };
        let append = |text: &str| {
            let mut file = std::fs::OpenOptions::new()
                .append(true)
                .open(&path)
                .unwrap();
            file.write_all(text.as_bytes()).unwrap();
        };
        assert_eq!(custom(true), "a");
        // The cut line is finished, then lines without a title follow.
        append(&title("b")[20..]);
        assert_eq!(custom(false), "b");
        append("\n{}\n");
        assert_eq!(custom(false), "b");
        append(&format!("{}\n", title("c")));
        assert_eq!(custom(false), "c");

        std::fs::write(&path, format!("{}\n{pad}\n{pad}\n", title("d"))).unwrap();
        assert_eq!(custom(true), "d");

        // A whole read stops at a line that isn't UTF-8: so must a later one.
        let mut file = std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap();
        file.write_all(b"\xff\n").unwrap();
        assert_eq!(custom(false), "d");
        append(&format!("{}\n", title("e")));
        assert_eq!(custom(true), "d");
    }
}
