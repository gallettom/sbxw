// The relay MCP server's canvas tools (assets/relay-mcp.js), driven over
// stdio against a fake daemon on loopback: the shots are read inside the
// "sandbox" (a temporary home), checked by content, posted one per request
// with one batch id; refusals are named; nothing names the sandbox (the
// token does). Every picture is a few invented bytes.
// Run: node --test tests/js/*.test.mjs
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync, writeFileSync, mkdirSync } from 'node:fs';
import { join } from 'node:path';
import { spawn } from 'node:child_process';
import http from 'node:http';
import { tempDir } from './temp.mjs';

const PNG = Buffer.concat([Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]), Buffer.alloc(40, 1)]);

function fakeDaemon(answer) {
  const seen = [];
  const hellos = [];
  const server = http.createServer((req, res) => {
    let raw = '';
    req.on('data', (c) => (raw += c));
    req.on('end', () => {
      const body = JSON.parse(raw || '{}');
      // The relay server's hello at start (see assets/relay-mcp.js): kept
      // apart from the calls a test is about.
      if (req.url === '/api/relay/hello') {
        hellos.push({ auth: req.headers.authorization, body });
        res.writeHead(200, { 'content-type': 'application/json' });
        res.end('{"ok":true}');
        return;
      }
      seen.push({ path: req.url, auth: req.headers.authorization, body });
      const [status, out] = answer(req.url, body, seen.length);
      res.writeHead(status, { 'content-type': 'application/json' });
      res.end(JSON.stringify(out));
    });
  });
  return new Promise((resolve) => server.listen(0, '127.0.0.1', () => resolve({ server, seen, hellos, port: server.address().port })));
}

function sandbox(port) {
  const home = tempDir('sbxw-canvas-test-');
  mkdirSync(join(home, '.sbxw'));
  writeFileSync(join(home, '.sbxw', 'token'), 'sbxw_testtoken');
  const tool = readFileSync(new URL('../../assets/relay-tool.js', import.meta.url), 'utf8')
    .replace('const PORT = __PORT__;', `const PORT = ${port};`)
    .replace('const HOST = "host.docker.internal";', 'const HOST = "127.0.0.1";');
  writeFileSync(join(home, 'relay.js'), tool);
  writeFileSync(join(home, 'relay-mcp.js'), readFileSync(new URL('../../assets/relay-mcp.js', import.meta.url)));
  writeFileSync(join(home, 'home.png'), PNG);
  writeFileSync(join(home, 'settings.png'), PNG);
  writeFileSync(join(home, 'page.svg'), '<svg xmlns="http://www.w3.org/2000/svg"><script/></svg>');
  return home;
}

function call(home, name, args, env = {}) {
  return new Promise((resolve, reject) => {
    const p = spawn(process.execPath, [join(home, 'relay-mcp.js')], { cwd: home, env: { ...process.env, HOME: home, SBXW_THREAD: '', ...env } });
    let out = '';
    p.stdout.on('data', (c) => {
      out += c;
      const line = out.split('\n').slice(0, -1).find((l) => l.includes('"id":2'));
      if (line) {
        p.stdin.end();
        resolve(JSON.parse(line).result);
      }
    });
    p.on('error', reject);
    p.on('exit', (code) => reject(new Error(`relay-mcp.js exited (${code}) before answering`)));
    p.stdin.write(JSON.stringify({ jsonrpc: '2.0', id: 1, method: 'tools/list' }) + '\n');
    p.stdin.write(JSON.stringify({ jsonrpc: '2.0', id: 2, method: 'tools/call', params: { name, arguments: args } }) + '\n');
  });
}

