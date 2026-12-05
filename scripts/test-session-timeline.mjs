// The horizontal session timeline: the mapping from the activity contract
// (`timelineFromActivity`), its scale, layout and inspector model.
process.env.TZ = 'UTC';

import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import { createModuleLoader } from './typescript-fixture.mjs';

const { load } = createModuleLoader();
await load('./provider', '../src/lib/provider.ts');
await load('./cost-semantics', '../src/lib/cost-semantics.ts');
await load('./cost-utils', '../src/lib/cost-utils.ts');
await load('./time-utils', '../src/lib/time-utils.ts');
const utils = await load('./activity-utils', '../src/lib/activity-utils.ts');
const tl = await load('./timeline', '../src/lib/timeline.ts');
const li = await load('./timeline-list', '../src/lib/timeline-list.ts');

const sample = JSON.parse(
  readFileSync(new URL('../src/lib/data/samples/activity-timeline.sample.json', import.meta.url), 'utf8')
);

const T0 = Date.parse('2026-01-01T00:00:00.000Z');
const at = (seconds) => new Date(T0 + seconds * 1000).toISOString();
const activity = (events, extra = {}) => ({
  schema: 1,
  sessionKey: 'claudeCode:test',
  sessionId: 'test',
  provider: 'claudeCode',
  projectPath: '/p',
  summary: { turns: 0, filesChanged: [], fileEdits: 0, commands: 0, subagents: 0, waits: 0, waitMs: 0, activeMs: 0 },
  events: events.map((event, seq) => ({ seq, ...event })),
  ...extra
});
const map = (events, options) => tl.timelineFromActivity(activity(events), options).events;
const byType = (events, type) => events.filter((event) => event.eventType === type);

test('the sample maps to turns, commands, files, a subagent and waits', () => {
  const { sessionKey, events } = tl.timelineFromActivity(sample);
  assert.equal(sessionKey, sample.sessionKey);
  assert.deepEqual(
    events.map((event) => [event.eventType, event.timestamp.slice(11, 19)]),
    [
      ['turn', '00:00:01'],
      ['command', '00:00:05'],
      ['fileEdit', '00:00:20'],
      ['subagent', '00:00:30'],
      ['fileEdit', '00:01:20'],
      ['fileEdit', '00:01:25'],
      ['fileEdit', '00:01:30'],
      ['wait', '00:02:00'],
      ['turn', '00:03:00'],
      ['wait', '00:03:20'],
      ['command', '00:04:00']
    ]
  );
  assert.equal(new Set(events.map((event) => event.id)).size, events.length, 'ids are unique');

  const [turn1, turn2] = byType(events, 'turn');
  assert.deepEqual([turn1.title, turn1.endTimestamp, turn1.durationMs, turn1.status], ['Turn 1', '2026-01-01T00:02:00.000Z', 119000, 'neutral']);
  assert.deepEqual([turn2.title, turn2.endTimestamp, turn2.durationMs], ['Turn 2', '2026-01-01T00:05:00.000Z', 120000]);
  // The turn's text is the activity panel's row for its turn end, with the cost.
  assert.equal(turn2.detail, `Turn ended · ${utils.formatActivityDuration(120000)} · $0.01`);

  const [first, check] = byType(events, 'command');
  assert.deepEqual([first.title, first.endTimestamp, first.status, first.toolName], ['cargo test --workspace', undefined, 'neutral', 'Bash']);
  assert.deepEqual([check.title, check.endTimestamp, check.durationMs, check.status, check.turn], ['npm run check', '2026-01-01T00:04:12.000Z', 12000, 'error', 2]);

  const files = byType(events, 'fileEdit');
  assert.deepEqual(files.map((event) => event.title), ['src/b.rs', 'src/a.rs', 'src/a.rs', 'src/denied.rs']);
  assert.deepEqual(files.map((event) => event.status), ['success', 'success', 'success', 'error']);
  assert.ok(files.every((event) => event.endTimestamp === undefined && event.inferred));
  assert.deepEqual(files[0].files, ['/Users/dev/sample-project/src/b.rs']);

  const [subagent] = byType(events, 'subagent');
  assert.deepEqual(
    [subagent.title, subagent.actorLabel, subagent.endTimestamp, subagent.durationMs, subagent.status],
    ['Find the config loader', 'Explore', '2026-01-01T00:01:15.000Z', 45000, 'success']
  );

  const waits = byType(events, 'wait');
  assert.deepEqual(waits.map((event) => event.title), ['Waited for you', 'Waited on a question']);
  assert.deepEqual(waits.map((event) => event.endTimestamp), ['2026-01-01T00:03:00.000Z', '2026-01-01T00:03:50.000Z']);
  assert.deepEqual(waits.map((event) => event.category), ['wait', 'wait']);

  assert.equal(events.filter((event) => event.status === 'error').length, 2);
  // The open wait at the end (summary.waitingSince) is not an event.
  assert.ok(!events.some((event) => event.timestamp === sample.summary.waitingSince && event.category === 'wait'));
});

