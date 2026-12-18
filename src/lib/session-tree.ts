/**
 * Parent/child tree of live sessions for the Monitor's tree view.
 *
 * Same rules as `src-tauri/core/src/session/tree.rs` (`build_tree`), which
 * `c9watch tree` prints. `scripts/test-session-tree.mjs` runs this file on
 * the synthetic input of the Rust golden test, and on the hand-written
 * cases of `synthetic-tree/cases.json` that the Rust tests run too, so a
 * rule changed on one side only fails a test. Its only runtime import is
 * the harness registry (JSON), which the node test loader inlines, so the
 * test can still load it alone.
 *
 * Not mirrored: whether a running Claude Code subagent call is stale (the
 * parent's transcript moved past it; `stale` in `c9watch tree`). The app
 * is not sent that fact, so the Monitor shows such a call as running, as
 * the session cards do.
 */

import harnessRegistry from '../../src-tauri/core/src/harness/registry.json';

type Provider = string;
/** The provider keys of the harness registry, in display order. */
const PROVIDERS: readonly string[] = harnessRegistry.providers.map((entry) => entry.provider);

/** What the tree reads of a session (a `Session` has all of it). */
export interface TreeSessionInput {
	id: string;
	provider?: string;
	agentKind?: string;
	parentThreadId?: string | null;
	rootSessionId?: string | null;
	teammate?: { leadSessionId: string } | null;
	/** The session whose command started this session's process. */
	launchedBy?: { provider: string; sessionId: string; inferred?: boolean } | null;
	/** Sessions this Claude Code session started that are no longer live, newest first. */
	endedLaunches?: readonly TreeEndedInput[] | null;
}

/** What the tree reads of an ended launch (`EndedLaunch`). */
export interface TreeEndedInput {
	id: string;
}

/** What the tree reads of a Claude Code subagent (`SubagentInfo`). */
export interface TreeSubagentInput {
	id: string;
}

export type TreeRelation = 'subagent' | 'teammate' | 'thread' | 'launched';
export type TreeVia =
	| 'parentTranscript'
	| 'teammate.leadSessionId'
	| 'parentThreadId'
	| 'rootSessionId'
	| 'launchedBy'
	| 'derivedFrom';

/** The ended-launch type of a session type. */
type EndedOf<S> = S extends { endedLaunches?: readonly (infer E)[] | null } ? E : TreeEndedInput;

export type SessionTreeNode<S, A> =
	| {
			type: 'session';
			key: string;
			session: S;
			relation?: TreeRelation;
			via?: TreeVia;
			/** The `launched` link was matched by command, not recorded (`launchedBy.inferred`). */
			inferred?: boolean;
			/** For a root: the parent it records when that parent is not live. */
			missingParent?: string;
			children: SessionTreeNode<S, A>[];
	  }
	| {
			type: 'ended';
			key: string;
			/** The live Claude Code session that started it. */
			parent: S;
			ended: EndedOf<S>;
			relation: 'launched';
			via: 'derivedFrom';
			children: SessionTreeNode<S, A>[];
	  }
	| {
			type: 'subagent';
			key: string;
			/** The Claude Code session whose transcript holds the call. */
			parent: S;
			subagent: A;
			relation: 'subagent';
			via: 'parentTranscript';
			children: SessionTreeNode<S, A>[];
	  };

function providerOf(s: TreeSessionInput): Provider {
	return (PROVIDERS.includes(s.provider ?? '') ? s.provider : 'claudeCode') as Provider;
}

function keyOf(s: TreeSessionInput): string {
	return `${providerOf(s)}:${s.id}`;
}

/**
 * Code point order, which is the UTF-8 byte order Rust's `String` ordering
 * uses. Not `<` (UTF-16 code units: a character above U+FFFF would sort
 * before U+E000..U+FFFF) and not locale order.
 */
export function compareKeys(a: string, b: string): number {
	const n = Math.min(a.length, b.length);
	for (let i = 0; i < n; i++) {
		if (a.charCodeAt(i) !== b.charCodeAt(i)) {
			// The strings agree before `i`, so `i` starts a code point in both
			// (or is the low half of a pair whose high halves are equal).
			return a.codePointAt(i)! < b.codePointAt(i)! ? -1 : 1;
		}
	}
	return a.length === b.length ? 0 : a.length < b.length ? -1 : 1;
}

