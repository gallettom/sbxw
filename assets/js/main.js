// "Jump to this sandbox": the one thing an island click asks of the tab.
//
// Deliberately the smallest gesture that answers it: a sandbox already on
// screen only needs its pane focused. Reconnecting it would close a healthy
// WebSocket and `term.reset()` a terminal the user is reading, which is a blink
// of the session at best and a mid-flight refit at worst. Only a sandbox that
// is nowhere gets attached, to the focused pane.
function focusSandbox(name) {
  if (!name) return;
  const open = panes.slice(0, paneCount).findIndex(p => p.sandbox === name);
  if (open < 0) { connectPane(focusedPane, name); return; }
  setFocusedPane(open);
  // The one reconnect worth doing: a pane whose socket has died has no live
  // terminal to preserve, and landing on it would show a frozen screen.
  const pane = panes[open];
  if (!pane.ws || pane.ws.readyState > WebSocket.OPEN) connectPane(open, name, pane.mode);
}

// Deep-link: opening `…/#sandbox=<name>` focuses that session. Only used to
// cold-start a tab; an island click with a tab already open goes over the SSE
// stream below instead, precisely so that no navigation (and no reload) is
// involved.
function applySandboxHash() {
  const m = location.hash.match(/sandbox=([^&]+)/);
  if (!m) return;
  // Drop the `#sandbox=` fragment so the tab's URL stays the bare base URL.
  // That lets a later island click re-open the same URL and have the browser
  // focus *this* tab instead of treating a changed hash as a new page.
  history.replaceState(null, '', location.pathname + location.search);
  focusSandbox(decodeURIComponent(m[1]));
}
window.addEventListener('hashchange', applySandboxHash);

// `/api/stream` multiplexes every SSE feed the browser UI needs onto one
// HTTP connection (named events: `session`, `focus`, `clients`); see
// `api_stream` in src/web.rs for why: plain HTTP has no multiplexing, and
// three separate long-lived EventSources per tab meant two tabs already used
// 8 of the browser's 6-per-origin connection slots, so a third tab's `GET /`
// had nowhere to go and just hung. One connection per tab fixes that.
const sbxwStream = new EventSource('/api/stream');
// Status pills: the vocabulary and switches change live (emphasis.js).
window.sbxwEmphasis?.listen(sbxwStream);

// The macOS notch companion (island) asks an already-open tab to switch
// sandboxes over this stream, so clicking a session focuses this tab rather
// than spawning a new page. See `/api/focus` in src/web.rs.
sbxwStream.addEventListener('focus', ev => {
  if (!ev.data) return;
  window.focus();
  focusSandbox(ev.data);
});

// A sandbox is being created: the steps it plans to take, the one running now,
// and what `sbx` is printing under it: the image pull, mostly, which is the
// part that takes minutes. Painted onto the bring-up's corner card (see
// `applyProvisionEvent`), for whichever tab is open rather than only the one
// that clicked Create.
sbxwStream.addEventListener('provision', ev => {
  let data;
  try { data = JSON.parse(ev.data); } catch (_) { return; }
  applyProvisionEvent(data);
});

// sbxw expects exactly one browser tab talking to it; a second one shares
// the same two runtime worker threads and the same PTY per sandbox instead of
// getting its own, which is what makes everything (the file browser
// especially) grind to a halt. The `clients` event reports how many tabs are
// currently connected; warn in the header the moment there's more than one.
const multiClientWarning = document.getElementById('multi-client-warning');
const multiClientCountLabel = document.getElementById('multi-client-count-label');
sbxwStream.addEventListener('clients', ev => {
  const n = parseInt(ev.data, 10) || 0;
  multiClientCountLabel.textContent = n;
  multiClientWarning.hidden = n <= 1;
});

