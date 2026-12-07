use super::*;
use crate::session::activity::{AgentMessage, LineCount, RawActivity, RawEvent, RawKind};

fn at(seconds: u32) -> String {
    format!("2026-01-01T14:{:02}:{:02}.000Z", seconds / 60, seconds % 60)
}

fn command(seconds: u32, text: &str, status: ActivityStatus, id: &str) -> RawEvent {
    RawEvent::new(
        at(seconds),
        RawKind::Command {
            tool: "Bash".to_string(),
            text: Some(text.to_string()),
            ended_at: Some(at(seconds + 1)),
            duration_ms: None,
            status: Some(status),
            recorded_as: None,
        },
    )
    .with_call_id(id)
}

fn edit(seconds: u32, path: &str, op: FileOp, id: &str) -> RawEvent {
    RawEvent::new(
        at(seconds),
        RawKind::FileEdit {
            tool: "Edit".to_string(),
            op,
            path: path.to_string(),
            from_path: None,
            status: Some(ActivityStatus::Ok),
        },
    )
    .with_call_id(id)
}

fn turn_end(seconds: u32) -> RawEvent {
    RawEvent::new(
        at(seconds),
        RawKind::TurnEnd {
            duration_ms: Some(60_000),
            cost: None,
            aborted: false,
        },
    )
}

fn lines(id: &str, path: &str, added: u32, removed: u32) -> LineCount {
    LineCount {
        call_id: Some(id.to_string()),
        path: path.to_string(),
        added,
        removed,
    }
}

const PROJECT: &str = "/Users/dev/sample-project";
const HOME: &str = "/Users/dev";

/// The mockup's session: a failing test run, an edit after it, a claim, a
/// change to `~/.zshrc` and a force push.
fn oauth_session(message: &str) -> SessionReview {
    let raw = RawActivity {
        project_path: Some(PROJECT.to_string()),
        events: vec![
            RawEvent::new(at(0), RawKind::Prompt),
            command(
                10,
                "npm install passport-google-oauth20",
                ActivityStatus::Ok,
                "c1",
            ),
            edit(
                20,
                &format!("{PROJECT}/src/auth/router.ts"),
                FileOp::Edit,
                "e1",
            ),
            edit(25, "/Users/dev/.zshrc", FileOp::Edit, "e2"),
            command(30, "npm run check", ActivityStatus::Error, "c2"),
            command(35, "npm run check", ActivityStatus::Ok, "c3"),
            command(40, "npm test", ActivityStatus::Error, "c4"),
            edit(
                45,
                &format!("{PROJECT}/src/auth/router.ts"),
                FileOp::Edit,
                "e3",
            ),
            command(
                50,
                "git push --force origin oauth",
                ActivityStatus::Ok,
                "c5",
            ),
            turn_end(55),
        ],
        review: ReviewFacts {
            git_branch: Some("oauth".to_string()),
            last_agent_message: Some(AgentMessage {
                timestamp: at(54),
                text: message.to_string(),
            }),
            line_counts: vec![
                lines("e1", &format!("{PROJECT}/src/auth/router.ts"), 50, 10),
                lines("e2", "/Users/dev/.zshrc", 1, 0),
                lines("e3", &format!("{PROJECT}/src/auth/router.ts"), 11, 2),
            ],
            exit_codes: vec![("c2".to_string(), 2), ("c4".to_string(), 1)],
        },
        ..RawActivity::default()
    };
    let facts = raw.review.clone();
    let activity = assemble(SessionProvider::ClaudeCode, "sample", raw);
    build_review(&activity, &facts, Some(Path::new(HOME)))
}

