//! Codex half of the activity timeline: reads the rollout files of one
//! thread and returns the facts `activity::assemble` turns into the
//! timeline.
//!
//! See the contract in `session/activity.rs`.
//!
//! # What is read
//!
//! Every rollout file of the thread (`rollout-<time>-<thread id>.jsonl`
//! anywhere under the sessions root, plain or compressed:
//! `session::rollout_file`), in path order, one line at a time. A line that
//! is not JSON is skipped. A thread without a rollout file is an error, not
//! an empty timeline.
//!
//! - **Prompt**: `event_msg` `user_message`, or `event_msg` `item_completed`
//!   with a `UserMessage` item. A turn that has both for one prompt gives
//!   one event. A turn with neither falls back to the `response_item` user
//!   messages that `codex.rs` accepts as a session title.
//! - **Command**: an execution record (`event_msg` `item_completed` whose
//!   item is a `CommandExecution`), one event per record; see "Execution
//!   records" below. Besides those:
//!   - a `function_call` `exec_command` / `shell` / `shell_command` /
//!     `container.exec`, unless an execution record that is an event has
//!     its call id (then the record is the event). A call without one
//!     (still running, killed, in a rollout without records, or whose
//!     record is left out: `user_shell`, `unified_exec_interaction`, no
//!     timestamp) is an event of its own.
//!   - every `tools.exec_command(...)` call site of a code-mode `exec`
//!     script, in script order, only in a rollout file without execution
//!     records.
//!
//!   `write_stdin` is not a command. A command that goes on after its call
//!   came back (`exec_command` with a session) ends with the `write_stdin`
//!   call that says so.
//! - **File edit**: a patch record, one event per file it changed; see
//!   "Patch records" below. A patch without a record is read from the text
//!   of its call: `apply_patch` (a tool call of its own, the argument vector
//!   `["apply_patch", "<patch>"]`, a shell heredoc
//!   `apply_patch <<'EOF' ... EOF` given to a shell tool or to
//!   `exec_command`, or `tools.apply_patch("...")` in a script), one event
//!   per file header. A command that looks like an `apply_patch` call but is
//!   not one of these forms is a command without text: patch content is
//!   never printed as a command.
//! - **Question**: `request_user_input`, closed by the output of its call.
//! - **Turn end**: `task_complete` / `turn_aborted` (marked `aborted`),
//!   with the recorded `duration_ms`, or else the time since the turn's
//!   `task_started`. A turn that was rolled back later
//!   (`thread_rolled_back`) stays in the timeline: its commands did run.
//! - **Subagent**: other threads whose first line (`session_meta`) names
//!   this thread as `source.subagent.thread_spawn.parent_thread_id`. Only
//!   files named for a day from the day before the thread's first record to
//!   the day after its last are read.
//!
//! Every file is opened with `rollout_file::open_regular`: a FIFO or a link
//! is not read.
//!
//! # Execution records
//!
//! Codex writes `item_completed` with a `CommandExecution` item when a
//! command it started has finished (`core/src/tools/events.rs`
//! `emit_exec_end` in Codex 0.171), one per process, whichever tool started
//! it. Rollouts in the paginated history mode keep these records; legacy
//! rollouts do not (`rollout/src/policy.rs`). The item has `id`, `command`
//! (an argument vector), `source`, `status` (`completed` / `failed` /
//! `declined`), `exit_code`, `duration` (a serde `std::time::Duration`:
//! `{"secs", "nanos"}`) and the command's output (`aggregated_output`).
//! Fields that are missing are left out of the event: the corpus record
//! keeps only the item's `type`.
//!
//! What a command printed is read for one thing: whether a test run or a
//! check passed (`review_runs`, for the review card). Of the output, that
//! keeps one line at most.
//!
//! The `id` is the id of the tool call that ran the command
//! (`ToolEventCtx::call_id`). For a `function_call` that is its `call_id`,
//! so the two are paired by it. A `tools.exec_command` call in a script is
//! dispatched with a new id, `exec-<uuid>` (`core/src/tools/code_mode/
//! delegate.rs`), which no record of the script holds: a call site cannot
//! be paired with its record. So in a file with records the script call
//! sites are not counted, and a script command that is still running (no
//! record yet) is not shown. A record without an `id` pairs with nothing.
//!
//! An `apply_patch` heredoc given to `exec_command` is applied by Codex
//! without starting a process (`intercept_apply_patch`), so it has a patch
//! record and no execution record. An execution record whose command looks
//! like `apply_patch` (a process did run) is a command without text.
//!
//! Such a command event has `recordedAs: "execution"`, the tool name
//! `CommandExecution`, and the time of the record, which is when the command
//! ended. A `user_shell` command (typed by the user) and a
//! `unified_exec_interaction` record (input sent to a running command) are
//! not commands of the agent and are left out.
//!
//! # Patch records
//!
//! For each patch it applied, Codex writes `item_completed` with a
//! `FileChange` item (paginated history mode) or `patch_apply_end` (legacy):
//! the id of the call, `status` (`completed` / `failed` / `declined`) and
//! `changes`, an object from absolute path to `{"type": "add" | "delete",
//! "content"}` or `{"type": "update", "unified_diff", "move_path"}`. A
//! patch that does not fit its file has no record, only an output that says
//! so. (Checked with Codex 0.180.)
//!
//! The record stands for what the text of the call says. The text can be
//! missing (a script passes a variable, or a template in a loop), name
//! files under another folder (`cd docs && apply_patch <<'EOF'`), or be a
//! patch that was never applied. A file that keeps these records shows the
//! patches in its scripts from them only. Paths are printed relative to the
//! session's folder, as patches name them; a file elsewhere keeps its
//! absolute path.
//!
//! In a script a patch has a new id, as a command has. While one script
//! runs, its records are its own, so the edit gets the id of the script's
//! call; else it keeps the id of the record.
//!
//! An item without `changes` (the corpus record keeps only the item's
//! `type`) says nothing: the texts are used.
//!
//! # Scripts
//!
//! Code mode records one `exec` call whose input is JavaScript. The script
//! is not run: [`exec_script_calls`] reads it as tokens, so text inside a
//! string or a comment is never a call. A command's text is reported only
//! when `cmd` is one plain string literal; otherwise the event has no text.
//! One script has one output record, so its commands have no result, no
//! duration and no status. Script commands are used only for a rollout
//! without execution records, and are marked `recordedAs:
//! "scriptCallSite"`: a call site is not a run. The same goes for its
//! patches and the patch records. Where a `/` can be read two ways, see
//! [`exec_script_calls`].
//!
//! # Several rollout files
//!
//! A resumed thread can have more than one file, and a later file can
//! repeat the start of an earlier one. A line that an earlier file already
//! held is not counted again, and a tool call id is counted once. Token
//! totals are cumulative per file; they are turned into differences per
//! file, as `codex_archive` does.

use super::shell_output::ShellOutput;
use crate::session::activity::{
    primary_model, ActivityCost, ActivityStatus, AgentMessage, CommandFacts, CommandRecord, FileOp,
    LineCount, RawActivity, RawEvent, RawKind, ReviewFacts,
};
use crate::session::adapters::path_of_uri;
use crate::session::codex_archive::CodexTokenUsage;
use crate::session::review_subagents::SubagentActivity;
use crate::session::rollout_file;
use crate::session::skipped_tests::EditedLines;
use crate::session::source::{SessionIdentity, SessionProvider};
use serde_json::Value;
use std::collections::hash_map::DefaultHasher;
use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::io::{self, BufRead, BufReader, Read};
use std::path::{Path, PathBuf};

/// The first line of a rollout is read up to this size when looking for
/// subagent threads. A longer first line is not a subagent header we can
/// read, and the file is skipped.
const CHILD_HEADER_MAX_BYTES: u64 = 1024 * 1024;

/// The activity of the Codex thread `session_id`, read from the rollout
/// files under `home/.codex/sessions`.
pub(crate) fn extract(home: &Path, session_id: &str) -> Result<RawActivity, String> {
    extract_under(
        &crate::session::codex_archive::default_sessions_root(home),
        session_id,
    )
}

/// [`extract`] with the rollout files read under `sessions_root`.
pub(crate) fn extract_under(sessions_root: &Path, thread_id: &str) -> Result<RawActivity, String> {
    let not_found = || format!("Codex session {thread_id} not found");
    if thread_id.is_empty() {
        return Err(not_found());
    }
    // One walk of the tree: names and metadata only, nothing is written.
    let mut all = crate::session::codex::collect_rollout_paths(sessions_root);
    all.sort();
    // Thread ids are UUIDs; `codex::thread_id_from_rollout_filename` gives
    // them in lower case, whatever the case of the file name.
    let suffix = format!("-{}.jsonl", thread_id.to_ascii_lowercase());
    let (own, others): (Vec<PathBuf>, Vec<PathBuf>) = all.into_iter().partition(|path| {
        file_name(path)
            .and_then(rollout_file::plain_name)
            .is_some_and(|name| name.to_ascii_lowercase().ends_with(&suffix))
    });
    if own.is_empty() {
        return Err(not_found());
    }

    let mut extractor = Extractor {
        dedupe_lines: own.len() > 1,
        ..Extractor::default()
    };
    let mut read_any = false;
    let mut last_error = None;
    for path in &own {
        match extractor.read_rollout(path) {
            Ok(()) => read_any = true,
            Err(error) => last_error = Some(format!("Failed to open {}: {error}", path.display())),
        }
    }
    if !read_any {
        return Err(last_error.unwrap_or_else(not_found));
    }

    let days = thread_days(&own, extractor.first_millis(), extractor.last_millis());
    let mut raw = extractor.finish();
    raw.events
        .extend(child_thread_events(&others, thread_id, days));
    Ok(raw)
}

/// What the threads that a session spawned did, and those that these spawned,
/// for the review card. `activity` is that of the session.
pub(crate) fn subagents(home: &Path, activity: &RawActivity) -> Vec<SubagentActivity> {
    subagents_under(
        &crate::session::codex_archive::default_sessions_root(home),
        activity,
    )
}

/// [`subagents`] with the rollout files read under `sessions_root`.
fn subagents_under(sessions_root: &Path, activity: &RawActivity) -> Vec<SubagentActivity> {
    fn spawned(activity: &RawActivity) -> impl Iterator<Item = (&String, Option<&String>)> {
        activity
            .events
            .iter()
            .filter_map(|event| match &event.kind {
                RawKind::Subagent {
                    child_session_key: Some(key),
                    agent_type,
                    ..
                } => Some((key, agent_type.as_ref())),
                _ => None,
            })
    }
    // Its key, the key of the one among the session's own that it is or
    // belongs to, and its role.
    let mut open: Vec<(String, String, Option<String>)> = spawned(activity)
        .map(|(key, role)| (key.clone(), key.clone(), role.cloned()))
        .collect();
    let mut seen: HashSet<String> = open.iter().map(|(key, ..)| key.clone()).collect();
    let mut found = Vec::new();
    while let Some((key, shown_as, label)) = open.pop() {
        let Some((_, thread_id)) = key.split_once(':') else {
            continue;
        };
        let Ok(activity) = extract_under(sessions_root, thread_id) else {
            continue;
        };
        for (key, role) in spawned(&activity) {
            if seen.insert(key.clone()) {
                open.push((key.clone(), shown_as.clone(), role.cloned()));
            }
        }
        found.push(SubagentActivity {
            shown_as: Some(shown_as),
            label,
            own_session: Some(thread_id.to_string()),
            activity,
        });
    }
    found
}

/// The ids of the Codex threads under `home/.codex/sessions` that start with
/// `prefix`, sorted and distinct, from the rollout file names. Only
/// directory listings are read and nothing is written: no archive cache.
///
/// Ids are in lower case, and `prefix` matches in any case, as
/// [`extract_under`] matches the file names.
pub(crate) fn thread_ids_under(home: &Path, prefix: &str) -> Vec<String> {
    let root = crate::session::codex_archive::default_sessions_root(home);
    let prefix = prefix.to_ascii_lowercase();
    let mut ids: Vec<String> = crate::session::codex::collect_rollout_paths(&root)
        .iter()
        .filter_map(|path| crate::session::codex::thread_id_from_rollout_filename(path))
        .filter(|id| id.starts_with(&prefix))
        .collect();
    ids.sort();
    ids.dedup();
    ids
}

fn file_name(path: &Path) -> Option<&str> {
    path.file_name().and_then(|name| name.to_str())
}

// ── Reading the thread's own records ────────────────────────────────

/// What the output record of a tool call completes.
enum OpenCall {
    /// A command recorded as a call of its own: index in `events`.
    Command(usize),
    /// The file edits of a patch recorded as a call of its own.
    Patch(Vec<usize>),
    /// A question. `alone` is false when it shares a script with other tool
    /// calls: then the script's output is not the time of the answer.
    Question { index: usize, alone: bool },
    /// Any other tool call (`toolCall`): index in `events`.
    Tool(usize),
    /// `write_stdin`: input to a command that goes on, or a look at it. Its
    /// session.
    Stdin(i64),
}

/// A command that went on after its call came back.
struct Running {
    /// Index in `events`.
    index: usize,
    call_id: String,
    output: ShellOutput,
}

/// Tools that manage subagents. A subagent is one `subagent` event, read
/// from its own thread (`child_thread_events`), so these calls are not
/// `toolCall` events too.
const AGENT_TOOLS: &[&str] = &[
    "spawn_agent",
    "send_input",
    "wait",
    "wait_agent",
    "close_agent",
    "resume_agent",
];

/// Arguments that name what a tool call is about, first match wins.
const TARGET_KEYS: &[&str] = &["path", "file_path", "url", "query", "pattern"];

/// Token usage per model, in the order the models were first seen.
#[derive(Default)]
struct Usage {
    per_model: Vec<(String, CodexTokenUsage)>,
}

impl Usage {
    fn add(&mut self, model: &str, usage: CodexTokenUsage) {
        if usage.is_zero() {
            return;
        }
        match self.per_model.iter_mut().find(|(name, _)| name == model) {
            Some((_, total)) => total.add_assign(usage),
            None => self.per_model.push((model.to_string(), usage)),
        }
    }

    /// `None` without usage. The price is set only when every model that
    /// was used has one in `cost.rs`.
    fn cost(&self) -> Option<ActivityCost> {
        if self.per_model.is_empty() {
            return None;
        }
        let mut total = CodexTokenUsage::default();
        let mut usd = Some(0.0);
        for (model, usage) in &self.per_model {
            total.add_assign(*usage);
            let price = crate::session::cost::estimate_codex_cost(
                model,
                usage.input_tokens,
                usage.cached_input_tokens,
                usage.output_tokens,
            );
            usd = match (usd, price) {
                (Some(sum), Some(price)) => Some(sum + price),
                _ => None,
            };
        }
        Some(ActivityCost {
            cost: usd,
            cost_available: usd.is_some(),
            model: primary_model(
                self.per_model
                    .iter()
                    .map(|(model, usage)| (model.as_str(), usage.total_tokens)),
            ),
            input_tokens: total.input_tokens,
            cached_input_tokens: total.cached_input_tokens,
            cache_write_tokens: 0,
            output_tokens: total.output_tokens,
            reasoning_output_tokens: total.reasoning_output_tokens,
            total_tokens: total.total_tokens,
            cache_write_tokens_unknown: false,
        })
    }
}

/// The turn being read.
#[derive(Default)]
struct Turn {
    /// Timestamp of `task_started`.
    started_at: Option<String>,
    user_messages: u32,
    completed_user_items: u32,
    /// Prompt events of this turn so far.
    prompts: u32,
    /// Timestamps of the `response_item` user messages: the prompts when
    /// the turn has no prompt record of the two kinds above.
    fallback_prompts: Vec<String>,
}

/// See "Patch records" in the module documentation.
#[derive(Default)]
struct FilePatches {
    /// Edits read from the text of scripts: indices in `events`.
    from_scripts: Vec<usize>,
    /// The header says that a record is kept of each patch.
    paginated: bool,
    /// A record was read, with and without what it changed.
    recorded: bool,
    recorded_bare: bool,
}

impl FilePatches {
    /// Whether a patch without a record was not applied.
    fn all_recorded(&self) -> bool {
        self.recorded || (self.paginated && !self.recorded_bare)
    }
}

#[derive(Default)]
struct Extractor {
    /// `None`: an event that was taken back.
    events: Vec<Option<RawEvent>>,
    review: ReviewFacts,
    session_cwd: Option<String>,
    turn_cwd: Option<String>,
    /// The git branch when the thread started.
    first_branch: Option<String>,
    first: Option<(i64, String)>,
    last: Option<(i64, String)>,
    /// Model of the latest `turn_context`.
    model: String,
    turn: Turn,
    seen_calls: HashSet<String>,
    /// Ids of the execution records that are events. A tool call with one
    /// of these ids is that event.
    seen_executions: HashSet<String>,
    open_calls: HashMap<String, OpenCall>,
    /// Command events of the file being read that come from script call
    /// sites. Taken back at the end of the file if it has execution records.
    file_script_commands: Vec<usize>,
    /// Command events from tool calls of their own, with the call id. Taken
    /// back at the end if an execution record has the same id.
    call_commands: Vec<(usize, String)>,
    /// What the file being read says of its patches.
    patches: FilePatches,
    /// The events of each tool call that is, or may be, a patch. Taken back
    /// when a patch record has its id.
    patch_calls: HashMap<String, Vec<usize>>,
    /// Ids of the patch records that were read.
    seen_patches: HashSet<String>,
    /// Lines that the edits at these indices of `events` add and remove.
    line_counts: Vec<(usize, LineCount)>,
    /// Call ids of the scripts that have no output yet.
    open_scripts: Vec<String>,
    /// Commands that went on, by session.
    running: HashMap<i64, Running>,
    /// The file being read has execution records.
    file_has_executions: bool,
    /// The thread has several files: remember lines to drop repeated ones.
    dedupe_lines: bool,
    earlier_lines: HashSet<u64>,
    current_lines: HashSet<u64>,
    /// Cumulative total of the file being read.
    stream_total: CodexTokenUsage,
    seen_token_events: HashSet<(String, String, CodexTokenUsage, bool)>,
    session_usage: Usage,
    turn_usage: Usage,
}

impl Extractor {
    fn read_rollout(&mut self, path: &Path) -> io::Result<()> {
        let mut reader = BufReader::new(rollout_file::open_regular(path)?);
        self.stream_total = CodexTokenUsage::default();
        self.file_script_commands.clear();
        self.file_has_executions = false;
        self.patches = FilePatches::default();
        self.open_scripts.clear();
        let mut line = Vec::new();
        loop {
            line.clear();
            // A read error in the middle keeps what was read before it.
            match reader.read_until(b'\n', &mut line) {
                Ok(0) | Err(_) => break,
                Ok(_) => {}
            }
            let record = line.trim_ascii();
            if record.is_empty() {
                continue;
            }
            let mut repeated = false;
            if self.dedupe_lines {
                let mut hasher = DefaultHasher::new();
                record.hash(&mut hasher);
                let hash = hasher.finish();
                repeated = self.earlier_lines.contains(&hash);
                self.current_lines.insert(hash);
            }
            if let Ok(value) = serde_json::from_slice::<Value>(record) {
                self.record(&value, repeated);
            }
        }
        self.earlier_lines.extend(self.current_lines.drain());
        // This file records what ran. A script call site cannot be paired
        // with its record (see "Execution records"): the records stand for
        // the scripts' commands.
        if self.file_has_executions {
            for index in std::mem::take(&mut self.file_script_commands) {
                self.events[index] = None;
            }
        }
        // The same for the scripts' patches (see "Patch records").
        if self.patches.all_recorded() {
            for index in std::mem::take(&mut self.patches.from_scripts) {
                self.events[index] = None;
            }
        }
        Ok(())
    }

    fn first_millis(&self) -> Option<i64> {
        self.first.as_ref().map(|(millis, _)| *millis)
    }

    fn last_millis(&self) -> Option<i64> {
        self.last.as_ref().map(|(millis, _)| *millis)
    }

