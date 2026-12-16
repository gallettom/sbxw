// ── Create sandbox wizard ─────────────────────────────────────────────────
const overlay   = document.getElementById('modal-overlay');
const inpName   = document.getElementById('inp-name');
const fsList    = document.getElementById('fs-list');
const fsPath    = document.getElementById('fs-path');
const btnCreate = document.getElementById('modal-create');
const errEl     = document.getElementById('create-error');
const nameErrEl = document.getElementById('name-error');

const fsFavsEl  = document.getElementById('fs-favs');

let selectedPath = '';

// ── Which host ────────────────────────────────────────────────────────────
// With remote hosts registered (EXPERIMENTAL) the dialog starts by asking
// where the sandbox runs, defaulting to the host picked last time in this
// browser. On a remote host the folder browser lists that host's folders
// (`/api/fs?host=`), and a git URL can be cloned there instead; what is only
// this machine's (starred folders, the native picker, kit folders) is hidden.
const hostField = document.getElementById('host-field');
const inpHost   = document.getElementById('inp-host');
const gitRow    = document.getElementById('git-url-row');
const inpGitUrl = document.getElementById('inp-git-url');
const CREATE_HOST_KEY = 'sbxw.create-host';

const createHost = () => (hostField.classList.contains('hidden') ? 'local' : inpHost.value || 'local');
const createRemote = () => createHost() !== 'local';
// The ref the sandbox will have: `host~name` off this machine.
const createRef = name => (createRemote() ? `${createHost()}~${name}` : name);

function fillHostField() {
  hostField.classList.toggle('hidden', !remoteHosts.length);
  if (!remoteHosts.length) return;
  let last = 'local';
  try { last = localStorage.getItem(CREATE_HOST_KEY) || 'local'; } catch (_) {}
  inpHost.innerHTML = [`<option value="local">local (this machine)</option>`]
    .concat(remoteHosts.map(h => {
      const state = h.link === 'up' ? '' : h.link === 'down' ? ', down' : ', not connected yet';
      return `<option value="${escHtml(h.name)}">${escHtml(h.name)} (${escHtml(h.address)}${state})</option>`;
    })).join('');
  inpHost.value = remoteHosts.some(h => h.name === last) ? last : 'local';
}

// Everything that depends on the host, set again when it changes.
function applyCreateHost() {
  const remote = createRemote();
  btnBrowseNative.hidden = remote;
  document.getElementById('fs-legend-star').hidden = remote;
  gitRow.classList.toggle('hidden', !remote);
  inpGitUrl.value = '';
  if (remote) document.getElementById('km-option').classList.add('hidden');
  else showKitMounts();
  repos = [];
  resetCarve();
  renderRepos();
  renderFavourites();
  browseTo(null);
}

inpHost.addEventListener('change', () => {
  try { localStorage.setItem(CREATE_HOST_KEY, inpHost.value); } catch (_) {}
  applyCreateHost();
});

// ── Favourite folders ─────────────────────────────────────────────────────
//
// Developers keep their projects under one or two roots, so the picker opening
// at $HOME every time costs the same three clicks to reach a folder they will
// pick again tomorrow. Starring a root turns that into one click and leaves the
// browser doing the part that genuinely differs: choosing the subfolder.
//
// The list lives on the host (`~/.sbxw/state/favourites.json`), not in this
// browser: it names directories on *that machine*, so it has to survive a
// different browser or a cleared profile. Every mutation answers with the whole
// list, so this never has to predict what the server made of it.
let favourites = [];

function isFavourite(path) {
  return favourites.some(f => f.path === path);
}

function renderFavourites() {
  // Starred folders are this machine's.
  fsFavsEl.hidden = favourites.length === 0 || createRemote();
  fsFavsEl.innerHTML = favourites.map(f => `
    <button type="button" class="fs-fav${f.missing ? ' missing' : ''}"
            data-fav-path="${escHtml(f.path)}"
            title="${escHtml(f.missing ? f.path + ' (not found right now)' : f.path)}">
      <span class="fs-fav-star">★</span>${escHtml(f.name)}
    </button>`).join('');
}

async function loadFavourites() {
  try {
    const res = await fetch('/api/fs/favourites');
    favourites = (await res.json()).favourites || [];
  } catch (_) {
    favourites = [];
  }
  renderFavourites();
  renderFsList();
}

/**
 * Star or unstar `path`, from the row it belongs to.
 *
 * Starring is on the *rows* rather than on the path bar because you star a root
 * you are about to browse *into*: `~/dev`, not the project inside it. On the
 * path bar that meant entering a folder just to pin it, then going back out;
 * from the row it is one click on something already on screen.
 */
async function toggleFavourite(path) {
  const on = isFavourite(path);
  try {
    const data = await postJson('/api/fs/favourites', { path, favourite: !on });
    if (!data.ok) { showToast(data.error || 'Could not update favourites', 'error'); return; }
    favourites = data.favourites || [];
    renderFavourites();
    renderFsList();
  } catch (_) {
    showToast('Could not update favourites', 'error');
  }
}

// A chip jumps the browser into that folder; the subfolder list below is the
// point, so this browses *into* it rather than selecting it outright.
fsFavsEl.addEventListener('click', ev => {
  const path = ev.target.closest('[data-fav-path]')?.dataset.favPath;
  if (path) browseTo(path);
});

// ── Repos ─────────────────────────────────────────────────────────────────
//
// A workspace is often one repo of several (`~/dev/shop/{backend,frontend}`),
// and the agent needs the others beside it: to read a contract, or to change
// both sides at once. The first repo is the workspace: always read-write,
// threads put their worktrees in it; each other one is mounted beside it at
// the same path, read-only unless switched. Nothing added means the folder
// browsed to, alone, as before.
const repoRowsEl = document.getElementById('repo-rows');
const repoHintEl = document.getElementById('repo-hint');
const btnAddRepo = document.getElementById('btn-add-repo');
let repos = [];

function hasRepo(path) {
  return repos.some(r => r.path === path);
}

function toggleRepo(path) {
  if (hasRepo(path)) repos = repos.filter(r => r.path !== path);
  else repos.push({ path, readonly: true });
  renderRepos();
  renderFsList();
}

// sbx shares a directory once: a repo inside another is reached through the
// outer mount, with its mode, so an RO one inside the workspace is writable.
// The server refuses the pair; this says so before anyone presses Create.
function nestedRepos() {
  const inside = (a, b) => a.startsWith(b.endsWith('/') ? b : b + '/');
  for (const a of repos) for (const b of repos) {
    if (a !== b && inside(a.path, b.path)) return [a.path, b.path];
  }
  return null;
}

// The folder on screen is the sandbox's folder until extra ones are added;
// after that the first of those is, and this one is only where you are.
function paintPath() {
  if (!selectedPath) { fsPath.textContent = '—'; return; }
  const tag = repos.length ? 'Browsing' : 'Selected';
  fsPath.innerHTML = `<span class="fs-path-tag${repos.length ? ' browsing' : ''}">${tag}</span><bdi>${escHtml(selectedPath)}</bdi>`;
}

