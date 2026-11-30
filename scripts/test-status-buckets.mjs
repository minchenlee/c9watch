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
  assert.deepEqual(counts, { working: 3, permission: 1, input: 2 });
  assert.deepEqual(Object.keys(counts), ['working', 'permission', 'input']);
  assert.deepEqual(utils.countStatusBuckets([]), { working: 0, permission: 0, input: 0 });
});
