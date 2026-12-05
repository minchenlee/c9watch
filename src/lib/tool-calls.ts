/**
 * Tool calls of the conversation, as people read them: one line per call
 * (tool, what it acted on, a short fact), its result folded into it, and a
 * body made for the tool (a command and its output, an edit as a diff, a
 * plan as a checklist, anything else as fields).
 *
 * The core writes a tool use as `[{tool}] {id} - {input}` (Claude Code,
 * Codex) or `{tool} {input}` (Pi, OpenCode), and a result as its text
 * (Claude Code, with `toolUseId` and `isError` beside it) or as
 * `[Result] {id}: {output}` (Codex). Other shapes are shown as they are.
 * Every function here accepts unknown or malformed input and never throws.
 */

import type { Message } from './types';
import { displayPath, formatActivityDuration, type ToolCallFacts } from './activity-utils';
import { commandTitle } from './timeline';

// ── Parsing ──────────────────────────────────────────────────────────

export interface ParsedToolUse {
	/** Tool name as recorded (`Bash`, `mcp__github__create_pull_request`). Empty when unknown. */
	tool: string;
	id: string | null;
	/** The input: an object or array when it is JSON, else its text, else null. */
	input: unknown;
}

export interface ParsedToolResult {
	id: string | null;
	text: string;
	isError: boolean;
}

const BRACKETED_USE = /^\[([^\]\n]+)\] (\S+) - ([\s\S]*)$/;
const PLAIN_USE = /^([\w.:/-]+)(?:\s+([\s\S]*))?$/;
const BRACKETED_RESULT = /^\[(Result|Error)\] (\S+): ([\s\S]*)$/;

function parseInput(text: string | undefined): unknown {
	if (text === undefined) return null;
	const trimmed = text.trim();
	if (!trimmed) return null;
	if (trimmed.startsWith('{') || trimmed.startsWith('[')) {
		try {
			return JSON.parse(trimmed);
		} catch {
			/* not JSON: keep the text */
		}
	}
	return text;
}

export function parseToolUse(message: Pick<Message, 'content' | 'toolUseId'>): ParsedToolUse {
	const content = typeof message?.content === 'string' ? message.content : '';
	const ownId = typeof message?.toolUseId === 'string' && message.toolUseId ? message.toolUseId : null;
	const bracketed = BRACKETED_USE.exec(content);
	if (bracketed) {
		const id = ownId ?? (bracketed[2] === 'unknown' ? null : bracketed[2]);
		return { tool: bracketed[1], id, input: parseInput(bracketed[3]) };
	}
	const plain = PLAIN_USE.exec(content.trim());
	if (plain) return { tool: plain[1], id: ownId, input: parseInput(plain[2]) };
	return { tool: '', id: ownId, input: content.trim() ? content : null };
}

export function parseToolResult(message: Pick<Message, 'content' | 'toolUseId' | 'isError'>): ParsedToolResult {
	const content = typeof message?.content === 'string' ? message.content : '';
	if (typeof message?.toolUseId === 'string' && message.toolUseId) {
		return { id: message.toolUseId, text: content, isError: message.isError === true };
	}
	const bracketed = BRACKETED_RESULT.exec(content);
	if (bracketed) {
		return {
			id: bracketed[2] === 'unknown' ? null : bracketed[2],
			text: bracketed[3],
			isError: bracketed[1] === 'Error' || message?.isError === true
		};
	}
	return { id: null, text: content, isError: message?.isError === true };
}

// ── Pairing calls with results ───────────────────────────────────────

/** A run of tool rows with nothing else between them. */
export interface ToolRun {
	calls: number;
	failed: number;
	/** Files the run's calls changed. */
	files: number;
	firstTimestamp: string;
	lastTimestamp: string;
}

export interface ToolPairing {
	/** Result row index per tool use row index. */
	resultFor: Map<number, number>;
	/** Result rows shown inside their call. */
	pairedResults: Set<number>;
	/** The call row index per paired result row index. */
	callFor: Map<number, number>;
	/** The run a shown tool row starts, by that row's index. */
	runStarts: Map<number, ToolRun>;
	/** Shown tool rows that end their run. */
	runEnds: Set<number>;
}

const isToolRow = (message: Message | undefined) =>
	message?.messageType === 'ToolUse' || message?.messageType === 'ToolResult';

