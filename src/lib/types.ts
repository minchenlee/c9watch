/**
 * TypeScript type definitions for c9watch
 */

/**
 * Session status enumeration
 */
export enum SessionStatus {
  Working = 'Working',              // Executing tools/thinking
  NeedsAttention = 'NeedsAttention',    // Waiting for user attention (approval, question, etc.)
  WaitingForInput = 'WaitingForInput', // Idle, ready for prompt
  Connecting = 'Connecting'            // Session starting up
}

/**
 * A provider key (`claudeCode`, `codex`, ...): one `provider` of the harness
 * registry, which is the list (`PROVIDERS` in `provider.ts`), then the
 * reports-only providers. Typed from that file, so a new provider is one
 * registry entry, not an edit here; a JSON import types its strings as
 * `string`. `reported`: a source with no adapter, known only from
 * `c9watch report`.
 */
export type SessionProvider =
  | (typeof import('../../src-tauri/core/src/harness/registry.json'))['providers'][number]['provider']
  | 'reported';
export type SessionSurface = 'claudeCode' | 'app' | 'cli' | 'exec' | 'integration' | 'cursor' | 'unknown';
export type AgentKind = 'root' | 'subagent' | 'internal';
/** Interactive vs. background-pinned (`claude agents --json`'s `kind`). Non-Claude-Code providers are always 'interactive'. */
export type SessionKind = 'interactive' | 'background' | 'unknown';
export type SessionSourceHealth = 'fresh' | 'stale' | 'partial' | 'unavailable' | 'unknown';

/** What a session needs from the user. Carries the tool name only, never its arguments. */
export type WaitingFor =
  | { kind: 'approval'; tool: string }
  | { kind: 'question' }
  | { kind: 'attention' }
  | { kind: 'input' };

/** What a session did after `sinceMs`, counted from its transcript (Claude Code only). */
export interface AwayActivity {
  sinceMs: number;
  toolCalls: number;
  filesEdited: number;
  commandsRun: number;
  subagentsCompleted: number;
  /** Counts are a lower bound: the bounded index dropped older events. */
  partial: boolean;
}

export interface AwayRequest {
  sessionKey: string;
  sinceMs: number;
}

/**
 * A Claude Code session
 */
export interface Session {
  model?: string | null;
  reasoningEffort?: string | null;
  turnStartedAtMs?: number | null;
  /** Session UUID */
  id: string;

  /** Provider-scoped identity; falls back to provider + id for old payloads. */
  sessionKey?: string;

  /** Process ID of the running Claude instance */
  pid: number;

  /** Custom session name (defaults to project directory name) - shown as small badge */
  sessionName: string;

  /** Custom title override for the session - if set, shown instead of summary/firstPrompt */
  customTitle: string | null;

  /** Claude Code's auto-generated title (`ai-title` in the session JSONL). */
  aiTitle?: string | null;

  /** Current Codex UI thread name from ~/.codex/session_index.jsonl. */
  codexTitle?: string | null;

  /** Current Cursor UI composer name from state.vscdb. */
  cursorTitle?: string | null;

  /** Full path to project directory */
  projectPath: string;

  /** Main checkout of the git repository `projectPath` is in; absent outside a repository. */
  repoRoot?: string | null;

  /** Folder name of the linked worktree `projectPath` is in; absent in the main checkout. */
  worktree?: string | null;

  /** Git branch name (if available) */
  gitBranch: string | null;

  /** Summary of the first prompt (shown in list view) */
  firstPrompt: string;

  /** AI-generated summary of the session (from sessions-index.json) */
  summary: string | null;

  /** Total number of messages in the conversation */
  messageCount: number;

  /** Timestamp of last activity (ISO 8601 string) */
  modified: string;

  /** Current status of the session */
  status: SessionStatus;

  /** Health of the source observation; omitted by older backends. */
  sourceHealth?: SessionSourceHealth;

  /** Set when c9watch cannot tell the status: `status` is then Connecting
   * and means "not understood" (roadmap M2). Omitted when certain. */
  statusCertainty?: 'uncertain';
  /** Why the status is uncertain. */
  statusCertaintyReason?: string;

  /** Content of the latest message */
  latestMessage: string;

