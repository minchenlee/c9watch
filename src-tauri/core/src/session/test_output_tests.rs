use super::*;

/// A run of a real tool on a small project, from
/// `tests/fixtures/test-output`.
pub(crate) struct Recorded {
    /// The file, and the place in it.
    pub name: String,
    pub command: String,
    pub code: i64,
    pub none_ran: bool,
    pub output: String,
}

pub(crate) fn recorded() -> Vec<Recorded> {
    let folder = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/test-output");
    let mut files: Vec<_> = std::fs::read_dir(folder)
        .unwrap()
        .map(|file| file.unwrap().path())
        .filter(|file| file.extension().is_some_and(|extension| extension == "txt"))
        .collect();
    files.sort();
    let mut out = Vec::new();
    for file in files {
        let text = std::fs::read_to_string(&file).unwrap();
        let name = file.file_stem().unwrap().to_string_lossy();
        // `######## exit 1, no test ran: npx jest`
        for (at, run) in text.split("######## exit ").skip(1).enumerate() {
            let (head, output) = run.split_once('\n').unwrap();
            let (end, command) = head.split_once(": ").unwrap();
            out.push(Recorded {
                name: format!("{name} {}", at + 1),
                command: command.to_string(),
                code: end.split(',').next().unwrap().parse().unwrap(),
                none_ran: end.ends_with("no test ran"),
                output: output.trim_end().to_string(),
            });
        }
    }
    assert!(out.len() > 150, "{} runs", out.len());
    out
}

fn run(runner: Runner, view: View) -> Run {
    Run {
        kind: if runner.is_check() {
            CheckKind::Check
        } else {
            CheckKind::Test
        },
        runner,
        view,
        times: 1,
        coverage: false,
        goes_on: false,
        strict: false,
        words: Vec::new(),
        folders: Vec::new(),
        others: (false, false),
    }
}

/// What `text`, printed by one run, says.
fn said(runner: Runner, view: View, text: &str) -> Option<Said> {
    read(&clean_lines(text), &[run(runner, view)]).remove(0)
}

fn passed(line: &str) -> Option<Said> {
    Some(Said::Passed(Some(line.to_string())))
}

fn unclear(line: &str) -> Option<Said> {
    Some(Said::Unclear(line.to_string()))
}

fn failed_by(by: By, line: &str) -> Option<Said> {
    Some(Said::Failed {
        line: line.to_string(),
        by,
        then_passed: false,
    })
}

fn failed(line: &str) -> Option<Said> {
    failed_by(By::Tests, line)
}

/// A failure, and a pass of other tests after it.
fn failed_before_a_pass(by: By, line: &str) -> Option<Said> {
    Some(Said::Failed {
        line: line.to_string(),
        by,
        then_passed: true,
    })
}

#[test]
fn colors_and_rewritten_lines_are_read_as_the_person_sees_them() {
    let text = "\u{1b}[1m\u{1b}[32m✓\u{1b}[39m a.test.ts\u{1b}[22m  \r\n 10%\r 50%\rdone\r\n\
                \u{1b}]8;;https://example.com\u{7}link\u{1b}]8;;\u{7}\u{1b}[K\n";
    assert_eq!(clean_lines(text), ["✓ a.test.ts", "done", "link", ""]);
}

#[test]
fn a_summary_gives_the_result() {
    let whole = View::default;
    for (runner, text, expected) in [
        (
            R::Vitest,
            " Test Files  1 passed (1)\n      Tests  6 passed | 1 skipped (7)\n   Duration  271ms",
            passed("Tests 6 passed | 1 skipped (7)"),
        ),
        (
            R::Vitest,
            " Test Files  1 failed (1)\n      Tests  1 failed | 5 passed (6)\n   Duration  271ms",
            failed("Tests 1 failed | 5 passed (6)"),
        ),
        // A file that did not load has no test that failed.
        (
            R::Vitest,
            " Test Files  1 failed | 1 passed (2)\n      Tests  5 passed (5)\n   Duration  271ms",
            failed("Test Files 1 failed | 1 passed (2)"),
        ),
        (
            R::Jest,
            "Test Suites: 1 failed, 1 total\nTests:       1 failed, 5 passed, 6 total",
            failed("Tests: 1 failed, 5 passed, 6 total"),
        ),
        (
            R::Pytest,
            "==== 5 passed, 1 skipped in 0.04s ====",
            passed("5 passed, 1 skipped in 0.04s"),
        ),
        (
            R::Pytest,
            "==== 1 failed, 4 passed in 0.04s ====",
            failed("1 failed, 4 passed in 0.04s"),
        ),
        (
            R::Script,
            "> app@1.0.0 test\n> jest\n\nTest Suites: 1 passed, 1 total\nTests:       3 passed, 3 total",
            passed("Tests: 3 passed, 3 total"),
        ),
        // A suite that did not load has no tests to count.
        (
            R::Jest,
            "Tests:       3 passed, 3 total",
            unclear("Tests: 3 passed, 3 total"),
        ),
        // Swift.
        (
            R::Build,
            "[9/9] Linking App\nBuild of product 'App' complete! (1.24s)",
            passed("Build of product 'App' complete! (1.24s)"),
        ),
        // Whether it ended says nothing about a summary that is not there.
        (R::Script, "> app@1.0.0 test\n> ./run.sh\n\nall good", None),
        // `npm test` that only checked the types ran no test that shows.
        (R::Script, "Found 0 errors. Watching for file changes.", None),
    ] {
        assert_eq!(said(runner, whole(), text), expected, "{text}");
    }
}

