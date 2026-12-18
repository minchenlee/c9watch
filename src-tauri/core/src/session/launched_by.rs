//! Which agent session launched a session's process, read from the
//! environment the process started with.
//!
//! Claude Code gives every Bash tool command `CLAUDE_CODE_SESSION_ID` (its
//! own session ID, since 2.1.132), and Codex gives its shell commands
//! `CODEX_THREAD_ID`. A coding agent started from such a command (`claude -p`,
//! an Agent SDK program, a Claude Code started by Codex) inherits the
//! variable. A process's starting environment does not change afterwards,
//! so the value still names the session that launched it, even when the
//! child is itself a Claude Code session with an ID of its own.
//!
//! An app that a session opened (`open -a …`) inherits the variable too,
//! and so does everything started in it. So a variable counts only when the
//! process that set it is an ancestor of the session's process:
//!
//! - `CLAUDE_CODE_SESSION_ID`: the named Claude Code session is live and its
//!   process is an ancestor.
//! - `CODEX_THREAD_ID`: a `codex` process is an ancestor.
//!
//! When both are set (Codex started Claude Code, which ran another agent),
//! the nearest ancestor decides. The link is decided once per process and
//! kept: a launch is a fact about the past, and the ancestor chain breaks
//! when the launcher exits.

use super::{SessionIdentity, SessionProvider};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};

/// The variable Claude Code sets on its Bash tool commands.
const CLAUDE_CODE_VAR: &str = "CLAUDE_CODE_SESSION_ID";
/// The variable Codex sets on its shell commands.
const CODEX_VAR: &str = "CODEX_THREAD_ID";

/// The session that launched a session's process.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LaunchedBy {
    pub provider: SessionProvider,
    pub session_id: String,
    /// Matched by command, folder and start time (`session::launch_match`),
    /// not read from the process environment.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub inferred: bool,
}

impl LaunchedBy {
    /// `provider:id`, as `list` prints `sessionKey`.
    pub fn key(&self) -> String {
        SessionIdentity::new(self.provider, self.session_id.clone()).key()
    }
}

/// What a decision reads of one process.
#[derive(Debug, Clone, Default)]
pub(crate) struct ProcessFacts {
    /// `CLAUDE_CODE_SESSION_ID` from the starting environment.
    pub claude_code_session: Option<String>,
    /// `CODEX_THREAD_ID` from the starting environment.
    pub codex_thread: Option<String>,
    /// `(pid, command name)` of the ancestors, nearest first, without the
    /// process itself.
    pub ancestors: Vec<(u32, String)>,
}

/// Whether a command name is a Codex process (`codex`, or a path to it).
fn is_codex(command: &str) -> bool {
    command.rsplit('/').next() == Some("codex")
}

/// The launcher of a session, from its process facts. `own` is the
/// session itself; `claude_code_pids` maps the IDs of the live Claude Code
/// sessions to their pids.
pub(crate) fn decide(
    own: &SessionIdentity,
    facts: &ProcessFacts,
    claude_code_pids: &HashMap<String, u32>,
) -> Option<LaunchedBy> {
    let valid = |id: &Option<String>, provider| {
        id.as_deref()
            .map(str::trim)
            .filter(|id| !id.is_empty())
            .filter(|id| !(provider == own.provider && *id == own.session_id))
            .map(str::to_string)
    };
    let claude = valid(&facts.claude_code_session, SessionProvider::ClaudeCode);
    let codex = valid(&facts.codex_thread, SessionProvider::Codex);
    let claude_pid = claude
        .as_ref()
        .and_then(|id| claude_code_pids.get(id))
        .copied();
    for (pid, command) in &facts.ancestors {
        if let (Some(id), Some(parent_pid)) = (&claude, claude_pid) {
            if *pid == parent_pid {
                return Some(LaunchedBy {
                    provider: SessionProvider::ClaudeCode,
                    session_id: id.clone(),
                    inferred: false,
                });
            }
        }
        if let Some(id) = &codex {
            if is_codex(command) {
                return Some(LaunchedBy {
                    provider: SessionProvider::Codex,
                    session_id: id.clone(),
                    inferred: false,
                });
            }
        }
    }
    None
}

