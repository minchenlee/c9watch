//! Agent messages and launches made through T3 Code and Orca, rebuilt from
//! what live Claude Code transcripts record.
//!
//! Neither tool was run for this: every format below is read from the
//! tool's source, not from a real record (T3 Code `da1c492a`, Orca schema
//! 58). Treat both as unverified, like the other harnesses that wait for a
//! recording.
//!
//! T3 Code runs each agent in a thread with an id.
//!
//! - A received message: T3 Code puts a note before the text it hands the
//!   model, `[T3 Code: the agent in T3 thread "<id>" sent this message, not
//!   the user.]` (`withMessageSenderNote`).
//! - A sent message: a call of its `t3_thread_send` tool, with `threadId`.
//! - A launch: a call of `delegate_task` or `t3_thread_launch`, whose result
//!   names the new thread (`childThreadId`, `threadId`).
//!
//! A thread is tied to a session only while that session is live, by
//! `T3CODE_THREAD_ID` in its process's starting environment.
//!
//! Orca starts workers for a coordinator and passes mail between them.
//!
//! - A launch, seen from the worker: its first prompt is Orca's brief, which
//!   begins `You are working inside Orca, a multi-agent IDE.` and holds the
//!   worker's dispatch id.
//! - A launch, seen from the coordinator: a Bash call of
//!   `orca orchestration worker-start`, whose result names that dispatch id.
//!   The two transcripts are tied by that id.
//! - A sent message: `orca orchestration send` (`--to <address>`, or to the
//!   coordinator without it) and `orca orchestration ask`.
//! - A received message: `orca orchestration check` prints each one under a
//!   `──── From: NAME (address) (type) ────` line.

use super::agent_messages::MessagePeer;
use super::enrichment::Session;
use super::herdr_core::result_text;
use super::launched_by::LaunchedBy;
use super::SessionProvider;
use std::collections::{BTreeMap, HashMap};
use std::sync::{LazyLock, Mutex};

/// The variable T3 Code sets on an agent's process: its thread.
const T3_THREAD_VAR: &str = "T3CODE_THREAD_ID";
const T3_NOTE: &str = "[T3 Code: the agent in T3 thread \"";
const ORCA_LEAD: &str =
    "Please carry out this task from my Orca coordinator by following the brief I pasted below.";
const ORCA_BRIEF: &str = "You are working inside Orca, a multi-agent IDE.";
const ORCA_COORDINATOR_ID: &str = "Your coordinator's Orca session ID is:";
const ORCA_FROM: &str = "──── From: ";
/// The name of a worker's coordinator while the brief gives no address.
const COORDINATOR: &str = "coordinator";
/// Results of `worker-start` kept per transcript, and how much of each.
const MAX_STARTS: usize = 20;
const MAX_START_TEXT: usize = 4096;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct Count {
    pub sent: u32,
    pub received: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
enum Pending {
    T3Launch,
    OrcaStart,
    OrcaCheck,
}

/// What one transcript recorded of T3 Code and Orca.
#[derive(Debug, Default, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct ToolScan {
    /// T3 Code peers by thread id.
    pub t3_peers: BTreeMap<String, Count>,
    /// Threads this session started.
    pub t3_children: Vec<String>,
    /// Orca peers by address, or `coordinator`.
    pub orca_peers: BTreeMap<String, Count>,
    /// Results of this session's `worker-start` calls, newest last.
    pub orca_starts: Vec<String>,
    /// This session's own dispatch id, when Orca started it as a worker.
    pub orca_own: Option<String>,
    /// The name its brief gave the coordinator.
    orca_coordinator: Option<String>,
    /// Tool calls whose result has not been read yet.
    pending: HashMap<String, Pending>,
}

/// Whether a transcript line can hold something this module reads.
pub(crate) fn wants(line: &str, scan: &ToolScan) -> bool {
    line.contains("[T3 Code:")
        || line.contains("t3_thread_")
        || line.contains("delegate_task")
        || line.contains("working inside Orca")
        || line.contains(" orchestration ")
        || (!scan.pending.is_empty() && line.contains("tool_result"))
}

/// Text with a leading `<pasted_content …>` tag taken off.
fn without_paste_tag(text: &str) -> &str {
    let text = text.trim_start();
    if !text.starts_with("<pasted_content") {
        return text;
    }
    match text.find('>') {
        Some(end) if end < 64 => text[end + 1..].trim_start(),
        _ => text,
    }
}

