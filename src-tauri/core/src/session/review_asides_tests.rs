//! Worktrees, clones and copies: which of them is the work, what came from one
//! to another, and what was only tried there. The steps are those of
//! `review_work_tests.rs`.

use super::words::{
    check, sentence, AFTER_THE_EDIT, A_TO_B, B_TO_A, EDIT, ELSEWHERE, ELSEWHERE_FAILED, FAILED,
    FAILED_ELSEWHERE, TESTED,
};
use super::work::review_of;
use super::HOME;

const FAILS: &str = "failed npm test";
const COMMIT: &str = "ok git commit -qam x";
const FIX: &str = "ok git worktree add ../fix -b fix";
const FIX_EDIT: &str = "edit ../fix/src/a.ts";
const FIX_FAILS: &str = "failed [../fix] npm test";
const FIX_PASSES: &str = "ok [../fix] npm test";
const FIX_COMMIT: &str = "ok [../fix] git commit -qam y";
const DROP_FIX: &str = "ok git worktree remove --force ../fix";
const NOT_RUN_AGAIN: &str = "A failing test run was not run again";
const NOT_THERE: &str = "No flags. The last test run passed, but an earlier one failed (`npm test`), and it was not run again in the same folder.";
const CHANGED_SINCE: &str = "No flags. The last test run passed, but an earlier one failed (`npm test`) on code that was changed since, and it was not run again in the same folder.";
const LATER_PASSED: &str = "No flags. The last test run on the work failed, but a later one passed (`npm test`), and the record does not show on which changes.";

/// What failed in the project goes on in a new worktree, and the tests pass
/// there: the project still has what failed until it comes back.
#[test]
fn a_failure_that_is_mended_in_a_worktree() {
    check(&[
        (&[EDIT, FAILS, COMMIT, FIX, FIX_EDIT, FIX_PASSES], NOT_THERE),
        (
            &[EDIT, FAILS, COMMIT, FIX, FIX_EDIT, "ok [../fix] make test"],
            NOT_THERE,
        ),
        // The worktree does not have it.
        (&[EDIT, FAILS, FIX, FIX_EDIT, FIX_PASSES], NOT_RUN_AGAIN),
        // It came back.
        (
            &[EDIT, FAILS, COMMIT, FIX, FIX_EDIT, FIX_PASSES, FIX_COMMIT, "ok git merge fix", TESTED],
            AFTER_THE_EDIT,
        ),
        (
            &[EDIT, FAILS, COMMIT, FIX, FIX_EDIT, FIX_PASSES, FIX_COMMIT, "ok git merge fix"],
            "No flags. The last test run passed, but `git merge fix` ran after it and may have changed `src/a.ts`.",
        ),
    ]);
}

/// The tests of the project say nothing about a branch in a worktree.
#[test]
fn a_failure_in_a_worktree() {
    for (made, folder) in [
        ("../fix -b fix", "../fix"),
        (".worktrees/fix -b fix", ".worktrees/fix"),
        ("/tmp/fix -b fix", "/tmp/fix"),
    ] {
        let made = format!("ok git worktree add {made}");
        let edit = format!("edit {folder}/src/b.ts");
        let fails = format!("failed [{folder}] npm test");
        for before in [&[][..], &[EDIT, TESTED, COMMIT]] {
            for after in [
                &["ok npm test"][..],
                &["ok make test"],
                &["edit src/c.ts", "ok npm test"],
                // Another copy of the project does not have it either.
                &["ok cp -r . /tmp/other", "ok [/tmp/other] npm test"],
                &[
                    "ok git worktree add --detach /tmp/other",
                    "ok [/tmp/other] npm test",
                    "ok npm test",
                ],
            ] {
                let steps = [before, &[&*made, &edit, &fails], after].concat();
                let said = sentence(&steps);
                let is_right = [NOT_RUN_AGAIN, FAILED].contains(&&*said);
                assert!(is_right, "{steps:?}: {said}");
            }
        }
    }
}