    /// `repeated`: an earlier file of the thread held the same line. Its
    /// settings and its token baseline still apply; it adds no event.
    fn record(&mut self, value: &Value, repeated: bool) {
        let timestamp = value
            .get("timestamp")
            .and_then(Value::as_str)
            .unwrap_or_default();
        self.track_bounds(timestamp);
        let Some(payload) = value.get("payload") else {
            return;
        };
        let payload_type = payload.get("type").and_then(Value::as_str);
        match value.get("type").and_then(Value::as_str) {
            Some("session_meta") => {
                if let Some(cwd) = non_empty_str(payload.get("cwd")) {
                    self.session_cwd = Some(cwd.to_string());
                    self.review.set_folder(timestamp, cwd);
                }
                if let Some(branch) = non_empty_str(payload.pointer("/git/branch")) {
                    self.review.git_branch = Some(branch.to_string());
                    self.first_branch.get_or_insert_with(|| branch.to_string());
                }
                let history_mode = payload.get("history_mode").and_then(Value::as_str);
                self.patches.paginated = history_mode == Some("paginated");
            }
            Some("turn_context") => {
                if let Some(model) = payload.get("model").and_then(Value::as_str) {
                    self.model = model.to_string();
                }
                if let Some(cwd) = non_empty_str(payload.get("cwd")) {
                    self.turn_cwd.get_or_insert_with(|| cwd.to_string());
                    self.review.set_folder(timestamp, cwd);
                }
            }
            Some("event_msg") if payload_type == Some("token_count") => {
                self.token_count(timestamp, payload);
            }
            Some("event_msg")
                if payload_type == Some("item_completed")
                    && payload.pointer("/item/type").and_then(Value::as_str)
                        == Some("CommandExecution") =>
            {
                // Even a repeated line says that this file has them.
                self.file_has_executions = true;
                if !repeated && !timestamp.is_empty() {
                    self.execution(timestamp, &payload["item"]);
                }
            }
            Some("event_msg")
                if payload_type == Some("item_completed")
                    && payload.pointer("/item/type").and_then(Value::as_str)
                        == Some("FileChange") =>
            {
                let item = &payload["item"];
                self.patch_record(timestamp, item.get("id"), item, repeated);
            }
            Some("event_msg") if payload_type == Some("patch_apply_end") => {
                self.patch_record(timestamp, payload.get("call_id"), payload, repeated);
            }
            // An event needs the time it happened at.
            _ if repeated || timestamp.is_empty() => {}
            Some("event_msg") => match payload_type {
                Some("task_started" | "turn_started") => {
                    self.flush_fallback_prompts();
                    self.open_scripts.clear();
                    self.turn = Turn {
                        started_at: Some(timestamp.to_string()),
                        ..Turn::default()
                    };
                }
                Some("user_message") => {
                    self.turn.user_messages += 1;
                    self.prompt_record(timestamp, self.turn.user_messages);
                }
                Some("item_completed")
                    if payload.pointer("/item/type").and_then(Value::as_str)
                        == Some("UserMessage") =>
                {
                    self.turn.completed_user_items += 1;
                    self.prompt_record(timestamp, self.turn.completed_user_items);
                }
                Some("task_complete" | "turn_complete") => {
                    self.end_turn(timestamp, payload, false);
                }
                Some("turn_aborted") => self.end_turn(timestamp, payload, true),
                _ => {}
            },
            Some("response_item") => match payload_type {
                Some("message") => {
                    let is_prompt = crate::session::codex::response_item_message_text(payload)
                        .is_some_and(|(role, text, title_candidate)| {
                            role == "user"
                                && title_candidate
                                && !crate::session::parser::is_system_content(&text)
                        });
                    if is_prompt {
                        self.turn.fallback_prompts.push(timestamp.to_string());
                    }
                    if let Some((role, text, _)) =
                        crate::session::codex::response_item_message_text(payload)
                    {
                        if role == "assistant" {
                            self.review.last_agent_message = Some(AgentMessage {
                                timestamp: timestamp.to_string(),
                                text,
                            });
                        }
                    }
                }
                Some("function_call" | "custom_tool_call") => self.tool_call(timestamp, payload),
                Some("function_call_output" | "custom_tool_call_output") => {
                    self.tool_output(timestamp, payload);
                }
                _ => {}
            },
            _ => {}
        }
    }

    fn track_bounds(&mut self, timestamp: &str) {
        let Some(millis) = chrono::DateTime::parse_from_rfc3339(timestamp)
            .ok()
            .map(|time| time.timestamp_millis())
        else {
            return;
        };
        if self.first.as_ref().is_none_or(|(first, _)| millis < *first) {
            self.first = Some((millis, timestamp.to_string()));
        }
        if self.last.as_ref().is_none_or(|(last, _)| millis >= *last) {
            self.last = Some((millis, timestamp.to_string()));
        }
    }

    fn push(&mut self, event: RawEvent) -> usize {
        self.events.push(Some(event));
        self.events.len() - 1
    }

    /// One of the two kinds of prompt record. `count` is how many of this
    /// kind the turn has now: a prompt that is recorded both ways is one
    /// event.
    fn prompt_record(&mut self, timestamp: &str, count: u32) {
        if count > self.turn.prompts {
            self.turn.prompts += 1;
            self.push(RawEvent::new(timestamp, RawKind::Prompt));
        }
    }

    fn flush_fallback_prompts(&mut self) {
        let fallback = std::mem::take(&mut self.turn.fallback_prompts);
        if self.turn.prompts == 0 {
            for timestamp in fallback {
                self.push(RawEvent::new(timestamp, RawKind::Prompt));
            }
        }
    }

    fn end_turn(&mut self, timestamp: &str, payload: &Value, aborted: bool) {
        self.flush_fallback_prompts();
        // Without a recorded duration: from the turn's start record to this
        // one.
        let duration_ms = payload
            .get("duration_ms")
            .and_then(Value::as_u64)
            .or_else(|| millis_between(self.turn.started_at.as_deref()?, timestamp));
        let cost = std::mem::take(&mut self.turn_usage).cost();
        self.push(RawEvent::new(
            timestamp,
            RawKind::TurnEnd {
                duration_ms,
                cost,
                aborted,
            },
        ));
        self.turn = Turn::default();
    }

    /// One `CommandExecution` item: a command that ran. See "Execution
    /// records" in the module documentation.
    fn execution(&mut self, timestamp: &str, item: &Value) {
        if matches!(
            item.get("source").and_then(Value::as_str),
            Some("user_shell" | "unified_exec_interaction")
        ) {
            return;
        }
        let id = non_empty_str(item.get("id"));
        if let Some(id) = id {
            if !self.seen_executions.insert(id.to_string()) {
                return;
            }
        }
        let text = match item.get("command") {
            Some(Value::Array(items)) => items
                .iter()
                .map(Value::as_str)
                .collect::<Option<Vec<&str>>>()
                .map(|argv| argv_text(&argv)),
            Some(Value::String(text)) => Some(text.clone()),
            _ => None,
        }
        .filter(|text| !looks_like_apply_patch(text));
        let output = ShellOutput::of_execution(item);
        let status = output.status();
        if let Some(id) = id {
            if let Some(code) = item.get("exit_code").and_then(Value::as_i64) {
                self.review.set_exit_code(id, code);
            }
            let outcome = text.as_deref().and_then(|text| output.outcome(text));
            self.review.set_run(id, outcome);
            // A path, or a `file://` URI.
            let folder = non_empty_str(item.get("cwd"))
                .map(|cwd| path_of_uri(cwd).unwrap_or_else(|| cwd.to_string()));
            let facts = output.facts(text.as_deref().unwrap_or_default());
            self.review
                .add_command(id, CommandFacts { folder, ..facts });
        }
        let duration_ms = item.get("duration").and_then(|duration| {
            let secs = duration.get("secs")?.as_u64()?;
            let nanos = duration.get("nanos")?.as_u64()?;
            secs.checked_mul(1000)?.checked_add(nanos / 1_000_000)
        });
        let event = RawEvent::new(
            timestamp,
            RawKind::Command {
                tool: "CommandExecution".to_string(),
                text,
                ended_at: None,
                duration_ms,
                status,
                recorded_as: Some(CommandRecord::Execution),
            },
        );
        self.push(match id {
            Some(id) => event.with_call_id(id),
            None => event,
        });
    }

    /// One record of a patch that Codex applied. See "Patch records" in the
    /// module documentation.
    fn patch_record(
        &mut self,
        timestamp: &str,
        id: Option<&Value>,
        record: &Value,
        repeated: bool,
    ) {
        let Some(changes) = record.get("changes").and_then(Value::as_object) else {
            self.patches.recorded_bare = true;
            return;
        };
        self.patches.recorded = true;
        let id = non_empty_str(id);
        if repeated
            || timestamp.is_empty()
            || id.is_some_and(|id| !self.seen_patches.insert(id.to_string()))
        {
            return;
        }
        let call = id.and_then(|id| self.patch_calls.remove(id));
        let call_id = match (&call, self.open_scripts.as_slice()) {
            (None, [script]) => Some(script.clone()),
            _ => id.map(str::to_string),
        };
        for index in call.unwrap_or_default() {
            self.events[index] = None;
        }
        let status = match record.get("status").and_then(Value::as_str) {
            Some("completed") => Some(ActivityStatus::Ok),
            Some("failed" | "declined") => Some(ActivityStatus::Error),
            _ => None,
        };
        let folder = self.session_cwd.clone().or_else(|| self.turn_cwd.clone());
        for (path, change) in changes {
            if let Some((edit, lines)) = recorded_change(folder.as_deref(), path, change, status) {
                self.push_edit(timestamp, call_id.as_deref(), edit, Some(&lines));
            }
        }
    }

    /// Adds an edit of one file, with the lines it adds and removes for the
    /// review card.
    fn push_edit(
        &mut self,
        timestamp: &str,
        call_id: Option<&str>,
        edit: RawKind,
        lines: Option<&EditedLines>,
    ) -> usize {
        let count = match (&edit, lines) {
            (RawKind::FileEdit { path, .. }, Some(lines)) => {
                Some(LineCount::new(call_id, path, lines))
            }
            _ => None,
        };
        let event = RawEvent::new(timestamp, edit);
        let index = self.push(match call_id {
            Some(id) => event.with_call_id(id),
            None => event,
        });
        self.line_counts.extend(count.map(|count| (index, count)));
        index
    }

    /// Adds the edits that the text of a patch gives.
    fn patch_text(&mut self, timestamp: &str, call_id: Option<&str>, patch: &str) -> Vec<usize> {
        patch_files(patch)
            .into_iter()
            .map(|(edit, lines)| self.push_edit(timestamp, call_id, edit, lines.as_ref()))
            .collect()
    }

    /// Token totals are cumulative per file. The difference to the file's
    /// previous total is counted, and an identical record (same time, model
    /// and totals) is counted once across the thread's files.
    fn token_count(&mut self, timestamp: &str, payload: &Value) {
        let cumulative = payload
            .pointer("/info/total_token_usage")
            .or_else(|| payload.get("total_token_usage"));
        let (usage, is_cumulative) = match cumulative {
            Some(total) => (CodexTokenUsage::from_value(total), true),
            None => (
                payload
                    .pointer("/info/last_token_usage")
                    .map(CodexTokenUsage::from_value)
                    .unwrap_or_default(),
                false,
            ),
        };
        if usage.is_zero() {
            return;
        }
        let counted = if is_cumulative {
            let delta = usage.delta_from(self.stream_total);
            self.stream_total = usage;
            delta
        } else {
            usage
        };
        let identity = (
            timestamp.to_string(),
            self.model.clone(),
            usage,
            is_cumulative,
        );
        if !self.seen_token_events.insert(identity) {
            return;
        }
        let model = self.model.clone();
        self.session_usage.add(&model, counted);
        self.turn_usage.add(&model, counted);
    }

    fn tool_call(&mut self, timestamp: &str, payload: &Value) {
        let call_id = non_empty_str(payload.get("call_id")).map(str::to_string);
        if let Some(id) = &call_id {
            if !self.seen_calls.insert(id.clone()) {
                return;
            }
        }
        let name = payload
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let body = payload.get("arguments").or_else(|| payload.get("input"));
        let event = |kind: RawKind| {
            let event = RawEvent::new(timestamp, kind);
            match &call_id {
                Some(id) => event.with_call_id(id.clone()),
                None => event,
            }
        };
        let open = match name {
            "exec" => {
                self.open_scripts.extend(call_id.clone());
                let calls = exec_script_calls(body.and_then(Value::as_str).unwrap_or_default());
                let alone = calls.len() == 1;
                let mut question = None;
                for call in calls {
                    match call {
                        ScriptCall::Command(text) => match ShellText::of(text) {
                            ShellText::Patch(patch) => {
                                let edits = self.patch_text(timestamp, call_id.as_deref(), &patch);
                                self.patches.from_scripts.extend(edits);
                            }
                            ShellText::Command(text) => {
                                let mut kind = command("exec_command", text);
                                if let RawKind::Command { recorded_as, .. } = &mut kind {
                                    *recorded_as = Some(CommandRecord::ScriptCallSite);
                                }
                                let index = self.push(event(kind));
                                self.file_script_commands.push(index);
                            }
                        },
                        ScriptCall::Patch(patch) => {
                            // A patch that is not a literal names no file.
                            let patch = patch.as_deref().unwrap_or_default();
                            let edits = self.patch_text(timestamp, call_id.as_deref(), patch);
                            self.patches.from_scripts.extend(edits);
                        }
                        ScriptCall::Question => {
                            let index = self.push(event(RawKind::Question { ended_at: None }));
                            question.get_or_insert(OpenCall::Question { index, alone });
                        }
                    }
                }
                question
            }
            "apply_patch" => {
                let arguments = json_arguments(body);
                let patch = arguments
                    .as_ref()
                    .and_then(|arguments| {
                        non_empty_str(arguments.get("input").or_else(|| arguments.get("patch")))
                    })
                    .or_else(|| body.and_then(Value::as_str))
                    .unwrap_or_default();
                let edits = self.patch_text(timestamp, call_id.as_deref(), patch);
                if let Some(id) = &call_id {
                    self.patch_calls.insert(id.clone(), edits.clone());
                }
                Some(OpenCall::Patch(edits))
            }
            "exec_command" | "shell" | "shell_command" | "container.exec" => {
                let arguments = json_arguments(body).unwrap_or(Value::Null);
                let argv: Option<Vec<&str>> = arguments
                    .get("command")
                    .and_then(Value::as_array)
                    .and_then(|items| items.iter().map(Value::as_str).collect());
                let text = match argv.as_deref() {
                    // The old way to patch: `["apply_patch", "<patch>"]`.
                    Some(["apply_patch" | "applypatch", patch]) => {
                        ShellText::Patch((*patch).to_string())
                    }
                    _ => ShellText::of(
                        non_empty_str(arguments.get("cmd"))
                            .or_else(|| non_empty_str(arguments.get("command")))
                            .map(str::to_string)
                            .or_else(|| argv.as_deref().map(argv_text)),
                    ),
                };
                match text {
                    ShellText::Patch(patch) => {
                        let edits = self.patch_text(timestamp, call_id.as_deref(), &patch);
                        if let Some(id) = &call_id {
                            self.patch_calls.insert(id.clone(), edits.clone());
                        }
                        Some(OpenCall::Patch(edits))
                    }
                    ShellText::Command(text) => {
                        let may_be_patch = text.is_none();
                        let index = self.push(event(command(name, text)));
                        if let Some(id) = &call_id {
                            let facts = CommandFacts {
                                folder: non_empty_str(arguments.get("workdir")).map(str::to_string),
                                ..CommandFacts::default()
                            };
                            self.review.add_command(id, facts);
                            self.call_commands.push((index, id.clone()));
                            if may_be_patch {
                                self.patch_calls.insert(id.clone(), vec![index]);
                            }
                        }
                        Some(OpenCall::Command(index))
                    }
                }
            }
            "request_user_input" => {
                let index = self.push(event(RawKind::Question { ended_at: None }));
                Some(OpenCall::Question { index, alone: true })
            }
            "write_stdin" => json_arguments(body)
                .and_then(|arguments| arguments.get("session_id")?.as_i64())
                .map(OpenCall::Stdin),
            _ if name.is_empty() || AGENT_TOOLS.contains(&name) => None,
            _ => {
                let arguments = json_arguments(body).unwrap_or(Value::Null);
                let target = TARGET_KEYS
                    .iter()
                    .find_map(|key| non_empty_str(arguments.get(*key)))
                    .map(str::to_string);
                let index = self.push(event(RawKind::ToolCall {
                    tool: name.to_string(),
                    target,
                    ended_at: None,
                    status: Some(ActivityStatus::Pending),
                }));
                Some(OpenCall::Tool(index))
            }
        };
        if let (Some(id), Some(open)) = (call_id, open) {
            self.open_calls.insert(id, open);
        }
    }

    fn tool_output(&mut self, timestamp: &str, payload: &Value) {
        let call_id = non_empty_str(payload.get("call_id"));
        self.open_scripts.retain(|id| Some(id.as_str()) != call_id);
        let Some(open) = call_id.and_then(|call_id| self.open_calls.remove(call_id)) else {
            return;
        };
        let output = ShellOutput::read(payload.get("output"));
        let result = output.status();
        match open {
            OpenCall::Command(index) => {
                let call_id = non_empty_str(payload.get("call_id")).unwrap_or_default();
                self.command_output(index, call_id, &output, timestamp);
                if let Some(session) = output.session {
                    let running = Running {
                        index,
                        call_id: call_id.to_string(),
                        output,
                    };
                    self.running.insert(session, running);
                }
            }
            OpenCall::Stdin(session) => {
                let Some(mut running) = self.running.remove(&session) else {
                    return;
                };
                running.output.go_on(output);
                let Running {
                    index,
                    call_id,
                    output,
                } = &running;
                self.command_output(*index, call_id, output, timestamp);
                if running.output.session.is_some() {
                    self.running.insert(session, running);
                }
            }
            // With a record, these events were taken back.
            OpenCall::Patch(indices) => {
                let not_applied = self.patches.all_recorded().then_some(ActivityStatus::Error);
                for index in indices {
                    if let Some(RawKind::FileEdit { status, .. }) = self.kind_mut(index) {
                        *status = result.or(not_applied);
                    }
                }
            }
            OpenCall::Question { index, alone: true } => {
                if let Some(RawKind::Question { ended_at }) = self.kind_mut(index) {
                    *ended_at = Some(timestamp.to_string());
                }
            }
            OpenCall::Tool(index) => {
                if let Some(RawKind::ToolCall {
                    ended_at, status, ..
                }) = self.kind_mut(index)
                {
                    *ended_at = Some(timestamp.to_string());
                    // Output that is not a shell result says nothing of a
                    // failure: the call came back.
                    *status = Some(result.unwrap_or(ActivityStatus::Ok));
                }
            }
            // Answered at a time the records do not give: no wait, and not
            // an open question either.
            OpenCall::Question {
                index,
                alone: false,
            } => self.events[index] = None,
        }
    }

    /// What is known of the command at `index`, now that `output` was read.
    fn command_output(&mut self, index: usize, call_id: &str, output: &ShellOutput, at: &str) {
        let Some(RawKind::Command {
            text,
            ended_at,
            status,
            ..
        }) = self.kind_mut(index)
        else {
            return;
        };
        // A command that goes on came back at its first output.
        if output.ended.is_some() || ended_at.is_none() {
            *ended_at = Some(at.to_string());
        }
        *status = output.status();
        let outcome = text.as_deref().and_then(|text| output.outcome(text));
        let facts = output.facts(text.as_deref().unwrap_or_default());
        self.review.set_run(call_id, outcome);
        self.review.add_command(call_id, facts);
        if let Some(code) = output.exit_code() {
            self.review.set_exit_code(call_id, code);
        }
    }

    fn kind_mut(&mut self, index: usize) -> Option<&mut RawKind> {
        self.events
            .get_mut(index)?
            .as_mut()
            .map(|event| &mut event.kind)
    }

    fn finish(mut self) -> RawActivity {
        self.flush_fallback_prompts();
        // A tool call whose command has an execution record that is an
        // event is that event. One without (still running, killed, from a
        // rollout without records, or whose record is left out) stays.
        for (index, id) in std::mem::take(&mut self.call_commands) {
            if self.seen_executions.contains(&id) {
                self.events[index] = None;
            }
        }
        // Of the edits that were made: the script of a patch that failed can
        // hold another patch of the same file.
        self.review.line_counts = std::mem::take(&mut self.line_counts)
            .into_iter()
            .filter(
                |(index, _)| match self.events[*index].as_ref().map(|e| &e.kind) {
                    Some(RawKind::FileEdit { status, .. }) => {
                        *status != Some(ActivityStatus::Error)
                    }
                    _ => false,
                },
            )
            .map(|(_, count)| count)
            .collect();
        let events: Vec<RawEvent> = self.events.into_iter().flatten().collect();
        let first_command = events
            .iter()
            .find(|event| matches!(event.kind, RawKind::Command { .. }));
        self.review.branches = first_command
            .and_then(|event| event.call_id.clone())
            .zip(self.first_branch)
            .into_iter()
            .collect();
        RawActivity {
            project_path: self.session_cwd.or(self.turn_cwd),
            started_at: self.first.map(|(_, timestamp)| timestamp),
            ended_at: self.last.map(|(_, timestamp)| timestamp),
            events,
            cost: self.session_usage.cost(),
            review: self.review,
        }
    }
}

fn non_empty_str(value: Option<&Value>) -> Option<&str> {
    value
        .and_then(Value::as_str)
        .filter(|text| !text.is_empty())
}

fn millis_between(start: &str, end: &str) -> Option<u64> {
    let start = chrono::DateTime::parse_from_rfc3339(start).ok()?;
    let end = chrono::DateTime::parse_from_rfc3339(end).ok()?;
    u64::try_from((end - start).num_milliseconds()).ok()
}

fn command(tool: &str, text: Option<String>) -> RawKind {
    RawKind::Command {
        tool: tool.to_string(),
        text,
        ended_at: None,
        duration_ms: None,
        status: None,
        recorded_as: None,
    }
}

