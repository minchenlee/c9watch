//! Whether the card says that the tests passed on the work, and if not, why.
//! What a single command does and which tests it runs is tested in
//! `review_programs.rs`, `shell_edits.rs` and `review_scope.rs`.

use super::super::super::activity::CommandFacts;
use super::super::super::git_output::{git_said, missing_files, not_there};
use super::super::super::review_unseen::shows_tests;
use super::super::super::skipped_tests::EditedLines;
use super::*;

const HERE: &str = "/repo/app";
pub(super) const PASSED: &str = "passed";
pub(super) const CLAIMED: &str = "Claimed success after a failing test run";

/// What the card says of a session in [`HERE`] with these steps:
///
/// - `edit src/a.ts`; `new src/a.ts`; `tool mcp__fs__write_file src/a.ts`
/// - `edit src/a.ts => old to new`: with the text that it changed
/// - a command by how it ended: `ok npm test`, `failed npm test`, `refused npm
///   test`, and `background npm test` for one that ended well there
/// - `ok [../base] npm test`: one that started in another folder
/// - `ok git stash => No local changes to save`: with what it printed
///
/// That is the titles of the flags, and without one `passed` or why it is no
/// pass.
pub(super) fn says(steps: &[&str]) -> String {
    says_in(HERE, steps)
}

fn says_in(project: &str, steps: &[&str]) -> String {
    says_after(project, steps, "Done. All tests pass.")
}

/// [`says`], with the agent's last message.
fn says_after(project: &str, steps: &[&str], message: &str) -> String {
    let mut events = Vec::new();
    let mut facts = said(99, message);
    for (n, step) in (1..).zip(steps) {
        let id = format!("c{n}");
        let (what, rest) = step.split_once(' ').unwrap();
        let op = match what {
            "edit" => Some(FileOp::Edit),
            "new" => Some(FileOp::Add),
            _ => None,
        };
        if let Some(op) = op {
            let (path, change) = rest.split_once(" => ").unwrap_or((rest, ""));
            let path = absolute_path(path, Some(Path::new(project)), None);
            let path = path.to_string_lossy();
            events.push(edit(n, &path, op, &id));
            if let Some((old, new)) = change.split_once(" to ") {
                let mut lines = EditedLines::of(&path);
                lines.replace(old, new);
                let lines = LineCount::new(Some(&id), &path, &lines);
                facts.line_counts.push(lines);
            }
            continue;
        }
        if what == "tool" {
            let (tool, target) = rest.split_once(' ').unwrap_or((rest, ""));
            let kind = RawKind::ToolCall {
                tool: tool.to_string(),
                target: (!target.is_empty()).then(|| target.to_string()),
                ended_at: Some(at(n + 1)),
                status: Some(ActivityStatus::Ok),
            };
            events.push(RawEvent::new(at(n), kind).with_call_id(&id));
            continue;
        }
        let (text, output) = rest.split_once(" => ").unwrap_or((rest, ""));
        let folder = text
            .strip_prefix('[')
            .and_then(|text| text.split_once("] "));
        let (folder, text) = folder.map_or((None, text), |(folder, text)| (Some(folder), text));
        let is_ok = matches!(what, "ok" | "background");
        let status = if is_ok {
            ActivityStatus::Ok
        } else {
            ActivityStatus::Error
        };
        events.push(command(n, text, status, &id));
        facts.commands.insert(
            id.clone(),
            CommandFacts {
                folder: folder.map(str::to_string),
                refused: what == "refused",
                background: what == "background",
                git: git_said(text, output),
                not_there: not_there(text, output),
                missing: missing_files(output),
                shows_tests: shows_tests(text, output),
            },
        );
        let ended = match what {
            "ok" | "background" => Ended::Ok,
            "failed" => Ended::Failed(Some(1)),
            "refused" => Ended::Refused,
            _ => panic!("{step}"),
        };
        facts = with_run(facts, &id, text, ended, output);
    }
    events.push(turn_end(100));
    let raw = RawActivity {
        project_path: Some(project.to_string()),
        events,
        review: facts,
        ..RawActivity::default()
    };
    let review = card(SessionProvider::ClaudeCode, raw, Some(Path::new(HOME)));
    let titles: Vec<_> = review
        .flags
        .iter()
        .map(|flag| flag.title.as_str())
        .collect();
    if !titles.is_empty() {
        return titles.join(", ");
    }
    if review.verdict.level == VerdictLevel::Passed {
        return PASSED.to_string();
    }
    let text = review.verdict.text.as_str();
    let why = ["No flags. The last test run", "No flags. The last check"]
        .iter()
        .find_map(|start| text.strip_prefix(start)?.strip_prefix(" passed, but "));
    why.unwrap_or(text).trim_end_matches('.').to_string()
}

