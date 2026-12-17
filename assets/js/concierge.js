// ── Jarvis, the voice side (the code still says "concierge") ─────────────
// The voice side of sbxw, apart from the chat dock (which talks to the
// `ephemeral-chat` sandboxes): a 🎙 button beside it opens its own panel.
// The person reads its name as Jarvis; identifiers, CSS classes (`vc-*`)
// and the `[voice]` table keep the old one.
// See `.sbxw-artifacts/specs/concierge-vocal.md` and docs/jarvis.md.
//
// * **No language model here.** What is said becomes text (Parakeet, in the
//   daemon) and goes to an agent as it was said; what an agent writes is
//   read aloud as it was written (Voxtral TTS, a local server the daemon
//   starts). Nothing is reworded on the way. Jarvis's brain is a Claude
//   session in the `sbxw-jarvis` sandbox, an agent like any other: picked
//   in the bar, it is where the words go (see JARVIS below).
// * **Push-to-talk only**: hold the button, or the key `[voice]` names (F8 by
//   default; no terminal binds it). Nothing listens while nothing is held.
// * **The page resamples**: MediaRecorder's own container (webm, mp4) is
//   decoded here and sent as 16 kHz mono f32, so the daemon parses no audio
//   format. The audio never leaves the tab otherwise and is never stored.
// * **The models are a decision**: until they are installed the panel says
//   which command installs them, and offers a button that asks first.
//
// Loaded after main.js: it listens on `sbxwStream` for `voice` events.

const vcEl = id => document.getElementById(id);
const vcLauncher = vcEl('vc-launcher');
const vcMic = vcEl('vc-l-mic');
const vcStopBtn = vcEl('vc-l-stop');
const vcOpenBtn = vcEl('vc-l-open');
const vcPanel = vcEl('vc-panel');
const vcLog = vcEl('vc-log');
const vcSetup = vcEl('vc-setup');
const vcTalk = vcEl('vc-talk');

const VC_RATE = 16000;
let vcStatus = null;
let vcOpen = false;
let vcRec = null; // { recorder, chunks, stream, started }
let vcBusy = false;
let vcStarting = false;
function vcMb(n) { return `${Math.round(n / 1e6)} MB`; }
function vcGb(mb) { return `${(mb / 1000).toFixed(1)} GB`; }

function vcKey() { return (vcStatus && vcStatus.push_to_talk_key) || 'F8'; }
function vcReady() { return !!(vcStatus && vcStatus.ready && vcStatus.compiled); }

// ── Setup: what is missing, and how to get it ────────────────────────────
function vcRenderSetup() {
  const s = vcStatus;
  vcSetup.replaceChildren();
  if (!s) return;
  const p = (cls, text) => { const e = document.createElement('p'); e.className = cls; e.textContent = text; return e; };
  const code = text => { const c = document.createElement('code'); c.textContent = text; return c; };

  if (!window.isSecureContext) {
    vcSetup.append(p('vc-warn', 'The browser only lends the microphone to a page served on 127.0.0.1 or over HTTPS. Open sbxw at http://127.0.0.1:7681 to talk.'));
  }
  if (!s.compiled) {
    vcSetup.append(p('vc-warn', 'This sbxw was built without voice. Rebuild it with:'), code('cargo build --release --features voice'));
  }
  const job = s.job;
  if (job && (job.state === 'running' || job.state === 'verifying')) {
    const pct = job.total ? Math.floor(job.done * 100 / job.total) : 0;
    const row = document.createElement('div');
    row.className = 'vc-progress';
    const bar = document.createElement('progress');
    bar.max = 100; bar.value = pct;
    const label = p('vc-dim', `${job.state === 'verifying' ? 'Checking' : 'Downloading'} ${job.model} · ${job.file}: ${pct}% (${vcMb(job.done)} / ${vcMb(job.total)})`);
    const cancel = document.createElement('button');
    cancel.type = 'button'; cancel.className = 'vc-btn'; cancel.textContent = 'Cancel';
    cancel.onclick = () => fetch('/api/voice/cancel', { method: 'POST' });
    row.append(bar, label, cancel);
    vcSetup.append(row);
    return;
  }
  if (!s.ready) {
    const list = document.createElement('ul');
    list.className = 'vc-models';
    for (const m of s.models || []) {
      const li = document.createElement('li');
      const st = m.installed.state === 'ready' ? '✓' : m.installed.state === 'partial' ? `partial, ${vcMb(m.installed.have)}` : `~${m.approx_mb} MB`;
      li.textContent = `${m.role.toUpperCase()} · ${m.label} (${m.license}): ${st}`;
      list.append(li);
    }
    if (s.speech?.supported) {
      const li = document.createElement('li');
      li.textContent = `RUNTIME · ${s.speech.runtime}, fetched by uvx: ${s.speech.runtime_ready ? '✓' : 'needs uv installed'}`;
      list.append(li);
    }
    vcSetup.append(p('vc-text', `Voice needs local models, about ${vcGb(s.approx_mb)}. Install them from a terminal:`), code(s.hint || 'sbxw voice install'), p('vc-dim', 'or here:'), list);
    if (job && job.state === 'failed') vcSetup.append(p('vc-warn', `Last download failed: ${job.error || 'unknown error'}`));
    if (job && job.state === 'cancelled') vcSetup.append(p('vc-dim', 'Download cancelled; installing resumes where it stopped.'));
    const go = document.createElement('button');
    go.type = 'button'; go.className = 'vc-btn vc-primary';
    go.textContent = `Install voice (~${vcGb(s.approx_mb)})`;
    go.onclick = async () => {
      if (!confirm(`Download about ${vcGb(s.approx_mb)} of models into ${s.dir}?\nIt can be cancelled and resumed.`)) return;
      const r = await fetch('/api/voice/install', { method: 'POST' }).then(r => r.json()).catch(() => null);
      if (r && !r.ok) vcSay('err', r.error);
    };
    vcSetup.append(go);
  }
}

function vcRender() {
  vcRenderSetup();
  // The relay dialog's "Read aloud" shows only once the voice is set up.
  if (typeof relaySyncReadButton === 'function') relaySyncReadButton();
  const ready = vcReady() && window.isSecureContext;
  vcTalk.disabled = !ready || vcBusy;
  vcTalk.classList.toggle('recording', !!vcRec && !vcRec.dest);
  vcTalk.classList.toggle('busy', vcBusy && !vcRec);
  // A glyph, so what it does and why it is off are in its title. The
  // privacy note lives here too rather than as a line under the input.
  const talk = !vcStatus ? `Hold to talk (${vcKey()})`
    : !vcStatus.compiled ? 'Talking is off: this sbxw was built without voice. Type instead.'
    : !vcStatus.ready ? 'Talking is off until the voice models are installed (see above). Type instead.'
    : !window.isSecureContext ? 'Talking is off: the microphone needs sbxw on 127.0.0.1 or HTTPS. Type instead.'
    : vcRec && !vcRec.dest ? 'Listening: release to send'
    : vcBusy ? 'Transcribing…'
    : `Hold to talk (${vcKey()}). Speech is turned into text on this machine; the audio is never kept.${vcStatus.speech?.supported ? '' : ' Reading aloud needs a Mac with Apple Silicon.'}`;
  vcTalk.title = talk;
  vcTalk.setAttribute('aria-label', vcRec || vcBusy || !ready ? talk : `Hold to talk (${vcKey()})`);
  vcLauncher.classList.toggle('ready', ready);
  vcLauncher.classList.toggle('listening', !!vcRec && !vcRec.dest);
  vcLauncher.classList.toggle('busy', vcBusy && !vcRec);
  vcMic.setAttribute('aria-pressed', String(!!vcRec && !vcRec.dest));
  vcMic.title = !ready ? 'Voice is not set up: click to see why'
    : vcRec ? 'Listening: click to send'
      : vcBusy ? 'Transcribing…' : `Click to talk, click again to send (or hold ${vcKey()})`;
  document.querySelectorAll('.pane-dictate-btn').forEach(b => {
    b.classList.toggle('recording', !!vcRec?.dest && vcRec.dest.pane === +b.dataset.pane);
    b.classList.toggle('busy', vcBusy && !vcRec);
  });
  // On <body>, so a pane opened later shows its button too.
  document.body.classList.toggle('voice-ready', vcReady());
  // The "Read aloud" icon on messages shows only when the voice can speak.
  document.body.classList.toggle('voice-speaks', vcCanSpeak());
  vcLauncher.querySelector('kbd').textContent = vcKey();
}

// Something was added to a closed panel: a dot on the bar's Open says so
// until the panel is opened.
function vcNews() {
  if (vcOpen) return;
  vcLauncher.classList.add('news');
  vcOpenBtn.title = 'Open the Jarvis panel: something new is in it';
}

function vcSay(who, text, meta) {
  // The panel stays closed: an error is a toast, and Open in the bar shows
  // that something new is in there.
  if (who === 'err' && !vcOpen) showToast(text, 'error');
  vcNews();
  const row = document.createElement('div');
  row.className = `vc-msg vc-${who}`;
  row.append(document.createTextNode(text));
  if (meta) {
    const m = document.createElement('span');
    m.className = 'vc-meta'; m.textContent = meta;
    row.append(m);
  }
  vcLog.append(row);
  vcLog.scrollTop = vcLog.scrollHeight;
  return row;
}

