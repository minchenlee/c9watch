// The activity timeline panel: text helpers, the store's fetch policy, and
// the remote transport serving none.
process.env.TZ = 'UTC';

import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import vm from 'node:vm';
import { test } from 'node:test';
import ts from 'typescript';
import * as stores from 'svelte/store';
import { createModuleLoader, dataUrl, moduleUrl } from './typescript-fixture.mjs';

const { load } = createModuleLoader();
await load('./provider', '../src/lib/provider.ts');
await load('./cost-semantics', '../src/lib/cost-semantics.ts');
await load('./cost-utils', '../src/lib/cost-utils.ts');
await load('./time-utils', '../src/lib/time-utils.ts');
const utils = await load('./activity-utils', '../src/lib/activity-utils.ts');

const sample = JSON.parse(
  readFileSync(new URL('../src/lib/data/samples/activity-timeline.sample.json', import.meta.url), 'utf8')
);
const clone = (value) => JSON.parse(JSON.stringify(value));

test('only Claude Code and Codex have an activity timeline', () => {
  assert.equal(utils.supportsActivity('claudeCode'), true);
  assert.equal(utils.supportsActivity('codex'), true);
  for (const provider of ['cursor', 'pi', 'opencode', undefined, null, 'somethingNew']) {
    assert.equal(utils.supportsActivity(provider), false, String(provider));
  }
});

test('the sample covers every known kind', () => {
  const kinds = new Set(sample.events.map((event) => event.kind));
  assert.deepEqual([...kinds].sort(), ['command', 'fileEdit', 'prompt', 'subagent', 'turnEnd', 'wait']);
});

test('events are grouped by turn, in the given order', () => {
  const turns = utils.groupByTurn(sample.events);
  assert.deepEqual(turns.map((turn) => turn.number), [1, 2]);
  assert.deepEqual(turns.map((turn) => turn.startedAt), ['2026-01-01T00:00:01.000Z', '2026-01-01T00:03:00.000Z']);
  assert.deepEqual(turns[0].events.map((event) => event.seq), [1, 2, 3, 4, 5, 6, 7, 8]);
  assert.deepEqual(turns[1].events.map((event) => event.seq), [10, 11, 12]);
  assert.ok(turns.every((turn) => turn.events.every((event) => event.kind !== 'prompt')));
});

test('events before any prompt form turn 0 without a heading', () => {
  const events = [
    { seq: 0, timestamp: '2026-01-01T00:00:00.000Z', kind: 'command', tool: 'Bash' },
    { seq: 1, timestamp: '2026-01-01T00:00:05.000Z', kind: 'prompt' },
    { seq: 2, timestamp: '2026-01-01T00:00:06.000Z', kind: 'turnEnd' }
  ];
  assert.deepEqual(utils.groupByTurn(events).map((turn) => [turn.number, turn.events.length]), [[0, 1], [1, 1]]);
  assert.deepEqual(utils.timelineRows(events).map((row) => row.type), ['event', 'turn', 'event']);
});

test('rows are a heading per turn followed by its events, with unique keys', () => {
  const rows = utils.timelineRows(sample.events);
  assert.equal(rows.length, 13);
  assert.deepEqual(rows.filter((row) => row.type === 'turn').map((row) => row.number), [1, 2]);
  assert.equal(rows[0].type, 'turn');
  assert.equal(new Set(rows.map((row) => row.key)).size, rows.length);
});

test('an empty or missing timeline gives nothing to show', () => {
  for (const events of [[], null, undefined]) {
    assert.deepEqual(utils.groupByTurn(events), []);
    assert.deepEqual(utils.timelineRows(events), []);
  }
  assert.equal(utils.hasActivity(null), false);
  assert.equal(utils.hasActivity(undefined), false);
  assert.equal(utils.hasActivity({ events: [], summary: {} }), false);
  assert.equal(utils.hasActivity({ events: [], summary: { waitingSince: '2026-01-01T00:05:00.000Z' } }), true);
  assert.equal(utils.hasActivity(sample), true);
  assert.equal(utils.activitySummaryLabel(null), 'No activity');
  assert.equal(
    utils.activitySummaryLabel({ turns: 0, filesChanged: [], fileEdits: 0, commands: 0, subagents: 0, waits: 0, waitMs: 0, activeMs: 0 }),
    'No activity'
  );
});

