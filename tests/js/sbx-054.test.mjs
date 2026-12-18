// The sbx 0.54 features' rules in the Mac web UI, without a browser: each
// file's rules are loaded on their own, between their BEGIN and END markers.
// Run: node --test tests/js/*.test.mjs
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import vm from 'node:vm';

function rules(file, tag) {
  const src = readFileSync(new URL(`../../assets/js/${file}`, import.meta.url), 'utf8');
  const a = src.indexOf(`// BEGIN sbx-054 ${tag} rules`);
  const b = src.indexOf(`// END sbx-054 ${tag} rules`);
  assert.ok(a >= 0 && b > a, `${file}: markers`);
  return src.slice(a, b);
}

function load(file, tag, names) {
  const ctx = vm.createContext({});
  vm.runInContext(`${rules(file, tag)}\nglobalThis.api = { ${names.join(', ')} };`, ctx);
  return ctx.api;
}

test('a sandbox-scoped allow never sends global, and a global one says so', () => {
  const { deniedAllow } = load('create.js', 'denied', ['deniedAllow', 'deniedHeadline']);
  const here = deniedAllow({ sandbox: 'web', allow_scope: 'sandbox' }, 'registry.npmjs.org');
  assert.equal(here.label, 'Allow for this sandbox');
  assert.deepEqual(JSON.parse(JSON.stringify(here.body)), { resources: 'registry.npmjs.org', decision: 'allow' });
  assert.ok(!('global' in here.body), 'the sandbox button never carries global');
  assert.equal(here.line, '');

  for (const scope of ['global', undefined, 'other']) {
    const all = deniedAllow({ sandbox: 'web', allow_scope: scope }, 'github.com');
    assert.equal(all.label, 'Allow for all sandboxes', String(scope));
    assert.equal(all.body.global, true);
    assert.match(all.line, /every sandbox/);
    assert.match(all.confirm, /EVERY sandbox/);
    assert.notEqual(all.label, 'Allow for this sandbox');
  }
});

test('the denied headline names the step and where the hosts came from', () => {
  const { deniedHeadline } = load('create.js', 'denied', ['deniedHeadline']);
  assert.equal(deniedHeadline({ step: 'kits', kit: 'k8s', source: 'sbx' }), 'sbx refused these hosts while installing kit k8s:');
  assert.equal(deniedHeadline({ step: 'create', kit: null, source: 'policy_log' }), 'sbx refused these hosts while creating the sandbox (from the policy log):');
});

test('the publish result line says the port and why it is not automatic', () => {
  const { publishResultLine, policyWhyTarget } = load('ports.js', 'ports', ['publishResultLine', 'policyWhyTarget']);
  assert.equal(publishResultLine({ sandbox_port: 3000, host_ip: '127.0.0.1', host_port: 49153, assigned: true, note: null }),
    'Published sandbox port 3000 on 127.0.0.1:49153 (picked by sbx)');
  assert.equal(publishResultLine({ sandbox_port: 3000, host_ip: '127.0.0.1', host_port: 3000, assigned: false, note: 'automatic host port needs sbx 0.54: published on the sandbox port' }),
    'Published sandbox port 3000 on 127.0.0.1:3000. automatic host port needs sbx 0.54: published on the sandbox port');
  assert.match(publishResultLine({ sandbox_port: 80, host_ip: '127.0.0.1', host_port: 8080, forwarded_port: 51000 }), /reached here on port 51000/);
  assert.equal(publishResultLine({ ok: true }), 'Published');

  const { publishRefusal } = load('ports.js', 'ports', ['publishRefusal']);
  assert.match(publishRefusal('127.0.0.2', undefined), /only on the loopback address 127\.0\.0\.1: name the host port/);
  assert.match(publishRefusal('0.0.0.0', 0), /name the host port/);
  for (const [ip, hp] of [[undefined, undefined], ['', undefined], ['127.0.0.1', undefined], [' 127.0.0.1 ', undefined], ['127.0.0.2', 4200]]) {
    assert.equal(publishRefusal(ip, hp), null, `${ip} ${hp}`);
  }

  assert.equal(policyWhyTarget(' PyPI.org:443 '), 'pypi.org:443');
  assert.equal(policyWhyTarget('github.com'), 'github.com');
  for (const bad of ['', '*.github.com', 'https://a.com/x', 'a.com;rm', 'localhost', '-x.com', '<b>.com']) {
    assert.equal(policyWhyTarget(bad), null, bad);
  }
});

