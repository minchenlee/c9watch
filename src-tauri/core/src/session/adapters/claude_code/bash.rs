//! What a `Bash` result in a Claude Code transcript says about a test run
//! or a check, for the review card (`session::review_runs`).
//!
//! # Shapes
//!
//! Recorded with Claude Code 2.1.357. `content` is what the model was
//! shown, `toolUseResult` the record beside it.
//!
//! - Exit status 0: `toolUseResult.stdout` is the output, standard error
//!   included (older versions have a `stderr` of its own). Of an output
//!   over 30,000 characters it holds the start, with a
//!   `persistedOutputPath`.
//! - Any other: `is_error`, and `content` is `Exit code 1` and the output,
//!   cut in the middle (`... [20012 characters truncated] ...`).
//! - In the background (asked for, moved there by the person, or after its
//!   time limit): `toolUseResult.backgroundTaskId` and
//!   `backgroundOutputPath`. Its end is a `<task-notification>` with the
//!   exit code in its `<summary>`. The file ends with
//!   `[exited with code 1]`; the agent reads it with `Read`, `tail`...
//! - Refused, blocked or cancelled: `is_error` without `Exit code`. In 2025
//!   a command that failed had none either, only its output.
//! - `toolUseResult.hiddenRunFailure` (`tests`, `other`): Claude Code found
//!   that exit status 0 hides a failure.
//!
//! A command that the code of a `REPL` call runs has a call and a result of
//! its own (`isVirtual`), with an empty `content` and its output in
//! `toolUseResult.stdout`. One that still ran at the end of the code has
//! `is_error` and `Still running when the code stopped, …`.
//!
//! The transcript of a subagent has no `toolUseResult`, so `content` has to
//! tell all of this:
//!
//! - Of an output that is too long, the start is between
//!   `<persisted-output>` tags. No output is `(Bash completed with no
//!   output)`.
//! - The id and the file of a task in the background are in its text.
//! - `Read` gives numbered lines, and nothing on how many there are.

use super::activity::{is_true, message_text, str_field};
use crate::session::activity::{ActivityStatus, CommandFacts};
use crate::session::git_output::{git_said, missing_files, no_script, not_there};
use crate::session::review_runs::{outcome, Ended, Printed, RunOutcome};
use crate::session::review_unseen::{says_failed, shows_tests};
use crate::session::subagents::extract_tag;
use crate::session::test_output::{may_be_result, said_at_end, By, Said};
use regex::Regex;
use serde_json::Value;
use std::borrow::Cow;
use std::ops::Range;
use std::sync::LazyLock;

/// How a command ended and what it printed.
pub(super) struct BashResult<'a> {
    pub ended: Ended,
    output: Cow<'a, str>,
    /// Where the record leaves out some of the output.
    cut: Option<Range<usize>>,
    /// It leaves out the end.
    end_cut: bool,
    /// The task that goes on with it, and the file it prints to.
    background: Option<(String, String)>,
    /// Its exit status 0 hides a failure, as Claude Code says.
    hides_failure: bool,
}

/// Whether the text of an error says that the command did not get to its end.
fn is_stopped(content: &str) -> bool {
    content.contains("interrupted by user")
        || content.starts_with("Still running when the code stopped")
        || content.starts_with("Command timed out after")
}

/// Whether the text of an error without an exit code is the output of tests
/// that failed, not why the command did not run.
fn shows_failing_tests(content: &str) -> bool {
    const REFUSED: &[&str] = &[
        "<tool_use_error>",
        "hook error",
        "blocked by hook",
        "Permission to",
    ];
    let is_failed = |said| matches!(said, Said::Failed { by: By::Tests, .. });
    !REFUSED.iter().any(|text| content.contains(text))
        && may_be_result(content)
        && said_at_end(content).is_some_and(is_failed)
}

