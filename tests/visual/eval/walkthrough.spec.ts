/**
 * User walkthrough of the REVIEW tab (PR #299). Not a regression test:
 * it performs each user action, saves a screenshot per step and logs what
 * a user would see, for the evaluation report.
 */
import { test, type Page } from '@playwright/test';
import { advance, openClassic, openTab, settle } from '../harness/classic';

const SHOTS = process.env.SHOTS ?? '/tmp/eval-shots/';
const demo = { storage: { demoMode: 'true' } };

async function shot(page: Page, name: string, opts: { clip?: { x: number; y: number; width: number; height: number }; fullPage?: boolean } = {}) {
	await settle(page);
	await page.screenshot({ path: `${SHOTS}${name}.png`, ...opts });
}
function log(id: string, ...rest: unknown[]) {
	console.log(`[${id}]`, ...rest.map((r) => (typeof r === 'string' ? r.replace(/\s+/g, ' ').trim() : JSON.stringify(r))));
}
const card = (page: Page) => page.getByRole('region', { name: 'Review card' });
const unhandled = (page: Page) => page.evaluate(() => (window as unknown as { __C9_VISUAL_UNHANDLED__?: string[] }).__C9_VISUAL_UNHANDLED__ ?? []);

test.describe('A entry points', () => {
	test('A1 tab click, A2 cmd+2', async ({ page }) => {
		await openClassic(page, demo);
		log('A0', 'tab label', await page.locator('button', { hasText: 'REVIEW' }).first().innerText());
		await shot(page, 'A0-monitor-before', { clip: { x: 0, y: 0, width: 1440, height: 60 } });
		await page.locator('button', { hasText: /^.*REVIEW/ }).first().click();
		await settle(page);
		await shot(page, 'A1-tab-open');
		log('A1', 'selected', await card(page).locator('.h1').innerText());
		await openTab(page, 'MONITOR');
		await openTab(page, 'REVIEW');
		log('A2', 'after cmd+2 selected', await card(page).locator('.h1').innerText());
		await shot(page, 'A2-cmd2');
	});

	test('A3 monitor card mark', async ({ page }) => {
		await openClassic(page, demo);
		const mark = page.locator('.review-mark').first();
		log('A3', 'marks on monitor', await page.locator('.review-mark').count(), 'title', await mark.getAttribute('title'));
		await mark.scrollIntoViewIfNeeded();
		const cardEl = page.locator('.session-card', { has: mark });
		const box = await cardEl.boundingBox();
		if (box) await shot(page, 'A3-monitor-mark', { clip: { x: Math.max(0, box.x - 10), y: Math.max(0, box.y - 10), width: Math.min(1440, box.width + 20), height: box.height + 20 } });
		await mark.hover();
		await mark.click();
		await settle(page);
		log('A3', 'after click selected', await card(page).locator('.h1').innerText());
		await shot(page, 'A3-monitor-mark-opened');
		// Keyboard: can the mark be reached by Tab?
		log('A3', 'mark tabindex', await page.locator('.review-mark').count());
	});

	test('A4 dense row mark', async ({ page }) => {
		await openClassic(page, { storage: { demoMode: 'true', sessionViewMode: 'dense' } });
		const marks = page.locator('.review-mark');
		log('A4', 'marks on dense board', await marks.count());
		await shot(page, 'A4-dense-board');
		if ((await marks.count()) > 0) {
			const m = marks.first();
			const b = await m.boundingBox();
			if (b) await shot(page, 'A4-dense-mark-zoom', { clip: { x: 0, y: Math.max(0, b.y - 60), width: 1440, height: 140 } });
			await m.click();
			await settle(page);
			log('A4', 'after click', await card(page).locator('.h1').innerText());
			await shot(page, 'A4-dense-mark-opened');
		}
		await openClassic(page, { storage: { demoMode: 'true', sessionViewMode: 'dense', sessionViewCompact: 'true' } });
		log('A4', 'marks on compact dense', await page.locator('.review-mark').count());
		await shot(page, 'A4b-dense-compact');
	});

	test('A5 history row mark', async ({ page }) => {
		await openClassic(page, demo);
		await openTab(page, 'HISTORY');
		const marks = page.locator('.review-mark');
		log('A5', 'marks on history', await marks.count());
		await shot(page, 'A5-history');
		if ((await marks.count()) > 0) {
			await marks.first().click();
			await settle(page);
			const reg = card(page);
			log('A5', 'after click: review visible', await reg.count(), (await reg.count()) ? await reg.locator('.h1').innerText() : '');
			await shot(page, 'A5-history-mark-opened');
		}
	});

	test('A5b history row mark, fixture', async ({ page }) => {
		await openClassic(page, { review: true });
		await openTab(page, 'HISTORY');
		const marks = page.locator('.review-mark');
		log('A5b', 'marks on history (fixture)', await marks.count());
		await shot(page, 'A5b-history-fixture');
		if ((await marks.count()) > 0) {
			const row = marks.first();
			log('A5b', 'title', await row.getAttribute('title'));
			await row.click();
			await settle(page);
			log('A5b', 'after click: review visible', await card(page).count(), (await card(page).count()) ? await card(page).locator('.h1').innerText() : '');
			await shot(page, 'A5b-history-mark-opened');
		}
	});
});

