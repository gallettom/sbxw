// ── Browser side panel ────────────────────────────────────────────────────
// The chat beside the app being tested. The sbxw extension opens Chrome's side
// panel next to the app's tab and frames this page in it (`/sidepanel`); the
// app stays in its own top-level tab, so HTTPS, its real hostname, its cookies
// and its SSO all keep working.
//
// The extension is a thin shell: it tells this page which URL its tab shows,
// takes screenshots, reloads the tab and brings the sbxw tab forward, all over
// `postMessage`. Everything else happens here, same-origin with the daemon:
//
//   * `GET /api/embed/resolve` turns the tab's URL into the sandbox serving it
//     (a hand-made pairing, else the published ports; see src/embed.rs);
//     with no single answer the developer picks one, and the pick becomes a
//     pairing (`POST /api/embed/pairings`);
//   * messages go to that sandbox's main agent, or one of its open threads,
//     through `POST /api/chat/push`, prefixed with the page's URL;
//   * `/api/events` (the island's feed, which does not count as a tab of the
//     web UI) says what the agent is doing, and the turn's reply;
//   * when that agent calls `ask_user_for_screenshot`, the panel shows the
//     request with a one-click "send a screenshot of this tab", or answers it
//     itself once the person has turned that on (see "Screenshots Claude asks
//     for" below), so the agent can look at its own change.
//
// The transcript is chat-core.js's, on the chat dock's styles. Opened outside
// the extension the page still works for a `?url=` given by hand, minus the
// screenshot and the reload.

const SP_STORE = 'sbxw-sidepanel';
const SP_AUTORELOAD = 'sbxw-sidepanel-autoreload';
const SP_AUTOSHOT = 'sbxw-sidepanel-autoshot';
const SP_CAPTURE_TIMEOUT_MS = 8000;
// Same numbers and rule as relay.js's `relayShrink`: a screenshot is read for
// its layout, and the relay refuses one past `MAX_SHOT_B64`.
const SP_SHOT_MAX_EDGE = 1600;
const SP_SHOT_MAX_B64 = 6 * 1024 * 1024;
// A request older than this was opened before anyone could have meant this
// tab; it is left to the popup in sbxw.
const SP_SHOT_FRESH_MS = 30 * 60 * 1000;
// With automatic answers on, at most one per sandbox in this window; the
// requests after it wait for a click like any other.
const SP_AUTOSHOT_GAP_MS = 10 * 1000;
const spFramed = window.parent !== window;

// Line icons, drawn in the text colour so hover and disabled states follow it.
const SP_ICON = {
  camera: '<svg viewBox="0 0 16 16" width="16" height="16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linejoin="round" aria-hidden="true"><path d="M1.75 5.25h2.5l1.5-2h4.5l1.5 2h2.5v7.5H1.75z"/><circle cx="8" cy="8.75" r="2.4"/></svg>',
  clip: '<svg viewBox="0 0 16 16" width="16" height="16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="m13.2 7.6-4.9 4.9a3 3 0 0 1-4.2-4.2l5.2-5.2a2 2 0 0 1 2.8 2.8L6.9 11.1a1 1 0 0 1-1.4-1.4l4.6-4.6"/></svg>',
  send: '<svg viewBox="0 0 16 16" width="16" height="16" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M8 13.25V2.75M3.5 7.25 8 2.75l4.5 4.5"/></svg>',
  reload: '<svg viewBox="0 0 16 16" width="16" height="16" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M13.25 8A5.25 5.25 0 1 1 11.7 4.3"/><path d="M13.25 2.25v3.5h-3.5"/></svg>',
  more: '<svg viewBox="0 0 16 16" width="16" height="16" fill="currentColor" aria-hidden="true"><circle cx="3.25" cy="8" r="1.35"/><circle cx="8" cy="8" r="1.35"/><circle cx="12.75" cy="8" r="1.35"/></svg>',
};