test('canvas_add_shots reads the files, posts one shot a request in one batch, and names refusals', async () => {
  const d = await fakeDaemon((url, body, n) => [200, { ok: true, canvas: 'c-0123456789abcdef', title: 'Review', round: 1, shot: `s-${n}` }]);
  const home = sandbox(d.port);
  const r = await call(home, 'canvas_add_shots', {
    title: 'Checkout',
    shots: [
      { file: 'home.png', title: 'Home', width: 1440, screen: 'home' },
      { file: 'page.svg', title: 'Not a picture' },
      { file: 'missing.png', title: 'Gone' },
      { file: 'settings.png', title: 'Settings', note: 'dark theme' },
    ],
  });
  d.server.close();
  const text = r.content[0].text;
  assert.match(text, /2 shot\(s\) added to canvas c-0123456789abcdef/);
  assert.match(text, /page\.svg: not a PNG, JPEG or WebP picture/);
  assert.match(text, /missing\.png: /);
  assert.equal(d.seen.length, 2);
  const [a, b] = d.seen;
  assert.equal(a.path, '/api/canvas/shots');
  assert.equal(a.auth, 'Bearer sbxw_testtoken');
  assert.equal(a.body.batch, b.body.batch, 'one round');
  assert.equal(a.body.title, 'Checkout');
  assert.equal(b.body.canvas, 'c-0123456789abcdef', 'the next shots go to the canvas the first made');
  assert.equal(Buffer.from(a.body.shot.b64, 'base64').equals(PNG), true);
  assert.equal(a.body.shot.width, 1440);
  assert.equal(a.body.shot.screen, 'home');
  for (const s of d.seen) assert.equal(s.body.sandbox, undefined, 'never names a sandbox');
});

test('a refusal from the daemon is reported, and more than 24 shots are cut', async () => {
  const d = await fakeDaemon((url, body, n) => (n === 1 ? [400, { ok: false, error: 'the picture is 9000x10 pixels, more than 8192 a side' }] : [200, { ok: true, canvas: 'c-0123456789abcdef', title: 'R', round: 2 }]));
  const home = sandbox(d.port);
  const shots = Array.from({ length: 26 }, (_, i) => ({ file: 'home.png', title: `S${i}` }));
  const r = await call(home, 'canvas_add_shots', { canvas: 'c-0123456789abcdef', shots });
  d.server.close();
  const text = r.content[0].text;
  assert.match(text, /23 shot\(s\) added/);
  assert.match(text, /more than 8192 a side/);
  assert.equal((text.match(/at most 24 shots/g) || []).length, 2);
  assert.equal(d.seen.length, 24);
});

test('canvas_read and canvas_list hand back the daemon text', async () => {
  const d = await fakeDaemon((url) => (url === '/api/canvas/read' ? [200, { ok: true, text: 'The person\'s remarks...\nPin 1 on shot "Home"' }] : [200, { ok: true, canvases: [{ id: 'c-0123456789abcdef', title: 'R', shots: 3, rounds: 1, reviews: 1, unread_reviews: 1 }] }]));
  const home = sandbox(d.port);
  const r = await call(home, 'canvas_read', {});
  const l = await call(home, 'canvas_list', {});
  d.server.close();
  assert.match(r.content[0].text, /Pin 1 on shot "Home"/);
  assert.match(l.content[0].text, /c-0123456789abcdef: "R", 3 shot\(s\) in 1 round\(s\).*1 not read yet/);
});

test('the relay server says hello with its agent process and tool names only', async () => {
  const d = await fakeDaemon(() => [200, { ok: true, notes: [] }]);
  const home = sandbox(d.port);
  await call(home, 'read_team_notes', {});
  for (let i = 0; i < 1000 && !d.hellos.length; i++) await new Promise((r) => setTimeout(r, 20));
  d.server.close();
  assert.equal(d.hellos.length, 1);
  const h = d.hellos[0];
  assert.equal(h.auth, 'Bearer sbxw_testtoken');
  assert.match(h.body.agent_proc, /^\d+:\d+$/);
  assert.ok(h.body.tools.includes('read_team_notes') && h.body.tools.includes('team_note'));
  assert.ok(h.body.tools.every((t) => typeof t === 'string' && t.length < 80), 'names, not descriptions');
  assert.deepEqual(Object.keys(h.body).sort(), ['agent_proc', 'tools']);
});

