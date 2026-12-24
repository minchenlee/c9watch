//! The results are in the shapes that Claude Code 2.1.357 wrote when it
//! ran against a stand-in for the API; the test output is made up.

use super::*;
use crate::session::review::RunResult;
use serde_json::json;

const PASSED: &str = "test result: ok. 12 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out";
const FAILED: &str =
    "test result: FAILED. 11 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out";
const FILE: &str = "/tmp/claude-501/-Users-dev-sample-project/s1/tasks/bqpf629m1.output";

fn ok(stdout: &str) -> (Value, Value) {
    (
        json!({"type": "tool_result", "content": stdout, "is_error": false}),
        json!({"stdout": stdout, "stderr": "", "interrupted": false, "isImage": false}),
    )
}

fn error(content: &str) -> (Value, Value) {
    (
        json!({"type": "tool_result", "content": content, "is_error": true}),
        json!(format!("Error: {content}")),
    )
}

/// The end, the exit code and the result of `command`.
fn read(command: &str, (block, result): &(Value, Value)) -> (Ended, Option<i64>, RunOutcome) {
    let status = if block["is_error"] == true {
        ActivityStatus::Error
    } else {
        ActivityStatus::Ok
    };
    let read = BashResult::read(block, Some(result), status);
    (
        read.ended,
        read.exit_code(),
        read.outcome(command).expect("a test run"),
    )
}

#[test]
fn a_run_that_ended_has_its_exit_code_and_its_output() {
    let (ended, code, run) = read("cargo test", &ok(PASSED));
    assert_eq!((ended, code), (Ended::Ok, Some(0)));
    assert_eq!(run.result, RunResult::Passed);
    assert_eq!(run.line.as_deref(), Some(PASSED));

    let failed = error(&format!("Exit code 101\n{FAILED}"));
    let (ended, code, run) = read("cargo test", &failed);
    assert_eq!((ended, code), (Ended::Failed(Some(101)), Some(101)));
    assert_eq!(run.result, RunResult::Failed);
    assert_eq!(run.line.as_deref(), Some(FAILED));

    // The status is `tail`'s, and the output has the result.
    let (_, _, run) = read("cargo test 2>&1 | tail -3", &ok(FAILED));
    assert_eq!(run.result, RunResult::Failed);
    let (_, _, run) = read("cargo test 2>&1 | tail -3", &ok("no such line"));
    assert_eq!(run.result, RunResult::Unknown);
    assert_eq!(run.unknown_because, Some("piped"));
}

#[test]
fn an_older_record_has_standard_error_on_its_own() {
    let result = json!({"stdout": "", "stderr": FAILED, "interrupted": false});
    let block = json!({"type": "tool_result", "content": FAILED});
    let (_, _, run) = read("cargo test || true", &(block, result));
    assert_eq!(run.result, RunResult::Failed);
}

#[test]
fn an_output_that_is_cut_is_not_read_as_all_of_it() {
    let start = format!("     Running tests/a.rs\n{PASSED}\n     Running tests/b.rs\n{PASSED}\n");
    let block = json!({
        "type": "tool_result",
        "content": format!("<persisted-output>\nOutput too large.\n{start}\n</persisted-output>"),
        "is_error": false,
    });
    let mut result = json!({"stdout": start, "stderr": "", "interrupted": false});
    let command = "cargo test --no-fail-fast; true";
    let (_, _, run) = read(command, &(block.clone(), result.clone()));
    assert_eq!(run.result, RunResult::Passed);
    // The record holds only the start: a third program may have failed.
    result["persistedOutputPath"] = json!("/Users/dev/.claude/projects/p/s1/tool-results/a.txt");
    result["persistedOutputSize"] = json!(90_000);
    let (_, _, run) = read(command, &(block, result));
    assert_eq!(run.result, RunResult::Unknown);

    // A failed one is cut in the middle: whose failure it was is not there.
    let cut =
        format!("Exit code 1\n{PASSED}\n\n... [20012 characters truncated] ...\n\nmake: done");
    let (_, _, run) = read("cargo test; make report", &error(&cut));
    assert_eq!(run.result, RunResult::Unknown);
}

