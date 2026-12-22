import { expect, test, type Page } from '@playwright/test';
import { sessions } from './fixtures';
import { advance, expectNoUnhandledCommands, openClassic, openTab, settle } from '../harness/classic';

// What the keys and buttons do. No screenshots: these flows are checked by
// what is on the page, so they need no baselines.

const card = (page: Page, title: string) => page.locator('.session-card', { hasText: title });
const overlay = (page: Page) => page.locator('.overlay-backdrop');

test.describe('waiting sessions', () => {
	test('the card and the conversation say what is asked', async ({ page }) => {
		await openClassic(page);
		await expect(card(page, 'npm install passport-google-oauth20 passport-github2')).toBeVisible();
		await card(page, 'Rate limiter cache backend').click();
		await settle(page);
		const panel = overlay(page).locator('.pending');
		await expect(panel).toContainText('Should the rate limiter use Redis or the in-memory store?');
		await expect(panel.getByRole('listitem')).toHaveCount(2);
		await expectNoUnhandledCommands(page);
	});

	test('N opens them one after the other, Tab stays Tab', async ({ page }) => {
		await openClassic(page);
		await page.keyboard.press('Tab');
		await expect(overlay(page)).toHaveCount(0);
		// WebKit's Tab skips buttons and lands in the find box; Escape leaves it.
		await page.keyboard.press('Escape');
		await page.keyboard.press('n');
		await settle(page);
		const first = await page.locator('#overlay-title').textContent();
		await page.keyboard.press('n');
		await settle(page);
		expect(await page.locator('#overlay-title').textContent()).not.toBe(first);
		await page.keyboard.press('Escape');
		await advance(page, 300);
		await expect(overlay(page)).toHaveCount(0);
	});
});

test('each session N opens starts at its own end, also when it is read slowly', async ({ page }) => {
	const lengths = [1000, 50, 2, 450];
	const conversationLengths = Object.fromEntries(sessions.map((session, i) => [session.id, lengths[i % lengths.length]]));
	await openClassic(page, { conversationLengths, conversationDelayMs: 500 });
	await page.keyboard.press('Escape');
	const seen = new Set<string>();
	for (let i = 0; i < 6; i += 1) {
		await page.keyboard.press('n');
		await settle(page);
		await expect(overlay(page)).toContainText('Loading conversation');
		await advance(page, 600);
		const last = overlay(page).locator('.messages [data-msg-index]').last();
		await expect(last).toBeInViewport();
		const text = (await last.textContent()) ?? '';
		const [, at, length] = /message (\d+) of (\d+)/.exec(text) ?? [];
		expect(at, text).toBe(length);
		seen.add(length);
	}
	expect(seen.size).toBeGreaterThan(1);
});

test('find in one conversation does not stay for the next', async ({ page }) => {
	await openClassic(page);
	await page.keyboard.press('n');
	await settle(page);
	await page.keyboard.press('ControlOrMeta+f');
	await page.getByRole('textbox', { name: 'Find in conversation' }).fill('a');
	await overlay(page).locator('.toggle-thinking').focus();
	await page.keyboard.press('n');
	await settle(page);
	await expect(page.locator('.find')).toHaveCount(0);
});

test('Enter and Escape that answer an input method do nothing here', async ({ page }) => {
	await openClassic(page);
	await card(page, 'Dashboard table perf').click();
	await settle(page);
	await page.keyboard.press('ControlOrMeta+f');
	const find = page.getByRole('textbox', { name: 'Find in conversation' });
	await find.fill('render');
	await settle(page);
	const count = page.locator('.find .count');
	await expect(count).toHaveText(/^1 of/);
	for (const key of ['Enter', 'Escape']) {
		await find.dispatchEvent('keydown', { key, isComposing: true, bubbles: true, cancelable: true });
		// WebKit's last key comes after the composition, marked by its code only.
		await find.evaluate((input, key) => {
			input.dispatchEvent(new KeyboardEvent('keydown', { key, keyCode: 229, bubbles: true, cancelable: true } as KeyboardEventInit));
		}, key);
	}
	await advance(page, 300);
	await expect(count).toHaveText(/^1 of/);
	await expect(overlay(page)).toBeVisible();
	await page.keyboard.press('Enter');
	await settle(page);
	await expect(count).toHaveText(/^2 of/);
});

