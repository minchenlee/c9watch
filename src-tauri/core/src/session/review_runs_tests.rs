use super::super::review_runners::kind_of;
use super::super::test_output::tests::recorded;
use super::*;

const OK: &str = "test result: ok. 12 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out";
const FAILED: &str =
    "test result: FAILED. 11 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out";

fn ended(code: i64) -> Ended {
    if code == 0 {
        Ended::Ok
    } else {
        Ended::Failed(Some(code))
    }
}

/// A line as the result has it.
fn shown(line: &str) -> String {
    line.trim_matches('=').to_string()
}

fn printed(text: &str) -> Printed<'_> {
    Printed {
        text,
        start: None,
        end_cut: false,
    }
}

/// The result of a command that ended with `code` and printed `text`.
fn result(command: &str, code: i64, text: &str) -> RunResult {
    let run = outcome(command, ended(code), Some(printed(text)));
    run.unwrap_or_else(|| panic!("not a run: {command}")).result
}

/// What its exit status alone says.
fn by_status(command: &str, code: i64) -> (RunResult, Option<&'static str>) {
    let run = outcome(command, ended(code), None).unwrap();
    (run.result, run.unknown_because)
}

const PASS: (RunResult, Option<&str>) = (RunResult::Passed, None);
const FAIL: (RunResult, Option<&str>) = (RunResult::Failed, None);

fn unknown(because: &'static str) -> (RunResult, Option<&'static str>) {
    (RunResult::Unknown, Some(because))
}

#[test]
fn the_exit_status_of_the_last_command_is_not_always_that_of_the_tests() {
    for (command, ok, error) in [
        ("cargo test", PASS, FAIL),
        ("cargo test 2>&1", PASS, FAIL),
        ("npm test\n", PASS, FAIL),
        ("cd app && npm test", PASS, FAIL),
        ("cd app\nnpm test", PASS, FAIL),
        (
            "npm test && npm run build",
            PASS,
            unknown("followed by another command"),
        ),
        // `tail` does not fail.
        ("npm test && git push | tail -1", PASS, FAIL),
        (
            "bash -c 'npm test; true'",
            unknown("followed by another command"),
            unknown("followed by another command"),
        ),
        ("npm test > out.log 2>&1", PASS, FAIL),
        ("set -o pipefail; cargo test | tail", PASS, FAIL),
        ("set -o pipefail && cargo test | tail", PASS, FAIL),
        // It is set only when what comes before it worked.
        (
            "test -f ci.sh && set -o pipefail; cargo test | tail",
            unknown("piped"),
            unknown("piped"),
        ),
        (
            "set -o pipefail & cargo test | tail",
            unknown("piped"),
            unknown("piped"),
        ),
        (
            "test -f ci.sh && set -e\nnpm test\necho done",
            unknown("followed by another command"),
            unknown("followed by another command"),
        ),
        // `exec` ends the text.
        (
            "npm test; exec true",
            unknown("followed by another command"),
            unknown("followed by another command"),
        ),
        ("exec npm test; echo done", PASS, FAIL),
        ("exec > out.log 2>&1; npm test", PASS, FAIL),
        // `echo` does not fail either.
        ("set -e\nnpm test\necho done", PASS, FAIL),
        (
            "if npm test; then echo yes; else exit 1; fi",
            unknown("in a branch or loop"),
            unknown("in a branch or loop"),
        ),
        ("! npm test", FAIL, PASS),
        (
            "cargo test 2>&1 | tail -20",
            unknown("piped"),
            unknown("piped"),
        ),
        (
            "npm test || true",
            unknown("followed by ||"),
            unknown("followed by ||"),
        ),
        ("npm test || exit 1", PASS, FAIL),
        (
            "npm test; echo done",
            unknown("followed by another command"),
            unknown("followed by another command"),
        ),
        ("npm test; rc=$?; echo done; exit $rc", PASS, FAIL),
        ("npm test | tee out.log; exit ${PIPESTATUS[0]}", PASS, FAIL),
        (
            "npm test &",
            unknown("in the background"),
            unknown("in the background"),
        ),
        (
            "out=$(npm test)",
            unknown("its output was captured"),
            unknown("its output was captured"),
        ),
    ] {
        assert_eq!(by_status(command, 0), ok, "{command}: 0");
        assert_eq!(by_status(command, 1), error, "{command}: 1");
    }
    // 127: the runner is not there. 137: it was killed.
    let not_there = outcome("npx vitest run", ended(127), None).unwrap();
    assert!(not_there.none_ran);
    assert_eq!(
        by_status("npm test", 137),
        unknown("stopped before its end")
    );
}

