//! `c9watch tree` and `c9watch wait --children` (roadmap M12).
//!
//! The relations come from `session::tree::build_tree`; this module reads
//! the live sessions and prints. `docs/cli.md` ("tree") and
//! `docs/cli-events.md` ("wait --children") describe the output.

use super::session_json::{compact_session, full_session};
use super::{contract, print_line, watch, DetectArgs, Poll};
use crate::session;
use crate::session::subagents::SubagentStatus;
use crate::session::tree::{is_stale, recorded_parents, tree_json, SubagentsByParent, TreeSession};
use crate::session::SessionStatus;
use std::collections::{BTreeMap, BTreeSet, HashSet};

/// The subagents inside the records of the live `sessions`
/// (`ProviderAdapter::subagent_calls`: Claude Code's Agent calls), keyed by
/// parent session key. Only providers in `providers` with subagent calls
/// and a live session are asked.
fn live_subagents(
    sessions: &[session::enrichment::Session],
    providers: session::ProviderFilter,
) -> SubagentsByParent {
    let mut out = SubagentsByParent::new();
    for adapter in session::adapters::registry().adapters() {
        let provider = adapter.provider();
        if !providers.includes(provider) || !adapter.capabilities().subagent_calls {
            continue;
        }
        let live: HashSet<String> = sessions
            .iter()
            .filter(|s| s.provider == provider)
            .map(|s| s.id.clone())
            .collect();
        if live.is_empty() {
            continue;
        }
        out.extend(adapter.subagent_calls(&live));
    }
    out
}

pub(super) fn cmd_tree(compact: bool, pretty: bool, detect: &DetectArgs) -> Result<(), String> {
    let providers = detect.filter();
    let (sessions, diagnostics) = session::enrichment::detect_and_enrich_sessions_for(providers)?;
    println!(
        "{}",
        tree_text(sessions, diagnostics, compact, providers, pretty)?
    );
    Ok(())
}

/// What `tree` prints for these sessions, without the line end.
pub(crate) fn tree_text(
    sessions: Vec<session::enrichment::Session>,
    diagnostics: session::DetectionDiagnostics,
    compact: bool,
    providers: session::ProviderFilter,
    pretty: bool,
) -> Result<String, String> {
    let subagents = live_subagents(&sessions, providers);
    let nodes: Vec<TreeSession> = sessions.iter().map(TreeSession::from_session).collect();
    let payloads: Vec<serde_json::Value> = sessions
        .into_iter()
        .map(|s| {
            if compact {
                compact_session(&s)
            } else {
                full_session(s)
            }
        })
        .collect();
    let tree = tree_json(&nodes, &payloads, &subagents, &diagnostics, compact);
    super::json_text(&contract::versioned(&tree), pretty)
}

/// One poll for `wait --children`: the live sessions and their subagents.
pub(crate) struct TreePoll {
    pub sessions: Vec<TreeSession>,
    pub subagents: SubagentsByParent,
}

impl TreePoll {
    fn snapshots(&self) -> Vec<watch::Snapshot> {
        self.sessions
            .iter()
            .map(|s| watch::Snapshot {
                key: s.key(),
                id: s.id.clone(),
                status: s.status.clone(),
                pending_tool: None,
                uncertain: s.is_uncertain(),
                last_certain: None,
            })
            .collect()
    }
}

/// The last state seen of one member of the waited-for tree.
#[derive(Debug, Clone, PartialEq)]
enum Member {
    Session {
        /// `None` once the session is no longer live.
        status: Option<SessionStatus>,
        last: SessionStatus,
        /// Live, and c9watch cannot tell its status (roadmap M2).
        uncertain: bool,
    },
    Subagent {
        /// `None` once the subagent is no longer listed.
        status: Option<SubagentStatus>,
        /// Running, but the parent moved past the call
        /// (`session::tree::is_stale`): not waited for.
        stale: bool,
    },
}

