//! What a session changed in its git repository, for the review card's
//! Changes view: the diff between a base commit and the working tree, file
//! by file, and the commands that open files and diffs in the person's own
//! editor or diff tool.
//!
//! The base is, in order:
//! - the commit given by the caller (the person picked one);
//! - the `HEAD` c9watch wrote down when it first saw the session, if it saw
//!   it start (`baselines.json` in c9watch's data folder);
//! - the last commit of `HEAD` from before the session started
//!   (`git rev-list -1 --before=<start> HEAD`);
//! - `HEAD`, or the empty tree in a repository with no commit.
//!
//! Files listed: every file the record shows the agent edited, and every
//! other file of the diff that changed while the session ran (by change
//! time) or in a commit made since the base. Files that had uncommitted
//! changes before the session and that it did not touch are left out.
//!
//! Nothing here writes to the repository: every git command reads.

use super::review::{absolute_path, git_root, millis, real_path, SessionReview};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

/// Version of [`SessionChanges`].
pub const CHANGES_SCHEMA: u32 = 1;

/// At most this many files are listed.
const MAX_FILES: usize = 200;
/// A file's diff over this many bytes is not shown (`tooLarge`).
const MAX_DIFF_BYTES: usize = 400 * 1024;
/// An untracked file over this size is not read.
const MAX_NEW_FILE_BYTES: u64 = 256 * 1024;
/// All diffs together stop at this size; later files are listed without one.
const MAX_TOTAL_BYTES: usize = 4 * 1024 * 1024;
/// How long one git command may run.
const GIT_TIMEOUT: Duration = Duration::from_secs(5);
/// Commits offered as other bases.
const BASE_CHOICES: usize = 15;
/// A base c9watch wrote down counts when it was taken at most this long
/// after the session's first record.
const BASELINE_SLACK_MS: i64 = 3 * 60 * 1000;
/// Written-down bases older than this are dropped.
const BASELINE_KEEP_MS: i64 = 14 * 24 * 60 * 60 * 1000;
/// git's empty tree: the base in a repository with no commit.
const EMPTY_TREE: &str = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";

// ── Output ──────────────────────────────────────────────────────────

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionChanges {
    /// [`CHANGES_SCHEMA`].
    pub schema: u32,
    pub session_key: String,
    /// The repository (or worktree) root; absent when the project is not in
    /// a git repository.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repo_root: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base: Option<ChangesBase>,
    /// Other commits the person can compare with, newest first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub base_choices: Vec<BaseChoice>,
    /// Ordered: files the agent edited (in the record's order), then the
    /// others by path.
    pub files: Vec<FileChange>,
    /// More files changed than are listed.
    #[serde(default, skip_serializing_if = "is_false")]
    pub truncated: bool,
    /// Why there is no diff (no repository, git failed...).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChangesBase {
    /// Full commit id (or the empty tree's).
    pub commit: String,
    pub short: String,
    pub source: BaseSource,
    /// The commit's date (RFC 3339).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub committed_at: Option<String>,
    /// The commit's subject line.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subject: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum BaseSource {
    /// The person picked it.
    Chosen,
    /// c9watch wrote `HEAD` down when the session started.
    Recorded,
    /// The last commit from before the session's first record.
    BeforeStart,
    /// `HEAD` (no commit before the start, or no start time).
    Head,
    /// The repository has no commit.
    Empty,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BaseChoice {
    pub commit: String,
    pub short: String,
    pub committed_at: String,
    pub subject: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileChange {
    /// Relative to the repository root.
    pub path: String,
    /// Absolute path in the working tree.
    pub absolute_path: String,
    pub status: FileStatus,
    /// The record shows the agent editing this file.
    #[serde(default, skip_serializing_if = "is_false")]
    pub recorded: bool,
    /// The file had uncommitted changes when c9watch saw the session start:
    /// some of its diff may be the person's.
    #[serde(default, skip_serializing_if = "is_false")]
    pub dirty_before: bool,
    pub added: u32,
    pub removed: u32,
    #[serde(default, skip_serializing_if = "is_false")]
    pub binary: bool,
    /// The diff is too large to show.
    #[serde(default, skip_serializing_if = "is_false")]
    pub too_large: bool,
    pub hunks: Vec<Hunk>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FileStatus {
    Added,
    Modified,
    Deleted,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Hunk {
    pub old_start: u32,
    pub old_lines: u32,
    pub new_start: u32,
    pub new_lines: u32,
    /// The text after the second `@@` (git's function context).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub section: String,
    pub lines: Vec<HunkLine>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HunkLine {
    pub kind: LineKind,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub old: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub new: Option<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum LineKind {
    Ctx,
    Add,
    Del,
}

fn is_false(value: &bool) -> bool {
    !*value
}

// ── git ─────────────────────────────────────────────────────────────

/// Runs `git -C root args`; stdout when it exits with one of `ok` codes.
/// Paths are literal (`[slug]` is not a pattern) and git takes no optional
/// lock, so it never refreshes `.git/index` under an agent's `git add`.
fn git(root: &Path, args: &[&str], ok: &[i32]) -> Result<Vec<u8>, String> {
    use wait_timeout::ChildExt;
    let mut child = Command::new("git")
        .env("GIT_LITERAL_PATHSPECS", "1")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .arg("-C")
        .arg(root)
        .args(["-c", "core.quotePath=false", "-c", "diff.noprefix=false"])
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("git could not run: {e}"))?;
    let mut stdout = child.stdout.take().ok_or("git: no output")?;
    let mut stderr = child.stderr.take().ok_or("git: no output")?;
    let out = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = stdout.read_to_end(&mut buf);
        buf
    });
    let err = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = stderr.read_to_end(&mut buf);
        buf
    });
    let status = match child.wait_timeout(GIT_TIMEOUT) {
        Ok(Some(status)) => status,
        _ => {
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!("git {} took too long", args.first().unwrap_or(&"")));
        }
    };
    let out = out.join().unwrap_or_default();
    let err = err.join().unwrap_or_default();
    match status.code() {
        Some(code) if ok.contains(&code) => Ok(out),
        _ => Err(String::from_utf8_lossy(&err).trim().to_string()),
    }
}

