/**
 * REVIEW tab fixture for the Classic visual harness: the app's demo review
 * sessions (made up, `src/lib/data/demo/review.ts`). Their times are relative
 * to `Date.now()`, which the harness fixes, so they are the same every run.
 * Without the `review` option the queue is empty.
 */
import type { Conversation, ReviewQueue, SessionActivity, SessionChanges, SessionProvider, SessionReview } from '../../../../src/lib/types';
import { getDemoReviewActivity, getDemoReviewChanges, getDemoReviewConversation, getDemoReviewQueue, markDemoManyReviewed, markDemoReviewed } from '../../../../src/lib/data/demo/review';

export function reviewQueue(full: boolean): ReviewQueue {
	if (full) return getDemoReviewQueue();
	return { schema: 1, since: new Date(Date.now() - 24 * 3_600_000).toISOString(), toReview: [], reviewed: [] };
}

export function markReviewed(sessionId: string, provider: string, reviewed: boolean): SessionReview | null {
	return markDemoReviewed(sessionId, provider as SessionProvider, reviewed);
}

export function reviewActivity(sessionId: string, provider: string): SessionActivity | null {
	return getDemoReviewActivity(sessionId, provider as SessionProvider);
}

export function markManyReviewed(sessions: { sessionId: string; provider: string }[]): number {
	return markDemoManyReviewed(sessions.map((s) => ({ sessionId: s.sessionId, provider: s.provider as SessionProvider })));
}

export function reviewConversation(sessionId: string): Conversation | null {
	return getDemoReviewConversation(sessionId);
}

export function reviewChanges(sessionId: string): SessionChanges | null {
	return getDemoReviewChanges(sessionId);
}
