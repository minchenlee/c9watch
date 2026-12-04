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
