// The page render.mjs opens in a headless Chromium: it loads the model,
// poses the camera and the parts at each time of the job, and posts every
// frame back as a PNG. Nothing here reads a clock: a frame depends only on
// its time, so a render is repeatable and a still is the video's own frame.
//
// Coordinates are the model's as forma writes them, Z up: the glTF scene
// (Y up) is turned once, and every length of the shot is in the shot's unit.
import * as THREE from 'three';
import { GLTFLoader } from 'three/addons/loaders/GLTFLoader.js';
import { RoomEnvironment } from 'three/addons/environments/RoomEnvironment.js';

const post = (path, body, type) => fetch(path, { method: 'POST', body, headers: type ? { 'content-type': type } : {} });
const fail = (e) => post('fail', String((e && e.stack) || e)).catch(() => {});
addEventListener('error', (e) => fail(e.error || e.message));
addEventListener('unhandledrejection', (e) => fail(e.reason));

// Light set-ups. `key` is the sun-like light that casts the shadow, given by
// where it stands (degrees, as the camera's azimuth and elevation).
const LOOKS = {
  studio: { env: 0.75, key: 2.4, az: -40, el: 55, shadow: 0.32, exposure: 1.0 },
  soft: { env: 1.35, key: 0.9, az: -30, el: 65, shadow: 0.16, exposure: 1.0 },
  dramatic: { env: 0.22, key: 4.6, az: -65, el: 32, shadow: 0.5, exposure: 1.05 },
};

const EASE = {
  linear: (u) => u,
  in: (u) => u * u,
  out: (u) => 1 - (1 - u) * (1 - u),
  inOut: (u) => u * u * (3 - 2 * u),
};

const clamp01 = (x) => Math.min(1, Math.max(0, x));
const rad = (deg) => (deg * Math.PI) / 180;

// One property over time, from the keys that give it. Before the first key
// and after the last, the value holds. A key's `ease` shapes the move that
// arrives at it.
function track(keys, prop, fallback, defaultEase, map = (v) => v) {
  const pts = (keys || []).filter((k) => k[prop] !== undefined).map((k) => ({ t: k.t, v: map(k[prop]), ease: k.ease || defaultEase }));
  if (!pts.length) return () => fallback;
  return (t) => {
    if (t <= pts[0].t) return pts[0].v;
    const last = pts[pts.length - 1];
    if (t >= last.t) return last.v;
    let i = 1;
    while (pts[i].t < t) i++;
    const a = pts[i - 1];
    const b = pts[i];
    const u = EASE[b.ease]((t - a.t) / (b.t - a.t));
    return Array.isArray(a.v) ? a.v.map((x, j) => x + (b.v[j] - x) * u) : a.v + (b.v - a.v) * u;
  };
}

