//! Relations between sessions kept in the local index (schema v2), and
//! what c9watch writes while the sessions are live.
//!
//! The links `c9watch tree` draws come from live state: a process's
//! environment, a lead's team, a parent thread id, the agent messages of a
//! live transcript. Once the sessions end, or the tool that ran them drops
//! its own state, the links cannot be read again. So while they are live,
//! [`LiveRecorder`] writes them here, with the repository and the
//! orchestration tool of each session, and History builds its trees from
//! the stored rows.
//!
//! Ids, kinds and counts only: never a prompt, a message or a name.

use super::{IndexError, LocalIndex, SessionMetaInput};
use crate::session::enrichment::Session;
use crate::session::source::{SessionIdentity, SessionProvider};
use crate::session::tree::{recorded_parents, Relation, TreeSession};
use rusqlite::{params, TransactionBehavior};
use std::collections::hash_map::DefaultHasher;
use std::collections::{BTreeMap, HashMap};
use std::hash::{Hash, Hasher};
use std::path::Path;
use std::time::{Duration, Instant};

/// The kind of a stored relation. The tree kinds of `session::tree`, plus
/// `message` for two sessions that exchanged agent messages.
pub const MESSAGE_KIND: &str = "message";

/// One relation: `child` hangs under `parent` (for `message`, `parent` is
/// the session whose record counted the messages).
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct RelationInput {
    pub parent: SessionIdentity,
    pub child: SessionIdentity,
    /// `launched`, `teammate`, `thread` or `message`.
    pub kind: String,
    /// The recorded field it came from (`session::tree::Via`), or
    /// `messagePeers`.
    pub via: String,
    /// Matched, not recorded (`launchedBy.inferred`).
    pub inferred: bool,
    /// For `message`: messages both ways, as counted so far.
    pub messages: Option<u32>,
}

/// A stored relation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredRelation {
    pub relation: RelationInput,
    pub first_seen_ms: i64,
    pub last_seen_ms: i64,
}

impl Ord for SessionIdentity {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        (self.provider.as_key(), &self.session_id)
            .cmp(&(other.provider.as_key(), &other.session_id))
    }
}