#[test]
fn the_output_settles_what_the_status_does_not() {
    for (command, code, text, expected) in [
        ("cargo test 2>&1 | tail -3", 0, OK, RunResult::Passed),
        ("cargo test 2>&1 | tail -3", 0, FAILED, RunResult::Failed),
        ("cargo test; echo done", 0, FAILED, RunResult::Failed),
        ("cargo test || true", 0, FAILED, RunResult::Failed),
        // What the command itself prints.
        ("npm test > /dev/null 2>&1; echo \"exit $?\"", 0, "exit 0", RunResult::Passed),
        ("npm test > /dev/null 2>&1; echo \"exit $?\"", 0, "exit 1", RunResult::Failed),
        ("npm test >/dev/null && echo PASS || echo FAIL", 0, "PASS", RunResult::Passed),
        ("npm test >/dev/null && echo PASS || echo FAIL", 0, "FAIL", RunResult::Failed),
        ("npm test | tail -1; echo ${PIPESTATUS[0]}", 0, "x\n2", RunResult::Failed),
        // `$?` is `tail`'s.
        ("npm test | tail -1; echo \"exit $?\"", 0, "x\nexit 0", RunResult::Unknown),
        // Another shell does not know how the tests ended, and what a part of
        // a pipe sets is gone after it.
        ("npm test; sh -c 'echo EXIT:$?'", 0, "x\nEXIT:0", RunResult::Unknown),
        ("sh -c 'npm test; echo EXIT:$?'", 0, "x\nEXIT:0", RunResult::Passed),
        ("(npm test; echo EXIT:$?)", 0, "x\nEXIT:1", RunResult::Failed),
        ("{ npm test; rc=$?; } | tail -1; exit $rc", 0, "x", RunResult::Unknown),
        ("(npm test; rc=$?); exit $rc", 0, "x", RunResult::Unknown),
        ("{ npm test; rc=$?; }; exit $rc", 0, "x", RunResult::Passed),
        // A file, printed later.
        ("cargo test > a.log 2>&1; tail -2 a.log", 0, FAILED, RunResult::Failed),
        ("cargo test 2>&1 | tee a.log | grep warning; tail -1 a.log", 0, OK, RunResult::Passed),
        ("cargo test > a.log 2>&1; tail -2 b.log", 0, FAILED, RunResult::Unknown),
        // Only failures were asked for, and none is there.
        ("cargo test 2>&1 | grep FAILED", 1, "", RunResult::Unknown),
        // Both runs count.
        ("cargo test -p a; cargo test -p b", 0, "test result: FAILED. 1 passed; 1 failed; 0 ignored;\ntest result: ok. 1 passed; 0 failed; 0 ignored;", RunResult::Failed),
        // The status is the tests', whatever they print.
        ("cargo test", 0, FAILED, RunResult::Passed),
        ("cargo test", 101, OK, RunResult::Failed),
    ] {
        assert_eq!(result(command, code, text), expected, "{command}\n{text}");
    }
}

