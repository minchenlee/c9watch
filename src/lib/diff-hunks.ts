/**
 * Line diffs as hunks with line numbers, for the REVIEW tab's Changes view:
 * the hunks of one recorded edit (old and new text), and the demo's
 * made-up session diffs. The desktop's own diffs come from git.
 */
import type { DiffHunk, FileChange } from './types';

type Line = DiffHunk['lines'][number];

/** The lines of `before` → `after`, every line kept (LCS). */
export function diffAll(before: string, after: string): Line[] {
	const a = before === '' ? [] : before.replace(/\n$/, '').split('\n');
	const b = after === '' ? [] : after.replace(/\n$/, '').split('\n');
	// Common head and tail first: most edits touch a few lines.
	let head = 0;
	while (head < a.length && head < b.length && a[head] === b[head]) head++;
	let tail = 0;
	while (tail < a.length - head && tail < b.length - head && a[a.length - 1 - tail] === b[b.length - 1 - tail]) tail++;
	const midA = a.slice(head, a.length - tail);
	const midB = b.slice(head, b.length - tail);
	const out: Line[] = [];
	let o = 1;
	let n = 1;
	const ctx = (text: string) => out.push({ kind: 'ctx', text, old: o++, new: n++ });
	a.slice(0, head).forEach(ctx);
	if (midA.length * midB.length > 4_000_000) {
		// Too large for a table: all removed, then all added.
		for (const text of midA) out.push({ kind: 'del', text, old: o++ });
		for (const text of midB) out.push({ kind: 'add', text, new: n++ });
	} else {
		const rows = midA.length + 1;
		const cols = midB.length + 1;
		const table = new Uint32Array(rows * cols);
		for (let i = midA.length - 1; i >= 0; i--) {
			for (let j = midB.length - 1; j >= 0; j--) {
				table[i * cols + j] = midA[i] === midB[j] ? table[(i + 1) * cols + j + 1] + 1 : Math.max(table[(i + 1) * cols + j], table[i * cols + j + 1]);
			}
		}
		let i = 0;
		let j = 0;
		while (i < midA.length || j < midB.length) {
			if (i < midA.length && j < midB.length && midA[i] === midB[j]) {
				ctx(midA[i]);
				i++;
				j++;
			} else if (j < midB.length && (i === midA.length || table[i * cols + j + 1] >= table[(i + 1) * cols + j])) {
				out.push({ kind: 'add', text: midB[j++], new: n++ });
			} else {
				out.push({ kind: 'del', text: midA[i++], old: o++ });
			}
		}
	}
	a.slice(a.length - tail).forEach(ctx);
	return out;
}

/** `lines` cut into hunks with `context` lines around each change.
 *  `oldOffset`/`newOffset` shift the numbers (an edit inside a file). */
export function toHunks(lines: Line[], context = 3, oldOffset = 0, newOffset = 0): DiffHunk[] {
	const hunks: DiffHunk[] = [];
	const changed = lines.map((line, index) => (line.kind === 'ctx' ? -1 : index)).filter((index) => index >= 0);
	if (changed.length === 0) return hunks;
	let start = Math.max(0, changed[0] - context);
	let end = Math.min(lines.length - 1, changed[0] + context);
	const ranges: Array<[number, number]> = [];
	for (const index of changed.slice(1)) {
		if (index - context <= end + 1) end = Math.min(lines.length - 1, index + context);
		else {
			ranges.push([start, end]);
			start = Math.max(0, index - context);
			end = Math.min(lines.length - 1, index + context);
		}
	}
	ranges.push([start, end]);
	for (const [from, to] of ranges) {
		const slice = lines.slice(from, to + 1).map((line) => ({
			...line,
			old: line.old === undefined ? undefined : line.old + oldOffset,
			new: line.new === undefined ? undefined : line.new + newOffset
		}));
		const firstOld = slice.find((l) => l.old !== undefined)?.old;
		const firstNew = slice.find((l) => l.new !== undefined)?.new;
		const oldLines = slice.filter((l) => l.kind !== 'add').length;
		const newLines = slice.filter((l) => l.kind !== 'del').length;
		hunks.push({
			oldStart: firstOld ?? oldOffset,
			oldLines,
			newStart: firstNew ?? newOffset,
			newLines,
			lines: slice
		});
	}
	return hunks;
}

/** A file's change from its text before and after. */
export function fileChangeOf(path: string, absolutePath: string, before: string | null, after: string | null, extra: Partial<FileChange> = {}): FileChange {
	const lines = diffAll(before ?? '', after ?? '');
	return {
		path,
		absolutePath,
		status: before === null ? 'added' : after === null ? 'deleted' : 'modified',
		added: lines.filter((l) => l.kind === 'add').length,
		removed: lines.filter((l) => l.kind === 'del').length,
		hunks: toHunks(lines),
		...extra
	};
}

/** Pairs a hunk's lines for a side-by-side view: each removed line next to
 *  an added one, in order; context lines on both sides. */
export function splitRows(hunk: DiffHunk): Array<{ left: Line | null; right: Line | null }> {
	const rows: Array<{ left: Line | null; right: Line | null }> = [];
	let dels: Line[] = [];
	let adds: Line[] = [];
	const flush = () => {
		const count = Math.max(dels.length, adds.length);
		for (let i = 0; i < count; i++) rows.push({ left: dels[i] ?? null, right: adds[i] ?? null });
		dels = [];
		adds = [];
	};
	for (const line of hunk.lines) {
		if (line.kind === 'del') dels.push(line);
		else if (line.kind === 'add') adds.push(line);
		else {
			flush();
			rows.push({ left: line, right: line });
		}
	}
	flush();
	return rows;
}