test('the MCP line is sbx\'s words or plainly unknown', () => {
  const { mcpModeLine } = load('mcp.js', 'mcp', ['mcpModeLine']);
  assert.equal(mcpModeLine('web', { ok: true, supported: true, mode: 'dynamic', servers: ['github', 'notion'] }), 'web: MCP mode dynamic; connected: github, notion');
  assert.equal(mcpModeLine('web', { ok: true, supported: true, mode: 'weird', servers: [] }), 'web: MCP mode unknown; connected: none');
  assert.equal(mcpModeLine('web', { ok: true, supported: false, mode: 'unknown', servers: [], note: 'needs sbx 0.54' }), 'web: MCP mode and connected servers needs sbx 0.54');
  assert.match(mcpModeLine('web', { ok: false, error: 'boom' }), /not read \(boom\)/);
});

test('the Folders dialog shows each folder\'s mode and sends the folder as typed', () => {
  const { folderRow, folderAddBody, folderRmBody } = load('folders.js', 'folders', ['folderRow', 'folderAddBody', 'folderRmBody']);
  const plain = v => JSON.parse(JSON.stringify(v));
  assert.deepEqual(plain(folderRow({ path: '/proj/app', readonly: false, origin: 'workspace' })),
    { path: '/proj/app', inside: '', mode: 'RW', modeWords: 'The agent may change it', origin: 'workspace', removable: false });
  assert.deepEqual(plain(folderRow({ path: '/data', target: '/workspace/data', readonly: true, origin: 'added' })),
    { path: '/data', inside: 'at /workspace/data', mode: 'RO', modeWords: 'The agent can only read it', origin: 'added', removable: true });
  const created = folderRow({ path: '/proj/docs', readonly: true, origin: 'created' });
  assert.deepEqual([created.origin, created.removable], ['at creation', false], 'a creation folder stays');
  // Read-only unless switched off; no target when none is typed.
  assert.deepEqual(plain(folderAddBody(' /data ', '  ', undefined)), { path: '/data', readonly: true });
  assert.deepEqual(plain(folderAddBody('/data', ' /workspace/data ', false)), { path: '/data', readonly: false, target: '/workspace/data' });
  // Removed with the target it was mounted at, which `sbx umount` needs back.
  assert.deepEqual(plain(folderRmBody({ path: '/data', target: '/workspace/data', readonly: true })), { path: '/data', target: '/workspace/data' });
  assert.deepEqual(plain(folderRmBody({ path: '/data', readonly: true })), { path: '/data' });
});

// ── sbx 0.56 and 0.57: volumes, "Recreate with kits", unusable sandboxes ──
// The same loading, on the `sbx-057` markers, with the page's own escHtml and
// what a sandbox row reads from the rest of the page stubbed.
function load057(file, tag, names) {
  const read = f => readFileSync(new URL(`../../assets/js/${f}`, import.meta.url), 'utf8');
  const src = read(file);
  const a = src.indexOf(`// BEGIN sbx-057 ${tag} rules`);
  const b = src.indexOf(`// END sbx-057 ${tag} rules`);
  assert.ok(a >= 0 && b > a, `${file}: markers`);
  const util = read('util.js');
  const esc = util.slice(util.indexOf('function escHtml'), util.indexOf('}', util.indexOf('}[c]));') + 7) + 1);
  const ctx = vm.createContext({});
  vm.runInContext(`${esc}
    const panes = [], paneCount = 1, focusedPane = 0, readySandboxes = new Set();
    const sandboxUnreachable = s => s.unreachable_since ? 'host down' : null;
    const focusHighlight = () => ({ row: null });
    const codemapRun = () => null, timeAgo = () => '', sidebarByHost = () => false, dotClass = () => '';
    ${src.slice(a, b)}
    globalThis.api = { ${names.join(', ')} };`, ctx);
  return ctx.api;
}
const HOSTILE = '<img src=x onerror=alert(1)>"\'&';
const noMarkup = (html, what) => {
  assert.ok(!html.includes('<img'), `${what}: no element from data`);
  assert.ok(html.includes('&lt;img src=x onerror=alert(1)&gt;&quot;&#39;&amp;'), `${what}: drawn as text`);
};
const plain057 = v => JSON.parse(JSON.stringify(v));

