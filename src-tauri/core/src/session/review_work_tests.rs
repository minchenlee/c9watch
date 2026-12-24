//! Whether the card says that the tests passed on the work, and if not, why.
//! What a single command does and which tests it runs is tested in
//! `review_programs.rs`, `shell_edits.rs` and `review_scope.rs`.

use super::super::super::activity::CommandFacts;
use super::super::super::git_output::git_said;
use super::*;

const HERE: &str = "/repo/app";
const PASSED: &str = "passed";
const CLAIMED: &str = "Claimed success after a failing test run";

/// What the card says of a session in [`HERE`] with these steps:
///
/// - `edit src/a.ts`; `tool mcp__fs__write_file src/a.ts`
/// - a command by how it ended: `ok npm test`, `failed npm test`, `refused npm
///   test`, and `background npm test` for one that ended well there
/// - `ok [../base] npm test`: one that started in another folder
/// - `ok git stash => No local changes to save`: with what it printed
///
/// That is the titles of the flags, and without one `passed` or why it is no
/// pass.
fn says(steps: &[&str]) -> String {
    let mut events = Vec::new();
    let mut facts = said(99, "Done. All tests pass.");
    for (n, step) in (1..).zip(steps) {
        let id = format!("c{n}");
        let (what, rest) = step.split_once(' ').unwrap();
        if what == "edit" {
            let path = absolute_path(rest, Some(Path::new(HERE)), None);
            events.push(edit(n, &path.to_string_lossy(), FileOp::Edit, &id));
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
        project_path: Some(HERE.to_string()),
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
    let why = text.strip_prefix("No flags. The last test run passed, but ");
    why.unwrap_or(text).trim_end_matches('.').to_string()
}

fn check(rows: &[(&[&str], &str)]) {
    for (steps, expected) in rows {
        assert_eq!(says(steps), *expected, "{steps:#?}");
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
        // Something was put away, and not all of the work.
        (
            &[
                "edit src/a.ts",
                "ok npm test",
                "ok git stash push src/a.ts => Saved working directory and index state On main: x",
                "failed npm test",
                back,
            ],
            "one after it failed (`npm test`), and the record does not show on which changes",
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