/// `npm test && cat old.log`: a line about a test that failed can be of the
/// file, or of what a test prints.
#[test]
fn a_failure_that_something_else_prints() {
    let vitest = " Test Files  3 passed (3)\n      Tests  48 passed (48)";
    let jest = "Test Suites: 3 passed, 3 total\nTests:       48 passed, 48 total";
    let (passed, failed, unknown) = (RunResult::Passed, RunResult::Failed, RunResult::Unknown);
    for (tool, own, one) in [
        ("npx vitest run", vitest, " FAIL  src/x.test.ts > login"),
        ("npx jest", jest, "FAIL src/x.test.js"),
    ] {
        let (before, after) = (format!("{one}\n{own}"), format!("{own}\n{one}"));
        for (command, text, expected) in [
            // The exit status is the tool's own.
            ("TOOL && cat old.log", &after, passed),
            ("TOOL; cat old.log", &after, unknown),
            // A script can hide it: `jest || true`.
            ("npm test && cat old.log", &after, unknown),
            ("npm test && git log -1", &after, unknown),
            ("npm test && grep -rn FAIL test/fixtures", &after, unknown),
            ("npm test; cat old.log", &after, unknown),
            ("make test && cat old.log", &after, unknown),
            ("npm test", &after, unknown),
            // Its summary comes last.
            ("npm test", &before, passed),
            ("cat old.log; npm test", &before, passed),
        ] {
            let command = command.replace("TOOL", tool);
            assert_eq!(result(&command, 0, text), expected, "{command}\n{text}");
        }
        // Without a summary there is only this line.
        for (command, expected) in [
            ("npm test", unknown),
            ("npm test | head -3", failed),
            ("TOOL 2>&1 | grep FAIL", failed),
        ] {
            let command = command.replace("TOOL", tool);
            assert_eq!(result(&command, 0, one), expected, "{command}");
        }
    }
    for (command, text, expected) in [
        // Two suites, and the second one failed.
        (
            "npm run test:unit; npm run test:e2e",
            format!("{vitest}\nTests:       1 failed, 4 passed, 5 total"),
            failed,
        ),
        // The words of a script, or of what comes after it.
        ("./verify.sh", "2 tests failed".to_string(), unknown),
        (
            "./verify.sh | tail -1",
            "2 tests failed".to_string(),
            failed,
        ),
        (
            "./verify.sh | tail -1; cat old.log",
            "2 tests failed".to_string(),
            unknown,
        ),
        (
            "xcodebuild test 2>&1 | grep -E 'failed|error:'",
            "Test Case '-[AppTests.LoginTests testLogin]' failed (0.123 seconds).".to_string(),
            failed,
        ),
    ] {
        assert_eq!(result(command, 0, &text), expected, "{command}\n{text}");
    }
}

/// The first can be a run of what was there before the fix.
#[test]
fn tests_that_have_to_fail_before_those_that_have_to_pass() {
    let red = "Ran 1 test in 0.002s\n\nFAILED (failures=1)";
    let green = "Ran 8 tests in 0.003s\n\nOK";
    let code = "python3 -c 'red = unittest.TextTestRunner().run(old)\nassert red.failures\ngreen = unittest.TextTestRunner().run(new)\nassert green.wasSuccessful()'";
    let script = "./scripts/test-fix.sh";
    let fixed = [red, green].join("\n");
    let broken = [green, red].join("\n");
    let piped = |command: &str| format!("{command} 2>&1 | tail -40");
    for (command, status, text, expected) in [
        (code, 0, &fixed, RunResult::Unknown),
        (code, 1, &fixed, RunResult::Failed),
        (code, 0, &broken, RunResult::Failed),
        (&piped(code), 0, &fixed, RunResult::Unknown),
        (script, 0, &fixed, RunResult::Unknown),
        (script, 1, &fixed, RunResult::Failed),
        (script, 0, &broken, RunResult::Failed),
        // How it ended is not known: `npm test` goes on after a failure too.
        (&piped(script), 0, &fixed, RunResult::Failed),
        ("npm test 2>&1 | tail -40", 0, &fixed, RunResult::Failed),
        // One run of a tool.
        ("python3 -m unittest", 0, &fixed, RunResult::Passed),
        ("python3 -m unittest | tail", 0, &fixed, RunResult::Failed),
    ] {
        assert_eq!(
            result(command, status, text),
            expected,
            "{command} {status}\n{text}"
        );
    }
}

