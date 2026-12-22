import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import { compileModule } from 'svelte/compiler';
import { flushSync } from 'svelte';
import ts from 'typescript';

// Execute the actual page's reactive loader with deferred backend responses.
const page = readFileSync(new URL('../src/routes/(app)/+page.svelte', import.meta.url), 'utf8');
const start = page.indexOf('\tlet conversationTarget');
const end = page.indexOf('\n\tfunction handleExpand', start);
const loader = page.slice(start, end);
const source = `
import { untrack } from 'svelte';
export function harness(initialProvider = 'codex') {
 let sessions = $state([{id:'same',provider:initialProvider}]);
 let expandedId = $state(initialProvider + ':same');
 const sessionKeyOf = s => s.provider + ':' + s.id;
 const providerSessionKey = (provider,id) => provider + ':' + id;
 const providerOf = s => s.provider;
 let expandedSession = $derived(sessions.find(s => sessionKeyOf(s) === expandedId) || null);
 let liveExpanded = $derived(ended ? null : expandedSession);
 let value = null;
 const currentConversation = {set(v) {value = v;}};
 const watchers = new Set();
 const toolsLoadedFor = {value:null,set(v) {this.value=v;watchers.forEach(fn=>fn(v));},subscribe(fn){watchers.add(fn);fn(this.value);return ()=>watchers.delete(fn);}};
 const conversationLoad = {value:null};
 let ended = $state(false);
 const get = s => s.value;
 const timers = new Map(); let timerId = 0;
 const setTimeout = fn => {timers.set(++timerId,fn);return timerId;};
 const clearTimeout = id => timers.delete(id);
 const keepUnchangedMessages = (_previous, next) => next;
 const requests = [];
 const getConversation = (id,provider,tools) => new Promise((resolve,reject) => requests.push({id,provider,tools,resolve,reject}));
 const withConversationLoader = (_id,_provider,_kind,task) => task();
 class CapabilityDisabledError extends Error {}
 ${loader.slice(0, loader.indexOf("\t$effect(() => {"))}
 const dispose = $effect.root(() => {
 ${loader.slice(loader.indexOf("\t$effect(() => {"))}
 });
 return {requests,dispose,end(){ended=true;},watchers,toolsLoading(){conversationLoad.value={kind:'tools'};},toolsLoaded(conversation){conversationLoad.value=null;value=conversation;toolsLoadedFor.set(sessionKeyOf(expandedSession));},CapabilityDisabledError,error:()=>conversationError,off:()=>conversationsOff,retry:()=>retryConversation(),refresh(){const work=[...timers.values()];timers.clear();work.forEach(fn=>fn());},value:()=>value,poll:()=>{sessions=sessions.map(s=>({...s}));},wrote(){sessions=sessions.map(s=>({...s,messageCount:(s.messageCount??0)+1}));},timers,select(provider){sessions=[{id:'same',provider}];expandedId=provider+':same';},close(){expandedId=null;}};
}`;
let code = compileModule(ts.transpileModule(source, {compilerOptions:{target:ts.ScriptTarget.ES2022,module:ts.ModuleKind.ES2022}}).outputText, { filename: 'conversation-selection.svelte.js', generate: 'client' }).js.code;
code = code.replace(/from '([^']+)'/g, (_, spec) => `from '${import.meta.resolve(spec)}'`);
const { harness } = await import('data:text/javascript;base64,' + Buffer.from(code).toString('base64'));
const settle = async () => { await Promise.resolve(); await Promise.resolve(); flushSync(); };

test('initial failure is visible, retry succeeds, and stale errors are ignored', async () => {
 const h=harness('opencode');
 try {
  flushSync(); h.requests[0].reject(new Error('OpenCode HTTP 503')); await settle();
  assert.match(h.error(), /503/); assert.equal(h.value(),null);
  h.retry(); flushSync(); assert.equal(h.error(),null); assert.equal(h.requests.length,2);
  const response={sessionId:'same',provider:'opencode',messages:[{content:'recovered'}]};
  h.requests[1].resolve(response); await settle(); assert.equal(h.value(),response);
  h.refresh(); h.select('codex'); flushSync();
  h.requests[2].reject(new Error('stale error')); await settle(); assert.equal(h.error(),null);
 } finally {h.dispose();}
});

