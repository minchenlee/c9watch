// Tests the daily harness version check (scripts/harness-drift.mjs) with
// canned replies. No network.
import assert from 'node:assert/strict';
import { test } from 'node:test';
import {
  PROVIDERS,
  buildRows,
  compareVersions,
  entryFromManifest,
  exitCode,
  lookupLatest,
  lookupPlan,
  parseCursorInstallScript,
  parseNpmVersion,
  readManifests,
  renderSummary,
  versionParts
} from './harness-drift.mjs';

const manifest = (provider, harnessVersion, latestVersionSource, sample = { expectedStatus: 'WaitingForInput' }) => ({
  provider,
  harnessVersion,
  latestVersionSource,
  samples: [sample]
});
const npm = (name) => ({ type: 'npm', package: name, distTag: 'latest' });
const reply = (status, body) => ({ ok: status >= 200 && status < 300, status, text: async () => body });
const quick = { attempts: 2, waitMs: 0 };

test('the real corpus manifests are readable and cover every provider', () => {
  const entries = readManifests();
  assert.deepEqual(entries.map((entry) => entry.provider), PROVIDERS);
  for (const entry of entries) {
    assert.ok(entry.verified === null || /^\d/.test(entry.verified), entry.provider);
    assert.match(lookupPlan(entry.source).url, /^https:\/\//);
  }
});

test('a missing, malformed or incomplete manifest is an error', () => {
  assert.throws(() => readManifests('/nonexistent-corpus'), /claude-code: cannot read/);
  assert.throws(() => readManifests('/x', () => ''), /cannot read/);
  assert.throws(() => readManifests('/x', () => 'null'), /is not an object/);
  const good = manifest('codex', '0.171.0', npm('@openai/codex'));
  assert.equal(entryFromManifest('codex', good).verified, '0.171.0');
  assert.throws(() => entryFromManifest('pi', good), /`provider` must be "pi"/);
  const { harnessVersion: _dropped, ...noVersion } = good;
  assert.throws(() => entryFromManifest('codex', noVersion), /needs `harnessVersion`/);
  assert.throws(() => entryFromManifest('codex', { ...good, harnessVersion: '' }), /non-empty string or null/);
  assert.throws(() => entryFromManifest('codex', { ...good, latestVersionSource: undefined }), /needs `latestVersionSource`/);
  assert.throws(() => entryFromManifest('codex', { ...good, latestVersionSource: { type: 'npm' } }), /package/);
  assert.throws(() => entryFromManifest('codex', { ...good, latestVersionSource: { type: 'guess' } }), /unknown/);
  assert.throws(() => entryFromManifest('codex', { ...good, samples: [] }), /at least one sample/);
});

test('a version the record does not say stays "not recorded"', () => {
  const entry = entryFromManifest('pi', manifest('pi', null, npm('@earendil-works/pi-coding-agent')));
  assert.equal(entry.verified, null);
  assert.deepEqual(compareVersions(null, '1.8.0'), {
    state: 'not-recorded',
    text: 'cannot compare (version not recorded)'
  });
});

test('a sample without an expected status is reported as not replayed', () => {
  const entry = entryFromManifest(
    'opencode',
    manifest('opencode', '2.0.15', npm('@opencode/cli'), { expectedStatus: null, statusReplay: 'blocked: waits for M8' })
  );
  assert.equal(entry.replay, 'rows only (blocked: waits for M8)');
  assert.equal(entryFromManifest('codex', manifest('codex', '1.0.0', npm('x'))).replay, 'status replay');
});

test('versions are compared by their leading numbers', () => {
  assert.deepEqual(versionParts('2.1.329'), [2, 1, 329]);
  assert.deepEqual(versionParts('2026.12.02-8b70b6c'), [2026, 12, 2]);
  assert.equal(versionParts('next'), null);
  assert.deepEqual(compareVersions('2.1.329', '2.1.336'), { state: 'behind', text: 'behind: patch +7' });
  assert.deepEqual(compareVersions('0.171.0', '0.174.0'), { state: 'behind', text: 'behind: minor +3' });
  assert.deepEqual(compareVersions('2.0.15', '3.0.0'), { state: 'behind', text: 'behind: major +1' });
  // 2.1.9 is older than 2.1.10: numbers, not text.
  assert.equal(compareVersions('2.1.9', '2.1.10').state, 'behind');
  assert.equal(compareVersions('2.1.10', '2.1.9').state, 'ahead');
  assert.equal(compareVersions('1.2', '1.2.1').state, 'behind');
  assert.deepEqual(compareVersions('1.8.0', '1.8.0'), { state: 'current', text: 'up to date' });
  assert.equal(compareVersions('1.8.0', '1.8.0-beta.1').state, 'unknown');
  assert.equal(compareVersions('1.8.0', null).state, 'unknown');
  assert.equal(compareVersions('1.8.0', 'next').state, 'unknown');
});

test('the lookup URL comes from the manifest source', () => {
  assert.equal(
    lookupPlan(npm('@anthropic-ai/claude-code')).url,
    'https://registry.npmjs.org/@anthropic-ai%2fclaude-code/latest'
  );
  assert.equal(lookupPlan({ type: 'npm', package: 'plain', distTag: 'stable' }).url, 'https://registry.npmjs.org/plain/stable');
  assert.equal(
    lookupPlan({ type: 'cursor-install-script', url: 'https://cursor.com/install' }).url,
    'https://cursor.com/install'
  );
});

test('replies are parsed, and anything else is no version', () => {
  assert.equal(parseNpmVersion('{"name":"x","version":"0.174.0"}'), '0.174.0');
  assert.equal(parseNpmVersion('"Not Found"'), null);
  assert.equal(parseNpmVersion('<html>'), null);
  assert.equal(parseNpmVersion('{"version":"latest"}'), null);
  const script =
    'echo "Installing Cursor CLI 2026.12.02-8b70b6c..."\n' +
    'DOWNLOAD_URL="https://downloads.cursor.com/lab/2026.12.02-8b70b6c/${OS}/${ARCH}/agent-cli-package.tar.gz"\n';
  assert.equal(parseCursorInstallScript(script), '2026.12.02-8b70b6c');
  assert.equal(parseCursorInstallScript('#!/bin/sh\necho moved\n'), null);
});

test('a lookup never throws and retries a failed request', async () => {
  let calls = 0;
  const flaky = async () => {
    calls += 1;
    if (calls === 1) throw new TypeError('fetch failed');
    return reply(200, '{"version":"1.8.0"}');
  };
  assert.deepEqual(await lookupLatest(npm('x'), { fetchImpl: flaky, ...quick }), { latest: '1.8.0', error: null });
  assert.equal(calls, 2);

  const down = async () => {
    throw new TypeError('fetch failed');
  };
  assert.deepEqual(await lookupLatest(npm('x'), { fetchImpl: down, ...quick }), { latest: null, error: 'TypeError' });

  calls = 0;
  const gone = async () => {
    calls += 1;
    return reply(404, '"Not Found"');
  };
  assert.deepEqual(await lookupLatest(npm('x'), { fetchImpl: gone, ...quick }), { latest: null, error: 'HTTP 404' });
  assert.equal(calls, 1, 'a 404 is not retried');

  const odd = async () => reply(200, '<html>maintenance</html>');
  assert.deepEqual(await lookupLatest(npm('x'), { fetchImpl: odd, ...quick }), {
    latest: null,
    error: 'no version in the reply'
  });
});

const entries = [
  entryFromManifest('claude-code', manifest('claude-code', '2.1.329', npm('@anthropic-ai/claude-code'))),
  entryFromManifest('codex', manifest('codex', '0.174.0', npm('@openai/codex'))),
  entryFromManifest('cursor', manifest('cursor', null, { type: 'cursor-install-script', url: 'https://cursor.com/install' })),
  entryFromManifest('pi', manifest('pi', null, npm('@earendil-works/pi-coding-agent'))),
  entryFromManifest(
    'opencode',
    manifest('opencode', '2.0.15', npm('@opencode/cli'), { expectedStatus: null, statusReplay: 'blocked: waits for M8' })
  )
];

test('the summary table lists every harness and how far behind it is', () => {
  const rows = buildRows(entries, [
    { latest: '2.1.336', error: null },
    { latest: '0.174.0', error: null },
    { latest: null, error: 'no version in the reply' },
    { latest: '1.8.0', error: null },
    { latest: null, error: 'HTTP 503' }
  ]);
  const summary = renderSummary(rows, '2026-12-04');
  assert.equal(
    summary,
    [
      '## Harness versions (2026-12-04)',
      '',
      '| Harness | Last verified (corpus) | Latest released | Status | Corpus test | Source of latest |',
      '|---|---|---|---|---|---|',
      '| Claude Code | 2.1.329 | 2.1.336 | behind: patch +7 | status replay | npm `@anthropic-ai/claude-code` (latest) |',
      '| Codex | 0.174.0 | 0.174.0 | up to date | status replay | npm `@openai/codex` (latest) |',
      '| Cursor | not recorded | unknown (no version in the reply) | unknown (lookup failed) | status replay | install script https://cursor.com/install |',
      '| Pi | not recorded | 1.8.0 | cannot compare (version not recorded) | status replay | npm `@earendil-works/pi-coding-agent` (latest) |',
      '| OpenCode | 2.0.15 | unknown (HTTP 503) | unknown (lookup failed) | rows only (blocked: waits for M8) | npm `@opencode/cli` (latest) |',
      '',
      'Behind: Claude Code (2.1.329 → 2.1.336).',
      'Could not compare: Cursor, OpenCode.',
      '',
      '"Last verified" is the harness version that wrote the record in `src-tauri/core/tests/corpus`. A harness that is behind does not fail this workflow; refresh its corpus record to catch up.',
      ''
    ].join('\n')
  );
});

test('behind or one failed lookup is not an error; no lookup at all is', () => {
  const some = buildRows(entries, [
    { latest: '9.0.0', error: null },
    ...entries.slice(1).map(() => ({ latest: null, error: 'HTTP 503' }))
  ]);
  assert.equal(some[0].state, 'behind');
  assert.equal(exitCode(some), 0);
  const none = buildRows(
    entries,
    entries.map(() => ({ latest: null, error: 'ENOTFOUND' }))
  );
  assert.equal(exitCode(none), 1);
  assert.match(renderSummary(none, '2026-12-04'), /No harness is known to be behind\.\nCould not compare: Claude Code, Codex, Cursor, Pi, OpenCode\./);
});
