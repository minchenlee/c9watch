import { expect, test, type Page } from '@playwright/test';
import { expectNoUnhandledCommands, openClassic, settle, snapOrSkipWithoutBaseline } from '../harness/classic';

const card = (page: Page, title: string) => page.locator('.session-card', { hasText: title });
const timelineTab = (page: Page) => page.getByRole('tab', { name: /^Timeline/ });
const playButton = (page: Page) => page.getByRole('button', { name: /timeline replay$/ });

async function openTimeline(page: Page): Promise<void> {
	await card(page, 'OAuth2 login with Google and GitHub').click();
	await settle(page);
	await timelineTab(page).click();
	await settle(page);
}

test.describe('horizontal session timeline', () => {
	test('timeline from the activity contract', async ({ page }, testInfo) => {
		await openClassic(page, { activity: true });
		await card(page, 'OAuth2 login with Google and GitHub').click();
		await settle(page);

		const conversation = page.getByRole('tab', { name: /^Conversation/ });
		await expect(conversation).toHaveAttribute('aria-selected', 'true');
		// The tabs' names keep every count; on screen only the failed events' count shows, in red.
		await expect(conversation).toHaveAccessibleName('Conversation, 11 messages');
		await expect(timelineTab(page)).toHaveAccessibleName('Timeline, 11 events, 2 errors');
		await expect(conversation.locator('.view-count')).toHaveCount(0);
		await expect(timelineTab(page).locator('.view-count')).toHaveText(['2']);
		await expect(timelineTab(page).locator('.view-count.error')).toHaveAttribute('title', '2 errors');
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
		const inspector = page.getByRole('region', { name: 'Event', exact: true });
		await expect(inspector).toBeVisible();
		await expect(inspector.getByText('Recorded', { exact: true }).first()).toBeVisible();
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
		// The row is as tall as the panel header rows below it.
		const rowBox = (await page.locator('.view-switch-side').boundingBox())!;
		const headerBox = (await page.locator('.nav-map-side .panel-header').boundingBox())!;
		expect(Math.abs(rowBox.height - headerBox.height)).toBeLessThan(1);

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

	test('inspecting a clip', async ({ page }, testInfo) => {
		await openClassic(page, { activity: true });
		await card(page, 'OAuth2 login with Google and GitHub').click();
		await settle(page);
		await timelineTab(page).click();
		await settle(page);
		const timeline = page.getByRole('region', { name: 'Session activity timeline' });
		const inspector = page.getByRole('region', { name: 'Event', exact: true });

		await timeline.getByRole('button', { name: /^Commands: npm run check,/ }).click();
		await settle(page);
		await expect(inspector.locator('dd', { hasText: 'Turn 2 › Command' })).toBeVisible();
		await expect(inspector.locator('dd.status-error')).toHaveText('Error');
		await expect(inspector.getByRole('tab')).toHaveText(['summary', 'payload', 'schema', 'timing']);
		await inspector.getByRole('tab', { name: 'timing' }).click();
		await expect(inspector.locator('dd', { hasText: '12.0s' })).toBeVisible();
		await snapOrSkipWithoutBaseline(page, testInfo, 'overlay-timeline-inspect');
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

	test('Space plays only from the canvas, the playback bar or the page', async ({ page }) => {
		await openClassic(page, { activity: true });
		await openTimeline(page);
		const timeline = page.getByRole('region', { name: 'Session activity timeline' });
		const inspector = page.getByRole('region', { name: 'Event', exact: true });
		await expect(playButton(page)).toHaveAccessibleName('Play timeline replay');

		// A tab outside the timeline: Space activates the tab, nothing plays.
		const timing = inspector.getByRole('tab', { name: 'timing' });
		await timing.focus();
		await page.keyboard.press('Space');
		await expect(timing).toHaveAttribute('aria-selected', 'true');
		await expect(playButton(page)).toHaveAccessibleName('Play timeline replay');

		// A clip is a button: Space selects it.
		const clip = timeline.getByRole('button', { name: /^Commands: npm run check,/ });
		await clip.focus();
		await page.keyboard.press('Space');
		await expect(clip).toHaveAttribute('aria-current', 'true');
		await expect(playButton(page)).toHaveAccessibleName('Play timeline replay');

		// The search field types a space.
		await page.getByRole('searchbox').focus();
		await page.keyboard.press('Space');
		await expect(page.getByRole('searchbox')).toHaveValue(' ');
		await expect(playButton(page)).toHaveAccessibleName('Play timeline replay');
		await page.getByRole('searchbox').fill('');

		// The switch's tabs, outside the timeline, keep Space too.
		const conversationTab = page.getByRole('tab', { name: /^Conversation/ });
		await conversationTab.focus();
		await page.keyboard.press('Space');
		await expect(conversationTab).toHaveAttribute('aria-selected', 'true');
		await timelineTab(page).click();
		await settle(page);

		// The canvas: Space plays and pauses.
		await page.getByRole('region', { name: /^Timeline canvas/ }).focus();
		await page.keyboard.press('Space');
		await expect(playButton(page)).toHaveAccessibleName('Pause timeline replay');
		await page.keyboard.press('Space');
		await expect(playButton(page)).toHaveAccessibleName('Play timeline replay');

		// Focus on the page itself: Space plays.
		await page.evaluate(() => (document.activeElement as HTMLElement | null)?.blur());
		await page.keyboard.press('Space');
		await expect(playButton(page)).toHaveAccessibleName('Pause timeline replay');
		await expectNoUnhandledCommands(page);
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

	test('a 20k-event session: clips drawn near the viewport, fast playhead and zoom', async ({ page }, testInfo) => {
		test.setTimeout(120_000);
		await openClassic(page, { activity: true, activityEvents: 20_000 });
		await card(page, 'OAuth2 login with Google and GitHub').click();
		await settle(page);
		await expect(timelineTab(page)).toHaveAccessibleName(/^Timeline, [\d,]+ events/);

		const opened = Date.now();
		await timelineTab(page).click();
		const timeline = page.getByRole('region', { name: 'Session activity timeline' });
		await expect(timeline.locator('.event-clip').first()).toBeVisible();
		const openMs = Date.now() - opened;

		const drawn = () => timeline.locator('.event-clip').count();
		const atStart = await drawn();
		expect(atStart, 'only clips near the viewport are drawn').toBeLessThan(3000);
		expect(atStart).toBeGreaterThan(0);

		// Scrolling moves the window: other clips, still a bounded number.
		const canvas = page.getByRole('region', { name: /^Timeline canvas/ });
		await canvas.evaluate((element) => {
			element.scrollLeft = 0;
			element.dispatchEvent(new Event('scroll'));
		});
		await expect(timeline.locator('.event-clip').first()).toBeVisible();
		expect(await drawn()).toBeLessThan(3000);

		// Keyboard: arrows walk a track, past the drawn window when needed.
		const first = timeline.locator('.timeline-track .event-clip').first();
		const firstTitle = await first.getAttribute('data-clip-id');
		await first.focus();
		for (let i = 0; i < 5; i += 1) await page.keyboard.press('ArrowRight');
		const focusedId = await page.evaluate(() => (document.activeElement as HTMLElement | null)?.dataset.clipId ?? null);
		expect(focusedId).not.toBeNull();
		expect(focusedId).not.toBe(firstTitle);
		await expect(timeline.locator(`[data-clip-id="${focusedId}"]`)).toHaveAttribute('aria-current', 'true');

		// Timings, taken on the test side (the page's clock is fake): each step
		// is one round trip that changes the state, waits for Svelte's update
		// (microtasks) and forces a layout; a no-op round trip is subtracted.
		const timeSteps = async (steps: number, action: 'noop' | 'playhead' | 'zoom') => {
			const started = performance.now();
			for (let step = 1; step <= steps; step += 1) {
				await page.evaluate(async ({ action, step, steps }) => {
					if (action === 'playhead') {
						const range = document.querySelector<HTMLInputElement>('.scrubber input')!;
						range.value = String((Number(range.max) * step) / (steps + 1));
						range.dispatchEvent(new Event('input', { bubbles: true }));
					} else if (action === 'zoom') {
						const scroller = document.querySelector<HTMLElement>('.timeline-scroll')!;
						const box = scroller.getBoundingClientRect();
						scroller.dispatchEvent(new WheelEvent('wheel', { deltaY: -120, ctrlKey: true, clientX: box.left + 200, clientY: box.top + 50, bubbles: true, cancelable: true }));
					}
					for (let i = 0; i < 5; i += 1) await Promise.resolve();
					void document.body.offsetHeight;
				}, { action, step, steps });
			}
			return (performance.now() - started) / steps;
		};
		const noop = await timeSteps(20, 'noop');
		const playheadMs = Math.max(0, (await timeSteps(20, 'playhead')) - noop);
		const zoomMs = Math.max(0, (await timeSteps(5, 'zoom')) - noop);
		const afterZoom = await drawn();
		const note = `open ${openMs} ms (incl. harness), playhead ${playheadMs.toFixed(1)} ms/step, zoom ${zoomMs.toFixed(1)} ms/step, clips drawn ${atStart} at open, ${afterZoom} after zoom`;
		testInfo.annotations.push({ type: 'timings', description: note });
		console.log(`[timeline 20k] ${note}`);
		expect(playheadMs, 'a playhead move').toBeLessThan(100);
		expect(zoomMs, 'a zoom step').toBeLessThan(1000);
		expect(afterZoom).toBeLessThan(3000);
		await expectNoUnhandledCommands(page);
	});

	test('no number on the tabs when no event failed', async ({ page }) => {
		await openClassic(page, { activity: true, activityWithoutErrors: true });
		await card(page, 'OAuth2 login with Google and GitHub').click();
		await settle(page);
		await expect(timelineTab(page)).toHaveAccessibleName('Timeline, 11 events');
		await expect(page.getByRole('tablist', { name: 'Session preview mode' }).locator('.view-count')).toHaveCount(0);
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
