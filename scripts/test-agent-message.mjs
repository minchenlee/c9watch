import assert from 'node:assert/strict';
import { test } from 'node:test';
import { moduleUrl } from './typescript-fixture.mjs';

const { parseAgentMessage, agentMessageSenders } = await import(moduleUrl('../src/lib/agent-message.ts'));

test('a Herdr Core message names its sender by terminal name', () => {
  assert.deepEqual(parseAgentMessage('<hc from="t2b lead">[msg 081006f7 · from lead · kind request]\nplease review</hc>'), [
    { from: 'lead', address: 't2b', source: 'herdrCore', body: '[msg 081006f7 · from lead · kind request]\nplease review' }
  ]);
});

test('without a name the address is the sender; another machine keeps its host', () => {
  assert.equal(parseAgentMessage('<hc from="t14j">done</hc>')[0].from, 't14j');
  assert.deepEqual(parseAgentMessage('<hc from="box/t7 deploy">frozen</hc>')[0], {
    from: 'deploy', address: 'box/t7', source: 'herdrCore', body: 'frozen'
  });
});

test('pasted input is unwrapped, and one turn can hold several messages', () => {
  const turn =
    '\n\n<pasted_content id="1">\n<hc from="t75 tests">a</hc>\n</pasted_content id="1">\n\n\n' +
    '<pasted_content id="2">\n<hc from="t6w review">b</hc>\n</pasted_content id="2">\n';
  const parts = parseAgentMessage(turn);
  assert.deepEqual(parts.map((p) => [p.from, p.body]), [['tests', 'a'], ['review', 'b']]);
  assert.deepEqual(agentMessageSenders(parts), ['tests', 'review']);
  assert.deepEqual(agentMessageSenders(parseAgentMessage('<hc from="t1 a">x</hc><hc from="t1 a">y</hc>')), ['a']);
});

test('Claude Code teammate and cross-session messages', () => {
  assert.deepEqual(parseAgentMessage('<teammate-message teammate_id="reviewer" color="blue" summary="done">ok</teammate-message>'), [
    { from: 'reviewer', source: 'teammate', body: 'ok' }
  ]);
  assert.equal(
    parseAgentMessage('<cross-session-message from="x" from-session="local_abc" hop-chain="h" from-name="other">hey</cross-session-message>')[0].from,
    'other'
  );
  assert.equal(parseAgentMessage('<cross-session-message from-session="local_abc">hey</cross-session-message>')[0].from, 'local_abc');
});

test('a turn a person wrote, or wrote part of, is theirs', () => {
  for (const content of [
    '',
    null,
    'Add OAuth2 login',
    'the tag looks like <hc from="tN name">text</hc>',
    'see this: <hc from="t7 review">done</hc>',
    '<hc from="t7 review">done</hc> and then do the rest',
    '<hc from="review">no address</hc>',
    '<hc from="t7 review">never closed',
    '<teammate-message>no sender</teammate-message>',
    '<system-reminder>x</system-reminder>',
    '<hcx from="t7 a">x</hcx>'
  ]) {
    assert.equal(parseAgentMessage(content), null, String(content));
  }
});
