// ── Folders of a sandbox ─────────────────────────────────────────────────
//
// The pane menu's "Folders": what the sandbox in this pane mounts (its
// workspace, the folders it was created with, the ones added since), and a
// host folder added to it, read-only or read-write, or removed again. The
// daemon runs `sbx mount` / `sbx umount` (sbx 0.54) after the create
// dialog's own checks; its refusal, or sbx's, is shown as it comes.
//
// The person's click here is the only way in: no agent, relay, Jarvis or
// phone route adds or removes a folder.

// BEGIN sbx-054 folders rules
// The create dialog's words for the two modes, the desktop's too.
const FOLDER_RO_WORDS = 'The agent can only read it';
const FOLDER_RW_WORDS = 'The agent may change it';
const FOLDER_ORIGIN = { workspace: 'workspace', created: 'at creation', added: 'added' };

/// One row of the list, from one folder of GET /api/sandboxes/:name/folders.
function folderRow(f) {
  return {
    path: f.path,
    inside: f.target ? `at ${f.target}` : '',
    mode: f.readonly ? 'RO' : 'RW',
    modeWords: f.readonly ? FOLDER_RO_WORDS : FOLDER_RW_WORDS,
    origin: FOLDER_ORIGIN[f.origin] || f.origin,
    removable: f.origin === 'added',
  };
}

/// POST .../folders/add's body: the folder as typed, read-only unless the
/// switch says otherwise; no path inside the sandbox is the host path.
function folderAddBody(path, target, readonly) {
  const body = { path: String(path || '').trim(), readonly: readonly !== false };
  const t = String(target || '').trim();
  if (t) body.target = t;
  return body;
}

/// POST .../folders/rm's body: the folder as listed, its target included,
/// since `sbx umount` takes the target it was mounted at.
function folderRmBody(f) {
  return f.target ? { path: f.path, target: f.target } : { path: f.path };
}
// END sbx-054 folders rules

const foldersModal  = document.getElementById('folders-modal');
const foldersNameEl = document.getElementById('folders-modal-name');
const foldersRowsEl = document.getElementById('folders-rows');
const foldersCannot = document.getElementById('folders-cannot');
const foldersPath   = document.getElementById('folders-path');
const foldersPick   = document.getElementById('folders-pick');
const foldersTarget = document.getElementById('folders-target');
const foldersModeEl = document.getElementById('folders-mode');
const foldersHint   = document.getElementById('folders-mode-hint');
const foldersAdd    = document.getElementById('folders-add');
const foldersErr    = document.getElementById('folders-error');

/// The sandbox shown: an answer for another one, after the dialog moved on
/// or closed, is dropped.
let foldersFor = null;
let foldersList = [];
let foldersReadonly = true;
let foldersCan = false;

function folderUrl(name, tail = '') {
  return `/api/sandboxes/${encodeURIComponent(name)}/folders${tail}`;
}

function openFoldersModal(name) {
  foldersFor = name;
  foldersNameEl.textContent = name;
  foldersPath.value = '';
  foldersTarget.value = '';
  foldersReadonly = true;
  foldersCan = false;
  foldersList = [];
  foldersRowsEl.innerHTML = '<p class="create-hint">Reading its folders…</p>';
  foldersCannot.classList.add('hidden');
  showNote(foldersErr, '');
  paintFoldersMode();
  modalOpen(foldersModal);
  loadFolders(name);
}

function closeFoldersModal() {
  foldersModal.close();
  foldersFor = null;
}

async function loadFolders(name) {
  let data;
  try {
    data = await (await fetch(folderUrl(name))).json();
  } catch (e) {
    data = { ok: false, error: e.message };
  }
  if (foldersFor !== name) return;
  if (!data.ok) {
    foldersRowsEl.innerHTML = '';
    showNote(foldersErr, data.error || 'Could not read its folders');
    return;
  }
  paintFolders(data);
}

