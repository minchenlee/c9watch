//! c9watch's long-term local index (M14).
//!
//! Harnesses delete their transcripts (Claude Code after 30 days by
//! default); this SQLite file keeps what History, Cost and the activity
//! summary need after that: session metadata, per-day cost rows and the
//! M13 [`ActivitySummary`]. It never holds conversation content: the write
//! API takes the input types below, which have no field for a prompt,
//! `display`, `firstPrompt`, cost `session_name`, message, activity event or
//! command text, and a title only through [`IndexTitle`], which refuses the
//! title sources [`title_source_is_storable`] does not allow.
//!
//! The index is not a cache. Nothing here deletes or rebuilds the file: a
//! newer schema opens read-only, a corrupt file is an error for the caller
//! to log. Rows go away only through [`LocalIndex::prune`] (retention) and
//! [`LocalIndex::clear`] (the user's explicit request).
//!
//! Every operation takes the database path explicitly; only
//! [`default_index_path`] knows where the real one lives.

pub mod clock;
pub mod import;
pub mod read;
pub mod relations;
mod schema;
mod store;

pub use schema::SCHEMA_VERSION;
pub use store::{prune_digest, IndexError, IndexStats, LocalIndex, PruneOutcome, PrunePreview};

use super::activity::{ActivitySummary, SessionActivity, ACTIVITY_SCHEMA};
use super::cost::SessionCostRecord;
use super::history::HistoryEntry;
use super::source::{SessionIdentity, SessionProvider};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Folder under the user data directory. Equal to the Tauri bundle
/// identifier in `src-tauri/tauri.conf.json`, so this is the app's
/// `app_data_dir()` (Tauri resolves it as `dirs::data_dir()/<identifier>`).
pub const DATA_DIR_NAME: &str = "com.minchenlee.c9watch";

/// File name of the index inside [`DATA_DIR_NAME`].
pub const INDEX_FILE_NAME: &str = "local-index.sqlite3";

/// Retention used while the `retention_days` key is absent from `meta`.
pub const DEFAULT_RETENTION_DAYS: u32 = 365;

/// Version of a stored activity summary (the `activity_schema` column),
/// apart from the `activity` output's `schema` (which stays 1: the output
/// only gained fields). A summary stored with a lower version is read again
/// from its transcript at the next import (the version is part of the
/// fingerprint); one whose transcript is gone cannot be, and is shown as
/// [`IndexedActivity::from_stored_json`] says.
///
/// - 1: written before the M13 review fixes reached the index. Claude Code
///   cache-write tokens were not recorded (the `cost` included them), and
///   the cost's `model` was chosen by an earlier rule.
/// - 2: Claude Code cost at the prices and rules before version 3: one-hour
///   cache writes at the five-minute price, no advisor runs.
/// - 3: files that Codex changed from a script were missing, and a patch
///   that did not apply counted as an edit.
/// - 4: the current summary.
pub const STORED_SUMMARY_VERSION: u32 = 4;

/// At most this many paths of `files_changed` are stored per session; the
/// full count is kept in [`IndexedActivity::files_changed_total`].
pub const FILES_CHANGED_CAP: usize = 500;

/// `<data dir>/com.minchenlee.c9watch/local-index.sqlite3`: on macOS
/// `~/Library/Application Support/...`, on Linux `$XDG_DATA_HOME/...` or
/// `~/.local/share/...`. `None` when the platform has no data directory.
pub fn default_index_path() -> Option<PathBuf> {
    dirs::data_dir().map(|dir| index_path_in(&dir))
}

/// The index path under the data directory `data_dir`.
pub fn index_path_in(data_dir: &Path) -> PathBuf {
    data_dir.join(DATA_DIR_NAME).join(INDEX_FILE_NAME)
}

// ── Titles ──────────────────────────────────────────────────────────

/// Where a session title came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TitleSource {
    /// The harness's rename record (Claude Code `custom-title`,
    /// `HistoryEntry::custom_title`), also written by a c9watch rename.
    /// Usually typed by the user, but Claude Code also fills it from the
    /// first prompt (`/fork`) or a model (`/rename` without a name).
    Custom,
    /// The harness's thread name (Codex `session_index.jsonl`, Cursor
    /// composer name). Often generated from the conversation.
    HarnessName,
    /// A title a model wrote from the conversation (Claude Code `ai-title`).
    Ai,
    /// A prefix of a prompt (the cost `session_name` fallback).
    Prompt,
}

