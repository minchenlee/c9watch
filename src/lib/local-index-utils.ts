/**
 * The local history index (M14): its status as the desktop app reports it,
 * the retention choices, and the text the Settings group and History show.
 *
 * The index keeps the session list, per-day cost and the activity summary of
 * sessions whose transcripts the harness deleted. It never keeps
 * conversation text. Only the desktop app has it: remote clients get `null`.
 */

import type { HistoryEntry, SessionActivity } from './types';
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
	/** A file is at the path but cannot be read as an index; it is left as it is. */
	unreadable: boolean;
	stats: LocalIndexStats | null;
	/** The retention in effect; `null` = keep forever. */
	retentionDays: number | null;
}

/** What `preview_local_index_retention` returns: what a change would remove now. */
export interface RetentionPreview {
	sessions: number;
	/** Of `sessions`, those whose transcript is gone: they cannot be restored. */
	goneSessions: number;
	/**
	 * Digest of the sessions themselves. The change sends it back and is
	 * applied only when it removes exactly these sessions.
	 */
	digest: string;
}

/**
 * What `set_local_index_retention` returns. `applied: false` means the
 * sessions that would go now are not the ones the user confirmed (another
 * update ran in between): nothing changed, and `removes` is the new preview
 * to ask about.
 */
export interface RetentionChange {
	applied: boolean;
	removes: RetentionPreview;
	status: LocalIndexStatus;
}

/** The digest of no sessions (SHA-256 of nothing), as the app computes it. */
export const NOTHING_REMOVED_DIGEST = 'e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855';

/** No sessions to remove. */
export const NOTHING_REMOVED: RetentionPreview = { sessions: 0, goneSessions: 0, digest: NOTHING_REMOVED_DIGEST };

/** Used while there is no index file yet (the core default). */
export const DEFAULT_RETENTION_DAYS = 365;

export interface RetentionOption {
	/** `null` = keep forever. */
	days: number | null;
	label: string;
	/** In a sentence: "older than {period}". */
	period: string;
}

export const RETENTION_OPTIONS: readonly RetentionOption[] = [
	{ days: 90, label: '90 days', period: '90 days' },
	{ days: 365, label: '1 year', period: '1 year' },
	{ days: 730, label: '2 years', period: '2 years' },
	{ days: null, label: 'Forever', period: 'forever' }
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

export const UNREADABLE_TEXT = 'The index file could not be read. c9watch left it untouched.';

/** The second line of a removal question, or `null` when nothing gone is removed. */
export function goneWarning(sessions: number, gone: number): string | null {
	if (!(gone > 0)) return null;
	if (sessions === 1) return 'It has no transcript and cannot be restored.';
	return `${gone} of them ${gone === 1 ? 'has' : 'have'} no transcript and cannot be restored.`;
}

export interface ConfirmText {
	question: string;
	warning: string | null;
}

/** The question before a retention change that removes sessions now. */
export function retentionConfirmText(days: number | null, preview: RetentionPreview): ConfirmText {
	const period = retentionOption(days)?.period ?? `${days} days`;
	const n = preview.sessions;
	return {
		question: `Remove ${n} ${n === 1 ? 'session' : 'sessions'} older than ${period}?`,
		warning: goneWarning(n, preview.goneSessions)
	};
}

/** The question before a clear. */
export function clearConfirmText(stats: Pick<LocalIndexStats, 'sessions' | 'goneSessions'> | null | undefined): ConfirmText {
	const n = stats?.sessions ?? 0;
	return {
		question: n === 1 ? 'Remove the 1 session from the index?' : `Remove all ${n} sessions from the index?`,
		warning: goneWarning(n, stats?.goneSessions ?? 0)
	};
}

/** Whether a retention choice must be confirmed first: it removes sessions now. */
export function retentionNeedsConfirm(preview: RetentionPreview | null | undefined): boolean {
	return !!preview && preview.sessions > 0;
}

/**
 * Steps of an action that removes sessions (Clear index, a shorter
 * retention): it asks once more before it runs.
 */
export type ConfirmStep = 'idle' | 'confirm' | 'running';
export type ConfirmEvent = 'request' | 'confirm' | 'cancel' | 'done' | 'changed';

export function nextConfirmStep(step: ConfirmStep, event: ConfirmEvent): ConfirmStep {
	switch (event) {
		case 'request':
			return step === 'idle' ? 'confirm' : step;
		case 'confirm':
			return step === 'confirm' ? 'running' : step;
		case 'cancel':
			return step === 'confirm' ? 'idle' : step;
		case 'done':
			return 'idle';
		case 'changed':
			// The counts changed under the running action: ask again.
			return step === 'running' ? 'confirm' : step;
	}
}

/**
 * After a retention change: `null` when it was applied, else the new
 * counts the user must confirm before anything is removed.
 */
export function retentionReask(change: RetentionChange): RetentionPreview | null {
	return change.applied ? null : change.removes;
}

/** The command runs only from the confirm step. */
export function confirmed(step: ConfirmStep): boolean {
	return step === 'confirm';
}

/**
 * True when History has this session only from the local index: its
 * transcript was removed, so there is no conversation to open.
 */
export function isSourceGone(entry: Pick<HistoryEntry, 'sourceGone'> | null | undefined): boolean {
	return entry?.sourceGone === true;
}

/**
 * What `get_gone_session_activity` returns: the kept summary, nothing kept,
 * or `unreadable` (the index or the stored summary could not be read).
 */
export type GoneActivity =
	| { state: 'found'; activity: SessionActivity }
	| { state: 'notKept' }
	| { state: 'unreadable'; reason: string };

export const SOURCE_GONE_BADGE = 'Transcript removed';
/** Shown instead of the prompt on a gone row: the index never keeps it. */
export const PROMPT_NOT_KEPT = 'Prompt not kept';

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
 * `formatTime` is the History list's own time text.
 */
export function goneSummary(
	entry: { project?: string | null; timestamp?: number | null },
	activity: SessionActivity | null | undefined,
	formatTime: (ms: number) => string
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
