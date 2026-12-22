use serde::{Deserialize, Serialize};
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

/// Represents the sessions-index.json file structure
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionsIndex {
    pub version: u32,
    pub entries: Vec<SessionIndexEntry>,
}

/// Individual session entry from sessions-index.json
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionIndexEntry {
    pub session_id: String,
    pub full_path: PathBuf,
    pub file_mtime: u64,
    pub first_prompt: String,
    pub summary: Option<String>,
    pub message_count: u32,
    pub created: String,
    pub modified: String,
    pub git_branch: String,
    pub project_path: PathBuf,
    pub is_sidechain: bool,
}

/// A single line entry from a session JSONL file
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum SessionEntry {
    User {
        #[serde(flatten)]
        base: SessionEntryBase,
        message: UserMessage,
    },
    Assistant {
        #[serde(flatten)]
        base: SessionEntryBase,
        message: AssistantMessage,
    },
    #[serde(rename = "file-history-snapshot")]
    FileHistorySnapshot {
        #[serde(rename = "messageId")]
        message_id: String,
        snapshot: serde_json::Value,
        #[serde(rename = "isSnapshotUpdate")]
        is_snapshot_update: bool,
    },
    Summary {
        summary: String,
        #[serde(rename = "leafUuid")]
        leaf_uuid: String,
    },
    #[serde(rename = "custom-title")]
    CustomTitle {
        #[serde(rename = "customTitle")]
        custom_title: String,
        #[serde(rename = "sessionId")]
        session_id: String,
    },
    #[serde(rename = "ai-title")]
    AiTitle {
        #[serde(rename = "aiTitle")]
        ai_title: String,
        #[serde(rename = "sessionId")]
        session_id: String,
    },
    #[serde(other)]
    Unknown,
}

/// Common fields shared across session entries
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionEntryBase {
    pub uuid: String,
    pub timestamp: String,
    pub session_id: Option<String>,
    pub cwd: Option<PathBuf>,
    pub version: Option<String>,
    pub git_branch: Option<String>,
    pub parent_uuid: Option<String>,
    pub is_sidechain: Option<bool>,
    pub slug: Option<String>,
    /// `isApiErrorMessage`: Claude Code writes it on the assistant message
    /// it shows when a request to the model fails (checked in the
    /// Claude Code 2.1.336 binary; no record in the corpus has one).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub is_api_error_message: Option<bool>,
}

/// User message structure
///
/// In Claude Code's JSONL format, user message content can be either:
/// - A plain string (for actual user prompts)
/// - An array of content blocks (for tool results sent back to Claude)
///
/// A base64-encoded image found in a user message content array
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ImageBlock {
    pub media_type: String,
    pub data: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct UserMessage {
    pub role: String,
    pub content: String,
    /// Whether this user entry is a tool result rather than an actual user prompt
    pub is_tool_result: bool,
    /// Base64-encoded images attached to this message
    pub images: Vec<ImageBlock>,
    /// `tool_use_id`s of the tool_result blocks in this entry
    pub tool_result_ids: Vec<String>,
    /// Each tool_result block of this entry on its own: its call id, text
    /// and error flag. Empty for a prompt.
    pub tool_results: Vec<ToolResultPart>,
}

/// One tool_result block of a user entry.
#[derive(Debug, Clone, Serialize, PartialEq, Default)]
pub struct ToolResultPart {
    pub tool_use_id: Option<String>,
    pub text: String,
    pub is_error: bool,
}

impl<'de> Deserialize<'de> for UserMessage {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        use serde_json::Value;

        let value = Value::deserialize(deserializer)?;
        let role = value
            .get("role")
            .and_then(|r| r.as_str())
            .unwrap_or("user")
            .to_string();

        let content_value = value.get("content");

        let mut images = Vec::new();
        let mut tool_result_ids = Vec::new();
        let mut tool_results = Vec::new();
        let (content, is_tool_result) = match content_value {
            Some(Value::String(s)) => (s.clone(), false),
            Some(Value::Array(arr)) => {
                let mut parts = Vec::new();
                let mut has_tool_result = false;
                for item in arr {
                    match item.get("type").and_then(|t| t.as_str()) {
                        Some("tool_result") => {
                            has_tool_result = true;
                            let id = item.get("tool_use_id").and_then(|v| v.as_str());
                            if let Some(id) = id {
                                tool_result_ids.push(id.to_string());
                            }
                            let mut texts = Vec::new();
                            if let Some(content) = item.get("content") {
                                match content {
                                    Value::String(s) => texts.push(s.clone()),
                                    Value::Array(inner) => {
                                        for block in inner {
                                            if let Some(text) =
                                                block.get("text").and_then(|t| t.as_str())
                                            {
                                                texts.push(text.to_string());
                                            }
                                        }
                                    }
                                    _ => {}
                                }
                            }
                            tool_results.push(ToolResultPart {
                                tool_use_id: id.map(str::to_string),
                                text: texts.join("\n"),
                                is_error: item
                                    .get("is_error")
                                    .and_then(Value::as_bool)
                                    .unwrap_or(false),
                            });
                            parts.extend(texts);
                        }
                        Some("text") => {
                            if let Some(text) = item.get("text").and_then(|t| t.as_str()) {
                                parts.push(text.to_string());
                            }
                        }
                        Some("image") => {
                            if let Some(source) = item.get("source") {
                                let media_type = source
                                    .get("media_type")
                                    .and_then(|v| v.as_str())
                                    .unwrap_or("image/png")
                                    .to_string();
                                if let Some(data) = source.get("data").and_then(|v| v.as_str()) {
                                    images.push(ImageBlock {
                                        media_type,
                                        data: data.to_string(),
                                    });
                                }
                            }
                        }
                        _ => {}
                    }
                }
                let text = if parts.is_empty() && !has_tool_result {
                    String::new()
                } else if parts.is_empty() {
                    "[tool result]".to_string()
                } else {
                    parts.join("\n")
                };
                (text, has_tool_result)
            }
            _ => (String::new(), false),
        };

        Ok(UserMessage {
            role,
            content,
            is_tool_result,
            images,
            tool_result_ids,
            tool_results,
        })
    }
}

/// Assistant message structure
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AssistantMessage {
    pub model: String,
    pub id: String,
    pub role: String,
    pub content: Vec<MessageContent>,
    pub stop_reason: Option<String>,
    pub stop_sequence: Option<String>,
    pub usage: Option<Usage>,
}

/// Content block within an assistant message
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum MessageContent {
    Text {
        text: String,
    },
    Thinking {
        thinking: String,
        signature: Option<String>,
    },
    ToolUse {
        id: String,
        name: String,
        input: serde_json::Value,
    },
    ToolResult {
        tool_use_id: String,
        content: String,
        is_error: Option<bool>,
    },
    #[serde(other)]
    Unknown,
}

/// Token usage information
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Usage {
    pub input_tokens: Option<u32>,
    pub output_tokens: Option<u32>,
    pub cache_creation_input_tokens: Option<u32>,
    pub cache_read_input_tokens: Option<u32>,
}

