// ── Templates ─────────────────────────────────────────────────────────────
//
// One modal over `sbx template ls`: each saved template with a remove button,
// and a form to save a sandbox as a new one. The list is fetched each time the
// dialog opens, so a template saved or removed from a terminal shows up then.
// Saving runs in the daemon (it takes the sandbox's secrets out first), and
// can take minutes; the Save button says so while it does.
const templatesOverlay = document.getElementById('templates-modal-overlay');
const templatesList    = document.getElementById('templates-list');
const templatesSandbox = document.getElementById('templates-sandbox');
const templatesTag     = document.getElementById('templates-tag');
const templatesSave    = document.getElementById('templates-save');
const templatesError   = document.getElementById('templates-error');
const dfOut            = document.getElementById('df-out');
const dfVerbose        = document.getElementById('df-verbose');
const volumesBlock     = document.getElementById('volumes-block');
const volumesList      = document.getElementById('volumes-list');

// `sbx df` (0.53) as sbx prints it. An older sbx has no such command: said
// in one line, not as an error.
async function loadDiskUsage() {
  dfOut.textContent = 'Loading…';
  let r;
  try { r = await (await fetch('/api/disk-usage' + (dfVerbose.checked ? '?verbose=true' : ''))).json(); }
  catch (e) { r = { ok: false, error: e.message }; }
  dfOut.textContent = r.ok ? (r.text || '').trimEnd() || 'Nothing to report.'
    : /unknown command|unknown flag/i.test(r.error || '') ? 'Needs sbx 0.53 or newer.'
    : `Could not read disk usage: ${r.error || 'unknown error'}`;
}
dfVerbose.addEventListener('change', loadDiskUsage);

// ── Volumes (sbx 0.56) ────────────────────────────────────────────────────
// A kit's `volume@1` volumes belong to a sandbox NAME and outlive the
// sandbox: sbx never removes them itself. `/api/volumes` lists them per
// name, with whether a sandbox of that name still exists. sbx refuses to
// remove a volume while it does, so Remove is drawn only for a name whose
// sandbox is gone. Every name, path and sentence here is the daemon's data,
// drawn as text.
// BEGIN sbx-057 volumes rules
function volumesStrings(v) {
  return Array.isArray(v) ? v.filter(x => typeof x === 'string' && x) : [];
}

// What the block shows: nothing at all, one sentence, or the list.
function volumesView(r) {
  if (!r || typeof r !== 'object') return { kind: 'note', text: 'Could not list volumes: no answer' };
  if (r.ok === false || (r.error && r.supported === undefined)) {
    return { kind: 'note', text: `Could not list volumes: ${r.error || 'unknown error'}` };
  }
  if (r.supported === false) {
    return { kind: 'note', text: typeof r.why === 'string' && r.why.trim() ? r.why.trim() : 'This sbx cannot list volumes.' };
  }
  const rows = (Array.isArray(r.sandboxes) ? r.sandboxes : [])
    .filter(v => v && typeof v.sandbox === 'string' && v.sandbox)
    .map(v => ({
      sandbox: v.sandbox,
      // Only a plain `false` says the sandbox is gone: anything else, and
      // no Remove is offered.
      gone: v.exists === false,
      declared: volumesStrings(v.declared),
      volumes: volumesStrings(v.volumes),
      // sbx's words when the listing of this one name failed.
      error: typeof v.error === 'string' && v.error.trim() ? v.error.trim() : '',
    }))
    .filter(v => v.declared.length || v.volumes.length || v.error);
  return rows.length ? { kind: 'list', rows } : { kind: 'hidden' };
}

function volumesRemovable(row) { return !!row && row.gone === true && !row.error && row.volumes.length > 0; }