/**
 * Pairs each result with its call: by id where both have one, else with the
 * earliest call of the same run that has no result yet (agents answer calls
 * in order). A result that matches no call stays a row of its own.
 */
export function pairToolCalls(
	messages: readonly Message[] | null | undefined,
	facts?: ReadonlyMap<string, ToolCallFacts> | null
): ToolPairing {
	const list = Array.isArray(messages) ? messages : [];
	const resultFor = new Map<number, number>();
	const pairedResults = new Set<number>();
	const callFor = new Map<number, number>();
	const callById = new Map<string, number>();
	const uses: (ParsedToolUse | null)[] = list.map((m) => (m?.messageType === 'ToolUse' ? parseToolUse(m) : null));
	const results: (ParsedToolResult | null)[] = list.map((m) => (m?.messageType === 'ToolResult' ? parseToolResult(m) : null));

	let waiting: number[] = [];
	for (let i = 0; i < list.length; i += 1) {
		if (!isToolRow(list[i])) {
			waiting = [];
			continue;
		}
		const use = uses[i];
		if (use) {
			if (use.id && !callById.has(use.id)) callById.set(use.id, i);
			waiting.push(i);
			continue;
		}
		const result = results[i];
		if (!result) continue;
		let call: number | undefined;
		if (result.id) {
			const byId = callById.get(result.id);
			if (byId !== undefined && !resultFor.has(byId)) call = byId;
		} else {
			call = waiting.find((index) => !resultFor.has(index) && !uses[index]?.id);
			if (call === undefined) call = waiting.find((index) => !resultFor.has(index));
		}
		if (call !== undefined) {
			resultFor.set(call, i);
			pairedResults.add(i);
			callFor.set(i, call);
			waiting = waiting.filter((index) => index !== call);
		}
	}

	const runStarts = new Map<number, ToolRun>();
	const runEnds = new Set<number>();
	let i = 0;
	while (i < list.length) {
		if (!isToolRow(list[i])) {
			i += 1;
			continue;
		}
		let start = -1;
		let last = -1;
		const run: ToolRun = { calls: 0, failed: 0, files: 0, firstTimestamp: '', lastTimestamp: '' };
		const files = new Set<string>();
		for (; i < list.length && isToolRow(list[i]); i += 1) {
			if (pairedResults.has(i)) continue;
			if (start === -1) start = i;
			last = i;
			const message = list[i];
			if (!run.firstTimestamp) run.firstTimestamp = message.timestamp;
			const resultIndex = resultFor.get(i);
			run.lastTimestamp = resultIndex !== undefined ? list[resultIndex].timestamp : message.timestamp;
			const use = uses[i];
			if (use) {
				run.calls += 1;
				const result = resultIndex !== undefined ? results[resultIndex] : null;
				const found = use.id && facts ? facts.get(use.id) : undefined;
				if (callFailed(use, result, found)) run.failed += 1;
				for (const path of changedPaths(use, found)) files.add(path);
			} else if (results[i]?.isError) {
				run.failed += 1;
			}
		}
		run.files = files.size;
		if (start !== -1) {
			runStarts.set(start, run);
			runEnds.add(last);
		}
	}
	return { resultFor, pairedResults, callFor, runStarts, runEnds };
}

export function toolRunSummary(run: ToolRun): string[] {
	const parts = [run.calls === 1 ? '1 call' : `${run.calls} calls`];
	if (run.files > 0) parts.push(run.files === 1 ? '1 file changed' : `${run.files} files changed`);
	return parts;
}

// ── One call, for people ─────────────────────────────────────────────

export type DiffLineKind = 'add' | 'del' | 'ctx' | 'file';

export interface DiffLine {
	kind: DiffLineKind;
	text: string;
}

export interface TodoItem {
	text: string;
	status: 'done' | 'active' | 'open';
}

export type ToolSection =
	| { kind: 'command'; text: string }
	| { kind: 'output'; text: string; error: boolean; tail: boolean; label: string }
	| { kind: 'diff'; lines: DiffLine[] }
	| { kind: 'todo'; items: TodoItem[] }
	| { kind: 'fields'; rows: [string, string][] }
	| { kind: 'text'; text: string; label: string };