test('no events, no activity, and garbage give an empty timeline', () => {
  assert.deepEqual(tl.timelineFromActivity(null).events, []);
  assert.deepEqual(tl.timelineFromActivity(undefined).events, []);
  assert.deepEqual(map([]), []);
  assert.deepEqual(tl.timelineFromActivity({ events: 'nope' }).events, []);
  assert.deepEqual(
    tl.timelineFromActivity({ events: [null, 7, 'x', { kind: 'somethingNew', seq: 0, timestamp: at(1) }] }).events,
    []
  );
});

test('one open turn spans to its last event; running only while live', () => {
  const events = [
    { kind: 'prompt', timestamp: at(0) },
    { kind: 'command', timestamp: at(10), tool: 'Bash', command: 'ls', durationMs: 5000 },
    { kind: 'fileEdit', timestamp: at(12), tool: 'Edit', op: 'edit', path: '/p/a.ts' }
  ];
  const [turn] = byType(map(events), 'turn');
  assert.deepEqual([turn.title, turn.open, turn.status, turn.endTimestamp], ['Turn 1', true, 'neutral', at(15)]);
  assert.equal(tl.inspectTimelineEvent(turn).durationMs, null, 'an open turn claims no duration');

  const [liveTurn] = byType(map(events, { live: true }), 'turn');
  assert.equal(liveTurn.status, 'running');

  // A prompt alone: an open point.
  const [alone] = map([{ kind: 'prompt', timestamp: at(0) }], { live: true });
  assert.deepEqual([alone.open, alone.endTimestamp, alone.status], [true, undefined, 'running']);

  // Only the last open turn can run: an earlier one was followed by a prompt.
  const two = byType(map([{ kind: 'prompt', timestamp: at(0) }, { kind: 'prompt', timestamp: at(5) }], { live: true }), 'turn');
  assert.deepEqual(two.map((event) => event.status), ['neutral', 'running']);
});

test('an aborted turn is interrupted, with the panel wording', () => {
  const [turn] = map([
    { kind: 'prompt', timestamp: at(0) },
    { kind: 'turnEnd', timestamp: at(30), durationMs: 30000, aborted: true }
  ]);
  assert.equal(turn.status, 'interrupted');
  assert.ok(turn.detail.startsWith('Turn interrupted'));
  assert.equal(turn.endTimestamp, at(30));
  const model = tl.inspectTimelineEvent(turn);
  assert.deepEqual([model.kindLabel, model.hierarchy, model.durationMs], ['TURN', 'Turn 1', 30000]);
  assert.ok(model.contentText.startsWith('Turn interrupted'));
});

test('a wait spanning into the next turn keeps its own span', () => {
  const events = map([
    { kind: 'prompt', timestamp: at(0) },
    { kind: 'turnEnd', timestamp: at(10) },
    { kind: 'wait', reason: 'input', timestamp: at(10), durationMs: 30000, endedAt: at(40) },
    { kind: 'prompt', timestamp: at(30) },
    { kind: 'turnEnd', timestamp: at(50) }
  ]);
  const [wait] = byType(events, 'wait');
  assert.deepEqual([wait.timestamp, wait.endTimestamp, wait.durationMs, wait.turn], [at(10), at(40), 30000, 1]);
  const turns = byType(events, 'turn');
  assert.deepEqual(turns.map((event) => [event.timestamp, event.endTimestamp]), [[at(0), at(10)], [at(30), at(50)]]);
  // A turn end without a duration: the segment is prompt → turn end.
  assert.equal(tl.inspectTimelineEvent(turns[1]).durationMs, 20000);
});

