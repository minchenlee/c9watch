/**
 * History "BY TREE": inside a project, the sessions that hang together
 * (a lead and the sessions it launched, messaged or spawned; `entry.tree`
 * from the local index) are drawn as a tree, like the Monitor's tree view,
 * and the rest follow under "On their own".
 */
import type { HistoryEntry } from './types';

export interface TreeRowMeta {
	/** 0 for a tree's top row and for sessions on their own. */
	depth: number;
	/** Connector drawn before a child: `├─` or `└─`, indented by depth. */
	connector: string | null;
	/** The last child of its parent. */
	last: boolean;
	/** Levels above this one whose trunk passes this row. */
	rails: number[];
	relation: string | null;
	inferred: boolean;
	/** On a tree's first row: its title row (`shown` of the tree's `size`
	 *  sessions are listed; fewer when a search hides some). */
	treeHeader: { shown: number; size: number; timestamp: number } | null;
	/** A session on its own here whose tree has other sessions a search
	 *  hides: how many sessions the tree has. */
	partOf: number | null;
	/** On the first session on its own after trees: how many there are. */
	ownHeader: number | null;
	/** Rows that get a number: tops of trees and sessions on their own. */
	numbered: boolean;
	/** The row's number, counting numbered rows only; null for children. */
	number: number | null;
}

const keyOf = (e: HistoryEntry) => `${e.provider}:${e.sessionId}`;

/**
 * `entries` (already sorted newest or oldest first) in tree order, with how
 * to draw each row.
 */
export function arrangeByTree(
	entries: HistoryEntry[],
	order: 'newest' | 'oldest'
): { entries: HistoryEntry[]; meta: Map<string, TreeRowMeta>; trees: number } {
	const byRoot = new Map<string, HistoryEntry[]>();
	const lone: HistoryEntry[] = [];
	for (const e of entries) {
		const root = e.tree && e.tree.size > 1 ? e.tree.root : null;
		if (!root) lone.push(e);
		else byRoot.set(root, [...(byRoot.get(root) ?? []), e]);
	}
	// A "tree" with one shown member (the others filtered out) is on its own.
	const partOf = new Map<string, number>();
	for (const [root, members] of [...byRoot]) {
		if (members.length < 2) {
			byRoot.delete(root);
			lone.push(...members);
			for (const m of members) partOf.set(keyOf(m), m.tree!.size);
		}
	}
	const newer = (a: number, b: number) => (order === 'newest' ? b - a : a - b);
	lone.sort((a, b) => newer(a.timestamp, b.timestamp));

	const out: HistoryEntry[] = [];
	const meta = new Map<string, TreeRowMeta>();
	const blocks = [...byRoot.values()].sort((a, b) =>
		newer(Math.max(...a.map((e) => e.timestamp)), Math.max(...b.map((e) => e.timestamp)))
	);
	for (const members of blocks) {
		const present = new Map(members.map((e) => [keyOf(e), e]));
		const children = new Map<string, HistoryEntry[]>();
		const tops: HistoryEntry[] = [];
		for (const e of members) {
			const parent = e.tree?.parent;
			if (parent && present.has(parent) && parent !== keyOf(e)) {
				children.set(parent, [...(children.get(parent) ?? []), e]);
			} else {
				tops.push(e);
			}
		}
		const rootKey = members[0].tree!.root;
		tops.sort((a, b) => Number(keyOf(b) === rootKey) - Number(keyOf(a) === rootKey) || a.timestamp - b.timestamp);
		for (const list of children.values()) list.sort((a, b) => a.timestamp - b.timestamp);
		const first = tops[0];
		const seen = new Set<string>();
		const walk = (e: HistoryEntry, depth: number, last: boolean, rails: number[]) => {
			const key = keyOf(e);
			if (seen.has(key)) return;
			seen.add(key);
			out.push(e);
			meta.set(key, {
				depth,
				connector: depth > 0 ? `${'   '.repeat(depth - 1)}${last ? '└─' : '├─'}` : null,
				last,
				rails,
				relation: depth > 0 ? (e.tree?.relation ?? null) : null,
				inferred: depth > 0 && !!e.tree?.inferred,
				treeHeader:
					e === first
						? {
								shown: members.length,
								size: Math.max(members.length, first.tree?.size ?? 0),
								timestamp: Math.max(...members.map((m) => m.timestamp))
							}
						: null,
				partOf: null,
				ownHeader: null,
				numbered: depth === 0,
				number: null
			});
			const kids = children.get(key) ?? [];
			const below = depth > 0 && !last ? [...rails, depth] : rails;
			kids.forEach((kid, i) => walk(kid, depth + 1, i === kids.length - 1, below));
		};
		// With the root shown, members whose parent a search hides hang under
		// it with no relation; without it, the tops stand side by side, so
		// no launch is drawn that did not happen.
		const rootShown = present.has(rootKey);
		tops.forEach((top, i) => {
			const nested = rootShown && i > 0;
			walk(top, nested ? 1 : 0, i === tops.length - 1, []);
			if (nested || !rootShown) {
				const m = meta.get(keyOf(top))!;
				m.relation = null;
				m.inferred = false;
			}
		});
	}
	lone.forEach((e, i) => {
		out.push(e);
		meta.set(keyOf(e), {
			depth: 0,
			connector: null,
			last: true,
			rails: [],
			relation: null,
			inferred: false,
			treeHeader: null,
			partOf: partOf.get(keyOf(e)) ?? null,
			ownHeader: i === 0 && blocks.length > 0 ? lone.length : null,
			numbered: true,
			number: null
		});
	});
	let n = 0;
	for (const e of out) {
		const m = meta.get(keyOf(e))!;
		if (m.numbered) m.number = ++n;
	}
	return { entries: out, meta, trees: blocks.length };
}