fn git_text(root: &Path, args: &[&str]) -> Option<String> {
    git(root, args, &[0])
        .ok()
        .map(|out| String::from_utf8_lossy(&out).trim().to_string())
}

/// A commit id given by the caller: hex only, so it can never be read as an
/// option, and it must name a commit.
fn verified_commit(root: &Path, id: &str) -> Option<String> {
    if id.len() < 4 || id.len() > 64 || !id.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    if id == EMPTY_TREE {
        return Some(id.to_string());
    }
    git_text(
        root,
        &[
            "rev-parse",
            "--verify",
            "--quiet",
            &format!("{id}^{{commit}}"),
        ],
    )
    .filter(|full| !full.is_empty())
}

fn commit_info(root: &Path, commit: &str) -> (Option<String>, Option<String>) {
    if commit == EMPTY_TREE {
        return (None, None);
    }
    let Some(text) = git_text(root, &["show", "-s", "--format=%cI%x00%s", commit]) else {
        return (None, None);
    };
    let mut parts = text.splitn(2, '\0');
    (
        parts.next().map(str::to_string).filter(|s| !s.is_empty()),
        parts.next().map(str::to_string).filter(|s| !s.is_empty()),
    )
}

fn short(commit: &str) -> String {
    commit.chars().take(7).collect()
}

// ── Written-down bases ──────────────────────────────────────────────

/// File name of the written-down bases in c9watch's data folder.
pub const BASELINES_FILE_NAME: &str = "baselines.json";

/// `HEAD` of each session's repository when c9watch first saw the session.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BaselineStore {
    #[serde(default)]
    pub sessions: BTreeMap<String, Baseline>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Baseline {
    pub root: String,
    pub commit: String,
    /// When it was written down (RFC 3339).
    pub at: String,
    /// Files (relative to the root) with uncommitted changes then.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dirty: Vec<String>,
}

pub fn default_baselines_path() -> Option<PathBuf> {
    dirs::data_dir().map(|dir| {
        dir.join(super::local_index::DATA_DIR_NAME)
            .join(BASELINES_FILE_NAME)
    })
}

impl BaselineStore {
    pub fn load(path: &Path) -> Self {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default()
    }

    fn save(&self, path: &Path) -> Result<(), String> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let text = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        static SAVES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = SAVES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let tmp = path.with_extension(format!("json.{}.{n}.tmp", std::process::id()));
        std::fs::write(&tmp, text).map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, path).map_err(|e| {
            let _ = std::fs::remove_file(&tmp);
            e.to_string()
        })
    }

    /// The base for `review`, when it was written down near its start and
    /// in the same repository.
    fn for_review(&self, review: &SessionReview, root: &Path) -> Option<&Baseline> {
        let baseline = self.sessions.get(&review.session_key)?;
        if Path::new(&baseline.root) != root {
            return None;
        }
        let start = review.started_at.as_deref().and_then(millis)?;
        let at = millis(&baseline.at)?;
        (at <= start + BASELINE_SLACK_MS).then_some(baseline)
    }
}

