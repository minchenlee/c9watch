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
const timeUtils = await load('./time-utils', '../src/lib/time-utils.ts');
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
  // An open wait without events shows nothing, parseable or not.
  assert.equal(utils.hasActivity({ events: [], summary: { waitingSince: '2026-01-01T00:05:00.000Z' } }), false);
  assert.equal(utils.hasActivity({ events: [], summary: { waitingSince: 'not a time' } }), false);
  assert.equal(utils.hasActivity(sample), true);
  assert.equal(utils.activitySummaryLabel(null), 'No activity');
  assert.equal(
    utils.activitySummaryLabel({ turns: 0, filesChanged: [], fileEdits: 0, commands: 0, subagents: 0, waits: 0, waitMs: 0, activeMs: 0 }),
    'No activity'
  );
});

test('the header counts the listed events, not the turn headings', () => {
  const rows = utils.timelineRows(sample.events);
  assert.equal(utils.countEventRows(rows), 11);
  assert.equal(utils.countEventRows([]), 0);
});

test('a long list is cut to its latest events', () => {
  // 3 turns of 150 events each: 3 headings + 450 events.
  const events = [];
  for (let turn = 0; turn < 3; turn++) {
    events.push({ seq: events.length, timestamp: '2026-01-01T00:00:00.000Z', kind: 'prompt' });
    for (let i = 0; i < 150; i++) events.push({ seq: events.length, timestamp: '2026-01-01T00:00:00.000Z', kind: 'command', tool: 'Bash', command: `c${turn}-${i}` });
  }
  const rows = utils.timelineRows(events);
  const page = utils.latestRows(rows, 200);
  assert.equal(page.hidden, 250, 'earlier events, headings not counted');
  assert.equal(utils.countEventRows(page.rows), 200);
  assert.equal(page.rows[0].event.command, 'c1-100');
  assert.equal(page.rows.at(-1).event.command, 'c2-149');
  // A heading stays when its whole turn is shown.
  const whole = utils.latestRows(rows, 150);
  assert.equal(whole.hidden, 300);
  assert.deepEqual([whole.rows[0].type, whole.rows[0].number], ['turn', 3]);
  assert.deepEqual(utils.latestRows(rows, 1000), { hidden: 0, rows });
  assert.equal(utils.latestRows(rows, 0).hidden, 450);
  assert.equal(utils.latestRows(rows, NaN).hidden, 450);
  assert.equal(utils.earlierEventsLabel(250), '250 earlier events');
  assert.equal(utils.earlierEventsLabel(1), '1 earlier event');
});

test('summary line: files, commands, subagents, waited, cost', () => {
  assert.equal(
    utils.activitySummaryLabel(sample.summary),
    '2 files changed · 2 commands · 1 subagent · waited 1m 30s · $0.03'
  );
  const one = { ...clone(sample.summary), filesChanged: ['a'], commands: 1, subagents: 0, waitMs: 0 };
  assert.equal(utils.activitySummaryLabel(one), '1 file changed · 1 command · $0.03');
});

test('summary uses the app\'s unpriced wording when the model has no price', () => {
  const summary = clone(sample.summary);
  summary.cost = { ...summary.cost, cost: null, costAvailable: false, model: 'gpt-6.2-sol', totalTokens: 1202314 };
  // The same words as ConversationMetadata's title for an unpriced cost.
  const metadata = readFileSync(new URL('../src/lib/components/ConversationMetadata.svelte', import.meta.url), 'utf8');
  assert.ok(metadata.includes(`'${utils.COST_UNAVAILABLE_LABEL}'`));
  assert.equal(
    utils.activitySummaryLabel(summary),
    '2 files changed · 2 commands · 1 subagent · waited 1m 30s · USD pricing unavailable'
  );
  assert.equal(utils.activityCostLabel(summary.cost), 'USD pricing unavailable');
  // A flag that disagrees with the amount is still "unavailable", never $0.00.
  assert.equal(utils.activityCostLabel({ ...summary.cost, costAvailable: true }), 'USD pricing unavailable');
  // No token usage in the records: the cost is left out, not called unavailable.
  delete summary.cost;
  assert.equal(utils.activitySummaryLabel(summary), '2 files changed · 2 commands · 1 subagent · waited 1m 30s');
  assert.equal(utils.activityCostLabel(undefined), null);
});

test('the summary has no open-wait line', () => {
  assert.equal('openWaitLabel' in utils, false);
  assert.equal(utils.activitySummaryLabel(sample.summary).includes('Waiting'), false);
});