/// The word after `marker` in `text`.
fn word_after<'a>(text: &'a str, marker: &str) -> Option<&'a str> {
    let rest = text[text.find(marker)? + marker.len()..].trim_start();
    let word = rest.split_whitespace().next()?;
    // A placeholder of the brief's own recipes is no id.
    (!word.starts_with(['$', '<', '\''])).then_some(word)
}

/// Every string under `key` anywhere in a JSON value.
fn strings_under<'a>(value: &'a serde_json::Value, key: &str, out: &mut Vec<&'a str>) {
    match value {
        serde_json::Value::Object(map) => {
            for (k, v) in map {
                match v.as_str() {
                    Some(text) if k == key => out.push(text),
                    _ => strings_under(v, key, out),
                }
            }
        }
        serde_json::Value::Array(items) => {
            for item in items {
                strings_under(item, key, out);
            }
        }
        _ => {}
    }
}

impl ToolScan {
    fn received(&mut self, text: &str) {
        let text = without_paste_tag(text);
        if let Some(rest) = text.strip_prefix(T3_NOTE) {
            if let Some((id, _)) = rest.split_once('"').filter(|(id, _)| !id.is_empty()) {
                self.t3_peers.entry(id.to_string()).or_default().received += 1;
            }
            return;
        }
        let brief = without_paste_tag(text.strip_prefix(ORCA_LEAD).unwrap_or(text));
        // Orca's own brief always holds the task marker.
        if brief.starts_with(ORCA_BRIEF) && brief.contains("=== TASK ===") {
            if let Some(id) = word_after(brief, "--dispatch-id ") {
                self.orca_own = Some(id.to_string());
            }
            let coordinator = word_after(brief, ORCA_COORDINATOR_ID).unwrap_or(COORDINATOR);
            self.orca_coordinator = Some(coordinator.to_string());
            self.orca_peers
                .entry(coordinator.to_string())
                .or_default()
                .received += 1;
        }
    }

    /// The senders an `orchestration check` result lists.
    fn checked(&mut self, output: &str) {
        for line in output.lines() {
            let Some(rest) = line.trim().strip_prefix(ORCA_FROM) else {
                continue;
            };
            // `NAME (address) (type) ────`, or `name (type) ────` for a
            // sender on a paired computer.
            let groups: Vec<&str> = rest
                .split('(')
                .skip(1)
                .filter_map(|part| part.split_once(')').map(|(inside, _)| inside))
                .collect();
            let name = if groups.len() >= 2 {
                groups[0].trim()
            } else {
                rest.split(" (").next().unwrap_or("").trim()
            };
            if !name.is_empty() {
                self.orca_peers
                    .entry(name.to_string())
                    .or_default()
                    .received += 1;
            }
        }
    }

    fn orca_sent(&mut self, to: Option<&str>) {
        let to = to
            .map(str::to_string)
            .or_else(|| self.orca_coordinator.clone())
            .unwrap_or_else(|| COORDINATOR.to_string());
        self.orca_peers.entry(to).or_default().sent += 1;
    }
}

/// The subcommand and the words after it of each `orca orchestration` call.
fn orca_calls(commands: &[Vec<String>]) -> Vec<(&str, &[String])> {
    commands
        .iter()
        .filter(|words| {
            !matches!(
                words.first().map(String::as_str),
                Some("echo" | "printf" | "grep" | "rg" | "cat" | "man" | "which" | "#")
            )
        })
        .filter_map(|words| {
            let at = words.windows(2).position(|pair| {
                matches!(
                    pair[0].rsplit('/').next(),
                    Some("orca" | "orca-dev" | "orca-ide")
                ) && pair[1] == "orchestration"
            })?;
            let sub = words.get(at + 2)?;
            Some((sub.as_str(), &words[at + 3..]))
        })
        .collect()
}

fn flag<'a>(words: &'a [String], name: &str) -> Option<&'a str> {
    let at = words.iter().position(|w| w == name)?;
    words.get(at + 1).map(String::as_str)
}

/// Reads one transcript entry.
pub(crate) fn scan_entry(scan: &mut ToolScan, entry: &serde_json::Value) {
    match entry.get("type").and_then(|t| t.as_str()) {
        Some("assistant") => scan_assistant(scan, entry),
        Some("user") => scan_user(scan, entry),
        _ => {}
    }
}

