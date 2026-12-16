/**
 * three-kit/blocks/_utils.mjs — Shared zero-dependency deterministic helpers for three-kit blocks.
 */
import * as THREE from 'three';

export const clamp01 = (v) => (!(v > 0) ? 0 : v > 1 ? 1 : v);

/** Deterministic Mulberry32 PRNG (multi-worker safe). */
export function mulberry32(seed) {
  let a = seed >>> 0;
  return function next() {
    a |= 0;
    a = (a + 0x6d2b79f5) | 0;
    let t = Math.imul(a ^ (a >>> 15), 1 | a);
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

/** Zero-pass baked radial contact shadow disc (CanvasTexture + PlaneGeometry). */
export function makeContactShadowDisc(radius, alpha = 0.56, { rgb = '6,4,14', size = 128 } = {}) {
  const c = document.createElement('canvas');
  c.width = size;
  c.height = size;
  const ctx = c.getContext('2d');
  const mid = size * 0.5;
  const g = ctx.createRadialGradient(mid, mid, size * 0.06, mid, mid, size * 0.47);
  g.addColorStop(0, `rgba(${rgb},${alpha})`);
  g.addColorStop(0.55, `rgba(${rgb},${(alpha * 0.45).toFixed(3)})`);
  g.addColorStop(1, `rgba(${rgb},0)`);
  ctx.fillStyle = g;
  ctx.fillRect(0, 0, size, size);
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
 * Truly stateless seek for THREE.AnimationMixer: resets action.paused, action.enabled,
 * and action._loopCount before calling `mixer.setTime(lt)` so LoopOnce and LoopPingPong
 * actions produce bit-identical state regardless of seek order (`seek(5) -> seek(0.5)`).
 */
export function seekMixerStateless(mixer, localTime) {
  if (!mixer) return;
  const lt = Math.max(0, Number(localTime) || 0);
  const actions = mixer._actions;
  if (Array.isArray(actions)) {
    for (let i = 0; i < actions.length; i++) {
      const a = actions[i];
      if (!a) continue;
      a.paused = false;
      a.enabled = true;
      a._loopCount = -1;
      a.time = 0;
    }
  }
  mixer.setTime(lt);
}
