import { expect, test } from '@playwright/test';
import { openClassic, openTab, settle } from '../harness/classic';

for (const surface of ['monitor', 'history'] as const) {
	test(`${surface} overlay filters messages and navigates on a narrow screen`, async ({ page }) => {
		await openClassic(page);
		if (surface === 'history') {
			await openTab(page, 'HISTORY');
			await page.locator('.session-row').filter({ hasText: 'web-app' }).filter({ hasText: 'Add OAuth2 login' }).last().click();
		} else {
			await page.locator('.session-card', { hasText: 'OAuth2 login with Google and GitHub' }).click();
		}
		await settle(page);
		const dialog = page.getByRole('dialog');
		const tools = dialog.locator('.conversation-area .tool-row');
		await expect(tools).toHaveCount(0);
		await dialog.getByTitle('Show Tools', { exact: true }).click();
		await expect(tools.first()).toBeVisible();
		await dialog.getByTitle('Hide Tools', { exact: true }).click();
		await expect(tools).toHaveCount(0);

		await page.setViewportSize({ width: 600, height: 700 });
		await dialog.getByRole('button', { name: 'Navigation', exact: true }).click();
		const sheet = dialog.locator('.nav-sheet');
		await expect(sheet).toHaveClass(/\bopen\b/);
		await sheet.locator('.nav-item-descriptive').first().click();
		await expect(sheet).not.toHaveClass(/\bopen\b/);

		await page.keyboard.press('Escape');
		await settle(page);
		await expect(dialog).toHaveCount(0);
	});
}
