//! Agent messages and agent launches that live Claude Code transcripts
//! record, for the tree view.
//!
//! - Messages. A sent message is a `SendMessage` tool call; its `to` names
//!   the peer (a teammate name, or another session). A received one is a
//!   user turn holding `<teammate-message teammate_id="…">` (from a
//!   teammate) or `<cross-session-message from-session="…" from-name="…">`
//!   (from another session). Teammate messages carry names only, so a peer
//!   is tied to a session only when a live session answers to that name
//!   (a teammate of the same team) or the message names the session.
//! - Launches. A Bash tool call that runs `codex exec` (or `codex e`), with
//!   the transcript's working folder and time. A live Codex session that
//!   `session::launched_by` could not tie to its launcher (its process was
//!   detached, or is gone) is tied to the one live Claude Code session whose
//!   launch matches its folder, start time and prompt. Such a link is
//!   marked `inferred`: the records do not say it.
//!
//! Each transcript is read once and then only what was appended.

use super::enrichment::Session;
use super::launched_by::LaunchedBy;
use super::SessionProvider;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};

/// A launch may start its Codex session this long after the command.
const LAUNCH_WINDOW_MS: i64 = 120_000;
/// How much of a Codex session's first prompt must appear in the command.
const PROMPT_PREFIX_CHARS: usize = 40;
/// Most bytes read from one transcript in one pass.
const READ_LIMIT: u64 = 64 << 20;

/// One peer of a session's agent messages.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MessagePeer {
    /// The name the messages carry.
    pub name: String,
    /// `provider:id` of the peer's live session, when one is known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_key: Option<String>,
    /// Messages this session sent to the peer.
    pub sent: u32,
    /// Messages this session received from the peer.
    pub received: u32,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct PeerCount {
    /// A session ID the messages give (`from-session`).
    session_id: Option<String>,
    sent: u32,
    received: u32,
}

/// A `codex exec` a Bash tool call ran.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Launch {
    at_ms: i64,
    cwd: String,
    command: String,
}

/// What one transcript recorded, up to `len` bytes.
#[derive(Debug, Default)]
struct Scan {
    len: u64,
    peers: BTreeMap<String, PeerCount>,
    launches: Vec<Launch>,
}

static SCANS: LazyLock<Mutex<HashMap<PathBuf, Scan>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// Reads what was appended to `path` since the last pass (whole lines only).
/// A file that got shorter is read again from the start.
fn update(path: &Path, scan: &mut Scan) {
    let Ok(mut file) = std::fs::File::open(path) else {
        return;
    };
    let Ok(meta) = file.metadata() else {
        return;
    };
    if meta.len() < scan.len {
        *scan = Scan::default();
    }
    if meta.len() == scan.len {
        return;
    }
    if file.seek(SeekFrom::Start(scan.len)).is_err() {
        return;
    }
    let mut bytes = Vec::new();
    if file
        .take(READ_LIMIT.min(meta.len() - scan.len))
        .read_to_end(&mut bytes)
        .is_err()
    {
        return;
    }
    let Some(end) = bytes.iter().rposition(|b| *b == b'\n') else {
        return;
    };
    let text = String::from_utf8_lossy(&bytes[..=end]);
    scan_lines(scan, &text);
    scan.len += end as u64 + 1;
}

/// Adds the messages and launches of complete transcript lines.
fn scan_lines(scan: &mut Scan, text: &str) {
    for line in text.lines() {
        // Cheap filter before parsing: most lines are neither.
        if !(line.contains("SendMessage")
            || line.contains("teammate-message")
            || line.contains("cross-session-message")
            || line.contains("codex"))
        {
            continue;
        }
        let Ok(entry) = serde_json::from_str::<serde_json::Value>(line) else {
            continue;
        };
        match entry.get("type").and_then(|t| t.as_str()) {
            Some("assistant") => scan_assistant(scan, &entry),
            Some("user") => scan_user(scan, &entry),
            _ => {}
        }
    }
}

