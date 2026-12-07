#!/usr/bin/env node
// video-3d: a shot file (JSON) and a .glb model in, a video out.
//
//   video-3d render <shot.json> [--out video.mp4|.webm|.gif] [--frames <dir>]
//   video-3d still  <shot.json> --at <seconds> [--out still.png]
//   video-3d sheet  <shot.json> [--count 8] [--out sheet.png]
//   video-3d doctor    what is installed, and what is missing
//
// The shot file's reference is the /video-3d command
// (~/.claude/commands/video-3d.md).
//
// The model comes from forma (`forma eval --scene --out scene.glb`). The
// frames are drawn by three.js in a headless Chromium (software WebGL: no
// GPU here) and encoded by FFmpeg. This script is the middle: it checks the
// shot, serves the page and the model on a loopback port, takes the frames
// the page posts back, in order, and feeds them to FFmpeg.
//
// The Chromium it starts is a renderer, not a browser: it opens that one
// loopback page, whose Content-Security-Policy allows nothing from anywhere
// else, and it is killed when the last frame is in. No dependencies.

import { spawn, spawnSync } from 'node:child_process';
import { randomBytes } from 'node:crypto';
import fs from 'node:fs';
import http from 'node:http';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const HERE = path.dirname(fileURLToPath(import.meta.url));
const THREE_DIR = process.env.VIDEO3D_THREE || path.join(HERE, 'three');
const FORMA_DIR = path.join(HERE, 'forma');
const INSTALL = 'bash /home/agent/.local/bin/sbxw-install-video-3d';
const UNITS = { m: 1, cm: 0.01, mm: 0.001, um: 1e-6, in: 0.0254, ft: 0.3048 };
const EASES = ['inOut', 'linear', 'in', 'out'];
const LIGHTS = ['studio', 'soft', 'dramatic'];

class Problem extends Error {}
const die = (msg) => { throw new Problem(msg); };

// ── The shot file ───────────────────────────────────────────────────────────
// Checked here, whole, before anything starts: a wrong key or a part the
// model does not have is said in one line, not found forty frames in.

const isNum = (v) => typeof v === 'number' && Number.isFinite(v);
const isVec = (v) => Array.isArray(v) && v.length === 3 && v.every(isNum);
const isColor = (v) => typeof v === 'string' && /^#([0-9a-f]{3}|[0-9a-f]{6}|[0-9a-f]{8})$/i.test(v);

function only(obj, where, allowed) {
  if (obj === null || typeof obj !== 'object' || Array.isArray(obj)) die(`${where}: expected an object`);
  for (const k of Object.keys(obj)) {
    if (!allowed.includes(k)) die(`${where}.${k}: unknown key (known: ${allowed.join(', ')})`);
  }
}
function num(v, where, { min = -Infinity, max = Infinity, fallback } = {}) {
  if (v === undefined && fallback !== undefined) return fallback;
  if (!isNum(v) || v < min || v > max) {
    die(`${where}: expected a number${min > -Infinity ? ` >= ${min}` : ''}${max < Infinity ? ` <= ${max}` : ''}`);
  }
  return v;
}
function oneOf(v, where, list, fallback) {
  if (v === undefined) return fallback;
  if (!list.includes(v)) die(`${where}: expected one of ${list.join(', ')}`);
  return v;
}
function color(v, where, fallback) {
  if (v === undefined) return fallback;
  if (!isColor(v)) die(`${where}: expected a colour like "#1a2b3c"`);
  return v;
}

// Keys in time order, each property of the right shape; `shapes` maps a
// property to its check.
function keys(list, where, shapes, duration) {
  if (list === undefined) return [];
  if (!Array.isArray(list)) die(`${where}: expected a list of keys`);
  let before = -Infinity;
  return list.map((k, i) => {
    const at = `${where}[${i}]`;
    only(k, at, ['t', 'ease', ...Object.keys(shapes)]);
    num(k.t, `${at}.t`, { min: 0, max: duration });
    if (k.t <= before) die(`${at}.t: keys must be in time order, each later than the one before`);
    before = k.t;
    oneOf(k.ease, `${at}.ease`, EASES);
    for (const [prop, check] of Object.entries(shapes)) if (k[prop] !== undefined) check(k[prop], `${at}.${prop}`);
    return k;
  });
}

