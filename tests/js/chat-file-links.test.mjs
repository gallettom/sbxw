// File paths in an agent's reply (assets/js/chat-core.js): detection, the
// markup it produces for hostile text, and what a press calls.
// Run: node --test tests/js/*.test.mjs
import { test } from 'node:test';
import { growth } from './growth.mjs';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import vm from 'node:vm';

const src = readFileSync(new URL('../../assets/js/chat-core.js', import.meta.url), 'utf8');
const ctx = {};
vm.runInNewContext(`${src}\nthis.p = chatFilePath; this.md = chatMarkdown; this.wire = chatWireFiles;`, ctx);
const { p: filePath, md, wire } = ctx;
const render = (text) => { const files = { paths: [] }; return { html: md(text, files), files }; };
const linked = (text) => render(text).files.paths.map((f) => f.path);

// The table the desktop terminal's tests read too (desktop/src/terminal/filelink.rs).
const cases = JSON.parse(readFileSync(new URL('./file-link-cases.json', import.meta.url), 'utf8'));

test('the shared table links what it says and nothing else', () => {
  for (const [text, want] of cases.links) {
    assert.deepEqual(linked(text), want, text);
    for (const w of want) assert.equal(filePath(w).folder, w.endsWith('/'), w);
  }
  for (const t of [...cases.plain, 'a/' + 'b'.repeat(4000) + '.md', '/a/' + 'b'.repeat(400) + '/']) {
    assert.equal(filePath(t), null, t.slice(0, 40));
    assert.deepEqual(linked(t), [], t.slice(0, 40));
  }
  assert.equal(filePath('src/main.rs:42:7').line, 42);
  assert.equal(filePath('~/dev/sbxw/Makefile:12').line, 12);
  assert.deepEqual(linked('```\na/b.md\nc/d.md\n/tmp/x/\n```'), []);
  assert.deepEqual(linked('[a/b.md](https://x.com/a/b.md)'), []);
  assert.deepEqual(linked('[/tmp/x/](https://x.com/a/b/)'), []);
  assert.deepEqual(linked('`cat a/b.md`'), []);
  assert.deepEqual(linked('`/tmp/sbxw-chat/test/graph-lookup/`'), ['/tmp/sbxw-chat/test/graph-lookup/']);
});

test('a folder link hands its path, trailing slash and all, to the opener', () => {
  const { files } = render('In /tmp/sbxw-chat/test/graph-lookup/, run it');
  const calls = [];
  const bt = { dataset: { file: '0' }, h: null, addEventListener(_, f) { this.h = f; } };
  wire({ querySelectorAll: () => [bt] }, files, 'box', (...a) => calls.push(a));
  bt.h();
  assert.deepEqual(calls, [['box', '/tmp/sbxw-chat/test/graph-lookup/']]);
});

test('hostile text yields text or one inert button; fences, code spans and links render as they always did', () => {
  const hostile = ['<img src=x onerror=alert(1)> a/b.md', '`a/b.md"><script>`', 'a/"b.md', "a/'b.md", 'a/<b>.md',
    'x\na/b.md\ny', 'javascript:alert(1)//a/b.md', 'a/b c.md', 'a/b.md?x=<svg>', '`a/b`.md'];
  for (const t of hostile) {
    const { html } = render(t);
    const tags = [...html.matchAll(/<\/?([a-z0-9]+)([^>]*)>/gi)];
    for (const [whole, tag, attrs] of tags) {
      if (whole.startsWith('</')) continue;
      assert.ok(['p', 'br', 'code', 'button'].includes(tag.toLowerCase()), `${tag} in ${html}`);
      if (tag === 'button') assert.match(attrs, /^ type="button" class="chat-file" data-file="\d+"$/);
      else assert.equal(attrs, '', html);
    }
    assert.ok(!/href|onerror|<script|<img/i.test(html.replace(/&lt;[^]*?&gt;/g, '')), html);
  }
  const { html } = render('<b>a/b.md</b>');
  assert.match(html, /&lt;b&gt;/);
  // Fences, code spans and links render exactly as before their scans were
  // made linear (chatFences, chatLinks): today's output, row by row.
  const exact = [
    ["```js\nlet a = 1;\n```\nafter", "<pre><code>let a = 1;</code></pre><p>after</p>"],
    ["```\nno language\n```", "<pre><code>no language</code></pre>"],
    ["before\n```py\nx\n```\nbetween\n```\ny\n```", "<p>before</p><pre><code>x</code></pre><p>between</p><pre><code>y</code></pre>"],
    ["```js\nnever closed", "<p>```js<br>never closed</p>"],
    ["``` no newline ```", "<p>``<code> no newline </code>``</p>"],
    ["two ``` fences ``` on one line\n```\nreal\n```", "<p>two </p><pre><code></code></pre><p>real<br>```</p>"],
    ["inline `a ``b`` c` and `x` and ``y``", "<p>inline <code>a </code><code>b</code><code> c</code> and <code>x</code> and `<code>y</code>`</p>"],
    ["`[x](https://a.org)` and `**b**`", "<p><code>[x](https://a.org)</code> and <code>**b**</code></p>"],
    ["[a [b](https://x.org)", "<p><a href=\"https://x.org\" target=\"_blank\" rel=\"noopener noreferrer\">a [b</a></p>"],
    ["[[a]](https://x.org)", "<p>[[a]](https://x.org)</p>"],
    ["[a](https://x.org", "<p>[a](https://x.org</p>"],
    ["[a](https://x.org) [b](http://y.org/p?q=1) tail", "<p><a href=\"https://x.org\" target=\"_blank\" rel=\"noopener noreferrer\">a</a> <a href=\"http://y.org/p?q=1\" target=\"_blank\" rel=\"noopener noreferrer\">b</a> tail</p>"],
    ["[a]](https://x.org)", "<p>[a]](https://x.org)</p>"],
    ["[a](https://x.org/(b))", "<p><a href=\"https://x.org/(b\" target=\"_blank\" rel=\"noopener noreferrer\">a</a>)</p>"],
    ["[a](ftp://x.org)", "<p>[a](ftp://x.org)</p>"],
    ["[a\nb](https://x.org)", "<p>[a<br>b](https://x.org)</p>"],
    ["[`a/b.md`](https://x.org)", "<p><a href=\"https://x.org\" target=\"_blank\" rel=\"noopener noreferrer\">a/b.md</a></p>"],
    ["[a](https://x.org/`c`)", "<p>[a](https://x.org/<code>c</code>)</p>"],
    ["[a](https://x.org [b](https://y.org)", "<p>[a](https://x.org <a href=\"https://y.org\" target=\"_blank\" rel=\"noopener noreferrer\">b</a></p>"],
    ["[](https://x.org)", "<p>[](https://x.org)</p>"],
  ];
  const bad = exact.filter(([t, want]) => render(t).html !== want).map(([t, want]) => `${JSON.stringify(t)}: ${render(t).html}, want ${want}`);
  assert.deepEqual(bad, [], 'markup changed');
});

