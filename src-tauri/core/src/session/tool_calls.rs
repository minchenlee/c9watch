//! Tool calls of a conversation as structured facts, so every client reads
//! them the same way instead of parsing the row text again.
//!
//! The adapters write a tool use as `[{tool}] {id} - {input}` (Claude Code,
//! Codex) or `{tool} {input}` (Pi, OpenCode), and a result as its text
//! (Claude Code, with `toolUseId` and `isError` beside it) or as
//! `[Result] {id}: {output}` (Codex). [`annotate`] reads those rows once and
//! adds, to each tool use, its tool, id, input, kind, the paths it changes,
//! whether it failed and the result it pairs with; to each result, its call
//! and its output without the wrapper.
//!
//! A result pairs with its call by id where both have one, else with the
//! earliest call of the same run of tool rows that has no result yet
//! (agents answer calls in order). A result that matches no call has no
//! `pairKey`.

use super::conversation::ConversationMessage;
use super::MessageType;
use regex::Regex;
use serde::Serialize;
use serde_json::value::RawValue;
use serde_json::Value;
use std::collections::HashMap;
use std::sync::LazyLock;

/// What kind of work a call does, from its tool name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ToolKind {
    Command,
    Edit,
    Write,
    Patch,
    Read,
    Search,
    Plan,
    Agent,
    Fetch,
    WebSearch,
    Mcp,
    Other,
}

/// `mcp__{server}__{tool}`, split.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct McpTool {
    pub server: String,
    pub tool: String,
}

/// A tool use row, read.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolCall {
    /// The tool name as recorded (`Bash`, `mcp__github__create_pull_request`).
    /// Empty when the row names none.
    pub name: String,
    /// The call's id, when the record has one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub call_id: Option<String>,
    /// The input: JSON as recorded (key order kept) when it is JSON, else
    /// its text, else null. Left out in the compact form ([`compact`]) when
    /// `inputOffset` gives it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub input: Option<Box<RawValue>>,
    /// Where the input starts in `content`, in UTF-16 code units (a
    /// JavaScript string index): `content.slice(inputOffset)` is the input
    /// text. Left out when the content does not end with it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub input_offset: Option<usize>,
    /// The input text is JSON (parse it after trimming).
    #[serde(skip_serializing_if = "is_false")]
    pub input_json: bool,
    pub kind: ToolKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mcp: Option<McpTool>,
    /// Command calls: the command that ran (`bash -lc` unwrapped).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    /// Edit, write and patch calls: the files the call changes.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub paths: Vec<String>,
    /// The same on the result row this call pairs with.
    pub pair_key: String,
    /// A result row pairs with this call.
    pub answered: bool,
    /// The result says the call failed: marked as an error, a Pi
    /// `{tool} failed:` result, or a command that exited non-zero.
    #[serde(skip_serializing_if = "is_false")]
    pub failed: bool,
    /// Command calls: the exit code the result records.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i64>,
}

/// A tool result row, read.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolResultFacts {
    /// The id of the call it answers, when the record has one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub call_id: Option<String>,
    /// The `pairKey` of the call it pairs with; left out when it pairs
    /// with none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pair_key: Option<String>,
    /// Marked as an error (`isError`, or Codex `[Error]`).
    #[serde(skip_serializing_if = "is_false")]
    pub is_error: bool,
    /// The output without its wrapper (`[Result] id:`, Codex's JSON
    /// envelope of a command). Left out when it is the row's content, and
    /// in the compact form when `outputOffset` gives it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output: Option<String>,
    /// Where the output starts in `content`, in UTF-16 code units, when it
    /// is the end of the content (`[Result] id: ` stripped).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output_offset: Option<usize>,
}

fn is_false(value: &bool) -> bool {
    !*value
}

// ── Parsing rows ──────────────────────────────────────────────────────

