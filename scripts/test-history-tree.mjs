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
  const out = arrangeByTree(rows, 'newest');
  assert.deepEqual(out.entries.map((e) => e.sessionId), ['lead', 'api', 'ui', 'solo-new', 'solo-old']);
  assert.equal(out.trees, 1);
  const lead = out.meta.get('claudeCode:lead');
  assert.deepEqual(lead.treeHeader, { shown: 3, size: 3, timestamp: 300 });
  assert.equal(out.meta.get('claudeCode:api').connector, '├─');
  assert.equal(out.meta.get('claudeCode:ui').connector, '└─');
  assert.equal(out.meta.get('claudeCode:ui').numbered, false);
  assert.equal(out.meta.get('claudeCode:solo-new').ownHeader, 2);
});

test('a tree with one member left after a search is on its own', () => {
  const out = arrangeByTree([entry('api', 200, tree(3, 'claudeCode:lead'))], 'newest');
  assert.equal(out.trees, 0);
  assert.equal(out.meta.get('claudeCode:api').partOf, 3);
  assert.equal(out.meta.get('claudeCode:api').ownHeader, null);
  assert.equal(out.meta.get('claudeCode:api').depth, 0);
});

test('a child whose parent is filtered out hangs under the root, with no relation', () => {
  const rows = [
    entry('lead', 100, tree(4)),
    entry('grandchild', 300, tree(4, 'claudeCode:gone'))
  ];
  const out = arrangeByTree(rows, 'newest');
  assert.equal(out.meta.get('claudeCode:grandchild').depth, 1);
  assert.equal(out.meta.get('claudeCode:grandchild').relation, null);
});

test('without the root, the shown members stand side by side: no launch is made up', () => {
  const rows = [
    entry('ui', 300, tree(3, 'claudeCode:lead')),
    entry('api', 200, tree(3, 'claudeCode:lead'))
  ];
  const out = arrangeByTree(rows, 'newest');
  assert.equal(out.meta.get('claudeCode:api').depth, 0);
  assert.equal(out.meta.get('claudeCode:ui').depth, 0);
  assert.equal(out.meta.get('claudeCode:ui').relation, null);
  assert.deepEqual(out.meta.get('claudeCode:api').treeHeader, { shown: 2, size: 3, timestamp: 300 });
});

test('nested children indent', () => {
  const rows = [
    entry('lead', 100, tree(3)),
    entry('mid', 200, tree(3, 'claudeCode:lead')),
    entry('leaf', 300, tree(3, 'claudeCode:mid', 'message'))
  ];
  const out = arrangeByTree(rows, 'oldest');
  assert.equal(out.meta.get('claudeCode:leaf').connector, '   └─');
  assert.equal(out.meta.get('claudeCode:leaf').relation, 'message');
});

const { treeListRows } = await import(moduleUrl('../src/lib/history-tree.ts'));

test('review list pulls a tree together where its first member stands', () => {
  const items = [
    { k: 'a:worker', tree: { root: 'a:lead', parent: 'a:lead' }, t: 2 },
    { k: 'a:solo', tree: null, t: 9 },
    { k: 'a:lead', tree: { root: 'a:lead' }, t: 1 },
    { k: 'a:other', tree: { root: 'a:x', parent: 'a:x' }, t: 3 }
  ];
  const rows = treeListRows(items, (i) => i.k, (i) => i.tree, (i) => i.t);
  assert.deepEqual(rows.map((r) => r.item.k), ['a:lead', 'a:worker', 'a:solo', 'a:other']);
  assert.deepEqual(rows[0].top, { root: 'a:lead', count: 2 });
  assert.equal(rows[1].connector, '└');
  assert.equal(rows[1].root, 'a:lead');
  assert.equal(rows[3].top, null);
});

test('a deeper child keeps the trunk of an ancestor that has more children', () => {
  const items = [
    { k: 'a:lead', tree: { root: 'a:lead' }, t: 1 },
    { k: 'a:mid', tree: { root: 'a:lead', parent: 'a:lead' }, t: 2 },
    { k: 'a:leaf', tree: { root: 'a:lead', parent: 'a:mid' }, t: 3 },
    { k: 'a:other', tree: { root: 'a:lead', parent: 'a:lead' }, t: 4 }
  ];
  const rows = treeListRows(items, (i) => i.k, (i) => i.tree, (i) => i.t);
  const leaf = rows.find((r) => r.item.k === 'a:leaf');
  assert.deepEqual(leaf.rails, [1]);
  assert.equal(leaf.last, true);
  assert.equal(rows.find((r) => r.item.k === 'a:mid').last, false);
  assert.equal(rows.find((r) => r.item.k === 'a:other').last, true);
});
