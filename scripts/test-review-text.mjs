import assert from 'node:assert/strict';
import { test } from 'node:test';
import { createModuleLoader } from './typescript-fixture.mjs';

const { load } = createModuleLoader();
await load('./types', '../src/lib/types.ts');
const { bySubagent, commandFailed, commandNote, commandTone, failedHow, lastRunText, missingAfter, noteGroups, verdictParts, withResults } = await load('./review-text', '../src/lib/review-text.ts');

const command = (more) => ({ seq: 1, timestamp: '2026-01-01T00:00:00Z', command: 'npm test', status: 'ok', ...more });
const run = (more) => command({ check: 'test', ...more });

test('a run whose own exit status is 0 can have failed', () => {
  const piped = run({ command: 'npm test | tail', exitCode: 0, result: 'failed' });
  assert.equal(commandFailed(piped), true);
  assert.equal(commandNote(piped), 'failed');
  assert.equal(commandTone(piped), 'bad');
  assert.equal(commandNote({ ...piped, laterPassed: true }), 'failed, later passed');
  assert.equal(commandTone({ ...piped, laterPassed: true }), null);
  assert.equal(commandNote(run({ status: 'error', exitCode: 2, result: 'failed' })), 'exit 2');
  assert.equal(failedHow({ exitCode: 0 }), 'failed');
  assert.equal(failedHow({}), 'failed');
  assert.equal(failedHow({ exitCode: 101 }), 'exited 101');
  assert.equal(missingAfter({ title: 'Claimed success after a failing test run' }), 'no passing test run after');
  assert.equal(missingAfter({ title: 'Ended after a failing check' }), 'no passing check after');
  assert.equal(missingAfter({ title: 'A failing test run was not run again' }), 'not run again');
  assert.equal(missingAfter({ title: 'A failing test run was not run again on the work' }), 'not run again on the work');
  assert.equal(missingAfter({ title: 'Ended after a failing check' }), 'no passing check after');
});

test('passed is for runs, ok for other commands', () => {
  assert.equal(commandNote(run({ result: 'passed' })), 'passed');
  assert.equal(commandNote(command()), 'ok');
  assert.equal(commandNote(command({ status: 'pending' })), 'no result');
  assert.equal(commandNote(command({ risk: 'rewritesOwnHistory' })), 'rewrites own commits');
});

test('an unknown result says why when asked, and no test is not an unknown result', () => {
  const unknown = run({ result: 'unknown', unknownBecause: 'piped' });
  assert.equal(commandNote(unknown), 'result unknown');
  assert.equal(commandNote(unknown, true), 'result unknown (piped)');
  assert.equal(commandTone(unknown), 'warn');
  assert.equal(commandNote(run({ result: 'unknown' }), true), 'result unknown');
  for (const why of ['no test ran', 'did not start', 'did not run']) {
    assert.equal(commandNote(run({ status: 'error', result: 'unknown', unknownBecause: why })), why);
  }
});

test('the timeline does not call a run a success that the card does not', () => {
  const event = (seq, status = 'success') => ({ id: `activity-${seq}`, status });
  const commands = [run({ seq: 1, result: 'failed' }), run({ seq: 2, result: 'passed' }), run({ seq: 3, result: 'unknown' }), command({ seq: 4 }), run({ seq: 5, status: 'error', result: 'unknown' })];
  const events = [event(1), event(2), event(3), event(4), event(5, 'error'), { id: 'turn-1', status: 'neutral' }];
  assert.deepEqual(withResults(events, commands).map((e) => e.status), ['error', 'success', 'neutral', 'success', 'error', 'neutral']);
  assert.equal(events[0].status, 'success');
});

test('the sentence of the card quotes commands as code and does not repeat its label', () => {
  const parts = (text) => verdictParts(text).map(({ text, code }) => (code ? { code: text } : text));
  assert.deepEqual(parts('No flags. The last test run passed, but `git pull` ran after it and may have changed files.'), [
    'The last test run passed, but ', { code: 'git pull' }, ' ran after it and may have changed files.'
  ]);
  assert.deepEqual(parts('No flags. The last test run passed after the last code edit.'), ['The last test run passed after the last code edit.']);
  assert.deepEqual(parts('No flags.'), ['No flags.']);
  assert.deepEqual(parts('`npm test` was not run again.'), [{ code: 'npm test' }, ' was not run again.']);
});

test('what a subagent ran does not decide how the timeline shows the subagent', () => {
  const subagent = 'Fix the parser';
  // They have the `seq` of the event that shows the subagent.
  const commands = [run({ seq: 1, result: 'failed', subagent }), run({ seq: 2, result: 'failed' })];
  const events = [{ id: 'activity-1', status: 'success' }, { id: 'activity-2', status: 'success' }];
  assert.deepEqual(withResults(events, commands).map((e) => e.status), ['success', 'error']);
  assert.equal(bySubagent(commands[0]), 'By a subagent: Fix the parser');
  assert.equal(bySubagent(commands[1]), '');
  assert.equal(bySubagent(null), '');
});

test('only what the card flags is in color', () => {
  for (const risk of ['rewritesHistory', 'discardsWork', 'rewritesOwnHistory']) assert.equal(commandTone(command({ risk })), null, risk);
  for (const risk of ['forcesMain', 'skipsHooks']) assert.equal(commandTone(command({ risk })), 'warn', risk);
  assert.equal(commandTone(command({ danger: { level: 'warning', title: 'x' } })), 'warn');
  assert.equal(commandTone(command({ danger: { level: 'critical', title: 'x' } })), 'bad');
});

test('the last run is the last test run, else the last check', () => {
  const card = (facts) => ({ facts });
  const passed = { status: 'ok', result: 'passed', editedAfter: 0 };
  assert.deepEqual(lastRunText(card({})), { run: null, label: 'Last test run', text: 'none known', tone: 'none' });
  assert.equal(lastRunText(card({ testsElsewhere: true })).text, 'none known on the work');
  assert.deepEqual(lastRunText(card({ lastCheck: passed })), { run: passed, label: 'Last check', text: 'passed', tone: 'ok' });
  const failed = { status: 'ok', result: 'failed', editedAfter: 2 };
  assert.deepEqual(lastRunText(card({ lastTest: failed, lastCheck: passed })), { run: failed, label: 'Last test run', text: 'failed', tone: 'bad' });
  assert.equal(lastRunText(card({ lastTest: { ...passed, editedAfter: 1 } })).text, 'passed, 1 file edited after');
  assert.equal(lastRunText(card({ lastTest: { ...passed, result: 'unknown' } })).tone, 'warn');
});

test('notes with one title are one group', () => {
  const outside = (path) => ({ kind: 'outsideProject', title: 'Changed a file outside the project', path });
  const discards = (command) => ({ kind: 'discardsWork', title: 'Ran a command that can throw away files or changes', command });
  const deps = { kind: 'sensitiveFile', title: 'Changed a dependency manifest', path: 'a/package.json', paths: ['a/package.json', 'b/package.json'] };
  const groups = noteGroups([outside('~/a'), deps, outside('~/b'), discards('rm -rf x'), discards('rm -rf x')]);
  assert.deepEqual(groups.map((g) => [g.title, g.notes.length, g.about]), [
    ['Changed 2 files outside the project', 2, ['~/a', '~/b']],
    ['Changed a dependency manifest', 1, ['a/package.json', 'b/package.json']],
    ['Ran 2 commands that can throw away files or changes', 2, ['rm -rf x']]
  ]);
  assert.equal(noteGroups([deps, deps])[0].title, 'Changed a dependency manifest (2)');
  assert.deepEqual(noteGroups(undefined), []);
});
