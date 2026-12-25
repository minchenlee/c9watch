//! Claude Code half of the activity timeline: reads one session transcript
//! and returns the facts `activity::assemble` turns into the timeline.
//!
//! See the contract in `session/activity.rs`. The transcript is read once,
//! line by line; only the events and a few small lookup tables are kept.
//!
//! # What is read from which record
//!
//! Lines with `isSidechain: true` (a subagent's, in the record of the main
//! agent), lines that are not JSON and record types not named here add
//! nothing.
//!
//! - **Prompt**: a `user` line that is not `isMeta`, not a compaction
//!   summary, holds no `tool_result`, and whose text is not system content
//!   (`parser::is_system_content`: slash commands, task notifications, ...)
//!   and not an interrupt line (below). A line flagged
//!   `isVisibleInTranscriptOnly` is not treated differently: no record in
//!   the repository shows what that flag marks.
//! - **File edit**: a `tool_use` named in `away::EDIT_TOOLS`. `Write` is op
//!   `write`; `Edit`, `MultiEdit` and `NotebookEdit` are op `edit`. A call
//!   without a path is left out.
//! - **Command**: a `tool_use` named in `away::COMMAND_TOOLS` (`Bash`). Its
//!   text is `input.command` when that is a string; otherwise it has none.
//! - **Subagent**: a `tool_use` named in `away::SUBAGENT_TOOLS`. It ends
//!   like in `away.rs`: at its `tool_result`, unless that result is an
//!   async launch; then at the `<task-notification>` that names it.
//! - **Question**: a `tool_use` named `AskUserQuestion`; it ends at its
//!   `tool_result`.
//! - A `tool_use` id is used once. A call's `status` is `pending` until its
//!   `tool_result` is read, then `error` when the result has
//!   `is_error: true`, otherwise `ok`.
//!
//! # Turn ends
//!
//! Claude Code writes `system` / `turn_duration` (with `durationMs`) after a
//! turn, but not after every turn. The last assistant message of a turn has
//! `stop_reason: "end_turn"`. Both can describe the same turn end, so:
//!
//! - an `end_turn` message is held back, not emitted;
//! - a `turn_duration` line emits one turn end, at its own timestamp and
//!   with its `durationMs`, and drops the `end_turn` held back;
//! - an `end_turn` still held back when a prompt, a different assistant
//!   message or the end of the file is read becomes a turn end without a
//!   duration, at the timestamp of the last line of that message.
//!
//! When the user stops a turn, Claude Code writes a `user` line whose whole
//! text is "[Request interrupted by user]", or "[Request interrupted by user
//! for tool use]" when a tool call was stopped (that call's `tool_result`
//! has `is_error: true`). No `end_turn` follows. Such a line, when it is not
//! `isMeta` or a compaction summary, is held back like an `end_turn`, as an
//! aborted turn end at its own time: a `turn_duration` line that follows
//! takes its place (and keeps `aborted`), otherwise it becomes a turn end
//! without a duration. The text is compared with system tags removed
//! (`strip_system_tags`), as for prompts. It is ignored when a turn end was
//! already added and no prompt or assistant line came since. A typed prompt
//! that only starts with the marker is a prompt. Known limit: a prompt the
//! user types that is exactly a marker text cannot be told from the marker:
//! during a turn it ends the turn as aborted, and right after a finished
//! turn it is neither a prompt nor a turn end. The shape was checked against
//! one Claude Code 2.1.336 transcript (a `user` line with one text block
//! "[Request interrupted by user]", then the next prompt, no `turn_duration`); the
//! "for tool use" form is not in any record we have.
//!
//! Not handled, for want of a record that shows them: Stop hooks that keep
//! a turn going or end it (`stop_hook_summary` lines add nothing), and
//! `isVisibleInTranscriptOnly` lines.
//!
//! # Subagents
//!
//! A subagent has a transcript of its own, `<session>/subagents/**/
//! agent-<id>.jsonl`, with `isSidechain: true` on every line, and an
//! `agent-<id>.meta.json` beside it that names the call which started it.
//! The timeline shows that call; what the subagent ran and edited is read
//! for the review card only ([`subagents`]). Its lines are the same but for
//! two things (Claude Code 2.1.357):
//!
//! - There is no `toolUseResult`: see `bash.rs`, and [`InputLines`] for the
//!   lines of an edit.
//! - A `<task-notification>` comes in an `attachment` line, as a
//!   `queued_command`.
//!
//! # Cost
//!
//! One assistant message is written as several lines (one per content
//! block) that share `message.id` and repeat the same `usage`. Usage is
//! counted once per `message.id`, taking the last line read for that id.
//! A line without a `message.id` is counted on its own. What a message is
//! billed for comes from `claude_usage::billed_usage`, as in `cost.rs`:
//! `<synthetic>` messages are not counted, runs of the advisor tool are, at
//! the price of their own model. Subagents have transcripts of their own,
//! which `cost.rs` adds to the session and this timeline does not.
//!
//! A message belongs to the turn that is open when the next message, or the
//! turn end, is read. The price is `cost::token_cost`, summed in record
//! order; `cost` is `None` as soon as one counted message has a model
//! without a price. `model` follows `activity::primary_model`: the model
//! with the most `totalTokens` (input + output), the first one read on a
//! tie; advisor runs do not count for it. Cache writes are counted in `cacheWriteTokens`.

use super::bash::{stopped_task, BackgroundRun, BashResult, ShownFile};
use crate::session::activity::{
    primary_model, ActivityCost, ActivityStatus, AgentMessage, Before, FileOp, LineCount,
    RawActivity, RawEvent, RawKind, ReviewFacts,
};
use crate::session::away::{COMMAND_TOOLS, EDIT_TOOLS, SUBAGENT_TOOLS};
use crate::session::cache::{
    advance_incremental_entry, build_incremental_entry_parallel, open_regular, FileVersion,
    IncrementalEntry,
};
use crate::session::claude_files::{find_claude_session_file_under, subagent_transcripts};
use crate::session::claude_usage::{billed_usage, BilledUsage};
use crate::session::cost::{get_pricing, token_cost};
use crate::session::parallel_lines::{all_threads, map_lines};
use crate::session::parser::is_system_content;
use crate::session::review_subagents::SubagentActivity;
use crate::session::sanitize::strip_system_tags;
use crate::session::skipped_tests::EditedLines;
use crate::session::subagents::{extract_tag, SubagentStart};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// The question tool. `status::is_question_tool` also accepts `Question`,
/// which is a status label and never a recorded tool name.
const QUESTION_TOOL: &str = "AskUserQuestion";

/// Arguments that name what a tool call is about, first match wins: the
/// `target` of a `toolCall` event (`Read` and `Glob` paths, `Grep` and
/// `Glob` patterns, `WebFetch` URLs, `WebSearch` queries, `Skill` names).
const TARGET_KEYS: &[&str] = &[
    "file_path",
    "notebook_path",
    "url",
    "query",
    "pattern",
    "path",
    "skill",
];

/// The whole text of the user line Claude Code writes when the user stops
/// a turn: while the model answers, and while a tool runs. Only the first
/// is in a record we have (Claude Code 2.1.336); the second is the form
/// Claude Code writes next to the result of a stopped tool call.
const INTERRUPT_MARKERS: [&str; 2] = [
    "[Request interrupted by user]",
    "[Request interrupted by user for tool use]",
];

/// The activity of the Claude Code session `session_id`, read from the
/// transcript under `home/.claude/projects`.
///
/// A session without a transcript is an error, not an empty timeline.
pub(crate) fn extract(home: &Path, session_id: &str) -> Result<RawActivity, String> {
    let path = find_claude_session_file_under(home, session_id)
        .ok_or_else(|| format!("No Claude Code transcript found for session {session_id}"))?;
    let file =
        open_regular(&path).map_err(|e| format!("Failed to open {}: {e}", path.display()))?;
    let extractor = read_transcript(&path, &file)
        .map_err(|e| format!("Failed to read {}: {e}", path.display()))?;
    let mut activity = extractor.finish();
    if let Some(dir) = path.parent() {
        add_nested_subagents(
            &mut activity,
            &dir.join(session_id).join("subagents"),
            session_id,
        );
    }
    Ok(activity)
}

/// What the subagents of `session_id` did, for the review card. `activity`
/// is that of the main agent.
pub(crate) fn subagents(
    home: &Path,
    session_id: &str,
    activity: &RawActivity,
) -> Vec<SubagentActivity> {
    let Some(path) = find_claude_session_file_under(home, session_id) else {
        return Vec::new();
    };
    let folder = path.with_extension("").join("subagents");
    let mut transcripts = subagent_transcripts(vec![folder]);
    transcripts.sort();
    let starts: HashMap<String, SubagentStart> = transcripts
        .iter()
        .filter_map(|path| Some((agent_id(path)?.to_string(), SubagentStart::read(path)?)))
        .collect();
    let calls: HashSet<&str> = activity
        .events
        .iter()
        .filter_map(|event| event.call_id.as_deref())
        .collect();
    transcripts
        .iter()
        .filter_map(|path| {
            let file = open_regular(path).ok()?;
            let extractor = Extractor {
                is_subagent: true,
                ..Extractor::default()
            };
            let activity = read_whole(&file, file.metadata().ok()?.len(), extractor)
                .ok()?
                .finish();
            let start = agent_id(path).and_then(|id| starts.get(id));
            Some(SubagentActivity {
                shown_as: start.and_then(|start| start.call_in(&calls, &starts)),
                label: start.and_then(|start| start.label()),
                own_session: None,
                activity,
            })
        })
        .collect()
}

/// `<id>` of `agent-<id>.jsonl`.
fn agent_id(transcript: &Path) -> Option<&str> {
    transcript.file_stem()?.to_str()?.strip_prefix("agent-")
}

/// Transcripts from this size on are kept half-read while they are live.
const KEEP_MIN_BYTES: u64 = 1024 * 1024;
/// A transcript that has not changed for this long is not kept: it is read
/// once when its card opens, and does not grow.
const KEEP_MAX_AGE: Duration = Duration::from_secs(30 * 60);
/// Transcripts kept at once, least recently read out first.
const KEEP_MAX_ENTRIES: usize = 4;

/// The extractors of large live transcripts, as of their last complete
/// line. The app reads the open card's activity again every few seconds
/// while its session works; it then reads only what the file gained.
static KEPT: Mutex<Vec<(PathBuf, IncrementalEntry<Extractor>)>> = Mutex::new(Vec::new());

/// The extractor after every line of `file` (the transcript at `path`),
/// the last one without a newline included.
fn read_transcript(path: &Path, file: &File) -> std::io::Result<Extractor> {
    match read_transcript_once(path, file) {
        // Cut short by its writer meanwhile: read what it holds now.
        Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => read_transcript_once(path, file),
        read => read,
    }
}

fn read_transcript_once(path: &Path, file: &File) -> std::io::Result<Extractor> {
    let metadata = file.metadata()?;
    let stamp = FileVersion::from_metadata(&metadata)?;
    let live = metadata
        .modified()
        .is_ok_and(|time| time.elapsed().unwrap_or_default() < KEEP_MAX_AGE);
    // A one-shot command (it keeps its caches in `scan_store`) reads once.
    if stamp.len >= KEEP_MIN_BYTES && live && !crate::session::scan_store::is_enabled() {
        if let Some(extractor) = read_kept(path, file, stamp, Instant::now()) {
            return Ok(extractor);
        }
    }
    read_whole(file, stamp.len, Extractor::default())
}

/// `extractor` after every line in the first `len` bytes of `file`.
fn read_whole(file: &File, len: u64, mut extractor: Extractor) -> std::io::Result<Extractor> {
    // The records are parsed on this thread: handing the parsed values of a
    // whole transcript from thread to thread costs more than parsing them.
    let read = map_lines(file, len, all_threads(), <[u8]>::to_vec, |line, _| {
        extractor.ingest(parse_line(&line))
    })?;
    extractor.ingest(parse_line(&read.partial));
    Ok(extractor)
}

/// [`read_transcript`] through [`KEPT`]. `None` when the file cannot be
/// read this way (a line that is not UTF-8, a read error).
fn read_kept(path: &Path, file: &File, stamp: FileVersion, now: Instant) -> Option<Extractor> {
    let kept = || KEPT.lock().unwrap_or_else(|e| e.into_inner());
    // Taken out while it is read: another reader of the same transcript
    // then reads the whole file.
    let previous = {
        let mut kept = kept();
        let at = kept.iter().position(|(kept_path, _)| kept_path == path);
        at.map(|at| kept.swap_remove(at).1)
    };
    let entry = previous
        .and_then(|previous| {
            advance_incremental_entry(previous, file, stamp, now, |mut extractor, lines| {
                for line in lines {
                    extractor.ingest(parse_line(line.as_bytes()));
                }
                extractor
            })
        })
        .or_else(|| {
            build_incremental_entry_parallel(
                file,
                stamp,
                now,
                all_threads(),
                Extractor::default(),
                <[u8]>::to_vec,
                |extractor, line| extractor.ingest(parse_line(&line)),
            )
            .ok()
        })?;
    let mut extractor = entry.value.clone();
    if entry.offset < stamp.len {
        let mut file = file;
        let mut partial = Vec::new();
        file.seek(SeekFrom::Start(entry.offset)).ok()?;
        file.take(stamp.len - entry.offset)
            .read_to_end(&mut partial)
            .ok()?;
        for line in partial.split(|byte| *byte == b'\n') {
            extractor.ingest(parse_line(line));
        }
    }
    let mut kept = kept();
    kept.retain(|(kept_path, _)| kept_path != path);
    kept.push((path.to_path_buf(), entry));
    kept.retain(|(_, entry)| now.saturating_duration_since(entry.last_access) < KEEP_MAX_AGE);
    if kept.len() > KEEP_MAX_ENTRIES {
        kept.sort_by_key(|(_, entry)| std::cmp::Reverse(entry.last_access));
        kept.truncate(KEEP_MAX_ENTRIES);
    }
    Some(extractor)
}