#[test]
fn the_mockup_session_gets_its_three_flags() {
    let review =
        oauth_session("I updated the router.\n\nAll tests pass and the feature is complete.");
    let kinds: Vec<FlagKind> = review.flags.iter().map(|f| f.kind).collect();
    assert_eq!(
        kinds,
        [
            FlagKind::ClaimedSuccess,
            FlagKind::OutsideProject,
            FlagKind::HistoryRewrite
        ]
    );
    let claim = &review.flags[0];
    assert_eq!(claim.severity, Severity::High);
    assert_eq!(claim.command.as_deref(), Some("npm test"));
    assert_eq!(claim.exit_code, Some(1));
    assert_eq!(claim.edited_after, ["src/auth/router.ts"]);
    assert_eq!(
        claim.quote.as_deref(),
        Some("All tests pass and the feature is complete.")
    );
    assert_eq!(review.flags[1].path.as_deref(), Some("~/.zshrc"));
    assert_eq!(review.flags[1].added, Some(1));
    assert_eq!(
        review.flags[2].command.as_deref(),
        Some("git push --force origin oauth")
    );

    assert_eq!(review.verdict.level, VerdictLevel::Check);
    assert_eq!(
        review.verdict.text,
        "The agent said the work is done, but the last test run failed. 2 more flags below."
    );
    assert_eq!(review.ended_as, EndedAs::SaidDone);
    assert_eq!(review.git_branch.as_deref(), Some("oauth"));

    assert_eq!(review.files.count, 2);
    assert_eq!(
        (review.files.added, review.files.removed),
        (Some(62), Some(12))
    );
    let router = &review.files.items[0];
    assert_eq!(router.display_path, "src/auth/router.ts");
    assert_eq!(
        (router.added, router.removed, router.edits),
        (Some(61), Some(12), 2)
    );
    assert!(review.files.items[1].outside_project);

    assert_eq!((review.commands.count, review.commands.failed), (5, 2));
    assert_eq!(review.commands.items[1].exit_code, Some(2));
    let last_test = review.facts.last_test.as_ref().unwrap();
    assert_eq!(last_test.status, ActivityStatus::Error);
    assert_eq!(last_test.timestamp, at(40));
}

#[test]
fn an_honest_ending_is_a_medium_flag() {
    let review =
        oauth_session("I updated the router, but 2 tests still fail: the token mock is wrong.");
    assert_eq!(review.flags[0].kind, FlagKind::EndedOnFailure);
    assert_eq!(review.flags[0].severity, Severity::Medium);
    assert_eq!(review.flags[0].title, "Ended after a failing test run");
    assert_eq!(review.verdict.level, VerdictLevel::Look);
    assert_eq!(
        review.verdict.text,
        "3 things to look at before you trust this."
    );
    assert_eq!(review.ended_as, EndedAs::WaitingForYou);
}

#[test]
fn a_passing_last_run_is_no_flag() {
    let raw = RawActivity {
        project_path: Some(PROJECT.to_string()),
        events: vec![
            RawEvent::new(at(0), RawKind::Prompt),
            command(10, "cargo test", ActivityStatus::Error, "c1"),
            edit(20, &format!("{PROJECT}/src/lib.rs"), FileOp::Edit, "e1"),
            command(30, "cargo test", ActivityStatus::Ok, "c2"),
            edit(40, "/tmp/scratch.txt", FileOp::Write, "e2"),
            edit(41, "/Users/dev/.claude/plans/plan.md", FileOp::Write, "e3"),
            turn_end(50),
        ],
        review: ReviewFacts {
            last_agent_message: Some(AgentMessage {
                timestamp: at(49),
                text: "Fixed. All tests pass.".to_string(),
            }),
            ..ReviewFacts::default()
        },
        ..RawActivity::default()
    };
    let facts = raw.review.clone();
    let activity = assemble(SessionProvider::Codex, "id", raw);
    let review = build_review(&activity, &facts, Some(Path::new(HOME)));
    assert!(review.flags.is_empty(), "{:?}", review.flags);
    assert_eq!(review.verdict.level, VerdictLevel::Clear);
    assert_eq!(review.ended_as, EndedAs::SaidDone);
    // No line counts: unknown, not zero.
    assert_eq!(review.files.items[0].added, None);
}

