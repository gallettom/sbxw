// The status hook's transcript reader (assets/status-hook.js, between its
// BEGIN history and END history markers), against scripted transcripts in a
// temporary directory: one that grows, one truncated, unknown entries, a
// bounded read that catches up, a backfill from the tail, an oversized line.
// Every text is invented. The title cases are at the end.
// Run: node --test tests/js/*.test.mjs
import { test } from 'node:test';
import { growth } from './growth.mjs';
import assert from 'node:assert/strict';
import { readFileSync, writeFileSync, appendFileSync, readdirSync } from 'node:fs';
import { createRequire } from 'node:module';
import { join } from 'node:path';
import vm from 'node:vm';
import { tempDir } from './temp.mjs';

const src = readFileSync(new URL('../../assets/status-hook.js', import.meta.url), 'utf8');
const block = src.slice(src.indexOf('// BEGIN history'), src.indexOf('// END history'));
const require = createRequire(import.meta.url);

function load() {
  const ctx = vm.createContext({ require, fs: require('fs'), Buffer, setTimeout, clearTimeout, Date });
  vm.runInContext(`${block}
    globalThis.api = { readTail, entryItems, stateAfter, saveState, loadState, transcriptProblem, toolInput };
    globalThis.sync = syncHistory;`, ctx);
  // Values come back through JSON: the context's arrays are another realm's.
  const api = {};
  for (const [k, f] of Object.entries(ctx.api)) {
    api[k] = (...a) => {
      const r = f(...a);
      return r === undefined ? r : JSON.parse(JSON.stringify(r));
    };
  }
  api.sync = (tp, sid, dir, post, opts) => new Promise((resolve) => ctx.sync(tp, sid, dir, post, opts, (info) => resolve(JSON.parse(JSON.stringify(info)))));
  return api;
}

// The daemon's side of a transcript post, as `ingest_transcript` does it
// (crates/core/src/history.rs): a post must start at `next`, else 409; a
// reset clears the log; a fresh daemon (after a restart) knows nothing.
function fakeDaemon() {
  const d = { next: null, items: [], posts: [] };
  d.post = (body, then) => {
    const b = JSON.parse(JSON.stringify(body));
    d.posts.push(b);
    if (b.reset) d.items = [];
    else if (!(d.next === b.from || (d.next === null && b.from === 0))) return then(409, { next: d.next ?? 0 });
    d.next = b.to;
    d.items.push(...b.items);
    then(200, { next: b.to });
  };
  d.restart = () => { d.next = null; d.items = []; };
  return d;
}

const SID = '0f9e8d7c-aaaa-bbbb-cccc-000000000001';
const line = (o) => JSON.stringify({ sessionId: SID, timestamp: '2026-11-19T10:00:00Z', ...o }) + '\n';
const user = (text) => line({ type: 'user', message: { role: 'user', content: text } });
const said = (...blocks) => line({ type: 'assistant', message: { role: 'assistant', content: blocks } });

function transcript() {
  const dir = tempDir('sbxw-hook-test-');
  return { dir, path: join(dir, SID + '.jsonl') };
}

// What the hook keeps after a 200: the daemon accepted up to `to`.
const accept = (api, piece) => api.stateAfter(200, { next: piece.to }, piece);

