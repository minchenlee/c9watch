/**
 * Pure helpers for the activity of a session (`c9watch activity`, schema 1):
 * the summary panel of the expanded card, and the facts the conversation's
 * tool rows gain from the same data (duration, failure, changed files).
 *
 * The contract may gain new event kinds and fields. Every function here
 * accepts unknown or malformed input and never throws on it.
 */

import type { ActivityCost, ActivitySummary, Message, SessionProvider } from './types';
import { formatCost } from './cost-utils';
import { formatDurationMs, formatMessageTime } from './time-utils';

/** Providers the backend can extract an activity timeline for. */
export const ACTIVITY_PROVIDERS: readonly SessionProvider[] = ['claudeCode', 'codex'];

export function supportsActivity(provider: SessionProvider | null | undefined): boolean {
	return provider != null && ACTIVITY_PROVIDERS.includes(provider);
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

const plural = (count: number, one: string, many: string) => `${count} ${count === 1 ? one : many}`;

/**
 * The parts of the summary line, zero counts left out: files changed,
 * commands, subagents, other tool calls, time waited, cost.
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
	const toolCalls = num(summary.toolCalls);
	if (toolCalls > 0) parts.push(plural(toolCalls, 'other tool call', 'other tool calls'));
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
 * `Waiting since {time}` when the record ends with the agent waiting for the
 * user (`summary.waitingSince`); on another day than `now`, the date comes
 * first, as the History list writes older days, in `en-US` like the rest
 * of the app's dates (`1/1/2026`).
 * `null` when the field is absent or does not parse. It describes the
 * record, not whether the session still runs.
 */
export function waitingSinceLabel(summary: ActivitySummary | null | undefined, now: number = Date.now()): string | null {
	const since = summary && typeof summary === 'object' ? summary.waitingSince : undefined;
	const time = formatActivityClock(since);
	if (!time || typeof since !== 'string') return null;
	const date = new Date(since);
	const today = new Date(now);
	const sameDay = date.getFullYear() === today.getFullYear() && date.getMonth() === today.getMonth() && date.getDate() === today.getDate();
	return sameDay ? `Waiting since ${time}` : `Waiting since ${date.toLocaleDateString('en-US')} ${time}`;
}

/** Whether there is anything to show for this session: at least one event. */
export function hasActivity(activity: { events?: unknown } | null | undefined): boolean {
	return !!activity && Array.isArray(activity.events) && activity.events.length > 0;
}

// ── Tool rows of the conversation ────────────────────────────────────

/** What the activity records about one tool call. */
export interface ToolCallFacts {
	durationMs?: number;
	failed: boolean;
	/** Files the call changed, as recorded. */
	paths: string[];
}

/**
 * The tool call id of a conversation tool row. Claude Code and Codex write a
 * tool use as `[{tool}] {id} - {input}` (core `parser.rs` and `codex.rs`);
 * any other row, or a Codex call without an id (`unknown`), has none.
 */
export function toolUseIdOf(message: Pick<Message, 'messageType' | 'content'> | null | undefined): string | null {
	if (!message || message.messageType !== 'ToolUse' || typeof message.content !== 'string') return null;
	const match = /^\[[^\]\n]+\] (\S+) - /.exec(message.content);
	if (!match || match[1] === 'unknown') return null;
	return match[1];
}

/**
 * Facts per tool call id, from the activity events that carry a `callId`.
 *
 * Only a sound match is kept: an id with exactly one command (its duration
 * and failure), or an id whose events are all file edits (one tool call that
 * changed one or more files). An id with several commands, or with commands
 * and edits (a Codex script with several calls), is left out: which event
 * belongs to which part of the row cannot be told. Events without an id are
 * never matched, and nothing is matched by order.
 */
