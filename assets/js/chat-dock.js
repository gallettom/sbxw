// ── Chat dock ─────────────────────────────────────────────────────────────
// A chat with the throwaway `ephemeral-chat[-N]` sandboxes that needs no
// terminal: a button in the bottom-right corner, and a panel over the panes.
// Asking a question and reading the answer is all most of these chats are, and
// giving one a whole pane for that was the wrong trade.
//
// It is the island's composer brought into the browser, on the same daemon
// calls: `POST /api/chat/push` types the message (provisioning first when the
// daemon picks the name), the `session` events on the stream main.js opens say
// what the agent is doing, the `reply` the `Stop` hook carries is the answer,
// and `POST /api/answer` picks an option of a pending question. Nothing here is
// chat-specific on the server side.
//
// "＋ New chat" is another session in `ephemeral-chat` (a `chat-N` thread,
// in a worktree of the chat's throwaway repo), not another sandbox: one
// container answers every conversation. The sandbox is made only when there
// is none. Older `ephemeral-chat-N` sandboxes still show while they exist.
//
// The daemon keeps one reply per session (the last turn's), so the
// transcript is this tab's own, kept in sessionStorage so a reload doesn't
// lose it. That fits what these sandboxes are; "Open in a pane" is the way to
// the real, complete session when it matters.
//
// A sandbox of another agent (Codex) is a tab too, when it runs and its row
// allows typing: the person's text goes to its terminal session as
// `{ text, name }`, and nothing that agent lacks is drawn for it (see "Other
// agents" below). A Claude Code project sandbox is not a tab, as before.
//
// Loaded after main.js: it listens on `sbxwStream` and reads `sandboxes`. The
// conversation itself (events, transcript pieces, the composer) is
// chat-core.js, shared with the browser side panel.

const CHAT_DOCK_RE = /^ephemeral-chat(-\d+)?$/;
const CHAT_DOCK_STORE = 'sbxw-chat-dock';
const CHAT_DOCK_PEEK_MS = 15000;

const cdEl = id => document.getElementById(id);
const cdLauncher = cdEl('cd-launcher');
const cdPanel = cdEl('cd-panel');
const cdTabs = cdEl('cd-tabs');
const cdLog = cdEl('cd-log');
const cdInput = cdEl('cd-input');
const cdForm = cdEl('cd-composer');
const cdHint = cdEl('cd-hint');
const cdPeek = cdEl('cd-peek');
const cdBadge = cdEl('cd-badge');
const cdDock = cdEl('cd-dock');
const cdTuck = cdEl('cd-tuck');

// key → { log: [{who: 'me'|'ai'|'err', text}], state, steps, answerable, activity }
// A key is a sandbox (its own agent) or `<sandbox>::<thread>` (a chat session).
// `active === null` is the "＋ New chat" tab: its first message opens a session.
const cdChats = new Map();
let cdActive = null;
let cdOpen = false;
let cdUnread = 0;
let cdSendingNew = null; // text of a new chat being opened, if any
let cdPeekTimer = null;
let cdTucked = false;

function cdChat(name) {
  if (!cdChats.has(name)) cdChats.set(name, chatNew());
  return cdChats.get(name);
}

function cdSave() {
  try {
    const chats = [...cdChats].map(([name, c]) => [name, c.log.slice(-60)]);
    sessionStorage.setItem(CHAT_DOCK_STORE, JSON.stringify({ chats, active: cdActive }));
  } catch (_) {}
}
function cdLoad() {
  try {
    const s = JSON.parse(sessionStorage.getItem(CHAT_DOCK_STORE) || 'null');
    if (!s) return;
    (s.chats || []).forEach(([name, log]) => { cdChat(name).log = log || []; });
    cdActive = s.active ?? null;
  } catch (_) {}
}

function cdKey(sandbox, thread) {
  return thread ? `${sandbox}::${thread}` : sandbox;
}
function cdSplit(key) {
  const [sandbox, thread = null] = key.split('::');
  return { sandbox, thread };
}
// The tab's label: a session goes by its thread, `chat-2`.
function cdLabel(key) {
  const { sandbox, thread } = cdSplit(key);
  return thread || sandbox;
}

