// The local history index (M14) in the app: status text, retention choices,
// the confirmations before anything is removed, History rows whose
// transcript is gone, and the transports (desktop only; remote clients get
// nothing).
process.env.TZ = 'UTC';

import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import { createModuleLoader, dataUrl, moduleUrl } from './typescript-fixture.mjs';

const { load } = createModuleLoader();
await load('./provider', '../src/lib/provider.ts');
await load('./cost-semantics', '../src/lib/cost-semantics.ts');
await load('./cost-utils', '../src/lib/cost-utils.ts');
await load('./time-utils', '../src/lib/time-utils.ts');
await load('./activity-utils', '../src/lib/activity-utils.ts');
const utils = await load('./local-index-utils', '../src/lib/local-index-utils.ts');

const read = (path) => readFileSync(new URL(path, import.meta.url), 'utf8');

const status = (overrides = {}, stats = {}) => ({
  path: '/data/com.minchenlee.c9watch/local-index.sqlite3',
  exists: true,
  unreadable: false,
  retentionDays: 365,
  stats: { sessions: 214, goneSessions: 37, fileBytes: 2_411_724, retentionDays: 365, readOnly: false, ...stats },
  ...overrides
});

test('retention choices: 90 days, 1 year, 2 years, forever; 1 year by default', () => {
  assert.deepEqual(utils.RETENTION_OPTIONS.map((o) => [o.days, o.label]), [
    [90, '90 days'], [365, '1 year'], [730, '2 years'], [null, 'Forever']
  ]);
  assert.equal(utils.DEFAULT_RETENTION_DAYS, 365);
  assert.equal(utils.retentionOption(undefined).label, '1 year');
  assert.equal(utils.retentionOption(null).label, 'Forever');
  assert.equal(utils.retentionOption(30), null);
  // A value set from the CLI is still shown.
  assert.equal(utils.retentionLabel(30), '30 days');
  assert.equal(utils.retentionLabel(730), '2 years');
});

test('what is kept: sessions and size, or nothing yet', () => {
  assert.equal(utils.keptLabel(status()), '214 sessions · 2.3 MB');
  assert.equal(utils.keptLabel(status({}, { sessions: 1, fileBytes: 4096 })), '1 session · 4.0 KB');
  assert.equal(utils.keptLabel(status({ exists: false, stats: null })), 'Nothing kept yet');
  assert.equal(utils.keptLabel(null), 'Nothing kept yet');
  assert.equal(utils.formatIndexSize(512), '512 B');
  assert.equal(utils.formatIndexSize(undefined), '0 B');
  assert.equal(utils.formatIndexSize(-1), '0 B');
});

test('an action that removes sessions asks once more, and only the confirm step runs it', () => {
  let step = 'idle';
  assert.equal(utils.confirmed(step), false);
  step = utils.nextConfirmStep(step, 'confirm');
  assert.equal(step, 'idle', 'a confirm without a request does nothing');
  step = utils.nextConfirmStep(step, 'request');
  assert.equal(step, 'confirm');
  assert.equal(utils.confirmed(step), true);
  assert.equal(utils.nextConfirmStep(step, 'cancel'), 'idle');
  step = utils.nextConfirmStep(step, 'confirm');
  assert.equal(step, 'running');
  assert.equal(utils.confirmed(step), false, 'no second run while one runs');
  assert.equal(utils.nextConfirmStep(step, 'request'), 'running');
  assert.equal(utils.nextConfirmStep(step, 'cancel'), 'running');
  assert.equal(utils.nextConfirmStep(step, 'done'), 'idle');
  // Changed counts under a running change ask again; nowhere else.
  assert.equal(utils.nextConfirmStep('running', 'changed'), 'confirm');
  assert.equal(utils.nextConfirmStep('idle', 'changed'), 'idle');
  assert.equal(utils.nextConfirmStep('confirm', 'changed'), 'confirm');
});

