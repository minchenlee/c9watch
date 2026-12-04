//! Which status changes notify (#10). Shared by the GUI poll and the
//! engine's detection, which each keep their own `prev` map: the GUI fires
//! native and web notifications, the engine emits `notification.*` events.

use crate::session::{Session, SessionStatus};
use std::collections::{HashMap, HashSet};

/// The row shows `NeedsAttention` only because one of its subagents waits
/// (`attentionFrom`): the subagent's own row notifies for that wait, this
/// one does not, and it is not counted.
pub fn attention_inherited(session: &Session) -> bool {
    session.attention_from.is_some() && session.status == SessionStatus::NeedsAttention
}

/// Update `prev` with this cycle's statuses and return the sessions that
/// moved from `Working` to `NeedsAttention` or `WaitingForInput`.
///
/// A row whose `NeedsAttention` is inherited from a subagent
/// ([`attention_inherited`]) never notifies, and `prev` keeps the status it
/// had before: the wait's owner (the subagent's row) notifies, and when the
/// row then gets a prompt of its own, `Working → NeedsAttention` still
/// notifies.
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
        if session.is_uncertain() || attention_inherited(session) {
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
            if should_notify {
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

    /// A row as enrichment gives it: `inherited` when its NeedsAttention
    /// comes only from a subagent's wait.
    fn row(key: &str, status: SessionStatus, inherited: bool) -> Session {
        let mut s = session(key, status);
        s.attention_from = inherited.then(|| "subagent".to_string());
        s
    }

    fn fire(prev: &mut HashMap<String, SessionStatus>, rows: &[Session]) -> Vec<String> {
        notification_transitions(prev, false, rows)
            .into_iter()
            .map(|s| s.session_key.clone())
            .collect()
    }

    use SessionStatus::{NeedsAttention as Na, WaitingForInput as Idle, Working};

    /// The wait's owner (the subagent's row) notifies, whatever the parent
    /// shows; the parent's inherited NeedsAttention never does.
    #[test]
    fn a_subagents_wait_notifies_once_on_its_own_row() {
        // (parent before, parent after): working, idle, already waiting for
        // its own prompt.
        for (before, after, after_inherited) in
            [(Working, Na, true), (Idle, Na, true), (Na, Na, false)]
        {
            let mut prev = HashMap::new();
            fire(
                &mut prev,
                &[row("p", before.clone(), false), row("c", Working, false)],
            );
            let fired = fire(
                &mut prev,
                &[row("p", after, after_inherited), row("c", Na, false)],
            );
            assert_eq!(fired, ["c"], "parent {before:?}");
        }
    }

    /// A second subagent asking while the first waits notifies on its own row.
    #[test]
    fn a_second_subagents_wait_notifies_too() {
        let mut prev = HashMap::new();
        fire(
            &mut prev,
            &[
                row("p", Working, false),
                row("c1", Working, false),
                row("c2", Working, false),
            ],
        );
        let first = [
            row("p", Na, true),
            row("c1", Na, false),
            row("c2", Working, false),
        ];
        assert_eq!(fire(&mut prev, &first), ["c1"]);
        let second = [
            row("p", Na, true),
            row("c1", Na, false),
            row("c2", Na, false),
        ];
        assert_eq!(fire(&mut prev, &second), ["c2"]);
    }

    /// The parent's own prompt while it shows a subagent's wait still
    /// notifies: the inherited status never replaced its last own status.
    #[test]
    fn a_parents_own_prompt_after_an_inherited_wait_notifies() {
        let mut prev = HashMap::new();
        fire(
            &mut prev,
            &[row("p", Working, false), row("c", Working, false)],
        );
        fire(&mut prev, &[row("p", Na, true), row("c", Na, false)]);
        assert_eq!(prev.get("p"), Some(&Working));
        assert_eq!(
            fire(&mut prev, &[row("p", Na, false), row("c", Na, false)]),
            ["p"]
        );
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