export interface ToolCallView {
	/** What kind of call: `Bash`, `Edit`, `Plan`, an MCP server name. */
	label: string;
	/** What it acted on: a command, a path, a pattern, a URL. */
	arg: string;
	/** A short note after it: a description, a search scope. */
	note: string;
	/** Short facts at the end: a duration, a line count. */
	facts: string[];
	added: number;
	removed: number;
	failed: boolean;
	/** The call has a result row folded into it. */
	answered: boolean;
	sections: ToolSection[];
}

const COMMAND_TOOLS = new Set(['Bash', 'BashOutput', 'exec_command', 'shell', 'local_shell', 'container.exec', 'bash', 'run_terminal_cmd', 'write_stdin']);
const EDIT_TOOLS = new Set(['Edit', 'MultiEdit', 'edit', 'str_replace_based_edit_tool', 'replace']);
const WRITE_TOOLS = new Set(['Write', 'write', 'create_file', 'write_file']);
const READ_TOOLS = new Set(['Read', 'read', 'read_file', 'view', 'NotebookRead']);
const SEARCH_TOOLS = new Set(['Grep', 'Glob', 'grep', 'glob', 'find', 'search_files', 'LS', 'list_dir']);
const PATCH_TOOLS = new Set(['apply_patch', 'patch']);
const PLAN_TOOLS = new Set(['TodoWrite', 'update_plan', 'todowrite', 'todo_write']);
const AGENT_TOOLS = new Set(['Task', 'Agent', 'task', 'spawn_agent']);
const FETCH_TOOLS = new Set(['WebFetch', 'webfetch', 'fetch']);
const WEB_SEARCH_TOOLS = new Set(['WebSearch', 'web_search', 'websearch']);

function record(value: unknown): Record<string, unknown> {
	return value && typeof value === 'object' && !Array.isArray(value) ? (value as Record<string, unknown>) : {};
}

function str(value: unknown): string {
	return typeof value === 'string' ? value : '';
}

function firstLine(text: string): string {
	const line = text.split('\n').find((l) => l.trim()) ?? '';
	return line.trim();
}

function lineCount(text: string): number {
	if (!text) return 0;
	const trimmed = text.endsWith('\n') ? text.slice(0, -1) : text;
	return trimmed.split('\n').length;
}

function plural(n: number, one: string, many = `${one}s`): string {
	return `${n} ${n === 1 ? one : many}`;
}

function commandOf(input: unknown): string {
	if (typeof input === 'string') return input;
	const r = record(input);
	const command = r.command ?? r.cmd;
	if (typeof command === 'string') return command;
	if (Array.isArray(command)) {
		const parts = command.filter((p): p is string => typeof p === 'string');
		// `["bash", "-lc", "npm test"]`: the script is what ran.
		if (parts.length >= 3 && /^(ba|z)?sh$/.test(parts[0].split('/').pop() ?? '') && /^-\w*c$/.test(parts[1])) {
			return parts.slice(2).join(' ');
		}
		return parts.join(' ');
	}
	return '';
}

function pathOf(input: unknown): string {
	if (typeof input === 'string') return firstLine(input);
	const r = record(input);
	return str(r.file_path) || str(r.path) || str(r.filePath) || str(r.notebook_path) || str(r.target_file);
}

/** Old and new text as diff lines, without the lines both share at the ends. */
export function diffLines(oldText: string, newText: string, context = 2): DiffLine[] {
	const a = oldText ? oldText.split('\n') : [];
	const b = newText ? newText.split('\n') : [];
	let head = 0;
	while (head < a.length && head < b.length && a[head] === b[head]) head += 1;
	let tail = 0;
	while (tail < a.length - head && tail < b.length - head && a[a.length - 1 - tail] === b[b.length - 1 - tail]) tail += 1;
	const lines: DiffLine[] = [];
	for (const text of a.slice(Math.max(0, head - context), head)) lines.push({ kind: 'ctx', text });
	for (const text of a.slice(head, a.length - tail)) lines.push({ kind: 'del', text });
	for (const text of b.slice(head, b.length - tail)) lines.push({ kind: 'add', text });
	for (const text of a.slice(a.length - tail, Math.min(a.length, a.length - tail + context))) lines.push({ kind: 'ctx', text });
	return lines;
}