/// `HEAD` and the uncommitted files of the repository holding `project`.
pub fn take_baseline(project: &Path, now: &str) -> Option<Baseline> {
    let root = git_root(project)?;
    let commit = git_text(&root, &["rev-parse", "--verify", "--quiet", "HEAD"])
        .filter(|c| !c.is_empty())
        .unwrap_or_else(|| EMPTY_TREE.to_string());
    let status = git(
        &root,
        &[
            "status",
            "--porcelain=v1",
            "-z",
            "--untracked-files=no",
            "--no-renames",
        ],
        &[0],
    )
    .ok()?;
    let dirty = String::from_utf8_lossy(&status)
        .split('\0')
        .filter(|entry| entry.len() > 3)
        .take(2000)
        .map(|entry| entry[3..].to_string())
        .collect();
    Some(Baseline {
        root: root.to_string_lossy().into_owned(),
        commit,
        at: now.to_string(),
        dirty,
    })
}

/// Writes down the base of each new session (`(session key, project)`) in
/// `baselines.json`. Sessions already there are kept; old entries are
/// dropped. Returns how many were written.
pub fn record_baselines(path: &Path, sessions: &[(String, PathBuf)]) -> Result<usize, String> {
    // Only the app writes this file; one writer at a time inside it, and
    // git runs before the lock is taken.
    static WRITE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let now = chrono::Utc::now();
    let stamp = now.to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    let known = BaselineStore::load(path);
    let taken: Vec<(String, Baseline)> = sessions
        .iter()
        .filter(|(key, _)| !known.sessions.contains_key(key))
        .filter_map(|(key, project)| take_baseline(project, &stamp).map(|b| (key.clone(), b)))
        .collect();
    let _guard = WRITE.lock().unwrap_or_else(|e| e.into_inner());
    let mut store = BaselineStore::load(path);
    let mut added = 0;
    for (key, baseline) in taken {
        if let std::collections::btree_map::Entry::Vacant(slot) = store.sessions.entry(key) {
            slot.insert(baseline);
            added += 1;
        }
    }
    let before = store.sessions.len();
    let cutoff = now.timestamp_millis() - BASELINE_KEEP_MS;
    store
        .sessions
        .retain(|_, b| millis(&b.at).is_some_and(|at| at >= cutoff));
    if added > 0 || store.sessions.len() != before {
        store.save(path)?;
    }
    Ok(added)
}

// ── Changes ─────────────────────────────────────────────────────────

