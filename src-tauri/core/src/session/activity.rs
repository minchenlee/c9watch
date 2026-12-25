//! Activity timeline of one session: what the agent did, in time order.
//!
//! `c9watch activity <key>` and the session card's timeline both call
//! [`session_activity`]. The result is one [`SessionActivity`] object with
//! `schema: 1`, a `summary`, and `events` ordered by time.
//!
//! This module is the shared half. It owns the output types, the ordering,
//! the derived values and the privacy rules. Reading a provider's records is
//! done by one extractor per provider (`adapters::claude_code::activity`, `adapters::codex::activity`),
//! and [`session_activity_in`] holds the only `match` on the provider.
//!
//! # Contract for extractor authors
//!
//! An extractor returns a [`RawActivity`]: facts read from the records, in
//! the order they were read. It does not sort, number or count anything.
//!
//! What the extractor emits, one [`RawEvent`] each:
//!
//! - [`RawKind::Prompt`] for each prompt the user typed. No text.
//! - [`RawKind::FileEdit`] for each file a tool call changed. A patch that
//!   touches three files is three events with the same `call_id`.
//! - [`RawKind::Command`] for each shell command. `text` is the command as
//!   recorded, or `None` when the records do not give it as one plain
//!   string: [`assemble`] strips system tags, makes it one line and cuts it
//!   (see [`command_line`]), so the extractor must not do that itself.
//!   `recorded_as` says what kind of record the event comes from (see
//!   [`CommandRecord`]); `None` is a tool call record.
//! - [`RawKind::Subagent`] for each subagent that was started, with its end
//!   when the records show one.
//! - [`RawKind::ToolCall`] for each other tool call (reads, searches, web
//!   fetches, MCP tools, skills...), with a short `target` when the tool's
//!   arguments name one (a path, a pattern, a URL, a query). `assemble`
//!   cleans and cuts the target like a command.
//! - [`RawKind::Question`] for each question tool call (`AskUserQuestion`,
//!   `request_user_input`), with `ended_at` set to the time of its result,
//!   or `None` while it has no result.
//! - [`RawKind::TurnEnd`] where the records show that a turn ended, with the
//!   turn's duration and cost when they are known, and `aborted` when the
//!   records show that the user stopped the turn.
//!
//! `timestamp` is the RFC 3339 string of the record, unchanged and never
//! empty. For a tool call it is the time of the call, not of its result. The
//! one exception is a command from an execution record
//! ([`CommandRecord::Execution`]): that record is written when the command
//! has finished, so its time is the end. `call_id` is the tool call id when
//! the record has one, never an empty string.
//!
//! Text fields are never empty: an extractor gives `None` for a value it
//! does not know, and [`assemble`] leaves out a text that is empty once
//! cleaned.
//!
//! What [`assemble`] derives:
//!
//! - Order: a stable sort by timestamp, then by position in
//!   [`RawActivity::events`]. An event whose timestamp does not parse keeps
//!   its place after the event before it.
//! - `seq`: 0-based, assigned after the sort and after waits are added.
//! - `wait` events with reason `input`: from a turn end to the next prompt.
//!   If the agent acts again before a prompt (a command, an edit, a subagent,
//!   another tool call or a question), no wait is recorded for that turn end.
//! - `wait` events with reason `question`: from a [`RawKind::Question`] that
//!   has an `ended_at`.
//! - `durationMs` of commands, subagents and waits, from the two timestamps,
//!   unless the extractor gives `duration_ms` (used as given).
//! - `summary`: every count, `filesChanged`, `waitMs`, `activeMs` (the sum of
//!   turn durations), and `waitingSince`.
//! - `summary.waitingSince`: set when the record ends with the agent waiting
//!   for the user: the time of the last turn end, or of a question without
//!   a result, when no prompt and no agent action follows it. It says what
//!   the record shows, not whether the session is still running. An open
//!   wait is never a duration, so the output does not depend on the clock.
//! - `summary.startedAt` / `endedAt`: [`RawActivity::started_at`] and
//!   [`RawActivity::ended_at`], or the first and last event time when the
//!   extractor leaves them out.
//!
//! How cost is carried: the extractor computes it. [`RawActivity::cost`] is
//! the whole session and becomes `summary.cost`; [`RawKind::TurnEnd`] `cost`
//! is one turn. Both are an [`ActivityCost`]; its documentation defines each
//! field per provider. Set `cost` to `Some(usd)` only when every counted
//! token has a price in `cost.rs` (`get_pricing`, `get_codex_pricing`);
//! otherwise leave it `None` and still fill the token counts. [`assemble`]
//! sets `cost_available` from `cost`. Never invent a price. Sum floats in
//! record order, so the same records give the same bytes. Pick `model` with
//! [`primary_model`].
//!
//! The output must not depend on the clock, on `HashMap` iteration order or
//! on the machine: the golden files in `tests/fixtures/cli-golden/` are
//! compared byte for byte.
//!
//! # Privacy
//!
//! Command text, tool call targets and subagent descriptions are
//! conversation content. The
//! local CLI prints them like `c9watch view` does. [`compact`] removes them,
//! and `summary` never holds them. A subagent's `agentType` is metadata, as
//! `agentType` and `agentRole` are in `gateway/session_fields.json`: it is
//! cleaned and cut like the other texts, and [`compact`] keeps it. The
//! timeline is not served to remote clients.

use super::git_output::GitSaid;
use super::review::RunResult;
use super::review_runs::RunOutcome;
use super::sanitize::{strip_system_tags, truncate_chars};
use super::skipped_tests::EditedLines;
use super::source::{SessionIdentity, SessionProvider};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::Path;

/// Version of the `activity` output. Bump only for breaking changes; new
/// fields can be added without a bump.
pub const ACTIVITY_SCHEMA: u32 = 1;

/// A command (and a subagent description) is cut to this many characters.
pub const COMMAND_MAX_CHARS: usize = 200;

// ── Output ──────────────────────────────────────────────────────────

/// The activity timeline of one session.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionActivity {
    /// [`ACTIVITY_SCHEMA`].
    pub schema: u32,
    /// `provider:id`, as `list` prints it.
    pub session_key: String,
    pub session_id: String,
    pub provider: SessionProvider,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_path: Option<String>,
    pub summary: ActivitySummary,
    pub events: Vec<ActivityEvent>,
    /// The session's records are gone and this is the summary the local
    /// index kept (M14): `events` is empty. Left out when false.
    #[serde(default, skip_serializing_if = "is_false")]
    pub source_gone: bool,
}

/// Totals over [`SessionActivity::events`]. Holds no conversation content.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActivitySummary {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended_at: Option<String>,
    /// Number of `prompt` events.
    pub turns: u32,
    /// Distinct paths of the `fileEdit` events that did not fail, sorted.
    pub files_changed: Vec<String>,
    /// Number of `fileEdit` events that did not fail.
    pub file_edits: u32,
    /// Number of `command` events.
    pub commands: u32,
    /// Number of `subagent` events.
    pub subagents: u32,
    /// Number of `toolCall` events. Left out when 0, so summaries from
    /// before this kind read the same.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub tool_calls: u32,
    /// Number of `wait` events (closed waits only).
    pub waits: u32,
    /// Sum of the `wait` durations.
    pub wait_ms: u64,
    /// Set when the record ends with the agent waiting for the user: the
    /// time of the last turn end, or of a question that has no answer, with
    /// no prompt and no agent action after it. It describes the record
    /// only: it says nothing about whether the session is still running,
    /// and a session that was closed while waiting keeps it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waiting_since: Option<String>,
    /// Sum of the turn durations (`turnEnd.durationMs`).
    pub active_ms: u64,
    /// Cost of the whole session, when the records hold token usage.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cost: Option<ActivityCost>,
}

/// Token usage and its estimated cost, for a turn or for the session.
///
/// The token fields have the meaning of the same fields in
/// `cost::SessionCostRecord`, which differs between the providers because
/// the providers record usage differently:
///
/// | field | Claude Code | Codex |
/// |---|---|---|
/// | `inputTokens` | `input_tokens`: input that was neither read from nor written to the cache | `input_tokens`: all input, cached input included |
/// | `cachedInputTokens` | `cache_read_input_tokens` (not part of `inputTokens`) | `cached_input_tokens` (part of `inputTokens`) |
/// | `cacheWriteTokens` | `cache_creation_input_tokens` (not part of `inputTokens`) | always 0: Codex records no cache writes |
/// | `outputTokens` | `output_tokens` | `output_tokens`, reasoning included |
/// | `reasoningOutputTokens` | always 0: not recorded apart from the output | `reasoning_output_tokens` (part of `outputTokens`) |
/// | `totalTokens` | `inputTokens + outputTokens`: cache reads and writes are not in it | `total_tokens` as recorded (`inputTokens + outputTokens`) |
///
/// The price: Claude Code `cost::token_cost` over input, output, cache
/// writes (by lifetime) and cache reads; Codex `cost::estimate_codex_cost` over uncached
/// input, cached input and output. Claude Code usage is counted once per
/// message id, as in the `cost` command, which also adds the session's
/// subagents.
///
/// `cost` is `null` and `costAvailable` false when a counted model has no
/// price. The `cost` command prints `0` with `costAvailable: false` for the
/// same case; here it is `null` so that it cannot be added up by mistake.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActivityCost {
    /// USD. `null` when a counted model has no price: the tokens are still
    /// reported. This field is always printed.
    pub cost: Option<f64>,
    /// Whether `cost` is set. [`assemble`] keeps the two in step.
    pub cost_available: bool,
    /// The model with the most `totalTokens` in this turn or session; on a
    /// tie, the one read first (see [`primary_model`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    pub input_tokens: u64,
    pub cached_input_tokens: u64,
    pub cache_write_tokens: u64,
    pub output_tokens: u64,
    pub reasoning_output_tokens: u64,
    pub total_tokens: u64,
    /// Set only on a Claude Code summary the local index (M14) kept from a
    /// build that did not record cache writes: `cacheWriteTokens` is then
    /// 0 because it was not recorded, not because there were none (`cost`
    /// includes them). Left out when false.
    #[serde(default, skip_serializing_if = "is_false")]
    pub cache_write_tokens_unknown: bool,
}