test('events without a duration are points: no end, no duration', () => {
  const events = map([
    { kind: 'prompt', timestamp: at(0) },
    { kind: 'command', timestamp: at(1), tool: 'Bash' },
    { kind: 'subagent', timestamp: at(2), agentType: 'Explore' },
    { kind: 'fileEdit', timestamp: at(3), tool: 'Write', op: 'write', path: '/p/b.ts', status: 'pending' }
  ]);
  for (const event of events.filter((item) => item.eventType !== 'turn')) {
    assert.equal(event.endTimestamp, undefined, event.eventType);
    assert.equal(event.durationMs, undefined, event.eventType);
    assert.equal(tl.inspectTimelineEvent(event).durationMs, null, event.eventType);
  }
  const [command] = byType(events, 'command');
  assert.equal(command.title, tl.COMMAND_NOT_RECORDED);
  assert.equal(byType(events, 'subagent')[0].title, 'Explore');
  assert.equal(byType(events, 'fileEdit')[0].status, 'pending');
  assert.equal(byType(map([{ kind: 'prompt', timestamp: at(0) }, { kind: 'fileEdit', timestamp: at(3), op: 'write', path: 'b', status: 'pending' }], { live: true }), 'fileEdit')[0].status, 'running');

  // The list gives each a row with no duration.
  const rows = li.buildTimelineList(events).blocks[0].rows;
  assert.ok(rows.every((row) => row.durationMs === undefined));
});

test('an execution record ends at its time; a script call site is an inferred point', () => {
  const [execution, callSite] = map([
    { kind: 'command', timestamp: at(20), tool: 'CommandExecution', durationMs: 4000, status: 'ok', recordedAs: 'execution' },
    { kind: 'command', timestamp: at(30), tool: 'exec_command', command: 'make', recordedAs: 'scriptCallSite' }
  ]);
  assert.deepEqual([execution.timestamp, execution.endTimestamp, execution.status], [at(16), at(20), 'success']);
  assert.deepEqual([callSite.status, callSite.inferred, callSite.endTimestamp], ['neutral', true, undefined]);
  const truncated = map([{ kind: 'command', timestamp: at(1), tool: 'Bash', command: 'echo a', truncated: true }])[0];
  assert.equal(truncated.title, 'echo a…');
});

test('a turn end without a prompt is a segment of its duration, or a point', () => {
  const [withDuration, point] = map([
    { kind: 'turnEnd', timestamp: at(60), durationMs: 20000 },
    { kind: 'turnEnd', timestamp: at(90), aborted: true }
  ]);
  assert.deepEqual([withDuration.timestamp, withDuration.endTimestamp, withDuration.title, withDuration.turn], [at(40), at(60), 'Turn ended', 0]);
  assert.deepEqual([point.endTimestamp, point.title, point.status], [undefined, 'Turn interrupted', 'interrupted']);
  assert.equal(tl.inspectTimelineEvent(withDuration).hierarchy, 'Session › Turn');
});

test('out-of-order timestamps: sorted by time, an end before its start is no end', () => {
  const events = map([
    { kind: 'prompt', timestamp: at(100) },
    { kind: 'command', timestamp: at(50), tool: 'Bash', command: 'early' },
    { kind: 'subagent', timestamp: at(120), endedAt: at(110), description: 'backwards' },
    { kind: 'wait', reason: 'input', timestamp: at(130), durationMs: 1, endedAt: at(129) },
    { kind: 'fileEdit', timestamp: 'not a time', op: 'edit', path: '/p/x' },
    { kind: 'turnEnd', timestamp: at(90) }
  ]);
  assert.deepEqual(events.map((event) => event.title), ['early', 'Turn 1', 'backwards', 'Waited for you']);
  const turn = events.find((event) => event.eventType === 'turn');
  assert.equal(turn.endTimestamp, undefined);
  assert.equal(events.find((event) => event.eventType === 'subagent').endTimestamp, undefined);
  assert.equal(events.find((event) => event.eventType === 'wait').endTimestamp, undefined);
  for (let i = 1; i < events.length; i += 1) {
    assert.ok(Date.parse(events[i - 1].timestamp) <= Date.parse(events[i].timestamp));
  }
});

