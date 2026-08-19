use serde::Serialize;
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};

const MAX_DETAIL_CHARS: usize = 8_000;
const MAX_TITLE_CHARS: usize = 72;

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum TimelineCategory {
    Conversation,
    Command,
    File,
    Agent,
    Attention,
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum TimelineStatus {
    Neutral,
    Running,
    Success,
    Error,
    Attention,
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum TimelineSource {
    ClaudeTranscript,
    CodexRollout,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct TimelineEvent {
    pub id: String,
    pub sequence: usize,
    pub timestamp: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub end_timestamp: Option<String>,
    pub category: TimelineCategory,
    pub event_type: String,
    pub title: String,
    pub detail: String,
    pub actor_id: String,
    pub actor_label: String,
    pub status: TimelineStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub call_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub conversation_index: Option<usize>,
    /// True when c9watch derived a field from recorded tool arguments instead of
    /// observing the resulting filesystem state directly.
    pub inferred: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SessionTimeline {
    pub session_id: String,
    pub source: TimelineSource,
    pub events: Vec<TimelineEvent>,
}

struct TimelineBuilder {
    session_id: String,
    events: Vec<TimelineEvent>,
    event_indices: HashMap<String, usize>,
    tool_indices: HashMap<String, usize>,
}

struct ToolEventInput<'a> {
    timestamp: &'a str,
    name: &'a str,
    call_id: &'a str,
    input: &'a Value,
    actor_id: &'a str,
    actor_label: &'a str,
    conversation_index: Option<usize>,
}

impl TimelineBuilder {
    fn new(session_id: &str) -> Self {
        Self {
            session_id: session_id.to_string(),
            events: Vec::new(),
            event_indices: HashMap::new(),
            tool_indices: HashMap::new(),
        }
    }

    fn push(&mut self, mut event: TimelineEvent) -> usize {
        if let Some(index) = self.event_indices.get(&event.id).copied() {
            return index;
        }
        event.sequence = self.events.len();
        let index = self.events.len();
        self.event_indices.insert(event.id.clone(), index);
        self.events.push(event);
        index
    }

    fn push_conversation(
        &mut self,
        timestamp: &str,
        event_type: &str,
        content: &str,
        actor_id: &str,
        actor_label: &str,
        conversation_index: Option<usize>,
    ) {
        let content = content.trim();
        if content.is_empty() {
            return;
        }
        let title = first_line(content, MAX_TITLE_CHARS);
        let id = format!(
            "message:{}:{}:{}:{:016x}",
            timestamp,
            actor_id,
            event_type,
            stable_hash(content.as_bytes())
        );
        self.push(TimelineEvent {
            id,
            sequence: 0,
            timestamp: timestamp.to_string(),
            end_timestamp: None,
            category: TimelineCategory::Conversation,
            event_type: event_type.to_string(),
            title,
            detail: truncate(content, MAX_DETAIL_CHARS),
            actor_id: actor_id.to_string(),
            actor_label: actor_label.to_string(),
            status: TimelineStatus::Neutral,
            tool_name: None,
            call_id: None,
            command: None,
            result: None,
            files: Vec::new(),
            conversation_index,
            inferred: false,
        });
    }

    fn push_tool(&mut self, spec: ToolEventInput<'_>) {
        let event_id = format!("tool:{}", spec.call_id);
        if let Some(index) = self.event_indices.get(&event_id).copied() {
            self.tool_indices.insert(spec.call_id.to_string(), index);
            return;
        }

        let normalized_input = normalize_json_value(spec.input);
        let category = tool_category(spec.name, &normalized_input);
        let command = extract_command(&normalized_input);
        let files = extract_file_paths(spec.name, &normalized_input);
        let title = tool_title(
            spec.name,
            category,
            command.as_deref(),
            &files,
            &normalized_input,
        );
        let index = self.push(TimelineEvent {
            id: event_id,
            sequence: 0,
            timestamp: spec.timestamp.to_string(),
            end_timestamp: None,
            category,
            event_type: tool_event_type(spec.name, category),
            title,
            detail: truncate(&pretty_value(&normalized_input), MAX_DETAIL_CHARS),
            actor_id: spec.actor_id.to_string(),
            actor_label: spec.actor_label.to_string(),
            status: TimelineStatus::Running,
            tool_name: Some(spec.name.to_string()),
            call_id: Some(spec.call_id.to_string()),
            command,
            result: None,
            files,
            conversation_index: spec.conversation_index,
            inferred: category == TimelineCategory::File,
        });
        self.tool_indices.insert(spec.call_id.to_string(), index);
    }

    fn resolve_tool(&mut self, timestamp: &str, call_id: &str, output: &Value, is_error: bool) {
        let Some(index) = self.tool_indices.get(call_id).copied() else {
            return;
        };
        let output_text = truncate(&value_text(output), MAX_DETAIL_CHARS);
        let event = &mut self.events[index];
        event.end_timestamp = Some(timestamp.to_string());
        event.status = if is_error {
            TimelineStatus::Error
        } else {
            TimelineStatus::Success
        };
        if !output_text.trim().is_empty() {
            event.result = Some(output_text.clone());
        }

        if is_error {
            let tool_name = event
                .tool_name
                .clone()
                .unwrap_or_else(|| "Tool".to_string());
            let actor_id = event.actor_id.clone();
            let actor_label = event.actor_label.clone();
            self.push(TimelineEvent {
                id: format!("attention:{call_id}"),
                sequence: 0,
                timestamp: timestamp.to_string(),
                end_timestamp: None,
                category: TimelineCategory::Attention,
                event_type: "tool_error".to_string(),
                title: format!("{} failed", compact_tool_name(&tool_name)),
                detail: output_text.clone(),
                actor_id,
                actor_label,
                status: TimelineStatus::Error,
                tool_name: Some(tool_name),
                call_id: Some(call_id.to_string()),
                command: None,
                result: Some(output_text),
                files: Vec::new(),
                conversation_index: None,
                inferred: false,
            });
        }
    }

    fn push_attention(
        &mut self,
        timestamp: &str,
        event_type: &str,
        title: &str,
        detail: &str,
        is_error: bool,
    ) {
        let id = format!(
            "attention:{}:{}:{:016x}",
            timestamp,
            event_type,
            stable_hash(detail.as_bytes())
        );
        self.push(TimelineEvent {
            id,
            sequence: 0,
            timestamp: timestamp.to_string(),
            end_timestamp: None,
            category: TimelineCategory::Attention,
            event_type: event_type.to_string(),
            title: title.to_string(),
            detail: truncate(detail, MAX_DETAIL_CHARS),
            actor_id: self.session_id.clone(),
            actor_label: "Main".to_string(),
            status: if is_error {
                TimelineStatus::Error
            } else {
                TimelineStatus::Attention
            },
            tool_name: None,
            call_id: None,
            command: None,
            result: None,
            files: Vec::new(),
            conversation_index: None,
            inferred: false,
        });
    }

    fn finish(mut self, source: TimelineSource) -> SessionTimeline {
        self.events.sort_by(|left, right| {
            left.timestamp
                .cmp(&right.timestamp)
                .then_with(|| left.sequence.cmp(&right.sequence))
        });
        for (sequence, event) in self.events.iter_mut().enumerate() {
            event.sequence = sequence;
        }
        SessionTimeline {
            session_id: self.session_id,
            source,
            events: self.events,
        }
    }
}

pub fn get_session_timeline_data(session_id: &str) -> Result<SessionTimeline, String> {
    let home = dirs::home_dir().ok_or("Failed to get home directory")?;
    if let Some(path) = find_claude_transcript(&home, session_id) {
        return timeline_from_claude_path(&path, session_id);
    }

    let paths =
        super::codex::find_codex_rollout_paths(&home.join(".codex").join("sessions"), session_id);
    if !paths.is_empty() {
        return timeline_from_codex_paths(&paths, session_id);
    }

    Err(format!(
        "Session {session_id} was not found in Claude Code or Codex logs"
    ))
}

fn find_claude_transcript(home: &Path, session_id: &str) -> Option<PathBuf> {
    let projects = home.join(".claude").join("projects");
    let filename = format!("{session_id}.jsonl");
    std::fs::read_dir(projects)
        .ok()?
        .flatten()
        .map(|entry| entry.path().join(&filename))
        .find(|path| path.is_file())
}

fn timeline_from_claude_path(path: &Path, session_id: &str) -> Result<SessionTimeline, String> {
    let values = read_jsonl(path)?;
    Ok(timeline_from_claude_values(&values, session_id))
}

fn timeline_from_claude_values(values: &[Value], session_id: &str) -> SessionTimeline {
    let mut builder = TimelineBuilder::new(session_id);
    let mut conversation_index = 0usize;

    for value in values {
        let timestamp = value.get("timestamp").and_then(Value::as_str).unwrap_or("");
        if timestamp.is_empty() {
            continue;
        }
        match value.get("type").and_then(Value::as_str) {
            Some("user") => {
                let content = value
                    .get("message")
                    .and_then(|message| message.get("content"));
                match content {
                    Some(Value::String(text)) => {
                        if !looks_internal(text) {
                            builder.push_conversation(
                                timestamp,
                                "user_message",
                                text,
                                session_id,
                                "You",
                                Some(conversation_index),
                            );
                        }
                        conversation_index += 1;
                    }
                    Some(Value::Array(blocks)) => {
                        let mut found_tool_result = false;
                        let mut visible_text = Vec::new();
                        for block in blocks {
                            match block.get("type").and_then(Value::as_str) {
                                Some("tool_result") => {
                                    found_tool_result = true;
                                    let call_id = block
                                        .get("tool_use_id")
                                        .and_then(Value::as_str)
                                        .unwrap_or("unknown");
                                    let output = block.get("content").unwrap_or(&Value::Null);
                                    let is_error = block
                                        .get("is_error")
                                        .and_then(Value::as_bool)
                                        .unwrap_or(false);
                                    builder.resolve_tool(timestamp, call_id, output, is_error);
                                }
                                Some("text") => {
                                    if let Some(text) = block.get("text").and_then(Value::as_str) {
                                        visible_text.push(text);
                                    }
                                }
                                _ => {}
                            }
                        }
                        if !found_tool_result && !visible_text.is_empty() {
                            builder.push_conversation(
                                timestamp,
                                "user_message",
                                &visible_text.join("\n"),
                                session_id,
                                "You",
                                Some(conversation_index),
                            );
                        }
                        conversation_index += 1;
                    }
                    _ => {}
                }
            }
            Some("assistant") => {
                let Some(blocks) = value
                    .get("message")
                    .and_then(|message| message.get("content"))
                    .and_then(Value::as_array)
                else {
                    continue;
                };
                for block in blocks {
                    match block.get("type").and_then(Value::as_str) {
                        Some("text") => {
                            if let Some(text) = block.get("text").and_then(Value::as_str) {
                                builder.push_conversation(
                                    timestamp,
                                    "assistant_message",
                                    text,
                                    session_id,
                                    "Agent",
                                    Some(conversation_index),
                                );
                            }
                            conversation_index += 1;
                        }
                        Some("thinking") => {
                            // Thinking remains available in Conversation, but is deliberately
                            // omitted from the default action-oriented Timeline.
                            conversation_index += 1;
                        }
                        Some("tool_use") => {
                            let name = block.get("name").and_then(Value::as_str).unwrap_or("tool");
                            let call_id =
                                block.get("id").and_then(Value::as_str).unwrap_or("unknown");
                            let input = block.get("input").unwrap_or(&Value::Null);
                            builder.push_tool(ToolEventInput {
                                timestamp,
                                name,
                                call_id,
                                input,
                                actor_id: session_id,
                                actor_label: "Agent",
                                conversation_index: Some(conversation_index),
                            });
                            conversation_index += 1;
                        }
                        Some("tool_result") => {
                            let call_id = block
                                .get("tool_use_id")
                                .and_then(Value::as_str)
                                .unwrap_or("unknown");
                            let output = block.get("content").unwrap_or(&Value::Null);
                            let is_error = block
                                .get("is_error")
                                .and_then(Value::as_bool)
                                .unwrap_or(false);
                            builder.resolve_tool(timestamp, call_id, output, is_error);
                            conversation_index += 1;
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }

    builder.finish(TimelineSource::ClaudeTranscript)
}

fn timeline_from_codex_paths(
    paths: &[PathBuf],
    session_id: &str,
) -> Result<SessionTimeline, String> {
    let mut values = Vec::new();
    for path in paths {
        values.extend(read_jsonl(path)?);
    }
    Ok(timeline_from_codex_values(&values, session_id))
}

fn timeline_from_codex_values(values: &[Value], session_id: &str) -> SessionTimeline {
    let mut builder = TimelineBuilder::new(session_id);

    for value in values {
        let timestamp = value.get("timestamp").and_then(Value::as_str).unwrap_or("");
        let Some(payload) = value.get("payload") else {
            continue;
        };
        if timestamp.is_empty() {
            continue;
        }
        match value.get("type").and_then(Value::as_str) {
            Some("event_msg") => match payload.get("type").and_then(Value::as_str) {
                Some("user_message") | Some("agent_message") => {
                    let kind = payload
                        .get("type")
                        .and_then(Value::as_str)
                        .unwrap_or_default();
                    let actor_label = if kind == "user_message" {
                        "You"
                    } else {
                        "Agent"
                    };
                    if let Some(message) = payload.get("message").and_then(Value::as_str) {
                        builder.push_conversation(
                            timestamp,
                            kind,
                            message,
                            session_id,
                            actor_label,
                            None,
                        );
                    }
                }
                Some("turn_aborted") => builder.push_attention(
                    timestamp,
                    "turn_aborted",
                    "Turn aborted",
                    &value_text(payload.get("reason").unwrap_or(&Value::Null)),
                    true,
                ),
                Some("thread_rolled_back") => builder.push_attention(
                    timestamp,
                    "thread_rolled_back",
                    "Conversation rolled back",
                    &pretty_value(payload),
                    false,
                ),
                Some("approval_request") => builder.push_attention(
                    timestamp,
                    "approval_request",
                    "Permission required",
                    &pretty_value(payload),
                    false,
                ),
                _ => {}
            },
            Some("response_item") => {
                apply_codex_response_item(&mut builder, timestamp, payload, session_id)
            }
            _ => {}
        }
    }

    builder.finish(TimelineSource::CodexRollout)
}

fn apply_codex_response_item(
    builder: &mut TimelineBuilder,
    timestamp: &str,
    payload: &Value,
    session_id: &str,
) {
    let kind = payload
        .get("type")
        .and_then(Value::as_str)
        .unwrap_or_default();
    match kind {
        "function_call" | "custom_tool_call" => {
            let name = payload
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("tool");
            let call_id = response_item_id(payload);
            let input = payload
                .get("arguments")
                .or_else(|| payload.get("input"))
                .unwrap_or(&Value::Null);
            let actor_id = payload
                .get("agent_id")
                .and_then(Value::as_str)
                .unwrap_or(session_id);
            builder.push_tool(ToolEventInput {
                timestamp,
                name,
                call_id,
                input,
                actor_id,
                actor_label: if actor_id == session_id {
                    "Agent"
                } else {
                    actor_id
                },
                conversation_index: None,
            });
        }
        "function_call_output" | "custom_tool_call_output" => {
            let output = payload.get("output").unwrap_or(&Value::Null);
            builder.resolve_tool(
                timestamp,
                response_item_id(payload),
                output,
                codex_output_is_error(output),
            );
        }
        "web_search_call" | "tool_search_call" | "image_generation_call" => {
            let name = match kind {
                "web_search_call" => "web_search",
                "tool_search_call" => "tool_search",
                _ => "image_generation",
            };
            let input = payload
                .get("action")
                .or_else(|| payload.get("arguments"))
                .or_else(|| payload.get("revised_prompt"))
                .unwrap_or(&Value::Null);
            builder.push_tool(ToolEventInput {
                timestamp,
                name,
                call_id: response_item_id(payload),
                input,
                actor_id: session_id,
                actor_label: "Agent",
                conversation_index: None,
            });
        }
        "tool_search_output" => {
            builder.resolve_tool(
                timestamp,
                response_item_id(payload),
                payload.get("tools").unwrap_or(&Value::Null),
                false,
            );
        }
        _ => {}
    }
}

fn read_jsonl(path: &Path) -> Result<Vec<Value>, String> {
    let file =
        File::open(path).map_err(|error| format!("Failed to open {}: {error}", path.display()))?;
    let reader = BufReader::new(file);
    Ok(reader
        .lines()
        .map_while(Result::ok)
        .filter_map(|line| serde_json::from_str(&line).ok())
        .collect())
}

fn response_item_id(payload: &Value) -> &str {
    payload
        .get("call_id")
        .or_else(|| payload.get("id"))
        .and_then(Value::as_str)
        .unwrap_or("unknown")
}

fn codex_output_is_error(output: &Value) -> bool {
    if output
        .get("is_error")
        .and_then(Value::as_bool)
        .unwrap_or(false)
    {
        return true;
    }
    let text = value_text(output).to_ascii_lowercase();
    text.starts_with("error:")
        || text.contains("\"iserror\":true")
        || text.contains("\"is_error\":true")
}

fn tool_category(name: &str, input: &Value) -> TimelineCategory {
    let name = name.to_ascii_lowercase();
    if [
        "spawn_agent",
        "send_message",
        "wait_agent",
        "close_agent",
        "interrupt_agent",
        "resume_agent",
    ]
    .iter()
    .any(|needle| name.contains(needle))
        || name.contains("subagent")
        || name == "agent"
        || name == "task"
    {
        TimelineCategory::Agent
    } else if [
        "read",
        "write",
        "edit",
        "multiedit",
        "apply_patch",
        "view_image",
        "notebookedit",
    ]
    .iter()
    .any(|needle| name == *needle || name.ends_with(&format!("__{needle}")))
        || name.contains("file")
    {
        TimelineCategory::File
    } else if name.contains("bash")
        || name.contains("shell")
        || name.contains("exec_command")
        || name.contains("write_stdin")
        || extract_command(input).is_some()
    {
        TimelineCategory::Command
    } else {
        // Generic tools still represent an action. The UI names this lane
        // "Commands & tools" so web/MCP/search actions are not hidden.
        TimelineCategory::Command
    }
}

fn tool_event_type(name: &str, category: TimelineCategory) -> String {
    match category {
        TimelineCategory::Conversation => "message",
        TimelineCategory::Command => "tool_call",
        TimelineCategory::File => "file_operation",
        TimelineCategory::Agent => "agent_action",
        TimelineCategory::Attention => "attention",
    }
    .to_string()
        + ":"
        + &compact_tool_name(name).to_ascii_lowercase()
}

fn compact_tool_name(name: &str) -> String {
    name.rsplit("__").next().unwrap_or(name).to_string()
}

fn tool_title(
    name: &str,
    category: TimelineCategory,
    command: Option<&str>,
    files: &[String],
    input: &Value,
) -> String {
    if let Some(command) = command {
        return first_line(command, MAX_TITLE_CHARS);
    }
    if category == TimelineCategory::File {
        if let Some(path) = files.first() {
            return format!("{} {}", compact_tool_name(name), compact_path(path));
        }
    }
    if category == TimelineCategory::Agent {
        for key in ["task_name", "name", "description", "message", "prompt"] {
            if let Some(value) = input.get(key).and_then(Value::as_str) {
                return first_line(value, MAX_TITLE_CHARS);
            }
        }
    }
    format!("{}", compact_tool_name(name))
}

fn extract_command(input: &Value) -> Option<String> {
    let input = normalize_json_value(input);
    ["cmd", "command", "script"]
        .iter()
        .find_map(|key| input.get(*key).and_then(Value::as_str))
        .map(|value| value.to_string())
}

fn extract_file_paths(tool_name: &str, input: &Value) -> Vec<String> {
    let input = normalize_json_value(input);
    let mut paths = Vec::new();
    collect_file_paths(&input, None, &mut paths);

    if tool_name.to_ascii_lowercase().contains("apply_patch") {
        if let Some(patch) = input
            .as_str()
            .or_else(|| input.get("patch").and_then(Value::as_str))
        {
            for line in patch.lines() {
                for prefix in ["*** Add File: ", "*** Update File: ", "*** Delete File: "] {
                    if let Some(path) = line.strip_prefix(prefix) {
                        paths.push(path.trim().to_string());
                    }
                }
            }
        }
    }

    let mut seen = HashSet::new();
    paths.retain(|path| !path.is_empty() && seen.insert(path.clone()));
    paths.truncate(20);
    paths
}

fn collect_file_paths(value: &Value, key: Option<&str>, paths: &mut Vec<String>) {
    match value {
        Value::Object(map) => {
            for (child_key, child) in map {
                collect_file_paths(child, Some(child_key), paths);
            }
        }
        Value::Array(values) => {
            for child in values {
                collect_file_paths(child, key, paths);
            }
        }
        Value::String(text) => {
            let normalized_key = key.unwrap_or_default().to_ascii_lowercase();
            if matches!(
                normalized_key.as_str(),
                "file_path" | "filepath" | "path" | "paths" | "filename" | "file" | "notebook_path"
            ) {
                paths.push(text.to_string());
            }
        }
        _ => {}
    }
}

fn normalize_json_value(value: &Value) -> Value {
    value
        .as_str()
        .and_then(|text| serde_json::from_str(text).ok())
        .unwrap_or_else(|| value.clone())
}

fn pretty_value(value: &Value) -> String {
    serde_json::to_string_pretty(value).unwrap_or_default()
}

fn value_text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        _ => pretty_value(value),
    }
}

fn first_line(text: &str, max_chars: usize) -> String {
    let line = text
        .lines()
        .find(|line| !line.trim().is_empty())
        .unwrap_or(text)
        .trim();
    truncate(line, max_chars)
}

fn truncate(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_string();
    }
    let mut output: String = text.chars().take(max_chars.saturating_sub(1)).collect();
    output.push('…');
    output
}

fn compact_path(path: &str) -> String {
    let path = Path::new(path);
    let components: Vec<_> = path.components().collect();
    if components.len() <= 3 {
        return path.display().to_string();
    }
    components[components.len() - 3..]
        .iter()
        .collect::<PathBuf>()
        .display()
        .to_string()
}

fn looks_internal(text: &str) -> bool {
    let text = text.trim_start();
    text.starts_with("<local-command-caveat") || text.starts_with("<command-name>")
}

fn stable_hash(bytes: &[u8]) -> u64 {
    let mut hash = 0xcbf29ce484222325u64;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn claude_tool_calls_are_correlated_and_file_errors_surface_attention() {
        let values = vec![
            json!({
                "type":"user", "timestamp":"2026-08-05T00:00:00Z",
                "message":{"content":"Run the checks"}
            }),
            json!({
                "type":"assistant", "timestamp":"2026-08-05T00:00:01Z",
                "message":{"content":[{"type":"tool_use","id":"tool-1","name":"Bash","input":{"command":"cargo test"}}]}
            }),
            json!({
                "type":"user", "timestamp":"2026-08-05T00:00:03Z",
                "message":{"content":[{"type":"tool_result","tool_use_id":"tool-1","content":"ok"}]}
            }),
            json!({
                "type":"assistant", "timestamp":"2026-08-05T00:00:04Z",
                "message":{"content":[{"type":"tool_use","id":"tool-2","name":"Write","input":{"file_path":"src/session/timeline.rs","content":"..."}}]}
            }),
            json!({
                "type":"user", "timestamp":"2026-08-05T00:00:05Z",
                "message":{"content":[{"type":"tool_result","tool_use_id":"tool-2","content":"permission denied","is_error":true}]}
            }),
        ];

        let timeline = timeline_from_claude_values(&values, "session-1");
        assert_eq!(timeline.source, TimelineSource::ClaudeTranscript);
        let command = timeline
            .events
            .iter()
            .find(|event| event.call_id.as_deref() == Some("tool-1"))
            .unwrap();
        assert_eq!(command.category, TimelineCategory::Command);
        assert_eq!(command.command.as_deref(), Some("cargo test"));
        assert!(command.detail.contains("cargo test"));
        assert_eq!(command.result.as_deref(), Some("ok"));
        assert_eq!(command.status, TimelineStatus::Success);
        assert_eq!(
            command.end_timestamp.as_deref(),
            Some("2026-08-05T00:00:03Z")
        );

        let file = timeline
            .events
            .iter()
            .find(|event| {
                event.call_id.as_deref() == Some("tool-2")
                    && event.category == TimelineCategory::File
            })
            .unwrap();
        assert_eq!(file.files, vec!["src/session/timeline.rs"]);
        assert!(file.detail.contains("src/session/timeline.rs"));
        assert_eq!(file.result.as_deref(), Some("permission denied"));
        assert_eq!(file.status, TimelineStatus::Error);
        assert!(timeline
            .events
            .iter()
            .any(|event| event.category == TimelineCategory::Attention
                && event.status == TimelineStatus::Error));
    }

    #[test]
    fn codex_rollout_normalizes_commands_agents_and_errors() {
        let values = vec![
            json!({"timestamp":"2026-08-05T00:00:00Z","type":"event_msg","payload":{"type":"user_message","message":"Inspect the repo"}}),
            json!({"timestamp":"2026-08-05T00:00:01Z","type":"response_item","payload":{"type":"function_call","name":"exec_command","call_id":"call-1","arguments":"{\"cmd\":\"rg --files\"}"}}),
            json!({"timestamp":"2026-08-05T00:00:02Z","type":"response_item","payload":{"type":"function_call_output","call_id":"call-1","output":"README.md"}}),
            json!({"timestamp":"2026-08-05T00:00:03Z","type":"response_item","payload":{"type":"custom_tool_call","name":"spawn_agent","call_id":"call-2","input":{"task_name":"research","message":"Inspect backend"}}}),
            json!({"timestamp":"2026-08-05T00:00:04Z","type":"response_item","payload":{"type":"custom_tool_call_output","call_id":"call-2","output":{"is_error":true,"message":"slot unavailable"}}}),
        ];

        let timeline = timeline_from_codex_values(&values, "thread-1");
        assert_eq!(timeline.source, TimelineSource::CodexRollout);
        assert!(timeline
            .events
            .iter()
            .any(|event| event.category == TimelineCategory::Command
                && event.command.as_deref() == Some("rg --files")
                && event.result.as_deref() == Some("README.md")
                && event.status == TimelineStatus::Success));
        assert!(timeline
            .events
            .iter()
            .any(|event| event.category == TimelineCategory::Agent
                && event.title == "research"
                && event.status == TimelineStatus::Error));
        assert!(timeline
            .events
            .iter()
            .any(|event| event.category == TimelineCategory::Attention));
    }

    #[test]
    fn apply_patch_paths_are_recorded_without_claiming_filesystem_state() {
        let input = json!({"patch":"*** Begin Patch\n*** Update File: src/app.ts\n*** Add File: src/new.ts\n*** End Patch"});
        let files = extract_file_paths("apply_patch", &input);
        assert_eq!(files, vec!["src/app.ts", "src/new.ts"]);
    }
}