impl TitleSource {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Custom => "custom",
            Self::HarnessName => "harnessName",
            Self::Ai => "ai",
            Self::Prompt => "prompt",
        }
    }

    pub(crate) fn parse(value: &str) -> Option<Self> {
        [Self::Custom, Self::HarnessName, Self::Ai, Self::Prompt]
            .into_iter()
            .find(|source| source.as_str() == value)
    }
}

/// THE title policy: which title sources may be stored in the index.
///
/// None, until the owner decides. Every title field is `conversation` class
/// in `gateway/session_fields.json`, and even Claude Code's `custom-title`
/// is not always typed by the user: Claude Code 2.1.42 writes the first
/// user message (up to 100 characters) plus " (Fork)" as `custom-title` on
/// `/fork` without a name, and a model-generated name on `/rename` without
/// an argument, through the same record as a typed `/rename <name>`. The
/// index must not hold conversation content, so no source is storable.
///
/// Widen it here, and only here (for typed titles: `TitleSource::Custom`).
/// A stored title whose source this refuses is never read back, and the
/// next write of its row erases it.
pub const fn title_source_is_storable(source: TitleSource) -> bool {
    match source {
        TitleSource::Custom | TitleSource::HarnessName | TitleSource::Ai | TitleSource::Prompt => {
            false
        }
    }
}

/// A title that the policy allows to be stored. The only way to build one is
/// [`IndexTitle::new`], so a title from a refused source cannot reach the
/// write API.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexTitle {
    text: String,
    source: TitleSource,
}

impl IndexTitle {
    /// `None` when [`title_source_is_storable`] refuses `source` or the text
    /// is blank.
    pub fn new(text: impl Into<String>, source: TitleSource) -> Option<Self> {
        let text = text.into();
        if !title_source_is_storable(source) || text.trim().is_empty() {
            return None;
        }
        Some(Self { text, source })
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn source(&self) -> TitleSource {
        self.source
    }
}

// ── Write inputs ────────────────────────────────────────────────────

/// Where a session's records live, and their version when indexed.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceRef {
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mtime_ns: Option<i64>,
}

impl SourceRef {
    /// `path` with its current size and mtime; `None` when it cannot be
    /// read (missing, unreadable).
    pub fn stat(path: &Path) -> Option<Self> {
        let metadata = std::fs::metadata(path).ok()?;
        let mtime_ns = metadata
            .modified()
            .ok()
            .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
            .and_then(|elapsed| i64::try_from(elapsed.as_nanos()).ok());
        Some(Self {
            path: path.to_string_lossy().into_owned(),
            size: Some(metadata.len()),
            mtime_ns,
        })
    }
}

/// Whether a recorded source file exists, as both the importer's gone sweep
/// and the read path see it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceState {
    Present,
    /// NotFound. A symlink is followed: a link whose target was deleted is
    /// missing, like the file it stood for.
    Missing,
    /// Any other error (permission denied, a file where a folder should
    /// be): the source may be fine, nothing is decided.
    Unknown,
}

/// The [`SourceState`] of `path`. The one function both sides use, so a
/// session the importer marks gone is one the read path shows.
pub(crate) fn source_state(path: &Path) -> SourceState {
    match std::fs::metadata(path) {
        Ok(_) => SourceState::Present,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => SourceState::Missing,
        Err(_) => SourceState::Unknown,
    }
}

/// Metadata of one session, as an importer writes it.
///
/// Merge rule ([`LocalIndex::upsert_session`]): a `None` or empty value never
/// replaces a stored one; `started_ms` keeps the earliest and
/// `last_activity_ms` the latest value seen.
#[derive(Debug, Clone, PartialEq)]
pub struct SessionMetaInput {
    pub identity: SessionIdentity,
    pub project: Option<String>,
    pub project_name: Option<String>,
    pub surface: Option<String>,
    pub agent_kind: Option<String>,
    pub parent_session_id: Option<String>,
    pub title: Option<IndexTitle>,
    pub started_ms: Option<i64>,
    pub last_activity_ms: Option<i64>,
    pub source: Option<SourceRef>,
    /// The git repository of `project` (`session::repo`). Kept once
    /// stored: a worktree folder is often deleted when its task is done.
    pub repo_root: Option<String>,
    /// The linked worktree's folder name; `None` with a `repo_root` is the
    /// main checkout.
    pub worktree: Option<String>,
    /// The orchestration tool the session ran in (`session::orchestrator`).
    pub orchestrator: Option<crate::session::orchestrator::Orchestrator>,
}

