//! `c9watch report`: an opt-in status entry for harness hooks (roadmap M10).
//!
//! A hook the user adds to their own harness config runs `c9watch report`,
//! which folds one event into a small state file per session under
//! `<data dir>/com.minchenlee.c9watch/reports/` (folder 0700, files 0600,
//! no symbolic links, `flock`-locked, size-bounded; the same IO rules as the
//! Claude Code hook bridge). Detection reads the files on every poll.
//!
//! What a report may carry is fixed: a source name, a session id, a state
//! (`working`, `waiting`, `idle`, `ended`), a tool name for a wait, an agent
//! id, and for a source without an adapter a project path. A harness payload
//! is parsed into [`HarnessPayload`], which names only the fields read;
//! prompts, commands, tool input and output, messages and every other field
//! are skipped by the parser and never stored.
//!
//! How a report combines with install-free detection:
//!
//! - **Codex, Cursor and Grok Build** (sources with an adapter): a report only changes a
//!   session the adapter lists, so liveness, `killed` and `pid reuse` stay
//!   the adapter's. An open wait shows `NeedsAttention` at once. The Codex
//!   35 s escalation guess is dropped for a call when the hook saw the
//!   session move on after it (a tool result, a new model request, a turn
//!   end). A wait ends early when the transcript says the turn ended after
//!   the wait began. `ended` changes nothing: the adapter decides.
//! - **Any other source** ([`SessionProvider::Reported`]): the report is the
//!   whole session. It is listed by `c9watch list` and friends and by the
//!   app, and it disappears when it reports `ended` or has sent nothing for
//!   [`UNREGISTERED_TTL_MS`].
//!
//! `report` never answers a permission: it prints nothing and always exits 0
//! for a harness payload, so a hook that runs it makes no decision.

use super::enrichment::Session;
use super::source::{
    health_from_last_timestamp, AgentKind, SessionIdentity, SessionKind, SessionProvider,
    SessionSurface,
};
use super::SessionStatus;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// Version of the state file. A file with another version is ignored.
pub const REPORT_SCHEMA: u32 = 1;
/// Folder under the app data folder.
pub const REPORT_DIR_NAME: &str = "reports";
/// A report on a Codex, Cursor or Grok Build session is used while it is this fresh.
pub const ADAPTER_TTL_MS: i64 = 24 * 60 * 60 * 1000;
/// A source without an adapter disappears after this long without a report.
pub const UNREGISTERED_TTL_MS: i64 = 60 * 60 * 1000;
/// A wait ends when the transcript's turn ended this long after it began.
pub const TURN_END_GRACE_MS: i64 = 2_000;
/// How long a subagent's approval wait can show, from when it began. A
/// denial inside a Codex subagent sends no event (captured, Codex 0.174.0):
/// a subagent that is denied and never continues would otherwise show
/// waiting for as long as its thread is live.
pub const SUBAGENT_WAIT_MAX_MS: i64 = 60 * 60 * 1000;
/// State files untouched this long are removed on the next write or read.
const STALE_FILE_MS: i64 = 7 * 24 * 60 * 60 * 1000;
/// A report dated more than this after now is not used, and its file is
/// removed (a clock that jumped back, or a forged time). Within it, a report
/// in the future counts as just now.
pub const FUTURE_SKEW_MS: i64 = 5 * 60 * 1000;
const MAX_STATE_BYTES: u64 = 16 * 1024;
/// A harness payload larger than this is not parsed (and is ignored); the
/// rest of the input is still read and discarded, so the harness never sees
/// a closed pipe. Codex `PostToolUse` carries the tool output, and its event
/// must still close a wait, so the limit is generous; serde skips the fields
/// it does not name without keeping them.
const MAX_PAYLOAD_BYTES: u64 = 64 * 1024 * 1024;
const MAX_WAITS: usize = 32;
/// At most this many records are used per read: open waits first, then the
/// newest. The whole folder is scanned before the cut.
pub const MAX_FILES_READ: usize = 512;
const MAX_TOOL_NAME: usize = 64;
const MAX_PROJECT_PATH: usize = 4096;

/// The harnesses whose hook payloads `report --from` reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Harness {
    Codex,
    Cursor,
    /// Grok Build CLI 1.x (`~/.grok/hooks/*.json`). Written from its hook
    /// guide only (open-source grok-build 2bdd1d6,
    /// `crates/codegen/xai-grok-pager/docs/user-guide/10-hooks.md`);
    /// checked against real 1.0.45 events (`captured-grok-build-1.0.45`).
    Grok,
    /// Qwen Code (`~/.qwen/settings.json` `hooks`). Read from real hook
    /// payloads of Qwen Code 0.30.6 (2026-12-18). c9watch has no Qwen Code
    /// adapter: its sessions are rows of their own (source `qwen`).
    Qwen,
}

impl Harness {
    /// The harnesses with an adapter.
    pub const ALL: [Harness; 3] = [Harness::Codex, Harness::Cursor, Harness::Grok];

    pub fn source(self) -> &'static str {
        match self {
            Harness::Codex => "codex",
            Harness::Cursor => "cursor",
            Harness::Grok => "grok",
            Harness::Qwen => "qwen",
        }
    }

    /// Whether `source` is a harness with an adapter: its reports change
    /// the adapter's sessions and are never rows of their own.
    pub fn is_adapter_source(source: &str) -> bool {
        Harness::ALL.iter().any(|h| h.source() == source)
    }
}

/// The base state of a reported session; a wait is kept apart in `waits`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BaseState {
    Working,
    Idle,
    Ended,
}

/// The state a flag-form report sets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReportState {
    Working,
    Waiting,
    Idle,
    Ended,
}

/// One open wait for the user (an approval).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReportWait {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_id: Option<String>,
    pub since_ms: i64,
    /// Grok Build only: the tool calls ([`PendingCall::call`]) pending when
    /// the wait opened, not yet answered. The prompt is about one of them,
    /// so the wait ends when all have a result. Empty: none was known.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub calls: Vec<String>,
    /// Grok Build only: c9watch cannot tell which call this prompt is
    /// about, so no tool result ends it ([`GrokState::unsure`]).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub unpaired: bool,
}

/// The state file of one reported session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReportRecord {
    pub schema: u32,
    pub source: String,
    pub session_id: String,
    pub state: BaseState,
    /// When `state` last changed.
    pub state_since_ms: i64,
    /// When the last report arrived.
    pub updated_ms: i64,
    /// Last event that means the session moved past its tool calls: a tool
    /// result, a new model request, a prompt or a turn end.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub progress_ms: Option<i64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub waits: Vec<ReportWait>,
    /// When a start, a prompt, an interrupt or the end of this session last
    /// ended its waits. Its subagents' waits begun until then end too
    /// (read with the subagents' own records, [`codex_wait`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subagent_waits_cleared_ms: Option<i64>,
    /// Only for a source without an adapter.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_path: Option<String>,
    /// Grok Build only; empty, and left out of the file, for other sources.
    #[serde(flatten)]
    pub grok: GrokState,
}

/// What a Grok Build record keeps to tell which tool call a prompt is
/// about ([`ingest`]). Every field is left out of the file while empty.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GrokState {
    /// The session ids of the subagents this session started and that have
    /// not stopped (from its own `SubagentStart`, whose `subagentId` is the
    /// child session's id, or a linked subagent's; removed on the child's
    /// `SubagentStop`). At most [`MAX_SUBAGENTS`], newest kept. A subagent's
    /// approval prompt arrives on this session, its tool results on its own
    /// id; this list ties the two. Any turn end of the subagent
    /// (`SubagentStop`, `StopCancelled`, `StopFailure`) or the session's own
    /// user interrupt moves it to `stopped_subagents`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub subagents: Vec<String>,
    /// Subagents unlinked at their `SubagentStop`. Grok Build can still wake
    /// one (its stop blocked by another hook, or woken again): its next event
    /// links it again. At most [`MAX_SUBAGENTS`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stopped_subagents: Vec<String>,
    /// The last event of a subagent in either list. With none for
    /// [`SUBAGENT_SILENCE_MS`], both lists are cleared and the subagents'
    /// pending calls end ([`expire_subagents`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subagents_seen_ms: Option<i64>,
    /// Tool calls of this session and its linked subagents whose
    /// `PreToolUse` was seen and whose result was not (at most
    /// [`MAX_PENDING_CALLS`]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pending_calls: Vec<PendingCall>,
    /// A `PreToolUse` was seen for this session or a linked subagent, so its
    /// tool calls are paired.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub pre_seen: bool,
    /// c9watch may have missed a tool call of this session (a pending call
    /// dropped, a result whose `PreToolUse` was not seen, a `PreToolUse`
    /// with no id, an event of a subagent with no known parent, or an event
    /// that could not be recorded). Until the session's turn is over with no
    /// subagent left, every wait is unpaired.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub unsure: bool,
    /// The newest noted loss ([`GROK_LOSSES_FILE`]) this record took in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub loss_seen_ms: Option<i64>,
    /// Waits a tool result ended in the last [`ENDED_WAIT_MEMORY_MS`]: a loss
    /// noted later from before that end opens them again, unpaired.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ended_waits: Vec<EndedWait>,
}

/// A Grok Build wait a tool result ended.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EndedWait {
    pub since_ms: i64,
    pub ended_ms: i64,
}

impl ReportRecord {
    fn new(source: &str, session_id: &str, now_ms: i64) -> Self {
        ReportRecord {
            schema: REPORT_SCHEMA,
            source: source.to_string(),
            session_id: session_id.to_string(),
            state: BaseState::Idle,
            state_since_ms: now_ms,
            updated_ms: now_ms,
            progress_ms: None,
            waits: Vec::new(),
            subagent_waits_cleared_ms: None,
            project_path: None,
            grok: GrokState::default(),
        }
    }

    fn set_state(&mut self, state: BaseState, now_ms: i64) {
        if self.state != state {
            self.state = state;
            self.state_since_ms = now_ms;
        }
    }

    /// Grok Build: the waits the session's own turn end does not end: a
    /// wait with a linked subagent's call pending (kept with only those
    /// calls) and, while a subagent is linked or one with no known parent
    /// was seen (`orphans`), an unpaired wait.
    fn waits_past_turn(&self, orphans: bool) -> Vec<ReportWait> {
        let subagents = orphans || !self.grok.subagents.is_empty();
        self.waits
            .iter()
            .filter_map(|wait| {
                if wait.unpaired {
                    return subagents.then(|| wait.clone());
                }
                let calls: Vec<String> = wait
                    .calls
                    .iter()
                    .filter(|c| self.subagent_call_pending(c))
                    .cloned()
                    .collect();
                (!calls.is_empty()).then(|| ReportWait {
                    calls,
                    ..wait.clone()
                })
            })
            .collect()
    }

    fn subagent_call_pending(&self, call: &str) -> bool {
        self.grok
            .pending_calls
            .iter()
            .any(|p| p.call == call && p.agent.is_some())
    }

