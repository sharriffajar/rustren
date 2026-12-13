/**
 * three-kit/blocks/mascot_claude.mjs — Low-poly Claude / Cube-Bot blocky 3D mascot rig.
 * Beveled coral/vermilion or terracotta slab body, 4 slender vertical block legs grounded
 * cleanly at y = 0, compact side arm nubs, expressive matte charcoal eye slabs
 * ('deadpan' | 'smug' | 'happy' | 'shocked' | 'thinking'), and baked radial contact shadow.
 *
 * 100% stateless & multi-worker deterministic: every animation is a pure f(t).
 */
import * as THREE from 'three';

const PALETTES = {
  vermilion: { body: 0xff4a26, legs: 0xd63418, eyes: 0x1b1818 },
  terracotta: { body: 0xd97757, legs: 0xb6593c, eyes: 0x1a1716 },
};

function makeBeveledBoxGeo(w, h, d, bevel = 0.03, bevelSegments = 1) {
  const bw = Math.max(0.01, w - bevel * 2);
  const bh = Math.max(0.01, h - bevel * 2);
  const bd = Math.max(0.01, d - bevel * 2);
  const r = bevel * 0.5;
  const s = new THREE.Shape();
  const x0 = -bw / 2;
  const y0 = -bh / 2;
  s.moveTo(x0 + r, y0);
  s.lineTo(x0 + bw - r, y0);
  s.lineTo(x0 + bw, y0 + r);
  s.lineTo(x0 + bw, y0 + bh - r);
  s.lineTo(x0 + bw - r, y0 + bh);
  s.lineTo(x0 + r, y0 + bh);
  s.lineTo(x0, y0 + bh - r);
  s.lineTo(x0, y0 + r);
  s.closePath();

  const geo = new THREE.ExtrudeGeometry(s, {
    depth: bd,
    bevelEnabled: true,
    bevelThickness: bevel,
    bevelSize: bevel,
    bevelSegments,
    curveSegments: bevelSegments,
  });
  geo.center();
  const flat = geo.toNonIndexed();
  flat.computeVertexNormals();
  geo.dispose();
  return flat;
}

function makeContactShadowDisc(radius, alpha = 0.60) {
  const c = document.createElement('canvas');
  c.width = 128;
  c.height = 128;
  const ctx = c.getContext('2d');
  const g = ctx.createRadialGradient(64, 64, 8, 64, 64, 60);
  g.addColorStop(0, `rgba(6,4,14,${alpha})`);
  g.addColorStop(0.55, `rgba(6,4,14,${(alpha * 0.45).toFixed(2)})`);
  g.addColorStop(1, 'rgba(6,4,14,0)');
  ctx.fillStyle = g;
  ctx.fillRect(0, 0, 128, 128);
  const tex = new THREE.CanvasTexture(c);
  tex.colorSpace = THREE.SRGBColorSpace;
  tex.needsUpdate = true;
  const mat = new THREE.MeshBasicMaterial({ map: tex, transparent: true, depthWrite: false });
  const geo = new THREE.PlaneGeometry(radius * 2, radius * 2);
  const mesh = new THREE.Mesh(geo, mat);
  mesh.rotation.x = -Math.PI / 2;
  return { mesh, geo, mat, tex };
}

/**
 * Create a self-contained, multi-worker-deterministic Claude / Cube-Bot 3D Mascot.
 * Feet rest cleanly at local y = 0; top of slab reaches y = 1.30 (at scale = 1.0).
 */