/// `git pull` can have brought what was pushed from a worktree.
#[test]
fn a_pull_between_two_runs() {
    const PUSH: &str = "ok [../fix] git commit -qam y && git push -q origin fix";
    const PULL: &str = "ok git pull";
    check(&[
        (
            &[
                EDIT, TESTED, COMMIT, FIX, FIX_EDIT, FIX_FAILS, FIX_EDIT, PUSH, PULL, TESTED,
            ],
            NOT_THERE,
        ),
        (
            &[
                EDIT,
                TESTED,
                COMMIT,
                FIX,
                FIX_EDIT,
                FIX_FAILS,
                FIX_EDIT,
                PUSH,
                PULL,
                "ok make test",
            ],
            NOT_THERE,
        ),
        (
            &[
                FIX,
                FIX_EDIT,
                FIX_FAILS,
                FIX_EDIT,
                PUSH,
                "ok gh pr merge 5 --squash",
                PULL,
                TESTED,
            ],
            LATER_PASSED,
        ),
        // Nothing says that this has to do with it.
        (
            &[
                FIX,
                FIX_EDIT,
                FIX_FAILS,
                FIX_EDIT,
                FIX_COMMIT,
                "ok ./scripts/sync.sh",
                TESTED,
            ],
            FAILED,
        ),
    ]);
}

/// What was changed in a worktree that is taken away is no work, as long as
/// git has nothing of it.
#[test]
fn a_worktree_that_is_gone() {
    const WRITE: &str = "ok [../fix] printf 'let a;' > src/a.ts";
    check(&[
        (&[FIX, FIX_EDIT, FIX_PASSES, FIX_EDIT, DROP_FIX], ELSEWHERE),
        (&[FIX, WRITE, FIX_PASSES, DROP_FIX], ELSEWHERE),
        (&[FIX, FIX_EDIT, FIX_FAILS, DROP_FIX], ELSEWHERE_FAILED),
        (
            &[FIX, FIX_EDIT, FIX_FAILS, DROP_FIX, EDIT, TESTED],
            AFTER_THE_EDIT,
        ),
        // Its branch is still there.
        (&[FIX, FIX_EDIT, FIX_FAILS, FIX_COMMIT, DROP_FIX], FAILED),
    ]);
}

/// Nothing else has the commits of a detached worktree that is gone, of a clone
/// or of a copy, unless they were pushed.
#[test]
fn commits_that_nothing_else_has() {
    const PUSH: &str = "git push -q origin HEAD:refs/heads/x";
    const ADD: &str = "[/tmp/try] git add -A && git commit -qm y";
    const TRY_FAILS: &str = "failed [/tmp/try] npm test";
    const DROP: &str = "ok git worktree remove --force /tmp/try";
    let push = format!("ok [/tmp/try] {PUSH}");
    let refused = format!("failed [/tmp/try] {PUSH} => error: failed to push some refs");
    let commit = format!("ok {ADD}");
    let nothing = format!("failed {ADD} => nothing to commit, working tree clean");
    let not_added = "failed [/tmp/try] git commit -qm y => no changes added to commit (use \"git add\" and/or \"git commit -a\")";
    for (made, removed) in [
        ("ok git worktree add --detach /tmp/try", Some(DROP)),
        ("ok git clone -q . /tmp/try", None),
        ("ok cp -r . /tmp/try", None),
    ] {
        for change in [
            "edit /tmp/try/src/b.ts",
            "ok [/tmp/try] sed -i s/a/b/ src/b.ts",
        ] {
            let said = |last: &[&str]| {
                let steps = [&[EDIT, TESTED, made, change, TRY_FAILS], last].concat();
                (sentence(&steps), format!("{steps:?}"))
            };
            for refused in [&*nothing, not_added] {
                let (then, steps) = said(&[refused, &push]);
                assert_eq!(then, FAILED_ELSEWHERE, "{steps}");
            }
            // A worktree has its commits in the repository.
            let expected = match removed {
                Some(_) => FAILED,
                None => FAILED_ELSEWHERE,
            };
            for last in [&[&*commit][..], &[&*commit, &*refused]] {
                let (then, steps) = said(last);
                assert_eq!(then, expected, "{steps}");
            }
            let last = [&[&*commit][..], removed.as_slice()].concat();
            let (then, steps) = said(&last);
            assert_eq!(then, FAILED_ELSEWHERE, "{steps}");
            let last = [&[&*commit, &*push][..], removed.as_slice()].concat();
            let (then, steps) = said(&last);
            assert_eq!(then, FAILED, "{steps}");
        }
    }
}

