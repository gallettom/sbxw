// The Agent control of the create dialog (assets/js/create.js) and the word
// on a main pane's tab (assets/js/panes.js), without a browser: each file's
// rules are loaded on their own, between their BEGIN and END markers, and run
// against stand-in elements.
// Run: node --test tests/js/*.test.mjs
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import vm from 'node:vm';

const read = f => readFileSync(new URL(`../../assets/${f}`, import.meta.url), 'utf8');

function load(file, begin, end, names) {
  const src = read(file);
  const a = src.indexOf(begin);
  const b = src.indexOf(end);
  assert.ok(a >= 0 && b > a, `${file}: markers`);
  const ctx = vm.createContext({});
  vm.runInContext(`${src.slice(a, b)}\nglobalThis.api = { ${names.join(', ')} };`, ctx);
  return ctx.api;
}

const create = () => load('js/create.js', '// BEGIN create-agent rules', '// END create-agent rules',
  ['agentList', 'agentOffered', 'agentField', 'applyAgentChoice', 'fillAgentField', 'AGENT_FEATURE_OPTS']);

// The elements the rules touch, as the page has them when the dialog opens.
function page() {
  const els = new Map();
  const el = id => {
    // As index.html has them: the Agent row and the template box start hidden.
    const classes = new Set(id === 'agent-option' || id === 'tpl-force' ? ['hidden'] : []);
    return {
      id, checked: false, textContent: '', value: '', children: [],
      classList: {
        toggle(c, on) { if (on) classes.add(c); else classes.delete(c); },
        contains: c => classes.has(c),
      },
      replaceChildren(...kids) { this.children = kids; },
      set innerHTML(_) { throw new Error(`${id}: the daemon's words are set as text`); },
    };
  };
  return {
    getElementById(id) { if (!els.has(id)) els.set(id, el(id)); return els.get(id); },
    createElement: tag => el(tag),
  };
}

// On screen: neither its own rule (`hidden`) nor the agent's (`agent-off`) took it out.
const shownIn = doc => id => { const c = doc.getElementById(id).classList; return !c.contains('hidden') && !c.contains('agent-off'); };

const HOSTILE = '<img src=x onerror=alert(1)>';
const TWO = { auto: false, agents: [
  { id: 'claude', label: 'Claude Code', unsupported: [] },
  { id: 'codex', label: 'Codex', unsupported: [
    { feature: 'remote_control', reason: 'Remote Control is a Claude Code feature' },
    { feature: 'chrome', reason: HOSTILE },
    { feature: 'threads', reason: 'not built yet' },
    { feature: 'template', reason: 'no template' },
    { feature: 'api_key', reason: 'no key' },
  ] },
] };

test('no agents, or one: no control, nothing disabled, no agent in the request', () => {
  const { agentList, agentField, fillAgentField } = create();
  for (const data of [null, {}, { auto: false }, { agents: 'codex' }, { agents: [] },
    { agents: [{ id: 'claude', label: 'Claude Code', unsupported: [] }] },
    { agents: [{ id: 'codex', label: 'Codex', unsupported: [{ feature: 'chrome', reason: 'no' }] }] },
    { agents: [{ id: 'claude' }, { id: 'claude' }, { label: 'no id' }, null, { id: 7 }] }]) {
    const doc = page();
    const list = agentList(data);
    fillAgentField(doc, list);
    assert.ok(doc.getElementById('agent-option').classList.contains('hidden'), JSON.stringify(data));
    assert.equal(doc.getElementById('inp-agent').children.length, 0);
    for (const id of ['rc-option', 'chrome-option']) assert.equal(shownIn(doc)(id), true);
    assert.equal(agentField(list, ''), undefined);
    assert.equal(agentField(list, 'codex'), undefined, 'a value nobody could pick is not sent');
    // The request as create.js builds it: the key is absent, not empty.
    const body = { name: 'n' };
    const agent = agentField(list, '');
    if (agent) body.agent = agent;
    assert.deepEqual(Object.keys(body), ['name']);
  }
});

test('two agents: the control, the first selected, labels as text', () => {
  const { agentList, fillAgentField } = create();
  const doc = page();
  const list = agentList({ agents: [TWO.agents[0], { id: 'codex', label: HOSTILE, unsupported: [] }] });
  fillAgentField(doc, list);
  const sel = doc.getElementById('inp-agent');
  assert.equal(doc.getElementById('agent-option').classList.contains('hidden'), false);
  assert.deepEqual(sel.children.map(o => [o.value, o.textContent]), [['claude', 'Claude Code'], ['codex', HOSTILE]]);
  assert.equal(sel.value, 'claude');
  assert.equal(shownIn(doc)('rc-option'), true);
});

test('an option the agent does not have is not in the dialog, and is unticked; Claude Code gives it back', () => {
  const { agentList, fillAgentField, applyAgentChoice } = create();
  const doc = page();
  const list = agentList(TWO);
  fillAgentField(doc, list);
  const rc = doc.getElementById('rc-box');
  const chrome = doc.getElementById('chrome-box');
  const shown = shownIn(doc);
  rc.checked = true;
  chrome.checked = true;

  applyAgentChoice(doc, list, 'codex');
  assert.deepEqual([shown('rc-option'), shown('chrome-option')], [false, false]);
  assert.deepEqual([rc.checked, chrome.checked], [false, false], 'nothing is sent for a hidden option');

  applyAgentChoice(doc, list, 'claude');
  assert.deepEqual([shown('rc-option'), shown('chrome-option')], [true, true]);
  assert.deepEqual([rc.checked, chrome.checked], [false, false], 'shown again, and not ticked for the person');

  // One feature only: the other option stays, with its tick.
  const one = agentList({ agents: [TWO.agents[0], { id: 'x', label: 'X', unsupported: [{ feature: 'chrome', reason: 'no' }] }] });
  rc.checked = true;
  applyAgentChoice(doc, one, 'x');
  assert.deepEqual([shown('rc-option'), rc.checked, shown('chrome-option')], [true, true, false]);
});