async function vcRefresh() {
  try { vcStatus = await fetch('/api/voice').then(r => r.json()); } catch (_) { vcStatus = null; }
  vcRender();
}

// ── Recording ────────────────────────────────────────────────────────────
// `dest`: null for the concierge, `{ pane }` to dictate into a terminal.
async function vcStart(dest = null) {
  vcSpeech.stop(); // speaking over the voice interrupts it
  vcWarm(false);
  if (dest && (!vcReady() || !window.isSecureContext)) {
    showToast(!window.isSecureContext ? 'The microphone needs sbxw on 127.0.0.1' : `Voice is not installed: run ${vcStatus?.hint || 'sbxw voice install'}`, 'error');
    return;
  }
  if (vcRec || vcBusy || vcStarting || !vcReady() || !window.isSecureContext) return;
  let stream;
  // The microphone takes a moment to open; a second click meanwhile is not a second start.
  vcStarting = true;
  try {
    stream = await navigator.mediaDevices.getUserMedia({ audio: { channelCount: 1, echoCancellation: true, noiseSuppression: true } });
  } catch (e) {
    vcStarting = false;
    if (dest) showToast(`No microphone: ${e.message || e}`, 'error');
    else vcSay('err', `No microphone: ${e.message || e}`);
    return;
  }
  const recorder = new MediaRecorder(stream);
  const rec = { recorder, chunks: [], stream, started: performance.now(), dest };
  recorder.ondataavailable = e => { if (e.data.size) rec.chunks.push(e.data); };
  // In slices, so what was said so far can be shown while it is being said.
  recorder.start(VC_LIVE_SLICE_MS);
  vcStarting = false;
  vcRec = rec;
  vcRender();
  vcLiveLoop(rec);
}

// ── Words as they are said ───────────────────────────────────────────────
// Parakeet transcribes a whole recording, not a stream, so the preview is
// the recording so far, transcribed again every couple of seconds. It is
// provisional: shown beside where the words will go, never typed or sent.
// Only what `vcStop` gets back counts. A preview that takes long is asked
// for less often, and a long dictation previews its last half minute.
//
// Where the delay went: the recorder hands audio over a slice at a time (the
// newest words wait for the slice to close), and the pause between previews
// used to come *after* each one, so a cycle was the pause plus the decode,
// the upload and the transcription. Now the slices are short and the cycle
// is counted from the start of a preview, so its own work is inside it.
const VC_LIVE_SLICE_MS = 250;
const VC_LIVE_FIRST_MS = 800;
const VC_LIVE_EVERY_MS = 1200;
const VC_LIVE_WINDOW_S = 30;
let vcLiveEl = null;

async function vcLiveLoop(rec) {
  let seen = 0;
  let every = VC_LIVE_EVERY_MS;
  let next = performance.now() + VC_LIVE_FIRST_MS;
  while (vcRec === rec) {
    await new Promise(res => setTimeout(res, Math.max(0, next - performance.now())));
    if (vcRec !== rec) break;
    const began = performance.now();
    next = began + every;
    if (rec.chunks.length === seen) continue;
    seen = rec.chunks.length;
    try {
      let pcm = await vcToPcm(new Blob(rec.chunks, { type: rec.recorder.mimeType }));
      const cut = pcm.length > VC_LIVE_WINDOW_S * VC_RATE;
      if (cut) pcm = pcm.slice(pcm.length - VC_LIVE_WINDOW_S * VC_RATE);
      if (vcRec !== rec) break;
      const r = await fetch('/api/voice/transcribe', {
        method: 'POST', headers: { 'content-type': 'application/octet-stream' }, body: pcm.buffer,
      }).then(r => r.json());
      if (vcRec !== rec) break;
      if (r.ok && r.text) vcLiveShow(rec, (cut ? '… ' : '') + r.text);
      // The model is shared with the final transcription: at most about two
      // thirds of the time goes to previews, so a stop is rarely queued
      // behind one for long.
      every = Math.max(VC_LIVE_EVERY_MS, (performance.now() - began) * 1.5);
      next = began + every;
    } catch (_) {
      // A browser that cannot decode a recording still being written: no
      // preview, and the words arrive at the end as before.
    }
  }
}

function vcLiveShow(rec, text) {
  if (!vcLiveEl) {
    vcLiveEl = document.createElement('div');
    vcLiveEl.className = 'vc-live';
    vcLiveEl.setAttribute('aria-live', 'off');
  }
  // In the concierge's log when it is open; else over the pane dictated
  // into, or above the bar.
  const pane = rec.dest ? panes[rec.dest.pane]?.el : null;
  const home = pane || (vcOpen ? vcLog : document.body);
  if (vcLiveEl.parentNode !== home) home.append(vcLiveEl);
  vcLiveEl.classList.toggle('vc-live-pane', !!pane);
  vcLiveEl.classList.toggle('vc-live-log', !pane && vcOpen);
  vcLiveEl.classList.toggle('vc-live-bar', !pane && !vcOpen);
  vcLiveEl.textContent = text;
  if (home === vcLog) vcLog.scrollTop = vcLog.scrollHeight;
  // A long dictation shows its end: what was just said.
  vcLiveEl.scrollTop = vcLiveEl.scrollHeight;
}

function vcLiveClear() {
  if (vcLiveEl) vcLiveEl.remove();
}

async function vcStop() {
  const rec = vcRec;
  if (!rec) return;
  vcRec = null;
  const stopped = new Promise(res => { rec.recorder.onstop = res; });
  rec.recorder.stop();
  await stopped;
  rec.stream.getTracks().forEach(t => t.stop());
  if (performance.now() - rec.started < 300) { vcLiveClear(); vcRender(); return; } // a tap, not speech
  vcBusy = true;
  vcRender();
  try {
    const pcm = await vcToPcm(new Blob(rec.chunks, { type: rec.recorder.mimeType }));
    const r = await fetch('/api/voice/transcribe', {
      method: 'POST', headers: { 'content-type': 'application/octet-stream' }, body: pcm.buffer,
    }).then(r => r.json());
    if (rec.dest) {
      if (!r.ok) showToast(`Dictation: ${r.error}`, 'error');
      else if (r.text) { vcDictate(rec.dest.pane, r.text); if (r.masked) showToast(vcMaskedNote(r.masked)); }
    } else if (!r.ok) vcSay('err', r.error);
    else if (!r.text) vcSay('dim', '(nothing heard)');
    else {
      vcHear(r.text);
      if (r.masked) vcSay('dim', vcMaskedNote(r.masked));
    }
  } catch (e) {
    if (rec.dest) showToast(`Dictation failed: ${e.message || e}`, 'error');
    else vcSay('err', `Could not transcribe: ${e.message || e}`);
  } finally {
    vcLiveClear();
    vcBusy = false;
    vcRender();
  }
}

// ── Anonymisation ────────────────────────────────────────────────────────
// What is dictated comes back from the daemon already masked: the names the
// person listed in ~/.sbxw/anonymise.toml, and what looks like an e-mail, a
// phone number, an IBAN or a key. A message can be typed or edited here too,
// so it is masked once more just before it is sent: the text area then shows
// what really left. A rules file that does not parse sends nothing.
function vcMaskedNote(n) { return `${n} thing${n > 1 ? 's' : ''} masked before sending`; }
async function vcMask(area) {
  const r = await postJsonOrError('/api/voice/anonymise', { text: area.value.trim() });
  if (!r.ok) { vcSay('err', `Not sent, the anonymisation failed: ${r.error}`); return null; }
  area.value = r.text;
  if (r.masked) vcSay('dim', vcMaskedNote(r.masked));
  return r.text;
}

// ── Dictation into a terminal ────────────────────────────────────────────
// What is said is typed into the pane's terminal, as the keyboard would:
// into Claude's prompt, or a shell. No Enter, so it can be read and fixed
// first, unless the dictation ends with "entrée" (or "envoie", "enter"),
// which is dropped and pressed as Return, its own keystroke once the text
// has landed (a Return inside the burst would be pasted as a newline).
const VC_ENTER = /[\s,.;:!?]*\b(entr[ée]e?|entrer|envoie|envoyer|enter|send)[\s.!]*$/i;
function vcDictate(idx, text) {
  const pane = panes[idx];
  if (!pane?.ws || pane.ws.readyState !== WebSocket.OPEN) { showToast('That terminal is not connected', 'error'); return; }
  let enter = false;
  if (VC_ENTER.test(text)) { enter = true; text = text.replace(VC_ENTER, ''); }
  text = text.trim();
  if (text) pane.ws.send(new TextEncoder().encode(text));
  if (enter) setTimeout(() => { if (pane.ws?.readyState === WebSocket.OPEN) pane.ws.send(new TextEncoder().encode('\r')); }, 400);
  pane.term?.focus();
}

function vcDictateKey() { return (vcStatus && vcStatus.dictate_key) || 'F9'; }

