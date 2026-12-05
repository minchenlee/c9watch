import { expect, test, type Page } from '@playwright/test';
import { expectNoUnhandledCommands, openClassic, settle, snapOrSkipWithoutBaseline } from '../harness/classic';

const card = (page: Page, title: string) => page.locator('.session-card', { hasText: title });
const timelineTab = (page: Page) => page.getByRole('tab', { name: /^Timeline/ });

async function openTimeline(page: Page): Promise<void> {
	await card(page, 'OAuth2 login with Google and GitHub').click();
	await settle(page);
	await timelineTab(page).click();
	await settle(page);
}

test.describe('session timeline list', () => {
	test('turns, calls and waits from the activity contract', async ({ page }, testInfo) => {
		await openClassic(page, { activity: true });
		await card(page, 'OAuth2 login with Google and GitHub').click();
		await settle(page);

		const conversation = page.getByRole('tab', { name: /^Conversation/ });
		await expect(conversation).toHaveAttribute('aria-selected', 'true');
		// The tab counts calls, and the failed ones apart, as the Conversation tab
		// counts messages: label above, counts below.
		await expect(timelineTab(page)).toHaveAccessibleName('Timeline, 7 calls, 2 errors');
		await expect(timelineTab(page).locator('.view-count')).toHaveText(['7', '· 2 errors']);
		await expect(page.locator('.nav-map-side .panel-title', { hasText: 'Navigation' })).toBeVisible();

		await timelineTab(page).click();
		await settle(page);
		await expect(timelineTab(page)).toHaveAttribute('aria-selected', 'true');
		const timeline = page.getByRole('region', { name: 'Session activity timeline' });
		await expect(timeline).toBeVisible();
		// Both turns failed somewhere, so both start open.
		await expect(timeline.locator('.turn-name')).toHaveText(['Turn 1', 'Turn 2']);
		await expect(timeline.locator('.turn-head[aria-expanded="true"]')).toHaveCount(2);
		await expect(timeline.locator('.wait-divider')).toHaveText(['Waited for you 1m 0s']);
		await expect(timeline.locator('button.row')).toHaveCount(8);
		await expect(timeline.locator('button.row.status-error')).toHaveCount(2);
		await expect(timeline.locator('.strip-turn')).toHaveCount(2);
		// The conversation is hidden, not removed; the inspector takes Navigation's place.
		await expect(page.locator('.conversation-area')).toBeHidden();
		await expect(page.locator('.nav-map-side .panel-title', { hasText: 'Navigation' })).toHaveCount(0);
		await expect(page.getByRole('region', { name: 'Event', exact: true })).toBeVisible();
		await expectNoUnhandledCommands(page);
		await snapOrSkipWithoutBaseline(page, testInfo, 'overlay-timeline');
	});

	test('the switch is the first row of the side column, not in the header', async ({ page }) => {
		await openClassic(page, { activity: true, activitySubagents: true });
		// Short enough for the side column to scroll.
		await page.setViewportSize({ width: 900, height: 200 });
		await card(page, 'OAuth2 login with Google and GitHub').click();
		await settle(page);
		const column = page.locator('.right-column');
		const switcher = page.getByRole('tablist', { name: 'Session preview mode' });
		await expect(column.getByRole('tablist', { name: 'Session preview mode' })).toBeVisible();
		await expect(page.locator('.overlay-header').getByRole('tablist')).toHaveCount(0);
		await expect(page.locator('.overlay-header.has-view-switch')).toHaveCount(0);

		// Full width of the column, two equal tabs, above Navigation.
		const columnBox = (await column.boundingBox())!;
		const switchBox = (await switcher.boundingBox())!;
		const navBox = (await page.locator('.nav-map-side').boundingBox())!;
		expect(switchBox.y).toBeLessThan(navBox.y);
		expect(switchBox.width).toBeGreaterThan(columnBox.width - 40);
		const [first, second] = await Promise.all([
			page.getByRole('tab', { name: /^Conversation/ }).boundingBox(),
			timelineTab(page).boundingBox()
		]);
		expect(Math.abs(first!.width - second!.width)).toBeLessThan(1);

		// It stays in view when the column scrolls.
		const scrolled = await column.evaluate((element) => {
			element.scrollTop = element.scrollHeight;
			return element.scrollTop;
		});
		expect(scrolled, 'the column scrolls at this height').toBeGreaterThan(0);
		expect(Math.round((await switcher.boundingBox())!.y)).toBe(Math.round(switchBox.y));

		// Keyboard: arrows move between the tabs; Tab goes on to the column's panels.
		await column.evaluate((element) => (element.scrollTop = 0));
		const conversation = page.getByRole('tab', { name: /^Conversation/ });
		await conversation.focus();
		await page.keyboard.press('ArrowRight');
		await expect(timelineTab(page)).toBeFocused();
		await expect(timelineTab(page)).toHaveAttribute('aria-selected', 'true');
		await page.keyboard.press('ArrowLeft');
		await expect(conversation).toBeFocused();
		await expect(conversation).toHaveAttribute('aria-selected', 'true');
		// Tab order: only the selected tab is a stop, and the column's panels come after it.
		// (Not pressed: Tab skips buttons in WebKit on macOS unless the system setting is on.)
		await expect(conversation).toHaveAttribute('tabindex', '0');
		await expect(timelineTab(page)).toHaveAttribute('tabindex', '-1');
		const panelAfterSwitch = await conversation.evaluate((tab) => {
			const panel = document.querySelector('.nav-map-side .panel-header');
			return !!panel && !!(tab.compareDocumentPosition(panel) & Node.DOCUMENT_POSITION_FOLLOWING);
		});
		expect(panelAfterSwitch).toBe(true);
		await expectNoUnhandledCommands(page);
	});

	test('inspecting a row', async ({ page }, testInfo) => {
		await openClassic(page, { activity: true });
		await openTimeline(page);
		const timeline = page.getByRole('region', { name: 'Session activity timeline' });
		const inspector = page.getByRole('region', { name: 'Event', exact: true });

		await timeline.locator('button.row', { hasText: 'npm run check' }).click();
		await settle(page);
		await expect(inspector.locator('dd', { hasText: 'Turn 2 › Command' })).toBeVisible();
		await expect(inspector.locator('dd.status-error')).toHaveText('Error');
		await expect(inspector.getByRole('tab')).toHaveText(['summary', 'payload', 'schema', 'timing']);
		await inspector.getByRole('tab', { name: 'timing' }).click();
		await expect(inspector.locator('dd', { hasText: '12.0s' })).toBeVisible();
		await snapOrSkipWithoutBaseline(page, testInfo, 'overlay-timeline-inspect');
	});

	test('filters, collapsing and the return to the conversation', async ({ page }) => {
		await openClassic(page, { activity: true });
		await openTimeline(page);
		const timeline = page.getByRole('region', { name: 'Session activity timeline' });
		const filters = page.getByRole('group', { name: 'Timeline filters' });

		await filters.getByRole('button', { name: /^Failed only/ }).click();
		await expect(timeline.locator('button.row')).toHaveCount(2);
		await filters.getByRole('button', { name: /^Edits/ }).click();
		await expect(timeline.locator('button.row')).toHaveCount(1);
		await filters.getByRole('button', { name: /^All/ }).click();
		await expect(timeline.locator('button.row')).toHaveCount(8);
		await page.getByRole('searchbox').fill('no such event');
		await expect(page.getByText('Nothing matches the filters.')).toBeVisible();
		await page.getByRole('button', { name: 'Clear filters' }).click();
		await expect(timeline.locator('button.row')).toHaveCount(8);

		await timeline.locator('.turn-head').first().click();
		await expect(timeline.locator('button.row')).toHaveCount(2);

		await page.getByRole('tab', { name: /^Conversation/ }).click();
		await settle(page);
		await expect(page.locator('.conversation-area')).toBeVisible();
		await expect(timeline).toHaveCount(0);
		await expect(page.locator('.nav-map-side .panel-title', { hasText: 'Navigation' })).toBeVisible();
		await expectNoUnhandledCommands(page);
	});

	test('a real-looking session: prompts as headings, tools, merged runs, no cd', async ({ page }, testInfo) => {
		await openClassic(page, { activity: true, activityRich: true });
		await openTimeline(page);
		const timeline = page.getByRole('region', { name: 'Session activity timeline' });
		await expect(timeline.locator('.turn-prompt').first()).toHaveText('Add a README section on installing the CLI');
		await expect(timeline.locator('.wait-divider')).toHaveText(['Waited for you 14h 12m', 'Waited for you 31m 30s']);
		// Waits take a small fixed width in the strip.
		await expect(timeline.locator('.strip-wait')).toHaveText(['14h', '31m']);
		await expect(timeline.locator('button.row', { hasText: 'Read ×3' })).toBeVisible();
		await expect(timeline.locator('button.row', { hasText: 'notion · search hand-off' })).toBeVisible();
		await expect(timeline.locator('button.row .label', { hasText: 'cd /Users' })).toHaveCount(0);
		// A merged run opens into its calls.
		await timeline.locator('button.row', { hasText: 'Read ×3' }).click();
		await expect(timeline.locator('button.row .label.nested')).toHaveText(['Read HANDOFF.md', 'Read src/index.ts', 'Read src/auth/providers.ts']);
		await expectNoUnhandledCommands(page);
		await snapOrSkipWithoutBaseline(page, testInfo, 'overlay-timeline-rich');
	});

	test('a subagent preview keeps the saved Timeline choice', async ({ page }) => {
		await openClassic(page, { activity: true, activitySubagents: true });
		await openTimeline(page);
		await expect(timelineTab(page)).toHaveAttribute('aria-selected', 'true');

		await page.locator('.subagent-row', { hasText: 'Find the config loader' }).click();
		await settle(page);
		// The preview takes the conversation area; the switch hides meanwhile.
		await expect(page.getByRole('tablist', { name: 'Session preview mode' })).toHaveCount(0);
		await expect(page.locator('.timeline-shell')).toHaveCount(0);

		await page.getByRole('button', { name: '← Back to conversation' }).click();
		await settle(page);
		await expect(timelineTab(page)).toHaveAttribute('aria-selected', 'true');
		await expect(page.getByRole('region', { name: 'Session activity timeline' })).toBeVisible();
		await expectNoUnhandledCommands(page);
	});

	test('a 20k-event session opens quickly with only the open turns drawn', async ({ page }, testInfo) => {
		test.setTimeout(120_000);
		await openClassic(page, { activity: true, activityEvents: 20_000 });
		await card(page, 'OAuth2 login with Google and GitHub').click();
		await settle(page);
		await expect(timelineTab(page)).toHaveAccessibleName(/^Timeline, [\d,]+ calls/);

		const opened = Date.now();
		await timelineTab(page).click();
		const timeline = page.getByRole('region', { name: 'Session activity timeline' });
		await expect(timeline.locator('.turn').first()).toBeVisible();
		const openMs = Date.now() - opened;
		const rows = await timeline.locator('button.row').count();
		testInfo.annotations.push({ type: 'timings', description: `open ${openMs} ms (incl. harness), ${rows} rows drawn` });
		expect(rows, 'collapsed turns draw no rows').toBeLessThan(3000);
		expect(openMs).toBeLessThan(15_000);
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
		// Not even in the hidden side column.
		await expect(page.locator('.view-switch-side')).toHaveCount(0);
		const reads = await page.evaluate(() => window.__C9_VISUAL_CALLS__?.get_session_activity ?? 0);
		expect(reads, 'no transcript read for a timeline nobody can see').toBe(0);
		await expectNoUnhandledCommands(page);
	});
});
