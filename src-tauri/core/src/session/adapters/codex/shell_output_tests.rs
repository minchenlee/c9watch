//! The outputs are in the shapes that Codex's own code writes; the test
//! output is made up.

use super::*;
use crate::session::review::RunResult;
use serde_json::json;

const PASSED: &str = "test result: ok. 12 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out";
const FAILED: &str =
    "test result: FAILED. 11 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out";

/// What `exec_command` gives the model.
fn exec(end: &str, output: &str) -> ShellOutput {
    ShellOutput::read(Some(&json!(format!(
        "Chunk ID: 1a2b3c\nWall time: 1.2345 seconds\n{end}\nOriginal token count: 120\nOutput:\n{output}"
    ))))
}

fn result(output: &ShellOutput, command: &str) -> (RunResult, Option<&'static str>) {
    let run = output.outcome(command).expect("a test run");
    (run.result, run.unknown_because)
}

#[test]
fn how_a_command_ended() {
    let shell = |text: &str| ShellOutput::read(Some(&json!(text)));
    let ok = Some(Ended::Ok);
    let failed = |code| Some(Ended::Failed(Some(code)));
    for (output, ended) in [
        (exec("Process exited with code 0", ""), ok),
        (exec("Process exited with code 101", ""), failed(101)),
        (exec("Process running with session ID 7", ""), None),
        (
            shell("Exit code: 0\nWall time: 0.3 seconds\nOutput:\nhi"),
            ok,
        ),
        (
            shell("Exit code: 2\nWall time: 3 seconds\nTotal output lines: 900\nOutput:\nhi"),
            failed(2),
        ),
        (
            shell("{\"output\":\"hi\",\"metadata\":{\"exit_code\":1,\"duration_seconds\":0.1}}"),
            failed(1),
        ),
        (
            ShellOutput::read(Some(
                &json!({"content": "Exit code: 1\nOutput:\n", "success": false}),
            )),
            failed(1),
        ),
        (shell("aborted by user after 3.1s"), Some(Ended::Stopped)),
        (
            shell("Wall time: 3.1 seconds\naborted by user"),
            Some(Ended::Stopped),
        ),
        (shell("exec command rejected by user"), Some(Ended::Refused)),
        (
            shell("exec_command failed: CreateProcess { message: \"Rejected(…)\" }"),
            Some(Ended::Refused),
        ),
        (
            shell("apply_patch verification failed: Failed to find expected lines"),
            Some(Ended::Refused),
        ),
        (shell("Success. Updated the following files:"), None),
        (ShellOutput::read(None), None),
    ] {
        assert_eq!(output.ended, ended, "{output:?}");
    }
    // A line of the output is not a header.
    let printed = exec("Process exited with code 0", "Process exited with code 1\n");
    assert_eq!(printed.exit_code(), Some(0));
    assert_eq!(printed.status(), Some(ActivityStatus::Ok));
}

#[test]
fn an_execution_record() {
    let of = |status: &str, code: Option<i64>, output: &str| {
        let mut item = json!({"status": status, "aggregated_output": output});
        if let Some(code) = code {
            item["exit_code"] = json!(code);
        }
        ShellOutput::of_execution(&item)
    };
    assert_eq!(of("completed", Some(0), "").ended, Some(Ended::Ok));
    assert_eq!(
        of("failed", Some(1), "").ended,
        Some(Ended::Failed(Some(1)))
    );
    assert_eq!(of("declined", None, "").ended, Some(Ended::Refused));
    assert_eq!(of("in_progress", None, "").ended, None);
    assert_eq!(of("in_progress", None, "").outcome("npm test"), None);
    let old = ShellOutput::of_execution(&json!({"exit_code": 3, "aggregated_output": ""}));
    assert_eq!(old.ended, Some(Ended::Failed(Some(3))));

    let run = of("completed", Some(0), FAILED);
    assert_eq!(
        result(&run, "cargo test 2>&1 | tail -3"),
        (RunResult::Failed, None)
    );
    let run = of("declined", None, "").outcome("npm test").unwrap();
    assert!(run.none_ran);
}

#[test]
fn an_output_that_is_cut_in_the_middle_has_its_end() {
    let piped = "cargo test --no-fail-fast 2>&1 | tee log.txt";
    let done = "Process exited with code 0";
    for cut in [
        format!("{PASSED}\nrunning …512 tokens truncated…st result: ok. 1\n{PASSED}\n"),
        format!(
            "Warning: truncated output (original token count: 9000)\nTotal output lines: 700\n\n\
             {PASSED}\n…512 tokens truncated…\n{PASSED}\n"
        ),
        format!("{PASSED}\n... command output truncated for persistence ...\n{PASSED}\n"),
    ] {
        let cut = exec(done, &cut);
        assert!(cut.after_cut.is_some(), "{cut:?}");
        // Cargo says at the end when any of it failed.
        assert_eq!(result(&cut, piped), (RunResult::Passed, None), "{cut:?}");
        // The result of the first of two runs is not there.
        let two = "(cargo test -p a; cargo test -p b; cargo test -p c) 2>&1 | tee log.txt";
        assert_eq!(result(&cut, two), (RunResult::Unknown, Some("piped")));
    }
    let cut = exec(
        done,
        &format!("{FAILED}\n…512 tokens truncated…\n{PASSED}\n"),
    );
    assert_eq!(result(&cut, piped), (RunResult::Failed, None));
}

#[test]
fn a_command_that_goes_on_is_read_to_its_end() {
    let command = "cargo test 2>&1 | tee log.txt";
    let mut run = exec("Process running with session ID 7", "running 12 tests\n");
    assert_eq!(run.session, Some(7));
    assert_eq!(run.status(), None);
    assert_eq!(
        result(&run, command),
        (RunResult::Unknown, Some("in the background"))
    );
    run.go_on(exec("Process running with session ID 7", "test a ... ok\n"));
    assert_eq!(run.session, Some(7));
    run.go_on(exec("Process exited with code 0", &format!("{FAILED}\n")));
    assert_eq!((run.session, run.exit_code()), (None, Some(0)));
    assert_eq!(result(&run, command), (RunResult::Failed, None));
}

#[test]
fn a_very_long_output_is_not_kept() {
    let mut run = exec("Process running with session ID 7", PASSED);
    run.go_on(exec(
        "Process running with session ID 7",
        &"x".repeat(KEEP_OUTPUT_BYTES + 1),
    ));
    run.go_on(exec("Process exited with code 0", PASSED));
    assert_eq!(run.after_cut, Some(0));
    assert!(run.text.len() < KEEP_OUTPUT_BYTES);
    // Its end is.
    assert_eq!(
        result(&run, "cargo test 2>&1 | tee log.txt").0,
        RunResult::Passed
    );
}