/// The changes of `review`'s session against `base` (when given) or the
/// base found as the module says.
pub fn session_changes(
    review: &SessionReview,
    base: Option<&str>,
    baselines: &BaselineStore,
    home: Option<&Path>,
    now_ms: i64,
) -> SessionChanges {
    let mut out = SessionChanges {
        schema: CHANGES_SCHEMA,
        session_key: review.session_key.clone(),
        repo_root: None,
        base: None,
        base_choices: Vec::new(),
        files: Vec::new(),
        truncated: false,
        note: None,
    };
    let Some(project) = review.project_path.as_deref() else {
        out.note = Some("The session has no project folder.".into());
        return out;
    };
    let Some(root) = git_root(Path::new(project)) else {
        out.note = Some("The project is not in a git repository.".into());
        return out;
    };
    out.repo_root = Some(root.to_string_lossy().into_owned());

    // Base.
    let start = review.started_at.as_deref().and_then(millis);
    let end = review
        .ended_at
        .as_deref()
        .and_then(millis)
        .unwrap_or(now_ms);
    let recorded = baselines.for_review(review, &root);
    let head =
        git_text(&root, &["rev-parse", "--verify", "--quiet", "HEAD"]).filter(|h| !h.is_empty());
    let chosen = base.and_then(|id| verified_commit(&root, id));
    let (commit, source) = if let Some(commit) = chosen {
        (commit, BaseSource::Chosen)
    } else if let Some(baseline) = recorded.filter(|b| verified_commit(&root, &b.commit).is_some())
    {
        (baseline.commit.clone(), BaseSource::Recorded)
    } else if let (Some(start), Some(_)) = (start, &head) {
        let before = chrono::DateTime::from_timestamp_millis(start)
            .map(|t| t.to_rfc3339_opts(chrono::SecondsFormat::Secs, true))
            .unwrap_or_default();
        match git_text(
            &root,
            &["rev-list", "-1", &format!("--before={before}"), "HEAD"],
        )
        .filter(|c| !c.is_empty())
        {
            Some(commit) => (commit, BaseSource::BeforeStart),
            None => (EMPTY_TREE.to_string(), BaseSource::Empty),
        }
    } else if let Some(head) = &head {
        (head.clone(), BaseSource::Head)
    } else {
        (EMPTY_TREE.to_string(), BaseSource::Empty)
    };
    let (committed_at, subject) = commit_info(&root, &commit);
    out.base = Some(ChangesBase {
        short: if commit == EMPTY_TREE {
            "empty".into()
        } else {
            short(&commit)
        },
        commit: commit.clone(),
        source,
        committed_at,
        subject,
    });
    if head.is_some() {
        if let Ok(log) = git(
            &root,
            &[
                "log",
                &format!("-n{BASE_CHOICES}"),
                "--format=%H%x00%cI%x00%s",
                "HEAD",
                "--",
            ],
            &[0],
        ) {
            out.base_choices = String::from_utf8_lossy(&log)
                .lines()
                .filter_map(|line| {
                    let mut parts = line.splitn(3, '\0');
                    let commit = parts.next()?.to_string();
                    Some(BaseChoice {
                        short: short(&commit),
                        commit,
                        committed_at: parts.next()?.to_string(),
                        subject: parts.next().unwrap_or("").to_string(),
                    })
                })
                .collect();
        }
    }

    // Which files.
    let real_root = real_path(&root);
    let recorded_paths: Vec<String> = review
        .files
        .items
        .iter()
        .filter_map(|file| {
            let absolute = absolute_path(&file.path, Some(Path::new(project)), home);
            absolute
                .strip_prefix(&real_root)
                .or_else(|_| absolute.strip_prefix(&root))
                .ok()
                .map(|rest| rest.to_string_lossy().into_owned())
        })
        .collect();
    let recorded_set: BTreeSet<&str> = recorded_paths.iter().map(String::as_str).collect();
    let dirty_before: BTreeSet<&str> = recorded
        .filter(|_| source == BaseSource::Recorded)
        .map(|b| b.dirty.iter().map(String::as_str).collect())
        .unwrap_or_default();

    let name_status = match git(
        &root,
        &["diff", "--name-status", "--no-renames", "-z", &commit, "--"],
        &[0],
    ) {
        Ok(out) => out,
        Err(error) => {
            out.note = Some(format!("git diff failed: {error}"));
            return out;
        }
    };
    let mut changed: Vec<(FileStatus, String)> = Vec::new();
    let text = String::from_utf8_lossy(&name_status);
    let mut fields = text.split('\0').filter(|f| !f.is_empty());
    while let (Some(code), Some(path)) = (fields.next(), fields.next()) {
        let status = match code.chars().next() {
            Some('A') => FileStatus::Added,
            Some('D') => FileStatus::Deleted,
            _ => FileStatus::Modified,
        };
        changed.push((status, path.to_string()));
    }
    let committed: BTreeSet<String> = head
        .as_ref()
        .filter(|h| **h != commit)
        .and_then(|_| {
            git(
                &root,
                &[
                    "diff",
                    "--name-only",
                    "--no-renames",
                    "-z",
                    &commit,
                    "HEAD",
                    "--",
                ],
                &[0],
            )
            .ok()
        })
        .map(|out| {
            String::from_utf8_lossy(&out)
                .split('\0')
                .filter(|p| !p.is_empty())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    if let Ok(untracked) = git(
        &root,
        &["ls-files", "--others", "--exclude-standard", "-z"],
        &[0],
    ) {
        for path in String::from_utf8_lossy(&untracked)
            .split('\0')
            .filter(|p| !p.is_empty())
            .take(5000)
        {
            changed.push((FileStatus::Added, path.to_string()));
        }
    }
    let in_window = |path: &str| -> bool {
        let Some(start) = start else { return false };
        std::fs::metadata(root.join(path))
            .and_then(|m| m.modified())
            .ok()
            .map(|t| chrono::DateTime::<chrono::Utc>::from(t).timestamp_millis())
            .is_some_and(|at| at >= start - 1000 && at <= end + 60_000)
    };
    let mut picked: Vec<(FileStatus, String, bool)> = changed
        .into_iter()
        .filter_map(|(status, path)| {
            let is_recorded = recorded_set.contains(path.as_str());
            let keep = is_recorded
                || committed.contains(&path)
                || (status != FileStatus::Deleted && in_window(&path));
            keep.then_some((status, path, is_recorded))
        })
        .collect();
    picked.sort_by(|a, b| {
        let rank = |p: &str| {
            recorded_paths
                .iter()
                .position(|r| r == p)
                .unwrap_or(usize::MAX)
        };
        rank(&a.1).cmp(&rank(&b.1)).then_with(|| a.1.cmp(&b.1))
    });
    picked.dedup_by(|a, b| a.1 == b.1);
    if picked.len() > MAX_FILES {
        picked.truncate(MAX_FILES);
        out.truncated = true;
    }

    // Diffs.
    let mut total = 0usize;
    for (status, path, is_recorded) in picked {
        let mut file = FileChange {
            absolute_path: root.join(&path).to_string_lossy().into_owned(),
            dirty_before: dirty_before.contains(path.as_str()),
            path,
            status,
            recorded: is_recorded,
            added: 0,
            removed: 0,
            binary: false,
            too_large: false,
            hunks: Vec::new(),
        };
        if total >= MAX_TOTAL_BYTES {
            file.too_large = true;
            out.files.push(file);
            continue;
        }
        let tracked_diff = git(
            &root,
            &[
                "diff",
                "--no-color",
                "--no-ext-diff",
                "--no-renames",
                "-U3",
                &commit,
                "--",
                &file.path,
            ],
            &[0],
        )
        .unwrap_or_default();
        if tracked_diff.is_empty() && file.status == FileStatus::Added {
            new_file_diff(&root, &mut file);
        } else if tracked_diff.len() > MAX_DIFF_BYTES {
            file.too_large = true;
        } else {
            total += tracked_diff.len();
            parse_diff(&String::from_utf8_lossy(&tracked_diff), &mut file);
        }
        out.files.push(file);
    }
    out
}

/// An untracked file as one hunk of added lines.
fn new_file_diff(root: &Path, file: &mut FileChange) {
    let path = root.join(&file.path);
    let Ok(meta) = std::fs::metadata(&path) else {
        return;
    };
    if meta.len() > MAX_NEW_FILE_BYTES {
        file.too_large = true;
        return;
    }
    let Ok(bytes) = std::fs::read(&path) else {
        return;
    };
    if bytes.iter().take(8000).any(|b| *b == 0) {
        file.binary = true;
        return;
    }
    let text = String::from_utf8_lossy(&bytes);
    let lines: Vec<HunkLine> = text
        .lines()
        .enumerate()
        .map(|(i, line)| HunkLine {
            kind: LineKind::Add,
            text: line.to_string(),
            old: None,
            new: Some(u32::try_from(i + 1).unwrap_or(u32::MAX)),
        })
        .collect();
    file.added = u32::try_from(lines.len()).unwrap_or(u32::MAX);
    if !lines.is_empty() {
        file.hunks.push(Hunk {
            old_start: 0,
            old_lines: 0,
            new_start: 1,
            new_lines: file.added,
            section: String::new(),
            lines,
        });
    }
}

/// Parses one file's `git diff` output into `file`'s hunks and counts.
pub(crate) fn parse_diff(text: &str, file: &mut FileChange) {
    let mut old_no = 0u32;
    let mut new_no = 0u32;
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("@@ ") {
            let Some((ranges, section)) = rest.split_once(" @@") else {
                continue;
            };
            let mut parts = ranges.split_whitespace();
            let (old_start, old_lines) =
                parse_range(parts.next().unwrap_or("-0").trim_start_matches('-'));
            let (new_start, new_lines) =
                parse_range(parts.next().unwrap_or("+0").trim_start_matches('+'));
            old_no = old_start;
            new_no = new_start;
            file.hunks.push(Hunk {
                old_start,
                old_lines,
                new_start,
                new_lines,
                section: section.trim().to_string(),
                lines: Vec::new(),
            });
            continue;
        }
        if line.starts_with("Binary files ") {
            file.binary = true;
            continue;
        }
        let Some(hunk) = file.hunks.last_mut() else {
            continue;
        };
        let (kind, text) = match line.chars().next() {
            Some('+') => (LineKind::Add, &line[1..]),
            Some('-') => (LineKind::Del, &line[1..]),
            Some(' ') => (LineKind::Ctx, &line[1..]),
            Some('\\') => continue,
            None => (LineKind::Ctx, ""),
            _ => continue,
        };
        let (old, new) = match kind {
            LineKind::Add => {
                new_no += 1;
                file.added += 1;
                (None, Some(new_no - 1))
            }
            LineKind::Del => {
                old_no += 1;
                file.removed += 1;
                (Some(old_no - 1), None)
            }
            LineKind::Ctx => {
                old_no += 1;
                new_no += 1;
                (Some(old_no - 1), Some(new_no - 1))
            }
        };
        hunk.lines.push(HunkLine {
            kind,
            text: text.to_string(),
            old,
            new,
        });
    }
}

fn parse_range(text: &str) -> (u32, u32) {
    let mut parts = text.splitn(2, ',');
    let start = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    let count = parts.next().map_or(1, |s| s.parse().unwrap_or(0));
    (start, count)
}

/// [`session_changes`] of one of the user's sessions.
pub fn user_session_changes(
    session_id: &str,
    provider: crate::session::SessionProvider,
    base: Option<&str>,
) -> Result<SessionChanges, String> {
    let home = dirs::home_dir().ok_or("Failed to get home directory")?;
    let review = super::review::session_review_in(&home, session_id, provider)?;
    let baselines = default_baselines_path()
        .map(|path| BaselineStore::load(&path))
        .unwrap_or_default();
    Ok(session_changes(
        &review,
        base,
        &baselines,
        Some(&home),
        chrono::Utc::now().timestamp_millis(),
    ))
}

// ── Opening in the person's own tools ───────────────────────────────

/// Where to open a file. `Auto` uses the editor the session runs in when
/// it is one of these, else the system's default app.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "kind", content = "command")]
pub enum EditorChoice {
    Auto,
    System,
    VsCode,
    Cursor,
    Zed,
    /// A command line; `{file}` and `{line}` are replaced.
    Custom(String),
}

/// What opens a diff. `Git` runs `git difftool` with the tool set in git.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "kind", content = "command")]
pub enum DiffToolChoice {
    Git,
    VsCode,
    Cursor,
    Zed,
    /// A command line; `$LOCAL` and `$REMOTE` are replaced by the files (or
    /// folders) before and after.
    Custom(String),
}

/// Splits a command line into words: spaces separate, single and double
/// quotes group, a backslash escapes the next character. No shell runs.
pub fn split_command(line: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut word = String::new();
    let mut in_word = false;
    let mut quote: Option<char> = None;
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some('"'), '\\') | (None, '\\') => {
                if let Some(next) = chars.next() {
                    word.push(next);
                    in_word = true;
                }
            }
            (Some(_), c) => word.push(c),
            (None, '\'' | '"') => {
                quote = Some(c);
                in_word = true;
            }
            (None, c) if c.is_whitespace() => {
                if in_word {
                    words.push(std::mem::take(&mut word));
                    in_word = false;
                }
            }
            (None, c) => {
                word.push(c);
                in_word = true;
            }
        }
    }
    if in_word {
        words.push(word);
    }
    words
}