// The pane's button toggles: one click starts listening, the next stops and
// types, easier than holding a button through a long sentence. F9 stays
// push-to-talk.
document.addEventListener('click', e => {
  const b = e.target.closest('.pane-dictate-btn');
  if (!b) return;
  e.preventDefault();
  const pane = +b.dataset.pane;
  if (vcRec?.dest) {
    const same = vcRec.dest.pane === pane;
    vcStop();
    if (same) return;
  }
  if (!vcRec) vcStart({ pane });
});
window.addEventListener('keydown', e => {
  if (e.code !== vcDictateKey() || e.repeat) return;
  e.preventDefault(); e.stopPropagation();
  if (typeof focusedPane === 'number') vcStart({ pane: focusedPane });
}, true);
window.addEventListener('keyup', e => {
  if (e.code !== vcDictateKey()) return;
  e.preventDefault(); e.stopPropagation();
  if (vcRec?.dest) vcStop();
}, true);

// Whatever the recorder produced, as 16 kHz mono f32.
async function vcToPcm(blob) {
  const ctx = new AudioContext();
  const decoded = await ctx.decodeAudioData(await blob.arrayBuffer());
  ctx.close();
  const frames = Math.ceil(decoded.duration * VC_RATE);
  const off = new OfflineAudioContext(1, Math.max(frames, 1), VC_RATE);
  const src = off.createBufferSource();
  src.buffer = decoded;
  src.connect(off.destination);
  src.start();
  return (await off.startRendering()).getChannelData(0);
}

// ── The sandbox ──────────────────────────────────────────────────────────
// Asked of the daemon each time: the page's own list is the one it loaded
// with, and misses a sandbox started since (it took a reload to appear).
// Jarvis's own sandbox is not a project: it has its own row, first.
const VC_TARGET = 'sbxw-concierge-target';
const JARVIS = 'sbxw-jarvis';
async function vcTargets() {
  let list = typeof sandboxes !== 'undefined' ? sandboxes : [];
  try {
    const fresh = await fetch('/api/sandboxes').then(r => r.json());
    if (Array.isArray(fresh)) list = fresh;
  } catch (_) {}
  return vcLiveTargets(list, JARVIS);
}
// BEGIN jarvis targets: tests/js/chat-drop.test.mjs runs it.
// The sandboxes words can go to: running, reachable, and whose row does not
// list `session_input` (chat-core.js's chatTypes): a sandbox sbxw may not
// type into is not offered. Another agent's sandbox (Codex) gets
// `{ text, name }` like any other, and the daemon's refusal is shown as text.
function vcLiveTargets(list, skip) {
  const live = list.filter(s => s.status === 'running' && !s.unreachable_since && s.name !== skip && chatTypes(s)).map(s => s.name);
  return [...new Set(live)].sort();
}
// END jarvis targets

// What the person reads for a target: Jarvis is a name, not a sandbox.
function vcLabel(name) { return name === JARVIS ? 'Jarvis' : name; }

// Spoken prompts follow the voice: French for a `fr_*` voice, else English.
// With no status yet, French, the default voice's language.
function vcFr() { return /^fr_/.test(vcStatus?.speech?.voice || 'fr_'); }
function vcLang(fr, en) { return vcFr() ? fr : en; }

// Jarvis's sandbox, as the daemon reports it: absent, creating, starting
// (a stopped one whose session is being opened), running, stopped or failed. Nothing creates it but the Start button below.
let vcJarvis = { state: 'absent' };
async function vcJarvisStatus() {
  try {
    const r = await fetch('/api/jarvis/status');
    if (r.ok) vcJarvis = await r.json();
  } catch (_) {}
  vcRenderTarget();
  return vcJarvis;
}
function vcJarvisUp() { return vcJarvis.state === 'running'; }
const VC_JARVIS_STATE = {
  absent: 'not created yet', creating: 'being created…', starting: 'starting…', running: 'running',
  stopped: 'stopped', failed: 'failed to start',
};

// Picked at the top, remembered per browser: the sandbox whose agents are
// followed, and where a message said with nothing to answer goes. Nothing
// picked yet: Jarvis. "No sandbox" picked: stored as '' and kept.
const vcPick = vcEl('vc-target');
const vcBarTarget = vcEl('vc-l-target');
const vcBarName = vcEl('vc-l-name');
let vcTarget = JARVIS;
try { const kept = localStorage.getItem(VC_TARGET); if (kept !== null) vcTarget = kept || null; } catch (_) {}

async function vcFillTargets() {
  const targets = await vcTargets();
  if (vcTarget && vcTarget !== JARVIS && !targets.includes(vcTarget)) targets.unshift(vcTarget); // stopped, but still the choice
  vcPick.replaceChildren();
  const opt = (value, text) => { const o = document.createElement('option'); o.value = value; o.textContent = text; return o; };
  vcPick.append(opt(JARVIS, 'Jarvis'));
  for (const name of targets) vcPick.append(opt(name, name));
  vcPick.append(opt('', 'No sandbox'));
  vcPick.value = vcTarget || '';
  vcRenderTarget();
}
function vcRenderTarget() {
  vcBarName.textContent = vcTarget ? vcLabel(vcTarget) : 'pick a sandbox';
  vcBarTarget.classList.toggle('none', !vcTarget);
  vcBarTarget.classList.toggle('jarvis', vcTarget === JARVIS);
  vcBarTarget.classList.toggle('jarvis-down', vcTarget === JARVIS && !vcJarvisUp());
  vcBarTarget.title = vcTarget === JARVIS
    ? `Your words go to Jarvis (${VC_JARVIS_STATE[vcJarvis.state] || vcJarvis.state}): click to change`
    : 'The sandbox your words go to: click to change';
  // Follow is about a sandbox's agents: Jarvis is always heard, and with no
  // sandbox there is nothing to follow.
  vcEl('vc-follow').hidden = !vcTarget || vcTarget === JARVIS;
  vcEl('vc-type-input').placeholder = vcTarget ? `Message ${vcLabel(vcTarget)}` : 'Pick where your words go first';
}
function vcSetTarget(name) {
  vcTarget = name || null;
  try { localStorage.setItem(VC_TARGET, vcTarget || ''); } catch (_) {}
  if (![...vcPick.options].some(o => o.value === (vcTarget || ''))) vcFillTargets();
  vcPick.value = vcTarget || '';
  vcRenderTarget();
  // Picked and not running: offer to start it. Nothing starts on its own.
  if (vcTarget === JARVIS) vcJarvisStatus().then(st => { if (st.state !== 'running') vcOfferJarvis(); });
}
vcPick.addEventListener('change', () => vcSetTarget(vcPick.value));
vcFillTargets();
vcJarvisStatus();

// ── Starting Jarvis ──────────────────────────────────────────────────────
// One card in the panel: what state the sandbox is in, and a Start button
// (POST /api/jarvis/start, which creates it the first time). Then the state
// is asked again every couple of seconds until it settles.
let vcJarvisCard = null;
let vcJarvisPoll = null;
function vcOfferJarvis(why) {
  if (!vcOpen) vcSetOpen(true);
  if (vcJarvisCard?.card.isConnected) vcJarvisCard.card.remove();
  const { card, head, foot } = vcCard('vc-jarvis-start', 'Jarvis');
  vcJarvisCard = { card, head, foot };
  const body = document.createElement('p');
  body.className = 'vc-jarvis-state';
  card.insertBefore(body, foot);
  const start = vcButton('Start Jarvis', async () => {
    start.disabled = true;
    const r = await postJsonOrError('/api/jarvis/start', {});
    if (r && r.ok === false) { vcSay('err', `Jarvis did not start: ${r.error}`); start.disabled = false; return; }
    vcJarvis = { state: r?.state || 'creating', error: r?.error };
    // A stopped one may still read as stopped for a moment: shown as starting.
    if (vcJarvis.state === 'stopped') vcJarvis = { state: 'starting' };
    paint();
    clearInterval(vcJarvisPoll);
    const since = Date.now();
    vcJarvisPoll = setInterval(async () => {
      const st = await vcJarvisStatus();
      // Until it runs or fails; a sandbox that stays stopped for 3 minutes did not start.
      const settled = st.state === 'running' || st.state === 'failed' || st.state === 'absent' || Date.now() - since > 180_000;
      if (!settled && st.state === 'stopped') vcJarvis = { state: 'starting' };
      paint();
      if (settled) {
        clearInterval(vcJarvisPoll);
        if (st.state === 'running' && !vcSpeech.muted && vcCanSpeak()) vcSpeak(vcLang('Jarvis est prêt.', 'Jarvis is ready.'));
      }
    }, 2000);
  }, true);
  start.classList.add('vc-jarvis-go');
  const paint = () => {
    const st = vcJarvis.state;
    body.textContent = st === 'running' ? 'Jarvis is running. Talk or type: your words go to its Claude session.'
      : st === 'creating' ? 'Creating Jarvis\'s sandbox… The first time takes a minute or two.'
      : st === 'starting' ? 'Starting Jarvis…'
      : st === 'failed' ? `Jarvis failed to start${vcJarvis.error ? `: ${vcJarvis.error}` : '.'}`
      : st === 'stopped' ? 'Jarvis is stopped. Start it to talk to it.'
      : `Jarvis runs in its own sandbox, ${JARVIS}, which does not exist yet. Start it to create it.`;
    if (why) body.textContent = `${why} ${body.textContent}`;
    head.textContent = `Jarvis · ${VC_JARVIS_STATE[st] || st}`;
    card.classList.toggle('done', st === 'running');
    start.hidden = st === 'running' || st === 'creating' || st === 'starting';
    start.disabled = false;
    start.textContent = st === 'failed' ? 'Try again' : 'Start Jarvis';
    card.classList.toggle('vc-busy', st === 'creating' || st === 'starting');
  };
  foot.append(start);
  paint();
}

