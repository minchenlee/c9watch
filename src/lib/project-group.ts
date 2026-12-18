/**
 * A "project" in the Monitor, History and Cost is a git repository: the
 * sessions of one repository group together however many worktrees they run
 * in (`repoRoot`, from `session::repo` in the core). A folder outside any
 * repository is its own project, as before.
 */

/** The folder that names a session's project. */
export function projectKey(item: { repoRoot?: string | null; projectPath?: string; project?: string }): string {
	return item.repoRoot || item.projectPath || item.project || '';
}

/** The last path segment, without a bare repository's `.git` suffix. */
export function projectLabel(path: string): string {
	const last = path.split(/[/\\]/).filter(Boolean).pop() || path;
	const bare = last.endsWith('.git') ? last.slice(0, -4) : last;
	return bare || last;
}

/**
 * The worktree name to show beside the branch, or null when there is none
 * (the main checkout) or it would only repeat the branch's last segment
 * (`feat/x` in worktree `x`, or Claude Code's `worktree-x`).
 */
export function worktreeLabel(worktree: string | null | undefined, branch: string | null | undefined): string | null {
	if (!worktree) return null;
	if (!branch) return worktree;
	// Claude Code names a worktree's branch `worktree-<name>`.
	const last = branch.split('/').pop();
	if (branch === worktree || last === worktree || last === `worktree-${worktree}`) return null;
	return worktree;
}
