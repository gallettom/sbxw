// ── Multi-pane state ──────────────────────────────────────────────────────
let panes = [];
let focusedPane = 0;
let paneCount = 1;

// Agent activity per session, painted on each pane's liseret. Declared up here
// with the rest of the pane state, and not beside the `/api/stream` subscriber
// that feeds it at the bottom of the script: `connectPane` and `setPaneMode`
// read these, and a `const` is in its temporal dead zone until the top-level
// body reaches it. See the "Agent activity" section for what fills them.
const agentStates = new Map();  // "<sandbox>::<mode>" -> "working"|"idle"|"attention"
// Same keys: why the session's last turn ended on an API error (a usage
// limit, a burst limit, another error), its `stopped`, until its next turn.
const agentStops = new Map();
const doneFlashes = new Map();  // sandbox -> { at: epoch ms, timer } for the green flash
const DONE_FLASH_MS = 4500;     // keep in step with the liseret-land durations

// ── Grid layout (dynamic pane count) ────────────────────────────────────
// Four panes are always offered whatever the window size; beyond that a pane
// is offered only if it stays genuinely usable. MIN_PANE_W x MIN_PANE_H is
// sized for a comfortably readable terminal rather than a technically visible
// one, and MAX_PANES_ABS stops the picker proposing a 16-up grid.
const MIN_PANE_W = 480;
const MIN_PANE_H = 320;
const BASELINE_PANES = 4;
const MAX_PANES_ABS = 12;

// Near-square arrangement: e.g. n=5 -> 3 cols x 2 rows.
function gridDimsFor(n) {
  const cols = Math.ceil(Math.sqrt(n));
  const rows = Math.ceil(n / cols);
  return { cols, rows };
}

function computeMaxPanes() {
  const mainEl = document.getElementById('main-area');
  const w = mainEl.clientWidth || window.innerWidth;
  const h = mainEl.clientHeight || window.innerHeight;
  let max = BASELINE_PANES;
  for (let n = BASELINE_PANES + 1; n <= MAX_PANES_ABS; n++) {
    const { cols, rows } = gridDimsFor(n);
    if (w / cols < MIN_PANE_W || h / rows < MIN_PANE_H) break;
    max = n;
  }
  return max;
}

// Applies the grid template for n panes, distributing an incomplete last
// row's columns as evenly as possible across its panes (e.g. 5 panes on a
// 3-column grid gives a full top row and a 2-pane bottom row split 2/1).
function applyGridTemplate(n) {
  const mainEl = document.getElementById('main-area');
  const { cols, rows } = gridDimsFor(n);
  mainEl.className = 'main';
  // minmax(0, …), not a bare 1fr (which is minmax(auto, 1fr)): a terminal's
  // canvas has a fixed width, and with an `auto` floor it widened its own
  // column and squeezed an empty neighbour down to a sliver.
  mainEl.style.gridTemplateColumns = `repeat(${cols}, minmax(0, 1fr))`;
  mainEl.style.gridTemplateRows = `repeat(${rows}, minmax(0, 1fr))`;

  panes.forEach(p => { p.el.style.gridColumn = ''; });

  const fullRows = Math.floor(n / cols);
  const remainder = n - fullRows * cols;
  if (remainder > 0) {
    const startIdx = fullRows * cols;
    let colCursor = 1;
    for (let i = startIdx; i < n; i++) {
      const remainingItems = n - i;
      const remainingCols = cols - (colCursor - 1);
      const span = Math.max(1, Math.round(remainingCols / remainingItems));
      panes[i].el.style.gridColumn = `${colCursor} / span ${span}`;
      colCursor += span;
    }
  }
  schedulePaintGroups();
}

function updateLayoutSwitchLabel() {
  const label = document.getElementById('layout-switch-label');
  if (label) label.textContent = String(paneCount);
}

function closeLayoutSwitchPanel() {
  const panel = document.getElementById('layout-switch-panel');
  const trigger = document.getElementById('layout-switch-btn');
  panel.hidden = true;
  trigger.classList.remove('open');
  trigger.setAttribute('aria-expanded', 'false');
}

function renderLayoutSwitch(max) {
  const panel = document.getElementById('layout-switch-panel');
  panel.innerHTML = '';
  for (let i = 1; i <= max; i++) {
    const btn = document.createElement('button');
    btn.textContent = String(i);
    btn.dataset.n = String(i);
    if (i === paneCount) btn.classList.add('active');
    btn.addEventListener('click', () => {
      setLayout(i);
      closeLayoutSwitchPanel();
    });
    panel.appendChild(btn);
  }
  updateLayoutSwitchLabel();
}

// Recompute how many panes fit, refresh the picker, and shrink the current
// layout if the window no longer has room for it.
function updateLayoutSwitch() {
  const max = computeMaxPanes();
  renderLayoutSwitch(max);
  if (paneCount > max) setLayout(max);
}

function mouseToCell(e, pane) {
  const el = pane.termEl;
  if (!el) return null;
  const cols = pane.term.cols || 80;
  const rows = pane.term.rows || 24;
  // Measure `.xterm-screen`, not the pane container. The fit addon rounds rows
  // down, so the container keeps up to a row of slack at the bottom: dividing
  // its height gives too tall a cell and the selection drifts above the pointer,
  // worsening down the pane. `.xterm-screen` is exactly cols×rows cells, and its
  // rect also excludes the scrollbar the container counts as columns.
  const screen = el.querySelector('.xterm-screen');
  const r    = (screen || el).getBoundingClientRect();
  const cw   = r.width  / cols;
  const ch   = r.height / rows;
  if (!cw || !ch) return null;
  const viewportY = pane.term.buffer?.active?.viewportY ?? 0;
  return {
    col: Math.max(0, Math.min(cols - 1, Math.floor((e.clientX - r.left) / cw))),
    row: Math.max(0, Math.min(rows - 1, Math.floor((e.clientY - r.top)  / ch))) + viewportY,
  };
}

// ── Input hold (Jarvis's high-risk proposals) ────────────────────────────
// While Jarvis shows a high-risk proposal (jarvis.js, setPaneInputHold), no
// terminal takes anything from the person: what is read must not be typed
// over by an agent's prompt beside it, and a key meant for the dialog must
// not land in a terminal. Two places, each the one path of its kind:
//
// * Every pane socket's `send` (holdPaneSocket, at the one place a pane's
//   socket is made). Input to a PTY is a binary frame, whoever sends it:
//   xterm's keys, pastes and mouse reports (onData), dictation, a pasted
//   image's or an upload's path. A text frame is the pane's own control
//   message (its size), which still goes.
// * One capture listener on `window`, ahead of every other handler: events
//   aimed at the terminals' area (keys, pointer, wheel, paste, drag and
//   drop) are stopped there, and a pasted or dropped file is stopped
//   anywhere, since an image paste uploads to the focused pane wherever it
//   lands (sandboxes.js).
//
// The scrim over the terminals' area says so, and a press on it does nothing.
// Low-risk proposals never hold anything. The rules are the pure functions
// first, which a node test loads on their own (BEGIN/END markers).
// BEGIN pane-hold rules
let paneInputHeld = false;
// May a pane socket send `data` now? Its own control messages (text) always.
function paneFrameAllowed(data) {
  return !paneInputHeld || typeof data === 'string';
}
const PANE_HOLD_EVENTS = [
  'keydown', 'keypress', 'keyup', 'beforeinput', 'input', 'compositionstart', 'paste', 'cut',
  'mousedown', 'mouseup', 'click', 'dblclick', 'auxclick', 'contextmenu', 'wheel',
  'pointerdown', 'pointerup', 'touchstart', 'touchend',
  'dragstart', 'dragenter', 'dragover', 'drop',
];
// Is an event of `type` stopped? `inPanes`: aimed at the terminals' area (or
// the scrim over it); `hasFiles`: it carries files (a paste or a drop).
function paneHoldStops(type, inPanes, hasFiles) {
  if (!paneInputHeld || !PANE_HOLD_EVENTS.includes(type)) return false;
  if (inPanes) return true;
  return (type === 'paste' || type === 'drop' || type === 'dragover') && hasFiles;
}
// A pane socket whose input goes through the hold.
function holdPaneSocket(ws) {
  const send = ws.send.bind(ws);
  ws.send = data => { if (paneFrameAllowed(data)) send(data); };
  return ws;
}
// END pane-hold rules

function eventHasFiles(e) {
  const t = e.clipboardData || e.dataTransfer;
  if (!t) return false;
  if (t.files && t.files.length) return true;
  return [...(t.items || [])].some(i => i.kind === 'file') || [...(t.types || [])].includes('Files');
}
for (const type of PANE_HOLD_EVENTS) {
  window.addEventListener(type, e => {
    if (!paneInputHeld) return;
    const area = document.getElementById('main-area');
    const inPanes = !!(area && e.target instanceof Node && area.contains(e.target));
    if (!paneHoldStops(e.type, inPanes, eventHasFiles(e))) return;
    e.preventDefault();
    e.stopImmediatePropagation();
  }, { capture: true, passive: false });
}

let paneHoldReturn = null; // what had the focus when the hold began
// Hold or free every terminal. `focusTo`: what takes the focus while held (the
// proposal's controls). Freed, the focus goes back where it was.
function setPaneInputHold(on, focusTo) {
  on = !!on;
  if (on === paneInputHeld) return;
  const area = document.getElementById('main-area');
  if (on) {
    const had = document.activeElement;
    paneHoldReturn = had && had !== document.body ? had : null;
    paneInputHeld = true;
    let scrim = document.getElementById('pane-hold-scrim');
    if (!scrim && area) {
      scrim = document.createElement('div');
      scrim.id = 'pane-hold-scrim';
      scrim.className = 'pane-hold-scrim';
      scrim.setAttribute('role', 'note');
      scrim.innerHTML = '<span class="pane-hold-note">Terminals are held while you review Jarvis\'s high-risk proposal</span>';
      area.append(scrim);
    }
    if (scrim) scrim.hidden = false;
    area?.classList.add('input-held');
    if (area?.contains(document.activeElement)) document.activeElement.blur();
    focusTo?.focus({ preventScroll: true });
  } else {
    paneInputHeld = false;
    const scrim = document.getElementById('pane-hold-scrim');
    if (scrim) scrim.hidden = true;
    area?.classList.remove('input-held');
    const back = paneHoldReturn;
    paneHoldReturn = null;
    if (back?.isConnected) back.focus({ preventScroll: true });
    else panes[focusedPane]?.term?.focus();
  }
}
function paneInputHoldActive() { return paneInputHeld; }

// The pane files feature (pane-files.js) must never stop a pane from being
// built: a failure there is reported once, with a fixed message (no pane text,
// no path), and the terminal still works.
let paneFilesFailed = false;
function paneFilesTry(fn) {
  try { fn(); } catch {
    if (!paneFilesFailed) { paneFilesFailed = true; console.error('sbxw: pane file links and drop are unavailable'); }
  }
}

function createPane(index) {
  const el = document.createElement('div');
  el.className = 'pane';
  el.id = `pane-${index}`;
  el.innerHTML = `
    <div class="pane-bar" draggable="true">
      <span class="dot term-disconnected" id="pdot-${index}" title="Terminal connection"></span>
      <span class="sandbox-label" id="plabel-${index}">—</span>
      <!-- Beside the name, not over with SSH/Env/Reconnect on the right: those
           act on the *session* in this pane, while a project is a fact about
           the sandbox the name belongs to: the same workspace, whichever pane
           happens to be showing it. -->
      <button class="pane-btn pane-files-btn" id="pfiles-${index}" disabled
              title="Project: this sandbox's code map and the deliverables under .sbxw-artifacts/">
        <svg width="12" height="12" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.3" stroke-linejoin="round"><path d="M1.5 3.5h4l1.2 1.6h7.3a.5.5 0 0 1 .5.5v7a.5.5 0 0 1-.5.5h-12a.5.5 0 0 1-.5-.5v-9a.5.5 0 0 1 .5-.5z"/></svg><span class="files-word">Project</span>
      </button>
      <span class="conn-label" id="pconn-${index}"></span>
      <span class="size-label" id="psize-${index}" hidden
            title="Another window (a tab or the desktop app) sets this terminal's size, so it is drawn smaller to show whole. Type or click in it to take the size back."></span>
      <button type="button" class="role-chip" id="prole-${index}" hidden
              title="Click to choose this group's colour; right-click to reset it"></button>
      <button class="pane-btn pane-plan-btn" id="pplan-${index}" hidden
              title="This lead's plan is waiting for you">Review plan</button>
      <button class="pane-btn pane-plan-btn" id="pmerge-${index}" hidden
              title="This lead's threads are reviewed and ready to merge">Merge</button>
      <button class="pane-btn pane-thread-close" id="pthreadclose-${index}" hidden
              title="Close this thread: stop it, remove its worktree, and its branch">Close thread</button>
      <!-- Team mode is a state of the main session, turned on and off, so it
           sits with the pane's other work (Project, the plan), left of the
           spacer, and last before it, so showing it on demand moves nothing
           else. -->
      <button class="pane-btn pane-main-action pane-lead-toggle" id="plead-${index}" aria-pressed="false" title="Team mode: make this sandbox's main session plan the work into threads, have you approve the plan, and follow them; it stops coding itself">★<span class="mode-word"> Team mode</span> <span class="lead-state">Off</span></button>
      <!-- Every Claude session of this sandbox in one menu, in two kinds: those
           in the main checkout (main, and sessions beside it) and those in a
           worktree of their own (threads). The one picked takes this pane's
           place: the same terminal, another session. On a thread's pane too,
           since it switches back to main as readily as the other way round. -->
      <button class="pane-btn pane-main-action pane-sessions-btn" id="psessions-${index}" hidden aria-haspopup="menu" aria-expanded="false" title="Sessions: every Claude session in this sandbox, in the main checkout or a worktree of its own; open a new one, or pick one to show it in this pane">⑂<span class="mode-word"> Sessions</span><span class="session-count" hidden></span></button>
      <span class="spacer"></span>
      <!-- Dictation: hold it (or F9 in the focused pane) and speak; the words
           are typed into this terminal as if from the keyboard. See
           concierge.js, Dictation. -->
      <button class="pane-btn pane-dictate-btn" id="pdictate-${index}" data-pane="${index}" title="Click to dictate into this terminal, click again to type it (or hold F9 in the focused pane); end with “entrée” to press Enter" aria-label="Dictate"><svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><rect x="9" y="3" width="6" height="11" rx="3"/><path d="M5 11a7 7 0 0 0 14 0M12 18v3"/></svg></button>
      <!-- Remote control, SSH, Env and Reconnect behind one ⋯: each is done now
           and then, and their words were what a narrow pane ran out of room for
           first. The menu itself is one element for every pane (see
           togglePaneMenu). A dot on it says Remote control is on. -->
      <button class="pane-btn pane-session-btn pane-more-btn" id="pmore-${index}" aria-haspopup="menu" aria-expanded="false" title="Remote control, SSH, environment file, reconnect" aria-label="More actions"><svg width="13" height="13" viewBox="0 0 16 16" fill="currentColor" aria-hidden="true"><circle cx="3" cy="8" r="1.5"/><circle cx="8" cy="8" r="1.5"/><circle cx="13" cy="8" r="1.5"/></svg></button>
      <button class="pane-btn pane-session-btn pane-refresh-btn" id="prefresh-${index}" title="Rebuild this pane's terminal from scratch: it fixes a broken layout that Reconnect alone can't, by destroying and recreating the terminal widget (then reconnecting)">↻</button>
      <div class="mode-switch" role="tablist">
        <!-- The word is wrapped so a narrow pane can drop it and keep the
             glyph, which carries the mode on its own (see app.css). -->
        <button class="mode-btn active" data-mode="claude" title="Claude" aria-label="Claude"><span class="main-tab-mark" aria-hidden="true">✦</span><span class="mode-word main-tab-word"> Claude</span></button>
        <button class="mode-btn" data-mode="thread" title="Thread: another Claude session in this sandbox, in a git worktree and branch of its own" aria-label="Thread">⑂<span class="mode-word"> Thread</span></button>
        <button class="mode-btn" data-mode="bash" title="Bash" aria-label="Bash">❯<span class="mode-word"> Bash</span></button>
      </div>
      <button class="pane-close-btn" id="pclose-${index}" title="Close pane" style="display:none">✕</button>
    </div>
    <div class="pane-term" id="pterm-${index}"></div>`;
  document.getElementById('main-area').appendChild(el);

  const termEl = document.getElementById(`pterm-${index}`);

  const pane = {
    index, el, termEl,
    ws: null, sandbox: null, mode: 'claude',
    // Name of the thread shown, when `mode` is 'thread'.
    thread: null,
    // Remote control of the session shown: true, false, or null (not known).
    remote: null,
    // Its sandbox's agent has no Remote control (paintMainTab).
    noRemote: false,
    lastSelection: '',
    getLastSelection: () => pane.lastSelection,
  };

  // Builds pane.term/pane.fit and wires them up. Split out of createPane so
  // recreatePaneTerminal() can call it again on a pane that already exists,
  // to throw away a terminal whose internal state (not just its content) has
  // gone bad: something reconnecting the socket into the same xterm
  // instance can never fix.
  setupTerminal(pane);
  // Files dropped on the pane are uploaded and their paths typed (pane-files.js).
  paneFilesTry(() => paneDropMount(pane));

  // Focus pane on click inside it
  el.addEventListener('mousedown', () => setFocusedPane(index));
  // A click in the terminal takes the PTY's size back, as typing does
  // (claimPaneSize). On termEl, which outlives a rebuilt terminal.
  termEl.addEventListener('mousedown', () => claimPaneSize(pane), true);

  // Mode buttons
  // A main pane switches between Claude and Bash, beside the Sessions menu
  // and the Team mode toggle. A thread's pane switches between Thread and Bash,
  // both about *that* thread: its agent, and a shell in its worktree; see
  // applyPaneChrome.
  const [claudeBtn, threadBtn, bashBtn] = el.querySelectorAll('.mode-btn');
  const leadBtn = document.getElementById(`plead-${index}`);
  claudeBtn.addEventListener('click', () => {
    if (pane.mode !== 'claude' && pane.sandbox) connectPane(index, pane.sandbox, 'claude');
    else setPaneMode(index, 'claude');
  });
  bashBtn.addEventListener('click', () => {
    if (pane.mode !== 'bash' && pane.sandbox) connectPane(index, pane.sandbox, 'bash', pane.thread);
    else setPaneMode(index, 'bash');
  });
  threadBtn.addEventListener('click', () => {
    if (!pane.sandbox || pane.sandbox === MONITOR_SANDBOX) return;
    if (pane.thread) { if (pane.mode !== 'thread') connectPane(index, pane.sandbox, 'thread', pane.thread); }
    else openThread(index);
  });
  leadBtn.addEventListener('click', () => {
    if (pane.sandbox && pane.sandbox !== MONITOR_SANDBOX && !pane.thread) startLead(index);
  });
  document.getElementById(`psessions-${index}`).addEventListener('click', () => toggleSessionMenu(index));
  document.getElementById(`pplan-${index}`).addEventListener('click', () => {
    if (pane.sandbox && typeof openPendingPlan === 'function') openPendingPlan(pane.sandbox);
  });
  document.getElementById(`pmerge-${index}`).addEventListener('click', () => {
    if (pane.sandbox && typeof openMergePlan === 'function') openMergePlan(pane.sandbox);
  });

  document.getElementById(`pmore-${index}`).addEventListener('click', () => togglePaneMenu(index));
  document.getElementById(`prefresh-${index}`).addEventListener('click', () => recreatePaneTerminal(index));
  document.getElementById(`pthreadclose-${index}`).addEventListener('click', () => closeThread(index));
  document.getElementById(`pclose-${index}`).addEventListener('click', () => closePane(index));
  document.getElementById(`pfiles-${index}`).addEventListener('click', () => {
    if (pane.sandbox) openFilesModal(pane.sandbox);
  });

  return pane;
}

