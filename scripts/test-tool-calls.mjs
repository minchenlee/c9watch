// Tool calls of the conversation: reading the core's tool rows, pairing
// results with their calls, and how each call reads (`src/lib/tool-calls.ts`).
process.env.TZ = 'UTC';

import assert from 'node:assert/strict';
import { test } from 'node:test';
import { createModuleLoader } from './typescript-fixture.mjs';

const { load } = createModuleLoader();
await load('./provider', '../src/lib/provider.ts');
await load('./cost-semantics', '../src/lib/cost-semantics.ts');
await load('./cost-utils', '../src/lib/cost-utils.ts');
await load('./time-utils', '../src/lib/time-utils.ts');
await load('./activity-utils', '../src/lib/activity-utils.ts');
await load('./timeline', '../src/lib/timeline.ts');
const tc = await load('./tool-calls', '../src/lib/tool-calls.ts');

import { readFileSync } from 'node:fs';

// The rows as the core reads them (`session::tool_calls`, test
// `the_rows_the_app_tests_lay_out` writes this file).
const rows = JSON.parse(readFileSync(new URL('../src-tauri/core/tests/fixtures/tool-rows.json', import.meta.url), 'utf8'));
const describe = (message, res = null, facts = null) =>
  tc.describeToolCall(tc.parseToolUse(message), res ? tc.parseToolResult(res) : null, facts, '/p');

test('reads the core\'s fields, and never throws without them', () => {
  const [, read] = rows.pairing;
  assert.deepEqual(
    { tool: tc.parseToolUse(read).tool, id: tc.parseToolUse(read).id, input: tc.parseToolUse(read).input },
    { tool: 'Read', id: 'a', input: { file_path: '/p/a.ts' } }
  );
  assert.deepEqual(tc.parseToolUse({ content: 'Read x' }), { tool: '', id: null, input: 'Read x', kind: 'other', command: '', paths: [], failed: false, mcp: null }, 'an old row');
  assert.equal(tc.parseToolUse(null).tool, '');
  assert.deepEqual(tc.parseToolResult(rows.codex[1]), { id: 'c', text: 'failed', isError: false }, 'the output without its wrapper');
  assert.deepEqual(tc.parseToolResult(rows.command[1]), { id: 'b', text: 'x\nerror TS2304', isError: true });
  assert.deepEqual(tc.parseToolResult({ content: 'plain' }), { id: null, text: 'plain', isError: false });
});

test('pairs results with the calls the core paired them with', () => {
  const p = tc.pairToolCalls(rows.pairing);
  assert.equal(p.resultFor.get(1), 4);
  assert.equal(p.resultFor.get(2), 3);
  assert.equal(p.resultFor.get(6), 7, 'a result without an id goes to the first open call of its run');
  assert.deepEqual([...p.pairedResults].sort(), [3, 4, 7]);
  assert.deepEqual([...p.runStarts.keys()], [1, 6]);
  assert.deepEqual([...p.runEnds].sort(), [2, 8], 'the orphan result ends the second run');
  assert.equal(p.runStarts.get(1).calls, 2);
  assert.equal(tc.resultFoldedIn(p, 4), true);
  assert.equal(tc.resultFoldedIn(p, 4, 2), false, 'its call is before the first rendered row');
  assert.equal(tc.resultFoldedIn(p, 8), false, 'an orphan');
});

test('a Pi failure (`{tool} failed: …`) marks its call failed', () => {
  const view = describe(rows.piFailure[0], rows.piFailure[1]);
  assert.equal(view.failed, true);
  assert.equal(view.sections.at(-1).text, 'write failed: permission denied');
});

test('a run counts failures and changed files', () => {
  const run = tc.pairToolCalls(rows.run).runStarts.get(0);
  assert.equal(run.calls, 3);
  assert.equal(run.failed, 1);
  assert.equal(run.files, 1, 'the same file twice');
  assert.deepEqual(tc.toolRunSummary(run), ['3 calls', '1 file changed']);
  const byFacts = tc.pairToolCalls(rows.byFacts, new Map([['f', { failed: true, paths: ['/p/z.ts'] }]]));
  assert.equal(byFacts.runStarts.get(0).failed, 1, 'a failure the activity records');
  assert.equal(byFacts.runStarts.get(0).files, 1, 'a file the activity records');
});

test('a command reads as the command, its description and its output', () => {
  const view = describe(rows.command[0], rows.command[1], { durationMs: 12000, failed: true, paths: [] });
  assert.equal(view.label, 'Bash');
  assert.equal(view.arg, 'npm run check', 'without the leading cd');
  assert.equal(view.note, 'Type-check');
  assert.deepEqual(view.facts, ['12.0s']);
  assert.equal(view.failed, true);
  assert.deepEqual(view.sections.map((s) => s.kind), ['command', 'output']);
  assert.equal(view.sections[1].tail, true, 'a command shows the end of its output');
  assert.equal(view.sections[1].error, true);
});

