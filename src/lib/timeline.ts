/**
 * Session timeline: its event model, the mapping from the activity contract
 * (`SessionActivity`, `c9watch activity`, schema 1), and the inspector model.
 * The list view groups these events by turn (`timeline-list.ts`,
 * `SessionTimelineList.svelte`); the horizontal canvas it replaced (owner,
 * 2026-12-05) is gone with its scale and lane layout.
 *
 * Ported from the owner's reference branch `feature/session-timeline-polish`
 * (`src/lib/timeline.ts`). The reference read its own `get_session_timeline`
 * command (tool input and output, message indexes) and fell back to the
 * conversation; here the only source is the activity contract, so the
 * conversation fallback, tool results and "open in conversation" are gone.
 *
 * Mapping rules (`timelineFromActivity`):
 * - A turn is a segment from its `prompt` to the next `turnEnd`. A turn end
 *   with `aborted` gives the status `interrupted`. A turn with no turn end
 *   before the next prompt or the end of the record is open: it spans to its
 *   last recorded event, has no duration, and is `running` only when it is the
 *   last turn and the caller says the session is live; otherwise `neutral`.
 *   A turn end before its prompt counts as missing: no end, no duration.
 *   A turn end without a prompt before it is a segment of its `durationMs`
 *   ending at its time, or a point when it has none.
 * - `command`: a segment of `durationMs` from its time; an `execution` record
 *   is written when the command ended, so its segment ends at its time. A
 *   `scriptCallSite` is not a record of a run: a point, `neutral`, inferred.
 * - `fileEdit`: a point (the contract gives no duration).
 * - `toolCall` (reads, searches, web, MCP, skills): a segment of its
 *   `durationMs` from its time, or a point. Its title is the tool and what
 *   it names (`Read src/a.ts`, `notion · search "q"`).
 * - `subagent`: from its time to `endedAt`, or to its time + `durationMs`.
 * - `wait`: from its time to `endedAt` (both always given). An open wait
 *   (`summary.waitingSince`) is not shown: the card's status says it.
 * - Statuses: `ok` → `success`, `error` → `error`, no status → `neutral`
 *   (shown as "Recorded"). `pending` → `running` only for an event of the
 *   last turn while that turn is open (no turn end yet) and the caller says
 *   the session is live; otherwise `pending`. A subagent's Content text says
 *   "running" exactly when its status is `running`.
 * - When a duration is missing, the event is a point: its clip starts at its
 *   time and is as wide as its label, which claims no duration; the
 *   inspector shows "—". An end before its start counts as missing.
 * - Events whose time does not parse, and kinds this build does not know,
 *   are left out. A time that is not a string, or a start or end outside the
 *   range a Date can hold (a huge duration), counts as missing: the mapping
 *   never throws, whatever the JSON holds. The output is sorted by start
 *   time, then by input order.
 */

import type {
	ActivityCommandEvent,
	ActivityEvent,
	ActivityFileEditEvent,
	ActivityStatus,
	ActivitySubagentEvent,
	ActivityToolCallEvent,
	ActivityTurnEndEvent,
	ActivityWaitEvent,
	SessionActivity
} from './types';
import { activityCostLabel, displayPath, formatActivityDuration } from './activity-utils';
import { formatMessageTime } from './time-utils';

/** Shown instead of a command whose text the records do not hold. */
export const COMMAND_NOT_RECORDED = '(command text not recorded)';

export type TimelineCategory = 'conversation' | 'command' | 'tool' | 'file' | 'agent' | 'wait';
export type TimelineStatus = 'neutral' | 'running' | 'success' | 'error' | 'pending' | 'interrupted';

/** One clip of the timeline. */
export interface TimelineEvent {
	id: string;
	/** Position in the input, for a stable order between equal times. */
	sequence: number;
	/** Start, RFC 3339. */
	timestamp: string;
	/** End, when the record gives one. Left out for a point. */
	endTimestamp?: string;
	/** Duration given by the contract, when it gives one. */
	durationMs?: number;
	category: TimelineCategory;
	/** The activity kind (`turn` for a prompt…turn end segment). */
	eventType: string;
	title: string;
	/** Text of the inspector's Content block (turns, subagents, waits). */
	detail: string;
	actorId: string;
	actorLabel: string;
	status: TimelineStatus;
	toolName?: string;
	callId?: string;
	command?: string;
	files?: string[];
	/** Turn the event belongs to: 1 for the first prompt; 0 before any prompt. */
	turn: number;
	/** A turn without a turn end. */
	open?: boolean;
	/** A turn's cost (`$0.42`), when its turn end gives one. */
	costLabel?: string;
	/** A wait's reason. */
	waitReason?: 'input' | 'question';
	/** True when a field comes from recorded tool arguments, not observed state. */
	inferred: boolean;
}

