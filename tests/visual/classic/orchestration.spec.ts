import { expect, test } from '@playwright/test';
import { expectNoUnhandledCommands, openClassic, openTab, settle, snapOrSkipWithoutBaseline } from '../harness/classic';

// Sessions in git worktrees group under their repository, and related
// sessions form trees in History and REVIEW (fixtures/orchestration.ts).
test.describe('projects and trees', () => {
	test('monitor: worktree sessions group under their repository', async ({ page }, testInfo) => {
		await openClassic(page, { orchestration: true, storage: { sessionViewMode: 'project' } });
		await settle(page);
		await expect(page.getByText(/^lisbon$/i)).toHaveCount(0);
		await expect(page.locator('.worktree-name', { hasText: 'lisbon' })).toBeVisible();
		// Claude Code's `worktree-<name>` branch already says the worktree.
		await expect(page.locator('.worktree-name', { hasText: 'oauth-tests' })).toHaveCount(0);
		await expectNoUnhandledCommands(page);
		await snapOrSkipWithoutBaseline(page, testInfo, 'monitor-worktrees');
	});

	test('history: BY TREE draws the tree first, then sessions on their own', async ({ page }, testInfo) => {
		await openClassic(page, { orchestration: true });
		await openTab(page, 'HISTORY');
		await page.getByRole('button', { name: 'BY TREE' }).click();
		await settle(page);
		const group = page.locator('.project-group').first();
		await expect(group.locator('.group-header')).toContainText('web-app');
		await expect(group.locator('.group-header')).toContainText('1 tree');
		await expect(group.locator('.tree-header').first()).toContainText('3 sessions');
		const rows = group.locator('.session-row');
		await expect(rows.nth(0)).toContainText('Billing rewrite lead');
		await expect(rows.nth(1)).toContainText('LAUNCHED');
		await expect(rows.nth(1)).toContainText('porto');
		await expect(rows.nth(2)).toContainText('invoice-ui');
		await expect(group.locator('.tree-header').nth(1)).toContainText('ON THEIR OWN');
		// A search that hides the lead draws no launch between the workers.
		await page.getByPlaceholder(/search sessions/i).fill('invoice');
		await settle(page);
		await expect(group.locator('.tree-header').first()).toContainText('2 of 3 sessions shown');
		await expect(group.locator('.tree-relation')).toHaveCount(0);
		await page.getByPlaceholder(/search sessions/i).fill('');
		await settle(page);
		// The choice is kept.
		expect(await page.evaluate(() => localStorage.getItem('historyGroup'))).toBe('tree');
		await expectNoUnhandledCommands(page);
		await snapOrSkipWithoutBaseline(page, testInfo, 'history-tree');
	});

	test('review: a tree has a roll-up card and each session keeps its own', async ({ page }, testInfo) => {
		await page.setViewportSize({ width: 1280, height: 800 });
		await openClassic(page, { orchestration: true, review: true });
		await openTab(page, 'REVIEW');
		const top = page.locator('.item', { hasText: 'Billing rewrite lead' });
		await expect(top.locator('.tree-chip')).toHaveText('Tree · 3');
		await expect(top).toContainText('2 of 3 flagged');
		await expect(page.locator('.item.kid')).toHaveCount(2);
		await top.click();
		await settle(page);
		const card = page.getByRole('region', { name: 'Tree review card' });
		await expect(card.locator('.verdict')).toContainText('2 of 3 sessions have flags');
		await expect(card.locator('.member')).toHaveCount(3);
		await expect(card.locator('.member').first()).toContainText('root');
		await expect(card).toContainText('Edited across the tree');
		await expectNoUnhandledCommands(page);
		await snapOrSkipWithoutBaseline(page, testInfo, 'review-tree');
	});

	test('review: from a session back to its tree, and marking the tree', async ({ page }) => {
		await page.setViewportSize({ width: 1280, height: 800 });
		await openClassic(page, { orchestration: true, review: true });
		await openTab(page, 'REVIEW');
		await page.locator('.item', { hasText: 'Billing rewrite lead' }).click();
		const card = page.getByRole('region', { name: 'Tree review card' });
		await card.locator('.member', { hasText: 'Server-side invoice totals' }).click();
		const own = page.getByRole('region', { name: 'Review card' });
		await expect(own.locator('.tree-back')).toContainText('Part of the tree of Billing rewrite lead');
		// Esc goes back to the tree it was opened from.
		await page.keyboard.press('Escape');
		await expect(page.getByRole('region', { name: 'Tree review card' })).toBeVisible();

		// m marks every session of the tree; they move to Reviewed.
		await page.keyboard.press('m');
		await expect(page.locator('.item.done', { hasText: 'Server-side invoice totals' })).toBeVisible();
		// The reviewed tree keeps its shape, and the next session to review is shown.
		await expect(page.locator('.item.done .tree-chip')).toHaveText('Tree · 3');
		await expect(page.getByRole('region', { name: 'Review card' })).toBeVisible();
		await expect(page.locator('.item.sel')).not.toHaveClass(/done/);
		await expectNoUnhandledCommands(page);
	});
});
