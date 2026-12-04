/**
 * The local history index (M14): its status as the desktop app reports it,
 * the retention choices, and the text the Settings group and History show.
 *
 * The index keeps the session list, per-day cost and the activity summary of
 * sessions whose transcripts the harness deleted. It never keeps
 * conversation text. Only the desktop app has it: remote clients get `null`.
 */

import type { SessionActivity } from './types';
import { activitySummaryLabel, displayPath, formatActivityDuration } from './activity-utils';

/** `IndexStats` of the core crate (`c9watch index status --json`). */
export interface LocalIndexStats {
	path: string;
	schemaVersion: number;
	readOnly: boolean;
	sessions: number;
	goneSessions: number;
	sessionsWithActivity: number;
	costDays: number;
	oldestActivityMs: number | null;
	newestActivityMs: number | null;
	/** The database file plus its `-wal` file. */
	fileBytes: number;
	/** `null` = keep forever. */
	retentionDays: number | null;
	lastPruneMs: number | null;
	lastImportMs: number | null;
}

/** What `get_local_index_status` returns. */
export interface LocalIndexStatus {
	path: string;
	/** False until the first import creates the file. */
	exists: boolean;
	stats: LocalIndexStats | null;
	/** The retention in effect; `null` = keep forever. */
	retentionDays: number | null;
}

/** Used while there is no index file yet (the core default). */
export const DEFAULT_RETENTION_DAYS = 365;

export interface RetentionOption {
	/** `null` = keep forever. */
	days: number | null;
	label: string;
}

export const RETENTION_OPTIONS: readonly RetentionOption[] = [
	{ days: 90, label: '90 days' },
	{ days: 365, label: '1 year' },
	{ days: 730, label: '2 years' },
	{ days: null, label: 'Forever' }
];

/** The option for `days`, or `null` when it is not one of the choices. */
export function retentionOption(days: number | null | undefined): RetentionOption | null {
	const value = days === undefined ? DEFAULT_RETENTION_DAYS : days;
	return RETENTION_OPTIONS.find((option) => option.days === value) ?? null;
}

/** The retention as text; a value set elsewhere (the CLI) is shown as days. */
export function retentionLabel(days: number | null | undefined): string {
	const option = retentionOption(days);
	if (option) return option.label;
	return `${days} days`;
}

export function formatIndexSize(bytes: number | null | undefined): string {
	const n = typeof bytes === 'number' && Number.isFinite(bytes) && bytes > 0 ? bytes : 0;
	if (n < 1024) return `${n} B`;
	if (n < 1024 * 1024) return `${(n / 1024).toFixed(1)} KB`;
	return `${(n / (1024 * 1024)).toFixed(1)} MB`;
}

/** "128 sessions · 1.2 MB", or that there is no index yet. */
export function keptLabel(status: LocalIndexStatus | null | undefined): string {
	if (!status?.exists || !status.stats) return 'Nothing kept yet';
	const sessions = status.stats.sessions;
	return `${sessions} ${sessions === 1 ? 'session' : 'sessions'} · ${formatIndexSize(status.stats.fileBytes)}`;
}

/** Steps of the "Clear index" action: it asks once more before it clears. */
export type ClearStep = 'idle' | 'confirm' | 'clearing';
export type ClearEvent = 'request' | 'confirm' | 'cancel' | 'done';

export function nextClearStep(step: ClearStep, event: ClearEvent): ClearStep {
	switch (event) {
		case 'request':
			return step === 'idle' ? 'confirm' : step;
		case 'confirm':
			return step === 'confirm' ? 'clearing' : step;
		case 'cancel':
			return step === 'confirm' ? 'idle' : step;
		case 'done':
			return 'idle';
	}
}

/** The clear command runs only from the confirm step. */
export function clearConfirmed(step: ClearStep): boolean {
	return step === 'confirm';
}

// TODO(M14 WP2): `sourceGone` is being added to `HistoryEntry` in types.ts;
// use the field directly then and remove this narrow type.
type MaybeGone = { sourceGone?: boolean };

/**
 * True when History has this session only from the local index: its
 * transcript was deleted, so there is no conversation to open.
 */
export function isSourceGone(entry: object | null | undefined): boolean {
	return !!entry && (entry as MaybeGone).sourceGone === true;
}

export const SOURCE_GONE_BADGE = 'Transcript removed';

/** Files listed in the summary of a removed transcript; the rest are counted. */
export const GONE_FILES_SHOWN = 20;

export interface GoneSummary {
	rows: { label: string; value: string }[];
	/** Changed files, relative to the project where they are under it. */
	files: string[];
	/** Changed files not listed. */
	moreFiles: number;
	/** False when no activity summary was kept (or none could be read). */
	hasActivity: boolean;
}

/**
 * What the History overlay shows for a session whose transcript is gone:
 * the kept metadata and activity summary, never conversation text.
 */
export function goneSummary(
	entry: { project?: string | null; timestamp?: number | null },
	activity: SessionActivity | null | undefined,
	formatTime: (ms: number) => string = (ms) => new Date(ms).toLocaleString()
): GoneSummary {
	const rows: { label: string; value: string }[] = [];
	if (entry.project) rows.push({ label: 'Project', value: entry.project });
	if (typeof entry.timestamp === 'number' && entry.timestamp > 0) {
		rows.push({ label: 'Last active', value: formatTime(entry.timestamp) });
	}
	const summary = activity?.summary;
	if (!summary) return { rows, files: [], moreFiles: 0, hasActivity: false };
	rows.push({ label: 'Activity', value: activitySummaryLabel(summary) });
	if (summary.turns > 0) rows.push({ label: 'Turns', value: String(summary.turns) });
	const active = summary.activeMs > 0 ? formatActivityDuration(summary.activeMs) : '';
	if (active) rows.push({ label: 'Active time', value: active });
	const all = Array.isArray(summary.filesChanged) ? summary.filesChanged : [];
	const files = all.slice(0, GONE_FILES_SHOWN).map((path) => displayPath(path, activity?.projectPath ?? entry.project));
	return { rows, files, moreFiles: Math.max(0, all.length - files.length), hasActivity: true };
}