/// `--no-fail-fast` runs the test binaries after one that failed, and says
/// that one did on standard error.
#[test]
fn a_test_binary_that_failed_before_the_last_ones() {
    let both = [FAILED, OK, OK].join("\n");
    let last = [OK, OK].join("\n");
    let error = "error: 1 target failed:\n    `-p app --lib`";
    let every = "cargo test --no-fail-fast 2>&1";
    for (rest, text, expected) in [
        ("| grep 'test result'", &both, RunResult::Failed),
        ("| grep 'test result'", &last, RunResult::Passed),
        ("| grep 'test result' | tail -2", &last, RunResult::Unknown),
        ("| tail -2 | grep 'test result'", &last, RunResult::Unknown),
        ("| grep -v '^error' | tail -2", &last, RunResult::Unknown),
        ("| tail -2", &last, RunResult::Passed),
        ("| tail -2", &error.to_string(), RunResult::Failed),
        (
            "| grep -E 'test result|^error' | tail -2",
            &last,
            RunResult::Passed,
        ),
    ] {
        let command = format!("{every} {rest}");
        assert_eq!(result(&command, 0, text), expected, "{command}\n{text}");
    }
    for (command, expected) in [
        (
            "cargo test --no-fail-fast 2>/dev/null | tail -2",
            RunResult::Unknown,
        ),
        // Standard error goes past `tail`, into the record.
        ("cargo test --no-fail-fast | tail -2", RunResult::Passed),
    ] {
        assert_eq!(result(command, 0, &last), expected, "{command}");
    }
    // Without it, the first one that fails is the last.
    let command = "cargo test 2>&1 | grep 'test result' | tail -2";
    assert_eq!(result(command, 0, &last), RunResult::Passed);
    // `go test` goes on too, and says so on the last line.
    let packages = "ok  \tlab/b\t0.01s\nok  \tlab/c\t0.01s";
    for (filter, expected) in [
        ("grep -E 'ok|FAIL\\s' | tail -2", RunResult::Unknown),
        ("grep -E 'ok|FAIL' | tail -2", RunResult::Passed),
        ("grep -E 'ok|FAIL\\s'", RunResult::Passed),
        ("tail -2", RunResult::Passed),
    ] {
        let command = format!("go test ./... 2>&1 | {filter}");
        assert_eq!(result(&command, 0, packages), expected, "{command}");
    }
}

/// The result of a command is the strongest of its runs, and each keeps its
/// own.
#[test]
fn each_run_of_a_command_has_its_own_result() {
    let went = |command: &str, code: i64, text: Option<&str>| -> Vec<Went> {
        let run = outcome(command, ended(code), text.map(printed)).unwrap();
        run.runs.into_iter().map(|run| run.went).collect()
    };
    let two = "cargo test -p a; cargo test -p b";
    let text = [FAILED, OK].join("\n");
    assert_eq!(
        went(two, 0, Some(&text)),
        [
            Went::Failed(Some(shown(FAILED))),
            Went::Passed(Some(shown(OK)))
        ]
    );
    // The last one gives the exit status; what the first did is not known.
    assert_eq!(
        went(two, 0, None),
        [
            Went::Unknown("followed by another command", None),
            Went::Passed(None)
        ]
    );
    assert_eq!(
        went("cargo build && cargo test", 0, None),
        [Went::Passed(None), Went::Passed(None)]
    );
    let error = "error: could not compile `app` (lib) due to 1 previous error";
    assert_eq!(
        went("cargo build && cargo test", 101, Some(error)),
        [
            Went::Failed(Some(error.to_string())),
            Went::NotRun { failed: true }
        ]
    );
    // What a later look says of one of them is kept with what the first
    // look said of the other.
    let run = |text: &str| outcome(two, Ended::Background, Some(printed(text))).unwrap();
    let after = outcome(two, Ended::Ok, None)
        .unwrap()
        .with_output(run(&text));
    assert_eq!(after.runs[0].went, Went::Failed(Some(shown(FAILED))));
    assert_eq!(after.result, RunResult::Failed);
}