document.body.insertAdjacentHTML('afterbegin', `
<div class="sp-head" id="sp-head" hidden>
  <span class="sp-avatar" id="sp-avatar"><span class="cd-glyph" id="sp-glyph" aria-hidden="true"></span></span>
  <div class="sp-who">
    <div class="sp-row">
      <span class="sp-name" id="sp-name"></span>
      <select id="sp-target" aria-label="Who receives your messages" title="Who receives your messages"></select>
    </div>
    <span class="sp-page" id="sp-page"></span>
  </div>
  <button type="button" class="sp-icon" id="sp-reload" title="Reload the app's tab" aria-label="Reload the app's tab">${SP_ICON.reload}</button>
  <details class="sp-menu" id="sp-menu">
    <summary class="sp-icon" title="More" aria-label="More">${SP_ICON.more}</summary>
    <div class="sp-menu-body">
      <label class="sp-check"><input type="checkbox" id="sp-autoshot"><span>Send the screenshots Claude asks for without asking me (one per 10 seconds at most)</span></label>
      <label class="sp-check"><input type="checkbox" id="sp-autoreload"><span>Reload the tab after each reply</span></label>
      <hr>
      <button type="button" id="sp-open">Open the full session in sbxw</button>
      <button type="button" id="sp-change">Change sandbox</button>
    </div>
  </details>
</div>
<div class="sp-notice" id="sp-notice" hidden></div>
<div class="sp-chat" id="sp-chat" hidden>
  <div class="cd-log sp-log" id="sp-log" aria-live="polite"></div>
  <div class="sp-notice sp-asks" id="sp-asks" aria-live="polite" hidden></div>
  <p class="sp-hint" id="sp-hint" hidden></p>
  <form class="sp-composer" id="sp-composer">
    <div class="sp-shot" id="sp-shot" hidden>
      <img id="sp-shot-img" alt="">
      <span>Screenshot attached</span>
      <button type="button" class="sp-icon" id="sp-shot-drop" title="Remove the screenshot" aria-label="Remove the screenshot">✕</button>
    </div>
    <textarea id="sp-input" rows="1" placeholder="Describe what you see…" aria-label="Message"></textarea>
    <div class="sp-tools">
      <button type="button" class="sp-icon" id="sp-capture" title="Attach a screenshot of this tab" aria-label="Attach a screenshot of this tab">${SP_ICON.camera}</button>
      <span class="sp-spacer"></span>
      <button type="submit" class="sp-send" title="Send (Enter)" aria-label="Send">${SP_ICON.send}</button>
    </div>
  </form>
</div>`);

const spEl = id => document.getElementById(id);
const spLog = spEl('sp-log');
const spInput = spEl('sp-input');
const spTarget = spEl('sp-target');
const spNotice = spEl('sp-notice');
const spMenu = spEl('sp-menu');
const spGlyph = chatGlyph(spEl('sp-glyph'), spEl('sp-avatar'));

let spUrl = null;          // the tab's URL
let spResolved = null;     // last `/api/embed/resolve` answer
let spSandbox = null;      // who the chat talks to…
let spThread = null;       // …and which of its threads; null is the main agent
let spThreads = [];        // its open threads, for the picker
let spRow = null;          // its row in `GET /api/sandboxes` (agent, unsupported), or null
let spRowPending = false;  // the row is being read: the chat is not drawn yet
let spNoSaid = false;      // the hint holds the reason no field is drawn
let spPicking = false;     // the developer asked to change sandbox
let spShot = null;         // a screenshot waiting for the next message (data URL)
let spResolveSeq = 0;
let spCaptureSeq = 0;
const spCaptureWaits = new Map();
const spChats = new Map(); // "<sandbox>::<thread or ''>" → chat-core chat
const spShotsAnswered = new Set(); // relay request ids this panel has taken on
const spShotsWaiting = new Map();  // relay id → screenshot request waiting for a click
const spAutoShotLast = new Map();  // sandbox → when this panel last answered one on its own

const spKey = () => `${spSandbox}::${spThread || ''}`;
const spMode = () => (spThread ? `thread:${spThread}` : 'claude');
function spChat(key = spKey()) {
  if (!spChats.has(key)) spChats.set(key, chatNew());
  return spChats.get(key);
}

// Same rule as main.js's `threadOfSession`: the name sbxw gave the thread,
// else its worktree, never a shared plan's `team-<plan>`.
function spThreadOf(info) {
  if (info?.thread) return info.thread;
  const m = /\/\.sbxw-worktrees\/([a-z0-9-]+)(?:\/|$)/.exec(info?.cwd || '');
  return m && !/^team-p-[0-9a-f]+$/.test(m[1]) ? m[1] : null;
}

async function spJson(url, body) {
  try {
    const res = await fetch(url, body === undefined ? {} : {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(body),
    });
    // The daemon restarted (new UI token): the reloaded page says how to
    // sign in again. Once, until a call succeeds (as in util.js).
    try {
      if (res.status === 401 && !sessionStorage.getItem('sbxw-signed-out-reload')) {
        sessionStorage.setItem('sbxw-signed-out-reload', '1');
        location.reload();
      } else if (res.ok) {
        sessionStorage.removeItem('sbxw-signed-out-reload');
      }
    } catch (_) {}
    return await res.json();
  } catch (e) {
    return { ok: false, error: `sbxw did not answer (${e.message})` };
  }
}

function spSave() {
  try {
    const chats = [...spChats].map(([key, c]) => [key, c.log.slice(-60)]);
    sessionStorage.setItem(SP_STORE, JSON.stringify({ chats }));
  } catch (_) {}
}
function spLoad() {
  try {
    const s = JSON.parse(sessionStorage.getItem(SP_STORE) || 'null');
    (s?.chats || []).forEach(([key, log]) => { spChat(key).log = log || []; });
  } catch (_) {}
}

function spAutoReload() {
  try { return localStorage.getItem(SP_AUTORELOAD) === '1'; } catch (_) { return false; }
}

// Off until the person turns it on in this browser: a capture of their real
// tab leaves without a click only once they have said it may.
function spAutoShot() {
  try { return localStorage.getItem(SP_AUTOSHOT) === '1'; } catch (_) { return false; }
}

