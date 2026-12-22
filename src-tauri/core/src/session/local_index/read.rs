//! The read path (M14 WP2): what History, Cost and Activity add from the
//! index to the live data.
//!
//! The rule for a whole session, the same on every surface:
//! - live data wins: an index row is used only when its `provider:id` is
//!   absent from the live result;
//! - the row must carry the importer's gone mark (`source_gone_ms`), and
//!   its recorded source must be missing right now ([`super::source_state`],
//!   the function the importer's sweep uses: a symlink whose target was
//!   deleted is missing). A source that still exists (the live path
//!   filtered the session for another reason) or that cannot be checked
//!   (permission denied, no recorded path) is not brought back.
//!
//! Cost adds rules per date for a session that is partly live: its stored
//! days whose date live data no longer has are added, and a stored day
//! with more tokens than the live day of that date replaces it (see
//! [`merge_cost_records`]).
//!
//! Reads never fail or wait because of the index: a missing file is
//! silent, any other error is logged and the live data is returned as it
//! is. Nothing here creates or writes the file.

use super::{IndexedCostDay, IndexedSession, LocalIndex};
use crate::session::activity::SessionActivity;
use crate::session::cost::SessionCostRecord;
use crate::session::history::HistoryEntry;
use crate::session::source::{SessionIdentity, SessionProvider};
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::path::Path;

/// The index at `path` for reading, or `None` (logged unless the file does
/// not exist).
pub(crate) fn open_for_read(path: &Path) -> Option<LocalIndex> {
    match LocalIndex::open_read_only(path) {
        Ok(index) => Some(index),
        Err(super::IndexError::NotFound(_)) => None,
        Err(error) => {
            log_read_error(&error);
            None
        }
    }
}

fn log_read_error(error: &super::IndexError) {
    crate::debug_log::log_warn(&format!(
        "[local-index] read skipped, using live data only: {error}"
    ));
}

/// Whether the session's recorded source is missing right now. `false` when
/// no path was recorded or the check fails for another reason.
pub(crate) fn source_is_missing(session: &IndexedSession) -> bool {
    let Some(source) = session.source.as_ref() else {
        return false;
    };
    if source.path.is_empty() {
        return false;
    }
    let path = Path::new(&source.path);
    let state = match crate::session::adapters::registry().find(session.identity.provider) {
        Some(adapter) => adapter.source_state(path, &session.identity.session_id),
        None => super::source_state(path),
    };
    state == super::SourceState::Missing
}

/// The gone sessions of `index` that may be added to a live result whose
/// keys (`provider:id`) are `live_keys`.
pub(crate) fn addable_gone_sessions(
    index: &LocalIndex,
    live_keys: &HashSet<String>,
) -> Vec<IndexedSession> {
    match index.list_gone_sessions() {
        Ok(sessions) => sessions
            .into_iter()
            .filter(|session| !live_keys.contains(&session.identity.key()))
            .filter(source_is_missing)
            .collect(),
        Err(error) => {
            log_read_error(&error);
            Vec::new()
        }
    }
}

/// `entries` (the live History) with the index's gone sessions added,
/// marked `source_gone`, newest first. `index_path: None` returns `entries`
/// unchanged.
pub fn merge_history(
    mut entries: Vec<HistoryEntry>,
    index_path: Option<&Path>,
) -> Vec<HistoryEntry> {
    let Some(index) = index_path.and_then(open_for_read) else {
        return entries;
    };
    let live: HashSet<String> = entries
        .iter()
        .map(|entry| format!("{}:{}", entry.provider, entry.session_id))
        .collect();
    let gone = addable_gone_sessions(&index, &live);
    if gone.is_empty() {
        return entries;
    }
    entries.extend(gone.iter().map(|session| {
        let mut entry = session.to_history_entry();
        entry.source_gone = true;
        entry
    }));
    // Stable: live entries keep their order among equal timestamps.
    entries.sort_by(|left, right| right.timestamp.cmp(&left.timestamp));
    entries
}

