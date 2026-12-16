/**
 * three-kit/blocks/cel_toon_ink.mjs — Crisp 2/3-tone cel shading + dark ink outlines.
 * Single-pass SwiftShader-friendly stylized anime/editorial look (zero multi-pass FBO cost).
 */
import * as THREE from 'three';

export function createToonGradient(levels = [175, 255]) {
  const safeLevels = Array.isArray(levels) && levels.length > 0 ? levels : [175, 255];
  const data = new Uint8Array(safeLevels.length * 4);
  for (let i = 0; i < safeLevels.length; i++) {
    const raw = safeLevels[i];
    const c = Math.max(0, Math.min(255, Math.round(Number.isFinite(raw) ? raw : 175)));
    data[i * 4] = c;
    data[i * 4 + 1] = c;
    data[i * 4 + 2] = c;
    data[i * 4 + 3] = 255;
  }
  const tex = new THREE.DataTexture(data, safeLevels.length, 1, THREE.RGBAFormat);
  tex.minFilter = THREE.NearestFilter;
  tex.magFilter = THREE.NearestFilter;
  tex.generateMipmaps = false;
  tex.needsUpdate = true;
  return tex;
}

export function createCelPalette({
  inkColor = 0x090d1f,
  levels = [180, 255],
  hullScale = 1.045,
} = {}) {
  const gradientMap = createToonGradient(levels);
  const inkLineMat = new THREE.LineBasicMaterial({ color: inkColor });
  const inkHullMat = new THREE.MeshBasicMaterial({ color: inkColor, side: THREE.BackSide });

  function material(color, { emissive = null, emissiveIntensity = 0 } = {}) {
    const opts = { color, gradientMap };
    if (emissive !== null) {
      opts.emissive = new THREE.Color(emissive);
      opts.emissiveIntensity = emissiveIntensity;
    }
    return new THREE.MeshToonMaterial(opts);
  }

  function addEdges(mesh, thresholdAngle = 20) {
    const edges = new THREE.EdgesGeometry(mesh.geometry, thresholdAngle);
    const lines = new THREE.LineSegments(edges, inkLineMat);
    mesh.add(lines);
    return lines;
  }

  function addHull(mesh, scale = hullScale) {
    const hull = new THREE.Mesh(mesh.geometry, inkHullMat);
    hull.scale.setScalar(scale);
    mesh.add(hull);
    return hull;
  }

  function box(w, h, d, color, { outline = 'edges', thresholdAngle = 20, emissive = null, emissiveIntensity = 0 } = {}) {
    const mesh = new THREE.Mesh(
      new THREE.BoxGeometry(w, h, d),
      material(color, { emissive, emissiveIntensity })
    );
    if (outline === 'edges' || outline === 'both') addEdges(mesh, thresholdAngle);
    if (outline === 'hull' || outline === 'both') addHull(mesh);
    return mesh;
  }

  return {
    gradientMap,
    inkLineMat,
    inkHullMat,
    material,
    addEdges,
    addHull,
    box,
    dispose() {
      gradientMap.dispose();
      inkLineMat.dispose();
      inkHullMat.dispose();
    },
  };
}
