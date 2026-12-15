// scripts/run-suite.sh in a throwaway checkout: a copy of the script, a
// quarantine list, two tiny js tests (one failing) and a fake `cargo` that
// records its arguments. Nothing here runs the repository's real suites.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { spawn, spawnSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { tempDir } from './temp.mjs';
import { check } from '../../scripts/js-ledger.mjs';

const root = path.resolve(import.meta.dirname, '../..');

function checkout({ quarantine = '', failing = false, js = '' } = {}) {
  const dir = tempDir('run-suite-');
  fs.mkdirSync(path.join(dir, 'tmp'));
  fs.mkdirSync(path.join(dir, 'scripts'));
  fs.mkdirSync(path.join(dir, 'tests/js'), { recursive: true });
  fs.mkdirSync(path.join(dir, 'desktop'));
  fs.mkdirSync(path.join(dir, 'bin'));
  for (const f of ['run-suite.sh', 'quarantine.mjs', 'js-ledger.mjs', 'test-failures.mjs']) fs.copyFileSync(path.join(root, 'scripts', f), path.join(dir, 'scripts', f));
  fs.chmodSync(path.join(dir, 'scripts/run-suite.sh'), 0o755);
  fs.writeFileSync(path.join(dir, 'tests/quarantine.txt'), quarantine);
  fs.writeFileSync(
    path.join(dir, 'tests/js/a.test.mjs'),
    `import { test } from 'node:test';
     test('good one', () => {});
     test('flaky (sometimes) one', () => { throw new Error('boom'); });
     ${failing ? "test('really broken', () => { throw new Error('no'); });" : ''}`,
  );
  if (js) fs.writeFileSync(path.join(dir, 'tests/js/b.test.mjs'), js);
  // the fake cargo: log "<cwd>|<target dir>|<debug>|<incremental>|<args>", print a libtest
  // summary (none run on CARGO_NONE, as a filter that matched nothing), fail on
  // CARGO_FAIL, leave a temp folder on CARGO_LEAK; on CARGO_SLEEP, write
  // "start <ms>" and "end <ms>" to CARGO_TIMES around a sleep of that many seconds.
  // With `--exact <name>` (a test run alone): that one test, failing when
  // CARGO_ALONE_FAIL is its name, run twice when CARGO_ALONE_TWICE is (two
  // binaries with a test of that name), not at all when CARGO_ALONE_GONE is.
  fs.writeFileSync(
    path.join(dir, 'bin/cargo'),
    `#!/bin/bash
echo "$PWD|$CARGO_TARGET_DIR|$CARGO_PROFILE_DEV_DEBUG|$CARGO_INCREMENTAL|$*" >> "$CARGO_LOG"
if [ "\${@: -2:1}" = --exact ]; then
  name="\${@: -1}"
  [ -z "$CARGO_SLEEP" ] || sleep "$CARGO_SLEEP"
  [ "$name" = "$CARGO_ALONE_GONE" ] && { echo "test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 9 filtered out"; exit 0; }
  [ "$name" = "$CARGO_ALONE_TWICE" ] && echo "test $name ... ok"
  if [ "$name" = "$CARGO_ALONE_FAIL" ]; then echo "test $name ... FAILED"; echo "test result: FAILED. 0 passed; 1 failed"; exit 101; fi
  echo "test $name ... ok"; echo "test result: ok. 1 passed; 0 failed"; exit 0
fi
if [ -n "$CARGO_SLEEP" ]; then echo "start $(date +%s%3N)" >> "$CARGO_TIMES"; sleep "$CARGO_SLEEP"; echo "end $(date +%s%3N)" >> "$CARGO_TIMES"; fi
if [ -n "$CARGO_NONE" ]; then echo "test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 9 filtered out"; else echo "test result: ok. 7 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out"; fi
[ -z "$CARGO_LEAK" ] || mkdir "$TMPDIR/sbxw-left-behind-1"
[ -z "$CARGO_FAIL" ] || { cat <<'OUT'
test core::x::fine ... ok
test core::x::bad ... FAILED
test core::a::b ... FAILED
test layout_case ... FAILED
test escapes ... FAILED

failures:

---- core::x::bad stdout ----
thread 'core::x::bad' (4021) panicked at crates/core/src/x.rs:7:5:
assertion failed: left == right
---- core::a::b stdout ----
thread 'core::a::b' panicked at crates/core/src/x.rs:9:5:
---- layout_case stdout ----
thread 'layout_case' panicked at src/shell/layout_tests.rs:778:5:
---- escapes stdout ----
thread 'escapes' panicked at ../../outside.rs:1:1:

failures:
    core::x::bad
    core::a::b
    layout_case
    escapes

test result: FAILED. 3 passed; 2 failed; 0 ignored
OUT
exit 101; }
`,
  );
  fs.chmodSync(path.join(dir, 'bin/cargo'), 0o755);
  // `suite`: one argument, or an array of them (a suite and its filters).
  const argv = (suite) => (suite === undefined ? [] : [suite].flat());
  const opts = (env) => ({
    cwd: dir,
    encoding: 'utf8',
    env: { PATH: `${path.join(dir, 'bin')}:${process.env.PATH}`, HOME: dir, TMPDIR: path.join(dir, 'tmp'), CARGO_LOG: path.join(dir, 'cargo.log'), ...env },
  });
  const finish = (r) => {
    const cargo = fs.existsSync(path.join(dir, 'cargo.log')) ? fs.readFileSync(path.join(dir, 'cargo.log'), 'utf8').trim().split('\n') : [];
    return { ...r, cargo, summary: r.stdout.split('\n').filter((l) => l.startsWith('suite ') && l.includes(':')) };
  };
  // `parent`: shell lines run first by a bash that then becomes the script
  // (the queue's script, as it starts the command it runs).
  const run = (suite, env = {}, parent) =>
    finish(
      parent === undefined
        ? spawnSync(path.join(dir, 'scripts/run-suite.sh'), argv(suite), opts(env))
        : spawnSync('bash', ['-c', `${parent}\nexec "$0" "$@"`, path.join(dir, 'scripts/run-suite.sh'), ...argv(suite)], opts(env)),
    );
  // The same, not waited for: a promise of what `run` returns.
  const start = (suite, env = {}) =>
    new Promise((resolve) => {
      const p = spawn(path.join(dir, 'scripts/run-suite.sh'), argv(suite), opts(env));
      let stdout = '';
      let stderr = '';
      p.stdout.on('data', (d) => (stdout += d));
      p.stderr.on('data', (d) => (stderr += d));
      p.on('close', (status) => resolve(finish({ status, stdout, stderr })));
    });
  return { dir, run, start, done: () => fs.rmSync(dir, { recursive: true, force: true }) };
}

