/**
 * three-kit/blocks/turntable_shadow_catcher.mjs — Zero-cost baked radial contact shadow disc
 * + studio turntable pedestal + deterministic squash/stretch hop animation.
 * Replaces expensive multi-pass ContactShadows on CPU SwiftShader.
 */
import * as THREE from 'three';
import { makeContactShadowDisc } from './_utils.mjs';

export function createTurntableShadowCatcher({
  radius = 2.2,
  showPedestal = true,
  pedestalHeight = 0.24,
  pedestalColor = 0xe2e8f0,
  rimColor = 0x22d3ee,
  shadowRadius = 1.65,
  shadowOpacity = 0.42,
  spinSpeed = 0.65,
  hopAmp = 0.0,
  hopFreq = 2.0,
  squashAmp = 0.08,
  position = [0, 0, 0],
} = {}) {
  const root = new THREE.Group();
  root.position.set(position[0], position[1], position[2]);

  const stage = new THREE.Group();
  const mount = new THREE.Group();
  root.add(stage);

  const disposables = [];
  let topY = 0;
  if (showPedestal) {
    const discGeo = new THREE.CylinderGeometry(radius, radius * 1.06, pedestalHeight, 36);
    const discMat = new THREE.MeshStandardMaterial({ color: pedestalColor, roughness: 0.35, metalness: 0.1 });
    disposables.push(discGeo, discMat);
    const disc = new THREE.Mesh(discGeo, discMat);
    disc.position.y = pedestalHeight / 2;
    stage.add(disc);

    if (rimColor !== null) {
      const ringGeo = new THREE.TorusGeometry(radius * 1.01, 0.035, 10, 48);
      const ringMat = new THREE.MeshBasicMaterial({ color: rimColor });
      disposables.push(ringGeo, ringMat);
      const ring = new THREE.Mesh(ringGeo, ringMat);
      ring.rotation.x = Math.PI / 2;
      ring.position.y = pedestalHeight;
      stage.add(ring);
    }
    topY = pedestalHeight;
  }

  const shadow = makeContactShadowDisc(shadowRadius, shadowOpacity, { rgb: '9,13,31', size: 256 });
  const shadowMat = shadow.mat;
  const shadowMesh = shadow.mesh;
  disposables.push(shadow.geo, shadow.mat, shadow.tex);
  shadowMesh.position.y = topY + 0.008;
  root.add(shadowMesh);

  mount.position.y = topY;
  stage.add(mount);

  return {
    object: root,
    mount,
    shadowMesh,
    update(t) {
      const safeT = Number.isFinite(t) ? t : 0;
      stage.rotation.y = safeT * spinSpeed;
      if (hopAmp > 0) {
        const wave = Math.abs(Math.sin(safeT * Math.PI * hopFreq));
        mount.position.y = topY + wave * hopAmp;
        const stretch = Math.max(0.5, 1 + (wave - 0.35) * squashAmp);
        const inv = 1 / Math.sqrt(stretch);
        mount.scale.set(inv, stretch, inv);
        const shScale = Math.max(0.55, 1 - wave * 0.32);
        shadowMesh.scale.setScalar(shScale);
        shadowMat.opacity = Math.max(0.25, 1 - wave * 0.45);
      }
    },
    dispose() {
      if (root.parent) root.parent.remove(root);
      for (const d of disposables) d.dispose();
    },
  };
}
