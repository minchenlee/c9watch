//! What the card says when something was changed and put back. The steps are
//! those of `review_work_tests.rs`.

use super::work::{check, says, CLAIMED, PASSED};

const FAILED: &str = "failed npm test =>  Tests  1 failed | 4 passed (5)";
const EDITED: &str =
    "Edited files after the last passing test run, and the tests were not run again";
/// The file is as it was.
const BACK: &str = "a later one failed (`npm test`) on code that was changed back since";
/// It is not known whether it is.
const NOT_KNOWN: &str =
    "a later one failed (`npm test`), and the record does not show on which changes";

/// Checks what the card says after the code was tested, broken with the first
/// of the steps, seen to fail, and put back with the second.
fn check_put_back(rows: &[(&str, &str, &str)]) {
    for (broken, back, expected) in rows {
        let steps = ["edit src/a.ts", "ok npm test", *broken, FAILED, *back];
        check(&[(&steps, *expected)]);
    }
}

#[test]
fn a_copy_that_comes_back() {
    check_put_back(&[
        (
            "ok cp src/a.ts /tmp/a.ts && sed -i 's/a/b/' src/a.ts",
            "ok cp /tmp/a.ts src/a.ts",
            BACK,
        ),
        (
            "ok mkdir -p /tmp/kept; cp -p src/a.ts src/b.ts /tmp/kept/; sed -i 's/a/b/' src/a.ts",
            "ok cp /tmp/kept/a.ts src/ && git diff --stat",
            BACK,
        ),
        (
            "ok cp src/a.ts{,.keep}; echo x > src/a.ts",
            "ok mv src/a.ts.keep src/a.ts",
            BACK,
        ),
        (
            "ok sed -i.bak 's/a/b/' src/a.ts",
            "ok mv src/a.ts.bak src/a.ts",
            BACK,
        ),
        ("ok mv src/a.ts /tmp/a.ts", "ok mv /tmp/a.ts src/a.ts", BACK),
        (
            "ok K=$(mktemp -d); cat src/a.ts > $K/a.ts; ./break.sh src/a.ts",
            "ok cat /tmp/mktemp-d/a.ts > src/a.ts",
            // What the script did is not known.
            NOT_KNOWN,
        ),
        // Not all of it is back.
        (
            "ok cp src/a.ts /tmp/a.ts; sed -i 's/a/b/' src/a.ts src/b.ts",
            "ok cp /tmp/a.ts src/a.ts",
            CLAIMED,
        ),
        // The copy is another one now.
        (
            "ok cp src/a.ts /tmp/a.ts; sed -i 's/a/b/' src/a.ts; sed -i 's/a/c/' /tmp/a.ts",
            "ok cp /tmp/a.ts src/a.ts",
            CLAIMED,
        ),
        // It is not known whether it came back, or it did not.
        (
            "ok cp src/a.ts /tmp/a.ts; sed -i 's/a/b/' src/a.ts",
            "ok cp /tmp/a.ts src/a.ts 2>/dev/null; true",
            NOT_KNOWN,
        ),
        (
            "ok cp src/a.ts /tmp/a.ts; sed -i 's/a/b/' src/a.ts",
            "ok test -f /tmp/a.ts && cp /tmp/a.ts src/a.ts; true",
            NOT_KNOWN,
        ),
        (
            "ok cp src/a.ts /tmp/a.ts; sed -i 's/a/b/' src/a.ts",
            "failed cp /tmp/a.ts src/a.ts => cp: /tmp/a.ts: No such file or directory",
            CLAIMED,
        ),
        (
            "ok cp src/a.ts /tmp/a.ts; sed -i 's/a/b/' src/a.ts",
            "failed npm test && cp /tmp/a.ts src/a.ts =>  Tests  1 failed | 4 passed (5)",
            CLAIMED,
        ),
        (
            "ok cp src/a.ts /tmp/a.ts; sed -i 's/a/b/' src/a.ts",
            "ok npm test || cp /tmp/a.ts src/a.ts =>  Tests  1 failed | 4 passed (5)",
            "a later one failed (`npm test || cp /tmp/a.ts src/a.ts`) on code that was changed back since",
        ),
        // The copy failed too.
        (
            "ok cp src/a.ts /tmp/a.ts; sed -i 's/a/b/' src/a.ts",
            "failed npm test || cp /tmp/a.ts src/a.ts =>  Tests  1 failed | 4 passed (5)",
            "a later one failed (`npm test || cp /tmp/a.ts src/a.ts`), and the record does not show on which changes",
        ),
    ]);
}

