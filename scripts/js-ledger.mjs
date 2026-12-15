// Did every js test file report all its tests? run-suite.sh's guard.
//
// node --test runs each file in a child process, which sends its results to
// the parent and, last, its own summary with the number of tests it ran. A
// child that ends before its report is through (once: --test-force-exit
// called process.exit() while stdout, a socket to the parent, still held
// the last results) gives a file with fewer tests and no failure. So:
//
//   node --test --test-reporter=spec --test-reporter-destination=stdout \
//     --test-reporter=./scripts/js-ledger.mjs --test-reporter-destination=<ledger> \
//     tests/js/*.test.mjs
//   node scripts/js-ledger.mjs check <ledger> tests/js/*.test.mjs
//
// As a reporter it writes one line per file at the end of the run:
// `<file>\t<tests reported>\t<tests in the file's summary, or ->`. As
// `check` it fails, naming each file and how many tests are missing, when a
// file has no line, no summary, or a summary that counts more tests than
// were reported. With SBXW_TEST_FAILURES set, the reporter also appends
// each failing test to that file (scripts/test-failures.mjs); with
// SBXW_TEST_ALONE_EVENTS set (a run alone, run-suite.sh), every test that
// ran, `{"name", "outcome": pass|fail|skip}`, suites left out, for
// test-failures.mjs to tell whether that one test ran alone. The number of tests needs no list kept by hand: a file
// that was cut short is run once more alone, and its own summary says it.
import { spawnSync } from 'node:child_process';
import { appendFileSync, mkdtempSync, readFileSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { fromNodeFail, MAX_TESTS } from './test-failures.mjs';

const here = fileURLToPath(import.meta.url);

export default async function* ledger(source) {
  const reported = new Map();
  const declared = new Map();
  // Which tests failed, for the test queue (scripts/test-failures.mjs).
  const failures = process.env.SBXW_TEST_FAILURES;
  const failed = [];
  const eventsFile = process.env.SBXW_TEST_ALONE_EVENTS;
  const events = [];
  for await (const { type, data } of source) {
    if (eventsFile && (type === 'test:pass' || type === 'test:fail') && data.details?.type !== 'suite' && events.length < MAX_TESTS) {
      const outcome = data.skip || data.todo ? 'skip' : type === 'test:pass' ? 'pass' : 'fail';
      events.push(`${JSON.stringify({ name: String(data.name), outcome })}\n`);
    }
    if (failures && type === 'test:fail' && failed.length < MAX_TESTS) {
      const f = fromNodeFail(data);
      if (f) failed.push(`${JSON.stringify(f)}\n`);
    }
    if ((type === 'test:pass' || type === 'test:fail') && data.entryFile && data.details?.type !== 'suite') {
      reported.set(data.entryFile, (reported.get(data.entryFile) ?? 0) + 1);
    } else if (type === 'test:summary' && data.file) {
      declared.set(data.file, data.counts.tests);
    }
  }
  if (failed.length > 0) {
    try {
      appendFileSync(failures, failed.join(''));
    } catch {
      // The queue reads no list: as with a command that writes none.
    }
  }
  if (eventsFile) {
    try {
      appendFileSync(eventsFile, events.join(''));
    } catch {
      // No events: the test is judged not run.
    }
  }
  for (const file of new Set([...reported.keys(), ...declared.keys()])) {
    yield `${file}\t${reported.get(file) ?? 0}\t${declared.get(file) ?? '-'}\n`;
  }
}

// The number of tests a file runs, from its own summary when run alone; null
// when that run gives none either.
function countAlone(file) {
  const dir = mkdtempSync(path.join(tmpdir(), 'js-ledger-'));
  try {
    const out = path.join(dir, 'ledger');
    spawnSync(process.execPath, ['--test', `--test-reporter=${here}`, `--test-reporter-destination=${out}`, '--test-timeout=60000', file], {
      stdio: 'ignore',
      timeout: 120_000,
    });
    const line = readLedger(out).get(file);
    return line && line.declared !== null ? line.declared : null;
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
}

function readLedger(file) {
  const lines = new Map();
  let text = '';
  try {
    text = readFileSync(file, 'utf8');
  } catch {
    return lines;
  }
  for (const line of text.split('\n')) {
    const [name, reported, declared] = line.split('\t');
    if (!name || reported === undefined) continue;
    lines.set(name, { reported: Number(reported), declared: declared === '-' ? null : Number(declared) });
  }
  return lines;
}

// Problems, one sentence each; empty when every file reported all its tests.
export function check(ledgerFile, files, count = countAlone) {
  const lines = readLedger(ledgerFile);
  // A node before 22.10 sends no summary per file ('test:summary' came in
  // 22.10.0): one sentence, not every file "cut short".
  if (files.length > 0 && ![...lines.values()].some((l) => l.declared !== null)) {
    return [`node ${process.version} sent no summary for any test file ('test:summary', added in node 22.10.0), so a file cut short cannot be told apart: run the js suite on node 22.10 or later`];
  }
  const problems = [];
  for (const shown of files) {
    const file = path.resolve(shown);
    const line = lines.get(file) ?? { reported: 0, declared: null };
    let declared = line.declared;
    if (declared !== null && declared === line.reported) continue;
    const ended = declared !== null;
    declared ??= count(file);
    const missing = declared === null ? 'how many are missing is unknown (run alone, it gave no summary either)'
      : `${declared - line.reported} missing of ${declared}`;
    problems.push(`${shown} was cut short: ${line.reported} tests reported, ${missing}; ${ended ? 'its summary counts more tests than came' : 'its report ended before its summary'}`);
  }
  return problems;
}

if (process.argv[1] === here && process.argv[2] === 'check') {
  const [ledgerFile, ...files] = process.argv.slice(3);
  const problems = check(ledgerFile, files);
  for (const p of problems) console.error(`run-suite: ${p}`);
  process.exit(problems.length > 0 ? 1 : 0);
}