// What Claude saw, as the transcript shows it: a line and a thumbnail of the
// very image it was sent. Its request is the tooltip: it was written for a
// person who would have had to take the screenshot, and read in the
// transcript it says "please send a capture" about a capture already taken.
function spShotNote(m) {
  const el = chatLine('note', m.text.replace(/^📷\s*/, ''));
  el.classList.add('sp-shot-note');
  el.insertAdjacentHTML('afterbegin', SP_ICON.camera);
  if (m.title) el.title = m.title;
  const img = document.createElement('img');
  img.alt = 'What Claude saw';
  // It decodes after the transcript is laid out, and grows it: stay at the end.
  img.addEventListener('load', () => { spLog.scrollTop = spLog.scrollHeight; }, { once: true });
  img.src = m.thumb;
  el.appendChild(img);
  return el;
}

// A small JPEG of a capture for the transcript, which sessionStorage holds.
async function spThumb(dataUrl) {
  const bitmap = await createImageBitmap(await (await fetch(dataUrl)).blob());
  const scale = Math.min(1, 320 / bitmap.width);
  const canvas = document.createElement('canvas');
  canvas.width = Math.max(1, Math.round(bitmap.width * scale));
  canvas.height = Math.max(1, Math.round(bitmap.height * scale));
  canvas.getContext('2d').drawImage(bitmap, 0, 0, canvas.width, canvas.height);
  if (bitmap.close) bitmap.close();
  return canvas.toDataURL('image/jpeg', 0.7);
}

// Scale a capture down to what the relay and the agent's context want: PNG
// first, JPEG when PNG is too big (see relay.js's `relayShrink`).
async function spShrink(dataUrl) {
  const bitmap = await createImageBitmap(await (await fetch(dataUrl)).blob());
  const scale = Math.min(1, SP_SHOT_MAX_EDGE / Math.max(bitmap.width, bitmap.height));
  const canvas = document.createElement('canvas');
  canvas.width = Math.max(1, Math.round(bitmap.width * scale));
  canvas.height = Math.max(1, Math.round(bitmap.height * scale));
  canvas.getContext('2d').drawImage(bitmap, 0, 0, canvas.width, canvas.height);
  if (bitmap.close) bitmap.close();
  let url = canvas.toDataURL('image/png');
  if (url.length > SP_SHOT_MAX_B64) url = canvas.toDataURL('image/jpeg', 0.85);
  return url;
}

// ── The extension ─────────────────────────────────────────────────────────
// Orders come from the extension's own origin only, and only from the frame
// that holds this page; replies go to that origin and nowhere else.
function spToParent(msg) {
  if (spFramed) window.parent.postMessage(msg, SP_EXTENSION_ORIGIN);
}

window.addEventListener('message', e => {
  if (e.source !== window.parent || e.origin !== SP_EXTENSION_ORIGIN) return;
  const m = e.data || {};
  if (m.type === 'sbxw:tab') {
    if (m.blocked) {
      spUrl = null;
      spResolved = null;
      spSandbox = null;
      spNote('The chat can’t see the tab beside this panel yet: see the note above.');
    } else spSetTab(m.url || null);
  }
  else if (m.type === 'sbxw:capture-result') {
    const done = spCaptureWaits.get(m.id);
    if (done) { spCaptureWaits.delete(m.id); done(m); }
  }
});

function spCapture() {
  const id = ++spCaptureSeq;
  return new Promise(resolve => {
    spCaptureWaits.set(id, resolve);
    spToParent({ type: 'sbxw:capture', id });
    setTimeout(() => {
      if (spCaptureWaits.delete(id)) resolve({ error: 'the extension did not answer' });
    }, SP_CAPTURE_TIMEOUT_MS);
  });
}

// ── Which sandbox ─────────────────────────────────────────────────────────
function spSetTab(url) {
  const before = spUrl;
  spUrl = url;
  let host = null;
  try { host = url && /^https?:$/.test(new URL(url).protocol) ? new URL(url).host : null; } catch (_) {}
  // Moving around inside the app is the common case: same host, same sandbox.
  let beforeHost = null;
  try { beforeHost = new URL(before).host; } catch (_) {}
  if (spResolved && spSandbox && host && host === beforeHost) {
    spRender();
    return;
  }
  spResolved = null;
  spSandbox = null;
  spPicking = false;
  if (!url) return spNote('The chat follows the tab beside this panel. Open the app you are testing there.');
  if (!host) return spNote('This tab is not a web page. Open the app you are testing here, and the chat with its sandbox appears beside it.');
  spResolve();
}

async function spResolve() {
  const seq = ++spResolveSeq;
  spNote('Finding the sandbox that serves this page…');
  const r = await spJson(`/api/embed/resolve?url=${encodeURIComponent(spUrl)}`);
  if (seq !== spResolveSeq) return;
  if (!r.ok) return spNote(r.error || 'sbxw could not tell which sandbox serves this page.');
  spResolved = r;
  if (r.sandbox && spIsRunning(r.sandbox)) spSetSandbox(r.sandbox);
  else spRender();
}

// Only running sandboxes are offered. An older daemon sends no `running`:
// then every sandbox counts.
function spIsRunning(name) {
  return !spResolved?.running || spResolved.running.includes(name);
}