test('a long list is cut to its latest rows', () => {
  const rows = Array.from({ length: 450 }, (_, index) => index);
  const page = utils.latestRows(rows, 200);
  assert.equal(page.hidden, 250);
  assert.equal(page.rows.length, 200);
  assert.equal(page.rows[0], 250);
  assert.equal(page.rows.at(-1), 449);
  assert.deepEqual(utils.latestRows([1, 2], 200), { hidden: 0, rows: [1, 2] });
  assert.deepEqual(utils.latestRows([1, 2], 0), { hidden: 2, rows: [] });
});

test('summary line: files, commands, subagents, waited, cost', () => {
  assert.equal(
    utils.activitySummaryLabel(sample.summary),
    '2 files changed · 2 commands · 1 subagent · waited 1m 30s · $0.03'
  );
  const one = { ...clone(sample.summary), filesChanged: ['a'], commands: 1, subagents: 0, waitMs: 0 };
  assert.equal(utils.activitySummaryLabel(one), '1 file changed · 1 command · $0.03');
});

test('summary says "cost unavailable" when the model has no price', () => {
  const summary = clone(sample.summary);
  summary.cost = { ...summary.cost, cost: null, costAvailable: false, model: 'gpt-6.2-sol', totalTokens: 1202314 };
  assert.equal(
    utils.activitySummaryLabel(summary),
    '2 files changed · 2 commands · 1 subagent · waited 1m 30s · cost unavailable'
  );
  assert.equal(utils.activityCostLabel(summary.cost), 'cost unavailable');
  // A flag that disagrees with the amount is still "unavailable", never $0.00.
  assert.equal(utils.activityCostLabel({ ...summary.cost, costAvailable: true }), 'cost unavailable');
  // No token usage in the records: the cost is left out, not called unavailable.
  delete summary.cost;
  assert.equal(utils.activitySummaryLabel(summary), '2 files changed · 2 commands · 1 subagent · waited 1m 30s');
  assert.equal(utils.activityCostLabel(undefined), null);
});

test('an open wait is named by its start time, never by a duration', () => {
  assert.equal(utils.openWaitLabel(sample.summary), 'Waiting for you since 00:05');
  assert.equal(utils.openWaitLabel({ ...sample.summary, waitingSince: undefined }), null);
  assert.equal(utils.openWaitLabel({ ...sample.summary, waitingSince: 'not a time' }), null);
  assert.equal(utils.openWaitLabel(null), null);
});

test('durations and clock times', () => {
  assert.equal(utils.formatActivityDuration(450), '450ms');
  assert.equal(utils.formatActivityDuration(12_000), '12.0s');
  assert.equal(utils.formatActivityDuration(119_000), '1m 59s');
  assert.equal(utils.formatActivityDuration(3_600_000), '1h 0m');
  assert.equal(utils.formatActivityDuration(3_900_000 + 59_000), '1h 5m');
  for (const bad of [undefined, null, NaN, -1, 'x']) assert.equal(utils.formatActivityDuration(bad), '');
  assert.equal(utils.formatActivityClock('2026-01-01T09:07:59.000Z'), '09:07');
  assert.equal(utils.formatActivityClock(''), '');
  assert.equal(utils.formatActivityClock(undefined), '');
});

test('each kind of the sample has its row text', () => {
  const project = sample.projectPath;
  const bySeq = (seq) => utils.describeEvent(sample.events.find((event) => event.seq === seq), project);
  const fields = ({ label, detail, meta, tone }) => ({ label, detail, meta, tone });

  assert.deepEqual(fields(bySeq(0)), { label: 'Prompt', detail: '', meta: [], tone: 'normal' });
  assert.deepEqual(fields(bySeq(1)), { label: 'Ran', detail: 'cargo test --workspace', meta: [], tone: 'normal' });
  assert.deepEqual(fields(bySeq(2)), { label: 'Wrote', detail: 'src/b.rs', meta: [], tone: 'normal' });
  assert.equal(bySeq(2).title, '/Users/dev/sample-project/src/b.rs');
  assert.deepEqual(fields(bySeq(3)), {
    label: 'Subagent', detail: 'Find the config loader', meta: ['Explore', '45.0s'], tone: 'normal'
  });
  assert.deepEqual(fields(bySeq(4)), { label: 'Edited', detail: 'src/a.rs', meta: [], tone: 'normal' });
  assert.deepEqual(fields(bySeq(6)), { label: 'Edited', detail: 'src/denied.rs', meta: ['failed'], tone: 'error' });
  assert.deepEqual(fields(bySeq(7)), { label: 'Turn ended', detail: '', meta: ['1m 59s'], tone: 'muted' });
  assert.deepEqual(fields(bySeq(8)), { label: 'Waited for you', detail: '', meta: ['1m 0s'], tone: 'muted' });
  assert.deepEqual(fields(bySeq(10)), { label: 'Waited on a question', detail: '', meta: ['30.0s'], tone: 'muted' });
  assert.deepEqual(fields(bySeq(11)), { label: 'Ran', detail: 'npm run check', meta: ['12.0s', 'failed'], tone: 'error' });
  assert.deepEqual(fields(bySeq(12)), { label: 'Turn ended', detail: '', meta: ['2m 0s', '$0.01'], tone: 'muted' });
});

