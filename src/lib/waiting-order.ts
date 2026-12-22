import type { Session } from './types';

/**
 * The session the "next waiting" key opens: approvals and questions first,
 * then the ones that finished their turn, each in list order. It starts after
 * `currentKey` and wraps around. Null when no other session waits.
 */
export function nextWaiting<T extends Pick<Session, 'status'>>(
	sessions: readonly T[],
	currentKey: string | null,
	keyOf: (session: T) => string
): T | null {
	const waiting = [
		...sessions.filter((session) => session.status === 'NeedsAttention'),
		...sessions.filter((session) => session.status === 'WaitingForInput')
	];
	const at = currentKey === null ? -1 : waiting.findIndex((session) => keyOf(session) === currentKey);
	const next = waiting[(at + 1) % Math.max(waiting.length, 1)];
	return next && keyOf(next) !== currentKey ? next : null;
}
