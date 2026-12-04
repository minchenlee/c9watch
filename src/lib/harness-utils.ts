/**
 * Harness health (roadmap M2): the words Settings › About and the Monitor
 * hint show for `c9watch doctor` and for sessions whose status c9watch cannot
 * tell. Pure, so the node tests can load it.
 */
import type { HarnessDoctorReport, HarnessHealth, HarnessState, Session, UnreadableSource } from './types';

/** The state column of Settings › About. */
export function harnessStateLabel(state: HarnessState): string {
	switch (state) {
		case 'verified': return 'Verified';
		case 'unverified': return 'Not verified';
		case 'unreadable': return 'Cannot read';
		case 'notInstalled': return 'Not installed';
		default: return 'Unknown';
	}
}

/** The verified versions as a range: `0.171.x` for a minor line. Empty
 * when no version is verified yet. */
export function verifiedRange(h: Pick<HarnessHealth, 'verifiedVersion' | 'verifiedLine'>): string {
	if (!h.verifiedVersion) return '';
	const parts = h.verifiedVersion.split('.');
	switch (h.verifiedLine) {
		case 'major': return `${parts[0]}.x`;
		case 'minor': return parts.length >= 2 ? `${parts[0]}.${parts[1]}.x` : h.verifiedVersion;
		default: return h.verifiedVersion;
	}
}

/** True when c9watch cannot tell this session's status. */
export function isStatusUncertain(session: Pick<Session, 'statusCertainty'>): boolean {
	return session.statusCertainty === 'uncertain';
}

/** Tooltip of an uncertain status. */
export function uncertainStatusTitle(session: Pick<Session, 'statusCertaintyReason'>): string {
	return `Status not understood: ${session.statusCertaintyReason ?? 'unknown reason'}`;
}

/**
 * The one Monitor line about harness health, or null. Names each installed
 * harness c9watch is not verified with, and each source it cannot read: the
 * live poll's `unreadableSources` first, then the doctor's. Only harnesses
 * the report marks `monitorHint` are named (not Cursor or OpenCode), so nothing is
 * named before the report arrives.
 */
export function harnessNotice(
	report: HarnessDoctorReport | null | undefined,
	unreadable: UnreadableSource[] | null | undefined
): string | null {
	const providers = (report?.providers ?? []).filter((h) => h.monitorHint !== false);
	const hinted = new Set<string>(providers.map((h) => h.provider));
	const reasons = new Map<string, string>();
	for (const source of unreadable ?? []) {
		if (hinted.has(source.provider) && !reasons.has(source.provider)) reasons.set(source.provider, source.reason);
	}
	for (const h of providers) {
		if (h.state === 'unreadable' && !reasons.has(h.provider)) {
			reasons.set(h.provider, h.reasons[0]?.message ?? `${h.label} could not be read.`);
		}
	}
	const unverified = providers
		.filter((h) => h.state === 'unverified' && !reasons.has(h.provider))
		.map((h) => (h.installedVersion ? `${h.label} ${h.installedVersion}` : h.label));
	const parts = [...reasons.values()];
	if (unverified.length) parts.push(`c9watch is not verified with ${unverified.join(', ')}: a status may be wrong.`);
	if (parts.length === 0) return null;
	return `${parts.join(' ')} See Settings › About & updates.`;
}