function renderRepos() {
  const nested = nestedRepos();
  repoHintEl.classList.toggle('error', !!nested);
  repoHintEl.textContent = nested
    ? `${nested[0]} is inside ${nested[1]}. Pick folders side by side, not one inside another.`
    : repos.length
    ? 'The agent works in the first one. The others sit beside it, at the same path.'
    : 'Other repos the agent can read, or change, next to the project folder.';
  repoRowsEl.innerHTML = repos.map((r, i) => {
    const mode = i === 0
      ? `<span class="repo-badge">workspace</span>
         <span class="repo-mode" title="The workspace is always read-write: threads write their worktrees into it">
           <button type="button" data-mode="rw" class="on" disabled>RW</button></span>`
      : `<button type="button" class="repo-main" data-main="${i}" title="Make this the workspace">⤒ workspace</button>
         <span class="repo-mode">
           <button type="button" data-mode="rw" data-i="${i}" class="${r.readonly ? '' : 'on'}" title="The agent may change it">RW</button><button
                   type="button" data-mode="ro" data-i="${i}" class="${r.readonly ? 'on' : ''}" title="The agent can only read it">RO</button></span>`;
    return `<div class="repo-row">
       <span class="repo-path" title="${escHtml(r.path)}"><bdi>${escHtml(r.path)}</bdi></span>
       ${mode}
       <button class="btn-rm-port" type="button" data-rm="${i}" title="Remove">✕</button>
     </div>`;
  }).join('');
  btnAddRepo.disabled = !selectedPath || hasRepo(selectedPath);
  paintPath();
  renderCarve();
  validateForm();
}

repoRowsEl.addEventListener('click', ev => {
  const b = ev.target.closest('button');
  if (!b || b.disabled) return;
  if (b.dataset.rm !== undefined) {
    repos.splice(Number(b.dataset.rm), 1);
  } else if (b.dataset.main !== undefined) {
    const [r] = repos.splice(Number(b.dataset.main), 1);
    repos.unshift(r);
  } else if (b.dataset.i !== undefined) {
    repos[Number(b.dataset.i)].readonly = b.dataset.mode === 'ro';
  } else {
    return;
  }
  renderRepos();
  renderFsList();
});

btnAddRepo.addEventListener('click', () => {
  if (selectedPath && !hasRepo(selectedPath)) toggleRepo(selectedPath);
});

// ── Restricted sub-folders (carves) ───────────────────────────────────────
//
// A folder inside a read-write folder that the agent cannot read ('none') or
// only read ('ro'). Strict: the folder never enters the sandbox (the server
// mounts the parent's sub-folders one by one). Soft: the parent is shared whole
// and the folder is covered. /api/carve/preview says what that would mean.
const carveAddsEl    = document.getElementById('carve-adds');
const carveRowsEl    = document.getElementById('carve-rows');
const carvePreviewEl = document.getElementById('carve-preview');
const carvePickEl    = document.getElementById('carve-pick');
const carvePickHead  = document.getElementById('carve-pick-head');
const carvePickErr   = document.getElementById('carve-pick-err');
const carveTyped     = document.getElementById('carve-typed');
let carves = [];          // { path, access: 'none'|'ro', enforce: 'strict'|'soft' }
let carveInfo = null;     // last preview answer, or { unavailable: true }
let carvePick = null;     // { root, cur, prev } while the browser picks a sub-folder
let carveSig = '';        // what the shown preview was asked for
let carveTimer = null;
let carveSeq = 0;
let carveOpen = false;    // the preview's details are expanded

const carveInside = (a, b) => a.startsWith(b.endsWith('/') ? b : b + '/');
const carveBase = p => p.replace(/\/+$/, '').split('/').pop() || p;

// The folders a restriction can live in: the workspace and the read-write extras.
function carveParents() {
  if (repos.length) return repos.filter((r, i) => i === 0 || !r.readonly).map(r => r.path);
  return selectedPath ? [selectedPath] : [];
}
function carveParentOf(c) {
  return carveParents().filter(p => carveInside(c.path, p)).sort((a, b) => b.length - a.length)[0] || '';
}
function carveBlocked() {
  return carves.length > 0 && !!carveInfo && carveInfo.ok === false;
}

function carveBody() {
  const main = repos.length ? repos[0].path : selectedPath;
  const body = {
    path: main,
    mounts: repos.slice(1).map(r => ({ path: r.path, readonly: r.readonly })),
    carve: carves.map(c => ({ path: c.path, access: c.access, enforce: c.enforce })),
  };
  if (createRemote()) body.host = createHost();
  return body;
}

function resetCarve() {
  carves = []; carveInfo = null; carvePick = null; carveSig = ''; carveOpen = false;
  clearTimeout(carveTimer); carveSeq++;
  carvePickEl.classList.add('hidden');
  fsList.classList.remove('carve-picking');
}

async function refreshCarvePreview() {
  const seq = ++carveSeq;
  let info;
  try {
    const res = await fetch('/api/carve/preview', {
      method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(carveBody()),
    });
    if (res.status === 404) info = { unavailable: true };
    else info = await res.json();
  } catch (_) {
    info = { unavailable: true };
  }
  if (seq !== carveSeq) return;
  carveInfo = info;
  renderCarve(true);
  validateForm();
}

function carveFilesFor(c) {
  if (!carveInfo || !Array.isArray(carveInfo.unshared) || c.enforce !== 'strict') return [];
  return carveInfo.unshared.filter(f => {
    const dir = f.slice(0, f.lastIndexOf('/'));
    return c.path === dir || carveInside(c.path, dir);
  });
}

const CARVE_NOTE = {
  strict: 'Strict: the folder never enters the sandbox. The parent is shared folder by folder, so files lying directly in it are not visible.',
  soft: 'Soft: the parent is shared whole and the folder is covered. An agent using root can remove the cover, so this guards against mistakes only.',
};