export function createClaudeMascot({
  position = [0, 0, 0],
  rotationY = 0,
  scale = 1.0,
  palette = 'vermilion', // 'vermilion' | 'terracotta'
  bodyColor = null,
  legColor = null,
  eyeColor = null,
  showShadow = true,
  shadowRadius = 0.76,
  shadowAlpha = 0.60,
  defaultExpr = 'deadpan', // 'deadpan' | 'smug' | 'happy' | 'shocked' | 'thinking'
  castShadow = true,
  receiveShadow = true,
} = {}) {
  const disposables = [];
  const track = (x) => { disposables.push(x); return x; };

  const pal = PALETTES[palette] || PALETTES.vermilion;
  const root = new THREE.Group();
  root.position.set(position[0], position[1], position[2]);
  root.rotation.y = rotationY;

  let shadow = null;
  if (showShadow) {
    shadow = makeContactShadowDisc(shadowRadius, shadowAlpha);
    shadow.mesh.position.set(0.05, 0.005, 0.02);
    root.add(shadow.mesh);
    track(shadow.geo);
    track(shadow.mat);
    track(shadow.tex);
  }

  const body = new THREE.Group();
  body.scale.setScalar(scale);
  root.add(body);

  const bodyMat = track(new THREE.MeshStandardMaterial({
    color: bodyColor ?? pal.body,
    roughness: 0.64,
    metalness: 0.03,
    flatShading: true,
  }));
  const legMat = track(new THREE.MeshStandardMaterial({
    color: legColor ?? pal.legs,
    roughness: 0.70,
    metalness: 0.03,
    flatShading: true,
  }));
  const eyeMat = track(new THREE.MeshStandardMaterial({
    color: eyeColor ?? pal.eyes,
    roughness: 0.84,
    metalness: 0.02,
    flatShading: false,
  }));

  function addPart(geo, mat, x, y, z, cast = castShadow, recv = receiveShadow) {
    const m = new THREE.Mesh(geo, mat);
    m.position.set(x, y, z);
    m.castShadow = cast;
    m.receiveShadow = recv;
    body.add(m);
    return m;
  }

  // 4 slender vertical block legs in a left-to-right row
  const legGeo = track(makeBeveledBoxGeo(0.135, 0.44, 0.21, 0.014));
  const legs = [-0.39, -0.13, 0.13, 0.39].map((lx) => addPart(legGeo, legMat, lx, 0.22, 0));

  // Beveled low-poly slab torso/head
  const slabGeo = track(makeBeveledBoxGeo(1.12, 0.86, 0.68, 0.030));
  const slab = addPart(slabGeo, bodyMat, 0, 0.87, 0);

  // Compact blocky side arm nubs
  const armGeo = track(makeBeveledBoxGeo(0.18, 0.17, 0.18, 0.014));
  const armL = addPart(armGeo, bodyMat, -0.64, 0.88, 0);
  const armR = addPart(armGeo, bodyMat, +0.64, 0.88, 0);

  // Expressive matte charcoal vertical eye slabs (`| |` deadpan vs `\ /` smug)
  const eyeGeo = track(new THREE.BoxGeometry(0.11, 0.30, 0.055));
  const eyeL = addPart(eyeGeo, eyeMat, -0.23, 0.91, 0.345, false, false);
  const eyeR = addPart(eyeGeo, eyeMat, +0.23, 0.91, 0.345, false, false);

  function setState(t, opts = {}) {
    const sec = Math.max(0, Number(t) || 0);
    const expr = opts.expr ?? defaultExpr;
    const speaking = Boolean(opts.speaking);
    const suppressBlink = Boolean(opts.suppressBlink);
    const extraHop = Number(opts.hopAmp) || 0;

    let eyeLRot = 0.0;
    let eyeRRot = 0.0;
    let eyeSx = 1.0;
    let eyeSy = 1.0;
    let hopY = Math.sin(sec * 2.8) * 0.008;
    let tiltZ = 0.0;
    let tiltX = 0.0;
    let armLift = 0.0;

    if (expr === 'smug') {
      // Iconic `\ /` V-shape inward smug slant
      eyeLRot = +0.28;
      eyeRRot = -0.28;
      hopY = 0.018 + Math.sin(sec * 3.6) * 0.014;
      tiltZ = Math.sin(sec * 2.2) * 0.04;
      armLift = 0.04;
    } else if (expr === 'happy') {
      eyeSx = 1.08;
      eyeSy = 0.72;
      hopY = Math.abs(Math.sin(sec * 6.2)) * 0.11;
      tiltZ = Math.sin(sec * 6.2) * 0.06;
      armLift = 0.09 + Math.abs(Math.sin(sec * 6.2)) * 0.05;
    } else if (expr === 'shocked') {
      eyeSx = 1.22;
      eyeSy = 1.18;
      hopY = Math.abs(Math.sin(sec * 16.0)) * 0.035;
      tiltX = -0.07;
      armLift = 0.08;
    } else if (expr === 'thinking') {
      eyeLRot = +0.12;
      eyeRRot = -0.04;
      eyeSy = 0.86;
      tiltZ = 0.07 + Math.sin(sec * 1.5) * 0.015;
    }

    if (speaking) {
      hopY += Math.abs(Math.sin(sec * 10.5)) * 0.055;
      tiltZ += Math.sin(sec * 5.2) * 0.035;
      armLift += 0.03;
    }
    if (extraHop > 0) {
      hopY += Math.abs(Math.sin(sec * Math.PI * 2.2)) * extraHop;
    }

    const blinkPhase = (sec + 1.4) % 4.1;
    if (!suppressBlink && expr === 'deadpan' && blinkPhase > 3.97) {
      eyeSy = 0.12;
    }

    eyeL.rotation.z = eyeLRot;
    eyeR.rotation.z = eyeRRot;
    eyeL.scale.set(eyeSx, eyeSy, 1.0);
    eyeR.scale.set(eyeSx, eyeSy, 1.0);

    body.position.y = Math.max(0, hopY) * scale;
    body.rotation.z = tiltZ;
    body.rotation.x = tiltX;

    armL.position.y = 0.88 + armLift + Math.sin(sec * 4.2) * 0.015;
    armR.position.y = 0.88 + armLift + Math.cos(sec * 4.2) * 0.015;

    if (shadow) {
      const shScale = Math.max(0.68, 1.0 - Math.max(0, hopY) * 1.15);
      shadow.mesh.scale.setScalar(shScale);
    }
  }

  setState(0, { expr: defaultExpr });

  return {
    object: root,
    body,
    slab,
    legs,
    armL,
    armR,
    eyeL,
    eyeR,
    shadow: shadow ? shadow.mesh : null,
    setState,
    update(t) {
      setState(t, { expr: defaultExpr });
    },
    dispose() {
      for (const item of disposables) {
        if (item && typeof item.dispose === 'function') item.dispose();
      }
    },
  };
}