// ── Versions, and what the subscription is spending ───────────────────────
//
// Two facts about the window rather than about any sandbox in it, and they sit
// apart because they behave differently: the usage gauges have the header's
// corner (it moves, and it is what you check), the versions the last line of
// the sidebar (they cannot move at all).
//
// The versions are baked into the page by `index_handler` (see src/web.rs),
// since neither can change while this daemon runs; there is nothing to poll.
// `sbx`'s is empty when its output carried no readable version, and an absent
// version is not worth a line saying so.
(function showVersions() {
  document.querySelector('#version-sbxw b').textContent = SBXW_VERSION;
  if (!SBX_VERSION) return;
  const el = document.getElementById('version-sbx');
  el.querySelector('b').textContent = SBX_VERSION;
  el.hidden = false;
})();

// The footer's shortcut keycaps: ⌃ ⌥ on a Mac, Alt elsewhere, whatever
// isAppShortcut (util.js) actually listens for.
(function showShortcuts() {
  const mods = IS_MAC ? ['⌃', '⌥'] : ['Alt'];
  for (const dd of document.querySelectorAll('.shortcut dd')) {
    for (const k of [...mods, dd.dataset.key]) {
      const kbd = document.createElement('kbd');
      kbd.textContent = k;
      kbd.title = { '⌃': 'Control', '⌥': 'Option' }[k] ?? '';
      dd.append(kbd);
    }
  }
})();

// Usage does move. `/api/usage` holds the 5-hour and weekly percentages Claude
// Code's `/usage` prints, account-wide, so this is one figure for the window
// and not one per sandbox. The daemon keeps it current by asking Anthropic
// through a running sandbox every five minutes (spawn_usage_poller in
// src/web.rs); a sandbox mid-message forwards what Claude Code already told it,
// which lands in between (assets/usage-statusline.js → POST /api/usage).
//
// Polled rather than pushed: a percentage that is a few seconds stale is still
// the same percentage. Adding an SSE event for it would be a second delivery
// path for a number nobody is watching tick.
const USAGE_POLL_MS = 30000;

// BEGIN usage gauge (tests/js/usage-gauge.test.mjs runs this block)
/// "3d 4h", "2h 14m", "38m", "<1m": how long until a window resets. The two
/// largest units only: the unit you plan the next long run in; a clock time
/// made you do the subtraction.
function untilText(ms) {
  const m = Math.ceil(ms / 60000);
  if (m < 1) return '<1m';
  if (m < 60) return `${m}m`;
  if (m < 1440) return `${Math.floor(m / 60)}h ${String(m % 60).padStart(2, '0')}m`;
  return `${Math.floor(m / 1440)}d ${Math.floor((m % 1440) / 60)}h`;
}

// One window's chip, Claude Code's and Codex's alike. `resetsAt` is unix
// *seconds*, and a reset already in the past is the honest reason a
// percentage looks wrong: nobody has run an agent since the window rolled
// over, so the daemon is still holding the last figure from the previous one.
// Say so in the tooltip and fade the chip rather than hiding it: a stale 90%
// and no figure at all are different things. `what` names whose window it is,
// in the tooltip.
function paintUsageWindow(el, label, pct, resetsAt, what) {
  if (typeof pct !== 'number' || !Number.isFinite(pct)) { el.hidden = true; return; }
  const rounded = Math.round(pct);
  const clamped = Math.max(0, Math.min(100, rounded));
  el.querySelector('.usage-bar').firstElementChild.style.width = clamped + '%';
  el.querySelector('.usage-pct').textContent = rounded + '%';
  // The bar earns its colour on the way up, at the two points where the answer
  // to "can I start something long?" changes.
  el.classList.toggle('warn', rounded >= 75 && rounded < 90);
  el.classList.toggle('hot', rounded >= 90);

  const reset = typeof resetsAt === 'number' && Number.isFinite(resetsAt) ? new Date(resetsAt * 1000) : null;
  const stale = !!reset && reset.getTime() < Date.now();
  el.classList.toggle('stale', stale);
  // The countdown: gone once the reset is past, since the figure beside it
  // then belongs to the old window.
  const until = el.querySelector('.usage-reset');
  until.hidden = !reset || stale;
  until.querySelector('b').textContent = until.hidden ? '' : untilText(reset.getTime() - Date.now());
  el.title = `${label}: ${rounded}% of the ${what} window used`
    + (reset
        ? stale
          ? `, but that window reset at ${reset.toLocaleString()}; no sandbox has reported since`
          : ` · resets ${reset.toLocaleString()}`
        : '');
  el.hidden = false;
}