/// Runs `program args` without waiting; its exit is collected on a thread.
fn launch(program: &str, args: &[String], cwd: Option<&Path>) -> Result<(), String> {
    let mut command = Command::new(program);
    command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    if let Some(cwd) = cwd {
        command.current_dir(cwd);
    }
    let mut child = command
        .spawn()
        .map_err(|e| format!("Could not run {program}: {e}"))?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

/// The command-line program of an editor: inside its app bundle on macOS,
/// else on PATH.
fn editor_cli(kind: &EditorChoice) -> Option<String> {
    let (bundles, name): (&[&str], &str) = match kind {
        EditorChoice::VsCode => (
            &["/Applications/Visual Studio Code.app/Contents/Resources/app/bin/code"],
            "code",
        ),
        // Cursor's desktop app is named Grok Build since 2026-11-30; its
        // bundle still ships the `cursor` program.
        EditorChoice::Cursor => (
            &[
                "/Applications/Cursor.app/Contents/Resources/app/bin/cursor",
                "/Applications/Grok Build.app/Contents/Resources/app/bin/cursor",
            ],
            "cursor",
        ),
        EditorChoice::Zed => (&["/Applications/Zed.app/Contents/MacOS/cli"], "zed"),
        _ => return None,
    };
    if cfg!(target_os = "macos") {
        for bundle in bundles {
            if Path::new(bundle).exists() {
                return Some(bundle.to_string());
            }
            let home_bundle = dirs::home_dir().map(|h| h.join(bundle.trim_start_matches('/')));
            if let Some(path) = home_bundle.filter(|p| p.exists()) {
                return Some(path.to_string_lossy().into_owned());
            }
        }
    }
    which(name)
}

fn which(name: &str) -> Option<String> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .chain(["/opt/homebrew/bin", "/usr/local/bin"].map(PathBuf::from))
        .map(|dir| dir.join(name))
        .find(|candidate| candidate.is_file())
        .map(|p| p.to_string_lossy().into_owned())
}

