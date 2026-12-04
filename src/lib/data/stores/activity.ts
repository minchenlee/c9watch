/**
 * Activity timeline of the session whose expanded card is open.
 *
 * Extraction reads the session's whole transcript, so this store is careful
 * about when it asks:
 * - only while the store has a subscriber (the overlay's activity panel, which
 *   subscribes only while it can be seen) and an expanded card is open for a
 *   Claude Code or Codex session;
 * - once when the card opens (the panel needs it to know whether to show at
 *   all), then again only while refreshing is on (`setActivityRefresh`: the
 *   panel is open) and after the session's own update signal (`modified`,
 *   `messageCount`, `status`) has changed;
 * - never two reads at once, across sessions too: switching cards while a read
 *   runs waits for it, then reads only the card open at that point;
 * - at least `MIN_REFRESH_MS` between the end of one read and the start of
 *   the next, or ten times the length of the last read when that is longer
 *   (capped at `MAX_REFRESH_MS`), so a large transcript is read less often
 *   than a small one;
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
/** Re-read after session changes (the panel is open). The first read happens regardless. */
let refresh = false;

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
 * Turn re-reads after session changes on (the panel is open) or off. Turning
 * it on reads at once if the session changed since the last read, within the
 * usual pause.
 */
export function setActivityRefresh(enabled: boolean): void {
	if (refresh === enabled) return;
	refresh = enabled;
	if (!enabled) {
		clearTimer();
		return;
	}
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
	if (!first && !refresh) return;
	// A hidden window reads nothing; `visibilitychange` calls this again.
	if (hidden()) return;
	const pause = Math.min(MAX_REFRESH_MS, Math.max(MIN_REFRESH_MS, lastDuration * READ_COST_FACTOR));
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
