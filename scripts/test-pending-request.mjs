import assert from 'node:assert/strict';
import { test } from 'node:test';
import { createModuleLoader } from './typescript-fixture.mjs';

const { load } = createModuleLoader();
await load('$lib/types', '../src/lib/types.ts');
await load('./status-utils', '../src/lib/status-utils.ts');
await load('./provider', '../src/lib/provider.ts');
await load('./cost-semantics', '../src/lib/cost-semantics.ts');
await load('./cost-utils', '../src/lib/cost-utils.ts');
await load('./time-utils', '../src/lib/time-utils.ts');
await load('./activity-utils', '../src/lib/activity-utils.ts');
await load('./timeline', '../src/lib/timeline.ts');
await load('./tool-calls', '../src/lib/tool-calls.ts');
const { pendingRequest } = await load('./pending-request', '../src/lib/pending-request.ts');
await load('./text-search', '../src/lib/text-search.ts');
await load('./project-group', '../src/lib/project-group.ts');
await load('./session-utils', '../src/lib/session-utils.ts');
const { sessionMatches } = await load('./session-search', '../src/lib/session-search.ts');

const waiting = (pendingToolName, pendingToolInput, more = {}) => ({
  id: 'abc', status: 'NeedsAttention', modified: '2026-12-22T00:00:00Z', projectPath: '/work/app', sessionName: 'app',
  pendingToolName, pendingToolInput, ...more
});

test('a command is quoted whole, cd included', () => {
  const request = pendingRequest(waiting('Bash', { command: 'cd /elsewhere &&\n  rm -rf build' }));
  assert.equal(request.kind, 'approval');
  assert.equal(request.line, 'cd /elsewhere && rm -rf build');
  assert.equal(request.message.toolCall.kind, 'command');
});

test('an edit names its file, relative to the project', () => {
  const request = pendingRequest(waiting('Edit', { file_path: '/work/app/src/a.ts', old_string: 'a', new_string: 'b' }));
  assert.equal(request.line, 'src/a.ts');
});

test('a question gives its text and options', () => {
  const request = pendingRequest(waiting('AskUserQuestion', {
    questions: [{ header: 'Store', question: 'Redis or memory?', multiSelect: true, options: [{ label: 'Redis', description: 'Shared' }, 'Memory', { label: '' }] }]
  }));
  assert.equal(request.kind, 'question');
  assert.equal(request.line, 'Redis or memory?');
  assert.deepEqual(request.questions[0].options, [{ label: 'Redis', description: 'Shared' }, { label: 'Memory', description: '' }]);
  assert.equal(request.questions[0].multiple, true);
});

test('nothing to quote is null, and malformed input never throws', () => {
  assert.equal(pendingRequest(waiting('Bash', undefined)), null);
  assert.equal(pendingRequest(waiting('Bash', { command: 'ls' }, { status: 'Working' })), null);
  assert.equal(pendingRequest(waiting(null, { command: 'ls' })), null);
  for (const input of ['text', 7, [], { questions: 'x' }, { questions: [null, 3] }]) {
    assert.equal(pendingRequest(waiting('AskUserQuestion', input)), null);
  }
  for (const input of [{ command: 5 }, { file_path: {} }, { x: null }]) {
    for (const tool of ['Bash', 'Edit', 'Write', 'mcp__a__b', 'Other']) pendingRequest(waiting(tool, input));
  }
});

test('the Monitor find box looks at the title, project, branch and request', () => {
  const session = waiting('Bash', { command: 'npm install ioredis' }, { customTitle: 'Rate limiter', gitBranch: 'feat/limits', provider: 'claudeCode' });
  for (const query of ['', 'rate', 'IOREDIS', 'app limits', 'claude rate', 'abc']) assert.equal(sessionMatches(session, query), true, query);
  assert.equal(sessionMatches(session, 'rate postgres'), false);
});
