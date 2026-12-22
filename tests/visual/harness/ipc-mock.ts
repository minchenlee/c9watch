/**
 * Test-only init script. Playwright injects the bundled form of this file
 * before any app code runs. It answers the real Tauri command names from the
 * recorded fixtures with `@tauri-apps/api/mocks`. Results enter through the
 * real data layer; Classic contains no test-only paths.
 *
 * Options come from `window.__C9_VISUAL__`, which an earlier init script sets.
 */
import { mockIPC, mockWindows } from '@tauri-apps/api/mocks';
import * as fx from '../classic/fixtures';
import { reviewActivity, reviewChanges, reviewConversation, reviewQueue, markReviewed, markManyReviewed } from '../classic/fixtures/review';
import { activity, activityConversations, longEditConversation, activitySubagents, largeActivity, richActivity } from '../classic/fixtures/activity';
import { harnessDoctor, harnessDoctorAttention, uncertainReason } from '../classic/fixtures/harness';
import { goneActivity, goneSessionId, historyWithGoneRow, localIndexStatus, retentionChange, retentionPreview } from '../classic/fixtures/local-index';
import { orchestrationHistory, orchestrationReviews, orchestrationSessions } from '../classic/fixtures/orchestration';
import { treeEndedLaunches, treeMessagePeers, treeSessions } from '../classic/fixtures/tree';
import { agentMessagesConversation, agentMessagesSessionId } from '../classic/fixtures/agent-messages';
import { getDemoFlagRules, saveDemoFlagRules } from '../../../src/lib/data/demo/flag-rules';
import type { DangerConfig } from '../../../src/lib/types';

export interface VisualOptions {
	/** Tauri window label: `main` or `popover`. */
	window?: 'main' | 'popover';
	/** `full` answers every fixture; `empty` has no live sessions;
	 * `scanning` never answers the first session list (first scan running). */
	sessions?: 'full' | 'empty' | 'scanning';
	/** Include model, effort, and an active turn start for the working Codex fixture. */
	monitorMetadata?: boolean;
	/** Serve the activity timeline fixture. Default: no session has activity. */
	activity?: boolean;
	/** Give the activity session a subagent too. */
	activitySubagents?: boolean;
	/** Replace the activity session's events with this many generated ones. */
	activityEvents?: number;
	/** Serve the realistic session (`richActivity`) and its prompts instead. */
	activityRich?: boolean;
	/** Mark one History row as kept only by the local index (transcript removed). */
	historyGone?: boolean;
	/** One old gone session joins the index between the retention preview
	 * and the first change, as an update running in between would add it. */
	retentionRace?: boolean;
	/** When set, `stop_session` rejects with this message. */
	stopError?: string | null;
	/** When set, `open_session` rejects with this message. */
	openError?: string | null;
	/** When set, `rename_session` rejects with this message. */
	renameError?: string | null;
	/** The approval session has one very long edit. */
	longEdit?: boolean;
	/** Conversation search finds every History session. */
	deepSearchAll?: boolean;
	/** Generated conversations of these lengths, by session id. */
	conversationLengths?: Record<string, number>;
	/** Each conversation read takes this much page time. */
	conversationDelayMs?: number;
	/** Add one session of a source with no adapter (`c9watch report`). */
	reportedSession?: boolean;
	/** `attention`: two unverified harnesses, and one Claude Code session
	 * whose status c9watch cannot tell (roadmap M2). */
	harness?: 'attention';
	/** Add a teammate and a Codex child thread for the tree view. */
	tree?: boolean;
	/** Serve a conversation with messages other agents sent (Herdr Core, teammates). */
	agentMessages?: boolean;
	/** Add sessions in git worktrees, and History rows that form a tree. */
	orchestration?: boolean;
	/** Serve the review queue fixture. Default: an empty queue. */
	review?: boolean;
}

declare global {
	interface Window {
		__C9_VISUAL__?: VisualOptions;
		/** Commands the harness has no fixture for. The tests assert it stays empty. */
		__C9_VISUAL_UNHANDLED__?: string[];
		/** How often the app called each command. */
		__C9_VISUAL_CALLS__?: Record<string, number>;
	}
}

