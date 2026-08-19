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
				pending.result = message.content;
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
						toolName: pending.toolName,
						result: message.content,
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

export type InspectorTabId = 'summary' | 'payload' | 'result' | 'schema' | 'timing';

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
	resultText: string | null;
	resultTree: JsonRow[] | null;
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

export function inspectTimelineEvent(
	event: TimelineEvent,
	source?: SessionTimeline['source']
): TimelineInspectorModel {
	const kindLabel = inspectorKindLabel(event);
	const reconstructed = reconstructPayload(event);
	const explicitResult = event.result?.trim() || null;
	const detail = event.detail.trim();
	const isToolish =
		Boolean(event.toolName || event.command || event.files?.length) ||
		event.category === 'command' ||
		event.category === 'file';

	let payloadText: string | null = null;
	let resultText: string | null = null;
	let contentText: string | null = null;

	if (isToolish) {
		if (explicitResult) {
			payloadText = detail || reconstructed;
			resultText = explicitResult;
		} else if (event.endTimestamp && (event.status === 'success' || event.status === 'error')) {
			payloadText = reconstructed && reconstructed !== detail ? reconstructed : (tryParseJson(detail) ? detail : reconstructed);
			resultText = detail || null;
		} else {
			payloadText = detail || reconstructed;
		}
		if (payloadText && resultText && payloadText === resultText) payloadText = null;
	} else if (detail) {
		contentText = detail;
	}

	const payloadTree = payloadText ? jsonRows(payloadText) : null;
	const resultTree = resultText ? jsonRows(resultText) : null;
	const schema = knownToolSchema(event.toolName);
	const startMs = Date.parse(event.timestamp);
	const endMs = event.endTimestamp ? Date.parse(event.endTimestamp) : NaN;
	const durationMs = Number.isFinite(startMs) && Number.isFinite(endMs) && endMs >= startMs ? endMs - startMs : null;

	const tabs: InspectorTabId[] = ['summary'];
	if (payloadText) tabs.push('payload');
	if (resultText) tabs.push('result');
	if (schema) tabs.push('schema');
	tabs.push('timing');

	return {
		kindLabel,
		hierarchy: inspectorHierarchy(event),
		payloadText,
		payloadTree,
		resultText,
		resultTree,
		contentText,
		schema,
		startedLabel: formatInspectorClock(event.timestamp),
		durationMs,
		timingSource: source === 'conversationFallback' ? 'Partial conversation' : 'Session timestamps',
		tabs
	};
}

function inspectorKindLabel(event: TimelineEvent): string {
	if (event.category === 'command') return 'TOOL';
	if (event.category === 'file') return 'FILE';
	if (event.category === 'agent') return 'AGENT';
	if (event.category === 'attention') return event.status === 'error' ? 'ERROR' : 'ATTN';
	if (event.eventType === 'user_message' || event.actorLabel === 'You') return 'USER';
	return 'ASSISTANT';
}

function inspectorHierarchy(event: TimelineEvent): string {
	if (event.category === 'conversation') {
		return event.eventType === 'user_message' || event.actorLabel === 'You' ? 'User message' : 'Assistant message';
	}
	if (event.category === 'command') return 'Assistant message › Tool';
	if (event.category === 'file') return 'Assistant message › File';
	if (event.category === 'agent') return 'Assistant message › Agent';
	if (event.eventType === 'tool_error') return 'Tool › Error';
	return 'Attention';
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

function jsonRows(text: string): JsonRow[] | null {
	const parsed = tryParseJson(text);
	if (parsed === null || typeof parsed !== 'object') return null;
	const rows: JsonRow[] = [];
	flattenJson(parsed, 0, undefined, rows);
	return rows.length ? rows.slice(0, 200) : null;
}

function tryParseJson(text: string): unknown | null {
	const trimmed = text.trim();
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