#[test]
fn a_view_that_can_hide_a_failure_gives_no_pass() {
    let ok = "test result: ok. 5 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out";
    let only = |pattern: &str| View {
        filters: vec![LineFilter {
            any_of: vec![Regex::new(pattern).unwrap()],
            invert: false,
        }],
        ..View::default()
    };
    assert_eq!(said(R::CargoTest, View::default(), ok), passed(ok));
    assert_eq!(said(R::CargoTest, only("test result"), ok), passed(ok));
    for view in [
        only("passed;.*ok|ok\\."),
        View {
            end_cut: true,
            ..View::default()
        },
        View {
            opaque: true,
            ..View::default()
        },
    ] {
        let read = said(R::CargoTest, view.clone(), ok);
        assert_eq!(read, unclear(ok), "{view:?}");
    }
    // Node says how many tests there are: none of them was cancelled.
    let node = |passed: usize| {
        let text = format!("ℹ tests 6\nℹ pass {passed}\nℹ fail 0");
        said(R::Tap, only("^ℹ (tests|pass|fail)"), &text)
    };
    assert_eq!(node(6), passed("ℹ pass 6"));
    assert_eq!(node(5), unclear("ℹ pass 5"));
    // Another test program began, and did not say how it ended.
    let begun = format!("{ok}\n     Running tests/api.rs (target/debug/deps/api-1)\n");
    assert_eq!(said(R::CargoTest, View::default(), &begun), unclear(ok));
}

#[test]
fn one_failed_test_tells_when_the_summary_is_not_there() {
    let cut = View {
        end_cut: true,
        ..View::default()
    };
    let line = "test parser::reads_a_list ... FAILED";
    assert_eq!(said(R::CargoTest, cut.clone(), line), failed(line));
    let line = "FAILED tests/test_a.py::test_login - AssertionError";
    assert_eq!(said(R::Pytest, cut.clone(), line), failed(line));
    let lines = [
        (R::Vitest, " FAIL  src/a.test.ts > menu > opens"),
        (R::Vitest, " FAIL  |unit| src/a.spec.tsx [ src/a.spec.tsx ]"),
        (R::Vitest, "⎯⎯⎯⎯⎯⎯⎯ Failed Tests 3 ⎯⎯⎯⎯⎯⎯⎯"),
        (R::Jest, "FAIL src/a.test.js (5.123 s)"),
        (R::Tap, "✖ opens the menu (8.1ms)"),
        (
            R::Swift,
            "✘ Test \"opens the menu\" failed after 0.001 seconds with 1 issue.",
        ),
        (
            R::Swift,
            "Test Case '-[AppTests.MenuTests testOpens]' failed (0.012 seconds).",
        ),
    ];
    for (tool, line) in lines {
        assert_eq!(
            said(tool, cut.clone(), line),
            failed(&shown(line)),
            "{line}"
        );
    }
    assert_eq!(said(R::Tap, cut, "✖ closes it (0.1ms) # TODO"), None);
    // `xcodebuild test -retry-tests-on-failure`: it passed the second time.
    let case =
        |test: &str, said: &str| format!("Test Case '-[AppTests {test}]' {said} (0.1 seconds).");
    let again = [case("testA", "failed"), case("testA", "passed")];
    for tool in [R::Swift, R::Xcode] {
        let said = |lines: &[String]| said(tool, View::default(), &lines.join("\n"));
        assert_eq!(said(&again), None);
        let other = case("testB", "failed");
        let lines = [&again[..], std::slice::from_ref(&other)].concat();
        assert_eq!(said(&lines), failed(&other));
        let backwards = [again[1].clone(), again[0].clone()];
        assert_eq!(said(&backwards), failed(&again[0]));
    }
    // With it, the summary is the line to show.
    let text = "test a ... FAILED\n\ntest result: FAILED. 1 passed; 1 failed; 0 ignored;";
    assert_eq!(
        said(R::CargoTest, View::default(), text),
        failed("test result: FAILED. 1 passed; 1 failed; 0 ignored;")
    );
}

