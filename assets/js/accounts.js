// ── Setup → Secrets → Accounts: the model accounts (T-37) ──────────────────
//
// `GET /api/accounts` lists them in the person's order, the global claude.ai
// sign-in first (sbx's own: no button). An API key typed here goes to the
// daemon once, which hands it to the macOS Keychain on stdin; the field is
// cleared at once and the key never comes back: a row only says "stored in
// Keychain", or shows the reference text. Sandboxes do not use accounts yet.
//
// The shapes below are the daemon's (crates/core/src/accounts.rs), checked
// here first so a typo is said before anything is sent; the table they are
// tested on is tests/js/account-cases.json.

// BEGIN account rules
const ACCOUNT_LABEL_MAX = 40;
const ACCOUNT_LABEL_MARKS = " -_.,'()&+@#/:";
const ACCOUNT_REF_WORDS = 'not a reference sbxw takes: give a 1Password reference (op://vault/item/field, op://vault/item/section/field) or an AWS Secrets Manager ARN (arn:aws:secretsmanager:region:account:secret:name)';

function accountLabelOk(raw) {
  const t = String(raw ?? '').trim();
  const n = [...t].length;
  return n > 0 && n <= ACCOUNT_LABEL_MAX && [...t].every(c => /[\p{L}\p{N}]/u.test(c) || ACCOUNT_LABEL_MARKS.includes(c));
}

function accountKeyOk(raw) {
  const t = String(raw ?? '').trim();
  return t.length >= 8 && t.length <= 512 && /^[A-Za-z0-9][A-Za-z0-9\-_.+/=~]*$/.test(t);
}

function accountRefOk(raw) {
  const t = String(raw ?? '').trim();
  if (t.length > 1024) return false;
  if (t.startsWith('op://')) {
    const segs = t.slice(5).split('/');
    return segs.length >= 3 && segs.length <= 4 && segs.every(s => s.length > 0 && s.length <= 64
      && s !== '.' && s !== '..' && !s.startsWith(' ') && !s.endsWith(' ') && /^[A-Za-z0-9_. -]+$/.test(s));
  }
  return /^arn:(aws|aws-cn|aws-us-gov):secretsmanager:[a-z]{2}(-[a-z]+)+-[0-9]+:[0-9]{12}:secret:[A-Za-z0-9/_+=.@-]{1,512}$/.test(t);
}

// What a row says of where its key is: never a value.
function accountWhere(a) {
  const s = a.secret || {};
  if (s.at === 'sbx') return "sbx's sign-in, used by every sandbox";
  if (s.at === 'reference') return s.reference || 'a reference';
  if (a.present === true) return 'stored in Keychain';
  if (a.present === false) return 'not found in the Keychain';
  return 'in the Keychain (not checked)';
}

// One row of the list, as HTML; `i` is its place among the stored ones and
// `n` how many there are (for the move buttons).
function accountRow(a, i, n) {
  const where = accountWhere(a);
  const missing = a.secret?.at === 'keychain' && a.present === false;
  const kind = `${a.kind_label || a.kind}${a.provider_label ? ` · ${a.provider_label}` : ''}`;
  if (a.global) {
    return `<div class="sec-item" data-account="${escHtml(a.id)}">
      <span class="acct-pos">1</span>
      <span class="sec-name">${escHtml(a.label)}</span>
      <span class="sec-scope">${escHtml(kind)}</span>
      <span class="sec-hosts">${escHtml(where)}</span>
      <span class="sec-scope">always first</span>
    </div>`;
  }
  return `<div class="sec-item" data-account="${escHtml(a.id)}">
      <span class="acct-pos">${i + 2}</span>
      <span class="sec-name">${escHtml(a.label)}</span>
      <span class="sec-scope">${escHtml(kind)}</span>
      <span class="sec-hosts${missing ? ' acct-missing' : ''}" title="${escHtml(where)}">${escHtml(where)}</span>
      <span class="sec-scope">${a.may_propose ? 'may be proposed' : 'not proposed'}</span>
      <button class="mac-btn acct-move" data-act="up" ${i === 0 ? 'disabled' : ''} aria-label="Move ${escHtml(a.label)} up" title="Move up">↑</button>
      <button class="mac-btn acct-move" data-act="down" ${i === n - 1 ? 'disabled' : ''} aria-label="Move ${escHtml(a.label)} down" title="Move down">↓</button>
      <button class="mac-btn" data-act="edit">Edit</button>
      <button class="mac-btn mac-btn-danger" data-act="rm">Remove</button>
    </div>`;
}
// END account rules