test('a retention change that would remove other sessions than confirmed asks again', () => {
  const status = { path: '/i', exists: true, unreadable: false, stats: null, retentionDays: 90 };
  const more = { sessions: 122, goneSessions: 24, digest: 'b' };
  assert.deepEqual(utils.retentionReask({ applied: false, removes: more, status }), more);
  assert.equal(utils.retentionReask({ applied: true, removes: { sessions: 121, goneSessions: 23, digest: 'a' }, status }), null);
  assert.equal(utils.retentionReask({ applied: true, removes: { sessions: 3, goneSessions: 0, digest: 'c' }, status }), null);
  // The question comes back in the same words, with the new counts.
  assert.deepEqual({ ...utils.retentionConfirmText(90, more) }, {
    question: 'Remove 122 sessions older than 90 days?',
    warning: '24 of them have no transcript and cannot be restored.'
  });
  // The digest of no sessions is the app's (SHA-256 of nothing).
  assert.deepEqual({ ...utils.NOTHING_REMOVED }, { sessions: 0, goneSessions: 0, digest: 'e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855' });
});

test('the demo applies the app\'s rule: other sessions than confirmed change nothing', async () => {
  const demo = await import(moduleUrl('../src/lib/data/demo/data.ts', {
    '../../types': dataUrl('export const SessionStatus = new Proxy({}, { get: (_, key) => key });'),
    '../../status-utils': dataUrl('export const isQuestionTool = () => false;'),
    '../samples/activity-timeline.sample.json': dataUrl('export default {};')
  }));
  const before = demo.getDemoLocalIndexStatus();
  const removes = demo.previewDemoLocalIndexRetention(90);
  assert.ok(removes.sessions > 0);
  assert.throws(() => demo.setDemoLocalIndexRetention(90, false, removes.digest), /needs confirmation/);
  const stale = demo.setDemoLocalIndexRetention(90, true, 'other sessions');
  assert.equal(stale.applied, false);
  assert.deepEqual(stale.removes, removes);
  assert.deepEqual(stale.status, before, 'nothing changed');
  const unconfirmed = demo.setDemoLocalIndexRetention(90, false, utils.NOTHING_REMOVED.digest);
  assert.equal(unconfirmed.applied, false, 'a change sent as harmless that removes sessions asks');
  const done = demo.setDemoLocalIndexRetention(90, true, removes.digest);
  assert.equal(done.applied, true);
  assert.equal(done.status.retentionDays, 90);
  assert.equal(done.status.stats.sessions, before.stats.sessions - removes.sessions);
});

test('a retention that removes sessions now must be confirmed; one that removes nothing need not', () => {
  assert.equal(utils.retentionNeedsConfirm({ sessions: 3, goneSessions: 0 }), true);
  assert.equal(utils.retentionNeedsConfirm({ sessions: 0, goneSessions: 0 }), false);
  assert.equal(utils.retentionNeedsConfirm(null), false);
});

test('the removal questions name what cannot be restored', () => {
  assert.deepEqual({ ...utils.retentionConfirmText(90, { sessions: 121, goneSessions: 23 }) }, {
    question: 'Remove 121 sessions older than 90 days?',
    warning: '23 of them have no transcript and cannot be restored.'
  });
  assert.deepEqual({ ...utils.retentionConfirmText(365, { sessions: 4, goneSessions: 0 }) }, {
    question: 'Remove 4 sessions older than 1 year?',
    warning: null
  });
  assert.equal(utils.retentionConfirmText(730, { sessions: 2, goneSessions: 1 }).warning, '1 of them has no transcript and cannot be restored.');
  assert.deepEqual({ ...utils.retentionConfirmText(90, { sessions: 1, goneSessions: 1 }) }, {
    question: 'Remove 1 session older than 90 days?',
    warning: 'It has no transcript and cannot be restored.'
  });
  assert.deepEqual({ ...utils.clearConfirmText(status().stats) }, {
    question: 'Remove all 214 sessions from the index?',
    warning: '37 of them have no transcript and cannot be restored.'
  });
  assert.deepEqual({ ...utils.clearConfirmText({ sessions: 5, goneSessions: 0 }) }, {
    question: 'Remove all 5 sessions from the index?',
    warning: null
  });
  assert.equal(utils.UNREADABLE_TEXT, 'The index file could not be read. c9watch left it untouched.');
});