export interface SessionTimeline {
	sessionKey: string;
	events: TimelineEvent[];
}

export interface TimelineMappingOptions {
	/** The session is working now: an open last turn and pending calls run. */
	live?: boolean;
}

const SESSION_ACTOR = 'session';
const SESSION_ACTOR_LABEL = 'Agent';

export function timelineFromActivity(
	activity: SessionActivity | null | undefined,
	options: TimelineMappingOptions = {}
): SessionTimeline {
	const sessionKey = typeof activity?.sessionKey === 'string' ? activity.sessionKey : '';
	const input = Array.isArray(activity?.events) ? activity.events : [];
	const projectPath = text(activity?.projectPath);
	const live = options.live === true;
	const events: TimelineEvent[] = [];

	interface OpenTurn {
		number: number;
		sequence: number;
		timestamp: string;
		startMs: number;
		lastMs: number;
		lastTimestamp: string | null;
	}
	let open: OpenTurn | null = null;
	let turn = 0;
	let promptCount = 0;

	const closeOpen = (end: ActivityTurnEndEvent | null, isLast: boolean) => {
		if (!open) return;
		const current = open;
		open = null;
		if (!Number.isFinite(current.startMs)) return;
		const base = {
			id: `turn-${current.number}`,
			sequence: current.sequence,
			timestamp: current.timestamp,
			category: 'conversation' as const,
			eventType: 'turn',
			title: `Turn ${current.number}`,
			actorId: SESSION_ACTOR,
			actorLabel: SESSION_ACTOR_LABEL,
			turn: current.number,
			inferred: false
		};
		if (end) {
			const endMs = timeOf(end.timestamp);
			const valid = endMs !== null && endMs >= current.startMs;
			events.push({
				...base,
				endTimestamp: valid ? end.timestamp : undefined,
				durationMs: valid ? positive(end.durationMs) : undefined,
				detail: turnEndText(end),
				costLabel: activityCostLabel(end.cost) ?? undefined,
				status: end.aborted === true ? 'interrupted' : 'neutral'
			});
			return;
		}
		const spans = current.lastTimestamp !== null && current.lastMs > current.startMs;
		events.push({
			...base,
			endTimestamp: spans ? (current.lastTimestamp as string) : undefined,
			detail: '',
			status: isLast && live ? 'running' : 'neutral',
			open: true
		});
	};

	input.forEach((raw, index) => {
		if (!raw || typeof raw !== 'object') return;
		const event = raw as ActivityEvent;
		const startMs = timeOf(event.timestamp) ?? NaN;
		if (event.kind === 'prompt') {
			closeOpen(null, false);
			promptCount += 1;
			turn = promptCount;
			open = {
				number: promptCount,
				sequence: index,
				timestamp: event.timestamp,
				startMs,
				lastMs: startMs,
				lastTimestamp: null
			};
			return;
		}
		if (event.kind === 'turnEnd') {
			if (open) {
				closeOpen(event, false);
				return;
			}
			const mapped = loneTurnEnd(event, index, turn);
			if (mapped) events.push(mapped);
			return;
		}
		const mapped = mapEvent(event, index, turn, projectPath);
		if (!mapped) return;
		events.push(mapped);
		if (open) {
			const end = mapped.endTimestamp ?? mapped.timestamp;
			const endMs = timeOf(end);
			if (endMs !== null && endMs > open.lastMs) {
				open.lastMs = endMs;
				open.lastTimestamp = end;
			}
		}
	});
	const openTurn = open as OpenTurn | null;
	const lastOpenTurn = openTurn !== null && Number.isFinite(openTurn.startMs) ? openTurn.number : null;
	closeOpen(null, true);

	// One rule for the status and the text: a pending call runs only in the
	// last, still open turn of a live session.
	for (const event of events) {
		if (event.status !== 'pending' || !live || lastOpenTurn === null || event.turn !== lastOpenTurn) continue;
		event.status = 'running';
		if (event.eventType === 'subagent') event.detail = joinFacts(event.detail, 'running');
	}

	const sorted = events
		.map((event) => ({ event, ms: timeOf(event.timestamp) }))
		.filter((entry): entry is { event: TimelineEvent; ms: number } => entry.ms !== null)
		.sort((left, right) => left.ms - right.ms || left.event.sequence - right.event.sequence)
		.map((entry) => entry.event);
	return { sessionKey, events: sorted };
}