export interface TreeListRow<T> {
	item: T;
	/** 0 for a tree's top and for items in no tree. */
	depth: number;
	connector: string | null;
	/** The last child of its parent. */
	last: boolean;
	/** Levels above this one whose trunk passes this row. */
	rails: number[];
	/** On a tree's top: the tree's root key and how many of `items` it holds. */
	top: { root: string; count: number } | null;
	/** The tree's root key, for every member. */
	root: string | null;
}

/**
 * `items` in their order, each tree's members pulled together where its
 * first member stands: the top (the root, or the earliest member whose
 * parent is not listed) and the others under their parent by `time`.
 * A tree with one listed member stays a plain row.
 */
export function treeListRows<T>(
	items: T[],
	key: (item: T) => string,
	tree: (item: T) => { root: string; parent?: string | null } | null | undefined,
	time: (item: T) => number
): TreeListRow<T>[] {
	const byRoot = new Map<string, T[]>();
	for (const item of items) {
		const t = tree(item);
		if (t) byRoot.set(t.root, [...(byRoot.get(t.root) ?? []), item]);
	}
	const out: TreeListRow<T>[] = [];
	const done = new Set<string>();
	for (const item of items) {
		const t = tree(item);
		const members = t ? byRoot.get(t.root)! : null;
		if (!t || !members || members.length < 2) {
			out.push({ item, depth: 0, connector: null, last: true, rails: [], top: null, root: null });
			continue;
		}
		if (done.has(t.root)) continue;
		done.add(t.root);
		const present = new Map(members.map((m) => [key(m), m]));
		const children = new Map<string, T[]>();
		const tops: T[] = [];
		for (const m of members) {
			const parent = tree(m)?.parent;
			if (parent && present.has(parent) && parent !== key(m)) children.set(parent, [...(children.get(parent) ?? []), m]);
			else tops.push(m);
		}
		const byTime = (a: T, b: T) => time(a) - time(b);
		// The root itself leads; else the earliest top.
		tops.sort((a, b) => Number(key(b) === t.root) - Number(key(a) === t.root) || byTime(a, b));
		for (const list of children.values()) list.sort(byTime);
		const walk = (m: T, depth: number, last: boolean, first: boolean, rails: number[]) => {
			out.push({
				item: m,
				depth,
				connector: depth > 0 ? `${'  '.repeat(depth - 1)}${last ? '└' : '├'}` : null,
				last,
				rails,
				top: first ? { root: t.root, count: members.length } : null,
				root: t.root
			});
			const kids = children.get(key(m)) ?? [];
			const below = depth > 0 && !last ? [...rails, depth] : rails;
			kids.forEach((kid, i) => walk(kid, depth + 1, i === kids.length - 1, false, below));
		};
		tops.forEach((m, i) => walk(m, i === 0 ? 0 : 1, i === tops.length - 1, i === 0, []));
	}
	return out;
}
