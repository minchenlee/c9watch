import { test } from '@playwright/test';
import { openClassic, openTab, settle } from '../harness/classic';
test('row count per entry', async ({ page }) => {
	await openClassic(page, { storage: { demoMode: 'true' } });
	await openTab(page, 'REVIEW');
	const card = page.getByRole('region', { name: 'Review card' });
	for (const [label, act] of [
		['flag1', async () => card.locator('.flag').first().click()],
		['flag4', async () => card.locator('.flag').nth(3).click()],
		['pushrow', async () => card.locator('.row.link', { hasText: 'git push' }).click()],
		['opentl', async () => card.getByRole('button', { name: 'Open timeline' }).click()],
	] as const) {
		await act();
		await settle(page);
		const texts = await page.locator('section.timeline .timeline-list').innerText();
		console.log(label, 'has push row:', /git push --force/.test(texts), 'banner:', (await page.locator('.banner').innerText().catch(() => '')).replace(/\s+/g, ' ').slice(0, 90), 'selected:', (await page.locator('.row.selected').allInnerTexts()).join('|').replace(/\s+/g, ' '));
		await page.screenshot({ path: `/tmp/eval-shots/rows-${label}.png` });
		await page.keyboard.press('Escape');
		await settle(page);
	}
});
