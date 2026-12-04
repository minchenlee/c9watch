/**
 * Shared session display logic. Type-only imports (and the harness registry,
 * JSON data the node test loader inlines) keep this module pure, so
 * scripts/test-*.mjs can transpile and test it directly.
 */

import harnessRegistry from '../../src-tauri/core/src/harness/registry.json';
import type { AwayActivity, DetectionDiagnostics, HiddenClaudeSession, Session, SessionProvider, WaitingFor } from './types';

type SessionTitleFields = Pick<
	Session,
	'customTitle' | 'officialName' | 'codexTitle' | 'cursorTitle' | 'aiTitle' | 'summary' | 'firstPrompt'
>;

/**
 * Title shown on the session card, overlay header and popover. Empty strings
 * fall through to the next field; the raw `||` result is returned.
 */
export function sessionDisplayTitle(s: SessionTitleFields) {
	return s.customTitle || s.officialName || s.codexTitle || s.cursorTitle || s.aiTitle || s.summary || s.firstPrompt;
}

/** "Approval: Bash", "Question"... Tool arguments are never shown. */
export function waitingForLabel(waitingFor: WaitingFor | null | undefined): string | null {
	switch (waitingFor?.kind) {
		case 'approval':
			return `Approval: ${waitingFor.tool}`;
		case 'question':
			return 'Question';
		case 'attention':
			return 'Needs attention';
		case 'input':
			return 'Idle, your turn';
		default:
			return null;
	}
}

function count(n: number, singular: string, plural: string, atLeast: boolean): string | null {
	if (n <= 0) return null;
	return `${atLeast ? '≥ ' : ''}${n} ${n === 1 ? singular : plural}`;
}

/** One-line summary of what happened while away; "—" when the provider has no data. */
export function awayActivityLabel(activity: AwayActivity | null | undefined): string {
	if (!activity) return '—';
	const p = activity.partial;
	const parts = [
		count(activity.filesEdited, 'file edited', 'files edited', p),
		count(activity.commandsRun, 'command', 'commands', p),
		count(activity.subagentsCompleted, 'subagent done', 'subagents done', p),
		count(activity.toolCalls, 'tool call', 'tool calls', p)
	].filter((part): part is string => part !== null);
	return parts.length > 0 ? parts.join(' · ') : 'No activity';
}

/** Terse form for one-line rows: "4 files · 6 cmds · 2 agents"; null when there is nothing to say. */
export function awayActivityShortLabel(activity: AwayActivity | null | undefined): string | null {
	if (!activity) return null;
	const p = activity.partial;
	const parts = [
		count(activity.filesEdited, 'file', 'files', p),
		count(activity.commandsRun, 'cmd', 'cmds', p),
		count(activity.subagentsCompleted, 'agent', 'agents', p)
	].filter((part): part is string => part !== null);
	if (parts.length > 0) return parts.join(' · ');
	return count(activity.toolCalls, 'tool call', 'tool calls', p);
}

/**
 * Start of the "away" window: when the user last looked at this session
 * (overlay or FOCUS), else when the c9watch window last lost focus, else
 * when the session started.
 */
export function awaySinceMs(
	session: Pick<Session, 'startedAtMs'>,
	key: string,
	lastSeenAt: Record<string, number>,
	windowBlurAt: number | null
): number {
	return lastSeenAt[key] ?? windowBlurAt ?? session.startedAtMs ?? 0;
}

/**
 * One-line notice for Claude Code sessions that Claude Code keeps out of its
 * own registry (they run in an app another Claude session opened). `null`
 * when there are none, so the notice is not shown at all.
 */
export function hiddenSessionsSummary(hidden: HiddenClaudeSession[] | null | undefined): string | null {
	const count = hidden?.length ?? 0;
	if (count === 0) return null;
	const subject = count === 1 ? '1 Claude Code session is' : `${count} Claude Code sessions are`;
	const app = count === 1 ? 'it runs in an app' : 'they run in an app';
	return `${subject} hidden by Claude Code itself: ${app} that another Claude session opened. Quit that app and open it again from the Dock.`;
}

/**
 * The notice above a session list that may be out of date, or null. The poll
 * loop sets `sessionsStale` after detection fails several times in a row; the
 * cards stay, because the last good list beats an empty one.
 */
export function staleSessionsNotice(
	diag: Pick<DetectionDiagnostics, 'sessionsStale' | 'staleProviders'> | null | undefined
): string | null {
	if (diag?.sessionsStale) {
		return 'Session detection is failing. This list is the last one c9watch could read and may be out of date: sessions that ended can still show here.';
	}
	const names = (diag?.staleProviders ?? []).map(staleProviderName);
	if (names.length === 0) return null;
	const list = names.join(', ');
	return `${list} session detection is failing. The ${list} sessions here are the last ones c9watch could read and may be out of date: sessions that ended can still show here.`;
}

// The harness labels, read from the registry (JSON) rather than imported
// from provider.ts, so this module has no TypeScript import and the node
// tests can load it alone; then the reports-only providers (`reported`:
// a source with no adapter, known only from `c9watch report`).
const STALE_PROVIDER_NAMES: Record<SessionProvider, string> = {
	...Object.fromEntries(harnessRegistry.providers.map((entry) => [entry.provider, entry.label])),
	reported: 'Reported'
};
const staleProviderName = (provider: SessionProvider) => STALE_PROVIDER_NAMES[provider] ?? provider;

// A missing provider means Claude Code.
const sameProvider = (a: Session, b: Session) => (a.provider ?? 'claudeCode') === (b.provider ?? 'claudeCode');

/** Live agent-team teammates of `lead`: sessions whose link names it. */
export function teammatesOf(lead: Session, all: Session[]): Session[] {
	return all.filter((s) => s.teammate?.leadSessionId === lead.id && sameProvider(s, lead));
}

/** The lead session of a teammate, when it is live. */
export function leadOf(mate: Session, all: Session[]): Session | undefined {
	const leadId = mate.teammate?.leadSessionId;
	return leadId ? all.find((s) => s.id === leadId && sameProvider(s, mate)) : undefined;
}