// Guards against a quadratic or runaway pass in chatMarkdown on long hostile
// replies: each reply costs about ten times more at ten times the length
// (growth.mjs), and is rendered whole at 20,000 characters.
test('a reply ten times longer costs about ten times more, up to 20,000 characters', () => {
  const texts = {
    words: (n) => 'word '.repeat(n / 5), slashes: (n) => 'a/'.repeat(n / 2), letters: (n) => 'a'.repeat(n),
    stars: (n) => '*'.repeat(n), dots: (n) => 'a.'.repeat(n / 2), sentences: (n) => 'see docs/a.md. '.repeat(Math.round(n / 15)),
    backticks: (n) => '`'.repeat(n), 'open links': (n) => '[x]('.repeat(n / 4), 'path:line': (n) => 'x/y.md:'.repeat(Math.round(n / 7)),
    brackets: (n) => '['.repeat(n), 'open addresses': (n) => '[a](https://x'.repeat(Math.round(n / 13)),
  };
  const bad = [];
  for (const [name, make] of Object.entries(texts)) {
    const r = growth((t) => md(t, { paths: [] }), make, 2000);
    if (!r.ok) bad.push(`${name}: ${r.say}`);
  }
  assert.deepEqual(bad, [], 'cost grew faster than the input');
});

test('the person\'s own text is never linked: chatLine only renders ai through markdown', () => {
  assert.match(src, /if \(cls === 'ai'\) \{[^}]*chatMarkdownInto/);
  assert.match(src, /else \{\s*el\.appendChild\(document\.createTextNode\(text\)\)/);
});

test('a press opens once with the sandbox and the path; nothing on render', () => {
  const { files } = render('at `a/b.md` and c/d.txt');
  const calls = [];
  const btns = files.paths.map((_, i) => {
    const b = { dataset: { file: String(i) }, title: '', handlers: [], addEventListener(e, f) { this.handlers.push(f); } };
    return b;
  });
  const root = { querySelectorAll: (sel) => (assert.equal(sel, 'button.chat-file'), btns) };
  wire(root, files, 'my-box', (...a) => calls.push(a));
  assert.deepEqual(calls, []);
  assert.match(btns[0].title, /a\/b\.md.*my-box/);
  btns[1].handlers[0]();
  assert.deepEqual(calls, [['my-box', 'c/d.txt']]);
});

test('without a files context nothing is linked', () => {
  assert.ok(!md('see a/b.md', undefined).includes('<button'));
});

test('a button only reaches the paths of its own rendering', () => {
  const a = render('first x/a.md');
  const b = render('second y/b.md');
  const calls = [];
  const mk = (files) => { const bt = { dataset: { file: '0' }, h: null, addEventListener(_, f) { this.h = f; } }; wire({ querySelectorAll: () => [bt] }, files, 's', (...x) => calls.push(x)); return bt; };
  const ba = mk(a.files), bb = mk(b.files);
  const again = mk(render('re-rendered z/c.md').files); // a re-render is a new array
  bb.h(); ba.h(); again.h();
  assert.deepEqual(calls, [['s', 'y/b.md'], ['s', 'x/a.md'], ['s', 'z/c.md']]);
});

test('the tooltip carries the full resolved path and the sandbox', () => {
  const { files } = render('`docs/a.md`');
  const bt = { dataset: { file: '0' }, addEventListener() {} };
  wire({ querySelectorAll: () => [bt] }, files, 'box', () => {}, (sb, p) => `/work/${p}`);
  assert.equal(bt.title, "Open /work/docs/a.md in box's Project files");
});

test('dotfiles without an extension stay plain; folders link only by the rule', () => {
  for (const t of ['a/.env', 'a/.gitignore', '~/', './', 'a/Makefile', 'and/or']) assert.equal(filePath(t), null, t);
  for (const t of ['a/dir/', 'src/', '/tmp/x', '~/dev/sbxw']) assert.ok(filePath(t), t);
});
