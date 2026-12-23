// Demo and visual-test conversations carry, by hand, the fields the core
// reads from tool rows and agent messages (`toolCall`, `toolResult`,
// `sentBy`). This test writes them, with their rows, to
// src-tauri/core/tests/fixtures/demo-tool-rows.json, and the core test
// `demo_rows_carry_what_the_core_reads` checks each field against what the
// core reads from the same rows. `UPDATE_GOLDEN=1` writes the file again.
import assert from 'node:assert/strict';
import { readFileSync, writeFileSync } from 'node:fs';
import { test } from 'node:test';
import ts from 'typescript';
import { dataUrl, jsonModuleUrl } from './typescript-fixture.mjs';

// Like typescript-fixture's loader, without its unresolved-import check:
// the demo review data holds source code (with imports) in strings.
const urls = {};
async function load(path, aliases = []) {
  const fileUrl = new URL(path, import.meta.url);
  let code = ts.transpileModule(readFileSync(fileUrl, 'utf8'), {
    compilerOptions: { target: ts.ScriptTarget.ES2022, module: ts.ModuleKind.ES2022 }
  }).outputText;
  for (const [specifier, url] of Object.entries(urls)) code = code.replaceAll(`from '${specifier}'`, `from '${url}'`);
  code = code.replace(/from '(\.[^']*\.json)'/g, (_, specifier) => `from '${jsonModuleUrl(specifier, fileUrl)}'`);
  const url = dataUrl(code);
  for (const alias of aliases) urls[alias] = url;
  return import(url);
}

await load('../src/lib/types.ts', ['$lib/types', '../../types', '../../../../src/lib/types', './types']);
await load('../src/lib/status-utils.ts', ['../../status-utils']);
await load('../src/lib/diff-hunks.ts', ['../../diff-hunks']);
await load('../src/lib/review-text.ts', ['../../review-text']);
await load('../src/lib/data/demo/tool-rows.ts', ['./tool-rows', '../../../../src/lib/data/demo/tool-rows']);
const demo = await load('../src/lib/data/demo/data.ts');
const review = await load('../src/lib/data/demo/review.ts');
const fixtures = await load('../tests/visual/classic/fixtures/index.ts', ['./index']);
const activity = await load('../tests/visual/classic/fixtures/activity.ts');
const agents = await load('../tests/visual/classic/fixtures/agent-messages.ts');

const KEPT = ['messageType', 'content', 'toolUseId', 'isError', 'toolCall', 'toolResult', 'sentBy'];

function rows(conversation) {
  return conversation.messages.map((message) => Object.fromEntries(KEPT.filter((k) => message[k] !== undefined).map((k) => [k, message[k]])));
}

function dump() {
  const out = {};
  for (const [id, conversation] of Object.entries(demo.demoConversations)) out[`demo/${id}`] = rows(conversation);
  for (const { sessionId } of review.getDemoReviewQueue().toReview) out[`review/${sessionId}`] = rows(review.getDemoReviewConversation(sessionId));
  for (const [id, conversation] of Object.entries(fixtures.conversations)) out[`fixtures/${id}`] = rows(conversation);
  for (const [id, conversation] of Object.entries(activity.activityConversations)) out[`activity/${id}`] = rows(conversation);
  out['agent-messages'] = rows(agents.agentMessagesConversation);
  return Object.fromEntries(Object.entries(out).sort(([a], [b]) => a.localeCompare(b)));
}

const dumped = dump();

test('the demo and fixture rows file is current', () => {
  const file = new URL('../src-tauri/core/tests/fixtures/demo-tool-rows.json', import.meta.url);
  const text = `${JSON.stringify(dumped, null, 2)}\n`;
  if (process.env.UPDATE_GOLDEN) writeFileSync(file, text);
  assert.equal(readFileSync(file, 'utf8'), text, 'run with UPDATE_GOLDEN=1');
});

test('every tool row and agent message carries the core\'s fields', () => {
  for (const [name, list] of Object.entries(dumped)) {
    for (const row of list) {
      if (row.messageType === 'ToolUse') assert.ok(row.toolCall, `${name}: ${row.content}`);
      if (row.messageType === 'ToolResult') assert.ok(row.toolResult, `${name}: ${row.content}`);
    }
  }
});
