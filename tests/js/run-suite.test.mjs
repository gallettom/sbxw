// scripts/run-suite.sh in a throwaway checkout: a copy of the script, a
// quarantine list, two tiny js tests (one failing) and a fake `cargo` that
// records its arguments. Nothing here runs the repository's real suites.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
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
  for (const f of ['run-suite.sh', 'quarantine.mjs', 'js-ledger.mjs']) fs.copyFileSync(path.join(root, 'scripts', f), path.join(dir, 'scripts', f));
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
  // CARGO_FAIL, leave a temp folder on CARGO_LEAK
  fs.writeFileSync(
    path.join(dir, 'bin/cargo'),
    `#!/bin/sh
echo "$PWD|$CARGO_TARGET_DIR|$CARGO_PROFILE_DEV_DEBUG|$CARGO_INCREMENTAL|$*" >> "$CARGO_LOG"
if [ -n "$CARGO_NONE" ]; then echo "test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 9 filtered out"; else echo "test result: ok. 7 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out"; fi
[ -z "$CARGO_LEAK" ] || mkdir "$TMPDIR/sbxw-left-behind-1"
[ -z "$CARGO_FAIL" ] || { echo "test result: FAILED. 3 passed; 2 failed; 0 ignored"; exit 101; }
`,
  );
  fs.chmodSync(path.join(dir, 'bin/cargo'), 0o755);
  // `suite`: one argument, or an array of them (a suite and its filters).
  const run = (suite, env = {}) => {
    const r = spawnSync(path.join(dir, 'scripts/run-suite.sh'), suite === undefined ? [] : [suite].flat(), {
      cwd: dir,
      encoding: 'utf8',
      env: { PATH: `${path.join(dir, 'bin')}:${process.env.PATH}`, HOME: dir, TMPDIR: path.join(dir, 'tmp'), CARGO_LOG: path.join(dir, 'cargo.log'), ...env },
    });
    const cargo = fs.existsSync(path.join(dir, 'cargo.log')) ? fs.readFileSync(path.join(dir, 'cargo.log'), 'utf8').trim().split('\n') : [];
    return { ...r, cargo, summary: r.stdout.split('\n').filter((l) => l.startsWith('suite ') && l.includes(':')) };
  };
  return { dir, run, done: () => fs.rmSync(dir, { recursive: true, force: true }) };
}

const withCheckout = (opts, fn) => () => {
  const c = checkout(opts);
  try {
    return fn(c);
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
}));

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
