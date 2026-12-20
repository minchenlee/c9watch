// The provider colours in `src-tauri/core/src/harness/registry.json`
// (`color.text` on badges, menu markers and dense tags; `color.fill` in the
// COST charts). A provider colour must never read as a status colour: the
// status bar, card borders and labels use colour to say "needs you".
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import { createModuleLoader } from './typescript-fixture.mjs';

const text = (path) => readFileSync(new URL(path, import.meta.url), 'utf8');
const registry = JSON.parse(text('../src-tauri/core/src/harness/registry.json'));
const css = text('../src/app.css');
const token = (name) => {
	const m = css.match(new RegExp(`--${name}:\\s*(#[0-9a-fA-F]{6})`));
	assert.ok(m, `--${name} not found in app.css`);
	return m[1];
};

const rgb = (hex) => [1, 3, 5].map((i) => parseInt(hex.slice(i, i + 2), 16) / 255);
const lin = (c) => (c <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4);
function luminance(hex) {
	const [r, g, b] = rgb(hex).map(lin);
	return 0.2126 * r + 0.7152 * g + 0.0722 * b;
}
function contrast(a, b) {
	const [hi, lo] = [luminance(a), luminance(b)].sort((x, y) => y - x);
	return (hi + 0.05) / (lo + 0.05);
}
function oklab(hex) {
	const [r, g, b] = rgb(hex).map(lin);
	const l = Math.cbrt(0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b);
	const m = Math.cbrt(0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b);
	const s = Math.cbrt(0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b);
	return [
		0.2104542553 * l + 0.793617785 * m - 0.0040720468 * s,
		1.9779984951 * l - 2.428592205 * m + 0.4505937099 * s,
		0.0259040371 * l + 0.7827717662 * m - 0.808675766 * s
	];
}
/** OKLab distance ×100: 15 and up tells two colours apart at a glance. */
function deltaE(a, b) {
	const [p, q] = [oklab(a), oklab(b)];
	return 100 * Math.hypot(p[0] - q[0], p[1] - q[1], p[2] - q[2]);
}

const STATUS = ['status-working', 'status-permission', 'status-input', 'accent-red'].map((name) => [name, token(name)]);
const CARD = token('bg-card');
const CHART = token('bg-elevated');

test('every registry provider has a #rrggbb text and fill colour', () => {
	for (const p of registry.providers) {
		assert.match(p.color?.text ?? '', /^#[0-9a-f]{6}$/, p.provider);
		assert.match(p.color?.fill ?? '', /^#[0-9a-f]{6}$/, p.provider);
	}
});

test('provider text colours are readable on a card and far from every status colour', () => {
	for (const p of registry.providers) {
		assert.ok(contrast(p.color.text, CARD) >= 4.5, `${p.provider} text contrast ${contrast(p.color.text, CARD).toFixed(2)}`);
		for (const [name, hex] of STATUS) {
			const d = deltaE(p.color.text, hex);
			// Provider colours are a soft tier (lower chroma than the status
			// neons), so even a near hue never reads as a status. Closest today:
			// Antigravity's sage to the your-turn green, 14.9.
			assert.ok(d >= 14, `${p.provider} text is ${d.toFixed(1)} from --${name}`);
		}
	}
});

test('provider text colours differ from each other; fills show on the chart ground', () => {
	const ps = registry.providers;
	for (let i = 0; i < ps.length; i++) {
		assert.ok(contrast(ps[i].color.fill, CHART) >= 3, `${ps[i].provider} fill contrast`);
		for (let j = i + 1; j < ps.length; j++) {
			const d = deltaE(ps[i].color.text, ps[j].color.text);
			// Soft colours sit closer together. Closest today: Cursor and Codex
			// (9.4), Antigravity and Pi (9.6), Copilot and OpenCode (9.8).
			// Badges always carry their name, so colour is the second cue; the
			// COST chart, where colour alone tells series apart, is checked below.
			assert.ok(d >= 9, `${ps[i].provider} and ${ps[j].provider} are ${d.toFixed(1)} apart`);
		}
	}
});

test('neighbouring COST series are told apart', async () => {
	const loader = createModuleLoader();
	await loader.load('./provider', '../src/lib/provider.ts');
	const { PROVIDER_SERIES } = await loader.load('./cost-semantics', '../src/lib/cost-semantics.ts');
	for (let i = 0; i + 1 < PROVIDER_SERIES.length; i++) {
		const [a, b] = [PROVIDER_SERIES[i], PROVIDER_SERIES[i + 1]];
		const d = deltaE(a.color, b.color);
		assert.ok(d >= 10, `${a.provider} and ${b.provider} are ${d.toFixed(1)} apart`);
	}
});

test('provider.ts reads the colours from the registry', async () => {
	const { createModuleLoader: make } = await import('./typescript-fixture.mjs');
	const provider = await make().load('./provider', '../src/lib/provider.ts');
	for (const p of registry.providers) {
		assert.equal(provider.providerColor(p.provider), p.color.text);
		assert.equal(provider.providerFill(p.provider), p.color.fill);
	}
	assert.equal(provider.providerColor('reported'), null);
});
