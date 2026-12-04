//! Filling the local index from the harness folders (M14 WP1).
//!
//! Two passes, both idempotent: over unchanged sources a second pass
//! changes nothing and reports zeros.
//!
//! - [`import_metadata`] (no transcript parsing of its own): the sessions
//!   that History and Cost show today, read with the same loaders, written
//!   as metadata and per-day cost rows; then a sweep of the indexed rows
//!   that marks a session gone when its source file is missing (and present
//!   again when it is back), then retention pruning behind a clock guard.
//! - [`import_activity`] (slow, budgeted): the M13 activity summary of the
//!   sessions whose source changed since the stored fingerprint.
//!
//! Nothing here reads a prompt or `display` into the index: metadata goes
//! through [`SessionMetaInput::from_history_entry`] and
//! [`SessionMetaInput::from_cost_record`], which skip them, and the activity
//! pass stores only the summary.
//!
//! What a pass writes under `home`, besides the index itself: the Claude
//! Code cost cache at the caller's `cost_cache_path` (only when a transcript
//! changed, as `cost` does), and `~/.codex/c9watch-archive-cache.json` (only
//! when a rollout changed, as History and Cost do). Both are written by the
//! existing loaders with the content they already hold; this module adds no
//! write of its own outside the index.

use super::{
    source_state, title_source_is_storable, CostDayInput, IndexError, IndexTitle, IndexedSession,
    LocalIndex, SessionMetaInput, SourceRef, SourceState, TitleSource,
};
use crate::session::activity::{session_activity_in, ACTIVITY_SCHEMA};
use crate::session::source::{SessionIdentity, SessionProvider};
use serde::Serialize;
use std::collections::{BTreeMap, HashMap};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Sources modified within this window are skipped by the activity pass: a
/// session that is still being written is read again on a later pass.
pub const DEFAULT_QUIET_WINDOW_MS: i64 = 10 * 60 * 1000;

/// Limits for one import pass.
#[derive(Debug, Clone)]
pub struct ImportOptions {
    /// Wall-clock budget of the activity pass; `None` means no limit. One
    /// source is always read, so a pass makes progress even when a single
    /// source takes longer than the budget.
    pub activity_budget: Option<Duration>,
    /// See [`DEFAULT_QUIET_WINDOW_MS`].
    pub quiet_window_ms: i64,
}

impl Default for ImportOptions {
    fn default() -> Self {
        Self {
            activity_budget: None,
            quiet_window_ms: DEFAULT_QUIET_WINDOW_MS,
        }
    }
}

/// What one pass did. Counts only; never names or content.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportReport {
    /// Sessions the harness folders hold (History or Cost), before the
    /// retention skip.
    pub sessions_seen: u64,
    /// Sessions whose metadata row was inserted or changed.
    pub sessions_changed: u64,
    /// Sessions whose cost rows were inserted or changed.
    pub cost_sessions_changed: u64,
    /// Activity summaries read from a source and stored.
    pub activity_extracted: u64,
    pub marked_gone: u64,
    pub pruned: u64,
    /// True when the activity pass stopped on its budget with work left.
    pub activity_pending: bool,
    /// Sessions not written because their last activity is older than the
    /// retention: they would be pruned at once.
    pub skipped_retention: u64,
    /// Gone sessions whose source exists again.
    pub marked_present: u64,
    /// Sources the activity extractor could not read; retried next pass.
    pub activity_failed: u64,
    /// Changed sources left for a later pass because they were modified
    /// within the quiet window.
    pub activity_deferred: u64,
    /// True when pruning was skipped because the clock is not plausible
    /// against the previous import (see [`prune_clock_is_plausible`]).
    pub prune_skipped: bool,
}

impl ImportReport {
    /// Whether the pass changed any row (meta keys such as the import time
    /// aside).
    pub fn changed_anything(&self) -> bool {
        self.sessions_changed
            + self.cost_sessions_changed
            + self.activity_extracted
            + self.marked_gone
            + self.marked_present
            + self.pruned
            > 0
    }
}