test('durations round to whole units before they are split', () => {
  const cases = [
    [450, '450ms'], [450.4, '450ms'], [999.4, '999ms'], [999.6, '1.0s'], [1_000, '1.0s'],
    [12_000, '12.0s'], [59_949, '59.9s'], [59_950, '1m 0s'], [59_999, '1m 0s'], [60_000, '1m 0s'],
    [119_000, '1m 59s'], [119_500, '2m 0s'], [3_599_499, '59m 59s'], [3_599_500, '1h 0m'],
    [3_599_999, '1h 0m'], [3_600_000, '1h 0m'], [3_929_000, '1h 5m'], [3_959_000, '1h 6m'],
    [7_199_999, '2h 0m']
  ];
  for (const [ms, text] of cases) assert.equal(utils.formatActivityDuration(ms), text, String(ms));
  for (const bad of [undefined, null, NaN, Infinity, -1, 'x']) assert.equal(utils.formatActivityDuration(bad), '');
  // The shared helper has the same rule.
  assert.equal(timeUtils.formatDurationMs(59_999), '1m 0s');
  assert.equal(timeUtils.formatDurationMs(3_599_999), '60m 0s');
  assert.equal(timeUtils.formatDurationMs(119_000), '1m 59s');
  assert.equal(timeUtils.formatDurationMs(null), '');
});

test('clock times are the conversation\'s message times', () => {
  const at = '2026-01-01T09:07:59.000Z';
  assert.equal(utils.formatActivityClock(at), timeUtils.formatMessageTime(at));
  assert.match(utils.formatActivityClock(at), /^09:07\sAM$/u);
  assert.match(utils.formatActivityClock('2026-01-01T21:30:00.000Z'), /^09:30\sPM$/u);
  for (const bad of ['', undefined, null, 'garbage', 12]) assert.equal(utils.formatActivityClock(bad), '');
  const bubble = readFileSync(new URL('../src/lib/components/MessageBubble.svelte', import.meta.url), 'utf8');
  assert.ok(bubble.includes('formatMessageTime(message.timestamp)'));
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

  // Unknown ops, own-property checked: prototype names are unknown ops too.
  for (const op of ['__proto__', 'constructor', 'toString', 'hasOwnProperty', 7, undefined]) {
    const r = row({ kind: 'fileEdit', tool: 'x', op, path: 'a' });
    assert.deepEqual([r.glyph, r.label], ['~', 'Changed'], String(op));
  }

  // A cut command is marked. A command whose text is unknown (left out, empty
  // or blank) says so; the tool's name is a trailing fact, never the command.
  assert.equal(row({ kind: 'command', tool: 'Bash', command: 'echo', truncated: true }).detail, 'echo…');
  for (const command of [undefined, '', '   ']) {
    const r = row({ kind: 'command', tool: 'exec_command', durationMs: 2_000, ...(command === undefined ? {} : { command }) });
    assert.deepEqual(
      { label: r.label, detail: r.detail, detailMuted: r.detailMuted, meta: r.meta, title: r.title },
      { label: 'Ran a command', detail: '(command text not recorded)', detailMuted: true, meta: ['exec_command', '2.0s'], title: '' },
      JSON.stringify(command)
    );
  }
  assert.deepEqual(row({ kind: 'command' }).meta, []);
  // A Codex execution record without text: its generic tool name is not shown.
  const execution = row({ kind: 'command', tool: 'CommandExecution', recordedAs: 'execution', durationMs: 1_500, status: 'ok' });
  assert.deepEqual([execution.label, execution.detail, execution.meta], ['Ran a command', '(command text not recorded)', ['1.5s']]);
  // With text it reads like any command; `recordedAs` adds no wording.
  const withText = row({ kind: 'command', tool: 'CommandExecution', recordedAs: 'execution', command: 'cargo test' });
  assert.deepEqual([withText.label, withText.detail, withText.meta], ['Ran', 'cargo test', []]);
  const callSite = row({ kind: 'command', tool: 'exec_command', recordedAs: 'scriptCallSite', command: 'ls' });
  assert.deepEqual([callSite.label, callSite.detail, callSite.meta], ['Ran', 'ls', []]);
  assert.equal(row({ kind: 'command', tool: 'Bash', command: 'ls' }).detailMuted, false);

  assert.equal(row({ kind: 'subagent', agentType: 'Explore' }).detail, 'Explore');
  assert.deepEqual(row({ kind: 'subagent', agentType: 'Explore' }).meta, []);
  assert.deepEqual(row({ kind: 'subagent', description: 'Look', status: 'pending' }).meta, ['running']);
  assert.equal(row({ kind: 'subagent' }).detail, '');

  // A turn whose model has no price shows its tokens instead of an amount.
  const unpriced = { cost: null, costAvailable: false, inputTokens: 0, cachedInputTokens: 0, cacheWriteTokens: 0, outputTokens: 0, reasoningOutputTokens: 0, totalTokens: 1202314 };
  assert.deepEqual(row({ kind: 'turnEnd', durationMs: 173739, cost: unpriced }).meta, ['2m 54s', '1.20M tokens']);
  assert.deepEqual(row({ kind: 'turnEnd', cost: { ...unpriced, totalTokens: 0 } }).meta, ['USD pricing unavailable']);
  assert.deepEqual(row({ kind: 'turnEnd' }).meta, []);
  // Without a total, input + output; cache reads and writes are not added.
  assert.deepEqual(
    row({ kind: 'turnEnd', cost: { ...unpriced, totalTokens: 0, inputTokens: 1000, outputTokens: 500, cachedInputTokens: 9000, cacheWriteTokens: 2000 } }).meta,
    ['1.5k tokens']
  );
  assert.equal(utils.activityTokens({ ...unpriced, inputTokens: 'x' }), 1202314);
  assert.equal(sample.summary.cost.cacheWriteTokens, 100, 'the sample has the field');

  // A turn the user stopped reads as interrupted, in neutral words.
  const aborted = row({ kind: 'turnEnd', aborted: true, durationMs: 5_000 });
  assert.deepEqual([aborted.glyph, aborted.label, aborted.tone, aborted.meta], ['×', 'Turn interrupted', 'muted', ['5.0s']]);
  assert.equal(row({ kind: 'turnEnd', aborted: false }).label, 'Turn ended');
});

