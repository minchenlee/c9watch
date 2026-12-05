// Tool calls of the conversation: parsing the core's tool rows, pairing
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

const T = '2026-01-01T00:00:00.000Z';
const use = (tool, id, input) => ({
  timestamp: T,
  messageType: 'ToolUse',
  content: `[${tool}] ${id} - ${JSON.stringify(input, null, 2)}`
});
const result = (content, extra = {}) => ({ timestamp: T, messageType: 'ToolResult', content, ...extra });
const say = (content) => ({ timestamp: T, messageType: 'Assistant', content });
const describe = (message, res = null, facts = null) =>
  tc.describeToolCall(tc.parseToolUse(message), res ? tc.parseToolResult(res) : null, facts, '/p');

test('parses the core\'s tool use shapes', () => {
  assert.deepEqual(tc.parseToolUse(use('Bash', 'toolu_1', { command: 'ls' })), { tool: 'Bash', id: 'toolu_1', input: { command: 'ls' } });
  assert.equal(tc.parseToolUse(use('web_search', 'unknown', {})).id, null, 'Codex writes unknown without an id');
  assert.deepEqual(tc.parseToolUse({ content: 'read {"path":"a.ts"}' }), { tool: 'read', id: null, input: { path: 'a.ts' } }, 'Pi and OpenCode');
  assert.deepEqual(tc.parseToolUse({ content: 'view' }), { tool: 'view', id: null, input: null }, 'Copilot: the name only');
  assert.equal(tc.parseToolUse({ content: '[apply_patch] c1 - *** Begin Patch\n' }).input, '*** Begin Patch\n', 'text input stays text');
  assert.equal(tc.parseToolUse({ content: 'Read src/index.ts' }).input, 'src/index.ts');
  assert.deepEqual(tc.parseToolUse({ content: '' }), { tool: '', id: null, input: null });
  assert.deepEqual(tc.parseToolUse(null), { tool: '', id: null, input: null }, 'never throws');
});

test('parses results with the id beside the text or in it', () => {
  assert.deepEqual(tc.parseToolResult(result('done', { toolUseId: 't1', isError: true })), { id: 't1', text: 'done', isError: true });
  assert.deepEqual(tc.parseToolResult(result('[Result] call_1: ok')), { id: 'call_1', text: 'ok', isError: false });
  assert.deepEqual(tc.parseToolResult(result('[Error] call_6: permission denied')), { id: 'call_6', text: 'permission denied', isError: true });
  assert.deepEqual(tc.parseToolResult(result('plain')), { id: null, text: 'plain', isError: false });
  assert.equal(tc.parseToolResult(result('[Result] x: y', { toolUseId: 't' })).text, '[Result] x: y', 'an id beside the text wins');
});

test('pairs results by id, then in order within a run', () => {
  const messages = [
    say('go'),
    use('Read', 'a', { file_path: '/p/a.ts' }),
    use('Read', 'b', { file_path: '/p/b.ts' }),
    result('B', { toolUseId: 'b' }),
    result('A', { toolUseId: 'a' }),
    say('next'),
    use('Bash', 'c', { command: 'ls' }),
    result('no id'),
    result('orphan'),
    say('end')
  ];
  const p = tc.pairToolCalls(messages);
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
  const view = describe({ content: 'write {"path":"/p/a.ts","content":"x"}' }, result('write failed: permission denied'));
  assert.equal(view.failed, true);
  assert.equal(view.sections.at(-1).text, 'write failed: permission denied');
});

test('a run counts failures and changed files', () => {
  const messages = [
    use('Edit', 'e', { file_path: '/p/a.ts', old_string: 'a', new_string: 'b' }),
    result('ok', { toolUseId: 'e' }),
    use('Write', 'w', { file_path: '/p/a.ts', content: 'x' }),
    use('Bash', 'x', { command: 'npm test' }),
    result('boom', { toolUseId: 'x', isError: true })
  ];
  const run = tc.pairToolCalls(messages).runStarts.get(0);
  assert.equal(run.calls, 3);
  assert.equal(run.failed, 1);
  assert.equal(run.files, 1, 'the same file twice');
  assert.deepEqual(tc.toolRunSummary(run), ['3 calls', '1 file changed']);
  const byFacts = tc.pairToolCalls([use('Bash', 'f', { command: 'x' })], new Map([['f', { failed: true, paths: [] }]]));
  assert.equal(byFacts.runStarts.get(0).failed, 1, 'a failure the activity records');
});

test('a command reads as the command, its description and its output', () => {
  const view = describe(
    use('Bash', 'b', { command: 'cd /p && npm run check', description: 'Type-check' }),
    result('x\nerror TS2304', { toolUseId: 'b', isError: true }),
    { durationMs: 12000, failed: true, paths: [] }
  );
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
  const shell = describe(use('shell', 'c', { command: ['bash', '-lc', 'cargo test'] }), result('[Result] c: {"output":"failed","metadata":{"exit_code":101}}'));
  assert.equal(shell.arg, 'cargo test');
  assert.equal(shell.failed, true);
  assert.equal(shell.sections[1].text, 'failed');
  const exec = describe(use('exec_command', 'd', { cmd: 'ls' }), result('[Result] d: Process exited with code 0\nOutput:\na'));
  assert.equal(exec.arg, 'ls');
  assert.equal(exec.failed, false);
});

