// ── Setup → GitHub: the token the sandbox proxy uses for git and gh ────────
//
// Write-only. `GET /api/github-token` says whether sbx holds a global
// `github` secret; saving posts the token to the daemon, which hands it to
// `sbx secret set github` on stdin. The value is cleared from the field as
// soon as it is sent and never comes back.
const githubOverlay = document.getElementById('github-modal-overlay');
const githubStatus  = document.getElementById('github-status');
const githubToken   = document.getElementById('github-token');
const githubError   = document.getElementById('github-error');
const githubSave    = document.getElementById('github-save');
const githubRemove  = document.getElementById('github-remove');
const githubUseGh   = document.getElementById('github-use-gh');
const githubGhNote  = document.getElementById('github-gh-note');

const secretList  = document.getElementById('secrets-custom-list');
const secretHosts = document.getElementById('secret-hosts');
const secretEnv   = document.getElementById('secret-env');
const secretValue = document.getElementById('secret-value');

function openGithubModal() {
  showNote(githubError, '');
  githubToken.value = '';
  secretValue.value = '';
  accountsForget();
  modalOpen(githubOverlay);
  loadAccounts();
  loadGithub();
  loadCustomSecrets();
  loadPlainHttp();
  githubToken.focus();
}
function closeGithubModal() {
  if ((githubToken.value || secretValue.value || accountsDirty()) && !confirm('Discard the secret you typed?')) return;
  githubToken.value = '';
  secretValue.value = '';
  accountsForget();
  githubOverlay.close();
}

// A pill like the Mac tab's: a dot and a word.
const secPill = (tone, text) => `<span class="mac-pill mac-pill-${tone}"><span class="mac-dot"></span>${escHtml(text)}</span>`;

async function loadGithub() {
  let r;
  try { r = await (await fetch('/api/github-token')).json(); }
  catch (e) { r = { ok: false, error: e.message }; }
  if (!r.ok) {
    githubStatus.innerHTML = secPill('warn', 'unknown');
    showNote(githubError, `Could not read the token's state: ${r.error || 'unknown error'}`);
    githubRemove.classList.add('hidden');
    return;
  }
  githubStatus.innerHTML = r.set ? secPill('ok', 'token set') : secPill('off', 'no token');
  githubToken.placeholder = r.set ? 'Paste a new token to replace it' : 'Paste a token: ghp_… or github_pat_…';
  githubRemove.classList.toggle('hidden', !r.set);
  // sbx runs `gh auth token` itself and refreshes it: nothing pasted, nothing
  // to rotate by hand. Offered only when gh is there to run.
  githubUseGh.classList.toggle('hidden', !r.gh);
  githubUseGh.title = r.gh ? `sbx runs ${r.gh} auth token when it needs the token, and refreshes it` : '';
  githubGhNote.innerHTML = r.gh
    ? 'sbx asks <code>gh</code> for the token and keeps it fresh.'
    : 'Install <code>gh</code> and run <code>gh auth login</code> to skip pasting.';
}

githubSave.addEventListener('click', async () => {
  const token = githubToken.value.trim();
  if (!token) { showNote(githubError, 'Paste a token first.'); return; }
  showNote(githubError, '');
  githubSave.disabled = true;
  const r = await postJsonOrError('/api/github-token', { token });
  githubSave.disabled = false;
  if (!r.ok) { showNote(githubError, r.error || 'Could not store the token.'); return; }
  githubToken.value = '';
  loadGithub();
});
githubUseGh.addEventListener('click', async () => {
  showNote(githubError, '');
  githubUseGh.disabled = true;
  const r = await postJsonOrError('/api/github-token/gh', {});
  githubUseGh.disabled = false;
  if (!r.ok) { showNote(githubError, r.error || 'sbx could not read a token from gh. Is `gh auth login` done?'); return; }
  loadGithub();
});
githubToken.addEventListener('keydown', e => { if (isEnterKey(e)) githubSave.click(); });

githubRemove.addEventListener('click', async () => {
  if (!confirm('Remove the GitHub token? Sandboxes lose git push over HTTPS until you set another.')) return;
  const r = await postJsonOrError('/api/github-token/rm', {});
  if (!r.ok) { showNote(githubError, r.error || 'Could not remove the token.'); return; }
  loadGithub();
});

document.getElementById('github-modal-close').addEventListener('click', closeGithubModal);
document.getElementById('github-modal-close2').addEventListener('click', closeGithubModal);
wireModal(githubOverlay, closeGithubModal);