test.describe('B list', () => {
	test('B list actions', async ({ page }) => {
		await openClassic(page, demo);
		await openTab(page, 'REVIEW');
		// B1 click select
		await page.locator('.item', { hasText: 'Tune retry backoff' }).click();
		await settle(page);
		log('B1', 'card', await card(page).locator('.h1').innerText(), await card(page).locator('.verdict').innerText());
		await shot(page, 'B1-select-click');
		// B2 keys
		await page.keyboard.press('j');
		log('B2', 'after j', await card(page).locator('.h1').innerText());
		await page.keyboard.press('ArrowDown');
		log('B2', 'after down', await card(page).locator('.h1').innerText());
		await page.keyboard.press('k');
		log('B2', 'after k', await card(page).locator('.h1').innerText());
		for (let i = 0; i < 10; i++) await page.keyboard.press('j');
		log('B2', 'after many j (bottom)', await card(page).locator('.h1').innerText());
		await shot(page, 'B2-keys-bottom');
		// focus check: list item focus ring after keyboard?
		log('B2', 'activeElement', await page.evaluate(() => document.activeElement?.className ?? ''));
		for (let i = 0; i < 10; i++) await page.keyboard.press('k');
		// B3 only flagged
		await page.getByRole('button', { name: /only flagged/ }).click();
		await settle(page);
		log('B3', 'list', await page.locator('aside.list').innerText());
		await shot(page, 'B3-only-flagged');
		await page.getByRole('button', { name: /only flagged/ }).click();
		// B5 refresh
		const refresh = page.locator('.refresh');
		log('B5', 'refresh label', await refresh.innerText(), await refresh.getAttribute('title'));
		await refresh.click();
		await settle(page);
		await shot(page, 'B5-refresh', { clip: { x: 0, y: 40, width: 480, height: 120 } });
		// B6 select a reviewed session
		await page.locator('.item.done', { hasText: 'Refactor session cache' }).click();
		await settle(page);
		log('B6', 'card', await card(page).innerText());
		await shot(page, 'B6-select-reviewed');
		// B4 bulk mark unflagged
		const bulk = page.getByRole('button', { name: /unflagged reviewed/ });
		log('B4', 'bulk label', await bulk.innerText(), await bulk.getAttribute('title'));
		await bulk.hover();
		await shot(page, 'B4-bulk-before', { clip: { x: 0, y: 40, width: 700, height: 900 - 40 } });
		await bulk.click();
		await settle(page);
		log('B4', 'list after', await page.locator('aside.list').innerText(), 'tab', await page.locator('.tab-count').allInnerTexts());
		await shot(page, 'B4-bulk-after');
	});

	test('B7 provider filter', async ({ page }) => {
		await openClassic(page, demo);
		await openTab(page, 'REVIEW');
		// The SHOW dropdown at the top right.
		const combos = page.getByRole('combobox');
		log('B7', 'comboboxes', await combos.count(), await combos.allInnerTexts());
		const show = combos.first();
		await show.click();
		await settle(page);
		log('B7', 'options', await page.getByRole('option').allInnerTexts());
		await shot(page, 'B7-provider-menu');
		await page.getByRole('option', { name: /codex/i }).first().click();
		await settle(page);
		log('B7', 'codex list', await page.locator('aside.list').innerText(), 'tab', await page.locator('.tab-count').allInnerTexts());
		await shot(page, 'B7-provider-codex');
		await show.click();
		const cursor = page.getByRole('option', { name: /cursor/i }).first();
		if (await cursor.count()) {
			await cursor.click();
			await settle(page);
			log('E7', 'cursor list', await page.locator('aside.list').innerText(), 'card', await page.locator('section.card').innerText());
			await shot(page, 'E7-unsupported-cursor');
		}
	});
});

