import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { createRequire } from 'node:module';
import vm from 'node:vm';
import ts from 'typescript';
import { test } from 'node:test';
const require = createRequire(import.meta.url);
function load(file, dependencies = {}, extras = {}) {
    const exports = {};
    const fileUrl = new URL(file, import.meta.url);
    const source = readFileSync(fileUrl, 'utf8');
    // A relative JSON import (the harness registry) is read relative to the module, as data.
    const requireFrom = name => name in dependencies ? dependencies[name]
        : name.startsWith('.') && name.endsWith('.json') ? JSON.parse(readFileSync(new URL(name, fileUrl), 'utf8'))
        : require(name);
    vm.runInNewContext(ts.transpileModule(source, { compilerOptions: { target: ts.ScriptTarget.ES2022, module: ts.ModuleKind.CommonJS, esModuleInterop: true } }).outputText, {
        exports, require: requireFrom,
        console, setTimeout, clearTimeout, Date, Map, Set, ...extras
    });
    return exports;
}
const asJSON = value => JSON.parse(JSON.stringify(value));
const provider = load('../src/lib/provider.ts');
const fixtureTypes = load('../src/lib/types.ts');
const fx = load('../tests/visual/classic/fixtures/index.ts', {
    '../../../../src/lib/types': fixtureTypes,
    '../../../../src/lib/data/demo/tool-rows': load('../src/lib/data/demo/tool-rows.ts')
});
function apiWith(request, choose = () => ({ request })) {
    return load('../src/lib/data/api.ts', {
        './client': { request, transport: choose }, '../provider': provider,
        '../demo/mode': { isDemoMode: {} }, '../ws': { useWebSocket: () => false },
        'svelte/store': { get: () => false }, './platform': {}, './ws-legacy': {}
    });
}
test('conversation, history and memory keep Classic shapes', async () => {
    const calls = [];
    const request = async (method, p) => {
        calls.push([method, p]);
        if (method === 'conversation.get') return { sessionId: 'a', provider: 'codex', messages: [{ id: 0 }, { id: 1 }] };
        if (method === 'history.list') return { entries: [{ sessionId: '0' }, { sessionId: '3' }] };
        return { projects: [{ name: '0' }, { name: '2' }] };
    };
    const api = apiWith(request);
    const conv = await api.getConversation('a', 'codex', true);
    assert.deepEqual(asJSON(conv), { sessionId: 'a', provider: 'codex', messages: [{ id: 0 }, { id: 1 }] });
    assert.deepEqual(asJSON(calls[0]), ['conversation.get', { sessionId: 'a', provider: 'codex', includeTools: true }]);
    assert.equal((await api.getSessionHistory()).length, 2);
    assert.equal((await api.getMemoryFiles()).length, 2);
    await assert.rejects(apiWith(async () => { throw new Error('read failed'); }).getConversation('a'), /read failed/);
});
test('session actions preserve the provider identity and never name stop by a raw pid', async () => {
    const calls = []; const api = apiWith(async (m, p) => { calls.push([m, p]); });
    await api.stopSession({ id: 'same', provider: 'claudeCode', pid: 55, sessionKey: 'codex:wrong' });
    await api.renameSession('same', 'name', 'claudeCode');
    assert.deepEqual(asJSON(calls), [['session.stop', { sessionKey: 'claudeCode:same', pid: 55 }], ['session.rename', { sessionId: 'same', newName: 'name', provider: 'claudeCode' }]]);
});
test('desktop requests are one command each, and an unknown method is refused', async () => {
    const calls = [];
    const bridge = load('../src/lib/data/tauri-bridge.ts', {
        '@tauri-apps/api/core': { invoke: async (cmd, args) => { calls.push([cmd, args]); return fx.sessions; } },
        '@tauri-apps/api/event': {}
    });
    assert.deepEqual(asJSON((await bridge.tauriTransport.request('session.views', {})).sessions), asJSON(fx.sessions));
    await bridge.tauriTransport.request('session.stop', { sessionKey: 'claudeCode:a', pid: 2 });
    assert.deepEqual(asJSON(calls), [['get_sessions', undefined], ['stop_session', { sessionKey: 'claudeCode:a', pid: 2 }]].map(asJSON));
    await assert.rejects(bridge.tauriTransport.request('agent.create', {}), /Unknown data method/);
    assert.equal(calls.length, 2);
});
test('legacy remote transport keeps capability gating and the old request names', async () => {
    const calls = [];
    const legacy = load('../src/lib/data/ws-legacy.ts', {
        '../ws': { wsClient: { request: async (type, data) => { calls.push([type, data]); return type === 'getSessions' ? fx.sessions : {}; } } }
    });
    assert.deepEqual(asJSON((await legacy.legacyTransport.request('session.views', {})).sessions), asJSON(fx.sessions));
    await legacy.legacyTransport.request('session.stop', { sessionKey: 'claudeCode:a', pid: 2 });
    await legacy.openLegacySession('claudeCode:a', 2);
    assert.equal(calls[0][0], 'getSessions');
    assert.deepEqual(asJSON(calls[1]), ['session.stop', { addr: 'claudeCode:a', pid: 2 }]);
    assert.deepEqual(asJSON(calls[2]), ['openSession', { addr: 'claudeCode:a', pid: 2 }]);
    await assert.rejects(legacy.legacyTransport.request('agent.create', {}), /unavailable over legacy WebSocket/);
});
test('a demo toggle during a read cannot mix real and demo content', async () => {
    let selected; let choices = 0;
    const real = { async request() { selected = demo; return { provider: 'claudeCode', messages: [{ id: 0 }] }; } };
    const demo = { async request() { throw new Error('Mixed transport'); } };
    selected = real;
    const api = apiWith(() => {}, () => { choices++; return selected; });
    assert.equal((await api.getConversation('a')).messages.length, 1);
    assert.equal(choices, 1);
});
test('conversation progress comes from native events for the requested session only', async () => {
    let nativeCb; let unlistened = 0;
    const bridge = load('../src/lib/data/tauri-bridge.ts', {
        '@tauri-apps/api/core': { invoke: async () => {
            nativeCb({ payload: { sessionId: 'other', bytesRead: 9, bytesTotal: 9 } });
            nativeCb({ payload: { sessionId: 'abc', bytesRead: 7, bytesTotal: 10 } });
            return { sessionId: 'abc', messages: [] };
        } },
        '@tauri-apps/api/event': { listen: async (name, cb) => { assert.equal(name, 'conversation-progress'); nativeCb = cb; return () => unlistened++; } }
    });
    const seen = [];
    await bridge.tauriTransport.request('conversation.get', { sessionId: 'abc' }, { onProgress: f => seen.push(f.bytesRead) });
    assert.deepEqual(seen, [7]); assert.equal(unlistened, 1, 'the listener is removed when the read ends');
});