fn scan_assistant(scan: &mut ToolScan, entry: &serde_json::Value) {
    let Some(items) = entry.pointer("/message/content").and_then(|c| c.as_array()) else {
        return;
    };
    for item in items {
        if item.get("type").and_then(|t| t.as_str()) != Some("tool_use") {
            continue;
        }
        let name = item.get("name").and_then(|n| n.as_str()).unwrap_or("");
        let id = item.get("id").and_then(|i| i.as_str());
        // Claude Code names an MCP tool `mcp__<server>__<tool>`.
        let tool = name.rsplit("__").next().unwrap_or(name);
        match tool {
            "t3_thread_send" if name.starts_with("mcp__") => {
                if let Some(thread) = item
                    .pointer("/input/threadId")
                    .and_then(|t| t.as_str())
                    .filter(|t| !t.is_empty())
                {
                    scan.t3_peers.entry(thread.to_string()).or_default().sent += 1;
                }
            }
            "delegate_task" | "t3_thread_launch" if name.starts_with("mcp__") => {
                if let Some(id) = id {
                    scan.pending.insert(id.to_string(), Pending::T3Launch);
                }
            }
            "Bash" => {
                let command = item
                    .pointer("/input/command")
                    .and_then(|c| c.as_str())
                    .unwrap_or("");
                if !command.contains(" orchestration ") {
                    continue;
                }
                let commands = super::agent_messages::simple_commands(command);
                for (sub, words) in orca_calls(&commands) {
                    match sub {
                        "send" => scan.orca_sent(flag(words, "--to")),
                        "ask" => scan.orca_sent(None),
                        "worker-start" | "check" => {
                            if let Some(id) = id {
                                let kind = if sub == "check" {
                                    Pending::OrcaCheck
                                } else {
                                    Pending::OrcaStart
                                };
                                scan.pending.insert(id.to_string(), kind);
                            }
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
}

fn scan_user(scan: &mut ToolScan, entry: &serde_json::Value) {
    match entry.pointer("/message/content") {
        Some(serde_json::Value::String(text)) => scan.received(text),
        Some(serde_json::Value::Array(items)) => {
            for item in items {
                match item.get("type").and_then(|t| t.as_str()) {
                    Some("text") => {
                        if let Some(text) = item.get("text").and_then(|t| t.as_str()) {
                            scan.received(text);
                        }
                    }
                    Some("tool_result") => {
                        let Some(kind) = item
                            .get("tool_use_id")
                            .and_then(|i| i.as_str())
                            .and_then(|id| scan.pending.remove(id))
                        else {
                            continue;
                        };
                        let Some(output) = result_text(entry, item) else {
                            continue;
                        };
                        match kind {
                            Pending::T3Launch => {
                                let Ok(value) =
                                    serde_json::from_str::<serde_json::Value>(output.trim())
                                else {
                                    continue;
                                };
                                let mut threads = Vec::new();
                                strings_under(&value, "childThreadId", &mut threads);
                                strings_under(&value, "threadId", &mut threads);
                                for thread in threads {
                                    if !scan.t3_children.iter().any(|t| t == thread) {
                                        scan.t3_children.push(thread.to_string());
                                    }
                                }
                            }
                            Pending::OrcaStart => {
                                let mut end = output.len().min(MAX_START_TEXT);
                                while !output.is_char_boundary(end) {
                                    end -= 1;
                                }
                                scan.orca_starts.push(output[..end].to_string());
                                if scan.orca_starts.len() > MAX_STARTS {
                                    scan.orca_starts.remove(0);
                                }
                            }
                            Pending::OrcaCheck => scan.checked(&output),
                        }
                    }
                    _ => {}
                }
            }
        }
        _ => {}
    }
}

static THREADS: LazyLock<Mutex<HashMap<(u32, String), Option<String>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// The T3 Code thread of a session's process, from its starting
/// environment. Read once per process.
fn thread_of(session: &Session) -> Option<String> {
    // A Codex session has no pid of its own: its thread's holder has.
    let pid = if session.pid != 0 {
        session.pid
    } else if session.provider == SessionProvider::Codex {
        crate::session::agent_liveness::codex_thread_holder(&session.id)?
    } else {
        return None;
    };
    let mut cache = THREADS.lock().ok()?;
    if cache.len() > 256 {
        cache.clear();
    }
    cache
        // With the session: a pid is used again.
        .entry((pid, session.id.clone()))
        .or_insert_with(|| {
            crate::actions::process_env(pid)
                .get(T3_THREAD_VAR)
                .filter(|t| !t.is_empty())
                .cloned()
        })
        .clone()
}

/// Whether `text` holds `id` as a whole word.
fn names(text: &str, id: &str) -> bool {
    let part = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '-';
    text.match_indices(id).any(|(at, _)| {
        !text[..at].chars().next_back().is_some_and(part)
            && !text[at + id.len()..].chars().next().is_some_and(part)
    })
}

/// Adds the T3 Code and Orca peers to `message_peers` and sets
/// `launched_by` on the sessions a live session started through them.
pub(crate) fn fill<'a>(
    sessions: &mut [Session],
    scan_of: impl Fn(&Session) -> Option<&'a ToolScan>,
) {
    fill_with(sessions, scan_of, thread_of);
}

fn fill_with<'a>(
    sessions: &mut [Session],
    scan_of: impl Fn(&Session) -> Option<&'a ToolScan>,
    thread: impl Fn(&Session) -> Option<String>,
) {
    let used = |s: &Session| {
        scan_of(s).is_some_and(|scan| {
            !(scan.t3_peers.is_empty()
                && scan.t3_children.is_empty()
                && scan.orca_peers.is_empty()
                && scan.orca_starts.is_empty()
                && scan.orca_own.is_none())
        })
    };
    if !sessions.iter().any(used) {
        return;
    }
    let threads: Vec<Option<String>> = sessions.iter().map(&thread).collect();
    let dispatches: Vec<Option<&str>> = sessions
        .iter()
        .map(|s| scan_of(s).and_then(|scan| scan.orca_own.as_deref()))
        .collect();
    // The one other live session for which `is` holds.
    let only = |from: usize, is: &dyn Fn(usize) -> bool| -> Option<usize> {
        let mut found = (0..sessions.len()).filter(|j| *j != from && is(*j));
        let first = found.next()?;
        found.next().is_none().then_some(first)
    };
    // The coordinator of each Orca worker: the session whose `worker-start`
    // result names the worker's dispatch id.
    let coordinator_of: Vec<Option<usize>> = (0..sessions.len())
        .map(|j| {
            let id = dispatches[j]?;
            only(j, &|i| {
                scan_of(&sessions[i])
                    .is_some_and(|scan| scan.orca_starts.iter().any(|text| names(text, id)))
            })
        })
        .collect();

    let mut peers_of: Vec<Vec<MessagePeer>> = Vec::new();
    let mut launcher_of: Vec<Option<usize>> = coordinator_of.clone();
    for (i, s) in sessions.iter().enumerate() {
        let Some(scan) = scan_of(s) else {
            peers_of.push(Vec::new());
            continue;
        };
        let key = |j: usize| sessions[j].session_key.clone();
        let mut peers: Vec<MessagePeer> = Vec::new();
        for (id, count) in &scan.t3_peers {
            peers.push(MessagePeer {
                name: id.clone(),
                session_key: only(i, &|j| threads[j].as_deref() == Some(id)).map(key),
                label: None,
                sent: count.sent,
                received: count.received,
            });
        }
        for (name, count) in &scan.orca_peers {
            let session = if Some(name) == scan.orca_coordinator.as_ref() {
                coordinator_of[i]
            } else {
                name.strip_prefix("dispatch:")
                    .and_then(|id| only(i, &|j| dispatches[j] == Some(id)))
            };
            peers.push(MessagePeer {
                name: name.clone(),
                session_key: session.map(key),
                label: None,
                sent: count.sent,
                received: count.received,
            });
        }
        peers_of.push(peers);
        for child in &scan.t3_children {
            if let Some(j) = only(i, &|j| threads[j].as_deref() == Some(child)) {
                // Two launchers of one session: no link.
                launcher_of[j] = match launcher_of[j] {
                    None => Some(i),
                    Some(known) if known == i => Some(i),
                    Some(_) => Some(usize::MAX),
                };
            }
        }
    }
    let launchers: Vec<Option<(SessionProvider, String)>> = launcher_of
        .iter()
        .map(|l| {
            l.filter(|i| *i != usize::MAX)
                .map(|i| (sessions[i].provider, sessions[i].id.clone()))
        })
        .collect();
    for ((s, peers), launcher) in sessions.iter_mut().zip(peers_of).zip(launchers) {
        if !peers.is_empty() {
            s.message_peers.extend(peers);
            s.message_peers.sort_by(|a, b| {
                (b.sent + b.received)
                    .cmp(&(a.sent + a.received))
                    .then_with(|| a.name.cmp(&b.name))
            });
        }
        // What the process's environment says stays unless it was only
        // inferred.
        let replace = s.launched_by.as_ref().is_none_or(|l| l.inferred);
        if let (true, Some((provider, session_id))) = (replace, launcher) {
            s.launched_by = Some(LaunchedBy {
                provider,
                session_id,
                inferred: false,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scanned(lines: &[serde_json::Value]) -> ToolScan {
        let mut scan = ToolScan::default();
        for line in lines {
            let text = line.to_string();
            assert!(wants(&text, &scan), "the line filter drops {text}");
            scan_entry(&mut scan, line);
        }
        scan
    }

    fn user(text: &str) -> serde_json::Value {
        serde_json::json!({ "type": "user", "message": { "role": "user", "content": text } })
    }

    fn call(id: &str, name: &str, input: serde_json::Value) -> serde_json::Value {
        serde_json::json!({
            "type": "assistant",
            "message": { "content": [{ "type": "tool_use", "id": id, "name": name, "input": input }] }
        })
    }

    fn bash(id: &str, command: &str) -> serde_json::Value {
        call(id, "Bash", serde_json::json!({ "command": command }))
    }

    fn result(id: &str, content: &str) -> serde_json::Value {
        serde_json::json!({
            "type": "user",
            "message": { "role": "user", "content": [{ "type": "tool_result", "tool_use_id": id, "content": content }] }
        })
    }

    fn brief(dispatch: &str) -> String {
        format!(
            "{ORCA_LEAD}\n\n<pasted_content id=\"1\">\n{ORCA_BRIEF} You are a dispatched worker.\nYour coordinator receives mail you send with no recipient.\nYour task ID is: task_9\n\n  orca orchestration send --from term_w --type worker_done --subject '<short status>' --task-id task_9 --dispatch-id {dispatch}\n\n=== TASK ===\nfix the tests"
        )
    }

    fn session(id: &str) -> Session {
        let provider = SessionProvider::ClaudeCode;
        let mut s = Session::fixture(id, crate::session::SessionStatus::Working);
        s.provider = provider;
        s.session_key = crate::session::SessionIdentity::new(provider, id.to_string()).key();
        s
    }

    #[test]
    fn reads_t3_code_messages_and_launches() {
        let scan = scanned(&[
            user("[T3 Code: the agent in T3 thread \"thr_parent\" sent this message, not the user.]\n\nplease review"),
            user("[T3 Code: the agent in T3 thread \"thr_far\" on linked environment \"box\" sent this message, not the user.]\n\nhi"),
            // Not from an agent: no thread to count.
            user("[T3 Code: scheduled task \"nightly\" sent this prompt, not the user typing in this chat.]\n\nrun"),
            call("a", "mcp__t3-code__t3_thread_send", serde_json::json!({ "environmentId": "local", "threadId": "thr_parent", "message": "done" })),
            call("b", "mcp__t3-code__delegate_task", serde_json::json!({ "task": "write tests" })),
            result("b", "{\"taskId\":\"n1\",\"childThreadId\":\"thr_child\",\"status\":\"starting\"}"),
        ]);
        assert_eq!(
            scan.t3_peers.get("thr_parent"),
            Some(&Count {
                sent: 1,
                received: 1
            })
        );
        assert_eq!(scan.t3_peers.get("thr_far").map(|c| c.received), Some(1));
        assert_eq!(scan.t3_peers.len(), 2);
        assert_eq!(scan.t3_children, vec!["thr_child".to_string()]);
    }

    #[test]
    fn a_quoted_t3_note_is_not_a_message() {
        let scan = scanned(&[user(
            "what does [T3 Code: the agent in T3 thread \"x\" sent this message mean?",
        )]);
        assert!(scan.t3_peers.is_empty());
    }

    #[test]
    fn reads_an_orca_worker_brief_and_its_mail() {
        let scan = scanned(&[
            user(&brief("disp_42")),
            bash("a", "orca orchestration ask --from term_w --question 'which branch?'"),
            bash("b", "orca orchestration check --terminal term_w"),
            result("b", "\n--- Orchestration Messages (1) ---\n──── From: TERM_C (term_c) (status) ────\nSubject: answer\nmain\n────────────\n---\n"),
            bash("c", "orca orchestration send --from term_w --type worker_done --subject 'done' --body 'x' --task-id task_9 --dispatch-id disp_42"),
        ]);
        assert_eq!(scan.orca_own.as_deref(), Some("disp_42"));
        assert_eq!(
            scan.orca_peers.get(COORDINATOR),
            Some(&Count {
                sent: 2,
                received: 1
            })
        );
        assert_eq!(scan.orca_peers.get("term_c").map(|c| c.received), Some(1));
    }

    #[test]
    fn reads_what_an_orca_coordinator_ran() {
        let scan = scanned(&[
            bash("a", "orca orchestration worker-start --environment local --spec 'fix the tests' --worktree current --agent claude"),
            result("a", "Worker disp_42 [ready] for task_9"),
            bash("b", "orca orchestration send --to dispatch:disp_42 --subject 'more' --body 'also lint'"),
            bash("c", "echo orca orchestration send --to nobody"),
        ]);
        assert_eq!(scan.orca_starts.len(), 1);
        assert_eq!(
            scan.orca_peers.get("dispatch:disp_42").map(|c| c.sent),
            Some(1)
        );
        assert_eq!(scan.orca_peers.len(), 1);
    }

    #[test]
    fn ties_an_orca_worker_to_the_session_that_started_it() {
        let coordinator = scanned(&[
            bash(
                "a",
                "orca orchestration worker-start --spec 'fix' --worktree current --agent claude",
            ),
            result("a", "Worker disp_42 [ready] for task_9"),
            bash(
                "b",
                "orca orchestration send --to dispatch:disp_42 --subject 's' --body 'b'",
            ),
        ]);
        let worker = scanned(&[user(&brief("disp_42"))]);
        // Another worker, whose id only starts alike.
        let other = scanned(&[user(&brief("disp_420"))]);
        let mut sessions = vec![session("c"), session("w"), session("o")];
        let scans = [&coordinator, &worker, &other];
        let ids: Vec<String> = sessions.iter().map(|s| s.id.clone()).collect();
        fill_with(
            &mut sessions,
            |s| ids.iter().position(|id| *id == s.id).map(|i| scans[i]),
            |_| None,
        );
        assert_eq!(
            sessions[1]
                .launched_by
                .as_ref()
                .map(|l| l.session_id.as_str()),
            Some("c")
        );
        assert!(sessions[2].launched_by.is_none());
        assert_eq!(
            sessions[0].message_peers[0].session_key.as_ref(),
            Some(&sessions[1].session_key)
        );
        assert_eq!(
            sessions[1].message_peers[0].session_key.as_ref(),
            Some(&sessions[0].session_key)
        );
    }

    #[test]
    fn ties_a_t3_thread_to_its_live_session() {
        let parent = scanned(&[
            call(
                "b",
                "mcp__t3-code__t3_thread_launch",
                serde_json::json!({ "threads": [] }),
            ),
            result("b", "{\"threads\":[{\"threadId\":\"thr_child\"}]}"),
            call(
                "a",
                "mcp__t3-code__t3_thread_send",
                serde_json::json!({ "threadId": "thr_child", "message": "go" }),
            ),
        ]);
        let child = scanned(&[user(
            "[T3 Code: the agent in T3 thread \"thr_parent\" sent this message, not the user.]\n\ngo",
        )]);
        let mut sessions = vec![session("p"), session("k")];
        let scans = [&parent, &child];
        let ids: Vec<String> = sessions.iter().map(|s| s.id.clone()).collect();
        fill_with(
            &mut sessions,
            |s| ids.iter().position(|id| *id == s.id).map(|i| scans[i]),
            |s| {
                Some(
                    if s.id == "p" {
                        "thr_parent"
                    } else {
                        "thr_child"
                    }
                    .to_string(),
                )
            },
        );
        assert_eq!(
            sessions[1]
                .launched_by
                .as_ref()
                .map(|l| l.session_id.as_str()),
            Some("p")
        );
        assert_eq!(
            sessions[0].message_peers[0].session_key.as_ref(),
            Some(&sessions[1].session_key)
        );
        assert_eq!(
            sessions[1].message_peers[0].session_key.as_ref(),
            Some(&sessions[0].session_key)
        );
    }
}