test('an unknown kind renders generically and never throws', () => {
  const event = { seq: 3, timestamp: '2026-01-01T00:00:00.000Z', kind: 'webFetch', url: 'https://example.com' };
  const row = utils.describeEvent(event, '/p');
  assert.equal(row.label, 'Web fetch');
  assert.equal(row.detail, '');
  assert.equal(row.tone, 'muted');
  assert.equal(utils.kindLabel('mcp_tool-call'), 'Mcp tool call');
  assert.equal(utils.kindLabel('MCPToolCall'), 'MCP tool call');
  assert.equal(utils.kindLabel('mcpToolCall'), 'Mcp tool call');
  assert.equal(utils.kindLabel('webFetch2'), 'Web fetch2');
  assert.equal(utils.kindLabel('__proto__'), 'Proto');
  assert.equal(utils.kindLabel('constructor'), 'Constructor');
  assert.equal(utils.kindLabel('___'), 'Event');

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

function storeHarness({ withDocument = false } = {}) {
  const listeners = new Map();
  const document = withDocument
    ? {
        hidden: false,
        addEventListener(type, fn) { listeners.set(type, [...(listeners.get(type) ?? []), fn]); },
        removeEventListener(type, fn) { listeners.set(type, (listeners.get(type) ?? []).filter((entry) => entry !== fn)); }
      }
    : undefined;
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
    ...(document ? { document } : {}),
    require(name) {
      if (name === 'svelte/store') return stores;
      if (name === '../api') return {
        getSessionActivity: (sessionId, provider) =>
          new Promise((resolve, reject) => requests.push({ sessionId, provider, resolve, reject, at: now }))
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
    sessions, expandedSessionId, requests, timers, exports, document,
    get now() { return now; },
    setHidden(hidden) {
      document.hidden = hidden;
      for (const fn of listeners.get('visibilitychange') ?? []) fn();
    },
    listenerCount: () => (listeners.get('visibilitychange') ?? []).length,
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
  h.exports.setActivityRefresh(true);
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

test('store: a slow read lengthens the pause, counted from the end of the read', async () => {
  const h = storeHarness();
  h.sessions.set([live('a', 'claudeCode', 'm0')]);
  h.expandedSessionId.set('claudeCode:a');
  const stop = h.exports.sessionActivity.subscribe(() => {});
  h.exports.setActivityRefresh(true);
  h.advance(2_000); // the read takes 2 s
  h.requests[0].resolve(timeline('a'));
  await h.settle();
  h.sessions.set([live('a', 'claudeCode', 'm1')]);
  h.advance(19_999); // under 10 × 2 s after the end of the read
  assert.equal(h.requests.length, 1);
  h.advance(1);
  assert.equal(h.requests.length, 2);
  stop();
});

test('store: a read longer than the cap is still followed by the full pause', async () => {
  const h = storeHarness();
  h.sessions.set([live('a', 'claudeCode', 'm0')]);
  h.expandedSessionId.set('claudeCode:a');
  const stop = h.exports.sessionActivity.subscribe(() => {});
  h.exports.setActivityRefresh(true);
  h.sessions.set([live('a', 'claudeCode', 'm1')]); // changes during the read
  h.advance(70_000); // the read takes 70 s
  h.requests[0].resolve(timeline('a'));
  await h.settle();
  const end = h.now;
  assert.equal(h.requests.length, 1, 'no read right after a long one');
  h.advance(h.exports.MAX_REFRESH_MS - 1);
  assert.equal(h.requests.length, 1);
  h.advance(1);
  assert.equal(h.requests.length, 2);
  assert.equal(h.requests[1].at - end, h.exports.MAX_REFRESH_MS);
  stop();
});

test('store: a closed panel reads once and refreshes only when opened', async () => {
  const h = storeHarness();
  h.sessions.set([live('a', 'claudeCode', 'm0')]);
  h.expandedSessionId.set('claudeCode:a');
  let value;
  const stop = h.exports.sessionActivity.subscribe((next) => { value = next; });
  assert.equal(h.requests.length, 1, 'the first read says whether the panel shows');
  h.requests[0].resolve(timeline('a'));
  await h.settle();
  assert.equal(value.sessionKey, 'claudeCode:a');

  h.sessions.set([live('a', 'claudeCode', 'm1')]);
  h.advance(10 * h.exports.MAX_REFRESH_MS);
  assert.equal(h.requests.length, 1, 'no refresh while the list is closed');
  assert.equal(h.timers.length, 0);

  // Opening it reads the change at once (the pause is long over).
  h.exports.setActivityRefresh(true);
  assert.equal(h.requests.length, 2);
  h.requests[1].resolve(timeline('a'));
  await h.settle();

  // Closing it again cancels a pending refresh.
  h.sessions.set([live('a', 'claudeCode', 'm2')]);
  assert.equal(h.timers.length, 1);
  h.exports.setActivityRefresh(false);
  assert.equal(h.timers.length, 0);
  h.advance(h.exports.MAX_REFRESH_MS);
  assert.equal(h.requests.length, 2);
  stop();
});

test('store: a read that came due while the window was hidden starts when it is shown', async () => {
  const h = storeHarness({ withDocument: true });
  h.sessions.set([live('a', 'claudeCode', 'm0')]);
  h.expandedSessionId.set('claudeCode:a');
  const stop = h.exports.sessionActivity.subscribe(() => {});
  h.exports.setActivityRefresh(true);
  assert.equal(h.listenerCount(), 1);
  h.requests[0].resolve(timeline('a'));
  await h.settle();

  h.sessions.set([live('a', 'claudeCode', 'm1')]); // refresh pending (throttled)
  assert.equal(h.timers.length, 1);
  h.setHidden(true);
  h.advance(h.exports.MIN_REFRESH_MS); // comes due while hidden
  assert.equal(h.requests.length, 1, 'a hidden window reads nothing');
  h.advance(10 * h.exports.MAX_REFRESH_MS);
  assert.equal(h.requests.length, 1);

  h.setHidden(false); // shown again, the session unchanged meanwhile
  assert.equal(h.requests.length, 2, 'the pending read starts');
  h.requests[1].resolve(timeline('a'));
  await h.settle();
  h.setHidden(true);
  h.setHidden(false);
  assert.equal(h.requests.length, 2, 'nothing new to read');

  // The first read of a card opened while hidden waits as well.
  h.sessions.set([live('a', 'claudeCode', 'm1'), live('b', 'claudeCode')]);
  h.setHidden(true);
  h.expandedSessionId.set('claudeCode:b');
  assert.equal(h.requests.length, 2);
  h.setHidden(false);
  assert.equal(h.requests.length, 3);
  assert.equal(h.requests[2].sessionId, 'b');

  stop();
  assert.equal(h.listenerCount(), 0, 'the listener goes with the last subscriber');
});

test('store: switching cards during a read waits for it, then reads only the newest card', async () => {
  const h = storeHarness();
  h.sessions.set(['a', 'b', 'c', 'd', 'e'].map((id) => live(id, 'claudeCode')));
  let value;
  const stop = h.exports.sessionActivity.subscribe((next) => { value = next; });
  for (const id of ['a', 'b', 'c', 'd', 'e']) h.expandedSessionId.set(`claudeCode:${id}`);
  assert.equal(h.requests.length, 1, 'one read at a time, across cards');
  assert.equal(h.requests[0].sessionId, 'a');

  h.requests[0].resolve(timeline('a'));
  await h.settle();
  assert.equal(value, null, "the old card's answer is dropped");
  assert.equal(h.requests.length, 2);
  assert.equal(h.requests[1].sessionId, 'e', 'only the card open now is read');
  h.requests[1].resolve(timeline('e'));
  await h.settle();
  assert.equal(value.sessionKey, 'claudeCode:e');
  assert.equal(h.requests.length, 2);

  // Closing the card while a read runs: nothing starts when it settles.
  h.expandedSessionId.set('claudeCode:a');
  assert.equal(h.requests.length, 3);
  h.expandedSessionId.set(null);
  h.requests[2].reject(new Error('gone'));
  await h.settle();
  assert.equal(h.requests.length, 3);
  stop();
});

test('store: stale and failed reads', async () => {
  const h = storeHarness();
  h.sessions.set([live('a', 'claudeCode'), live('b', 'claudeCode')]);
  h.expandedSessionId.set('claudeCode:a');
  let value;
  const stop = h.exports.sessionActivity.subscribe((next) => { value = next; });

  h.exports.setActivityRefresh(true);

  // The card changes while the first read is out: its answer is dropped, and
  // the new card is read after it.
  h.expandedSessionId.set('claudeCode:b');
  assert.equal(h.requests.length, 1);
  h.requests[0].resolve(timeline('a'));
  await h.settle();
  assert.equal(value, null);
  assert.equal(h.requests.length, 2);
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

test('demo mode: only demo-5 has a timeline, and it tells that session\'s TypeScript story', async () => {
  await load('$lib/types', '../src/lib/types.ts');
  await load('../../types', '../src/lib/types.ts');
  await load('../../status-utils', '../src/lib/status-utils.ts');
  const demo = await load('./demo-data', '../src/lib/data/demo/data.ts');
  const source = readFileSync(new URL('../src/lib/data/demo/data.ts', import.meta.url), 'utf8');
  assert.equal(source.includes('activity-timeline.sample.json'), false, 'built in the demo module, not re-keyed from the sample');

  for (const id of ['demo-1', 'demo-2', 'demo-3', 'demo-4', 'demo-6', 'nope']) assert.equal(demo.getDemoSessionActivity(id), null, id);
  assert.equal(demo.getDemoSessionActivity('demo-5', 'codex'), null);

  const activity = demo.getDemoSessionActivity('demo-5');
  const session = demo.getDemoSessions().find((candidate) => candidate.id === 'demo-5');
  assert.equal(activity.sessionKey, 'claudeCode:demo-5');
  assert.equal(activity.projectPath, session.projectPath);
  const edits = activity.events.filter((event) => event.kind === 'fileEdit');
  assert.ok(edits.every((event) => event.path.startsWith(`${session.projectPath}/`) && event.path.endsWith('.ts')));
  assert.ok(edits.some((event) => event.path.endsWith('/src/commands/init.ts')), 'the file the conversation names');
  const commands = activity.events.filter((event) => event.kind === 'command').map((event) => event.command);
  assert.ok(commands.every((command) => /^(npm|npx) /.test(command)), commands.join(', '));
  assert.equal(JSON.stringify(activity).match(/cargo|\.rs\b|sample-project/), null);

  // Totals agree with the events, as the core computes them.
  const ok = edits.filter((event) => event.status !== 'error');
  assert.equal(activity.summary.fileEdits, ok.length);
  assert.deepEqual(activity.summary.filesChanged, [...new Set(ok.map((event) => event.path))].sort());
  assert.equal(activity.summary.commands, commands.length);
  assert.equal(activity.summary.subagents, activity.events.filter((event) => event.kind === 'subagent').length);
  assert.equal(activity.summary.turns, activity.events.filter((event) => event.kind === 'prompt').length);
  assert.deepEqual(activity.events.map((event) => event.seq), activity.events.map((_, index) => index));
  const times = activity.events.map((event) => Date.parse(event.timestamp));
  assert.deepEqual(times, [...times].sort((a, b) => a - b), 'in time order');
  assert.ok(Math.abs(Date.parse(activity.summary.endedAt) - Date.parse(session.modified)) < 1_000, 'ends when the session last changed');
});