/// The `model` of an [`ActivityCost`], the same rule for every provider:
/// the model with the most total tokens; on a tie, the first in `models`.
/// `models` holds each model once, with its total tokens, in the order the
/// models were first read. Empty names are skipped.
pub(crate) fn primary_model<'a>(
    models: impl IntoIterator<Item = (&'a str, u64)>,
) -> Option<String> {
    let mut best: Option<(&str, u64)> = None;
    for (model, tokens) in models {
        if model.is_empty() {
            continue;
        }
        if best.is_none_or(|(_, most)| tokens > most) {
            best = Some((model, tokens));
        }
    }
    best.map(|(model, _)| model.to_string())
}

impl ActivityCost {
    fn normalized(mut self) -> Self {
        self.cost_available = self.cost.is_some();
        self
    }
}

/// One entry of the timeline.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActivityEvent {
    /// Position in the timeline, from 0.
    pub seq: u32,
    /// RFC 3339, as recorded.
    pub timestamp: String,
    #[serde(flatten)]
    pub detail: ActivityDetail,
    /// Tool call id, when the event comes from a tool call.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub call_id: Option<String>,
}

/// What happened. `kind` names the variant; fields without a value are left
/// out.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum ActivityDetail {
    /// The user sent a prompt. The text is not included.
    Prompt,
    /// A tool call changed one file.
    FileEdit {
        tool: String,
        op: FileOp,
        /// Absolute for Claude Code; for Codex, relative to the session's
        /// folder when the file is in it. For a move, the new path.
        path: String,
        /// For a move, the old path.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        from_path: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        status: Option<ActivityStatus>,
    },
    /// A shell command.
    Command {
        tool: String,
        /// One line, at most [`COMMAND_MAX_CHARS`] characters. Left out when
        /// the records do not give the command as one plain string.
        /// Conversation content: [`compact`] removes it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        command: Option<String>,
        /// `command` was cut.
        #[serde(default, skip_serializing_if = "is_false")]
        truncated: bool,
        /// Only when the records hold the command's result.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        duration_ms: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        status: Option<ActivityStatus>,
        /// What kind of record the event comes from. Left out for a tool
        /// call record (the usual case): then `timestamp` is the time of the
        /// call.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        recorded_as: Option<CommandRecord>,
    },
    /// A subagent was started.
    Subagent {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        agent_type: Option<String>,
        /// Conversation content: [`compact`] removes it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        description: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        ended_at: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        duration_ms: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        status: Option<ActivityStatus>,
        /// `provider:id` of the subagent's own session, when it has one.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        child_session_key: Option<String>,
    },
    /// Any other tool call (read, search, web, MCP, skill...).
    ToolCall {
        tool: String,
        /// One line, at most [`COMMAND_MAX_CHARS`] characters: the path,
        /// pattern, URL or query the call names. Conversation content:
        /// [`compact`] removes it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        target: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        duration_ms: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        status: Option<ActivityStatus>,
    },
    /// The agent waited for the user, and the wait is over.
    Wait {
        reason: WaitReason,
        duration_ms: u64,
        ended_at: String,
    },
    /// A turn ended.
    TurnEnd {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        duration_ms: Option<u64>,
        /// Cost of this turn.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cost: Option<ActivityCost>,
        /// The user stopped the turn (Claude Code: a user line whose text,
        /// system tags removed, is exactly "[Request interrupted by user]"
        /// or "[Request interrupted by user for tool use]"; Codex:
        /// `turn_aborted`). Left out when false.
        #[serde(default, skip_serializing_if = "is_false")]
        aborted: bool,
    },
}

fn is_false(value: &bool) -> bool {
    !*value
}

fn is_zero(value: &u32) -> bool {
    *value == 0
}

/// The kind of record a `command` event comes from, when it is not a tool
/// call record.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CommandRecord {
    /// A record of a command that ran (Codex `item_completed` with a
    /// `CommandExecution` item). One per process. Its `timestamp` is the
    /// time the record was written, when the command had finished; with
    /// `durationMs` it started that long before.
    Execution,
    /// A `tools.exec_command(...)` call site found in a Codex code-mode
    /// script, for a rollout without execution records. It is not a record
    /// of a run: a call in a loop is one event, a call in a branch that did
    /// not run is still one, and it has no status or duration. Its
    /// `timestamp` and `callId` are the script's.
    ScriptCallSite,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FileOp {
    /// A new file.
    Add,
    /// Part of an existing file was changed.
    Edit,
    /// The whole file was written (new or replaced).
    Write,
    Delete,
    Move,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ActivityStatus {
    Ok,
    Error,
    /// The call has no result in the records.
    Pending,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum WaitReason {
    /// From a turn end to the next prompt.
    Input,
    /// From a question tool call to its result.
    Question,
}

// ── What an extractor returns ───────────────────────────────────────

/// What an extractor read from one session's records. See the module
/// documentation for the contract.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RawActivity {
    /// The session's working directory, as recorded.
    pub project_path: Option<String>,
    /// Timestamp of the first record. `None`: the first event's time.
    pub started_at: Option<String>,
    /// Timestamp of the last record. `None`: the last event's time.
    pub ended_at: Option<String>,
    /// In the order read. [`assemble`] sorts them.
    pub events: Vec<RawEvent>,
    /// Cost of the whole session. `None` when the records hold no usage.
    pub cost: Option<ActivityCost>,
    /// Facts only the review card uses (`session::review`). Never printed
    /// by `activity`. An extractor that does not fill it leaves the default.
    pub review: ReviewFacts,
}

/// What `session::review` needs beyond the timeline. Conversation content
/// (`last_agent_message`) stays here: the activity output never holds it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ReviewFacts {
    /// The git branch the session last recorded.
    pub git_branch: Option<String>,
    /// The git branch a command started on, by the command's call id, where
    /// the records give one.
    pub branches: Vec<(String, String)>,
    /// The folders the agent worked in, each with the time it is first
    /// recorded (RFC 3339), in time order.
    pub folders: Vec<(String, String)>,
    /// The last text the agent wrote (not a subagent's), as recorded.
    pub last_agent_message: Option<AgentMessage>,
    /// Lines added and removed by one tool call on one file, when the
    /// records give them. Several entries with the same call and path add up.
    pub line_counts: Vec<LineCount>,
    /// Exit code of a command, by the command's call id, when the records
    /// give one.
    pub exit_codes: Vec<(String, i64)>,
    /// The result of a test run or a check, by the command's call id: read
    /// from how the command ended and from what it printed. The output
    /// itself is not kept.
    pub runs: Vec<(String, RunOutcome)>,
    /// What else the records say about a command, by its call id. Left out
    /// where they say nothing of it.
    pub commands: HashMap<String, CommandFacts>,
    /// When a tool call that changed files ended (RFC 3339), by its call id,
    /// where the records say: one that waits for a permission ends later.
    pub edits_ended: HashMap<String, String>,
    /// The calls that started a subagent in a git worktree of its own.
    pub own_worktrees: HashSet<String>,
}

/// What the records say about a command beyond its text, its status and its
/// duration.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CommandFacts {
    /// The folder it started in, when that is not the one the agent works
    /// in: absolute, or from there.
    pub folder: Option<String>,
    /// It was refused: nothing ran.
    pub refused: bool,
    /// It went on in the background.
    pub background: bool,
    /// What git printed about the files that it changed.
    pub git: Vec<GitSaid>,
    /// Files that `rm`, `mv` or `sed` was given and that were not there.
    pub not_there: Vec<String>,
    /// Scripts that it was to start and that were not there.
    pub no_script: Vec<String>,
    /// Files that it was to read and that were not there, as its output names
    /// them.
    pub missing: Vec<String>,
    /// It is no known test run, and its output shows the result of one.
    pub shows_tests: Option<RunResult>,
    /// It is no known run, and its output ends with words of a failure: `1 of
    /// 812 checks FAILED`.
    pub says_failed: bool,
}