#[test]
fn each_of_several_runs_gets_its_own_summary() {
    let types = "src/a.ts(1,14): error TS2322: Type 'string' is not assignable to type 'number'.";
    let ok = " Test Files  1 passed (1)\n      Tests  6 passed (6)";
    let vitest = "Tests 6 passed (6)";
    let both = |text: String, runs: [Runner; 2]| {
        read(
            &clean_lines(&text),
            &runs.map(|runner| run(runner, View::default())),
        )
    };
    // Two errors are one failed type check, and not that of `npm test`.
    assert_eq!(
        both(format!("{types}\n{types}"), [R::Script, R::Tsc]),
        [None, failed_by(By::Check, types)]
    );
    assert_eq!(
        both(format!("{ok}\n{types}\n{types}"), [R::Script, R::Tsc])[1],
        failed_by(By::Check, types)
    );
    // One summary for two runs that can both have printed it.
    assert_eq!(both(ok.to_string(), [R::Vitest, R::Vitest]), [None, None]);
    assert_eq!(both(ok.to_string(), [R::Script, R::Vitest]), [None, None]);
    // Only one can.
    assert_eq!(
        both(ok.to_string(), [R::Pytest, R::Vitest]),
        [None, passed(vitest)]
    );
    // The coverage is that of the run that measures it.
    let coverage = "FAIL Required test coverage of 90% not reached. Total coverage: 81.82%\n\
                    ==== 5 passed in 0.04s ====";
    let mut measured = run(R::Pytest, View::default());
    measured.coverage = true;
    assert_eq!(
        read(
            &clean_lines(coverage),
            &[run(R::Deno, View::default()), measured]
        ),
        [
            None,
            failed_by(
                By::Check,
                "FAIL Required test coverage of 90% not reached. Total coverage: 81.82%"
            )
        ]
    );
}

#[test]
fn the_tools_that_a_script_started() {
    let vitest = "      Tests  6 passed (6)";
    let pytest = "==== 5 passed in 0.04s ====";
    let cargo = "test result: ok. 5 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s";
    let types = "Found 0 errors.";
    let all = |lines: &[&str]| lines.join("\n");
    for (runs, text, expected) in [
        (
            &[R::Script][..],
            all(&[vitest, pytest]),
            &[R::Vitest, R::Pytest][..],
        ),
        (&[R::Script], all(&[vitest, vitest]), &[R::Vitest]),
        (&[R::Script], all(&[types, vitest]), &[R::Vitest]),
        (&[R::Script], String::new(), &[]),
        // The command names it, and `Scope` has its language.
        (&[R::Pytest], all(&[pytest]), &[]),
        // One of the two is that of the other run.
        (
            &[R::Script, R::Pytest],
            all(&[vitest, pytest]),
            &[R::Vitest],
        ),
        (
            &[R::Script, R::Pytest],
            all(&[pytest, pytest]),
            &[R::Pytest],
        ),
        (&[R::Script, R::Pytest], all(&[pytest]), &[]),
        // Cargo prints one for each program with tests.
        (
            &[R::Script, R::CargoTest],
            all(&[pytest, cargo, cargo]),
            &[],
        ),
    ] {
        let runs: Vec<Run> = runs
            .iter()
            .map(|tool| run(*tool, View::default()))
            .collect();
        let read = read_with_summaries(&clean_lines(&text), &runs);
        assert_eq!(read[0].1.tools, expected, "{text}");
    }
}

#[test]
fn the_number_of_tests_that_ran() {
    let cargo = |passed: u32, failed: u32| {
        let word = if failed > 0 { "FAILED" } else { "ok" };
        format!("test result: {word}. {passed} passed; {failed} failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s")
    };
    let node = |passed: u32, failed: u32| {
        format!("ℹ tests 9\nℹ suites 1\nℹ pass {passed}\nℹ fail {failed}\nℹ cancelled 0\nℹ skipped 1\nℹ todo 0\nℹ duration_ms 50")
    };
    for (runner, text, ran) in [
        (
            R::Unittest,
            "Ran 5 tests in 0.001s\n\nOK".to_string(),
            Some(5),
        ),
        (
            R::Unittest,
            "Ran 5 tests in 0.001s\n\nOK (skipped=2)".to_string(),
            Some(3),
        ),
        (
            R::Unittest,
            "Ran 5 tests in 0.001s\n\nFAILED (failures=1, skipped=1)".to_string(),
            Some(4),
        ),
        (R::Tap, node(8, 0), Some(8)),
        (R::Tap, node(6, 2), Some(8)),
        (R::Script, node(6, 2), Some(8)),
        (
            R::Mocha,
            "  4 passing (9ms)\n  1 pending".to_string(),
            Some(4),
        ),
        (
            R::Mocha,
            "  4 passing (9ms)\n  2 failing".to_string(),
            Some(6),
        ),
        // The program with the most, and the one that failed.
        (R::CargoTest, [cargo(5, 0), cargo(9, 0)].join("\n"), Some(9)),
        (R::CargoTest, [cargo(9, 0), cargo(1, 1)].join("\n"), Some(2)),
        (R::Go, "ok  \tlab/a\t0.005s".to_string(), None),
    ] {
        let read = read_with_summaries(&clean_lines(&text), &[run(runner, View::default())]);
        assert_eq!(read[0].1.ran, ran, "{text}");
    }
}