function normalize(raw, partNames) {
  only(raw, 'shot', ['model', 'out', 'width', 'height', 'fps', 'duration', 'unit', 'background', 'light', 'exposure', 'ground', 'ease', 'shadowReach', 'camera', 'parts', 'titles', 'fade', 'audio']);
  const duration = num(raw.duration, 'shot.duration', { min: 0.1, max: 600, fallback: 6 });
  const shot = {
    width: num(raw.width, 'shot.width', { min: 64, max: 4096, fallback: 1280 }),
    height: num(raw.height, 'shot.height', { min: 64, max: 4096, fallback: 720 }),
    fps: num(raw.fps, 'shot.fps', { min: 1, max: 120, fallback: 30 }),
    duration,
    unitScale: UNITS[oneOf(raw.unit, 'shot.unit', Object.keys(UNITS), 'm')],
    light: oneOf(raw.light, 'shot.light', LIGHTS, 'studio'),
    exposure: num(raw.exposure, 'shot.exposure', { min: 0.05, max: 20, fallback: 1 }),
    ease: oneOf(raw.ease, 'shot.ease', EASES, 'inOut'),
    shadowReach: num(raw.shadowReach, 'shot.shadowReach', { min: 0.5, max: 20, fallback: 1.6 }),
  };
  // yuv420p, which every player reads, needs even sides.
  for (const side of ['width', 'height']) {
    if (!Number.isInteger(shot[side]) || shot[side] % 2) die(`shot.${side}: expected an even whole number`);
  }

  const bg = raw.background === undefined ? ['#f5f7fa', '#c9d1dc'] : raw.background;
  if (Array.isArray(bg)) {
    if (bg.length !== 2) die('shot.background: a gradient is [top, bottom]');
    bg.forEach((c, i) => color(c, `shot.background[${i}]`));
  } else {
    color(bg, 'shot.background');
  }
  shot.background = bg;

  const ground = raw.ground === undefined ? true : raw.ground;
  if (typeof ground !== 'boolean') color(ground, 'shot.ground (true, false or a colour)');
  shot.ground = ground;

  const part = (v, where) => {
    if (!partNames.includes(v)) die(`${where}: the model has no part "${v}" (it has: ${partNames.join(', ') || 'none named'})`);
  };
  const pointOrPart = (v, where) => {
    if (typeof v === 'string') part(v, where);
    else if (!isVec(v)) die(`${where}: expected [x, y, z] or a part's name`);
  };
  const vec = (v, where) => { if (!isVec(v)) die(`${where}: expected [x, y, z]`); };

  const camShapes = {
    azimuth: (v, w) => num(v, w),
    elevation: (v, w) => num(v, w, { min: -89, max: 89 }),
    distance: (v, w) => num(v, w, { min: 0.01, max: 100 }),
    fov: (v, w) => num(v, w, { min: 5, max: 120 }),
    target: pointOrPart,
  };
  const cam = raw.camera === undefined ? {} : raw.camera;
  only(cam, 'shot.camera', ['keys', ...Object.keys(camShapes)]);
  if (cam.keys !== undefined) {
    for (const p of Object.keys(camShapes)) if (cam[p] !== undefined) die(`shot.camera.${p}: give it in camera.keys, or drop keys for a camera that does not move`);
    shot.camera = { keys: keys(cam.keys, 'shot.camera.keys', camShapes, duration) };
  } else {
    // A camera that does not move: its properties, once.
    shot.camera = { keys: keys([{ t: 0, ...cam }], 'shot.camera', camShapes, duration) };
  }

  const partShapes = {
    move: vec,
    rotate: vec,
    scale: (v, w) => { if (!(isNum(v) || isVec(v))) die(`${w}: expected a number or [sx, sy, sz]`); },
    opacity: (v, w) => num(v, w, { min: 0, max: 1 }),
  };
  shot.parts = {};
  const rawParts = raw.parts === undefined ? {} : raw.parts;
  if (rawParts === null || typeof rawParts !== 'object' || Array.isArray(rawParts)) die('shot.parts: expected an object, one entry per part name');
  for (const [name, spec] of Object.entries(rawParts)) {
    const at = `shot.parts.${name}`;
    part(name, at);
    only(spec, at, ['pivot', 'keys']);
    if (spec.pivot !== undefined) pointOrPart(spec.pivot, `${at}.pivot`);
    shot.parts[name] = { pivot: spec.pivot, keys: keys(spec.keys, `${at}.keys`, partShapes, duration) };
  }

  const light = Array.isArray(bg) ? bg[0] : bg;
  const dark = parseInt(light.slice(1, 3).padEnd(2, light[1]), 16) < 128;
  if (raw.titles !== undefined && !Array.isArray(raw.titles)) die('shot.titles: expected a list');
  shot.titles = (raw.titles || []).map((t, i) => {
    const at = `shot.titles[${i}]`;
    only(t, at, ['text', 'from', 'to', 'x', 'y', 'size', 'color', 'align', 'weight', 'font', 'fade', 'shadow']);
    if (typeof t.text !== 'string' || !t.text) die(`${at}.text: expected some text`);
    const from = num(t.from, `${at}.from`, { min: 0, max: duration, fallback: 0 });
    const to = num(t.to, `${at}.to`, { min: 0, max: duration, fallback: duration });
    if (to <= from) die(`${at}.to: must be later than from`);
    if (t.font !== undefined && (typeof t.font !== 'string' || /[;{}<>]/.test(t.font))) die(`${at}.font: expected a font family name`);
    if (t.shadow !== undefined && typeof t.shadow !== 'boolean') die(`${at}.shadow: expected true or false`);
    return {
      text: t.text, from, to,
      x: num(t.x, `${at}.x`, { min: 0, max: 1, fallback: 0.5 }),
      y: num(t.y, `${at}.y`, { min: 0, max: 1, fallback: 0.88 }),
      size: num(t.size, `${at}.size`, { min: 0.005, max: 0.5, fallback: 0.06 }),
      color: color(t.color, `${at}.color`, dark ? '#ffffff' : '#14181d'),
      align: oneOf(t.align, `${at}.align`, ['left', 'center', 'right'], 'center'),
      weight: oneOf(String(t.weight === undefined ? 600 : t.weight), `${at}.weight`, ['300', '400', '500', '600', '700', '800'], '600'),
      font: t.font || '"Liberation Sans", "DejaVu Sans", Arial, sans-serif',
      fade: num(t.fade, `${at}.fade`, { min: 0, max: 60, fallback: 0.4 }),
      shadow: t.shadow === undefined ? dark : t.shadow,
    };
  });

  const fade = raw.fade === undefined ? {} : raw.fade;
  only(fade, 'shot.fade', ['in', 'out', 'color']);
  shot.fade = {
    in: num(fade.in, 'shot.fade.in', { min: 0, max: duration, fallback: 0 }),
    out: num(fade.out, 'shot.fade.out', { min: 0, max: duration, fallback: 0 }),
    color: color(fade.color, 'shot.fade.color', '#000000'),
  };
  return shot;
}

