// ── State ─────────────────────────────────────────────────────────────────
let sandboxes = [];
const listEl = document.getElementById('sandbox-list');

// Sandboxes still provisioning in the background (each reporting from a card
// in the bottom-right corner stack) and sandboxes that just became ready
// without the UI jumping to them (rendered as a small blue "ready" dot in the
// list until the user opens them).
const pendingCreations = new Map(); // name -> { job, steps, at, detail }
const readySandboxes = new Set();

// If a visible pane is sitting empty (no sandbox attached), a freshly
// created/duplicated sandbox attaches to it straight away instead of just
// sitting in the sidebar as "ready"; no need to manually connect it when
// there was somewhere obvious for it to go. If every pane is busy, the
// layout grows by one pane and the sandbox attaches there instead, unless
// the layout is already at the max the window can fit, in which case this
// falls back to the old "flag it ready, switch to it when you're ready"
// behaviour.
function attachToEmptyPaneOrMarkReady(name) {
  const emptyIdx = panes.slice(0, paneCount).findIndex(p => !p.sandbox);
  if (emptyIdx !== -1) {
    connectPane(emptyIdx, name, 'claude');
    return;
  }
  if (paneCount < computeMaxPanes()) {
    const newIdx = paneCount;
    setLayout(paneCount + 1);
    connectPane(newIdx, name, 'claude');
    return;
  }
  readySandboxes.add(name);
}

/**
 * Builds (once) the corner card a bring-up reports into.
 *
 * A creation is background work like publishing a port or writing a code map,
 * so it says so where the other long jobs do: a card in the bottom-right stack
 * (`#bg-jobs`, see `openBgJob`), not a row in the sandbox list. The list is for
 * sandboxes that exist (this one does not yet), and one corner for everything
 * running behind you beats a second place to look.
 *
 * Returns the card's state, so a caller that only wants to make sure a card
 * exists (the progress stream, for a bring-up this tab did not start) can
 * take the existing one instead of restarting its animation.
 */
function addPendingSandbox(name) {
  const existing = pendingCreations.get(name);
  if (existing) return existing;
  // A card held over from a bring-up sbx refused hosts in: this one replaces it.
  dropHeldDeniedCard(name);

  const { id, card, body } = openBgJob('bg-job-rich sbx-creating');
  body.innerHTML = `<div class="bg-job-label">${escHtml(name)}</div>`
    + `<div class="sbx-creating-status">Creating…</div>`;
  // Empty until the daemon says what the steps are, and that is the honest
  // state: a bring-up is one `sbx` call away from starting and this tab is not
  // the one that knows what it will do.
  //
  // Hung off the card rather than the body: the logo and the two header lines
  // are one row, and the list wraps under both of them at the card's left edge
  // instead of into the narrow column beside the logo.
  const steps = document.createElement('ol');
  steps.className = 'sbx-pending-steps';
  steps.hidden = true;
  card.appendChild(steps);

  const pending = {
    /// The corner card's id, for `finishBgJob` when the bring-up ends.
    job: id,
    card,
    /// The last `denied` event (hosts sbx refused in a kit install), or null.
    denied: null,
    statusEl: body.querySelector('.sbx-creating-status'),
    stepsEl: steps,
    /// The plan, as announced up front: `[{ id, label }]`.
    steps: [],
    /// Index into `steps` of the one running now; -1 before the first starts.
    at: -1,
    /// The last line `sbx` printed under it. Latest wins (a status line, not
    /// a log), and cleared when the next step starts.
    detail: '',
  };
  pendingCreations.set(name, pending);
  // Only for the sidebar's empty state, which reads differently while a
  // bring-up is running (see `renderSidebar`).
  renderSidebar();
  return pending;
}

function removePendingSandbox(name) {
  const p = pendingCreations.get(name);
  if (!p) return;
  pendingCreations.delete(name);
  // Hosts sbx refused: the card stays, with its Allow buttons, until the
  // person dismisses it or retries (see `renderDeniedHosts` in create.js).
  if (p.denied) holdDeniedCard(name, p);
  else finishBgJob(p.job);
  renderSidebar();
}

// ── What a bring-up is doing, while it does it ───────────────────────────
//
// A sandbox that has to pull its image takes minutes, and a card saying
// "Creating…" the whole way through cannot be told from a wedged one. The
// daemon reports each step as it starts and forwards what `sbx` prints
// underneath (see src/progress.rs); this paints it.
//
// The plan is drawn whole, unstarted steps included: a slow step then reads
// as *one of seven with five still to come* rather than as a list that has
// stopped moving.
function renderPendingSteps(p) {
  p.stepsEl.hidden = p.steps.length === 0;
  p.stepsEl.innerHTML = p.steps.map((s, i) => {
    const state = i < p.at ? 'done' : i === p.at ? 'running' : 'waiting';
    // Only under the running step: a detail is what a command is printing
    // right now, and the finished steps' last lines would be a log of a
    // bring-up nobody asked to read.
    const detail = state === 'running' && p.detail
      ? `<div class="sbx-step-detail" title="${escHtml(p.detail)}">${escHtml(p.detail)}</div>`
      : '';
    return `<li class="sbx-step ${state}">
      <span class="sbx-step-mark" aria-hidden="true"></span>
      <span class="sbx-step-label">${escHtml(s.label)}</span>${detail}
    </li>`;
  }).join('');
  // The card's own line counts what the list under it shows, so the state is
  // still readable at a glance without reading seven rows.
  p.statusEl.textContent = p.at >= 0
    ? `Creating… ${p.at + 1}/${p.steps.length}`
    : 'Creating…';
}

/**
 * Apply one `provision` event from `/api/stream`.
 *
 * A card is created on demand rather than assumed: the tab that clicked Create
 * already has one, but a tab reloaded mid-bring-up (exactly what you do when a
 * download seems stuck) has nothing, and the stream is enough to rebuild it.
 */