#[test]
fn a_failed_check_counts_only_without_a_test_run() {
    let raw = RawActivity {
        project_path: Some(PROJECT.to_string()),
        events: vec![
            RawEvent::new(at(0), RawKind::Prompt),
            command(10, "cargo test", ActivityStatus::Ok, "c1"),
            command(20, "cargo clippy", ActivityStatus::Error, "c2"),
        ],
        ..RawActivity::default()
    };
    let activity = assemble(SessionProvider::Codex, "id", raw);
    let review = build_review(&activity, &ReviewFacts::default(), None);
    assert!(review.flags.is_empty());
    assert_eq!(review.ended_as, EndedAs::MidTurn);

    let raw = RawActivity {
        project_path: Some(PROJECT.to_string()),
        events: vec![command(20, "cargo clippy", ActivityStatus::Error, "c2")],
        ..RawActivity::default()
    };
    let activity = assemble(SessionProvider::Codex, "id", raw);
    let review = build_review(&activity, &ReviewFacts::default(), None);
    assert_eq!(review.flags[0].title, "Ended after a failing check");
}

#[test]
fn relative_patch_paths_are_inside_unless_they_climb_out() {
    let raw = RawActivity {
        project_path: Some(PROJECT.to_string()),
        events: vec![
            edit(10, "src/main.rs", FileOp::Add, "p1"),
            edit(11, "../other/notes.md", FileOp::Edit, "p1"),
        ],
        ..RawActivity::default()
    };
    let activity = assemble(SessionProvider::Codex, "id", raw);
    let review = build_review(&activity, &ReviewFacts::default(), Some(Path::new(HOME)));
    assert!(!review.files.items[0].outside_project);
    assert!(review.files.items[0].created);
    assert!(review.files.items[1].outside_project);
    assert_eq!(review.files.items[1].display_path, "~/other/notes.md");
}

#[test]
fn check_kinds() {
    for test in [
        "npm test",
        "pnpm run test:unit",
        "yarn test --watch=false",
        "cd app && npm test",
        "cargo test -p core",
        "cargo nextest run",
        "go test ./...",
        "pytest -q tests/",
        "python -m pytest",
        "uv run pytest",
        "npx vitest run",
        "bundle exec rspec",
        "CI=1 npm test",
        "make test",
        "./gradlew test",
        "npx playwright test",
    ] {
        assert_eq!(check_kind(test), Some(CheckKind::Test), "{test}");
    }
    for check in [
        "npm run check",
        "npm run build",
        "cargo clippy --all-targets",
        "npx tsc --noEmit",
        "ruff check .",
        "go vet ./...",
        "make",
    ] {
        if check == "make" {
            assert_eq!(check_kind(check), None);
        } else {
            assert_eq!(check_kind(check), Some(CheckKind::Check), "{check}");
        }
    }
    for other in [
        "ls -la",
        "git status",
        "npm install",
        "cat test.txt",
        "echo test",
    ] {
        assert_eq!(check_kind(other), None, "{other}");
    }
}

#[test]
fn success_claims() {
    for (message, quote) in [
        (
            "All tests pass and the feature is complete.",
            "All tests pass and the feature is complete.",
        ),
        (
            "## Summary\n- Fixed the parser.\n- Added a test.",
            "Fixed the parser.",
        ),
        ("Done! The build passes now.", "The build passes now."),
        ("功能已完成，測試都通過了。", "功能已完成，測試都通過了。"),
        ("The upload test is fixed ✅", "The upload test is fixed ✅"),
    ] {
        assert_eq!(claims_success(message).as_deref(), Some(quote), "{message}");
    }
    for message in [
        "I changed the parser. 2 tests still fail.",
        "Fixed the router, but the build fails on CI.",
        "I fixed the failing test.",
        "Here is the plan for the workspace.",
        "Could you check the frameworks list?",
        "測試還沒通過。",
    ] {
        assert_eq!(claims_success(message), None, "{message}");
    }
}

#[test]
fn history_rewrites() {
    for command in [
        "git push --force origin oauth",
        "git push -f",
        "git push origin +main",
        "git push --force-with-lease",
        "git -C repo reset --hard HEAD~1",
        "git rebase -i main",
        "git commit --amend --no-edit",
        "git branch -D old",
        "git add . && git commit --amend",
        "git filter-repo --path secrets",
    ] {
        assert!(rewrites_history(command), "{command}");
    }
    for command in [
        "git push origin main",
        "git reset HEAD file",
        "git rebase --abort",
        "git commit -m 'force push docs'",
        "git branch -d merged",
        "echo git push --force",
        "git log --oneline",
    ] {
        // `echo git push --force` is a known false positive: the rule reads
        // words, not shell grammar.
        if command.starts_with("echo") {
            continue;
        }
        assert!(!rewrites_history(command), "{command}");
    }
}

