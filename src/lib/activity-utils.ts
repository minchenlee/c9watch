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
import { formatDurationMs, formatMessageTime } from './time-utils';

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

/** Number of event rows (turn headings are not counted). */
export function countEventRows(rows: readonly TimelineRow[]): number {
	let count = 0;
	for (const row of rows) if (row.type === 'event') count += 1;
	return count;
}

/**
 * The rows holding the last `limit` events, and how many earlier events were
 * left out. A turn heading stays with its turn when none of the turn's
 * events is left out.
 */
export function latestRows(rows: readonly TimelineRow[], limit: number): { hidden: number; rows: TimelineRow[] } {
	const keep = Number.isFinite(limit) ? Math.max(0, Math.floor(limit)) : 0;
	let kept = 0;
	let start = rows.length;
	while (start > 0) {
		const row = rows[start - 1];
		if (row.type === 'event') {
			if (kept >= keep) break;
			kept += 1;
		}
		start -= 1;
	}
	return { hidden: countEventRows(rows.slice(0, start)), rows: rows.slice(start) };
}

/** Text of the button that shows earlier events, like `{n} earlier messages`. */
export function earlierEventsLabel(hidden: number): string {
	return `${hidden} earlier ${hidden === 1 ? 'event' : 'events'}`;
}

/** `1h 5m` from an hour up; below that the app's usual duration text. */
export function formatActivityDuration(ms: number | null | undefined): string {
	if (typeof ms !== 'number' || !isFinite(ms) || ms < 0) return '';
	// Whole units first, so 59m 59.9s reads `1h 0m`, never `59m 60s`.
	if (Math.round(ms / 1000) < 3600) return formatDurationMs(ms);
	const minutes = Math.round(ms / 60_000);
	return `${Math.floor(minutes / 60)}h ${minutes % 60}m`;
}

/**
 * Clock time of a recorded timestamp, in the format of the message times in
 * the conversation beside the panel; empty when it does not parse.
 */
export function formatActivityClock(timestamp: string | null | undefined): string {
	if (typeof timestamp !== 'string' || timestamp.length === 0) return '';
	if (isNaN(new Date(timestamp).getTime())) return '';
	return formatMessageTime(timestamp);
}

/** The app's wording for a cost the model has no price for (`ConversationMetadata`). */
export const COST_UNAVAILABLE_LABEL = 'USD pricing unavailable';

/**
 * The cost as text: the amount, `USD pricing unavailable` when the model has
 * no price, or `null` when the records hold no token usage at all.
 */
export function activityCostLabel(cost: ActivityCost | null | undefined): string | null {
	if (!cost || typeof cost !== 'object') return null;
	if (!cost.costAvailable || typeof cost.cost !== 'number') return COST_UNAVAILABLE_LABEL;
	return formatCost(cost.cost);
}

/**
 * Tokens of a cost block: `totalTokens`, or input + output when it is missing
 * (the same sum for both providers; cache reads and writes are not added).
 */
export function activityTokens(cost: ActivityCost | null | undefined): number {
	if (!cost || typeof cost !== 'object') return 0;
	const total = num(cost.totalTokens);
	if (total > 0) return total;
	return num(cost.inputTokens) + num(cost.outputTokens);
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
	const commands = num(summary.commands);
	const subagents = num(summary.subagents);
	if (commands > 0) parts.push(plural(commands, 'command', 'commands'));
	if (subagents > 0) parts.push(plural(subagents, 'subagent', 'subagents'));
	const waitMs = num(summary.waitMs);
	if (waitMs > 0) parts.push(`waited ${formatActivityDuration(waitMs)}`);
	const cost = activityCostLabel(summary.cost);
	if (cost) parts.push(cost);
	return parts;
}

export function activitySummaryLabel(summary: ActivitySummary | null | undefined): string {
	const parts = activitySummaryParts(summary);
	return parts.length ? parts.join(' · ') : 'No activity';
}

/**
 * Whether there is anything to show for this session: at least one event.
 * An open wait alone (`summary.waitingSince`) shows nothing; the card's own
 * status says whether the session waits.
 */
export function hasActivity(activity: { events?: unknown } | null | undefined): boolean {
	return !!activity && Array.isArray(activity.events) && activity.events.length > 0;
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
	/** The detail is a note that the object was not recorded, not the object. */
	detailMuted: boolean;
	/** Trailing facts: duration, cost, a failure. */
	meta: string[];
	tone: ActivityTone;
	/** The detail holds a path or a command and reads better in full on hover. */
	title: string;
}

