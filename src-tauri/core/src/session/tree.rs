//! Parent/child relations between live sessions (`c9watch tree`, roadmap M12).
//!
//! One tree from the links the providers record. Which field links which
//! kind of session (see also `docs/cli.md`, "tree"):
//!
//! | Child | Field on the child | Parent |
//! |---|---|---|
//! | Claude Code subagent (Agent/Task tool call) | none: the call is in the parent's transcript (`session::subagents`) | the Claude Code session whose transcript holds the call |
//! | Claude Code agent-team teammate | `teammate.leadSessionId` | `claudeCode:<leadSessionId>` |
//! | Codex spawned thread | `parentThreadId`, then `rootSessionId` (`agentKind: subagent`) | `codex:<id>` |
//! | Cursor subagent chat | `parentThreadId` (`agentKind: subagent`) | `cursor:<id>` |
//! | OpenCode child session | `parentThreadId` (`agentKind: subagent`) | `opencode:<id>` |
//! | Session whose process another session's command started (`claude -p`, Agent SDK, Claude Code run by Codex) | `launchedBy` (`session::launched_by`) | `<provider>:<id>` of that session, any provider |
//!
//! Not linkable, so never a child: Pi sessions; a session started by a
//! program that is not a detected agent session; a Codex thread started by
//! Claude Code (`surface: integration`): it has no process of its own that
//! c9watch reads (`launchedBy` is only read for sessions with a pid).
//! `launchedBy` is tried after every other link.
//! Codex internal threads (guardian, review) are not detected, and are left
//! out here when present.
//!
//! [`build_tree`] is the one place that decides the relations. The Monitor's
//! tree view (`src/lib/session-tree.ts`) follows the same rules; the test
//! `scripts/test-session-tree.mjs` runs it on the same synthetic input as
//! [`tests::synthetic_tree_matches_the_golden`] and on the hand-written cases
//! of `tests/fixtures/synthetic-tree/cases.json`, which
//! [`tests::shared_cases_give_the_expected_trees`] runs here.

use crate::session::source::{AgentKind, SessionIdentity, SessionProvider};
use crate::session::subagents::SubagentInfo;
use crate::session::teammates::TeammateLink;
use crate::session::SessionStatus;
use serde::Deserialize;
use std::collections::{HashMap, HashSet};

/// What the tree needs of one live session. Deserializes from a session as
/// `c9watch list` prints it.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TreeSession {
    pub id: String,
    #[serde(default)]
    pub provider: SessionProvider,
    pub status: SessionStatus,
    #[serde(default)]
    pub agent_kind: AgentKind,
    #[serde(default)]
    pub parent_thread_id: Option<String>,
    #[serde(default)]
    pub root_session_id: Option<String>,
    #[serde(default)]
    pub teammate: Option<TeammateLink>,
    #[serde(default)]
    pub launched_by: Option<crate::session::launched_by::LaunchedBy>,
    /// Sessions it started that are no longer live (`derived-from`).
    #[serde(default)]
    pub ended_launches: Vec<crate::session::derived_from::EndedLaunch>,
    /// `uncertain` when c9watch cannot tell the status (roadmap M2).
    #[serde(default)]
    pub status_certainty: Option<crate::session::StatusCertainty>,
}

impl TreeSession {
    pub fn from_session(s: &crate::session::Session) -> Self {
        Self {
            id: s.id.clone(),
            provider: s.provider,
            status: s.status.clone(),
            agent_kind: s.agent_kind,
            parent_thread_id: s.parent_thread_id.clone(),
            root_session_id: s.root_session_id.clone(),
            teammate: s.teammate.clone(),
            launched_by: s.launched_by.clone(),
            ended_launches: s.ended_launches.clone(),
            status_certainty: s.status_certainty,
        }
    }

    /// c9watch cannot tell this session's status (roadmap M2).
    pub fn is_uncertain(&self) -> bool {
        self.status_certainty == Some(crate::session::StatusCertainty::Uncertain)
    }

    /// `provider:id`, as `list` prints `sessionKey`.
    pub fn key(&self) -> String {
        SessionIdentity::new(self.provider, self.id.clone()).key()
    }
}

/// How a child is attached to its parent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Relation {
    /// A Claude Code Agent/Task tool call. Not a session of its own.
    Subagent,
    /// An agent-team teammate of a lead session.
    Teammate,
    /// A child session a provider records with its parent's id (Codex
    /// spawned thread, Cursor subagent chat, OpenCode child session).
    Thread,
    /// A session whose process a command of another session started
    /// (`claude -p`, an Agent SDK program, Claude Code run by Codex). The
    /// parent may be of another provider.
    Launched,
}