const accountList    = document.getElementById('accounts-list');
const accountCount   = document.getElementById('accounts-count');
const accountTitle   = document.getElementById('account-form-title');
const accountLabel   = document.getElementById('account-label');
const accountKind    = document.getElementById('account-kind');
const accountAt      = document.getElementById('account-at');
const accountKeyFld  = document.getElementById('account-key-field');
const accountKeyLbl  = document.getElementById('account-key-label');
const accountKey     = document.getElementById('account-key');
const accountRefFld  = document.getElementById('account-ref-field');
const accountRef     = document.getElementById('account-ref');
const accountPropose = document.getElementById('account-propose');
const accountKcNote  = document.getElementById('account-keychain-note');
const accountGreyed  = document.getElementById('account-greyed');
const accountSave    = document.getElementById('account-save');
const accountCancel  = document.getElementById('account-cancel');
const accountError   = () => document.getElementById('github-error');

let accountsData = null;    // the last answer of GET /api/accounts
let accountEditing = null;  // the account being edited, or null

// A pill like the Mac tab's (github.js has the same for its cards).
const accountPill = (tone, text) => `<span class="mac-pill mac-pill-${tone}"><span class="mac-dot"></span>${escHtml(text)}</span>`;

// A key typed and not sent: the Secrets tab asks before closing.
function accountsDirty() { return !!accountKey.value; }
function accountsForget() { accountKey.value = ''; }

function accountKcAvailable() { return accountsData?.keychain?.available === true; }

// Show the key field or the reference field, as the select says.
function accountShowAt() {
  const ref = accountAt.value === 'reference';
  accountKeyFld.classList.toggle('hidden', ref);
  accountRefFld.classList.toggle('hidden', !ref);
  if (ref) accountKey.value = '';
}

function accountFormReset() {
  accountEditing = null;
  accountTitle.textContent = 'Add an account';
  accountSave.textContent = 'Add';
  accountCancel.classList.add('hidden');
  accountLabel.value = '';
  accountKey.value = '';
  accountRef.value = '';
  accountKind.disabled = false;
  const first = (accountsData?.kinds || []).find(k => k.enabled);
  if (first) accountKind.value = first.kind;
  accountPropose.checked = !!first?.may_propose;
  accountAt.value = accountKcAvailable() ? 'keychain' : 'reference';
  accountKeyLbl.textContent = 'API key';
  accountKey.placeholder = 'Paste the key: it goes to the macOS Keychain';
  accountShowAt();
}

async function loadAccounts() {
  let r;
  try { r = await (await fetch('/api/accounts')).json(); }
  catch (e) { r = { ok: false, error: e.message }; }
  if (!r.ok) {
    accountList.innerHTML = `<p class="repo-note">${escHtml(r.error || 'Could not list the accounts')}</p>`;
    return;
  }
  accountsData = r;
  const all = r.accounts || [];
  const stored = all.filter(a => !a.global);
  accountCount.innerHTML = accountPill(stored.length ? 'ok' : 'off', `${all.length} ${all.length === 1 ? 'account' : 'accounts'}`);
  accountList.innerHTML = all.map(a => accountRow(a, stored.indexOf(a), stored.length)).join('');

  const kinds = r.kinds || [];
  accountKind.innerHTML = kinds.map(k => `<option value="${escHtml(k.kind)}" ${k.enabled ? '' : 'disabled'}
      title="${escHtml(k.reason || '')}">${escHtml(k.label)}${k.enabled ? '' : ' (not yet)'}</option>`).join('');
  accountGreyed.innerHTML = kinds.filter(k => !k.enabled)
    .map(k => `<li><strong>${escHtml(k.label)}</strong>: ${escHtml(k.reason || 'not available')}</li>`).join('');

  // No Keychain here (not a Mac): only a reference.
  const kc = accountKcAvailable();
  accountAt.querySelector('option[value="keychain"]').disabled = !kc;
  showNote(accountKcNote, kc ? '' : (r.keychain?.reason || 'The macOS Keychain is not available on this machine.'));
  if (!accountEditing) accountFormReset();
}

