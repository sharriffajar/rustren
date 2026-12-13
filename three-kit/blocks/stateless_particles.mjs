/**
 * three-kit/blocks/stateless_particles.mjs — 100% multi-worker-deterministic 3D InstancedMesh
 * particle fields driven purely by closed-form `pos(seed, t)` (zero `dt` accumulation!).
 * Safe across `--workers N` chunk jumps; replaces stateful three.quarks.
 */
import * as THREE from 'three';

function mulberry32(seed) {
  let a = seed >>> 0;
  return function next() {
    a |= 0;
    a = (a + 0x6d2b79f5) | 0;
    let t = Math.imul(a ^ (a >>> 15), 1 | a);
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

const wrap = (v, min, span) => min + ((((v - min) % span) + span) % span);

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
  const rnd = mulberry32(seed);
  const bx = bounds[0], by = bounds[1], bz = bounds[2];
  const cx = center[0], cy = center[1], cz = center[2];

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
  const mesh = new THREE.InstancedMesh(geo, mat, count);
  const palette = colors.map(c => new THREE.Color(c));

  const data = new Array(count);
  for (let i = 0; i < count; i++) {
    const x0 = cx + (rnd() - 0.5) * bx;
    const y0 = cy + (rnd() - 0.5) * by;
    const z0 = cz + (rnd() - 0.5) * bz;
    const phase = rnd() * Math.PI * 2;
    const sc = 0.55 + rnd() * 0.9;
    const rate = 0.6 + rnd() * 0.9;
    const spinX = (rnd() - 0.5) * 4.0;
    const spinY = (rnd() - 0.5) * 4.0;
    const spinZ = (rnd() - 0.5) * 4.0;
    data[i] = { x0, y0, z0, phase, sc, rate, spinX, spinY, spinZ };
    mesh.setColorAt(i, palette[i % palette.length]);
  }
  if (mesh.instanceColor) mesh.instanceColor.needsUpdate = true;

  const dummy = new THREE.Object3D();

  function update(t) {
    const minX = cx - bx / 2;
    const minY = cy - by / 2;
    const minZ = cz - bz / 2;

    for (let i = 0; i < count; i++) {
      const p = data[i];
      let x = p.x0;
      let y = p.y0;
      let z = p.z0;
      let s = p.sc;

      if (preset === 'sparks') {
        y = wrap(p.y0 + t * 2.4 * speed * p.rate, minY, by);
        x = p.x0 + Math.sin(t * 2.2 * p.rate + p.phase) * 0.45;
        s = p.sc * (0.65 + 0.35 * Math.sin(t * 6.0 + p.phase));
      } else if (preset === 'snow') {
        y = wrap(p.y0 - t * 1.4 * speed * p.rate, minY, by);
        x = p.x0 + Math.sin(t * 1.3 + p.phase) * 0.65;
        z = p.z0 + Math.cos(t * 1.1 + p.phase) * 0.45;
      } else if (preset === 'speed_lines') {
        x = wrap(p.x0 - t * 14.0 * speed * p.rate, minX, bx);
      } else if (preset === 'confetti') {
        y = wrap(p.y0 - t * 2.2 * speed * p.rate, minY, by);
        x = p.x0 + Math.sin(t * 2.5 + p.phase) * 0.75;
      } else {
        // dust
        y = wrap(p.y0 + t * 0.45 * speed * p.rate, minY, by);
        x = p.x0 + Math.sin(t * 0.9 + p.phase) * 0.4;
        z = wrap(p.z0 + Math.cos(t * 0.8 + p.phase) * 0.3, minZ, bz);
      }

      dummy.position.set(x, y, z);
      if (preset === 'speed_lines') {
        dummy.rotation.set(0, 0, 0);
      } else {
        dummy.rotation.set(p.spinX * t + p.phase, p.spinY * t, p.spinZ * t);
      }
      dummy.scale.setScalar(s);
      dummy.updateMatrix();
      mesh.setMatrixAt(i, dummy.matrix);
    }
    mesh.instanceMatrix.needsUpdate = true;
  }

  update(0);
  return {
    object: mesh,
    update,
    dispose() {
      geo.dispose();
      mat.dispose();
    },
  };
}
