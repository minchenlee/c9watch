/**
 * Pure helpers for the activity timeline panel: which sessions have one,
 * grouping by turn, the text of each row, and the summary line.
 *
 * The backend contract (`c9watch activity`, schema 1) may gain new event
 * kinds. Every function here accepts an event of an unknown kind and never
 * throws on one.
 */

import type { ActivityCost, ActivityEvent, ActivitySummary, SessionProvider } from './types';
import { formatCost, formatTokens } from './cost-utils';
import { formatDurationMs } from './time-utils';

/** Providers the backend can extract an activity timeline for. */
export const ACTIVITY_PROVIDERS: readonly SessionProvider[] = ['claudeCode', 'codex'];

export function supportsActivity(provider: SessionProvider | null | undefined): boolean {
	return provider != null && ACTIVITY_PROVIDERS.includes(provider);
}

/** An event as the panel reads it: the known kinds, or anything newer. */
export type TimelineEvent = ActivityEvent | UnknownActivityEvent;

/** An event whose `kind` this build does not know. */
export interface UnknownActivityEvent {
	seq: number;
	timestamp: string;
	kind: string;
	[field: string]: unknown;
}

/** The events from one prompt up to the next. */
export interface ActivityTurn {
	/** 1 for the first prompt; 0 for events recorded before any prompt. */
	number: number;
	/** Time of the prompt; for turn 0, of its first event. */
	startedAt: string | null;
	/** Everything after the prompt, in order. The prompt itself is not here. */
	events: TimelineEvent[];
}

/** Splits the timeline at each `prompt` event. Keeps the given order. */
export function groupByTurn(events: readonly TimelineEvent[] | null | undefined): ActivityTurn[] {
	const turns: ActivityTurn[] = [];
	let current: ActivityTurn | null = null;
	let prompts = 0;
	for (const event of events ?? []) {
		if (!event || typeof event !== 'object') continue;
		if (event.kind === 'prompt') {
			prompts += 1;
			current = { number: prompts, startedAt: text(event.timestamp), events: [] };
			turns.push(current);
			continue;
		}
		if (!current) {
			current = { number: 0, startedAt: text(event.timestamp), events: [] };
			turns.push(current);
		}
		current.events.push(event);
	}
	return turns;
}

/** One line of the panel's list: a turn heading or an event. */
export type TimelineRow =
	| { type: 'turn'; key: string; number: number; startedAt: string | null }
	| { type: 'event'; key: string; event: TimelineEvent };

/** The turns as one flat list, a heading before each turn's events. */
export function timelineRows(events: readonly TimelineEvent[] | null | undefined): TimelineRow[] {
	const rows: TimelineRow[] = [];
	for (const turn of groupByTurn(events)) {
		// Events before any prompt get no heading: there is no turn to name.
		if (turn.number > 0) {
			rows.push({ type: 'turn', key: `turn-${turn.number}`, number: turn.number, startedAt: turn.startedAt });
		}
		turn.events.forEach((event, index) => {
			rows.push({ type: 'event', key: `event-${turn.number}-${index}-${String(event.seq)}`, event });
		});
	}
	return rows;
}

/** The last `limit` rows, and how many earlier rows were left out. */
export function latestRows<T>(rows: readonly T[], limit: number): { hidden: number; rows: T[] } {
	const keep = Math.max(0, Math.floor(limit));
	const hidden = Math.max(0, rows.length - keep);
	return { hidden, rows: rows.slice(hidden) };
}

/** `1h 5m` from an hour up; below that the app's usual duration text. */
export function formatActivityDuration(ms: number | null | undefined): string {
	if (typeof ms !== 'number' || !isFinite(ms) || ms < 0) return '';
	if (ms < 3_600_000) return formatDurationMs(Math.round(ms));
	const minutes = Math.floor(ms / 60_000);
	return `${Math.floor(minutes / 60)}h ${minutes % 60}m`;
}

/** Local `HH:MM` (24 h) of a recorded timestamp; empty when it does not parse. */
export function formatActivityClock(timestamp: string | null | undefined): string {
	if (typeof timestamp !== 'string') return '';
	const date = new Date(timestamp);
	if (isNaN(date.getTime())) return '';
	return `${pad(date.getHours())}:${pad(date.getMinutes())}`;
}

export const COST_UNAVAILABLE_LABEL = 'cost unavailable';

/**
 * The cost as text: the amount, `cost unavailable` when the model has no
 * price, or `null` when the records hold no token usage at all.
 */
export function activityCostLabel(cost: ActivityCost | null | undefined): string | null {
	if (!cost || typeof cost !== 'object') return null;
	if (!cost.costAvailable || typeof cost.cost !== 'number') return COST_UNAVAILABLE_LABEL;
	return formatCost(cost.cost);
}

const plural = (count: number, one: string, many: string) => `${count} ${count === 1 ? one : many}`;

/**
 * The parts of the summary line, zero counts left out: files changed,
 * commands, subagents, time waited, cost.
 */
export function activitySummaryParts(summary: ActivitySummary | null | undefined): string[] {
	if (!summary || typeof summary !== 'object') return [];
	const parts: string[] = [];
	const files = Array.isArray(summary.filesChanged) ? summary.filesChanged.length : 0;
	if (files > 0) parts.push(plural(files, 'file changed', 'files changed'));
	if (summary.commands > 0) parts.push(plural(summary.commands, 'command', 'commands'));
	if (summary.subagents > 0) parts.push(plural(summary.subagents, 'subagent', 'subagents'));
	if (summary.waitMs > 0) parts.push(`waited ${formatActivityDuration(summary.waitMs)}`);
	const cost = activityCostLabel(summary.cost);
	if (cost) parts.push(cost);
	return parts;
}