test('the template box is on screen only when its own rule and the agent both allow it', () => {
  const { agentList, fillAgentField, applyAgentChoice } = create();
  const list = agentList(TWO);
  // What showTemplateForce does to the box: `hidden` off when `template = "auto"` offers it.
  for (const offered of [false, true]) {
    for (const agentFirst of [false, true]) {
      const doc = page();
      const shown = shownIn(doc);
      const opt = doc.getElementById('tpl-force');
      const box = doc.getElementById('tpl-force-box');
      fillAgentField(doc, list);
      const offer = () => { if (offered) opt.classList.toggle('hidden', false); };
      if (!agentFirst) offer();
      box.checked = true;
      applyAgentChoice(doc, list, 'codex');
      if (agentFirst) offer(); // the status answer arrives after the pick
      const why = `offered ${offered}, agent first ${agentFirst}`;
      assert.equal(shown('tpl-force'), false, why);
      assert.equal(box.checked, false, `${why}: unticked, so the request says template "default"`);
      applyAgentChoice(doc, list, 'claude');
      assert.equal(shown('tpl-force'), offered, `${why}: back to its own rule alone`);
      assert.equal(opt.classList.contains('hidden'), !offered, 'the agent never touches the box\'s own class');
    }
  }
  const src = read('js/create.js');
  assert.match(src, /const forced = !tplForce\.classList\.contains\('hidden'\) && !tplForce\.classList\.contains\('agent-off'\) && tplForceBox\.checked;/);
  assert.match(read('app.css'), /\.create-opt\.hidden, \.create-opt\.agent-off \{ display: none; \}/);
});

test('no reason is shown, and the agent\'s rule keeps to its own class', () => {
  const html = read('index.html');
  const css = read('app.css');
  const src = read('js/create.js');
  for (const gone of ['rc-reason', 'chrome-reason', 'create-opt-off', 'create-opt-reason']) {
    for (const [name, text] of [['index.html', html], ['app.css', css], ['create.js', src]]) assert.ok(!text.includes(gone), `${gone} in ${name}`);
  }
  // Between the markers, an option's `hidden` is set for the Agent row alone:
  // every other option is taken out with `agent-off`, beside its own rule.
  const rules = src.slice(src.indexOf('// BEGIN create-agent rules'), src.indexOf('// END create-agent rules'));
  assert.deepEqual([...rules.matchAll(/classList\.toggle\('(\w[\w-]*)'/g)].map(m => m[1]).sort(), ['agent-off', 'hidden']);
  assert.match(rules, /getElementById\('agent-option'\)\.classList\.toggle\('hidden'/);
  // Outside them, nothing shows or hides Remote control or Claude in Chrome.
  for (const id of ['rc-option', 'chrome-option']) assert.equal(src.split(`'${id}'`).length - 1, 1, id);
});

test('the request carries agent whenever the control is shown, Claude Code too', () => {
  const { agentList, agentField } = create();
  const list = agentList(TWO);
  assert.equal(agentField(list, 'codex'), 'codex');
  assert.equal(agentField(list, 'claude'), 'claude', 'else the daemon would take the workspace file\'s agent');
  assert.equal(agentField(list, 'gemini'), undefined, 'only an agent of the list');
  const src = read('js/create.js');
  assert.match(src, /const agent = agentField\(createAgents, pickedAgent\(\)\);/);
  assert.match(src, /if \(agent\) body\.agent = agent;/);
  assert.match(src, /body = \{ name, path, mounts, ports, template, remote_control, chrome, kit_mounts \};/, 'no agent key in the body as built');
});

test('every option an agent can turn off is in the dialog', () => {
  const { AGENT_FEATURE_OPTS } = create();
  const html = read('index.html');
  assert.deepEqual(Object.keys(AGENT_FEATURE_OPTS), ['remote_control', 'chrome', 'template']);
  for (const ids of Object.values(AGENT_FEATURE_OPTS)) for (const id of ids) assert.ok(html.includes(`id="${id}"`), id);
  assert.ok(html.includes('id="agent-option"') && html.includes('id="inp-agent"'));
});

test('the main tab reads the sandbox\'s agent', () => {
  const { mainTabWord } = load('js/panes.js', '// BEGIN main tab word', '// END main tab word', ['mainTabWord']);
  const agents = TWO.agents;
  for (const a of ['claude', '', undefined, null]) assert.equal(mainTabWord(a, agents), 'Claude', String(a));
  assert.equal(mainTabWord('claude', undefined), 'Claude');
  assert.equal(mainTabWord('codex', agents), 'Codex');
  assert.equal(mainTabWord('copilot', agents), 'copilot', 'an agent sbxw does not know: its own name');
  assert.equal(mainTabWord('codex', []), 'codex', 'no list read yet: the name, never a guess');
  assert.equal(mainTabWord(HOSTILE, agents), HOSTILE);
  const src = read('js/panes.js');
  const paint = src.slice(src.indexOf('function paintMainTab('), src.indexOf('function paintMainTabs('));
  assert.match(paint, /\.textContent = /);
  assert.doesNotMatch(paint, /innerHTML/);
});