/// Decisions by `(pid, session key)`. A pid reused by another session has
/// another key. Entries of processes no longer listed are dropped.
static DECIDED: LazyLock<Mutex<Decided>> = LazyLock::new(|| Mutex::new(HashMap::new()));

/// The facts of a live process, read from the system.
fn read_facts(pid: u32) -> ProcessFacts {
    let env = crate::actions::process_env(pid);
    let claude_code_session = env.get(CLAUDE_CODE_VAR).cloned();
    let codex_thread = env.get(CODEX_VAR).cloned();
    // The ancestors are read only when there is something to check.
    let ancestors = if claude_code_session.is_some() || codex_thread.is_some() {
        crate::actions::process_ancestors(pid)
            .into_iter()
            .filter(|(p, _)| *p != pid)
            .collect()
    } else {
        Vec::new()
    };
    ProcessFacts {
        claude_code_session,
        codex_thread,
        ancestors,
    }
}

/// Set `launched_by` on the sessions that have a process, reading each
/// process once: the session's own `pid`, or for a Codex session the
/// `codex` process that holds only its rollout open.
pub(crate) fn fill(sessions: &mut [crate::session::enrichment::Session]) {
    if let Ok(mut decided) = DECIDED.lock() {
        fill_with(sessions, &mut decided, codex_holder, read_facts);
    }
}

/// The pid of the process that holds a Codex session's rollout alone.
fn codex_holder(session: &crate::session::enrichment::Session) -> Option<u32> {
    crate::session::agent_liveness::codex_thread_holder(&session.id)
}

/// The process to read for a session: its own pid, or a Codex rollout's
/// holder.
fn process_of(
    session: &crate::session::enrichment::Session,
    holder: &impl Fn(&crate::session::enrichment::Session) -> Option<u32>,
) -> Option<u32> {
    if session.pid != 0 {
        return Some(session.pid);
    }
    (session.provider == SessionProvider::Codex)
        .then(|| holder(session))
        .flatten()
}

type Decided = HashMap<(u32, String), Option<LaunchedBy>>;

