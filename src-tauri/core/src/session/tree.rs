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
//!
//! Not linkable, so never a child: Pi sessions; a Claude Code session
//! started by another program (Agent SDK, `claude -p`), which records no
//! parent; a Codex thread started by Claude Code (`surface: integration`),
//! which does not name the Claude Code session; any link across providers.
//! Codex internal threads (guardian, review) are not detected, and are left
//! out here when present.
//!
//! [`build_tree`] is the one place that decides the relations. The Monitor's
//! tree view (`src/lib/session-tree.ts`) follows the same rules; the test
//! `scripts/test-session-tree.mjs` runs it on the same synthetic input as
//! [`tests::synthetic_tree_matches_the_golden`] and compares the two trees.

use crate::session::source::{AgentKind, SessionIdentity, SessionProvider};
use crate::session::subagents::SubagentInfo;
use crate::session::teammates::TeammateLink;
use crate::session::SessionStatus;
use serde::Deserialize;
use std::collections::{HashMap, HashSet};

/// Version of the `c9watch tree` output. New fields can be added without a
/// new number.
pub const TREE_SCHEMA: u32 = 1;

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
        }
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
}

impl Relation {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Subagent => "subagent",
            Self::Teammate => "teammate",
            Self::Thread => "thread",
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
}

impl Via {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ParentTranscript => "parentTranscript",
            Self::TeammateLeadSessionId => "teammate.leadSessionId",
            Self::ParentThreadId => "parentThreadId",
            Self::RootSessionId => "rootSessionId",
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
    out.retain(|(_, _, parent)| *parent != own && !parent.ends_with(':'));
    out
}

/// What a node stands for: an index into the sessions given to
/// [`build_tree`], or a subagent `(index of its parent session, index in
/// that parent's subagent list)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NodeItem {
    Session(usize),
    Subagent(usize, usize),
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
    pub children: Vec<TreeNode>,
}

/// Claude Code subagents by parent session key (`claudeCode:<id>`), as
/// `session::all_subagents_by_session` returns them.
pub type SubagentsByParent = HashMap<String, Vec<SubagentInfo>>;

/// The tree of `sessions`.
///
/// - A session hangs under the first parent it records that is live (see
///   [`recorded_parents`]). With none live it is a root, and
///   `missing_parent` names the first parent it records.
/// - Codex internal threads are left out. A second session with the same
///   key is left out.
/// - A cycle is cut at the session with the smallest key in it, which then
///   becomes a root.
/// - Claude Code subagents hang under their parent session when it is live,
///   after its child sessions, in transcript order; others are left out.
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

    fn node(
        i: usize,
        sessions: &[TreeSession],
        keys: &HashMap<usize, String>,
        parent: &HashMap<usize, (usize, Relation, Via)>,
        missing: &HashMap<usize, String>,
        children: &HashMap<usize, Vec<usize>>,
        subagents: &SubagentsByParent,
    ) -> TreeNode {
        let key = keys[&i].clone();
        let mut kids: Vec<TreeNode> = children
            .get(&i)
            .map(|c| {
                c.iter()
                    .map(|&c| node(c, sessions, keys, parent, missing, children, subagents))
                    .collect()
            })
            .unwrap_or_default();
        if sessions[i].provider == SessionProvider::ClaudeCode {
            if let Some(list) = subagents.get(&key) {
                kids.extend(list.iter().enumerate().map(|(j, sa)| TreeNode {
                    key: format!("{key}#{}", sa.id),
                    item: NodeItem::Subagent(i, j),
                    link: Some((Relation::Subagent, Via::ParentTranscript)),
                    missing_parent: None,
                    children: Vec::new(),
                }));
            }
        }
        TreeNode {
            key,
            item: NodeItem::Session(i),
            link: parent.get(&i).map(|(_, rel, via)| (*rel, *via)),
            missing_parent: if parent.contains_key(&i) {
                None
            } else {
                missing.get(&i).cloned()
            },
            children: kids,
        }
    }

    let key_of: HashMap<usize, String> = keys.iter().map(|(k, i)| (*i, k.clone())).collect();
    keys.iter()
        .filter(|(_, i)| !parent.contains_key(i))
        .map(|(_, i)| {
            node(
                *i, sessions, &key_of, &parent, &missing, &children, subagents,
            )
        })
        .collect()
}

/// The `c9watch tree` object. `payloads[i]` is the session object printed
/// for `sessions[i]` (`list`'s full or compact form). With `compact`,
/// subagent descriptions are left out.
pub fn tree_json(
    sessions: &[TreeSession],
    payloads: &[serde_json::Value],
    subagents: &SubagentsByParent,
    compact: bool,
) -> serde_json::Value {
    let roots = build_tree(sessions, subagents);

    fn render(
        n: &TreeNode,
        sessions: &[TreeSession],
        payloads: &[serde_json::Value],
        subagents: &SubagentsByParent,
        compact: bool,
        counts: &mut (usize, usize),
    ) -> serde_json::Value {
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
            }
        }
        if let Some((rel, via)) = n.link {
            obj.insert("relation".into(), rel.as_str().into());
            obj.insert("via".into(), via.as_str().into());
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
        }
        let children: Vec<serde_json::Value> = n
            .children
            .iter()
            .map(|c| render(c, sessions, payloads, subagents, compact, counts))
            .collect();
        obj.insert("children".into(), children.into());
        serde_json::Value::Object(obj)
    }

    let mut counts = (0, 0);
    let roots: Vec<serde_json::Value> = roots
        .iter()
        .map(|n| render(n, sessions, payloads, subagents, compact, &mut counts))
        .collect();
    serde_json::json!({
        "schema": TREE_SCHEMA,
        "roots": roots,
        "sessions": counts.0,
        "subagents": counts.1,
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
    /// for byte. `UPDATE_GOLDEN=1` rewrites it.
    #[test]
    fn synthetic_tree_matches_the_golden() {
        let (sessions, payloads, subagents) = synthetic_input();
        let got = tree_json(&sessions, &payloads, &subagents, true);
        let text = serde_json::to_string_pretty(&got).unwrap() + "\n";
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
        let full = tree_json(&sessions, &payloads, &subagents, false).to_string();
        assert!(full.contains("\"description\""));
        assert!(!text.contains("\"description\""));
    }
}