    /// Grok Build: whether a wait may outlast a turn end the session's own
    /// files show: an unpaired wait, or one with a subagent's call pending.
    pub fn has_wait_past_turn(&self) -> bool {
        self.waits
            .iter()
            .any(|w| w.unpaired || w.calls.iter().any(|c| self.subagent_call_pending(c)))
    }

    /// The open waits; none once the session ended.
    pub fn open_waits(&self) -> &[ReportWait] {
        if self.state == BaseState::Ended {
            &[]
        } else {
            &self.waits
        }
    }

    /// The status this record shows on its own (a source without adapter).
    pub fn status(&self) -> Option<SessionStatus> {
        match self.state {
            BaseState::Ended => None,
            _ if !self.waits.is_empty() => Some(SessionStatus::NeedsAttention),
            BaseState::Working => Some(SessionStatus::Working),
            BaseState::Idle => Some(SessionStatus::WaitingForInput),
        }
    }
}

/// A harness event, reduced to what it means for the status.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// The session started or resumed.
    Start,
    /// The user sent a prompt: a turn starts, waits end.
    Prompt,
    /// The harness is about to ask the user to approve a tool.
    AskApproval {
        tool_name: Option<String>,
        agent_id: Option<String>,
    },
    /// A tool returned: a wait for the same tool ends.
    ToolDone {
        tool_name: Option<String>,
        agent_id: Option<String>,
    },
    /// A new model request: every tool call of that agent was answered.
    ModelRequest { agent_id: Option<String> },
    /// A subagent finished (Codex `SubagentStop`): its waits end.
    AgentDone { agent_id: Option<String> },
    /// Anything else that only shows the session is busy.
    Activity,
    /// The turn of the main thread ended: its waits end. A subagent's wait
    /// stays: Codex can end the parent's turn while a subagent still waits
    /// for approval (captured, subagent-denied-then-approved.jsonl line 46).
    TurnEnd,
    /// The user interrupted the turn (Codex `Interrupt`, also sent when an
    /// approval is denied from the main thread's prompt): every wait ends.
    Interrupted,
    /// The session ended.
    End,
    /// An event that says nothing about the status.
    Ignore,
}

/// Folds one event into `record`. `None` means nothing to write.
pub fn apply(
    record: Option<ReportRecord>,
    event: &Event,
    ctx: &Ctx,
    now_ms: i64,
) -> Option<ReportRecord> {
    if *event == Event::Ignore {
        return None;
    }
    let revives = matches!(event, Event::Start | Event::Prompt);
    let mut record = match record {
        Some(r) if r.state == BaseState::Ended && !revives => return None,
        Some(r) if r.state == BaseState::Ended => {
            ReportRecord::new(&ctx.source, &ctx.session_id, now_ms)
        }
        Some(r) => r,
        None => ReportRecord::new(&ctx.source, &ctx.session_id, now_ms),
    };
    record.updated_ms = now_ms;
    if ctx.project_path.is_some() {
        record.project_path = ctx.project_path.clone();
    }
    let wake = |r: &mut ReportRecord| {
        if r.state == BaseState::Idle {
            r.set_state(BaseState::Working, now_ms);
        }
    };
    match event {
        // A new or resumed session has nothing waiting yet.
        Event::Start => {
            record.waits.clear();
            record.subagent_waits_cleared_ms = Some(now_ms);
        }
        Event::Prompt => {
            record.waits.clear();
            record.subagent_waits_cleared_ms = Some(now_ms);
            record.progress_ms = Some(now_ms);
            record.set_state(BaseState::Working, now_ms);
        }
        Event::AskApproval {
            tool_name,
            agent_id,
        } => {
            wake(&mut record);
            if record.waits.len() < MAX_WAITS {
                record.waits.push(ReportWait {
                    tool_name: tool_name.clone(),
                    agent_id: agent_id.clone(),
                    since_ms: now_ms,
                    calls: Vec::new(),
                    unpaired: false,
                });
            }
        }
        Event::ToolDone {
            tool_name,
            agent_id,
        } => {
            // The first wait of the same agent (none = the main thread) for
            // the same tool name: Codex's PermissionRequest carries no call
            // id (`tool_use_id` is on PreToolUse and PostToolUse only).
            if let Some(i) = record.waits.iter().position(|w| {
                w.agent_id == *agent_id && (w.tool_name.is_none() || w.tool_name == *tool_name)
            }) {
                record.waits.remove(i);
            }
            record.progress_ms = Some(now_ms);
            wake(&mut record);
        }
        Event::ModelRequest { agent_id } => {
            // A new model request of an agent means its tool calls were
            // answered (approved or denied). Only that agent's waits end: a
            // subagent's PermissionRequest carries its `agent_id`, and the
            // main thread's has none (captured from Codex 0.174.0,
            // tests/fixtures/hook-events/captured-2026-12-04). Another
            // agent's model request says nothing about this wait.
            record.waits.retain(|w| w.agent_id != *agent_id);
            record.progress_ms = Some(now_ms);
            wake(&mut record);
        }
        Event::AgentDone { agent_id } => {
            if agent_id.is_some() {
                record.waits.retain(|w| w.agent_id != *agent_id);
            }
        }
        Event::Activity => wake(&mut record),
        Event::TurnEnd => {
            record.waits.retain(|w| w.agent_id.is_some());
            record.progress_ms = Some(now_ms);
            record.set_state(BaseState::Idle, now_ms);
        }
        Event::Interrupted => {
            record.waits.clear();
            record.subagent_waits_cleared_ms = Some(now_ms);
            record.progress_ms = Some(now_ms);
            record.set_state(BaseState::Idle, now_ms);
        }
        Event::End => {
            record.waits.clear();
            record.subagent_waits_cleared_ms = Some(now_ms);
            record.set_state(BaseState::Ended, now_ms);
        }
        Event::Ignore => unreachable!(),
    }
    Some(record)
}

/// Sets the state a flag-form report names. Repeating a state keeps its
/// start time.
pub fn apply_state(
    record: Option<ReportRecord>,
    state: ReportState,
    tool_name: Option<String>,
    ctx: &Ctx,
    now_ms: i64,
) -> ReportRecord {
    let mut record = match record {
        Some(r) if r.state != BaseState::Ended => r,
        _ => ReportRecord::new(&ctx.source, &ctx.session_id, now_ms),
    };
    record.updated_ms = now_ms;
    if ctx.project_path.is_some() {
        record.project_path = ctx.project_path.clone();
    }
    match state {
        ReportState::Waiting => {
            record.set_state(BaseState::Working, now_ms);
            let same = record.waits.len() == 1 && record.waits[0].tool_name == tool_name;
            if !same {
                record.waits = vec![ReportWait {
                    tool_name,
                    agent_id: None,
                    since_ms: now_ms,
                    calls: Vec::new(),
                    unpaired: false,
                }];
            }
        }
        ReportState::Working | ReportState::Idle | ReportState::Ended => {
            if !record.waits.is_empty() {
                record.progress_ms = Some(now_ms);
            }
            record.waits.clear();
            record.set_state(
                match state {
                    ReportState::Working => BaseState::Working,
                    ReportState::Idle => BaseState::Idle,
                    _ => BaseState::Ended,
                },
                now_ms,
            );
        }
    }
    record
}

/// Who a report is about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ctx {
    pub source: String,
    pub session_id: String,
    pub project_path: Option<String>,
}

// ── Harness payloads ────────────────────────────────────────────────

/// The only fields read from a harness hook payload. serde skips every
/// other field (prompt, command, tool_input, tool_response, output,
/// last_assistant_message, user_email, …) without keeping it.
#[derive(Debug, Default, Deserialize)]
pub struct HarnessPayload {
    #[serde(default)]
    pub hook_event_name: Option<String>,
    /// Codex; Cursor `sessionStart` / `sessionEnd`.
    #[serde(default)]
    pub session_id: Option<String>,
    /// Cursor.
    #[serde(default)]
    pub conversation_id: Option<String>,
    /// Read only for the session id in its file name; never stored.
    #[serde(default)]
    pub transcript_path: Option<String>,
    #[serde(default)]
    pub tool_name: Option<String>,
    #[serde(default)]
    pub agent_id: Option<String>,
    /// Codex `SubagentStop`: the subagent's rollout. Read only for the
    /// subagent's thread id in its file name; never stored.
    #[serde(default)]
    pub agent_transcript_path: Option<String>,
    /// Grok Build: its payload keys are camelCase (`hook_event_name` is the
    /// one snake_case key). Separate fields, not aliases, so a payload with
    /// both spellings still parses.
    #[serde(default, rename = "sessionId")]
    pub session_id_camel: Option<String>,
    /// Grok Build.
    #[serde(default, rename = "toolName")]
    pub tool_name_camel: Option<String>,
    /// Grok Build `Notification`: `permission_prompt`, `idle_prompt`, ...
    #[serde(default, rename = "notificationType")]
    pub notification_type: Option<String>,
    /// Grok Build: present on an event that fired inside a subagent, and on
    /// the parent's `SubagentStart` (the type of the subagent it started).
    #[serde(default, rename = "subagentType")]
    pub subagent_type: Option<String>,
    /// Grok Build `SubagentStart` (fired on the parent) and `SubagentStop`
    /// (fired on the subagent): the subagent's session id.
    #[serde(default, rename = "subagentId")]
    pub subagent_id: Option<String>,
    /// Grok Build tool events: the model's call id, pairing `PreToolUse`
    /// with its result. Only a hash of it is stored.
    #[serde(default, rename = "toolUseId")]
    pub tool_use_id_camel: Option<String>,
    /// Grok Build's snake_case copy of `toolUseId`.
    #[serde(default)]
    pub tool_use_id: Option<String>,
    /// Grok Build `StopCancelled`: why the turn was cancelled
    /// (`user_interrupt`, ...). Any JSON is accepted, so another harness's
    /// `reason` of another type does not stop its payload from parsing.
    #[serde(default)]
    pub reason: Option<serde_json::Value>,
    /// Qwen Code: the session's folder, the row's project.
    #[serde(default)]
    pub cwd: Option<String>,
    /// Qwen Code `PostToolBatch`: only each call's `status` is read.
    #[serde(default)]
    pub tool_calls: Option<BatchCalls>,
}

/// The calls of a Qwen Code `PostToolBatch`, of which only `status` is
/// read; any other shape (another harness's `tool_calls`) reads as none.
#[derive(Debug, Clone, Default)]
pub struct BatchCalls(pub Vec<Option<String>>);

impl<'de> Deserialize<'de> for BatchCalls {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        struct Call {
            #[serde(default)]
            status: Option<String>,
        }
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Shape {
            List(Vec<Call>),
            Other(serde::de::IgnoredAny),
        }
        Ok(match Shape::deserialize(d)? {
            Shape::List(calls) => BatchCalls(calls.into_iter().map(|c| c.status).collect()),
            Shape::Other(_) => BatchCalls::default(),
        })
    }
}