function mapEvent(
	event: ActivityEvent,
	index: number,
	turn: number,
	projectPath: string | null
): TimelineEvent | null {
	if (timeOf(event.timestamp) === null) return null;
	const base = {
		id: `activity-${index}`,
		sequence: index,
		actorId: SESSION_ACTOR,
		actorLabel: SESSION_ACTOR_LABEL,
		callId: text(event.callId) ?? undefined,
		turn,
		inferred: false
	};
	switch (event.kind) {
		case 'command':
			return { ...base, ...commandFields(event) };
		case 'fileEdit':
			return { ...base, ...fileFields(event, projectPath) };
		case 'subagent':
			return { ...base, ...subagentFields(event, index) };
		case 'toolCall':
			return { ...base, ...toolFields(event, projectPath) };
		case 'wait':
			return { ...base, ...waitFields(event) };
		default:
			return null;
	}
}

function commandFields(event: ActivityCommandEvent) {
	let duration = positive(event.durationMs);
	const command = text(event.command)?.trim() ? (event.command as string) : undefined;
	const shown = command ? (event.truncated === true ? `${command}…` : command) : undefined;
	let timestamp = event.timestamp;
	let endTimestamp: string | undefined;
	if (duration !== undefined) {
		// An execution record is written when the command ended.
		const execution = event.recordedAs === 'execution';
		const other = shiftIso(event.timestamp, execution ? -duration : duration);
		if (other === undefined) duration = undefined;
		else if (execution) {
			timestamp = other;
			endTimestamp = event.timestamp;
		} else endTimestamp = other;
	}
	const callSite = event.recordedAs === 'scriptCallSite';
	return {
		timestamp,
		endTimestamp,
		durationMs: duration,
		category: 'command' as const,
		eventType: 'command',
		title: shown ? commandTitle(shown) : COMMAND_NOT_RECORDED,
		detail: '',
		status: callSite ? ('neutral' as const) : mapStatus(event.status),
		toolName: text(event.tool) ?? undefined,
		command: shown,
		inferred: callSite
	};
}

/**
 * A command as a clip names it: without a leading `cd <dir> &&` (or `;`),
 * which agents put before most commands and which hides what ran. The
 * inspector still shows the whole command.
 */
export function commandTitle(command: string): string {
	let rest = command;
	for (;;) {
		const match = /^\s*cd\s+("[^"]*"|'[^']*'|\S+)\s*(?:&&|;)\s*/.exec(rest);
		if (!match || match[0].length >= rest.length) break;
		rest = rest.slice(match[0].length);
	}
	return rest.trim() || command;
}

/** `mcp__notion__search` → `notion · search`; other names unchanged. */
export function toolLabel(tool: string): string {
	const mcp = /^mcp__(.+?)__(.+)$/.exec(tool);
	return mcp ? `${mcp[1]} · ${mcp[2]}` : tool;
}

function toolFields(event: ActivityToolCallEvent, projectPath: string | null) {
	let duration = positive(event.durationMs);
	const endTimestamp = duration !== undefined ? shiftIso(event.timestamp, duration) : undefined;
	if (endTimestamp === undefined) duration = undefined;
	const tool = text(event.tool) ?? 'Tool';
	const target = text(event.target);
	const shownTarget = target ? displayPath(target, projectPath) || target : null;
	return {
		timestamp: event.timestamp,
		endTimestamp,
		durationMs: duration,
		category: 'tool' as const,
		eventType: 'toolCall',
		title: shownTarget ? `${toolLabel(tool)} ${shownTarget}` : toolLabel(tool),
		detail: '',
		status: mapStatus(event.status),
		toolName: tool,
		// The target comes from the tool call's arguments.
		inferred: true
	};
}