#[test]
fn the_number_of_tests_that_there_are() {
    let whole = View::default;
    let tail = || View {
        start_cut: true,
        ..View::default()
    };
    let only = |pattern: &str| View {
        filters: vec![LineFilter {
            any_of: vec![Regex::new(pattern).expect("a valid pattern")],
            invert: false,
        }],
        ..View::default()
    };
    let pytest = |above: &str, line: &str| format!("FAILED test_a.py::test_a - x\n{above}{line}");
    let stopped = "!!!!!!!!!!!! stopping after 1 failures !!!!!!!!!!!!\n";
    let vitest = |files: &str, tests: &str| format!(" Test Files  {files}\n      Tests  {tests}");
    let jest = |files: &str, tests: &str| format!("Test Suites: {files}\nTests:       {tests}");
    let ok = vitest("1 passed (1)", "6 passed | 1 skipped (7)");
    for (runner, view, text, total) in [
        (
            R::Pytest,
            tail(),
            "=== 3 passed, 1 skipped, 2 warnings in 0.02s ===".to_string(),
            Some(4),
        ),
        (
            R::Pytest,
            tail(),
            pytest("", "=== 1 failed, 2 passed in 0.02s ==="),
            Some(3),
        ),
        // It stopped, or can have, or a file did not load.
        (
            R::Pytest,
            whole(),
            pytest(stopped, "=== 1 failed, 2 passed in 0.02s ==="),
            None,
        ),
        (
            R::Pytest,
            tail(),
            "=== 1 failed, 2 passed in 0.02s ===".to_string(),
            None,
        ),
        (
            R::Pytest,
            only("FAILED|passed|failed"),
            pytest("", "=== 1 failed, 2 passed in 0.02s ==="),
            None,
        ),
        (
            R::Pytest,
            whole(),
            pytest("", "1 failed, 2 passed, 1 error in 0.02s"),
            None,
        ),
        (
            R::Unittest,
            whole(),
            "Ran 5 tests in 0.001s\n\nFAILED (failures=1, skipped=1)".to_string(),
            Some(5),
        ),
        (
            R::Unittest,
            whole(),
            "Ran 5 tests in 0.001s\n\nFAILED (errors=1)".to_string(),
            None,
        ),
        // It can have been told to stop.
        (
            R::Script,
            whole(),
            "Ran 5 tests in 0.001s\n\nFAILED (failures=1)".to_string(),
            None,
        ),
        (R::Vitest, tail(), ok.clone(), Some(7)),
        (
            R::Vitest,
            tail(),
            vitest("1 failed | 1 passed (2)", "2 failed | 5 passed (7)"),
            Some(7),
        ),
        // Two files failed, and one of them can be one that did not load.
        (
            R::Vitest,
            whole(),
            vitest("2 failed | 1 passed (3)", "2 failed | 5 passed (7)"),
            Some(7),
        ),
        (
            R::Vitest,
            tail(),
            vitest("2 failed | 1 passed (3)", "2 failed | 5 passed (7)"),
            None,
        ),
        (
            R::Vitest,
            whole(),
            format!(
                " Failed Suites 1 \n{}",
                vitest("2 failed | 1 passed (3)", "2 failed | 5 passed (7)")
            ),
            None,
        ),
        (
            R::Vitest,
            whole(),
            vitest("1 failed | 1 passed (2)", "5 passed (5)"),
            None,
        ),
        // `--bail 1`
        (
            R::Vitest,
            whole(),
            vitest("1 failed (3)", "1 failed | 1 passed (3)"),
            None,
        ),
        (
            R::Jest,
            tail(),
            jest("1 failed, 1 passed, 2 total", "1 failed, 4 passed, 5 total"),
            Some(5),
        ),
        (
            R::Jest,
            tail(),
            jest("1 failed, 1 of 3 total", "1 failed, 1 passed, 2 total"),
            None,
        ),
        // One before it can be cut, or there are two.
        (R::Script, whole(), ok.clone(), Some(7)),
        (R::Script, tail(), ok.clone(), None),
        (R::Script, whole(), format!("{ok}\n{ok}"), None),
        (
            R::Mocha,
            whole(),
            "  4 passing (9ms)\n  1 pending\n  2 failing".to_string(),
            Some(7),
        ),
        // `--bail` can be in the script.
        (
            R::Script,
            whole(),
            "  4 passing (9ms)\n  2 failing".to_string(),
            None,
        ),
        (
            R::Nextest,
            whole(),
            "     Summary [   0.007s] 2/3 tests run: 1 passed, 1 failed, 1 skipped".to_string(),
            Some(4),
        ),
        (
            R::Script,
            whole(),
            "ℹ tests 6\nℹ suites 1\nℹ pass 4\nℹ fail 1\nℹ cancelled 0\nℹ skipped 1\nℹ todo 0"
                .to_string(),
            Some(6),
        ),
        // tape counts what each test looks at.
        (
            R::Tap,
            whole(),
            "# tests 5\n# pass  4\n# fail  1".to_string(),
            None,
        ),
        (
            R::Rspec,
            whole(),
            "3 examples, 1 failure, 1 pending".to_string(),
            Some(3),
        ),
        (
            R::Counted,
            whole(),
            "2 tests, 1 failure".to_string(),
            Some(2),
        ),
        (
            R::Phpunit,
            whole(),
            "Tests: 2, Assertions: 2, Failures: 1.".to_string(),
            Some(2),
        ),
        (
            R::Ctest,
            whole(),
            "50% tests passed, 1 tests failed out of 2".to_string(),
            Some(2),
        ),
        (R::Go, whole(), "ok  \tlab/a\t0.005s".to_string(), None),
    ] {
        let read = read_with_summaries(&clean_lines(&text), &[run(runner, view)]);
        let all: Vec<u32> = read[0].1.counts.iter().map(|count| count.all).collect();
        assert_eq!(all, Vec::from_iter(total), "{text}");
    }
}