impl Relation {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Subagent => "subagent",
            Self::Teammate => "teammate",
            Self::Thread => "thread",
            Self::Launched => "launched",
        }
    }
}

/// The recorded field a link comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Via {
    /// The tool call in the parent's transcript.
    ParentTranscript,
    TeammateLeadSessionId,
    ParentThreadId,
    RootSessionId,
    /// The variable the launcher set on the process (`session::launched_by`).
    LaunchedBy,
    /// The child's `derived-from` record (`session::derived_from`), for a
    /// child that is no longer live.
    DerivedFrom,
}

impl Via {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ParentTranscript => "parentTranscript",
            Self::TeammateLeadSessionId => "teammate.leadSessionId",
            Self::ParentThreadId => "parentThreadId",
            Self::RootSessionId => "rootSessionId",
            Self::LaunchedBy => "launchedBy",
            Self::DerivedFrom => "derivedFrom",
        }
    }
}

/// The parents a session records, best first: `(relation, field, parent key)`.
/// Never the session itself (a Codex root names itself as its root).
pub(crate) fn recorded_parents(s: &TreeSession) -> Vec<(Relation, Via, String)> {
    let own = s.key();
    let key = |id: &str| SessionIdentity::new(s.provider, id.to_string()).key();
    let mut out = Vec::new();
    if let Some(link) = &s.teammate {
        out.push((
            Relation::Teammate,
            Via::TeammateLeadSessionId,
            key(&link.lead_session_id),
        ));
    }
    if s.agent_kind == AgentKind::Subagent {
        if let Some(parent) = &s.parent_thread_id {
            out.push((Relation::Thread, Via::ParentThreadId, key(parent)));
        }
        if let Some(root) = &s.root_session_id {
            out.push((Relation::Thread, Via::RootSessionId, key(root)));
        }
    }
    if let Some(launcher) = &s.launched_by {
        out.push((Relation::Launched, Via::LaunchedBy, launcher.key()));
    }
    out.retain(|(_, _, parent)| *parent != own && !parent.ends_with(':'));
    out
}

/// What a node stands for: an index into the sessions given to
/// [`build_tree`], a subagent `(index of its parent session, index in
/// that parent's subagent list)`, or a session the parent started that is
/// no longer live `(index of the parent, index in its ended_launches)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NodeItem {
    Session(usize),
    Subagent(usize, usize),
    Ended(usize, usize),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreeNode {
    /// The session key, or `<parent session key>#<tool use id>` for a
    /// Claude Code subagent.
    pub key: String,
    pub item: NodeItem,
    /// How this node hangs under its parent; `None` for a root.
    pub link: Option<(Relation, Via)>,
    /// For a root: the parent key it records when that parent is not live.
    pub missing_parent: Option<String>,
    /// The `launched` link was matched by command, not recorded
    /// (`launchedBy.inferred`).
    pub inferred: bool,
    pub children: Vec<TreeNode>,
}

impl Drop for TreeNode {
    /// Without recursion, so a deep chain does not overflow the stack.
    fn drop(&mut self) {
        let mut stack = std::mem::take(&mut self.children);
        while let Some(mut node) = stack.pop() {
            stack.append(&mut node.children);
        }
    }
}

/// Claude Code subagents by parent session key (`claudeCode:<id>`), as
/// `session::all_subagents_by_session` returns them.
pub type SubagentsByParent = HashMap<String, Vec<SubagentInfo>>;

/// A subagent call still `running` (no result) that the parent's transcript
/// has moved past: a turn boundary follows the call
/// ([`SubagentInfo::turn_ended_after`]). `tree` prints it with `stale: true`;
/// `wait --children` does not wait for it. A call that is really running
/// keeps its parent's turn open, so no boundary follows it.
pub fn is_stale(sa: &SubagentInfo) -> bool {
    sa.status == crate::session::subagents::SubagentStatus::Running && sa.turn_ended_after
}

