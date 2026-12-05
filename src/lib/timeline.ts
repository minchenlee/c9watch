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

export const TIMELINE_CATEGORIES: TimelineCategory[] = ['conversation', 'command', 'tool', 'file', 'agent', 'wait'];

export const TIMELINE_TRACKS: Array<{ category: TimelineCategory; label: string; shortLabel: string }> = [
	{ category: 'conversation', label: 'Turns', shortLabel: 'Turns' },
	{ category: 'command', label: 'Commands', shortLabel: 'Cmds' },
	{ category: 'tool', label: 'Tools', shortLabel: 'Tools' },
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
	/** Sorted by `x`. */
	events: PositionedTimelineEvent[];
	/** `ends[i]`: the largest `x + width` of `events[0..i]`, for `visibleClips`. */
	ends: number[];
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

/**
 * Changed from the reference, which compressed every stretch over two
 * minutes to 30 s: a stretch is compressed (and marked `+{d} idle`) only when
 * no recorded span covers it. A recorded span is an event with a known start
 * and end (a closed turn, a command or subagent with a duration, a wait); an
 * open turn's end is only its last event, so it does not count. Inside a
 * span the time is drawn to scale, so a long command is never drawn shorter
 * than a short one.
 */
export function buildTimelineScale(events: TimelineEvent[], requestedWidth?: number, nowMs = Date.now()): TimelineScale {
	const timestamps: number[] = [];
	const spans: Array<[number, number]> = [];
	for (const event of events) {
		const from = timeOf(event.timestamp);
		if (from === null) continue;
		timestamps.push(from);
		const to = event.endTimestamp ? timeOf(event.endTimestamp) : null;
		if (to === null) continue;
		timestamps.push(to);
		// A wait is idle time even though it is recorded: it is compressed
		// like a stretch with no event.
		if (!event.open && event.category !== 'wait' && to > from) spans.push([from, to]);
	}
	timestamps.sort((left, right) => left - right);
	spans.sort((left, right) => left[0] - right[0]);
	const unique = timestamps.filter((value, index) => index === 0 || value !== timestamps[index - 1]);
	const safeNow = Number.isFinite(nowMs) ? nowMs : 0;
	if (unique.length === 0) unique.push(safeNow, safeNow + 1000);
	if (unique.length === 1) unique.push(unique[0] + 1000);

	const width = Number.isFinite(requestedWidth) && (requestedWidth as number) > 0
		? (requestedWidth as number)
		: timelineBaseWidth(events.length);
	const points: TimelineScalePoint[] = [{ timestampMs: unique[0], effectiveMs: 0 }];
	const gaps: TimelineGap[] = [];
	let effectiveMs = 0;
	// Sweep: `coveredTo` is the furthest end of the spans that start at or
	// before the current stretch. Span ends are among the points, so a
	// stretch is either inside a span or outside all of them.
	let spanIndex = 0;
	let coveredTo = -Infinity;
	for (let index = 1; index < unique.length; index += 1) {
		const startMs = unique[index - 1];
		const endMs = unique[index];
		while (spanIndex < spans.length && spans[spanIndex][0] <= startMs) {
			coveredTo = Math.max(coveredTo, spans[spanIndex][1]);
			spanIndex += 1;
		}
		const actualGap = Math.max(MIN_EVENT_GAP_MS, endMs - startMs);
		const compress = actualGap > IDLE_GAP_THRESHOLD_MS && coveredTo < endMs;
		const drawnGap = compress ? COMPRESSED_IDLE_GAP_MS : actualGap;
		if (compress) {
			gaps.push({
				startMs,
				endMs,
				effectiveStartMs: effectiveMs,
				effectiveEndMs: effectiveMs + drawnGap,
				label: `+${formatCompactDuration(actualGap)} idle`
			});
		}
		effectiveMs += drawnGap;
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

export function xForTimestamp(timestamp: string | number, scale: TimelineScale): number {
	const timestampMs = typeof timestamp === 'number' ? timestamp : Date.parse(timestamp);
	if (!Number.isFinite(timestampMs)) return 0;
	const effective = effectiveAtTimestamp(timestampMs, scale);
	return (effective / scale.effectiveDurationMs) * scale.width;
}

/** Binary search over the scale's points (`effectiveMs` rises with the index). */
export function timestampAtX(x: number, scale: TimelineScale): number {
	const target = Math.max(0, Math.min(scale.width, x)) / scale.width * scale.effectiveDurationMs;
	const points = scale.points;
	if (points.length < 2 || !(target <= points[points.length - 1].effectiveMs)) return scale.endMs;
	let low = 1;
	let high = points.length - 1;
	while (low < high) {
		const middle = (low + high) >> 1;
		if (target <= points[middle].effectiveMs) high = middle;
		else low = middle + 1;
	}
	const left = points[low - 1];
	const right = points[low];
	const span = Math.max(1, right.effectiveMs - left.effectiveMs);
	const ratio = (target - left.effectiveMs) / span;
	return left.timestampMs + ratio * (right.timestampMs - left.timestampMs);
}

/**
 * Lanes: first fit, lowest free lane first, as in the reference, in
 * O(n log n): clips come in order of `x`, so a lane that is free for one clip
 * stays free for the next; busy lanes wait in a heap by their end, freed
 * lanes in a heap by their number.
 *
 * Changed from the reference, which cut a clip at the canvas end (a last
 * point event got no width): a clip always starts at its time and may run
 * past the scale's width; `timelineContentWidth` adds the room.
 */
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
		const placed = events
			.filter((event) => event.category === track.category)
			.map((event) => {
				const start = xForTimestamp(event.timestamp, scale);
				const end = event.endTimestamp ? xForTimestamp(event.endTimestamp, scale) : start;
				return { event, start, durationWidth: Math.max(0, end - start) };
			})
			.sort((left, right) => left.start - right.start);
		if (placed.length === 0) return [];
		const busy = new MinHeap<[number, number]>((left, right) => left[0] - right[0] || left[1] - right[1]);
		const free = new MinHeap<number>((left, right) => left - right);
		let laneCount = 0;
		const ends: number[] = [];
		let furthest = 0;
		const positioned = placed.map(({ event, start, durationWidth }): PositionedTimelineEvent => {
			const labelWidth = Math.min(maxLabel, Math.max(minLabel, event.title.length * charPx + 22));
			const width = Math.max(durationWidth, labelWidth);
			const x = Math.max(0, start);
			while (busy.size > 0 && x > busy.peek()[0] + LANE_GAP_PX) free.push(busy.pop()[1]);
			const lane = free.size > 0 ? free.pop() : laneCount++;
			busy.push([x + width, lane]);
			furthest = Math.max(furthest, x + width);
			ends.push(furthest);
			return { ...event, x, width, lane };
		});
		laneCount = Math.max(1, laneCount);
		return [{
			...track,
			laneCount,
			height: TIMELINE_TRACK_PADDING * 2 + laneCount * TIMELINE_CLIP_HEIGHT,
			events: positioned,
			ends
		}];
	});
}

