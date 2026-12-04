import assert from 'node:assert/strict';
import { test } from 'node:test';
import { createModuleLoader } from './typescript-fixture.mjs';

const { load } = createModuleLoader();
const { SessionStatus } = await load('$lib/types', '../src/lib/types.ts');
const utils = await load('./status-utils', '../src/lib/status-utils.ts');

test('status bucket per status, unknown dropped', () => {
  const cases = [
    [SessionStatus.NeedsAttention, 'attention'],
    [SessionStatus.WaitingForInput, 'idle'],
    [SessionStatus.Working, 'working'],
    [SessionStatus.Connecting, 'working'],
    ['Bogus', null],
    [undefined, null]
  ];
  for (const [status, bucket] of cases) assert.equal(utils.statusBucket(status), bucket, String(status));
  for (const status of Object.values(SessionStatus)) assert.notEqual(utils.statusBucket(status), null, status);
});

test('bucket order and labels match the monitor grid', () => {
  assert.deepEqual(utils.STATUS_BUCKETS, [
    { id: 'attention', label: 'Needs Attention' },
    { id: 'idle', label: 'Idle' },
    { id: 'working', label: 'Working' }
  ]);
});

test('bucket counts on a mixed list keep the StatusBar shape', () => {
  const s = status => ({ status });
  const sessions = [
    s(SessionStatus.Working), s(SessionStatus.Connecting), s(SessionStatus.Working),
    s(SessionStatus.NeedsAttention), s(SessionStatus.WaitingForInput), s(SessionStatus.WaitingForInput),
    s('Bogus')
  ];
  const counts = utils.countStatusBuckets(sessions);
  assert.deepEqual(counts, { working: 3, permission: 1, input: 2, unknown: 0 });
  assert.deepEqual(Object.keys(counts), ['working', 'permission', 'input', 'unknown']);
  assert.deepEqual(utils.countStatusBuckets([]), { working: 0, permission: 0, input: 0, unknown: 0 });
});

// A parent that shows its subagent's wait (`attentionFrom`) is not a second
// prompt: the subagent's own row is the one in the permission count.
test('an inherited wait is counted once, on the row that owns it', () => {
  const parent = { status: SessionStatus.NeedsAttention, attentionFrom: 'subagent' };
  const child = { status: SessionStatus.NeedsAttention };
  assert.deepEqual(utils.countStatusBuckets([parent, child]), { working: 1, permission: 1, input: 0, unknown: 0 });
  assert.deepEqual(utils.countStatusBuckets([{ status: SessionStatus.NeedsAttention, attentionFrom: null }]),
    { working: 0, permission: 1, input: 0, unknown: 0 });
});

// Roadmap M2: an uncertain session is in its own Unknown group, never Working.
test('an uncertain session is counted and grouped as unknown, not working', () => {
  const uncertain = { status: SessionStatus.Connecting, statusCertainty: 'uncertain' };
  assert.equal(utils.sessionBucket(uncertain), 'unknown');
  assert.equal(utils.sessionBucket({ status: SessionStatus.Connecting }), 'working');
  assert.deepEqual(
    utils.countStatusBuckets([uncertain, { status: SessionStatus.Working }]),
    { working: 1, permission: 0, input: 0, unknown: 1 }
  );
  assert.equal(utils.monitorBuckets(false), utils.STATUS_BUCKETS);
  assert.deepEqual(utils.monitorBuckets(true).map((b) => b.label), ['Needs Attention', 'Idle', 'Working', 'Unknown']);
});