// The names of a .glb's nodes: its JSON chunk, read without a 3D library.
function glbPartNames(file) {
  const buf = fs.readFileSync(file);
  if (buf.length < 20 || buf.toString('latin1', 0, 4) !== 'glTF') {
    die(`${file}: not a .glb file (export one with: forma eval --scene --out scene.glb scene.forma)`);
  }
  const length = buf.readUInt32LE(12);
  if (buf.toString('latin1', 16, 20) !== 'JSON' || 20 + length > buf.length) die(`${file}: a .glb whose first chunk is not its JSON`);
  let doc;
  try {
    doc = JSON.parse(buf.toString('utf8', 20, 20 + length));
  } catch (e) {
    die(`${file}: unreadable .glb (${e.message})`);
  }
  return [...new Set((doc.nodes || []).map((n) => n.name).filter((n) => typeof n === 'string' && n))];
}

// ── Tools ───────────────────────────────────────────────────────────────────

function findChrome() {
  if (process.env.VIDEO3D_CHROME) return process.env.VIDEO3D_CHROME;
  for (const dir of (process.env.PATH || '').split(':').concat('/usr/bin')) {
    const candidate = path.join(dir || '.', 'chromium-headless-shell');
    if (fs.existsSync(candidate)) return candidate;
  }
  return null;
}
function findFfmpeg() {
  const r = spawnSync('ffmpeg', ['-version'], { encoding: 'utf8' });
  return r.status === 0 ? r.stdout.split('\n')[0] : null;
}
const threeReady = () => fs.existsSync(path.join(THREE_DIR, 'build', 'three.module.js'));

