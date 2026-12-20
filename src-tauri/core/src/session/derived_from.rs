//! Claude Code sessions that another Claude Code session's command started,
//! from the `derived-from` record Claude Code writes at the top of the new
//! session's transcript:
//!
//! ```json
//! {"type":"derived-from","v":1,"sessionId":"<child>","sessions":[{"type":"claude_code_session","id":"<launcher>","via":"subprocess"}]}
//! ```
//!
//! Only `via: "subprocess"` is a launch (`claude -p` run by a Bash tool
//! call). The other values (`compact`, `clear`, `resume`, `fork`, `launch`)
//! continue one conversation and are not read here. The record is written
//! when the child starts, so it outlives the child's process:
//!
//! - A live Claude Code session without a process link
//!   (`session::launched_by`) gets `launched_by` from it, when the launcher
//!   is live. Recorded, not inferred.
//! - A live Claude Code session gets `ended_launches`: the sessions it
//!   started that are no longer live, newest first, at most
//!   [`ENDED_LIMIT`].
//!
//! The transcripts are the files directly below `~/.claude/projects/*/`
//! (found from the live sessions' own transcript paths). Each file's head
//! is read once; only files written since the oldest live Claude Code
//! session started are looked at, and the folder is listed again at most
//! every [`RELIST_SECONDS`].

use super::enrichment::Session;
use super::launched_by::LaunchedBy;
use super::SessionProvider;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant, SystemTime};

/// How much of a transcript's start is read for its `derived-from` record.
const HEAD_BYTES: u64 = 256 << 10;
/// Most ended launches listed under one session.
pub const ENDED_LIMIT: usize = 20;
/// How often the transcript folders are listed again.
const RELIST_SECONDS: u64 = 10;
/// Without a live session's start time (the legacy backend), or when the
/// oldest is older, transcripts written longer ago than this are not read.
const LOOKBACK_SECONDS: u64 = 7 * 24 * 3600;
/// Most characters of an ended session's first prompt kept as its title.
const TITLE_CHARS: usize = 200;

/// A session that a live Claude Code session started (`claude -p`) and that
/// is no longer live.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EndedLaunch {
    /// Its Claude Code session ID.
    pub id: String,
    /// Its first prompt, one line, cut to 200 characters. Empty when the
    /// head of the transcript holds none.
    #[serde(default)]
    pub title: String,
    /// Its working folder.
    #[serde(default)]
    pub project_path: String,
    /// Its first record's time (RFC 3339).
    pub started_at: String,
    /// When its transcript was last written (RFC 3339).
    pub ended_at: String,
}

/// What the head of one transcript says.
#[derive(Debug, Clone, Default)]
struct Head {
    /// Bytes read; the head is read again while it is not `done`, when the
    /// file has changed.
    read: u64,
    /// The file's modification time when it was read.
    modified: Option<SystemTime>,
    /// A user turn or [`HEAD_BYTES`] was reached: nothing later can change
    /// what was read.
    done: bool,
    session_id: Option<String>,
    /// The session of a `via: "subprocess"` record.
    launcher: Option<String>,
    title: String,
    cwd: String,
    started_at: Option<String>,
}

#[derive(Default)]
struct State {
    heads: HashMap<PathBuf, Head>,
    /// Transcript files and their modification times, from the last listing.
    files: Vec<(PathBuf, SystemTime)>,
    listed_at: Option<Instant>,
    listed_dirs: Vec<PathBuf>,
    /// What each project directory held when it was last read.
    project_dirs: HashMap<PathBuf, ListedDir>,
}

/// A project directory as last read: its own modification time then, and
/// the transcript files directly in it.
struct ListedDir {
    modified: SystemTime,
    /// False while `modified` is too recent to rule out a later change
    /// with the same time.
    settled: bool,
    files: Vec<PathBuf>,
}

/// How old a directory's modification time must be before an equal time
/// means "nothing was added or removed".
const DIR_SETTLE: Duration = Duration::from_secs(2);

static STATE: LazyLock<Mutex<State>> = LazyLock::new(|| Mutex::new(State::default()));