test('a very long session maps quickly, in order, and groups into one block per turn', () => {
  const input = [];
  for (let turn = 0; turn < 2000; turn += 1) {
    const base = turn * 600;
    input.push({ kind: 'prompt', timestamp: at(base) });
    for (let i = 0; i < 8; i += 1) {
      input.push(i % 2
        ? { kind: 'command', timestamp: at(base + 10 + i * 5), tool: 'Bash', command: `step ${i}`, durationMs: 3000, status: 'ok' }
        : { kind: 'fileEdit', timestamp: at(base + 10 + i * 5), tool: 'Edit', op: 'edit', path: `/p/f${i}.ts`, status: 'ok' });
    }
    input.push({ kind: 'turnEnd', timestamp: at(base + 100), durationMs: 100000 });
    input.push({ kind: 'wait', reason: 'input', timestamp: at(base + 100), durationMs: 500000, endedAt: at(base + 600) });
  }
  const started = performance.now();
  const events = map(input);
  const mapped = performance.now() - started;
  assert.equal(events.length, 2000 * 10);
  assert.ok(mapped < 2000, `mapping took ${mapped} ms`);
  assert.equal(new Set(events.map((event) => event.id)).size, events.length);
  for (let i = 1; i < events.length; i += 1) {
    assert.ok(Date.parse(events[i - 1].timestamp) <= Date.parse(events[i].timestamp));
  }
  const started2 = performance.now();
  const list = li.buildTimelineList(events);
  assert.ok(performance.now() - started2 < 2000);
  assert.equal(list.blocks.length, 2000);
  // Each turn's wait is the divider before the next; the last is after the list.
  assert.equal(list.blocks.filter((block) => block.waitBeforeMs === 500000).length, 1999);
  assert.equal(list.waitAfterMs, 500000);
});

test('a toolCall is a Tools clip named by its tool and target', () => {
  const events = map([
    { kind: 'toolCall', timestamp: at(0), tool: 'Read', target: '/p/src/a.ts', durationMs: 400, status: 'ok' },
    { kind: 'toolCall', timestamp: at(1), tool: 'mcp__notion__search', target: 'handoff', status: 'error' },
    { kind: 'toolCall', timestamp: at(2), tool: 'TodoWrite', status: 'pending' }
  ]);
  assert.deepEqual(events.map((event) => [event.category, event.title, event.status]), [
    ['tool', 'Read src/a.ts', 'success'],
    ['tool', 'notion · search handoff', 'error'],
    ['tool', 'TodoWrite', 'pending']
  ]);
  assert.equal(events[0].endTimestamp, new Date(T0 + 400).toISOString());
  assert.equal(events[1].endTimestamp, undefined);
});

test('a command clip leaves out a leading cd; the inspector keeps it', () => {
  assert.equal(tl.commandTitle('cd /Users/x/repo && git status'), 'git status');
  assert.equal(tl.commandTitle('cd "/a b" ; cd sub && pnpm test'), 'pnpm test');
  assert.equal(tl.commandTitle('cd /Users/x/repo'), 'cd /Users/x/repo');
  const [event] = map([{ kind: 'command', timestamp: at(0), tool: 'Bash', command: 'cd /p && ls' }]);
  assert.equal(event.title, 'ls');
  assert.equal(event.command, 'cd /p && ls');
});