// ── Agent sign-ins: what sbx holds for each agent's provider ───────────────
//
// `sign_ins` of GET /api/secrets: [{ agent, label, provider, service, state,
// line, command }]. Read only: a row shows the state and, when the daemon
// gives one, the command to sign in, with a Copy button. Nothing here runs
// it, opens a terminal or asks the daemon anything. Every word of the daemon
// is set as text; the mark comes from a closed table, never from the answer.
// An older daemon gives no `sign_ins`: the card stays hidden.
// BEGIN sign-in rules
// The agent or service word to a mark of accounts.js's table. Closed: any
// other word gets the neutral glyph.
const SIGNIN_MARKS = { claude: 'claude', anthropic: 'claude', codex: 'openai', openai: 'openai' };
const SIGNIN_NEUTRAL_MARK = '<svg class="acct-mark" viewBox="0 0 16 16" width="16" height="16" aria-hidden="true"><g fill="none" stroke="currentColor" stroke-width="1.4"><circle cx="8" cy="8" r="5.5"/><circle cx="8" cy="8" r="1.6"/></g></svg>';
// The state word to a pill: its tone and its words. Anything else is not known.
// An absent entry is "Not signed in" only with a command to sign in: without
// one (Claude Code: a /login in the sandbox needs no entry) it is no fault.
const SIGNIN_STATES = { present: ['ok', 'Every sandbox'], absent: ['warn', 'Not signed in'] };
const SIGNIN_NO_ENTRY = ['off', 'No entry'];
const SIGNIN_UNKNOWN = ['off', 'Not known'];

// The mark's SVG for an entry; `svgOf` is accountMarkSvg (null where
// accounts.js is not loaded).
function signInMark(e, svgOf) {
  for (const word of [e.agent, e.service]) {
    if (typeof word !== 'string' || !Object.hasOwn(SIGNIN_MARKS, word)) continue;
    const svg = svgOf ? svgOf(SIGNIN_MARKS[word]) : '';
    if (svg) return svg;
  }
  return SIGNIN_NEUTRAL_MARK;
}

// One row. `copy(btn, text)` puts the command on the clipboard (copyField).
function signInRow(doc, e, svgOf, copy) {
  const text = v => (typeof v === 'string' ? v : '');
  const el = (tag, cls, words) => {
    const n = doc.createElement(tag);
    n.className = cls;
    if (words !== undefined) n.textContent = words;
    return n;
  };
  const row = el('div', 'sec-item signin-item');
  const mark = el('span', 'signin-mark');
  mark.innerHTML = signInMark(e, svgOf);   // from the closed tables above, never the daemon's text
  const line = el('span', 'sec-hosts', text(e.line));
  const command = text(e.command);
  const [tone, words] = !Object.hasOwn(SIGNIN_STATES, text(e.state)) ? SIGNIN_UNKNOWN
    : e.state === 'absent' && !command ? SIGNIN_NO_ENTRY
    : SIGNIN_STATES[e.state];
  const pill = el('span', `mac-pill mac-pill-${tone}`);
  pill.append(el('span', 'mac-dot'), el('span', 'signin-state', words));
  row.append(mark, el('span', 'sec-name', text(e.label) || text(e.agent)), line, pill);
  // The command as code and Copy: where it is run is the daemon's to say, in its line.
  if (command) {
    const cmd = el('div', 'signin-cmd');
    const btn = el('button', 'mac-btn signin-copy', 'Copy');
    btn.type = 'button';
    btn.addEventListener('click', () => copy(btn, command));
    cmd.append(el('code', 'signin-code', command), btn);
    row.append(cmd);
  }
  return row;
}

// The card: a row per entry, hidden when there is none.
function paintSignIns(doc, card, list, entries, svgOf, copy) {
  const rows = (Array.isArray(entries) ? entries : [])
    .filter(e => e && typeof e === 'object')
    .map(e => signInRow(doc, e, svgOf, copy));
  list.replaceChildren(...rows);
  card.classList.toggle('hidden', !rows.length);
}
// END sign-in rules

// ── Other services: sbx's custom secrets, names and scopes only ────────────
//
// A custom secret may name the headers sbx sends it in (`headers` of POST
// /api/secrets/custom; without it sbx keeps its default auth headers, the
// listing's constant `default_headers`). POST /api/secrets/custom/headers
// changes only the headers of a stored global secret. No stored secret says
// which headers it has, so a row never shows any. Beside them, sbx's setting
// for credentials over plain HTTP (GET and POST /api/settings/plaintext-http):
// shown in words, switched only between `none` and `localhost`, and toward
// `localhost` only after a confirmation. Every word of the daemon is set as
// text; no value of a secret is ever drawn or sent by these rules but the one
// typed in the Add form.
// BEGIN custom secret rules
const SECRET_HEADER_MAX = 8;
// As the daemon checks a name: letters, digits, `-`, `_`, a letter first, 64 at most.
const SECRET_HEADER_NAME = /^[A-Za-z][A-Za-z0-9_-]{0,63}$/;