// A gauge's mark: the agent's drawing from the closed tables (panes.js's
// AGENT_MARKS names it, accounts.js draws it). The agent is a word this file
// writes, never one the daemon sent; an unknown one draws nothing.
function paintUsageMark(el, agent) {
  const mark = Object.hasOwn(AGENT_MARKS, agent) ? AGENT_MARKS[agent] : '';
  el.innerHTML = mark ? accountMarkSvg(mark) : '';
}

const CODEX_USAGE_ID = 'usage-codex';
const CODEX_USAGE_TITLE = "Codex: the ChatGPT plan's limit as Codex reports it, account-wide";
// A label is the daemon's text: shown as text, and cut so a long one cannot
// push the header off the window.
const USAGE_LABEL_MAX = 24;

// The windows of the daemon's `codex` answer that can be drawn: a number for
// the percentage, and the daemon's label as text.
function codexUsageWindows(codex) {
  const list = codex && Array.isArray(codex.windows) ? codex.windows : [];
  const out = [];
  for (const w of list) {
    if (!w || typeof w.pct !== 'number' || !Number.isFinite(w.pct)) continue;
    const label = typeof w.label === 'string' && w.label.trim() ? w.label.trim().slice(0, USAGE_LABEL_MAX) : 'Window';
    out.push({ label, pct: w.pct, resetsAt: w.resets_at });
  }
  return out;
}

// One Codex window, the same elements as Claude Code's in index.html.
function codexUsageWindowEl(doc, w) {
  const mk = (cls, text) => {
    const e = doc.createElement('span');
    e.className = cls;
    if (text) e.textContent = text;
    return e;
  };
  const win = mk('usage-win');
  const bar = mk('usage-bar');
  bar.append(doc.createElement('i'));
  const reset = mk('usage-reset');
  reset.append(mk('usage-reset-word', 'resets in '), doc.createElement('b'));
  win.append(mk('usage-lbl', w.label), bar, mk('usage-pct'), reset);
  paintUsageWindow(win, w.label, w.pct, w.resetsAt, "ChatGPT plan's");
  return win;
}

// The Codex gauge, right after Claude Code's (`anchor`) and independent of
// it: drawn even when that one is hidden. `codex` null or absent (an older
// daemon, or no Codex sandbox) means no element in the page at all. With no
// window yet: the name and "not reported yet".
function paintCodexUsage(doc, anchor, codex) {
  let el = doc.getElementById(CODEX_USAGE_ID);
  if (!codex || typeof codex !== 'object' || Array.isArray(codex)) {
    if (el) el.remove();
    return null;
  }
  if (!el) {
    el = doc.createElement('div');
    el.className = 'usage usage-codex';
    el.id = CODEX_USAGE_ID;
    el.title = CODEX_USAGE_TITLE;
    anchor.after(el);
  }
  const title = doc.createElement('span');
  title.className = 'usage-title';
  const mark = doc.createElement('span');
  mark.className = 'usage-mark';
  paintUsageMark(mark, 'codex');
  const name = doc.createElement('span');
  name.className = 'usage-name';
  name.textContent = 'Codex';
  title.append(mark, name);
  const wins = codexUsageWindows(codex).map(w => codexUsageWindowEl(doc, w));
  if (!wins.length) {
    const none = doc.createElement('span');
    none.className = 'usage-none';
    none.textContent = 'not reported yet';
    wins.push(none);
  }
  el.replaceChildren(title, ...wins);
  return el;
}

