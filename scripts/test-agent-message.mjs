// Agent messages in a conversation: the core reads who sent a user turn
// (`session::sent_by`, tested there); the app only picks the parts up.
import assert from 'node:assert/strict';
import { test } from 'node:test';
import { moduleUrl } from './typescript-fixture.mjs';

const { agentMessageParts, agentMessageSenders } = await import(moduleUrl('../src/lib/agent-message.ts'));

const part = (from, body) => ({ from, source: 'herdrCore', address: 't1', body });

test('a user turn with sentBy is an agent message; anything else is not', () => {
  const parts = [part('tests', 'a'), part('review', 'b')];
  assert.deepEqual(agentMessageParts({ messageType: 'User', sentBy: parts }), parts);
  for (const message of [
    { messageType: 'User' },
    { messageType: 'User', sentBy: [] },
    { messageType: 'Assistant', sentBy: parts },
    null,
    undefined
  ]) assert.equal(agentMessageParts(message), null, JSON.stringify(message));
});

test('each sender once, in order', () => {
  assert.deepEqual(agentMessageSenders([part('tests', 'a'), part('review', 'b'), part('tests', 'c')]), ['tests', 'review']);
});
