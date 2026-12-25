/**
 * Makes the screenshots of the README and the website from the built app and
 * the made-up data in `fixtures.ts`. No Tauri and no real session.
 *
 *   npx vite build && node tests/visual/site/shots.mjs [name ...]
 *
 * Writes PNGs (a normal Mac window at 2x) to docs/screenshots and the same pictures as
 * WebP to website/public/screenshots. C9_CHROMIUM names another browser binary.
 */
import { spawn } from 'node:child_process';
import { mkdirSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { chromium } from '@playwright/test';
import { build } from 'vite';

const here = path.dirname(fileURLToPath(import.meta.url));
const root = path.resolve(here, '../../..');
const cache = path.join(here, '../.cache/site');
const docs = path.join(root, 'docs/screenshots');
const web = path.join(root, 'website/public/screenshots');
const PORT = 4181;
const NOW = new Date('2026-12-22T15:30:00Z');

export async function bundle() {
	for (const [name, entry] of [['classic', '../harness/ipc-mock.ts'], ['site', 'mock.ts']]) {
		await build({
			configFile: false,
			logLevel: 'warn',
			build: {
				outDir: cache,
				emptyOutDir: false,
				minify: false,
				lib: { entry: path.resolve(here, entry), formats: ['iife'], name: `c9${name}`, fileName: () => `${name}.js` }
			}
		});
	}
}

export async function serve() {
	const server = spawn(process.execPath, ['node_modules/vite/bin/vite.js', 'preview', '--host', '127.0.0.1', '--port', String(PORT), '--strictPort'], { cwd: root, stdio: 'ignore' });
	const url = `http://127.0.0.1:${PORT}`;
	for (let i = 0; ; i++) {
		if (await fetch(url).then((r) => r.ok, () => false)) return { url, stop: () => server.kill() };
		if (i === 100) throw new Error(`no answer from ${url}`);
		await new Promise((resolve) => setTimeout(resolve, 100));
	}
}

export async function launch() {
	return chromium.launch(process.env.C9_CHROMIUM ? { executablePath: process.env.C9_CHROMIUM } : {});
}

export async function open(browser, url, { view = {}, storage = {}, size = [1280, 800], scale = 2, route = '/', video = false } = {}) {
	const context = await browser.newContext({
		viewport: { width: size[0], height: size[1] },
		deviceScaleFactor: scale,
		locale: 'en-US',
		timezoneId: 'UTC',
		colorScheme: 'dark',
		reducedMotion: video ? 'no-preference' : 'reduce'
	});
	const page = await context.newPage();
	if (video) {
		await page.clock.install({ time: NOW.getTime() - 10_000 });
		await page.clock.pauseAt(NOW);
	}
	else await page.clock.setFixedTime(NOW);
	await page.addInitScript(({ view, storage }) => {
		window.__C9_VISUAL__ = { review: true, ...view };
		for (const [key, value] of Object.entries(storage)) localStorage.setItem(key, value);
	}, { view, storage });
	await page.addInitScript({ path: path.join(cache, 'classic.js') });
	await page.addInitScript({ path: path.join(cache, 'site.js') });
	await page.goto(url + route, { waitUntil: 'networkidle' });
	await page.evaluate(() => document.fonts.ready);
	if (!video) await page.waitForTimeout(900);
	return page;
}

const tab = (page, n) => page.keyboard.press(`ControlOrMeta+${n}`);
const openCard = (page, title) => page.locator('.session-card', { hasText: title }).first().click();

const shots = {
	'monitor-tab': { storage: { sessionViewMode: 'all' } },
	'monitor-dense': { view: { many: true }, storage: { sessionViewMode: 'dense' } },
	'conversation-viewer': { steps: (page) => openCard(page, 'OAuth login') },
	'review-tab': { size: [1440, 900], steps: (page) => tab(page, 2) },
	'review-changes': {
		size: [1440, 900],
		steps: async (page) => {
			await tab(page, 2);
			await page.locator('.row.link', { hasText: 'src/auth/router.ts' }).first().click();
		}
	},
	'history-tab': {
		steps: async (page) => {
			await tab(page, 3);
			await page.getByPlaceholder(/search/i).fill('retry');
		}
	},
	'cost-tab': { steps: (page) => tab(page, 4) },
	'memory-tab': {
		steps: (page) => tab(page, 5)
	},
	'token-distance-visualizer': {
		view: { fewTokens: true },
		steps: async (page) => {
			await tab(page, 4);
			await page.getByRole('button', { name: /distance/i }).click();
			await page.waitForTimeout(9000);
		}
	},
	'tray-popover': { view: { window: 'popover' }, route: '/popover', size: [320, 400], scale: 3 }
};

async function main() {
	const wanted = process.argv.slice(2);
	mkdirSync(cache, { recursive: true });
	await bundle();
	const server = await serve();
	const browser = await launch();
	const { default: sharp } = await import(path.join(root, 'website/node_modules/sharp/lib/index.js'));
	try {
		await Promise.all(
			Object.entries(shots)
				.filter(([name]) => !wanted.length || wanted.includes(name))
				.map(async ([name, { steps, ...options }]) => {
					const page = await open(browser, server.url, options);
					await steps?.(page);
					await page.waitForTimeout(900);
					const file = path.join(docs, `${name}.png`);
					const png = await page.screenshot({ animations: 'disabled', caret: 'hide' });
					await sharp(png).png({ palette: true, quality: 95 }).toFile(file);
					await sharp(png).webp({ quality: 88 }).toFile(path.join(web, `${name}.webp`));
					if (name === 'monitor-tab') {
						// The card a link to the site shows: the top of the Monitor, 1200×630.
						const top = await sharp(png).extract({ left: 0, top: 0, width: 2560, height: 1344 }).toBuffer();
						await sharp(top).resize(1200, 630).png({ palette: true, quality: 95 }).toFile(path.join(root, 'website/public/og-image.png'));
					}
					const missing = await page.evaluate(() => window.__C9_VISUAL_UNHANDLED__);
					if (missing.length) throw new Error(`${name}: no data for ${missing}`);
					console.log(name);
				})
		);
	} finally {
		await browser.close();
		server.stop();
	}
}

if (process.argv[1] === fileURLToPath(import.meta.url)) await main();