#[test]
fn the_tests_of_each_program_are_counted() {
    let of = |programs: &[(u32, u32, u32)], view: View| {
        let line = |(passed, failed, ignored): &(u32, u32, u32)| {
            let word = if *failed > 0 { "FAILED" } else { "ok" };
            format!("test result: {word}. {passed} passed; {failed} failed; {ignored} ignored; 0 measured; 0 filtered out; finished in 0.00s")
        };
        let text = programs.iter().map(line).collect::<Vec<_>>().join("\n\n");
        let read = read_with_summaries(&clean_lines(&text), &[run(R::CargoTest, view)]);
        read[0].1.clone()
    };
    let whole = |programs: &[(u32, u32, u32)]| of(programs, View::default());
    let failed = whole(&[(9, 0, 0), (4, 1, 1)]);
    assert_eq!(
        failed.counts,
        [Count { all: 9, ran: 9 }, Count { all: 6, ran: 5 }]
    );
    // What the lines above them say is not known.
    let tail = View {
        start_cut: true,
        ..View::default()
    };
    assert!(of(&[(9, 0, 0), (4, 1, 1)], tail).counts.is_empty());

    // The programs after the one that failed did not run.
    for (now, has_all, has_fewer) in [
        (&[(9, 0, 0), (5, 0, 1), (3, 0, 0)][..], true, false),
        (&[(9, 0, 0), (4, 0, 1), (3, 0, 0)], false, true),
        (&[(9, 0, 0), (4, 0, 2), (3, 0, 0)], false, true),
        (&[(9, 0, 0)], false, true),
        // A new one can be before it.
        (&[(9, 0, 0), (3, 0, 0), (5, 0, 1)], false, false),
    ] {
        let now = whole(now);
        assert_eq!(now.has_all(&failed, 0), has_all, "{now:?}");
        assert_eq!(now.has_fewer(&failed), has_fewer, "{now:?}");
    }
    // One came since, and is not there.
    let same = whole(&[(9, 0, 0), (5, 0, 1)]);
    assert!(same.has_all(&failed, 0) && !same.has_all(&failed, 1));
    let unknown = Summaries::default();
    assert!(!unknown.has_all(&failed, 0) && !same.has_all(&unknown, 0));
    assert!(!unknown.has_fewer(&failed) && !same.has_fewer(&unknown));
}

/// A script file, `npm test --workspaces`: after a suite that failed comes
/// the next.
#[test]
fn a_run_of_several_suites_is_not_the_last_one() {
    let ok = "Tests:       3 passed, 3 total";
    let suites = "Test Suites: 1 passed, 1 total";
    let jest = format!("{suites}\n{ok}");
    let pytest = "==== 1 failed, 4 passed in 0.04s ====";
    let read = |goes_on: bool, view: View, text: &str| {
        let mut run = run(R::Script, view);
        run.goes_on = goes_on;
        read(&clean_lines(text), &[run]).remove(0)
    };
    let cut = |start: bool, end: bool| View {
        start_cut: start,
        end_cut: end,
        ..View::default()
    };
    let shown = shown(ok);
    // One that ends at the first failure, and one that does not.
    assert_eq!(read(false, cut(true, false), &jest), passed(&shown));
    assert_eq!(read(true, cut(true, false), &jest), unclear(&shown));
    assert_eq!(read(true, View::default(), &jest), passed(&shown));
    // Another suite can come after the last line.
    assert_eq!(read(false, cut(false, true), &jest), unclear(&shown));
    // What failed is on standard error.
    let no_errors = View {
        no_errors: true,
        ..View::default()
    };
    assert_eq!(read(false, no_errors, &jest), unclear(&shown));
    // Whichever comes last.
    let line = "1 failed, 4 passed in 0.04s";
    assert_eq!(
        read(true, View::default(), &format!("{jest}\n{pytest}")),
        failed(line)
    );
    assert_eq!(
        read(true, View::default(), &format!("{pytest}\n{jest}")),
        failed_before_a_pass(By::Tests, line)
    );
    // `make: *** Error 1`, and it went on.
    let made = "make: *** [Makefile:3: unit] Error 1";
    assert_eq!(
        read(false, View::default(), &format!("{made}\n{jest}")),
        Some(Said::PartFailed(made.to_string()))
    );
    assert_eq!(
        read(false, View::default(), &format!("{jest}\n{made}")),
        failed_by(By::Wrapper, made)
    );
    // The tests' own line says more than that of what started them.
    assert_eq!(
        read(false, View::default(), &format!("{pytest}\n{made}")),
        failed(line)
    );
    // npm says so for each package.
    let package = "npm error Lifecycle script `test` failed with error:\nnpm error code 1";
    assert_eq!(
        read(true, View::default(), &format!("{package}\n{jest}")),
        failed_before_a_pass(
            By::Wrapper,
            "npm error Lifecycle script `test` failed with error:"
        )
    );
    // The start is cut, and another package came before this one.
    let second = format!("x\n\n> b@1.0.0 test\n> jest\n\n{jest}");
    assert_eq!(read(false, cut(true, false), &second), unclear(&shown));
}

