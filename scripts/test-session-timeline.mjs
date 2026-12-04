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
  const scale = tl.buildTimelineScale(events, 1000);
  const [waitTrack] = tl.layoutTimelineTracks(events, scale, ['wait']);
  assert.equal(waitTrack.events.length, 1);
  assert.ok(waitTrack.events[0].width > 0);
});

test('events without a duration are points: no end, no duration, a label-wide clip', () => {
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
  assert.equal(byType(map([{ kind: 'fileEdit', timestamp: at(3), op: 'write', path: 'b', status: 'pending' }], { live: true }), 'fileEdit')[0].status, 'running');

  const scale = tl.buildTimelineScale(events, 1000);
  for (const track of tl.layoutTimelineTracks(events, scale, tl.TIMELINE_CATEGORIES)) {
    for (const clip of track.events) {
      assert.ok(clip.width >= 36, `${clip.eventType} has a label-wide clip`);
      assert.ok(clip.x >= 0 && clip.x + clip.width <= scale.width + 1e-6, `${clip.eventType} fits the canvas`);
    }
  }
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

test('a very long session maps quickly, in order, with bounded canvas width', () => {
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
  const width = tl.timelineBaseWidth(events.length);
  assert.equal(width, 2600);
  const scale = tl.buildTimelineScale(events, width);
  assert.ok(Number.isFinite(scale.effectiveDurationMs) && scale.effectiveDurationMs > 0);
  // Waits cover the gaps between turns: compressed, never labelled idle.
  assert.equal(scale.gaps.length, 0);
  const tracks = tl.layoutTimelineTracks(events, scale, tl.TIMELINE_CATEGORIES);
  assert.deepEqual(tracks.map((track) => track.category), ['conversation', 'command', 'file', 'wait']);
  assert.ok(tracks.every((track) => track.events.every((clip) => clip.x >= 0 && clip.x <= width)));
});

test('a long gap outside any span is labelled idle; inside a turn it is not', () => {
  const idle = map([
    { kind: 'prompt', timestamp: at(0) },
    { kind: 'turnEnd', timestamp: at(10) },
    { kind: 'prompt', timestamp: at(610) },
    { kind: 'turnEnd', timestamp: at(620) }
  ]);
  assert.deepEqual(tl.buildTimelineScale(idle, 1000).gaps.map((gap) => gap.label), ['+10m idle']);
  const busy = map([
    { kind: 'prompt', timestamp: at(0) },
    { kind: 'command', timestamp: at(5), tool: 'Bash', command: 'a' },
    { kind: 'command', timestamp: at(605), tool: 'Bash', command: 'b' },
    { kind: 'turnEnd', timestamp: at(610) }
  ]);
  assert.deepEqual(tl.buildTimelineScale(busy, 1000).gaps, []);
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
