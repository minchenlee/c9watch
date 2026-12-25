//! What the card says when a project has more than one test suite, and not all
//! that the session ran passed again after the last edit. The steps are those
//! of `review_work_tests.rs`.

use super::work::{check, says, PASSED};

/// What a run after an edit is to one before it.
enum Now {
    /// Enough: it has the tests of the first one.
    Again,
    /// It has not.
    Not,
    /// It is the same tool or script, and has not.
    OtherWay,
}
use Now::*;

/// Checks what the card says when the first run passed, `file` was edited, and
/// then only the second one passed.
fn check_after_edit(file: &str, rows: &[(&str, &str, Now)]) {
    let edited = format!("edit {file}");
    let wrong = rows.iter().filter_map(|(first, second, now)| {
        let before = format!("ok {first}");
        let after = format!("ok {second}");
        let said = says(&[&edited, &before, &edited, &after]);
        let first = first.split(" => ").next().unwrap_or(first);
        let first = first.trim_start_matches("cd e2e && ");
        let way = match now {
            Again => None,
            Not => Some(""),
            OtherWay => Some(" in the same way"),
        };
        let expected = way.map_or(PASSED.to_string(), |way| {
            format!("`{first}` did not run again{way} after `{file}` was edited")
        });
        (said != expected)
            .then(|| format!("{first} > {second}\n  says: {said}\n  not:  {expected}"))
    });
    let wrong: Vec<String> = wrong.collect();
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// A script for checks can show the tests that it runs only when they fail.
#[test]
fn a_check_that_passed_and_shows_no_tests() {
    let failed =
        "failed npm run verify =>  Test Files  1 failed (1)\n      Tests  1 failed | 5 passed (6)";
    check(&[
        (
            &[
                "edit src/a.ts",
                failed,
                "edit src/a.ts",
                "ok npm run verify",
            ],
            PASSED,
        ),
        (
            &[
                "edit src/a.ts",
                failed,
                "edit src/a.ts",
                "ok npm run verify",
                "ok npm test",
            ],
            PASSED,
        ),
        (
            &[
                "edit src/a.ts",
                failed,
                "ok npm run verify",
                "edit src/a.ts",
                "ok npm run check",
            ],
            "`src/a.ts` was edited after it, and the record does not show whether `npm run check` tested that",
        ),
        // A linter says `1 error` as Bun does.
        (
            &[
                "edit src/a.ts",
                "failed npm run lint => 1 error",
                "ok npm run lint -- --fix",
                "ok npm run lint",
                "ok npm test",
            ],
            PASSED,
        ),
    ]);
}

#[test]
fn each_suite_has_to_pass_again() {
    let vitest = "npm test => > app@1.0.0 test\n> vitest run\n\n Test Files  4 passed (4)\n      Tests  51 passed (51)";
    let e2e = "npm run test:e2e => Running 3 tests using 1 worker\n\n  3 passed (7.3s)";
    let jest = "npm test => > app@1.0.0 test\n> jest\n\nTest Suites: 4 passed, 4 total\nTests:       20 passed, 20 total";
    check_after_edit(
        "src/a.ts",
        &[
            ("npx vitest run", "npx vitest run", Again),
            ("npx vitest run", "npx playwright test", Not),
            ("npx playwright test", "npx vitest run", Not),
            ("cd e2e && npx playwright test", "npx vitest run", Not),
            ("bun test", "npx vitest run", Not),
            // What a script runs shows in its output, or not.
            ("npx vitest run", vitest, Again),
            ("npx vitest run", jest, Not),
            (vitest, "npx vitest run", Again),
            ("npx vitest run", "npm test", Again),
            ("npx playwright test", "npm test", Not),
            // By the names of the scripts.
            ("npm test", "npm run test:ci", Again),
            ("npm run test:unit", "npm test", Again),
            ("npm run test:integration", "npm test", Not),
            ("npm run test:cards", "npm test", Not),
            (e2e, "npx playwright test", Again),
            ("make e2e", "make test", Not),
            ("node e2e/run.mjs", "npm test", Not),
            // The settings that they run with.
            (
                "npx vitest run --config vitest.config.ts",
                "npx vitest run",
                Again,
            ),
            (
                "npx vitest run --config e2e.config.ts",
                "npx vitest run",
                OtherWay,
            ),
            (
                "npx vitest run",
                "npx vitest run --config e2e.config.ts",
                OtherWay,
            ),
            ("npx vitest run --coverage", "npx vitest run", Again),
            ("CI=1 npx vitest run", "npx vitest run", Again),
            // The folders.
            ("node --test test/a.test.js", "node --test test", Again),
            ("node --test integration", "node --test test", OtherWay),
            ("npx vitest run -t login", "npx vitest run", Again),
        ],
    );
    check_after_edit(
        "a.py",
        &[
            ("pytest", "python3 -m unittest", Not),
            ("python3 -m unittest", "pytest", Again),
            ("tox", "pytest", Not),
            ("pytest", "tox", Again),
            ("pytest --runslow", "pytest", OtherWay),
            ("pytest", "pytest --runslow", Again),
            ("pytest -m slow", "pytest", OtherWay),
            ("pytest -m 'not slow'", "pytest", Again),
            ("pytest -k login", "pytest -q", Again),
            ("DATABASE_URL=postgres://x pytest", "pytest", OtherWay),
            ("pytest", "DATABASE_URL=postgres://x pytest", Again),
            ("PYTHONWARNINGS=error pytest", "pytest", Again),
            ("pytest tests/integration", "pytest tests", Again),
            ("pytest tests/integration", "pytest", Again),
            ("python3 -m unittest discover -s checks", "pytest", Not),
            // A check whose output shows tests.
            ("make checks => Ran 9 tests in 0.120s\n\nOK", "pytest", Not),
        ],
    );
    check_after_edit(
        "src/a.rs",
        &[
            ("cargo nextest run", "cargo test", Again),
            ("cargo test", "cargo nextest run", Not),
            ("cargo test -- --ignored", "cargo test", OtherWay),
            ("cargo test --all-features", "cargo test", OtherWay),
            ("cargo test", "cargo test --all-features", Again),
            ("cargo test", "cargo test --release", Again),
            ("cargo +1.95.0 test", "cargo test", Again),
        ],
    );
    check_after_edit(
        "a.go",
        &[
            ("go test -tags integration ./...", "go test ./...", OtherWay),
            ("go test -race ./...", "go test ./...", Again),
        ],
    );
    check_after_edit(
        "src/main/java/A.java",
        &[
            ("mvn verify", "mvn test", OtherWay),
            ("mvn test", "mvn verify", Again),
            ("./gradlew integrationTest", "./gradlew test", OtherWay),
            ("./gradlew test", "./gradlew build", Again),
        ],
    );
}

#[test]
fn a_suite_that_is_about_the_file() {
    let both = |steps: &[&str]| {
        let before = [
            "edit src/a.ts",
            "ok npx vitest run",
            "ok npx playwright test",
        ];
        says(&[&before[..], steps].concat())
    };
    let not_again =
        |run: &str, file: &str| format!("`{run}` did not run again after `{file}` was edited");
    for (file, run, missing) in [
        ("src/a.ts", "npx vitest run", Some("npx playwright test")),
        ("e2e/a.spec.ts", "npx playwright test", None),
        ("src/a.test.ts", "npx vitest run", None),
        ("src/browser/a.test.ts", "npx vitest run", None),
        (
            "src/browser/a.test.ts",
            "npx playwright test",
            Some("npx vitest run"),
        ),
        (
            "tests/login.spec.ts",
            "npx vitest run",
            Some("npx playwright test"),
        ),
    ] {
        let (edited, ran) = (format!("edit {file}"), format!("ok {run}"));
        let expected = missing.map_or(PASSED.to_string(), |missing| not_again(missing, file));
        assert_eq!(both(&[&edited, &ran]), expected, "{file} {run}");
    }
    check(&[
        // The tests in another language say nothing about it.
        (
            &[
                "edit a.py",
                "edit src/a.ts",
                "ok pytest",
                "ok npx vitest run",
                "edit src/a.ts",
                "ok npx vitest run",
            ],
            PASSED,
        ),
        (
            &[
                "edit a.py",
                "edit src/a.ts",
                "ok pytest",
                "ok npx vitest run",
                "edit package.json",
                "ok npx vitest run",
            ],
            PASSED,
        ),
        (
            &[
                "edit a.py",
                "edit src/a.ts",
                "ok pytest",
                "ok npx vitest run",
                "edit package.json",
                "ok pytest",
            ],
            "the record shows no JavaScript tests after `package.json` was edited",
        ),
        // Those of another app, and of this one.
        (
            &[
                "edit apps/web/src/a.ts",
                "ok cd apps/admin && npx playwright test",
                "edit apps/web/src/a.ts",
                "ok cd apps/web && npx vitest run",
            ],
            PASSED,
        ),
        (
            &[
                "edit apps/web/src/a.ts",
                "ok cd apps/web-e2e && npx playwright test",
                "edit apps/web/src/a.ts",
                "ok cd apps/web && npx vitest run",
            ],
            "`npx playwright test` did not run again after `apps/web/src/a.ts` was edited",
        ),
        (
            &[
                "edit web/a.ts",
                "edit api/a.ts",
                "ok npm run test:web",
                "ok npm run test:api",
                "edit web/a.ts",
                "ok npm run test:web",
            ],
            PASSED,
        ),
    ]);
}

#[test]
fn a_suite_that_ran_on_other_code() {
    let away = "ok git stash => Saved working directory and index state WIP on main: 1a2b3c4 x";
    let back = "ok git stash pop => Dropped refs/stash@{0} (1a2b3c4d)";
    check(&[
        // Only while the change was put away, and only while it was broken.
        (
            &[
                "edit src/a.ts",
                "ok npx vitest run",
                away,
                "ok npx playwright test",
                back,
                "ok npx vitest run",
            ],
            "`npx playwright test` did not run on the code as it is now",
        ),
        (
            &[
                "edit src/a.ts",
                "ok npx vitest run",
                away,
                "ok npx vitest run",
                back,
                "ok npx vitest run",
            ],
            PASSED,
        ),
        (
            &[
                "edit src/a.ts => a to b",
                "ok npx vitest run",
                "edit src/a.ts => b to X",
                "ok npx playwright test",
                "edit src/a.ts => X to b",
                "ok npx vitest run",
            ],
            "`npx playwright test` did not run on the code as it is now",
        ),
        // Both ran before it was broken, and it is as it was then.
        (
            &[
                "edit src/a.ts => a to b",
                "ok npx vitest run",
                "ok npx playwright test",
                "edit src/a.ts => b to X",
                "edit src/a.ts => X to b",
                "ok npx vitest run",
            ],
            PASSED,
        ),
        // Tests that were there only for a while, and some that are not of the
        // project.
        (
            &[
                "edit src/a.ts",
                "ok npx vitest run",
                "new tmp.test.mjs",
                "ok node --test tmp.test.mjs",
                "ok rm tmp.test.mjs",
                "edit src/a.ts",
                "ok npx vitest run",
            ],
            PASSED,
        ),
        (
            &[
                "edit src/a.ts",
                "ok npx vitest run",
                "ok node --test /tmp/x/a.test.mjs",
                "edit src/a.ts",
                "ok npx vitest run",
            ],
            PASSED,
        ),
        (
            &[
                "edit src/a.ts",
                "ok npx vitest run",
                "new checks/a.test.mjs",
                "ok node --test checks/a.test.mjs",
                "edit src/a.ts",
                "ok npx vitest run",
            ],
            "`node --test checks/a.test.mjs` did not run again after `src/a.ts` was edited",
        ),
    ]);
}

/// The words of a run can say that it has all tests, and the settings of the
/// project leave some out.
#[test]
fn a_run_with_fewer_tests_than_a_part_of_it() {
    let pytest = |words: &str, passed: u32, failed: u32| {
        let (how, more) = match failed {
            0 => ("ok", String::new()),
            _ => ("failed", format!("{failed} failed, ")),
        };
        format!("{how} {words} => ====== {more}{passed} passed in 0.03s ======")
    };
    let after = |steps: &[&str]| {
        let edited = ["edit a.py", steps[0], "edit a.py"];
        says(&[&edited[..], &steps[1..]].concat())
    };
    let two = "pytest tests checks";
    let not_again =
        "`pytest tests checks` did not run again in the same way after `a.py` was edited";
    let fewer =
        "an earlier one failed (`pytest tests checks`), and fewer tests ran when it was run again";
    for (first, then, expected) in [
        (pytest(two, 5, 0), vec![pytest("pytest", 3, 0)], not_again),
        (pytest(two, 5, 0), vec![pytest("pytest", 5, 0)], PASSED),
        (pytest(two, 4, 1), vec![pytest("pytest", 3, 0)], fewer),
        (pytest(two, 4, 1), vec![pytest("pytest", 5, 0)], PASSED),
        (
            pytest(two, 4, 1),
            vec![pytest("pytest tests", 3, 0), pytest("pytest checks", 2, 0)],
            PASSED,
        ),
        // Tests that were taken out while they passed.
        (pytest("pytest", 5, 0), vec![pytest("pytest", 4, 0)], PASSED),
    ] {
        let mut steps = vec![first.as_str()];
        steps.extend(then.iter().map(String::as_str));
        assert_eq!(after(&steps), expected, "{steps:?}");
    }
    // The one with the most tests counts.
    let steps = [
        "edit a.py",
        &pytest(two, 3, 0),
        "edit a.py",
        &pytest(two, 8, 0),
        "edit a.py",
        &pytest("pytest", 6, 0),
    ];
    assert_eq!(says(&steps), not_again);
}

/// `npm test && npm run test:e2e` with a summary of each: the one that did not
/// run again is named, and not the other.
#[test]
fn two_suites_in_one_command() {
    let units = "\u{2714} a Tests  48 passed (48)";
    let units = units.replace("\u{2714} a", "     ");
    let pages = "  3 passed (6.2s)";
    let both = format!("ok npm test && npm run test:e2e => {units}\n{pages}");
    let (unit, page) = (
        format!("ok npm test => {units}"),
        format!("ok npm run test:e2e => {pages}"),
    );
    let after = |steps: &[&str]| {
        says(&[&["edit src/a.ts", both.as_str(), "edit src/a.ts"], steps].concat())
    };
    assert_eq!(after(&[&both]), PASSED);
    assert_eq!(after(&[&unit, &page]), PASSED);
    assert_eq!(after(&[&page, &unit]), PASSED);
    assert_eq!(
        after(&[&unit]),
        "`npm run test:e2e` did not run again after `src/a.ts` was edited"
    );
    assert_eq!(
        after(&[&page]),
        "the record shows only the tests of `test:e2e` after `src/a.ts` was edited"
    );
}

/// Runs that are for some of the tests by their own words say so.
#[test]
fn a_run_of_some_suites() {
    for (file, first, second, expected) in [
        (
            "src/a.ts",
            "ok npm run test:unit",
            "ok npm run test:e2e",
            "the record shows only the tests of `test:e2e` after `src/a.ts` was edited",
        ),
        (
            "src/a.ts",
            "ok npx vitest run test/e2e",
            "ok npx vitest run test/unit",
            "the record shows only selected tests after `src/a.ts` was edited",
        ),
        (
            "a.py",
            "ok pytest tests/integration",
            "ok pytest tests/unit",
            "the record shows only selected tests after `a.py` was edited",
        ),
    ] {
        let edited = format!("edit {file}");
        assert_eq!(says(&[&edited, first, &edited, second]), expected);
    }
}