function volumesRowHtml(row) {
  const line = (label, items, none) => `<div class="vol-line"><span class="vol-label">${label}</span>`
    + (items.length ? items.map(x => `<bdi class="vol-item">${escHtml(x)}</bdi>`).join('') : `<span class="vol-none">${none}</span>`)
    + '</div>';
  return `<div class="vol-row">
      <div class="vol-head">
        <bdi class="tpl-tag" title="${escHtml(row.sandbox)}">${escHtml(row.sandbox)}</bdi>
        <span class="vol-state${row.gone ? ' vol-state-gone' : ''}">${row.gone ? 'sandbox removed' : 'sandbox exists'}</span>
        ${volumesRemovable(row) ? `<button class="tpl-rm vol-rm" data-sandbox="${escHtml(row.sandbox)}" title="Remove the volumes kept under this name">Remove</button>` : ''}
      </div>
      ${line('Declared', row.declared, 'no path declared')}
      ${line('Volumes', row.volumes, 'none yet')}
      ${row.error ? `<p class="vol-kept">Could not list its volumes: ${escHtml(row.error)}</p>` : ''}
      ${row.gone ? '' : '<p class="vol-kept">Its volumes are kept if this sandbox is removed.</p>'}
    </div>`;
}

function volumesRmConfirm(row) {
  const n = row.volumes.length;
  return `Remove the ${n === 1 ? 'volume' : `${n} volumes`} kept for the removed sandbox “${row.sandbox}”?\n\n`
    + row.volumes.map(v => `  ${v}`).join('\n')
    + '\n\nThe data is deleted and cannot be recovered.';
}

// The route takes 50 names at most: one body per 50.
const VOLUMES_RM_MAX = 50;
function volumesRmBodies(row) {
  const bodies = [];
  for (let i = 0; i < row.volumes.length; i += VOLUMES_RM_MAX) {
    bodies.push({ sandbox: row.sandbox, names: row.volumes.slice(i, i + VOLUMES_RM_MAX) });
  }
  return bodies;
}

// What to say once the route answered: the asked names it did not remove.
function volumesRmResult(row, removed) {
  const done = new Set(volumesStrings(removed));
  const left = row.volumes.filter(v => !done.has(v));
  return left.length
    ? { ok: false, text: `Still there for ${row.sandbox}: ${left.join(', ')}` }
    : { ok: true, text: `Removed the volumes of ${row.sandbox}` };
}
// END sbx-057 volumes rules

let volumesRows = [];
async function loadVolumes() {
  let r;
  try { r = await (await fetch('/api/volumes')).json(); }
  catch (e) { r = { ok: false, error: e.message }; }
  const view = volumesView(r);
  volumesRows = view.kind === 'list' ? view.rows : [];
  volumesBlock.hidden = view.kind === 'hidden';
  if (view.kind === 'note') {
    volumesList.innerHTML = '<p class="repo-note"></p>';
    volumesList.firstChild.textContent = view.text;
  } else {
    volumesList.innerHTML = volumesRows.map(volumesRowHtml).join('');
  }
}

volumesList.addEventListener('click', async e => {
  const btn = e.target.closest('.vol-rm');
  if (!btn) return;
  // The names sent are the ones read from the daemon, not the ones drawn.
  const row = volumesRows.find(v => v.sandbox === btn.dataset.sandbox);
  if (!volumesRemovable(row)) return;
  if (!confirm(volumesRmConfirm(row))) return;
  btn.disabled = true;
  showNote(templatesError, '');
  const removed = [];
  let error = '';
  for (const body of volumesRmBodies(row)) {
    const r = await postJsonOrError('/api/volumes/rm', body);
    if (!r.ok) { error = r.error || 'Could not remove the volumes'; break; }
    removed.push(...volumesStrings(r.removed));
  }
  const result = volumesRmResult(row, removed);
  if (error) showNote(templatesError, result.ok || !removed.length ? error : `${error} ${result.text}`);
  else if (!result.ok) showNote(templatesError, result.text);
  else showToast(result.text);
  loadVolumes();
  loadDiskUsage();
});

