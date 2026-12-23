// The frontend's provider lists come from the harness registry (roadmap M7,
// M9): `provider.ts`, `types.ts`, `session-tree.ts` and `session-utils.ts`
// read `src-tauri/core/src/harness/registry.json` and keep no list of their
// own, so a new provider is one registry entry and touches none of them.
// The node test loader inlines that JSON import (`typescript-fixture.mjs`),
// so the modules still load alone. The Rust side pins the registry to the
// adapters (`session::adapters::tests::adapters_follow_the_harness_registry`).
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import { dataUrl, moduleUrl } from './typescript-fixture.mjs';

const text = (path) => readFileSync(new URL(path, import.meta.url), 'utf8');
const REGISTRY_IMPORT = '../../src-tauri/core/src/harness/registry.json';
const registry = JSON.parse(text('../src-tauri/core/src/harness/registry.json'));
const ids = registry.providers.map((p) => p.provider);
const labels = registry.providers.map((p) => p.label);

/** A registry with one more provider than the real one, as a JSON module. */
const SIXTH = { provider: 'sixthHarness', label: 'Sixth Harness', shortLabel: 'SIX', color: { text: '#ffffff', fill: '#999999' } };
const withSixth = dataUrl(
  `export default ${JSON.stringify({ ...registry, providers: [...registry.providers, SIXTH] })};`
);

// The reports-only providers (roadmap M10): sessions known only from
// `c9watch report`. Not harnesses, so not in registry.json (nor in
// `doctor`), and not in `PROVIDERS` (no filter entry); the lists of every
// provider a card can have add them after the registry's. The Rust side
// pins the same list (`adapters_follow_the_harness_registry`) and its
// badge (`badge_labels_are_the_frontend_and_widget_labels`).
const REPORTS_ONLY = [{ id: 'reported', label: 'Reported' }];
const allIds = [...ids, ...REPORTS_ONLY.map((p) => p.id)];
const allLabels = [...labels, ...REPORTS_ONLY.map((p) => p.label)];

/** The quoted strings of the first match of `re` in `source`, in order. */
function quoted(source, re, what) {
  const match = source.match(re);
  assert.ok(match, `${what} not found`);
  return [...match[1].matchAll(/'([^']*)'/g)].map((m) => m[1]);
}

test('provider.ts PROVIDERS: ids, badge labels, filter labels and short labels', async () => {
  const provider = await import(moduleUrl('../src/lib/provider.ts'));
  assert.deepEqual(
    provider.PROVIDERS.map((p) => p.id),
    ids
  );
  // The badge is the label in capitals, as `ProviderAdapter::badge_label`
  // gives the macOS widget.
  assert.deepEqual(
    provider.PROVIDERS.map((p) => p.label),
    labels.map((l) => l.toUpperCase())
  );
  assert.deepEqual(
    provider.PROVIDERS.map((p) => p.filterLabel),
    labels
  );
  assert.deepEqual(
    ids.map((id) => provider.providerShortLabel(id)),
    registry.providers.map((p) => p.shortLabel)
  );
});

test('types.ts SessionProvider is the registry, in order, then the reports-only providers', () => {
  const source = text('../src/lib/types.ts');
  assert.match(source, /export type SessionProvider =\s*\|?\s*\(typeof import\('\.\.\/\.\.\/src-tauri\/core\/src\/harness\/registry\.json'\)\)\['providers'\]\[number\]\['provider'\]\s*\|/);
  assert.deepEqual(
    quoted(source, /export type SessionProvider =([^;]+);/, 'SessionProvider').filter((s) => !s.endsWith('.json') && !s.startsWith('provider')),
    REPORTS_ONLY.map((p) => p.id)
  );
});

test('provider.ts knows the reports-only providers, with their badges', async () => {
  const provider = await import(moduleUrl('../src/lib/provider.ts'));
  for (const { id, label } of REPORTS_ONLY) {
    assert.ok(provider.isKnownProvider(id), id);
    assert.equal(provider.providerLabel(id), label.toUpperCase());
    assert.ok(!provider.PROVIDERS.some((p) => p.id === id), id);
  }
  assert.equal(provider.providerShortLabel('reported'), 'REP');
});

// session-tree.ts reads the registry only: a reports-only session is keyed
// as an unknown provider's (Claude Code's), as before M9.
test('session-tree.ts providers are the registry, in order', async () => {
  const tree = await import(moduleUrl('../src/lib/session-tree.ts'));
  const key = (provider) => tree.buildSessionTree([{ id: 'one', provider, agentKind: 'root' }], new Map())[0].key;
  for (const id of ids) assert.equal(key(id), `${id}:one`);
  for (const { id } of REPORTS_ONLY) assert.equal(key(id), 'claudeCode:one');
});

test('session-utils.ts STALE_PROVIDER_NAMES are the registry labels, then the reports-only ones', async () => {
  const utils = await import(moduleUrl('../src/lib/session-utils.ts'));
  assert.match(
    utils.staleSessionsNotice({ staleProviders: allIds }),
    new RegExp(`^${allLabels.join(', ')} session detection is failing\\.`)
  );
});