test.describe('C card', () => {
	test('C card reading and rows', async ({ page }) => {
		await openClassic(page, demo);
		await openTab(page, 'REVIEW');
		const c = card(page);
		log('C1', 'verdict', await c.locator('.verdict').innerText(), 'lastrun', await c.locator('.lastrun').innerText(), 'facts', await c.locator('.facts-line').innerText());
		await shot(page, 'C1-card-overview');
		await shot(page, 'C1-card-full', { fullPage: true });
		// Is the card scrollable? Hidden content below the fold?
		log('C1', 'scroll', await c.locator('.card-scroll').evaluate((el) => ({ sh: el.scrollHeight, ch: el.clientHeight })));
		// C4 files more
		await c.locator('.more', { hasText: 'more' }).first().click();
		await settle(page);
		log('C4', 'files after more', await c.locator('.cols > div').first().innerText());
		await c.locator('.card-scroll').evaluate((el) => (el.scrollTop = el.scrollHeight));
		await shot(page, 'C4-files-more');
		await c.locator('.more', { hasText: 'less' }).first().click();
		// C6 commands earlier
		const earlier = c.locator('.more', { hasText: 'earlier' });
		await earlier.click();
		await settle(page);
		log('C6', 'commands after earlier', await c.locator('.cols > div').nth(1).innerText());
		await shot(page, 'C6-commands-earlier');
		await c.locator('.more', { hasText: 'only the last' }).click();
		// C7 also changed row: clickable?
		const also = c.locator('.row:not(.link)', { hasText: 'package-lock.json' });
		log('C7', 'also-changed rows', await also.count(), 'cursor', await also.first().evaluate((el) => getComputedStyle(el).cursor), 'title', await also.first().getAttribute('title'));
		await also.first().click();
		await settle(page);
		log('C7', 'after click timeline open?', await page.locator('section.timeline').count());
		// C3 file row
		await c.locator('.row.link', { hasText: 'src/auth/router.ts' }).hover();
		await shot(page, 'C3-file-row-hover', { clip: { x: 340, y: 560, width: 1100, height: 220 } });
		await c.locator('.row.link', { hasText: 'src/auth/router.ts' }).click();
		await settle(page);
		log('C3', 'banner', await page.locator('.banner').innerText(), 'selected row', await page.locator('.row.selected').allInnerTexts(), 'change', (await page.locator('.change').innerText()).slice(0, 400));
		await shot(page, 'C3-file-row-timeline');
		await page.keyboard.press('Escape');
		await settle(page);
		// C5 command row (failed npm test)
		await card(page).locator('.row.link', { hasText: 'npm test' }).click();
		await settle(page);
		log('C5', 'banner', await page.locator('.banner').innerText(), 'change', (await page.locator('.change').innerText()).slice(0, 500));
		await shot(page, 'C5-command-row-timeline');
		await page.keyboard.press('Escape');
		await settle(page);
		// C5b force push command (risk)
		await card(page).locator('.row.link', { hasText: 'git push' }).click();
		await settle(page);
		log('C5b', 'banner', await page.locator('.banner').innerText(), 'change', (await page.locator('.change').innerText()).slice(0, 400));
		await shot(page, 'C5b-force-push-timeline');
		await page.keyboard.press('Escape');
		await settle(page);
		// C5c an earlier (hidden) command row, e.g. npm install
		await card(page).locator('.more', { hasText: 'earlier' }).click();
		await card(page).locator('.row.link', { hasText: 'npm install' }).click();
		await settle(page);
		log('C5c', 'banner', await page.locator('.banner').innerText(), 'change', (await page.locator('.change').innerText()).slice(0, 300));
		await page.keyboard.press('Escape');
		await settle(page);
		log('C5c', 'commands still expanded after Esc?', await card(page).locator('.more', { hasText: /earlier|only the last/ }).innerText());
		// C3b outside-project file ~/.zshrc
		await card(page).locator('.row.link', { hasText: '.zshrc' }).click();
		await settle(page);
		log('C3b', 'banner', await page.locator('.banner').innerText(), 'change', (await page.locator('.change').innerText()).slice(0, 300));
		await shot(page, 'C3b-zshrc-timeline');
	});

	test('C actions', async ({ page, context }) => {
		await context.grantPermissions(['clipboard-read', 'clipboard-write']);
		await openClassic(page, demo);
		await openTab(page, 'REVIEW');
		const c = card(page);
		log('C8', 'act bar', await c.locator('.act').innerText());
		await shot(page, 'C8-action-bar', { clip: { x: 340, y: 800, width: 1100, height: 100 } });
		// C15 copy CLI
		const copy = c.getByRole('button', { name: 'Copy the CLI command' });
		log('C15', 'title', await copy.getAttribute('title'));
		await copy.click();
		await settle(page);
		log('C15', 'icon after', await copy.innerText(), 'clipboard', await page.evaluate(() => navigator.clipboard.readText().catch((e) => 'ERR ' + e)));
		await shot(page, 'C15-copy-cli', { clip: { x: 1100, y: 820, width: 340, height: 80 } });
		// C13 open project folder
		const folder = c.getByRole('button', { name: 'Open project folder' });
		log('C13', 'title', await folder.getAttribute('title'));
		await folder.click();
		await settle(page);
		log('C13', 'error?', await page.locator('.action-error').allInnerTexts(), 'unhandled', await unhandled(page));
		// C11 open timeline button (has flags -> flag 1)
		await c.getByRole('button', { name: 'Open timeline' }).click();
		await settle(page);
		log('C11', 'banner', await page.locator('.banner').innerText());
		await shot(page, 'C11-open-timeline');
		await page.keyboard.press('Escape');
		await settle(page);
		// C12 Enter
		await page.keyboard.press('Enter');
		await settle(page);
		log('C12', 'timeline open', await page.locator('section.timeline').count(), await page.locator('.banner').innerText());
		await page.keyboard.press('Escape');
		await settle(page);
		// C8 mark reviewed (button)
		await c.getByRole('button', { name: 'Mark reviewed' }).click();
		await settle(page);
		log('C8', 'after mark selected', await card(page).locator('.h1').innerText(), 'tab', await page.locator('.tab-count').allInnerTexts());
		await shot(page, 'C8-mark-reviewed');
		// Is there an undo / toast?
		log('C8', 'toast?', await page.locator('[role=status], .toast').count());
		// C9 m key
		await page.keyboard.press('m');
		await settle(page);
		log('C9', 'after m selected', await card(page).locator('.h1').innerText(), 'tab', await page.locator('.tab-count').allInnerTexts());
		await shot(page, 'C9-m-key');
		// C10 unmark: select reviewed OAuth and unmark
		await page.locator('.item.done', { hasText: 'Add OAuth2 login' }).click();
		await settle(page);
		log('C10', 'button', await card(page).locator('.btn.pri').innerText());
		await shot(page, 'C10-reviewed-card');
		await card(page).getByRole('button', { name: 'Mark not reviewed' }).click();
		await settle(page);
		log('C10', 'after unmark', await card(page).locator('.h1').innerText(), 'list', await page.locator('aside.list').innerText());
		await shot(page, 'C10-unmarked');
	});

	test('C14 jump to live session, C16 passed card', async ({ page }) => {
		await openClassic(page, demo);
		await openTab(page, 'REVIEW');
		await page.locator('.item', { hasText: 'Refactor error handling' }).click();
		await settle(page);
		const c = card(page);
		log('C14', 'act', await c.locator('.act').innerText(), 'card', await c.innerText());
		await shot(page, 'C14-live-session-card');
		const jump = c.getByRole('button', { name: 'Jump to session' });
		if (await jump.count()) {
			log('C14', 'title', await jump.getAttribute('title'));
			await jump.click();
			await settle(page);
			log('C14', 'after jump error', await page.locator('.action-error').allInnerTexts(), 'unhandled', await unhandled(page));
		}
		// C16 passed / no-flag card
		await page.locator('.item', { hasText: 'Rename config keys' }).click();
		await settle(page);
		log('C16', 'card', await card(page).innerText());
		await shot(page, 'C16-passed-card');
		await page.keyboard.press('Enter');
		await settle(page);
		log('D11', 'enter on no-flag card banner', await page.locator('.banner').count(), 'timeline', await page.locator('section.timeline').innerText());
		await shot(page, 'D11-timeline-no-flag');
		await page.keyboard.press('Escape');
		// noTestRun card
		await page.locator('.item', { hasText: 'Tune retry backoff' }).click();
		await settle(page);
		log('C17', 'backoff card', await card(page).innerText());
		await shot(page, 'C17-no-test-run-card');
		await card(page).locator('.flag').first().click();
		await settle(page);
		log('C17', 'banner', await page.locator('.banner').innerText(), 'selected', await page.locator('.row.selected').allInnerTexts());
		await shot(page, 'C17b-no-test-run-timeline');
	});
});