#[test]
fn a_file_that_git_puts_back() {
    let commit = "git add -A && git commit -qm x";
    check_put_back(&[
        (
            &format!("ok {commit} && sed -i 's/a/b/' src/a.ts"),
            "ok git checkout -- src/a.ts",
            BACK,
        ),
        (
            &format!("ok {commit} && sed -i 's/a/b/' src/a.ts src/b.ts"),
            "ok git restore .",
            BACK,
        ),
        (
            &format!("ok {commit} && sed -i 's/a/b/' src/a.ts"),
            "ok git reset --hard HEAD",
            BACK,
        ),
        (
            &format!("ok {commit} && git checkout HEAD~1 -- src/a.ts"),
            "ok git checkout HEAD -- src/a.ts",
            BACK,
        ),
        (
            "ok git commit -am x; sed -i 's/a/b/' src/a.ts => [main 1a2b3c4] x",
            "ok git checkout src/a.ts",
            BACK,
        ),
        (
            "ok git add src/a.ts; sed -i 's/a/b/' src/a.ts",
            "ok git checkout src/a.ts",
            BACK,
        ),
        // git had it before the session changed it: that is not at the end.
        (
            "ok sed -i 's/a/b/' src/a.ts",
            "ok git checkout -- src/a.ts",
            NOT_KNOWN,
        ),
        (
            "ok git add src/a.ts; sed -i 's/a/b/' src/a.ts",
            "ok git checkout HEAD -- src/a.ts",
            NOT_KNOWN,
        ),
        (
            "ok git add src/a.ts; git reset -q; sed -i 's/a/b/' src/a.ts",
            "ok git checkout -- src/a.ts",
            NOT_KNOWN,
        ),
        (
            "ok git add src/b.ts; sed -i 's/a/b/' src/a.ts",
            "ok git checkout -- src/a.ts",
            NOT_KNOWN,
        ),
        // The commit may not have been made.
        (
            "ok git commit -am x; sed -i 's/a/b/' src/a.ts => eslint found 1 error",
            "ok git checkout HEAD -- src/a.ts",
            NOT_KNOWN,
        ),
        (
            &format!("ok {commit} && sed -i 's/a/b/' src/a.ts"),
            "failed git checkout -- src/a.ts => fatal: Unable to create '/repo/app/.git/index.lock': File exists.",
            NOT_KNOWN,
        ),
        // git does not have the new file, and leaves it.
        (
            &format!("ok {commit} && echo x > src/c.ts"),
            "ok git checkout .",
            CLAIMED,
        ),
    ]);
}

#[test]
fn a_part_that_was_put_away_or_patched() {
    check_put_back(&[
        ("ok git stash push src/a.ts", "ok git stash pop", BACK),
        (
            "ok git stash push src/a.ts",
            "ok git stash pop; true",
            NOT_KNOWN,
        ),
        // What is staged fails, or something else that the record does not have.
        ("ok git stash push -k -u", "ok git stash pop", NOT_KNOWN),
        (
            "ok git stash push -- package-lock.json",
            "ok git stash pop",
            NOT_KNOWN,
        ),
        (
            "ok git diff src > /tmp/fix.patch && git checkout -- src",
            "ok git apply /tmp/fix.patch",
            NOT_KNOWN,
        ),
        (
            "ok git apply -R /tmp/fix.patch",
            "ok git apply /tmp/fix.patch",
            NOT_KNOWN,
        ),
        (
            "ok git apply /tmp/fix.patch",
            "ok git apply /tmp/more.patch",
            CLAIMED,
        ),
    ]);
    let without = "ok git stash push src/a.ts && npm test; git stash pop => \
                    Tests  1 failed | 4 passed (5)\nDropped refs/stash@{0} (8a7c1d2e3f)";
    check(&[
        (
            &["edit src/a.ts", "ok npm test", without],
            "a later one failed (`git stash push src/a.ts && npm test; git stash pop`) on code \
             that was changed back since",
        ),
        // Nothing shows that it passes with the fix.
        (&["edit src/a.ts", without], CLAIMED),
    ]);
}

