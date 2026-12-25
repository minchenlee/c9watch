//! Which version of the work a clone or a worktree has, and what its tests say
//! about the project then: it gets new commits, it is put on a branch, or files
//! are copied there. The steps are those of `review_work_tests.rs`.

use super::words::{
    check, sentence, AFTER_THE_EDIT, EDIT, ELSEWHERE, ELSEWHERE_FAILED, FAILED, FAILED_ELSEWHERE,
    TESTED,
};

const FAILS: &str = "failed npm test";
const EDIT_B: &str = "edit src/b.ts";
const COMMIT: &str = "ok git commit -qam x";
const PUSH: &str = "ok git push -q";
const CLONE: &str = "ok git clone -q . /tmp/x";
const LOOK: &str = "ok git worktree add --detach /tmp/x";
const LOOK_BACK: &str = "ok git worktree add --detach /tmp/x HEAD~1";
const PULL: &str = "ok [/tmp/x] git pull -q";
const TO_ORIGIN: &str = "ok [/tmp/x] git fetch -q && git reset --hard origin/main";
const COPY_A: &str = "ok cp src/a.ts /tmp/x/src/a.ts";
const COPY_B: &str = "ok cp src/b.ts /tmp/x/src/b.ts";
const PASSES_THERE: &str = "ok [/tmp/x] npm test";
const FAILS_THERE: &str = "failed [/tmp/x] npm test";
const EDITED_AFTER: &str =
    "Edited files after the last passing test run on the work, and the tests were not run again there";
const NOT_IN_THE_FOLDER: &str =
    "No flags. The last test run passed, but not in the folder where `src/b.ts` was edited.";
const CAN_HAVE_TESTED: &str = "No flags. The last test run on the work passed, but `src/b.ts` was edited after it, and the record does not show whether a run in another folder (`npm test`) tested that.";
const LATER_PASSED: &str = "No flags. The last test run on the work failed, but a later one passed (`npm test`), and the record does not show on which changes.";
const EARLIER_FAILED: &str = "No flags. Tests ran only in another folder, or on another version of the code, and an earlier run failed (`npm test`).";

/// `git pull` in a clone of the project brings its last commit.
#[test]
fn a_clone_that_gets_the_new_commits() {
    check(&[
        (
            &[
                EDIT,
                TESTED,
                COMMIT,
                CLONE,
                EDIT_B,
                COMMIT,
                PULL,
                PASSES_THERE,
            ],
            NOT_IN_THE_FOLDER,
        ),
        (
            &[
                EDIT,
                TESTED,
                COMMIT,
                CLONE,
                EDIT_B,
                COMMIT,
                PULL,
                FAILS_THERE,
            ],
            FAILED,
        ),
        (
            &[
                EDIT,
                TESTED,
                COMMIT,
                CLONE,
                FAILS_THERE,
                EDIT_B,
                COMMIT,
                PULL,
                PASSES_THERE,
            ],
            NOT_IN_THE_FOLDER,
        ),
        // git has nothing new.
        (
            &[EDIT, TESTED, COMMIT, CLONE, EDIT_B, PULL, PASSES_THERE],
            EDITED_AFTER,
        ),
        // It was made while git did not have all of the work.
        (
            &[EDIT_B, CLONE, FAILS_THERE, COMMIT, PULL, PASSES_THERE],
            NOT_IN_THE_FOLDER,
        ),
        (&[EDIT, TESTED, CLONE, COMMIT, PULL, FAILS_THERE], FAILED),
        // The project can be on another branch than the clone.
        (
            &[
                EDIT,
                TESTED,
                COMMIT,
                CLONE,
                "ok git switch -q other",
                EDIT_B,
                COMMIT,
                PULL,
                PASSES_THERE,
            ],
            CAN_HAVE_TESTED,
        ),
    ]);
}