test('only rows marked sourceGone are gone', () => {
  assert.equal(utils.isSourceGone({ sessionId: 'a', sourceGone: true }), true);
  for (const row of [{ sessionId: 'a' }, { sessionId: 'a', sourceGone: false }, { sourceGone: 'true' }, null, undefined]) {
    assert.equal(utils.isSourceGone(row), false, JSON.stringify(row));
  }
  assert.equal(utils.SOURCE_GONE_BADGE, 'Transcript removed');
  assert.equal(utils.PROMPT_NOT_KEPT, 'Prompt not kept');
});

test('the summary of a gone session holds metadata and the activity summary only', () => {
  const entry = { project: '/p/web', timestamp: Date.UTC(2026, 0, 2, 3, 4), display: '' };
  const time = (ms) => new Date(ms).toISOString();
  const bare = utils.goneSummary(entry, null, time);
  assert.deepEqual(bare.rows, [
    { label: 'Project', value: '/p/web' },
    { label: 'Last active', value: '2026-01-02T03:04:00.000Z' }
  ]);
  assert.equal(bare.hasActivity, false);
  assert.deepEqual(bare.files, []);

  const files = Array.from({ length: 25 }, (_, i) => `/p/web/src/f${i}.ts`);
  const activity = {
    projectPath: '/p/web',
    events: [],
    summary: { turns: 3, filesChanged: files, fileEdits: 30, commands: 4, subagents: 0, waits: 0, waitMs: 0, activeMs: 4_500_000 }
  };
  const full = utils.goneSummary(entry, activity, time);
  assert.equal(full.hasActivity, true);
  assert.deepEqual(full.rows.slice(2), [
    { label: 'Activity', value: '25 files changed · 4 commands' },
    { label: 'Turns', value: '3' },
    { label: 'Active time', value: '1h 15m' }
  ]);
  assert.equal(full.files.length, utils.GONE_FILES_SHOWN);
  assert.equal(full.files[0], 'src/f0.ts');
  assert.equal(full.moreFiles, 5);
});

// ── Transports ──────────────────────────────────────────────────────

test('the desktop transport calls one command each and forwards confirm as given', async () => {
  globalThis.__indexInvoked = [];
  const core = dataUrl('export const invoke = (cmd, args) => { globalThis.__indexInvoked.push([cmd, args]); return Promise.resolve({ ok: cmd }); };');
  const event = dataUrl('export const listen = () => Promise.resolve(() => {});');
  const { tauriTransport } = await import(moduleUrl('../src/lib/data/tauri-bridge.ts', { '@tauri-apps/api/core': core, '@tauri-apps/api/event': event }));
  await tauriTransport.request('index.status', {});
  await tauriTransport.request('index.goneActivity', { sessionId: 's', provider: 'codex' });
  await tauriTransport.request('index.preview', { days: 90 });
  await tauriTransport.request('index.retention', { days: null, confirm: false, expectedDigest: 'none' });
  await tauriTransport.request('index.retention', { days: 90, confirm: true, expectedDigest: 'abc' });
  await tauriTransport.request('index.clear', { confirm: false });
  await tauriTransport.request('index.clear', { confirm: true });
  assert.deepEqual(JSON.parse(JSON.stringify(globalThis.__indexInvoked)), [
    ['get_local_index_status', null],
    ['get_gone_session_activity', { sessionId: 's', provider: 'codex' }],
    ['preview_local_index_retention', { days: 90 }],
    ['set_local_index_retention', { days: null, confirm: false, expectedDigest: 'none' }],
    ['set_local_index_retention', { days: 90, confirm: true, expectedDigest: 'abc' }],
    ['clear_local_index', { confirm: false }],
    ['clear_local_index', { confirm: true }]
  ]);
});