function fileFields(event: ActivityFileEditEvent, projectPath: string | null) {
	const path = text(event.path) ?? '';
	const from = text(event.fromPath);
	return {
		timestamp: event.timestamp,
		category: 'file' as const,
		eventType: 'fileEdit',
		title: displayPath(path, projectPath) || path,
		detail: '',
		status: mapStatus(event.status),
		toolName: text(event.tool) ?? undefined,
		files: from ? [from, path] : path ? [path] : undefined,
		// Paths come from the tool call's arguments.
		inferred: true
	};
}

function subagentFields(event: ActivitySubagentEvent, index: number) {
	let duration = positive(event.durationMs);
	const endedMs = timeOf(event.endedAt);
	const startMs = timeOf(event.timestamp) ?? NaN;
	let endTimestamp: string | undefined;
	if (endedMs !== null && endedMs >= startMs) endTimestamp = event.endedAt;
	else if (duration !== undefined) {
		endTimestamp = shiftIso(event.timestamp, duration);
		if (endTimestamp === undefined) duration = undefined;
	}
	const agentType = text(event.agentType);
	const description = text(event.description);
	// "running" is added by `timelineFromActivity`, together with the status.
	const facts = [
		description && agentType ? agentType : '',
		formatActivityDuration(duration),
		event.status === 'error' ? 'failed' : ''
	];
	return {
		timestamp: event.timestamp,
		endTimestamp,
		durationMs: duration,
		category: 'agent' as const,
		eventType: 'subagent',
		title: description ?? agentType ?? 'Subagent',
		detail: joinFacts('Subagent', ...facts),
		actorId: text(event.childSessionKey) ?? text(event.callId) ?? `subagent-${index}`,
		actorLabel: agentType ?? 'Subagent',
		status: mapStatus(event.status)
	};
}

function waitFields(event: ActivityWaitEvent) {
	const endedMs = timeOf(event.endedAt);
	const startMs = timeOf(event.timestamp) ?? NaN;
	const label = event.reason === 'question' ? 'Waited on a question' : 'Waited for you';
	return {
		timestamp: event.timestamp,
		endTimestamp: endedMs !== null && endedMs >= startMs ? event.endedAt : undefined,
		durationMs: positive(event.durationMs),
		category: 'wait' as const,
		eventType: 'wait',
		title: label,
		waitReason: event.reason === 'question' ? ('question' as const) : ('input' as const),
		detail: joinFacts(label, formatActivityDuration(event.durationMs)),
		status: 'neutral' as const
	};
}

/** A turn end with no prompt before it: a segment of its duration, or a point. */
function loneTurnEnd(
	event: ActivityTurnEndEvent,
	index: number,
	turn: number
): TimelineEvent | null {
	if (timeOf(event.timestamp) === null) return null;
	let duration = positive(event.durationMs);
	const start = duration !== undefined ? shiftIso(event.timestamp, -duration) : undefined;
	if (start === undefined) duration = undefined;
	return {
		id: `activity-${index}`,
		sequence: index,
		timestamp: start ?? event.timestamp,
		endTimestamp: start !== undefined ? event.timestamp : undefined,
		durationMs: duration,
		category: 'conversation',
		eventType: 'turnEnd',
		title: turnEndLabel(event),
		detail: turnEndText(event),
		actorId: SESSION_ACTOR,
		actorLabel: SESSION_ACTOR_LABEL,
		status: event.aborted === true ? 'interrupted' : 'neutral',
		turn,
		inferred: false
	};
}

function turnEndLabel(event: ActivityTurnEndEvent): string {
	return event.aborted === true ? 'Turn interrupted' : 'Turn ended';
}

/** `Turn ended · 2m 0s · $0.01`: label, duration and cost (as the summary words it). */
function turnEndText(event: ActivityTurnEndEvent): string {
	return joinFacts(turnEndLabel(event), formatActivityDuration(event.durationMs), activityCostLabel(event.cost) ?? '');
}

function joinFacts(...parts: string[]): string {
	return parts.filter(Boolean).join(' · ');
}

/** `pending` becomes `running` in `timelineFromActivity`, by the turn rule. */
function mapStatus(status: ActivityStatus | undefined): TimelineStatus {
	if (status === 'ok') return 'success';
	if (status === 'error') return 'error';
	if (status === 'pending') return 'pending';
	return 'neutral';
}

function positive(value: unknown): number | undefined {
	return typeof value === 'number' && Number.isFinite(value) && value > 0 ? value : undefined;
}

