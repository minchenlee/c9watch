/**
 * Horizontal session timeline: its model, the mapping from the activity
 * contract (`SessionActivity`, `c9watch activity`, schema 1), and the pure
 * layout helpers of `SessionTimeline.svelte`.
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
 *   A turn end without a prompt before it is a segment of its `durationMs`
 *   ending at its time, or a point when it has none.
 * - `command`: a segment of `durationMs` from its time; an `execution` record
 *   is written when the command ended, so its segment ends at its time. A
 *   `scriptCallSite` is not a record of a run: a point, `neutral`, inferred.
 * - `fileEdit`: a point (the contract gives no duration).
 * - `subagent`: from its time to `endedAt`, or to its time + `durationMs`.
 * - `wait`: from its time to `endedAt` (both always given). An open wait
 *   (`summary.waitingSince`) is not shown: the card's status says it.
 * - Statuses: `ok` → `success`, `error` → `error`, `pending` → `running`
 *   while live, else `pending`; no status → `neutral` (shown as "Recorded").
 * - When a duration is missing, the event is a point: its clip starts at its
 *   time and is as wide as its label, which claims no duration; the
 *   inspector shows "—". An end before its start counts as missing.
 * - Events whose time does not parse, and kinds this build does not know,
 *   are left out. The output is sorted by start time, then by input order.
 */

import type {
	ActivityCommandEvent,
	ActivityEvent,
	ActivityFileEditEvent,
	ActivityStatus,
	ActivitySubagentEvent,
	ActivityTurnEndEvent,
	ActivityWaitEvent,
	SessionActivity
} from './types';
import { activityCostLabel, displayPath, formatActivityDuration } from './activity-utils';

/** Shown instead of a command whose text the records do not hold. */
export const COMMAND_NOT_RECORDED = '(command text not recorded)';

export type TimelineCategory = 'conversation' | 'command' | 'file' | 'agent' | 'wait';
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

export const TIMELINE_CATEGORIES: TimelineCategory[] = ['conversation', 'command', 'file', 'agent', 'wait'];

export const TIMELINE_TRACKS: Array<{ category: TimelineCategory; label: string; shortLabel: string }> = [
	{ category: 'conversation', label: 'Turns', shortLabel: 'Turns' },
	{ category: 'command', label: 'Commands', shortLabel: 'Cmds' },
	{ category: 'file', label: 'Files', shortLabel: 'Files' },
	{ category: 'agent', label: 'Agents', shortLabel: 'Agents' },
	{ category: 'wait', label: 'Waits', shortLabel: 'Waits' }
];

const SESSION_ACTOR = 'session';
const SESSION_ACTOR_LABEL = 'Agent';

export function timelineFromActivity(
	activity: SessionActivity | null | undefined,
	options: TimelineMappingOptions = {}
): SessionTimeline {
	const sessionKey = typeof activity?.sessionKey === 'string' ? activity.sessionKey : '';
	const input = Array.isArray(activity?.events) ? activity.events : [];
	const projectPath = activity?.projectPath ?? null;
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
			const endMs = Date.parse(end.timestamp);
			const valid = Number.isFinite(endMs) && endMs >= current.startMs;
			events.push({
				...base,
				endTimestamp: valid ? end.timestamp : undefined,
				durationMs: positive(end.durationMs),
				detail: turnEndText(end),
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
		const startMs = Date.parse(String(event.timestamp));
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
		const mapped = mapEvent(event, index, turn, projectPath, live);
		if (!mapped) return;
		events.push(mapped);
		if (open) {
			const end = mapped.endTimestamp ?? mapped.timestamp;
			const endMs = Date.parse(end);
			if (Number.isFinite(endMs) && endMs > open.lastMs) {
				open.lastMs = endMs;
				open.lastTimestamp = end;
			}
		}
	});
	closeOpen(null, true);

	const sorted = events
		.filter((event) => Number.isFinite(Date.parse(event.timestamp)))
		.sort((left, right) => Date.parse(left.timestamp) - Date.parse(right.timestamp) || left.sequence - right.sequence);
	return { sessionKey, events: sorted };
}

function mapEvent(
	event: ActivityEvent,
	index: number,
	turn: number,
	projectPath: string | null,
	live: boolean
): TimelineEvent | null {
	if (!Number.isFinite(Date.parse(String(event.timestamp)))) return null;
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
			return { ...base, ...commandFields(event, live) };
		case 'fileEdit':
			return { ...base, ...fileFields(event, projectPath, live) };
		case 'subagent':
			return { ...base, ...subagentFields(event, live, index) };
		case 'wait':
			return { ...base, ...waitFields(event) };
		default:
			return null;
	}
}