test('the data client passes confirm through unchanged', async () => {
  const calls = [];
  const api = await import(moduleUrl('../src/lib/data/api.ts', {
    './client': dataUrl('export const request = (m, p) => { globalThis.__indexApiCalls.push([m, p]); return Promise.resolve(null); }; export const transport = () => null;'),
    '../ws': dataUrl('export class CapabilityDisabledError extends Error {}; export const useWebSocket = () => false;'),
    '../provider': dataUrl('export const sessionKeyOf = () => "";'),
    '../demo/mode': dataUrl('export const isDemoMode = {};'),
    'svelte/store': dataUrl('export const get = () => false;'),
    './platform': dataUrl('export const localCommand = () => null; export const getServerInfo = 0, createPairingCode = 0, forgetPairedClients = 0, getRemoteAccess = 0, setRemoteAccess = 0, revealInFileManager = 0, getDebugLogs = 0;'),
    './ws-legacy': dataUrl('export const openLegacySession = () => null;')
  }));
  globalThis.__indexApiCalls = calls;
  await api.previewLocalIndexRetention(90);
  await api.setLocalIndexRetention(90, { sessions: 0, goneSessions: 0, digest: 'none' }, false);
  await api.setLocalIndexRetention(null, { sessions: 5, goneSessions: 2, digest: 'abc' }, true);
  await api.clearLocalIndex(false);
  assert.deepEqual(calls, [
    ['index.preview', { days: 90 }],
    ['index.retention', { days: 90, confirm: false, expectedDigest: 'none' }],
    ['index.retention', { days: null, confirm: true, expectedDigest: 'abc' }],
    ['index.clear', { confirm: false }]
  ]);
  assert.equal(await api.getLocalIndexStatus(), null);
  assert.deepEqual(await api.getGoneSessionActivity('s', 'claudeCode'), { state: 'notKept' });
});

test('the remote transport has no index and sends nothing', async () => {
  const sent = [];
  globalThis.__indexWsSent = sent;
  const ws = dataUrl('export const wsClient = { request: (...args) => { globalThis.__indexWsSent.push(args); return Promise.resolve(null); } };');
  const { legacyTransport } = await import(moduleUrl('../src/lib/data/ws-legacy.ts', { '../ws': ws }));
  assert.equal(await legacyTransport.request('index.status', {}), null);
  await assert.rejects(legacyTransport.request('index.preview', { days: 90 }), /unavailable/);
  await assert.rejects(legacyTransport.request('index.goneActivity', { sessionId: 's', provider: 'codex' }), /unavailable/);
  await assert.rejects(legacyTransport.request('index.retention', { days: 90, confirm: true, expectedDigest: 'abc' }), /unavailable/);
  await assert.rejects(legacyTransport.request('index.clear', { confirm: true }), /unavailable/);
  assert.deepEqual(sent, []);
});

// ── Wiring ──────────────────────────────────────────────────────────

const group = read('../src/lib/components/HistoryIndexSettings.svelte');

test('the index group sits in the Integration section, not in the Settings nav', () => {
  const settings = read('../src/lib/components/SettingsTab.svelte');
  assert.match(settings, /<div hidden=\{activeSection !== 'integration'\}><IntegrationSettings \/><HistoryIndexSettings \/><\/div>/);
  assert.doesNotMatch(settings, /activeSection === 'index'/);
  assert.match(group, /<section class="section-block index-block" aria-labelledby="history-index-title"/);
});