test('inspector: commands and files carry a payload; schema only for known tools', () => {
  const events = tl.timelineFromActivity(sample).events;
  const command = events.find((event) => event.eventType === 'command');
  const model = tl.inspectTimelineEvent(command);
  assert.deepEqual(model.tabs, ['summary', 'payload', 'schema', 'timing']);
  assert.equal(model.payloadText, 'cargo test --workspace');
  assert.deepEqual([model.kindLabel, model.hierarchy, model.timingSource], ['COMMAND', 'Turn 1 › Command', 'Session timestamps']);

  const file = events.find((event) => event.eventType === 'fileEdit');
  const fileModel = tl.inspectTimelineEvent(file);
  assert.deepEqual(JSON.parse(fileModel.payloadText), { files: ['/Users/dev/sample-project/src/b.rs'] });
  assert.ok(fileModel.payloadTree.length > 0);
  assert.ok(fileModel.tabs.includes('schema'), 'Write is a known tool');

  const subagent = tl.inspectTimelineEvent(events.find((event) => event.eventType === 'subagent'));
  assert.deepEqual(subagent.tabs, ['summary', 'timing']);
  assert.equal(subagent.durationMs, 45000);
  assert.equal(subagent.contentText, `Subagent · Explore · ${utils.formatActivityDuration(45000)}`);
});

test('pending runs only in the last, open turn of a live session; the text follows the status', () => {
  const pendingAgent = { kind: 'subagent', agentType: 'Explore', description: 'look', status: 'pending' };
  const agentOf = (events) => byType(events, 'subagent')[0];

  // Last turn open, live: running, and the text says so.
  const live = agentOf(map([{ kind: 'prompt', timestamp: at(0) }, { ...pendingAgent, timestamp: at(1) }], { live: true }));
  assert.equal(live.status, 'running');
  assert.equal(live.detail, 'Subagent · Explore · running');

  // Same records, session not live: Pending, and no "running" anywhere.
  const notLive = agentOf(map([{ kind: 'prompt', timestamp: at(0) }, { ...pendingAgent, timestamp: at(1) }]));
  assert.equal(notLive.status, 'pending');
  assert.equal(notLive.detail, 'Subagent · Explore');

  // Before any prompt: no open turn, so never running.
  const noTurn = agentOf(map([{ ...pendingAgent, timestamp: at(1) }], { live: true }));
  assert.deepEqual([noTurn.status, noTurn.detail], ['pending', 'Subagent · Explore']);

  // A pending call in an interrupted earlier turn stays pending while a later turn runs.
  const events = map([
    { kind: 'prompt', timestamp: at(0) },
    { kind: 'command', timestamp: at(1), command: 'sleep 1000', status: 'pending' },
    { kind: 'subagent', timestamp: at(2), agentType: 'Explore', status: 'pending' },
    { kind: 'turnEnd', timestamp: at(5), aborted: true },
    { kind: 'prompt', timestamp: at(3600) },
    { kind: 'command', timestamp: at(3601), command: 'ls', status: 'pending' }
  ], { live: true });
  assert.deepEqual(
    events.map((event) => [event.title, event.status]),
    [['Turn 1', 'interrupted'], ['sleep 1000', 'pending'], ['Explore', 'pending'], ['Turn 2', 'running'], ['ls', 'running']]
  );
  assert.equal(agentOf(events).detail, 'Subagent');

  // The last turn has ended: nothing in it runs.
  const ended = map([
    { kind: 'prompt', timestamp: at(0) },
    { kind: 'command', timestamp: at(1), command: 'x', status: 'pending' },
    { kind: 'turnEnd', timestamp: at(5) }
  ], { live: true });
  assert.equal(byType(ended, 'command')[0].status, 'pending');

  // A failed subagent says so whatever the session does.
  assert.equal(agentOf(map([{ kind: 'subagent', timestamp: at(1), agentType: 'Explore', status: 'error' }])).detail, 'Subagent · failed');
});

test('a subagent ends at endedAt when given, not at its time + durationMs', () => {
  const [agent] = map([{ kind: 'subagent', timestamp: at(10), endedAt: at(70), durationMs: 5000, agentType: 'Explore' }]);
  assert.equal(agent.endTimestamp, at(70));
  assert.equal(agent.durationMs, 5000, 'the recorded duration is still shown');
  const [fallback] = map([{ kind: 'subagent', timestamp: at(10), durationMs: 5000, agentType: 'Explore' }]);
  assert.equal(fallback.endTimestamp, at(15));
});