test('conversations turned off for remote show the off state, not an error', async () => {
 const h=harness();
 try {
  flushSync(); h.requests[0].reject(new h.CapabilityDisabledError('off')); await settle();
  assert.equal(h.off(),true); assert.equal(h.error(),null); assert.equal(h.value(),null);
  h.select('cursor'); flushSync(); assert.equal(h.off(),false);
 } finally {h.dispose();}
});

test('poll updates neither restart an in-flight load nor erase loaded messages', async () => {
 const h=harness();
 try {
  flushSync(); assert.equal(h.requests.length,1);
  for(let i=0;i<3;i++){h.poll();flushSync();}
  assert.equal(h.requests.length,1);
  const response={sessionId:'same',provider:'codex',messages:[{content:'hello'}]};
  h.requests[0].resolve(response);await settle();
  assert.equal(h.value(),response);
  h.poll();flushSync();assert.equal(h.value(),response);assert.equal(h.requests.length,1);
 } finally {h.dispose();}
});

test('provider switch rejects stale replies and reopening loads again', async () => {
 const h=harness();
 try {
  flushSync();h.select('cursor');flushSync();assert.equal(h.requests.length,2);
  h.requests[0].resolve({sessionId:'same',provider:'codex',messages:[]});await settle();assert.equal(h.value(),null);
  const response={sessionId:'same',provider:'cursor',messages:[{content:'cursor'}]};
  h.requests[1].resolve(response);await settle();assert.equal(h.value(),response);
  h.close();flushSync();assert.equal(h.value(),null);
  h.select('cursor');flushSync();assert.equal(h.requests.length,3);
 } finally {h.dispose();}
});

 test('open preview refreshes serially and discards a response after close', async () => {
 const h=harness('opencode');
 try {
  flushSync(); h.refresh(); assert.equal(h.requests.length,1);
  h.requests[0].resolve({sessionId:'same',provider:'opencode',messages:[{content:'old'}]});await settle();
  h.refresh();assert.equal(h.requests.length,2);
  h.refresh();assert.equal(h.requests.length,2);
  const updated={sessionId:'same',provider:'opencode',messages:[{content:'old'},{content:'reply'}]};
  h.requests[1].resolve(updated);await settle();assert.equal(h.value(),updated);
  h.refresh();assert.equal(h.requests.length,3);
  h.close();flushSync();h.requests[2].resolve(updated);await settle();
  assert.equal(h.value(),null);h.refresh();assert.equal(h.requests.length,3);
 } finally {h.dispose();}
});

test('an open conversation is read again when its session writes, one read at a time', async () => {
 const h=harness('claudeCode');
 const response=n=>({sessionId:'same',provider:'claudeCode',messages:Array.from({length:n},(_,i)=>({content:String(i)}))});
 try {
  flushSync();
  // Written during the first read: read again after it, once.
  h.wrote();flushSync();h.wrote();flushSync();assert.equal(h.requests.length,1);
  h.requests[0].resolve(response(1));await settle();
  assert.equal(h.timers.size,1);h.refresh();assert.equal(h.requests.length,2);
  h.requests[1].resolve(response(2));await settle();assert.equal(h.value().messages.length,2);
  // Nothing written: nothing read.
  h.poll();flushSync();assert.equal(h.timers.size,0);
  h.wrote();flushSync();h.wrote();flushSync();assert.equal(h.timers.size,1);
  h.refresh();assert.equal(h.requests.length,3);
  // A failed read keeps the conversation on screen.
  h.requests[2].reject(new Error('gone'));await settle();assert.equal(h.value().messages.length,2);
  h.wrote();flushSync();h.close();flushSync();assert.equal(h.timers.size,0);assert.equal(h.value(),null);
 } finally {h.dispose();}
});