// ── Metadata pass ───────────────────────────────────────────────────

/// The metadata pass: session metadata and per-day cost rows for every
/// session the harness folders under `home` still hold, gone marks for
/// indexed sessions whose source file no longer exists, then retention
/// pruning (skipped when [`prune_clock_is_plausible`] says no).
///
/// What it costs: the loaders History and Cost already run, no more. The
/// cost loader parses the Claude Code transcripts that changed since its
/// cache (all of them when the cache is new) and every Pi transcript; the
/// Codex archive refresh reads the rollouts that changed; Cursor and Pi
/// History read each transcript's first prompt (the text is not kept).
/// Claude Code transcripts are not read for a title: the title policy
/// stores none (when it does, a transcript is read for its `custom-title`
/// only when it changed since the stored size and mtime).
///
/// Times taken from records (`started`, `last activity`) are clamped to
/// `now_ms`, so one future timestamp in a record cannot keep a row from
/// ever being pruned.
///
/// Providers: Claude Code (History and Cost), Codex (History and Cost),
/// Cursor (History; it has no cost data), Pi (History and Cost). OpenCode
/// has neither and is not indexed.
///
/// `cost_cache_path` is the Claude Code cost cache, updated as `cost` does
/// (see [`crate::session::cost::session_records_in`]).
pub fn import_metadata(
    home: &Path,
    cost_cache_path: &Path,
    index: &mut LocalIndex,
    now_ms: i64,
) -> Result<ImportReport, IndexError> {
    let mut report = ImportReport::default();
    let previous_import_ms = index.last_import_ms()?;
    let stored: HashMap<SessionIdentity, IndexedSession> = index
        .list_sessions()?
        .into_iter()
        .map(|session| (session.identity.clone(), session))
        .collect();
    let found = collect_sessions(home, cost_cache_path, &stored);
    report.sessions_seen = found.len() as u64;

    let cutoff = index.retention_cutoff_ms(now_ms)?;
    for mut session in found.into_values() {
        session.meta.started_ms = session.meta.started_ms.map(|ms| ms.min(now_ms));
        session.meta.last_activity_ms = session.meta.last_activity_ms.map(|ms| ms.min(now_ms));
        if cutoff.is_some_and(|cutoff| session.age_ms().is_some_and(|age| age < cutoff)) {
            report.skipped_retention += 1;
            continue;
        }
        // An expected path never replaces a source an earlier pass found.
        if session.expected_source
            && stored
                .get(&session.meta.identity)
                .is_some_and(|row| row.source.is_some())
        {
            session.meta.source = None;
        }
        if index.upsert_session(&session.meta, now_ms)? {
            report.sessions_changed += 1;
        }
        let days = sorted_days(session.cost_days);
        if index.merge_cost_days(&session.meta.identity, &days, now_ms)? {
            report.cost_sessions_changed += 1;
        }
    }

    sweep_sources(home, index, now_ms, &mut report, &|provider| {
        provider_root_listable(home, provider)
    })?;
    if prune_clock_is_plausible(previous_import_ms, now_ms) {
        report.pruned = index.prune(now_ms)? as u64;
    } else {
        report.prune_skipped = true;
    }
    index.set_last_import_ms(now_ms)?;
    Ok(report)
}

/// The largest step forward of the clock between two imports at which a
/// pass still prunes.
pub const PRUNE_CLOCK_JUMP_MS: i64 = 30 * 24 * 60 * 60 * 1000;