let oscCopyFailed = false;

// ── An OSC 52 copy: done, offered or dropped, by size ────────────────────
// What a sandbox prints is the agent's, but the person here is a developer
// who copies out of the agent's terminal all day (Claude Code's own copy is
// OSC 52), so a click on every copy would be too much. Three tiers, by
// decoded size:
// - up to OSC_COPY_QUIET_MAX: copied at once, with a one-line "Copied" toast
//   so a copy nobody asked for is still noticed. A short text is read
//   before it is run.
// - up to OSC_COPY_MAX: offered. A card names the sandbox and the size,
//   shows the start of the text with its control characters made visible,
//   and copies only when Copy is clicked: a long text is not read whole,
//   so it is shown first. One offer at a time; a newer one replaces it.
// - above: dropped, with a notice.
const OSC_COPY_QUIET_MAX = 4 * 1024;
const OSC_COPY_MAX = 100 * 1024;
const OSC_PREVIEW_CHARS = 80;
let oscOffer = null;

const oscSize = n => (n < 1024 ? `${n} B` : `${(n / 1024).toFixed(1)} KB`);

// Newlines, tabs, C0/C1 controls, DEL and the invisible characters (the one
// list, invisible.js) are shown as visible marks, so the preview is what will
// be pasted.
function oscPreview(text) {
  const shown = [...text.slice(0, OSC_PREVIEW_CHARS * 2)].slice(0, OSC_PREVIEW_CHARS).map(c => {
    const n = c.codePointAt(0);
    if (c === '\n') return '↵';
    if (c === '\r') return '␍';
    if (c === '\t') return '⇥';
    if (n < 0x20) return String.fromCodePoint(0x2400 + n);
    if (n === 0x7f) return '␡';
    if ((n >= 0x80 && n <= 0x9f) || invisibleCode(n)) return '�';
    return c;
  }).join('');
  return [...text].length > OSC_PREVIEW_CHARS ? shown + '…' : shown;
}

function oscCopy(sandbox, text, bytes) {
  copyQuiet(text).then(ok => {
    if (ok) { showToast(`Copied ${oscSize(bytes)} from ${sandbox || 'the sandbox'}`, 'ok'); return; }
    // Once per tab: the reason is the address the page was opened on or the
    // browser's rules, and neither changes between one copy and the next.
    if (oscCopyFailed) return;
    oscCopyFailed = true;
    showToast('The browser refused a clipboard copy from the sandbox', 'error');
  });
}

function offerOscCopy(sandbox, text, bytes) {
  if (oscOffer) oscOffer.remove();
  const box = document.createElement('div');
  box.className = 'paste-toast show';
  box.setAttribute('role', 'alertdialog');
  // .paste-toast is a passive one-liner; this one takes clicks and wraps.
  Object.assign(box.style, {
    bottom: '120px', pointerEvents: 'auto', whiteSpace: 'normal',
    flexDirection: 'column', alignItems: 'stretch', maxWidth: 'min(520px, 90vw)',
  });
  const head = document.createElement('div');
  head.textContent = `${sandbox || 'A sandbox'} wants to copy ${oscSize(bytes)} to your clipboard:`;
  const preview = document.createElement('code');
  preview.textContent = oscPreview(text);
  Object.assign(preview.style, { whiteSpace: 'pre-wrap', wordBreak: 'break-all', opacity: '.85' });
  const row = document.createElement('div');
  Object.assign(row.style, { display: 'flex', gap: '.45rem', justifyContent: 'flex-end' });
  const no = document.createElement('button');
  no.className = 'btn-cancel';
  no.textContent = 'Dismiss';
  const yes = document.createElement('button');
  yes.className = 'btn-cancel';
  yes.textContent = 'Copy';
  row.append(no, yes);
  box.append(head, preview, row);

  const close = () => { clearTimeout(timer); box.remove(); if (oscOffer === box) oscOffer = null; };
  const timer = setTimeout(close, 30000);
  no.addEventListener('click', close);
  yes.addEventListener('click', () => { close(); oscCopy(sandbox, text, bytes); });
  document.body.append(box);
  oscOffer = box;
}

