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
vm.runInContext(`${esc}\n${pure}\n${batchPure}\nglobalThis.api = { mergeToDo, mergeAbandonable, mergeAbandonedText, MERGE_ABANDON_ASK, mergeBatchText, batchCall, batchHtml, BATCH_ABANDON_ASK, mergeReviewText, keepReviewFields, withReviewFields, reviewReadWanted, batchReviewText };`, ctx);
const { mergeToDo, mergeAbandonable, mergeAbandonedText, MERGE_ABANDON_ASK, mergeBatchText, batchCall, batchHtml, BATCH_ABANDON_ASK, mergeReviewText, keepReviewFields, withReviewFields, reviewReadWanted, batchReviewText } = ctx.api;
const plain = v => JSON.parse(JSON.stringify(v));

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

  // The person's diff review at this Merge. Without the daemon's two fields
  // the dialog is as before: no line, the button's own words.
  const bare = { id: 'p-1', sandbox: 'app', merge: { state: 'merged_ci' } };
  assert.deepEqual(plain(mergeReviewText(bare)), { line: '', label: '' });
  assert.deepEqual(plain(mergeReviewText({ ...bare, review_unanswered_line: null, merge_label: null })), { line: '', label: '' });
  // With them: the line and the label, the daemon's words.
  const reviewed = { reviews: [{ source: 'ci', unanswered: 2 }], review_unanswered_line: '2 remarks sent, not answered yet', merge_label: 'Merge anyway' };
  assert.deepEqual(plain(mergeReviewText({ ...bare, ...reviewed })), { line: '2 remarks sent, not answered yet', label: 'Merge anyway' });
  // A round sent while the page is open: the `plan` event carries no review
  // field (nothing to show yet) and asks for the list, whose fields make the
  // line appear; a later event does not make it vanish; once every remark is
  // answered the list has none and the line goes.
  let stored = keepReviewFields(undefined, bare);
  const event = { ...bare, updated_ms: 2 };
  stored = keepReviewFields(stored, event);
  assert.equal(mergeReviewText(stored).line, '');
  assert.equal(reviewReadWanted(stored), true);
  stored = withReviewFields(stored, { ...bare, ...reviewed, summary: 'not taken from the list' });
  assert.equal(mergeReviewText(stored).line, '2 remarks sent, not answered yet');
  assert.deepEqual([stored.updated_ms, stored.summary], [2, undefined], 'only the review fields are taken');
  stored = keepReviewFields(stored, { ...bare, updated_ms: 3 });
  assert.deepEqual(plain(mergeReviewText(stored)), { line: '2 remarks sent, not answered yet', label: 'Merge anyway' });
  assert.equal(stored.updated_ms, 3);
  stored = withReviewFields(stored, { ...bare, reviews: [{ source: 'ci', unanswered: 0 }], review_unanswered_line: null, merge_label: null });
  assert.deepEqual(plain(mergeReviewText(stored)), { line: '', label: '' });
  assert.deepEqual(plain(mergeReviewText(withReviewFields({ ...bare, ...reviewed }, bare))), { line: '', label: '' }, 'no review in the list, none kept');
  // The list is read again only for a merge that waits on a click, its own
  // or its batch's; never for a plan without one, a closed one or a CI run.
  const wanted = Object.fromEntries(['proposed', 'failed', 'merged_ci', 'merging', 'ci_building', 'ci_testing', 'merged', 'abandoned'].map(st => [st, reviewReadWanted({ merge: { state: st } })]));
  assert.deepEqual({ ...wanted }, { proposed: true, failed: true, merged_ci: true, merging: false, ci_building: false, ci_testing: false, merged: false, abandoned: false });
  assert.deepEqual([reviewReadWanted({}), reviewReadWanted({ closed: true, merge: { state: 'proposed' } }), reviewReadWanted({ merge: { state: 'ci_building', batch: 'b-1' } }), reviewReadWanted({ merge: { state: 'merged', batch: 'b-1' } })], [false, false, true, false]);
  // In the page: the line and the label are set as text, the line goes with
  // the button, the button is not disabled by it, and the click's call is
  // the one it was. The read is the list's, debounced; a failed one changes
  // nothing.
  const paint = src.slice(src.indexOf('function paintMerge'), src.indexOf('// Abandon merge: asked in the dialog first'));
  assert.match(paint, /unanswered\.textContent = over \? '' : review\.line;\n\s*unanswered\.hidden = !unanswered\.textContent;/);
  assert.match(paint, /mergeAll\.textContent = running \? 'Merging…' : review\.label \|\| \(failed \? 'Retry merge' : 'Merge all'\);/);
  assert.match(paint, /mergeAll\.disabled = running \|\| open !== 0;/);
  assert.ok(!/innerHTML[^\n]*review/.test(src), 'never as HTML');
  const click = src.slice(src.indexOf("mergeAll.addEventListener('click'"), src.indexOf("mergeLater.addEventListener('click'"));
  assert.match(click, /const body = \{ close_threads: mergeClose\.checked \};\n\s*if \(plan\.variant === 'shared'\) body\.distillate = keptDistillate\(\);\n\s*const res = await postJsonOrError\(`\/api\/plans\/\$\{encodeURIComponent\(id\)\}\/merge`, body\);/);
  assert.ok(!/review/i.test(click), 'the click reads no review field');
  assert.match(src, /plan = keepReviewFields\(prev, plan\);\n\s*plans\.set\(plan\.id, plan\);\n\s*if \(!seed && reviewReadWanted\(plan\)\) refreshReviewsSoon\(\);/);
  const again = src.slice(src.indexOf('async function refreshReviews'), src.indexOf('// The group hues'));
  assert.match(again, /fetch\('\/api\/plans'\)/);
  assert.match(again, /\} catch \{ \/\* kept as they were \*\/ \}\n\s*if \(!list\) return;/);
  assert.match(again, /if \(reviewSoon\) return;\n\s*reviewSoon = setTimeout\(/);
  assert.match(html, /<span class="merge-unanswered" id="merge-unanswered" role="status" hidden><\/span>\s*<button class="btn-cancel" id="merge-abandon" hidden>/);
  assert.match(read('assets/app.css'), /\.merge-unanswered \{ color: var\(--c-amber-strong\);/);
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

  // The person's diff reviews at the batch's Merge: without unanswered
  // remarks in its plans, no line and the button's own words; with some,
  // one line with the count summed over the plans, and "Merge anyway".
  const batch = { id: 'b-1', plans: [{ id: 'p-1' }, { id: 'p-2' }, { id: 'p-gone' }] };
  const of = plans => id => plans[id];
  assert.deepEqual(plain(batchReviewText(batch, of({}))), { line: '', label: '' });
  assert.deepEqual(plain(batchReviewText(batch, of({ 'p-1': { reviews: [{ source: 'thread:web', unanswered: 0 }], review_unanswered_line: null, merge_label: null }, 'p-2': {} }))), { line: '', label: '' });
  assert.deepEqual(plain(batchReviewText(batch, of({ 'p-1': { reviews: [{ unanswered: 1 }], review_unanswered_line: '1 remark sent, not answered yet', merge_label: 'Merge anyway' } }))),
    { line: '1 remark sent, not answered yet', label: 'Merge anyway' });
  assert.deepEqual(plain(batchReviewText(batch, of({
    'p-1': { reviews: [{ source: 'thread:web', unanswered: 1 }, { source: 'thread:api', unanswered: 2 }], review_unanswered_line: '3 remarks sent, not answered yet', merge_label: 'Merge anyway' },
    'p-2': { reviews: [{ source: 'thread:core', unanswered: 1 }, { unanswered: '<b>' }, null], review_unanswered_line: '1 remark sent, not answered yet', merge_label: 'Merge anyway' },
  }))), { line: '4 remarks sent, not answered yet', label: 'Merge anyway' });
  // In the dialog: as text, with the button, which the daemon alone offers
  // and nothing here disables; the call is batchCall's, as above.
  const paintB = src.slice(src.indexOf('function paintBatch'), src.indexOf("batchMerge.addEventListener('click'"));
  assert.match(paintB, /const review = batchReviewText\(b, id => plans\.get\(id\)\);/);
  assert.match(paintB, /unanswered\.textContent = batchMerge\.hidden \? '' : review\.line;/);
  assert.match(paintB, /batchMerge\.textContent = running \? 'Merging…' : review\.label \|\| 'Merge all';/);
  assert.match(paintB, /batchMerge\.disabled = running;/);
  assert.match(html, /<span class="merge-unanswered" id="batch-unanswered" role="status" hidden><\/span>/);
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
