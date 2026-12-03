// Guard: every scripts/test-*.mjs runs in CI, or is skipped on purpose.
//
// A test file counts as "in CI" when .github/workflows/ci.yml names its path
// (scripts/test-x.mjs) on a non-comment line, directly or through
// `npm run <name>` (resolved through package.json "scripts").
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

const TEST_PATH = /scripts\/test-[\w.-]+\.mjs/g;

function codeLines(text) {
	return text.split('\n').filter((line) => !line.trimStart().startsWith('#'));
}

/** Test script paths that ci.yml runs, directly or via `npm run`. */
export function ciTestPaths(ciYaml, packageScripts) {
	const paths = new Set();
	const addFrom = (text) => {
		for (const m of text.matchAll(TEST_PATH)) paths.add(m[0]);
	};
	for (const line of codeLines(ciYaml)) {
		addFrom(line);
		for (const m of line.matchAll(/npm run ([\w:.-]+)/g)) {
			const command = packageScripts[m[1]];
			if (command) addFrom(command);
		}
	}
	return paths;
}

test('ciTestPaths ignores comments and resolves npm run', () => {
	const ci = [
		'      # node --test scripts/test-commented.mjs',
		'      run: node --test scripts/test-a.mjs scripts/test-b-c.mjs',
		'      run: npm run test:x'
	].join('\n');
	const paths = ciTestPaths(ci, { 'test:x': 'node scripts/test-x.mjs' });
	assert.deepEqual([...paths].sort(), ['scripts/test-a.mjs', 'scripts/test-b-c.mjs', 'scripts/test-x.mjs']);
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
