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
// Exit code: 0 when the check ran. A harness that is behind is not an
// error. A lookup that fails for a passing reason (timeout, network error,
// HTTP 5xx after retries) is not an error either: the table says "unknown"
// and a `::warning::` line is printed. 1 when the check itself is broken: a
// manifest is missing or malformed, or a source has changed for good (HTTP
// 404 or 410, or a reply with no version in it).
//
// Second mode, used by .github/workflows/harness-drift.yml after the corpus
// replay tests ran:
//   node scripts/harness-drift.mjs --check-replay-log <cargo test output> [--cargo-exit <code>]
// It requires every test named in a manifest's `replayTests` to have passed,
// writes a "Corpus replay" block to the summary, and exits 1 otherwise.
import { appendFileSync, readFileSync } from 'node:fs';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';

const root = fileURLToPath(new URL('..', import.meta.url));
export const CORPUS_DIR = join(root, 'src-tauri/core/tests/corpus');

// The providers and their names come from the harness registry (roadmap
// M7), in its order: a provider added there is checked here too. A
// provider with `corpusDir: null` has no real record yet, so no verified
// version to compare; it is listed as not checked.
const HARNESS_REGISTRY = JSON.parse(
  readFileSync(join(root, 'src-tauri/core/src/harness/registry.json'), 'utf8')
);
const WITH_CORPUS = HARNESS_REGISTRY.providers.filter((entry) => entry.corpusDir !== null);
export const PROVIDERS = WITH_CORPUS.map((entry) => entry.corpusDir);
/** Labels of the providers with no corpus yet, in registry order. */
export const WITHOUT_CORPUS = HARNESS_REGISTRY.providers
  .filter((entry) => entry.corpusDir === null)
  .map((entry) => entry.label);

const LABELS = Object.fromEntries(WITH_CORPUS.map((entry) => [entry.corpusDir, entry.label]));

/** A version string this script will compare and print. */
const VERSION = /^\d[0-9A-Za-z.+-]*$/;
export const isVersion = (value) => typeof value === 'string' && value.length <= 64 && VERSION.test(value);

// npm's own rules for new package names, and a dist-tag of the same alphabet.
const NPM_PACKAGE = /^(@[a-z0-9][a-z0-9._-]*\/)?[a-z0-9][a-z0-9._-]*$/;
const NPM_TAG = /^[A-Za-z][A-Za-z0-9._-]*$/;
const RUST_TEST_NAME = /^[A-Za-z_][A-Za-z0-9_]*(::[A-Za-z_][A-Za-z0-9_]*)*$/;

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
  if (verified !== null && !isVersion(verified)) fail('`harnessVersion` must be a version string or null');
  const source = manifest.latestVersionSource;
  if (source === null || typeof source !== 'object') fail('needs `latestVersionSource`');
  if (source.type === 'npm') {
    if (typeof source.package !== 'string' || source.package.length > 214 || !NPM_PACKAGE.test(source.package)) {
      fail('`latestVersionSource.package` is not an npm package name');
    }
    if (source.distTag !== undefined && (typeof source.distTag !== 'string' || !NPM_TAG.test(source.distTag))) {
      fail('`latestVersionSource.distTag` is not an npm dist-tag');
    }
  } else if (source.type === 'cursor-install-script') {
    let url = null;
    try {
      url = new URL(source.url);
    } catch {
      // Reported below.
    }
    if (url === null || url.protocol !== 'https:' || url.username !== '' || url.password !== '') {
      fail('`latestVersionSource.url` must be an https URL');
    }
  } else {
    fail(`unknown \`latestVersionSource.type\` ${JSON.stringify(source.type)}`);
  }
  const samples = manifest.samples;
  if (!Array.isArray(samples) || samples.length === 0) fail('needs at least one sample');
  const replayTests = [];
  for (const sample of samples) {
    const names = sample?.replayTests;
    if (!Array.isArray(names) || names.length === 0) fail('every sample needs a non-empty `replayTests` list');
    for (const name of names) {
      if (typeof name !== 'string' || !RUST_TEST_NAME.test(name)) fail('`replayTests` must hold Rust test paths');
      replayTests.push(name);
    }
  }
  // A sample without an expected status is loaded by a test but not replayed for status.
  const blocked = samples.find((sample) => typeof sample.expectedStatus !== 'string');
  return {
    provider,
    label: LABELS[provider],
    verified,
    source,
    replayTests,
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
  return isVersion(version) ? version : null;
}

