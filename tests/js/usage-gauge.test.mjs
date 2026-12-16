// The top bar's usage gauges of the web page (assets/js/main.js, its BEGIN
// and END "usage gauge" markers, on the block `id="usage"` of
// assets/index.html): Claude Code's gauge keeps its windows and hide rules and
// carries its name; Codex's exists only when the daemon's answer has `codex`,
// and everything the daemon wrote in it stays text.
// Run: node --test tests/js/usage-gauge.test.mjs
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import vm from 'node:vm';
import { makeDom } from './remote-dom.mjs';

const read = p => readFileSync(new URL(`../../${p}`, import.meta.url), 'utf8');
const between = (src, a, b) => {
  const i = src.indexOf(a);
  const j = src.indexOf(b);
  assert.ok(i >= 0 && j > i, `markers ${a}`);
  return src.slice(i, j);
};

const html = read('assets/index.html');
const block = between(html, '<div class="usage" id="usage"', '</header>');
const gauge = between(read('assets/js/main.js'), '// BEGIN usage gauge', '// END usage gauge');
const marks = between(read('assets/js/accounts.js'), 'const ACCOUNT_MARKS = {', '// END account rules');
const agentMarks = read('assets/js/panes.js').match(/^const AGENT_MARKS = \{[^}]*\};$/m)[0];

const now = Date.UTC(2026, 11, 16, 12, 0, 0);
const later = Math.round(now / 1000) + 2 * 3600;

function page() {
  const dom = makeDom(`<html><body><header>${block}</header></body></html>`, { now });
  const ctx = vm.createContext({ Date: dom.window.Date ?? Date });
  vm.runInContext(`${marks}\n${agentMarks}\n${gauge}\nglobalThis.api = { paintUsage, paintUsageMark, codexUsageWindows, CODEX_USAGE_TITLE };`, ctx);
  const doc = dom.document;
  ctx.api.paintUsageMark(doc.getElementById('usage-mark'), 'claude');
  return { doc, api: ctx.api, paint: u => ctx.api.paintUsage(doc, u) };
}
const claude = { five_hour_pct: 42.4, five_hour_resets_at: later, seven_day_pct: 91, seven_day_resets_at: later, updated_ms: now };
const text = el => el.textContent.replace(/\s+/g, ' ').trim();
const fill = w => w.querySelector('.usage-bar').firstElementChild;
const svgOf = el => el.querySelector('.usage-mark').querySelector('svg');
const wins = el => el.querySelectorAll('.usage-win').filter(w => !w.hidden);

test('no `codex` key and `codex` null: today\'s bar, named for Claude Code, and no Codex element', () => {
  for (const u of [claude, { ...claude, codex: null }]) {
    const { doc, paint } = page();
    paint(u);
    const el = doc.getElementById('usage');
    assert.equal(el.hidden, false);
    assert.equal(el.getAttribute('title'), 'Claude Code: Claude subscription usage, account-wide');
    assert.equal(text(el.querySelector('.usage-title')), 'Claude Code');
    assert.ok(svgOf(el), 'the Claude mark');
    assert.deepEqual(wins(el).map(w => [text(w.querySelector('.usage-lbl')), text(w.querySelector('.usage-pct'))]), [['5-hour', '42%'], ['Weekly', '91%']]);
    const [five, seven] = wins(el);
    assert.equal(fill(five).style.width, '42%');
    assert.ok(!five.classList.contains('warn') && !five.classList.contains('hot'));
    assert.ok(seven.classList.contains('hot'));
    assert.equal(text(five.querySelector('.usage-reset')), 'resets in 2h 00m');
    assert.match(five.title, /^5-hour window: 42% of the subscription window used · resets /);
    assert.equal(doc.getElementById('usage-codex'), null, 'not in the page at all');
    assert.equal(doc.querySelectorAll('.usage').length, 1);
  }
});

test('Claude Code\'s hide rules are unchanged', () => {
  const { doc, paint } = page();
  paint({ updated_ms: now });
  assert.equal(doc.getElementById('usage').hidden, true, 'no window');
  paint({ ...claude, updated_ms: 0 });
  assert.equal(doc.getElementById('usage').hidden, true, 'never updated');
  paint({ ...claude, seven_day_pct: null });
  assert.equal(doc.getElementById('usage').hidden, false);
  assert.equal(doc.getElementById('usage-7d').hidden, true);
  // A reset in the past: faded, no countdown, said in the tooltip.
  paint({ ...claude, five_hour_resets_at: later - 86400 });
  const five = doc.getElementById('usage-5h');
  assert.ok(five.classList.contains('stale'));
  assert.equal(five.querySelector('.usage-reset').hidden, true);
  assert.match(five.title, /but that window reset at /);
});

