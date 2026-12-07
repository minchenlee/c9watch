import { expect, test } from '@playwright/test';
import { expectNoUnhandledCommands, openClassic, openTab, settle, snapOrSkipWithoutBaseline } from '../harness/classic';

test.describe('review tab', () => {
	test('review card', async ({ page }, testInfo) => {
		await page.setViewportSize({ width: 1280, height: 800 });
		await openClassic(page, { review: true });
		await expect(page.locator('.tab-count')).toHaveText('6');
		await openTab(page, 'REVIEW');
		const card = page.getByRole('region', { name: 'Review card' });
		await expect(card.locator('.verdict')).toContainText('the last test run failed');
		await expect(card.locator('.lastrun')).toContainText('failed');
		await expect(card.locator('.flag')).toHaveCount(5);
		await expect(card.locator('.flag').first()).toContainText('All tests pass and the feature is complete.');
		await expect(card).toContainText('Edited by the agent');
		await expect(card).toContainText('Also changed');
		// Flagged sessions come first.
		await expect(page.locator('.item').nth(1)).toContainText('▲');
		await expectNoUnhandledCommands(page);
		await snapOrSkipWithoutBaseline(page, testInfo, 'review-card');
	});

	test('a flag opens the timeline at its moment', async ({ page }, testInfo) => {
		await page.setViewportSize({ width: 1280, height: 800 });
		await openClassic(page, { review: true });
		await openTab(page, 'REVIEW');
		await page.locator('.flag').first().click();
		await settle(page);
		await expect(page.locator('.row.selected')).toContainText('npm test');
		await expect(page.locator('.banner')).toContainText('flag 1 of 5');
		await expect(page.locator('.change')).toContainText('npm test');
		await page.getByRole('button', { name: 'next ›' }).click();
		await settle(page);
		await expect(page.locator('.banner')).toContainText('Skipped or disabled a test');
		await expectNoUnhandledCommands(page);
		await snapOrSkipWithoutBaseline(page, testInfo, 'review-timeline');
	});

	test('a file row opens its edit with the diff', async ({ page }) => {
		await page.setViewportSize({ width: 1280, height: 800 });
		await openClassic(page, { review: true });
		await openTab(page, 'REVIEW');
		await page.locator('.row.link', { hasText: 'tests/auth.test.ts' }).click();
		await settle(page);
		await expect(page.locator('.banner')).toContainText('Edited tests/auth.test.ts');
		await expect(page.locator('.change')).toContainText('it.skip');
		await page.keyboard.press('Escape');
		await expect(page.getByRole('region', { name: 'Review card' })).toBeVisible();
		await expectNoUnhandledCommands(page);
	});

	test('mark reviewed moves the session down', async ({ page }) => {
		await page.setViewportSize({ width: 1280, height: 800 });
		await openClassic(page, { review: true });
		await openTab(page, 'REVIEW');
		await page.getByRole('button', { name: 'Mark reviewed' }).click();
		await settle(page);
		await expect(page.locator('.tab-count')).toHaveText('5');
		await expect(page.locator('.item.done')).toHaveCount(3);
		// The next session to review is selected.
		await expect(page.locator('.card .h1')).toContainText('Refactor error handling');
		// Keys: down selects the next one, m marks it.
		await page.keyboard.press('ArrowDown');
		await expect(page.locator('.card .h1')).toContainText('Tune retry backoff');
		await page.keyboard.press('m');
		await settle(page);
		await expect(page.locator('.tab-count')).toHaveText('4');
		await expectNoUnhandledCommands(page);
	});

	test('only flagged, and marking the unflagged ones', async ({ page }) => {
		await page.setViewportSize({ width: 1280, height: 800 });
		await openClassic(page, { review: true });
		await openTab(page, 'REVIEW');
		await page.getByRole('button', { name: /only flagged/ }).click();
		await expect(page.locator('.item:not(.done)')).toHaveCount(5);
		await page.getByRole('button', { name: /only flagged/ }).click();
		await page.getByRole('button', { name: 'mark 1 unflagged reviewed' }).click();
		await settle(page);
		await expect(page.locator('.tab-count')).toHaveText('5');
		await expectNoUnhandledCommands(page);
	});

	test('nothing to review', async ({ page }, testInfo) => {
		await openClassic(page);
		await openTab(page, 'REVIEW');
		await expect(page.locator('.list-note')).toContainText('Nothing to review');
		await expect(page.locator('.tab-count')).toHaveCount(0);
		await snapOrSkipWithoutBaseline(page, testInfo, 'review-empty');
	});

	test('narrow window', async ({ page }, testInfo) => {
		await page.setViewportSize({ width: 700, height: 700 });
		await openClassic(page, { review: true });
		await openTab(page, 'REVIEW');
		await snapOrSkipWithoutBaseline(page, testInfo, 'review-narrow');
	});
});
