// Checks that every IPC contract string has both a producer and a consumer:
// Tauri events, Tauri commands, and WebSocket client requests.
// A name on only one side is dead surface (or a broken feature).
// Also checks the schema that classes session fields for remote clients.
import assert from 'node:assert/strict';
import { readFileSync, readdirSync, statSync } from 'node:fs';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { test } from 'node:test';

const root = fileURLToPath(new URL('..', import.meta.url));

function files(dir, exts) {
  const out = [];
  for (const name of readdirSync(dir)) {
    const path = join(dir, name);
    if (statSync(path).isDirectory()) out.push(...files(path, exts));
    else if (exts.some((ext) => name.endsWith(ext))) out.push(path);
  }
  return out;
}

const frontend = files(join(root, 'src'), ['.ts', '.svelte'])
  .map((path) => readFileSync(path, 'utf8'))
  .join('\n');
// The GUI shell and the core crate (D32 workspace).
const backend = ['src-tauri/src', 'src-tauri/core/src']
  .flatMap((dir) => files(join(root, dir), ['.rs']))
  .map((path) => readFileSync(path, 'utf8'))
  .join('\n');
const libRs = readFileSync(join(root, 'src-tauri/src/lib.rs'), 'utf8');
const webServer = readFileSync(join(root, 'src-tauri/src/web_server.rs'), 'utf8');

const matches = (text, re) => new Set([...text.matchAll(re)].map((m) => m[1]));
const sorted = (set) => [...set].sort();