/// The event a payload means for `harness`.
pub fn harness_event(harness: Harness, payload: &HarnessPayload) -> Event {
    let name = payload.hook_event_name.as_deref().unwrap_or_default();
    let tool_name = payload
        .tool_name
        .as_deref()
        .or(payload.tool_name_camel.as_deref())
        .and_then(clean_tool_name);
    let agent_id = payload.agent_id.as_deref().and_then(clean_id);
    match harness {
        // https://learn.chatgpt.com/docs/hooks (read 2026-12-04).
        Harness::Codex => match name {
            "SessionStart" => Event::Start,
            "UserPromptSubmit" => Event::Prompt,
            "PermissionRequest" => Event::AskApproval {
                tool_name,
                agent_id,
            },
            "PostToolUse" => Event::ToolDone {
                tool_name,
                agent_id,
            },
            "PreModelRequest" => Event::ModelRequest { agent_id },
            "SubagentStop" => Event::AgentDone { agent_id },
            "PreToolUse" | "PostModelRequest" | "SubagentStart" | "PreCompact" | "PostCompact" => {
                Event::Activity
            }
            "Stop" => Event::TurnEnd,
            "Interrupt" => Event::Interrupted,
            "SessionEnd" => Event::End,
            _ => Event::Ignore,
        },
        // https://cursor.com/docs/hooks, which redirects to
        // https://docs.grok.com/build/agents-window/hooks (read 2026-12-04).
        // No documented event marks a wait for approval. Permission hooks
        // (`preToolUse`, `beforeShellExecution`, `beforeMCPExecution`,
        // `beforeReadFile`) are ignored: `report` must not be one.
        Harness::Cursor => match name {
            "sessionStart" => Event::Start,
            "postToolUse" | "postToolUseFailure" | "afterShellExecution" | "afterMCPExecution" => {
                Event::ToolDone {
                    tool_name,
                    agent_id: None,
                }
            }
            "afterFileEdit" | "afterAgentResponse" | "afterAgentThought" | "subagentStart"
            | "subagentStop" | "preCompact" => Event::Activity,
            "stop" => Event::TurnEnd,
            "sessionEnd" => Event::End,
            _ => Event::Ignore,
        },
        // Grok Build 1.x hook guide (open-source grok-build 2bdd1d6,
        // `xai-grok-pager/docs/user-guide/10-hooks.md`); real 1.0.45 events
        // match it (`captured-grok-build-1.0.45`, ask mode, no subagent).
        // `hook_event_name` carries the PascalCase name. A `Notification`
        // of type `permission_prompt` "fires only when a permission UI is
        // actually waiting"; `idle_prompt` fires about a minute after any
        // turn end. `StopCancelled` runs instead of `Stop` on an interrupt
        // or a declined prompt. `SubagentStart` fires on the parent session
        // (it carries `subagentType` too: the type it started) and links the
        // subagent; `SubagentStop`, or the subagent's own `StopCancelled` or
        // `StopFailure`, fires on the subagent and unlinks it ([`ingest`]). Any other event that carries `subagentType` fired
        // inside a subagent, under the subagent's own session id: only its
        // tool results count, and only on a parent that linked it.
        Harness::Grok => match name {
            "SubagentStart" => Event::Activity,
            "SubagentStop" => Event::Ignore,
            _ if payload.subagent_type.is_some() => match name {
                "PostToolUse" | "PostToolUseFailure" | "PermissionDenied" => Event::ToolDone {
                    tool_name,
                    agent_id: None,
                },
                // The subagent's turn ended instead of `SubagentStop`
                // (`turn_end_hooks.rs:1`): cancelled, as for its own declined
                // permission (hook guide, `StopCancelled`), or failed.
                "StopCancelled" | "StopFailure" => Event::Interrupted,
                _ => Event::Ignore,
            },
            "SessionStart" => Event::Start,
            "UserPromptSubmit" => Event::Prompt,
            "Notification" => match payload.notification_type.as_deref() {
                Some("permission_prompt") => Event::AskApproval {
                    tool_name,
                    agent_id: None,
                },
                Some("idle_prompt") => Event::TurnEnd,
                _ => Event::Ignore,
            },
            "PostToolUse" | "PostToolUseFailure" | "PermissionDenied" => Event::ToolDone {
                tool_name,
                agent_id: None,
            },
            "PreToolUse" | "PreCompact" | "PostCompact" => Event::Activity,
            "Stop" | "StopFailure" => Event::TurnEnd,
            "StopCancelled" => Event::Interrupted,
            "SessionEnd" => Event::End,
            _ => Event::Ignore,
        },
        // Real payloads of Qwen Code 0.30.6 (captured 2026-12-18, stub
        // model). `PermissionRequest` fires only when a prompt is shown
        // (none in yolo mode). `Notification` is ignored: its
        // `permission_prompt` repeats `PermissionRequest`, and its
        // `idle_prompt` also fires right after every `PreToolUse`, while
        // the tool runs. A declined prompt ends the turn with no `Stop`:
        // only a `PostToolBatch` whose call is `cancelled`. Subagent
        // events are ignored (not captured; one could fire after `Stop`).
        Harness::Qwen => match name {
            "SessionStart" => Event::Start,
            "UserPromptSubmit" => Event::Prompt,
            "PermissionRequest" => Event::AskApproval {
                tool_name,
                agent_id: None,
            },
            "PostToolUse" | "PostToolUseFailure" | "PermissionDenied" => Event::ToolDone {
                tool_name,
                agent_id: None,
            },
            "PostToolBatch"
                if payload
                    .tool_calls
                    .as_ref()
                    .is_some_and(|c| c.0.iter().any(|s| s.as_deref() == Some("cancelled"))) =>
            {
                Event::Interrupted
            }
            "PostToolBatch" | "PreToolUse" | "PreCompact" | "PostCompact" => Event::Activity,
            "Stop" | "StopFailure" => Event::TurnEnd,
            "SessionEnd" => Event::End,
            _ => Event::Ignore,
        },
    }
}

/// The c9watch session id a payload is about, as the adapter keys it.
pub fn harness_session_id(harness: Harness, payload: &HarnessPayload) -> Option<String> {
    match harness {
        Harness::Codex => payload
            .transcript_path
            .as_deref()
            .and_then(rollout_thread_id)
            .or_else(|| payload.session_id.as_deref().and_then(clean_id))
            .map(|id| id.to_ascii_lowercase()),
        Harness::Cursor => payload
            .conversation_id
            .as_deref()
            .and_then(clean_id)
            .or_else(|| payload.session_id.as_deref().and_then(clean_id)),
        Harness::Grok => payload
            .session_id_camel
            .as_deref()
            .or(payload.session_id.as_deref())
            .and_then(clean_id),
        Harness::Qwen => payload.session_id.as_deref().and_then(clean_id),
    }
}

/// The thread id in a Codex rollout file name
/// (`rollout-<date>T<time>-<uuid>.jsonl`).
fn rollout_thread_id(path: &str) -> Option<String> {
    let name = Path::new(path).file_name()?.to_str()?;
    let stem = name.strip_prefix("rollout-")?.strip_suffix(".jsonl")?;
    let id = stem.get(stem.len().checked_sub(36)?..)?;
    let shape = id.char_indices().all(|(i, c)| match i {
        8 | 13 | 18 | 23 => c == '-',
        _ => c.is_ascii_hexdigit(),
    });
    shape.then(|| id.to_string())
}

/// Reads one payload from `reader` and folds it into `dir`. Any failure
/// (unreadable or oversized input, no session id, busy lock) records
/// nothing and is returned for the debug log only.
pub fn ingest(
    harness: Harness,
    reader: impl std::io::Read,
    dir: &Path,
    now_ms: i64,
) -> Result<(), String> {
    ingest_limited(harness, reader, dir, now_ms, MAX_PAYLOAD_BYTES)
}

fn ingest_limited(
    harness: Harness,
    mut reader: impl std::io::Read,
    dir: &Path,
    now_ms: i64,
    limit: u64,
) -> Result<(), String> {
    let parsed: Result<HarnessPayload, _> =
        serde_json::from_reader(std::io::Read::take(&mut reader, limit));
    // Read the rest (an oversized payload) to the end, so the harness never
    // writes into a closed pipe.
    let _ = std::io::copy(&mut reader, &mut std::io::sink());
    let payload = parsed.map_err(|_| "unreadable hook payload")?;
    if harness == Harness::Grok {
        return ingest_grok(&payload, dir, now_ms);
    }
    let event = harness_event(harness, &payload);
    if event == Event::Ignore {
        return Ok(());
    }
    let session_id = harness_session_id(harness, &payload).ok_or("no session id")?;
    // Every event writes one record, so no write can leave a wait on one
    // side only. A Codex subagent's events name its own rollout, so they
    // key to the subagent's thread (their `session_id` is the parent's;
    // captured, Codex 0.174.0); each row shows only its own record's waits
    // ([`codex_wait`]). `SubagentStop` is keyed to the
    // parent and names the subagent's rollout: it ends that record's waits.
    if let Event::AgentDone { .. } = event {
        let Some(agent) = payload
            .agent_transcript_path
            .as_deref()
            .filter(|_| harness == Harness::Codex)
            .and_then(rollout_thread_id)
        else {
            return Ok(());
        };
        let ctx = Ctx {
            source: harness.source().to_string(),
            session_id: agent.to_ascii_lowercase(),
            project_path: None,
        };
        return update(dir, &ctx, |current| {
            end_agent_waits(current, &event, now_ms)
        });
    }
    // A source with no adapter names its project itself.
    let project_path = payload
        .cwd
        .as_deref()
        .filter(|_| harness == Harness::Qwen)
        .and_then(clean_project_path);
    let ctx = Ctx {
        source: harness.source().to_string(),
        session_id,
        project_path,
    };
    update(dir, &ctx, |current| apply(current, &event, &ctx, now_ms))
}

/// The most subagents a Grok Build record links (and, apart, remembers as
/// stopped).
pub const MAX_SUBAGENTS: usize = 16;

/// The most tool calls a Grok Build record tracks as started and not
/// answered. Past it, the oldest is dropped and the record is unsure
/// ([`GrokState::unsure`]).
pub const MAX_PENDING_CALLS: usize = 16;

/// How long a Grok Build hook waits for a busy file, to write a record, to
/// look up a subagent's parent or to note a loss (Grok Build's hook timeout
/// is 5 s).
const GROK_LOCK_BUDGET: std::time::Duration = std::time::Duration::from_millis(1000);

/// How long a wait a tool result ended is remembered ([`GrokState::ended_waits`]).
const ENDED_WAIT_MEMORY_MS: i64 = 60_000;

/// The file, next to the records, that notes Grok Build events c9watch
/// could not record, so that every Grok Build record turns unsure
/// ([`GrokLosses`]). Not a `.json` file: never read as a record.
pub const GROK_LOSSES_FILE: &str = "grok-losses.state";

/// The most loss times the losses file keeps (the newest).
const MAX_LOSSES: usize = 32;

/// How long a subagent with no known parent keeps unpaired waits open past
/// a turn end, unless its `SubagentStop` comes first.
const ORPHAN_TTL_MS: i64 = 60 * 60 * 1000;

