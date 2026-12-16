/**
 * three-kit/blocks/glb_prop.mjs — Loads an offline-cooked `.glb` (+ optional `.meta.json`
 * from `scripts/cook_glb.mjs`) and binds glTF AnimationClips via deterministic `setTime(t)`.
 */
import * as THREE from 'three';
import { GLTFLoader } from 'three/addons/loaders/GLTFLoader.js';
import { seekMixerStateless } from './_utils.mjs';

export async function loadGlbProp(url, {
  metaUrl = null,
  scale = 1.0,
  position = [0, 0, 0],
  rotation = [0, 0, 0],
  clip = 0, // clip index or clip name, or null to disable animation
  timeScale = 1.0,
  start = 0,
  loop = true,
  castShadow = false,
  receiveShadow = false,
} = {}) {
  const loader = new GLTFLoader();
  const gltf = await loader.loadAsync(url);

  let meta = null;
  const resolvedMetaUrl = metaUrl || (url.endsWith('.glb') ? url.replace(/\.glb$/i, '.meta.json') : null);
  if (resolvedMetaUrl) {
    try {
      const res = await fetch(resolvedMetaUrl);
      if (res.ok) meta = await res.json();
    } catch {}
  }

  const root = new THREE.Group();
  root.position.set(position[0], position[1], position[2]);
  root.rotation.set(rotation[0], rotation[1], rotation[2]);
  root.scale.setScalar(scale);

  gltf.scene.traverse((obj) => {
    if (obj.isMesh) {
      obj.castShadow = castShadow;
      obj.receiveShadow = receiveShadow;
    }
  });
  root.add(gltf.scene);

  let mixer = null;
  let clipDuration = 0;
  if (clip !== null && Array.isArray(gltf.animations) && gltf.animations.length > 0) {
    const selected = typeof clip === 'string'
      ? gltf.animations.find(a => a.name === clip) || gltf.animations[0]
      : gltf.animations[clip] || gltf.animations[0];
    if (selected) {
      mixer = new THREE.AnimationMixer(gltf.scene);
      const action = mixer.clipAction(selected);
      if (!loop) {
        action.setLoop(THREE.LoopOnce, 1);
        action.clampWhenFinished = true;
      }
      action.play();
      clipDuration = selected.duration > 0 ? selected.duration : 0;
    }
  }

  function update(t) {
    if (!mixer) return;
    const safeT = Number.isFinite(t) ? t : 0;
    const elapsed = Math.max(0, safeT - start);
    const raw = elapsed * timeScale;
    let lt;
    if (clipDuration <= 0) {
      lt = 0;
    } else if (loop) {
      lt = ((raw % clipDuration) + clipDuration) % clipDuration;
    } else {
      lt = Math.max(0, Math.min(raw, clipDuration));
    }
    seekMixerStateless(mixer, lt);
  }

  function dispose() {
    if (mixer) mixer.stopAllAction();
    if (root.parent) root.parent.remove(root);
    gltf.scene.traverse((obj) => {
      if (obj.geometry) obj.geometry.dispose();
      if (obj.material) {
        const mats = Array.isArray(obj.material) ? obj.material : [obj.material];
        for (const m of mats) m.dispose();
      }
    });
  }

  update(0);
  return {
    object: root,
    gltf,
    meta,
    mixer,
    animations: gltf.animations || [],
    update,
    dispose,
  };
}