/// `for i in 1 2 3; do npx jest; done`
#[test]
fn each_round_of_a_loop_needs_its_summary() {
    let ok = "Test Suites: 1 passed, 1 total\nTests:       3 passed, 3 total";
    let line = "Tests: 3 passed, 3 total";
    let read = |times: u32, joint: bool, text: &str| {
        let mut run = run(R::Jest, View::default());
        run.times = times;
        run.view.start_cut = joint;
        run.view.joint = joint;
        read(&clean_lines(text), &[run]).remove(0)
    };
    let three = [ok; 3].join("\n");
    assert_eq!(read(3, false, &three), passed(line));
    // One round did not say how it ended.
    assert_eq!(read(3, false, &[ok; 2].join("\n")), unclear(line));
    // `done | tail -20`
    assert_eq!(read(3, true, &three), unclear(line));
    // Nobody knows how many there were.
    assert_eq!(read(u32::MAX, false, &three), unclear(line));
}

#[test]
fn warnings_fail_a_check_that_allows_none() {
    let mut eslint = run(R::Eslint, View::default());
    let text = "✖ 2 problems (0 errors, 2 warnings)";
    let read = |run: &Run| read(&clean_lines(text), std::slice::from_ref(run)).remove(0);
    assert_eq!(read(&eslint), passed(text));
    eslint.strict = true;
    assert_eq!(read(&eslint), unclear(text));
}