// The name in the bar opens a menu: Jarvis first, then the running
// sandboxes, the app's own (the pane menu's shell): one row each, the
// current one ticked, and a last row for none. Arrows move, Enter picks,
// Escape or a click elsewhere closes.
let vcMenu = null;
function vcCloseMenu(refocus) {
  if (!vcMenu || vcMenu.hidden) return;
  vcMenu.hidden = true;
  vcBarTarget.setAttribute('aria-expanded', 'false');
  if (refocus) vcBarTarget.focus();
}
async function vcOpenMenu() {
  if (!vcMenu) {
    vcMenu = document.createElement('div');
    vcMenu.className = 'pane-menu vc-target-menu';
    vcMenu.setAttribute('role', 'menu');
    vcMenu.setAttribute('aria-label', 'Where your words go');
    vcMenu.hidden = true;
    vcMenu.addEventListener('click', e => {
      const row = e.target.closest('button[data-name]');
      if (!row) return;
      vcSetTarget(row.dataset.name);
      vcCloseMenu(true);
    });
    vcMenu.addEventListener('keydown', e => {
      const rows = [...vcMenu.querySelectorAll('button')];
      const at = rows.indexOf(document.activeElement);
      if (e.key === 'Escape') { e.preventDefault(); e.stopPropagation(); vcCloseMenu(true); }
      else if (e.key === 'ArrowDown') { e.preventDefault(); rows[(at + 1) % rows.length]?.focus(); }
      else if (e.key === 'ArrowUp') { e.preventDefault(); rows[(at - 1 + rows.length) % rows.length]?.focus(); }
      else if (e.key === 'Tab') vcCloseMenu(false);
    });
    document.addEventListener('pointerdown', e => {
      if (!vcMenu.contains(e.target) && !vcBarTarget.contains(e.target)) vcCloseMenu(false);
    });
    document.body.appendChild(vcMenu);
  }
  const [targets] = await Promise.all([vcTargets(), vcJarvisStatus()]);
  if (vcTarget && vcTarget !== JARVIS && !targets.includes(vcTarget)) targets.unshift(vcTarget); // stopped, but still the choice
  const row = (name, label, cls, note) => {
    const b = document.createElement('button');
    b.type = 'button';
    b.dataset.name = name;
    b.setAttribute('role', 'menuitemradio');
    b.setAttribute('aria-checked', String((vcTarget || '') === name));
    const tick = document.createElement('span');
    tick.className = 'vc-tm-tick';
    tick.textContent = (vcTarget || '') === name ? '✓' : '';
    const text = document.createElement('span');
    text.className = `vc-tm-name ${cls || ''}`;
    text.textContent = label;
    b.append(tick, text);
    if (note) {
      const n = document.createElement('span');
      n.className = 'vc-tm-note';
      n.textContent = note;
      b.append(n);
    }
    return b;
  };
  vcMenu.replaceChildren();
  vcMenu.append(row(JARVIS, 'Jarvis', 'vc-tm-jarvis', vcJarvisUp() ? '' : VC_JARVIS_STATE[vcJarvis.state] || vcJarvis.state));
  if (!targets.length) {
    const none = document.createElement('div');
    none.className = 'vc-tm-empty';
    none.textContent = 'No running project sandbox';
    vcMenu.append(none);
  }
  for (const name of targets) vcMenu.append(row(name, name));
  vcMenu.append(row('', 'No sandbox', 'vc-tm-none'));
  vcMenu.hidden = false;
  vcBarTarget.setAttribute('aria-expanded', 'true');
  const r = vcBarTarget.getBoundingClientRect();
  const w = vcMenu.offsetWidth;
  vcMenu.style.top = `${r.bottom + 8}px`;
  vcMenu.style.left = `${Math.max(8, Math.min(r.left + r.width / 2 - w / 2, window.innerWidth - w - 8))}px`;
  (vcMenu.querySelector('[aria-checked="true"]') || vcMenu.querySelector('button'))?.focus();
}
vcBarTarget.addEventListener('click', () => (vcMenu && !vcMenu.hidden ? vcCloseMenu(true) : vcOpenMenu()));

// ── A message to the sandbox ─────────────────────────────────────────────
// Words said (or typed) with nothing to answer are a message for the picked
// sandbox's agent: masked, then typed into it at once, with no card to
// confirm. What left is shown when the masking changed it. Jarvis is sent
// to the same way, once it runs; until then the words wait in a card.
// Typed words (`typed`) never wait in a card: they stay in the input, and
// the reason they did not leave is said. Resolves to whether they were sent
// (or kept in a card); false keeps the typed text where it is.
async function vcDraft(text, typed = false) {
  const name = vcTarget;
  if (!name) {
    if (typed) { vcSay('err', 'Not sent: pick a sandbox at the top first.'); return false; }
    vcDraftCard(text);
    return true;
  }
  if (name === JARVIS && !vcJarvisUp() && (await vcJarvisStatus()).state !== 'running') {
    vcOfferJarvis('Not sent yet: Jarvis is not running.');
    if (typed) { vcSay('err', 'Not sent: Jarvis is not running. Start it, then press Enter again.'); return false; }
    vcDraftCard(text);
    return true;
  }
  const safe = await postJsonOrError('/api/voice/anonymise', { text: text.trim() });
  if (!safe.ok) { vcSay('err', `Not sent, the anonymisation failed: ${safe.error}`); return false; }
  const r = await postJsonOrError('/api/chat/push', { text: safe.text, name });
  if (!r.ok) {
    vcSay('err', `Not sent to ${vcLabel(name)}: ${r.error}`);
    if (typed) return false;
    // Not lost: the spoken words wait in a card, to send again or drop.
    vcDraftCard(safe.text);
    return true;
  }
  // Your words are already in the log: only what the masking changed is news.
  if (safe.masked) vcSay('dim', `Sent to ${vcLabel(name)}, ${vcMaskedNote(safe.masked).replace(' before sending', '')}: ${safe.text}`);
  if (!vcSpeech.muted) vcSpeak(vcLang('Envoyé.', 'Sent.'));
  return true;
}

// With no sandbox picked, or when sending failed, the words are kept in an
// editable card: more words add to it; "oui" or Send types it into the
// agent, "non" or Discard drops it.
function vcDraftCard(text) {
  const target = vcTarget;
  const { card, head, foot } = vcCard('vc-draft', target ? `To ${vcLabel(target)}` : 'Pick a sandbox at the top first');
  const area = document.createElement('textarea');
  area.className = 'vc-brief-text';
  area.value = text;
  area.setAttribute('aria-label', 'Message');
  const fit = () => { area.rows = Math.min(12, Math.max(2, area.value.split('\n').length + 1)); };
  fit();
  card.insertBefore(area, foot);
  const done = note => { vcDisarm(); card.classList.add('done'); area.readOnly = true; foot.replaceChildren(); if (note) vcSay('dim', note); };
  const send = vcButton('Send', async () => {
    const name = vcTarget || target;
    const body = area.value.trim();
    if (!name) { vcSay('err', 'Pick a sandbox at the top first.'); return; }
    if (!body) return;
    send.disabled = true;
    const safe = await vcMask(area);
    if (safe === null) { send.disabled = false; return; }
    const r = await postJsonOrError('/api/chat/push', { text: safe, name });
    if (!r.ok) { send.disabled = false; vcSay('err', `Not sent to ${vcLabel(name)}: ${r.error}`); return; }
    head.textContent = `Sent to ${vcLabel(name)}`;
    done();
  }, true);
  const drop = vcButton('Discard', () => { card.remove(); vcDisarm(); });
  const hint = document.createElement('span');
  hint.className = 'vc-armed-hint';
  hint.textContent = 'Keep talking to add to it; say “oui” to send.';
  foot.append(send, drop, hint);
  vcArm({
    kind: 'draft', card,
    add: more => { area.value = `${area.value.trimEnd()} ${more}`.trim(); fit(); vcLog.scrollTop = vcLog.scrollHeight; },
    yes: () => send.click(), no: () => drop.click(),
  });
  if (!vcSpeech.muted) vcSpeak(target ? vcLang("C'est noté. J'envoie ?", 'Got it. Shall I send it?') : vcLang('Choisis un sandbox en haut.', 'Pick a sandbox at the top.'));
}

// Start over: the log emptied, nothing armed, the voice quiet.
function vcReset() {
  vcDisarm();
  vcSpeech.stop();
  vcLog.replaceChildren();
}

