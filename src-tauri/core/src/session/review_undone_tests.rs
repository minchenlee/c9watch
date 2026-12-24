//! What the card says when something was changed and put back. The steps are
//! those of `review_work_tests.rs`.

use super::work::{check, CLAIMED, PASSED};

const FAILED: &str = "failed npm test =>  Tests  1 failed | 4 passed (5)";
const EDITED: &str =
    "Edited files after the last passing test run, and the tests were not run again";
/// It is not known whether the file is as it was.
const NOT_KNOWN: &str =
    "one after it failed (`npm test`), and the record does not show on which changes";

/// What the card says when it has nothing to say about the tests.
const NOTHING: &str = "No flags. The rules cover failing or missing test runs, test changes, \
                       sensitive paths and dangerous commands; no flag is not a pass";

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
            PASSED,
        ),
        (
            "ok mkdir -p /tmp/kept; cp -p src/a.ts src/b.ts /tmp/kept/; sed -i 's/a/b/' src/a.ts",
            "ok cp /tmp/kept/a.ts src/ && git diff --stat",
            PASSED,
        ),
        (
            "ok cp src/a.ts{,.keep}; echo x > src/a.ts",
            "ok mv src/a.ts.keep src/a.ts",
            PASSED,
        ),
        (
            "ok sed -i.bak 's/a/b/' src/a.ts",
            "ok mv src/a.ts.bak src/a.ts",
            PASSED,
        ),
        (
            "ok mv src/a.ts /tmp/a.ts",
            "ok mv /tmp/a.ts src/a.ts",
            PASSED,
        ),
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
            "failed npm test || cp /tmp/a.ts src/a.ts =>  Tests  1 failed | 4 passed (5)",
            PASSED,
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
            PASSED,
        ),
        (
            &format!("ok {commit} && sed -i 's/a/b/' src/a.ts src/b.ts"),
            "ok git restore .",
            PASSED,
        ),
        (
            &format!("ok {commit} && sed -i 's/a/b/' src/a.ts"),
            "ok git reset --hard HEAD",
            PASSED,
        ),
        (
            &format!("ok {commit} && git checkout HEAD~1 -- src/a.ts"),
            "ok git checkout HEAD -- src/a.ts",
            PASSED,
        ),
        (
            "ok git commit -am x; sed -i 's/a/b/' src/a.ts => [main 1a2b3c4] x",
            "ok git checkout src/a.ts",
            PASSED,
        ),
        (
            "ok git add src/a.ts; sed -i 's/a/b/' src/a.ts",
            "ok git checkout src/a.ts",
            PASSED,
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
        ("ok git stash push src/a.ts", "ok git stash pop", PASSED),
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
        (&["edit src/a.ts", "ok npm test", without], PASSED),
        // Nothing shows that it passes with the fix.
        (&["edit src/a.ts", without], CLAIMED),
    ]);
}

#[test]
fn an_edit_that_is_turned_around() {
    check_put_back(&[
        ("edit src/a.ts => a to b", "edit src/a.ts => b to a", PASSED),
        ("edit src/b.ts => a to b", "edit src/b.ts => b to a", PASSED),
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
    ]);
    let fix = "edit src/a.ts => a to b";
    let without = "edit src/a.ts => b to a";
    check(&[
        // The tests fail without the fix.
        (&[fix, "ok npm test", without, FAILED, fix], PASSED),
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
        // A pass on the broken code is none.
        (&["edit src/a.ts", broken, "ok npm test", back], NOTHING),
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
    ]);
}
