//! Lookup of Claude Code transcript files under `~/.claude/projects/*/<id>.jsonl`.

use std::path::{Path, PathBuf};

/// Find the transcript JSONL for a Claude Code session in any project directory
/// under the user's home. The first matching project directory (in `read_dir`
/// order) wins.
pub fn find_claude_session_file(session_id: &str) -> Option<PathBuf> {
    find_claude_session_file_under(&dirs::home_dir()?, session_id)
}

/// Same as [`find_claude_session_file`], with an explicit home directory.
pub fn find_claude_session_file_under(home: &Path, session_id: &str) -> Option<PathBuf> {
    find_session_file_in_projects_dir(&home.join(".claude").join("projects"), session_id)
}

/// The transcripts of subagents (`agent-<id>.jsonl`) anywhere below
/// `folders`, each the `subagents` folder of a session. Links are skipped:
/// they point at a transcript that is listed by itself.
pub(crate) fn subagent_transcripts(mut folders: Vec<PathBuf>) -> Vec<PathBuf> {
    let mut found = Vec::new();
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(&folder).into_iter().flatten().flatten() {
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if kind.is_dir() {
                folders.push(entry.path());
            } else if kind.is_file() && name.starts_with("agent-") && name.ends_with(".jsonl") {
                found.push(entry.path());
            }
        }
    }
    found
}

/// A session id that names one file inside a project directory: not
/// empty, not absolute, and without separators, `..` or NUL.
fn is_plain_session_id(session_id: &str) -> bool {
    !session_id.is_empty()
        && !session_id.contains(['/', '\\', '\0'])
        && !session_id.contains("..")
        && !Path::new(session_id).is_absolute()
}

/// The transcripts of one projects folder by file name, as the last scan
/// of its project directories found them.
///
/// A lookup used to list the projects folder and test every project
/// directory for the file. `history` does one lookup per session, and a
/// home with thousands of project directories spent most of its time
/// there. A scan now answers every lookup until one misses.
static TRANSCRIPTS: std::sync::Mutex<Vec<TranscriptIndex>> = std::sync::Mutex::new(Vec::new());

/// How many projects folders keep a scan: the user's, and a few more for
/// callers that name another home.
const KEPT_SCANS: usize = 8;

/// How long a scan answers "not there" without scanning again. `history`
/// asks for many sessions whose transcript was deleted; scanning for each
/// of them was slower than the lookups this index replaced.
const MISS_TRUSTED_FOR: std::time::Duration = std::time::Duration::from_millis(250);

struct TranscriptIndex {
    scanned: std::time::Instant,
    projects_dir: PathBuf,
    by_name: std::collections::HashMap<std::ffi::OsString, PathBuf>,
}

/// Every `*.jsonl` directly inside a child directory of `projects_dir`.
/// Of two with one name, the first in `read_dir` order is kept, which is
/// the one a scan for that name alone would find.
fn scan_transcripts(projects_dir: &Path) -> TranscriptIndex {
    let mut by_name = std::collections::HashMap::new();
    for project in std::fs::read_dir(projects_dir)
        .into_iter()
        .flatten()
        .flatten()
    {
        let Ok(files) = std::fs::read_dir(project.path()) else {
            continue;
        };
        for file in files.flatten() {
            let name = file.file_name();
            if Path::new(&name)
                .extension()
                .is_some_and(|ext| ext == "jsonl")
            {
                by_name.entry(name).or_insert_with(|| file.path());
            }
        }
    }
    TranscriptIndex {
        scanned: std::time::Instant::now(),
        projects_dir: projects_dir.to_path_buf(),
        by_name,
    }
}

/// Find `<session_id>.jsonl` in the direct child directories of
/// `projects_dir`. Files at the `projects_dir` level are ignored. An id
/// that is not a plain file name (`is_plain_session_id`) finds nothing, so
/// a caller's id can never reach outside the project directories.
///
/// The answer comes from the last scan when the file it names is still
/// there. A name the scan did not see is "not there" for
/// [`MISS_TRUSTED_FOR`] after the scan, so a transcript is found at most
/// that long after it is first written. Anything else (no scan yet,
/// another folder, a file that is gone) scans again.
pub(crate) fn find_session_file_in_projects_dir(
    projects_dir: &Path,
    session_id: &str,
) -> Option<PathBuf> {
    if !is_plain_session_id(session_id) {
        return None;
    }
    let name = std::ffi::OsString::from(format!("{session_id}.jsonl"));
    let mut scans = TRANSCRIPTS.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(known) = scans.iter().find(|i| i.projects_dir == projects_dir) {
        match known.by_name.get(&name) {
            Some(path) if path.exists() => return Some(path.clone()),
            // Moved or deleted: scan again.
            Some(_) => {}
            None if known.scanned.elapsed() < MISS_TRUSTED_FOR => return None,
            None => {}
        }
    }
    let fresh = scan_transcripts(projects_dir);
    let found = fresh.by_name.get(&name).cloned();
    scans.retain(|i| i.projects_dir != projects_dir);
    if scans.len() >= KEPT_SCANS {
        scans.remove(0);
    }
    scans.push(fresh);
    found
}