/** A Codex `apply_patch` (or unified diff) as diff lines and the files it names. */
export function patchLines(patch: string): { lines: DiffLine[]; files: string[] } {
	const lines: DiffLine[] = [];
	const files: string[] = [];
	for (const line of patch.split('\n')) {
		const file = /^\*\*\* (?:Update|Add|Delete) File: (.+)$/.exec(line) ?? /^\+\+\+ (?:b\/)?(.+)$/.exec(line);
		if (file) {
			const path = file[1].trim();
			if (path !== '/dev/null' && !files.includes(path)) files.push(path);
			lines.push({ kind: 'file', text: line.replace(/^\*\*\* /, '') });
			continue;
		}
		if (/^\*\*\* (Begin|End) Patch|^\*\*\* End of File|^--- |^diff --git|^index /.test(line)) continue;
		if (/^\*\*\* Move to: /.test(line)) {
			lines.push({ kind: 'file', text: line.replace(/^\*\*\* /, '') });
			continue;
		}
		if (line.startsWith('@@')) lines.push({ kind: 'file', text: line });
		else if (line.startsWith('+')) lines.push({ kind: 'add', text: line.slice(1) });
		else if (line.startsWith('-')) lines.push({ kind: 'del', text: line.slice(1) });
		else if (line.startsWith(' ')) lines.push({ kind: 'ctx', text: line.slice(1) });
	}
	return { lines, files };
}

/** Paths an edit, write or patch call changes. */
function changedPaths(use: ParsedToolUse, found?: ToolCallFacts): string[] {
	const paths = new Set<string>(found?.paths ?? []);
	if (EDIT_TOOLS.has(use.tool) || WRITE_TOOLS.has(use.tool)) {
		const path = pathOf(use.input);
		if (path) paths.add(path);
	} else if (PATCH_TOOLS.has(use.tool)) {
		const patch = typeof use.input === 'string' ? use.input : str(record(use.input).input) || str(record(use.input).patch);
		for (const path of patchLines(patch).files) paths.add(path);
	}
	return [...paths];
}

/** A Codex output as JSON (`{"output": …, "metadata": {"exit_code": …}}`) or text. */
function commandOutput(text: string): { text: string; exitCode: number | null } {
	const trimmed = text.trim();
	if (trimmed.startsWith('{')) {
		try {
			const parsed = record(JSON.parse(trimmed));
			if (typeof parsed.output === 'string') {
				const code = record(parsed.metadata).exit_code;
				return { text: parsed.output, exitCode: typeof code === 'number' ? code : null };
			}
		} catch {
			/* plain text */
		}
	}
	const exited = /Process exited with code (-?\d+)/.exec(text) ?? /^Exit code:? (-?\d+)/m.exec(text);
	return { text, exitCode: exited ? Number(exited[1]) : null };
}

function callFailed(use: ParsedToolUse, result: ParsedToolResult | null, found?: ToolCallFacts): boolean {
	if (found?.failed || result?.isError) return true;
	// Pi writes a failed result as `{tool} failed: {text}`.
	if (result && use.tool && result.text.startsWith(`${use.tool} failed: `)) return true;
	if (result && COMMAND_TOOLS.has(use.tool)) {
		const { exitCode } = commandOutput(result.text);
		return exitCode !== null && exitCode !== 0;
	}
	return false;
}

function shortValue(value: unknown): string {
	if (typeof value === 'string') return value;
	if (value === null || value === undefined) return '';
	if (typeof value === 'number' || typeof value === 'boolean') return String(value);
	try {
		return JSON.stringify(value);
	} catch {
		return '';
	}
}

function fieldRows(input: unknown): [string, string][] {
	const r = record(input);
	return Object.entries(r).map(([key, value]) => [key, shortValue(value)]);
}

/** Fields that say best what a call is about, in order. */
const TELLING_FIELDS = ['title', 'name', 'query', 'q', 'description', 'url', 'path', 'message', 'prompt', 'text'];

function firstStringField(input: unknown, skip: string[] = []): string {
	const r = record(input);
	for (const key of TELLING_FIELDS) {
		const value = r[key];
		if (!skip.includes(key) && typeof value === 'string' && value.trim()) return firstLine(value);
	}
	for (const [key, value] of Object.entries(r)) {
		if (skip.includes(key)) continue;
		if (typeof value === 'string' && value.trim()) return firstLine(value);
	}
	return '';
}