test('Clear and a shorter retention run only from their confirm step, with confirm true', () => {
  assert.equal([...group.matchAll(/clearLocalIndex\(/g)].length, 1, 'one clear call');
  assert.match(group, /if \(!confirmed\(clearStep\)\) return;[\s\S]*clearLocalIndex\(true\)/);
  // The retention is previewed first; it is set without confirm (sending
  // the preview, which removes nothing) only when the preview removes
  // nothing, and with confirm and the preview shown only from the confirm
  // step. When other sessions would go, the question comes back with the
  // new preview.
  assert.match(group, /previewLocalIndexRetention\(days\);[\s\S]*?if \(retentionNeedsConfirm\(preview\)\) \{\s*askRetention\(days, preview, 'request'\);\s*\} else \{\s*const reask = await save\(days, preview, false\);\s*if \(reask\) askRetention\(days, reask, 'request'\);/);
  assert.match(group, /if \(!confirmed\(retentionStep\)\) return;[\s\S]*?const reask = await save\(pendingDays, pendingRemoves, true\);[\s\S]*?if \(reask\) askRetention\(pendingDays, reask, 'changed'\);\s*else retentionEvent\('done'\);/);
  assert.match(group, /pendingRemoves = removes;\s*retentionQuestion = retentionConfirmText\(days, removes\);/);
  assert.equal([...group.matchAll(/save\(/g)].length, 3, 'one definition, two calls');
  // Clear is off with nothing to clear.
  assert.match(group, /onclick=\{\(\) => clearEvent\('request'\)\}/);
  assert.match(group, /disabled=\{busy \|\| readOnly \|\| sessions === 0\}/);
  assert.match(group, /Removes everything the index kept\. Sessions whose transcripts are still on disk are added back at the next update\./);
  assert.doesNotMatch(group, /cannot be undone|Transcripts on disk are not touched/);
  assert.match(group, />Remove<\/button>/);
  assert.match(group, /Saving…/);
});

test('both questions take focus, give it back, close on Escape and when hidden', () => {
  assert.match(group, /clearStep === 'confirm'\) focusLater\(\(\) => clearCancel\)/);
  assert.match(group, /clearStep === 'idle'\) focusLater\(\(\) => clearButton\)/);
  assert.match(group, /focusLater\(\(\) => retentionCancel\)/);
  assert.match(group, /focusLater\(\(\) => optionButtons\[retentionOrigin\]\)/);
  assert.equal([...group.matchAll(/onkeydown=\{escapeCancels\(/g)].length, 2);
  assert.match(group, /getClientRects\(\)\.length > 0\) return;\s*if \(clearStep === 'confirm'\) clearStep = 'idle';\s*if \(retentionStep === 'confirm'\) retentionStep = 'idle';/);
});

test('an unreadable index file gets a plain sentence and no actions', () => {
  assert.match(group, /\{#if status\?\.unreadable\}\s*<div class="setting-row"><span>\{UNREADABLE_TEXT\}<small class="path">\{status\.path\}<\/small><\/span><\/div>\s*\{:else if status\}/);
  const rust = read('../src-tauri/src/local_index_commands.rs');
  assert.match(rust, /pub const UNREADABLE_MESSAGE: &str =\s*"The index file could not be read\. c9watch left it untouched\.";/);
});

test('History opens a gone row without loading a conversation', () => {
  const history = read('../src/lib/components/SessionHistory.svelte');
  assert.match(history, /if \(isSourceGone\(entry\)\) return;\s*await loadPreviewConversation/);
  assert.match(history, /\{#if selectedEntry && isSourceGone\(selectedEntry\)\}\s*<HistoryGoneOverlay entry=\{selectedEntry\} formatTime=\{relativeTime\}/);
  // Gone rows say the prompt was not kept; every other row is as before.
  const prompts = [...history.matchAll(/<span class="row-display">\{@html highlight\(([^\n]*), query\)\}<\/span>/g)].map((m) => m[1]);
  assert.deepEqual(prompts, Array(2).fill("(snippet ?? entry.display) || (isSourceGone(entry) ? PROMPT_NOT_KEPT : '(no prompt)')"));
  const overlay = read('../src/lib/components/HistoryGoneOverlay.svelte');
  assert.doesNotMatch(overlay, /getConversation|loadPreviewConversation|Loading/);
  assert.match(overlay, /\{#if load === 'failed'\}\s*<p class="gone-note">The activity summary could not be read\.<\/p>/);
  // Review finding 9: the overlay asks the index what it kept, and tells
  // "nothing kept" (loaded, no summary) from "could not be read" (failed).
  assert.match(overlay, /getGoneSessionActivity\(entry\.sessionId, provider\)/);
  assert.doesNotMatch(overlay, /getSessionActivity/);
  assert.match(overlay, /if \(value\.state === 'unreadable'\) \{[\s\S]*?load = 'failed';\s*return;\s*\}\s*activity = value\.state === 'found' \? value\.activity : null;\s*load = 'loaded';/);
  assert.match(overlay, /\{:else if load === 'loaded' && !summary\.hasActivity\}\s*<p class="gone-note">No activity summary was kept for this session\.<\/p>/);
  assert.match(overlay, /was removed\./);
  assert.doesNotMatch(overlay, /was deleted/);
});

test('demo errors are plain strings, as the app\'s are', () => {
  const demo = read('../src/lib/data/demo/data.ts');
  const section = demo.slice(demo.indexOf('Demo history index'));
  assert.doesNotMatch(section, /throw new Error/);
  assert.match(section, /throw 'Clearing the local index needs confirmation'/);
});
