import assert from 'node:assert/strict';
import { test } from 'node:test';
import { createModuleLoader } from './typescript-fixture.mjs';

const { load } = createModuleLoader();
const { SessionStatus } = await load('$lib/types', '../src/lib/types.ts');
const utils = await load('./status-utils', '../src/lib/status-utils.ts');

test('session status color per status', () => {
  assert.equal(utils.getSessionStatusColor(SessionStatus.Working), 'var(--status-working)');
  assert.equal(utils.getSessionStatusColor(SessionStatus.NeedsAttention), 'var(--status-permission)');
  assert.equal(utils.getSessionStatusColor(SessionStatus.WaitingForInput), 'var(--status-input)');
  assert.equal(utils.getSessionStatusColor(SessionStatus.Connecting), 'var(--status-working)');
  assert.equal(utils.getSessionStatusColor('Bogus'), 'var(--status-working)');
});

test('session status label per status', () => {
  assert.equal(utils.getSessionStatusLabel(SessionStatus.Working), 'Working');
  assert.equal(utils.getSessionStatusLabel(SessionStatus.NeedsAttention, 'Bash'), 'Approval Required');
  assert.equal(utils.getSessionStatusLabel(SessionStatus.NeedsAttention, null), 'Approval Required');
  assert.equal(utils.getSessionStatusLabel(SessionStatus.WaitingForInput), 'Ready');
  assert.equal(utils.getSessionStatusLabel(SessionStatus.Connecting), 'Connecting');
  assert.equal(utils.getSessionStatusLabel('Bogus'), 'Unknown');
});

test('question tools read as Waiting for Response', () => {
  assert.equal(utils.getSessionStatusLabel(SessionStatus.NeedsAttention, 'Question'), 'Waiting for Response');
  assert.equal(utils.getSessionStatusLabel(SessionStatus.NeedsAttention, 'AskUserQuestion'), 'Waiting for Response');
  assert.equal(utils.getSessionStatusLabel(SessionStatus.Working, 'AskUserQuestion'), 'Working');
});

test('isQuestionTool matches only the question names', () => {
  assert.equal(utils.isQuestionTool('Question'), true);
  assert.equal(utils.isQuestionTool('AskUserQuestion'), true);
  assert.equal(utils.isQuestionTool('ask'), true);
  assert.equal(utils.isQuestionTool('ask_question'), true);
  assert.equal(utils.isQuestionTool('Bash'), false);
  assert.equal(utils.isQuestionTool('question'), false);
  assert.equal(utils.isQuestionTool(null), false);
  assert.equal(utils.isQuestionTool(undefined), false);
});

test('status text colour: only the working purple changes, to its readable step', () => {
  assert.equal(utils.statusTextColor('var(--status-working)'), 'var(--status-working-text)');
  assert.equal(utils.statusTextColor('var(--status-permission)'), 'var(--status-permission)');
  assert.equal(utils.statusTextColor('var(--text-muted)'), 'var(--text-muted)');
});