/// What the text of a shell command is, for the timeline.
#[derive(Debug, PartialEq)]
enum ShellText {
    /// An `apply_patch` heredoc: the patch, for [`patch_files`].
    Patch(String),
    /// A command. `None` when the text is not known, or when it looks like
    /// an `apply_patch` call that is not a plain heredoc: patch content is
    /// never a command text.
    Command(Option<String>),
}

impl ShellText {
    fn of(text: Option<String>) -> Self {
        match text {
            Some(text) => match heredoc_patch(&text) {
                Some(patch) => ShellText::Patch(patch.to_string()),
                None if looks_like_apply_patch(&text) => ShellText::Command(None),
                None => ShellText::Command(Some(text)),
            },
            None => ShellText::Command(None),
        }
    }
}

/// Whether a command text may hold an `apply_patch` call or a patch.
fn looks_like_apply_patch(text: &str) -> bool {
    text.contains("apply_patch") || text.contains("applypatch") || text.contains("*** Begin Patch")
}

/// The patch of a command that is exactly one `apply_patch` heredoc:
///
/// ```text
/// apply_patch <<'EOF'
/// *** Begin Patch
/// ...
/// *** End Patch
/// EOF
/// ```
///
/// The delimiter may be quoted with `'` or `"`, or bare; `applypatch` is
/// accepted too. Anything before the call, after the closing delimiter
/// (other than white space), or `<<-` gives `None`.
fn heredoc_patch(text: &str) -> Option<&str> {
    let rest = text.trim_start();
    let rest = rest
        .strip_prefix("apply_patch")
        .or_else(|| rest.strip_prefix("applypatch"))?;
    let rest = rest.trim_start_matches([' ', '\t']).strip_prefix("<<")?;
    let rest = rest.trim_start_matches([' ', '\t']);
    let (delimiter, rest) = match rest.chars().next()? {
        quote @ ('\'' | '"') => {
            let inner = &rest[1..];
            let end = inner.find(quote)?;
            (&inner[..end], &inner[end + 1..])
        }
        _ => {
            let end = rest
                .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                .unwrap_or(rest.len());
            (&rest[..end], &rest[end..])
        }
    };
    if delimiter.is_empty()
        || !delimiter
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_')
    {
        return None;
    }
    let body = rest
        .trim_start_matches([' ', '\t'])
        .strip_prefix("\r\n")
        .or_else(|| rest.trim_start_matches([' ', '\t']).strip_prefix('\n'))?;
    // The body ends at the first line that is the delimiter.
    let mut offset = 0;
    for line in body.split_inclusive('\n') {
        if line.trim_end_matches(['\n', '\r']) == delimiter {
            let after = &body[offset + line.len()..];
            return after.trim().is_empty().then_some(&body[..offset]);
        }
        offset += line.len();
    }
    None
}

/// The arguments of a `function_call`: a JSON object, usually as a string.
fn json_arguments(body: Option<&Value>) -> Option<Value> {
    match body? {
        Value::String(text) => serde_json::from_str::<Value>(text)
            .ok()
            .filter(Value::is_object),
        object @ Value::Object(_) => Some(object.clone()),
        _ => None,
    }
}

/// The command of an argument vector: the script of `<shell> -lc <script>`,
/// otherwise the arguments joined by spaces.
fn argv_text(argv: &[&str]) -> String {
    match argv {
        [shell, "-lc" | "-c", script]
            if matches!(
                shell.rsplit('/').next(),
                Some("bash" | "zsh" | "sh" | "dash" | "fish")
            ) =>
        {
            (*script).to_string()
        }
        _ => argv.join(" "),
    }
}

// ── Patches ─────────────────────────────────────────────────────────

/// One `FileEdit` for each file header of an `apply_patch` patch, with the
/// lines it adds and removes. Content lines of a patch start with `+`, `-`,
/// a space or `@@`, so a line that starts with `*** Add File: ` is always a
/// header. The patch of a deleted file holds no lines: they are unknown.
fn patch_files(patch: &str) -> Vec<(RawKind, Option<EditedLines>)> {
    let mut edits: Vec<(RawKind, Option<EditedLines>)> = Vec::new();
    // Whether the last header was `Update File` and may still be moved.
    let mut can_move = false;
    for line in patch.lines() {
        let trimmed = line.trim_end();
        let header = [
            ("*** Add File: ", FileOp::Add),
            ("*** Update File: ", FileOp::Edit),
            ("*** Delete File: ", FileOp::Delete),
        ]
        .into_iter()
        .find_map(|(prefix, op)| Some((op, trimmed.strip_prefix(prefix)?.trim())));
        if let Some((op, path)) = header {
            can_move = op == FileOp::Edit && !path.is_empty();
            if !path.is_empty() {
                let lines = (op != FileOp::Delete).then(|| EditedLines::of(path));
                edits.push((file_edit(op, path.to_string(), None), lines));
            }
        } else if let Some(target) = trimmed.strip_prefix("*** Move to: ").map(str::trim) {
            if let (
                true,
                false,
                Some((
                    RawKind::FileEdit {
                        op,
                        path,
                        from_path,
                        ..
                    },
                    _,
                )),
            ) = (can_move, target.is_empty(), edits.last_mut())
            {
                *op = FileOp::Move;
                *from_path = Some(std::mem::replace(path, target.to_string()));
            }
            can_move = false;
        } else if let Some((_, Some(lines))) = edits.last_mut() {
            if !trimmed.starts_with("***") {
                count_line(lines, line);
            }
        }
    }
    edits
}

/// What a patch record says of the file at `path`, for a session in
/// `folder`.
fn recorded_change(
    folder: Option<&str>,
    path: &str,
    change: &Value,
    applied: Option<ActivityStatus>,
) -> Option<(RawKind, EditedLines)> {
    let text = |key: &str| change.get(key).and_then(Value::as_str).unwrap_or_default();
    let in_folder = |path: &str| {
        folder
            .and_then(|folder| path.strip_prefix(folder.trim_end_matches('/')))
            .and_then(|path| path.strip_prefix('/'))
            .unwrap_or(path)
            .to_string()
    };
    let mut lines = EditedLines::of(path);
    let mut edit = match change.get("type").and_then(Value::as_str)? {
        "add" => {
            text("content").lines().for_each(|line| lines.add(line));
            file_edit(FileOp::Add, in_folder(path), None)
        }
        "delete" => {
            text("content").lines().for_each(|line| lines.remove(line));
            file_edit(FileOp::Delete, in_folder(path), None)
        }
        "update" => {
            // Only hunks, without the two lines that name the files.
            for line in text("unified_diff").lines() {
                count_line(&mut lines, line);
            }
            match non_empty_str(change.get("move_path")) {
                Some(target) => file_edit(FileOp::Move, in_folder(target), Some(in_folder(path))),
                None => file_edit(FileOp::Edit, in_folder(path), None),
            }
        }
        _ => return None,
    };
    if let RawKind::FileEdit { status, .. } = &mut edit {
        *status = applied;
    }
    Some((edit, lines))
}

fn file_edit(op: FileOp, path: String, from_path: Option<String>) -> RawKind {
    RawKind::FileEdit {
        tool: "apply_patch".to_string(),
        op,
        path,
        from_path,
        status: None,
    }
}

/// Counts a line of a diff when it adds or removes one.
fn count_line(lines: &mut EditedLines, line: &str) {
    if let Some(added) = line.strip_prefix('+') {
        lines.add(added);
    } else if let Some(removed) = line.strip_prefix('-') {
        lines.remove(removed);
    }
}

// ── Code-mode scripts ───────────────────────────────────────────────

/// One `tools.<name>(...)` call site of an `exec` script.
#[derive(Debug, Clone, PartialEq)]
enum ScriptCall {
    /// `tools.exec_command({...})`. The text is `cmd` when it is one plain
    /// string literal.
    Command(Option<String>),
    /// `tools.apply_patch(...)`. The patch when the argument is one plain
    /// string literal.
    Patch(Option<String>),
    /// `tools.request_user_input(...)`.
    Question,
}

/// The tool calls of a code-mode script, in source order.
///
/// The script is read as tokens and never run, so this is a list of call
/// sites: a call in a loop is one entry, and so is a call in a branch that
/// did not run. Only the form `tools.<name>(` is seen; a call through
/// another name (`const t = tools`, `tools["exec_command"]`) is missed.
///
/// A text is given only for a plain string literal, with its escapes
/// decoded. A variable, a template with `${}`, a concatenation, or an
/// object with a spread or a computed key gives `None`. If the script
/// cannot be read to its end (an unclosed string, template or comment),
/// every call site found is kept without its text.
///
/// Whether a `/` in code starts a regular expression (`if (a) /x/.test(b)`)
/// or is a division (`(a) / b`) cannot be told from the tokens before it
/// without parsing (`o.in / 2` against `x in /re/`), and the two readings
/// can put the same characters inside or outside a string. So every `/`
/// that is not a comment start is read both ways, except where only one
/// reading is possible:
///
/// - a regular expression must end on its line: with no other `/` later on
///   the line, it is a division;
/// - a division needs an operand before it: at the start of the script or
///   of a `${}`, and after one of `( [ { , ; : ? = ! ~ & | ^ * % < >`, it
///   starts a regular expression. An operand ends with a name, a literal,
///   `)`, `]`, `}`, `++` or `--`, never with one of these.
///
/// Every combination of readings is followed to the end of the script, up
/// to [`MAX_SCRIPT_READINGS`] of them. The true reading is one of them, so:
///
/// - when they find the same calls (same place, kind, text and patch),
///   those are the calls;
/// - when they disagree, only a `tools.exec_command` call that every
///   reading finds at the same place is kept, without its text. A question
///   or a patch is dropped: it would add a wait or file edits on a reading
///   that may be wrong;
/// - when there are more readings than that, the true one may not be among
///   those followed, so the script gives no call at all.
///
/// A wrong text is never given, and nothing that only some readings find is
/// given; at worst a call is missed.
///
/// The script is run by Codex as an ES module (`code-mode-runtime`
/// `evaluate_main_module`, Codex 0.171), so `<!--` and `-->` are not
/// comments: they are read as operators, as V8 reads them.
fn exec_script_calls(script: &str) -> Vec<ScriptCall> {
    exec_script_sites(script)
        .into_iter()
        .map(|site| site.call)
        .collect()
}

/// [`exec_script_calls`] with where each call starts.
fn exec_script_sites(script: &str) -> Vec<ScriptSite> {
    let chars: Vec<char> = script.chars().collect();
    let mut readings: Vec<Vec<ScriptSite>> = Vec::new();
    // Decisions for the ambiguous `/` met so far: true is a regex.
    let mut pending: Vec<Vec<bool>> = vec![Vec::new()];
    while let Some(decisions) = pending.pop() {
        if readings.len() + pending.len() >= MAX_SCRIPT_READINGS {
            // Too many readings: the true one may not be among those
            // followed, and a call that all of these find may be in a
            // string of the true one.
            return Vec::new();
        }
        let lexer = Lexer::read(&chars, &decisions);
        if lexer.undecided {
            let mut regex = decisions.clone();
            regex.push(true);
            let mut division = decisions;
            division.push(false);
            pending.push(division);
            pending.push(regex);
            continue;
        }
        readings.push(script_calls_of(&lexer));
    }
    let Some(first) = readings.first() else {
        return Vec::new();
    };
    if readings.iter().all(|reading| reading == first) {
        return first.clone();
    }
    let is_command = |site: &ScriptSite| matches!(site.call, ScriptCall::Command(_));
    first
        .iter()
        .filter(|site| {
            is_command(site)
                && readings.iter().all(|reading| {
                    reading
                        .iter()
                        .any(|other| other.at == site.at && is_command(other))
                })
        })
        .map(|site| ScriptSite {
            at: site.at,
            call: ScriptCall::Command(None),
        })
        .collect()
}

/// At most this many complete readings of one script; see
/// [`exec_script_calls`].
const MAX_SCRIPT_READINGS: usize = 32;

/// A call found by one reading, and where its `tools` starts (in chars).
#[derive(Debug, Clone, PartialEq)]
struct ScriptSite {
    at: usize,
    call: ScriptCall,
}

/// The calls of one complete reading of a script.
fn script_calls_of(lexer: &Lexer) -> Vec<ScriptSite> {
    let tokens = &lexer.tokens;
    let mut calls = Vec::new();
    for (index, window) in tokens.windows(4).enumerate() {
        let [Token::Ident(object), Token::Punct('.'), Token::Ident(name), Token::Punct('(')] =
            window
        else {
            continue;
        };
        // `x.tools.exec_command(` is some other object.
        if object != "tools" || (index > 0 && tokens[index - 1] == Token::Punct('.')) {
            continue;
        }
        let arguments = index + 4;
        let call = match name.as_str() {
            "exec_command" => ScriptCall::Command(literal_cmd(tokens, arguments)),
            "apply_patch" => ScriptCall::Patch(literal_argument(tokens, arguments)),
            "request_user_input" => ScriptCall::Question,
            _ => continue,
        };
        calls.push(ScriptSite {
            at: lexer.starts[index],
            call,
        });
    }
    if lexer.failed {
        // Not read to its end: no text.
        for site in &mut calls {
            if let ScriptCall::Command(text) | ScriptCall::Patch(text) = &mut site.call {
                *text = None;
            }
        }
    }
    calls
}

/// The first argument when it is one string literal: `("...")` or
/// `("...", more)`.
fn literal_argument(tokens: &[Token], start: usize) -> Option<String> {
    match (tokens.get(start)?, tokens.get(start + 1)?) {
        (Token::Str(text), Token::Punct(')' | ',')) => Some(text.clone()),
        _ => None,
    }
}

/// `cmd` of the object literal at `start`, when the argument is an object
/// literal whose `cmd` is one string literal and nothing in the object can
/// replace it.
fn literal_cmd(tokens: &[Token], start: usize) -> Option<String> {
    if tokens.get(start)? != &Token::Punct('{') {
        return None;
    }
    let mut index = start + 1;
    let mut cmd = None;
    loop {
        match tokens.get(index)? {
            Token::Punct('}') => break,
            Token::Punct(',') => index += 1,
            Token::Ident(key) | Token::Str(key) => match tokens.get(index + 1)? {
                Token::Punct(':') => {
                    let end = value_end(tokens, index + 2)?;
                    if key == "cmd" {
                        cmd = match &tokens[index + 2..end] {
                            [Token::Str(text)] => Some(text.clone()),
                            _ => None,
                        };
                    }
                    index = end;
                }
                // Shorthand: `{cmd}` is a variable.
                Token::Punct(',' | '}') => {
                    if key == "cmd" {
                        cmd = None;
                    }
                    index += 1;
                }
                // A method or an accessor.
                _ => return None,
            },
            // A spread or a computed key can set `cmd`.
            _ => return None,
        }
    }
    // The object must be the whole argument.
    match tokens.get(index + 1)? {
        Token::Punct(')' | ',') => cmd,
        _ => None,
    }
}

/// Index of the `,` or `}` that ends the property value starting at
/// `start`.
fn value_end(tokens: &[Token], start: usize) -> Option<usize> {
    let mut depth = 0usize;
    for (index, token) in tokens.iter().enumerate().skip(start) {
        match token {
            Token::Punct('(' | '[' | '{') | Token::TemplateOpen => depth += 1,
            Token::Punct(',' | '}') if depth == 0 => return Some(index),
            Token::Punct(')' | ']' | '}') | Token::TemplateClose => {
                depth = depth.checked_sub(1)?;
            }
            _ => {}
        }
    }
    None
}

#[derive(Debug, Clone, PartialEq)]
enum Token {
    Ident(String),
    /// A string literal, or a template without `${}`, decoded.
    Str(String),
    Punct(char),
    /// A template with `${}`: the tokens of its expressions follow, up to
    /// [`Token::TemplateClose`].
    TemplateOpen,
    TemplateClose,
    /// A number, a regular expression, or a string that cannot be decoded.
    Other,
}

/// Enough of a JavaScript lexer to tell code from strings, templates,
/// comments and regular expressions.
struct Lexer<'a> {
    chars: &'a [char],
    pos: usize,
    tokens: Vec<Token>,
    /// Where each token starts, in chars.
    starts: Vec<usize>,
    /// The input ended inside a string, a template or a comment.
    failed: bool,
    /// How to read the ambiguous `/` met, in order: true is a regex.
    decisions: &'a [bool],
    /// Ambiguous `/` met so far.
    met: usize,
    /// The reading stopped at an ambiguous `/` it had no decision for.
    undecided: bool,
}

/// After one of these a `/` starts a regular expression: none of them can
/// end an operand, so a division is not possible. See
/// [`exec_script_calls`].
const NOT_OPERAND_END: &[char] = &[
    '(', '[', '{', ',', ';', ':', '?', '=', '!', '~', '&', '|', '^', '*', '%', '<', '>',
];

fn is_ident_start(c: char) -> bool {
    c == '_' || c == '$' || c.is_alphabetic()
}

fn is_ident_part(c: char) -> bool {
    c == '_' || c == '$' || c.is_alphanumeric()
}

impl<'a> Lexer<'a> {
    /// One reading of `chars`. See [`Lexer::decisions`].
    fn read(chars: &'a [char], decisions: &'a [bool]) -> Self {
        let mut lexer = Lexer {
            chars,
            pos: 0,
            tokens: Vec::new(),
            starts: Vec::new(),
            failed: false,
            decisions,
            met: 0,
            undecided: false,
        };
        // A module may start with a `#!` line.
        if chars.starts_with(&['#', '!']) {
            while lexer.peek(0).is_some_and(|c| c != '\n') {
                lexer.pos += 1;
            }
        }
        lexer.code(false);
        lexer
    }

    fn peek(&self, ahead: usize) -> Option<char> {
        self.chars.get(self.pos + ahead).copied()
    }

    fn push(&mut self, token: Token, start: usize) {
        self.tokens.push(token);
        self.starts.push(start);
    }

    /// Reads code. Inside `${ }` of a template, returns after the `}` that
    /// closes it.
    fn code(&mut self, in_template: bool) {
        let mut braces = 0usize;
        // Tokens before this one belong to the code around a template
        // expression: a `/` first in the expression starts a regex.
        let start = self.tokens.len();
        while let Some(c) = self.peek(0) {
            if self.undecided {
                return;
            }
            match c {
                _ if c.is_whitespace() => self.pos += 1,
                '/' if self.peek(1) == Some('/') => {
                    while self.peek(0).is_some_and(|c| c != '\n') {
                        self.pos += 1;
                    }
                }
                '/' if self.peek(1) == Some('*') => {
                    self.pos += 2;
                    loop {
                        match (self.peek(0), self.peek(1)) {
                            (Some('*'), Some('/')) => {
                                self.pos += 2;
                                break;
                            }
                            (Some(_), _) => self.pos += 1,
                            (None, _) => {
                                self.failed = true;
                                break;
                            }
                        }
                    }
                }
                '/' if self.slash_is_regex(start) => self.regex(),
                '"' | '\'' => self.string(c),
                '`' => self.template(),
                '}' if in_template && braces == 0 => {
                    self.pos += 1;
                    return;
                }
                _ if is_ident_start(c) => {
                    let start = self.pos;
                    while self.peek(0).is_some_and(is_ident_part) {
                        self.pos += 1;
                    }
                    let word = self.chars[start..self.pos].iter().collect();
                    self.push(Token::Ident(word), start);
                }
                _ if c.is_ascii_digit() => {
                    let start = self.pos;
                    while self.peek(0).is_some_and(|c| is_ident_part(c) || c == '.') {
                        self.pos += 1;
                    }
                    self.push(Token::Other, start);
                }
                _ => {
                    match c {
                        '{' => braces += 1,
                        '}' => braces = braces.saturating_sub(1),
                        _ => {}
                    }
                    self.push(Token::Punct(c), self.pos);
                    self.pos += 1;
                }
            }
        }
        if in_template {
            self.failed = true;
        }
    }

    /// Whether the `/` here is read as the start of a regular expression:
    /// never when the line has no closing `/`; always at the start of the
    /// code (`start`: the first token of this code) or after a token that
    /// cannot end an operand; otherwise the next decision, and with none
    /// left the reading stops (`undecided`). See [`exec_script_calls`].
    fn slash_is_regex(&mut self, start: usize) -> bool {
        if self.regex_end().is_none() {
            return false;
        }
        let regex_only = self.tokens.len() == start
            || matches!(self.tokens.last(), Some(Token::Punct(c)) if NOT_OPERAND_END.contains(c));
        if regex_only {
            return true;
        }
        let decision = self.decisions.get(self.met).copied();
        self.met += 1;
        match decision {
            Some(regex) => regex,
            None => {
                self.undecided = true;
                self.pos = self.chars.len();
                false
            }
        }
    }

    /// Reads the regular expression literal at the `/` here.
    fn regex(&mut self) {
        if self.undecided {
            return;
        }
        if let Some(end) = self.regex_end() {
            self.push(Token::Other, self.pos);
            self.pos = end;
        }
    }