function openTemplatesModal() {
  showNote(templatesError, '');
  templatesSandbox.innerHTML = sandboxes.length
    ? sandboxes.map(s => `<option value="${escHtml(s.name)}">${escHtml(s.name)}</option>`).join('')
    : '<option value="">No sandbox</option>';
  const focused = panes[focusedPane]?.sandbox;
  if (focused && sandboxes.some(s => s.name === focused)) templatesSandbox.value = focused;
  modalOpen(templatesOverlay);
  loadTemplates();
  loadDiskUsage();
  loadVolumes();
}
function closeTemplatesModal() { templatesOverlay.close(); }

async function loadTemplates() {
  let r;
  try { r = await (await fetch('/api/templates')).json(); }
  catch (e) { r = { ok: false, error: e.message }; }
  if (!r.ok) {
    templatesList.innerHTML = `<p class="repo-note">Could not list templates: ${escHtml(r.error || 'unknown error')}</p>`;
    return;
  }
  const rows = r.templates || [];
  if (!rows.length) {
    templatesList.innerHTML = '<p class="repo-note">No template saved yet.</p>';
    return;
  }
  templatesList.innerHTML = rows.map(t => {
    const tags = [
      t.configured ? '<span class="skills-tag skills-tag-default" title="sbxw.toml’s template: new sandboxes start from it">in use</span>' : '',
      t.auto ? `<span class="skills-tag skills-tag-manual" title="Kept by sbxw for template = &quot;auto&quot;. Kits: ${escHtml((t.auto.kits || []).join(', ') || 'none')}">automatic</span>` : '',
    ].join('');
    const meta = [t.size, t.created].filter(Boolean).map(escHtml).join(' · ');
    return `<div class="tpl-row">
      <span class="tpl-tag" title="${escHtml(t.tag)}">${escHtml(t.tag)}</span>${tags}
      <span class="tpl-meta">${meta}</span>
      <button class="tpl-rm" data-tag="${escHtml(t.tag)}" title="Remove this template">Remove</button>
    </div>`;
  }).join('');
}

templatesList.addEventListener('click', async e => {
  const btn = e.target.closest('.tpl-rm');
  if (!btn) return;
  const tag = btn.dataset.tag;
  if (!confirm(`Remove template ${tag}?\n\nSandboxes already made from it keep working; new ones can no longer start from it.`)) return;
  btn.disabled = true;
  const r = await postJsonOrError('/api/templates/rm', { tag });
  if (!r.ok) { btn.disabled = false; showNote(templatesError, r.error || 'Could not remove it'); return; }
  showToast(`Removed template ${tag}`);
  loadTemplates();
  loadDiskUsage();
});

templatesSave.addEventListener('click', async () => {
  const sandbox = templatesSandbox.value;
  const tag = templatesTag.value.trim();
  if (!sandbox) { showNote(templatesError, 'Pick a sandbox'); return; }
  if (!tag) { showNote(templatesError, 'Give the template a tag'); templatesTag.focus(); return; }
  showNote(templatesError, '');
  templatesSave.disabled = true;
  templatesSave.textContent = 'Saving…';
  const r = await postJsonOrError('/api/templates/save', { sandbox, tag });
  templatesSave.disabled = false;
  templatesSave.textContent = 'Save';
  if (!r.ok) { showNote(templatesError, r.error || 'Could not save it'); return; }
  templatesTag.value = '';
  showToast(r.warnings?.length ? `Saved ${tag}: ${r.warnings.join('; ')}` : `Saved ${sandbox} as ${tag}`);
  loadTemplates();
  loadDiskUsage();
});
templatesTag.addEventListener('keydown', e => { if (isEnterKey(e)) templatesSave.click(); });

document.getElementById('templates-modal-close').addEventListener('click', closeTemplatesModal);
document.getElementById('templates-modal-close2').addEventListener('click', closeTemplatesModal);
wireModal(templatesOverlay, closeTemplatesModal);
