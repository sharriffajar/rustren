/**
 * three-kit/blocks/neon_line2.mjs — Resolution-independent thick 3D neon curves,
 * anime speed trails, and deterministic draw-on ribbons via built-in three/addons Line2.
 * Supersedes archived/broken three.meshline with full Three.js r187+ compatibility.
 */
import * as THREE from 'three';
import { Line2 } from 'three/addons/lines/Line2.js';
import { LineGeometry } from 'three/addons/lines/LineGeometry.js';
import { LineMaterial } from 'three/addons/lines/LineMaterial.js';
import { clamp01 } from './_utils.mjs';

export function createNeonLine2({
  points,
  color = 0x22d3ee,
  linewidth = 5,
  samples = 96,
  closed = false,
  dashed = false,
  dashSize = 0.6,
  gapSize = 0.35,
  dashSpeed = 1.8,
  drawStart = 0,
  drawEnd = 0,
  opacity = 1.0,
  resolution = null,
} = {}) {
  if (!Array.isArray(points) || points.length < 2) {
    throw new Error('createNeonLine2 requires `points` array with >= 2 [x,y,z] waypoints');
  }
  const curve = new THREE.CatmullRomCurve3(
    points.map(p => (p instanceof THREE.Vector3 ? p.clone() : new THREE.Vector3(p[0], p[1], p[2]))),
    closed,
    'catmullrom',
    0.5
  );
  const sampled = curve.getPoints(Math.max(2, samples));
  const positions = [];
  for (const pt of sampled) {
    positions.push(pt.x, pt.y, pt.z);
  }

  const geometry = new LineGeometry();
  geometry.setPositions(positions);
  const totalSegments = sampled.length - 1;

  const rawW = resolution ? resolution[0] : (typeof window !== 'undefined' ? window.innerWidth : 720);
  const rawH = resolution ? resolution[1] : (typeof window !== 'undefined' ? window.innerHeight : 1280);
  const resW = Math.max(1, Number.isFinite(rawW) ? rawW : 720);
  const resH = Math.max(1, Number.isFinite(rawH) ? rawH : 1280);
  const material = new LineMaterial({
    color,
    linewidth,
    dashed,
    dashSize,
    gapSize,
    transparent: opacity < 1.0,
    opacity,
    worldUnits: false,
  });
  material.resolution.set(resW, resH);

  const line = new Line2(geometry, material);
  line.computeLineDistances();

  function update(t) {
    const safeT = Number.isFinite(t) ? t : 0;
    if (dashed) {
      material.dashOffset = -safeT * dashSpeed;
    }
    if (drawEnd > drawStart) {
      const u = clamp01((safeT - drawStart) / (drawEnd - drawStart));
      // Ease-out cubic reveal
      const eased = 1 - Math.pow(1 - u, 3);
      const segs = Math.round(totalSegments * eased);
      line.visible = segs > 0;
      geometry.instanceCount = segs;
    }
  }

  if (drawEnd > drawStart) {
    update(0);
  }

  return {
    object: line,
    material,
    geometry,
    update,
    dispose() {
      if (line.parent) line.parent.remove(line);
      geometry.dispose();
      material.dispose();
    },
  };
}
