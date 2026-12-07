// ── Single-tab gate ──────────────────────────────────────────────────────
//
// sbxw expects exactly one browser tab. A second one doesn't get its own
// slice of the two runtime worker threads, the PTY per sandbox, or the
// browser's six-per-origin HTTP/1.1 connection budget; it just contends
// with the first for all of it (see `api_stream` in src/web.rs). Tabs in the
// *same* browser can find each other instantly over `BroadcastChannel`
// (same-origin, cross-tab, no network round trip involved), so before
// paying for any of that, a freshly opened tab asks "is anyone already
// here?" and, if so, offers to hand off instead of piling on.
//
// This can only catch same-browser duplicates: a second window in a
// different browser, profile, or device is invisible to BroadcastChannel.
// The header's `#multi-client-warning` badge (driven by the server's live
// tab count on `/api/stream`) is what catches that case, once both are
// already running.
//
// Everything the app actually needs (xterm.js and every local script) is
// loaded from here, and only once a decision is made. That's what makes a
// duplicate tab cheap: it never opens an SSE connection, a WebSocket, or
// pulls in xterm, unless the user explicitly chooses to.

const SBXW_APP_SCRIPTS = [
  '/vendor/xterm.js',
  '/vendor/addon-fit.js',
  '/vendor/addon-canvas.js',
  // The one invisible-character list, before every script that asks it.
  '/js/invisible.js',
  '/js/util.js',
  '/js/term-color.js',
  // Before panes.js, which attaches it to each terminal it builds.
  '/js/emphasis.js',
  '/js/panes.js',
  // After panes.js, whose terminals it links and whose panes it takes drops on;
  // it calls chat-core.js and files.js only once a path is pressed or a file
  // dropped, long after they have loaded.
  '/js/pane-files.js',
  '/js/pane-controls.js',
  '/js/sandboxes.js',
  '/js/create.js',
  '/js/ports.js',
  '/js/browser.js',
  // Before files.js, whose preview renders Markdown with it (only on a click).
  '/js/markdown.js',
  '/js/files.js',
  '/js/codemap.js',
  '/js/ssh.js',
  '/js/envfile.js',
  // The pane menu's Folders dialog; panes.js opens it only on a click.
  '/js/folders.js',
  '/js/help.js',
  '/js/skills.js',
  '/js/templates.js',
  '/js/kits.js',
  '/js/mcp.js',
  '/js/hosts.js',
  '/js/mac.js',
  // Before github.js: the Secrets tab opens and closes it.
  '/js/accounts.js',
  '/js/github.js',
  '/js/approvals.js',
  // After the four dialogs it joins into one: it calls their open and close.
  '/js/setup.js',
  '/js/upload.js',
  '/js/lifecycle.js',
  '/js/main.js',
  // After main.js: the relay popup subscribes to the SSE stream that file
  // opens, and paints its buttons from the sandbox list sandboxes.js holds.
  '/js/relay.js',
  // Same reason: plan dialogs arrive on that stream too.
  '/js/plans.js',
  // Same reason: the chat dock follows chats on that stream. chat-core.js is
  // the part of it the browser side panel shares.
  '/js/chat-core.js',
  // Before worktrees.js, which binds the board's filters as it loads; board.js
  // only calls that file's helpers once drawn, so it may come first.
  '/js/board.js',
  // After plans.js: its lanes carry each thread's plan state.
  '/js/worktrees.js',
  // After worktrees.js and plans.js, whose dialogs a ticket's thread opens;
  // its own stream listeners (`tickets`, `plan`).
  '/js/kanban.js',
  // Same reason: the chat dock follows chats on that stream.
  '/js/chat-dock.js',
  // Its own stream listener (`voice`); nothing depends on it.
  '/js/concierge.js',
  // After concierge.js, whose voice reads its proposals; own `jarvis` listener.
  '/js/jarvis.js',
];

function sbxwLoadScript(src) {
  return new Promise((resolve, reject) => {
    const s = document.createElement('script');
    s.src = src;
    s.onload = resolve;
    s.onerror = () => reject(new Error(`sbxw: failed to load ${src}`));
    document.body.appendChild(s);
  });
}

// Scripts share one global scope and depend on load order (main.js reads
// globals `panes.js` and friends declare), so this loads them one at a time
// rather than in parallel.
function sbxwLoadApp() {
  SBXW_APP_SCRIPTS
    .reduce((chain, src) => chain.then(() => sbxwLoadScript(src)), Promise.resolve())
    .catch(err => console.error(err));
}

// Older browsers without BroadcastChannel have no way to detect a duplicate
// tab; just boot normally.
if (typeof BroadcastChannel === 'undefined') {
  sbxwLoadApp();
} else {
  const bc = new BroadcastChannel('sbxw-singleton');
  const myId = Math.random().toString(36).slice(2);
  let heardPong = false;
  // Only a tab that has actually decided to run the app answers pings or
  // focus-requests; a tab still mid-decision (showing its own interstitial)
  // has no app running here to hand off to. Two tabs opened within the same
  // ~200ms window can both miss each other and both boot; that race is
  // accepted rather than solved, same tradeoff any peer-election over a
  // fixed timeout makes.
  let isRunning = false;

  const flashPage = () => {
    document.documentElement.classList.add('sbxw-flash');
    setTimeout(() => document.documentElement.classList.remove('sbxw-flash'), 900);
  };

  bc.onmessage = ev => {
    const msg = ev.data;
    if (!msg) return;
    if (msg.type === 'ping' && isRunning) {
      bc.postMessage({ type: 'pong', id: myId });
    } else if (msg.type === 'pong' && msg.id !== myId) {
      heardPong = true;
    } else if (msg.type === 'focus-request' && isRunning) {
      window.focus();
      flashPage();
    }
  };

  // Clicking the header's "N tabs open" warning asks any other running tab
  // to raise its hand, the same handoff the interstitial below offers, but
  // reachable after a tab has already chosen to boot despite a duplicate.
  document.getElementById('multi-client-warning')
    ?.addEventListener('click', () => bc.postMessage({ type: 'focus-request' }));

  bc.postMessage({ type: 'ping', id: myId });

  setTimeout(() => {
    if (!heardPong) {
      isRunning = true;
      sbxwLoadApp();
      return;
    }

    // Another tab is already running; offer to hand off instead of booting
    // a second full app here.
    const overlay = document.getElementById('singleton-overlay');
    overlay.hidden = false;

    document.getElementById('singleton-focus').addEventListener('click', ev => {
      bc.postMessage({ type: 'focus-request' });
      const btn = ev.currentTarget;
      btn.textContent = 'Sent. You can close this tab';
      btn.disabled = true;
    });

    document.getElementById('singleton-anyway').addEventListener('click', () => {
      overlay.hidden = true;
      isRunning = true;
      sbxwLoadApp();
    });
  }, 200);
}