test('a growing transcript is read incrementally, complete lines only', () => {
  const api = load();
  const t = transcript();
  writeFileSync(t.path, user('Fix the basket') + said({ type: 'thinking', thinking: 'hidden' }, { type: 'text', text: 'On it.' }));
  let piece = api.readTail(t.path, {}, SID);
  assert.equal(piece.from, 0);
  assert.equal(piece.reset, false);
  assert.deepEqual(piece.items.map((i) => i.t), ['user', 'assistant']);
  assert.ok(!JSON.stringify(piece.items).includes('hidden'), 'thinking is never read out');
  let st = accept(api, piece);

  // Nothing new: nothing to post.
  piece = api.readTail(t.path, st, SID);
  assert.equal(piece.to, piece.from);

  // A tool call, its result, and a line still being written.
  const half = said({ type: 'text', text: 'Next step' });
  appendFileSync(t.path,
    said({ type: 'tool_use', id: 'tu1', name: 'Edit', input: { file_path: '/w/a.rs', old_string: 'a\nb', new_string: 'c' } }) +
    line({ type: 'user', message: { content: [{ type: 'tool_result', tool_use_id: 'tu1', content: 'x'.repeat(5000) }] } }) +
    half.slice(0, 10));
  piece = api.readTail(t.path, st, SID);
  assert.equal(piece.from, st.off);
  assert.deepEqual(piece.items.map((i) => i.t), ['tool_use', 'tool_result']);
  assert.deepEqual(piece.items[0].input, { file_path: '/w/a.rs', lines_old: 2, lines_new: 1 }, 'the edit\'s text stays in the sandbox');
  assert.equal(piece.items[1].head.length, 2000);
  assert.equal(piece.items[1].size, 5000);
  st = accept(api, piece);
  appendFileSync(t.path, half.slice(10));
  piece = api.readTail(t.path, st, SID);
  assert.deepEqual(piece.items.map((i) => i.text), ['Next step']);
});

test('a truncated or replaced transcript starts again with a reset', () => {
  const api = load();
  const t = transcript();
  writeFileSync(t.path, user('one') + user('two'));
  const st = accept(api, api.readTail(t.path, {}, SID));
  writeFileSync(t.path, user('new'));
  const piece = api.readTail(t.path, st, SID);
  assert.equal(piece.reset, true);
  assert.equal(piece.from, 0);
  assert.deepEqual(piece.items.map((i) => i.text), ['new']);
});

test('unknown entries, broken lines and sidechains are skipped, never fatal', () => {
  const api = load();
  const t = transcript();
  writeFileSync(t.path,
    line({ type: 'file-history-snapshot', snapshot: {} }) +
    '{not json\n' +
    line({ type: 'a-type-from-the-future', message: { content: 'x' } }) +
    said({ type: 'a-block-from-the-future', data: 1 }, { type: 'redacted_thinking', data: 'zz' }) +
    line({ type: 'assistant', isSidechain: true, message: { content: [{ type: 'text', text: 'subagent' }] } }) +
    line({ type: 'system', subtype: 'compact_boundary' }) +
    line({ type: 'user', isCompactSummary: true, message: { content: 'Summary so far' } }) +
    line({ type: 'user', message: { content: [{ type: 'image', source: { data: 'iVBORw0KGgo' } }, { type: 'text', text: 'see this' }] } }));
  const piece = api.readTail(t.path, {}, SID);
  assert.deepEqual(piece.items.map((i) => i.t), ['compact', 'user', 'image', 'user']);
  assert.equal(piece.items[1].compact_summary, true);
  assert.ok(!JSON.stringify(piece.items).includes('iVBOR'), 'no image data');
  assert.equal(api.readTail(join(t.dir, 'missing.jsonl'), {}, SID), null, 'an unreadable file: nothing, no throw');
});

test('a read is bounded and catches up over the next events', () => {
  const api = load();
  const t = transcript();
  let body = '';
  for (let n = 0; n < 50; n++) body += user('message ' + n + ' ' + 'y'.repeat(100));
  writeFileSync(t.path, body);
  let st = {};
  const seen = [];
  for (let calls = 0; calls < 30 && seen.length < 50; calls++) {
    const piece = api.readTail(t.path, st, SID, { read: 1024 });
    seen.push(...piece.items.map((i) => i.text.split(' ').slice(0, 2).join(' ')));
    st = accept(api, piece);
  }
  assert.equal(seen.length, 50);
  assert.equal(seen[49], 'message 49');
  // Bounded by items too.
  const few = api.readTail(t.path, {}, SID, { items: 5 });
  assert.equal(few.items.length, 5);
  assert.ok(few.to < body.length);
});