test('a zero or negative duration is no duration', () => {
  for (const durationMs of [0, -1, -0]) {
    const events = map([
      { kind: 'command', timestamp: at(1), command: 'a', durationMs },
      { kind: 'subagent', timestamp: at(2), agentType: 'Explore', durationMs },
      { kind: 'turnEnd', timestamp: at(3), durationMs },
      { kind: 'wait', reason: 'input', timestamp: at(4), durationMs }
    ]);
    for (const event of events) {
      assert.equal(event.durationMs, undefined, `${event.eventType} ${durationMs}`);
      assert.equal(event.endTimestamp, undefined, `${event.eventType} ${durationMs}`);
    }
  }
});

test('a turn whose end precedes its start keeps no duration', () => {
  const [turn] = map([
    { kind: 'prompt', timestamp: at(10) },
    { kind: 'turnEnd', timestamp: at(5), durationMs: 3000 }
  ]);
  assert.deepEqual([turn.endTimestamp, turn.durationMs], [undefined, undefined]);
  assert.equal(tl.inspectTimelineEvent(turn).durationMs, null);
});

test('huge durations do not throw: the end counts as missing', () => {
  for (const durationMs of [1e16, 9e15, Number.MAX_VALUE]) {
    const events = map([
      { kind: 'prompt', timestamp: at(0) },
      { kind: 'command', timestamp: at(1), durationMs, command: 'x' },
      { kind: 'command', timestamp: at(2), durationMs, recordedAs: 'execution' },
      { kind: 'subagent', timestamp: at(3), durationMs, agentType: 'Explore' },
      { kind: 'wait', reason: 'input', timestamp: at(4), durationMs },
      { kind: 'turnEnd', timestamp: at(5), durationMs }
    ]);
    assert.equal(events.length, 5);
    for (const event of events.filter((item) => item.eventType === 'command' || item.eventType === 'subagent')) {
      assert.deepEqual([event.endTimestamp, event.durationMs], [undefined, undefined], `${event.eventType} ${durationMs}`);
    }
    const lone = map([{ kind: 'turnEnd', timestamp: at(5), durationMs }])[0];
    assert.deepEqual([lone.timestamp, lone.endTimestamp, lone.durationMs], [at(5), undefined, undefined]);
    exerciseEverything(events);
  }
  // Times at the very edge of what a Date holds.
  const edge = map([
    { kind: 'command', timestamp: '+275760-09-13T00:00:00.000Z', durationMs: 1, command: 'late' },
    { kind: 'command', timestamp: '-271821-04-20T00:00:00.000Z', durationMs: 1, recordedAs: 'execution' }
  ]);
  assert.equal(edge.length, 2);
  exerciseEverything(edge);
});

/** Runs every helper the list runs on mapped events; throws on any error. */
function exerciseEverything(events) {
  for (const merge of [true, false]) {
    const list = li.buildTimelineList(events, new Map(events.map((event) => [event.timestamp, 'prompt'])), merge);
    for (const block of list.blocks) {
      for (const row of block.rows) {
        const bar = li.rowBar(row, block);
        assert.ok(Number.isFinite(bar.left) && Number.isFinite(bar.width), 'finite bar');
      }
      tl.formatTimelineTime(block.startMs);
    }
  }
  for (const event of events) {
    const model = tl.inspectTimelineEvent(event);
    utils.formatActivityDuration(model.durationMs);
    tl.formatTimelineTime(event.timestamp);
    tl.formatTimelineTime(event.timestamp, false);
  }
}