impl SessionMetaInput {
    /// Only the key; every other field empty.
    pub fn new(identity: SessionIdentity) -> Self {
        Self {
            identity,
            project: None,
            project_name: None,
            surface: None,
            agent_kind: None,
            parent_session_id: None,
            title: None,
            started_ms: None,
            last_activity_ms: None,
            source: None,
            repo_root: None,
            worktree: None,
            orchestrator: None,
        }
    }

    /// The storable part of a History row. `display` is never read; of the
    /// titles, the first one the policy allows wins (custom, then the
    /// Codex/Cursor thread name, then the AI title). `None` when the
    /// provider key is unknown.
    pub fn from_history_entry(entry: &HistoryEntry) -> Option<Self> {
        let provider = SessionProvider::from_key(&entry.provider)?;
        let title = [
            (entry.custom_title.as_deref(), TitleSource::Custom),
            (entry.codex_title.as_deref(), TitleSource::HarnessName),
            (entry.cursor_title.as_deref(), TitleSource::HarnessName),
            (entry.ai_title.as_deref(), TitleSource::Ai),
        ]
        .into_iter()
        .find_map(|(text, source)| text.and_then(|text| IndexTitle::new(text, source)));
        Some(
            Self {
                project: non_empty(&entry.project),
                project_name: non_empty(&entry.project_name),
                surface: entry.surface.clone(),
                agent_kind: entry.agent_kind.clone(),
                title,
                last_activity_ms: i64::try_from(entry.timestamp).ok(),
                ..Self::new(SessionIdentity::new(provider, entry.session_id.clone()))
            }
            .with_repo(&entry.repo_root, &entry.worktree, &entry.project),
        )
    }

    /// `self` with the repository given, else the one `project` is in
    /// while the folder exists.
    fn with_repo(
        mut self,
        repo_root: &Option<String>,
        worktree: &Option<String>,
        project: &str,
    ) -> Self {
        match repo_root.as_ref().filter(|r| !r.is_empty()) {
            Some(root) => {
                self.repo_root = Some(root.clone());
                self.worktree = worktree.clone();
            }
            None => {
                if let Some(identity) = crate::session::repo::resolve_cached(project) {
                    self.repo_root = Some(identity.root);
                    self.worktree = identity.worktree;
                }
            }
        }
        self
    }

    /// The session metadata a cost record carries. `session_name` is never
    /// read. `None` when the provider key is unknown.
    pub fn from_cost_record(record: &SessionCostRecord) -> Option<Self> {
        let provider = SessionProvider::from_key(&record.provider)?;
        Some(
            Self {
                project: non_empty(&record.project),
                project_name: non_empty(&record.project_name),
                surface: record.surface.clone(),
                agent_kind: record.agent_kind.clone(),
                ..Self::new(SessionIdentity::new(provider, record.session_id.clone()))
            }
            .with_repo(&record.repo_root, &record.worktree, &record.project),
        )
    }
}

/// The rule by which `cost` counts a provider's usage today. A stored row
/// counted by another rule cannot be compared with a live one by its
/// tokens, so it never outlives live data (see
/// [`LocalIndex::merge_cost_days`]).
///
/// Claude Code rule 1 counted every transcript line, so a message with
/// several content blocks counted several times, and left out subagents.
/// Rule 2 counts each message once and adds subagents.
pub(crate) fn cost_counting(provider: &str) -> u32 {
    if provider == SessionProvider::ClaudeCode.as_key() {
        2
    } else {
        1
    }
}

