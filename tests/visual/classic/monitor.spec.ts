import { existsSync } from 'node:fs';
import { expect, test, type Page } from '@playwright/test';
import { expectNoUnhandledCommands, openClassic, openTab, settle, snap } from '../harness/classic';

const card = (page: Page, title: string) => page.locator('.session-card', { hasText: title });

test.describe('monitor tab', () => {
	test('grouped by project', async ({ page }) => {
		await openClassic(page);
		await snap(page, 'monitor-project');
	});

	test('updates the active turn timer and hides card fields independently', async ({ page }) => {
		await openClassic(page, { monitorMetadata: true });
		const codexCard = card(page, 'Init wizard copy review');
		const duration = codexCard.getByTitle(/^Working since/);
		const observed = card(page, 'Dashboard table perf').getByTitle(/^Observed working since/);

		await expect(codexCard.getByTitle('gpt-6.1-sol · high')).toBeVisible();
		await expect(duration).toHaveText('Working 1m 15s');
		await expect(observed).toHaveText('Working 0s');
		await page.clock.runFor(1000);
		await expect(duration).toHaveText('Working 1m 16s');
		await expect(observed).toHaveText('Working 1s');

		await openTab(page, 'SETTINGS');
		await page.getByRole('navigation', { name: 'Settings sections' })
			.getByRole('button', { name: 'Monitor', exact: true }).click();
		await page.getByRole('checkbox', { name: 'Model', exact: true }).uncheck();
		const timerToggle = page.getByRole('checkbox', { name: 'Working duration' });
		await timerToggle.uncheck();
		await timerToggle.blur();
		await openTab(page, 'MONITOR');

		await expect(codexCard.getByTitle('high', { exact: true })).toBeVisible();
		await expect(codexCard.getByText('gpt-6.1-sol')).toHaveCount(0);
		await expect(duration).toHaveCount(0);
		const saved = await page.evaluate(() =>
			JSON.parse(localStorage.getItem('c9watch.monitorCardPreferences.v1') ?? '{}')
		);
		expect(saved).toMatchObject({ model: false, reasoningEffort: true, workingDuration: false });
	});

	test('sorts project groups and remembers the selected order', async ({ page }) => {
		await openClassic(page);
		const sort = page.getByRole('combobox', { name: 'Sort sessions' });
		const projects = page.locator('.project-section .project-name');

		await expect(projects).toHaveText(['api-server', 'web-app', 'cli-tools']);
		await sort.selectOption('project');
		await expect(projects).toHaveText(['api-server', 'cli-tools', 'web-app']);
		await sort.selectOption('last-active');
		await expect(projects).toHaveText(['cli-tools', 'web-app', 'api-server']);
		await expect.poll(() => page.evaluate(() => localStorage.getItem('monitorSort')))
			.toBe('last-active');
	});

	test('sorts sessions within a status group by last activity', async ({ page }) => {
		await openClassic(page, { storage: { sessionViewMode: 'all', monitorSort: 'last-active' } });
		const sort = page.getByRole('combobox', { name: 'Sort sessions' });
		const attention = page.locator('.project-section')
			.filter({ has: page.locator('.status-header.attention') })
			.locator('.session-card');

		await expect(sort).toHaveValue('last-active');
		await expect(attention).toHaveText([
			/OAuth2 login with Google and GitHub/,
			/Rate limiter cache backend/
		]);
		await sort.selectOption('project');
		await expect(attention).toHaveText([
			/Rate limiter cache backend/,
			/OAuth2 login with Google and GitHub/
		]);
	});

	test('grouped by project, tall window shows every card', async ({ page }) => {
		await page.setViewportSize({ width: 900, height: 1500 });
		await openClassic(page);
		await snap(page, 'monitor-project-tall');
	});

	test('grouped by status', async ({ page }) => {
		await page.setViewportSize({ width: 900, height: 1500 });
		await openClassic(page, { storage: { sessionViewMode: 'all' } });
		await snap(page, 'monitor-all');
	});

	test('dense board', async ({ page }) => {
		await openClassic(page, { storage: { sessionViewMode: 'dense' } });
		await snap(page, 'monitor-dense');
	});

	test('dense board, one line per session', async ({ page }) => {
		await openClassic(page, { storage: { sessionViewMode: 'dense', sessionViewCompact: 'true' } });
		await snap(page, 'monitor-dense-compact');
	});

	test('compact cards', async ({ page }) => {
		await page.setViewportSize({ width: 900, height: 1100 });
		await openClassic(page, { storage: { sessionViewCompact: 'true' } });
		await snap(page, 'monitor-compact');
	});

	test('no sessions', async ({ page }) => {
		await openClassic(page, { sessions: 'empty' });
		await snap(page, 'monitor-empty');
	});

	test('narrow window', async ({ page }) => {
		await page.setViewportSize({ width: 600, height: 700 });
		await openClassic(page);
		await snap(page, 'monitor-narrow');
	});

	test('light system color scheme', async ({ page }) => {
		await page.emulateMedia({ colorScheme: 'light' });
		await openClassic(page);
		await snap(page, 'monitor-light-scheme');
	});

	test('in-app toast after a failed stop', async ({ page }) => {
		await openClassic(page, { stopError: 'The session process changed. Refresh and try again.' });
		await card(page, 'Rate limiter cache backend').getByRole('button', { name: 'STOP' }).click();
		await settle(page);
		await snap(page, 'monitor-toast');
	});
});