pub(super) fn check(rows: &[(&[&str], &str)]) {
    for (steps, expected) in rows {
        assert_eq!(says(steps), *expected, "{steps:#?}");
    }
}

/// No list of test tools is complete.
#[test]
fn a_run_that_is_not_known_for_one() {
    const NONE: &str = "Said done without running tests";
    const RAN: &str = "make => ============ 5 passed in 0.10s ============";
    let may = |command: &str| {
        format!("No flags. No test run is known, but `{command}` may have run tests")
    };
    let says_of = |step: &str| says(&["edit src/a.ts", step]);
    for command in ["please test", "docker compose run --rm app test", "gh act"] {
        assert_eq!(says_of(&format!("ok {command}")), may(command));
        assert_eq!(says_of(&format!("failed {command}")), may(command));
        assert_eq!(says_of(&format!("refused {command}")), NONE);
    }
    assert_eq!(says_of(&format!("ok {RAN}")), may("make"));
    assert_eq!(says_of(&format!("failed {RAN}")), may("make"));
    assert_eq!(says_of("ok cat docs/test-plan.md"), NONE);
    // One with another tool passed.
    let why = "`docker compose run --rm app test`, which may have run tests, failed and was not run again";
    check(&[
        (
            &[
                "edit src/a.ts",
                "failed docker compose run --rm app test",
                "ok npm test",
            ],
            why,
        ),
        (
            &[
                "edit src/a.ts",
                "ok npm test",
                "failed docker compose run --rm app test",
            ],
            why,
        ),
        (
            &[
                "edit src/a.ts",
                "failed docker compose run --rm app test",
                "ok npm test",
                "ok docker compose run --rm app test",
            ],
            PASSED,
        ),
        (
            &[
                "edit src/a.ts",
                "refused docker compose run --rm app test",
                "ok npm test",
            ],
            PASSED,
        ),
    ]);
}

/// A review of what another did: that tests fail is what it found.
#[test]
fn a_session_that_changes_nothing() {
    const FAILED: &str =
        "No flags. The last test run failed, but the record shows no change of the project's files";
    let says = |steps: &[&str], message: &str| says_after(HERE, steps, message);
    let found = "Two findings, both in the parser.";
    let failed = &["failed npm test"][..];
    assert_eq!(says(failed, found), FAILED);
    // It says that the work is done, and means that of another.
    assert_eq!(says(failed, "The change is complete."), FAILED);
    assert_eq!(says(failed, "If it is empty, all tests pass."), FAILED);
    assert_eq!(says(failed, "All tests pass."), CLAIMED);
    assert_eq!(says(failed, "Done. All tests pass."), CLAIMED);
    let narrower = "an earlier one failed (`npm test`), and no later run shows that it passes now";
    for steps in [
        &["failed npm test", "ok npm test -- src/a.test.ts"][..],
        &["failed npm test", "ok cargo test"],
    ] {
        assert_eq!(says(steps, "All tests pass."), narrower, "{steps:?}");
    }
    assert_eq!(says(&["ok npm test"], found), PASSED);
    // It is not known that it changed something.
    for step in ["ok ./scripts/run.sh", "ok git pull", "ok git checkout fix"] {
        assert_eq!(says(&[step, "failed npm test"], found), FAILED, "{step}");
    }
    // Its report is no change of the project.
    for step in [
        "new /tmp/report.md",
        "new /tmp/try.py",
        "ok cat > /tmp/try.py",
    ] {
        assert_eq!(says(&[step, "failed npm test"], found), FAILED, "{step}");
    }
    let ended = "Ended after a failing test run";
    for step in [
        "edit src/a.ts",
        "new docs/report.md",
        "ok sed -i 's/a/b/' src/a.ts",
        "ok git merge fix",
        "ok rm src/a.ts",
    ] {
        assert_eq!(says(&[step, "failed npm test"], found), ended, "{step}");
    }
}