test('every Tauri event is both emitted and listened to', () => {
  const listened = matches(frontend, /\blisten(?:<.*?>)?\(\s*'([a-z][a-z0-9-]*)'/g);
  const emitted = matches(backend, /\.emit\(\s*"([a-z][a-z0-9-]*)"/g);
  assert.deepEqual(sorted(listened), sorted(emitted));
});

test('every registered Tauri command is invoked, and every invoke is registered', () => {
  const handler = libRs.match(/generate_handler!\[([\s\S]*?)\]/);
  assert.ok(handler, 'generate_handler! not found in lib.rs');
  const registered = new Set(
    handler[1]
      .split(',')
      .map((entry) => entry.trim().split('::').pop())
      .filter(Boolean)
  );
  const invoked = matches(frontend, /\binvoke(?:<.*?>)?\(\s*'([a-z_0-9]+)'/g);
  for (const name of invoked) assert.ok(registered.has(name), `invoked but not registered: ${name}`);
  for (const name of registered) assert.ok(invoked.has(name), `registered but never invoked: ${name}`);
});

test('data-layer commands have capabilities for each supported window', () => {
  const data = files(join(root, 'src/lib/data'), ['.ts'])
    .map(path => readFileSync(path, 'utf8')).join('\n');
  for (const call of data.matchAll(/\binvoke(?:<.*?>)?\(\s*([^\s])/g)) {
    assert.equal(call[1], "'", 'data-layer invoke must name a literal command for capability checking');
  }
  const invoked = matches(data, /\binvoke(?:<.*?>)?\(\s*'([a-z_0-9]+)'/g);
  const build = readFileSync(join(root, 'src-tauri/build.rs'), 'utf8');
  const manifest = build.match(/AppManifest::new\(\)\.commands\(&\[([\s\S]*?)\]/);
  assert.ok(manifest, 'Tauri app command manifest not found');
  const generated = matches(manifest[1], /"([a-z_0-9]+)"/g);
  // The popover exposes session/usage reads and native open actions only.
  // New data commands default to requiring both windows: a narrower surface
  // needs an explicit decision here instead of silently escaping the gate.
  const mainOnly = new Set([
    'deep_search_sessions', 'stop_session', 'rename_session',
    'save_temp_image', 'reveal_in_file_manager', 'get_server_info',
    'create_pairing_code', 'forget_paired_clients', 'get_remote_access',
    'set_remote_access', 'get_debug_logs', 'opencode_connection_status',
    'opencode_connect', 'get_notification_preferences',
    'save_notification_preferences', 'test_native_notification',
    // The timeline is a panel of the expanded card, which only the main
    // window has.
    'get_session_activity',
    // The REVIEW tab is a main-window tab.
    'get_review_queue', 'mark_session_reviewed', 'mark_sessions_reviewed', 'get_review_flag_rules', 'set_review_flag_rules',
    'get_session_changes', 'open_in_editor', 'open_diff_tool', 'get_git_diff_tool',
    // The local index is managed from the main window's Settings only.
    'get_local_index_status', 'get_gone_session_activity',
    'preview_local_index_retention', 'set_local_index_retention',
    'clear_local_index',
    // Harness health (roadmap M2): Settings › About and the Monitor hint.
    'get_harness_doctor'
  ]);
  for (const command of mainOnly) assert.ok(invoked.has(command), `stale main-only command: ${command}`);
  for (const [file, window] of [['default.json', 'main'], ['popover.json', 'popover']]) {
    const capability = JSON.parse(readFileSync(join(root, 'src-tauri/capabilities', file), 'utf8'));
    assert.ok(capability.windows.includes(window), `${file} must apply to ${window}`);
    const permissions = new Set(capability.permissions);
    for (const command of invoked) {
      assert.ok(generated.has(command), `no generated ACL permission for ${command}`);
      const permission = `allow-${command.replaceAll('_', '-')}`;
      if (window === 'popover' && mainOnly.has(command)) {
        assert.ok(!permissions.has(permission), `popover must not gain ${permission}`);
      } else {
        assert.ok(permissions.has(permission), `${window} is missing ${permission}`);
      }
    }
  }
});

// Requests the server still parses only to answer "removed"; the frontend
// must not send them.
const REMOVED_WS_REQUESTS = new Set(['stopSession']);

test('every WebSocket client request is sent by the frontend, and vice versa', () => {
  const clientEnum = webServer.match(/enum ClientMsg \{([\s\S]*?)\n\}/);
  assert.ok(clientEnum, 'ClientMsg not found in web_server.rs');
  const handled = matches(clientEnum[1], /#\[serde\(rename = "([A-Za-z.]+)"\)\]\s*[A-Z]/g);
  const requested = matches(frontend, /wsClient\.request(?:<.*?>)?\(\s*'([A-Za-z.]+)'/g);
  for (const name of REMOVED_WS_REQUESTS) {
    assert.ok(handled.has(name), `removed request no longer parsed: ${name}`);
    handled.delete(name);
    assert.ok(!frontend.includes(`'${name}'`), `frontend still sends removed request: ${name}`);
  }
  assert.ok(handled.has('session.stop') && requested.has('session.stop'));
  assert.deepEqual(sorted(requested), sorted(handled));
});

test('stop_session is invoked with a session key, not a bare pid', () => {
  const call = frontend.match(/\binvoke(?:<.*?>)?\(\s*'stop_session',\s*\{([^}]*)\}/);
  assert.ok(call, "invoke('stop_session', {...}) not found");
  const keys = call[1].split(',').map((entry) => entry.split(':')[0].trim());
  assert.ok(keys.includes('sessionKey'), `stop_session args: ${keys.join(', ')}`);
  assert.match(libRs, /async fn stop_session\([^)]*session_key: String/);
});

test('set_local_index_retention is invoked with the digest of the preview the user confirmed', () => {
  const call = frontend.match(/\binvoke(?:<.*?>)?\(\s*'set_local_index_retention',\s*\{([^}]*)\}/);
  assert.ok(call, "invoke('set_local_index_retention', {...}) not found");
  const keys = call[1].split(',').map((entry) => entry.split(':')[0].trim());
  assert.deepEqual(keys, ['days', 'confirm', 'expectedDigest']);
  const commands = readFileSync(join(root, 'src-tauri/src/local_index_commands.rs'), 'utf8');
  assert.match(commands, /async fn set_local_index_retention\([^)]*days: Option<u32>,\s*confirm: bool,\s*expected_digest: String,?\s*\)/);
});

const fields = JSON.parse(readFileSync(join(root, 'src-tauri/core/src/gateway/session_fields.json'), 'utf8'));

test('every field-class $ref resolves', () => {
  const refs = matches(JSON.stringify(fields), /"\$ref":"#\/\$defs\/([A-Za-z0-9]+)"/g);
  assert.ok(refs.size > 0);
  for (const name of refs) assert.ok(name in fields.$defs, `dangling $ref ${name}`);
});

test('alert notification fields are not conversation fields', () => {
  // Alerts (M11) must reach web clients without conversation access.
  const props = fields.$defs.NotificationEvent.properties;
  assert.equal(props.alert?.['x-sensitivity'], 'public');
  assert.deepEqual(props.alert?.enum, ['stalled', 'waiting', 'cost', 'error']);
  assert.equal(props.alertText?.['x-sensitivity'], 'metadata');
  const polling = readFileSync(join(root, 'src-tauri/core/src/engine/poll.rs'), 'utf8');
  assert.match(polling, /json\["alertText"\] = serde_json::json!\(alert\.label\(\)\)/);
});

test('every session and notification field has an x-sensitivity class', () => {
  assert.ok(fields.$defs.SessionView && fields.$defs.NotificationEvent);
  const classes = new Set(['public', 'metadata', 'conversation']);
  const missing = [];
  for (const [name, def] of Object.entries(fields.$defs)) {
    const maps = [def.properties, ...[...(def.oneOf ?? []), ...(def.anyOf ?? [])].map((v) => v.properties)];
    for (const props of maps.filter(Boolean))
      for (const [field, s] of Object.entries(props))
        if (!classes.has(s?.['x-sensitivity'])) missing.push(`${name}.${field}`);
  }
  assert.deepEqual(missing, [], 'fields without x-sensitivity');
});
