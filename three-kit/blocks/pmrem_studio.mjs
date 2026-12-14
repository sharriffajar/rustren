/**
 * three-kit/blocks/pmrem_studio.mjs — 3-point studio lighting + offline RoomEnvironment PMREM.
 * Zero network HDR downloads, crisp silhouettes, SwiftShader-safe shadow budget.
 */
import * as THREE from 'three';
import { RoomEnvironment } from 'three/addons/environments/RoomEnvironment.js';

export function createPmremStudio(renderer, scene, {
  skyColor = 0xfff5eb,
  groundColor = 0x93c5fd,
  hemiIntensity = 1.15,
  keyColor = 0xfff1e6,
  keyIntensity = 2.1,
  keyPos = [6, 10, 8],
  rimColor = 0x38bdf8,
  rimIntensity = 1.35,
  rimPos = [-7, 5, -6],
  castShadow = false,
  shadowMapSize = 1024,
  usePmrem = true,
  envIntensity = 0.65,
  exposure = 1.08,
  toneMapping = THREE.ACESFilmicToneMapping,
} = {}) {
  const group = new THREE.Group();
  group.name = 'pmrem_studio_rig';

  renderer.outputColorSpace = THREE.SRGBColorSpace;
  renderer.toneMapping = toneMapping;
  renderer.toneMappingExposure = exposure;

  const hemi = new THREE.HemisphereLight(skyColor, groundColor, hemiIntensity);
  group.add(hemi);

  const key = new THREE.DirectionalLight(keyColor, keyIntensity);
  key.position.set(keyPos[0], keyPos[1], keyPos[2]);
  if (castShadow) {
    renderer.shadowMap.enabled = true;
    renderer.shadowMap.type = THREE.PCFSoftShadowMap;
    key.castShadow = true;
    key.shadow.mapSize.set(shadowMapSize, shadowMapSize);
    key.shadow.camera.near = 0.5;
    key.shadow.camera.far = 40;
    key.shadow.camera.left = -10;
    key.shadow.camera.right = 10;
    key.shadow.camera.top = 10;
    key.shadow.camera.bottom = -10;
    key.shadow.bias = -0.0005;
  }
  group.add(key);

  const rim = new THREE.DirectionalLight(rimColor, rimIntensity);
  rim.position.set(rimPos[0], rimPos[1], rimPos[2]);
  group.add(rim);

  let pmremTarget = null;
  if (usePmrem) {
    const pmrem = new THREE.PMREMGenerator(renderer);
    const env = new RoomEnvironment();
    pmremTarget = pmrem.fromScene(env, 0.04);
    scene.environment = pmremTarget.texture;
    if ('environmentIntensity' in scene) {
      scene.environmentIntensity = envIntensity;
    }
    env.dispose();
    pmrem.dispose();
  }

  scene.add(group);

  return {
    object: group,
    lights: { hemi, key, rim },
    update(_t) {},
    dispose() {
      if (pmremTarget) {
        if (scene.environment === pmremTarget.texture) scene.environment = null;
        pmremTarget.dispose();
      }
      if (group.parent) group.parent.remove(group);
      hemi.dispose();
      key.dispose();
      rim.dispose();
    },
  };
}