// The values M7 pinned by hand, before the lists were read from the
// registry: moving them changed nothing for the five providers.
test('the five providers keep their labels', async () => {
  const provider = await import(moduleUrl('../src/lib/provider.ts'));
  assert.deepEqual(
    provider.PROVIDERS.slice(0, 5).map((p) => [p.id, p.label, p.filterLabel, provider.providerShortLabel(p.id)]),
    [
      ['claudeCode', 'CLAUDE CODE', 'Claude Code', 'CC'],
      ['codex', 'CODEX', 'Codex', 'CDX'],
      ['cursor', 'CURSOR', 'Cursor', 'CUR'],
      ['pi', 'PI', 'Pi', 'PI'],
      ['opencode', 'OPENCODE', 'OpenCode', 'OC']
    ]
  );
  assert.equal(provider.providerShortLabel('notAProvider'), 'CC');
  assert.equal(provider.providerLabel('notAProvider'), 'CLAUDE CODE');
  const utils = await import(moduleUrl('../src/lib/session-utils.ts'));
  assert.match(
    utils.staleSessionsNotice({ staleProviders: ['claudeCode', 'codex', 'cursor', 'pi', 'opencode'] }),
    /^Claude Code, Codex, Cursor, Pi, OpenCode session detection is failing\./
  );
});

test('a provider added to the registry reaches every list without an edit', async () => {
  const imports = { [REGISTRY_IMPORT]: withSixth };
  const provider = await import(moduleUrl('../src/lib/provider.ts', imports));
  assert.equal(provider.PROVIDERS.at(-1).id, SIXTH.provider);
  assert.equal(provider.isKnownProvider(SIXTH.provider), true);
  assert.equal(provider.providerOf({ provider: SIXTH.provider }), SIXTH.provider);
  assert.equal(provider.providerLabel(SIXTH.provider), 'SIXTH HARNESS');
  assert.equal(provider.providerFilterLabel(SIXTH.provider), 'Sixth Harness');
  assert.equal(provider.providerShortLabel(SIXTH.provider), 'SIX');

  const utils = await import(moduleUrl('../src/lib/session-utils.ts', imports));
  assert.match(utils.staleSessionsNotice({ staleProviders: [SIXTH.provider] }), /^Sixth Harness session detection/);

  const tree = await import(moduleUrl('../src/lib/session-tree.ts', imports));
  const nodes = tree.buildSessionTree([{ id: 'one', provider: SIXTH.provider, agentKind: 'root' }], new Map());
  assert.equal(nodes[0].key, `${SIXTH.provider}:one`);

  // Without the entry the same session is read as Claude Code's (the
  // frontend's rule for an unknown provider).
  const real = await import(moduleUrl('../src/lib/session-tree.ts'));
  assert.equal(
    real.buildSessionTree([{ id: 'one', provider: SIXTH.provider, agentKind: 'root' }], new Map())[0].key,
    'claudeCode:one'
  );
});

test('types.ts, session-tree.ts and session-utils.ts keep no provider list', () => {
  assert.match(text('../src/lib/types.ts'), /export type SessionProvider =\s*\|?\s*\(typeof import\('\.\.\/\.\.\/src-tauri\/core\/src\/harness\/registry\.json'\)\)/);
  for (const path of ['../src/lib/types.ts', '../src/lib/session-tree.ts', '../src/lib/session-utils.ts', '../src/lib/provider.ts']) {
    const source = text(path);
    // A list would name the last providers; the code names Claude Code (the
    // default) and a few providers' own rules, never OpenCode and Pi together.
    assert.ok(!(source.includes("'opencode'") && source.includes("'pi'")), `${path} lists providers`);
  }
});

// A label with no colour of its own gets the default (`textMuted`), so a
// new provider need not touch the widget; a colour for a label that is
// not a badge would never be used.
test('the macOS widget colours only badge labels', () => {
  const source = text('../macos-widget/Widget/Theme.swift');
  const body = source.match(/static func providerColor\(_ label: String\) -> Color \{([\s\S]*?)default:/);
  assert.ok(body, 'Theme.providerColor not found');
  const cases = [...body[1].matchAll(/case "([^"]+)"/g)].map((m) => m[1]);
  assert.ok(cases.length > 0);
  const badges = allLabels.map((l) => l.toUpperCase());
  for (const label of cases) assert.ok(badges.includes(label), label);
});

// The same in the app: the badge's base colour is the muted one, and only
// the providers with a colour of their own get a class.
test('the app badge is in the registry colour, and muted for a source without one', () => {
  const source = text('../src/lib/components/ProviderBadge.svelte');
  assert.match(source, /\.provider-badge, \.surface-badge \{[^}]*color: var\(--text-muted\);/);
  assert.doesNotMatch(source, /\t\.provider-badge \{ color:/);
  // No per-provider rule: the colour comes from the registry (`providerColor`).
  assert.doesNotMatch(source, /\.provider-badge\.(claudeCode|codex|cursor|pi|opencode)\b/);
  assert.match(source, /class:colored=\{color !== null\} style:--provider-color=\{color\}/);
  assert.match(source, /\.provider-badge\.colored \{ color: var\(--provider-color\);/);
});

// `features` and `resumeCommand` are the registry's; the Rust side pins the
// features to the adapters (`features_are_the_adapters_capabilities`).
test('provider.ts features and resume commands are the registry\'s', async () => {
  const provider = await import(moduleUrl('../src/lib/provider.ts'));
  for (const entry of registry.providers) {
    for (const feature of ['activity', 'review']) {
      assert.equal(provider.providerHas(entry.provider, feature), (entry.features ?? []).includes(feature), `${entry.provider} ${feature}`);
    }
    assert.equal(provider.PROVIDERS.find((p) => p.id === entry.provider).resumeCommand, entry.resumeCommand ?? null);
  }
  assert.equal(provider.providerHas('reported', 'review'), false);
});