test('the volumes list: Remove for a removed sandbox only, a quiet line for an existing one', () => {
  const { volumesView, volumesRowHtml, volumesRemovable } = load057('templates.js', 'volumes', ['volumesView', 'volumesRowHtml', 'volumesRemovable']);
  const view = volumesView({ ok: true, supported: true, why: '', sandboxes: [
    { sandbox: 'gone', exists: false, declared: ['/var/lib/db'], volumes: ['sandbox-volume-01', 'sandbox-volume-02'] },
    { sandbox: 'web', exists: true, declared: ['/data'], volumes: ['sandbox-volume-03'] },
    { sandbox: 'empty', exists: true, declared: [], volumes: [] },
    { sandbox: 'broken', exists: false, declared: [], volumes: [], error: 'sbx: volume ls failed' },
    { sandbox: 'unsure', declared: [], volumes: ['sandbox-volume-04'] },
  ] });
  assert.equal(view.kind, 'list');
  assert.deepEqual(view.rows.map(r => r.sandbox), ['gone', 'web', 'broken', 'unsure'], 'a name with nothing is not drawn');
  const [gone, web, broken, unsure] = view.rows.map(volumesRowHtml);

  assert.match(gone, /sandbox removed/);
  assert.match(gone, /<button class="tpl-rm vol-rm" data-sandbox="gone"/);
  for (const t of ['/var/lib/db', 'sandbox-volume-01', 'sandbox-volume-02']) assert.ok(gone.includes(t), t);
  assert.ok(!gone.includes('kept if this sandbox is removed'));

  assert.match(web, /sandbox exists/);
  assert.ok(!web.includes('<button'), 'no Remove control at all for an existing sandbox');
  assert.match(web, /Its volumes are kept if this sandbox is removed\./);
  for (const t of ['/data', 'sandbox-volume-03']) assert.ok(web.includes(t), t);

  // sbx's words when one name could not be listed: a line, and no Remove.
  assert.match(broken, /Could not list its volumes: sbx: volume ls failed/);
  assert.ok(!broken.includes('<button'));
  // `exists` missing is not "gone".
  assert.equal(volumesRemovable(view.rows[3]), false);
  assert.ok(!unsure.includes('<button'));
});

test('the volumes block: the daemon\'s sentence when unsupported, nothing when there is no volume', () => {
  const { volumesView } = load057('templates.js', 'volumes', ['volumesView']);
  assert.deepEqual(plain057(volumesView({ ok: true, supported: false, why: 'Volumes need sbx 0.56 or newer.', sandboxes: [{ sandbox: 'a', exists: false, declared: [], volumes: ['v'] }] })),
    { kind: 'note', text: 'Volumes need sbx 0.56 or newer.' }, 'the sentence, no list');
  assert.equal(volumesView({ ok: true, supported: false }).kind, 'note');
  assert.deepEqual(plain057(volumesView({ ok: true, supported: true, why: '', sandboxes: [] })), { kind: 'hidden' });
  assert.deepEqual(plain057(volumesView({ supported: true, sandboxes: [{ sandbox: 'a', exists: true, declared: [], volumes: [] }] })), { kind: 'hidden' });
  assert.deepEqual(plain057(volumesView({ ok: false, error: 'boom' })), { kind: 'note', text: 'Could not list volumes: boom' });
  assert.equal(volumesView(null).kind, 'note');
});

test('removing volumes: the confirmation names the sandbox and every volume, and the body is theirs', () => {
  const { volumesView, volumesRmConfirm, volumesRmBodies, volumesRmResult } = load057('templates.js', 'volumes',
    ['volumesView', 'volumesRmConfirm', 'volumesRmBodies', 'volumesRmResult']);
  const [row] = volumesView({ supported: true, sandboxes: [{ sandbox: 'gone', exists: false, declared: ['/db'], volumes: ['vol-a', 'vol-b'] }] }).rows;
  assert.equal(volumesRmConfirm(row),
    'Remove the 2 volumes kept for the removed sandbox “gone”?\n\n  vol-a\n  vol-b\n\nThe data is deleted and cannot be recovered.');
  assert.deepEqual(plain057(volumesRmBodies(row)), [{ sandbox: 'gone', names: ['vol-a', 'vol-b'] }]);
  const [one] = volumesView({ supported: true, sandboxes: [{ sandbox: 'x', exists: false, volumes: ['only'] }] }).rows;
  assert.match(volumesRmConfirm(one), /^Remove the volume kept for the removed sandbox “x”\?\n\n  only\n\nThe data is deleted and cannot be recovered\.$/);

  // 50 names at most per call.
  const many = { sandbox: 'big', gone: true, volumes: Array.from({ length: 120 }, (_, i) => `v${i}`) };
  const bodies = plain057(volumesRmBodies(many));
  assert.deepEqual(bodies.map(b => b.names.length), [50, 50, 20]);
  assert.deepEqual(bodies.flatMap(b => b.names), many.volumes);
  assert.ok(bodies.every(b => b.sandbox === 'big'));

  // The route removed fewer than asked: said, by name.
  assert.deepEqual(plain057(volumesRmResult(row, ['vol-a', 'vol-b'])), { ok: true, text: 'Removed the volumes of gone' });
  assert.deepEqual(plain057(volumesRmResult(row, ['vol-a'])), { ok: false, text: 'Still there for gone: vol-b' });
  assert.equal(volumesRmResult(row, undefined).text, 'Still there for gone: vol-a, vol-b');
});