// Software WebGL (SwiftShader): the sandbox has no GPU. `--no-sandbox`
// because Chromium's own sandbox needs user namespaces a non-root user in
// the container is not given.
const CHROME_FLAGS = [
  '--no-sandbox', '--disable-dev-shm-usage', '--use-angle=swiftshader', '--enable-unsafe-swiftshader', '--ignore-gpu-blocklist',
  '--hide-scrollbars', '--mute-audio', '--no-first-run', '--disable-extensions', '--disable-background-networking',
];

// Does this Chromium give a page WebGL 2? Asked of a page of two lines, not
// read off a version: a build whose software renderer cannot start (no
// Vulkan loader beside the binary, in some packages) looks installed in
// every other way.
function webglWorks(chrome) {
  const html = "<body><script>document.body.textContent=document.createElement('canvas').getContext('webgl2')?'webgl2-yes':'webgl2-no'</script>";
  const profile = fs.mkdtempSync(path.join(os.tmpdir(), 'video-3d-'));
  const r = spawnSync(chrome, [...CHROME_FLAGS, `--user-data-dir=${profile}`, '--virtual-time-budget=2000', '--dump-dom', `data:text/html,${encodeURIComponent(html)}`], { encoding: 'utf8', timeout: 60000 });
  fs.rmSync(profile, { recursive: true, force: true, maxRetries: 3 });
  return /webgl2-yes/.test(r.stdout || '');
}

function doctor() {
  const forma = spawnSync('node', [path.join(FORMA_DIR, 'bin', 'forma.mjs'), '--version'], { encoding: 'utf8' });
  const chrome = findChrome();
  const haveChrome = Boolean(chrome && fs.existsSync(chrome));
  const rows = [
    ['forma', forma.status === 0 ? forma.stdout.trim() : null],
    ['three.js', threeReady() ? (fs.readFileSync(path.join(THREE_DIR, '.sbxw-rev'), 'utf8').trim() || 'present') : null],
    ['chromium', haveChrome ? chrome : null],
    ['webgl', haveChrome && webglWorks(chrome) ? 'software rendering starts' : null],
    ['ffmpeg', findFfmpeg()],
  ];
  for (const [name, found] of rows) console.log(`${found ? 'ok     ' : 'MISSING'}  ${name}${found ? `: ${found}` : ''}`);
  if (rows.some(([, found]) => !found)) {
    console.log(`\nSomething is missing. The install runs at the sandbox's start; run it again with:\n  ${INSTALL}`);
    return 1;
  }
  return 0;
}

// ── A render ────────────────────────────────────────────────────────────────

