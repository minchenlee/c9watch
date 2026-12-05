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

use super::STORED_SUMMARY_VERSION;
use super::{
    source_state, CostDayInput, IndexError, IndexedSession, LocalIndex, SessionMetaInput,
    SourceRef, SourceState,
};
use crate::session::activity::session_activity_in;
use crate::session::adapters::Registry;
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
    /// against the trusted clock of the index (see [`super::clock`]).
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
/// pruning (skipped when the clock is not plausible, and measured at the
/// clock's effective time, at most 2 days past the trusted one: see
/// [`super::clock`]).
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
/// On a pass whose clock is plausible, times taken from records
/// (`started`, `last activity`) later than `now_ms` are clamped to it, so
/// one future timestamp in a record cannot keep a row from ever being
/// pruned; sessions are skipped for their age at the effective time the
/// pass prunes at. On any other pass nothing is clamped, sessions are not skipped
/// for their age, and rows are written with the later of `now_ms` and the
/// trusted clock: a clock reset to the past must not date anything back.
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
    import_metadata_with(
        crate::session::adapters::registry(),
        home,
        cost_cache_path,
        index,
        now_ms,
    )
}

/// [`import_metadata`] for the providers of `registry`.
pub(crate) fn import_metadata_with(
    registry: &Registry,
    home: &Path,
    cost_cache_path: &Path,
    index: &mut LocalIndex,
    now_ms: i64,
) -> Result<ImportReport, IndexError> {
    let mut report = ImportReport::default();
    let clock = index.advance_prune_clock(now_ms)?;
    // The time rows are written with (first-indexed time, gone time).
    let write_ms = if clock.plausible {
        now_ms
    } else {
        clock
            .previous_anchor
            .map_or(now_ms, |anchor| anchor.max(now_ms))
    };
    let stored: HashMap<SessionIdentity, IndexedSession> = index
        .list_sessions()?
        .into_iter()
        .map(|session| (session.identity.clone(), session))
        .collect();
    let found = collect_sessions(registry, home, cost_cache_path, &stored);
    report.sessions_seen = found.len() as u64;

    let cutoff = match clock.prune_at {
        Some(prune_at) => index.retention_cutoff_ms(prune_at)?,
        None => None,
    };
    for mut session in found.into_values() {
        if clock.plausible {
            session.meta.started_ms = session.meta.started_ms.map(|ms| ms.min(now_ms));
            session.meta.last_activity_ms = session.meta.last_activity_ms.map(|ms| ms.min(now_ms));
        }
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
        if index.upsert_session(&session.meta, write_ms)? {
            report.sessions_changed += 1;
        }
        let days = sorted_days(session.cost_days);
        if index.merge_cost_days(&session.meta.identity, &days, write_ms)? {
            report.cost_sessions_changed += 1;
        }
    }

    sweep_sources_with(registry, home, index, write_ms, &mut report, &|provider| {
        provider_root_listable_with(registry, home, provider)
    })?;
    match clock.prune_at {
        Some(prune_at) => report.pruned = index.prune(prune_at)? as u64,
        None => report.prune_skipped = true,
    }
    // For display only: nothing decides on it.
    index.set_last_import_ms(now_ms)?;
    Ok(report)
}