impl PartialOrd for SessionIdentity {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

/// `provider:id` back to an identity; `None` for an unknown provider.
fn parse_key(key: &str) -> Option<SessionIdentity> {
    let (provider, id) = key.split_once(':')?;
    let provider = SessionProvider::from_key(provider)?;
    (!id.is_empty()).then(|| SessionIdentity::new(provider, id.to_string()))
}

/// The relations the live `sessions` record, deduplicated, sorted.
pub fn live_relations(sessions: &[Session]) -> Vec<RelationInput> {
    let mut out: BTreeMap<(SessionIdentity, SessionIdentity, String), RelationInput> =
        BTreeMap::new();
    let mut add = |r: RelationInput| {
        if r.parent == r.child {
            return;
        }
        let key = (r.parent.clone(), r.child.clone(), r.kind.clone());
        match out.get_mut(&key) {
            // A recorded link wins over an inferred one; counts add up
            // from both ends only through `max` (each end counts both ways).
            Some(existing) => {
                existing.inferred &= r.inferred;
                existing.messages = existing.messages.max(r.messages);
            }
            None => {
                out.insert(key, r);
            }
        }
    };
    for session in sessions {
        let own = SessionIdentity::new(session.provider, session.id.clone());
        let tree = TreeSession::from_session(session);
        for (relation, via, parent_key) in recorded_parents(&tree) {
            let Some(parent) = parse_key(&parent_key) else {
                continue;
            };
            add(RelationInput {
                parent,
                child: own.clone(),
                kind: relation.as_str().to_string(),
                via: via.as_str().to_string(),
                inferred: relation == Relation::Launched
                    && session.launched_by.as_ref().is_some_and(|l| l.inferred),
                messages: None,
            });
        }
        for ended in &session.ended_launches {
            if ended.id.is_empty() {
                continue;
            }
            add(RelationInput {
                parent: own.clone(),
                child: SessionIdentity::new(SessionProvider::ClaudeCode, ended.id.clone()),
                kind: Relation::Launched.as_str().to_string(),
                via: crate::session::tree::Via::DerivedFrom.as_str().to_string(),
                inferred: false,
                messages: None,
            });
        }
        for peer in &session.message_peers {
            let Some(peer_id) = peer.session_key.as_deref().and_then(parse_key) else {
                continue;
            };
            // One row per pair, whichever end saw it: the smaller key is
            // the `parent` of a message row.
            let (a, b) = if own <= peer_id {
                (own.clone(), peer_id)
            } else {
                (peer_id, own.clone())
            };
            add(RelationInput {
                parent: a,
                child: b,
                kind: MESSAGE_KIND.to_string(),
                via: "messagePeers".to_string(),
                inferred: false,
                messages: Some(peer.sent.saturating_add(peer.received)),
            });
        }
    }
    out.into_values().collect()
}

impl LocalIndex {
    /// Store `relations` as seen at `now_ms`: a new one gets `first_seen_ms`,
    /// a known one its `last_seen_ms` moved, the larger message count, and
    /// `inferred` cleared once it was recorded. Returns how many rows
    /// changed.
    pub fn record_relations(
        &mut self,
        relations: &[RelationInput],
        now_ms: i64,
    ) -> Result<usize, IndexError> {
        if relations.is_empty() {
            return Ok(0);
        }
        let tx = self
            .writer()?
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut changed = 0;
        {
            let mut statement = tx.prepare_cached(
                "INSERT INTO relations (parent_provider, parent_session, child_provider, \
                 child_session, kind, via, inferred, messages, first_seen_ms, last_seen_ms) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?9) \
                 ON CONFLICT (parent_provider, parent_session, child_provider, child_session, kind) \
                 DO UPDATE SET \
                 via = CASE WHEN relations.inferred = 1 AND excluded.inferred = 0 \
                       THEN excluded.via ELSE relations.via END, \
                 inferred = MIN(relations.inferred, excluded.inferred), \
                 messages = MAX(COALESCE(relations.messages, 0), COALESCE(excluded.messages, 0)), \
                 last_seen_ms = MAX(relations.last_seen_ms, excluded.last_seen_ms)",
            )?;
            for r in relations {
                changed += statement.execute(params![
                    r.parent.provider.as_key(),
                    r.parent.session_id,
                    r.child.provider.as_key(),
                    r.child.session_id,
                    r.kind,
                    r.via,
                    i64::from(r.inferred),
                    r.messages.map(i64::from),
                    now_ms,
                ])?;
            }
        }
        tx.commit()?;
        Ok(changed)
    }