/** The parents a session records, best first; never itself. */
export function recordedParents(s: TreeSessionInput): { relation: TreeRelation; via: TreeVia; key: string }[] {
	const own = keyOf(s);
	const key = (id: string) => `${providerOf(s)}:${id}`;
	const out: { relation: TreeRelation; via: TreeVia; key: string }[] = [];
	if (s.teammate) out.push({ relation: 'teammate', via: 'teammate.leadSessionId', key: key(s.teammate.leadSessionId) });
	if (s.agentKind === 'subagent') {
		if (s.parentThreadId) out.push({ relation: 'thread', via: 'parentThreadId', key: key(s.parentThreadId) });
		if (s.rootSessionId) out.push({ relation: 'thread', via: 'rootSessionId', key: key(s.rootSessionId) });
	}
	if (s.launchedBy) out.push({ relation: 'launched', via: 'launchedBy', key: `${s.launchedBy.provider}:${s.launchedBy.sessionId}` });
	return out.filter((p) => p.key !== own && !p.key.endsWith(':'));
}

/**
 * The tree of `sessions`. `subagentsByParent` maps a Claude Code session key
 * (`claudeCode:<id>`) to its subagents, in transcript order.
 */
export function buildSessionTree<S extends TreeSessionInput, A extends TreeSubagentInput>(
	sessions: readonly S[],
	subagentsByParent: ReadonlyMap<string, readonly A[]> | Readonly<Record<string, readonly A[]>>
): SessionTreeNode<S, A>[] {
	const subagentsOf = (key: string): readonly A[] =>
		(subagentsByParent instanceof Map ? subagentsByParent.get(key) : (subagentsByParent as Record<string, readonly A[]>)[key]) ?? [];

	const index = new Map<string, number>();
	const keys: [string, number][] = [];
	sessions.forEach((s, i) => {
		if (s.agentKind === 'internal') return;
		const key = keyOf(s);
		if (index.has(key)) return;
		index.set(key, i);
		keys.push([key, i]);
	});
	keys.sort((a, b) => compareKeys(a[0], b[0]));

	const parent = new Map<number, { index: number; relation: TreeRelation; via: TreeVia }>();
	const missing = new Map<number, string>();
	for (const [, i] of keys) {
		const recorded = recordedParents(sessions[i]);
		const live = recorded.find((p) => index.has(p.key));
		if (live) parent.set(i, { index: index.get(live.key)!, relation: live.relation, via: live.via });
		else if (recorded.length > 0) missing.set(i, recorded[0].key);
	}

	// Cut cycles, smallest key first.
	for (const [, start] of keys) {
		const seen = new Set<number>();
		let cur = parent.get(start)?.index;
		while (cur !== undefined) {
			if (cur === start) {
				parent.delete(start);
				break;
			}
			if (seen.has(cur)) break;
			seen.add(cur);
			cur = parent.get(cur)?.index;
		}
	}

	const children = new Map<number, number[]>();
	for (const [, i] of keys) {
		const p = parent.get(i);
		if (p) children.set(p.index, [...(children.get(p.index) ?? []), i]);
	}
	const keyOfIndex = new Map(keys.map(([k, i]) => [i, k]));

	function node(i: number): SessionTreeNode<S, A> {
		const key = keyOfIndex.get(i)!;
		const session = sessions[i];
		const kids: SessionTreeNode<S, A>[] = (children.get(i) ?? []).map(node);
		if (providerOf(session) === 'claudeCode') {
			for (const ended of session.endedLaunches ?? []) {
				const endedKey = `claudeCode:${ended.id}`;
				if (index.has(endedKey)) continue;
				kids.push({ type: 'ended', key: endedKey, parent: session, ended: ended as EndedOf<S>, relation: 'launched', via: 'derivedFrom', children: [] });
			}
			for (const subagent of subagentsOf(key)) {
				kids.push({
					type: 'subagent',
					key: `${key}#${subagent.id}`,
					parent: session,
					subagent,
					relation: 'subagent',
					via: 'parentTranscript',
					children: []
				});
			}
		}
		const link = parent.get(i);
		const out: SessionTreeNode<S, A> = { type: 'session', key, session, children: kids };
		if (link) {
			out.relation = link.relation;
			out.via = link.via;
			if (link.via === 'launchedBy' && session.launchedBy?.inferred) out.inferred = true;
		} else if (missing.has(i)) {
			out.missingParent = missing.get(i);
		}
		return out;
	}

	return keys.filter(([, i]) => !parent.has(i)).map(([, i]) => node(i));
}