pub fn editor_label(kind: &EditorChoice) -> &'static str {
    match kind {
        EditorChoice::VsCode => "VS Code",
        EditorChoice::Cursor => "Cursor",
        EditorChoice::Zed => "Zed",
        EditorChoice::Custom(_) => "custom command",
        EditorChoice::System | EditorChoice::Auto => "default app",
    }
}

/// The editor `Auto` picks for a session running in `host_app` (the app
/// name the jump-back code found, e.g. "Cursor").
pub fn auto_editor(host_app: Option<&str>) -> EditorChoice {
    let host = host_app.unwrap_or("").to_ascii_lowercase();
    if host.contains("cursor") || host.contains("grok build") {
        EditorChoice::Cursor
    } else if host.contains("visual studio code") || host == "code" || host.contains("vscode") {
        EditorChoice::VsCode
    } else if host.contains("zed") {
        EditorChoice::Zed
    } else {
        EditorChoice::System
    }
}

/// Opens `path` at `line` in `choice`. Returns the editor's name.
pub fn open_in_editor(
    path: &Path,
    line: Option<u32>,
    choice: &EditorChoice,
    host_app: Option<&str>,
) -> Result<String, String> {
    if !path.is_absolute() {
        return Err("The path must be absolute.".into());
    }
    let choice = match choice {
        EditorChoice::Auto => auto_editor(host_app),
        other => other.clone(),
    };
    let file = path.to_string_lossy().into_owned();
    let at = format!("{file}:{}", line.unwrap_or(1).max(1));
    match &choice {
        EditorChoice::VsCode | EditorChoice::Cursor => {
            let cli = editor_cli(&choice)
                .ok_or_else(|| format!("{} is not installed.", editor_label(&choice)))?;
            launch(&cli, &["-g".into(), at], None)?;
        }
        EditorChoice::Zed => {
            let cli = editor_cli(&choice).ok_or("Zed is not installed.")?;
            launch(&cli, &[at], None)?;
        }
        EditorChoice::Custom(template) => {
            let words = split_command(template);
            let (program, args) = words.split_first().ok_or("The editor command is empty.")?;
            let line = line.unwrap_or(1).max(1).to_string();
            let args: Vec<String> = args
                .iter()
                .map(|a| a.replace("{file}", &file).replace("{line}", &line))
                .collect();
            launch(program, &args, None)?;
        }
        EditorChoice::System | EditorChoice::Auto => {
            // The agent may have written the file: open it as text, never
            // run it (`open` alone runs a `.command` or `.app`).
            if cfg!(target_os = "macos") {
                launch("open", &["-t".to_string(), file], None)?;
            } else {
                if file.ends_with(".desktop") {
                    return Err(
                        "Opening a .desktop file would run it: pick an editor in Settings › Review."
                            .into(),
                    );
                }
                launch("xdg-open", &[file], None)?;
            }
        }
    }
    Ok(editor_label(&choice).to_string())
}