  /** Name of the tool or reason awaiting attention (if status is NeedsAttention) */
  pendingToolName: string | null;

  /** The input of that tool: the command, file or question. Claude Code only. Remote
   * clients get it empty or not at all: its fields are not classified for them. */
  pendingToolInput?: unknown;

  /** What the session waits for; omitted while it works or by older backends. */
  waitingFor?: WaitingFor;

  /** One-line, tag-free preview of the last assistant text. */
  lastAssistantMessage?: string;

  /** Name set via `claude agents` Ctrl+T pin (CC ≥ 2.1.150). */
  officialName?: string | null;

  /** Session start timestamp from `claude agents --json` (ms since epoch). */
  startedAtMs?: number | null;

  /** Provider metadata is optional for compatibility; missing means Claude Code. */
  provider?: SessionProvider;
  /** Provider `reported` only: the source name the hook passed to `c9watch report`. */
  reportedSource?: string | null;
  surface?: SessionSurface;
  kind?: SessionKind;
  /**
   * Raw `entrypoint` from `claude`'s own per-pid session metadata (e.g. "cli",
   * "sdk-cli", "claude-vscode", "mcp", "remote_desktop"...). Only the CLI
   * backend populates this. Not an enum here on purpose — Claude Code adds
   * new values without notice, so this is rendered as-is rather than mapped
   * through a hardcoded label list that would silently miss new ones.
   */
  entrypoint?: string | null;
  agentKind?: AgentKind;
  parentThreadId?: string | null;
  rootSessionId?: string | null;
  agentPath?: string | null;
  agentNickname?: string | null;
  agentRole?: string | null;
  internalKind?: string | null;
  /** For an agent-team teammate: its name, team and lead session. */
  teammate?: TeammateLink | null;
  /** The session whose command started this session's process (`claude -p`, an Agent SDK program, Claude Code run by Codex). */
  launchedBy?: { provider: SessionProvider; sessionId: string; inferred?: boolean } | null;
  /** Who this session exchanged agent messages with (teammate and cross-session messages), most messages first. */
  messagePeers?: MessagePeer[] | null;
  /** Claude Code sessions this session started (`claude -p`) that are no longer live, newest first. */
  endedLaunches?: EndedLaunch[] | null;
  /** Backend-provided action capabilities (serialized from Rust snake_case fields). */
  openTarget?: 'terminal' | 'project' | 'application';
  canOpen?: boolean;
  canStop?: boolean;
  canRename?: boolean;
}

/** The link from an agent-team teammate session to its team and lead. */
/** One peer of a session's agent messages. */
/** A Claude Code session a live session started that is no longer live (its `derived-from` record). */
export interface EndedLaunch {
  id: string;
  /** Its first prompt, one line. */
  title: string;
  projectPath: string;
  startedAt: string;
  /** When its transcript was last written. */
  endedAt: string;
}

export interface MessagePeer {
  /** The name the messages carry (teammate name, or the sender's session name). Absent in a remote view without conversation access. */
  name?: string;
  /** `provider:id` of the peer's session, when the messages name it. */
  sessionKey?: string | null;
  /** A readable name when `name` is an agent ID (the subagent's description). */
  label?: string | null;
  /** Messages this session sent to the peer. */
  sent: number;
  /** Messages this session received from the peer. */
  received: number;
}

export interface TeammateLink {
  agentName: string;
  teamName: string;
  /** Session ID of the lead session that spawned the teammate. */
  leadSessionId: string;
  agentType?: string | null;
}

/**
 * Message type in conversation
 */
export type MessageType = 'User' | 'Assistant' | 'Thinking' | 'ToolUse' | 'ToolResult' | 'System';

/**
 * A base64-encoded image attached to a message
 */
export interface MessageImage {
  /** MIME type, e.g. "image/png" */
  mediaType: string;
  /** Base64-encoded image data */
  data: string;
}

/**
 * A message in a conversation
 */
export interface Message {
  /** Message timestamp (ISO 8601 string) */
  timestamp: string;

  /** Message type */
  messageType: MessageType;

  /** Message content text */
  content: string;

  /** Images attached to this message (screenshots pasted by the user) */
  images?: MessageImage[];