#[test]
fn a_run_that_was_refused_or_stopped_has_no_result() {
    for text in [
        "Claude requested permissions to use Bash, but you haven't granted it yet.",
        "The user doesn't want to proceed with this tool use. The tool use was rejected.",
        "<tool_use_error>InputValidationError: Bash failed due to the following issue</tool_use_error>",
    ] {
        let (ended, code, run) = read("npm test", &error(text));
        assert_eq!((ended, code), (Ended::Refused, None), "{text}");
        assert!(run.none_ran, "{text}");
    }
    let (ended, _, run) = read(
        "npm test",
        &error("[Request interrupted by user for tool use]"),
    );
    assert_eq!(ended, Ended::Stopped);
    assert_eq!(run.unknown_because, Some("stopped before its end"));
    assert!(!run.none_ran);
    let (block, mut result) = ok("");
    result["interrupted"] = json!(true);
    assert_eq!(read("npm test", &(block, result)).0, Ended::Stopped);
    for text in [
        "Still running when the code stopped, so it gave no result. It may have run in part or in full.",
        "Command timed out after 2m 0.0s\nrunning 12 tests",
    ] {
        let (ended, code, run) = read("npm test", &error(text));
        assert_eq!((ended, code), (Ended::Stopped, None), "{text}");
        assert!(!run.none_ran, "{text}");
    }
}

#[test]
fn an_older_failure_has_no_exit_code() {
    let (ended, code, run) = read("cargo test", &error(&format!("running 12 tests\n{FAILED}")));
    assert_eq!((ended, code), (Ended::Failed(None), None));
    assert_eq!(run.result, RunResult::Failed);
    assert_eq!(run.line.as_deref(), Some(FAILED));
    // The tests of a hook, which did not let the command run.
    let hook = format!("PreToolUse:Bash hook error: [./check.sh]: {FAILED}");
    assert_eq!(read("cargo test", &error(&hook)).0, Ended::Refused);
}

/// In the shape that `REPL` calls of 2.1.3xx wrote on a Mac.
#[test]
fn a_run_from_the_code_of_a_repl_call() {
    let block = |content: &str, is_error: bool| json!({"type": "tool_result", "tool_use_id": "repl_1", "content": content, "is_error": is_error});
    let (_, mut result) = ok(PASSED);
    let (ended, code, run) = read("cargo test", &(block("", false), result.clone()));
    assert_eq!((ended, code), (Ended::Ok, Some(0)));
    assert_eq!(run.line.as_deref(), Some(PASSED));
    // Claude Code knows of a failure that the output does not show here.
    result["hiddenRunFailure"] = json!("tests");
    let (ended, _, run) = read("cargo test", &(block("", false), result.clone()));
    assert_eq!((ended, run.result), (Ended::Ok, RunResult::Unknown));
    let because = Some("Claude Code says that it hides a failure");
    assert_eq!(run.unknown_because, because);
    result["stdout"] = json!(FAILED);
    let (_, _, run) = read("cargo test; true", &(block("", false), result));
    assert_eq!(run.result, RunResult::Failed);
    // After its time limit it goes on in the background.
    let result = json!({"stdout": "", "stderr": "", "interrupted": false,
        "backgroundTaskId": "b1", "timedOutAfterMs": 120000});
    let (ended, code, run) = read("cargo test", &(block("", false), result));
    assert_eq!((ended, code), (Ended::Background, None));
    assert_eq!(run.result, RunResult::Unknown);
    let failed = block(&format!("Exit code 101\n{FAILED}"), true);
    let (ended, _, run) = read("cargo test", &(failed, Value::Null));
    assert_eq!(
        (ended, run.result),
        (Ended::Failed(Some(101)), RunResult::Failed)
    );
}

/// `command`, put in the background.
fn background(command: &str) -> BackgroundRun {
    let block = json!({
        "type": "tool_result",
        "content": format!(
            "Command running in background with ID: bqpf629m1. Output is being written to: \
             {FILE}. You will be notified when it completes."
        ),
        "is_error": false,
    });
    let result = json!({
        "stdout": "", "stderr": "", "interrupted": false,
        "backgroundTaskId": "bqpf629m1", "backgroundOutputPath": FILE,
    });
    let read = BashResult::read(&block, Some(&result), ActivityStatus::Ok);
    assert_eq!(read.exit_code(), None);
    let run = read.outcome(command).unwrap();
    assert_eq!(run.unknown_because, Some("in the background"));
    read.background_run("toolu_1", command).unwrap()
}

fn notification(status: &str, end: &str) -> String {
    format!(
        "<task-notification>\n<task-id>bqpf629m1</task-id>\n<tool-use-id>toolu_1</tool-use-id>\n\
         <output-file>{FILE}</output-file>\n<status>{status}</status>\n\
         <summary>Background command \"Run the tests\" {end}</summary>\n</task-notification>"
    )
}

