import { expect, test } from '@playwright/test';
import { expectNoUnhandledCommands, openClassic, openTab, settle, snap, snapOrSkipWithoutBaseline } from '../harness/classic';

test.describe('history tab', () => {
	test('flat list', async ({ page }) => {
		await openClassic(page);
		await openTab(page, 'HISTORY');
		await snap(page, 'history');
	});

	test('grouped by project', async ({ page }) => {
		await openClassic(page, { storage: { historyGroup: 'true' } });
		await openTab(page, 'HISTORY');
		await snap(page, 'history-grouped');
	});

	test('history overlay', async ({ page }) => {
		await openClassic(page);
		await openTab(page, 'HISTORY');
		await page.locator('.session-row', { hasText: 'Saved title' }).first().waitFor();
		await page.locator('.session-row').filter({ hasText: 'web-app' }).filter({ hasText: 'Add OAuth2 login' }).last().click();
		await settle(page);
		await snap(page, 'history-overlay');
	});

	test('narrow window', async ({ page }) => {
		await page.setViewportSize({ width: 600, height: 700 });
		await openClassic(page);
		await openTab(page, 'HISTORY');
		await snap(page, 'history-narrow');
	});

	test('transcript removed', async ({ page }, testInfo) => {
		await openClassic(page, { historyGone: true });
		await openTab(page, 'HISTORY');
		const row = page.locator('.session-row', { has: page.locator('.gone-badge') });
		await expect(row).toHaveCount(1);
		await expect(row.locator('.gone-badge')).toHaveText('Transcript removed');
		await expect(row.locator('.row-display')).toHaveText('Prompt not kept');
		// Every other row without a prompt still says so as before.
		await expect(page.locator('.session-row', { hasText: 'Prompt not kept' })).toHaveCount(1);
		// The row is below the fold of the fixture list: bring it into view.
		await row.evaluate((el) => el.scrollIntoView({ block: 'center' }));
		await expectNoUnhandledCommands(page);
		await snapOrSkipWithoutBaseline(page, testInfo, 'history-gone');
	});

	test('transcript removed overlay', async ({ page }, testInfo) => {
		await openClassic(page, { historyGone: true });
		await openTab(page, 'HISTORY');
		await page.locator('.session-row', { has: page.locator('.gone-badge') }).click();
		await settle(page);
		const dialog = page.getByRole('dialog');
		await expect(dialog).toContainText('The transcript of this session was removed.');
		await expect(dialog).toContainText('3 files changed · 14 commands · 1 subagent · waited 1m 35s · $1.84');
		await expect(dialog.locator('.gone-files li')).toHaveCount(3);
		await expectNoUnhandledCommands(page);
		await snapOrSkipWithoutBaseline(page, testInfo, 'history-gone-overlay');
	});
});

test.describe('cost tab', () => {
	test('daily, USD', async ({ page }) => {
		await openClassic(page);
		await openTab(page, 'COST');
		await snap(page, 'cost-daily');
	});

	test('daily, tall window shows projects', async ({ page }) => {
		await page.setViewportSize({ width: 900, height: 1500 });
		await openClassic(page);
		await openTab(page, 'COST');
		await snap(page, 'cost-daily-tall');
	});

	test('a click on a bar shows that day', async ({ page }) => {
		await page.setViewportSize({ width: 900, height: 1500 });
		await openClassic(page);
		await openTab(page, 'COST');
		await page.locator('.vchart-col:not([disabled])').first().dispatchEvent('click');
		await settle(page);
		await expect(page.locator('.window-chip')).toBeVisible();
		await snap(page, 'cost-selected-day');
	});

	test('tokens', async ({ page }) => {
		await openClassic(page, { storage: { 'c9watch.costMode': 'tokens' } });
		await openTab(page, 'COST');
		await snap(page, 'cost-tokens');
	});

	test('narrow window', async ({ page }) => {
		await page.setViewportSize({ width: 600, height: 700 });
		await openClassic(page);
		await openTab(page, 'COST');
		await snap(page, 'cost-narrow');
	});
});