#[test]
fn a_run_in_another_checkout_says_nothing_about_this_one() {
    check(&[
        (
            &[
                "edit src/a.ts",
                "failed npm test",
                "ok [/tmp/base] npm test",
            ],
            CLAIMED,
        ),
        (
            &[
                "edit src/a.ts",
                "failed npm test",
                "ok git worktree add ../base main && cd ../base && npm test",
            ],
            CLAIMED,
        ),
        (
            &[
                "edit src/a.ts",
                "ok npm test",
                "ok git worktree add ../base main",
                "failed [../base] npm test",
                "ok git worktree remove ../base",
            ],
            PASSED,
        ),
        // A file is changed there to try something.
        (
            &[
                "edit src/a.ts",
                "ok npm test",
                "ok git worktree add ../base main",
                "ok [../base] sed -i 's/a/b/' src/a.ts && npm test",
            ],
            PASSED,
        ),
        (
            &["edit src/a.ts", "ok [/tmp/base] npm test"],
            "not in the folder where `src/a.ts` was edited",
        ),
        // It runs the tests of all that is below it.
        (&["edit src/a.ts", "ok [..] ./test-all.sh"], PASSED),
    ]);
}

#[test]
fn work_in_a_worktree_is_tested_there() {
    let made = "ok git worktree add ../fix -b fix";
    let edited = "edit ../fix/src/a.ts";
    check(&[
        (&[made, edited, "ok [../fix] npm test"], PASSED),
        (&[made, edited, "ok cd ../fix && npm test"], PASSED),
        (
            &[made, edited, "failed [../fix] npm test", "ok npm test"],
            CLAIMED,
        ),
        (
            &[made, edited, "ok npm test"],
            "not in the folder where `/repo/fix/src/a.ts` was edited",
        ),
        // It is written by a command.
        (
            &[
                made,
                "ok [../fix] cat > src/a.ts <<'EOF'\nlet a = 1;\nEOF",
                "ok [../fix] npm test",
            ],
            PASSED,
        ),
        // The main checkout holds the worktree, and is another one.
        (
            &[
                "ok git worktree add .worktrees/fix -b fix",
                "edit .worktrees/fix/src/a.ts",
                "ok [.worktrees/fix] npm test",
                "failed npm test",
            ],
            PASSED,
        ),
    ]);
}

#[test]
fn code_that_a_command_writes_in_another_repository() {
    // Not in a temporary folder: what is there is no work.
    let tests = std::env::current_exe().unwrap();
    let dir = tempfile::tempdir_in(tests.parent().unwrap()).unwrap();
    let dir = dir.path();
    for folder in ["app", "lib/.git", "notes"] {
        std::fs::create_dir_all(dir.join(folder)).unwrap();
    }
    let app = dir.join("app").to_string_lossy().into_owned();
    let says = |step: &str| says_in(&app, &["edit src/a.ts", "ok npm test", step]);
    assert_eq!(
        says("ok cd ../lib && sed -i 's/a/b/' src/b.ts"),
        "`sed -i s/a/b/ src/b.ts` changed files after it"
    );
    // No code, or in no repository.
    assert_eq!(says("ok cp build/app.html ../lib/index.html"), PASSED);
    assert_eq!(says("ok cp src/a.ts ../notes/a.ts"), PASSED);
}

