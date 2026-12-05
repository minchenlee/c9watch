/**
 * Activity fixture for the Classic visual harness.
 *
 * Only the `activity` option of the harness serves it; every other test gets
 * "no activity" and the usual conversations. The activity is the committed
 * sample (fixed times), given to the approval session. Its conversation gains
 * tool rows in the core's text form (`[{tool}] {id} - {input}`) whose ids
 * match the sample's `callId`s, so the rows show the activity's facts. It
 * lives in its own file because it imports JSON, which the node tests that
 * load `index.ts` do not resolve.
 */
import type { Conversation, SessionActivity } from '../../../../src/lib/types';
import type { SubagentInfo } from '../../../../src/lib/stores/subagents';
import activitySample from '../../../../src/lib/data/samples/activity-timeline.sample.json';
import { FIXED_NOW, conversations, sessions } from './index';

const key = `claudeCode:${sessions[0].id}`;
const at = (minutesAgo: number) => new Date(FIXED_NOW - minutesAgo * 60_000).toISOString();

/** Keyed by provider-scoped key. */
export const activity: Record<string, SessionActivity> = {
	[key]: {
		...(activitySample as unknown as SessionActivity),
		sessionKey: key,
		sessionId: sessions[0].id
	}
};

const base = conversations[sessions[0].id];

/** The approval session's conversation with tool rows the activity matches. */
export const activityConversations: Record<string, Conversation> = {
	[sessions[0].id]: {
		...base,
		messages: [
			...base.messages.slice(0, -1),
			// call-1: matched, but the record has no duration or failure: unchanged.
			{ timestamp: at(30), messageType: 'ToolUse', content: '[Bash] call-1 - {\n  "command": "cargo test --workspace"\n}' },
			// call-3: the input does not name the file, so the row gains its path.
			{ timestamp: at(29), messageType: 'ToolUse', content: '[Write] call-3 - {\n  "content": "pub fn b() {}\\n"\n}' },
			// call-6: the input names the file; the row gains only the failure.
			{ timestamp: at(28), messageType: 'ToolUse', content: '[Edit] call-6 - {\n  "file_path": "/Users/dev/sample-project/src/denied.rs"\n}' },
			{ timestamp: at(28), messageType: 'ToolResult', content: '[Error] call-6: permission denied' },
			// call-8: duration and failure.
			{ timestamp: at(27), messageType: 'ToolUse', content: '[Bash] call-8 - {\n  "command": "npm run check"\n}' },
			// No activity has this id: unchanged.
			{ timestamp: at(26), messageType: 'ToolUse', content: '[Bash] call-99 - {\n  "command": "git status"\n}' },
			...base.messages.slice(-1)
		]
	}
};

/**
 * A subagent of the approval session, served only with the harness's
 * `activitySubagents` option (other tests keep their Subagents panels).
 */
export const activitySubagents: Record<string, SubagentInfo[]> = {
	[key]: [
		{ id: 'agent-t1', agentType: 'Explore', description: 'Find the config loader', startedAt: at(2), completedAt: null, parentSessionId: sessions[0].id, status: 'running' }
	]
};

const largeCache = new Map<number, SessionActivity>();

/**
 * The same session with `count` generated events (busy turns of commands,
 * file edits and subagents, a long pause now and then), ending at the fixed
 * clock. For the large-session test only; generated once per count.
 */
export function largeActivity(base: SessionActivity, count: number): SessionActivity {
	const cached = largeCache.get(count);
	if (cached) return cached;
	const events: Array<Record<string, unknown>> = [];
	let seconds = 0;
	for (let i = 0; i < count; i += 1) {
		if (i % 50 === 0) events.push({ kind: 'prompt', seconds });
		seconds += i % 997 === 0 ? 400 : 3;
		const kind = i % 4;
		if (kind === 0) events.push({ kind: 'command', seconds, tool: 'Bash', callId: `big-${i}`, command: `cmd ${i}`, durationMs: 1500, status: i % 13 ? 'ok' : 'error' });
		else if (kind === 1) events.push({ kind: 'fileEdit', seconds, tool: 'Edit', op: 'edit', callId: `big-${i}`, path: `/Users/dev/sample-project/src/f${i}.ts`, status: 'ok' });
		else if (kind === 2) events.push({ kind: 'subagent', seconds, callId: `big-${i}`, agentType: 'Explore', description: `d${i}`, durationMs: 4000, status: 'ok' });
		else events.push({ kind: 'turnEnd', seconds, durationMs: 2000 });
	}
	const start = FIXED_NOW - (seconds + 60) * 1000;
	const large = {
		...base,
		summary: { ...base.summary, waitingSince: null },
		events: events.map(({ seconds: offset, ...event }, seq) => ({
			seq,
			timestamp: new Date(start + (offset as number) * 1000).toISOString(),
			...event
		}))
	} as unknown as SessionActivity;
	largeCache.set(count, large);
	return large;
}