// ── Other agents ──────────────────────────────────────────────────────────
// The row of a tab's sandbox in the list last read (`agent`, `agent_label`,
// `unsupported`), or null. The rules read from it are chat-core.js's ("chat
// agent rules"): what the row's agent lacks is not drawn, never greyed.
function cdRow(key) {
  if (key === null) return null;
  const { sandbox } = cdSplit(key);
  return sandboxes.find(s => s.name === sandbox) || null;
}
// A sandbox of another agent that is a tab: it runs, it is reachable, and its
// row does not list `session_input` (an older daemon's row does: no tab then,
// since a tab is a place to type). A row with no agent word is never one.
function cdAgentTab(s) {
  return !CHAT_DOCK_RE.test(s.name) && chatOtherAgent(s) && chatTypes(s)
    && s.status === 'running' && !s.unreachable_since;
}
// The tabs the person sent a message to from this dock, in this page. Another
// agent's sandbox is someone's project: its turns move the launcher and the
// reply peek only once the person spoke to it here. A chat always does.
const cdSpoke = new Set();
const cdMine = key => CHAT_DOCK_RE.test(cdSplit(key).sandbox) || cdSpoke.has(key);

// Chats are the sandboxes that exist under a chat name, and the sessions seen
// in them; after them, the sandboxes of another agent. A chat whose sandbox
// was removed leaves the dock with it, and so does an agent's that stopped.
function cdNames() {
  const live = sandboxes.map(s => s.name).filter(n => CHAT_DOCK_RE.test(n));
  const sessions = [...cdChats.keys()].filter(k => k.includes('::') && live.includes(cdSplit(k).sandbox));
  const num = s => +(s.split('-').pop()) || 1;
  const chats = [...live, ...sessions].sort((a, b) => {
    const x = cdSplit(a), y = cdSplit(b);
    return num(x.sandbox) - num(y.sandbox) || (x.thread ? num(x.thread) : 0) - (y.thread ? num(y.thread) : 0);
  });
  return [...chats, ...sandboxes.filter(cdAgentTab).map(s => s.name).sort()];
}

// ── Avatar ────────────────────────────────────────────────────────────────
// The `>_` of chat-core.js, on the launcher: it sweeps while any chat's agent
// works.
const cdGlyph = chatGlyph(cdEl('cd-glyph'), cdLauncher);
function cdSetWorking(on) {
  cdGlyph.setWorking(on);
}

// ── Rendering ─────────────────────────────────────────────────────────────
function cdRenderTabs() {
  cdTabs.replaceChildren();
  cdNames().forEach(name => {
    const c = cdChat(name);
    const b = document.createElement('button');
    b.type = 'button';
    b.className = 'cd-tab';
    b.setAttribute('role', 'tab');
    b.setAttribute('aria-selected', String(name === cdActive));
    const dot = document.createElement('span');
    dot.className = 'cd-dot ' + c.state;
    b.append(dot, cdLabel(name));
    // Another agent's tab says which, as the sidebar's row does. Text.
    const row = cdRow(name);
    if (chatOtherAgent(row)) {
      const tag = document.createElement('span');
      tag.className = 'sbx-agent';
      tag.textContent = chatAgentWord(row);
      b.append(' ', tag);
    }
    b.addEventListener('click', () => { cdActive = name; cdRender(); cdInput.focus(); });
    // A session can be closed; the sandbox's own agent is the chat itself and
    // goes with `sbxw rm`. A sibling of the tab, not inside it: a button
    // cannot hold another.
    if (!cdSplit(name).thread) { cdTabs.appendChild(b); return; }
    const wrap = document.createElement('span');
    wrap.className = 'cd-tabwrap';
    const x = document.createElement('button');
    x.type = 'button';
    x.className = 'cd-tab-x';
    x.title = `Close ${cdLabel(name)}`;
    x.setAttribute('aria-label', `Close ${cdLabel(name)}`);
    x.textContent = '×';
    x.addEventListener('click', () => cdCloseSession(name));
    wrap.append(b, x);
    cdTabs.appendChild(wrap);
  });
  const add = document.createElement('button');
  add.type = 'button';
  add.className = 'cd-tab cd-new';
  add.setAttribute('role', 'tab');
  add.setAttribute('aria-selected', String(cdActive === null));
  add.title = 'Start another conversation in ephemeral-chat';
  add.textContent = cdSendingNew ? 'starting…' : '＋ New chat';
  add.addEventListener('click', () => { cdActive = null; cdRender(); cdInput.focus(); });
  cdTabs.appendChild(add);
}

