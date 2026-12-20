//! `c9watch review`: the review card of one session, or the queue of
//! sessions to review.
//!
//! The work is in `session::review`. The session reference is resolved
//! like `activity` resolves it (Claude Code and Codex files, by name).
//! `--mark` and `--unmark` write `reviewed.json` in c9watch's data folder,
//! the same file the app's REVIEW tab writes; nothing else is written.

use crate::session::review::{
    default_store_path, history_title, review_queue_keeping_cards, session_review_in,
    ReviewQueueItem, ReviewStore, REVIEW_SCHEMA,
};
use serde::Serialize;

/// Default window of the queue, in hours.
pub(super) const DEFAULT_SINCE_HOURS: u32 = 24;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct QueueOutput {
    schema: u32,
    since: String,
    to_review: Vec<ReviewQueueItem>,
    reviewed: Vec<ReviewQueueItem>,
}

/// A session of a provider review does not read (Cursor, Pi) that
/// `reference` names: say so instead of "no session found".
fn unsupported_match(home: &std::path::Path, reference: &str) -> Option<String> {
    use crate::session::SessionProvider;
    let found = [
        (
            SessionProvider::Cursor,
            crate::session::cursor_session_ids(home, reference),
        ),
        (
            SessionProvider::Pi,
            crate::session::pi_session_ids(home, reference),
        ),
    ];
    found
        .into_iter()
        .find(|(_, ids)| !ids.is_empty())
        .map(|(provider, _)| {
            format!(
                "review is not supported for {} sessions (supported: Claude Code, Codex)",
                provider.label()
            )
        })
}

pub(super) fn cmd_review(
    reference: Option<&str>,
    mark: bool,
    unmark: bool,
    since_hours: u32,
    pretty: bool,
) -> Result<(), String> {
    if reference.is_some_and(super::report::is_reported_reference) {
        return Err(super::report::NO_CONVERSATION.into());
    }
    let home = dirs::home_dir().ok_or("Failed to get home directory")?;
    let store_path = default_store_path().ok_or("Failed to find the data folder")?;
    // An unreadable list is an error: a queue without it would list every
    // reviewed session again, and nothing would say why.
    let mut store = ReviewStore::read(&store_path)?;
    let Some(reference) = reference else {
        if mark || unmark {
            return Err("--mark and --unmark need a session".to_string());
        }
        let now = chrono::Utc::now().timestamp_millis();
        let since = now - i64::from(since_hours) * 60 * 60 * 1000;
        let cards_path = store_path.with_file_name(crate::session::review::CARDS_FILE_NAME);
        let queue = review_queue_keeping_cards(&home, &store, since, now, &cards_path)?;
        return super::print_json(
            &QueueOutput {
                schema: REVIEW_SCHEMA,
                since: queue.since,
                to_review: queue.to_review.iter().map(ReviewQueueItem::from).collect(),
                reviewed: queue.reviewed.iter().map(ReviewQueueItem::from).collect(),
            },
            pretty,
        );
    };
    let (session_id, provider) = super::activity::resolve(&home, reference)
        .map_err(|error| unsupported_match(&home, reference).unwrap_or(error))?;
    let mut review = session_review_in(&home, &session_id, provider)?;
    review.title = history_title(&home, provider, &session_id);
    if mark || unmark {
        let now = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        store = ReviewStore::update(&store_path, |store| {
            if mark {
                store.mark(&review, &now, None);
            } else {
                store.unmark(&review.session_key);
            }
            store.clone()
        })?;
    }
    review.reviewed_at = store.reviewed_at(&review).map(str::to_string);
    super::print_json(&review, pretty)
}