const withCheckout = (opts, fn) => async () => {
  const c = checkout(opts);
  try {
    return await fn(c);
  } finally {
    c.done();
  }
};

test('an unknown suite or no argument is a usage error', withCheckout({}, (c) => {
  assert.equal(c.run(undefined).status, 2);
  assert.equal(c.run('web').status, 2);
  // all is the whole battery: it takes no filter. A filter is not a flag.
  assert.equal(c.run(['all', 'theme']).status, 2);
  const flag = c.run(['desktop', '--lib']);
  assert.equal(flag.status, 2);
  assert.deepEqual(flag.cargo, [], 'nothing ran');
}));

test('crates runs the four packages without debug info, in the target directory SBXW_TEST_TARGET names', withCheckout({}, (c) => {
  fs.mkdirSync(path.join(c.dir, 'tt'));
  const r = c.run('crates', { SBXW_TEST_TARGET: path.join(c.dir, 'tt') });
  assert.equal(r.status, 0, r.stdout + r.stderr);
  assert.equal(r.cargo.length, 1);
  const [cwd, target, debug, incremental, args] = r.cargo[0].split('|');
  assert.equal(fs.realpathSync(cwd), fs.realpathSync(c.dir));
  assert.equal(target, path.join(c.dir, 'tt', 'crates'));
  assert.equal(debug, '0');
  assert.equal(incremental, '0', 'the queue builds a new commit every time: no incremental data');
  assert.equal(args, 'test -p sbxw-core -p sbxw-daemon -p sbxw-sbx -p sbxw --');
  // The last line says how big the build dir is and what room is left.
  assert.match(r.stdout.trim().split('\n').at(-1), new RegExp(`^build dir ${path.join(c.dir, 'tt')}: \\S+, \\S+ free on its disk$`));
  // The seconds are whatever the run took: a loaded machine takes one.
  assert.equal(r.summary.length, 1);
  assert.match(r.summary[0], /^suite crates: PASS \(7 passed, 0 failed, 0 quarantined\) \d+s$/);
}));

test('without SBXW_TEST_TARGET the target is under the checkout', withCheckout({}, (c) => {
  const r = c.run('crates');
  assert.equal(r.cargo[0].split('|')[1], path.join(fs.realpathSync(c.dir), 'target/run-suite/crates'));
  assert.equal(r.cargo[0].split('|')[3], '', 'a checkout of its own keeps cargo\'s default');
  assert.equal(c.run('crates', { SBXW_TEST_TARGET: path.join(c.dir, 'tt'), CARGO_INCREMENTAL: '1' }).cargo[1].split('|')[3], '1', 'said, it stands');
}));