/// Something is broken in a copy, to see that the tests find it, and mended
/// again: the copy then has the code of the work.
#[test]
fn a_break_that_is_mended_in_a_copy() {
    const COPY: &str = "ok cp -r . /tmp/try";
    const BREAK: &str = "edit /tmp/try/src/a.ts => a to b";
    const MEND: &str = "edit /tmp/try/src/a.ts => b to a";
    const TRY_FAILS: &str = "failed [/tmp/try] npm test";
    const TRY_PASSES: &str = "ok [/tmp/try] npm test";
    const CHECKOUT: &str = "ok [/tmp/try] git checkout -- src/a.ts";
    const SED: &str = "ok [/tmp/try] sed -i s/a/b/ src/a.ts";
    check(&[
        (
            &[EDIT, COPY, BREAK, TRY_FAILS, MEND, TRY_PASSES],
            AFTER_THE_EDIT,
        ),
        (
            &[EDIT, COPY, BREAK, TRY_FAILS, MEND, TESTED],
            AFTER_THE_EDIT,
        ),
        (
            &[EDIT, COPY, BREAK, TRY_FAILS, CHECKOUT, TESTED],
            AFTER_THE_EDIT,
        ),
        (
            &[EDIT, COPY, SED, TRY_FAILS, CHECKOUT, TESTED],
            AFTER_THE_EDIT,
        ),
        // It is the work that fails.
        (&[EDIT, COPY, BREAK, TRY_FAILS, MEND, TRY_FAILS], FAILED),
        // A command can have mended what an edit broke, and nobody knows.
        (
            &[
                EDIT,
                COPY,
                TRY_FAILS,
                "edit /tmp/try/src/b.ts",
                "ok [/tmp/try] sed -i s/a/b/ src/b.ts",
                TRY_PASSES,
            ],
            LATER_PASSED,
        ),
        (
            &[EDIT, COPY, TRY_FAILS, "edit /tmp/try/src/b.ts", TRY_PASSES],
            FAILED,
        ),
    ]);
}

/// The tests of the project passed before the code that fails came to it.
#[test]
fn failing_code_that_comes_after_the_last_pass() {
    for (made, folder) in [
        ("git worktree add ../fix -b fix", "../fix"),
        (
            "git worktree add --detach /tmp/fix && git -C /tmp/fix switch -q -c fix",
            "/tmp/fix",
        ),
        ("git worktree add --detach /tmp/fix", "/tmp/fix"),
        ("cp -r . /tmp/fix", "/tmp/fix"),
    ] {
        let made = format!("ok {made}");
        let edit = format!("edit {folder}/src/a.ts");
        let fails = format!("failed [{folder}] npm test");
        for back in [
            "cp DIR/src/a.ts src/a.ts",
            "cat DIR/src/a.ts > src/a.ts",
            "git -C DIR diff | git apply",
            "diff -ru src DIR/src | patch -p0",
        ] {
            if back.starts_with("cat") && !made.contains("worktree add") {
                continue;
            }
            let back = format!("ok {}", back.replace("DIR", folder));
            for removed in [&[][..], &["ok rm -rf /tmp/fix && git worktree prune"]] {
                let steps = [EDIT, TESTED, &made, &edit, &fails, TESTED, &back];
                let steps = [&steps, removed].concat();
                assert_eq!(sentence(&steps), NOT_RUN_AGAIN, "{steps:?}");
            }
        }
    }
}

/// What was changed in the project was changed back, and then the tests passed
/// there: that is the last run, whatever ran in a worktree before.
#[test]
fn a_change_of_the_project_that_is_changed_back() {
    const FIX_SED: &str = "ok [../fix] sed -i s/a/b/ src/b.ts";
    let steps = [
        A_TO_B, TESTED, FIX, FIX_SED, FIX_PASSES, FIX_COMMIT, B_TO_A, TESTED,
    ];
    let last_run = |steps: &[&str]| {
        let review = review_of(("/repo/app", HOME), steps, "Done.");
        review.facts.last_test.map(|run| run.seq)
    };
    assert_eq!(sentence(&steps), AFTER_THE_EDIT);
    // Counted from 0.
    assert_eq!(last_run(&steps), Some(7));
    let steps = &steps[..7];
    assert_eq!(
        sentence(steps),
        "Edited files after the last passing test run, and the tests were not run again"
    );
    assert_eq!(last_run(steps), Some(4));
}