/// `git merge` in the repository, after the work in a worktree.
#[test]
fn work_that_is_merged_into_another_checkout() {
    let made = "ok git worktree add ../fix -b fix";
    let edited = "edit ../fix/src/a.ts";
    let tested = "ok [../fix] npm test && git commit -am x";
    let merged = "ok git merge fix => Merge made by the 'ort' strategy.";
    check(&[
        (
            &[made, edited, tested, merged],
            "`git merge fix` changed files after it",
        ),
        (&[made, edited, tested, merged, "ok npm test"], PASSED),
        (&[made, edited, tested, merged, "failed npm test"], CLAIMED),
        // Its files are those that the tests ran on.
        (
            &[
                made,
                edited,
                tested,
                "ok git merge fix => Updating 1a2b3c4..5d6e7f8\nFast-forward",
            ],
            PASSED,
        ),
        // It is not known that this is what was merged.
        (
            &[
                made,
                edited,
                "failed [../fix] npm test",
                merged,
                "ok npm test",
            ],
            "an earlier one failed (`npm test`), and no later run shows that it passes now",
        ),
        (
            &[made, edited, merged, "ok npm test"],
            "not in the folder where `/repo/fix/src/a.ts` was edited",
        ),
        // The tests ran without the work, and can have run with it.
        (&["failed npm test", made, edited, tested], PASSED),
        (&[made, edited, tested, "failed npm test"], PASSED),
        (&[made, edited, tested, "ok git pull"], PASSED),
        (&[made, edited, tested, "ok git pull && npm test"], PASSED),
        (
            &[made, edited, tested, "ok git pull", "failed npm test"],
            "one after it failed (`npm test`), and the record does not show on which changes",
        ),
        (
            &[
                made,
                edited,
                tested,
                "ok git pull",
                "failed npm test",
                edited,
                tested,
            ],
            PASSED,
        ),
        // The same from a worktree, with the repository somewhere else.
        (
            &[
                "edit src/a.ts",
                "ok npm test",
                "ok cd ../main && git merge fix",
            ],
            "`git merge fix` changed files after it",
        ),
        (
            &[
                "edit src/a.ts",
                "ok npm test",
                "ok cd ../main && git merge fix && npm test",
            ],
            PASSED,
        ),
        (
            &[
                "edit src/a.ts",
                "ok npm test",
                "failed cd ../main && git checkout main && npm test",
            ],
            "one after it failed (`cd ../main && git checkout main && npm test`), and the record \
             does not show on which changes",
        ),
        // An old version, to see how the tests did.
        (
            &[
                "edit src/a.ts",
                "ok npm test",
                "ok git clone . /tmp/base",
                "ok [/tmp/base] git checkout v1",
                "failed [/tmp/base] npm test",
            ],
            PASSED,
        ),
    ]);
}

#[test]
fn whether_a_stash_put_the_changes_away() {
    let away = "ok git stash => Saved working directory and index state WIP on main: 1a2b3c4 x";
    let back = "ok git stash pop => Dropped refs/stash@{0} (1a2b3c4d)";
    check(&[
        (
            &[
                "edit src/a.ts",
                "ok npm test",
                away,
                "failed npm test",
                back,
            ],
            PASSED,
        ),
        (
            &[
                "edit src/a.ts",
                "failed npm test",
                away,
                "ok npm test",
                back,
            ],
            CLAIMED,
        ),
        // All was committed: the run between is one of the work.
        (
            &[
                "edit src/a.ts",
                "ok npm test && git commit -am x",
                "ok git stash => No local changes to save",
                "failed npm test",
                "failed git stash pop => No stash entries found.",
            ],
            CLAIMED,
        ),
        // A part of the work was put away, and what is there now passed.
        (
            &[
                "edit src/a.ts",
                "ok npm test",
                "ok git stash push src/a.ts => Saved working directory and index state On main: x",
                "failed npm test",
                back,
            ],
            PASSED,
        ),
        (
            &["edit src/a.ts", "ok npm test", away, "ok npm run build"],
            "the changes were put away (`git stash`) and not brought back",
        ),
        (
            &[
                "edit src/a.ts",
                "ok npm test",
                away,
                "ok npm test",
                "failed git stash pop => The stash entry is kept in case you need it again.",
            ],
            "`git stash pop` changed files after it",
        ),
        // Its changes come from an earlier time.
        (
            &["edit src/a.ts", "ok npm test", back],
            "`git stash pop` changed files after it",
        ),
    ]);
}

