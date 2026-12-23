import assert from 'node:assert/strict';
import { test } from 'node:test';
import { createModuleLoader } from './typescript-fixture.mjs';

const { load } = createModuleLoader();
const { matchesQuery, markParts } = await load('./text-search', '../src/lib/text-search.ts');
const { nextBox } = await load('./spatial-nav', '../src/lib/spatial-nav.ts');
const { nextWaiting } = await load('./waiting-order', '../src/lib/waiting-order.ts');
await load('./provider', '../src/lib/provider.ts');
const { resumeCommand } = await load('./resume-command', '../src/lib/resume-command.ts');
const { keepUnchangedMessages } = await load('./conversation-merge', '../src/lib/conversation-merge.ts');
const { periodStart } = await load('./history-period', '../src/lib/history-period.ts');

test('words may be in different fields, all of them must be somewhere', () => {
  assert.equal(matchesQuery(['Add OAuth login', 'api-server'], 'api oauth'), true);
  assert.equal(matchesQuery(['Add OAuth login', null, undefined], 'api oauth'), false);
  assert.equal(matchesQuery([], '  '), true);
  assert.equal(matchesQuery(['OAuth'], 'oauth', { caseSensitive: true }), false);
  assert.equal(matchesQuery(['reauthorize'], 'auth', { wholeWord: true }), false);
  assert.equal(matchesQuery(['re-auth now'], 'auth', { wholeWord: true }), true);
});

test('marks keep the text whole and treat the query as text', () => {
  const marked = (text, query, options) => markParts(text, query, options).map((p) => (p.hit ? `[${p.text}]` : p.text)).join('');
  assert.equal(marked('Fix the OAuth API', 'api oauth'), 'Fix the [OAuth] [API]');
  assert.equal(marked('api oauth api', 'api oauth'), '[api oauth] api');
  assert.equal(marked('a.b axb', 'a.b'), '[a.b] axb');
  assert.equal(marked('author auth', 'auth', { wholeWord: true }), 'author [auth]');
});

test('arrows walk a column, then cross to the next; the edge stays put', () => {
  const box = (left, top) => ({ left, top, right: left + 90, bottom: top + 40 });
  // 0 1
  // 2 3
  const grid = [box(0, 0), box(100, 0), box(0, 50), box(100, 50)];
  assert.equal(nextBox(grid, 0, 'down'), 2);
  assert.equal(nextBox(grid, 0, 'right'), 1);
  assert.equal(nextBox(grid, 3, 'left'), 2);
  assert.equal(nextBox(grid, 3, 'up'), 1);
  assert.equal(nextBox(grid, 3, 'right'), -1);
  assert.equal(nextBox([], 0, 'down'), -1);
});

test('next waiting takes approvals first, goes on from the open one and wraps', () => {
  const s = (id, status) => ({ id, status });
  const list = [s('idle', 'WaitingForInput'), s('busy', 'Working'), s('ask1', 'NeedsAttention'), s('ask2', 'NeedsAttention')];
  const next = (from) => nextWaiting(list, from, (x) => x.id)?.id ?? null;
  assert.deepEqual([next(null), next('ask1'), next('ask2'), next('idle'), next('busy')], ['ask1', 'ask2', 'idle', 'ask1', 'ask1']);
  assert.equal(nextWaiting([list[2]], 'ask1', (x) => x.id), null);
  assert.equal(nextWaiting([list[1]], null, (x) => x.id), null);
});

test('a resume command only where it is known, with the path quoted', () => {
  assert.equal(resumeCommand(undefined, 'id', '/a b'), 'cd "/a b" && claude --resume id');
  assert.equal(resumeCommand('codex', 'id', ''), 'codex resume id');
  assert.equal(resumeCommand('codex', 'a$&b', ''), 'codex resume a$&b');
  assert.equal(resumeCommand('claudeCode', 'id', '/a"$(x)`'), 'cd "/a\\"\\$(x)\\`" && claude --resume id');
  for (const provider of ['opencode', 'pi', 'cursor', 'omp', 'copilot']) assert.equal(resumeCommand(provider, 'id', '/a'), null);
});

test('a refresh keeps the objects of unchanged messages', () => {
  const m = (content, more = {}) => ({ timestamp: 't', messageType: 'Assistant', content, ...more });
  const before = { sessionId: 's', provider: 'claudeCode', messages: [m('a'), m('b'), m('', { toolCall: { answered: false } })] };
  const after = keepUnchangedMessages(before, { ...before, messages: [m('a'), m('b2'), m('', { toolCall: { answered: true } }), m('c')] });
  assert.equal(after.messages[0], before.messages[0]);
  assert.deepEqual(after.messages.slice(1).map((x) => x.content), ['b2', '', 'c']);
  assert.equal(after.messages[2].toolCall.answered, true);
  const other = { sessionId: 'x', provider: 'claudeCode', messages: [m('a')] };
  assert.equal(keepUnchangedMessages(before, other), other);
});

test('periods start at local midnight', () => {
  const now = new Date(2026, 11, 22, 15);
  assert.equal(periodStart('today', now), new Date(2026, 11, 22).getTime());
  assert.equal(periodStart('7d', now), new Date(2026, 11, 16).getTime());
  assert.equal(periodStart('any', now), -Infinity);
});
