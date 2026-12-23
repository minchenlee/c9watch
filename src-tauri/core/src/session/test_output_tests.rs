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
    }
}

/// What `text`, printed by one run, says.
fn said(runner: Runner, view: View, text: &str) -> Option<Said> {
    read(&clean_lines(text), &[run(runner, view)]).remove(0)
}

fn passed(line: &str) -> Option<Said> {
    Some(Said::Passed(Some(line.to_string())))
}

fn failed(line: &str) -> Option<Said> {
    Some(Said::Failed(line.to_string()))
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
            Some(Said::Unclear("Tests: 3 passed, 3 total".to_string())),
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
        assert_eq!(read, Some(Said::Unclear(ok.to_string())), "{view:?}");
    }
    // Another test program began, and did not say how it ended.
    let begun = format!("{ok}\n     Running tests/api.rs (target/debug/deps/api-1)\n");
    assert_eq!(
        said(R::CargoTest, View::default(), &begun),
        Some(Said::Unclear(ok.to_string()))
    );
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
    assert_eq!(said(R::Pytest, cut, line), failed(line));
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
        [None, failed(types)]
    );
    assert_eq!(
        both(format!("{ok}\n{types}\n{types}"), [R::Script, R::Tsc])[1],
        failed(types)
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
            failed("FAIL Required test coverage of 90% not reached. Total coverage: 81.82%")
        ]
    );
}

#[test]
fn a_run_that_did_not_start_or_found_no_test() {
    for (runner, text) in [
        (R::Vitest, "sh: 1: vitest: not found"),
        (R::Pytest, "bash: line 1: pytest: command not found"),
        (R::Script, "npm error Missing script: \"test\""),
        (R::Pytest, "/usr/bin/python3: No module named pytest"),
    ] {
        assert_eq!(
            said(runner, View::default(), text),
            Some(Said::NotStarted(text.to_string())),
            "{text}"
        );
    }
    for (runner, text) in [
        (R::Pytest, "no tests ran in 0.01s"),
        (
            R::CargoTest,
            "test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 9 filtered out",
        ),
    ] {
        assert_eq!(
            said(runner, View::default(), text),
            Some(Said::NoneRan(text.to_string())),
            "{text}"
        );
    }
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
        let name = format!("{}: {}", recorded.name, recorded.command);
        match read(&clean_lines(&recorded.output), &[run]).remove(0) {
            Some(Said::Passed(_)) => {
                assert!(recorded.code == 0 && !recorded.none_ran, "{name}: passed")
            }
            Some(Said::Failed(line)) => {
                assert!(
                    recorded.code != 0 && !recorded.none_ran,
                    "{name}: failed, {line}"
                )
            }
            Some(Said::NoneRan(line) | Said::NotStarted(line)) => {
                assert!(recorded.none_ran || recorded.code != 0, "{name}: {line}")
            }
            Some(Said::Unclear(_)) | None => silent += 1,
        }
    }
    assert!(silent <= 12, "{silent} outputs say nothing");
}