// Builds a fresh xterm Terminal (+ addons) into `pane.termEl` and points
// pane.term/pane.fit at it. Called once from createPane, and again from
// recreatePaneTerminal() on an existing pane, so every wire-up here must
// read `pane.*` rather than close over locals that a second call would
// shadow instead of replace.
const TERM_FONT_SIZE = 13;
function setupTerminal(pane) {
  const term = new Terminal({
    cursorBlink: true, fontSize: TERM_FONT_SIZE,
    // Decorations (the status pills, emphasis.js) are xterm's proposed API.
    allowProposedApi: true,
    fontFamily: 'ui-monospace, SFMono-Regular, Menlo, monospace',
    // The picked colour (term-color.js); --c-term paints the padding around
    // it, so the terminal and its tile stay one colour, not two.
    theme: termTheme(),
    scrollback: 10000,
    // OSC 8 hyperlinks are the sandbox's: only web links open, in a tab
    // that cannot reach back to this page.
    linkHandler: {
      allowNonHttpProtocols: false,
      activate: (_e, uri) => {
        if (/^https?:\/\//i.test(uri)) window.open(uri, '_blank', 'noopener,noreferrer');
      },
    },
  });
  const fit = new FitAddon.FitAddon();
  term.loadAddon(fit);
  if (typeof CanvasAddon !== 'undefined') term.loadAddon(new CanvasAddon.CanvasAddon());
  term.open(pane.termEl);
  // File paths in the output: Cmd/Ctrl + click opens them in the Files tab
  // (pane-files.js).
  paneFilesTry(() => paneLinksAttach(term, pane));
  // Status pills over `[[Done]]` and its kind, for the sandbox shown now.
  pane.emphasis = window.sbxwEmphasis?.attach(term, () => pane.sandbox) || null;

  term.onSelectionChange(() => { const s = term.getSelection(); if (s) pane.lastSelection = s; });

  // ── Clipboard writes from inside the sandbox (OSC 52) ───────────────────
  // A program in the PTY has no clipboard within reach: the sandbox's `xclip`
  // and `wl-paste` are shims that only *read* images back out (`sbx-clipboard`),
  // and a write to them exits 0 having copied nothing, which is how an agent
  // reports "copied 7 chars to clipboard" while the user's clipboard never
  // changes. OSC 52 is the sequence that asks the *terminal* to do the copy
  // instead, and through this browser it is the one path out of the sandbox
  // that ends on the user's own clipboard. Claude Code, vim's `"+y` and tmux
  // all emit it; nothing was listening.
  //
  // It also covers the case the pane's own copy-on-select cannot: while a TUI
  // holds mouse tracking, xterm makes no selection to copy, so the double-click
  // is the app's and the clipboard write has to come from the app too.
  //
  // Writes only. The read form (`52;c;?`) replies down the PTY, handing
  // whatever the user is carrying (a password out of a manager, say) to any
  // program that asks for it, or to any file that happens to be `cat`ed.
  //
  // And only a short write is done at once, with a toast saying so; a longer
  // one is offered first (`offerOscCopy`), so a `cat`ed file cannot quietly
  // fill the clipboard with more than the person could have read.
  // ── A repaint must not take the selection away ──────────────────────────
  // xterm clears the selection every time the program re-declares its mouse
  // mode: `CoreMouseService`'s `activeProtocol` setter fires `onProtocolChange`
  // unconditionally, and `Terminal` answers that by calling
  // `SelectionService.disable()`, whose first line is `clearSelection()`. An
  // agent's TUI re-sends `?1000;1002;1003;1006h` on essentially every repaint:
  // 115 times in one 256 KB replay of a live session, so a selection could not
  // outlive the next line of output arriving behind it.
  //
  // A real terminal resets nothing when a program re-declares a mode it already
  // has, so neither does this one: the setter is made idempotent, and a genuine
  // change still goes through untouched. Reaching into `_core` is the price;
  // the guard below keeps a future xterm that renames this from throwing.
  //
  // This must stay *after* `term.open()`: xterm ends `_bindMouse` with a
  // deliberate self-assignment ("force initial onProtocolChange so we dont miss
  // early mouse requests"), and that one has to fire to wire up the mouse
  // listeners. Patched before open, it would be the one assignment we skip.
  const mouse = term._core?.coreMouseService;
  const proto = mouse && Object.getOwnPropertyDescriptor(Object.getPrototypeOf(mouse), 'activeProtocol');
  if (proto?.get && proto?.set) {
    Object.defineProperty(mouse, 'activeProtocol', {
      configurable: true,
      get: () => proto.get.call(mouse),
      set: v => { if (v !== proto.get.call(mouse)) proto.set.call(mouse, v); },
    });
  }

  term.parser.registerOscHandler(52, payload => {
    const b64 = payload.slice(payload.indexOf(';') + 1);
    if (!b64 || b64 === '?') return true;
    // Measured before decoding: base64 is 4 characters per 3 bytes.
    if (b64.length > Math.ceil(OSC_COPY_MAX / 3) * 4) {
      showToast(`${pane.sandbox || 'A sandbox'} tried to copy ${oscSize(Math.floor(b64.length * 3 / 4))} to the clipboard: more than ${oscSize(OSC_COPY_MAX)}, dropped`, 'error');
      return true;
    }
    let text = '';
    try {
      // base64 → bytes → UTF-8. `atob` alone stops at Latin-1 and would turn
      // every accented character into two.
      text = new TextDecoder().decode(Uint8Array.from(atob(b64), c => c.charCodeAt(0)));
    } catch (_) {
      return true; // Malformed payload: handled, and nothing to copy.
    }
    if (!text) return true;
    // Short: copied, and said so. Longer: offered, copied on a click.
    const bytes = new TextEncoder().encode(text).length;
    if (bytes <= OSC_COPY_QUIET_MAX) oscCopy(pane.sandbox, text, bytes);
    else if (bytes <= OSC_COPY_MAX) offerOscCopy(pane.sandbox, text, bytes);
    else showToast(`${pane.sandbox || 'A sandbox'} tried to copy ${oscSize(bytes)} to the clipboard: more than ${oscSize(OSC_COPY_MAX)}, dropped`, 'error');
    return true;
  });
  term.onData(data => {
    if (pane.ws && pane.ws.readyState === WebSocket.OPEN)
      pane.ws.send(new TextEncoder().encode(data));
  });

  pane.term = term;
  pane.fit = fit;

  // From here on the pane keeps itself fitted to its box; nothing else has to
  // remember to re-fit it after a layout change.
  observePaneSize(pane);
}

// ── Destroy-and-recreate ─────────────────────────────────────────────────
// The "layout is broken, I can't scroll history anymore" failure lives in
// xterm's own internal render/viewport state, not in the socket or the PTY:
// Reconnect already tears down and reopens the WebSocket into the *same*
// Terminal instance, and that alone doesn't clear it. So this goes further:
// dispose the whole Terminal (DOM, renderer, addons) and build a brand new
// one in its place, exactly as if the pane had just been created. The PTY
// itself is untouched; connectPane's fresh socket then replays the
// session's last 256 KB of output (see PtySession::replay in src/web.rs) to
// repaint it, so a live agent session picks back up rather than going blank.
function recreatePaneTerminal(idx) {
  const pane = panes[idx];
  if (!pane) return;
  const { sandbox, mode } = pane;

  if (pane.ws) { try { pane.ws.close(); } catch (_) {} pane.ws = null; }
  pane.emphasis?.dispose();
  pane.term.dispose();
  pane.termEl.innerHTML = '';
  pane.lastSelection = '';
  setupTerminal(pane);

  if (sandbox) connectPane(idx, sandbox, mode);
}

function setFocusedPane(idx) {
  focusedPane = idx;
  applyFocusHighlight();
  panes[idx]?.term.focus();
  // Which sandbox is being read decides whether its `attention` liseret shows
  // at all, on this pane, and on its sidebar row.
  applyAgentStates();
}

// Both highlights, painted from focusedPane alone (focusHighlight): the
// focused pane's ring and the `focused` class and colour of its sidebar row
// and session row. Called wherever either side can change: focus, a pane's
// content, a sidebar rebuild, a group's colour. Classes and one custom
// property only; a row is found by its data attributes, compared as strings.
function applyFocusHighlight() {
  const h = focusHighlight(panes.slice(0, paneCount), focusedPane);
  panes.forEach((p, i) => {
    p.el.classList.toggle('focused', i === h.pane);
    if (i === h.pane) p.el.style.setProperty('--pane-color', h.color);
    else p.el.style.removeProperty('--pane-color');
  });
  listEl.querySelectorAll('.sbx-item').forEach(row => {
    const on = h.row !== null && row.dataset.name === h.row;
    row.classList.toggle('focused', on);
    if (on) row.style.setProperty('--pane-color', h.color);
    else row.style.removeProperty('--pane-color');
  });
  listEl.querySelectorAll('.sbx-thread').forEach(b => {
    const on = h.row !== null && b.dataset.sandbox === h.row
      && (h.thread === null ? b.hasAttribute('data-main') : b.dataset.thread === h.thread);
    b.classList.toggle('focused', on);
  });
  // A sidebar rebuild is also when the sandbox list, and so a pane's agent,
  // was read again.
  paintMainTabs();
}

// The pane a sidebar click landed on, made to catch the eye: one short pulse
// of its colour (none under prefers-reduced-motion, where its focused ring
// says it alone). Restarted on a second click.
function flashPane(idx) {
  const el = panes[idx]?.el;
  if (!el) return;
  el.classList.remove('flash');
  void el.offsetWidth;
  el.classList.add('flash');
  el.addEventListener('animationend', () => el.classList.remove('flash'), { once: true });
}

function setPaneMode(idx, mode, save = true) {
  const pane = panes[idx];
  if (!pane) return;
  pane.mode = mode;
  pane.el.querySelectorAll('.mode-btn').forEach(b => b.classList.toggle('active', b.dataset.mode === mode));
  applyRemoteButton(idx);
  applyAgentStates();
  schedulePaintGroups();
  if (save) saveLayout();
}

const termSize = pane => `${pane.term.cols}x${pane.term.rows}`;

// Tell the PTY this pane's size, and record it *on the socket that carried it*.
// A send on a socket that is not open yet is dropped by the browser without a
// word, so a fresh socket having no record is the accurate starting state rather
// than a thing to remember to reset; and when `closePane` shifts a socket to
// another pane, what it was told travels with it.
function sendPaneResize(pane) {
  if (!pane.ws || pane.ws.readyState !== WebSocket.OPEN) {
    termLog(pane, 'resize DROPPED (socket not open)');
    return;
  }
  // What this pane wants: its own fit, not the size it may be drawing for
  // another window (applyPtySize). Sending that would claim the PTY at the
  // other window's size.
  const own = pane.ownSize || { cols: pane.term.cols, rows: pane.term.rows };
  pane.ws.send(JSON.stringify({ type: 'resize', cols: own.cols, rows: own.rows }));
  pane.ws.sentSize = `${own.cols}x${own.rows}`;
  termLog(pane, 'resize sent');
}

// Make the program in the PTY redraw everything, once, after a fresh socket's
// replay has gone into the terminal.
//
// The daemon replays only the last 256 KB of raw output, and a TUI like Claude
// Code redraws incrementally (changed cells only), so that tail is often diffs
// without the frame they apply to: a status line of stray digits, no box
// borders, and ↻ replays the same bytes, so it looks identical. A resize is the
// one thing that makes such a program repaint all of it (SIGWINCH), which is why
// resizing the pane "fixes" it. So we resize by one column and straight back.
// It is done for bash too: a shell prompt redraws harmlessly, and a full-screen
// program run in it (vim, htop) has the same problem.
//
// Only here, once per socket, never from a tab focus or a refit, which is the
// extra-SIGWINCH wave main.js's visibilitychange handler avoids. The replay is
// sent right after the socket opens and has no end marker, so we give it a
// moment to arrive; the repaint must land after it, or it would be drawn first
// and then overwritten by stale diffs.
const REPAINT_DELAY_MS = 150;
const REPAINT_RESTORE_MS = 75;
function nudgePaneRepaint(pane, ws) {
  setTimeout(() => {
    const live = () => pane.ws === ws && ws.readyState === WebSocket.OPEN;
    // Nothing to nudge if the socket is gone, or if the size was never announced
    // (no box to measure yet): the observer's first fit will do the announcing.
    if (!live() || pane.term.cols < 3 || termSize(pane) !== ws.sentSize) return;
    ws.send(JSON.stringify({ type: 'resize', cols: pane.term.cols - 1, rows: pane.term.rows }));
    ws.sentSize = `${pane.term.cols - 1}x${pane.term.rows}`;
    termLog(pane, 'repaint nudge sent');
    setTimeout(() => {
      // Always restore on a live socket, at whatever size the pane has by now:
      // sentSize must never be left one column short.
      if (live()) sendPaneResize(pane);
    }, REPAINT_RESTORE_MS);
  }, REPAINT_DELAY_MS);
}

// Sizing trace, off unless asked for: `sbxwTermLog()` turns it on and remembers
// across reloads, `sbxwTermLog(false)` stops it, `sbxwSizes()` prints the current
// state once. It answers the only question a terminal drawn at the wrong width
// raises: whether the mistake is in the measurement, in xterm, or in the PTY
// (`/api/ptys` answers for that last one).
let TERM_LOG = localStorage.getItem('sbxw:termlog') === '1';
function sbxwTermLog(on = true) {
  TERM_LOG = on;
  try { on ? localStorage.setItem('sbxw:termlog', '1') : localStorage.removeItem('sbxw:termlog'); } catch (_) {}
}
function termLog(pane, what, box) {
  if (!TERM_LOG) return;
  const cell = pane.term._core?._renderService?.dimensions?.css?.cell;
  console.log(
    `[sbxw] pane ${pane.index} ${pane.sandbox || '—'} ${what}: ` +
    `term ${termSize(pane)}, sent ${pane.ws?.sentSize || 'nothing'}, ` +
    `box ${box || `${pane.termEl.offsetWidth}x${pane.termEl.offsetHeight}`}px, ` +
    `cell ${cell ? `${cell.width?.toFixed(2)}x${cell.height?.toFixed(2)}` : '?'}px, ` +
    `dpr ${window.devicePixelRatio}, hidden ${document.hidden}`
  );
}
function sbxwSizes() { panes.slice(0, paneCount).forEach(p => termLog(p, 'state')); }

// Re-measure one pane and reconcile the PTY with it.
//
// A TUI drawn into a fraction of its pane is always the two sides disagreeing:
// xterm has one width, the PTY (shared by every viewer of that sandbox) has
// another, and the TUI draws to the PTY's. The comparison is therefore against
// what the socket was told, not against the previous fit: a resize can be
// prepared and then dropped for want of an open socket, and a PTY inherited from
// an earlier page has been told nothing at all.
function fitPane(pane, why = 'fit') {
  // One read of the box, before the fit writes to it, and the only thing that
  // can say whether there is anything to measure. A hidden tab has no layout,
  // and fitting from it would propose xterm's 80×24 default as if it were real.
  const box = `${pane.termEl.offsetWidth}x${pane.termEl.offsetHeight}`;
  if (!pane.termEl.offsetWidth || !pane.termEl.offsetHeight) {
    termLog(pane, `${why} SKIPPED (no box to measure)`, box);
    return;
  }
  const pty = pane.ws?.ptySize;
  // Drawing another window's size and this box is the one the pane last
  // fitted: nothing of this pane changed, so nothing is sent (a pane that is
  // not the owner never sends its size unasked: that would take the PTY from
  // the window using it). The fit addon is not asked either: at a smaller
  // font it would propose more cells than the pane holds at its own.
  if (pty && !pty.owner && pane.ownBox === box) {
    showPtySize(pane);
    return;
  }
  // The pane's own size is measured at its own font.
  if (pane.term.options.fontSize !== TERM_FONT_SIZE) pane.term.options.fontSize = TERM_FONT_SIZE;
  pane.fit.fit();
  pane.ownBox = box;
  pane.ownSize = { cols: pane.term.cols, rows: pane.term.rows };
  termLog(pane, why, box);
  if (termSize(pane) !== pane.ws?.sentSize) sendPaneResize(pane);
  // The box has not changed, and another client sets the PTY's size: draw at
  // the PTY's size, not the box's (see applyPtySize).
  else if (pty && !pty.owner) showPtySize(pane);
  updateSizeLabel(pane);
}

// The daemon's {"type":"size","cols","rows","owner"} frame (asked for with
// `size=1`): the PTY has ONE size for every client attached to it (other tabs,
// the desktop app), set by the one used last. When another client sets it,
// xterm is drawn at the PTY's size (top-left, clipped or with room to spare)
// so the program's output lands where it was meant to; typing here, or this
// pane's box changing, makes this tab the owner again and the PTY takes its
// size. Nothing is sent from here: a resize is only ever sent by fitPane.
function applyPtySize(pane, msg) {
  if (!pane.ws) return;
  const was = pane.ws.ptySize;
  pane.ws.ptySize = { cols: msg.cols, rows: msg.rows, owner: !!msg.owner };
  pane.termEl.style.overflow = 'hidden';
  if (!msg.owner) {
    showPtySize(pane);
  } else if (was && !was.owner) {
    // Owner again: its own font, and back to the box's size, which is what
    // the PTY took.
    if (pane.term.options.fontSize !== TERM_FONT_SIZE) pane.term.options.fontSize = TERM_FONT_SIZE;
    if (pane.termEl.offsetWidth && pane.termEl.offsetHeight) pane.fit.fit();
  }
  updateSizeLabel(pane);
}

// ── Another window's size, drawn whole ──────────────────────────────────────
// When another client sets the PTY's size, xterm has the PTY's cells. If they
// do not fit the box, the font is made smaller until every column and row
// does: scale = min(room width / grid width, room height / grid height),
// never above 1 (a smaller grid stays at its normal size, top-left) and never
// below PANE_MIN_SCALE (then the grid is cut at the right and bottom, and the
// label says so). A smaller font rather than a CSS transform: xterm measures
// the new cell, so the text stays crisp and the mouse, selection and links
// land on the right cell. Drawing only: nothing is sent from here.
const PANE_MIN_SCALE = 0.5;

// The box the grid may fill, counted as the fit addon counts it.
function termRoom(pane) {
  const el = pane.term.element;
  if (!el?.parentElement) return null;
  const ps = getComputedStyle(el.parentElement);
  const es = getComputedStyle(el);
  const sb = pane.term.options.scrollback === 0 ? 0 : (pane.term._core?.viewport?.scrollBarWidth || 0);
  const w = parseInt(ps.width) - parseInt(es.paddingLeft) - parseInt(es.paddingRight) - sb;
  const h = parseInt(ps.height) - parseInt(es.paddingTop) - parseInt(es.paddingBottom);
  return w > 0 && h > 0 ? { w, h } : null;
}

// The scale that shows `cols` x `rows` cells of `cell` (CSS px at the normal
// font) whole in `room`, and whether the grid is cut even so.
function paneScale(room, cols, rows, cell, min = PANE_MIN_SCALE) {
  if (!room || !cell?.width || !cell?.height || !cols || !rows) return { k: 1, cut: false };
  const k = Math.min(1, room.w / (cols * cell.width), room.h / (rows * cell.height));
  return k < min ? { k: min, cut: true } : { k, cut: false };
}

// xterm's cell at the font it has now, in CSS px.
const termCell = pane => pane.term._core?._renderService?.dimensions?.css?.cell;

// Draw the PTY's cells, scaled down to fit the box when they do not.
function showPtySize(pane) {
  const pty = pane.ws?.ptySize;
  if (!pty || pty.owner) return;
  const term = pane.term;
  if (term.cols !== pty.cols || term.rows !== pty.rows) term.resize(pty.cols, pty.rows);
  const room = termRoom(pane);
  // The normal cell, measured at the normal font (remembered: the font may
  // already be smaller here).
  if (term.options.fontSize === TERM_FONT_SIZE && termCell(pane)?.width) pane.normalCell = { ...termCell(pane) };
  const s = paneScale(room, pty.cols, pty.rows, pane.normalCell);
  let size = Math.round(TERM_FONT_SIZE * s.k * 4) / 4;
  const floor = TERM_FONT_SIZE * PANE_MIN_SCALE;
  if (term.options.fontSize !== size) term.options.fontSize = size;
  // A smaller font's cell is not exactly k times the normal one (hinting,
  // rounding to device pixels): step down until the grid fits, or the floor.
  const fits = () => { const c = termCell(pane); return !c?.width || !room || (pty.cols * c.width <= room.w && pty.rows * c.height <= room.h); };
  while (!fits() && size > floor) {
    size = Math.max(floor, size - 0.25);
    term.options.fontSize = size;
  }
  pane.scaleCut = !fits();
  updateSizeLabel(pane);
}

// A pane whose socket is gone or replaced draws at its own font again.
function forgetPtySize(pane) {
  if (pane.term.options.fontSize !== TERM_FONT_SIZE) pane.term.options.fontSize = TERM_FONT_SIZE;
  pane.scaleCut = false;
  updateSizeLabel(pane);
}

// The pane bar says when another window sets the size, in the place the
// connection state already uses, and only then.
function updateSizeLabel(pane) {
  const label = document.getElementById(`psize-${pane.index}`);
  if (!label) return;
  const pty = pane.ws?.ptySize;
  const elsewhere = !!pty && !pty.owner;
  label.hidden = !elsewhere;
  if (!elsewhere) return;
  const scaled = pane.term.options.fontSize !== TERM_FONT_SIZE;
  label.textContent = `${pty.cols}x${pty.rows}, sized by another window`
    + (pane.scaleCut ? ', too large to show whole' : scaled ? ', shown smaller' : '')
    + ' (type or click to take it)';
}

// A click in the pane takes the size back, as typing does: back to its own
// font and fit, and its size goes to the daemon, which makes this tab the
// owner (and the other window then scales). Nothing when it owns it already.
function claimPaneSize(pane) {
  const pty = pane.ws?.ptySize;
  if (!pty || pty.owner || pane.ws.readyState !== WebSocket.OPEN) return;
  if (!pane.termEl.offsetWidth || !pane.termEl.offsetHeight) return;
  if (pane.term.options.fontSize !== TERM_FONT_SIZE) pane.term.options.fontSize = TERM_FONT_SIZE;
  pane.fit.fit();
  pane.ownBox = `${pane.termEl.offsetWidth}x${pane.termEl.offsetHeight}`;
  pane.ownSize = { cols: pane.term.cols, rows: pane.term.rows };
  termLog(pane, 'click takes the size');
  sendPaneResize(pane);
}

function refitPanes(why = 'refit') {
  panes.slice(0, paneCount).forEach(p => fitPane(p, why));
}

// Keep a pane fitted to whatever box the layout gives it, whenever that changes:
// window resized, devtools opened, grid switched, a hidden tab finally laid out.
// One observer replaces every "fit 50ms after the thing that resized it" guess,
// including the first fit, since observing an element reports its size straight
// away. Being idempotent, it cannot make a correctly-sized terminal blink.
//
// Coalesced to one frame: the observer fires per box change, and fitting three
// panes on a window drag should not send three resizes each.
function observePaneSize(pane) {
  if (typeof ResizeObserver === 'undefined') return;
  // recreatePaneTerminal() calls setupTerminal() (and so this) again on a
  // pane whose termEl already has an observer from the first time around;
  // without disconnecting it first, a repeated rebuild would pile up one more
  // observer on every click, each firing fitPane redundantly.
  pane.resizeObserver?.disconnect();
  let queued = false;
  const ro = new ResizeObserver(() => {
    if (queued) return;
    queued = true;
    requestAnimationFrame(() => { queued = false; fitPane(pane, 'box changed'); });
  });
  ro.observe(pane.termEl);
  pane.resizeObserver = ro;
}

// ── Attention notifications ────────────────────────────────────────────────
// The server sends a {"type":"attention","sandbox":"<name>"} text frame when
// that sandbox's PTY emits a BEL (the agent is waiting on the user). Permission
// is requested lazily, on the first bell, instead of nagging on every page load.
function notifyAttention(sandboxName) {
  if (typeof Notification === 'undefined' || Notification.permission === 'denied') return;
  const fire = () => {
    if (Notification.permission !== 'granted') return;
    try {
      const n = new Notification('sbxw', { body: `${sandboxName} is waiting for your approval`, tag: `sbxw-attn-${sandboxName}` });
      n.onclick = () => { window.focus(); n.close(); };
    } catch (_) {}
  };
  if (Notification.permission === 'default') Notification.requestPermission().then(fire);
  else fire();
}

// Shared onmessage handler: binary frames are PTY output, text frames are
// JSON control messages ("attention", "size").
function handlePaneData(pane, ev) {
  // When the terminal last drew: what "its TUI has settled" is timed from
  // before something is typed into it (upload.js).
  pane.lastOutput = Date.now();
  if (typeof ev.data === 'string') {
    try {
      const msg = JSON.parse(ev.data);
      if (msg.type === 'attention') { notifyAttention(msg.sandbox || pane.sandbox); return; }
      if (msg.type === 'size') { applyPtySize(pane, msg); return; }
    } catch (_) { /* not JSON: fall through and write it verbatim */ }
    pane.term.write(ev.data);
  } else {
    pane.term.write(new Uint8Array(ev.data));
  }
}

// BEGIN agent stop pure: no DOM; tests/js/pane-highlight.test.mjs runs it.
// A session's `stopped` in words. The kinds are a closed list, so the words
// are this page's own; `resets_text` and `detail` come from the agent's side
// and are text for the caller to escape, never markup. `clock(ms)`: the
// local "14:00".
const AGENT_STOP = {
  usage_limit: ['usage limit', 'Stopped: usage limit'],
  rate_limit: ['rate limited', 'Stopped: rate limited'],
  api_error: ['API error', 'Stopped: API error'],
  resuming: ['limit reset', 'Usage limit reset: continuing'],
  limit_reset: ['limit reset', 'Usage limit reset: press Enter to continue'],
};
function agentStopKnown(stop) {
  return !!stop && typeof stop === 'object' && typeof stop.kind === 'string' && Object.hasOwn(AGENT_STOP, stop.kind);
}
function agentStopReset(stop, clock) {
  if (stop.kind !== 'usage_limit') return '';
  const ms = Number(stop.resets_ms);
  if (ms > 0) return `resets ${clock(ms)}`;
  return typeof stop.resets_text === 'string' && stop.resets_text ? `resets ${stop.resets_text.slice(0, 40)}` : '';
}
// The short word of a session row ("usage limit"), '' when none.
function agentStopWord(stop) {
  return agentStopKnown(stop) ? AGENT_STOP[stop.kind][0] : '';
}
// The sentence of a sandbox row: "Stopped: usage limit, resets 14:00".
function agentStopText(stop, clock) {
  if (!agentStopKnown(stop)) return '';
  const reset = agentStopReset(stop, clock);
  return AGENT_STOP[stop.kind][1] + (reset ? `, ${reset}` : '');
}
// Its tooltip: the sentence, the error's code and its short reason.
function agentStopTitle(stop, clock) {
  const text = agentStopText(stop, clock);
  if (!text) return '';
  const code = typeof stop.error === 'string' && /^[a-z_]{1,40}$/.test(stop.error) ? ` (${stop.error})` : '';
  const detail = typeof stop.detail === 'string' && stop.detail ? `\n${stop.detail.slice(0, 200)}` : '';
  return text + code + detail;
}
// END agent stop pure
// The local "14:00" of a reset.
const agentClock = (ms) => new Date(ms).toLocaleTimeString([], { hour: '2-digit', minute: '2-digit', hourCycle: 'h23' });

// BEGIN pane highlight pure: no DOM; tests/js/pane-highlight.test.mjs runs it
// (with MONITOR_SANDBOX given).
// Which mode a pane must use when connecting to `name`, given what the caller
// asked for and what the pane is showing now.
//
// A pane's mode is sticky across reconnects, which is what makes the Bash
// toggle survive switching sandboxes. `monitor` is the exception: it belongs to
// the host pane alone, and the paths that just say "connect me to this sandbox"
// pass no mode; letting it stick would reopen the monitor under a sandbox's
// name, with the Claude/Bash toggles hidden and no way back. The target decides
// the mode, not the pane's current contents.
//
// `thread` does not stick either: a thread belongs to one sandbox, and "connect
// this pane to that other sandbox" means its agent, not a thread of the same
// name over there.
function paneModeFor(name, requested, current) {
  if (name === MONITOR_SANDBOX) return 'monitor';
  if (requested) return requested;
  return current === 'monitor' || current === 'thread' ? 'claude' : current;
}

// Which slot a pane holds, as one comparable string. A sandbox's agent and
// its shell are one slot (showing both in two panes was never offered), and
// so are a thread's agent and the shell in its worktree, while each thread is
// a slot of its own beside the agent.
function sessionIdentity(sandbox, mode, thread) {
  if (!sandbox) return null;
  // `sbx kit add` waiting for an answer: a slot of its own beside the agent.
  if (mode === 'kit-add') return `${sandbox}::kit-add`;
  return thread ? `${sandbox}::thread:${thread}` : `${sandbox}::main`;
}

// What `connectPane(idx, name, mode, thread)` puts in a pane showing `cur`:
// the mode and the thread. Reconnect and ↻ pass the mode alone, so the
// thread is the one already there; Bash keeps it too (a thread's Bash is a
// shell in its worktree). A thread mode with no thread is no target (null).
function connectTarget(cur, name, mode, thread) {
  const nextMode = paneModeFor(name, mode, cur?.mode);
  const nextThread = nextMode === 'thread' || nextMode === 'bash'
    ? (thread || (name === cur?.sandbox ? cur?.thread : null)) || null
    : null;
  if (nextMode === 'thread' && !nextThread) return null;
  return { mode: nextMode, thread: nextThread };
}

// The focused pane, seen from both sides. `vis` is the visible panes
// ({ sandbox, mode, thread, groupColor }), `focused` the one index sbxw keeps
// for focus (focusedPane). Both highlights are read from this, never kept
// apart: `pane` is the pane to mark, `row` the sidebar row of the sandbox it
// shows, `thread` the session row under it (null: the main session), and
// `color` the pane's own colour: its group's hue when its sandbox is in
// several panes (paintGroups), else the focus blue every focused pane had.
// An empty pane and the host monitor have no row.
const PANE_FOCUS_COLOR = 'var(--c-focus)';
function focusHighlight(vis, focused) {
  const p = vis[focused];
  if (!p) return { pane: -1, row: null, thread: null, color: PANE_FOCUS_COLOR };
  const color = p.groupColor || PANE_FOCUS_COLOR;
  if (!p.sandbox || p.mode === 'monitor' || p.sandbox === MONITOR_SANDBOX) return { pane: focused, row: null, thread: null, color };
  return { pane: focused, row: p.sandbox, thread: p.mode === 'thread' || p.mode === 'bash' ? p.thread || null : null, color };
}

// A click on the row of `name` (not on one of its buttons) connects it to the
// focused pane. When the session it would open is already in another visible
// pane, connectPane refuses (one session, one pane): that pane is the one to
// focus and mark instead, and nothing is opened. Otherwise the focused pane
// takes it, as it always did, and is the one marked.
function rowClickTarget(vis, focused, name) {
  const t = connectTarget(vis[focused], name);
  const id = t && sessionIdentity(name, t.mode, t.thread);
  const at = id ? vis.findIndex((p, i) => i !== focused && sessionIdentity(p.sandbox, p.mode, p.thread) === id) : -1;
  return at >= 0 ? { pane: at, connect: false } : { pane: focused, connect: true };
}
// END pane highlight pure

// The pane bar as it depends on *what* a pane holds rather than on which
// sandbox: its title, and the buttons that need a sandbox behind them. An empty
// pane has nothing to ssh into, describe, or open a project for; the monitor
// runs on the host, so it has no sandbox to ssh into, no env file, and no
// workspace: neither a project of its own nor anything for the Claude/Bash
// toggles (which would otherwise point at the pseudo-sandbox it is filed under)
// to read a map from. One function because three paths set this: connecting a
// pane, emptying one, and shifting a live session into one when a pane closes.
// BEGIN pane agent rules: tests/js/create-agent.test.mjs runs them.
// What a pane shows of the agent its sandbox runs, from the sandbox's row
// (`GET /api/sandboxes`): `agent` (sbx's word), `agent_label` and
// `unsupported: [{ feature, reason }]`. A row from an older daemon has
// neither of the last two, and then the pane is the one it always was.

// The word on a main pane's first tab. A Claude Code sandbox, and a row that
// names no agent, read "Claude" as they always did; another agent reads its
// label, or its own name when the row has none. Both are data: set as text.
function mainTabWord(agent, label) {
  if (typeof agent !== 'string' || !agent || agent === 'claude') return 'Claude';
  return typeof label === 'string' && label ? label : agent;
}

// The mark beside that word: a key of accounts.js's provider marks (the one
// place their drawings live), or '' for an agent the page has no logo for,
// which gets the neutral glyph. A closed table, read by own key only: the
// row's word picks a drawing, it is never HTML and never an address.
const AGENT_MARKS = { claude: 'claude', codex: 'openai' };
const AGENT_NEUTRAL_GLYPH = '✦';
function agentMark(agent) {
  if (typeof agent !== 'string' || !agent) return AGENT_MARKS.claude;
  return Object.hasOwn(AGENT_MARKS, agent) ? AGENT_MARKS[agent] : '';
}

// The features the row's agent does not have, by their word.
function agentOff(row) {
  const out = new Set();
  for (const u of (row && Array.isArray(row.unsupported) ? row.unsupported : [])) {
    if (u && typeof u.feature === 'string') out.add(u.feature);
  }
  return out;
}

// The tab itself. `svgOf` is accountMarkSvg, or null where accounts.js is
// not loaded: then every agent has the neutral glyph. Drawn again only when
// the mark changed (this runs at every sidebar rebuild).
function paintAgentTab(tab, row, svgOf) {
  const word = mainTabWord(row && row.agent, row && row.agent_label);
  tab.querySelector('.main-tab-word').textContent = ` ${word}`;
  tab.title = word;
  tab.setAttribute('aria-label', word);
  const el = tab.querySelector('.main-tab-mark');
  const mark = agentMark(row && row.agent);
  if (el.dataset.mark === mark) return;
  el.dataset.mark = mark;
  drawAgentMark(el, mark, svgOf);
}

// The one place a tab takes HTML: accounts.js's own drawing of a mark of the
// closed table. Anything else is the glyph, as text.
function drawAgentMark(el, mark, svgOf) {
  const svg = mark && Object.values(AGENT_MARKS).includes(mark) && svgOf ? svgOf(mark) : '';
  if (svg) el.innerHTML = svg;
  else el.textContent = AGENT_NEUTRAL_GLYPH;
}

// The controls an agent does not have are not shown at all. Each has a rule
// of its own (`hidden`, in applyPaneChrome); the agent's is a class of its
// own, `agent-off`, as in the create dialog, so a control is on screen only
// when both allow it. Without threads there is no Thread tab and no Sessions
// menu (it lists threads and opens new ones); without `lead`, no Team mode.
// A thread's own pane keeps its tab.
function applyAgentOff(els, off, thread) {
  els.threadTab.classList.toggle('agent-off', !thread && off.has('threads'));
  els.sessions.classList.toggle('agent-off', off.has('threads'));
  els.lead.classList.toggle('agent-off', off.has('lead'));
}

// The ⋯ menu's Remote control row: absent for an agent without it.
const paneMenuHasRemote = off => !off.has('remote_control');
// END pane agent rules

// The row of a sandbox in the list last read, and whether its agent lacks a
// feature. No row (an empty pane, a list not read yet): nothing is lacking.
function sandboxRow(name) {
  return (name && typeof sandboxes !== 'undefined' && sandboxes.find(s => s.name === name)) || null;
}
const sandboxLacks = (name, feature) => agentOff(sandboxRow(name)).has(feature);

function paintMainTab(idx) {
  const pane = panes[idx];
  const btn = pane?.el?.querySelector('.mode-btn[data-mode="claude"]');
  if (!btn) return;
  const row = sandboxRow(pane.sandbox);
  paintAgentTab(btn, row, typeof accountMarkSvg === 'function' ? accountMarkSvg : null);
  const off = agentOff(row);
  applyAgentOff({
    threadTab: pane.el.querySelector('.mode-btn[data-mode="thread"]'),
    sessions: document.getElementById(`psessions-${idx}`),
    lead: document.getElementById(`plead-${idx}`),
  }, off, pane.thread);
  // Remote control came or went with the row: the ⋯ button and its menu again.
  const noRemote = !paneMenuHasRemote(off);
  if (pane.noRemote !== noRemote) { pane.noRemote = noRemote; applyRemoteButton(idx); }
}

// Every pane's tab again: the sandbox list was read.
function paintMainTabs() { panes.forEach((_, i) => paintMainTab(i)); }

function applyPaneChrome(idx, name) {
  const monitor = name === MONITOR_SANDBOX;
  const label = document.getElementById(`plabel-${idx}`);
  // The command is the tooltip, not the label: `monitor_cmd` is bare `sbx`,
  // which as a pane title says nothing about what the pane is.
  const thread = panes[idx].thread;
  // The thread's name is its role chip, painted by paintGroups().
  label.textContent = monitor ? 'monitor' : (name || '—');
  const same = !!thread && inMainCheckout(name, thread);
  label.title = monitor ? `host monitor: ${MONITOR_CMD}`
    : same ? `Session "${thread}": on the main checkout, beside the main session`
    : thread ? `Thread "${thread}": worktree .sbxw-worktrees/${thread}, branch sbxw/${thread}` : '';
  // SSH and Env (in the ⋯ menu) read `pane.sandbox` when it opens, and go dark
  // on the monitor there. It runs on the host and has no workspace, so it has
  // no project either.
  document.getElementById(`pfiles-${idx}`).disabled = !name || monitor;
  // A thread's pane is about that thread: Claude would be the main agent, a
  // new thread is opened from the main pane, and Team mode is something only
  // the main session is in. On a main pane, ⑂ Thread is the button beside.
  // An empty pane has no sandbox to open a thread in or to lead from.
  panes[idx].el.querySelectorAll('.mode-btn').forEach(b => {
    b.hidden = monitor || b.dataset.mode === (thread ? 'claude' : 'thread');
  });
  document.getElementById(`plead-${idx}`).hidden = !name || monitor || !!thread;
  const closeBtn = document.getElementById(`pthreadclose-${idx}`);
  closeBtn.hidden = !(name && thread);
  closeBtn.textContent = same ? 'Close session' : 'Close thread';
  closeBtn.title = same ? 'Close this session: stop it; the main checkout stays as it is'
    : 'Close this thread: stop it, remove its worktree, and its branch';
  document.getElementById(`psessions-${idx}`).hidden = !name || monitor;
  paintMainTab(idx);
  applyRemoteButton(idx);
}

// Remote control is about the Claude session in this pane, main or thread, so
// it goes dark on Bash and on the monitor. A sandbox whose agent has none is
// never asked for its state either.
function remoteApplies(idx) {
  const pane = panes[idx];
  return !!pane?.sandbox && pane.sandbox !== MONITOR_SANDBOX && pane.mode !== 'bash'
    && !sandboxLacks(pane.sandbox, 'remote_control');
}

function applyRemoteButton(idx) {
  paintRemoteButton(idx, null);
  if (remoteApplies(idx)) refreshRemoteState(idx);
}

/**
 * Put a pane back to the state a fresh one is in: no socket, no session, no
 * name in the bar, nothing left on screen.
 *
 * Closing the socket is not the same thing, and the difference is what a
 * removed sandbox used to look like: the pane kept the dead session's last
 * screen under its name, which reads exactly like a session that is still
 * there and merely quiet. The terminal is reset rather than cleared, so a TUI
 * that left mouse-tracking on cannot leak DECSET modes into whatever is
 * connected here next.
 *
 * Leaves the layout alone: how many panes there are is the user's choice, not
 * a consequence of one of them emptying. Callers that also want the slot gone
 * use `closePane`.
 */
function emptyPane(idx) {
  const pane = panes[idx];
  if (!pane) return;
  if (pane.ws) { try { pane.ws.close(); } catch (_) {} pane.ws = null; }
  forgetPtySize(pane);
  pane.sandbox = null;
  pane.thread = null;
  pane.term.reset();
  pane.lastSelection = '';
  document.getElementById(`pconn-${idx}`).textContent = '';
  document.getElementById(`pdot-${idx}`).className = 'dot term-disconnected';
  applyPaneChrome(idx, null);
  // The liseret speaks for whoever is in the pane, and now nobody is.
  applyAgentStates();
  schedulePaintGroups();
  renderSidebar();
}

// `repo` names the git repo a thread works in, `model` the Claude model it
// runs, and `checkout` makes it a session on the main checkout instead, all
// only on that thread's first open: the daemon remembers them, so a reconnect,
// a reload or a restored layout opens the thread without them.
function connectPane(idx, name, mode, thread, repo, model, checkout) {
  if (!name || idx >= panes.length) return;
  const pane = panes[idx];
  const target = connectTarget(pane, name, mode, thread);
  if (!target) return;
  const { mode: nextMode, thread: nextThread } = target;
  // Refuse to duplicate a session already open in a different visible pane.
  const id = sessionIdentity(name, nextMode, nextThread);
  if (panes.slice(0, paneCount).some((p, i) => i !== idx && sessionIdentity(p.sandbox, p.mode, p.thread) === id)) return;
  pane.thread = nextThread;
  setPaneMode(idx, nextMode, false);

  if (pane.ws) { try { pane.ws.close(); } catch (_) {} pane.ws = null; }
  forgetPtySize(pane);
  // Full reset, not just clear(): a previous session (e.g. a TUI that enabled
  // xterm mouse-tracking) can leave DECSET modes on, which would otherwise
  // survive into the new session and turn mouse moves into stray input.
  pane.term.reset();
  pane.lastOutput = 0;
  pane.sandbox = name;
  pane.emphasis?.refresh();
  // The liseret describes whoever is in the pane *now*: repainting drops the
  // outgoing session's state and picks up the incoming one's, mid-flash included.
  applyAgentStates();
  document.getElementById(`pconn-${idx}`).textContent = 'connecting…';
  document.getElementById(`pdot-${idx}`).className = 'dot term-disconnected';
  applyPaneChrome(idx, name);
  renderSidebar();

  const proto = location.protocol === 'https:' ? 'wss' : 'ws';
  const threadParam = pane.thread
    ? `&thread=${encodeURIComponent(pane.thread)}`
      + (pane.mode === 'thread' && repo != null ? `&repo=${encodeURIComponent(repo)}` : '')
      + (pane.mode === 'thread' && model != null ? `&model=${encodeURIComponent(model)}` : '')
      + (pane.mode === 'thread' && checkout ? '&checkout=1' : '')
    : '';
  pane.ws = new WebSocket(`${proto}://${location.host}/ws?sandbox=${encodeURIComponent(name)}&mode=${encodeURIComponent(pane.mode)}${threadParam}&size=1`);
  pane.ws.binaryType = 'arraybuffer';
  holdPaneSocket(pane.ws);

  pane.ws.onopen = () => {
    document.getElementById(`pdot-${idx}`).className = 'dot term-connected';
    document.getElementById(`pconn-${idx}`).textContent = 'connected';
    // A brand-new socket has been told nothing, so this always announces the
    // size, unless the pane has no box to measure, in which case it declines
    // and the observer does it the moment there is one.
    fitPane(pane, 'socket open');
    nudgePaneRepaint(pane, pane.ws);
    if (focusedPane === idx) pane.term.focus();
    // The socket is open, the sandbox may still be starting: see expectRunning.
    loadSandboxes().then(() => expectRunning(name));
  };
  pane.ws.onmessage = ev => handlePaneData(pane, ev);
  pane.ws.onclose = () => {
    document.getElementById(`pdot-${idx}`).className = 'dot term-disconnected';
    document.getElementById(`pconn-${idx}`).textContent = 'disconnected';
    loadSandboxes();
  };
  pane.ws.onerror = () => {
    document.getElementById(`pconn-${idx}`).textContent = 'error';
  };
  saveLayout();
}

// ── Threads ───────────────────────────────────────────────────────────────
// A thread is another Claude session in the same sandbox, working in a git
// worktree and branch of its own (`.sbxw-worktrees/<name>`, `sbxw/<name>`), so
// two agents never edit one checkout. The daemon creates the worktree the first
// time a name is opened and reattaches to it after that; nothing here removes
// one, since it can hold work nobody has committed.

const THREAD_NAME = /^[a-z0-9](?:[a-z0-9-]{0,38}[a-z0-9])?$/;

const threadOverlay = document.getElementById('thread-modal-overlay');
const threadInput = document.getElementById('thread-name');
const threadOpenBtn = document.getElementById('thread-modal-open');
const threadError = document.getElementById('thread-error');
// The pane that asked, and the sandbox it showed then.
let threadAsk = null;

// Ask for a thread of the sandbox in pane `idx`; or, `checkout`, for a
// session in its main checkout: no worktree and no repo to pick, the same
// files as the main session. The existing ones of that kind are offered as
// chips; reopening one is the common case after a reload.
async function openThread(idx, checkout = false) {
  const sandbox = panes[idx]?.sandbox;
  if (!sandbox || sandboxLacks(sandbox, 'threads')) return;
  const [info, repos, models] = await Promise.all([
    fetch(`/api/sandboxes/${encodeURIComponent(sandbox)}/threads`).then(r => r.json()).catch(() => null),
    fetchRepos(sandbox),
    fetchModels(),
  ]);
  const all = info?.ok ? info.threads : [];
  const known = all.filter(t => (t.worktree === 'same') === checkout);
  const used = new Set(all.map(t => t.name));
  const prefix = checkout ? 's' : 't';
  let n = 1;
  while (used.has(`${prefix}${n}`)) n++;

  threadAsk = { idx, sandbox, known, all, checkout, repos, repo: repos.ok ? defaultRepo(repos.repos) : undefined,
    models, model: models.ok ? models.default : undefined };
  document.getElementById('thread-modal-title').textContent = checkout
    ? `New session in ${sandbox}, on the main checkout` : `New thread in ${sandbox}`;
  document.getElementById('thread-name-label').textContent = checkout ? 'Session name' : 'Thread name';
  document.getElementById('thread-existing-label').textContent = checkout ? 'Existing sessions' : 'Existing threads';
  document.getElementById('thread-count').textContent =
    info?.ok ? `${info.open} of ${info.max} Claude sessions open` : '';
  const chips = document.getElementById('thread-existing');
  const ws = repos.ok ? repos.workspace : '';
  chips.innerHTML = known.map(t =>
    `<button type="button" class="thread-chip${t.open ? ' open' : ''}" data-name="${escHtml(t.name)}"
       title="${t.open ? 'Open: go to it' : 'Worktree kept: reopen it'}">${escHtml(t.name)}${t.repo != null
         ? `<span class="thread-chip-repo">${escHtml(repoLabel(t.repo, ws))}</span>` : ''}${models.ok && t.model && t.model !== models.default
         ? `<span class="thread-chip-repo">${escHtml(modelLabel(t.model, models))}</span>` : ''}</button>`).join('');
  renderThreadRepos();
  renderThreadModels();
  document.getElementById('thread-existing-wrap').hidden = !known.length;
  threadInput.value = `${prefix}${n}`;
  validateThreadName();
  modalOpen(threadOverlay);
  threadInput.focus();
  threadInput.select();
}

// One row per repo of the workspace, as a radio: its name first, then its
// branch and what state its checkout is in.
function renderThreadRepos() {
  const list = document.getElementById('thread-repos');
  const note = document.getElementById('thread-repo-note');
  const { repos, repo } = threadAsk;
  note.className = 'repo-note';
  if (!repos.ok) {
    // An older daemon has no /repos: say so, and leave the choice to it.
    list.innerHTML = '';
    note.textContent = `Could not list the repositories: ${repos.error}. The thread opens in the workspace's default.`;
  } else if (!repos.repos.length) {
    list.innerHTML = '';
    note.classList.add('warn');
    note.textContent = `${repoLabel('', repos.workspace)} holds no git repository. A thread works in a worktree of one: run git init there, or clone a repository into it, then come back.`;
  } else {
    list.innerHTML = repos.repos.map((r, i) => {
      const st = repoStatus(r);
      return `<label class="repo-row">
          <input type="radio" name="thread-repo" value="${i}"${r.path === repo ? ' checked' : ''}>
          <span class="repo-name">${escHtml(repoLabel(r.path, repos.workspace))}${r.path ? '' : '<span class="repo-ws"> (workspace)</span>'}</span>
          <span class="repo-meta">${r.detached ? '' : `<span class="repo-branch">${escHtml(r.branch || '')}</span>`}
            <span class="repo-status ${st.tone}">${escHtml(st.text)}</span></span>
        </label>`;
    }).join('');
    note.textContent = repo === undefined ? 'Pick the repository this thread works in.' : '';
  }
  note.hidden = !note.textContent;
}

// The models as one segmented control, the default checked. Radios under the
// labels, so arrow keys move along it the way they do in the repo list.
function renderThreadModels() {
  const { models, model } = threadAsk;
  document.getElementById('thread-models').innerHTML = models.ok ? models.models.map(m =>
    `<label class="model-seg-opt">
        <input type="radio" name="thread-model" value="${escHtml(m.id)}"${m.id === model ? ' checked' : ''}>
        <span>${escHtml(m.label)}</span>
      </label>`).join('') : '';
}

function closeThreadModal() { threadOverlay.close(); threadAsk = null; }

function validateThreadName() {
  // What would be used: the field's text, normalized. Nothing the person can
  // type is refused for its characters; an empty result only disables Open.
  const typed = threadInput.value;
  const name = normalizeName(typed);
  const ok = THREAD_NAME.test(name);
  threadInput.classList.remove('error');
  threadError.textContent = '';
  threadError.classList.add('hidden');
  const checkout = !!threadAsk?.checkout;
  // A quiet line when the name used is not what the field shows, ignoring a
  // hyphen still waiting for its next letter: the field keeps what was typed
  // (so the caret never fights the person) and this line says the result.
  const preview = document.getElementById('thread-preview');
  preview.textContent = name && name !== typed.replace(/-+$/, '') ? `Will be created as ${name}` : '';
  preview.hidden = !preview.textContent;
  document.getElementById('thread-hint').textContent = checkout
    ? 'Capitals, spaces and other characters become lower case and hyphens. It works on the same files as the main session (no worktree, no branch), so two agents editing one file can overwrite each other.'
    : `Capitals, spaces and other characters become lower case and hyphens. It gets the worktree .sbxw-worktrees/${name || '<name>'} and the branch sbxw/${name || '<name>'}.`;
  const existing = threadAsk?.known.find(t => t.name === name);
  // A name is one session: taken by the other kind, it is refused here rather
  // than by the daemon after the pane has opened.
  const otherKind = !existing && threadAsk?.all.some(t => t.name === name);
  if (otherKind) {
    threadError.textContent = checkout ? `${name} is a thread with a worktree of its own` : `${name} is a session on the main checkout`;
    threadError.classList.remove('hidden');
  }
  const noun = checkout ? 'session' : 'thread';
  threadOpenBtn.textContent = existing ? (existing.open ? `Go to ${noun}` : `Reopen ${noun}`) : `Open ${noun}`;
  // An existing thread keeps the repo it has; a new one needs one, unless the
  // daemon could not say which there are. A session on the main checkout
  // works in the workspace, and picks none.
  document.getElementById('thread-repo-wrap').hidden = !!existing || checkout;
  document.getElementById('thread-model-wrap').hidden = !!existing || !threadAsk?.models?.ok;
  const repos = threadAsk?.repos;
  const needsRepo = !checkout && !existing && repos?.ok && threadAsk.repo === undefined;
  threadOpenBtn.disabled = !ok || needsRepo || otherKind;
}

// `name` is a chip's own name, kept as it is, or the field's text, normalized.
function submitThread(name) {
  if (!threadAsk || !THREAD_NAME.test(name)) return;
  const { idx, sandbox, known, all, checkout, repos, repo, models, model } = threadAsk;
  const fresh = !known.some(t => t.name === name);
  if (fresh && all.some(t => t.name === name)) return;
  if (fresh && !checkout && repos.ok && repo === undefined) return;
  closeThreadModal();
  // The default goes unsaid: the daemon picks it for a thread that names none.
  const pick = fresh && models.ok && model !== models.default ? model : undefined;
  showThread(idx, sandbox, name, fresh && !checkout ? repo : undefined, pick, fresh && checkout);
}

// Put thread `name` of `sandbox` on screen, beside its sandbox's panes: in the
// first empty pane, else a new one while the window has room, else in pane
// `idx` (the agent's session keeps running behind it).
function showThread(idx, sandbox, name, repo, model, checkout) {
  const id = sessionIdentity(sandbox, 'thread', name);
  const shown = panes.slice(0, paneCount).findIndex(p => sessionIdentity(p.sandbox, p.mode, p.thread) === id);
  if (shown >= 0) { setFocusedPane(shown); return; }

  let target = panes.slice(0, paneCount).findIndex(p => !p.sandbox);
  if (target < 0 && paneCount < computeMaxPanes()) { setLayout(paneCount + 1); target = paneCount - 1; }
  if (target < 0) target = idx;
  connectPane(target, sandbox, 'thread', name, repo, model, checkout);
  regroupPanes();
  const at = panes.slice(0, paneCount).findIndex(p => sessionIdentity(p.sandbox, p.mode, p.thread) === id);
  setFocusedPane(at >= 0 ? at : target);
}

// Typing: lower case and hyphens as it goes, a trailing hyphen allowed to
// stand. Paste: the whole field at once. Blur: the full rule (ends, 40 cut).
// Not while an IME composes (Japanese, Chinese): rewriting the field then
// would break the composition; compositionend fixes it.
threadInput.addEventListener('input', e => { if (!e.isComposing) fixNameField(threadInput, e.inputType); validateThreadName(); });
threadInput.addEventListener('compositionend', () => { fixNameField(threadInput, 'insertFromPaste'); validateThreadName(); });
threadInput.addEventListener('blur', () => { threadInput.value = normalizeName(threadInput.value); validateThreadName(); });
document.getElementById('thread-repos').addEventListener('change', e => {
  if (!threadAsk || e.target.name !== 'thread-repo') return;
  threadAsk.repo = threadAsk.repos.repos[+e.target.value]?.path;
  document.getElementById('thread-repo-note').hidden = true;
  validateThreadName();
});
document.getElementById('thread-models').addEventListener('change', e => {
  if (threadAsk && e.target.name === 'thread-model') threadAsk.model = e.target.value;
});
threadInput.addEventListener('keydown', e => {
  if (isEnterKey(e) && !threadOpenBtn.disabled) { e.preventDefault(); submitThread(normalizeName(threadInput.value)); }
});
threadOpenBtn.addEventListener('click', () => submitThread(normalizeName(threadInput.value)));
document.getElementById('thread-existing').addEventListener('click', e => {
  const chip = e.target.closest('.thread-chip');
  if (chip) submitThread(chip.dataset.name);
});
document.getElementById('thread-modal-close').addEventListener('click', closeThreadModal);
document.getElementById('thread-modal-cancel').addEventListener('click', closeThreadModal);
wireModal(threadOverlay, closeThreadModal);

// ── Close a thread ──
// What would be lost is read first and shown, and the dialog cannot discard
// uncommitted files until that is ticked. The branch goes by default only when
// it holds nothing its base lacks; with unmerged commits it is kept unless
// ticked, since those commits are work.
const closeOverlay = document.getElementById('thread-close-overlay');
const closeConfirm = document.getElementById('thread-close-confirm');
const closeError = document.getElementById('thread-close-error');
const discardBox = document.getElementById('thread-close-discard');
const branchBox = document.getElementById('thread-close-branch');
let closeAsk = null;

async function closeThread(idx) {
  const { sandbox, thread } = panes[idx] || {};
  if (!sandbox || !thread) return;
  const base = `/api/sandboxes/${encodeURIComponent(sandbox)}/threads/${encodeURIComponent(thread)}`;
  closeAsk = { sandbox, thread, base, st: null };
  document.getElementById('thread-close-title').textContent = `Close ${inMainCheckout(sandbox, thread) ? 'session' : 'thread'} ${thread}`;
  document.getElementById('thread-close-lead').textContent = 'The session stops and its worktree is removed:';
  document.getElementById('thread-close-path').textContent = 'Reading the worktree…';
  document.getElementById('thread-close-dirty-row').hidden = true;
  document.getElementById('thread-close-branch-row').hidden = true;
  setCloseError('');
  closeConfirm.disabled = true;
  closeConfirm.textContent = 'Close thread';
  modalOpen(closeOverlay);

  let st;
  try {
    const r = await (await fetch(base)).json();
    if (!r.ok) throw new Error(r.error || 'unknown error');
    st = r.status;
  } catch (e) {
    document.getElementById('thread-close-path').textContent = '—';
    setCloseError(`Could not read the thread: ${e.message}`);
    return;
  }
  if (closeAsk?.thread !== thread) return;
  closeAsk.st = st;
  // A session on the main checkout has no worktree or branch: only it ends.
  const same = !!st.same_worktree;
  document.getElementById('thread-close-title').textContent = `Close ${same ? 'session' : 'thread'} ${thread}`;
  // A shared plan's thread leaves its plan; the plan's one worktree goes only
  // with its last thread, and only when it holds nothing.
  document.getElementById('thread-close-lead').textContent = same
    ? 'The session stops. It works on the main checkout, which stays as it is:'
    : st.team && st.last
      ? 'The session stops and leaves its Team plan, which ends with it. The shared worktree is removed if it holds no change and no commit:'
    : st.team
      ? 'The session stops and leaves its Team plan. The shared worktree stays for the plan\'s other threads:'
      : 'The session stops and its worktree is removed:';
  closeConfirm.textContent = same ? 'Close session' : 'Close thread';
  document.getElementById('thread-close-path').textContent = st.worktree;
  discardBox.checked = false;
  document.getElementById('thread-close-dirty').textContent =
    `Discard ${st.dirty} uncommitted file${st.dirty === 1 ? '' : 's'} in it`;
  document.getElementById('thread-close-dirty-row').hidden = !st.dirty;
  branchBox.checked = st.has_branch && !st.ahead;
  document.getElementById('thread-close-branch-text').textContent = st.ahead
    ? `Delete branch ${st.branch} too, with its ${st.ahead} commit${st.ahead === 1 ? '' : 's'} not in ${st.base}`
    : `Delete branch ${st.branch} too (nothing in it that ${st.base} lacks)`;
  document.getElementById('thread-close-branch-row').hidden = !st.has_branch;
  updateCloseConfirm();
}

function setCloseError(msg) {
  showNote(closeError, msg);
}

function updateCloseConfirm() {
  const st = closeAsk?.st;
  closeConfirm.disabled = !st || (st.dirty > 0 && !discardBox.checked);
}

function closeCloseModal() { closeOverlay.close(); closeAsk = null; }

discardBox.addEventListener('change', updateCloseConfirm);
closeConfirm.addEventListener('click', async () => {
  const ask = closeAsk;
  if (!ask?.st) return;
  closeConfirm.disabled = true;
  closeConfirm.textContent = 'Closing…';
  setCloseError('');
  closingHere.add(`${ask.sandbox}::${ask.thread}`);
  const res = await postJsonOrError(`${ask.base}/close`, {
    discard: discardBox.checked,
    delete_branch: branchBox.checked,
  });
  if (!res.ok) {
    closingHere.delete(`${ask.sandbox}::${ask.thread}`);
    setCloseError(res.error || 'could not close the thread');
    closeConfirm.textContent = ask.st.same_worktree ? 'Close session' : 'Close thread';
    updateCloseConfirm();
    return;
  }
  closeCloseModal();
  // The pane may have moved while the dialog was open: found again by name.
  afterThreadClosed(ask.sandbox, ask.thread);
  closingHere.delete(`${ask.sandbox}::${ask.thread}`);
});

// A closed thread leaves the screen: its pane, its row under the sandbox, and
// the state its hooks last reported; its agent was killed, so no
// `SessionEnd` comes to clear it. Shared with the chat dock's ×.
function afterThreadClosed(sandbox, thread) {
  const at = panes.slice(0, paneCount).findIndex(p => p.sandbox === sandbox && p.mode === 'thread' && p.thread === thread);
  if (at >= 0) { if (paneCount > 1) closePane(at); else emptyPane(at); }
  agentStates.delete(`${sandbox}::thread:${thread}`);
  refreshThreadList(sandbox);
}
// BEGIN thread-closed rules
// The daemon says `thread-closed` `{sandbox, thread}` once per thread closed
// for good, whoever asked (this page, the desktop app, a plan merge). This
// page then does what its own close does. Closing a PANE says nothing: a pane
// is a view, the thread is the thing. The close this page asked for is in
// `closingHere`: it also hears the event, removes nothing twice and says
// nothing about it.
const closingHere = new Set();
function onThreadClosed(raw) {
  let d;
  try { d = JSON.parse(raw); } catch (_) { return false; }
  if (!d || typeof d.sandbox !== 'string' || typeof d.thread !== 'string') return false;
  // A thread this page never showed (no pane, no row, no state) is none of its business.
  if (!knownThreads(d.sandbox).includes(d.thread)) return false;
  const mine = closingHere.has(`${d.sandbox}::${d.thread}`);
  afterThreadClosed(d.sandbox, d.thread);
  if (!mine) showToast(`Thread ${d.thread} was closed`);
  return true;
}
// END thread-closed rules
document.getElementById('thread-close-x').addEventListener('click', closeCloseModal);
document.getElementById('thread-close-cancel').addEventListener('click', closeCloseModal);
wireModal(closeOverlay, closeCloseModal);

// ── The ⋯ menu ──
// One element for every pane, like the Thread menu, placed under whichever
// pane's ⋯ opened it. SSH and Env open their cards hung off the ⋯ itself, since
// the row that was clicked is gone by the time the card is placed.
const paneMenu = { el: null, idx: null };

function togglePaneMenu(idx) {
  if (paneMenu.idx === idx) { closePaneMenu(); return; }
  closePaneMenu();
  if (!paneMenu.el) {
    paneMenu.el = document.createElement('div');
    paneMenu.el.className = 'pane-menu';
    paneMenu.el.setAttribute('role', 'menu');
    paneMenu.el.addEventListener('click', onPaneMenuClick);
    document.body.appendChild(paneMenu.el);
    document.addEventListener('pointerdown', e => {
      if (paneMenu.idx == null || paneMenu.el.contains(e.target)) return;
      if (document.getElementById(`pmore-${paneMenu.idx}`)?.contains(e.target)) return;
      closePaneMenu();
    }, true);
  }
  paneMenu.idx = idx;
  renderPaneMenu();
  paneMenu.el.hidden = false;
  const btn = document.getElementById(`pmore-${idx}`);
  btn.setAttribute('aria-expanded', 'true');
  // Right-aligned on the button, which sits at the right of the bar.
  const r = btn.getBoundingClientRect();
  const w = paneMenu.el.offsetWidth;
  paneMenu.el.style.top = `${r.bottom + 6}px`;
  paneMenu.el.style.left = `${Math.max(8, Math.min(r.right - w, window.innerWidth - w - 8))}px`;
  paneMenu.el.querySelector('button:not(:disabled)')?.focus();
  // What the row says is read again now: the poll may be 15 s behind.
  if (remoteApplies(idx)) refreshRemoteState(idx);
}

// Painted again when the Remote control state comes in while the menu is
// open, keeping the keyboard focus on the row that had it.
function renderPaneMenu() {
  const idx = paneMenu.idx;
  const pane = panes[idx];
  const name = pane.sandbox;
  const host = !name || name === MONITOR_SANDBOX;
  const remote = remoteApplies(idx);
  const on = remote && pane.remote === true;
  const rcState = !remote ? '' : on ? 'On' : pane.remote === false ? 'Off' : '…';
  const rcHint = !remote ? (pane.mode === 'bash' ? 'Switch to the Claude session first' : 'Needs a Claude session')
    : on ? 'Reachable from claude.ai; turn off with /remote-control'
    : 'Drive this session from claude.ai/code or the Claude app';
  const focused = paneMenu.el.contains(document.activeElement) ? document.activeElement.dataset.act : null;
  // Not in the menu at all for an agent without Remote control.
  const rcRow = !paneMenuHasRemote(agentOff(sandboxRow(name))) ? '' : `
    <button type="button" role="menuitem" data-act="remote"${!remote || on || remoteStarting.has(idx) ? ' disabled' : ''}
      aria-pressed="${on}" title="Remote control: needs a claude.ai login (/login) in the session">
      <span class="pane-menu-name">Remote control${rcState ? ` <span class="rc-state">${rcState}</span>` : ''}</span>
      <span class="pane-menu-hint">${rcHint}</span></button>`;
  paneMenu.el.innerHTML = `${rcRow}
    <button type="button" role="menuitem" data-act="ssh"${host ? ' disabled' : ''}
      title="Fields for an SSH client, and the shell command (run 'sbxw ssh --setup' once first)">
      <span class="pane-menu-name">SSH</span><span class="pane-menu-hint">Connect from a client or a shell</span></button>
    <button type="button" role="menuitem" data-act="env"${host ? ' disabled' : ''}
      title="This sandbox's workspace and published ports in sbx's own format (.sbxenv.yaml)">
      <span class="pane-menu-name">Environment file</span><span class="pane-menu-hint">For a colleague to bring the same sandbox up</span></button>
    <button type="button" role="menuitem" data-act="folders"${host ? ' disabled' : ''}
      title="The host folders this sandbox mounts; add one, read-only or read-write (sbx 0.54)">
      <span class="pane-menu-name">Folders</span><span class="pane-menu-hint">Add a host folder, read-only or read-write</span></button>
    <button type="button" role="menuitem" data-act="reconnect"${name ? '' : ' disabled'}
      title="Close this pane's socket and open it again; the session keeps running">
      <span class="pane-menu-name">Reconnect</span><span class="pane-menu-hint">Reattach to the running session</span></button>`;
  if (focused) paneMenu.el.querySelector(`button[data-act="${focused}"]:not(:disabled)`)?.focus();
}

function closePaneMenu() {
  if (paneMenu.idx == null) return;
  document.getElementById(`pmore-${paneMenu.idx}`)?.setAttribute('aria-expanded', 'false');
  paneMenu.idx = null;
  paneMenu.el.hidden = true;
}

function onPaneMenuClick(e) {
  const item = e.target.closest('button[data-act]');
  if (!item || item.disabled) return;
  const idx = paneMenu.idx;
  const pane = panes[idx];
  const anchor = document.getElementById(`pmore-${idx}`);
  closePaneMenu();
  if (!pane?.sandbox) return;
  if (item.dataset.act === 'remote') startRemoteControl(idx);
  else if (item.dataset.act === 'ssh') toggleSshPop(pane.sandbox, anchor);
  else if (item.dataset.act === 'env') toggleEnvPop(pane.sandbox, anchor);
  else if (item.dataset.act === 'folders') openFoldersModal(pane.sandbox);
  else connectPane(idx, pane.sandbox, pane.mode);
}

// Arrow keys move between the menu's rows, as in any menu.
document.addEventListener('keydown', e => {
  if (paneMenu.idx == null || !['ArrowDown', 'ArrowUp'].includes(e.key)) return;
  const items = [...paneMenu.el.querySelectorAll('button:not(:disabled)')];
  if (!items.length) return;
  const at = items.indexOf(document.activeElement);
  const next = e.key === 'ArrowDown' ? (at + 1) % items.length : (at - 1 + items.length) % items.length;
  items[next].focus();
  e.preventDefault();
});
window.addEventListener('resize', closePaneMenu);

document.addEventListener('keydown', e => {
  if (e.key !== 'Escape') return;
  if (paneMenu.idx != null) {
    const idx = paneMenu.idx;
    closePaneMenu();
    document.getElementById(`pmore-${idx}`)?.focus();
  }
});

// ── Sessions, shown and folded ────────────────────────────────────────────
// Folding a session closes its pane, never the session: the PTY outlives the
// socket, so showing it again reattaches to an agent that kept working. The
// sessions of a sandbox are listed twice: in the pane bar's Sessions menu,
// where one is shown in that pane, and folded under its sidebar entry, to
// reach any of them from anywhere.
//
// Besides its main session, a sandbox has two kinds, both "threads" to the
// daemon (a name, `SBXW_THREAD`, a session of their own): a session in the
// main checkout, beside the main agent on the same files (`same`), and a
// thread on a git worktree and branch of its own (`own`, or `team` for a
// shared plan's threads, which share one worktree among themselves).

// sandbox → { open: Map(thread → session running?), kind: Map(thread →
// 'same'|'own'|'team'), room: sessions the ceiling still allows }, as the
// daemon last listed them. Every thread with a worktree or a record is in it,
// running or not: a restart of sbxw ends every session but keeps them, and
// they are one click from running again.
const threadLists = new Map();

async function refreshThreadList(sandbox) {
  if (!sandbox || sandbox === MONITOR_SANDBOX) return;
  // An agent without threads has none to list: nothing is asked, and a list
  // read before its row said so is dropped.
  if (sandboxLacks(sandbox, 'threads')) {
    if (threadLists.delete(sandbox)) renderThreadViews();
    return;
  }
  const info = await fetch(`/api/sandboxes/${encodeURIComponent(sandbox)}/threads`)
    .then(r => r.json()).catch(() => null);
  if (!info?.ok) return;
  const was = threadLists.get(sandbox)?.kind;
  const kind = new Map(info.threads.map(t => [t.name, t.worktree || 'own']));
  threadLists.set(sandbox, {
    open: new Map(info.threads.map(t => [t.name, !!t.open])),
    kind,
    room: Math.max(0, (info.max || 0) - (info.open || 0)),
  });
  // A pane's title and Close button say which kind it holds, and a pane
  // restored before the list came in took it for a worktree thread.
  panes.slice(0, paneCount).forEach((p, i) => {
    if (p.sandbox === sandbox && p.thread && was?.get(p.thread) !== kind.get(p.thread)) applyPaneChrome(i, sandbox);
  });
  renderThreadViews();
}

// A session is registered when its socket connects, a moment after the pane
// asks: read the list again once it has.
function refreshThreadListSoon(sandbox) { setTimeout(() => refreshThreadList(sandbox), 1500); }

// What the daemon listed, plus what has turned up since: a thread whose hooks
// have reported, or one already in a pane.
function knownThreads(sandbox) {
  return threadNames(sandboxLacks(sandbox, 'threads'), sandbox,
    threadLists.get(sandbox)?.open.keys() || [], agentStates.keys(), panes.slice(0, paneCount));
}

// BEGIN thread names: tests/js/create-agent.test.mjs runs it.
// `none`: the sandbox's agent has no threads. Then it holds its main session
// alone, whatever was listed, reported or left in a pane: the sidebar shows
// no count and no thread or worktree row under it, and neither does the
// Sessions count. (Two sandboxes on one workspace folder see the same
// worktrees on disk; they are the other sandbox's.)
function threadNames(none, sandbox, listed, stateKeys, visiblePanes) {
  if (none) return [];
  const names = new Set(listed);
  const prefix = `${sandbox}::thread:`;
  for (const key of stateKeys) if (key.startsWith(prefix)) names.add(key.slice(prefix.length));
  visiblePanes.forEach(p => { if (p.sandbox === sandbox && p.thread) names.add(p.thread); });
  return [...names].sort();
}
// END thread names

// Where a thread works: 'same' (the main checkout), 'own' or 'team'. One not
// listed yet is taken for a worktree thread, the kind there always was.
function threadKind(sandbox, name) {
  return threadLists.get(sandbox)?.kind.get(name) || 'own';
}
const inMainCheckout = (sandbox, name) => threadKind(sandbox, name) === 'same';

function threadRunning(sandbox, name) {
  return threadPaneIndex(sandbox, name) >= 0
    || agentStates.has(`${sandbox}::thread:${name}`)
    || !!threadLists.get(sandbox)?.open.get(name);
}

function threadPaneIndex(sandbox, name) {
  return panes.slice(0, paneCount).findIndex(p => p.sandbox === sandbox && p.thread === name);
}

// Its plan state when it has one (the lead's view of it), else what its
// session is doing right now.
function threadMark(sandbox, name) {
  if (!threadRunning(sandbox, name)) return { mark: '○', state: 'stopped' };
  const st = typeof planThreadState === 'function' ? planThreadState(sandbox, name) : null;
  if (st && PLAN_STATE_MARK[st.state]) return { mark: PLAN_STATE_MARK[st.state], state: st.state };
  const live = agentStates.get(`${sandbox}::thread:${name}`);
  if (live === 'working') return { mark: '●', state: 'working' };
  if (live === 'attention') return { mark: '?', state: 'blocked' };
  if (agentStopWord(agentStops.get(`${sandbox}::thread:${name}`))) return { mark: '!', state: 'apistop' };
  return { mark: '', state: '' };
}

// What clicking a thread does, for its tooltip.
function threadVerb(sandbox, name) {
  if (threadPaneIndex(sandbox, name) >= 0) return `Go to ${name}`;
  if (threadRunning(sandbox, name)) return `Show ${name}`;
  return inMainCheckout(sandbox, name)
    ? `Start ${name} again: a fresh conversation in the main checkout`
    : `Start ${name} again; its worktree is kept, its session had stopped`;
}

// ✦ for what works on the main checkout (main, and the sessions beside it),
// ⑂ for a branch off it.
const sessionLabel = (sandbox, thread) =>
  (!thread ? '✦ main' : inMainCheckout(sandbox, thread) ? `✦ ${thread}` : `⑂ ${thread}`);

// A sidebar row: shown and focused on click, wherever it is. One line, read
// left to right as in the Sessions menu: the mark in a column of its own, the
// name, what it is doing in a word (said only when it is not plain idle, so
// the words that do show are the ones to read), and the pane it is in.
const SIDEBAR_STATE_WORDS = {
  starting: 'starting', working: 'working', blocked: 'waiting', done: 'done', failed: 'failed', stopped: 'stopped',
};
function sidebarRowHtml(sandbox, thread) {
  const at = sessionPaneIndex(sandbox, thread);
  const { mark, state } = sessionMark(sandbox, thread);
  // A turn ended on an API error: its own word ("usage limit"), the rest in
  // the tooltip.
  const stop = state === 'apistop' ? agentStops.get(thread ? `${sandbox}::thread:${thread}` : `${sandbox}::claude`) : null;
  const word = stop ? agentStopWord(stop) : SIDEBAR_STATE_WORDS[state];
  const badge = at >= 0 && paneCount > 1 ? `<span class="sbx-pane-badge">P${at + 1}</span>` : '';
  const verb = thread ? threadVerb(sandbox, thread) : at >= 0 ? 'Go to the main session' : 'Show the main session';
  const title = stop ? `${agentStopTitle(stop, agentClock)}\n${verb}` : verb;
  return `<button type="button" class="sbx-thread${at >= 0 ? ' shown' : ''}" data-state="${state}"
      data-sandbox="${escHtml(sandbox)}" ${thread ? `data-thread="${escHtml(thread)}"` : 'data-main'} title="${escHtml(title)}">
      <span class="thread-mark sbx-smark" data-state="${state}" aria-hidden="true">${mark || '•'}</span>
      <span class="sbx-sname">${escHtml(thread || 'main')}</span>
      ${word ? `<span class="sbx-sstate" data-state="${state}">${word}</span>` : ''}${badge}
    </button>`;
}

// Only touched when it changed: these repaint on every agent event, and a
// rebuilt button would drop the keyboard focus sitting on it.
function setHtml(el, html) { if (el.dataset.html !== html) { el.innerHTML = html; el.dataset.html = html; } }

function renderThreadViews() {
  // The Sessions button counts every session (main, beside it, and threads)
  // and turns amber while one of them is waiting for you; the menu is where
  // you find which.
  panes.forEach((p, i) => {
    const count = document.getElementById(`psessions-${i}`)?.querySelector('.session-count');
    if (!count) return;
    const shown = i < paneCount && p.sandbox && p.sandbox !== MONITOR_SANDBOX;
    const list = shown ? sandboxSessions(p.sandbox) : [];
    count.hidden = list.length < 2;
    count.textContent = String(list.length);
    count.dataset.state = list.some(t => sessionMark(p.sandbox, t).state === 'blocked') ? 'blocked' : '';
  });
  listEl.querySelectorAll('.sbx-sessions').forEach(box => {
    const sandbox = box.dataset.sandbox;
    // Main alone says nothing the row above it does not: the fold shows once
    // there is a second session to tell apart.
    box.hidden = !knownThreads(sandbox).length;
    setHtml(box, sidebarSessionsHtml(sandbox));
  });
  if (sessionMenu.idx != null) renderSessionMenu();
  // The session rows were maybe rebuilt just now, without their highlight.
  applyFocusHighlight();
}

// The main session first, as `null`, then the sessions in its checkout, then
// the threads on worktrees, each kind by name.
function sandboxSessions(sandbox) {
  const names = knownThreads(sandbox);
  return [null, ...names.filter(n => inMainCheckout(sandbox, n)), ...names.filter(n => !inMainCheckout(sandbox, n))];
}

function sessionPaneIndex(sandbox, thread) {
  const id = sessionIdentity(sandbox, thread ? 'thread' : 'claude', thread);
  return panes.slice(0, paneCount).findIndex(p => sessionIdentity(p.sandbox, p.mode, p.thread) === id);
}

// A thread's mark is threadMark's; the main session's is read the same way,
// from its hooks, and it is stopped with its sandbox.
function sessionMark(sandbox, thread) {
  if (thread) return threadMark(sandbox, thread);
  const sbx = typeof sandboxes !== 'undefined' ? sandboxes.find(s => s.name === sandbox) : null;
  if (sbx && sbx.status !== 'running') return { mark: '○', state: 'stopped' };
  const live = agentStates.get(`${sandbox}::claude`);
  if (live === 'working') return { mark: '●', state: 'working' };
  if (live === 'attention') return { mark: '?', state: 'blocked' };
  if (agentStopWord(agentStops.get(`${sandbox}::claude`))) return { mark: '!', state: 'apistop' };
  return { mark: '', state: '' };
}

// Show `thread` (null: the main session) of `sandbox` in pane `idx`. Already
// in another pane, the two trade places, so nothing on screen is lost; and a
// stopped one starts again.
function switchSession(idx, sandbox, thread) {
  const at = sessionPaneIndex(sandbox, thread);
  if (at === idx) { setFocusedPane(idx); return; }
  if (at >= 0) { movePane(at, idx); return; }
  connectPane(idx, sandbox, thread ? 'thread' : 'claude', thread);
  setFocusedPane(idx);
  saveLayout();
  if (thread) refreshThreadListSoon(sandbox);
}

// From the sidebar: on screen already, focus it; otherwise into the focused
// pane, like clicking the sandbox's row.
function reachSession(sandbox, thread) {
  if (thread) { reachThread(sandbox, thread); return; }
  const at = sessionPaneIndex(sandbox, null);
  if (at >= 0) setFocusedPane(at);
  else connectPane(focusedPane, sandbox, 'claude');
}

// ── Folded under the sidebar row ──
// Folded by default (a long list of sandboxes stays a list of sandboxes),
// with the count and the most urgent mark on the fold, so a thread waiting
// for you is seen without opening it. Open or folded is kept per sandbox in
// this browser only.
const SESSIONS_OPEN_KEY = sandbox => `sbxw.sessionsOpen.${sandbox}`;
function sessionsOpen(sandbox) {
  try { return localStorage.getItem(SESSIONS_OPEN_KEY(sandbox)) === '1'; } catch (_) { return false; }
}
function setSessionsOpen(sandbox, open) {
  try { open ? localStorage.setItem(SESSIONS_OPEN_KEY(sandbox), '1') : localStorage.removeItem(SESSIONS_OPEN_KEY(sandbox)); }
  catch (_) {}
  renderThreadViews();
}

const MARK_RANK = { blocked: 3, failed: 2, working: 1 };

function sidebarSessionsHtml(sandbox) {
  const list = sandboxSessions(sandbox);
  const open = sessionsOpen(sandbox);
  const marks = list.map(t => sessionMark(sandbox, t));
  const top = marks.reduce((a, m) => ((MARK_RANK[m.state] || 0) > (MARK_RANK[a?.state] || 0) ? m : a), null);
  const topHtml = top ? `<span class="thread-mark" data-state="${top.state}">${top.mark}</span>` : '';
  let rows = '';
  if (open) {
    const same = list.filter(t => !t || inMainCheckout(sandbox, t));
    const own = list.filter(t => t && !inMainCheckout(sandbox, t));
    // The kinds are named only when there is a worktree thread to tell them
    // apart from; main and its neighbours alone need no heading. The glyph is
    // the heading's, so the rows under it do not repeat it.
    const kind = (glyph, name, about) =>
      `<div class="sbx-sessions-kind" title="${about}"><span aria-hidden="true">${glyph}</span>${name}</div>`;
    rows = (own.length ? kind('✦', 'Main checkout', 'Same files as the main session: no worktree, no branch') : '')
      + same.map(t => sidebarRowHtml(sandbox, t)).join('')
      + (own.length ? kind('⑂', 'Own worktree', 'Each thread on a git worktree and branch of its own')
        + own.map(t => sidebarRowHtml(sandbox, t)).join('') : '');
  }
  return `<button type="button" class="sbx-sessions-toggle" data-sandbox="${escHtml(sandbox)}" aria-expanded="${open}"
      title="${open ? 'Fold' : 'Unfold'} this sandbox's sessions">
      <span class="sbx-sessions-caret" aria-hidden="true">▸</span>Sessions
      <span class="sbx-sessions-count">${list.length}</span>${open ? '' : topHtml}</button>
    ${open ? `<div class="sbx-threads">${rows}</div>` : ''}`;
}

// ── The Sessions menu ──
// One popover for the page, hung off <body> so a short pane cannot clip it,
// and placed under whichever pane's Sessions button opened it. Two sections,
// one per kind, each ending on its own "new": a session in the main checkout,
// or a thread on a worktree of its own.
const sessionMenu = { el: null, idx: null };

function toggleSessionMenu(idx) {
  if (sessionMenu.idx === idx) { closeSessionMenu(); return; }
  closeSessionMenu();
  const sandbox = panes[idx]?.sandbox;
  if (!sandbox || sandbox === MONITOR_SANDBOX || sandboxLacks(sandbox, 'threads')) return;
  if (!sessionMenu.el) {
    sessionMenu.el = document.createElement('div');
    sessionMenu.el.className = 'thread-menu session-menu';
    sessionMenu.el.setAttribute('role', 'menu');
    sessionMenu.el.addEventListener('click', onSessionMenuClick);
    document.body.appendChild(sessionMenu.el);
  }
  sessionMenu.idx = idx;
  renderSessionMenu();
  if (typeof wtPrefetch === 'function') wtPrefetch(sandbox);
  const btn = document.getElementById(`psessions-${idx}`);
  btn.setAttribute('aria-expanded', 'true');
  const r = btn.getBoundingClientRect();
  const w = sessionMenu.el.offsetWidth;
  sessionMenu.el.style.top = `${r.bottom + 4}px`;
  sessionMenu.el.style.left = `${Math.max(8, Math.min(r.left, window.innerWidth - w - 8))}px`;
  (sessionMenu.el.querySelector('.thread-menu-go:not([aria-current])') || sessionMenu.el.querySelector('button'))?.focus();
  // Sessions not read yet (a page just loaded) turn up when the list comes in.
  refreshThreadList(sandbox);
}

function closeSessionMenu() {
  if (sessionMenu.idx == null) return;
  document.getElementById(`psessions-${sessionMenu.idx}`)?.setAttribute('aria-expanded', 'false');
  sessionMenu.idx = null;
  sessionMenu.el.hidden = true;
}

// One line per session: its mark, its name, what it is doing in words, and
// where it is on screen. What a click does is said in its tooltip, and its
// one other action (Beside or Hide) takes the place of the "where" while the
// row is pointed at or focused (the sidebar rows' pattern), so the list
// reads as names and states, not as a column of buttons.
function sessionMenuRowHtml(idx, sandbox, t) {
  const at = sessionPaneIndex(sandbox, t);
  const here = at === idx;
  const { mark, state } = sessionMark(sandbox, t);
  const words = THREAD_STATE_WORDS[state] ?? 'Idle';
  const where = here ? 'here' : at >= 0 ? `P${at + 1}` : '';
  const verb = here ? 'Shown in this pane'
    : at >= 0 ? `In pane ${at + 1}: pick it to swap the two panes`
    : state === 'stopped' ? 'Stopped: pick it to start it again in this pane' : 'Show it in this pane';
  const name = !t ? 'main' : t;
  const team = t && threadKind(sandbox, t) === 'team' ? '<span class="sm-tag" title="A thread of a shared plan: it shares one worktree with the plan\'s other threads">team</span>' : '';
  const side = !t || here ? ''
    : at >= 0
      ? `<button type="button" role="menuitem" class="sm-act" data-fold="${escHtml(t)}"
          title="Close its pane; the agent keeps running">Hide</button>`
      : `<button type="button" role="menuitem" class="sm-act" data-beside="${escHtml(t)}"
          title="${escHtml(threadVerb(sandbox, t))}, in another pane">Beside</button>`;
  return `<div class="sm-row${here ? ' here' : ''}${side ? ' has-act' : ''}" data-state="${state}">
      <button type="button" role="menuitem" class="thread-menu-go sm-go" data-session="${escHtml(t || '')}"
        ${here ? 'aria-current="true"' : ''} title="${escHtml(verb)}">
        <span class="thread-mark sm-mark" data-state="${state}" aria-hidden="true">${mark || '•'}</span>
        <span class="sm-name">${escHtml(name)}</span>${team}
        <span class="sm-state" data-state="${state}">${words}</span>
      </button>
      <span class="sm-where"${where ? ` aria-label="${here ? 'in this pane' : `in pane ${at + 1}`}"` : ''}>${where}</span>${side}
    </div>`;
}

// A section: its name, a few words on what it means, and its own "new".
function sessionMenuKindHtml(glyph, name, hint, about, newKind, newLabel, newTitle) {
  return `<div class="sm-kind" title="${escHtml(about)}">
      <span class="sm-kind-name"><span class="sm-kind-glyph" aria-hidden="true">${glyph}</span>${name}</span>
      <span class="sm-kind-hint">${hint}</span>
      <button type="button" role="menuitem" class="sm-new" data-new="${newKind}" title="${escHtml(newTitle)}">+ ${newLabel}</button>
    </div>`;
}

function renderSessionMenu() {
  const idx = sessionMenu.idx;
  const p = panes[idx];
  const sandbox = p?.sandbox;
  if (!sandbox || sandbox === MONITOR_SANDBOX) { closeSessionMenu(); return; }
  const list = sandboxSessions(sandbox);
  const same = list.filter(t => !t || inMainCheckout(sandbox, t));
  const own = list.filter(t => t && !inMainCheckout(sandbox, t));
  const shown = own.filter(n => threadPaneIndex(sandbox, n) >= 0).length;
  const hidden = own.length - shown;
  // Only the bulk actions that would do something, and none for one thread.
  const bulk = own.length < 2 || !(hidden || shown) ? '' : `
    <div class="sm-bulk">
      ${hidden ? `<button type="button" role="menuitem" data-all="show"
        title="Put every thread on screen, as far as the window has room">Show all ${hidden}</button>` : ''}
      ${shown ? `<button type="button" role="menuitem" data-all="fold"
        title="Close every thread's pane; their agents keep running">Hide all</button>` : ''}
    </div>`;
  setHtml(sessionMenu.el, `
    <div class="sm-head" title="Pick a session to show it in this pane. Each keeps running when it is not shown.">
      <strong>Sessions</strong><span class="sm-sandbox">${escHtml(sandbox)}</span>
    </div>
    <section class="sm-section">
      ${sessionMenuKindHtml('✦', 'Main checkout', 'same files',
        'Same files as the main session: no worktree, no branch.', 'same', 'Session',
        'Another Claude on the main checkout: a second conversation about the same files. Two agents editing one file can overwrite each other.')}
      <div class="sm-list">${same.map(t => sessionMenuRowHtml(idx, sandbox, t)).join('')}</div>
    </section>
    <section class="sm-section">
      ${sessionMenuKindHtml('⑂', 'Own worktree', 'a branch each',
        'Each thread works on a git worktree and branch of its own.', 'own', 'Thread',
        'A new thread: another Claude on a git worktree and branch of its own')}
      ${own.length
        ? `<div class="sm-list">${own.map(t => sessionMenuRowHtml(idx, sandbox, t)).join('')}</div>${bulk}
           ${typeof wtMenuCardHtml === 'function' ? wtMenuCardHtml(sandbox, own) : ''}`
        : '<p class="sm-empty">No threads yet.</p>'}
    </section>`);
  sessionMenu.el.hidden = false;
}

function onSessionMenuClick(e) {
  const idx = sessionMenu.idx;
  const sandbox = panes[idx]?.sandbox;
  const b = e.target.closest('button');
  if (!b || !sandbox || b.disabled) return;
  // Hide keeps the menu open, so several can go in a row; anything that takes
  // you somewhere closes it.
  if (b.dataset.fold) { foldThread(sandbox, b.dataset.fold); return; }
  closeSessionMenu();
  if (b.dataset.new) openThread(idx, b.dataset.new === 'same');
  else if (b.dataset.beside) reachThread(sandbox, b.dataset.beside, idx);
  else if ('session' in b.dataset) switchSession(idx, sandbox, b.dataset.session || null);
  else if (b.dataset.all === 'show') showAllThreads(sandbox, idx);
  else if (b.dataset.all === 'fold') foldAllThreads(sandbox);
  else if ('map' in b.dataset) openWorktrees(sandbox, idx);
}

document.addEventListener('mousedown', e => {
  if (sessionMenu.idx == null) return;
  if (sessionMenu.el.contains(e.target) || e.target.closest(`#psessions-${sessionMenu.idx}`)) return;
  closeSessionMenu();
}, true);
window.addEventListener('resize', closeSessionMenu);

// Arrow keys move between its rows, as in the ⋯ menu.
document.addEventListener('keydown', e => {
  if (sessionMenu.idx == null) return;
  if (e.key === 'Escape') {
    const idx = sessionMenu.idx;
    closeSessionMenu();
    document.getElementById(`psessions-${idx}`)?.focus();
    return;
  }
  if (!['ArrowDown', 'ArrowUp'].includes(e.key)) return;
  // Visible ones only: a row's Beside or Hide shows once the row has focus.
  const items = [...sessionMenu.el.querySelectorAll('button:not(:disabled)')].filter(b => b.offsetParent);
  if (!items.length) return;
  const at = items.indexOf(document.activeElement);
  const next = e.key === 'ArrowDown' ? (at + 1) % items.length : (at - 1 + items.length) % items.length;
  items[next].focus();
  e.preventDefault();
});

// On screen already: focus it. Otherwise show it beside, in another pane.
function reachThread(sandbox, name, fromIdx = focusedPane) {
  const at = threadPaneIndex(sandbox, name);
  if (at >= 0) { setFocusedPane(at); return; }
  showThread(fromIdx, sandbox, name);
  saveLayout();
  refreshThreadListSoon(sandbox);
}

function foldThread(sandbox, name) {
  const at = threadPaneIndex(sandbox, name);
  if (at < 0) return;
  if (paneCount > 1) closePane(at); else emptyPane(at);
  saveLayout();
  refreshThreadList(sandbox);
}

// Right to left, so closing one never moves the next one to close.
function foldAllThreads(sandbox) {
  panes.slice(0, paneCount)
    .map((p, i) => (p.sandbox === sandbox && p.thread ? i : -1))
    .filter(i => i >= 0).reverse()
    .forEach(i => { if (paneCount > 1) closePane(i); else emptyPane(i); });
  const main = panes.slice(0, paneCount).findIndex(p => p.sandbox === sandbox && !p.thread);
  if (main >= 0) setFocusedPane(main);
  saveLayout();
  refreshThreadList(sandbox);
}

// Only into room the window has: showThread would otherwise take over a pane,
// and "show all" must not hide one thread to show another. What does not fit
// stays a folded tab.
function showAllThreads(sandbox, fromIdx) {
  const roomy = () => panes.slice(0, paneCount).some(p => !p.sandbox) || paneCount < computeMaxPanes();
  // A stopped thread starts a session, and the daemon caps how many run.
  let sessions = threadLists.get(sandbox)?.room ?? Infinity;
  for (const name of knownThreads(sandbox)) {
    if (threadPaneIndex(sandbox, name) >= 0) continue;
    if (!roomy()) break;
    const stopped = !threadRunning(sandbox, name);
    if (stopped && sessions <= 0) continue;
    if (stopped) sessions--;
    showThread(fromIdx, sandbox, name);
  }
  refreshThreadListSoon(sandbox);
  const main = panes.slice(0, paneCount).findIndex(p => p.sandbox === sandbox && !p.thread);
  if (main >= 0) setFocusedPane(main);
  saveLayout();
  renderThreadViews();
}

// ── Lead ──────────────────────────────────────────────────────────────────
// Lead makes the sandbox's main session its lead: sbxw installs `/lead` and
// the plan tools, then types `/lead` into the agent. The pane is switched to
// that agent first, so you see it start.
async function startLead(idx) {
  const pane = panes[idx];
  const sandbox = pane?.sandbox;
  if (!sandbox || pane.thread || sandboxLacks(sandbox, 'lead')) return;
  // Lit, the button is the way out: it ends team mode, after asking.
  if (typeof isLeading === 'function' && isLeading(sandbox)) { askEndLead(idx); return; }
  // Waiting for an idle agent, or for the session's confirmation: cancel.
  const pending = typeof leadPending === 'function' ? leadPending(sandbox) : null;
  if (pane.mode !== 'claude') connectPane(idx, sandbox, 'claude');
  const btn = document.getElementById(`plead-${idx}`);
  btn.disabled = true;
  // The toggle shows what the daemon says, from the `lead` events: it is
  // not lit before the session confirmed.
  const route = pending ? 'lead/cancel' : 'lead';
  let res;
  try {
    res = await (await fetch(`/api/sandboxes/${encodeURIComponent(sandbox)}/${route}`, { method: 'POST' })).json();
  } catch (e) {
    res = { ok: false, error: e.message };
  }
  btn.disabled = false;
  if (typeof refreshLeads === 'function') refreshLeads();
  if (!res.ok) pane.term.write(`\r\n\x1b[31m[sbxw] Team: ${res.error}\x1b[0m\r\n`);
}

// ── Remote Control ──
// Started from the ⋯ menu by typing /remote-control into the session, which
// then prints its claude.ai/code link in the pane. Whether it is on is read
// from Claude Code's own session registry inside the sandbox, not from the
// screen: on connect, when the menu opens, a few times after a press
// (connecting takes seconds), and every 15 s for the panes it applies to. On,
// the menu row is only an indicator, and a dot on ⋯ says so from the bar.
//
// Remote Control refuses the setup token sbxw injects, so the login is read
// too: a token sandbox is offered the switch to a claude.ai login (sbxw stops
// injecting the token for good and types /login), one with no login is told
// to log in.
const REMOTE_POLL_MS = 15000;
const remoteInFlight = new Set();
// Panes whose press is being answered: the row stays dark until it is.
const remoteStarting = new Set();

function remoteBase(sandbox) {
  return `/api/sandboxes/${encodeURIComponent(sandbox)}/remote-control`;
}

// `active`: true, false, or null for not known (yet), kept on the pane as
// `pane.remote` for the ⋯ menu to read when it opens.
function paintRemoteButton(idx, active) {
  const pane = panes[idx];
  if (!pane) return;
  pane.remote = active;
  const more = document.getElementById(`pmore-${idx}`);
  if (more) {
    more.classList.toggle('remote-on', active === true);
    more.title = active === true
      ? 'Remote control is on: this session is reachable from claude.ai/code and the Claude app. Also SSH, environment file, reconnect'
      : pane.noRemote ? 'SSH, environment file, reconnect'
      : 'Remote control, SSH, environment file, reconnect';
  }
  if (paneMenu.idx === idx) renderPaneMenu();
}

async function refreshRemoteState(idx) {
  const pane = panes[idx];
  const sandbox = pane?.sandbox;
  if (!remoteApplies(idx) || remoteInFlight.has(idx)) return null;
  const thread = pane.thread;
  remoteInFlight.add(idx);
  let state;
  try {
    const q = thread ? `?thread=${encodeURIComponent(thread)}` : '';
    state = await (await fetch(remoteBase(sandbox) + q)).json();
  } catch (e) {
    state = { ok: false, error: e.message };
  } finally {
    remoteInFlight.delete(idx);
  }
  // The pane may show something else by now.
  if (pane.sandbox !== sandbox || pane.thread !== thread || pane.mode === 'bash') return null;
  paintRemoteButton(idx, state.ok ? !!state.active : null);
  return state;
}

setInterval(() => {
  if (document.visibilityState !== 'visible') return;
  for (let i = 0; i < paneCount; i++) if (remoteApplies(i)) refreshRemoteState(i);
}, REMOTE_POLL_MS);

async function startRemoteControl(idx) {
  const pane = panes[idx];
  const sandbox = pane?.sandbox;
  if (!remoteApplies(idx) || pane.remote === true || remoteStarting.has(idx)) return;
  const base = remoteBase(sandbox);
  const body = { thread: pane.thread || null };
  const say = (msg, color = 31) => pane.term.write(`\r\n\x1b[${color}m[sbxw] Remote control: ${msg}\x1b[0m\r\n`);
  remoteStarting.add(idx);
  try {
    const state = await refreshRemoteState(idx);
    if (!state) return;
    if (!state.ok) { say(state.error); return; }
    if (state.active) return;
    if (state.login === 'helper') { say(state.advice || 'an apiKeyHelper outranks the login; recreate this sandbox on sbx 0.50+'); return; }
    if (state.login === 'missing') { say('not logged in to claude.ai; run /login here, then choose Remote control again'); return; }
    if (state.login === 'token') {
      const yes = confirm(
        `“${sandbox}” is signed in with a setup token (CLAUDE_CODE_OAUTH_TOKEN), which Remote Control refuses.\n\n` +
        'Switch it to a claude.ai login? sbxw stops injecting the token into this sandbox for good, and types /login ' +
        'here for you to finish. Then choose Remote control again.');
      if (!yes) return;
      const res = await postJsonOrError(`${base}/login`, body);
      if (res.ok) say('finish the login above, then choose Remote control again', 33);
      else say(res.error);
      return;
    }
    const res = await postJsonOrError(base, body);
    if (!res.ok) { say(res.error); return; }
    // Lit by the registry once Claude has connected, not before.
    for (const ms of [2500, 6000, 12000]) setTimeout(() => refreshRemoteState(idx), ms);
  } finally {
    remoteStarting.delete(idx);
    if (paneMenu.idx === idx) renderPaneMenu();
  }
}

// ── Groups ────────────────────────────────────────────────────────────────
// A sandbox shown in more than one pane (its agent and its threads) is one
// piece of work, so its panes sit side by side and share a thin outline. The
// outline is drawn per edge, only where a pane does not touch another of its
// group, so a group reads as one block rather than as boxes in a row.

const GROUP_COLORS = ['var(--c-group-1)', 'var(--c-group-2)', 'var(--c-group-3)', 'var(--c-group-4)'];

// A colour picked for a sandbox's group, from its chip. Kept in this browser
// only, like the terminal colours: it is how this person tells their groups
// apart, not a fact about the sandbox.
const GROUP_COLOR_KEY = sandbox => `sbxw.groupColor.${sandbox}`;
function pickedGroupColor(sandbox) {
  try { const c = localStorage.getItem(GROUP_COLOR_KEY(sandbox)); return /^#[0-9a-f]{6}$/i.test(c || '') ? c : ''; }
  catch (_) { return ''; }
}
function setGroupColor(sandbox, c) {
  try { c ? localStorage.setItem(GROUP_COLOR_KEY(sandbox), c) : localStorage.removeItem(GROUP_COLOR_KEY(sandbox)); }
  catch (_) {}
  schedulePaintGroups();
}

// A native picker opened under the chip clicked. A fresh input each time: a
// browser keeps a still-open picker where it first anchored, so moving one
// input to another chip opened it under the previous chip. A
// `var(--c-group-n)` default is resolved to hex, the only form it takes.
let groupColorInput = null;
function newGroupColorInput(r) {
  groupColorInput?.remove();
  groupColorInput = Object.assign(document.createElement('input'), { type: 'color', className: 'group-color-input', tabIndex: -1 });
  groupColorInput.setAttribute('aria-hidden', 'true');
  Object.assign(groupColorInput.style, { left: `${r.left}px`, top: `${r.bottom}px` });
  document.body.appendChild(groupColorInput);
  return groupColorInput;
}
function toHex(css) {
  const probe = document.createElement('span');
  probe.style.color = css;
  document.body.appendChild(probe);
  const rgb = getComputedStyle(probe).color.match(/\d+/g) || [0, 0, 0];
  probe.remove();
  return '#' + rgb.slice(0, 3).map(n => Number(n).toString(16).padStart(2, '0')).join('');
}
document.addEventListener('click', e => {
  const chip = e.target.closest('.pane-bar .role-chip');
  if (!chip) return;
  const p = panes[Number(chip.id.slice('prole-'.length))];
  if (!p || !p.sandbox) return;
  const sandbox = p.sandbox;
  const input = newGroupColorInput(chip.getBoundingClientRect());
  input.value = toHex(p.el.style.getPropertyValue('--group-color') || 'var(--c-group-1)');
  input.oninput = () => setGroupColor(sandbox, input.value.toLowerCase());
  // Laid out before it opens: a picker shown on an input the browser has not
  // placed yet anchors at the window's top-left corner.
  void input.getBoundingClientRect();
  requestAnimationFrame(() => { input.showPicker ? input.showPicker() : input.click(); });
});
document.addEventListener('contextmenu', e => {
  const chip = e.target.closest('.pane-bar .role-chip');
  if (!chip) return;
  const p = panes[Number(chip.id.slice('prole-'.length))];
  if (!p || !p.sandbox || !pickedGroupColor(p.sandbox)) return;
  e.preventDefault();
  setGroupColor(p.sandbox, '');
});

// Reorder the visible panes so each sandbox's panes are contiguous, in the
// order the sandboxes first appear, keeping the order they are in within a
// group (a person may have dragged a thread ahead of its agent). An empty
// pane keeps its slot, so one can be swapped anywhere, unless it sits inside
// a group (a gap there would split the group apart), which it then follows.
// Only the
// panes whose content changes are reconnected: a reconnect replays the
// session, so it costs a repaint, never the session.
function regroupPanes() {
  const vis = panes.slice(0, paneCount);
  const now = vis.map(p => ({ sandbox: p.sandbox, mode: p.mode, thread: p.thread }));
  const first = new Map();
  now.forEach((d, i) => { if (d.sandbox && !first.has(d.sandbox)) first.set(d.sandbox, i); });
  const want = now
    .map((d, i) => ({ d, i, k: d.sandbox ? first.get(d.sandbox) : i }))
    .sort((a, b) => a.k - b.k || a.i - b.i)
    .map(x => x.d);
  applyPaneOrder(now, want);
}

// Put the sessions `want` lists into the visible panes, in that order. `now`
// is what the panes show. Only the panes whose content changes are emptied
// first, then reconnected, so no session is ever open in two panes at once.
function applyPaneOrder(now, want) {
  const same = (a, b) => a.sandbox === b.sandbox && a.mode === b.mode && a.thread === b.thread;
  const moved = want.map((d, i) => (same(d, now[i]) ? -1 : i)).filter(i => i >= 0);
  if (!moved.length) return;
  moved.forEach(i => emptyPane(i));
  moved.forEach(i => { if (want[i].sandbox) connectPane(i, want[i].sandbox, want[i].mode, want[i].thread); });
}

let groupsQueued = false;
function schedulePaintGroups() {
  if (groupsQueued) return;
  groupsQueued = true;
  requestAnimationFrame(() => { groupsQueued = false; paintGroups(); renderThreadViews(); });
}
window.addEventListener('resize', schedulePaintGroups);

// How a thread's reported state reads on its chip.
// The thread menu spells these out beside the mark.
const THREAD_STATE_WORDS = {
  starting: 'Starting', working: 'Working', blocked: 'Waiting for you', done: 'Done',
  failed: 'Failed', stopped: 'Stopped',
};
const PLAN_STATE_MARK = { starting: '…', working: '●', blocked: '?', done: '✓', failed: '✕' };

function paintGroups() {
  if (typeof refreshPlanButtons === 'function') refreshPlanButtons();
  const vis = panes.slice(0, paneCount);
  const count = new Map();
  vis.forEach(p => {
    if (p.sandbox && p.sandbox !== MONITOR_SANDBOX) count.set(p.sandbox, (count.get(p.sandbox) || 0) + 1);
  });
  const colorOf = new Map();
  vis.forEach(p => {
    if ((count.get(p.sandbox) || 0) > 1 && !colorOf.has(p.sandbox))
      colorOf.set(p.sandbox, pickedGroupColor(p.sandbox) || GROUP_COLORS[colorOf.size % GROUP_COLORS.length]);
  });
  const rects = vis.map(p => p.el.getBoundingClientRect());
  const near = (a, b) => Math.abs(a - b) <= 3;
  panes.forEach((p, i) => {
    p.el.classList.remove('grouped', 'edge-t', 'edge-r', 'edge-b', 'edge-l');
    const color = i < paneCount ? colorOf.get(p.sandbox) : null;
    p.groupColor = color || null;
    // A thread always names itself; the agent says "main" only when it has a
    // thread on screen to be told apart from.
    const chip = document.getElementById(`prole-${i}`);
    const thread = p.sandbox ? p.thread : null;
    // Where a thread of an approved plan stands, from its own reports; and
    // whether the main session is leading a plan right now.
    const st = thread && typeof planThreadState === 'function' ? planThreadState(p.sandbox, thread) : null;
    const leading = !thread && p.sandbox && typeof isLeading === 'function' && isLeading(p.sandbox);
    const leadWait = !thread && p.sandbox && typeof leadPending === 'function' ? leadPending(p.sandbox) : null;
    const orphan = !thread && p.sandbox && typeof planWithoutLead === 'function' && planWithoutLead(p.sandbox);
    // Team mode is said once, by its toggle lit On (kept on the bar while it
    // is, focused or not) and the stripe on the bar, not a second time by a
    // "★ lead" chip beside it. The chip stays "main" among its threads.
    chip.textContent = thread ? `${sessionLabel(p.sandbox, thread)}${st ? ` ${PLAN_STATE_MARK[st.state] || ''}` : ''}` : 'main';
    p.el.classList.toggle('leading', !!leading && i < paneCount);
    const leadBtn = document.getElementById(`plead-${i}`);
    if (leadBtn) {
      leadBtn.setAttribute('aria-pressed', String(!!leading));
      const say = typeof leadToggleText === 'function'
        ? leadToggleText(!!leading, leadWait, !!orphan, typeof leadReason === 'function' && p.sandbox ? leadReason(p.sandbox) : '')
        : { label: leading ? 'On' : 'Off', title: null };
      leadBtn.querySelector('.lead-state').textContent = say.label;
      leadBtn.classList.toggle('lead-pending', !!leadWait);
      // Say on hover what a click does in each state.
      leadBtn.dataset.title ??= leadBtn.title;
      leadBtn.title = say.title || leadBtn.dataset.title;
    }
    chip.title = st ? `${st.state}${st.summary ? `: ${st.summary}` : ''}` : '';
    chip.classList.toggle('thread', !!thread);
    chip.hidden = !(i < paneCount && p.sandbox && (thread || color));
    if (!color) { p.el.style.removeProperty('--group-color'); return; }
    p.el.style.setProperty('--group-color', color);
    p.el.classList.add('grouped');
    const r = rects[i];
    const mates = vis.filter((q, j) => j !== i && q.sandbox === p.sandbox).map(q => rects[q.index]);
    const acrossX = q => Math.min(r.right, q.right) - Math.max(r.left, q.left) > 4;
    const acrossY = q => Math.min(r.bottom, q.bottom) - Math.max(r.top, q.top) > 4;
    if (!mates.some(q => near(q.bottom, r.top) && acrossX(q))) p.el.classList.add('edge-t');
    if (!mates.some(q => near(q.top, r.bottom) && acrossX(q))) p.el.classList.add('edge-b');
    if (!mates.some(q => near(q.right, r.left) && acrossY(q))) p.el.classList.add('edge-l');
    if (!mates.some(q => near(q.left, r.right) && acrossY(q))) p.el.classList.add('edge-r');
  });
  // A group's hue is the focused pane's colour: its row follows it.
  applyFocusHighlight();
}
