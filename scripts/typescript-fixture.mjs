import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import ts from 'typescript';

export const dataUrl = source => 'data:text/javascript;base64,' + Buffer.from(source).toString('base64');

// A relative JSON import of the module at `fileUrl` (for example the harness
// registry, which `src/lib/provider.ts` reads), as a data URL whose default
// export is the parsed file: data, never code.
export function jsonModuleUrl(specifier, fileUrl) {
  const value = JSON.parse(readFileSync(new URL(specifier, fileUrl), 'utf8'));
  return dataUrl(`export default ${JSON.stringify(value)};`);
}

// Compile a fixture as ESM, resolving its runtime imports against the test's
// stubs. Relative `.json` imports are inlined.
export function moduleUrl(path, imports = {}) {
  const fileUrl = new URL(path, import.meta.url);
  const source = readFileSync(fileUrl, 'utf8');
  let code = ts.transpileModule(source, {
    compilerOptions: { target: ts.ScriptTarget.ES2022, module: ts.ModuleKind.ES2022 }
  }).outputText;
  for (const [specifier, url] of Object.entries(imports)) {
    code = code.replaceAll(`from '${specifier}'`, `from '${url}'`);
  }
  code = code.replace(/from '(\.[^']*\.json)'/g, (_, specifier) => `from '${jsonModuleUrl(specifier, fileUrl)}'`);
  assert(!/from '(\.|\$lib)/.test(code), `${path} has an unresolved import`);
  return dataUrl(code);
}

export function createModuleLoader() {
  const urls = {};
  function load(specifier, path) {
    urls[specifier] = moduleUrl(path, urls);
    return import(urls[specifier]);
  }
  return { urls, load };
}