    /// Every stored relation whose two providers this build knows.
    pub fn relations(&self) -> Result<Vec<StoredRelation>, IndexError> {
        if !self.has_relations_table() {
            return Ok(Vec::new());
        }
        let mut statement = self.conn.prepare(
            "SELECT parent_provider, parent_session, child_provider, child_session, kind, via, \
             inferred, messages, first_seen_ms, last_seen_ms FROM relations",
        )?;
        let rows = statement.query_map([], |row| {
            let parent: String = row.get(0)?;
            let child: String = row.get(2)?;
            let messages: Option<i64> = row.get(7)?;
            let inferred: i64 = row.get(6)?;
            Ok((
                SessionProvider::from_key(&parent),
                row.get::<_, String>(1)?,
                SessionProvider::from_key(&child),
                row.get::<_, String>(3)?,
                RelationRest {
                    kind: row.get(4)?,
                    via: row.get(5)?,
                    inferred: inferred != 0,
                    messages: messages.and_then(|m| u32::try_from(m).ok()),
                    first_seen_ms: row.get(8)?,
                    last_seen_ms: row.get(9)?,
                },
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (Some(pp), ps, Some(cp), cs, rest) = row? else {
                continue;
            };
            out.push(StoredRelation {
                relation: RelationInput {
                    parent: SessionIdentity::new(pp, ps),
                    child: SessionIdentity::new(cp, cs),
                    kind: rest.kind,
                    via: rest.via,
                    inferred: rest.inferred,
                    messages: rest.messages,
                },
                first_seen_ms: rest.first_seen_ms,
                last_seen_ms: rest.last_seen_ms,
            });
        }
        Ok(out)
    }

    /// `(key, parent_session_id, repo_root, worktree)` of every stored
    /// session, without the heavy columns.
    pub fn session_links(&self) -> Result<Vec<SessionLinks>, IndexError> {
        if self.schema_version() < 1 {
            return Ok(Vec::new());
        }
        let v2 = self.has_v2_tables();
        let sql = if v2 {
            "SELECT provider, session_id, parent_session_id, repo_root, worktree,
                    COALESCE(started_ms, last_activity_ms, first_indexed_ms) FROM sessions"
        } else {
            "SELECT provider, session_id, parent_session_id, NULL, NULL,
                    COALESCE(started_ms, last_activity_ms, first_indexed_ms) FROM sessions"
        };
        let mut statement = self.conn.prepare(sql)?;
        let rows = statement.query_map([], |row| {
            let provider: String = row.get(0)?;
            Ok((
                SessionProvider::from_key(&provider),
                row.get::<_, String>(1)?,
                row.get::<_, Option<String>>(2)?,
                row.get::<_, Option<String>>(3)?,
                row.get::<_, Option<String>>(4)?,
                row.get::<_, Option<i64>>(5)?,
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (Some(provider), id, parent, repo_root, worktree, started_ms) = row? else {
                continue;
            };
            out.push(SessionLinks {
                identity: SessionIdentity::new(provider, id),
                parent_session_id: parent.filter(|p| !p.is_empty()),
                repo_root: repo_root.filter(|r| !r.is_empty()),
                worktree: worktree.filter(|w| !w.is_empty()),
                started_ms: started_ms.unwrap_or(0),
            });
        }
        Ok(out)
    }

    fn has_relations_table(&self) -> bool {
        self.has_v2_tables()
    }
}

/// What [`LocalIndex::session_links`] reads of one session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionLinks {
    pub identity: SessionIdentity,
    /// The provider's parent thread (Codex, Cursor, OpenCode), same
    /// provider.
    pub parent_session_id: Option<String>,
    pub repo_root: Option<String>,
    pub worktree: Option<String>,
    /// Start of the session (else its last activity, else when it was
    /// indexed), in ms: orders a tree's members.
    pub started_ms: i64,
}

struct RelationRest {
    kind: String,
    via: String,
    inferred: bool,
    messages: Option<u32>,
    first_seen_ms: i64,
    last_seen_ms: i64,
}

/// Writes what the live sessions say into the index while they are live:
/// their relations, repository and orchestration tool. Called after every
/// poll; writes only when something changed, or every
/// [`LiveRecorder::REFRESH`] to move `last_seen_ms` on.
#[derive(Default)]
pub struct LiveRecorder {
    last_hash: Option<u64>,
    last_write: Option<Instant>,
    /// After a failed write, nothing is tried before this time.
    retry_after: Option<Instant>,
}

impl LiveRecorder {
    /// The longest time between two writes of an unchanged set.
    pub const REFRESH: Duration = Duration::from_secs(10 * 60);

    /// Record `sessions` into the index at `index_path` at `now_ms`, when
    /// they differ from the last write. Never creates the index: the
    /// import worker does (its first pass sets the retention up).
    pub fn record(
        &mut self,
        index_path: &Path,
        sessions: &[Session],
        now_ms: i64,
    ) -> Result<bool, IndexError> {
        let relations = live_relations(sessions);
        let tools = crate::session::orchestrator::for_processes(
            &sessions
                .iter()
                .map(|s| (s.pid, s.session_key.clone()))
                .collect::<Vec<_>>(),
        );
        let metas = live_metas(sessions, &tools);
        let mut hasher = DefaultHasher::new();
        relations.hash(&mut hasher);
        for meta in &metas {
            meta.identity.hash(&mut hasher);
            meta.repo_root.hash(&mut hasher);
            meta.worktree.hash(&mut hasher);
            meta.orchestrator.hash(&mut hasher);
        }
        let hash = hasher.finish();
        let fresh = self
            .last_write
            .is_some_and(|at| at.elapsed() < Self::REFRESH);
        if self.last_hash == Some(hash) && fresh {
            return Ok(false);
        }
        if relations.is_empty() && metas.is_empty() {
            self.last_hash = Some(hash);
            self.last_write = Some(Instant::now());
            return Ok(false);
        }
        if self.retry_after.is_some_and(|at| Instant::now() < at) || !index_path.exists() {
            return Ok(false);
        }
        match write_live(index_path, &metas, &relations, now_ms) {
            Ok(written) => {
                self.last_hash = Some(hash);
                self.last_write = Some(Instant::now());
                self.retry_after = None;
                Ok(written)
            }
            Err(error) => {
                self.retry_after = Some(Instant::now() + Self::RETRY);
                Err(error)
            }
        }
    }

    /// How long to wait after a failed write.
    pub const RETRY: Duration = Duration::from_secs(60);
}

fn write_live(
    index_path: &Path,
    metas: &[SessionMetaInput],
    relations: &[RelationInput],
    now_ms: i64,
) -> Result<bool, IndexError> {
    let mut index = LocalIndex::open(index_path)?;
    if index.is_read_only() {
        return Ok(false);
    }
    for meta in metas {
        index.upsert_session(meta, now_ms)?;
    }
    index.record_relations(relations, now_ms)?;
    Ok(true)
}

/// What the index keeps of a live session that has a repository or a
/// tool: never a title, a prompt or a time (the importer owns those).
fn live_metas(
    sessions: &[Session],
    tools: &HashMap<String, crate::session::orchestrator::Orchestrator>,
) -> Vec<SessionMetaInput> {
    sessions
        .iter()
        .filter(|s| !s.id.is_empty() && s.reported_source.is_none())
        .filter_map(|s| {
            let tool = tools.get(&s.session_key).cloned();
            if s.repo_root.is_none() && tool.is_none() {
                return None;
            }
            let mut meta = SessionMetaInput::new(SessionIdentity::new(s.provider, s.id.clone()));
            meta.project = Some(s.project_path.clone()).filter(|p| !p.is_empty());
            meta.repo_root = s.repo_root.clone();
            meta.worktree = s.worktree.clone();
            meta.orchestrator = tool;
            Some(meta)
        })
        .collect()
}

// ── Trees for History ───────────────────────────────────────────────

/// Where a session sits among the sessions it is related to.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TreeMembership {
    /// `provider:id` of the tree's root: the session no other one in the
    /// tree launched, earliest first. Equal to the session's own key for
    /// the root.
    pub root: String,
    /// `provider:id` of the session this one hangs under, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
    /// How it hangs under `parent`: `launched`, `teammate`, `thread`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relation: Option<String>,
    /// The link was matched, not recorded.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub inferred: bool,
    /// Sessions in the tree, this one included.
    pub size: u32,
}

/// One edge for [`group_trees`]: `parent` to `child`. A `message` edge
/// joins two sessions into one tree without making either the parent.
#[derive(Debug, Clone)]
pub struct TreeEdge {
    pub parent: String,
    pub child: String,
    pub kind: String,
    pub inferred: bool,
}

impl From<&StoredRelation> for TreeEdge {
    fn from(stored: &StoredRelation) -> Self {
        Self {
            parent: stored.relation.parent.key(),
            child: stored.relation.child.key(),
            kind: stored.relation.kind.clone(),
            inferred: stored.relation.inferred,
        }
    }
}

/// The trees of `nodes` (`key`, start or last time in ms) under `edges`:
/// connected groups of two or more of the given sessions. Edges to a key
/// that is not a node are ignored. A child has one parent: a recorded edge
/// wins over an inferred one, then the earliest-listed edge; an edge that
/// would close a cycle is dropped. Each group's root is a member with no
/// parent, the earliest one.
pub fn group_trees(nodes: &[(String, i64)], edges: &[TreeEdge]) -> HashMap<String, TreeMembership> {
    let index: HashMap<&str, usize> = nodes
        .iter()
        .enumerate()
        .map(|(i, (k, _))| (k.as_str(), i))
        .collect();
    let n = nodes.len();
    let mut union: Vec<usize> = (0..n).collect();
    fn find(u: &mut [usize], mut x: usize) -> usize {
        while u[x] != x {
            u[x] = u[u[x]];
            x = u[x];
        }
        x
    }
    // Parent choice: recorded before inferred, keeping order otherwise.
    let mut ordered: Vec<&TreeEdge> = edges.iter().collect();
    ordered.sort_by_key(|e| e.inferred);
    let mut parent: Vec<Option<(usize, &TreeEdge)>> = vec![None; n];
    for edge in &ordered {
        let (Some(&p), Some(&c)) = (
            index.get(edge.parent.as_str()),
            index.get(edge.child.as_str()),
        ) else {
            continue;
        };
        if p == c {
            continue;
        }
        if edge.kind != MESSAGE_KIND && parent[c].is_none() {
            // Walk up from `p`: reaching `c` would make a cycle.
            let mut at = Some(p);
            let mut steps = 0;
            let mut cycle = false;
            while let Some(x) = at {
                if x == c || steps > n {
                    cycle = true;
                    break;
                }
                at = parent[x].map(|(q, _)| q);
                steps += 1;
            }
            if !cycle {
                parent[c] = Some((p, edge));
            }
        }
        let (a, b) = (find(&mut union, p), find(&mut union, c));
        if a != b {
            union[a] = b;
        }
    }
    let mut groups: HashMap<usize, Vec<usize>> = HashMap::new();
    for i in 0..n {
        let g = find(&mut union, i);
        groups.entry(g).or_default().push(i);
    }
    let mut out = HashMap::new();
    for members in groups.values().filter(|m| m.len() > 1) {
        let root = members
            .iter()
            .copied()
            .filter(|&i| parent[i].is_none())
            .min_by_key(|&i| (nodes[i].1, nodes[i].0.clone()))
            .unwrap_or(members[0]);
        let size = u32::try_from(members.len()).unwrap_or(u32::MAX);
        for &i in members {
            let (p, relation, inferred) = match parent[i] {
                Some((p, edge)) => (
                    Some(nodes[p].0.clone()),
                    Some(edge.kind.clone()),
                    edge.inferred,
                ),
                None => (None, None, false),
            };
            out.insert(
                nodes[i].0.clone(),
                TreeMembership {
                    root: nodes[root].0.clone(),
                    parent: p,
                    relation,
                    inferred,
                    size,
                },
            );
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn e(parent: &str, child: &str, kind: &str, inferred: bool) -> TreeEdge {
        TreeEdge {
            parent: parent.into(),
            child: child.into(),
            kind: kind.into(),
            inferred,
        }
    }

    fn nodes(keys: &[(&str, i64)]) -> Vec<(String, i64)> {
        keys.iter().map(|(k, t)| (k.to_string(), *t)).collect()
    }

    #[test]
    fn launches_and_messages_make_one_tree_rooted_at_the_launcher() {
        let n = nodes(&[
            ("claudeCode:a", 1),
            ("claudeCode:b", 2),
            ("codex:c", 3),
            ("claudeCode:x", 4),
        ]);
        let edges = [
            e("claudeCode:a", "claudeCode:b", "launched", false),
            e("claudeCode:b", "codex:c", MESSAGE_KIND, false),
        ];
        let t = group_trees(&n, &edges);
        assert_eq!(t.len(), 3);
        assert!(t.values().all(|m| m.root == "claudeCode:a" && m.size == 3));
        assert_eq!(t["claudeCode:b"].parent.as_deref(), Some("claudeCode:a"));
        assert_eq!(t["claudeCode:b"].relation.as_deref(), Some("launched"));
        assert_eq!(t["codex:c"].parent, None);
        assert!(!t.contains_key("claudeCode:x"));
    }

    #[test]
    fn a_recorded_parent_wins_and_cycles_are_cut() {
        let n = nodes(&[("p:1", 1), ("p:2", 2), ("p:3", 3)]);
        let edges = [
            e("p:3", "p:2", "launched", true),
            e("p:1", "p:2", "launched", false),
            e("p:2", "p:3", "thread", false),
            e("p:3", "p:1", "thread", false),
        ];
        let t = group_trees(&n, &edges);
        assert_eq!(t["p:2"].parent.as_deref(), Some("p:1"));
        assert!(!t["p:2"].inferred);
        assert_eq!(t["p:3"].parent.as_deref(), Some("p:2"));
        assert_eq!(t["p:1"].parent, None);
        assert!(t.values().all(|m| m.root == "p:1"));
    }

    #[test]
    fn edges_to_sessions_not_listed_are_ignored() {
        let n = nodes(&[("p:1", 1)]);
        let t = group_trees(&n, &[e("p:1", "p:9", "launched", false)]);
        assert!(t.is_empty());
    }
}