#[test]
fn an_edit_that_is_turned_around() {
    check_put_back(&[
        ("edit src/a.ts => a to b", "edit src/a.ts => b to a", BACK),
        ("edit src/b.ts => a to b", "edit src/b.ts => b to a", BACK),
        // Another place, another file, or only a part.
        (
            "edit src/a.ts => a to b",
            "edit src/a.ts => c to a",
            CLAIMED,
        ),
        (
            "edit src/a.ts => a to b",
            "edit src/b.ts => b to a",
            CLAIMED,
        ),
        // There can have been more of the second text.
        (
            "ok sed -i 's/a/b/' src/a.ts",
            "ok sed -i 's/b/a/' src/a.ts",
            NOT_KNOWN,
        ),
        // A command and an edit tool.
        (
            "ok sed -i 's/a + 1/a - 1/' src/a.ts",
            "edit src/a.ts => let b = a - 1; to let b = a + 1;",
            NOT_KNOWN,
        ),
        (
            "edit src/a.ts => let b = a + 1; to let b = a - 1;",
            "ok perl -pi -e 's/\\Qa - 1\\E/a + 1/' src/a.ts",
            NOT_KNOWN,
        ),
        (
            "ok sed -i 's/a + 1/a - 1/' src/a.ts",
            "edit src/a.ts => let b = a - 1; to let b = a + 2;",
            CLAIMED,
        ),
    ]);
    let fix = "edit src/a.ts => a to b";
    let without = "edit src/a.ts => b to a";
    check(&[
        // The tests fail without the fix.
        (&[fix, "ok npm test", without, FAILED, fix], BACK),
        (
            &["edit src/b.ts", without, FAILED, fix, "ok npm test"],
            PASSED,
        ),
        (&[fix, without, FAILED, fix], CLAIMED),
    ]);
}

#[test]
fn what_ran_in_between_says_something() {
    let broken = "ok cp src/a.ts /tmp/a.ts; sed -i 's/a/b/' src/a.ts";
    let back = "ok cp /tmp/a.ts src/a.ts";
    let one = "ok npx vitest run a.test.ts";
    check(&[
        // No run shows that the work passes.
        (&["edit src/a.ts", broken, FAILED, back], CLAIMED),
        (&["edit src/a.ts", one, broken, FAILED, back], CLAIMED),
        (
            &["edit src/a.ts", broken, FAILED, back, "ok npm test"],
            PASSED,
        ),
        // What came after it was not tested.
        (
            &[
                "edit src/a.ts",
                "ok npm test",
                broken,
                FAILED,
                back,
                "edit src/b.ts",
            ],
            EDITED,
        ),
        // It fails again when it is back.
        (
            &["edit src/a.ts", "ok npm test", broken, FAILED, back, FAILED],
            CLAIMED,
        ),
        // Other tests failed, and they never passed.
        (
            &[
                "edit src/a.ts",
                "ok npm run test:unit",
                broken,
                "failed npm run test:e2e",
                back,
            ],
            CLAIMED,
        ),
        (
            &[
                "edit src/a.ts",
                broken,
                "failed npm run test:e2e",
                back,
                "ok npm run test:unit",
            ],
            "A failing test run was not run again",
        ),
        // They can have, or the session changed more before they failed.
        (
            &["edit src/a.ts", one, broken, "failed npx vitest run a.test.ts --bail=1", back],
            "a later one failed (`npx vitest run a.test.ts --bail=1`) on code that was changed back since",
        ),
        (
            &["edit src/a.ts", "ok npm test", "edit src/b.ts", broken, FAILED, back],
            CLAIMED,
        ),
    ]);
}