const settle = async () => { for (let i = 0; i < 12; i++) await Promise.resolve(); };
function fakeTimers() {
    const timers = new Map(); let id = 0;
    return { timers, setTimeout: (fn, ms) => { timers.set(++id, { fn, ms }); return id; }, clearTimeout: t => timers.delete(t),
        run() { for (const [t, { fn }] of [...timers]) { timers.delete(t); fn(); } } };
}
function demoFlag(value) {
    const subscribers = new Set();
    return { get: () => value, set(next) { value = next; for (const fn of [...subscribers]) fn(next); },
        subscribe(fn) { subscribers.add(fn); fn(value); return () => subscribers.delete(fn); } };
}

test('the snapshot is read once the listener is in place', async () => {
    const live = load('../src/lib/data/live.ts', {}, fakeTimers());
    const applied = []; const order = [];
    const stop = live.snapshotThenEvents(
        async () => { order.push('listen'); return () => {}; },
        v => applied.push(v),
        async () => { order.push('read'); return 'native-cached'; });
    await settle();
    assert.deepEqual(order, ['listen', 'read']);
    assert.deepEqual(applied, ['native-cached']);
    stop();
});

test('a native event during the snapshot read applies after it, never under it', async () => {
    const live = load('../src/lib/data/live.ts', {}, fakeTimers());
    let emit, finishRead; const applied = [];
    const stop = live.snapshotThenEvents(
        async listener => { emit = listener; return () => {}; },
        v => applied.push(v),
        () => new Promise(resolve => { finishRead = resolve; }));
    await settle();
    emit('B-newer'); await settle();
    assert.deepEqual(applied, []);
    finishRead('A-snapshot'); await settle();
    assert.deepEqual(applied, ['A-snapshot', 'B-newer']);
    emit('C'); await settle();
    assert.deepEqual(applied, ['A-snapshot', 'B-newer', 'C']);
    stop();
});

test('a snapshot read that never settles times out and releases native events', async () => {
    const clock = fakeTimers();
    const live = load('../src/lib/data/live.ts', {}, clock);
    let emit, finishRead; const applied = [];
    const stop = live.snapshotThenEvents(
        async listener => { emit = listener; return () => {}; },
        v => applied.push(v),
        () => new Promise(resolve => { finishRead = resolve; }));
    await settle();
    emit('B'); emit('C'); await settle();
    assert.deepEqual(applied, []);
    assert.deepEqual([...clock.timers.values()].map(t => t.ms), [3000]);
    clock.run(); await settle();
    assert.deepEqual(applied, ['B', 'C']);
    emit('D'); await settle();
    finishRead('stale-snapshot'); await settle();
    assert.deepEqual(applied, ['B', 'C', 'D'], 'a late snapshot is ignored');
    stop();
});

