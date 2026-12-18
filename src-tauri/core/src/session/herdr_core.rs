//! Agent messages and launches made through Herdr Core (`hc`), rebuilt from
//! what live Claude Code transcripts record.
//!
//! Herdr Core runs each agent in a terminal with an address (`t7`, `t2b`)
//! and often a name. Three things reach a transcript:
//!
//! - A received message. `hc send` types the text into the recipient's
//!   terminal wrapped as `<hc from="t7 review">…</hc>` (the name is left
//!   out when the sender has none). It is a user turn, or a
//!   `queued_command` attachment when it arrived while the agent was busy.
//!   Claude Code may wrap a pasted one in `<pasted_content …>`.
//! - A sent message: a Bash tool call that runs `hc send <target> …`, the
//!   target being an address or a name.
//! - A launch: a Bash tool call that runs `hc run …`, whose result holds one
//!   JSON line per started terminal with its `address`, its `name` and
//!   `parent`, the address of the terminal that ran the command. So a
//!   session learns its children's addresses and its own.
//!
//! No record names an agent session, so an address is tied to a session
//! only while that session is live: by `HC_TERMINAL_ID` in its process's
//! starting environment, or by the `parent` its own `hc run` results gave.
//! An address no live session answers to stays a name.
//!
//! Formats: herdr-core 0.1.23 (`notes.rs`, `api/run.rs`) and real records
//! of that version.

use super::enrichment::Session;
use super::launched_by::LaunchedBy;
use super::SessionProvider;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{LazyLock, Mutex};

/// The variable Herdr Core sets on every program it starts: its address.
const TERMINAL_VAR: &str = "HC_TERMINAL_ID";
/// The socket of the core that runs the terminal. Two cores number their
/// terminals alike, so the socket tells their addresses apart.
const SOCKET_VAR: &str = "HC_TERMINAL_SOCKET";
/// A session may have started this long before the `hc run` that started
/// its terminal is recorded (clock and write order), and this long after.
const START_BEFORE_MS: i64 = 60_000;
const START_AFTER_MS: i64 = 600_000;

/// One peer of a session's Herdr Core messages.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct HcPeer {
    pub address: Option<String>,
    pub name: Option<String>,
    pub sent: u32,
    pub received: u32,
}

/// A terminal an `hc run` of this session started.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct HcChild {
    pub address: String,
    pub at_ms: i64,
}

/// What one transcript recorded of Herdr Core.
#[derive(Debug, Default, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct HcScan {
    /// Peers by address, or by name while no address is known for it.
    pub peers: BTreeMap<String, HcPeer>,
    /// The newest launch of each address.
    pub children: Vec<HcChild>,
    /// This session's own address, from the newest `hc run` result.
    pub own: Option<String>,
    /// `hc run` tool calls whose result has not been read yet, with the
    /// time of the call.
    pending: HashMap<String, i64>,
    /// Addresses by terminal name.
    names: HashMap<String, String>,
}

/// Whether a transcript line can hold something this module reads.
pub(crate) fn wants(line: &str, scan: &HcScan) -> bool {
    line.contains("<hc from=")
        || line.contains("hc send")
        || line.contains("hc run")
        || (!scan.pending.is_empty() && line.contains("tool_result"))
}

/// A terminal address: `t`, digits, then lowercase letters (`t7`, `t2cw`).
fn is_address(word: &str) -> bool {
    let Some(rest) = word.strip_prefix('t') else {
        return false;
    };
    let digits = rest.chars().take_while(char::is_ascii_digit).count();
    digits > 0 && rest[digits..].chars().all(|c| c.is_ascii_lowercase())
}

/// An address on another machine: `box/t7`.
fn is_remote_address(word: &str) -> bool {
    word.rsplit_once('/')
        .is_some_and(|(host, address)| !host.is_empty() && is_address(address))
}

