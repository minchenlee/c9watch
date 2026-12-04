import type { Session, SessionProvider, SessionSurface } from './types';

export type ProviderFilter = 'all' | SessionProvider;
export type SessionAction = 'open' | 'stop' | 'rename' | 'conversation';
type ProviderRecord = { provider?: SessionProvider | null };

/**
 * The single provider registry, in display order. `label` is the uppercase
 * badge text; `filterLabel` is the title-case name used by the provider filter.
 */
export const PROVIDERS = [
	{ id: 'claudeCode', label: 'CLAUDE CODE', filterLabel: 'Claude Code' },
	{ id: 'codex', label: 'CODEX', filterLabel: 'Codex' },
	{ id: 'cursor', label: 'CURSOR', filterLabel: 'Cursor' },
	{ id: 'pi', label: 'PI', filterLabel: 'Pi' },
	{ id: 'opencode', label: 'OPENCODE', filterLabel: 'OpenCode' }
] as const satisfies ReadonlyArray<{ id: SessionProvider; label: string; filterLabel: string }>;

/**
 * `reported`: sessions of a source with no adapter, known only from
 * `c9watch report`. Not in `PROVIDERS`, so it has no filter entry: those
 * cards show under "All providers" only.
 */
const REPORTED = 'reported' as const;
const KNOWN_PROVIDERS: readonly string[] = [...PROVIDERS.map((p) => p.id), REPORTED];
/** Badge text when a reported card has no usable source name. */
const REPORTED_LABEL = 'REPORTED';
export const ALL_PROVIDERS_LABEL = 'All providers';

export function isKnownProvider(value: unknown): value is SessionProvider {
	return typeof value === 'string' && KNOWN_PROVIDERS.includes(value);
}

function providerEntry(provider: string) {
	return PROVIDERS.find((p) => p.id === provider);
}

export function providerOf(record: ProviderRecord): SessionProvider {
	return isKnownProvider(record.provider) ? record.provider : 'claudeCode';
}

/** Build the identity used by maps and UI selection instead of raw IDs. */
export function providerSessionKey(provider: SessionProvider | undefined, id: string): string {
	const normalized = isKnownProvider(provider) ? provider : 'claudeCode';
	return `${normalized}:${id}`;
}

export function sessionKeyOf(session: Pick<Session, 'id' | 'provider' | 'sessionKey'>): string {
	// Derive the key from the canonical provider/id pair.  Do not trust a
	// stale or malformed serialized sessionKey: it is a compatibility field,
	// while provider + id is the identity boundary that prevents collisions.
	return providerSessionKey(providerOf(session), session.id);
}

export function providerLabel(provider: SessionProvider): string {
	if (provider === REPORTED) return REPORTED_LABEL;
	return (providerEntry(provider) ?? PROVIDERS[0]).label;
}

/**
 * The source name of a `reported` session, as the hook gave it, when it is
 * one `c9watch report` accepts (1-32 of a-z, 0-9, '-'); otherwise null.
 */
export function reportedSourceOf(record: { provider?: SessionProvider | null; reportedSource?: string | null }): string | null {
	if (record.provider !== REPORTED) return null;
	const source = record.reportedSource;
	return typeof source === 'string' && /^[a-z0-9-]{1,32}$/.test(source) ? source : null;
}

/** Short tag for dense rows; the full name goes in the tooltip. */
export function providerShortLabel(provider: SessionProvider): string {
	if (provider === 'codex') return 'CDX';
	if (provider === 'cursor') return 'CUR';
	if (provider === 'pi') return 'PI';
	if (provider === 'opencode') return 'OC';
	if (provider === REPORTED) return 'REP';
	return 'CC';
}

export function surfaceLabel(surface?: SessionSurface): string | null {
	if (!surface || surface === 'unknown' || surface === 'claudeCode' || surface === 'cursor') {
		return null;
	}
	return surface.toUpperCase();
}

export function matchesProvider(record: ProviderRecord, filter: ProviderFilter): boolean {
	return filter === 'all' || providerOf(record) === filter;
}

export function providerFilterLabel(filter: ProviderFilter): string {
	return providerEntry(filter)?.filterLabel ?? ALL_PROVIDERS_LABEL;
}

export function isHiddenInternalSession(session: Session): boolean {
	if (providerOf(session) !== 'codex') return false;
	if (session.agentKind === 'internal') return true;
	const kind = session.internalKind?.toLowerCase() ?? '';
	return kind.includes('guardian') || kind.includes('review');
}

