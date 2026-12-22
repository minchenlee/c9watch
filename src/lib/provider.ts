import type { Session, SessionProvider, SessionSurface } from './types';
import harnessRegistry from '../../src-tauri/core/src/harness/registry.json';

export type ProviderFilter = 'all' | SessionProvider;
export type SessionAction = 'open' | 'stop' | 'rename' | 'conversation';
/** `features` of a registry entry: what only some harnesses have. */
export type ProviderFeature = 'activity' | 'review';
type ProviderRecord = { provider?: SessionProvider | null };

/**
 * The providers, in display order, from the harness registry (roadmap M9: a
 * new provider is one entry there, not an edit here). `label` is the
 * uppercase badge text (`ProviderAdapter::badge_label`, as the macOS widget
 * shows it); `filterLabel` is the harness label used by the provider filter;
 * `shortLabel` is the tag of dense rows. `color` is the provider's colour on
 * badges, menu markers and dense-row tags; `fill` the same hue for charts.
 * Neither is ever a status colour (`scripts/test-provider-colors.mjs`).
 * `resumeCommand` holds `{id}` for the session id; null when none is known.
 */
export const PROVIDERS: ReadonlyArray<{ id: SessionProvider; label: string; filterLabel: string; shortLabel: string; color: string; fill: string; features: readonly string[]; resumeCommand: string | null }> =
	harnessRegistry.providers.map((entry) => ({
		id: entry.provider,
		label: entry.label.toUpperCase(),
		filterLabel: entry.label,
		shortLabel: entry.shortLabel,
		color: entry.color.text,
		fill: entry.color.fill,
		features: entry.features ?? [],
		resumeCommand: entry.resumeCommand ?? null
	}));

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

export function providerHas(provider: string, feature: ProviderFeature): boolean {
	return providerEntry(provider)?.features.includes(feature) ?? false;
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

/**
 * The provider's colour for text and outlines (badges, menu markers, dense
 * tags). `reported` sources have none: their name is free text.
 */
export function providerColor(provider: SessionProvider): string | null {
	return providerEntry(provider)?.color ?? null;
}

/** The provider's colour for chart fills; null for `reported`. */
export function providerFill(provider: SessionProvider): string | null {
	return providerEntry(provider)?.fill ?? null;
}

/** Short tag for dense rows; the full name goes in the tooltip. */
export function providerShortLabel(provider: SessionProvider): string {
	if (provider === REPORTED) return 'REP';
	return (providerEntry(provider) ?? PROVIDERS[0]).shortLabel;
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