/**
 * A working session the way a real one looks (owner's report, 2026-12-05):
 * three turns with long waits between them, most commands behind a
 * `cd <project> &&`, reads, searches, a web fetch, an MCP call, edits, a
 * failed test run fixed by a subagent. With its conversation's prompts, so
 * the turn headings have text. Served with the harness's `activityRich`.
 */
export const richActivity: { activity: SessionActivity; conversation: Conversation } = (() => {
	const P = '/Users/dev/sample-project';
	const events: Array<Record<string, unknown>> = [];
	const messages: Conversation['messages'] = [];
	// Seconds after the session's start; the turn's start is `t`.
	const start = FIXED_NOW - 16 * 3600_000;
	let t = 0;
	const stamp = (seconds: number) => new Date(start + (t + seconds) * 1000).toISOString();
	const wait = (from: number, minutes: number) => {
		events.push({ kind: 'wait', reason: 'input', timestamp: stamp(from), durationMs: minutes * 60_000, endedAt: stamp(from + minutes * 60) });
		t += from + minutes * 60;
	};
	let call = 0;
	const id = () => `rich-${(call += 1)}`;
	const turn = (prompt: string, body: Array<[number, Record<string, unknown>]>, end: number, cost: number) => {
		events.push({ kind: 'prompt', timestamp: stamp(0) });
		messages.push({ timestamp: stamp(0), messageType: 'User', content: prompt });
		for (const [offset, event] of body) events.push({ timestamp: stamp(offset), callId: id(), ...event });
		events.push({
			kind: 'turnEnd',
			timestamp: stamp(end),
			durationMs: end * 1000,
			cost: { cost, costAvailable: true, inputTokens: 1, cachedInputTokens: 0, cacheWriteTokens: 0, outputTokens: 1, reasoningOutputTokens: 0, totalTokens: 2 }
		});
	};
	const read = (path: string) => ({ kind: 'toolCall', tool: 'Read', target: `${P}/${path}`, durationMs: 120, status: 'ok' });
	const bash = (command: string, durationMs: number, status = 'ok') => ({ kind: 'command', tool: 'Bash', command: `cd ${P} && ${command}`, durationMs, status });

	turn('Add a README section on installing the CLI', [
		[4, read('README.md')],
		[5, read('docs/cli.md')],
		[6, read('package.json')],
		[12, { kind: 'toolCall', tool: 'Grep', target: 'c9watch install', durationMs: 300, status: 'ok' }],
		[30, { kind: 'fileEdit', tool: 'Edit', op: 'edit', path: `${P}/README.md`, status: 'ok' }],
		[45, bash('git diff --stat', 400)],
		[48, bash('git status --short', 300)]
	], 140, 0.84);
	wait(140, 14 * 60 + 12);
	turn('Tidy the hand-off notes, then run the tests to make sure nothing broke', [
		[3, read('HANDOFF.md')],
		[4, read('src/index.ts')],
		[4.5, read('src/auth/providers.ts')],
		[9, { kind: 'toolCall', tool: 'Grep', target: 'alfredStatus', durationMs: 200, status: 'ok' }],
		[20, { kind: 'toolCall', tool: 'WebFetch', target: 'https://docs.github.com/en/rest/issues', durationMs: 3100, status: 'ok' }],
		[40, { kind: 'toolCall', tool: 'mcp__notion__search', target: 'hand-off', durationMs: 2400, status: 'ok' }],
		[70, { kind: 'fileEdit', tool: 'Edit', op: 'edit', path: `${P}/HANDOFF.md`, status: 'ok' }],
		[90, bash('git status', 300)],
		[92, bash('git diff', 500)],
		[95, bash('git diff HANDOFF.md', 400)],
		[100, bash('pnpm test --filter auth', 172_000, 'error')],
		[280, { kind: 'subagent', agentType: 'general-purpose', description: 'Fix the failing auth test', durationMs: 220_000, status: 'ok' }],
		[505, bash('gh issue create --title "Flaky auth test"', 900, 'error')],
		[520, { kind: 'fileEdit', tool: 'Edit', op: 'edit', path: `${P}/src/auth/providers.test.ts`, status: 'ok' }],
		[530, bash('pnpm test --filter auth', 81_000)],
		[620, { kind: 'toolCall', tool: 'TodoWrite', durationMs: 50, status: 'ok' }]
	], 723, 6.12);
	wait(723, 31.5);
	turn('OK, commit it', [
		[2, bash('git add -A', 200)],
		[3, bash('git commit -m "docs: hand-off notes"', 900)],
		[6, bash('git log --oneline -1', 100)]
	], 72, 0.9);
	const key = `claudeCode:${sessions[0].id}`;
	const conversation = { ...conversations[sessions[0].id], messages };
	return {
		activity: {
			schema: 1,
			sessionKey: key,
			sessionId: sessions[0].id,
			provider: 'claudeCode',
			projectPath: P,
			summary: { turns: 3, filesChanged: [], fileEdits: 3, commands: 11, subagents: 1, toolCalls: 9, waits: 2, waitMs: 0, activeMs: 0 },
			events: events.map((event, seq) => ({ seq, ...event }))
		} as unknown as SessionActivity,
		conversation
	};
})();