fn fill_with(
    sessions: &mut [crate::session::enrichment::Session],
    decided: &mut Decided,
    holder: impl Fn(&crate::session::enrichment::Session) -> Option<u32>,
    mut read: impl FnMut(u32) -> ProcessFacts,
) {
    let claude_code_pids: HashMap<String, u32> = sessions
        .iter()
        .filter(|s| s.provider == SessionProvider::ClaudeCode && s.pid != 0)
        .map(|s| (s.id.clone(), s.pid))
        .collect();
    let mut seen = Vec::new();
    for session in sessions.iter_mut() {
        let Some(pid) = process_of(session, &holder) else {
            continue;
        };
        let cache_key = (pid, session.session_key.clone());
        let link = match decided.get(&cache_key) {
            Some(link) => link.clone(),
            None => {
                let own = SessionIdentity::new(session.provider, session.id.clone());
                let link = decide(&own, &read(pid), &claude_code_pids);
                decided.insert(cache_key.clone(), link.clone());
                link
            }
        };
        session.launched_by = link;
        seen.push(cache_key);
    }
    decided.retain(|k, _| seen.contains(k));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cc(id: &str) -> SessionIdentity {
        SessionIdentity::new(SessionProvider::ClaudeCode, id)
    }

    fn facts(
        cc_var: Option<&str>,
        codex_var: Option<&str>,
        ancestors: &[(u32, &str)],
    ) -> ProcessFacts {
        ProcessFacts {
            claude_code_session: cc_var.map(str::to_string),
            codex_thread: codex_var.map(str::to_string),
            ancestors: ancestors.iter().map(|(p, c)| (*p, c.to_string())).collect(),
        }
    }

    fn pids(rows: &[(&str, u32)]) -> HashMap<String, u32> {
        rows.iter()
            .map(|(id, pid)| (id.to_string(), *pid))
            .collect()
    }

    #[test]
    fn a_claude_p_run_from_a_bash_command_names_the_session_that_ran_it() {
        // claude (100) → zsh (200) → claude -p (300)
        let f = facts(Some("lead"), None, &[(200, "zsh"), (100, "claude")]);
        assert_eq!(
            decide(&cc("child"), &f, &pids(&[("lead", 100)])),
            Some(LaunchedBy {
                provider: SessionProvider::ClaudeCode,
                session_id: "lead".into(),
                inferred: false,
            })
        );
    }

    #[test]
    fn an_app_the_session_opened_is_not_its_child() {
        // `open -a Terminal` from a Bash command: the terminal's shell
        // inherits the variable, but its ancestors are the app and launchd.
        let f = facts(Some("lead"), None, &[(500, "login"), (400, "Terminal")]);
        assert_eq!(decide(&cc("child"), &f, &pids(&[("lead", 100)])), None);
    }

    #[test]
    fn a_launcher_that_is_not_live_is_not_named() {
        let f = facts(Some("gone"), None, &[(200, "zsh"), (100, "claude")]);
        assert_eq!(decide(&cc("child"), &f, &pids(&[("lead", 100)])), None);
    }

    #[test]
    fn the_session_never_names_itself() {
        let f = facts(Some("self"), None, &[(100, "claude")]);
        assert_eq!(decide(&cc("self"), &f, &pids(&[("self", 100)])), None);
    }

    #[test]
    fn a_claude_code_session_started_by_codex_names_the_codex_thread() {
        let f = facts(
            None,
            Some("thread-1"),
            &[(200, "bash"), (150, "/opt/bin/codex")],
        );
        assert_eq!(
            decide(&cc("child"), &f, &HashMap::new()),
            Some(LaunchedBy {
                provider: SessionProvider::Codex,
                session_id: "thread-1".into(),
                inferred: false,
            })
        );
    }

    #[test]
    fn a_codex_variable_without_a_codex_ancestor_is_ignored() {
        let f = facts(None, Some("thread-1"), &[(200, "bash"), (150, "Terminal")]);
        assert_eq!(decide(&cc("child"), &f, &HashMap::new()), None);
    }

    #[test]
    fn with_both_variables_the_nearest_launcher_wins() {
        // codex (50) → claude "lead" (100) → bash (200) → claude -p (300):
        // the child carries both variables; lead is nearer.
        let f = facts(
            Some("lead"),
            Some("thread-1"),
            &[(200, "bash"), (100, "claude"), (50, "codex")],
        );
        assert_eq!(
            decide(&cc("child"), &f, &pids(&[("lead", 100)])).map(|l| l.key()),
            Some("claudeCode:lead".to_string())
        );
        // claude "lead" (100) → codex (150) → bash → claude -p: Codex is nearer.
        let f = facts(
            Some("lead"),
            Some("thread-1"),
            &[(200, "bash"), (150, "codex"), (100, "claude")],
        );
        assert_eq!(
            decide(&cc("child"), &f, &pids(&[("lead", 100)])).map(|l| l.key()),
            Some("codex:thread-1".to_string())
        );
    }

    #[test]
    fn empty_values_are_ignored() {
        let f = facts(Some("  "), Some(""), &[(100, "claude"), (50, "codex")]);
        assert_eq!(decide(&cc("child"), &f, &pids(&[("", 100)])), None);
    }

    /// A real child process with the variable, under this test process.
    /// Linux only: macOS hides the environment of system binaries such as
    /// `sleep` from other processes.
    #[cfg(target_os = "linux")]
    #[test]
    fn reads_the_variable_and_the_ancestors_of_a_real_process() {
        let mut child = std::process::Command::new("sh")
            .args(["-c", "sleep 5"])
            .env(CLAUDE_CODE_VAR, "lead")
            .env_remove(CODEX_VAR)
            .spawn()
            .unwrap();
        // Right after spawn the child may not have run `exec` yet, and
        // until it does its environment is this process's: wait for it.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(4);
        let facts = loop {
            let facts = read_facts(child.id());
            if facts.claude_code_session.as_deref() == Some("lead")
                || std::time::Instant::now() > deadline
            {
                break facts;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        };
        let _ = child.kill();
        let _ = child.wait();
        assert_eq!(facts.claude_code_session.as_deref(), Some("lead"));
        let me = std::process::id();
        assert!(
            facts.ancestors.iter().any(|(pid, _)| *pid == me),
            "{facts:?}"
        );
        assert_eq!(
            decide(&cc("child"), &facts, &pids(&[("lead", me)])).map(|l| l.key()),
            Some("claudeCode:lead".to_string())
        );
    }

    #[test]
    fn fill_decides_once_per_process_and_drops_gone_processes() {
        use crate::session::enrichment::Session;
        use crate::session::SessionStatus;
        let mut lead = Session::fixture("lead", SessionStatus::Working);
        lead.pid = 100;
        let mut child = Session::fixture("child", SessionStatus::Working);
        child.pid = 300;
        let mut decided = Decided::new();
        let mut reads = 0;
        let mut sessions = vec![lead.clone(), child.clone()];
        let read = |pid: u32, reads: &mut u32| {
            *reads += 1;
            if pid == 300 {
                facts(Some("lead"), None, &[(200, "zsh"), (100, "claude")])
            } else {
                ProcessFacts::default()
            }
        };
        fill_with(
            &mut sessions,
            &mut decided,
            |_| None,
            |pid| read(pid, &mut reads),
        );
        assert_eq!(
            sessions[1].launched_by.as_ref().map(|l| l.key()),
            Some("claudeCode:lead".into())
        );
        assert_eq!(sessions[0].launched_by, None);
        let mut again = vec![lead, child];
        fill_with(
            &mut again,
            &mut decided,
            |_| None,
            |pid| read(pid, &mut reads),
        );
        assert_eq!(
            again[1].launched_by.as_ref().map(|l| l.key()),
            Some("claudeCode:lead".into())
        );
        assert_eq!(reads, 2, "each process is read once");
        fill_with(
            &mut again[..1],
            &mut decided,
            |_| None,
            |pid| read(pid, &mut reads),
        );
        assert_eq!(decided.len(), 1, "the gone process is dropped");
    }

    #[test]
    fn a_codex_session_is_read_through_the_process_that_holds_its_rollout() {
        use crate::session::enrichment::Session;
        use crate::session::SessionStatus;
        // claude (100) → zsh (200) → codex exec (500), which holds the rollout.
        let mut lead = Session::fixture("lead", SessionStatus::Working);
        lead.pid = 100;
        let mut codex = Session::fixture("thread-1", SessionStatus::Working);
        codex.provider = SessionProvider::Codex;
        codex.session_key = "codex:thread-1".into();
        codex.pid = 0;
        let mut other = codex.clone();
        other.id = "thread-2".into();
        other.session_key = "codex:thread-2".into();
        let mut sessions = vec![lead, codex, other];
        let mut decided = Decided::new();
        let holder = |s: &Session| (s.id == "thread-1").then_some(500);
        let mut read = Vec::new();
        fill_with(&mut sessions, &mut decided, holder, |pid| {
            read.push(pid);
            if pid == 500 {
                facts(Some("lead"), None, &[(200, "zsh"), (100, "claude")])
            } else {
                ProcessFacts::default()
            }
        });
        read.sort();
        assert_eq!(
            read,
            vec![100, 500],
            "the lead's own process and the holder"
        );
        assert_eq!(
            sessions[1].launched_by.as_ref().map(|l| l.key()),
            Some("claudeCode:lead".into())
        );
        assert_eq!(sessions[2].launched_by, None, "no holder, nothing read");
    }
}
