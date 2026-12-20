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

test('an empty or missing timeline gives nothing to show', () => {
  assert.equal(utils.hasActivity(null), false);
  assert.equal(utils.hasActivity(undefined), false);
  assert.equal(utils.hasActivity({ events: [], summary: {} }), false);
  // An open wait without events shows nothing, parseable or not.
  assert.equal(utils.hasActivity({ events: [], summary: { waitingSince: '2026-01-01T00:05:00.000Z' } }), false);
  assert.equal(utils.hasActivity({ events: 'x', summary: {} }), false);
  assert.equal(utils.hasActivity(sample), true);
  assert.equal(utils.activitySummaryLabel(null), 'No activity');
  assert.equal(
    utils.activitySummaryLabel({ turns: 0, filesChanged: [], fileEdits: 0, commands: 0, subagents: 0, waits: 0, waitMs: 0, activeMs: 0 }),
    'No activity'
  );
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

test('"Waiting since" names the start of the open wait, with the date when it is not today', () => {
  // The sample waits from 2026-01-01T00:05Z (TZ is UTC here).
  const sameDay = Date.parse('2026-01-01T23:59:00Z');
  assert.equal(utils.waitingSinceLabel(sample.summary, sameDay), `Waiting since ${utils.formatActivityClock(sample.summary.waitingSince)}`);
  assert.match(utils.waitingSinceLabel(sample.summary, sameDay), /^Waiting since 12:05\sAM$/u);
  // Another day: the date as the History list writes older days, then the time.
  const date = new Date(sample.summary.waitingSince).toLocaleDateString('en-US');
  for (const now of [Date.parse('2026-01-02T00:00:00Z'), Date.parse('2025-01-01T12:00:00Z'), Date.parse('2026-03-10T12:00:00Z')]) {
    const label = utils.waitingSinceLabel(sample.summary, now);
    assert.equal(label, `Waiting since ${date} ${utils.formatActivityClock(sample.summary.waitingSince)}`);
    assert.match(label, /^Waiting since 1\/1\/2026 12:05\sAM$/u);
  }
  // Always en-US, whatever the machine's locale.
  const toLocaleDateString = Date.prototype.toLocaleDateString;
  Date.prototype.toLocaleDateString = function (locale, options) {
    return toLocaleDateString.call(this, locale ?? 'de-DE', options);
  };
  try {
    assert.match(utils.waitingSinceLabel(sample.summary, Date.parse('2026-03-10T12:00:00Z')), /^Waiting since 1\/1\/2026 12:05\sAM$/u);
  } finally {
    Date.prototype.toLocaleDateString = toLocaleDateString;
  }
  // Without `now`, today's clock decides.
  assert.match(utils.waitingSinceLabel(sample.summary), /^Waiting since 1\/1\/2026 12:05\sAM$/u);
  const justNow = new Date().toISOString();
  assert.equal(utils.waitingSinceLabel({ ...sample.summary, waitingSince: justNow }), `Waiting since ${utils.formatActivityClock(justNow)}`);
  // Only when the field is present (and parses); never a duration.
  for (const waitingSince of [undefined, '', 'not a time', 5]) {
    assert.equal(utils.waitingSinceLabel({ ...sample.summary, waitingSince }, sameDay), null, String(waitingSince));
  }
  assert.equal(utils.waitingSinceLabel(null), null);
  assert.equal(utils.activitySummaryLabel(sample.summary).includes('Waiting'), false, 'a line of its own');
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

// ── Tool rows of the conversation ───────────────────────────────────

// A tool use row as the core gives it: the text, and the call read from it
// (`session::tool_calls`; Codex writes `unknown` when there is no id).
const toolUse = (tool, id, input = '{}') => ({
  messageType: 'ToolUse',
  content: `[${tool}] ${id} - ${input}`,
  timestamp: '2026-01-01T00:00:00.000Z',
  toolCall: { name: tool, ...(id && id !== 'unknown' ? { callId: id } : {}), input: null, kind: 'other', pairKey: '0', answered: false }
});

test('tool rows: the call id is the core\'s', () => {
  assert.equal(utils.toolUseIdOf(toolUse('Bash', 'toolu_01abc', '{\n  "command": "ls"\n}')), 'toolu_01abc');
  assert.equal(utils.toolUseIdOf(toolUse('exec_command', 'call_xyz', '{"cmd":"ls"}')), 'call_xyz');
  assert.equal(utils.toolUseIdOf(toolUse('web_search', 'unknown')), null, 'no id');
  for (const message of [
    { messageType: 'ToolResult', content: '[Result] toolu_01abc: ok', toolResult: { callId: 'toolu_01abc' } },
    { messageType: 'ToolUse', content: 'Read src/index.ts' },
    { messageType: 'ToolUse', content: '[Bash] toolu_01abc - {}', toolCall: { callId: '' } },
    { messageType: 'Assistant', content: '[Bash] toolu_01abc - {}', toolCall: { callId: 'toolu_01abc' } },
    { messageType: 'ToolUse', content: 5 },
    null
  ]) assert.equal(utils.toolUseIdOf(message), null, JSON.stringify(message));
});

test('tool rows: facts per call id, only where the match is sound', () => {
  const at = { timestamp: '2026-01-01T00:00:00.000Z' };
  const facts = utils.toolCallFacts([
    { ...at, seq: 0, kind: 'prompt' },
    { ...at, seq: 1, kind: 'command', tool: 'Bash', command: 'ls', callId: 'one', durationMs: 1_500, status: 'ok' },
    { ...at, seq: 2, kind: 'command', tool: 'Bash', command: 'false', callId: 'bad', durationMs: 200, status: 'error' },
    { ...at, seq: 3, kind: 'fileEdit', tool: 'Edit', op: 'edit', path: '/p/a.ts', callId: 'edit', status: 'ok' },
    { ...at, seq: 4, kind: 'fileEdit', tool: 'apply_patch', op: 'add', path: 'b.ts', callId: 'patch' },
    { ...at, seq: 5, kind: 'fileEdit', tool: 'apply_patch', op: 'edit', path: 'c.ts', callId: 'patch' },
    { ...at, seq: 6, kind: 'fileEdit', tool: 'Write', op: 'write', path: '/p/denied.ts', callId: 'denied', status: 'error' },
    // A script with two commands, and one with a command and an edit: no match.
    { ...at, seq: 7, kind: 'command', tool: 'exec_command', command: 'a', callId: 'script', recordedAs: 'scriptCallSite' },
    { ...at, seq: 8, kind: 'command', tool: 'exec_command', command: 'b', callId: 'script', recordedAs: 'scriptCallSite' },
    { ...at, seq: 9, kind: 'command', tool: 'exec_command', command: 'c', callId: 'mixed', recordedAs: 'scriptCallSite' },
    { ...at, seq: 10, kind: 'fileEdit', tool: 'apply_patch', op: 'edit', path: 'd.ts', callId: 'mixed' },
    // No id (a sanitized Codex execution record): never matched.
    { ...at, seq: 11, kind: 'command', tool: 'CommandExecution', recordedAs: 'execution', durationMs: 900 },
    { ...at, seq: 12, kind: 'subagent', agentType: 'Explore', callId: 'agent', durationMs: 5_000 },
    null, 'x'
  ]);
  assert.deepEqual([...facts.keys()].sort(), ['bad', 'denied', 'edit', 'one', 'patch']);
  assert.deepEqual(facts.get('one'), { durationMs: 1_500, failed: false, paths: [] });
  assert.deepEqual(facts.get('bad'), { durationMs: 200, failed: true, paths: [] });
  assert.deepEqual(facts.get('patch'), { failed: false, paths: ['b.ts', 'c.ts'] });
  assert.deepEqual(facts.get('denied'), { failed: true, paths: ['/p/denied.ts'] });
  assert.deepEqual(utils.toolCallFacts(undefined), new Map());
  // The sample: every tool call has its own id.
  assert.equal(utils.toolCallFacts(sample.events).size, 6);
});

test('tool rows: only what the row does not show yet, nothing for an unmatched row', () => {
  const facts = new Map([
    ['one', { durationMs: 1_500, failed: false, paths: [] }],
    ['bad', { durationMs: 200, failed: true, paths: [] }],
    ['none', { failed: false, paths: [] }],
    ['edit', { failed: false, paths: ['/p/src/a.ts'] }],
    ['patch', { failed: true, paths: ['src/b.ts', 'src/c.ts'] }]
  ]);
  const row = (message) => utils.toolRowFacts(message, facts, '/p');
  assert.deepEqual(row(toolUse('Bash', 'one')), { facts: ['1.5s'], failed: false });
  assert.deepEqual(row(toolUse('Bash', 'bad')), { facts: ['200ms'], failed: true });
  assert.equal(row(toolUse('Bash', 'none')), null, 'nothing to add');
  // The Edit input names the file already; a row that does not gets the path, relative.
  assert.equal(row(toolUse('Edit', 'edit', '{"file_path": "/p/src/a.ts"}')), null);
  assert.deepEqual(row(toolUse('Edit', 'edit', '{"old_string": "x"}')), { facts: ['src/a.ts'], failed: false });
  assert.deepEqual(row(toolUse('apply_patch', 'patch', '*** Update File: src/b.ts')), { facts: ['src/c.ts'], failed: true });
  // Unmatched rows and other rows stay as they are.
  assert.equal(row(toolUse('Bash', 'other')), null);
  assert.equal(row({ messageType: 'ToolResult', content: '[Error] bad: no' }), null);
  assert.equal(row({ messageType: 'ToolUse', content: 'Read src/index.ts' }), null);
  assert.equal(utils.toolRowFacts(toolUse('Bash', 'one'), null, '/p'), null, 'no activity (remote, other providers)');
});

test('tool rows: durations read like the summary\'s', () => {
  const facts = new Map([
    ['long', { durationMs: 7_200_000, failed: false, paths: [] }],
    ['hour', { durationMs: 3_929_000, failed: true, paths: [] }],
    ['short', { durationMs: 119_000, failed: false, paths: [] }]
  ]);
  const row = (id) => utils.toolRowFacts(toolUse('Bash', id), facts, '/p');
  assert.deepEqual(row('long'), { facts: ['2h 0m'], failed: false });
  assert.deepEqual(row('hour'), { facts: ['1h 5m'], failed: true });
  assert.deepEqual(row('short'), { facts: ['1m 59s'], failed: false });
  assert.equal(row('long').facts[0], utils.formatActivityDuration(7_200_000));
});

test('tool rows: a path counts as shown only as a whole path', () => {
  const show = (content, path, projectPath = '/p') =>
    utils.toolRowFacts({ messageType: 'ToolUse', content: `[Edit] e - ${content}`, toolCall: { callId: 'e' } }, new Map([['e', { failed: false, paths: [path] }]]), projectPath)?.facts ?? [];
  const input = (value) => JSON.stringify({ file_path: value }, null, 2);
  // Shown: absolute only, relative only, at the end of a patch line, at the very end.
  assert.deepEqual(show(input('/p/src/a.ts'), '/p/src/a.ts'), []);
  assert.deepEqual(show('*** Update File: src/a.ts\n@@', '/p/src/a.ts'), [], 'relative form only');
  assert.deepEqual(show(input('src/a.ts'), 'src/a.ts'), []);
  assert.deepEqual(show(JSON.stringify({ cmd: 'apply_patch <<EOF\n*** Update File: src/a.ts\nEOF' }), 'src/a.ts'), [], 'inside a JSON string, before an escaped line break');
  // Not shown: another file whose name contains this one.
  assert.deepEqual(show(input('/p/src/a.tsx'), '/p/src/a.ts'), ['src/a.ts']);
  assert.deepEqual(show(input('/p/src/data.ts'), '/p/a.ts'), ['a.ts']);
  assert.deepEqual(show(input('/p/src/data.ts'), 'a.ts'), ['a.ts']);
  assert.deepEqual(show(input('/q/p/src/a.ts'), '/p/src/a.ts'), ['src/a.ts']);
  assert.deepEqual(show('*** Update File: src/a.ts.bak', 'src/a.ts'), ['src/a.ts']);
  // Paths JSON writes escaped: backslashes, quotes, control characters.
  for (const path of ['C:\\p\\src\\a.ts', 'C:\\p\\say "hi".ts', '/p/tab\there.ts']) {
    assert.deepEqual(show(input(path), path, 'C:\\p'), [], path);
    assert.deepEqual(show(input(`${path}x`), path, 'C:\\p').length, 1, `${path}x`);
  }
  assert.equal(utils.textNamesPath('src/a.ts', ''), false);
  assert.equal(utils.textNamesPath(5, 'a.ts'), false);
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
  h.exports.setActivityRefresh('fast');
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
  h.exports.setActivityRefresh('fast');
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
  h.exports.setActivityRefresh('fast');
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

test('store: the card asks for fast refreshes with tool rows, slow ones with only the panel open, else none', () => {
  const h = storeHarness();
  const mode = (view) => h.exports.activityRefreshFor({
    narrow: false, showTools: false, panelShown: true, panelCollapsed: false, working: false, timelineOpen: false, ...view
  });
  assert.equal(mode({ showTools: true }), 'fast');
  assert.equal(mode({ showTools: true, panelCollapsed: true }), 'fast');
  assert.equal(mode({ showTools: true, panelShown: false }), 'fast');
  assert.equal(mode({}), 'slow');
  assert.equal(mode({ working: true }), 'slow');
  assert.equal(mode({ panelCollapsed: true }), 'off');
  assert.equal(mode({ panelCollapsed: true, working: true }), 'off', 'a collapsed panel is the user\'s choice');
  // No panel yet (no events): a working session waits for its first events.
  assert.equal(mode({ panelShown: false, working: true }), 'slow');
  assert.equal(mode({ panelShown: false, working: false }), 'off');
  // An open timeline is a live view: fast, whatever the panel and the tool rows do.
  assert.equal(mode({ timelineOpen: true }), 'fast');
  assert.equal(mode({ timelineOpen: true, panelCollapsed: true }), 'fast');
  assert.equal(mode({ timelineOpen: true, panelCollapsed: true, working: true }), 'fast');
  assert.equal(mode({ timelineOpen: true, panelShown: false }), 'fast');
  for (const view of [{ showTools: true }, {}, { panelShown: false, working: true }, { timelineOpen: true }]) {
    assert.equal(mode({ ...view, narrow: true }), 'off', JSON.stringify(view));
  }
});

test('store: slow refreshes wait at least 30 s after the end of the last read', async () => {
  const h = storeHarness();
  h.sessions.set([live('a', 'claudeCode', 'm0')]);
  h.expandedSessionId.set('claudeCode:a');
  const stop = h.exports.sessionActivity.subscribe(() => {});
  h.exports.setActivityRefresh('slow');
  assert.equal(h.exports.SLOW_REFRESH_MS, 30_000);
  h.advance(1_000);
  h.requests[0].resolve(timeline('a'));
  await h.settle();
  const end = h.now;
  h.sessions.set([live('a', 'claudeCode', 'm1')]);
  h.advance(h.exports.SLOW_REFRESH_MS - 1);
  assert.equal(h.requests.length, 1, 'not within 30 s');
  h.advance(1);
  assert.equal(h.requests.length, 2);
  assert.equal(h.requests[1].at - end, 30_000);

  // A read that makes the usual pause longer than 30 s keeps that longer pause.
  h.advance(5_000); // the read takes 5 s: 10 × 5 s = 50 s
  h.requests[1].resolve(timeline('a'));
  await h.settle();
  const end2 = h.now;
  h.sessions.set([live('a', 'claudeCode', 'm2')]);
  h.advance(49_999);
  assert.equal(h.requests.length, 2);
  h.advance(1);
  assert.equal(h.requests[2].at - end2, 50_000);
  h.requests[2].resolve(timeline('a'));
  await h.settle();

  // Showing the tool rows switches to the usual pause at once; hiding them
  // and closing the panel stops refreshing.
  h.sessions.set([live('a', 'claudeCode', 'm3')]);
  h.advance(h.exports.MIN_REFRESH_MS);
  assert.equal(h.requests.length, 3, 'slow: still waiting');
  h.exports.setActivityRefresh('fast');
  assert.equal(h.requests.length, 4, 'fast: the usual pause is over');
  h.requests[3].resolve(timeline('a'));
  await h.settle();
  h.sessions.set([live('a', 'claudeCode', 'm4')]);
  h.exports.setActivityRefresh('off');
  assert.equal(h.timers.length, 0);
  h.advance(10 * h.exports.MAX_REFRESH_MS);
  assert.equal(h.requests.length, 4);
  stop();
});

test('store: one read when the card opens; refreshes only while the card turns them on', async () => {
  const h = storeHarness();
  h.sessions.set([live('a', 'claudeCode', 'm0')]);
  h.expandedSessionId.set('claudeCode:a');
  let value;
  const stop = h.exports.sessionActivity.subscribe((next) => { value = next; });
  assert.equal(h.requests.length, 1, 'the first read says whether there is activity');
  h.requests[0].resolve(timeline('a'));
  await h.settle();
  assert.equal(value.sessionKey, 'claudeCode:a');

  h.sessions.set([live('a', 'claudeCode', 'm1')]);
  h.advance(10 * h.exports.MAX_REFRESH_MS);
  assert.equal(h.requests.length, 1, 'no refresh while refreshing is off');
  assert.equal(h.timers.length, 0);

  // Turning it on reads the change at once (the pause is long over).
  h.exports.setActivityRefresh('fast');
  assert.equal(h.requests.length, 2);
  h.requests[1].resolve(timeline('a'));
  await h.settle();

  // Turning it off again cancels a pending refresh.
  h.sessions.set([live('a', 'claudeCode', 'm2')]);
  assert.equal(h.timers.length, 1);
  h.exports.setActivityRefresh('off');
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
  h.exports.setActivityRefresh('fast');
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

  h.exports.setActivityRefresh('fast');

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