/// The tree of `sessions`.
///
/// - A session hangs under the first parent it records that is live (see
///   [`recorded_parents`]). With none live it is a root, and
///   `missing_parent` names the first parent it records.
/// - Codex internal threads are left out. A second session with the same
///   key is left out.
/// - A cycle is cut at the session with the smallest key in it, which then
///   becomes a root.
/// - Claude Code sessions a live Claude Code session started that are no
///   longer live (`ended_launches`) hang under it after its child sessions,
///   newest first, unless a live session has the same key.
/// - Claude Code subagents hang under their parent session when it is live,
///   after those, in transcript order; others are left out.
/// - Roots and child sessions are sorted by key (byte order).
pub fn build_tree(sessions: &[TreeSession], subagents: &SubagentsByParent) -> Vec<TreeNode> {
    let mut index: HashMap<String, usize> = HashMap::new();
    let mut keys: Vec<(String, usize)> = Vec::new();
    for (i, s) in sessions.iter().enumerate() {
        if s.agent_kind == AgentKind::Internal {
            continue;
        }
        let key = s.key();
        if index.contains_key(&key) {
            continue;
        }
        index.insert(key.clone(), i);
        keys.push((key, i));
    }
    keys.sort();

    let mut parent: HashMap<usize, (usize, Relation, Via)> = HashMap::new();
    let mut missing: HashMap<usize, String> = HashMap::new();
    for (_, i) in &keys {
        let recorded = recorded_parents(&sessions[*i]);
        match recorded
            .iter()
            .find_map(|(rel, via, p)| index.get(p).map(|&pi| (pi, *rel, *via)))
        {
            Some(link) => {
                parent.insert(*i, link);
            }
            None => {
                if let Some((_, _, p)) = recorded.first() {
                    missing.insert(*i, p.clone());
                }
            }
        }
    }

    // Cut cycles, smallest key first.
    for (_, start) in &keys {
        let mut seen = HashSet::new();
        let mut cur = parent.get(start).map(|l| l.0);
        while let Some(p) = cur {
            if p == *start {
                parent.remove(start);
                break;
            }
            if !seen.insert(p) {
                break;
            }
            cur = parent.get(&p).map(|l| l.0);
        }
    }

    let mut children: HashMap<usize, Vec<usize>> = HashMap::new();
    for (_, i) in &keys {
        if let Some((p, _, _)) = parent.get(i) {
            children.entry(*p).or_default().push(*i);
        }
    }

    // Built without recursion, children before their parent: a depth-first
    // order from the roots, read backwards.
    let key_of: HashMap<usize, String> = keys.iter().map(|(k, i)| (*i, k.clone())).collect();
    let roots: Vec<usize> = keys
        .iter()
        .filter(|(_, i)| !parent.contains_key(i))
        .map(|(_, i)| *i)
        .collect();
    let mut order = Vec::new();
    let mut stack = roots.clone();
    while let Some(i) = stack.pop() {
        order.push(i);
        if let Some(c) = children.get(&i) {
            stack.extend(c.iter().copied());
        }
    }
    let mut built: HashMap<usize, TreeNode> = HashMap::new();
    for &i in order.iter().rev() {
        let key = key_of[&i].clone();
        let mut kids: Vec<TreeNode> = children
            .get(&i)
            .map(|c| {
                c.iter()
                    .map(|c| built.remove(c).expect("a child is built first"))
                    .collect()
            })
            .unwrap_or_default();
        // Subagent calls hang only under a provider that has them (Claude
        // Code's Agent calls), whatever `subagents` holds.
        let calls = crate::session::adapters::registry()
            .find(sessions[i].provider)
            .is_some_and(|a| a.capabilities().subagent_calls);
        if sessions[i].provider == SessionProvider::ClaudeCode {
            for (j, ended) in sessions[i].ended_launches.iter().enumerate() {
                let ended_key =
                    SessionIdentity::new(SessionProvider::ClaudeCode, ended.id.clone()).key();
                if index.contains_key(&ended_key) {
                    continue;
                }
                kids.push(TreeNode {
                    key: ended_key,
                    item: NodeItem::Ended(i, j),
                    link: Some((Relation::Launched, Via::DerivedFrom)),
                    missing_parent: None,
                    inferred: false,
                    children: Vec::new(),
                });
            }
        }
        if let Some(list) = subagents.get(&key).filter(|_| calls) {
            // `<parent key>#<tool use id>`: a label, not parsed back
            // (`#` may also be in the id). It could only equal a session
            // key if a session id held `#`; no id in the corpus of any
            // provider does (Claude Code and Codex write UUIDs).
            kids.extend(list.iter().enumerate().map(|(j, sa)| TreeNode {
                key: format!("{key}#{}", sa.id),
                item: NodeItem::Subagent(i, j),
                link: Some((Relation::Subagent, Via::ParentTranscript)),
                missing_parent: None,
                inferred: false,
                children: Vec::new(),
            }));
        }
        let link = parent.get(&i).map(|(_, rel, via)| (*rel, *via));
        let inferred = matches!(link, Some((_, Via::LaunchedBy)))
            && sessions[i].launched_by.as_ref().is_some_and(|l| l.inferred);
        let node = TreeNode {
            key,
            item: NodeItem::Session(i),
            link,
            inferred,
            missing_parent: if parent.contains_key(&i) {
                None
            } else {
                missing.get(&i).cloned()
            },
            children: kids,
        };
        built.insert(i, node);
    }
    roots
        .iter()
        .map(|i| built.remove(i).expect("a root is built"))
        .collect()
}

