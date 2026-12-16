/**
 * three-kit/blocks/card_2d_in_3d.mjs — Crisp 2D CanvasTexture / static artwork mounted
 * on framed 3D cards & neon billboard cabinets with deterministic hover choreography.
 */
import * as THREE from 'three';

export function makeCanvasTexture(width, height, drawFn) {
  const w = Math.max(1, Math.round(Number.isFinite(width) ? width : 1));
  const h = Math.max(1, Math.round(Number.isFinite(height) ? height : 1));
  const canvas = document.createElement('canvas');
  canvas.width = w;
  canvas.height = h;
  const ctx = canvas.getContext('2d');
  drawFn(ctx, w, h);
  const tex = new THREE.CanvasTexture(canvas);
  tex.colorSpace = THREE.SRGBColorSpace;
  tex.anisotropy = 4;
  tex.needsUpdate = true;
  return tex;
}

export function loadImageTexture(url) {
  const loader = new THREE.TextureLoader();
  return new Promise((resolve, reject) => {
    loader.load(
      url,
      (tex) => {
        tex.colorSpace = THREE.SRGBColorSpace;
        tex.anisotropy = 4;
        resolve(tex);
      },
      undefined,
      reject
    );
  });
}

export function createCard2DIn3D({
  texture,
  width = 4.0,
  height = 4.0,
  depth = 0.28,
  framePad = 0.24,
  frameColor = 0x1545ba,
  inkColor = 0x090d1f,
  glowColor = null,
  position = [0, 0, 0],
  rotation = [0, 0, 0],
  bobAmp = 0.0,
  bobSpeed = 2.0,
  bobPhase = 0.0,
} = {}) {
  const group = new THREE.Group();
  group.position.set(position[0], position[1], position[2]);
  group.rotation.set(rotation[0], rotation[1], rotation[2]);

  const disposables = [];
  const frameGeo = new THREE.BoxGeometry(width + framePad, height + framePad, depth);
  const frameMat = new THREE.MeshBasicMaterial({ color: frameColor });
  const frameEdgeGeo = new THREE.EdgesGeometry(frameGeo, 20);
  const frameEdgeMat = new THREE.LineBasicMaterial({ color: inkColor });
  disposables.push(frameGeo, frameMat, frameEdgeGeo, frameEdgeMat);
  const frame = new THREE.Mesh(frameGeo, frameMat);
  frame.position.z = -depth / 2;
  frame.add(new THREE.LineSegments(frameEdgeGeo, frameEdgeMat));
  group.add(frame);

  const faceGeo = new THREE.PlaneGeometry(width, height);
  const faceMat = new THREE.MeshBasicMaterial({ map: texture, transparent: true });
  disposables.push(faceGeo, faceMat);
  const face = new THREE.Mesh(faceGeo, faceMat);
  face.position.z = 0.02;
  group.add(face);

  if (glowColor !== null) {
    const tmpRimBox = new THREE.BoxGeometry(width + framePad + 0.08, height + framePad + 0.08, 0.08);
    const rimGeo = new THREE.EdgesGeometry(tmpRimBox);
    tmpRimBox.dispose();
    const rimMat = new THREE.LineBasicMaterial({ color: glowColor });
    disposables.push(rimGeo, rimMat);
    group.add(new THREE.LineSegments(rimGeo, rimMat));
  }

  const baseY = position[1];
  return {
    object: group,
    update(t) {
      if (bobAmp > 0) {
        const safeT = Number.isFinite(t) ? t : 0;
        group.position.y = baseY + Math.sin(safeT * bobSpeed + bobPhase) * bobAmp;
      }
    },
    dispose() {
      if (group.parent) group.parent.remove(group);
      for (const d of disposables) d.dispose();
    },
  };
}