/// Parse a sessions-index.json file
pub fn parse_sessions_index<P: AsRef<Path>>(path: P) -> Result<SessionsIndex, String> {
    let file = super::cache::open_regular(path.as_ref())
        .map_err(|e| format!("Failed to open sessions-index.json: {}", e))?;

    let reader = BufReader::new(file);
    serde_json::from_reader(reader)
        .map_err(|e| format!("Failed to parse sessions-index.json: {}", e))
}

/// Read the last N lines from a JSONL file efficiently
///
/// This function uses a reverse-reading strategy to avoid loading
/// the entire file into memory for large files.
pub fn read_last_n_lines<P: AsRef<Path>>(path: P, n: usize) -> Result<Vec<String>, String> {
    let file = super::cache::open_regular(path.as_ref())
        .map_err(|e| format!("Failed to open JSONL file: {}", e))?;
    read_last_n_lines_from(file, n)
}

/// [`read_last_n_lines`] of an open file, from its start.
pub(crate) fn read_last_n_lines_from(
    mut file: std::fs::File,
    n: usize,
) -> Result<Vec<String>, String> {
    file.seek(SeekFrom::Start(0))
        .map_err(|e| format!("Failed to seek JSONL file: {}", e))?;
    let metadata = file
        .metadata()
        .map_err(|e| format!("Failed to read file metadata: {}", e))?;

    let file_size = metadata.len();

    // If file is empty, return empty vec
    if file_size == 0 {
        return Ok(vec![]);
    }

    // For small files, just read everything
    if file_size < 10_000 {
        let reader = BufReader::new(file);
        let lines: Vec<String> = reader
            .lines()
            .map_while(Result::ok)
            .filter(|line| !line.trim().is_empty())
            .collect();

        let start = if lines.len() > n { lines.len() - n } else { 0 };
        return Ok(lines[start..].to_vec());
    }

    // For larger files, read backwards in chunks until we have one complete
    // line more than requested. A fixed byte window can begin in the middle of
    // a valid, large JSONL record and silently drop the newest entry.
    const REVERSE_CHUNK_BYTES: u64 = 8 * 1024;
    let mut file = file;
    let mut position = file_size;
    let mut chunks = Vec::new();
    let mut newline_count = 0usize;
    let required_newlines = n.saturating_add(1);

    while position > 0 {
        let read_len = position.min(REVERSE_CHUNK_BYTES) as usize;
        position -= read_len as u64;
        file.seek(SeekFrom::Start(position))
            .map_err(|e| format!("Failed to seek in file: {}", e))?;

        let mut chunk = vec![0u8; read_len];
        file.read_exact(&mut chunk)
            .map_err(|e| format!("Failed to read JSONL chunk: {}", e))?;
        newline_count =
            newline_count.saturating_add(chunk.iter().filter(|byte| **byte == b'\n').count());
        chunks.push(chunk);

        if newline_count >= required_newlines {
            break;
        }
    }

    let total_bytes: usize = chunks.iter().map(Vec::len).sum();
    let mut bytes = Vec::with_capacity(total_bytes);
    for chunk in chunks.into_iter().rev() {
        bytes.extend_from_slice(&chunk);
    }

    let content = String::from_utf8_lossy(&bytes);
    let lines: Vec<String> = content
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(ToOwned::to_owned)
        .collect();

    let start = if lines.len() > n { lines.len() - n } else { 0 };
    Ok(lines[start..].to_vec())
}

/// Parse JSONL lines into SessionEntry structs
pub fn parse_jsonl_entries(lines: &[String]) -> Vec<SessionEntry> {
    lines
        .iter()
        .filter_map(|line| serde_json::from_str::<SessionEntry>(line).ok())
        .collect()
}

/// Parse the last N entries from a session JSONL file
pub fn parse_last_n_entries<P: AsRef<Path>>(
    path: P,
    n: usize,
) -> Result<Vec<SessionEntry>, String> {
    let lines = read_last_n_lines(path, n)?;
    Ok(parse_jsonl_entries(&lines))
}

/// [`parse_last_n_entries`] of an open file.
pub(crate) fn parse_last_n_entries_from(
    file: std::fs::File,
    n: usize,
) -> Result<Vec<SessionEntry>, String> {
    Ok(parse_jsonl_entries(&read_last_n_lines_from(file, n)?))
}

/// Parse all entries from a session JSONL file
pub fn parse_all_entries<P: AsRef<Path>>(path: P) -> Result<Vec<SessionEntry>, String> {
    parse_all_entries_with_progress(path, &mut |_, _| {})
}

/// Like [`parse_all_entries`], but reports `(bytes_read, bytes_total)` while scanning.
pub fn parse_all_entries_with_progress<P: AsRef<Path>>(
    path: P,
    on_progress: &mut dyn FnMut(u64, u64),
) -> Result<Vec<SessionEntry>, String> {
    let file = super::cache::open_regular(path.as_ref())
        .map_err(|e| format!("Failed to open JSONL file: {}", e))?;
    let total = file.metadata().map(|m| m.len()).unwrap_or(0);
    let mut reader = BufReader::new(file);
    let mut lines = Vec::new();
    let mut buf = String::new();
    let mut read = 0u64;
    on_progress(0, total);
    loop {
        buf.clear();
        let n = reader
            .read_line(&mut buf)
            .map_err(|e| format!("Failed to read JSONL file: {}", e))?;
        if n == 0 {
            break;
        }
        read += n as u64;
        on_progress(read, total);
        let without_newline = buf.trim_end_matches(['\n', '\r']);
        if !without_newline.trim().is_empty() {
            lines.push(without_newline.to_string());
        }
    }
    on_progress(total, total);
    Ok(parse_jsonl_entries(&lines))
}

/// The conversation rows of the transcript at `path` that `keep` accepts,
/// in file order: [`extract_message_rows`] over
/// [`parse_all_entries_with_progress`], read on several threads and without
/// holding the file's lines or entries in memory.
pub(crate) fn message_rows_with_progress(
    path: &Path,
    keep: impl Fn(&MessageRow) -> bool + Sync,
    on_progress: &mut dyn FnMut(u64, u64),
) -> Result<Vec<MessageRow>, String> {
    let file = super::cache::open_regular(path)
        .map_err(|e| format!("Failed to open JSONL file: {}", e))?;
    match read_message_rows(&file, &keep, on_progress) {
        // Cut short by its writer meanwhile: read what it holds now.
        Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => {
            read_message_rows(&file, &keep, on_progress)
        }
        read => read,
    }
    .map_err(|e| format!("Failed to read JSONL file: {e}"))
}

fn read_message_rows(
    file: &std::fs::File,
    keep: &(impl Fn(&MessageRow) -> bool + Sync),
    on_progress: &mut dyn FnMut(u64, u64),
) -> std::io::Result<Vec<MessageRow>> {
    use super::parallel_lines::{all_threads, map_lines};
    let total = file.metadata()?.len();
    let parse = |line: &[u8]| -> std::io::Result<Vec<MessageRow>> {
        // A line that is not UTF-8 fails the read; one that is not a known
        // record is left out.
        let line = std::str::from_utf8(line)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        let Ok(entry) = serde_json::from_str::<SessionEntry>(line) else {
            return Ok(Vec::new());
        };
        let mut rows = extract_message_rows(std::slice::from_ref(&entry));
        rows.retain(|row| keep(row));
        Ok(rows)
    };

    on_progress(0, total);
    let mut rows = Vec::new();
    let mut error = None;
    let read = map_lines(file, total, all_threads(), parse, |parsed, position| {
        match parsed {
            Ok(parsed) => rows.extend(parsed),
            Err(e) => error = error.take().or(Some(e)),
        }
        on_progress(position, total);
    })?;
    if let Some(e) = error {
        return Err(e);
    }
    // The last line while it has no newline yet.
    rows.extend(parse(&read.partial)?);
    on_progress(total, total);
    Ok(rows)
}