// Prefixes only: the rest of the row (megabytes of base64, for an image
// result) is taken from where the match ends, never captured.
static BRACKETED_USE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\[([^\]\n]+)\] (\S+) - ").expect("regex"));
static PLAIN_NAME: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[A-Za-z0-9_.:/-]+").expect("regex"));
static BRACKETED_RESULT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\[(Result|Error)\] (\S+): ").expect("regex"));
static PATCH_FILE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\*\*\* (?:Update|Add|Delete) File: (.+)$|^\+\+\+ (?:b/)?(.+)$").expect("regex")
});
static EXITED: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"Process exited with code (-?\d+)").expect("regex"));
static EXIT_CODE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^Exit code:? (-?\d+)").expect("regex"));
static MCP: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?s)^mcp__(.+?)__(.+)$").expect("regex"));
static SHELL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(ba|z)?sh$").expect("regex"));
static SHELL_FLAG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^-\w*c$").expect("regex"));

/// The input as JSON when it is JSON, else as its text.
enum Input {
    None,
    Json(Box<RawValue>, Value),
    Text(String),
}

impl Input {
    fn parse(text: Option<&str>) -> Self {
        let Some(text) = text else {
            return Input::None;
        };
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return Input::None;
        }
        if trimmed.starts_with('{') || trimmed.starts_with('[') {
            if let (Ok(raw), Ok(value)) = (
                RawValue::from_string(trimmed.to_owned()),
                serde_json::from_str::<Value>(trimmed),
            ) {
                return Input::Json(raw, value);
            }
        }
        Input::Text(text.to_owned())
    }

    fn raw(&self) -> Box<RawValue> {
        match self {
            Input::None => RawValue::from_string("null".into()).expect("null"),
            Input::Json(raw, _) => raw.clone(),
            Input::Text(text) => serde_json::value::to_raw_value(text).expect("string"),
        }
    }

    fn field(&self, key: &str) -> &str {
        match self {
            Input::Json(_, Value::Object(map)) => {
                map.get(key).and_then(Value::as_str).unwrap_or("")
            }
            _ => "",
        }
    }
}

struct ParsedUse {
    tool: String,
    id: Option<String>,
    input: Input,
    /// Byte offset in the content where the input text starts.
    input_start: Option<usize>,
}

struct ParsedResult {
    id: Option<String>,
    /// Byte offset in the content where the result text starts (after a
    /// `[Result] id: ` prefix). The text is not copied: results can be
    /// megabytes (Codex image generations).
    start: usize,
    is_error: bool,
}

fn own_id(message: &ConversationMessage) -> Option<String> {
    message.tool_use_id.clone().filter(|id| !id.is_empty())
}

fn parse_use(message: &ConversationMessage) -> ParsedUse {
    let content = message.content.as_str();
    let own = own_id(message);
    if let Some(caps) = BRACKETED_USE.captures(content) {
        let id = own.or_else(|| Some(caps[2].to_owned()).filter(|id| id != "unknown"));
        let start = caps.get(0).map_or(0, |m| m.end());
        return ParsedUse {
            tool: caps[1].to_owned(),
            id,
            input: Input::parse(Some(&content[start..])),
            input_start: Some(start),
        };
    }
    // `{tool}` alone, or `{tool}` and whitespace before the input.
    let lead = content.len() - content.trim_start().len();
    let trimmed = content.trim();
    if let Some(name) = PLAIN_NAME.find(trimmed) {
        let rest = &trimmed[name.end()..];
        let input = rest.trim_start();
        if rest.is_empty() || input.len() < rest.len() {
            let start = lead + trimmed.len() - input.len();
            return ParsedUse {
                tool: name.as_str().to_owned(),
                id: own,
                input: Input::parse((!rest.is_empty()).then_some(input)),
                input_start: (!rest.is_empty()).then_some(start),
            };
        }
    }
    ParsedUse {
        tool: String::new(),
        id: own,
        input: if content.trim().is_empty() {
            Input::None
        } else {
            Input::Text(content.to_owned())
        },
        input_start: Some(0),
    }
}

fn parse_result(message: &ConversationMessage) -> ParsedResult {
    let content = message.content.as_str();
    if let Some(id) = own_id(message) {
        return ParsedResult {
            id: Some(id),
            start: 0,
            is_error: message.is_error,
        };
    }
    if let Some(caps) = BRACKETED_RESULT.captures(content) {
        return ParsedResult {
            id: Some(caps[2].to_owned()).filter(|id| id != "unknown"),
            start: caps.get(0).map_or(0, |m| m.end()),
            is_error: &caps[1] == "Error" || message.is_error,
        };
    }
    ParsedResult {
        id: None,
        start: 0,
        is_error: message.is_error,
    }
}

