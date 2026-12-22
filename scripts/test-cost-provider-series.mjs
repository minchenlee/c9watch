// Golden checks for the COST tab provider series and window totals in
// src/lib/cost-semantics.ts. The reference functions are copies of the inline
// CostTracker.svelte code before PROVIDER_SERIES and summarizeCostDays existed,
// reduced to take the per-provider values in stacking order (claudeCode,
// cursor, omp, codex, pi), with the registry's fill colours.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import { createModuleLoader } from './typescript-fixture.mjs';

const loader = createModuleLoader();
await loader.load('./provider', '../src/lib/provider.ts');
const {
	axisMax,
	calendarDays,
	PROVIDER_SERIES,
	seriesColor,
	providerSeriesBlocks,
	providerSeriesBreakdown,
	providerSeriesGradient,
	summarizeCostDays,
	summarizeCostSessions
} = await loader.load('./cost-semantics', '../src/lib/cost-semantics.ts');
const { buildSessionCostMap, modelDisplayName, modelVersionRank } = await loader.load('./cost-utils', '../src/lib/cost-utils.ts');

const registry = JSON.parse(readFileSync(new URL('../src-tauri/core/src/harness/registry.json', import.meta.url), 'utf8'));
const fill = (id) => registry.providers.find((p) => p.provider === id).color.fill;

function referenceGradient([claude, cursor, omp, codex, pi]) {
	const providers = [
		{ color: fill('claudeCode'), value: claude },
		{ color: fill('cursor'), value: cursor },
		{ color: fill('omp'), value: omp },
		{ color: fill('codex'), value: codex },
		{ color: fill('pi'), value: pi }
	];
	const total = providers.reduce((sum, provider) => sum + provider.value, 0);
	let offset = 0;
	const stops = providers.map(({ color, value }) => {
		const start = total > 0 ? (offset / total) * 100 : 0;
		offset += value;
		const end = total > 0 ? (offset / total) * 100 : 100;
		return `${color} ${start}% ${end}%`;
	});
	return `linear-gradient(to top, ${stops.join(', ')})`;
}

function referenceBreakdown(values, format) {
	const providers = [
		{ label: 'Claude Code', provider: 'claudeCode' },
		{ label: 'Cursor', provider: 'cursor' },
		{ label: 'oh-my-pi', provider: 'omp' },
		{ label: 'Codex', provider: 'codex' },
		{ label: 'Pi', provider: 'pi' }
	];
	const total = values.reduce((sum, value) => sum + value, 0);
	const percentage = (value) => total > 0 ? `${((value / total) * 100).toFixed(0)}%` : '0%';
	return providers
		.map(({ label }, index) => `${label} ${format(values[index])} (${percentage(values[index])})`)
		.join(', ');
}

function referenceBlocks(fillPct, totalCols, [claude, cursor, omp, codex, pi]) {
	const filled = Math.round((fillPct / 100) * totalCols);
	const providers = [
		{ type: 'claude', value: claude },
		{ type: 'cursor', value: cursor },
		{ type: 'omp', value: omp },
		{ type: 'codex', value: codex },
		{ type: 'pi', value: pi }
	];
	const total = providers.reduce((sum, provider) => sum + provider.value, 0);
	const arr = [];
	for (let i = 0; i < filled && total > 0; i++) {
		const midpoint = ((i + 0.5) / filled) * total;
		let cumulative = 0;
		const provider = providers.find(({ value }) => {
			cumulative += value;
			return midpoint <= cumulative;
		}) ?? providers[providers.length - 1];
		arr.push({ type: provider.type });
	}
	while (arr.length < totalCols) arr.push({ type: 'empty' });
	return arr;
}

function referenceWindowTotals(days) {
	const cost = days.reduce((sum, d) => sum + summarizeCostSessions(d.sessions).cost, 0);
	const tokens = days.reduce((sum, d) => sum + d.sessions.reduce((s, x) => s + (x.totalTokens || 0), 0), 0);
	const unpricedTokens = days.reduce((sum, d) => sum + summarizeCostSessions(d.sessions).unpricedTokens, 0);
	return { cost, tokens, unpricedTokens };
}