/// Reads a transcript's head, line by line, until its first typed prompt
/// or [`HEAD_BYTES`]. A line still being written (no newline yet) is not
/// read.
fn read_head(path: &Path) -> Head {
    use std::io::BufRead;
    let mut head = Head::default();
    let Ok(file) = std::fs::File::open(path) else {
        head.done = true;
        return head;
    };
    let mut reader = std::io::BufReader::new(file.take(HEAD_BYTES));
    let mut line = Vec::new();
    loop {
        line.clear();
        match reader.read_until(b'\n', &mut line) {
            Ok(0) => break,
            Ok(_) if line.last() == Some(&b'\n') => {
                head.read += line.len() as u64;
                head_from_lines(&mut head, &String::from_utf8_lossy(&line));
                if head.done {
                    return head;
                }
            }
            // The end of the file or of the head, inside a line.
            Ok(_) => break,
            Err(_) => {
                head.done = true;
                return head;
            }
        }
    }
    head.done = head.read + line.len() as u64 >= HEAD_BYTES;
    head
}

/// Fills `head` from the complete lines of a transcript's start.
fn head_from_lines(head: &mut Head, text: &str) {
    for line in text.lines() {
        let Ok(entry) = serde_json::from_str::<serde_json::Value>(line) else {
            continue;
        };
        let str_of = |key: &str| entry.get(key).and_then(|v| v.as_str()).map(str::to_string);
        if head.session_id.is_none() {
            head.session_id = str_of("sessionId").filter(|s| !s.is_empty());
        }
        match entry.get("type").and_then(|t| t.as_str()) {
            Some("derived-from") => {
                let launcher = entry
                    .get("sessions")
                    .and_then(|s| s.as_array())
                    .into_iter()
                    .flatten()
                    .find(|s| {
                        s.get("via").and_then(|v| v.as_str()) == Some("subprocess")
                            && s.get("type").and_then(|t| t.as_str()) == Some("claude_code_session")
                    })
                    .and_then(|s| s.get("id").and_then(|i| i.as_str()))
                    .filter(|id| !id.is_empty());
                if let Some(launcher) = launcher {
                    head.launcher = Some(launcher.to_string());
                }
            }
            Some("user") => {
                if head.started_at.is_none() {
                    head.started_at = str_of("timestamp");
                }
                if head.cwd.is_empty() {
                    head.cwd = str_of("cwd").unwrap_or_default();
                }
                if let Some(text) = prompt_text(&entry) {
                    head.title = one_line(&text, TITLE_CHARS);
                    head.done = true;
                    return;
                }
            }
            _ => {
                if head.started_at.is_none() {
                    head.started_at = str_of("timestamp");
                }
            }
        }
    }
}

/// The text of a user turn the user typed (not a tool result).
fn prompt_text(entry: &serde_json::Value) -> Option<String> {
    if entry.get("isMeta").and_then(|m| m.as_bool()) == Some(true) {
        return None;
    }
    match entry.pointer("/message/content")? {
        serde_json::Value::String(text) => Some(text.clone()),
        serde_json::Value::Array(items) => items
            .iter()
            .filter(|i| i.get("type").and_then(|t| t.as_str()) == Some("text"))
            .find_map(|i| i.get("text").and_then(|t| t.as_str()).map(str::to_string)),
        _ => None,
    }
    .map(|t| crate::session::sanitize::strip_system_tags(&t))
    .filter(|t| !t.trim().is_empty())
}

/// `text` on one line, whitespace collapsed, cut to `max` characters.
fn one_line(text: &str, max: usize) -> String {
    let joined = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if joined.chars().count() <= max {
        return joined;
    }
    let mut cut: String = joined.chars().take(max.saturating_sub(1)).collect();
    cut.push('…');
    cut
}