function renderCarve(fromPreview) {
  // Drop restrictions whose folder is no longer one of the sandbox's folders.
  carves = carves.filter(c => carveParentOf(c));
  const parents = carveParents();
  carveAddsEl.innerHTML = parents.map(p =>
    `<button type="button" class="btn-add-port" data-pick="${escHtml(p)}" title="${escHtml(p)}"${carvePick ? ' disabled' : ''}>＋ Restrict a sub-folder${parents.length > 1 ? ' of ' + escHtml(carveBase(p)) : ''}</button>`
  ).join('');

  const bad = carveBlocked();
  carveRowsEl.innerHTML = carves.map((c, i) => {
    const par = carveParentOf(c);
    const rel = c.path.slice(par.length).replace(/^\/+/, '');
    const files = carveFilesFor(c);
    const sw = (k, v, label, title) =>
      `<button type="button" data-k="${k}" data-v="${v}" data-i="${i}" class="${c[k] === v ? 'on' : ''}" title="${escHtml(title)}">${label}</button>`;
    const warn = files.length
      ? `<div class="carve-warn">⚠ ${files.length} file${files.length === 1 ? '' : 's'} next to it will not be visible in the sandbox.
           <button type="button" class="repo-main" data-soft="${i}">Switch to soft</button></div>`
      : '';
    const err = bad ? `<div class="carve-err">${escHtml(carveInfo.error || 'This cannot be mounted.')}</div>` : '';
    return `<div class="carve-row${bad ? ' bad' : ''}">
      <div class="carve-line">
        <span class="carve-rel" title="${escHtml(c.path)}">${parents.length > 1 ? `<span class="carve-parent">in ${escHtml(carveBase(par))}</span>` : ''}<bdi>${escHtml(rel)}</bdi></span>
        <span class="repo-mode carve-mode">${sw('access', 'none', 'No access', 'The agent cannot see it')}${sw('access', 'ro', 'Read-only', 'The agent can read it, not change it')}</span>
        <span class="repo-mode carve-mode">${sw('enforce', 'strict', 'Strict', CARVE_NOTE.strict)}${sw('enforce', 'soft', 'Soft', CARVE_NOTE.soft)}</span>
        <button class="btn-rm-port" type="button" data-rm="${i}" title="Remove">✕</button>
      </div>
      <div class="carve-note">${escHtml(CARVE_NOTE[c.enforce])}</div>
      ${warn}${err}
    </div>`;
  }).join('');

  // Live preview, asked again (debounced) when what it depends on changed.
  if (!carves.length) {
    carveInfo = null; carveSig = ''; clearTimeout(carveTimer); carveSeq++;
    carvePreviewEl.classList.add('hidden');
    carvePreviewEl.innerHTML = '';
    return;
  }
  carvePreviewEl.classList.remove('hidden');
  carvePreviewEl.classList.toggle('bad', bad);
  carvePreviewEl.innerHTML = carvePreviewHtml();
  if (!fromPreview) {
    const sig = JSON.stringify(carveBody());
    if (sig !== carveSig) {
      carveSig = sig;
      carveInfo = null;
      clearTimeout(carveTimer);
      carveTimer = setTimeout(refreshCarvePreview, 400);
      carvePreviewEl.innerHTML = carvePreviewHtml();
    }
  }
}

function carvePreviewHtml() {
  const i = carveInfo;
  if (!i) return 'Checking…';
  if (i.unavailable) return 'Preview not available.';
  if (i.ok === false) return `Preview: ${escHtml(i.error || 'error')}`;
  const n = (k, one, many) => `${k} ${k === 1 ? one : many}`;
  // Real folders only: not the masks, and not the empty stub that comes first
  // when the main folder itself is not shared.
  const real = (i.mounts || []).filter((m, k) => !m.mask && !(i.stub && k === 0));
  const parts = [n(real.length, 'folder mounted', 'folders mounted')];
  const none = carves.filter(c => c.access === 'none').length;
  const ro = carves.length - none;
  if (none) parts.push(`${none} excluded`);
  if (ro) parts.push(`${ro} read-only`);
  const files = i.unshared || [];
  const warns = i.warnings || [];
  if (files.length) parts.push(n(files.length, 'file not visible in the sandbox', 'files not visible in the sandbox'));
  const stub = i.stub ? '<div class="carve-note">The main folder itself is not shared: nothing can be created directly in it.</div>' : '';
  const summary = escHtml(parts.join(', '));
  if (!files.length && !warns.length) return summary + stub;
  const shown = files.slice(0, 200);
  return `<details${carveOpen ? ' open' : ''}><summary>${summary}</summary>
    ${warns.length ? `<ul>${warns.map(w => `<li>⚠ ${escHtml(w)}</li>`).join('')}</ul>` : ''}
    ${files.length ? `<ul>${shown.map(f => `<li>${escHtml(f)}</li>`).join('')}${files.length > shown.length ? `<li>and ${files.length - shown.length} more</li>` : ''}</ul>` : ''}
  </details>${stub}`;
}

carvePreviewEl.addEventListener('toggle', ev => {
  if (ev.target.tagName === 'DETAILS') carveOpen = ev.target.open;
}, true);

function addCarve(path) {
  path = path.replace(/\/+$/, '');
  if (!carves.some(c => c.path === path)) carves.push({ path, access: 'none', enforce: 'strict' });
  endCarvePick();
  renderCarve();
  validateForm();
}

function startCarvePick(root) {
  carvePick = { root, cur: root, prev: selectedPath };
  carveTyped.value = '';
  carvePickErr.classList.add('hidden');
  carvePickEl.classList.remove('hidden');
  fsList.classList.add('carve-picking');
  paintCarvePick();
  renderCarve(true);
  browseTo(root);
}

function paintCarvePick() {
  carvePickHead.innerHTML = `Choose a sub-folder of <bdi>${escHtml(carvePick.root)}</bdi> in the list above (you cannot leave it).<br>Now in: <bdi>${escHtml(carvePick.cur)}</bdi>`;
  document.getElementById('carve-pick-use').disabled = carvePick.cur === carvePick.root;
}

// Leaves the picking mode and puts the browser back where the person was.
function endCarvePick() {
  if (!carvePick) return;
  const prev = carvePick.prev;
  carvePick = null;
  carvePickEl.classList.add('hidden');
  fsList.classList.remove('carve-picking');
  renderCarve(true);
  browseTo(prev || null);
}

function carveError(msg) {
  carvePickErr.textContent = msg;
  carvePickErr.classList.toggle('hidden', !msg);
}

carveAddsEl.addEventListener('click', ev => {
  const b = ev.target.closest('button[data-pick]');
  if (b && !b.disabled) startCarvePick(b.dataset.pick);
});
document.getElementById('carve-pick-cancel').addEventListener('click', () => endCarvePick());
document.getElementById('carve-pick-use').addEventListener('click', () => {
  if (carvePick && carvePick.cur !== carvePick.root) addCarve(carvePick.cur);
});
function addTypedCarve() {
  if (!carvePick) return;
  const p = carveTyped.value.trim().replace(/\/+$/, '');
  if (!p.startsWith('/') || p.split('/').includes('..')) return carveError('Type an absolute path, without “..”.');
  if (!carveInside(p, carvePick.root)) return carveError(`The path must be inside ${carvePick.root}.`);
  carveError('');
  addCarve(p);
}
document.getElementById('carve-typed-add').addEventListener('click', addTypedCarve);
carveTyped.addEventListener('keydown', ev => {
  if (isEnterKey(ev)) { ev.preventDefault(); ev.stopPropagation(); addTypedCarve(); }
});

carveRowsEl.addEventListener('click', ev => {
  const b = ev.target.closest('button');
  if (!b) return;
  if (b.dataset.rm !== undefined) carves.splice(Number(b.dataset.rm), 1);
  else if (b.dataset.soft !== undefined) carves[Number(b.dataset.soft)].enforce = 'soft';
  else if (b.dataset.k) carves[Number(b.dataset.i)][b.dataset.k] = b.dataset.v;
  else return;
  renderCarve();
  validateForm();
});

const portRowsEl = document.getElementById('port-rows');
let portRowId = 0;

