// Guard: Rust code writes c9watch's own files through core/src/state_file.rs.
//
// A plain `fs::write` leaves half a file after a crash, and a
// read-change-write without a lock loses what another c9watch process saved.
// state_file.rs has the one careful version of both. Test code is not
// checked. It is a text check, not a Rust parser: it finds the calls that write,
// not a missing lock.
//
// Run: node --test scripts/test-state-files.mjs

import assert from 'node:assert/strict';
import { readFileSync, readdirSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { test } from 'node:test';

const ROOT = fileURLToPath(new URL('../src-tauri/', import.meta.url));

// Files that may open, write or rename by hand: how many calls, and why.
const ALLOWED = {
	'src/lib.rs': { calls: 1, reason: 'an exported picture in the temp folder' },
	'core/src/session/changes.rs': { calls: 1, reason: 'copies in a temp folder for the diff tool' },
	'core/src/lib.rs': { calls: 1, reason: "appends a title to Claude Code's transcript" },
	'core/src/session/cache.rs': { calls: 1, reason: 'opens for reading only' },
	'core/src/session/teammates.rs': { calls: 1, reason: 'opens for reading only, in tests' },
	'core/src/session/local_index/store.rs': { calls: 1, reason: 'creates the SQLite file with its permissions' }
};

const WRITE = /\bfs::(?:write|rename|copy)\(|\bFile::create(?:_new)?\(|\bFile::options\(|\bOpenOptions::new\(|\buse std::fs::(?:write;|rename;|copy;|\{[^}]*\b(?:write|rename|copy)\b[^}]*\};)/g;

/** Rust source without line comments and without `#[cfg(test)]` modules. */
export function productionCode(source) {
	return source
		.replace(/^\s*\/\/.*$/gm, '')
		.replace(/^#\[cfg\((?:all\()?test\b[^\n]*\n(?:#\[[^\n]*\n)*(?:pub(?:\([^)]*\))? )?mod \w+ \{\n[\s\S]*?^\}/gm, '');
}

/** Files of modules declared as `#[cfg(test)] mod x;`, by name. */
function testModules(sources) {
	const names = new Set();
	for (const source of Object.values(sources)) {
		for (const m of source.matchAll(/#\[cfg\((?:all\()?test\b[^\n]*\n(?:#\[path = "([\w/.]+)"\]\n)?(?:pub(?:\([^)]*\))? )?mod (\w+);/g)) {
			names.add(m[1] ?? `${m[2]}.rs`);
		}
	}
	return names;
}

test('productionCode drops comments and test modules only', () => {
	const source = [
		'// fs::write(a)',
		'fn a() { fs::rename(b, c); }',
		'#[cfg(test)]',
		'mod tests {',
		'    fn t() { fs::write(x, y); }',
		'}',
		'fn d() { File::create(e); }'
	].join('\n');
	assert.deepEqual(productionCode(source).match(WRITE), ['fs::rename(', 'File::create(']);
});

test('state files are written through state_file.rs', () => {
	const sources = {};
	for (const dir of ['src', 'core/src']) {
		for (const name of readdirSync(ROOT + dir, { recursive: true })) {
			const path = `${dir}/${name}`.replaceAll('\\', '/');
			if (path.endsWith('.rs')) sources[path] = readFileSync(ROOT + path, 'utf8');
		}
	}
	const skipped = testModules(sources);
	const problems = [];
	for (const [path, source] of Object.entries(sources)) {
		if (path === 'core/src/state_file.rs' || skipped.has(path.split('/').at(-1))) continue;
		const found = productionCode(source).match(WRITE)?.length ?? 0;
		const allowed = ALLOWED[path]?.calls ?? 0;
		if (found !== allowed) {
			problems.push(
				`${path} opens for writing or renames files by hand ${found} times, ${allowed} allowed. Use c9watch_core::state_file, or change ALLOWED in scripts/test-state-files.mjs with a reason.`
			);
		}
	}
	for (const path of Object.keys(ALLOWED)) {
		if (!(path in sources)) problems.push(`${path} is in ALLOWED but does not exist.`);
	}
	if (problems.length > 0) assert.fail(problems.join('\n'));
});