/// The record does not show on which branch the project is, and what a server
/// has. So it is not known whether the new version there is that of the work.
#[test]
fn a_version_that_can_be_the_one_of_the_work() {
    let before = [EDIT, TESTED, COMMIT];
    for (made, updated) in [
        (Some(CLONE), &[TO_ORIGIN][..]),
        (Some(CLONE), &["ok [/tmp/x] git checkout -q main"]),
        (Some(LOOK), &["ok [/tmp/x] git checkout -q --detach main"]),
        (None, &["ok git worktree add --detach /tmp/x main"]),
        (None, &["ok git clone -q -b main . /tmp/x"]),
        (
            None,
            &[PUSH, "ok git worktree add --detach /tmp/x origin/main"],
        ),
        (
            None,
            &[PUSH, "ok git clone -q https://git.test/me/app /tmp/x"],
        ),
        (
            None,
            &[
                PUSH,
                "ok git clone --depth 1 git@git.test:me/app.git /tmp/x",
            ],
        ),
        (None, &[PUSH, "ok gh repo clone me/app /tmp/x"]),
    ] {
        let said = |edit: &[&str], run: &str| {
            let steps = [&before, made.as_slice(), edit, &[COMMIT], updated, &[run]].concat();
            (sentence(&steps), format!("{steps:?}"))
        };
        let (then, steps) = said(&[EDIT_B], PASSES_THERE);
        assert_eq!(then, CAN_HAVE_TESTED, "{steps}");
        // At least the edit was not seen to pass.
        let (then, steps) = said(&[EDIT_B], FAILS_THERE);
        assert_eq!(then, EDITED_AFTER, "{steps}");
        // Nothing was changed after the failure.
        let (then, steps) = said(&[EDIT_B, FAILS], PASSES_THERE);
        assert_eq!(then, FAILED, "{steps}");
        let (then, steps) = said(&[EDIT_B, FAILS, EDIT_B], PASSES_THERE);
        assert_eq!(then, LATER_PASSED, "{steps}");
    }
}

/// What the session committed last is not in it.
#[test]
fn a_version_without_the_last_commit() {
    const SWITCH: &str = "ok git switch -q -c feat";
    for made in [
        &[LOOK_BACK][..],
        &[LOOK, "ok [/tmp/x] git checkout -q HEAD~1"],
        &[CLONE, "ok [/tmp/x] git reset -q --hard HEAD~1"],
        // Nothing was pushed.
        &["ok git worktree add --detach /tmp/x origin/main"],
        &["ok git clone -q https://git.test/me/app /tmp/x"],
        // Another project.
        &[PUSH, "ok git clone -q https://git.test/me/lib /tmp/x"],
        // No two worktrees can be on one branch.
        &["ok git worktree add /tmp/x main"],
    ] {
        let edits = [EDIT, TESTED, COMMIT, EDIT_B, COMMIT];
        let steps = [&edits, made, &[PASSES_THERE]].concat();
        assert_eq!(sentence(&steps), EDITED_AFTER, "{steps:?}");
        let steps = [
            &[EDIT, FAILS, COMMIT, EDIT_B, COMMIT],
            made,
            &[PASSES_THERE],
        ]
        .concat();
        assert_eq!(sentence(&steps), FAILED, "{steps:?}");
    }
    // The session put the project on another branch, which goes on there.
    let edits = [EDIT, TESTED, COMMIT, SWITCH, EDIT_B, COMMIT];
    for (branch, expected) in [("main", EDITED_AFTER), ("feat", AFTER_THE_EDIT)] {
        let made = format!("ok git worktree add --detach /tmp/x {branch}");
        let steps = [&edits, &[&*made, PASSES_THERE][..]].concat();
        assert_eq!(sentence(&steps), expected, "{steps:?}");
    }
}

/// What failed there was mended only there, on a version that can have come
/// from the project.
#[test]
fn a_failure_of_another_version_that_is_mended_there() {
    const LOOK_AT_MAIN: &str = "ok git worktree add --detach /tmp/x main";
    const EDIT_THERE: &str = "ok [/tmp/x] sed -i s/a/b/ src/a.ts";
    check(&[
        (
            &[
                EDIT,
                COMMIT,
                LOOK_AT_MAIN,
                FAILS_THERE,
                EDIT_THERE,
                PASSES_THERE,
            ],
            EARLIER_FAILED,
        ),
        (
            &[
                EDIT,
                COMMIT,
                LOOK_BACK,
                FAILS_THERE,
                EDIT_THERE,
                PASSES_THERE,
            ],
            ELSEWHERE,
        ),
        // The project got something new, and that passed there.
        (
            &[
                EDIT,
                COMMIT,
                LOOK_AT_MAIN,
                FAILS_THERE,
                EDIT_B,
                COMMIT,
                "ok [/tmp/x] git checkout -q --detach main",
                PASSES_THERE,
            ],
            ELSEWHERE,
        ),
    ]);
}