const FILE_OPS: ReadonlyMap<string, { glyph: string; label: string }> = new Map([
	['add', { glyph: '+', label: 'Added' }],
	['edit', { glyph: '~', label: 'Edited' }],
	['write', { glyph: '+', label: 'Wrote' }],
	['delete', { glyph: '-', label: 'Deleted' }],
	['move', { glyph: '>', label: 'Moved' }]
]);
/** Any op this build does not know. */
const OTHER_FILE_OP = { glyph: '~', label: 'Changed' };

/** Tool names that only say "a command ran"; not shown as a trailing fact. */
const GENERIC_COMMAND_TOOLS: ReadonlySet<string> = new Set(['CommandExecution']);

/** Shown instead of a command whose text the records do not hold. */
export const COMMAND_NOT_RECORDED = '(command text not recorded)';

/** A path under the project shown relative to it; any other path as recorded. */
export function displayPath(path: unknown, projectPath?: string | null): string {
	const value = text(path) ?? '';
	if (!projectPath) return value;
	const root = projectPath.endsWith('/') ? projectPath : `${projectPath}/`;
	return value.startsWith(root) && value.length > root.length ? value.slice(root.length) : value;
}

/**
 * `fileEdit` → `File edit`, `MCPToolCall` → `MCP tool call`: a readable name
 * for a kind this build does not know. Acronyms keep their capitals.
 */
export function kindLabel(kind: unknown): string {
	const words = (text(kind) ?? '')
		.replace(/[^A-Za-z0-9]+/g, ' ')
		.replace(/([a-z0-9])([A-Z])/g, '$1 $2')
		.replace(/([A-Z]+)([A-Z][a-z])/g, '$1 $2')
		.split(' ')
		.filter(Boolean)
		.map((word) => (word.length > 1 && word === word.toUpperCase() && /[A-Z]/.test(word) ? word : word.toLowerCase()));
	if (words.length === 0) return 'Event';
	const name = words.join(' ');
	return name.charAt(0).toUpperCase() + name.slice(1);
}

/** The text of one event row. Unknown kinds get a generic row. */
export function describeEvent(event: TimelineEvent | null | undefined, projectPath?: string | null): ActivityRowText {
	const e = (event && typeof event === 'object' ? event : {}) as Record<string, unknown>;
	const row: ActivityRowText = { glyph: '·', label: kindLabel(e.kind), detail: '', detailMuted: false, meta: [], tone: 'normal', title: '' };
	const failed = e.status === 'error';
	const duration = formatActivityDuration(e.durationMs as number | undefined);

	switch (e.kind) {
		case 'prompt':
			row.glyph = '>';
			row.label = 'Prompt';
			break;
		case 'fileEdit': {
			const op = (typeof e.op === 'string' ? FILE_OPS.get(e.op) : undefined) ?? OTHER_FILE_OP;
			row.glyph = op.glyph;
			row.label = op.label;
			row.detail = displayPath(e.path, projectPath);
			row.title = text(e.fromPath) ? `${text(e.fromPath)} → ${text(e.path) ?? ''}` : (text(e.path) ?? '');
			if (failed) row.meta.push('failed');
			else if (e.status === 'pending') row.meta.push('pending');
			break;
		}
		case 'command': {
			// The core leaves `command` out when the text is unknown; an empty or
			// blank one means the same. The tool's name is not the command.
			const command = text(e.command)?.trim() ? text(e.command) : null;
			const tool = text(e.tool);
			row.glyph = '$';
			if (command) {
				row.label = 'Ran';
				row.detail = e.truncated === true ? `${command}…` : command;
				row.title = row.detail;
			} else {
				row.label = 'Ran a command';
				row.detail = COMMAND_NOT_RECORDED;
				row.detailMuted = true;
				// A Codex execution record's tool name says nothing more than the label.
				if (tool && !GENERIC_COMMAND_TOOLS.has(tool)) row.meta.push(tool);
			}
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
			const tokens = activityTokens(cost);
			// `aborted`: the turn was stopped before it finished.
			const aborted = e.aborted === true;
			row.glyph = aborted ? '×' : '✓';
			row.label = aborted ? 'Turn interrupted' : 'Turn ended';
			row.tone = 'muted';
			if (duration) row.meta.push(duration);
			if (costLabel === COST_UNAVAILABLE_LABEL && tokens > 0) {
				row.meta.push(`${formatTokens(tokens)} tokens`);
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

function num(value: unknown): number {
	return typeof value === 'number' && isFinite(value) && value > 0 ? value : 0;
}