test('a first read starts from the tail, on a line boundary, and says so', () => {
  const api = load();
  const t = transcript();
  let body = '';
  for (let n = 0; n < 100; n++) body += user('m' + n);
  writeFileSync(t.path, body);
  const piece = api.readTail(t.path, {}, SID, { backfill: 300 });
  assert.equal(piece.reset, true);
  assert.ok(piece.from > 0);
  assert.equal(piece.items.at(-1).text, 'm99');
  assert.ok(piece.items.every((i) => /^m\d+$/.test(i.text)), 'no half line');
  // The daemon asked for a reset (409, next 0): the next read is from the tail.
  assert.deepEqual(api.stateAfter(409, { next: 0 }, piece), { reset: true });
  assert.equal(api.stateAfter(500, {}, piece), null, 'a failure keeps the state: tried again');
});

test('a line longer than a read is reported from its head and skipped', () => {
  const api = load();
  const t = transcript();
  const big = line({ type: 'user', message: { content: [{ type: 'tool_result', tool_use_id: 'tu9', is_error: true, content: 'z'.repeat(20000) }] } });
  writeFileSync(t.path, big + user('after'));
  let piece = api.readTail(t.path, {}, SID, { read: 4096 });
  assert.equal(piece.items.length, 1);
  assert.equal(piece.items[0].t, 'tool_result');
  assert.equal(piece.items[0].is_error, true);
  assert.equal(piece.items[0].head, '');
  assert.equal(piece.to, Buffer.byteLength(big));
  piece = api.readTail(t.path, accept(api, piece), SID, { read: 4096 });
  assert.deepEqual(piece.items.map((i) => i.text), ['after']);
});

test('only its own session\'s transcript, and the state file holds offsets only', () => {
  const api = load();
  assert.equal(api.transcriptProblem({ session_id: SID, transcript_path: '/home/agent/.claude/projects/x/' + SID + '.jsonl' }), '');
  assert.equal(api.transcriptProblem({ session_id: SID, transcript_path: '/home/agent/.env' }), 'not_this_sessions');
  assert.equal(api.transcriptProblem({ session_id: '../etc', transcript_path: '/x/../etc.jsonl' }), 'no_session');
  assert.equal(api.transcriptProblem({ session_id: SID }), 'no_path');
  const dir = tempDir('sbxw-hook-state-');
  api.saveState(dir, SID, { off: 10, ino: 5, text: 'never stored', items: [{ t: 'user', text: 'no' }] });
  assert.deepEqual(readdirSync(dir), [SID + '.json']);
  assert.deepEqual(JSON.parse(readFileSync(join(dir, SID + '.json'), 'utf8')), { off: 10, ino: 5 });
  assert.deepEqual(api.loadState(dir, 'nobody'), {});
});

test('a resumed transcript names the session it came from', () => {
  const api = load();
  const t = transcript();
  writeFileSync(t.path, JSON.stringify({ type: 'user', sessionId: 'aaaa-old', message: { content: 'before' } }) + '\n' + user('after'));
  assert.equal(api.readTail(t.path, {}, SID).prior, 'aaaa-old');
});

// Guards against a quadratic pass in readTail, which runs inside the hook's
// 2 s budget: a full 256 KB chunk costs about ten times a 25.6 KB one
// (growth.mjs), and yields its items.
test('reading a full chunk costs about ten times a tenth of one', () => {
  const api = load();
  const make = (n) => {
    const t = transcript();
    let body = '';
    while (body.length < n) body += said({ type: 'text', text: 'w'.repeat(500) }, { type: 'tool_use', id: 't', name: 'Bash', input: { command: 'ls' } });
    body = body.slice(0, body.lastIndexOf('\n', n) + 1);
    writeFileSync(t.path, body);
    return { path: t.path, length: body.length };
  };
  const r = growth((f) => api.readTail(f.path, {}, SID), make, 25.6 * 1024);
  assert.ok(api.readTail(r.large.path, {}, SID).items.length > 100);
  assert.ok(r.ok, `cost grew faster than the chunk: ${r.say}`);
});

