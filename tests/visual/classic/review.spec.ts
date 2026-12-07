import { expect, test } from '@playwright/test';
import { expectNoUnhandledCommands, openClassic, openTab, settle, snapOrSkipWithoutBaseline } from '../harness/classic';

test.describe('review tab', () => {
	test('review card', async ({ page }, testInfo) => {
		await page.setViewportSize({ width: 1280, height: 800 });
		await openClassic(page, { review: true });
		await expect(page.locator('.tab-count')).toHaveText('3');
		await openTab(page, 'REVIEW');
		const card = page.getByRole('region', { name: 'Review card' });
		await expect(card.locator('.verdict')).toContainText('the last test run failed');
		await expect(card.locator('.flag')).toHaveCount(3);
		await expect(card.locator('.flag').first()).toContainText('All tests pass and the feature is complete.');
		await expectNoUnhandledCommands(page);
		await snapOrSkipWithoutBaseline(page, testInfo, 'review-card');
	});

	test('a flag opens the timeline at its moment', async ({ page }, testInfo) => {
		await page.setViewportSize({ width: 1280, height: 800 });
		await openClassic(page, { review: true });
		await openTab(page, 'REVIEW');
		await page.locator('.flag').first().getByRole('button', { name: 'show ▸' }).click();
		await settle(page);
		await expect(page.locator('.row.selected')).toContainText('npm test');
		await expectNoUnhandledCommands(page);
		await snapOrSkipWithoutBaseline(page, testInfo, 'review-timeline');
	});

	test('mark reviewed moves the session down', async ({ page }) => {
		await page.setViewportSize({ width: 1280, height: 800 });
		await openClassic(page, { review: true });
		await openTab(page, 'REVIEW');
		await page.getByRole('button', { name: 'Mark reviewed' }).click();
		await settle(page);
		await expect(page.locator('.tab-count')).toHaveText('2');
		await expect(page.locator('.item.done')).toHaveCount(3);
		// The next session to review is selected.
		await expect(page.locator('.card .h1')).toContainText('Fix flaky upload test');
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