/// The transcript files directly below `projects/*/`, with their times.
///
/// A home can have thousands of project directories and few transcripts.
/// Opening each directory every [`RELIST_SECONDS`] was a third of the
/// app's idle CPU there. A directory whose own modification time is
/// unchanged has the same entries, so only its known files are looked at
/// again for their times; `known` carries that from one listing to the
/// next.
fn list(
    projects_dirs: &[PathBuf],
    known: &mut HashMap<PathBuf, ListedDir>,
) -> Vec<(PathBuf, SystemTime)> {
    let mut out = Vec::new();
    let mut seen: HashSet<PathBuf> = HashSet::new();
    let now = SystemTime::now();
    for projects in projects_dirs {
        let Ok(dirs) = std::fs::read_dir(projects) else {
            continue;
        };
        for dir in dirs.flatten() {
            let dir = dir.path();
            let Ok(dir_modified) = std::fs::metadata(&dir).and_then(|meta| meta.modified()) else {
                continue;
            };
            let unchanged = known
                .get(&dir)
                .is_some_and(|listed| listed.settled && listed.modified == dir_modified);
            if !unchanged {
                let Ok(entries) = std::fs::read_dir(&dir) else {
                    continue;
                };
                let files = entries
                    .flatten()
                    .map(|file| file.path())
                    .filter(|path| path.extension().and_then(|e| e.to_str()) == Some("jsonl"))
                    .collect();
                let settled = now
                    .duration_since(dir_modified)
                    .is_ok_and(|age| age >= DIR_SETTLE);
                known.insert(
                    dir.clone(),
                    ListedDir {
                        modified: dir_modified,
                        settled,
                        files,
                    },
                );
            }
            if let Some(listed) = known.get(&dir) {
                for path in &listed.files {
                    let Ok(meta) = std::fs::metadata(path) else {
                        continue;
                    };
                    if !meta.is_file() {
                        continue;
                    }
                    if let Ok(modified) = meta.modified() {
                        out.push((path.clone(), modified));
                    }
                }
            }
            seen.insert(dir);
        }
    }
    known.retain(|dir, _| seen.contains(dir));
    out
}