// One answer of `/api/usage` onto the header. Every key but `codex` is
// Claude Code's.
function paintUsage(doc, u) {
  const el = doc.getElementById('usage');
  paintUsageWindow(doc.getElementById('usage-5h'), '5-hour window', u.five_hour_pct, u.five_hour_resets_at, 'subscription');
  paintUsageWindow(doc.getElementById('usage-7d'), 'Weekly window', u.seven_day_pct, u.seven_day_resets_at, 'subscription');
  // Nothing to show: an API-key daemon has no subscription windows to ask
  // about, and one with no sandbox running has nothing to ask through. Neither
  // is worth an empty gauge in the header.
  el.hidden = !u.updated_ms
    || (typeof u.five_hour_pct !== 'number' && typeof u.seven_day_pct !== 'number');
  paintCodexUsage(doc, el, u.codex);
}
// END usage gauge

paintUsageMark(document.getElementById('usage-mark'), 'claude');

async function refreshUsage() {
  let u;
  try {
    const res = await fetch('/api/usage');
    if (!res.ok) return;
    u = await res.json();
  } catch (_) { return; }
  if (u && typeof u === 'object') paintUsage(document, u);
}

refreshUsage();
setInterval(refreshUsage, USAGE_POLL_MS);
// A tab that was in the background missed every poll; the interval alone would
// leave a stale figure up for as long as 30s after you come back to it.
document.addEventListener('visibilitychange', () => { if (!document.hidden) refreshUsage(); });

// ── Agent activity on the liserets ────────────────────────────────────────
// The `session` event on `/api/stream` carries one SessionInfo per state
// change, folded from the hooks the sandbox POSTs to `/api/hook`, the same
// data the macOS island reads directly off `/api/events`.
// Painting the latest state on both strips turns the window into a status
// board: the panes answer for what you have open, the sidebar for everything
// else, which is where an agent working in a sandbox you closed shows up.
//
// Sessions are keyed `<sandbox>::claude`, so a sidebar row keys off its sandbox
// alone while a pane is painted only in `claude` mode; animating a bash pane
// would claim an agent works in a terminal that has none.
//
// Both strips are one animation on a different edge, so the classes below are
// host-agnostic and the stylesheet decides where the line goes.

// Paint one liseret host (a `.pane` or a `.sbx-item`) for the session of
// `sandbox`. Both carry the same three classes and run the same animations;
// only where the strip is anchored differs (under the pane bar, along the top
// of the row).
//
// `thread` paints a thread's pane instead: its own state, never a summons
// suppressed for watching the agent beside it, and no "done" flash; that one
// is the agent's, and is shared with the sidebar row.
function paintLiseret(el, sandbox, watchedSandbox = null, thread = null) {
  const st = sandbox ? agentStates.get(thread ? `${sandbox}::thread:${thread}` : `${sandbox}::claude`) : null;
  el.classList.toggle('agent-working', st === 'working');
  // A summons is pointless while you are reading the terminal it points at, so
  // it is suppressed on every strip speaking for that sandbox, sidebar row
  // included. Suppressed *while* watched rather than acknowledged once: leave
  // the pane or the tab and the amber returns, since the session still wants an
  // answer. A bash pane has no sandbox here (`null`) and must not read as
  // watched just because nothing else is.
  const watched = !thread && !!sandbox && sandbox === watchedSandbox;
  el.classList.toggle('agent-attention', st === 'attention' && !watched);
  // A turn ended on a usage limit or another API error: a still red strip,
  // until the next turn (the row's words say which).
  const stop = sandbox ? agentStops.get(thread ? `${sandbox}::thread:${thread}` : `${sandbox}::claude`) : null;
  el.classList.toggle('agent-apistop', !!agentStopWord(stop) && st !== 'working' && st !== 'attention');

  const flash = sandbox && !thread ? doneFlashes.get(sandbox) : null;
  if (!flash) {
    el.classList.remove('agent-done');
    el.style.removeProperty('--liseret-delay');
  } else if (!el.classList.contains('agent-done')) {
    // renderSidebar() rebuilds every row from an HTML string, so a row created
    // during a flash starts with a fresh animation and would replay the sweep
    // from the top on each re-render. A negative delay drops it straight into
    // the point the others are at. Only on the way in: re-assigning the delay
    // to an element already animating would restart it.
    el.style.setProperty('--liseret-delay', `${flash.at - Date.now()}ms`);
    el.classList.add('agent-done');
  }
}

