import { expect, test, type Page } from '@playwright/test';
import { expectNoUnhandledCommands, openClassic, openTab, settle, snap, snapOrSkipWithoutBaseline } from '../harness/classic';

const card = (page: Page, title: string) => page.locator('.session-card', { hasText: title });

test.describe('monitor tab', () => {
	test('grouped by project', async ({ page }) => {
		await openClassic(page);
		await snap(page, 'monitor-project');
	});

	test('tree view: children under the session that started them', async ({ page }, testInfo) => {
		await openClassic(page, { tree: true });
		// The default view does not change: the teammate and the Codex thread
		// are not cards of their own, and nothing reads subagents.
		await expect(page.locator('.session-tree')).toHaveCount(0);
		const sort = page.getByRole('combobox', { name: 'Sort sessions' });
		// A list sort chosen before the tree comes back when the tree is left.
		await sort.selectOption('project');
		await sort.selectOption('tree');
		await settle(page);
		const tree = page.getByRole('list', { name: 'Session tree' });
		const rows = tree.locator('.tree-row');
		// Roots in attention order; children under their parent.
		const lead = rows.filter({ hasText: 'Dashboard table perf' });
		await expect(lead).not.toHaveClass(/child/);
		const children = (text: string) => rows.filter({ hasText: text });
		await expect(children('perf-reviewer')).toContainText('MATE');
		await expect(children('perf-reviewer')).toHaveClass(/child/);
		await expect(children('Benchmark the table with 10k rows')).toContainText('SUBAGENT');
		await expect(children('Benchmark the table with 10k rows')).toContainText('Running');
		// Completed more than a minute ago: gone, as in the expanded card.
		await expect(children('Find every caller of useRows')).toHaveCount(0);
		await expect(children('style-checker')).toContainText('THREAD');
		await expect(children('style-checker')).toContainText('Ready');
		// The teammate, then the subagent, right after the lead.
		const texts = await rows.allInnerTexts();
		const at = (text: string) => texts.findIndex((t) => t.includes(text));
		expect([at('perf-reviewer'), at('Benchmark the table')])
			.toEqual([at('Dashboard table perf') + 1, at('Dashboard table perf') + 2]);
		expect(at('style-checker')).toBe(at('Init wizard copy review') + 1);
		await expect.poll(() => page.evaluate(() => localStorage.getItem('monitorSort'))).toBe('tree');
		await expect
			.poll(() => page.evaluate(() => localStorage.getItem('monitorSortBeforeTree')))
			.toBe('project');

		// Nested lists: a child row sits in the list of its parent's item.
		const leadItem = tree.locator(':scope > li').filter({ hasText: 'Dashboard table perf' });
		await expect(leadItem.locator(':scope > ul > li').filter({ hasText: 'perf-reviewer' })).toHaveCount(1);
		await expect(tree.locator(':scope > li > ul > li', { hasText: 'perf-reviewer' })).toHaveCount(1);

		// A view button leaves the tree view, back to the sort chosen before.
		await page.getByTitle('Group by Project').click();
		await expect(page.locator('.session-tree')).toHaveCount(0);
		await expect(sort).toHaveValue('project');
		await sort.selectOption('tree');
		await expect(tree).toBeVisible();
		await expectNoUnhandledCommands(page);
		await snapOrSkipWithoutBaseline(page, testInfo, 'monitor-tree');
	});

	test('tree view: keyboard, and a tree saved by an earlier version', async ({ page }) => {
		// Earlier versions saved only `monitorSort`.
		await openClassic(page, { tree: true, storage: { monitorSort: 'tree' } });
		const tree = page.getByRole('list', { name: 'Session tree' });
		await expect(tree).toBeVisible();
		const sort = page.getByRole('combobox', { name: 'Sort sessions' });
		await expect(sort).toHaveValue('tree');
		// A row with an action is a native button in the tab order; it shows
		// the dense board's focus mark and opens with Enter. (On the Monitor,
		// Tab itself is the app's existing shortcut that opens the first
		// session needing attention, so the button is focused directly.)
		const title = tree.getByRole('button', { name: 'Dashboard table perf' });
		await expect(title).toBeEnabled();
		expect(await title.evaluate((el) => (el as HTMLElement).tabIndex)).toBe(0);
		const row = tree.locator('.tree-row', { has: page.getByRole('button', { name: 'Dashboard table perf' }) });
		await expect(row).toHaveCSS('box-shadow', 'none');
		await page.keyboard.press('Shift');
		await title.focus();
		await expect(title).toBeFocused();
		await expect(row).not.toHaveCSS('box-shadow', 'none');
		await expect(page.locator('.overlay-header')).toHaveCount(0);
		await page.keyboard.press('Enter');
		await expect(page.locator('.overlay-header')).toContainText('Dashboard table perf');
	});

	test('tree view: leaving a tree saved by an earlier version', async ({ page }) => {
		await openClassic(page, { tree: true, storage: { monitorSort: 'tree' } });
		const sort = page.getByRole('combobox', { name: 'Sort sessions' });
		await expect(sort).toHaveValue('tree');
		// No sort was saved before the tree: back to the default one.
		await page.getByTitle('Show All').click();
		await expect(page.locator('.session-tree')).toHaveCount(0);
		await expect(sort).toHaveValue('attention');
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
		await expect(page.getByRole('heading', { name: 'No sessions' })).toBeVisible();
		await snap(page, 'monitor-empty');
	});

	test('first scan shows progress, not the empty state', async ({ page }, testInfo) => {
		await openClassic(page, { sessions: 'scanning' });
		const scanning = page.getByRole('status').filter({ hasText: 'Scanning for sessions' });
		await expect(scanning).toBeVisible();
		await expect(scanning.getByRole('list', { name: 'Providers being scanned' }).getByRole('listitem').first()).toBeVisible();
		await expect(page.getByRole('heading', { name: 'No sessions' })).toHaveCount(0);
		await snapOrSkipWithoutBaseline(page, testInfo, 'monitor-scanning');
	});

	test('card badges never overlap, even with model and timer shown', async ({ page }) => {
		await openClassic(page, { monitorMetadata: true });
		const overlaps = await page.locator('.session-card .badge-group').evaluateAll((groups) =>
			groups.flatMap((group) => {
				// The provider stack can shrink below its badge, so compare the badge itself.
				const items = [...group.children].flatMap((el) => (el.classList.contains('provider-stack') ? [...el.children] : [el]));
				// The counters on the right of the row count too.
				const stats = group.parentElement?.querySelector(':scope > .stats-group');
				if (stats) items.push(stats);
				const boxes = items.map((el) => el.getBoundingClientRect());
				const hits: string[] = [];
				for (let i = 0; i < boxes.length; i++)
					for (let j = i + 1; j < boxes.length; j++) {
						const a = boxes[i], b = boxes[j];
						if (a.left < b.right - 0.5 && b.left < a.right - 0.5 && a.top < b.bottom - 0.5 && b.top < a.bottom - 0.5)
							hits.push(`${items[i].textContent?.trim()} / ${items[j].textContent?.trim()}`);
					}
				return hits;
			})
		);
		expect(overlaps).toEqual([]);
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

	test('activity summary', async ({ page }, testInfo) => {
		await openClassic(page, { activity: true });
		await card(page, 'OAuth2 login with Google and GitHub').click();
		await settle(page);
		const panel = page.locator('.activity-side-panel');
		const header = panel.getByRole('button', { name: /Activity/ });
		// Open by default: the summary, and the open wait of the record.
		await expect(header).toHaveAttribute('aria-expanded', 'true');
		await expect(panel).toContainText('2 files changed · 2 commands · 1 subagent · waited 1m 30s · $0.03');
		await expect(panel).toContainText(/Waiting since 1\/1\/2026 12:05\sAM/);
		// No event list any more.
		await expect(panel.locator('ol, li, [role="region"]')).toHaveCount(0);
		await header.click();
		await expect(header).toHaveAttribute('aria-expanded', 'false');
		await expect(panel).not.toContainText('files changed');
		await header.click();
		await expectNoUnhandledCommands(page);
		await snapOrSkipWithoutBaseline(page, testInfo, 'overlay-activity');
	});

	test('tool rows show duration, failure and changed files from the activity', async ({ page }, testInfo) => {
		await openClassic(page, { activity: true });
		await card(page, 'OAuth2 login with Google and GitHub').click();
		await settle(page);
		await page.getByRole('dialog').getByTitle('Show Tools', { exact: true }).click();
		await settle(page);
		const row = (id: string) => page.locator('.message-bubble.tool-use', { hasText: `] ${id} - ` });
		const facts = (id: string) => row(id).locator('.message-facts');
		await expect(facts('call-8')).toHaveText('12.0s · failed');
		await expect(facts('call-8').locator('.message-failed')).toHaveText('failed');
		await expect(facts('call-6')).toHaveText('failed');
		await expect(facts('call-3')).toHaveText('src/b.rs');
		// Matched without anything to add, and not matched: unchanged rows.
		await expect(row('call-1')).toHaveCount(1);
		await expect(facts('call-1')).toHaveCount(0);
		await expect(facts('call-99')).toHaveCount(0);
		// Results and other rows gain nothing.
		await expect(page.locator('.message-bubble:not(.tool-use) .message-facts')).toHaveCount(0);
		await expectNoUnhandledCommands(page);
		await page.locator('.conversation-area').evaluate((element) => (element.scrollTop = element.scrollHeight));
		await snapOrSkipWithoutBaseline(page, testInfo, 'overlay-activity-tool-rows');
	});

	test('activity is not read in the narrow layout', async ({ page }) => {
		await openClassic(page, { activity: true });
		await page.setViewportSize({ width: 600, height: 700 });
		await card(page, 'OAuth2 login with Google and GitHub').click();
		await settle(page);
		const reads = await page.evaluate(() => window.__C9_VISUAL_CALLS__?.get_session_activity ?? 0);
		expect(reads, 'no transcript read for a panel nobody can see').toBe(0);
		await expectNoUnhandledCommands(page);
	});
});

test.describe('reported session', () => {
	const reportedCard = (page: Page) =>
		page.locator('.session-card').filter({ has: page.locator('.provider-badge', { hasText: 'my-agent' }) });

	test('shows its source in the badge and no actions', async ({ page }, testInfo) => {
		await page.setViewportSize({ width: 900, height: 1500 });
		await openClassic(page, { reportedSession: true });
		const reported = reportedCard(page);
		await expect(reported).toHaveCount(1);
		await expect(reported.locator('.provider-badge')).toHaveText('my-agent');
		for (const title of ['Open', 'Stop', 'Rename']) await expect(reported.getByTitle(title, { exact: true })).toHaveCount(0);
		await expectNoUnhandledCommands(page);
		await snapOrSkipWithoutBaseline(page, testInfo, 'monitor-reported');
	});

	test('opens only the kept status, no conversation', async ({ page }, testInfo) => {
		await openClassic(page, { reportedSession: true });
		await reportedCard(page).click();
		await settle(page);
		const dialog = page.getByRole('dialog');
		await expect(dialog.locator('.reported-rows dd').last()).toHaveText('my-agent/run-1');
		await expect(dialog.locator('.reported-rows')).toContainText('shell');
		const conversations = await page.evaluate(() => window.__C9_VISUAL_CALLS__?.get_conversation ?? 0);
		expect(conversations, 'a reported session has no conversation to load').toBe(0);
		await expectNoUnhandledCommands(page);
		await snapOrSkipWithoutBaseline(page, testInfo, 'monitor-reported-overlay');
	});
});

test.describe('harness health', () => {
	// Roadmap M2: one hint line for unverified harnesses, and a status
	// c9watch cannot tell is shown as Unknown with its reason.
	test('harness hint and an uncertain status', async ({ page }, testInfo) => {
		await openClassic(page, { harness: 'attention' });
		const notice = page.locator('.harness-notice');
		await expect(notice).toHaveCount(1);
		await expect(notice).toHaveText(
			'c9watch is not verified with Codex 0.172.0: a status may be wrong. See Settings › About & updates.'
		);
		const status = card(page, 'Dashboard table perf').locator('.status-label');
		await expect(status).toHaveText('Unknown');
		// Owner, 2026-12-04: an uncertain card has its own Unknown group,
		// shown only while one exists (in each project, as the other groups).
		const unknown = page.locator('.status-group', { has: page.locator('.status-header.unknown') });
		await expect(unknown.first().locator('.status-title')).toHaveText('Unknown');
		await expect(unknown.locator('.session-card', { hasText: 'Dashboard table perf' })).toHaveCount(1);
		await expect(status).toHaveAttribute('title', 'Status not understood: the stop reason "new_stop_reason"');
		await snapOrSkipWithoutBaseline(page, testInfo, 'monitor-harness-attention');
	});

	test('no harness hint when every harness is verified', async ({ page }) => {
		await openClassic(page);
		await settle(page);
		await expect(page.locator('.harness-notice')).toHaveCount(0);
		await expect(page.locator('.status-header.unknown')).toHaveCount(0);
		await expectNoUnhandledCommands(page);
	});
});
