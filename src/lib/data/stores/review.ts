/**
 * The REVIEW tab's queue, shared by the tab, its count in the tab bar and
 * the ▲ marks on Monitor cards and History rows. The desktop reads each
 * recent Claude Code and Codex session to build it, so it is read at
 * startup, every minute while the tab is open (every few minutes
 * otherwise), when the window gets focus and when the tab opens.
 */

import { derived, writable } from 'svelte/store';
import { getReviewQueue, markSessionReviewed, markSessionsReviewed } from '../../api';
import type { ReviewQueue, SessionReview } from '../../types';

/** `null` until read, and where the data source has no review (remote). */
export const reviewQueue = writable<ReviewQueue | null>(null);
export const reviewLoading = writable<boolean>(false);
export const reviewError = writable<string | null>(null);

/** Sessions whose last record is at most this old are listed. */
export const REVIEW_WINDOW_HOURS = 24;

/** A session to open in the REVIEW tab (a ▲ on Monitor or History). */
export const reviewRequest = writable<string | null>(null);

/** Opens `sessionKey`'s card in the REVIEW tab. */
export function requestReview(sessionKey: string): void {
	reviewRequest.set(sessionKey);
}

/** The flags of each session still to review, by session key. */
export interface ReviewMark {
	level: SessionReview['verdict']['level'];
	flags: number;
	title: string;
}
export const reviewMarks = derived(reviewQueue, ($queue) => {
	const marks = new Map<string, ReviewMark>();
	for (const review of $queue?.toReview ?? []) {
		if (review.flags.length === 0) continue;
		marks.set(review.sessionKey, {
			level: review.verdict.level,
			flags: review.flags.length,
			title: review.flags.map((flag) => flag.title).join('\n')
		});
	}
	return marks;
});

let inFlight: Promise<void> | null = null;
/** Bumped by every mark: a read that started before it is dropped, so it
 *  cannot undo the mark on screen. */
let version = 0;

export async function refreshReviewQueue(): Promise<void> {
	if (inFlight) return inFlight;
	reviewLoading.set(true);
	reviewError.set(null);
	const started = version;
	inFlight = (async () => {
		try {
			const queue = await getReviewQueue(REVIEW_WINDOW_HOURS);
			if (started === version) reviewQueue.set(queue);
		} catch (error) {
			reviewError.set(error instanceof Error ? error.message : String(error));
		} finally {
			reviewLoading.set(false);
			inFlight = null;
		}
	})();
	return inFlight;
}

/** Drops the queue (the data source changed) and reads it again. */
export async function resetReviewQueue(): Promise<void> {
	version++;
	reviewQueue.set(null);
	if (inFlight) await inFlight;
	return refreshReviewQueue();
}

const rank = (r: SessionReview) => (r.verdict.level === 'check' ? 0 : r.verdict.level === 'look' ? 1 : 2);
const byEnd = (a: SessionReview, b: SessionReview) => (b.endedAt ?? '').localeCompare(a.endedAt ?? '');
/** Flagged first (high, then medium), each newest first, as the desktop
 *  orders `toReview`. */
const byFlags = (a: SessionReview, b: SessionReview) => rank(a) - rank(b) || byEnd(a, b);

/** Marks `review` reviewed (or not), as of this card, and moves it between
 *  the two lists. */
export async function setReviewed(review: SessionReview, reviewed: boolean): Promise<SessionReview | null> {
	version++;
	const updated = await markSessionReviewed(review.sessionId, review.provider, reviewed, review.endedAt);
	if (!updated) return null;
	reviewQueue.update((queue) => {
		if (!queue) return queue;
		const others = (list: SessionReview[]) => list.filter((item) => item.sessionKey !== updated.sessionKey);
		// The answer omits `reviewedAt` once the mark is off, so it never
		// comes from the card that was passed in.
		const card = { ...review, ...updated, title: updated.title ?? review.title, reviewedAt: updated.reviewedAt };
		return card.reviewedAt
			? { ...queue, toReview: others(queue.toReview), reviewed: [card, ...others(queue.reviewed)].sort(byEnd) }
			: { ...queue, toReview: [card, ...others(queue.toReview)].sort(byFlags), reviewed: others(queue.reviewed) };
	});
	return updated;
}

/** Marks every session in `reviews` reviewed (as of these cards), then
 *  reads the queue again. Returns how many were marked. */
export async function setManyReviewed(reviews: SessionReview[]): Promise<number | null> {
	if (reviews.length === 0) return 0;
	version++;
	const marked = await markSessionsReviewed(
		reviews.map((review) => ({ sessionId: review.sessionId, provider: review.provider, endedAt: review.endedAt }))
	);
	if (marked === null) return null;
	const now = new Date().toISOString();
	const keys = new Set(reviews.map((review) => review.sessionKey));
	reviewQueue.update((queue) => {
		if (!queue) return queue;
		const moved = queue.toReview.filter((item) => keys.has(item.sessionKey)).map((item) => ({ ...item, reviewedAt: now }));
		return {
			...queue,
			toReview: queue.toReview.filter((item) => !keys.has(item.sessionKey)),
			reviewed: [...moved, ...queue.reviewed].sort(byEnd)
		};
	});
	return marked;
}