/// How long linked subagents stay linked with no event from any of them.
/// A subagent waiting on a prompt sends nothing, so this bounds how long
/// such a prompt shows; it also bounds a subagent whose turn end was lost.
pub(crate) const SUBAGENT_SILENCE_MS: i64 = 60 * 60 * 1000;

/// A Grok Build tool call whose `PreToolUse` was seen and whose result
/// (`PostToolUse`, `PostToolUseFailure`, `PermissionDenied`) was not.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PendingCall {
    /// 12 hex of the SHA-256 of the session id and the `toolUseId` (no id
    /// or tool input is kept).
    pub call: String,
    /// 8 hex of the SHA-256 of the subagent's session id, for a linked
    /// subagent's call; none for the session's own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
}

/// Grok Build events c9watch could not record: a record it could not write
/// in time, a parent it could not look up, a subagent with no known parent.
/// Kept in [`GROK_LOSSES_FILE`]; ids only, nothing of the event.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GrokLosses {
    /// When each loss happened (the hook's start time), newest last.
    #[serde(default)]
    losses: Vec<i64>,
    /// Lost approval prompts: the session they opened on, and when.
    #[serde(default)]
    prompts: Vec<LostPrompt>,
    /// Subagents whose events came with no known parent.
    #[serde(default)]
    orphans: Vec<Orphan>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct LostPrompt {
    session: String,
    ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Orphan {
    child: String,
    ms: i64,
}

/// The losses file as one hook run read it.
enum Losses {
    Read(GrokLosses),
    /// It exists and could not be read: anything may have been lost.
    Unreadable,
}

impl Losses {
    /// A subagent with no known parent was seen and has not stopped.
    fn orphans(&self, now_ms: i64) -> bool {
        match self {
            Losses::Read(l) => l.orphans.iter().any(|o| now_ms - o.ms <= ORPHAN_TTL_MS),
            Losses::Unreadable => true,
        }
    }

    fn is_orphan(&self, child: &str) -> bool {
        matches!(self, Losses::Read(l) if l.orphans.iter().any(|o| o.child == child))
    }

    fn latest(&self) -> Option<i64> {
        match self {
            Losses::Read(l) => l.losses.iter().copied().max(),
            Losses::Unreadable => None,
        }
    }
}

#[cfg(unix)]
fn read_losses(dir: &Path, budget: std::time::Duration) -> Losses {
    use crate::claude_hooks::{bounded_read, lock_within, safe_directory, safe_file};
    match std::fs::symlink_metadata(dir.join(GROK_LOSSES_FILE)) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Losses::Read(GrokLosses::default())
        }
        _ => {}
    }
    let read = || -> Option<GrokLosses> {
        let directory = safe_directory(dir, false).ok()?;
        let file = safe_file(&directory, std::ffi::OsStr::new(GROK_LOSSES_FILE), false).ok()?;
        let mut file = lock_within(file, false, budget).ok()?;
        let bytes = bounded_read(&mut file, MAX_STATE_BYTES).ok()?;
        serde_json::from_slice(&bytes).ok()
    };
    read().map_or(Losses::Unreadable, Losses::Read)
}

#[cfg(not(unix))]
fn read_losses(_dir: &Path, _budget: std::time::Duration) -> Losses {
    Losses::Read(GrokLosses::default())
}

/// Changes the losses file under its lock; old entries are dropped.
#[cfg(unix)]
fn change_losses(dir: &Path, now_ms: i64, change: impl FnOnce(&mut GrokLosses)) {
    use crate::claude_hooks::{bounded_read, lock_within, safe_directory, safe_file};
    use std::io::{Seek, SeekFrom, Write};
    let write = || -> Result<(), String> {
        let directory = safe_directory(dir, true)?;
        let file = safe_file(&directory, std::ffi::OsStr::new(GROK_LOSSES_FILE), true)?;
        let mut file = lock_within(file, true, GROK_LOCK_BUDGET)?;
        // A file that cannot be read or parsed is replaced: left alone it
        // would keep every record unsure and unsettled.
        let bytes = bounded_read(&mut file, MAX_STATE_BYTES).unwrap_or_default();
        let mut losses: GrokLosses = serde_json::from_slice(&bytes).unwrap_or_default();
        change(&mut losses);
        let recent = |ms: i64, ttl: i64| (-FUTURE_SKEW_MS..=ttl).contains(&(now_ms - ms));
        losses.losses.retain(|ms| recent(*ms, ADAPTER_TTL_MS));
        losses.losses.sort_unstable();
        let extra = losses.losses.len().saturating_sub(MAX_LOSSES);
        losses.losses.drain(..extra);
        losses.prompts.retain(|p| recent(p.ms, ADAPTER_TTL_MS));
        let extra = losses.prompts.len().saturating_sub(MAX_SUBAGENTS);
        losses.prompts.drain(..extra);
        losses.orphans.retain(|o| recent(o.ms, ORPHAN_TTL_MS));
        let extra = losses.orphans.len().saturating_sub(MAX_SUBAGENTS);
        losses.orphans.drain(..extra);
        let out = serde_json::to_vec(&losses).map_err(|_| "cannot encode losses")?;
        file.set_len(0).map_err(|_| "cannot write losses")?;
        file.seek(SeekFrom::Start(0))
            .map_err(|_| "cannot write losses")?;
        file.write_all(&out).map_err(|_| "cannot write losses")?;
        Ok(())
    };
    let _ = write();
}

#[cfg(not(unix))]
fn change_losses(_dir: &Path, _now_ms: i64, _change: impl FnOnce(&mut GrokLosses)) {}

