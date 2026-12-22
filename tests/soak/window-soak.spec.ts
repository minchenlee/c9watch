/**
 * The main window left open for a long time while sessions come and go:
 * a `sessions-updated` event every 250 ms (the app sends one when the list
 * changes, at most a few a second), new sessions starting and old ones
 * ending, statuses and messages changing, and a tab switch now and then.
 * Every 30 s the heap is collected and measured. The test fails when the
 * heap, DOM nodes or event listeners keep growing after warm-up.
 *
 * Results: tests/soak/.cache/window-soak.json
 */
import { expect, test } from '@playwright/test';
import { mkdirSync, writeFileSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { sessions as baseSessions } from '../visual/classic/fixtures';
import { INIT_BUNDLE } from '../visual/harness/global-setup';

/** The fields of a session the stream changes; the rest are copied. */
type Row = { id: string; sessionKey: string; pid: number; messageCount?: number; [field: string]: unknown };

const here = path.dirname(fileURLToPath(import.meta.url));
const MINUTES = Number(process.env.C9_SOAK_MINUTES ?? 3);
const SAMPLE_MS = 30_000;
/** Growth allowed from the end of warm-up to the end of the run. */
const MAX_HEAP_GROWTH = Number(process.env.C9_SOAK_MAX_HEAP_GROWTH ?? 0.1);

test('the main window does not grow while sessions come and go', async ({ page }) => {
	await page.addInitScript(() => {
		window.__C9_VISUAL__ = { window: 'main', sessions: 'full' };
	});
	await page.addInitScript({ path: INIT_BUNDLE });
	await page.goto('/', { waitUntil: 'load' });
	await expect(page.locator('body')).toBeVisible();

	// Emits from inside the page, so the test's own round trips add nothing.
	await page.evaluate((base: Row[]) => {
		const statuses = ['Working', 'WaitingForInput', 'NeedsAttention', 'Working'];
		let n = 0;
		let live = base.map((s) => ({ ...s }));
		const internals = (window as unknown as { __TAURI_INTERNALS__: { invoke: (c: string, a: unknown) => Promise<unknown> } }).__TAURI_INTERNALS__;
		setInterval(() => {
			n += 1;
			// One session starts every 2 s and the oldest extra one ends, so
			// the window sees hundreds of different sessions over a run.
			if (n % 8 === 0) {
				const from = base[n % base.length];
				const id = `soak-${n}`;
				live.push({ ...from, id, sessionKey: `${from.sessionKey.split(':')[0]}:${id}`, pid: 50_000 + n });
				if (live.length > base.length + 12) live.splice(base.length, 1);
			}
			live = live.map((s, i) =>
				(i + n) % 5 === 0
					? { ...s, status: statuses[(n + i) % statuses.length], modified: new Date().toISOString(), latestMessage: `step ${n} of ${s.id}`, messageCount: (s.messageCount ?? 0) + 1 }
					: s
			);
			void internals.invoke('plugin:event|emit', { event: 'sessions-updated', payload: live });
		}, 250);
	}, baseSessions as unknown as Row[]);

	// The stream reaches the cards.
	await expect(page.getByText(/^step \d+ of /).first()).toBeVisible({ timeout: 10_000 });

	const cdp = await page.context().newCDPSession(page);
	await cdp.send('HeapProfiler.enable');
	const tabs = ['1', '3', '1', '2', '1', '4', '1'];
	const samples: { t: number; heap: number; nodes: number; listeners: number; documents: number }[] = [];
	const started = Date.now();
	let step = 0;
	while (Date.now() - started < MINUTES * 60_000) {
		await page.waitForTimeout(SAMPLE_MS);
		await page.keyboard.press(`ControlOrMeta+${tabs[step++ % tabs.length]}`);
		await page.waitForTimeout(500);
		await page.keyboard.press('ControlOrMeta+1');
		await cdp.send('HeapProfiler.collectGarbage');
		const heap = (await cdp.send('Runtime.getHeapUsage')) as { usedSize: number };
		const dom = (await cdp.send('Memory.getDOMCounters')) as { nodes: number; jsEventListeners: number; documents: number };
		samples.push({ t: Math.round((Date.now() - started) / 1000), heap: heap.usedSize, nodes: dom.nodes, listeners: dom.jsEventListeners, documents: dom.documents });
	}

	expect(samples.length, 'run longer than 3 samples (C9_SOAK_MINUTES)').toBeGreaterThanOrEqual(4);
	// Median of three samples at the end of warm-up (the first quarter) and
	// at the end, so one GC timing does not decide.
	const median3 = (at: number) => samples.slice(Math.max(0, at - 1), at + 2).sort((a, b) => a.heap - b.heap)[1];
	const warm = median3(Math.max(1, Math.floor(samples.length / 4)));
	const end = median3(samples.length - 2);
	const summary = { minutes: MINUTES, warm, end, heapGrowth: end.heap / warm.heap - 1, samples };
	mkdirSync(path.join(here, '.cache'), { recursive: true });
	writeFileSync(path.join(here, '.cache', 'window-soak.json'), JSON.stringify(summary, null, 1));
	console.log(JSON.stringify({ warm, end, heapGrowth: summary.heapGrowth }));

	expect(summary.heapGrowth, 'JavaScript heap growth after warm-up').toBeLessThan(MAX_HEAP_GROWTH);
	expect(end.nodes, 'DOM nodes').toBeLessThan(warm.nodes * 1.1 + 200);
	expect(end.listeners, 'event listeners').toBeLessThan(warm.listeners * 1.1 + 50);
});