function todoItems(input: unknown): TodoItem[] {
	const r = record(input);
	const list = Array.isArray(r.todos) ? r.todos : Array.isArray(r.plan) ? r.plan : [];
	return list.map((item) => {
		const it = record(item);
		const status = str(it.status);
		return {
			text: str(it.content) || str(it.step) || str(it.text) || str(it.title),
			status: status === 'completed' ? 'done' : status === 'in_progress' ? 'active' : 'open'
		} as TodoItem;
	}).filter((item) => item.text);
}

/** `mcp__notion__search` → [`notion`, `search`]. */
function mcpParts(tool: string): [string, string] | null {
	const match = /^mcp__(.+?)__(.+)$/.exec(tool);
	return match ? [match[1], match[2]] : null;
}

/**
 * How one call reads: its line and the body under it. `result` is the result
 * folded into it, if any; `found` what the activity records about it.
 */
export function describeToolCall(
	use: ParsedToolUse,
	result: ParsedToolResult | null,
	found?: ToolCallFacts | null,
	projectPath?: string | null
): ToolCallView {
	const tool = use.tool;
	const input = use.input;
	const shown = (path: string) => displayPath(path, projectPath) || path;
	const view: ToolCallView = {
		label: tool || 'Tool',
		arg: '',
		note: '',
		facts: [],
		added: 0,
		removed: 0,
		failed: callFailed(use, result, found ?? undefined),
		answered: result !== null,
		sections: []
	};
	const resultText = result?.text ?? '';
	const output = (label = 'Output', tail = false, text = resultText) => {
		const trimmed = text.replace(/^\s*\n/, '').replace(/\s+$/, '');
		if (result && trimmed) view.sections.push({ kind: 'output', text: trimmed, error: view.failed, tail, label });
	};

	if (COMMAND_TOOLS.has(tool)) {
		const command = commandOf(input);
		view.arg = firstLine(commandTitle(command)) || command;
		view.note = str(record(input).description);
		if (command) view.sections.push({ kind: 'command', text: command });
		output('Output', true, commandOutput(resultText).text);
	} else if (EDIT_TOOLS.has(tool)) {
		const r = record(input);
		view.arg = shown(pathOf(input));
		const edits = Array.isArray(r.edits) ? r.edits.map(record) : [r];
		const lines: DiffLine[] = [];
		for (const edit of edits) {
			const oldText = str(edit.old_string) || str(edit.oldString) || str(edit.old_str);
			const newText = str(edit.new_string) || str(edit.newString) || str(edit.new_str);
			if (!oldText && !newText) continue;
			if (lines.length) lines.push({ kind: 'file', text: '⋯' });
			lines.push(...diffLines(oldText, newText));
		}
		if (lines.length) view.sections.push({ kind: 'diff', lines });
		if (view.failed) output('Error');
	} else if (WRITE_TOOLS.has(tool)) {
		const content = str(record(input).content);
		view.arg = shown(pathOf(input));
		if (content) {
			view.added = lineCount(content);
			view.sections.push({ kind: 'diff', lines: content.replace(/\n$/, '').split('\n').map((text) => ({ kind: 'add', text })) });
		}
		if (view.failed) output('Error');
	} else if (PATCH_TOOLS.has(tool)) {
		const patch = typeof input === 'string' ? input : str(record(input).input) || str(record(input).patch);
		const { lines, files } = patchLines(patch);
		view.label = 'Patch';
		view.arg = files.length ? shown(files[0]) : '';
		if (files.length > 1) view.note = `+${files.length - 1} more`;
		if (lines.length) view.sections.push({ kind: 'diff', lines });
		if (view.failed) output('Error');
	} else if (READ_TOOLS.has(tool)) {
		const r = record(input);
		view.arg = shown(pathOf(input));
		const offset = typeof r.offset === 'number' ? r.offset : null;
		const limit = typeof r.limit === 'number' ? r.limit : null;
		if (offset !== null || limit !== null) {
			const from = offset ?? 1;
			view.note = limit !== null ? `lines ${from}–${from + limit - 1}` : `from line ${from}`;
		}
		if (result && !view.failed) view.facts.push(plural(lineCount(resultText), 'line'));
		output('Content');
	} else if (SEARCH_TOOLS.has(tool)) {
		const r = record(input);
		const pattern = str(r.pattern) || str(r.query) || str(r.glob);
		view.arg = pattern ? `"${pattern}"` : shown(pathOf(input));
		const scope = pattern ? str(r.path) || str(r.glob) : '';
		if (scope) view.note = `in ${shown(scope)}`;
		const found2 = /^Found (\d+) (files?|matches?|lines?)/.exec(resultText.trim());
		if (found2) view.facts.push(`${found2[1]} ${found2[2]}`);
		else if (/^No (files|matches) found/.test(resultText.trim())) view.facts.push('none');
		output('Results');
	} else if (PLAN_TOOLS.has(tool)) {
		const items = todoItems(input);
		view.label = 'Plan';
		const active = items.find((item) => item.status === 'active');
		view.arg = active?.text ?? (items.length ? 'updated' : '');
		if (items.length) {
			view.facts.push(`${items.filter((item) => item.status === 'done').length} of ${items.length} done`);
			view.sections.push({ kind: 'todo', items });
		}
		if (view.failed) output('Error');
	} else if (AGENT_TOOLS.has(tool)) {
		const r = record(input);
		view.label = 'Agent';
		view.arg = str(r.description) || firstLine(str(r.prompt) || str(r.message));
		view.note = str(r.subagent_type);
		const prompt = str(r.prompt) || str(r.message);
		if (prompt) view.sections.push({ kind: 'text', text: prompt, label: 'Prompt' });
		output('Report');
	} else if (FETCH_TOOLS.has(tool)) {
		const r = record(input);
		view.arg = str(r.url);
		view.note = firstLine(str(r.prompt));
		output('Result');
	} else if (WEB_SEARCH_TOOLS.has(tool)) {
		const r = record(input);
		const action = record(r.action);
		view.label = 'Search';
		view.arg = str(r.query) || str(action.query) || firstStringField(input);
		output('Results');
	} else {
		const mcp = mcpParts(tool);
		if (mcp) {
			view.label = mcp[0];
			view.arg = mcp[1];
			view.note = firstStringField(input);
		} else {
			view.arg = typeof input === 'string' ? firstLine(input) : firstStringField(input);
		}
		const rows = fieldRows(input);
		if (rows.length) view.sections.push({ kind: 'fields', rows });
		else if (typeof input === 'string' && input.includes('\n')) view.sections.push({ kind: 'text', text: input, label: 'Input' });
		output('Result');
	}

	for (const line of view.sections.flatMap((s) => (s.kind === 'diff' ? s.lines : []))) {
		if (line.kind === 'add') view.added += WRITE_TOOLS.has(tool) ? 0 : 1;
		else if (line.kind === 'del') view.removed += 1;
	}
	if (!view.arg && found?.paths.length) view.arg = shown(found.paths[0]);
	const duration = formatActivityDuration(found?.durationMs);
	if (duration) view.facts.unshift(duration);
	return view;
}

/**
 * Whether a result row is shown inside its call, given the first row the
 * conversation renders: a result whose call is cut off stays a row of its own.
 */
export function resultFoldedIn(pairing: ToolPairing, index: number, firstShown = 0): boolean {
	const call = pairing.callFor.get(index);
	return call !== undefined && call >= firstShown;
}

/** A result with no call to fold into: shown on its own line. */
export function describeLoneResult(result: ParsedToolResult): ToolCallView {
	return {
		label: 'Result',
		arg: firstLine(result.text),
		note: '',
		facts: lineCount(result.text) > 1 ? [plural(lineCount(result.text), 'line')] : [],
		added: 0,
		removed: 0,
		failed: result.isError,
		answered: true,
		sections: lineCount(result.text) > 1 ? [{ kind: 'output', text: result.text, error: result.isError, tail: false, label: 'Result' }] : []
	};
}

/** One line for the navigation list: `Edit src/a.ts`, `Bash npm test`. */
export function toolCallTitle(message: Pick<Message, 'content' | 'toolUseId'>, projectPath?: string | null): string {
	const view = describeToolCall(parseToolUse(message), null, null, projectPath);
	return [view.label, view.arg].filter(Boolean).join(' ');
}