export function toolCallFacts(events: unknown): Map<string, ToolCallFacts> {
	const groups = new Map<string, Record<string, unknown>[]>();
	for (const event of Array.isArray(events) ? events : []) {
		if (!event || typeof event !== 'object') continue;
		const e = event as Record<string, unknown>;
		if (e.kind !== 'command' && e.kind !== 'fileEdit') continue;
		const id = text(e.callId);
		if (!id) continue;
		const group = groups.get(id);
		if (group) group.push(e);
		else groups.set(id, [e]);
	}
	const facts = new Map<string, ToolCallFacts>();
	for (const [id, group] of groups) {
		const commands = group.filter((e) => e.kind === 'command');
		if (commands.length === 1 && group.length === 1) {
			const command = commands[0];
			const durationMs = typeof command.durationMs === 'number' && isFinite(command.durationMs) && command.durationMs >= 0
				? command.durationMs
				: undefined;
			facts.set(id, { durationMs, failed: command.status === 'error', paths: [] });
		} else if (commands.length === 0) {
			const paths: string[] = [];
			for (const edit of group) {
				const path = text(edit.path);
				if (path && !paths.includes(path)) paths.push(path);
			}
			facts.set(id, { failed: group.some((e) => e.status === 'error'), paths });
		}
	}
	return facts;
}

/** A path under the project shown relative to it; any other path as recorded. */
export function displayPath(path: unknown, projectPath?: string | null): string {
	const value = text(path) ?? '';
	if (!projectPath) return value;
	const root = projectPath.endsWith('/') ? projectPath : `${projectPath}/`;
	return value.startsWith(root) && value.length > root.length ? value.slice(root.length) : value;
}

/** What a tool row adds after its header, or `null` to leave the row as it is. */
export interface ToolRowFacts {
	/** Duration and changed files the row does not show yet. */
	facts: string[];
	failed: boolean;
}

/**
 * The facts a conversation tool row gains from the activity: its duration,
 * whether it failed, and the files it changed that its text does not name
 * already. `null` when the row has no tool call id, no matching facts, or
 * nothing to add.
 */
export function toolRowFacts(
	message: Pick<Message, 'messageType' | 'content'> | null | undefined,
	facts: ReadonlyMap<string, ToolCallFacts> | null | undefined,
	projectPath?: string | null
): ToolRowFacts | null {
	const id = toolUseIdOf(message);
	const found = id && facts ? facts.get(id) : undefined;
	if (!message || !found) return null;
	const out: string[] = [];
	const duration = formatActivityDuration(found.durationMs);
	if (duration) out.push(duration);
	for (const path of found.paths) {
		const shown = displayPath(path, projectPath);
		if (!textNamesPath(message.content, path) && !textNamesPath(message.content, shown)) out.push(shown);
	}
	if (out.length === 0 && !found.failed) return null;
	return { facts: out, failed: found.failed };
}

/** Characters that may stand around a path in a tool row's text. */
const PATH_EDGE = /["'`\s]/;
/** The same inside a JSON string: an escaped quote or line break. */
const ESCAPED_EDGES = new Set(['\\"', '\\n', '\\r', '\\t']);

/**
 * Whether `content` names `path` as a whole: as written, or as JSON writes
 * it inside a string (the rows show tool input as JSON), with the start or
 * end of the text, a quote or white space (also escaped) on both sides. So
 * `src/a.ts` is not named by `src/a.tsx` or `data.ts`.
 */
export function textNamesPath(content: string, path: string): boolean {
	if (typeof content !== 'string' || typeof path !== 'string' || !path) return false;
	const edgeAt = (char: string | undefined, pair: string) =>
		char === undefined || PATH_EDGE.test(char) || ESCAPED_EDGES.has(pair);
	for (const form of new Set([path, JSON.stringify(path).slice(1, -1)])) {
		for (let at = content.indexOf(form); at !== -1; at = content.indexOf(form, at + 1)) {
			const end = at + form.length;
			if (
				edgeAt(at === 0 ? undefined : content[at - 1], content.slice(Math.max(0, at - 2), at)) &&
				edgeAt(content[end], content.slice(end, end + 2))
			) {
				return true;
			}
		}
	}
	return false;
}

/** The failure mark of a tool row. */
export const TOOL_FAILED_LABEL = 'failed';

function text(value: unknown): string | null {
	return typeof value === 'string' && value.length > 0 ? value : null;
}

function num(value: unknown): number {
	return typeof value === 'number' && isFinite(value) && value > 0 ? value : 0;
}