test('an edit reads as a path and a diff', () => {
  const view = describe(use('Edit', 'e', {
    file_path: '/p/src/a.ts',
    old_string: 'one\ntwo\nthree',
    new_string: 'one\n2\nthree\nfour'
  }), result('updated', { toolUseId: 'e' }));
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
  const multi = describe(use('MultiEdit', 'm', { file_path: '/p/a', edits: [{ old_string: 'a', new_string: 'b' }, { old_string: 'c', new_string: 'd' }] }));
  assert.equal(multi.added, 2);
  assert.equal(multi.removed, 2);
  const write = describe(use('Write', 'w', { file_path: '/p/new.ts', content: 'a\nb\n' }));
  assert.equal(write.arg, 'new.ts');
  assert.equal(write.added, 2);
  const patch = describe({ content: '[apply_patch] c - *** Begin Patch\n*** Update File: src/x.rs\n@@\n-old\n+new\n ctx\n*** Add File: src/y.rs\n+y\n*** End Patch' });
  assert.equal(patch.label, 'Patch');
  assert.equal(patch.arg, 'src/x.rs');
  assert.equal(patch.note, '+1 more');
  assert.equal(patch.added, 2);
  assert.equal(patch.removed, 1);
});

test('reads, searches, plans, agents, MCP and the rest', () => {
  const read = describe(use('Read', 'r', { file_path: '/p/a.ts', offset: 10, limit: 20 }), result('1\n2\n3', { toolUseId: 'r' }));
  assert.equal(read.arg, 'a.ts');
  assert.equal(read.note, 'lines 10–29');
  assert.deepEqual(read.facts, ['3 lines']);
  const grep = describe(use('Grep', 'g', { pattern: 'env', path: '/p/src' }), result('Found 1 file\n/p/src/env.ts'));
  assert.equal(grep.arg, '"env"');
  assert.equal(grep.note, 'in src');
  assert.deepEqual(grep.facts, ['1 file']);
  const plan = describe(use('TodoWrite', 't', { todos: [
    { content: 'A', status: 'completed' }, { content: 'B', status: 'in_progress' }, { content: 'C', status: 'pending' }
  ] }));
  assert.equal(plan.label, 'Plan');
  assert.equal(plan.arg, 'B');
  assert.deepEqual(plan.facts, ['1 of 3 done']);
  assert.deepEqual(plan.sections[0].items.map((i) => i.status), ['done', 'active', 'open']);
  const codexPlan = describe(use('update_plan', 'u', { plan: [{ step: 'X', status: 'completed' }] }));
  assert.deepEqual(codexPlan.facts, ['1 of 1 done']);
  const agent = describe(use('Task', 'a', { description: 'Find config', subagent_type: 'Explore', prompt: 'Look' }));
  assert.equal(agent.label, 'Agent');
  assert.equal(agent.arg, 'Find config');
  assert.equal(agent.note, 'Explore');
  const mcp = describe(use('mcp__github__create_pull_request', 'm', { title: 'OAuth', draft: true }));
  assert.equal(mcp.label, 'github');
  assert.equal(mcp.arg, 'create_pull_request');
  assert.equal(mcp.note, 'OAuth');
  assert.deepEqual(mcp.sections[0].rows, [['title', 'OAuth'], ['draft', 'true']]);
  const other = describe(use('Mystery', 'x', { a: 1, b: 'two' }));
  assert.equal(other.label, 'Mystery');
  assert.equal(other.arg, 'two');
  assert.equal(describe({ content: 'Read src/index.ts' }).arg, 'src/index.ts', 'a path given as text');
  const bare = describe({ content: 'view' });
  assert.equal(bare.label, 'view');
  assert.deepEqual(bare.sections, []);
});

test('a lone result and the navigation title', () => {
  const lone = tc.describeLoneResult(tc.parseToolResult(result('edit: done\nmore')));
  assert.equal(lone.label, 'Result');
  assert.equal(lone.arg, 'edit: done');
  assert.equal(tc.toolCallTitle(use('Edit', 'e', { file_path: '/p/src/a.ts' }), '/p'), 'Edit src/a.ts');
  assert.equal(tc.toolCallTitle(use('Bash', 'b', { command: 'cd /p && ls -la' })), 'Bash ls -la');
});

test('diffLines keeps two lines of context around a change', () => {
  const lines = tc.diffLines('1\n2\n3\n4\n5\n6', '1\n2\n3\nX\n5\n6');
  assert.deepEqual(lines.map((l) => `${l.kind}:${l.text}`), ['ctx:2', 'ctx:3', 'del:4', 'add:X', 'ctx:5', 'ctx:6']);
});
