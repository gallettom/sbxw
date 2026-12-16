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

// ── The pane of a sandbox, by the agent its row names ──
const paneRules = () => load('js/panes.js', '// BEGIN pane agent rules', '// END pane agent rules',
  ['mainTabWord', 'agentMark', 'agentOff', 'paintAgentTab', 'applyAgentOff', 'paneMenuHasRemote', 'AGENT_MARKS']);

// A pane's bar as createPane builds it: the main tab (mark and word), the
// Thread tab, Bash, Team mode and Sessions. `innerHTML` is recorded, so a
// test can say what was set as HTML and what as text.
function bar() {
  const el = () => {
    const classes = new Set();
    const attrs = {};
    let text = '';
    let html = null;
    return {
      dataset: {}, title: '',
      classList: { toggle(c, on) { if (on) classes.add(c); else classes.delete(c); }, contains: c => classes.has(c) },
      setAttribute(k, v) { attrs[k] = v; }, getAttribute: k => attrs[k],
      get textContent() { return text; }, set textContent(v) { text = v; html = null; },
      get innerHTML() { return html; }, set innerHTML(v) { html = v; text = ''; },
    };
  };
  const mark = el();
  mark.textContent = '✦';
  const word = el();
  word.textContent = ' Claude';
  const tab = el();
  tab.querySelector = q => (q === '.main-tab-mark' ? mark : q === '.main-tab-word' ? word : null);
  return { tab, mark, word, threadTab: el(), bash: el(), lead: el(), sessions: el() };
}
// accounts.js's accountMarkSvg, standing in: its own drawing for a mark it has.
const svgOf = mark => (['claude', 'openai'].includes(mark) ? `<svg data-mark="${mark}"></svg>` : '');
const CODEX_OFF = TWO.agents[1].unsupported.concat([{ feature: 'lead', reason: 'not built yet' }]);
const CLAUDE_ROW = { name: 'a', agent: 'claude', agent_label: 'Claude Code', unsupported: [] };
const CODEX_ROW = { name: 'b', agent: 'codex', agent_label: 'Codex', unsupported: CODEX_OFF };

// The pane as paintMainTab paints it from a row; what is on screen after.
function painted(rules, b, row, thread = null) {
  rules.paintAgentTab(b.tab, row, svgOf);
  const off = rules.agentOff(row);
  rules.applyAgentOff(b, off, thread);
  const on = e => !e.classList.contains('agent-off');
  return {
    word: b.word.textContent, title: b.tab.title, label: b.tab.getAttribute('aria-label'),
    mark: b.mark.innerHTML ?? b.mark.textContent,
    threadTab: on(b.threadTab), sessions: on(b.sessions), lead: on(b.lead), bash: on(b.bash),
    remote: rules.paneMenuHasRemote(off),
  };
}
const TODAY = { word: ' Claude', title: 'Claude', label: 'Claude', mark: '<svg data-mark="claude"></svg>',
  threadTab: true, sessions: true, lead: true, bash: true, remote: true };

test('the main tab reads the sandbox\'s agent', () => {
  const { mainTabWord, agentMark, AGENT_MARKS } = paneRules();
  for (const a of ['claude', '', undefined, null]) {
    assert.equal(mainTabWord(a, 'Codex'), 'Claude', String(a));
    assert.equal(agentMark(a), 'claude', String(a));
  }
  assert.equal(mainTabWord('codex', 'Codex'), 'Codex');
  assert.equal(mainTabWord('codex', undefined), 'codex', 'an older daemon\'s row: the name, never a guess');
  assert.equal(mainTabWord('copilot', ''), 'copilot', 'an agent sbxw does not know, no label: its own name');
  assert.equal(mainTabWord(HOSTILE, HOSTILE), HOSTILE);
  // The mark: a closed table, read by own key only.
  assert.deepEqual({ ...AGENT_MARKS }, { claude: 'claude', codex: 'openai' });
  assert.equal(agentMark('codex'), 'openai');
  for (const a of ['copilot', HOSTILE, 'constructor', '__proto__', 'toString', 'openai', 7]) {
    assert.equal(agentMark(a), a === 7 ? 'claude' : '', String(a));
  }
  // Both marks are drawings the page already ships, in accounts.js.
  const marks = read('js/accounts.js');
  for (const m of Object.values(AGENT_MARKS)) assert.ok(marks.includes(`"${m}": '<`), m);
  const src = read('js/panes.js');
  const paint = src.slice(src.indexOf('function paintMainTab('), src.indexOf('function paintMainTabs('));
  assert.doesNotMatch(paint, /innerHTML/);
  const rules = src.slice(src.indexOf('// BEGIN pane agent rules'), src.indexOf('// END pane agent rules'));
  assert.equal(rules.split('innerHTML').length - 1, 1, 'HTML is set in one place: the mark\'s own drawing');
  assert.match(rules, /if \(svg\) el\.innerHTML = svg;/);
  // The row gives the label: the page asks /api/template/status only when the dialog opens.
  assert.equal(read('js/create.js').split('/api/template/status').length - 1, 2, 'a comment and the dialog\'s read');
  assert.ok(!src.includes('createAgents'));
});