// Typing does what speaking does, for when speaking is not an option: it
// needs no voice at all, so it is how Jarvis is used in a build without it.
// The text leaves the input only once it was taken; otherwise it stays, and
// the panel says why.
vcEl('vc-type').addEventListener('submit', async e => {
  e.preventDefault();
  const input = vcEl('vc-type-input');
  const text = input.value.trim();
  if (!text || input.readOnly) return;
  input.readOnly = true; // one message at a time
  let taken = false;
  try { taken = await vcHear(text, true); } catch (err) { vcSay('err', `Not sent: ${err?.message || err}`); }
  input.readOnly = false;
  if (taken && input.value.trim() === text) input.value = '';
});
vcEl('vc-new').addEventListener('click', vcReset);

// ── The voice ────────────────────────────────────────────────────────────
// A message is cut into sentences, grouped into batches, and each batch is
// one request to /api/voice/speak. The answer is raw sound that arrives as it
// is made (16-bit mono PCM): each piece is scheduled right behind the last
// one, so the voice starts before the batch is finished and batches follow
// each other without a gap. Muting (the speaker, remembered per browser) keeps the
// text and skips the sound; talking again stops the voice at once.
const VC_MUTE = 'sbxw-concierge-mute';
const vcSpeech = (() => {
  let buf = '';
  let gen = 0;            // bumped by stop(): late audio of an old reply is dropped
  let ctx = null;
  let nextAt = 0;         // when, on ctx's clock, the next piece of sound starts
  const live = new Set(); // sources scheduled or playing, for stop()
  const VC_LEAD = 0.4;    // seconds of sound kept ready before the voice starts
  let lead = VC_LEAD;
  let gaps = 0;           // times the voice caught up, for the console
  let muted = false;
  try { muted = localStorage.getItem(VC_MUTE) === '1'; } catch (_) {}
  // Set by read(): this reading was asked for with a click, so it is heard
  // even with the voice muted. Cleared once it ends or is stopped.
  let forced = false;

  // A sentence ends at . ! ? … or a line break, followed by space or the end
  // (so "3.5" and "e.g." mid-word do not cut).
  const END = /[.!?…\n]+["»)\]]?(\s|$)/;
  const VC_BATCH = 5;         // sentences per request, at most
  const VC_BATCH_CHARS = 900; // the daemon refuses more than 1000
  const VC_AHEAD = 30;        // seconds of sound made ahead of the voice, at most
  let pending = [];       // sentences of the batch being gathered
  let pendingChars = 0;
  let timer = 0;
  let queue = [];         // batches not yet sent
  let fetching = false;   // one batch is made at a time, in order
  let abort = null;       // cancels the request in flight on stop()
  let wait = 0;
  // Told to the bar: something is being made or played.
  let was = false;
  function tell() {
    const on = fetching || queue.length > 0 || pending.length > 0 || live.size > 0;
    if (!on) forced = false;
    if (on !== was) { was = on; vcSpeaking(on); }
  }
  function say(text) {
    text = text.trim();
    if (!text || (muted && !forced) || !vcReady() || !vcStatus.speech?.supported) return;
    // Sentences are grouped: a batch leaves 100 ms after its last sentence,
    // or at once when it holds VC_BATCH of them or nears the request limit.
    if (pending.length && pendingChars + text.length + 1 > VC_BATCH_CHARS) batch();
    pending.push(text);
    pendingChars += text.length + 1;
    clearTimeout(timer);
    if (pending.length >= VC_BATCH) batch();
    else timer = setTimeout(batch, 100);
    tell();
  }
  function batch() {
    clearTimeout(timer);
    if (!pending.length) return;
    queue.push(pending.join(' '));
    pending = [];
    pendingChars = 0;
    pump();
  }
  function drop() { clearTimeout(timer); clearTimeout(wait); pending = []; pendingChars = 0; queue = []; }
  // Schedule one piece of PCM right behind what is already scheduled.
  function play(samples, rate) {
    if (!ctx || ctx.sampleRate !== rate) {
      // The context runs at the voice's own rate: pieces join without resampling.
      try { ctx = new AudioContext({ sampleRate: rate }); } catch (_) { ctx = ctx || new AudioContext(); }
      nextAt = 0;
    }
    const audio = ctx.createBuffer(1, samples.length, rate);
    const out = audio.getChannelData(0);
    for (let i = 0; i < samples.length; i++) out[i] = samples[i] / 32768;
    const src = ctx.createBufferSource();
    src.buffer = audio;
    src.connect(ctx.destination);
    src.onended = () => { live.delete(src); tell(); };
    live.add(src);
    // The voice caught up with what is made (or is starting): it waits for a
    // little sound to be ready, longer each time, so that a slow moment is
    // one pause and not a stutter.
    if (nextAt < ctx.currentTime + 0.02) {
      if (nextAt) { gaps++; lead = Math.min(lead * 2, 3); }
      nextAt = ctx.currentTime + lead;
    }
    src.start(nextAt);
    nextAt += audio.duration;
  }
  async function pump() {
    if (fetching || !queue.length) return;
    // Enough is ready: wait for the voice to catch up before making more.
    const lead = ctx ? nextAt - ctx.currentTime : 0;
    if (lead > VC_AHEAD) { clearTimeout(wait); wait = setTimeout(pump, (lead - VC_AHEAD + 1) * 1000); return; }
    const my = gen;
    const text = queue.shift();
    const sent = performance.now();
    fetching = true;
    abort = new AbortController();
    try {
      const r = await fetch('/api/voice/speak', {
        method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify({ text }), signal: abort.signal,
      });
      if (!r.ok) throw new Error((await r.json().catch(() => ({}))).error || r.status);
      const rate = Number(r.headers.get('x-sample-rate')) || 24000;
      const reader = r.body.getReader();
      let odd = null;       // the first half of a sample cut between two pieces
      let seconds = 0;
      let firstAfter = 0;
      for (;;) {
        const { done, value } = await reader.read();
        if (my !== gen) { reader.cancel().catch(() => {}); return; }
        if (done) break;
        let bytes = value;
        if (odd !== null) { bytes = new Uint8Array(value.length + 1); bytes[0] = odd; bytes.set(value, 1); odd = null; }
        if (bytes.length % 2) { odd = bytes[bytes.length - 1]; bytes = bytes.subarray(0, bytes.length - 1); }
        if (!bytes.length) continue;
        const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.length);
        const samples = new Int16Array(bytes.length / 2);
        for (let i = 0; i < samples.length; i++) samples[i] = view.getInt16(i * 2, true);
        if (!firstAfter) firstAfter = (performance.now() - sent) / 1000;
        seconds += samples.length / rate;
        play(samples, rate);
      }
      console.debug(`voice: ${seconds.toFixed(1)} s of audio for ${text.length} characters, first sound after ${firstAfter.toFixed(1)} s, all of it after ${((performance.now() - sent) / 1000).toFixed(1)} s, ${gaps} pause(s) so far`);
    } catch (e) {
      // One failure ends the reading: the rest would fail the same way.
      if (my === gen) { drop(); vcSay('err', `Could not speak: ${e.message || e}`); }
    } finally {
      if (my === gen) { fetching = false; pump(); tell(); }
    }
  }
  return {
    feed(piece) {
      buf += piece;
      let m;
      while ((m = END.exec(buf))) {
        const cut = m.index + m[0].length;
        say(buf.slice(0, cut));
        buf = buf.slice(cut);
      }
      // A long sentence is not waited for: past ~70 characters it is cut at
      // its last comma, semicolon or colon, so the voice starts sooner.
      if (buf.length > 70) {
        const at = Math.max(buf.lastIndexOf(', '), buf.lastIndexOf('; '), buf.lastIndexOf(': '));
        if (at > 30) { say(buf.slice(0, at + 1)); buf = buf.slice(at + 2); }
      }
      // Text with no punctuation at all (a pasted log) is cut at a space
      // before it outgrows what one request may carry.
      while (buf.length > 400) {
        const at = buf.lastIndexOf(' ', 400);
        const cut = at > 100 ? at : 400;
        say(buf.slice(0, cut)); buf = buf.slice(cut);
      }
    },
    flush() { say(buf); buf = ''; },
    // Read `text` in place of whatever was being read, muted or not.
    read(text) { this.stop(); forced = true; this.feed(text); this.flush(); tell(); },
    stop() {
      gen++;
      forced = false;
      buf = '';
      drop();
      fetching = false;
      if (abort) { abort.abort(); abort = null; }
      for (const src of live) { src.onended = null; try { src.stop(); } catch (_) {} }
      live.clear();
      tell();
      nextAt = 0;
      lead = VC_LEAD;
      gaps = 0;
    },
    get muted() { return muted; },
    toggle() {
      muted = !muted;
      try { localStorage.setItem(VC_MUTE, muted ? '1' : '0'); } catch (_) {}
      if (muted) this.stop();
      return muted;
    },
  };
})();