/// The `c9watch tree` object. `payloads[i]` is the session object printed
/// for `sessions[i]` (`list`'s full or compact form). With `compact`,
/// subagent descriptions are left out. `diagnostics` is printed as `list`
/// prints it.
///
/// Depth limit: [`build_tree`], this function and dropping a [`TreeNode`]
/// do not recurse (tested at 3,000 levels in a test thread's 2 MiB stack).
/// Printing and dropping the nested JSON value recurse once per level
/// inside serde_json (tested at 500 levels in that stack; the CLI runs on
/// the main thread, with a larger stack). Real trees are a few levels deep.
pub fn tree_json(
    sessions: &[TreeSession],
    payloads: &[serde_json::Value],
    subagents: &SubagentsByParent,
    diagnostics: &crate::session::source::DetectionDiagnostics,
    compact: bool,
) -> serde_json::Value {
    let roots = build_tree(sessions, subagents);

    /// The fields of one node, without `children`.
    fn fields(
        n: &TreeNode,
        sessions: &[TreeSession],
        payloads: &[serde_json::Value],
        subagents: &SubagentsByParent,
        compact: bool,
        counts: &mut (usize, usize, usize),
    ) -> serde_json::Map<String, serde_json::Value> {
        let mut obj = serde_json::Map::new();
        obj.insert("key".into(), n.key.clone().into());
        match n.item {
            NodeItem::Session(i) => {
                counts.0 += 1;
                let s = &sessions[i];
                obj.insert("type".into(), "session".into());
                obj.insert("provider".into(), serde_json::json!(s.provider));
                obj.insert("id".into(), s.id.clone().into());
                obj.insert("status".into(), serde_json::json!(s.status));
            }
            NodeItem::Subagent(i, j) => {
                counts.1 += 1;
                let s = &sessions[i];
                let sa = &subagents[&s.key()][j];
                obj.insert("type".into(), "subagent".into());
                obj.insert("provider".into(), serde_json::json!(s.provider));
                obj.insert("id".into(), sa.id.clone().into());
                obj.insert("subagentStatus".into(), serde_json::json!(sa.status));
                if is_stale(sa) {
                    obj.insert("stale".into(), true.into());
                }
            }
            NodeItem::Ended(i, j) => {
                counts.2 += 1;
                let e = &sessions[i].ended_launches[j];
                obj.insert("type".into(), "ended".into());
                obj.insert(
                    "provider".into(),
                    serde_json::json!(SessionProvider::ClaudeCode),
                );
                obj.insert("id".into(), e.id.clone().into());
            }
        }
        if let Some((rel, via)) = n.link {
            obj.insert("relation".into(), rel.as_str().into());
            obj.insert("via".into(), via.as_str().into());
            if n.inferred {
                obj.insert("inferred".into(), true.into());
            }
        }
        if let Some(p) = &n.missing_parent {
            obj.insert("missingParent".into(), p.clone().into());
        }
        match n.item {
            NodeItem::Session(i) => {
                if let Some(payload) = payloads.get(i) {
                    obj.insert("session".into(), payload.clone());
                }
            }
            NodeItem::Subagent(i, j) => {
                let sa = &subagents[&sessions[i].key()][j];
                obj.insert("agentType".into(), sa.agent_type.clone().into());
                if !compact && !sa.description.is_empty() {
                    obj.insert("description".into(), sa.description.clone().into());
                }
                obj.insert("startedAt".into(), sa.started_at.clone().into());
                if let Some(done) = &sa.completed_at {
                    obj.insert("completedAt".into(), done.clone().into());
                }
            }
            NodeItem::Ended(i, j) => {
                let e = &sessions[i].ended_launches[j];
                if !compact && !e.title.is_empty() {
                    obj.insert("title".into(), e.title.clone().into());
                }
                if !e.project_path.is_empty() {
                    obj.insert("projectPath".into(), e.project_path.clone().into());
                }
                obj.insert("startedAt".into(), e.started_at.clone().into());
                obj.insert("endedAt".into(), e.ended_at.clone().into());
            }
        }
        obj
    }

    // Without recursion: a node is printed when all its children are, from
    // the values the children left on `done`.
    enum Step<'a> {
        Enter(&'a TreeNode),
        Exit(&'a TreeNode),
    }
    let mut counts = (0, 0, 0);
    let mut steps: Vec<Step> = roots.iter().rev().map(Step::Enter).collect();
    let mut done: Vec<serde_json::Value> = Vec::new();
    while let Some(step) = steps.pop() {
        match step {
            Step::Enter(n) => {
                steps.push(Step::Exit(n));
                steps.extend(n.children.iter().rev().map(Step::Enter));
            }
            Step::Exit(n) => {
                let mut obj = fields(n, sessions, payloads, subagents, compact, &mut counts);
                let children = done.split_off(done.len() - n.children.len());
                obj.insert("children".into(), children.into());
                done.push(serde_json::Value::Object(obj));
            }
        }
    }
    let roots = done;
    serde_json::json!({
        "roots": roots,
        "sessions": counts.0,
        "subagents": counts.1,
        "ended": counts.2,
        "diagnostics": diagnostics,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::SubagentStatus;
    use std::path::{Path, PathBuf};

    fn s(provider: SessionProvider, id: &str, status: SessionStatus) -> TreeSession {
        TreeSession {
            id: id.into(),
            provider,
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

    fn child(mut t: TreeSession, parent: Option<&str>, root: Option<&str>) -> TreeSession {
        t.agent_kind = AgentKind::Subagent;
        t.parent_thread_id = parent.map(str::to_string);
        t.root_session_id = root.map(str::to_string);
        t
    }

    /// `(key, relation, children)` of every node, for short assertions.
    fn shape(nodes: &[TreeNode]) -> Vec<(String, Option<&'static str>, usize)> {
        let mut out = Vec::new();
        fn walk(n: &TreeNode, out: &mut Vec<(String, Option<&'static str>, usize)>) {
            out.push((
                n.key.clone(),
                n.link.map(|l| l.0.as_str()),
                n.children.len(),
            ));
            for c in &n.children {
                walk(c, out);
            }
        }
        for n in nodes {
            walk(n, &mut out);
        }
        out
    }

    use SessionProvider::{ClaudeCode, Codex, Cursor, Pi};
    use SessionStatus::*;

    #[test]
    fn codex_child_uses_the_root_when_its_parent_is_gone() {
        let sessions = vec![
            s(Codex, "root", WaitingForInput),
            child(s(Codex, "grandchild", Working), Some("gone"), Some("root")),
        ];
        let tree = build_tree(&sessions, &HashMap::new());
        assert_eq!(tree.len(), 1);
        assert_eq!(
            tree[0].children[0].link,
            Some((Relation::Thread, Via::RootSessionId))
        );
    }

    #[test]
    fn an_orphan_is_a_root_that_names_its_missing_parent() {
        let mut mate = s(ClaudeCode, "mate", Working);
        mate.teammate = Some(TeammateLink {
            agent_name: "a".into(),
            team_name: "session-lead".into(),
            lead_session_id: "lead".into(),
            agent_type: None,
        });
        let tree = build_tree(&[mate], &HashMap::new());
        assert_eq!(tree[0].missing_parent.as_deref(), Some("claudeCode:lead"));
        assert_eq!(tree[0].link, None);
    }

    #[test]
    fn links_never_cross_providers() {
        let sessions = vec![
            s(ClaudeCode, "p", Working),
            child(s(Codex, "c", Working), Some("p"), None),
        ];
        let tree = build_tree(&sessions, &HashMap::new());
        assert_eq!(tree.len(), 2);
        assert_eq!(tree[1].missing_parent.as_deref(), Some("codex:p"));
    }

    #[test]
    fn a_root_naming_itself_is_not_its_own_child() {
        // The Codex parser fills rootSessionId with the thread's own id.
        let mut root = s(Codex, "r", Working);
        root.root_session_id = Some("r".into());
        let tree = build_tree(&[child(root, None, Some("r"))], &HashMap::new());
        assert_eq!(tree.len(), 1);
        assert_eq!(tree[0].missing_parent, None);
    }

    #[test]
    fn a_cycle_is_cut_at_its_smallest_key() {
        let sessions = vec![
            child(s(Cursor, "b", Working), Some("a"), None),
            child(s(Cursor, "a", Working), Some("b"), None),
        ];
        let tree = build_tree(&sessions, &HashMap::new());
        assert_eq!(
            shape(&tree),
            vec![
                ("cursor:a".to_string(), None, 1),
                ("cursor:b".to_string(), Some("thread"), 0)
            ]
        );
    }

    #[test]
    fn internal_threads_and_duplicate_keys_are_left_out() {
        let mut internal = s(Codex, "guardian", Working);
        internal.agent_kind = AgentKind::Internal;
        let sessions = vec![s(Pi, "x", Working), s(Pi, "x", WaitingForInput), internal];
        let tree = build_tree(&sessions, &HashMap::new());
        assert_eq!(shape(&tree), vec![("pi:x".to_string(), None, 0)]);
        assert_eq!(tree[0].item, NodeItem::Session(0));
    }

    #[test]
    fn subagents_of_a_session_that_is_not_live_are_left_out() {
        let mut subs = HashMap::new();
        subs.insert(
            "claudeCode:gone".to_string(),
            vec![SubagentInfo {
                id: "toolu_1".into(),
                agent_type: "Explore".into(),
                description: String::new(),
                started_at: "2026-01-01T00:00:00Z".into(),
                completed_at: None,
                parent_session_id: "gone".into(),
                status: SubagentStatus::Running,
                turn_ended_after: false,
            }],
        );
        let tree = build_tree(&[s(ClaudeCode, "live", Working)], &subs);
        assert_eq!(shape(&tree), vec![("claudeCode:live".to_string(), None, 0)]);
    }

    // ── The synthetic fixed data shared with the Monitor ────────────────

    pub(crate) fn synthetic_dir() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/synthetic-tree")
    }

    /// The synthetic input: `sessions` as `list --compact` prints them and
    /// `subagents` as `all_subagents_by_session` returns them.
    pub(crate) fn synthetic_input() -> (Vec<TreeSession>, Vec<serde_json::Value>, SubagentsByParent)
    {
        let text = std::fs::read_to_string(synthetic_dir().join("input.json")).unwrap();
        let input: serde_json::Value = serde_json::from_str(&text).unwrap();
        let payloads = input["sessions"].as_array().unwrap().clone();
        let sessions = payloads
            .iter()
            .map(|p| serde_json::from_value(p.clone()).unwrap())
            .collect();
        let subagents = serde_json::from_value(input["subagents"].clone()).unwrap();
        (sessions, payloads, subagents)
    }

    /// The roadmap's fixed data (one Claude Code subagent, one teammate, one
    /// Codex thread, plus the fallbacks) gives `cli-golden/tree.json`, byte
    /// for byte, with `schema` added as `c9watch tree` prints it.
    /// `UPDATE_GOLDEN=1` rewrites it.
    #[cfg(feature = "cli")]
    #[test]
    fn synthetic_tree_matches_the_golden() {
        let (sessions, payloads, subagents) = synthetic_input();
        let none = Default::default();
        let got = tree_json(&sessions, &payloads, &subagents, &none, true);
        let text =
            serde_json::to_string_pretty(&crate::cli::contract::versioned(&got)).unwrap() + "\n";
        let path =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/cli-golden/tree.json");
        if std::env::var_os("UPDATE_GOLDEN").is_some() {
            std::fs::write(&path, &text).unwrap();
        }
        let want = std::fs::read_to_string(&path).expect("tree.json; run with UPDATE_GOLDEN=1");
        assert_eq!(text, want);

        // The three kinds the roadmap names are all there, under their parents.
        let tree = build_tree(&sessions, &subagents);
        let all = shape(&tree);
        for relation in ["subagent", "teammate", "thread"] {
            assert!(
                all.iter().any(|(_, r, _)| *r == Some(relation)),
                "no {relation} in {all:?}"
            );
        }
        // Without --compact, subagent descriptions are printed.
        let full = tree_json(&sessions, &payloads, &subagents, &none, false).to_string();
        assert!(full.contains("\"description\""));
        assert!(!text.contains("\"description\""));
        // A running call the parent moved past is marked; the others not.
        assert_eq!(text.matches("\"stale\": true").count(), 1);
    }

    /// `(key, type, relation, via, missingParent, children)` of a node, the
    /// shape the shared cases and `scripts/test-session-tree.mjs` compare.
    fn relations(n: &TreeNode) -> serde_json::Value {
        let mut obj = serde_json::Map::new();
        obj.insert("key".into(), n.key.clone().into());
        let kind = match n.item {
            NodeItem::Session(_) => "session",
            NodeItem::Subagent(..) => "subagent",
            NodeItem::Ended(..) => "ended",
        };
        obj.insert("type".into(), kind.into());
        if let Some((rel, via)) = n.link {
            obj.insert("relation".into(), rel.as_str().into());
            obj.insert("via".into(), via.as_str().into());
        }
        if n.inferred {
            obj.insert("inferred".into(), true.into());
        }
        if let Some(p) = &n.missing_parent {
            obj.insert("missingParent".into(), p.clone().into());
        }
        let children: Vec<_> = n.children.iter().map(relations).collect();
        obj.insert("children".into(), children.into());
        serde_json::Value::Object(obj)
    }

    /// The cases in `synthetic-tree/cases.json`, each with its expected tree
    /// written by hand. `scripts/test-session-tree.mjs` runs the same file
    /// against the Monitor's copy of the rules.
    #[test]
    fn shared_cases_give_the_expected_trees() {
        let text = std::fs::read_to_string(synthetic_dir().join("cases.json")).unwrap();
        let file: serde_json::Value = serde_json::from_str(&text).unwrap();
        let cases = file["cases"].as_array().unwrap();
        assert!(cases.len() >= 17);
        for case in cases {
            let name = case["name"].as_str().unwrap();
            let sessions: Vec<TreeSession> =
                serde_json::from_value(case["sessions"].clone()).expect(name);
            let subagents: SubagentsByParent =
                serde_json::from_value(case["subagents"].clone()).expect(name);
            let got: Vec<_> = build_tree(&sessions, &subagents)
                .iter()
                .map(relations)
                .collect();
            assert_eq!(serde_json::Value::from(got), case["roots"], "case: {name}");
        }
    }

    /// A chain `n` sessions deep, children listed first.
    fn chain(n: usize) -> Vec<TreeSession> {
        let mut sessions = vec![s(Codex, "n0000", Working)];
        for i in 1..n {
            let id = format!("n{i:04}");
            let parent = format!("n{:04}", i - 1);
            sessions.push(child(s(Codex, &id, Working), Some(&parent), None));
        }
        sessions.reverse();
        sessions
    }

    /// Building, walking and dropping the tree do not recurse, so a deep
    /// chain fits a test thread's small stack. Printing it goes through
    /// serde_json, which recurses once per level: covered at a lower depth.
    #[test]
    fn a_deep_chain_is_built_and_printed() {
        let sessions = chain(3000);
        let tree = build_tree(&sessions, &HashMap::new());
        assert_eq!(tree.len(), 1);
        let mut depth = 0;
        let mut n = &tree[0];
        while let Some(c) = n.children.first() {
            depth += 1;
            n = c;
        }
        assert_eq!((depth, n.key.as_str()), (2999, "codex:n2999"));
        drop(tree);

        let sessions = chain(DEPTH_PRINTED);
        let json = tree_json(&sessions, &[], &HashMap::new(), &Default::default(), true);
        assert_eq!(json["sessions"], DEPTH_PRINTED);
        assert!(serde_json::to_string(&json).is_ok());
    }

    const DEPTH_PRINTED: usize = 500;

    /// A running call is `stale` only when a turn boundary follows it; a
    /// completed one never is.
    #[test]
    fn stale_marks_only_running_calls_the_parent_moved_past() {
        let sa = |status, turn_ended_after| SubagentInfo {
            id: "t".into(),
            agent_type: "Explore".into(),
            description: String::new(),
            started_at: "2026-01-01T00:00:00Z".into(),
            completed_at: None,
            parent_session_id: "p".into(),
            status,
            turn_ended_after,
        };
        assert!(is_stale(&sa(SubagentStatus::Running, true)));
        assert!(!is_stale(&sa(SubagentStatus::Running, false)));
        assert!(!is_stale(&sa(SubagentStatus::Completed, true)));
    }
}