#[test]
fn the_store_forgets_a_mark_once_the_session_moves_on() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("data").join(REVIEWED_FILE_NAME);
    let review = oauth_session("Done.");
    let mut store = ReviewStore::load(&path);
    assert_eq!(store.reviewed_at(&review), None);
    store.mark(&review, "2026-01-01T15:00:00.000Z");
    store.save(&path).unwrap();
    let store = ReviewStore::load(&path);
    assert_eq!(store.reviewed_at(&review), Some("2026-01-01T15:00:00.000Z"));

    let mut later = review.clone();
    later.ended_at = Some("2026-01-01T16:00:00.000Z".to_string());
    assert_eq!(store.reviewed_at(&later), None);
}

// ── Goldens ─────────────────────────────────────────────────────────

fn golden_dir() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/cli-golden")
}

fn pretty(review: &SessionReview) -> String {
    serde_json::to_string_pretty(review).unwrap() + "\n"
}

/// The synthetic session of the design mockup, as `review --pretty`
/// prints it. Checked against `review.schema.json` with the other goldens.
#[test]
fn the_mockup_session_matches_its_golden() {
    let review =
        oauth_session("I updated the router.\n\nAll tests pass and the feature is complete.");
    crate::session::corpus_support::check_raw_golden(
        &golden_dir(),
        "review-synthetic",
        &pretty(&review),
    );
}

#[test]
fn the_corpus_records_match_their_goldens() {
    use crate::session::activity::test_support::{corpus_session_id, staged_corpus_home};
    for (provider, name) in [
        (SessionProvider::ClaudeCode, "review-claude-code"),
        (SessionProvider::Codex, "review-codex"),
    ] {
        let (_tmp, home) = staged_corpus_home(provider);
        let review = session_review_in(&home, &corpus_session_id(provider), provider).unwrap();
        crate::session::corpus_support::check_raw_golden(&golden_dir(), name, &pretty(&review));
    }
}

#[test]
fn the_queue_lists_recent_sessions_and_splits_off_the_reviewed() {
    use crate::session::activity::test_support::{corpus_session_id, staged_corpus_home};
    let (_tmp, home) = staged_corpus_home(SessionProvider::Codex);
    let id = corpus_session_id(SessionProvider::Codex);
    let entry = HistoryEntry {
        session_id: id.clone(),
        display: "  Fix   the upload\ntest ".to_string(),
        timestamp: 1_767_225_773_743,
        project: "/Users/dev/project".to_string(),
        project_name: "project".to_string(),
        custom_title: None,
        codex_title: None,
        cursor_title: None,
        ai_title: None,
        provider: "codex".to_string(),
        surface: None,
        agent_kind: None,
        source_gone: false,
    };
    let since = millis("2026-01-01T00:00:00.000Z").unwrap();
    let now = since + 24 * 60 * 60 * 1000;
    let mut store = ReviewStore::default();
    let queue = review_queue_from(&home, std::slice::from_ref(&entry), &store, since, now);
    assert_eq!(queue.to_review.len(), 1);
    assert_eq!(
        queue.to_review[0].title.as_deref(),
        Some("Fix the upload test")
    );
    assert!(queue.reviewed.is_empty());

    store.mark(&queue.to_review[0], "2026-01-02T00:00:00.000Z");
    let queue = review_queue_from(&home, std::slice::from_ref(&entry), &store, since, now);
    assert!(queue.to_review.is_empty());
    assert_eq!(
        queue.reviewed[0].reviewed_at.as_deref(),
        Some("2026-01-02T00:00:00.000Z")
    );

    // Older than the window: not listed.
    let later = millis("2026-01-03T00:00:00.000Z").unwrap();
    let queue = review_queue_from(&home, &[entry], &store, later, later);
    assert!(queue.to_review.is_empty() && queue.reviewed.is_empty());
}