/// Whether `now_ms` is a clock this pass may prune by.
///
/// Pruning deletes rows that may be the only copy left (their source is
/// gone), so a wrong clock must not do it: a clock far in the future would
/// put every row past the retention. When an earlier import is recorded,
/// a pass prunes only if `now_ms` is not before it and at most
/// [`PRUNE_CLOCK_JUMP_MS`] after it. The pass records its time anyway, so a
/// machine that was simply off for months skips pruning once and prunes on
/// the following pass, and a clock that jumped and came back is skipped on
/// both passes. The first import (nothing recorded) prunes.
pub fn prune_clock_is_plausible(previous_import_ms: Option<i64>, now_ms: i64) -> bool {
    previous_import_ms
        .is_none_or(|previous| now_ms >= previous && now_ms - previous <= PRUNE_CLOCK_JUMP_MS)
}

/// One session found under `home`, ready to write.
struct FoundSession {
    meta: SessionMetaInput,
    cost_days: Vec<CostDayInput>,
    /// `meta.source` is where the transcript would be, not a file found.
    expected_source: bool,
}

impl FoundSession {
    fn new(identity: SessionIdentity) -> Self {
        Self {
            meta: SessionMetaInput::new(identity),
            cost_days: Vec::new(),
            expected_source: false,
        }
    }

    /// The time retention is measured from, as [`LocalIndex::prune`] does:
    /// last activity, else start, else the source's mtime.
    fn age_ms(&self) -> Option<i64> {
        self.meta
            .last_activity_ms
            .or(self.meta.started_ms)
            .or_else(|| {
                self.meta
                    .source
                    .as_ref()
                    .and_then(|source| source.mtime_ns)
                    .map(|ns| ns / 1_000_000)
            })
    }

    /// Merge `other` into the pending input with the store's own rule.
    fn merge(&mut self, other: SessionMetaInput) {
        let meta = &mut self.meta;
        fn set(slot: &mut Option<String>, value: Option<String>) {
            if let Some(value) = value.filter(|v| !v.is_empty()) {
                *slot = Some(value);
            }
        }
        set(&mut meta.project, other.project);
        set(&mut meta.project_name, other.project_name);
        set(&mut meta.surface, other.surface);
        set(&mut meta.agent_kind, other.agent_kind);
        set(&mut meta.parent_session_id, other.parent_session_id);
        if other.title.is_some() {
            meta.title = other.title;
        }
        meta.started_ms = min_some(meta.started_ms, other.started_ms);
        meta.last_activity_ms = max_some(meta.last_activity_ms, other.last_activity_ms);
        if other.source.is_some() {
            meta.source = other.source;
        }
    }
}

