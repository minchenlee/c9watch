// Harness health words (roadmap M2): the Monitor hint, Settings › About and
// the uncertain status.
import assert from 'node:assert/strict';
import { test } from 'node:test';
import { moduleUrl } from './typescript-fixture.mjs';

const utils = await import(moduleUrl('../src/lib/harness-utils.ts'));

const health = (provider, label, state, extra = {}) => ({
  provider, label, support: 'supported', state, installedVersion: null, installedVersionSource: null,
  verifiedVersion: '1.2.3', verifiedLine: 'minor', dataRoot: '~', dataRootState: 'readable',
  filesScanned: 0, recordsScanned: 0, unknownRecordTypes: {}, unreadableRecords: 0, uncertainSessions: 0,
  reasons: [], ...extra
});
const report = (...providers) => ({ schema: 1, providers });

test('no hint when every harness is verified or not installed', () => {
  assert.equal(utils.harnessNotice(null, []), null);
  assert.equal(utils.harnessNotice(report(health('claudeCode', 'Claude Code', 'verified'), health('pi', 'Pi', 'notInstalled')), []), null);
});

test('one line names each unverified harness with its installed version', () => {
  const text = utils.harnessNotice(report(
    health('codex', 'Codex', 'unverified', { installedVersion: '0.172.0' }),
    health('cursor', 'Cursor', 'unverified', { verifiedVersion: '' })
  ), []);
  assert.equal(text, 'c9watch is not verified with Codex 0.172.0, Cursor: a status may be wrong. See Settings › About & updates.');
  assert.ok(!text.includes('\n'));
});

test('an unreadable source shows its reason, the live one first and once', () => {
  const doctor = report(
    health('opencode', 'OpenCode', 'unreadable', { reasons: [{ code: 'openCode2WithoutServer', message: 'OpenCode 2 data.' }] }),
    health('codex', 'Codex', 'unverified', { installedVersion: '0.172.0' })
  );
  assert.equal(
    utils.harnessNotice(doctor, [{ provider: 'codex', reason: 'Codex could not be read.' }]),
    'Codex could not be read. OpenCode 2 data. See Settings › About & updates.'
  );
});

test('verified range follows the verified line', () => {
  assert.equal(utils.verifiedRange({ verifiedVersion: '0.171.0', verifiedLine: 'minor' }), '0.171.x');
  assert.equal(utils.verifiedRange({ verifiedVersion: '2.1.329', verifiedLine: 'major' }), '2.x');
  assert.equal(utils.verifiedRange({ verifiedVersion: '1.3.0', verifiedLine: 'exact' }), '1.3.0');
  assert.equal(utils.verifiedRange({ verifiedVersion: '', verifiedLine: 'exact' }), '');
});

test('state labels', () => {
  assert.deepEqual(
    ['verified', 'unverified', 'unreadable', 'notInstalled'].map(utils.harnessStateLabel),
    ['Verified', 'Not verified', 'Cannot read', 'Not installed']
  );
});

test('an uncertain status says why', () => {
  assert.equal(utils.isStatusUncertain({ statusCertainty: 'uncertain' }), true);
  assert.equal(utils.isStatusUncertain({}), false);
  assert.equal(
    utils.uncertainStatusTitle({ statusCertaintyReason: 'the stop reason "x"' }),
    'Status not understood: the stop reason "x"'
  );
});