/// Known XML tag prefixes that indicate system-generated (non-user) messages.
/// Claude Code injects these into the JSONL as `type: "user"` entries.
const SYSTEM_TAG_PREFIXES: &[&str] = &[
    "<local-command-",     // /model, /bye, /rename output
    "<command-name>",      // slash command entries (/exit, /clear, /model)
    "<command-message>",   // slash command entries (alt ordering)
    "<task-notification>", // background task completion
    "<bash-input>",        // inline bash command + output
    "<bash-stdout>",       // standalone bash stdout
    "<bash-stderr>",       // standalone bash stderr
    "<result>",            // agent/subagent results
];

/// Public helper: check if content string is a system-generated message.
/// Used by both the parser and polling to skip system messages in titles/previews.
pub fn is_system_content(content: &str) -> bool {
    let trimmed = content.trim();
    SYSTEM_TAG_PREFIXES
        .iter()
        .any(|prefix| trimmed.starts_with(prefix))
}

/// Tags whose inner text should be suppressed (not displayed in conversation preview).
const HIDDEN_TAGS: &[&str] = &[
    "local-command-caveat", // internal system disclaimer
    "bash-stderr",          // stderr noise
    "tool-use-id",          // internal ID
    "output-file",          // temp file path
    "duration_ms",          // agent stats
    "total_tokens",         // agent stats
    "tool_uses",            // agent stats
    "usage",                // agent usage block
];

/// Tags that are part of slash command entries — handled specially by `format_command_tags`.
const COMMAND_TAGS: &[&str] = &["command-name", "command-message", "command-args"];

/// Extract all tag name→value pairs from a system message string.
fn extract_tags(content: &str) -> Vec<(String, String)> {
    let mut tags = Vec::new();
    let mut remaining = content.trim();

    while !remaining.is_empty() {
        remaining = remaining.trim_start();
        if remaining.is_empty() {
            break;
        }

        if let Some(tag_start) = remaining.find('<') {
            if let Some(tag_end) = remaining[tag_start..].find('>') {
                let tag_end_abs = tag_start + tag_end + 1;
                let tag_content = &remaining[tag_start + 1..tag_start + tag_end];
                let tag_name = tag_content.split_whitespace().next().unwrap_or("");

                if tag_name.is_empty() || tag_name.starts_with('/') {
                    break;
                }

                let closing_tag = format!("</{}>", tag_name);

                if let Some(close_pos) = remaining[tag_end_abs..].find(&closing_tag) {
                    let inner = remaining[tag_end_abs..tag_end_abs + close_pos].trim();
                    let clean = strip_ansi_codes(inner);
                    tags.push((tag_name.to_string(), clean));
                    remaining = &remaining[tag_end_abs + close_pos + closing_tag.len()..];
                    continue;
                }
            }
        }
        break;
    }

    tags
}

/// Format extracted tags into a clean display string.
/// Slash commands are formatted as `/command args`. Other tags are joined with newlines.
fn format_system_tags(tags: &[(String, String)]) -> String {
    use std::fmt::Write;

    // Check if this is a slash command entry
    let has_command_tags = tags
        .iter()
        .any(|(name, _)| COMMAND_TAGS.contains(&name.as_str()));

    if has_command_tags {
        // Format as: /command-name args
        let cmd_name = tags
            .iter()
            .find(|(name, _)| name == "command-name")
            .map(|(_, v)| v.as_str())
            .unwrap_or("");
        let args = tags
            .iter()
            .find(|(name, _)| name == "command-args")
            .map(|(_, v)| v.trim())
            .unwrap_or("");

        if args.is_empty() {
            cmd_name.to_string()
        } else {
            format!("{} {}", cmd_name, args)
        }
    } else {
        // Generic: join non-hidden tags with newlines
        let mut result = String::new();
        for (name, value) in tags {
            if HIDDEN_TAGS.contains(&name.as_str()) || value.is_empty() {
                continue;
            }
            if !result.is_empty() {
                let _ = writeln!(result);
            }
            result.push_str(value);
        }
        result
    }
}

/// Strip XML tags from system messages and return clean display text.
fn clean_system_message(content: &str) -> String {
    let tags = extract_tags(content);
    format_system_tags(&tags)
}

/// Strip ANSI escape codes from a string (e.g. \x1b[1m, \x1b[22m).
fn strip_ansi_codes(s: &str) -> String {
    let mut result = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\x1b' {
            // Skip until we find a letter (the terminator of the escape sequence)
            if chars.peek() == Some(&'[') {
                chars.next();
                while let Some(&next) = chars.peek() {
                    chars.next();
                    if next.is_ascii_alphabetic() {
                        break;
                    }
                }
            }
        } else {
            result.push(c);
        }
    }
    result
}

/// Get all user and assistant messages from session entries.
/// Returns tuples of (timestamp, message_type, content, images).
pub fn extract_messages(
    entries: &[SessionEntry],
) -> Vec<(String, MessageType, String, Vec<ImageBlock>)> {
    extract_message_rows(entries)
        .into_iter()
        .map(|row| (row.timestamp, row.message_type, row.content, row.images))
        .collect()
}

/// One conversation row of a Claude Code transcript.
#[derive(Debug, Clone, PartialEq)]
pub struct MessageRow {
    pub timestamp: String,
    pub message_type: MessageType,
    pub content: String,
    pub images: Vec<ImageBlock>,
    /// The tool call a tool use or tool result row belongs to.
    pub tool_use_id: Option<String>,
    /// A tool result the transcript marks as an error.
    pub is_error: bool,
}

impl MessageRow {
    fn new(timestamp: &str, message_type: MessageType, content: String) -> Self {
        Self {
            timestamp: timestamp.to_string(),
            message_type,
            content,
            images: Vec::new(),
            tool_use_id: None,
            is_error: false,
        }
    }
}

