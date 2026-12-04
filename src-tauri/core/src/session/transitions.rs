//! Which status changes notify (#10). Shared by the GUI poll and the
//! engine's detection, which each keep their own `prev` map: the GUI fires
//! native and web notifications, the engine emits `notification.*` events.

use crate::session::source::{AgentKind, SessionProvider};
use crate::session::{Session, SessionStatus};
use std::collections::{HashMap, HashSet};

/// A Codex subagent's approval wait that its parent's row also shows: the
/// app nests the subagent inside the parent's card, and c9watch shows the
/// subagent's reported wait on both rows (`report::codex_wait`). The parent
/// is the one that notifies, counts as needing attention and gets the
/// `waiting` alert for it; the subagent's row does not, so one prompt gives
/// one of each. When the parent is not listed or does not show
/// `NeedsAttention`, the subagent's row keeps them (never none).
pub fn attention_shown_by_parent(session: &Session, sessions: &[Session]) -> bool {
    session.provider == SessionProvider::Codex
        && session.agent_kind == AgentKind::Subagent
        && session.status == SessionStatus::NeedsAttention
        && session.parent_thread_id.as_deref().is_some_and(|parent| {
            sessions.iter().any(|p| {
                p.provider == SessionProvider::Codex
                    && p.id.eq_ignore_ascii_case(parent)
                    && p.status == SessionStatus::NeedsAttention
            })
        })
}