// The sandbox's row, for what its agent lacks (chat-core.js, "chat agent
// rules"). `/api/embed/resolve` names sandboxes only, so the list every page
// reads is read here too. No row (the call failed, an older daemon): the
// panel is the one it always was.
async function spReadRow(name) {
  const list = await spJson('/api/sandboxes');
  return (Array.isArray(list) && list.find(s => s && s.name === name)) || null;
}

async function spSetSandbox(name) {
  if (name !== spSandbox) spThread = null;
  spSandbox = name;
  spPicking = false;
  // Before the first drawing: a control the agent lacks is never on screen.
  spRow = null;
  spRowPending = true;
  const row = await spReadRow(name);
  if (name !== spSandbox) return;
  spRowPending = false;
  spRow = row;
  if (chatOtherAgent(spRow)) spThread = null;
  spRender();
  spLoadThreads();
  const list = await spJson('/api/sessions');
  if (Array.isArray(list)) list.forEach(info => spIngest(info, true));
  spRender();
  spAnswerPendingShots();
}

async function spLoadThreads() {
  const name = spSandbox;
  const r = await spJson(`/api/sandboxes/${encodeURIComponent(name)}/threads`);
  if (name !== spSandbox) return;
  // Another agent's sandbox takes the person's text in its own session only.
  spThreads = chatOtherAgent(spRow) ? [] : (r.threads || []).filter(t => t.open).map(t => t.name);
  if (spThread && !spThreads.includes(spThread)) spThread = null;
  spRenderHead();
}

async function spPair(name) {
  const r = await spJson('/api/embed/pairings', { host: spResolved.host, sandbox: name });
  if (!r.ok) return spNote(`Could not remember this choice: ${r.error}`);
  spResolved = { ...spResolved, sandbox: name, via: 'pairing', stale_pairing: null };
  spSetSandbox(name);
}

async function spUnpair() {
  const r = await spJson('/api/embed/pairings/rm', { host: spResolved.host });
  if (!r.ok) return spNote(`Could not forget the pairing: ${r.error}`);
  spSandbox = null;
  spResolve();
}

// ── Rendering ─────────────────────────────────────────────────────────────
function spNote(text) {
  spNotice.replaceChildren();
  const p = document.createElement('p');
  p.textContent = text;
  spNotice.appendChild(p);
  spShow('notice');
}

function spShow(which) {
  spNotice.hidden = which !== 'notice';
  spEl('sp-chat').hidden = which !== 'chat';
  spEl('sp-head').hidden = which !== 'chat';
}

function spRender() {
  if (!spResolved) return;
  if (!spSandbox || spPicking) return spRenderPicker();
  if (spRowPending) return;
  spShow('chat');
  spRenderHead();
  spRenderLog();
  spAttach.render();
}

function spRenderPicker() {
  const r = spResolved;
  spNotice.replaceChildren();
  const ask = document.createElement('p');
  ask.textContent = `Which sandbox serves ${r.host}?`;
  spNotice.appendChild(ask);
  const why = document.createElement('p');
  why.className = 'sp-dim';
  why.textContent = r.stale_pairing
    ? `It was paired with ${r.stale_pairing}, which no longer exists. Your choice is remembered for ${r.host}.`
    : r.sandbox && !spIsRunning(r.sandbox)
      ? `It is paired with ${r.sandbox}, which is stopped. Start it in sbxw, or pick a running one.`
    : r.candidates.length > 1
      ? `${r.candidates.length} sandboxes publish this address. Your choice is remembered for ${r.host}.`
      : `sbxw does not route ${r.host} itself, so it can't tell. Your choice is remembered for ${r.host}.`;
  spNotice.appendChild(why);

  const live = r.sandboxes.filter(spIsRunning);
  const likely = r.candidates.filter(spIsRunning);
  const others = live.filter(n => !likely.includes(n));
  const list = document.createElement('div');
  list.className = 'sp-choices';
  [...likely, ...others].forEach(name => {
    const b = document.createElement('button');
    b.type = 'button';
    b.textContent = name;
    if (r.candidates.includes(name)) {
      b.classList.add('sp-likely');
      const hint = document.createElement('small');
      hint.textContent = 'publishes this address';
      b.appendChild(hint);
    }
    if (spPicking && name === spSandbox) {
      const now = document.createElement('small');
      now.textContent = 'current';
      b.appendChild(now);
    }
    b.addEventListener('click', () => spPair(name));
    list.appendChild(b);
  });
  if (!live.length) {
    const none = document.createElement('p');
    none.className = 'sp-dim';
    none.textContent = r.sandboxes.length
      ? 'No sandbox is running. Start or create one in sbxw, then come back to this tab.'
      : 'No sandbox exists yet. Create one in sbxw, then come back to this tab.';
    const go = document.createElement('button');
    go.type = 'button';
    go.className = 'sp-likely';
    go.textContent = 'Open sbxw';
    go.addEventListener('click', () => window.open(`${location.origin}/`, '_blank'));
    list.append(none, go);
  }
  spNotice.appendChild(list);

  if (spPicking) {
    const row = document.createElement('div');
    row.className = 'sp-row';
    if (r.via === 'pairing') {
      const forget = document.createElement('button');
      forget.type = 'button';
      forget.className = 'sp-link';
      forget.textContent = `forget the pairing for ${r.host}`;
      forget.addEventListener('click', spUnpair);
      row.appendChild(forget);
    }
    const spacer = document.createElement('span');
    spacer.className = 'sp-spacer';
    const cancel = document.createElement('button');
    cancel.type = 'button';
    cancel.className = 'sp-link';
    cancel.textContent = 'cancel';
    cancel.addEventListener('click', () => { spPicking = false; spRender(); });
    row.append(spacer, cancel);
    spNotice.appendChild(row);
  }
  spShow('notice');
}

