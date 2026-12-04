import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import ts from 'typescript';

const read = path => readFileSync(new URL(path, import.meta.url), 'utf8');
const transpile = source => ts.transpileModule(source, {
  compilerOptions: { target: ts.ScriptTarget.ES2022, module: ts.ModuleKind.ES2022 }
}).outputText;
const provider = await import('data:text/javascript;base64,' + Buffer.from(transpile(read('../src/lib/provider.ts'))).toString('base64'));
const stores = read('../src/lib/data/stores/sessions.ts');
const start = stores.indexOf('function attentionTime');
const end = stores.indexOf('\n/**', start);
const inbox = new Function('sessions', 'derived', 'SessionStatus', 'providerOf', 'sessionKeyOf', 'sessionReturnKind', 'attentionShownByParent',
  transpile(stores.slice(start, end)).replace('export const attentionInbox', 'const attentionInbox') + '\nreturn attentionInbox;');
const countStart = stores.indexOf('export const attentionCount');
const countEnd = stores.indexOf('\n});', countStart) + 4;
const count = new Function('sessions', 'derived', 'SessionStatus', 'attentionShownByParent',
  transpile(stores.slice(countStart, countEnd)).replace('export const attentionCount', 'const attentionCount') + '\nreturn attentionCount;');
const page = read('../src/routes/(app)/+page.svelte');
const jumpStart = page.indexOf('\tasync function jumpToAttention()');
const jumpEnd = page.indexOf('\n\tfunction handleKeydown', jumpStart);
const dispatch = new Function('attentionItems', 'handleOpen', 'expandedSessionId',
  transpile(page.slice(jumpStart, jumpEnd)) + '\nreturn jumpToAttention();');
const session = (id, openTarget) => ({ id, provider: 'claudeCode', pid: 42, projectPath: '/tmp/shared',
  status: 'NeedsAttention', modified: '2026-10-02T00:00:00Z', canOpen: true, openTarget });
const items = sessions => inbox(sessions, (value, fn) => fn(value), { NeedsAttention: 'NeedsAttention' },
  provider.providerOf, provider.sessionKeyOf, provider.sessionReturnKind, provider.attentionShownByParent);
const attentionCount = sessions => count(sessions, (value, fn) => fn(value),
  { NeedsAttention: 'NeedsAttention', WaitingForInput: 'WaitingForInput' }, provider.attentionShownByParent);

test('attention exposes only the backend-declared native guarantee', () => {
  assert.deepEqual(items([session('a', 'terminal'), session('b', 'project'), session('c', 'application'), session('d')])
    .map(item => item.returnKind), ['native', 'project', 'application', 'conversation']);
  assert.equal(items([{ ...session('codex', 'terminal'), provider: 'codex', canOpen: false }])[0].returnKind, 'conversation');
});

test('project open selects A conversation without asserting selection of its IDE terminal', async () => {
  const selections = [], opens = [];
  const first = session('a', 'project');
  const list = items([first, session('b', 'project')]);
  await dispatch(list, async (...args) => opens.push(args), { set: key => selections.push(key) });
  assert.deepEqual(selections, ['claudeCode:a']);
  assert.deepEqual(opens, [[first]]);
});

test('exact terminal dispatch uses native focus and unknown capabilities use conversation', async () => {
  for (const target of ['terminal', undefined]) {
    const selections = [], opens = [];
    await dispatch(items([session('a', target)]), async (...args) => opens.push(args), { set: key => selections.push(key) });
    assert.equal(opens.length, target === 'terminal' ? 1 : 0);
    assert.deepEqual(selections, target === 'terminal' ? [] : ['claudeCode:a']);
  }
});

// A Codex subagent's approval wait shows on its own row and on its parent's
// (the Monitor nests the subagent in the parent's card): one item, one count.
const codex = (id, status, parentThreadId) => ({ id, provider: 'codex', pid: 7, projectPath: '/tmp/p', status,
  modified: '2026-12-04T00:00:00Z', canOpen: false, ...(parentThreadId ? { agentKind: 'subagent', parentThreadId } : {}) });

test('a subagent wait shown on its parent is one attention item and one count, the parent', () => {
  const both = [codex('P', 'NeedsAttention'), codex('c', 'NeedsAttention', 'p')];
  assert.deepEqual(items(both).map(item => item.key), ['codex:P']);
  assert.equal(attentionCount(both), 1);
});

test('a subagent wait counts on its own row when its parent does not show it', () => {
  for (const parent of [[codex('p', 'Working')], []]) {
    const list = [...parent, codex('c', 'NeedsAttention', 'p')];
    assert.deepEqual(items(list).map(item => item.key), ['codex:c']);
    assert.equal(attentionCount(list), 1);
  }
  // A Claude Code session with the same shape is never folded.
  const claude = [{ ...codex('p', 'NeedsAttention'), provider: 'claudeCode' },
    { ...codex('c', 'NeedsAttention', 'p'), provider: 'claudeCode' }];
  assert.equal(attentionCount(claude), 2);
});