#[test]
fn a_run_in_the_background_ends_with_its_notification() {
    let mut run = background("cargo test");
    let text = notification("failed", "failed with exit code 101");
    assert_eq!(run.notified(&text).unwrap().result, RunResult::Failed);
    assert_eq!(run.exit_code(), Some(101));

    let mut run = background("cargo test");
    let text = notification("completed", "completed (exit code 0)");
    assert_eq!(run.notified(&text).unwrap().result, RunResult::Passed);
    assert_eq!(run.exit_code(), Some(0));

    // The status is `tail`'s.
    let mut run = background("cargo test 2>&1 | tail -5");
    let ended = run.notified(&text).unwrap();
    assert_eq!(ended.result, RunResult::Unknown);
    assert_eq!(ended.unknown_because, Some("piped"));

    let mut run = background("cargo test");
    let killed = run.notified(&notification("killed", "was stopped"));
    assert_eq!(
        killed.unwrap().unknown_because,
        Some("stopped before its end")
    );

    // Another task's.
    let mut run = background("cargo test");
    let other = text
        .replace("bqpf629m1", "bzzzzzzz1")
        .replace("toolu_1", "toolu_2");
    assert_eq!(run.notified(&other), None);
}

#[test]
fn a_run_in_the_background_is_read_from_its_file() {
    let file = |content: &str, start: u64| {
        let lines = content.split('\n').count() as u64;
        json!({"type": "text", "file": {
            "filePath": FILE, "content": content, "numLines": lines,
            "startLine": start, "totalLines": start + lines - 1,
        }})
    };
    let read_back = |run: &mut BackgroundRun, path: &str, result: Value| {
        let file = ShownFile::read(&Value::Null, Some(&result)).unwrap();
        run.read_back(path, &file)
    };
    // Not at its end yet: a pass so far says nothing.
    let mut run = background("cargo test");
    let shown = read_back(&mut run, FILE, file(PASSED, 1)).unwrap();
    assert_eq!(shown.result, RunResult::Unknown);
    let shown = read_back(&mut run, FILE, file(FAILED, 1)).unwrap();
    assert_eq!(shown.result, RunResult::Failed);
    // At its end, with the line that Claude Code adds.
    let mut run = background("cargo test 2>&1 | tail -5");
    let content = format!("{PASSED}\n\n[exited with code 0]\n");
    let shown = read_back(&mut run, FILE, file(&content, 1)).unwrap();
    assert_eq!(shown.result, RunResult::Passed);
    assert_eq!(shown.line.as_deref(), Some(PASSED));
    assert_eq!(run.exit_code(), Some(0));
    // Another file.
    let other = "/tmp/other.output";
    assert_eq!(read_back(&mut run, other, file(&content, 1)), None);
}

#[test]
fn a_run_in_the_background_is_read_with_another_command() {
    let shown = |run: &mut BackgroundRun, command: &str, output: &str| {
        let (block, result) = ok(output);
        let shown = BashResult::read(&block, Some(&result), ActivityStatus::Ok);
        run.shown_by(command, &shown)
    };
    let mut run = background("cargo test");
    let output = format!("{FAILED}\n\n[exited with code 101]");
    let read = shown(&mut run, &format!("tail -5 {FILE}"), &output).unwrap();
    assert_eq!(read.result, RunResult::Failed);
    assert_eq!(read.line.as_deref(), Some(FAILED));
    assert_eq!(run.exit_code(), Some(101));

    let mut run = background("cargo test");
    let command = format!("sleep 60; grep 'test result' {FILE}");
    let read = shown(&mut run, &command, FAILED).unwrap();
    assert_eq!(read.result, RunResult::Failed);
    // Only the lines with a failure were asked for, and there are none.
    let read = shown(&mut run, &format!("grep -c FAILED {FILE}"), "0").unwrap();
    assert_eq!(read.result, RunResult::Unknown);
    // Another file, and another test run.
    assert_eq!(shown(&mut run, "tail -5 /tmp/other.log", FAILED), None);
    let command = format!("tail -5 {FILE}; npm test");
    assert_eq!(shown(&mut run, &command, FAILED), None);
}

#[test]
fn a_run_in_the_background_that_the_agent_stopped() {
    let mut run = background("npm test");
    assert_eq!(run.stopped("bzzzzzzz1"), None);
    let stopped = run.stopped("bqpf629m1").unwrap();
    assert_eq!(stopped.unknown_because, Some("stopped before its end"));
    // It had ended before.
    let mut run = background("npm test");
    run.notified(&notification("completed", "completed (exit code 0)"));
    assert_eq!(run.stopped("bqpf629m1"), None);
}