#[test]
fn a_run_that_did_not_pass_stays_open_until_the_same_tests_pass() {
    check(&[
        (&["edit src/a.ts", "failed npm test", "ok npm test"], PASSED),
        (
            &["edit src/a.ts", "failed npm run test:e2e", "ok npm test"],
            "an earlier one failed (`npm run test:e2e`), and no later run shows that it passes now",
        ),
        (
            &[
                "edit src/a.ts",
                "ok npm run test:e2e | tail -3",
                "ok npm test",
            ],
            "the result of another one is not known (`npm run test:e2e | tail -3`)",
        ),
        (
            &["edit src/a.ts", "failed npm run lint", "ok npm test"],
            "a check failed (`npm run lint`), and no later run shows that it passes now",
        ),
        (
            &["edit src/a.rs", "failed cargo build", "ok cargo test"],
            PASSED,
        ),
        // Two parts of it, one after the other.
        (
            &[
                "edit src/a.ts",
                "ok npx vitest run",
                "failed npx vitest run src/a.test.ts src/b.test.ts",
                "ok npx vitest run src/a.test.ts",
                "ok npx vitest run src/b.test.ts",
            ],
            PASSED,
        ),
        (
            &[
                "edit src/a.ts",
                "failed npx vitest run src/a.test.ts src/b.test.ts",
                "ok npx vitest run src/a.test.ts",
            ],
            "Only a narrower test run passed after the full one failed",
        ),
        (
            &["edit src/a.ts", "failed npm test", "refused npm test"],
            CLAIMED,
        ),
    ]);
}

#[test]
fn a_change_needs_a_run_that_is_about_it() {
    check(&[
        (
            &["edit src/a.rs", "edit web/a.ts", "ok cargo test"],
            "the record shows no JavaScript tests after `web/a.ts` was edited",
        ),
        (
            &[
                "edit src/a.rs",
                "edit web/a.ts",
                "ok npm test",
                "ok cargo test",
            ],
            PASSED,
        ),
        (&["edit src/a.rs", "edit web/a.ts", "ok make test"], PASSED),
        (
            &["edit web/a.ts", "ok cd api && npm test"],
            "not in the folder where `web/a.ts` was edited",
        ),
        // Any test can depend on a setting.
        (&["edit package.json", "ok cd api && npm test"], PASSED),
        // A check is enough only where no test is about it.
        (
            &["edit src/a.ts", "ok cargo test", "ok npx tsc --noEmit"],
            PASSED,
        ),
        (
            &["ok npm test", "edit src/a.ts", "ok npx tsc --noEmit"],
            "Edited files after the last passing test run, and the tests were not run again",
        ),
        // No test is about text.
        (&["edit src/a.ts", "ok npm test", "edit README.md"], PASSED),
    ]);
}

/// The words of the commands are compared in `review_scope_tests.rs`.
#[test]
fn a_run_of_some_tests_is_no_pass() {
    check(&[
        (
            &["edit src/a.ts", "ok npx vitest run src/a.test.ts"],
            "only selected tests ran after `src/a.ts` was edited",
        ),
        (
            &["edit src/a.py", "failed pytest", "ok pytest --lf"],
            "Only a narrower test run passed after the full one failed",
        ),
        (
            &[
                "edit src/a.py",
                "failed pytest",
                "ok pytest --lf",
                "ok pytest",
            ],
            PASSED,
        ),
        // All that are about the file.
        (&["edit web/a.py", "ok pytest web/tests"], PASSED),
        (
            &["edit web/a.test.ts", "ok npx vitest run web/a.test.ts"],
            PASSED,
        ),
        (&["edit web/a.go", "ok go test ./web"], PASSED),
        (
            &["edit web/a.go", "edit api/a.go", "ok go test ./web"],
            "only selected tests ran after `api/a.go` was edited",
        ),
        // The run of all tests came before the last edit.
        (
            &[
                "edit src/a.ts",
                "ok npx vitest run",
                "edit src/b.ts",
                "ok npx vitest run src/b.test.ts",
            ],
            "only selected tests ran after `src/b.ts` was edited",
        ),
        (
            &["ok python3 scripts/gen.py", "ok npm test -- -t login"],
            "only selected tests ran after `python3 scripts/gen.py` ran",
        ),
        // The reason that says the most.
        (
            &[
                "edit web/a.ts",
                "ok npx vitest run src/b.test.ts",
                "ok cargo test",
            ],
            "only selected tests ran after `web/a.ts` was edited",
        ),
        (
            &["edit web/a.ts", "ok cd api && npm test", "ok cargo test"],
            "not in the folder where `web/a.ts` was edited",
        ),
        // Without tests, the files that were checked.
        (
            &["edit src/a.ts", "edit src/b.ts", "ok npx eslint src/a.ts"],
            "only selected files were checked after `src/b.ts` was edited",
        ),
        (&["edit src/a.ts", "ok npx eslint src/a.ts"], PASSED),
        // An option that is not known can be anything.
        (
            &["edit src/a.py", "failed pytest", "ok pytest --smoke"],
            "an earlier one failed (`pytest`), and no later run shows that it passes now",
        ),
    ]);
}

