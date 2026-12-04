// The frontend's provider lists follow the harness registry (roadmap M7):
// the same providers, in the same order, with the same names. The lists
// stay copies because some of these modules are loaded on their own (as
// data URLs) by other tests and keep no runtime imports; this test is what
// keeps them in step. The Rust side pins the registry to the adapters
// (`session::adapters::tests::adapters_follow_the_harness_registry`).
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import { moduleUrl } from './typescript-fixture.mjs';

const text = (path) => readFileSync(new URL(path, import.meta.url), 'utf8');
const registry = JSON.parse(text('../src-tauri/core/src/harness/registry.json'));
const ids = registry.providers.map((p) => p.provider);
const labels = registry.providers.map((p) => p.label);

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

test('provider.ts PROVIDERS: ids, badge labels and filter labels', async () => {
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
});

test('types.ts SessionProvider is the registry, in order, then the reports-only providers', () => {
  assert.deepEqual(quoted(text('../src/lib/types.ts'), /export type SessionProvider = ([^;]+);/, 'SessionProvider'), allIds);
});

test('provider.ts knows the reports-only providers, with their badges', async () => {
  const provider = await import(moduleUrl('../src/lib/provider.ts'));
  for (const { id, label } of REPORTS_ONLY) {
    assert.ok(provider.isKnownProvider(id), id);
    assert.equal(provider.providerLabel(id), label.toUpperCase());
    assert.ok(!provider.PROVIDERS.some((p) => p.id === id), id);
  }
});

test('session-tree.ts Provider and PROVIDERS are the registry, in order', () => {
  const source = text('../src/lib/session-tree.ts');
  assert.deepEqual(quoted(source, /type Provider = ([^;]+);/, 'Provider'), ids);
  assert.deepEqual(quoted(source, /const PROVIDERS: readonly string\[\] = \[([^\]]+)\]/, 'PROVIDERS'), ids);
});

test('session-utils.ts STALE_PROVIDER_NAMES are the registry labels', () => {
  const source = text('../src/lib/session-utils.ts');
  const body = source.match(/const STALE_PROVIDER_NAMES: Record<SessionProvider, string> = \{([^}]+)\}/);
  assert.ok(body, 'STALE_PROVIDER_NAMES not found');
  const pairs = [...body[1].matchAll(/(\w+): '([^']*)'/g)].map((m) => [m[1], m[2]]);
  assert.deepEqual(
    pairs,
    allIds.map((id, i) => [id, allLabels[i]])
  );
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