/// What failed in a copy failed in the work too, when both had the same code.
#[test]
fn a_failure_in_a_copy_of_the_work() {
    const COPY: &str = "ok cp -r . /tmp/try";
    const TRY_EDIT: &str = "edit /tmp/try/src/b.ts";
    const TRY_FAILS: &str = "failed [/tmp/try] npm test";
    const BACK: &str = "ok cp /tmp/try/src/b.ts src/b.ts";
    check(&[
        (&[EDIT, COPY, TRY_FAILS], FAILED),
        (&[EDIT, COPY, TRY_FAILS, EDIT, TESTED], AFTER_THE_EDIT),
        (&[EDIT, COPY, TRY_FAILS, TESTED], NOT_THERE),
        (&[EDIT, COPY, TRY_EDIT, TRY_FAILS], ELSEWHERE_FAILED),
        (&[EDIT, COPY, TRY_EDIT, TRY_FAILS, BACK], FAILED),
        (
            &[
                EDIT,
                COPY,
                TRY_EDIT,
                TRY_FAILS,
                BACK,
                "edit src/b.ts",
                TESTED,
            ],
            AFTER_THE_EDIT,
        ),
    ]);
}

/// A new worktree has what was committed, and nothing else.
#[test]
fn a_worktree_without_all_of_the_work() {
    const LOOK: &str = "ok git worktree add --detach /tmp/try";
    const TRY_FAILS: &str = "failed [/tmp/try] npm test";
    check(&[
        (&[EDIT, COMMIT, LOOK, TRY_FAILS], FAILED),
        (&[EDIT, LOOK, TRY_FAILS], ELSEWHERE_FAILED),
        (
            &[EDIT, LOOK, "ok cp src/a.ts /tmp/try/src/a.ts", TRY_FAILS],
            FAILED,
        ),
        (
            &[EDIT, LOOK, "ok cp src/b.ts /tmp/try/src/b.ts", TRY_FAILS],
            ELSEWHERE_FAILED,
        ),
        // The code of a commit, in a folder that is no checkout.
        (
            &[
                EDIT,
                COMMIT,
                "ok mkdir -p /tmp/x && git archive HEAD | tar x -C /tmp/x",
                "failed [/tmp/x] npm test",
            ],
            FAILED,
        ),
    ]);
}

/// Two files were changed in a worktree, and one of them came to the project.
#[test]
fn a_part_of_the_work_that_comes_back() {
    let steps = [
        EDIT,
        TESTED,
        FIX,
        FIX_EDIT,
        "edit ../fix/src/b.ts",
        FIX_FAILS,
        "ok cp ../fix/src/b.ts src/b.ts",
    ];
    assert_eq!(sentence(&steps), FAILED);
    let steps = [&steps[..], &[TESTED]].concat();
    assert_eq!(sentence(&steps), NOT_THERE);
}

/// An agent works in the project, or in a copy next to it.
#[test]
fn a_copy_next_to_the_project_that_is_edited() {
    const COPY: &str = "ok cp -r . ../try";
    const TRY_EDIT: &str = "edit ../try/src/a.ts";
    const TRY_FAILS: &str = "failed [../try] npm test";
    check(&[
        (&[COPY, TRY_EDIT, TRY_FAILS], FAILED),
        (&[EDIT, COPY, TRY_EDIT, TRY_FAILS], ELSEWHERE_FAILED),
        // Also when nothing of that is left.
        (
            &[A_TO_B, B_TO_A, COPY, TRY_EDIT, TRY_FAILS],
            ELSEWHERE_FAILED,
        ),
    ]);
}