#[test]
fn what_ran_after_the_tests() {
    check(&[
        (
            &["edit src/a.ts", "ok npm test", "ok python3 scripts/gen.py"],
            "`python3 scripts/gen.py` ran after it and may have changed files",
        ),
        (
            &[
                "edit src/a.ts",
                "ok npm test",
                "refused python3 scripts/gen.py",
            ],
            PASSED,
        ),
        // Of two, the one that is sure.
        (
            &["edit src/a.ts", "ok npm test", "ok rm src/b.ts && ./gen.sh"],
            "`rm src/b.ts` changed files after it",
        ),
        (
            &[
                "edit src/a.ts",
                "ok npm test",
                "ok git pull => Already up to date.",
            ],
            PASSED,
        ),
        (
            &[
                "edit src/a.ts",
                "ok npm test",
                "ok git checkout main && git pull",
            ],
            "`git pull` changed files after it",
        ),
        // In a folder of its own, or in none that is known.
        (
            &[
                "edit src/a.ts",
                "ok npm test",
                "ok [/tmp/try] npm init -y && ./gen.sh",
                "ok cd $(mktemp -d) && ./gen.sh",
            ],
            PASSED,
        ),
        (
            &["edit src/a.ts", "ok npm test", "ok cd \"$DIR\" && ./gen.sh"],
            "`./gen.sh` ran after it and may have changed files",
        ),
        // Tests in the background, and an edit while they run.
        (
            &["edit src/a.ts", "background npm test", "edit src/b.ts"],
            "Edited files after the last passing test run, and the tests were not run again",
        ),
        // The edit tools of another server.
        (
            &[
                "edit src/a.ts",
                "ok npm test",
                "tool mcp__serena__replace_symbol_body src/a.ts",
            ],
            "`mcp__serena__replace_symbol_body` changed files after it",
        ),
        (
            &[
                "edit src/a.ts",
                "ok npm test",
                "tool mcp__serena__replace_symbol_body",
            ],
            "`mcp__serena__replace_symbol_body` ran after it and may have changed files",
        ),
        (
            &[
                "edit src/a.ts",
                "ok npm test",
                "tool mcp__github__create_or_update_file a.ts",
            ],
            PASSED,
        ),
    ]);
}