/// The files of the project were copied to another version of it.
#[test]
fn files_that_are_copied_to_another_version() {
    for made in [
        &["ok git worktree add --detach /tmp/x main"][..],
        &["ok git clone -q https://git.test/me/app /tmp/x"],
        &["ok git clone -q https://git.test/me/app /tmp/x", PULL],
        &[LOOK, "ok [/tmp/x] git checkout -q --detach main"],
        &[LOOK_BACK],
    ] {
        let said = |before: &[&str], then: &[&str]| {
            let steps = [before, made, then].concat();
            (sentence(&steps), format!("{steps:?}"))
        };
        for (before, copied, run, expected) in [
            (&[TESTED, EDIT_B][..], COPY_B, PASSES_THERE, CAN_HAVE_TESTED),
            (&[TESTED, EDIT_B], COPY_B, FAILS_THERE, EDITED_AFTER),
            (&[EDIT_B], COPY_B, PASSES_THERE, ELSEWHERE),
            (&[EDIT_B], COPY_B, FAILS_THERE, ELSEWHERE_FAILED),
            (&[EDIT, FAILS, EDIT_B], COPY_B, PASSES_THERE, LATER_PASSED),
            // Not what was changed after the failure, or after the last run.
            (&[EDIT, FAILS, EDIT_B], COPY_A, PASSES_THERE, FAILED),
            (&[EDIT, TESTED, EDIT_B], COPY_A, PASSES_THERE, EDITED_AFTER),
            (&[EDIT, FAILS], COPY_A, PASSES_THERE, FAILED),
        ] {
            let (then, steps) = said(before, &[copied, run]);
            assert_eq!(then, expected, "{steps}");
        }
    }
}

/// The new test is copied to a checkout without what makes it pass, to see it
/// fail there.
#[test]
fn a_test_that_is_to_fail_without_the_work() {
    const TEST: &str = "edit tests/a.test.ts";
    const COPY_TEST: &str = "ok cp tests/a.test.ts /tmp/x/tests/";
    for made in [
        LOOK,
        CLONE,
        LOOK_BACK,
        "ok git worktree add --detach /tmp/x main",
        "ok mkdir -p /tmp/x && git archive HEAD | tar x -C /tmp/x",
    ] {
        for dropped in [&[][..], &["ok rm -rf /tmp/x && git worktree prune"]] {
            let steps = [EDIT, TEST, TESTED, made, COPY_TEST, FAILS_THERE];
            let steps = [&steps, dropped].concat();
            assert_eq!(sentence(&steps), FAILED_ELSEWHERE, "{steps:?}");
        }
        let steps = [EDIT, TEST, made, COPY_TEST, FAILS_THERE];
        assert_eq!(sentence(&steps), ELSEWHERE_FAILED, "{steps:?}");
    }
    check(&[
        (
            &[
                EDIT,
                TEST,
                TESTED,
                COMMIT,
                LOOK_BACK,
                COPY_TEST,
                FAILS_THERE,
            ],
            FAILED_ELSEWHERE,
        ),
        // git has the work, or it was copied too, or there is none but the
        // test.
        (&[EDIT, COMMIT, TEST, LOOK, COPY_TEST, FAILS_THERE], FAILED),
        (&[EDIT, TEST, LOOK, COPY_TEST, COPY_A, FAILS_THERE], FAILED),
        (
            &[EDIT, TEST, LOOK, "ok cp -r src tests /tmp/x/", FAILS_THERE],
            FAILED,
        ),
        (&[TEST, LOOK, COPY_TEST, FAILS_THERE], FAILED),
        // What git put back, or what is put away, is not missing.
        (
            &[
                EDIT_B,
                "ok git checkout -- src/b.ts",
                EDIT,
                LOOK,
                COPY_A,
                FAILS_THERE,
            ],
            FAILED,
        ),
        (
            &[
                "ok ./gen.sh",
                "ok git stash",
                EDIT,
                LOOK,
                COPY_A,
                FAILS_THERE,
            ],
            FAILED,
        ),
        // Only some of it was committed.
        (
            &[
                EDIT,
                "ok git add src/a.ts && git commit -qm x",
                EDIT_B,
                TEST,
                LOOK,
                COPY_TEST,
                FAILS_THERE,
            ],
            ELSEWHERE_FAILED,
        ),
    ]);
}

