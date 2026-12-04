/**
 * The Monitor's sort menu, and the tree view it also offers (roadmap M12).
 *
 * The tree is not a sort: choosing it keeps the list sort the user had,
 * and leaving the tree (by choosing a sort or a view button) brings that
 * sort back. Both are saved: `monitorSort` holds what the menu shows
 * (`tree` while the tree is on, as earlier versions saved it), and
 * `monitorSortBeforeTree` the list sort to come back to.
 *
 * The remote web client is not offered the tree: it does not receive
 * Claude Code subagents, and its session payload may leave out teammate
 * links, so its tree would show less than the desktop's. Self-contained,
 * so the node test can load it alone.
 */

export type ListSort = 'attention' | 'project' | 'last-active';
export type MonitorSort = ListSort | 'tree';

const LIST_SORTS: readonly string[] = ['attention', 'project', 'last-active'];

export function isListSort(value: unknown): value is ListSort {
	return typeof value === 'string' && LIST_SORTS.includes(value);
}

/** The entries of the sort menu. The tree is offered on the desktop only. */
export function monitorSortOptions(desktop: boolean): { value: MonitorSort; label: string }[] {
	const options: { value: MonitorSort; label: string }[] = [
		{ value: 'attention', label: 'Attention first' },
		{ value: 'project', label: 'Project (A–Z)' },
		{ value: 'last-active', label: 'Last active' }
	];
	if (desktop) options.push({ value: 'tree', label: 'Tree' });
	return options;
}

export interface MonitorSortState {
	/** The list sort; kept while the tree is shown. */
	listSort: ListSort;
	tree: boolean;
}

/** The state saved by this or an earlier version. */
export function loadMonitorSort(
	saved: string | null,
	savedBeforeTree: string | null,
	desktop: boolean
): MonitorSortState {
	if (saved === 'tree') {
		const listSort = isListSort(savedBeforeTree) ? savedBeforeTree : 'attention';
		return { listSort, tree: desktop };
	}
	return { listSort: isListSort(saved) ? saved : 'attention', tree: false };
}

/** A choice in the sort menu. */
export function chooseMonitorSort(state: MonitorSortState, value: string): MonitorSortState {
	if (value === 'tree') return { ...state, tree: true };
	return { listSort: isListSort(value) ? value : state.listSort, tree: false };
}

/** What the menu shows. */
export function shownMonitorSort(state: MonitorSortState): MonitorSort {
	return state.tree ? 'tree' : state.listSort;
}
