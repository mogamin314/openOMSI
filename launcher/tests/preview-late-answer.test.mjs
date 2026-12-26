import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import test from 'node:test';
import vm from 'node:vm';

// The preview's module with its imports stubbed (see random-bus.test.mjs).
async function preview() {
  const source = await readFile(new URL('../ui/js/preview.js', import.meta.url), 'utf8');
  const context = vm.createContext({ window: {} });
  const module = new vm.SourceTextModule(source, { context });
  const imports = new Map([...source.matchAll(/import\s*\{([^}]+)\}\s*from\s*['"]([^'"]+)['"]/g)].map((m) => [m[2], m[1].split(',').map((s) => s.trim())]));
  await module.link((specifier) => new vm.SyntheticModule(imports.get(specifier), function () {
    for (const name of imports.get(specifier)) this.setExport(name, () => null);
  }, { context }));
  await module.evaluate();
  return module.namespace;
}

test('a preview whose helper is still at work is asked for again', async () => {
  const { askAgain } = await preview();
  const late = new Error('the preview helper did not answer');
  assert.equal(askAgain(late, 30000, 0), true);
  assert.equal(askAgain(late, 30000, 10), false, 'not for ever');
});

test('a preview whose helper ended or refused is not', async () => {
  const { askAgain } = await preview();
  assert.equal(askAgain(new Error('the preview helper did not answer'), 40, 0), false);
  assert.equal(askAgain(new Error('no graphics adapter'), 30000, 0), false);
  assert.equal(askAgain(undefined, 30000, 0), false);
});