test('desktop runs in desktop/ with no-fail-fast, -j4 and no debug info', withCheckout({}, (c) => {
  const r = c.run('desktop');
  assert.equal(r.status, 0, r.stdout + r.stderr);
  const [cwd, target, debug, , args] = r.cargo[0].split('|');
  assert.equal(fs.realpathSync(cwd), fs.realpathSync(path.join(c.dir, 'desktop')));
  assert.match(target, /\/target\/run-suite\/desktop$/);
  assert.equal(debug, '0');
  assert.equal(args, 'test -j4 --no-fail-fast --');
  // Filtered: cargo's name filters after `--`, the same command otherwise;
  // the header and the summary say it, so it reads as no full run.
  const f = c.run(['desktop', 'shell::resize_tests', 'feat::board']);
  assert.equal(f.status, 0, f.stdout + f.stderr);
  assert.equal(f.cargo[1].split('|')[4], 'test -j4 --no-fail-fast -- shell::resize_tests feat::board');
  assert.match(f.stdout, /^== suite desktop, filtered by shell::resize_tests feat::board ==$/m);
  assert.match(f.summary[0], /^suite desktop: PASS \(7 passed, 0 failed, 0 quarantined, filtered by shell::resize_tests feat::board\) \d+s$/);
  // A filter that matched no test fails, though cargo passed.
  const none = c.run(['crates', 'no_such_test'], { CARGO_NONE: '1' });
  assert.equal(none.status, 1);
  assert.match(none.stderr, /no crates test matched no_such_test/);
  assert.match(none.summary[0], /^suite crates: FAIL \(0 passed, 0 failed, 0 quarantined, filtered by no_such_test\)/);
}));