/// The rows of `extract_messages`, with the tool call id and error flag of
/// each tool row. A user entry that answers several tool calls at once gives
/// one result row per call, so each result can be told apart.
pub fn extract_message_rows(entries: &[SessionEntry]) -> Vec<MessageRow> {
    let mut messages: Vec<MessageRow> = Vec::new();

    for entry in entries {
        match entry {
            SessionEntry::User { base, message } => {
                if message.is_tool_result {
                    let results = &message.tool_results;
                    let joined = results
                        .iter()
                        .map(|r| r.text.as_str())
                        .collect::<Vec<_>>()
                        .join("\n");
                    if results.len() > 1 && joined == message.content {
                        for result in results {
                            let text = if result.text.is_empty() {
                                "[tool result]".to_string()
                            } else {
                                result.text.clone()
                            };
                            let mut row =
                                MessageRow::new(&base.timestamp, MessageType::ToolResult, text);
                            row.tool_use_id = result.tool_use_id.clone();
                            row.is_error = result.is_error;
                            messages.push(row);
                        }
                    } else {
                        let mut row = MessageRow::new(
                            &base.timestamp,
                            MessageType::ToolResult,
                            message.content.clone(),
                        );
                        if let [result] = results.as_slice() {
                            row.tool_use_id = result.tool_use_id.clone();
                            row.is_error = result.is_error;
                        }
                        messages.push(row);
                    }
                } else if is_system_content(&message.content) {
                    let cleaned = clean_system_message(&message.content);
                    if !cleaned.is_empty() {
                        messages.push(MessageRow::new(
                            &base.timestamp,
                            MessageType::System,
                            cleaned,
                        ));
                    }
                } else {
                    messages.push(MessageRow {
                        images: message.images.clone(),
                        ..MessageRow::new(
                            &base.timestamp,
                            MessageType::User,
                            message.content.clone(),
                        )
                    });
                }
            }
            SessionEntry::Assistant { base, message } => {
                for content in &message.content {
                    match content {
                        MessageContent::Text { text } => {
                            messages.push(MessageRow::new(
                                &base.timestamp,
                                MessageType::Assistant,
                                text.clone(),
                            ));
                        }
                        MessageContent::Thinking { thinking, .. } => {
                            messages.push(MessageRow::new(
                                &base.timestamp,
                                MessageType::Thinking,
                                thinking.clone(),
                            ));
                        }
                        MessageContent::ToolUse { id, name, input } => {
                            let tool_desc = format!(
                                "[{}] {} - {}",
                                name,
                                id,
                                serde_json::to_string_pretty(input).unwrap_or_default()
                            );
                            messages.push(MessageRow {
                                tool_use_id: Some(id.clone()),
                                ..MessageRow::new(&base.timestamp, MessageType::ToolUse, tool_desc)
                            });
                        }
                        MessageContent::ToolResult {
                            tool_use_id,
                            content,
                            is_error,
                        } => {
                            let result_type = if is_error.unwrap_or(false) {
                                "Error"
                            } else {
                                "Result"
                            };
                            let tool_desc =
                                format!("[{}] {}: {}", result_type, tool_use_id, content);
                            messages.push(MessageRow {
                                tool_use_id: Some(tool_use_id.clone()),
                                is_error: is_error.unwrap_or(false),
                                ..MessageRow::new(
                                    &base.timestamp,
                                    MessageType::ToolResult,
                                    tool_desc,
                                )
                            });
                        }
                        MessageContent::Unknown => {}
                    }
                }
            }
            _ => {}
        }
    }

    messages
}

/// Message type enumeration
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub enum MessageType {
    User,
    Assistant,
    Thinking,
    ToolUse,
    ToolResult,
    System,
}

/// Extract the native custom title from Claude Code's JSONL entries.
/// Reads from the end since `/rename` re-appends metadata after compaction.
/// Returns the last `custom-title` entry's value, or None if not found.
pub fn get_native_custom_title(entries: &[SessionEntry]) -> Option<String> {
    for entry in entries.iter().rev() {
        if let SessionEntry::CustomTitle { custom_title, .. } = entry {
            return Some(custom_title.clone());
        }
    }
    None
}

/// Titles Claude Code writes into a session JSONL: the user's `/rename`
/// (`custom-title`) and its own auto-generated one (`ai-title`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NativeTitles {
    pub custom: Option<String>,
    pub ai: Option<String>,
}

/// Extract the native custom title from a JSONL file.
///
/// Scans the file for lines containing `"custom-title"` and parses only those.
/// Returns the last (most recent) custom title found.
pub fn get_native_custom_title_from_file(path: &std::path::Path) -> Option<String> {
    scan_native_titles(super::cache::open_regular(path).ok()?)
        .0
        .custom
}

/// The native titles of an open file, read from its start, and whether the
/// scan reached its end (`false`: it stopped at a line that isn't UTF-8).
pub(crate) fn native_titles_from(mut file: std::fs::File) -> std::io::Result<(NativeTitles, bool)> {
    file.seek(std::io::SeekFrom::Start(0))?;
    let (titles, result) = scan_native_titles(file);
    Ok((titles, result?))
}

/// The native titles of an open file whose lines before `offset` gave
/// `titles`, and whether the scan reached its end.
pub(crate) fn native_titles_after(
    mut file: std::fs::File,
    offset: u64,
    titles: NativeTitles,
) -> std::io::Result<(NativeTitles, bool)> {
    file.seek(std::io::SeekFrom::Start(offset))?;
    let (new, result) = scan_native_titles(file);
    let titles = NativeTitles {
        custom: new.custom.or(titles.custom),
        ai: new.ai.or(titles.ai),
    };
    Ok((titles, result?))
}

/// Retain one line at a time, and keep I/O failure separate from no title.
/// A line that isn't valid UTF-8 ends the scan with the titles found so far,
/// as a complete result: rescanning an unchanged file gives the same answer.
/// The last entry of each kind wins. The result is `false` when such a line
/// ended the scan.
fn scan_native_titles(reader: impl Read) -> (NativeTitles, std::io::Result<bool>) {
    let mut reader = BufReader::new(reader);
    let mut line = String::new();
    let mut titles = NativeTitles::default();
    loop {
        line.clear();
        match reader.read_line(&mut line) {
            Ok(0) => return (titles, Ok(true)),
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::InvalidData => {
                return (titles, Ok(false))
            }
            Err(error) => return (titles, Err(error)),
        }
        titles.apply_line(&line);
    }
}

impl NativeTitles {
    /// Take the title from one transcript line, when it is a `custom-title`
    /// or `ai-title` entry. Applied to the lines in file order, the last
    /// entry of each kind wins.
    pub(crate) fn apply_line(&mut self, line: &str) {
        if line.contains("\"custom-title\"") || line.contains("\"ai-title\"") {
            match serde_json::from_str::<SessionEntry>(line) {
                Ok(SessionEntry::CustomTitle { custom_title, .. }) => {
                    self.custom = Some(custom_title)
                }
                Ok(SessionEntry::AiTitle { ai_title, .. }) => self.ai = Some(ai_title),
                _ => {}
            }
        }
    }
}

