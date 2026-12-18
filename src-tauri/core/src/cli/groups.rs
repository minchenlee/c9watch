//! `c9watch list --group project|tree` and `c9watch review <session> --tree`:
//! sessions grouped the way the app groups them.
//!
//! A project is a git repository (its main checkout), whatever worktree a
//! session runs in; a folder outside any repository is its own project. A
//! tree is a session and the sessions it launched, messaged or spawned
//! (threads, teammates), from what detection sees now and the relations
//! the local index kept.

use crate::session::enrichment::Session;
use crate::session::local_index::read::stored_tree_graph;
use crate::session::local_index::relations::{
    group_trees, live_relations, TreeEdge, TreeMembership,
};
use clap::ValueEnum;
use serde_json::{json, Value};
use std::collections::{BTreeSet, HashMap};
use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, ValueEnum)]
pub enum GroupBy {
    /// By git repository (worktrees roll up into it)
    Project,
    /// By tree of related sessions
    Tree,
}

impl GroupBy {
    pub(super) fn as_str(self) -> &'static str {
        match self {
            GroupBy::Project => "project",
            GroupBy::Tree => "tree",
        }
    }
}

/// The project a session belongs to: its repository's main checkout, or
/// its folder.
fn project_of(session: &Session) -> &str {
    session
        .repo_root
        .as_deref()
        .unwrap_or(session.project_path.as_str())
}

fn project_name(path: &str) -> String {
    let last = path
        .rsplit(['/', '\\'])
        .find(|part| !part.is_empty())
        .unwrap_or(path);
    last.strip_suffix(".git")
        .filter(|bare| !bare.is_empty())
        .unwrap_or(last)
        .to_string()
}

/// The groups of `sessions`, in the order their first session appears.
pub(super) fn groups(sessions: &[&Session], by: GroupBy, index_path: Option<&Path>) -> Vec<Value> {
    match by {
        GroupBy::Project => project_groups(sessions),
        GroupBy::Tree => tree_groups(sessions, index_path),
    }
}

fn project_groups(sessions: &[&Session]) -> Vec<Value> {
    let mut order: Vec<&str> = Vec::new();
    let mut members: HashMap<&str, Vec<&Session>> = HashMap::new();
    for session in sessions {
        let key = project_of(session);
        if !members.contains_key(key) {
            order.push(key);
        }
        members.entry(key).or_default().push(session);
    }
    order
        .into_iter()
        .map(|key| {
            let group = &members[key];
            let worktrees: BTreeSet<&str> =
                group.iter().filter_map(|s| s.worktree.as_deref()).collect();
            json!({
                "key": key,
                "name": project_name(key),
                "repository": group.iter().any(|s| s.repo_root.is_some()),
                "worktrees": worktrees,
                "sessions": group.iter().map(|s| s.session_key.as_str()).collect::<Vec<_>>(),
            })
        })
        .collect()
}

/// Edges between live sessions now, plus the ones the index kept.
fn tree_edges(
    sessions: &[Session],
    index_path: Option<&Path>,
) -> (Vec<(String, i64)>, Vec<TreeEdge>) {
    let (mut nodes, mut edges) = stored_tree_graph(index_path);
    let known: std::collections::HashSet<String> = nodes.iter().map(|(k, _)| k.clone()).collect();
    for session in sessions {
        if !known.contains(&session.session_key) {
            nodes.push((
                session.session_key.clone(),
                session.started_at_ms.unwrap_or(0),
            ));
        }
    }
    edges.extend(live_relations(sessions).into_iter().map(|r| TreeEdge {
        parent: r.parent.key(),
        child: r.child.key(),
        kind: r.kind,
        inferred: r.inferred,
    }));
    (nodes, edges)
}

fn member_json(session: &Session, membership: Option<&TreeMembership>) -> Value {
    let mut out = json!({ "sessionKey": session.session_key, "status": session.status });
    if let Some(m) = membership {
        if let Some(parent) = &m.parent {
            out["parent"] = json!(parent);
        }
        if let Some(relation) = &m.relation {
            out["relation"] = json!(relation);
        }
        if m.inferred {
            out["inferred"] = json!(true);
        }
    }
    out
}