test.describe('actions answer', () => {
	test('stopping asks first, and Escape there leaves the conversation open', async ({ page }) => {
		await openClassic(page);
		await card(page, 'Rate limiter cache backend').click();
		await settle(page);
		await overlay(page).getByRole('button', { name: 'Stop session' }).click();
		const dialog = page.getByRole('dialog', { name: /^Stop/ });
		await expect(dialog.getByRole('button', { name: 'Keep running' })).toBeFocused();
		await page.keyboard.press('Escape');
		await advance(page, 300);
		await expect(dialog).toHaveCount(0);
		await expect(overlay(page)).toBeVisible();
		await overlay(page).getByRole('button', { name: 'Stop session' }).click();
		await dialog.getByRole('button', { name: 'Stop session' }).click();
		await settle(page);
		await expect(overlay(page)).toContainText('This session has ended');
		await expect(page.locator('.toast')).toHaveCount(0);
		// The list still has it, same process: it survived the stop.
		await advance(page, 11_000);
		await expect(overlay(page)).not.toContainText('This session has ended');
		await expect(overlay(page).getByRole('button', { name: 'Stop session' })).toBeVisible();
	});

	test('stopping from a card offers the way back', async ({ page }) => {
		await openClassic(page);
		await card(page, 'Rate limiter cache backend').getByRole('button', { name: 'STOP' }).click();
		await page.getByRole('dialog', { name: /^Stop/ }).getByRole('button', { name: 'Stop session' }).click();
		await settle(page);
		await expect(page.locator('.toast')).toContainText('Session stopped');
		await expect(page.locator('.toast').getByRole('button', { name: 'Copy resume command' })).toBeVisible();
	});

	test('a session that ends while it is read stays readable', async ({ page }) => {
		await openClassic(page);
		await page.keyboard.press('ControlOrMeta+d');
		await settle(page);
		await page.locator('.session-card').first().click();
		await settle(page);
		const title = await page.locator('#overlay-title').textContent();
		await overlay(page).getByRole('button', { name: 'Stop session' }).click();
		await page.getByRole('dialog', { name: /^Stop/ }).getByRole('button', { name: 'Stop session' }).click();
		await settle(page);
		await expect(overlay(page)).toContainText('This session has ended');
		await expect(page.locator('#overlay-title')).toHaveText(title ?? '');
		await expect(overlay(page).getByRole('button', { name: 'Stop session' })).toHaveCount(0);
	});

	test('renaming happens here, and says why when it cannot', async ({ page }) => {
		await openClassic(page);
		await card(page, 'Rate limiter cache backend').getByRole('button', { name: 'RENAME' }).click();
		const input = page.getByRole('textbox', { name: 'Session name' });
		await expect(input).toBeFocused();
		await expect(input).toHaveValue('Rate limiter cache backend');
		await input.fill('Limiter store');
		await page.keyboard.press('Enter');
		await settle(page);
		await expect(card(page, 'Limiter store')).toBeVisible();
		await expect(page.getByRole('dialog')).toHaveCount(0);
	});

	test('a refused rename keeps the dialog and the text', async ({ page }) => {
		await openClassic(page, { renameError: 'The session file is read-only.' });
		await card(page, 'Rate limiter cache backend').getByRole('button', { name: 'RENAME' }).click();
		await page.getByRole('textbox', { name: 'Session name' }).fill('Limiter store');
		await page.keyboard.press('Enter');
		await settle(page);
		await expect(page.getByRole('alert')).toContainText('The session file is read-only.');
		await expect(page.getByRole('textbox', { name: 'Session name' })).toHaveValue('Limiter store');
	});

	test('a failed open says so', async ({ page }) => {
		await openClassic(page, { openError: 'No window found for this session.' });
		await card(page, 'Rate limiter cache backend').focus();
		await page.keyboard.press('o');
		await settle(page);
		await expect(page.locator('.toast')).toContainText('No window found for this session.');
	});
});

