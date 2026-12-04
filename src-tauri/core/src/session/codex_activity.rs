//! Codex half of the activity timeline: reads the rollout files of one
//! thread and returns the facts `activity::assemble` turns into the
//! timeline.
//!
//! See the contract in `session/activity.rs`.
//!
//! # What is read
//!
//! Every rollout file of the thread (`rollout-<time>-<thread id>.jsonl`
//! anywhere under the sessions root), in path order, one line at a time. A
//! line that is not JSON is skipped. A thread without a rollout file is an
//! error, not an empty timeline.
//!
//! - **Prompt**: `event_msg` `user_message`, or `event_msg` `item_completed`
//!   with a `UserMessage` item. A turn that has both for one prompt gives
//!   one event. A turn with neither falls back to the `response_item` user
//!   messages that `codex.rs` accepts as a session title.
//! - **Command**: `function_call` `exec_command` / `shell` /
//!   `shell_command` / `container.exec`, and every `tools.exec_command(...)`
//!   call site of a code-mode `exec` script, in script order.
//!   `write_stdin` is not a command.
//! - **File edit**: `apply_patch` (a tool call of its own, or
//!   `tools.apply_patch("...")` in a script), one event per file header of
//!   the patch.
//! - **Question**: `request_user_input`, closed by the output of its call.
//! - **Turn end**: `task_complete` / `turn_aborted`, with the recorded
//!   `duration_ms`, or else the time since the turn's `task_started`. A
//!   turn that was rolled back later (`thread_rolled_back`) stays in the
//!   timeline: its commands did run.
//! - **Subagent**: other threads whose first line (`session_meta`) names
//!   this thread as `source.subagent.thread_spawn.parent_thread_id`.
//!
//! # Scripts
//!
//! Code mode records one `exec` call whose input is JavaScript. The script
//! is not run: [`exec_script_calls`] reads it as tokens, so text inside a
//! string or a comment is never a call. A command's text is reported only
//! when `cmd` is one plain string literal; otherwise the event has no text.
//! One script has one output record, so its commands have no result, no
//! duration and no status.
//!
//! # Several rollout files
//!
//! A resumed thread can have more than one file, and a later file can
//! repeat the start of an earlier one. A line that an earlier file already
//! held is not counted again, and a tool call id is counted once. Token
//! totals are cumulative per file; they are turned into differences per
//! file, as `codex_archive` does.

use super::activity::{ActivityCost, ActivityStatus, FileOp, RawActivity, RawEvent, RawKind};
use super::codex_archive::CodexTokenUsage;
use super::source::{SessionIdentity, SessionProvider};
use serde_json::Value;
use std::collections::hash_map::DefaultHasher;
use std::collections::{HashMap, HashSet};
use std::fs::File;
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
        &super::codex_archive::default_sessions_root(home),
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
    let mut all = super::codex::collect_rollout_paths(sessions_root);
    all.sort();
    let suffix = format!("-{thread_id}.jsonl");
    let (own, others): (Vec<PathBuf>, Vec<PathBuf>) = all
        .into_iter()
        .partition(|path| file_name(path).is_some_and(|name| name.ends_with(&suffix)));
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
            Err(error) => last_error = Some(error.to_string()),
        }
    }
    if !read_any {
        return Err(last_error.unwrap_or_else(not_found));
    }

    let mut raw = extractor.finish();
    raw.events
        .extend(child_thread_events(&others, thread_id, earliest_day(&own)));
    Ok(raw)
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
}