function applyAgentStates() {
  // The sandbox whose terminal is actually being read: the focused pane's, in
  // `claude` mode, in a focused window. The window condition matters: a
  // background tab still has a focused pane and nobody reading it, and a
  // summons raised then is exactly the one that must survive until you return.
  // A sandbox rather than a pane, since reading it settles every strip that
  // speaks for it, and it is what `announceWatching` tells the daemon.
  const focused = panes[focusedPane];
  const watchedSandbox = document.hasFocus() && focused?.mode === 'claude'
    ? focused.sandbox || null
    : null;
  // A bash pane is a shell you drive yourself: no agent, so nothing to show.
  panes.forEach(p => p.mode === 'thread'
    ? paintLiseret(p.el, p.sandbox, watchedSandbox, p.thread)
    : paintLiseret(p.el, p.mode === 'claude' ? p.sandbox : null, watchedSandbox));
  listEl.querySelectorAll('.sbx-item')
    .forEach(row => paintLiseret(row, row.dataset.name, watchedSandbox));

  if (typeof renderThreadViews === 'function') renderThreadViews();
  announceWatching(watchedSandbox);
}

// Tell the daemon which terminal is being read, so the island can retire a
// notification for a session already looked at (`/api/watching`). Only on
// change (the signal is an arrival, not a state), and never for "none", which
// has no consumer and would make a tab that merely lost focus chatter.
let announcedWatch = null;
function announceWatching(sandbox) {
  if (sandbox === announcedWatch) return;
  announcedWatch = sandbox;
  if (!sandbox) return;
  postJson('/api/watching', { sandbox }).catch(() => {});
}

// Every element currently standing in for `sandbox`: the panes showing its
// agent, and its sidebar row.
function liseretElements(sandbox) {
  const els = panes.filter(p => p.sandbox === sandbox && p.mode === 'claude').map(p => p.el);
  const row = listEl.querySelector(`.sbx-item[data-name="${CSS.escape(sandbox)}"]`);
  if (row) els.push(row);
  return els;
}

function flashDone(sandbox) {
  clearTimeout(doneFlashes.get(sandbox)?.timer);
  // Re-adding a class an element already carries does not restart its
  // animation, so back-to-back turns would land only the first sweep. Clearing
  // it and reading a layout property forces the reflow that arms the next one.
  liseretElements(sandbox).forEach(el => {
    el.classList.remove('agent-done');
    el.style.removeProperty('--liseret-delay');
    void el.offsetWidth;
  });
  doneFlashes.set(sandbox, {
    at: Date.now(),
    timer: setTimeout(() => { doneFlashes.delete(sandbox); applyAgentStates(); }, DONE_FLASH_MS),
  });
  applyAgentStates();
}

// `seed` marks the initial snapshot: those states are already true rather than
// freshly reached, so a session that has been idle since yesterday must not
// flash green just because you reloaded the tab.
//
// A thread's hooks report the same mode as the agent's: they are the same
// `claude`, reading the same settings. Its working directory is what tells it
// apart, and filing it under its own key is what stops a busy thread from
// painting the agent's pane and sidebar row as busy.
//
// The thread's own name comes first: sbxw starts it with SBXW_THREAD and the
// status hook sends that as `thread`. The worktree is the fallback for hooks
// older than that, but never a shared plan's: `team-<plan>` holds every thread
// of that plan and is none of them; read as a thread, it became a phantom one
// whose pane started a second session there.
function threadOfSession(info) {
  if (info?.thread) return info.thread;
  const m = /\/\.sbxw-worktrees\/([a-z0-9-]+)(?:\/|$)/.exec(info?.cwd || '');
  return m && !/^team-p-[0-9a-f]+$/.test(m[1]) ? m[1] : null;
}