test.describe('finding', () => {
	test('the Monitor find box narrows, counts and clears', async ({ page }) => {
		await openClassic(page);
		await page.setViewportSize({ width: 1440, height: 900 });
		await page.keyboard.press('/');
		const find = page.getByRole('textbox', { name: 'Find a session' });
		await expect(find).toBeFocused();
		await find.fill('limiter redis');
		await expect(page.locator('.session-card')).toHaveCount(1);
		await expect(page.locator('.system-section .project-count')).toContainText('1 of');
		await find.fill('no such thing');
		await expect(page.getByText('No live session matches')).toBeVisible();
		await page.getByRole('button', { name: 'Clear search' }).click();
		expect(await page.locator('.session-card').count()).toBeGreaterThan(1);
	});

	test('find inside a conversation steps through messages and closes alone', async ({ page }) => {
		await openClassic(page);
		await card(page, 'Dashboard table perf').click();
		await settle(page);
		await page.keyboard.press('ControlOrMeta+f');
		const find = page.getByRole('textbox', { name: 'Find in conversation' });
		await expect(find).toBeFocused();
		await find.fill('render');
		await settle(page);
		const count = page.locator('.find .count');
		await expect(count).toHaveText(/^1 of \d+$/);
		await expect(page.locator('.find-current')).toBeInViewport();
		await page.keyboard.press('Enter');
		await settle(page);
		await expect(count).toHaveText(/^2 of \d+$/);
		await page.keyboard.press('Escape');
		await settle(page);
		await expect(find).toHaveCount(0);
		await expect(overlay(page)).toBeVisible();
	});

	test('a match inside a tool call opens it and shows the words', async ({ page }) => {
		await openClassic(page, { activity: true });
		await card(page, 'OAuth2 login with Google and GitHub').click();
		await settle(page);
		await overlay(page).getByTitle('Show Tools', { exact: true }).click();
		await settle(page);
		const call = (id: string) => page.locator(`.tool-slot[data-tool-call="${id}"]`);
		await page.keyboard.press('ControlOrMeta+f');
		const find = page.getByRole('textbox', { name: 'Find in conversation' });
		// Past the lines an open output shows first.
		await find.fill('25\u2192');
		await settle(page);
		await expect(page.locator('.find .count')).toHaveText('1 of 1');
		await expect(call('toolu_r1').locator('.output')).toContainText('25\u2192');
		await expect(call('toolu_r1')).toBeInViewport();
		// Only in the record: the row shows the list, not this answer.
		await find.fill('Todos have been modified');
		await settle(page);
		await expect(call('toolu_t1').getByText('Todos have been modified')).toBeInViewport();
	});

	test('History comes back to its place among rows found in conversations', async ({ page }) => {
		await openClassic(page, { deepSearchAll: true });
		await openTab(page, 'HISTORY');
		await page.getByRole('textbox', { name: 'Search sessions' }).fill('zzz said long ago');
		await advance(page, 500);
		const list = page.locator('.list-area');
		await list.evaluate((node) => { node.scrollTop = 500; });
		await settle(page);
		const place = await list.evaluate((node) => node.scrollTop);
		expect(place).toBeGreaterThan(100);
		await openTab(page, 'MONITOR');
		await openTab(page, 'HISTORY');
		await advance(page, 500);
		await expect.poll(() => list.evaluate((node) => node.scrollTop)).toBe(place);
	});

	test('a match deep in a long edit is scrolled to inside its box', async ({ page }) => {
		await openClassic(page, { longEdit: true });
		await card(page, 'OAuth2 login with Google and GitHub').click();
		await settle(page);
		await overlay(page).getByTitle('Show Tools', { exact: true }).click();
		await settle(page);
		await page.keyboard.press('ControlOrMeta+f');
		const find = page.getByRole('textbox', { name: 'Find in conversation' });
		await find.fill('added line 101');
		await settle(page);
		await expect(page.locator('.tool-slot .d', { hasText: 'added line 101' })).toBeInViewport();
		await expect(page.locator('.output.raw')).toHaveCount(0);
	});

	test('History comes back to its place when title matches are there first', async ({ page }) => {
		await openClassic(page, { deepSearchAll: true });
		await openTab(page, 'HISTORY');
		await page.getByRole('textbox', { name: 'Search sessions' }).fill('the');
		await advance(page, 500);
		const list = page.locator('.list-area');
		await list.evaluate((node) => { node.scrollTop = 700; });
		await settle(page);
		await openTab(page, 'MONITOR');
		await openTab(page, 'HISTORY');
		await advance(page, 500);
		await advance(page, 100);
		await expect.poll(() => list.evaluate((node) => node.scrollTop)).toBe(700);
		await openTab(page, 'MONITOR');
		await openTab(page, 'HISTORY');
		await advance(page, 600);
		await expect.poll(() => list.evaluate((node) => node.scrollTop)).toBe(700);
	});

	test('History keeps its search across tabs and explains an empty result', async ({ page }) => {
		await openClassic(page);
		await openTab(page, 'HISTORY');
		const search = page.getByRole('textbox', { name: 'Search sessions' });
		await search.fill('zzz nothing');
		await advance(page, 500);
		await expect(page.getByText('Nothing matches “zzz nothing”.')).toBeVisible();
		await page.getByRole('button', { name: 'Clear search' }).click();
		await search.fill('auth');
		await advance(page, 500);
		await openTab(page, 'MONITOR');
		await openTab(page, 'HISTORY');
		await expect(search).toHaveValue('auth');
		await search.press('ArrowDown');
		await expect(page.locator('.session-row').first()).toBeFocused();
		await page.keyboard.press('Enter');
		await settle(page);
		await expect(overlay(page)).toBeVisible();
		await page.keyboard.press('Escape');
		await advance(page, 300);
		await expect(page.locator('.session-row').first()).toBeFocused();
	});
});

test('digits and arrows follow the screen, ? lists the keys', async ({ page }) => {
	await openClassic(page);
	await page.setViewportSize({ width: 1440, height: 900 });
	await settle(page);
	const cards = page.locator('.grid-container [data-session-key]');
	await page.keyboard.press('ArrowDown');
	await expect(cards.first()).toBeFocused();
	await page.keyboard.press('2');
	await settle(page);
	await expect(page.locator('#overlay-title')).toHaveText((await cards.nth(1).locator('.card-main-title').textContent())!.trim());
	await page.keyboard.press('Escape');
	await advance(page, 300);
	await page.keyboard.press('?');
	await expect(page.getByRole('dialog', { name: 'Keyboard shortcuts' })).toBeVisible();
	await page.keyboard.press('Escape');
	await advance(page, 300);
	await expect(page.getByRole('dialog')).toHaveCount(0);
});
