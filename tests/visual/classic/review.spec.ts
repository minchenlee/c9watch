import { expect, test } from '@playwright/test';
import { expectNoUnhandledCommands, openClassic, openTab, settle, snapOrSkipWithoutBaseline } from '../harness/classic';

test.describe('review tab', () => {
	test('review card', async ({ page }, testInfo) => {
		await page.setViewportSize({ width: 1280, height: 800 });
		await openClassic(page, { review: true });
		await expect(page.locator('.tab-count')).toHaveText('7');
		await openTab(page, 'REVIEW');
		const card = page.getByRole('region', { name: 'Review card' });
		await expect(card.locator('.verdict')).toContainText('the last test run failed');
		await expect(card.locator('.lastrun')).toContainText('failed');
		await expect(card.locator('.lastrun')).toContainText('Tests: 1 failed, 41 passed');
		await expect(card.locator('.flag')).toHaveCount(3);
		await expect(card.locator('.row.note').first()).toContainText('Files changed during the session that the record does not show');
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
		await expect(page.locator('.banner')).toContainText('flag 1 of 3');
		await expect(page.locator('.change')).toContainText('npm test');
		await page.getByRole('button', { name: 'next ›' }).click();
		await settle(page);
		await expect(page.locator('.banner')).toContainText('Skipped or disabled a test');
		await expectNoUnhandledCommands(page);
		await snapOrSkipWithoutBaseline(page, testInfo, 'review-timeline');
	});

	test('notes are apart from the flags, and open the timeline too', async ({ page }, testInfo) => {
		await page.setViewportSize({ width: 1280, height: 800 });
		await openClassic(page, { review: true });
		await openTab(page, 'REVIEW');
		await page.locator('.item', { hasText: 'Bump deps' }).click();
		const card = page.getByRole('region', { name: 'Review card' });
		// Not counted: the card has no flag.
		await expect(card.locator('.flag')).toHaveCount(0);
		await expect(card.locator('.verdict')).toContainText('No flags');
		await expect(card.locator('.verdict')).toContainText('The last test run passed after the last code edit.');
		await expect(card.locator('.row.note')).toHaveCount(2);
		const group = card.getByRole('button', { name: /Ran 2 commands that can throw away files or changes/ });
		await expect(group).toContainText('rm -rf src/vendor');
		await group.click();
		await expect(card.locator('.row.note.one')).toHaveCount(2);
		await expect(group).not.toContainText('rm -rf src/vendor');
		await snapOrSkipWithoutBaseline(page, testInfo, 'review-notes');
		await card.locator('.row.note.one').nth(1).click();
		await settle(page);
		await expect(page.locator('.row.selected')).toContainText('git checkout -- package-lock.json');
		await expect(page.locator('.banner')).toContainText('can throw away files or changes');
		await expectNoUnhandledCommands(page);
	});

	test('what a subagent did is marked, and opens the timeline at the subagent', async ({ page }) => {
		await page.setViewportSize({ width: 1280, height: 800 });
		await openClassic(page, { review: true });
		await openTab(page, 'REVIEW');
		await page.locator('.item', { hasText: 'Refactor error handling' }).click();
		const card = page.getByRole('region', { name: 'Review card' });
		const command = card.locator('.row', { hasText: 'grep -rn' });
		await expect(command).toContainText('subagent');
		await expect(command).toHaveAttribute('title', /By a subagent: Convert the sync command/);
		await expect(card.locator('.row', { hasText: 'npm test' })).not.toContainText('subagent');
		const file = card.locator('.row', { hasText: 'src/commands/sync.ts' });
		await expect(file).toContainText('subagent');

		await command.click();
		await settle(page);
		await expect(page.locator('.row.selected')).toContainText('Convert the sync command');
		await expect(page.locator('.banner')).toContainText('By a subagent: Convert the sync command');
		await page.keyboard.press('Escape');

		// Its edit is not in this timeline, so Changes has no "Each edit" of it.
		await file.click();
		await settle(page);
		const changes = page.getByRole('region', { name: 'Changes' });
		await expect(changes.locator('.file.sel')).toContainText('▲ src/commands/sync.ts');
		await expect(changes.locator('.bar .chip')).toHaveText('subagent');
		await expect(changes.locator('.note.top')).toContainText('Edited after the last passing test run');
		await expect(changes.getByRole('button', { name: 'Each edit' })).toBeDisabled();
		await expectNoUnhandledCommands(page);
	});

	test('each flag about one command has its own banner', async ({ page }) => {
		await page.setViewportSize({ width: 1280, height: 800 });
		await openClassic(page, { review: true });
		await openTab(page, 'REVIEW');
		await page.locator('.item', { hasText: 'Set up the deploy script' }).click();
		const banner = page.locator('.banner');
		await page.locator('.flag', { hasText: 'Ran a command with sudo' }).click();
		await settle(page);
		await expect(banner).toContainText('Ran a command with sudo flag 4 of 4');
		await page.getByRole('button', { name: '‹ prev' }).click();
		await page.getByRole('button', { name: '‹ prev' }).click();
		await settle(page);
		await expect(banner).toContainText('Ran a script downloaded from the internet flag 2 of 4');
		await expect(page.locator('.row.selected')).toContainText('install.sh | sudo sh');
		// Another call: the banner goes.
		await page.keyboard.press('ArrowDown');
		await settle(page);
		await expect(banner).toHaveCount(0);
		await page.keyboard.press('ArrowUp');
		await settle(page);
		await expect(banner).toContainText('Ran a script downloaded from the internet');
	});

	test('a file row opens its diff in Changes', async ({ page }) => {
		await page.setViewportSize({ width: 1280, height: 800 });
		await openClassic(page, { review: true });
		await openTab(page, 'REVIEW');
		await page.locator('.row.link', { hasText: 'tests/auth.test.ts' }).click();
		await settle(page);
		const changes = page.getByRole('region', { name: 'Changes' });
		await expect(changes.locator('.file.sel')).toContainText('tests/auth.test.ts');
		await expect(changes.locator('.diff')).toContainText('it.skip');
		await expect(changes.locator('.diff .note').first()).toContainText('Skipped or disabled a test');
		await page.keyboard.press('Escape');
		await expect(page.getByRole('region', { name: 'Review card' })).toBeVisible();
		await expectNoUnhandledCommands(page);
	});

	test('changes: whole session and each edit', async ({ page }, testInfo) => {
		await page.setViewportSize({ width: 1440, height: 900 });
		await openClassic(page, { review: true });
		await openTab(page, 'REVIEW');
		await page.getByRole('button', { name: 'Changes', exact: true }).click();
		await settle(page);
		const changes = page.getByRole('region', { name: 'Changes' });
		await expect(changes.locator('.files')).toContainText('Edited by the agent');
		await expect(changes.locator('.files')).toContainText('Also changed');
		await expect(changes.locator('.base')).toContainText('Compared with');
		await snapOrSkipWithoutBaseline(page, testInfo, 'review-changes');
		await changes.locator('.file', { hasText: 'src/auth/router.ts' }).click();
		await changes.getByRole('button', { name: 'Each edit' }).click();
		await settle(page);
		await expect(changes.locator('.edit-head').first()).toContainText('Edit 1 of 2');
		await changes.getByRole('button', { name: /Open in/ }).click();
		await expect(changes.locator('.notice')).toContainText('in VS Code');
		await expectNoUnhandledCommands(page);
	});

	test('mark reviewed moves the session down', async ({ page }) => {
		await page.setViewportSize({ width: 1280, height: 800 });
		await openClassic(page, { review: true });
		await openTab(page, 'REVIEW');
		await page.getByRole('button', { name: 'Mark reviewed' }).click();
		await settle(page);
		await expect(page.locator('.tab-count')).toHaveText('6');
		await expect(page.locator('.item.done')).toHaveCount(3);
		// The next session to review is selected.
		await expect(page.locator('.card .h1')).toContainText('Set up the deploy script');
		// Keys: down selects the next one, m marks it.
		await page.keyboard.press('ArrowDown');
		await expect(page.locator('.card .h1')).toContainText('Refactor error handling');
		await page.keyboard.press('m');
		await settle(page);
		await expect(page.locator('.tab-count')).toHaveText('5');
		await expectNoUnhandledCommands(page);
	});

	test('only flagged, and marking the unflagged ones', async ({ page }) => {
		await page.setViewportSize({ width: 1280, height: 800 });
		await openClassic(page, { review: true });
		await openTab(page, 'REVIEW');
		await page.getByRole('button', { name: /only flagged/ }).click();
		await expect(page.locator('.item:not(.done)')).toHaveCount(5);
		await page.getByRole('button', { name: /only flagged/ }).click();
		await page.getByRole('button', { name: 'mark 2 unflagged reviewed' }).click();
		await page.getByRole('button', { name: 'Mark 2 reviewed', exact: true }).click();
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
		// The timeline's detail panel stacks below the list, so the diff shows.
		await page.locator('.flag').first().click();
		await settle(page);
		await expect(page.locator('.change')).toContainText('npm test');
		await expect(page.locator('.change')).toBeVisible();
	});
});