/// Files were copied to a checkout or a copy and tested there. That counts,
/// also when git puts it back afterwards for the next time.
#[test]
fn a_copy_that_git_puts_back_after_the_run() {
    for there in ["/tmp/x", "../x"] {
        let on = |step: &str| step.replace("/tmp/x", there);
        for made in [LOOK, "ok cp -r . /tmp/x"] {
            for back in [
                "git checkout -- .",
                "git checkout -- src",
                "git reset -q --hard",
                "git stash",
            ] {
                let back = format!("ok [/tmp/x] {back}");
                let said = |steps: &[&str]| {
                    let steps: Vec<String> = steps.iter().map(|step| on(step)).collect();
                    let steps: Vec<&str> = steps.iter().map(String::as_str).collect();
                    (sentence(&steps), format!("{steps:?}"))
                };
                let (then, steps) = said(&[TESTED, EDIT, made, COPY_A, PASSES_THERE, &back]);
                assert_eq!(then, AFTER_THE_EDIT, "{steps}");
                let (then, steps) = said(&[TESTED, EDIT, made, COPY_A, FAILS_THERE, &back]);
                assert_eq!(then, FAILED, "{steps}");
                // What ran next did not have it any more.
                let once = [TESTED, EDIT, made, COPY_A, FAILS_THERE, &back, PASSES_THERE];
                let (then, steps) = said(&once);
                assert_eq!(then, FAILED, "{steps}");
                // A copy also had what was not committed when the session began.
                if made != LOOK {
                    continue;
                }
                // The next edit has to be copied there again.
                let next = [EDIT, made, COPY_A, PASSES_THERE, &back, EDIT_B, COPY_B];
                let (then, steps) = said(&[&next[..], &[COPY_A, PASSES_THERE]].concat());
                assert_eq!(then, AFTER_THE_EDIT, "{steps}");
                let (then, steps) = said(&[&next[..], &[COPY_A, FAILS_THERE]].concat());
                assert_eq!(then, FAILED, "{steps}");
            }
        }
    }
    const TO_MAIN: &str = "ok [/tmp/x] git fetch -q && git reset --hard origin/main";
    check(&[
        (
            &[TESTED, EDIT, LOOK, COPY_A, PASSES_THERE, TO_MAIN],
            AFTER_THE_EDIT,
        ),
        (&[TESTED, EDIT, LOOK, COPY_A, FAILS_THERE, TO_MAIN], FAILED),
        // Only one of the two was there.
        (
            &[
                TESTED,
                EDIT,
                EDIT_B,
                LOOK,
                COPY_A,
                PASSES_THERE,
                "ok [/tmp/x] git checkout -- .",
                COPY_B,
                PASSES_THERE,
            ],
            "No flags. The last test run on the work passed, but not in the folder where `src/b.ts` was edited.",
        ),
    ]);
}

/// What was changed in a worktree came to the project, and then git put the
/// worktree back.
#[test]
fn a_worktree_that_gave_its_work_and_is_put_back() {
    const MADE: &str = "ok git worktree add ../x HEAD";
    const EDIT_THERE: &str = "edit ../x/src/a.ts";
    const PASSES: &str = "ok [../x] npm test";
    const BACK: &str = "ok cp ../x/src/a.ts src/a.ts";
    const PUT_BACK: &str = "ok [../x] git checkout -- src";
    let steps = [MADE, EDIT_THERE, "failed [../x] npm test"];
    check(&[
        (&[&steps[..], &[BACK, PUT_BACK]].concat(), FAILED),
        (&[&steps[..], &[BACK, PUT_BACK, PASSES]].concat(), FAILED),
        (
            &[&steps[..], &[TESTED, BACK, PUT_BACK, PASSES]].concat(),
            "A failing test run was not run again on the work",
        ),
        (
            &[&steps[..], &[BACK, PUT_BACK, EDIT, TESTED]].concat(),
            AFTER_THE_EDIT,
        ),
    ]);
}