impl HcScan {
    /// The peer with this address or name. A peer first known by name moves
    /// to its address once a record gives both.
    fn peer(&mut self, address: Option<&str>, name: Option<&str>) -> &mut HcPeer {
        if let (Some(address), Some(name)) = (address, name) {
            self.names.insert(name.to_string(), address.to_string());
            // A name can look like another terminal's address: keep that one.
            let by_name = self.peers.get(name).is_some_and(|p| p.address.is_none());
            if let Some(by_name) = by_name.then(|| self.peers.remove(name)).flatten() {
                let peer = self.peers.entry(address.to_string()).or_default();
                peer.sent += by_name.sent;
                peer.received += by_name.received;
            }
        }
        let address = address
            .map(str::to_string)
            .or_else(|| name.and_then(|n| self.names.get(n).cloned()));
        let key = address.clone().or_else(|| name.map(str::to_string));
        let peer = self.peers.entry(key.unwrap_or_default()).or_default();
        if address.is_some() {
            peer.address = address;
        }
        if let Some(name) = name {
            peer.name = Some(name.to_string());
        }
        peer
    }

    fn received(&mut self, text: &str) {
        for tag in super::agent_messages::tags(text, "<hc") {
            let Some(from) = super::agent_messages::attr(tag, "from") else {
                continue;
            };
            let (address, name) = match from.trim().split_once(char::is_whitespace) {
                Some((address, name)) => (address, Some(name.trim()).filter(|n| !n.is_empty())),
                None => (from.trim(), None),
            };
            // Prose that quotes the tag has no address in it.
            if !(is_address(address) || is_remote_address(address)) {
                continue;
            }
            self.peer(Some(address), name).received += 1;
        }
    }

    fn sent(&mut self, target: &str) {
        if is_address(target) || is_remote_address(target) {
            self.peer(Some(target), None).sent += 1;
        } else {
            self.peer(None, Some(target)).sent += 1;
        }
    }

    /// The terminals an `hc run` result lists: JSON lines with an
    /// `address`. `hc get` prints a `pid` too and is not a launch.
    fn started(&mut self, output: &str, at_ms: i64) {
        for line in output.lines().map(str::trim) {
            if !(line.starts_with('{') && line.contains("\"address\"")) {
                continue;
            }
            let Ok(row) = serde_json::from_str::<serde_json::Value>(line) else {
                continue;
            };
            let text = |key: &str| row.get(key).and_then(|v| v.as_str()).map(str::trim);
            let Some(address) = text("address").filter(|a| is_address(a)) else {
                continue;
            };
            if row.get("pid").is_some() {
                continue;
            }
            if let Some(name) = text("name").filter(|n| !n.is_empty()) {
                self.peer(Some(address), Some(name));
                self.peers.retain(|_, p| p.sent + p.received > 0);
            }
            if let Some(parent) = text("parent").filter(|p| is_address(p)) {
                self.own = Some(parent.to_string());
            }
            self.children.retain(|c| c.address != address);
            self.children.push(HcChild {
                address: address.to_string(),
                at_ms,
            });
        }
    }
}

/// The words after `hc <subcommand>` in each simple command of a line.
fn hc_calls<'a>(commands: &'a [Vec<String>], subcommand: &str) -> Vec<&'a [String]> {
    commands
        .iter()
        // A command that only prints or searches the words runs no `hc`.
        .filter(|words| {
            !matches!(
                words.first().map(String::as_str),
                Some("echo" | "printf" | "grep" | "rg" | "cat" | "man" | "which" | "#")
            )
        })
        .filter_map(|words| {
            let at = words.windows(2).position(|pair| {
                pair[0].rsplit('/').next() == Some("hc") && pair[1] == subcommand
            })?;
            Some(&words[at + 2..])
        })
        .collect()
}

fn timestamp_ms(entry: &serde_json::Value) -> Option<i64> {
    entry
        .get("timestamp")
        .and_then(|t| t.as_str())
        .and_then(|t| chrono::DateTime::parse_from_rfc3339(t).ok())
        .map(|t| t.timestamp_millis())
}

/// The output a `tool_result` item recorded. A call the REPL made records
/// its output only in `toolUseResult.stdout`.
pub(super) fn result_text(entry: &serde_json::Value, item: &serde_json::Value) -> Option<String> {
    let stdout = entry
        .pointer("/toolUseResult/stdout")
        .and_then(|s| s.as_str())
        .filter(|s| !s.is_empty());
    let content = match item.get("content") {
        Some(serde_json::Value::String(text)) => Some(text.clone()),
        Some(serde_json::Value::Array(parts)) => Some(
            parts
                .iter()
                .filter_map(|p| p.get("text").and_then(|t| t.as_str()))
                .collect::<Vec<_>>()
                .join("\n"),
        ),
        _ => None,
    };
    stdout.map(str::to_string).or(content)
}