function applyProvisionEvent(ev) {
  if (!ev || !ev.sandbox) return;
  if (ev.kind === 'done') {
    removePendingSandbox(ev.sandbox);
    return;
  }
  const p = addPendingSandbox(ev.sandbox);
  if (ev.kind === 'plan') {
    p.steps = Array.isArray(ev.steps) ? ev.steps : [];
    p.at = -1;
    p.detail = '';
  } else if (ev.kind === 'started') {
    // An id with no row (an older page against a newer daemon) leaves the
    // list on the last step it does know, which is still true of the bring-up:
    // that step has started and has not been said to finish.
    const idx = p.steps.findIndex(s => s.id === ev.id);
    if (idx >= 0) p.at = idx;
    p.detail = '';
  } else if (ev.kind === 'detail') {
    p.detail = ev.text || '';
  } else if (ev.kind === 'denied') {
    p.denied = ev;
    renderDeniedHosts(ev.sandbox, p);
    return;
  } else {
    return;
  }
  renderPendingSteps(p);
}

// ── Code map runs ─────────────────────────────────────────────────────────
//
// A code map (and a lens on it) is written by the sandbox's own agent, in a
// background session with no pane to watch, and it takes minutes (see
// src/codemap.rs). The daemon holds that state per sandbox and streams every
// change over `/api/stream`'s `codemap` event; this is the tab's copy of it.
//
// One run per sandbox whatever it is writing, which is the daemon's rule and
// not this file's: a lens is written *from* the map, so the two never overlap.
// Everything here therefore keys on the sandbox and reads `run.kind` for the
// words: "map" and "lens" are different documents and calling one the other
// in a toast is how you go looking in the wrong directory.
//
// State rather than a promise, deliberately: the run belongs to the daemon and
// not to the click that started it. A tab opened halfway through seeds itself
// from `/api/codemap` and shows exactly what the tab that clicked shows: a
// badge on the sandbox's row, and one of the corner cards long jobs already
// use.
const codemapRuns = new Map();   // sandbox -> { phase, started, ended, note }
const codemapCards = new Map();  // sandbox -> corner-card id, while it writes

function codemapRun(name) { return codemapRuns.get(name) || null; }

// What a run is writing, named for the sentences the UI puts it in. `kind` is
// absent on a run from an older daemon, which only ever wrote maps.
const isLensRun = (run) => run?.kind === 'lens';
const codemapWhat = (run) => (isLensRun(run) ? 'lens' : 'code map');

/**
 * Apply one run, from the SSE event, or from a snapshot.
 *
 * `seed` marks a snapshot: those runs are already true rather than freshly
 * reached, so reloading the tab must not announce a map written an hour ago.
 *
 * An unchanged run returns early, which is what keeps the project panel from
 * chasing its own tail: it hands its `run` back here when it reloads, and it
 * reloads because of what arrives here.
 */
function applyCodemapRun(run, seed = false) {
  if (!run || !run.sandbox) return;
  const name = run.sandbox;
  const prev = codemapRuns.get(name);
  if (prev && prev.phase === run.phase && prev.started === run.started
      && prev.ended === run.ended) return;
  codemapRuns.set(name, run);

  if (run.phase === 'writing') {
    if (!codemapCards.has(name)) {
      const label = isLensRun(run) ? `Lens: ${name}` : `Code map: ${name}`;
      codemapCards.set(name, startBgJob(label));
    }
  } else {
    finishBgJob(codemapCards.get(name));
    codemapCards.delete(name);
    // Only for a run this tab watched start: a finished one seeded on load is
    // history, and the panel's own button is where it belongs.
    if (!seed && prev?.phase === 'writing') {
      const what = codemapWhat(run);
      if (run.phase === 'done') {
        showToast(isLensRun(run)
          ? `Lens written in “${name}”; it is in the Code map panel's picker`
          : `Code map written in “${name}”`, 'ok');
      } else {
        showToast(`Could not write the ${what} in “${name}”: ${run.note || 'the session ended without one'}`, 'error');
      }
    }
  }
  renderSidebar();
  refreshFilesModal(name);
  // The code map panel, when it is the one open: a lens landing is a document
  // appearing in the picker it is showing (see `applyRun` in /js/codemap.js).
  if (typeof codemapViewerRun === 'function') codemapViewerRun(run, seed);
}

// ── Sidebar ───────────────────────────────────────────────────────────────
function dotClass(status) {
  if (status === 'running') return 'running';
  if (status === 'stopped') return 'stopped';
  return 'error';
}

function workspaceBasename(p) {
  const parts = p.split(/[\\/]+/).filter(Boolean);
  return parts.length ? parts[parts.length - 1] : p;
}

// Stable hash → hue, so the same workspace path always gets the same accent
// color across renders/sessions without needing a fixed palette table.
function workspaceGroupColor(key) {
  let hash = 0;
  for (let i = 0; i < key.length; i++) hash = (hash * 31 + key.charCodeAt(i)) >>> 0;
  return `hsl(${hash % 360}, 55%, 62%)`;
}

// Chat sandboxes each get their own throwaway workspace, so path grouping can
// never bring them together; they group on the API's `chat` flag instead,
// under a sentinel key no real path can collide with, and keep a fixed accent
// (they're one recognisable kind, not one folder among many).
const CHAT_GROUP = '\u0000chat';
const CHAT_GROUP_COLOR = 'hsl(265, 60%, 68%)';

// The card the ungrouped share: no workspace, so no hue, a dark one.
const OTHER_GROUP = '\u0000other';

function groupKeyOf(s) {
  if (s.chat) return CHAT_GROUP;
  return s.workspace || null;
}

function groupColorOf(key) {
  return key === CHAT_GROUP ? CHAT_GROUP_COLOR : workspaceGroupColor(key);
}

// Reorders sandboxes into three tiers: the chat group first (it always forms,
// even with a single chat sandbox, and always sorts to the very top so it's
// never buried under older workspaces), then every other group (sorted by its
// label), and finally ungrouped sandboxes on their own. Grouped sandboxes never
// interleave with ungrouped ones this way: all the group cards sit together as
// one block, with any singles trailing after rather than wedged between them.
//
// Within a group, and among the ungrouped, the sandboxes on screen come first,
// in pane order (P1 before P2), then the rest by name: the rows a person is
// working in stay at the top of where they belong, not wherever the alphabet
// puts them.
function orderForGrouping(list, groupCounts) {
  const keyOf = s => {
    const k = groupKeyOf(s);
    if (k === CHAT_GROUP) return k;
    return (k && groupCounts.get(k) > 1) ? k : null;
  };
  const tierOf = s => {
    const k = keyOf(s);
    if (k === CHAT_GROUP) return 0;
    if (k) return 1;
    return 2;
  };
  const groupLabel = s => {
    const k = keyOf(s);
    return k && k !== CHAT_GROUP ? workspaceBasename(k).toLowerCase() : '';
  };
  const visible = panes.slice(0, paneCount);
  const paneOf = s => {
    const i = visible.findIndex(p => p.sandbox === s.name);
    return i < 0 ? Infinity : i;
  };
  return list.slice().sort((a, b) =>
    tierOf(a) - tierOf(b)
    || groupLabel(a).localeCompare(groupLabel(b))
    // Same group from here: two different workspaces with one basename stay
    // apart, their rows not shuffled together by pane order.
    || (keyOf(a) || '').localeCompare(keyOf(b) || '')
    || (paneOf(a) === paneOf(b) ? 0 : paneOf(a) < paneOf(b) ? -1 : 1)
    || a.name.toLowerCase().localeCompare(b.name.toLowerCase())
    || a.name.localeCompare(b.name));
}