#[cfg(test)]
mod tests {
    use super::find_claude_session_file_under;

    const SESSION_ID: &str = "ffffffff-ffff-ffff-ffff-ffffffffffff";

    #[test]
    fn finds_session_file_in_second_project_dir() {
        let home = tempfile::tempdir().unwrap();
        let projects = home.path().join(".claude").join("projects");
        let first = projects.join("-first-project");
        let second = projects.join("-second-project");
        std::fs::create_dir_all(&first).unwrap();
        std::fs::create_dir_all(&second).unwrap();
        std::fs::write(first.join("other.jsonl"), "").unwrap();
        let jsonl = second.join(format!("{SESSION_ID}.jsonl"));
        std::fs::write(&jsonl, "").unwrap();

        assert_eq!(
            find_claude_session_file_under(home.path(), SESSION_ID),
            Some(jsonl)
        );
    }

    #[test]
    fn missing_session_file_returns_none() {
        let home = tempfile::tempdir().unwrap();
        let project = home.path().join(".claude").join("projects").join("-p");
        std::fs::create_dir_all(&project).unwrap();

        assert_eq!(
            find_claude_session_file_under(home.path(), SESSION_ID),
            None
        );
    }

    #[test]
    fn missing_projects_dir_returns_none() {
        let home = tempfile::tempdir().unwrap();
        assert_eq!(
            find_claude_session_file_under(home.path(), SESSION_ID),
            None
        );
    }

    /// An id that is a path, or climbs out with `..`, finds nothing, even
    /// where `<id>.jsonl` exists; a plain id is still found.
    #[test]
    fn path_like_ids_find_nothing() {
        let home = tempfile::tempdir().unwrap();
        let projects = home.path().join(".claude").join("projects");
        let project = projects.join("-p");
        std::fs::create_dir_all(&project).unwrap();
        std::fs::write(project.join(format!("{SESSION_ID}.jsonl")), "").unwrap();
        let outside = home.path().join("secret");
        std::fs::write(home.path().join("secret.jsonl"), "").unwrap();
        std::fs::write(projects.join("up.jsonl"), "").unwrap();

        for id in [
            outside.to_str().unwrap(),
            "../../../secret",
            "../up",
            "..",
            "",
            "a\0b",
        ] {
            assert_eq!(
                find_claude_session_file_under(home.path(), id),
                None,
                "{id}"
            );
        }
        assert_eq!(
            find_claude_session_file_under(home.path(), SESSION_ID),
            Some(project.join(format!("{SESSION_ID}.jsonl")))
        );
    }

    #[test]
    fn file_at_projects_level_is_skipped() {
        let home = tempfile::tempdir().unwrap();
        let projects = home.path().join(".claude").join("projects");
        std::fs::create_dir_all(&projects).unwrap();
        std::fs::write(projects.join(format!("{SESSION_ID}.jsonl")), "").unwrap();

        assert_eq!(
            find_claude_session_file_under(home.path(), SESSION_ID),
            None
        );
    }

    #[test]
    fn a_new_file_is_found_after_the_miss_window_and_a_gone_one_is_not() {
        let home = tempfile::tempdir().unwrap();
        let projects = home.path().join(".claude").join("projects");
        let first = projects.join("-first");
        std::fs::create_dir_all(&first).unwrap();
        let a = first.join("aaaaaaaa-0000-0000-0000-000000000001.jsonl");
        std::fs::write(&a, "").unwrap();
        let find = |id: &str| find_claude_session_file_under(home.path(), id);
        assert_eq!(
            find("aaaaaaaa-0000-0000-0000-000000000001"),
            Some(a.clone())
        );

        // A file and a project directory made after the scan are found
        // once the scan's "not there" is no longer trusted.
        let second = projects.join("-second");
        std::fs::create_dir_all(&second).unwrap();
        let b = second.join("bbbbbbbb-0000-0000-0000-000000000002.jsonl");
        std::fs::write(&b, "").unwrap();
        std::thread::sleep(super::MISS_TRUSTED_FOR + std::time::Duration::from_millis(50));
        assert_eq!(
            find("bbbbbbbb-0000-0000-0000-000000000002"),
            Some(b.clone())
        );
        assert_eq!(
            find("aaaaaaaa-0000-0000-0000-000000000001"),
            Some(a.clone())
        );

        // A file that moved to another project directory.
        let moved = second.join("aaaaaaaa-0000-0000-0000-000000000001.jsonl");
        std::fs::rename(&a, &moved).unwrap();
        assert_eq!(
            find("aaaaaaaa-0000-0000-0000-000000000001"),
            Some(moved.clone())
        );

        std::fs::remove_file(&moved).unwrap();
        assert_eq!(find("aaaaaaaa-0000-0000-0000-000000000001"), None);
        // Not a transcript, not inside a project directory, not a plain id.
        std::fs::write(second.join("notes.txt"), "").unwrap();
        std::fs::write(projects.join("cccccccc.jsonl"), "").unwrap();
        assert_eq!(find("notes"), None);
        assert_eq!(find("cccccccc"), None);
        assert_eq!(
            find("../-second/bbbbbbbb-0000-0000-0000-000000000002"),
            None
        );
    }
}