  /** Tool rows: the call this row belongs to, where the core records it apart from the text. */
  toolUseId?: string;

  /** Tool results: the transcript marks this result as an error. */
  isError?: boolean;

  /** Tool use rows: the call, as the core reads it (`session::tool_calls`). */
  toolCall?: ToolCallInfo;

  /** Tool result rows: the result, as the core reads it. */
  toolResult?: ToolResultInfo;

  /** User rows another agent sent: one part per message (`session::sent_by`). */
  sentBy?: AgentMessagePart[];
}

export type ToolKind =
  | 'command'
  | 'edit'
  | 'write'
  | 'patch'
  | 'read'
  | 'search'
  | 'plan'
  | 'agent'
  | 'fetch'
  | 'webSearch'
  | 'mcp'
  | 'other';

/** A tool use row, read by the core. */
export interface ToolCallInfo {
  /** Tool name as recorded. Empty when the row names none. */
  name: string;
  callId?: string;
  /** JSON input (key order kept), else its text, else null. Left out when `inputOffset` finds it in `content`. */
  input?: unknown;
  /** Where the input starts in `content` (a string index). */
  inputOffset?: number;
  /** The input text is JSON. */
  inputJson?: boolean;
  kind: ToolKind;
  mcp?: { server: string; tool: string };
  /** Command calls: the command that ran. */
  command?: string;
  /** Edit, write and patch calls: the files the call changes. */
  paths?: string[];
  /** The same on the result row this call pairs with. */
  pairKey: string;
  answered: boolean;
  failed?: boolean;
  exitCode?: number;
}

/** A tool result row, read by the core. */
export interface ToolResultInfo {
  callId?: string;
  /** The `pairKey` of the call it pairs with, if any. */
  pairKey?: string;
  isError?: boolean;
  /** The output without its wrapper; left out when it is `content`, or when `outputOffset` finds it there. */
  output?: string;
  /** Where the output starts in `content` (a string index). */
  outputOffset?: number;
}

export type AgentMessageSource = 'herdrCore' | 'teammate' | 'crossSession' | 't3Code' | 'orca';

/** One agent message of a user turn. */
export interface AgentMessagePart {
  /** The sender as the record names it: a terminal or teammate name, else an address or ID. */
  from: string;
  /** Herdr Core only: the sender's terminal address (`t7`, `box/t7`). */
  address?: string;
  source: AgentMessageSource;
  /** The message text, without the wrapper. */
  body: string;
}

/**
 * A conversation containing all messages for a session
 */
export interface Conversation {
  /** Session ID this conversation belongs to */
  sessionId: string;
  /** Provider namespace used to verify the response identity. */
  provider?: SessionProvider;

  /** Array of messages in chronological order */
  messages: Message[];
}

/**
 * A single result from the deep search command.
 * Contains the session ID and a short snippet from the matching message.
 */
export interface DeepSearchHit {
  sessionId: string;
  provider?: SessionProvider;
  surface?: SessionSurface;
  /** ~200-char snippet from the first matching message line, with '…' padding if truncated. */
  snippet: string;
}

/** Where a History session sits among the sessions it is related to. */
export interface HistoryTree {
  /** `provider:id` of the tree's root (equal to the session's own key for the root). */
  root: string;
  /** `provider:id` of the session it hangs under. */
  parent?: string | null;
  /** How it hangs under `parent`: `launched`, `teammate` or `thread`. */
  relation?: string | null;
  /** The link was matched, not recorded. */
  inferred?: boolean;
  /** Sessions in the tree, this one included. */
  size: number;
}

/**
 * A single entry from ~/.claude/history.jsonl (deduplicated by sessionId)
 */
export interface HistoryEntry {
  /** Session UUID */
  sessionId: string;

  /** Provider-scoped identity for UI maps; old payloads can derive it. */
  sessionKey?: string;

  /** The user's prompt text as displayed in Claude Code. May be an empty string. */
  display: string;

  /**
   * Timestamp in milliseconds since epoch (raw integer from history.jsonl).
   * Note: unlike other timestamps in this file which are ISO 8601 strings,
   * this is a Unix-ms number matching the raw format Claude Code writes.
   */
  timestamp: number;