const options: VisualOptions = window.__C9_VISUAL__ ?? {};
const live = options.sessions === 'empty' || options.sessions === 'scanning' ? [] : [
	...fx.sessions,
	...(options.reportedSession ? [fx.reportedSession] : []),
	...(options.tree ? treeSessions : []),
	...(options.orchestration ? orchestrationSessions : []),
].map((session) =>
	options.tree && (treeMessagePeers[session.id] || treeEndedLaunches[session.id]) ? {
		...session,
		...(treeMessagePeers[session.id] ? { messagePeers: treeMessagePeers[session.id] } : {}),
		...(treeEndedLaunches[session.id] ? { endedLaunches: treeEndedLaunches[session.id] } : {})
	} :
	options.monitorMetadata && session.id === 'codex-thread-0007' ? {
		...session,
		model: 'gpt-6.1-sol',
		reasoningEffort: 'high',
		turnStartedAtMs: fx.FIXED_NOW - 75_000
	} : options.harness === 'attention' && session.id === fx.longSessionId ? {
		...session,
		status: 'Connecting' as typeof session.status,
		statusCertainty: 'uncertain' as const,
		statusCertaintyReason: uncertainReason
	} : session
);
const unhandled: string[] = [];
/** `retentionRace`: an update added one old session at the first retention
 * change; it stays added for every later preview and change, as in the app. */
let retentionRaced = false;
window.__C9_VISUAL_UNHANDLED__ = unhandled;
const calls: Record<string, number> = {};
window.__C9_VISUAL_CALLS__ = calls;

type Args = Record<string, unknown> | undefined;

/** The fixture preview, with the session `retentionRace` added once it was. */
function currentRetentionPreview(days: number | null) {
	const removes = retentionPreview(days);
	if (!retentionRaced || removes.sessions === 0) return removes;
	return {
		sessions: removes.sessions + 1,
		goneSessions: removes.goneSessions + 1,
		digest: `${removes.digest}+race`
	};
}

function generatedConversation(sessionId: string, provider: unknown, length: number) {
	return {
		sessionId,
		provider,
		messages: Array.from({ length }, (_, i) => ({
			timestamp: '2026-01-01T00:00:00.000Z',
			messageType: i % 2 ? 'Assistant' : 'User',
			content: `message ${i + 1} of ${length}`
		}))
	};
}