test('fuzz: the mapping and the layout never throw on any JSON', () => {
  // A small deterministic generator, so a failure can be replayed.
  let seed = 0x9e3779b9;
  const random = () => {
    seed ^= seed << 13; seed >>>= 0;
    seed ^= seed >>> 17;
    seed ^= seed << 5; seed >>>= 0;
    return seed / 0x100000000;
  };
  const pick = (values) => values[Math.floor(random() * values.length)];
  const weird = () => pick([
    undefined, null, true, false, 0, -1, 1.5, NaN, Infinity, -Infinity, 1e16, -1e16, Number.MAX_VALUE, 2 ** 53,
    '', ' ', 'x', 'nope', '2026-13-45T99:99:99Z', '+275760-09-13T00:00:00.000Z', '-271821-04-20T00:00:00.001Z',
    at(Math.floor(random() * 100000)), at(-Math.floor(random() * 100000)), [], [1, 2], {}, { cost: 1 },
    { costAvailable: true, cost: 'x' }, { costAvailable: true, cost: 0.5 }
  ]);
  const kinds = ['prompt', 'turnEnd', 'command', 'fileEdit', 'subagent', 'wait', 'other', 7, null];
  const fields = ['timestamp', 'durationMs', 'endedAt', 'status', 'command', 'tool', 'path', 'fromPath', 'op', 'recordedAs',
    'truncated', 'agentType', 'description', 'childSessionKey', 'callId', 'reason', 'aborted', 'cost', 'seq'];
  for (let round = 0; round < 400; round += 1) {
    const events = Array.from({ length: Math.floor(random() * 30) }, () => {
      if (random() < 0.05) return weird();
      const event = { kind: pick(kinds), timestamp: random() < 0.8 ? at(Math.floor(random() * 5000)) : weird() };
      for (const field of fields) if (random() < 0.3) event[field] = weird();
      if (random() < 0.3) event.status = pick(['ok', 'error', 'pending', 'other']);
      if (random() < 0.3) event.durationMs = Math.floor(random() * 1e6);
      return event;
    });
    const input = random() < 0.1
      ? weird()
      : { sessionKey: weird(), projectPath: random() < 0.5 ? '/p' : weird(), summary: weird(), events: random() < 0.95 ? events : weird() };
    for (const live of [false, true]) {
      let mapped;
      try {
        mapped = tl.timelineFromActivity(input, { live }).events;
        exerciseEverything(mapped);
      } catch (error) {
        assert.fail(`round ${round}: ${error.stack}\n${JSON.stringify(input)}`);
      }
      for (const event of mapped) {
        assert.equal(typeof event.timestamp, 'string');
        assert.equal(typeof event.title, 'string');
        assert.equal(typeof event.detail, 'string');
        if (event.status === 'running') assert.ok(live, 'never running unless live');
      }
    }
  }
});

test('times: en-US clock', () => {
  assert.equal(tl.formatTimelineTime(at(3723)), '01:02:03 AM');
  assert.equal(tl.formatTimelineTime(at(3723), false), '01:02 AM');
  assert.equal(tl.formatTimelineTime(T0 + 13 * 3600_000, false), '01:00 PM');
  assert.equal(tl.formatTimelineTime('nope'), '—');
  assert.equal(tl.formatTimelineTime(1e17), '—');

});

test('one duration formatter in the inspector and the content text', () => {
  const inspector = readFileSync(new URL('../src/lib/components/TimelineEventInspector.svelte', import.meta.url), 'utf8');
  assert.ok(inspector.includes('formatActivityDuration('), 'the inspector uses formatActivityDuration');
  assert.ok(!inspector.includes('formatDurationMs'), 'not a second formatter');
  // The two disagree past an hour; the content text uses the activity one.
  const [agent] = map([{ kind: 'subagent', timestamp: at(0), durationMs: 3_600_000, agentType: 'Explore', description: 'd' }]);
  assert.equal(agent.detail, 'Subagent · Explore · 1h 0m');
});

test('tool descriptions only for recorded tools, and correct', () => {
  const schemaOf = (tool) => tl.inspectTimelineEvent({ ...map([{ kind: 'command', timestamp: at(0), command: 'x' }])[0], toolName: tool }).schema;
  assert.equal(schemaOf('Bash').description, 'Execute a shell command and return stdout/stderr.');
  assert.ok(!/fresh shell/i.test(schemaOf('exec_command').description));
  for (const tool of ['Edit', 'apply_patch']) assert.match(schemaOf(tool).description, /add and delete files/);
  for (const tool of ['Read', 'Glob', 'Grep']) assert.equal(schemaOf(tool), null, tool);
});