fn rfc3339(t: SystemTime) -> String {
    chrono::DateTime::<chrono::Utc>::from(t).to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

/// Set `launched_by` (when no process gave one) and `ended_launches` on the
/// live Claude Code sessions.
pub(crate) fn fill(sessions: &mut [Session]) {
    let claude: Vec<&Session> = sessions
        .iter()
        .filter(|s| s.provider == SessionProvider::ClaudeCode)
        .collect();
    // `projects/<folder>/<id>.jsonl` → `projects`.
    let mut projects_dirs: Vec<PathBuf> = claude
        .iter()
        .filter_map(|s| {
            Some(
                s.transcript_path
                    .as_ref()?
                    .parent()?
                    .parent()?
                    .to_path_buf(),
            )
        })
        .collect();
    projects_dirs.sort();
    projects_dirs.dedup();
    if projects_dirs.is_empty() {
        return;
    }
    // A child starts after its launcher, so older files hold none.
    let since = claude
        .iter()
        .filter_map(|s| s.started_at_ms)
        .min()
        .map(|ms| SystemTime::UNIX_EPOCH + Duration::from_millis(ms.max(0) as u64));
    let floor = SystemTime::now()
        .checked_sub(Duration::from_secs(LOOKBACK_SECONDS))
        .unwrap_or(SystemTime::UNIX_EPOCH);
    let since = since.map_or(floor, |since| since.max(floor));
    let Ok(mut state) = STATE.lock() else {
        return;
    };
    let stale = state
        .listed_at
        .is_none_or(|at| at.elapsed() >= Duration::from_secs(RELIST_SECONDS));
    if stale || state.listed_dirs != projects_dirs {
        let mut known = std::mem::take(&mut state.project_dirs);
        state.files = list(&projects_dirs, &mut known);
        state.project_dirs = known;
        state.listed_at = Some(Instant::now());
        state.listed_dirs = projects_dirs;
    }
    let files: Vec<(PathBuf, SystemTime)> = state
        .files
        .iter()
        .filter(|(_, modified)| *modified >= since)
        .cloned()
        .collect();
    let wanted: HashSet<&PathBuf> = files.iter().map(|(p, _)| p).collect();
    state.heads.retain(|path, _| wanted.contains(path));
    for (path, modified) in &files {
        // Read again only while unfinished, and only once the file changed.
        let fresh = state
            .heads
            .get(path)
            .is_some_and(|h| h.done || h.modified == Some(*modified));
        if !fresh {
            let mut head = read_head(path);
            head.modified = Some(*modified);
            state.heads.insert(path.clone(), head);
        }
    }
    let heads: Vec<(Head, SystemTime)> = files
        .iter()
        .filter_map(|(path, modified)| Some((state.heads.get(path)?.clone(), *modified)))
        .collect();
    drop(state);
    apply(sessions, &heads);
}

fn apply(sessions: &mut [Session], heads: &[(Head, SystemTime)]) {
    let live_claude: HashSet<String> = sessions
        .iter()
        .filter(|s| s.provider == SessionProvider::ClaudeCode)
        .map(|s| s.id.clone())
        .collect();
    let mut ended: HashMap<String, Vec<EndedLaunch>> = HashMap::new();
    let mut launcher_of: HashMap<String, String> = HashMap::new();
    for (head, modified) in heads {
        let (Some(id), Some(launcher)) = (&head.session_id, &head.launcher) else {
            continue;
        };
        if id == launcher || !live_claude.contains(launcher) {
            continue;
        }
        if live_claude.contains(id) {
            launcher_of.insert(id.clone(), launcher.clone());
            continue;
        }
        // A first line too long for the head has no time read: the file's.
        let started_at = head
            .started_at
            .clone()
            .unwrap_or_else(|| rfc3339(*modified));
        ended
            .entry(launcher.clone())
            .or_default()
            .push(EndedLaunch {
                id: id.clone(),
                title: head.title.clone(),
                project_path: head.cwd.clone(),
                started_at,
                ended_at: rfc3339(*modified),
            });
    }
    for s in sessions.iter_mut() {
        if s.provider != SessionProvider::ClaudeCode {
            continue;
        }
        if s.launched_by.is_none() {
            if let Some(launcher) = launcher_of.get(&s.id) {
                s.launched_by = Some(LaunchedBy {
                    provider: SessionProvider::ClaudeCode,
                    session_id: launcher.clone(),
                    inferred: false,
                });
            }
        }
        let mut list = ended.remove(&s.id).unwrap_or_default();
        // The same session in two folders once; newest first.
        let mut seen = HashSet::new();
        list.retain(|e| seen.insert(e.id.clone()));
        list.sort_by(|a, b| {
            b.started_at
                .cmp(&a.started_at)
                .then_with(|| a.id.cmp(&b.id))
        });
        list.truncate(ENDED_LIMIT);
        s.ended_launches = list;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::SessionStatus;

    fn session(provider: SessionProvider, id: &str) -> Session {
        let mut s = Session::fixture(id, SessionStatus::Working);
        s.provider = provider;
        s
    }

    fn derived(child: &str, launcher: &str, via: &str) -> String {
        serde_json::json!({
            "type": "derived-from", "v": 1, "sessionId": child,
            "sessions": [{"type": "claude_code_session", "id": launcher, "via": via}],
        })
        .to_string()
    }

    fn user(child: &str, at: &str, text: &str) -> String {
        serde_json::json!({
            "type": "user", "sessionId": child, "timestamp": at, "cwd": "/work/app",
            "message": {"role": "user", "content": text},
        })
        .to_string()
    }

    fn head_of(lines: &[String]) -> Head {
        let mut head = Head::default();
        head_from_lines(&mut head, &(lines.join("\n") + "\n"));
        head
    }

    #[test]
    fn a_subprocess_record_names_the_launcher() {
        let head = head_of(&[
            derived("child-1", "lead-1", "subprocess"),
            user(
                "child-1",
                "2026-12-18T08:00:00Z",
                "  Summarize\n the   diff ",
            ),
        ]);
        assert_eq!(head.session_id.as_deref(), Some("child-1"));
        assert_eq!(head.launcher.as_deref(), Some("lead-1"));
        assert_eq!(head.title, "Summarize the diff");
        assert_eq!(head.cwd, "/work/app");
        assert_eq!(head.started_at.as_deref(), Some("2026-12-18T08:00:00Z"));
        assert!(head.done);
    }

    #[test]
    fn other_derivations_are_not_launches() {
        for via in ["compact", "clear", "resume", "fork", "launch"] {
            let head = head_of(&[derived("child-1", "lead-1", via)]);
            assert_eq!(head.launcher, None, "{via}");
            assert!(!head.done, "{via}: no user turn yet");
        }
    }

    #[test]
    fn a_long_prompt_is_cut() {
        let long = "word ".repeat(100);
        let head = head_of(&[user("c", "2026-12-18T08:00:00Z", &long)]);
        assert_eq!(head.title.chars().count(), TITLE_CHARS);
        assert!(head.title.ends_with('…'));
    }

    #[test]
    fn the_head_is_read_from_a_file_and_kept_open_until_a_prompt() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("child-1.jsonl");
        std::fs::write(&path, derived("child-1", "lead-1", "subprocess") + "\n").unwrap();
        let head = read_head(&path);
        assert_eq!(head.launcher.as_deref(), Some("lead-1"));
        assert!(!head.done);
        // A line still being written is not read.
        std::fs::write(
            &path,
            derived("child-1", "lead-1", "subprocess") + "\n{\"type\":",
        )
        .unwrap();
        assert!(!read_head(&path).done);
    }

    #[test]
    fn the_head_stops_at_the_first_prompt() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("child-1.jsonl");
        let first = [
            derived("child-1", "lead-1", "subprocess"),
            user("child-1", "2026-12-18T08:00:00Z", "Summarize"),
        ]
        .join("\n")
            + "\n";
        let rest = user("child-1", "2026-12-18T08:01:00Z", &"x".repeat(1000)) + "\n";
        std::fs::write(&path, first.clone() + &rest.repeat(50)).unwrap();
        let head = read_head(&path);
        assert!(head.done);
        assert_eq!(head.read, first.len() as u64);
        assert_eq!(head.title, "Summarize");
    }

    fn at(secs: u64) -> SystemTime {
        SystemTime::UNIX_EPOCH + Duration::from_secs(secs)
    }

    fn ended_head(id: &str, launcher: &str, started: &str) -> Head {
        Head {
            session_id: Some(id.into()),
            launcher: Some(launcher.into()),
            title: format!("task {id}"),
            cwd: "/work/app".into(),
            started_at: Some(started.into()),
            done: true,
            read: 1,
            modified: None,
        }
    }

    #[test]
    fn ended_children_hang_under_their_live_launcher_newest_first() {
        let mut sessions = vec![
            session(SessionProvider::ClaudeCode, "lead-1"),
            session(SessionProvider::ClaudeCode, "live-child"),
            session(SessionProvider::Codex, "codex-1"),
        ];
        let heads = vec![
            (
                ended_head("old", "lead-1", "2026-12-18T08:00:00Z"),
                at(1_000),
            ),
            (
                ended_head("new", "lead-1", "2026-12-18T09:00:00Z"),
                at(2_000),
            ),
            // Live: a launch link, not an ended row.
            (
                ended_head("live-child", "lead-1", "2026-12-18T09:30:00Z"),
                at(3_000),
            ),
            // Launcher not live: nowhere to hang.
            (
                ended_head("orphan", "gone", "2026-12-18T09:00:00Z"),
                at(2_000),
            ),
            // A Codex id is not a Claude Code launcher.
            (
                ended_head("x", "codex-1", "2026-12-18T09:00:00Z"),
                at(2_000),
            ),
        ];
        apply(&mut sessions, &heads);
        let ids: Vec<&str> = sessions[0]
            .ended_launches
            .iter()
            .map(|e| e.id.as_str())
            .collect();
        assert_eq!(ids, ["new", "old"]);
        assert_eq!(
            sessions[0].ended_launches[0].ended_at,
            "1970-01-01T00:33:20Z"
        );
        assert_eq!(sessions[0].ended_launches[0].title, "task new");
        assert_eq!(
            sessions[1].launched_by,
            Some(LaunchedBy {
                provider: SessionProvider::ClaudeCode,
                session_id: "lead-1".into(),
                inferred: false,
            })
        );
        assert!(sessions[2].ended_launches.is_empty());
    }

    #[test]
    fn a_process_link_is_kept_and_the_list_is_capped() {
        let mut sessions = vec![
            session(SessionProvider::ClaudeCode, "lead-1"),
            session(SessionProvider::ClaudeCode, "lead-2"),
            session(SessionProvider::ClaudeCode, "child"),
        ];
        let by_process = LaunchedBy {
            provider: SessionProvider::ClaudeCode,
            session_id: "lead-2".into(),
            inferred: false,
        };
        sessions[2].launched_by = Some(by_process.clone());
        let mut heads = vec![(ended_head("child", "lead-1", "2026-12-18T09:00:00Z"), at(1))];
        for n in 0..(ENDED_LIMIT + 5) {
            heads.push((
                ended_head(
                    &format!("e{n:02}"),
                    "lead-1",
                    &format!("2026-12-18T08:{n:02}:00Z"),
                ),
                at(1),
            ));
        }
        apply(&mut sessions, &heads);
        assert_eq!(sessions[2].launched_by, Some(by_process));
        assert_eq!(sessions[0].ended_launches.len(), ENDED_LIMIT);
        assert_eq!(sessions[0].ended_launches[0].id, "e24");
    }

    #[test]
    fn transcripts_are_found_from_the_live_sessions_and_old_files_skipped() {
        let root = tempfile::tempdir().unwrap();
        let projects = root.path().join("projects");
        let folder = projects.join("-work-app");
        std::fs::create_dir_all(&folder).unwrap();
        let lead_path = folder.join("lead-1.jsonl");
        std::fs::write(
            &lead_path,
            user("lead-1", "2026-12-18T07:00:00Z", "lead") + "\n",
        )
        .unwrap();
        std::fs::write(
            folder.join("child-1.jsonl"),
            [
                derived("child-1", "lead-1", "subprocess"),
                user("child-1", "2026-12-18T08:00:00Z", "Summarize"),
            ]
            .join("\n")
                + "\n",
        )
        .unwrap();
        let mut lead = session(SessionProvider::ClaudeCode, "lead-1");
        lead.transcript_path = Some(lead_path);
        lead.started_at_ms = Some(0);
        let mut sessions = vec![lead];
        fill(&mut sessions);
        assert_eq!(sessions[0].ended_launches.len(), 1);
        assert_eq!(sessions[0].ended_launches[0].title, "Summarize");

        // A launcher that started after every file was written: none read.
        let files = list(&[projects], &mut HashMap::new());
        let newest = files.iter().map(|(_, m)| *m).max().unwrap();
        let later = newest + Duration::from_secs(3600);
        let ms = later
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_millis() as i64;
        sessions[0].started_at_ms = Some(ms);
        sessions[0].ended_launches.clear();
        fill(&mut sessions);
        assert!(sessions[0].ended_launches.is_empty());
    }

    #[test]
    fn a_listing_that_reuses_directories_matches_a_fresh_one() {
        let tmp = tempfile::tempdir().unwrap();
        let projects = tmp.path().join("projects");
        let a = projects.join("-a");
        let b = projects.join("-b");
        std::fs::create_dir_all(&a).unwrap();
        std::fs::create_dir_all(&b).unwrap();
        std::fs::write(a.join("one.jsonl"), "1\n").unwrap();
        std::fs::write(a.join("notes.txt"), "x").unwrap();
        std::fs::write(b.join("two.jsonl"), "2\n").unwrap();
        let roots = [projects.clone()];
        let sorted = |mut files: Vec<(PathBuf, SystemTime)>| {
            files.sort();
            files
        };
        let fresh = |roots: &[PathBuf]| sorted(list(roots, &mut HashMap::new()));

        let mut known = HashMap::new();
        assert_eq!(sorted(list(&roots, &mut known)), fresh(&roots));
        // Mark every directory as settled, as it is two seconds later.
        for listed in known.values_mut() {
            listed.settled = true;
        }

        // A file that only grows: its directory's time does not change,
        // and the new time of the file is still seen.
        let later = SystemTime::now() + Duration::from_secs(60);
        let grown = std::fs::OpenOptions::new()
            .append(true)
            .open(a.join("one.jsonl"))
            .unwrap();
        grown.set_modified(later).unwrap();
        drop(grown);
        let again = sorted(list(&roots, &mut known));
        assert_eq!(again, fresh(&roots));
        assert!(again.iter().any(|(_, modified)| *modified == later));

        // A new file, a removed file, a new directory and a removed one.
        std::fs::write(a.join("three.jsonl"), "3\n").unwrap();
        std::fs::remove_file(b.join("two.jsonl")).unwrap();
        let c = projects.join("-c");
        std::fs::create_dir_all(&c).unwrap();
        std::fs::write(c.join("four.jsonl"), "4\n").unwrap();
        let again = sorted(list(&roots, &mut known));
        assert_eq!(again, fresh(&roots));
        assert_eq!(again.len(), 3);
        std::fs::remove_dir_all(&c).unwrap();
        assert_eq!(sorted(list(&roots, &mut known)), fresh(&roots));
        assert!(!known.contains_key(&c));
    }
}