/// git put the file back, or can have, and then the same change is made again:
/// what ran before that ran on what is there now.
#[test]
fn a_change_that_is_made_again() {
    let (edit, other) = ("edit src/a.ts => a to b", "edit src/a.ts => a to c");
    let restore = "ok git checkout -- src";
    check(&[
        (&[edit, "ok npm test", restore, FAILED, edit], BACK),
        (&[edit, "ok npm test", restore, FAILED, other], CLAIMED),
        (&[edit, FAILED, restore, "ok npm test", edit], EDITED),
        // It is not known whether git had the first one.
        (
            &[
                "ok sed -i 's/a/b/' src/a.ts",
                "ok npm test",
                "ok git reset -q --hard HEAD",
                FAILED,
                "ok sed -i 's/a/b/' src/a.ts",
            ],
            NOT_KNOWN,
        ),
    ]);
}

/// A pass on code that is not there at the end is none.
#[test]
fn a_run_that_passed_before_the_code_was_put_back() {
    let broken = "ok cp src/a.ts /tmp/a.ts; sed -i 's/a/b/' src/a.ts";
    let back = "ok cp /tmp/a.ts src/a.ts";
    let (more, less) = ("edit src/b.ts => a to b", "edit src/b.ts => b to a");
    check(&[
        (
            &["edit src/a.ts", broken, "ok npm test", back],
            "what `sed -i s/a/b/ src/a.ts` may have changed was changed back after it",
        ),
        (&["edit src/a.ts", more, "ok npm test", less], EDITED),
        // It passed before too, and that run is the last one of the work.
        (
            &["edit src/a.ts", "ok npm test", broken, "ok npm test", back],
            "`sed -i s/a/b/ src/a.ts` ran after it, and what it may have changed was changed back",
        ),
        (
            &["edit src/a.ts", "ok npm test", more, "ok npm test", less],
            "`src/b.ts` was edited after it and changed back since",
        ),
        // Nothing ran in between.
        (
            &["edit src/a.ts", "ok npm test", more, less],
            "`src/b.ts` was edited after it and changed back since",
        ),
        (
            &["edit src/a.ts", "ok npm test", more, less, "ok npm test"],
            PASSED,
        ),
        // Only some of the tests ran again.
        (
            &[
                "edit src/a.ts",
                "ok npm test",
                more,
                less,
                "ok npx vitest run a.test.ts",
            ],
            "the record shows only selected tests after `src/b.ts` was changed back",
        ),
        (
            &[
                "edit src/a.ts",
                "ok npm test",
                broken,
                back,
                "ok npx vitest run a.test.ts",
            ],
            "the record shows only selected tests after what `sed -i s/a/b/ src/a.ts` may have changed was changed back",
        ),
    ]);
}

