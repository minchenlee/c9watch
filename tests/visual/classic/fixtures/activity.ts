/**
 * Activity timeline fixture for the Classic visual harness.
 *
 * Only the `activity` option of the harness serves it; every other test gets
 * "no activity". The events are the committed sample (fixed times), given to
 * the approval session. It lives in its own file because it imports JSON,
 * which the node tests that load `index.ts` do not resolve.
 */
import type { SessionActivity } from '../../../../src/lib/types';
import activitySample from '../../../../src/lib/data/samples/activity-timeline.sample.json';
import { sessions } from './index';

/** Keyed by provider-scoped key. */
export const activity: Record<string, SessionActivity> = {
	[`claudeCode:${sessions[0].id}`]: {
		...(activitySample as unknown as SessionActivity),
		sessionKey: `claudeCode:${sessions[0].id}`,
		sessionId: sessions[0].id
	}
};
