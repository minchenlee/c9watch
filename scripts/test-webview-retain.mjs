// IPC callbacks in the desktop webview. A conversation read listens for
// progress events while it runs; the listener must be gone when the read
// ends, whether it succeeds or fails, so repeated reads retain nothing.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import ts from 'typescript';

const callbacks = new Map();
const listeners = new Map();
let nextId = 1;
let handler = async () => { throw new Error('no handler'); };
globalThis.window = {
	__TAURI_INTERNALS__: {
		transformCallback(fn) {
			const id = nextId++;
			callbacks.set(id, fn);
			return id;
		},
		unregisterCallback(id) { callbacks.delete(id); },
		invoke: async (cmd, args) => {
			if (cmd === 'plugin:event|listen') { listeners.set(args.handler, args.event); return args.handler; }
			if (cmd === 'plugin:event|unlisten') { listeners.delete(args.eventId); return null; }
			return handler(cmd, args);
		}
	},
	__TAURI_EVENT_PLUGIN_INTERNALS__: { unregisterListener(_event, id) { callbacks.delete(id); } }
};

const esm = (path) => ts.transpileModule(readFileSync(new URL(path, import.meta.url), 'utf8'), {
	compilerOptions: { target: ts.ScriptTarget.ES2022, module: ts.ModuleKind.ES2022 }
}).outputText;
const dataUrl = (code) => 'data:text/javascript;base64,' + Buffer.from(code).toString('base64');
const { tauriTransport } = await import(dataUrl(esm('../src/lib/data/tauri-bridge.ts')
	.replaceAll("'@tauri-apps/api/core'", JSON.stringify(import.meta.resolve('@tauri-apps/api/core')))
	.replaceAll("'@tauri-apps/api/event'", JSON.stringify(import.meta.resolve('@tauri-apps/api/event')))));

test('a conversation read delivers progress and leaves no listener behind', async () => {
	handler = async (cmd, args) => {
		assert.equal(cmd, 'get_conversation');
		assert.deepEqual([...listeners.values()], ['conversation-progress']);
		for (const id of listeners.keys()) callbacks.get(id)({ payload: { sessionId: args.sessionId, bytesRead: 5, bytesTotal: 10 } });
		return { messages: [] };
	};
	const frames = [];
	for (let i = 0; i < 1000; i++) {
		await tauriTransport.request('conversation.get', { sessionId: 'x' }, { onProgress: (f) => frames.push(f.bytesRead) });
	}
	assert.equal(frames.length, 1000);
	assert.equal(listeners.size, 0);
	assert.equal(callbacks.size, 0);
});

test('a failed conversation read also removes its listener', async () => {
	handler = async () => { throw new Error('read failed'); };
	await assert.rejects(tauriTransport.request('conversation.get', { sessionId: 'x' }, { onProgress() {} }), /read failed/);
	assert.equal(listeners.size, 0);
	assert.equal(callbacks.size, 0);
});

test('reads without a progress callback register nothing', async () => {
	handler = async () => [];
	for (let i = 0; i < 1000; i++) await tauriTransport.request('session.views', {});
	await tauriTransport.request('conversation.get', { sessionId: 'x' });
	assert.equal(listeners.size, 0);
	assert.equal(callbacks.size, 0);
});