// Deterministic PRNG so failures reproduce.
function rng(seed) {
	let x = seed >>> 0;
	return () => {
		x = (x * 1664525 + 1013904223) >>> 0;
		return x / 2 ** 32;
	};
}

function valueSets() {
	const rand = rng(42);
	const sets = [
		[0, 0, 0, 0, 0],
		[1, 0, 0, 0, 0],
		[0, 0, 0, 5, 0],
		[0, 0, 0, 0, 7],
		[0.1, 0.2, 0.3, 0.4, 0.5],
		[1e-9, 0, 1e9, 3, 2],
		[1, 1, 1, 1, 1]
	];
	for (let i = 0; i < 300; i++) {
		sets.push([0, 1, 2, 3, 4].map(() => (rand() < 0.3 ? 0 : rand() * (rand() < 0.5 ? 10 : 5e6))));
	}
	return sets;
}

const fmtUsd = (n) => `$${n.toFixed(2)}`;
const fmtTok = (n) => `${Math.round(n)}`;

test('PROVIDER_SERIES keeps provider ids, css types and order', () => {
	assert.deepEqual(PROVIDER_SERIES.map((s) => s.provider), ['claudeCode', 'cursor', 'omp', 'codex', 'pi']);
	assert.deepEqual(PROVIDER_SERIES.map((s) => s.type), ['claude', 'cursor', 'omp', 'codex', 'pi']);
	assert.deepEqual(PROVIDER_SERIES.map((s) => s.label.toUpperCase()), ['CLAUDE CODE', 'CURSOR', 'OH-MY-PI', 'CODEX', 'PI']);
	assert.deepEqual(PROVIDER_SERIES.filter((s) => s.alwaysInLegend).map((s) => s.provider), ['claudeCode', 'codex']);
	// Each series is painted in its registry fill, by type as well.
	for (const s of PROVIDER_SERIES) {
		assert.equal(s.color, fill(s.provider));
		assert.equal(seriesColor(s.type), s.color);
	}
	assert.equal(seriesColor('empty'), null);
});

test('providerSeriesGradient matches the old inline gradient', () => {
	for (const values of valueSets()) assert.equal(providerSeriesGradient(values), referenceGradient(values));
});

test('providerSeriesBreakdown matches the old inline label', () => {
	for (const values of valueSets()) {
		assert.equal(providerSeriesBreakdown(values, fmtUsd), referenceBreakdown(values, fmtUsd));
		assert.equal(providerSeriesBreakdown(values, fmtTok), referenceBreakdown(values, fmtTok));
	}
});

test('providerSeriesBlocks matches the old inline bar blocks', () => {
	const rand = rng(7);
	for (const values of valueSets()) {
		for (const cols of [1, 7, 40]) {
			for (const fill of [0, 2.5, 50, 99.9, 100, rand() * 100]) {
				assert.deepEqual(providerSeriesBlocks(values, fill, cols), referenceBlocks(fill, cols, values));
			}
		}
	}
});

test('summarizeCostDays is bit-identical to the old per-day window totals', () => {
	const rand = rng(1234);
	const providers = ['claudeCode', 'codex', 'cursor', 'pi', 'omp', undefined];
	for (let run = 0; run < 50; run++) {
		const days = [];
		const dayCount = Math.floor(rand() * 10);
		for (let d = 0; d < dayCount; d++) {
			const sessions = [];
			const sessionCount = Math.floor(rand() * 6);
			for (let i = 0; i < sessionCount; i++) {
				const r = rand();
				sessions.push({
					provider: providers[Math.floor(rand() * providers.length)],
					cost: rand() * 13.37,
					totalTokens: rand() < 0.1 ? undefined : Math.floor(rand() * 1e6),
					costAvailable: r < 0.33 ? true : r < 0.66 ? false : undefined
				});
			}
			days.push({ date: `2026-10-${String(d + 1).padStart(2, '0')}`, sessions });
		}
		const actual = summarizeCostDays(days);
		const expected = referenceWindowTotals(days);
		assert.ok(Object.is(actual.cost, expected.cost), `cost ${actual.cost} != ${expected.cost}`);
		assert.ok(Object.is(actual.tokens, expected.tokens));
		assert.ok(Object.is(actual.unpricedTokens, expected.unpricedTokens));
	}
});

