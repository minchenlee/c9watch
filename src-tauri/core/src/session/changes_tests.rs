use super::*;
use crate::session::review::SessionReview;
use std::process::Command;

fn run(dir: &Path, args: &[&str]) {
    let status = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args([
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
            "-c",
            "commit.gpgsign=false",
        ])
        .args(args)
        .env("GIT_COMMITTER_DATE", "2026-03-10T10:00:00Z")
        .env("GIT_AUTHOR_DATE", "2026-03-10T10:00:00Z")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .expect("git");
    assert!(status.success(), "git {args:?}");
}

fn repo() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    run(dir.path(), &["init", "-q", "-b", "main"]);
    std::fs::write(dir.path().join("a.txt"), "one\ntwo\nthree\n").unwrap();
    std::fs::write(dir.path().join("old.txt"), "untouched\n").unwrap();
    run(dir.path(), &["add", "."]);
    run(dir.path(), &["commit", "-q", "-m", "first"]);
    dir
}

fn review(project: &Path, started_at: &str, edited: &[&str]) -> SessionReview {
    let items: Vec<serde_json::Value> = edited
        .iter()
        .enumerate()
        .map(|(i, path)| {
            serde_json::json!({
                "path": project.join(path).to_string_lossy(),
                "displayPath": path,
                "edits": 1, "seq": i, "lastSeq": i,
                "timestamp": started_at
            })
        })
        .collect();
    serde_json::from_value(serde_json::json!({
        "schema": 1,
        "sessionKey": "claudeCode:s1",
        "sessionId": "s1",
        "provider": "claudeCode",
        "projectPath": project.to_string_lossy(),
        "startedAt": started_at,
        "endedAs": "saidDone",
        "verdict": {"level": "clear", "text": ""},
        "flags": [],
        "files": {"count": edited.len(), "items": items},
        "commands": {"count": 0, "failed": 0, "items": []},
        "facts": {"activeMs": 0, "waits": 0, "waitMs": 0, "cost": null, "subagents": 0}
    }))
    .unwrap()
}

fn now_iso() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

#[test]
fn the_diff_lists_edited_and_new_files_against_the_commit_before_the_start() {
    let dir = repo();
    let started = (chrono::Utc::now() - chrono::Duration::seconds(30))
        .to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    std::fs::write(dir.path().join("a.txt"), "one\nTWO\nthree\nfour\n").unwrap();
    std::fs::write(dir.path().join("new.txt"), "fresh\n").unwrap();
    let review = review(dir.path(), &started, &["a.txt"]);
    let changes = session_changes(
        &review,
        None,
        &BaselineStore::default(),
        None,
        chrono::Utc::now().timestamp_millis(),
    );
    assert_eq!(changes.note, None);
    let base = changes.base.unwrap();
    assert_eq!(base.source, BaseSource::BeforeStart);
    assert_eq!(base.subject.as_deref(), Some("first"));
    let paths: Vec<&str> = changes.files.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(
        paths,
        ["a.txt", "new.txt"],
        "the edited file first, old.txt left out"
    );
    let a = &changes.files[0];
    assert!(a.recorded);
    assert_eq!((a.added, a.removed), (2, 1));
    let lines: Vec<(LineKind, &str, Option<u32>, Option<u32>)> = a.hunks[0]
        .lines
        .iter()
        .map(|l| (l.kind, l.text.as_str(), l.old, l.new))
        .collect();
    assert_eq!(
        lines,
        [
            (LineKind::Ctx, "one", Some(1), Some(1)),
            (LineKind::Del, "two", Some(2), None),
            (LineKind::Add, "TWO", None, Some(2)),
            (LineKind::Ctx, "three", Some(3), Some(3)),
            (LineKind::Add, "four", None, Some(4)),
        ]
    );
    let new = &changes.files[1];
    assert!(!new.recorded);
    assert_eq!(new.status, FileStatus::Added);
    assert_eq!(new.added, 1);
    assert!(!changes.base_choices.is_empty());
}