fn short_hash(parts: &[&str], hex: usize) -> String {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    for part in parts {
        hasher.update(part.as_bytes());
        hasher.update([0]);
    }
    hasher.finalize()[..hex / 2]
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// What one Grok Build hook run could not record.
#[derive(Default)]
struct Lost {
    any: bool,
    prompt: bool,
    orphan: Option<String>,
    orphan_stopped: Option<String>,
}

/// Grok Build. How a wait ends is decided by tool-call order, never by
/// folder or by a guess about which call was prompted, and when c9watch
/// cannot be sure, the wait waits for the turn to be over:
///
/// - `PreToolUse` fires for a tool call before Grok Build checks its
///   permission (open-source grok-build 2bdd1d6,
///   `acp_session_impl/tool_calls.rs`: the gate at 1633-1659 runs before
///   `permission_requested` at 1824 and the permission request at
///   1840-1847; the gate is awaited, so its hook has finished first), and
///   the same `toolUseId` (the model's call id) is on `PreToolUse`
///   (`tool_calls.rs:1310`, 2789-2806), `PostToolUse` and
///   `PostToolUseFailure` (`hook_dispatch.rs:328`, 396) and
///   `PermissionDenied` (`tool_calls.rs:1451`, 1934-1938).
/// - So a `permission_prompt` is about a call that was pending (`PreToolUse`
///   seen, no result) when it opened. A wait records those calls; a result
///   removes its call from every wait, and a wait ends when all of its calls
///   have a result. A result for a call that started after the wait opened
///   ends nothing.
/// - A linked subagent's calls count like the session's own: the parent's
///   `SubagentStart` links the subagent's session id (`subagentId`), and a
///   linked subagent's `SubagentStart` links its own subagent on the same
///   parent (nesting: `agent/subagent/handle_request.rs:783-788`); any of
///   its turn ends (`SubagentStop`, `StopFailure`, `StopCancelled`), and the
///   session's own user interrupt, end its pending calls and unlink it until
///   its next event; with no subagent event for [`SUBAGENT_SILENCE_MS`] the
///   subagents are forgotten. The parent's `spawn_subagent` call
///   stays a candidate until its own result: `SubagentStart` names no call,
///   and subagents also start from workflows (`handle_request.rs:1046`).
/// - Unsure ([`GrokState::unsure`]): when a call may have been missed, every
///   wait is unpaired ([`ReportWait::unpaired`]): no tool result ends it,
///   only the session's own turn being over (a prompt, a turn end or an
///   interrupt) with no subagent linked or unknown, the last linked
///   subagent's stop after the turn is over, or a start or end. An event
///   that cannot be recorded (a lock busy past [`GROK_LOCK_BUDGET`], a
///   parent lookup that could not read every record, a subagent with no
///   known parent) is noted in [`GROK_LOSSES_FILE`]; every Grok Build record
///   takes it in at its next write, and a wait a tool result ended after the
///   lost event began opens again, unpaired.
/// - With no `PreToolUse` seen at all for a session, a wait carries no calls
///   and ends as before at the session's own tool result.
fn ingest_grok(payload: &HarnessPayload, dir: &Path, now_ms: i64) -> Result<(), String> {
    let name = payload.hook_event_name.as_deref().unwrap_or_default();
    let event = harness_event(Harness::Grok, payload);
    if event == Event::Ignore && !matches!(name, "SubagentStop" | "PreToolUse") {
        return Ok(());
    }
    let session_id = harness_session_id(Harness::Grok, payload).ok_or("no session id")?;
    let losses = read_losses(dir, GROK_LOCK_BUDGET);
    let mut lost = Lost {
        // Noting it rewrites a file that cannot be parsed.
        any: matches!(losses, Losses::Unreadable),
        ..Lost::default()
    };
    let result = grok_event(
        payload,
        name,
        &event,
        &session_id,
        &losses,
        &mut lost,
        dir,
        now_ms,
    );
    if result.is_err() {
        lost.any = true;
    }
    if lost.any || lost.orphan_stopped.is_some() {
        change_losses(dir, now_ms, |l| {
            if lost.any {
                l.losses.push(now_ms);
            }
            if lost.prompt {
                l.prompts.push(LostPrompt {
                    session: session_id.clone(),
                    ms: now_ms,
                });
            }
            if let Some(child) = &lost.orphan {
                l.orphans.retain(|o| o.child != *child);
                l.orphans.push(Orphan {
                    child: child.clone(),
                    ms: now_ms,
                });
            }
            if let Some(child) = &lost.orphan_stopped {
                l.orphans.retain(|o| o.child != *child);
            }
        });
    }
    result
}

#[allow(clippy::too_many_arguments)]
fn grok_event(
    payload: &HarnessPayload,
    name: &str,
    event: &Event,
    session_id: &str,
    losses: &Losses,
    lost: &mut Lost,
    dir: &Path,
    now_ms: i64,
) -> Result<(), String> {
    let child = payload.subagent_id.as_deref().and_then(clean_id);
    let call_id = payload
        .tool_use_id_camel
        .as_deref()
        .or(payload.tool_use_id.as_deref())
        .and_then(clean_id);
    let call = |session: &str| call_id.as_ref().map(|id| short_hash(&[session, id], 12));
    if name == "SubagentStart" {
        let child = child.filter(|c| c != session_id);
        if let Some(child) = &child {
            if losses.is_orphan(child) {
                lost.orphan_stopped = Some(child.clone());
            }
        }
        let parent = match grok_parent(dir, session_id, now_ms) {
            Parent::Found(parent) => Some(parent),
            Parent::Missing => None,
            Parent::Unknown => {
                lost.any = true;
                None
            }
        };
        if let Some(parent) = parent {
            // A linked subagent starting its own subagent: the new one is
            // linked on the same parent, whose prompts it raises.
            return grok_update(dir, &parent, losses, now_ms, |current| {
                let mut record = current.filter(|r| r.state != BaseState::Ended)?;
                relink(&mut record, session_id, now_ms);
                if let Some(child) = &child {
                    relink(&mut record, child, now_ms);
                }
                record.updated_ms = now_ms;
                Some(record)
            });
        }
        let ctx = grok_ctx(session_id);
        return grok_update(dir, session_id, losses, now_ms, |current| {
            let mut record = apply(current, &Event::Activity, &ctx, now_ms)?;
            if let Some(child) = &child {
                relink(&mut record, child, now_ms);
            }
            Some(record)
        });
    }
    // A subagent's turn ends with exactly one of `SubagentStop`,
    // `StopFailure` or `StopCancelled` (grok-build 2bdd1d6,
    // `acp_session_impl/turn_end_hooks.rs:1-3`; `stop_gate.rs:208-215`); the
    // last two carry `subagentType` when fired in a subagent.
    let child_turn_end =
        payload.subagent_type.is_some() && matches!(name, "StopFailure" | "StopCancelled");
    if name == "SubagentStop" || child_turn_end {
        let child = child.unwrap_or_else(|| session_id.to_string());
        let parent = match grok_parent(dir, &child, now_ms) {
            Parent::Found(parent) => parent,
            Parent::Missing => {
                if losses.is_orphan(&child) {
                    lost.orphan_stopped = Some(child);
                }
                return Ok(());
            }
            Parent::Unknown => {
                lost.any = true;
                return Ok(());
            }
        };
        let agent = short_hash(&[&child], 8);
        return grok_update(dir, &parent, losses, now_ms, |current| {
            let mut record = current.filter(|r| r.state != BaseState::Ended)?;
            record.grok.subagents.retain(|c| *c != child);
            record.grok.stopped_subagents.retain(|c| *c != child);
            record.grok.stopped_subagents.push(child.clone());
            let extra = record
                .grok
                .stopped_subagents
                .len()
                .saturating_sub(MAX_SUBAGENTS);
            record.grok.stopped_subagents.drain(..extra);
            record.grok.subagents_seen_ms = Some(now_ms);
            finish_calls(
                &mut record,
                |p| p.agent.as_deref() == Some(agent.as_str()),
                now_ms,
            );
            // The last subagent stopped after the session's turn was over:
            // nothing can still be asking.
            if record.grok.subagents.is_empty()
                && record.state == BaseState::Idle
                && !losses.orphans(now_ms)
            {
                settle(&mut record);
            }
            record.updated_ms = now_ms;
            Some(record)
        });
    }
    let subagent_event = payload.subagent_type.is_some();
    let parent = match grok_parent(dir, session_id, now_ms) {
        Parent::Found(parent) => Some(parent),
        Parent::Missing if subagent_event => {
            // A subagent whose start c9watch did not see: its calls are not
            // known, so every Grok Build record turns unsure.
            lost.any = true;
            lost.orphan = Some(session_id.to_string());
            return Ok(());
        }
        Parent::Missing => None,
        Parent::Unknown => {
            lost.any = true;
            if subagent_event {
                lost.orphan = Some(session_id.to_string());
                return Ok(());
            }
            None
        }
    };
    let Some(parent) = parent else {
        let call = call(session_id);
        // The user's Stop or Esc cancels every subagent of the session that
        // a workflow does not own, background ones too (grok-build 2bdd1d6,
        // `xai-grok-tools` `grok_build/task/coordinator.rs:1531-1562`), and a
        // subagent reports no turn end of its own for it
        // (`turn_end_hooks.rs:294-295`).
        let user_interrupt = name == "StopCancelled"
            && payload.reason.as_ref().and_then(|r| r.as_str()) == Some("user_interrupt");
        let result = grok_update(dir, session_id, losses, now_ms, |mut current| {
            if user_interrupt {
                if let Some(record) = current.as_mut() {
                    unlink_subagents(record, now_ms);
                }
            }
            own_event(
                current,
                name,
                event,
                call,
                losses,
                &grok_ctx(session_id),
                now_ms,
            )
        });
        if result.is_err() && matches!(event, Event::AskApproval { .. }) {
            lost.prompt = true;
        }
        return result;
    };
    // A linked subagent's own event: it counts on its parent.
    let agent = short_hash(&[session_id], 8);
    let call = call(session_id);
    grok_update(dir, &parent, losses, now_ms, |current| {
        let mut record = current.filter(|r| r.state != BaseState::Ended)?;
        relink(&mut record, session_id, now_ms);
        match (name, event) {
            ("PreToolUse", _) => {
                record.grok.pre_seen = true;
                match call {
                    Some(call) => start_call(&mut record, call, Some(agent)),
                    None => make_unsure(&mut record),
                }
            }
            (_, Event::ToolDone { .. }) => match call {
                Some(call) if record.grok.pending_calls.iter().any(|p| p.call == call) => {
                    finish_calls(&mut record, |p| p.call == call, now_ms)
                }
                _ if record.grok.pre_seen => make_unsure(&mut record),
                _ => {}
            },
            _ => {}
        }
        record.updated_ms = now_ms;
        Some(record)
    })
}

fn grok_ctx(session_id: &str) -> Ctx {
    Ctx {
        source: Harness::Grok.source().to_string(),
        session_id: session_id.to_string(),
        project_path: None,
    }
}

/// Changes the Grok Build record of `session_id`, taking in the noted
/// losses first (and, for a new record, after).
fn grok_update(
    dir: &Path,
    session_id: &str,
    losses: &Losses,
    now_ms: i64,
    change: impl FnOnce(Option<ReportRecord>) -> Option<ReportRecord>,
) -> Result<(), String> {
    update_within(
        dir,
        &grok_ctx(session_id),
        Some(GROK_LOCK_BUDGET),
        |current| {
            let current = current.map(|mut r| {
                take_in_losses(&mut r, losses, now_ms);
                expire_subagents(&mut r, losses.orphans(now_ms), now_ms);
                r
            });
            let mut next = change(current)?;
            take_in_losses(&mut next, losses, now_ms);
            Some(next)
        },
    )
}

/// Takes in the losses noted since this record last looked.
fn take_in_losses(record: &mut ReportRecord, losses: &Losses, now_ms: i64) {
    // A loss is noted within seconds of its start (the hook's budgets), so
    // an end older than this cannot be one it may have caused. The memory is
    // trimmed after the new losses are taken in: a record written long after
    // a loss was noted still reopens what that loss may have ended.
    let forget = |record: &mut ReportRecord| {
        record
            .grok
            .ended_waits
            .retain(|w| now_ms - w.ended_ms <= ENDED_WAIT_MEMORY_MS)
    };
    let read = match losses {
        Losses::Unreadable => {
            forget(record);
            return make_unsure(record);
        }
        Losses::Read(read) => read,
    };
    let seen = record.grok.loss_seen_ms;
    let new = |ms: i64| seen.is_none_or(|seen| ms > seen);
    let Some(earliest) = read.losses.iter().copied().filter(|ms| new(*ms)).min() else {
        return forget(record);
    };
    make_unsure(record);
    // A wait a tool result ended after the lost event began may have been
    // ended by the wrong call: it opens again.
    let reopen: Vec<i64> = record
        .grok
        .ended_waits
        .iter()
        .filter(|w| w.ended_ms >= earliest)
        .map(|w| w.since_ms)
        .collect();
    record.grok.ended_waits.retain(|w| w.ended_ms < earliest);
    for since in reopen {
        open_unpaired(record, since);
    }
    let prompts: Vec<i64> = read
        .prompts
        .iter()
        .filter(|p| p.session == record.session_id && new(p.ms))
        .map(|p| p.ms)
        .collect();
    for since in prompts {
        open_unpaired(record, since);
    }
    record.grok.loss_seen_ms = read.losses.iter().copied().max();
    forget(record);
}

/// Every wait turns unpaired, and so does every wait opened until the
/// session is settled.
fn make_unsure(record: &mut ReportRecord) {
    record.grok.unsure = true;
    for wait in &mut record.waits {
        wait.unpaired = true;
        wait.calls.clear();
    }
}

fn open_unpaired(record: &mut ReportRecord, since_ms: i64) {
    if record.state == BaseState::Ended
        || record.waits.iter().any(|w| w.since_ms == since_ms)
        || record.waits.len() >= MAX_WAITS
    {
        return;
    }
    record.waits.push(ReportWait {
        tool_name: None,
        agent_id: None,
        since_ms,
        calls: Vec::new(),
        unpaired: true,
    });
    record.waits.sort_by_key(|w| w.since_ms);
}

/// Nothing can still be asking that c9watch does not know: unpaired waits
/// end and the record is sure again.
fn settle(record: &mut ReportRecord) {
    record.grok.unsure = false;
    record.grok.ended_waits.clear();
    record.waits.retain(|w| !w.unpaired);
}

/// Every linked subagent is stopped: its pending calls end, and its next
/// event links it again.
fn unlink_subagents(record: &mut ReportRecord, now_ms: i64) {
    let children = std::mem::take(&mut record.grok.subagents);
    for child in children {
        record.grok.stopped_subagents.retain(|c| *c != child);
        record.grok.stopped_subagents.push(child);
    }
    let extra = record
        .grok
        .stopped_subagents
        .len()
        .saturating_sub(MAX_SUBAGENTS);
    record.grok.stopped_subagents.drain(..extra);
    finish_calls(record, |p| p.agent.is_some(), now_ms);
}

/// With no event from any subagent for [`SUBAGENT_SILENCE_MS`], the
/// subagents are forgotten and their pending calls end; a session whose
/// turn is over then settles, unless a subagent with no known parent was
/// seen (`orphans`).
fn expire_subagents(record: &mut ReportRecord, orphans: bool, now_ms: i64) {
    let Some(seen) = record.grok.subagents_seen_ms else {
        return;
    };
    if now_ms - seen <= SUBAGENT_SILENCE_MS {
        return;
    }
    record.grok.subagents.clear();
    record.grok.stopped_subagents.clear();
    record.grok.subagents_seen_ms = None;
    finish_calls(record, |p| p.agent.is_some(), now_ms);
    if record.state == BaseState::Idle && !orphans {
        settle(record);
    }
}

/// Links `child` on `record` (again, if it had stopped).
fn relink(record: &mut ReportRecord, child: &str, now_ms: i64) {
    if child == record.session_id {
        return;
    }
    record.grok.subagents_seen_ms = Some(now_ms);
    if record.grok.subagents.iter().any(|c| c == child) {
        return;
    }
    record.grok.stopped_subagents.retain(|c| c != child);
    record.grok.subagents.push(child.to_string());
    let extra = record.grok.subagents.len().saturating_sub(MAX_SUBAGENTS);
    record.grok.subagents.drain(..extra);
}

/// An event of the session itself.
fn own_event(
    current: Option<ReportRecord>,
    name: &str,
    event: &Event,
    call: Option<String>,
    losses: &Losses,
    ctx: &Ctx,
    now_ms: i64,
) -> Option<ReportRecord> {
    if name == "PreToolUse" {
        let mut record = apply(current, &Event::Activity, ctx, now_ms)?;
        record.grok.pre_seen = true;
        match call {
            Some(call) => start_call(&mut record, call, None),
            None => make_unsure(&mut record),
        }
        return Some(record);
    }
    match event {
        Event::AskApproval { .. } => {
            let mut record = apply(current, event, ctx, now_ms)?;
            let calls: Vec<String> = record
                .grok
                .pending_calls
                .iter()
                .map(|p| p.call.clone())
                .collect();
            // Calls seen but none pending: the prompted one was missed.
            let unpaired = record.grok.unsure || (record.grok.pre_seen && calls.is_empty());
            if let Some(wait) = record.waits.last_mut().filter(|w| w.since_ms == now_ms) {
                if unpaired {
                    wait.unpaired = true;
                } else {
                    wait.calls = calls;
                }
            }
            Some(record)
        }
        Event::ToolDone { .. } => {
            let mut record = apply(current, &Event::Activity, ctx, now_ms)?;
            record.progress_ms = Some(now_ms);
            let paired = call.filter(|c| record.grok.pending_calls.iter().any(|p| p.call == *c));
            match paired {
                Some(call) => finish_calls(&mut record, |p| p.call == call, now_ms),
                // A result whose `PreToolUse` was not seen: a call was
                // missed, and it may be the one a prompt is about.
                None if record.grok.pre_seen => make_unsure(&mut record),
                // No `PreToolUse` hooked: as before, the oldest wait ends.
                None => {
                    if let Some(i) = record.waits.iter().position(|w| !w.unpaired) {
                        let wait = record.waits.remove(i);
                        remember_ended(&mut record, wait.since_ms, now_ms);
                    }
                }
            }
            record.updated_ms = now_ms;
            Some(record)
        }
        _ => {
            // The session's own turn is over; a wait that may still be a
            // subagent's prompt is not.
            let orphans = losses.orphans(now_ms);
            let kept = match event {
                Event::Prompt | Event::TurnEnd | Event::Interrupted => current
                    .as_ref()
                    .map(|r| r.waits_past_turn(orphans))
                    .unwrap_or_default(),
                _ => Vec::new(),
            };
            let mut record = apply(current, event, ctx, now_ms)?;
            record.waits.extend(kept);
            match event {
                // A new or ended session: nothing is pending, and nothing
                // lost before it concerns it.
                Event::Start | Event::End => {
                    record.grok.pending_calls.clear();
                    settle(&mut record);
                    record.grok.loss_seen_ms = losses.latest().max(record.grok.loss_seen_ms);
                }
                Event::Prompt | Event::TurnEnd | Event::Interrupted => {
                    record.grok.pending_calls.retain(|p| p.agent.is_some());
                    if record.grok.subagents.is_empty() && !orphans {
                        settle(&mut record);
                    }
                }
                _ => {}
            }
            Some(record)
        }
    }
}

/// Records a started call.
fn start_call(record: &mut ReportRecord, call: String, agent: Option<String>) {
    record.grok.pending_calls.retain(|p| p.call != call);
    record.grok.pending_calls.push(PendingCall { call, agent });
    if record.grok.pending_calls.len() > MAX_PENDING_CALLS {
        record.grok.pending_calls.remove(0);
        make_unsure(record);
    }
}

/// The calls `done` picks have a result: they leave the pending list and
/// every paired wait; a wait whose calls all have a result ends.
fn finish_calls(record: &mut ReportRecord, done: impl Fn(&PendingCall) -> bool, now_ms: i64) {
    let finished: Vec<String> = record
        .grok
        .pending_calls
        .iter()
        .filter(|p| done(p))
        .map(|p| p.call.clone())
        .collect();
    if finished.is_empty() {
        return;
    }
    record.grok.pending_calls.retain(|p| !done(p));
    let mut ended = Vec::new();
    record.waits.retain_mut(|w| {
        if w.unpaired || w.calls.is_empty() {
            return true;
        }
        w.calls.retain(|c| !finished.contains(c));
        if w.calls.is_empty() {
            ended.push(w.since_ms);
        }
        !w.calls.is_empty()
    });
    for since in ended {
        remember_ended(record, since, now_ms);
    }
}

fn remember_ended(record: &mut ReportRecord, since_ms: i64, now_ms: i64) {
    record.grok.ended_waits.push(EndedWait {
        since_ms,
        ended_ms: now_ms,
    });
    let extra = record.grok.ended_waits.len().saturating_sub(MAX_WAITS);
    record.grok.ended_waits.drain(..extra);
}

/// Where a Grok Build session is linked as a subagent.
enum Parent {
    Found(String),
    /// Every record was read; none links it.
    Missing,
    /// A record could not be read in time: it may be linked there.
    Unknown,
}

/// The fresh Grok Build record, not ended, that links `child` (or linked
/// it until its `SubagentStop`). A busy record is waited for, within
/// [`GROK_LOCK_BUDGET`] for the whole lookup.
#[cfg(unix)]
fn grok_parent(dir: &Path, child: &str, now_ms: i64) -> Parent {
    use crate::claude_hooks::{bounded_read, lock_within, safe_directory, safe_file};
    let Ok(directory) = safe_directory(dir, false) else {
        return Parent::Missing;
    };
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Parent::Unknown;
    };
    let started = std::time::Instant::now();
    let prefix = format!("{}.", Harness::Grok.source());
    let mut complete = true;
    let mut best: Option<ReportRecord> = None;
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(text) = name.to_str() else {
            continue;
        };
        if !text.starts_with(&prefix) || !text.ends_with(".json") {
            continue;
        }
        let Ok(file) = safe_file(&directory, &name, false) else {
            continue;
        };
        let budget = GROK_LOCK_BUDGET.saturating_sub(started.elapsed());
        let Ok(mut file) = lock_within(file, false, budget) else {
            complete = false;
            continue;
        };
        let Some(record) = bounded_read(&mut file, MAX_STATE_BYTES)
            .ok()
            .and_then(|bytes| parse_record(&bytes))
        else {
            continue;
        };
        let links = record.grok.subagents.iter().any(|c| c == child)
            || record.grok.stopped_subagents.iter().any(|c| c == child);
        let usable = record.source == Harness::Grok.source()
            && record.state != BaseState::Ended
            && text == file_name(&record.source, &record.session_id)
            && (-FUTURE_SKEW_MS..=ADAPTER_TTL_MS).contains(&(now_ms - record.updated_ms));
        if links
            && usable
            && best
                .as_ref()
                .is_none_or(|b| record.updated_ms > b.updated_ms)
        {
            best = Some(record);
        }
    }
    match best {
        Some(record) => Parent::Found(record.session_id),
        None if complete => Parent::Missing,
        None => Parent::Unknown,
    }
}