/// The folder of a worktree or a clone that is gone has another one now.
#[test]
fn a_folder_that_is_used_again() {
    const DROP: &str = "ok git worktree remove --force /tmp/x";
    const DROP_CLONE: &str = "ok rm -rf /tmp/x";
    for (made, dropped, older) in [
        (LOOK, DROP, LOOK_BACK),
        (LOOK, "ok rm -rf /tmp/x && git worktree prune", LOOK_BACK),
        (
            CLONE,
            DROP_CLONE,
            "ok git clone -q . /tmp/x && git -C /tmp/x reset -q --hard HEAD~1",
        ),
    ] {
        let tested = [
            EDIT,
            TESTED,
            COMMIT,
            made,
            PASSES_THERE,
            dropped,
            EDIT_B,
            COMMIT,
        ];
        let failed = [EDIT, COMMIT, made, FAILS_THERE, dropped];
        for (before, again, run, expected) in [
            (&tested[..], made, PASSES_THERE, NOT_IN_THE_FOLDER),
            (&tested, made, FAILS_THERE, FAILED),
            (&tested, older, PASSES_THERE, EDITED_AFTER),
            (&failed, older, PASSES_THERE, FAILED),
        ] {
            let steps = [before, &[again, run]].concat();
            assert_eq!(sentence(&steps), expected, "{steps:?}");
        }
    }
    // What was tried there before is gone, and with it what failed.
    check(&[(
        &[
            EDIT,
            LOOK,
            "edit /tmp/x/src/a.ts",
            FAILS_THERE,
            DROP,
            LOOK,
            COPY_A,
            PASSES_THERE,
        ],
        AFTER_THE_EDIT,
    )]);
}

/// A submodule is no other version of the project.
#[test]
fn a_submodule_that_is_updated() {
    const UPDATE: &str = "ok [/tmp/x] git submodule update --init";
    check(&[
        (&[EDIT_B, COMMIT, CLONE, UPDATE, FAILS_THERE], FAILED),
        (
            &[TESTED, EDIT_B, COMMIT, CLONE, UPDATE, PASSES_THERE],
            NOT_IN_THE_FOLDER,
        ),
    ]);
}

/// What was changed in a checkout of another version came to the project, and
/// so did the runs on it.
#[test]
fn a_worktree_of_another_version_that_gave_its_work() {
    const EDIT_THERE: &str = "edit /tmp/x/src/a.ts";
    const BACK: &str = "ok cp /tmp/x/src/a.ts src/a.ts";
    for made in [
        "ok git worktree add /tmp/x main",
        "ok git worktree add --detach /tmp/x origin/main",
        "ok git worktree add --detach /tmp/x HEAD~1",
        "ok git clone -q https://git.test/me/app /tmp/x",
    ] {
        check(&[
            (&[TESTED, made, EDIT_THERE, FAILS_THERE, BACK], FAILED),
            (&[made, EDIT_THERE, FAILS_THERE, BACK], FAILED),
            (
                &[TESTED, made, EDIT_THERE, FAILS_THERE, BACK, TESTED],
                "No flags. The last test run passed; it ran after `cp /tmp/x/src/a.ts src/a.ts`, which may have changed the project's code.",
            ),
            // Mended there, and tested there before it came or after that.
            (
                &[made, EDIT_THERE, FAILS_THERE, EDIT_THERE, PASSES_THERE, BACK],
                "No flags. The last test run passed, but `cp /tmp/x/src/a.ts src/a.ts` ran after it and may have changed files.",
            ),
            (
                &[made, EDIT_THERE, FAILS_THERE, EDIT_THERE, BACK, PASSES_THERE],
                "No flags. The last test run passed, but not in the folder of `src/a.ts`, which `cp /tmp/x/src/a.ts src/a.ts` may have brought.",
            ),
        ]);
    }
}
