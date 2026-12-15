// The Mac web UI's Abandon merge (assets/js/plans.js, between its "plans
// merge pure" markers, and its markup in assets/index.html): when it is
// offered, what the dialog asks, what an abandoned merge says, and that the
// pane's Merge button goes once the merge is abandoned.
// Run: node --test tests/js/*.test.mjs
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import vm from 'node:vm';

const read = p => readFileSync(new URL(`../../${p}`, import.meta.url), 'utf8');
const src = read('assets/js/plans.js');
const pure = src.slice(src.indexOf('// BEGIN plans merge pure'), src.indexOf('// END plans merge pure'));
const html = read('assets/index.html');

const batchPure = src.slice(src.indexOf('// BEGIN plans batch pure'), src.indexOf('// END plans batch pure'));
const util = read('assets/js/util.js');
const esc = util.slice(util.indexOf('function escHtml'), util.indexOf('\n}\n', util.indexOf('function escHtml')) + 2);

const ctx = vm.createContext({});
vm.runInContext(`${esc}\n${pure}\n${batchPure}\nglobalThis.api = { mergeToDo, mergeAbandonable, mergeAbandonedText, MERGE_ABANDON_ASK, mergeBatchText, batchCall, batchHtml, BATCH_ABANDON_ASK };`, ctx);
const { mergeToDo, mergeAbandonable, mergeAbandonedText, MERGE_ABANDON_ASK, mergeBatchText, batchCall, batchHtml, BATCH_ABANDON_ASK } = ctx.api;

test('Abandon merge is offered while the merge is proposed or failed, never while it runs or after', () => {
  const by = Object.fromEntries(['proposed', 'failed', 'merging', 'merged', 'abandoned'].map(s => [s, mergeAbandonable({ state: s })]));
  assert.deepEqual({ ...by }, { proposed: true, failed: true, merging: false, merged: false, abandoned: false });
  assert.equal(mergeAbandonable(undefined), false);
});

test('an abandoned merge is no merge to do: the pane offers no Merge or Retry merge', () => {
  for (const s of ['proposed', 'merging', 'failed']) assert.equal(mergeToDo({ state: s }), true, s);
  for (const s of ['merged', 'abandoned']) assert.equal(mergeToDo({ state: s }), false, s);
  // mergePlanFor, which the pane button reads, goes through mergeToDo.
  const body = src.slice(src.indexOf('function mergePlanFor'), src.indexOf('function openMergePlan'));
  assert.match(body, /if \(!mergeToDo\(p\.merge\)\) continue;/);
});