/// `c9watch review <session> --changes [--base <commit>]`.
pub(super) fn cmd_review_changes(
    reference: &str,
    base: Option<&str>,
    pretty: bool,
) -> Result<(), String> {
    if super::report::is_reported_reference(reference) {
        return Err(super::report::NO_CONVERSATION.into());
    }
    let home = dirs::home_dir().ok_or("Failed to get home directory")?;
    let (session_id, provider) = super::activity::resolve(&home, reference)
        .map_err(|error| unsupported_match(&home, reference).unwrap_or(error))?;
    let changes = crate::session::changes::user_session_changes(&session_id, provider, base)?;
    if let Some(wanted) = base {
        let chosen = changes
            .base
            .as_ref()
            .is_some_and(|b| b.source == crate::session::changes::BaseSource::Chosen);
        if !chosen && changes.repo_root.is_some() {
            return Err(format!(
                "--base {wanted} is not a commit of this repository (give a commit id)"
            ));
        }
    }
    super::print_json(&changes, pretty)
}

/// `c9watch review <session> --tree`: the card of each session in the
/// session's tree, root first, and how many of them have flags.
pub(super) fn cmd_review_tree(reference: &str, pretty: bool) -> Result<(), String> {
    use crate::session::SessionProvider;
    if super::report::is_reported_reference(reference) {
        return Err(super::report::NO_CONVERSATION.into());
    }
    let home = dirs::home_dir().ok_or("Failed to get home directory")?;
    let store_path = default_store_path().ok_or("Failed to find the data folder")?;
    let store = ReviewStore::read(&store_path)?;
    let (session_id, provider) = super::activity::resolve(&home, reference)
        .map_err(|error| unsupported_match(&home, reference).unwrap_or(error))?;
    let key = crate::session::source::SessionIdentity::new(provider, session_id.clone()).key();
    // Live relations count too: the app records them, the CLI alone may not have.
    let live = crate::session::enrichment::detect_and_enrich_sessions_for(
        crate::session::ProviderFilter::ALL,
    )
    .map(|(sessions, _)| sessions)
    .unwrap_or_default();
    let index_path = crate::session::local_index::default_index_path();
    let members = super::groups::tree_members(&key, &live, index_path.as_deref());
    let root = members.first().map(|(k, _)| k.clone()).unwrap_or(key);
    let mut flagged = 0usize;
    let mut flags = 0usize;
    let mut reviewed = 0usize;
    let sessions: Vec<serde_json::Value> = members
        .iter()
        .map(|(member, membership)| {
            let mut out = serde_json::json!({ "sessionKey": member });
            if let Some(m) = membership {
                if let Some(parent) = &m.parent {
                    out["parent"] = serde_json::json!(parent);
                }
                if let Some(relation) = &m.relation {
                    out["relation"] = serde_json::json!(relation);
                }
                if m.inferred {
                    out["inferred"] = serde_json::json!(true);
                }
            }
            let card = member
                .split_once(':')
                .and_then(|(p, id)| Some((SessionProvider::from_key(p)?, id)))
                .ok_or_else(|| format!("not a session key: {member}"))
                .and_then(|(provider, id)| {
                    let mut review = session_review_in(&home, id, provider)?;
                    review.title = history_title(&home, provider, id);
                    review.reviewed_at = store.reviewed_at(&review).map(str::to_string);
                    Ok(review)
                });
            match card {
                Ok(review) => {
                    flags += review.flags.len();
                    flagged += usize::from(!review.flags.is_empty());
                    reviewed += usize::from(review.reviewed_at.is_some());
                    out["review"] = serde_json::to_value(&review).unwrap_or_default();
                }
                // A member this command cannot read (a provider review does
                // not support, or a record that is gone) stays listed.
                Err(error) => out["error"] = serde_json::json!(error),
            }
            out
        })
        .collect();
    super::print_json(
        &serde_json::json!({
            "schema": REVIEW_SCHEMA,
            "root": root,
            "summary": {
                "sessions": sessions.len(),
                "flagged": flagged,
                "flags": flags,
                "reviewed": reviewed,
            },
            "sessions": sessions,
        }),
        pretty,
    )
}