/// Reads one transcript entry.
pub(crate) fn scan_entry(scan: &mut HcScan, entry: &serde_json::Value) {
    match entry.get("type").and_then(|t| t.as_str()) {
        Some("assistant") => scan_assistant(scan, entry),
        Some("user") => scan_user(scan, entry),
        Some("attachment") => {
            let attachment = entry.get("attachment");
            let queued = attachment
                .and_then(|a| a.get("type"))
                .and_then(|t| t.as_str())
                == Some("queued_command");
            if let Some(prompt) = attachment
                .filter(|_| queued)
                .and_then(|a| a.get("prompt"))
                .and_then(|p| p.as_str())
            {
                scan.received(prompt);
            }
        }
        _ => {}
    }
}

fn scan_assistant(scan: &mut HcScan, entry: &serde_json::Value) {
    let Some(items) = entry.pointer("/message/content").and_then(|c| c.as_array()) else {
        return;
    };
    for item in items {
        if item.get("type").and_then(|t| t.as_str()) != Some("tool_use")
            || item.get("name").and_then(|n| n.as_str()) != Some("Bash")
        {
            continue;
        }
        let command = item
            .pointer("/input/command")
            .and_then(|c| c.as_str())
            .unwrap_or("");
        if !command.contains("hc ") {
            continue;
        }
        let commands = super::agent_messages::simple_commands(command);
        for words in hc_calls(&commands, "send") {
            // Options come first and take no value (`--force`, `--wait`).
            if let Some(target) = words.iter().find(|w| !w.starts_with('-')) {
                scan.sent(target);
            }
        }
        if !hc_calls(&commands, "run").is_empty() {
            if let (Some(id), Some(at_ms)) =
                (item.get("id").and_then(|i| i.as_str()), timestamp_ms(entry))
            {
                scan.pending.insert(id.to_string(), at_ms);
            }
        }
    }
}

fn scan_user(scan: &mut HcScan, entry: &serde_json::Value) {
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
                        let Some(at_ms) = item
                            .get("tool_use_id")
                            .and_then(|i| i.as_str())
                            .and_then(|id| scan.pending.remove(id))
                        else {
                            continue;
                        };
                        if let Some(output) = result_text(entry, item) {
                            scan.started(&output, at_ms);
                        }
                    }
                    _ => {}
                }
            }
        }
        _ => {}
    }
}

/// The Herdr Core terminal a process runs in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Terminal {
    pub address: String,
    pub socket: Option<String>,
}

static TERMINALS: LazyLock<Mutex<HashMap<(u32, String), Option<Terminal>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// The terminal of a session's process, from its starting environment.
/// Read once per process.
fn terminal_of(session: &Session) -> Option<Terminal> {
    let pid = if session.pid != 0 {
        session.pid
    } else if session.provider == SessionProvider::Codex {
        crate::session::agent_liveness::codex_thread_holder(&session.id)?
    } else {
        return None;
    };
    let mut cache = TERMINALS.lock().ok()?;
    cache
        // With the session: a pid is used again.
        .entry((pid, session.id.clone()))
        .or_insert_with(|| {
            let env = crate::actions::process_env(pid);
            let address = env.get(TERMINAL_VAR).filter(|a| is_address(a))?.clone();
            Some(Terminal {
                address,
                socket: env.get(SOCKET_VAR).filter(|s| !s.is_empty()).cloned(),
            })
        })
        .clone()
}

/// Forget the processes that are gone.
fn forget_gone(sessions: &[Session]) {
    if let Ok(mut cache) = TERMINALS.lock() {
        let live: HashSet<u32> = sessions.iter().map(|s| s.pid).collect();
        // A Codex holder's pid is no session's pid: keep the cache small
        // instead of exact.
        if cache.len() > 4 * (live.len() + 8) {
            cache.clear();
        }
    }
}