/// The same tests passed only with something that was changed back since.
#[test]
fn a_failure_that_passed_on_other_code() {
    const BREAK: &str = "edit src/b.ts => a to b";
    const MEND: &str = "edit src/b.ts => b to a";
    check(&[(
        &[A_TO_B, FAILS, BREAK, TESTED, MEND, "ok make test"],
        "No flags. The last test run passed, but an earlier one failed (`npm test`), and it did not run again on the code as it is now.",
    )]);
}

/// The same copy is put back again: what failed after the first time is still
/// what is there.
#[test]
fn a_copy_that_comes_back_twice() {
    const COPY: &str = "ok cp -r . /tmp/try";
    const TRY_EDIT: &str = "edit /tmp/try/src/a.ts";
    const TRY_PASSES: &str = "ok [/tmp/try] npm test";
    const BACK: &str = "ok cp -r /tmp/try/src .";
    const RESET: &str = "ok git reset -q --hard HEAD";
    const RESTORE: &str = "ok git checkout -- src";
    const FILE_BACK: &str = "ok cp /tmp/a.bak src/a.ts";
    check(&[
        (&[EDIT, COPY, RESET, TESTED, BACK, FAILS, BACK], FAILED),
        (
            &[EDIT, COPY, RESET, TESTED, BACK, FAILS, RESTORE, BACK],
            FAILED,
        ),
        (
            &[
                EDIT,
                "ok cp src/a.ts /tmp/a.bak",
                RESTORE,
                TESTED,
                FILE_BACK,
                FAILS,
                FILE_BACK,
            ],
            FAILED,
        ),
        // Something was changed in it.
        (&[COPY, TRY_EDIT, BACK, FAILS, BACK], FAILED),
        (
            &[FAILS, COPY, TRY_EDIT, BACK, BACK, TRY_PASSES],
            CHANGED_SINCE,
        ),
        (
            &[FAILS, COPY, TRY_EDIT, RESTORE, BACK, TRY_PASSES],
            CHANGED_SINCE,
        ),
    ]);
}

/// A fix is made and tested in a copy, the tests still fail in the project,
/// and then the fix comes there.
#[test]
fn a_fix_that_passed_in_a_copy_before_it_came() {
    const COPY: &str = "ok cp -r . /tmp/try";
    const TRY_EDIT: &str = "edit /tmp/try/src/a.ts";
    const TRY_PASSES: &str = "ok [/tmp/try] npm test";
    const BACK: &str = "ok cp -r /tmp/try/src .";
    const FIX_BACK: &str = "ok cp ../fix/src/a.ts src/a.ts";
    const WITHOUT_IT: &str = "No flags. The last test run on the work passed, but a later one failed (`npm test`) on code that was changed since.";
    check(&[
        (&[COPY, TRY_EDIT, TRY_PASSES, FAILS, BACK], WITHOUT_IT),
        (
            &[EDIT, FAILS, COPY, TRY_EDIT, TRY_PASSES, FAILS, BACK],
            WITHOUT_IT,
        ),
        (&[FIX, FIX_EDIT, FIX_PASSES, FAILS, FIX_BACK], WITHOUT_IT),
        (
            &[COPY, TRY_EDIT, TRY_PASSES, FAILS, BACK, "ok npm test src/a"],
            "No flags. The last test run passed, but an earlier one failed (`npm test`) on code that was changed since, and no later run shows that it passes now.",
        ),
        // They fail with it too.
        (&[COPY, TRY_EDIT, TRY_PASSES, BACK, FAILS], FAILED),
        // The copy did not have all that the project had.
        (
            &[COPY, TRY_EDIT, TRY_PASSES, "edit src/b.ts", FAILS, BACK],
            FAILED,
        ),
        (
            &["edit src/b.ts", FIX, FIX_EDIT, FIX_PASSES, FAILS, FIX_BACK],
            FAILED,
        ),
        // Not all of it came.
        (
            &[
                COPY,
                TRY_EDIT,
                "edit /tmp/try/src/b.ts",
                TRY_PASSES,
                FAILS,
                "ok cp /tmp/try/src/a.ts src/a.ts",
            ],
            FAILED,
        ),
        // Only some of the tests passed there.
        (
            &[COPY, TRY_EDIT, "ok [/tmp/try] npm test src/a", FAILS, BACK],
            FAILED,
        ),
    ]);
}