/// The diff tool set in git (`diff.tool`, else `merge.tool`), if any.
pub fn git_diff_tool(root: &Path) -> Option<String> {
    git_text(root, &["config", "--get", "diff.tool"])
        .filter(|t| !t.is_empty())
        .or_else(|| git_text(root, &["config", "--get", "merge.tool"]).filter(|t| !t.is_empty()))
}

/// A folder under the temp folder for one diff, removed after a day.
fn diff_scratch() -> Result<PathBuf, String> {
    // The person's own cache folder, not the shared /tmp: the copies are
    // their source files.
    let parent = dirs::cache_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join("c9watch-diff");
    if let Ok(entries) = std::fs::read_dir(&parent) {
        for entry in entries.flatten() {
            let old = std::fs::symlink_metadata(entry.path())
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| t.elapsed().ok())
                .is_some_and(|age| age > Duration::from_secs(24 * 60 * 60));
            if old {
                let _ = std::fs::remove_dir_all(entry.path());
            }
        }
    }
    let dir = parent.join(uuid::Uuid::new_v4().to_string());
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&parent, std::fs::Permissions::from_mode(0o700));
    }
    Ok(dir)
}

/// Copies of `paths` as they were in `base` and as they are now, in two
/// folders `before/` and `after/`. Missing sides are empty files.
fn write_sides(root: &Path, base: &str, paths: &[String]) -> Result<(PathBuf, PathBuf), String> {
    let dir = diff_scratch()?;
    let before = dir.join("before");
    let after = dir.join("after");
    for path in paths {
        let relative = Path::new(path);
        if relative.is_absolute()
            || relative
                .components()
                .any(|c| matches!(c, std::path::Component::ParentDir))
        {
            return Err(format!("Not a path inside the repository: {path}"));
        }
        let old = if base == EMPTY_TREE {
            Vec::new()
        } else {
            git(root, &["show", &format!("{base}:{path}")], &[0]).unwrap_or_default()
        };
        let new = std::fs::read(root.join(relative)).unwrap_or_default();
        for (side, bytes) in [(&before, old), (&after, new)] {
            let target = side.join(relative);
            if let Some(parent) = target.parent() {
                std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
            std::fs::write(&target, bytes).map_err(|e| e.to_string())?;
        }
    }
    Ok((before, after))
}

/// Opens the diff of `paths` (relative to `root`) between `base` and the
/// working tree in `choice`. Returns the tool's name.
pub fn open_diff_tool(
    root: &Path,
    base: &str,
    paths: &[String],
    choice: &DiffToolChoice,
) -> Result<String, String> {
    if git_root(root).map(|r| real_path(&r)) != Some(real_path(root)) {
        return Err("Not a git repository root.".into());
    }
    let base = verified_commit(root, base).ok_or("The base commit was not found.")?;
    if paths.is_empty() {
        return Err("No file to compare.".into());
    }
    let paths: Vec<String> = paths.iter().take(MAX_FILES).cloned().collect();
    match choice {
        DiffToolChoice::Git => {
            let tool = git_diff_tool(root).ok_or(
                "git has no diff tool set (diff.tool). Pick one in Settings › Review, or run git config --global diff.tool <name>.",
            )?;
            if base == EMPTY_TREE {
                return Err("git difftool needs a commit to compare with.".into());
            }
            let mut args: Vec<String> = vec![
                "--literal-pathspecs".into(),
                "--no-optional-locks".into(),
                "-C".into(),
                root.to_string_lossy().into_owned(),
                "difftool".into(),
                "--no-prompt".into(),
            ];
            if paths.len() > 1 {
                args.push("--dir-diff".into());
            }
            args.push(base.clone());
            args.push("--".into());
            args.extend(paths.iter().cloned());
            launch("git", &args, Some(root))?;
            Ok(tool)
        }
        DiffToolChoice::VsCode | DiffToolChoice::Cursor => {
            let editor = if *choice == DiffToolChoice::VsCode {
                EditorChoice::VsCode
            } else {
                EditorChoice::Cursor
            };
            let cli = editor_cli(&editor)
                .ok_or_else(|| format!("{} is not installed.", editor_label(&editor)))?;
            let (before, after) = write_sides(root, &base, &paths)?;
            // One tab per file: these editors compare files, not folders.
            for path in paths.iter().take(20) {
                let old = before.join(path).to_string_lossy().into_owned();
                let new = if root.join(path).exists() {
                    root.join(path)
                } else {
                    after.join(path)
                };
                launch(
                    &cli,
                    &["--diff".into(), old, new.to_string_lossy().into_owned()],
                    None,
                )?;
            }
            Ok(editor_label(&editor).to_string())
        }
        DiffToolChoice::Zed => {
            let cli = editor_cli(&EditorChoice::Zed).ok_or("Zed is not installed.")?;
            let (before, after) = write_sides(root, &base, &paths)?;
            let (old, new) = sides_for(&before, &after, root, &paths);
            launch(&cli, &["--diff".into(), old, new], None)?;
            Ok("Zed".into())
        }
        DiffToolChoice::Custom(template) => {
            let words = split_command(template);
            let (program, args) = words.split_first().ok_or("The diff command is empty.")?;
            let (before, after) = write_sides(root, &base, &paths)?;
            let (old, new) = sides_for(&before, &after, root, &paths);
            let args: Vec<String> = args
                .iter()
                .map(|a| a.replace("$LOCAL", &old).replace("$REMOTE", &new))
                .collect();
            launch(program, &args, Some(root))?;
            Ok("custom command".into())
        }
    }
}

/// The two sides to hand a tool: the two files for one path (the working
/// tree file itself when it exists, so edits there are kept), else the two
/// folders.
fn sides_for(before: &Path, after: &Path, root: &Path, paths: &[String]) -> (String, String) {
    if let [path] = paths {
        let new = if root.join(path).exists() {
            root.join(path)
        } else {
            after.join(path)
        };
        return (
            before.join(path).to_string_lossy().into_owned(),
            new.to_string_lossy().into_owned(),
        );
    }
    (
        before.to_string_lossy().into_owned(),
        after.to_string_lossy().into_owned(),
    )
}

#[cfg(test)]
#[path = "changes_tests.rs"]
mod tests;