function ingestSession(info, seed = false) {
  if (!info || !info.sandbox) return;
  const mode = info.mode || 'claude';
  const thread = mode === 'claude' ? threadOfSession(info) : null;
  const key = thread ? `${info.sandbox}::thread:${thread}` : `${info.sandbox}::${mode}`;
  const prev = agentStates.get(key);
  // An agent that speaks is in a running sandbox, whatever the list said
  // when it was last read.
  if (!seed && info.state !== 'exited' && typeof sandboxes !== 'undefined') {
    const row = sandboxes.find(s => s.name === info.sandbox);
    if (row && row.status !== 'running') expectRunning(info.sandbox);
  }
  // Why its last turn ended on an API error, until the next one. The
  // sandbox row speaks for the main session: drawn again when that changes.
  const hadStop = JSON.stringify(agentStops.get(key) || null);
  if (info.state !== 'exited' && info.stopped) agentStops.set(key, info.stopped);
  else agentStops.delete(key);
  if (!thread && hadStop !== JSON.stringify(agentStops.get(key) || null) && typeof renderSidebar === 'function') renderSidebar();
  if (info.state === 'exited') agentStates.delete(key);
  // A main session that ended takes its lead role with it.
  if (info.state === 'exited' && !thread && typeof refreshLeads === 'function') refreshLeads();
  else agentStates.set(key, info.state);
  // "Finished thinking" is a transition, not a state: `idle` is also where a
  // session sits between prompts, and that is not news.
  if (!seed && !thread && info.state === 'idle' && (prev === 'working' || prev === 'attention'))
    flashDone(info.sandbox);
  // A thread that ended leaves its tab and its sidebar row: ask the daemon
  // which are still open rather than guess from one event.
  if (thread && info.state === 'exited' && typeof refreshThreadList === 'function') refreshThreadList(info.sandbox);
  applyAgentStates();
}

fetch('/api/sessions')
  .then(r => r.json())
  .then(list => list.forEach(i => ingestSession(i, true)))
  .catch(() => {});

sbxwStream.addEventListener('session', ev => {
  try { ingestSession(JSON.parse(ev.data)); } catch (_) {}
});

// A thread closed for good, by whoever: its panes and row go (panes.js).
sbxwStream.addEventListener('thread-closed', ev => { onThreadClosed(ev.data); });

// A sandbox started, finished or failed to write its code map, the one piece
// of agent work sbxw starts itself, in a session with no pane to watch. Painted
// by `applyCodemapRun` (in /js/sandboxes.js) onto the sandbox's row and a
// corner card; the snapshot below is what a tab reloaded mid-run rebuilds from,
// since a stream only carries what happens after you connect to it.
sbxwStream.addEventListener('codemap', ev => {
  try { applyCodemapRun(JSON.parse(ev.data)); } catch (_) {}
});

fetch('/api/codemap')
  .then(r => r.json())
  .then(list => list.forEach(run => applyCodemapRun(run, true)))
  .catch(() => {});

// Leaving the tab un-watches the focused pane, coming back watches it again,
// so a session that raised `attention` while you were elsewhere is still
// flagged when you return, and stops being flagged the moment you read it.
window.addEventListener('focus', applyAgentStates);
window.addEventListener('blur', applyAgentStates);