function cdRenderLog() {
  cdLog.replaceChildren();
  if (cdActive === null) {
    if (cdSendingNew) {
      cdLog.append(chatLine('me', cdSendingNew), chatStatus('Starting a session. The first answer takes a little longer.'));
    } else {
      cdLog.appendChild(chatLine('ai', 'Ask anything. Your first message starts a new session in ephemeral-chat, and every next message answers as fast as Claude does.', 'new chat'));
    }
    return;
  }
  const c = cdChat(cdActive);
  if (!c.log.length) cdLog.appendChild(chatLine('ai', 'No messages in this tab yet. Earlier turns of this chat are in its pane.', cdLabel(cdActive)));
  const who = chatAgentWord(cdRow(cdActive));
  const over = who === 'Claude' ? 'claude' : who;
  c.log.forEach(m => cdLog.appendChild(chatLine(m.who, m.text, m.who === 'ai' ? over : null, cdSplit(cdActive).sandbox)));
  const name = cdActive;
  const { sandbox, thread } = cdSplit(name);
  const tail = chatTail(c, {
    who,
    sandbox,
    mode: thread ? `thread:${thread}` : 'claude',
    openLabel: 'Answer in a pane',
    onOpen: () => cdOpenInPane(name),
    onChange: () => { cdSave(); cdRender(); },
  });
  if (tail) cdLog.appendChild(tail);
  cdLog.scrollTop = cdLog.scrollHeight;
}

// The text field and Send are not drawn for a row listing `session_input`:
// the daemon's sentence stands where the hint was.
function cdRenderHint() {
  const no = chatLacks(cdRow(cdActive), 'session_input');
  cdInput.parentElement.hidden = no !== null;
  cdHint.textContent = no !== null ? no : 'Enter to send · Shift+Enter for a new line';
  cdEl('cd-to-pane').hidden = cdActive === null;
}

function cdRenderLauncher() {
  const states = cdNames().filter(cdMine).map(n => cdChat(n).state);
  cdSetWorking(states.includes('working') || !!cdSendingNew);
  cdLauncher.classList.toggle('attention', states.includes('attention'));
  cdLauncher.setAttribute('aria-expanded', String(cdOpen));
  cdBadge.hidden = !cdUnread || cdOpen;
  cdBadge.textContent = cdUnread;
  cdPanel.hidden = !cdOpen;
  if (cdOpen) { cdPeek.hidden = true; cdSetTucked(false); }
  // Tucked, the tab carries what the launcher would have said.
  cdTuck.classList.toggle('attention', states.includes('attention'));
  cdTuck.classList.toggle('unread', !!cdUnread);
}

// ── Out of the way ────────────────────────────────────────────────────────
// The launcher sits over the bottom-right corner of whichever pane is there,
// on the last lines of its terminal. While that terminal has focus, the
// launcher slides off the edge and leaves a tab; the tab brings it back, and
// so does focus going anywhere else. Focus, not the pointer: typing is when
// the corner matters, and a launcher that fled the pointer could not be hit.
const CD_CORNER = 80; // px from the window's corner the launcher covers, gap included
function cdCoversPane(pane) {
  const r = pane.getBoundingClientRect();
  return r.right > window.innerWidth - CD_CORNER && r.bottom > window.innerHeight - CD_CORNER;
}
function cdSetTucked(on) {
  cdTucked = on && !cdOpen;
  cdDock.classList.toggle('tucked', cdTucked);
  cdTuck.hidden = !cdTucked;
}
document.addEventListener('focusin', e => {
  if (cdDock.contains(e.target)) return;
  const term = e.target.closest?.('.pane-term');
  cdSetTucked(!!term && cdCoversPane(term));
});

function cdRender() {
  cdRenderLauncher();
  if (!cdOpen) return;
  // Pruned only while open: the list is refreshed on every open, and before
  // main.js's first load it is empty, which would drop a restored tab.
  if (cdActive !== null && !cdNames().includes(cdActive)) cdActive = cdNames()[0] ?? null;
  // No Attach for a target that takes no file with a message.
  cdAttachBtn.hidden = !!cdCurrent().off;
  cdAttach.render();
  cdRenderTabs();
  cdRenderLog();
  cdRenderHint();
}

function cdToggle(open = !cdOpen) {
  cdOpen = open;
  if (open) {
    cdUnread = 0;
    // The list may be older than the last chat someone made elsewhere.
    loadSandboxes().then(cdRender);
  }
  cdRender();
  if (open) cdInput.focus();
  else cdLauncher.focus();
}

function cdOpenInPane(key) {
  cdToggle(false);
  const { sandbox, thread } = cdSplit(key);
  if (!thread) { focusSandbox(sandbox); return; }
  const open = panes.slice(0, paneCount).findIndex(p => p.sandbox === sandbox && p.mode === 'thread' && p.thread === thread);
  if (open >= 0) setFocusedPane(open);
  else connectPane(focusedPane, sandbox, 'thread', thread);
}