async function main() {
  const { shot, times, stamp } = await (await fetch('job.json')).json();
  const W = shot.width;
  const H = shot.height;
  const look = LOOKS[shot.light];

  const out = document.getElementById('out');
  out.width = W;
  out.height = H;
  const ctx = out.getContext('2d');

  // The 3D picture is drawn on a transparent canvas of its own, then laid
  // over the background: the background and the titles stay plain 2D.
  const renderer = new THREE.WebGLRenderer({ antialias: true, alpha: true, preserveDrawingBuffer: true });
  renderer.setPixelRatio(1);
  renderer.setSize(W, H, false);
  renderer.setClearColor(0x000000, 0);
  renderer.toneMapping = THREE.ACESFilmicToneMapping;
  renderer.toneMappingExposure = look.exposure * shot.exposure;
  renderer.shadowMap.enabled = true;

  const scene = new THREE.Scene();
  const pmrem = new THREE.PMREMGenerator(renderer);
  scene.environment = pmrem.fromScene(new RoomEnvironment(), 0.04).texture;
  scene.environmentIntensity = look.env;

  // glTF is Y up; the model's own frame (forma's) is Z up.
  const world = new THREE.Group();
  world.rotation.x = Math.PI / 2;
  scene.add(world);
  const gltf = await new GLTFLoader().loadAsync('model.glb');
  world.add(gltf.scene);
  scene.updateMatrixWorld(true);

  const named = new Map();
  world.traverse((o) => {
    const name = (o.userData && o.userData.name) || o.name;
    if (name && !named.has(name)) named.set(name, o);
    if (o.isMesh) {
      o.castShadow = true;
      o.receiveShadow = true;
    }
  });

  const box = new THREE.Box3().setFromObject(world);
  if (box.isEmpty()) throw new Error('the model has no geometry');
  const center = box.getCenter(new THREE.Vector3());
  const R = Math.max(box.getSize(new THREE.Vector3()).length() / 2, 1e-9);
  const U = shot.unitScale;

  // A point of the shot: [x, y, z] in the shot's unit, or a part's name
  // (the middle of that part at rest).
  const point = (v) => {
    if (typeof v === 'string') return new THREE.Box3().setFromObject(named.get(v)).getCenter(new THREE.Vector3());
    return new THREE.Vector3(v[0] * U, v[1] * U, v[2] * U);
  };

  // ── Light ──────────────────────────────────────────────────────────────
  const dir = (az, el) => new THREE.Vector3(Math.sin(rad(az)) * Math.cos(rad(el)), -Math.cos(rad(az)) * Math.cos(rad(el)), Math.sin(rad(el)));
  const key = new THREE.DirectionalLight(0xffffff, look.key);
  key.position.copy(center).addScaledVector(dir(look.az, look.el), R * 4);
  key.target.position.copy(center);
  key.castShadow = true;
  key.shadow.mapSize.set(2048, 2048);
  const reach = R * shot.shadowReach;
  Object.assign(key.shadow.camera, { left: -reach, right: reach, top: reach, bottom: -reach, near: R * 0.1, far: R * 4 + reach * 2 });
  key.shadow.camera.updateProjectionMatrix();
  key.shadow.bias = -0.0004;
  key.shadow.normalBias = R * 0.004;
  key.shadow.radius = 3;
  scene.add(key, key.target);

  // ── Ground: a floor that shows only the shadow, or a coloured one ──────
  if (shot.ground) {
    const material = typeof shot.ground === 'string'
      ? new THREE.MeshStandardMaterial({ color: shot.ground, roughness: 0.9, metalness: 0 })
      : new THREE.ShadowMaterial({ opacity: look.shadow });
    const ground = new THREE.Mesh(new THREE.PlaneGeometry(R * 200, R * 200), material);
    ground.position.set(center.x, center.y, box.min.z - R * 1e-4);
    ground.receiveShadow = true;
    scene.add(ground);
  }

  // ── Camera ─────────────────────────────────────────────────────────────
  const camera = new THREE.PerspectiveCamera(35, W / H, R * 0.01, R * 400);
  camera.up.set(0, 0, 1);
  const cam = shot.camera;
  const camTrack = {
    azimuth: track(cam.keys, 'azimuth', 30, shot.ease),
    elevation: track(cam.keys, 'elevation', 20, shot.ease),
    distance: track(cam.keys, 'distance', 1.15, shot.ease),
    fov: track(cam.keys, 'fov', 35, shot.ease),
    target: track(cam.keys, 'target', center.toArray(), shot.ease, (v) => point(v).toArray()),
  };
  const poseCamera = (t) => {
    const fov = camTrack.fov(t);
    const vertical = rad(fov);
    const horizontal = 2 * Math.atan(Math.tan(vertical / 2) * (W / H));
    // distance 1: the whole model at rest just fits the frame.
    const fit = R / Math.sin(Math.min(vertical, horizontal) / 2);
    const target = new THREE.Vector3(...camTrack.target(t));
    camera.fov = fov;
    camera.position.copy(target).addScaledVector(dir(camTrack.azimuth(t), camTrack.elevation(t)), fit * camTrack.distance(t));
    camera.lookAt(target);
    camera.updateProjectionMatrix();
  };

  // ── Parts ──────────────────────────────────────────────────────────────
  // A part's motion is written in the model's frame and laid over where it
  // rests: world = move · turn-and-scale about the pivot · rest. Against the
  // parent's rest frame, so a part inside a moving group follows the group.
  const parts = Object.entries(shot.parts).map(([name, spec]) => {
    const node = named.get(name);
    const rest = node.matrixWorld.clone();
    const parentInv = node.parent.matrixWorld.clone().invert();
    const pivot = spec.pivot === undefined ? new THREE.Box3().setFromObject(node).getCenter(new THREE.Vector3()) : point(spec.pivot);
    node.matrixAutoUpdate = false;
    const materials = [];
    node.traverse((o) => {
      if (!o.isMesh) return;
      const own = (Array.isArray(o.material) ? o.material : [o.material]).map((m) => m.clone());
      o.material = Array.isArray(o.material) ? own : own[0];
      for (const m of own) materials.push({ m, opacity: m.opacity, transparent: m.transparent });
    });
    return {
      node, rest, parentInv, pivot, materials,
      move: track(spec.keys, 'move', [0, 0, 0], shot.ease),
      rotate: track(spec.keys, 'rotate', [0, 0, 0], shot.ease),
      scale: track(spec.keys, 'scale', [1, 1, 1], shot.ease, (v) => (Array.isArray(v) ? v : [v, v, v])),
      opacity: track(spec.keys, 'opacity', 1, shot.ease),
    };
  });
  const M = new THREE.Matrix4();
  const T = new THREE.Matrix4();
  const poseParts = (t) => {
    for (const p of parts) {
      const [mx, my, mz] = p.move(t);
      const [rx, ry, rz] = p.rotate(t);
      const [sx, sy, sz] = p.scale(t);
      M.makeTranslation(mx * U + p.pivot.x, my * U + p.pivot.y, mz * U + p.pivot.z);
      // Turned about X, then Y, then Z, each a fixed axis of the model.
      M.multiply(T.makeRotationZ(rad(rz))).multiply(T.makeRotationY(rad(ry))).multiply(T.makeRotationX(rad(rx)));
      M.multiply(T.makeScale(sx, sy, sz));
      M.multiply(T.makeTranslation(-p.pivot.x, -p.pivot.y, -p.pivot.z));
      p.node.matrix.copy(p.parentInv).multiply(M).multiply(p.rest);
      p.node.matrixWorldNeedsUpdate = true;
      const opacity = clamp01(p.opacity(t));
      p.node.visible = opacity > 0.001;
      for (const { m, opacity: base, transparent } of p.materials) {
        m.opacity = base * opacity;
        m.transparent = transparent || opacity < 1;
      }
    }
  };

  // ── Background, titles, fades: plain 2D ────────────────────────────────
  const paintBackground = () => {
    if (Array.isArray(shot.background)) {
      const g = ctx.createLinearGradient(0, 0, 0, H);
      g.addColorStop(0, shot.background[0]);
      g.addColorStop(1, shot.background[1]);
      ctx.fillStyle = g;
    } else {
      ctx.fillStyle = shot.background;
    }
    ctx.fillRect(0, 0, W, H);
  };
  const paintTitles = (t) => {
    for (const title of shot.titles) {
      const alpha = Math.min(title.fade > 0 ? clamp01((t - title.from) / title.fade) : 1, title.fade > 0 ? clamp01((title.to - t) / title.fade) : 1);
      if (t < title.from || t > title.to || alpha <= 0) continue;
      const px = title.size * H;
      ctx.save();
      ctx.globalAlpha = alpha;
      ctx.font = `${title.weight} ${px}px ${title.font}`;
      ctx.textAlign = title.align;
      ctx.textBaseline = 'middle';
      ctx.fillStyle = title.color;
      if (title.shadow) {
        ctx.shadowColor = 'rgba(0, 0, 0, 0.45)';
        ctx.shadowBlur = px * 0.25;
        ctx.shadowOffsetY = px * 0.04;
      }
      const lines = String(title.text).split('\n');
      lines.forEach((line, i) => ctx.fillText(line, title.x * W, title.y * H + (i - (lines.length - 1) / 2) * px * 1.25));
      ctx.restore();
    }
  };
  const paintFade = (t) => {
    const f = shot.fade;
    const alpha = Math.max(f.in > 0 ? 1 - clamp01(t / f.in) : 0, f.out > 0 ? 1 - clamp01((shot.duration - t) / f.out) : 0);
    if (alpha <= 0) return;
    ctx.save();
    ctx.globalAlpha = alpha;
    ctx.fillStyle = f.color;
    ctx.fillRect(0, 0, W, H);
    ctx.restore();
  };

  // A contact sheet's frames carry their time, so a remark can name it.
  const paintStamp = (t) => {
    const px = Math.round(H * 0.06);
    const label = `${t.toFixed(2)} s`;
    ctx.save();
    ctx.font = `600 ${px}px "Liberation Mono", "DejaVu Sans Mono", monospace`;
    ctx.textBaseline = 'top';
    ctx.fillStyle = 'rgba(0, 0, 0, 0.6)';
    ctx.fillRect(0, 0, ctx.measureText(label).width + px, px * 1.5);
    ctx.fillStyle = '#ffffff';
    ctx.fillText(label, px * 0.5, px * 0.28);
    ctx.restore();
  };

  await post('log', JSON.stringify({ parts: [...named.keys()], size: box.getSize(new THREE.Vector3()).toArray().map((v) => v / U) }), 'application/json');

  for (let i = 0; i < times.length; i++) {
    const t = times[i];
    poseParts(t);
    poseCamera(t);
    renderer.render(scene, camera);
    paintBackground();
    ctx.drawImage(renderer.domElement, 0, 0);
    paintTitles(t);
    paintFade(t);
    if (stamp) paintStamp(t);
    const blob = await new Promise((resolve) => out.toBlob(resolve, 'image/png'));
    if (!blob) throw new Error(`frame ${i} could not be read back from the canvas`);
    const answer = await post(`frame/${i}`, blob, 'image/png');
    if (!answer.ok) throw new Error(`frame ${i} was refused: ${await answer.text()}`);
  }
}

try {
  await main();
  await post('done', '');
} catch (e) {
  await fail(e);
}