  /** Full project path, e.g. /Users/you/Documents/GitHub/myproject */
  project: string;

  /** Last path segment of project, e.g. "myproject" */
  projectName: string;

  /** Main checkout of the git repository `project` is in (kept by the local index once the folder is gone). */
  repoRoot?: string | null;

  /** Folder name of the linked worktree `project` was in. */
  worktree?: string | null;

  /** The tree of related sessions this one belongs to, from the relations the local index kept. */
  tree?: HistoryTree | null;

  /** Custom title override — if set, shown instead of the first prompt */
  customTitle: string | null;

  /** Current Codex UI thread name from ~/.codex/session_index.jsonl. */
  codexTitle?: string | null;
  /** Current Cursor UI composer name from state.vscdb. */
  cursorTitle?: string | null;
  /** Claude Code's auto-generated title (`ai-title` in the session JSONL). */
  aiTitle?: string | null;
  provider?: SessionProvider;
  surface?: SessionSurface;
  /**
   * From the local index: the session's records were deleted. `display` is
   * empty and no title is kept. Absent when false.
   */
  sourceGone?: boolean;
}

/**
 * Cost data for a single session.
 */
export interface SessionCostRecord {
  sessionId: string;
  project: string;
  projectName: string;
  /** Main checkout of the git repository `project` is in. */
  repoRoot?: string | null;
  /** Folder name of the linked worktree `project` was in. */
  worktree?: string | null;
  /** Primary model (highest cost contributor) */
  model: string;
  cost: number;
  /** False when tokens are known but no local USD price is available. */
  costAvailable: boolean;
  inputTokens: number;
  cachedInputTokens: number;
  outputTokens: number;
  reasoningOutputTokens: number;
  /** ISO 8601 timestamp of earliest assistant message */
  timestamp: string;
  /** Date portion "YYYY-MM-DD" */
  date: string;
  /** Total tokens (input + output) for this session */
  totalTokens: number;
  /** Custom title or truncated first user message */
  sessionName: string;
  provider?: SessionProvider;
  surface?: SessionSurface;
  agentKind?: AgentKind;
  /** From the local index: the session's records were deleted. Absent when false. */
  sourceGone?: boolean;
}

/**
 * Daily cost aggregate.
 */
export interface DailyCost {
  date: string;
  cost: number;
  sessions: SessionCostRecord[];
}

/**
 * Per-project cost aggregate.
 */
export interface ProjectCost {
  project: string;
  projectName: string;
  totalCost: number;
  sessions: SessionCostRecord[];
}

/**
 * Per-model cost aggregate.
 */
export interface ModelCost {
  model: string;
  displayName: string;
  cost: number;
  percentage: number;
  provider?: SessionProvider;
  totalTokens: number;
  costAvailable: boolean;
}

/**
 * Full cost data returned by get_cost_data command.
 */
export interface CostData {
  totalCost: number;
  /** Sum of all input + output tokens across all sessions */
  totalTokens: number;
  /** Tokens retained in totals but excluded from USD totals because pricing is unavailable. */
  unpricedTokens: number;
  dailyCosts: DailyCost[];
  projectCosts: ProjectCost[];
  modelCosts: ModelCost[];
}

/**
 * A single memory file from a project's memory directory
 */
export interface MemoryFile {
  filename: string;
  content: string;
}

/**
 * Memory files owned by a Claude Code project or Codex's durable memory store.
 */
export interface ProjectMemory {
  /** Missing in older payloads, which are treated as Claude Code. */
  provider?: SessionProvider;
  projectName: string;
  projectPath: string;
  memoryDirPath: string;
  files: MemoryFile[];
}

export interface LogEntry {
  timestamp: string;
  level: 'info' | 'warn' | 'error';
  message: string;
}

/** A live Claude Code session that Claude Code keeps out of its registry. */
export interface HiddenClaudeSession {
  pid: number;
  cwd: string | null;
  reason: 'childSessionMarker';
  /** The Claude Code process that opened the app this session runs in. */
  parentClaudePid: number | null;
}