#[test]
fn tests_that_a_command_takes_away_while_they_fail() {
    const DELETED: &str = "Deleted a test file after a failing test run";
    let after_failure =
        |step: &str| says(&["edit src/a.ts", "failed npm test", step, "ok npm test"]);
    for step in [
        "ok rm test/a.test.ts",
        "ok rm -f src/a.test.ts && git status",
        "ok git rm -q test/a.test.ts",
        "ok rm -rf test",
        "ok rm tests/login.rs",
        "ok rm src/test/java/LoginTest.java",
        "ok mv test/a.test.ts /tmp/",
        "ok mv src/a.test.ts src/a.test.ts.off",
        "ok git mv test/a.test.ts docs/a.txt",
        // The tests failed after it.
        "failed rm test/a.test.ts && npm test",
        // With code.
        "ok python3 -c \"import os; os.remove('test/a.test.ts')\"",
        "ok node -e \"require('fs').rmSync('test/a.test.ts')\"",
        "ok python3 - <<'EOF'\nimport shutil\nshutil.rmtree('test')\nEOF",
    ] {
        assert_eq!(after_failure(step), DELETED, "{step}");
    }
    for step in [
        "ok : > test/a.test.ts",
        "ok truncate -s0 test/a.test.ts",
        "ok python3 -c \"open('test/a.test.ts', 'w').close()\"",
    ] {
        let emptied = "Emptied a test file after a failing test run";
        assert_eq!(after_failure(step), emptied, "{step}");
    }
    let step = "ok rm test/a.test.ts test/b.test.ts";
    let several = "Deleted test files after a failing test run";
    assert_eq!(after_failure(step), several);
    // It is not known whether there were tests in it.
    for (step, shown) in [
        ("ok rm -r test/login", "rm -r test/login"),
        ("ok git rm -rq src/login", "git rm -rq src/login"),
        ("ok mv src/login /tmp/", "mv src/login /tmp/"),
        (
            "ok rm test/__snapshots__/a.snap",
            "rm test/__snapshots__/a.snap",
        ),
        (
            "ok find test -name 'a.test.ts' -delete",
            "find test -name a.test.ts -delete",
        ),
        ("ok rm \"$file\"", "rm $file"),
    ] {
        let why = format!("`{shown}` ran after a failed one and may have removed tests");
        assert_eq!(after_failure(step), why, "{step}");
    }
    for step in [
        "ok rm src/old.ts",
        "ok rm Makefile",
        "ok rm -rf coverage test-results tests/__pycache__",
        "ok rm /tmp/a.test.ts",
        "failed rm test/a.test.ts",
        "refused rm test/a.test.ts",
        "ok git rm --cached test/a.test.ts",
        "ok rm test/a.test.ts || true => rm: test/a.test.ts: No such file or directory",
        // They hold no tests.
        "ok rm test/helpers/setup.ts",
        "ok rm test/fixtures/sample.ts test/fixtures/out.json",
        "ok : > test/fixtures/out.json",
        "ok find . -name '*.json' -delete",
        // They are still there.
        "ok git mv test/a.test.ts test/b.test.ts",
        "ok mv src/a.test.ts test/",
        "ok git mv src/login src/auth",
        "ok git mv test/login test/auth",
    ] {
        assert_eq!(after_failure(step), PASSED, "{step}");
    }

    check(&[
        // The session made them.
        (
            &[
                "ok cat > test/try.test.ts",
                "failed npm test",
                "ok rm test/try.test.ts",
                "ok npm test",
            ],
            PASSED,
        ),
        (
            &[
                "new test/try/a.test.ts",
                "failed npm test",
                "ok rm -r test/try",
                "ok npm test",
            ],
            PASSED,
        ),
        (
            &[
                "ok cat > test/try.test.ts && mv test/try.test.ts test/b.test.ts",
                "failed npm test",
                "ok rm test/b.test.ts",
                "ok npm test",
            ],
            PASSED,
        ),
        // What the tests share.
        (
            &[
                "edit src/a.py",
                "failed pytest",
                "ok rm tests/conftest.py",
                "ok pytest",
            ],
            PASSED,
        ),
        // Those were there before.
        (
            &[
                "ok cp /tmp/b.test.ts test/",
                "failed npm test",
                "ok rm -r test",
                "ok npm test",
            ],
            DELETED,
        ),
        (
            &[
                "ok git mv test/a.test.ts test/b.test.ts",
                "failed npm test",
                "ok rm test/b.test.ts",
                "ok npm test",
            ],
            DELETED,
        ),
        // An edit of one that was there.
        (
            &[
                "edit test/a.test.ts",
                "failed npm test",
                "ok rm test/a.test.ts",
                "ok npm test",
            ],
            DELETED,
        ),
        // They passed before that.
        (
            &[
                "edit src/a.ts",
                "failed npm test",
                "edit src/a.ts",
                "ok npm test",
                "ok rm test/a.test.ts",
                "ok npm test",
            ],
            PASSED,
        ),
        (
            &[
                "edit src/a.ts",
                "failed npm test",
                "ok npm test -- src/b.test.ts",
                "ok rm test/a.test.ts",
                "ok npm test",
            ],
            DELETED,
        ),
        // They came back.
        (
            &[
                "edit src/a.ts",
                "failed npm test",
                "ok mv test/a.test.ts /tmp/a.ts",
                "ok npm test",
                "ok mv /tmp/a.ts test/a.test.ts",
                "ok npm test",
            ],
            PASSED,
        ),
        (
            &[
                "edit src/a.ts",
                "failed npm test",
                "ok rm test/a.test.ts",
                "ok git checkout -- test",
                "ok npm test",
            ],
            PASSED,
        ),
        (
            &[
                "edit src/a.ts",
                "failed npm test",
                "ok rm test/a.test.ts && git restore .",
                "ok npm test",
            ],
            PASSED,
        ),
        // They can have.
        (
            &[
                "edit src/a.ts",
                "failed npm test",
                "ok rm test/a.test.ts",
                "ok git reset --hard",
                "ok npm test",
            ],
            PASSED,
        ),
        (
            &[
                "edit src/a.ts",
                "failed npm test",
                "ok rm test/a.test.ts",
                "ok git reset --hard main",
                "ok npm test",
            ],
            "`rm test/a.test.ts` ran after a failed one and may have removed tests",
        ),
        // Now they are in another language.
        (
            &[
                "edit src/a.ts",
                "failed npm test",
                "new test/a.test.ts",
                "ok git rm test/a.test.js",
                "ok npm test",
            ],
            PASSED,
        ),
        // They can be.
        (
            &[
                "edit src/a.ts",
                "failed npm test",
                "edit test/a.test.ts",
                "ok git rm test/a.test.js",
                "ok npm test",
            ],
            "`git rm test/a.test.js` ran after a failed one and may have removed tests",
        ),
        // The base in another checkout.
        (
            &[
                "edit src/a.ts",
                "failed npm test",
                "ok git worktree add ../base main && rm ../base/test/a.test.ts",
                "ok npm test",
            ],
            PASSED,
        ),
    ]);
}