function addPortRow(sandboxPort = '', hostPort = '', alias = '') {
  const id = portRowId++;
  const row = document.createElement('div');
  row.className = 'port-row';
  row.dataset.id = id;
  row.innerHTML =
    `<input class="port-input" type="number" min="1" max="65535" placeholder="3000" value="${escHtml(sandboxPort)}" data-field="sbx">` +
    `<span class="port-arrow">→</span>` +
    `<input class="port-input" type="number" min="1" max="65535" placeholder="same" value="${escHtml(hostPort)}" data-field="host">` +
    `<input class="port-input" type="text" placeholder="app.local" value="${escHtml(alias)}" data-field="alias">` +
    `<button class="btn-rm-port" type="button" title="Remove">✕</button>`;
  row.querySelector('.btn-rm-port').addEventListener('click', () => row.remove());
  const sbxInput  = row.querySelector('[data-field="sbx"]');
  const hostInput = row.querySelector('[data-field="host"]');
  sbxInput.addEventListener('input', () => {
    if (!hostInput.value) hostInput.placeholder = sbxInput.value || 'same';
  });
  portRowsEl.appendChild(row);
}

function collectPorts() {
  return Array.from(portRowsEl.querySelectorAll('.port-row')).map(row => {
    const sbx   = parseInt(row.querySelector('[data-field="sbx"]').value, 10);
    const host  = parseInt(row.querySelector('[data-field="host"]').value, 10);
    const alias = row.querySelector('[data-field="alias"]').value.trim();
    if (!sbx) return null;
    const entry = { sandbox_port: sbx };
    if (host) entry.host_port = host;
    if (alias) entry.alias = alias;
    return entry;
  }).filter(Boolean);
}

document.getElementById('btn-add-port').addEventListener('click', () => addPortRow());

const btnBrowseNative = document.getElementById('btn-browse-native');
btnBrowseNative.addEventListener('click', async () => {
  btnBrowseNative.disabled = true;
  const prevLabel = btnBrowseNative.textContent;
  btnBrowseNative.textContent = 'Waiting…';
  try {
    const res = await fetch('/api/fs/pick', { method: 'POST' });
    const data = await res.json();
    if (data.ok) {
      await browseTo(data.path);
    } else if (data.error) {
      errEl.textContent = data.error;
      errEl.classList.remove('hidden');
    }
    // Cancelling the native dialog (data.cancelled) is a silent no-op.
  } catch (e) {
    showNote(errEl, 'Failed to open native folder picker');
  } finally {
    btnBrowseNative.disabled = false;
    btnBrowseNative.textContent = prevLabel;
  }
});

function openModal() {
  modalOpen(overlay);
  inpName.value = '';
  inpName.classList.remove('error');
  nameErrEl.textContent = '';
  nameErrEl.classList.add('hidden');
  errEl.textContent = '';
  errEl.classList.add('hidden');
  btnCreate.disabled = true;
  selectedPath = '';
  fsPath.textContent = '—';
  portRowsEl.innerHTML = '';
  repos = [];
  resetCarve();
  renderRepos();
  // Re-read every time the modal opens: another tab (or a hand-edited state
  // file) may have changed the list since this one was last used.
  loadFavourites();
  showTemplateForce();
  document.getElementById('rc-box').checked = false;
  document.getElementById('chrome-box').checked = false;
  fillHostField();
  applyCreateHost();
  inpName.focus();
}

// ── Which agent ───────────────────────────────────────────────────────────
// The daemon says which agents a sandbox can run, and what each one does not
// have: `agents: [{ id, label, unsupported: [{ feature, reason }] }]`, the
// default first. Fewer than two (an older daemon sends none): no control, and
// the dialog and its request are what they were before the control existed.
// Labels are the daemon's words: text, never HTML. Its reasons are not shown:
// an option the chosen agent does not have is not in the dialog at all.
// BEGIN create-agent rules: no page; tests/js/create-agent.test.mjs runs them.
// What the daemon's answer holds, kept only where it has the shape above.
function agentList(data) {
  const out = [];
  for (const a of data && Array.isArray(data.agents) ? data.agents : []) {
    if (!a || typeof a.id !== 'string' || !a.id || out.some(o => o.id === a.id)) continue;
    const unsupported = (Array.isArray(a.unsupported) ? a.unsupported : [])
      .filter(u => u && typeof u.feature === 'string')
      .map(u => ({ feature: u.feature, reason: typeof u.reason === 'string' ? u.reason : '' }));
    out.push({ id: a.id, label: typeof a.label === 'string' && a.label ? a.label : a.id, unsupported });
  }
  return out;
}

// The choice is offered only when there is one to make.
const agentOffered = list => list.length > 1;

// The `agent` of the create request: the control's value whenever the control
// is shown, the default too. Without the field the daemon takes the `agent`
// of the workspace's sbxw.toml, so a dialog showing Claude Code could create
// another agent's sandbox. Not shown (an older daemon): nothing is sent, and
// the request is what it always was.
function agentField(list, picked) {
  return agentOffered(list) && list.some(a => a.id === picked) ? picked : undefined;
}

// The dialog's options an agent may not have: feature word, then the ids of
// the option and its box. `api_key`, `threads` and `lead` have no control in
// this dialog.
const AGENT_FEATURE_OPTS = {
  remote_control: ['rc-option', 'rc-box'],
  chrome: ['chrome-option', 'chrome-box'],
  template: ['tpl-force', 'tpl-force-box'],
};

// Take out of the dialog each option the picked agent does not have, unticked
// so nothing is sent for it; put back the others. A box the person ticked is
// not ticked again. The agent's rule has a class of its own, `agent-off`, and
// never touches `hidden`: an option with a rule of its own (the template box,
// `hidden` unless `template = "auto"` offers it, see showTemplateForce) is on
// screen only when both allow it, whichever was decided first.
function applyAgentChoice(doc, list, picked) {
  const agent = list.find(a => a.id === picked);
  const off = new Set((agent ? agent.unsupported : []).map(u => u.feature));
  for (const [feature, [optId, boxId]] of Object.entries(AGENT_FEATURE_OPTS)) {
    const is = off.has(feature);
    if (is) doc.getElementById(boxId).checked = false;
    doc.getElementById(optId).classList.toggle('agent-off', is);
  }
}

// The control itself: one option per agent, the first selected.
function fillAgentField(doc, list) {
  const sel = doc.getElementById('inp-agent');
  const shown = agentOffered(list);
  doc.getElementById('agent-option').classList.toggle('hidden', !shown);
  sel.replaceChildren(...(shown ? list : []).map(a => {
    const o = doc.createElement('option');
    o.value = a.id;
    o.textContent = a.label;
    return o;
  }));
  if (shown) sel.value = list[0].id;
  applyAgentChoice(doc, list, shown ? list[0].id : '');
}
// END create-agent rules

// The last list read: the top-level `agents` of `GET /api/template/status`,
// the answer the dialog already asks for when it opens (showTemplateForce).
// panes.js names a main pane's tab from it (mainTabWord).
let createAgents = [];
const inpAgent = document.getElementById('inp-agent');
const pickedAgent = () => (agentOffered(createAgents) ? inpAgent.value : '');