fn scan_assistant(scan: &mut Scan, entry: &serde_json::Value) {
    let Some(items) = entry.pointer("/message/content").and_then(|c| c.as_array()) else {
        return;
    };
    for item in items {
        if item.get("type").and_then(|t| t.as_str()) != Some("tool_use") {
            continue;
        }
        let input = item.get("input");
        match item.get("name").and_then(|n| n.as_str()) {
            Some("SendMessage") => {
                let to = input
                    .and_then(|i| i.get("to").or_else(|| i.get("recipient")))
                    .and_then(|t| t.as_str())
                    .map(str::trim)
                    .unwrap_or("");
                // `*` is a broadcast to the whole team, not one peer.
                if !to.is_empty() && to != "*" {
                    scan.peers.entry(to.to_string()).or_default().sent += 1;
                }
            }
            Some("Bash") => {
                let command = input
                    .and_then(|i| i.get("command"))
                    .and_then(|c| c.as_str())
                    .unwrap_or("");
                if runs_codex_exec(command) {
                    let at_ms = entry
                        .get("timestamp")
                        .and_then(|t| t.as_str())
                        .and_then(|t| chrono::DateTime::parse_from_rfc3339(t).ok())
                        .map(|t| t.timestamp_millis());
                    let cwd = entry.get("cwd").and_then(|c| c.as_str());
                    if let (Some(at_ms), Some(cwd)) = (at_ms, cwd) {
                        scan.launches.push(Launch {
                            at_ms,
                            cwd: cwd.to_string(),
                            command: command.to_string(),
                        });
                    }
                }
            }
            _ => {}
        }
    }
}

fn scan_user(scan: &mut Scan, entry: &serde_json::Value) {
    let content = entry.pointer("/message/content");
    let mut texts: Vec<&str> = Vec::new();
    match content {
        Some(serde_json::Value::String(text)) => texts.push(text),
        Some(serde_json::Value::Array(items)) => {
            texts.extend(
                items
                    .iter()
                    .filter(|i| i.get("type").and_then(|t| t.as_str()) == Some("text"))
                    .filter_map(|i| i.get("text").and_then(|t| t.as_str())),
            );
        }
        _ => {}
    }
    for text in texts {
        for tag in tags(text, "<teammate-message") {
            if let Some(name) = attr(tag, "teammate_id").filter(|n| !n.is_empty()) {
                scan.peers.entry(name).or_default().received += 1;
            }
        }
        for tag in tags(text, "<cross-session-message") {
            let session = attr(tag, "from-session").filter(|s| !s.is_empty());
            let name = attr(tag, "from-name")
                .or_else(|| attr(tag, "from"))
                .filter(|n| !n.is_empty())
                .or_else(|| session.clone());
            if let Some(name) = name {
                let peer = scan.peers.entry(name).or_default();
                peer.received += 1;
                if session.is_some() {
                    peer.session_id = session;
                }
            }
        }
    }
}

/// The opening tags (up to `>`) of `prefix` in `text`.
fn tags<'a>(text: &'a str, prefix: &'a str) -> impl Iterator<Item = &'a str> + 'a {
    text.match_indices(prefix).filter_map(move |(at, _)| {
        let rest = &text[at + prefix.len()..];
        // `<teammate-message>` without attributes, or a longer tag name.
        if !rest.starts_with(char::is_whitespace) {
            return None;
        }
        rest.find('>').map(|end| &rest[..end])
    })
}

/// `name="value"` in a tag.
fn attr(tag: &str, name: &str) -> Option<String> {
    let mut from = 0;
    while let Some(at) = tag[from..].find(name) {
        let start = from + at;
        let before = tag[..start].chars().next_back();
        let rest = &tag[start + name.len()..];
        if before.is_some_and(char::is_whitespace) {
            if let Some(value) = rest.strip_prefix("=\"") {
                return value.find('"').map(|end| value[..end].to_string());
            }
        }
        from = start + name.len();
    }
    None
}

/// Whether a shell command runs `codex exec` (or its alias `codex e`).
fn runs_codex_exec(command: &str) -> bool {
    let words: Vec<&str> = command.split_whitespace().collect();
    words
        .windows(2)
        .any(|pair| pair[0].rsplit('/').next() == Some("codex") && matches!(pair[1], "exec" | "e"))
}