impl<'a> BashResult<'a> {
    /// `block` is the `tool_result`, `result` the `toolUseResult`.
    pub fn read(block: &'a Value, result: Option<&'a Value>, status: ActivityStatus) -> Self {
        let content = message_or_text(block);
        let field = |key: &str| result.and_then(|result| str_field(result, key));
        let interrupted = result.is_some_and(|result| is_true(result, "interrupted"));
        if status == ActivityStatus::Error {
            let (ended, output) = match exit_code(&content) {
                Some((code, rest)) => (Ended::Failed(Some(code)), rest.to_string()),
                None if interrupted || is_stopped(&content) => (Ended::Stopped, String::new()),
                None if shows_failing_tests(&content) => {
                    (Ended::Failed(None), content.into_owned())
                }
                None => (Ended::Refused, String::new()),
            };
            return Self::new(ended, Cow::Owned(output));
        }
        let stdout = field("stdout");
        // Without `stdout`, after what the command printed before it went on.
        static TASK: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r"(?m)^Command .*\bbackground(?:ed)?\b.*? with ID: ([\w-]+)")
                .expect("a valid pattern")
        });
        let task = field("backgroundTaskId").or_else(|| {
            let found = stdout.is_none().then(|| TASK.captures(&content))??;
            found.get(1).map(|id| id.as_str())
        });
        let moved = result.is_some_and(|result| is_true(result, "backgroundedByUser"));
        if task.is_some() || moved {
            let mut background = Self::new(Ended::Background, Cow::Borrowed(""));
            let path = field("backgroundOutputPath")
                .map(str::to_string)
                .or_else(|| {
                    let (_, rest) = content.split_once("Output is being written to: ")?;
                    let end = rest.find(".output")? + ".output".len();
                    Some(rest[..end].to_string())
                });
            background.background = task.map(|task| (task.to_string(), path.unwrap_or_default()));
            return background;
        }
        let (output, end_cut) = match (stdout, field("stderr").unwrap_or_default()) {
            (None, _) => match shown_output(&content) {
                (all, false) if all.len() == content.len() => (content, false),
                (output, end_cut) => (Cow::Owned(output.to_string()), end_cut),
            },
            (Some(stdout), "") => (Cow::Borrowed(stdout), false),
            (Some(stdout), stderr) => (Cow::Owned(format!("{stdout}\n{stderr}")), false),
        };
        let ended = if interrupted {
            Ended::Stopped
        } else {
            Ended::Ok
        };
        let mut ok = Self::new(ended, output);
        ok.end_cut = end_cut || field("persistedOutputPath").is_some();
        ok.hides_failure = field("hiddenRunFailure").is_some();
        ok
    }

    fn new(ended: Ended, mut output: Cow<'a, str>) -> Self {
        static CUT: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r"(?m)^\s*\.\.\. \[\d+ (?:characters|lines) truncated\] \.\.\.\s*$")
                .expect("a valid pattern")
        });
        // Claude Code's own words, after a command that left the project.
        static RESET: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r"(?m)^Shell cwd was reset to .+\s*\z").expect("a valid pattern")
        });
        if let Some(at) = RESET.find(&output).map(|found| found.start()) {
            match &mut output {
                Cow::Borrowed(text) => *text = &text[..at],
                Cow::Owned(text) => text.truncate(at),
            }
        }
        let cut = CUT.find_iter(&output).last().map(|found| found.range());
        Self {
            ended,
            output,
            cut,
            end_cut: false,
            background: None,
            hides_failure: false,
        }
    }

    /// The exit code, when the command ran to its end here.
    pub fn exit_code(&self) -> Option<i64> {
        match self.ended {
            Ended::Ok => Some(0),
            Ended::Failed(code) => code,
            _ => None,
        }
    }

    /// The result of `command`, when that is a test run or a check.
    pub fn outcome(&self, command: &str) -> Option<RunOutcome> {
        let outcome = outcome(command, self.ended, self.printed())?;
        Some(match self.hides_failure {
            true => outcome.doubted(),
            false => outcome,
        })
    }

    /// What else the result says about `command`.
    pub fn facts(&self, command: &str) -> CommandFacts {
        CommandFacts {
            folder: None,
            refused: self.ended == Ended::Refused,
            background: self.ended == Ended::Background,
            git: git_said(command, &self.output),
            not_there: not_there(command, &self.output),
            no_script: no_script(&self.output),
            missing: missing_files(&self.output),
            shows_tests: shows_tests(command, &self.output),
            says_failed: says_failed(command, &self.output),
        }
    }

    fn printed(&self) -> Option<Printed<'_>> {
        let (start, text) = match &self.cut {
            Some(cut) => (Some(&self.output[..cut.start]), &self.output[cut.end..]),
            None => (None, &*self.output),
        };
        matches!(self.ended, Ended::Ok | Ended::Failed(_)).then_some(Printed {
            text,
            start,
            end_cut: self.end_cut,
        })
    }

    /// The run that goes on in the background, if this is one.
    pub fn background_run(&self, call_id: &str, command: &str) -> Option<BackgroundRun> {
        let (task_id, output_path) = self.background.clone()?;
        outcome(command, Ended::Background, None)?;
        Some(BackgroundRun {
            call_id: call_id.to_string(),
            command: command.to_string(),
            task_id,
            output_path,
            ended: Ended::Background,
        })
    }
}

