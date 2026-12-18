import assert from 'node:assert/strict';
import { test } from 'node:test';
import { moduleUrl } from './typescript-fixture.mjs';

const { arrangeByTree } = await import(moduleUrl('../src/lib/history-tree.ts'));

const entry = (id, timestamp, tree) => ({ sessionId: id, provider: 'claudeCode', timestamp, display: id, tree });
const tree = (size, parent, relation = 'launched') => ({ root: 'claudeCode:lead', parent, relation, size });

test('a tree comes first, root then children by start, then the rest', () => {
  const rows = [
    entry('solo-new', 500),
    entry('ui', 300, tree(3, 'claudeCode:lead')),
    entry('api', 200, tree(3, 'claudeCode:lead')),
    entry('lead', 100, tree(3)),
    entry('solo-old', 50)
  ];
  const out = arrangeByTree(rows, 'newest', (e) => e.display);
  assert.deepEqual(out.entries.map((e) => e.sessionId), ['lead', 'api', 'ui', 'solo-new', 'solo-old']);
  assert.equal(out.trees, 1);
  const lead = out.meta.get('claudeCode:lead');
  assert.deepEqual(lead.treeHeader, { title: 'lead', size: 3, timestamp: 300 });
  assert.equal(out.meta.get('claudeCode:api').connector, '├─');
  assert.equal(out.meta.get('claudeCode:ui').connector, '└─');
  assert.equal(out.meta.get('claudeCode:ui').numbered, false);
  assert.equal(out.meta.get('claudeCode:solo-new').ownHeader, 2);
});

test('a tree with one member left after a search is on its own', () => {
  const out = arrangeByTree([entry('api', 200, tree(3, 'claudeCode:lead'))], 'newest', (e) => e.display);
  assert.equal(out.trees, 0);
  assert.equal(out.meta.get('claudeCode:api').ownHeader, null);
  assert.equal(out.meta.get('claudeCode:api').depth, 0);
});

test('a child whose parent is filtered out hangs under the top', () => {
  const rows = [
    entry('lead', 100, tree(4)),
    entry('grandchild', 300, tree(4, 'claudeCode:gone'))
  ];
  const out = arrangeByTree(rows, 'newest', (e) => e.display);
  assert.equal(out.meta.get('claudeCode:grandchild').depth, 1);
});

test('nested children indent', () => {
  const rows = [
    entry('lead', 100, tree(3)),
    entry('mid', 200, tree(3, 'claudeCode:lead')),
    entry('leaf', 300, tree(3, 'claudeCode:mid', 'message'))
  ];
  const out = arrangeByTree(rows, 'oldest', (e) => e.display);
  assert.equal(out.meta.get('claudeCode:leaf').connector, '   └─');
  assert.equal(out.meta.get('claudeCode:leaf').relation, 'message');
});