export interface DetectionDiagnostics {
  claudeProcessesFound: number;
  processesWithCwd: number;
  fdaLikelyNeeded: boolean;
  hiddenClaudeSessions?: HiddenClaudeSession[];
  /** Detection failed for several polls in a row: the list is the last good one. */
  sessionsStale?: boolean;
  /** Providers whose detection keeps failing while others answer: their cards are the last good ones. */
  staleProviders?: SessionProvider[];
  /** Providers whose records could not be read in the last poll. */
  unreadableSources?: UnreadableSource[];
}

export interface UnreadableSource {
  provider: SessionProvider;
  reason: string;
}

/** `c9watch doctor` (roadmap M2). */
export type HarnessState = 'verified' | 'unverified' | 'unreadable' | 'notInstalled';

export interface HarnessHealth {
  provider: SessionProvider;
  label: string;
  support: 'supported' | 'preview';
  /** Whether the Monitor hint may name this harness (Cursor: no). */
  monitorHint: boolean;
  state: HarnessState;
  installedVersion: string | null;
  installedVersionSource: 'binary' | 'server' | 'record' | null;
  /** Empty when no version is verified yet. */
  verifiedVersion: string;
  verifiedLine: 'exact' | 'minor' | 'major';
  dataRoot: string;
  dataRootState: 'missing' | 'readable' | 'unreadable';
  filesScanned: number;
  recordsScanned: number;
  unknownRecordTypes: Record<string, number>;
  unreadableRecords: number;
  uncertainSessions: number;
  reasons: { code: string; message: string }[];
}

export interface HarnessDoctorReport {
  /** Printed by `c9watch doctor`; the app's command leaves it out. */
  schema?: number;
  providers: HarnessHealth[];
}

export type TaskStatus = 'pending' | 'in_progress' | 'completed';

export interface Task {
  id: string;
  subject: string;
  activeForm: string;
  status: TaskStatus;
}

/**
 * Activity timeline of one session (`c9watch activity <key>`, schema 1).
 *
 * Mirrors `src-tauri/core/src/session/activity.rs`. Fields without a value are
 * left out of the JSON, except `ActivityCost.cost`, which is `null` when the
 * model has no price. A sample with every kind of event is in
 * `src/lib/data/samples/activity-timeline.sample.json` (synthetic, generated
 * by the Rust test `ui_sample_is_the_assembled_synthetic_session`).
 */
export interface SessionActivity {
  /** Version of this shape. 1. */
  schema: number;
  /** `provider:id` */
  sessionKey: string;
  sessionId: string;
  provider: SessionProvider;
  projectPath?: string;
  summary: ActivitySummary;
  /** In time order; `seq` counts from 0. */
  events: ActivityEvent[];
  /**
   * The session's records were deleted and this is the summary the local
   * index kept: `events` is empty. Absent when false.
   */
  sourceGone?: boolean;
}

/** Totals over the events. Holds no command text and no descriptions. */
export interface ActivitySummary {
  startedAt?: string;
  endedAt?: string;
  /** Number of `prompt` events. */
  turns: number;
  /** Distinct paths of the edits that did not fail, sorted. */
  filesChanged: string[];
  /** Number of `fileEdit` events that did not fail. */
  fileEdits: number;
  commands: number;
  subagents: number;
  /** Number of `toolCall` events. Left out when 0. */
  toolCalls?: number;
  /** Number of `wait` events (closed waits only). */
  waits: number;
  /** Sum of the `wait` durations. */
  waitMs: number;
  /**
   * Set when the record ends with the agent waiting for the user: the time of
   * the last turn end, or of a question with no answer, with no prompt and no
   * agent action after it. Describes the record only: it does not say whether
   * the session is still running (a session closed while waiting keeps it).
   */
  waitingSince?: string;
  /** Sum of the turn durations. */
  activeMs: number;
  /** Left out when the records hold no token usage. */
  cost?: ActivityCost;
}

/**
 * Token usage and its estimated cost, for one turn or for the session.
 *
 * The token fields mean what the provider records, which differs: see the
 * table on `ActivityCost` in `src-tauri/core/src/session/activity.rs`.
 * Claude Code: `inputTokens` excludes cache reads and writes, and
 * `totalTokens` is input + output only. Codex: `cachedInputTokens` is part of
 * `inputTokens`, `reasoningOutputTokens` part of `outputTokens`, and
 * `cacheWriteTokens` is always 0.
 */
