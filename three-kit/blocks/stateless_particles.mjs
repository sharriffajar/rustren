/**
 * three-kit/blocks/stateless_particles.mjs — 100% multi-worker-deterministic 3D InstancedMesh
 * particle fields driven purely by closed-form `pos(seed, t)` (zero `dt` accumulation!).
 * Safe across `--workers N` chunk jumps; replaces stateful three.quarks.
 */
import * as THREE from 'three';
import { mulberry32 } from './_utils.mjs';

const wrap = (v, min, span) => (span <= 1e-8 || !Number.isFinite(v) ? min : min + ((((v - min) % span) + span) % span));

export function createStatelessParticles({
  preset = 'dust', // dust | sparks | snow | speed_lines | confetti
  count = 80,
  seed = 1986,
  bounds = [12, 14, 12],
  center = [0, 2, 0],
  colors = [0x22d3ee, 0xfde047, 0xf43f9e, 0xffffff],
  size = 0.14,
  speed = 1.0,
} = {}) {
  const safeCount = Math.max(0, Math.floor(Number(count) || 0));
  const safeSpeed = Number.isFinite(speed) ? speed : 1.0;
  const rnd = mulberry32(seed);
  const bx = Number.isFinite(bounds?.[0]) ? Math.max(0, bounds[0]) : 12;
  const by = Number.isFinite(bounds?.[1]) ? Math.max(0, bounds[1]) : 14;
  const bz = Number.isFinite(bounds?.[2]) ? Math.max(0, bounds[2]) : 12;
  const cx = Number.isFinite(center?.[0]) ? center[0] : 0;
  const cy = Number.isFinite(center?.[1]) ? center[1] : 2;
  const cz = Number.isFinite(center?.[2]) ? center[2] : 0;

  let geo;
  if (preset === 'speed_lines') {
    geo = new THREE.BoxGeometry(size * 14, size * 0.45, size * 0.45);
  } else if (preset === 'confetti') {
    geo = new THREE.BoxGeometry(size * 1.4, size * 0.9, size * 0.12);
  } else if (preset === 'sparks') {
    geo = new THREE.OctahedronGeometry(size * 0.7, 0);
  } else {
    geo = new THREE.IcosahedronGeometry(size * 0.65, 0);
  }

  const mat = new THREE.MeshBasicMaterial({ color: 0xffffff });
  const mesh = new THREE.InstancedMesh(geo, mat, safeCount);
  const safeColors = Array.isArray(colors) && colors.length > 0 ? colors : [0xffffff];
  const palette = safeColors.map(c => new THREE.Color(c));

  // Structure-of-arrays typed buffers for cache-friendly zero-allocation frame updates
  const x0Arr = new Float32Array(safeCount);
  const y0Arr = new Float32Array(safeCount);
  const z0Arr = new Float32Array(safeCount);
  const phaseArr = new Float32Array(safeCount);
  const scArr = new Float32Array(safeCount);
  const rateArr = new Float32Array(safeCount);
  const spinXArr = new Float32Array(safeCount);
  const spinYArr = new Float32Array(safeCount);
  const spinZArr = new Float32Array(safeCount);

  for (let i = 0; i < safeCount; i++) {
    x0Arr[i] = cx + (rnd() - 0.5) * bx;
    y0Arr[i] = cy + (rnd() - 0.5) * by;
    z0Arr[i] = cz + (rnd() - 0.5) * bz;
    phaseArr[i] = rnd() * Math.PI * 2;
    scArr[i] = 0.55 + rnd() * 0.9;
    rateArr[i] = 0.6 + rnd() * 0.9;
    spinXArr[i] = (rnd() - 0.5) * 4.0;
    spinYArr[i] = (rnd() - 0.5) * 4.0;
    spinZArr[i] = (rnd() - 0.5) * 4.0;
    mesh.setColorAt(i, palette[i % palette.length]);
  }
  if (mesh.instanceColor) mesh.instanceColor.needsUpdate = true;

  const minX = cx - bx * 0.5;
  const minY = cy - by * 0.5;
  const minZ = cz - bz * 0.5;
  const isSpeedLines = preset === 'speed_lines';
  const isSparks = preset === 'sparks';
  const isSnow = preset === 'snow';
  const isConfetti = preset === 'confetti';

  function update(t) {
    const sec = Number.isFinite(t) ? t : 0;
    const arr = mesh.instanceMatrix.array;

    for (let i = 0; i < safeCount; i++) {
      let x = x0Arr[i];
      let y = y0Arr[i];
      let z = z0Arr[i];
      let s = scArr[i];
      const phase = phaseArr[i];
      const rate = rateArr[i];
      const o = i * 16;

      if (isSpeedLines) {
        x = wrap(x - sec * 14.0 * safeSpeed * rate, minX, bx);
        arr[o] = s;      arr[o + 1] = 0;  arr[o + 2] = 0;  arr[o + 3] = 0;
        arr[o + 4] = 0;  arr[o + 5] = s;  arr[o + 6] = 0;  arr[o + 7] = 0;
        arr[o + 8] = 0;  arr[o + 9] = 0;  arr[o + 10] = s; arr[o + 11] = 0;
        arr[o + 12] = x; arr[o + 13] = y; arr[o + 14] = z; arr[o + 15] = 1;
        continue;
      }

      if (isSparks) {
        y = wrap(y + sec * 2.4 * safeSpeed * rate, minY, by);
        x = x + Math.sin(sec * 2.2 * rate + phase) * 0.45;
        s = s * (0.65 + 0.35 * Math.sin(sec * 6.0 + phase));
      } else if (isSnow) {
        y = wrap(y - sec * 1.4 * safeSpeed * rate, minY, by);
        x = x + Math.sin(sec * 1.3 + phase) * 0.65;
        z = z + Math.cos(sec * 1.1 + phase) * 0.45;
      } else if (isConfetti) {
        y = wrap(y - sec * 2.2 * safeSpeed * rate, minY, by);
        x = x + Math.sin(sec * 2.5 + phase) * 0.75;
      } else {
        // dust
        y = wrap(y + sec * 0.45 * safeSpeed * rate, minY, by);
        x = x + Math.sin(sec * 0.9 + phase) * 0.4;
        z = wrap(z + Math.cos(sec * 0.8 + phase) * 0.3, minZ, bz);
      }

      // Direct XYZ Euler rotation * uniform scale into column-major Matrix4 (exact Three.js Euler 'XYZ' match)
      const rx = spinXArr[i] * sec + phase;
      const ry = spinYArr[i] * sec;
      const rz = spinZArr[i] * sec;
      const a = Math.cos(rx), b = Math.sin(rx);
      const c = Math.cos(ry), d = Math.sin(ry);
      const e = Math.cos(rz), f = Math.sin(rz);
      const ae = a * e, af = a * f, be = b * e, bf = b * f;

      arr[o]      = (c * e) * s;
      arr[o + 1]  = (af + be * d) * s;
      arr[o + 2]  = (bf - ae * d) * s;
      arr[o + 3]  = 0;
      arr[o + 4]  = (-c * f) * s;
      arr[o + 5]  = (ae - bf * d) * s;
      arr[o + 6]  = (be + af * d) * s;
      arr[o + 7]  = 0;
      arr[o + 8]  = d * s;
      arr[o + 9]  = (-b * c) * s;
      arr[o + 10] = (a * c) * s;
      arr[o + 11] = 0;
      arr[o + 12] = x;
      arr[o + 13] = y;
      arr[o + 14] = z;
      arr[o + 15] = 1;
    }
    mesh.instanceMatrix.needsUpdate = true;
  }

  update(0);
  return {
    object: mesh,
    update,
    dispose() {
      if (mesh.parent) mesh.parent.remove(mesh);
      geo.dispose();
      mat.dispose();
    },
  };
}