// The bug seen on the phone: the daemon restarted while the hook had caught
// up with its transcript. The hook read nothing new, posted nothing, so the
// daemon never said 409 {next: 0}, and the log stayed empty until the
// session wrote again (then one 256 KB piece per event).
test('after a daemon restart, a caught-up hook fills the log at its next event', async () => {
  const api = load();
  const t = transcript();
  const dir = tempDir('sbxw-hook-state-');
  let text = '';
  for (let i = 0; i < 40; i++) text += user(`prompt ${i}`) + said({ type: 'text', text: `reply ${i}` });
  writeFileSync(t.path, text);
  const d = fakeDaemon();
  await api.sync(t.path, SID, dir, d.post);
  assert.equal(d.items.length, 80);
  // Caught up: the daemon restarts, the session goes idle; one event comes
  // (a notification) with nothing new in the transcript.
  d.restart();
  await api.sync(t.path, SID, dir, d.post);
  assert.equal(d.items.length, 80, 'the whole tail is back after one event');
  assert.equal(d.next, text.length);
  assert.equal(api.loadState(dir, SID).off, text.length);
  // With the daemon in step, a caught-up event posts one empty piece.
  const before = d.posts.length;
  await api.sync(t.path, SID, dir, d.post);
  assert.equal(d.posts.length, before + 1);
  assert.deepEqual(d.posts.at(-1).items, []);
});

test('a backfill through lines longer than a read reaches the end in one event', async () => {
  const api = load();
  const t = transcript();
  const dir = tempDir('sbxw-hook-state-');
  const big = (n) => line({ type: 'user', message: { content: [{ type: 'tool_result', tool_use_id: 'tu' + n, content: [{ type: 'image', source: { data: 'A'.repeat(20000) } }] }] } });
  let text = '';
  for (let i = 0; i < 30; i++) text += user(`old ${i}`) + said({ type: 'text', text: `old reply ${i}` });
  text += big(1) + user('after the first image') + big(2) + big(3) + said({ type: 'text', text: 'last words' });
  writeFileSync(t.path, text);
  const d = fakeDaemon();
  const limits = { read: 4096, backfill: 64 * 1024 };
  // Caught up before a restart.
  api.saveState(dir, SID, { off: text.length });
  await api.sync(t.path, SID, dir, d.post, { limits });
  assert.equal(d.next, text.length, 'stuck short of the end');
  const texts = d.items.map((i) => i.text).filter(Boolean);
  assert.equal(texts.at(-1), 'last words');
  assert.ok(texts.includes('after the first image'));
  assert.equal(d.items.filter((i) => i.oversized).length, 3);
});

test('one event posts at most a bounded number of pieces; the next event goes on', async () => {
  const api = load();
  const t = transcript();
  const dir = tempDir('sbxw-hook-state-');
  let text = '';
  for (let i = 0; i < 400; i++) text += user(`prompt ${i} ` + 'x'.repeat(200));
  writeFileSync(t.path, text);
  const d = fakeDaemon();
  const opts = { limits: { read: 4096, backfill: 1 << 30 }, rounds: 3 };
  await api.sync(t.path, SID, dir, d.post, opts);
  assert.equal(d.posts.length, 3);
  const after1 = d.next;
  assert.ok(after1 > 0 && after1 < text.length);
  await api.sync(t.path, SID, dir, d.post, opts);
  assert.equal(d.posts.length, 6);
  assert.equal(d.posts[3].from, after1);
});

test('a daemon that does not answer never holds the hook past its budget', async () => {
  const api = load();
  const t = transcript();
  const dir = tempDir('sbxw-hook-state-');
  writeFileSync(t.path, user('hello'));
  // The 100 ms budget is the real timeout under test: the post never answers,
  // so without it sync never ends. The bound, 100 times the budget, only
  // stops that hang; a loaded machine does not reach it.
  const t0 = Date.now();
  const info = await api.sync(t.path, SID, dir, () => {}, { budgetMs: 100 });
  assert.ok(Date.now() - t0 < 10000, `${Date.now() - t0} ms`);
  assert.equal(info.status, 0);
  assert.deepEqual(api.loadState(dir, SID), {}, 'nothing kept: the same piece is posted again next time');
  // Down (refused at once): nothing kept either.
  await api.sync(t.path, SID, dir, (b, then) => then(0, null));
  assert.deepEqual(api.loadState(dir, SID), {});
});

