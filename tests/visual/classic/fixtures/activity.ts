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