/// The record on `line`; `None` for a line that is not a JSON object.
fn parse_line(line: &[u8]) -> Option<Value> {
    serde_json::from_slice::<Value>(line)
        .ok()
        .filter(Value::is_object)
}

/// Subagents launched inside another tool call (a REPL call), which no
/// Agent/Task call in the transcript shows: read from the session's
/// `subagents/*.meta.json` ([`crate::session::subagents::nested_subagents`]).
fn add_nested_subagents(activity: &mut RawActivity, subagents_dir: &Path, session_id: &str) {
    let known: std::collections::HashSet<String> = activity
        .events
        .iter()
        .filter(|event| matches!(event.kind, RawKind::Subagent { .. }))
        .filter_map(|event| event.call_id.clone())
        .collect();
    for sub in crate::session::subagents::nested_subagents(subagents_dir, session_id, &known, None)
    {
        let finished = sub.completed_at.is_some();
        activity.events.push(
            RawEvent::new(
                sub.started_at,
                RawKind::Subagent {
                    agent_type: Some(sub.agent_type),
                    description: Some(sub.description).filter(|d| !d.is_empty()),
                    ended_at: sub.completed_at,
                    duration_ms: None,
                    status: Some(if finished {
                        ActivityStatus::Ok
                    } else {
                        ActivityStatus::Pending
                    }),
                    child_session_key: None,
                },
            )
            .with_call_id(sub.id),
        );
    }
}

/// The ids of the Claude Code sessions under `home/.claude/projects` that
/// start with `prefix`, sorted and distinct: the names of the
/// `<project>/<id>.jsonl` files, without `agent-` files. Only directory
/// listings are read and nothing is written.
pub(crate) fn session_ids_under(home: &Path, prefix: &str) -> Vec<String> {
    let projects = home.join(".claude").join("projects");
    let mut ids = Vec::new();
    for project in std::fs::read_dir(projects).into_iter().flatten().flatten() {
        let project = project.path();
        if !project.is_dir() {
            continue;
        }
        for file in std::fs::read_dir(&project).into_iter().flatten().flatten() {
            let path = file.path();
            if path.extension().and_then(|ext| ext.to_str()) != Some("jsonl") {
                continue;
            }
            if let Some(id) = path.file_stem().and_then(|stem| stem.to_str()) {
                if id.starts_with(prefix) && !id.starts_with("agent-") {
                    ids.push(id.to_string());
                }
            }
        }
    }
    ids.sort();
    ids.dedup();
    ids
}

/// [`extract`] over the transcript's lines, one JSON record each, in file
/// order. The seam for unit tests (`extract` feeds the same `Extractor`
/// bytes).
#[cfg(test)]
pub(crate) fn extract_from_lines(lines: impl IntoIterator<Item = impl AsRef<str>>) -> RawActivity {
    let mut extractor = Extractor::default();
    for line in lines {
        extractor.ingest(parse_line(line.as_ref().as_bytes()));
    }
    extractor.finish()
}

/// Token and cost totals, for one turn or for the session.
#[derive(Debug, Clone, Default)]
struct UsageTotals {
    /// Model runs counted: one per message, more when it used the advisor.
    runs: u64,
    input: u64,
    output: u64,
    cache_write: u64,
    cache_read: u64,
    cost: f64,
    /// A counted message had a model without a price.
    unpriced: bool,
    /// Total tokens (input + output) per model, in the order the models
    /// were first read.
    models: Vec<(String, u64)>,
}

impl UsageTotals {
    fn add(&mut self, run: &BilledUsage) {
        let tokens = &run.tokens;
        self.runs += 1;
        self.input += tokens.input;
        self.output += tokens.output;
        self.cache_write += tokens.cache_write();
        self.cache_read += tokens.cache_read;
        self.cost += token_cost(&run.model, &run.speed, tokens);
        self.unpriced |= get_pricing(&run.model, &run.speed).is_none();
        if run.advisor {
            return;
        }
        let tokens = tokens.input + tokens.output;
        match self
            .models
            .iter_mut()
            .find(|(model, _)| *model == run.model)
        {
            Some((_, total)) => *total += tokens,
            None => self.models.push((run.model.clone(), tokens)),
        }
    }

    /// `None` when no message was counted. The token fields mean what they
    /// mean in `cost::SessionCostRecord` (see `activity::ActivityCost`):
    /// `total_tokens` is input + output, without cache reads and writes.
    fn to_cost(&self) -> Option<ActivityCost> {
        if self.runs == 0 {
            return None;
        }
        let cost = (!self.unpriced).then_some(self.cost);
        Some(ActivityCost {
            cost,
            cost_available: cost.is_some(),
            model: primary_model(
                self.models
                    .iter()
                    .map(|(model, tokens)| (model.as_str(), *tokens)),
            ),
            input_tokens: self.input,
            cached_input_tokens: self.cache_read,
            cache_write_tokens: self.cache_write,
            output_tokens: self.output,
            reasoning_output_tokens: 0,
            total_tokens: self.input + self.output,
            cache_write_tokens_unknown: false,
        })
    }
}

/// An assistant message that ended its turn, or the line that says the
/// user stopped it, held back until the next record shows whether a
/// `turn_duration` line describes the same end.
#[derive(Debug, Clone)]
struct HeldTurnEnd {
    message_id: Option<String>,
    timestamp: String,
    /// The user stopped the turn.
    aborted: bool,
}

/// The lines that an edit call adds and removes, by its input: what the
/// record of a subagent has. The result says whether the edit was made.
#[derive(Debug, Clone)]
struct InputLines {
    lines: EditedLines,
    /// Right only when the file is new: what a `Write` replaces is not
    /// recorded.
    of_new_file: bool,
}

impl InputLines {
    fn of(tool: &str, path: &str, input: &Value) -> Option<Self> {
        let mut lines = EditedLines::of(path);
        let mut replace = |edit: &Value| {
            // How often is not recorded.
            if is_true(edit, "replace_all") {
                return None;
            }
            let (old, new) = (
                str_field(edit, "old_string")?,
                str_field(edit, "new_string")?,
            );
            lines.replace(old, new);
            Some(())
        };
        match tool {
            "Edit" => replace(input)?,
            "MultiEdit" => {
                let mut edits = input.get("edits")?.as_array()?.iter();
                edits.try_for_each(replace)?;
            }
            "Write" => {
                lines.replace("", str_field(input, "content")?);
                lines.before = Before::Nothing;
            }
            _ => return None,
        }
        Some(Self {
            lines,
            of_new_file: tool == "Write",
        })
    }

    /// The lines, now that the call has the result `block`.
    fn made(self, block: &Value) -> Option<EditedLines> {
        let is_new = || {
            let text = match block.get("content") {
                Some(Value::String(text)) => text.clone(),
                content => message_text(content),
            };
            text.starts_with("File created")
        };
        (!self.of_new_file || is_new()).then_some(self.lines)
    }
}

#[derive(Debug, Clone, Default)]
struct Extractor {
    /// The transcript is that of a subagent.
    is_subagent: bool,
    project_path: Option<String>,
    /// Earliest and latest record time: (milliseconds, as recorded).
    started: Option<(i64, String)>,
    ended: Option<(i64, String)>,
    events: Vec<RawEvent>,
    seen_tool_ids: HashSet<String>,
    /// tool_use id → index in `events`, until its result is read. Lookups
    /// only: never iterated, so the output does not depend on its order.
    open_calls: HashMap<String, usize>,
    /// Async agent id (from the launch result) → Agent/Task tool_use id.
    async_agent_ids: HashMap<String, String>,
    /// The edits of a subagent, by tool_use id, until their result is read.
    input_lines: HashMap<String, InputLines>,
    /// The message whose lines are being read: its id and its usage.
    open_usage: Option<(Option<String>, Vec<BilledUsage>)>,
    counted_message_ids: HashSet<String>,
    turn: UsageTotals,
    session: UsageTotals,
    held_turn_end: Option<HeldTurnEnd>,
    /// A turn end was added and no prompt or assistant line came after it.
    turn_closed: bool,
    review: ReviewFacts,
    /// Test runs and checks that went to the background.
    background: Vec<BackgroundRun>,
}

fn parse_millis(timestamp: &str) -> Option<i64> {
    chrono::DateTime::parse_from_rfc3339(timestamp)
        .ok()
        .map(|time| time.timestamp_millis())
}

pub(super) fn str_field<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value.get(key).and_then(Value::as_str)
}

pub(super) fn is_true(value: &Value, key: &str) -> bool {
    value.get(key).and_then(Value::as_bool) == Some(true)
}

/// The git branch that a record says was checked out.
fn branch_of(record: &Value) -> Option<&str> {
    str_field(record, "gitBranch").filter(|branch| !branch.trim().is_empty())
}

fn blocks(content: Option<&Value>) -> impl Iterator<Item = &Value> {
    content.and_then(Value::as_array).into_iter().flatten()
}

fn block_type(block: &Value) -> Option<&str> {
    str_field(block, "type")
}