test('row text for the shapes the sample does not hold', () => {
  const at = { seq: 1, timestamp: '2026-01-01T00:00:00.000Z' };
  const row = (event, project) => utils.describeEvent({ ...at, ...event }, project);

  // Codex paths are relative already; a path outside the project stays whole.
  assert.equal(row({ kind: 'fileEdit', tool: 'apply_patch', op: 'add', path: 'src/file-1.md' }, '/Users/dev/project').detail, 'src/file-1.md');
  assert.equal(row({ kind: 'fileEdit', tool: 'Write', op: 'write', path: '/etc/hosts' }, '/Users/dev/project').detail, '/etc/hosts');
  assert.equal(row({ kind: 'fileEdit', tool: 'Write', op: 'write', path: '/Users/dev/project-2/a' }, '/Users/dev/project').detail, '/Users/dev/project-2/a');
  const move = row({ kind: 'fileEdit', tool: 'apply_patch', op: 'move', path: 'b.rs', fromPath: 'a.rs' });
  assert.equal(move.label, 'Moved');
  assert.equal(move.title, 'a.rs → b.rs');
  assert.equal(row({ kind: 'fileEdit', tool: 'x', op: 'somethingNew', path: 'a' }).label, 'Changed');
  assert.deepEqual(row({ kind: 'fileEdit', tool: 'Edit', op: 'edit', path: 'a', status: 'pending' }).meta, ['pending']);

  // A cut command is marked; a command without text (compact output) names its tool.
  assert.equal(row({ kind: 'command', tool: 'Bash', command: 'echo', truncated: true }).detail, 'echo…');
  assert.equal(row({ kind: 'command', tool: 'exec_command' }).detail, 'exec_command');

  assert.equal(row({ kind: 'subagent', agentType: 'Explore' }).detail, 'Explore');
  assert.deepEqual(row({ kind: 'subagent', agentType: 'Explore' }).meta, []);
  assert.deepEqual(row({ kind: 'subagent', description: 'Look', status: 'pending' }).meta, ['running']);
  assert.equal(row({ kind: 'subagent' }).detail, '');

  // A turn whose model has no price shows its tokens instead of an amount.
  const unpriced = { cost: null, costAvailable: false, inputTokens: 0, cachedInputTokens: 0, outputTokens: 0, reasoningOutputTokens: 0, totalTokens: 1202314 };
  assert.deepEqual(row({ kind: 'turnEnd', durationMs: 173739, cost: unpriced }).meta, ['2m 54s', '1.20M tokens']);
  assert.deepEqual(row({ kind: 'turnEnd', cost: { ...unpriced, totalTokens: 0 } }).meta, ['cost unavailable']);
  assert.deepEqual(row({ kind: 'turnEnd' }).meta, []);
});