/// Update `prev` with this cycle's statuses and return the sessions that
/// moved from `Working` to `NeedsAttention` or `WaitingForInput`, except a
/// subagent whose wait its parent shows ([`attention_shown_by_parent`]).
///
/// On the first cycle the map is only seeded and nothing is returned.
/// Keys of sessions that are no longer present are pruned.
pub fn notification_transitions<'a>(
    prev: &mut HashMap<String, SessionStatus>,
    first_cycle: bool,
    sessions: &'a [Session],
) -> Vec<&'a Session> {
    let mut transitioned = Vec::new();
    for session in sessions {
        // Roadmap M2: c9watch cannot tell this status, so it never
        // notifies, and `prev` keeps the last status it could tell: when the
        // status is understood again, a real Working → waiting change
        // still notifies.
        if session.is_uncertain() {
            continue;
        }
        if !first_cycle {
            let should_notify = matches!(
                (prev.get(&session.session_key), &session.status),
                (
                    Some(SessionStatus::Working),
                    SessionStatus::NeedsAttention | SessionStatus::WaitingForInput,
                )
            );
            if should_notify && !attention_shown_by_parent(session, sessions) {
                transitioned.push(session);
            }
        }
        prev.insert(session.session_key.clone(), session.status.clone());
    }
    let current: HashSet<&str> = sessions.iter().map(|s| s.session_key.as_str()).collect();
    prev.retain(|id, _| current.contains(id.as_str()));
    transitioned
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session(key: &str, status: SessionStatus) -> Session {
        let mut s = Session::fixture(key, status);
        s.session_key = key.to_string();
        s
    }

    fn keys(sessions: Vec<&Session>) -> Vec<&str> {
        sessions.iter().map(|s| s.session_key.as_str()).collect()
    }

    #[test]
    fn transitions_first_cycle_seeds_without_notifying() {
        let mut prev = HashMap::new();
        prev.insert("gone".to_string(), SessionStatus::Working);
        let sessions = vec![session("a", SessionStatus::WaitingForInput)];

        assert!(notification_transitions(&mut prev, true, &sessions).is_empty());
        assert_eq!(prev.len(), 1);
        assert_eq!(prev.get("a"), Some(&SessionStatus::WaitingForInput));
    }

    #[test]
    fn transitions_working_to_waiting_or_attention_notifies() {
        let mut prev = HashMap::new();
        prev.insert("a".to_string(), SessionStatus::Working);
        prev.insert("b".to_string(), SessionStatus::Working);
        prev.insert("c".to_string(), SessionStatus::Working);
        let sessions = vec![
            session("a", SessionStatus::WaitingForInput),
            session("b", SessionStatus::NeedsAttention),
            session("c", SessionStatus::Working),
        ];

        let fired = notification_transitions(&mut prev, false, &sessions);
        assert_eq!(keys(fired), vec!["a", "b"]);
        assert_eq!(prev.get("a"), Some(&SessionStatus::WaitingForInput));
        assert_eq!(prev.get("b"), Some(&SessionStatus::NeedsAttention));
        assert_eq!(prev.get("c"), Some(&SessionStatus::Working));
    }

    #[test]
    fn transitions_from_non_working_or_unknown_do_not_notify() {
        let mut prev = HashMap::new();
        prev.insert("a".to_string(), SessionStatus::WaitingForInput);
        prev.insert("b".to_string(), SessionStatus::NeedsAttention);
        let sessions = vec![
            session("a", SessionStatus::NeedsAttention),
            session("b", SessionStatus::WaitingForInput),
            session("new", SessionStatus::WaitingForInput),
        ];

        assert!(notification_transitions(&mut prev, false, &sessions).is_empty());
        assert_eq!(prev.get("new"), Some(&SessionStatus::WaitingForInput));
    }

    #[test]
    fn an_uncertain_session_never_notifies_and_keeps_its_last_status() {
        let mut prev = HashMap::new();
        prev.insert("a".to_string(), SessionStatus::Working);
        let mut unsure = session("a", SessionStatus::WaitingForInput);
        crate::session::enrichment::mark_uncertain(&mut unsure, "test".into());
        assert!(notification_transitions(&mut prev, false, &[unsure]).is_empty());
        assert_eq!(prev.get("a"), Some(&SessionStatus::Working));
        let back = vec![session("a", SessionStatus::WaitingForInput)];
        assert_eq!(
            keys(notification_transitions(&mut prev, false, &back)),
            vec!["a"]
        );
    }

    fn codex(id: &str, status: SessionStatus, parent: Option<&str>) -> Session {
        let mut s = Session::fixture(id, status);
        s.provider = SessionProvider::Codex;
        s.session_key = format!("codex:{id}");
        if let Some(parent) = parent {
            s.agent_kind = AgentKind::Subagent;
            s.parent_thread_id = Some(parent.to_string());
        }
        s
    }

    #[test]
    fn a_subagents_wait_notifies_once_on_its_parent() {
        let mut prev = HashMap::new();
        let working = [
            codex("p", SessionStatus::Working, None),
            codex("c", SessionStatus::Working, Some("P")),
        ];
        notification_transitions(&mut prev, false, &working);
        let waiting = [
            codex("p", SessionStatus::NeedsAttention, None),
            codex("c", SessionStatus::NeedsAttention, Some("P")),
        ];
        assert_eq!(
            keys(notification_transitions(&mut prev, false, &waiting)),
            vec!["codex:p"]
        );
    }

    #[test]
    fn a_subagents_wait_notifies_on_its_own_row_when_the_parent_does_not_show_it() {
        for parent in [vec![codex("p", SessionStatus::Working, None)], vec![]] {
            let mut prev = HashMap::new();
            let mut before = parent.clone();
            before.push(codex("c", SessionStatus::Working, Some("p")));
            notification_transitions(&mut prev, false, &before);
            let mut after = parent.clone();
            after.push(codex("c", SessionStatus::NeedsAttention, Some("p")));
            assert_eq!(
                keys(notification_transitions(&mut prev, false, &after)),
                vec!["codex:c"]
            );
        }
    }

    #[test]
    fn transitions_prune_disappeared_sessions() {
        let mut prev = HashMap::new();
        prev.insert("a".to_string(), SessionStatus::Working);
        prev.insert("gone".to_string(), SessionStatus::Working);
        let sessions = vec![session("a", SessionStatus::Working)];

        assert!(notification_transitions(&mut prev, false, &sessions).is_empty());
        assert!(!prev.contains_key("gone"));
        assert_eq!(prev.len(), 1);
    }
}
