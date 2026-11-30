import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import ts from 'typescript';

export const dataUrl = source => 'data:text/javascript;base64,' + Buffer.from(source).toString('base64');

// Compile a fixture as ESM, resolving its runtime imports against the test's stubs.
export function moduleUrl(path, imports = {}) {
  const source = readFileSync(new URL(path, import.meta.url), 'utf8');
  let code = ts.transpileModule(source, {
    compilerOptions: { target: ts.ScriptTarget.ES2022, module: ts.ModuleKind.ES2022 }
  }).outputText;
  for (const [specifier, url] of Object.entries(imports)) {
    code = code.replaceAll(`from '${specifier}'`, `from '${url}'`);
  }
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