impl CommandFacts {
    /// Whether the file at `path` was not there to read.
    pub(crate) fn is_missing(&self, path: &str) -> bool {
        self.missing.iter().any(|missing| {
            let mut name = missing.as_str();
            while let Some(rest) = name.strip_prefix("./").or(name.strip_prefix("../")) {
                name = rest;
            }
            Path::new(path).ends_with(name)
        })
    }
}

impl ReviewFacts {
    /// Keeps the result of the command `call_id`, with what is known of it
    /// already: a run in the background has a result when it starts, one
    /// when it ends, and one each time the agent looks at its output.
    pub(crate) fn set_run(&mut self, call_id: &str, outcome: Option<RunOutcome>) {
        let Some(outcome) = outcome else {
            return;
        };
        match self.runs.iter_mut().find(|(id, _)| id == call_id) {
            Some((_, kept)) => *kept = kept.clone().updated(outcome),
            None => self.runs.push((call_id.to_string(), outcome)),
        }
    }

    /// Adds what a record says about the command `call_id`: of one with
    /// several records, the last says how it went.
    pub(crate) fn add_command(&mut self, call_id: &str, facts: CommandFacts) {
        if facts == CommandFacts::default() && !self.commands.contains_key(call_id) {
            return;
        }
        let kept = self.commands.entry(call_id.to_string()).or_default();
        let folder = facts.folder.or(kept.folder.take());
        *kept = CommandFacts { folder, ..facts };
    }

    /// The agent works in `folder` at `timestamp`, the latest so far.
    pub(crate) fn set_folder(&mut self, timestamp: &str, folder: &str) {
        if self.folders.last().is_none_or(|(_, last)| last != folder) {
            self.folders
                .push((timestamp.to_string(), folder.to_string()));
        }
    }

