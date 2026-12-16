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
async function loadCustomSecrets() {
  let r;
  try { r = await (await fetch('/api/secrets')).json(); }
  catch (e) { r = { ok: false, error: e.message }; }
  paintSignIns(document, document.getElementById('signins-card'), document.getElementById('signins-list'),
    r.ok ? r.sign_ins : null, typeof accountMarkSvg === 'function' ? accountMarkSvg : null, copyField);
  if (!r.ok) { secretList.innerHTML = `<p class="repo-note">${escHtml(r.error || 'Could not list the secrets')}</p>`; return; }
  const custom = (r.secrets || []).filter(x => x.kind !== 'service');
  const unread = r.unreadable || 0;
  document.getElementById('secrets-count').innerHTML = custom.length ? secPill('ok', `${custom.length} stored`) : secPill('off', 'none');
  secretList.innerHTML = custom.map(x => `<div class="sec-item">
      <code class="sec-name">${escHtml(x.env ? '$' + x.env : (x.name || ''))}</code>
      <span class="sec-hosts">${escHtml((x.hosts || []).join(', '))}</span>
      ${x.placeholder ? `<code class="sec-scope" title="The placeholder: what the variable holds inside a sandbox">${escHtml(x.placeholder)}</code>` : ''}
      <span class="sec-scope">${x.scope === 'global' ? 'every sandbox' : `only ${escHtml(x.scope)}`}</span>
      ${x.scope === 'global' && x.placeholder ? `<button class="mac-btn mac-btn-danger sec-rm" data-placeholder="${escHtml(x.placeholder)}" data-label="${escHtml(x.env ? '$' + x.env : (x.name || ''))}">Remove</button>` : ''}
    </div>`).join('')
    + (unread ? `<p class="repo-note">${unread} ${unread === 1 ? 'entry' : 'entries'} of sbx's list could not be read; run <code>sbx secret ls</code> to see them.</p>` : '');
}

document.getElementById('secret-save').addEventListener('click', async () => {
  const hosts = secretHosts.value.split(/[\s,]+/).filter(Boolean);
  const env = secretEnv.value.trim();
  const value = secretValue.value;
  if (!hosts.length || !env || !value) { showNote(githubError, 'Hosts, variable and value are all needed.'); return; }
  showNote(githubError, '');
  const r = await postJsonOrError('/api/secrets/custom', { hosts, env, value });
  if (!r.ok) { showNote(githubError, r.error || 'Could not store the secret.'); return; }
  secretValue.value = '';
  secretHosts.value = '';
  secretEnv.value = '';
  loadCustomSecrets();
});

secretList.addEventListener('click', async e => {
  const btn = e.target.closest('[data-placeholder]');
  if (!btn) return;
  if (!confirm(`Remove the secret ${btn.dataset.label}? Sandboxes then send its placeholder unchanged.`)) return;
  const r = await postJsonOrError('/api/secrets/rm', { placeholder: btn.dataset.placeholder });
  if (!r.ok) { showNote(githubError, r.error || 'Could not remove it.'); return; }
  loadCustomSecrets();
});