// ── sbx 0.56 and 0.57: kits that wait for a recreation, unusable sandboxes ──
// A row may carry `kits_pending` (kits its configuration names that are not
// applied: sbx can no longer add a kit to a sandbox that exists, so they need
// a recreation) and `unusable` with `unusable_why` (sbx lists the sandbox as
// unusable). Every name and sentence is the daemon's data, drawn as text.
// BEGIN sbx-057 rows rules
// What a recreation does and loses: the daemon thread's paragraph, kept in
// this one place.
const RECREATE_LOSS = 'Recreating removes the sandbox and creates it again under the same name from what sbxw recorded: its workspace, its configuration and kits, the folders mounted beside the workspace, its agent, and the Remote Control and Chrome choices. The workspace folder is on your machine and is not touched. Everything else inside the sandbox is lost: installed packages, files outside the workspace and the mounted folders, the agent\'s conversations and its sign-in, running processes. Volumes stay with the name and are attached again. A snapshot, if you ask for one, is a template kept for you: nothing is restored from it.';
// The line over the list of kits: they are read from the last bring-up.
const KITS_PENDING_LINE = 'Kits your configuration names that are not in this sandbox, as of its last bring-up.';
function recreateLoss() { return RECREATE_LOSS; }

// The kits a row waits for. A chat sandbox is never recreated from here.
function kitsPending(s) {
  return s && !s.chat && Array.isArray(s.kits_pending)
    ? s.kits_pending.filter(k => typeof k === 'string' && k) : [];
}

function recreateKitsButton(s) {
  const kits = kitsPending(s);
  if (!kits.length) return '';
  return `<button class="icon-btn recreate-kits-btn" data-action="recreate-kits" data-name="${escHtml(s.name)}" title="Recreate with kits: ${escHtml(kits.join(', '))} ${kits.length > 1 ? 'are' : 'is'} in its configuration and not applied" aria-label="Recreate with kits">⟲+</button>`;
}

// sbx saves no template of a Codex sandbox: the option is not drawn for one.
function recreateCanSnapshot(s) {
  return !!s && String(s.agent ?? '').toLowerCase() !== 'codex';
}

function recreateKitsDialogHtml(name, kits, loss, canSave) {
  return `
      <div class="modal-head">
        <h2 class="modal-title" id="recreate-kits-title">Recreate with kits</h2>
        <button class="modal-close" data-answer="no" aria-label="Close">✕</button>
      </div>
      <div class="modal-body">
        <p class="modal-text">
          Recreate <strong class="modal-name"><bdi>${escHtml(name)}</bdi></strong> with its kits?
          sbx adds no kit to a sandbox that exists.
        </p>
        <p class="repo-note">${escHtml(KITS_PENDING_LINE)}</p>
        <ul class="recreate-kits-list">
          ${kits.map(k => `<li><bdi>${escHtml(k)}</bdi></li>`).join('')}
        </ul>
        <p class="recreate-kits-loss">${escHtml(loss)}</p>
        ${canSave ? `<label class="recreate-kits-save"><input type="checkbox" data-field="save"> Save a template first</label>
        <input class="field-input" data-field="tag" type="text" spellcheck="false" disabled
               placeholder="me/base:1" aria-label="Template tag">
        <p class="repo-note">Saving takes a minute or more. If it fails, nothing is removed.</p>` : ''}
        <p class="modal-warn script-dialog-error" data-field="error" role="alert"></p>
      </div>
      <div class="modal-foot">
        <button class="btn-cancel" data-answer="no">Cancel</button>
        <button class="btn-danger" data-answer="yes">Recreate</button>
      </div>`;
}

// Why the dialog cannot be confirmed yet, or null.
function recreateKitsRefusal(save, tag) {
  return save && !String(tag ?? '').trim() ? 'Give the template a tag, or untick “Save a template first”' : null;
}

// The body of the recreate route: a snapshot tag only when one is asked for.
function recreateKitsBody(save, tag) {
  return save ? { snapshot: String(tag ?? '').trim() } : {};
}

function recreateWarnings(data) {
  return Array.isArray(data?.warnings) ? data.warnings.filter(w => typeof w === 'string' && w) : [];
}

// The line said once the sandbox is recreated: the template kept, if one
// was, and every warning.
function recreateDoneText(name, data) {
  const kept = typeof data?.snapshot === 'string' && data.snapshot ? `, template ${data.snapshot} saved` : '';
  const warnings = recreateWarnings(data);
  return `“${name}” recreated with its kits${kept}` + (warnings.length ? `: ⚠ ${warnings.join('; ')}` : '');
}

function unusableWhy(s) {
  return typeof s.unusable_why === 'string' && s.unusable_why.trim()
    ? s.unusable_why.trim() : 'sbx lists this sandbox as unusable.';
}

// An unusable sandbox: its name, the daemon's sentence, and the only two
// things left to do with it. Nothing that opens, starts or reaches it.
function unusableItemHtml(s, groupColor, shown) {
  return `<div class="sbx-item sbx-unusable" data-name="${escHtml(s.name)}" style="border-left-color:${groupColor || '#c9d1d9'}">
    <div class="sbx-name"><span class="sbx-name-text" title="${escHtml(s.name)}">${escHtml(shown ?? s.name)}</span></div>
    <p class="sbx-unusable-why">${escHtml(unusableWhy(s))}</p>
    <div class="sbx-unusable-actions">
      <button class="sbx-unusable-btn" data-action="save-template" data-name="${escHtml(s.name)}">Save as template</button>
      <button class="sbx-unusable-btn sbx-unusable-rm" data-action="rm" data-name="${escHtml(s.name)}">Remove</button>
    </div>
  </div>`;
}