test('an unknown kind renders generically and never throws', () => {
  const event = { seq: 3, timestamp: '2026-01-01T00:00:00.000Z', kind: 'webFetch', url: 'https://example.com' };
  const row = utils.describeEvent(event, '/p');
  assert.equal(row.label, 'Web fetch');
  assert.equal(row.detail, '');
  assert.equal(row.tone, 'muted');
  assert.equal(utils.kindLabel('mcp_tool-call'), 'Mcp tool call');

  const mixed = [...sample.events.slice(0, 2), event, ...sample.events.slice(2)];
  const rows = utils.timelineRows(mixed);
  assert.equal(rows.length, 14);
  assert.ok(rows.some((entry) => entry.type === 'event' && entry.event.kind === 'webFetch'));

  for (const broken of [null, undefined, {}, { kind: 7 }, { kind: '' }, { kind: 'command', command: 5, durationMs: 'x' }, 'text', 3]) {
    assert.doesNotThrow(() => utils.describeEvent(broken, '/p'));
    assert.doesNotThrow(() => utils.timelineRows([broken]));
  }
  assert.equal(utils.describeEvent({}).label, 'Event');
  assert.deepEqual(utils.timelineRows([null, 'text', 3]), []);
});

// ── Store ───────────────────────────────────────────────────────────

function storeHarness() {
  const sessions = stores.writable([]);
  const expandedSessionId = stores.writable(null);
  const requests = [];
  const timers = [];
  let now = 1_000_000;
  const exports = {};
  const source = readFileSync(new URL('../src/lib/data/stores/activity.ts', import.meta.url), 'utf8');
  const compiled = ts.transpileModule(source, {
    compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022 }
  }).outputText;
  vm.runInNewContext(compiled, {
    exports,
    require(name) {
      if (name === 'svelte/store') return stores;
      if (name === '../api') return {
        getSessionActivity: (sessionId, provider) =>
          new Promise((resolve, reject) => requests.push({ sessionId, provider, resolve, reject }))
      };
      if (name === './sessions') return { sessions, expandedSessionId };
      if (name === '../../provider') return {
        providerOf: (session) => session.provider || 'claudeCode',
        sessionKeyOf: (session) => `${session.provider || 'claudeCode'}:${session.id}`
      };
      if (name === '../../activity-utils') return { supportsActivity: utils.supportsActivity };
      throw new Error(`Unexpected dependency: ${name}`);
    },
    setTimeout(fn, ms) { const timer = { fn, at: now + ms }; timers.push(timer); return timer; },
    clearTimeout(timer) { const index = timers.indexOf(timer); if (index >= 0) timers.splice(index, 1); },
    Date: { now: () => now },
    Math
  });
  return {
    sessions, expandedSessionId, requests, timers, exports,
    advance(ms) {
      now += ms;
      for (const timer of timers.filter((entry) => entry.at <= now)) {
        timers.splice(timers.indexOf(timer), 1);
        timer.fn();
      }
    },
    settle: () => new Promise((resolve) => setImmediate(resolve))
  };
}

const live = (id, provider, modified = 'm0') => ({ id, provider, modified, messageCount: 1, status: 'Working' });
const timeline = (sessionId) => ({ ...sample, sessionId, sessionKey: `claudeCode:${sessionId}` });

test('store: fetches only for an open Claude Code or Codex card with a subscriber', async () => {
  const h = storeHarness();
  h.sessions.set([live('a', 'claudeCode'), live('b', 'cursor'), live('c', 'codex')]);
  h.expandedSessionId.set('claudeCode:a');
  assert.equal(h.requests.length, 0, 'no subscriber, no read');

  let value;
  const stop = h.exports.sessionActivity.subscribe((next) => { value = next; });
  assert.equal(h.requests.length, 1);
  assert.deepEqual([h.requests[0].sessionId, h.requests[0].provider], ['a', 'claudeCode']);
  h.requests[0].resolve(timeline('a'));
  await h.settle();
  assert.equal(value.sessionKey, 'claudeCode:a');
  assert.equal(value.activity.events.length, 13);

  // An unsupported provider is never asked, and the old value is dropped.
  h.expandedSessionId.set('cursor:b');
  assert.equal(value, null);
  assert.equal(h.requests.length, 1);

  h.expandedSessionId.set('codex:c');
  assert.equal(h.requests.length, 2);
  assert.deepEqual([h.requests[1].sessionId, h.requests[1].provider], ['c', 'codex']);

  // Closing the card drops the value; the late answer is ignored.
  h.expandedSessionId.set(null);
  h.requests[1].resolve(timeline('c'));
  await h.settle();
  assert.equal(value, null);
  stop();
});