/// Adds the Herdr Core peers to `message_peers` and sets `launched_by` on
/// the sessions an `hc run` of a live session started.
pub(crate) fn fill<'a>(sessions: &mut [Session], scan_of: impl Fn(&Session) -> Option<&'a HcScan>) {
    forget_gone(sessions);
    fill_with(sessions, scan_of, terminal_of);
}

fn fill_with<'a>(
    sessions: &mut [Session],
    scan_of: impl Fn(&Session) -> Option<&'a HcScan>,
    terminal: impl Fn(&Session) -> Option<Terminal>,
) {
    if sessions.iter().all(|s| scan_of(s).is_none()) {
        return;
    }
    // Each live session's own terminal: its process's, else the one its
    // own `hc run` results named.
    let own: Vec<Option<Terminal>> = sessions
        .iter()
        .map(|s| {
            terminal(s).or_else(|| {
                scan_of(s)?.own.clone().map(|address| Terminal {
                    address,
                    socket: None,
                })
            })
        })
        .collect();
    // The one live session at `address`, seen from the session at `from`.
    // Terminals of two cores share addresses: a known other socket rules a
    // session out, and two candidates name none.
    let at = |address: &str, from: usize| -> Option<usize> {
        let mut found = own.iter().enumerate().filter(|(i, t)| {
            *i != from
                && t.as_ref().is_some_and(|t| {
                    t.address == address
                        && match (
                            &t.socket,
                            own[from].as_ref().and_then(|o| o.socket.as_ref()),
                        ) {
                            (Some(a), Some(b)) => a == b,
                            _ => true,
                        }
                })
        });
        let first = found.next()?.0;
        found.next().is_none().then_some(first)
    };

    let mut peers_of: Vec<Vec<super::agent_messages::MessagePeer>> = Vec::new();
    let mut launcher_of: Vec<Option<usize>> = vec![None; sessions.len()];
    for (i, s) in sessions.iter().enumerate() {
        let Some(scan) = scan_of(s) else {
            peers_of.push(Vec::new());
            continue;
        };
        peers_of.push(
            scan.peers
                .values()
                .filter(|p| p.sent + p.received > 0)
                .map(|p| {
                    let session_key = p
                        .address
                        .as_deref()
                        .and_then(|address| at(address, i))
                        .map(|j| sessions[j].session_key.clone());
                    super::agent_messages::MessagePeer {
                        name: p
                            .name
                            .clone()
                            .or_else(|| p.address.clone())
                            .unwrap_or_default(),
                        session_key,
                        label: None,
                        sent: p.sent,
                        received: p.received,
                    }
                })
                .collect(),
        );
        for child in &scan.children {
            let Some(j) = at(&child.address, i) else {
                continue;
            };
            let in_time = sessions[j].started_at_ms.is_some_and(|started| {
                started >= child.at_ms - START_BEFORE_MS && started <= child.at_ms + START_AFTER_MS
            });
            if in_time {
                // Two launchers of one session: no link.
                launcher_of[j] = match launcher_of[j] {
                    None => Some(i),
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
        // What the process's environment says (or a command match) stays
        // unless it was only inferred.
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

    const T0: &str = "2026-11-26T09:54:50.354Z";

    fn t0_ms() -> i64 {
        chrono::DateTime::parse_from_rfc3339(T0)
            .unwrap()
            .timestamp_millis()
    }

    fn scanned(lines: &[serde_json::Value]) -> HcScan {
        let mut scan = HcScan::default();
        for line in lines {
            let text = line.to_string();
            assert!(wants(&text, &scan), "the line filter drops {text}");
            scan_entry(&mut scan, line);
        }
        scan
    }

    fn user(text: &str) -> serde_json::Value {
        serde_json::json!({ "type": "user", "timestamp": T0, "message": { "role": "user", "content": text } })
    }

    fn bash(id: &str, command: &str) -> serde_json::Value {
        serde_json::json!({
            "type": "assistant", "timestamp": T0,
            "message": { "content": [{ "type": "tool_use", "id": id, "name": "Bash", "input": { "command": command } }] }
        })
    }

    fn result(id: &str, content: &str, stdout: &str) -> serde_json::Value {
        serde_json::json!({
            "type": "user", "timestamp": T0,
            "message": { "role": "user", "content": [{ "type": "tool_result", "tool_use_id": id, "content": content, "is_error": false }] },
            "toolUseResult": { "stdout": stdout, "stderr": "" }
        })
    }

    #[test]
    fn reads_the_sender_of_a_received_message() {
        let scan = scanned(&[
            user("<hc from=\"t2b lead\">[msg 081006f7 · from lead · kind request]\nplease review</hc>"),
            // Pasted by Claude Code, two in one turn.
            user("\n\n<pasted_content id=\"1\">\n<hc from=\"t75 tests\">a</hc>\n</pasted_content id=\"1\">\n\n\n<pasted_content id=\"2\">\n<hc from=\"t2b lead\">b</hc>\n</pasted_content id=\"2\">\n"),
            // Without a name.
            user("<hc from=\"t14j\">c</hc>"),
            // Arrived while the agent was busy.
            serde_json::json!({
                "type": "attachment", "timestamp": T0,
                "attachment": { "type": "queued_command", "prompt": "<hc from=\"t2b lead\">d</hc>", "commandMode": "prompt" },
                "rendered": [{ "content": "<system-reminder>\n<hc from=\"t2b lead\">d</hc>\n</system-reminder>" }]
            }),
        ]);
        let lead = &scan.peers["t2b"];
        assert_eq!((lead.name.as_deref(), lead.received), (Some("lead"), 3));
        assert_eq!(scan.peers["t75"].received, 1);
        assert_eq!(
            (
                scan.peers["t14j"].name.as_deref(),
                scan.peers["t14j"].received
            ),
            (None, 1)
        );
    }

    #[test]
    fn the_queue_records_of_a_message_are_not_counted_again() {
        let mut scan = HcScan::default();
        for operation in ["enqueue", "remove"] {
            scan_entry(
                &mut scan,
                &serde_json::json!({ "type": "queue-operation", "operation": operation, "content": "<hc from=\"t2b lead\">d</hc>" }),
            );
        }
        assert!(scan.peers.is_empty());
    }

    #[test]
    fn prose_that_quotes_the_tag_is_not_a_message() {
        let scan = scanned(&[user(
            "the tag looks like <hc from=\"tN name\">text</hc> or <hc from=\"review\">",
        )]);
        assert!(scan.peers.is_empty());
    }

    #[test]
    fn a_message_from_another_machine_keeps_its_host() {
        let scan = scanned(&[user("<hc from=\"box/t7 deploy\">frozen</hc>")]);
        assert_eq!(scan.peers["box/t7"].name.as_deref(), Some("deploy"));
    }

    #[test]
    fn counts_sent_messages_by_address_and_by_name() {
        let scan = scanned(&[
            bash("a", "hc send t16d 'done' 2>&1 | tail -1"),
            bash("b", "cd /p && hc send --force review 'again'"),
            bash("c", "/Users/u/.local/bin/hc send review \"and again\""),
            bash("d", "echo hc send nobody"),
        ]);
        assert_eq!(scan.peers["t16d"].sent, 1);
        assert_eq!(scan.peers["review"].sent, 2);
        assert!(!scan.peers.contains_key("nobody"));
    }

    #[test]
    fn a_name_joins_its_address_once_a_record_gives_both() {
        let scan = scanned(&[
            bash("a", "hc send review 'start'"),
            user("<hc from=\"t7 review\">ok</hc>"),
            bash("b", "hc send review 'thanks'"),
            bash("c", "hc send t7 'bye'"),
        ]);
        assert_eq!(scan.peers.len(), 1);
        let review = &scan.peers["t7"];
        assert_eq!((review.sent, review.received), (3, 1));
        assert_eq!(review.name.as_deref(), Some("review"));
    }

    #[test]
    fn an_hc_run_result_gives_the_children_and_the_own_address() {
        let two = "note\n{\"address\": \"t2p\", \"agent\": \"claude\", \"cwd\": \"/p\", \"name\": \"a\", \"parent\": \"t2b\", \"state\": \"live\", \"turn\": 0}\n\n{\"address\": \"t2q\", \"agent\": \"claude\", \"cwd\": \"/p\", \"name\": \"b\", \"parent\": \"t2b\", \"state\": \"live\", \"turn\": 0}\n";
        let scan = scanned(&[
            bash("a", "hc run --bg --json --name a --cwd /p -- claude ; hc run --bg --json --name b --cwd /p -- claude"),
            result("a", two, two),
            // A call the REPL made: the output is in `toolUseResult` only.
            bash("b", "hc run --bg --name c --cwd /p -- codex 'review it' && echo ok"),
            result("b", "", "{\"address\": \"t16j\", \"agent\": \"codex\", \"cwd\": \"/p\", \"name\": \"c\", \"parent\": \"t2b\", \"state\": \"live\", \"turn\": 0}\nok"),
        ]);
        assert_eq!(scan.own.as_deref(), Some("t2b"));
        let addresses: Vec<&str> = scan.children.iter().map(|c| c.address.as_str()).collect();
        assert_eq!(addresses, ["t2p", "t2q", "t16j"]);
        assert_eq!(scan.children[0].at_ms, t0_ms());
        assert!(scan.peers.is_empty(), "a launch alone is no message");
        assert!(scan.pending.is_empty());
    }

    #[test]
    fn a_name_an_hc_run_gave_resolves_a_later_send() {
        let scan = scanned(&[
            bash("a", "hc run --bg --name review -- codex 'x'"),
            result(
                "a",
                "{\"address\": \"t7\", \"name\": \"review\", \"parent\": \"t3\"}",
                "",
            ),
            bash("b", "hc send review 'status?'"),
        ]);
        assert_eq!(scan.peers["t7"].sent, 1);
    }

    #[test]
    fn other_json_output_is_not_a_launch() {
        let scan = scanned(&[
            bash("a", "hc run --bg -- zsh; hc get t9"),
            result("a", "{\"address\": \"t9\", \"pid\": 1, \"parent\": \"t1\", \"name\": \"x\"}\n{\"error\":{\"kind\":\"needs_target\"}}", ""),
        ]);
        // The result of a command that ran no `hc run`.
        let mut scan = scan;
        scan_entry(&mut scan, &bash("b", "cat notes.json"));
        scan_entry(
            &mut scan,
            &result("b", "{\"address\": \"t5\", \"parent\": \"t1\"}", ""),
        );
        assert!(scan.children.is_empty());
        assert_eq!(scan.own, None);
    }

    fn session(id: &str, provider: SessionProvider, started_ms: i64) -> Session {
        let mut s = Session::fixture(id, crate::session::SessionStatus::Working);
        s.provider = provider;
        s.session_key = crate::session::SessionIdentity::new(provider, id.to_string()).key();
        s.started_at_ms = Some(started_ms);
        s
    }

    fn terminal(address: &str, socket: Option<&str>) -> Option<Terminal> {
        Some(Terminal {
            address: address.into(),
            socket: socket.map(str::to_string),
        })
    }

    fn lead_scan() -> HcScan {
        scanned(&[
            bash("a", "hc run --bg --name review -- codex 'x'"),
            result(
                "a",
                "{\"address\": \"t7\", \"name\": \"review\", \"parent\": \"t3\"}",
                "",
            ),
            bash("b", "hc send review 'status?'"),
            user("<hc from=\"t7 review\">done</hc>"),
            user("<hc from=\"box/t2 deploy\">frozen</hc>"),
        ])
    }

    #[test]
    fn ties_a_child_and_its_messages_to_the_live_session_at_the_address() {
        let scan = lead_scan();
        let mut sessions = vec![
            session("lead", SessionProvider::ClaudeCode, t0_ms() - 3_600_000),
            session("thread", SessionProvider::Codex, t0_ms() + 2_000),
            session("other", SessionProvider::ClaudeCode, t0_ms()),
        ];
        fill_with(
            &mut sessions,
            |s| (s.id == "lead").then_some(&scan),
            |s| match s.id.as_str() {
                "thread" => terminal("t7", Some("/s/a")),
                _ => None,
            },
        );
        assert_eq!(
            sessions[1].launched_by,
            Some(LaunchedBy {
                provider: SessionProvider::ClaudeCode,
                session_id: "lead".into(),
                inferred: false
            })
        );
        assert_eq!(sessions[2].launched_by, None);
        let peers = &sessions[0].message_peers;
        assert_eq!(peers.len(), 2);
        assert_eq!(peers[0].name, "review");
        assert_eq!(peers[0].session_key.as_deref(), Some("codex:thread"));
        assert_eq!((peers[0].sent, peers[0].received), (1, 1));
        assert_eq!(
            (peers[1].name.as_str(), peers[1].session_key.as_deref()),
            ("deploy", None)
        );
    }

    #[test]
    fn an_address_of_another_core_or_another_time_is_not_the_child() {
        let scan = lead_scan();
        let run =
            |child: Session, child_terminal: Option<Terminal>, lead_terminal: Option<Terminal>| {
                let mut sessions = vec![session("lead", SessionProvider::ClaudeCode, 0), child];
                fill_with(
                    &mut sessions,
                    |s| (s.id == "lead").then_some(&scan),
                    |s| {
                        if s.id == "lead" {
                            lead_terminal.clone()
                        } else {
                            child_terminal.clone()
                        }
                    },
                );
                sessions.remove(1)
            };
        let child = || session("thread", SessionProvider::Codex, t0_ms() + 2_000);
        // The same address in another core.
        let other_core = run(
            child(),
            terminal("t7", Some("/s/b")),
            terminal("t3", Some("/s/a")),
        );
        assert_eq!(other_core.launched_by, None);
        // A session that took the address long after the launch.
        let late = run(
            session(
                "thread",
                SessionProvider::Codex,
                t0_ms() + START_AFTER_MS + 1,
            ),
            terminal("t7", None),
            None,
        );
        assert_eq!(late.launched_by, None);
        // No address known for the session.
        assert_eq!(run(child(), None, None).launched_by, None);
    }

    #[test]
    fn two_live_sessions_at_one_address_name_none() {
        let scan = lead_scan();
        let mut sessions = vec![
            session("lead", SessionProvider::ClaudeCode, 0),
            session("one", SessionProvider::Codex, t0_ms()),
            session("two", SessionProvider::Codex, t0_ms()),
        ];
        fill_with(
            &mut sessions,
            |s| (s.id == "lead").then_some(&scan),
            |s| (s.id != "lead").then(|| terminal("t7", None)).flatten(),
        );
        assert_eq!(sessions[1].launched_by, None);
        assert_eq!(sessions[0].message_peers[0].session_key, None);
    }

    #[test]
    fn a_recorded_launch_replaces_an_inferred_one_only() {
        let scan = lead_scan();
        let fill = |before: Option<LaunchedBy>| {
            let mut child = session("thread", SessionProvider::Codex, t0_ms());
            child.launched_by = before;
            let mut sessions = vec![session("lead", SessionProvider::ClaudeCode, 0), child];
            fill_with(
                &mut sessions,
                |s| (s.id == "lead").then_some(&scan),
                |s| (s.id == "thread").then(|| terminal("t7", None)).flatten(),
            );
            sessions.remove(1).launched_by.unwrap()
        };
        let link = |id: &str, inferred| LaunchedBy {
            provider: SessionProvider::ClaudeCode,
            session_id: id.into(),
            inferred,
        };
        assert_eq!(fill(Some(link("guess", true))), link("lead", false));
        assert_eq!(fill(Some(link("env", false))), link("env", false));
    }

    #[test]
    fn a_session_learns_its_own_address_from_its_hc_run_results() {
        // `worker` ran an `hc run` itself, so its transcript names its own
        // address (t7) although its process's environment was not read.
        let lead = lead_scan();
        let worker = scanned(&[
            bash("a", "hc run --bg -- zsh"),
            result("a", "{\"address\": \"t9\", \"parent\": \"t7\"}", ""),
        ]);
        let mut sessions = vec![
            session("lead", SessionProvider::ClaudeCode, 0),
            session("worker", SessionProvider::ClaudeCode, t0_ms()),
        ];
        fill_with(
            &mut sessions,
            |s| Some(if s.id == "lead" { &lead } else { &worker }),
            |_| None,
        );
        assert_eq!(
            sessions[1]
                .launched_by
                .as_ref()
                .map(|l| l.session_id.as_str()),
            Some("lead")
        );
        assert_eq!(
            sessions[0].message_peers[0].session_key.as_deref(),
            Some("claudeCode:worker")
        );
    }
}