function text(value: unknown): string | null {
	return typeof value === 'string' && value.length > 0 ? value : null;
}

/** Largest distance from 1970 a Date holds (ECMA-262 time values). */
const MAX_TIME_MS = 8.64e15;

/** Milliseconds of an RFC 3339 string; `null` for anything else. */
function timeOf(value: unknown): number | null {
	if (typeof value !== 'string' || value.length === 0) return null;
	const ms = Date.parse(value);
	return Number.isFinite(ms) && Math.abs(ms) <= MAX_TIME_MS ? ms : null;
}

/** ISO string of a time, or `undefined` when a Date cannot hold it. */
function isoAt(ms: number): string | undefined {
	return Number.isFinite(ms) && Math.abs(ms) <= MAX_TIME_MS ? new Date(ms).toISOString() : undefined;
}

/** `timestamp` moved by `deltaMs`; `undefined` when either is out of range. */
function shiftIso(timestamp: string, deltaMs: number): string | undefined {
	const ms = timeOf(timestamp);
	return ms === null ? undefined : isoAt(ms + deltaMs);
}

// ── Formatting ──────────────────────────────────────────────────────────────

/**
 * Clock time as the app writes it (en-US, `03:07 PM`, the conversation's
 * `formatMessageTime`), with seconds when asked; `—` for a time a Date
 * cannot hold.
 */
export function formatTimelineTime(timestamp: string | number, includeSeconds = true): string {
	const ms = typeof timestamp === 'number' ? timestamp : timeOf(timestamp);
	const iso = ms === null ? undefined : isoAt(ms);
	if (iso === undefined) return '—';
	if (!includeSeconds) return formatMessageTime(iso);
	// One formatter for every clip label (`toLocaleTimeString` builds one per call).
	clockWithSeconds ??= new Intl.DateTimeFormat('en-US', { hour: '2-digit', minute: '2-digit', second: '2-digit' });
	return clockWithSeconds.format(new Date(iso));
}

let clockWithSeconds: Intl.DateTimeFormat | undefined;

/** `1 event`, `2 events`. */
export function countLabel(count: number, one: string, many: string): string {
	return `${count} ${count === 1 ? one : many}`;
}

// ── Inspector model ─────────────────────────────────────────────────────────

export type InspectorTabId = 'summary' | 'payload' | 'schema' | 'timing';

export interface JsonRow {
	depth: number;
	key?: string;
	value: string;
	kind: 'string' | 'number' | 'boolean' | 'null' | 'empty';
}

export interface TimelineInspectorModel {
	kindLabel: string;
	hierarchy: string;
	payloadText: string | null;
	payloadTree: JsonRow[] | null;
	contentText: string | null;
	schema: { name: string; description: string } | null;
	startedLabel: string;
	durationMs: number | null;
	timingSource: string;
	tabs: InspectorTabId[];
}

// Only the tools the activity contract records (commands and file changes).
const TOOL_SCHEMA: Array<{ test: RegExp; description: string }> = [
	{ test: /^(bash|shell|exec|exec_command)$/, description: 'Execute a shell command and return stdout/stderr.' },
	{ test: /^write$/, description: 'Write file contents. The path comes from recorded tool arguments.' },
	{ test: /^(edit|str_replace|strreplace|apply_patch)$/, description: 'Change files by replacing text or applying a patch. A patch can also add and delete files.' }
];

export function formatInspectorClock(timestamp: string): string {
	const date = new Date(timestamp);
	if (Number.isNaN(date.getTime())) return timestamp || '—';
	const pad = (value: number, width = 2) => String(value).padStart(width, '0');
	return `${date.getFullYear()}-${pad(date.getMonth() + 1)}-${pad(date.getDate())} ${pad(date.getHours())}:${pad(date.getMinutes())}:${pad(date.getSeconds())}.${pad(date.getMilliseconds(), 3)}`;
}