// `status` is that answer, or null when it could not be read.
function showAgents(status) {
  createAgents = agentList(status);
  fillAgentField(document, createAgents);
  if (typeof paintMainTabs === 'function') paintMainTabs();
}
inpAgent.addEventListener('change', () => applyAgentChoice(document, createAgents, inpAgent.value));
// Once at load too: a pane's tab needs an agent's label before the dialog opens.
fetch('/api/template/status').then(r => r.json()).then(showAgents, () => {});

// The "rebuild" box, offered with `template = "auto"`: save the sandbox being
// created as the template, and wait for it. Left alone, an up-to-date
// template is used, and a missing or out-of-date one is rebuilt by the daemon
// in the background.
const tplForce = document.getElementById('tpl-force');
const tplForceBox = document.getElementById('tpl-force-box');

async function showTemplateForce() {
  tplForceBox.checked = false;
  tplForce.classList.add('hidden');
  let status;
  fillAgentField(document, []); // today's dialog until the daemon answers
  try { status = await (await fetch('/api/template/status')).json(); } catch (_) { showAgents(null); return; }
  showAgents(status);
  const t = status && status.auto && status.template;
  if (!t) return;
  const note = document.getElementById('tpl-force-note');
  if (t.state === 'fresh') {
    note.textContent = 'Save this sandbox as the new starting point. Takes several extra minutes.';
    note.title = `Replaces ${t.record.tag}. The sandbox opens once its kits have installed and it is saved.`;
  } else {
    note.textContent = 'Wait for this sandbox to be saved as the starting point. Left unticked, it opens now and the template is built in the background.';
    note.title = t.record
      ? `${t.record.tag} is out of date (${(t.changed || []).join(', ')}).`
      : 'No template has been saved for these kits yet.';
  }
  tplForce.classList.remove('hidden');
}

// The host mounts the configured kits declare, one row each: a folder typed or
// picked here is passed as `--mount HOST:TARGET`; one left empty keeps what
// `kit_mounts` says, or sbx's own folder for the kit.
const kmRows = document.getElementById('km-rows');

async function showKitMounts() {
  const opt = document.getElementById('km-option');
  opt.classList.add('hidden');
  kmRows.innerHTML = '';
  let data;
  try { data = await (await fetch('/api/kit-mounts')).json(); } catch (_) { return; }
  const mounts = (data && data.mounts) || [];
  if (!mounts.length) return;
  kmRows.innerHTML = mounts.map(m => `<div class="km-row">
      <code class="km-target" title="Declared by ${escHtml(m.kit)}">${escHtml(m.target)}</code>
      <input class="port-input km-host" data-target="${escHtml(m.target)}" value="${escHtml(m.host || '')}"
             placeholder="sbx's own folder" spellcheck="false">
      <button class="btn-add-port km-pick" type="button">Choose…</button>
    </div>`).join('');
  opt.classList.remove('hidden');
}

kmRows.addEventListener('click', async e => {
  const btn = e.target.closest('.km-pick');
  if (!btn) return;
  btn.disabled = true;
  try {
    const data = await (await fetch('/api/fs/pick', { method: 'POST' })).json();
    if (data.ok) btn.parentElement.querySelector('.km-host').value = data.path;
    else if (data.error) showNote(errEl, data.error);
  } catch (_) {
    showNote(errEl, 'Failed to open native folder picker');
  } finally {
    btn.disabled = false;
  }
});

function collectKitMounts() {
  const out = {};
  for (const inp of kmRows.querySelectorAll('.km-host')) {
    if (inp.value.trim()) out[inp.dataset.target] = inp.value.trim();
  }
  return out;
}

function closeModal() { overlay.close(); }

// The listing currently on screen. Kept so starring a row can repaint the list
// from memory: the folders haven't changed, only which of them are starred, and
// re-reading the directory to learn that would flicker the list under the click.
let fsListing = null;

function renderFsList() {
  if (!fsListing) return;
  let html = '';
  // Picking a restricted sub-folder: the list cannot leave the folder it is in.
  const canUp = fsListing.parent && (!carvePick || fsListing.parent === carvePick.root || carveInside(fsListing.parent, carvePick.root));
  if (canUp) {
    html += `<div class="fs-item up" data-path="${escHtml(fsListing.parent)}">
               <span class="fs-icon">↑</span> ..
             </div>`;
  }
  if (fsListing.entries.length === 0 && !canUp) {
    html += '<div class="fs-empty">No subdirectories</div>';
  }
  // The star is a button *inside* the row: the row itself browses, the star
  // pins. Rendered on every row rather than on hover only (a control nobody
  // can see is a feature nobody finds), but dimmed until starred or hovered.
  html += fsListing.entries.map(e => {
    const on = isFavourite(e.path);
    const added = hasRepo(e.path);
    // Starring is for this machine's folders (the list lives here).
    const star = createRemote() || carvePick ? '' : `<button type="button" class="fs-row-star${on ? ' on' : ''}"
               data-star-path="${escHtml(e.path)}" aria-pressed="${on}"
               title="${on ? 'Unstar this folder' : 'Star this folder: pins it as a shortcut above'}"
       >${on ? '★' : '☆'}</button>`;
    return `<div class="fs-item" data-path="${escHtml(e.path)}">
       <span class="fs-icon">${ICON.folder}</span>
       <span class="fs-name">${escHtml(e.name)}</span>
       ${carvePick ? '' : `<button type="button" class="fs-row-add${added ? ' on' : ''}"
               data-add-path="${escHtml(e.path)}" aria-pressed="${added}"
               title="${added ? 'Remove from this sandbox' : 'Add to this sandbox’s repos'}"
       >${added ? '✓' : '＋'}</button>`}
       ${star}
     </div>`;
  }).join('');

  fsList.innerHTML = html || '<div class="fs-empty">Empty directory</div>';
}

// Which navigation is the current one. Clicking from one favourite to another
// starts a second read before the first has answered, and the responses can
// come back in either order; without this, the slower one wins and you land
// somewhere you didn't click last.
let browseSeq = 0;

/// How long a read may take before the list says anything about it. A local
/// directory answers in a millisecond or two, so showing a state for that is
/// pure flicker; a slow mount is where the feedback is actually wanted.
const FS_SLOW_MS = 200;