function paintFolders(data) {
  foldersList = data.folders || [];
  foldersRowsEl.innerHTML = foldersList.map((f, i) => {
    const r = folderRow(f);
    return `<div class="repo-row">
       <span class="repo-path" title="${escHtml(f.line || r.path)}"><bdi>${escHtml(r.path)}</bdi></span>
       ${r.inside ? `<span class="folders-inside" title="Its path inside the sandbox">${escHtml(r.inside)}</span>` : ''}
       <span class="repo-badge">${escHtml(r.origin)}</span>
       <span class="repo-mode" title="${escHtml(r.modeWords)}"><button type="button" data-mode="${r.mode.toLowerCase()}" class="on" disabled>${r.mode}</button></span>
       ${r.removable ? `<button class="refresh-btn" type="button" data-rm="${i}" title="Unmount it: the agent loses it, the folder stays on the host">Remove</button>` : ''}
     </div>`;
  }).join('');
  foldersCan = !data.cannot_add;
  showNote(foldersCannot, data.cannot_add || '');
  foldersPick.classList.toggle('hidden', !data.local);
  paintFoldersAdd();
}

function paintFoldersMode() {
  for (const b of foldersModeEl.querySelectorAll('button')) {
    b.classList.toggle('on', (b.dataset.mode === 'ro') === foldersReadonly);
  }
  foldersHint.textContent = foldersReadonly ? FOLDER_RO_WORDS : FOLDER_RW_WORDS;
  foldersHint.classList.toggle('folders-warn', !foldersReadonly);
}

function paintFoldersAdd() {
  for (const el of [foldersPath, foldersTarget, foldersPick, ...foldersModeEl.querySelectorAll('button')]) {
    el.disabled = !foldersCan;
  }
  foldersAdd.disabled = !foldersCan || !foldersPath.value.trim();
}

foldersModeEl.addEventListener('click', e => {
  const b = e.target.closest('button[data-mode]');
  if (!b || b.disabled) return;
  foldersReadonly = b.dataset.mode === 'ro';
  paintFoldersMode();
});

foldersPath.addEventListener('input', paintFoldersAdd);
for (const el of [foldersPath, foldersTarget]) {
  el.addEventListener('keydown', e => {
    if (isEnterKey(e) && !foldersAdd.disabled) foldersAdd.click();
  });
}

// The create dialog's native picker: this machine's folders only, so it is
// offered for a sandbox here (`local`).
foldersPick.addEventListener('click', async () => {
  foldersPick.disabled = true;
  try {
    const data = await (await fetch('/api/fs/pick', { method: 'POST' })).json();
    if (data.ok) foldersPath.value = data.path;
    else if (data.error) showNote(foldersErr, data.error);
  } catch (_) {
    showNote(foldersErr, 'Failed to open native folder picker');
  } finally {
    paintFoldersAdd();
  }
});

foldersAdd.addEventListener('click', async () => {
  const name = foldersFor;
  if (!name) return;
  const body = folderAddBody(foldersPath.value, foldersTarget.value, foldersReadonly);
  foldersAdd.disabled = true;
  showNote(foldersErr, '');
  const data = await postJsonOrError(folderUrl(name, '/add'), body);
  if (foldersFor !== name) return;
  if (data.ok) {
    foldersPath.value = '';
    foldersTarget.value = '';
    paintFolders(data);
    showToast(`Folder added to ${name}`, 'ok');
  } else {
    showNote(foldersErr, data.error || 'The folder was not added');
    paintFoldersAdd();
  }
});

foldersRowsEl.addEventListener('click', async e => {
  const b = e.target.closest('button[data-rm]');
  const f = b && foldersList[Number(b.dataset.rm)];
  const name = foldersFor;
  if (!f || b.disabled || !name) return;
  b.disabled = true;
  showNote(foldersErr, '');
  const data = await postJsonOrError(folderUrl(name, '/rm'), folderRmBody(f));
  if (foldersFor !== name) return;
  if (data.ok) {
    paintFolders(data);
    showToast(`Folder removed from ${name}`, 'ok');
  } else {
    showNote(foldersErr, data.error || 'The folder was not removed');
    b.disabled = false;
  }
});

document.getElementById('folders-modal-close').addEventListener('click', closeFoldersModal);
document.getElementById('folders-modal-done').addEventListener('click', closeFoldersModal);
wireModal(foldersModal, closeFoldersModal);