// Closing a session ends its agent and removes its worktree and branch: a
// chat worktree holds nothing (the repo is one empty commit), so there is
// nothing to keep. Asked only while it is mid-answer.
async function cdCloseSession(key) {
  const { sandbox, thread } = cdSplit(key);
  if (cdChat(key).state === 'working' && !confirm(`${thread} is still answering. Close it anyway?`)) return;
  closingHere.add(`${sandbox}::${thread}`);
  const res = await postJsonOrError(`/api/sandboxes/${encodeURIComponent(sandbox)}/threads/${encodeURIComponent(thread)}/close`, { discard: true, delete_branch: true });
  if (!res.ok) {
    closingHere.delete(`${sandbox}::${thread}`);
    cdChat(key).log.push({ who: 'err', text: `Not closed: ${res.error || 'no answer from the daemon'}` });
  } else {
    cdChats.delete(key);
    if (cdActive === key) cdActive = sandbox;
    afterThreadClosed(sandbox, thread);
    closingHere.delete(`${sandbox}::${thread}`);
  }
  cdSave();
  cdRender();
}

// ── Attachments ───────────────────────────────────────────────────────────
// Files dropped on the panel, or picked with Attach, upload to the tab's own
// sandbox and wait as chips until Send (chat-core.js, "Files dropped on a
// chat"). The "＋ New chat" tab has no sandbox yet, so it takes none. A tab
// whose row lists `session_files` has no tray either (`off`): no Attach, no
// upload for a message, and so no attachment block in what is sent; a file
// dropped on the panel is refused with the daemon's sentence.
const cdTrays = new Map(); // tab key → tray
function cdCurrent() {
  if (cdActive === null) return { tray: null, why: 'a new chat has no sandbox yet. Send a first message, then attach the file.' };
  const { sandbox } = cdSplit(cdActive);
  const row = cdRow(cdActive);
  if (!row) return { tray: null, why: `${sandbox} is not in the list of sandboxes.` };
  const no = chatLacks(row, 'session_files');
  if (no !== null) return { tray: null, why: no, off: true };
  const key = cdActive;
  if (!cdTrays.has(key)) cdTrays.set(key, chatAttachTray({ sandbox: () => sandbox, onChange: () => cdAttach.render() }));
  return { tray: cdTrays.get(key), sandbox };
}
const cdAttachBtn = document.createElement('button');
cdAttachBtn.type = 'button';
cdAttachBtn.className = 'cd-to-pane cd-attach-btn';
cdAttachBtn.innerHTML = `${ICON.clip} Attach files`;
cdAttachBtn.title = 'Attach files to the next message (or drop them on this panel)';
cdEl('cd-hint').before(cdAttachBtn);
const cdAttach = chatAttachMount({ form: cdForm, panel: cdPanel, button: cdAttachBtn, current: cdCurrent, focus: () => cdInput.focus() });

// ── Sending ───────────────────────────────────────────────────────────────
async function cdSend(shown) {
  const target = cdActive;
  const row = cdRow(target);
  if (!chatTypes(row)) return; // no field is drawn for it: nothing is typed
  const tray = target === null ? null : cdCurrent().tray;
  const chips = tray ? tray.take() : [];
  // The person's words first, then one fixed block of the daemon's paths.
  const text = chatWithAttachments(shown, chips.map(c => c.path));
  const note = chips.length ? `${shown ? shown + '\n' : ''}Attached: ${chips.map(c => chatShortName(c.name)).join(', ')}` : shown;
  if (target === null) {
    if (cdSendingNew) return; // one sandbox at a time
    cdSendingNew = text;
  } else {
    const c = cdChat(target);
    c.log.push({ who: 'me', text: note });
    c.state = 'working';
    c.activity = null;
    cdSpoke.add(target);
  }
  cdRender();
  const to = target === null ? null : cdSplit(target);
  const res = await postJsonOrError('/api/chat/push', to === null ? { text, session: true } : chatPushBody(row, text, to.sandbox, to.thread));
  if (target === null) {
    cdSendingNew = null;
    if (res.ok && res.name) {
      const key = cdKey(res.name, res.thread);
      const c = cdChat(key);
      c.log.push({ who: 'me', text: note });
      if (c.state !== 'idle' || !c.log.some(m => m.who === 'ai')) c.state = 'working';
      // Only follow it if nobody switched tabs while it booted.
      cdSpoke.add(key);
      if (cdActive === null) cdActive = key;
      await loadSandboxes();
    } else {
      cdInput.value = cdInput.value || text;
    }
  } else if (!res.ok) {
    const c = cdChat(target);
    c.state = 'idle';
    c.log.push({ who: 'err', text: `Not sent: ${res.error || 'no answer from the daemon'}` });
    if (!cdInput.value) cdInput.value = shown;
    if (tray) tray.restore(chips);
  }
  cdSave();
  cdRender();
  if (target === null && !res.ok && cdActive === null && cdOpen) cdLog.appendChild(chatLine('err', `Chat not started: ${res.error || 'no answer from the daemon'}`));
}