/// Fill in what History shows beside each entry: the git repository of
/// its folder (read from the folder while it exists, else the one the
/// index kept), and the tree of related sessions it belongs to, from the
/// relations the index kept (`super::relations`) and the parent threads it
/// recorded. `index_path: None` or an unreadable index: repositories from
/// the folders only, no trees.
pub fn annotate_history(entries: &mut [HistoryEntry], index_path: Option<&Path>) {
    for entry in entries.iter_mut().filter(|e| e.repo_root.is_none()) {
        if let Some(identity) = crate::session::repo::resolve_cached(&entry.project) {
            entry.repo_root = Some(identity.root);
            entry.worktree = identity.worktree;
        }
    }
    let Some(index) = index_path.and_then(open_for_read) else {
        return;
    };
    let links = match index.session_links() {
        Ok(links) => links,
        Err(error) => {
            log_read_error(&error);
            return;
        }
    };
    let by_key: HashMap<String, &super::relations::SessionLinks> =
        links.iter().map(|l| (l.identity.key(), l)).collect();
    for entry in entries.iter_mut().filter(|e| e.repo_root.is_none()) {
        let key = format!("{}:{}", entry.provider, entry.session_id);
        if let Some(stored) = by_key.get(&key).filter(|l| l.repo_root.is_some()) {
            entry.repo_root = stored.repo_root.clone();
            entry.worktree = stored.worktree.clone();
        }
    }
    let edges = stored_edges(&index, &links);
    let nodes: Vec<(String, i64)> = entries
        .iter()
        .map(|e| {
            (
                format!("{}:{}", e.provider, e.session_id),
                i64::try_from(e.timestamp).unwrap_or(i64::MAX),
            )
        })
        .collect();
    let mut trees = super::relations::group_trees(&nodes, &edges);
    for entry in entries.iter_mut() {
        entry.tree = trees.remove(&format!("{}:{}", entry.provider, entry.session_id));
    }
}

/// The edges the index keeps: its relations, and each session's
/// provider parent thread.
fn stored_edges(
    index: &LocalIndex,
    links: &[super::relations::SessionLinks],
) -> Vec<super::relations::TreeEdge> {
    let relations = index.relations().unwrap_or_else(|error| {
        log_read_error(&error);
        Vec::new()
    });
    let mut edges: Vec<super::relations::TreeEdge> = relations
        .iter()
        .map(super::relations::TreeEdge::from)
        .collect();
    edges.extend(links.iter().filter_map(|l| {
        let parent = l.parent_session_id.as_ref()?;
        Some(super::relations::TreeEdge {
            parent: SessionIdentity::new(l.identity.provider, parent.clone()).key(),
            child: l.identity.key(),
            kind: crate::session::tree::Relation::Thread.as_str().to_string(),
            inferred: false,
        })
    }));
    edges
}

/// What the index knows of trees: every indexed session (`key`, start ms)
/// and the edges between them. Empty without an index.
pub fn stored_tree_graph(
    index_path: Option<&Path>,
) -> (Vec<(String, i64)>, Vec<super::relations::TreeEdge>) {
    let Some(index) = index_path.and_then(open_for_read) else {
        return (Vec::new(), Vec::new());
    };
    let links = match index.session_links() {
        Ok(links) => links,
        Err(error) => {
            log_read_error(&error);
            return (Vec::new(), Vec::new());
        }
    };
    let edges = stored_edges(&index, &links);
    let nodes = links
        .iter()
        .map(|l| (l.identity.key(), l.started_ms))
        .collect();
    (nodes, edges)
}

/// The git repository of each cost record's folder: from the folder
/// while it exists, else the one the index kept.
pub fn annotate_cost_records(records: &mut [SessionCostRecord], index_path: Option<&Path>) {
    for record in records.iter_mut().filter(|r| r.repo_root.is_none()) {
        if let Some(identity) = crate::session::repo::resolve_cached(&record.project) {
            record.repo_root = Some(identity.root);
            record.worktree = identity.worktree;
        }
    }
    if records.iter().all(|r| r.repo_root.is_some()) {
        return;
    }
    let Some(index) = index_path.and_then(open_for_read) else {
        return;
    };
    let Ok(links) = index.session_links() else {
        return;
    };
    let by_key: HashMap<String, &super::relations::SessionLinks> = links
        .iter()
        .filter(|l| l.repo_root.is_some())
        .map(|l| (l.identity.key(), l))
        .collect();
    for record in records.iter_mut().filter(|r| r.repo_root.is_none()) {
        if let Some(stored) = by_key.get(&format!("{}:{}", record.provider, record.session_id)) {
            record.repo_root = stored.repo_root.clone();
            record.worktree = stored.worktree.clone();
        }
    }
}