/** The Cursor CLI installer downloads `downloads.cursor.com/lab/<version>/...`. */
export function parseCursorInstallScript(body) {
  const match = /downloads\.cursor\.com\/lab\/([^/\s"']+)\//.exec(body);
  return match && isVersion(match[1]) ? match[1] : null;
}

/**
 * Looks up the latest released version. Never throws.
 * Returns `{ latest, error, broken }`. `broken` is true when the source
 * itself has changed (HTTP 404 or 410, or a reply with no version), which a
 * retry tomorrow will not fix. A timeout, a network error or another HTTP
 * status after the retries is `broken: false`.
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
        return latest
          ? { latest, error: null, broken: false }
          : { latest: null, error: 'no version in the reply', broken: true };
      }
      error = `HTTP ${response.status}`;
      if (response.status === 404 || response.status === 410) return { latest: null, error, broken: true };
    } catch (cause) {
      const code = cause?.cause?.code ?? cause?.name;
      error = typeof code === 'string' && /^[A-Za-z0-9_]+$/.test(code) ? code : 'request failed';
    }
    if (attempt < attempts) await new Promise((resolve) => setTimeout(resolve, waitMs * attempt));
  }
  return { latest: null, error, broken: false };
}

const SEMVER =
  /^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)(?:-([0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*))?(?:\+[0-9A-Za-z.-]+)?$/;

/** `{ numbers, pre }` for a semantic version, or null for anything else. */
export function parseSemver(version) {
  const match = SEMVER.exec(version ?? '');
  if (!match) return null;
  return { numbers: [Number(match[1]), Number(match[2]), Number(match[3])], pre: match[4]?.split('.') ?? null };
}

/** Leading dot-separated numbers of a version: "2026.12.02-8b70b6c" → [2026, 12, 2]. */
export function versionParts(version) {
  const match = /^\d+(\.\d+)*/.exec(version ?? '');
  return match ? match[0].split('.').map(Number) : null;
}

/** Semver precedence of two pre-release lists (null = a release, which is higher). */
function comparePre(a, b) {
  if (a === null || b === null) return a === b ? 0 : a === null ? 1 : -1;
  for (let i = 0; i < Math.max(a.length, b.length); i += 1) {
    if (a[i] === undefined) return -1;
    if (b[i] === undefined) return 1;
    const [x, y] = [a[i], b[i]];
    const [nx, ny] = [/^\d+$/.test(x), /^\d+$/.test(y)];
    if (nx && ny && Number(x) !== Number(y)) return Number(x) < Number(y) ? -1 : 1;
    if (nx !== ny) return nx ? -1 : 1;
    if (!nx && x !== y) return x < y ? -1 : 1;
  }
  return 0;
}

const PART_NAMES = ['major', 'minor', 'patch'];

/**
 * Compares the last verified version with the latest released one.
 * `state` is one of: current, behind, ahead, not-recorded, unknown.
 */
export function compareVersions(verified, latest) {
  if (latest === null) return { state: 'unknown', text: 'unknown (lookup failed)' };
  if (verified === null) return { state: 'not-recorded', text: 'cannot compare (version not recorded)' };
  if (verified === latest) return { state: 'current', text: 'same' };
  const ahead = { state: 'ahead', text: 'ahead of the latest release' };
  const a = parseSemver(verified);
  const b = parseSemver(latest);
  if (a && b) {
    for (let i = 0; i < 3; i += 1) {
      const diff = b.numbers[i] - a.numbers[i];
      if (diff > 0) return { state: 'behind', text: `behind: ${PART_NAMES[i]} +${diff}` };
      if (diff < 0) return ahead;
    }
    const pre = comparePre(a.pre, b.pre);
    if (pre < 0) return { state: 'behind', text: 'behind: a pre-release of the latest version' };
    if (pre > 0) return ahead;
    // Only the build metadata differs.
    return { state: 'current', text: 'same' };
  }
  // Not semantic versions (Cursor's builds are dated: 2026.12.02-8b70b6c).
  // The parts have no major/minor/patch meaning, so only the order is given.
  const x = versionParts(verified);
  const y = versionParts(latest);
  if (!x || !y) return { state: 'unknown', text: 'unknown (version not understood)' };
  for (let i = 0; i < Math.max(x.length, y.length); i += 1) {
    const diff = (y[i] ?? 0) - (x[i] ?? 0);
    if (diff > 0) return { state: 'behind', text: 'behind (newer build)' };
    if (diff < 0) return ahead;
  }
  return { state: 'behind', text: 'behind (different build)' };
}

/** One table row per manifest entry. */
export function buildRows(entries, lookups) {
  return entries.map((entry, i) => {
    const { latest, error, broken } = lookups[i];
    return {
      ...entry,
      latest,
      error,
      broken: broken === true,
      sourceText: lookupPlan(entry.source).describe,
      ...compareVersions(entry.verified, latest)
    };
  });
}

/** Text for a Markdown table cell or a summary line: no markup gets through. */
export const cell = (text) =>
  String(text)
    .replaceAll('&', '&amp;')
    .replaceAll('<', '&lt;')
    .replaceAll('>', '&gt;')
    .replaceAll('|', '\\|')
    .replace(/[\r\n]+/g, ' ');

/** Text for a workflow command (`::warning::...`). */
const command = (text) => String(text).replaceAll('%', '%25').replaceAll('\r', '%0D').replaceAll('\n', '%0A');

const failedLookup = (row) =>
  row.broken ? `source changed (${row.error})` : `unknown (${row.error}, will retry tomorrow)`;

/**
 * The job summary. `withoutCorpus`: labels of the harnesses with no
 * corpus record (the registry's, unless a test passes its own).
 */
export function renderSummary(rows, date, withoutCorpus = WITHOUT_CORPUS) {
  const behind = rows.filter((row) => row.state === 'behind');
  const broken = rows.filter((row) => row.latest === null && row.broken);
  const transient = rows.filter((row) => row.latest === null && !row.broken);
  const lines = [
    `## Harness versions (${cell(date)})`,
    '',
    '| Harness | Last verified (corpus) | Latest released | Status | Corpus test | Source of latest |',
    '|---|---|---|---|---|---|'
  ];
  for (const row of rows) {
    lines.push(
      `| ${[
        row.label,
        row.verified ?? 'not recorded',
        row.latest ?? failedLookup(row),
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
      : `Behind: ${behind.map((row) => cell(`${row.label} (${row.verified} → ${row.latest})`)).join(', ')}.`
  );
  if (withoutCorpus.length > 0) {
    lines.push(`Not checked (no real record in the corpus yet): ${withoutCorpus.map(cell).join(', ')}.`);
  }
  if (transient.length > 0) {
    lines.push(
      `⚠️ Lookup failed, not compared today: ${transient.map((row) => cell(`${row.label} (${row.error})`)).join(', ')}.`
    );
  }
  if (broken.length > 0) {
    lines.push(
      `❌ Version source no longer works: ${broken.map((row) => cell(`${row.label} (${row.error})`)).join(', ')}. ` +
        'Fix `latestVersionSource` in the manifest or the parser in `scripts/harness-drift.mjs`. This fails the workflow.'
    );
  }
  lines.push('');
  lines.push(
    '"Last verified" is the harness version that wrote the record in `src-tauri/core/tests/corpus`. ' +
      'A harness that is behind does not fail this workflow; refresh its corpus record to catch up.'
  );
  return `${lines.join('\n')}\n`;
}

/** One workflow annotation per failed lookup. */
export function annotations(rows) {
  return rows
    .filter((row) => row.latest === null)
    .map((row) =>
      row.broken
        ? `::error::${command(`${row.label}: the version source no longer works (${row.error}): ${lookupPlan(row.source).url}`)}`
        : `::warning::${command(`${row.label}: the version lookup failed (${row.error}); not compared today`)}`
    );
}

/** 1 when the check itself is broken: a version source has changed for good. */
export function exitCode(rows) {
  return rows.some((row) => row.latest === null && row.broken) ? 1 : 0;
}

// ── The corpus replay log ───────────────────────────────────────────

/**
 * The result of each test named in the manifests, from `cargo test` output:
 * `passed`, `failed`, `ignored`, or `missing` (the test did not run).
 */
export function checkReplayLog(entries, log) {
  const results = new Map();
  for (const match of log.matchAll(/^test (\S+) \.\.\. (ok|FAILED|ignored)\b/gm)) {
    results.set(match[1], { ok: 'passed', FAILED: 'failed', ignored: 'ignored' }[match[2]]);
  }
  return entries.flatMap((entry) =>
    entry.replayTests.map((name) => ({ label: entry.label, name, result: results.get(name) ?? 'missing' }))
  );
}

export function renderReplaySummary(checks, cargoExit = 0) {
  const bad = checks.filter((check) => check.result !== 'passed');
  const lines = ['## Corpus replay', ''];
  if (bad.length === 0 && cargoExit === 0) {
    lines.push(`All ${checks.length} tests named in the manifests passed.`);
  } else {
    lines.push(`❌ ${bad.length} of ${checks.length} tests named in the manifests did not pass.`);
    if (cargoExit !== 0) lines.push(`\`cargo test\` exited with ${cell(cargoExit)}.`);
    if (bad.some((check) => check.result === 'missing')) {
      lines.push('"missing" means the test did not run: it was renamed or removed, or the build failed.');
    }
  }
  lines.push('', '| Harness | Test | Result |', '|---|---|---|');
  for (const check of checks) {
    const mark = check.result === 'passed' ? 'passed' : `❌ ${check.result}`;
    lines.push(`| ${cell(check.label)} | \`${cell(check.name)}\` | ${mark} |`);
  }
  return `${lines.join('\n')}\n`;
}

export const replayExitCode = (checks, cargoExit = 0) =>
  cargoExit !== 0 || checks.length === 0 || checks.some((check) => check.result !== 'passed') ? 1 : 0;

// ── Entry points ────────────────────────────────────────────────────

const stdout = (text) => process.stdout.write(text);

export async function main({ env = process.env, write = stdout, fetchImpl = fetch, lookupOptions = {} } = {}) {
  const entries = readManifests();
  const lookups = await Promise.all(
    entries.map((entry) => lookupLatest(entry.source, { fetchImpl, ...lookupOptions }))
  );
  const rows = buildRows(entries, lookups);
  const summary = renderSummary(rows, new Date().toISOString().slice(0, 10));
  write(summary);
  for (const line of annotations(rows)) write(`${line}\n`);
  if (env.GITHUB_STEP_SUMMARY) appendFileSync(env.GITHUB_STEP_SUMMARY, summary);
  return exitCode(rows);
}

export function mainReplayLog(logPath, cargoExit, { env = process.env, write = stdout, read = readFileSync } = {}) {
  const checks = checkReplayLog(readManifests(), read(logPath, 'utf8'));
  const summary = renderReplaySummary(checks, cargoExit);
  write(summary);
  for (const check of checks) {
    if (check.result !== 'passed') write(`::error::${command(`corpus test ${check.result}: ${check.name}`)}\n`);
  }
  if (env.GITHUB_STEP_SUMMARY) appendFileSync(env.GITHUB_STEP_SUMMARY, summary);
  return replayExitCode(checks, cargoExit);
}

/** `--check-replay-log <file> [--cargo-exit <code>]`, or nothing. Throws on anything else. */
export function parseArgs(argv) {
  if (argv.length === 0) return { mode: 'versions' };
  if (argv[0] === '--check-replay-log' && typeof argv[1] === 'string') {
    if (argv.length === 2) return { mode: 'replay-log', logPath: argv[1], cargoExit: 0 };
    if (argv.length === 4 && argv[2] === '--cargo-exit' && /^\d{1,3}$/.test(argv[3])) {
      return { mode: 'replay-log', logPath: argv[1], cargoExit: Number(argv[3]) };
    }
  }
  throw new Error('usage: harness-drift.mjs [--check-replay-log <file> [--cargo-exit <code>]]');
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  (async () => {
    const args = parseArgs(process.argv.slice(2));
    return args.mode === 'replay-log' ? mainReplayLog(args.logPath, args.cargoExit) : main();
  })().then(
    (code) => {
      process.exitCode = code;
    },
    (error) => {
      console.error(`::error::${command(error.message)}`);
      process.exitCode = 1;
    }
  );
}