#[cfg(not(unix))]
fn grok_parent(_dir: &Path, _child: &str, _now_ms: i64) -> Parent {
    Parent::Missing
}

/// `SubagentStop` on the subagent's own record: its waits end; nothing
/// else changes, and nothing is written where there is no such wait.
fn end_agent_waits(
    record: Option<ReportRecord>,
    event: &Event,
    now_ms: i64,
) -> Option<ReportRecord> {
    let Event::AgentDone {
        agent_id: Some(agent_id),
    } = event
    else {
        return None;
    };
    let mut record = record.filter(|r| r.state != BaseState::Ended)?;
    let before = record.waits.len();
    record
        .waits
        .retain(|w| w.agent_id.as_deref() != Some(agent_id.as_str()));
    if record.waits.len() == before {
        return None;
    }
    record.updated_ms = now_ms;
    Some(record)
}

// ── Validation ──────────────────────────────────────────────────────

/// Source names that are not accepted: their sessions have another entry.
const RESERVED_SOURCES: &[&str] = &[
    "claude",
    "claude-code",
    "claudecode",
    "pi",
    "opencode",
    "reported",
];

/// A source name: `[a-z0-9][a-z0-9-]{0,31}`, not a reserved name.
pub fn check_source(source: &str) -> Result<(), String> {
    let shape = !source.is_empty()
        && source.len() <= 32
        && source.starts_with(|c: char| c.is_ascii_lowercase() || c.is_ascii_digit())
        && source
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
    if !shape {
        return Err(format!(
            "invalid source '{source}': use 1-32 lower-case letters, digits or '-'"
        ));
    }
    if RESERVED_SOURCES.contains(&source) {
        return Err(format!(
            "source '{source}' cannot report here (Claude Code reports through `c9watch hooks`; \
Pi and OpenCode have no report entry)"
        ));
    }
    Ok(())
}

/// A session id: `[A-Za-z0-9][A-Za-z0-9_.-]{0,127}`.
pub fn clean_id(id: &str) -> Option<String> {
    let ok = !id.is_empty()
        && id.len() <= 128
        && id.starts_with(|c: char| c.is_ascii_alphanumeric())
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'));
    ok.then(|| id.to_string())
}

/// A tool name is kept when it is at most 64 of `[A-Za-z0-9_.:-]`;
/// anything else is dropped (the wait still counts, without a name).
pub fn clean_tool_name(name: &str) -> Option<String> {
    let ok = !name.is_empty()
        && name.len() <= MAX_TOOL_NAME
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | ':' | '-'));
    ok.then(|| name.to_string())
}

/// A project path is kept when it is absolute, at most 4096 bytes, without
/// control characters.
pub fn clean_project_path(path: &str) -> Option<String> {
    let ok = path.starts_with('/')
        && path.len() <= MAX_PROJECT_PATH
        && !path.chars().any(char::is_control);
    ok.then(|| path.to_string())
}

/// `<source>.<session id, lower case>.<8 hex of the exact id's SHA-256>.json`:
/// ids that differ only in case get different names, also on a file system
/// that ignores case.
fn file_name(source: &str, session_id: &str) -> String {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(session_id.as_bytes());
    let tag: String = digest[..4].iter().map(|b| format!("{b:02x}")).collect();
    format!("{source}.{}.{tag}.json", session_id.to_ascii_lowercase())
}

// ── Store ───────────────────────────────────────────────────────────

/// `<data dir>/com.minchenlee.c9watch/reports`, the folder of the app data
/// (the same parent as the local index).
pub fn default_report_dir() -> Option<PathBuf> {
    dirs::data_dir().map(|dir| report_dir_in(&dir))
}

/// The report folder under the data folder `data_dir`.
pub fn report_dir_in(data_dir: &Path) -> PathBuf {
    data_dir
        .join(super::local_index::DATA_DIR_NAME)
        .join(REPORT_DIR_NAME)
}

/// Reads, changes and writes one state file under its lock.
#[cfg(unix)]
pub fn update(
    dir: &Path,
    ctx: &Ctx,
    change: impl FnOnce(Option<ReportRecord>) -> Option<ReportRecord>,
) -> Result<(), String> {
    update_within(dir, ctx, None, change)
}

