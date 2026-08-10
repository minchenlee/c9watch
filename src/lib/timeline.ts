import type {
	Conversation,
	TimelineCategory,
	TimelineEvent,
	SessionTimeline
} from './types';

export const TIMELINE_CATEGORIES: TimelineCategory[] = [
	'conversation',
	'command',
	'file',
	'agent',
	'attention'
];

export const TIMELINE_TRACKS: Array<{ category: TimelineCategory; label: string; shortLabel: string }> = [
	{ category: 'conversation', label: 'Conversation', shortLabel: 'Messages' },
	{ category: 'command', label: 'Commands & tools', shortLabel: 'Tools' },
	{ category: 'file', label: 'Files', shortLabel: 'Files' },
	{ category: 'agent', label: 'Agents', shortLabel: 'Agents' },
	{ category: 'attention', label: 'Attention', shortLabel: 'Errors' }
];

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
const TRACK_PADDING = 10;
const CLIP_HEIGHT = 26;
const EMPTY_TRACK_HEIGHT = 36;

export function timelineFromConversation(sessionId: string, conversation: Conversation): SessionTimeline {
	const events: TimelineEvent[] = [];
	const unresolved: TimelineEvent[] = [];

	conversation.messages.forEach((message, index) => {
		if (!message.content.trim()) return;
		if (message.messageType === 'User' || message.messageType === 'Assistant') {
			events.push({
				id: `fallback-message-${index}`,
				sequence: events.length,
				timestamp: message.timestamp,
				category: 'conversation',
				eventType: message.messageType === 'User' ? 'user_message' : 'assistant_message',
				title: firstLine(message.content),
				detail: message.content,
				actorId: sessionId,
				actorLabel: message.messageType === 'User' ? 'You' : 'Agent',
				status: 'neutral',
				conversationIndex: index,
				inferred: false
			});
			return;
		}

		if (message.messageType === 'ToolUse') {
			const parsed = parseFallbackTool(message.content);
			const event: TimelineEvent = {
				id: `fallback-tool-${index}`,
				sequence: events.length,
				timestamp: message.timestamp,
				category: parsed.category,
				eventType: `tool_call:${parsed.toolName.toLowerCase()}`,
				title: parsed.title,
				detail: message.content,
				actorId: sessionId,
				actorLabel: 'Agent',
				status: 'running',
				toolName: parsed.toolName,
				command: parsed.command,
				files: parsed.files,
				conversationIndex: index,
				inferred: true
			};
			events.push(event);
			unresolved.push(event);
			return;
		}

		if (message.messageType === 'ToolResult') {
			const pending = unresolved.shift();
			if (pending) {
				pending.endTimestamp = message.timestamp;
				pending.status = /error|failed|denied/i.test(message.content) ? 'error' : 'success';
				pending.detail = message.content;
				if (pending.status === 'error') {
					events.push({
						id: `fallback-error-${index}`,
						sequence: events.length,
						timestamp: message.timestamp,
						category: 'attention',
						eventType: 'tool_error',
						title: `${pending.toolName ?? 'Tool'} failed`,
						detail: message.content,
						actorId: sessionId,
						actorLabel: 'Agent',
						status: 'error',
						conversationIndex: index,
						inferred: true
					});
				}
			}
		}
	});

	return { sessionId, source: 'conversationFallback', events };
}