const TYPES = { '.html': 'text/html; charset=utf-8', '.js': 'text/javascript; charset=utf-8', '.json': 'application/json' };

function encoderArgs(out, shot, audio) {
  const ext = path.extname(out).toLowerCase();
  const input = ['-f', 'image2pipe', '-c:v', 'png', '-framerate', String(shot.fps), '-i', '-'];
  if (ext === '.gif') {
    if (audio) die('shot.audio: a .gif carries no sound');
    return [...input, '-filter_complex', `fps=${Math.min(shot.fps, 15)},split[a][b];[a]palettegen=stats_mode=diff[p];[b][p]paletteuse=dither=sierra2_4a`, out];
  }
  if (ext !== '.mp4' && ext !== '.webm') die(`${out}: the output is .mp4, .webm or .gif`);
  const video = ext === '.mp4'
    ? ['-c:v', 'libx264', '-preset', 'medium', '-crf', '18', '-pix_fmt', 'yuv420p', '-movflags', '+faststart']
    : ['-c:v', 'libvpx-vp9', '-crf', '30', '-b:v', '0', '-pix_fmt', 'yuv420p', '-row-mt', '1'];
  if (!audio) return [...input, ...video, out];
  // Sound is cut at the video's end, with a short fade, or padded with silence.
  const tail = Math.min(0.8, shot.duration / 2);
  return [
    ...input, '-i', audio, '-map', '0:v', '-map', '1:a',
    ...video, '-c:a', ext === '.mp4' ? 'aac' : 'libopus', '-b:a', '192k',
    '-af', `apad,afade=t=out:st=${(shot.duration - tail).toFixed(3)}:d=${tail.toFixed(3)}`,
    '-t', String(shot.duration), out,
  ];
}