/// `byte` (a char boundary of `text`) as a UTF-16 index.
fn utf16_index(text: &str, byte: usize) -> usize {
    text[..byte].encode_utf16().count()
}

/// The UTF-16 offset of the input in `content`, when the content from
/// there on is exactly the input (its text, or its JSON once trimmed).
fn input_offset(content: &str, parsed: &ParsedUse) -> Option<usize> {
    let start = parsed.input_start?;
    let rest = content.get(start..)?;
    let exact = match &parsed.input {
        Input::None => false,
        Input::Json(raw, _) => rest.trim() == raw.get(),
        Input::Text(text) => rest == text,
    };
    exact.then(|| utf16_index(content, start))
}

// ── Facts of one call ─────────────────────────────────────────────────

/// The kind of a tool, by name.
pub fn tool_kind(tool: &str) -> ToolKind {
    match tool {
        "Bash" | "BashOutput" | "exec_command" | "shell" | "local_shell" | "container.exec"
        | "bash" | "run_terminal_cmd" | "write_stdin" => ToolKind::Command,
        "Edit" | "MultiEdit" | "edit" | "str_replace_based_edit_tool" | "replace" => ToolKind::Edit,
        "Write" | "write" | "create_file" | "write_file" => ToolKind::Write,
        "apply_patch" | "patch" => ToolKind::Patch,
        "Read" | "read" | "read_file" | "view" | "NotebookRead" => ToolKind::Read,
        "Grep" | "Glob" | "grep" | "glob" | "find" | "search_files" | "LS" | "list_dir" => {
            ToolKind::Search
        }
        "TodoWrite" | "update_plan" | "todowrite" | "todo_write" => ToolKind::Plan,
        "Task" | "Agent" | "task" | "spawn_agent" => ToolKind::Agent,
        "WebFetch" | "webfetch" | "fetch" => ToolKind::Fetch,
        "WebSearch" | "web_search" | "websearch" => ToolKind::WebSearch,
        _ if MCP.is_match(tool) => ToolKind::Mcp,
        _ => ToolKind::Other,
    }
}

fn mcp_parts(tool: &str) -> Option<McpTool> {
    let caps = MCP.captures(tool)?;
    Some(McpTool {
        server: caps[1].to_owned(),
        tool: caps[2].to_owned(),
    })
}

fn first_line(text: &str) -> &str {
    text.split('\n')
        .find(|line| !line.trim().is_empty())
        .unwrap_or("")
        .trim()
}

fn command_of(input: &Input) -> String {
    let value = match input {
        Input::Text(text) => return text.clone(),
        Input::Json(_, Value::Object(map)) => map.get("command").or_else(|| map.get("cmd")),
        _ => None,
    };
    match value {
        Some(Value::String(command)) => command.clone(),
        Some(Value::Array(parts)) => {
            let parts: Vec<&str> = parts.iter().filter_map(Value::as_str).collect();
            // `["bash", "-lc", "npm test"]`: the script is what ran.
            if parts.len() >= 3
                && SHELL.is_match(parts[0].rsplit('/').next().unwrap_or(""))
                && SHELL_FLAG.is_match(parts[1])
            {
                return parts[2..].join(" ");
            }
            parts.join(" ")
        }
        _ => String::new(),
    }
}

fn path_of(input: &Input) -> String {
    match input {
        Input::Text(text) => first_line(text).to_owned(),
        Input::Json(..) => [
            "file_path",
            "path",
            "filePath",
            "notebook_path",
            "target_file",
        ]
        .iter()
        .map(|key| input.field(key))
        .find(|path| !path.is_empty())
        .unwrap_or("")
        .to_owned(),
        Input::None => String::new(),
    }
}

/// The files an `apply_patch` (or unified diff) names, in order.
pub fn patch_files(patch: &str) -> Vec<String> {
    let mut files: Vec<String> = Vec::new();
    for line in patch.split('\n') {
        let Some(caps) = PATCH_FILE.captures(line) else {
            continue;
        };
        let path = caps
            .get(1)
            .or_else(|| caps.get(2))
            .map_or("", |m| m.as_str().trim());
        if path != "/dev/null" && !files.iter().any(|f| f == path) {
            files.push(path.to_owned());
        }
    }
    files
}