test('store: refreshes on the session signal, one read at a time, throttled', async () => {
  const h = storeHarness();
  h.sessions.set([live('a', 'claudeCode', 'm0')]);
  h.expandedSessionId.set('claudeCode:a');
  const stop = h.exports.sessionActivity.subscribe(() => {});
  assert.equal(h.requests.length, 1);

  // Poll ticks that change nothing, and changes during a read, start no read.
  for (let i = 0; i < 20; i++) h.sessions.set([live('a', 'claudeCode', 'm0')]);
  h.sessions.set([live('a', 'claudeCode', 'm1')]);
  assert.equal(h.requests.length, 1);

  h.requests[0].resolve(timeline('a'));
  await h.settle();
  assert.equal(h.requests.length, 1, 'the follow-up read waits for the minimum interval');
  assert.equal(h.timers.length, 1);
  h.advance(h.exports.MIN_REFRESH_MS - 1);
  assert.equal(h.requests.length, 1);
  h.advance(1);
  assert.equal(h.requests.length, 2);

  // An unchanged session is not read again, however long it stays open.
  h.requests[1].resolve(timeline('a'));
  await h.settle();
  h.advance(10 * h.exports.MAX_REFRESH_MS);
  for (let i = 0; i < 20; i++) h.sessions.set([live('a', 'claudeCode', 'm1')]);
  assert.equal(h.requests.length, 2);
  assert.equal(h.timers.length, 0);
  stop();
});

test('store: a slow read lengthens the pause before the next one', async () => {
  const h = storeHarness();
  h.sessions.set([live('a', 'claudeCode', 'm0')]);
  h.expandedSessionId.set('claudeCode:a');
  const stop = h.exports.sessionActivity.subscribe(() => {});
  h.advance(2_000); // the read takes 2 s
  h.requests[0].resolve(timeline('a'));
  await h.settle();
  h.sessions.set([live('a', 'claudeCode', 'm1')]);
  h.advance(17_999); // 2 s + 17.999 s after the start: under 10 × 2 s
  assert.equal(h.requests.length, 1);
  h.advance(1);
  assert.equal(h.requests.length, 2);
  stop();
});

test('store: stale and failed reads', async () => {
  const h = storeHarness();
  h.sessions.set([live('a', 'claudeCode'), live('b', 'claudeCode')]);
  h.expandedSessionId.set('claudeCode:a');
  let value;
  const stop = h.exports.sessionActivity.subscribe((next) => { value = next; });

  // The card changes while the first read is out: its answer is dropped.
  h.expandedSessionId.set('claudeCode:b');
  assert.equal(h.requests.length, 2);
  h.requests[0].resolve(timeline('a'));
  await h.settle();
  assert.equal(value, null);
  h.requests[1].resolve(timeline('b'));
  await h.settle();
  assert.equal(value.sessionKey, 'claudeCode:b');

  // A failed refresh keeps the shown timeline.
  h.sessions.set([live('a', 'claudeCode'), live('b', 'claudeCode', 'm1')]);
  h.advance(h.exports.MIN_REFRESH_MS);
  assert.equal(h.requests.length, 3);
  h.requests[2].reject(new Error('unreadable'));
  await h.settle();
  assert.equal(value.sessionKey, 'claudeCode:b');

  // A failed first read shows nothing; a null answer (remote) shows nothing.
  h.expandedSessionId.set('claudeCode:a');
  h.requests[3].reject(new Error('no records'));
  await h.settle();
  assert.equal(value, null);
  h.expandedSessionId.set('claudeCode:b');
  h.requests[4].resolve(null);
  await h.settle();
  assert.equal(value, null);

  // The last subscriber leaving stops everything.
  stop();
  h.sessions.set([live('b', 'claudeCode', 'm9')]);
  h.advance(h.exports.MAX_REFRESH_MS);
  assert.equal(h.requests.length, 5);
});

// ── Transports ──────────────────────────────────────────────────────

test('the remote transport serves no activity and sends nothing', async () => {
  const sent = [];
  globalThis.__activityWsSent = sent;
  const ws = dataUrl('export const wsClient = { request: (...args) => { globalThis.__activityWsSent.push(args); return Promise.resolve(null); } };');
  const { legacyTransport } = await import(moduleUrl('../src/lib/data/ws-legacy.ts', { '../ws': ws }));
  assert.equal(await legacyTransport.request('session.activity', { sessionId: 'a', provider: 'claudeCode' }), null);
  assert.deepEqual(sent, []);
});
