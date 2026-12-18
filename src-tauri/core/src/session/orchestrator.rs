//! Which orchestration tool a session's process runs in, from the
//! variables the tool sets on the programs it starts.
//!
//! Kept in the local index only (not shown as a tag: people rarely mix
//! these tools), so that after someone stops using a tool, whose own state
//! is gone or expires (Herdr Core drops finished terminals after about a
//! day), c9watch still knows where each of its sessions ran.
//!
//! | Tool | Variable | Kind |
//! |---|---|---|
//! | Herdr Core (`hc`) | `HC_TERMINAL_ID` (`t7`) | terminal |
//! | Orca | `ORCA_WORKTREE_ID`, else `ORCA_PANE_KEY` | workspace / pane |
//! | T3 Code | `T3CODE_THREAD_ID` | thread |
//! | Herdr (terminal app) | `HERDR_PANE_ID` (`w1:p2`) | pane |
//! | Supacode | `SUPACODE_WORKTREE_ID` | worktree |
//!
//! When several are set (an `hc` terminal opened inside a Herdr pane), the
//! first row of the table wins: the nearer tool sets its variable later,
//! and the ones above are the ones that start agents themselves.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};

/// The tool a session ran in and its own id for the session's place.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Orchestrator {
    /// `herdrCore`, `orca`, `t3code`, `herdr` or `supacode`.
    pub tool: String,
    /// What `id` names in the tool: `terminal`, `workspace`, `pane`,
    /// `thread` or `worktree`.
    pub kind: String,
    pub id: String,
}

const RULES: &[(&str, &str, &str)] = &[
    ("HC_TERMINAL_ID", "herdrCore", "terminal"),
    ("ORCA_WORKTREE_ID", "orca", "workspace"),
    ("ORCA_PANE_KEY", "orca", "pane"),
    ("T3CODE_THREAD_ID", "t3code", "thread"),
    ("HERDR_PANE_ID", "herdr", "pane"),
    ("SUPACODE_WORKTREE_ID", "supacode", "worktree"),
];

/// The tool named by a process's starting environment.
pub fn from_env(env: &HashMap<String, String>) -> Option<Orchestrator> {
    RULES.iter().find_map(|(var, tool, kind)| {
        let id = env.get(*var)?.trim();
        (!id.is_empty() && id.len() <= 256).then(|| Orchestrator {
            tool: (*tool).to_string(),
            kind: (*kind).to_string(),
            id: id.to_string(),
        })
    })
}

/// Answers by `(pid, session key)`: a process's starting environment does
/// not change, so each is read once.
static SEEN: LazyLock<Mutex<HashMap<(u32, String), Option<Orchestrator>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// The tool of each `(pid, session key)`, reading the environment of a
/// process the first time it is seen. Entries of processes not given are
/// dropped.
pub fn for_processes(sessions: &[(u32, String)]) -> HashMap<String, Orchestrator> {
    let mut out = HashMap::new();
    let Ok(mut seen) = SEEN.lock() else {
        return out;
    };
    let wanted: std::collections::HashSet<&(u32, String)> = sessions.iter().collect();
    seen.retain(|k, _| wanted.contains(k));
    for (pid, key) in sessions {
        if *pid == 0 {
            continue;
        }
        let answer = seen
            .entry((*pid, key.clone()))
            .or_insert_with(|| from_env(&crate::actions::process_env(*pid)));
        if let Some(tool) = answer {
            out.insert(key.clone(), tool.clone());
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    #[test]
    fn each_tool_is_named_by_its_variable() {
        let got = from_env(&env(&[("HC_TERMINAL_ID", "t7")])).unwrap();
        assert_eq!(
            (got.tool.as_str(), got.kind.as_str(), got.id.as_str()),
            ("herdrCore", "terminal", "t7")
        );
        let got = from_env(&env(&[
            ("ORCA_PANE_KEY", "p1"),
            ("ORCA_WORKTREE_ID", "wt9"),
        ]))
        .unwrap();
        assert_eq!(
            (got.tool.as_str(), got.kind.as_str(), got.id.as_str()),
            ("orca", "workspace", "wt9")
        );
        let got = from_env(&env(&[("T3CODE_THREAD_ID", "th")])).unwrap();
        assert_eq!(got.tool, "t3code");
        let got = from_env(&env(&[("HERDR_PANE_ID", "w1:p2")])).unwrap();
        assert_eq!((got.tool.as_str(), got.id.as_str()), ("herdr", "w1:p2"));
    }

    #[test]
    fn the_agent_starting_tool_wins_and_blank_values_do_not_count() {
        let got = from_env(&env(&[
            ("HERDR_PANE_ID", "w1:p2"),
            ("HC_TERMINAL_ID", "t3"),
        ]))
        .unwrap();
        assert_eq!(got.tool, "herdrCore");
        assert_eq!(from_env(&env(&[("HC_TERMINAL_ID", "  ")])), None);
        assert_eq!(from_env(&env(&[("TMUX_PANE", "%1")])), None);
    }
}