/// [`update`], waiting for a busy lock for `budget` instead of the hook
/// bridge's 250 ms.
#[cfg(unix)]
fn update_within(
    dir: &Path,
    ctx: &Ctx,
    budget: Option<std::time::Duration>,
    change: impl FnOnce(Option<ReportRecord>) -> Option<ReportRecord>,
) -> Result<(), String> {
    use crate::claude_hooks::{bounded_read, lock_within, lock_writer, safe_directory, safe_file};
    use std::io::{Seek, SeekFrom, Write};
    check_source_or_adapter(&ctx.source)?;
    let session_id = clean_id(&ctx.session_id).ok_or("invalid session id")?;
    let directory = safe_directory(dir, true)?;
    prune_stale(dir, &directory);
    let name = file_name(&ctx.source, &session_id);
    let file = safe_file(&directory, std::ffi::OsStr::new(&name), true)?;
    let mut file = match budget {
        Some(budget) => lock_within(file, true, budget)?,
        None => lock_writer(file)?,
    };
    let bytes = bounded_read(&mut file, MAX_STATE_BYTES)?;
    let current =
        parse_record(&bytes).filter(|r| r.source == ctx.source && r.session_id == session_id);
    let Some(next) = change(current.clone()) else {
        return Ok(());
    };
    if Some(&next) == current.as_ref() {
        return Ok(());
    }
    let out = serde_json::to_vec(&next).map_err(|_| "cannot encode report")?;
    if out.len() as u64 > MAX_STATE_BYTES {
        return Err("report state exceeds size limit".into());
    }
    file.set_len(0).map_err(|_| "cannot write report")?;
    file.seek(SeekFrom::Start(0))
        .map_err(|_| "cannot write report")?;
    file.write_all(&out).map_err(|_| "cannot write report")?;
    Ok(())
}

#[cfg(not(unix))]
pub fn update(
    _dir: &Path,
    _ctx: &Ctx,
    _change: impl FnOnce(Option<ReportRecord>) -> Option<ReportRecord>,
) -> Result<(), String> {
    Err("c9watch report requires Unix".into())
}

#[cfg(not(unix))]
fn update_within(
    _dir: &Path,
    _ctx: &Ctx,
    _budget: Option<std::time::Duration>,
    _change: impl FnOnce(Option<ReportRecord>) -> Option<ReportRecord>,
) -> Result<(), String> {
    Err("c9watch report requires Unix".into())
}

fn check_source_or_adapter(source: &str) -> Result<(), String> {
    if Harness::is_adapter_source(source) {
        Ok(())
    } else {
        check_source(source)
    }
}

fn parse_record(bytes: &[u8]) -> Option<ReportRecord> {
    let record: ReportRecord = serde_json::from_slice(bytes).ok()?;
    let valid = record.schema == REPORT_SCHEMA
        && check_source_or_adapter(&record.source).is_ok()
        && clean_id(&record.session_id).as_deref() == Some(record.session_id.as_str())
        && record.waits.len() <= MAX_WAITS;
    valid.then_some(record)
}

/// Removes state files untouched for [`STALE_FILE_MS`] by the real clock
/// (file times are real times). Every file in the folder is checked.
#[cfg(unix)]
fn prune_stale(dir: &Path, directory: &std::fs::File) {
    scan(dir, directory, None);
}

/// Whether the file was last written more than [`STALE_FILE_MS`] ago.
#[cfg(unix)]
fn untouched_too_long(file: &std::fs::File) -> bool {
    file.metadata()
        .and_then(|m| m.modified())
        .ok()
        .and_then(|modified| modified.elapsed().ok())
        .is_some_and(|age| age.as_millis() > STALE_FILE_MS as u128)
}

/// Unlinks `name` once its exclusive lock is held and `still` holds for it
/// (checked again under the lock, so a write in between is not lost).
#[cfg(unix)]
fn remove_if(
    directory: &std::fs::File,
    name: &std::ffi::OsStr,
    still: impl Fn(&std::fs::File, Option<&ReportRecord>) -> bool,
) {
    use crate::claude_hooks::{bounded_read, lock, safe_file};
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::io::AsRawFd;
    let Ok(file) = safe_file(directory, name, false) else {
        return;
    };
    let Ok(mut file) = lock(file, true) else {
        return;
    };
    let record = bounded_read(&mut file, MAX_STATE_BYTES)
        .ok()
        .and_then(|bytes| parse_record(&bytes));
    if still(&file, record.as_ref()) {
        if let Ok(name) = std::ffi::CString::new(name.as_bytes()) {
            unsafe {
                libc::unlinkat(directory.as_raw_fd(), name.as_ptr(), 0);
            }
        }
    }
}

/// One pass over the whole folder. Removes files untouched for
/// [`STALE_FILE_MS`] and, when `now_ms` is given (a read), reports dated more
/// than [`FUTURE_SKEW_MS`] after it; returns the other valid records then.
#[cfg(unix)]
fn scan(dir: &Path, directory: &std::fs::File, now_ms: Option<i64>) -> Vec<ReportRecord> {
    use crate::claude_hooks::{bounded_read, lock, safe_file};
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let future = |r: Option<&ReportRecord>| {
        now_ms.is_some_and(|now| r.is_some_and(|r| r.updated_ms > now + FUTURE_SKEW_MS))
    };
    let mut records = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name();
        if name.to_str().is_none_or(|n| !n.ends_with(".json")) {
            continue;
        }
        let Ok(file) = safe_file(directory, &name, false) else {
            continue;
        };
        if untouched_too_long(&file) {
            drop(file);
            remove_if(directory, &name, |f, _| untouched_too_long(f));
            continue;
        }
        if now_ms.is_none() {
            continue;
        }
        let Ok(mut file) = lock(file, false) else {
            continue;
        };
        let Some(record) = bounded_read(&mut file, MAX_STATE_BYTES)
            .ok()
            .and_then(|bytes| parse_record(&bytes))
        else {
            continue;
        };
        if name.to_str() != Some(file_name(&record.source, &record.session_id).as_str()) {
            continue;
        }
        if future(Some(&record)) {
            drop(file);
            remove_if(directory, &name, |_, r| future(r));
            continue;
        }
        records.push(record);
    }
    records
}

/// The reports one detection pass uses, read once.
#[derive(Debug, Clone, Default)]
pub struct ReportSnapshot {
    records: Vec<ReportRecord>,
    now_ms: i64,
}

impl ReportSnapshot {
    /// Reads every state file under `dir`. A missing or unsafe folder, or a
    /// file that is busy, invalid or too large, gives no report.
    pub fn load(dir: &Path, now_ms: i64) -> Self {
        let mut records = read_all(dir, now_ms);
        take_in_grok_losses(dir, &mut records, now_ms);
        ReportSnapshot { records, now_ms }
    }

    pub fn from_records(records: Vec<ReportRecord>, now_ms: i64) -> Self {
        ReportSnapshot { records, now_ms }
    }

    pub fn is_empty(&self) -> bool {
        self.records.is_empty()
    }

    /// Reported within `ttl_ms`. A report up to [`FUTURE_SKEW_MS`] in the
    /// future counts as just now; one further ahead is not used.
    fn fresh(&self, record: &ReportRecord, ttl_ms: i64) -> bool {
        let age = self.now_ms.saturating_sub(record.updated_ms);
        (-FUTURE_SKEW_MS..=ttl_ms).contains(&age)
    }

    /// The fresh report on an adapter's session.
    pub fn for_session(
        &self,
        provider: SessionProvider,
        session_id: &str,
    ) -> Option<&ReportRecord> {
        let source = match provider {
            SessionProvider::Codex => Harness::Codex,
            SessionProvider::Cursor => Harness::Cursor,
            SessionProvider::GrokBuild => Harness::Grok,
            _ => return None,
        }
        .source();
        let wanted = if provider == SessionProvider::Codex {
            session_id.to_ascii_lowercase()
        } else {
            session_id.to_string()
        };
        self.records.iter().find(|r| {
            r.source == source
                && r.session_id == wanted
                && r.state != BaseState::Ended
                && self.fresh(r, ADAPTER_TTL_MS)
        })
    }

    /// Whether any Codex report was read: with none (no hook installed),
    /// [`codex_wait`] costs nothing.
    fn has_codex(&self) -> bool {
        self.records
            .iter()
            .any(|r| r.source == Harness::Codex.source())
    }

    /// The fresh Codex record of `session_id` (lower case), ended or not.
    fn codex_record(&self, session_id: &str) -> Option<&ReportRecord> {
        self.records.iter().find(|r| {
            r.source == Harness::Codex.source()
                && r.session_id == session_id
                && self.fresh(r, ADAPTER_TTL_MS)
        })
    }

    /// Sessions of sources without an adapter: not ended, and reported
    /// within [`UNREGISTERED_TTL_MS`]. Sorted by key.
    pub fn unregistered_sessions(&self) -> Vec<Session> {
        let mut sessions: Vec<Session> = self
            .records
            .iter()
            .filter(|r| !Harness::is_adapter_source(&r.source))
            .filter(|r| self.fresh(r, UNREGISTERED_TTL_MS))
            .filter_map(|r| r.status().map(|status| reported_session(r, status)))
            .collect();
        sessions.sort_by(|a, b| a.session_key.cmp(&b.session_key));
        sessions
    }
}

/// Every usable record in `dir`, after pruning, ranked open waits first,
/// then newest report, and cut to [`MAX_FILES_READ`]. The rank comes before
/// the cut, so many quiet sessions cannot hide one that waits.
#[cfg(unix)]
fn read_all(dir: &Path, now_ms: i64) -> Vec<ReportRecord> {
    use crate::claude_hooks::safe_directory;
    let Ok(directory) = safe_directory(dir, false) else {
        return Vec::new();
    };
    let mut records = scan(dir, &directory, Some(now_ms));
    records.sort_by(|a, b| {
        let waits = |r: &ReportRecord| r.open_waits().is_empty();
        waits(a)
            .cmp(&waits(b))
            .then(b.updated_ms.cmp(&a.updated_ms))
            .then_with(|| (&a.source, &a.session_id).cmp(&(&b.source, &b.session_id)))
    });
    records.truncate(MAX_FILES_READ);
    records
}

#[cfg(not(unix))]
fn read_all(_dir: &Path, _now_ms: i64) -> Vec<ReportRecord> {
    Vec::new()
}

/// Subagents silent for [`SUBAGENT_SILENCE_MS`] are forgotten at once, and
/// a loss noted after a Grok Build record's last write counts at once, not
/// only at that session's next event: a wait a tool result ended after the
/// lost event began shows again (in this read; the record itself changes at
/// its next write). A busy or unreadable losses file is left for the next
/// read: the reader does not wait.
fn take_in_grok_losses(dir: &Path, records: &mut [ReportRecord], now_ms: i64) {
    let grok = |r: &ReportRecord| r.source == Harness::Grok.source();
    if !records.iter().any(grok) {
        return;
    }
    let losses = read_losses(dir, std::time::Duration::ZERO);
    let readable = !matches!(losses, Losses::Unreadable);
    for record in records.iter_mut().filter(|r| grok(r)) {
        if readable {
            take_in_losses(record, &losses, now_ms);
        }
        // Subagents silent past their bound end their waits now, not at the
        // session's next event.
        expire_subagents(record, losses.orphans(now_ms), now_ms);
    }
}