// A message the person sends while the agent works is queued. Taken at the
// turn's end it becomes an ordinary `user` entry; taken in the middle of the
// turn, Claude Code writes only a `queued_command` attachment for it.
const enqueue = (content) => line({ type: 'queue-operation', operation: 'enqueue', content });
const dequeue = () => line({ type: 'queue-operation', operation: 'dequeue' });
const absorbed = (content, n) => line({ type: 'queue-operation', operation: 'remove', content, reason: 'absorbed_mid_turn', commandUuid: 'cmd-' + n, deliveryId: 'dl-' + n });
const queued = (prompt, n, origin = { kind: 'human' }, extra = {}) => line({
  type: 'attachment', uuid: 'att-' + n, timestamp: '2026-11-19T10:00:05Z',
  attachment: { type: 'queued_command', prompt, source_uuid: 'cmd-' + n, delivery_id: 'dl-' + n, commandMode: 'prompt', origin, timestamp: '2026-11-19T10:00:03Z', humanTurn: true, ...extra },
});
const toolUse = (id) => said({ type: 'tool_use', id, name: 'Bash', input: { command: 'ls' } });
const toolResult = (id) => line({ type: 'user', message: { content: [{ type: 'tool_result', tool_use_id: id, content: 'a\nb' }] } });

test('a message taken mid-turn is the person\'s prompt, once, between the steps that took it', async () => {
  const api = load();
  const t = transcript();
  const dir = tempDir('sbxw-hook-state-');
  writeFileSync(t.path, user('Tidy the shelf') + toolUse('tu1') + enqueue('also the drawer')
    + toolResult('tu1') + absorbed('also the drawer', 1) + queued('also the drawer', 1) + toolUse('tu2') + toolResult('tu2')
    + said({ type: 'text', text: 'Both done.' }));
  const d = fakeDaemon();
  await api.sync(t.path, SID, dir, d.post);
  assert.deepEqual(d.items.map((i) => i.t + (i.text ? ':' + i.text : '')),
    ['user:Tidy the shelf', 'tool_use', 'tool_result', 'user:also the drawer', 'tool_use', 'tool_result', 'assistant:Both done.']);
  const p = d.items[3];
  assert.equal(p.meta, false);
  assert.equal(p.at, Date.parse('2026-11-19T10:00:05Z'), 'when the agent took it');
});

test('a message queued then taken at the turn\'s end gives one prompt', () => {
  const api = load();
  const t = transcript();
  writeFileSync(t.path, user('first') + toolUse('tu1') + enqueue('second') + toolResult('tu1')
    + said({ type: 'text', text: 'Done.' }) + dequeue() + user('second') + said({ type: 'text', text: 'And that.' }));
  const piece = api.readTail(t.path, {}, SID);
  assert.deepEqual(piece.items.filter((i) => i.t === 'user' && i.text === 'second').length, 1);
});

test('a queued command not from the person gives no prompt', () => {
  const api = load();
  const t = transcript();
  writeFileSync(t.path,
    queued('<cross-session-message from="x">hi</cross-session-message>', 1, { kind: 'peer', from: 'x', name: 'x' }, { isMeta: true, humanTurn: undefined })
    + queued('<task-notification>done</task-notification>', 2, { kind: 'task-notification', producer: 'p' }, { commandMode: 'task-notification' })
    + queued('typed as a command', 3, { kind: 'human' }, { commandMode: 'bash' })
    + queued('no origin', 4, null)
    + line({ type: 'attachment', attachment: { type: 'hook_success', content: 'ok' } }));
  assert.deepEqual(api.readTail(t.path, {}, SID).items, []);
});