fn patch_text(input: &Input) -> &str {
    match input {
        Input::Text(text) => text,
        _ => Some(input.field("input"))
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| input.field("patch")),
    }
}

fn changed_paths(kind: ToolKind, input: &Input) -> Vec<String> {
    match kind {
        ToolKind::Edit | ToolKind::Write => {
            let path = path_of(input);
            if path.is_empty() {
                Vec::new()
            } else {
                vec![path]
            }
        }
        ToolKind::Patch => patch_files(patch_text(input)),
        _ => Vec::new(),
    }
}

/// A command's output: Codex's JSON (`{"output": …, "metadata":
/// {"exit_code": …}}`) unwrapped, and the exit code it records.
fn command_output(text: &str) -> (Option<String>, Option<i64>) {
    let trimmed = text.trim();
    if trimmed.starts_with('{') {
        if let Ok(Value::Object(parsed)) = serde_json::from_str::<Value>(trimmed) {
            if let Some(Value::String(output)) = parsed.get("output") {
                let code = parsed
                    .get("metadata")
                    .and_then(|m| m.get("exit_code"))
                    .and_then(|c| c.as_i64().or_else(|| c.as_f64().map(|f| f as i64)));
                return (Some(output.clone()), code);
            }
        }
    }
    let code = EXITED
        .captures(text)
        .or_else(|| EXIT_CODE.captures(text))
        .and_then(|caps| caps[1].parse().ok());
    (None, code)
}

// ── The whole conversation ────────────────────────────────────────────

fn is_tool_row(message: &ConversationMessage) -> bool {
    matches!(
        message.message_type,
        MessageType::ToolUse | MessageType::ToolResult
    )
}

/// Adds `tool_call` to every tool use row and `tool_result` to every tool
/// result row of `messages`, read as one conversation in order.
pub fn annotate(messages: &mut [ConversationMessage]) {
    let uses: Vec<Option<ParsedUse>> = messages
        .iter()
        .map(|m| (m.message_type == MessageType::ToolUse).then(|| parse_use(m)))
        .collect();
    let mut results: Vec<Option<ParsedResult>> = messages
        .iter()
        .map(|m| (m.message_type == MessageType::ToolResult).then(|| parse_result(m)))
        .collect();

    // Pair results with calls.
    let mut result_for: HashMap<usize, usize> = HashMap::new();
    let mut call_for: HashMap<usize, usize> = HashMap::new();
    let mut call_by_id: HashMap<&str, usize> = HashMap::new();
    let mut waiting: Vec<usize> = Vec::new();
    for (i, message) in messages.iter().enumerate() {
        if !is_tool_row(message) {
            waiting.clear();
            continue;
        }
        if let Some(parsed) = &uses[i] {
            if let Some(id) = parsed.id.as_deref() {
                call_by_id.entry(id).or_insert(i);
            }
            waiting.push(i);
            continue;
        }
        let Some(result) = &results[i] else {
            continue;
        };
        let call = match result.id.as_deref() {
            Some(id) => call_by_id
                .get(id)
                .copied()
                .filter(|call| !result_for.contains_key(call)),
            None => waiting
                .iter()
                .copied()
                .find(|c| {
                    !result_for.contains_key(c) && uses[*c].as_ref().is_some_and(|u| u.id.is_none())
                })
                .or_else(|| {
                    waiting
                        .iter()
                        .copied()
                        .find(|c| !result_for.contains_key(c))
                }),
        };
        if let Some(call) = call {
            result_for.insert(call, i);
            call_for.insert(i, call);
            waiting.retain(|c| *c != call);
        }
    }

    let mut calls: HashMap<usize, ToolCall> = HashMap::new();
    let mut outputs: HashMap<usize, Option<String>> = HashMap::new();
    for (i, parsed) in uses.iter().enumerate() {
        let Some(parsed) = parsed else {
            continue;
        };
        let kind = tool_kind(&parsed.tool);
        let result = result_for
            .get(&i)
            .and_then(|r| results[*r].as_ref().map(|p| (*r, p)));
        let mut failed = false;
        let mut exit_code = None;
        if let Some((result_index, result)) = result {
            let text = &messages[result_index].content[result.start..];
            let (output, code) = if kind == ToolKind::Command {
                command_output(text)
            } else {
                (None, None)
            };
            exit_code = code;
            failed = result.is_error
                || (!parsed.tool.is_empty()
                    && text.starts_with(&format!("{} failed: ", parsed.tool)))
                || code.is_some_and(|c| c != 0);
            outputs.insert(result_index, output);
        }
        let command = (kind == ToolKind::Command).then(|| command_of(&parsed.input));
        calls.insert(
            i,
            ToolCall {
                name: parsed.tool.clone(),
                call_id: parsed.id.clone(),
                input: Some(parsed.input.raw()),
                input_offset: input_offset(&messages[i].content, parsed),
                input_json: matches!(parsed.input, Input::Json(..)),
                kind,
                mcp: mcp_parts(&parsed.tool),
                command,
                paths: changed_paths(kind, &parsed.input),
                pair_key: i.to_string(),
                answered: result.is_some(),
                failed,
                exit_code,
            },
        );
    }

    for (i, message) in messages.iter_mut().enumerate() {
        if let Some(call) = calls.remove(&i) {
            message.tool_call = Some(call);
        } else if let Some(result) = results[i].take() {
            let content = message.content.as_str();
            // An unwrapped envelope is new text; any other output is the
            // end of the content, given by its offset ([`expand`] copies it).
            let (output, output_offset) = match outputs.remove(&i).flatten() {
                Some(output) if output == content => (None, None),
                Some(output) => {
                    let offset = content
                        .ends_with(output.as_str())
                        .then(|| utf16_index(content, content.len() - output.len()));
                    (Some(output), offset)
                }
                None => (
                    None,
                    (result.start > 0).then(|| utf16_index(content, result.start)),
                ),
            };
            message.tool_result = Some(ToolResultFacts {
                call_id: result.id,
                pair_key: call_for.get(&i).map(|c| c.to_string()),
                is_error: result.is_error,
                output,
                output_offset,
            });
        }
    }
}