test('Claude models are named with their version', () => {
	const names = {
		'claude-opus-5-6': 'Opus 5.6',
		'claude-opus-5-5[1m]': 'Opus 5.5',
		'claude-opus-5': 'Opus 5',
		'claude-sonnet-4-5-20250929': 'Sonnet 4.5',
		'claude-fable-5-2': 'Fable 5.2',
		'gpt-5.4': 'gpt-5.4',
		unknown: '—'
	};
	for (const [id, name] of Object.entries(names)) assert.equal(modelDisplayName(id), name);
});

test('a version ranks by the newer versions of its family in the data', () => {
	const used = ['claude-opus-5-6', 'claude-opus-5-6[1m]', 'claude-opus-5-5', 'claude-opus-5', 'claude-fable-5-2', 'gpt-5.4'];
	const rank = (model) => modelVersionRank(model, used);
	assert.deepEqual(['claude-opus-5-6', 'claude-opus-5-5', 'claude-opus-5', 'claude-fable-5-2', 'gpt-5.4'].map(rank), [0, 1, 2, 0, 0]);
});

test('the chart has every calendar day, with the empty ones', () => {
	const day = (date) => ({ date, cost: 1, sessions: [{}] });
	const days = [day('2026-03-02'), day('2026-02-27')];
	const got = calendarDays(days, '2026-03-02', 4);
	assert.deepEqual(got.map((d) => [d.date, d.sessions.length]), [['2026-03-02', 1], ['2026-03-01', 0], ['2026-02-28', 0], ['2026-02-27', 1]]);
	// West of UTC a record can be dated tomorrow.
	assert.equal(calendarDays(days, '2026-03-01', 2)[0].date, '2026-03-02');
});

test('the axis ends at a round number whose half is round', () => {
	assert.deepEqual([0, 0.7, 1, 1.2, 37, 4.1, 612].map(axisMax), [0, 1, 1, 2, 40, 5, 1000]);
});

test('a session shows the model that cost most on its latest day', () => {
	const record = (date, model, cost, time) => ({ sessionId: 's', provider: 'claudeCode', date, model, cost, costAvailable: true, totalTokens: 1, timestamp: `${date}T${time}Z` });
	const map = buildSessionCostMap({ dailyCosts: [
		{ sessions: [record('2026-03-02', 'claude-opus-5-6', 5, '10:00:00'), record('2026-03-02', 'claude-haiku-5-5', 1, '11:00:00')] },
		{ sessions: [record('2026-03-01', 'claude-fable-5-2', 50, '10:00:00')] }
	] });
	const [session] = map.values();
	assert.equal(session.model, 'claude-opus-5-6');
	assert.equal(session.cost, 56);
	assert.equal(session.timestamp, '2026-03-02T11:00:00Z');
});

test('a session with one priced model has a cost', () => {
	const record = (model, cost, costAvailable) => ({ sessionId: 's', provider: 'claudeCode', date: '2026-03-02', model, cost, costAvailable, totalTokens: 1, timestamp: '2026-03-02T10:00:00Z' });
	for (const records of [[record('a', 12, true), record('b', 0, false)], [record('b', 0, false), record('a', 12, true)]]) {
		const [session] = buildSessionCostMap({ dailyCosts: [{ sessions: records }] }).values();
		assert.deepEqual([session.cost, session.costAvailable, session.model], [12, true, 'a']);
	}
});