/// One cost row: a [`SessionCostRecord`] without its session fields and
/// without `session_name`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CostDayInput {
    pub date: String,
    pub model: String,
    /// ISO 8601, the earliest usage of the day.
    pub timestamp: String,
    pub cost: f64,
    pub cost_available: bool,
    pub input_tokens: u64,
    pub cached_input_tokens: u64,
    pub output_tokens: u64,
    pub reasoning_output_tokens: u64,
    pub total_tokens: u64,
    /// The rule the usage was counted by ([`cost_counting`]).
    pub counting: u32,
}

impl CostDayInput {
    pub fn from_record(record: &SessionCostRecord) -> Self {
        Self {
            date: record.date.clone(),
            model: record.model.clone(),
            timestamp: record.timestamp.clone(),
            cost: record.cost,
            cost_available: record.cost_available,
            input_tokens: record.input_tokens,
            cached_input_tokens: record.cached_input_tokens,
            output_tokens: record.output_tokens,
            reasoning_output_tokens: record.reasoning_output_tokens,
            total_tokens: record.total_tokens,
            counting: cost_counting(&record.provider),
        }
    }

    /// Whether the usage was counted by an older rule than live usage of
    /// `provider` is.
    pub(crate) fn is_outdated(&self, provider: SessionProvider) -> bool {
        self.counting < cost_counting(provider.as_key())
    }
}

// ── Rows read back ──────────────────────────────────────────────────

/// The stored activity summary.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IndexedActivity {
    /// `waiting_since` is always `None`; `files_changed` holds at most
    /// [`FILES_CHANGED_CAP`] paths.
    pub summary: ActivitySummary,
    /// Length of `files_changed` before the cap.
    pub files_changed_total: u32,
}

impl IndexedActivity {
    /// `summary` as stored: `waiting_since` cleared (a stored wait would
    /// never end), `files_changed` cut to [`FILES_CHANGED_CAP`].
    pub fn from_summary(summary: &ActivitySummary) -> Self {
        let mut summary = summary.clone();
        summary.waiting_since = None;
        let files_changed_total = u32::try_from(summary.files_changed.len()).unwrap_or(u32::MAX);
        summary.files_changed.truncate(FILES_CHANGED_CAP);
        Self {
            summary,
            files_changed_total,
        }
    }

    /// A stored `activity_json` of summary `version` (see
    /// [`STORED_SUMMARY_VERSION`]). `None` when unreadable.
    ///
    /// A version-1 summary cannot be read again once its transcript is
    /// gone, and two of its cost fields are not facts: its cost `model` is
    /// left out (chosen by an earlier rule), and a Claude Code cost keeps
    /// `cacheWriteTokens: 0` (the field is required) with
    /// `cacheWriteTokensUnknown: true`. Codex records no cache writes, so
    /// its 0 stands.
    pub(crate) fn from_stored_json(
        json: &str,
        version: i64,
        provider: SessionProvider,
    ) -> Option<Self> {
        let mut value: serde_json::Value = serde_json::from_str(json).ok()?;
        let old = version < 2;
        if let Some(cost) = value
            .pointer_mut("/summary/cost")
            .and_then(serde_json::Value::as_object_mut)
        {
            cost.entry("cacheWriteTokens")
                .or_insert(serde_json::Value::from(0));
            if old {
                cost.remove("model");
            }
            if old
                && crate::session::adapters::registry()
                    .find(provider)
                    .is_some_and(|a| a.old_stored_cost_lacks_cache_writes())
            {
                cost.insert(
                    "cacheWriteTokensUnknown".to_string(),
                    serde_json::Value::Bool(true),
                );
            }
        }
        serde_json::from_value(value).ok()
    }
}

/// A `sessions` row.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IndexedSession {
    pub identity: SessionIdentity,
    pub project: Option<String>,
    pub project_name: Option<String>,
    pub surface: Option<String>,
    pub agent_kind: Option<String>,
    pub parent_session_id: Option<String>,
    pub title: Option<String>,
    pub title_source: Option<TitleSource>,
    pub started_ms: Option<i64>,
    pub last_activity_ms: Option<i64>,
    pub first_indexed_ms: i64,
    pub updated_ms: i64,
    pub source: Option<SourceRef>,
    /// Set when an importer found the source gone: the first time it did.
    pub source_gone_ms: Option<i64>,
    /// `None` when absent, unreadable, or written by a newer build
    /// (`activity_schema` above [`STORED_SUMMARY_VERSION`]).
    pub activity: Option<IndexedActivity>,
    /// A summary is stored (in a version this build reads) but it could
    /// not be parsed: `activity` is `None` for that reason, not because
    /// none was kept.
    pub activity_unreadable: bool,
    /// Opaque, written with the summary by the importer.
    pub activity_fingerprint: Option<String>,
    pub repo_root: Option<String>,
    pub worktree: Option<String>,
    pub orchestrator: Option<crate::session::orchestrator::Orchestrator>,
}

