// CSS token check. Turns two design-system rules into a test:
//
// 1. Every `var(--name)` in src must name a custom property that is defined
//    somewhere in src. An undefined variable makes the declaration invalid at
//    computed-value time, so a `background: var(--bg-surface)` renders
//    transparent with no warning. Names inside fallbacks count too:
//    `var(--bg-card, var(--bg-surface))` fails, because a fallback that names
//    an undefined token hides typos instead of guarding against them.
//    Variables set at runtime (`style="--x: …"`, `style:--x={…}`,
//    `setProperty('--x', …)`) count as defined.
// 2. Amber is `var(--accent-amber)`. A hardcoded rgba/rgb(255, 102, 0 …)
//    literal drifts from the token; use
//    `color-mix(in srgb, var(--accent-amber) N%, transparent)` instead.
//
// Known limit: "defined" means defined anywhere in src. The check does not
// prove that the definition is in scope (an ancestor) at the use site.
//
// Run: node --test scripts/test-css-tokens.mjs

import assert from 'node:assert/strict';
import { readFileSync, readdirSync, statSync } from 'node:fs';
import { join, relative, extname } from 'node:path';
import { fileURLToPath } from 'node:url';
import { test } from 'node:test';

const ROOT = fileURLToPath(new URL('..', import.meta.url));
const SRC = join(ROOT, 'src');
const EXTENSIONS = new Set(['.svelte', '.css', '.ts', '.js', '.html']);

