//! What a Codex rollout says about how a shell command ended and what it
//! printed.
//!
//! # Shapes
//!
//! From Codex's own code (0.180): `core/src/tools/context.rs`
//! (`exec_command`, `write_stdin`), `core/src/tools/mod.rs`
//! (`format_exec_output_for_model`), `rollout/src/policy.rs` (execution
//! records).
//!
//! - `exec_command` and `write_stdin`: lines such as `Wall time: 1.2
//!   seconds`, then `Output:` and the output. One of the lines is `Process
//!   exited with code 1`, or `Process running with session ID 7` for a
//!   command that goes on: `write_stdin` with that id gives the rest. A
//!   command that was not started has one line instead, such as
//!   `exec_command failed: CreateProcess { message: "Rejected(…)" }`.
//! - `shell`: the same with `Exit code: 1`, or a JSON object with `output`
//!   and `metadata.exit_code`.
//! - An execution record: `status`, `exit_code` and `aggregated_output`.
//!
//! A long output is cut in the middle (`…512 tokens truncated…`).

use crate::session::activity::{ActivityStatus, CommandFacts};
use crate::session::git_output::{git_said, missing_files, no_script, not_there};
use crate::session::review_runs::{outcome, Ended, Printed, RunOutcome};
use crate::session::review_unseen::{says_failed, shows_tests};
use regex::Regex;
use serde_json::Value;
use std::borrow::Cow;
use std::sync::LazyLock;

/// How a command ended and what it printed.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct ShellOutput {
    /// `None` when the record does not say.
    pub ended: Option<Ended>,
    /// The session of a command that goes on.
    pub session: Option<i64>,
    text: String,
    /// Where the text goes on after what the record leaves out.
    after_cut: Option<usize>,
}

impl ShellOutput {
    /// Reads the `output` of a tool call's output record.
    pub fn read(output: Option<&Value>) -> Self {
        let text = match output {
            Some(Value::String(text)) => Cow::Borrowed(text.as_str()),
            Some(Value::Array(items)) => Cow::Owned(
                items
                    .iter()
                    .filter_map(|item| item.get("text")?.as_str())
                    .collect::<Vec<_>>()
                    .join("\n"),
            ),
            Some(object @ Value::Object(_)) => match object.get("content") {
                Some(Value::String(text)) => Cow::Borrowed(text.as_str()),
                _ => return Self::of_json(object),
            },
            _ => Cow::Borrowed(""),
        };
        if text.trim_start().starts_with('{') {
            if let Ok(object) = serde_json::from_str::<Value>(&text) {
                return Self::of_json(&object);
            }
        }
        Self::of_text(&text)
    }

    fn of_json(object: &Value) -> Self {
        let code = object
            .pointer("/metadata/exit_code")
            .and_then(Value::as_i64);
        let text = object.get("output").and_then(Value::as_str);
        Self::new(code.map(ended_with), text.unwrap_or_default())
    }