/// One session found under `home`, ready to write.
pub(crate) struct FoundSession {
    pub(crate) meta: SessionMetaInput,
    cost_days: Vec<CostDayInput>,
    /// `meta.source` is where the transcript would be, not a file found.
    pub(crate) expected_source: bool,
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
    pub(crate) fn merge(&mut self, other: SessionMetaInput) {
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

pub(crate) type FoundMap = BTreeMap<(&'static str, String), FoundSession>;

/// One import pass as an adapter sees it
/// (`ProviderAdapter::index_sessions`): the sessions found so far, keyed
/// by provider key and id (the cost sessions come first), and the index as
/// it was, to skip work on unchanged sources.
pub struct IndexPass<'a> {
    pub(crate) found: &'a mut FoundMap,
    pub(crate) stored: &'a HashMap<SessionIdentity, IndexedSession>,
}

pub(crate) fn entry(found: &mut FoundMap, identity: SessionIdentity) -> &mut FoundSession {
    found
        .entry((identity.provider.as_key(), identity.session_id.clone()))
        .or_insert_with(|| FoundSession::new(identity))
}

/// Every session History and Cost show for `home`, keyed by provider and id.
/// `stored` is the index as it is, to skip work on unchanged sources.
fn collect_sessions(
    registry: &Registry,
    home: &Path,
    cost_cache_path: &Path,
    stored: &HashMap<SessionIdentity, IndexedSession>,
) -> FoundMap {
    let mut found = FoundMap::new();

    // Cost first: it also refreshes the Codex archive the listing reuses.
    // An error here (a poisoned lock) leaves the cost rows as stored.
    let records = crate::session::cost::session_records_with(registry, home, cost_cache_path)
        .unwrap_or_default();
    for record in &records {
        let Some(mut meta) = SessionMetaInput::from_cost_record(record) else {
            continue;
        };
        // Only providers with History or Cost are indexed (not OpenCode).
        let indexed = registry.find(meta.identity.provider).is_some_and(|a| {
            let caps = a.capabilities();
            caps.history || caps.cost
        });
        if !indexed {
            continue;
        }
        let time = parse_iso_ms(&record.timestamp);
        meta.started_ms = time;
        meta.last_activity_ms = time;
        let session = entry(&mut found, meta.identity.clone());
        session.merge(meta);
        session.cost_days.push(CostDayInput::from_record(record));
    }

    let mut pass = IndexPass {
        found: &mut found,
        stored,
    };
    for adapter in registry.adapters().filter(|a| a.capabilities().history) {
        adapter.index_sessions(home, &mut pass);
    }
    found
}

/// Mark gone every indexed session whose source path is NotFound, and
/// present again every gone one whose source exists. Any other error
/// (permission, a file where a folder was) changes nothing, and so does a
/// provider root under `home` that exists but cannot be listed.
///
/// `root_listable` is [`provider_root_listable`] outside tests: the guard
/// is injectable because tests run as root, where no folder is unreadable.
#[cfg(test)]
fn sweep_sources(
    home: &Path,
    index: &mut LocalIndex,
    now_ms: i64,
    report: &mut ImportReport,
    root_listable: &dyn Fn(SessionProvider) -> bool,
) -> Result<(), IndexError> {
    sweep_sources_with(
        crate::session::adapters::registry(),
        home,
        index,
        now_ms,
        report,
        root_listable,
    )
}

/// [`sweep_sources`] with the provider roots of `registry`.
fn sweep_sources_with(
    registry: &Registry,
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
        // The adapter answers for its own sources: a file, or a row of a
        // database file (OpenCode, M8).
        let state = match registry.find(session.identity.provider) {
            Some(adapter) => adapter.source_state(path, &session.identity.session_id),
            None => source_state(path),
        };
        match state {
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
                let under_root = provider_roots(registry, home, provider)
                    .iter()
                    .any(|root| path.starts_with(root));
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

/// The folders under `home` that hold a provider's sources: the data roots
/// with record files in its harness entry (`ProviderAdapter::harness`).
/// None for a provider `registry` does not have.
fn provider_roots(registry: &Registry, home: &Path, provider: SessionProvider) -> Vec<PathBuf> {
    let Some(adapter) = registry.find(provider) else {
        return Vec::new();
    };
    crate::harness::record_roots(adapter.harness(), home, None)
}

/// False when a provider root exists but cannot be listed: its sources
/// may be fine, so none of them is marked gone. A root that is NotFound is
/// listable in this sense: its sources really are gone.
#[cfg(test)]
fn provider_root_listable(home: &Path, provider: SessionProvider) -> bool {
    provider_root_listable_with(crate::session::adapters::registry(), home, provider)
}

fn provider_root_listable_with(
    registry: &Registry,
    home: &Path,
    provider: SessionProvider,
) -> bool {
    provider_roots(registry, home, provider)
        .iter()
        .all(|root| match std::fs::read_dir(root) {
            Ok(_) => true,
            Err(error) => error.kind() == ErrorKind::NotFound,
        })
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
    crate::session::adapters::capabilities(provider).activity
}

/// The activity fingerprint of a source: its path, size and mtime, and the
/// stored summary version ([`STORED_SUMMARY_VERSION`]) it was built with.
/// A change of any of them makes the pass read the source again.
pub fn activity_fingerprint(source: &SourceRef) -> String {
    format!(
        "a{STORED_SUMMARY_VERSION}:{}:{}:{}",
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