// The Headers field's text (comma or space separated) to { names }, or to
// { error } with the first fault, in the daemon's order and words: more than
// 8, longer than 64, not a token, named twice (case ignored).
function parseSecretHeaders(text) {
  const names = String(text ?? '').split(/[\s,]+/).filter(Boolean);
  if (names.length > SECRET_HEADER_MAX) return { error: `Name ${SECRET_HEADER_MAX} headers at most: ${names.length} given.` };
  const seen = new Set();
  for (const name of names) {
    if (name.length > 64) return { error: 'A header name is 64 characters at most.' };
    if (!SECRET_HEADER_NAME.test(name)) return { error: `${name} is not a header name: letters, digits, - and _, starting with a letter.` };
    const key = name.toLowerCase();
    if (seen.has(key)) return { error: `The header ${name} is named twice.` };
    seen.add(key);
  }
  return { names };
}

// The Add form to { body } for POST /api/secrets/custom, or { error }.
// An empty Headers field sends no `headers` key: sbx keeps its defaults.
function customSecretBody(hostsText, envText, value, headersText) {
  const hosts = String(hostsText ?? '').split(/[\s,]+/).filter(Boolean);
  const env = String(envText ?? '').trim();
  if (!hosts.length || !env || !value) return { error: 'Hosts, variable and value are all needed.' };
  const h = parseSecretHeaders(headersText);
  if (h.error) return { error: h.error };
  const body = { hosts, env, value };
  if (h.names.length) body.headers = h.names;
  return { body };
}

// The Set headers dialog to { body } for POST /api/secrets/custom/headers, or
// { error }. A placeholder and the names, never a value.
function setHeadersBody(placeholder, headersText) {
  if (typeof placeholder !== 'string' || !placeholder) return { error: 'This secret has no placeholder to name it by.' };
  const h = parseSecretHeaders(headersText);
  if (h.error) return { error: h.error };
  if (!h.names.length) return { error: 'Name at least one header.' };
  return { body: { placeholder, headers: h.names } };
}

// The line under the Headers field, with the listing's `default_headers`.
function defaultHeadersLine(defaults) {
  const names = (Array.isArray(defaults) ? defaults : []).filter(n => typeof n === 'string' && n);
  return `Leave empty for sbx's default auth headers${names.length ? `: ${names.join(', ')}` : ''}. `
    + 'A secret sent in any other header must name it here, or sbx refuses the request.';
}

function secEl(doc, tag, cls, words) {
  const n = doc.createElement(tag);
  n.className = cls;
  if (words !== undefined) n.textContent = words;
  return n;
}

// One stored secret: its variable, hosts, placeholder and scope. Never a
// value, never a header (sbx does not say them). A global secret with a
// placeholder gets Set headers and Remove; `on.headers(x, label)` and
// `on.remove(x, label)` take it from there.
function secretRow(doc, x, on) {
  const text = v => (typeof v === 'string' ? v : '');
  const label = text(x.env) ? `$${x.env}` : text(x.name);
  const row = secEl(doc, 'div', 'sec-item');
  const hosts = (Array.isArray(x.hosts) ? x.hosts : []).filter(h => typeof h === 'string');
  row.append(secEl(doc, 'code', 'sec-name', label), secEl(doc, 'span', 'sec-hosts', hosts.join(', ')));
  const placeholder = text(x.placeholder);
  if (placeholder) {
    const ph = secEl(doc, 'code', 'sec-scope', placeholder);
    ph.title = 'The placeholder: what the variable holds inside a sandbox';
    row.append(ph);
  }
  row.append(secEl(doc, 'span', 'sec-scope', x.scope === 'global' ? 'every sandbox' : `only ${text(x.scope)}`));
  if (x.scope === 'global' && placeholder) {
    const set = secEl(doc, 'button', 'mac-btn sec-headers', 'Set headers');
    set.type = 'button';
    set.title = 'Change the headers sbx sends this secret in';
    set.addEventListener('click', () => on.headers(x, label));
    const rm = secEl(doc, 'button', 'mac-btn mac-btn-danger sec-rm', 'Remove');
    rm.type = 'button';
    rm.addEventListener('click', () => on.remove(x, label));
    row.append(set, rm);
  }
  return row;
}