test('a row without the fields, and a Claude Code row, are today\'s pane with Claude\'s mark', () => {
  const rules = paneRules();
  for (const row of [null, undefined, { name: 'a', agent: 'claude' }, { name: 'a' }, CLAUDE_ROW,
    { name: 'a', agent: 'claude', unsupported: 'threads' }, { name: 'a', agent: 'claude', unsupported: [null, 'threads', { feature: 7 }] }]) {
    assert.deepEqual(painted(rules, bar(), row), TODAY, JSON.stringify(row));
  }
  // An older daemon's Codex row: its name, its mark, and every control.
  assert.deepEqual(painted(rules, bar(), { name: 'b', agent: 'codex' }),
    { ...TODAY, word: ' codex', title: 'codex', label: 'codex', mark: '<svg data-mark="openai"></svg>' });
});

test('a Codex pane: OpenAI\'s mark, its word, no Thread, Sessions, Team mode or Remote control; Bash stays', () => {
  const rules = paneRules();
  const b = bar();
  assert.deepEqual(painted(rules, b, CODEX_ROW), { word: ' Codex', title: 'Codex', label: 'Codex',
    mark: '<svg data-mark="openai"></svg>', threadTab: false, sessions: false, lead: false, bash: true, remote: false });
  // One feature only takes one control out.
  const one = f => painted(rules, bar(), { ...CODEX_ROW, unsupported: [{ feature: f, reason: 'no' }] });
  assert.deepEqual([one('threads').threadTab, one('threads').sessions, one('threads').lead, one('threads').remote], [false, false, true, true]);
  assert.deepEqual([one('lead').threadTab, one('lead').lead, one('lead').remote], [true, false, true]);
  assert.deepEqual([one('remote_control').threadTab, one('remote_control').lead, one('remote_control').remote], [true, true, false]);
  assert.deepEqual(one('chrome'), { ...TODAY, word: ' Codex', title: 'Codex', label: 'Codex', mark: '<svg data-mark="openai"></svg>' });
  // The agent's rule never touches a control's own `hidden`.
  for (const e of [b.threadTab, b.sessions, b.lead]) assert.equal(e.hidden, undefined);
});

test('an agent the page has no logo for: the neutral glyph, its words as text', () => {
  const rules = paneRules();
  const b = bar();
  const row = { name: 'c', agent: 'copilot', agent_label: HOSTILE, unsupported: [{ feature: 'threads', reason: HOSTILE }] };
  const got = painted(rules, b, row);
  assert.deepEqual([got.word, got.title, got.label, got.mark], [` ${HOSTILE}`, HOSTILE, HOSTILE, '✦']);
  assert.equal(b.mark.innerHTML, null, 'nothing set as HTML');
  assert.equal(b.word.innerHTML, null);
  assert.deepEqual([got.threadTab, got.sessions, got.lead, got.remote], [false, false, true, true]);
  // An agent named like a mark of the table, or like HTML, draws nothing.
  for (const agent of ['openai', HOSTILE, '__proto__']) {
    const h = bar();
    painted(rules, h, { name: 'c', agent, agent_label: '', unsupported: [] });
    assert.deepEqual([h.mark.innerHTML, h.mark.textContent], [null, '✦'], agent);
  }
  // Without accounts.js every agent has the glyph.
  const n = bar();
  rules.paintAgentTab(n.tab, CODEX_ROW, null);
  assert.deepEqual([n.mark.innerHTML, n.mark.textContent], [null, '✦']);
});

