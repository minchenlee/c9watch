//! What the card says of the last test run, and what of the work it leaves
//! open.
//! What a single command does and which tests it runs is tested in
//! `review_programs.rs`, `shell_edits.rs` and `review_scope.rs`.

use super::super::super::activity::CommandFacts;
use super::super::super::git_output::{git_said, missing_files, no_script, not_there};
use super::super::super::review_unseen::{says_failed, shows_tests};
use super::super::super::skipped_tests::EditedLines;
use super::*;

const HERE: &str = "/repo/app";
pub(super) const PASSED: &str = "passed";
pub(super) const CLAIMED: &str = "Claimed success after a failing test run";
const ELSEWHERE: &str = "a later one failed in another folder (`npm test`)";
const OTHER_WAY: &str =
    "an earlier one failed (`npm test`), and it is not clear whether it passes now";
const OTHER_FOLDER: &str =
    "an earlier one failed (`npm test`), and it was not run again in the same folder";

/// What the card says of a session in [`HERE`] with these steps:
///
/// - `edit src/a.ts`; `new src/a.ts`; `tool mcp__fs__write_file src/a.ts`
/// - `edit src/a.ts => old to new`: with the text that it changed
/// - a command by how it ended: `ok npm test`, `failed npm test`, `refused npm
///   test`, and `background npm test` for one that ended well there
/// - `ok [../base] npm test`: one that started in another folder
/// - `ok git stash => No local changes to save`: with what it printed
///
/// That is the titles of the flags, and without one `passed`, when the last run
/// passed after the last code edit, or what is open.
pub(super) fn says(steps: &[&str]) -> String {
    says_in(HERE, steps)
}

fn says_in(project: &str, steps: &[&str]) -> String {
    says_after(project, steps, "Done. The work is complete.")
}

/// [`says`], with the agent's last message.
fn says_after(project: &str, steps: &[&str], message: &str) -> String {
    let review = review_of((project, HOME), steps, message);
    let titles: Vec<_> = review
        .flags
        .iter()
        .map(|flag| flag.title.as_str())
        .collect();
    if !titles.is_empty() {
        return titles.join(", ");
    }
    assert_eq!(review.verdict.level, VerdictLevel::Clear);
    let text = review.verdict.text.as_str();
    if matches!(review.facts.tested, Tested::Yes(_)) {
        let says_so = text.ends_with(" passed after the last code edit.")
            || text.contains(" passed; it ran after `")
            || text.ends_with(" passed; the record shows no edit of the project's code.");
        assert!(says_so, "{text}");
        return PASSED.to_string();
    }
    let why = ["No flags. The last test run", "No flags. The last check"]
        .iter()
        .find_map(|start| {
            let text = text.strip_prefix(start)?;
            let text = text.strip_prefix(" on the work").unwrap_or(text);
            text.strip_prefix(" passed, but ")
        });
    why.unwrap_or(text).trim_end_matches('.').to_string()
}

/// The card of a session with the steps of [`says`] in the folder `project`,
/// of a user with this `home`.
pub(super) fn review_of(
    (project, home): (&str, &str),
    steps: &[&str],
    message: &str,
) -> SessionReview {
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
                no_script: no_script(output),
                missing: missing_files(output),
                shows_tests: shows_tests(text, output),
                says_failed: says_failed(text, output),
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
    card(SessionProvider::ClaudeCode, raw, Some(Path::new(home)))
}