/// The reports under the real data folder. Unit tests never read it.
pub(crate) fn live_snapshot() -> ReportSnapshot {
    let now_ms = chrono::Utc::now().timestamp_millis();
    if cfg!(test) {
        return ReportSnapshot::from_records(Vec::new(), now_ms);
    }
    default_report_dir()
        .map(|dir| ReportSnapshot::load(&dir, now_ms))
        .unwrap_or_else(|| ReportSnapshot::from_records(Vec::new(), now_ms))
}

fn rfc3339(ms: i64) -> String {
    chrono::DateTime::<chrono::Utc>::from_timestamp_millis(ms)
        .map(|t| t.to_rfc3339())
        .unwrap_or_default()
}

/// The session row of a source without an adapter.
fn reported_session(record: &ReportRecord, status: SessionStatus) -> Session {
    let id = format!("{}/{}", record.source, record.session_id);
    let project_path = record.project_path.clone().unwrap_or_default();
    let session_name = super::project_basename(&project_path)
        .map(str::to_string)
        .unwrap_or_else(|| record.source.clone());
    let modified = rfc3339(record.updated_ms);
    let pending_tool_name = record
        .open_waits()
        .first()
        .and_then(|w| w.tool_name.clone());
    // Since when the session shows its status: the oldest open wait, else
    // the last change of state. The `waiting` alert rule counts from it
    // (`crate::session::alerts`); a later report that changes nothing does
    // not restart that clock.
    let status_since_ms = record
        .open_waits()
        .iter()
        .map(|w| w.since_ms)
        .min()
        .unwrap_or(record.state_since_ms);
    Session {
        session_key: SessionIdentity::new(SessionProvider::Reported, id.as_str()).key(),
        id,
        pid: 0,
        session_name,
        custom_title: None,
        codex_title: None,
        cursor_title: None,
        ai_title: None,
        project_path,
        repo_root: None,
        worktree: None,
        git_branch: None,
        model: None,
        reasoning_effort: None,
        turn_started_at_ms: None,
        first_prompt: String::new(),
        summary: None,
        message_count: 0,
        source_health: Some(health_from_last_timestamp(
            &modified,
            (UNREGISTERED_TTL_MS / 1000) as u64,
        )),
        modified,
        // The away field every enriched card has (approval, attention, input).
        waiting_for: super::away::waiting_for(&status, pending_tool_name.as_deref()),
        pending_tool_name,
        status,
        latest_message: String::new(),
        notification_preview: None,
        pending_tool_input: None,
        last_assistant_message: None,
        transcript_path: None,
        teammate: None,
        launched_by: None,
        message_peers: Vec::new(),
        ended_launches: Vec::new(),
        official_name: None,
        started_at_ms: None,
        provider: SessionProvider::Reported,
        surface: SessionSurface::Unknown,
        kind: SessionKind::Interactive,
        entrypoint: None,
        agent_kind: AgentKind::Root,
        parent_thread_id: None,
        root_session_id: None,
        agent_path: None,
        agent_nickname: None,
        agent_role: None,
        internal_kind: None,
        open_target: None,
        can_open: false,
        can_stop: false,
        can_rename: false,
        reported_source: Some(record.source.clone()),
        // The hook states the status itself: never uncertain.
        status_certainty: None,
        status_certainty_reason: None,
        // No transcript: no error marker, no write time, no cost; the alert
        // rules other than `waiting` do not apply (`AlertRule::supports`).
        turn_ended_with_error: false,
        last_message_ms: Some(status_since_ms),
        transcript_modified_ms: None,
    }
}

// ── Combining with install-free detection ───────────────────────────

/// The status of an adapter's session once its report is applied.
///
/// - `base`, `base_pending`: what install-free detection shows.
/// - `turn_ended_at_ms`: when the transcript shows the turn ended, if it did.
/// - `heuristic_since_ms`: when `base` is `NeedsAttention` only because of
///   the Codex escalation guess, the time of the escalated call.
pub fn overlay(
    base: SessionStatus,
    base_pending: Option<String>,
    report: Option<&ReportRecord>,
    turn_ended_at_ms: Option<i64>,
    heuristic_since_ms: Option<i64>,
) -> (SessionStatus, Option<String>) {
    let wait = report.and_then(|report| {
        report
            .open_waits()
            .iter()
            .find(|wait| wait_outlives_turn_end(wait, turn_ended_at_ms))
    });
    overlay_wait(base, base_pending, report, wait, heuristic_since_ms)
}

/// [`overlay`] with the wait already chosen (for Codex, [`codex_wait`]):
/// a wait shows at once; with none, the escalation guess yields to a report
/// that saw the session move on after the call.
pub fn overlay_wait(
    base: SessionStatus,
    base_pending: Option<String>,
    report: Option<&ReportRecord>,
    wait: Option<&ReportWait>,
    heuristic_since_ms: Option<i64>,
) -> (SessionStatus, Option<String>) {
    if let Some(wait) = wait {
        return (
            SessionStatus::NeedsAttention,
            wait.tool_name.clone().or(base_pending),
        );
    }
    let progress = report.and_then(|r| r.progress_ms);
    if let (Some(call), Some(progress)) = (heuristic_since_ms, progress) {
        if progress > call {
            return (SessionStatus::Working, None);
        }
    }
    (base, base_pending)
}

/// A wait counts while the turn it belongs to has not ended after it began.
fn wait_outlives_turn_end(wait: &ReportWait, turn_ended_at_ms: Option<i64>) -> bool {
    turn_ended_at_ms.is_none_or(|ended| ended <= wait.since_ms + TURN_END_GRACE_MS)
}

/// A Codex thread as one detection pass lists it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CodexThread {
    /// The thread that spawned it (lower case), for a subagent.
    pub parent: Option<String>,
    /// When its rollout shows its turn ended, if it did.
    pub turn_ended_at_ms: Option<i64>,
}

/// How far up a chain of `parent_thread_id` is followed.
const MAX_THREAD_DEPTH: usize = 32;

/// The Codex threads of one detection pass, with each thread's ancestors
/// worked out once (ids lower case).
#[derive(Debug, Clone, Default)]
pub struct CodexThreads {
    threads: HashMap<String, CodexThread>,
    ancestors: HashMap<String, Vec<String>>,
}

impl CodexThreads {
    pub fn new(threads: HashMap<String, CodexThread>) -> Self {
        let mut ancestors: HashMap<String, Vec<String>> = HashMap::new();
        for id in threads.keys() {
            let mut chain: Vec<String> = Vec::new();
            let mut cursor = id;
            // A cycle or a chain past the cap stops the walk.
            while let Some(parent) = threads.get(cursor).and_then(|t| t.parent.as_ref()) {
                if parent == id || chain.contains(parent) || chain.len() >= MAX_THREAD_DEPTH {
                    break;
                }
                chain.push(parent.clone());
                cursor = parent;
            }
            ancestors.insert(id.clone(), chain);
        }
        CodexThreads { threads, ancestors }
    }

    fn turn_ended(&self, id: &str) -> Option<i64> {
        self.threads.get(id).and_then(|t| t.turn_ended_at_ms)
    }
}

/// A subagent's wait still shows when it began up to this long before an
/// ancestor's prompt, interrupt, start or end (`subagent_waits_cleared_ms`):
/// each hook runs as its own process, so two events of different threads
/// can be stamped slightly out of order. A tie never hides a wait.
pub const CLEAR_SKEW_MS: i64 = 250;

/// What [`codex_wait`] found for one row.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct CodexWaits<'a> {
    /// The row's own open wait (the oldest), if any.
    pub wait: Option<&'a ReportWait>,
    /// A wait of the row's own is still open in the record but past
    /// [`SUBAGENT_WAIT_MAX_MS`]: the row then shows what c9watch shows with
    /// no hook, not a hook-based `Working`.
    pub own_capped: bool,
}

/// The open wait the Codex thread `id` shows: only its own record's. A
/// subagent's wait is in the subagent's record (its events name its own
/// rollout) and shows on the subagent's row only; the parent's row is not
/// changed by it.
///
/// A wait counts while:
/// - the thread is listed in `threads`;
/// - the turn it belongs to has not ended after it began (a parent's turn
///   end does not end a subagent's wait: captured, Codex can end the
///   parent's turn while a subagent waits);
/// - no ancestor of the thread started, got a prompt, was interrupted or
///   ended since it began, give or take [`CLEAR_SKEW_MS`]
///   (`subagent_waits_cleared_ms`; not captured, see decisions M10);
/// - for a subagent's wait, it began at most [`SUBAGENT_WAIT_MAX_MS`] ago.
///
/// A wait in the row's record with another agent's id is the row's (a
/// subagent payload with no rollout path is keyed to its `session_id`, the
/// parent's); its turn end is that agent's.
pub fn codex_wait<'a>(
    reports: &'a ReportSnapshot,
    threads: &CodexThreads,
    id: &str,
) -> CodexWaits<'a> {
    if !reports.has_codex() {
        return CodexWaits::default();
    }
    let id = id.to_ascii_lowercase();
    if !threads.threads.contains_key(&id) {
        return CodexWaits::default();
    }
    let Some(record) = reports.for_session(SessionProvider::Codex, &id) else {
        return CodexWaits::default();
    };
    let cleared = threads
        .ancestors
        .get(&id)
        .into_iter()
        .flatten()
        .filter_map(|a| reports.codex_record(a)?.subagent_waits_cleared_ms)
        .max();
    let mut found = CodexWaits::default();
    for wait in record.open_waits() {
        let turn_ended = match wait.agent_id.as_deref() {
            Some(agent) if !agent.eq_ignore_ascii_case(&id) => {
                threads.turn_ended(&agent.to_ascii_lowercase())
            }
            _ => threads.turn_ended(&id),
        };
        if !wait_outlives_turn_end(wait, turn_ended)
            || cleared.is_some_and(|cleared| wait.since_ms + CLEAR_SKEW_MS < cleared)
        {
            continue;
        }
        if wait.agent_id.is_some()
            && reports.now_ms.saturating_sub(wait.since_ms) > SUBAGENT_WAIT_MAX_MS
        {
            found.own_capped = true;
            continue;
        }
        if found.wait.is_none_or(|b| wait.since_ms < b.since_ms) {
            found.wait = Some(wait);
        }
    }
    found
}

/// Milliseconds of an RFC 3339 time.
pub(crate) fn rfc3339_ms(text: &str) -> Option<i64> {
    chrono::DateTime::parse_from_rfc3339(text)
        .ok()
        .map(|t| t.timestamp_millis())
}

#[cfg(test)]
#[path = "report_tests.rs"]
mod tests;