// The list for an answer of GET /api/secrets; returns how many are stored.
function paintCustomSecrets(doc, list, r, on) {
  if (!r || !r.ok) {
    list.replaceChildren(secEl(doc, 'p', 'repo-note', (r && typeof r.error === 'string' && r.error) || 'Could not list the secrets'));
    return null;
  }
  const custom = (Array.isArray(r.secrets) ? r.secrets : []).filter(x => x && typeof x === 'object' && x.kind !== 'service');
  const rows = custom.map(x => secretRow(doc, x, on));
  const unread = Number.isInteger(r.unreadable) && r.unreadable > 0 ? r.unreadable : 0;
  if (unread) {
    const p = secEl(doc, 'p', 'repo-note');
    p.append(secEl(doc, 'span', '', `${unread} ${unread === 1 ? 'entry' : 'entries'} of sbx's list could not be read; run `),
      secEl(doc, 'code', '', 'sbx secret ls'), secEl(doc, 'span', '', ' to see them.'));
    rows.push(p);
  }
  list.replaceChildren(...rows);
  return custom.length;
}

// Credentials over plain HTTP: the value in words. Closed: any other value is
// shown as sbx's raw text.
const PLAIN_HTTP_WORDS = { none: 'HTTPS only', localhost: 'also http://localhost', all: 'every plain-HTTP host, set outside sbxw' };
const PLAIN_HTTP_CONFIRM = 'Let sbx put credentials in plain-HTTP requests to localhost? Anything listening on localhost in a sandbox\'s reach can then receive them. This is an sbx setting for every sandbox.';

// What the block shows for an answer of GET /api/settings/plaintext-http:
// { words, actions: [{ value, label, confirm? }] }. The switch goes only
// between none and localhost; from `all`, or a value the page does not know,
// only back to none. No control when sbx has no such setting or was not read.
function plainHttpView(r) {
  const text = v => (typeof v === 'string' ? v : '');
  if (!r || typeof r !== 'object' || typeof r.supported !== 'boolean') {
    const why = text(r && r.error);
    return { words: why ? `Could not read the setting: ${why}` : 'Could not read the setting.', actions: [] };
  }
  if (!r.supported) return { words: text(r.why) || 'This sbx has no such setting.', actions: [] };
  const toNone = { value: 'none', label: 'Set to none' };
  const known = typeof r.value === 'string' && Object.hasOwn(PLAIN_HTTP_WORDS, r.value);
  if (!known) return { words: text(r.raw) || 'not known', actions: [toNone] };
  if (r.value === 'none') return { words: PLAIN_HTTP_WORDS.none, actions: [{ value: 'localhost', label: 'Allow http://localhost', confirm: PLAIN_HTTP_CONFIRM }] };
  return { words: PLAIN_HTTP_WORDS[r.value], actions: [toNone] };
}

// The only bodies POST /api/settings/plaintext-http ever gets from the page.
function plainHttpBody(value) {
  return value === 'none' || value === 'localhost' ? { value } : null;
}

// One switch: `ask(text)` is the confirmation (only toward localhost, and
// always there, whatever the action says), `post(body)` the request. Gives
// the daemon's answer, or null when nothing was sent.
async function plainHttpSwitch(value, ask, post) {
  const body = plainHttpBody(value);
  if (!body) return null;
  if (body.value === 'localhost' && !ask(PLAIN_HTTP_CONFIRM)) return null;
  return post(body);
}

// The block: the value, its controls, and `note` (the daemon's words after a
// change, or its refusal when `failed`), all as text.
function paintPlainHttp(doc, box, r, note, failed, act) {
  const view = plainHttpView(r);
  const line = secEl(doc, 'div', 'sec-plain-line');
  line.append(secEl(doc, 'span', 'sec-plain-value', view.words));
  for (const a of view.actions) {
    const btn = secEl(doc, 'button', 'mac-btn sec-plain-btn', a.label);
    btn.type = 'button';
    btn.addEventListener('click', () => act(a.value));
    line.append(btn);
  }
  const kids = [line];
  if (typeof note === 'string' && note) kids.push(secEl(doc, 'p', failed ? 'sec-plain-note sec-plain-error' : 'sec-plain-note', note));
  box.replaceChildren(...kids);
}
// END custom secret rules

const secretHeaders = document.getElementById('secret-headers');
const secretHeadersHelp = document.getElementById('secret-headers-help');
const plainHttpBox = document.getElementById('plain-http');
const headersOverlay = document.getElementById('secret-headers-overlay');
const headersInput = document.getElementById('secret-headers-input');
const headersAnswer = document.getElementById('secret-headers-answer');
const headersSave = document.getElementById('secret-headers-save');
let headersFor = '';       // the placeholder of the secret the dialog is open on
let plainHttpLast = null;  // the last answer drawn in the block