/// The text of a user message: the string, or its text blocks.
pub(super) fn message_text(content: Option<&Value>) -> String {
    match content {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Array(items)) => items
            .iter()
            .filter(|block| block_type(block) == Some("text"))
            .filter_map(|block| str_field(block, "text"))
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

/// Whether one transcript line is a turn boundary by the rules above: a
/// prompt, an interrupt line, an `end_turn` assistant line or a
/// `turn_duration` line, not in a sidechain. Read line by line, with no
/// state, so `subagents.rs` can test it while it reads; it does not hold
/// an `end_turn` back. Used by `c9watch tree` and `wait --children` to tell
/// that a parent went on past a subagent call that never got a result.
pub(crate) fn is_turn_boundary(value: &Value) -> bool {
    if !value.is_object() || is_true(value, "isSidechain") {
        return false;
    }
    match str_field(value, "type") {
        Some("assistant") => {
            value
                .get("message")
                .and_then(|m| str_field(m, "stop_reason"))
                == Some("end_turn")
        }
        Some("system") => str_field(value, "subtype") == Some("turn_duration"),
        Some("user") => {
            if is_true(value, "isMeta") || is_true(value, "isCompactSummary") {
                return false;
            }
            let content = value.get("message").and_then(|m| m.get("content"));
            let text = message_text(content);
            let trimmed = text.trim();
            if INTERRUPT_MARKERS.contains(&strip_system_tags(trimmed).trim()) {
                return true;
            }
            let mut has_tool_result = false;
            let mut has_image = false;
            for block in blocks(content) {
                match block_type(block) {
                    Some("tool_result") => has_tool_result = true,
                    Some("image") => has_image = true,
                    _ => {}
                }
            }
            if has_tool_result {
                return false;
            }
            let typed = !trimmed.is_empty()
                && !is_system_content(trimmed)
                && !strip_system_tags(trimmed).is_empty();
            typed || (has_image && trimmed.is_empty())
        }
        _ => false,
    }
}

/// The lines added and removed by an `Edit`, `MultiEdit` or `Write` result
/// (`toolUseResult`) for the file at `path`: read from its
/// `structuredPatch` hunks, or, for a new file written whole
/// (`type: create`), from its `content`.
fn edited_lines(path: &str, result: &Value) -> Option<EditedLines> {
    let mut lines = EditedLines::of(path);
    let created = str_field(result, "type") == Some("create");
    // It wrote the file whole, and what was in it is not in the record.
    let is_unsaid = || {
        let now = str_field(result, "content");
        now.is_some() && now != str_field(result, "originalFile")
    };
    match result.get("structuredPatch").and_then(Value::as_array) {
        Some(hunks) if hunks.is_empty() && !created && is_unsaid() => return None,
        Some(hunks) if !hunks.is_empty() || !created => {
            for hunk in hunks {
                lines.leave_out();
                let of_hunk = hunk.get("lines").and_then(Value::as_array);
                for line in of_hunk.into_iter().flatten().filter_map(Value::as_str) {
                    lines.diff(line);
                }
            }
        }
        _ if created => {
            let content = str_field(result, "content")?;
            content.lines().for_each(|line| lines.add(line));
            lines.before = Before::Nothing;
        }
        _ => return None,
    }
    Some(lines)
}

fn edit_op(tool: &str) -> FileOp {
    match tool {
        "Write" => FileOp::Write,
        _ => FileOp::Edit,
    }
}

fn result_status(block: &Value) -> ActivityStatus {
    if is_true(block, "is_error") {
        ActivityStatus::Error
    } else {
        ActivityStatus::Ok
    }
}

impl Extractor {
    /// Reads one record (see [`parse_line`]).
    fn ingest(&mut self, value: Option<Value>) {
        let is_read = |value: &Value| self.is_subagent || !is_true(value, "isSidechain");
        let Some(value) = value.filter(is_read) else {
            return;
        };
        if let Some(branch) = branch_of(&value) {
            self.review.git_branch = Some(branch.to_string());
        }
        let folder = str_field(&value, "cwd").filter(|cwd| !cwd.is_empty());
        if self.project_path.is_none() {
            self.project_path = folder.map(str::to_string);
        }
        let Some(timestamp) = str_field(&value, "timestamp").filter(|time| !time.is_empty()) else {
            // `queue-operation` lines always have a timestamp; the record
            // types without one hold nothing the timeline uses.
            return;
        };
        if let Some(millis) = parse_millis(timestamp) {
            if self
                .started
                .as_ref()
                .is_none_or(|(first, _)| millis < *first)
            {
                self.started = Some((millis, timestamp.to_string()));
            }
            if self.ended.as_ref().is_none_or(|(last, _)| millis >= *last) {
                self.ended = Some((millis, timestamp.to_string()));
            }
        }
        if let Some(folder) = folder {
            self.review.set_folder(timestamp, folder);
        }
        match str_field(&value, "type") {
            Some("assistant") => self.assistant(&value, timestamp),
            Some("user") => self.user(&value, timestamp),
            Some("system") => {
                if str_field(&value, "subtype") == Some("turn_duration") {
                    let duration_ms = value.get("durationMs").and_then(Value::as_u64);
                    let aborted = self.held_turn_end.take().is_some_and(|held| held.aborted);
                    self.turn_end(timestamp.to_string(), duration_ms, aborted);
                }
            }
            Some("queue-operation") => {
                if let Some(text) = str_field(&value, "content") {
                    self.notification(text, timestamp);
                }
            }
            Some("attachment") => {
                let queued = value
                    .get("attachment")
                    .filter(|attachment| str_field(attachment, "type") == Some("queued_command"));
                self.notification(
                    &message_text(queued.and_then(|q| q.get("prompt"))),
                    timestamp,
                );
            }
            _ => {}
        }
    }

    fn finish(mut self) -> RawActivity {
        self.flush_held_turn_end();
        self.close_usage();
        RawActivity {
            project_path: self.project_path,
            started_at: self.started.map(|(_, timestamp)| timestamp),
            ended_at: self.ended.map(|(_, timestamp)| timestamp),
            events: self.events,
            cost: self.session.to_cost(),
            review: self.review,
        }
    }

    // ── Cost ────────────────────────────────────────────────────────

    /// Counts the message whose lines were being read.
    fn close_usage(&mut self) {
        let Some((id, usage)) = self.open_usage.take() else {
            return;
        };
        if let Some(id) = id {
            self.counted_message_ids.insert(id);
        }
        for run in &usage {
            self.turn.add(run);
            self.session.add(run);
        }
    }

    fn record_usage(&mut self, message: &Value) {
        let Some(usage) = billed_usage(message) else {
            return;
        };
        let id = str_field(message, "id").filter(|id| !id.is_empty());
        let same_message = match (&self.open_usage, id) {
            (Some((Some(open), _)), Some(id)) => open == id,
            _ => false,
        };
        if !same_message {
            self.close_usage();
            if id.is_some_and(|id| self.counted_message_ids.contains(id)) {
                // Lines of a message already counted, read again after
                // another message.
                return;
            }
        }
        // The same message again: the last line read is the one counted.
        self.open_usage = Some((id.map(str::to_string), usage));
    }

    // ── Turn ends ───────────────────────────────────────────────────

    fn turn_end(&mut self, timestamp: String, duration_ms: Option<u64>, aborted: bool) {
        self.close_usage();
        let cost = std::mem::take(&mut self.turn).to_cost();
        self.turn_closed = true;
        self.events.push(RawEvent::new(
            timestamp,
            RawKind::TurnEnd {
                duration_ms,
                cost,
                aborted,
            },
        ));
    }

    fn flush_held_turn_end(&mut self) {
        if let Some(held) = self.held_turn_end.take() {
            self.turn_end(held.timestamp, None, held.aborted);
        }
    }

    // ── Records ─────────────────────────────────────────────────────

    fn assistant(&mut self, value: &Value, timestamp: &str) {
        let Some(message) = value.get("message") else {
            return;
        };
        let message_id = str_field(message, "id").filter(|id| !id.is_empty());
        self.turn_closed = false;
        // A different message after an `end_turn`: that turn ended without
        // a `turn_duration` line, and the agent went on by itself.
        if self
            .held_turn_end
            .as_ref()
            .is_some_and(|held| held.message_id.as_deref() != message_id || message_id.is_none())
        {
            self.flush_held_turn_end();
        }
        self.record_usage(message);

        let text: Vec<&str> = blocks(message.get("content"))
            .filter(|block| block_type(block) == Some("text"))
            .filter_map(|block| str_field(block, "text"))
            .filter(|text| !text.trim().is_empty())
            .collect();
        if !text.is_empty() {
            self.review.last_agent_message = Some(AgentMessage {
                timestamp: timestamp.to_string(),
                text: text.join("\n"),
            });
        }

        for block in blocks(message.get("content")) {
            if block_type(block) != Some("tool_use") {
                continue;
            }
            let (Some(id), Some(name)) = (str_field(block, "id"), str_field(block, "name")) else {
                continue;
            };
            if id.is_empty() || !self.seen_tool_ids.insert(id.to_string()) {
                continue;
            }
            let input = block.get("input");
            let input_str = |key: &str| {
                input
                    .and_then(|input| str_field(input, key))
                    .map(str::to_string)
            };
            let kind = if EDIT_TOOLS.contains(&name) {
                let path = input_str("file_path")
                    .or_else(|| input_str("notebook_path"))
                    .filter(|path| !path.is_empty());
                let Some(path) = path else {
                    continue;
                };
                if self.is_subagent {
                    let lines = input.and_then(|input| InputLines::of(name, &path, input));
                    self.input_lines
                        .extend(lines.map(|lines| (id.to_string(), lines)));
                }
                RawKind::FileEdit {
                    tool: name.to_string(),
                    op: edit_op(name),
                    path,
                    from_path: None,
                    status: Some(ActivityStatus::Pending),
                }
            } else if COMMAND_TOOLS.contains(&name) {
                if let Some(branch) = branch_of(value) {
                    let branch = (id.to_string(), branch.to_string());
                    self.review.branches.push(branch);
                }
                RawKind::Command {
                    tool: name.to_string(),
                    text: input_str("command"),
                    ended_at: None,
                    duration_ms: None,
                    status: Some(ActivityStatus::Pending),
                    recorded_as: None,
                }
            } else if SUBAGENT_TOOLS.contains(&name) {
                if input_str("isolation").as_deref() == Some("worktree") {
                    self.review.own_worktrees.insert(id.to_string());
                }
                RawKind::Subagent {
                    agent_type: input_str("subagent_type"),
                    description: input_str("description"),
                    ended_at: None,
                    duration_ms: None,
                    status: Some(ActivityStatus::Pending),
                    child_session_key: None,
                }
            } else if name == QUESTION_TOOL {
                RawKind::Question { ended_at: None }
            } else {
                RawKind::ToolCall {
                    tool: name.to_string(),
                    target: TARGET_KEYS
                        .iter()
                        .find_map(|key| input_str(key).filter(|value| !value.trim().is_empty())),
                    ended_at: None,
                    status: Some(ActivityStatus::Pending),
                }
            };
            self.open_calls.insert(id.to_string(), self.events.len());
            self.events
                .push(RawEvent::new(timestamp, kind).with_call_id(id));
        }

        if str_field(message, "stop_reason") == Some("end_turn") {
            self.held_turn_end = Some(HeldTurnEnd {
                message_id: message_id.map(str::to_string),
                timestamp: timestamp.to_string(),
                aborted: false,
            });
        }
    }

    fn user(&mut self, value: &Value, timestamp: &str) {
        let content = value.get("message").and_then(|m| m.get("content"));
        let launch = value.get("toolUseResult");
        let is_async = launch.is_some_and(|result| {
            is_true(result, "isAsync") || str_field(result, "status") == Some("async_launched")
        });
        let mut has_tool_result = false;
        let mut has_image = false;
        for block in blocks(content) {
            match block_type(block) {
                Some("tool_result") => has_tool_result = true,
                Some("image") => {
                    has_image = true;
                    continue;
                }
                _ => continue,
            }
            let Some(id) = str_field(block, "tool_use_id") else {
                continue;
            };
            let Some(&index) = self.open_calls.get(id) else {
                continue;
            };
            let status = result_status(block);
            let mut keep_open = false;
            match &mut self.events[index].kind {
                RawKind::FileEdit {
                    status: slot, path, ..
                } => {
                    *slot = Some(status);
                    let ended = &mut self.review.edits_ended;
                    ended.insert(id.to_string(), timestamp.to_string());
                    let by_input = self.input_lines.remove(id);
                    if status == ActivityStatus::Ok {
                        let lines = launch
                            .and_then(|r| edited_lines(path, r))
                            .or_else(|| by_input?.made(block));
                        if let Some(lines) = lines {
                            let count = LineCount::new(Some(id), path, &lines);
                            self.review.line_counts.push(count);
                        }
                    }
                }
                RawKind::Command {
                    text,
                    ended_at,
                    status: slot,
                    ..
                } => {
                    *ended_at = Some(timestamp.to_string());
                    *slot = Some(status);
                    let command = text.as_deref().unwrap_or_default();
                    let result = BashResult::read(block, launch, status);
                    if let Some(code) = result.exit_code() {
                        self.review.exit_codes.push((id.to_string(), code));
                    }
                    self.review.set_run(id, result.outcome(command));
                    self.review.add_command(id, result.facts(command));
                    for run in &mut self.background {
                        let shown = run.shown_by(command, &result);
                        self.review.set_run(&run.call_id, shown);
                    }
                    self.background.extend(result.background_run(id, command));
                }
                RawKind::Subagent {
                    ended_at,
                    duration_ms,
                    status: slot,
                    ..
                } => {
                    if is_async && status == ActivityStatus::Ok {
                        // Launched in the background: it ends at its
                        // notification.
                        keep_open = true;
                        if let Some(agent_id) = launch.and_then(|r| str_field(r, "agentId")) {
                            self.async_agent_ids
                                .insert(agent_id.to_string(), id.to_string());
                        }
                    } else {
                        *ended_at = Some(timestamp.to_string());
                        *duration_ms = launch
                            .and_then(|r| r.get("totalDurationMs"))
                            .and_then(Value::as_u64);
                        *slot = Some(status);
                    }
                }
                RawKind::ToolCall {
                    tool,
                    target,
                    ended_at,
                    status: slot,
                } => {
                    *ended_at = Some(timestamp.to_string());
                    *slot = Some(status);
                    if self.background.is_empty() {
                        // Nothing that it could be about.
                    } else if tool == "Read" {
                        let file = ShownFile::read(block, launch);
                        for run in &mut self.background {
                            let shown = target.as_deref().zip(file.as_ref());
                            let shown = shown.and_then(|(path, file)| run.read_back(path, file));
                            self.review.set_run(&run.call_id, shown);
                        }
                    } else if let Some(task) = stopped_task(block, launch) {
                        for run in &mut self.background {
                            let stopped = run.stopped(&task);
                            self.review.set_run(&run.call_id, stopped);
                        }
                    }
                }
                RawKind::Question { ended_at } => *ended_at = Some(timestamp.to_string()),
                RawKind::Prompt | RawKind::TurnEnd { .. } => {}
            }
            if !keep_open {
                self.open_calls.remove(id);
            }
        }

        let text = message_text(content);
        self.notification(&text, timestamp);
        if is_true(value, "isMeta") || is_true(value, "isCompactSummary") {
            return;
        }
        let trimmed = text.trim();
        // System tags removed, as the prompt filter below removes them.
        if INTERRUPT_MARKERS.contains(&strip_system_tags(trimmed).trim()) {
            // The user stopped the turn. It takes the place of an `end_turn`
            // held back: one turn end, at the time of this line. A turn that
            // already ended, with no prompt and no agent line since, has
            // nothing left to stop.
            if !self.turn_closed {
                self.held_turn_end = Some(HeldTurnEnd {
                    message_id: None,
                    timestamp: timestamp.to_string(),
                    aborted: true,
                });
            }
            return;
        }
        if has_tool_result {
            return;
        }
        let typed = !trimmed.is_empty()
            && !is_system_content(trimmed)
            && !strip_system_tags(trimmed).is_empty();
        if typed || (has_image && trimmed.is_empty()) {
            self.flush_held_turn_end();
            self.turn_closed = false;
            self.events.push(RawEvent::new(timestamp, RawKind::Prompt));
        }
    }

    /// Ends the async subagent a `<task-notification>` names, as
    /// `away::ActivityIndex::complete_from_notification` does, or the run
    /// in the background.
    fn notification(&mut self, text: &str, timestamp: &str) {
        if !text.contains("<task-notification>") {
            return;
        }
        for run in &mut self.background {
            if let Some(outcome) = run.notified(text) {
                self.review.set_run(&run.call_id, Some(outcome));
                if let Some(code) = run.exit_code() {
                    self.review.set_exit_code(&run.call_id, code);
                }
                return;
            }
        }
        let tool_use_id = extract_tag(text, "tool-use-id")
            .filter(|id| self.open_calls.contains_key(id))
            .or_else(|| {
                extract_tag(text, "task-id").and_then(|id| self.async_agent_ids.get(&id).cloned())
            });
        let Some(id) = tool_use_id else {
            return;
        };
        let Some(&index) = self.open_calls.get(&id) else {
            return;
        };
        if let RawKind::Subagent {
            ended_at,
            duration_ms,
            status,
            ..
        } = &mut self.events[index].kind
        {
            *ended_at = Some(timestamp.to_string());
            *duration_ms = extract_tag(text, "usage")
                .and_then(|usage| extract_tag(&usage, "duration_ms"))
                .and_then(|millis| millis.trim().parse::<u64>().ok());
            *status = Some(
                match extract_tag(text, "status").as_deref().map(str::trim) {
                    None | Some("completed") => ActivityStatus::Ok,
                    Some(_) => ActivityStatus::Error,
                },
            );
            self.open_calls.remove(&id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::activity::test_support::{
        assert_matches_golden, corpus_activity, corpus_dir_name, GOLDEN_CLAUDE_CODE,
    };
    use crate::session::activity::{
        assemble, session_activity_in, ActivityDetail, SessionActivity, WaitReason,
    };
    use crate::session::cost::calculate_cost;
    use crate::session::review::RunResult;
    use crate::session::source::SessionProvider;
    use serde_json::json;

    // ── The corpus record ───────────────────────────────────────────

    /// The `activity` block of the corpus manifest: what the record holds,
    /// counted from the record itself, not from this extractor's output.
    fn manifest_expectations() -> Value {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/corpus")
            .join(corpus_dir_name(SessionProvider::ClaudeCode))
            .join("manifest.json");
        let manifest: Value =
            serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        let expected = manifest["samples"][0]["activity"].clone();
        assert!(expected.is_object(), "the sample needs an `activity` block");
        expected
    }

    fn expected_u64(value: &Value) -> u64 {
        value
            .as_u64()
            .unwrap_or_else(|| panic!("the manifest needs a number here, found {value}"))
    }

    fn expected_str(value: &Value) -> &str {
        value
            .as_str()
            .unwrap_or_else(|| panic!("the manifest needs a string here, found {value}"))
    }

    #[test]
    fn synthetic_review_facts() {
        let line = |value: serde_json::Value| value.to_string();
        let raw = extract_from_lines([
            line(
                json!({"type": "user", "timestamp": "2026-01-01T00:00:00.000Z", "cwd": "/p",
                "gitBranch": "main", "message": {"role": "user", "content": "go"}}),
            ),
            line(
                json!({"type": "assistant", "timestamp": "2026-01-01T00:00:01.000Z",
                "gitBranch": "feature", "message": {"id": "m1", "role": "assistant", "content": [
                    {"type": "text", "text": "Editing."},
                    {"type": "tool_use", "id": "e1", "name": "Edit",
                        "input": {"file_path": "/p/a.rs", "old_string": "x", "new_string": "y"}},
                    {"type": "tool_use", "id": "w1", "name": "Write",
                        "input": {"file_path": "/p/new.rs", "content": "a\nb\n"}},
                    {"type": "tool_use", "id": "b1", "name": "Bash", "input": {"command": "npm test"}},
                    {"type": "tool_use", "id": "b2", "name": "Bash", "input": {"command": "ls"}}
                ]}}),
            ),
            line(
                json!({"type": "user", "timestamp": "2026-01-01T00:00:02.000Z",
                "toolUseResult": {"filePath": "/p/a.rs", "structuredPatch": [
                    {"oldStart": 1, "oldLines": 2, "newStart": 1, "newLines": 3,
                     "lines": [" keep", "-x", "+y", "+z"]}]},
                "message": {"role": "user", "content": [
                    {"type": "tool_result", "tool_use_id": "e1", "content": "ok"}]}}),
            ),
            line(
                json!({"type": "user", "timestamp": "2026-01-01T00:00:02.100Z",
                "toolUseResult": {"type": "create", "filePath": "/p/new.rs", "content": "a\nb\n",
                    "structuredPatch": []},
                "message": {"role": "user", "content": [
                    {"type": "tool_result", "tool_use_id": "w1", "content": "ok"}]}}),
            ),
            line(
                json!({"type": "user", "timestamp": "2026-01-01T00:00:03.000Z",
                "message": {"role": "user", "content": [
                    {"type": "tool_result", "tool_use_id": "b1", "is_error": true,
                     "content": "Exit code 1\n2 failed"}]}}),
            ),
            line(
                json!({"type": "user", "timestamp": "2026-01-01T00:00:03.500Z",
                "message": {"role": "user", "content": [
                    {"type": "tool_result", "tool_use_id": "b2", "content": "a.rs"}]}}),
            ),
            line(
                json!({"type": "assistant", "timestamp": "2026-01-01T00:00:04.000Z",
                "message": {"id": "m2", "role": "assistant", "stop_reason": "end_turn",
                    "content": [{"type": "text", "text": "All tests pass."}]}}),
            ),
            line(
                json!({"type": "assistant", "timestamp": "2026-01-01T00:00:05.000Z",
                "isSidechain": true, "message": {"id": "m3", "role": "assistant",
                    "content": [{"type": "text", "text": "subagent text"}]}}),
            ),
        ]);
        let facts = raw.review;
        assert_eq!(facts.git_branch.as_deref(), Some("feature"));
        let message = facts.last_agent_message.unwrap();
        assert_eq!(message.text, "All tests pass.");
        assert_eq!(message.timestamp, "2026-01-01T00:00:04.000Z");
        let counts: Vec<(&str, &str, u32, u32)> = facts
            .line_counts
            .iter()
            .map(|c| {
                (
                    c.call_id.as_deref().unwrap(),
                    c.path.as_str(),
                    c.added,
                    c.removed,
                )
            })
            .collect();
        assert_eq!(counts, [("e1", "/p/a.rs", 2, 1), ("w1", "/p/new.rs", 2, 0)]);
        assert_eq!(
            facts.exit_codes,
            [("b1".to_string(), 1), ("b2".to_string(), 0)]
        );
        let branches: Vec<(&str, &str)> = facts
            .branches
            .iter()
            .map(|(id, branch)| (id.as_str(), branch.as_str()))
            .collect();
        assert_eq!(branches, [("b1", "feature"), ("b2", "feature")]);
    }

    /// The agent can go to another folder (`cd`, `EnterWorktree`).
    #[test]
    fn synthetic_folders_are_kept_with_their_time() {
        let there = |seconds: u32, folder: &str| {
            synthetic_line(seconds, "user", json!({"cwd": folder, "isMeta": true}))
        };
        let raw = extract_from_lines([
            there(0, "/p"),
            there(1, "/p"),
            there(2, "/p/.claude/worktrees/fix"),
            there(3, ""),
            there(4, "/p"),
        ]);
        assert_eq!(raw.project_path.as_deref(), Some("/p"));
        let folders = [(0, "/p"), (2, "/p/.claude/worktrees/fix"), (4, "/p")];
        let folders = folders.map(|(seconds, folder)| (at(seconds), folder.to_string()));
        assert_eq!(raw.review.folders, folders);
    }

    #[test]
    fn corpus_record_gives_the_expected_timeline() {
        let expected = manifest_expectations();
        let activity = corpus_activity(SessionProvider::ClaudeCode);

        assert_eq!(activity.schema, 1);
        assert_eq!(activity.provider, SessionProvider::ClaudeCode);
        assert_eq!(activity.project_path.as_deref(), Some("/Users/dev/project"));
        let summary = &activity.summary;
        assert_eq!(
            summary.started_at.as_deref(),
            Some(expected_str(&expected["startedAt"]))
        );
        assert_eq!(
            summary.ended_at.as_deref(),
            Some(expected_str(&expected["endedAt"]))
        );

        // Commands: one per Bash call, with the recorded text, in order.
        let expected_commands: Vec<&str> = expected["commands"]
            .as_array()
            .unwrap()
            .iter()
            .map(expected_str)
            .collect();
        assert!(!expected_commands.is_empty());
        let commands: Vec<&str> = activity
            .events
            .iter()
            .filter_map(|event| match &event.detail {
                ActivityDetail::Command {
                    tool,
                    command,
                    truncated,
                    duration_ms,
                    status,
                    recorded_as,
                } => {
                    assert_eq!(tool, "Bash");
                    assert_eq!(*recorded_as, None);
                    assert!(!truncated);
                    assert!(duration_ms.is_some(), "every command has a result");
                    assert_eq!(*status, Some(ActivityStatus::Ok));
                    assert!(event.call_id.is_some());
                    command.as_deref()
                }
                _ => None,
            })
            .collect();
        assert_eq!(commands, expected_commands);
        assert_eq!(summary.commands as usize, expected_commands.len());

        // File edits.
        let edits: Vec<Value> = activity
            .events
            .iter()
            .filter_map(|event| match &event.detail {
                ActivityDetail::FileEdit {
                    tool,
                    op,
                    path,
                    from_path,
                    status,
                } => {
                    assert_eq!(*status, Some(ActivityStatus::Ok));
                    assert_eq!(*from_path, None);
                    Some(json!({ "tool": tool, "op": op, "path": path }))
                }
                _ => None,
            })
            .collect();
        assert_eq!(summary.file_edits as usize, edits.len());
        assert_eq!(Value::Array(edits), expected["fileEdits"]);
        assert_eq!(json!(summary.files_changed), expected["filesChanged"]);

        // Prompts, subagents, waits.
        let count = |wanted: fn(&ActivityDetail) -> bool| {
            activity
                .events
                .iter()
                .filter(|event| wanted(&event.detail))
                .count() as u64
        };
        let prompts = count(|detail| matches!(detail, ActivityDetail::Prompt));
        assert_eq!(prompts, expected_u64(&expected["prompts"]));
        assert_eq!(u64::from(summary.turns), prompts);
        let subagents = count(|detail| matches!(detail, ActivityDetail::Subagent { .. }));
        assert_eq!(subagents, expected_u64(&expected["subagents"]));
        assert_eq!(u64::from(summary.subagents), subagents);
        let waits = count(|detail| matches!(detail, ActivityDetail::Wait { .. }));
        assert_eq!(waits, expected_u64(&expected["waits"]));
        assert_eq!(u64::from(summary.waits), waits);
        assert_eq!(summary.wait_ms, 0);
        let errors = count(|detail| {
            matches!(
                detail,
                ActivityDetail::Command { status, .. } | ActivityDetail::FileEdit { status, .. }
                    if *status == Some(ActivityStatus::Error)
            )
        });
        assert_eq!(errors, expected_u64(&expected["errorResults"]));

        // One turn end: the `turn_duration` line, not also the `end_turn`
        // message before it.
        let turn_ends: Vec<_> = activity
            .events
            .iter()
            .filter_map(|event| match &event.detail {
                ActivityDetail::TurnEnd {
                    duration_ms,
                    cost,
                    aborted,
                } => {
                    assert!(!aborted);
                    Some((event.timestamp.as_str(), *duration_ms, cost.clone()))
                }
                _ => None,
            })
            .collect();
        assert_eq!(turn_ends.len() as u64, expected_u64(&expected["turnEnds"]));
        let (turn_end_at, turn_duration, turn_cost) = turn_ends.last().cloned().unwrap();
        assert_eq!(turn_end_at, expected_str(&expected["turnEndTimestamp"]));
        let expected_duration = expected_u64(&expected["turnDurationMs"]);
        assert_eq!(turn_duration, Some(expected_duration));
        assert_eq!(summary.active_ms, expected_duration);
        // The record ends with the finished turn: the session waits.
        assert_eq!(summary.waiting_since.as_deref(), Some(turn_end_at));
        assert!(matches!(
            activity.events.last().unwrap().detail,
            ActivityDetail::TurnEnd { .. }
        ));
        assert!(matches!(
            activity.events.first().unwrap().detail,
            ActivityDetail::Prompt
        ));

        // Time order and numbering.
        for (index, event) in activity.events.iter().enumerate() {
            assert_eq!(event.seq as usize, index);
        }
        let times: Vec<i64> = activity
            .events
            .iter()
            .map(|event| parse_millis(&event.timestamp).unwrap())
            .collect();
        assert!(times.windows(2).all(|pair| pair[0] <= pair[1]), "{times:?}");

        // Cost: usage once per message id, not once per line.
        let usage = &expected["usage"];
        let per_id = &usage["perMessageId"];
        let per_line = &usage["perLine"];
        assert!(
            expected_u64(&usage["assistantLines"]) > expected_u64(&usage["messageIds"]),
            "the record repeats usage across the lines of a message"
        );
        let cost = summary.cost.clone().expect("the record holds usage");
        assert_eq!(cost.model.as_deref(), Some(expected_str(&usage["model"])));
        assert_eq!(cost.input_tokens, expected_u64(&per_id["inputTokens"]));
        assert_eq!(cost.output_tokens, expected_u64(&per_id["outputTokens"]));
        assert_eq!(
            cost.cached_input_tokens,
            expected_u64(&per_id["cacheReadInputTokens"])
        );
        assert_eq!(
            cost.cache_write_tokens,
            expected_u64(&per_id["cacheCreationInputTokens"])
        );
        assert_eq!(cost.reasoning_output_tokens, 0);
        assert_eq!(cost.total_tokens, cost.input_tokens + cost.output_tokens);
        assert_ne!(cost.output_tokens, expected_u64(&per_line["outputTokens"]));
        assert!(cost.cost_available);
        let expected_cost = usage["costUsd"].as_f64().unwrap();
        let got_cost = cost.cost.unwrap();
        assert!(
            (got_cost - expected_cost).abs() < 1e-9,
            "cost {got_cost} != {expected_cost}"
        );
        // The only turn holds every message.
        assert_eq!(turn_cost, Some(cost));

        assert_matches_golden(GOLDEN_CLAUDE_CODE, &activity);
    }

    #[test]
    fn a_session_without_a_transcript_is_an_error() {
        let home = tempfile::tempdir().unwrap();
        let missing = "00000000-0000-4000-8000-00000000ffff";
        let error =
            session_activity_in(home.path(), missing, SessionProvider::ClaudeCode).unwrap_err();
        assert_eq!(
            error,
            format!("No Claude Code transcript found for session {missing}")
        );
        // Also with a projects directory that holds other sessions.
        std::fs::create_dir_all(home.path().join(".claude/projects/-p")).unwrap();
        std::fs::write(home.path().join(".claude/projects/-p/other.jsonl"), "{}\n").unwrap();
        assert!(session_activity_in(home.path(), missing, SessionProvider::ClaudeCode).is_err());
    }

    #[test]
    fn a_transcript_with_bytes_that_are_not_utf8_is_still_read() {
        let home = tempfile::tempdir().unwrap();
        let dir = home.path().join(".claude/projects/-p");
        std::fs::create_dir_all(&dir).unwrap();
        let mut bytes = synthetic_prompt(1, "hello").into_bytes();
        bytes.extend_from_slice(b"\n\xff\xfe not utf-8\n\r\n");
        bytes.extend_from_slice(synthetic_bash(2, "m1", "t1", "ls").as_bytes());
        // No newline at the end of the file.
        std::fs::write(dir.join("synthetic.jsonl"), bytes).unwrap();
        let raw = extract(home.path(), "synthetic").unwrap();
        assert_eq!(raw.events.len(), 2);
    }

    /// Mac acceptance (2026-12-05): a subagent launched inside a REPL call
    /// counts in the activity, read from its meta file; an Agent call with
    /// a meta file of its own counts once.
    #[test]
    fn a_subagent_launched_inside_a_repl_call_is_counted() {
        use crate::session::subagents::nested_test_support::write_agent;
        let home = tempfile::tempdir().unwrap();
        let dir = home.path().join(".claude/projects/-p");
        std::fs::create_dir_all(&dir).unwrap();
        let lines = [
            synthetic_prompt(1, "go"),
            synthetic_tool_use(5, "m1", "toolu_repl", "REPL", json!({ "code": "x" })),
            synthetic_result(40, "toolu_repl", None, json!({})),
            synthetic_tool_use(
                45,
                "m2",
                "toolu_agent",
                "Agent",
                json!({ "subagent_type": "Explore", "description": "Find it" }),
            ),
            synthetic_result(50, "toolu_agent", None, json!({})),
        ];
        std::fs::write(dir.join("synthetic.jsonl"), lines.join("\n") + "\n").unwrap();
        let subagents = dir.join("synthetic/subagents");
        write_agent(
            &subagents,
            "a1",
            "repl_1",
            Some("toolu_repl"),
            Some(true),
            &[&at(6), &at(30)],
        );
        write_agent(
            &subagents,
            "a2",
            "toolu_agent",
            None,
            Some(true),
            &[&at(46)],
        );

        let activity =
            session_activity_in(home.path(), "synthetic", SessionProvider::ClaudeCode).unwrap();
        assert_eq!(activity.summary.subagents, 2);
        // The REPL call itself, then the subagent it started, then the
        // Agent call.
        assert_eq!(
            kinds(&activity),
            ["prompt", "toolCall", "subagent", "subagent"]
        );
        let (ended, _, _) = subagent_end(&activity, 2);
        assert_eq!(ended.as_deref(), Some(at(30).as_str()));
        match &activity.events[2].detail {
            ActivityDetail::Subagent {
                agent_type, status, ..
            } => {
                assert_eq!(agent_type.as_deref(), Some("scout"));
                assert_eq!(*status, Some(ActivityStatus::Ok));
            }
            other => panic!("not a subagent: {other:?}"),
        }
    }

    /// What two subagents did, in the shapes that Claude Code 2.1.357
    /// writes: the second one was started by the first.
    #[test]
    fn what_subagents_did_is_read_from_their_transcripts() {
        let home = tempfile::tempdir().unwrap();
        let dir = home.path().join(".claude/projects/-p");
        let folder = dir.join("synthetic/subagents");
        std::fs::create_dir_all(&folder).unwrap();
        let agent = json!({"subagent_type": "general-purpose", "description": "Fix the sum"});
        let main = [
            synthetic_prompt(1, "go"),
            synthetic_tool_use(5, "m1", "toolu_agent", "Agent", agent),
        ];
        std::fs::write(dir.join("synthetic.jsonl"), main.join("\n") + "\n").unwrap();

        let write = |id: &str, meta: Value, lines: &[String]| {
            let lines = lines.iter().map(|line| {
                let mut line: Value = serde_json::from_str(line).unwrap();
                line["isSidechain"] = json!(true);
                line["agentId"] = json!(id);
                line.to_string() + "\n"
            });
            let path = folder.join(format!("agent-{id}.jsonl"));
            std::fs::write(&path, lines.collect::<String>()).unwrap();
            std::fs::write(path.with_extension("meta.json"), meta.to_string()).unwrap();
        };
        let result = |seconds: u32, id: &str, content: &str| {
            let block = json!({"type": "tool_result", "tool_use_id": id, "content": content,
                "is_error": content.starts_with("Exit code")});
            let message = json!({"role": "user", "content": [block]});
            synthetic_line(seconds, "user", json!({ "message": message }))
        };
        let edit = |seconds: u32, id: &str, input: Value| {
            let name = if input.get("content").is_some() {
                "Write"
            } else {
                "Edit"
            };
            synthetic_tool_use(seconds, &format!("m{seconds}"), id, name, input)
        };
        let updated = "The file /p/a.rs has been updated successfully. (file state is current)";
        let notification = "<task-notification>\n<task-id>b1</task-id>\n\
            <tool-use-id>toolu_run</tool-use-id>\n<status>failed</status>\n\
            <summary>Background command \"Run it\" failed with exit code 101</summary>\n\
            </task-notification>";
        write(
            "a1",
            json!({"agentType": "general-purpose", "description": "Fix the sum",
                "toolUseId": "toolu_agent"}),
            &[
                synthetic_prompt(6, "Fix the sum"),
                edit(
                    7,
                    "e1",
                    json!({"file_path": "/p/a.rs", "old_string": "x\ny", "new_string": "x\nz\nw"}),
                ),
                result(8, "e1", updated),
                // How often is not recorded.
                edit(
                    9,
                    "e2",
                    json!({"file_path": "/p/a.rs", "old_string": "x", "new_string": "v",
                        "replace_all": true}),
                ),
                result(10, "e2", updated),
                edit(
                    11,
                    "e3",
                    json!({"file_path": "/p/new.rs", "content": "a\nb\n"}),
                ),
                result(
                    12,
                    "e3",
                    "File created successfully at: /p/new.rs (file state is current)",
                ),
                // What was there before is not recorded.
                edit(
                    13,
                    "e4",
                    json!({"file_path": "/p/new.rs", "content": "c\n"}),
                ),
                result(14, "e4", updated),
                synthetic_bash(15, "m15", "toolu_run", "cargo test"),
                result(
                    16,
                    "toolu_run",
                    "Command running in background with ID: b1. Output is being written to: \
                     /tmp/claude-0/s/tasks/b1.output. You will be notified when it completes.",
                ),
                synthetic_line(
                    17,
                    "attachment",
                    json!({"attachment": {"type": "queued_command", "prompt": notification}}),
                ),
            ],
        );
        write(
            "b2",
            json!({"agentType": "Explore", "toolUseId": "toolu_inner", "parentAgentId": "a1"}),
            &[
                synthetic_prompt(9, "Look"),
                synthetic_bash(10, "m1", "toolu_ls", "ls"),
                result(11, "toolu_ls", "(Bash completed with no output)"),
            ],
        );
        // A folder of a workflow run, and a record without a meta file.
        std::fs::create_dir_all(folder.join("workflows/w1")).unwrap();
        std::fs::write(
            folder.join("workflows/w1/agent-c3.jsonl"),
            synthetic_prompt(20, "Look") + "\n",
        )
        .unwrap();

        let raw = extract(home.path(), "synthetic").unwrap();
        // The timeline does not show what they did.
        assert!(raw.review.runs.is_empty() && raw.review.line_counts.is_empty());
        let mut found = subagents(home.path(), "synthetic", &raw);
        found.sort_by_key(|subagent| subagent.activity.started_at.clone());
        let shown: Vec<_> = found
            .iter()
            .map(|subagent| (subagent.shown_as.as_deref(), subagent.label.as_deref()))
            .collect();
        assert_eq!(
            shown,
            [
                (Some("toolu_agent"), Some("Fix the sum")),
                (Some("toolu_inner"), Some("Explore")),
                (None, None),
            ]
        );
        assert!(found.iter().all(|subagent| subagent.own_session.is_none()));

        let facts = &found[0].activity.review;
        let counts = facts.line_counts.iter();
        let counts: Vec<_> = counts
            .map(|count| {
                (
                    count.call_id.as_deref().unwrap(),
                    count.added,
                    count.removed,
                )
            })
            .collect();
        assert_eq!(counts, [("e1", 2, 1), ("e3", 2, 0)]);
        assert_eq!(facts.runs[0].1.result, RunResult::Failed);
        assert_eq!(facts.exit_codes, [("toolu_run".to_string(), 101)]);
        assert_eq!(found[1].activity.review.exit_codes[0].1, 0);

        // The timeline shows no call for the second one: it belongs to the
        // first.
        let main_only = extract_from_lines(main);
        let found = subagents(home.path(), "synthetic", &main_only);
        let inner = found
            .iter()
            .find(|subagent| subagent.label.as_deref() == Some("Explore"));
        assert_eq!(inner.unwrap().shown_as.as_deref(), Some("toolu_agent"));
    }

    // ── Synthetic lines ─────────────────────────────────────────────
    //
    // Everything below is made up for the test: shapes the corpus record
    // does not hold. None of it comes from a real session.

    fn at(seconds: u32) -> String {
        format!("2026-01-01T00:{:02}:{:02}.000Z", seconds / 60, seconds % 60)
    }

    fn synthetic_line(seconds: u32, kind: &str, extra: Value) -> String {
        let mut line = json!({
            "type": kind,
            "timestamp": at(seconds),
            "sessionId": "synthetic",
            "cwd": "/synthetic/project",
        });
        for (key, value) in extra.as_object().unwrap() {
            line[key] = value.clone();
        }
        line.to_string()
    }

    fn synthetic_prompt(seconds: u32, text: &str) -> String {
        synthetic_line(
            seconds,
            "user",
            json!({ "message": { "role": "user", "content": text } }),
        )
    }

    fn usage(input: u64, output: u64, cache_creation: u64, cache_read: u64) -> Value {
        json!({
            "input_tokens": input,
            "output_tokens": output,
            "cache_creation_input_tokens": cache_creation,
            "cache_read_input_tokens": cache_read,
        })
    }

    /// One assistant line with one content block.
    fn synthetic_assistant(
        seconds: u32,
        message_id: &str,
        block: Value,
        stop_reason: &str,
        usage: Option<Value>,
    ) -> String {
        let mut message = json!({
            "id": message_id,
            "role": "assistant",
            "model": "claude-sonnet-4-5",
            "content": [block],
            "stop_reason": stop_reason,
        });
        if let Some(usage) = usage {
            message["usage"] = usage;
        }
        synthetic_line(seconds, "assistant", json!({ "message": message }))
    }

    fn thinking() -> Value {
        json!({ "type": "thinking", "thinking": "" })
    }

    fn text() -> Value {
        json!({ "type": "text", "text": "synthetic reply" })
    }

    fn synthetic_tool_use(
        seconds: u32,
        message_id: &str,
        tool_id: &str,
        name: &str,
        input: Value,
    ) -> String {
        synthetic_assistant(
            seconds,
            message_id,
            json!({ "type": "tool_use", "id": tool_id, "name": name, "input": input }),
            "tool_use",
            None,
        )
    }

    fn synthetic_bash(seconds: u32, message_id: &str, tool_id: &str, command: &str) -> String {
        synthetic_tool_use(
            seconds,
            message_id,
            tool_id,
            "Bash",
            json!({ "command": command }),
        )
    }

    fn synthetic_text(seconds: u32, message_id: &str, stop_reason: &str) -> String {
        synthetic_assistant(seconds, message_id, text(), stop_reason, None)
    }

    /// A user line with the result of `tool_id`. `extra` is merged into the
    /// line (for `toolUseResult`).
    fn synthetic_result(
        seconds: u32,
        tool_id: &str,
        is_error: Option<bool>,
        extra: Value,
    ) -> String {
        let mut block = json!({ "type": "tool_result", "tool_use_id": tool_id, "content": "x" });
        if let Some(is_error) = is_error {
            block["is_error"] = json!(is_error);
        }
        let mut fields = json!({ "message": { "role": "user", "content": [block] } });
        for (key, value) in extra.as_object().unwrap() {
            fields[key] = value.clone();
        }
        synthetic_line(seconds, "user", fields)
    }

    fn synthetic_turn_duration(seconds: u32, duration_ms: u64) -> String {
        synthetic_line(
            seconds,
            "system",
            json!({ "subtype": "turn_duration", "durationMs": duration_ms }),
        )
    }

    fn synthetic_queue_notification(seconds: u32, notification: &str) -> String {
        synthetic_line(
            seconds,
            "queue-operation",
            json!({ "operation": "enqueue", "content": notification }),
        )
    }

    fn timeline(lines: &[String]) -> SessionActivity {
        assemble(
            SessionProvider::ClaudeCode,
            "synthetic",
            extract_from_lines(lines),
        )
    }

    fn kinds(activity: &SessionActivity) -> Vec<&'static str> {
        activity
            .events
            .iter()
            .map(|event| match event.detail {
                ActivityDetail::Prompt => "prompt",
                ActivityDetail::FileEdit { .. } => "fileEdit",
                ActivityDetail::Command { .. } => "command",
                ActivityDetail::Subagent { .. } => "subagent",
                ActivityDetail::ToolCall { .. } => "toolCall",
                ActivityDetail::Wait { .. } => "wait",
                ActivityDetail::TurnEnd { .. } => "turnEnd",
            })
            .collect()
    }

    #[test]
    fn synthetic_empty_input_is_an_empty_timeline() {
        let raw = extract_from_lines(std::iter::empty::<&str>());
        assert_eq!(raw, RawActivity::default());
    }

    #[test]
    fn synthetic_sync_subagent_ends_at_its_result() {
        for tool in SUBAGENT_TOOLS {
            let input = json!({
                "subagent_type": "Explore",
                "description": "Find the loader",
                "prompt": "SECRET",
            });
            let result = json!({
                "toolUseResult": { "status": "completed", "totalDurationMs": 58_000 },
            });
            let activity = timeline(&[
                synthetic_prompt(1, "go"),
                synthetic_tool_use(5, "m1", "agent-1", tool, input),
                synthetic_result(65, "agent-1", None, result),
            ]);
            assert_eq!(kinds(&activity), ["prompt", "subagent"]);
            assert_eq!(
                activity.events[1].detail,
                ActivityDetail::Subagent {
                    agent_type: Some("Explore".to_string()),
                    description: Some("Find the loader".to_string()),
                    ended_at: Some(at(65)),
                    // The record's own duration wins over the timestamps.
                    duration_ms: Some(58_000),
                    status: Some(ActivityStatus::Ok),
                    child_session_key: None,
                },
                "{tool}"
            );
            assert_eq!(activity.events[1].call_id.as_deref(), Some("agent-1"));
            assert_eq!(activity.summary.subagents, 1);
            assert!(!serde_json::to_string(&activity).unwrap().contains("SECRET"));
        }
    }

    #[test]
    fn synthetic_subagents_with_a_worktree_of_their_own() {
        let call = |id: &str, input: Value| synthetic_tool_use(5, id, id, "Agent", input);
        let raw = extract_from_lines([
            call(
                "a-1",
                json!({ "description": "d", "isolation": "worktree" }),
            ),
            call("a-2", json!({ "description": "d" })),
        ]);
        assert_eq!(raw.review.own_worktrees, HashSet::from(["a-1".to_string()]));
    }

    #[test]
    fn synthetic_sync_subagent_without_a_recorded_duration_uses_the_timestamps() {
        let activity = timeline(&[
            synthetic_tool_use(5, "m1", "agent-1", "Agent", json!({ "description": "d" })),
            synthetic_result(65, "agent-1", Some(true), json!({})),
        ]);
        assert_eq!(
            activity.events[0].detail,
            ActivityDetail::Subagent {
                agent_type: None,
                description: Some("d".to_string()),
                ended_at: Some(at(65)),
                duration_ms: Some(60_000),
                status: Some(ActivityStatus::Error),
                child_session_key: None,
            }
        );
    }

    fn subagent_end(
        activity: &SessionActivity,
        index: usize,
    ) -> (Option<String>, Option<u64>, Option<ActivityStatus>) {
        match &activity.events[index].detail {
            ActivityDetail::Subagent {
                ended_at,
                duration_ms,
                status,
                ..
            } => (ended_at.clone(), *duration_ms, *status),
            other => panic!("not a subagent: {other:?}"),
        }
    }

    #[test]
    fn synthetic_async_subagent_ends_at_its_notification() {
        let launched = json!({
            "toolUseResult": { "isAsync": true, "status": "async_launched", "agentId": "ag-9" },
        });
        let launch = [
            synthetic_tool_use(5, "m1", "agent-1", "Agent", json!({ "description": "d" })),
            synthetic_result(6, "agent-1", None, launched),
        ];
        // Launched only: still running.
        let running = timeline(&launch);
        assert_eq!(
            subagent_end(&running, 0),
            (None, None, Some(ActivityStatus::Pending))
        );

        // A notification for something else changes nothing.
        let mut lines = launch.to_vec();
        lines.push(synthetic_queue_notification(
            20,
            "<task-notification><task-id>shell-1</task-id><status>completed</status></task-notification>",
        ));
        assert_eq!(subagent_end(&timeline(&lines), 0).0, None);

        // Its notification as a queue operation, by agent id.
        lines.push(synthetic_queue_notification(
            90,
            "<task-notification>\n<task-id>ag-9</task-id>\n<status>completed</status>\n<result>r</result>\n<usage><total_tokens>10</total_tokens><duration_ms>80123</duration_ms></usage>\n</task-notification>",
        ));
        // The same notification again as a user line: the first one read
        // stands, and the line is not a prompt.
        lines.push(synthetic_prompt(
            95,
            "<task-notification><task-id>ag-9</task-id><status>completed</status></task-notification>",
        ));
        let done = timeline(&lines);
        assert_eq!(kinds(&done), ["subagent"]);
        assert_eq!(
            subagent_end(&done, 0),
            (Some(at(90)), Some(80_123), Some(ActivityStatus::Ok))
        );
        assert_eq!(done.summary.turns, 0);
    }

    #[test]
    fn synthetic_async_subagent_notification_in_a_user_line_by_tool_use_id() {
        let notification = "<task-notification><task-id>zz</task-id><tool-use-id>agent-1</tool-use-id><status>failed</status></task-notification>";
        let activity = timeline(&[
            synthetic_tool_use(5, "m1", "agent-1", "Task", json!({ "description": "d" })),
            synthetic_result(
                6,
                "agent-1",
                None,
                json!({ "toolUseResult": { "status": "async_launched" } }),
            ),
            synthetic_line(
                40,
                "user",
                json!({ "message": { "role": "user", "content": [{ "type": "text", "text": notification }] } }),
            ),
        ]);
        assert_eq!(kinds(&activity), ["subagent"]);
        assert_eq!(
            subagent_end(&activity, 0),
            (Some(at(40)), Some(35_000), Some(ActivityStatus::Error))
        );
    }

    #[test]
    fn synthetic_question_is_a_wait_from_the_call_to_its_result() {
        let call = synthetic_tool_use(
            10,
            "m1",
            "q-1",
            "AskUserQuestion",
            json!({ "questions": [] }),
        );
        let open = timeline(&[synthetic_prompt(1, "go"), call.clone()]);
        assert_eq!(kinds(&open), ["prompt"]);
        assert_eq!(open.summary.waiting_since, Some(at(10)));

        let closed = timeline(&[
            synthetic_prompt(1, "go"),
            call,
            synthetic_result(55, "q-1", None, json!({})),
        ]);
        assert_eq!(kinds(&closed), ["prompt", "wait"]);
        assert_eq!(
            closed.events[1].detail,
            ActivityDetail::Wait {
                reason: WaitReason::Question,
                duration_ms: 45_000,
                ended_at: at(55),
            }
        );
        assert_eq!(closed.events[1].call_id.as_deref(), Some("q-1"));
        assert_eq!(closed.summary.waits, 1);
        assert_eq!(closed.summary.wait_ms, 45_000);
        assert_eq!(closed.summary.waiting_since, None);
    }

    #[test]
    fn synthetic_two_turns_give_an_input_wait() {
        let activity = timeline(&[
            synthetic_prompt(1, "first"),
            synthetic_bash(2, "m1", "t1", "ls"),
            synthetic_result(3, "t1", Some(false), json!({})),
            synthetic_text(10, "m2", "end_turn"),
            synthetic_turn_duration(11, 10_000),
            synthetic_prompt(71, "second"),
            synthetic_text(80, "m3", "end_turn"),
            synthetic_turn_duration(81, 10_500),
        ]);
        assert_eq!(
            kinds(&activity),
            ["prompt", "command", "turnEnd", "wait", "prompt", "turnEnd"]
        );
        assert_eq!(
            activity.events[3].detail,
            ActivityDetail::Wait {
                reason: WaitReason::Input,
                duration_ms: 60_000,
                ended_at: at(71),
            }
        );
        assert_eq!(activity.summary.turns, 2);
        assert_eq!(activity.summary.waits, 1);
        assert_eq!(activity.summary.active_ms, 20_500);
        assert_eq!(activity.summary.waiting_since, Some(at(81)));
    }

    fn turn_ends(activity: &SessionActivity) -> Vec<(String, Option<u64>)> {
        activity
            .events
            .iter()
            .filter_map(|event| match &event.detail {
                ActivityDetail::TurnEnd { duration_ms, .. } => {
                    Some((event.timestamp.clone(), *duration_ms))
                }
                _ => None,
            })
            .collect()
    }

    #[test]
    fn synthetic_end_turn_without_turn_duration_is_one_turn_end() {
        // Two lines of the same `end_turn` message, no `turn_duration`.
        let first_turn = [
            synthetic_prompt(1, "first"),
            synthetic_assistant(9, "m1", thinking(), "end_turn", None),
            synthetic_text(10, "m1", "end_turn"),
        ];
        // At the end of the file.
        let activity = timeline(&first_turn);
        assert_eq!(turn_ends(&activity), [(at(10), None)]);
        assert_eq!(activity.summary.waiting_since, Some(at(10)));

        // Before the next prompt.
        let mut lines = first_turn.to_vec();
        lines.push(synthetic_prompt(40, "second"));
        let activity = timeline(&lines);
        assert_eq!(kinds(&activity), ["prompt", "turnEnd", "wait", "prompt"]);
        assert_eq!(turn_ends(&activity), [(at(10), None)]);

        // Before the agent goes on by itself (woken by a notification).
        let mut lines = first_turn.to_vec();
        lines.push(synthetic_bash(40, "m2", "t1", "ls"));
        lines.push(synthetic_text(50, "m3", "end_turn"));
        lines.push(synthetic_turn_duration(51, 11_000));
        let activity = timeline(&lines);
        assert_eq!(
            kinds(&activity),
            ["prompt", "turnEnd", "command", "turnEnd"]
        );
        assert_eq!(
            turn_ends(&activity),
            [(at(10), None), (at(51), Some(11_000))]
        );
    }

    #[test]
    fn synthetic_turn_duration_without_end_turn_is_a_turn_end() {
        let activity = timeline(&[
            synthetic_prompt(1, "first"),
            synthetic_text(10, "m1", "stop_sequence"),
            synthetic_turn_duration(11, 10_000),
        ]);
        assert_eq!(turn_ends(&activity), [(at(11), Some(10_000))]);
    }

    #[test]
    fn synthetic_multi_edit_and_notebook_edit_are_file_edits() {
        let multi = json!({ "file_path": "/synthetic/a.rs", "edits": [{}, {}] });
        let notebook = json!({ "notebook_path": "/synthetic/n.ipynb", "new_source": "x" });
        let write = json!({ "file_path": "/synthetic/a.rs", "content": "SECRET" });
        let activity = timeline(&[
            synthetic_tool_use(1, "m1", "e1", "MultiEdit", multi),
            synthetic_result(2, "e1", None, json!({})),
            synthetic_tool_use(3, "m2", "e2", "NotebookEdit", notebook),
            synthetic_result(4, "e2", None, json!({})),
            synthetic_tool_use(5, "m3", "e3", "Write", write),
            synthetic_result(6, "e3", Some(false), json!({})),
            // No path: left out.
            synthetic_tool_use(7, "m4", "e4", "Edit", json!({ "old_string": "a" })),
        ]);
        let edits: Vec<_> = activity
            .events
            .iter()
            .map(|event| match &event.detail {
                ActivityDetail::FileEdit {
                    tool,
                    op,
                    path,
                    status,
                    ..
                } => (tool.as_str(), *op, path.as_str(), *status),
                other => panic!("not a file edit: {other:?}"),
            })
            .collect();
        let ok = Some(ActivityStatus::Ok);
        assert_eq!(
            edits,
            [
                ("MultiEdit", FileOp::Edit, "/synthetic/a.rs", ok),
                ("NotebookEdit", FileOp::Edit, "/synthetic/n.ipynb", ok),
                ("Write", FileOp::Write, "/synthetic/a.rs", ok),
            ]
        );
        assert_eq!(activity.summary.file_edits, 3);
        assert_eq!(
            activity.summary.files_changed,
            ["/synthetic/a.rs", "/synthetic/n.ipynb"]
        );
        assert!(!serde_json::to_string(&activity).unwrap().contains("SECRET"));
    }

    #[test]
    fn synthetic_every_edit_tool_of_the_away_summary_is_a_file_edit() {
        for tool in EDIT_TOOLS {
            let input = json!({ "file_path": "/synthetic/a" });
            let activity = timeline(&[synthetic_tool_use(1, "m1", "e1", tool, input)]);
            assert_eq!(kinds(&activity), ["fileEdit"], "{tool}");
        }
        for tool in COMMAND_TOOLS {
            let activity = timeline(&[synthetic_tool_use(1, "m1", "c1", tool, json!({}))]);
            assert_eq!(kinds(&activity), ["command"], "{tool}");
        }
        // Every other tool is a `toolCall`, with the argument it is about.
        for (tool, input, target) in [
            (
                "Read",
                json!({ "file_path": "/synthetic/a" }),
                Some("/synthetic/a"),
            ),
            (
                "Grep",
                json!({ "pattern": "needle", "path": "src" }),
                Some("needle"),
            ),
            (
                "WebFetch",
                json!({ "url": "https://example.com/x", "prompt": "p" }),
                Some("https://example.com/x"),
            ),
            ("Skill", json!({ "skill": "review" }), Some("review")),
            ("TodoWrite", json!({ "todos": [] }), None),
            ("mcp__docs__search", json!({ "query": "  " }), None),
        ] {
            let activity = timeline(&[synthetic_tool_use(1, "m1", "x1", tool, input)]);
            assert_eq!(kinds(&activity), ["toolCall"], "{tool}");
            match &activity.events[0].detail {
                ActivityDetail::ToolCall {
                    tool: recorded,
                    target: found,
                    status,
                    ..
                } => {
                    assert_eq!(recorded, tool);
                    assert_eq!(found.as_deref(), target, "{tool}");
                    assert_eq!(*status, Some(ActivityStatus::Pending), "{tool}");
                }
                other => panic!("{other:?}"),
            }
        }
    }

    #[test]
    fn synthetic_error_results_set_the_status() {
        let edit = json!({ "file_path": "/synthetic/a.rs" });
        let activity = timeline(&[
            synthetic_bash(1, "m1", "t1", "false"),
            synthetic_result(4, "t1", Some(true), json!({})),
            synthetic_tool_use(5, "m2", "e1", "Edit", edit),
            synthetic_result(6, "e1", Some(true), json!({})),
        ]);
        assert_eq!(
            activity.events[0].detail,
            ActivityDetail::Command {
                tool: "Bash".to_string(),
                command: Some("false".to_string()),
                truncated: false,
                duration_ms: Some(3_000),
                status: Some(ActivityStatus::Error),
                recorded_as: None,
            }
        );
        assert!(matches!(
            activity.events[1].detail,
            ActivityDetail::FileEdit {
                status: Some(ActivityStatus::Error),
                ..
            }
        ));
        // A failed edit changed nothing.
        assert_eq!(activity.summary.file_edits, 0);
        assert!(activity.summary.files_changed.is_empty());
        assert_eq!(activity.summary.commands, 1);
    }

    #[test]
    fn synthetic_tool_use_without_a_result_is_pending() {
        let write = json!({ "file_path": "/synthetic/a.rs" });
        let activity = timeline(&[
            synthetic_bash(1, "m1", "t1", "sleep 100"),
            synthetic_tool_use(2, "m1", "e1", "Write", write),
            // A result for a call that was never read.
            synthetic_result(3, "unknown", None, json!({})),
        ]);
        assert_eq!(
            activity.events[0].detail,
            ActivityDetail::Command {
                tool: "Bash".to_string(),
                command: Some("sleep 100".to_string()),
                truncated: false,
                duration_ms: None,
                status: Some(ActivityStatus::Pending),
                recorded_as: None,
            }
        );
        assert!(matches!(
            activity.events[1].detail,
            ActivityDetail::FileEdit {
                status: Some(ActivityStatus::Pending),
                ..
            }
        ));
    }

    #[test]
    fn synthetic_tool_use_id_is_used_once() {
        let call = synthetic_bash(1, "m1", "t1", "ls");
        let activity = timeline(&[call.clone(), call, synthetic_bash(2, "m1", "t1", "other")]);
        assert_eq!(kinds(&activity), ["command"]);
    }

    #[test]
    fn synthetic_usage_is_counted_once_per_message_id() {
        // m1: three lines with the same usage. m2: the output count grows
        // from line to line; the last one read counts. Then m1 again.
        let u1 = usage(10, 100, 1_000, 10_000);
        let bash = json!({
            "type": "tool_use", "id": "t1", "name": "Bash", "input": { "command": "ls" },
        });
        let synthetic_model = json!({
            "message": { "id": "m9", "model": "<synthetic>", "content": [], "usage": usage(5, 5, 5, 5) },
        });
        let lines = [
            synthetic_prompt(1, "go"),
            synthetic_assistant(2, "m1", thinking(), "tool_use", Some(u1.clone())),
            synthetic_assistant(3, "m1", text(), "tool_use", Some(u1.clone())),
            synthetic_assistant(4, "m1", bash, "tool_use", Some(u1.clone())),
            synthetic_result(5, "t1", None, json!({})),
            synthetic_assistant(
                6,
                "m2",
                thinking(),
                "end_turn",
                Some(usage(20, 1, 0, 11_000)),
            ),
            synthetic_assistant(7, "m2", text(), "end_turn", Some(usage(20, 200, 0, 11_000))),
            synthetic_assistant(8, "m1", text(), "tool_use", Some(u1)),
            // Not counted, as in `cost.rs`.
            synthetic_line(9, "assistant", synthetic_model),
        ];
        let activity = timeline(&lines);
        let cost = activity.summary.cost.clone().unwrap();
        assert_eq!(cost.input_tokens, 30);
        assert_eq!(cost.output_tokens, 300);
        assert_eq!(cost.cached_input_tokens, 21_000);
        assert_eq!(cost.total_tokens, 330);
        assert_eq!(cost.model.as_deref(), Some("claude-sonnet-4-5"));
        assert!(cost.cost_available);
        let expected = calculate_cost("claude-sonnet-4-5", "standard", 10, 100, 1_000, 10_000)
            + calculate_cost("claude-sonnet-4-5", "standard", 20, 200, 0, 11_000);
        assert_eq!(cost.cost, Some(expected));
    }

    #[test]
    fn synthetic_cost_is_split_by_turn() {
        let lines = [
            synthetic_prompt(1, "first"),
            synthetic_assistant(2, "m1", text(), "end_turn", Some(usage(10, 100, 0, 0))),
            synthetic_turn_duration(3, 2_000),
            synthetic_prompt(10, "second"),
            synthetic_assistant(11, "m2", text(), "end_turn", Some(usage(1, 2, 0, 0))),
            // No `turn_duration`: the turn end comes from `end_turn`.
            synthetic_prompt(20, "third"),
            synthetic_assistant(21, "m3", text(), "tool_use", Some(usage(1_000, 0, 0, 0))),
        ];
        let activity = timeline(&lines);
        let turn_tokens: Vec<u64> = activity
            .events
            .iter()
            .filter_map(|event| match &event.detail {
                ActivityDetail::TurnEnd { cost, .. } => {
                    Some(cost.as_ref().map_or(0, |cost| cost.total_tokens))
                }
                _ => None,
            })
            .collect();
        assert_eq!(turn_tokens, [110, 3]);
        // The open third turn is in the session total only.
        assert_eq!(activity.summary.cost.unwrap().total_tokens, 1_113);
    }

    #[test]
    fn synthetic_model_without_a_price_gives_tokens_and_no_cost() {
        let unpriced = synthetic_line(
            3,
            "assistant",
            json!({
                "message": {
                    "id": "m2",
                    "model": "synthetic-model-without-a-price",
                    "content": [],
                    "usage": usage(7, 8, 0, 9),
                },
            }),
        );
        let activity = timeline(&[
            synthetic_assistant(2, "m1", text(), "tool_use", Some(usage(10, 100, 0, 0))),
            unpriced.clone(),
        ]);
        let cost = activity.summary.cost.unwrap();
        assert_eq!(cost.cost, None);
        assert!(!cost.cost_available);
        assert_eq!(cost.input_tokens, 17);
        assert_eq!(cost.output_tokens, 108);
        assert_eq!(cost.cached_input_tokens, 9);
        // The model with the most tokens (110 against 15).
        assert_eq!(cost.model.as_deref(), Some("claude-sonnet-4-5"));

        let only_unpriced = timeline(&[unpriced]).summary.cost.unwrap();
        assert_eq!(only_unpriced.cost, None);
        assert_eq!(
            only_unpriced.model.as_deref(),
            Some("synthetic-model-without-a-price")
        );

        // No usage at all: no cost block.
        assert_eq!(timeline(&[synthetic_prompt(1, "go")]).summary.cost, None);
    }

    #[test]
    fn synthetic_sidechain_lines_are_skipped() {
        let mut sidechain: Value =
            serde_json::from_str(&synthetic_bash(2, "m1", "side-1", "rm -rf /")).unwrap();
        sidechain["isSidechain"] = json!(true);
        sidechain["message"]["usage"] = usage(1_000, 1_000, 0, 0);
        let mut side_prompt: Value = serde_json::from_str(&synthetic_prompt(9, "sub")).unwrap();
        side_prompt["isSidechain"] = json!(true);
        let activity = timeline(&[
            synthetic_prompt(1, "go"),
            sidechain.to_string(),
            synthetic_bash(4, "m2", "t1", "ls"),
            side_prompt.to_string(),
        ]);
        assert_eq!(kinds(&activity), ["prompt", "command"]);
        assert_eq!(activity.summary.cost, None);
        assert_eq!(activity.summary.ended_at, Some(at(4)));
    }

    #[test]
    fn synthetic_only_typed_user_lines_are_prompts() {
        let meta = synthetic_line(
            2,
            "user",
            json!({
                "isMeta": true,
                "message": { "role": "user", "content": [{ "type": "text", "text": "skill body" }] },
            }),
        );
        let compact_summary = synthetic_line(
            3,
            "user",
            json!({
                "isCompactSummary": true,
                "message": { "role": "user", "content": "This session is being continued" },
            }),
        );
        let not_prompts = [
            meta,
            compact_summary,
            synthetic_prompt(4, "<command-name>/clear</command-name>"),
            synthetic_prompt(5, "<local-command-stdout>ok</local-command-stdout>"),
            synthetic_prompt(
                6,
                "<task-notification><task-id>x</task-id></task-notification>",
            ),
            synthetic_prompt(8, "  "),
            synthetic_prompt(9, "<system-reminder>only a tag</system-reminder>"),
            synthetic_result(10, "nothing", None, json!({})),
        ];
        let activity = timeline(&not_prompts);
        assert_eq!(activity.summary.turns, 0);
        assert!(activity.events.is_empty(), "{:?}", activity.events);
        // The interrupt line is a turn end, not a prompt.
        let activity = timeline(&[synthetic_prompt(7, "[Request interrupted by user]")]);
        assert_eq!(kinds(&activity), ["turnEnd"]);
        assert_eq!(activity.summary.turns, 0);

        let prompts = [
            synthetic_prompt(1, "plain text"),
            synthetic_line(
                2,
                "user",
                json!({
                    "isMeta": false,
                    "message": { "role": "user", "content": [{ "type": "text", "text": "text block" }] },
                }),
            ),
            synthetic_line(
                3,
                "user",
                json!({ "message": { "role": "user", "content": [{ "type": "image", "source": {} }] } }),
            ),
            synthetic_prompt(4, "<p>HTML, not a system tag</p>"),
        ];
        let activity = timeline(&prompts);
        assert_eq!(kinds(&activity), ["prompt"; 4]);
        assert_eq!(activity.summary.turns, 4);
        // A prompt carries no text.
        let printed = serde_json::to_string(&activity).unwrap();
        assert!(!printed.contains("plain text") && !printed.contains("text block"));
    }

    #[test]
    fn synthetic_malformed_and_unknown_lines_are_skipped() {
        let no_timestamp =
            json!({ "type": "user", "message": { "content": "no time" } }).to_string();
        let odd_blocks = json!({
            "message": {
                "content": [
                    7,
                    null,
                    { "type": "tool_use" },
                    { "type": "tool_use", "id": "", "name": "Bash" },
                    { "type": "tool_use", "id": "x", "name": 5 },
                ],
                "usage": "none",
            },
        });
        let lines = [
            synthetic_prompt(1, "go"),
            "{ this is not json".to_string(),
            String::new(),
            "[1, 2, 3]".to_string(),
            "\"a string\"".to_string(),
            "null".to_string(),
            no_timestamp,
            json!({ "type": "ai-title", "aiTitle": "x" }).to_string(),
            synthetic_line(2, "some-future-type", json!({ "message": 7 })),
            synthetic_line(3, "assistant", json!({ "message": "not an object" })),
            synthetic_line(3, "assistant", odd_blocks),
            synthetic_line(
                3,
                "user",
                json!({ "message": { "content": [{ "type": "tool_result" }, 5] } }),
            ),
            synthetic_line(3, "user", json!({ "message": null })),
            synthetic_line(3, "system", json!({ "subtype": "stop_hook_summary" })),
            synthetic_line(3, "queue-operation", json!({ "content": 5 })),
            synthetic_line(
                3,
                "user",
                json!({ "timestamp": "not a time", "message": {} }),
            ),
            synthetic_bash(4, "m1", "t1", "ls"),
        ];
        let activity = timeline(&lines);
        assert_eq!(kinds(&activity), ["prompt", "command"]);
        assert_eq!(activity.project_path.as_deref(), Some("/synthetic/project"));
        assert_eq!(activity.summary.started_at, Some(at(1)));
        assert_eq!(activity.summary.ended_at, Some(at(4)));
    }

    #[test]
    fn synthetic_command_text_is_cleaned_and_cut_by_assemble() {
        let tagged = "echo one\n\techo two <system-reminder>hidden</system-reminder>\r\necho three";
        let long = "x".repeat(450);
        let raw = extract_from_lines([
            synthetic_bash(1, "m1", "t1", tagged),
            synthetic_bash(2, "m1", "t2", &long),
            synthetic_tool_use(3, "m1", "t3", "Bash", json!({})),
        ]);
        // The extractor passes the text on as recorded.
        assert!(matches!(
            &raw.events[0].kind,
            RawKind::Command { text: Some(text), .. } if text == tagged
        ));
        let activity = assemble(SessionProvider::ClaudeCode, "synthetic", raw);
        let commands: Vec<(Option<String>, bool)> = activity
            .events
            .iter()
            .map(|event| match &event.detail {
                ActivityDetail::Command {
                    command, truncated, ..
                } => (command.clone(), *truncated),
                other => panic!("not a command: {other:?}"),
            })
            .collect();
        assert_eq!(
            commands[0],
            (Some("echo one echo two echo three".to_string()), false)
        );
        assert_eq!(commands[1], (Some("x".repeat(200)), true));
        // A call without a command: no text, not an empty one.
        assert_eq!(commands[2], (None, false));
        assert!(!serde_json::to_string(&activity)
            .unwrap()
            .contains("\"command\":\"\""));
    }

    fn synthetic_interrupt(seconds: u32, text: &str) -> String {
        synthetic_line(
            seconds,
            "user",
            json!({ "message": { "role": "user", "content": [{ "type": "text", "text": text }] } }),
        )
    }

    fn turn_end_details(activity: &SessionActivity) -> Vec<(String, Option<u64>, bool)> {
        activity
            .events
            .iter()
            .filter_map(|event| match &event.detail {
                ActivityDetail::TurnEnd {
                    duration_ms,
                    aborted,
                    ..
                } => Some((event.timestamp.clone(), *duration_ms, *aborted)),
                _ => None,
            })
            .collect()
    }

    /// The user stops a running command: an error result, the interrupt
    /// line, and a new prompt ten minutes later.
    #[test]
    fn synthetic_interrupted_tool_use_is_an_aborted_turn_end_and_a_wait() {
        let activity = timeline(&[
            synthetic_prompt(1, "first"),
            synthetic_bash(2, "m1", "t1", "sleep 999"),
            synthetic_result(30, "t1", Some(true), json!({})),
            synthetic_interrupt(30, "[Request interrupted by user for tool use]"),
            synthetic_prompt(630, "second"),
        ]);
        assert_eq!(
            kinds(&activity),
            ["prompt", "command", "turnEnd", "wait", "prompt"]
        );
        assert_eq!(turn_end_details(&activity), [(at(30), None, true)]);
        assert_eq!(activity.summary.waits, 1);
        assert_eq!(activity.summary.wait_ms, 600_000);
        assert_eq!(activity.summary.turns, 2);
        let printed = serde_json::to_value(&activity).unwrap();
        assert_eq!(printed["events"][2]["aborted"], true);
        // Not a prompt, and the command failed.
        assert!(matches!(
            activity.events[1].detail,
            ActivityDetail::Command {
                status: Some(ActivityStatus::Error),
                ..
            }
        ));
    }

    /// The shape seen in a Claude Code 2.1.336 transcript: the turn is
    /// stopped while the model thinks, no tool call is open.
    #[test]
    fn synthetic_interrupt_without_a_tool_call_ends_the_turn() {
        let activity = timeline(&[
            synthetic_prompt(1, "first"),
            synthetic_assistant(5, "m1", thinking(), "tool_use", None),
            synthetic_interrupt(15, "[Request interrupted by user]"),
        ]);
        assert_eq!(kinds(&activity), ["prompt", "turnEnd"]);
        assert_eq!(turn_end_details(&activity), [(at(15), None, true)]);
        assert_eq!(activity.summary.waiting_since, Some(at(15)));
        // A string content is read the same way.
        let activity = timeline(&[
            synthetic_prompt(1, "first"),
            synthetic_prompt(15, "[Request interrupted by user]"),
        ]);
        assert_eq!(turn_end_details(&activity), [(at(15), None, true)]);
    }

    /// A `turn_duration` for the stopped turn: one turn end, with the
    /// recorded duration, still marked as aborted.
    #[test]
    fn synthetic_interrupt_followed_by_turn_duration_is_one_turn_end() {
        let activity = timeline(&[
            synthetic_prompt(1, "first"),
            synthetic_bash(2, "m1", "t1", "sleep 999"),
            synthetic_result(30, "t1", Some(true), json!({})),
            synthetic_interrupt(30, "[Request interrupted by user for tool use]"),
            synthetic_turn_duration(31, 29_500),
            synthetic_prompt(90, "second"),
            synthetic_text(95, "m2", "end_turn"),
            synthetic_turn_duration(96, 6_000),
        ]);
        assert_eq!(
            turn_end_details(&activity),
            [(at(31), Some(29_500), true), (at(96), Some(6_000), false)]
        );
        assert_eq!(activity.summary.active_ms, 35_500);
        assert_eq!(activity.summary.waits, 1);
        // An `end_turn` held back before the interrupt line is the same
        // turn end, not a second one.
        let activity = timeline(&[
            synthetic_prompt(1, "first"),
            synthetic_text(10, "m1", "end_turn"),
            synthetic_interrupt(12, "[Request interrupted by user]"),
        ]);
        assert_eq!(turn_end_details(&activity), [(at(12), None, true)]);
    }

    /// The re-review's reproductions of interrupt lines that are not one.
    #[test]
    fn synthetic_lines_that_only_look_like_an_interrupt_end_no_turn() {
        let first_turn = || {
            vec![
                synthetic_prompt(1, "first"),
                synthetic_text(5, "m1", "end_turn"),
                synthetic_turn_duration(6, 5_000),
            ]
        };
        // A typed prompt that starts with the marker is a prompt. Before: no
        // prompt, and an aborted turn end at 60.
        let mut lines = first_turn();
        lines.extend([
            synthetic_prompt(60, "[Request interrupted by user] please continue"),
            synthetic_text(65, "m2", "end_turn"),
            synthetic_turn_duration(66, 5_000),
        ]);
        let activity = timeline(&lines);
        assert_eq!(
            kinds(&activity),
            ["prompt", "turnEnd", "wait", "prompt", "turnEnd"]
        );
        assert_eq!(
            turn_end_details(&activity),
            [(at(6), Some(5_000), false), (at(66), Some(5_000), false)]
        );
        // `isMeta` and compaction summary lines are never an interrupt.
        // Before: an aborted turn end at 20.
        for flag in ["isMeta", "isCompactSummary"] {
            let mut lines = first_turn();
            lines.push(synthetic_line(
                20,
                "user",
                json!({ flag: true, "message": {"role": "user",
                    "content": "[Request interrupted by user]"}}),
            ));
            let activity = timeline(&lines);
            assert_eq!(
                turn_end_details(&activity),
                [(at(6), Some(5_000), false)],
                "{flag}"
            );
        }
        // A marker after a turn end with nothing since: the turn had already
        // ended. Before: a second, aborted turn end.
        let activity = timeline(&[
            synthetic_prompt(1, "first"),
            synthetic_turn_duration(29, 28_000),
            synthetic_prompt(30, "[Request interrupted by user]"),
            synthetic_prompt(90, "next"),
        ]);
        assert_eq!(kinds(&activity), ["prompt", "turnEnd", "wait", "prompt"]);
        assert_eq!(turn_end_details(&activity), [(at(29), Some(28_000), false)]);
        assert_eq!(activity.summary.turns, 2);
        // The marker inside a tool result is not the user line.
        let activity = timeline(&[
            synthetic_prompt(1, "first"),
            synthetic_bash(5, "m1", "t1", "cat log"),
            synthetic_line(
                6,
                "user",
                json!({"message": {"role": "user", "content": [{"type": "tool_result",
                    "tool_use_id": "t1",
                    "content": [{"type": "text", "text": "[Request interrupted by user]"}]}]}}),
            ),
            synthetic_text(9, "m2", "end_turn"),
            synthetic_turn_duration(10, 9_000),
        ]);
        assert_eq!(turn_end_details(&activity), [(at(10), Some(9_000), false)]);
    }

    /// The marker with a system tag beside it, in a second text block or the
    /// same text, is still the interrupt: system tags are left out, as for a
    /// prompt. Before: a prompt and no turn end.
    #[test]
    fn synthetic_interrupt_with_a_system_tag_beside_it_ends_the_turn() {
        let contents = [
            json!([{"type": "text", "text": "[Request interrupted by user]"},
                {"type": "text", "text": "<system-reminder>x</system-reminder>"}]),
            json!("[Request interrupted by user]\n<system-reminder>x</system-reminder>\n"),
        ];
        for content in contents {
            let activity = timeline(&[
                synthetic_prompt(1, "first"),
                synthetic_assistant(5, "m1", thinking(), "tool_use", None),
                synthetic_line(
                    15,
                    "user",
                    json!({"message": {"role": "user", "content": content.clone()}}),
                ),
            ]);
            assert_eq!(kinds(&activity), ["prompt", "turnEnd"], "{content}");
            assert_eq!(turn_end_details(&activity), [(at(15), None, true)]);
            assert_eq!(activity.summary.turns, 1);
        }
    }

    #[test]
    fn synthetic_cache_writes_are_counted_and_the_model_with_most_tokens_is_named() {
        let haiku = |seconds: u32, id: &str, usage: Value| {
            synthetic_line(
                seconds,
                "assistant",
                json!({ "message": { "id": id, "model": "claude-haiku-4-5", "content": [],
                    "usage": usage } }),
            )
        };
        let activity = timeline(&[
            // Sonnet: fewer tokens, higher cost.
            synthetic_assistant(2, "m1", text(), "tool_use", Some(usage(10, 400, 5_000, 0))),
            haiku(3, "m2", usage(900, 100, 1_000, 2_000)),
        ]);
        let cost = activity.summary.cost.unwrap();
        assert_eq!(cost.cache_write_tokens, 6_000);
        assert_eq!(cost.cached_input_tokens, 2_000);
        assert_eq!((cost.input_tokens, cost.output_tokens), (910, 500));
        assert_eq!(cost.total_tokens, 1_410);
        assert_eq!(cost.model.as_deref(), Some("claude-haiku-4-5"));
        let expected = calculate_cost("claude-sonnet-4-5", "standard", 10, 400, 5_000, 0)
            + calculate_cost("claude-haiku-4-5", "standard", 900, 100, 1_000, 2_000);
        assert_eq!(cost.cost, Some(expected));
    }

    #[test]
    fn synthetic_long_agent_type_is_cut() {
        let input = json!({ "subagent_type": "x".repeat(300), "description": "d" });
        let activity = timeline(&[synthetic_tool_use(1, "m1", "a1", "Agent", input)]);
        match &activity.events[0].detail {
            ActivityDetail::Subagent { agent_type, .. } => {
                assert_eq!(agent_type.as_deref(), Some("x".repeat(200).as_str()));
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn synthetic_empty_timestamp_is_no_timestamp() {
        let mut line: Value = serde_json::from_str(&synthetic_bash(1, "m1", "t1", "ls")).unwrap();
        line["timestamp"] = json!("");
        let activity = timeline(&[line.to_string(), synthetic_bash(2, "m2", "t2", "pwd")]);
        assert_eq!(kinds(&activity), ["command"]);
        assert!(activity
            .events
            .iter()
            .all(|event| !event.timestamp.is_empty()));
    }

    #[test]
    fn synthetic_started_and_ended_are_the_earliest_and_latest_record_times() {
        // The second line is written with an earlier time than the first.
        let activity = timeline(&[
            synthetic_line(10, "attachment", json!({})),
            synthetic_line(5, "attachment", json!({})),
            synthetic_prompt(20, "go"),
            synthetic_line(15, "attachment", json!({})),
        ]);
        assert_eq!(activity.summary.started_at, Some(at(5)));
        assert_eq!(activity.summary.ended_at, Some(at(20)));
    }

    /// `is_turn_boundary` says yes exactly for the lines the timeline reads
    /// as a prompt or a turn end when read on their own.
    #[test]
    fn synthetic_turn_boundary_agrees_with_the_timeline() {
        let mut meta: Value = serde_json::from_str(&synthetic_prompt(1, "go")).unwrap();
        meta["isMeta"] = json!(true);
        let mut side: Value = serde_json::from_str(&synthetic_text(1, "m9", "end_turn")).unwrap();
        side["isSidechain"] = json!(true);
        let cases = [
            (synthetic_prompt(1, "go"), true),
            (synthetic_text(1, "m1", "end_turn"), true),
            (
                synthetic_line(
                    1,
                    "system",
                    json!({ "subtype": "turn_duration", "durationMs": 5 }),
                ),
                true,
            ),
            (synthetic_prompt(1, "[Request interrupted by user]"), true),
            (synthetic_text(1, "m1", "tool_use"), false),
            (synthetic_bash(1, "m1", "t1", "ls"), false),
            (synthetic_result(1, "t1", None, json!({})), false),
            (
                synthetic_prompt(1, "<command-name>/clear</command-name>"),
                false,
            ),
            (meta.to_string(), false),
            (side.to_string(), false),
            (synthetic_line(1, "attachment", json!({})), false),
        ];
        for (line, want) in cases {
            let value: Value = serde_json::from_str(&line).unwrap();
            assert_eq!(is_turn_boundary(&value), want, "{line}");
            let read = extract_from_lines([line.as_str()]);
            let timeline = read
                .events
                .iter()
                .any(|e| matches!(e.kind, RawKind::Prompt | RawKind::TurnEnd { .. }));
            assert_eq!(timeline, want, "timeline: {line}");
        }
    }

    /// The kept, half-read transcript gives the activity of a whole read at
    /// every length, a cut last line and a line that is not UTF-8 included.
    #[test]
    fn a_kept_transcript_that_grows_gives_the_activity_of_a_whole_read() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("synthetic.jsonl");
        let mut text = Vec::new();
        for turn in 0..40u32 {
            let (at, id) = (1 + turn * 10, |kind: &str| format!("{kind}{turn}"));
            for line in [
                synthetic_prompt(at, "go"),
                synthetic_bash(at + 1, &id("m"), &id("t"), "ls"),
                synthetic_result(at + 2, &id("t"), Some(turn % 3 == 0), json!({})),
                synthetic_text(at + 3, &id("n"), "end_turn"),
                synthetic_turn_duration(at + 4, 4_000),
            ] {
                text.extend_from_slice(line.as_bytes());
                text.push(b'\n');
            }
        }
        let whole = |bytes: &[u8]| {
            let mut extractor = Extractor::default();
            for line in bytes.split(|byte| *byte == b'\n') {
                extractor.ingest(parse_line(line));
            }
            extractor.finish()
        };
        let mut len = 0;
        for step in [10, 300, 4_000, 1, 977, 6_000, 0, usize::MAX] {
            let old = len;
            len = text.len().min(len + step.min(text.len()));
            let mut file = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(&path)
                .unwrap();
            std::io::Write::write_all(&mut file, &text[old..len]).unwrap();
            let file = open_regular(&path).unwrap();
            let stamp = FileVersion::from_metadata(&file.metadata().unwrap()).unwrap();
            let kept = read_kept(&path, &file, stamp, Instant::now()).unwrap();
            assert_eq!(kept.finish(), whole(&text[..len]), "after {len} bytes");
        }
        // Another file under the same name is not read on from the old one.
        let other = [synthetic_prompt(1, "other"), "x".repeat(text.len())].join("\n");
        std::fs::write(&path, &other).unwrap();
        let file = open_regular(&path).unwrap();
        let stamp = FileVersion::from_metadata(&file.metadata().unwrap()).unwrap();
        let kept = read_kept(&path, &file, stamp, Instant::now()).unwrap();
        assert_eq!(kept.finish(), whole(other.as_bytes()));
    }
}