test('Codex commands: array commands, JSON output and exit codes', () => {
  const [shellUse, shellResult, , execUse, execResult] = rows.codex;
  const shell = describe(shellUse, shellResult);
  assert.equal(shell.arg, 'cargo test');
  assert.equal(shell.failed, true);
  assert.equal(shell.sections[1].text, 'failed');
  const exec = describe(execUse, execResult);
  assert.equal(exec.arg, 'ls');
  assert.equal(exec.failed, false);
});

test('an edit reads as a path and a diff', () => {
  const view = describe(rows.edit[0], rows.edit[1]);
  assert.equal(view.arg, 'src/a.ts', 'relative to the project');
  assert.deepEqual(view.sections[0].lines, [
    { kind: 'ctx', text: 'one' },
    { kind: 'del', text: 'two' },
    { kind: 'del', text: 'three' },
    { kind: 'add', text: '2' },
    { kind: 'add', text: 'three' },
    { kind: 'add', text: 'four' }
  ]);
  assert.equal(view.added, 3);
  assert.equal(view.removed, 2);
  assert.equal(view.sections.length, 1, 'a successful edit hides its "updated" result');
});

test('MultiEdit, Write and apply_patch', () => {
  const [multiUse, writeUse, patchUse] = rows.writes;
  const multi = describe(multiUse);
  assert.equal(multi.added, 2);
  assert.equal(multi.removed, 2);
  const write = describe(writeUse);
  assert.equal(write.arg, 'new.ts');
  assert.equal(write.added, 2);
  const patch = describe(patchUse);
  assert.equal(patch.label, 'Patch');
  assert.equal(patch.arg, 'src/x.rs');
  assert.equal(patch.note, '+1 more');
  assert.equal(patch.added, 2);
  assert.equal(patch.removed, 1);
});

test('reads, searches, plans, agents, MCP and the rest', () => {
  const read = describe(rows.read[0], rows.read[1]);
  assert.equal(read.arg, 'a.ts');
  assert.equal(read.note, 'lines 10–29');
  assert.deepEqual(read.facts, ['3 lines']);
  const grep = describe(rows.read[3], rows.read[4]);
  assert.equal(grep.arg, '"env"');
  assert.equal(grep.note, 'in src');
  assert.deepEqual(grep.facts, ['1 file']);
  const [todo, codexPlanUse, task, mcpUse, mystery, readText, viewOnly] = rows.others;
  const plan = describe(todo);
  assert.equal(plan.label, 'Plan');
  assert.equal(plan.arg, 'B');
  assert.deepEqual(plan.facts, ['1 of 3 done']);
  assert.deepEqual(plan.sections[0].items.map((i) => i.status), ['done', 'active', 'open']);
  assert.deepEqual(describe(codexPlanUse).facts, ['1 of 1 done']);
  const agent = describe(task);
  assert.equal(agent.label, 'Agent');
  assert.equal(agent.arg, 'Find config');
  assert.equal(agent.note, 'Explore');
  const mcp = describe(mcpUse);
  assert.equal(mcp.label, 'github');
  assert.equal(mcp.arg, 'create_pull_request');
  assert.equal(mcp.note, 'OAuth');
  assert.deepEqual(mcp.sections[0].rows, [['title', 'OAuth'], ['draft', 'true']], 'in the order recorded');
  const other = describe(mystery);
  assert.equal(other.label, 'Mystery');
  assert.equal(other.arg, 'two');
  assert.equal(describe(readText).arg, 'src/index.ts', 'a path given as text');
  const bare = describe(viewOnly);
  assert.equal(bare.label, 'view');
  assert.deepEqual(bare.sections, []);
});

test('a lone result and the navigation title', () => {
  const lone = tc.describeLoneResult(tc.parseToolResult(rows.lone[0]));
  assert.equal(lone.label, 'Result');
  assert.equal(lone.arg, 'edit: done');
  assert.equal(tc.toolCallTitle(rows.others[7], '/p'), 'Edit src/a.ts');
  assert.equal(tc.toolCallTitle(rows.others[8]), 'Bash ls -la');
});

test('diffLines keeps two lines of context around a change', () => {
  const lines = tc.diffLines('1\n2\n3\n4\n5\n6', '1\n2\n3\nX\n5\n6');
  assert.deepEqual(lines.map((l) => `${l.kind}:${l.text}`), ['ctx:2', 'ctx:3', 'del:4', 'add:X', 'ctx:5', 'ctx:6']);
});
