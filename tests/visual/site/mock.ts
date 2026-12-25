/**
 * Runs after the Classic IPC mock (`../harness/ipc-mock.ts`) and answers the
 * commands below with the website's data. Every other command keeps the
 * Classic answer. `demo.mjs` changes a live session with
 * `window.__C9_SITE__.set(...)`.
 */
import type { Session } from '../../../src/lib/types';
import { getDemoReviewActivity, getDemoReviewConversation } from '../../../src/lib/data/demo/review';
import * as site from './fixtures';

type Args = Record<string, unknown> | undefined;
type Invoke = (cmd: string, args?: Args, options?: unknown) => Promise<unknown>;

const { many = false, fewTokens = false } = (window as unknown as { __C9_VISUAL__?: { many?: boolean; fewTokens?: boolean } }).__C9_VISUAL__ ?? {};
let live: Session[] = many ? site.manySessions : site.sessions;

const answers: Record<string, (args: Args) => unknown> = {
	get_sessions: () => live,
	get_conversation: (args) => {
		const id = String(args?.sessionId);
		return site.conversations[id] ?? getDemoReviewConversation(id) ?? { sessionId: id, provider: args?.provider, messages: [] };
	},
	get_session_activity: (args) => {
		const id = String(args?.sessionId);
		const found = site.activity[id] ?? getDemoReviewActivity(id, args?.provider as Parameters<typeof getDemoReviewActivity>[1]);
		if (!found) throw 'No activity';
		return found;
	},
	get_away_activity: () => site.away,
	get_subagents: () => site.subagents,
	get_session_tasks: (args) => site.tasks[String(args?.sessionId)] ?? [],
	get_session_history: () => site.history,
	deep_search_sessions: () => site.searchHits,
	get_cost_data: () => (fewTokens ? site.costFewTokens : site.cost),
	get_memory_files: () => site.memory,
	get_subscription_usage: () => site.usage
};

const internals = (window as unknown as { __TAURI_INTERNALS__: { invoke: Invoke } }).__TAURI_INTERNALS__;
const classic = internals.invoke;
internals.invoke = async (cmd, args, options) => (answers[cmd] ? answers[cmd](args) : classic(cmd, args, options));

(window as unknown as { __C9_SITE__: unknown }).__C9_SITE__ = {
	/** Merges `changes` into one live session and tells the app, as its poll does. */
	set: (id: string, changes: Partial<Session>) => {
		live = live.map((s) => (s.id === id ? { ...s, ...changes } : s));
		return internals.invoke('plugin:event|emit', { event: 'sessions-updated', payload: live });
	}
};