#[test]
fn a_run_that_did_not_start_or_found_no_test() {
    let read = |command: &str, text: &str| {
        let segments = crate::session::shell::segments(command);
        let words = &segments.last().unwrap().words;
        let found = crate::session::review_runners::run_in(words).unwrap();
        let mut run = run(found.runner, View::default());
        run.words.clone_from(words);
        run.folders = segments
            .iter()
            .filter(|segment| segment.words[0] == "cd")
            .map(|segment| segment.words[1].clone())
            .collect();
        read(&clean_lines(text), &[run]).remove(0)
    };
    for (command, text) in [
        ("npx vitest run", "sh: 1: vitest: not found"),
        ("pytest -q", "bash: line 1: pytest: command not found"),
        ("pytest -q", "zsh: command not found: pytest"),
        ("npm test", "npm error Missing script: \"test\""),
        ("npm t", "npm ERR! missing script: test"),
        (
            "python3 -m pytest",
            "/usr/bin/python3: No module named pytest",
        ),
        (
            "./scripts/test.sh",
            "bash: ./scripts/test.sh: No such file or directory",
        ),
        (
            "make test",
            "make: *** No rule to make target 'test'.  Stop.",
        ),
        (
            "cd app && npm test",
            "bash: line 1: cd: app: No such file or directory",
        ),
        (
            "cargo test",
            "error: could not find `Cargo.toml` in `/work` or any parent directory",
        ),
        // The script's own tool.
        ("npm test", "sh: 1: vitest: not found"),
        (
            "npm test",
            "> app@1.0.0 test\n> ./check.sh\n\nsh: 1: ./check.sh: not found",
        ),
    ] {
        let expected = Some(Said::NotStarted(shown(text.lines().last().unwrap())));
        assert_eq!(read(command, text), expected, "{command}: {text}");
    }
    // A sandbox, no permission, no network, or a package that is not there.
    let vitest = "The `runner` config loader is deprecated\n\n⎯⎯⎯⎯⎯⎯⎯ Startup Error ⎯⎯⎯⎯⎯⎯⎯⎯\nError: EPERM: operation not permitted, open '/work/.svelte-kit/app.js'\n    at open (node:internal/fs) {\n  code: 'EPERM',\n  plugin: 'vite-plugin-sveltekit-setup'\n}";
    let no_vite = "failed to load config from /work/vite.config.ts\n\n⎯⎯⎯⎯⎯⎯⎯ Startup Error ⎯⎯⎯⎯⎯⎯⎯⎯\nError: Cannot find module 'vite' imported from '/work/vite.config.ts'";
    let not_loaded = " ❯ tests/card.test.ts (0 test)\n\n⎯⎯⎯⎯⎯⎯ Failed Suites 1 ⎯⎯⎯⎯⎯⎯⎯\n\n FAIL  tests/card.test.ts [ tests/card.test.ts ]\nError: EPERM: operation not permitted, mkdir '/work/.vite'\n\n Test Files  1 failed (1)\n      Tests  no tests\n";
    for (command, text, line) in [
        ("npx vitest run", vitest, "Error: EPERM: operation not permitted, open '/work/.svelte-kit/app.js'"),
        ("npx vitest run", no_vite, "Error: Cannot find module 'vite' imported from '/work/vite.config.ts'"),
        ("npx vitest run", &format!("✘ [ERROR] Failed to write to output file\n\n{vitest}"), "Error: EPERM: operation not permitted, open '/work/.svelte-kit/app.js'"),
        ("npx vitest run", not_loaded, "Error: EPERM: operation not permitted, mkdir '/work/.vite'"),
        ("npx vitest run", "npm error code EPERM\nnpm error syscall open", "npm error code EPERM"),
        (
            "python3 -m unittest -",
            "zsh:1: can't create temp file for here document: operation not permitted",
            "zsh:1: can't create temp file for here document: operation not permitted",
        ),
        (
            "swift test",
            "sandbox-exec: sandbox_apply: Operation not permitted",
            "sandbox-exec: sandbox_apply: Operation not permitted",
        ),
        (
            "cargo test",
            "error: failed to open: /work/target/debug/.cargo-lock\n\nCaused by:\n  Operation not permitted (os error 1)",
            "Operation not permitted (os error 1)",
        ),
    ] {
        let expected = Some(Said::NotStarted(line.to_string()));
        assert_eq!(read(command, text), expected, "{command}: {text}");
    }
    // The tests ran, or it can be the code that does it.
    for (command, text) in [
        (
            "npx vitest run",
            "Error: EPERM: operation not permitted, open '/x'\n\n Test Files  1 failed | 1 passed (2)\n      Tests  1 failed | 8 passed (9)",
        ),
        ("npx vitest run", "⎯⎯⎯⎯⎯⎯⎯ Startup Error ⎯⎯⎯⎯⎯⎯⎯⎯\nError: Cannot find module './plugins/a.ts'"),
        ("npm test", "Error: EACCES: permission denied, open '/work/data.json'"),
        ("npm test", "error: cannot read\nCaused by:\n  not found"),
    ] {
        let not_there = matches!(read(command, text), Some(Said::NotStarted(_)));
        assert!(!not_there, "{command}: {text}");
    }
    // A script says it in its own words.
    for (text, expected) in [
        ("menu ok\nALL PASSED", passed("ALL PASSED")),
        ("All 12 tests passed!", passed("All 12 tests passed!")),
        (
            "FAIL menu: 5 links\nFAILED 3",
            failed_by(By::Wrapper, "FAILED 3"),
        ),
        (
            "menu ok\n2 checks failed",
            failed_by(By::Wrapper, "2 checks failed"),
        ),
        // One of its parts, or not the end.
        ("menu: all passed", None),
        ("all passed\nuploading", None),
        ("error: no menu\nall passed", None),
        ("0 failed", None),
    ] {
        assert_eq!(read("./scripts/test.sh", text), expected, "{text}");
    }
    // Not what the command names: something that the tests start.
    for (command, text) in [
        ("pytest -q", "/usr/bin/python3: No module named flask"),
        ("cargo test", "bash: line 1: jq: command not found"),
        ("npm test", "sh: 1: jq: not found"),
        (
            "cd app && npm test",
            "bash: line 1: cd: /srv/data: No such file or directory",
        ),
        (
            "./scripts/test.sh",
            "make: *** No rule to make target 'clean'.  Stop.",
        ),
    ] {
        let not_there = matches!(read(command, text), Some(Said::NotStarted(_)));
        assert!(!not_there, "{command}: {text}");
    }

    let none = "test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 9 filtered out";
    for (command, text, line, at_end) in [
        (
            "pytest",
            "no tests ran in 0.01s",
            "no tests ran in 0.01s",
            true,
        ),
        ("cargo test nope", none, none, true),
        // A build passes without tests too.
        (
            "mvn package",
            "[INFO] No tests to run.\n[INFO] BUILD SUCCESS",
            "[INFO] BUILD SUCCESS",
            true,
        ),
        (
            "./gradlew build",
            "> Task :test NO-SOURCE\n> Task :build\n\nBUILD SUCCESSFUL in 1s\n2 actionable tasks: 2 executed",
            "BUILD SUCCESSFUL in 1s",
            false,
        ),
        // The script did something else after it.
        (
            "npm test",
            "no tests ran in 0.01s\ndeploying",
            "no tests ran in 0.01s",
            false,
        ),
    ] {
        let line = line.to_string();
        assert_eq!(
            read(command, text),
            Some(Said::NoneRan { line, at_end }),
            "{command}: {text}"
        );
    }
}