chatComposer(cdForm, cdInput, cdSend, {
  gate: () => {
    const tray = cdCurrent().tray;
    const why = tray ? tray.problem() : '';
    if (why) cdAttach.say(why);
    return why;
  },
  allowEmpty: () => (cdCurrent().tray?.count() || 0) > 0,
});

// ── Session events ────────────────────────────────────────────────────────
// A chat's agents, its own and its sessions (a worktree cwd), but not a
// bash pane; and the session of another agent's sandbox (the event's `agent`
// says so before the list of sandboxes is read), which has no thread.
function cdIngest(info, seed = false) {
  if (!info) return;
  const chat = CHAT_DOCK_RE.test(info.sandbox || '');
  if (!chat && !(info.sandbox && chatOtherAgent(info))) return;
  if ((info.mode || 'claude') !== 'claude' || !chatOwnSession(info)) return;
  const key = cdKey(info.sandbox, chat ? threadOfSession(info) : null);
  // The end of a session closed here would otherwise bring its tab back.
  if (info.state === 'exited' && !cdChats.has(key)) return;
  const news = chatIngest(cdChat(key), info, seed, chatAgentWord(cdRow(key) || info));
  // Another agent's turns are told only once the person spoke to it here.
  if (cdMine(key)) {
    if (news?.reply && (!cdOpen || cdActive !== key)) cdNotify(key, news.reply);
    else if (news?.asked && !cdOpen) cdNotify(key, news.asked);
  }
  cdSave();
  cdRender();
}

function cdNotify(name, text) {
  cdUnread++;
  if (cdOpen) return;
  cdEl('cd-peek-who').textContent = `${cdLabel(name)} replied`;
  cdEl('cd-peek-text').textContent = text;
  cdPeek.dataset.name = name;
  cdPeek.hidden = false;
  clearTimeout(cdPeekTimer);
  cdPeekTimer = setTimeout(() => { cdPeek.hidden = true; }, CHAT_DOCK_PEEK_MS);
}

sbxwStream.addEventListener('session', ev => {
  try { cdIngest(JSON.parse(ev.data)); } catch (_) {}
});

// ── Wiring ────────────────────────────────────────────────────────────────
cdLauncher.addEventListener('click', () => cdToggle());
cdTuck.addEventListener('click', () => { cdSetTucked(false); cdLauncher.focus(); });
cdEl('cd-close').addEventListener('click', () => cdToggle(false));
cdEl('cd-to-pane').addEventListener('click', () => { if (cdActive) cdOpenInPane(cdActive); });
cdPeek.addEventListener('click', () => {
  if (cdPeek.dataset.name) cdActive = cdPeek.dataset.name;
  cdToggle(true);
});
// Esc closes the panel only from inside it: everywhere else Esc belongs to the
// terminal (Claude Code reads it as "interrupt").
cdPanel.addEventListener('keydown', e => {
  if (e.key === 'Escape') { e.stopPropagation(); cdToggle(false); }
});
// Alt+M (⌃⌥M on a Mac), on the same terms as create.js's Alt+N. Not C: window
// managers (Rectangle, Magnet) take ⌃⌥C for "center window" before the page
// ever sees it. In the capture phase because xterm swallows what it handles,
// and not over a modal. Ctrl/⌘+K would have been the obvious pick, but Ctrl+K
// is kill-line in every shell a pane runs.
window.addEventListener('keydown', e => {
  if (!isAppShortcut(e, 'KeyM')) return;
  if (anyModalOpen()) return;
  e.preventDefault();
  e.stopPropagation();
  cdToggle();
}, true);

cdLoad();
fetch('/api/sessions')
  .then(r => r.json())
  .then(list => list.forEach(i => cdIngest(i, true)))
  .catch(() => {})
  .finally(cdRender);