// The voice switch: the speaker in the bar and the one in the panel are two
// controls for one state (`vcSpeech.muted`, remembered per browser), drawn
// by one function. Off: nothing is read until it is switched back on, and
// what was missed meanwhile is not replayed. On: the next message is read.
const vcMuteBtn = vcEl('vc-mute');
const VC_SVG = inner => `<svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M11 5 6 9H3v6h3l5 4z"/>${inner}</svg>`;
const VC_ICON_ON = VC_SVG('<path d="M15.5 8.5a5 5 0 0 1 0 7M18.5 5.5a9 9 0 0 1 0 13"/>');
const VC_ICON_OFF = VC_SVG('<path d="m16 9 6 6M22 9l-6 6"/>');
function vcRenderVoice() {
  const off = vcSpeech.muted;
  const reading = !off && vcLauncher.classList.contains('speaking');
  const label = off ? 'Voice off: click to hear replies'
    : reading ? 'Reading aloud: click to stop and mute'
    : 'Voice on: click to mute';
  for (const b of [vcStopBtn, vcMuteBtn]) {
    const icon = off ? 'off' : 'on';
    if (b.dataset.icon !== icon) { b.innerHTML = off ? VC_ICON_OFF : VC_ICON_ON; b.dataset.icon = icon; }
    b.classList.toggle('vc-voice-off', off);
    b.classList.toggle('vc-voice-reading', reading);
    b.title = label;
    b.setAttribute('aria-label', label);
    b.setAttribute('aria-pressed', String(!off));
  }
}
function vcToggleVoice() {
  // Muting stops the reading (toggle calls stop); unmuting loads the voice,
  // as opening the panel does, so the next message starts sooner.
  if (!vcSpeech.toggle()) vcWarm(true);
  vcRenderVoice();
}
vcMuteBtn.addEventListener('click', vcToggleVoice);
vcStopBtn.addEventListener('click', vcToggleVoice);
vcRenderVoice();

// ── Wiring ───────────────────────────────────────────────────────────────
function vcSetOpen(open) {
  vcOpen = open;
  vcPanel.hidden = !open;
  vcOpenBtn.setAttribute('aria-expanded', String(open));
  vcLauncher.classList.toggle('open', open);
  if (open) { vcLauncher.classList.remove('news'); vcLog.scrollTop = vcLog.scrollHeight; }
  vcOpenBtn.title = open ? 'Close the Jarvis panel' : 'Open the Jarvis panel';
  vcOpenBtn.setAttribute('aria-label', vcOpenBtn.title);
  vcEl('vc-l-open-label').textContent = open ? 'Close' : 'Open';
  if (open) { vcRefresh(); vcWarm(!vcSpeech.muted); vcFillTargets(); }
}

// Load the models before they are needed: opening the panel or pressing a
// key usually comes seconds before the first word, and that is long enough.
// `speech` loads the voice too: not for a dictation, which reads nothing.
const vcWarmed = { false: 0, true: 0 };
function vcWarm(speech) {
  speech = !!speech && !!vcStatus?.speech?.supported;
  if (!vcReady() || Date.now() - vcWarmed[speech] < 60_000) return;
  vcWarmed[speech] = Date.now();
  fetch('/api/voice/warm', { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify({ speech }) }).catch(() => {});
}

vcOpenBtn.addEventListener('click', () => vcSetOpen(!vcOpen));
// The microphone in the bar: a click starts listening, the next one sends.
// Not set up yet: the panel says what is missing.
vcMic.addEventListener('click', () => {
  if (!(vcReady() && window.isSecureContext)) return vcSetOpen(true);
  if (vcRec && !vcRec.dest) vcStop();
  else if (!vcRec && !vcBusy) vcStart();
});
// Something is read aloud: rings on the bar, the speaker lit.
function vcSpeaking(on) {
  vcLauncher.classList.toggle('speaking', on);
  vcRenderVoice();
  document.dispatchEvent(new CustomEvent('sbxw-speaking', { detail: on }));
}
vcEl('vc-close').addEventListener('click', () => vcSetOpen(false));

vcTalk.addEventListener('pointerdown', e => { e.preventDefault(); vcTalk.setPointerCapture(e.pointerId); vcStart(); });
vcTalk.addEventListener('pointerup', () => { if (vcRec && !vcRec.dest) vcStop(); });
vcTalk.addEventListener('pointercancel', () => { if (vcRec && !vcRec.dest) vcStop(); });

// The key works from anywhere on the page, terminals included: captured
// before xterm sees it. The panel stays as it is: the bar shows the listening.
window.addEventListener('keydown', e => {
  if (e.code !== vcKey() || e.repeat) return;
  e.preventDefault(); e.stopPropagation();
  vcWarm(!vcSpeech.muted);
  vcStart();
}, true);
window.addEventListener('keyup', e => {
  if (e.code !== vcKey()) return;
  e.preventDefault(); e.stopPropagation();
  if (vcRec && !vcRec.dest) vcStop();
}, true);
window.addEventListener('keydown', e => {
  if (e.key === 'Escape' && vcOpen && !vcRec) vcSetOpen(false);
});

// ── Following the sandbox's agent: the grill by voice ───────────────────
// The picked sandbox's agents are followed on the session stream (the chat
// dock's own reader, chat-core.js). When one ends its turn with a message (
// a /grill-me round, a question in prose), it shows here and is read aloud
// as written (markdown and code blocks left out), and the next thing said
// answers it: the words are shown, editable, and confirmed before they are
// typed into that session. A multiple-choice question (AskUserQuestion) is
// read with its options; what is said picks one, confirmed the same way.
// Nothing reaches an agent without a yes, spoken or clicked.
const VC_FOLLOW = 'sbxw-concierge-follow';
const vcAgents = new Map(); // `${sandbox}::${thread}` → chat-core state
let vcPending = null;        // what the next words are for (see vcHear)
// Follow is off by default: on, every turn the agent ends is read aloud,
// which is too much for ordinary work. A /grill-me is followed regardless.
let vcFollow = false;
try { vcFollow = localStorage.getItem(VC_FOLLOW) === '1'; } catch (_) {}

// A grill is what the voice is for: a prompt starting /grill-me (or
// /grilling), or a reply in its round format, engages the concierge even
// with Follow off, and opens the panel, since what arrives must be seen.
const VC_GRILL_PROMPT = /^\s*\/(grill-me|grilling)\b/i;
const VC_GRILL_REPLY = /❓\s*\*\*Q\d+/;
function vcEngages(info, reply) {
  // Jarvis is talked to, not watched: its every answer is shown and read.
  return info.sandbox === JARVIS || vcFollow || VC_GRILL_PROMPT.test(info.last_input || '') || VC_GRILL_REPLY.test(reply || '');
}

function vcModeOf(thread) { return thread ? `thread:${thread}` : 'claude'; }
function vcWho(sandbox, thread) { return thread ? `${vcLabel(sandbox)} · ${thread}` : vcLabel(sandbox); }

// Arm the next words for `p`, and say so on the card.
function vcArm(p) {
  if (vcPending?.card && vcPending.card !== p.card) vcPending.card.classList.remove('armed');
  vcPending = p;
  if (p?.card) p.card.classList.add('armed');
}
function vcDisarm() {
  if (vcPending?.card) vcPending.card.classList.remove('armed');
  vcPending = null;
}

function vcCard(cls, title) {
  const card = document.createElement('div');
  card.className = `vc-agent ${cls}`;
  const head = document.createElement('div');
  head.className = 'vc-agent-head';
  head.textContent = title;
  const foot = document.createElement('div');
  foot.className = 'vc-agent-foot';
  card.append(head, foot);
  vcLog.append(card);
  vcLog.scrollTop = vcLog.scrollHeight;
  vcNews();
  return { card, head, foot };
}
function vcButton(label, onClick, primary) {
  const b = document.createElement('button');
  b.type = 'button'; b.className = primary ? 'vc-btn vc-primary' : 'vc-btn'; b.textContent = label;
  b.addEventListener('click', onClick);
  return b;
}

// Speak `text` at once, in place of whatever was being read.
function vcSpeak(text) { vcSpeech.stop(); vcSpeech.feed(text); vcSpeech.flush(); }

// The speaker of the header, small, on a message: reads it again, muted or
// not (a click is a request to hear it). Shown only while the voice can
// speak (`body.voice-speaks`, see vcRender).
function vcReadButton(text) {
  const b = document.createElement('button');
  b.type = 'button';
  b.className = 'vc-read';
  b.title = 'Read aloud';
  b.setAttribute('aria-label', 'Read aloud');
  b.innerHTML = VC_ICON_ON;
  b.addEventListener('click', () => { vcWarm(true); vcSpeech.read(vcPlain(text)); });
  return b;
}