test('what was written while the tools loaded is read, with the tools', async () => {
 const h=harness('claudeCode');
 const response=(n,tools)=>({sessionId:'same',provider:'claudeCode',tools,messages:Array.from({length:n},(_,i)=>({content:String(i)}))});
 try {
  flushSync();h.requests[0].resolve(response(1));await settle();
  // Read without tools before the older read with tools lands on top of it.
  h.toolsLoading();h.wrote();flushSync();h.refresh();h.requests[1].resolve(response(2));await settle();
  h.toolsLoaded(response(1,true));
  assert.equal(h.timers.size,1);h.refresh();
  assert.equal(h.requests[2].tools,true);h.requests[2].resolve(response(2,true));await settle();
  assert.equal(h.value().messages.length,2);assert.equal(h.timers.size,0);
 } finally {h.dispose();}
 const late=harness('claudeCode');
 try {
  flushSync();late.requests[0].resolve(response(1));await settle();
  // Still being read without tools when the tools land: dropped, read again.
  late.toolsLoading();late.wrote();flushSync();late.refresh();late.toolsLoaded(response(1,true));
  late.requests[1].resolve(response(2));await settle();
  assert.equal(late.value().messages.length,1);
  assert.equal(late.timers.size,1);late.refresh();
  late.requests[2].resolve(response(2,true));await settle();assert.equal(late.value().messages.length,2);
  // Tools of a session that wrote nothing: no second read.
  late.toolsLoading();late.toolsLoaded(response(2,true));assert.equal(late.timers.size,0);
  late.close();flushSync();assert.equal(late.watchers.size,0);
 } finally {late.dispose();}
});

test('a session that ends is read one last time', async () => {
 const h=harness('claudeCode');
 try {
  flushSync();h.requests[0].resolve({sessionId:'same',provider:'claudeCode',messages:[]});await settle();
  h.end();flushSync();assert.equal(h.timers.size,1);h.refresh();
  const last={sessionId:'same',provider:'claudeCode',messages:[{content:'last words'}]};
  h.requests[1].resolve(last);await settle();
  assert.equal(h.value(),last);h.poll();flushSync();assert.equal(h.timers.size,0);
 } finally {h.dispose();}
});

test('switching sessions starts the new one once', async () => {
 const h=harness('claudeCode');
 try {
  flushSync();h.select('codex');flushSync();
  assert.equal(h.requests.length,2);assert.equal(h.timers.size,0);
  h.requests[1].resolve({sessionId:'same',provider:'codex',messages:[]});await settle();
  assert.equal(h.timers.size,0);
 } finally {h.dispose();}
});

const slidingSource = readFileSync(new URL('../src/lib/slidingWindow.svelte.ts', import.meta.url), 'utf8');
let slidingCode = compileModule(ts.transpileModule(slidingSource, {compilerOptions:{target:ts.ScriptTarget.ES2022,module:ts.ModuleKind.ES2022}}).outputText, {filename:'sliding-window.svelte.js',generate:'client'}).js.code;
slidingCode = slidingCode.replace(/from '([^']+)'/g, (_, spec) => `from '${import.meta.resolve(spec)}'`);
const {createSlidingWindow, MAX_VISIBLE} = await import('data:text/javascript;base64,'+Buffer.from(slidingCode).toString('base64'));
test('following new replies advances the visible tail without unbounded rendering', () => {
 const sw=createSlidingWindow();sw.reset(2);
 const messages=Array.from({length:3},(_,i)=>({content:String(i)}));
 sw.followLatest(3);assert.equal(sw.sliceMessages(messages).at(-1).content,'2');
 sw.followLatest(1000);assert.equal(sw.endIndex,1000);assert.ok(sw.endIndex-sw.startIndex<=MAX_VISIBLE);
});


test('local providers load once and allow manual retry without scheduling full reparses', async () => {
 for (const provider of ['claudeCode', 'codex', 'cursor', 'pi']) {
  const h = harness(provider);
  try {
   flushSync();
   h.requests[0].reject(new Error('temporary read failure')); await settle();
   h.refresh(); assert.equal(h.requests.length, 1, provider);
   h.retry(); flushSync(); assert.equal(h.requests.length, 2, provider);
   const response = {sessionId:'same', provider, messages:[{content:'loaded'}]};
   h.requests[1].resolve(response); await settle();
   for (let i = 0; i < 3; i++) { h.poll(); flushSync(); h.refresh(); }
   assert.equal(h.requests.length, 2, provider);
   assert.equal(h.value(), response);
  } finally { h.dispose(); }
 }
});
