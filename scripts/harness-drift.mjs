// Daily harness version check (roadmap M3).
//
// For each provider in src-tauri/core/tests/corpus, compares the harness
// version the corpus record was written by (`harnessVersion` in
// manifest.json: the last version c9watch is verified against) with the
// latest released version, looked up from a public source that needs no
// account (`latestVersionSource` in the same manifest).
//
// Run it locally:  node scripts/harness-drift.mjs
// It prints a Markdown table, and also appends it to $GITHUB_STEP_SUMMARY
// when that is set.
//
// Exit code: 0 when the check ran, also when a harness is behind and when a
// lookup for one provider fails (the table says "unknown"). 1 only when the
// check itself is broken: a manifest is missing or unreadable, or no lookup
// at all returned a version.
import { appendFileSync, readFileSync } from 'node:fs';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';

export const PROVIDERS = ['claude-code', 'codex', 'cursor', 'pi', 'opencode'];

const LABELS = {
  'claude-code': 'Claude Code',
  codex: 'Codex',
  cursor: 'Cursor',
  pi: 'Pi',
  opencode: 'OpenCode'
};

const root = fileURLToPath(new URL('..', import.meta.url));
export const CORPUS_DIR = join(root, 'src-tauri/core/tests/corpus');

/** Reads the five manifests. Throws when one is missing or malformed. */
export function readManifests(corpusDir = CORPUS_DIR, read = readFileSync) {
  return PROVIDERS.map((provider) => {
    const path = join(corpusDir, provider, 'manifest.json');
    let manifest;
    try {
      manifest = JSON.parse(read(path, 'utf8'));
    } catch (error) {
      throw new Error(`${provider}: cannot read ${path}: ${error.message}`);
    }
    return entryFromManifest(provider, manifest);
  });
}

/** The fields of one manifest that the check uses. Throws when one is wrong. */
export function entryFromManifest(provider, manifest) {
  const fail = (message) => {
    throw new Error(`${provider}/manifest.json: ${message}`);
  };
  if (manifest === null || typeof manifest !== 'object') fail('is not an object');
  if (manifest.provider !== provider) fail(`\`provider\` must be "${provider}"`);
  if (!('harnessVersion' in manifest)) fail('needs `harnessVersion` (a string, or null when the record does not say)');
  const verified = manifest.harnessVersion;
  if (verified !== null && (typeof verified !== 'string' || verified === '')) {
    fail('`harnessVersion` must be a non-empty string or null');
  }
  const source = manifest.latestVersionSource;
  if (source === null || typeof source !== 'object') fail('needs `latestVersionSource`');
  if (source.type === 'npm') {
    if (typeof source.package !== 'string' || source.package === '') fail('`latestVersionSource.package` is missing');
  } else if (source.type === 'cursor-install-script') {
    if (typeof source.url !== 'string' || !source.url.startsWith('https://')) fail('`latestVersionSource.url` must be an https URL');
  } else {
    fail(`unknown \`latestVersionSource.type\` ${JSON.stringify(source.type)}`);
  }
  const samples = manifest.samples;
  if (!Array.isArray(samples) || samples.length === 0) fail('needs at least one sample');
  // A sample without an expected status is loaded by a test but not replayed for status.
  const blocked = samples.find((sample) => typeof sample.expectedStatus !== 'string');
  return {
    provider,
    label: LABELS[provider],
    verified,
    source,
    replay: blocked ? `rows only (${blocked.statusReplay ?? 'no status replay'})` : 'status replay'
  };
}

/** Where a manifest's source is fetched from, and how the version is read. */
export function lookupPlan(source) {
  if (source.type === 'npm') {
    const tag = source.distTag ?? 'latest';
    return {
      url: `https://registry.npmjs.org/${source.package.replace('/', '%2f')}/${tag}`,
      describe: `npm \`${source.package}\` (${tag})`,
      parse: parseNpmVersion
    };
  }
  return { url: source.url, describe: `install script ${source.url}`, parse: parseCursorInstallScript };
}

export function parseNpmVersion(body) {
  let parsed;
  try {
    parsed = JSON.parse(body);
  } catch {
    return null;
  }
  const version = parsed?.version;
  return typeof version === 'string' && /^\d/.test(version) ? version : null;
}

/** The Cursor CLI installer downloads `downloads.cursor.com/lab/<version>/...`. */
export function parseCursorInstallScript(body) {
  const match = /downloads\.cursor\.com\/lab\/(\d[0-9A-Za-z.-]*)\//.exec(body);
  return match ? match[1] : null;
}

/**
 * Looks up the latest released version. Never throws: a failed or
 * unreadable lookup returns `{ latest: null, error }`.
 */