// An agent's message: shown, read aloud, the next words answer it.
// Jarvis's own session is a conversation: its answer is plain text in the
// log, and nothing is armed, since with Jarvis picked the next words go to
// Jarvis anyway. Another agent's message (or a thread's) is a card that the
// next words answer, typed into that session.
async function vcAgentMessage(sandbox, thread, text) {
  const grill = chatParseRound(text);
  if (grill.questions.length) return vcGrill(sandbox, thread, text, grill);
  if (sandbox === JARVIS && !thread) {
    const row = document.createElement('div');
    row.className = 'vc-msg vc-jarvis';
    const body = document.createElement('div');
    body.className = 'vc-md';
    chatMarkdownInto(body, text, sandbox);
    row.append(body, vcReadButton(text));
    vcLog.append(row);
    vcLog.scrollTop = vcLog.scrollHeight;
    vcNews();
    if (!vcSpeech.muted) vcReadAgent(text);
    return;
  }
  const { card, head, foot } = vcCard('vc-msg-agent', `${vcWho(sandbox, thread)} says`);
  head.append(vcReadButton(text));
  const body = document.createElement('div');
  body.className = 'vc-agent-body vc-md';
  chatMarkdownInto(body, text, sandbox);
  card.insertBefore(body, foot);
  const hint = document.createElement('span');
  hint.className = 'vc-armed-hint';
  hint.textContent = 'Your next words answer it.';
  foot.append(
    vcButton('Answer it', () => vcArm({ kind: 'reply', sandbox, thread, text, card })),
    vcButton('Not an answer', () => vcDisarm()),
    hint,
  );
  vcArm({ kind: 'reply', sandbox, thread, text, card });
  vcLog.scrollTop = vcLog.scrollHeight;
  if (!vcSpeech.muted) vcReadAgent(text);
}

// ── A grill round, one question at a time ───────────────────────────────
// /grill-me writes its round as `❓ **Q1 - Title** : body` then `➡️ the
// recommendation`, questions separated by `---`. The round is cut there by
// `chatParseRound` (chat-core.js, shared with the relay dialog), so no
// question is lost or invented, and asked one question at a time: shown,
// read aloud, answered; then the next. Once every one is answered (or
// skipped), the answers are listed as one message ("Q1 : …", as they were
// said), shown, confirmed, and typed into the session at once. This is the
// path for a round that arrives in an agent's session; a round asked with
// `ask_user_questions` goes to the relay dialog instead (relay.js).
// Markdown without its structure. The symbols left (`_`, `/`, `>=`…) are
// turned into words by the daemon, which holds the dictionary.
function vcPlain(md) {
  return md
    .replace(/```[\s\S]*?```/g, ' ')
    .replace(/`([^`]*)`/g, '$1')
    .replace(/\[([^\]]*)\]\([^)]*\)/g, '$1')
    .replace(/^\s*\|?[-:| ]+\|\s*$/gm, ' ')   // a table's rule line
    .replace(/^\s*(#+|>|[-•])\s+/gm, '')
    .replace(/^\s*\||\|\s*$/gm, '')          // a table row's outer bars
    .replace(/\*+(?=\S)|(?<=\S)\*+/g, '')    // emphasis; `3 * 4` keeps its star
    .replace(/\s+/g, ' ')
    .trim();
}

const VC_REPEAT = /^\s*(r[ée]p[èe]te|encore|repeat|again)\b/i;
const VC_SKIP = /^\s*(passe|suivante|skip|next|je ne sais pas)\b/i;
const VC_BACK = /^\s*(pr[ée]c[ée]dente|reviens|back|previous)\b/i;

function vcGrill(sandbox, thread, text, grill) {
  const n = grill.questions.length;
  const { card, head, foot } = vcCard('vc-msg-agent vc-grill', `${vcWho(sandbox, thread)} · ${n} question${n > 1 ? 's' : ''}`);
  if (grill.intro) {
    const ctx = document.createElement('details');
    ctx.className = 'vc-grill-intro';
    const sum = document.createElement('summary');
    sum.textContent = 'Context';
    const b = document.createElement('div');
    b.className = 'vc-agent-body vc-md';
    chatMarkdownInto(b, grill.intro, sandbox);
    ctx.append(sum, b);
    card.insertBefore(ctx, foot);
  }
  const now = document.createElement('div');
  now.className = 'vc-grill-now vc-md';
  const answers = document.createElement('ol');
  answers.className = 'vc-grill-answers';
  card.insertBefore(now, foot);
  card.insertBefore(answers, foot);
  const st = { sandbox, thread, text, grill, i: 0, card, head };

  const show = () => {
    const q = grill.questions[st.i];
    head.textContent = `${vcWho(sandbox, thread)} · ${q.id} (${st.i + 1}/${n})${q.title ? ': ' + q.title : ''}`;
    now.innerHTML = chatMarkdown(q.body || q.ask) + (q.rec ? `<p class="vc-grill-rec">Recommended: ${chatInline(q.rec)}</p>` : '');
    answers.replaceChildren(...grill.questions.slice(0, st.i).map(x => {
      const li = document.createElement('li');
      li.textContent = `${x.id}${x.title ? ' (' + x.title + ')' : ''} : ${x.answer ?? '(skipped)'}`;
      return li;
    }));
    vcArm({ kind: 'grill', st, card });
    vcLog.scrollTop = vcLog.scrollHeight;
    if (!vcSpeech.muted) {
      const said = `${q.id}${q.title ? ', ' + vcPlain(q.title) : ''}. ${vcPlain(q.body)}${q.rec ? ' Recommandation : ' + vcPlain(q.rec) : ''}`;
      vcSpeak(said);
    }
  };
  st.show = show;
  st.next = () => { st.i += 1; st.i < n ? show() : vcGrillDone(st); };
  foot.append(
    vcButton('Repeat', () => show()),
    vcButton('Skip', () => { grill.questions[st.i].answer = null; st.next(); }),
    vcButton('Not an answer', () => vcDisarm()),
  );
  show();
}

// One answer heard for the current question (or a command about it).
function vcGrillHear(st, said) {
  if (st.i >= st.grill.questions.length) return false;
  if (VC_REPEAT.test(said)) { st.show(); return true; }
  if (VC_BACK.test(said)) { st.i = Math.max(0, st.i - 1); st.show(); return true; }
  const q = st.grill.questions[st.i];
  q.answer = VC_SKIP.test(said) ? null : said;
  st.next();
  return true;
}

// Every question answered: one message, confirmed, sent at once.
async function vcGrillDone(st) {
  const { card, grill, sandbox, thread } = st;
  card.querySelector('.vc-grill-now').replaceChildren();
  st.head.textContent = `${vcWho(sandbox, thread)} · ${grill.questions.length} answered`;
  vcDisarm();
  const answered = grill.questions.filter(q => q.answer);
  if (!answered.length) { vcSay('dim', 'No question answered: nothing to send.'); return; }
  const answer = answered.map(q => `${q.id} : ${q.answer}`).join('\n');
  const area = document.createElement('textarea');
  area.className = 'vc-brief-text';
  area.value = answer;
  area.rows = Math.min(12, answer.split('\n').length + 1);
  area.setAttribute('aria-label', 'Answer');
  card.append(area);
  vcConfirm(card, `Send these answers to ${vcWho(sandbox, thread)}?`, async () => {
    const safe = await vcMask(area);
    if (safe === null) return;
    const r = await postJsonOrError('/api/chat/push', { text: safe, name: sandbox, thread: thread || undefined });
    if (!r.ok) { vcSay('err', `Not sent: ${r.error}`); return; }
    area.readOnly = true;
    card.classList.add('done');
    st.head.textContent = `${vcWho(sandbox, thread)} · answers sent`;
  });
  if (!vcSpeech.muted) vcSpeak("J'ai toutes tes réponses. Relis-les. J'envoie ?");
}

// Read an agent's message as it was written: no summary, so nothing is
// added or lost; code blocks and markdown signs are left out.
function vcReadAgent(text) { vcSpeak(vcPlain(text)); }

// A multiple-choice question: chat-core's buttons, read aloud, answerable by voice.
function vcAgentQuestion(sandbox, thread, c) {
  const { card, foot } = vcCard('vc-ask-agent', `${vcWho(sandbox, thread)} asks`);
  const box = chatQuestion(c, {
    sandbox, mode: vcModeOf(thread), openLabel: 'Answer in its terminal',
    onOpen: () => {}, onChange: () => { vcDisarm(); card.classList.add('done'); },
  });
  card.insertBefore(box, foot);
  const steps = c.steps || [];
  if (steps.length !== 1) {
    foot.textContent = 'Several questions: answer with the buttons.';
    if (!vcSpeech.muted) vcSpeak(`${vcWho(sandbox, thread)} pose ${steps.length} questions ; réponds avec les boutons.`);
    return;
  }
  const step = steps[0];
  const hint = document.createElement('span');
  hint.className = 'vc-armed-hint';
  hint.textContent = 'Say your choice.';
  foot.append(hint);
  vcArm({ kind: 'choose', sandbox, thread, step, card });
  if (!vcSpeech.muted) vcSpeak(`${step.text} ${step.options.map((o, i) => `Option ${i + 1} : ${o}.`).join(' ')}`);
}

// Ask for a yes before `send` runs; a spoken "oui" or the button does it.
function vcConfirm(card, label, send) {
  const bar = document.createElement('div');
  bar.className = 'vc-confirm';
  const q = document.createElement('span');
  q.textContent = label;
  const finish = () => { bar.remove(); vcDisarm(); };
  const yes = vcButton('Send', async () => { finish(); await send(); }, true);
  const no = vcButton('Cancel', () => { finish(); vcSay('dim', 'Not sent.'); });
  bar.append(q, yes, no);
  card.append(bar);
  vcLog.scrollTop = vcLog.scrollHeight;
  vcArm({ kind: 'confirm', card, yes: () => yes.click(), no: () => no.click() });
}

const VC_YES = /^\s*(oui|ouais|ok|okay|d'accord|vas-y|envoie|confirme|yes|send|go)\b/i;
const VC_NO = /^\s*(non|annule|stop|laisse|no|cancel)\b/i;

// Everything heard or typed comes here first: an armed card takes it,
// otherwise it starts a message to the picked sandbox. `typed`: from the
// panel's input. Resolves to whether the words were taken; false means they
// were not sent, the reason is in the panel, and typed text stays in the input.
async function vcHear(text, typed = false) {
  const p = vcPending;
  if (p?.kind === 'confirm' || p?.kind === 'draft') {
    if (VC_YES.test(text)) { p.yes(); return true; }
    if (VC_NO.test(text)) { p.no(); return true; }
  }
  // A Jarvis proposal (jarvis.js): a yes or a no answers it; anything else
  // is a message of its own, and the proposal waits in its dialog.
  if (p?.kind === 'jarvis') {
    if (VC_YES.test(text)) { p.yes(); return true; }
    if (VC_NO.test(text)) { p.no(); return true; }
    vcDisarm();
    return vcHear(text, typed);
  }
  if (p?.kind === 'grill' && vcGrillHear(p.st, text)) return true;
  if (p?.kind !== 'grill') vcSay('me', text);
  if (p?.kind === 'draft') { p.add(text); return true; }
  if (p?.kind === 'reply') return vcAnswerAgent(p, text);
  if (p?.kind === 'choose') return vcChoose(p, text);
  return vcDraft(text, typed);
}

// The words said are the answer: masked, sent at once, and shown as they left.
async function vcAnswerAgent(p, dictated) {
  const { card } = p;
  vcDisarm();
  const area = document.createElement('textarea');
  area.className = 'vc-brief-text';
  area.value = dictated;
  area.rows = Math.min(10, dictated.split('\n').length + 1);
  area.readOnly = true;
  area.setAttribute('aria-label', 'Answer');
  card.append(area);
  const safe = await vcMask(area);
  const r = safe === null ? null : await postJsonOrError('/api/chat/push', { text: safe, name: p.sandbox, thread: p.thread || undefined });
  if (!r?.ok) {
    // The question stays open: say (or type) the answer again.
    if (r) vcSay('err', `Not sent: ${r.error}`);
    area.remove();
    vcArm(p);
    return false;
  }
  // The card, dimmed, with the answer in it, says it left.
  card.classList.add('done');
  if (!vcSpeech.muted) vcSpeak(vcLang('Envoyé.', 'Sent.'));
  return true;
}

// Which option the words name, 1-based, or 0: a number ("la deux", "option
// 3", "2"), a rank ("la première", "the last one"), or the one option whose
// label shares the most of its words with what was said. No model: a wrong guess
// is still shown and confirmed before anything is sent.
const VC_NUMBERS = [
  ['1', 'un', 'une', 'one', 'premier', 'premiere', 'first'], ['2', 'deux', 'two', 'deuxieme', 'second', 'seconde'],
  ['3', 'trois', 'three', 'troisieme', 'third'], ['4', 'quatre', 'four', 'quatrieme', 'fourth'],
  ['5', 'cinq', 'five', 'cinquieme', 'fifth'], ['6', 'six', 'sixieme', 'sixth'],
];
function vcWords(text) {
  return text.toLowerCase().normalize('NFD').replace(/[\u0300-\u036f]/g, '').split(/[^a-z0-9]+/).filter(Boolean);
}
function vcPickOption(said, options) {
  const words = vcWords(said);
  if (!words.length) return 0;
  if (words.includes('derniere') || words.includes('dernier') || words.includes('last')) return options.length;
  // A label wins over a number when it is all there ("deux colonnes").
  const scores = options.map(o => {
    const label = vcWords(o).filter(w => w.length > 2); // not "a", "de", "to"
    return label.length ? label.filter(w => words.includes(w)).length / label.length : 0;
  });
  const best = Math.max(...scores);
  if (best === 1 && scores.filter(x => x === 1).length === 1) return scores.indexOf(1) + 1;
  const n = VC_NUMBERS.findIndex(names => words.some(w => names.includes(w))) + 1;
  if (n >= 1 && n <= options.length) return n;
  if (best > 0 && scores.filter(x => x === best).length === 1) return scores.indexOf(best) + 1;
  return 0;
}

function vcChoose(p, dictated) {
  const { step } = p;
  const n = vcPickOption(dictated, step.options);
  if (!n) {
    vcSay('err', `“${dictated}” matches no option: give its number, or click it.`);
    if (!vcSpeech.muted) vcSpeak("Je n'ai pas reconnu l'option. Dis son numéro, ou clique dessus.");
    return false;
  }
  const label = step.options[n - 1];
  const btn = p.card.querySelectorAll('.cd-opts button')[n - 1];
  p.card.querySelectorAll('.cd-opts button').forEach(b => b.classList.toggle('picked', b === btn));
  vcConfirm(p.card, `Answer “${label}”?`, async () => { btn?.click(); });
  if (!vcSpeech.muted) vcSpeak(`J'envoie : ${label} ?`);
  return true;
}

