/**
 * History index fixtures for the Classic visual harness (M14).
 *
 * The Settings group reads the status on mount, so every test gets it. The
 * `historyGone` option of the harness marks one History row as kept only by
 * the index; no committed baseline uses it yet.
 */
import type { HistoryEntry, SessionActivity } from '../../../../src/lib/types';
import { NOTHING_REMOVED, type LocalIndexStatus, type RetentionChange, type RetentionPreview } from '../../../../src/lib/local-index-utils';
import { history } from './index';

const PATH = '/Users/visual/Library/Application Support/com.minchenlee.c9watch/local-index.sqlite3';

export const localIndexStatus: LocalIndexStatus = {
	path: PATH,
	exists: true,
	unreadable: false,
	retentionDays: 365,
	stats: {
		path: PATH,
		schemaVersion: 1,
		readOnly: false,
		sessions: 214,
		goneSessions: 37,
		sessionsWithActivity: 180,
		costDays: 655,
		oldestActivityMs: null,
		newestActivityMs: null,
		fileBytes: 2_411_724,
		retentionDays: 365,
		lastPruneMs: null,
		lastImportMs: null
	}
};

/** What a retention of `days` would remove from the fixture index (1 year now). */
export function retentionPreview(days: number | null): RetentionPreview {
	return days === 90 ? { sessions: 121, goneSessions: 23, digest: 'fixture-90' } : { ...NOTHING_REMOVED };
}

/**
 * What `set_local_index_retention` answers when `removes` would go now and
 * the user confirmed the preview with `expectedDigest`: the app's rule
 * (nothing changes unless exactly those sessions would go). The fixture
 * status itself never changes.
 */
export function retentionChange(removes: RetentionPreview, expectedDigest: string): RetentionChange {
	const applied = removes.digest === expectedDigest;
	return { applied, removes, status: localIndexStatus };
}

/** The History row the `historyGone` option marks. */
export const goneSessionId = 'hist-0001';

/** History as the read path returns it with one transcript gone: no prompt. */
export function historyWithGoneRow(rows: HistoryEntry[] = history): HistoryEntry[] {
	return rows.map((entry) =>
		entry.sessionId === goneSessionId ? ({ ...entry, display: '', sourceGone: true } as HistoryEntry) : entry
	);
}

/** The kept activity summary of the gone row: no events. */
export function goneActivity(project: string): SessionActivity {
	return {
		schema: 1,
		sessionKey: `claudeCode:${goneSessionId}`,
		sessionId: goneSessionId,
		provider: 'claudeCode',
		projectPath: project,
		summary: {
			startedAt: '2026-01-01T09:00:00.000Z',
			endedAt: '2026-01-01T09:42:00.000Z',
			turns: 6,
			filesChanged: [`${project}/src/auth/session.ts`, `${project}/src/auth/oauth.ts`, `${project}/tests/auth.test.ts`],
			fileEdits: 9,
			commands: 14,
			subagents: 1,
			waits: 2,
			waitMs: 95_000,
			activeMs: 1_860_000,
			cost: { cost: 1.84, costAvailable: true, inputTokens: 120_000, cachedInputTokens: 900_000, cacheWriteTokens: 0, outputTokens: 21_000, reasoningOutputTokens: 0, totalTokens: 1_041_000 }
		},
		events: []
	};
}