/// `path` without a trailing slash, for comparing working folders.
fn folder(path: &str) -> &str {
    let trimmed = path.trim_end_matches('/');
    if trimmed.is_empty() {
        path
    } else {
        trimmed
    }
}

/// Whether `launch` can have started a Codex session with this folder,
/// start time and first prompt.
fn launch_matches(launch: &Launch, cwd: &str, started_ms: i64, first_prompt: &str) -> bool {
    if folder(&launch.cwd) != folder(cwd) {
        return false;
    }
    if started_ms < launch.at_ms || started_ms - launch.at_ms > LAUNCH_WINDOW_MS {
        return false;
    }
    let prompt: String = first_prompt
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(PROMPT_PREFIX_CHARS)
        .collect();
    if prompt.is_empty() {
        return false;
    }
    let command = launch
        .command
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    command.contains(&prompt)
}

/// Set `message_peers` on the live Claude Code sessions, and an inferred
/// `launched_by` on the live Codex sessions no process tied to a launcher.
pub(crate) fn fill(sessions: &mut [Session]) {
    let Ok(mut scans) = SCANS.lock() else {
        return;
    };
    let live: HashSet<PathBuf> = sessions
        .iter()
        .filter(|s| s.provider == SessionProvider::ClaudeCode)
        .filter_map(|s| s.transcript_path.clone())
        .collect();
    scans.retain(|path, _| live.contains(path));
    for path in &live {
        update(path, scans.entry(path.clone()).or_default());
    }
    apply(sessions, &scans);
}