// The page as a path: the host is the app's, and the app is the sandbox's.
function spPathOf(url) {
  try {
    const u = new URL(url);
    return u.pathname + u.search + u.hash;
  } catch (_) {
    return url || '';
  }
}

function spRenderHead() {
  const state = spChat().state;
  const avatar = spEl('sp-avatar');
  spGlyph.setWorking(state === 'working');
  avatar.classList.toggle('attention', state === 'attention');
  avatar.title = state === 'working' ? `${spSandbox} is working`
    : state === 'attention' ? `${spSandbox} is waiting for you`
    : `${spSandbox} is ready`;
  spEl('sp-name').textContent = spSandbox;
  spEl('sp-page').textContent = spPathOf(spUrl);
  spEl('sp-page').title = spUrl || '';
  spTarget.replaceChildren();
  const main = new Option('main agent', '');
  spTarget.appendChild(main);
  spThreads.forEach(t => spTarget.appendChild(new Option(`thread ${t}`, t)));
  spTarget.value = spThread || '';
  spTarget.hidden = !spThreads.length;
  spEl('sp-reload').disabled = !spFramed;
  spEl('sp-capture').disabled = !spFramed;
  spEl('sp-autoshot').disabled = !spFramed;
  spRenderAgent();
}

// What the sandbox's agent lacks is not drawn (never greyed): no camera and
// no Attach when no file goes with a message (`session_files`), no automatic
// screenshot switch for an agent that is not Claude Code (it has no
// `ask_user_for_screenshot`), and no text field for a row listing
// `session_input`, where the daemon's sentence stands instead, as text.
function spRenderAgent() {
  const files = chatTakesFiles(spRow);
  spEl('sp-capture').hidden = !files;
  spAttachBtn.hidden = !files;
  if (!files) { spShot = null; }
  spEl('sp-autoshot').parentElement.hidden = chatOtherAgent(spRow);
  const no = chatLacks(spRow, 'session_input');
  spEl('sp-composer').hidden = no !== null;
  if (no !== null) { spHint(no, true); spNoSaid = true; }
  else if (spNoSaid) { spHint(); spNoSaid = false; }
}

// What an empty conversation says: who is listening, and what goes along.
function spEmpty() {
  const box = document.createElement('div');
  box.className = 'sp-empty';
  const lead = document.createElement('p');
  lead.className = 'sp-empty-lead';
  lead.textContent = spThread
    ? `Tell the ${spThread} thread of ${spSandbox} what you see on this page.`
    : `Tell ${spSandbox} what you see on this page.`;
  const more = document.createElement('p');
  // Another agent gets the address and the person's words: no screenshot.
  more.textContent = chatOtherAgent(spRow) || !spFramed
    ? 'The page address goes with every message.'
    : spAutoShot()
      ? 'The page address goes with every message, and the screenshots Claude asks for are sent without asking you, one per 10 seconds at most.'
      : 'The page address goes with every message. The camera attaches a screenshot. When Claude asks to see the page, you send it with one click.';
  box.append(lead, more);
  return box;
}

function spRenderLog() {
  const c = spChat();
  spLog.replaceChildren();
  if (!c.log.length) spLog.appendChild(spEmpty());
  // Who said what is the layout's job here: your messages on the right,
  // Claude's as plain prose. No name over every reply.
  c.log.forEach(m => spLog.appendChild(m.thumb ? spShotNote(m) : chatLine(m.who, m.text, m.who === 'ai' ? null : m.meta)));
  const tail = c.state === 'working' ? chatStatus(c.activity || 'Working…') : chatTail(c, {
    who: chatAgentWord(spRow),
    sandbox: spSandbox,
    mode: spMode(),
    openLabel: 'Answer in sbxw',
    onOpen: spOpenInSbxw,
    onChange: () => { spSave(); spRender(); },
  });
  if (tail) spLog.appendChild(tail);
  spLog.scrollTop = spLog.scrollHeight;
  spRenderShot();
  spRenderAsks();
}

function spRenderShot() {
  spEl('sp-shot').hidden = !spShot;
  if (spShot) spEl('sp-shot-img').src = spShot;
}

function spHint(text, warn = false) {
  const h = spEl('sp-hint');
  h.textContent = text || '';
  h.hidden = !text;
  h.classList.toggle('warn', warn);
}