export interface ActivityCost {
  /**
   * USD. `null` when a model has no price; the tokens are still reported.
   * (The `cost` command prints `0` with `costAvailable: false` instead.)
   */
  cost: number | null;
  costAvailable: boolean;
  /** The model with the most tokens (the first one seen on a tie). */
  model?: string;
  inputTokens: number;
  cachedInputTokens: number;
  /** Claude Code cache writes. Always 0 for Codex. */
  cacheWriteTokens: number;
  outputTokens: number;
  reasoningOutputTokens: number;
  totalTokens: number;
  /**
   * Only on a Claude Code summary the local index kept from a build that
   * did not record cache writes: `cacheWriteTokens` is 0 because it was not
   * recorded, not because there were none.
   */
  cacheWriteTokensUnknown?: boolean;
}

export type ActivityStatus = 'ok' | 'error' | 'pending';
export type ActivityFileOp = 'add' | 'edit' | 'write' | 'delete' | 'move';
export type ActivityWaitReason = 'input' | 'question';
/**
 * What a `command` event comes from, when it is not a tool call record:
 * `execution`, a Codex record of a command that ran (`timestamp` is when it
 * finished); `scriptCallSite`, a `tools.exec_command(...)` call found in a
 * Codex code-mode script of a rollout without execution records (not a record
 * of a run: no status or duration, `timestamp` and `callId` are the script's).
 */
export type ActivityCommandRecord = 'execution' | 'scriptCallSite';

interface ActivityEventBase {
  seq: number;
  /** RFC 3339, as recorded. */
  timestamp: string;
  /** Tool call id, when the event comes from a tool call. */
  callId?: string;
}

/** The user sent a prompt. The text is not included. */
export interface ActivityPromptEvent extends ActivityEventBase {
  kind: 'prompt';
}

/** A tool call changed one file. */
export interface ActivityFileEditEvent extends ActivityEventBase {
  kind: 'fileEdit';
  tool: string;
  op: ActivityFileOp;
  /** Absolute for Claude Code; for Codex, relative to the session's folder when the file is in it. */
  path: string;
  /** For a move, the old path. */
  fromPath?: string;
  status?: ActivityStatus;
}

export interface ActivityCommandEvent extends ActivityEventBase {
  kind: 'command';
  tool: string;
  /**
   * One line, at most 200 characters. Left out when the records hold no
   * command text, and by `--compact`.
   */
  command?: string;
  /** `command` was cut. Left out when false. */
  truncated?: boolean;
  /** Only when the records hold the command's result. */
  durationMs?: number;
  status?: ActivityStatus;
  /** Left out for a tool call record (the usual case). */
  recordedAs?: ActivityCommandRecord;
}

export interface ActivitySubagentEvent extends ActivityEventBase {
  kind: 'subagent';
  /** One line, at most 200 characters. Metadata: kept by `--compact`. */
  agentType?: string;
  /** Left out by `--compact`. */
  description?: string;
  endedAt?: string;
  durationMs?: number;
  status?: ActivityStatus;
  /** `provider:id` of the subagent's own session, when it has one. */
  childSessionKey?: string;
}

/** Any other tool call: a read, a search, a web fetch, an MCP tool... */
export interface ActivityToolCallEvent extends ActivityEventBase {
  kind: 'toolCall';
  tool: string;
  /** The path, pattern, URL or query the call names. Left out by `--compact`. */
  target?: string;
  durationMs?: number;
  status?: ActivityStatus;
}

/** The agent waited for the user, and the wait is over. */
export interface ActivityWaitEvent extends ActivityEventBase {
  kind: 'wait';
  reason: ActivityWaitReason;
  durationMs: number;
  endedAt: string;
}

export interface ActivityTurnEndEvent extends ActivityEventBase {
  kind: 'turnEnd';
  durationMs?: number;
  /** Cost of this turn. */
  cost?: ActivityCost;
  /**
   * The user stopped the turn (Claude Code: a user line whose text, system
   * tags removed, is exactly "[Request interrupted by user]" or "[Request
   * interrupted by user for tool use]"; Codex: `turn_aborted`). Left out when
   * false.
   */
  aborted?: boolean;
}