fn apply(sessions: &mut [Session], scans: &HashMap<PathBuf, Scan>) {
    let scan_of = |s: &Session| -> Option<&Scan> {
        if s.provider != SessionProvider::ClaudeCode {
            return None;
        }
        s.transcript_path.as_ref().and_then(|p| scans.get(p))
    };

    // Messages.
    let keys: HashMap<String, String> = sessions
        .iter()
        .map(|s| (s.id.clone(), s.session_key.clone()))
        .collect();
    // Teammates by (team, name).
    let teammates: HashMap<(String, String), String> = sessions
        .iter()
        .filter_map(|s| {
            let t = s.teammate.as_ref()?;
            Some((
                (t.team_name.clone(), t.agent_name.clone()),
                s.session_key.clone(),
            ))
        })
        .collect();
    let mut peers_of: Vec<Vec<MessagePeer>> = Vec::with_capacity(sessions.len());
    for s in sessions.iter() {
        let Some(scan) = scan_of(s) else {
            peers_of.push(Vec::new());
            continue;
        };
        // The team this session leads or is in.
        let team = s
            .teammate
            .as_ref()
            .map(|t| t.team_name.clone())
            .unwrap_or_else(|| format!("session-{}", s.id.chars().take(8).collect::<String>()));
        let mut peers: Vec<MessagePeer> = scan
            .peers
            .iter()
            .map(|(name, count)| {
                let by_id = count
                    .session_id
                    .as_deref()
                    .map(|id| id.strip_prefix("local_").unwrap_or(id))
                    .and_then(|id| keys.get(id).cloned());
                let session_key = by_id
                    .or_else(|| teammates.get(&(team.clone(), name.clone())).cloned())
                    .filter(|key| *key != s.session_key);
                MessagePeer {
                    name: name.clone(),
                    session_key,
                    sent: count.sent,
                    received: count.received,
                }
            })
            .collect();
        peers.sort_by(|a, b| {
            (b.sent + b.received)
                .cmp(&(a.sent + a.received))
                .then_with(|| a.name.cmp(&b.name))
        });
        peers_of.push(peers);
    }

    // Inferred launches: (claude session id, launches).
    let launchers: Vec<(String, &Scan)> = sessions
        .iter()
        .filter_map(|s| Some((s.id.clone(), scan_of(s)?)))
        .filter(|(_, scan)| !scan.launches.is_empty())
        .collect();
    for (s, peers) in sessions.iter_mut().zip(peers_of) {
        s.message_peers = peers;
        if s.provider != SessionProvider::Codex || s.launched_by.is_some() {
            continue;
        }
        let Some(started_ms) = s.started_at_ms else {
            continue;
        };
        let matches: Vec<&String> = launchers
            .iter()
            .filter(|(_, scan)| {
                scan.launches
                    .iter()
                    .any(|l| launch_matches(l, &s.project_path, started_ms, &s.first_prompt))
            })
            .map(|(id, _)| id)
            .collect();
        // Only one launcher: two sessions that ran the same command in the
        // same folder at the same time cannot be told apart.
        if let [id] = matches.as_slice() {
            s.launched_by = Some(LaunchedBy {
                provider: SessionProvider::ClaudeCode,
                session_id: (*id).clone(),
                inferred: true,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::SessionStatus;

    const T0: &str = "2026-03-10T15:00:00.000Z";

    fn t0_ms() -> i64 {
        chrono::DateTime::parse_from_rfc3339(T0)
            .unwrap()
            .timestamp_millis()
    }

    fn send(to: &str) -> String {
        serde_json::json!({
            "type": "assistant", "timestamp": T0, "cwd": "/p",
            "message": { "content": [{ "type": "tool_use", "name": "SendMessage", "input": { "to": to, "message": "hi" } }] }
        })
        .to_string()
    }

    fn bash(command: &str, cwd: &str) -> String {
        serde_json::json!({
            "type": "assistant", "timestamp": T0, "cwd": cwd,
            "message": { "content": [{ "type": "tool_use", "name": "Bash", "input": { "command": command } }] }
        })
        .to_string()
    }

    fn user(text: &str) -> String {
        serde_json::json!({ "type": "user", "message": { "content": text } }).to_string()
    }

    fn scanned(lines: &[String]) -> Scan {
        let mut scan = Scan::default();
        scan_lines(&mut scan, &(lines.join("\n") + "\n"));
        scan
    }

    #[test]
    fn counts_sent_and_received_messages_by_peer() {
        let scan = scanned(&[
            send("reviewer"),
            send("reviewer"),
            send("*"),
            user("<teammate-message teammate_id=\"reviewer\" color=\"blue\" summary=\"done\">ok</teammate-message>"),
            user("<teammate-message teammate_id=\"tester\">a</teammate-message> and <teammate-message teammate_id=\"tester\">b</teammate-message>"),
            user("<cross-session-message from=\"x\" from-session=\"local_abc\" hop-chain=\"h\" from-name=\"other\">hey</cross-session-message>"),
        ]);
        let reviewer = &scan.peers["reviewer"];
        assert_eq!((reviewer.sent, reviewer.received), (2, 1));
        assert_eq!(scan.peers["tester"].received, 2);
        assert_eq!(scan.peers["other"].session_id.as_deref(), Some("local_abc"));
        assert!(!scan.peers.contains_key("*"), "a broadcast names no peer");
    }

    #[test]
    fn a_tag_inside_a_longer_word_or_without_attributes_is_not_a_message() {
        let scan = scanned(&[user(
            "<teammate-messages teammate_id=\"a\"> <teammate-message>x",
        )]);
        assert!(scan.peers.is_empty());
    }

    #[test]
    fn finds_codex_exec_launches() {
        assert!(runs_codex_exec("codex exec \"fix it\""));
        assert!(runs_codex_exec("cd web && /opt/bin/codex e 'fix it'"));
        assert!(!runs_codex_exec("codex --help"));
        assert!(!runs_codex_exec("echo codexexec"));
        let scan = scanned(&[bash("codex exec 'Run clippy and fix the warnings'", "/p/")]);
        assert_eq!(scan.launches.len(), 1);
        assert_eq!(scan.launches[0].at_ms, t0_ms());
    }

    fn launch(command: &str) -> Launch {
        Launch {
            at_ms: t0_ms(),
            cwd: "/p".into(),
            command: command.into(),
        }
    }

    #[test]
    fn a_launch_matches_folder_time_and_prompt() {
        let l = launch("codex exec 'Run clippy and fix   the warnings' --full-auto");
        let p = "Run clippy and fix the warnings";
        assert!(launch_matches(&l, "/p/", t0_ms() + 3_000, p));
        assert!(
            !launch_matches(&l, "/q", t0_ms() + 3_000, p),
            "other folder"
        );
        assert!(!launch_matches(&l, "/p", t0_ms() - 1, p), "started before");
        assert!(
            !launch_matches(&l, "/p", t0_ms() + LAUNCH_WINDOW_MS + 1, p),
            "too late"
        );
        assert!(
            !launch_matches(&l, "/p", t0_ms() + 3_000, "Something else"),
            "other prompt"
        );
        assert!(
            !launch_matches(&l, "/p", t0_ms() + 3_000, ""),
            "no prompt to compare"
        );
    }

    fn claude(id: &str, path: &str) -> Session {
        let mut s = Session::fixture(id, SessionStatus::Working);
        s.session_key = format!("claudeCode:{id}");
        s.transcript_path = Some(PathBuf::from(path));
        s
    }

    fn codex(id: &str) -> Session {
        let mut s = Session::fixture(id, SessionStatus::Working);
        s.provider = SessionProvider::Codex;
        s.session_key = format!("codex:{id}");
        s.project_path = "/p".into();
        s.started_at_ms = Some(t0_ms() + 2_000);
        s.first_prompt = "Run clippy and fix the warnings".into();
        s
    }

    #[test]
    fn ties_peers_to_sessions_and_infers_a_unique_launcher() {
        let mut lead = claude("0b6c1f0e-lead", "/t/lead.jsonl");
        let mut mate = claude("mate", "/t/mate.jsonl");
        mate.teammate = Some(crate::session::teammates::TeammateLink {
            agent_name: "reviewer".into(),
            team_name: "session-0b6c1f0e".into(),
            lead_session_id: lead.id.clone(),
            agent_type: None,
        });
        let other = claude("abc", "/t/other.jsonl");
        lead.launched_by = None;
        let mut sessions = vec![lead, mate, other, codex("t1")];
        let mut scans = HashMap::new();
        scans.insert(
            PathBuf::from("/t/lead.jsonl"),
            scanned(&[
                send("reviewer"),
                send("tester"),
                user("<cross-session-message from-session=\"local_abc\" from-name=\"other\">x</cross-session-message>"),
                bash("codex exec 'Run clippy and fix the warnings'", "/p"),
            ]),
        );
        apply(&mut sessions, &scans);
        let peers = &sessions[0].message_peers;
        let key = |name: &str| {
            peers
                .iter()
                .find(|p| p.name == name)
                .unwrap()
                .session_key
                .clone()
        };
        assert_eq!(
            key("reviewer"),
            Some("claudeCode:mate".into()),
            "a teammate of the team"
        );
        assert_eq!(key("tester"), None, "a name only");
        assert_eq!(
            key("other"),
            Some("claudeCode:abc".into()),
            "the session the message names"
        );
        let link = sessions[3].launched_by.clone().unwrap();
        assert_eq!(link.key(), "claudeCode:0b6c1f0e-lead");
        assert!(link.inferred);

        // Two sessions ran the same command: no guess.
        let mut sessions = vec![
            claude("a", "/t/a.jsonl"),
            claude("b", "/t/b.jsonl"),
            codex("t1"),
        ];
        let mut scans = HashMap::new();
        for p in ["/t/a.jsonl", "/t/b.jsonl"] {
            scans.insert(
                PathBuf::from(p),
                scanned(&[bash("codex exec 'Run clippy and fix the warnings'", "/p")]),
            );
        }
        apply(&mut sessions, &scans);
        assert_eq!(sessions[2].launched_by, None);
    }

    #[test]
    fn reads_only_what_was_appended() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("t.jsonl");
        std::fs::write(&path, send("a") + "\n" + &send("a")[..10]).unwrap();
        let mut scan = Scan::default();
        update(&path, &mut scan);
        assert_eq!(scan.peers["a"].sent, 1, "a partial line waits");
        let mut f = std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap();
        std::io::Write::write_all(&mut f, (send("a")[10..].to_string() + "\n").as_bytes()).unwrap();
        update(&path, &mut scan);
        assert_eq!(scan.peers["a"].sent, 2);
        std::fs::write(&path, send("b") + "\n").unwrap();
        update(&path, &mut scan);
        assert!(
            !scan.peers.contains_key("a"),
            "a shorter file is read again"
        );
        assert_eq!(scan.peers["b"].sent, 1);
    }
}