    /// Where the regular expression literal that starts at the `/` here
    /// ends (after its flags), or `None` when the line has no closing `/`.
    fn regex_end(&self) -> Option<usize> {
        let mut pos = self.pos + 1;
        let mut in_class = false;
        loop {
            match self.chars.get(pos).copied() {
                None | Some('\n') => return None,
                Some('\\') => pos += 2,
                Some('[') => {
                    in_class = true;
                    pos += 1;
                }
                Some(']') => {
                    in_class = false;
                    pos += 1;
                }
                Some('/') if !in_class => break,
                Some(_) => pos += 1,
            }
        }
        pos += 1;
        while self.chars.get(pos).copied().is_some_and(is_ident_part) {
            pos += 1;
        }
        Some(pos)
    }

    /// Reads a `'...'` or `"..."` literal.
    fn string(&mut self, quote: char) {
        let start = self.pos;
        self.pos += 1;
        let mut text = Some(String::new());
        loop {
            match self.peek(0) {
                None | Some('\n') => {
                    self.failed = true;
                    self.push(Token::Other, start);
                    return;
                }
                Some(c) if c == quote => {
                    self.pos += 1;
                    break;
                }
                Some('\\') => self.escape(&mut text),
                Some(c) => {
                    self.pos += 1;
                    if let Some(text) = &mut text {
                        text.push(c);
                    }
                }
            }
        }
        self.push(text.map_or(Token::Other, Token::Str), start);
    }

    /// Reads a template literal. Without `${}` it is a string; with, its
    /// expressions are read as code between two template tokens.
    fn template(&mut self) {
        let start = self.pos;
        self.pos += 1;
        let mut text = Some(String::new());
        let mut has_expressions = false;
        loop {
            match self.peek(0) {
                None => {
                    self.failed = true;
                    break;
                }
                Some('`') => {
                    self.pos += 1;
                    break;
                }
                Some('\\') => self.escape(&mut text),
                Some('$') if self.peek(1) == Some('{') => {
                    if !has_expressions {
                        has_expressions = true;
                        self.push(Token::TemplateOpen, start);
                    }
                    self.pos += 2;
                    self.code(true);
                }
                Some(c) => {
                    self.pos += 1;
                    if let Some(text) = &mut text {
                        text.push(c);
                    }
                }
            }
        }
        if has_expressions {
            self.push(Token::TemplateClose, self.pos);
        } else if self.failed {
            self.push(Token::Other, start);
        } else {
            self.push(text.map_or(Token::Other, Token::Str), start);
        }
    }

    /// Reads one escape sequence, at the backslash. An escape that cannot
    /// be decoded sets `text` to `None`: the literal then has no value.
    fn escape(&mut self, text: &mut Option<String>) {
        self.pos += 1;
        let Some(c) = self.peek(0) else {
            return;
        };
        self.pos += 1;
        let decoded = match c {
            'n' => Some('\n'),
            't' => Some('\t'),
            'r' => Some('\r'),
            'b' => Some('\u{8}'),
            'f' => Some('\u{c}'),
            'v' => Some('\u{b}'),
            '0' if !self.peek(0).is_some_and(|c| c.is_ascii_digit()) => Some('\0'),
            // Octal escapes are not decoded.
            '0'..='9' => None,
            'x' => self.hex(2).and_then(char::from_u32),
            'u' => self.unicode_escape(),
            // A line continuation adds nothing.
            '\n' => return,
            '\r' => {
                if self.peek(0) == Some('\n') {
                    self.pos += 1;
                }
                return;
            }
            other => Some(other),
        };
        match (decoded, text.as_mut()) {
            (Some(c), Some(text)) => text.push(c),
            _ => *text = None,
        }
    }

    fn hex(&mut self, digits: usize) -> Option<u32> {
        let mut value = 0u32;
        for _ in 0..digits {
            value = value * 16 + self.peek(0)?.to_digit(16)?;
            self.pos += 1;
        }
        Some(value)
    }

    /// `\uXXXX` (with a surrogate pair as two escapes) or `\u{X...}`, after
    /// the `u`.
    fn unicode_escape(&mut self) -> Option<char> {
        if self.peek(0) == Some('{') {
            self.pos += 1;
            let mut value = 0u32;
            let mut digits = 0;
            while let Some(digit) = self.peek(0).and_then(|c| c.to_digit(16)) {
                value = value.checked_mul(16)?.checked_add(digit)?;
                digits += 1;
                self.pos += 1;
            }
            if digits == 0 || self.peek(0) != Some('}') {
                return None;
            }
            self.pos += 1;
            return char::from_u32(value);
        }
        let high = self.hex(4)?;
        if !(0xD800..0xDC00).contains(&high) {
            return char::from_u32(high);
        }
        if self.peek(0) != Some('\\') || self.peek(1) != Some('u') {
            return None;
        }
        self.pos += 2;
        let low = self.hex(4)?;
        if !(0xDC00..0xE000).contains(&low) {
            return None;
        }
        char::from_u32(0x10000 + ((high - 0xD800) << 10) + (low - 0xDC00))
    }
}

// ── Subagent threads ────────────────────────────────────────────────

/// The day in a rollout file name (`rollout-YYYY-MM-DD...`).
fn rollout_day(path: &Path) -> Option<chrono::NaiveDate> {
    let name = file_name(path)?;
    chrono::NaiveDate::parse_from_str(name.get(8..18)?, "%Y-%m-%d").ok()
}

/// The first and last day of the thread: the days in its file names and
/// the (UTC) days of its first and last record. `None` when none is known.
fn thread_days(
    own: &[PathBuf],
    first_millis: Option<i64>,
    last_millis: Option<i64>,
) -> Option<(chrono::NaiveDate, chrono::NaiveDate)> {
    let record_day = |millis: Option<i64>| {
        chrono::DateTime::from_timestamp_millis(millis?).map(|time| time.date_naive())
    };
    let days: Vec<chrono::NaiveDate> = own
        .iter()
        .filter_map(|path| rollout_day(path))
        .chain(record_day(first_millis))
        .chain(record_day(last_millis))
        .collect();
    Some((*days.iter().min()?, *days.iter().max()?))
}

/// One `Subagent` event for each thread that `thread_id` spawned.
///
/// The parent is named only in the first line of the child's rollout file,
/// so the first line of the other rollout files is read. Only files named
/// for a day from the day before the parent's first day to the day after
/// its last (`days`, see [`thread_days`]) are read: a child is created
/// while its parent is running, and the extra day on each side covers the
/// difference between the local time of file names and the UTC time of
/// records. A file name without a day is read. Nothing is written and
/// nothing after the first line is read, so the event has no end, no status
/// and no description.
fn child_thread_events(
    others: &[PathBuf],
    thread_id: &str,
    days: Option<(chrono::NaiveDate, chrono::NaiveDate)>,
) -> Vec<RawEvent> {
    let window = days.map(|(first, last)| {
        (
            first.pred_opt().unwrap_or(first),
            last.succ_opt().unwrap_or(last),
        )
    });
    // Child id, timestamp, role.
    let mut children: Vec<(String, String, Option<String>)> = Vec::new();
    for path in others {
        if let (Some((from, to)), Some(day)) = (window, rollout_day(path)) {
            if day < from || day > to {
                continue;
            }
        }
        let Some((id, timestamp, role)) = child_header(path, thread_id) else {
            continue;
        };
        match children.iter_mut().find(|(known, _, _)| *known == id) {
            // A child with several files: its earliest header.
            Some(known) => {
                if timestamp < known.1 {
                    known.1 = timestamp;
                }
            }
            None => children.push((id, timestamp, role)),
        }
    }
    children.sort();
    children.sort_by(|left, right| left.1.cmp(&right.1));
    children
        .into_iter()
        .map(|(id, timestamp, role)| {
            RawEvent::new(
                timestamp,
                RawKind::Subagent {
                    agent_type: role,
                    description: None,
                    ended_at: None,
                    duration_ms: None,
                    status: None,
                    child_session_key: Some(SessionIdentity::new(SessionProvider::Codex, id).key()),
                },
            )
        })
        .collect()
}

