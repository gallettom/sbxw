// The cases of a merged test (desktop/docs/testing.md, "Writing one"), each
// run on its own: a failing case does not hide the next, and the test fails
// once, naming every case that failed with its message. A case is a function
// with its own state, as the test it came from had.
//
//   test('...', () => cases({ 'first case': () => { ... }, 'second': () => { ... } }));
//   test('...', () => casesAsync({ 'a case': async () => { ... } }));
import assert from 'node:assert/strict';

const report = (bad, n) => assert.ok(bad.length === 0, `${bad.length} of ${n} cases failed:\n${bad.join('\n')}`);

export function cases(all) {
  const bad = [];
  for (const [name, fn] of Object.entries(all)) {
    try { fn(); } catch (e) { bad.push(`${name}: ${e && e.message}`); }
  }
  report(bad, Object.keys(all).length);
}

export async function casesAsync(all) {
  const bad = [];
  for (const [name, fn] of Object.entries(all)) {
    try { await fn(); } catch (e) { bad.push(`${name}: ${e && e.message}`); }
  }
  report(bad, Object.keys(all).length);
}