    fn new(ended: Option<Ended>, text: &str) -> Self {
        static CUT: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(
                r"(?x)
                …\d+\ (?:tokens|chars)\ truncated…
                | \n\.\.\.\ command\ output\ truncated\ for\ persistence\ \.\.\.\n
                | \AWarning:\ truncated\ output\ .*\nTotal\ output\ lines:\ \d+\n",
            )
            .expect("a valid pattern")
        });
        // The text on both sides of a cut is not one line of the output.
        let mut kept = String::with_capacity(text.len());
        let mut after_cut = None;
        for (at, part) in CUT.split(text).enumerate() {
            if at > 0 {
                kept.push('\n');
                after_cut = Some(kept.len());
            }
            kept.push_str(part);
        }
        Self {
            ended,
            session: None,
            text: kept,
            after_cut,
        }
    }

    fn of_text(text: &str) -> Self {
        static LINE: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(
                r"^(?:(?:Process exited with code|Exit code:) (?<code>-?\d+)|Process running with session ID (?<session>\d+)|(?:Chunk ID|Wall time|Original token count|Total output lines): .*)$",
            )
            .expect("a valid pattern")
        });
        let (mut ended, mut session) = (None, None);
        let mut rest = text;
        loop {
            let (line, after) = rest.split_once('\n').unwrap_or((rest, ""));
            if line == "Output:" {
                let mut read = Self::new(ended, after);
                read.session = session;
                return read;
            }
            let Some(found) = LINE.captures(line) else {
                // Not a header: what is known without one.
                if line.starts_with("aborted by user") {
                    ended = Some(Ended::Stopped);
                } else if not_started(line) {
                    ended = Some(Ended::Refused);
                }
                return Self::new(ended, "");
            };
            let number = |name: &str| found.name(name)?.as_str().parse::<i64>().ok();
            ended = number("code").map(ended_with).or(ended);
            session = number("session").or(session);
            rest = after;
        }
    }

    /// Reads an execution record.
    pub fn of_execution(item: &Value) -> Self {
        let code = item.get("exit_code").and_then(Value::as_i64);
        let ended = match item.get("status").and_then(Value::as_str) {
            Some("declined") => Some(Ended::Refused),
            Some("completed") => Some(Ended::Ok),
            Some("failed") => Some(Ended::Failed(code)),
            Some(_) => None,
            None => code.map(ended_with),
        };
        let text = item.get("aggregated_output").and_then(Value::as_str);
        Self::new(ended, text.unwrap_or_default())
    }

    /// The exit code, when the record has one.
    pub fn exit_code(&self) -> Option<i64> {
        match self.ended? {
            Ended::Ok => Some(0),
            Ended::Failed(code) => code,
            _ => None,
        }
    }

    /// How the call ended, for the timeline.
    pub fn status(&self) -> Option<ActivityStatus> {
        match self.ended? {
            Ended::Ok => Some(ActivityStatus::Ok),
            Ended::Failed(_) | Ended::Stopped | Ended::Refused => Some(ActivityStatus::Error),
            Ended::Background => None,
        }
    }

    /// The result of `command`, when that is a test run or a check.
    pub fn outcome(&self, command: &str) -> Option<RunOutcome> {
        let ended = match self.ended {
            Some(ended) => ended,
            None if self.session.is_some() => Ended::Background,
            None => return None,
        };
        let from = self.after_cut.unwrap_or(0);
        let printed = Printed {
            text: &self.text[from..],
            start: self.after_cut.map(|_| &self.text[..from]),
            end_cut: ended == Ended::Background,
        };
        outcome(command, ended, Some(printed))
    }

    /// What else the record says about `command`.
    pub fn facts(&self, command: &str) -> CommandFacts {
        CommandFacts {
            folder: None,
            refused: self.ended == Some(Ended::Refused),
            background: self.session.is_some(),
            git: git_said(command, &self.text),
            not_there: not_there(command, &self.text),
            no_script: no_script(&self.text),
            missing: missing_files(&self.text),
            shows_tests: shows_tests(command, &self.text),
            says_failed: says_failed(command, &self.text),
        }
    }

    /// Adds what a later `write_stdin` call shows of the same command.
    pub fn go_on(&mut self, later: Self) {
        self.ended = later.ended;
        self.session = later.session;
        if self.text.len() > KEEP_OUTPUT_BYTES {
            self.text.clear();
            self.after_cut = Some(0);
        }
        let after_cut = later.after_cut.map(|at| self.text.len() + at);
        self.after_cut = after_cut.or(self.after_cut);
        self.text.push_str(&later.text);
    }
}

/// Whether the output of a call says that Codex did not start the command,
/// or did not apply the patch.
fn not_started(line: &str) -> bool {
    line.contains("rejected by user")
        || line.starts_with("apply_patch verification failed: ")
        || (line.starts_with("exec_command failed") && line.contains("CreateProcess"))
}

/// Of a command that goes on, about this much output is kept.
const KEEP_OUTPUT_BYTES: usize = 256 * 1024;

fn ended_with(code: i64) -> Ended {
    if code == 0 {
        Ended::Ok
    } else {
        Ended::Failed(Some(code))
    }
}

#[cfg(test)]
#[path = "shell_output_tests.rs"]
mod tests;