#[test]
fn commits_made_during_the_session_are_in_the_diff() {
    let dir = repo();
    let started = now_iso();
    // The commit's date is fixed in the past, so the base is that commit's
    // parent only through the written-down base.
    std::fs::write(dir.path().join("a.txt"), "changed\n").unwrap();
    run(dir.path(), &["commit", "-q", "-am", "agent"]);
    let mut store = BaselineStore::default();
    let first = git_text(dir.path(), &["rev-parse", "HEAD~1"]).unwrap();
    store.sessions.insert(
        "claudeCode:s1".into(),
        Baseline {
            root: real_path(dir.path()).to_string_lossy().into(),
            commit: first.clone(),
            at: started.clone(),
            dirty: vec![],
        },
    );
    let review = review(&real_path(dir.path()), &started, &[]);
    let changes = session_changes(
        &review,
        None,
        &store,
        None,
        chrono::Utc::now().timestamp_millis(),
    );
    let base = changes.base.unwrap();
    assert_eq!(base.source, BaseSource::Recorded);
    assert_eq!(base.commit, first);
    assert_eq!(changes.files.len(), 1);
    assert_eq!(changes.files[0].path, "a.txt");
}

#[test]
fn a_chosen_base_must_be_a_commit_id() {
    let dir = repo();
    let review = review(dir.path(), &now_iso(), &[]);
    for bad in ["--output=/tmp/x", "HEAD", "zzzz", "abc"] {
        let changes = session_changes(&review, Some(bad), &BaselineStore::default(), None, 0);
        assert_ne!(changes.base.unwrap().source, BaseSource::Chosen, "{bad}");
    }
    let head = git_text(dir.path(), &["rev-parse", "HEAD"]).unwrap();
    let changes = session_changes(
        &review,
        Some(&head[..8]),
        &BaselineStore::default(),
        None,
        0,
    );
    let base = changes.base.unwrap();
    assert_eq!(base.source, BaseSource::Chosen);
    assert_eq!(base.commit, head);
}

#[test]
fn no_repository_gives_a_note() {
    let dir = tempfile::tempdir().unwrap();
    let review = review(dir.path(), &now_iso(), &[]);
    let changes = session_changes(&review, None, &BaselineStore::default(), None, 0);
    assert!(changes.repo_root.is_none());
    assert!(changes.note.is_some());
}

#[test]
fn baselines_are_written_once_and_used_only_near_the_start() {
    let dir = repo();
    std::fs::write(dir.path().join("a.txt"), "dirty\n").unwrap();
    let data = tempfile::tempdir().unwrap();
    let path = data.path().join(BASELINES_FILE_NAME);
    let sessions = vec![("claudeCode:s1".to_string(), dir.path().to_path_buf())];
    assert_eq!(record_baselines(&path, &sessions).unwrap(), 1);
    assert_eq!(record_baselines(&path, &sessions).unwrap(), 0);
    let store = BaselineStore::load(&path);
    let baseline = &store.sessions["claudeCode:s1"];
    assert_eq!(baseline.dirty, ["a.txt"]);
    let root = real_path(dir.path());
    // Written down an hour after the session started: not used.
    let started = (chrono::Utc::now() - chrono::Duration::hours(1))
        .to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    assert!(store
        .for_review(&review(&root, &started, &[]), &root)
        .is_none());
    let started = now_iso();
    assert!(store
        .for_review(&review(&root, &started, &[]), &root)
        .is_some());
}