#[cfg(test)]
impl SessionEntry {
    pub(super) fn assistant_fixture(
        base: SessionEntryBase,
        id: &str,
        content: Vec<MessageContent>,
        stop_reason: Option<&str>,
    ) -> Self {
        Self::Assistant {
            base,
            message: AssistantMessage {
                model: "claude-opus-4-5-20251101".into(),
                id: id.into(),
                role: "assistant".into(),
                content,
                stop_reason: stop_reason.map(str::to_owned),
                stop_sequence: None,
                usage: None,
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn test_parse_user_message() {
        let json = r#"{
            "type": "user",
            "uuid": "test-uuid",
            "timestamp": "2026-01-08T15:23:03.096Z",
            "sessionId": "test-session",
            "cwd": "/Users/test",
            "message": {
                "role": "user",
                "content": "Hello Claude"
            }
        }"#;

        let entry: Result<SessionEntry, _> = serde_json::from_str(json);
        assert!(entry.is_ok());

        if let Ok(SessionEntry::User { base, message }) = entry {
            assert_eq!(base.uuid, "test-uuid");
            assert_eq!(message.content, "Hello Claude");
        } else {
            panic!("Failed to parse user message");
        }
    }

    #[test]
    fn read_last_n_lines_expands_for_a_large_complete_jsonl_record() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("large-record.jsonl");
        let mut file = std::fs::File::create(&path).unwrap();

        for index in 0..20 {
            let small_record = serde_json::json!({
                "type": "user",
                "uuid": format!("small-{index}"),
                "timestamp": "2026-01-08T15:23:03.096Z",
                "sessionId": "large",
                "message": {"role": "user", "content": "small"}
            });
            writeln!(file, "{}", serde_json::to_string(&small_record).unwrap()).unwrap();
        }

        let long_content = "x".repeat(50 * 1024);
        let long_record = serde_json::json!({
            "type": "assistant",
            "uuid": "large-assistant",
            "timestamp": "2026-01-08T15:23:04.096Z",
            "sessionId": "large",
            "message": {
                "model": "claude-sonnet",
                "id": "large-message",
                "role": "assistant",
                "content": [{"type": "text", "text": long_content}]
            }
        });
        writeln!(file, "{}", serde_json::to_string(&long_record).unwrap()).unwrap();

        let entries = parse_last_n_entries(&path, 20).unwrap();
        assert_eq!(entries.len(), 20);
        assert!(matches!(
            entries.last(),
            Some(SessionEntry::Assistant { .. })
        ));
    }

    #[test]
    fn test_parse_assistant_message() {
        let json = r#"{
            "type": "assistant",
            "uuid": "test-uuid",
            "timestamp": "2026-01-08T15:23:03.096Z",
            "message": {
                "model": "claude-opus-4-5-20251101",
                "id": "msg_test",
                "role": "assistant",
                "content": [
                    {
                        "type": "text",
                        "text": "Hello user"
                    }
                ],
                "stop_reason": null,
                "stop_sequence": null
            }
        }"#;

        let entry: Result<SessionEntry, _> = serde_json::from_str(json);
        assert!(entry.is_ok());

        if let Ok(SessionEntry::Assistant { base, message }) = entry {
            assert_eq!(base.uuid, "test-uuid");
            assert_eq!(message.model, "claude-opus-4-5-20251101");
            assert_eq!(message.content.len(), 1);
        } else {
            panic!("Failed to parse assistant message");
        }
    }

    #[test]
    fn test_parse_tool_use() {
        let json = r#"{
            "type": "assistant",
            "uuid": "test-uuid",
            "timestamp": "2026-01-08T15:23:03.096Z",
            "message": {
                "model": "claude-opus-4-5-20251101",
                "id": "msg_test",
                "role": "assistant",
                "content": [
                    {
                        "type": "tool_use",
                        "id": "toolu_123",
                        "name": "Read",
                        "input": {"file_path": "/path/to/file.txt"}
                    }
                ],
                "stop_reason": "tool_use"
            }
        }"#;

        let entry: Result<SessionEntry, _> = serde_json::from_str(json);
        assert!(entry.is_ok());

