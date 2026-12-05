// Guard: every scripts/test-*.mjs runs in CI, or is skipped on purpose.
//
// A test file counts as "in CI" when .github/workflows/ci.yml names its path
// (scripts/test-x.mjs) outside a `#` comment and not in an `echo`, directly
// or through `npm run <name>` (resolved through package.json "scripts",
// nested `npm run` included). It is a text check, not a shell parser.
//
// Run: node --test scripts/test-ci-lists-all-tests.mjs

import assert from 'node:assert/strict';
import { existsSync, readFileSync, readdirSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { test } from 'node:test';

const ROOT = fileURLToPath(new URL('..', import.meta.url));

// Test scripts that CI does not run. Each entry needs a reason.
const SKIP = {
	// Needs a built c9watch binary as argv[2] (`node scripts/test-claude-usage-bridge.mjs
	// <path/to/c9watch>`). The `check` job builds no binary. Candidate: the
	// linux-cli job, after the release tarball build.
	'scripts/test-claude-usage-bridge.mjs': 'needs a built c9watch binary as argv[2]'
};

const TEST_PATH = /scripts\/test-[\w.-]+\.mjs(?![\w.])/g;
const NPM_RUN = /npm run ["']?([\w:.-]+)/g;

/** Cut a `#` comment that starts outside quotes, at line start or after whitespace. */
function stripComment(line) {
	let quote = null;
	for (let i = 0; i < line.length; i++) {
		const c = line[i];
		if (quote) {
			if (c === quote) quote = null;
		} else if (c === '"' || c === "'") {
			quote = c;
		} else if (c === '#' && (i === 0 || /\s/.test(line[i - 1]))) {
			return line.slice(0, i);
		}
	}
	return line;
}

/** Shell commands without comments and without `echo` commands. */
function codeLines(text) {
	return text
		.replace(/\\\n/g, ' ')
		.split('\n')
		.map(stripComment)
		.flatMap((line) => line.split(/&&|\|\||[;|]/))
		.filter((command) => !/^\s*(run:\s*)?(-\s*)?echo\b/.test(command));
}

/** Test script paths that ci.yml runs, directly or via `npm run`. */
export function ciTestPaths(ciYaml, packageScripts) {
	const paths = new Set();
	const seen = new Set();
	const addFrom = (text) => {
		for (const line of codeLines(text)) {
			for (const m of line.matchAll(TEST_PATH)) paths.add(m[0]);
			for (const m of line.matchAll(NPM_RUN)) {
				if (seen.has(m[1]) || !packageScripts[m[1]]) continue;
				seen.add(m[1]);
				addFrom(packageScripts[m[1]]);
			}
		}
	};
	addFrom(ciYaml);
	return paths;
}

test('ciTestPaths ignores comments and resolves npm run', () => {
	const ci = [
		'      # node --test scripts/test-commented.mjs',
		'      run: node --test scripts/test-a.mjs scripts/test-b-c.mjs',
		'      run: npm run test:x',
		'      run: npm run "test:y"',
		'      run: echo skipping # node --test scripts/test-hidden.mjs',
		'      run: echo node --test scripts/test-echoed.mjs',
		'      run: node --test scripts/test-old.mjs.bak',
		"      run: : ' # '; node --test scripts/test-quoted-hash.mjs && echo ok",
		'      run: echo a \\\n        scripts/test-continued-echo.mjs',
		'      run: node --test scripts/test-foo.regression.mjs'
	].join('\n');
	const scripts = { 'test:x': 'node scripts/test-x.mjs', 'test:y': 'npm run test:z', 'test:z': 'node scripts/test-z.mjs' };
	const paths = ciTestPaths(ci, scripts);
	assert.deepEqual([...paths].sort(), ['scripts/test-a.mjs', 'scripts/test-b-c.mjs', 'scripts/test-foo.regression.mjs', 'scripts/test-quoted-hash.mjs', 'scripts/test-x.mjs', 'scripts/test-z.mjs']);
});

test('every scripts/test-*.mjs runs in CI or is in the skip list', () => {
	const ci = readFileSync(new URL('../.github/workflows/ci.yml', import.meta.url), 'utf8');
	const pkg = JSON.parse(readFileSync(new URL('../package.json', import.meta.url), 'utf8'));
	const inCi = ciTestPaths(ci, pkg.scripts ?? {});
	const files = readdirSync(new URL('.', import.meta.url))
		.filter((name) => /^test-.*\.mjs$/.test(name))
		.map((name) => `scripts/${name}`);

	const problems = [];
	for (const file of files) {
		if (!inCi.has(file) && !(file in SKIP)) {
			problems.push(
				`${file} does not run in CI. Add it to .github/workflows/ci.yml, or add it to SKIP in scripts/test-ci-lists-all-tests.mjs with a reason.`
			);
		}
	}
	for (const file of Object.keys(SKIP)) {
		if (!existsSync(`${ROOT}${file}`)) problems.push(`${file} is in SKIP but does not exist. Remove it from SKIP.`);
		if (inCi.has(file)) problems.push(`${file} is in SKIP but ci.yml runs it. Remove it from SKIP.`);
	}
	for (const file of inCi) {
		if (!existsSync(`${ROOT}${file}`)) problems.push(`ci.yml names ${file}, which does not exist. Fix the path in ci.yml.`);
	}
	if (problems.length > 0) assert.fail(problems.join('\n'));
});