test.describe('D timeline', () => {
	test('D flag banner and keys', async ({ page }) => {
		await openClassic(page, demo);
		await openTab(page, 'REVIEW');
		await card(page).locator('.flag').first().click();
		await settle(page);
		log('D1', 'head', await page.locator('.timeline-head').innerText(), 'banner', await page.locator('.banner').innerText(), 'selected', await page.locator('.row.selected').allInnerTexts());
		log('D1', 'change', (await page.locator('.change').innerText().catch(() => '(none)')).slice(0, 600));
		await shot(page, 'D1-flag-banner');
		// D2 next / prev buttons
		await page.getByRole('button', { name: 'next ›' }).click();
		await settle(page);
		log('D2', 'after next', await page.locator('.banner .tt').innerText(), 'change', (await page.locator('.change').innerText().catch(() => '(none)')).slice(0, 400));
		await shot(page, 'D2-next-flag');
		await page.getByRole('button', { name: '‹ prev' }).click();
		await page.getByRole('button', { name: '‹ prev' }).click();
		await settle(page);
		log('D2', 'prev wraps to', await page.locator('.banner .tt').innerText());
		await shot(page, 'D2b-prev-wraps');
		// D3 ] [ keys
		await page.keyboard.press(']');
		await settle(page);
		log('D3', 'after ]', await page.locator('.banner .tt').innerText());
		await page.keyboard.press(']');
		await settle(page);
		log('D3', 'after ]]', await page.locator('.banner .tt').innerText(), 'change', (await page.locator('.change').innerText().catch(() => '(none)')).slice(0, 300));
		await shot(page, 'D3-bracket-keys');
		await page.keyboard.press(']');
		await settle(page);
		log('D3', 'unrecorded flag', await page.locator('.banner').innerText(), 'selected', await page.locator('.row.selected').allInnerTexts(), 'change', (await page.locator('.change').innerText().catch(() => '(none)')).slice(0, 200));
		await shot(page, 'D3b-unrecorded-flag');
		// D6 click another timeline event
		const rows = page.locator('section.timeline .row');
		log('D6', 'timeline rows', await rows.count());
		await rows.nth(2).click();
		await settle(page);
		log('D6', 'banner still', await page.locator('.banner').innerText(), 'inspector', (await page.locator('.timeline-inspector').innerText()).slice(0, 400));
		await shot(page, 'D6-other-event');
		// D9 j in timeline
		await page.keyboard.press('j');
		await settle(page);
		log('D9', 'after j in timeline: timeline open?', await page.locator('section.timeline').count(), 'card title', await page.locator('.card .h1, .timeline-title').first().innerText());
		await shot(page, 'D9-j-in-timeline');
		// back to oauth and timeline, then m
		await page.keyboard.press('k');
		await page.keyboard.press('Enter');
		await settle(page);
		await page.keyboard.press('m');
		await settle(page);
		log('D10', 'after m in timeline: timeline open?', await page.locator('section.timeline').count(), 'selected', await page.locator('.card .h1').allInnerTexts(), 'tab', await page.locator('.tab-count').allInnerTexts());
		await shot(page, 'D10-m-in-timeline');
	});

	test('D7 back button, D8 esc, D4 inspector tabs', async ({ page }) => {
		await openClassic(page, demo);
		await openTab(page, 'REVIEW');
		await card(page).locator('.row.link', { hasText: 'tests/auth.test.ts' }).click();
		await settle(page);
		log('D4', 'banner', await page.locator('.banner').innerText(), 'change', (await page.locator('.change').innerText()).slice(0, 600));
		log('D4', 'inspector tabs', await page.locator('.timeline-inspector [role=tab]').allInnerTexts());
		await shot(page, 'D4-diff');
		const tabs = page.locator('.timeline-inspector [role=tab]');
		for (let i = 0; i < (await tabs.count()); i++) {
			await tabs.nth(i).click();
			await settle(page);
			log('D4', 'tab', await tabs.nth(i).innerText(), (await page.locator('.timeline-inspector').innerText()).slice(0, 300));
		}
		await shot(page, 'D4b-inspector-tab');
		// D7 back button
		await page.getByRole('button', { name: '← Review card' }).click();
		await settle(page);
		log('D7', 'card visible', await card(page).count(), 'scrollTop', await card(page).locator('.card-scroll').evaluate((el) => el.scrollTop));
		// D8 Esc
		await card(page).locator('.flag').nth(2).click();
		await settle(page);
		await page.keyboard.press('Escape');
		await settle(page);
		log('D8', 'card visible', await card(page).count());
		await page.keyboard.press('Escape');
		await settle(page);
		log('D8', 'second Esc: still review tab', await card(page).count());
		// D5 command output with result
		await card(page).locator('.row.link', { hasText: 'npm run check' }).first().click();
		await settle(page);
		log('D5', 'banner', await page.locator('.banner').innerText(), 'change', (await page.locator('.change').innerText()).slice(0, 600));
		await shot(page, 'D5-command-output');
	});
});

