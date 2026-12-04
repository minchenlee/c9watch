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

test('flattened rows: depth first, with depth and last-child flags', () => {
  const subagents = new Map(Object.entries(input.subagents));
  const rows = tree.flattenSessionTree(tree.buildSessionTree(input.sessions, subagents));
  assert.equal(rows.length, golden.sessions + golden.subagents);
  const lead = 'claudeCode:00000000-0000-4000-8000-00000000c001';
  assert.deepEqual(rows.slice(0, 5).map((r) => [r.node.key, r.depth, r.last]), [
    [lead, 0, false],
    ['claudeCode:00000000-0000-4000-8000-00000000c002', 1, false],
    [`${lead}#toolu_synthetic_01`, 1, false],
    [`${lead}#toolu_synthetic_02`, 1, true],
    ['claudeCode:00000000-0000-4000-8000-00000000c003', 0, false]
  ]);
});
