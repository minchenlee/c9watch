// Tests the daily harness version check (scripts/harness-drift.mjs) with
// canned replies. No network.
import assert from 'node:assert/strict';
import { test } from 'node:test';
import {
  PROVIDERS,
  WITHOUT_CORPUS,
  annotations,
  buildRows,
  cell,
  checkReplayLog,
  compareVersions,
  entryFromManifest,
  exitCode,
  isVersion,
  lookupLatest,
  lookupPlan,
  main,
  parseArgs,
  parseCursorInstallScript,
  parseNpmVersion,
  parseSemver,
  readManifests,
  renderReplaySummary,
  renderSummary,
  replayExitCode,
  versionParts
} from './harness-drift.mjs';

const T = 'session::corpus_replay::';
const manifest = (provider, harnessVersion, latestVersionSource, sample = {}) => ({
  provider,
  harnessVersion,
  latestVersionSource,
  samples: [{ expectedStatus: 'WaitingForInput', replayTests: [`${T}${provider.replace('-', '_')}_replays`], ...sample }]
});
const npm = (name) => ({ type: 'npm', package: name, distTag: 'latest' });
const cursorSource = { type: 'cursor-install-script', url: 'https://cursor.com/install' };
const reply = (status, body) => ({ ok: status >= 200 && status < 300, status, text: async () => body });
const quick = { attempts: 2, waitMs: 0 };
const found = (latest) => ({ latest, error: null, broken: false });
const transient = (error) => ({ latest: null, error, broken: false });
const broken = (error) => ({ latest: null, error, broken: true });