#[test]
fn a_check_before_the_tests_that_failed() {
    let error = "error[E0308]: mismatched types\nerror: could not compile `app` (lib) due to 1 previous error";
    let run = outcome(
        "cargo build && cargo test",
        ended(101),
        Some(printed(error)),
    )
    .unwrap();
    assert_eq!(
        (run.kind, run.result),
        (CheckKind::Check, RunResult::Failed)
    );
    // The folder is not there, so nothing ran.
    let error = "bash: line 1: cd: nope: No such file or directory";
    let run = outcome("cd nope && cargo test", ended(1), Some(printed(error))).unwrap();
    assert!(run.none_ran);
}

#[test]
fn a_later_look_at_the_same_run() {
    let run = |ended: Ended, text: Option<&str>| {
        outcome("cargo test 2>&1 | tail -3", ended, text.map(printed)).unwrap()
    };
    let known = run(Ended::Ok, Some(FAILED));
    let because = |run: &RunOutcome| run.unknown_because;
    // Its end says nothing new.
    let after = known.clone().updated(run(Ended::Ok, None));
    assert_eq!(after, known);
    // The output came after the end.
    let after = run(Ended::Background, None).updated(run(Ended::Ok, Some(OK)));
    assert_eq!(
        (after.result, after.line.as_deref()),
        (RunResult::Passed, Some(OK))
    );
    // It was stopped.
    let after = run(Ended::Background, None).updated(run(Ended::Stopped, None));
    assert_eq!(because(&after), Some("stopped before its end"));
    // It ran no test, and worked: that is no pass.
    let none = "test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 9 filtered out";
    let by_status = outcome("cargo test nope", Ended::Ok, None).unwrap();
    let shown = outcome("cargo test nope", Ended::Ok, Some(printed(none))).unwrap();
    assert!(shown.none_ran);
    assert!(by_status.clone().with_output(shown.clone()).none_ran);
    assert!(shown.updated(by_status).none_ran);
}

// ── Recorded outputs ────────────────────────────────────────────────