function commandFields(event: ActivityCommandEvent, live: boolean) {
	const duration = positive(event.durationMs);
	const command = text(event.command)?.trim() ? (event.command as string) : undefined;
	const shown = command ? (event.truncated === true ? `${command}…` : command) : undefined;
	let timestamp = event.timestamp;
	let endTimestamp: string | undefined;
	if (event.recordedAs === 'execution') {
		// Written when the command ended.
		if (duration !== undefined) {
			timestamp = shiftIso(event.timestamp, -duration);
			endTimestamp = event.timestamp;
		}
	} else if (duration !== undefined) {
		endTimestamp = shiftIso(event.timestamp, duration);
	}
	const callSite = event.recordedAs === 'scriptCallSite';
	return {
		timestamp,
		endTimestamp,
		durationMs: duration,
		category: 'command' as const,
		eventType: 'command',
		title: shown ?? COMMAND_NOT_RECORDED,
		detail: '',
		status: callSite ? ('neutral' as const) : mapStatus(event.status, live),
		toolName: text(event.tool) ?? undefined,
		command: shown,
		inferred: callSite
	};
}

function fileFields(event: ActivityFileEditEvent, projectPath: string | null, live: boolean) {
	const path = text(event.path) ?? '';
	const from = text(event.fromPath);
	return {
		timestamp: event.timestamp,
		category: 'file' as const,
		eventType: 'fileEdit',
		title: displayPath(path, projectPath) || path,
		detail: '',
		status: mapStatus(event.status, live),
		toolName: text(event.tool) ?? undefined,
		files: from ? [from, path] : path ? [path] : undefined,
		// Paths come from the tool call's arguments.
		inferred: true
	};
}

function subagentFields(event: ActivitySubagentEvent, live: boolean, index: number) {
	const duration = positive(event.durationMs);
	const endedMs = Date.parse(String(event.endedAt));
	const startMs = Date.parse(event.timestamp);
	let endTimestamp: string | undefined;
	if (Number.isFinite(endedMs) && endedMs >= startMs) endTimestamp = event.endedAt;
	else if (duration !== undefined) endTimestamp = shiftIso(event.timestamp, duration);
	const agentType = text(event.agentType);
	const description = text(event.description);
	const facts = [
		description && agentType ? agentType : '',
		formatActivityDuration(duration),
		event.status === 'error' ? 'failed' : event.status === 'pending' ? 'running' : ''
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
		status: mapStatus(event.status, live)
	};
}

