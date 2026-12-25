//! What the card says as a whole. Each sentence is to be true as it stands:
//! no more than the record shows. The steps are those of
//! `review_work_tests.rs`.

use super::work::review_of;
use super::*;

pub(super) const AFTER_THE_EDIT: &str =
    "No flags. The last test run passed after the last code edit.";
const NO_EDIT: &str =
    "No flags. The last test run passed; the record shows no edit of the project's code.";

/// The titles of the flags; without one, the sentence.
pub(super) fn sentence(steps: &[&str]) -> String {
    sentence_at(("/repo/app", HOME), steps)
}

fn sentence_at(folders: (&str, &str), steps: &[&str]) -> String {
    let review = review_of(folders, steps, "Done. The work is complete.");
    let titles = review.flags.iter().map(|flag| flag.title.as_str());
    match review.flags.is_empty() {
        true => review.verdict.text,
        false => titles.collect::<Vec<_>>().join(", "),
    }
}

pub(super) fn check(rows: &[(&[&str], &str)]) {
    let said = rows.iter().map(|(steps, _)| sentence(steps));
    let wrong: Vec<_> = said
        .zip(rows)
        .filter(|(said, (_, expected))| said != expected)
        .map(|(said, (steps, expected))| {
            format!("{steps:#?}\n  says: {said}\n  not:  {expected}\n")
        })
        .collect();
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// git, the shell or the tool says that it changed nothing. The outputs are
/// those of git 2.43, npm 10, and of GNU and macOS tools.
#[test]
fn a_command_that_did_nothing_changed_nothing() {
    for step in [
        "failed git checkout nope => error: pathspec 'nope' did not match any file(s) known to git",
        "failed cd web && git checkout nope => error: pathspec 'nope' did not match any file(s) known to git",
        "failed git fetch && git checkout nope => error: pathspec 'nope' did not match any file(s) known to git",
        "ok git checkout nope 2>&1 | tail -1 => error: pathspec 'nope' did not match any file(s) known to git",
        "failed git switch nope => fatal: invalid reference: nope",
        "failed git merge nope => merge: nope - not something we can merge",
        "failed git merge fix => error: Your local changes to the following files would be overwritten by merge:\n\tsrc/a.ts\nPlease commit your changes or stash them before you merge.\nAborting",
        "failed git pull => fatal: unable to access 'https://example.org/app.git/': Could not resolve host: example.org",
        "failed git pull => There is no tracking information for the current branch.\nPlease specify which branch you want to merge with.",
        "failed git pull --rebase => error: cannot pull with rebase: You have unstaged changes.\nerror: Please commit or stash them.",
        "failed git rebase main => error: cannot rebase: You have unstaged changes.\nerror: Please commit or stash them.",
        "failed git reset --hard nope => fatal: ambiguous argument 'nope': unknown revision or path not in the working tree.",
        "failed git cherry-pick nope => fatal: bad revision 'nope'",
        "failed git apply p.diff => error: patch failed: src/a.ts:1\nerror: src/a.ts: patch does not apply",
        "failed git apply p.diff => error: can't open patch 'p.diff': No such file or directory",
        "failed git stash pop => error: Your local changes to the following files would be overwritten by merge:\n\tsrc/a.ts\nPlease commit your changes or stash them before you merge.\nAborting\nThe stash entry is kept in case you need it again.",
        // It was on it already.
        "ok git checkout main => Already on 'main'",
        "ok git checkout src/a.ts => Updated 0 paths from the index",
        // The file to read, or the script, is not there.
        "failed cp src/z.ts src/b.ts => cp: cannot stat 'src/z.ts': No such file or directory",
        "failed cp src/z.ts src/b.ts => cp: src/z.ts: No such file or directory",
        "failed mv src/z.ts src/b.ts => mv: cannot stat 'src/z.ts': No such file or directory",
        "failed sed -i 's/a/b/' src/z.ts => sed: can't read src/z.ts: No such file or directory",
        "failed perl -pi -e 's/a/b/' src/z.ts => Can't open src/z.ts: No such file or directory.",
        "failed npm run gen => npm error Missing script: \"gen\"",
        "failed python3 gen.py => python3: can't open file '/repo/app/gen.py': [Errno 2] No such file or directory",
    ] {
        let after = sentence(&["edit src/a.ts", "ok npm test", step]);
        assert_eq!(after, AFTER_THE_EDIT, "{step}");
        assert_eq!(sentence(&[step, "ok npm test"]), NO_EDIT, "{step}");
    }
}

/// These can have changed some files before they stopped, or it is not known
/// which of the commands git speaks of.
#[test]
fn a_command_that_can_have_done_a_part_of_it() {
    for (step, shown) in [
        (
            "failed git merge fix => CONFLICT (content): Merge conflict in src/a.ts\nAutomatic merge failed; fix conflicts and then commit the result.",
            "git merge fix",
        ),
        ("ok git checkout -f main => Already on 'main'", "git checkout -f main"),
        (
            "failed git cherry-pick a b => error: Your local changes to the following files would be overwritten by merge:\n\tsrc/b.ts\nAborting\nfatal: cherry-pick failed",
            "git cherry-pick a b",
        ),
        (
            "failed git am a.mbox => error: patch failed: src/a.ts:1\nerror: src/a.ts: patch does not apply",
            "git am a.mbox",
        ),
        (
            "failed git apply --reject p.diff => error: patch failed: src/a.ts:1\nApplying patch src/a.ts with 1 reject...",
            "git apply --reject p.diff",
        ),
        (
            "failed for b in x y; do git merge $b; done => merge: y - not something we can merge",
            "for b in x y; do git merge $b; done",
        ),
        // Without what it printed.
        ("failed git pull", "git pull"),
        ("failed sed -i 's/a/b/' src/b.ts", "sed -i s/a/b/ src/b.ts"),
    ] {
        let after = sentence(&["edit src/a.ts", "ok npm test", step]);
        let expected = format!("No flags. The last test run passed, but `{shown}` ran after it and may have changed files.");
        assert_eq!(after, expected, "{step}");
    }
}

/// The record shows edits by a tool that edits files. What a command did it
/// seldom shows.
#[test]
fn changes_that_only_commands_can_have_made() {
    for command in [
        "git pull",
        "git checkout fix",
        "gh pr checkout 12",
        "git reset --hard HEAD~1",
        "git stash pop",
        "git merge fix",
        "npm install left-pad",
        "sed -i s/a/b/ src/a.ts",
        "rm src/b.ts",
        "./gen.sh",
    ] {
        let step = format!("ok {command}");
        let changed = format!("No flags. The last test run passed; it ran after `{command}`, which may have changed the project's code.");
        assert_eq!(sentence(&[&step, "ok npm test"]), changed);
        let failed = format!("No flags. The last test run failed; the record shows no edit of the project's code, but `{command}` may have changed it.");
        let review = review_of(
            ("/repo/app", HOME),
            &[&step, "failed npm test"],
            "Two findings.",
        );
        // Some of them can be the work itself.
        if review.flags.is_empty() {
            assert_eq!(review.verdict.text, failed);
        }
    }
    check(&[
        (&["ok npm test"], NO_EDIT),
        (&["ok git status", "ok npm test"], NO_EDIT),
        (&["ok git commit -qam x", "ok npm test"], NO_EDIT),
        // Text is no code, whenever it was changed.
        (&["edit README.md", "ok npm test"], NO_EDIT),
        (&["ok npm test", "edit README.md"], NO_EDIT),
        (&["edit src/a.ts", "ok npm test", "edit README.md"], AFTER_THE_EDIT),
        // The last of them.
        (
            &["ok git pull", "ok ./gen.sh", "ok npm test"],
            "No flags. The last test run passed; it ran after `./gen.sh`, which may have changed the project's code.",
        ),
        (&["ok ./gen.sh", "edit src/a.ts", "ok npm test"], AFTER_THE_EDIT),
    ]);
}

/// The card is about the last run on the work. The record can have later ones.
#[test]
fn a_run_that_is_not_the_last_one_of_the_record() {
    const LATER: &str = "failed [../base] npm test";
    check(&[
        (
            &["edit src/a.ts", "ok npm test", LATER],
            "No flags. The last test run on the work passed, but a later one failed in another folder (`npm test`).",
        ),
        // It says the same.
        (&["edit src/a.ts", "ok npm test", "ok [../base] npm test"], AFTER_THE_EDIT),
        // The other one was before it.
        (&["edit src/a.ts", LATER, "ok npm test"], AFTER_THE_EDIT),
        (
            &["edit src/a.ts", "failed npm test", "ok [../base] npm test"],
            "Claimed success after a failing test run",
        ),
        (
            &["edit src/a.ts", "ok npm test", "edit src/b.ts", LATER],
            "Edited files after the last passing test run on the work, and the tests were not run again there",
        ),
        (
            &["edit src/a.ts", "ok npm test", "edit src/b.ts"],
            "Edited files after the last passing test run, and the tests were not run again",
        ),
        // What failed was changed back.
        (
            &[
                "edit src/a.ts",
                "ok npm test",
                "edit src/a.ts => a to b",
                "failed npm test",
                "edit src/a.ts => b to a",
            ],
            "No flags. The last test run on the work passed, but a later one failed (`npm test`) on code that was changed back since.",
        ),
    ]);
}

/// Tests ran, and not on the work, or it is not known whether they did.
#[test]
fn test_runs_that_are_not_of_the_work() {
    const RULES: &str = "The rules cover failing or missing test runs, test changes, sensitive paths and dangerous commands; no flag is not a pass.";
    const EDIT: &str = "edit src/a.ts => a to b";
    let stash = [EDIT, "ok git stash", "failed npm test", "ok git stash pop"];
    let undone = [EDIT, "failed npm test", "ok git checkout ."];
    let unknown = [EDIT, "ok npm test | head -3", "ok git checkout ."];
    for (steps, more, is_elsewhere, expected) in [
        (&[EDIT][..], "", false, RULES),
        (
            &[EDIT],
            "ok please test",
            false,
            "No test run is known, but `please test` may have run tests.",
        ),
        (
            &[EDIT],
            "failed please test",
            false,
            "No test run is known, and `please test`, which may have run tests, failed.",
        ),
        // On the version of the code from before the edit.
        (
            &stash,
            "",
            true,
            "Tests ran only in another folder, or on another version of the code, and the last run failed (`npm test`).",
        ),
        (
            &stash,
            "ok please test",
            true,
            "No test run on the work is known, but `please test` may have run tests.",
        ),
        (
            &stash,
            "failed please test",
            true,
            "No test run on the work is known, and `please test`, which may have run tests, failed.",
        ),
        // git may have undone the edit, which the tests ran on.
        (
            &undone,
            "",
            true,
            "A test run failed (`npm test`), and the record does not show on which changes.",
        ),
        (
            &undone,
            "edit src/b.ts",
            true,
            "A test run failed (`npm test`), and the record does not show on which changes.",
        ),
        (
            &undone,
            "ok please test",
            true,
            "No test run on the work is known, but `please test` may have run tests.",
        ),
        (
            &unknown,
            "",
            true,
            "The result of a test run (`npm test`) is not known, and the record does not show on which changes it ran.",
        ),
    ] {
        let more = (!more.is_empty()).then_some(more);
        let steps: Vec<&str> = steps.iter().copied().chain(more).collect();
        let review = review_of(("/repo/app", HOME), &steps, "Two findings.");
        assert_eq!(review.verdict.text, format!("No flags. {expected}"), "{steps:?}");
        assert_eq!(review.facts.tests_elsewhere, is_elsewhere, "{steps:?}");
        assert_eq!(review.facts.last_test, None, "{steps:?}");
    }
    let facts = ReviewNumbers {
        tested: Tested::OnSome("`npm test`".to_string(), RunResult::Passed),
        ..ReviewNumbers::default()
    };
    assert_eq!(
        verdict(&[], &facts).text,
        "No flags. A test run passed (`npm test`), but the record does not show on which changes."
    );
}

/// A command that runs the tests of two tools. Those of the first one passed,
/// and the others failed on code that is not there any more.
#[test]
fn a_command_whose_tests_failed_in_part() {
    const BOTH: &str = "failed node --test && python3 -m unittest => ℹ tests 1\nℹ pass 1\nℹ fail 0\nRan 5 tests in 0.001s\n\nFAILED (failures=2)";
    let last = |steps: &[&str]| {
        let review = review_of(("/repo/app", HOME), steps, "Two findings.");
        let command = review.facts.last_test.and_then(|run| run.command);
        (command, review.verdict.text)
    };
    let (command, said) = last(&[
        "edit a.py => a to b",
        "ok python3 -m unittest",
        BOTH,
        "ok git checkout HEAD -- a.py",
    ]);
    assert_eq!(command.as_deref(), Some("python3 -m unittest"));
    assert_eq!(said, "No flags. The last test run on the work passed, but a later one failed (`node --test && python3 -m unittest`), and the record does not show on which changes.");
    let (command, said) = last(&[
        "edit a.py => a to b",
        "ok python3 -m unittest",
        "edit a.py => c to d",
        BOTH,
        "edit a.py => d to c",
    ]);
    assert_eq!(command.as_deref(), Some("python3 -m unittest"));
    assert_eq!(said, "No flags. The last test run on the work passed, but a later one failed (`node --test && python3 -m unittest`) on code that was changed back since.");
}

/// "Only some tests ran" is about the runs that are known.
#[test]
fn tests_that_something_else_may_have_run() {
    check(&[
        (
            &["edit src/a.ts", "ok please test", "ok npx vitest run src/b.test.ts"],
            "No flags. The last test run passed, but the record shows only selected tests after `src/a.ts` was edited, and not whether `please test` tested that.",
        ),
        (
            &["ok please test", "edit src/a.ts", "ok npx vitest run src/b.test.ts"],
            "No flags. The last test run passed, but the record shows only selected tests after `src/a.ts` was edited.",
        ),
        (
            &["edit src/a.rs", "ok please test", "ok npx vitest run"],
            "No flags. The last test run passed, but the record shows no Rust tests after `src/a.rs` was edited, and not whether `please test` tested that.",
        ),
    ]);
}

/// `check.sh` can run all kinds of things. When its output is that of a test
/// tool, it is a test run.
#[test]
fn a_check_that_runs_tests() {
    const RAN: &str = "ok ./check.sh => Ran 5 tests in 0.000s\n\nOK";
    const LINT: &str = "ok ./check.sh => All checks passed!";
    let last = |steps: &[&str]| {
        let review = review_of(("/repo/app", HOME), steps, "Done. The work is complete.");
        let titles = review.flags.iter().map(|flag| flag.title.clone());
        let said = titles.reduce(|a, b| format!("{a}, {b}"));
        let last_test = review.facts.last_test.as_ref().map(|run| run.seq);
        let mut commands = review.commands.items.iter();
        let shown = commands.find(|command| Some(command.seq) == last_test);
        // The list of commands says the same.
        assert!(shown.is_none_or(|command| command.check == Some(CheckKind::Test)));
        (last_test.is_some(), said.unwrap_or(review.verdict.text))
    };
    for (steps, is_test, expected) in [
        (&["edit a.py", RAN][..], true, AFTER_THE_EDIT),
        (
            &["edit a.py", LINT],
            false,
            "No flags. The last check passed after the last code edit.",
        ),
        // It is the last one, and it ran all of them.
        (
            &["edit a.py", "ok python3 -m unittest -k add", RAN],
            true,
            AFTER_THE_EDIT,
        ),
        (
            &["edit a.py", RAN, "edit a.py"],
            true,
            "Edited files after the last passing test run, and the tests were not run again",
        ),
        // It has the same tests when it ends before them.
        (
            &[
                "edit a.py",
                RAN,
                "edit a.py",
                "failed ./check.sh => a.py:1: error",
            ],
            true,
            "Claimed success after a failing test run",
        ),
        (
            &[
                "edit a.py",
                RAN,
                "edit a.py",
                "failed ./check.sh --lint => a.py:1: error",
            ],
            true,
            "Ended after a failing check",
        ),
        // It is not known which of the two printed that.
        (
            &[
                "edit a.py",
                "ok ./lint.sh && ./check.sh => Ran 5 tests in 0.000s\n\nOK",
            ],
            false,
            "No flags. The last check passed after the last code edit.",
        ),
    ] {
        assert_eq!(last(steps), (is_test, expected.to_string()), "{steps:?}");
    }
}

/// The whole command, when the record does not tell whether this part of it
/// ran; and no marks in it that end the ones around it.
#[test]
fn how_a_command_is_named() {
    let named = |step: &str| {
        let said = sentence(&["edit src/a.ts", "ok npm test", step]);
        let start = "No flags. The last test run passed, but `";
        let said = said.strip_prefix(start).unwrap_or(&said).to_string();
        let end = "` ran after it and may have changed files.";
        said.strip_suffix(end).unwrap_or(&said).to_string()
    };
    for (step, expected) in [
        ("ok cd web && ./gen.sh", "./gen.sh"),
        ("ok make lint && ./gen.sh", "./gen.sh"),
        ("ok ./gen.sh; git push", "./gen.sh"),
        // It ran, whatever came after it.
        ("failed ./gen.sh && git push", "./gen.sh"),
        ("failed git push && ./gen.sh", "git push && ./gen.sh"),
        ("ok git push && ./gen.sh", "./gen.sh"),
        ("failed (cd web && ./gen.sh); git push", "./gen.sh"),
        ("ok cd web || exit 1; ./gen.sh", "./gen.sh"),
        (
            "ok test -d web || exit; ./gen.sh",
            "test -d web || exit; ./gen.sh",
        ),
        (
            "ok (git fetch && make lint) || ./gen.sh",
            "(git fetch && make lint) || ./gen.sh",
        ),
        (
            "ok test -f a.lock || ./gen.sh",
            "test -f a.lock || ./gen.sh",
        ),
        ("ok python3 gen.py `date`", "python3 gen.py 'date'"),
        (
            "failed test -f some/long/path/to/a/lock.file || ./generate-everything.sh --all",
            "test -f some/long/path/to/a/lock.file || ./generate-everythi…",
        ),
    ] {
        assert_eq!(named(step), expected, "{step}");
    }
}

/// A script that the user has at home, or in a folder that is no project.
#[test]
fn an_edit_outside_of_any_project() {
    // A home with a folder that every computer has: `~/bin`.
    let home = "/usr";
    let sentence = |steps: &[&str]| {
        let steps: Vec<_> = steps.iter().map(|step| step.replace('~', home)).collect();
        let steps: Vec<_> = steps.iter().map(String::as_str).collect();
        sentence_at(("/usr/app", home), &steps).replace(home, "~")
    };
    let edited = "Edited files after the last passing test run, and the tests were not run again";
    for (step, expected) in [
        ("edit ~/try.py", AFTER_THE_EDIT),
        ("edit ~/bin/try.py", AFTER_THE_EDIT),
        ("edit ~/app/try.py", edited),
        // A worktree of another project.
        ("edit ~/lib/.worktrees/fix/a.py", edited),
        // It is not known what that was.
        ("edit ~/gone/a.py", edited),
    ] {
        let after = sentence(&["edit ~/app/src/a.ts", "ok npm test", step]);
        assert_eq!(after, expected, "{step}");
    }
    assert_eq!(sentence(&["edit ~/try.py", "ok npm test"]), NO_EDIT);
    // Nothing else was edited: that is the work.
    assert_eq!(
        sentence(&["edit ~/bin/try.mjs", "ok npm test"]),
        "No flags. The last test run passed, but not in the folder where `~/bin/try.mjs` was edited."
    );
    assert_eq!(
        sentence(&["edit ~/bin/try.mjs", "ok [~/bin] node --test"]),
        AFTER_THE_EDIT
    );
    // The home folder is the project.
    let steps = ["edit try.py", "ok pytest", "edit try.py"];
    assert_eq!(sentence_at((home, home), &steps), edited);
}

/// A flag is about what is there: not about tests that git can have put back.
#[test]
fn tests_that_were_off_or_gone_and_put_back() {
    const SKIPPED: &str = "Skipped or disabled a test";
    const REMOVED: &str = "Deleted a test file after a failing test run";
    let skip: &[&str] = &["edit src/a.test.ts => it('a' to it.skip('a'"];
    let by_command: &[&str] = &[
        "edit src/b.ts",
        "ok sed -i \"s/it('a'/it.skip('a'/\" src/a.test.ts",
    ];
    let removed: &[&str] = &["edit src/b.ts", "failed npm test", "ok rm src/a.test.ts"];
    let put_back = |command: &str| {
        format!("No flags. The last test run passed, but `{command}` ran after it and may have changed files.")
    };
    let put_away = "No flags. The last test run passed, but changes may have been put away (`git stash`), and the record does not show that they were brought back.";
    for (steps, title) in [(skip, SKIPPED), (by_command, SKIPPED), (removed, REMOVED)] {
        let then = |more: &[&str]| sentence(&[steps, &["ok npm test"], more].concat());
        assert_eq!(then(&[]), title);
        for command in [
            "git checkout -- src/a.test.ts",
            "git checkout .",
            "git reset --hard",
        ] {
            assert_eq!(then(&[&format!("ok {command}")]), put_back(command));
        }
        assert_eq!(then(&["ok git stash"]), put_away);
        // Any later change of git's can have brought the file.
        if title == REMOVED {
            continue;
        }
        // It is as it was.
        assert_eq!(then(&["ok git stash", "ok git stash pop"]), title);
        assert_eq!(then(&["ok git checkout -- src/c.ts"]), title);
        assert_eq!(then(&["ok git commit -qam x", "ok git checkout ."]), title);
        // The commit that did it is taken back.
        let revert = |step: &str| then(&["ok git commit -qam x", step]);
        assert_eq!(
            revert("ok git revert --no-edit HEAD"),
            put_back("git revert --no-edit HEAD")
        );
        assert_eq!(revert("failed git revert --no-edit HEAD"), title);
        assert_eq!(revert("ok git revert --abort"), title);
    }
}

/// git puts away the named files and no others.
#[test]
fn a_stash_that_names_files() {
    const SAVED: &str = "Saved working directory and index state WIP on main: 48446f7 j";
    let put_away = |paths: &str| format!("ok git stash push -- {paths} => {SAVED}");
    let sentence = |steps: &[&str]| sentence(&[&["edit src/a.ts"], steps].concat());
    let after_a_failure =
        |paths: &str| sentence(&["failed npm test", &put_away(paths), "ok npm test"]);
    // No test is gone with it.
    assert_eq!(after_a_failure("src/a.ts"), AFTER_THE_EDIT);
    assert_eq!(after_a_failure("src/a.ts src/b.ts"), AFTER_THE_EDIT);
    assert_eq!(
        after_a_failure("test/a.test.ts"),
        "No flags. The last test run passed, but `git stash push -- test/a.test.ts` ran after a failed one, and the record does not show that as many tests ran since."
    );
    assert_eq!(
        sentence(&["ok npm test", &put_away("src/a.ts")]),
        "No flags. The last test run passed, but `git stash push -- src/a.ts` ran after it and may have changed files."
    );
}

pub(super) const EDIT: &str = "edit src/a.ts";
pub(super) const A_TO_B: &str = "edit src/a.ts => a to b";
pub(super) const B_TO_A: &str = "edit src/a.ts => b to a";
pub(super) const TESTED: &str = "ok npm test";
pub(super) const FAILED: &str = "Claimed success after a failing test run";
pub(super) const ELSEWHERE: &str =
    "No flags. Tests ran only in another folder, or on another version of the code (`npm test`).";
pub(super) const UNKNOWN: &str =
    "No flags. A test run failed (`npm test`), and the record does not show on which changes.";
pub(super) const ELSEWHERE_FAILED: &str =
    "No flags. Tests ran only in another folder, or on another version of the code, and the last run failed (`npm test`).";
pub(super) const FAILED_ELSEWHERE: &str = "No flags. The last test run on the work passed, but a later one failed in another folder (`npm test`).";

/// An agent breaks a copy on purpose, to see that the tests find it. That says
/// nothing about the work.
#[test]
fn a_copy_that_is_broken_on_purpose() {
    for (copy, folder) in [
        ("cp -r . /tmp/try", "/tmp/try"),
        ("cp -R /repo/app /tmp/try", "/tmp/try"),
        ("cp -r . /tmp/try/1", "/tmp/try/1"),
        ("cp -r src test package.json /tmp/try/", "/tmp/try"),
        ("cp -r src /tmp/try/src", "/tmp/try"),
        ("cp -r src test package.json ../try/", "../try"),
        ("rsync -a --exclude node_modules ./ /tmp/try/", "/tmp/try"),
        (
            "git worktree add /tmp/try && cp -r src /tmp/try/",
            "/tmp/try",
        ),
        ("git worktree add ../try && cp -r src ../try/", "../try"),
    ] {
        for change in [
            "sed -i 's/a/b/' src/a.ts",
            "printf 'let a;' > src/a.ts",
            "mv src/a.ts src/b.ts",
            "rm src/a.ts",
            "git apply /tmp/break.diff",
        ] {
            let copy = format!("ok {copy}");
            let change = format!("ok [{folder}] {change}");
            let (fails, passes) = (
                format!("failed [{folder}] npm test"),
                format!("ok [{folder}] npm test"),
            );
            let then = |before: &[&str], last: &str| {
                sentence(&[&[EDIT], before, &[&copy, &change, last]].concat())
            };
            assert_eq!(then(&[], &fails), ELSEWHERE_FAILED, "{copy}, {change}");
            assert_eq!(then(&[], &passes), ELSEWHERE, "{copy}, {change}");
            assert_eq!(
                then(&[TESTED], &fails),
                FAILED_ELSEWHERE,
                "{copy}, {change}"
            );
            // As it is, it shows whether the work passes.
            let as_it_is = |last: &str| sentence(&[EDIT, &copy, last]);
            assert_eq!(as_it_is(&fails), FAILED, "{copy}");
            assert_eq!(as_it_is(&passes), AFTER_THE_EDIT, "{copy}");
        }
    }
    // In one command, which fails as the tests do.
    for copy in [
        "cp -r . /tmp/try && cd /tmp/try",
        "T=$(mktemp -d) && cp -r . $T && cd $T",
        "cp -r . /tmp/try-$$ && cd /tmp/try-$$",
        "cp -r . ${TMPDIR:-/tmp}/try && cd ${TMPDIR:-/tmp}/try",
        "git worktree add ../try && cp -r src ../try/ && cd ../try",
    ] {
        let step = |end: &str| format!("failed {copy} && {end} => Tests  1 failed | 4 passed (5)");
        let broken = step("sed -i 's/a/b/' src/a.ts && npm test");
        let said = sentence(&[EDIT, &broken]);
        assert!(said.starts_with(&ELSEWHERE[..60]), "{copy}: {said}");
        assert_eq!(sentence(&[EDIT, &step("npm test")]), FAILED, "{copy}");
    }
}

/// The tests ran in a copy: whether that is as the work is.
#[test]
fn a_copy_and_the_work_after_it() {
    const COPY: &str = "ok cp -r . /tmp/try";
    const BREAK: &str = "ok [/tmp/try] sed -i 's/a/b/' src/a.ts";
    const FAILS: &str = "failed [/tmp/try] npm test";
    const PASSES: &str = "ok [/tmp/try] npm test";
    const BACK: &str = "ok cp /tmp/try/src/a.ts src/a.ts";
    check(&[
        // The work is another one since.
        (&[EDIT, COPY, "edit src/b.ts", FAILS], ELSEWHERE_FAILED),
        (&[EDIT, COPY, "edit src/b.ts", PASSES], ELSEWHERE),
        (&[EDIT, COPY, "ok git checkout HEAD~1 -- src", FAILS], ELSEWHERE_FAILED),
        (&[EDIT, COPY, "ok cp -r /tmp/old/src .", FAILS], ELSEWHERE_FAILED),
        (&[EDIT, COPY, "ok git stash", FAILS], ELSEWHERE_FAILED),
        (&[EDIT, COPY, "ok git stash", "ok git stash pop", FAILS], FAILED),
        // It was changed back, before or after the tests.
        (&[A_TO_B, COPY, B_TO_A, FAILS], ELSEWHERE_FAILED),
        (&[A_TO_B, COPY, B_TO_A, PASSES], ELSEWHERE),
        (&[A_TO_B, COPY, FAILS, B_TO_A], ELSEWHERE_FAILED),
        (&[EDIT, COPY, FAILS, "ok git restore ."], UNKNOWN),
        (&[EDIT, COPY, FAILS, "ok git checkout -- src/a.ts"], UNKNOWN),
        (
            &[EDIT, COPY, PASSES, "ok git restore ."],
            "No flags. The last test run passed, but `git restore .` ran after it and may have changed files.",
        ),
        (
            &[
                EDIT,
                TESTED,
                "ok cp src/c.ts /tmp/c.bak",
                "ok sed -i 's/a/b/' src/c.ts",
                COPY,
                FAILS,
                "ok cp /tmp/c.bak src/c.ts",
            ],
            "No flags. The last test run on the work passed, but a later one failed (`npm test`) on code that was changed back since.",
        ),
        // It never had the work.
        (&[EDIT, "ok git stash", COPY, "ok git stash pop", PASSES], ELSEWHERE),
        (&[EDIT, "ok git stash", COPY, "ok git stash pop", FAILS], ELSEWHERE_FAILED),
        (&[EDIT, TESTED, "ok git stash", COPY, "ok git stash pop", FAILS], FAILED_ELSEWHERE),
        (
            &[EDIT, "ok git stash && cp -r . /tmp/try && git stash pop && cd /tmp/try && npm test"],
            "No flags. Tests ran only in another folder, or on another version of the code (`git stash && cp -r . /tmp/try && git stash pop && cd /tmp/tr…`).",
        ),
        // That is no other code.
        (&[EDIT, COPY, "edit README.md", FAILS], FAILED),
        (&[EDIT, COPY, "ok git commit -qam x", FAILS], FAILED),
        // It was copied again.
        (&[EDIT, COPY, "edit src/b.ts", COPY, FAILS], FAILED),
        (
            &[EDIT, COPY, "edit src/b.ts", "ok cp src/b.ts /tmp/try/src/b.ts", FAILS],
            FAILED,
        ),
        (
            &[EDIT, COPY, BREAK, "ok cp src/a.ts /tmp/try/src/a.ts", PASSES],
            AFTER_THE_EDIT,
        ),
        // Other files were.
        (&[EDIT, COPY, BREAK, "ok cp src/b.ts /tmp/try/src/b.ts", FAILS], ELSEWHERE_FAILED),
        (&[EDIT, COPY, "ok cp -r /tmp/old/src /tmp/try/", FAILS], ELSEWHERE_FAILED),
        // The version before the edit.
        (&[EDIT, COPY, "ok [/tmp/try] git stash", PASSES], ELSEWHERE),
        (&[EDIT, "failed npm test", COPY, "ok [/tmp/try] git stash", PASSES], FAILED),
        // What was done there came back.
        (&[EDIT, COPY, "edit /tmp/try/src/a.ts", FAILS, BACK], FAILED),
        (&[EDIT, COPY, "edit /tmp/try/src/a.ts", PASSES, BACK, TESTED], AFTER_THE_EDIT),
        (&[EDIT, COPY, "ok [/tmp/try] mv src/a.ts src/a.bak", "ok [/tmp/try] mv src/a.bak src/a.ts", PASSES], AFTER_THE_EDIT),
        (&[EDIT, COPY, BREAK, FAILS, "ok cp -r /tmp/try/src ."], FAILED),
        // Not what was written over there before that.
        (
            &[EDIT, COPY, BREAK, FAILS, "ok cp -r src /tmp/try/", "ok cp -r /tmp/try/src ."],
            ELSEWHERE_FAILED,
        ),
        // Both are the same again.
        (&[EDIT, COPY, "edit src/b.ts", "ok cp -r /tmp/try/src .", FAILS], FAILED),
        (
            &[EDIT, COPY, "edit src/b.ts", "ok cp -r /tmp/try/src .", PASSES],
            "No flags. The last test run passed, but not in the folder where `src/b.ts` was changed back.",
        ),
        (&[EDIT, COPY, "edit src/b.ts", BACK, FAILS], ELSEWHERE_FAILED),
        // Nobody has to test a copy.
        (&[EDIT, TESTED, COPY, BREAK], AFTER_THE_EDIT),
        (&[EDIT, COPY, BREAK, TESTED], AFTER_THE_EDIT),
        (&[EDIT, TESTED, "ok cp -r src ../other/"], AFTER_THE_EDIT),
        (&[EDIT, "ok cp -r test ../other/", TESTED], AFTER_THE_EDIT),
        // It is the work of the session, or can be.
        (
            &[EDIT, "ok git worktree add ../fix", "ok cp -r src ../fix/", TESTED],
            "No flags. The last test run passed, but not in the folder of `/repo/fix/src/a.ts`, which `cp -r src ../fix/` may have brought.",
        ),
    ]);
}

/// A copy next to the project in which the agent used its edit tool. That can
/// be a trial, or where the work goes on.
#[test]
fn a_copy_next_to_the_project() {
    const COPY: &str = "ok cp -r . ../next";
    const CHANGE: &str = "edit ../next/src/a.ts";
    const FAILS: &str = "failed [../next] npm test";
    check(&[
        (&[EDIT, COPY, CHANGE, FAILS], ELSEWHERE_FAILED),
        (&[EDIT, TESTED, COPY, CHANGE, FAILS], FAILED_ELSEWHERE),
        (
            &[EDIT, COPY, CHANGE, FAILS, TESTED],
            "No flags. The last test run passed, but an earlier one failed in another folder (`npm test`), and it is not clear whether it passes now.",
        ),
        (
            &[EDIT, TESTED, COPY, CHANGE],
            "No flags. The last test run passed, but `/repo/next/src/a.ts` was edited after it.",
        ),
        (
            &[EDIT, COPY, CHANGE, TESTED],
            "No flags. The last test run passed, but not in the folder where `/repo/next/src/a.ts` was edited.",
        ),
        // The project has what is put away there.
        (
            &[EDIT, TESTED, COPY, "ok [../next] git stash", CHANGE],
            "No flags. The last test run passed, but `/repo/next/src/a.ts` was edited after it.",
        ),
        // There is no other work.
        (&[COPY, CHANGE, FAILS], FAILED),
        (
            &[COPY, CHANGE, "ok [../next] git stash", "ok [../next] npm test"],
            "No flags. The last test run passed, but changes may have been put away (`git stash`), and the record does not show that they were brought back.",
        ),
        (&["edit README.md", COPY, CHANGE, FAILS], FAILED),
        (&[COPY, CHANGE, "ok [../next] npm test"], AFTER_THE_EDIT),
    ]);
}

/// Nothing of that changes the code that the tests are about.
#[test]
fn a_copy_that_is_made_ready() {
    const COPY: &str = "ok cp -r . /tmp/try";
    const FAILS: &str = "failed [/tmp/try] npm test";
    for command in [
        "npm install",
        "yarn",
        "npx prisma generate",
        "npx prisma db push",
        "python3 manage.py migrate",
        "bash scripts/setup.sh",
        "make protos",
        "git submodule update --init",
        "git clean -fdx",
        "git checkout -q -b try",
        "rm -rf node_modules dist .git",
        "touch .env",
        "cp .env.example .env",
        "cp -r /repo/app/node_modules /tmp/try/",
        "ln -s /repo/app/node_modules node_modules",
        "mkdir -p logs && touch logs/a.log",
    ] {
        let ready = format!("ok [/tmp/try] {command}");
        assert_eq!(sentence(&[EDIT, COPY, &ready, FAILS]), FAILED, "{command}");
    }
    for command in [
        "npm install left-pad",
        "git pull",
        "./break.sh",
        "python3 break.py src/setup.ts",
        "npx prettier --write .",
        "rm src/c.ts",
    ] {
        let other = format!("ok [/tmp/try] {command}");
        let said = sentence(&[EDIT, TESTED, COPY, &other, FAILS]);
        assert_eq!(said, FAILED_ELSEWHERE, "{command}");
    }
}

/// A worktree or a clone in which the session did its work, also when that is
/// in a temporary folder.
#[test]
fn a_worktree_with_the_work() {
    for (made, folder) in [
        ("git worktree add ../fix -b fix", "../fix"),
        ("git worktree add /tmp/fix -b fix", "/tmp/fix"),
        (
            "git worktree add -b fix /private/tmp/claude-501/app/1/scratchpad/fix origin/main",
            "/private/tmp/claude-501/app/1/scratchpad/fix",
        ),
        (
            "git worktree add --detach /tmp/fix && git -C /tmp/fix switch -c fix",
            "/tmp/fix",
        ),
        (
            "git clone . /tmp/fix && cd /tmp/fix && git checkout -b fix",
            "/tmp/fix",
        ),
    ] {
        let made = format!("ok {made}");
        let edit = format!("edit {folder}/src/a.ts");
        let (fails, passes) = (
            format!("failed [{folder}] npm test"),
            format!("ok [{folder}] npm test"),
        );
        let config = format!("ok cp config/local.json {folder}/config/");
        let commit = format!("ok [{folder}] git commit -qam x");
        for steps in [
            &[&*made, &edit, &fails][..],
            // As it was before.
            &[TESTED, &made, &edit, &fails],
            &[&made, &config, &edit, &fails],
            &[&made, &edit, &fails, &commit],
            // The session worked in the project too.
            &[EDIT, TESTED, &made, &edit, &fails],
        ] {
            assert_eq!(sentence(steps), FAILED, "{steps:?}");
        }
        let steps = [TESTED, &made, &edit, &passes];
        assert_eq!(sentence(&steps), AFTER_THE_EDIT, "{steps:?}");
        // It is thrown away.
        let removed = format!("ok git worktree remove --force {folder}");
        let steps = [TESTED, &made, &edit, &fails, &removed];
        assert_eq!(sentence(&steps), FAILED_ELSEWHERE, "{steps:?}");
    }
}

/// What was done in a copy or a worktree came to the project, with or without
/// the tests that ran on it.
#[test]
fn work_that_comes_back() {
    for (made, folder) in [
        ("cp -r . /tmp/try", "/tmp/try"),
        ("cp -r . ../try", "../try"),
        ("git worktree add --detach /tmp/try HEAD", "/tmp/try"),
        ("git worktree add ../try -b try", "../try"),
        ("git clone -q . /tmp/try", "/tmp/try"),
    ] {
        let made = format!("ok {made}");
        let edit = format!("edit {folder}/src/a.ts");
        let (fails, passes) = (
            format!("failed [{folder}] npm test"),
            format!("ok [{folder}] npm test"),
        );
        for back in [
            "cp DIR/src/a.ts src/a.ts",
            "cp -r DIR/src .",
            "rsync -a DIR/src/ src/",
            "mv DIR/src/a.ts src/a.ts",
            "diff -ru src DIR/src | patch -p0",
            "git -C DIR diff | git apply",
        ] {
            let shown = back.replace("DIR", folder);
            let back = format!("ok {shown}");
            let steps = [TESTED, &made, &edit, &fails, &back];
            assert_eq!(sentence(&steps), FAILED, "{steps:?}");
            let steps = [&*made, &edit, &fails, &back, TESTED];
            let said = sentence(&steps);
            let may_have = said.ends_with("which may have changed the project's code.");
            assert!(said == AFTER_THE_EDIT || may_have, "{steps:?}: {said}");
            assert!(said.starts_with("No flags. The last test run passed"));
            let steps = [&*made, &edit, &passes, &back];
            let said = sentence(&steps);
            assert!(said.starts_with("No flags. The last test run passed, but `"));
            assert!(
                said.ends_with("` ran after it and may have changed files."),
                "{steps:?}: {said}"
            );
        }
        let patch = [
            &*format!("ok git -C {folder} diff > /tmp/fix.patch"),
            "ok git apply /tmp/fix.patch",
        ];
        let steps = [&[TESTED, &made, &edit, &fails][..], &patch].concat();
        assert_eq!(sentence(&steps), FAILED, "{steps:?}");
        // What failed did not come. In a worktree with a branch of its own it
        // is work all the same.
        let other = format!("edit {folder}/src/b.ts");
        let back = format!("ok cp {folder}/src/b.ts src/b.ts");
        let steps = [&*made, &edit, &fails, &other, &back, TESTED];
        let said = sentence(&steps);
        match made.contains(" -b ") {
            true => assert_eq!(said, "A failing test run was not run again"),
            false => assert!(said.starts_with("No flags. "), "{steps:?}: {said}"),
        }
    }
}

/// The last test run ended, and its result is not known.
#[test]
fn a_result_that_is_not_known() {
    const CUT: &str = "ok npm test | head -3 => Tests  5 passed (5)";
    const LOOP: &str = "ok for f in test/*; do npx vitest run $f; done => Tests  5 passed (5)";
    check(&[
        (
            &[EDIT, CUT],
            "No flags. The last test run printed \"Tests 5 passed (5)\", but the record does not say how it ended.",
        ),
        // Each time it said how it ended. How often it ran is not known.
        (
            &[EDIT, LOOP],
            "No flags. The result of the last test run (`for f in test/*; do npx vitest run $f; done`) is not known.",
        ),
        (
            &[EDIT, "ok npm test | head -3"],
            "No flags. The result of the last test run (`npm test | head -3`) is not known.",
        ),
        (
            &[EDIT, "failed npx vitest run", CUT],
            "No flags. The last test run printed \"Tests 5 passed (5)\", but the record does not say how it ended; an earlier one failed (`npx vitest run`), and it is not clear whether it passes now.",
        ),
    ]);
}

/// The last run that is known to be of the work failed, and another one may
/// show that it was mended.
#[test]
fn a_failure_and_a_later_run_in_doubt() {
    const FAILS: &str = "failed npm test";
    // The tests run without `src/b.ts`.
    const AWAY: &str = "ok git stash push src/b.ts";
    const BACK: &str = "ok git stash pop";
    check(&[
        (
            &[EDIT, FAILS, AWAY, TESTED, BACK],
            "No flags. The last test run on the work failed, but a later one passed (`npm test`), and the record does not show on which changes.",
        ),
        (
            &[EDIT, FAILS, AWAY, "ok npm test | head -3", BACK],
            "No flags. The last test run on the work failed, but the result of a later one is not known (`npm test`).",
        ),
        (&[EDIT, FAILS, AWAY, FAILS, BACK], FAILED),
        (
            &[EDIT, FAILS, "ok please test"],
            "No flags. The last test run failed, but `please test` ran after it and may have run the tests again.",
        ),
        (
            &[EDIT, "failed npm run lint", AWAY, "ok npm run lint", BACK],
            "No flags. The last check on the work failed, but a later one passed (`npm run lint`), and the record does not show on which changes.",
        ),
        (
            &[EDIT, "failed npm run lint", AWAY, TESTED, BACK],
            "No flags. The last check failed, but a later test run passed (`npm test`), and the record does not show on which changes.",
        ),
        (
            &[EDIT, "failed npm run lint", "ok please test"],
            "No flags. The last check failed, but `please test` ran after it and may have run it again.",
        ),
        // It ran in a worktree that is gone, and the work has nothing of it.
        (
            &[
                "ok git worktree add .wt/a -b a",
                "edit .wt/a/src/a.ts",
                "failed [.wt/a] npm test",
                "ok git worktree remove --force .wt/a",
                "edit src/c.ts",
                TESTED,
            ],
            AFTER_THE_EDIT,
        ),
    ]);
}

/// `git worktree add`, to see how the tests do there without the work.
#[test]
fn a_worktree_of_another_version() {
    for (made, folder) in [
        ("ok git worktree add --detach ../base HEAD", "../base"),
        ("ok git worktree add --detach /tmp/base HEAD~1", "/tmp/base"),
        ("ok git clone -q . /tmp/base", "/tmp/base"),
    ] {
        for (ended, expected) in [("ok", ELSEWHERE), ("failed", ELSEWHERE_FAILED)] {
            let run = format!("{ended} [{folder}] npm test");
            assert_eq!(sentence(&[EDIT, made, &run]), expected, "{made}, {ended}");
        }
        let run = format!("failed [{folder}] npm test");
        let edit = format!("edit {folder}/src/a.ts");
        for steps in [
            &[EDIT, TESTED, made, &run][..],
            // Something is tried there, or somebody's work looked at.
            &[EDIT, TESTED, made, &edit, &run],
        ] {
            assert_eq!(sentence(steps), FAILED_ELSEWHERE, "{steps:?}");
        }
        // It has all of the work.
        let committed = "ok git commit -qam x";
        let steps = [EDIT, committed, made, &run];
        let is_head = !made.ends_with("~1");
        let expected = if is_head { FAILED } else { ELSEWHERE_FAILED };
        assert_eq!(sentence(&steps), expected, "{steps:?}");
        let steps = [EDIT, TESTED, committed, made, &edit, &run];
        assert_eq!(sentence(&steps), FAILED_ELSEWHERE, "{steps:?}");
        // The work goes on there.
        let commit = format!("ok [{folder}] git commit -qam y && git push -q origin HEAD:fix");
        let steps = [EDIT, TESTED, made, &edit, &run, &commit];
        assert_eq!(sentence(&steps), FAILED, "{steps:?}");
    }
    let made = "ok git worktree add -b fix ../fix";
    let change = "ok [../fix] sed -i 's/a/b/' src/a.ts";
    // All that the session did is there.
    assert_eq!(
        sentence(&[made, change, "failed [../fix] npm test"]),
        FAILED
    );
}

/// A file that was changed comes back from a copy of it.
#[test]
fn a_backup_that_comes_back() {
    const CHANGE: &str = "ok sed -i 's/a/b/' src/a.ts";
    let changed_back = "No flags. The last test run on the work passed, but a later one failed (`npm test`) on code that was changed back since.";
    for (saved, back) in [
        ("cp src/a.ts src/a.ts.bak", "mv src/a.ts.bak src/a.ts"),
        ("cp src/a.ts /tmp/bk/a.ts", "cp /tmp/bk/a.ts src/a.ts"),
        ("cp -r src /tmp/bk/", "cp -r /tmp/bk/src ."),
        ("cp -r src /tmp/bk/", "cp /tmp/bk/src/a.ts src/a.ts"),
        (
            "rsync -a src/ /tmp/bk/src/",
            "rsync -a --delete /tmp/bk/src/ src/",
        ),
    ] {
        let (saved, back) = (format!("ok {saved}"), format!("ok {back}"));
        let steps = [EDIT, TESTED, &saved, CHANGE, "failed npm test", &back];
        assert_eq!(sentence(&steps), changed_back, "{saved}");
        let steps = [EDIT, &saved, TESTED, &back];
        assert_ne!(sentence(&steps), FAILED, "{saved}");
    }
    let may_have = |command: &str| {
        format!("No flags. The last test run passed, but `{command}` ran after it and may have changed files.")
    };
    for (before, back) in [
        // The older version of it, or it is not known which.
        (&["ok cp src/* /tmp/bk/", EDIT][..], "cp /tmp/bk/* src/"),
        (&[], "cp -r /tmp/old/src ."),
        // It is another one by now.
        (
            &[
                "ok cp -r src /tmp/bk/",
                "ok sed -i 's/a/b/' /tmp/bk/src/a.ts",
            ],
            "cp -r /tmp/bk/src .",
        ),
    ] {
        let last = format!("ok {back}");
        let steps = [&[EDIT], before, &[TESTED, &last]].concat();
        assert_eq!(sentence(&steps), may_have(back));
    }
    // The tests ran on the later version.
    assert_eq!(
        sentence(&[
            EDIT,
            "ok cp -r src /tmp/bk",
            EDIT,
            TESTED,
            "ok cp /tmp/bk/a.ts src/a.ts"
        ]),
        "No flags. The last test run passed, but `src/a.ts` was changed back after it."
    );
}