export function buildTimelineScale(events: TimelineEvent[], requestedWidth?: number): TimelineScale {
	const timestamps = events
		.flatMap((event) => [Date.parse(event.timestamp), event.endTimestamp ? Date.parse(event.endTimestamp) : NaN])
		.filter(Number.isFinite)
		.sort((left, right) => left - right);
	const unique = timestamps.filter((value, index) => index === 0 || value !== timestamps[index - 1]);
	const fallbackNow = Date.now();
	if (unique.length === 0) unique.push(fallbackNow, fallbackNow + 1000);
	if (unique.length === 1) unique.push(unique[0] + 1000);

	const width = requestedWidth ?? Math.min(2600, Math.max(820, events.length * 62 + 360));
	const points: TimelineScalePoint[] = [{ timestampMs: unique[0], effectiveMs: 0 }];
	const gaps: TimelineGap[] = [];
	let effectiveMs = 0;
	for (let index = 1; index < unique.length; index += 1) {
		const startMs = unique[index - 1];
		const endMs = unique[index];
		const actualGap = Math.max(MIN_EVENT_GAP_MS, endMs - startMs);
		const compressedGap = actualGap > IDLE_GAP_THRESHOLD_MS ? COMPRESSED_IDLE_GAP_MS : actualGap;
		if (actualGap > IDLE_GAP_THRESHOLD_MS) {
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
	categories: TimelineCategory[]
): TimelineTrackLayout[] {
	return TIMELINE_TRACKS.filter((track) => categories.includes(track.category)).map((track) => {
		const lanes: number[] = [];
		const positioned = events
			.filter((event) => event.category === track.category)
			.sort((left, right) => Date.parse(left.timestamp) - Date.parse(right.timestamp))
			.map((event): PositionedTimelineEvent => {
				const x = xForTimestamp(event.timestamp, scale);
				const durationWidth = event.endTimestamp
					? Math.max(0, xForTimestamp(event.endTimestamp, scale) - x)
					: 0;
				const labelWidth = Math.min(168, Math.max(30, event.title.length * 6.2 + 18));
				const width = Math.min(scale.width - x, Math.max(durationWidth, labelWidth));
				let lane = lanes.findIndex((end) => x > end + 6);
				if (lane === -1) {
					lane = lanes.length;
					lanes.push(0);
				}
				lanes[lane] = x + width;
				return { ...event, x, width, lane };
			});
		const laneCount = Math.max(1, lanes.length);
		return {
			...track,
			laneCount,
			height: positioned.length === 0 ? EMPTY_TRACK_HEIGHT : TRACK_PADDING * 2 + laneCount * CLIP_HEIGHT,
			events: positioned
		};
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

function parseFallbackTool(content: string): {
	toolName: string;
	category: TimelineCategory;
	title: string;
	command?: string;
	files?: string[];
} {
	const bracketed = content.match(/^\[([^\]]+)\]\s+[^-]+-\s*([\s\S]*)$/);
	const colon = content.match(/^([\w.:-]+):\s*([\s\S]*)$/);
	const toolName = bracketed?.[1] ?? colon?.[1] ?? content.split(/\s+/)[0] ?? 'Tool';
	const payload = bracketed?.[2] ?? colon?.[2] ?? content;
	const lower = toolName.toLowerCase();
	const category: TimelineCategory = /read|write|edit|patch|file/.test(lower)
		? 'file'
		: /agent|task|spawn|wait/.test(lower)
			? 'agent'
			: 'command';
	const command = /bash|shell|exec|command/.test(lower) ? payload.trim() : undefined;
	const path = category === 'file'
		? payload.match(/(?:file_path["']?\s*[:=]\s*["']?|^)([/~.\w-]+(?:\/[\w.@-]+)+)/)?.[1]
			?? payload.match(/([\w.@-]+(?:\/[\w.@-]+)+)/)?.[1]
		: undefined;
	return {
		toolName,
		category,
		title: firstLine(command ?? path ?? `${toolName} ${payload}`),
		command,
		files: path ? [path] : undefined
	};
}

function firstLine(text: string): string {
	const line = text.split('\n').find((part) => part.trim())?.trim() ?? text.trim();
	return line.length > 72 ? `${line.slice(0, 71)}…` : line;
}

function formatCompactDuration(durationMs: number): string {
	const minutes = Math.round(durationMs / 60_000);
	if (minutes < 60) return `${minutes}m`;
	const hours = Math.floor(minutes / 60);
	const remainder = minutes % 60;
	return remainder ? `${hours}h ${remainder}m` : `${hours}h`;
}
