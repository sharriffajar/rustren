/**
 * three-kit/blocks/turntable_shadow_catcher.mjs — Zero-cost baked radial contact shadow disc
 * + studio turntable pedestal + deterministic squash/stretch hop animation.
 * Replaces expensive multi-pass ContactShadows on CPU SwiftShader.
 */
import * as THREE from 'three';

function makeSoftShadowTexture(color = '15,23,42', maxAlpha = 0.42) {
  const c = document.createElement('canvas');
  c.width = 256;
  c.height = 256;
  const ctx = c.getContext('2d');
  const g = ctx.createRadialGradient(128, 128, 12, 128, 128, 120);
  g.addColorStop(0, `rgba(${color},${maxAlpha})`);
  g.addColorStop(0.55, `rgba(${color},${(maxAlpha * 0.45).toFixed(3)})`);
  g.addColorStop(1, `rgba(${color},0)`);
  ctx.fillStyle = g;
  ctx.fillRect(0, 0, 256, 256);
  const tex = new THREE.CanvasTexture(c);
  tex.colorSpace = THREE.SRGBColorSpace;
  tex.needsUpdate = true;
  return tex;
}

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

  let topY = 0;
  if (showPedestal) {
    const discGeo = new THREE.CylinderGeometry(radius, radius * 1.06, pedestalHeight, 36);
    const disc = new THREE.Mesh(
      discGeo,
      new THREE.MeshStandardMaterial({ color: pedestalColor, roughness: 0.35, metalness: 0.1 })
    );
    disc.position.y = pedestalHeight / 2;
    stage.add(disc);

    if (rimColor !== null) {
      const ring = new THREE.Mesh(
        new THREE.TorusGeometry(radius * 1.01, 0.035, 10, 48),
        new THREE.MeshBasicMaterial({ color: rimColor })
      );
      ring.rotation.x = Math.PI / 2;
      ring.position.y = pedestalHeight;
      stage.add(ring);
    }
    topY = pedestalHeight;
  }

  const shadowTex = makeSoftShadowTexture('9,13,31', shadowOpacity);
  const shadowMat = new THREE.MeshBasicMaterial({
    map: shadowTex,
    transparent: true,
    depthWrite: false,
    opacity: 1.0,
  });
  const shadowMesh = new THREE.Mesh(new THREE.PlaneGeometry(shadowRadius * 2, shadowRadius * 2), shadowMat);
  shadowMesh.rotation.x = -Math.PI / 2;
  shadowMesh.position.y = topY + 0.008;
  root.add(shadowMesh);

  mount.position.y = topY;
  stage.add(mount);

  return {
    object: root,
    mount,
    shadowMesh,
    update(t) {
      stage.rotation.y = t * spinSpeed;
      if (hopAmp > 0) {
        const wave = Math.abs(Math.sin(t * Math.PI * hopFreq));
        mount.position.y = topY + wave * hopAmp;
        const stretch = 1 + (wave - 0.35) * squashAmp;
        const inv = 1 / Math.sqrt(Math.max(0.5, stretch));
        mount.scale.set(inv, stretch, inv);
        const shScale = Math.max(0.55, 1 - wave * 0.32);
        shadowMesh.scale.setScalar(shScale);
        shadowMat.opacity = Math.max(0.25, 1 - wave * 0.45);
      }
    },
    dispose() {
      shadowTex.dispose();
      shadowMat.dispose();
    },
  };
}