async function browseTo(path) {
  const seq = ++browseSeq;
  // Deliberately *not* blanking the list: replacing it with a one-line
  // "Loading…" collapsed the box from its full height to a single row and back
  // on every navigation, which the modal followed: the jump you see switching
  // between two favourites. The folders already on screen stay put until the
  // new ones are ready to take their place.
  const slow = setTimeout(() => {
    if (seq === browseSeq) fsList.classList.add('loading');
  }, FS_SLOW_MS);
  const q = new URLSearchParams();
  if (path) q.set('path', path);
  if (createRemote()) q.set('host', createHost());
  const url = q.toString() ? `/api/fs?${q}` : '/api/fs';
  try {
    const res = await fetch(url);
    const data = await res.json();
    if (seq !== browseSeq) return; // a later click already won
    if (carvePick) {
      // Picking a restricted sub-folder: where you are is not the sandbox's
      // folder, and the list stays inside the folder being restricted.
      if (data.path !== carvePick.root && !carveInside(data.path, carvePick.root)) return browseTo(carvePick.root);
      carvePick.cur = data.path;
      paintCarvePick();
    } else {
      selectedPath = data.path;
      renderRepos();
    }
    fsListing = data;
    renderFsList();
  } catch (e) {
    if (seq !== browseSeq) return;
    fsListing = null;
    fsList.innerHTML = '<div class="fs-empty">Error loading directory</div>';
  } finally {
    clearTimeout(slow);
    if (seq === browseSeq) fsList.classList.remove('loading');
  }
}

// One listener for the whole list rather than one per row, so a repaint after
// starring doesn't have to re-bind anything. The star wins over the row: a
// click on it must pin the folder, not walk into it.
fsList.addEventListener('click', ev => {
  const add = ev.target.closest('[data-add-path]');
  if (add) {
    ev.stopPropagation();
    toggleRepo(add.dataset.addPath);
    return;
  }
  const star = ev.target.closest('[data-star-path]');
  if (star) {
    ev.stopPropagation();
    toggleFavourite(star.dataset.starPath);
    return;
  }
  const row = ev.target.closest('.fs-item[data-path]');
  if (row) browseTo(row.dataset.path);
});