function waitFields(event: ActivityWaitEvent) {
	const endedMs = Date.parse(String(event.endedAt));
	const startMs = Date.parse(event.timestamp);
	const label = event.reason === 'question' ? 'Waited on a question' : 'Waited for you';
	return {
		timestamp: event.timestamp,
		endTimestamp: Number.isFinite(endedMs) && endedMs >= startMs ? event.endedAt : undefined,
		durationMs: positive(event.durationMs),
		category: 'wait' as const,
		eventType: 'wait',
		title: label,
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
	const endMs = Date.parse(String(event.timestamp));
	if (!Number.isFinite(endMs)) return null;
	const duration = positive(event.durationMs);
	return {
		id: `activity-${index}`,
		sequence: index,
		timestamp: duration !== undefined ? shiftIso(event.timestamp, -duration) : event.timestamp,
		endTimestamp: duration !== undefined ? event.timestamp : undefined,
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

function mapStatus(status: ActivityStatus | undefined, live: boolean): TimelineStatus {
	if (status === 'ok') return 'success';
	if (status === 'error') return 'error';
	if (status === 'pending') return live ? 'running' : 'pending';
	return 'neutral';
}

function positive(value: unknown): number | undefined {
	return typeof value === 'number' && Number.isFinite(value) && value > 0 ? value : undefined;
}

function text(value: unknown): string | null {
	return typeof value === 'string' && value.length > 0 ? value : null;
}

function shiftIso(timestamp: string, deltaMs: number): string {
	const ms = Date.parse(timestamp);
	return Number.isFinite(ms) ? new Date(ms + deltaMs).toISOString() : timestamp;
}

// ── Scale and layout (from the reference, unchanged unless noted) ──────────

export interface TimelineScalePoint {
	timestampMs: number;
	effectiveMs: number;
}

export interface TimelineGap {
	startMs: number;
	endMs: number;
	effectiveStartMs: number;
	effectiveEndMs: number;
	label: string;
}

export interface TimelineTick {
	x: number;
	timestampMs: number;
}

export interface TimelineScale {
	width: number;
	startMs: number;
	endMs: number;
	effectiveDurationMs: number;
	points: TimelineScalePoint[];
	gaps: TimelineGap[];
	ticks: TimelineTick[];
}

export interface PositionedTimelineEvent extends TimelineEvent {
	x: number;
	width: number;
	lane: number;
}

export interface TimelineTrackLayout {
	category: TimelineCategory;
	label: string;
	shortLabel: string;
	height: number;
	laneCount: number;
	events: PositionedTimelineEvent[];
}

const IDLE_GAP_THRESHOLD_MS = 2 * 60 * 1000;
const COMPRESSED_IDLE_GAP_MS = 30 * 1000;
const MIN_EVENT_GAP_MS = 120;
export const TIMELINE_TRACK_PADDING = 12;
export const TIMELINE_CLIP_HEIGHT = 28;
const LANE_GAP_PX = 8;

/** Canvas width before zoom, as in the reference. */
export function timelineBaseWidth(eventCount: number): number {
	return Math.min(2600, Math.max(820, eventCount * 62 + 360));
}

export function buildTimelineScale(events: TimelineEvent[], requestedWidth?: number, nowMs = Date.now()): TimelineScale {
	const timestamps = events
		.flatMap((event) => [Date.parse(event.timestamp), event.endTimestamp ? Date.parse(event.endTimestamp) : NaN])
		.filter(Number.isFinite)
		.sort((left, right) => left - right);
	const unique = timestamps.filter((value, index) => index === 0 || value !== timestamps[index - 1]);
	if (unique.length === 0) unique.push(nowMs, nowMs + 1000);
	if (unique.length === 1) unique.push(unique[0] + 1000);

	const width = requestedWidth ?? timelineBaseWidth(events.length);
	const spans = recordedSpans(events);
	const points: TimelineScalePoint[] = [{ timestampMs: unique[0], effectiveMs: 0 }];
	const gaps: TimelineGap[] = [];
	let effectiveMs = 0;
	for (let index = 1; index < unique.length; index += 1) {
		const startMs = unique[index - 1];
		const endMs = unique[index];
		const actualGap = Math.max(MIN_EVENT_GAP_MS, endMs - startMs);
		const compressedGap = actualGap > IDLE_GAP_THRESHOLD_MS ? COMPRESSED_IDLE_GAP_MS : actualGap;
		if (actualGap > IDLE_GAP_THRESHOLD_MS && !spans.some(([from, to]) => from <= startMs && to >= endMs)) {
			gaps.push({
				startMs,
				endMs,
				effectiveStartMs: effectiveMs,
				effectiveEndMs: effectiveMs + compressedGap,
				label: `+${formatCompactDuration(actualGap)} idle`
			});
		}
		effectiveMs += compressedGap;
		points.push({ timestampMs: endMs, effectiveMs });
	}
	const effectiveDurationMs = Math.max(1, effectiveMs);
	const startMs = unique[0];
	const endMs = unique[unique.length - 1];
	const scale: TimelineScale = {
		width,
		startMs,
		endMs,
		effectiveDurationMs,
		points,
		gaps,
		ticks: []
	};
	const tickCount = Math.max(4, Math.min(8, Math.floor(width / 180)));
	scale.ticks = Array.from({ length: tickCount }, (_, index) => {
		const ratio = tickCount === 1 ? 0 : index / (tickCount - 1);
		return { x: ratio * width, timestampMs: timestampAtX(ratio * width, scale) };
	});
	return scale;
}

/**
 * Changed from the reference: a long stretch inside a recorded span (a turn,
 * a wait, a subagent) is still compressed, but it is not labelled "idle",
 * since something was going on.
 */
function recordedSpans(events: TimelineEvent[]): Array<[number, number]> {
	const spans: Array<[number, number]> = [];
	for (const event of events) {
		if (!event.endTimestamp) continue;
		const from = Date.parse(event.timestamp);
		const to = Date.parse(event.endTimestamp);
		if (Number.isFinite(from) && Number.isFinite(to) && to > from) spans.push([from, to]);
	}
	return spans;
}

export function xForTimestamp(timestamp: string | number, scale: TimelineScale): number {
	const timestampMs = typeof timestamp === 'number' ? timestamp : Date.parse(timestamp);
	if (!Number.isFinite(timestampMs)) return 0;
	const effective = effectiveAtTimestamp(timestampMs, scale);
	return (effective / scale.effectiveDurationMs) * scale.width;
}

export function timestampAtX(x: number, scale: TimelineScale): number {
	const target = Math.max(0, Math.min(scale.width, x)) / scale.width * scale.effectiveDurationMs;
	for (let index = 1; index < scale.points.length; index += 1) {
		const left = scale.points[index - 1];
		const right = scale.points[index];
		if (target <= right.effectiveMs) {
			const span = Math.max(1, right.effectiveMs - left.effectiveMs);
			const ratio = (target - left.effectiveMs) / span;
			return left.timestampMs + ratio * (right.timestampMs - left.timestampMs);
		}
	}
	return scale.endMs;
}

export function layoutTimelineTracks(
	events: TimelineEvent[],
	scale: TimelineScale,
	categories: TimelineCategory[],
	zoom = 1
): TimelineTrackLayout[] {
	const charPx = 6.2 * (0.85 + zoom * 0.28);
	const maxLabel = Math.min(scale.width, 88 + zoom * 56);
	const minLabel = 36 + zoom * 8;
	return TIMELINE_TRACKS.filter((track) => categories.includes(track.category)).flatMap((track) => {
		const lanes: number[] = [];
		const positioned = events
			.filter((event) => event.category === track.category)
			.sort((left, right) => Date.parse(left.timestamp) - Date.parse(right.timestamp))
			.map((event): PositionedTimelineEvent => {
				const start = xForTimestamp(event.timestamp, scale);
				const durationWidth = event.endTimestamp
					? Math.max(0, xForTimestamp(event.endTimestamp, scale) - start)
					: 0;
				const labelWidth = Math.min(maxLabel, Math.max(minLabel, event.title.length * charPx + 22));
				const width = Math.min(scale.width, Math.max(durationWidth, labelWidth));
				// Changed from the reference, which cut the clip at the canvas end
				// (a last point event got no width): a clip that would run past the
				// end is moved left to fit.
				const x = Math.max(0, Math.min(start, scale.width - width));
				let lane = lanes.findIndex((end) => x > end + LANE_GAP_PX);
				if (lane === -1) {
					lane = lanes.length;
					lanes.push(0);
				}
				lanes[lane] = x + width;
				return { ...event, x, width, lane };
			});
		if (positioned.length === 0) return [];
		const laneCount = Math.max(1, lanes.length);
		return [{
			...track,
			laneCount,
			height: TIMELINE_TRACK_PADDING * 2 + laneCount * TIMELINE_CLIP_HEIGHT,
			events: positioned
		}];
	});
}

export function formatTimelineTime(timestamp: string | number, includeSeconds = true): string {
	const date = new Date(timestamp);
	if (Number.isNaN(date.getTime())) return '—';
	return date.toLocaleTimeString([], {
		hour: '2-digit',
		minute: '2-digit',
		second: includeSeconds ? '2-digit' : undefined
	});
}

function effectiveAtTimestamp(timestampMs: number, scale: TimelineScale): number {
	if (timestampMs <= scale.startMs) return 0;
	for (let index = 1; index < scale.points.length; index += 1) {
		const left = scale.points[index - 1];
		const right = scale.points[index];
		if (timestampMs <= right.timestampMs) {
			const actualSpan = Math.max(1, right.timestampMs - left.timestampMs);
			const ratio = (timestampMs - left.timestampMs) / actualSpan;
			return left.effectiveMs + ratio * (right.effectiveMs - left.effectiveMs);
		}
	}
	return scale.effectiveDurationMs;
}

function formatCompactDuration(durationMs: number): string {
	const minutes = Math.round(durationMs / 60_000);
	if (minutes < 60) return `${minutes}m`;
	const hours = Math.floor(minutes / 60);
	const remainder = minutes % 60;
	return remainder ? `${hours}h ${remainder}m` : `${hours}h`;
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

const TOOL_SCHEMA: Array<{ test: RegExp; description: string }> = [
	{ test: /^(bash|shell|exec|exec_command)$/, description: 'Execute a shell command and return stdout/stderr. Each call starts a fresh shell.' },
	{ test: /^read$/, description: 'Read a file from the workspace and return its contents.' },
	{ test: /^write$/, description: 'Write file contents. The path comes from recorded tool arguments.' },
	{ test: /^(edit|str_replace|strreplace|apply_patch)$/, description: 'Apply a patch to an existing file.' },
	{ test: /^glob$/, description: 'Find files matching a glob pattern.' },
	{ test: /^grep$/, description: 'Search file contents for a pattern.' }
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