test.describe('memory tab', () => {
	test('first project', async ({ page }) => {
		await openClassic(page);
		await openTab(page, 'MEMORY');
		await snap(page, 'memory');
	});

	test('file expanded', async ({ page }) => {
		await openClassic(page);
		await openTab(page, 'MEMORY');
		await page.getByRole('button', { name: /auth\.md/ }).click();
		await settle(page);
		await snap(page, 'memory-file-open');
	});

	test('narrow window', async ({ page }) => {
		await page.setViewportSize({ width: 600, height: 700 });
		await openClassic(page);
		await openTab(page, 'MEMORY');
		await snap(page, 'memory-narrow');
	});
});

test.describe('settings tab', () => {
	for (const section of ['Notifications', 'Usage', 'Integration', 'Remote access', 'About']) {
		test(section, async ({ page }) => {
			await openClassic(page);
			await openTab(page, 'SETTINGS');
			await page.locator('.settings-nav button', { hasText: section }).click();
			await settle(page);
			await snap(page, `settings-${section.toLowerCase().replace(/\s+/g, '-')}`);
		});
	}

	// The REVIEW tab's editor and diff tool. New screen: skipped until its
	// baseline is committed.
	test('Review', async ({ page }, testInfo) => {
		await openClassic(page);
		await openTab(page, 'SETTINGS');
		await page.locator('.settings-nav button', { hasText: 'Review' }).click();
		await settle(page);
		await expect(page.getByText('Open diffs in')).toBeVisible();
		await snapOrSkipWithoutBaseline(page, testInfo, 'settings-review');
	});

	// Behaviour only: the history index group is below the fold of the
	// Integration screenshot.
	test('history index asks before a shorter retention removes sessions', async ({ page }) => {
		await openClassic(page);
		await openTab(page, 'SETTINGS');
		await page.locator('.settings-nav button', { hasText: 'Integration' }).click();
		await settle(page);
		const group = page.locator('.index-block');
		await group.getByRole('button', { name: '90 days' }).click();
		await settle(page);
		await expect(group).toContainText('Remove 121 sessions older than 90 days?');
		await expect(group).toContainText('23 of them have no transcript and cannot be restored.');
		await expect(group.getByRole('button', { name: 'Cancel' })).toBeFocused();
		await page.keyboard.press('Escape');
		await settle(page);
		await expect(group).not.toContainText('Remove 121 sessions');
		await expect(group.getByRole('button', { name: '90 days' })).toBeFocused();
		// Clear asks too, and Escape gives focus back to it.
		await group.getByRole('button', { name: 'Clear index' }).click();
		await settle(page);
		await expect(group).toContainText('Remove all 214 sessions from the index?');
		await expect(group).toContainText('37 of them have no transcript and cannot be restored.');
		await expect(group.getByRole('button', { name: 'Cancel' })).toBeFocused();
		await page.keyboard.press('Escape');
		await settle(page);
		await expect(group.getByRole('button', { name: 'Clear index' })).toBeFocused();
		await group.getByRole('button', { name: 'Clear index' }).click();
		await settle(page);
		// Another section hides the group: the question is dropped.
		await page.locator('.settings-nav button', { hasText: 'Usage' }).click();
		await settle(page);
		await page.locator('.settings-nav button', { hasText: 'Integration' }).click();
		await settle(page);
		await expect(group.getByRole('button', { name: 'Clear index' })).toBeVisible();
		await expectNoUnhandledCommands(page);
	});

	// Behaviour only: an update adds a session between the question and the
	// answer, so the app removes nothing and the same question comes back
	// with the new counts; confirming those applies.
	test('history index asks again when more sessions would go than were confirmed', async ({ page }) => {
		await openClassic(page, { retentionRace: true });
		await openTab(page, 'SETTINGS');
		await page.locator('.settings-nav button', { hasText: 'Integration' }).click();
		await settle(page);
		const group = page.locator('.index-block');
		await group.getByRole('button', { name: '90 days' }).click();
		await settle(page);
		await expect(group).toContainText('Remove 121 sessions older than 90 days?');
		await group.getByRole('button', { name: 'Remove' }).click();
		await settle(page);
		await expect(group).toContainText('Remove 122 sessions older than 90 days?');
		await expect(group).toContainText('24 of them have no transcript and cannot be restored.');
		await expect(group.getByRole('button', { name: 'Cancel' })).toBeFocused();
		await group.getByRole('button', { name: 'Remove' }).click();
		await settle(page);
		await expect(group).not.toContainText('Remove 12');
		await expect(group.getByRole('button', { name: '90 days' })).toBeFocused();
		await expectNoUnhandledCommands(page);
	});
});