function validateForm() {
  const name = inpName.value.trim();
  // Creating under a taken name would reuse that sandbox, its folders and all
  // (never what this dialog's repos asked for).
  const taken = sandboxes.some(s => s.name === createRef(name));
  if (taken) showNote(nameErrEl, `“${createRef(name)}” already exists; pick another name`);
  const nameOk = !taken && /^[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?$/.test(name);
  const pathOk = repos.length > 0 || selectedPath.length > 0 || (createRemote() && inpGitUrl.value.trim().length > 0);
  btnCreate.disabled = !(nameOk && pathOk) || !!nestedRepos() || carveBlocked();
}

function normalizeNameInput() {
  const el = inpName;
  const before = el.value;
  const start = el.selectionStart;
  const hadInvalidChars = /[^a-zA-Z0-9-]/.test(before) || before.startsWith('-');
  const cleaned = before.toLowerCase().replace(/[^a-z0-9-]/g, '').replace(/^-+/, '');
  if (cleaned !== before) {
    el.value = cleaned;
    const pos = Math.min(start, cleaned.length);
    el.setSelectionRange(pos, pos);
  }
  nameErrEl.textContent = hadInvalidChars
    ? 'Lowercase letters, digits, and hyphens only; must start and end with a letter or digit'
    : '';
  nameErrEl.classList.toggle('hidden', !hadInvalidChars);
  inpName.classList.remove('error');
  validateForm();
}

inpName.addEventListener('input', normalizeNameInput);
inpGitUrl.addEventListener('input', validateForm);

// ── Which kind of sandbox? ────────────────────────────────────────────────
// The sidebar's ＋ is the single way in: it opens the chooser, and the chooser
// opens one of the two wizards. Two buttons sitting side by side made the
// choice before it was explained: an emoji is a poor place to learn that one
// of them mounts your code and the other deliberately does not.
const kindOverlay = document.getElementById('kind-modal-overlay');

function openKindModal() { modalOpen(kindOverlay); }
function closeKindModal() { kindOverlay.close(); }

document.getElementById('btn-new-sandbox').addEventListener('click', openKindModal);
document.getElementById('kind-modal-close').addEventListener('click', closeKindModal);
wireModal(kindOverlay, closeKindModal);

// Alt+N (⌃⌥N on a Mac, see isAppShortcut) opens the chooser from anywhere;
// Ctrl/⌘+N belongs to the browser and cannot be taken. Listened for on window in the capture phase because xterm
// stops the keydowns it handles, and the point is to work from a terminal pane.
// Not while another dialog is open: one modal stacked on another is the bug.
window.addEventListener('keydown', e => {
  if (!isAppShortcut(e, 'KeyN')) return;
  if (anyModalOpen()) return;
  e.preventDefault();
  e.stopPropagation();
  openKindModal();
}, true);

// Each card hands straight over to that kind's own modal; the chooser is a
// signpost, not a step you have to confirm your way out of.
document.getElementById('kind-workspace').addEventListener('click', () => {
  closeKindModal();
  openModal();
});
document.getElementById('kind-chat').addEventListener('click', () => {
  closeKindModal();
  openChatModal();
});

// …and back the other way, from either wizard.
document.getElementById('modal-back').addEventListener('click', () => {
  closeModal();
  openKindModal();
});
document.getElementById('chat-modal-back').addEventListener('click', () => {
  closeChatModal();
  openKindModal();
});

// ── Host monitor ──────────────────────────────────────────────────────────
// One PTY on the host running `monitor_cmd`, shared by every viewer: not a
// sandbox session, and deliberately not a general "run something on the host"
// pane: the daemon binds to localhost, and one fixed configured command is a
// far smaller thing to expose than a shell.
//
// The button sits at the foot of the sidebar, under the list: it shows every
// sandbox at once, which is the whole of what that column is about, and it
// stays put there while the list above it scrolls.
//
// It opens in a modal nearly the size of the window, not in a pane: a TUI
// listing every sandbox is unreadable in a quarter of the grid, and the panes
// stay as they were underneath. The modal's terminal is built by the same
// setupTerminal as a pane's, so copy, OSC 52 and fitting behave the same.
const btnMonitor = document.getElementById('btn-monitor');
const monitorOverlay = document.getElementById('monitor-overlay');
const monitorDot = document.getElementById('monitor-dot');
let monitorPane = null;

function openMonitor() {
  modalOpen(monitorOverlay);
  if (!monitorPane) {
    monitorPane = {
      index: 'monitor', termEl: document.getElementById('monitor-term'),
      ws: null, sandbox: MONITOR_SANDBOX, lastSelection: '',
      getLastSelection: () => monitorPane.lastSelection,
    };
    setupTerminal(monitorPane);
  }
  const pane = monitorPane;
  if (pane.ws) { pane.term.focus(); return; }
  // The PTY outlives the modal; a fresh socket replays its screen.
  pane.term.reset();
  const proto = location.protocol === 'https:' ? 'wss' : 'ws';
  const ws = new WebSocket(`${proto}://${location.host}/ws?sandbox=${encodeURIComponent(MONITOR_SANDBOX)}&mode=monitor`);
  ws.binaryType = 'arraybuffer';
  ws.onopen = () => {
    monitorDot.className = 'dot term-connected';
    fitPane(pane, 'socket open');
    pane.term.focus();
  };
  ws.onmessage = ev => handlePaneData(pane, ev);
  ws.onclose = () => {
    monitorDot.className = 'dot term-disconnected';
    if (pane.ws === ws) pane.ws = null;
  };
  pane.ws = ws;
}

function closeMonitor() {
  monitorOverlay.close();
  if (monitorPane?.ws) { try { monitorPane.ws.close(); } catch (_) {} monitorPane.ws = null; }
  monitorDot.className = 'dot term-disconnected';
  panes[focusedPane]?.term.focus();
}

if (MONITOR_CMD) {
  btnMonitor.hidden = false;
  btnMonitor.title = `Host monitor: runs \`${MONITOR_CMD}\` in a large window`;
  document.getElementById('monitor-cmd').textContent = MONITOR_CMD;
  btnMonitor.addEventListener('click', () =>
    !monitorOverlay.open ? openMonitor() : closeMonitor());
  document.getElementById('monitor-close').addEventListener('click', closeMonitor);
  // Escape belongs to the TUI: never a close request (no wireModal), and no
  // `closedby` in the markup, so the backdrop is handled here.
  monitorOverlay.addEventListener('cancel', e => e.preventDefault());
  monitorOverlay.addEventListener('mousedown', e => { if (e.target === monitorOverlay) closeMonitor(); });
}

// ── Chat sandbox: an agent on an empty temp folder (no code access) ────────
// Spins up a throwaway sandbox whose workspace is a fresh temp dir, so the
// agent has nothing to read or edit: a pure chat. The name is optional: the
// modal pre-computes a `chat-xxxxxx` one and uses it when the field is left
// empty, so the pending card always matches the sandbox the server creates.
// Provisioned in the background like a normal create (corner card +
// auto-attach on success).
const chatOverlay   = document.getElementById('chat-modal-overlay');
const chatInpName   = document.getElementById('chat-inp-name');
const chatNameErr   = document.getElementById('chat-name-error');
const chatSuggestEl = document.getElementById('chat-name-suggestion');
const chatConfirm   = document.getElementById('chat-modal-confirm');
let chatSuggestion = '';

function openChatModal() {
  chatSuggestion = 'chat-' + Math.random().toString(16).slice(2, 8);
  chatSuggestEl.textContent = chatSuggestion;
  chatInpName.value = '';
  chatInpName.placeholder = chatSuggestion;
  chatInpName.classList.remove('error');
  chatNameErr.textContent = '';
  chatNameErr.classList.add('hidden');
  modalOpen(chatOverlay);
  validateChatForm();
  chatInpName.focus();
}

function closeChatModal() { chatOverlay.close(); }

// Empty is valid (the suggestion is used); a typed name has to be well-formed
// and free: provisioning an existing name would adopt that sandbox instead of
// starting a chat.
function validateChatForm() {
  const name = chatInpName.value.trim();
  if (!name) { chatNameErr.classList.add('hidden'); chatConfirm.disabled = false; return; }
  const taken = sandboxes.some(s => s.name === name);
  if (taken) {
    showNote(chatNameErr, `“${name}” already exists; pick another name`);
  }
  chatConfirm.disabled = taken || !/^[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?$/.test(name);
}

chatInpName.addEventListener('input', () => {
  const el = chatInpName;
  const before = el.value;
  const start = el.selectionStart;
  const hadInvalidChars = /[^a-zA-Z0-9-]/.test(before) || before.startsWith('-');
  const cleaned = before.toLowerCase().replace(/[^a-z0-9-]/g, '').replace(/^-+/, '');
  if (cleaned !== before) {
    el.value = cleaned;
    const pos = Math.min(start, cleaned.length);
    el.setSelectionRange(pos, pos);
  }
  chatNameErr.textContent = hadInvalidChars
    ? 'Lowercase letters, digits, and hyphens only; must start and end with a letter or digit'
    : '';
  chatNameErr.classList.toggle('hidden', !hadInvalidChars);
  chatInpName.classList.remove('error');
  validateChatForm();
});

chatInpName.addEventListener('keydown', e => {
  if (isEnterKey(e) && !chatConfirm.disabled) chatConfirm.click();
});

document.getElementById('chat-modal-close').addEventListener('click', closeChatModal);
document.getElementById('chat-modal-cancel').addEventListener('click', closeChatModal);
wireModal(chatOverlay, closeChatModal);

chatConfirm.addEventListener('click', () => {
  if (chatConfirm.disabled) return;
  const name = chatInpName.value.trim() || chatSuggestion;
  closeChatModal();
  addPendingSandbox(name);
  (async () => {
    try {
      const data = await postBringUp('/api/sandboxes/chat', { name });
      if (data.ok) {
        attachToEmptyPaneOrMarkReady(data.name || name);
        await loadSandboxes();
        showToast(`Chat sandbox “${data.name || name}” is ready`, 'ok');
      } else {
        showToast(data.declined ? 'Chat not started: host access not approved' : `Failed to start chat: ${data.error || 'unknown error'}`, 'error');
      }
    } catch (e) {
      showToast('Failed to start chat: network error', 'error');
    } finally {
      removePendingSandbox(name);
    }
  })();
});
document.getElementById('modal-close').addEventListener('click', closeModal);
document.getElementById('modal-cancel').addEventListener('click', closeModal);

wireModal(overlay, closeModal);

// Provisioning (network policy, kits, ports…) can take a while, so this
// doesn't block the UI: the modal closes right away and the request runs
// in the background behind a corner card reporting its steps, leaving every
// other sandbox/pane fully interactive in the meantime.
document.getElementById('modal-create').addEventListener('click', async () => {
  const short = inpName.value.trim();
  if (!short || btnCreate.disabled) { inpName.classList.add('error'); return; }
  const host = createHost();
  const name = createRef(short);
  const gitUrl = createRemote() ? inpGitUrl.value.trim() : '';
  try { localStorage.setItem(CREATE_HOST_KEY, host); } catch (_) {}

  let path     = repos.length ? repos[0].path : selectedPath;
  const mounts = repos.slice(1).map(r => ({ path: r.path, readonly: r.readonly }));
  const ports  = collectPorts();
  const kit_mounts = createRemote() ? {} : collectKitMounts();
  const carve = carves.map(c => ({ path: c.path, access: c.access, enforce: c.enforce }));
  // Nothing is asked about the automatic template: a missing or out-of-date
  // one is rebuilt by the daemon in the background while this sandbox opens
  // from sbx's image. The box is for the person who wants this very sandbox
  // saved as the template, and waits for it. The template is this machine's
  // sbx's: not a remote host's.
  // (Unticked when the picked agent has no template: `default` is sent.)
  const forced = !tplForce.classList.contains('hidden') && !tplForce.classList.contains('agent-off') && tplForceBox.checked;
  const remote_control = document.getElementById('rc-box').checked;
  const chrome = document.getElementById('chrome-box').checked;
  const template = !createRemote() && forced ? 'rebuild' : 'default';
  const agent = agentField(createAgents, pickedAgent());
  closeModal();

  // The request, built once (a git URL cloned once): a Retry from the card of
  // a bring-up sbx refused hosts in sends it again as it was.
  let body = null;
  const bringUp = async () => {
    // Shown as a corner card, where every other job running behind you is;
    // the sandbox list is for sandboxes that exist, and this one does not yet.
    addPendingSandbox(name);
    try {
      // A git URL is cloned on the host first; the sandbox gets the clone.
      if (!body && gitUrl) {
        const c = await postJson(`/api/remote-hosts/${encodeURIComponent(host)}/clone`, { url: gitUrl });
        if (!c.ok) { showToast(`Could not clone ${gitUrl} on ${host}: ${c.error || 'unknown error'}`, 'error'); return; }
        path = c.path;
      }
      if (!body) {
        body = { name, path, mounts, ports, template, remote_control, chrome, kit_mounts };
        if (carve.length) body.carve = carve; // nothing is sent without restrictions
        if (agent) body.agent = agent; // whenever the Agent control is shown
      }
      bringUpRetries.set(name, bringUp);
      const data = await postBringUp('/api/sandboxes/create', body);
      if (data.ok) {
        // Attaches to an empty pane if one is sitting idle; otherwise just
        // flags it ready in the list with a blue dot for a manual connect.
        attachToEmptyPaneOrMarkReady(name);
        await loadSandboxes();
        // The sandbox is up even when something beside it did not work: an
        // /etc/hosts alias needing a password nobody could type is the usual
        // one. The toast holds a single message, so the warning replaces the
        // success line rather than being pushed off by it; the last warning is
        // the one that says what to run.
        const warnings = Array.isArray(data.warnings) ? data.warnings : [];
        showToast(
          warnings.length
            ? `Sandbox “${name}” is ready: ⚠ ${warnings[warnings.length - 1]}`
            : remote_control
              ? `Sandbox “${name}” is ready. Press Remote in its pane (before sbx 0.53: /login there first)`
              : `Sandbox “${name}” is ready`,
          warnings.length ? 'error' : 'ok');
      } else {
        showToast(data.declined ? `“${name}” not created: host access not approved` : `Failed to create “${name}”: ${data.error || 'unknown error'}`, 'error');
      }
    } catch (e) {
      showToast(`Failed to create “${name}”: network error`, 'error');
    } finally {
      removePendingSandbox(name);
    }
  };
  bringUp();
});

// ── Hosts sbx refused while installing a kit ──────────────────────────────
//
// A `denied` progress event (sbx 0.54 names the hosts; else the daemon reads
// them off the policy log) lists each host with an allow button and keeps
// the bring-up's corner card until the person dismisses it or retries. The
// allow is the existing `POST /api/sandboxes/:name/policy/rules`, on the
// person's click: scoped to the sandbox when it exists, and otherwise a rule
// for every sandbox, said in those words. Every value is sbx's: text only.

// BEGIN sbx-054 denied rules
// The button for one refused host: its words and the rule request it sends.
// Only `allow_scope: "sandbox"` gets "Allow for this sandbox", and that
// request never carries `global`; anything else is a rule for every sandbox
// and says so.
function deniedAllow(ev, host) {
  if (ev && ev.allow_scope === 'sandbox') {
    return {
      label: 'Allow for this sandbox',
      line: '',
      confirm: `Allow '${ev.sandbox}' to reach:\n\n  ${host}\n\nThe rule applies to this sandbox only.`,
      body: { resources: host, decision: 'allow' },
    };
  }
  return {
    label: 'Allow for all sandboxes',
    line: 'The sandbox was not created, so a rule cannot be scoped to it: this rule applies to every sandbox on this machine.',
    confirm: `Allow EVERY sandbox on this machine to reach:\n\n  ${host}\n\nThe rule is not scoped to one sandbox.`,
    body: { resources: host, decision: 'allow', global: true },
  };
}

// The line over the list: which step, which kit.
function deniedHeadline(ev) {
  const what = ev.step === 'kits' && ev.kit ? `installing kit ${ev.kit}` : 'creating the sandbox';
  const from = ev.source === 'policy_log' ? ' (from the policy log)' : '';
  return `sbx refused these hosts while ${what}${from}:`;
}
// END sbx-054 denied rules

/// name -> the bring-up to run again (the create form's request).
const bringUpRetries = new Map();
/// name -> the corner-card id of a finished bring-up held for its hosts.
const heldDeniedCards = new Map();

function holdDeniedCard(name, p) {
  const job = bgJobs.get(p.job);
  if (job) clearInterval(job.timer);
  p.card.classList.add('held');
  p.statusEl.textContent = 'sbx refused hosts';
  p.held = true;
  heldDeniedCards.set(name, p.job);
  renderDeniedHosts(name, p);
}

function dropHeldDeniedCard(name) {
  const id = heldDeniedCards.get(name);
  if (id === undefined) return;
  heldDeniedCards.delete(name);
  finishBgJob(id);
}

function renderDeniedHosts(name, p) {
  const ev = p.denied;
  let box = p.card.querySelector('.sbx-denied');
  if (!box) {
    box = document.createElement('div');
    box.className = 'sbx-denied';
    p.card.appendChild(box);
  }
  const head = Object.assign(document.createElement('div'), { className: 'sbx-denied-head', textContent: deniedHeadline(ev) });
  const parts = [head];
  const scopeLine = deniedAllow(ev, '').line;
  if (scopeLine) parts.push(Object.assign(document.createElement('div'), { className: 'sbx-denied-scope', textContent: scopeLine }));
  const err = Object.assign(document.createElement('div'), { className: 'ports-error-msg hidden' });
  for (const host of ev.hosts || []) {
    const a = deniedAllow(ev, host);
    const row = document.createElement('div');
    row.className = 'sbx-denied-row';
    const btn = Object.assign(document.createElement('button'), { type: 'button', className: 'btn-allow-host', textContent: a.label });
    btn.addEventListener('click', async () => {
      if (!confirm(a.confirm)) return;
      btn.disabled = true;
      const r = await postJsonOrError(`/api/sandboxes/${encodeURIComponent(name)}/policy/rules`, a.body);
      if (r.ok) btn.textContent = 'Allowed';
      else { btn.disabled = false; showNote(err, r.error || 'Failed to allow'); }
    });
    row.append(Object.assign(document.createElement('span'), { className: 'sbx-denied-host', textContent: host }), btn);
    parts.push(row);
  }
  const actions = document.createElement('div');
  actions.className = 'sbx-denied-actions';
  // Retry only once this bring-up has ended: a second one beside it would race it.
  const retry = p.held && bringUpRetries.get(name);
  if (retry) {
    const b = Object.assign(document.createElement('button'), { type: 'button', className: 'btn-cancel', textContent: 'Retry' });
    b.title = 'Run the same bring-up again';
    b.addEventListener('click', () => { dropHeldDeniedCard(name); retry(); });
    actions.append(b);
  }
  if (p.held) {
    const dismiss = Object.assign(document.createElement('button'), { type: 'button', className: 'btn-cancel', textContent: 'Dismiss' });
    dismiss.addEventListener('click', () => dropHeldDeniedCard(name));
    actions.append(dismiss);
  }
  parts.push(err, actions);
  box.replaceChildren(...parts);
}
