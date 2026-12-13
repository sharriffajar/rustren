/**
 * three-kit/blocks/card_2d_in_3d.mjs — Crisp 2D CanvasTexture / static artwork mounted
 * on framed 3D cards & neon billboard cabinets with deterministic hover choreography.
 */
import * as THREE from 'three';

export function makeCanvasTexture(width, height, drawFn) {
  const canvas = document.createElement('canvas');
  canvas.width = width;
  canvas.height = height;
  const ctx = canvas.getContext('2d');
  drawFn(ctx, width, height);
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

  const frameGeo = new THREE.BoxGeometry(width + framePad, height + framePad, depth);
  const frameMat = new THREE.MeshBasicMaterial({ color: frameColor });
  const frame = new THREE.Mesh(frameGeo, frameMat);
  frame.position.z = -depth / 2;
  frame.add(new THREE.LineSegments(new THREE.EdgesGeometry(frameGeo, 20), new THREE.LineBasicMaterial({ color: inkColor })));
  group.add(frame);

  const face = new THREE.Mesh(
    new THREE.PlaneGeometry(width, height),
    new THREE.MeshBasicMaterial({ map: texture, transparent: true })
  );
  face.position.z = 0.02;
  group.add(face);

  if (glowColor !== null) {
    const rimGeo = new THREE.EdgesGeometry(new THREE.BoxGeometry(width + framePad + 0.08, height + framePad + 0.08, 0.08));
    group.add(new THREE.LineSegments(rimGeo, new THREE.LineBasicMaterial({ color: glowColor })));
  }

  const baseY = position[1];
  return {
    object: group,
    update(t) {
      if (bobAmp > 0) {
        group.position.y = baseY + Math.sin(t * bobSpeed + bobPhase) * bobAmp;
      }
    },
  };
}
