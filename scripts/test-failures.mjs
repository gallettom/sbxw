// Which tests failed, for the test queue: run-suite.sh's side of the
// SBXW_TEST_FAILURES convention (desktop/docs/testing.md, "Which tests
// failed"). The queue sets SBXW_TEST_FAILURES to a file; a test command that
// knows which tests failed writes one JSON object per line there:
//
//   {"suite": "crates", "name": "svc::testq::tests::x", "files": ["crates/daemon/src/svc/testq.rs"]}
//
// `files` are repository-relative paths the test concerns (may be empty).
// Two ways in, each writing those lines on stdout:
//
//   node scripts/test-failures.mjs cargo <suite> <base dir> <log> [quarantined name...]
//     each test cargo reported as FAILED, with the file its panic line names
//     (`panicked at src/shell/layout_tests.rs:778:5`, relative to <base dir>,
//     where cargo ran) when that file is in the repository
//   fromNodeFail(), from scripts/js-ledger.mjs (a node test reporter) when
//     SBXW_TEST_FAILURES is set: each failing js test, with its test file
//
// The repository is the parent of this script's directory. Quarantined
// tests are never listed (they are skipped anyway). Bounded: at most
// MAX_TESTS tests, MAX_FILES files each, names and paths clipped.
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const here = fileURLToPath(import.meta.url);
const root = path.resolve(path.dirname(here), '..');

export const MAX_TESTS = 50;
export const MAX_FILES = 20;
const MAX_CHARS = 300;

const clip = (s) => (s.length > MAX_CHARS ? `${s.slice(0, MAX_CHARS - 1)}…` : s);

// A path the output names, as a repository-relative path: only a file that
// exists inside the repository (a dependency's or the standard library's
// file is not one of ours). Relative paths are tried from `base` (where
// cargo ran), then from the repository's root.
export function inRepo(p, base, repo = root) {
  if (!p) return null;
  const real = (f) => {
    try {
      return fs.statSync(f).isFile() ? fs.realpathSync(f) : null;
    } catch {
      return null;
    }
  };
  const top = fs.realpathSync(repo);
  for (const f of path.isAbsolute(p) ? [p] : [path.join(base, p), path.join(repo, p)]) {
    const r = real(f);
    if (!r) continue;
    const rel = path.relative(top, r);
    if (rel && !rel.startsWith('..') && !path.isAbsolute(rel)) return rel.split(path.sep).join('/');
  }
  return null;
}

// The failing tests in a cargo (libtest) log: [{suite, name, files}].
export function fromCargo(text, suite, base, quarantined = [], repo = root) {
  const failed = [];
  const seen = new Set();
  const panics = new Map();
  let section = null;
  for (const line of String(text).split('\n')) {
    const t = /^test (.+) \.\.\. FAILED\s*$/.exec(line);
    if (t && !seen.has(t[1])) {
      seen.add(t[1]);
      failed.push(t[1]);
      continue;
    }
    const s = /^---- (.+) stdout ----\s*$/.exec(line);
    if (s) {
      section = s[1];
      continue;
    }
    if (/^failures:\s*$/.test(line) || /^test result:/.test(line)) section = null;
    // `thread 'a::b' panicked at src/x.rs:1:2:` (newer: `thread 'a::b' (123) panicked at ...`;
    // older: `panicked at 'message', src/x.rs:1:2`)
    if (section && !panics.has(section) && /panicked at/.test(line)) {
      const f = /([^\s'",()]+\.rs):\d+:\d+/.exec(line.slice(line.indexOf('panicked at')));
      if (f) panics.set(section, f[1]);
    }
  }
  return failed
    .filter((name) => !quarantined.some((q) => q && name.includes(q)))
    .slice(0, MAX_TESTS)
    .map((name) => {
      const file = inRepo(panics.get(name), base, repo);
      return { suite, name: clip(name), files: file ? [clip(file)] : [] };
    });
}

// A failing js test as a line, from a node test runner event ('test:fail'
// data); null for a suite, a todo or a skipped test. The ledger reporter
// (scripts/js-ledger.mjs) calls it: a third reporter would make node warn
// on stderr (11 listeners), and the output must not change.
export function fromNodeFail(data, cwd = process.cwd()) {
  if (data.details?.type === 'suite' || data.todo || data.skip) return null;
  const file = inRepo(data.file, cwd);
  return { suite: 'js', name: clip(String(data.name)), files: file ? [clip(file)] : [] };
}

if (process.argv[1] === here && process.argv[2] === 'cargo') {
  const [suite, base, log, ...quarantined] = process.argv.slice(3);
  let text = '';
  try {
    text = fs.readFileSync(log, 'utf8');
  } catch {
    process.exit(0);
  }
  for (const t of fromCargo(text, suite, base, quarantined)) process.stdout.write(`${JSON.stringify(t)}\n`);
}