#[test]
fn command_lines_split_like_a_shell_without_one() {
    assert_eq!(
        split_command(r#"ksdiff --partial-changeset "$LOCAL" '$REMOTE'"#),
        ["ksdiff", "--partial-changeset", "$LOCAL", "$REMOTE"]
    );
    assert_eq!(
        split_command(r#"/Applications/My\ Tool.app/bin/x -a "b c""#),
        ["/Applications/My Tool.app/bin/x", "-a", "b c"]
    );
    assert_eq!(split_command("  "), Vec::<String>::new());
    assert_eq!(split_command(r#"x """#), ["x", ""]);
}

#[test]
fn the_auto_editor_follows_the_app_the_session_runs_in() {
    assert_eq!(auto_editor(Some("Cursor")), EditorChoice::Cursor);
    assert_eq!(auto_editor(Some("Grok Build")), EditorChoice::Cursor);
    assert_eq!(
        auto_editor(Some("Visual Studio Code")),
        EditorChoice::VsCode
    );
    assert_eq!(auto_editor(Some("Zed")), EditorChoice::Zed);
    assert_eq!(auto_editor(Some("Ghostty")), EditorChoice::System);
    assert_eq!(auto_editor(None), EditorChoice::System);
}

#[test]
fn diff_sides_refuse_paths_outside_the_repository() {
    let dir = repo();
    let head = git_text(dir.path(), &["rev-parse", "HEAD"]).unwrap();
    let err = open_diff_tool(
        &real_path(dir.path()),
        &head,
        &["../x".into()],
        &DiffToolChoice::Custom("true".into()),
    );
    assert!(err.is_err());
    let ok = write_sides(dir.path(), &head, &["a.txt".into()]).unwrap();
    assert_eq!(
        std::fs::read_to_string(ok.0.join("a.txt")).unwrap(),
        "one\ntwo\nthree\n"
    );
}

#[test]
fn choices_round_trip_as_json() {
    let custom: EditorChoice =
        serde_json::from_str(r#"{"kind":"custom","command":"subl {file}:{line}"}"#).unwrap();
    assert_eq!(custom, EditorChoice::Custom("subl {file}:{line}".into()));
    let git: DiffToolChoice = serde_json::from_str(r#"{"kind":"git"}"#).unwrap();
    assert_eq!(git, DiffToolChoice::Git);
    let vscode: DiffToolChoice = serde_json::from_str(r#"{"kind":"vsCode"}"#).unwrap();
    assert_eq!(vscode, DiffToolChoice::VsCode);
}

#[test]
fn bracketed_paths_are_literal_and_reading_takes_no_index_lock() {
    let dir = tempfile::tempdir().unwrap();
    run(dir.path(), &["init", "-q", "-b", "main"]);
    for path in ["r/[id]/p.txt", "r/i/p.txt"] {
        std::fs::create_dir_all(dir.path().join(path).parent().unwrap()).unwrap();
        std::fs::write(dir.path().join(path), "one\n").unwrap();
    }
    run(dir.path(), &["add", "."]);
    run(dir.path(), &["commit", "-q", "-m", "first"]);
    let started = (chrono::Utc::now() - chrono::Duration::seconds(30))
        .to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    std::fs::write(dir.path().join("r/[id]/p.txt"), "one\ntwo\n").unwrap();
    std::fs::write(dir.path().join("r/i/p.txt"), "one\nthree\n").unwrap();
    let index = dir.path().join(".git/index");
    let before = std::fs::metadata(&index).unwrap().modified().unwrap();
    std::thread::sleep(std::time::Duration::from_millis(20));
    let review = review(dir.path(), &started, &["r/[id]/p.txt"]);
    let changes = session_changes(
        &review,
        None,
        &BaselineStore::default(),
        None,
        chrono::Utc::now().timestamp_millis(),
    );
    let file = changes
        .files
        .iter()
        .find(|f| f.path == "r/[id]/p.txt")
        .unwrap();
    assert_eq!(
        (file.added, file.removed),
        (1, 0),
        "only its own hunk, not r/i/p.txt"
    );
    let texts: Vec<&str> = file.hunks[0]
        .lines
        .iter()
        .map(|l| l.text.as_str())
        .collect();
    assert_eq!(texts, ["one", "two"]);
    assert_eq!(
        std::fs::metadata(&index).unwrap().modified().unwrap(),
        before,
        "git did not refresh the index"
    );
}