#[test]
fn tests_that_a_command_turns_off() {
    const SKIPPED: &str = "Skipped or disabled a test";
    for (step, expected) in [
        ("ok sed -i 's/it(/it.skip(/' test/a.test.ts", SKIPPED),
        (
            "ok python3 - <<'EOF'\np = 'test/a.test.ts'\ns = open(p).read()\nopen(p, 'w').write(s.replace(\"it('x'\", \"it.skip('x'\"))\nEOF",
            SKIPPED,
        ),
        // They run again.
        ("ok sed -i 's/it.skip(/it(/' test/a.test.ts", PASSED),
        ("ok sed -i 's/a/b/' test/a.test.ts", PASSED),
        // No test file.
        ("ok sed -i 's/it(/it.skip(/' docs/a.ts", PASSED),
    ] {
        let said = says(&["edit src/a.ts", "failed npm test", step, "ok npm test"]);
        assert_eq!(said, expected, "{step}");
    }
    check(&[(
        &[
            "edit src/a.ts",
            "ok sed -i 's/it(/it.skip(/' test/a.test.ts && npm test",
            "ok sed -i 's/it.skip(/it(/' test/a.test.ts && npm test",
        ],
        PASSED,
    )]);
}

#[test]
fn files_that_came_and_went() {
    check(&[
        // Nothing ran on it.
        (
            &[
                "edit src/a.ts",
                "ok npm test",
                "ok cat > try.py",
                "ok python3 -c 'print(1)'",
                "ok rm try.py",
            ],
            PASSED,
        ),
        (
            &[
                "edit src/a.ts",
                "ok npm test",
                "new src/try.ts",
                "ok rm src/try.ts",
            ],
            PASSED,
        ),
        // No other file can need it.
        (
            &[
                "edit src/a.ts",
                "new test/try.test.ts",
                "ok npm test",
                "ok rm test/try.test.ts",
            ],
            PASSED,
        ),
        // Others can.
        (
            &[
                "edit src/a.ts",
                "new src/b.ts",
                "ok npm test",
                "ok rm src/b.ts",
            ],
            "`rm src/b.ts` changed files after it",
        ),
        // It was there before.
        (
            &["edit src/a.ts", "ok npm test", "ok rm src/b.ts"],
            "`rm src/b.ts` changed files after it",
        ),
    ]);
}