function saveTemplateDialogHtml(name) {
  return `
      <div class="modal-head">
        <h2 class="modal-title" id="save-template-title">Save as template</h2>
        <button class="modal-close" data-answer="no" aria-label="Close">✕</button>
      </div>
      <div class="modal-body">
        <p class="modal-text">
          Save <strong class="modal-name"><bdi>${escHtml(name)}</bdi></strong> as a template, so what it holds
          can start a new sandbox.
        </p>
        <input class="field-input" data-field="tag" type="text" spellcheck="false"
               placeholder="me/base:1" aria-label="Template tag">
        <p class="repo-note">A save takes a minute or more. When sbxw cannot do it, its answer is shown here in full.</p>
        <p class="modal-warn script-dialog-error" data-field="error" role="alert"></p>
      </div>
      <div class="modal-foot">
        <button class="btn-cancel" data-answer="no">Cancel</button>
        <button class="btn-create" data-answer="yes">Save</button>
      </div>`;
}

function saveTemplateBody(name, tag) { return { sandbox: name, tag: String(tag ?? '').trim() }; }

function sandboxItemHtml(s, groupColor) {
  // Unusable for sbx: none of what follows applies. On a host that cannot be
  // reached the row stays the greyed one, since nothing can be sent there.
  if (s.unusable && !sandboxUnreachable(s)) {
    return unusableItemHtml(s, groupColor, sidebarByHost() ? sandboxShortName(s.name) : s.name);
  }
  // In multi-pane mode show which pane(s) are connected to this sandbox.
  const connPanes = panes.filter((p, i) => i < paneCount && p.sandbox === s.name);
  const paneTag = paneCount > 1 && connPanes.length
    ? connPanes.map(p => `<span class="sbx-pane-badge">P${p.index + 1}</span>`).join('')
    : '';
  const isActive = connPanes.length > 0;
  // In no pane: a + at the row's top right opens it in an empty pane, or in
  // a new one, leaving the focused pane's sandbox where it is.
  const addTag = !isActive && !sandboxUnreachable(s)
    ? `<button class="sbx-pane-add" data-action="open-pane" data-name="${escHtml(s.name)}" title="Open in an empty pane, or in a new one" aria-label="Open ${escHtml(s.name)} in another pane">+</button>`
    : '';
  // The sandbox in the focused pane (the one being worked on) keeps its
  // row's buttons out without a hover (see "Row actions, on demand"), and is
  // highlighted in that pane's colour (applyFocusHighlight sets the colour).
  const isFocused = focusHighlight(panes.slice(0, paneCount), focusedPane).row === s.name;
  const isRunning = s.status === 'running';
  const readyDot = readySandboxes.has(s.name) ? '<span class="sbx-ready-dot" title="Ready"></span>' : '';
  // A map being written is the one thing an agent does *for* a sandbox that
  // its own liseret cannot speak for: the session doing it is not the one in
  // the pane, and there is no pane to light up.
  const mapRun = codemapRun(s.name);
  const mapBadge = mapRun?.phase === 'writing'
    ? `<span class="sbx-map-badge" title="Writing the ${codemapWhat(mapRun)} in a background session">`
      + `${isLensRun(mapRun) ? 'lens' : 'map'}…</span>`
    : '';
  // On a host that cannot be reached: the status is the last one seen, and
  // every action would only come back 503, so they are off and say why.
  const down = sandboxUnreachable(s);
  const dupBtn = `<button class="icon-btn dup-btn" data-action="duplicate" data-name="${escHtml(s.name)}" title="Duplicate (new sandbox, same workspace)">⧉</button>`
    // Made by an sbx older than 0.51: it runs, but takes no kit until recreated.
    + (s.kits_waiting ? `<button class="icon-btn approve-btn" data-action="kit-add" data-name="${escHtml(s.name)}" title="${s.kits_waiting} kit${s.kits_waiting > 1 ? 's' : ''} waiting for your approval: answer sbx's prompt in a pane">✓</button>` : '')
    + (s.old_sbx && !s.chat ? `<button class="icon-btn recreate-btn" data-action="recreate" data-name="${escHtml(s.name)}" title="Recreate with this sbx">⟲</button>` : '')
    + recreateKitsButton(s);
  const actions = down
    ? ['▶', '⇌', '⧉', '✕'].map(icon =>
        `<button class="icon-btn" disabled title="${escHtml(down)}">${icon}</button>`).join('')
    : isRunning
    ? `<button class="icon-btn stop-btn" data-action="stop" data-name="${escHtml(s.name)}" title="Stop">■</button>
       <button class="icon-btn restart-btn" data-action="restart" data-name="${escHtml(s.name)}" title="Reload">↺</button>
       <button class="icon-btn ports-btn" data-action="ports" data-name="${escHtml(s.name)}" title="Ports &amp; network policy">⇌</button>
       <button class="icon-btn browser-btn" data-action="browser" data-name="${escHtml(s.name)}" title="Browser: the sandbox's own Chromium, live" aria-label="Browser"><svg width="13" height="13" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" aria-hidden="true"><circle cx="8" cy="8" r="6.3"/><path d="M1.7 8h12.6M8 1.7c2.2 2 2.2 10.600 0 12.6M8 1.7c-2.2 2-2.2 10.600 0 12.6"/></svg></button>
       ${dupBtn}
       <button class="icon-btn rm-btn" data-action="rm" data-name="${escHtml(s.name)}" title="Remove permanently">✕</button>`
    : `<button class="icon-btn connect-btn" data-action="connect" data-name="${escHtml(s.name)}" title="Connect">▶</button>
       <button class="icon-btn ports-btn" data-action="ports" data-name="${escHtml(s.name)}" title="Ports &amp; network policy">⇌</button>
       ${dupBtn}
       <button class="icon-btn rm-btn" data-action="rm" data-name="${escHtml(s.name)}" title="Remove permanently">✕</button>`;
  // Active state is on border-right and the group colour on border-left, so
  // a row can carry both. Ungrouped rows still get a left border, just a
  // neutral grey (the same one buttons use), so the sidebar's left edge
  // reads consistently whether or not a row belongs to a group.
  const borderStyle = ` style="border-left-color:${groupColor || '#c9d1d9'}"`;
  // From `sbx ls --format json` (0.48): how old the sandbox is.
  const age = timeAgo(s.created_at);
  const ageTag = age
    ? `<span class="sbx-age" title="Created ${escHtml(new Date(s.created_at).toLocaleString())}">${escHtml(age.replace(' ago', ''))}</span>`
    : '';
  // Exceptions, one quiet mark each, beside the age. Only what waits on the
  // person takes colour: sbx's pending requests. "Made by an older sbx" is a
  // ring, worded in its tooltip, and gives way to ⟲ among the row's actions.
  const flagTag = s.approvals
    ? `<button class="sbx-flag" data-action="approvals" data-name="${escHtml(s.name)}" title="sbx is waiting for you to decide ${s.approvals} request${s.approvals > 1 ? 's' : ''}: a host no rule allows, a kit's port">⚑ ${s.approvals}</button>`
    : '';
  const oldTag = s.old_sbx
    ? '<span class="sbx-old-mark" title="Made by an sbx older than 0.51: it runs, but takes no kit until recreated (⟲ in its actions)" aria-label="made by an older sbx"></span>'
    : '';
  // Every built-in sandbox is Claude; the word earns its place only when not.
  // Its label when the row has one ("Codex"), else sbx's word; data, escaped.
  const agentTag = s.agent && s.agent !== 'claude'
    ? `<span class="sbx-agent">${escHtml(typeof s.agent_label === 'string' && s.agent_label ? s.agent_label : s.agent)}</span>` : '';
  // Under its host's header the `host~` prefix says nothing the header does not.
  const shown = sidebarByHost() ? sandboxShortName(s.name) : s.name;
  // Its agent's last turn ended on a usage limit or another API error: said
  // in place of "running", until its next turn (agentStops, from the daemon's
  // session events). The reason is the agent's text: escaped, in the tooltip.
  const stop = isRunning && typeof agentStops !== 'undefined' ? agentStops.get(`${s.name}::claude`) : null;
  const stopText = stop ? agentStopText(stop, agentClock) : '';
  const status = down
    ? `<span class="sbx-status sbx-unreachable-note" title="${escHtml(down)}">unreachable since ${escHtml(hostClock(s.unreachable_since))}</span>`
    : stopText
    ? `<span class="sbx-status sbx-stop-note" title="${escHtml(agentStopTitle(stop, agentClock))}">${escHtml(stopText)}</span>`
    : `<span class="sbx-status">${escHtml(s.status)}</span>`;
  return `<div class="sbx-item${isActive ? ' active' : ''}${isFocused ? ' focused' : ''}${down ? ' unreachable' : ''}" data-name="${escHtml(s.name)}"${borderStyle}>
    <div class="sbx-name"><span class="sbx-name-text" title="${escHtml(s.name)}">${escHtml(shown)}</span><span class="sbx-name-state"><span class="dot ${dotClass(s.status)}" title="${escHtml(s.status)}"></span>${flagTag}</span>${paneTag}${readyDot}${mapBadge}${addTag}</div>
    <div class="sbx-meta">
      <span class="dot ${dotClass(s.status)}"></span>
      ${status}
      ${agentTag}
      <span class="sbx-marks">${flagTag}${oldTag}${ageTag}</span>
      <div class="sbx-actions">${actions}</div>
    </div>
    <div class="sbx-sessions" data-sandbox="${escHtml(s.name)}" hidden></div>
  </div>`;
}
// END sbx-057 rows rules

