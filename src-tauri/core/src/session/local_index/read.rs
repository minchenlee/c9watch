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
//! Cost adds one rule for a session that is partly live: its stored days
//! whose date live data no longer has are added (see
//! [`merge_cost_records`]).
//!
//! Reads never fail or wait because of the index: a missing file is
//! silent, any other error is logged and the live data is returned as it
//! is. Nothing here creates or writes the file.

use super::{IndexedSession, LocalIndex};
use crate::session::activity::SessionActivity;
use crate::session::cost::SessionCostRecord;
use crate::session::history::HistoryEntry;
use crate::session::source::{SessionIdentity, SessionProvider};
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
    !source.path.is_empty()
        && super::source_state(Path::new(&source.path)) == super::SourceState::Missing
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

/// `records` (the live flat cost records) with the index's cost rows that
/// live data no longer has, marked `source_gone`. The unit is the date:
///
/// - a session with live records gets the stored days whose date none of
///   its live records has (one of its source files was deleted); a date
///   that live data has is never added, so nothing is counted twice, even
///   when the stored rows of that date name another model;
/// - a session with no live record gets all its stored days when it is
///   gone and its source is missing (the rule of [`merge_history`]).
///
/// `index_path: None` returns `records` unchanged.
pub fn merge_cost_records(
    mut records: Vec<SessionCostRecord>,
    index_path: Option<&Path>,
) -> Vec<SessionCostRecord> {
    let Some(index) = index_path.and_then(open_for_read) else {
        return records;
    };
    // Live dates per session, and one live record per session to copy the
    // session fields from.
    let mut live: HashMap<SessionIdentity, (HashSet<String>, usize)> = HashMap::new();
    for (at, record) in records.iter().enumerate() {
        let Some(provider) = SessionProvider::from_key(&record.provider) else {
            continue;
        };
        live.entry(SessionIdentity::new(provider, record.session_id.clone()))
            .or_insert_with(|| (HashSet::new(), at))
            .0
            .insert(record.date.clone());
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
    let days = match index.cost_days_for(&identities) {
        Ok(days) => days,
        Err(error) => {
            log_read_error(&error);
            return records;
        }
    };
    let gone_by_id: HashMap<&SessionIdentity, &IndexedSession> =
        gone.iter().map(|s| (&s.identity, s)).collect();
    let mut added = Vec::new();
    for day in &days {
        if let Some((dates, at)) = live.get(&day.identity) {
            if dates.contains(&day.day.date) {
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
    records.extend(added);
    records
}

/// The stored activity summary of `provider:session_id` (no events), marked
/// `source_gone`, when the row is gone, its source is missing now and it
/// has a summary. The caller uses it only after the live lookup failed.
pub fn gone_activity(
    index_path: &Path,
    provider: SessionProvider,
    session_id: &str,
) -> Option<SessionActivity> {
    let index = open_for_read(index_path)?;
    let identity = SessionIdentity::new(provider, session_id);
    let session = match index.get_session(&identity) {
        Ok(session) => session?,
        Err(error) => {
            log_read_error(&error);
            return None;
        }
    };
    if !session.source_gone() || !source_is_missing(&session) {
        return None;
    }
    let mut activity = session.to_session_activity()?;
    activity.source_gone = true;
    Some(activity)
}

#[cfg(test)]
mod tests;