/// The output that `content` shows of a command that did not fail, and
/// whether that is only its start.
fn shown_output(content: &str) -> (&str, bool) {
    let mut shown = content.trim_end();
    while shown.ends_with("</system-reminder>") {
        let Some(at) = shown.rfind("<system-reminder>") else {
            break;
        };
        shown = shown[..at].trim_end();
    }
    if matches!(
        shown.trim(),
        "(Bash completed with no output)" | "Tool ran without output"
    ) {
        return ("", false);
    }
    let is_start = [
        "<persisted-output>",
        "<truncated-output>",
        "Output too large",
        "(output truncated",
    ];
    if !is_start.iter().any(|start| shown.starts_with(start)) {
        return (shown, false);
    }
    // The lines before the output are about it.
    let output = shown
        .split_once("Preview (first ")
        .map_or(shown, |(_, preview)| preview);
    let output = output.split_once('\n').map_or("", |(_, output)| output);
    let output = output
        .trim_end_matches("</persisted-output>")
        .trim_end_matches("</truncated-output>")
        .trim_end();
    (output.strip_suffix("\n...").unwrap_or(output), true)
}

/// What `Read` shows of a file.
pub(super) struct ShownFile<'a> {
    text: Cow<'a, str>,
    /// It begins after the file's first line.
    start_cut: bool,
    /// It ends before the last one. `None`: the record does not say.
    end_cut: Option<bool>,
}

impl<'a> ShownFile<'a> {
    /// `block` is the `tool_result`, `result` the `toolUseResult`.
    pub fn read(block: &Value, result: Option<&'a Value>) -> Option<Self> {
        if let Some(file) = result.and_then(|result| result.get("file")) {
            let number = |key: &str| file.get(key).and_then(Value::as_u64);
            let start = number("startLine").unwrap_or(1);
            let end = start + number("numLines").unwrap_or(0);
            return Some(Self {
                text: Cow::Borrowed(str_field(file, "content")?),
                start_cut: start > 1,
                end_cut: Some(number("totalLines").is_some_and(|total| end <= total)),
            });
        }
        // `12<tab>text`, or an arrow for the tab in older versions.
        static NUMBER: LazyLock<Regex> =
            LazyLock::new(|| Regex::new(r"^\s*(\d+)[\t→]").expect("a valid pattern"));
        let content = message_or_text(block);
        let first = NUMBER.captures(&content)?[1].parse::<u64>().ok()?;
        let lines = content.lines().map_while(|line| {
            let number = NUMBER.find(line)?;
            Some(&line[number.end()..])
        });
        Some(Self {
            text: Cow::Owned(lines.collect::<Vec<_>>().join("\n")),
            start_cut: first > 1,
            end_cut: None,
        })
    }
}

/// The text of a `tool_result`: a string, or its text blocks.
fn message_or_text(block: &Value) -> Cow<'_, str> {
    match block.get("content") {
        Some(Value::String(text)) => Cow::Borrowed(text.as_str()),
        content => Cow::Owned(message_text(content)),
    }
}

/// The task that a call stopped.
pub(super) fn stopped_task(block: &Value, result: Option<&Value>) -> Option<String> {
    let id = |value: &Value| str_field(value, "task_id").map(str::to_string);
    match result {
        Some(result) => id(result),
        None => id(&serde_json::from_str(&message_or_text(block)).ok()?),
    }
}

/// The exit code that a failed result starts with, and what follows it.
fn exit_code(content: &str) -> Option<(i64, &str)> {
    let rest = content.trim_start().strip_prefix("Exit code ")?;
    let (code, output) = rest.split_once('\n').unwrap_or((rest, ""));
    let digits: String = code
        .chars()
        .take_while(|c| c.is_ascii_digit() || *c == '-')
        .collect();
    Some((digits.parse().ok()?, output))
}