function renderSidebar() {
  // With remote hosts registered the list is one section per host, `local`
  // first (see /js/hosts.js); without, it is the one list it always was.
  if (sidebarByHost()) {
    listEl.innerHTML = renderHostSections();
    applyAgentStates();
    applyFocusHighlight();
    return;
  }
  if (!sandboxes.length) {
    // Nothing in the list *while a bring-up is running* is not the ambiguous
    // case below; it is the expected one, and the corner card already says
    // what is happening. Offering the "can't see my sandboxes" help here would
    // send someone troubleshooting a machine that is working.
    if (pendingCreations.size) {
      listEl.innerHTML = `<div class="sbx-empty">
        <div class="sbx-empty-msg">Creating your first sandbox…</div>
      </div>`;
      return;
    }
    // An empty list is otherwise ambiguous: you own no sandboxes, or `sbx`
    // can't see the ones you do. The second case is the common one and is fixed
    // on the host, so point at the help dialog that spells out how
    // (/js/help.js).
    listEl.innerHTML = `<div class="sbx-empty">
      <div class="sbx-empty-msg">No sandboxes</div>
      <button class="sbx-empty-help" data-help-open type="button">Expected some? →</button>
    </div>`;
    return;
  }

  listEl.innerHTML = groupedHtml(sandboxes);
  // The rows above were just rebuilt from a string and carry no agent classes;
  // repaint them from the live session state rather than baking it into the
  // HTML, so an event arriving between two renders still lands.
  applyAgentStates();
  // And the focused pane's colour on its row, from the same one record.
  applyFocusHighlight();
}

// The workspace and chat cards for `list`: the whole sidebar on one machine,
// one host's section with remote hosts.
function groupedHtml(list) {
  // Only sandboxes sharing a group key with at least one other (an identical
  // workspace path, or being a chat sandbox) get grouped. The lone ones on a
  // unique workspace share the dark "Other" card at the bottom.
  const groupCounts = new Map();
  list.forEach(s => {
    const k = groupKeyOf(s);
    if (k) groupCounts.set(k, (groupCounts.get(k) || 0) + 1);
  });
  const ordered = orderForGrouping(list, groupCounts);

  let html = '';
  let openGroup = null;
  ordered.forEach(s => {
    const key = groupKeyOf(s);
    const groupKey = (key === CHAT_GROUP || (key && groupCounts.get(key) > 1)) ? key : null;
    // The ungrouped sit in a card of their own too, a dark one, so every row
    // has the same inset and the coloured left borders line up down the list.
    const cardKey = groupKey ?? OTHER_GROUP;
    if (cardKey !== openGroup) {
      if (openGroup !== null) html += '</div>';
      const isChat = cardKey === CHAT_GROUP;
      const isOther = cardKey === OTHER_GROUP;
      const title = isChat ? 'Chat sandboxes, each on its own empty workspace'
        : isOther ? 'Sandboxes whose workspace no other sandbox shares' : cardKey;
      const label = isChat ? 'Chats' : isOther ? 'Other' : workspaceBasename(cardKey);
      const icon = isChat ? ICON.chat : isOther ? '' : ICON.folder;
      const cls = isChat ? ' sbx-group-chat' : isOther ? ' sbx-group-other' : '';
      const color = isOther ? '' : ` style="--group-color:${groupColorOf(cardKey)}"`;
      html += `<div class="sbx-group${cls}"${color}>
        <div class="sbx-group-label" title="${escHtml(title)}">
          ${isOther ? '' : '<span class="sbx-group-dot"></span>'}${icon}${escHtml(label)}
        </div>`;
      openGroup = cardKey;
    }
    html += sandboxItemHtml(s, groupKey ? groupColorOf(groupKey) : null);
  });
  if (openGroup !== null) html += '</div>';
  return html;
}