test('stop drops the timer, buffer and pending snapshot', async () => {
    const clock = fakeTimers();
    const live = load('../src/lib/data/live.ts', {}, clock);
    let emit, finishRead; let unlistened = 0; const applied = [];
    const stop = live.snapshotThenEvents(
        async listener => { emit = listener; return () => { unlistened++; }; },
        v => applied.push(v),
        () => new Promise(resolve => { finishRead = resolve; }));
    await settle();
    emit('buffered'); assert.equal(clock.timers.size, 1);
    stop(); await settle();
    assert.equal(clock.timers.size, 0, 'the snapshot timer is cancelled');
    assert.equal(unlistened, 1);
    finishRead('late'); emit('after'); clock.run(); await settle();
    assert.deepEqual(applied, []);
});

test('a listener that resolves after stop starts nothing', async () => {
    const clock = fakeTimers();
    const live = load('../src/lib/data/live.ts', {}, clock);
    let resolveListen; let reads = 0; let unlistened = 0; const applied = [];
    const stop = live.snapshotThenEvents(
        () => new Promise(resolve => { resolveListen = resolve; }),
        v => applied.push(v),
        async () => { reads++; return 'snapshot'; });
    await settle();
    stop();
    resolveListen(() => { unlistened++; }); await settle();
    assert.equal(clock.timers.size, 0, 'no timer after stop');
    assert.equal(reads, 0, 'no snapshot read after stop');
    assert.equal(unlistened, 1, 'the late listener is removed');
    assert.deepEqual(applied, []);
});

test('sessions come from one snapshot and then native events', async () => {
    const clock = fakeTimers(); let emit; let reads = 0; const applied = [];
    const live = load('../src/lib/data/live.ts', {
        './client': { request: async method => { assert.equal(method, 'session.views'); reads++; return { sessions: [fx.sessions[0]] }; } },
        './tauri-bridge': { listenSessions: async cb => { emit = cb; return () => {}; } },
        './demo/mode': { isDemoMode: demoFlag(false) }
    }, clock);
    const stop = await live.watchSessions(rows => applied.push(asJSON(rows)));
    await settle();
    emit([]); await settle();
    assert.deepEqual(applied.map(rows => rows.length), [1, 0]);
    assert.equal(reads, 1);
    stop();
});

test('turning demo mode off restarts the session watch on the real data', async () => {
    const clock = fakeTimers(); const demo = demoFlag(true); const applied = [];
    const live = load('../src/lib/data/live.ts', {
        './client': { request: async () => ({ sessions: demo.get() ? [] : [fx.sessions[0]] }) },
        './tauri-bridge': { listenSessions: async () => () => {} },
        './demo/mode': { isDemoMode: demo }
    }, clock);
    // sessions.ts drops updates while demo is on.
    const stop = await live.watchSessions(rows => { if (!demo.get()) applied.push(asJSON(rows)); });
    await settle(); clock.run(); await settle();
    assert.deepEqual(applied, []);
    demo.set(false); await settle();
    assert.deepEqual(applied.map(rows => rows.map(s => s.id)), [['0b6c1f0e-1111-4a2b-9c3d-000000000001']], 'real sessions appear');
    stop();
});

test('demo diagnostics are one read with no native listener; the web client reads nothing', async () => {
    const demo = demoFlag(true); const applied = []; let listens = 0; let web = false;
    const live = load('../src/lib/data/live.ts', {
        './client': { request: async method => { assert.equal(method, 'diag.detection'); return { fdaLikelyNeeded: demo.get() }; } },
        './tauri-bridge': { listenDiagnostics: async () => { listens++; return () => {}; } },
        './demo/mode': { isDemoMode: demo }, '../ws': { useWebSocket: () => web }
    }, fakeTimers());
    const stop = await live.watchDiagnostics(d => applied.push(d.fdaLikelyNeeded));
    await settle();
    assert.deepEqual(applied, [true]); assert.equal(listens, 0);
    demo.set(false); await settle();
    assert.deepEqual(applied, [true, false]); assert.equal(listens, 1);
    stop();
    web = true; demo.set(true);
    const stopWeb = await live.watchDiagnostics(d => applied.push(d.fdaLikelyNeeded));
    demo.set(false); await settle();
    assert.equal(listens, 1, 'no Tauri listener in a browser');
    stopWeb();
});