test('a re-read (reset, 409, restart backfill) gives an absorbed message once', async () => {
  const api = load();
  const t = transcript();
  const dir = tempDir('sbxw-hook-state-');
  const text = user('go') + toolUse('tu1') + toolResult('tu1') + queued('and this', 1) + said({ type: 'text', text: 'ok' });
  writeFileSync(t.path, text);
  const d = fakeDaemon();
  const count = () => d.items.filter((i) => i.text === 'and this').length;
  await api.sync(t.path, SID, dir, d.post);
  assert.equal(count(), 1);
  // The daemon restarted: the backfill brings it back once.
  d.restart();
  await api.sync(t.path, SID, dir, d.post);
  assert.equal(count(), 1);
  // Out of step (409): posted again from the daemon's offset.
  d.next = 0;
  d.items = [];
  api.saveState(dir, SID, { off: text.length });
  await api.sync(t.path, SID, dir, d.post);
  assert.equal(count(), 1);
  // A reset from the hook's side.
  api.saveState(dir, SID, { reset: true });
  await api.sync(t.path, SID, dir, d.post);
  assert.equal(count(), 1);
});

test('a malformed queued command is skipped without an error', () => {
  const api = load();
  const t = transcript();
  writeFileSync(t.path,
    line({ type: 'attachment' })
    + line({ type: 'attachment', attachment: 'queued_command' })
    + line({ type: 'attachment', attachment: { type: 'queued_command' } })
    + line({ type: 'attachment', attachment: { type: 'queued_command', commandMode: 'prompt', origin: 'human', prompt: 'x' } })
    + queued(42, 1) + queued('   ', 2) + queued([null, 7, { type: 'text' }], 3)
    + queued([{ type: 'text', text: 'blocks too' }, { type: 'image', source: {} }], 4)
    + queued('x'.repeat(100000), 5));
  const items = api.readTail(t.path, {}, SID).items;
  assert.deepEqual(items.map((i) => i.t), ['user', 'image', 'user']);
  assert.equal(items[0].text, 'blocks too');
  assert.ok(items[2].text.length < 100000, 'clipped like every prompt');
});

// The session's title (hook v8): the transcript repeats `ai-title` and
// `custom-title` entries; the hook posts each kind's last one, only when it
// differs from what the daemon was last told (the daemon decides which shows:
// the person's wins). The state file holds a digest of each, never the text.
const aiTitle = (t) => line({ type: 'ai-title', aiTitle: t });
const customTitle = (t) => line({ type: 'custom-title', customTitle: t });

test('the last title of each kind is read, wherever the read starts, and none is none', () => {
  const api = load();
  const t = transcript();
  writeFileSync(t.path, user('Fix the totals') + said({ type: 'text', text: 'On it.' }));
  let piece = api.readTail(t.path, {}, SID);
  assert.equal(piece.ai_title, undefined, 'no title entries: none');
  assert.equal(piece.custom_title, undefined);
  let st = accept(api, piece);

  // Repeated entries: the last of a kind wins. The person's comes first here
  // and the generated one after it: both are reported, the daemon picks.
  appendFileSync(t.path, customTitle('Totals row') + aiTitle("Fix the export's totals") + user('more') + aiTitle("Fix the export's totals row") + aiTitle('  '));
  piece = api.readTail(t.path, st, SID);
  assert.equal(piece.ai_title, "Fix the export's totals row", 'a blank title entry says nothing');
  assert.equal(piece.custom_title, 'Totals row');
  assert.deepEqual(piece.items.map((i) => i.t), ['user'], 'title entries are no history items');
  st = accept(api, piece);

  // A read from an offset in the middle of the file sees only what follows it.
  appendFileSync(t.path, said({ type: 'text', text: 'Done.' }) + customTitle('Totals row, rounded'));
  piece = api.readTail(t.path, st, SID);
  assert.equal(piece.from, st.off);
  assert.equal(piece.custom_title, 'Totals row, rounded');
  assert.equal(piece.ai_title, undefined, 'a kind not in this read is not repeated');

  // A first read from the tail (a backfill, a restart) ends on the right one.
  let body = '';
  for (let n = 0; n < 60; n++) body += user('m' + n) + (n % 3 === 0 ? aiTitle('Title ' + n) : '');
  writeFileSync(t.path, body + customTitle('Chosen') + user('last'));
  piece = api.readTail(t.path, {}, SID, { backfill: 1800 });
  assert.equal(piece.reset, true);
  assert.equal(piece.ai_title, 'Title 57');
  assert.equal(piece.custom_title, 'Chosen');

  // Wrong shapes are skipped, a long one is bounded.
  writeFileSync(t.path, line({ type: 'ai-title', aiTitle: 7 }) + line({ type: 'custom-title' }) + line({ type: 'ai-title', aiTitle: 'x'.repeat(5000) }));
  piece = api.readTail(t.path, {}, SID);
  assert.equal(piece.ai_title.length, 400);
  assert.equal(piece.custom_title, undefined);
});