/** Replace comments with spaces, keeping newlines so line numbers stay. */
export function stripComments(text) {
	const blank = (m) => m.replace(/[^\n]/g, ' ');
	return text.replace(/\/\*[\s\S]*?\*\//g, blank).replace(/<!--[\s\S]*?-->/g, blank);
}

/** Custom property names defined in a source text. */
export function collectDefinitions(text) {
	const names = new Set();
	const src = stripComments(text);
	// `--name:` in CSS blocks and style attributes; `'--name':` in object keys.
	for (const m of src.matchAll(/(?<![\w-])(--[A-Za-z_][\w-]*)['"]?\s*:/g)) names.add(m[1]);
	// Svelte style directive: style:--name={…}
	for (const m of src.matchAll(/style:(--[A-Za-z_][\w-]*)/g)) names.add(m[1]);
	// element.style.setProperty('--name', …)
	for (const m of src.matchAll(/setProperty\(\s*['"`](--[A-Za-z_][\w-]*)/g)) names.add(m[1]);
	return names;
}

/** Every custom property named inside var(), nested fallbacks included. */
export function collectUses(text) {
	const uses = [];
	const src = stripComments(text);
	for (const m of src.matchAll(/var\(\s*(--[A-Za-z_][\w-]*)/g)) {
		const line = src.slice(0, m.index).split('\n').length;
		uses.push({ name: m[1], line });
	}
	return uses;
}

const AMBER_LITERAL = /rgba?\(\s*255(?!\d)\s*,?\s*102(?!\d)\s*,?\s*0(?![.\d%])/g;

/** Hardcoded amber literals: rgba(255, 102, 0, …) or rgb(255 102 0 / …). */
export function findAmberLiterals(text) {
	const hits = [];
	const src = stripComments(text);
	for (const m of src.matchAll(AMBER_LITERAL)) {
		hits.push({ text: m[0], line: src.slice(0, m.index).split('\n').length });
	}
	return hits;
}

function walk(dir, out = []) {
	for (const entry of readdirSync(dir)) {
		const path = join(dir, entry);
		if (statSync(path).isDirectory()) walk(path, out);
		else if (EXTENSIONS.has(extname(path))) out.push(path);
	}
	return out;
}

/** Check a map of { path: text }. Returns the problems as messages. */
export function checkSources(sources) {
	const defined = new Set();
	for (const text of Object.values(sources)) {
		for (const name of collectDefinitions(text)) defined.add(name);
	}
	const bgTokens = [...defined].filter((n) => n.startsWith('--bg-')).sort();
	const problems = [];
	for (const [path, text] of Object.entries(sources)) {
		for (const { name, line } of collectUses(text)) {
			if (defined.has(name)) continue;
			const hint = name.startsWith('--bg-')
				? `Use a defined background token: ${bgTokens.join(', ')}.`
				: name === '--border'
					? 'Use --border-default.'
					: 'Define it (app.css :root or the component <style>) or use an existing token from src/app.css.';
			problems.push(
				`${path}:${line}: var(${name}) is not defined anywhere in src, so the declaration renders as if unset. ${hint}`
			);
		}
		for (const { text: literal, line } of findAmberLiterals(text)) {
			problems.push(
				`${path}:${line}: hardcoded amber "${literal}…". Use var(--accent-amber), or color-mix(in srgb, var(--accent-amber) N%, transparent) for a translucent amber (N = alpha × 100). In canvas code, use the AMBER constant with ctx.globalAlpha.`
			);
		}
	}
	return problems;
}

test('fixture: a variable defined in the same component passes', () => {
	const src = '<div style="--cols: 3"></div><style>.a { --gap: 2px; gap: var(--gap); grid: var(--cols); }</style>';
	assert.deepEqual(checkSources({ 'a.svelte': src }), []);
});

test('fixture: runtime-set variables count as defined', () => {
	const src = `<span style:--elapsed={x}></span><script>el.style.setProperty('--w', '1px')</script>
<style>.a { width: var(--elapsed); height: var(--w); }</style>`;
	assert.deepEqual(checkSources({ 'a.svelte': src }), []);
});

test('fixture: an undefined variable fails and lists the --bg-* tokens', () => {
	const problems = checkSources({
		'app.css': ':root { --bg-card: #111; --bg-base: #000; }',
		'a.svelte': '<style>.a { background: var(--bg-surface); }</style>'
	});
	assert.equal(problems.length, 1);
	assert.match(problems[0], /a\.svelte:1: var\(--bg-surface\) is not defined/);
	assert.match(problems[0], /--bg-base, --bg-card/);
});

test('fixture: an undefined name inside a fallback fails', () => {
	const problems = checkSources({
		'app.css': ':root { --bg-card: #111; }',
		'a.css': '.a { background: var(--bg-card, var(--bg-surface)); }'
	});
	assert.equal(problems.length, 1);
	assert.match(problems[0], /var\(--bg-surface\)/);
});

test('fixture: --border suggests --border-default', () => {
	const [problem] = checkSources({ 'a.css': '.a { border-color: var(--border); }' });
	assert.match(problem, /Use --border-default/);
});

test('fixture: comments neither define nor use variables', () => {
	const src = '/* was var(--bg-surface); --ghost: 1px */ .a { color: var(--ghost); }';
	const problems = checkSources({ 'a.css': src });
	assert.equal(problems.length, 1);
	assert.match(problems[0], /var\(--ghost\)/);
});

test('fixture: amber literals fail in every spelling', () => {
	for (const literal of ['rgba(255, 102, 0, 0.1)', 'rgba(255,102,0,.5)', 'rgb(255 102 0 / 20%)', 'rgb( 255 , 102 , 0 )']) {
		const problems = checkSources({ 'a.css': `.a { color: ${literal}; }` });
		assert.equal(problems.length, 1, literal);
		assert.match(problems[0], /color-mix\(in srgb, var\(--accent-amber\) N%, transparent\)/);
	}
	assert.deepEqual(checkSources({ 'a.css': '.a { color: rgba(255, 102, 0.5, 1); color: rgba(255, 1020, 0); }' }).length, 0);
});

test('src uses only defined CSS variables and no hardcoded amber', () => {
	const sources = {};
	for (const path of walk(SRC)) sources[relative(ROOT, path)] = readFileSync(path, 'utf8');
	const problems = checkSources(sources);
	if (problems.length > 0) assert.fail(`${problems.length} CSS token problem(s):\n${problems.join('\n')}`);
});