/// A way to run a command that hides its exit status, and what it leaves
/// of the output.
type Shape = (&'static str, fn(&[&str]) -> Vec<String>);

fn owned(lines: &[&str]) -> Vec<String> {
    lines.iter().map(|line| (*line).to_string()).collect()
}

fn last<const N: usize>(lines: &[&str]) -> Vec<String> {
    owned(&lines[lines.len().saturating_sub(N)..])
}

fn first<const N: usize>(lines: &[&str]) -> Vec<String> {
    owned(&lines[..lines.len().min(N)])
}

fn matching(lines: &[&str], pattern: &str) -> Vec<String> {
    let pattern = Regex::new(pattern).unwrap();
    let mut lines = lines.to_vec();
    lines.retain(|line| pattern.is_match(line));
    owned(&lines)
}

const SHAPES: &[Shape] = &[
    ("{} 2>&1 | tail -3", last::<3>),
    ("{} 2>&1 | tail -n 10", last::<10>),
    ("{} 2>&1 | tail -40", last::<40>),
    ("cd app && {} 2>&1 | tail -20", last::<20>),
    ("{} > out.log 2>&1; tail -20 out.log", last::<20>),
    ("{} 2>&1 | tee out.log", owned),
    ("{} 2>&1 | cat", owned),
    ("{} || true", owned),
    ("{}\nls > /dev/null", owned),
    ("{} 2>&1 | head -30", first::<30>),
    ("{} 2>&1 | head -5", first::<5>),
    ("{} 2>&1 | grep -E 'pass|fail'", |lines| {
        matching(lines, "pass|fail")
    }),
    ("{} 2>&1 | grep -iE 'pass|fail|error' | tail -5", |lines| {
        let lines = matching(lines, "(?i)pass|fail|error");
        lines[lines.len().saturating_sub(5)..].to_vec()
    }),
    ("{} 2>&1 | grep -v '^$' | tail -8", |lines| {
        let lines = matching(lines, ".");
        lines[lines.len().saturating_sub(8)..].to_vec()
    }),
    ("{} 2>&1 | wc -l", |lines| vec![lines.len().to_string()]),
    (
        "echo '== tests'; {} 2>&1 | tail -5; echo '== done'",
        |lines| {
            let mut out = vec!["== tests".to_string()];
            out.extend(last::<5>(lines));
            out.push("== done".to_string());
            out
        },
    ),
    ("{} 2>&1 | tail -5; echo \"exit: $?\"", |lines| {
        let mut out = last::<5>(lines);
        out.push("exit: 0".to_string());
        out
    }),
];

/// Of each recorded run it is known how it ended. However the command is
/// written, the result is that, or unknown.
#[test]
fn a_recorded_run_is_never_read_as_its_opposite() {
    let (mut known, mut all) = (0, 0);
    for run in recorded() {
        let lines: Vec<&str> = run.output.split('\n').collect();
        for (shape, leaves) in SHAPES {
            let command = shape.replace("{}", &run.command);
            let text = leaves(&lines).join("\n");
            let read = outcome(&command, Ended::Ok, Some(printed(&text)));
            let read = read.unwrap_or_else(|| panic!("not a run: {command}"));
            let place = format!("{}\n{command}\n{text}\n{read:?}", run.name);
            all += 1;
            match read.result {
                RunResult::Passed => {
                    // The last of several parts had no test: that is shown,
                    // and says nothing of those before it.
                    let is_empty_part = read.line.is_some_and(|line| line.contains(" 0 passed"));
                    assert!(run.code == 0 && (!run.none_ran || is_empty_part), "{place}")
                }
                RunResult::Failed => assert!(run.code != 0, "{place}"),
                RunResult::Unknown => {
                    assert!(!read.none_ran || run.none_ran || run.code != 0, "{place}");
                    continue;
                }
            }
            known += 1;
        }
    }
    assert!(known * 100 > all * 70, "{known} of {all} are known");
}

/// Nor when the record leaves out a part of the output.
#[test]
fn a_recorded_run_that_is_cut_is_never_read_as_its_opposite() {
    let (mut known, mut all) = (0, 0);
    for run in recorded() {
        let lines: Vec<&str> = run.output.split('\n').collect();
        let count = lines.len();
        let mut parts = Vec::new();
        for (to, from) in [
            (count / 3, 2 * count / 3),
            (count / 2, count.saturating_sub(2)),
            (1, count - 1),
        ] {
            if to < from {
                parts.push((Some(lines[..to].join("\n")), lines[from..].join("\n")));
            }
        }
        for to in [count / 3, count / 2, count - 1] {
            parts.push((None, lines[..to].join("\n")));
        }
        for command in [
            format!("{} || true", run.command),
            format!("{} 2>&1 | tail -100", run.command),
            format!("{}; ls", run.command),
        ] {
            for (start, text) in &parts {
                let printed = Printed {
                    text,
                    start: start.as_deref(),
                    end_cut: start.is_none(),
                };
                let read = outcome(&command, Ended::Ok, Some(printed)).unwrap();
                let place = format!("{}\n{command}\n{printed:?}\n{read:?}", run.name);
                all += 1;
                known += u32::from(read.result != RunResult::Unknown);
                match read.result {
                    RunResult::Passed => assert!(run.code == 0, "{place}"),
                    RunResult::Failed => assert!(run.code != 0, "{place}"),
                    RunResult::Unknown => {}
                }
            }
        }
    }
    assert!(known * 100 > all * 30, "{known} of {all} are known");
}

/// Two recorded runs after each other, in a script, a list or a loop: a
/// failure of one is not hidden by the other.
#[test]
fn a_recorded_run_does_not_hide_the_one_before_or_after_it() {
    type Both = fn(&[&str], &[&str]) -> Vec<String>;
    fn joined(a: &[&str], b: &[&str]) -> Vec<String> {
        owned(&[a, b].concat())
    }
    fn end<const N: usize>(a: &[&str], b: &[&str]) -> Vec<String> {
        last::<N>(&[a, b].concat())
    }
    const OF_BOTH: &[(&str, Both)] = &[
        ("./run-tests.sh 2>&1 | tail -5", end::<5>),
        ("./run-tests.sh 2>&1 | tail -30", end::<30>),
        ("./run-tests.sh 2>&1 | cat", joined),
        ("./run-tests.sh 2>&1 | head -30", |a, b| {
            first::<30>(&[a, b].concat())
        }),
        ("./run-tests.sh 2>&1 | grep -E 'pass|fail'", |a, b| {
            matching(&[a, b].concat(), "pass|fail")
        }),
        ("make -k test 2>&1 | tail -8", end::<8>),
        ("{a}; {b} | cat", joined),
        ("({a}; {b}) 2>&1 | tail -5", end::<5>),
        ("({a}; {b}) 2>&1 | tail -30", end::<30>),
        ("{a} 2>&1 | tail -3; {b} 2>&1 | tail -3", |a, b| {
            [last::<3>(a), last::<3>(b)].concat()
        }),
    ];
    // The same tool twice.
    const OF_ONE: &[(&str, Both)] = &[
        ("for i in 1 2; do {a}; done | cat", joined),
        ("for i in 1 2; do {a}; done 2>&1 | tail -8", end::<8>),
        ("for i in 1 2; do {a} 2>&1 | tail -3; done", |a, b| {
            [last::<3>(a), last::<3>(b)].concat()
        }),
        (
            "ls | while read i; do {a} $i; done 2>&1 | tail -30",
            end::<30>,
        ),
        ("ls | xargs -n1 {a} 2>&1 | tail -30", end::<30>),
    ];
    let runs = recorded();
    let lines: Vec<Vec<&str>> = runs
        .iter()
        .map(|run| run.output.split('\n').collect())
        .collect();
    let tool = |command: &str| {
        let segments = commands_in(command);
        segments.iter().find_map(run_at)
    };
    let tools: Vec<_> = runs.iter().map(|run| tool(&run.command)).collect();
    let (mut known, mut all, mut wrong) = (0, 0, Vec::new());
    for at in 0..runs.len() {
        let next = [1, 5, 23, 67].map(|step| ((at + step) % runs.len(), OF_BOTH));
        let same = (0..runs.len())
            .filter(|other| tools[*other] == tools[at] && other.abs_diff(at) < 4)
            .map(|other| (other, OF_ONE));
        for (other, shapes) in next.into_iter().chain(same) {
            let (a, b) = (&runs[at], &runs[other]);
            // Of tests and a check, the result is that of the tests.
            let kind = kind_of([at, other].into_iter().filter_map(|run| tools[run]));
            let failed = |of: Option<CheckKind>| {
                [at, other].into_iter().any(|run| {
                    let is_of = of.is_none() || tools[run].map(|tool| tool.kind) == of;
                    is_of && runs[run].code != 0 && !(of.is_some() && runs[run].none_ran)
                })
            };
            for (shape, leaves) in shapes {
                let command = shape.replace("{a}", &a.command).replace("{b}", &b.command);
                let text = leaves(&lines[at], &lines[other]).join("\n");
                let read = outcome(&command, Ended::Ok, Some(printed(&text)));
                let read = read.unwrap_or_else(|| panic!("not a run: {command}"));
                let place = format!("{} {}\n{command}\n{text}\n{read:?}", a.name, b.name);
                all += 1;
                known += u32::from(read.result != RunResult::Unknown);
                let is_wrong = match read.result {
                    RunResult::Passed => failed(kind),
                    RunResult::Failed => !failed(None),
                    RunResult::Unknown => false,
                };
                if is_wrong {
                    wrong.push(place);
                }
            }
        }
    }
    let count = wrong.len();
    assert!(
        wrong.is_empty(),
        "{count} of {all}:\n{}",
        wrong.join("\n\n")
    );
    assert!(known * 100 > all * 40, "{known} of {all} are known");
}
