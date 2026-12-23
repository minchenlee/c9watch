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
//! - Refused, blocked or cancelled: `is_error` without `Exit code`.

use super::activity::{is_true, message_text, str_field};
use crate::session::activity::ActivityStatus;
use crate::session::review_runs::{outcome, Ended, Printed, RunOutcome};
use crate::session::subagents::extract_tag;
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
}

impl<'a> BashResult<'a> {
    /// `block` is the `tool_result`, `result` the `toolUseResult`.
    pub fn read(block: &'a Value, result: Option<&'a Value>, status: ActivityStatus) -> Self {
        let content = match block.get("content") {
            Some(Value::String(text)) => Cow::Borrowed(text.as_str()),
            content => Cow::Owned(message_text(content)),
        };
        let field = |key: &str| result.and_then(|result| str_field(result, key));
        let interrupted = result.is_some_and(|result| is_true(result, "interrupted"));
        if status == ActivityStatus::Error {
            let (ended, output) = match exit_code(&content) {
                Some((code, rest)) => (Ended::Failed(Some(code)), rest.to_string()),
                None if interrupted || content.contains("interrupted by user") => {
                    (Ended::Stopped, String::new())
                }
                None => (Ended::Refused, String::new()),
            };
            return Self::new(ended, Cow::Owned(output));
        }
        let task = field("backgroundTaskId");
        let moved = result.is_some_and(|result| is_true(result, "backgroundedByUser"));
        let first_line = content.lines().next().unwrap_or_default();
        if task.is_some() || moved || first_line.contains("running in background") {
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
        let output = match (field("stdout"), field("stderr").unwrap_or_default()) {
            (None, _) => content,
            (Some(stdout), "") => Cow::Borrowed(stdout),
            (Some(stdout), stderr) => Cow::Owned(format!("{stdout}\n{stderr}")),
        };
        let ended = if interrupted {
            Ended::Stopped
        } else {
            Ended::Ok
        };
        let mut ok = Self::new(ended, output);
        ok.end_cut = field("persistedOutputPath").is_some();
        ok
    }

    fn new(ended: Ended, output: Cow<'a, str>) -> Self {
        static CUT: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r"(?m)^\s*\.\.\. \[\d+ (?:characters|lines) truncated\] \.\.\.\s*$")
                .expect("a valid pattern")
        });
        let cut = CUT.find_iter(&output).last().map(|found| found.range());
        Self {
            ended,
            output,
            cut,
            end_cut: false,
            background: None,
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
        outcome(command, self.ended, self.printed())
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

    /// What `Read` shows of its output file: `file` of the result.
    pub fn read_back(&mut self, path: &str, file: &Value) -> Option<RunOutcome> {
        if path != self.output_path {
            return None;
        }
        let text = self.without_exit_line(str_field(file, "content")?);
        let number = |key: &str| file.get(key).and_then(Value::as_u64);
        let start = number("startLine").unwrap_or(1);
        let end = start + number("numLines").unwrap_or(0);
        let printed = Printed {
            text,
            start: (start > 1).then_some(""),
            end_cut: self.ended == Ended::Background
                || number("totalLines").is_some_and(|total| end <= total),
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