// ── The relay dialog's voice (`ask_user_questions`) ─────────────────────
// A round asked with that tool is answered on one form in the relay dialog
// (relay.js), which loads before this file and calls these at click time.
// Nothing is read in full on its own: a short cue says a round arrived, and
// the dialog's "Read aloud" button reads it (again to stop).

/** Whether the voice is installed and can speak at all (muted or not). */
function vcCanSpeak() { return vcReady() && !!vcStatus?.speech?.supported; }
/** Whether something is being read right now. */
function vcIsSpeaking() { return vcLauncher.classList.contains('speaking'); }
function vcStopReading() { vcSpeech.stop(); }

/**
 * Read a round asked through the relay: the intro, then each question with
 * its recommendation. A click on the button is a request to hear it, so it is
 * read even with the voice muted; the mute itself is left as it was.
 */
function vcReadRound(sandbox, thread, round) {
  const parts = [];
  if (round.intro) parts.push(vcPlain(round.intro));
  for (const q of round.questions) {
    parts.push(`${q.id}${q.title ? ', ' + vcPlain(q.title) : ''}. ${vcPlain(q.body || q.ask)}${q.rec ? ' Recommandation : ' + vcPlain(q.rec) : ''}`);
  }
  vcWarm(true);
  vcSpeech.read(parts.join(' '));
}

/** The spoken cue when a round arrives, only with the voice on. */
function vcAskCue(sandbox, thread, n) {
  if (vcSpeech.muted || !vcCanSpeak()) return;
  vcWarm(true);
  // Queued behind whatever is being read rather than cutting it off.
  vcSpeech.feed(`${vcWho(sandbox, thread)} te pose ${n > 1 ? n + ' questions' : 'une question'} ; réponds dans la fenêtre des demandes.`);
  vcSpeech.flush();
}

sbxwStream.addEventListener('session', ev => {
  let info;
  try { info = JSON.parse(ev.data); } catch (_) { return; }
  // Every session sbxw drives in that sandbox: its main agent, and the
  // threads and sessions it named (SBXW_THREAD, which read as `remote`
  // since they are not the main agent). A client of its own (Claude
  // Desktop, an ssh shell) has no thread and stays out.
  if (!vcTarget || info.sandbox !== vcTarget) return;
  if (info.origin === 'remote' && !info.thread) return;
  const key = `${info.sandbox}::${info.thread || ''}`;
  if (!vcAgents.has(key)) vcAgents.set(key, chatNew());
  const c = vcAgents.get(key);
  const seen = chatIngest(c, info);
  if (!seen || !vcEngages(info, seen.reply)) return;
  vcWarm(!vcSpeech.muted);
  if (seen.reply) vcAgentMessage(info.sandbox, info.thread || null, seen.reply);
  else if (seen.asked && c.steps?.length && c.answerable) vcAgentQuestion(info.sandbox, info.thread || null, c);
});

const vcFollowBtn = vcEl('vc-follow');
function vcRenderFollow() {
  vcFollowBtn.classList.toggle('on', vcFollow);
  vcFollowBtn.title = vcFollow
    ? "Following this sandbox's agents: every message and question shows here and is read aloud"
    : 'Only a /grill-me is followed; click to follow every turn';
  vcFollowBtn.setAttribute('aria-pressed', String(vcFollow));
}
vcFollowBtn.addEventListener('click', () => {
  vcFollow = !vcFollow;
  try { localStorage.setItem(VC_FOLLOW, vcFollow ? '1' : '0'); } catch (_) {}
  if (!vcFollow) vcDisarm();
  vcRenderFollow();
});
vcRenderFollow();

sbxwStream.addEventListener('voice', ev => {
  try { vcStatus = JSON.parse(ev.data); } catch (_) { return; }
  vcRender();
});

vcRefresh();