impl IndexedSession {
    pub fn source_gone(&self) -> bool {
        self.source_gone_ms.is_some()
    }

    /// The row as a History entry. `display` is empty: the index holds no
    /// prompt. A custom title, when the policy stores one, fills
    /// `custom_title` (under today's policy there is none).
    pub fn to_history_entry(&self) -> HistoryEntry {
        let custom_title = match self.title_source {
            Some(TitleSource::Custom) if title_source_is_storable(TitleSource::Custom) => {
                self.title.clone()
            }
            _ => None,
        };
        HistoryEntry {
            session_id: self.identity.session_id.clone(),
            repo_root: self.repo_root.clone(),
            worktree: self.worktree.clone(),
            tree: None,
            display: String::new(),
            timestamp: self
                .last_activity_ms
                .or(self.started_ms)
                .and_then(|ms| u64::try_from(ms).ok())
                .unwrap_or(0),
            project: self.project.clone().unwrap_or_default(),
            project_name: self.project_name.clone().unwrap_or_default(),
            custom_title,
            codex_title: None,
            cursor_title: None,
            ai_title: None,
            provider: self.identity.provider.as_key().to_string(),
            surface: self.surface.clone(),
            agent_kind: self.agent_kind.clone(),
            source_gone: self.source_gone(),
        }
    }

    /// The stored summary as an `activity` result with no events.
    pub fn to_session_activity(&self) -> Option<SessionActivity> {
        let activity = self.activity.as_ref()?;
        Some(SessionActivity {
            schema: ACTIVITY_SCHEMA,
            session_key: self.identity.key(),
            session_id: self.identity.session_id.clone(),
            provider: self.identity.provider,
            project_path: self.project.clone(),
            summary: activity.summary.clone(),
            events: Vec::new(),
            source_gone: self.source_gone(),
        })
    }
}

/// A `cost_days` row.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IndexedCostDay {
    pub identity: SessionIdentity,
    #[serde(flatten)]
    pub day: CostDayInput,
}

impl IndexedCostDay {
    /// The row as a cost record, with the project and kinds of `session`.
    /// `session_name` is the stored (user-typed) title, else empty.
    pub fn to_cost_record(&self, session: Option<&IndexedSession>) -> SessionCostRecord {
        let day = &self.day;
        SessionCostRecord {
            session_id: self.identity.session_id.clone(),
            repo_root: session.and_then(|s| s.repo_root.clone()),
            worktree: session.and_then(|s| s.worktree.clone()),
            project: session.and_then(|s| s.project.clone()).unwrap_or_default(),
            project_name: session
                .and_then(|s| s.project_name.clone())
                .unwrap_or_default(),
            model: day.model.clone(),
            provider: self.identity.provider.as_key().to_string(),
            surface: session.and_then(|s| s.surface.clone()),
            agent_kind: session.and_then(|s| s.agent_kind.clone()),
            cost: day.cost,
            cost_available: day.cost_available,
            input_tokens: day.input_tokens,
            cached_input_tokens: day.cached_input_tokens,
            output_tokens: day.output_tokens,
            reasoning_output_tokens: day.reasoning_output_tokens,
            total_tokens: day.total_tokens,
            timestamp: day.timestamp.clone(),
            date: day.date.clone(),
            session_name: session.and_then(|s| s.title.clone()).unwrap_or_default(),
            source_gone: session.is_some_and(IndexedSession::source_gone),
        }
    }
}

fn non_empty(value: &str) -> Option<String> {
    (!value.is_empty()).then(|| value.to_string())
}

#[cfg(test)]
mod survival_tests;
#[cfg(test)]
mod tests;