test('a title is posted when it changed, not again when it did not, and again after a daemon restart', async () => {
  const api = load();
  const t = transcript();
  const dir = tempDir('sbxw-hook-state-');
  const d = fakeDaemon();
  const titles = () => d.posts.map((p) => [p.ai_title, p.custom_title]);
  writeFileSync(t.path, user('a') + aiTitle("Fix the export's totals row"));
  await api.sync(t.path, SID, dir, d.post);
  assert.deepEqual(titles(), [["Fix the export's totals row", undefined]]);

  // The same entry written again, with new items: not posted again. A
  // caught-up event posts its empty piece with no title either.
  appendFileSync(t.path, user('b') + aiTitle("Fix the export's totals row"));
  await api.sync(t.path, SID, dir, d.post);
  await api.sync(t.path, SID, dir, d.post);
  assert.deepEqual(titles().slice(1), [[undefined, undefined], [undefined, undefined]]);

  // A new generated one, then the person's: each posted once, in its own field.
  appendFileSync(t.path, aiTitle('Fix the totals') + customTitle('Totals row'));
  await api.sync(t.path, SID, dir, d.post);
  assert.deepEqual(titles().at(-1), ['Fix the totals', 'Totals row']);
  appendFileSync(t.path, customTitle('Totals row') + user('c'));
  await api.sync(t.path, SID, dir, d.post);
  assert.deepEqual(titles().at(-1), [undefined, undefined]);

  // The state file keeps digests, never a title.
  const kept = readFileSync(join(dir, SID + '.json'), 'utf8');
  assert.ok(!kept.includes('Totals') && !kept.includes('export'), kept);
  assert.match(JSON.parse(kept).tai, /^[0-9a-f]{16}$/);

  // The daemon restarts and knows nothing: the backfill tells it the titles again.
  d.restart();
  await api.sync(t.path, SID, dir, d.post);
  const after = d.posts.filter((p) => p.reset);
  assert.deepEqual(after.map((p) => [p.ai_title, p.custom_title]).at(-1), ['Fix the totals', 'Totals row']);
  // A post the daemon refused (not 200) is not counted as told: sent again.
  appendFileSync(t.path, customTitle('Totals, rounded'));
  const before = d.posts.length;
  await api.sync(t.path, SID, dir, (body, then) => then(500, {}));
  await api.sync(t.path, SID, dir, d.post);
  assert.equal(d.posts.length, before + 1);
  assert.equal(d.posts.at(-1).custom_title, 'Totals, rounded');
});

test('a title the piece did not take (its budget ended before the line) comes with the piece that does', () => {
  const api = load();
  const t = transcript();
  writeFileSync(t.path, user('a') + user('b') + aiTitle('Early one') + user('c') + customTitle('Late one'));
  const first = api.readTail(t.path, {}, SID, { items: 2 });
  assert.deepEqual(first.items.map((i) => i.text), ['a', 'b']);
  assert.equal(first.ai_title, 'Early one', 'a title line sits between the items it follows: taken with them');
  const second = api.readTail(t.path, accept(api, first), SID, { items: 2 });
  assert.equal(second.custom_title, 'Late one');
  assert.equal(second.ai_title, undefined);
});
