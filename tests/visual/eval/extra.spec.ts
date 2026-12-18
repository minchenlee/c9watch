import { test, type Page } from '@playwright/test';
import { openClassic, openTab, settle } from '../harness/classic';
const SHOTS = process.env.SHOTS ?? '/tmp/eval-shots/';
const demo = { storage: { demoMode: 'true' } };
async function shot(page: Page, name: string, opts = {}) { await settle(page); await page.screenshot({ path: `${SHOTS}${name}.png`, ...opts }); }
function log(id: string, ...rest: unknown[]) { console.log(`[${id}]`, ...rest.map((r) => (typeof r === 'string' ? r.replace(/\s+/g, ' ').trim() : JSON.stringify(r)))); }
const card = (page: Page) => page.getByRole('region', { name: 'Review card' });

test('A5 history mark with a reviewed session in history', async ({ page }) => {
	await page.addInitScript(() => {
		const w = window as any;
		let inner: any;
		const extra = [{ sessionId: 'demo-review-oauth', display: 'Add OAuth2 login', timestamp: Date.now() - 20 * 60000, project: '/Users/demo/code/sample-project', projectName: 'sample-project', customTitle: null, aiTitle: null, provider: 'claudeCode', surface: 'claudeCode' },
			{ sessionId: 'demo-review-backoff', display: 'Tune retry backoff', timestamp: Date.now() - 70 * 60000, project: '/Users/demo/code/upload-service', projectName: 'upload-service', customTitle: null, aiTitle: null, provider: 'codex', surface: 'cli' }];
		Object.defineProperty(w, '__TAURI_INTERNALS__', {
			configurable: true,
			get() { return inner; },
			set(v) {
				inner = new Proxy(v, { get(t, p) {
					if (p === 'invoke') { const o = t.invoke; return async (c: string, a: any, op: any) => { const r = await o(c, a, op); return c === 'get_session_history' && Array.isArray(r) ? [...extra, ...r] : r; }; }
					return t[p];
				} });
			}
		});
	});
	await openClassic(page, { review: true });
	await openTab(page, 'HISTORY');
	const marks = page.locator('.review-mark');
	log('A5', 'marks on history (patched)', await marks.count());
	if (await marks.count()) {
		log('A5', 'title', await marks.first().getAttribute('title'));
		const b = await marks.first().boundingBox();
		await shot(page, 'A5-history-mark', { clip: { x: 0, y: Math.max(0, b!.y - 80), width: 1440, height: 220 } });
		await marks.first().click();
		await settle(page);
		log('A5', 'after click', await card(page).count() ? await card(page).locator('.h1').innerText() : 'no card', 'history overlay open?', await page.locator('[role=dialog]').count());
		await shot(page, 'A5-history-mark-opened');
		// Clicking the row (not the mark)
		await openTab(page, 'HISTORY');
		await page.locator('.review-mark').first().locator('xpath=ancestor::button[1]').click({ position: { x: 30, y: 10 } });
		await settle(page);
		log('A5', 'row click (not mark) -> review tab?', await card(page).count());
		await shot(page, 'A5c-history-row-click');
	}
});

test('C14 flag on live session (debug hang)', async ({ page }) => {
	const reqs: string[] = [];
	page.on('request', (r) => reqs.push(r.url()));
	await openClassic(page, demo);
	await openTab(page, 'REVIEW');
	await page.locator('.item', { hasText: 'Refactor error handling' }).click();
	await settle(page);
	reqs.length = 0;
	await card(page).locator('.flag').first().click();
	await page.waitForTimeout(1500);
	log('C14', 'requests after flag', reqs.slice(0, 10), reqs.length);
	log('C14', 'timeline', (await page.locator('section.timeline').innerText()).slice(0, 800));
	await page.screenshot({ path: `${SHOTS}C14b-edited-after-pass-timeline.png` });
});

test('D7 scroll position kept after back', async ({ page }) => {
	await page.setViewportSize({ width: 1440, height: 760 });
	await openClassic(page, demo);
	await openTab(page, 'REVIEW');
	await card(page).locator('.card-scroll').evaluate((el) => (el.scrollTop = 9999));
	const before = await card(page).locator('.card-scroll').evaluate((el) => el.scrollTop);
	await card(page).locator('.row.link', { hasText: 'git push' }).click();
	await settle(page);
	await page.getByRole('button', { name: '← Review card' }).click();
	await settle(page);
	log('D7', 'scrollTop before', before, 'after back', await card(page).locator('.card-scroll').evaluate((el) => el.scrollTop));
	await shot(page, 'D7-back-scroll');
});
