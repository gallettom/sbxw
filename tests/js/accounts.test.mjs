// Setup → Secrets → Accounts (assets/js/accounts.js, its BEGIN and END
// markers): the shapes are the daemon's, on the table the core and the
// desktop are tested on too (tests/js/account-cases.json), and a row never
// shows a key. Run: node --test tests/js/*.test.mjs
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import vm from 'node:vm';

const read = p => readFileSync(new URL(`../../${p}`, import.meta.url), 'utf8');
const cases = JSON.parse(read('tests/js/account-cases.json'));

function load() {
  const util = read('assets/js/util.js');
  const esc = util.slice(util.indexOf('function escHtml'), util.indexOf('// True for an Enter'));
  const src = read('assets/js/accounts.js');
  const a = src.indexOf('// BEGIN account rules');
  const b = src.indexOf('// END account rules');
  assert.ok(a >= 0 && b > a, 'markers');
  const ctx = vm.createContext({});
  vm.runInContext(`${esc}\n${src.slice(a, b)}\nglobalThis.api = { accountLabelOk, accountKeyOk, accountRefOk, accountRow, accountWhere, ACCOUNT_REF_WORDS };`, ctx);
  return ctx.api;
}

test('the shared table: references, labels and keys as the daemon takes them', () => {
  const { accountLabelOk, accountKeyOk, accountRefOk, ACCOUNT_REF_WORDS } = load();
  for (const r of cases.references.ok) assert.ok(accountRefOk(r), r);
  for (const r of cases.references.refused) assert.ok(!accountRefOk(r), JSON.stringify(r));
  for (const l of cases.labels.ok) assert.ok(accountLabelOk(l), l);
  for (const l of cases.labels.refused) assert.ok(!accountLabelOk(l), JSON.stringify(l));
  for (const k of cases.keys.ok) assert.ok(accountKeyOk(k), k);
  for (const k of cases.keys.refused) assert.ok(!accountKeyOk(k), JSON.stringify(k));
  // The words are the daemon's (crates/core/src/accounts.rs, Reference::parse).
  const core = read('crates/core/src/accounts.rs');
  const words = core.match(/const REF_WORDS: &str = "([^"]+)";/)[1];
  assert.equal(ACCOUNT_REF_WORDS, `not a reference sbxw takes: give ${words}`);
});

test('a row says where the key is, never what it is, and the global sign-in has no button', () => {
  const { accountRow } = load();
  const global = { id: 'claude-ai', label: 'claude.ai sign-in', kind: 'claude_ai', kind_label: 'claude.ai sign-in', provider_label: 'Anthropic', global: true, secret: { at: 'sbx' } };
  const g = accountRow(global, -1, 2);
  assert.ok(g.includes('sbx&#39;s sign-in') && g.includes('always first'), g);
  assert.ok(!g.includes('data-act'), 'the global sign-in cannot be moved, edited or removed');

  const kc = { id: 'a-0123456789ab', label: 'Work <key>', kind: 'api_key', kind_label: 'API key', provider_label: 'Anthropic', global: false, position: 0, may_propose: false, secret: { at: 'keychain' }, present: true };
  const r = accountRow(kc, 0, 2);
  assert.ok(r.includes('stored in Keychain') && r.includes('not proposed'), r);
  assert.ok(r.includes('Work &lt;key&gt;') && !r.includes('<key>'), 'the label is escaped');
  assert.match(r, /data-act="up" disabled/, 'the first cannot move up');
  assert.doesNotMatch(r, /data-act="down" disabled/);
  assert.ok(r.includes('data-act="rm"') && r.includes('data-act="edit"'));
  assert.ok(accountRow({ ...kc, present: false }, 1, 2).includes('not found in the Keychain'));
  assert.match(accountRow({ ...kc, present: false }, 1, 2), /data-act="down" disabled/, 'the last cannot move down');

  const ref = { ...kc, label: 'Team', may_propose: true, secret: { at: 'reference', reference: 'op://vault/item/field', reference_kind: 'one_password' }, present: null };
  const t = accountRow(ref, 1, 2);
  assert.ok(t.includes('op://vault/item/field') && t.includes('may be proposed'), t);
});

test('the card: a password field never filled back, the greyed kinds, and what comes next', () => {
  const page = read('assets/index.html');
  const card = page.slice(page.indexOf('id="accounts-card"'), page.indexOf('<span class="mac-card-title">GitHub</span>'));
  assert.match(card, /<input id="account-key"[^>]*type="password"[^>]*autocomplete="off"/);
  assert.ok(card.includes('Choosing an account for a sandbox comes next.'), 'the card says sandboxes do not use accounts yet');
  assert.ok(card.includes('id="account-greyed"'));
  const src = read('assets/js/accounts.js');
  // The key field is only ever emptied, never written from an answer.
  for (const m of src.matchAll(/accountKey\.value = ([^;]+);/g)) assert.equal(m[1], "''", m[0]);
  assert.ok(read('assets/js/singleton.js').indexOf("'/js/accounts.js'") < read('assets/js/singleton.js').indexOf("'/js/github.js'"));
});
