// The Monitor's tree view and `c9watch tree` show the same parent/child
// relations (roadmap M12). The Rust test `session::tree::tests::
// synthetic_tree_matches_the_golden` writes `cli-golden/tree.json` from the
// synthetic input below; this test builds the Monitor's tree from the same
// input and compares the two.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import { moduleUrl } from './typescript-fixture.mjs';

const tree = await import(moduleUrl('../src/lib/session-tree.ts'));

const read = (path) => JSON.parse(readFileSync(new URL(path, import.meta.url), 'utf8'));
// Synthetic data, made up for tests (see its `_synthetic` field).
const input = read('../src-tauri/core/tests/fixtures/synthetic-tree/input.json');
const golden = read('../src-tauri/core/tests/fixtures/cli-golden/tree.json');

/** The relations of a node and its children, as both sides give them. */
function relations(node) {
  const out = { key: node.key, type: node.type };
  if (node.relation) out.relation = node.relation;
  if (node.via) out.via = node.via;
  if (node.inferred) out.inferred = true;
  if (node.missingParent) out.missingParent = node.missingParent;
  out.children = node.children.map(relations);
  return out;
}

test('the Monitor tree has the relations `c9watch tree` prints for the synthetic data', () => {
  assert.equal(golden.schema, 1);
  const subagents = new Map(Object.entries(input.subagents));
  const monitor = tree.buildSessionTree(input.sessions, subagents);
  assert.deepEqual(monitor.map(relations), golden.roots.map(relations));
  // A plain object works as the subagent map too.
  assert.deepEqual(tree.buildSessionTree(input.sessions, input.subagents).map(relations), golden.roots.map(relations));
});

test('the synthetic data holds a subagent, a teammate and a Codex thread under their parents', () => {
  const kinds = new Set();
  const walk = (n) => {
    if (n.relation) kinds.add(`${n.relation}:${n.key.split(':')[0]}`);
    n.children.forEach(walk);
  };
  golden.roots.forEach(walk);
  assert.deepEqual([...kinds].sort(), ['subagent:claudeCode', 'teammate:claudeCode', 'thread:codex']);
});

test('the session order does not change the tree', () => {
  const subagents = new Map(Object.entries(input.subagents));
  const reversed = tree.buildSessionTree([...input.sessions].reverse(), subagents);
  assert.deepEqual(reversed.map(relations), golden.roots.map(relations));
});

test('a cycle is cut at its smallest key; internal threads are left out', () => {
  const s = (id, parentThreadId, extra = {}) => ({ id, provider: 'cursor', agentKind: 'subagent', parentThreadId, ...extra });
  const roots = tree.buildSessionTree([s('b', 'a'), s('a', 'b'), s('x', null, { provider: 'codex', agentKind: 'internal' })], new Map());
  assert.deepEqual(roots.map(relations), [
    { key: 'cursor:a', type: 'session', children: [{ key: 'cursor:b', type: 'session', relation: 'thread', via: 'parentThreadId', children: [] }] }
  ]);
});

test('the lead lists its teammate, then its subagents in transcript order', () => {
  const subagents = new Map(Object.entries(input.subagents));
  const roots = tree.buildSessionTree(input.sessions, subagents);
  const lead = 'claudeCode:00000000-0000-4000-8000-00000000c001';
  assert.equal(roots[0].key, lead);
  assert.deepEqual(roots[0].children.map((n) => n.key), [
    'claudeCode:00000000-0000-4000-8000-00000000c002',
    `${lead}#toolu_synthetic_01`,
    `${lead}#toolu_synthetic_04`,
    `${lead}#toolu_synthetic_02`
  ]);
  let count = 0;
  const walk = (n) => {
    count++;
    n.children.forEach(walk);
  };
  roots.forEach(walk);
  assert.equal(count, golden.sessions + golden.subagents);
});

// Hand-written cases the Rust test `session::tree::tests::
// shared_cases_give_the_expected_trees` runs too (synthetic, see its
// `_synthetic` field).
const shared = read('../src-tauri/core/tests/fixtures/synthetic-tree/cases.json');

test('the shared cases give the expected trees', () => {
  assert.ok(shared.cases.length >= 17);
  for (const c of shared.cases) {
    const roots = tree.buildSessionTree(c.sessions, new Map(Object.entries(c.subagents)));
    assert.deepEqual(roots.map(relations), c.roots, c.name);
  }
});

test('keys compare in code point order, as Rust compares UTF-8 bytes', () => {
  const keys = ['cursor:\u{1F600}', 'cursor:\u{FF01}', 'cursor:a', 'cursor:Z', 'cursor:\u{E9}', 'cursor:', 'cursor:\u{1F600}x'];
  const bytes = (s) => Buffer.from(s, 'utf8');
  const want = [...keys].sort((a, b) => Buffer.compare(bytes(a), bytes(b)));
  assert.deepEqual([...keys].sort(tree.compareKeys), want);
  assert.equal(tree.compareKeys('x', 'x'), 0);
  // Pairs that differ in the low half of a surrogate pair.
  assert.equal(tree.compareKeys('\u{1F600}', '\u{1F601}'), -1);
  assert.equal(tree.compareKeys('\u{10FFFF}', '\u{1F600}'), 1);
});

// The sort menu and the tree view (roadmap M12, review items L1 and L3).
const sort = await import(moduleUrl('../src/lib/monitor-sort.ts'));

test('the tree is offered on the desktop only', () => {
  const values = (desktop) => sort.monitorSortOptions(desktop).map((o) => o.value);
  assert.deepEqual(values(true), ['attention', 'project', 'last-active', 'tree']);
  assert.deepEqual(values(false), ['attention', 'project', 'last-active']);
  // A saved tree from the desktop does not open it on a remote client.
  assert.deepEqual(sort.loadMonitorSort('tree', 'project', false), { listSort: 'project', tree: false });
});

test('choosing the tree keeps the list sort, and leaving it brings it back', () => {
  let state = sort.loadMonitorSort('last-active', null, true);
  assert.deepEqual(state, { listSort: 'last-active', tree: false });
  state = sort.chooseMonitorSort(state, 'tree');
  assert.equal(sort.shownMonitorSort(state), 'tree');
  assert.equal(state.listSort, 'last-active');
  // Leaving by a view button (the page sets `tree: false`) or by a sort.
  assert.equal(sort.shownMonitorSort({ ...state, tree: false }), 'last-active');
  assert.deepEqual(sort.chooseMonitorSort(state, 'project'), { listSort: 'project', tree: false });
});

test('saved values load: a tree saved by an earlier version, and unknown values', () => {
  // Earlier versions saved only `monitorSort`.
  assert.deepEqual(sort.loadMonitorSort('tree', null, true), { listSort: 'attention', tree: true });
  assert.deepEqual(sort.loadMonitorSort('tree', 'project', true), { listSort: 'project', tree: true });
  assert.deepEqual(sort.loadMonitorSort('bogus', 'tree', true), { listSort: 'attention', tree: false });
  assert.deepEqual(sort.loadMonitorSort(null, null, true), { listSort: 'attention', tree: false });
});