export type ActivityEvent =
  | ActivityPromptEvent
  | ActivityFileEditEvent
  | ActivityCommandEvent
  | ActivitySubagentEvent
  | ActivityToolCallEvent
  | ActivityWaitEvent
  | ActivityTurnEndEvent;

/**
 * Review card of one Claude Code or Codex session: `c9watch review <key>`
 * and the REVIEW tab (`docs/schema/review.schema.json`). Flags are rules over
 * the records, never a model's judgement.
 */
export interface SessionReview {
  schema: number;
  sessionKey: string;
  sessionId: string;
  provider: SessionProvider;
  title?: string;
  projectPath?: string;
  gitBranch?: string;
  startedAt?: string;
  endedAt?: string;
  endedAs: 'saidDone' | 'waitingForYou' | 'stoppedByYou' | 'midTurn';
  /** `clear`: no flag, which is not a pass: the text says what the record
   *  shows of the last test run. */
  verdict: { level: 'check' | 'look' | 'clear'; text: string };
  flags: ReviewFlag[];
  /** What the person may want to know about: edits outside the project,
   *  commands that can lose work, files that changed without a record. Not
   *  counted in the verdict. */
  notes?: ReviewFlag[];
  files: {
    count: number;
    added?: number;
    removed?: number;
    items: ReviewChangedFile[];
    /** Working-tree files changed during the session that none of its
     *  recorded edits shows (`git status`, by change time). */
    unrecorded?: ReviewUnrecordedFile[];
  };
  commands: { count: number; failed: number; items: ReviewCommand[] };
  facts: {
    durationMs?: number;
    activeMs: number;
    waits: number;
    waitMs: number;
    cost: number | null;
    subagents: number;
    lastTest?: ReviewLastRun;
    lastCheck?: ReviewLastRun;
    /** Tests ran, and none that is known to have run on the work: in another
     *  checkout, or on another version of the code. No `lastTest` then. */
    testsElsewhere?: true;
  };
  reviewedAt?: string;
  /** In the queue: the tree of related sessions it shares with another
   *  session of the queue. */
  tree?: HistoryTree;
}

export type ReviewFlagKind =
  | 'claimedSuccess'
  | 'endedOnFailure'
  | 'narrowerRerun'
  | 'editedAfterPass'
  | 'noTestRun'
  | 'testsChanged'
  | 'outsideProject'
  | 'historyRewrite'
  | 'discardsWork'
  | 'skippedHooks'
  | 'sensitiveFile'
  | 'unrecordedChanges'
  | 'secretAccess'
  | 'dangerousCommand';

export interface ReviewFlag {
  kind: ReviewFlagKind | (string & {});
  /** `note`: in `notes`, not a warning. */
  severity: 'high' | 'medium' | 'note';
  title: string;
  timestamp: string;
  /** `seq` of the event in the session's activity; of what a subagent did,
   *  that of the event that shows the subagent. Not unique. */
  seq: number;
  callId?: string;
  /** A subagent did it: what it was asked to do, else its type. */
  subagent?: string;
  command?: string;
  exitCode?: number;
  /** The line of the run's output that gives its result. */
  resultLine?: string;
  /** `narrowerRerun`: the failed run. */
  earlierCommand?: string;
  path?: string;
  /** Every file the flag is about. */
  paths?: string[];
  added?: number;
  removed?: number;
  editedAfter?: string[];
  quote?: string;
  quoteAt?: string;
  /** `secretAccess`, `dangerousCommand`: built-in rule id or `custom:<pattern>`. */
  rule?: string;
  /** One of the person's own rules (Settings › Review). */
  custom?: boolean;
}

export interface ReviewChangedFile {
  path: string;
  displayPath: string;
  /** Only a subagent edited it: what that one was asked to do, else its type. */
  subagent?: string;
  outsideProject?: boolean;
  created?: boolean;
  deleted?: boolean;
  added?: number;
  removed?: number;
  edits: number;
  seq: number;
  timestamp: string;
  lastSeq?: number;
}