test('Recreate with kits: a control on a row with pending kits, none for a chat', () => {
  const { sandboxItemHtml, kitsPending } = load057('sandboxes.js', 'rows', ['sandboxItemHtml', 'kitsPending']);
  const base = { name: 'web', status: 'running' };
  const row = sandboxItemHtml({ ...base, kits_pending: ['k8s', 'rust'] }, null);
  assert.match(row, /data-action="recreate-kits" data-name="web" title="Recreate with kits: k8s, rust are in its configuration and not applied" aria-label="Recreate with kits"/);
  assert.match(sandboxItemHtml({ ...base, status: 'stopped', kits_pending: ['k8s'] }, null), /data-action="recreate-kits"/, 'stopped too');
  for (const s of [base, { ...base, kits_pending: [] }, { ...base, kits_pending: 'k8s' }, { ...base, chat: true, kits_pending: ['k8s'] }]) {
    assert.ok(!sandboxItemHtml(s, null).includes('recreate-kits'), JSON.stringify(s));
  }
  assert.deepEqual(plain057(kitsPending({ kits_pending: ['a', '', 3, 'b'] })), ['a', 'b']);
  // The older button is as it was, with or without the new one beside it.
  const old = sandboxItemHtml({ ...base, old_sbx: true, kits_pending: ['k8s'] }, null);
  assert.match(old, /class="icon-btn recreate-btn" data-action="recreate" data-name="web" title="Recreate with this sbx">⟲<\/button>/);
  assert.match(old, /data-action="recreate-kits"/);
  assert.ok(!sandboxItemHtml({ ...base, old_sbx: true }, null).includes('recreate-kits'));
});

test('the recreate dialog: the kits, what is lost, and the body with and without a snapshot', () => {
  const { recreateKitsDialogHtml, recreateKitsBody, recreateKitsRefusal, recreateLoss, recreateCanSnapshot, recreateDoneText } = load057('sandboxes.js', 'rows',
    ['recreateKitsDialogHtml', 'recreateKitsBody', 'recreateKitsRefusal', 'recreateLoss', 'recreateCanSnapshot', 'recreateDoneText']);
  const html = recreateKitsDialogHtml('web', ['k8s', 'rust'], recreateLoss(), true);
  assert.match(html, /<li><bdi>k8s<\/bdi><\/li>\s*<li><bdi>rust<\/bdi><\/li>/);
  assert.match(html, /Kits your configuration names that are not in this sandbox, as of its last bring-up\./);
  assert.match(html, /Everything else inside the sandbox is lost: installed packages, files outside the workspace and the mounted folders/);
  assert.match(html, /nothing is restored from it\./);
  assert.match(html, /Save a template first/);
  assert.match(html, /data-field="tag"/);
  assert.match(html, /data-answer="yes">Recreate</);

  assert.deepEqual(plain057(recreateKitsBody(false, 'ignored:1')), {}, 'no snapshot: an empty body');
  assert.deepEqual(plain057(recreateKitsBody(true, ' me/web:before ')), { snapshot: 'me/web:before' });
  assert.equal(recreateKitsRefusal(false, ''), null);
  assert.equal(recreateKitsRefusal(true, 'me/web:1'), null);
  assert.match(recreateKitsRefusal(true, '  '), /Give the template a tag/);

  // sbx saves no template of a Codex sandbox: the option is not drawn.
  assert.equal(recreateCanSnapshot({ agent: 'codex' }), false);
  assert.equal(recreateCanSnapshot({ agent: 'claude' }), true);
  assert.equal(recreateCanSnapshot({}), true);
  const codex = recreateKitsDialogHtml('cx', ['k8s'], recreateLoss(), false);
  assert.ok(!codex.includes('Save a template first') && !codex.includes('data-field="tag"') && !codex.includes('data-field="save"'));

  assert.equal(recreateDoneText('web', { ok: true, warnings: [] }), '“web” recreated with its kits');
  assert.equal(recreateDoneText('web', { ok: true, warnings: ['kit rust: slow', 'port 80 not restored'], snapshot: 'me/web:1' }),
    '“web” recreated with its kits, template me/web:1 saved: ⚠ kit rust: slow; port 80 not restored');
});