/** Canvas width: the scale's, plus room on the right for the last labels. */
export function timelineContentWidth(tracks: TimelineTrackLayout[], scale: TimelineScale): number {
	let width = scale.width;
	for (const track of tracks) {
		const end = track.ends[track.ends.length - 1];
		if (end !== undefined && end > width) width = end;
	}
	return Math.ceil(width);
}

/**
 * The clips of a track that reach into `[left, right]` (canvas pixels), in
 * order of `x`. Binary search on both sides: `ends` never falls, `x` never
 * falls.
 */
export function visibleClips(track: TimelineTrackLayout, left: number, right: number): PositionedTimelineEvent[] {
	const { events, ends } = track;
	let low = 0;
	let high = events.length;
	while (low < high) {
		const middle = (low + high) >> 1;
		if (ends[middle] < left) low = middle + 1;
		else high = middle;
	}
	const first = low;
	high = events.length;
	while (low < high) {
		const middle = (low + high) >> 1;
		if (events[middle].x <= right) low = middle + 1;
		else high = middle;
	}
	const shown: PositionedTimelineEvent[] = [];
	for (let index = first; index < low; index += 1) {
		const event = events[index];
		if (event.x + event.width >= left) shown.push(event);
	}
	return shown;
}

/**
 * Index of the last value `<= x` in `positions` (non-decreasing), or -1.
 * Used for the event under the playhead, over the events' precomputed `x`.
 */