test('the real corpus manifests are readable and cover every provider', () => {
  const entries = readManifests();
  assert.deepEqual(entries.map((entry) => entry.provider), PROVIDERS);
  for (const entry of entries) {
    assert.ok(entry.verified === null || isVersion(entry.verified), entry.provider);
    assert.match(lookupPlan(entry.source).url, /^https:\/\//);
    assert.ok(entry.replayTests.length >= 1, entry.provider);
  }
  // Claude Code has a test for each backend.
  assert.equal(entries[0].replayTests.length, 2);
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
  assert.throws(() => entryFromManifest('codex', { ...good, harnessVersion: '' }), /version string or null/);
  assert.throws(() => entryFromManifest('codex', { ...good, harnessVersion: '1.0 | <b>' }), /version string or null/);
  assert.throws(() => entryFromManifest('codex', { ...good, latestVersionSource: undefined }), /needs `latestVersionSource`/);
  assert.throws(() => entryFromManifest('codex', { ...good, latestVersionSource: { type: 'npm' } }), /package/);
  assert.throws(() => entryFromManifest('codex', { ...good, latestVersionSource: { type: 'guess' } }), /unknown/);
  assert.throws(() => entryFromManifest('codex', { ...good, samples: [] }), /at least one sample/);
  assert.throws(() => entryFromManifest('codex', { ...good, samples: [{ expectedStatus: 'Working' }] }), /replayTests/);
  assert.throws(
    () => entryFromManifest('codex', { ...good, samples: [{ replayTests: ['not a test | name'] }] }),
    /Rust test paths/
  );
});

test('a package name or URL that could change the request is refused', () => {
  const withSource = (source) => () => entryFromManifest('codex', manifest('codex', '1.0.0', source));
  for (const name of ['../../etc', 'a/b/c', '@scope/pkg/../x', 'pkg?x=1', 'pkg#frag', 'Pkg', '@/x', 'a b', '']) {
    assert.throws(withSource(npm(name)), /not an npm package name/, name);
  }
  assert.throws(withSource({ type: 'npm', package: 'ok', distTag: '../x' }), /dist-tag/);
  assert.doesNotThrow(withSource({ type: 'npm', package: '@earendil-works/pi-coding-agent' }));
  for (const url of ['http://cursor.com/install', 'file:///etc/passwd', 'https://user:pw@cursor.com/install', 'nope']) {
    assert.throws(withSource({ type: 'cursor-install-script', url }), /https URL/, url);
  }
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

test('semantic versions are compared by number, then by pre-release', () => {
  assert.deepEqual(parseSemver('2.1.329'), { numbers: [2, 1, 329], pre: null });
  assert.deepEqual(parseSemver('0.176.0-alpha.1+build.5'), { numbers: [0, 176, 0], pre: ['alpha', '1'] });
  assert.equal(parseSemver('2026.12.02-8b70b6c'), null, 'a leading zero is not a semantic version');
  assert.equal(parseSemver('1.2'), null);
  assert.deepEqual(compareVersions('2.1.329', '2.1.336'), { state: 'behind', text: 'behind: patch +7' });
  assert.deepEqual(compareVersions('0.171.0', '0.174.0'), { state: 'behind', text: 'behind: minor +3' });
  assert.deepEqual(compareVersions('2.0.15', '3.0.0'), { state: 'behind', text: 'behind: major +1' });
  // 2.1.9 is older than 2.1.10: numbers, not text.
  assert.equal(compareVersions('2.1.9', '2.1.10').state, 'behind');
  assert.equal(compareVersions('2.1.10', '2.1.9').state, 'ahead');
  assert.deepEqual(compareVersions('1.8.0', '1.8.0'), { state: 'current', text: 'same' });
  // A pre-release is lower than the release with the same numbers.
  assert.deepEqual(compareVersions('1.8.0-beta.1', '1.8.0'), {
    state: 'behind',
    text: 'behind: a pre-release of the latest version'
  });
  assert.equal(compareVersions('1.8.0', '1.8.0-beta.1').state, 'ahead');
  assert.equal(compareVersions('1.8.0-beta.2', '1.8.0-beta.10').state, 'behind');
  assert.equal(compareVersions('1.8.0-alpha', '1.8.0-alpha.1').state, 'behind');
  assert.equal(compareVersions('1.8.0-rc.1', '1.8.0-beta.9').state, 'ahead');
  assert.equal(compareVersions('1.8.0-1', '1.8.0-alpha').state, 'behind');
  assert.deepEqual(compareVersions('1.8.0+a', '1.8.0+b'), { state: 'current', text: 'same' });
  assert.equal(compareVersions('1.8.0', null).state, 'unknown');
});

test('other versions get an order but no major/minor/patch words', () => {
  assert.deepEqual(versionParts('2026.12.02-8b70b6c'), [2026, 12, 2]);
  assert.deepEqual(compareVersions('2026.11.20-aaaaaaa', '2026.12.02-8b70b6c'), {
    state: 'behind',
    text: 'behind (newer build)'
  });
  assert.deepEqual(compareVersions('2026.12.02-aaaaaaa', '2026.12.02-8b70b6c'), {
    state: 'behind',
    text: 'behind (different build)'
  });
  assert.deepEqual(compareVersions('2026.12.02-8b70b6c', '2026.12.02-8b70b6c'), { state: 'current', text: 'same' });
  assert.equal(compareVersions('2026.12.03-aaaaaaa', '2026.12.02-8b70b6c').state, 'ahead');
  assert.equal(compareVersions('1.2', '1.2.1').text, 'behind (newer build)');
  for (const [a, b] of [
    ['2026.11.20-a', '2026.12.02-b'],
    ['1.2', '1.2.1']
  ]) {
    assert.doesNotMatch(compareVersions(a, b).text, /major|minor|patch/);
  }
});

test('the lookup URL comes from the manifest source', () => {
  assert.equal(
    lookupPlan(npm('@anthropic-ai/claude-code')).url,
    'https://registry.npmjs.org/@anthropic-ai%2fclaude-code/latest'
  );
  assert.equal(lookupPlan({ type: 'npm', package: 'plain', distTag: 'stable' }).url, 'https://registry.npmjs.org/plain/stable');
  assert.equal(lookupPlan(cursorSource).url, 'https://cursor.com/install');
});

test('only a version string is accepted from a reply', () => {
  assert.equal(parseNpmVersion('{"name":"x","version":"0.174.0"}'), '0.174.0');
  assert.equal(parseNpmVersion('"Not Found"'), null);
  assert.equal(parseNpmVersion('<html>'), null);
  assert.equal(parseNpmVersion('{"version":"latest"}'), null);
  assert.equal(parseNpmVersion('{"version":"1.0.0 | <img src=x>"}'), null);
  assert.equal(parseNpmVersion('{"version":"1.0.0\\n## Injected"}'), null);
  assert.equal(parseNpmVersion(`{"version":"1.${'0'.repeat(80)}"}`), null);
  assert.equal(parseNpmVersion('{"version":1}'), null);
  const script =
    'echo "Installing Cursor CLI 2026.12.02-8b70b6c..."\n' +
    'DOWNLOAD_URL="https://downloads.cursor.com/lab/2026.12.02-8b70b6c/${OS}/${ARCH}/agent-cli-package.tar.gz"\n';
  assert.equal(parseCursorInstallScript(script), '2026.12.02-8b70b6c');
  assert.equal(parseCursorInstallScript('#!/bin/sh\necho moved\n'), null);
  assert.equal(parseCursorInstallScript('https://downloads.cursor.com/lab/${VERSION}/x'), null);
  assert.equal(parseCursorInstallScript('https://downloads.cursor.com/lab/1.0|<b>/x'), null);
});

test('a passing failure is retried and is not "broken"', async () => {
  let calls = 0;
  const flaky = async () => {
    calls += 1;
    if (calls === 1) throw new TypeError('fetch failed');
    return reply(200, '{"version":"1.8.0"}');
  };
  assert.deepEqual(await lookupLatest(npm('x'), { fetchImpl: flaky, ...quick }), found('1.8.0'));
  assert.equal(calls, 2);

  const down = async () => {
    throw new TypeError('fetch failed');
  };
  assert.deepEqual(await lookupLatest(npm('x'), { fetchImpl: down, ...quick }), transient('TypeError'));
  const timeout = async () => {
    throw new DOMException('The operation was aborted due to timeout', 'TimeoutError');
  };
  assert.deepEqual(await lookupLatest(npm('x'), { fetchImpl: timeout, ...quick }), transient('TimeoutError'));

  calls = 0;
  const unavailable = async () => {
    calls += 1;
    return reply(503, 'try later');
  };
  assert.deepEqual(await lookupLatest(npm('x'), { fetchImpl: unavailable, ...quick }), transient('HTTP 503'));
  assert.equal(calls, 2, 'a 503 is retried');
  assert.equal((await lookupLatest(npm('x'), { fetchImpl: async () => reply(429, ''), ...quick })).broken, false);
});

test('a source that has changed for good is "broken"', async () => {
  for (const status of [404, 410]) {
    let calls = 0;
    const gone = async () => {
      calls += 1;
      return reply(status, '"Not Found"');
    };
    assert.deepEqual(await lookupLatest(npm('x'), { fetchImpl: gone, ...quick }), broken(`HTTP ${status}`));
    assert.equal(calls, 1, 'not retried');
  }
  const odd = async () => reply(200, '<html>maintenance</html>');
  assert.deepEqual(await lookupLatest(npm('x'), { fetchImpl: odd, ...quick }), broken('no version in the reply'));
  // The Cursor installer changed shape: still HTTP 200, but no download URL.
  const reshaped = async () => reply(200, '#!/bin/sh\nexec cursor-bootstrap "$@"\n');
  assert.deepEqual(await lookupLatest(cursorSource, { fetchImpl: reshaped, ...quick }), broken('no version in the reply'));
});

const entries = [
  entryFromManifest('claude-code', manifest('claude-code', '2.1.329', npm('@anthropic-ai/claude-code'))),
  entryFromManifest('codex', manifest('codex', '0.174.0', npm('@openai/codex'))),
  entryFromManifest('cursor', manifest('cursor', null, cursorSource)),
  entryFromManifest('pi', manifest('pi', null, npm('@earendil-works/pi-coding-agent'))),
  entryFromManifest(
    'opencode',
    manifest('opencode', '2.0.15', npm('@opencode/cli'), { expectedStatus: null, statusReplay: 'blocked: waits for M8' })
  )
];

test('the summary table lists every harness and how far behind it is', () => {
  const rows = buildRows(entries, [
    found('2.1.336'),
    found('0.174.0'),
    broken('no version in the reply'),
    found('1.8.0'),
    transient('HTTP 503')
  ]);
  const summary = renderSummary(rows, '2026-12-04', []);
  assert.equal(
    summary,
    [
      '## Harness versions (2026-12-04)',
      '',
      '| Harness | Last verified (corpus) | Latest released | Status | Corpus test | Source of latest |',
      '|---|---|---|---|---|---|',
      '| Claude Code | 2.1.329 | 2.1.336 | behind: patch +7 | status replay | npm `@anthropic-ai/claude-code` (latest) |',
      '| Codex | 0.174.0 | 0.174.0 | same | status replay | npm `@openai/codex` (latest) |',
      '| Cursor | not recorded | source changed (no version in the reply) | unknown (lookup failed) | status replay | install script https://cursor.com/install |',
      '| Pi | not recorded | 1.8.0 | cannot compare (version not recorded) | status replay | npm `@earendil-works/pi-coding-agent` (latest) |',
      '| OpenCode | 2.0.15 | unknown (HTTP 503, will retry tomorrow) | unknown (lookup failed) | rows only (blocked: waits for M8) | npm `@opencode/cli` (latest) |',
      '',
      'Behind: Claude Code (2.1.329 → 2.1.336).',
      '⚠️ Lookup failed, not compared today: OpenCode (HTTP 503).',
      '❌ Version source no longer works: Cursor (no version in the reply). Fix `latestVersionSource` in the manifest or the parser in `scripts/harness-drift.mjs`. This fails the workflow.',
      '',
      '"Last verified" is the harness version that wrote the record in `src-tauri/core/tests/corpus`. A harness that is behind does not fail this workflow; refresh its corpus record to catch up.',
      ''
    ].join('\n')
  );
  assert.deepEqual(annotations(rows), [
    '::error::Cursor: the version source no longer works (no version in the reply): https://cursor.com/install',
    '::warning::OpenCode: the version lookup failed (HTTP 503); not compared today'
  ]);
  assert.equal(exitCode(rows), 1);
});

test('behind and passing failures stay green; a changed source is red', () => {
  const behind = buildRows(entries, [found('9.0.0'), ...entries.slice(1).map(() => found('9.0.0'))]);
  assert.equal(behind[0].state, 'behind');
  assert.equal(exitCode(behind), 0);
  assert.deepEqual(annotations(behind), []);

  const allDown = buildRows(
    entries,
    entries.map(() => transient('ENOTFOUND'))
  );
  assert.equal(exitCode(allDown), 0);
  assert.equal(annotations(allDown).length, 5);
  assert.ok(annotations(allDown).every((line) => line.startsWith('::warning::')));
  assert.match(
    renderSummary(allDown, '2026-12-04', []),
    /No harness is known to be behind\.\n⚠️ Lookup failed, not compared today: Claude Code \(ENOTFOUND\), /
  );

  const oneGone = buildRows(entries, [broken('HTTP 404'), ...entries.slice(1).map(() => found('9.0.0'))]);
  assert.equal(exitCode(oneGone), 1);
  // `%` is escaped as `%25` in a workflow command; GitHub shows it as `%`.
  assert.deepEqual(annotations(oneGone), [
    '::error::Claude Code: the version source no longer works (HTTP 404): https://registry.npmjs.org/@anthropic-ai%252fclaude-code/latest'
  ]);
});

test('a harness with no corpus record is named as not checked, not looked up', () => {
  const rows = buildRows(entries.slice(0, 1), [found('2.1.329')]);
  const summary = renderSummary(rows, '2026-12-04', ['Sixth Harness', 'A|B']);
  assert.match(
    summary,
    /\nNo harness is known to be behind\.\nNot checked \(no real record in the corpus yet\): Sixth Harness, A\\\|B\.\n/
  );
  assert.doesNotMatch(renderSummary(rows, '2026-12-04', []), /Not checked/);
  // The default is the registry's list: every entry with `corpusDir: null`.
  assert.equal(renderSummary(rows, '2026-12-04'), renderSummary(rows, '2026-12-04', WITHOUT_CORPUS));
});

test('main prints the table and the annotations, and returns the exit code', async () => {
  const run = async (fetchImpl) => {
    let out = '';
    const code = await main({ env: {}, write: (text) => (out += text), fetchImpl, lookupOptions: quick });
    return { code, out };
  };
  const down = await run(async () => reply(503, ''));
  assert.equal(down.code, 0);
  assert.equal(down.out.match(/^::warning::/gm).length, 5);
  const reshaped = await run(async (url) =>
    url.includes('cursor.com') ? reply(200, 'new installer') : reply(200, '{"version":"99.0.0"}')
  );
  assert.equal(reshaped.code, 1);
  assert.match(reshaped.out, /^::error::Cursor: the version source no longer works/m);
  assert.match(reshaped.out, /\| Claude Code \| [\d.]+ \| 99\.0\.0 \| behind: major \+/);
});

test('nothing written to the summary can add markup', () => {
  assert.equal(cell('a|b\n<img src=x> & `c`'), 'a\\|b &lt;img src=x&gt; &amp; `c`');
  const rows = buildRows(entries.slice(0, 1), [transient('x|y\n## <b>')]);
  const summary = renderSummary(rows, '2026-12-04');
  assert.doesNotMatch(summary, /<b>|\n## <|x\|y/);
  assert.equal(annotations(rows)[0].includes('\n'), false);
});

// ── The corpus replay log ───────────────────────────────────────────

const replayEntries = [
  { label: 'Claude Code', replayTests: [`${T}claude_a`, `${T}claude_b`] },
  { label: 'Codex', replayTests: [`${T}codex_a`] }
];
const log = (lines, result) =>
  ['running 3 tests', ...lines.map(([name, state]) => `test ${T}${name} ... ${state}`), '', `test result: ${result}`].join('\n');

test('every test named in a manifest must have passed', () => {
  const clean = checkReplayLog(
    replayEntries,
    log(
      [
        ['claude_a', 'ok'],
        ['codex_a', 'ok'],
        ['claude_b', 'ok'],
        ['unrelated', 'ok']
      ],
      'ok. 4 passed'
    )
  );
  assert.deepEqual(clean.map((check) => check.result), ['passed', 'passed', 'passed']);
  assert.equal(replayExitCode(clean), 0);
  assert.match(renderReplaySummary(clean), /^## Corpus replay\n\nAll 3 tests named in the manifests passed\./);
  // The tests passed but cargo failed for another reason.
  assert.equal(replayExitCode(clean, 101), 1);
});

test('a failed, ignored, renamed or missing test fails the check and is named', () => {
  const checks = checkReplayLog(
    replayEntries,
    log(
      [
        ['claude_a', 'FAILED'],
        ['claude_b_renamed', 'ok'],
        ['codex_a', 'ignored']
      ],
      'FAILED. 1 passed; 1 failed'
    )
  );
  assert.deepEqual(checks.map((check) => check.result), ['failed', 'missing', 'ignored']);
  assert.equal(replayExitCode(checks, 101), 1);
  assert.equal(replayExitCode(checks, 0), 1);
  const summary = renderReplaySummary(checks, 101);
  assert.match(summary, /❌ 3 of 3 tests named in the manifests did not pass\./);
  assert.match(summary, /`cargo test` exited with 101\./);
  assert.match(summary, /\| Claude Code \| `session::corpus_replay::claude_a` \| ❌ failed \|/);
  assert.match(summary, /\| Claude Code \| `session::corpus_replay::claude_b` \| ❌ missing \|/);
  assert.match(summary, /\| Codex \| `session::corpus_replay::codex_a` \| ❌ ignored \|/);
});

test('a build that never ran a test reports every test as missing', () => {
  const checks = checkReplayLog(replayEntries, 'error[E0425]: cannot find value\nerror: could not compile');
  assert.ok(checks.every((check) => check.result === 'missing'));
  assert.equal(replayExitCode(checks, 101), 1);
  assert.equal(replayExitCode([], 0), 1, 'no named test at all is not a pass');
  // A name that only starts like a named test does not count.
  const prefix = checkReplayLog(replayEntries, `test ${T}codex_a_more ... ok\n`);
  assert.equal(prefix[2].result, 'missing');
});

test('the command line has two forms', () => {
  assert.deepEqual(parseArgs([]), { mode: 'versions' });
  assert.deepEqual(parseArgs(['--check-replay-log', 'x.log']), { mode: 'replay-log', logPath: 'x.log', cargoExit: 0 });
  assert.deepEqual(parseArgs(['--check-replay-log', 'x.log', '--cargo-exit', '101']), {
    mode: 'replay-log',
    logPath: 'x.log',
    cargoExit: 101
  });
  assert.throws(() => parseArgs(['--help']), /usage/);
  assert.throws(() => parseArgs(['--check-replay-log']), /usage/);
  assert.throws(() => parseArgs(['--check-replay-log', 'x', '--cargo-exit', 'abc']), /usage/);
});
