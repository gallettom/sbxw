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
  vm.runInContext(`${esc}\n${src.slice(a, b)}\nglobalThis.api = { accountLabelOk, accountKeyOk, accountRefOk, accountRow, accountWhere, ACCOUNT_REF_WORDS, accountBaseUrlOk, accountAwsRegionOk, accountVertexRegionOk, accountProjectOk, accountBedrockKeyOk, accountTokenOk, accountHasAccessKeyId, accountFieldError, accountSecretError, ACCOUNT_ACCESS_KEY_WORDS, accountMarkSvg, accountKindOptions, accountParamField, ACCOUNT_MARKS };`, ctx);
  return ctx.api;
}

test('the shared table: references, labels, keys, base URLs, regions, project ids and the other secrets as the daemon takes them', () => {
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

  // Base URLs, regions, project ids and the other secrets.
  const api = load();
  const groups = [
    ['base_urls', api.accountBaseUrlOk], ['aws_regions', api.accountAwsRegionOk], ['vertex_regions', api.accountVertexRegionOk],
    ['projects', api.accountProjectOk], ['bedrock_keys', api.accountBedrockKeyOk], ['gateway_tokens', api.accountTokenOk],
  ];
  for (const [g, ok] of groups) {
    for (const v of cases[g].ok) assert.ok(ok(v), `${g}: ${v}`);
    for (const v of cases[g].refused) assert.ok(!ok(v), `${g}: ${JSON.stringify(v)}`);
  }
  // Never AWS access keys, in the daemon's words; the refusal never quotes them.
  assert.equal(api.ACCOUNT_ACCESS_KEY_WORDS, core.match(/pub const ACCESS_KEY_WORDS: &str = "([^"]+)";/)[1]);
  for (const k of cases.bedrock_keys.access_keys) {
    assert.ok(api.accountHasAccessKeyId(k), k);
    assert.equal(api.accountSecretError('bedrock', k), api.ACCOUNT_ACCESS_KEY_WORDS);
  }
  // Each field's refusal is one fixed sentence, as the core's (never the value).
  assert.equal(api.accountFieldError('gateway', 'base_url', 'https://gateway.example.com'), '');
  assert.match(api.accountFieldError('gateway', 'base_url', 'http://gateway.example.com'), /^A base URL is https:/);
  assert.equal(api.accountFieldError('bedrock', 'region', 'eu-west-1'), '');
  assert.match(api.accountFieldError('bedrock', 'region', 'europe-west1'), /^An AWS region/);
  assert.equal(api.accountFieldError('vertex', 'region', 'europe-west1'), '');
  assert.match(api.accountFieldError('vertex', 'region', 'eu-west-1'), /^A Vertex AI region/);
  assert.match(api.accountFieldError('vertex', 'project', 'Example'), /^A Google Cloud project ID/);
  for (const k of ['sk-proj-not-a-real-key', 'AIzaSy-not-a-real-key']) {
    for (const kind of ['openai_api_key', 'gemini_api_key', 'api_key']) assert.equal(api.accountSecretError(kind, k), '', `${kind}: ${k}`);
  }
  assert.match(api.accountSecretError('gateway', 'short'), /^A gateway token is/);
});