#[test]
fn only_test_runs_and_checks_are_followed_in_the_background() {
    let block = json!({"type": "tool_result", "content": "", "is_error": false});
    let result = json!({"backgroundTaskId": "b1", "backgroundOutputPath": FILE});
    let read = BashResult::read(&block, Some(&result), ActivityStatus::Ok);
    assert!(read.background_run("toolu_1", "npm run dev").is_none());
}

// ── The transcript of a subagent: what the model was shown ──────────

fn shown_to_a_subagent(content: &str) -> Value {
    json!({"type": "tool_result", "content": content, "is_error": false})
}

#[test]
fn a_subagents_run_is_read_from_what_the_model_was_shown() {
    let long = |shown: &str| {
        format!(
            "<persisted-output>\nOutput too large (61.5KB). Full output saved to: \
             /Users/dev/.claude/projects/p/s1/tool-results/a.txt\n\n\
             Preview (first 2KB):\n{shown}\n...\n</persisted-output>"
        )
    };
    let reminder = "<system-reminder>\nThe tests have FAILED before.\n</system-reminder>";
    let (passed, failed, unknown) = (RunResult::Passed, RunResult::Failed, RunResult::Unknown);
    for (command, content, result, line) in [
        ("cargo test", PASSED.to_string(), passed, Some(PASSED)),
        ("cargo test; true", FAILED.to_string(), failed, Some(FAILED)),
        (
            "cargo test -q",
            "(Bash completed with no output)".to_string(),
            passed,
            None,
        ),
        // The words are Claude Code's, not the runner's.
        (
            "cargo test | tail -3",
            format!("{PASSED}\n\n{reminder}\n"),
            passed,
            Some(PASSED),
        ),
        (
            "cd ../lib && cargo test; true",
            format!("{PASSED}\nShell cwd was reset to /Users/dev/sample-project"),
            passed,
            Some(PASSED),
        ),
        // Only the start: the end may have a failure.
        ("cargo test; true", long(PASSED), unknown, Some(PASSED)),
        ("cargo test; true", long(FAILED), failed, Some(FAILED)),
        ("cargo test", long(PASSED), passed, None),
    ] {
        let block = shown_to_a_subagent(&content);
        let read = BashResult::read(&block, None, ActivityStatus::Ok);
        assert_eq!((read.ended, read.exit_code()), (Ended::Ok, Some(0)));
        let run = read.outcome(command).unwrap();
        assert_eq!(run.result, result, "{command}: {content}");
        assert_eq!(run.line.as_deref(), line, "{command}: {content}");
    }
    let failed = json!({"type": "tool_result", "is_error": true,
        "content": format!("Exit code 101\n{FAILED}")});
    let read = BashResult::read(&failed, None, ActivityStatus::Error);
    assert_eq!(read.exit_code(), Some(101));
}

#[test]
fn a_subagents_run_in_the_background_is_followed() {
    let started = || {
        let content = format!(
            "Command running in background with ID: bqpf629m1. Output is being written to: \
             {FILE}. You will be notified when it completes."
        );
        let block = shown_to_a_subagent(&content);
        let read = BashResult::read(&block, None, ActivityStatus::Ok);
        assert_eq!(read.ended, Ended::Background);
        read.background_run("toolu_1", "cargo test").unwrap()
    };
    let read_back = |run: &mut BackgroundRun, content: &str| {
        let block = shown_to_a_subagent(content);
        run.read_back(FILE, &ShownFile::read(&block, None).unwrap())
    };
    let mut run = started();
    let shown = read_back(&mut run, &format!("1\t\n2\t{FAILED}\n3\t"));
    assert_eq!(shown.unwrap().result, RunResult::Failed);

    // Whether it is all there: the last line says so.
    let mut run = started();
    let shown = read_back(&mut run, &format!("1\t{PASSED}\n2\t"));
    assert_eq!(shown.unwrap().result, RunResult::Unknown);
    let content = format!("     1\u{2192}{PASSED}\n     2\u{2192}[exited with code 0]\n");
    let shown = read_back(&mut run, &content);
    assert_eq!(shown.unwrap().result, RunResult::Passed);
    assert_eq!(run.exit_code(), Some(0));
    assert!(ShownFile::read(&shown_to_a_subagent("File does not exist."), None).is_none());

    let stopped = shown_to_a_subagent(
        "{\"message\":\"Successfully stopped task: bqpf629m1\",\"task_id\":\"bqpf629m1\"}",
    );
    let task = stopped_task(&stopped, None).unwrap();
    assert!(started().stopped(&task).is_some());
}
