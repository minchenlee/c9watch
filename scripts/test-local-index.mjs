// The local history index (M14) in the app: status text, retention choices,
// the two-step clear, History rows whose transcript is gone, and the
// transports (desktop only; remote clients get nothing).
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
  retentionDays: 365,
  stats: { sessions: 214, fileBytes: 2_411_724, retentionDays: 365, readOnly: false, ...stats },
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

test('clear asks once more, and only the confirm step sends it', () => {
  let step = 'idle';
  assert.equal(utils.clearConfirmed(step), false);
  step = utils.nextClearStep(step, 'confirm');
  assert.equal(step, 'idle', 'a confirm without a request does nothing');
  step = utils.nextClearStep(step, 'request');
  assert.equal(step, 'confirm');
  assert.equal(utils.clearConfirmed(step), true);
  assert.equal(utils.nextClearStep(step, 'cancel'), 'idle');
  step = utils.nextClearStep(step, 'confirm');
  assert.equal(step, 'clearing');
  assert.equal(utils.clearConfirmed(step), false, 'no second clear while one runs');
  assert.equal(utils.nextClearStep(step, 'request'), 'clearing');
  assert.equal(utils.nextClearStep(step, 'cancel'), 'clearing');
  assert.equal(utils.nextClearStep(step, 'done'), 'idle');
});

test('only rows marked sourceGone are gone', () => {
  assert.equal(utils.isSourceGone({ sessionId: 'a', sourceGone: true }), true);
  for (const row of [{ sessionId: 'a' }, { sessionId: 'a', sourceGone: false }, { sourceGone: 'true' }, null, undefined]) {
    assert.equal(utils.isSourceGone(row), false, JSON.stringify(row));
  }
  assert.equal(utils.SOURCE_GONE_BADGE, 'Transcript removed');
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

test('the desktop transport calls one command each, with the confirm flag', async () => {
  globalThis.__indexInvoked = [];
  const core = dataUrl('export const invoke = (cmd, args) => { globalThis.__indexInvoked.push([cmd, args]); return Promise.resolve({ ok: cmd }); };');
  const event = dataUrl('export const listen = () => Promise.resolve(() => {});');
  const { tauriTransport } = await import(moduleUrl('../src/lib/data/tauri-bridge.ts', { '@tauri-apps/api/core': core, '@tauri-apps/api/event': event }));
  await tauriTransport.request('index.status', {});
  await tauriTransport.request('index.retention', { days: null });
  await tauriTransport.request('index.retention', { days: 90 });
  await tauriTransport.request('index.clear', { confirm: true });
  assert.deepEqual(JSON.parse(JSON.stringify(globalThis.__indexInvoked)), [
    ['get_local_index_status', null],
    ['set_local_index_retention', { days: null }],
    ['set_local_index_retention', { days: 90 }],
    ['clear_local_index', { confirm: true }]
  ]);
});

test('the remote transport has no index and sends nothing', async () => {
  const sent = [];
  globalThis.__indexWsSent = sent;
  const ws = dataUrl('export const wsClient = { request: (...args) => { globalThis.__indexWsSent.push(args); return Promise.resolve(null); } };');
  const { legacyTransport } = await import(moduleUrl('../src/lib/data/ws-legacy.ts', { '../ws': ws }));
  assert.equal(await legacyTransport.request('index.status', {}), null);
  await assert.rejects(legacyTransport.request('index.retention', { days: 90 }), /unavailable/);
  await assert.rejects(legacyTransport.request('index.clear', { confirm: true }), /unavailable/);
  assert.deepEqual(sent, []);
});

// ── Wiring ──────────────────────────────────────────────────────────

test('the index group sits in the Integration section, not in the Settings nav', () => {
  const settings = read('../src/lib/components/SettingsTab.svelte');
  assert.match(settings, /<div hidden=\{activeSection !== 'integration'\}><IntegrationSettings \/><HistoryIndexSettings \/><\/div>/);
  assert.doesNotMatch(settings, /activeSection === 'index'/);
});

test('the Settings group clears only from the confirm step, and the app refuses without confirm', () => {
  const group = read('../src/lib/components/HistoryIndexSettings.svelte');
  assert.equal([...group.matchAll(/clearLocalIndex\(/g)].length, 1, 'one call');
  assert.match(group, /if \(!clearConfirmed\(clearStep\)\) return;[\s\S]*clearLocalIndex\(true\)/);
  const rust = read('../src-tauri/src/local_index_commands.rs');
  assert.match(rust, /if !confirm \{\s*return Err/);
  assert.match(rust, /pub fn status_at[\s\S]*open_read_only/);
});

test('History opens a gone row without loading a conversation', () => {
  const history = read('../src/lib/components/SessionHistory.svelte');
  assert.match(history, /if \(isSourceGone\(entry\)\) return;\s*await loadPreviewConversation/);
  assert.match(history, /\{#if selectedEntry && isSourceGone\(selectedEntry\)\}\s*<HistoryGoneOverlay/);
  const overlay = read('../src/lib/components/HistoryGoneOverlay.svelte');
  assert.doesNotMatch(overlay, /getConversation|loadPreviewConversation|Loading/);
});
