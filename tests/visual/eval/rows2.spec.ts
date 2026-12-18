import { test } from '@playwright/test';
import { openClassic, openTab, settle } from '../harness/classic';
test('push row geometry', async ({ page }) => {
	await openClassic(page, { storage: { demoMode: 'true' } });
	await openTab(page, 'REVIEW');
	const card = page.getByRole('region', { name: 'Review card' });
	await card.locator('.flag').first().click();
	await settle(page);
	const info = await page.evaluate(() => {
		const els = [...document.querySelectorAll('section.timeline *')].filter((e) => e.children.length === 0 && /git push --force/.test(e.textContent ?? ''));
		return els.map((e) => { const r = e.getBoundingClientRect(); let p: Element | null = e; const chain: string[] = []; while (p && chain.length < 8) { const cs = getComputedStyle(p); chain.push(`${p.tagName}.${(p as HTMLElement).className}|h=${Math.round(p.getBoundingClientRect().height)}|ov=${cs.overflow}|disp=${cs.display}`); p = p.parentElement; } return { r: [r.x, r.y, r.width, r.height], chain }; });
	});
	console.log(JSON.stringify(info, null, 1));
	const scrollers = await page.evaluate(() => [...document.querySelectorAll('section.timeline *')].filter((e) => e.scrollHeight > e.clientHeight + 2 && getComputedStyle(e).overflowY !== 'visible').map((e) => `${e.tagName}.${(e as HTMLElement).className} sh=${e.scrollHeight} ch=${e.clientHeight} st=${e.scrollTop}`));
	console.log(scrollers);
});