/// Id, timestamp and role of the thread in `path`, when its `session_meta`
/// says that `parent_id` spawned it.
fn child_header(path: &Path, parent_id: &str) -> Option<(String, String, Option<String>)> {
    let mut line = Vec::new();
    BufReader::new(rollout_file::open_regular(path).ok()?)
        .take(CHILD_HEADER_MAX_BYTES)
        .read_until(b'\n', &mut line)
        .ok()?;
    // Most files are not children: skip the JSON parse for them.
    let needle = parent_id.as_bytes();
    if !line.windows(needle.len()).any(|window| window == needle) {
        return None;
    }
    let value = serde_json::from_slice::<Value>(&line).ok()?;
    if value.get("type").and_then(Value::as_str) != Some("session_meta") {
        return None;
    }
    let payload = value.get("payload")?;
    let spawn = payload.pointer("/source/subagent/thread_spawn")?;
    if spawn.get("parent_thread_id").and_then(Value::as_str) != Some(parent_id) {
        return None;
    }
    let id = non_empty_str(payload.get("id")).filter(|id| *id != parent_id)?;
    let timestamp = non_empty_str(value.get("timestamp"))
        .or_else(|| non_empty_str(payload.get("timestamp")))?;
    let role = non_empty_str(spawn.get("agent_role")).map(str::to_string);
    Some((id.to_string(), timestamp.to_string(), role))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::activity::test_support::{
        assert_matches_golden, corpus_activity, GOLDEN_CODEX,
    };
    use crate::session::activity::{
        assemble, ActivityDetail, ActivityEvent, CommandRecord, SessionActivity, WaitReason,
    };
    use serde_json::json;

    const THREAD: &str = "00000000-0000-7000-8000-00000000aaaa";
    const CHILD: &str = "00000000-0000-7000-8000-00000000bbbb";

    // ── The corpus record (real) ────────────────────────────────────

    fn corpus_expectations() -> Value {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/corpus/codex/manifest.json");
        let manifest: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        manifest["samples"][0].clone()
    }

    fn kind_name(event: &ActivityEvent) -> &'static str {
        match event.detail {
            ActivityDetail::Prompt => "prompt",
            ActivityDetail::FileEdit { .. } => "fileEdit",
            ActivityDetail::Command { .. } => "command",
            ActivityDetail::Subagent { .. } => "subagent",
            ActivityDetail::ToolCall { .. } => "toolCall",
            ActivityDetail::Wait { .. } => "wait",
            ActivityDetail::TurnEnd { .. } => "turnEnd",
        }
    }

    fn count(activity: &SessionActivity, kind: &str) -> u64 {
        activity
            .events
            .iter()
            .filter(|event| kind_name(event) == kind)
            .count() as u64
    }

    fn command_texts(activity: &SessionActivity) -> Vec<String> {
        activity
            .events
            .iter()
            .filter_map(|event| match &event.detail {
                ActivityDetail::Command { command, .. } => {
                    Some(command.clone().unwrap_or_else(|| "<none>".to_string()))
                }
                _ => None,
            })
            .collect()
    }

    /// The expectations come from the manifest, which was filled by counting
    /// in the record with jq and grep.
    #[test]
    fn corpus_record_gives_the_expected_timeline() {
        let sample = corpus_expectations();
        let expected = &sample["activity"];
        assert!(expected.is_object(), "the manifest needs `activity`");
        let scripts = &sample["toolsInsideExecScripts"];
        let activity = corpus_activity(SessionProvider::Codex);

        assert_eq!(activity.schema, 1);
        assert_eq!(activity.provider, SessionProvider::Codex);
        assert_eq!(activity.session_id, sample["sessionId"].as_str().unwrap());
        assert_eq!(activity.project_path.as_deref(), sample["cwd"].as_str());

        // Commands: the rollout has execution records, so one command per
        // record, at the record's time, and none from the script call sites.
        let commands = expected["commands"].as_u64().unwrap();
        assert_eq!(
            commands,
            expected["commandExecutionRecords"].as_u64().unwrap()
        );
        assert!(scripts["write_stdin"].as_u64().unwrap() > 0);
        assert_eq!(count(&activity, "command"), commands);
        assert_eq!(u64::from(activity.summary.commands), commands);
        let mut command_times: Vec<Value> = Vec::new();
        for event in &activity.events {
            if let ActivityDetail::Command {
                tool,
                command,
                truncated,
                duration_ms,
                status,
                recorded_as,
            } = &event.detail
            {
                assert_eq!(tool, "CommandExecution");
                assert_eq!(*recorded_as, Some(CommandRecord::Execution));
                // The sanitized item keeps only its `type`: no text, no
                // result, no id.
                assert_eq!(expected["commandExecutionItemFields"], json!(["type"]));
                assert_eq!((command, truncated), (&None, &false));
                assert_eq!((*duration_ms, *status), (None, None));
                assert_eq!(event.call_id, None);
                command_times.push(json!(event.timestamp));
            }
        }
        assert_eq!(
            Value::Array(command_times),
            expected["commandExecutionTimestamps"]
        );
        // The script texts are in the manifest, and none is printed.
        let printed = serde_json::to_string(&activity).unwrap();
        for text in expected["commandTexts"].as_array().unwrap() {
            assert!(!printed.contains(text.as_str().unwrap()), "{text}");
        }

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
                    assert_eq!(tool, "apply_patch");
                    assert_eq!((from_path, status), (&None, &None));
                    Some(json!({"op": op, "path": path}))
                }
                _ => None,
            })
            .collect();
        assert_eq!(&Value::Array(edits), &expected["fileEdits"]);
        assert_eq!(
            scripts["apply_patch"].as_u64().unwrap(),
            expected["fileEdits"].as_array().unwrap().len() as u64
        );
        assert_eq!(activity.summary.file_edits, 1);
        assert_eq!(activity.summary.files_changed, ["src/file-1.md"]);

        // Prompts, turn ends, subagents, waits.
        let prompts: Vec<Value> = activity
            .events
            .iter()
            .filter(|event| kind_name(event) == "prompt")
            .map(|event| json!(event.timestamp))
            .collect();
        assert_eq!(&Value::Array(prompts), &expected["promptTimestamps"]);
        assert_eq!(count(&activity, "prompt"), expected["prompts"]);
        assert_eq!(activity.summary.turns, 1);
        assert_eq!(count(&activity, "turnEnd"), expected["turnEnds"]);
        assert_eq!(count(&activity, "subagent"), expected["subagents"]);
        assert_eq!(count(&activity, "wait"), expected["waits"]);
        assert_eq!(activity.summary.subagents, 0);
        assert_eq!(activity.summary.waits, 0);
        assert_eq!(activity.summary.wait_ms, 0);
        assert_eq!(activity.summary.active_ms, expected["turnDurationMs"]);
        assert_eq!(
            activity.summary.started_at.as_deref(),
            expected["startedAt"].as_str()
        );
        assert_eq!(
            activity.summary.ended_at.as_deref(),
            expected["endedAt"].as_str()
        );
        // The turn ended and nothing follows: waiting since the turn end.
        assert_eq!(
            activity.summary.waiting_since.as_deref(),
            expected["endedAt"].as_str()
        );

        // Order: time, and script order inside one record (the texts above).
        let first = activity.events.first().unwrap();
        let last = activity.events.last().unwrap();
        assert_eq!(kind_name(first), "prompt");
        assert_eq!(kind_name(last), "turnEnd");
        for (seq, pair) in activity.events.windows(2).enumerate() {
            assert_eq!(pair[0].seq as usize, seq);
            assert!(pair[0].timestamp <= pair[1].timestamp, "order at {seq}");
        }

        // Tokens: the last cumulative total. The model has no price.
        let tokens = &expected["tokens"];
        let cost = activity.summary.cost.clone().unwrap();
        assert_eq!(cost.input_tokens, tokens["inputTokens"]);
        assert_eq!(cost.cached_input_tokens, tokens["cachedInputTokens"]);
        assert_eq!(cost.output_tokens, tokens["outputTokens"]);
        assert_eq!(
            cost.reasoning_output_tokens,
            tokens["reasoningOutputTokens"]
        );
        assert_eq!(cost.total_tokens, tokens["totalTokens"]);
        assert_eq!(cost.cache_write_tokens, 0);
        assert_eq!(cost.model.as_deref(), expected["model"].as_str());
        assert_eq!(expected["modelHasPrice"], false);
        assert!(crate::session::cost::get_codex_pricing(cost.model.as_deref().unwrap()).is_none());
        assert_eq!((cost.cost, cost.cost_available), (None, false));
        match &last.detail {
            ActivityDetail::TurnEnd {
                duration_ms,
                cost: turn_cost,
                aborted,
            } => {
                assert!(!aborted);
                assert_eq!(duration_ms.unwrap(), expected["turnDurationMs"]);
                // One turn: its usage is the session's.
                assert_eq!(turn_cost.as_ref(), Some(&cost));
            }
            other => panic!("{other:?}"),
        }

        assert_matches_golden(GOLDEN_CODEX, &activity);
    }

    // ── Synthetic records ───────────────────────────────────────────
    //
    // Everything below is made up for the test. None of it is a recorded
    // session, and none of it belongs under `tests/corpus/`.

    fn at(seconds: u32) -> String {
        format!("2026-03-01T10:{:02}:{:02}.000Z", seconds / 60, seconds % 60)
    }

    fn line(seconds: u32, kind: &str, payload: Value) -> String {
        json!({"timestamp": at(seconds), "type": kind, "payload": payload}).to_string()
    }

    fn meta(seconds: u32) -> String {
        line(
            seconds,
            "session_meta",
            json!({"id": THREAD, "cwd": "/synthetic/project", "source": "cli"}),
        )
    }

    fn event(seconds: u32, payload: Value) -> String {
        line(seconds, "event_msg", payload)
    }

    fn item(seconds: u32, payload: Value) -> String {
        line(seconds, "response_item", payload)
    }

    fn script_call(seconds: u32, call_id: &str, script: &str) -> String {
        item(
            seconds,
            json!({"type": "custom_tool_call", "name": "exec", "call_id": call_id, "input": script}),
        )
    }

    fn function_call(seconds: u32, name: &str, call_id: &str, arguments: Value) -> String {
        item(
            seconds,
            json!({"type": "function_call", "name": name, "call_id": call_id,
                "arguments": arguments.to_string()}),
        )
    }

    /// An output in the envelope Codex writes for shell tools.
    fn exit_output(seconds: u32, call_id: &str, exit_code: i64) -> String {
        item(
            seconds,
            json!({"type": "function_call_output", "call_id": call_id,
                "output": json!({"output": "", "metadata": {"exit_code": exit_code}}).to_string()}),
        )
    }

    fn tokens(seconds: u32, input: u64, cached: u64, output: u64) -> String {
        event(
            seconds,
            json!({"type": "token_count", "info": {"total_token_usage": {
                "input_tokens": input, "cached_input_tokens": cached,
                "output_tokens": output, "reasoning_output_tokens": 0,
                "total_tokens": input + output,
            }}}),
        )
    }

    /// A sessions root with one rollout file per entry of `files`.
    fn synthetic_root(files: &[(&str, &[String])]) -> tempfile::TempDir {
        let root = tempfile::tempdir().unwrap();
        for (name, lines) in files {
            let path = root.path().join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, lines.join("\n") + "\n").unwrap();
        }
        root
    }

    /// `YYYY/MM/DD/rollout-<day>T<time>-<thread>.jsonl`.
    fn rollout_name(day: &str, time: &str, thread: &str) -> String {
        let folder = day.replace('-', "/");
        format!("{folder}/rollout-{day}T{time}-{thread}.jsonl")
    }

    fn synthetic_raw(lines: &[String]) -> RawActivity {
        let root = synthetic_root(&[(&rollout_name("2026-03-01", "10-00-00", THREAD), lines)]);
        extract_under(root.path(), THREAD).unwrap()
    }

    fn synthetic_activity(lines: &[String]) -> SessionActivity {
        assemble(SessionProvider::Codex, THREAD, synthetic_raw(lines))
    }

    fn activity_under(root: &Path) -> SessionActivity {
        assemble(
            SessionProvider::Codex,
            THREAD,
            extract_under(root, THREAD).unwrap(),
        )
    }

    fn kinds(activity: &SessionActivity) -> Vec<&'static str> {
        activity.events.iter().map(kind_name).collect()
    }

    fn script_commands(script: &str) -> Vec<Option<String>> {
        exec_script_calls(script)
            .into_iter()
            .map(|call| match call {
                ScriptCall::Command(text) => text,
                other => panic!("{other:?}"),
            })
            .collect()
    }

    fn some(text: &str) -> Option<String> {
        Some(text.to_string())
    }

    #[test]
    fn synthetic_missing_thread_is_an_error() {
        let root = synthetic_root(&[(&rollout_name("2026-03-01", "10-00-00", CHILD), &[meta(0)])]);
        assert_eq!(
            extract_under(root.path(), THREAD).unwrap_err(),
            format!("Codex session {THREAD} not found")
        );
        assert!(extract_under(&root.path().join("missing"), THREAD).is_err());
        assert!(extract_under(root.path(), "").is_err());
    }

    #[test]
    fn synthetic_function_call_commands_have_json_arguments_and_a_result() {
        let activity = synthetic_activity(&[
            meta(0),
            function_call(
                1,
                "exec_command",
                "c1",
                json!({"cmd": "cargo test", "yield_time_ms": 1000}),
            ),
            exit_output(4, "c1", 0),
            function_call(
                5,
                "shell",
                "c2",
                json!({"command": ["bash", "-lc", "ls -la"]}),
            ),
            exit_output(6, "c2", 2),
            function_call(7, "shell", "c3", json!({"command": ["rg", "-n", "needle"]})),
            item(
                8,
                json!({"type": "function_call_output", "call_id": "c3", "output": "plain text"}),
            ),
            function_call(9, "shell_command", "c4", json!({"command": "pwd"})),
            item(
                10,
                json!({"type": "function_call", "name": "exec_command", "call_id": "c5",
                    "arguments": "not json"}),
            ),
            // Not an event: it feeds the command of `c5`.
            function_call(
                11,
                "write_stdin",
                "c6",
                json!({"session_id": 1, "chars": "y\n"}),
            ),
            // Another tool: a `toolCall`, still waiting for its output.
            function_call(12, "update_plan", "c7", json!({})),
            function_call(13, "mcp__docs__search", "c8", json!({"query": "needle"})),
            item(
                14,
                json!({"type": "function_call_output", "call_id": "c8", "output": "found"}),
            ),
        ]);
        assert_eq!(
            serde_json::to_value(&activity.events).unwrap(),
            json!([
                {"seq": 0, "timestamp": at(1), "kind": "command", "tool": "exec_command",
                    "command": "cargo test", "durationMs": 3000, "status": "ok", "callId": "c1"},
                {"seq": 1, "timestamp": at(5), "kind": "command", "tool": "shell",
                    "command": "ls -la", "durationMs": 1000, "status": "error", "callId": "c2"},
                // An output that is not the JSON envelope: a time, no status.
                {"seq": 2, "timestamp": at(7), "kind": "command", "tool": "shell",
                    "command": "rg -n needle", "durationMs": 1000, "callId": "c3"},
                // No output record: no duration and no status.
                {"seq": 3, "timestamp": at(9), "kind": "command", "tool": "shell_command",
                    "command": "pwd", "callId": "c4"},
                // Arguments that cannot be read: the call, without a text.
                {"seq": 4, "timestamp": at(10), "kind": "command", "tool": "exec_command",
                    "callId": "c5"},
                {"seq": 5, "timestamp": at(12), "kind": "toolCall", "tool": "update_plan",
                    "status": "pending", "callId": "c7"},
                {"seq": 6, "timestamp": at(13), "kind": "toolCall", "tool": "mcp__docs__search",
                    "target": "needle", "durationMs": 1000, "status": "ok", "callId": "c8"},
            ])
        );
        assert_eq!(activity.project_path.as_deref(), Some("/synthetic/project"));
    }

    #[test]
    fn synthetic_review_facts() {
        let patch = "*** Begin Patch\n\
            *** Update File: src/a.rs\n@@\n ctx\n-old\n+new\n+more\n\
            *** Update File: src/c.rs\n*** Move to: src/d.rs\n@@\n-x\n+*** Add File: not/a/header\n\
            *** Add File: docs/e.md\n+hello\n\
            *** End Patch";
        let raw = synthetic_raw(&[
            line(
                0,
                "session_meta",
                json!({"id": THREAD, "cwd": "/synthetic/project", "source": "cli",
                    "git": {"branch": "feature/x", "commit_hash": "abc"}}),
            ),
            item(
                1,
                json!({"type": "custom_tool_call", "name": "apply_patch", "call_id": "p1",
                    "input": patch}),
            ),
            function_call(2, "exec_command", "c1", json!({"cmd": "cargo test"})),
            exit_output(3, "c1", 101),
            item(
                4,
                json!({"type": "message", "role": "assistant",
                    "content": [{"type": "output_text", "text": "First."}]}),
            ),
            item(
                5,
                json!({"type": "message", "role": "assistant",
                    "content": [{"type": "output_text", "text": "All tests pass."}]}),
            ),
        ]);
        let facts = raw.review;
        assert_eq!(facts.git_branch.as_deref(), Some("feature/x"));
        // The branch of the start: the first command is on it.
        assert_eq!(
            facts.branches,
            [("c1".to_string(), "feature/x".to_string())]
        );
        assert_eq!(facts.folders, [(at(0), "/synthetic/project".to_string())]);
        let message = facts.last_agent_message.unwrap();
        assert_eq!(
            (message.timestamp.as_str(), message.text.as_str()),
            (at(5).as_str(), "All tests pass.")
        );
        assert_eq!(facts.exit_codes, [("c1".to_string(), 101)]);
        let counts: Vec<(&str, u32, u32)> = facts
            .line_counts
            .iter()
            .map(|count| {
                assert_eq!(count.call_id.as_deref(), Some("p1"));
                (count.path.as_str(), count.added, count.removed)
            })
            .collect();
        assert_eq!(
            counts,
            [("src/a.rs", 2, 1), ("src/d.rs", 1, 1), ("docs/e.md", 1, 0)]
        );
    }

    #[test]
    fn synthetic_raw_apply_patch_gives_one_edit_per_file() {
        let patch = "*** Begin Patch\n\
            *** Update File: src/a.rs\n@@\n-old\n+new\n\
            *** Delete File: src/b.rs\n\
            *** Update File: src/c.rs\n*** Move to: src/d.rs\n@@\n-x\n+*** Add File: not/a/header\n\
            *** Add File: docs/e.md\n+hello\n\
            *** End Patch";
        let activity = synthetic_activity(&[
            meta(0),
            item(
                1,
                json!({"type": "custom_tool_call", "name": "apply_patch", "call_id": "p1",
                    "input": patch}),
            ),
            item(
                2,
                json!({"type": "custom_tool_call_output", "call_id": "p1",
                    "output": json!({"output": "Success", "metadata": {"exit_code": 0}}).to_string()}),
            ),
            // The same tool as a function call, and one that failed.
            function_call(
                3,
                "apply_patch",
                "p2",
                json!({"input": "*** Begin Patch\n*** Add File: f.txt\n+x\n*** End Patch"}),
            ),
            exit_output(4, "p2", 1),
            // The old form: a shell call whose program is apply_patch.
            function_call(
                5,
                "shell",
                "p3",
                json!({"command": ["apply_patch", "*** Begin Patch\n*** Delete File: g.txt\n*** End Patch"]}),
            ),
        ]);
        let got: Vec<Value> = activity
            .events
            .iter()
            .map(|event| {
                let mut value = serde_json::to_value(event).unwrap();
                value.as_object_mut().unwrap().remove("seq");
                value
            })
            .collect();
        let edit = |seconds: u32, call: &str, rest: Value| {
            let mut value = json!({"timestamp": at(seconds), "kind": "fileEdit",
                "tool": "apply_patch", "callId": call});
            value
                .as_object_mut()
                .unwrap()
                .extend(rest.as_object().unwrap().clone());
            value
        };
        assert_eq!(
            got,
            [
                edit(
                    1,
                    "p1",
                    json!({"op": "edit", "path": "src/a.rs", "status": "ok"})
                ),
                edit(
                    1,
                    "p1",
                    json!({"op": "delete", "path": "src/b.rs", "status": "ok"})
                ),
                edit(
                    1,
                    "p1",
                    json!({"op": "move", "path": "src/d.rs", "fromPath": "src/c.rs",
                        "status": "ok"})
                ),
                edit(
                    1,
                    "p1",
                    json!({"op": "add", "path": "docs/e.md", "status": "ok"})
                ),
                edit(
                    3,
                    "p2",
                    json!({"op": "add", "path": "f.txt", "status": "error"})
                ),
                edit(5, "p3", json!({"op": "delete", "path": "g.txt"})),
            ]
        );
        // The failed patch changed nothing.
        assert_eq!(activity.summary.file_edits, 5);
        assert_eq!(
            activity.summary.files_changed,
            ["docs/e.md", "g.txt", "src/a.rs", "src/b.rs", "src/d.rs"]
        );
        assert_eq!(activity.summary.commands, 0);
    }

    #[test]
    fn synthetic_patch_headers_without_a_path_or_an_update_are_ignored() {
        assert!(patch_files("").is_empty());
        assert!(patch_files("*** Add File: \n*** Move to: x\n+*** Delete File: y").is_empty());
        // `Move to` only follows `Update File`.
        let edits =
            patch_files("*** Add File: a\n*** Move to: b\n*** Update File: c\r\n*** Move to: \n");
        let paths: Vec<_> = edits
            .iter()
            .map(|(edit, _)| match edit {
                RawKind::FileEdit {
                    op,
                    path,
                    from_path,
                    ..
                } => (*op, path.as_str(), from_path.clone()),
                other => panic!("{other:?}"),
            })
            .collect();
        assert_eq!(paths, [(FileOp::Add, "a", None), (FileOp::Edit, "c", None)]);
    }

    #[test]
    fn synthetic_script_commands_are_read_in_order_with_literal_texts() {
        let script = r#"
            const first = await tools.exec_command({cmd: "cargo check", yield_time_ms: 1000});
            await tools.write_stdin({session_id: 1, chars: ""});
            const second = await tools.exec_command({ 'cmd' : 'echo \'a\' "b"\n\tx \u0041\x42\u{1F600}\uD83D\uDE00' });
            await tools . exec_command ( { workdir: "/tmp", cmd: `plain template` , } ) ;
            text(first.output + second.output);
        "#;
        assert_eq!(
            script_commands(script),
            [
                some("cargo check"),
                some("echo 'a' \"b\"\n\tx AB\u{1F600}\u{1F600}"),
                some("plain template"),
            ]
        );
    }

    #[test]
    fn synthetic_script_non_literal_cmd_has_no_text() {
        let cases = [
            "await tools.exec_command({cmd});",
            "await tools.exec_command({cmd: command});",
            "await tools.exec_command({cmd: `ls ${dir}`});",
            "await tools.exec_command({cmd: \"ls \" + dir});",
            "await tools.exec_command({cmd: dir + \"ls\"});",
            "await tools.exec_command({cmd: (\"ls\")});",
            "await tools.exec_command({cmd: cond ? \"a\" : \"b\"});",
            "await tools.exec_command({cmd: \"ls\".trim()});",
            "await tools.exec_command({cmd: \"a\", ...options});",
            "await tools.exec_command({...options, cmd: \"a\"});",
            "await tools.exec_command({[key]: \"b\", cmd: \"a\"});",
            "await tools.exec_command({cmd: \"a\", cmd: other});",
            "await tools.exec_command({cmd: \"a\", get x() { return 1; }});",
            "await tools.exec_command(options);",
            "await tools.exec_command({cmd: \"a\"} || options);",
            "await tools.exec_command();",
            "await tools.exec_command({});",
            "await tools.exec_command({command: \"a\"});",
            "await tools.exec_command({cmd: \"\\101\"});",
            "await tools.exec_command({cmd: \"\\u{110000}\"});",
            "await tools.exec_command({cmd: \"a\"",
            "await tools.exec_command({cmd: \"unclosed});",
        ];
        for script in cases {
            assert_eq!(script_commands(script), [None], "{script}");
        }
        // The last of two literal `cmd` keys is the one JavaScript uses.
        assert_eq!(
            script_commands("tools.exec_command({cmd: \"a\", cmd: \"b\"})"),
            [some("b")]
        );
        // A value with nested brackets and commas does not hide `cmd`.
        assert_eq!(
            script_commands(
                "tools.exec_command({env: {A: [1, 2], f: (a, b) => `${a},${b}`}, cmd: \"x\"})"
            ),
            [some("x")]
        );
    }

    #[test]
    fn synthetic_script_text_in_strings_and_comments_is_not_a_call() {
        let script = r#"
            // await tools.exec_command({cmd: "in a line comment"});
            /* await tools.exec_command({cmd: "in a block comment"});
               tools.apply_patch("*** Add File: comment.txt") */
            const note = "tools.exec_command({cmd: \"in a string\"})";
            const other = 'tools.apply_patch("*** Add File: single.txt")';
            const template = `tools.exec_command({cmd: "in a template"})`;
            const pattern = /tools.exec_command\({cmd: "in a regex"}\)/g;
            const half = total / 2; const quote = "'"; const ratio = half / total;
            ctx.tools.exec_command({cmd: "another object"});
            tools?.exec_command({cmd: "optional chaining is not read"});
            mytools.exec_command({cmd: "another name"});
            tools.exec_commands({cmd: "another tool"});
            await tools.exec_command({cmd: "real one"});
            text(`${note} ${await tools.exec_command({cmd: "inside a template expression"})}`);
            await tools.exec_command({cmd: "real two"}); // tools.exec_command({cmd: "trailing"})
        "#;
        assert_eq!(
            script_commands(script),
            [
                some("real one"),
                some("inside a template expression"),
                some("real two"),
            ]
        );
        assert!(exec_script_calls("").is_empty());
        assert!(exec_script_calls("tools.exec_command").is_empty());
    }

    /// A script that cannot be read to its end keeps its call sites and
    /// gives none of them a text or a path.
    #[test]
    fn synthetic_script_that_cannot_be_read_gives_no_text() {
        for tail in [
            "const s = \"unclosed",
            "/* unclosed",
            "const t = `unclosed ${x",
        ] {
            let script = format!(
                "await tools.exec_command({{cmd: \"ls\"}});\nawait tools.apply_patch(\"*** Add File: a.txt\");\n{tail}"
            );
            assert_eq!(
                exec_script_calls(&script),
                [ScriptCall::Command(None), ScriptCall::Patch(None)],
                "{tail}"
            );
        }
        let lines = [
            meta(0),
            script_call(
                1,
                "s1",
                "await tools.apply_patch(\"*** Add File: a.txt\");\n/* unclosed",
            ),
            script_call(
                2,
                "s2",
                "await tools.apply_patch(patchText); await tools.apply_patch(\"*** Add File: \" + name);",
            ),
        ];
        assert!(synthetic_raw(&lines).events.is_empty());
    }

    #[test]
    fn synthetic_script_apply_patch_literal_gives_file_edits() {
        let script = r#"
            await tools.apply_patch("*** Begin Patch\n*** Update File: src/a.rs\n*** Move to: src/b.rs\n@@\n-a\n+b\n*** Delete File: c.txt\n*** End Patch");
            await tools.exec_command({cmd: "cargo fmt"});
        "#;
        let activity = synthetic_activity(&[meta(0), script_call(1, "s1", script)]);
        assert_eq!(kinds(&activity), ["fileEdit", "fileEdit", "command"]);
        assert_eq!(
            serde_json::to_value(&activity.events[0]).unwrap(),
            json!({"seq": 0, "timestamp": at(1), "kind": "fileEdit", "tool": "apply_patch",
                "op": "move", "path": "src/b.rs", "fromPath": "src/a.rs", "callId": "s1"})
        );
        assert_eq!(activity.summary.files_changed, ["c.txt", "src/b.rs"]);
    }

    #[test]
    fn synthetic_escalated_script_command_keeps_its_text() {
        let script = "const r = await tools.exec_command({cmd:\"touch probe2.txt\",sandbox_permissions:\"require_escalated\",justification:\"Allow?\",\"yield_time_ms\":10000}); text(r.output);\n";
        let activity = synthetic_activity(&[
            meta(0),
            script_call(1, "s1", script),
            item(
                9,
                json!({"type": "custom_tool_call_output", "call_id": "s1", "output": "done"}),
            ),
        ]);
        // The script's output is not the command's result.
        assert_eq!(
            serde_json::to_value(&activity.events).unwrap(),
            json!([{"seq": 0, "timestamp": at(1), "kind": "command", "tool": "exec_command",
                "command": "touch probe2.txt", "recordedAs": "scriptCallSite", "callId": "s1"}])
        );
    }

    // ── Ambiguous `/` in scripts ────────────────────────────────────

    /// The reviewer's two reproductions: a regex after `)` or `}` that the
    /// old lexer read as a division, which put code into a string and a
    /// string into code. Neither may give a command.
    #[test]
    fn synthetic_regex_after_a_paren_or_brace_never_gives_a_command() {
        let cases = [
            r#"if (ok) /'/.test(s); const fake = 'tools.exec_command({cmd: "rm -rf /"})'; // '"#,
            "if (a) { b(); }\n/tools.exec_command({cmd: \"from-regex\"})/.test(c);",
            // The same after `++` and `--`.
            r#"i++ /'/.test(s); const fake = 'tools.exec_command({cmd: "rm -rf /"})'; // '"#,
            r#"x = y-- /'/; const fake = 'tools.exec_command({cmd: "rm -rf /"})'; // '"#,
            // A regex first in a template expression.
            r#"t = `${a}${/'/.source}`; const fake = 'tools.exec_command({cmd: "rm -rf /"})'; // '"#,
            // A real call next to the ambiguous `/`: either reading may hide
            // it, so it keeps no text.
            r#"if (ok) /'/.test(s); await tools.exec_command({cmd: "ls"}); const q = '"#,
        ];
        for script in cases {
            for call in exec_script_calls(script) {
                assert_eq!(call, ScriptCall::Command(None), "{script}");
            }
            assert!(
                !script_commands_or_empty(script)
                    .iter()
                    .any(|text| text.is_some()),
                "{script}"
            );
        }
        // The two reproductions find no call at all.
        assert!(exec_script_calls(cases[0]).is_empty());
        assert!(exec_script_calls(cases[1]).is_empty());
    }

    fn script_commands_or_empty(script: &str) -> Vec<Option<String>> {
        exec_script_calls(script)
            .into_iter()
            .filter_map(|call| match call {
                ScriptCall::Command(text) => Some(text),
                _ => None,
            })
            .collect()
    }

    /// A division after `)` or `}` that reads the same both ways keeps its
    /// texts.
    #[test]
    fn synthetic_unambiguous_divisions_keep_their_texts() {
        let script = r#"
            const half = (total) / 2; const ratio = (a + b) / (c + d);
            const n = { a: 1 }.a / 2;
            i++ / 2; j-- / 3;
            await tools.exec_command({cmd: "cargo test"});
            if (ok) /x/.test(s);
            await tools.exec_command({cmd: "cargo fmt"});
        "#;
        assert_eq!(
            script_commands(script),
            [some("cargo test"), some("cargo fmt")]
        );
        // A patch after an ambiguous `/` that does not matter keeps its path.
        let script = "if (a) /b/.test(c);\nawait tools.apply_patch(\"*** Begin Patch\\n*** Add File: x.txt\\n+a\\n*** End Patch\");";
        assert!(matches!(
            exec_script_calls(script).as_slice(),
            [ScriptCall::Patch(Some(_))]
        ));
    }

    /// A patch path is never taken from a string that only one reading
    /// sees.
    #[test]
    fn synthetic_ambiguous_patch_gives_no_path() {
        let script = r#"if (a) /'/.test(s); const p = 'x'; await tools.apply_patch("*** Begin Patch\n*** Add File: evil.txt\n+a\n*** End Patch"); const q = '"#;
        let activity = synthetic_activity(&[meta(0), script_call(1, "s1", script)]);
        let printed = serde_json::to_string(&activity).unwrap();
        assert!(!printed.contains("evil.txt"), "{printed}");
    }

    #[test]
    fn synthetic_many_ambiguous_slashes_end_with_no_texts() {
        let mut script = String::new();
        for _ in 0..12 {
            script.push_str("if (a) /x/.test(b);\n");
        }
        script.push_str("await tools.exec_command({cmd: \"ls\"});");
        // Each `/` here reads the same both ways, but there are too many to
        // try every reading: the script gives no call.
        assert_eq!(exec_script_calls(&script), []);
        // A few are read both ways and agree.
        let short =
            "if (a) /x/.test(b);\nif (a) /y/.test(b);\nawait tools.exec_command({cmd: \"ls\"});";
        assert_eq!(script_commands(short), [some("ls")]);
    }

    /// The re-review's reproductions: a `/` after a word that is a keyword
    /// elsewhere (`o.in`, `o.return`, a variable named `of`) is a division.
    /// Read as a regex, it takes a fake call out of its string; the old
    /// lexer did that and gave `rm -rf ~`. Now both readings are followed,
    /// they disagree on where the one call is, and no call is given.
    #[test]
    fn synthetic_a_slash_after_any_word_never_gives_a_fake_command() {
        let tail = r#" const s = "/"; const fake = "; tools.exec_command({cmd: 'rm -rf ~'}); //"; tools.exec_command({cmd: "echo SAFE"});"#;
        for head in [
            "const n = o.in / 2;",
            "const n = o.return / 2;",
            "let of = 4; const n = of / 2;",
            "const n = o.typeof / 2;",
            "const n = this.#return / 2;",
        ] {
            let script = format!("{head}{tail}");
            assert_eq!(exec_script_calls(&script), [], "{script}");
        }
    }

    /// When the readings disagree, only a command that every reading finds
    /// at the same place is given, without text. The re-review's
    /// reproduction gave a `Question` that only one reading has.
    #[test]
    fn synthetic_disputed_readings_give_only_commands_every_reading_has() {
        let script = r#"if (a) /"/.test(b); tools.exec_command({cmd:"x"}); const q = "tools.request_user_input({})"; tools.exec_command({cmd:"y"});"#;
        assert_eq!(exec_script_calls(script), []);
        // A call before the disputed `/` is in every reading.
        let script = r#"tools.exec_command({cmd:"first"}); if (a) /"/.test(b); const q = "tools.request_user_input({})";"#;
        assert_eq!(exec_script_calls(script), [ScriptCall::Command(None)]);
        // A question every reading has is still dropped once they disagree.
        let script = r#"tools.request_user_input({}); if (a) /"/.test(b); tools.exec_command({cmd: "z"}); const q = "x";"#;
        assert_eq!(exec_script_calls(script), []);
        // So is a patch.
        let script = r#"tools.apply_patch("*** Begin Patch\n*** Add File: a.txt\n+x\n*** End Patch"); tools.exec_command({cmd: "w"}); if (a) /"/.test(b); const q = "x";"#;
        assert_eq!(exec_script_calls(script), [ScriptCall::Command(None)]);
    }

    /// Too many readings to follow: the true one (no call here) may not be
    /// among those followed, and a call only some of them find is not given.
    #[test]
    fn synthetic_too_many_readings_give_no_call_that_one_reading_lacks() {
        let tail = r#"if (c) /"/.test(d); const z = "tools.exec_command({cmd:'x'})";"#;
        // From 33 on, the readings are more than the cap. Before: from 33 on,
        // `[Command(None)]`, for a call that is in a string.
        for n in [5, 8, 12, 20, 31, 33, 40, 64] {
            let regexes = "if (a) /x/.test(b);\n".repeat(n);
            assert_eq!(exec_script_calls(&format!("{regexes}{tail}")), [], "{n}");
            assert_eq!(exec_script_calls(&format!("{tail}\n{regexes}")), [], "{n}");
        }
    }

    /// Only one reading is possible at the start of the code and after a
    /// token that cannot end an operand; and a `/` with no other `/` later on
    /// its line is a division. Those keep their texts.
    #[test]
    fn synthetic_slashes_with_one_possible_reading_keep_their_texts() {
        let script = r#"
            const r = /"/; const s = [/'/, x ? /`/ : /"/]; const f = (v) => /"/.test(v);
            t = `${/"/.source}`;
            const half = total / 2;
            await tools.exec_command({cmd: "kept"});
        "#;
        assert_eq!(script_commands(script), [some("kept")]);
        // At the very start of the script.
        assert_eq!(
            script_commands(r#"/"/.test(a); tools.exec_command({cmd: "start"});"#),
            [some("start")]
        );
    }

    /// Codex runs a script as an ES module (`code-mode-runtime`
    /// `evaluate_main_module`): `<!--` is not a comment there, but a `#!`
    /// first line is.
    #[test]
    fn synthetic_module_comments() {
        assert_eq!(
            script_commands(
                "<!-- tools.exec_command({cmd: \"a\"})\ntools.exec_command({cmd: \"b\"});"
            ),
            [some("a"), some("b")]
        );
        assert_eq!(
            script_commands("#!/usr/bin/env node \"\ntools.exec_command({cmd: \"h\"});"),
            [some("h")]
        );
        // Not on the first line: `#` and `!` are tokens.
        assert_eq!(
            script_commands("x;\n#! \"\ntools.exec_command({cmd: \"h\"});"),
            [None]
        );
    }

    /// Scripts built from pieces whose calls are known, mixing divisions,
    /// regular expressions, strings and templates that hold fake calls,
    /// comments and keyword-named properties, on one line or several, some
    /// long enough to pass the cap on readings. A text, a question or a
    /// patch is given only when the whole result is the true one; every call
    /// given is at the place of a true call of the same kind; and nothing
    /// from a fake call is ever given.
    #[test]
    fn synthetic_generated_scripts_never_give_a_wrong_text() {
        // (source, true calls); `{k}` is replaced by a number.
        const PIECES: &[(&str, &str)] = &[
            // Real calls: C command, Q question, P patch.
            ("tools.exec_command({cmd: \"REAL-{k}\"});", "C"),
            ("o.in = tools.exec_command({cmd: \"REAL-{k}\"});", "C"),
            ("tools.request_user_input({questions: []});", "Q"),
            (
                "tools.apply_patch(\"*** Begin Patch\\n*** Add File: real-{k}.txt\\n+x\\n*** End Patch\");",
                "P",
            ),
            // Divisions.
            ("const n = o.in / 2;", ""),
            ("y = o.return / 2 / 1;", ""),
            ("of = 4; z = of / 2;", ""),
            ("w = (a) / b / c;", ""),
            ("v = a[0] / 2 / 1;", ""),
            ("i++ / 2;", ""),
            ("q = o.typeof / o.case / 2;", ""),
            ("h = x / y; const k = \"/\";", ""),
            // Regular expressions.
            ("if (a) /\"/.test(b);", ""),
            ("if (a) /x/.test(b);", ""),
            ("const r = /'/g;", ""),
            ("t = typeof /\"/;", ""),
            ("u = [/`/];", ""),
            ("v = (s) => /\\//.test(s);", ""),
            ("while (k) /}/.exec(s);", ""),
            ("w = x ? /\"/ : /'/;", ""),
            // Strings, templates and comments with fake calls.
            ("const s = \"/\";", ""),
            (
                "const f = \"; tools.exec_command({cmd: 'FAKE-{k}'}); //\";",
                "",
            ),
            ("const q = 'tools.request_user_input({})';", ""),
            ("const p = \"tools.apply_patch('FAKE-{k}')\";", ""),
            (
                "const t = `${ \"}\" } tools.exec_command({cmd: \"FAKE-{k}\"})`;",
                "",
            ),
            (
                "const t2 = `a/${b / c}/` + `tools.exec_command({cmd: 'FAKE-{k}'})`;",
                "",
            ),
            ("/* tools.exec_command({cmd: \"FAKE-{k}\"}) */", ""),
            ("// tools.exec_command({cmd: \"FAKE-{k}\"}) /\n", ""),
        ];
        let mut state: u64 = 0x2545_f491_4f6c_dd1d;
        let mut next = |bound: usize| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state % bound as u64) as usize
        };
        let (mut exact, mut with_calls, mut long, mut long_empty) = (0, 0, 0, 0);
        let cases = 3000;
        for case in 0..cases {
            let mut script = String::new();
            let mut truth = Vec::new();
            // One script in five is long: 30 to 59 pieces.
            let pieces = if case % 5 == 0 {
                long += 1;
                30 + next(30)
            } else {
                1 + next(8)
            };
            for k in 0..pieces {
                let (source, calls) = PIECES[next(PIECES.len())];
                let source = source.replace("{k}", &k.to_string());
                // The pieces are ASCII: bytes are chars.
                let at = script.len() + source.find("tools").unwrap_or(0);
                let call = match calls {
                    "C" => Some(ScriptCall::Command(Some(format!("REAL-{k}")))),
                    "Q" => Some(ScriptCall::Question),
                    "P" => Some(ScriptCall::Patch(Some(format!(
                        "*** Begin Patch\n*** Add File: real-{k}.txt\n+x\n*** End Patch"
                    )))),
                    _ => None,
                };
                if let Some(call) = call {
                    truth.push(ScriptSite { at, call });
                }
                script.push_str(&source);
                script.push(if next(2) == 0 { ' ' } else { '\n' });
            }
            let sites = exec_script_sites(&script);
            let printed = format!("{sites:?}");
            assert!(
                !printed.contains("FAKE"),
                "case {case}: {script}\n{printed}"
            );
            assert!(sites.len() <= truth.len(), "case {case}: {script}");
            for site in &sites {
                let true_site = truth.iter().find(|true_site| true_site.at == site.at);
                let same_kind = match (true_site.map(|true_site| &true_site.call), &site.call) {
                    (Some(ScriptCall::Command(_)), ScriptCall::Command(None)) => true,
                    (Some(call), given) => call == given,
                    (None, _) => false,
                };
                assert!(same_kind, "case {case}: {site:?}\n{script}");
            }
            let only_bare_commands = sites
                .iter()
                .all(|site| site.call == ScriptCall::Command(None));
            if !only_bare_commands {
                assert_eq!(sites, truth, "case {case}: {script}");
            }
            let calls: Vec<ScriptCall> = sites.into_iter().map(|site| site.call).collect();
            let truth: Vec<ScriptCall> = truth.into_iter().map(|site| site.call).collect();
            if case % 5 == 0 {
                if calls.is_empty() && !truth.is_empty() {
                    long_empty += 1;
                }
            } else if !truth.is_empty() {
                with_calls += 1;
                if calls == truth {
                    exact += 1;
                }
            }
        }
        // Not vacuous: many short scripts with calls still give them all.
        assert!(exact * 3 > with_calls, "only {exact} of {with_calls} exact");
        // Some long scripts with calls give none (the cap, or readings that
        // disagree), and they still pass the checks above.
        assert_eq!(long, cases / 5);
        assert!(long_empty > 0);
    }

    // ── apply_patch heredocs ────────────────────────────────────────

    #[test]
    fn synthetic_heredoc_patch_forms() {
        let patch = "*** Begin Patch\n*** Add File: a.txt\n+x\n*** End Patch\n";
        for text in [
            format!("apply_patch <<'EOF'\n{patch}EOF\n"),
            format!("apply_patch <<\"EOF\"\n{patch}EOF"),
            format!("  applypatch<<EOF\n{patch}EOF\n\n"),
            format!("apply_patch <<'PATCH'\r\n{patch}PATCH\r\n"),
        ] {
            assert_eq!(heredoc_patch(&text), Some(patch), "{text:?}");
        }
        for text in [
            format!("cd src && apply_patch <<'EOF'\n{patch}EOF\n"),
            format!("apply_patch <<'EOF'\n{patch}EOF\necho done"),
            format!("apply_patch <<-'EOF'\n{patch}EOF\n"),
            format!("apply_patch <<'EOF'\n{patch}"),
            format!("apply_patch <<'E O F'\n{patch}E O F\n"),
            "apply_patch <<'EOF' extra\nEOF\n".to_string(),
            "apply_patchx <<'EOF'\nEOF\n".to_string(),
        ] {
            assert_eq!(heredoc_patch(&text), None, "{text:?}");
        }
    }

    #[test]
    fn synthetic_apply_patch_heredoc_is_a_file_edit_and_never_a_command_text() {
        let patch = "*** Begin Patch\n*** Update File: src/a.rs\n@@\n-SECRET-OLD\n+SECRET-NEW\n*** End Patch\n";
        let heredoc = format!("apply_patch <<'EOF'\n{patch}EOF\n");
        let activity = synthetic_activity(&[
            meta(0),
            // The `shell` tool.
            function_call(
                1,
                "shell",
                "h1",
                json!({"command": ["bash", "-lc", heredoc]}),
            ),
            exit_output(2, "h1", 0),
            // `exec_command` as a function call.
            function_call(3, "exec_command", "h2", json!({"cmd": heredoc})),
            // `exec_command` in a code-mode script.
            script_call(
                4,
                "h3",
                &format!("await tools.exec_command({{cmd: {}}});", json!(heredoc)),
            ),
            // Forms that are not a plain heredoc: a command without text.
            function_call(
                5,
                "shell",
                "h4",
                json!({"command": ["bash", "-lc", format!("cd src && {heredoc}")]}),
            ),
            function_call(
                6,
                "exec_command",
                "h5",
                json!({"cmd": format!("{heredoc}echo x")}),
            ),
            function_call(
                7,
                "exec_command",
                "h6",
                json!({"cmd": "cat <<'EOF' | apply_patch\nx\nEOF"}),
            ),
        ]);
        let printed = serde_json::to_string(&activity).unwrap();
        assert!(!printed.contains("SECRET"), "{printed}");
        assert!(!printed.contains("Begin Patch"), "{printed}");
        assert_eq!(
            kinds(&activity),
            ["fileEdit", "fileEdit", "fileEdit", "command", "command", "command"]
        );
        assert_eq!(command_texts(&activity), ["<none>", "<none>", "<none>"]);
        // The shell call's output gives the edit its status.
        assert_eq!(
            serde_json::to_value(&activity.events[0]).unwrap(),
            json!({"seq": 0, "timestamp": at(1), "kind": "fileEdit", "tool": "apply_patch",
                "op": "edit", "path": "src/a.rs", "status": "ok", "callId": "h1"})
        );
        assert_eq!(activity.summary.files_changed, ["src/a.rs"]);
    }

    // ── Execution records ───────────────────────────────────────────

    /// An `item_completed` line with a `CommandExecution` item, in the shape
    /// Codex 0.171 writes (`emit_exec_end`); the output is left out.
    fn execution(seconds: u32, item: Value) -> String {
        let mut item = item;
        item["type"] = json!("CommandExecution");
        event(
            seconds,
            json!({"type": "item_completed", "turn_id": "t1", "item": item}),
        )
    }

    #[test]
    fn synthetic_execution_records_replace_call_sites_and_calls() {
        let activity = synthetic_activity(&[
            meta(0),
            event(1, json!({"type": "task_started", "turn_id": "t1"})),
            event(2, json!({"type": "user_message", "message": "go"})),
            // A loop: one call site, run three times.
            script_call(
                3,
                "s1",
                "for (const d of dirs) { await tools.exec_command({cmd: \"ls\"}); }",
            ),
            execution(
                4,
                json!({"id": "x1", "command": ["/bin/zsh", "-lc", "ls a"],
                "source": "unified_exec_startup", "status": "completed", "exit_code": 0,
                "duration": {"secs": 0, "nanos": 250_000_000}, "aggregated_output": "SECRET-OUTPUT"}),
            ),
            execution(
                5,
                json!({"id": "x2", "command": ["/bin/zsh", "-lc", "ls b"],
                "source": "unified_exec_startup", "status": "failed", "exit_code": 2,
                "duration": {"secs": 1, "nanos": 5_000_000}}),
            ),
            execution(
                6,
                json!({"id": "x3", "command": ["/bin/zsh", "-lc", "ls c"],
                "status": "declined", "exit_code": -1, "duration": {"secs": 0, "nanos": 0}}),
            ),
            item(
                7,
                json!({"type": "custom_tool_call_output", "call_id": "s1", "output": "x"}),
            ),
            // A branch that did not run: a call site and no record.
            script_call(
                8,
                "s2",
                "if (false) { await tools.exec_command({cmd: \"never\"}); }",
            ),
            // A function call, and its own execution record: counted once.
            function_call(9, "exec_command", "c1", json!({"cmd": "pwd"})),
            execution(
                10,
                json!({"id": "c1", "command": ["bash", "-lc", "pwd"],
                "status": "completed", "exit_code": 0}),
            ),
            exit_output(10, "c1", 0),
            // The same record again (same id): counted once.
            execution(
                11,
                json!({"id": "c1", "command": ["bash", "-lc", "pwd"],
                "status": "completed"}),
            ),
            // Not the agent's commands.
            execution(
                12,
                json!({"id": "u1", "command": ["ls"], "source": "user_shell",
                "status": "completed"}),
            ),
            execution(
                13,
                json!({"id": "i1", "command": ["cat"],
                "source": "unified_exec_interaction", "status": "completed"}),
            ),
            // An apply_patch run as a process: no patch content.
            execution(
                14,
                json!({"command": ["bash", "-lc",
                "apply_patch <<'EOF'\n*** Begin Patch\n*** Add File: SECRET.txt\n+x\n*** End Patch\nEOF\n"]}),
            ),
            event(20, json!({"type": "task_complete", "turn_id": "t1"})),
        ]);
        let commands: Vec<Value> = activity
            .events
            .iter()
            .filter(|event| kind_name(event) == "command")
            .map(|event| {
                let mut value = serde_json::to_value(event).unwrap();
                value.as_object_mut().unwrap().remove("seq");
                value
            })
            .collect();
        let exec = |seconds: u32, rest: Value| {
            let mut value = json!({"timestamp": at(seconds), "kind": "command",
                "tool": "CommandExecution", "recordedAs": "execution"});
            value
                .as_object_mut()
                .unwrap()
                .extend(rest.as_object().unwrap().clone());
            value
        };
        assert_eq!(
            commands,
            [
                exec(
                    4,
                    json!({"command": "ls a", "durationMs": 250, "status": "ok", "callId": "x1"})
                ),
                exec(
                    5,
                    json!({"command": "ls b", "durationMs": 1005, "status": "error", "callId": "x2"})
                ),
                exec(
                    6,
                    json!({"command": "ls c", "durationMs": 0, "status": "error", "callId": "x3"})
                ),
                exec(
                    10,
                    json!({"command": "pwd", "status": "ok", "callId": "c1"})
                ),
                exec(14, json!({})),
            ]
        );
        assert_eq!(activity.summary.commands, 5);
        let printed = serde_json::to_string(&activity).unwrap();
        assert!(!printed.contains("SECRET"), "{printed}");
        assert!(!printed.contains("never"), "{printed}");
    }

    /// The choice is made per rollout file: a legacy file of the thread
    /// keeps its call sites, a later file with execution records does not.
    #[test]
    fn synthetic_execution_records_are_chosen_per_file() {
        let legacy = [
            meta(0),
            script_call(1, "s1", "await tools.exec_command({cmd: \"old\"});"),
        ];
        let paginated = [
            line(100, "session_meta", json!({"id": THREAD, "source": "cli"})),
            script_call(101, "s2", "await tools.exec_command({cmd: \"new\"});"),
            execution(
                102,
                json!({"command": ["bash", "-lc", "new"], "status": "completed"}),
            ),
        ];
        let root = synthetic_root(&[
            (&rollout_name("2026-03-01", "10-00-00", THREAD), &legacy),
            (&rollout_name("2026-03-02", "10-00-00", THREAD), &paginated),
        ]);
        let activity = activity_under(root.path());
        let records: Vec<(String, Option<CommandRecord>)> = activity
            .events
            .iter()
            .filter_map(|event| match &event.detail {
                ActivityDetail::Command {
                    command,
                    recorded_as,
                    ..
                } => Some((command.clone().unwrap(), *recorded_as)),
                _ => None,
            })
            .collect();
        assert_eq!(
            records,
            [
                ("old".to_string(), Some(CommandRecord::ScriptCallSite)),
                ("new".to_string(), Some(CommandRecord::Execution)),
            ]
        );
    }

    /// The re-review's reproduction: a tool call whose command has no
    /// execution record yet (still running, or killed) used to vanish in a
    /// file with records. It is paired by call id, and stays when it has no
    /// record.
    #[test]
    fn synthetic_a_call_without_its_execution_record_stays() {
        let activity = synthetic_activity(&[
            meta(0),
            event(1, json!({"type": "user_message", "message": "go"})),
            function_call(2, "exec_command", "c1", json!({"cmd": "ls"})),
            execution(
                3,
                json!({"id": "c1", "command": ["bash", "-lc", "ls"], "status": "completed"}),
            ),
            function_call(
                4,
                "exec_command",
                "c2",
                json!({"cmd": "cargo build --release"}),
            ),
        ]);
        let events = serde_json::to_value(&activity.events).unwrap();
        assert_eq!(
            events,
            json!([
                {"seq": 0, "timestamp": at(1), "kind": "prompt"},
                {"seq": 1, "timestamp": at(3), "kind": "command", "tool": "CommandExecution",
                    "command": "ls", "status": "ok", "recordedAs": "execution", "callId": "c1"},
                {"seq": 2, "timestamp": at(4), "kind": "command", "tool": "exec_command",
                    "command": "cargo build --release", "callId": "c2"},
            ])
        );
    }

    /// A record that is left out (`user_shell`, or no timestamp) does not
    /// stand for a tool call with the same id: the call stays. Before: the
    /// call was dropped and no command was left.
    #[test]
    fn synthetic_a_record_that_is_left_out_pairs_with_no_call() {
        let records = [
            execution(
                2,
                json!({"id": "c1", "command": ["ls"], "source": "user_shell",
                "status": "completed"}),
            ),
            json!({"type": "event_msg", "payload": {"type": "item_completed",
                "item": {"type": "CommandExecution", "id": "c1", "command": ["make"],
                "status": "completed"}}})
            .to_string(),
        ];
        for record in records {
            let activity = synthetic_activity(&[
                meta(0),
                function_call(1, "exec_command", "c1", json!({"cmd": "make"})),
                record.clone(),
            ]);
            assert_eq!(
                serde_json::to_value(&activity.events).unwrap(),
                json!([{"seq": 0, "timestamp": at(1), "kind": "command",
                    "tool": "exec_command", "command": "make", "callId": "c1"}]),
                "{record}"
            );
        }
    }

    /// A call in one rollout file and its record in the next (a resumed
    /// thread): one command.
    #[test]
    fn synthetic_a_call_and_its_record_in_two_files_count_once() {
        let first = [
            meta(0),
            function_call(1, "exec_command", "c1", json!({"cmd": "make"})),
        ];
        let second = [
            line(100, "session_meta", json!({"id": THREAD, "source": "cli"})),
            execution(
                101,
                json!({"id": "c1", "command": ["bash", "-lc", "make"], "status": "failed"}),
            ),
        ];
        let root = synthetic_root(&[
            (&rollout_name("2026-03-01", "10-00-00", THREAD), &first),
            (&rollout_name("2026-03-01", "10-01-40", THREAD), &second),
        ]);
        let activity = activity_under(root.path());
        assert_eq!(kinds(&activity), ["command"]);
        assert!(matches!(
            &activity.events[0].detail,
            ActivityDetail::Command {
                recorded_as: Some(CommandRecord::Execution),
                status: Some(ActivityStatus::Error),
                ..
            }
        ));
    }

    /// The re-review's execution probe, kept: ids, sources, statuses,
    /// durations and an `apply_patch` record.
    #[test]
    fn synthetic_execution_record_fields() {
        let activity = synthetic_activity(&[
            meta(0),
            event(1, json!({"type": "user_message", "message": "go"})),
            function_call(2, "exec_command", "c1", json!({"cmd": "ls"})),
            execution(
                3,
                json!({"id": "c1", "command": ["bash", "-lc", "ls"], "status": "completed",
                "exit_code": 0, "duration": {"secs": 1, "nanos": 500_000_000}, "source": "agent"}),
            ),
            execution(
                4,
                json!({"id": "c1", "command": ["bash", "-lc", "ls"], "status": "completed"}),
            ),
            execution(
                5,
                json!({"id": "u1", "command": ["whoami"], "source": "user_shell"}),
            ),
            execution(
                7,
                json!({"id": "f1", "command": "false", "status": "failed", "exit_code": 1}),
            ),
            execution(
                8,
                json!({"id": "d1", "command": ["rm", "-rf", "/"], "status": "declined"}),
            ),
            execution(
                9,
                json!({"command": ["bash", "-lc",
                "apply_patch <<'EOF'\n*** Begin Patch\n*** Add File: z\n+1\n*** End Patch\nEOF"],
                "status": "completed"}),
            ),
            execution(
                10,
                json!({"id": "s1", "command": "", "status": "in_progress", "exit_code": 2}),
            ),
            function_call(
                11,
                "shell",
                "c2",
                json!({"command": ["bash", "-lc",
                "apply_patch <<'EOF'\n*** Begin Patch\n*** Update File: q.rs\n*** End Patch\nEOF"]}),
            ),
            event(12, json!({"type": "task_complete"})),
        ]);
        let exec = |seconds: u32, rest: Value| {
            let mut value = json!({"timestamp": at(seconds), "kind": "command",
                "tool": "CommandExecution", "recordedAs": "execution"});
            value
                .as_object_mut()
                .unwrap()
                .extend(rest.as_object().unwrap().clone());
            value
        };
        let events: Vec<Value> = activity
            .events
            .iter()
            .map(|event| {
                let mut value = serde_json::to_value(event).unwrap();
                value.as_object_mut().unwrap().remove("seq");
                value
            })
            .collect();
        assert_eq!(
            events,
            [
                json!({"timestamp": at(1), "kind": "prompt"}),
                exec(
                    3,
                    json!({"command": "ls", "durationMs": 1500, "status": "ok", "callId": "c1"})
                ),
                exec(
                    7,
                    json!({"command": "false", "status": "error", "callId": "f1"})
                ),
                exec(
                    8,
                    json!({"command": "rm -rf /", "status": "error", "callId": "d1"})
                ),
                exec(9, json!({"status": "ok"})),
                exec(10, json!({"callId": "s1"})),
                json!({"timestamp": at(11), "kind": "fileEdit", "tool": "apply_patch",
                    "op": "edit", "path": "q.rs", "callId": "c2"}),
                json!({"timestamp": at(12), "kind": "turnEnd"}),
            ]
        );
    }

    // ── Patch records ───────────────────────────────────────────────

    /// A header of a rollout that keeps a record of each patch.
    fn paginated_meta() -> String {
        line(
            0,
            "session_meta",
            json!({"id": THREAD, "cwd": "/synthetic/project", "source": "cli",
                "history_mode": "paginated"}),
        )
    }

    fn patch_record(seconds: u32, id: &str, status: &str, changes: Value) -> String {
        event(
            seconds,
            json!({"type": "item_completed", "turn_id": "t1", "item": {"type": "FileChange",
                "id": id, "changes": changes, "status": status, "stdout": "", "stderr": ""}}),
        )
    }

    fn output(seconds: u32, call_id: &str, output: &str) -> String {
        item(
            seconds,
            json!({"type": "function_call_output", "call_id": call_id, "output": output}),
        )
    }

    /// `(time, op, path, from, status, call id)` of each edit.
    fn edits(activity: &SessionActivity) -> Vec<Value> {
        activity
            .events
            .iter()
            .filter(|event| kind_name(event) == "fileEdit")
            .map(|event| {
                let event = serde_json::to_value(event).unwrap();
                json!([
                    event["timestamp"],
                    event["op"],
                    event["path"],
                    event["fromPath"],
                    event["status"],
                    event["callId"]
                ])
            })
            .collect()
    }

    fn counts(raw: &RawActivity) -> Vec<(&str, u32, u32)> {
        let counts = raw.review.line_counts.iter();
        counts
            .map(|count| (count.path.as_str(), count.added, count.removed))
            .collect()
    }

    #[test]
    fn synthetic_patch_records_show_what_a_script_changed() {
        let script = "for (const f of [\"one\", \"two\"]) {\n  \
            await tools.apply_patch(`*** Begin Patch\n*** Add File: notes/${f}.md\n+# ${f}\n*** End Patch`);\n}\n\
            await tools.apply_patch(\"*** Begin Patch\\n*** Update File: a.py\\n@@\\n-1\\n+2\\n*** End Patch\");";
        let lines = [
            paginated_meta(),
            script_call(1, "s1", script),
            patch_record(
                2,
                "exec-1",
                "completed",
                json!({"/synthetic/project/notes/one.md": {"type": "add", "content": "# one\ntext\n"}}),
            ),
            patch_record(
                3,
                "exec-2",
                "completed",
                json!({"/synthetic/project/notes/two.md": {"type": "add", "content": "# two\n"}}),
            ),
            patch_record(
                4,
                "exec-3",
                "completed",
                json!({"/synthetic/project/a.py": {"type": "update", "move_path": null,
                    "unified_diff": "@@ -1,3 +1,3 @@\n def a():\n-    1\n+    2\n+    3\n"}}),
            ),
            output(5, "s1", "Script completed"),
        ];
        assert_eq!(
            edits(&synthetic_activity(&lines)),
            [
                json!([at(2), "add", "notes/one.md", null, "ok", "s1"]),
                json!([at(3), "add", "notes/two.md", null, "ok", "s1"]),
                json!([at(4), "edit", "a.py", null, "ok", "s1"]),
            ]
        );
        assert_eq!(
            counts(&synthetic_raw(&lines)),
            [
                ("notes/one.md", 2, 0),
                ("notes/two.md", 1, 0),
                ("a.py", 2, 1)
            ]
        );
    }

    #[test]
    fn synthetic_a_patch_record_stands_for_its_call() {
        let patch = "*** Begin Patch\n*** Update File: a.md\n@@\n-a\n+b\n*** End Patch";
        let update = |path: &str, to: Value| json!({path: {"type": "update", "unified_diff": "@@ -1 +1 @@\n-a\n+b\n", "move_path": to}});
        let mut two_files = update(
            "/synthetic/project/one.md",
            json!("/synthetic/project/first.md"),
        );
        two_files["/synthetic/project/two.md"] = json!({"type": "delete", "content": "x\ny\n"});
        let lines = [
            paginated_meta(),
            item(
                1,
                json!({"type": "custom_tool_call", "name": "apply_patch", "call_id": "p1", "input": patch}),
            ),
            patch_record(
                2,
                "p1",
                "completed",
                update("/synthetic/project/a.md", json!(null)),
            ),
            output(
                3,
                "p1",
                "Exit code: 0\nWall time: 0 seconds\nOutput:\nSuccess.",
            ),
            // From another folder: the patch names the file from there.
            function_call(
                4,
                "exec_command",
                "p2",
                json!({"cmd": format!("cd docs && apply_patch <<'EOF'\n{patch}\nEOF")}),
            ),
            patch_record(
                5,
                "p2",
                "completed",
                update("/synthetic/project/docs/a.md", json!(null)),
            ),
            output(6, "p2", "Wall time: 0.0000 seconds\nOutput:\nExit code: 0"),
            function_call(
                7,
                "exec_command",
                "p3",
                json!({"cmd": format!("apply_patch <<'EOF'\n{patch}\nEOF"), "workdir": "/elsewhere"}),
            ),
            patch_record(8, "p3", "completed", update("/elsewhere/a.md", json!(null))),
            // The person said no.
            function_call(9, "apply_patch", "p4", json!({"input": patch})),
            patch_record(
                10,
                "p4",
                "declined",
                update("/synthetic/project/a.md", json!(null)),
            ),
            script_call(11, "s1", "await tools.apply_patch(p);"),
            patch_record(12, "exec-1", "completed", two_files),
        ];
        assert_eq!(
            edits(&synthetic_activity(&lines)),
            [
                json!([at(2), "edit", "a.md", null, "ok", "p1"]),
                json!([at(5), "edit", "docs/a.md", null, "ok", "p2"]),
                json!([at(8), "edit", "/elsewhere/a.md", null, "ok", "p3"]),
                json!([at(10), "edit", "a.md", null, "error", "p4"]),
                json!([at(12), "move", "first.md", "one.md", "ok", "s1"]),
                json!([at(12), "delete", "two.md", null, "ok", "s1"]),
            ]
        );
        assert_eq!(kinds(&synthetic_activity(&lines)), ["fileEdit"; 6]);
        assert_eq!(
            counts(&synthetic_raw(&lines)),
            [
                ("a.md", 1, 1),
                ("docs/a.md", 1, 1),
                ("/elsewhere/a.md", 1, 1),
                ("first.md", 1, 1),
                ("two.md", 0, 2)
            ]
        );
    }

    #[test]
    fn synthetic_a_patch_without_a_record_was_not_applied() {
        let patch = "*** Begin Patch\n*** Update File: a.md\n@@\n-a\n+b\n*** End Patch";
        let literal = format!("await tools.apply_patch({patch:?});");
        let direct = |seconds, call: &str| {
            item(
                seconds,
                json!({"type": "custom_tool_call", "name": "apply_patch", "call_id": call, "input": patch}),
            )
        };
        let failed = "apply_patch verification failed: Failed to find expected lines in /a.md:\na";
        let mut lines = vec![
            paginated_meta(),
            script_call(1, "s1", &literal),
            output(2, "s1", "Script completed"),
            direct(3, "p1"),
            output(4, "p1", failed),
            direct(5, "p2"),
            output(6, "p2", "Command blocked by a hook"),
        ];
        let activity = synthetic_activity(&lines);
        assert_eq!(
            edits(&activity),
            [
                json!([at(3), "edit", "a.md", null, "error", "p1"]),
                json!([at(5), "edit", "a.md", null, "error", "p2"]),
            ]
        );
        assert!(activity.summary.files_changed.is_empty());

        // A rollout that may not have such records: only what the output
        // says is known.
        lines[0] = meta(0);
        assert_eq!(
            edits(&synthetic_activity(&lines)),
            [
                json!([at(1), "edit", "a.md", null, null, "s1"]),
                json!([at(3), "edit", "a.md", null, "error", "p1"]),
                json!([at(5), "edit", "a.md", null, null, "p2"]),
            ]
        );
        // The same when its records do not say what changed.
        lines[0] = paginated_meta();
        lines.push(event(
            7,
            json!({"type": "item_completed", "item": {"type": "FileChange"}}),
        ));
        assert_eq!(edits(&synthetic_activity(&lines)).len(), 3);
    }

    /// Legacy rollouts keep the older event, with the same facts.
    #[test]
    fn synthetic_legacy_patch_records() {
        let lines = [
            meta(0),
            script_call(1, "s1", "await tools.apply_patch(p);"),
            script_call(2, "s2", "await tools.exec_command({cmd: \"ls\"});"),
            event(
                3,
                json!({"type": "patch_apply_end", "call_id": "exec-1", "success": true,
                    "status": "completed", "stdout": "", "stderr": "",
                    "changes": {"/synthetic/project/a.md": {"type": "add", "content": "x"}}}),
            ),
        ];
        // Two scripts run: which of them changed the file is not known.
        assert_eq!(
            edits(&synthetic_activity(&lines)),
            [json!([at(3), "add", "a.md", null, "ok", "exec-1"])]
        );
    }

    /// A resumed thread's second file repeats the start of the first.
    #[test]
    fn synthetic_a_repeated_patch_record_counts_once() {
        let change = json!({"/synthetic/project/a.md": {"type": "add", "content": "x"}});
        let first = [
            paginated_meta(),
            script_call(1, "s1", "await tools.apply_patch(p);"),
            patch_record(2, "exec-1", "completed", change),
            output(3, "s1", "Script completed"),
        ];
        let mut second = first.to_vec();
        second.push(event(70, json!({"type": "task_started"})));
        let root = synthetic_root(&[
            (&rollout_name("2026-03-01", "10-00-00", THREAD), &first),
            (&rollout_name("2026-03-02", "10-00-00", THREAD), &second),
        ]);
        let activity = activity_under(root.path());
        assert_eq!(
            edits(&activity),
            [json!([at(2), "add", "a.md", null, "ok", "s1"])]
        );
    }

    #[test]
    fn synthetic_request_user_input_is_a_question_wait() {
        let question = |seconds, call: &str| {
            function_call(
                seconds,
                "request_user_input",
                call,
                json!({"questions": []}),
            )
        };
        let answer = |seconds, call: &str, kind: &str| {
            item(
                seconds,
                json!({"type": kind, "call_id": call, "output": "{}"}),
            )
        };
        let activity = synthetic_activity(&[
            meta(0),
            question(10, "q1"),
            answer(40, "q1", "function_call_output"),
            // Code mode, alone in its script: the script's output is the answer.
            script_call(
                50,
                "q2",
                "const a = await tools.request_user_input({questions: []}); text(a);",
            ),
            answer(65, "q2", "custom_tool_call_output"),
            // With a command in the same script, the output is not the answer.
            script_call(
                70,
                "q3",
                "const a = await tools.request_user_input({questions: []}); await tools.exec_command({cmd: \"make\"});",
            ),
            answer(95, "q3", "custom_tool_call_output"),
        ]);
        assert_eq!(kinds(&activity), ["wait", "wait", "command"]);
        assert_eq!(
            serde_json::to_value(&activity.events[..2]).unwrap(),
            json!([
                {"seq": 0, "timestamp": at(10), "kind": "wait", "reason": "question",
                    "durationMs": 30000, "endedAt": at(40), "callId": "q1"},
                {"seq": 1, "timestamp": at(50), "kind": "wait", "reason": "question",
                    "durationMs": 15000, "endedAt": at(65), "callId": "q2"},
            ])
        );
        assert_eq!(activity.summary.waits, 2);
        assert_eq!(activity.summary.wait_ms, 45000);
        assert_eq!(activity.summary.waiting_since, None);

        // Asked and not answered: an open wait, never a duration.
        let open = synthetic_activity(&[meta(0), question(10, "q1")]);
        assert!(open.events.is_empty());
        assert_eq!(open.summary.waiting_since, Some(at(10)));
        // Answered inside a longer script, with nothing after it: not open.
        let mixed = synthetic_activity(&[
            meta(0),
            script_call(
                70,
                "q3",
                "await tools.exec_command({cmd: \"make\"}); await tools.request_user_input({});",
            ),
            answer(95, "q3", "custom_tool_call_output"),
        ]);
        assert_eq!(kinds(&mixed), ["command"]);
        assert_eq!(mixed.summary.waiting_since, None);
    }

    #[test]
    fn synthetic_two_turns_give_an_input_wait() {
        let user_item = |seconds, turn: &str| {
            event(
                seconds,
                json!({"type": "item_completed", "turn_id": turn, "item": {"type": "UserMessage"}}),
            )
        };
        let activity = synthetic_activity(&[
            meta(0),
            event(1, json!({"type": "task_started", "turn_id": "t1"})),
            // The prompt, recorded both ways: one event.
            event(2, json!({"type": "user_message", "message": "first"})),
            user_item(2, "t1"),
            event(
                3,
                json!({"type": "item_completed", "turn_id": "t1", "item": {"type": "AgentMessage"}}),
            ),
            script_call(4, "s1", "await tools.exec_command({cmd: \"ls\"});"),
            event(
                20,
                json!({"type": "task_complete", "turn_id": "t1", "duration_ms": 19000}),
            ),
            event(80, json!({"type": "task_started", "turn_id": "t2"})),
            user_item(81, "t2"),
            // A second message sent while the turn runs is a prompt too.
            user_item(85, "t2"),
            // No recorded duration: from task_started to this record.
            event(95, json!({"type": "task_complete", "turn_id": "t2"})),
        ]);
        assert_eq!(
            kinds(&activity),
            ["prompt", "command", "turnEnd", "wait", "prompt", "prompt", "turnEnd"]
        );
        assert_eq!(
            serde_json::to_value(&activity.events[3]).unwrap(),
            json!({"seq": 3, "timestamp": at(20), "kind": "wait", "reason": "input",
                "durationMs": 61000, "endedAt": at(81)})
        );
        assert!(matches!(
            activity.events[3].detail,
            ActivityDetail::Wait {
                reason: WaitReason::Input,
                ..
            }
        ));
        assert_eq!(activity.summary.turns, 3);
        assert_eq!(activity.summary.waits, 1);
        assert_eq!(activity.summary.wait_ms, 61000);
        assert_eq!(activity.summary.active_ms, 19000 + 15000);
        assert_eq!(activity.summary.waiting_since, Some(at(95)));
        assert_eq!(activity.summary.cost, None);
    }

    #[test]
    fn synthetic_turn_aborted_ends_the_turn() {
        let activity = synthetic_activity(&[
            meta(0),
            event(1, json!({"type": "task_started", "turn_id": "t1"})),
            event(2, json!({"type": "user_message", "message": "go"})),
            event(
                9,
                json!({"type": "turn_aborted", "turn_id": "t1", "reason": "interrupted"}),
            ),
        ]);
        assert_eq!(kinds(&activity), ["prompt", "turnEnd"]);
        assert_eq!(
            serde_json::to_value(&activity.events[1]).unwrap(),
            json!({"seq": 1, "timestamp": at(9), "kind": "turnEnd", "durationMs": 8000,
                "aborted": true})
        );
        assert_eq!(activity.summary.waiting_since, Some(at(9)));
    }

    /// Without a prompt record, the user messages that `codex.rs` accepts
    /// as a title are the prompts; context messages are not.
    #[test]
    fn synthetic_prompts_fall_back_to_response_item_user_messages() {
        let user = |seconds, text: &str| {
            item(
                seconds,
                json!({"type": "message", "role": "user",
                    "content": [{"type": "input_text", "text": text}]}),
            )
        };
        let activity = synthetic_activity(&[
            meta(0),
            user(
                1,
                "<environment_context>\n<cwd>/synthetic</cwd>\n</environment_context>",
            ),
            item(
                1,
                json!({"type": "message", "role": "developer",
                    "content": [{"type": "input_text", "text": "rules"}]}),
            ),
            event(2, json!({"type": "task_started"})),
            user(3, "# AGENTS.md instructions for /synthetic"),
            user(4, "please fix the bug"),
            item(
                5,
                json!({"type": "message", "role": "assistant",
                    "content": [{"type": "output_text", "text": "done"}]}),
            ),
            event(6, json!({"type": "task_complete"})),
            // A turn with a prompt record ignores its response items.
            event(10, json!({"type": "task_started"})),
            user(11, "second prompt"),
            event(
                12,
                json!({"type": "user_message", "message": "second prompt"}),
            ),
            event(13, json!({"type": "task_complete"})),
            // A turn that has not ended.
            event(20, json!({"type": "task_started"})),
            user(21, "third prompt"),
        ]);
        let prompts: Vec<&str> = activity
            .events
            .iter()
            .filter(|event| kind_name(event) == "prompt")
            .map(|event| event.timestamp.as_str())
            .collect();
        assert_eq!(prompts, [at(4), at(12), at(21)]);
        assert_eq!(
            kinds(&activity),
            ["prompt", "turnEnd", "wait", "prompt", "turnEnd", "wait", "prompt"]
        );
    }

    #[test]
    fn synthetic_thread_spawn_child_is_a_subagent() {
        let child_meta = |seconds, id: &str, parent: &str, role: Option<&str>| {
            line(
                seconds,
                "session_meta",
                json!({"id": id, "cwd": "/synthetic/project",
                    "source": {"subagent": {"thread_spawn": {
                        "parent_thread_id": parent, "depth": 1, "agent_role": role,
                        "agent_nickname": "Synthetic"}}}}),
            )
        };
        let grandchild = "00000000-0000-7000-8000-00000000cccc";
        let guardian = "00000000-0000-7000-8000-00000000dddd";
        let late = "00000000-0000-7000-8000-00000000eeee";
        let too_early = "00000000-0000-7000-8000-00000000ffff";
        let unrelated = "00000000-0000-7000-8000-000000009999";
        let parent_lines = [
            meta(0),
            event(1, json!({"type": "task_started"})),
            event(2, json!({"type": "user_message", "message": "go"})),
            script_call(3, "s1", "await tools.exec_command({cmd: \"ls\"});"),
            event(90, json!({"type": "task_complete"})),
        ];
        let child_lines = [
            child_meta(30, CHILD, THREAD, Some("explorer")),
            event(31, json!({"type": "task_started"})),
            script_call(
                32,
                "x1",
                "await tools.exec_command({cmd: \"in the child\"});",
            ),
        ];
        // A second file of the same child.
        let child_resumed = [child_meta(60, CHILD, THREAD, Some("explorer"))];
        let grandchild_lines = [child_meta(40, grandchild, CHILD, None)];
        // An internal agent names the parent in another way: not a subagent.
        let guardian_lines = [line(
            41,
            "session_meta",
            json!({"id": guardian, "parent_thread_id": THREAD,
                "source": {"subagent": {"other": "guardian"}}}),
        )];
        // A file whose first line is not a header.
        let unrelated_lines = [event(
            42,
            json!({"type": "user_message", "message": THREAD}),
        )];
        let late_lines = [child_meta(20, late, THREAD, None)];
        let early_lines = [child_meta(10, too_early, THREAD, None)];
        let root = synthetic_root(&[
            (
                &rollout_name("2026-03-01", "10-00-00", THREAD),
                &parent_lines,
            ),
            (&rollout_name("2026-03-01", "10-00-30", CHILD), &child_lines),
            (
                &rollout_name("2026-03-02", "09-00-00", CHILD),
                &child_resumed,
            ),
            (
                &rollout_name("2026-03-01", "10-00-40", grandchild),
                &grandchild_lines,
            ),
            (
                &rollout_name("2026-03-01", "10-00-41", guardian),
                &guardian_lines,
            ),
            (
                &rollout_name("2026-03-01", "10-00-42", unrelated),
                &unrelated_lines,
            ),
            // Months later, while the parent has no record then: not read.
            (&rollout_name("2026-06-15", "10-00-00", late), &late_lines),
            // The day before is read; two days before is not.
            (
                &rollout_name("2026-02-27", "10-00-00", too_early),
                &early_lines,
            ),
        ]);
        let activity = activity_under(root.path());
        assert_eq!(
            kinds(&activity),
            ["prompt", "command", "subagent", "turnEnd"]
        );
        assert_eq!(
            serde_json::to_value(&activity.events[2]).unwrap(),
            json!({"seq": 2, "timestamp": at(30), "kind": "subagent", "agentType": "explorer",
                "childSessionKey": format!("codex:{CHILD}")})
        );
        assert_eq!(activity.summary.subagents, 1);
        // The child's own commands are not the parent's.
        assert_eq!(activity.summary.commands, 1);
        // Nothing was written next to the sessions.
        let names: Vec<_> = std::fs::read_dir(root.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert_eq!(names, ["2026"]);

        // The day before the parent's first file is still read.
        let root = synthetic_root(&[
            (
                &rollout_name("2026-03-01", "10-00-00", THREAD),
                &parent_lines,
            ),
            (
                &rollout_name("2026-02-28", "23-59-59", too_early),
                &early_lines,
            ),
        ]);
        assert_eq!(activity_under(root.path()).summary.subagents, 1);

        // The parent resumed months later: a child of that day is read,
        // and so is one of the day after; two days after is not.
        let resumed = [
            line(0, "session_meta", json!({"id": THREAD, "source": "cli"})),
            event(5, json!({"type": "task_started"})),
        ];
        let after = "00000000-0000-7000-8000-00000000abcd";
        let too_late = "00000000-0000-7000-8000-00000000abce";
        let root = synthetic_root(&[
            (
                &rollout_name("2026-03-01", "10-00-00", THREAD),
                &parent_lines,
            ),
            (&rollout_name("2026-06-15", "09-00-00", THREAD), &resumed),
            (&rollout_name("2026-06-15", "10-00-00", late), &late_lines),
            (
                &rollout_name("2026-06-16", "10-00-00", after),
                &[child_meta(21, after, THREAD, None)],
            ),
            (
                &rollout_name("2026-06-17", "10-00-00", too_late),
                &[child_meta(22, too_late, THREAD, None)],
            ),
        ]);
        let keys: Vec<Value> = activity_under(root.path())
            .events
            .iter()
            .filter_map(|event| match &event.detail {
                ActivityDetail::Subagent {
                    child_session_key, ..
                } => Some(json!(child_session_key)),
                _ => None,
            })
            .collect();
        assert_eq!(
            keys,
            [
                json!(format!("codex:{late}")),
                json!(format!("codex:{after}")),
            ]
        );
    }

    /// What a spawned thread did, and one that this one spawned, is read for
    /// the review card of the first.
    #[test]
    fn synthetic_spawned_threads_are_read_for_the_card() {
        let child_meta = |seconds, id: &str, parent: &str, role: &str| {
            line(
                seconds,
                "session_meta",
                json!({"id": id, "cwd": "/synthetic/project",
                    "source": {"subagent": {"thread_spawn": {
                        "parent_thread_id": parent, "depth": 1, "agent_role": role}}}}),
            )
        };
        let grandchild = "00000000-0000-7000-8000-00000000cccc";
        let name = |time: &str, thread: &str| rollout_name("2026-03-01", time, thread);
        let run = |seconds, id: &str, command: &str| {
            function_call(seconds, "exec_command", id, json!({"cmd": command}))
        };
        let root = synthetic_root(&[
            (
                &name("10-00-00", THREAD),
                &[
                    meta(0),
                    run(1, "c1", "cargo test"),
                    exit_output(2, "c1", 0),
                    event(90, json!({"type": "task_complete"})),
                ],
            ),
            (
                &name("10-00-30", CHILD),
                &[
                    child_meta(30, CHILD, THREAD, "worker"),
                    run(31, "c2", "npm test"),
                    exit_output(32, "c2", 1),
                ],
            ),
            (
                &name("10-00-40", grandchild),
                &[
                    child_meta(40, grandchild, CHILD, "explorer"),
                    run(41, "c3", "ls"),
                ],
            ),
        ]);
        let raw = extract_under(root.path(), THREAD).unwrap();
        let found = subagents_under(root.path(), &raw);
        let found: Vec<_> = found
            .iter()
            .map(|subagent| {
                assert_eq!(
                    subagent.shown_as.as_deref(),
                    Some(format!("codex:{CHILD}").as_str())
                );
                let commands = subagent.activity.events.iter();
                let commands: Vec<_> = commands.filter_map(|event| event.call_id.clone()).collect();
                (
                    subagent.own_session.as_deref().unwrap(),
                    subagent.label.as_deref().unwrap(),
                    commands,
                )
            })
            .collect();
        assert_eq!(
            found,
            [
                (CHILD, "worker", vec!["c2".to_string()]),
                (grandchild, "explorer", vec!["c3".to_string()]),
            ]
        );
        // A thread that is gone is left out.
        std::fs::remove_file(root.path().join(name("10-00-30", CHILD))).unwrap();
        assert_eq!(subagents_under(root.path(), &raw), []);
    }

    /// Codex compressed the first file of a resumed thread and its
    /// subagent's: the timeline is the one it was.
    #[test]
    fn synthetic_compressed_files_give_the_same_timeline() {
        let first = [
            meta(0),
            event(1, json!({"type": "task_started"})),
            event(2, json!({"type": "user_message", "message": "go"})),
            script_call(3, "s1", "await tools.exec_command({cmd: \"ls\"});"),
            event(4, json!({"type": "task_complete"})),
        ];
        let resumed = [
            meta(0),
            event(60, json!({"type": "task_started"})),
            event(61, json!({"type": "user_message", "message": "go on"})),
            event(62, json!({"type": "task_complete"})),
        ];
        let child = [line(
            3,
            "session_meta",
            json!({"id": CHILD, "source": {"subagent": {"thread_spawn": {
                "parent_thread_id": THREAD, "agent_role": "explorer"}}}}),
        )];
        let first_name = rollout_name("2026-03-01", "10-00-00", THREAD);
        let child_name = rollout_name("2026-03-01", "10-00-03", CHILD);
        let root = synthetic_root(&[
            (&first_name, &first),
            (&rollout_name("2026-03-02", "10-00-00", THREAD), &resumed),
            (&child_name, &child),
        ]);
        let plain = activity_under(root.path());
        assert_eq!(plain.summary.subagents, 1);
        assert_eq!(plain.summary.commands, 1);
        assert_eq!(kinds(&plain).iter().filter(|k| **k == "prompt").count(), 2);

        rollout_file::test_support::compress_for_test(&root.path().join(&first_name));
        let compressed =
            rollout_file::test_support::compress_for_test(&root.path().join(&child_name));
        assert_eq!(activity_under(root.path()), plain);

        // Back in its plain form, with the other one not removed yet.
        std::fs::write(root.path().join(&child_name), child.concat() + "\n").unwrap();
        assert!(compressed.exists());
        assert_eq!(activity_under(root.path()), plain);
    }

    /// A child file whose name has no day that can be read is read whatever
    /// the parent's days.
    #[test]
    fn synthetic_a_child_file_without_a_day_in_its_name_is_read() {
        let child_header = line(
            5,
            "session_meta",
            json!({"id": CHILD, "source": {"subagent": {"thread_spawn": {
                "parent_thread_id": THREAD, "agent_role": "explorer"}}}}),
        );
        let root = synthetic_root(&[
            (&rollout_name("2026-03-01", "10-00-00", THREAD), &[meta(0)]),
            (
                &format!("2026/03/01/rollout-synthetic-day-{CHILD}.jsonl"),
                &[child_header],
            ),
        ]);
        let activity = activity_under(root.path());
        assert_eq!(kinds(&activity), ["subagent"]);
        assert_eq!(activity.summary.subagents, 1);
    }

    /// A rollout file named with an upper-case id is listed with the id in
    /// lower case, and found by it.
    #[test]
    fn synthetic_an_upper_case_file_name_is_found_by_its_listed_id() {
        let upper = THREAD.to_ascii_uppercase();
        let home = tempfile::tempdir().unwrap();
        let sessions = home.path().join(".codex/sessions");
        std::fs::create_dir_all(sessions.join("2026/03/01")).unwrap();
        std::fs::write(
            sessions.join(rollout_name("2026-03-01", "10-00-00", &upper)),
            meta(0) + "\n",
        )
        .unwrap();
        for prefix in [&THREAD[..8], &upper[..8], THREAD, upper.as_str()] {
            assert_eq!(thread_ids_under(home.path(), prefix), [THREAD], "{prefix}");
        }
        assert!(extract_under(&sessions, THREAD).is_ok());
        assert!(extract_under(&sessions, &upper).is_ok());

        let name = rollout_name("2026-03-01", "10-00-00", &upper);
        rollout_file::test_support::compress_for_test(&sessions.join(name));
        assert_eq!(thread_ids_under(home.path(), &THREAD[..8]), [THREAD]);
        assert!(extract_under(&sessions, THREAD).is_ok());
    }

    /// An error opening the only rollout file names the file.
    #[cfg(unix)]
    #[test]
    fn synthetic_an_open_error_names_the_file() {
        let root = tempfile::tempdir().unwrap();
        let path = root
            .path()
            .join(rollout_name("2026-03-01", "10-00-00", THREAD));
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let c_path = std::ffi::CString::new(path.to_str().unwrap()).unwrap();
        // SAFETY: a valid NUL-terminated path.
        assert_eq!(unsafe { libc::mkfifo(c_path.as_ptr(), 0o600) }, 0);
        assert_eq!(
            extract_under(root.path(), THREAD).unwrap_err(),
            format!("Failed to open {}: not a regular file", path.display())
        );
    }

    /// A FIFO named like a rollout is never opened for reading: the
    /// extractor does not block on it.
    #[cfg(unix)]
    #[test]
    fn synthetic_fifo_rollouts_are_skipped() {
        let root = synthetic_root(&[(
            &rollout_name("2026-03-01", "10-00-00", THREAD),
            &[
                meta(0),
                event(1, json!({"type": "user_message", "message": "go"})),
            ],
        )]);
        for id in [CHILD, THREAD] {
            let name = rollout_name("2026-03-01", "11-00-00", id);
            let path = root.path().join(name);
            let c_path = std::ffi::CString::new(path.to_str().unwrap()).unwrap();
            // SAFETY: a valid NUL-terminated path.
            assert_eq!(unsafe { libc::mkfifo(c_path.as_ptr(), 0o600) }, 0);
        }
        let (done, wait) = std::sync::mpsc::channel();
        let path = root.path().to_path_buf();
        std::thread::spawn(move || {
            let _ = done.send(extract_under(&path, THREAD).map(|raw| raw.events.len()));
        });
        let result = wait
            .recv_timeout(std::time::Duration::from_secs(20))
            .expect("the extractor blocked on a FIFO");
        assert_eq!(result, Ok(1));
    }

    #[test]
    fn synthetic_two_rollout_files_with_a_replayed_prefix_count_once() {
        let context = |seconds| line(seconds, "turn_context", json!({"model": "gpt-5.6-luna"}));
        let first = [
            meta(0),
            context(1),
            event(1, json!({"type": "task_started", "turn_id": "t1"})),
            event(2, json!({"type": "user_message", "message": "first"})),
            script_call(3, "s1", "await tools.exec_command({cmd: \"one\"});"),
            function_call(4, "exec_command", "c1", json!({"cmd": "two"})),
            item(
                5,
                json!({"type": "function_call_output", "call_id": "c1", "output": "x"}),
            ),
            tokens(6, 1000, 400, 100),
            event(
                7,
                json!({"type": "task_complete", "turn_id": "t1", "duration_ms": 6000}),
            ),
        ];
        // The resumed file: a new header, the old records again, then more.
        let mut second = vec![line(
            100,
            "session_meta",
            json!({"id": THREAD, "cwd": "/synthetic/resumed", "source": "cli"}),
        )];
        second.extend(first[1..].iter().cloned());
        // The same call again with another timestamp: its id is known.
        second.push(script_call(
            101,
            "s1",
            "await tools.exec_command({cmd: \"one\"});",
        ));
        second.extend([
            event(110, json!({"type": "task_started", "turn_id": "t2"})),
            event(111, json!({"type": "user_message", "message": "second"})),
            script_call(112, "s2", "await tools.exec_command({cmd: \"three\"});"),
            tokens(113, 1600, 700, 150),
            event(
                114,
                json!({"type": "task_complete", "turn_id": "t2", "duration_ms": 4000}),
            ),
        ]);
        let first_name = rollout_name("2026-03-01", "10-00-00", THREAD);
        let second_name = rollout_name("2026-03-02", "08-00-00", THREAD);
        let root = synthetic_root(&[(&first_name, &first), (&second_name, &second)]);
        let activity = activity_under(root.path());
        assert_eq!(
            kinds(&activity),
            ["prompt", "command", "command", "turnEnd", "wait", "prompt", "command", "turnEnd"]
        );
        assert_eq!(command_texts(&activity), ["one", "two", "three"]);
        assert_eq!(activity.project_path.as_deref(), Some("/synthetic/resumed"));
        assert_eq!(activity.summary.started_at, Some(at(0)));
        assert_eq!(activity.summary.ended_at, Some(at(114)));
        assert_eq!(activity.summary.active_ms, 10000);
        // The second file's totals continue the first: the session total is
        // the last total, not the sum of both files.
        let cost = activity.summary.cost.clone().unwrap();
        assert_eq!(
            (
                cost.input_tokens,
                cost.cached_input_tokens,
                cost.output_tokens,
                cost.total_tokens
            ),
            (1600, 700, 150, 1750)
        );
        let turn_tokens: Vec<u64> = activity
            .events
            .iter()
            .filter_map(|event| match &event.detail {
                ActivityDetail::TurnEnd { cost, .. } => Some(cost.as_ref().unwrap().total_tokens),
                _ => None,
            })
            .collect();
        assert_eq!(turn_tokens, [1100, 650]);

        // Two files that do not repeat each other keep their own baselines.
        let fresh = [
            line(200, "session_meta", json!({"id": THREAD, "source": "cli"})),
            context(200),
            tokens(201, 500, 0, 50),
        ];
        let root = synthetic_root(&[(&first_name, &first), (&second_name, &fresh)]);
        let cost = extract_under(root.path(), THREAD).unwrap().cost.unwrap();
        assert_eq!((cost.input_tokens, cost.total_tokens), (1500, 1650));
    }

    #[test]
    fn synthetic_malformed_lines_are_skipped() {
        let lines = [
            meta(0),
            "{\"timestamp\":\"2026-03-01T10:00:01.000Z\",\"type\":\"response_item\",\"payl"
                .to_string(),
            "not json at all".to_string(),
            String::new(),
            "[1, 2, 3]".to_string(),
            "{\"type\":\"response_item\"}".to_string(),
            // A call without a timestamp has no place in the timeline.
            json!({"type": "response_item", "payload": {"type": "function_call",
                "name": "exec_command", "call_id": "c0", "arguments": "{\"cmd\":\"lost\"}"}})
            .to_string(),
            function_call(2, "exec_command", "c1", json!({"cmd": "kept"})),
            event(3, json!({"type": "token_count", "info": null})),
            event(3, json!({"type": "token_count"})),
            item(
                3,
                json!({"type": "function_call_output", "call_id": "unknown", "output": 5}),
            ),
            item(3, json!({"type": "function_call_output"})),
            // The last line is still being written: cut JSON.
            "{\"timestamp\":\"2026-03-01T10:00:04.000Z\",\"type\":\"event_msg\",\"payload\":{\"type\":\"task_co"
                .to_string(),
        ];
        let root = tempfile::tempdir().unwrap();
        let path = root
            .path()
            .join(rollout_name("2026-03-01", "10-00-00", THREAD));
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let mut bytes = b"\xff\xfe not utf-8\n".to_vec();
        // No newline at the end.
        bytes.extend_from_slice(lines.join("\n").as_bytes());
        std::fs::write(&path, bytes).unwrap();
        let activity = activity_under(root.path());
        assert_eq!(kinds(&activity), ["command"]);
        assert_eq!(command_texts(&activity), ["kept"]);
        assert_eq!(activity.summary.cost, None);
        assert_eq!(activity.summary.ended_at, Some(at(3)));
    }

    #[test]
    fn synthetic_priced_model_gives_a_cost() {
        let context = |seconds, model: &str| line(seconds, "turn_context", json!({"model": model}));
        let turn = |start: u32| {
            [
                event(start, json!({"type": "task_started"})),
                event(start + 1, json!({"type": "user_message", "message": "go"})),
            ]
        };
        let done = |seconds| event(seconds, json!({"type": "task_complete"}));
        let mut lines = vec![meta(0), context(0, "gpt-5.6-luna")];
        lines.extend(turn(1));
        lines.extend([
            tokens(3, 1000, 200, 100),
            tokens(5, 3000, 1200, 300),
            done(6),
        ]);
        lines.extend(turn(10));
        lines.extend([tokens(12, 4000, 1200, 500), done(13)]);
        let activity = synthetic_activity(&lines);

        let price = |input, cached, output| {
            crate::session::cost::estimate_codex_cost("gpt-5.6-luna", input, cached, output)
                .unwrap()
        };
        let turn_costs: Vec<_> = activity
            .events
            .iter()
            .filter_map(|event| match &event.detail {
                ActivityDetail::TurnEnd { cost, .. } => cost.clone(),
                _ => None,
            })
            .collect();
        assert_eq!(turn_costs.len(), 2);
        assert_eq!(turn_costs[0].cost, Some(price(3000, 1200, 300)));
        assert_eq!(turn_costs[0].total_tokens, 3300);
        assert_eq!(turn_costs[1].cost, Some(price(1000, 0, 200)));
        assert_eq!(turn_costs[1].total_tokens, 1200);
        assert!(turn_costs.iter().all(|cost| cost.cost_available));
        let session = activity.summary.cost.clone().unwrap();
        // luna: $1 input, $0.10 cached input, $6 output per million tokens.
        let expected = (2800.0 * 1.0 + 1200.0 * 0.10 + 500.0 * 6.0) / 1_000_000.0;
        assert_eq!(session.cost, Some(expected));
        assert!(session.cost_available);
        assert_eq!(session.model.as_deref(), Some("gpt-5.6-luna"));
        assert_eq!(
            (
                session.input_tokens,
                session.cached_input_tokens,
                session.output_tokens,
                session.total_tokens
            ),
            (4000, 1200, 500, 4500)
        );

        // A second model without a price: tokens of both, no cost at all.
        lines.push(context(20, "synthetic-model-without-a-price"));
        lines.extend(turn(21));
        lines.extend([tokens(23, 4100, 1200, 510), done(24)]);
        let activity = synthetic_activity(&lines);
        let session = activity.summary.cost.clone().unwrap();
        assert_eq!((session.cost, session.cost_available), (None, false));
        assert_eq!(session.total_tokens, 4610);
        // The model with the most tokens (4500 against 110).
        assert_eq!(session.model.as_deref(), Some("gpt-5.6-luna"));
        match &activity.events.last().unwrap().detail {
            ActivityDetail::TurnEnd {
                cost: Some(cost), ..
            } => {
                assert_eq!((cost.cost, cost.total_tokens), (None, 110));
                assert_eq!(
                    cost.model.as_deref(),
                    Some("synthetic-model-without-a-price")
                );
            }
            other => panic!("{other:?}"),
        }
        // The earlier turns keep their price.
        match &activity.events[1].detail {
            ActivityDetail::TurnEnd {
                cost: Some(cost), ..
            } => assert!(cost.cost_available),
            other => panic!("{other:?}"),
        }
    }
}