export function lastIndexAtOrBefore(positions: ArrayLike<number>, x: number): number {
	let low = 0;
	let high = positions.length;
	while (low < high) {
		const middle = (low + high) >> 1;
		if (positions[middle] <= x) low = middle + 1;
		else high = middle;
	}
	return low - 1;
}

class MinHeap<T> {
	#items: T[] = [];
	private readonly compare: (left: T, right: T) => number;
	constructor(compare: (left: T, right: T) => number) {
		this.compare = compare;
	}
	get size(): number {
		return this.#items.length;
	}
	peek(): T {
		return this.#items[0];
	}
	push(item: T): void {
		const items = this.#items;
		items.push(item);
		let index = items.length - 1;
		while (index > 0) {
			const parent = (index - 1) >> 1;
			if (this.compare(items[index], items[parent]) >= 0) break;
			[items[index], items[parent]] = [items[parent], items[index]];
			index = parent;
		}
	}
	pop(): T {
		const items = this.#items;
		const top = items[0];
		const last = items.pop() as T;
		if (items.length > 0) {
			items[0] = last;
			let index = 0;
			for (;;) {
				const left = index * 2 + 1;
				const right = left + 1;
				let smallest = index;
				if (left < items.length && this.compare(items[left], items[smallest]) < 0) smallest = left;
				if (right < items.length && this.compare(items[right], items[smallest]) < 0) smallest = right;
				if (smallest === index) break;
				[items[index], items[smallest]] = [items[smallest], items[index]];
				index = smallest;
			}
		}
		return top;
	}
}

const DAY_MS = 24 * 60 * 60 * 1000;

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

/** `Jan 3`, en-US, as the cost view writes dates (not upper-cased here). */
function formatTimelineDate(ms: number): string {
	return new Date(ms).toLocaleDateString('en-US', { month: 'short', day: 'numeric' });
}

/**
 * Labels of the ruler's ticks. When the session runs over more than one
 * calendar day, the first tick and each tick on a new day carry the date
 * (`Jan 3 08:00 AM`); otherwise only the time.
 */
export function timelineTickLabels(scale: TimelineScale): string[] {
	const dayOf = (ms: number) => {
		const date = new Date(ms);
		return Number.isNaN(date.getTime()) ? null : `${date.getFullYear()}-${date.getMonth()}-${date.getDate()}`;
	};
	const multiDay = scale.endMs - scale.startMs >= DAY_MS || dayOf(scale.startMs) !== dayOf(scale.endMs);
	let previousDay: string | null = null;
	return scale.ticks.map((tick) => {
		const time = formatTimelineTime(tick.timestampMs, false);
		const day = dayOf(tick.timestampMs);
		const showDate = multiDay && day !== null && day !== previousDay;
		previousDay = day;
		return showDate ? `${formatTimelineDate(tick.timestampMs)} ${time}` : time;
	});
}

function effectiveAtTimestamp(timestampMs: number, scale: TimelineScale): number {
	if (timestampMs <= scale.startMs) return 0;
	const points = scale.points;
	if (points.length < 2 || timestampMs > points[points.length - 1].timestampMs) return scale.effectiveDurationMs;
	let low = 1;
	let high = points.length - 1;
	while (low < high) {
		const middle = (low + high) >> 1;
		if (timestampMs <= points[middle].timestampMs) high = middle;
		else low = middle + 1;
	}
	const left = points[low - 1];
	const right = points[low];
	const actualSpan = Math.max(1, right.timestampMs - left.timestampMs);
	const ratio = (timestampMs - left.timestampMs) / actualSpan;
	return left.effectiveMs + ratio * (right.effectiveMs - left.effectiveMs);
}

function formatCompactDuration(durationMs: number): string {
	const minutes = Math.round(durationMs / 60_000);
	if (minutes < 60) return `${minutes}m`;
	const hours = Math.floor(minutes / 60);
	const remainder = minutes % 60;
	return remainder ? `${hours}h ${remainder}m` : `${hours}h`;
}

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