        if let Ok(SessionEntry::Assistant { message, .. }) = entry {
            assert_eq!(message.content.len(), 1);
            if let MessageContent::ToolUse { id, name, .. } = &message.content[0] {
                assert_eq!(id, "toolu_123");
                assert_eq!(name, "Read");
            } else {
                panic!("Expected ToolUse content");
            }
        } else {
            panic!("Failed to parse tool use");
        }
    }

    #[test]
    fn test_parse_user_message_with_tool_result_content() {
        // In Claude Code's JSONL, tool result messages have content as an array
        let json = r#"{
            "type": "user",
            "uuid": "test-uuid",
            "timestamp": "2026-01-08T15:23:03.096Z",
            "sessionId": "test-session",
            "message": {
                "role": "user",
                "content": [
                    {
                        "type": "tool_result",
                        "tool_use_id": "toolu_123",
                        "content": "command output here"
                    }
                ]
            }
        }"#;

        let entry: Result<SessionEntry, _> = serde_json::from_str(json);
        assert!(
            entry.is_ok(),
            "Should parse user message with array content"
        );

        if let Ok(SessionEntry::User { message, .. }) = entry {
            assert!(message.content.contains("command output here"));
        } else {
            panic!("Expected User entry");
        }
    }

    #[test]
    fn test_parse_user_message_with_nested_tool_result() {
        // tool_result content can also be an array of content blocks
        let json = r#"{
            "type": "user",
            "uuid": "test-uuid",
            "timestamp": "2026-01-08T15:23:03.096Z",
            "sessionId": "test-session",
            "message": {
                "role": "user",
                "content": [
                    {
                        "type": "tool_result",
                        "tool_use_id": "toolu_456",
                        "content": [
                            {"type": "text", "text": "file contents here"}
                        ]
                    }
                ]
            }
        }"#;

        let entry: Result<SessionEntry, _> = serde_json::from_str(json);
        assert!(
            entry.is_ok(),
            "Should parse user message with nested array tool_result content"
        );

        if let Ok(SessionEntry::User { message, .. }) = entry {
            assert!(message.content.contains("file contents here"));
        } else {
            panic!("Expected User entry");
        }
    }

    #[test]
    fn test_parse_progress_entry() {
        // Progress entries should parse as Unknown (not cause errors)
        let json = r#"{
            "type": "progress",
            "uuid": "test-uuid",
            "timestamp": "2026-01-08T15:23:03.096Z",
            "data": {"type": "bash_progress"},
            "toolUseID": "toolu_123"
        }"#;

        let entry: Result<SessionEntry, _> = serde_json::from_str(json);
        assert!(entry.is_ok(), "Progress entries should parse as Unknown");
        assert!(matches!(entry.unwrap(), SessionEntry::Unknown));
    }

    fn make_base(ts: &str) -> SessionEntryBase {
        SessionEntryBase {
            uuid: "test-uuid".to_string(),
            timestamp: ts.to_string(),
            session_id: None,
            cwd: None,
            version: None,
            git_branch: None,
            parent_uuid: None,
            is_sidechain: None,
            slug: None,
            is_api_error_message: None,
        }
    }

    fn tool_result_entry(content: serde_json::Value) -> SessionEntry {
        SessionEntry::User {
            base: make_base("2026-01-01T00:00:00Z"),
            message: serde_json::from_value(serde_json::json!({
                "role": "user",
                "content": content
            }))
            .unwrap(),
        }
    }

    #[test]
    fn message_rows_carry_the_call_id_and_error_of_a_tool_result() {
        let rows = extract_message_rows(&[tool_result_entry(serde_json::json!([
            { "type": "tool_result", "tool_use_id": "toolu_1", "is_error": true,
              "content": [{ "type": "text", "text": "permission denied" }] }
        ]))]);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].message_type, MessageType::ToolResult);
        assert_eq!(rows[0].content, "permission denied");
        assert_eq!(rows[0].tool_use_id.as_deref(), Some("toolu_1"));
        assert!(rows[0].is_error);
    }

    #[test]
    fn message_rows_split_an_entry_that_answers_several_calls() {
        let entries = [tool_result_entry(serde_json::json!([
            { "type": "tool_result", "tool_use_id": "toolu_a", "content": "first" },
            { "type": "tool_result", "tool_use_id": "toolu_b", "is_error": true, "content": "second" }
        ]))];
        let rows = extract_message_rows(&entries);
        let got: Vec<_> = rows
            .iter()
            .map(|r| (r.content.as_str(), r.tool_use_id.as_deref(), r.is_error))
            .collect();
        assert_eq!(
            got,
            vec![
                ("first", Some("toolu_a"), false),
                ("second", Some("toolu_b"), true)
            ]
        );
    }

    #[test]
    fn message_rows_keep_one_row_when_an_entry_has_text_besides_results() {
        let rows = extract_message_rows(&[tool_result_entry(serde_json::json!([
            { "type": "tool_result", "tool_use_id": "toolu_a", "content": "first" },
            { "type": "tool_result", "tool_use_id": "toolu_b", "content": "second" },
            { "type": "text", "text": "note" }
        ]))]);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].content, "first\nsecond\nnote");
        assert_eq!(rows[0].tool_use_id, None);
    }

    #[test]
    fn message_rows_give_a_tool_use_its_id() {
        let entries = vec![SessionEntry::assistant_fixture(
            make_base("2026-01-01T00:00:00Z"),
            "msg_1",
            vec![MessageContent::ToolUse {
                id: "toolu_x".to_string(),
                name: "Bash".to_string(),
                input: serde_json::json!({ "command": "ls" }),
            }],
            Some("tool_use"),
        )];
        let rows = extract_message_rows(&entries);
        assert_eq!(rows[0].message_type, MessageType::ToolUse);
        assert_eq!(rows[0].tool_use_id.as_deref(), Some("toolu_x"));
        assert!(rows[0].content.starts_with("[Bash] toolu_x - "));
    }

    #[test]
    fn test_extract_messages_empty() {
        assert_eq!(extract_messages(&[]), vec![]);
    }

    #[test]
    fn test_extract_messages_user_message() {
        let entries = vec![SessionEntry::User {
            base: make_base("2026-01-01T00:00:00Z"),
            message: UserMessage {
                role: "user".to_string(),
                content: "Hello Claude".to_string(),
                is_tool_result: false,
                images: vec![],
                tool_result_ids: vec![],
                tool_results: vec![],
            },
        }];
        let result = extract_messages(&entries);
        assert_eq!(result.len(), 1);
        assert_eq!(result[0].1, MessageType::User);
        assert_eq!(result[0].2, "Hello Claude");
        assert_eq!(result[0].0, "2026-01-01T00:00:00Z");
    }

    #[test]
    fn test_extract_messages_tool_result_user_entry() {
        let entries = vec![SessionEntry::User {
            base: make_base("2026-01-01T00:00:00Z"),
            message: UserMessage {
                role: "user".to_string(),
                content: "tool output here".to_string(),
                is_tool_result: true,
                images: vec![],
                tool_result_ids: vec![],
                tool_results: vec![],
            },
        }];
        let result = extract_messages(&entries);
        assert_eq!(result.len(), 1);
        assert_eq!(result[0].1, MessageType::ToolResult);
        assert_eq!(result[0].2, "tool output here");
        assert_eq!(result[0].0, "2026-01-01T00:00:00Z");
    }

    #[test]
    fn test_extract_messages_assistant_text() {
        let entries = vec![SessionEntry::assistant_fixture(
            make_base("2026-01-01T00:00:00Z"),
            "msg_1",
            vec![MessageContent::Text {
                text: "I can help with that.".to_string(),
            }],
            Some("end_turn"),
        )];
        let result = extract_messages(&entries);
        assert_eq!(result.len(), 1);
        assert_eq!(result[0].1, MessageType::Assistant);
        assert_eq!(result[0].2, "I can help with that.");
    }

    #[test]
    fn test_extract_messages_assistant_thinking() {
        let entries = vec![SessionEntry::assistant_fixture(
            make_base("2026-01-01T00:00:00Z"),
            "msg_1",
            vec![MessageContent::Thinking {
                thinking: "Let me reason through this...".to_string(),
                signature: None,
            }],
            None,
        )];
        let result = extract_messages(&entries);
        assert_eq!(result.len(), 1);
        assert_eq!(result[0].1, MessageType::Thinking);
        assert_eq!(result[0].2, "Let me reason through this...");
    }

    #[test]
    fn test_extract_messages_assistant_tool_use() {
        let entries = vec![SessionEntry::assistant_fixture(
            make_base("2026-01-01T00:00:00Z"),
            "msg_1",
            vec![MessageContent::ToolUse {
                id: "toolu_abc".to_string(),
                name: "Read".to_string(),
                input: serde_json::json!({"file_path": "/test/file.txt"}),
            }],
            Some("tool_use"),
        )];
        let result = extract_messages(&entries);
        assert_eq!(result.len(), 1);
        assert_eq!(result[0].1, MessageType::ToolUse);
        assert!(result[0].2.starts_with("[Read] toolu_abc - "));
        assert!(result[0].2.contains("file_path"));
    }

    #[test]
    fn test_extract_messages_assistant_tool_result_success() {
        let entries = vec![SessionEntry::assistant_fixture(
            make_base("2026-01-01T00:00:00Z"),
            "msg_1",
            vec![MessageContent::ToolResult {
                tool_use_id: "toolu_abc".to_string(),
                content: "file contents here".to_string(),
                is_error: Some(false),
            }],
            None,
        )];
        let result = extract_messages(&entries);
        assert_eq!(result.len(), 1);
        assert_eq!(result[0].1, MessageType::ToolResult);
        assert_eq!(result[0].2, "[Result] toolu_abc: file contents here");
    }

    #[test]
    fn test_extract_messages_assistant_tool_result_error() {
        let entries = vec![SessionEntry::assistant_fixture(
            make_base("2026-01-01T00:00:00Z"),
            "msg_1",
            vec![MessageContent::ToolResult {
                tool_use_id: "toolu_abc".to_string(),
                content: "command not found".to_string(),
                is_error: Some(true),
            }],
            None,
        )];
        let result = extract_messages(&entries);
        assert_eq!(result.len(), 1);
        assert_eq!(result[0].1, MessageType::ToolResult);
        assert_eq!(result[0].2, "[Error] toolu_abc: command not found");
    }

    #[test]
    fn test_extract_messages_assistant_tool_result_no_error_flag() {
        let entries = vec![SessionEntry::assistant_fixture(
            make_base("2026-01-01T00:00:00Z"),
            "msg_1",
            vec![MessageContent::ToolResult {
                tool_use_id: "toolu_abc".to_string(),
                content: "ok".to_string(),
                is_error: None,
            }],
            None,
        )];
        let result = extract_messages(&entries);
        assert_eq!(result.len(), 1);
        assert_eq!(result[0].1, MessageType::ToolResult);
        assert_eq!(result[0].2, "[Result] toolu_abc: ok");
    }

    #[test]
    fn test_extract_messages_unknown_entries_skipped() {
        let entries = vec![
            SessionEntry::Unknown,
            SessionEntry::User {
                base: make_base("2026-01-01T00:00:00Z"),
                message: UserMessage {
                    role: "user".to_string(),
                    content: "hi".to_string(),
                    is_tool_result: false,
                    images: vec![],
                    tool_result_ids: vec![],
                    tool_results: vec![],
                },
            },
            SessionEntry::Unknown,
        ];
        let result = extract_messages(&entries);
        assert_eq!(result.len(), 1);
        assert_eq!(result[0].1, MessageType::User);
    }

    #[test]
    fn test_extract_messages_mixed_content_in_one_assistant_message() {
        let entries = vec![SessionEntry::assistant_fixture(
            make_base("2026-01-01T00:00:00Z"),
            "msg_1",
            vec![
                MessageContent::Text {
                    text: "Let me read that file.".to_string(),
                },
                MessageContent::ToolUse {
                    id: "toolu_xyz".to_string(),
                    name: "Read".to_string(),
                    input: serde_json::json!({}),
                },
            ],
            Some("tool_use"),
        )];
        let result = extract_messages(&entries);
        assert_eq!(result.len(), 2);
        assert_eq!(result[0].1, MessageType::Assistant);
        assert_eq!(result[1].1, MessageType::ToolUse);
    }

    // ── System message tests ──────────────────────────────────────

    #[test]
    fn test_is_system_message_caveat() {
        assert!(is_system_content(
            "<local-command-caveat>Caveat: ...</local-command-caveat>"
        ));
    }

    #[test]
    fn test_is_system_message_stdout() {
        assert!(is_system_content(
            "<local-command-stdout>Set model to \x1b[1msonnet\x1b[22m</local-command-stdout>"
        ));
    }

    #[test]
    fn test_is_system_message_command_name() {
        assert!(is_system_content(
            "<command-name>/exit</command-name>\n<command-message>exit</command-message>"
        ));
    }

    #[test]
    fn test_is_system_message_task_notification() {
        assert!(is_system_content(
            "<task-notification>\n<task-id>abc</task-id>\n</task-notification>"
        ));
    }

    #[test]
    fn test_is_system_message_bash() {
        assert!(is_system_content("<bash-input>git status</bash-input>"));
        assert!(is_system_content(
            "<bash-stdout>On branch main</bash-stdout>"
        ));
    }

    #[test]
    fn test_is_system_message_regular_user() {
        assert!(!is_system_content("Hello Claude"));
        assert!(!is_system_content("check our backlog"));
        assert!(!is_system_content("<p>HTML but not a system tag</p>"));
    }

    #[test]
    fn test_clean_system_message_stdout_with_ansi() {
        let content =
            "<local-command-stdout>Set model to \x1b[1msonnet (claude-sonnet-4-5-20250929)\x1b[22m</local-command-stdout>";
        assert_eq!(
            clean_system_message(content),
            "Set model to sonnet (claude-sonnet-4-5-20250929)"
        );
    }

    #[test]
    fn test_clean_system_message_caveat_hidden() {
        let content = "<local-command-caveat>Caveat: DO NOT respond.</local-command-caveat>";
        assert_eq!(clean_system_message(content), "");
    }

    #[test]
    fn test_clean_system_message_caveat_plus_stdout() {
        let content = "<local-command-caveat>Caveat</local-command-caveat><local-command-stdout>Bye!</local-command-stdout>";
        assert_eq!(clean_system_message(content), "Bye!");
    }

    #[test]
    fn test_clean_system_message_command_no_args() {
        let content = "<command-name>/model</command-name>\n            <command-message>model</command-message>\n            <command-args></command-args>";
        assert_eq!(clean_system_message(content), "/model");
    }

    #[test]
    fn test_clean_system_message_command_with_args() {
        let content = "<command-message>plan-ceo-review</command-message>\n<command-name>/plan-ceo-review</command-name>\n<command-args> \"/Users/me/docs/summary.md\"</command-args>";
        assert_eq!(
            clean_system_message(content),
            "/plan-ceo-review \"/Users/me/docs/summary.md\""
        );
    }

    #[test]
    fn test_clean_system_message_task_notification() {
        let content = "<task-notification>\n<task-id>abc</task-id>\n<status>completed</status>\n<summary>Build finished</summary>\n</task-notification>";
        let cleaned = clean_system_message(content);
        assert!(cleaned.contains("completed"));
        assert!(cleaned.contains("Build finished"));
    }

    #[test]
    fn test_extract_messages_system_stdout() {
        let entries = vec![SessionEntry::User {
            base: make_base("2026-01-01T00:00:00Z"),
            message: UserMessage {
                role: "user".to_string(),
                content: "<local-command-stdout>Session renamed to: my-task</local-command-stdout>"
                    .to_string(),
                is_tool_result: false,
                images: vec![],
                tool_result_ids: vec![],
                tool_results: vec![],
            },
        }];
        let result = extract_messages(&entries);
        assert_eq!(result.len(), 1);
        assert_eq!(result[0].1, MessageType::System);
        assert_eq!(result[0].2, "Session renamed to: my-task");
    }

    #[test]
    fn test_extract_messages_caveat_only_hidden() {
        let entries = vec![SessionEntry::User {
            base: make_base("2026-01-01T00:00:00Z"),
            message: UserMessage {
                role: "user".to_string(),
                content: "<local-command-caveat>Caveat: DO NOT respond to these messages.</local-command-caveat>".to_string(),
                is_tool_result: false,
                images: vec![],
                tool_result_ids: vec![],
                tool_results: vec![],
            },
        }];
        let result = extract_messages(&entries);
        assert_eq!(result.len(), 0, "Caveat-only messages should be hidden");
    }

    #[test]
    fn test_extract_messages_command_name_hidden() {
        // /exit command produces empty cleaned content (command-args is hidden)
        let entries = vec![SessionEntry::User {
            base: make_base("2026-01-01T00:00:00Z"),
            message: UserMessage {
                role: "user".to_string(),
                content: "<command-name>/exit</command-name>\n<command-message>exit</command-message>\n<command-args></command-args>".to_string(),
                is_tool_result: false,
                images: vec![],
                tool_result_ids: vec![],
                tool_results: vec![],
            },
        }];
        let result = extract_messages(&entries);
        assert_eq!(result.len(), 1);
        assert_eq!(result[0].1, MessageType::System);
        assert!(result[0].2.contains("/exit"));
    }

    // ── Custom title tests ────────────────────────────────────────

    #[test]
    fn test_parse_custom_title_entry() {
        let json = r#"{"type":"custom-title","customTitle":"my-task","sessionId":"abc-123"}"#;
        let entry: Result<SessionEntry, _> = serde_json::from_str(json);
        assert!(entry.is_ok());
        if let Ok(SessionEntry::CustomTitle {
            custom_title,
            session_id,
        }) = entry
        {
            assert_eq!(custom_title, "my-task");
            assert_eq!(session_id, "abc-123");
        } else {
            panic!("Expected CustomTitle entry");
        }
    }

    #[test]
    fn native_custom_title_checked_scan_reports_read_failure() {
        struct FailingReader;
        impl Read for FailingReader {
            fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
                Err(std::io::Error::other("injected read failure"))
            }
        }
        let (titles, result) = scan_native_titles(FailingReader);
        assert_eq!(titles, NativeTitles::default());
        assert!(result.is_err());
    }

    #[test]
    fn native_custom_title_checked_scan_keeps_title_before_invalid_utf8() {
        let mut bytes = br#"{"type":"custom-title","customTitle":"kept","sessionId":"s"}"#.to_vec();
        bytes.extend_from_slice(b"\n\xff\n");
        bytes
            .extend_from_slice(br#"{"type":"custom-title","customTitle":"after","sessionId":"s"}"#);
        let (titles, result) = scan_native_titles(std::io::Cursor::new(bytes));
        result.unwrap();
        assert_eq!(titles.custom, Some("kept".to_string()));
    }

    #[test]
    fn native_custom_title_scans_with_bounded_read_buffers() {
        struct BoundedReads(std::io::Cursor<Vec<u8>>);
        impl Read for BoundedReads {
            fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
                assert!(buf.len() <= 8192, "scan attempted a file-sized read buffer");
                self.0.read(buf)
            }
        }
        let mut bytes = b"{}\n".repeat(100_000);
        bytes.extend_from_slice(br#"{"type":"custom-title","customTitle":"kept","sessionId":"s"}"#);
        let (titles, result) = scan_native_titles(BoundedReads(std::io::Cursor::new(bytes)));
        result.unwrap();
        assert_eq!(titles.custom, Some("kept".to_string()));
    }

    #[test]
    fn native_custom_title_from_file_returns_the_last_title() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("session.jsonl");
        std::fs::write(
            &path,
            concat!(
                r#"{"type":"custom-title","customTitle":"first","sessionId":"s"}"#,
                "\r\n",
                r#"{"type":"user","note":"mentions \"custom-title\" in text"}"#,
                "\n",
                r#"{"type":"custom-title","customTitle":"second","sessionId":"s"}"#,
            ),
        )
        .unwrap();

        assert_eq!(
            get_native_custom_title_from_file(&path),
            Some("second".to_string())
        );
    }

    #[test]
    fn native_custom_title_from_file_stops_at_the_first_invalid_utf8_line() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("session.jsonl");
        let mut bytes = br#"{"type":"custom-title","customTitle":"kept","sessionId":"s"}"#.to_vec();
        bytes.extend_from_slice(b"\n{\"type\":\"user\",\"bad\":\"\xff\"}\n");
        bytes.extend_from_slice(
            br#"{"type":"custom-title","customTitle":"unread","sessionId":"s"}"#,
        );
        std::fs::write(&path, bytes).unwrap();

        assert_eq!(
            get_native_custom_title_from_file(&path),
            Some("kept".to_string())
        );
    }

    #[test]
    fn test_parse_ai_title_entry() {
        let json = r#"{"type":"ai-title","aiTitle":"Fix login bug","sessionId":"abc-123"}"#;
        match serde_json::from_str::<SessionEntry>(json) {
            Ok(SessionEntry::AiTitle {
                ai_title,
                session_id,
            }) => {
                assert_eq!(ai_title, "Fix login bug");
                assert_eq!(session_id, "abc-123");
            }
            other => panic!("Expected AiTitle entry, got {:?}", other),
        }
    }

    #[test]
    fn native_titles_scan_reads_ai_title_alone() {
        let bytes = br#"{"type":"ai-title","aiTitle":"generated","sessionId":"s"}"#.to_vec();
        let (titles, result) = scan_native_titles(std::io::Cursor::new(bytes));
        result.unwrap();
        assert_eq!(
            titles,
            NativeTitles {
                custom: None,
                ai: Some("generated".to_string()),
            }
        );
    }

    #[test]
    fn native_titles_scan_keeps_the_last_of_each_kind() {
        let bytes = concat!(
            r#"{"type":"ai-title","aiTitle":"first ai","sessionId":"s"}"#,
            "\n",
            r#"{"type":"custom-title","customTitle":"renamed","sessionId":"s"}"#,
            "\n",
            r#"{"type":"ai-title","aiTitle":"second ai","sessionId":"s"}"#,
            "\n",
        );
        let (titles, result) = scan_native_titles(std::io::Cursor::new(bytes));
        result.unwrap();
        assert_eq!(
            titles,
            NativeTitles {
                custom: Some("renamed".to_string()),
                ai: Some("second ai".to_string()),
            }
        );
    }

    #[test]
    fn test_get_native_custom_title_found() {
        let entries = vec![
            SessionEntry::Unknown,
            SessionEntry::CustomTitle {
                custom_title: "old-name".to_string(),
                session_id: "s1".to_string(),
            },
            SessionEntry::Unknown,
            SessionEntry::CustomTitle {
                custom_title: "latest-name".to_string(),
                session_id: "s1".to_string(),
            },
        ];
        // Should return the last one (reading from end)
        assert_eq!(
            get_native_custom_title(&entries),
            Some("latest-name".to_string())
        );
    }

    #[test]
    fn test_get_native_custom_title_not_found() {
        let entries = vec![SessionEntry::Unknown];
        assert_eq!(get_native_custom_title(&entries), None);
    }

    #[test]
    fn rows_read_on_several_threads_are_those_of_a_plain_read() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("t.jsonl");
        let mut text = String::new();
        for i in 0..3000 {
            text += &format!(
                "{{\"type\":\"user\",\"uuid\":\"u{i}\",\"timestamp\":\"t{i}\",\"message\":{{\"role\":\"user\",\"content\":\"question {i} {}\"}}}}\n",
                "中".repeat(300)
            );
            text += "not json\n\r\n";
            text += &format!(
                "{{\"type\":\"assistant\",\"uuid\":\"a{i}\",\"timestamp\":\"t{i}\",\"message\":{{\"role\":\"assistant\",\"model\":\"m\",\"id\":\"m{i}\",\"content\":[{{\"type\":\"text\",\"text\":\"answer {i}\"}},{{\"type\":\"tool_use\",\"id\":\"c{i}\",\"name\":\"Bash\",\"input\":{{}}}}]}}}}\n"
            );
        }
        // The last line has no newline yet.
        let text = text.trim_end();
        std::fs::write(&path, text).unwrap();
        assert!(text.len() > 2 * 1024 * 1024);

        let plain = extract_message_rows(&parse_all_entries(&path).unwrap());
        assert_eq!(plain.len(), 9000);
        let mut progress = Vec::new();
        let rows = message_rows_with_progress(&path, |_| true, &mut |read, total| {
            progress.push((read, total))
        });
        assert_eq!(rows.unwrap(), plain);
        assert!(progress.is_sorted());
        assert_eq!(
            progress.last(),
            Some(&(text.len() as u64, text.len() as u64))
        );

        let no_tools = |row: &MessageRow| row.message_type != MessageType::ToolUse;
        let rows = message_rows_with_progress(&path, no_tools, &mut |_, _| {}).unwrap();
        assert_eq!(rows.len(), 6000);

        std::fs::write(&path, b"{}\n\xff\xfe\n").unwrap();
        assert!(parse_all_entries(&path).is_err());
        assert!(message_rows_with_progress(&path, |_| true, &mut |_, _| {}).is_err());
    }
}