/// `records` (the live flat cost records) with the index's cost rows that
/// live data no longer has, marked `source_gone`. The unit is the date:
///
/// - a session with live records gets the stored days whose date none of
///   its live records has (one of its source files was deleted);
/// - for a date both sides have, one side is taken whole, never a mix of
///   models: the stored rows when the stored day used more tokens than the
///   live day (a source that held part of that day was deleted; the store
///   keeps the larger day by the same rule, `store::stored_day_wins`), the
///   live records otherwise. Nothing is counted twice;
/// - a session with no live record gets all its stored days when it is
///   gone and its source is missing (the rule of [`merge_history`]).
///   Days counted by an older rule (`CostDayInput::is_outdated`) are used
///   only here.
///
/// Known limit (not handled): the first rule assumes the live loaders and
/// the stored rows put a usage on the same date. Today every loader dates
/// a record by the UTC `YYYY-MM-DD` prefix of its timestamp, and the store
/// keeps those dates. If a loader ever buckets differently (a local-time
/// day, say), a fully live session would get its old stored days added
/// beside the same usage under its new dates, counted twice. The test
/// `every_loader_dates_records_by_the_utc_prefix_of_the_timestamp` pins the
/// assumption and points here.
///
/// `index_path: None` returns `records` unchanged.
pub fn merge_cost_records(
    mut records: Vec<SessionCostRecord>,
    index_path: Option<&Path>,
) -> Vec<SessionCostRecord> {
    let Some(index) = index_path.and_then(open_for_read) else {
        return records;
    };
    // Live token totals per session and date, and one live record per
    // session to copy the session fields from.
    let mut live: HashMap<SessionIdentity, (HashMap<String, u64>, usize)> = HashMap::new();
    for (at, record) in records.iter().enumerate() {
        let Some(identity) = record_identity(record) else {
            continue;
        };
        let total = live
            .entry(identity)
            .or_insert_with(|| (HashMap::new(), at))
            .0
            .entry(record.date.clone())
            .or_default();
        *total = total.saturating_add(record.total_tokens);
    }
    let live_keys: HashSet<String> = records
        .iter()
        .map(|record| format!("{}:{}", record.provider, record.session_id))
        .collect();
    let gone = addable_gone_sessions(&index, &live_keys);

    let mut identities: Vec<SessionIdentity> = live.keys().cloned().collect();
    identities.sort_by(|a, b| {
        (a.provider.as_key(), &a.session_id).cmp(&(b.provider.as_key(), &b.session_id))
    });
    identities.extend(gone.iter().map(|s| s.identity.clone()));
    if identities.is_empty() {
        return records;
    }
    let days: Vec<IndexedCostDay> = match index.cost_days_for(&identities) {
        // Rows counted by an older rule cannot be compared with live ones:
        // only a session without live records still needs them.
        Ok(days) => days
            .into_iter()
            .filter(|day| {
                !live.contains_key(&day.identity) || !day.day.is_outdated(day.identity.provider)
            })
            .collect(),
        Err(error) => {
            log_read_error(&error);
            return records;
        }
    };
    let gone_by_id: HashMap<&SessionIdentity, &IndexedSession> =
        gone.iter().map(|s| (&s.identity, s)).collect();
    // The (session, date) pairs where the stored day wins over live data.
    let mut stored_totals: HashMap<(&SessionIdentity, &str), u64> = HashMap::new();
    for day in days.iter().filter(|day| live.contains_key(&day.identity)) {
        let total = stored_totals
            .entry((&day.identity, day.day.date.as_str()))
            .or_default();
        *total = total.saturating_add(day.day.total_tokens);
    }
    let stored_wins: HashSet<(SessionIdentity, String)> = stored_totals
        .iter()
        .filter(|((identity, date), stored)| {
            live[*identity].0.get(*date).is_some_and(|live_total| {
                super::store::stored_day_wins(Some(**stored), *live_total)
            })
        })
        .map(|((identity, date), _)| ((*identity).clone(), date.to_string()))
        .collect();
    let mut added = Vec::new();
    for day in &days {
        if let Some((dates, at)) = live.get(&day.identity) {
            let live_date = dates.contains_key(&day.day.date);
            if live_date && !stored_wins.contains(&(day.identity.clone(), day.day.date.clone())) {
                continue;
            }
            let like = &records[*at];
            let mut record = day.to_cost_record(None);
            record.project = like.project.clone();
            record.project_name = like.project_name.clone();
            record.surface = like.surface.clone();
            record.agent_kind = like.agent_kind.clone();
            record.session_name = like.session_name.clone();
            record.source_gone = true;
            added.push(record);
        } else if let Some(session) = gone_by_id.get(&day.identity) {
            let mut record = day.to_cost_record(Some(session));
            record.source_gone = true;
            added.push(record);
        }
    }
    if !stored_wins.is_empty() {
        records.retain(|record| {
            record_identity(record)
                .is_none_or(|identity| !stored_wins.contains(&(identity, record.date.clone())))
        });
    }
    records.extend(added);
    records
}