test('Codex with one window, then two: the mark, the name, the daemon\'s labels', () => {
  const { doc, api, paint } = page();
  paint({ ...claude, codex: { windows: [{ minutes: 10080, label: 'Weekly', pct: 15, resets_at: later }], read_at: now } });
  let el = doc.getElementById('usage-codex');
  assert.ok(el && !el.hidden);
  assert.equal(el.previousElementSibling ?? el.previousSibling, doc.getElementById('usage'), 'beside Claude Code\'s');
  assert.equal(el.title, api.CODEX_USAGE_TITLE);
  assert.match(el.title, /ChatGPT plan's limit as Codex reports it, account-wide/);
  assert.equal(text(el.querySelector('.usage-title')), 'Codex');
  assert.ok(svgOf(el), 'the OpenAI mark');
  assert.notEqual(el.querySelector('.usage-mark').innerHTML, doc.getElementById('usage-mark').innerHTML);
  assert.equal(wins(el).length, 1);
  const w = wins(el)[0];
  assert.equal(text(w.querySelector('.usage-lbl')), 'Weekly');
  assert.equal(text(w.querySelector('.usage-pct')), '15%');
  assert.equal(fill(w).style.width, '15%');
  assert.equal(text(w.querySelector('.usage-reset')), 'resets in 2h 00m');
  assert.match(w.title, /^Weekly: 15% of the ChatGPT plan's window used · resets /);
  assert.equal(el.querySelector('.usage-none'), null);

  paint({ ...claude, codex: { windows: [{ minutes: 300, label: '5-hour', pct: 76, resets_at: later }, { minutes: 10080, label: 'Weekly', pct: 120 }] } });
  assert.equal(doc.querySelectorAll('#usage-codex').length, 1, 'repainted, not doubled');
  el = doc.getElementById('usage-codex');
  assert.deepEqual(wins(el).map(x => [text(x.querySelector('.usage-lbl')), text(x.querySelector('.usage-pct'))]), [['5-hour', '76%'], ['Weekly', '120%']]);
  assert.ok(wins(el)[0].classList.contains('warn'));
  assert.ok(wins(el)[1].classList.contains('hot'));
  assert.equal(fill(wins(el)[1]).style.width, '100%', 'clamped');
  assert.equal(wins(el)[1].querySelector('.usage-reset').hidden, true, 'no reset given');
  // Claude Code's own windows did not move.
  assert.equal(wins(doc.getElementById('usage')).length, 2);

  // The daemon stops saying `codex`: the gauge leaves the page.
  paint(claude);
  assert.equal(doc.getElementById('usage-codex'), null);
});

test('Codex with no window yet: the name and "not reported yet", even when Claude Code\'s gauge is hidden', () => {
  const { doc, paint } = page();
  paint({ codex: { windows: [], read_at: null } });
  assert.equal(doc.getElementById('usage').hidden, true);
  const el = doc.getElementById('usage-codex');
  assert.ok(el && !el.hidden);
  assert.equal(text(el.querySelector('.usage-title')), 'Codex');
  assert.equal(text(el.querySelector('.usage-none')), 'not reported yet');
  assert.equal(wins(el).length, 0);
  // A window without a number is not drawn, and `windows` may be missing.
  for (const codex of [{}, { windows: 'x' }, { windows: [null, { label: 'Weekly' }, { label: 'Weekly', pct: 'a' }] }]) {
    paint({ codex });
    assert.equal(text(doc.getElementById('usage-codex')), 'Codexnot reported yet', JSON.stringify(codex));
  }
  // Not an object: no gauge.
  for (const codex of [undefined, null, false, 0, '', 'x', []]) {
    paint({ codex });
    assert.equal(doc.getElementById('usage-codex'), null, JSON.stringify(codex));
  }
});

test('hostile text in a label stays text, and no key of the answer picks a mark', () => {
  const { doc, api, paint } = page();
  const evil = '<img src=x onerror=alert(1)>';
  paint({ codex: { mark: evil, name: evil, windows: [{ label: evil, pct: 5, mark: 'claude' }, { label: '<b>x</b>', pct: 6 }, { label: 'L'.repeat(200), pct: 7 }, { label: '  ', pct: 8 }, { label: { toString: () => evil }, pct: 9 }] } });
  const el = doc.getElementById('usage-codex');
  assert.equal(el.querySelector('img'), null);
  assert.equal(el.querySelectorAll('b').length, wins(el).length, 'only each countdown\'s own <b>');
  const labels = wins(el).map(w => w.querySelector('.usage-lbl').textContent);
  assert.deepEqual(labels, [evil.slice(0, 24), '<b>x</b>', 'L'.repeat(24), 'Window', 'Window']);
  assert.equal(wins(el)[0].querySelector('.usage-lbl').children.length, 0, 'text, not elements');
  assert.ok(el.innerHTML.includes('&lt;img'), 'escaped when serialized');
  assert.equal(text(el.querySelector('.usage-title')), 'Codex');
  // One drawing each, from the closed tables; an unknown agent draws nothing.
  assert.equal(el.querySelectorAll('svg').length, 1);
  const span = doc.createElement('span');
  for (const word of [evil, 'openai', 'constructor', '__proto__', '']) {
    api.paintUsageMark(span, word);
    assert.equal(span.innerHTML, '', word);
  }
  api.paintUsageMark(span, 'codex');
  assert.equal(span.innerHTML, el.querySelector('.usage-mark').innerHTML);
});