type FoundMap = BTreeMap<(&'static str, String), FoundSession>;

fn entry(found: &mut FoundMap, identity: SessionIdentity) -> &mut FoundSession {
    found
        .entry((identity.provider.as_key(), identity.session_id.clone()))
        .or_insert_with(|| FoundSession::new(identity))
}

/// Every session History and Cost show for `home`, keyed by provider and id.
/// `stored` is the index as it is, to skip work on unchanged sources.
fn collect_sessions(
    home: &Path,
    cost_cache_path: &Path,
    stored: &HashMap<SessionIdentity, IndexedSession>,
) -> FoundMap {
    let mut found = FoundMap::new();

    // Cost first: it also refreshes the Codex archive the listing reuses.
    // An error here (a poisoned lock) leaves the cost rows as stored.
    let records =
        crate::session::cost::session_records_in(home, cost_cache_path).unwrap_or_default();
    for record in &records {
        let Some(mut meta) = SessionMetaInput::from_cost_record(record) else {
            continue;
        };
        if meta.identity.provider == SessionProvider::Opencode {
            continue;
        }
        let time = parse_iso_ms(&record.timestamp);
        meta.started_ms = time;
        meta.last_activity_ms = time;
        let session = entry(&mut found, meta.identity.clone());
        session.merge(meta);
        session.cost_days.push(CostDayInput::from_record(record));
    }

    collect_claude_code(home, &mut found, stored);
    collect_codex(home, &mut found);
    collect_cursor(home, &mut found);
    collect_pi(home, &mut found);
    found
}

/// Claude Code: the sessions of `~/.claude/history.jsonl` whose transcript
/// exists (as History filters them), plus the cost sessions found above.
/// Each gets its transcript as source; `display` is never read into the
/// index. Its `custom-title` is read only when the title policy stores
/// `TitleSource::Custom`, which today it does not.
///
/// A cost session whose transcript is in no project folder (the cost cache
/// keeps records of deleted transcripts) gets the path the transcript would
/// have, `projects/<encoded cwd>/<id>.jsonl`, so the sweep marks it gone and
/// the read path shows it once the cache loses it. Rule for the rare record
/// without a cwd: no source, so it is never marked gone and lives only as
/// long as live cost data has it.
///
/// When the policy stores titles, the title is read again only when the
/// transcript's size or mtime differ from the stored ones: reading it
/// parses the whole file.
fn collect_claude_code(
    home: &Path,
    found: &mut FoundMap,
    stored: &HashMap<SessionIdentity, IndexedSession>,
) {
    let projects_dir = home.join(".claude").join("projects");
    let transcripts = claude_transcript_paths(&projects_dir);

    let history_path = home.join(".claude").join("history.jsonl");
    if let Ok(content) = std::fs::read_to_string(&history_path) {
        for history in crate::session::history::parse_history_jsonl(&content) {
            let encoded = crate::session::detector::encode_path_for_matching(&history.project);
            let expected = projects_dir
                .join(encoded)
                .join(format!("{}.jsonl", history.session_id));
            let path = if expected.is_file() {
                Some(expected)
            } else {
                transcripts.get(&history.session_id).cloned()
            };
            // History drops a row without a transcript; so does the index.
            let Some(path) = path else { continue };
            let Some(meta) = SessionMetaInput::from_history_entry(&history) else {
                continue;
            };
            let session = entry(found, meta.identity.clone());
            session.merge(meta);
            session.meta.source = SourceRef::stat(&path);
        }
    }

    for ((provider, session_id), session) in found.iter_mut() {
        if *provider != SessionProvider::ClaudeCode.as_key() {
            continue;
        }
        if session.meta.source.is_none() {
            if let Some(path) = transcripts.get(session_id) {
                session.meta.source = SourceRef::stat(path);
            }
        }
        if session.meta.source.is_none() {
            if let Some(project) = session.meta.project.as_deref().filter(|p| !p.is_empty()) {
                let encoded = crate::session::detector::encode_path_for_matching(project);
                let path = projects_dir
                    .join(encoded)
                    .join(format!("{session_id}.jsonl"));
                session.meta.source = Some(SourceRef {
                    path: path.to_string_lossy().into_owned(),
                    size: None,
                    mtime_ns: None,
                });
                session.expected_source = true;
                continue;
            }
        }
        // The title policy stores no title today, so the transcript is not
        // read for one at all (see `title_source_is_storable`).
        if !title_source_is_storable(TitleSource::Custom) {
            continue;
        }
        let unchanged = stored
            .get(&session.meta.identity)
            .and_then(|row| row.source.as_ref())
            .is_some_and(|row| Some(row) == session.meta.source.as_ref());
        if let Some(source) = session.meta.source.as_ref().filter(|_| !unchanged) {
            let titles =
                crate::session::enrichment::get_cached_native_titles(Path::new(&source.path));
            if let Some(title) = titles
                .custom
                .and_then(|text| IndexTitle::new(text, TitleSource::Custom))
            {
                session.meta.title = Some(title);
            }
        }
    }
}

/// `<projects_dir>/<project>/<session id>.jsonl` by session id, the files
/// `cost` scans. When two project folders hold the same id, the newer file
/// wins (then the greater path, so the choice is stable).
fn claude_transcript_paths(projects_dir: &Path) -> HashMap<String, PathBuf> {
    let mut paths: HashMap<String, (i64, PathBuf)> = HashMap::new();
    let Ok(projects) = std::fs::read_dir(projects_dir) else {
        return HashMap::new();
    };
    for project in projects.flatten() {
        let Ok(files) = std::fs::read_dir(project.path()) else {
            continue;
        };
        for file in files.flatten() {
            let path = file.path();
            if path.extension().and_then(|e| e.to_str()) != Some("jsonl") {
                continue;
            }
            let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            if stem.starts_with("agent-") || !path.is_file() {
                continue;
            }
            let mtime = SourceRef::stat(&path).and_then(|s| s.mtime_ns).unwrap_or(0);
            match paths.get(stem) {
                Some((kept, kept_path)) if (*kept, kept_path) >= (mtime, &path) => {}
                _ => {
                    paths.insert(stem.to_string(), (mtime, path));
                }
            }
        }
    }
    paths
        .into_iter()
        .map(|(id, (_, path))| (id, path))
        .collect()
}

/// Codex: the threads History lists (internal ones excluded), from the same
/// archive listing History and Cost read. Source: the newest rollout file.
fn collect_codex(home: &Path, found: &mut FoundMap) {
    for snapshot in crate::session::codex_archive::load_default_listing(home) {
        if snapshot.is_internal() || snapshot.thread_id.is_empty() {
            continue;
        }
        let positive = |ms: u64| i64::try_from(ms).ok().filter(|ms| *ms > 0);
        let meta = SessionMetaInput {
            project: (!snapshot.cwd.is_empty()).then(|| snapshot.cwd.clone()),
            project_name: Some(crate::session::project_name_from_path(&snapshot.cwd))
                .filter(|name| !name.is_empty()),
            surface: Some(snapshot.surface.as_str().to_string()),
            agent_kind: Some(snapshot.agent_kind.as_str().to_string()),
            parent_session_id: snapshot.parent_thread_id.clone(),
            started_ms: positive(snapshot.created_at_ms),
            last_activity_ms: positive(snapshot.updated_at_ms.max(snapshot.created_at_ms)),
            source: SourceRef::stat(&snapshot.path),
            ..SessionMetaInput::new(SessionIdentity::new(
                SessionProvider::Codex,
                snapshot.thread_id.clone(),
            ))
        };
        entry(found, meta.identity.clone()).merge(meta);
    }
}

/// Cursor: the root chats History lists. Source: the newest transcript copy,
/// the one History reads. Cursor has no cost data.
fn collect_cursor(home: &Path, found: &mut FoundMap) {
    let paths = crate::session::cursor::cursor_root_transcript_paths(home);
    for history in crate::session::cursor::cursor_history_entries(home) {
        let Some(mut meta) = SessionMetaInput::from_history_entry(&history) else {
            continue;
        };
        meta.source = paths
            .get(&history.session_id)
            .and_then(|p| SourceRef::stat(p));
        entry(found, meta.identity.clone()).merge(meta);
    }
}

/// Pi: the sessions History lists, plus the cost sessions found above.
/// Source: the transcript whose file name carries the id.
fn collect_pi(home: &Path, found: &mut FoundMap) {
    for history in crate::session::pi::pi_history_entries(home) {
        let Some(mut meta) = SessionMetaInput::from_history_entry(&history) else {
            continue;
        };
        // Pi's History timestamp is the session start.
        meta.started_ms = meta.last_activity_ms;
        entry(found, meta.identity.clone()).merge(meta);
    }
    let mut paths: HashMap<String, PathBuf> = HashMap::new();
    for (id, path) in crate::session::pi::pi_transcript_paths(home) {
        paths.entry(id).or_insert(path);
    }
    for ((provider, session_id), session) in found.iter_mut() {
        if *provider == SessionProvider::Pi.as_key() && session.meta.source.is_none() {
            session.meta.source = paths.get(session_id).and_then(|p| SourceRef::stat(p));
        }
    }
}

/// Mark gone every indexed session whose source path is NotFound, and
/// present again every gone one whose source exists. Any other error
/// (permission, a file where a folder was) changes nothing, and so does a
/// provider root under `home` that exists but cannot be listed.
///
/// `root_listable` is [`provider_root_listable`] outside tests: the guard
/// is injectable because tests run as root, where no folder is unreadable.
fn sweep_sources(
    home: &Path,
    index: &mut LocalIndex,
    now_ms: i64,
    report: &mut ImportReport,
    root_listable: &dyn Fn(SessionProvider) -> bool,
) -> Result<(), IndexError> {
    let mut listable_by_provider: HashMap<SessionProvider, bool> = HashMap::new();
    for session in index.list_sessions()? {
        let Some(source) = session.source.as_ref().filter(|s| !s.path.is_empty()) else {
            continue;
        };
        let path = Path::new(&source.path);
        match source_state(path) {
            SourceState::Present => {
                if session.source_gone() && index.mark_source_present(&session.identity, now_ms)? {
                    report.marked_present += 1;
                }
            }
            SourceState::Missing => {
                if session.source_gone() {
                    continue;
                }
                let provider = session.identity.provider;
                let listable = *listable_by_provider
                    .entry(provider)
                    .or_insert_with(|| root_listable(provider));
                let under_root =
                    provider_root(home, provider).is_some_and(|root| path.starts_with(root));
                if under_root && !listable {
                    continue;
                }
                if index.mark_source_gone(&session.identity, now_ms)? {
                    report.marked_gone += 1;
                }
            }
            SourceState::Unknown => {}
        }
    }
    Ok(())
}

/// The folder under `home` that holds a provider's sources.
fn provider_root(home: &Path, provider: SessionProvider) -> Option<PathBuf> {
    match provider {
        SessionProvider::ClaudeCode => Some(home.join(".claude").join("projects")),
        SessionProvider::Codex => Some(crate::session::codex_archive::default_sessions_root(home)),
        SessionProvider::Cursor => Some(home.join(".cursor").join("projects")),
        SessionProvider::Pi => Some(crate::session::pi::pi_sessions_root(home)),
        SessionProvider::Opencode => None,
    }
}

/// False when the provider root exists but cannot be listed: its sources
/// may be fine, so none of them is marked gone. A root that is NotFound is
/// listable in this sense: its sources really are gone.
fn provider_root_listable(home: &Path, provider: SessionProvider) -> bool {
    let Some(root) = provider_root(home, provider) else {
        return true;
    };
    match std::fs::read_dir(&root) {
        Ok(_) => true,
        Err(error) => error.kind() == ErrorKind::NotFound,
    }
}

/// Cost days in a fixed order, so the store's summing of equal (date, model)
/// days gives the same floats on every pass.
fn sorted_days(mut days: Vec<CostDayInput>) -> Vec<CostDayInput> {
    days.sort_by(|a, b| {
        (&a.date, &a.model, &a.timestamp)
            .cmp(&(&b.date, &b.model, &b.timestamp))
            .then(a.cost.total_cmp(&b.cost))
            .then(a.total_tokens.cmp(&b.total_tokens))
            .then(a.input_tokens.cmp(&b.input_tokens))
            .then(a.output_tokens.cmp(&b.output_tokens))
    });
    days
}

fn parse_iso_ms(timestamp: &str) -> Option<i64> {
    chrono::DateTime::parse_from_rfc3339(timestamp)
        .ok()
        .map(|time| time.timestamp_millis())
}

fn min_some(a: Option<i64>, b: Option<i64>) -> Option<i64> {
    match (a, b) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, b) => a.or(b),
    }
}

