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
//!   its time and the folder Codex starts in: the transcript's working
//!   folder, changed by a `cd` earlier in the command (`cd web && codex
//!   exec …`) and by Codex's own `-C`/`--cd`. A live Codex session that
//!   `session::launched_by` could not tie to its launcher (its process was
//!   detached, or is gone) is tied to the one live Claude Code session whose
//!   launch matches its folder, start time and prompt. Such a link is
//!   marked `inferred`: the records do not say it.
//!
//! - Names. A peer named by an agent ID (a `SendMessage` to a background
//!   subagent) is given the subagent's description from its
//!   `subagents/agent-<id>.meta.json`, when the file is there.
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
    /// A readable name when `name` is an agent ID: the subagent's
    /// description (or type) from its meta file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// Messages this session sent to the peer.
    pub sent: u32,
    /// Messages this session received from the peer.
    pub received: u32,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
struct PeerCount {
    /// A session ID the messages give (`from-session`).
    session_id: Option<String>,
    /// The subagent's description, when the name is a subagent's ID.
    label: Option<String>,
    sent: u32,
    received: u32,
}

/// A `codex exec` a Bash tool call ran.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Launch {
    at_ms: i64,
    cwd: String,
    command: String,
}

/// What one transcript recorded, up to `len` bytes.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Scan {
    len: u64,
    peers: BTreeMap<String, PeerCount>,
    launches: Vec<Launch>,
    /// What it recorded of Herdr Core (`session::herdr_core`).
    hc: super::herdr_core::HcScan,
    /// What it recorded of T3 Code and Orca (`session::orchestrators`).
    tools: super::orchestrators::ToolScan,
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
        // One line longer than a whole read: skip it rather than read it
        // again on every pass.
        if bytes.len() as u64 >= READ_LIMIT {
            scan.len += bytes.len() as u64;
        }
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
            || line.contains("codex")
            || super::herdr_core::wants(line, &scan.hc)
            || super::orchestrators::wants(line, &scan.tools))
        {
            continue;
        }
        let Ok(entry) = serde_json::from_str::<serde_json::Value>(line) else {
            continue;
        };
        super::herdr_core::scan_entry(&mut scan.hc, &entry);
        super::orchestrators::scan_entry(&mut scan.tools, &entry);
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
                let cwd = entry.get("cwd").and_then(|c| c.as_str());
                if let Some(cwd) = cwd.and_then(|cwd| codex_exec_folder(command, cwd)) {
                    let at_ms = entry
                        .get("timestamp")
                        .and_then(|t| t.as_str())
                        .and_then(|t| chrono::DateTime::parse_from_rfc3339(t).ok())
                        .map(|t| t.timestamp_millis());
                    if let Some(at_ms) = at_ms {
                        scan.launches.push(Launch {
                            at_ms,
                            cwd,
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
pub(super) fn tags<'a>(text: &'a str, prefix: &'a str) -> impl Iterator<Item = &'a str> + 'a {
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
pub(super) fn attr(tag: &str, name: &str) -> Option<String> {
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

/// The simple commands of a shell command line, as words with their
/// quotes removed. Split at `&&`, `||`, `;`, `|`, `&`, newlines and
/// parentheses outside quotes (so `(codex exec …)` and `$(…)` are
/// commands of their own). Not a shell: no expansion, and a heredoc's body
/// is read as words, which only matters after the command that reads it.
pub(super) fn simple_commands(line: &str) -> Vec<Vec<String>> {
    let mut commands = Vec::new();
    let mut words: Vec<String> = Vec::new();
    let mut word = String::new();
    let mut in_word = false;
    let mut chars = line.chars().peekable();
    let end_word = |word: &mut String, in_word: &mut bool, words: &mut Vec<String>| {
        if *in_word {
            words.push(std::mem::take(word));
            *in_word = false;
        }
    };
    while let Some(c) = chars.next() {
        match c {
            '\'' => {
                in_word = true;
                for c in chars.by_ref() {
                    if c == '\'' {
                        break;
                    }
                    word.push(c);
                }
            }
            '"' => {
                in_word = true;
                while let Some(c) = chars.next() {
                    match c {
                        '"' => break,
                        '\\' => {
                            if let Some(next) = chars.next() {
                                word.push(next);
                            }
                        }
                        _ => word.push(c),
                    }
                }
            }
            '\\' => {
                if let Some(next) = chars.next() {
                    if next != '\n' {
                        in_word = true;
                        word.push(next);
                    }
                }
            }
            '&' | '|' | ';' | '\n' | '(' | ')' | '`' => {
                end_word(&mut word, &mut in_word, &mut words);
                if !words.is_empty() {
                    commands.push(std::mem::take(&mut words));
                }
            }
            '$' if chars.peek() == Some(&'(') => {}
            c if c.is_whitespace() => end_word(&mut word, &mut in_word, &mut words),
            c => {
                in_word = true;
                word.push(c);
            }
        }
    }
    end_word(&mut word, &mut in_word, &mut words);
    if !words.is_empty() {
        commands.push(words);
    }
    commands
}

/// `dir` joined with `to` (absolute, `~/…` or relative), `.` and `..`
/// resolved by name.
fn change_dir(dir: &Path, to: &str) -> PathBuf {
    let target = if to == "~" || to.starts_with("~/") {
        match dirs::home_dir() {
            Some(home) => home.join(to.trim_start_matches('~').trim_start_matches('/')),
            None => return dir.to_path_buf(),
        }
    } else {
        dir.join(to)
    };
    let mut out = PathBuf::new();
    for part in target.components() {
        match part {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                out.pop();
            }
            other => out.push(other),
        }
    }
    out
}

/// The folder a `codex exec` (or `codex e`) in `command` starts in, when
/// the command runs one: `cwd`, changed by each `cd <dir>` before it and by
/// Codex's `-C`/`--cd <dir>`. `None` when the command runs no `codex exec`.
fn codex_exec_folder(command: &str, cwd: &str) -> Option<String> {
    let mut dir = PathBuf::from(cwd);
    for words in simple_commands(command) {
        if matches!(words.first().map(String::as_str), Some("cd" | "pushd")) {
            let to = words
                .get(1)
                .map(String::as_str)
                .filter(|to| *to != "-" && !to.starts_with('-'));
            dir = match to {
                Some(to) => change_dir(&dir, to),
                None if words.len() == 1 => dirs::home_dir().unwrap_or(dir),
                None => dir,
            };
            continue;
        }
        // `codex exec …`, also behind `env A=1`, `nohup`, `timeout 60`.
        let Some(at) = words.windows(2).position(|pair| {
            pair[0].rsplit('/').next() == Some("codex") && matches!(pair[1].as_str(), "exec" | "e")
        }) else {
            continue;
        };
        let mut rest = words[at + 2..].iter();
        while let Some(word) = rest.next() {
            // Options come before the prompt; stop at a heredoc or stdin.
            if word == "-" || word.starts_with('<') {
                break;
            }
            if let Some(to) = word.strip_prefix("--cd=") {
                dir = change_dir(&dir, to);
            } else if word == "-C" || word == "--cd" {
                if let Some(to) = rest.next() {
                    dir = change_dir(&dir, to);
                }
            }
        }
        return Some(dir.to_string_lossy().into_owned());
    }
    None
}

/// Whether a shell command runs `codex exec` (or its alias `codex e`).
#[cfg(test)]
fn runs_codex_exec(command: &str) -> bool {
    codex_exec_folder(command, "/").is_some()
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
    seed_scans_from_store(&mut scans, &live);
    for path in &live {
        let scan = scans.entry(path.clone()).or_default();
        let before = scan.len;
        update(path, scan);
        if scan.len != before {
            super::scan_store::mark_dirty();
        }
        label_subagents(path, scan);
    }
    apply(sessions, &scans);
    super::herdr_core::fill(sessions, |s| {
        (s.provider == SessionProvider::ClaudeCode)
            .then(|| s.transcript_path.as_ref().and_then(|p| scans.get(p)))
            .flatten()
            .map(|scan| &scan.hc)
    });
    super::orchestrators::fill(sessions, |s| {
        (s.provider == SessionProvider::ClaudeCode)
            .then(|| s.transcript_path.as_ref().and_then(|p| scans.get(p)))
            .flatten()
            .map(|scan| &scan.tools)
    });
}

// ── Kept between CLI runs ───────────────────────────────────────────

/// Name of this cache's section in `session::scan_store`. The number is the
/// version of what a [`Scan`] holds, with its Herdr Core, T3 Code and Orca
/// parts: bump it when one of them reads something else from a line.
pub(crate) const STORE_SECTION: &str = "claudeAgentMessages.v1";

/// A [`Scan`] as the store writes it, with what tells a later process that
/// the file is still the one the scan read: its identity, and hashes of
/// the first and last 64 KB of the part the scan read
/// (`cache::prefix_guard_words`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct StoredScan {
    identity: u64,
    guard: Vec<u64>,
    scan: Scan,
}

/// The identity of the file at `path` and the guard of its first `len`
/// bytes. `None` when the file is shorter than `len`, has no identity, or
/// cannot be read.
fn scan_anchor(path: &Path, len: u64) -> Option<(u64, Vec<u64>)> {
    let file = std::fs::File::open(path).ok()?;
    let version = super::cache::FileVersion::from_metadata(&file.metadata().ok()?).ok()?;
    if version.identity == 0 {
        return None;
    }
    Some((
        version.identity,
        super::cache::prefix_guard_words(&file, len)?,
    ))
}

fn stored_scans(scans: &HashMap<PathBuf, Scan>) -> Vec<(PathBuf, StoredScan)> {
    let mut stored: Vec<(PathBuf, StoredScan)> = scans
        .iter()
        .filter(|(_, scan)| scan.len > 0)
        .filter_map(|(path, scan)| {
            let (identity, guard) = scan_anchor(path, scan.len)?;
            Some((
                path.clone(),
                StoredScan {
                    identity,
                    guard,
                    scan: scan.clone(),
                },
            ))
        })
        .collect();
    stored.sort_by(|a, b| a.0.cmp(&b.0));
    stored
}

/// Puts the stored scans of `live` transcripts that are still the same
/// file into `scans`, for the ones it has no scan of.
fn seed_scans(
    scans: &mut HashMap<PathBuf, Scan>,
    stored: Vec<(PathBuf, StoredScan)>,
    live: &HashSet<PathBuf>,
) {
    for (path, stored) in stored {
        if !live.contains(&path) || scans.contains_key(&path) {
            continue;
        }
        if scan_anchor(&path, stored.scan.len) == Some((stored.identity, stored.guard)) {
            scans.insert(path, stored.scan);
        }
    }
}

/// This cache's section for the store. `None` when the cache cannot be read.
pub(crate) fn stored_section() -> Option<serde_json::Value> {
    let scans = SCANS.lock().ok()?;
    serde_json::to_value(stored_scans(&scans)).ok()
}

/// Starts the cache from the stored section, once per process.
fn seed_scans_from_store(scans: &mut HashMap<PathBuf, Scan>, live: &HashSet<PathBuf>) {
    static SEEDED: std::sync::Once = std::sync::Once::new();
    SEEDED.call_once(|| {
        if let Some(stored) = super::scan_store::take_section(STORE_SECTION) {
            seed_scans(scans, stored, live);
        }
    });
}

/// Whether `name` can be an agent ID (and a file name part): letters,
/// digits, `-` and `_` only, with a digit in it.
fn looks_like_agent_id(name: &str) -> bool {
    name.len() >= 8
        && name.len() <= 64
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        && name.chars().any(|c| c.is_ascii_digit())
}

/// Names the peers whose name is an ID of one of the transcript's
/// subagents (`<transcript stem>/subagents/agent-<id>.meta.json`). A peer
/// is looked up until its file is found.
fn label_subagents(transcript: &Path, scan: &mut Scan) {
    let (Some(parent), Some(stem)) = (transcript.parent(), transcript.file_stem()) else {
        return;
    };
    let dir = parent.join(stem).join("subagents");
    for (name, peer) in scan.peers.iter_mut() {
        if peer.label.is_some() || peer.session_id.is_some() || !looks_like_agent_id(name) {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(dir.join(format!("agent-{name}.meta.json"))) else {
            continue;
        };
        let Ok(meta) = serde_json::from_str::<serde_json::Value>(&text) else {
            continue;
        };
        peer.label = ["name", "description", "agentType"]
            .iter()
            .filter_map(|key| meta.get(*key).and_then(|v| v.as_str()))
            .map(str::trim)
            .find(|v| !v.is_empty())
            .map(str::to_string);
    }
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
                    label: count.label.clone(),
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
    fn a_launch_starts_in_the_folder_the_command_moves_to() {
        let f = |c: &str| codex_exec_folder(c, "/w/repo");
        assert_eq!(f("codex exec 'go'").as_deref(), Some("/w/repo"));
        assert_eq!(
            f("cd web && codex exec 'go'").as_deref(),
            Some("/w/repo/web")
        );
        assert_eq!(f("cd /tmp/x; codex e go").as_deref(), Some("/tmp/x"));
        assert_eq!(
            f("cd \"/a b/c\" && codex exec go").as_deref(),
            Some("/a b/c")
        );
        assert_eq!(
            f("cd .. && cd other && codex exec go").as_deref(),
            Some("/w/other")
        );
        assert_eq!(
            f("(cd web && codex exec go)").as_deref(),
            Some("/w/repo/web")
        );
        assert_eq!(f("out=$(codex exec go)").as_deref(), Some("/w/repo"));
        assert_eq!(f("(codex exec go &)").as_deref(), Some("/w/repo"));
        assert_eq!(
            f("FOO=1 codex exec -C sub go").as_deref(),
            Some("/w/repo/sub")
        );
        assert_eq!(f("codex exec --cd=/abs go").as_deref(), Some("/abs"));
        assert_eq!(
            f("cd web && codex exec --cd ../api go").as_deref(),
            Some("/w/repo/api")
        );
        assert_eq!(
            f("nohup codex exec go > out.log 2>&1 &").as_deref(),
            Some("/w/repo")
        );
        assert_eq!(
            f("echo 'cd x && codex exec go'"),
            None,
            "quoted text is one word"
        );
        assert_eq!(f("codex --help"), None);
        // The Bash call's folder before the `cd`, the Codex session's after.
        let scan = scanned(&[bash(
            "cd web && codex exec 'Run clippy and fix the warnings'",
            "/p",
        )]);
        assert_eq!(scan.launches[0].cwd, "/p/web");
        assert!(launch_matches(
            &scan.launches[0],
            "/p/web",
            t0_ms() + 1_000,
            "Run clippy and fix the warnings"
        ));
    }

    #[test]
    fn a_peer_named_by_a_subagent_id_gets_its_description() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("lead.jsonl");
        std::fs::write(
            &path,
            [send("a299cf8d41e2"), send("reviewer"), send("a0000000000x")].join("\n") + "\n",
        )
        .unwrap();
        let subagents = dir.path().join("lead").join("subagents");
        std::fs::create_dir_all(&subagents).unwrap();
        std::fs::write(
            subagents.join("agent-a299cf8d41e2.meta.json"),
            r#"{"agentType":"Explore","description":"Find every caller of useRows"}"#,
        )
        .unwrap();
        let mut scan = Scan::default();
        update(&path, &mut scan);
        label_subagents(&path, &mut scan);
        assert_eq!(
            scan.peers["a299cf8d41e2"].label.as_deref(),
            Some("Find every caller of useRows")
        );
        assert_eq!(scan.peers["reviewer"].label, None, "a name is not an ID");
        assert_eq!(scan.peers["a0000000000x"].label, None, "no meta file");
        assert!(!looks_like_agent_id("../../etc"));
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

#[cfg(test)]
mod store_tests {
    use super::*;

    fn send(to: &str) -> String {
        serde_json::json!({
            "type": "assistant", "timestamp": "2026-12-18T10:00:00.000Z", "cwd": "/p",
            "message": { "content": [{ "type": "tool_use", "name": "SendMessage", "input": { "to": to, "message": "hi" } }] }
        })
        .to_string()
    }

    #[test]
    fn a_stored_scan_is_used_for_the_same_file_and_goes_on_from_its_end() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("s1.jsonl");
        std::fs::write(&path, format!("{}\n", send("worker-1"))).unwrap();
        let mut scan = Scan::default();
        update(&path, &mut scan);
        assert_eq!(scan.peers["worker-1"].sent, 1);
        let scans = HashMap::from([(path.clone(), scan.clone())]);

        let text = serde_json::to_string(&stored_scans(&scans)).unwrap();
        let stored = || -> Vec<(PathBuf, StoredScan)> { serde_json::from_str(&text).unwrap() };
        assert_eq!(stored().len(), 1);
        let live = HashSet::from([path.clone()]);

        // Not live: left out.
        let mut later = HashMap::new();
        seed_scans(&mut later, stored(), &HashSet::new());
        assert!(later.is_empty());

        // The file gained a line: the scan reads only that.
        let mut file = std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap();
        std::io::Write::write_all(&mut file, format!("{}\n", send("worker-1")).as_bytes()).unwrap();
        drop(file);
        seed_scans(&mut later, stored(), &live);
        assert_eq!(later[&path], scan);
        update(&path, later.get_mut(&path).unwrap());
        assert_eq!(later[&path].peers["worker-1"].sent, 2);

        // Another file at the path, as long as the scan: not used.
        std::fs::remove_file(&path).unwrap();
        std::fs::write(&path, format!("{}\n", send("worker-2"))).unwrap();
        let mut replaced = HashMap::new();
        seed_scans(&mut replaced, stored(), &live);
        assert!(replaced.is_empty());

        // A shorter file: not used either.
        std::fs::write(&path, "{}\n").unwrap();
        seed_scans(&mut replaced, stored(), &live);
        assert!(replaced.is_empty());
    }
}