fn record_identity(record: &SessionCostRecord) -> Option<SessionIdentity> {
    SessionProvider::from_key(&record.provider)
        .map(|provider| SessionIdentity::new(provider, record.session_id.clone()))
}

/// What the index holds for the activity of a session whose records are
/// gone ([`gone_activity_state`]).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "state", rename_all = "camelCase")]
pub enum GoneActivity {
    /// The stored summary (no events), marked `source_gone`. Boxed: the
    /// other states are small.
    Found { activity: Box<SessionActivity> },
    /// Nothing to show: no index, no gone row for this key whose source is
    /// missing now, or a row with no summary.
    NotKept,
    /// The index, the row or its stored summary could not be read (logged
    /// once). Not the same as nothing kept.
    Unreadable { reason: String },
}

/// The id as the index stores it: `ProviderAdapter::stored_id` (Codex
/// thread ids are in lower case; other ids are kept as they are).
pub(crate) fn stored_id(provider: SessionProvider, session_id: &str) -> String {
    match crate::session::adapters::registry().find(provider) {
        Some(adapter) => adapter.stored_id(session_id),
        None => session_id.to_string(),
    }
}

/// The stored activity summary of `provider:session_id` when the row is
/// gone, its source is missing now and it has a summary; otherwise why
/// not. The caller uses it only when the session is absent from live data.
pub fn gone_activity_state(
    index_path: &Path,
    provider: SessionProvider,
    session_id: &str,
) -> GoneActivity {
    let index = match LocalIndex::open_read_only(index_path) {
        Ok(index) => index,
        Err(super::IndexError::NotFound(_)) => return GoneActivity::NotKept,
        Err(error) => {
            log_read_error(&error);
            return GoneActivity::Unreadable {
                reason: "the local index could not be read".to_string(),
            };
        }
    };
    let identity = SessionIdentity::new(provider, stored_id(provider, session_id));
    let session = match index.get_session(&identity) {
        Ok(Some(session)) => session,
        Ok(None) => return GoneActivity::NotKept,
        Err(error) => {
            log_read_error(&error);
            return GoneActivity::Unreadable {
                reason: "the local index could not be read".to_string(),
            };
        }
    };
    if !session.source_gone() || !source_is_missing(&session) {
        return GoneActivity::NotKept;
    }
    if session.activity_unreadable {
        crate::debug_log::log_warn(&format!(
            "[local-index] the stored activity summary of {} could not be read",
            identity.key()
        ));
        return GoneActivity::Unreadable {
            reason: "the activity summary kept in the local index could not be read".to_string(),
        };
    }
    match session.to_session_activity() {
        Some(mut activity) => {
            activity.source_gone = true;
            GoneActivity::Found {
                activity: Box::new(activity),
            }
        }
        None => GoneActivity::NotKept,
    }
}

/// [`gone_activity_state`] when it found a summary.
pub fn gone_activity(
    index_path: &Path,
    provider: SessionProvider,
    session_id: &str,
) -> Option<SessionActivity> {
    match gone_activity_state(index_path, provider, session_id) {
        GoneActivity::Found { activity } => Some(*activity),
        GoneActivity::NotKept | GoneActivity::Unreadable { .. } => None,
    }
}

#[cfg(test)]
mod tests;