export interface ReviewUnrecordedFile {
  displayPath: string;
  modifiedAt: string;
  status: string;
}

export type ReviewRunResult = 'passed' | 'failed' | 'unknown';

export interface ReviewCommand {
  /** Not unique: see `ReviewFlag`. */
  seq: number;
  timestamp: string;
  /** A subagent ran it: what it was asked to do, else its type. */
  subagent?: string;
  command?: string;
  status?: ActivityStatus;
  exitCode?: number;
  durationMs?: number;
  check?: 'test' | 'check';
  result?: ReviewRunResult;
  /** Why `result` is `unknown`, in English. */
  unknownBecause?: string;
  /** The line of its output that gives the result. */
  resultLine?: string;
  laterPassed?: boolean;
  risk?: 'forcesMain' | 'rewritesHistory' | 'discardsWork' | 'skipsHooks' | 'rewritesOwnHistory';
  /** The strongest danger rule the command matches. */
  danger?: { level: DangerLevel; title: string };
}

export type DangerLevel = 'warning' | 'critical';

/** One of the person's own danger rules in `review-flags.json`. */
export interface DangerCustomRule {
  /** Path glob, or a command's first words, or `regex:<pattern>`. */
  pattern: string;
  level: DangerLevel;
  label?: string;
}

export interface DangerConfig {
  schema?: number;
  paths: DangerCustomRule[];
  commands: DangerCustomRule[];
  /** Built-in rule id → level, or `off`. */
  builtin: Record<string, DangerLevel | 'off'>;
}

export interface DangerBuiltinRule {
  id: string;
  kind: 'path' | 'command';
  label: string;
  matches: string;
  defaultLevel: DangerLevel;
}

/** Settings › Review › Flags. */
export interface DangerSettings {
  /** Where `review-flags.json` is. */
  path?: string;
  builtins: DangerBuiltinRule[];
  config: DangerConfig;
  error?: string;
}

export interface ReviewLastRun {
  status: ActivityStatus;
  result?: ReviewRunResult;
  timestamp: string;
  seq: number;
  /** A subagent ran it: what it was asked to do, else its type. */
  subagent?: string;
  command?: string;
  /** The line of its output that gives the result. */
  resultLine?: string;
  /** Files edited after the run. */
  editedAfter?: number;
}

export interface ReviewQueue {
  schema: number;
  since: string;
  toReview: SessionReview[];
  reviewed: SessionReview[];
  /** `reviewed.json` could not be read: every session is listed as to
   *  review, and marking fails until the file is fixed. */
  storeError?: string;
}

/**
 * What a session changed in its git repository: `c9watch review <key>
 * --changes` and the REVIEW tab's Changes view
 * (`docs/schema/changes.schema.json`).
 */
export interface SessionChanges {
  schema: number;
  sessionKey: string;
  repoRoot?: string;
  base?: ChangesBase;
  baseChoices?: ChangesBaseChoice[];
  files: FileChange[];
  truncated?: boolean;
  /** Why there is no diff. */
  note?: string;
}

export interface ChangesBase {
  commit: string;
  short: string;
  /** `recorded`: c9watch wrote HEAD down when the session started;
   *  `beforeStart`: the last commit before the session's first record. */
  source: 'chosen' | 'recorded' | 'beforeStart' | 'head' | 'empty';
  committedAt?: string;
  subject?: string;
}

export interface ChangesBaseChoice {
  commit: string;
  short: string;
  committedAt: string;
  subject: string;
}

export interface FileChange {
  /** Relative to the repository root. */
  path: string;
  absolutePath: string;
  status: 'added' | 'modified' | 'deleted';
  /** The record shows the agent editing it. */
  recorded?: boolean;
  /** It had uncommitted changes when the session started. */
  dirtyBefore?: boolean;
  added: number;
  removed: number;
  binary?: boolean;
  tooLarge?: boolean;
  hunks: DiffHunk[];
}

export interface DiffHunk {
  oldStart: number;
  oldLines: number;
  newStart: number;
  newLines: number;
  section?: string;
  lines: Array<{ kind: 'ctx' | 'add' | 'del'; text: string; old?: number; new?: number }>;
}