export async function lookupLatest(source, { fetchImpl = fetch, attempts = 3, waitMs = 2000 } = {}) {
  const plan = lookupPlan(source);
  let error = 'no attempt made';
  for (let attempt = 1; attempt <= attempts; attempt += 1) {
    try {
      const response = await fetchImpl(plan.url, {
        headers: { accept: 'application/json, text/plain, */*', 'user-agent': 'harness-drift-check' },
        signal: AbortSignal.timeout(20_000)
      });
      if (response.ok) {
        const latest = plan.parse(await response.text());
        // A reply without a version will not change on a retry.
        return latest ? { latest, error: null } : { latest: null, error: 'no version in the reply' };
      }
      error = `HTTP ${response.status}`;
      if (response.status === 404) break;
    } catch (cause) {
      error = cause?.cause?.code ?? cause?.name ?? 'request failed';
    }
    if (attempt < attempts) await new Promise((resolve) => setTimeout(resolve, waitMs * attempt));
  }
  return { latest: null, error };
}

/** Leading dot-separated numbers of a version: "2.1.329" → [2, 1, 329]. */
export function versionParts(version) {
  const match = /^\d+(\.\d+)*/.exec(version ?? '');
  return match ? match[0].split('.').map(Number) : null;
}

const PART_NAMES = ['major', 'minor', 'patch'];

/**
 * Compares the last verified version with the latest released one.
 * `state` is one of: current, behind, ahead, not-recorded, unknown.
 */
export function compareVersions(verified, latest) {
  if (latest === null) return { state: 'unknown', text: 'unknown (lookup failed)' };
  if (verified === null) return { state: 'not-recorded', text: 'cannot compare (version not recorded)' };
  const a = versionParts(verified);
  const b = versionParts(latest);
  if (!a || !b) return { state: 'unknown', text: 'unknown (version not understood)' };
  for (let i = 0; i < Math.max(a.length, b.length); i += 1) {
    const diff = (b[i] ?? 0) - (a[i] ?? 0);
    if (diff === 0) continue;
    const part = PART_NAMES[i] ?? `part ${i + 1}`;
    return diff > 0
      ? { state: 'behind', text: `behind: ${part} +${diff}` }
      : { state: 'ahead', text: 'ahead of the latest release' };
  }
  // Same numbers, different text: a pre-release or build suffix.
  return verified === latest
    ? { state: 'current', text: 'up to date' }
    : { state: 'unknown', text: 'same numbers, different suffix' };
}

/** One table row per manifest entry. */
export function buildRows(entries, lookups) {
  return entries.map((entry, i) => {
    const { latest, error } = lookups[i];
    return {
      ...entry,
      latest,
      error,
      sourceText: lookupPlan(entry.source).describe,
      ...compareVersions(entry.verified, latest)
    };
  });
}

const cell = (text) => String(text).replaceAll('|', '\\|').replaceAll('\n', ' ');

export function renderSummary(rows, date) {
  const behind = rows.filter((row) => row.state === 'behind');
  const unknown = rows.filter((row) => row.state === 'unknown');
  const lines = [
    `## Harness versions (${date})`,
    '',
    '| Harness | Last verified (corpus) | Latest released | Status | Corpus test | Source of latest |',
    '|---|---|---|---|---|---|'
  ];
  for (const row of rows) {
    lines.push(
      `| ${[
        row.label,
        row.verified ?? 'not recorded',
        row.latest ?? `unknown (${row.error})`,
        row.text,
        row.replay,
        row.sourceText
      ]
        .map(cell)
        .join(' | ')} |`
    );
  }
  lines.push('');
  lines.push(
    behind.length === 0
      ? 'No harness is known to be behind.'
      : `Behind: ${behind.map((row) => `${row.label} (${row.verified} → ${row.latest})`).join(', ')}.`
  );
  if (unknown.length > 0) {
    lines.push(`Could not compare: ${unknown.map((row) => row.label).join(', ')}.`);
  }
  lines.push('');
  lines.push(
    '"Last verified" is the harness version that wrote the record in `src-tauri/core/tests/corpus`. ' +
      'A harness that is behind does not fail this workflow; refresh its corpus record to catch up.'
  );
  return `${lines.join('\n')}\n`;
}

/** 1 when the check itself is broken: every lookup failed. */
export function exitCode(rows) {
  return rows.length > 0 && rows.every((row) => row.latest === null) ? 1 : 0;
}

export async function main({ env = process.env, write = (text) => process.stdout.write(text), fetchImpl = fetch } = {}) {
  const entries = readManifests();
  const lookups = await Promise.all(entries.map((entry) => lookupLatest(entry.source, { fetchImpl })));
  const rows = buildRows(entries, lookups);
  const summary = renderSummary(rows, new Date().toISOString().slice(0, 10));
  write(summary);
  if (env.GITHUB_STEP_SUMMARY) appendFileSync(env.GITHUB_STEP_SUMMARY, summary);
  const code = exitCode(rows);
  if (code !== 0) write('error: no lookup returned a version; the check could not run\n');
  return code;
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  main().then(
    (code) => {
      process.exitCode = code;
    },
    (error) => {
      console.error(`error: ${error.message}`);
      process.exitCode = 1;
    }
  );
}
