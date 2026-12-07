/**
 * The REVIEW tab's queue, shared by the tab and its count in the tab bar.
 * The desktop reads each recent Claude Code and Codex session to build it,
 * so it is read at startup, every few minutes, and when the tab opens.
 */

import { writable } from 'svelte/store';
import { getReviewQueue, markSessionReviewed } from '../../api';
import type { ReviewQueue, SessionReview } from '../../types';

/** `null` until read, and where the data source has no review (remote). */
export const reviewQueue = writable<ReviewQueue | null>(null);
export const reviewLoading = writable<boolean>(false);
export const reviewError = writable<string | null>(null);

/** Sessions whose last record is at most this old are listed. */
export const REVIEW_WINDOW_HOURS = 24;

let inFlight: Promise<void> | null = null;

export async function refreshReviewQueue(): Promise<void> {
	if (inFlight) return inFlight;
	reviewLoading.set(true);
	reviewError.set(null);
	inFlight = (async () => {
		try {
			reviewQueue.set(await getReviewQueue(REVIEW_WINDOW_HOURS));
		} catch (error) {
			reviewError.set(error instanceof Error ? error.message : String(error));
		} finally {
			reviewLoading.set(false);
			inFlight = null;
		}
	})();
	return inFlight;
}

/** Marks `review` reviewed (or not) and moves it between the two lists. */
export async function setReviewed(review: SessionReview, reviewed: boolean): Promise<SessionReview | null> {
	const updated = await markSessionReviewed(review.sessionId, review.provider, reviewed);
	if (!updated) return null;
	reviewQueue.update((queue) => {
		if (!queue) return queue;
		const others = (list: SessionReview[]) => list.filter((item) => item.sessionKey !== updated.sessionKey);
		const card = { ...review, ...updated, title: updated.title ?? review.title };
		const byEnd = (a: SessionReview, b: SessionReview) => (b.endedAt ?? '').localeCompare(a.endedAt ?? '');
		return card.reviewedAt
			? { ...queue, toReview: others(queue.toReview), reviewed: [card, ...others(queue.reviewed)].sort(byEnd) }
			: { ...queue, toReview: [card, ...others(queue.toReview)].sort(byEnd), reviewed: others(queue.reviewed) };
	});
	return updated;
}