async function run(mode, shotFile, opts) {
  let raw;
  try {
    raw = JSON.parse(fs.readFileSync(shotFile, 'utf8'));
  } catch (e) {
    die(`${shotFile}: ${e.code === 'ENOENT' ? 'no such file' : `not valid JSON (${e.message})`}`);
  }
  const base = path.dirname(path.resolve(shotFile));
  if (raw === null || typeof raw !== 'object' || typeof raw.model !== 'string' || !raw.model) die('shot.model: expected the path of a .glb file');
  const model = path.resolve(base, raw.model);
  if (!fs.existsSync(model)) die(`shot.model: ${model} does not exist`);
  const shot = normalize(raw, glbPartNames(model));

  const stem = path.join(base, path.basename(shotFile).replace(/\.json$/i, ''));
  let audio = null;
  if (raw.audio !== undefined) {
    if (typeof raw.audio !== 'string') die('shot.audio: expected the path of a sound file');
    audio = path.resolve(base, raw.audio);
    if (!fs.existsSync(audio)) die(`shot.audio: ${audio} does not exist`);
  }
  if (raw.out !== undefined && typeof raw.out !== 'string') die('shot.out: expected a path');

  // What to draw, and what FFmpeg makes of it.
  const total = Math.max(1, Math.round(shot.duration * shot.fps));
  const lastTime = (total - 1) / shot.fps;
  let times;
  let out;
  let ffmpegArgs = null;
  if (mode === 'render') {
    times = Array.from({ length: total }, (_, i) => i / shot.fps);
    out = path.resolve(opts.out || (raw.out ? path.resolve(base, raw.out) : `${stem}.mp4`));
    ffmpegArgs = encoderArgs(out, shot, audio);
  } else if (mode === 'still') {
    if (opts.at === undefined) die('still: give the time with --at <seconds>');
    const at = Number(opts.at);
    if (!Number.isFinite(at) || at < 0 || at > shot.duration) die(`--at: expected a time between 0 and ${shot.duration}`);
    times = [at];
    out = path.resolve(opts.out || `${stem}-${at}s.png`);
    if (path.extname(out).toLowerCase() !== '.png') die(`${out}: a still is a .png`);
  } else {
    const count = opts.count === undefined ? 8 : Number(opts.count);
    if (!Number.isInteger(count) || count < 2 || count > 36) die('--count: expected a whole number from 2 to 36');
    times = Array.from({ length: count }, (_, i) => (i / (count - 1)) * lastTime);
    out = path.resolve(opts.out || `${stem}-sheet.png`);
    if (path.extname(out).toLowerCase() !== '.png') die(`${out}: a sheet is a .png`);
    const cols = Math.ceil(Math.sqrt(count));
    const cell = Math.min(shot.width, 640);
    ffmpegArgs = ['-f', 'image2pipe', '-c:v', 'png', '-i', '-', '-vf', `scale=${cell}:-2,tile=${cols}x${Math.ceil(count / cols)}`, '-frames:v', '1', out];
  }
  fs.mkdirSync(path.dirname(out), { recursive: true });
  if (opts.frames) fs.mkdirSync(opts.frames, { recursive: true });

  const chrome = findChrome();
  if (!chrome || !fs.existsSync(chrome)) die(`no headless Chromium (chromium-headless-shell). Install: ${INSTALL}`);
  if (!threeReady()) die(`three.js is not installed in ${THREE_DIR}. Install: ${INSTALL}`);
  if (ffmpegArgs && !findFfmpeg()) die(`ffmpeg is not installed. Install: ${INSTALL}`);

  const started = Date.now();
  const token = randomBytes(12).toString('hex');
  const nonce = randomBytes(12).toString('base64');
  const page = fs.readFileSync(path.join(HERE, 'stage.html'), 'utf8').replaceAll('__NONCE__', nonce);
  const job = JSON.stringify({ shot, times, stamp: mode === 'sheet' });
  // Everything the page may load is this server: the model's own links to
  // the outside, if it had any, go nowhere.
  const csp = `default-src 'none'; script-src 'self' 'nonce-${nonce}'; connect-src 'self' blob: data:; img-src 'self' blob: data:; style-src 'unsafe-inline'`;

  let ffmpeg = null;
  let ffmpegErr = '';
  let ffmpegDone = Promise.resolve(0);
  if (ffmpegArgs) {
    ffmpeg = spawn('ffmpeg', ['-hide_banner', '-loglevel', 'error', '-y', ...ffmpegArgs], { stdio: ['pipe', 'ignore', 'pipe'] });
    ffmpeg.stderr.on('data', (d) => { ffmpegErr = (ffmpegErr + d).slice(-4000); });
    ffmpeg.stdin.on('error', () => {}); // a dead encoder is reported by its exit, below
    ffmpegDone = new Promise((resolve) => ffmpeg.on('close', resolve));
  }

  let finish;
  const finished = new Promise((resolve) => { finish = resolve; });
  let next = 0;
  let lastBeat = Date.now();
  let lastSaid = 0;
  let info = null;

  const body = (req) => new Promise((resolve, reject) => {
    const chunks = [];
    req.on('data', (c) => chunks.push(c));
    req.on('end', () => resolve(Buffer.concat(chunks)));
    req.on('error', reject);
  });

  const server = http.createServer(async (req, res) => {
    const send = (status, type, data) => {
      res.writeHead(status, { 'content-type': type, 'content-security-policy': csp, 'cache-control': 'no-store', 'x-content-type-options': 'nosniff' });
      res.end(data);
    };
    try {
      const prefix = `/${token}/`;
      if (!req.url.startsWith(prefix)) return send(404, 'text/plain', 'not found');
      const rel = decodeURIComponent(req.url.slice(prefix.length).split('?')[0]);
      lastBeat = Date.now();
      if (req.method === 'GET') {
        if (rel === '') return send(200, TYPES['.html'], page);
        if (rel === 'stage.js') return send(200, TYPES['.js'], fs.readFileSync(path.join(HERE, 'stage.js')));
        if (rel === 'job.json') return send(200, TYPES['.json'], job);
        if (rel === 'model.glb') return send(200, 'model/gltf-binary', fs.readFileSync(model));
        if (rel.startsWith('three/')) {
          const file = path.resolve(THREE_DIR, rel.slice('three/'.length));
          if (file.startsWith(path.resolve(THREE_DIR) + path.sep) && path.extname(file) === '.js' && fs.existsSync(file)) {
            return send(200, TYPES['.js'], fs.readFileSync(file));
          }
        }
        return send(404, 'text/plain', 'not found');
      }
      if (req.method !== 'POST') return send(405, 'text/plain', 'no');
      const data = await body(req);
      if (rel === 'log') {
        info = JSON.parse(data.toString('utf8'));
        return send(200, 'text/plain', 'ok');
      }
      if (rel === 'done') {
        send(200, 'text/plain', 'ok');
        return finish(next === times.length ? null : `the page stopped after ${next} of ${times.length} frames`);
      }
      if (rel === 'fail') {
        send(200, 'text/plain', 'ok');
        return finish(`the page failed: ${data.toString('utf8').split('\n').slice(0, 6).join('\n')}`);
      }
      const frame = /^frame\/(\d+)$/.exec(rel);
      if (!frame) return send(404, 'text/plain', 'not found');
      if (Number(frame[1]) !== next) return send(409, 'text/plain', `expected frame ${next}`);
      next += 1;
      if (opts.frames) fs.writeFileSync(path.join(opts.frames, `frame-${String(next - 1).padStart(5, '0')}.png`), data);
      if (ffmpeg) {
        if (ffmpeg.exitCode !== null) {
          send(500, 'text/plain', 'the encoder stopped');
          return finish('ffmpeg stopped early');
        }
        if (!ffmpeg.stdin.write(data)) await new Promise((resolve) => ffmpeg.stdin.once('drain', resolve));
      } else {
        fs.writeFileSync(out, data);
      }
      if (times.length > 1 && Date.now() - lastSaid > 3000) {
        lastSaid = Date.now();
        process.stderr.write(`  frame ${next}/${times.length} (${Math.round((next / times.length) * 100)}%)\n`);
      }
      return send(200, 'text/plain', 'ok');
    } catch (e) {
      try { send(500, 'text/plain', String(e.message)); } catch { /* the answer had already left */ }
      return finish(`could not take a frame: ${e.message}`);
    }
  });
  await new Promise((resolve, reject) => server.listen(0, '127.0.0.1', resolve).on('error', reject));
  const url = `http://127.0.0.1:${server.address().port}/${token}/`;

  const profile = fs.mkdtempSync(path.join(os.tmpdir(), 'video-3d-'));
  let chromeErr = '';
  const browser = spawn(chrome, [...CHROME_FLAGS, `--window-size=${shot.width},${shot.height}`, `--user-data-dir=${profile}`, url], { stdio: ['ignore', 'ignore', 'pipe'] });
  browser.stderr.on('data', (d) => { chromeErr = (chromeErr + d).slice(-3000); });
  browser.on('error', (e) => finish(`could not start ${chrome}: ${e.message}`));
  browser.on('exit', (code) => finish(`Chromium stopped by itself (exit ${code}) after ${next} of ${times.length} frames`));

  const quiet = Number(process.env.VIDEO3D_TIMEOUT || 180) * 1000;
  const watchdog = setInterval(() => {
    if (Date.now() - lastBeat > quiet) finish(`nothing from the page for ${quiet / 1000} s, after ${next} of ${times.length} frames`);
  }, 1000);

  let problem = await finished;
  clearInterval(watchdog);
  browser.removeAllListeners('exit');
  browser.kill('SIGKILL');
  server.close();
  server.closeAllConnections();
  if (ffmpeg) {
    ffmpeg.stdin.end();
    const code = await ffmpegDone;
    if (!problem && code !== 0) problem = `ffmpeg failed (exit ${code}): ${ffmpegErr.trim().split('\n').slice(-4).join('\n')}`;
  }
  fs.rmSync(profile, { recursive: true, force: true, maxRetries: 3 });
  if (problem) {
    if (ffmpegArgs) fs.rmSync(out, { force: true });
    // No WebGL is an install matter, and doctor says which part of it.
    if (/creating WebGL context/i.test(problem)) die(`this Chromium cannot start software rendering (no WebGL context). Run: video-3d doctor, then ${INSTALL}`);
    const hint = /Chromium|page/.test(problem) && chromeErr ? `\n${chromeErr.trim().split('\n').slice(-5).join('\n')}` : '';
    die(problem + hint);
  }

  const seconds = ((Date.now() - started) / 1000).toFixed(1);
  const size = fs.statSync(out).size;
  const weight = size > 1e6 ? `${(size / 1e6).toFixed(1)} MB` : `${Math.max(1, Math.round(size / 1e3))} kB`;
  const what = mode === 'render' ? `${shot.width}x${shot.height}, ${shot.duration} s at ${shot.fps} fps, ${times.length} frames${audio ? ', with sound' : ''}`
    : mode === 'still' ? `${shot.width}x${shot.height}, the frame at ${times[0]} s`
      : `${times.length} frames from 0 to ${lastTime.toFixed(2)} s, in reading order`;
  console.log(`${out}\n  ${what}, ${weight}, in ${seconds} s`);
  if (info) console.log(`  parts: ${info.parts.join(', ')}; model size ${info.size.map((v) => Number(v.toPrecision(4))).join(' x ')} (${raw.unit || 'm'})`);
}

