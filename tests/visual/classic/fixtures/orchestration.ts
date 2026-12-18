/**
 * Sessions in git worktrees, served only with the `orchestration` option.
 * Synthetic: one Conductor-style worktree of "web-app" far from the main
 * checkout, and one `.claude/worktrees/` worktree inside it. Both carry the
 * repository root, so they group under the "web-app" project. History adds
 * a small tree of related sessions (a lead that launched two workers) in worktrees of the same repository.
 */
import type { HistoryEntry, Session, SessionReview } from '../../../../src/lib/types';
import { FIXED_NOW, sessions } from './index';

const MIN = 60_000;
const iso = (minutesAgo: number) => new Date(FIXED_NOW - minutesAgo * MIN).toISOString();
const ms = (minutesAgo: number) => FIXED_NOW - minutesAgo * MIN;
const webApp = sessions[0];
const REPO = '/Users/visual/projects/web-app';
const LISBON = '/Users/visual/conductor/workspaces/web-app/lisbon';
const OAUTH_TESTS = `${REPO}/.claude/worktrees/oauth-tests`;

export const orchestrationSessions: Session[] = [
	{
		...webApp,
		id: '0b6c1f0e-2222-4a2b-9c3d-000000000011',
		pid: 42011,
		sessionName: 'lisbon',
		projectPath: LISBON,
		repoRoot: REPO,
		worktree: 'lisbon',
		gitBranch: 'minchen/settings-page',
		firstPrompt: 'Build the account settings page',
		aiTitle: 'Account settings page',
		customTitle: null,
		messageCount: 18,
		modified: iso(3),
		startedAtMs: ms(25),
		status: 'Working' as Session['status'],
		latestMessage: 'Writing SettingsForm.svelte',
		pendingToolName: null,
		waitingFor: undefined
	},
	{
		...webApp,
		id: '0b6c1f0e-2222-4a2b-9c3d-000000000012',
		pid: 42012,
		sessionName: 'oauth-tests',
		projectPath: OAUTH_TESTS,
		repoRoot: REPO,
		worktree: 'oauth-tests',
		gitBranch: 'worktree-oauth-tests',
		firstPrompt: 'Write integration tests for the OAuth callback',
		aiTitle: 'OAuth callback tests',
		customTitle: null,
		messageCount: 11,
		modified: iso(6),
		startedAtMs: ms(20),
		status: 'WaitingForInput' as Session['status'],
		latestMessage: 'All 14 tests pass. Anything else?',
		pendingToolName: null,
		waitingFor: undefined
	}
];

const lead = 'claudeCode:hist-tree-lead';
const tree = (size: number, parent?: string, relation?: string) => ({
	root: lead,
	parent: parent ?? null,
	relation: relation ?? null,
	inferred: false,
	size
});

export const orchestrationHistory: HistoryEntry[] = [
	{
		sessionId: 'hist-tree-lead',
		display: 'Split the billing rewrite into two workers and review their PRs',
		timestamp: ms(95),
		project: REPO,
		projectName: 'web-app',
		repoRoot: REPO,
		customTitle: null,
		aiTitle: 'Billing rewrite lead',
		provider: 'claudeCode',
		surface: 'claudeCode',
		tree: tree(3)
	},
	{
		sessionId: 'hist-tree-api',
		display: 'Move invoice totals to the server',
		timestamp: ms(90),
		project: `/Users/visual/conductor/workspaces/web-app/porto`,
		projectName: 'porto',
		repoRoot: REPO,
		worktree: 'porto',
		customTitle: null,
		aiTitle: 'Server-side invoice totals',
		provider: 'claudeCode',
		surface: 'cli',
		tree: tree(3, lead, 'launched')
	},
	{
		sessionId: 'hist-tree-ui',
		display: 'Update the invoice table to read server totals',
		timestamp: ms(88),
		project: `${REPO}/.claude/worktrees/invoice-ui`,
		projectName: 'invoice-ui',
		repoRoot: REPO,
		worktree: 'invoice-ui',
		customTitle: null,
		aiTitle: 'Invoice table reads server totals',
		provider: 'codex',
		surface: 'cli',
		tree: tree(3, lead, 'launched')
	}
];

/**
 * REVIEW queue additions: the same tree as History (a lead and the two
 * workers it launched), made from copies of demo review cards.
 */
export function orchestrationReviews(base: SessionReview[]): SessionReview[] {
	const clean = base.find((r) => r.flags.length === 0) ?? base[0];
	const flagged = base.filter((r) => r.flags.length > 0);
	const make = (
		review: SessionReview,
		id: string,
		title: string,
		project: string,
		branch: string,
		parent: string | null,
		flags = review.flags
	): SessionReview => ({
		...review,
		sessionKey: `claudeCode:${id}`,
		sessionId: id,
		provider: 'claudeCode',
		title,
		projectPath: project,
		gitBranch: branch,
		flags,
		verdict: flags.length ? { level: 'look', text: '1 thing to look at before you trust this.' } : clean.verdict,
		reviewedAt: undefined,
		tree: { root: 'claudeCode:rv-tree-lead', parent, relation: parent ? 'launched' : null, inferred: false, size: 3 }
	});
	return [
		make(clean, 'rv-tree-lead', 'Billing rewrite lead', REPO, 'main', null, []),
		make(flagged[0] ?? clean, 'rv-tree-api', 'Server-side invoice totals', '/Users/visual/conductor/workspaces/web-app/porto', 'minchen/invoice-totals', 'claudeCode:rv-tree-lead', (flagged[0] ?? clean).flags.slice(0, 1)),
		make(flagged[1] ?? clean, 'rv-tree-ui', 'Invoice table reads server totals', `${REPO}/.claude/worktrees/invoice-ui`, 'worktree-invoice-ui', 'claudeCode:rv-tree-lead', (flagged[1] ?? clean).flags.slice(0, 1))
	];
}