    /// Keeps the exit code of the command `call_id`.
    pub(crate) fn set_exit_code(&mut self, call_id: &str, code: i64) {
        match self.exit_codes.iter_mut().find(|(id, _)| id == call_id) {
            Some((_, kept)) => *kept = code,
            None => self.exit_codes.push((call_id.to_string(), code)),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct AgentMessage {
    /// RFC 3339, as recorded.
    pub timestamp: String,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct LineCount {
    pub call_id: Option<String>,
    /// As in the `fileEdit` event.
    pub path: String,
    pub added: u32,
    pub removed: u32,
    /// Tests that are now skipped or disabled, less those that no longer are
    /// ([`super::skipped_tests`]).
    pub skips: i32,
    /// The text that was changed and what became of it, each as one number:
    /// see `EditedLines::sides`.
    pub sides: Option<(u64, u64)>,
    /// The same without what is around it: see `EditedLines::parts`.
    pub parts: Option<(u64, u64)>,
    /// The names of the tests and functions that it took away, and of those
    /// that it wrote, each as one number: see `EditedLines::moved`.
    pub moved: (Vec<u64>, Vec<u64>),
    /// The same of the tests that run: see `EditedLines::tests`.
    pub tests: (Vec<u64>, Vec<u64>),
    /// Whether other tests can run now: see `EditedLines::chooses`.
    pub chooses: bool,
    pub before: Before,
}

/// What was in a file before an edit.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Before {
    /// The edit shows all that it takes away.
    #[default]
    Shown,
    /// There was no file: the lines that it adds are all of it.
    Nothing,
    /// So too, if there was none. The record would not say.
    Unsaid,
}

impl LineCount {
    pub(crate) fn new(call_id: Option<&str>, path: &str, lines: &EditedLines) -> Self {
        Self {
            call_id: call_id.map(str::to_string),
            path: path.to_string(),
            added: lines.added,
            removed: lines.removed,
            skips: lines.skips(),
            sides: lines.sides(),
            parts: lines.parts(),
            moved: lines.moved(),
            tests: lines.tests(),
            chooses: lines.chooses(),
            before: lines.before,
        }
    }

    /// Adds what the same call did elsewhere in the file.
    pub(crate) fn add(&mut self, other: &Self) {
        self.added += other.added;
        self.removed += other.removed;
        self.skips += other.skips;
        // Neither is all that it did.
        self.sides = None;
        self.parts = None;
        self.moved.0.extend(&other.moved.0);
        self.moved.1.extend(&other.moved.1);
        self.tests.0.extend(&other.tests.0);
        self.tests.1.extend(&other.tests.1);
        self.chooses |= other.chooses;
        if self.before == Before::Shown {
            self.before = other.before;
        }
    }
}

/// One fact from the records.
#[derive(Debug, Clone, PartialEq)]
pub struct RawEvent {
    /// RFC 3339, as recorded. For a tool call, the time of the call.
    pub timestamp: String,
    /// Tool call id, when the record has one.
    pub call_id: Option<String>,
    pub kind: RawKind,
}

impl RawEvent {
    pub(crate) fn new(timestamp: impl Into<String>, kind: RawKind) -> Self {
        Self {
            timestamp: timestamp.into(),
            call_id: None,
            kind,
        }
    }

    pub(crate) fn with_call_id(mut self, call_id: impl Into<String>) -> Self {
        self.call_id = Some(call_id.into());
        self
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum RawKind {
    /// The user typed a prompt.
    Prompt,
    /// A tool call changed one file. One event per file.
    FileEdit {
        /// Tool name as recorded (`Edit`, `Write`, `apply_patch`, ...).
        tool: String,
        op: FileOp,
        /// As recorded. For a move, the new path.
        path: String,
        /// For a move, the old path.
        from_path: Option<String>,
        /// `None` when the records do not say.
        status: Option<ActivityStatus>,
    },
    /// A shell command.
    Command {
        /// Tool name as recorded (`Bash`, `exec_command`, ...).
        tool: String,
        /// The command as recorded; `None` when the records do not give it
        /// as one plain string. [`assemble`] cleans and cuts it.
        text: Option<String>,
        /// Timestamp of the result record, when there is one.
        ended_at: Option<String>,
        /// Duration, when the records give one. Used instead of the
        /// difference between `ended_at` and the event's timestamp.
        duration_ms: Option<u64>,
        status: Option<ActivityStatus>,
        /// `None`: a tool call record.
        recorded_as: Option<CommandRecord>,
    },
    /// A subagent was started.
    Subagent {
        /// As recorded. [`assemble`] cleans and cuts it.
        agent_type: Option<String>,
        /// As recorded. [`assemble`] cleans and cuts it.
        description: Option<String>,
        /// Timestamp of the record that shows the subagent ended.
        ended_at: Option<String>,
        /// Duration, when the records give one. Used instead of the
        /// difference between `ended_at` and the event's timestamp.
        duration_ms: Option<u64>,
        status: Option<ActivityStatus>,
        /// `provider:id` of the subagent's own session, when it has one.
        child_session_key: Option<String>,
    },
    /// Any other tool call: a read, a search, a web fetch, an MCP tool...
    ToolCall {
        /// Tool name as recorded (`Read`, `mcp__notion__search`, ...).
        tool: String,
        /// What the call was about, from its arguments (a path, a pattern,
        /// a URL, a query). [`assemble`] cleans and cuts it.
        target: Option<String>,
        /// Timestamp of the result record, when there is one.
        ended_at: Option<String>,
        status: Option<ActivityStatus>,
    },
    /// A question tool call. With `ended_at` it becomes a `wait` event with
    /// reason `question`; without, it only sets `summary.waitingSince` when
    /// nothing follows it.
    Question {
        /// Timestamp of the answer (the call's result record).
        ended_at: Option<String>,
    },
    /// A turn ended. Starts an `input` wait that the next prompt closes.
    TurnEnd {
        duration_ms: Option<u64>,
        /// Cost of this turn.
        cost: Option<ActivityCost>,
        /// The records show that the user stopped the turn.
        aborted: bool,
    },
}

// ── Entry points ────────────────────────────────────────────────────

/// The activity timeline of `session_id`, read from the user's home.
pub fn session_activity(
    session_id: &str,
    provider: SessionProvider,
) -> Result<SessionActivity, String> {
    let home = dirs::home_dir().ok_or("Failed to get home directory")?;
    let index_path = super::local_index::default_index_path();
    session_activity_with_index(&home, session_id, provider, index_path.as_deref())
}

/// [`session_activity_in`]; when that fails and the session is absent from
/// the live data (no file of that id, [`session_ids_in`]), the summary the
/// local index at `index_path` kept for a session whose records are gone
/// (no events, `source_gone` set). Otherwise the original error: a
/// transcript that is there but cannot be read is not answered from the
/// index. When the index or its stored summary cannot be read, the
/// original error says so.
pub fn session_activity_with_index(
    home: &Path,
    session_id: &str,
    provider: SessionProvider,
    index_path: Option<&Path>,
) -> Result<SessionActivity, String> {
    use super::local_index::read::{gone_activity_state, GoneActivity};
    let error = match session_activity_in(home, session_id, provider) {
        Ok(activity) => return Ok(activity),
        Err(error) => error,
    };
    let Some(index_path) = index_path else {
        return Err(error);
    };
    if in_live_data(home, provider, session_id) {
        return Err(error);
    }
    match gone_activity_state(index_path, provider, session_id) {
        GoneActivity::Found { activity } => Ok(*activity),
        GoneActivity::NotKept => Err(error),
        GoneActivity::Unreadable { reason } => Err(format!("{error} ({reason})")),
    }
}

/// Whether `provider` has a session `session_id` under `home` (a Codex id
/// in any case), readable or not: the read rule's "present in live data".
fn in_live_data(home: &Path, provider: SessionProvider, session_id: &str) -> bool {
    let id = super::local_index::read::stored_id(provider, session_id);
    session_ids_in(home, provider, &id).is_ok_and(|ids| ids.contains(&id))
}

/// [`session_activity`] with the records read under the user home `home`.
///
/// The extractor is the provider's adapter
/// ([`ProviderAdapter::activity`](super::adapters::ProviderAdapter::activity)).
pub fn session_activity_in(
    home: &Path,
    session_id: &str,
    provider: SessionProvider,
) -> Result<SessionActivity, String> {
    let adapter = super::adapters::adapter(provider);
    if !adapter.capabilities().activity {
        return Err(not_supported(provider));
    }
    let raw = adapter.activity(home, session_id)?;
    Ok(assemble(provider, session_id, raw))
}

/// The ids of `provider`'s sessions under the user home `home` that start
/// with `prefix`, sorted and distinct: the sessions [`session_activity_in`]
/// can read. Only directory listings are read and nothing is written (no
/// cache), so a prefix can be resolved without side effects. A provider
/// without an extractor is the same error as in [`session_activity_in`].
pub fn session_ids_in(
    home: &Path,
    provider: SessionProvider,
    prefix: &str,
) -> Result<Vec<String>, String> {
    let adapter = super::adapters::adapter(provider);
    if !adapter.capabilities().activity {
        return Err(not_supported(provider));
    }
    Ok(adapter.activity_session_ids(home, prefix))
}

/// The providers that have an activity extractor, in display order.
pub fn activity_providers() -> Vec<SessionProvider> {
    super::adapters::registry().providers_with(|c| c.activity)
}

/// The error for a provider without an activity extractor.
pub(crate) fn not_supported(provider: SessionProvider) -> String {
    let supported: Vec<&str> = activity_providers()
        .into_iter()
        .map(SessionProvider::label)
        .collect();
    format!(
        "activity is not supported for {} sessions (supported: {})",
        provider.label(),
        supported.join(", "),
    )
}

/// `activity` without conversation content: no command text, no tool call
/// target and no subagent description. Paths, tool names, agent types, times and counts stay.
pub fn compact(mut activity: SessionActivity) -> SessionActivity {
    for event in &mut activity.events {
        match &mut event.detail {
            ActivityDetail::Command {
                command, truncated, ..
            } => {
                *command = None;
                *truncated = false;
            }
            ActivityDetail::Subagent { description, .. } => *description = None,
            ActivityDetail::ToolCall { target, .. } => *target = None,
            ActivityDetail::Prompt
            | ActivityDetail::FileEdit { .. }
            | ActivityDetail::Wait { .. }
            | ActivityDetail::TurnEnd { .. } => {}
        }
    }
    activity
}

/// A recorded command as the timeline prints it: system tags removed, one
/// line, at most [`COMMAND_MAX_CHARS`] characters. The flag says the text
/// was cut.
pub(crate) fn command_line(text: &str) -> (String, bool) {
    // `strip_system_tags` also turns every run of whitespace, line breaks
    // included, into one space.
    let line = strip_system_tags(text);
    let cut = truncate_chars(&line, COMMAND_MAX_CHARS);
    let truncated = cut.len() < line.len();
    (cut, truncated)
}

/// A recorded free text (a subagent's description or type) as the timeline
/// prints it: [`command_line`] without the flag, and `None` when nothing is
/// left.
fn free_text(text: Option<String>) -> Option<String> {
    text.map(|text| command_line(&text).0)
        .filter(|text| !text.is_empty())
}

// ── Assembly ────────────────────────────────────────────────────────

fn parse_millis(timestamp: &str) -> Option<i64> {
    chrono::DateTime::parse_from_rfc3339(timestamp)
        .ok()
        .map(|time| time.timestamp_millis())
}

/// Milliseconds from `start` to `end`; 0 when `end` is earlier.
fn millis_between(start: &str, end: &str) -> Option<u64> {
    let elapsed = parse_millis(end)?.checked_sub(parse_millis(start)?)?;
    Some(elapsed.max(0) as u64)
}

/// The wait that is open at one point of the timeline.
enum Waiting {
    No,
    /// A turn ended at this time and no prompt has followed. The index in
    /// the events right after that turn end, where the wait goes once it is
    /// closed: a later turn end must come after it.
    Input(String, usize),
    /// A question was asked at this time and has no answer.
    Question(String),
}

/// Turns what an extractor read into the timeline: sorts the events, adds
/// the waits, numbers the events and fills the summary. Pure: the same
/// input gives the same output, byte for byte.
pub(crate) fn assemble(
    provider: SessionProvider,
    session_id: &str,
    raw: RawActivity,
) -> SessionActivity {
    assemble_with_commands(provider, session_id, raw).0
}

/// The commands of a session as recorded, by the `seq` of their event.
pub(crate) type CommandTexts = std::collections::HashMap<u32, String>;

/// [`assemble`], and the commands as they were recorded. An event holds one
/// line of a command and at most [`COMMAND_MAX_CHARS`] characters: enough to
/// show, not to tell what the command does.
pub(crate) fn assemble_with_commands(
    provider: SessionProvider,
    session_id: &str,
    raw: RawActivity,
) -> (SessionActivity, CommandTexts) {
    // Stable order: time, then the order the extractor read them in. An
    // unreadable time takes the time of the event before it.
    let mut last_millis = i64::MIN;
    let mut ordered: Vec<(i64, usize, RawEvent)> = raw
        .events
        .into_iter()
        .enumerate()
        .map(|(index, event)| {
            if let Some(millis) = parse_millis(&event.timestamp) {
                last_millis = millis;
            }
            (last_millis, index, event)
        })
        .collect();
    ordered.sort_by_key(|(millis, index, _)| (*millis, *index));

    let mut events: Vec<ActivityEvent> = Vec::with_capacity(ordered.len());
    // The recorded command of each event, at the same index.
    let mut texts: Vec<Option<String>> = Vec::with_capacity(ordered.len());
    let mut waiting = Waiting::No;
    fn push(
        events: &mut Vec<ActivityEvent>,
        timestamp: String,
        call_id: Option<String>,
        detail: ActivityDetail,
    ) {
        events.push(ActivityEvent {
            seq: 0,
            timestamp,
            detail,
            call_id,
        });
    }

    for (_, _, event) in ordered {
        let RawEvent {
            timestamp,
            call_id,
            kind,
        } = event;
        match kind {
            RawKind::Prompt => {
                if let Waiting::Input(since, slot) = &waiting {
                    if let Some(duration_ms) = millis_between(since, &timestamp) {
                        let detail = ActivityDetail::Wait {
                            reason: WaitReason::Input,
                            duration_ms,
                            ended_at: timestamp.clone(),
                        };
                        let wait = ActivityEvent {
                            seq: 0,
                            timestamp: since.clone(),
                            detail,
                            call_id: None,
                        };
                        events.insert(*slot, wait);
                        texts.insert(*slot, None);
                    }
                }
                waiting = Waiting::No;
                push(&mut events, timestamp, call_id, ActivityDetail::Prompt);
            }
            RawKind::FileEdit {
                tool,
                op,
                path,
                from_path,
                status,
            } => {
                waiting = Waiting::No;
                let detail = ActivityDetail::FileEdit {
                    tool,
                    op,
                    path,
                    from_path,
                    status,
                };
                push(&mut events, timestamp, call_id, detail);
            }
            RawKind::Command {
                tool,
                text,
                ended_at,
                duration_ms,
                status,
                recorded_as,
            } => {
                waiting = Waiting::No;
                let (command, truncated) = match text.as_deref().map(command_line) {
                    Some((line, truncated)) if !line.is_empty() => (Some(line), truncated),
                    _ => (None, false),
                };
                let duration_ms = duration_ms
                    .or_else(|| ended_at.and_then(|end| millis_between(&timestamp, &end)));
                let detail = ActivityDetail::Command {
                    tool,
                    command,
                    truncated,
                    duration_ms,
                    status,
                    recorded_as,
                };
                push(&mut events, timestamp, call_id, detail);
                texts.push(text);
            }
            RawKind::Subagent {
                agent_type,
                description,
                ended_at,
                duration_ms,
                status,
                child_session_key,
            } => {
                waiting = Waiting::No;
                let duration_ms = duration_ms.or_else(|| {
                    ended_at
                        .as_deref()
                        .and_then(|end| millis_between(&timestamp, end))
                });
                let detail = ActivityDetail::Subagent {
                    agent_type: free_text(agent_type),
                    description: free_text(description),
                    ended_at,
                    duration_ms,
                    status,
                    child_session_key,
                };
                push(&mut events, timestamp, call_id, detail);
            }
            RawKind::ToolCall {
                tool,
                target,
                ended_at,
                status,
            } => {
                waiting = Waiting::No;
                let duration_ms = ended_at.and_then(|end| millis_between(&timestamp, &end));
                let detail = ActivityDetail::ToolCall {
                    tool,
                    target: free_text(target),
                    duration_ms,
                    status,
                };
                push(&mut events, timestamp, call_id, detail);
            }
            RawKind::Question { ended_at } => {
                let closed = ended_at.and_then(|end| {
                    millis_between(&timestamp, &end).map(|duration_ms| (end, duration_ms))
                });
                match closed {
                    Some((ended_at, duration_ms)) => {
                        waiting = Waiting::No;
                        let detail = ActivityDetail::Wait {
                            reason: WaitReason::Question,
                            duration_ms,
                            ended_at,
                        };
                        push(&mut events, timestamp, call_id, detail);
                    }
                    None => waiting = Waiting::Question(timestamp),
                }
            }
            RawKind::TurnEnd {
                duration_ms,
                cost,
                aborted,
            } => {
                // Two turn ends with nothing between them: the wait began
                // at the first, and is placed right after it.
                if !matches!(waiting, Waiting::Input(..)) {
                    waiting = Waiting::Input(timestamp.clone(), events.len() + 1);
                }
                let detail = ActivityDetail::TurnEnd {
                    duration_ms,
                    cost: cost.map(ActivityCost::normalized),
                    aborted,
                };
                push(&mut events, timestamp, call_id, detail);
            }
        }
        texts.resize(events.len(), None);
    }

    for (seq, event) in events.iter_mut().enumerate() {
        event.seq = seq as u32;
    }
    let commands: CommandTexts = events
        .iter()
        .zip(texts)
        .filter_map(|(event, text)| Some((event.seq, text?)))
        .collect();

    let mut summary = ActivitySummary {
        started_at: raw
            .started_at
            .or_else(|| events.first().map(|event| event.timestamp.clone())),
        ended_at: raw
            .ended_at
            .or_else(|| events.last().map(|event| event.timestamp.clone())),
        waiting_since: match waiting {
            Waiting::No => None,
            Waiting::Input(since, _) | Waiting::Question(since) => Some(since),
        },
        cost: raw.cost.map(ActivityCost::normalized),
        ..ActivitySummary::default()
    };
    let mut files = BTreeSet::new();
    for event in &events {
        match &event.detail {
            ActivityDetail::Prompt => summary.turns += 1,
            ActivityDetail::FileEdit { path, status, .. } => {
                if *status != Some(ActivityStatus::Error) {
                    summary.file_edits += 1;
                    files.insert(path.clone());
                }
            }
            ActivityDetail::Command { .. } => summary.commands += 1,
            ActivityDetail::Subagent { .. } => summary.subagents += 1,
            ActivityDetail::ToolCall { .. } => summary.tool_calls += 1,
            ActivityDetail::Wait { duration_ms, .. } => {
                summary.waits += 1;
                summary.wait_ms += duration_ms;
            }
            ActivityDetail::TurnEnd { duration_ms, .. } => {
                summary.active_ms += duration_ms.unwrap_or(0);
            }
        }
    }
    summary.files_changed = files.into_iter().collect();

    let activity = SessionActivity {
        schema: ACTIVITY_SCHEMA,
        session_key: SessionIdentity::new(provider, session_id).key(),
        session_id: session_id.to_string(),
        provider,
        project_path: raw.project_path,
        summary,
        events,
        source_gone: false,
    };
    (activity, commands)
}

// ── Test support ────────────────────────────────────────────────────

/// Helpers for the extraction tests: replay a corpus record through the
/// real entry point, and compare the result with its golden file.
///
/// ```ignore
/// use crate::session::activity::test_support::*;
/// let activity = corpus_activity(SessionProvider::Codex);
/// assert_matches_golden(GOLDEN_CODEX, &activity);
/// ```
#[cfg(test)]
pub(crate) mod test_support {
    use super::*;
    use crate::session::corpus_support;
    use std::path::PathBuf;

    /// Golden of `activity claudeCode:<corpus session>`.
    pub(crate) const GOLDEN_CLAUDE_CODE: &str = "activity-claude-code";
    /// Golden of `activity codex:<corpus session>`.
    pub(crate) const GOLDEN_CODEX: &str = "activity-codex";

    fn corpus_root() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/corpus")
    }

    fn golden_dir() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/cli-golden")
    }

    /// The corpus folder of a provider that has an activity extractor.
    pub(crate) fn corpus_dir_name(provider: SessionProvider) -> &'static str {
        match provider {
            SessionProvider::ClaudeCode => "claude-code",
            SessionProvider::Codex => "codex",
            other => panic!("no activity corpus for {other:?}"),
        }
    }

    /// `sessionId` of the provider's corpus sample, read from its manifest.
    pub(crate) fn corpus_session_id(provider: SessionProvider) -> String {
        corpus_support::sample_session_id(&corpus_root(), corpus_dir_name(provider))
    }

    /// A copy of the provider's corpus `home` in a new temp dir. Keep the
    /// `TempDir`: the copy is deleted when it is dropped.
    pub(crate) fn staged_corpus_home(provider: SessionProvider) -> (tempfile::TempDir, PathBuf) {
        let tmp = tempfile::tempdir().unwrap();
        let home =
            corpus_support::stage_home(&corpus_root(), corpus_dir_name(provider), tmp.path());
        (tmp, home)
    }

    /// The provider's corpus sample through [`session_activity_in`], the
    /// entry point the CLI and the app call.
    pub(crate) fn corpus_activity(provider: SessionProvider) -> SessionActivity {
        let (_tmp, home) = staged_corpus_home(provider);
        session_activity_in(&home, &corpus_session_id(provider), provider)
            .unwrap_or_else(|e| panic!("activity of the {provider:?} corpus sample: {e}"))
    }

    /// The bytes `c9watch activity <key> --pretty` prints for `activity`.
    pub(crate) fn golden_text(activity: &SessionActivity) -> String {
        serde_json::to_string_pretty(activity).unwrap() + "\n"
    }

    /// Compares `activity` with `tests/fixtures/cli-golden/<name>.json`,
    /// byte for byte and with no normalization. `UPDATE_GOLDEN=1` rewrites
    /// the file. `src-tauri/tests/cli_golden.rs` compares the binary's
    /// stdout with the same file.
    pub(crate) fn assert_matches_golden(name: &str, activity: &SessionActivity) {
        corpus_support::check_raw_golden(&golden_dir(), name, &golden_text(activity));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECRET: &str = "SECRET-MARKER-7f3a";

    fn at(seconds: u32) -> String {
        format!("2026-01-01T00:{:02}:{:02}.000Z", seconds / 60, seconds % 60)
    }

    fn command(seconds: u32, text: &str) -> RawEvent {
        RawEvent::new(
            at(seconds),
            RawKind::Command {
                tool: "Bash".to_string(),
                text: Some(text.to_string()),
                ended_at: None,
                duration_ms: None,
                status: None,
                recorded_as: None,
            },
        )
    }

    fn edit(seconds: u32, path: &str, status: Option<ActivityStatus>) -> RawEvent {
        RawEvent::new(
            at(seconds),
            RawKind::FileEdit {
                tool: "Edit".to_string(),
                op: FileOp::Edit,
                path: path.to_string(),
                from_path: None,
                status,
            },
        )
    }

    fn turn_end(seconds: u32, duration_ms: Option<u64>) -> RawEvent {
        RawEvent::new(
            at(seconds),
            RawKind::TurnEnd {
                duration_ms,
                cost: None,
                aborted: false,
            },
        )
    }

    fn prompt(seconds: u32) -> RawEvent {
        RawEvent::new(at(seconds), RawKind::Prompt)
    }

    fn priced(cost: f64) -> ActivityCost {
        ActivityCost {
            cost: Some(cost),
            // Wrong on purpose: `assemble` sets it from `cost`.
            cost_available: false,
            model: Some("claude-sonnet-4-5".to_string()),
            input_tokens: 1200,
            cached_input_tokens: 800,
            cache_write_tokens: 100,
            output_tokens: 300,
            reasoning_output_tokens: 0,
            total_tokens: 1500,
            cache_write_tokens_unknown: false,
        }
    }

    fn unpriced() -> ActivityCost {
        ActivityCost {
            cost: None,
            // Wrong on purpose: `assemble` sets it from `cost`.
            cost_available: true,
            model: Some("model-without-a-price".to_string()),
            input_tokens: 10,
            cached_input_tokens: 0,
            cache_write_tokens: 0,
            output_tokens: 5,
            reasoning_output_tokens: 2,
            total_tokens: 15,
            cache_write_tokens_unknown: false,
        }
    }

    /// A synthetic session with every kind of event: two turns, a closed
    /// input wait, an answered question, a finished subagent, a failed edit,
    /// and an open wait at the end. Not from any real record.
    fn synthetic() -> RawActivity {
        RawActivity {
            project_path: Some("/Users/dev/sample-project".to_string()),
            started_at: Some(at(0)),
            ended_at: Some(at(301)),
            // Out of time order on purpose.
            events: vec![
                turn_end(120, Some(119_000)),
                prompt(1),
                command(5, "cargo test --workspace").with_call_id("call-1"),
                RawEvent::new(
                    at(30),
                    RawKind::Subagent {
                        agent_type: Some("Explore".to_string()),
                        description: Some("Find the config loader".to_string()),
                        ended_at: Some(at(75)),
                        duration_ms: None,
                        status: Some(ActivityStatus::Ok),
                        child_session_key: None,
                    },
                )
                .with_call_id("call-2"),
                RawEvent::new(
                    at(20),
                    RawKind::FileEdit {
                        tool: "Write".to_string(),
                        op: FileOp::Write,
                        path: "/Users/dev/sample-project/src/b.rs".to_string(),
                        from_path: None,
                        status: Some(ActivityStatus::Ok),
                    },
                )
                .with_call_id("call-3"),
                edit(
                    80,
                    "/Users/dev/sample-project/src/a.rs",
                    Some(ActivityStatus::Ok),
                )
                .with_call_id("call-4"),
                edit(
                    85,
                    "/Users/dev/sample-project/src/a.rs",
                    Some(ActivityStatus::Ok),
                )
                .with_call_id("call-5"),
                edit(
                    90,
                    "/Users/dev/sample-project/src/denied.rs",
                    Some(ActivityStatus::Error),
                )
                .with_call_id("call-6"),
                prompt(180),
                RawEvent::new(
                    at(200),
                    RawKind::Question {
                        ended_at: Some(at(230)),
                    },
                )
                .with_call_id("call-7"),
                RawEvent::new(
                    at(240),
                    RawKind::Command {
                        tool: "Bash".to_string(),
                        text: Some("npm run check".to_string()),
                        ended_at: Some(at(252)),
                        duration_ms: None,
                        status: Some(ActivityStatus::Error),
                        recorded_as: None,
                    },
                )
                .with_call_id("call-8"),
                RawEvent::new(
                    at(300),
                    RawKind::TurnEnd {
                        duration_ms: Some(120_000),
                        cost: Some(priced(0.0125)),
                        aborted: false,
                    },
                ),
            ],
            cost: Some(priced(0.0325)),
            review: ReviewFacts::default(),
        }
    }

    fn assembled() -> SessionActivity {
        assemble(SessionProvider::ClaudeCode, "sample-session", synthetic())
    }

    fn kinds(activity: &SessionActivity) -> Vec<String> {
        let value = serde_json::to_value(activity).unwrap();
        value["events"]
            .as_array()
            .unwrap()
            .iter()
            .map(|event| event["kind"].as_str().unwrap().to_string())
            .collect()
    }

    #[test]
    fn assemble_orders_events_by_time_and_numbers_them() {
        let activity = assembled();
        assert_eq!(
            kinds(&activity),
            [
                "prompt", "command", "fileEdit", "subagent", "fileEdit", "fileEdit", "fileEdit",
                "turnEnd", "wait", "prompt", "wait", "command", "turnEnd",
            ]
        );
        let seqs: Vec<u32> = activity.events.iter().map(|event| event.seq).collect();
        assert_eq!(seqs, (0..13).collect::<Vec<u32>>());
        let times: Vec<i64> = activity
            .events
            .iter()
            .map(|event| parse_millis(&event.timestamp).unwrap())
            .collect();
        assert!(times.windows(2).all(|pair| pair[0] <= pair[1]), "{times:?}");
        assert_eq!(activity.schema, ACTIVITY_SCHEMA);
        assert_eq!(activity.session_key, "claudeCode:sample-session");
        assert_eq!(activity.session_id, "sample-session");
    }

    #[test]
    fn events_with_the_same_time_keep_the_order_they_were_read_in() {
        let raw = RawActivity {
            events: vec![
                command(10, "third"),
                command(5, "first"),
                edit(5, "second.rs", None),
                command(10, "fourth"),
                // No readable time: stays behind the event read before it.
                RawEvent::new("not a time", RawKind::Prompt),
            ],
            ..RawActivity::default()
        };
        let activity = assemble(SessionProvider::Codex, "id", raw);
        let order: Vec<String> = activity
            .events
            .iter()
            .map(|event| match &event.detail {
                ActivityDetail::Command { command, .. } => command.clone().unwrap(),
                ActivityDetail::FileEdit { path, .. } => path.clone(),
                other => format!("{other:?}"),
            })
            .collect();
        assert_eq!(order, ["first", "second.rs", "third", "fourth", "Prompt"]);
    }

    #[test]
    fn a_turn_end_followed_by_a_prompt_is_a_closed_input_wait() {
        let activity = assembled();
        let wait = &activity.events[8];
        assert_eq!(wait.timestamp, at(120));
        assert_eq!(wait.call_id, None);
        assert_eq!(
            wait.detail,
            ActivityDetail::Wait {
                reason: WaitReason::Input,
                duration_ms: 60_000,
                ended_at: at(180),
            }
        );
    }

    #[test]
    fn an_answered_question_is_a_closed_question_wait() {
        let activity = assembled();
        let wait = &activity.events[10];
        assert_eq!(wait.timestamp, at(200));
        assert_eq!(wait.call_id.as_deref(), Some("call-7"));
        assert_eq!(
            wait.detail,
            ActivityDetail::Wait {
                reason: WaitReason::Question,
                duration_ms: 30_000,
                ended_at: at(230),
            }
        );
    }

    #[test]
    fn the_last_turn_end_is_an_open_wait_and_not_an_event() {
        let activity = assembled();
        assert_eq!(activity.summary.waiting_since, Some(at(300)));
        assert_eq!(activity.summary.waits, 2);
        assert!(matches!(
            activity.events.last().unwrap().detail,
            ActivityDetail::TurnEnd { .. }
        ));
    }

    #[test]
    fn an_unanswered_question_is_waiting_since_its_call() {
        let question = |ended_at| RawEvent::new(at(40), RawKind::Question { ended_at });
        let raw = RawActivity {
            events: vec![prompt(1), question(None)],
            ..RawActivity::default()
        };
        let activity = assemble(SessionProvider::Codex, "id", raw);
        assert_eq!(kinds(&activity), ["prompt"]);
        assert_eq!(activity.summary.waiting_since, Some(at(40)));
        assert_eq!(activity.summary.waits, 0);

        // Anything after it means the agent is no longer waiting on it.
        let raw = RawActivity {
            events: vec![prompt(1), question(None), command(50, "ls")],
            ..RawActivity::default()
        };
        let activity = assemble(SessionProvider::Codex, "id", raw);
        assert_eq!(activity.summary.waiting_since, None);

        // A turn end after it: the session waits for input since then.
        let raw = RawActivity {
            events: vec![prompt(1), question(None), turn_end(60, None)],
            ..RawActivity::default()
        };
        let activity = assemble(SessionProvider::Codex, "id", raw);
        assert_eq!(activity.summary.waiting_since, Some(at(60)));
    }

    #[test]
    fn activity_after_a_turn_end_cancels_the_input_wait() {
        let raw = RawActivity {
            events: vec![
                prompt(1),
                turn_end(10, Some(9_000)),
                // The agent went on without a prompt.
                command(20, "ls"),
                prompt(30),
            ],
            ..RawActivity::default()
        };
        let activity = assemble(SessionProvider::ClaudeCode, "id", raw);
        assert_eq!(kinds(&activity), ["prompt", "turnEnd", "command", "prompt"]);
        assert_eq!(activity.summary.waits, 0);
        assert_eq!(activity.summary.waiting_since, None);
    }

    #[test]
    fn two_turn_ends_in_a_row_wait_from_the_first() {
        let raw = RawActivity {
            events: vec![
                prompt(1),
                turn_end(10, None),
                turn_end(12, None),
                prompt(40),
            ],
            ..RawActivity::default()
        };
        let activity = assemble(SessionProvider::ClaudeCode, "id", raw);
        let waits: Vec<&ActivityEvent> = activity
            .events
            .iter()
            .filter(|event| matches!(event.detail, ActivityDetail::Wait { .. }))
            .collect();
        assert_eq!(waits.len(), 1);
        assert_eq!(waits[0].timestamp, at(10));
        assert_eq!(activity.summary.wait_ms, 30_000);
        // `seq` order is time order: the wait comes right after the turn end
        // it starts at, before the second one. Before: after the second.
        let order: Vec<(String, String)> = activity
            .events
            .iter()
            .map(|event| {
                let kind = serde_json::to_value(event).unwrap()["kind"].clone();
                (kind.as_str().unwrap().to_string(), event.timestamp.clone())
            })
            .collect();
        let expected = [
            ("prompt", at(1)),
            ("turnEnd", at(10)),
            ("wait", at(10)),
            ("turnEnd", at(12)),
            ("prompt", at(40)),
        ]
        .map(|(kind, time)| (kind.to_string(), time));
        assert_eq!(order, expected);
        for (seq, event) in activity.events.iter().enumerate() {
            assert_eq!(event.seq as usize, seq);
        }
        assert!(activity
            .events
            .windows(2)
            .all(|pair| parse_millis(&pair[0].timestamp) <= parse_millis(&pair[1].timestamp)));
    }

    #[test]
    fn summary_counts_what_the_events_show() {
        let summary = assembled().summary;
        assert_eq!(summary.started_at, Some(at(0)));
        assert_eq!(summary.ended_at, Some(at(301)));
        assert_eq!(summary.turns, 2);
        // The failed edit is not a change.
        assert_eq!(summary.file_edits, 3);
        assert_eq!(
            summary.files_changed,
            [
                "/Users/dev/sample-project/src/a.rs",
                "/Users/dev/sample-project/src/b.rs"
            ]
        );
        assert_eq!(summary.commands, 2);
        assert_eq!(summary.subagents, 1);
        assert_eq!(summary.waits, 2);
        assert_eq!(summary.wait_ms, 90_000);
        assert_eq!(summary.active_ms, 239_000);
        let cost = summary.cost.unwrap();
        assert_eq!(cost.cost, Some(0.0325));
        assert!(cost.cost_available);
    }

    #[test]
    fn summary_times_fall_back_to_the_first_and_last_event() {
        let raw = RawActivity {
            events: vec![command(9, "b"), prompt(3)],
            ..RawActivity::default()
        };
        let summary = assemble(SessionProvider::Codex, "id", raw).summary;
        assert_eq!(summary.started_at, Some(at(3)));
        assert_eq!(summary.ended_at, Some(at(9)));

        let empty = assemble(SessionProvider::Codex, "id", RawActivity::default());
        assert_eq!(empty.summary, ActivitySummary::default());
        assert!(empty.events.is_empty());
        assert_eq!(empty.project_path, None);
    }

    #[test]
    fn durations_come_from_the_records() {
        let activity = assembled();
        let ActivityDetail::Subagent {
            duration_ms,
            ended_at,
            ..
        } = &activity.events[3].detail
        else {
            panic!("not a subagent: {:?}", activity.events[3]);
        };
        assert_eq!(*duration_ms, Some(45_000));
        assert_eq!(*ended_at, Some(at(75)));

        // No result record: no duration.
        let ActivityDetail::Command { duration_ms, .. } = &activity.events[1].detail else {
            panic!("not a command");
        };
        assert_eq!(*duration_ms, None);
        // A result record: its time minus the call's.
        let ActivityDetail::Command { duration_ms, .. } = &activity.events[11].detail else {
            panic!("not a command");
        };
        assert_eq!(*duration_ms, Some(12_000));

        // A recorded duration wins over the two timestamps.
        let raw = RawActivity {
            events: vec![RawEvent::new(
                at(1),
                RawKind::Command {
                    tool: "exec_command".to_string(),
                    text: Some("ls".to_string()),
                    ended_at: Some(at(9)),
                    duration_ms: Some(1_234),
                    status: None,
                    recorded_as: None,
                },
            )],
            ..RawActivity::default()
        };
        let activity = assemble(SessionProvider::Codex, "id", raw);
        let ActivityDetail::Command { duration_ms, .. } = &activity.events[0].detail else {
            panic!("not a command");
        };
        assert_eq!(*duration_ms, Some(1_234));
    }

    #[test]
    fn cost_without_a_price_is_null_and_keeps_the_tokens() {
        let raw = RawActivity {
            events: vec![RawEvent::new(
                at(5),
                RawKind::TurnEnd {
                    duration_ms: None,
                    cost: Some(unpriced()),
                    aborted: false,
                },
            )],
            cost: Some(unpriced()),
            ..RawActivity::default()
        };
        let activity = assemble(SessionProvider::Codex, "id", raw);
        let value = serde_json::to_value(&activity).unwrap();
        for cost in [&value["summary"]["cost"], &value["events"][0]["cost"]] {
            assert!(cost.as_object().unwrap().contains_key("cost"), "{cost}");
            assert!(cost["cost"].is_null(), "{cost}");
            assert_eq!(cost["costAvailable"], false);
            assert_eq!(cost["totalTokens"], 15);
            assert_eq!(cost["reasoningOutputTokens"], 2);
        }
        // A session with no usage at all has no cost object.
        let none = assemble(SessionProvider::Codex, "id", RawActivity::default());
        let value = serde_json::to_value(&none).unwrap();
        assert!(!value["summary"].as_object().unwrap().contains_key("cost"));
    }

    #[test]
    fn output_is_byte_stable_and_does_not_depend_on_the_input_order_of_equal_sets() {
        let first = serde_json::to_string_pretty(&assembled()).unwrap();
        for _ in 0..20 {
            assert_eq!(serde_json::to_string_pretty(&assembled()).unwrap(), first);
        }
        // The same events read in another order (times differ): same bytes.
        let mut reversed = synthetic();
        reversed.events.reverse();
        let other = assemble(SessionProvider::ClaudeCode, "sample-session", reversed);
        assert_eq!(serde_json::to_string_pretty(&other).unwrap(), first);
    }

    #[test]
    fn json_shape_is_camel_case_with_kind_tags_and_no_nulls() {
        let activity = assembled();
        let value = serde_json::to_value(&activity).unwrap();
        let keys: Vec<&str> = value
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        for key in [
            "schema",
            "sessionKey",
            "sessionId",
            "provider",
            "projectPath",
            "summary",
            "events",
        ] {
            assert!(keys.contains(&key), "{key} missing in {keys:?}");
        }
        assert_eq!(value["schema"], 1);
        assert_eq!(value["provider"], "claudeCode");
        assert_eq!(
            value["events"][0],
            serde_json::json!({"seq": 0, "timestamp": at(1), "kind": "prompt"})
        );
        assert_eq!(
            value["events"][2],
            serde_json::json!({
                "seq": 2, "timestamp": at(20), "kind": "fileEdit", "tool": "Write",
                "op": "write", "path": "/Users/dev/sample-project/src/b.rs", "status": "ok",
                "callId": "call-3",
            })
        );
        assert_eq!(
            value["events"][1],
            serde_json::json!({
                "seq": 1, "timestamp": at(5), "kind": "command", "tool": "Bash",
                "command": "cargo test --workspace", "callId": "call-1",
            })
        );
        // `schema` is printed first.
        let text = serde_json::to_string(&activity).unwrap();
        assert!(text.starts_with("{\"schema\":1,"), "{text}");
        // The only null is an unpriced cost, and this session is priced.
        assert!(!text.contains("null"), "{text}");
        // What is printed reads back as the same value.
        let back: SessionActivity = serde_json::from_str(&text).unwrap();
        assert_eq!(back, activity);
    }

    fn with_secrets() -> SessionActivity {
        let mut raw = synthetic();
        raw.events.push(command(
            100,
            &format!("curl -H 'Authorization: Bearer {SECRET}' https://example.invalid"),
        ));
        raw.events.push(RawEvent::new(
            at(101),
            RawKind::Subagent {
                agent_type: Some("general-purpose".to_string()),
                description: Some(format!("Rotate the token {SECRET}")),
                ended_at: None,
                duration_ms: None,
                status: Some(ActivityStatus::Pending),
                child_session_key: None,
            },
        ));
        assemble(SessionProvider::ClaudeCode, "sample-session", raw)
    }

    #[test]
    fn compact_drops_command_text_and_subagent_descriptions() {
        let full = with_secrets();
        let full_text = serde_json::to_string(&full).unwrap();
        assert_eq!(full_text.matches(SECRET).count(), 2, "{full_text}");

        let compacted = compact(full.clone());
        let text = serde_json::to_string(&compacted).unwrap();
        assert!(!text.contains(SECRET), "{text}");
        assert!(!text.contains("\"command\":"), "{text}");
        assert!(!text.contains("\"description\""), "{text}");
        assert!(!text.contains("\"truncated\""), "{text}");
        assert!(!text.contains("cargo test"), "{text}");

        // Everything else is unchanged.
        assert_eq!(compacted.summary, full.summary);
        assert_eq!(kinds(&compacted), kinds(&full));
        assert!(text.contains("\"kind\":\"command\",\"tool\":\"Bash\""));
        assert!(text.contains("/Users/dev/sample-project/src/a.rs"));
        assert!(text.contains("\"agentType\":\"general-purpose\""));
    }

    #[test]
    fn summary_never_holds_command_text_or_descriptions() {
        let full = with_secrets();
        let summary = serde_json::to_string(&full.summary).unwrap();
        assert!(!summary.contains(SECRET), "{summary}");
        assert!(!summary.contains("cargo test"), "{summary}");
        assert!(!summary.contains("config loader"), "{summary}");
    }

    #[test]
    fn command_line_strips_system_tags_and_makes_one_line() {
        let (line, truncated) = command_line(
            "<system-reminder>do not print</system-reminder>git status\n  && \tgit diff\r\n",
        );
        assert_eq!(line, "git status && git diff");
        assert!(!truncated);
        assert!(!line.contains('\n'));
        assert_eq!(command_line(""), (String::new(), false));
        assert_eq!(
            command_line("<command-name>/x</command-name>"),
            (String::new(), false)
        );
    }

    #[test]
    fn command_line_cuts_at_200_characters_on_a_char_boundary() {
        let exact = "a".repeat(COMMAND_MAX_CHARS);
        assert_eq!(command_line(&exact), (exact.clone(), false));

        let (line, truncated) = command_line(&format!("{exact}b"));
        assert_eq!(line, exact);
        assert!(truncated);

        // Multi-byte characters: 200 characters, not 200 bytes.
        let wide = "測".repeat(COMMAND_MAX_CHARS + 50);
        let (line, truncated) = command_line(&wide);
        assert_eq!(line.chars().count(), COMMAND_MAX_CHARS);
        assert_eq!(line.len(), COMMAND_MAX_CHARS * '測'.len_utf8());
        assert!(truncated);

        let wide_exact = "é".repeat(COMMAND_MAX_CHARS);
        assert_eq!(command_line(&wide_exact), (wide_exact.clone(), false));
    }

    #[test]
    fn a_long_command_is_cut_and_marked_in_the_event() {
        let raw = RawActivity {
            events: vec![command(1, &"x".repeat(500))],
            ..RawActivity::default()
        };
        let activity = assemble(SessionProvider::Codex, "id", raw);
        let value = serde_json::to_value(&activity).unwrap();
        assert_eq!(
            value["events"][0]["command"].as_str().unwrap().len(),
            COMMAND_MAX_CHARS
        );
        assert_eq!(value["events"][0]["truncated"], true);
    }

    #[test]
    fn an_unknown_or_empty_command_text_is_left_out() {
        let unknown = |seconds: u32, text: Option<&str>| {
            RawEvent::new(
                at(seconds),
                RawKind::Command {
                    tool: "exec_command".to_string(),
                    text: text.map(str::to_string),
                    ended_at: None,
                    duration_ms: None,
                    status: None,
                    recorded_as: None,
                },
            )
        };
        let raw = RawActivity {
            events: vec![
                unknown(1, None),
                unknown(2, Some("")),
                unknown(3, Some("  \n\t ")),
                unknown(4, Some("<system-reminder>only a tag</system-reminder>")),
            ],
            ..RawActivity::default()
        };
        let value = serde_json::to_value(assemble(SessionProvider::Codex, "id", raw)).unwrap();
        for event in value["events"].as_array().unwrap() {
            let object = event.as_object().unwrap();
            assert!(!object.contains_key("command"), "{event}");
            assert!(!object.contains_key("truncated"), "{event}");
        }
        assert_eq!(value["summary"]["commands"], 4);
        let text = value.to_string();
        assert!(!text.contains("\"\""), "an empty string is printed: {text}");
    }

    #[test]
    fn agent_type_is_cleaned_and_cut_like_other_text_and_kept_by_compact() {
        let long = "t".repeat(300);
        let subagent = |seconds: u32, agent_type: &str| {
            RawEvent::new(
                at(seconds),
                RawKind::Subagent {
                    agent_type: Some(agent_type.to_string()),
                    description: Some(String::new()),
                    ended_at: None,
                    duration_ms: None,
                    status: None,
                    child_session_key: None,
                },
            )
        };
        let raw = RawActivity {
            events: vec![
                subagent(1, &long),
                subagent(2, "Explore\n<system-reminder>x</system-reminder>  now"),
                subagent(3, " "),
            ],
            ..RawActivity::default()
        };
        let activity = compact(assemble(SessionProvider::ClaudeCode, "id", raw));
        let types: Vec<Option<String>> = activity
            .events
            .iter()
            .map(|event| match &event.detail {
                ActivityDetail::Subagent {
                    agent_type,
                    description,
                    ..
                } => {
                    assert_eq!(*description, None);
                    agent_type.clone()
                }
                other => panic!("{other:?}"),
            })
            .collect();
        assert_eq!(
            types,
            [
                Some("t".repeat(COMMAND_MAX_CHARS)),
                Some("Explore now".to_string()),
                None
            ]
        );
    }

    #[test]
    fn aborted_and_recorded_as_are_printed_only_when_set() {
        let raw = RawActivity {
            events: vec![
                RawEvent::new(
                    at(1),
                    RawKind::Command {
                        tool: "exec_command".to_string(),
                        text: None,
                        ended_at: None,
                        duration_ms: Some(5),
                        status: Some(ActivityStatus::Ok),
                        recorded_as: Some(CommandRecord::Execution),
                    },
                ),
                RawEvent::new(
                    at(2),
                    RawKind::Command {
                        tool: "exec_command".to_string(),
                        text: Some("ls".to_string()),
                        ended_at: None,
                        duration_ms: None,
                        status: None,
                        recorded_as: Some(CommandRecord::ScriptCallSite),
                    },
                ),
                RawEvent::new(
                    at(3),
                    RawKind::TurnEnd {
                        duration_ms: None,
                        cost: None,
                        aborted: true,
                    },
                ),
                turn_end(4, None),
            ],
            ..RawActivity::default()
        };
        let value = serde_json::to_value(assemble(SessionProvider::Codex, "id", raw)).unwrap();
        assert_eq!(
            value["events"],
            serde_json::json!([
                {"seq": 0, "timestamp": at(1), "kind": "command", "tool": "exec_command",
                    "durationMs": 5, "status": "ok", "recordedAs": "execution"},
                {"seq": 1, "timestamp": at(2), "kind": "command", "tool": "exec_command",
                    "command": "ls", "recordedAs": "scriptCallSite"},
                {"seq": 2, "timestamp": at(3), "kind": "turnEnd", "aborted": true},
                {"seq": 3, "timestamp": at(4), "kind": "turnEnd"},
            ])
        );
    }

    #[test]
    fn primary_model_has_the_most_tokens_and_the_first_wins_a_tie() {
        assert_eq!(primary_model([]), None);
        assert_eq!(primary_model([("", 10)]), None);
        assert_eq!(
            primary_model([("a", 5), ("b", 9), ("c", 9)]),
            Some("b".to_string())
        );
        assert_eq!(primary_model([("a", 0), ("", 7)]), Some("a".to_string()));
    }

    #[test]
    fn the_cost_block_prints_cache_writes() {
        let text = serde_json::to_string(&priced(1.0).normalized()).unwrap();
        assert_eq!(
            text,
            "{\"cost\":1.0,\"costAvailable\":true,\"model\":\"claude-sonnet-4-5\",\
             \"inputTokens\":1200,\"cachedInputTokens\":800,\"cacheWriteTokens\":100,\
             \"outputTokens\":300,\"reasoningOutputTokens\":0,\"totalTokens\":1500}"
        );
    }

    #[test]
    fn providers_without_an_extractor_get_an_explicit_error() {
        let home = tempfile::tempdir().unwrap();
        for provider in [
            SessionProvider::Cursor,
            SessionProvider::Pi,
            SessionProvider::Opencode,
        ] {
            let error = session_activity_in(home.path(), "some-id", provider).unwrap_err();
            assert_eq!(
                error,
                format!(
                    "activity is not supported for {} sessions (supported: Claude Code, Codex)",
                    provider.label()
                )
            );
        }
    }

    /// `src/lib/data/samples/activity-timeline.sample.json` is the synthetic
    /// session above, as `c9watch activity --pretty` would print it. The UI
    /// is developed against it, so it must always be what [`assemble`]
    /// produces. It is not a golden of any real record.
    /// `UPDATE_GOLDEN=1` rewrites it.
    #[test]
    fn ui_sample_is_the_assembled_synthetic_session() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../src/lib/data/samples");
        let activity = assemble(
            SessionProvider::ClaudeCode,
            "sample-0000-not-a-real-session",
            synthetic(),
        );
        crate::session::corpus_support::check_raw_golden(
            &dir,
            "activity-timeline.sample",
            &test_support::golden_text(&activity),
        );
        // The sample reads back into the output types.
        let text = std::fs::read_to_string(dir.join("activity-timeline.sample.json")).unwrap();
        let back: SessionActivity = serde_json::from_str(&text).unwrap();
        assert_eq!(back, activity);
    }

    /// The staging helper copies the corpus home unchanged, and the manifest
    /// helper reads the sample's id.
    #[test]
    fn test_support_stages_the_corpus_home() {
        use test_support::*;
        let cases = [
            (SessionProvider::ClaudeCode, ".claude/projects"),
            (SessionProvider::Codex, ".codex/sessions"),
        ];
        for (provider, dir) in cases {
            let (_tmp, home) = staged_corpus_home(provider);
            assert!(home.join(dir).is_dir(), "{provider:?}: {dir}");
            let id = corpus_session_id(provider);
            assert!(id.len() >= 32, "{provider:?}: {id}");
            // The sample goes through the real entry point.
            let activity = corpus_activity(provider);
            assert_eq!(activity.schema, ACTIVITY_SCHEMA);
            assert_eq!(activity.session_id, id);
            assert_eq!(activity.session_key, format!("{}:{id}", provider.as_key()));
            assert!(golden_text(&activity).ends_with("}\n"));
        }
    }
}
