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
//    literal drifts from the token; use `rgba(var(--accent-amber-rgb), A)`
//    instead. Not color-mix(): WKWebView on macOS 10.15 (the app's minimum)
//    does not support it.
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

/**
 * Replace comments with spaces, keeping newlines so line numbers stay.
 * Covers block and HTML comments, and `//` line comments that start a line
 * or follow a `;`. Other `//` (url(//cdn…), https://…, strings) is kept.
 * Comment markers inside strings are not special-cased.
 */
export function stripComments(text) {
	const blank = (m) => m.replace(/[^\n]/g, ' ');
	return text
		.replace(/\/\*[\s\S]*?\*\//g, blank)
		.replace(/<!--[\s\S]*?-->/g, blank)
		.replace(/(^|;)([ \t]*)\/\/[^\n]*/gm, (m, lead, ws) => lead + ws + blank(m.slice(lead.length + ws.length)));
}

/** Custom property names defined in a source text. */
export function collectDefinitions(text) {
	const names = new Set();
	const src = stripComments(text);
	// `--name:` in CSS blocks and style attributes; `'--name':` in object keys.
	for (const m of src.matchAll(/(?<![\w-])(--[A-Za-z_][\w-]*)['"]?\s*:/g)) names.add(m[1]);
	// Svelte style directive: style:--name={…}
	for (const m of src.matchAll(/style:(--[A-Za-z_][\w-]*)/g)) names.add(m[1]);
	// Svelte component style prop: <Select --name="28px" /> or --name={…}
	for (const m of src.matchAll(/\s(--[A-Za-z_][\w-]*)=["'{]/g)) names.add(m[1]);
	// element.style.setProperty('--name', …)
	for (const m of src.matchAll(/style\.setProperty\s*\(\s*['"`](--[A-Za-z_][\w-]*)/g)) names.add(m[1]);
	return names;
}

/** Every custom property named inside var(), nested fallbacks included. */
export function collectUses(text) {
	const uses = [];
	const src = stripComments(text);
	for (const m of src.matchAll(/(?<![\w-])var\(\s*(--[A-Za-z_][\w-]*)/gi)) {
		const line = src.slice(0, m.index).split('\n').length;
		uses.push({ name: m[1], line });
	}
	return uses;
}

const AMBER_LITERAL = /(?<![\w-])rgba?\(\s*255(?:\.0+)?(?![.\d%])\s*,?\s*102(?:\.0+)?(?![.\d%])\s*,?\s*0(?:\.0+)?(?![.\d%])/gi;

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
				`${path}:${line}: hardcoded amber "${literal}…". Use var(--accent-amber), or rgba(var(--accent-amber-rgb), A) for a translucent amber with alpha A (not color-mix(): macOS 10.15 WebKit lacks it). In canvas code, use the AMBER constant with ctx.globalAlpha.`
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

test('fixture: component style props count as defined', () => {
	const files = {
		'Select.svelte': '<style>.t { height: var(--select-height, 34px); font-size: var(--select-font-size); }</style>',
		'Use.svelte': '<Select --select-height="28px" --select-font-size={small ? \'10px\' : \'11px\'} />'
	};
	assert.deepEqual(checkSources(files), []);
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
	const js = "<script>\n\t// --gone: old token\n// Example: var(--example)\nconst u = 'https://x'; // var(--trailing)\n</script><style>.a { color: var(--gone); background: url(//cdn/a.png); border-color: var(--late); }</style>";
	const jsProblems = checkSources({ 'a.svelte': js });
	assert.deepEqual(jsProblems.map((x) => x.match(/var\((--[\w-]+)\)/)[1]), ['--gone', '--late']);
});

test('fixture: uppercase VAR() is checked, unrelated setProperty is not a definition', () => {
	const problems = checkSources({ 'a.css': ".a { color: VAR(--missing); } settings.setProperty('--x', 1); .b { color: var(--x); }" });
	assert.equal(problems.length, 2);
});

test('--accent-amber-rgb matches --accent-amber', () => {
	const css = readFileSync(join(SRC, 'app.css'), 'utf8');
	const hex = css.match(/--accent-amber:\s*#([0-9a-fA-F]{6})\s*;/)?.[1];
	const rgb = css.match(/--accent-amber-rgb:\s*([^;]+);/)?.[1];
	assert.ok(hex && rgb, 'app.css defines --accent-amber (#rrggbb) and --accent-amber-rgb');
	const expected = [0, 2, 4].map((i) => parseInt(hex.slice(i, i + 2), 16)).join(', ');
	assert.equal(rgb.trim(), expected, `Set --accent-amber-rgb to ${expected} to match --accent-amber #${hex}.`);
});

test('fixture: amber literals fail in every spelling', () => {
	for (const literal of ['rgba(255, 102, 0, 0.1)', 'rgba(255,102,0,.5)', 'rgb(255 102 0 / 20%)', 'rgb( 255 , 102 , 0 )', 'RGB(255 102 0)', 'rgba(255, 102, 0.0, .5)']) {
		const problems = checkSources({ 'a.css': `.a { color: ${literal}; }` });
		assert.equal(problems.length, 1, literal);
		assert.match(problems[0], /rgba\(var\(--accent-amber-rgb\), A\)/);
	}
	const clean = '.a { color: rgba(255, 102, 0.5, 1); color: rgba(255, 1020, 0); } x = xrgb(255, 102, 0); .b { color: rgba(var(--accent-amber-rgb), 0.2); }';
	assert.deepEqual(findAmberLiterals(clean), []);
});

test('src uses only defined CSS variables and no hardcoded amber', () => {
	const sources = {};
	for (const path of walk(SRC)) sources[relative(ROOT, path)] = readFileSync(path, 'utf8');
	const problems = checkSources(sources);
	if (problems.length > 0) assert.fail(`${problems.length} CSS token problem(s):\n${problems.join('\n')}`);
});