// Clicking a sandbox item (not a button) connects it to the focused pane.
listEl.addEventListener('click', e => {
  // The fold under a row opens or closes its sessions, and connects nothing.
  const fold = e.target.closest('.sbx-sessions-toggle');
  if (fold) { setSessionsOpen(fold.dataset.sandbox, !sessionsOpen(fold.dataset.sandbox)); return; }
  // A session row reaches that session (shown and focused), not its sandbox.
  const threadRow = e.target.closest('.sbx-thread');
  // Wherever it lands is the focused pane after, and is marked.
  if (threadRow) { reachSession(threadRow.dataset.sandbox, threadRow.dataset.thread || null); flashPane(focusedPane); return; }
  const btn = e.target.closest('button[data-action]');
  const item = e.target.closest('.sbx-item');
  if (!item) return;
  const name = item.dataset.name;
  // Any interaction with a just-finished sandbox counts as "seen".
  if (readySandboxes.delete(name)) renderSidebar();
  const down = sandboxUnreachable(sandboxes.find(x => x.name === name));
  if (down) { showToast(down, 'error'); return; }
  // An unusable sandbox takes its two buttons and nothing else: a click on
  // the row connects no pane to it.
  if (sandboxes.find(x => x.name === name)?.unusable) {
    if (btn) e.stopPropagation();
    if (btn?.dataset.action === 'save-template') openSaveTemplateDialog(name);
    if (btn?.dataset.action === 'rm') openRmModal(name);
    return;
  }
  if (btn) {
    e.stopPropagation();
    const action = btn.dataset.action;
    if (action === 'stop')    stopSandbox(name);
    if (action === 'restart') restartSandbox(name);
    if (action === 'connect') connectPane(focusedPane, name, 'claude');
    if (action === 'open-pane') openInSparePane(name);
    if (action === 'rm')        openRmModal(name);
    if (action === 'ports')     openPortsModal(name);
    if (action === 'browser')   openBrowserPanel(name);
    if (action === 'duplicate') openDupModal(name);
    if (action === 'recreate')  recreateSandbox(name);
    if (action === 'recreate-kits') openRecreateKitsDialog(name);
    if (action === 'approvals') openApprovalsModal(name);
    // One kit per pane: sbx asks, the person answers; the next ✓ takes the next.
    if (action === 'kit-add')   connectPane(focusedPane, name, 'kit-add');
  } else {
    // Already in another pane: that pane is focused and marked, nothing is
    // opened (connectPane would refuse the duplicate). Otherwise the focused
    // pane takes it, as before, and is the one marked.
    const to = rowClickTarget(panes.slice(0, paneCount), focusedPane, name);
    if (to.connect) connectPane(focusedPane, name);
    else setFocusedPane(to.pane);
    flashPane(to.pane);
  }
});

// The + of a row that is in no pane: the first empty pane on screen takes
// the sandbox, or one more pane is added for it. With no room left for
// another pane, nothing is replaced: the person chooses what to give up.
function openInSparePane(name) {
  let idx = panes.findIndex((p, i) => i < paneCount && !p.sandbox);
  if (idx < 0) {
    if (paneCount >= computeMaxPanes()) {
      showToast('No room for another pane here: close one, or click the row to use the focused pane', 'error');
      return;
    }
    setLayout(paneCount + 1);
    idx = paneCount - 1;
  }
  setFocusedPane(idx);
  connectPane(idx, name);
}

// ── API calls ─────────────────────────────────────────────────────────────
// A bring-up the daemon refused because its sbxw.toml asks for host access
// the person has not approved for that file (a mount, a host file, a kit, a
// network host, a host command, a listener…) answers with `consent`: the
// file and the lines. They are shown as text; Allow sends exactly those lines
// back, so an edit made in between is a new line and is asked about again.
// Resolves to the lines approved, or null when the person said no.
function askHostAccess(consent) {
  const grants = Array.isArray(consent.grants) ? consent.grants.map(String) : [];
  const dlg = document.createElement('dialog');
  dlg.className = 'modal';
  dlg.style.width = '520px';
  dlg.setAttribute('aria-labelledby', 'grants-modal-title');
  dlg.setAttribute('closedby', 'any');
  dlg.innerHTML = `
      <div class="modal-head">
        <h2 class="modal-title" id="grants-modal-title">Allow host access?</h2>
        <button class="modal-close" data-answer="no" aria-label="Close">✕</button>
      </div>
      <div class="modal-body">
        <p style="margin:0 0 8px;color:#c9d1d9;font-size:13px;">
          <bdi style="color:#e6edf3">${escHtml(consent.config || 'sbxw.toml')}</bdi> asks for host access you have not approved yet:
        </p>
        <ul style="margin:0 0 8px;padding-left:18px;color:#e6edf3;font-size:12px;font-family:monospace;word-break:break-all;">
          ${grants.map(g => `<li>${escHtml(g)}</li>`).join('')}
        </ul>
        <p style="margin:0;color:#f85149;font-size:11px;">
          This file can be edited from inside a sandbox. Allow only what you expect.
          <code>sbxw config grants --revoke</code> forgets the approval.
        </p>
      </div>
      <div class="modal-foot">
        <button class="btn-cancel" data-answer="no">Cancel</button>
        <button class="btn-create" data-answer="yes">Allow</button>
      </div>`;
  document.body.appendChild(dlg);
  dlg.showModal();
  dlg.querySelector('[data-answer="no"].btn-cancel').focus();
  return new Promise(resolve => {
    const done = yes => {
      // Closed before it is removed: closing is what hands focus back.
      if (dlg.open) dlg.close();
      dlg.remove();
      resolve(yes ? grants : null);
    };
    // Escape and the backdrop answer no. Escape reaches the top dialog only,
    // so a dialog under this one stays open.
    wireModal(dlg, () => done(false));
    dlg.addEventListener('click', e => {
      const b = e.target.closest('[data-answer]');
      if (b) done(b.dataset.answer === 'yes');
    });
  });
}

