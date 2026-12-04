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
import { activity, activityConversations, activitySubagents, largeActivity } from '../classic/fixtures/activity';

export interface VisualOptions {
	/** Tauri window label: `main` or `popover`. */
	window?: 'main' | 'popover';
	/** `full` answers every fixture; `empty` has no live sessions. */
	sessions?: 'full' | 'empty';
	/** Include model, effort, and an active turn start for the working Codex fixture. */
	monitorMetadata?: boolean;
	/** Serve the activity timeline fixture. Default: no session has activity. */
	activity?: boolean;
	/** Give the activity session a subagent too. */
	activitySubagents?: boolean;
	/** Replace the activity session's events with this many generated ones. */
	activityEvents?: number;
	/** When set, `stop_session` rejects with this message. */
	stopError?: string | null;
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
const live = options.sessions === 'empty' ? [] : fx.sessions.map((session) =>
	options.monitorMetadata && session.id === 'codex-thread-0007' ? {
		...session,
		model: 'gpt-6.1-sol',
		reasoningEffort: 'high',
		turnStartedAtMs: fx.FIXED_NOW - 75_000
	} : session
);
const unhandled: string[] = [];
window.__C9_VISUAL_UNHANDLED__ = unhandled;
const calls: Record<string, number> = {};
window.__C9_VISUAL_CALLS__ = calls;

type Args = Record<string, unknown> | undefined;

function handle(cmd: string, args: Args): unknown {
	switch (cmd) {
		case 'get_sessions':
			return live;
		case 'get_detection_diagnostics':
			return fx.diagnostics;
		case 'get_conversation': {
			const id = String(args?.sessionId);
			if (options.activity && activityConversations[id]) return activityConversations[id];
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
		case 'get_session_activity':
			// A session without activity rejects in the app; the panel then shows nothing.
			if (!options.activity) throw 'No activity fixture';
			{
				const found = activity[`${String(args?.provider)}:${String(args?.sessionId)}`] ?? null;
				return found && options.activityEvents ? largeActivity(found, options.activityEvents) : found;
			}
		case 'get_subagents':
			if (options.sessions === 'empty') return {};
			return options.activitySubagents ? { ...fx.subagents, ...activitySubagents } : fx.subagents;
		case 'get_session_tasks':
			return fx.tasks[String(args?.sessionId)] ?? [];
		case 'get_subagent_transcript':
			return { messages: [] };
		case 'get_session_history':
			return fx.history;
		case 'deep_search_sessions':
			return [];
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
		case 'get_debug_logs':
			return [];
		case 'get_build_channel':
			// `dev` skips the startup update check, so no update banner shows.
			return 'dev';
		case 'stop_session':
			if (options.stopError) throw options.stopError;
			return null;
		case 'open_session':
		case 'rename_session':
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
