/**
 * Records the demo of the README and the website: the built app with the
 * made-up data in `fixtures.ts`, driven frame by frame.
 *
 *   npx vite build && node tests/visual/site/demo.mjs
 *
 * Needs ffmpeg. Writes website/public/screenshots/demo.mp4 and
 * docs/screenshots/demo.gif. The page clock and every animation move by one
 * frame per picture, so the result does not depend on the machine's speed.
 */
import { spawn, spawnSync } from 'node:child_process';
import { once } from 'node:events';
import { mkdirSync, statSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { bundle, launch, open, serve } from './shots.mjs';

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../../..');
const mp4 = path.join(root, 'website/public/screenshots/demo.mp4');
const gif = path.join(root, 'docs/screenshots/demo.gif');
const FPS = 30;
const SCALE = 1.5;

mkdirSync(path.join(root, 'tests/visual/.cache/site'), { recursive: true });
await bundle();
const server = await serve();
const browser = await launch();
const page = await open(browser, server.url, { video: true, scale: SCALE, storage: { sessionViewMode: 'all' } });

const encoder = spawn('ffmpeg', ['-v', 'error', '-y', '-f', 'image2pipe', '-c:v', 'mjpeg', '-r', String(FPS), '-i', '-',
	'-c:v', 'libx264', '-preset', 'slow', '-crf', '23', '-pix_fmt', 'yuv420p', '-movflags', '+faststart', '-an', mp4], { stdio: ['pipe', 'inherit', 'inherit'] });

// Cursor drawn by us, and animations driven by the frame counter.
await page.evaluate(() => {
	const cursor = document.createElement('div');
	cursor.innerHTML = '<svg width="22" height="22" viewBox="0 0 24 24"><path d="M4 2l15 11-7 1.2L8.6 21z" fill="#fff" stroke="#000" stroke-width="1.4"/></svg>';
	cursor.style.cssText = 'position:fixed;left:0;top:0;z-index:2147483647;pointer-events:none;transform-origin:4px 2px';
	document.body.appendChild(cursor);
	const clocks = new Map();
	window.__cursor = (x, y, down) => (cursor.style.transform = `translate(${x - 4}px, ${y - 2}px) scale(${down ? 0.85 : 1})`);
	/** Moves every animation by `ms`; says whether something still moves. */
	window.__step = (ms) => {
		let moving = false;
		for (const a of document.getAnimations()) {
			if (a.playState === 'finished') continue;
			const time = (clocks.get(a) ?? 0) + ms;
			const end = a.effect?.getComputedTiming().endTime ?? 0;
			clocks.set(a, time);
			if (time >= end) {
				a.finish();
			} else {
				a.pause();
				a.currentTime = time;
			}
			// A pulsing dot never ends and is not worth a picture of its own.
			if (end !== Infinity) moving = true;
		}
		return moving;
	};
});

let at = [700, 760];
let last;
let frames = 0;
async function frame(still = false) {
	await page.clock.runFor(1000 / FPS);
	const moving = await page.evaluate(([ms, x, y, down]) => (window.__cursor(x, y, down), window.__step(ms)), [1000 / FPS, ...at, pressed]);
	// While nothing moves, one picture in five is enough (dots still pulse).
	if (!still || moving || !last || frames % 5 === 0) last = await page.screenshot({ type: 'jpeg', quality: 92, animations: 'allow', caret: 'initial' });
	if (!encoder.stdin.write(last)) await once(encoder.stdin, 'drain');
	frames++;
}
let pressed = false;
const hold = async (seconds) => {
	for (let i = 0; i < seconds * FPS; i++) await frame(true);
};
async function moveTo(target, seconds = 0.7) {
	const box = await target.boundingBox();
	if (!box) throw new Error(`not on the page: ${target}`);
	const to = [box.x + Math.min(box.width / 2, 160), box.y + box.height / 2];
	const from = at;
	const steps = Math.round(seconds * FPS);
	for (let i = 1; i <= steps; i++) {
		const t = i / steps;
		const ease = t < 0.5 ? 4 * t ** 3 : 1 - (-2 * t + 2) ** 3 / 2;
		at = [from[0] + (to[0] - from[0]) * ease, from[1] + (to[1] - from[1]) * ease];
		await page.mouse.move(...at);
		await frame();
	}
}
async function click(target, seconds) {
	await moveTo(target, seconds);
	pressed = true;
	await frame();
	await frame();
	await page.mouse.down();
	await page.mouse.up();
	pressed = false;
	await frame();
}
const tab = (name) => page.locator('nav, header, .tabs, body').first().getByRole('button', { name: new RegExp(`^\\W*${name}`, 'i') }).first();
const set = (id, changes) => page.evaluate(([id, changes]) => window.__C9_SITE__.set(id, changes), [id, changes]);

// The OAuth session still works when the demo starts.
const asked = await page.evaluate(async () => {
	const s = (await window.__TAURI_INTERNALS__.invoke('get_sessions')).find((s) => s.id === 'site-oauth');
	return { status: s.status, pendingToolName: s.pendingToolName, pendingToolInput: s.pendingToolInput, waitingFor: s.waitingFor, latestMessage: s.latestMessage };
});
await set('site-oauth', { status: 'Working', pendingToolName: null, pendingToolInput: null, waitingFor: null, latestMessage: 'Running the auth tests' });
for (let i = 0; i < 60; i++) {
	await page.clock.runFor(1000 / FPS);
	await page.evaluate(() => window.__step(1000 / 30));
}

// 1. An agent stops on a permission prompt and moves to the top.
await hold(1.6);
await set('site-oauth', asked);
await hold(2.4);
// 2. Open it: the request, and what the agent did before.
await click(page.locator('.session-card', { hasText: 'OAuth login' }).first());
await hold(3.4);
await page.keyboard.press('Escape');
await hold(0.6);
// 3. Review: the claim, the flag, and the moment in the timeline.
await click(tab('review'));
await hold(2.6);
await click(page.locator('.flag').first());
await hold(2.8);
await page.keyboard.press('Escape');
await hold(0.4);
await click(page.locator('.row.link', { hasText: 'src/auth/router.ts' }).first());
await hold(2.6);
await page.keyboard.press('Escape');
// 4. History: search inside every past conversation.
await click(tab('history'));
await hold(0.6);
await click(page.getByPlaceholder(/search/i), 0.5);
for (const letter of 'retry') {
	await page.keyboard.type(letter);
	for (let i = 0; i < 4; i++) await frame();
}
await hold(2.2);
// 5. Cost, one day.
await click(tab('cost'));
await hold(1.4);
await click(page.locator('.vchart-bar').nth(10));
await hold(2.2);
// 6. Back to the Monitor, dense.
await click(tab('monitor'));
await hold(0.4);
await click(page.getByRole('button', { name: /dense/i }).first());
await hold(2.4);

encoder.stdin.end();
await once(encoder, 'close');
await browser.close();
server.stop();
const made = spawnSync('ffmpeg', ['-v', 'error', '-y', '-i', mp4, '-filter_complex',
	'fps=10,scale=1000:-1:flags=lanczos,split[a][b];[a]palettegen=max_colors=96:stats_mode=diff[p];[b][p]paletteuse=dither=none:diff_mode=rectangle', gif], { stdio: 'inherit' });
if (made.status) throw new Error('ffmpeg could not make the GIF');
console.log(`${(frames / FPS).toFixed(1)} s, mp4 ${(statSync(mp4).size / 1e6).toFixed(1)} MB, gif ${(statSync(gif).size / 1e6).toFixed(1)} MB`);