// Coming back to the tab reconciles every pane's size against the live PTY
// instead of blindly re-announcing it. A PTY is shared by everyone watching
// that sandbox, so the one thing this tab cannot notice while it is away is
// somebody else resizing it; no box changes here, and the observer has
// nothing to fire on. But forgetting what every socket was told (nulling
// `sentSize` outright) made *every* pane re-announce on *every* return,
// whether or not its size actually moved, and after a long sleep or a
// reconnect, several panes come back at once. Each unnecessary resize is a
// real SIGWINCH to that sandbox's PTY, and a CLI agent (Claude Code among
// them) redraws its whole screen off the back of one: a wave of full-screen
// redraws across every open pane for no reason. `/api/ptys` reads the PTY's
// actual size, the same truth `sentSize` is meant to track, so reconcile
// against that instead of discarding it: only a pane whose size truly drifted
// while this tab was away ends up sending anything.
document.addEventListener('visibilitychange', async () => {
  if (document.hidden) return;
  let live = new Map();
  try {
    const res = await fetch('/api/ptys');
    live = new Map((await res.json()).map(e => [e.key, e]));
  } catch (_) { /* fall back to each pane's last-known sentSize below */ }
  panes.slice(0, paneCount).forEach(p => {
    // A socket with size frames already knows the PTY's size (applyPtySize),
    // and sentSize stays what this pane asked for.
    if (!p.ws || p.ws.ptySize) return;
    const entry = p.sandbox ? live.get(`${p.sandbox}::${p.mode}`) : null;
    if (entry && entry.cols != null && entry.rows != null)
      p.ws.sentSize = `${entry.cols}x${entry.rows}`;
  });
  refitPanes('tab visible');
});

// ── Init ──────────────────────────────────────────────────────────────────
// Last in the last script, and it has to stay there: laying out the panes
// paints the liserets, which reads the module-level state above (`announcedWatch`
// and friends). Booting from the top of this file would run that before those
// `let`s are initialised: a TDZ ReferenceError, not an `undefined` to shrug
// off. Function declarations hoist, top-level bindings do not.
(async () => {
  const maxPanes = computeMaxPanes();
  renderLayoutSwitch(maxPanes);
  const saved = loadLayout();
  const n = (saved?.n >= 1 && saved?.n <= maxPanes) ? saved.n : 1;
  setLayout(n);
  await loadSandboxes();
  // A layout saved when the monitor still opened in a pane leaves that pane
  // empty: the monitor is a modal now.
  const exists = name => name !== MONITOR_SANDBOX && sandboxes.some(s => s.name === name);

  if (saved?.panes?.length) {
    // Restore saved pane connections for sandboxes that still exist.
    let connected = false;
    saved.panes.slice(0, n).forEach((state, i) => {
      if (state.sandbox && exists(state.sandbox)) {
        connectPane(i, state.sandbox, state.mode || 'claude', state.thread || null);
        connected = true;
      }
    });
    if (!connected) {
      // No saved sandbox exists anymore; fall back to default.
      const initial = (INITIAL_SANDBOX && exists(INITIAL_SANDBOX)) ? INITIAL_SANDBOX : sandboxes[0]?.name;
      if (initial) {
        connectPane(0, initial);
      } else {
        document.getElementById('pconn-0').textContent =
          sandboxes.length ? 'select a sandbox →' : 'create a sandbox with ＋';
        panes[0].term.write('\r\n  \x1b[90mNo sandbox attached. Pick one from the sidebar, or create a new one with ＋.\x1b[0m\r\n');
      }
    }
  } else {
    // No saved layout: use default behaviour.
    const initial = (INITIAL_SANDBOX && exists(INITIAL_SANDBOX)) ? INITIAL_SANDBOX : sandboxes[0]?.name;
    if (initial) {
      connectPane(0, initial);
    } else {
      document.getElementById('pconn-0').textContent =
        sandboxes.length ? 'select a sandbox →' : 'create a sandbox with ＋';
      panes[0].term.write('\r\n  \x1b[90mNo sandbox attached. Pick one from the sidebar, or create a new one with ＋.\x1b[0m\r\n');
    }
  }
  // The saved layout comes back as it was left, not regrouped: its order may
  // be one a person dragged the panes into (see movePane).
  // A `#sandbox=<name>` fragment (e.g. opened from the macOS notch companion)
  // wins over the restored layout: attach that sandbox to the focused pane.
  applySandboxHash();
})();