test('an unusable row: the daemon\'s sentence, Save as template and Remove, nothing else', () => {
  const { sandboxItemHtml, saveTemplateBody, saveTemplateDialogHtml } = load057('sandboxes.js', 'rows', ['sandboxItemHtml', 'saveTemplateBody', 'saveTemplateDialogHtml']);
  const html = sandboxItemHtml({
    name: 'old', status: 'running', unusable: true, unusable_why: 'sbx cannot use this sandbox: its image is gone.',
    old_sbx: true, kits_pending: ['k8s'], kits_waiting: 2, approvals: 1,
  }, null);
  assert.match(html, /<p class="sbx-unusable-why">sbx cannot use this sandbox: its image is gone\.<\/p>/);
  const actions = [...html.matchAll(/data-action="([^"]+)"/g)].map(m => m[1]);
  assert.deepEqual(actions, ['save-template', 'rm'], 'two controls only');
  assert.equal([...html.matchAll(/<button/g)].length, 2);
  assert.match(html, />Save as template<\/button>/);
  assert.match(html, />Remove<\/button>/);
  assert.match(sandboxItemHtml({ name: 'x', status: 'stopped', unusable: true }, null), /sbx lists this sandbox as unusable\./);
  // Without the flag the row is the usual one.
  assert.ok(sandboxItemHtml({ name: 'ok', status: 'stopped' }, null).includes('data-action="connect"'));

  assert.deepEqual(plain057(saveTemplateBody('old', ' me/old:rescue ')), { sandbox: 'old', tag: 'me/old:rescue' });
  assert.match(saveTemplateDialogHtml('old'), /data-field="error"/, 'the daemon\'s refusal has a place in the dialog');
});

test('hostile names, paths and sentences from the daemon stay text', () => {
  const v = load057('templates.js', 'volumes', ['volumesView', 'volumesRowHtml']);
  const view = v.volumesView({ supported: true, sandboxes: [
    { sandbox: HOSTILE, exists: false, declared: [HOSTILE], volumes: [HOSTILE] },
    { sandbox: 'e', exists: false, declared: [], volumes: [], error: HOSTILE },
  ] });
  for (const row of view.rows) noMarkup(v.volumesRowHtml(row), 'volumes row');
  // The unsupported sentence is returned as text and set with textContent.
  assert.equal(v.volumesView({ supported: false, why: HOSTILE }).text, HOSTILE);
  assert.match(readFileSync(new URL('../../assets/js/templates.js', import.meta.url), 'utf8'),
    /volumesList\.firstChild\.textContent = view\.text;/);

  const r = load057('sandboxes.js', 'rows', ['sandboxItemHtml', 'recreateKitsDialogHtml', 'saveTemplateDialogHtml']);
  noMarkup(r.sandboxItemHtml({ name: HOSTILE, status: 'running', kits_pending: [HOSTILE] }, null), 'row with pending kits');
  noMarkup(r.sandboxItemHtml({ name: HOSTILE, status: 'running', unusable: true, unusable_why: HOSTILE }, null), 'unusable row');
  noMarkup(r.recreateKitsDialogHtml(HOSTILE, [HOSTILE], HOSTILE, true), 'recreate dialog');
  noMarkup(r.saveTemplateDialogHtml(HOSTILE), 'save dialog');
  // Refusals and errors in the two dialogs are set as text, never as markup.
  const src = readFileSync(new URL('../../assets/js/sandboxes.js', import.meta.url), 'utf8');
  const dialogs = src.slice(src.indexOf('function scriptDialog'), src.indexOf('async function loadSandboxes'));
  assert.equal([...dialogs.matchAll(/innerHTML/g)].length, 1, 'only the dialog\'s own markup');
  assert.ok([...dialogs.matchAll(/error\.textContent = /g)].length >= 4);
});