/// The command a client reads from the input when `command` is left out:
/// the input text, or its `command` string.
fn command_in_input(call: &ToolCall) -> Option<String> {
    let raw = call.input.as_ref()?.get();
    match serde_json::from_str::<Value>(raw).ok()? {
        Value::String(text) => Some(text),
        Value::Object(map) => map.get("command")?.as_str().map(str::to_owned),
        _ => None,
    }
}

/// The full form `c9watch view` prints: every output given as text, also
/// where `outputOffset` finds it in the content.
pub fn expand(messages: &mut [ConversationMessage]) {
    for message in messages.iter_mut() {
        let content = message.content.as_str();
        if let Some(result) = message.tool_result.as_mut() {
            if result.output.is_none() {
                if let Some(offset) = result.output_offset {
                    result.output = Some(utf16_tail(content, offset).to_owned());
                }
            }
        }
    }
}

/// The end of `text` from UTF-16 index `offset`.
fn utf16_tail(text: &str, offset: usize) -> &str {
    let mut units = 0;
    for (byte, ch) in text.char_indices() {
        if units >= offset {
            return &text[byte..];
        }
        units += ch.len_utf16();
    }
    ""
}

/// The form the app reads: what the row's content already holds is not
/// sent again. The input and output are left out where `inputOffset` and
/// `outputOffset` find them in `content`, the command where the input
/// holds it as is, and the call id where it is `toolUseId`.
pub fn compact(messages: &mut [ConversationMessage]) {
    for message in messages.iter_mut() {
        let own = message.tool_use_id.clone();
        if let Some(call) = message.tool_call.as_mut() {
            if call.command.is_some() && call.command == command_in_input(call) {
                call.command = None;
            }
            if call.input_offset.is_some() {
                call.input = None;
            }
            if call.call_id.is_some() && call.call_id == own {
                call.call_id = None;
            }
        }
        if let Some(result) = message.tool_result.as_mut() {
            if result.output_offset.is_some() {
                result.output = None;
            }
            if result.call_id.is_some() && result.call_id == own {
                result.call_id = None;
            }
        }
    }
}

#[cfg(test)]
#[path = "tool_calls_tests.rs"]
mod tests;