function handle(cmd: string, args: Args): unknown {
	switch (cmd) {
		case 'get_sessions':
			return options.sessions === 'scanning' ? new Promise(() => {}) : live;
		case 'get_detection_diagnostics':
			return fx.diagnostics;
		case 'get_harness_doctor':
			return options.harness === 'attention' ? harnessDoctorAttention : harnessDoctor;
		case 'get_conversation': {
			const id = String(args?.sessionId);
			const length = options.conversationLengths?.[id];
			if (length !== undefined) {
				const conversation = generatedConversation(id, args?.provider, length);
				return new Promise((resolve) => setTimeout(() => resolve(conversation), options.conversationDelayMs ?? 0));
			}
			if (options.longEdit && id === longEditConversation.sessionId) return longEditConversation;
			if (options.agentMessages && id === agentMessagesSessionId) return agentMessagesConversation;
			if (options.activity && options.activityRich && richActivity.conversation.sessionId === id) return richActivity.conversation;
			if (options.activity && activityConversations[id]) return activityConversations[id];
			if (options.review) {
				const found = reviewConversation(id);
				if (found) return found;
			}
			return fx.conversations[id] ?? { sessionId: id, provider: args?.provider, messages: [] };
		}
		case 'get_away_activity': {
			const requests = (args?.requests ?? []) as { sessionKey: string }[];
			const out: Record<string, unknown> = {};
			for (const { sessionKey } of requests) {
				if (fx.awayActivity[sessionKey]) out[sessionKey] = fx.awayActivity[sessionKey];
			}
			return out;
		}
		case 'get_review_queue': {
			const queue = reviewQueue(options.review === true);
			if (!options.orchestration || !options.review) return queue;
			return { ...queue, toReview: [...orchestrationReviews(queue.toReview), ...queue.toReview] };
		}
		case 'get_session_changes':
			return options.review ? reviewChanges(String(args?.sessionId)) : null;
		case 'get_git_diff_tool':
			return null;
		case 'get_review_flag_rules':
			return getDemoFlagRules();
		case 'set_review_flag_rules':
			return saveDemoFlagRules(args?.config as DangerConfig);
		case 'open_in_editor':
			return 'VS Code';
		case 'open_diff_tool':
			return 'opendiff';
		case 'mark_session_reviewed':
			return markReviewed(String(args?.sessionId), String(args?.provider), args?.reviewed === true);
		case 'mark_sessions_reviewed':
			return markManyReviewed((args?.sessions ?? []) as { sessionId: string; provider: string }[]);
		case 'get_session_activity':
			if (options.review) {
				const found = reviewActivity(String(args?.sessionId), String(args?.provider));
				if (found) return found;
			}
			// A session without activity rejects in the app; the panel then shows nothing.
			if (!options.activity) throw 'No activity fixture';
			{
				const wanted = `${String(args?.provider)}:${String(args?.sessionId)}`;
				if (options.activityRich && wanted === richActivity.activity.sessionKey) return richActivity.activity;
				const found = activity[wanted] ?? null;
				return found && options.activityEvents ? largeActivity(found, options.activityEvents) : found;
			}
		case 'get_gone_session_activity':
			if (options.historyGone && args?.sessionId === goneSessionId) {
				const row = fx.history.find((entry) => entry.sessionId === goneSessionId);
				return { state: 'found', activity: goneActivity(row?.project ?? '') };
			}
			return { state: 'notKept' };
		case 'get_subagents':
			if (options.sessions === 'empty') return {};
			return options.activitySubagents ? { ...fx.subagents, ...activitySubagents } : fx.subagents;
		case 'get_session_tasks':
			return fx.tasks[String(args?.sessionId)] ?? [];
		case 'get_subagent_transcript':
			return { messages: [] };
		case 'get_session_history': {
			const rows = options.orchestration ? [...orchestrationHistory, ...fx.history] : fx.history;
			return options.historyGone ? historyWithGoneRow(rows) : rows;
		}
		case 'deep_search_sessions':
			return options.deepSearchAll
				? fx.history.map((entry) => ({ sessionId: entry.sessionId, provider: entry.provider, snippet: '…found in the conversation…' }))
				: [];
		case 'get_cost_data':
			return fx.cost;
		case 'get_memory_files':
			return fx.memory;
		case 'get_subscription_usage':
			return fx.subscriptionUsage;
		case 'get_notification_preferences':
		case 'save_notification_preferences':
			return fx.notificationPreferences;
		case 'opencode_connection_status':
			return fx.opencodeStatus;
		case 'get_remote_access':
		case 'set_remote_access':
			return fx.remoteAccess;
		case 'get_server_info':
			return fx.serverInfo;
		case 'preview_local_index_retention':
			return currentRetentionPreview((args?.days ?? null) as number | null);
		case 'set_local_index_retention': {
			const days = (args?.days ?? null) as number | null;
			if (options.retentionRace && retentionPreview(days).sessions > 0) retentionRaced = true;
			return retentionChange(currentRetentionPreview(days), String(args?.expectedDigest));
		}
		case 'get_local_index_status':
		case 'clear_local_index':
			return localIndexStatus;
		case 'get_debug_logs':
			return [];
		case 'get_build_channel':
			// `dev` skips the startup update check, so no update banner shows.
			return 'dev';
		case 'stop_session':
			if (options.stopError) throw options.stopError;
			return null;
		case 'open_session':
			if (options.openError) throw options.openError;
			return null;
		case 'rename_session':
			if (options.renameError) throw options.renameError;
			return null;
		case 'show_main_window':
		case 'reveal_in_file_manager':
		case 'test_native_notification':
			return null;
		case 'plugin:app|version':
			return fx.appVersion;
		case 'plugin:window|is_fullscreen':
			return false;
		case 'plugin:notification|is_permission_granted':
			return true;
		default:
			unhandled.push(cmd);
			return null;
	}
}

mockWindows(options.window ?? 'main');
mockIPC((cmd, args) => {
	calls[cmd] = (calls[cmd] ?? 0) + 1;
	return handle(cmd, args as Args);
}, { shouldMockEvents: true });