impl Member {
    /// A session that is Working, or a subagent running and not stale. A
    /// live session whose status c9watch cannot tell counts as working: an
    /// uncertain status meets no `done` (roadmap M2), so the tree is done
    /// only once it is certain and not Working.
    fn working(&self) -> bool {
        match self {
            Member::Session {
                status, uncertain, ..
            } => *status == Some(SessionStatus::Working) || (status.is_some() && *uncertain),
            Member::Subagent { status, stale } => {
                *status == Some(SubagentStatus::Running) && !stale
            }
        }
    }
}

/// The tree under one session, followed across polls.
///
/// Members are the addressed session and every live session that records a
/// member as its parent (any field [`recorded_parents`] reads, live or not),
/// to a fixed point, plus the Claude Code subagents of member sessions. A
/// member stays a member when it stops, so a child that outlives its parent
/// is still waited for.
pub(crate) struct TreeWait {
    target: String,
    members: BTreeMap<String, Member>,
}

impl TreeWait {
    pub(crate) fn new(target: String) -> Self {
        Self {
            target,
            members: BTreeMap::new(),
        }
    }

    /// Fold in one poll; returns whether the condition is met.
    pub(crate) fn step(&mut self, until: watch::Until, poll: &TreePoll) -> bool {
        let live: Vec<&TreeSession> = poll
            .sessions
            .iter()
            .filter(|s| s.agent_kind != session::source::AgentKind::Internal)
            .collect();
        let mut keys: BTreeSet<String> = self
            .members
            .iter()
            .filter(|(_, m)| matches!(m, Member::Session { .. }))
            .map(|(k, _)| k.clone())
            .collect();
        keys.insert(self.target.clone());
        loop {
            let before = keys.len();
            for s in &live {
                let key = s.key();
                if !keys.contains(&key)
                    && recorded_parents(s).iter().any(|(_, _, p)| keys.contains(p))
                {
                    keys.insert(key);
                }
            }
            if keys.len() == before {
                break;
            }
        }

        for key in &keys {
            let found = live.iter().find(|s| s.key() == *key);
            let now = found.map(|s| s.status.clone());
            let uncertain = found.is_some_and(|s| s.is_uncertain());
            let last = match (self.members.get(key), &now) {
                (_, Some(status)) => status.clone(),
                (Some(Member::Session { last, .. }), None) => last.clone(),
                // Never seen live (the target before it resolves): skip.
                _ => continue,
            };
            self.members.insert(
                key.clone(),
                Member::Session {
                    status: now,
                    last,
                    uncertain,
                },
            );
        }

        // Subagents of member Claude Code sessions; one no longer listed has
        // ended.
        let mut listed: HashSet<String> = HashSet::new();
        for key in &keys {
            let Some(list) = poll.subagents.get(key) else {
                continue;
            };
            for sa in list {
                let sub_key = format!("{key}#{}", sa.id);
                listed.insert(sub_key.clone());
                self.members.insert(
                    sub_key,
                    Member::Subagent {
                        status: Some(sa.status),
                        stale: is_stale(sa),
                    },
                );
            }
        }
        for (key, member) in self.members.iter_mut() {
            if let Member::Subagent { status, .. } = member {
                if !listed.contains(key) {
                    *status = None;
                }
            }
        }

        let working = self.members.values().any(Member::working);
        let any_live = self.members.values().any(|m| match m {
            Member::Session { status, .. } => status.is_some(),
            Member::Subagent { .. } => m.working(),
        });
        match until {
            watch::Until::Ended => !any_live,
            _ => !working,
        }
    }