test("team_note's answer names who may not be able to read it", async () => {
  const d = await fakeDaemon((url) => [200, url === '/api/team/note' ? { ok: true, note: 7, told: ['a', 'b'], unsure: ['b'] } : { ok: true }]);
  const home = sandbox(d.port);
  const r = await call(home, 'team_note', { to: 'team', kind: 'info', text: 'x' });
  const text = r.content[0].text;
  assert.match(text, /Sent \(note 7\)\. It is on the team's Board\. a, b told\. b may not be able to read team notes: send it by SendMessage too\./);
  // callerIds(): a main session names its agent process; a thread's server
  // (SBXW_THREAD set) sends neither agent_proc nor session_name.
  try {
  const main = d.seen.find((x) => x.path === '/api/team/note').body;
  assert.match(main.agent_proc, /^\d+:\d+$/, 'a main session sends its agent process');
  await call(sandbox(d.port), 'team_note', { to: 'team', kind: 'info', text: 'y' }, { SBXW_THREAD: 'pages' });
  await call(sandbox(d.port), 'read_team_notes', {}, { SBXW_THREAD: 'pages' });
  const threads = d.seen.filter((x) => x.body.thread === 'pages');
  assert.equal(threads.length, 2, 'both calls reached the daemon as the thread');
  for (const t of threads) assert.ok(!('agent_proc' in t.body) && !('session_name' in t.body), `${t.path}: a thread sends no caller ids`);
  // The lead's own tools: lead_ack and propose_merge from a main session
  // send its agent process and its session name (Claude Code's session
  // registry, found by its messaging socket); from a thread, neither.
  const named = sandbox(d.port);
  mkdirSync(join(named, '.claude', 'sessions'), { recursive: true });
  writeFileSync(join(named, '.claude', 'sessions', '1.json'), JSON.stringify({ messagingSocketPath: '/tmp/sock-main', name: 'main-b' }));
  const mainEnv = { CLAUDE_CODE_MESSAGING_SOCKET: '/tmp/sock-main', CLAUDE_CONFIG_DIR: join(named, '.claude') };
  for (const [tool, path, args] of [['lead_ack', '/api/lead/ack', {}], ['propose_merge', '/api/plans/propose_merge', { plan_id: 'p-1', order: [] }], ['propose_batch', '/api/plans/propose_batch', { order: [{ plan: 'p-1', thread: 'web' }], note: 'n' }]]) {
    const before = d.seen.length;
    await call(named, tool, args, mainEnv);
    const sent = d.seen.slice(before).find((x) => x.path === path);
    assert.ok(sent, `${tool} reached the daemon`);
    assert.match(sent.body.agent_proc, /^\d+:\d+$/, `${tool}: a main session sends its agent process`);
    assert.equal(sent.body.session_name, 'main-b', `${tool}: a main session sends its session name`);
    const n = d.seen.length;
    await call(named, tool, args, { ...mainEnv, SBXW_THREAD: 'pages' });
    const t = d.seen.slice(n).find((x) => x.path === path);
    assert.ok(t, `${tool} reached the daemon as the thread`);
    assert.ok(!('agent_proc' in t.body) && !('session_name' in t.body), `${tool}: a thread sends no caller ids`);
  }
  } finally {
    d.server.close();
  }
});


test('propose_batch posts the order to the daemon and prints the batch, or its refusal in its words', async () => {
  const batch = { id: 'b-1', state: 'building', order: [{ plan: 'p-1', thread: 'web' }, { plan: 'p-2', thread: 'core' }], ci: { branch: 'sbxw/ci-b-1' } };
  const d = await fakeDaemon((url, body, n) =>
    n === 1
      ? [200, { ok: true, batch, status: { word: "Building the batch's CI branch", detail: 'Merging the threads of p-1, p-2 into sbxw/ci-b-1', can_merge: false } }]
      : [400, { ok: false, error: 'a batch takes at most 5 branches' }]);
  try {
    const home = sandbox(d.port);
    const args = { order: [{ plan: 'p-1', thread: 'web' }, { plan: 'p-2', thread: 'core' }], note: 'both done', risky: [] };
    const ok = await call(home, 'propose_batch', args);
    assert.equal(ok.isError, false);
    assert.match(ok.content[0].text, /^Batch b-1 accepted, building: Building the batch's CI branch\./);
    assert.match(ok.content[0].text, /1\. sbxw\/web \(plan p-1\)\n2\. sbxw\/core \(plan p-2\)/);
    const sent = d.seen[0];
    assert.equal(sent.path, '/api/plans/propose_batch');
    assert.deepEqual(sent.body.order, args.order);
    assert.equal(sent.body.note, 'both done');
    assert.deepEqual(sent.body.risky, []);
    assert.equal(sent.body.sandbox, undefined, 'never names a sandbox');
    const no = await call(home, 'propose_batch', args);
    assert.equal(no.isError, true);
    assert.equal(no.content[0].text, 'sbxw refused the batch, nothing was proposed: a batch takes at most 5 branches');
  } finally {
    d.server.close();
  }
});