/// It is no flag that a file was edited after the tests when something can have
/// undone that since.
#[test]
fn an_edit_that_can_be_undone() {
    let after = |steps: &[&str]| {
        let tested = ["edit src/a.ts", "ok npm test"];
        says(&[&tested[..], steps].concat())
    };
    let edited = "edit src/b.ts => let b = a + 1; to let b = a - 1;";
    let committed = "ok git commit -am x => [main 1a2b3c4] x";
    for (steps, expected) in [
        (
            &[edited, "ok git checkout -- src/b.ts"][..],
            "`git checkout -- src/b.ts` ran after it and may have changed files",
        ),
        (
            &[edited, "ok git checkout -- src"],
            "`src/b.ts` was edited after it",
        ),
        (
            &[edited, "ok git reset --hard main"],
            "`src/b.ts` was edited after it",
        ),
        (&[edited, "ok git checkout -- src/c.ts"], EDITED),
        (&[edited, "ok git checkout main"], EDITED),
        (&["ok git checkout -- src/b.ts", edited], EDITED),
        (
            &[edited, "ok git stash"],
            "changes may have been put away (`git stash`), and the record does not show that they were brought back",
        ),
        (&[edited, "ok git stash", "ok git stash pop"], EDITED),
        (
            &[edited, committed, "edit src/c.ts", "ok git stash"],
            EDITED,
        ),
        (
            &[edited, "ok sed -i 's/a - 1/a + 1/' src/b.ts"],
            "`sed -i s/a - 1/a + 1/ src/b.ts` ran after it and may have changed files",
        ),
        (
            &["ok sed -i 's/a - 1/a + 1/' src/b.ts", edited],
            "`src/b.ts` was edited after it",
        ),
    ] {
        assert_eq!(after(steps), expected, "{steps:?}");
    }
    // It takes back what was there when the tests ran.
    let back = "edit src/a.ts => b to a";
    let after = |steps: &[&str]| {
        let tested = ["edit src/a.ts => a to b", "ok npm test", back];
        says(&[&tested[..], steps].concat())
    };
    assert_eq!(after(&[]), EDITED);
    assert_eq!(
        after(&["ok git stash"]),
        "changes may have been put away (`git stash`), and the record does not show that they were brought back"
    );
    let sed = "ok sed -i 's/a - 1/a + 1/' src/b.ts";
    assert_eq!(says(&[sed, "ok npm test", edited]), EDITED);
}

/// A new test failed, and was taken out again: that shows no break of the code
/// that was put back, but something that is wrong with the work.
#[test]
fn tests_that_are_taken_out_again() {
    let start = [
        "edit src/a.ts",
        "ok npm test && git add -A && git commit -m x",
    ];
    let added = "edit test/a.test.ts => it('a', f) to it('a', f)\nit('b', g)";
    let changed = "edit test/a.test.ts => it('a', f) to it('a', g)";
    let back = "ok git checkout -- test/a.test.ts";
    let taken_out =
        "an earlier one failed (`npm test`), and tests that it ran were taken out since";
    // With other lines around them.
    let elsewhere = "edit test/a.test.ts => it('c', f)\nit('b', g) to it('c', f)";
    let can_be_out =
        "an earlier one failed (`npm test`), and tests that it ran may have been taken out since";
    for (steps, expected) in [
        (&[added, FAILED, back][..], CLAIMED),
        (&[added, FAILED, "ok git restore ."], CLAIMED),
        (
            &[
                added,
                FAILED,
                "edit test/a.test.ts => it('a', f)\nit('b', g) to it('a', f)",
            ],
            CLAIMED,
        ),
        (&["ok cat >> test/a.test.ts", FAILED, back], BACK),
        (&["ok cat > test/a.test.ts", FAILED, back], CLAIMED),
        (&[added, FAILED, back, "ok npm test"], taken_out),
        (
            &[
                added,
                FAILED,
                "edit test/a.test.ts => it('a', f)\nit('b', g) to it('a', f)",
                "ok npm test",
            ],
            taken_out,
        ),
        (
            &[added, "ok echo x > notes.md", FAILED, back, "ok npm test"],
            taken_out,
        ),
        (&[added, FAILED, elsewhere, "ok npm test"], can_be_out),
        (
            &[
                "ok echo \"it('b', g)\" >> test/a.test.ts",
                FAILED,
                "ok sed -i \"/it('b', g)/d\" test/a.test.ts",
                "ok npm test",
            ],
            "`sed -i /it('b', g)/d test/a.test.ts` ran after a failed one and may have removed tests",
        ),
        // It was there before.
        (&[changed, FAILED, back], BACK),
        (&[changed, FAILED, back, "ok npm test"], PASSED),
    ] {
        let steps = [&start[..], steps].concat();
        check(&[(&steps, expected)]);
    }
}