/// Token usage per model, in the order the models were first seen.
#[derive(Default)]
struct Usage {
    per_model: Vec<(String, CodexTokenUsage)>,
    /// Model of the last usage that was added.
    last_model: String,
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
        self.last_model = model.to_string();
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
            let price = super::cost::estimate_codex_cost(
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
            model: Some(self.last_model.clone()).filter(|model| !model.is_empty()),
            input_tokens: total.input_tokens,
            cached_input_tokens: total.cached_input_tokens,
            output_tokens: total.output_tokens,
            reasoning_output_tokens: total.reasoning_output_tokens,
            total_tokens: total.total_tokens,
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

#[derive(Default)]
struct Extractor {
    /// `None`: an event that was taken back.
    events: Vec<Option<RawEvent>>,
    session_cwd: Option<String>,
    turn_cwd: Option<String>,
    first: Option<(i64, String)>,
    last: Option<(i64, String)>,
    /// Model of the latest `turn_context`.
    model: String,
    turn: Turn,
    seen_calls: HashSet<String>,
    open_calls: HashMap<String, OpenCall>,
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
        let mut reader = BufReader::new(File::open(path)?);
        self.stream_total = CodexTokenUsage::default();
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
        Ok(())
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
                }
            }
            Some("turn_context") => {
                if let Some(model) = payload.get("model").and_then(Value::as_str) {
                    self.model = model.to_string();
                }
                if self.turn_cwd.is_none() {
                    self.turn_cwd = non_empty_str(payload.get("cwd")).map(str::to_string);
                }
            }
            Some("event_msg") if payload_type == Some("token_count") => {
                self.token_count(timestamp, payload);
            }
            // An event needs the time it happened at.
            _ if repeated || timestamp.is_empty() => {}
            Some("event_msg") => match payload_type {
                Some("task_started" | "turn_started") => {
                    self.flush_fallback_prompts();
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
                Some("task_complete" | "turn_complete" | "turn_aborted") => {
                    self.end_turn(timestamp, payload);
                }
                _ => {}
            },
            Some("response_item") => match payload_type {
                Some("message") => {
                    let is_prompt = super::codex::response_item_message_text(payload).is_some_and(
                        |(role, text, title_candidate)| {
                            role == "user"
                                && title_candidate
                                && !crate::session::parser::is_system_content(&text)
                        },
                    );
                    if is_prompt {
                        self.turn.fallback_prompts.push(timestamp.to_string());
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

    fn end_turn(&mut self, timestamp: &str, payload: &Value) {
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
            RawKind::TurnEnd { duration_ms, cost },
        ));
        self.turn = Turn::default();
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
                let calls = exec_script_calls(body.and_then(Value::as_str).unwrap_or_default());
                let alone = calls.len() == 1;
                let mut question = None;
                for call in calls {
                    match call {
                        ScriptCall::Command(text) => {
                            self.push(event(command("exec_command", text.unwrap_or_default())));
                        }
                        ScriptCall::Patch(patch) => {
                            // A patch that is not a literal names no file.
                            for edit in patch_files(patch.as_deref().unwrap_or_default()) {
                                self.push(event(edit));
                            }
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
                let indices = patch_files(patch)
                    .into_iter()
                    .map(|edit| self.push(event(edit)))
                    .collect();
                Some(OpenCall::Patch(indices))
            }
            "exec_command" | "shell" | "shell_command" | "container.exec" => {
                let arguments = json_arguments(body).unwrap_or(Value::Null);
                let argv: Option<Vec<&str>> = arguments
                    .get("command")
                    .and_then(Value::as_array)
                    .and_then(|items| items.iter().map(Value::as_str).collect());
                match argv.as_deref() {
                    // The old way to patch: `["apply_patch", "<patch>"]`.
                    Some(["apply_patch", patch]) => {
                        let indices = patch_files(patch)
                            .into_iter()
                            .map(|edit| self.push(event(edit)))
                            .collect();
                        Some(OpenCall::Patch(indices))
                    }
                    _ => {
                        let text = non_empty_str(arguments.get("cmd"))
                            .or_else(|| non_empty_str(arguments.get("command")))
                            .map(str::to_string)
                            .or_else(|| argv.as_deref().map(argv_text))
                            .unwrap_or_default();
                        Some(OpenCall::Command(self.push(event(command(name, text)))))
                    }
                }
            }
            "request_user_input" => {
                let index = self.push(event(RawKind::Question { ended_at: None }));
                Some(OpenCall::Question { index, alone: true })
            }
            _ => None,
        };
        if let (Some(id), Some(open)) = (call_id, open) {
            self.open_calls.insert(id, open);
        }
    }

    fn tool_output(&mut self, timestamp: &str, payload: &Value) {
        let Some(open) = non_empty_str(payload.get("call_id"))
            .and_then(|call_id| self.open_calls.remove(call_id))
        else {
            return;
        };
        let result = exit_status(payload.get("output"));
        match open {
            OpenCall::Command(index) => {
                if let Some(RawKind::Command {
                    ended_at, status, ..
                }) = self.kind_mut(index)
                {
                    *ended_at = Some(timestamp.to_string());
                    *status = result;
                }
            }
            OpenCall::Patch(indices) => {
                for index in indices {
                    if let Some(RawKind::FileEdit { status, .. }) = self.kind_mut(index) {
                        *status = result;
                    }
                }
            }
            OpenCall::Question { index, alone: true } => {
                if let Some(RawKind::Question { ended_at }) = self.kind_mut(index) {
                    *ended_at = Some(timestamp.to_string());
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

    fn kind_mut(&mut self, index: usize) -> Option<&mut RawKind> {
        self.events
            .get_mut(index)?
            .as_mut()
            .map(|event| &mut event.kind)
    }

    fn finish(mut self) -> RawActivity {
        self.flush_fallback_prompts();
        RawActivity {
            project_path: self.session_cwd.or(self.turn_cwd),
            started_at: self.first.map(|(_, timestamp)| timestamp),
            ended_at: self.last.map(|(_, timestamp)| timestamp),
            events: self.events.into_iter().flatten().collect(),
            cost: self.session_usage.cost(),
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

fn command(tool: &str, text: String) -> RawKind {
    RawKind::Command {
        tool: tool.to_string(),
        text,
        ended_at: None,
        duration_ms: None,
        status: None,
    }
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

/// The result of a call whose output is `{"output": ..., "metadata":
/// {"exit_code": N}}` (an object, or that object as a string). Any other
/// output says nothing about the result.
fn exit_status(output: Option<&Value>) -> Option<ActivityStatus> {
    let parsed;
    let object = match output? {
        Value::String(text) => {
            parsed = serde_json::from_str::<Value>(text).ok()?;
            &parsed
        }
        other => other,
    };
    let code = object.pointer("/metadata/exit_code")?.as_i64()?;
    Some(if code == 0 {
        ActivityStatus::Ok
    } else {
        ActivityStatus::Error
    })
}

// ── Patches ─────────────────────────────────────────────────────────

/// One `FileEdit` for each file header of an `apply_patch` patch. Content
/// lines of a patch start with `+`, `-`, a space or `@@`, so a line that
/// starts with `*** Add File: ` is always a header.
fn patch_files(patch: &str) -> Vec<RawKind> {
    let mut edits: Vec<RawKind> = Vec::new();
    // Whether the last header was `Update File` and may still be moved.
    let mut can_move = false;
    for line in patch.lines() {
        let line = line.trim_end();
        let header = [
            ("*** Add File: ", FileOp::Add),
            ("*** Update File: ", FileOp::Edit),
            ("*** Delete File: ", FileOp::Delete),
        ]
        .into_iter()
        .find_map(|(prefix, op)| Some((op, line.strip_prefix(prefix)?.trim())));
        if let Some((op, path)) = header {
            can_move = op == FileOp::Edit && !path.is_empty();
            if !path.is_empty() {
                edits.push(RawKind::FileEdit {
                    tool: "apply_patch".to_string(),
                    op,
                    path: path.to_string(),
                    from_path: None,
                    status: None,
                });
            }
        } else if let Some(target) = line.strip_prefix("*** Move to: ").map(str::trim) {
            if let (
                true,
                false,
                Some(RawKind::FileEdit {
                    op,
                    path,
                    from_path,
                    ..
                }),
            ) = (can_move, target.is_empty(), edits.last_mut())
            {
                *op = FileOp::Move;
                *from_path = Some(std::mem::replace(path, target.to_string()));
            }
            can_move = false;
        }
    }
    edits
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
fn exec_script_calls(script: &str) -> Vec<ScriptCall> {
    let mut lexer = Lexer {
        chars: script.chars().collect(),
        pos: 0,
        tokens: Vec::new(),
        failed: false,
    };
    lexer.code(false);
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
        calls.push(call);
    }
    if lexer.failed {
        for call in &mut calls {
            match call {
                ScriptCall::Command(text) | ScriptCall::Patch(text) => *text = None,
                ScriptCall::Question => {}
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
struct Lexer {
    chars: Vec<char>,
    pos: usize,
    tokens: Vec<Token>,
    /// The input ended inside a string, a template or a comment.
    failed: bool,
}

/// After these words a `/` starts a regular expression, not a division.
const REGEX_AFTER_WORDS: &[&str] = &[
    "return",
    "typeof",
    "case",
    "in",
    "of",
    "delete",
    "void",
    "throw",
    "new",
    "await",
    "yield",
    "instanceof",
    "do",
    "else",
];

fn is_ident_start(c: char) -> bool {
    c == '_' || c == '$' || c.is_alphabetic()
}

fn is_ident_part(c: char) -> bool {
    c == '_' || c == '$' || c.is_alphanumeric()
}

impl Lexer {
    fn peek(&self, ahead: usize) -> Option<char> {
        self.chars.get(self.pos + ahead).copied()
    }

    /// Reads code. Inside `${ }` of a template, returns after the `}` that
    /// closes it.
    fn code(&mut self, in_template: bool) {
        let mut braces = 0usize;
        while let Some(c) = self.peek(0) {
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
                '/' if self.regex_can_start() && self.regex() => {}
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
                    self.tokens.push(Token::Ident(word));
                }
                _ if c.is_ascii_digit() => {
                    while self.peek(0).is_some_and(|c| is_ident_part(c) || c == '.') {
                        self.pos += 1;
                    }
                    self.tokens.push(Token::Other);
                }
                _ => {
                    match c {
                        '{' => braces += 1,
                        '}' => braces = braces.saturating_sub(1),
                        _ => {}
                    }
                    self.pos += 1;
                    self.tokens.push(Token::Punct(c));
                }
            }
        }
        if in_template {
            self.failed = true;
        }
    }

    /// Whether a `/` here can start a regular expression: after an operator
    /// or at the start, not after a value.
    fn regex_can_start(&self) -> bool {
        match self.tokens.last() {
            None => true,
            Some(Token::Punct(c)) => !matches!(c, ')' | ']' | '}'),
            Some(Token::Ident(word)) => REGEX_AFTER_WORDS.contains(&word.as_str()),
            Some(_) => false,
        }
    }

    /// Reads a regular expression literal. False (and nothing consumed)
    /// when the line has no closing `/`: then the `/` is a division.
    fn regex(&mut self) -> bool {
        let mut pos = self.pos + 1;
        let mut in_class = false;
        loop {
            match self.chars.get(pos).copied() {
                None | Some('\n') => return false,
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
        self.pos = pos;
        self.tokens.push(Token::Other);
        true
    }

    /// Reads a `'...'` or `"..."` literal.
    fn string(&mut self, quote: char) {
        self.pos += 1;
        let mut text = Some(String::new());
        loop {
            match self.peek(0) {
                None | Some('\n') => {
                    self.failed = true;
                    self.tokens.push(Token::Other);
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
        self.tokens.push(text.map_or(Token::Other, Token::Str));
    }

    /// Reads a template literal. Without `${}` it is a string; with, its
    /// expressions are read as code between two template tokens.
    fn template(&mut self) {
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
                        self.tokens.push(Token::TemplateOpen);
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
            self.tokens.push(Token::TemplateClose);
        } else if self.failed {
            self.tokens.push(Token::Other);
        } else {
            self.tokens.push(text.map_or(Token::Other, Token::Str));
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

/// The day of the thread's first rollout file, when every name has one.
fn earliest_day(own: &[PathBuf]) -> Option<chrono::NaiveDate> {
    own.iter()
        .map(|path| rollout_day(path))
        .collect::<Option<Vec<_>>>()?
        .into_iter()
        .min()
}

/// One `Subagent` event for each thread that `thread_id` spawned.
///
/// The parent is named only in the first line of the child's rollout file,
/// so the first line of the other rollout files is read. Files named for a
/// day more than one day before the thread's first file are left out: a
/// child is created after its parent (the one day covers a clock change).
/// Nothing is written and nothing after the first line is read, so the
/// event has no end, no status and no description.
fn child_thread_events(
    others: &[PathBuf],
    thread_id: &str,
    parent_day: Option<chrono::NaiveDate>,
) -> Vec<RawEvent> {
    let first_day = parent_day.and_then(|day| day.pred_opt());
    // Child id, timestamp, role.
    let mut children: Vec<(String, String, Option<String>)> = Vec::new();
    for path in others {
        if let (Some(first_day), Some(day)) = (first_day, rollout_day(path)) {
            if day < first_day {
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
    BufReader::new(File::open(path).ok()?)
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
        assemble, ActivityDetail, ActivityEvent, SessionActivity, WaitReason,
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
                ActivityDetail::Command { command, .. } => Some(command.clone().unwrap()),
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

        // Commands: every `tools.exec_command`, and no `write_stdin`.
        let commands = expected["commands"].as_u64().unwrap();
        assert_eq!(commands, scripts["exec_command"].as_u64().unwrap());
        assert!(scripts["write_stdin"].as_u64().unwrap() > 0);
        assert_eq!(count(&activity, "command"), commands);
        assert_eq!(u64::from(activity.summary.commands), commands);
        let texts: Vec<String> = expected["commandTexts"]
            .as_array()
            .unwrap()
            .iter()
            .map(|text| text.as_str().unwrap().to_string())
            .collect();
        assert_eq!(texts.len() as u64, commands);
        assert_eq!(command_texts(&activity), texts);
        let mut command_records: Vec<&str> = Vec::new();
        for event in &activity.events {
            if let ActivityDetail::Command {
                tool,
                truncated,
                duration_ms,
                status,
                ..
            } = &event.detail
            {
                assert_eq!(tool, "exec_command");
                assert!(!truncated);
                // One script, one output: no result for a single command.
                assert_eq!((*duration_ms, *status), (None, None));
                command_records.push(event.call_id.as_deref().unwrap());
            }
        }
        command_records.dedup();
        assert_eq!(
            command_records.len() as u64,
            expected["commandRecords"].as_u64().unwrap()
        );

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
        assert_eq!(cost.model.as_deref(), expected["model"].as_str());
        assert_eq!(expected["modelHasPrice"], false);
        assert!(crate::session::cost::get_codex_pricing(cost.model.as_deref().unwrap()).is_none());
        assert_eq!((cost.cost, cost.cost_available), (None, false));
        match &last.detail {
            ActivityDetail::TurnEnd {
                duration_ms,
                cost: turn_cost,
            } => {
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
            // Not commands.
            function_call(
                11,
                "write_stdin",
                "c6",
                json!({"session_id": 1, "chars": "y\n"}),
            ),
            function_call(12, "update_plan", "c7", json!({})),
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
                    "command": "", "callId": "c5"},
            ])
        );
        assert_eq!(activity.project_path.as_deref(), Some("/synthetic/project"));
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
            .map(|edit| match edit {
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
                "command": "touch probe2.txt", "callId": "s1"}])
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
            json!({"seq": 1, "timestamp": at(9), "kind": "turnEnd", "durationMs": 8000})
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
            // Spawned after a resume, months later.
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
            ["prompt", "command", "subagent", "subagent", "turnEnd"]
        );
        assert_eq!(
            serde_json::to_value(&activity.events[2..4]).unwrap(),
            json!([
                {"seq": 2, "timestamp": at(20), "kind": "subagent",
                    "childSessionKey": format!("codex:{late}")},
                {"seq": 3, "timestamp": at(30), "kind": "subagent", "agentType": "explorer",
                    "childSessionKey": format!("codex:{CHILD}")},
            ])
        );
        assert_eq!(activity.summary.subagents, 2);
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
        assert_eq!(
            session.model.as_deref(),
            Some("synthetic-model-without-a-price")
        );
        match &activity.events.last().unwrap().detail {
            ActivityDetail::TurnEnd {
                cost: Some(cost), ..
            } => {
                assert_eq!((cost.cost, cost.total_tokens), (None, 110));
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