// POST a bring-up (create, chat), asking about host access when the daemon
// refuses for want of it and sending it again with the approved lines. A
// "no" answers `{ ok: false, declined: true }`.
async function postBringUp(url, body) {
  let approved = [];
  for (;;) {
    const data = await postJson(url, { ...body, approved });
    const grants = data && !data.ok && data.consent && Array.isArray(data.consent.grants) ? data.consent.grants : null;
    // The same lines refused twice: not a question any more, an error.
    if (!grants || JSON.stringify(grants) === JSON.stringify(approved)) return data;
    const yes = await askHostAccess(data.consent);
    if (!yes) return { ok: false, declined: true, error: 'host access not approved' };
    approved = yes;
  }
}

// Remove a sandbox an older sbx made and create it again from what sbxw
// recorded. Its workspace is a host folder and survives; nothing else does.
async function recreateSandbox(name) {
  if (!confirm(`Recreate “${name}” with this sbx?\n\nIts workspace folder is kept. Everything else in the sandbox (files outside the workspace, installed packages, unpushed commits in other folders, its thread records) is lost.`)) return;
  const data = await runRecreate(name, {});
  const warnings = Array.isArray(data.warnings) ? data.warnings : [];
  if (data.ok) showToast(warnings.length ? `“${name}” recreated: ⚠ ${warnings[warnings.length - 1]}` : `“${name}” recreated`, warnings.length ? 'error' : 'ok');
  else showToast(`Could not recreate “${name}”: ${data.error || 'unknown error'}`, 'error');
}

// The recreate route, for the button above and for "Recreate with kits".
// `body` is empty, or `{ snapshot: tag }`: the daemon saves a template first
// and removes nothing when that fails. Answers the daemon's reply, or
// `{ ok: false, error }` when none came.
async function runRecreate(name, body) {
  addPendingSandbox(name);
  try {
    const data = await postJson(`/api/sandboxes/${encodeURIComponent(name)}/recreate`, body);
    await loadSandboxes();
    return data && typeof data === 'object' ? data : { ok: false, error: 'unknown error' };
  } catch (_) {
    return { ok: false, error: 'network error' };
  } finally {
    removePendingSandbox(name);
  }
}

// A dialog built in script (as askHostAccess is): shown, and removed once
// closed. Escape, the backdrop and every `data-answer="no"` close it;
// `onYes(dlg, close)` runs on `data-answer="yes"` and closes it when done.
function scriptDialog(html, labelId, width, onYes) {
  const dlg = document.createElement('dialog');
  dlg.className = 'modal';
  dlg.style.width = width;
  dlg.setAttribute('aria-labelledby', labelId);
  dlg.setAttribute('closedby', 'any');
  dlg.innerHTML = html;
  document.body.appendChild(dlg);
  const close = () => { if (dlg.open) dlg.close(); dlg.remove(); };
  wireModal(dlg, close);
  dlg.addEventListener('click', e => {
    const b = e.target.closest('[data-answer]');
    if (!b) return;
    if (b.dataset.answer === 'yes') onYes(dlg, close); else close();
  });
  dlg.showModal();
  return dlg;
}

// "Recreate with kits": the kits that wait, what is lost, an optional
// template saved first, then the recreate route.
function openRecreateKitsDialog(name) {
  const row = sandboxes.find(x => x.name === name);
  const kits = kitsPending(row);
  if (!kits.length) return;
  const dlg = scriptDialog(recreateKitsDialogHtml(name, kits, recreateLoss(), recreateCanSnapshot(row)), 'recreate-kits-title', '520px', async (d, close) => {
    const asked = !!save?.checked;
    const refusal = recreateKitsRefusal(asked, tag?.value);
    if (refusal) { error.textContent = refusal; tag.focus(); return; }
    error.textContent = '';
    yes.disabled = true;
    yes.textContent = asked ? 'Saving the template…' : 'Recreating…';
    const data = await runRecreate(name, recreateKitsBody(asked, tag?.value));
    yes.disabled = false;
    yes.textContent = 'Recreate';
    // A refusal (a snapshot that could not be saved removes nothing) is the
    // daemon's sentence, shown whole; the dialog stays for another try.
    if (!data.ok) {
      const why = data.error || 'Could not recreate it';
      // Closed while the daemon worked: the sentence still has to be seen.
      if (d.isConnected) error.textContent = why; else showToast(`“${name}”: ${why}`, 'error');
      return;
    }
    close();
    showToast(recreateDoneText(name, data), recreateWarnings(data).length ? 'error' : 'ok');
  });
  const save = dlg.querySelector('[data-field="save"]');
  const tag = dlg.querySelector('[data-field="tag"]');
  const error = dlg.querySelector('[data-field="error"]');
  const yes = dlg.querySelector('[data-answer="yes"]');
  save?.addEventListener('change', () => {
    tag.disabled = !save.checked;
    error.textContent = '';
    if (save.checked) tag.focus();
  });
  tag?.addEventListener('keydown', e => { if (isEnterKey(e)) yes.click(); });
  dlg.querySelector('.btn-cancel').focus();
}

// "Save as template" of an unusable row: the Templates dialog's save, for
// this one sandbox. The dialog stays open while the daemon saves.
function openSaveTemplateDialog(name) {
  const dlg = scriptDialog(saveTemplateDialogHtml(name), 'save-template-title', '420px', async (d, close) => {
    const body = saveTemplateBody(name, tag.value);
    if (!body.tag) { error.textContent = 'Give the template a tag'; tag.focus(); return; }
    error.textContent = '';
    yes.disabled = true;
    yes.textContent = 'Saving…';
    const r = await postJsonOrError('/api/templates/save', body);
    yes.disabled = false;
    yes.textContent = 'Save';
    if (!r.ok) {
      const why = r.error || 'Could not save it';
      if (d.isConnected) error.textContent = why; else showToast(`“${name}”: ${why}`, 'error');
      return;
    }
    close();
    showToast(r.warnings?.length ? `Saved ${body.tag}: ${r.warnings.join('; ')}` : `Saved ${name} as ${body.tag}`);
  });
  const tag = dlg.querySelector('[data-field="tag"]');
  const error = dlg.querySelector('[data-field="error"]');
  const yes = dlg.querySelector('[data-answer="yes"]');
  tag.addEventListener('keydown', e => { if (isEnterKey(e)) yes.click(); });
  tag.focus();
}