test('a pane going from a Codex sandbox to a Claude Code one gets its controls and mark back', () => {
  const rules = paneRules();
  const b = bar();
  painted(rules, b, CODEX_ROW);
  assert.deepEqual(painted(rules, b, CLAUDE_ROW), TODAY);
  // And through an unknown agent, an empty pane, and back to Codex.
  assert.equal(painted(rules, b, { name: 'c', agent: 'copilot', agent_label: 'Copilot', unsupported: [] }).mark, '✦');
  assert.deepEqual(painted(rules, b, null), TODAY, 'an empty pane');
  assert.equal(painted(rules, b, CODEX_ROW).threadTab, false);
  // A thread's own pane keeps its tab.
  assert.equal(painted(rules, bar(), { ...CLAUDE_ROW, unsupported: [{ feature: 'threads', reason: 'no' }] }, 'fix-a').threadTab, true);
});

test('the pane\'s rules are wired: a class of the agent\'s own, the menu row absent, nothing asked', () => {
  const src = read('js/panes.js');
  const rules = src.slice(src.indexOf('// BEGIN pane agent rules'), src.indexOf('// END pane agent rules'));
  assert.deepEqual([...new Set([...rules.matchAll(/classList\.toggle\('(\w[\w-]*)'/g)].map(m => m[1]))], ['agent-off']);
  assert.doesNotMatch(rules, /\.hidden\b|disabled/);
  assert.match(read('app.css'), /\.pane-bar \.agent-off \{ display: none !important; \}/);
  // Remote control: no menu row, no state asked, no start.
  assert.match(src, /const rcRow = !paneMenuHasRemote\(agentOff\(sandboxRow\(name\)\)\) \? '' : `/);
  const applies = src.slice(src.indexOf('function remoteApplies('), src.indexOf('function applyRemoteButton('));
  assert.match(applies, /&& !sandboxLacks\(pane\.sandbox, 'remote_control'\)/);
  // Threads and Team mode: their doors are shut as well as not shown.
  assert.match(src, /if \(!sandbox \|\| sandboxLacks\(sandbox, 'threads'\)\) return;/);
  assert.match(src, /sandbox === MONITOR_SANDBOX \|\| sandboxLacks\(sandbox, 'threads'\)\) return;/);
  assert.match(src, /if \(!sandbox \|\| pane\.thread \|\| sandboxLacks\(sandbox, 'lead'\)\) return;/);
});

test('a sandbox without threads holds its main session alone in the sidebar, whatever arrives', () => {
  const { threadNames } = load('js/panes.js', '// BEGIN thread names', '// END thread names', ['threadNames']);
  // Two sandboxes on one workspace folder: the daemon lists the same worktrees for both.
  const listed = ['fix-a', 'fix-b'];
  const states = ['test::thread:fix-c', 'sbxw::thread:fix-c', 'test::claude'];
  const panes = [{ sandbox: 'test', thread: 'fix-d' }, { sandbox: 'sbxw', thread: null }];
  assert.deepEqual([...threadNames(false, 'sbxw', listed, states, panes)], ['fix-a', 'fix-b', 'fix-c']);
  assert.deepEqual([...threadNames(false, 'test', listed, states, panes)], ['fix-a', 'fix-b', 'fix-c', 'fix-d']);
  assert.deepEqual([...threadNames(true, 'test', listed, states, panes)], []);
  // Everything the sidebar and the pane show of threads reads that one list.
  const src = read('js/panes.js');
  assert.match(src, /return threadNames\(sandboxLacks\(sandbox, 'threads'\), sandbox,/);
  assert.match(src, /box\.hidden = !knownThreads\(sandbox\)\.length;/, 'no fold, so no count and no row');
  assert.match(src, /const names = knownThreads\(sandbox\);\n  return \[null, /, 'the main session stays');
  const refresh = src.slice(src.indexOf('async function refreshThreadList('), src.indexOf('function refreshThreadListSoon('));
  assert.ok(refresh.indexOf("sandboxLacks(sandbox, 'threads')") < refresh.indexOf('fetch('), 'the threads route is not asked');
  assert.equal(src.split('threadLists.get(sandbox)?.open.keys()').length - 1, 1, 'no second reader of the list');
  // The sidebar's agent word is the row's label when it has one, escaped.
  assert.match(read('js/sandboxes.js'), /escHtml\(typeof s\.agent_label === 'string' && s\.agent_label \? s\.agent_label : s\.agent\)/);
});