// The full session lives in the web UI: point the sbxw tab at this sandbox
// and have the extension bring that tab forward, or open one when there is
// none (`#sandbox=` is the island's deep link).
async function spOpenInSbxw() {
  const r = await spJson('/api/focus', { sandbox: spSandbox });
  if (!r || !r.clients) {
    window.open(`${location.origin}/#sandbox=${encodeURIComponent(spSandbox)}`, '_blank');
    return;
  }
  spToParent({ type: 'sbxw:show-app' });
  spHint(`${spSandbox} is open in your sbxw tab.`);
}

// ── Sending ───────────────────────────────────────────────────────────────
// What the agent reads: where the developer is, what they said, and the
// screenshot's path inside the sandbox when there is one.
//
// When the panel answers screenshot requests, the header says so: an agent
// told only a URL replies "I can't see your screen" before it thinks of
//
// Another agent (`plain`) has no such tool and takes no image: its header is
// the page address and nothing else, then the person's words.
// BEGIN side panel message: tests/js/chat-drop.test.mjs runs it.
function spComposeText(text, url, shotPath, { framed, auto, plain }) {
  const sight = !framed || plain ? ''
    : auto ? ' · you can see this tab: ask_user_for_screenshot captures it (one per 10 seconds; more wait for the person)'
    : ' · ask_user_for_screenshot shows the person a button that sends this tab';
  let message = `[sbxw side panel · ${url}${sight}]\n${text}`;
  if (shotPath && !plain) message += `\n\nScreenshot of the page: ${shotPath}`;
  return message;
}
// The body of `POST /api/chat/push`: `{ text, name }`, and the thread for a
// Claude Code sandbox that has one picked.
function spPushBody(row, text, name, thread) {
  const body = { text, name };
  if (thread && !chatOtherAgent(row)) body.thread = thread;
  return body;
}
// END side panel message
function spCompose(text, url, shotPath) {
  return spComposeText(text, url, shotPath, { framed: spFramed, auto: spAutoShot(), plain: chatOtherAgent(spRow) });
}

async function spUploadShot(dataUrl) {
  const blob = await (await fetch(dataUrl)).blob();
  const res = await fetch(`/api/sandboxes/${encodeURIComponent(spSandbox)}/paste-image`, {
    method: 'POST',
    headers: { 'Content-Type': blob.type || 'image/png' },
    body: blob,
  });
  const r = await res.json();
  if (!r.ok || !r.path) throw new Error(r.error || 'no path returned');
  return r.path;
}

async function spSend(text) {
  if (!chatTypes(spRow)) return; // no field is drawn for it: nothing is typed
  const sandbox = spSandbox;
  const thread = spThread;
  const row = spRow;
  const c = spChat();
  const url = spUrl;
  // No image goes with a message to an agent that takes no file.
  const shot = chatTakesFiles(row) ? spShot : null;
  spShot = null;
  // Files dropped or attached: already in the sandbox, named by their paths.
  const tray = spCurrent().tray;
  const chips = tray ? tray.take() : [];
  // A message sent mid-turn waits in Claude Code's queue for the next one.
  const queued = c.state === 'working';
  // The page, when it says more than the header's URL already does.
  let path = '';
  try { path = new URL(url).pathname + new URL(url).search; } catch (_) {}
  if (path === '/') path = '';
  const meta = [path ? `on ${path}` : null, shot ? 'with a screenshot' : null, chips.length ? `with ${chips.length} file${chips.length === 1 ? '' : 's'}: ${chips.map(f => chatShortName(f.name)).join(', ')}` : null, queued ? 'queued' : null];
  c.log.push({ who: 'me', text, meta: meta.filter(Boolean).join(', ') });
  c.state = 'working';
  c.activity = null;
  spSave();
  spRender();

  let shotPath = null;
  if (shot) {
    try {
      shotPath = await spUploadShot(shot);
    } catch (e) {
      c.log.push({ who: 'err', text: `Screenshot not attached: ${e.message}. The message goes without it.` });
    }
  }
  const body = spPushBody(row, spCompose(chatWithAttachments(text, chips.map(f => f.path)), url, shotPath), sandbox, thread);
  const res = await spJson('/api/chat/push', body);
  if (!res.ok) {
    c.state = 'idle';
    c.log.push({ who: 'err', text: `Not sent: ${res.error || 'no answer from sbxw'}` });
    if (tray) tray.restore(chips);
    if (!spInput.value) {
      spInput.value = text;
      spInput.dispatchEvent(new Event('input')); // grow the box to fit it again
    }
  }
  spSave();
  spRender();
}