pub(super) fn check(rows: &[(&[&str], &str)]) {
    let said = rows.iter().map(|(steps, _)| says(steps));
    let wrong = said
        .zip(rows)
        .filter(|(said, (_, expected))| said != expected);
    let wrong = wrong.map(|(said, (steps, expected))| {
        format!("{steps:#?}\n  says: {said}\n  not:  {expected}\n")
    });
    let wrong: Vec<String> = wrong.collect();
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// What is no known test run can have been one. Then it is not sure that the
/// tests did not run again.
#[test]
fn something_that_can_have_run_the_tests_again() {
    const AFTER_PASS: &str =
        "Edited files after the last passing test run, and the tests were not run again";
    let not_shown = |what: &str| {
        format!("`src/a.ts` was edited after it, and the record does not show whether `{what}` tested that")
    };
    let has_failed =
        |what: &str| format!("`{what}`, which may have run tests, failed and was not run again");
    let after_edit = |step: &str| says(&["ok npm test", "edit src/a.ts", step]);
    for command in [
        "./scripts/verify.sh",
        "scripts/gui-checks.sh offline",
        "npm run verify",
        "make qa",
        ".build/debug/AppChecks",
    ] {
        for how in ["ok", "background"] {
            let says = after_edit(&format!("{how} {command}"));
            assert_eq!(says, not_shown(command), "{how} {command}");
        }
        assert_eq!(after_edit(&format!("refused {command}")), AFTER_PASS);
        // By their names, these are checks.
        let failed = match command.contains("verify") {
            true => "Ended after a failing check".to_string(),
            false => has_failed(command),
        };
        assert_eq!(after_edit(&format!("failed {command}")), failed);
    }
    let tool = "mcp__XcodeBuildMCP__test_sim";
    assert_eq!(after_edit(&format!("tool {tool}")), not_shown(tool));
    assert_eq!(after_edit("ok ./scripts/deploy.sh"), AFTER_PASS);

    let again = |last: &str, what: &str, it: &str| {
        format!("No flags. The last {last} failed, but `{what}` ran after it and may have run {it} again")
    };
    let after_failure = |step: &str| says(&["edit src/a.ts", "failed npm test", step]);
    let verify = "./scripts/verify.sh";
    let may_be = again("test run", verify, "the tests");
    assert_eq!(after_failure(&format!("ok {verify}")), may_be);
    assert_eq!(
        after_failure(&format!("ok {verify} > log.txt; tail log.txt")),
        may_be
    );
    assert_eq!(after_failure(&format!("background {verify}")), may_be);
    assert_eq!(after_failure(&format!("failed {verify}")), CLAIMED);
    assert_eq!(
        after_failure(&format!("failed {verify} && echo ok")),
        CLAIMED
    );
    let of_check = says(&[
        "edit src/a.ts",
        "failed npx tsc --noEmit",
        "ok ./scripts/dev.sh",
    ]);
    assert_eq!(of_check, again("check", "./scripts/dev.sh", "it"));

    check(&[
        // What was edited after it was not tested.
        (
            &["ok npm test", "edit src/a.ts", "ok ./verify.sh", "edit src/b.ts"],
            AFTER_PASS,
        ),
        (&["ok npm test", "ok ./verify.sh", "edit src/a.ts"], AFTER_PASS),
        // In the same command it runs on the same code.
        (
            &["edit src/a.ts", "ok npm test; ./verify.sh => ℹ pass 1\nℹ fail 1"],
            CLAIMED,
        ),
        (
            &[
                "edit src/a.ts",
                "failed pytest tests/a.py",
                "ok ./verify.sh",
                "ok pytest tests/b.py",
            ],
            "an earlier one failed (`pytest tests/a.py`), and it is not clear whether it passes now",
        ),
        (
            &[
                "edit src/a.ts",
                "failed npm test",
                "ok npx vitest run src/a.test.ts",
                "ok ./verify.sh",
            ],
            "an earlier one failed (`npm test`), and it is not clear whether it passes now",
        ),
        // The one that failed worked later.
        (
            &["edit src/a.ts", "failed ./verify.sh", "ok ./verify.sh > a.txt", "ok npm test"],
            PASSED,
        ),
        // `make` prints what its tests say, and a pipe hides how they end.
        (
            &[
                "edit src/a.ts",
                "ok make | tail -3 => Tests: 1 failed, 4 passed, 5 total",
                "ok npm test",
            ],
            "`make`, which may have run tests, failed and was not run again",
        ),
    ]);
}

/// No list of test tools is complete.
#[test]
fn a_run_that_is_not_known_for_one() {
    const NONE: &str = "Said done without running tests";
    const RAN: &str = "make => ============ 5 passed in 0.10s ============";
    let may = |command: &str| {
        format!("No flags. No test run is known, but `{command}` may have run tests")
    };
    let failed = |command: &str| {
        format!("No flags. No test run is known, and `{command}`, which may have run tests, failed")
    };
    let says_of = |step: &str| says(&["edit src/a.ts", step]);
    for command in ["please test", "docker compose run --rm app test", "gh act"] {
        assert_eq!(says_of(&format!("ok {command}")), may(command));
        assert_eq!(says_of(&format!("failed {command}")), failed(command));
        assert_eq!(says_of(&format!("refused {command}")), NONE);
    }
    assert_eq!(says_of(&format!("ok {RAN}")), may("make"));
    assert_eq!(says_of(&format!("failed {RAN}")), failed("make"));
    let words = "ok swift run AppChecks 2>&1 | grep checks => 1 of 812 checks FAILED";
    assert_eq!(says_of(words), failed("swift run AppChecks"));
    let words = "ok swift run AppChecks 2>&1 | grep checks => OK 812 checks passed";
    assert_eq!(says_of(words), may("swift run AppChecks"));
    // Not every script says it with its exit status too.
    let words = "ok scripts/gui-checks.sh => 1 of 9 checks FAILED";
    assert_eq!(says_of(words), failed("scripts/gui-checks.sh"));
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

/// `tools/t5.mjs` prints `1 of 9 checks FAILED`: it has checks of its own,
/// whatever it is called.
#[test]
fn a_script_that_says_that_its_checks_failed() {
    let why = |script: &str| {
        format!("`{script}`, which may have run tests, failed and was not run again")
    };
    let then_npm_test = |step: &str| says(&["edit src/a.ts", step, "ok npm test"]);
    for script in [
        "node tools/t5.mjs --all",
        "python3 /tmp/try_it.py",
        "bash tools/run.sh",
        "npm run t5",
        "./tools/run",
        ".build/debug/App",
    ] {
        for step in ["ok", "failed"] {
            let failed = format!("{step} {script} => ok 8\n1 of 9 checks FAILED");
            assert_eq!(then_npm_test(&failed), why(script), "{failed}");
        }
        let failed = format!("ok {script} 2>&1 | tail -3 => 1 of 9 checks FAILED");
        assert_eq!(then_npm_test(&failed), why(script), "{failed}");
        // It says nothing of checks.
        for step in ["ok", "failed"] {
            let other = format!("{step} {script} => could not read the file");
            assert_eq!(then_npm_test(&other), PASSED, "{other}");
        }
        let passed = format!("ok {script} => 9 of 9 checks passed");
        assert_eq!(then_npm_test(&passed), PASSED, "{passed}");
        // It ran again.
        let failed = format!("ok {script} => 1 of 9 checks FAILED");
        let again = says(&[
            "edit src/a.ts",
            &failed,
            "edit src/a.ts",
            &passed,
            "ok npm test",
        ]);
        assert_eq!(again, PASSED, "{script}");
        let again = says(&["edit src/a.ts", &failed, "ok npm test", &passed, &failed]);
        assert_eq!(again, why(script), "{script}");
    }
    // What could not be built, a list of runs elsewhere, a search.
    for other in [
        "failed make => FAILED: src/a.o",
        "failed cargo run => FAILED: a",
        "ok gh pr checks 12 => 1 failing, 3 successful",
        "ok grep -rn FAILED logs => FAILED: a",
        "ok python3 -c 'print(open(\"log\").read())' => 2 failed",
    ] {
        assert_eq!(then_npm_test(other), PASSED, "{other}");
    }
}

/// How a command ends says nothing about what it left running.
#[test]
fn a_program_in_the_background_of_a_command() {
    let checks = "scripts/gui-checks.sh";
    let has_failed = format!("`{checks}`, which may have run tests, failed and was not run again");
    for (step, expected) in [
        (
            format!("{checks} > a.log 2>&1 & sleep 9; cat a.txt"),
            PASSED,
        ),
        (format!("(cd api && {checks}) & cat a.txt"), PASSED),
        (format!("{{ {checks}; echo done; }} & cat a.txt"), PASSED),
        (
            format!("./gen.sh && {checks} | tee a.log & cat a.txt"),
            PASSED,
        ),
        (format!("({checks} &); cat a.txt"), PASSED),
        (format!("{checks} & wait; cat a.txt"), PASSED),
        (format!("sleep 9 & {checks}"), &has_failed),
        (format!("(sleep 9 &); {checks}"), &has_failed),
        (format!("{{ sleep 9; }} & {checks}"), &has_failed),
    ] {
        let step = format!("failed {step}");
        assert_eq!(
            says(&["edit src/a.ts", &step, "ok npm test"]),
            expected,
            "{step}"
        );
    }
}

/// The result of the last run is not known, and it is known of another one
/// that it failed.
#[test]
fn a_failure_before_a_run_whose_result_is_not_known() {
    let last = "ok node --test test/x.test.mjs | grep -c ok => 3";
    let text = "No flags. The result of the last test run (`node --test test/x.test.mjs | grep -c ok`) is not known";
    let failed = format!(
        "{text}; an earlier one failed (`npm test`), and it is not clear whether it passes now"
    );
    check(&[
        (&["edit src/a.ts", last], text),
        (&["edit src/a.ts", "failed npm test", last], &failed),
        (
            &["edit src/a.ts", "failed npm test", "ok ./verify.sh", last],
            &failed,
        ),
        // It passed since then, or is not about this work.
        (
            &["edit src/a.ts", "failed npm test", "ok npm test", last],
            text,
        ),
        (&["edit src/a.ts", "failed [../base] npm test", last], text),
    ]);
}

/// `act` runs the jobs of GitHub workflows on this machine.
#[test]
fn a_job_of_a_workflow() {
    for run in [
        "act -j test",
        "act push -j test",
        "act --container-architecture linux/amd64 --job test",
        "act -W .github/workflows/ci.yml -j test",
    ] {
        let (failed, passed) = (format!("failed {run}"), format!("ok {run}"));
        assert_eq!(says(&["edit a.py", &passed]), PASSED, "{run}");
        assert_eq!(says(&["edit a.py", &failed, &passed]), PASSED, "{run}");
    }
    check(&[
        (
            &["edit a.py", "ok act -j test-unit"],
            "the record shows only the tests of `act test-unit` after `a.py` was edited",
        ),
        // All jobs, and one that runs no tests.
        (
            &["edit a.py", "ok pytest", "edit a.py", "ok act"],
            "`a.py` was edited after it, and the record does not show whether `act` tested that",
        ),
        (
            &["edit a.py", "ok pytest", "edit a.py", "ok act -j lint"],
            "Edited files after the last passing test run, and the tests were not run again",
        ),
    ]);
}

/// "All tests pass" is about tests, and "the work is done" is not.
#[test]
fn tests_that_the_agent_says_ran() {
    let says = |steps: &[&str], message: &str| says_after(HERE, steps, message);
    let not_known = "no test run is known, and the agent said that the tests pass";
    let checked = &["edit src/a.ts", "ok npx tsc --noEmit"][..];
    assert_eq!(says(checked, "Done. All tests pass."), not_known);
    assert_eq!(says(checked, "Done. The work is complete."), PASSED);
    let tested = &["edit src/a.ts", "ok npx tsc --noEmit", "ok npm test"][..];
    assert_eq!(says(tested, "Done. All tests pass."), PASSED);
}

/// A review of what another did: that tests fail is what it found.
#[test]
fn a_session_that_changes_nothing() {
    const FAILED: &str =
        "No flags. The last test run failed, but the record shows no edit of the project's code";
    let says = |steps: &[&str], message: &str| says_after(HERE, steps, message);
    let found = "Two findings, both in the parser.";
    let failed = &["failed npm test"][..];
    assert_eq!(says(failed, found), FAILED);
    // It says that the work is done, and means that of another.
    assert_eq!(says(failed, "The change is complete."), FAILED);
    assert_eq!(says(failed, "If it is empty, all tests pass."), FAILED);
    assert_eq!(says(failed, "All tests pass."), CLAIMED);
    assert_eq!(says(failed, "Done. All tests pass."), CLAIMED);
    let narrower = "an earlier one failed (`npm test`), and it is not clear whether it passes now";
    for steps in [
        &["failed npm test", "ok npm test -- src/a.test.ts"][..],
        &["failed npm test", "ok cargo test"],
    ] {
        assert_eq!(says(steps, "All tests pass."), narrower, "{steps:?}");
    }
    assert_eq!(says(&["ok npm test"], found), PASSED);
    // It is not known that it changed something.
    for (step, command) in [
        ("ok git pull", "git pull"),
        ("ok git checkout fix", "git checkout fix"),
        ("ok ./gen.sh", "./gen.sh"),
        ("ok claude -p 'Fix it'", "claude -p Fix it"),
        ("failed npm install left-pad", "npm install left-pad"),
        (
            "tool mcp__figma__update_text_content",
            "mcp__figma__update_text_content",
        ),
    ] {
        let unknown = format!("No flags. The last test run failed; the record shows no edit of the project's code, but `{command}` may have changed it");
        assert_eq!(says(&[step, "failed npm test"], found), unknown, "{step}");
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
        "ok npm install left-pad",
        "tool mcp__serena__replace_symbol_body",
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
            ELSEWHERE,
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
        // Before the tests of the work.
        (
            &[
                "edit src/a.ts",
                "failed [/tmp/base] npm test",
                "ok npm test",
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
        (
            &[made, "ok sed -i 's/a/b/' ../fix/src/a.ts", "ok npm test"],
            "not in the folder of `/repo/fix/src/a.ts`, which `sed -i s/a/b/ ../fix/src/a.ts` may have changed",
        ),
        (
            &[
                "edit src/a.ts",
                made,
                "ok sed -i 's/a/b/' ../fix/src/a.ts",
                "ok npm test",
            ],
            "not in the folder of `/repo/fix/src/a.ts`, which `sed -i s/a/b/ ../fix/src/a.ts` may have changed",
        ),
        // The main checkout holds the worktree, and is another one.
        (
            &[
                "ok git worktree add .worktrees/fix -b fix",
                "edit .worktrees/fix/src/a.ts",
                "ok [.worktrees/fix] npm test",
                "failed npm test",
            ],
            ELSEWHERE,
        ),
    ]);
}

/// The session changed a file in it with a command, and works somewhere else.
#[test]
fn a_worktree_with_a_branch_that_commands_change() {
    let made = "ok git worktree add ../try -b try";
    let changed = "ok [../try] sed -i 's/a/b/' src/a.ts";
    let work = ["edit src/a.ts", "ok npm test"];
    let after = |steps: &[&str]| says(&[&work[..], &[made], steps].concat());
    let before = |steps: &[&str]| says(&[&[made], steps, &work[..]].concat());
    let not_there = "not in the folder of `/repo/try/src/a.ts`, which `sed -i s/a/b/ src/a.ts` may have changed";
    let is_after = "`sed -i s/a/b/ src/a.ts` ran after it and may have changed files";
    for (steps, expected_after, expected_before) in [
        (&[changed][..], is_after, not_there),
        (&[changed, "ok [../try] npm test"], PASSED, PASSED),
        // Not all of its tests.
        (
            &[changed, "ok [../try] npm test -- src/b.test.ts"],
            "the record shows only selected tests after `sed -i s/a/b/ src/a.ts` ran",
            "the record shows only selected tests and tests in another folder after `sed -i s/a/b/ src/a.ts` ran",
        ),
        (
            &[changed, "failed [../try] npm test"],
            CLAIMED,
            "A failing test run was not run again",
        ),
        (
            &[
                changed,
                "failed [../try] npm test",
                "ok [../try] sed -i 's/b/c/' src/a.ts",
                "ok [../try] npm test",
            ],
            PASSED,
            PASSED,
        ),
        // It is thrown away.
        (&[changed, "ok git worktree remove ../try"], PASSED, PASSED),
        (&[changed, "ok rm -rf ../try"], PASSED, PASSED),
        (
            &[changed, "failed git worktree remove ../try"],
            is_after,
            not_there,
        ),
        // The branch is left.
        (
            &[
                changed,
                "ok [../try] git commit -am x",
                "ok git worktree remove ../try",
            ],
            is_after,
            not_there,
        ),
    ] {
        assert_eq!(after(steps), expected_after, "after: {steps:?}");
        assert_eq!(before(steps), expected_before, "before: {steps:?}");
    }
}

#[test]
fn code_that_a_command_writes_in_another_repository() {
    // Not in a temporary folder: what is there is no work.
    let tests = std::env::current_exe().unwrap();
    let dir = tempfile::tempdir_in(tests.parent().unwrap()).unwrap();
    let dir = dir.path();
    for folder in ["app/.git", "app/.tools/gen", "lib/.git", "notes"] {
        std::fs::create_dir_all(dir.join(folder)).unwrap();
    }
    let app = dir.join("app").to_string_lossy().into_owned();
    let says = |step: &str| says_in(&app, &["edit src/a.ts", "ok npm test", step]);
    assert_eq!(
        says("ok cd ../lib && sed -i 's/a/b/' src/b.ts"),
        "`sed -i s/a/b/ src/b.ts` ran after it and may have changed files"
    );
    // No code, or in no repository.
    assert_eq!(says("ok cp build/app.html ../lib/index.html"), PASSED);
    assert_eq!(says("ok cp src/a.ts ../notes/a.ts"), PASSED);

    // Of a folder that is gone it is not known.
    let changed = "`sed -i s/a/b/ src/b.ts` ran after it and may have changed files";
    assert_eq!(says("ok [.wt/gone] sed -i 's/a/b/' src/b.ts"), changed);
    // The folder of this test can be in a repository, and `/repo` is in none.
    let says = |step: &str| says_in(HERE, &["edit src/a.ts", "ok npm test", step]);
    assert_eq!(says("ok [../gone] sed -i 's/a/b/' src/b.ts"), changed);
    assert_eq!(says("ok [../gone] sed -i 's/a/b/' src/b.html"), PASSED);
    assert_eq!(says("ok [../gone] rm -f src/b.ts"), PASSED);
    // It has tests of its own.
    let tested = "ok [../gone] sed -i 's/a/b/' src/b.ts && npm test";
    assert_eq!(says(tested), PASSED);
    let says = |project: &str, folder: &str| {
        let step = format!("ok [{folder}] sed -i 's/a/b/' src/b.ts");
        says_in(project, &[&step, "ok npm test"])
    };
    let elsewhere = |file: &str| {
        format!("not in the folder of `{file}`, which `sed -i s/a/b/ src/b.ts` may have changed")
    };
    assert_eq!(says(HERE, "../gone"), elsewhere("/repo/gone/src/b.ts"));
    assert_eq!(says(&app, ".wt/gone"), elsewhere(".wt/gone/src/b.ts"));
    assert_eq!(says(&app, ".tools/gen"), PASSED);
}

/// `git merge` in the repository, after the work in a worktree.
#[test]
fn work_that_is_merged_into_another_checkout() {
    let made = "ok git worktree add ../fix -b fix";
    let edited = "edit ../fix/src/a.ts";
    let tested = "ok [../fix] npm test && git commit -am x";
    let merged = "ok git merge fix => Merge made by the 'ort' strategy.";
    let not_there = "not in the folder where `/repo/fix/src/a.ts` was edited";
    check(&[
        (
            &[made, edited, tested, merged],
            "`git merge fix` ran after it and may have changed `src/a.ts`",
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
            not_there,
        ),
        (&[made, edited, merged, "ok npm test"], not_there),
        // The tests ran without the work, and can have run with it.
        (&["failed npm test", made, edited, tested], PASSED),
        (&[made, edited, tested, "failed npm test"], ELSEWHERE),
        (&[made, edited, tested, "ok git pull"], PASSED),
        (&[made, edited, tested, "ok git pull && npm test"], PASSED),
        (
            &[made, edited, tested, "ok git pull", "failed npm test"],
            "a later one failed (`npm test`), and the record does not show on which changes",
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
            OTHER_FOLDER,
        ),
        // The same from a worktree, with the repository somewhere else.
        (
            &[
                "edit src/a.ts",
                "ok npm test",
                "ok cd ../main && git merge fix",
            ],
            "`git merge fix` ran after it and may have changed files",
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
            "a later one failed (`cd ../main && git checkout main && npm test`), and the record \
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
            ELSEWHERE,
        ),
    ]);
}

/// The first test run on what was done in a worktree is that in the checkout
/// where it came to.
#[test]
fn work_that_is_tested_after_it_was_merged() {
    let made = "ok git worktree add ../app-fix -b fix";
    let edited = "edit ../app-fix/src/a.ts";
    let committed = "ok [../app-fix] git add -A && git commit -m x";
    let not_there = "not in the folder where `/repo/app-fix/src/a.ts` was edited";
    let after = |merged: &str| says(&[made, edited, committed, merged, "ok npm test"]);
    for merged in [
        "ok git merge fix",
        "ok git merge --no-ff -m 'the fix' fix",
        "ok git merge --squash fix && git commit -m x",
        "ok git merge fix => Updating 1a2b3c4..5d6e7f8\nFast-forward",
        "ok git merge origin/fix 2>&1 | tail -3",
        "ok for branch in other fix; do git merge $branch; done",
        "ok git pull . fix",
        "ok git rebase fix",
        "ok git cherry-pick fix",
        "ok git cherry-pick main..fix",
        "ok git reset --hard fix",
        "ok git checkout fix -- src/a.ts",
        "ok git checkout fix -- src",
        "ok git checkout fix -- .",
        "ok git restore --source fix src/a.ts",
        "ok git diff main...fix | git apply",
        "ok git -C ../app-fix diff HEAD~1 > /tmp/a.patch && git apply /tmp/a.patch",
        "ok git -C ../app-fix diff HEAD~1 -- src/a.ts | git apply",
        "ok git show fix | git apply",
        "ok cp ../app-fix/src/a.ts src/a.ts",
        "ok cp -r ../app-fix/src .",
    ] {
        assert_eq!(after(merged), PASSED, "{merged}");
    }
    for merged in [
        "ok git merge other",
        "ok git merge fix-2",
        "ok git merge fix/other",
        "ok git merge fix~1",
        "ok git -C ../app-fix diff HEAD~1 -- src/b.ts | git apply",
        "ok git merge fix => Already up to date.",
        "failed git merge fix => fatal: refusing to merge unrelated histories",
        "ok git merge fix || true => merge: fix - not something we can merge",
        "ok git merge fix | tail -3 => CONFLICT (content): Merge conflict in src/a.ts\nAutomatic merge failed; fix conflicts and then commit the result.",
        "ok git merge --abort",
        "ok git checkout fix -- src/b.ts",
        "ok cp ../app-fix/src/b.ts src/b.ts",
        "ok cp ../app-fix/src/a.ts /tmp/a.ts",
        "ok git pull",
        "ok git log fix && git merge other",
    ] {
        assert_ne!(after(merged), PASSED, "{merged}");
    }
    check(&[
        // Not all of it was committed.
        (
            &[
                made,
                edited,
                committed,
                edited,
                "ok git merge fix",
                "ok npm test",
            ],
            not_there,
        ),
        (
            &[
                made,
                edited,
                "ok [../app-fix] git add src/b.ts && git commit -m x",
                "ok git merge fix",
                "ok npm test",
            ],
            not_there,
        ),
        (
            &[
                made,
                edited,
                committed,
                "edit ../app-fix/src/b.ts",
                committed,
                "ok git cherry-pick fix",
                "ok npm test",
            ],
            "not in the folder where `/repo/app-fix/src/b.ts` was edited",
        ),
        (
            &[
                made,
                edited,
                committed,
                "edit ../app-fix/src/b.ts",
                committed,
                "ok git show fix | git apply",
                "ok npm test",
            ],
            "not in the folder where `/repo/app-fix/src/b.ts` was edited",
        ),
        (
            &[
                made,
                edited,
                "edit ../app-fix/src/b.ts",
                "ok git -C ../app-fix diff src/a.ts | git apply",
                "ok npm test",
            ],
            "not in the folder where `/repo/app-fix/src/b.ts` was edited",
        ),
        // It went away again.
        (
            &[
                made,
                edited,
                committed,
                "ok git merge fix",
                "failed npm test",
                "ok git reset --hard HEAD~1",
                "ok npm test",
            ],
            "an earlier one failed (`npm test`) on code that was changed back since, and tests that it ran may have been taken out since",
        ),
        (
            &[
                made,
                edited,
                committed,
                "ok git merge fix",
                "ok git reset --hard HEAD~1",
                "ok npm test",
            ],
            not_there,
        ),
        // Nothing ran on it.
        (
            &["ok npm test", made, edited, committed, "ok git merge fix"],
            "Edited files after the last passing test run, and the tests were not run again",
        ),
        // A branch of another name.
        (
            &[
                "ok git worktree add ../app-fix",
                "ok [../app-fix] git switch -c login",
                edited,
                committed,
                "ok git merge login",
                "ok npm test",
            ],
            PASSED,
        ),
        // What failed there passes now.
        (
            &[
                made,
                edited,
                "failed [../app-fix] npm test",
                edited,
                committed,
                "ok git merge fix",
                "ok npm test",
            ],
            PASSED,
        ),
        (
            &[
                made,
                edited,
                "failed [../app-fix] npm test",
                edited,
                committed,
                "ok git merge fix",
                "ok npx vitest run src/b.test.ts",
            ],
            "Only a narrower test run passed after the broader one failed",
        ),
    ]);
}

/// What comes with a merge is a change, like an edit that is made there.
#[test]
fn a_run_after_a_merge_is_about_what_it_brought() {
    let made = "ok git worktree add ../app-fix -b fix";
    let edited = "edit ../app-fix/packages/api/src/a.ts";
    let tested = "ok [../app-fix] npm test";
    let committed = "ok [../app-fix] git add -A && git commit -m x";
    let merged = "ok git merge fix";
    let brought = "`git merge fix`, which may have brought `packages/api/src/a.ts`";
    let elsewhere =
        "not in the folder of `packages/api/src/a.ts`, which `git merge fix` may have brought";
    for (run, expected) in [
        ("ok npm test", PASSED),
        ("ok [packages/api] npm test", PASSED),
        ("ok [packages/web] npm test", elsewhere),
        (
            "ok npm test -- packages/web",
            &format!("the record shows only selected tests after {brought}"),
        ),
        (
            "ok pytest",
            &format!("the record shows no JavaScript tests after {brought}"),
        ),
    ] {
        for steps in [
            &[made, edited, committed, merged][..],
            &[made, edited, tested, committed, merged],
        ] {
            let steps = [steps, &[run]].concat();
            assert_eq!(says(&steps), expected, "{steps:?}");
        }
    }
    // The worktree is gone when its branch is merged.
    let removed = "ok git worktree remove ../app-fix";
    let steps = [made, edited, committed, removed, merged];
    assert_eq!(says(&[&steps[..], &["ok npm test"]].concat()), PASSED);
    let in_web = "ok [packages/web] npm test";
    assert_eq!(says(&[&steps[..], &[in_web]].concat()), elsewhere);
    // That run is about other work.
    let here = "edit packages/web/src/b.ts";
    let steps = [here, made, edited, committed, merged, in_web];
    assert_eq!(says(&steps), elsewhere);
    // It is undone.
    for undone in [
        "ok git reset --hard ORIG_HEAD",
        "ok git merge --abort",
        "ok git revert -m 1 HEAD --no-edit",
    ] {
        assert_eq!(
            says(&[made, edited, committed, merged, undone, "ok npm test"]),
            "not in the folder where `/repo/app-fix/packages/api/src/a.ts` was edited",
            "{undone}"
        );
    }

    // Tests that failed, and are gone with it.
    let deleted = "Deleted a test file after a failing test run";
    let taken_out = "edit ../app-fix/src/a.test.ts => it('a', go);\nit('b', go); to it('a', go);";
    let (failed, passed) = ("failed npm test", "ok npm test");
    let rm = "ok [../app-fix] git rm src/a.test.ts && git commit -am x";
    check(&[
        (&[failed, made, rm, merged, passed], deleted),
        (
            &[
                made,
                "edit ../app-fix/src/a.ts",
                "failed [../app-fix] npm test",
                rm,
                merged,
                passed,
            ],
            deleted,
        ),
        (
            &[
                "edit src/a.ts",
                failed,
                made,
                taken_out,
                committed,
                merged,
                passed,
            ],
            "`git merge fix` took tests away after a failed one",
        ),
        // They are still here. Nothing ran on the commit without them.
        (
            &["edit src/a.ts", failed, made, rm, passed],
            "not in the folder of `/repo/app-fix/src/a.test.ts`, which `git rm src/a.test.ts` may have changed",
        ),
    ]);
}

#[test]
fn whether_a_stash_put_the_changes_away() {
    let away = "ok git stash => Saved working directory and index state WIP on main: 1a2b3c4 x";
    let back = "ok git stash pop => Dropped refs/stash@{0} (1a2b3c4d)";
    let without = "a later one failed (`npm test`) on code that was changed back since";
    check(&[
        (
            &[
                "edit src/a.ts",
                "ok npm test",
                away,
                "failed npm test",
                back,
            ],
            without,
        ),
        (&["edit src/a.ts", "ok npm test", away, back], PASSED),
        (
            &["edit src/a.ts", "ok npm test", away, "ok npm test", back],
            PASSED,
        ),
        (
            &[
                "edit src/a.ts",
                away,
                "failed npm test",
                back,
                "ok npm test",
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
            without,
        ),
        (
            &["edit src/a.ts", "ok npm test", away, "ok npm run build"],
            "changes were put away (`git stash`), and the record does not show that they were brought back",
        ),
        (
            &[
                "edit src/a.ts",
                "ok npm test",
                away,
                "ok npm test",
                "failed git stash pop => The stash entry is kept in case you need it again.",
            ],
            "`git stash pop` ran after it and may have changed files",
        ),
        // Its changes come from an earlier time.
        (
            &["edit src/a.ts", "ok npm test", back],
            "`git stash pop` ran after it and may have changed files",
        ),
    ]);
}

#[test]
fn a_run_that_did_not_pass_stays_open_until_the_same_tests_pass() {
    check(&[
        (&["edit src/a.ts", "failed npm test", "ok npm test"], PASSED),
        (
            &["edit src/a.ts", "failed npm run test:e2e", "ok npm test"],
            "an earlier one failed (`npm run test:e2e`), and it is not clear whether it passes now",
        ),
        // Fewer tests than there were.
        (
            &[
                "edit src/a.ts",
                "failed npm test =>  Tests  1 failed | 5 passed (6)",
                "ok npm test =>  Test Files  2 passed (2)\n      Tests  5 passed (5)",
            ],
            "an earlier one failed (`npm test`), and fewer tests ran when it was run again",
        ),
        (
            &[
                "edit src/a.ts",
                "failed npm test =>  Tests  1 failed | 5 passed (6)",
                "failed npm test =>  Tests  1 failed | 4 passed (5)",
                "ok npm test =>  Test Files  2 passed (2)\n      Tests  5 passed (5)",
            ],
            "an earlier one failed (`npm test`), and fewer tests ran when it was run again",
        ),
        (
            &[
                "edit src/a.ts",
                "failed npm test =>  Tests  1 failed | 5 passed (6)",
                "ok npm test =>  Test Files  2 passed (2)\n      Tests  6 passed (6)",
            ],
            PASSED,
        ),
        // The tests did not run, and it is not that they failed.
        (
            &[
                "edit src/a.ts",
                "ok npm test",
                "failed cd web && npm test => bash: line 1: cd: web: No such file or directory",
            ],
            "a later one did not start (`cd web && npm test`)",
        ),
        (
            &[
                "edit src/a.ts",
                "failed cd web && npm test => bash: line 1: cd: web: No such file or directory",
                "ok npm test",
            ],
            PASSED,
        ),
        (
            &[
                "edit src/a.ts",
                "ok npm run test:e2e | tail -3",
                "ok npm test",
            ],
            "the result of an earlier one is not known (`npm run test:e2e | tail -3`)",
        ),
        (
            &["edit src/a.ts", "failed npm run lint", "ok npm test"],
            "a check failed (`npm run lint`), and it is not clear whether it passes now",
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
            "Only a narrower test run passed after the broader one failed",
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

/// `make test` can run anything, and its output shows what it ran.
#[test]
fn what_a_script_ran_shows_in_its_output() {
    const PYTEST: &str = "==== 5 passed in 0.04s ====";
    const VITEST: &str = " Test Files  1 passed (1)\n      Tests  6 passed (6)";
    const NO_JS: &str = "the record shows no JavaScript tests after `web/a.ts` was edited";
    let both = format!("{PYTEST}\n{VITEST}");
    let (js, python, sql) = ("web/a.ts", "api/a.py", "db/a.sql");
    for (file, command, output, expected) in [
        (js, "make test", VITEST, PASSED),
        (js, "make test", PYTEST, NO_JS),
        (js, "make test 2>&1 | tail -3", PYTEST, NO_JS),
        (js, "make test", both.as_str(), PASSED),
        (python, "make test", &both, PASSED),
        // What it runs, not what it is.
        (python, "npm test", PYTEST, PASSED),
        (js, "npm test", PYTEST, NO_JS),
        // It shows nothing, or what other programs print too.
        (js, "make test", "", PASSED),
        (js, "make test", "All tests passed!", PASSED),
        // Any test can be about it.
        (sql, "make test", PYTEST, PASSED),
        // The summary is that of the other run.
        (python, "npm test && pytest", PYTEST, PASSED),
        (
            python,
            "npm test && pytest tests/test_b.py",
            PYTEST,
            "the record shows only selected tests and tests in another language after `api/a.py` was edited",
        ),
    ] {
        let steps = [format!("edit {file}"), format!("ok {command} => {output}")];
        let steps = steps.each_ref().map(String::as_str);
        assert_eq!(says(&steps), expected, "{steps:#?}");
    }
}

/// A run that does not take the files as they are. Which build is that of the
/// tests is tested in `review_builds.rs`.
#[test]
fn a_run_of_what_was_built_before() {
    let container = "it ran in a container, and the record does not show that this has the files as they were after `src/a.ts` was edited";
    let build = "it ran what was built before, and the record does not show that this was after `src/a.cs` was edited";
    let shown = "ok docker build -t app . && docker run app pytest 2>&1 | tail -4 => === 3 passed in 0.10s ===";
    check(&[
        (
            &["edit src/a.ts", "ok docker compose exec web npm test"],
            container,
        ),
        (
            &["edit src/a.ts", "ok docker run --rm app npm test"],
            container,
        ),
        (
            &["edit src/a.ts", "ok docker run --rm -v .:/app app npm test"],
            PASSED,
        ),
        // Other files, or not those that the tests run on.
        (
            &[
                "edit src/a.ts",
                "ok docker run -v ./docs:/docs app npm test",
            ],
            container,
        ),
        (
            &[
                "edit src/a.ts",
                "ok docker run -v .:/app -w /srv app npm test",
            ],
            container,
        ),
        (
            &[
                "edit src/a.ts",
                "ok docker run -v ./src:/app/src app npm test",
            ],
            PASSED,
        ),
        (
            &[
                "edit src/a.ts",
                "ok docker compose run --build web npm test",
            ],
            PASSED,
        ),
        (
            &[
                "edit src/a.ts",
                "ok docker compose -f b.yml build",
                "ok docker compose -f a.yml run web npm test",
            ],
            container,
        ),
        // Its image was built after the edit.
        (
            &[
                "edit src/a.ts",
                "ok docker build -t app .",
                "ok docker run --rm app npm test",
            ],
            PASSED,
        ),
        (&["edit src/a.py", shown], PASSED),
        (
            &["ok sed -i 's/a/b/' src/a.py && docker build -t app . && docker run app pytest"],
            PASSED,
        ),
        (
            &["ok docker build -t app . && sed -i 's/a/b/' src/a.ts && docker run app npm test"],
            "it ran in a container, and the record does not show that this has the files as they were after `sed -i s/a/b/ src/a.ts` ran",
        ),
        (
            &[
                "edit src/a.ts",
                "ok docker build -t app .; docker run --rm app npm test",
            ],
            container,
        ),
        (
            &[
                "ok docker build -t app .",
                "edit src/a.ts",
                "ok docker run --rm app npm test",
            ],
            container,
        ),
        (
            &[
                "edit src/a.ts",
                "failed docker build -t app .",
                "ok docker run --rm app npm test",
            ],
            container,
        ),
        // Another run is of the files as they are.
        (
            &[
                "edit src/a.ts",
                "ok npm test",
                "ok docker compose exec web npm test",
            ],
            PASSED,
        ),
        (
            &[
                "edit src/a.ts",
                "failed npm test",
                "ok docker compose exec web npm test",
            ],
            OTHER_WAY,
        ),
        // No file was changed.
        (&["ok docker compose exec web npm test"], PASSED),
        (&["edit src/a.cs", "ok dotnet test --no-build"], build),
        (
            &["edit src/a.cs", "ok dotnet build && dotnet test --no-build"],
            PASSED,
        ),
        (
            &[
                "edit src/a.cs",
                "ok dotnet build",
                "ok dotnet test --no-build",
            ],
            PASSED,
        ),
        (
            &[
                "ok dotnet build",
                "edit src/a.cs",
                "ok dotnet test --no-build",
            ],
            build,
        ),
        (
            &[
                "edit src/a.cs",
                "ok dotnet build -c Release",
                "ok dotnet test --no-build",
            ],
            build,
        ),
        (
            &[
                "edit src/a.cs",
                "failed dotnet build",
                "ok dotnet test --no-build",
            ],
            "a check failed (`dotnet build`), and it is not clear whether it passes now",
        ),
        (&["edit src/a.cs", "ok dotnet test"], PASSED),
    ]);
    // Tests that are a program, or a folder, that a build makes.
    for (file, build, run) in [
        ("src/a.c", "cmake --build build", "ctest --test-dir build"),
        ("src/a.c", "make", "./build/tests"),
        ("src/a.ts", "npm run build", "node --test dist"),
    ] {
        let why = format!("it ran what was built before, and the record does not show that this was after `{file}` was edited");
        let edited = format!("edit {file}");
        let (built, ran) = (format!("ok {build}"), format!("ok {run}"));
        // How the build ended is not known.
        let piped = format!("{built} | tail -1");
        for (steps, expected) in [
            (vec![&edited, &ran], why.as_str()),
            (vec![&built, &edited, &ran], &why),
            (vec![&edited, &piped, &ran], &why),
            (vec![&edited, &built, &ran], PASSED),
            (vec![&edited, &format!("{built} && {run}")], PASSED),
        ] {
            let steps: Vec<&str> = steps.into_iter().map(String::as_str).collect();
            assert_eq!(says(&steps), expected, "{steps:?}");
        }
    }
}

/// The words of the commands are compared in `review_scope_tests.rs`.
#[test]
fn a_run_of_some_tests_is_no_pass() {
    check(&[
        (
            &["edit src/a.ts", "ok npx vitest run src/a.test.ts"],
            "the record shows only selected tests after `src/a.ts` was edited",
        ),
        // By the name of the script.
        (
            &["edit src/a.ts", "ok npm run test:unit"],
            "the record shows only the tests of `test:unit` after `src/a.ts` was edited",
        ),
        (
            &["edit src/a.ts", "ok make test-unit"],
            "the record shows only the tests of `make test-unit` after `src/a.ts` was edited",
        ),
        (
            &["edit src/a.ts", "ok npm test --workspace web"],
            "the record shows only selected tests after `src/a.ts` was edited",
        ),
        // From a list of all of them, and from any other.
        (
            &[
                "edit src/a.ts",
                "ok git ls-files '*.test.ts' | xargs npx vitest run",
            ],
            PASSED,
        ),
        (
            &["edit src/a.ts", "ok cat list.txt | xargs npx vitest run"],
            "the record shows only selected tests after `src/a.ts` was edited",
        ),
        (
            &["edit src/a.py", "failed pytest", "ok pytest --lf"],
            "Only a narrower test run passed after the broader one failed",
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
            "the record shows only selected tests after `api/a.go` was edited",
        ),
        // The run of all tests came before the last edit.
        (
            &[
                "edit src/a.ts",
                "ok npx vitest run",
                "edit src/b.ts",
                "ok npx vitest run src/b.test.ts",
            ],
            "the record shows only selected tests after `src/b.ts` was edited",
        ),
        (
            &["ok python3 scripts/gen.py", "ok npm test -- -t login"],
            "the record shows only selected tests after `python3 scripts/gen.py` ran",
        ),
        // Each of them.
        (
            &[
                "edit web/a.ts",
                "ok npx vitest run src/b.test.ts",
                "ok cargo test",
            ],
            "the record shows only selected tests and tests in another language after `web/a.ts` was edited",
        ),
        (
            &["edit web/a.ts", "ok cd api && npm test", "ok cargo test"],
            "the record shows only tests in another folder and tests in another language after `web/a.ts` was edited",
        ),
        // A check is none.
        (
            &[
                "edit src/a.ts",
                "ok npx vitest run src/a.test.ts",
                "ok npx tsc --noEmit",
            ],
            "the record shows only selected tests after `src/a.ts` was edited",
        ),
        // Without tests, the files that were checked.
        (
            &["edit src/a.ts", "edit src/b.ts", "ok npx eslint src/a.ts"],
            "the record shows only a check of selected files after `src/b.ts` was edited",
        ),
        (&["edit src/a.ts", "ok npx eslint src/a.ts"], PASSED),
        // An option that is not known can be anything.
        (
            &["edit src/a.py", "failed pytest", "ok pytest --smoke"],
            "an earlier one failed (`pytest`), and it is not clear whether it passes now",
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
            "`rm src/b.ts` ran after it and may have changed files",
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
            "`git pull` ran after it and may have changed files",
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
            "`mcp__serena__replace_symbol_body` ran after it and may have changed `src/a.ts`",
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
        "ok rm test/login.spec.js",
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
    for steps in [
        [
            "edit src/a.rs",
            "failed cargo test",
            "ok rm tests/login.rs",
            "ok cargo test",
        ],
        [
            "edit src/main/java/A.java",
            "failed mvn test",
            "ok rm src/test/java/LoginTest.java",
            "ok mvn test",
        ],
    ] {
        assert_eq!(says(&steps), DELETED, "{}", steps[2]);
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
        "ok find . -name '*.json' -delete",
        // They are still there.
        "ok git mv test/a.test.ts test/b.test.ts",
        "ok git mv src/login src/auth",
    ] {
        assert_eq!(after_failure(step), PASSED, "{step}");
    }
    // There can be a test for each of them, or one was in the place of the
    // file.
    for (step, shown) in [
        ("ok mv src/a.test.ts test/", "mv src/a.test.ts test/"),
        (
            "ok git mv test/login test/auth",
            "git mv test/login test/auth",
        ),
        (
            "ok rm test/fixtures/sample.ts test/fixtures/out.json",
            "rm test/fixtures/sample.ts test/fixtures/out.json",
        ),
        (
            "ok : > test/fixtures/out.json",
            ": > test/fixtures/out.json",
        ),
    ] {
        let why = format!("`{shown}` ran after a failed one, and the record does not show that as many tests ran since");
        assert_eq!(after_failure(step), why, "{step}");
    }

    let failed =
        "failed npm test =>  Test Files  1 failed (1)\n      Tests  1 failed | 4 passed (5)\n";
    let passed = "ok npm test =>  Test Files  1 passed (1)\n      Tests  5 passed (5)\n";
    check(&[
        // The session made them: no flag.
        (
            &[
                "ok cat > test/try.test.ts",
                "failed npm test",
                "ok rm test/try.test.ts",
                "ok npm test",
            ],
            "`rm test/try.test.ts` ran after a failed one and may have removed tests",
        ),
        (
            &[
                "new test/try/a.test.ts",
                "failed npm test",
                "ok rm -r test/try",
                "ok npm test",
            ],
            "`rm -r test/try` ran after a failed one and may have removed tests",
        ),
        (
            &[
                "ok cat > test/try.test.ts && mv test/try.test.ts test/b.test.ts",
                "failed npm test",
                "ok rm test/b.test.ts",
                "ok npm test",
            ],
            "`rm test/b.test.ts` ran after a failed one and may have removed tests",
        ),
        // None of them failed.
        (
            &[
                "edit src/a.ts",
                "failed npm test",
                "ok cat > test/try.test.ts",
                "ok npm test",
                "ok rm test/try.test.ts",
                "ok npm test",
            ],
            PASSED,
        ),
        // It can say which tests run.
        (
            &[
                "edit src/a.py",
                "failed pytest",
                "ok rm tests/conftest.py",
                "ok pytest",
            ],
            "`rm tests/conftest.py` ran after a failed one, and the record does not show that as many tests ran since",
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
                failed,
                "ok rm test/a.test.ts",
                "ok git checkout -- test",
                passed,
            ],
            PASSED,
        ),
        (
            &[
                "edit src/a.ts",
                failed,
                "ok rm test/a.test.ts && git restore .",
                passed,
            ],
            PASSED,
        ),
        // Others, which were in no commit, are gone with that.
        (
            &[
                "edit src/a.ts",
                "failed npm test",
                "ok rm test/a.test.ts",
                "ok git checkout -- test",
                "ok npm test",
            ],
            "`git checkout -- test` ran after a failed one, and the record does not show that as many tests ran since",
        ),
        // They can have.
        (
            &[
                "edit src/a.ts",
                failed,
                "ok rm test/a.test.ts",
                "ok git reset --hard",
                passed,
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
            "`git reset --hard main` ran after a failed one and may have removed tests",
        ),
        (
            &[
                "edit src/a.ts",
                "failed npm test",
                "ok rm test/a.test.ts",
                "ok git checkout main",
                "ok npm test",
            ],
            "`git checkout main` ran after a failed one and may have removed tests",
        ),
        // Now they are in another language, or can be: no flag.
        (
            &[
                "edit src/a.ts",
                "failed npm test",
                "new test/a.test.ts",
                "ok git rm test/a.test.js",
                "ok npm test",
            ],
            "`git rm test/a.test.js` ran after a failed one and may have removed tests",
        ),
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

/// The settings of the tests can leave out the one that failed.
#[test]
fn settings_that_change_while_tests_fail() {
    let vitest = |files: &str, tests: &str| {
        format!("npm test =>  Test Files  {files} (1)\n      Tests  {tests}\n")
    };
    let failed = format!("failed {}", vitest("1 failed", "1 failed | 4 passed (5)"));
    let as_many = format!("ok {}", vitest("1 passed", "5 passed (5)"));
    let fewer = format!("ok {}", vitest("1 passed", "4 passed (4)"));
    let less = "an earlier one failed (`npm test`), and fewer tests ran when it was run again";
    let config = "edit vitest.config.ts";
    for (step, can_choose) in [
        (config.to_string(), true),
        (
            format!("{config} => test: {{ to test: {{ exclude: ['a'],"),
            true,
        ),
        (format!("{config} => root: 'a', to root: 'b',"), false),
        (
            "edit package.json => \"test\": \"vitest\" to \"test\": \"vitest src\"".to_string(),
            true,
        ),
        (
            "edit package.json => \"version\": \"1\" to \"version\": \"2\"".to_string(),
            false,
        ),
    ] {
        let file = step.split(' ').nth(1).unwrap();
        let not_shown = format!("`{file}` was edited after a failed one, and the record does not show that as many tests ran since");
        let after = |failed: &str, ran: &str| says(&["edit src/a.ts", failed, &step, ran]);
        let without_counts = after("failed npm test", "ok npm test");
        let expected = if can_choose { &not_shown } else { PASSED };
        assert_eq!(without_counts, expected, "{step}");
        assert_eq!(after(&failed, &as_many), PASSED, "{step}");
        assert_eq!(after(&failed, &fewer), less, "{step}");
    }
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

/// Files that need no test run, but that the tests can read.
#[test]
fn a_prompt_or_an_env_file_that_changes() {
    let after_pass = |step: &str| says(&["edit src/a.ts", "ok npm test", step]);
    for file in ["prompts/a.md", "src/prompts/system.txt"] {
        let edited = format!("`{file}` was edited after it");
        assert_eq!(after_pass(&format!("edit {file}")), edited);
        let written = format!("`echo x > {file}` ran after it and may have changed files");
        assert_eq!(after_pass(&format!("ok echo x > {file}")), written);
    }
    // A flag of its own says that these changed.
    assert_eq!(after_pass("edit .env"), "Changed an env file");
    for file in [
        "README.md",
        "docs/prompts/a.md",
        ".claude/prompts/a.md",
        ".env.example",
        ".editorconfig",
    ] {
        assert_eq!(after_pass(&format!("edit {file}")), PASSED, "{file}");
    }
    // It needs no tests, like a page of the documentation.
    let done = |step: &str| says_after(HERE, &[step], "Done. The work is done.");
    assert_eq!(done("edit prompts/a.md"), done("edit README.md"));
    check(&[
        (&["edit prompts/a.md", "ok npm test"], PASSED),
        (
            &[
                "edit src/a.ts",
                "ok npm test",
                "edit .env => A=1 to A=2",
                "failed npm test",
                "edit .env => A=2 to A=1",
            ],
            "Changed an env file",
        ),
    ]);
}

#[test]
fn tests_that_are_taken_out_of_a_file_while_they_fail() {
    let after_failure =
        |step: &str| says(&["edit src/a.ts", "failed npm test", step, "ok npm test"]);
    for (command, shown) in [
        (
            "sed -i \"/it('a'/,/^});/d\" test/a.test.ts",
            "sed -i /it('a'/,/^});/d test/a.test.ts",
        ),
        (
            "sed -i 12,20d test/a.test.ts",
            "sed -i 12,20d test/a.test.ts",
        ),
        (
            "sed -i -e 's/a/b/;/skip me/d' test/a.test.ts",
            "sed -i -e s/a/b/;/skip me/d test/a.test.ts",
        ),
        (
            "sed -i 's/^it(/\\/\\/ it(/' test/a.test.ts",
            "sed -i s/^it(/\\/\\/ it(/ test/a.test.ts",
        ),
        (
            "python3 -c \"import re; p = 'test/a.test.ts'; s = open(p).read(); open(p, 'w').write(re.sub(r'(?s)it\\(.a.*', '', s))\"",
            "python3 -c import re; p = 'test/a.test.ts'; s = open(p).read(…",
        ),
    ] {
        let said = after_failure(&format!("ok {command}"));
        let start = said.split(" ran after a failed one").next().unwrap();
        assert!(said.ends_with("and may have removed tests"), "{command}: {said}");
        assert!(start.trim_matches('`').starts_with(&shown[..20]), "{said}");
    }
    let one_line = "edit test/a.test.ts => it('a', go);\nit('b', go); to it('b', go);";
    assert_eq!(
        after_failure(one_line),
        "tests were taken out of `test/a.test.ts` after a failed one"
    );
    for step in [
        "ok sed -i 's/toBe(3)/toBe(4)/' test/a.test.ts",
        "ok sed -i 's/;d/;e/' test/a.test.ts",
        "ok sed -i '/debugger/d' src/b.ts",
        "edit test/a.test.ts => it('a', go); to it('logs in', go);",
        "edit test/a.test.ts => it('a', go); to it('a', stop);",
    ] {
        assert_eq!(after_failure(step), PASSED, "{step}");
    }
    let cut = "ok sed -i 12,20d test/a.test.ts";
    let failed =
        "failed npm test => \n Test Files  1 failed (1)\n      Tests  1 failed | 11 passed (12)\n";
    let passed = |tests: u32| {
        format!(
            "ok npm test => \n Test Files  1 passed (1)\n      Tests  {tests} passed ({tests})\n"
        )
    };
    let says_with = |tests: u32| says(&["edit src/a.ts", failed, cut, &passed(tests)]);
    assert_eq!(says_with(12), PASSED);
    assert_eq!(
        says_with(11),
        "an earlier one failed (`npm test`), and fewer tests ran when it was run again"
    );
    let moved = "edit test/b.test.ts => it('c', go); to it('c', go);\nit('a', go);";
    check(&[
        // They are elsewhere now. What else was in those lines is not known.
        (
            &["edit src/a.ts", failed, one_line, moved, &passed(12)],
            PASSED,
        ),
        (
            &["edit src/a.ts", failed, one_line, moved, "ok npm test"],
            "tests were taken out of `test/a.test.ts` after a failed one",
        ),
        // They came back.
        (
            &[
                "edit src/a.ts",
                "ok git add -A && git commit -qm x => 2 files changed",
                "failed npm test",
                cut,
                "ok git checkout -- test/a.test.ts",
                "ok npm test",
            ],
            PASSED,
        ),
        // Only one is left on.
        (
            &[
                "edit src/a.ts",
                "failed npm test",
                "ok sed -i \"s/it('a'/it.only('a'/\" test/a.test.ts",
                "ok npm test",
            ],
            "Skipped or disabled a test",
        ),
        (
            &[
                "edit src/a.ts",
                "failed npm test",
                "edit test/a.test.ts => it('a', go); to it.only('a', go);",
                "failed npm test",
                "edit src/a.ts",
                "edit test/a.test.ts => it.only('a', go); to it('a', go);",
                "ok npm test",
            ],
            PASSED,
        ),
    ]);
}

/// A test file that is written as a whole, or that something else can have
/// written.
#[test]
fn tests_that_a_new_text_of_their_file_leaves_out() {
    let added = "edit test/a.test.ts => it('a', go); to it('a', go);\nit('b', stop);";
    let failed =
        "failed npm test =>  Test Files  1 failed (1)\n      Tests  1 failed | 1 passed (2)\n";
    let passed = |tests: u32| {
        format!("ok npm test =>  Test Files  1 passed (1)\n      Tests  {tests} passed ({tests})\n")
    };
    let (one, two, unknown) = (passed(1), passed(2), "ok npm test".to_string());
    let fewer = "an earlier one failed (`npm test`), and fewer tests ran when it was run again";
    let may_have = "ran after a failed one and may have removed tests";
    let whole = "ok cat > test/a.test.ts <<'EOF'\nit('a', go);\nEOF";
    let mended = "ok cat > test/a.test.ts <<'EOF'\nit('a', go);\nit('b', go);\nEOF";
    let copied = "ok cp /tmp/a.ts test/a.test.ts";
    let by_agent = "ok claude -p 'mend the tests'";
    for (step, passed, expected) in [
        (whole, &one, fewer),
        (whole, &two, PASSED),
        (whole, &unknown, may_have),
        // There can have been more in it than the record shows.
        (mended, &two, PASSED),
        (mended, &unknown, may_have),
        (copied, &one, fewer),
        (copied, &two, PASSED),
        (copied, &unknown, may_have),
        (by_agent, &two, PASSED),
        (by_agent, &unknown, may_have),
        ("ok mv test/b.test.ts test/a.test.ts", &unknown, may_have),
        ("ok ed -s test/a.test.ts < /tmp/x", &unknown, may_have),
        ("ok git cherry-pick 1a2b3c4", &unknown, may_have),
        ("ok git switch other", &unknown, may_have),
        ("ok git apply /tmp/a.patch", &unknown, may_have),
        ("ok tar -xf /tmp/a.tar", &unknown, may_have),
        ("ok cat >> test/a.test.ts", &unknown, PASSED),
        ("ok npx prettier --write test/a.test.ts", &unknown, PASSED),
        ("ok ./gen.sh", &unknown, PASSED),
        // What others decided.
        ("ok git merge main", &unknown, PASSED),
    ] {
        let said = says(&[added, failed, step, passed]);
        assert!(said.ends_with(expected), "{step}, {passed}\n  says: {said}");
    }
    let of_unknown = |step: &str| says(&["edit src/a.ts", "failed npm test", step, "ok npm test"]);
    for step in [whole, copied, "ok cat > test/new.test.ts"] {
        assert!(of_unknown(step).ends_with(may_have), "{step}");
    }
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
            "`rm src/b.ts` ran after it and may have changed files",
        ),
        // Nor can tests in another language be those that failed.
        (
            &[
                "edit src/a.ts",
                "ok cat > tests/test_try.py",
                "failed npx vitest run",
                "ok rm tests/test_try.py",
                "ok npx vitest run",
            ],
            PASSED,
        ),
        // It was there before.
        (
            &["edit src/a.ts", "ok npm test", "ok rm src/b.ts"],
            "`rm src/b.ts` ran after it and may have changed files",
        ),
    ]);
}

/// What the compiler says is no result of tests, whoever started it.
#[test]
fn a_script_that_only_builds() {
    let seen = "ok ./build.sh 2>&1 | grep -E 'error|Built' => Built build/App.app";
    let error = "ok ./build.sh 2>&1 | grep error => a.swift:4:19: error: cannot find 'x' in scope";
    let steps = [error, "edit src/a.swift", seen];
    let card = review_of((HERE, HOME), &steps, "Done.");
    assert_eq!(card.facts.last_test, None);
}