test('counts are plural only when not one', () => {
  assert.equal(tl.countLabel(1, 'error', 'errors'), '1 error');
  assert.equal(tl.countLabel(0, 'event', 'events'), '0 events');
  assert.equal(tl.countLabel(2, 'message', 'messages'), '2 messages');
});

// ── List view (`timeline-list.ts`) ──────────────────────────────────────

test('the list: one block per turn, input waits as dividers, question waits as rows', () => {
  const list = li.buildTimelineList(tl.timelineFromActivity(sample).events);
  assert.deepEqual(list.blocks.map((block) => [block.id, block.callCount, block.errorCount, block.waitBeforeMs]), [
    ['turn-1', 6, 1, undefined],
    ['turn-2', 1, 1, 60000]
  ]);
  assert.deepEqual(list.blocks[1].rows.map((row) => row.tag), ['WAIT', 'BASH']);
});

test('runs of the same tool merge; failures, edits and subagents never do', () => {
  const events = map([
    { kind: 'prompt', timestamp: at(0) },
    { kind: 'toolCall', timestamp: at(1), tool: 'Read', target: '/p/a.ts', durationMs: 100, status: 'ok' },
    { kind: 'toolCall', timestamp: at(2), tool: 'Read', target: '/p/b.ts', durationMs: 200, status: 'ok' },
    { kind: 'toolCall', timestamp: at(3), tool: 'Read', target: '/p/c.ts', durationMs: 50, status: 'error' },
    { kind: 'command', timestamp: at(4), tool: 'Bash', command: 'cd /p && git status', durationMs: 100, status: 'ok' },
    { kind: 'command', timestamp: at(5), tool: 'Bash', command: 'git diff', durationMs: 100, status: 'ok' },
    { kind: 'fileEdit', timestamp: at(6), tool: 'Edit', op: 'edit', path: '/p/a.ts', status: 'ok' },
    { kind: 'fileEdit', timestamp: at(7), tool: 'Edit', op: 'edit', path: '/p/b.ts', status: 'ok' },
    { kind: 'turnEnd', timestamp: at(10), durationMs: 10000 }
  ]);
  const [block] = li.buildTimelineList(events).blocks;
  assert.deepEqual(block.rows.map((row) => [row.tag, row.label, row.events.length, row.durationMs]), [
    ['READ', 'Read ×2', 2, 300],
    ['READ', 'Read c.ts', 1, 50],
    ['BASH', 'git status · git diff', 2, 200],
    ['EDIT', 'a.ts', 1, undefined],
    ['EDIT', 'b.ts', 1, undefined]
  ]);
  assert.equal(block.rows[0].more, 'a.ts, b.ts');
  // Unmerged, every call is a row.
  assert.equal(li.buildTimelineList(events, null, false).blocks[0].rows.length, 7);
});

test('a turn heading is the first line of its prompt, matched by time', () => {
  const events = map([
    { kind: 'prompt', timestamp: at(0) },
    { kind: 'turnEnd', timestamp: at(5), durationMs: 5000 },
    { kind: 'prompt', timestamp: at(9) }
  ]);
  const prompts = new Map([[at(0), '<system-reminder>x</system-reminder>\n\n  Fix the export button\nmore']]);
  const list = li.buildTimelineList(events, prompts);
  assert.deepEqual(list.blocks.map((block) => block.prompt), ['Fix the export button', null]);
  assert.equal(li.promptLine('a'.repeat(200)).length, 160);
});

test('a wait after the last turn is kept apart', () => {
  const events = map([
    { kind: 'prompt', timestamp: at(0) },
    { kind: 'turnEnd', timestamp: at(5), durationMs: 5000 },
    { kind: 'wait', reason: 'input', timestamp: at(5), durationMs: 60000, endedAt: at(65) }
  ]);
  const list = li.buildTimelineList(events);
  assert.equal(list.waitAfterMs, 60000);
  assert.equal(list.waitMs, 60000);
  assert.equal(list.activeMs, 5000);
});