// ── Files dropped on the panel ────────────────────────────────────────────
// The same behaviour as the chat dock's (chat-core.js, "Files dropped on a
// chat"): checked here, uploaded to this panel's sandbox through the same
// origin as everything else on this page, and sent as paths with the next
// message. No extension permission is involved: the extension only frames
// this page.
const spTrays = new Map(); // "<sandbox>::<thread>" → tray
function spCurrent() {
  if (!spSandbox) return { tray: null, why: 'sbxw does not know which sandbox serves this tab yet. Pick one first.' };
  // No tray for a row listing `session_files`: nothing is uploaded for a
  // message, so the attachment block is never built; a drop says why.
  const no = chatLacks(spRow, 'session_files');
  if (no !== null) return { tray: null, why: no };
  const sandbox = spSandbox;
  const key = spKey();
  if (!spTrays.has(key)) spTrays.set(key, chatAttachTray({ sandbox: () => sandbox, onChange: () => spAttach.render() }));
  return { tray: spTrays.get(key), sandbox };
}
const spAttachBtn = document.createElement('button');
spAttachBtn.type = 'button';
spAttachBtn.className = 'sp-icon';
spAttachBtn.title = 'Attach files (or drop them on this panel)';
spAttachBtn.setAttribute('aria-label', 'Attach files');
spAttachBtn.innerHTML = SP_ICON.clip;
spEl('sp-capture').after(spAttachBtn);
const spAttach = chatAttachMount({ form: spEl('sp-composer'), panel: spEl('sp-chat'), button: spAttachBtn, current: spCurrent, focus: () => spInput.focus() });

// ── Screenshots Claude asks for ───────────────────────────────────────────
// `ask_user_for_screenshot` opens a screenshot request on the daemon's relay
// and waits for a person to answer it in sbxw's popup. When this panel sits
// beside the app of the sandbox that asked, it can answer instead: a capture
// of the tab, released with `POST /api/relay/:id/approve`, as the popup would.
//
// By default the request waits in the panel with a "Send a screenshot of this
// tab" button: one click captures the tab and sends it. The person may turn
// on automatic answers in the menu (stored in this browser only); even then
// the panel answers at most one request per sandbox every 10 seconds, and the
// ones after that wait for the click. It stays narrow either way: screenshot
// requests only, from this panel's sandbox only, of the tab the developer put
// beside the panel, and every one is written into the transcript. A capture
// that fails leaves the request open, here and in the popup; nothing is ever
// refused on the developer's behalf.
function spShotFor(req) {
  return !!req && req.kind === 'screenshot' && req.state === 'pending'
    && spFramed && !!spSandbox && req.from === spSandbox
    && !spShotsAnswered.has(req.id) && Date.now() - (req.created_ms || 0) <= SP_SHOT_FRESH_MS;
}

function spTakeShot(req) {
  if (!req) return;
  if (req.state !== 'pending' && spShotsWaiting.delete(req.id)) spRenderAsks();
  if (!spShotFor(req)) return;
  const last = spAutoShotLast.get(req.from) || 0;
  if (spAutoShot() && Date.now() - last >= SP_AUTOSHOT_GAP_MS) {
    spAutoShotLast.set(req.from, Date.now());
    spSendShot(req, false);
  } else if (!spShotsWaiting.has(req.id)) {
    spShotsWaiting.set(req.id, req);
    spRenderAsks();
  }
}

// Capture the tab and release the request with it. `clicked`: the person
// pressed the button just now, which is what the agent is told.
async function spSendShot(req, clicked) {
  spShotsAnswered.add(req.id);
  spShotsWaiting.delete(req.id);
  spRenderAsks();
  const c = spChat(`${req.from}::${req.from_thread || ''}`);
  const url = spUrl;
  const r = await spCapture();
  let sent = false;
  if (!r.dataUrl) {
    c.log.push({ who: 'err', text: `Claude asked to see the page, and no screenshot could be taken: ${r.error}. Its request still waits.` });
  } else {
    const image = await spShrink(r.dataUrl);
    const how = clicked
      ? 'after the person clicked "Send a screenshot of this tab"'
      : 'without asking the person, who allowed automatic screenshots in this panel';
    const res = await spJson(`/api/relay/${encodeURIComponent(req.id)}/approve`, {
      answer: `Captured by the sbxw side panel from the browser tab beside it, ${url}, ${how}: the page exactly as it was on screen, not resized, scrolled or navigated. If you need another state, say in your reply what to bring on screen.`,
      images: [image],
    });
    sent = !!res.ok;
    c.log.push(res.ok
      ? { who: 'note', text: clicked ? 'You sent Claude a screenshot of this tab' : 'Claude took a screenshot of this tab', title: req.question, thumb: await spThumb(image) }
      : { who: 'err', text: `Screenshot not sent to Claude: ${res.error || 'no answer from sbxw'}` });
  }
  // Not sent: the request is still open, so the button comes back.
  if (!sent) {
    spShotsAnswered.delete(req.id);
    if (spShotFor(req)) spShotsWaiting.set(req.id, req);
  }
  spSave();
  spRender();
}

// The requests waiting for a click, above the composer.
function spRenderAsks() {
  const box = spEl('sp-asks');
  const waiting = [...spShotsWaiting.values()].filter(spShotFor);
  box.replaceChildren();
  box.hidden = !waiting.length;
  waiting.forEach(req => {
    const lead = document.createElement('p');
    lead.textContent = req.from_thread
      ? `The ${req.from_thread} thread of ${req.from} asks to see this page.`
      : `${req.from} asks to see this page.`;
    box.appendChild(lead);
    if (req.question) {
      const q = document.createElement('p');
      q.className = 'sp-dim';
      q.textContent = req.question;
      box.appendChild(q);
    }
    const row = document.createElement('div');
    row.className = 'sp-choices';
    const b = document.createElement('button');
    b.type = 'button';
    b.className = 'sp-likely';
    b.textContent = 'Send a screenshot of this tab';
    const hint = document.createElement('small');
    hint.textContent = 'captures the tab beside this panel now';
    b.appendChild(hint);
    b.addEventListener('click', () => spSendShot(req, true));
    row.appendChild(b);
    box.appendChild(row);
  });
}