test.describe('expanded card overlay', () => {
	test('long conversation with subagents and tasks', async ({ page }) => {
		await openClassic(page);
		await page.setViewportSize({ width: 900, height: 1500 });
		await card(page, 'Dashboard table perf').click();
		await settle(page);
		await page.setViewportSize({ width: 900, height: 600 });
		await settle(page);
		await snap(page, 'overlay-long-conversation');
	});

	test('approval session', async ({ page }) => {
		await openClassic(page);
		await card(page, 'OAuth2 login with Google and GitHub').click();
		await settle(page);
		await snap(page, 'overlay-approval');
	});

	test('narrow window', async ({ page }) => {
		await openClassic(page);
		await page.setViewportSize({ width: 900, height: 1500 });
		await card(page, 'Dashboard table perf').click();
		await page.setViewportSize({ width: 600, height: 700 });
		await settle(page);
		await snap(page, 'overlay-narrow');
	});

	test('activity timeline', async ({ page }, testInfo) => {
		await openClassic(page, { activity: true });
		await card(page, 'OAuth2 login with Google and GitHub').click();
		await settle(page);
		const panel = page.locator('.activity-side-panel');
		const header = panel.getByRole('button', { name: /Activity/ });
		// Closed (the default): the header alone, counting the listed events.
		await expect(header).toHaveAttribute('aria-expanded', 'false');
		await expect(header).toContainText('11');
		await expect(panel).not.toContainText('files changed');
		await expect(panel.getByRole('region')).toHaveCount(0);
		await header.click();
		await settle(page);
		await expect(panel).toContainText('2 files changed · 2 commands · 1 subagent · waited 1m 30s · $0.03');
		await expect(panel).not.toContainText('Waiting for you');
		const region = page.getByRole('region', { name: 'Activity timeline' });
		await expect(region).toHaveAttribute('tabindex', '0');
		await expect(region.getByRole('listitem')).toHaveCount(13);
		await expect(region.locator('time').first()).toHaveText(/^\d\d:\d\d\s[AP]M$/);
		await expectNoUnhandledCommands(page);
		// The baseline comes from macOS CI only (the "Visual baseline" workflow).
		// Until the PNG is committed, a comparing run checks the content above
		// and skips the screenshot, visibly; a run that may write snapshots
		// (--update-snapshots=missing, changed or all) writes it.
		const hasBaseline = existsSync(testInfo.snapshotPath('overlay-activity.png'));
		const canWrite = ['missing', 'changed', 'all'].includes(testInfo.config.updateSnapshots);
		if (!hasBaseline && !canWrite) {
			const note = 'overlay-activity.png has no committed baseline, so its screenshot is not compared yet. Make it with the "Visual baseline" workflow (tests/visual/README.md).';
			if (process.env.CI) console.log(`::warning title=Visual baseline missing::${note}`);
			test.skip(true, note);
		}
		await snap(page, 'overlay-activity');
	});

	test('activity timeline is not read in the narrow layout', async ({ page }) => {
		await openClassic(page, { activity: true });
		await page.setViewportSize({ width: 600, height: 700 });
		await card(page, 'OAuth2 login with Google and GitHub').click();
		await settle(page);
		const reads = await page.evaluate(() => window.__C9_VISUAL_CALLS__?.get_session_activity ?? 0);
		expect(reads, 'no transcript read for a panel nobody can see').toBe(0);
		await expectNoUnhandledCommands(page);
	});
});