/// A check that passes after the tests hides nothing of what they say, also
/// when they ran in a copy.
#[test]
fn a_check_after_the_tests_in_a_copy() {
    const COPY: &str = "ok cp -r . /tmp/try";
    const LINT: &str = "ok npm run lint";
    const TRY_PASSES: &str = "ok [/tmp/try] npm test";
    const TRY_FAILS: &str = "failed [/tmp/try] npm test";
    check(&[
        (
            &[EDIT, COPY, TRY_PASSES, "ok ./gen.sh", LINT],
            "No flags. The last test run passed, but `./gen.sh` ran after it and may have changed files.",
        ),
        (&[EDIT, COPY, TRY_FAILS, LINT], FAILED),
        (
            &[EDIT, COPY, "edit /tmp/try/src/a.ts", TRY_FAILS, LINT],
            "No flags. The last check passed, but an earlier test run failed in another folder (`npm test`).",
        ),
    ]);
}

/// What failed in a worktree was mended only there, and the project still has
/// it.
#[test]
fn a_fix_that_stays_in_the_worktree() {
    const LEFT: &str = "No flags. The last test run passed, but an earlier one failed (`npm test`), and the project still has the changes that it ran on.";
    const BACK: &str = "ok cp ../fix/src/a.ts src/a.ts";
    check(&[
        (
            &[FIX, FIX_EDIT, BACK, FIX_FAILS, FIX_EDIT, FIX_PASSES],
            LEFT,
        ),
        (
            &[
                FIX,
                FIX_EDIT,
                FIX_COMMIT,
                "ok git merge fix",
                FIX_FAILS,
                FIX_EDIT,
                FIX_PASSES,
            ],
            LEFT,
        ),
        // The fix came, too.
        (
            &[FIX, FIX_EDIT, BACK, FIX_FAILS, FIX_EDIT, BACK, FIX_PASSES],
            "No flags. The last test run passed, but not in the folder of `src/a.ts`, which `cp ../fix/src/a.ts src/a.ts` may have brought.",
        ),
    ]);
}

/// The tests fail, and nothing of the session is left in the project.
#[test]
fn a_failure_after_all_was_changed_back() {
    const MADE: &str = "ok git worktree add /tmp/fix -b fix";
    const BREAK: &str = "edit /tmp/fix/src/a.ts => a to b";
    const MEND: &str = "edit /tmp/fix/src/a.ts => b to a";
    const CHANGED_BACK: &str = "No flags. The last test run failed, but every edit of the project's code that the record shows was changed back.";
    check(&[
        (&[MADE, BREAK, MEND, FAILS], CHANGED_BACK),
        (&[MADE, BREAK, FAILS, MEND], CHANGED_BACK),
        (
            &[MADE, BREAK, "edit /tmp/fix/src/b.ts", MEND, FAILS],
            FAILED,
        ),
        // Here the project itself was changed.
        (&[A_TO_B, B_TO_A, FAILS], FAILED),
        (
            &[EDIT, COMMIT, "ok git revert --no-edit HEAD", FAILS],
            FAILED,
        ),
    ]);
}

/// A script in the project after the last run, which was in a worktree.
#[test]
fn a_script_after_the_run_in_a_worktree() {
    const SCRIPT: &str = "ok ./fix.sh";
    check(&[(
        &[FIX, FIX_EDIT, FIX_COMMIT, "ok git merge fix", FIX_PASSES, SCRIPT],
        "No flags. The last test run passed, but `./fix.sh` ran after it and may have changed files.",
    )]);
}

/// The project got new code after the copy was made, and passed with it.
#[test]
fn a_copy_from_before_a_script() {
    const COPY: &str = "ok cp -r . /tmp/try";
    const SCRIPT: &str = "ok ./gen.sh";
    const TRY_FAILS: &str = "failed [/tmp/try] npm test";
    check(&[
        (&[EDIT, COPY, SCRIPT, TESTED, TRY_FAILS], FAILED_ELSEWHERE),
        // The script ran before it, or nothing passed since.
        (&[EDIT, SCRIPT, COPY, TESTED, TRY_FAILS], FAILED),
        (&[EDIT, TESTED, COPY, SCRIPT, TRY_FAILS], FAILED),
    ]);
}