fn max_some(a: Option<i64>, b: Option<i64>) -> Option<i64> {
    match (a, b) {
        (Some(a), Some(b)) => Some(a.max(b)),
        (a, b) => a.or(b),
    }
}

// ── Activity pass ───────────────────────────────────────────────────

/// Whether the activity pass reads this provider's sessions.
fn has_activity(provider: SessionProvider) -> bool {
    matches!(
        provider,
        SessionProvider::ClaudeCode | SessionProvider::Codex
    )
}

/// The activity fingerprint of a source: its path, size and mtime, and the
/// activity schema the summary was built with. A change of any of them
/// makes the pass read the source again.
pub fn activity_fingerprint(source: &SourceRef) -> String {
    format!(
        "a{ACTIVITY_SCHEMA}:{}:{}:{}",
        source.size.map_or_else(String::new, |s| s.to_string()),
        source.mtime_ns.map_or_else(String::new, |m| m.to_string()),
        source.path
    )
}

/// The slow pass: activity summaries for indexed sessions whose source
/// changed since the stored fingerprint, oldest source first.
///
/// A session is read when its provider has an activity extractor (Claude
/// Code, Codex), it is not gone, its source exists, the fingerprint differs
/// from the stored one and the source was not modified within
/// `options.quiet_window_ms` of `now_ms`. Only the summary is stored, with
/// `waitingSince` cleared. A source the extractor cannot read is counted in
/// `activity_failed` and skipped.
pub fn import_activity(
    home: &Path,
    index: &mut LocalIndex,
    now_ms: i64,
    options: &ImportOptions,
) -> Result<ImportReport, IndexError> {
    let mut report = ImportReport::default();
    let mut work: Vec<(i64, IndexedSession, String)> = Vec::new();
    for session in index.list_sessions()? {
        if !has_activity(session.identity.provider) || session.source_gone() {
            continue;
        }
        let Some(stored) = session.source.as_ref().filter(|s| !s.path.is_empty()) else {
            continue;
        };
        let Some(current) = SourceRef::stat(Path::new(&stored.path)) else {
            continue;
        };
        let fingerprint = activity_fingerprint(&current);
        if session.activity_fingerprint.as_deref() == Some(fingerprint.as_str()) {
            continue;
        }
        let mtime_ms = current.mtime_ns.map_or(0, |ns| ns / 1_000_000);
        if mtime_ms > now_ms.saturating_sub(options.quiet_window_ms) {
            report.activity_deferred += 1;
            continue;
        }
        work.push((mtime_ms, session, fingerprint));
    }
    work.sort_by(|a, b| {
        a.0.cmp(&b.0)
            .then_with(|| {
                a.1.identity
                    .provider
                    .as_key()
                    .cmp(b.1.identity.provider.as_key())
            })
            .then_with(|| a.1.identity.session_id.cmp(&b.1.identity.session_id))
    });

    let started = Instant::now();
    for (done, (_, session, fingerprint)) in work.iter().enumerate() {
        if done > 0
            && options
                .activity_budget
                .is_some_and(|budget| started.elapsed() >= budget)
        {
            report.activity_pending = true;
            break;
        }
        let identity = &session.identity;
        match session_activity_in(home, &identity.session_id, identity.provider) {
            Ok(activity) => {
                index.set_activity(identity, &activity.summary, fingerprint, now_ms)?;
                report.activity_extracted += 1;
            }
            Err(_) => report.activity_failed += 1,
        }
    }
    Ok(report)
}

/// Both passes, metadata first; the reports are added together.
pub fn run_import(
    home: &Path,
    cost_cache_path: &Path,
    index: &mut LocalIndex,
    now_ms: i64,
    options: &ImportOptions,
) -> Result<ImportReport, IndexError> {
    let mut report = import_metadata(home, cost_cache_path, index, now_ms)?;
    let activity = import_activity(home, index, now_ms, options)?;
    report.activity_extracted += activity.activity_extracted;
    report.activity_pending = activity.activity_pending;
    report.activity_failed += activity.activity_failed;
    report.activity_deferred += activity.activity_deferred;
    report.prune_skipped |= activity.prune_skipped;
    Ok(report)
}

#[cfg(test)]
#[path = "import_tests.rs"]
mod tests;
