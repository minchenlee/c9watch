use crate::session::sent_by::AgentMessagePart;
use crate::session::tool_calls::{ToolCall, ToolResultFacts};
use crate::session::{ImageBlock, MessageType, SessionProvider};
use serde::Serialize;
use std::path::Path;
use std::time::{Duration, Instant};

/// Conversation structure
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Conversation {
    pub session_id: String,
    pub provider: SessionProvider,
    pub messages: Vec<ConversationMessage>,
}

/// Byte-level load progress for a conversation parse.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConversationProgress {
    pub session_id: String,
    pub provider: Option<SessionProvider>,
    /// WS request correlation id; omitted for Tauri events.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub request_id: Option<u64>,
    pub bytes_read: u64,
    pub bytes_total: u64,
}

/// Individual message in a conversation
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConversationMessage {
    pub timestamp: String,
    pub message_type: MessageType,
    pub content: String,
    /// Images attached to this message (screenshots pasted by the user)
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub images: Vec<ImageBlock>,
    /// The tool call a tool use or tool result row belongs to, where the
    /// transcript records it apart from the text.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_use_id: Option<String>,
    /// A tool result the transcript marks as an error.
    #[serde(skip_serializing_if = "is_false")]
    pub is_error: bool,
    /// Tool use rows: the call, read (`session::tool_calls`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_call: Option<ToolCall>,
    /// Tool result rows: the result, read (`session::tool_calls`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_result: Option<ToolResultFacts>,
    /// User rows another agent sent: who sent each part
    /// (`session::sent_by`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sent_by: Option<Vec<AgentMessagePart>>,
}

fn is_false(value: &bool) -> bool {
    !*value
}

impl ConversationMessage {
    /// A text message with no images.
    pub(crate) fn text(timestamp: String, message_type: MessageType, content: String) -> Self {
        Self {
            timestamp,
            message_type,
            content,
            images: Vec::new(),
            tool_use_id: None,
            is_error: false,
            tool_call: None,
            tool_result: None,
            sent_by: None,
        }
    }
}

/// Adds what every client reads from the rows the same way: tool calls
/// and their results (`tool_calls`), and who sent a user turn that another
/// agent typed (`sent_by`).
pub fn annotate(messages: &mut [ConversationMessage]) {
    super::tool_calls::annotate(messages);
    for message in messages.iter_mut() {
        if message.message_type == MessageType::User {
            message.sent_by = super::sent_by::parse(&message.content);
        }
    }
}

/// Get conversation data by provider-scoped identity when available.
///
/// The provider argument is optional for backward compatibility with older
/// clients. New clients should pass it so an opaque ID cannot select a
/// transcript from the wrong provider namespace.
pub fn get_conversation_data_for_provider_with_progress(
    session_id: &str,
    provider: Option<SessionProvider>,
    include_tools: bool,
    on_progress: &mut dyn FnMut(u64, u64),
) -> Result<Conversation, String> {
    let home_dir = dirs::home_dir().ok_or("Failed to get home directory")?;
    let mut conversation =
        get_conversation_data_in(&home_dir, session_id, provider, include_tools, on_progress)?;
    // The app and the phone read this: send nothing twice.
    super::tool_calls::compact(&mut conversation.messages);
    Ok(conversation)
}

/// `get_conversation_data_for_provider_with_progress` with Claude Code
/// transcripts read under the user home `home_dir`. The other providers
/// read their own stores, as there.
pub fn get_conversation_data_in(
    home_dir: &Path,
    session_id: &str,
    provider: Option<SessionProvider>,
    include_tools: bool,
    on_progress: &mut dyn FnMut(u64, u64),
) -> Result<Conversation, String> {
    let mut last_read = u64::MAX;
    let mut last_at = Instant::now()
        .checked_sub(Duration::from_secs(1))
        .unwrap_or_else(Instant::now);
    let mut report = |read: u64, total: u64| {
        let step = total.saturating_div(50).max(256 * 1024);
        let due = last_read == u64::MAX
            || read >= total
            || read.saturating_sub(last_read) >= step
            || last_at.elapsed() >= Duration::from_millis(80);
        if due {
            last_read = read;
            last_at = Instant::now();
            on_progress(read, total);
        }
    };

    let mut conversation = super::adapters::registry().conversation(
        home_dir,
        session_id,
        provider,
        include_tools,
        &mut report,
    )?;
    annotate(&mut conversation.messages);
    Ok(conversation)
}

/// Get conversation data with progress reporting and optional tool records.
pub fn get_conversation_data_with_progress(
    session_id: &str,
    include_tools: bool,
    on_progress: &mut dyn FnMut(u64, u64),
) -> Result<Conversation, String> {
    get_conversation_data_for_provider_with_progress(session_id, None, include_tools, on_progress)
}

/// Backward-compatible provider-aware lookup, for the CLI. Callers receive
/// the complete conversation, including tool records, in the full form
/// (every `toolCall.input` and `toolResult.output` given as is).
pub fn get_conversation_data_for_provider(
    session_id: &str,
    provider: Option<SessionProvider>,
) -> Result<Conversation, String> {
    let home_dir = dirs::home_dir().ok_or("Failed to get home directory")?;
    let mut conversation =
        get_conversation_data_in(&home_dir, session_id, provider, true, &mut |_, _| {})?;
    super::tool_calls::expand(&mut conversation.messages);
    Ok(conversation)
}

/// Backward-compatible ID-only lookup for CLI callers and old clients.
pub fn get_conversation_data(session_id: &str) -> Result<Conversation, String> {
    get_conversation_data_for_provider(session_id, None)
}