async function loadSandboxes() {
  try {
    const res = await fetch('/api/sandboxes');
    sandboxes = await res.json();
    // The hosts' headers (link, latency) are read with the list they head.
    await loadRemoteHosts();
    renderSidebar();
    sandboxes.filter(s => s.status === 'running' && !s.unreachable_since).forEach(s => refreshThreadList(s.name));
  } catch (_) {}
}

// A sandbox that should be running and is not listed so yet. The list is
// read when a pane's socket opens, which is before `sbx run` has started a
// stopped sandbox: read once, the row would say "stopped" (and offer
// Connect, not Stop, Ports or the browser) for as long as nothing else
// reloaded the list. So it is read again, a few times and further apart,
// until the sandbox shows as running.
const RUNNING_RECHECK_MS = [1500, 3000, 6000, 12000, 24000];
const runningRechecks = new Map(); // name → timer
function expectRunning(name) {
  if (!name || runningRechecks.has(name)) return;
  const listed = () => sandboxes.find(x => x.name === name);
  const step = i => {
    const s = listed();
    if (!s || s.status === 'running' || i >= RUNNING_RECHECK_MS.length) { runningRechecks.delete(name); return; }
    runningRechecks.set(name, setTimeout(async () => { await loadSandboxes(); step(i + 1); }, RUNNING_RECHECK_MS[i]));
  };
  runningRechecks.set(name, 0);
  step(0);
}

async function stopSandbox(name) {
  const s = sandboxes.find(x => x.name === name);
  if (s) s.status = 'stopping…';
  renderSidebar();
  panes.forEach(p => { if (p.sandbox === name && p.ws) { try { p.ws.close(); } catch(_){} } });
  await fetch(`/api/sandboxes/${encodeURIComponent(name)}/stop`, { method: 'POST' });
  setTimeout(loadSandboxes, 1200);
}

async function restartSandbox(name) {
  await stopSandbox(name);
  setTimeout(() => {
    panes.forEach((p, i) => { if (i < paneCount && p.sandbox === name) connectPane(i, name, 'claude'); });
  }, 1600);
}

// ── Buttons ───────────────────────────────────────────────────────────────
document.getElementById('btn-refresh').addEventListener('click', loadSandboxes);

// Pane-count popover: toggled by its trigger button, closed on an outside
// click, an Escape press, or once a count is picked (see renderLayoutSwitch).
// The trigger stops its click, so the colour picker beside it (whose outside
// click would close it) is closed here instead: one popover at a time.
document.getElementById('layout-switch-btn').addEventListener('click', e => {
  e.stopPropagation();
  closeTermColorPanel();
  const panel = document.getElementById('layout-switch-panel');
  const trigger = document.getElementById('layout-switch-btn');
  const willOpen = panel.hidden;
  panel.hidden = !willOpen;
  trigger.classList.toggle('open', willOpen);
  trigger.setAttribute('aria-expanded', String(willOpen));
});
document.addEventListener('click', e => {
  if (!document.getElementById('layout-switch').contains(e.target)) closeLayoutSwitchPanel();
});
document.addEventListener('keydown', e => {
  if (e.key === 'Escape') closeLayoutSwitchPanel();
});

let resizeDebounce = null;
window.addEventListener('resize', () => {
  panes.slice(0, paneCount).forEach(p => { p.fit.fit(); sendPaneResize(p); });
  clearTimeout(resizeDebounce);
  resizeDebounce = setTimeout(updateLayoutSwitch, 150);
});

// ── Copy: Cmd+C (macOS) or Ctrl+Shift+C: copies focused pane's selection ─
document.addEventListener('keydown', e => {
  const isCopy = (e.metaKey && !e.altKey && e.key === 'c') ||
                 (e.ctrlKey && e.shiftKey && e.key === 'C');
  if (!isCopy) return;
  const fp = panes[focusedPane];
  if (!fp) return;
  const sel = fp.term.getSelection() || fp.getLastSelection() || window.getSelection()?.toString() || '';
  if (!sel) return;
  e.preventDefault();
  e.stopImmediatePropagation();
  if (!navigator.clipboard) {
    showToast('Clipboard unavailable: needs HTTPS or localhost', 'error');
    fp.term.focus();
    return;
  }
  navigator.clipboard.writeText(sel)
    .then(() => showToast('Copied', 'ok'))
    .catch(() => showToast('Copy failed', 'error'))
    .finally(() => fp.term.focus());
}, true);

// ── Paste image → upload to focused pane's sandbox ────────────────────────
async function uploadPastedImage(file, pane) {
  if (!pane.sandbox || !pane.ws || pane.ws.readyState !== WebSocket.OPEN) {
    showToast('No sandbox attached; connect one first', 'error');
    return;
  }
  showToast('Uploading image…', 'progress');
  try {
    const res = await fetch(
      `/api/sandboxes/${encodeURIComponent(pane.sandbox)}/paste-image`,
      { method: 'POST', headers: { 'Content-Type': file.type || 'image/png' }, body: file }
    );
    const data = await res.json();
    if (data.ok && data.path) {
      pane.ws.send(new TextEncoder().encode(data.path + ' '));
      pane.term.focus();
      showToast('Attached: ' + data.path, 'ok');
    } else {
      showToast('Upload failed: ' + (data.error || 'unknown error'), 'error');
    }
  } catch (_) {
    showToast('Upload error: is the sandbox running?', 'error');
  }
}

document.addEventListener('paste', e => {
  const items = (e.clipboardData && e.clipboardData.items) || [];
  let file = null;
  for (const it of items) {
    if (it.kind === 'file' && it.type.startsWith('image/')) { file = it.getAsFile(); break; }
  }
  if (!file) return;
  e.preventDefault();
  e.stopPropagation();
  uploadPastedImage(file, panes[focusedPane] || panes[0]);
}, true);