/// A test run or a check in the background.
#[derive(Debug, Clone)]
pub(super) struct BackgroundRun {
    pub call_id: String,
    command: String,
    task_id: String,
    /// The file it prints to; empty when it is not recorded.
    output_path: String,
    ended: Ended,
}

impl BackgroundRun {
    /// The exit code, once it is known.
    pub fn exit_code(&self) -> Option<i64> {
        match self.ended {
            Ended::Ok => Some(0),
            Ended::Failed(code) => code,
            _ => None,
        }
    }

    /// What a `<task-notification>` says about it; `None` when that is
    /// about another task.
    pub fn notified(&mut self, text: &str) -> Option<RunOutcome> {
        let is_it = |tag: &str, id: &str| extract_tag(text, tag).is_some_and(|tag| tag == id);
        if !is_it("task-id", &self.task_id) && !is_it("tool-use-id", &self.call_id) {
            return None;
        }
        static CODE: LazyLock<Regex> =
            LazyLock::new(|| Regex::new(r"exit code (-?\d+)\)?\s*$").expect("a valid pattern"));
        let code = extract_tag(text, "summary").and_then(|summary| {
            let code = CODE.captures(&summary)?;
            code[1].parse::<i64>().ok()
        });
        self.ended = match (code, extract_tag(text, "status")?.trim()) {
            (Some(0), _) | (None, "completed") => Ended::Ok,
            (Some(code), _) => Ended::Failed(Some(code)),
            (None, "failed") => Ended::Failed(None),
            (None, "killed" | "stopped") => Ended::Stopped,
            _ => return None,
        };
        outcome(&self.command, self.ended, None)
    }

    /// The agent stopped the task `task_id`.
    pub fn stopped(&mut self, task_id: &str) -> Option<RunOutcome> {
        if task_id != self.task_id || self.ended != Ended::Background {
            return None;
        }
        self.ended = Ended::Stopped;
        outcome(&self.command, self.ended, None)
    }

    /// What `Read` shows of its output file.
    pub fn read_back(&mut self, path: &str, file: &ShownFile) -> Option<RunOutcome> {
        if path != self.output_path {
            return None;
        }
        let text = self.without_exit_line(&file.text);
        let has_exit_line = text.len() < file.text.len();
        let printed = Printed {
            text,
            start: file.start_cut.then_some(""),
            end_cut: self.ended == Ended::Background || file.end_cut.unwrap_or(!has_exit_line),
        };
        outcome(&self.command, self.ended, Some(printed))
    }

    /// What a later command shows of its output file (`tail -20 <file>`).
    pub fn shown_by(&mut self, later: &str, shown: &BashResult) -> Option<RunOutcome> {
        if self.output_path.is_empty() || !later.contains(&self.output_path) {
            return None;
        }
        // One that runs tests too prints more than that.
        if outcome(later, Ended::Ok, None).is_some() {
            return None;
        }
        let mut printed = shown.printed()?;
        printed.text = self.without_exit_line(printed.text);
        let by_status = outcome(&self.command, self.ended, None)?;
        let text = format!(
            "{{ {}\n}} > '{}' 2>&1\n{later}",
            self.command, self.output_path
        );
        let Some(by_output) = outcome(&text, shown.ended, Some(printed)) else {
            return Some(by_status);
        };
        Some(by_status.with_output(by_output))
    }

    /// The text without the line that Claude Code ends the file with, and
    /// the exit code taken from it.
    fn without_exit_line<'t>(&mut self, text: &'t str) -> &'t str {
        static LINE: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r"(?m)^\[exited with code (-?\d+)\]\s*\z").expect("a valid pattern")
        });
        let Some(found) = LINE.captures(text) else {
            return text;
        };
        if let (Ended::Background, Ok(code)) = (self.ended, found[1].parse::<i64>()) {
            self.ended = if code == 0 {
                Ended::Ok
            } else {
                Ended::Failed(Some(code))
            };
        }
        &text[..found.get(0).expect("the match").start()]
    }
}

#[cfg(test)]
#[path = "bash_tests.rs"]
mod tests;