function spAnswerPendingShots() {
  spJson('/api/relay').then(r => (r.requests || []).forEach(spTakeShot));
}

new EventSource('/api/relay/events').onmessage = ev => {
  try { spTakeShot(JSON.parse(ev.data)); } catch (_) {}
};

// ── Session events ────────────────────────────────────────────────────────
// Only the conversation this panel shows: its sandbox's main agent and its
// threads, never a bash pane.
function spIngest(info, seed = false) {
  if (!info || info.sandbox !== spSandbox || (info.mode || 'claude') !== 'claude' || !chatOwnSession(info)) return;
  const thread = spThreadOf(info);
  const c = spChat(`${info.sandbox}::${thread || ''}`);
  const news = chatIngest(c, info, seed, chatAgentWord(spRow));
  // Answering types keystrokes into a PTY, and sbxw only knows it is typing
  // into the right one for a sandbox's main agent (see `is_answerable`).
  if (thread) c.answerable = false;
  if (news?.reply && thread === spThread && spAutoReload()) spToParent({ type: 'sbxw:reload' });
  spSave();
  if (!seed) spRender();
}

new EventSource('/api/events').onmessage = ev => {
  try { spIngest(JSON.parse(ev.data)); } catch (_) {}
};

// ── Wiring ────────────────────────────────────────────────────────────────
chatComposer(spEl('sp-composer'), spInput, spSend, {
  gate: () => {
    const tray = spCurrent().tray;
    const why = tray ? tray.problem() : '';
    if (why) spAttach.say(why);
    return why;
  },
  allowEmpty: () => (spCurrent().tray?.count() || 0) > 0,
});
spTarget.addEventListener('change', () => { spThread = spTarget.value || null; spRender(); spInput.focus(); });
spTarget.addEventListener('focus', spLoadThreads);
// Back from sbxw, where a sandbox may just have been started: ask again.
window.addEventListener('focus', () => {
  if (spUrl && spResolved && !spSandbox && !spPicking) spResolve();
});
spEl('sp-change').addEventListener('click', async () => {
  spMenu.open = false;
  spPicking = true;
  // The list of sandboxes may be older than the last one created.
  const r = await spJson(`/api/embed/resolve?url=${encodeURIComponent(spUrl)}`);
  if (r.ok) spResolved = { ...r, sandbox: spSandbox };
  spRender();
});
spEl('sp-reload').addEventListener('click', () => spToParent({ type: 'sbxw:reload' }));
spEl('sp-open').addEventListener('click', () => { spMenu.open = false; spOpenInSbxw(); });
// The menu closes like a menu: on a click elsewhere, or Escape.
document.addEventListener('click', e => { if (spMenu.open && !spMenu.contains(e.target)) spMenu.open = false; });
spMenu.addEventListener('keydown', e => {
  if (e.key === 'Escape') { spMenu.open = false; spMenu.querySelector('summary').focus(); }
});
spEl('sp-capture').addEventListener('click', async () => {
  if (!chatTakesFiles(spRow)) return;
  const b = spEl('sp-capture');
  b.disabled = true;
  const r = await spCapture();
  b.disabled = !spFramed;
  if (r.dataUrl) { spShot = await spShrink(r.dataUrl); spHint(); }
  else spHint(`No screenshot: ${r.error || 'the extension could not take one'}`, true);
  spRenderShot();
  spInput.focus();
});
spEl('sp-shot-drop').addEventListener('click', () => { spShot = null; spRenderShot(); });
const spShotBox = spEl('sp-autoshot');
spShotBox.checked = spAutoShot();
spShotBox.disabled = !spFramed;
spShotBox.addEventListener('change', () => {
  try { localStorage.setItem(SP_AUTOSHOT, spShotBox.checked ? '1' : '0'); } catch (_) {}
  if (spShotBox.checked) spAnswerPendingShots();
  spRender();
});
const spAuto = spEl('sp-autoreload');
spAuto.checked = spAutoReload();
spAuto.addEventListener('change', () => {
  try { localStorage.setItem(SP_AUTORELOAD, spAuto.checked ? '1' : '0'); } catch (_) {}
});

spLoad();
spHint();
if (spFramed) {
  spNote('Waiting for the tab beside this panel…');
  spToParent({ type: 'sbxw:ready' });
} else {
  // Opened on its own: the URL to chat about is given by hand.
  const url = new URLSearchParams(location.search).get('url');
  if (url) spSetTab(url);
  else spNote('This is the chat the sbxw browser extension shows beside the app you are testing. Open it from the extension, or add ?url=<the app\'s URL> to this address.');
}
