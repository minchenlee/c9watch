import { expect, test, type Page } from '@playwright/test';
import { chooseOption, expectNoUnhandledCommands, openClassic, openTab, settle, snap, snapOrSkipWithoutBaseline } from '../harness/classic';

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
		await chooseOption(sort, 'Project (A–Z)');
		await chooseOption(sort, 'Tree');
		await settle(page);
		const tree = page.getByRole('list', { name: 'Session tree' });
		// Session and subagent rows; the MSGS rows are checked on their own.
		const rows = tree.locator('.tree-row:not(.messages)');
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
		// Child sessions in key order: the Claude Code session the Codex
		// session started (`claudeCode:…`), then the Codex thread.
		expect([at('Rewrite the init wizard prompts'), at('style-checker')])
			.toEqual([at('Init wizard copy review') + 1, at('Init wizard copy review') + 2]);
		// Sessions another session's command started, also across providers.
		await expect(children('Summarize the failing test output')).toContainText('LAUNCHED');
		await expect(children('Summarize the failing test output')).toHaveClass(/child/);
		await expect(children('Rewrite the init wizard prompts')).toContainText('LAUNCHED');
		expect(at('Summarize the failing test output')).toBe(at('OAuth2 login with Google and GitHub') + 1);
		// A Codex thread matched by command only: dashed, labelled INFERRED.
		await expect(children('Run clippy and fix the warnings')).toContainText('INFERRED');
		await expect(children('Run clippy and fix the warnings')).toHaveClass(/inferred/);
		// Agent messages: one MSGS row, last under the session. A peer with a
		// live session shows its title; a name only is in italics.
		const msgs = tree.locator(':scope > li').filter({ hasText: 'Dashboard table perf' })
			.locator(':scope > ul > li.messages .tree-row');
		await expect(msgs).toContainText('MSGS');
		await expect(msgs.locator('.peer')).toHaveText(['perf-reviewer', 'ui-tester', 'docs-writer', 'Profile the virtual list', 'a7f03b2c…']);
		await expect(msgs.locator('.peer.name-only')).toHaveText(['ui-tester', 'docs-writer', 'Profile the virtual list', 'a7f03b2c…']);
		await expect(msgs).toContainText('perf-reviewer 8');
		await expect(tree.locator('li.messages .tree-row', { hasText: 'Rate limiter cache backend 3' })).toHaveCount(1);
		// An agent ID: the subagent's description when the backend found one,
		// else the first 8 characters.
		await expect(msgs.locator('.peer').nth(3)).toHaveText('Profile the virtual list');
		await expect(msgs.locator('.peer').nth(4)).toHaveText('a7f03b2c…');
		await expect(msgs.locator('.peer').nth(4)).toHaveAttribute('title', /a7f03b2c9d1e4f56/);
		// Ended `claude -p` runs (derived-from): after the live children, newest first.
		const ended = rows.filter({ hasText: 'Summarize the CI log for the flaky callback test' });
		await expect(ended).toContainText('LAUNCHED');
		await expect(ended).toContainText('Ended');
		expect([at('Summarize the CI log'), at('List the OAuth scopes')])
			.toEqual([at('Review the OAuth callback for token leaks') + 1, at('Review the OAuth callback for token leaks') + 2]);
		await expect.poll(() => page.evaluate(() => localStorage.getItem('monitorSort'))).toBe('tree');
		await expect
			.poll(() => page.evaluate(() => localStorage.getItem('monitorSortBeforeTree')))
			.toBe('project');

		// Nested lists: a child row sits in the list of its parent's item.
		const leadItem = tree.locator(':scope > li').filter({ hasText: 'Dashboard table perf' });
		await expect(leadItem.locator(':scope > ul > li:not(.messages)').filter({ hasText: 'perf-reviewer' })).toHaveCount(1);
		await expect(tree.locator(':scope > li > ul > li:not(.messages)', { hasText: 'perf-reviewer' })).toHaveCount(1);

		// A view button leaves the tree view, back to the sort chosen before.
		await page.getByTitle('Group by Project').click();
		await expect(page.locator('.session-tree')).toHaveCount(0);
		await expect(sort).toHaveAttribute('data-value', 'project');
		await chooseOption(sort, 'Tree');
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
		await expect(sort).toHaveAttribute('data-value', 'tree');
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
		await expect(sort).toHaveAttribute('data-value', 'tree');
		// No sort was saved before the tree: back to the default one.
		await page.getByTitle('Show All').click();
		await expect(page.locator('.session-tree')).toHaveCount(0);
		await expect(sort).toHaveAttribute('data-value', 'attention');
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
		await chooseOption(sort, 'Project (A–Z)');
		await expect(projects).toHaveText(['api-server', 'cli-tools', 'web-app']);
		await chooseOption(sort, 'Last active');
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

		await expect(sort).toHaveAttribute('data-value', 'last-active');
		await expect(attention).toHaveText([
			/OAuth2 login with Google and GitHub/,
			/Rate limiter cache backend/
		]);
		await chooseOption(sort, 'Project (A–Z)');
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
		await page.getByRole('dialog').getByRole('button', { name: 'Stop session' }).click();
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

	test('messages other agents sent are not shown as the person\'s', async ({ page }, testInfo) => {
		await openClassic(page, { agentMessages: true });
		await card(page, 'OAuth2 login with Google and GitHub').click();
		await settle(page);
		const bubbles = page.locator('.message-bubble');
		// Herdr Core: the sender's terminal name, without the wrapper.
		const review = bubbles.filter({ hasText: 'The access token is written' });
		await expect(review.locator('.message-role')).toHaveText('Agent message');
		await expect(review.locator('.sender-name')).toHaveText('review');
		await expect(review).not.toContainText('hc from');
		// Two pasted in one turn: each under its sender.
		const two = bubbles.filter({ hasText: '12 of 12 callback tests pass.' });
		await expect(two.locator('.sender-name')).toHaveText(['tests', 'deploy']);
		await expect(two).not.toContainText('pasted_content');
		// A teammate's.
		await expect(bubbles.filter({ hasText: 'The README has the new login steps.' }).locator('.sender-name')).toHaveText('docs-writer');
		// A person who quotes a block is still the author.
		const quoted = bubbles.filter({ hasText: 'Also add the GitHub provider' });
		await expect(quoted.locator('.message-role')).toHaveText('You');
		await expect(bubbles.filter({ hasText: 'Add OAuth2 login with Google and GitHub providers' }).locator('.message-role')).toHaveText('You');
		await snapOrSkipWithoutBaseline(page, testInfo, 'overlay-agent-messages');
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

	test('tool calls read as one line each, with their results folded in', async ({ page }, testInfo) => {
		await openClassic(page, { activity: true });
		await card(page, 'OAuth2 login with Google and GitHub').click();
		await settle(page);
		await page.getByRole('dialog').getByTitle('Show Tools', { exact: true }).click();
		await settle(page);
		const call = (id: string) => page.locator(`.tool-slot[data-tool-call="${id}"]`);
		const row = (id: string) => call(id).locator('.tool-row');
		// The nine calls make one run; every result sits in its call.
		await expect(page.locator('.tool-run-head', { hasText: '9 calls' })).toHaveText(/9 calls · 3 files changed · 2 failed/);
		await expect(page.locator('.tool-row.lone')).toHaveCount(0);
		// What each line says.
		await expect(row('call-8').locator('.arg')).toHaveText('npm run check');
		await expect(row('call-8').locator('.facts')).toHaveText('12.0s · failed');
		await expect(row('call-3').locator('.arg')).toHaveText('src/b.rs');
		await expect(row('call-4').locator('.facts')).toHaveText('+3 −2');
		await expect(row('toolu_r1').locator('.facts')).toHaveText('30 lines');
		await expect(row('toolu_t1').locator('.arg')).toHaveText('Install passport strategy');
		await expect(row('toolu_m1').locator('.tool')).toHaveText('github');
		await expect(row('call-99').locator('.facts')).toHaveText('');
		// Failures open by themselves; the rest open on a click.
		await expect(row('call-8')).toHaveAttribute('aria-expanded', 'true');
		await expect(call('call-8').locator('.output')).toContainText("Cannot find name 'env'");
		await expect(row('call-6')).toHaveAttribute('aria-expanded', 'true');
		await expect(call('call-6').locator('.output')).toHaveText('permission denied');
		await expect(row('call-4')).toHaveAttribute('aria-expanded', 'false');
		await row('call-4').click();
		await expect(call('call-4').locator('.d.add')).toHaveCount(3);
		await row('toolu_t1').click();
		await expect(call('toolu_t1').locator('.todo li')).toHaveCount(4);
		// Navigation names the calls the same way.
		await expect(page.locator('.nav-desktop .nav-text', { hasText: 'Bash npm run check' })).toHaveCount(1);
		await expectNoUnhandledCommands(page);
		// The header buttons fit the card: clicking Show Tools did not scroll
		// the card sideways (it cut the left column off before).
		await expect.poll(() => page.locator('.overlay-card').evaluate((element) => element.scrollLeft)).toBe(0);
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