fn tree_groups(sessions: &[&Session], index_path: Option<&Path>) -> Vec<Value> {
    let owned: Vec<Session> = sessions.iter().map(|s| (*s).clone()).collect();
    let (stored_nodes, edges) = tree_edges(&owned, index_path);
    // Only live sessions are members here: a tree whose other sessions
    // ended still groups the live ones that hang together through them.
    let trees = group_trees(&stored_nodes, &edges);
    let mut order: Vec<String> = Vec::new();
    let mut members: HashMap<String, Vec<&Session>> = HashMap::new();
    for session in sessions {
        let root = trees
            .get(&session.session_key)
            .map(|m| m.root.clone())
            .unwrap_or_else(|| session.session_key.clone());
        if !members.contains_key(&root) {
            order.push(root.clone());
        }
        members.entry(root).or_default().push(session);
    }
    order
        .into_iter()
        .map(|root| {
            let group = &members[&root];
            // The whole tree, ended sessions included, as far as known.
            let size = group
                .iter()
                .filter_map(|s| trees.get(&s.session_key).map(|m| m.size as usize))
                .max()
                .unwrap_or(1)
                .max(group.len());
            json!({
                "root": root,
                "rootLive": group.iter().any(|s| s.session_key == root),
                "size": size,
                "sessions": group
                    .iter()
                    .map(|s| member_json(s, trees.get(&s.session_key)))
                    .collect::<Vec<_>>(),
            })
        })
        .collect()
}

/// The members of the tree `key` is in, root first, then by start time:
/// (`key`, membership). Just `key` when it is in no tree.
pub(super) fn tree_members(
    key: &str,
    live: &[Session],
    index_path: Option<&Path>,
) -> Vec<(String, Option<TreeMembership>)> {
    let (nodes, edges) = tree_edges(live, index_path);
    let mut trees = group_trees(&nodes, &edges);
    let Some(root) = trees.get(key).map(|m| m.root.clone()) else {
        return vec![(key.to_string(), None)];
    };
    let started: HashMap<&str, i64> = nodes.iter().map(|(k, t)| (k.as_str(), *t)).collect();
    let mut keys: Vec<String> = trees
        .iter()
        .filter(|(_, m)| m.root == root)
        .map(|(k, _)| k.clone())
        .collect();
    keys.sort_by_key(|k| {
        (
            k != &root,
            started.get(k.as_str()).copied().unwrap_or(0),
            k.clone(),
        )
    });
    keys.into_iter()
        .map(|k| {
            let membership = trees.remove(&k);
            (k, membership)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session(key_id: &str, folder: &str, repo: Option<&str>, worktree: Option<&str>) -> Session {
        let mut s = Session::codex_subagent_fixture();
        s.id = key_id.to_string();
        s.session_key = format!("claudeCode:{key_id}");
        s.provider = crate::session::SessionProvider::ClaudeCode;
        s.parent_thread_id = None;
        s.root_session_id = None;
        s.project_path = folder.to_string();
        s.repo_root = repo.map(str::to_string);
        s.worktree = worktree.map(str::to_string);
        s
    }

    #[test]
    fn worktrees_roll_up_into_their_repository() {
        let a = session("a", "/r/web", Some("/r/web"), None);
        let b = session("b", "/w/lisbon", Some("/r/web"), Some("lisbon"));
        let c = session("c", "/tmp/scratch", None, None);
        let out = groups(&[&a, &b, &c], GroupBy::Project, None);
        assert_eq!(out.len(), 2);
        assert_eq!(out[0]["key"], "/r/web");
        assert_eq!(out[0]["name"], "web");
        assert_eq!(out[0]["worktrees"], json!(["lisbon"]));
        assert_eq!(out[0]["sessions"], json!(["claudeCode:a", "claudeCode:b"]));
        assert_eq!(out[1]["repository"], false);
    }

    #[test]
    fn sessions_in_no_tree_are_their_own_group() {
        let a = session("a", "/r/web", None, None);
        let b = session("b", "/r/web", None, None);
        let out = groups(&[&a, &b], GroupBy::Tree, None);
        assert_eq!(out.len(), 2);
        assert_eq!(out[0]["root"], "claudeCode:a");
        assert_eq!(out[0]["rootLive"], true);
        assert_eq!(out[0]["size"], 1);
        assert!(out[0]["sessions"][0]["status"].is_string());
        assert_eq!(tree_members("claudeCode:a", &[a, b], None).len(), 1);
    }

    #[test]
    fn project_name_strips_a_bare_repository_suffix() {
        assert_eq!(project_name("/srv/tool.git"), "tool");
        assert_eq!(project_name("/Users/me/web-app/"), "web-app");
    }
}