    /// The line printed when the condition is met.
    pub(crate) fn event_json(&self, until: watch::Until, timestamp: &str) -> serde_json::Value {
        let id = self
            .target
            .split_once(':')
            .map(|(_, id)| id)
            .unwrap_or(&self.target);
        let mut keys: Vec<&String> = self.members.keys().collect();
        // The addressed session first, then the rest by key.
        keys.sort_by_key(|k| (**k != self.target, (*k).clone()));
        let nodes: Vec<serde_json::Value> = keys
            .into_iter()
            .map(|key| {
                let mut node = serde_json::json!({ "key": key });
                let obj = node.as_object_mut().expect("object");
                match &self.members[key] {
                    // A live uncertain member keeps the wait going, so it
                    // is never in the line printed.
                    Member::Session { status, last, .. } => {
                        obj.insert("type".into(), "session".into());
                        match status {
                            Some(status) => {
                                obj.insert("status".into(), serde_json::json!(status));
                            }
                            None => {
                                obj.insert("stopped".into(), true.into());
                                obj.insert("previousStatus".into(), serde_json::json!(last));
                            }
                        }
                    }
                    Member::Subagent { status, stale } => {
                        obj.insert("type".into(), "subagent".into());
                        match status {
                            Some(status) => {
                                obj.insert("subagentStatus".into(), serde_json::json!(status));
                                if *stale {
                                    obj.insert("stale".into(), true.into());
                                }
                            }
                            None => {
                                obj.insert("stopped".into(), true.into());
                            }
                        }
                    }
                }
                node
            })
            .collect();
        serde_json::json!({
            "schema": watch::EVENT_SCHEMA,
            "event": match until {
                watch::Until::Ended => "tree_ended",
                _ => "tree_done",
            },
            "sessionId": id,
            "sessionKey": self.target,
            "nodes": nodes,
            "timestamp": timestamp,
        })
    }
}

pub(super) const CHILDREN_UNTIL: &str = "--children works with --until done or --until ended";

/// `c9watch wait --children`: returns the process exit code.
pub(super) fn cmd_wait_children(
    reference: &str,
    until: watch::Until,
    timeout_secs: Option<u64>,
    interval_secs: u64,
    detect: &DetectArgs,
) -> Result<i32, String> {
    use std::sync::mpsc;
    use std::time::Duration;

    if !matches!(until, watch::Until::Done | watch::Until::Ended) {
        return Err(CHILDREN_UNTIL.to_string());
    }
    let interval = Duration::from_secs(interval_secs.max(1));
    let providers = detect.filter();
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || loop {
        let poll = match session::enrichment::detect_and_enrich_sessions_for(providers) {
            Ok((sessions, _)) => {
                let subagents = live_subagents(&sessions, providers);
                let poll = TreePoll {
                    sessions: sessions.iter().map(TreeSession::from_session).collect(),
                    subagents,
                };
                Poll::Live(poll.snapshots(), poll)
            }
            Err(_) => Poll::Missed,
        };
        if tx.send(poll).is_err() {
            return;
        }
        std::thread::sleep(interval);
    });
    let (code, line) = wait_children_loop(reference, until, timeout_secs, rx)?;
    if let Some(line) = line {
        print_line(&line);
    }
    Ok(code)
}