export function inspectTimelineEvent(event: TimelineEvent): TimelineInspectorModel {
	const isToolish = event.category === 'command' || event.category === 'file';
	const payloadText = isToolish ? reconstructPayload(event) : null;
	const contentText = !isToolish && event.detail.trim() ? event.detail.trim() : null;
	const schema = knownToolSchema(event.toolName);
	const startMs = Date.parse(event.timestamp);
	const endMs = event.endTimestamp ? Date.parse(event.endTimestamp) : NaN;
	let durationMs: number | null = event.durationMs ?? null;
	if (durationMs === null && !event.open && Number.isFinite(startMs) && Number.isFinite(endMs) && endMs >= startMs) {
		durationMs = endMs - startMs;
	}

	const tabs: InspectorTabId[] = ['summary'];
	if (payloadText) tabs.push('payload');
	if (schema) tabs.push('schema');
	tabs.push('timing');

	return {
		kindLabel: inspectorKindLabel(event),
		hierarchy: inspectorHierarchy(event),
		payloadText,
		payloadTree: payloadText ? jsonRows(payloadText) : null,
		contentText,
		schema,
		startedLabel: formatInspectorClock(event.timestamp),
		durationMs,
		timingSource: 'Session timestamps',
		tabs
	};
}

function inspectorKindLabel(event: TimelineEvent): string {
	if (event.category === 'command') return 'COMMAND';
	if (event.category === 'file') return 'FILE';
	if (event.category === 'agent') return 'AGENT';
	if (event.category === 'wait') return 'WAIT';
	return 'TURN';
}

function inspectorHierarchy(event: TimelineEvent): string {
	const kind: Record<TimelineCategory, string> = {
		conversation: 'Turn',
		command: 'Command',
		tool: 'Tool',
		file: 'File',
		agent: 'Subagent',
		wait: 'Wait'
	};
	if (event.eventType === 'turn') return `Turn ${event.turn}`;
	const parent = event.turn > 0 ? `Turn ${event.turn}` : 'Session';
	return `${parent} › ${kind[event.category]}`;
}

function reconstructPayload(event: TimelineEvent): string | null {
	if (event.command && event.files?.length) {
		return JSON.stringify({ command: event.command, files: event.files }, null, 2);
	}
	if (event.command) return event.command;
	if (event.files?.length) return JSON.stringify({ files: event.files }, null, 2);
	return null;
}

function knownToolSchema(toolName?: string): { name: string; description: string } | null {
	if (!toolName) return null;
	const compact = toolName.replace(/^mcp__/, '').split(/[:/]/).pop()?.split('__').pop() ?? toolName;
	const key = compact.toLowerCase();
	const match = TOOL_SCHEMA.find((entry) => entry.test.test(key));
	return match ? { name: compact, description: match.description } : null;
}

function jsonRows(textValue: string): JsonRow[] | null {
	const parsed = tryParseJson(textValue);
	if (parsed === null || typeof parsed !== 'object') return null;
	const rows: JsonRow[] = [];
	flattenJson(parsed, 0, undefined, rows);
	return rows.length ? rows.slice(0, 200) : null;
}

function tryParseJson(textValue: string): unknown | null {
	const trimmed = textValue.trim();
	if (!trimmed || (trimmed[0] !== '{' && trimmed[0] !== '[')) return null;
	try {
		return JSON.parse(trimmed);
	} catch {
		return null;
	}
}

function flattenJson(value: unknown, depth: number, key: string | undefined, rows: JsonRow[]): void {
	if (rows.length >= 200 || depth > 8) return;
	if (value === null) {
		rows.push({ depth, key, value: 'null', kind: 'null' });
		return;
	}
	if (Array.isArray(value)) {
		if (value.length === 0) {
			rows.push({ depth, key, value: '[]', kind: 'empty' });
			return;
		}
		if (key) rows.push({ depth, key, value: `[${value.length}]`, kind: 'empty' });
		value.forEach((item, index) => flattenJson(item, depth + (key ? 1 : 0), String(index), rows));
		return;
	}
	if (typeof value === 'object') {
		const entries = Object.entries(value as Record<string, unknown>);
		if (entries.length === 0) {
			rows.push({ depth, key, value: '{}', kind: 'empty' });
			return;
		}
		if (key) rows.push({ depth, key, value: `{${entries.length}}`, kind: 'empty' });
		for (const [nextKey, nextValue] of entries) {
			flattenJson(nextValue, depth + (key ? 1 : 0), nextKey, rows);
		}
		return;
	}
	if (typeof value === 'number') {
		rows.push({ depth, key, value: String(value), kind: 'number' });
		return;
	}
	if (typeof value === 'boolean') {
		rows.push({ depth, key, value: String(value), kind: 'boolean' });
		return;
	}
	rows.push({ depth, key, value: String(value), kind: 'string' });
}