export function activitySummaryLabel(summary: ActivitySummary | null | undefined): string {
	const parts = activitySummaryParts(summary);
	return parts.length ? parts.join(' · ') : 'No activity';
}

/**
 * The session is waiting for the user now. The contract gives the start of
 * an open wait and never its length, so the label names the time.
 */
export function openWaitLabel(summary: ActivitySummary | null | undefined): string | null {
	const since = formatActivityClock(summary?.waitingSince);
	return since ? `Waiting for you since ${since}` : null;
}

/** Whether there is anything to show for this session. */
export function hasActivity(activity: { events?: unknown; summary?: ActivitySummary } | null | undefined): boolean {
	if (!activity) return false;
	return (Array.isArray(activity.events) && activity.events.length > 0) || !!activity.summary?.waitingSince;
}

export type ActivityTone = 'normal' | 'muted' | 'error';

/** What one event row shows. */
export interface ActivityRowText {
	/** One-character marker in the row's first column. */
	glyph: string;
	/** What happened, e.g. `Edited`. */
	label: string;
	/** The object: a path, a command, a description. Empty when there is none. */
	detail: string;
	/** Trailing facts: duration, cost, a failure. */
	meta: string[];
	tone: ActivityTone;
	/** The detail holds a path or a command and reads better in full on hover. */
	title: string;
}

const FILE_OPS: Record<string, { glyph: string; label: string }> = {
	add: { glyph: '+', label: 'Added' },
	edit: { glyph: '~', label: 'Edited' },
	write: { glyph: '+', label: 'Wrote' },
	delete: { glyph: '-', label: 'Deleted' },
	move: { glyph: '>', label: 'Moved' }
};

/** A path under the project shown relative to it; any other path as recorded. */
export function displayPath(path: unknown, projectPath?: string | null): string {
	const value = text(path) ?? '';
	if (!projectPath) return value;
	const root = projectPath.endsWith('/') ? projectPath : `${projectPath}/`;
	return value.startsWith(root) && value.length > root.length ? value.slice(root.length) : value;
}

/** `fileEdit` → `File edit`: a readable name for a kind this build does not know. */
export function kindLabel(kind: unknown): string {
	const name = text(kind)?.trim();
	if (!name) return 'Event';
	const words = name.replace(/[_-]+/g, ' ').replace(/([a-z0-9])([A-Z])/g, '$1 $2').toLowerCase();
	return words.charAt(0).toUpperCase() + words.slice(1);
}

/** The text of one event row. Unknown kinds get a generic row. */
export function describeEvent(event: TimelineEvent | null | undefined, projectPath?: string | null): ActivityRowText {
	const e = (event && typeof event === 'object' ? event : {}) as Record<string, unknown>;
	const row: ActivityRowText = { glyph: '·', label: kindLabel(e.kind), detail: '', meta: [], tone: 'normal', title: '' };
	const failed = e.status === 'error';
	const duration = formatActivityDuration(e.durationMs as number | undefined);

	switch (e.kind) {
		case 'prompt':
			row.glyph = '>';
			row.label = 'Prompt';
			break;
		case 'fileEdit': {
			const op = FILE_OPS[String(e.op)] ?? { glyph: '~', label: 'Changed' };
			row.glyph = op.glyph;
			row.label = op.label;
			row.detail = displayPath(e.path, projectPath);
			row.title = text(e.fromPath) ? `${text(e.fromPath)} → ${text(e.path) ?? ''}` : (text(e.path) ?? '');
			if (failed) row.meta.push('failed');
			else if (e.status === 'pending') row.meta.push('pending');
			break;
		}
		case 'command': {
			const command = text(e.command);
			row.glyph = '$';
			row.label = 'Ran';
			row.detail = command ? (e.truncated === true ? `${command}…` : command) : (text(e.tool) ?? '');
			row.title = row.detail;
			if (duration) row.meta.push(duration);
			if (failed) row.meta.push('failed');
			break;
		}
		case 'subagent': {
			const description = text(e.description);
			const agentType = text(e.agentType);
			row.glyph = '@';
			row.label = 'Subagent';
			row.detail = description ?? agentType ?? '';
			row.title = row.detail;
			if (description && agentType) row.meta.push(agentType);
			if (duration) row.meta.push(duration);
			if (failed) row.meta.push('failed');
			else if (e.status === 'pending') row.meta.push('running');
			break;
		}
		case 'wait':
			row.glyph = '…';
			row.label = e.reason === 'question' ? 'Waited on a question' : 'Waited for you';
			row.tone = 'muted';
			if (duration) row.meta.push(duration);
			break;
		case 'turnEnd': {
			const cost = e.cost as ActivityCost | undefined;
			const costLabel = activityCostLabel(cost);
			row.glyph = '✓';
			row.label = 'Turn ended';
			row.tone = 'muted';
			if (duration) row.meta.push(duration);
			if (costLabel === COST_UNAVAILABLE_LABEL && cost && cost.totalTokens > 0) {
				row.meta.push(`${formatTokens(cost.totalTokens)} tokens`);
			} else if (costLabel) {
				row.meta.push(costLabel);
			}
			break;
		}
		default:
			row.tone = 'muted';
	}
	if (failed) row.tone = 'error';
	return row;
}

function text(value: unknown): string | null {
	return typeof value === 'string' && value.length > 0 ? value : null;
}

function pad(value: number): string {
	return String(value).padStart(2, '0');
}