test.describe('E edges', () => {
	test('E1 empty queue', async ({ page }) => {
		await openClassic(page);
		await openTab(page, 'REVIEW');
		log('E1', await page.locator('.review').innerText());
		await shot(page, 'E1-empty');
	});

	test('E2 all reviewed, E3 only flagged none', async ({ page }) => {
		await openClassic(page, demo);
		await openTab(page, 'REVIEW');
		// E3: mark all flagged ones, then only flagged.
		for (let i = 0; i < 5; i++) {
			await page.keyboard.press('m');
			await settle(page);
		}
		log('E3', 'list after 5 m', await page.locator('aside.list').innerText());
		await page.getByRole('button', { name: /only flagged/ }).click();
		await settle(page);
		log('E3', 'only flagged none', await page.locator('aside.list').innerText(), 'card', await page.locator('section.card').innerText().catch(() => ''));
		await shot(page, 'E3-only-flagged-none');
		await page.getByRole('button', { name: /only flagged/ }).click();
		await page.keyboard.press('m');
		await settle(page);
		log('E2', 'all reviewed', await page.locator('.review').innerText(), 'tab', await page.locator('.tab-count').allInnerTexts());
		await shot(page, 'E2-all-reviewed');
		// keys still work?
		await page.keyboard.press('j');
		log('E2', 'after j', await card(page).locator('.h1').innerText().catch(() => '(none)'));
	});

	test('E4 narrow window 760', async ({ page }) => {
		await page.setViewportSize({ width: 760, height: 900 });
		await openClassic(page, demo);
		await openTab(page, 'REVIEW');
		log('E4', 'tabbar', await page.locator('button', { hasText: 'REVIEW' }).count());
		await shot(page, 'E4-narrow-card');
		await card(page).locator('.card-scroll').evaluate((el) => (el.scrollTop = el.scrollHeight));
		await shot(page, 'E4b-narrow-card-bottom');
		await card(page).locator('.row.link', { hasText: 'tests/auth.test.ts' }).click();
		await settle(page);
		log('E5', 'inspector visible', await page.locator('.timeline-inspector').isVisible(), 'change visible', await page.locator('.change').isVisible().catch(() => false));
		await shot(page, 'E5-narrow-timeline');
		await page.setViewportSize({ width: 600, height: 900 });
		await settle(page);
		await shot(page, 'E4c-600-timeline');
	});

	test('E8 web client', async ({ page }) => {
		await openClassic(page, { tauri: false });
		await openTab(page, 'REVIEW');
		log('E8', await page.locator('body').innerText().then((t) => t.slice(0, 500)));
		await shot(page, 'E8-web-client');
	});

	test('E9 refresh while timeline open, focus', async ({ page }) => {
		await openClassic(page, demo);
		await openTab(page, 'REVIEW');
		await card(page).locator('.flag').first().click();
		await advance(page, 65_000);
		log('E9', 'timeline still open after a minute', await page.locator('section.timeline').count(), await page.locator('.banner').innerText().catch(() => ''));
		// Tab-key focus through the card
		await page.keyboard.press('Escape');
		const focused: string[] = [];
		for (let i = 0; i < 12; i++) {
			await page.keyboard.press('Tab');
			focused.push(await page.evaluate(() => (document.activeElement?.textContent ?? '').replace(/\s+/g, ' ').trim().slice(0, 40)));
		}
		log('E10', 'tab order', focused);
		await shot(page, 'E10-keyboard-focus');
	});
});