/// The `wait --children` loop over `polls`: the exit code and the line to
/// print. Errors resolving the reference are printed to stderr here, as
/// `wait` does.
pub(crate) fn wait_children_loop(
    reference: &str,
    until: watch::Until,
    timeout_secs: Option<u64>,
    polls: std::sync::mpsc::Receiver<Poll<TreePoll>>,
) -> Result<(i32, Option<serde_json::Value>), String> {
    use std::sync::mpsc::RecvTimeoutError;
    use std::time::{Duration, Instant};

    let deadline = timeout_secs.map(|t| Instant::now() + Duration::from_secs(t));
    let mut wait: Option<TreeWait> = None;
    loop {
        let poll = match deadline {
            Some(deadline) => {
                match polls.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
                    Ok(poll) => poll,
                    Err(RecvTimeoutError::Timeout) => return Ok((watch::EXIT_TIMEOUT, None)),
                    Err(RecvTimeoutError::Disconnected) => {
                        return Err("The session poller stopped".to_string())
                    }
                }
            }
            None => polls
                .recv()
                .map_err(|_| "The session poller stopped".to_string())?,
        };
        let (snapshots, poll) = match poll {
            Poll::Live(snapshots, poll) => (snapshots, poll),
            Poll::Missed if wait.is_none() => {
                return Err("Failed to read the live sessions".to_string())
            }
            Poll::Missed => continue,
        };
        if wait.is_none() {
            match watch::resolve_live_session(reference, &snapshots) {
                Ok(target) => wait = Some(TreeWait::new(target)),
                Err(e) => {
                    eprintln!("{}", serde_json::json!({ "error": e }));
                    return Ok((watch::EXIT_NOT_FOUND, None));
                }
            }
        }
        let state = wait.as_mut().expect("resolved");
        if state.step(until, &poll) {
            let line = state.event_json(until, &chrono::Utc::now().to_rfc3339());
            return Ok((0, Some(line)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::source::AgentKind;
    use crate::session::subagents::SubagentInfo;
    use crate::session::SessionProvider;
    use std::sync::mpsc;
    use watch::Until;
    use SessionStatus::*;

    const LEAD: &str = "00000000-0000-4000-8000-00000000c001";
    const MATE: &str = "00000000-0000-4000-8000-00000000c002";
    const CODEX_ROOT: &str = "00000000-0000-7000-8000-0000000c0d01";
    const CODEX_CHILD: &str = "00000000-0000-7000-8000-0000000c0d02";

    fn cc(id: &str, status: SessionStatus) -> TreeSession {
        TreeSession {
            id: id.into(),
            provider: SessionProvider::ClaudeCode,
            status,
            agent_kind: AgentKind::Root,
            parent_thread_id: None,
            root_session_id: None,
            teammate: None,
            launched_by: None,
            ended_launches: Vec::new(),
            status_certainty: None,
        }
    }

    fn mate(status: SessionStatus) -> TreeSession {
        let mut s = cc(MATE, status);
        s.teammate = Some(crate::session::teammates::TeammateLink {
            agent_name: "reviewer".into(),
            team_name: "session-00000000".into(),
            lead_session_id: LEAD.into(),
            agent_type: None,
        });
        s
    }

    fn codex(id: &str, parent: Option<&str>, status: SessionStatus) -> TreeSession {
        TreeSession {
            id: id.into(),
            provider: SessionProvider::Codex,
            status,
            agent_kind: if parent.is_some() {
                AgentKind::Subagent
            } else {
                AgentKind::Root
            },
            parent_thread_id: parent.map(str::to_string),
            root_session_id: Some(parent.unwrap_or(id).to_string()),
            teammate: None,
            launched_by: None,
            ended_launches: Vec::new(),
            status_certainty: None,
        }
    }

    fn test_subagent(parent: &str, id: &str, status: SubagentStatus) -> SubagentInfo {
        SubagentInfo {
            id: id.into(),
            agent_type: "Explore".into(),
            description: String::new(),
            started_at: "2026-01-01T00:00:00Z".into(),
            completed_at: (status == SubagentStatus::Completed)
                .then(|| "2026-01-01T00:01:00Z".into()),
            parent_session_id: parent.into(),
            status,
            turn_ended_after: false,
        }
    }

    fn poll(sessions: Vec<TreeSession>, subs: &[(&str, &str, SubagentStatus)]) -> TreePoll {
        let mut subagents = SubagentsByParent::new();
        for (parent, id, status) in subs {
            subagents
                .entry(format!("claudeCode:{parent}"))
                .or_default()
                .push(test_subagent(parent, id, *status));
        }
        TreePoll {
            sessions,
            subagents,
        }
    }

    /// Runs the loop over `polls` (no timeout) and returns its result.
    fn run(
        reference: &str,
        until: Until,
        polls: Vec<TreePoll>,
    ) -> Result<(i32, Option<serde_json::Value>), String> {
        let (tx, rx) = mpsc::channel();
        for p in polls {
            tx.send(Poll::Live(p.snapshots(), p)).unwrap();
        }
        drop(tx);
        wait_children_loop(reference, until, None, rx)
    }

    /// Roadmap M2: a member whose status c9watch cannot tell meets no
    /// `done`. The wait goes on until it is certain and not Working.
    #[test]
    fn an_uncertain_child_keeps_the_tree_waiting() {
        let uncertain = |mut s: TreeSession| {
            s.status = Connecting;
            s.status_certainty = Some(crate::session::StatusCertainty::Uncertain);
            s
        };
        let polls = vec![
            poll(
                vec![cc(LEAD, WaitingForInput), uncertain(mate(Working))],
                &[],
            ),
            poll(
                vec![cc(LEAD, WaitingForInput), uncertain(mate(Working))],
                &[],
            ),
            poll(vec![cc(LEAD, WaitingForInput), mate(WaitingForInput)], &[]),
        ];
        let (code, line) = run(LEAD, Until::Done, polls).unwrap();
        assert_eq!(code, 0);
        let line = line.unwrap();
        assert!(line["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|n| n["key"] == format!("claudeCode:{MATE}") && n["status"] == "WaitingForInput"));
    }

    /// The roadmap's acceptance: while a child still works, `wait --children`
    /// keeps waiting, though the addressed session itself is not working.
    /// Plain `wait --until done` would be met at the first poll.
    #[test]
    fn keeps_waiting_while_a_child_works() {
        use SubagentStatus::{Completed, Running};
        let polls = vec![
            // Lead idle; its subagent runs and its teammate works.
            poll(
                vec![cc(LEAD, WaitingForInput), mate(Working)],
                &[(LEAD, "toolu_1", Running)],
            ),
            // The subagent is done; the teammate still works.
            poll(
                vec![cc(LEAD, WaitingForInput), mate(Working)],
                &[(LEAD, "toolu_1", Completed)],
            ),
            // Everything is done.
            poll(
                vec![cc(LEAD, WaitingForInput), mate(WaitingForInput)],
                &[(LEAD, "toolu_1", Completed)],
            ),
        ];
        // Each poll is consumed in order; the loop must not stop before the
        // third. A poller that ran dry would be an error.
        let (code, line) = run(LEAD, Until::Done, polls).unwrap();
        assert_eq!(code, 0);
        let line = line.unwrap();
        assert_eq!(line["event"], "tree_done");
        assert_eq!(line["sessionKey"], format!("claudeCode:{LEAD}"));
        let nodes = line["nodes"].as_array().unwrap();
        assert_eq!(nodes[0]["key"], format!("claudeCode:{LEAD}"));
        assert!(nodes
            .iter()
            .any(|n| n["key"] == format!("claudeCode:{MATE}") && n["status"] == "WaitingForInput"));
        assert!(nodes
            .iter()
            .any(|n| n["key"] == format!("claudeCode:{LEAD}#toolu_1")
                && n["subagentStatus"] == "completed"));

        // With the third poll missing, the loop is still waiting when the
        // polls run out.
        let polls = vec![
            poll(vec![cc(LEAD, WaitingForInput), mate(Working)], &[]),
            poll(vec![cc(LEAD, WaitingForInput), mate(Working)], &[]),
        ];
        assert_eq!(
            run(LEAD, Until::Done, polls),
            Err("The session poller stopped".to_string())
        );
    }

    /// A tree with nothing working is done at once, as `wait --until done`
    /// is for a session that is not Working.
    #[test]
    fn a_tree_with_nothing_working_is_done_at_the_first_poll() {
        let polls = vec![poll(
            vec![cc(LEAD, WaitingForInput), mate(Connecting)],
            &[(LEAD, "t", SubagentStatus::Completed)],
        )];
        let (code, line) = run(&format!("claudeCode:{LEAD}"), Until::Done, polls).unwrap();
        assert_eq!(code, 0);
        assert_eq!(line.unwrap()["nodes"].as_array().unwrap().len(), 3);
    }

    /// A Codex child thread that appears after the wait began is waited for.
    #[test]
    fn a_child_that_appears_later_is_waited_for() {
        let polls = vec![
            poll(vec![codex(CODEX_ROOT, None, Working)], &[]),
            poll(
                vec![
                    codex(CODEX_ROOT, None, WaitingForInput),
                    codex(CODEX_CHILD, Some(CODEX_ROOT), Working),
                ],
                &[],
            ),
            poll(
                vec![
                    codex(CODEX_ROOT, None, WaitingForInput),
                    codex(CODEX_CHILD, Some(CODEX_ROOT), WaitingForInput),
                ],
                &[],
            ),
        ];
        let (code, line) = run("codex:00000000-0000-7000", Until::Done, polls).unwrap();
        assert_eq!(code, 0);
        let nodes = line.unwrap()["nodes"].clone();
        assert_eq!(nodes.as_array().unwrap().len(), 2);
        assert_eq!(nodes[1]["key"], format!("codex:{CODEX_CHILD}"));
    }

    /// A child that vanishes has stopped working; a child that outlives its
    /// parent is still waited for.
    #[test]
    fn vanished_children_end_and_orphans_are_followed() {
        let polls = vec![
            poll(
                vec![
                    codex(CODEX_ROOT, None, Working),
                    codex(CODEX_CHILD, Some(CODEX_ROOT), Working),
                ],
                &[],
            ),
            // The root stops; the child still works.
            poll(vec![codex(CODEX_CHILD, Some(CODEX_ROOT), Working)], &[]),
            // The child is gone too.
            poll(vec![], &[]),
        ];
        let (code, line) = run(CODEX_ROOT, Until::Done, polls).unwrap();
        assert_eq!(code, 0);
        let line = line.unwrap();
        for node in line["nodes"].as_array().unwrap() {
            assert_eq!(node["stopped"], true, "{node}");
            assert_eq!(node["previousStatus"], "Working", "{node}");
        }
    }

    /// `--until ended` waits until no member is live and no subagent runs.
    #[test]
    fn ended_waits_for_every_member_to_stop() {
        let polls = vec![
            poll(vec![cc(LEAD, WaitingForInput), mate(WaitingForInput)], &[]),
            poll(vec![mate(WaitingForInput)], &[]),
            poll(vec![], &[]),
        ];
        let (code, line) = run(LEAD, Until::Ended, polls).unwrap();
        assert_eq!(code, 0);
        assert_eq!(line.unwrap()["event"], "tree_ended");
    }

    /// Unrelated sessions, and a session of another provider that names the
    /// same id, are not members.
    #[test]
    fn unrelated_sessions_are_not_members() {
        let mut other = codex(CODEX_CHILD, Some(LEAD), Working);
        other.root_session_id = None;
        let polls = vec![poll(
            vec![cc(LEAD, WaitingForInput), other, cc("unrelated", Working)],
            &[],
        )];
        let (code, line) = run(LEAD, Until::Done, polls).unwrap();
        assert_eq!(code, 0);
        assert_eq!(line.unwrap()["nodes"].as_array().unwrap().len(), 1);
    }

    /// The reviewer's case: a subagent call with no result, then a later
    /// prompt and `end_turn` in the parent. The reader keeps it `running`;
    /// `wait --children` does not wait for it, and prints it `stale`.
    #[test]
    fn a_call_the_parent_moved_past_is_not_waited_for() {
        let mut p = poll(
            vec![cc(LEAD, WaitingForInput)],
            &[(LEAD, "toolu_old", SubagentStatus::Running)],
        );
        p.subagents.values_mut().for_each(|list| {
            list[0].turn_ended_after = true;
        });
        let (code, line) = run(LEAD, Until::Done, vec![p]).unwrap();
        assert_eq!(code, 0);
        let line = line.unwrap();
        let sub = &line["nodes"][1];
        assert_eq!(sub["key"], format!("claudeCode:{LEAD}#toolu_old"));
        assert_eq!(sub["subagentStatus"], "running");
        assert_eq!(sub["stale"], true);
        // Not stale: still waited for (the polls run out while waiting).
        let p = poll(
            vec![cc(LEAD, WaitingForInput)],
            &[(LEAD, "toolu_old", SubagentStatus::Running)],
        );
        assert!(run(LEAD, Until::Done, vec![p]).is_err());
        // `--until ended`: a stale call alone does not keep the tree live.
        let mut gone = poll(vec![], &[(LEAD, "toolu_old", SubagentStatus::Running)]);
        gone.subagents.values_mut().for_each(|list| {
            list[0].turn_ended_after = true;
        });
        let first = poll(
            vec![cc(LEAD, WaitingForInput)],
            &[(LEAD, "toolu_old", SubagentStatus::Running)],
        );
        let (code, _) = run(LEAD, Until::Ended, vec![first, gone]).unwrap();
        assert_eq!(code, 0);
    }

    /// No single live session: exit 4, [`watch::EXIT_NOT_FOUND`] as plain
    /// `wait` (2 is for usage errors). A subagent key is not a session.
    #[test]
    fn no_single_live_match_exits_4_and_timeout_exits_124() {
        let (code, line) = run("nope", Until::Done, vec![poll(vec![], &[])]).unwrap();
        assert_eq!((code, line), (watch::EXIT_NOT_FOUND, None));
        let p = poll(
            vec![cc(LEAD, WaitingForInput)],
            &[(LEAD, "toolu_1", SubagentStatus::Running)],
        );
        let sub = format!("claudeCode:{LEAD}#toolu_1");
        assert_eq!(
            run(&sub, Until::Done, vec![p]).unwrap(),
            (watch::EXIT_NOT_FOUND, None)
        );
        // Two live sessions match the prefix.
        let p = poll(vec![cc(LEAD, Working), cc(MATE, Working)], &[]);
        assert_eq!(
            run("00000000-0000-4000", Until::Done, vec![p]).unwrap(),
            (watch::EXIT_NOT_FOUND, None)
        );

        let (tx, rx) = mpsc::channel::<Poll<TreePoll>>();
        let p = poll(vec![cc(LEAD, Working)], &[]);
        tx.send(Poll::Live(p.snapshots(), p)).unwrap();
        let (code, line) = wait_children_loop(LEAD, Until::Done, Some(1), rx).unwrap();
        assert_eq!((code, line), (watch::EXIT_TIMEOUT, None));
    }

    #[test]
    fn tree_and_wait_children_parse() {
        use clap::Parser;
        let cli = super::super::Cli::try_parse_from([
            "c9watch",
            "tree",
            "--compact",
            "--provider",
            "codex",
        ])
        .unwrap();
        let super::super::Commands::Tree { compact, detect } = cli.command else {
            panic!("not a tree command");
        };
        assert!(compact);
        assert_eq!(detect.providers, [SessionProvider::Codex]);
        assert!(super::super::is_cli_invocation("tree"));
        // `tree` takes no session.
        assert!(super::super::Cli::try_parse_from(["c9watch", "tree", "abc"]).is_err());

        let args = ["c9watch", "wait", "abc", "--children", "--until", "done"];
        let cli = super::super::Cli::try_parse_from(args).unwrap();
        assert!(matches!(
            cli.command,
            super::super::Commands::Wait {
                children: true,
                until: Until::Done,
                ..
            }
        ));
        let plain = ["c9watch", "wait", "abc", "--until", "done"];
        let cli = super::super::Cli::try_parse_from(plain).unwrap();
        assert!(matches!(
            cli.command,
            super::super::Commands::Wait {
                children: false,
                ..
            }
        ));
    }

    #[test]
    fn children_takes_only_done_and_ended() {
        for until in [Until::NeedsInput, Until::AnyChange] {
            assert_eq!(
                cmd_wait_children("x", until, Some(0), 1, &DetectArgs::default()),
                Err(CHILDREN_UNTIL.to_string())
            );
        }
    }

    /// The members `wait --children` follows are the subtree `tree` prints
    /// for the same session (the synthetic data of `session::tree`).
    #[test]
    fn members_are_the_subtree_tree_prints() {
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/synthetic-tree/input.json"),
        )
        .unwrap();
        let input: serde_json::Value = serde_json::from_str(&text).unwrap();
        let sessions: Vec<TreeSession> = serde_json::from_value(input["sessions"].clone()).unwrap();
        let subagents: SubagentsByParent =
            serde_json::from_value(input["subagents"].clone()).unwrap();
        let tree = crate::session::tree::build_tree(&sessions, &subagents);
        let p = TreePoll {
            sessions,
            subagents,
        };
        for root in &tree {
            let mut want = BTreeSet::new();
            fn walk(n: &crate::session::tree::TreeNode, out: &mut BTreeSet<String>) {
                out.insert(n.key.clone());
                n.children.iter().for_each(|c| walk(c, out));
            }
            walk(root, &mut want);
            let mut w = TreeWait::new(root.key.clone());
            w.step(Until::Done, &p);
            let got: BTreeSet<String> = w.members.keys().cloned().collect();
            assert_eq!(got, want, "{}", root.key);
        }
    }
}