test('js runs the node tests and fails on a failing one', withCheckout({}, (c) => {
  const r = c.run('js');
  assert.equal(r.status, 1);
  assert.match(r.summary[0], /^suite js: FAIL \(1 passed, 1 failed, 0 quarantined\)/);
  // Filtered by file name: only b.test.mjs runs (a's failure is not seen);
  // a pattern no file has fails the suite.
  fs.writeFileSync(path.join(c.dir, 'tests/js/b.test.mjs'), "import { test } from 'node:test';\ntest('b one', () => {});\ntest('b two', () => {});");
  const b = c.run(['js', 'b.test']);
  assert.equal(b.status, 0, b.stdout + b.stderr);
  assert.match(b.summary[0], /^suite js: PASS \(2 passed, 0 failed, 0 quarantined, filtered by b\.test\)/);
  const nofile = c.run(['js', 'nothing-here']);
  assert.equal(nofile.status, 1);
  assert.match(nofile.stderr, /no test file of tests\/js matches nothing-here/);
  fs.rmSync(path.join(c.dir, 'tests/js/b.test.mjs'));
  // A node whose output has no count the script reads (an old one prints
  // TAP's "# pass") fails the suite and says so, not "0 passed, 0 failed".
  const old = path.join(c.dir, 'oldnode');
  fs.mkdirSync(old);
  fs.writeFileSync(path.join(old, 'node'), `#!/bin/sh
case "$1" in --test) echo "# pass 1"; echo "# fail 1"; exit 1 ;; esac
exec "${process.execPath}" "$@"
`);
  fs.chmodSync(path.join(old, 'node'), 0o755);
  const o = c.run('js', { PATH: `${old}:${path.join(c.dir, 'bin')}:${process.env.PATH}` });
  assert.equal(o.status, 1);
  assert.match(o.stderr, /printed no test counts this script can read .*node 22\.10 or later/);
  assert.match(o.summary[0], /^suite js: FAIL/);
  // A test that leaves an sbxw-* temp folder fails the suite, with the
  // name, though its tests passed; so does a cargo run that leaves one.
  // Each suite's own temp dir is gone after it, leaks and all.
  fs.writeFileSync(
    path.join(c.dir, 'tests/js/b.test.mjs'),
    "import { test } from 'node:test';\nimport fs from 'node:fs';\nimport os from 'node:os';\nimport path from 'node:path';\ntest('leaves one', () => { fs.mkdtempSync(path.join(os.tmpdir(), 'sbxw-leak-')); });",
  );
  const leak = c.run('js');
  assert.equal(leak.status, 1);
  assert.match(leak.stderr, /the js suite left 1 temp entries .*: sbxw-leak-\w{6} /, 'a js leak is named');
  assert.match(leak.summary[0], /^suite js: FAIL \(2 passed, 1 failed/, 'its tests passed, the suite did not');
  const crates = c.run('crates', { CARGO_LEAK: '1' });
  assert.equal(crates.status, 1);
  assert.match(crates.stderr, /the crates suite left 1 temp entries .*: sbxw-left-behind-1 /, 'a cargo leak is named');
  assert.deepEqual(fs.readdirSync(path.join(c.dir, 'tmp')), [], 'no suite temp dir is left');
  // A file whose process ends before its report is through (as
  // --test-force-exit once did) exits 0 and node counts no failure: the
  // suite fails anyway, naming the file and how many tests are missing,
  // counted by running it alone (here it is cut only the first time).
  fs.writeFileSync(path.join(c.dir, 'tests/js/a.test.mjs'), "import { test } from 'node:test';\ntest('good one', () => {});");
  fs.writeFileSync(
    path.join(c.dir, 'tests/js/b.test.mjs'),
    `import { test } from 'node:test';\nimport fs from 'node:fs';\nconst once = ${JSON.stringify(path.join(c.dir, 'cut-once'))};
test('first', () => {});
test('second', () => { if (!fs.existsSync(once)) { fs.writeFileSync(once, ''); process.exit(0); } });
test('third', () => {});`,
  );
  const cut = c.run('js');
  assert.equal(cut.status, 1, cut.stdout + cut.stderr);
  const [, reported, missing] = cut.stderr.match(/run-suite: tests\/js\/b\.test\.mjs was cut short: (\d+) tests reported, (\d+) missing of 3; its report ended before its summary/) ?? [];
  assert.equal(Number(reported) + Number(missing), 3, cut.stderr);
  assert.doesNotMatch(cut.stderr, /a\.test\.mjs was cut short/, 'a whole file is not named');
  assert.match(cut.summary[0], /^suite js: FAIL \(\d+ passed, 0 failed/, 'nothing failed, yet the suite did not pass');
  // A node that sends no summary per file (before 22.10): one sentence
  // naming the version needed, no file called cut short, nothing rerun.
  const none = path.join(c.dir, 'ledger-none');
  fs.writeFileSync(none, `${path.join(c.dir, 'a.test.mjs')}\t1\t-\n${path.join(c.dir, 'b.test.mjs')}\t3\t-\n`);
  const noSummary = check(none, [path.join(c.dir, 'a.test.mjs'), path.join(c.dir, 'b.test.mjs')], () => assert.fail('no rerun'));
  assert.equal(noSummary.length, 1, noSummary.join('\n'));
  assert.match(noSummary[0], /^node v[\d.]+ sent no summary for any test file .*node 22\.10 or later$/);
}));

test('a failing cargo run fails the suite, and all runs every suite anyway', withCheckout({}, (c) => {
  const r = c.run('all', { CARGO_FAIL: '1' });
  assert.equal(r.status, 1);
  assert.equal(r.cargo.length, 2, 'desktop still ran after crates failed');
  assert.deepEqual(r.summary.map((l) => l.split(' ').slice(0, 3).join(' ')), ['suite crates: FAIL', 'suite js: FAIL', 'suite desktop: FAIL']);
  // SBXW_TEST_FAILURES (the test queue's): each failing test, one JSON
  // line, with the repository file its panic line or its test file names;
  // a path outside the repository or a file it does not hold is dropped.
  // What is printed does not change (but for the seconds each suite took).
  for (const f of ['crates/core/src/x.rs', 'desktop/src/shell/layout_tests.rs']) {
    fs.mkdirSync(path.dirname(path.join(c.dir, f)), { recursive: true });
    fs.writeFileSync(path.join(c.dir, f), '');
  }
  fs.writeFileSync(path.join(path.dirname(c.dir), 'outside.rs'), '');
  const failures = path.join(c.dir, 'tmp', 'job-1.failures.jsonl');
  fs.writeFileSync(failures, '');
  const seconds = (out) => out.replace(/\) \d+s$/gm, ') Ns').replace(/[\d.]+ms\b/g, 'Nms').replace(/duration_ms [\d.]+/g, 'duration_ms N');
  const w = c.run('all', { CARGO_FAIL: '1', SBXW_TEST_FAILURES: failures });
  try {
    assert.equal(w.status, 1);
    assert.equal(seconds(w.stdout), seconds(r.stdout), 'the same output with the variable as without');
    const got = fs.readFileSync(failures, 'utf8').trim().split('\n').map((l) => JSON.parse(l));
    // Each says this script can run it alone (SBXW_TEST_ONLY).
    const crate = (name, files) => ({ suite: 'crates', name, files, runs_alone: true });
    assert.deepEqual(got, [
      crate('core::x::bad', ['crates/core/src/x.rs']),
      crate('core::a::b', ['crates/core/src/x.rs']),
      crate('layout_case', []),
      crate('escapes', []),
      { suite: 'js', name: 'flaky (sometimes) one', files: ['tests/js/a.test.mjs'], runs_alone: true },
      { suite: 'desktop', name: 'core::x::bad', files: ['crates/core/src/x.rs'], runs_alone: true },
      { suite: 'desktop', name: 'core::a::b', files: ['crates/core/src/x.rs'], runs_alone: true },
      { suite: 'desktop', name: 'layout_case', files: ['desktop/src/shell/layout_tests.rs'], runs_alone: true },
      { suite: 'desktop', name: 'escapes', files: [], runs_alone: true },
    ]);
    // Without the variable nothing is written anywhere.
    assert.deepEqual(fs.readdirSync(path.join(c.dir, 'tmp')), ['job-1.failures.jsonl']);
  } finally {
    fs.rmSync(path.join(path.dirname(c.dir), 'outside.rs'));
  }
}));

// The test queue's rerun after a failed battery: SBXW_TEST_ONLY names the
// failing tests, each is run alone (one process, no retry) and judged, and
// SBXW_TEST_ALONE gets one line each. Names and files are the suite's data:
// passed as arguments, matched literally, and a file outside tests/js is
// never run.
test('the failing tests are each run alone and reported; one it cannot run alone is not run, never passed', withCheckout(
  {
    js: `import { test, describe } from 'node:test';
test('passes alone', () => { if (!process.env.SBXW_TEST_ONLY) throw new Error('only beside the others'); });
test('good one', () => {});
describe('group', () => { test('good one', () => {}); });
test('parent', async (t) => { await t.test('child', () => { throw new Error('c'); }); });`,
  },
  (c) => {
    const only = path.join(c.dir, 'tmp', 'job-alone.only.jsonl');
    const results = path.join(c.dir, 'tmp', 'job-alone.alone.jsonl');
    const lines = [
      { suite: 'crates', name: 'core::x::bad', files: ['crates/core/src/x.rs'], runs_alone: true },
      { suite: 'crates', name: 'core::a::b', files: [] },
      { suite: 'crates', name: 'twice::named' },
      { suite: 'crates', name: 'gone::now' },
      { suite: 'js', name: 'flaky (sometimes) one', files: ['tests/js/a.test.mjs'] },
      { suite: 'js', name: 'passes alone', files: ['./tests/js/b.test.mjs'] },
      // Two tests share the name; a subtest under a test that does not match.
      { suite: 'js', name: 'good one', files: ['tests/js/b.test.mjs'] },
      { suite: 'js', name: 'child', files: ['tests/js/b.test.mjs'] },
      { suite: 'desktop', name: 'layout_case', files: [] },
      // Hostile: a shell in the name, a regex, a file outside, a name of two lines, a flag, an unknown suite.
      { suite: 'crates', name: 'q::"$(touch pwned)"`touch pwned2`\'' },
      { suite: 'js', name: 'good.one', files: ['tests/js/b.test.mjs'] },
      { suite: 'js', name: '.*', files: ['tests/js/b.test.mjs'] },
      { suite: 'js', name: 'outside one', files: ['../../etc/x'] },
      { suite: 'js', name: 'outside two', files: ['tests/js/../../../etc/passwd'] },
      { suite: 'crates', name: 'two\nlines' },
      { suite: 'crates', name: '--list' },
      { suite: 'web', name: 'w' },
    ];
    fs.writeFileSync(only, `${lines.map((l) => JSON.stringify(l)).join('\n')}\nnot json\n`);
    fs.writeFileSync(results, '');
    const r = c.run('all', { SBXW_TEST_ONLY: only, SBXW_TEST_ALONE: results, CARGO_ALONE_FAIL: 'core::x::bad', CARGO_ALONE_TWICE: 'twice::named', CARGO_ALONE_GONE: 'gone::now' });
    assert.equal(r.status, 1, 'not every test passed alone');
    const got = fs.readFileSync(results, 'utf8').trim().split('\n').map((l) => JSON.parse(l));
    const outcome = Object.fromEntries(got.map((g) => [`${g.suite} ${g.name}`, g.outcome]));
    assert.equal(got.length, lines.length, `one line per test asked: ${JSON.stringify(got)}`);
    assert.deepEqual(
      lines.map((l) => outcome[`${l.suite} ${l.name}`]),
      ['failed', 'passed', 'not_run', 'not_run', 'failed', 'passed', 'not_run', 'not_run', 'passed', 'passed', 'not_run', 'not_run', 'not_run', 'not_run', 'not_run', 'not_run', 'not_run'],
    );
    // One process per test, the suite's own cargo, the name one argument.
    const crates = 'test -p sbxw-core -p sbxw-daemon -p sbxw-sbx -p sbxw -- --exact';
    assert.deepEqual(r.cargo.map((l) => l.split('|').pop()), [
      `${crates} core::x::bad`,
      `${crates} core::a::b`,
      `${crates} twice::named`,
      `${crates} gone::now`,
      'test -j4 --no-fail-fast -- --exact layout_case',
      `${crates} q::"$(touch pwned)"\`touch pwned2\`'`,
    ]);
    assert.ok(r.cargo[4].startsWith(`${path.join(c.dir, 'desktop')}|`), r.cargo[4]);
    assert.ok(!fs.existsSync(path.join(c.dir, 'pwned')) && !fs.existsSync(path.join(c.dir, 'pwned2')), 'a name is never run as a command');
    assert.match(r.stderr, /run-suite: alone, crates twice::named: not run \(2 tests ran for that name, so not it alone\)/);
    assert.match(r.stderr, /run-suite: alone, crates two lines: not run \(a name it cannot pass as one test name\)/, 'one line in the log');
    assert.match(r.stdout, /^alone: 4 passed, 2 failed, 11 not run or timed out \d+s$/m);
    assert.deepEqual(fs.readdirSync(path.join(c.dir, 'tmp')).sort(), ['job-alone.alone.jsonl', 'job-alone.only.jsonl'], 'no failures file, no temp dir left');
    // Each at most RUN_SUITE_ALONE_LIMIT seconds; the whole within
    // SBXW_TEST_ALONE_LIMIT, 20 s kept for the end and a test given at least
    // 5 s: here 8 s for the first test (still 5 or more should up to 3
    // whole seconds pass before it starts), which times out and so uses
    // the rest, and none left for the second, whichever second it is.
    if (spawnSync('timeout', ['--version']).status === 0) {
      fs.writeFileSync(only, `${JSON.stringify({ suite: 'crates', name: 'slow::one' })}\n${JSON.stringify({ suite: 'crates', name: 'slow::two' })}\n`);
      fs.writeFileSync(results, '');
      fs.rmSync(path.join(c.dir, 'cargo.log'));
      const t = c.run('crates', { SBXW_TEST_ONLY: only, SBXW_TEST_ALONE: results, CARGO_SLEEP: '30', SBXW_TEST_ALONE_LIMIT: '28' });
      assert.equal(t.status, 1);
      assert.deepEqual(fs.readFileSync(results, 'utf8').trim().split('\n').map((l) => JSON.parse(l).outcome), ['timed_out', 'not_run'], t.stderr);
      assert.match(t.stderr, /slow::two: not run \(the rerun's 28 s were used up before it\)/);
      assert.equal(t.cargo.filter((l) => l.includes('--exact')).length, 1, 'the second never started');
    }
  },
));

// A js test that never ends (a full disk once left a server open after a
// failed test, and node waited for it for 20 minutes): the suite is stopped
// at its limit, fails, and desktop still runs.
test('a js suite over its limit is stopped and fails; the next suite runs', withCheckout(
  { js: "import { test } from 'node:test';\ntest('waits for ever', () => new Promise(() => setInterval(() => {}, 1000)));" },
  (c) => {
    const r = c.run('all', { RUN_SUITE_JS_LIMIT: '3' });
    assert.equal(r.status, 1);
    assert.match(r.stderr, /the js suite was still running after 3 s .*stopped, a failure/);
    assert.deepEqual(r.summary.map((l) => l.split(' ').slice(0, 3).join(' ')), ['suite crates: PASS', 'suite js: FAIL', 'suite desktop: PASS']);
    assert.ok(Number(r.summary[1].match(/(\d+)s$/)[1]) < 60, `stopped at its limit, not by a test's own timeout: ${r.summary[1]}`);
  },
));

test('quarantined tests are skipped and named; the rest still blocks', withCheckout(
  { quarantine: 'js | flaky (sometimes) one | SBXW-9 | 2026-11-25\ncrates | core::a::b | #3 | 2026-11-25\n' },
  (c) => {
    const js = c.run('js');
    assert.equal(js.status, 0, js.stdout + js.stderr);
    assert.match(js.stdout, /quarantined, skipped: flaky \(sometimes\) one/);
    assert.match(js.summary[0], /^suite js: PASS \(1 passed, 0 failed, 1 quarantined\)/);
    const crates = c.run('crates');
    assert.match(crates.stdout, /quarantined, skipped: core::a::b/);
    assert.match(crates.cargo[0], /-- --skip core::a::b$/);
    // A quarantined test is never listed as failing, should it run anyway.
    const failures = path.join(c.dir, 'failures.jsonl');
    fs.writeFileSync(failures, '');
    c.run('crates', { CARGO_FAIL: '1', SBXW_TEST_FAILURES: failures });
    const names = fs.readFileSync(failures, 'utf8').trim().split('\n').map((l) => JSON.parse(l).name);
    assert.deepEqual(names, ['core::x::bad', 'layout_case', 'escapes']);
  },
));

test('a quarantined line without a ticket stops the run before anything starts', withCheckout(
  { quarantine: 'js | flaky (sometimes) one | | 2026-11-25\n' },
  (c) => {
    const r = c.run('all');
    assert.equal(r.status, 1);
    assert.match(r.stderr, /no ticket reference/);
    assert.deepEqual(r.cargo, []);
    assert.match(r.summary.join('\n'), /FAIL/);
  },
));

// The heavy-job lock: $HOME/.sbxw/tests/queue.lock, the test queue's own.
// A stand-in for the queue: holds the lock and says who it is, as the
// queue's script does, until stopped.
async function holdLock(dir) {
  const lock = path.join(dir, '.sbxw/tests/queue.lock');
  fs.mkdirSync(path.dirname(lock), { recursive: true });
  // One process: killed, the lock goes with it.
  const p = spawn('sh', ['-c', `exec 9>>'${lock}'; flock 9; echo "$$ a stand-in queue" > '${lock}.holder'; echo ready; exec sleep 60`]);
  await new Promise((resolve) => p.stdout.once('data', resolve));
  return { lock, stop: () => p.kill('SIGKILL') };
}
const hasFlock = spawnSync('sh', ['-c', 'command -v flock']).status === 0;

test('two runs started together do not overlap: the second waits, says for whom, then runs', { skip: !hasFlock && 'no flock here' }, withCheckout({}, async (c) => {
  const times = path.join(c.dir, 'times');
  const env = { CARGO_SLEEP: '2', CARGO_TIMES: times, RUN_SUITE_LOCK_EVERY: '1' };
  const [a, b] = await Promise.all([c.start('crates', env), c.start(['crates', 'x'], env)]);
  assert.equal(a.status, 0, a.stderr);
  assert.equal(b.status, 0, b.stderr);
  const t = fs.readFileSync(times, 'utf8').trim().split('\n').map((l) => l.split(' '));
  assert.deepEqual(t.map(([k]) => k), ['start', 'end', 'start', 'end'], `one after the other: ${t.join(' ')}`);
  assert.ok(Number(t[2][1]) >= Number(t[1][1]), 'the second started once the first was over');
  const waited = [a, b].find((r) => /waiting for the heavy-job lock/.test(r.stderr));
  assert.ok(waited, 'one of them waited, and said so');
  assert.match(waited.stderr, /^run-suite: waiting for the heavy-job lock, held by run-suite\.sh crates( x)? in .* \(pid \d+\); giving up after 1800 s$/m);
  // Then again while it waits, naming the holder, then it gets the lock: in
  // that order. The seconds are whole seconds measured by bash's SECONDS,
  // so a wait of just over 1 s reads 1 or 2 (it read 2 about once in 20):
  // only their order is checked, never which whole second a line fell in.
  const lines = waited.stderr.split('\n');
  const at = (re) => lines.findIndex((l) => re.test(l));
  const first = at(/^run-suite: waiting for the heavy-job lock, held by /);
  const again = at(/^run-suite: still waiting for the heavy-job lock after \d+ s, held by run-suite\.sh crates( x)? in /);
  const got = at(/^run-suite: got the heavy-job lock after \d+ s$/);
  assert.ok(first >= 0 && again > first && got > again, `waits, says so again naming the holder, then gets the lock:\n${waited.stderr}`);
  const secs = (i) => Number(lines[i].match(/after (\d+) s/)[1]);
  assert.ok(secs(again) >= 1 && secs(got) >= secs(again), `the seconds only grow: ${secs(again)} then ${secs(got)}`);
}));

test('a run under the queue\'s lock does not wait for its own parent; another one gives up at its limit', { skip: !hasFlock && 'no flock here' }, withCheckout({}, async (c) => {
  // A queue script from before SBXW_HEAVY_LOCK_HELD (a daemon older than
  // this script; nobody rebuilds it for a CI run): it holds the lock on fd 9,
  // which its command inherits, and sets no variable. Its run-suite.sh does
  // not wait for it (it once waited 1800 s for its own parent, and gave up).
  const lockFile = path.join(c.dir, '.sbxw/tests/queue.lock');
  fs.mkdirSync(path.dirname(lockFile), { recursive: true });
  const oldQueue = `exec 9>"$HOME/.sbxw/tests/queue.lock"; flock -w 5 9 || exit 9`;
  const old = c.run('crates', { SBXW_TEST_SUITE: 'p-1', RUN_SUITE_LOCK_WAIT: '2' }, oldQueue);
  assert.equal(old.status, 0, old.stderr);
  assert.doesNotMatch(old.stderr, /heavy-job lock/);
  assert.equal(old.cargo.length, 1, 'it ran');
  fs.rmSync(path.join(c.dir, 'cargo.log'));
  const q = await holdLock(c.dir);
  try {
    // The queue's script exports SBXW_HEAVY_LOCK_HELD for its command.
    const inner = c.run('crates', { SBXW_HEAVY_LOCK_HELD: q.lock, RUN_SUITE_LOCK_WAIT: '2' });
    assert.equal(inner.status, 0, inner.stderr);
    assert.doesNotMatch(inner.stderr, /heavy-job lock/);
    assert.equal(inner.cargo.length, 1);
    // Anyone else waits, says so every RUN_SUITE_LOCK_EVERY seconds, and
    // gives up with 75: neither a failure (1) nor a usage error (2).
    const t0 = Date.now();
    const out = c.run('crates', { SBXW_HEAVY_LOCK_HELD: '/elsewhere/queue.lock', RUN_SUITE_LOCK_WAIT: '3', RUN_SUITE_LOCK_EVERY: '1' });
    assert.equal(out.status, 75, out.stderr);
    assert.ok(Date.now() - t0 >= 2900, 'it waited its limit');
    assert.match(out.stderr, /^run-suite: waiting for the heavy-job lock, held by a stand-in queue \(pid \d+\); giving up after 3 s$/m);
    assert.match(out.stderr, /still waiting for the heavy-job lock after [12] s, held by a stand-in queue/);
    assert.match(out.stderr, /gave up after 3 s waiting for the heavy-job lock \(.*queue\.lock\), held by a stand-in queue \(pid \d+\): nothing ran\. Run again later; RUN_SUITE_NO_LOCK=1 runs without it/);
    assert.equal(out.cargo.length, 1, 'nothing more ran');
    assert.deepEqual(out.summary, []);
    // Under the queue, never 75 (read as a failed test, and retried): the
    // queue's script that waited its 15 minutes and ran without the lock
    // (its fd 9 open, not locked) has its run-suite.sh run at once, and
    // one with no lock file open runs at its limit, each saying so.
    const ranOn = c.run('crates', { SBXW_TEST_SUITE: 'p-1', RUN_SUITE_LOCK_WAIT: '60' }, `exec 9>"$HOME/.sbxw/tests/queue.lock"; flock -n 9 && exit 9`);
    assert.equal(ranOn.status, 0, ranOn.stderr);
    assert.match(ranOn.stderr, /the heavy-job lock is held by a stand-in queue \(pid \d+\) and the test queue already waited for it: running without it/);
    const atLimit = c.run('crates', { SBXW_TEST_SUITE: 'p-1', RUN_SUITE_LOCK_WAIT: '1' });
    assert.equal(atLimit.status, 0, atLimit.stderr);
    assert.match(atLimit.stderr, /waited 1 s for the heavy-job lock, held by a stand-in queue \(pid \d+\): running without it, as the test queue does/);
    assert.equal(atLimit.cargo.length, 3, 'both ran');
    // A holder that is gone is not named.
    fs.writeFileSync(`${q.lock}.holder`, '999999999 an old run\n');
    assert.match(c.run('crates', { RUN_SUITE_LOCK_WAIT: '1' }).stderr, /held by a job that did not say who it is/);
    // RUN_SUITE_NO_LOCK: runs at once, and says it.
    const skip = c.run('crates', { RUN_SUITE_NO_LOCK: '1', RUN_SUITE_LOCK_WAIT: '1' });
    assert.equal(skip.status, 0, skip.stderr);
    assert.match(skip.stderr, /RUN_SUITE_NO_LOCK is set: running without the heavy-job lock/);
    assert.equal(skip.cargo.length, 4);
  } finally {
    q.stop();
  }
}));
