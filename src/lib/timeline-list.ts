/**
 * The session timeline as a list: one block per turn, the turn's calls in
 * time order, and the waits between turns as dividers. Pure: the component
 * (`SessionTimelineList.svelte`) only draws what these functions return.
 *
 * Built from the mapped events (`timelineFromActivity`), so it follows the
 * same rules for statuses, durations and open turns.
 *
 * - A turn block holds every event of its turn but the turn itself and the
 *   input waits. Events before the first prompt form a block of turn 0.
 * - An input wait (from a turn end to the next prompt) becomes the divider
 *   before the next block (`waitBeforeMs`); a question wait is a row.
 * - Runs of two or more calls of the same tool that all succeeded (or have
 *   no status), one right after the other, are merged into one row
 *   (`Read ×6`). A failed call, an edit and a subagent always get a row of
 *   their own, so nothing that needs a look is hidden in a group.
 */

import type { TimelineEvent, TimelineStatus } from './timeline';
import { toolLabel } from './timeline';

export interface TimelineListRow {
	id: string;
	/** The events of the row: one, or a run of the same tool. */
	events: TimelineEvent[];
	/** Short kind tag: `BASH`, `READ`, `EDIT`, `MCP`, `AGENT`, `WAIT`... */
	tag: string;
	/** CSS class of the tag: the event's category. */
	tone: string;
	label: string;
	/** For a run: the titles after the first, joined. */
	more: string;
	status: TimelineStatus;
	startMs: number;
	endMs: number;
	/** Known only when every event of the row has a duration. */
	durationMs?: number;
}

export interface TimelineTurnBlock {
	/** `turn-3`, or `pre` for events before the first prompt. */
	id: string;
	turn: number;
	/** The prompt's first line, when the conversation holds it. */
	prompt: string | null;
	startMs: number;
	endMs: number;
	durationMs?: number;
	costLabel?: string;
	status: TimelineStatus;
	open: boolean;
	/** The wait that ended at this turn's prompt. */
	waitBeforeMs?: number;
	rows: TimelineListRow[];
	callCount: number;
	errorCount: number;
}

export interface TimelineList {
	blocks: TimelineTurnBlock[];
	/** A wait after the last turn that has ended (the agent waited, then the record ended). */
	waitAfterMs?: number;
	activeMs: number;
	waitMs: number;
}

/** Tools whose calls are never merged: each is a row of its own. */
const SOLO_CATEGORIES = new Set(['file', 'agent', 'wait', 'conversation']);

function ms(timestamp: string | undefined): number | null {
	if (!timestamp) return null;
	const value = Date.parse(timestamp);
	return Number.isFinite(value) ? value : null;
}

/** Tag of a row: the tool, short and upper-case. */
export function rowTag(event: TimelineEvent): string {
	switch (event.category) {
		case 'agent':
			return 'AGENT';
		case 'wait':
			return 'WAIT';
		case 'file':
			return (event.toolName ?? 'EDIT').toUpperCase();
		case 'command':
			return (event.toolName ?? 'CMD').toUpperCase();
		case 'tool': {
			const tool = event.toolName ?? 'TOOL';
			if (tool.startsWith('mcp__')) return 'MCP';
			return tool.toUpperCase();
		}
		default:
			return event.category.toUpperCase();
	}
}

/** The part of a title after its tool name (`Read src/a.ts` → `src/a.ts`). */
function subject(event: TimelineEvent): string {
	if (event.category !== 'tool' || !event.toolName) return event.title;
	const name = toolLabel(event.toolName);
	return event.title.startsWith(`${name} `) ? event.title.slice(name.length + 1) : event.title;
}

function mergeKey(event: TimelineEvent): string | null {
	if (SOLO_CATEGORIES.has(event.category)) return null;
	if (event.status === 'error' || event.status === 'running' || event.status === 'interrupted') return null;
	if (event.category === 'command') return 'command';
	return `tool:${event.toolName ?? ''}`;
}

function rowOf(events: TimelineEvent[]): TimelineListRow {
	const first = events[0];
	const startMs = ms(first.timestamp) ?? 0;
	let endMs = startMs;
	let total = 0;
	let allKnown = true;
	for (const event of events) {
		const end = ms(event.endTimestamp) ?? ms(event.timestamp) ?? startMs;
		endMs = Math.max(endMs, end);
		if (typeof event.durationMs === 'number') total += event.durationMs;
		else allKnown = false;
	}
	let label = first.title;
	let more = '';
	if (events.length > 1) {
		if (first.category === 'command') {
			label = events.map((event) => event.title).slice(0, 3).join(' · ');
			more = events.length > 3 ? `+${events.length - 3} more` : '';
		} else {
			label = `${toolLabel(first.toolName ?? first.title)} ×${events.length}`;
			more = events.map(subject).filter((text) => text && text !== first.toolName).join(', ');
		}
	}
	const status = events.some((event) => event.status === 'pending')
		? 'pending'
		: events.every((event) => event.status === 'success')
			? 'success'
			: first.status;
	return {
		id: first.id,
		events,
		tag: rowTag(first),
		tone: first.category,
		label,
		more,
		status: events.length === 1 ? first.status : status,
		startMs,
		endMs,
		durationMs: allKnown ? (events.length === 1 ? first.durationMs : total) : undefined
	};
}