/// What a script of the project prints that no known tool did.
#[test]
fn the_last_words_of_a_script_can_say_that_it_failed() {
    for text in [
        "menu: 5 links\nFAIL menu: 5 links, expected 4\n",
        "1 of 812 checks FAILED\n",
        "2 failures\n\nsee out.log",
        "all passed: menu\n3 checks failed",
        "FAILED",
        "2 of 9 specs failed",
        "2 failed",
        "1 failed, 4 passed",
        "2 failing, 1 skipped",
    ] {
        assert!(ends_with_failure(text), "{text}");
    }
    for text in [
        "",
        "done",
        "0 failed",
        "812 checks passed, 0 failed",
        // It tried again.
        "1 of 3 uploads failed\nretrying\nupload ok",
        // Not tests.
        "3 of 10 uploads failed, retrying\ndone",
        "3 of 10 uploads failed",
        "3 failed, 9 done",
        "1 failed, retrying\ndone",
        "FAIL menu\n\u{2714} menu, after a retry",
        "wrote docs/failed-tests.md",
        "The upload failed last week.",
    ] {
        assert!(!ends_with_failure(text), "{text}");
    }
    // Only its end is read, on whole characters.
    let long = "ü".repeat(4 * 1024);
    assert!(ends_with_failure(&format!("{long}\nFAILED\n")));
    assert!(!ends_with_failure(&format!("FAILED\n{long}\n")));
}

/// The whole output of every recorded run, as its own runner prints it.
#[test]
fn recorded_outputs_give_the_result_of_the_run() {
    let mut silent = 0;
    for recorded in recorded() {
        let words = crate::session::shell::segments(&recorded.command);
        let found = words
            .iter()
            .rev()
            .find_map(|segment| crate::session::review_runners::run_in(&segment.words));
        let found = found.unwrap_or_else(|| panic!("{}: not a run", recorded.name));
        let mut run = run(found.runner, View::default());
        run.kind = found.kind;
        run.coverage = recorded.command.contains("cov");
        run.goes_on = found.goes_on;
        run.strict = found.strict;
        run.words = words.last().unwrap().words.clone();
        let name = format!("{}: {}", recorded.name, recorded.command);
        match read(&clean_lines(&recorded.output), &[run]).remove(0) {
            Some(Said::Passed(_)) => {
                assert!(recorded.code == 0 && !recorded.none_ran, "{name}: passed")
            }
            Some(Said::Failed { line, .. } | Said::PartFailed(line)) => {
                assert!(
                    recorded.code != 0 && !recorded.none_ran,
                    "{name}: failed, {line}"
                )
            }
            Some(Said::NoneRan { line, .. } | Said::NotStarted(line)) => {
                assert!(recorded.none_ran || recorded.code != 0, "{name}: {line}")
            }
            Some(Said::Unclear(_)) | None => silent += 1,
        }
    }
    assert!(silent <= 12, "{silent} outputs say nothing");
}

#[test]
fn the_line_with_the_result_tells_how_many_tests_ran() {
    for (line, tests) in [
        ("Tests 1 failed | 5 passed (6)", 6),
        ("Tests 6 passed | 1 skipped (7)", 6),
        ("Tests: 1 skipped, 1 failed, 6 passed, 8 total", 7),
        ("1 failed, 4 passed, 1 skipped in 0.36s", 5),
        ("5 passed, 1 xfailed, 2 warnings in 0.10s", 6),
        ("FAILED | 2 passed | 1 failed (12ms)", 3),
        ("ok | 3 passed (4 steps) | 0 failed (10ms)", 3),
        ("Summary [ 0.014s] 3 tests run: 2 passed, 1 failed, 1 skipped", 3),
        ("test result: FAILED. 1 passed; 1 failed; 1 ignored; 0 measured; 0 filtered out; finished in 0.00s", 2),
        ("1 passed; 0 skipped; 1 failed.", 2),
        ("All 2 tests passed.", 2),
        ("3 examples, 1 failure", 3),
        ("3 examples, 0 failures, 1 pending", 2),
        ("3 specs, 0 failures", 3),
        ("3 runs, 3 assertions, 1 failures, 0 errors, 1 skips", 2),
        ("2 tests, 0 failures", 2),
        ("50% tests passed, 1 tests failed out of 2", 2),
        ("Tests: 1 failed, 1 passed (2 assertions)", 2),
    ] {
        assert_eq!(tests_in(line), Some(tests), "{line}");
    }
    for line in [
        // They count the files, or only those of one result.
        "Test Files 1 failed | 1 passed (2)",
        "Test Suites: 1 failed, 1 passed, 2 total",
        "1 failed",
        "5 passed (504ms)",
        "1 failing",
        "5 pass",
        "Ran 9 tests in 2.318s",
        "FAILED (failures=1)",
        "ok lab/b 0.006s",
        "BUILD SUCCESSFUL in 5s",
        "0 errors, 0 warnings, 0 informations",
    ] {
        assert_eq!(tests_in(line), None, "{line}");
    }
}