export function isCodexSubagent(session: Session): boolean {
	const provider = providerOf(session);
	return (provider === 'codex' || provider === 'cursor' || provider === 'opencode') && session.agentKind === 'subagent' && !isHiddenInternalSession(session);
}

/**
 * A Codex subagent's approval wait that its parent's row also shows: the
 * Monitor nests the subagent inside the parent's card, and the backend
 * shows the subagent's reported wait on both rows. The parent counts as
 * needing attention for it; the subagent's row does not, so one prompt is
 * one item. With no parent listed, or a parent that does not show
 * NeedsAttention, the subagent's row counts (never none). Same rule as the
 * backend's `attention_shown_by_parent` (notifications, alerts).
 */
export function attentionShownByParent(session: Session, sessions: Session[]): boolean {
	const needsAttention = (s: Session) => (s.status as string) === 'NeedsAttention';
	if (providerOf(session) !== 'codex' || session.agentKind !== 'subagent') return false;
	if (!needsAttention(session)) return false;
	const parent = session.parentThreadId?.toLowerCase();
	if (!parent) return false;
	return sessions.some(
		(s) => providerOf(s) === 'codex' && s.id.toLowerCase() === parent && needsAttention(s)
	);
}

export interface CodexHierarchy {
	topLevelIds: Set<string>;
	subagentsByParent: Map<string, Session[]>;
}

/**
 * Flatten visible Codex/Cursor descendants beneath their nearest visible root.
 * If every referenced ancestor has expired or is missing, the highest
 * surviving subagent is promoted so no normal agent disappears from the UI.
 */
export function resolveCodexHierarchy(sessions: Session[]): CodexHierarchy {
	const byId = new Map(sessions.map((session) => [sessionKeyOf(session), session]));
	const topLevelIds = new Set(
		sessions
			.filter((session) => !isHiddenInternalSession(session) && !isCodexSubagent(session))
			.map((session) => sessionKeyOf(session))
	);
	const subagentsByParent = new Map<string, Session[]>();

	function nextExistingAncestor(session: Session): Session | null {
		for (const id of [session.parentThreadId, session.rootSessionId]) {
			if (!id || id === session.id) continue;
			const ancestor = byId.get(providerSessionKey(providerOf(session), id));
			if (ancestor) return ancestor;
		}
		return null;
	}

	for (const session of sessions) {
		if (!isCodexSubagent(session)) continue;

		let cursor = session;
		let anchor: Session = session;
		const visited = new Set([sessionKeyOf(session)]);
		while (true) {
			const ancestor = nextExistingAncestor(cursor);
			if (!ancestor || visited.has(sessionKeyOf(ancestor))) break;
			visited.add(sessionKeyOf(ancestor));
			if (!isHiddenInternalSession(ancestor) && !isCodexSubagent(ancestor)) {
				anchor = ancestor;
				break;
			}
			if (isCodexSubagent(ancestor)) anchor = ancestor;
			cursor = ancestor;
		}

		if (sessionKeyOf(anchor) === sessionKeyOf(session)) {
			topLevelIds.add(sessionKeyOf(session));
			continue;
		}
		const group = subagentsByParent.get(sessionKeyOf(anchor)) ?? [];
		group.push(session);
		subagentsByParent.set(sessionKeyOf(anchor), group);
	}

	return { topLevelIds, subagentsByParent };
}

export function canSessionAction(session: Session, action: SessionAction): boolean {
	const directCapability = {
		open: session.canOpen,
		stop: session.canStop,
		rename: session.canRename,
		conversation: undefined
	}[action];
	// A reported session has no conversation; its card opens the kept status.
	if (providerOf(session) === REPORTED) return action === 'conversation';
	if (typeof directCapability === 'boolean') return directCapability;

	if (providerOf(session) === 'claudeCode') return true;
	return action === 'conversation';
}

/** Exact native return requires a backend-declared tty mechanism. */
export function sessionReturnKind(session: Session): 'native' | 'project' | 'application' | 'conversation' {
	if (!canSessionAction(session, 'open')) return 'conversation';
	switch (session.openTarget) {
		case 'terminal': return 'native';
		case 'project': return 'project';
		case 'application': return 'application';
		default: return 'conversation';
	}
}