/** Rows of one turn, with runs of the same tool merged when `merge` is set. */
export function turnRows(events: TimelineEvent[], merge = true): TimelineListRow[] {
	const rows: TimelineListRow[] = [];
	let run: TimelineEvent[] = [];
	let runKey: string | null = null;
	const flush = () => {
		if (run.length > 0) rows.push(rowOf(run));
		run = [];
		runKey = null;
	};
	for (const event of events) {
		const key = merge ? mergeKey(event) : null;
		if (key !== null && key === runKey) {
			run.push(event);
			continue;
		}
		flush();
		run = [event];
		runKey = key;
	}
	flush();
	return rows;
}

/** First line of a prompt, without system tags, at most 160 characters. */
export function promptLine(text: string | null | undefined): string | null {
	if (typeof text !== 'string') return null;
	const line = text
		.replace(/<[^>]+>[\s\S]*?<\/[^>]+>/g, ' ')
		.split('\n')
		.map((part) => part.trim())
		.find((part) => part.length > 0);
	if (!line) return null;
	return line.length > 160 ? `${line.slice(0, 159)}…` : line;
}

/**
 * The list. `prompts` maps a prompt's timestamp to its text (the user
 * messages of the conversation); a turn whose prompt is not in it has no
 * prompt line.
 */
export function buildTimelineList(
	events: TimelineEvent[],
	prompts: ReadonlyMap<string, string> | null = null,
	merge = true
): TimelineList {
	const promptAt = new Map<number, string>();
	if (prompts) {
		for (const [timestamp, text] of prompts) {
			const at = ms(timestamp);
			const line = promptLine(text);
			if (at !== null && line && !promptAt.has(at)) promptAt.set(at, line);
		}
	}
	const byTurn = new Map<number, TimelineEvent[]>();
	const turns = new Map<number, TimelineEvent>();
	const inputWaits: TimelineEvent[] = [];
	for (const event of events) {
		if (event.eventType === 'turn') {
			turns.set(event.turn, event);
			continue;
		}
		if (event.category === 'wait' && event.waitReason !== 'question') {
			inputWaits.push(event);
			continue;
		}
		const list = byTurn.get(event.turn) ?? [];
		list.push(event);
		byTurn.set(event.turn, list);
	}
	const numbers = [...new Set([...turns.keys(), ...byTurn.keys()])].sort((left, right) => left - right);
	const blocks: TimelineTurnBlock[] = numbers.map((turn) => {
		const own = byTurn.get(turn) ?? [];
		const head = turns.get(turn);
		const startMs = ms(head?.timestamp) ?? ms(own[0]?.timestamp) ?? 0;
		let endMs = ms(head?.endTimestamp) ?? startMs;
		for (const event of own) endMs = Math.max(endMs, ms(event.endTimestamp) ?? ms(event.timestamp) ?? endMs);
		const calls = own.filter((event) => event.category !== 'wait');
		return {
			id: turn === 0 ? 'pre' : `turn-${turn}`,
			turn,
			prompt: head ? promptAt.get(startMs) ?? null : null,
			startMs,
			endMs,
			durationMs: head?.durationMs ?? (head?.endTimestamp ? endMs - startMs : undefined),
			costLabel: head?.costLabel,
			status: head?.status ?? 'neutral',
			open: head?.open === true,
			rows: turnRows(own, merge),
			callCount: calls.length,
			errorCount: own.filter((event) => event.status === 'error').length
		};
	});
	// An input wait ends at the next prompt: the divider before that block.
	let waitAfterMs: number | undefined;
	let waitMs = 0;
	for (const wait of inputWaits) {
		const duration = wait.durationMs ?? 0;
		waitMs += duration;
		const end = ms(wait.endTimestamp);
		const next = end === null ? undefined : blocks.find((block) => block.turn > 0 && block.startMs >= end - 1);
		if (next) next.waitBeforeMs = (next.waitBeforeMs ?? 0) + duration;
		else waitAfterMs = (waitAfterMs ?? 0) + duration;
	}
	const activeMs = blocks.reduce((sum, block) => sum + (block.durationMs ?? Math.max(0, block.endMs - block.startMs)), 0);
	return { blocks, waitAfterMs, activeMs, waitMs };
}

/** Where a row's bar sits in its turn, as fractions of the turn's span. */
export function rowBar(row: TimelineListRow, block: TimelineTurnBlock): { left: number; width: number } {
	const span = Math.max(1, block.endMs - block.startMs);
	const left = Math.min(1, Math.max(0, (row.startMs - block.startMs) / span));
	const width = Math.min(1 - left, Math.max(0, (row.endMs - row.startMs) / span));
	return { left, width };
}