function accountEdit(a) {
  accountEditing = a;
  accountTitle.textContent = `Edit ${a.label}`;
  accountSave.textContent = 'Save';
  accountCancel.classList.remove('hidden');
  accountLabel.value = a.label;
  accountKind.value = a.kind;
  accountKind.disabled = true;
  accountPropose.checked = !!a.may_propose;
  const ref = a.secret?.at === 'reference';
  accountAt.value = ref || !accountKcAvailable() ? 'reference' : 'keychain';
  accountRef.value = ref ? (a.secret.reference || '') : '';
  accountKey.value = '';
  accountKeyLbl.textContent = 'New API key';
  accountKey.placeholder = ref ? 'Paste the key: it goes to the macOS Keychain' : 'Leave empty to keep the stored key';
  accountShowAt();
  accountLabel.focus();
}

// What the form sends, or the sentence that says why not.
function accountBody() {
  const label = accountLabel.value.trim();
  if (!accountLabelOk(label)) return { error: `A label is 1 to ${ACCOUNT_LABEL_MAX} letters, digits, spaces and - _ . , ' ( ) & + @ # / :` };
  const body = { label, may_propose: accountPropose.checked };
  const wasRef = accountEditing?.secret?.at === 'reference';
  if (accountAt.value === 'reference') {
    const reference = accountRef.value.trim();
    if (!accountRefOk(reference)) return { error: ACCOUNT_REF_WORDS };
    if (!accountEditing || !wasRef || reference !== accountEditing.secret.reference) Object.assign(body, { at: 'reference', reference });
  } else {
    const key = accountKey.value.trim();
    const needed = !accountEditing || wasRef;
    if (key || needed) {
      if (!accountKeyOk(key)) return { error: 'An API key is 8 to 512 letters, digits and - _ . + / = ~, starting with a letter or a digit (paste it again).' };
      Object.assign(body, { at: 'keychain', key });
    }
  }
  if (!accountEditing) body.kind = accountKind.value;
  return { body };
}

accountAt.addEventListener('change', accountShowAt);
accountKind.addEventListener('change', () => {
  const k = (accountsData?.kinds || []).find(x => x.kind === accountKind.value);
  if (k && !accountEditing) accountPropose.checked = !!k.may_propose;
});
accountCancel.addEventListener('click', accountFormReset);
accountKey.addEventListener('keydown', e => { if (isEnterKey(e)) accountSave.click(); });

accountSave.addEventListener('click', async () => {
  const { body, error } = accountBody();
  if (error) { showNote(accountError(), error); return; }
  showNote(accountError(), '');
  accountSave.disabled = true;
  const url = accountEditing ? `/api/accounts/${encodeURIComponent(accountEditing.id)}/edit` : '/api/accounts/add';
  const r = await postJsonOrError(url, body);
  accountSave.disabled = false;
  // Cleared whatever the answer: a key is typed again rather than kept.
  accountKey.value = '';
  if (!r.ok) { showNote(accountError(), r.error || 'Could not save the account.'); return; }
  accountEditing = null;
  loadAccounts();
});

accountList.addEventListener('click', async e => {
  const btn = e.target.closest('[data-act]');
  if (!btn) return;
  const id = btn.closest('[data-account]')?.dataset.account;
  const stored = (accountsData?.accounts || []).filter(a => !a.global);
  const i = stored.findIndex(a => a.id === id);
  const a = stored[i];
  if (!a) return;
  showNote(accountError(), '');
  const path = `/api/accounts/${encodeURIComponent(a.id)}`;
  let r;
  if (btn.dataset.act === 'edit') { accountEdit(a); return; }
  if (btn.dataset.act === 'up' || btn.dataset.act === 'down') {
    r = await postJsonOrError(`${path}/edit`, { position: btn.dataset.act === 'up' ? i - 1 : i + 1 });
  } else if (btn.dataset.act === 'rm') {
    const what = a.secret?.at === 'keychain'
      ? 'Its key is deleted from the macOS Keychain.'
      : 'sbxw forgets the reference; the secret itself stays where it is.';
    if (!confirm(`Remove the account ${a.label}? ${what}`)) return;
    r = await postJsonOrError(`${path}/rm`, {});
    if (r.ok && accountEditing?.id === a.id) accountFormReset();
  }
  if (r && !r.ok) { showNote(accountError(), r.error || 'Could not change the account.'); return; }
  loadAccounts();
});