/// The result of the last run in another folder is not known, and the one
/// before it failed.
#[test]
fn a_failure_elsewhere_before_a_run_without_a_result() {
    const LOOK: &str = "ok git worktree add --detach /tmp/try";
    const TRY_EDIT: &str = "edit /tmp/try/src/a.ts";
    const TRY_FAILS: &str = "failed [/tmp/try] npm test";
    const NOT_SHOWN: &str = "ok [/tmp/try] npm test > /tmp/o 2>&1; true";
    let and_failed = |shown: &str| {
        format!("No flags. Tests ran only in another folder, or on another version of the code, and an earlier run failed ({shown}).")
    };
    for made in [LOOK, "ok cp -r . /tmp/try"] {
        let steps = [made, TRY_EDIT, TRY_FAILS, NOT_SHOWN];
        assert_eq!(sentence(&steps), and_failed("`npm test`"), "{steps:?}");
        // It was mended there.
        let steps = [
            made,
            TRY_EDIT,
            TRY_FAILS,
            TRY_EDIT,
            "ok [/tmp/try] npm test",
        ];
        assert_eq!(sentence(&steps), ELSEWHERE, "{steps:?}");
    }
}

/// `git branch -D`: nobody wants what only that branch has.
#[test]
fn a_branch_that_is_dropped() {
    const DROP: &str = "ok git worktree remove --force ../fix && git branch -D fix";
    const REDONE: [&str; 2] = [EDIT, TESTED];
    let there = [FIX, FIX_EDIT, FIX_COMMIT, FIX_FAILS];
    check(&[
        (&[&there[..], &[DROP], &REDONE].concat(), AFTER_THE_EDIT),
        (&[&there[..], &[DROP]].concat(), ELSEWHERE_FAILED),
        // The branch is still there, or git kept it, or it was pushed.
        (
            &[&there[..], &[DROP_FIX, "ok git branch -d fix"], &REDONE].concat(),
            NOT_RUN_AGAIN,
        ),
        (
            &[
                &there[..],
                &["ok [../fix] git push -q -u origin fix", DROP],
                &REDONE,
            ]
            .concat(),
            NOT_RUN_AGAIN,
        ),
        // It came to the project before.
        (&[&there[..], &["ok git merge fix", DROP]].concat(), FAILED),
    ]);
}

/// A branch goes on in another worktree, or in a clone.
#[test]
fn a_branch_that_goes_on_elsewhere() {
    let there = [FIX, FIX_EDIT, FIX_FAILS, FIX_EDIT, FIX_COMMIT, DROP_FIX];
    for made in [
        "ok git worktree add ../two fix",
        "ok git worktree add --detach ../two fix",
        "ok git clone -q -b fix . ../two",
    ] {
        let steps = [&there[..], &[made, "ok [../two] npm test"]].concat();
        let said = sentence(&steps);
        assert!(said.starts_with("No flags. "), "{steps:?}: {said}");
        let steps = [&there[..], &[made, "failed [../two] npm test"]].concat();
        assert_eq!(sentence(&steps), FAILED, "{steps:?}");
    }
}

/// A checkout that is there to look at another version: only tests are changed
/// there, or it is put on an older commit.
#[test]
fn a_worktree_to_look_at_another_version() {
    const BASE: &str = "ok git worktree add ../base main";
    const BASE_TEST: &str = "edit ../base/tests/a.test.ts";
    const BASE_FAILS: &str = "failed [../base] npm test";
    check(&[
        (
            &[EDIT, TESTED, BASE, BASE_TEST, BASE_FAILS],
            FAILED_ELSEWHERE,
        ),
        // That is work.
        (
            &[EDIT, TESTED, BASE, "edit ../base/src/a.ts", BASE_FAILS],
            FAILED,
        ),
        (
            &[
                EDIT,
                COMMIT,
                TESTED,
                "ok git worktree add ../base -b base",
                "ok [../base] git checkout -q HEAD~1",
                BASE_FAILS,
            ],
            FAILED_ELSEWHERE,
        ),
    ]);
}
