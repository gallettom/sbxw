// The video-3d kit's renderer checks a shot file whole before it starts
// anything: what it refuses, in which words, and that a good shot gets past
// the checks. No browser and no FFmpeg here: the checks come first, and the
// good shot is stopped at the missing Chromium on purpose.
// Run: node --test tests/js/*.test.mjs
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { tempDir } from './temp.mjs';

const RENDER = fileURLToPath(new URL('../../assets/video-3d/files/home/agent/.sbxw/video-3d/render.mjs', import.meta.url));

// A .glb with two named nodes and no geometry: all the checks read is names.
function glb(names) {
  let json = JSON.stringify({ asset: { version: '2.0' }, scenes: [{ nodes: names.map((_, i) => i) }], nodes: names.map((name) => ({ name })) });
  while (json.length % 4) json += ' ';
  const head = Buffer.alloc(20);
  head.write('glTF', 0, 'latin1');
  head.writeUInt32LE(2, 4);
  head.writeUInt32LE(20 + json.length, 8);
  head.writeUInt32LE(json.length, 12);
  head.write('JSON', 16, 'latin1');
  return Buffer.concat([head, Buffer.from(json)]);
}

test('video-3d refuses a wrong shot file in one line, before it renders, and lets a good one through', () => {
  const dir = tempDir('sbxw-video-3d-test-');
  writeFileSync(join(dir, 'scene.glb'), glb(['pinion', 'wheel']));
  writeFileSync(join(dir, 'scene.txt'), 'not a model');
  const run = (shot, args = ['still', '--at', '0']) => {
    const file = join(dir, 'shot.json');
    writeFileSync(file, typeof shot === 'string' ? shot : JSON.stringify(shot));
    const [cmd, ...rest] = args;
    // A Chromium that does not exist: nothing is ever launched from a test.
    const r = spawnSync(process.execPath, [RENDER, cmd, file, ...rest], { encoding: 'utf8', env: { ...process.env, VIDEO3D_CHROME: join(dir, 'no-chromium') } });
    return { code: r.status, err: r.stderr.trim(), out: r.stdout };
  };

  const refused = [
    [{ model: 'scene.glb', parts: { pinon: { keys: [] } } }, /shot\.parts\.pinon: the model has no part "pinon" \(it has: pinion, wheel\)/],
    [{ model: 'scene.glb', camera: { keys: [{ t: 0, azimut: 3 }] } }, /shot\.camera\.keys\[0\]\.azimut: unknown key \(known: t, ease, azimuth, elevation, distance, fov, target\)/],
    [{ model: 'scene.glb', colour: '#fff' }, /shot\.colour: unknown key/],
    [{ model: 'scene.glb', duration: 2, camera: { keys: [{ t: 1, azimuth: 3 }, { t: 1, azimuth: 5 }] } }, /shot\.camera\.keys\[1\]\.t: keys must be in time order/],
    [{ model: 'scene.glb', duration: 2, parts: { wheel: { keys: [{ t: 3, rotate: [0, 0, 90] }] } } }, /shot\.parts\.wheel\.keys\[0\]\.t: expected a number >= 0 <= 2/],
    [{ model: 'scene.glb', parts: { wheel: { keys: [{ t: 0, rotate: 90 }] } } }, /shot\.parts\.wheel\.keys\[0\]\.rotate: expected \[x, y, z\]/],
    [{ model: 'scene.glb', parts: { wheel: { pivot: 'axle', keys: [] } } }, /shot\.parts\.wheel\.pivot: the model has no part "axle"/],
    [{ model: 'scene.glb', camera: { azimuth: 10, keys: [] } }, /shot\.camera\.azimuth: give it in camera\.keys/],
    [{ model: 'scene.glb', width: 1281 }, /shot\.width: expected an even whole number/],
    [{ model: 'scene.glb', unit: 'yard' }, /shot\.unit: expected one of m, cm, mm, um, in, ft/],
    [{ model: 'scene.glb', background: 'navy' }, /shot\.background: expected a colour like/],
    [{ model: 'scene.glb', titles: [{ text: 'a', from: 2, to: 1 }] }, /shot\.titles\[0\]\.to: must be later than from/],
    [{ model: 'scene.glb', audio: 'nope.wav' }, /shot\.audio: .*nope\.wav does not exist/],
    [{ model: 'nope.glb' }, /shot\.model: .*nope\.glb does not exist/],
    [{ model: 'scene.txt' }, /scene\.txt: not a \.glb file \(export one with: forma eval --scene/],
    [{}, /shot\.model: expected the path of a \.glb file/],
    ['{ "model": ', /not valid JSON/],
  ];
  for (const [shot, message] of refused) {
    const r = run(shot);
    assert.equal(r.code, 2, `${JSON.stringify(shot)}: ${r.err}`);
    assert.match(r.err, message);
    assert.match(r.err, /^video-3d: /);
    assert.equal(r.err.split('\n').length, 1, `one line: ${r.err}`);
  }

  // The command line is checked the same way.
  assert.match(run({ model: 'scene.glb' }, ['still']).err, /still: give the time with --at <seconds>/);
  assert.match(run({ model: 'scene.glb' }, ['still', '--at', '9']).err, /--at: expected a time between 0 and 6/);
  assert.match(run({ model: 'scene.glb' }, ['render', '--at', '1']).err, /render: unknown option --at \(known: --out, --frames\)/);
  assert.match(run({ model: 'scene.glb' }, ['sheet', '--count', '1']).err, /--count: expected a whole number from 2 to 36/);
  assert.match(run({ model: 'scene.glb' }, ['render', '--out', join(dir, 'x.avi')]).err, /x\.avi: the output is \.mp4, \.webm or \.gif/);

  // Every documented key at once: past the checks, stopped only at the
  // Chromium this test withholds.
  const good = {
    model: 'scene.glb', out: 'film.webm', width: 1080, height: 1920, fps: 24, duration: 4, unit: 'mm',
    background: ['#1b2230', '#0b0e14'], light: 'dramatic', exposure: 1.1, ground: '#202020', ease: 'linear', shadowReach: 2,
    camera: { keys: [{ t: 0, azimuth: 0, elevation: 60, distance: 1, fov: 30, target: [0, 0, 4] }, { t: 4, azimuth: 400, target: 'pinion', ease: 'inOut' }] },
    parts: {
      pinion: { pivot: [0, 0, 4], keys: [{ t: 0, rotate: [0, 0, 0] }, { t: 4, rotate: [0, 0, 360] }] },
      wheel: { pivot: 'wheel', keys: [{ t: 1, move: [0, 0, 0], scale: 1, opacity: 1 }, { t: 3, move: [0, 0, 20], scale: [1, 1, 2], opacity: 0.2, ease: 'out' }] },
    },
    titles: [{ text: '12 : 24\nspur gears', from: 0.5, to: 3.5, x: 0.1, y: 0.1, size: 0.05, color: '#ffffff', align: 'left', weight: 700, font: 'Liberation Serif', fade: 0.2, shadow: false }],
    fade: { in: 0.4, out: 0.4, color: '#000000' },
  };
  for (const args of [['render'], ['still', '--at', '2.5'], ['sheet', '--count', '6']]) {
    const r = run(good, args);
    assert.equal(r.code, 2, r.err);
    assert.match(r.err, /^video-3d: no headless Chromium \(chromium-headless-shell\)\. Install: bash \/home\/agent\/\.local\/bin\/sbxw-install-video-3d$/);
  }
  // A camera that does not move is its properties, without keys.
  assert.match(run({ model: 'scene.glb', camera: { azimuth: 40, elevation: 30 } }).err, /no headless Chromium/);
});
