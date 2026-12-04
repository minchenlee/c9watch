/**
 * Parent/child tree of live sessions for the Monitor's tree view.
 *
 * Same rules as `src-tauri/core/src/session/tree.rs` (`build_tree`), which
 * `c9watch tree` prints. `scripts/test-session-tree.mjs` runs this file on
 * the synthetic input of the Rust test and compares the two trees, so a rule
 * changed on one side only fails that test. Self-contained: no runtime
 * imports, so the node test can load it alone.
 */

type Provider = 'claudeCode' | 'codex' | 'cursor' | 'pi' | 'opencode';
const PROVIDERS: readonly string[] = ['claudeCode', 'codex', 'cursor', 'pi', 'opencode'];

/** What the tree reads of a session (a `Session` has all of it). */
export interface TreeSessionInput {
	id: string;
	provider?: string;
	agentKind?: string;
	parentThreadId?: string | null;
	rootSessionId?: string | null;
	teammate?: { leadSessionId: string } | null;
}

/** What the tree reads of a Claude Code subagent (`SubagentInfo`). */
export interface TreeSubagentInput {
	id: string;
}

export type TreeRelation = 'subagent' | 'teammate' | 'thread';
export type TreeVia = 'parentTranscript' | 'teammate.leadSessionId' | 'parentThreadId' | 'rootSessionId';

export type SessionTreeNode<S, A> =
	| {
			type: 'session';
			key: string;
			session: S;
			relation?: TreeRelation;
			via?: TreeVia;
			/** For a root: the parent it records when that parent is not live. */
			missingParent?: string;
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

/** Byte order for ASCII keys, like Rust's `String` ordering (not locale order). */
function compareKeys(a: string, b: string): number {
	return a < b ? -1 : a > b ? 1 : 0;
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
		} else if (missing.has(i)) {
			out.missingParent = missing.get(i);
		}
		return out;
	}

	return keys.filter(([, i]) => !parent.has(i)).map(([, i]) => node(i));
}

/** One row per node, depth first, for a flat list with indentation. */
export interface SessionTreeRow<S, A> {
	node: SessionTreeNode<S, A>;
	depth: number;
	/** Whether this is the last child of its parent (for the connector glyph). */
	last: boolean;
}

export function flattenSessionTree<S, A>(roots: readonly SessionTreeNode<S, A>[]): SessionTreeRow<S, A>[] {
	const rows: SessionTreeRow<S, A>[] = [];
	const walk = (nodes: readonly SessionTreeNode<S, A>[], depth: number) => {
		nodes.forEach((node, i) => {
			rows.push({ node, depth, last: i === nodes.length - 1 });
			walk(node.children, depth + 1);
		});
	};
	walk(roots, 0);
	return rows;
}