async function loadCustomSecrets() {
  let r;
  try { r = await (await fetch('/api/secrets')).json(); }
  catch (e) { r = { ok: false, error: e.message }; }
  paintSignIns(document, document.getElementById('signins-card'), document.getElementById('signins-list'),
    r.ok ? r.sign_ins : null, typeof accountMarkSvg === 'function' ? accountMarkSvg : null, copyField);
  const stored = paintCustomSecrets(document, secretList, r, { headers: openSecretHeaders, remove: removeCustomSecret });
  if (stored === null) return;
  secretHeadersHelp.textContent = defaultHeadersLine(r.default_headers);
  document.getElementById('secrets-count').innerHTML = stored ? secPill('ok', `${stored} stored`) : secPill('off', 'none');
}

document.getElementById('secret-save').addEventListener('click', async () => {
  const made = customSecretBody(secretHosts.value, secretEnv.value, secretValue.value, secretHeaders.value);
  if (made.error) { showNote(githubError, made.error); return; }
  showNote(githubError, '');
  const r = await postJsonOrError('/api/secrets/custom', made.body);
  if (!r.ok) { showNote(githubError, r.error || 'Could not store the secret.'); return; }
  secretValue.value = '';
  secretHosts.value = '';
  secretEnv.value = '';
  secretHeaders.value = '';
  loadCustomSecrets();
});

async function removeCustomSecret(x, label) {
  if (!confirm(`Remove the secret ${label}? Sandboxes then send its placeholder unchanged.`)) return;
  const r = await postJsonOrError('/api/secrets/rm', { placeholder: x.placeholder });
  if (!r.ok) { showNote(githubError, r.error || 'Could not remove it.'); return; }
  loadCustomSecrets();
}

// Set headers: a small dialog over the Secrets one. It sends the placeholder
// and the names; the daemon's answer or refusal stays in it, whole.
function showHeadersAnswer(msg, failed) {
  headersAnswer.textContent = msg;
  headersAnswer.classList.toggle('hidden', !msg);
  headersAnswer.classList.toggle('sec-plain-error', !!failed);
}
function openSecretHeaders(x, label) {
  headersFor = x.placeholder;
  document.getElementById('secret-headers-label').textContent = label;
  headersInput.value = '';
  showHeadersAnswer('');
  modalOpen(headersOverlay);
  headersInput.focus();
}
function closeSecretHeaders() {
  headersFor = '';
  headersInput.value = '';
  headersOverlay.close();
}
headersSave.addEventListener('click', async () => {
  const made = setHeadersBody(headersFor, headersInput.value);
  if (made.error) { showHeadersAnswer(made.error, true); return; }
  showHeadersAnswer('');
  headersSave.disabled = true;
  const r = await postJsonOrError('/api/secrets/custom/headers', made.body);
  headersSave.disabled = false;
  if (!r.ok) { showHeadersAnswer(r.error || 'sbx did not set the headers.', true); return; }
  headersInput.value = '';
  showHeadersAnswer((typeof r.note === 'string' && r.note) || 'Headers set.');
});
headersInput.addEventListener('keydown', e => { if (isEnterKey(e)) headersSave.click(); });
document.getElementById('secret-headers-close').addEventListener('click', closeSecretHeaders);
document.getElementById('secret-headers-cancel').addEventListener('click', closeSecretHeaders);
wireModal(headersOverlay, closeSecretHeaders);

// Credentials over plain HTTP: read when the dialog opens, switched by the
// person only.
async function loadPlainHttp() {
  let r;
  try { r = await (await fetch('/api/settings/plaintext-http')).json(); }
  catch (e) { r = { error: e.message }; }
  plainHttpLast = r;
  paintPlainHttp(document, plainHttpBox, r, '', false, switchPlainHttp);
}
async function switchPlainHttp(value) {
  const r = await plainHttpSwitch(value, text => confirm(text), body => postJsonOrError('/api/settings/plaintext-http', body));
  if (!r) return;
  if (!r.ok) {
    paintPlainHttp(document, plainHttpBox, plainHttpLast, r.error || 'sbx did not change the setting.', true, switchPlainHttp);
    return;
  }
  // What sbx reads back, which may still be the old value for a few seconds:
  // drawn as the daemon says it, never assumed to be the value asked for.
  plainHttpLast = { supported: true, why: '', value: r.value, raw: r.raw };
  paintPlainHttp(document, plainHttpBox, plainHttpLast, r.note, false, switchPlainHttp);
}
