import { existsSync } from 'node:fs';
import { expect, test, type Page, type TestInfo } from '@playwright/test';
import { expectNoUnhandledCommands, openClassic, settle, snap } from '../harness/classic';

const card = (page: Page, title: string) => page.locator('.session-card', { hasText: title });
const timelineTab = (page: Page) => page.getByRole('tab', { name: /^Timeline/ });

/**
 * The baselines come from macOS CI only (the "Visual baseline" workflow).
 * Until a PNG is committed, a comparing run checks the content and skips the
 * screenshot, visibly; a run that may write snapshots writes it.
 */
async function snapOrSkip(page: Page, testInfo: TestInfo, name: string): Promise<void> {
	const hasBaseline = existsSync(testInfo.snapshotPath(`${name}.png`));
	const canWrite = ['missing', 'changed', 'all'].includes(testInfo.config.updateSnapshots);
	if (!hasBaseline && !canWrite) {
		const note = `${name}.png has no committed baseline, so its screenshot is not compared yet. Make it with the "Visual baseline" workflow (tests/visual/README.md).`;
		if (process.env.CI) console.log(`::warning title=Visual baseline missing::${note}`);
		test.skip(true, note);
	}
	await snap(page, name);
}

test.describe('horizontal session timeline', () => {
	test('timeline from the activity contract', async ({ page }, testInfo) => {
		await openClassic(page, { activity: true });
		await card(page, 'OAuth2 login with Google and GitHub').click();
		await settle(page);

		const conversation = page.getByRole('tab', { name: /^Conversation/ });
		await expect(conversation).toHaveAttribute('aria-selected', 'true');
		// The sample has two failed events: the tab counts errors.
		await expect(timelineTab(page)).toHaveAccessibleName('Timeline, 2 errors');
		await expect(page.locator('.nav-map-side .panel-title', { hasText: 'Navigation' })).toBeVisible();

		await timelineTab(page).click();
		await settle(page);
		await expect(timelineTab(page)).toHaveAttribute('aria-selected', 'true');
		const timeline = page.getByRole('region', { name: 'Session activity timeline' });
		await expect(timeline).toBeVisible();
		await expect(page.locator('.track-label-full')).toHaveText(['Turns', 'Commands', 'Files', 'Agents', 'Waits']);
		await expect(page.locator('.ruler-label')).toContainText('11/11');
		await expect(timeline.locator('.event-clip')).toHaveCount(11);
		await expect(timeline.locator('.event-clip.status-error')).toHaveCount(2);
		await expect(timeline.getByRole('button', { name: /^Turns: Turn 1,/ })).toBeVisible();
		// The conversation is hidden, not removed; the inspector takes Navigation's place.
		await expect(page.locator('.conversation-area')).toBeHidden();
		await expect(page.locator('.nav-map-side .panel-title', { hasText: 'Navigation' })).toHaveCount(0);
		const inspector = page.getByRole('region', { name: 'Event' });
		await expect(inspector).toBeVisible();
		await expect(inspector.getByText('Recorded', { exact: true }).first()).toBeVisible();
		await expectNoUnhandledCommands(page);
		await snapOrSkip(page, testInfo, 'overlay-timeline');
	});

	test('inspecting a clip', async ({ page }, testInfo) => {
		await openClassic(page, { activity: true });
		await card(page, 'OAuth2 login with Google and GitHub').click();
		await settle(page);
		await timelineTab(page).click();
		await settle(page);
		const timeline = page.getByRole('region', { name: 'Session activity timeline' });
		const inspector = page.getByRole('region', { name: 'Event' });

		await timeline.getByRole('button', { name: /^Commands: npm run check,/ }).click();
		await settle(page);
		await expect(inspector.locator('dd', { hasText: 'Turn 2 › Command' })).toBeVisible();
		await expect(inspector.locator('dd.status-error')).toHaveText('Error');
		await expect(inspector.getByRole('tab')).toHaveText(['summary', 'payload', 'schema', 'timing']);
		await inspector.getByRole('tab', { name: 'timing' }).click();
		await expect(inspector.locator('dd', { hasText: '12.0s' })).toBeVisible();
		await snapOrSkip(page, testInfo, 'overlay-timeline-inspect');
	});

	test('filters and the return to the conversation', async ({ page }) => {
		await openClassic(page, { activity: true });
		await card(page, 'OAuth2 login with Google and GitHub').click();
		await settle(page);
		await timelineTab(page).click();
		await settle(page);
		const timeline = page.getByRole('region', { name: 'Session activity timeline' });
		const filters = page.getByRole('group', { name: 'Timeline event filters' });

		await filters.getByRole('button', { name: 'Errors' }).click();
		await expect(timeline.locator('.event-clip')).toHaveCount(2);
		await filters.getByRole('button', { name: 'All' }).click();
		await filters.getByRole('button', { name: 'Files' }).click();
		await expect(page.locator('.track-label-full')).toHaveText(['Files']);
		await page.getByRole('searchbox').fill('no such event');
		await expect(page.getByText('No events match the current filters.')).toBeVisible();
		await page.getByRole('button', { name: 'Clear filters' }).click();
		await expect(timeline.locator('.event-clip')).toHaveCount(11);

		await page.getByRole('tab', { name: /^Conversation/ }).click();
		await settle(page);
		await expect(page.locator('.conversation-area')).toBeVisible();
		await expect(timeline).toHaveCount(0);
		await expect(page.locator('.nav-map-side .panel-title', { hasText: 'Navigation' })).toBeVisible();
		await expectNoUnhandledCommands(page);
	});

	test('no tab and no empty shell without activity', async ({ page }) => {
		// The harness serves activity for one session only; others get none.
		await openClassic(page, { activity: true });
		await card(page, 'Dashboard table perf').click();
		await settle(page);
		await expect(page.getByRole('tablist', { name: 'Session preview mode' })).toHaveCount(0);
		await expect(page.locator('.timeline-shell')).toHaveCount(0);
		await expectNoUnhandledCommands(page);
	});

	test('no tab and no read in the narrow layout', async ({ page }) => {
		await openClassic(page, { activity: true });
		await page.setViewportSize({ width: 600, height: 700 });
		await card(page, 'OAuth2 login with Google and GitHub').click();
		await settle(page);
		await expect(page.getByRole('tablist', { name: 'Session preview mode' })).toHaveCount(0);
		const reads = await page.evaluate(() => window.__C9_VISUAL_CALLS__?.get_session_activity ?? 0);
		expect(reads, 'no transcript read for a timeline nobody can see').toBe(0);
		await expectNoUnhandledCommands(page);
	});
});
