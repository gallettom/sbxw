// The status hook's process reading (assets/status-hook.js, between its
// BEGIN procs and END procs markers), against a scripted /proc in a
// temporary directory. The case from sbxw-2: a background session's
// process is named `2.1.328`, the terminals' `claude`.
// Run: node --test tests/js/*.test.mjs
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync, mkdirSync, writeFileSync } from 'node:fs';
import { createRequire } from 'node:module';
import { join } from 'node:path';
import vm from 'node:vm';
import { tempDir } from './temp.mjs';

const src = readFileSync(new URL('../../assets/status-hook.js', import.meta.url), 'utf8');
const block = src.slice(src.indexOf('// BEGIN procs'), src.indexOf('// END procs'));
const require = createRequire(import.meta.url);

function load() {
  const ctx = vm.createContext({ require, fs: require('fs') });
  vm.runInContext(`${block}
    globalThis.api = { agentProcess, liveProcs, sessionKind, claudeLike };`, ctx);
  const api = {};
  for (const [k, f] of Object.entries(ctx.api)) {
    api[k] = (...a) => {
      const r = f(...a);
      return r === undefined ? r : JSON.parse(JSON.stringify(r));
    };
  }
  return api;
}

// A /proc with these processes: [pid, comm, start].
function fakeProc(procs) {
  const root = tempDir('sbxw-proc-test-');
  for (const [pid, comm, start] of procs) {
    mkdirSync(join(root, String(pid)));
    // pid (comm) state ppid ... field 22 is the start time.
    const rest = ['S', '1', ...Array.from({ length: 17 }, () => '0'), String(start)];
    writeFileSync(join(root, String(pid), 'stat'), `${pid} (${comm}) ${rest.join(' ')}`);
  }
  mkdirSync(join(root, 'self'));
  return root;
}

test('a background session\'s start lists the terminals\' claude too', () => {
  const api = load();
  const root = fakeProc([[100, 'claude', 5], [300, '2.1.328', 7], [301, '2.1.328', 7], [400, 'node', 9], [500, 'bash', 9]]);
  const agent = api.agentProcess([{ name: 'MainThread', pid: 1 }, { name: '2.1.328', pid: 300, start: '7' }]);
  assert.equal(agent.name, '2.1.328');
  assert.deepEqual(api.liveProcs(agent.name, root).sort(), ['100:5', '300:7', '301:7']);
  // A terminal's start lists the background ones as well.
  assert.deepEqual(api.liveProcs('claude', root).sort(), ['100:5', '300:7', '301:7']);
  // An agent of another name (an npm claude run as node) is still listed.
  assert.deepEqual(api.liveProcs('node', root).sort(), ['100:5', '300:7', '301:7', '400:9']);
  assert.equal(api.liveProcs('claude', join(root, 'missing')), undefined, 'no /proc: no list');
});

test('the session kind is forwarded only as a plain short word', () => {
  const api = load();
  assert.equal(api.sessionKind({ CLAUDE_CODE_SESSION_KIND: 'bg' }), 'bg');
  assert.equal(api.sessionKind({}), undefined);
  assert.equal(api.sessionKind({ CLAUDE_CODE_SESSION_KIND: 'x'.repeat(30) }), undefined);
  assert.equal(api.sessionKind({ CLAUDE_CODE_SESSION_KIND: 'bg; rm' }), undefined);
  assert.ok(api.claudeLike('2.1.328') && api.claudeLike('claude') && !api.claudeLike('node') && !api.claudeLike('2'));
});

test('hook v6 says which attach started the agent and the name its session goes by; v7 cuts a StopFailure', () => {
  const src6 = readFileSync(new URL('../../assets/status-hook.js', import.meta.url), 'utf8');
  const ident = src6.slice(src6.indexOf('// BEGIN ident'), src6.indexOf('// END ident'));
  const ctx = vm.createContext({ require, fs: require('fs'), process: { env: {} } });
  vm.runInContext(`${ident}\n globalThis.api = { attachOf, agentSessionName, stopFailureFields };`, ctx);
  const { attachOf, agentSessionName, stopFailureFields } = ctx.api;
  const limit = stopFailureFields({ error: 'rate_limit', last_assistant_message: "You've hit your 5-hour limit \u00b7 resets 2pm" });
  assert.equal(limit.error, 'rate_limit');
  assert.equal(limit.last_assistant_message, "You've hit your 5-hour limit \u00b7 resets 2pm");
  assert.equal(limit.error_details, undefined, 'absent stays absent');
  const odd = stopFailureFields({ error: 'Rate Limit; rm -rf', error_details: 'x'.repeat(5000), last_assistant_message: 42 });
  assert.equal(odd.error, 'unknown', 'a short lower-case word only');
  assert.equal(odd.error_details.length, 300, 'cut like an api_error item');
  assert.equal(odd.last_assistant_message, undefined, 'text only');
  assert.equal(attachOf({ SBXW_ATTACH: '0a1b2c' }), '0a1b2c');
  assert.equal(attachOf({ SBXW_ATTACH: '0a1b; rm' }), '', 'hex only');
  assert.equal(attachOf({}), '');
  const cfg = tempDir('sbxw-sessions-test-');
  mkdirSync(join(cfg, 'sessions'));
  writeFileSync(join(cfg, 'sessions', '909.json'), JSON.stringify({ pid: 909, sessionId: 'x', name: ' sbxw-4a ' }));
  writeFileSync(join(cfg, 'sessions', '910.json'), JSON.stringify({ pid: 910, name: 'two\nlines' }));
  assert.equal(agentSessionName(909, cfg), 'sbxw-4a', 'the name only, trimmed');
  assert.equal(agentSessionName(910, cfg), '', 'a control character: no name');
  assert.equal(agentSessionName(911, cfg), '', 'no entry: no name');
});
