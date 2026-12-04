/**
 * Activity timeline of the session whose expanded card is open.
 *
 * Extraction reads the session's whole transcript, so this store is careful
 * about when it asks:
 * - only while the store has a subscriber (the expanded card, which
 *   subscribes only while its side column can be seen) and an expanded card
 *   is open for a Claude Code or Codex session;
 * - once when the card opens, then again only while refreshing is on
 *   (`setActivityRefresh`) and after the session's own update signal
 *   (`modified`, `messageCount`, `status`) has changed. The card asks for
 *   `fast` refreshes while its tool rows are shown (they carry the facts),
 *   `slow` ones while only the summary panel is open, and none otherwise;
 * - never two reads at once, across sessions too: switching cards while a read
 *   runs waits for it, then reads only the card open at that point;
 * - at least `MIN_REFRESH_MS` between the end of one read and the start of
 *   the next, or ten times the length of the last read when that is longer
 *   (capped at `MAX_REFRESH_MS`), so a large transcript is read less often
 *   than a small one; `slow` refreshes wait at least `SLOW_REFRESH_MS`;
 * - not while the window is hidden; a read that came due then starts when the
 *   window is shown again.
 * There is no timer-driven polling: an idle session is read once.
 *
 * The value is dropped when the card closes or changes, and a response that
 * arrives after that is ignored.
 */

import { writable, get } from 'svelte/store';
import { getSessionActivity } from '../api';
import { sessions, expandedSessionId } from './sessions';
import { providerOf, sessionKeyOf } from '../../provider';
import { supportsActivity } from '../../activity-utils';
import type { SessionActivity, SessionProvider } from '../../types';

export const MIN_REFRESH_MS = 5_000;
export const MAX_REFRESH_MS = 60_000;
/** The least pause before a `slow` refresh (only the summary is shown). */
export const SLOW_REFRESH_MS = 30_000;

/** How the open card wants the activity refreshed after the session changed. */
export type ActivityRefresh = 'off' | 'slow' | 'fast';

/**
 * The refresh the expanded card asks for: none in the narrow layout (the
 * activity is not shown there), `fast` while the tool rows (which carry the
 * facts) or the horizontal timeline (the visible view) are shown, `slow`
 * while only the summary panel is open, none while it is collapsed. With no
 * panel yet (no events), a working session gets `slow` refreshes so the
 * panel appears once events arrive; others none.
 */
export function activityRefreshFor(view: {
	narrow: boolean;
	showTools: boolean;
	panelShown: boolean;
	panelCollapsed: boolean;
	working: boolean;
	/** The Timeline view is the card's visible view. */
	timelineOpen?: boolean;
}): ActivityRefresh {
	if (view.narrow) return 'off';
	if (view.showTools || view.timelineOpen === true) return 'fast';
	if (view.panelShown) return view.panelCollapsed ? 'off' : 'slow';
	return view.working ? 'slow' : 'off';
}
/** The pause before the next read is at least this many times the last read. */
const READ_COST_FACTOR = 10;

export interface SessionActivityState {
	/** `provider:id` of the session the activity belongs to. */
	sessionKey: string;
	activity: SessionActivity;
}

interface Target {
	key: string;
	id: string;
	provider: SessionProvider;
}

let target: Target | null = null;
/** The open session's latest update signal. */
let signal = '';
/** The signal the last finished read was started for. */
let fetchedSignal: string | null = null;
/** When the last read of the current target ended, and how long it took. */
let lastEnd = 0;
let lastDuration = 0;
/** A read is running, for any target. Not cleared when the target changes. */
let inFlight = false;
let timer: ReturnType<typeof setTimeout> | null = null;
/** Bumped whenever the target changes; a read from an older one is stale. */
let generation = 0;
/** Re-reads after session changes. The first read happens regardless. */
let refresh: ActivityRefresh = 'off';

/**
 * Activity of the open expanded card's session, or `null`: no card, a
 * provider without activity, a data source that does not serve it (remote),
 * no records, or a failed first read.
 */
export const sessionActivity = writable<SessionActivityState | null>(null, () => {
	const unsubscribers = [expandedSessionId.subscribe(sync), sessions.subscribe(sync)];
	const hasDocument = typeof document !== 'undefined' && typeof document.addEventListener === 'function';
	if (hasDocument) document.addEventListener('visibilitychange', schedule);
	return () => {
		for (const unsubscribe of unsubscribers) unsubscribe();
		if (hasDocument) document.removeEventListener('visibilitychange', schedule);
		reset();
	};
});

/**
 * Set how re-reads after session changes happen: `fast` (the usual pause),
 * `slow` (at least `SLOW_REFRESH_MS`), or `off`. A pending re-read is
 * planned again with the new pause; it starts at once if that pause is over.
 */
export function setActivityRefresh(mode: ActivityRefresh): void {
	if (refresh === mode) return;
	refresh = mode;
	clearTimer();
	schedule();
}

function clearTimer(): void {
	if (timer !== null) clearTimeout(timer);
	timer = null;
}

function reset(): void {
	generation += 1;
	target = null;
	signal = '';
	fetchedSignal = null;
	lastEnd = 0;
	lastDuration = 0;
	// `inFlight` stays: the old read still runs, and nothing starts beside it.
	clearTimer();
	sessionActivity.set(null);
}

function sync(): void {
	const key = get(expandedSessionId);
	const session = key ? get(sessions).find((candidate) => sessionKeyOf(candidate) === key) : undefined;
	const provider = session ? providerOf(session) : null;
	if (!session || !key || !provider || !supportsActivity(provider)) {
		if (target) reset();
		return;
	}
	if (target?.key !== key) {
		reset();
		target = { key, id: session.id, provider };
	}
	signal = `${session.modified}|${session.messageCount}|${session.status}`;
	schedule();
}

function hidden(): boolean {
	return typeof document !== 'undefined' && document.hidden === true;
}

function schedule(): void {
	if (!target || inFlight || timer !== null || signal === fetchedSignal) return;
	const first = fetchedSignal === null;
	if (!first && refresh === 'off') return;
	// A hidden window reads nothing; `visibilitychange` calls this again.
	if (hidden()) return;
	const usual = Math.min(MAX_REFRESH_MS, Math.max(MIN_REFRESH_MS, lastDuration * READ_COST_FACTOR));
	const pause = refresh === 'slow' ? Math.max(SLOW_REFRESH_MS, usual) : usual;
	const wait = first ? 0 : lastEnd + pause - Date.now();
	if (wait <= 0) {
		void load();
	} else {
		timer = setTimeout(() => {
			timer = null;
			schedule();
		}, wait);
	}
}

async function load(): Promise<void> {
	if (!target || inFlight) return;
	const { key, id, provider } = target;
	const startedFor = generation;
	const requestedSignal = signal;
	inFlight = true;
	const start = Date.now();
	let result: SessionActivity | null | undefined;
	try {
		result = await getSessionActivity(id, provider);
	} catch {
		// Records missing or unreadable. A failed first read shows nothing; a
		// failed refresh keeps what the panel already shows.
		result = undefined;
	}
	inFlight = false;
	if (startedFor === generation) {
		lastEnd = Date.now();
		lastDuration = lastEnd - start;
		fetchedSignal = requestedSignal;
		if (result !== undefined) {
			sessionActivity.set(result ? { sessionKey: key, activity: result } : null);
		}
	}
	// The same session's next read, or the first read of the card opened while
	// this one ran.
	schedule();
}