test('a row says where the key is, never what it is, with its mark; the global sign-in has no button; the form draws each kind', () => {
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

  // Every mark, from one place; the kind control names each kind with its provider.
  const { accountMarkSvg, accountKindOptions, accountParamField } = load();
  for (const m of ['claude', 'anthropic', 'aws', 'google-cloud', 'gateway', 'openai', 'google-gemini']) {
    const svg = accountMarkSvg(m);
    assert.match(svg, /^<svg class="acct-mark" viewBox="0 0 (16|24) \1" width="16" height="16" aria-hidden="true">/, m);
    assert.ok(!/<script|href=|<title/i.test(svg), `${m}: no script, link or title`);
  }
  assert.equal(accountMarkSvg('nope'), '');
  // Two copies of a gradient mark never share an id.
  const a = accountMarkSvg('google-gemini'), b = accountMarkSvg('google-gemini');
  const ids = s => [...s.matchAll(/id="([^"]+)"/g)].map(m => m[1]);
  assert.ok(ids(a).length === 3 && ids(a).every(i => !ids(b).includes(i)), `${ids(a)} ${ids(b)}`);
  assert.ok(ids(a).every(i => a.includes(`url(#${i})`)));
  // The bodies live in accounts.js alone, with their source and licence.
  const src = read('assets/js/accounts.js');
  assert.ok(src.includes('@lobehub/icons-static-svg 1.107.0') && src.includes('trademarks of their'), 'the source note');
  // The desktop draws the same bodies (desktop/src/icons.rs), so both UIs show the same marks.
  const icons = read('desktop/src/icons.rs');
  const { ACCOUNT_MARKS } = load();
  for (const [m, body] of Object.entries(ACCOUNT_MARKS)) assert.ok(icons.includes(`"mark-${m}" 24.0 r##"${body}"##`), `${m}: not the desktop's body`);
  assert.equal(Object.keys(ACCOUNT_MARKS).length, 6);

  const kinds = [
    { kind: 'api_key', label: 'API key', full_label: 'Anthropic: API key', provider: 'anthropic', provider_label: 'Anthropic', enabled: true },
    { kind: 'second_claude_ai', label: 'Second claude.ai subscription', full_label: 'Anthropic: Second claude.ai subscription', provider: 'anthropic', provider_label: 'Anthropic', enabled: false, reason: 'Not possible with sbx 0.54' },
    { kind: 'openai_api_key', label: 'API key', full_label: 'OpenAI: API key', provider: 'openai', provider_label: 'OpenAI', enabled: true },
    { kind: 'gemini_api_key', label: 'API key', full_label: 'Google Gemini: API key', provider: 'google', provider_label: 'Google Gemini', enabled: true },
  ];
  const o = accountKindOptions(kinds);
  assert.equal((o.match(/<optgroup/g) || []).length, 3, o);
  for (const l of ['Anthropic: API key', 'OpenAI: API key', 'Google Gemini: API key']) assert.ok(o.includes(`>${l}</option>`), l);
  assert.match(o, /value="second_claude_ai" disabled/);

  const f = accountParamField({ name: 'region', label: 'AWS region', placeholder: 'eu-west-1', note: 'The AWS region <b>' }, 'eu-west-1');
  assert.ok(f.includes('id="account-param-region"') && f.includes('value="eu-west-1"') && f.includes('The AWS region &lt;b&gt;') && f.includes('acct-field-error'), f);

  // Rows: the mark before the label, the parameters, Vertex's sentence.
  const vx = { id: 'a-0123456789ab', label: 'Vertex', kind: 'vertex', kind_label: 'Google Vertex AI', provider_label: 'Anthropic', mark: 'google-cloud', global: false,
    project: 'example-project', region: 'europe-west1', secret: { at: 'gcloud', words: 'No secret stored: the token will come from gcloud on this Mac.' }, present: null };
  const v = accountRow(vx, 0, 1);
  assert.ok(v.indexOf('class="acct-mark"') < v.indexOf('class="sec-name"'), 'the mark before the label');
  assert.ok(v.includes('example-project · europe-west1 · No secret stored: the token will come from gcloud on this Mac.'), v);
  const br = accountRow({ ...vx, kind: 'bedrock', kind_label: 'Amazon Bedrock', mark: 'aws', project: undefined, region: 'eu-west-1', secret: { at: 'keychain' }, present: true }, 0, 1);
  assert.ok(br.includes('eu-west-1 · stored in Keychain') && br.includes('Amazon Bedrock · Anthropic'), br);
});

test('the card: a password field never filled back, the greyed kinds, and what comes next', () => {
  const page = read('assets/index.html');
  const card = page.slice(page.indexOf('id="accounts-card"'), page.indexOf('<span class="mac-card-title">GitHub</span>'));
  assert.match(card, /<input id="account-key"[^>]*type="password"[^>]*autocomplete="off"/);
  assert.ok(card.includes('Choosing an account for a sandbox comes next.'), 'the card says sandboxes do not use accounts yet');
  assert.ok(card.includes('id="account-greyed"'));
  for (const id of ['account-kind-mark', 'account-params', 'account-key-note', 'account-key-error', 'account-no-secret', 'account-at-field']) assert.ok(card.includes(`id="${id}"`), id);
  const src = read('assets/js/accounts.js');
  // The key field is only ever emptied, never written from an answer.
  for (const m of src.matchAll(/accountKey\.value = ([^;]+);/g)) assert.equal(m[1], "''", m[0]);
  assert.ok(read('assets/js/singleton.js').indexOf("'/js/accounts.js'") < read('assets/js/singleton.js').indexOf("'/js/github.js'"));
});