// ── Command line ────────────────────────────────────────────────────────────

const USAGE = `video-3d: a .glb model and a shot file in, a video out.

  video-3d render <shot.json> [--out video.mp4|.webm|.gif] [--frames <dir>]
  video-3d still  <shot.json> --at <seconds> [--out still.png]
  video-3d sheet  <shot.json> [--count 8] [--out sheet.png]    frames across the shot, in one picture
  video-3d doctor                                              what is installed

Model with forma first: forma eval --strict --scene --out scene.glb scene.forma
The shot file's reference: /video-3d, or ~/.claude/commands/video-3d.md
`;

async function main() {
  const [cmd, ...rest] = process.argv.slice(2);
  if (!cmd || cmd === 'help' || cmd === '--help' || cmd === '-h') {
    process.stdout.write(USAGE);
    return 0;
  }
  if (cmd === 'doctor') return doctor();
  if (!['render', 'still', 'sheet'].includes(cmd)) die(`unknown command "${cmd}"\n\n${USAGE}`);
  const opts = {};
  let shotFile = null;
  const flags = { render: ['out', 'frames'], still: ['out', 'at'], sheet: ['out', 'count'] }[cmd];
  for (let i = 0; i < rest.length; i++) {
    const a = rest[i];
    if (a.startsWith('--')) {
      const name = a.slice(2);
      if (!flags.includes(name)) die(`${cmd}: unknown option ${a} (known: ${flags.map((f) => `--${f}`).join(', ')})`);
      if (i + 1 >= rest.length) die(`${a}: needs a value`);
      opts[name] = rest[++i];
    } else if (shotFile === null) {
      shotFile = a;
    } else {
      die(`${cmd}: one shot file at a time (got "${shotFile}" and "${a}")`);
    }
  }
  if (!shotFile) die(`${cmd}: give the shot file\n\n${USAGE}`);
  await run(cmd, shotFile, opts);
  return 0;
}

main().then((code) => process.exit(code), (e) => {
  process.stderr.write(e instanceof Problem ? `video-3d: ${e.message}\n` : `video-3d: ${e && e.stack ? e.stack : e}\n`);
  process.exit(e instanceof Problem ? 2 : 1);
});
