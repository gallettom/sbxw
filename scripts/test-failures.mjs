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
//
// Each line says `"runs_alone": true`: run-suite.sh can run that test alone
// (a cargo test always; a js test when its file is known). After a failed
// battery the queue may then run the same command once more with
// SBXW_TEST_ONLY, a file of such lines, and SBXW_TEST_ALONE, where the
// command writes one line per test it was asked:
//
//   {"suite": "crates", "name": "svc::testq::tests::x", "outcome": "passed"}
//
// `outcome`: passed, failed, timed_out, or not_run (never passed when it
// did not run alone). run-suite.sh's side, three more ways in:
//
//   node scripts/test-failures.mjs only <only file> <suite...>
//     the tests to run, NUL-separated `suite name file pattern` on stdout
//     (file and pattern for js only); a test it cannot run alone (another
//     suite, a name with a newline, a js file outside tests/js) comes with
//     `!<why>` in place of the pattern
//   node scripts/test-failures.mjs verdict <suite> <name> <status> <log> [events]
//     the outcome of one run alone, from cargo's log or the ledger's events
//   node scripts/test-failures.mjs notrun <suite> <name> <why>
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
      return { suite, name: clip(name), files: file ? [clip(file)] : [], runs_alone: true };
    });
}

// A failing js test as a line, from a node test runner event ('test:fail'
// data); null for a suite, a todo or a skipped test. The ledger reporter
// (scripts/js-ledger.mjs) calls it: a third reporter would make node warn
// on stderr (11 listeners), and the output must not change.
export function fromNodeFail(data, cwd = process.cwd()) {
  if (data.details?.type === 'suite' || data.todo || data.skip) return null;
  const file = inRepo(data.file, cwd);
  return { suite: 'js', name: clip(String(data.name)), files: file ? [clip(file)] : [], ...(file ? { runs_alone: true } : {}) };
}

// A js test file run-suite.sh runs: tests/js/<name>.test.mjs, really there.
const JS_FILE = /^tests\/js\/[^/]+\.test\.mjs$/;

// node's --test-name-pattern for exactly this name (every regular
// expression character escaped).
export function namePattern(name) {
  return `^${name.replace(/[.*+?^${}()|[\]\\/]/g, '\\$&')}$`;
}

// The tests of SBXW_TEST_ONLY's lines: `run`, those to run alone, and
// `notRun`, with why. Data from the queue (the suite's own lines, sent
// back): bounded, a test listed twice kept once.
export function parseOnly(text, suites, repo = root) {
  const run = [];
  const notRun = [];
  const seen = new Set();
  for (const line of String(text).split('\n').slice(0, MAX_TESTS * 2)) {
    if (!line.trim()) continue;
    let t;
    try {
      t = JSON.parse(line);
    } catch {
      continue;
    }
    if (!t || typeof t.name !== 'string' || typeof (t.suite ?? '') !== 'string') continue;
    const suite = String(t.suite ?? '');
    const name = t.name;
    const key = `${suite}\0${name}`;
    if (seen.has(key) || run.length + notRun.length >= MAX_TESTS) continue;
    seen.add(key);
    const no = (why) => notRun.push({ suite, name: clip(name), why });
    if (!name || /[\n\r\0]/.test(name) || name.startsWith('-') || name.length > MAX_CHARS) {
      no('a name it cannot pass as one test name');
    } else if (!suites.includes(suite)) {
      no(`suite ${JSON.stringify(clip(suite))} is not one this command runs (${suites.join(', ')})`);
    } else if (suite === 'js') {
      const given = Array.isArray(t.files) && typeof t.files[0] === 'string' ? t.files[0] : '';
      const file = inRepo(given, repo, repo);
      if (!file || file !== given.replace(/^\.\//, '') || !JS_FILE.test(file)) no('its test file is not one of tests/js');
      else run.push({ suite, name, file, pattern: namePattern(name) });
    } else {
      run.push({ suite, name, file: '', pattern: '' });
    }
  }
  return { run, notRun };
}

const line = (suite, name, outcome) => `${JSON.stringify({ suite, name, outcome })}\n`;

// One run alone, judged: {outcome, why}. Only a run where exactly one test
// of that name ran counts (a name in two test binaries, or a js subtest
// whose parent did not match, is not alone). `timedOut`: stopped at its
// bound. cargo: libtest's `test <name> ... ok|FAILED|ignored` lines; js:
// the ledger's events, one `{"name", "outcome": pass|fail|skip}` per test.
export function judge(suite, name, timedOut, log, events = '') {
  if (timedOut) return { outcome: 'timed_out', why: 'stopped at its time limit' };
  let ran;
  if (suite === 'js') {
    ran = String(events)
      .split('\n')
      .filter(Boolean)
      .map((l) => {
        try {
          return JSON.parse(l);
        } catch {
          return null;
        }
      })
      .filter((e) => e && e.outcome !== 'skip')
      .map((e) => ({ name: String(e.name), ok: e.outcome === 'pass' }));
  } else {
    ran = [];
    for (const l of String(log).split('\n')) {
      const m = /^test (.+) \.\.\. (ok|FAILED)\s*$/.exec(l);
      if (m) ran.push({ name: m[1], ok: m[2] === 'ok' });
    }
  }
  if (ran.length === 0) return { outcome: 'not_run', why: 'no test of that name ran (see the log above)' };
  if (ran.length > 1 || ran[0].name !== name) return { outcome: 'not_run', why: `${ran.length} tests ran for that name, so not it alone` };
  return { outcome: ran[0].ok ? 'passed' : 'failed', why: '' };
}

// A line for the log: the name is the suite's data, so one line, no control
// character.
const say = (suite, name, outcome, why) => {
  const flat = (s) => String(s).replace(/[\u0000-\u001f\u007f]/g, ' ');
  process.stderr.write(`run-suite: alone, ${flat(suite)} ${flat(name)}: ${outcome.replace('_', ' ')}${why ? ` (${flat(why)})` : ''}\n`);
};

const read = (f) => {
  try {
    return f ? fs.readFileSync(f, 'utf8') : '';
  } catch {
    return '';
  }
};

if (process.argv[1] === here && process.argv[2] === 'only') {
  const [only, ...suites] = process.argv.slice(3);
  const { run, notRun } = parseOnly(read(only), suites);
  // A NUL cannot be in a name or a reason: both are cleaned of it.
  const nul = (s) => String(s).replace(/\0/g, '');
  for (const t of notRun) process.stdout.write(`${nul(t.suite)}\0${nul(t.name)}\0\0!${nul(t.why)}\0`);
  for (const t of run) process.stdout.write(`${t.suite}\0${t.name}\0${t.file}\0${t.pattern}\0`);
}

if (process.argv[1] === here && process.argv[2] === 'verdict') {
  const [suite, name, status, log, events] = process.argv.slice(3);
  const { outcome, why } = judge(suite, name, status === '124' || status === '137', read(log), read(events));
  say(suite, name, outcome, why);
  process.stdout.write(line(suite, name, outcome));
}

if (process.argv[1] === here && process.argv[2] === 'notrun') {
  const [suite, name, why] = process.argv.slice(3);
  say(suite, name, 'not_run', why);
  process.stdout.write(line(suite, name, 'not_run'));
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