test('the dialog asks before calling, in the words of the plan, and says what an abandoned merge left', () => {
  assert.equal(MERGE_ABANDON_ASK, 'Abandon the proposed merge? Nothing is merged, and the threads, their branches and worktrees stay as they are. The lead is told.');
  assert.ok(!MERGE_ABANDON_ASK.includes('—'), 'no em dash');
  assert.equal(mergeAbandonedText({ state: 'abandoned', results: [] }), 'You abandoned this merge: nothing was merged. The lead may propose it again.');
  assert.equal(mergeAbandonedText({ state: 'abandoned', results: [{ thread: 'a', ok: true }, { thread: 'b', ok: false }] }),
    'You abandoned this merge. Merged before that: a. The rest was not merged; the lead may propose it again.');
  // The button, quiet beside Not now; the question with its own confirm.
  assert.match(html, /<button class="btn-cancel" id="merge-abandon" hidden>Abandon merge<\/button>\s*<button class="btn-cancel" id="merge-later">/);
  for (const id of ['merge-abandon-ask', 'merge-abandon-text', 'merge-abandon-no', 'merge-abandon-yes']) assert.ok(html.includes(`id="${id}"`), id);
  // Only the confirm calls the route, and its refusal is said as text.
  const route = src.indexOf('/merge/abandon');
  assert.ok(route > src.indexOf("mergeAbandonYes.addEventListener('click'"), 'the call is behind the confirm');
  assert.equal(src.indexOf('/merge/abandon', route + 1), -1, 'called from one place');
  assert.match(src, /showNote\(mergeError, `Abandon merge refused: /);
  assert.match(src, /mergeAbandonYes\.textContent = 'Abandoning…'/);
});

test('a CI merge: Merge and Abandon merge are offered once it is Merged to CI, never while it builds, tests or failed', () => {
  const states = ['merged_ci', 'ci_building', 'ci_testing', 'ci_stale', 'ci_failed'];
  const todo = Object.fromEntries(states.map(s => [s, mergeToDo({ state: s })]));
  assert.deepEqual({ ...todo }, { merged_ci: true, ci_building: false, ci_testing: false, ci_stale: false, ci_failed: false });
  assert.equal(mergeAbandonable({ state: 'merged_ci' }), true);
  // a plan in a batch: no Merge and no Abandon of its own, whatever its
  // state, and the dialog says so in the daemon's words
  for (const st of ['merged_ci', 'proposed', 'failed', 'merging']) {
    assert.equal(mergeToDo({ state: st, batch: 'b-1' }), false, st);
    assert.equal(mergeAbandonable({ state: st, batch: 'b-1' }), false, st);
  }
  const why = 'the Merge of batch b-1 merges this plan with the others in it, all or nothing';
  assert.equal(mergeBatchText({ merge: { state: 'merged_ci', batch: 'b-1' }, merge_status: { why_not: why, can_merge: false } }),
    `This plan is in batch b-1: ${why}.`);
  assert.equal(mergeBatchText({ merge: { state: 'merged_ci' } }), '');
  assert.match(src, /\} else if \(m\.batch\) \{\n\s*outcome\.textContent = mergeBatchText\(plan\);/);
});

test("a batch: one Merge and one Abandon, each calling the daemon's route from its own button", () => {
  assert.deepEqual(JSON.parse(JSON.stringify(batchCall('merge', 'b-1', true))), { url: '/api/batches/b-1/merge', body: { close_threads: true } });
  assert.deepEqual(JSON.parse(JSON.stringify(batchCall('merge', 'b-1', false))), { url: '/api/batches/b-1/merge', body: { close_threads: false } });
  assert.deepEqual(JSON.parse(JSON.stringify(batchCall('abandon', 'b/../x'))), { url: '/api/batches/b%2F..%2Fx/abandon', body: {} });
  // Merge sends the close-the-threads choice; Abandon only after its confirm;
  // each calls once, and a refusal is shown as the daemon's text.
  const merge = src.slice(src.indexOf("batchMerge.addEventListener('click'"), src.indexOf("batchAbandon.addEventListener('click'"));
  assert.match(merge, /batchCall\('merge', s\.id, batchClose\.checked\)/);
  assert.match(merge, /showNote\(batchError, res\.error \|\| 'could not merge'\)/);
  const yes = src.slice(src.indexOf("batchAbandonYes.addEventListener('click'"));
  assert.match(yes, /batchCall\('abandon', s\.id\)/);
  assert.match(yes, /Abandon batch refused: \$\{res\.error/);
  assert.equal((src.match(/batchCall\('/g) || []).length, 2, 'two calls, from the two buttons');
  assert.ok(!src.includes('/api/batches/') || src.indexOf('/api/batches/') > src.indexOf('// BEGIN plans batch pure'), 'the routes only in batchCall');
  // Merge is shown only when the daemon offers it; no rule of the page's own.
  assert.match(src, /batchMerge\.hidden = !!s\.over \|\| !b\.status\?\.can_merge;/);
  for (const id of ['batch-overlay', 'batch-merge', 'batch-abandon', 'batch-abandon-yes', 'batch-close', 'batch-error']) assert.ok(html.includes(`id="${id}"`), id);
  assert.match(html, /id="batch-close" checked>\s*<span>Close the threads after merging<\/span>/);
  assert.ok(!BATCH_ABANDON_ASK.includes('—'), 'no em dash');
});

test('a batch card shows its plans, threads in order, tests and failure, every text escaped', () => {
  const evil = '<img src=x onerror=alert(1)>"\'&';
  const h = batchHtml({
    id: 'b-1', state: 'failed', note: evil,
    status: { word: 'CI failed', detail: evil, why_not: evil, can_merge: false },
    plans: [{ id: 'p-1', summary: evil, threads: ['web'] }, { id: 'p-2', summary: 'two', threads: ['core'] }],
    order: [{ plan: 'p-2', thread: 'core' }, { plan: 'p-1', thread: evil }],
    tests: { ran: 2, reused: 1 },
    ci: { failure: { kind: 'tests', text: evil }, tests: { outcome: 'failed', attempts: [{ outcome: 'failed', log: evil, tail: `</pre>${evil}` }] } },
    failed_tests: [
      { name: evil, alone: 'passed', why_not: evil },
      { name: 'b::real', alone: 'failed', attributed: { plan: 'p-1', thread: evil } },
    ],
  });
  assert.ok(!h.includes('<img'), 'no tag from the data');
  assert.match(h, /<pre class="batch-tail">&lt;\/pre&gt;&lt;img/, 'the tail cannot close its block');
  assert.ok(!/href=|javascript:/.test(h), 'nothing is a link');
  assert.match(h, /<strong>CI failed<\/strong>/);
  assert.match(h, /Test jobs for this batch: 2 run, 1 answered from a stored result\./);
  assert.ok(h.indexOf('>core<') < h.indexOf('&lt;img src=x onerror=alert(1)&gt;&quot;&#39;&amp;</span>'), 'threads in merge order');
  assert.match(h, /passed alone: possibly flaky; not attributed: &lt;img/);
  assert.match(h, /failed alone: a real failure; attributed to <code>sbxw\/&lt;img/);
  assert.match(h, /Attempt 1 of 1: failed, log <code>&lt;img/);
});
