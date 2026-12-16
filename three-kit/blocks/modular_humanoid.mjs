/**
 * three-kit/blocks/modular_humanoid.mjs — Stateless 54-bone Mixamo-rigged Modular Humanoid controller.
 *
 * Designed for Sketchfab/Blender modular humanoid `.glb` rigs (Male/Female, 53-54 bones incl.
 * 5 articulated fingers per hand). Features:
 *  1. Automatic bind-inverse skeleton reconstruction (`repairRestSkeletonFromBindInverses`)
 *     + automatic Z-up to Y-up upright grounding (`y_min = 0`, facing `+Z`).
 *  2. Universal Mixamo `.fbx` / `.glb` motion-capture retargeter (`loadClip`, `retargetClip`,
 *     `setClipPose`, `blendClips`) using rest-aligned hybrid conjugacy (`mode: 'hybrid'`),
 *     automatic root-velocity extraction (`inPlace: 'auto'`), and per-clip sneaker sole floor calibration.
 *  3. Immutable per-bone base pose snapshots reset every frame -> 100% stateless bit-exact
 *     multi-worker determinism (`--workers 1` === `--workers N`, zero rotation accumulation).
 *  4. Live per-mesh modular outfit recoloring, visibility toggles, and bone-mounted prop slots
 *     (`attachProp(..., { lockUpright: true })` for upright mugs/cups/lanterns).
 *  5. Built-in fallback procedural poses (`idle`, `walk`, `run`, `wave`, `sit`, `talk`, `jump`)
 *     + automatic micro-blinking (`eyes` mesh).
 */
import * as THREE from 'three';
import { GLTFLoader } from 'three/addons/loaders/GLTFLoader.js';
import { FBXLoader } from 'three/addons/loaders/FBXLoader.js';
import { clamp01 } from './_utils.mjs';

const HYBRID_DELTA_BONES = new Set([
  'Hips', 'Spine', 'Spine1', 'Spine2', 'Neck', 'Head',
  'LeftShoulder', 'RightShoulder',
]);

const RIGIFY_TO_MIXAMO = {
  hips: 'Hips',
  spine001: 'Spine',
  spine002: 'Spine1',
  spine003: 'Spine2',
  neck: 'Neck',
  head: 'Head',
  shoulderl: 'LeftShoulder',
  upper_arml: 'LeftArm',
  forearml: 'LeftForeArm',
  handl: 'LeftHand',
  shoulderr: 'RightShoulder',
  upper_armr: 'RightArm',
  forearmr: 'RightForeArm',
  handr: 'RightHand',
  thighl: 'LeftUpLeg',
  shinl: 'LeftLeg',
  footl: 'LeftFoot',
  toel: 'LeftToeBase',
  thighr: 'RightUpLeg',
  shinr: 'RightLeg',
  footr: 'RightFoot',
  toer: 'RightToeBase',
  f_index01l: 'LeftHandIndex1', f_index02l: 'LeftHandIndex2', f_index03l: 'LeftHandIndex3',
  f_middle01l: 'LeftHandMiddle1', f_middle02l: 'LeftHandMiddle2', f_middle03l: 'LeftHandMiddle3',
  f_ring01l: 'LeftHandRing1', f_ring02l: 'LeftHandRing2', f_ring03l: 'LeftHandRing3',
  f_pinky01l: 'LeftHandPinky1', f_pinky02l: 'LeftHandPinky2', f_pinky03l: 'LeftHandPinky3',
  thumb01l: 'LeftHandThumb1', thumb02l: 'LeftHandThumb2', thumb03l: 'LeftHandThumb3',
  f_index01r: 'RightHandIndex1', f_index02r: 'RightHandIndex2', f_index03r: 'RightHandIndex3',
  f_middle01r: 'RightHandMiddle1', f_middle02r: 'RightHandMiddle2', f_middle03r: 'RightHandMiddle3',
  f_ring01r: 'RightHandRing1', f_ring02r: 'RightHandRing2', f_ring03r: 'RightHandRing3',
  f_pinky01r: 'RightHandPinky1', f_pinky02r: 'RightHandPinky2', f_pinky03r: 'RightHandPinky3',
  thumb01r: 'RightHandThumb1', thumb02r: 'RightHandThumb2', thumb03r: 'RightHandThumb3',
};

function normalizeBoneName(name) {
  const base = (name || '')
    .replace(/^.*[:|]/, '')        // strip namespaces like mixamorig:Hips or Armature|Hips
    .replace(/^mixamorig\d*/i, '') // strip mixamorig / mixamorig1 prefix
    .replace(/_\d+$/, '');         // strip Sketchfab/Blender numeric suffixes like _00

  // Map Blender Rigify / Quaternius UAL (`DEF-upper_arm.L`, `DEF-upper_armL`, `DEF-spine.001`) -> Mixamo!
  const rigKey = base.replace(/^DEF-/i, '').replace(/\./g, '').toLowerCase();
  if (RIGIFY_TO_MIXAMO[rigKey]) return RIGIFY_TO_MIXAMO[rigKey];
  return base;
}

const AXIS_X = new THREE.Vector3(1, 0, 0); // Character's LEFT (+X when facing +Z)
const AXIS_Y = new THREE.Vector3(0, 1, 0); // Character's UP   (+Y)
const AXIS_Z = new THREE.Vector3(0, 0, 1); // Character's FWD  (+Z)

const lerp = (a, b, u) => a + (b - a) * u;

function repairRestSkeletonFromBindInverses(root) {
  root.updateMatrixWorld(true);
  const restWorld = new Map();
  root.traverse((o) => {
    if (o.isSkinnedMesh && o.skeleton) {
      const meshWorld = o.matrixWorld;
      const { bones, boneInverses } = o.skeleton;
      for (let i = 0; i < bones.length; i++) {
        const b = bones[i];
        if (!restWorld.has(b)) {
          const bw = new THREE.Matrix4().copy(boneInverses[i]).invert().premultiply(meshWorld);
          restWorld.set(b, bw);
        }
      }
    }
  });

  const boneList = [...restWorld.keys()];
  const depth = (n) => {
    let d = 0, p = n.parent;
    while (p) { d++; p = p.parent; }
    return d;
  };
  boneList.sort((a, b) => depth(a) - depth(b));

  const invParent = new THREE.Matrix4();
  const localMat = new THREE.Matrix4();
  for (const b of boneList) {
    const parentWorld = restWorld.get(b.parent) || (b.parent ? b.parent.matrixWorld : new THREE.Matrix4());
    invParent.copy(parentWorld).invert();
    localMat.multiplyMatrices(invParent, restWorld.get(b));
    localMat.decompose(b.position, b.quaternion, b.scale);
    b.updateMatrix();
  }
  root.updateMatrixWorld(true);
  root.traverse((o) => {
    if (o.isSkinnedMesh) o.frustumCulled = false;
  });
}

function classifyPart(meshName) {
  const n = (meshName || '').toLowerCase();
  if (n.includes('shirt') || n.includes('top')) return 'shirt';
  if (n.includes('pants') || n.includes('shorts') || n.includes('skirt')) return 'pants';
  if (n.includes('shoes') && n.includes('secondary')) return 'shoesSecondary';
  if (n.includes('shoes')) return 'shoes';
  if (n.includes('hair') && n.includes('secondary')) return 'hairSecondary';
  if (n.includes('hair')) return 'hair';
  if (n.includes('body')) return 'body';
  if (n === '0' || n.startsWith('0_') || n.includes('brow')) return 'eyebrows';
  if (n === '1' || n.startsWith('1_') || n.includes('eye')) return 'eyes';
  return 'other';
}

export async function loadModularHumanoid(url, {
  position = [0, 0, 0],
  rotationY = 0,
  scale = 1.0,
  castShadow = true,
  receiveShadow = true,
  outfit = null,
} = {}) {
  const loader = new GLTFLoader();
  const gltf = await loader.loadAsync(url);

  const root = new THREE.Group();
  const modelHolder = new THREE.Group();
  modelHolder.add(gltf.scene);
  root.add(modelHolder);

  // Repair flattened Sketchfab/Mixamo rest bones from bind inverses
  repairRestSkeletonFromBindInverses(gltf.scene);

  // Detect Z-up lying-flat export (head along -Z, height > Y) and stand upright facing +Z
  gltf.scene.updateMatrixWorld(true);
  const rawBox = new THREE.Box3();
  gltf.scene.traverse((o) => {
    if (o.isSkinnedMesh && o.geometry) {
      o.geometry.computeBoundingBox();
      if (o.geometry.boundingBox) {
        const b = o.geometry.boundingBox.clone().applyMatrix4(o.matrixWorld);
        rawBox.union(b);
      }
    }
  });
  const rawSz = rawBox.getSize(new THREE.Vector3());
  if (rawSz.z > rawSz.y * 1.4) {
    gltf.scene.rotation.x = Math.PI / 2;
  }
  modelHolder.updateMatrixWorld(true);

  // Ground feet cleanly at y = 0 inside root
  const upBox = new THREE.Box3();
  gltf.scene.traverse((o) => {
    if (o.isSkinnedMesh && o.geometry && o.geometry.boundingBox) {
      const b = o.geometry.boundingBox.clone().applyMatrix4(o.matrixWorld);
      upBox.union(b);
    }
  });
  if (Number.isFinite(upBox.min.y)) {
    modelHolder.position.y -= upBox.min.y;
  }
  // Keep `root` at identity while cataloging rest world poses for exact retargeting!
  root.updateMatrixWorld(true);

  // Map glTF node names (e.g., "Object_15") to semantic glTF mesh names (e.g., "shirt_01_simple humanoid_0")!
  const nodeToMeshName = new Map();
  const gltfJson = gltf.parser?.json;
  if (gltfJson && Array.isArray(gltfJson.nodes) && Array.isArray(gltfJson.meshes)) {
    for (const n of gltfJson.nodes) {
      if (n && n.name && n.mesh !== undefined && gltfJson.meshes[n.mesh]?.name) {
        nodeToMeshName.set(n.name, gltfJson.meshes[n.mesh].name);
      }
    }
  }

  // Catalog all modular meshes (cloning materials so every part can be tinted/styled independently!)
  const parts = {};
  const originalMaterials = new Map();
  gltf.scene.traverse((o) => {
    if (o.isMesh) {
      o.castShadow = castShadow;
      o.receiveShadow = receiveShadow;
      const semanticName = nodeToMeshName.get(o.name) || o.userData?.name || o.name;
      const key = classifyPart(semanticName);
      if (!parts[key]) parts[key] = [];
      parts[key].push(o);
      if (o.material) {
        const cloned = Array.isArray(o.material) ? o.material.map((m) => m.clone()) : o.material.clone();
        const matArr = Array.isArray(cloned) ? cloned : [cloned];
        // Tame Sketchfab's flat 0.9 emissiveFactor so 3-point PBR lighting & rim shadows sculpt real 3D form!
        matArr.forEach((m) => {
          if (m.emissiveIntensity !== undefined) m.emissiveIntensity = 0.24;
          if (m.roughness !== undefined) m.roughness = 0.72;
        });
        o.material = cloned;
        originalMaterials.set(o, Array.isArray(cloned) ? cloned.map((m) => m.clone()) : cloned.clone());
      }
    }
  });

  // Single-mesh CC0 character fallback: models like Quaternius' Mannequin expose
  // one generic mesh that classifyPart() cannot semantically label. Promote those
  // meshes into `parts.body` (and remove them from `parts.other`) so face
  // raycasting, outfitting, and body operations work without manual hacks, while
  // avoiding double-processing when callers iterate every part list.
  if ((!parts.body || parts.body.length === 0) && parts.other?.length) {
    const promoted = parts.other.filter((o) => o.isSkinnedMesh || o.isMesh);
    if (promoted.length > 0) {
      parts.body = promoted;
      parts.other = parts.other.filter((o) => !promoted.includes(o));
      if (parts.other.length === 0) delete parts.other;
    }
  }

  // Catalog all bones by clean Mixamo prefix (strip trailing _\d+ Sketchfab suffix) + save immutable base TRS
  const bones = {};
  const allBones = [];
  const baseTRSList = [];
  const restWorldQuat = new Map(); // bone cleanName -> world Quaternion in identity upright `root` space
  gltf.scene.traverse((o) => {
    if (o.isBone) {
      const cleanName = normalizeBoneName(o.name);
      bones[cleanName] = o;
      allBones.push(o);
      baseTRSList.push({
        pos: o.position.clone(),
        quat: o.quaternion.clone(),
        scale: o.scale.clone(),
      });
      const wq = new THREE.Quaternion();
      o.getWorldQuaternion(wq);
      restWorldQuat.set(cleanName, wq);
    }
  });

  // Precompute top-down ancestor chain (child-of-root .. bone.parent) for O(depth) pure-quaternion `rot()`.
  // Falls back to matrix path only if an ancestor has non-uniform or negative scale.
  const boneAncestorChain = Object.create(null);
  for (const [cleanName, b] of Object.entries(bones)) {
    const chain = [];
    let cur = b.parent;
    let uniformPos = true;
    while (cur && cur !== root) {
      if (cur.scale.x <= 0 || Math.abs(cur.scale.x - cur.scale.y) > 1e-4 || Math.abs(cur.scale.x - cur.scale.z) > 1e-4) {
        uniformPos = false;
        break;
      }
      chain.push(cur);
      cur = cur.parent;
    }
    boneAncestorChain[cleanName] = (uniformPos && cur === root) ? chain.reverse() : null;
  }

  // Snapshot rest-frame geometry constants in identity upright `root` meter space
  const hipsBone = bones.Hips;
  const hipsParentWorldQuat = new THREE.Quaternion();
  const hipsParentInvMat = new THREE.Matrix4();
  const hipsRestPosRoot = new THREE.Vector3(0, 1.0, 0);
  if (hipsBone && hipsBone.parent) {
    hipsBone.parent.getWorldQuaternion(hipsParentWorldQuat);
    hipsParentInvMat.copy(hipsBone.parent.matrixWorld).invert();
    hipsBone.getWorldPosition(hipsRestPosRoot);
  }
  const footRestClearance = {};
  for (const fn of ['LeftFoot', 'RightFoot', 'LeftToeBase', 'RightToeBase']) {
    if (bones[fn]) {
      const wp = new THREE.Vector3();
      bones[fn].getWorldPosition(wp);
      footRestClearance[fn] = wp.y; // exact vertical clearance above sole (y=0) at standing bind pose
    }
  }

  // Now place `root` at its requested world transform
  root.position.set(position[0], position[1], position[2]);
  root.rotation.y = rotationY;
  root.scale.setScalar(scale);
  root.updateMatrixWorld(true);

  // Reusable scratch math objects (zero per-frame heap allocations!)
  const tmpRootWorldQuat = new THREE.Quaternion();
  const tmpParentWorldQuat = new THREE.Quaternion();
  const tmpWorldAxis = new THREE.Vector3();
  const tmpLocalAxis = new THREE.Vector3();
  const tmpDQ = new THREE.Quaternion();
  const tmpPropOff = new THREE.Vector3();
  const blendPosBuf = new Float32Array(allBones.length * 3);
  const blendQuatBuf = new Float32Array(allBones.length * 4);

  function resetAllBones() {
    for (let i = 0; i < allBones.length; i++) {
      const b = allBones[i];
      const base = baseTRSList[i];
      b.position.copy(base.pos);
      b.quaternion.copy(base.quat);
      b.scale.copy(base.scale);
    }
  }

  // Rotate `bone` around an axis defined in `root`'s upright character space (+X=Left, +Y=Up, +Z=Forward).
  // Fast path multiplies only the ancestor local quaternions (zero Matrix4 compose/decompose/updateMatrixWorld!).
  function rot(boneName, axisChar, rad) {
    const b = bones[boneName];
    if (!b || !b.parent || !Number.isFinite(rad) || Math.abs(rad) < 1e-5) return;
    const chain = boneAncestorChain[boneName];
    if (chain) {
      tmpParentWorldQuat.identity();
      for (let i = 0; i < chain.length; i++) {
        tmpParentWorldQuat.multiply(chain[i].quaternion);
      }
      tmpLocalAxis.copy(axisChar).applyQuaternion(tmpParentWorldQuat.invert()).normalize();
    } else {
      b.parent.updateWorldMatrix(true, false);
      root.getWorldQuaternion(tmpRootWorldQuat);
      b.parent.getWorldQuaternion(tmpParentWorldQuat);
      tmpWorldAxis.copy(axisChar).applyQuaternion(tmpRootWorldQuat).normalize();
      tmpLocalAxis.copy(tmpWorldAxis).applyQuaternion(tmpParentWorldQuat.invert()).normalize();
    }
    tmpDQ.setFromAxisAngle(tmpLocalAxis, rad);
    b.quaternion.premultiply(tmpDQ);
  }

  // Translate `Hips` in character-space meters (+Y=Up, +Z=Forward) using precomputed `hipsParentInvMat`
  const hipsInvE = hipsParentInvMat.elements;
  function shiftHips(dx, dy, dz) {
    const hips = bones.Hips;
    if (!hips || !hips.parent) return;
    if (!Number.isFinite(dx) || !Number.isFinite(dy) || !Number.isFinite(dz)) return;
    if (Math.abs(dx) < 1e-5 && Math.abs(dy) < 1e-5 && Math.abs(dz) < 1e-5) return;
    hips.position.x += hipsInvE[0] * dx + hipsInvE[4] * dy + hipsInvE[8] * dz;
    hips.position.y += hipsInvE[1] * dx + hipsInvE[5] * dy + hipsInvE[9] * dz;
    hips.position.z += hipsInvE[2] * dx + hipsInvE[6] * dy + hipsInvE[10] * dz;
  }

  function applyHeadLook(headYaw, headPitch) {
    if (!Number.isFinite(headYaw)) headYaw = 0;
    if (!Number.isFinite(headPitch)) headPitch = 0;
    if (Math.abs(headYaw) > 1e-4 || Math.abs(headPitch) > 1e-4) {
      rot('Neck', AXIS_Y, headYaw * 0.35);
      rot('Head', AXIS_Y, headYaw * 0.65);
      rot('Head', AXIS_X, headPitch);
    }
  }

  function applyBlink(t, phaseOffset, blink) {
    if (!parts.eyes) return;
    const safeT = Number.isFinite(t) ? t : 0;
    const safePhase = Number.isFinite(phaseOffset) ? phaseOffset : 0;
    const bCycle = ((safeT + safePhase * 0.7) % 3.4 + 3.4) % 3.4;
    const eyeVis = blink ? !(bCycle > 3.26 && bCycle < 3.36) : true;
    for (let i = 0; i < parts.eyes.length; i++) {
      const m = parts.eyes[i];
      if (!m.userData.__face2dHidden) m.visible = eyeVis;
    }
  }

  // Curl fingers cleanly into a natural fist/grip while arms are still in clean T-pose
  // (in T-pose, Left fingers extend +X with palm facing -Y -> AXIS_Z curls EVERY finger straight into the palm
  // regardless of where the arm is posed afterward!).
  function curlFingers(side, amount) {
    if (Math.abs(amount) < 1e-3) return;
    const sign = side === 'Left' ? -1 : 1;
    const names = ['Index', 'Middle', 'Ring', 'Pinky'];
    for (const f of names) {
      rot(`${side}Hand${f}1`, AXIS_Z, sign * amount * 1.15);
      rot(`${side}Hand${f}2`, AXIS_Z, sign * amount * 1.30);
      rot(`${side}Hand${f}3`, AXIS_Z, sign * amount * 0.95);
    }
    rot(`${side}HandThumb1`, AXIS_Y, -sign * amount * 0.55);
    rot(`${side}HandThumb2`, AXIS_Z, sign * amount * 0.75);
  }

  /**
   * Customize modular clothing colors, roughness, or part visibility on the fly!
   * Pass `null` or `'default'` to restore original texture atlas on a part.
   */
  function setOutfit(spec = {}) {
    const colorMap = {
      shirt: spec.shirt,
      pants: spec.pants,
      shoes: spec.shoes,
      shoesSecondary: spec.shoesSecondary,
      hair: spec.hair,
      hairSecondary: spec.hairSecondary,
      body: spec.skin,
    };
    for (const [partKey, val] of Object.entries(colorMap)) {
      if (val === undefined || !parts[partKey]) continue;
      for (const mesh of parts[partKey]) {
        if (val === null || val === 'default') {
          const orig = originalMaterials.get(mesh);
          if (orig) mesh.material = Array.isArray(orig) ? orig.map((m) => m.clone()) : orig.clone();
        } else {
          const mats = Array.isArray(mesh.material) ? mesh.material : [mesh.material];
          mats.forEach((m) => {
            if (m.isShaderMaterial && m.uniforms?.uColor?.value?.set) {
              m.uniforms.uColor.value.set(val);
              return;
            }
            if (!m.color) return;
            m.map = null;
            m.emissiveMap = null;
            if (m.emissive) m.emissive.setHex(0x000000);
            m.emissiveIntensity = 0.0;
            m.color.set(val);
            m.roughness = partKey === 'shoes' ? 0.46 : partKey === 'hair' ? 0.56 : 0.70;
            m.metalness = partKey === 'hairSecondary' ? 0.38 : 0.05;
            m.needsUpdate = true;
          });
        }
      }
    }
    const visMap = {
      hair: spec.showHair,
      hairSecondary: spec.showHair,
      shirt: spec.showShirt,
      pants: spec.showPants,
      shoes: spec.showShoes,
      shoesSecondary: spec.showShoes,
    };
    for (const [partKey, vis] of Object.entries(visMap)) {
      if (vis === undefined || !parts[partKey]) continue;
      parts[partKey].forEach((m) => { m.visible = Boolean(vis); });
    }
  }

  /**
   * Attach a 3D prop (glasses, hat, backpack, mug, baton) directly onto a Mixamo bone!
   * Handles automatic inverse-scale so props stay in real meters regardless of FBX bone scale.
   * Pass `lockUpright: true` for mugs/cups/lanterns so they always stay vertical (+Y up).
   */
  const attachedProps = [];
  function attachProp(boneName, obj3d, {
    position: p = [0, 0, 0],
    rotation: r = [0, 0, 0],
    scale: s = 1.0,
    lockUpright = false,
  } = {}) {
    const bone = bones[boneName];
    if (!bone) throw new Error(`Bone "${boneName}" not found in modular humanoid`);
    const anchor = new THREE.Group();
    anchor.position.set(p[0], p[1], p[2]);
    anchor.rotation.set(r[0], r[1], r[2]);
    anchor.scale.setScalar(s);
    anchor.add(obj3d);
    // Attach to `root` and sync transform to `bone` every frame in real character meters!
    root.add(anchor);
    const entry = {
      bone,
      anchor,
      offsetPos: new THREE.Vector3(...p),
      offsetQuat: new THREE.Quaternion().setFromEuler(new THREE.Euler(...r)),
      scale: s,
      lockUpright,
    };
    attachedProps.push(entry);
    syncAttachedProps();
    return anchor;
  }

  function detachProp(anchorOrObj) {
    const idx = attachedProps.findIndex(
      (e) => e.anchor === anchorOrObj || e.anchor.children.includes(anchorOrObj)
    );
    if (idx >= 0) {
      const [removed] = attachedProps.splice(idx, 1);
      if (removed.anchor.parent) removed.anchor.parent.remove(removed.anchor);
      return true;
    }
    return false;
  }

  const tmpBonePos = new THREE.Vector3();
  const tmpBoneQuat = new THREE.Quaternion();
  const tmpRootInvMat = new THREE.Matrix4();
  const tmpRootQuatInv = new THREE.Quaternion();
  const tmpPropFwd = new THREE.Vector3();
  const tmpUprightQuat = new THREE.Quaternion();

  function syncAttachedProps() {
    if (attachedProps.length === 0) return;
    root.updateWorldMatrix(true, false);
    tmpRootInvMat.copy(root.matrixWorld).invert();
    root.getWorldQuaternion(tmpRootQuatInv).invert();
    for (let i = 0; i < attachedProps.length; i++) {
      const item = attachedProps[i];
      item.bone.updateWorldMatrix(true, false);
      item.bone.getWorldPosition(tmpBonePos);
      item.bone.getWorldQuaternion(tmpBoneQuat);
      // Convert bone world pose into `root`'s clean upright meter frame
      tmpBonePos.applyMatrix4(tmpRootInvMat);
      tmpBoneQuat.premultiply(tmpRootQuatInv);
      // Apply offset in bone's clean orientation
      tmpPropOff.copy(item.offsetPos).applyQuaternion(tmpBoneQuat);
      item.anchor.position.copy(tmpBonePos).add(tmpPropOff);
      if (item.lockUpright) {
        // Keep +Y strictly vertical in character space, inheriting only yaw around +Y
        tmpPropFwd.set(0, 0, 1).applyQuaternion(tmpBoneQuat);
        const yaw = Math.atan2(tmpPropFwd.x, tmpPropFwd.z);
        tmpUprightQuat.setFromAxisAngle(AXIS_Y, yaw);
        item.anchor.quaternion.copy(tmpUprightQuat).multiply(item.offsetQuat);
      } else {
        item.anchor.quaternion.copy(tmpBoneQuat).multiply(item.offsetQuat);
      }
    }
  }

  // Analytical vertical leg drop so grounded poses (crouch/landing/walk) NEVER sink through y = 0!
  const THIGH_LEN = 0.42;
  const SHIN_LEN = 0.42;
  function exactLegDrop(thighRad, kneeRad) {
    // thighRad < 0 swings thigh forward; shin world pitch = thighRad + kneeRad
    const shinWorld = thighRad + kneeRad;
    return THIGH_LEN * (1 - Math.cos(thighRad)) + SHIN_LEN * (1 - Math.cos(shinWorld));
  }

  /**
   * Evaluate a 100% stateless procedural pose/motion cycle at timestamp `t`.
   * Presets: 'idle' | 'walk' | 'run' | 'wave' | 'sit' | 'talk' | 'jump'
   * Features contrapposto asymmetry, secondary forearm/wrist follow-through, and exact floor grounding.
   */
  function setPose(t, {
    pose = 'idle',
    speed = 1.0,
    headYaw = 0,
    headPitch = 0,
    blink = true,
    phaseOffset = 0,
    holdRightHand = false,
  } = {}) {
    resetAllBones();
    const safeT = Number.isFinite(t) ? t : 0;
    const safeSpeed = Number.isFinite(speed) ? speed : 1.0;
    const safePhase = Number.isFinite(phaseOffset) ? phaseOffset : 0;
    const lt = safeT * safeSpeed + safePhase;

    if (pose === 'idle') {
      // Natural human contrapposto (asymmetric weight shift + slow aperiodic breathing — ZERO robot bounce!)
      const inhale = 0.5 + 0.5 * Math.sin(lt * 1.45);              // slow ~4.3s natural breath cycle
      const slowDrift = Math.sin(lt * 0.62 + 0.7) * 0.5 + Math.sin(lt * 0.37) * 0.5;
      const microGlance = Math.sin(lt * 0.53) * 0.05 + Math.sin(lt * 0.29 + 1.2) * 0.04;

      // Subtle weight planted on Left leg, Right leg relaxed slightly outward & forward (shoulder-width stance!)
      const rThigh = -0.09, rKnee = 0.16;
      const standDrop = exactLegDrop(0.02, 0.04);
      shiftHips(0.028 + slowDrift * 0.012, -standDrop, 0);
      rot('Hips', AXIS_Z, -0.04 - slowDrift * 0.014);
      rot('Hips', AXIS_Y, -0.06);
      // Note: For legs pointing -Y, +AXIS_Z abducts Left leg OUTWARD (+X) and -AXIS_Z abducts Right leg OUTWARD (-X)!
      rot('LeftUpLeg', AXIS_Z, 0.065);
      rot('LeftUpLeg', AXIS_X, 0.02);
      rot('LeftLeg', AXIS_X, 0.04);
      rot('RightUpLeg', AXIS_Z, -0.085);
      rot('RightUpLeg', AXIS_Y, -0.14);
      rot('RightUpLeg', AXIS_X, rThigh);
      rot('RightLeg', AXIS_X, rKnee);
      rot('RightFoot', AXIS_X, -(rThigh + rKnee) * 0.85);

      // Counter-balanced upper torso + gentle chest inhale expansion
      rot('Spine', AXIS_Z, 0.032 + slowDrift * 0.012);
      rot('Spine', AXIS_X, 0.02 - inhale * 0.018);
      rot('Spine2', AXIS_Z, 0.015);
      rot('Spine2', AXIS_Y, 0.05);
      rot('Neck', AXIS_Y, headYaw * 0.35 + microGlance * 0.4);
      rot('Head', AXIS_Y, headYaw * 0.65 + microGlance * 0.6);
      rot('Head', AXIS_X, headPitch + inhale * 0.014);
      rot('Head', AXIS_Z, -0.025 + slowDrift * 0.015);

      // Curl fingers FIRST while arms are in clean T-pose, then lower arms with gravity!
      curlFingers('Left', 0.32);
      curlFingers('Right', holdRightHand ? 0.78 : 0.36);

      rot('LeftShoulder', AXIS_Z, inhale * 0.022);
      rot('LeftArm', AXIS_Z, -1.28 - inhale * 0.018);
      rot('LeftArm', AXIS_X, -0.04);
      rot('LeftForeArm', AXIS_X, -0.16 - inhale * 0.02);
      rot('LeftForeArm', AXIS_Y, -0.12);

      if (holdRightHand) {
        rot('RightShoulder', AXIS_Z, -inhale * 0.02);
        rot('RightArm', AXIS_Z, 1.15);
        rot('RightArm', AXIS_X, -0.34 - inhale * 0.018);
        rot('RightForeArm', AXIS_X, -1.20);
        rot('RightForeArm', AXIS_Y, 0.24);
      } else {
        rot('RightShoulder', AXIS_Z, -inhale * 0.022);
        rot('RightArm', AXIS_Z, 1.24 + inhale * 0.018);
        rot('RightArm', AXIS_X, -0.08);
        rot('RightForeArm', AXIS_X, -0.26 - inhale * 0.02);
        rot('RightForeArm', AXIS_Y, 0.14);
      }
    } else if (pose === 'walk') {
      // Fluid biomechanical gait with asymmetric push-off curve + delayed forearm follow-through!
      const rawW = lt * Math.PI * 2 * 0.96;
      const w = rawW + 0.12 * Math.sin(rawW * 2); // subtle acceleration on swing-through
      const s = Math.sin(w);
      const c = Math.cos(w);

      const lThigh = -s * 0.50 - 0.04;
      const rThigh = s * 0.50 - 0.04;
      const lKnee = 0.06 + Math.max(0, c * 0.62 + 0.22);
      const rKnee = 0.06 + Math.max(0, -c * 0.62 + 0.22);
      // Planted foot exact grounding (lowest foot touches y = 0 cleanly!)
      const minDrop = Math.min(exactLegDrop(lThigh, lKnee), exactLegDrop(rThigh, rKnee));
      shiftHips(Math.sin(w) * 0.022, -minDrop, 0);

      rot('Hips', AXIS_Y, -s * 0.10);
      rot('Hips', AXIS_Z, -s * 0.04);
      rot('Spine', AXIS_Y, s * 0.09);
      rot('Spine2', AXIS_Y, s * 0.09);
      rot('Spine', AXIS_X, 0.055);
      rot('Neck', AXIS_Y, -s * 0.07 + headYaw * 0.35);
      rot('Head', AXIS_Y, -s * 0.07 + headYaw * 0.65);
      rot('Head', AXIS_X, -0.045 + headPitch);

      rot('LeftUpLeg', AXIS_X, lThigh);
      rot('LeftLeg', AXIS_X, lKnee);
      rot('LeftFoot', AXIS_X, -(lThigh + lKnee) * 0.55 + Math.max(0, s) * 0.18);

      rot('RightUpLeg', AXIS_X, rThigh);
      rot('RightLeg', AXIS_X, rKnee);
      rot('RightFoot', AXIS_X, -(rThigh + rKnee) * 0.55 + Math.max(0, -s) * 0.18);

      // Curl fingers FIRST while arms are in clean T-pose!
      curlFingers('Left', 0.35);
      curlFingers('Right', 0.35);
      // Delayed forearm follow-through (phase lag -0.45 rad -> fluid human momentum!)
      const sLag = Math.sin(w - 0.45);
      rot('LeftArm', AXIS_Z, -1.24);
      rot('RightArm', AXIS_Z, 1.24);
      rot('LeftArm', AXIS_X, s * 0.44);
      rot('RightArm', AXIS_X, -s * 0.44);
      rot('LeftForeArm', AXIS_X, -0.22 - Math.max(0, -sLag) * 0.36);
      rot('RightForeArm', AXIS_X, -0.22 - Math.max(0, sLag) * 0.36);
    } else if (pose === 'run') {
      const w = lt * Math.PI * 2 * 1.55;
      const s = Math.sin(w);
      const c = Math.cos(w);
      const sLag = Math.sin(w - 0.42);
      const lThigh = -s * 0.88 - 0.14;
      const rThigh = s * 0.88 - 0.14;
      const lKnee = 0.22 + Math.max(0, c * 0.98 + 0.32);
      const rKnee = 0.22 + Math.max(0, -c * 0.98 + 0.32);
      const minDrop = Math.min(exactLegDrop(lThigh, lKnee), exactLegDrop(rThigh, rKnee));
      const flight = Math.max(0, Math.abs(Math.sin(w)) - 0.45) * 0.14;
      shiftHips(0, -minDrop + flight, 0);

      rot('Hips', AXIS_Y, -s * 0.15);
      rot('Spine', AXIS_X, 0.15);
      rot('Spine1', AXIS_X, 0.10);
      rot('Spine2', AXIS_Y, s * 0.18);
      rot('Neck', AXIS_X, -0.10);
      rot('Head', AXIS_X, -0.12 + headPitch);
      rot('Head', AXIS_Y, -s * 0.08 + headYaw);

      rot('LeftUpLeg', AXIS_X, lThigh);
      rot('LeftLeg', AXIS_X, lKnee);
      rot('LeftFoot', AXIS_X, -0.15 + Math.max(0, -s) * 0.35);

      rot('RightUpLeg', AXIS_X, rThigh);
      rot('RightLeg', AXIS_X, rKnee);
      rot('RightFoot', AXIS_X, -0.15 + Math.max(0, s) * 0.35);

      curlFingers('Left', 0.85);
      curlFingers('Right', 0.85);
      rot('LeftArm', AXIS_Z, -1.18);
      rot('RightArm', AXIS_Z, 1.18);
      rot('LeftArm', AXIS_X, s * 0.84 - 0.08);
      rot('RightArm', AXIS_X, -s * 0.84 - 0.08);
      rot('LeftForeArm', AXIS_X, -1.24 - Math.max(0, -sLag) * 0.28);
      rot('RightForeArm', AXIS_X, -1.24 - Math.max(0, sLag) * 0.28);
    } else if (pose === 'wave') {
      // Fluid hand-animated wave: PALM FACING FORWARD (+Z) toward viewer + wrist follow-through lag!
      const wag = Math.sin(lt * 7.2);
      const wagLag = Math.sin(lt * 7.2 - 0.65);     // elbow/wrist secondary lag = organic Pixar flow!
      const shoulderBob = Math.sin(lt * 3.6) * 0.015;
      shiftHips(0.025, -exactLegDrop(0.03, 0.06) + shoulderBob, 0);
      rot('Hips', AXIS_Z, -0.04);
      rot('LeftUpLeg', AXIS_Z, 0.04);
      rot('RightUpLeg', AXIS_Z, 0.05);
      rot('RightUpLeg', AXIS_X, -0.05);
      rot('RightLeg', AXIS_X, 0.10);

      rot('Spine', AXIS_Z, -0.06 - wag * 0.015);
      rot('Spine2', AXIS_Z, -0.04);
      rot('Neck', AXIS_Z, 0.07);
      rot('Head', AXIS_Z, 0.09 + wagLag * 0.035);
      rot('Head', AXIS_Y, headYaw);
      rot('Head', AXIS_X, -0.04 + headPitch);

      // Curl fingers FIRST while arms are in clean T-pose
      curlFingers('Left', 0.32);
      curlFingers('Right', 0.04);

      // Left arm naturally relaxed by side
      rot('LeftArm', AXIS_Z, -1.26);
      rot('LeftArm', AXIS_X, -0.06);
      rot('LeftForeArm', AXIS_X, -0.24);

      // Right arm raised gracefully up-and-out waving strictly side-to-side (X-Y plane, palm facing +Z!)
      rot('RightShoulder', AXIS_Z, -0.14);
      rot('RightArm', AXIS_Z, -0.42 + wag * 0.10);
      rot('RightArm', AXIS_X, -0.22);
      rot('RightForeArm', AXIS_Y, 1.42);                  // orient palm +Z BEFORE bending side-to-side
      rot('RightForeArm', AXIS_Z, -1.12 + wagLag * 0.34); // waves cleanly LEFT-RIGHT across viewer!
      rot('RightHand', AXIS_Z, wagLag * 0.20);
    } else if (pose === 'sit') {
      const inhale = 0.5 + 0.5 * Math.sin(lt * 1.45);
      shiftHips(0, -0.42, 0.04);
      rot('Spine', AXIS_X, 0.05 + inhale * 0.015);
      rot('Spine2', AXIS_X, 0.02);
      rot('Neck', AXIS_Y, headYaw * 0.35 + Math.sin(lt * 0.65) * 0.04);
      rot('Head', AXIS_Y, headYaw * 0.65 + Math.sin(lt * 0.65) * 0.06);
      rot('Head', AXIS_X, headPitch + inhale * 0.015);

      rot('LeftUpLeg', AXIS_X, -1.48);
      rot('RightUpLeg', AXIS_X, -1.48);
      rot('LeftUpLeg', AXIS_Z, -0.06);
      rot('RightUpLeg', AXIS_Z, 0.06);
      rot('LeftLeg', AXIS_X, 1.48);
      rot('RightLeg', AXIS_X, 1.48);
      rot('LeftFoot', AXIS_X, 0.02);
      rot('RightFoot', AXIS_X, 0.02);

      rot('LeftArm', AXIS_Z, -1.16);
      rot('RightArm', AXIS_Z, 1.16);
      rot('LeftArm', AXIS_X, -0.34);
      rot('RightArm', AXIS_X, -0.34);
      rot('LeftForeArm', AXIS_X, -0.68);
      rot('RightForeArm', AXIS_X, -0.68);
      curlFingers('Left', 0.38);
      curlFingers('Right', 0.38);
    } else if (pose === 'talk') {
      // Natural conversational gestures with aperiodic emphasis & secondary wrist follow-through!
      const g1 = Math.sin(lt * 3.2) * 0.65 + Math.sin(lt * 1.7 + 0.9) * 0.35;
      const g2 = Math.sin(lt * 2.7 + 1.6) * 0.65 + Math.sin(lt * 1.3) * 0.35;
      const g1Lag = Math.sin(lt * 3.2 - 0.5) * 0.65 + Math.sin(lt * 1.7 + 0.4) * 0.35;
      const nod = Math.sin(lt * 3.8) * 0.055;
      shiftHips(0.018, -exactLegDrop(0.03, 0.06), 0);
      rot('LeftUpLeg', AXIS_Z, 0.04);
      rot('RightUpLeg', AXIS_Z, 0.05);
      rot('RightUpLeg', AXIS_X, -0.05);
      rot('RightLeg', AXIS_X, 0.10);

      rot('Spine', AXIS_X, 0.04 + Math.sin(lt * 1.6) * 0.02);
      rot('Spine2', AXIS_Y, g2 * 0.10);
      rot('Neck', AXIS_Y, headYaw * 0.35 + g1 * 0.05);
      rot('Head', AXIS_Y, headYaw * 0.65 + g1 * 0.07);
      rot('Head', AXIS_X, nod + headPitch);

      rot('LeftArm', AXIS_Z, -1.08 + g1 * 0.11);
      rot('RightArm', AXIS_Z, 1.08 + g2 * 0.11);
      rot('LeftArm', AXIS_X, -0.28 - Math.max(0, g1) * 0.28);
      rot('RightArm', AXIS_X, -0.28 - Math.max(0, -g2) * 0.28);
      rot('LeftForeArm', AXIS_X, -1.02 - g1Lag * 0.30);
      rot('RightForeArm', AXIS_X, -1.02 + g2 * 0.28);
      rot('LeftForeArm', AXIS_Y, -0.26);
      rot('RightForeArm', AXIS_Y, 0.26);
      curlFingers('Left', 0.24);
      curlFingers('Right', 0.24);
    } else if (pose === 'jump') {
      // MASCULINE ATHLETIC / PARKOUR POWER LEAP — EXACT FLOOR GROUNDING (ZERO FEET SINKING!)
      // 1.45s cycle: explosive squat anticipation -> staggered parkour airborne stride -> heavy wide-stance landing!
      const period = 1.45;
      const u = ((lt % period) + period) % period / period;
      const smooth = (a, b, x) => {
        const k = clamp01((x - a) / (b - a));
        return k * k * (3 - 2 * k);
      };

      let crouch = 0, air = 0, land = 0;
      if (u < 0.24) {
        // Deep athletic anticipation crouch (smooth ease-in, snappy coil at u=0.22)
        crouch = Math.sin(smooth(0.0, 0.24, u) * Math.PI * 0.5);
      } else if (u < 0.72) {
        // Parabolic airborne phase (u=0.24 launch -> u=0.48 apex -> u=0.72 touchdown)
        const p = (u - 0.24) / 0.48;
        air = Math.sin(p * Math.PI);
        // Smooth launch transition from crouch -> air in first 12% of flight
        crouch = (1 - smooth(0.24, 0.31, u));
      } else {
        // Cushioned powerful athletic landing -> rise smoothly back to ready stance
        const p = (u - 0.72) / 0.28;
        land = Math.sin(Math.pow(p, 0.65) * Math.PI);
      }

      const groundBend = Math.max(crouch, land);
      // Wide masculine shoulder-width athletic stance (+AXIS_Z abducts Left OUT, -AXIS_Z abducts Right OUT!)
      const stanceWide = 0.11 + groundBend * 0.07;

      // Explosive asymmetric parkour split mid-air: Right knee drives chest-high, Left heel kicks sharply back!
      const rThigh = -(groundBend * 1.02) - air * 1.38;
      const rKnee  = groundBend * 1.68 + air * 1.72;
      const lThigh = -(groundBend * 1.02) + air * 0.50;
      const lKnee  = groundBend * 1.68 + air * 1.15;

      // EXACT ANALYTICAL GROUNDING: while grounded, soles stay glued cleanly to y = 0.000!
      const groundedDrop = Math.min(exactLegDrop(lThigh, lKnee), exactLegDrop(rThigh, rKnee));
      const airLift = air * 0.44;
      const hipY = air > 0.01 ? (airLift - groundedDrop * (1 - air)) : -groundedDrop;
      shiftHips(0, hipY, -groundBend * 0.07 + air * 0.06);

      // Powerful forward torso lean + strong athletic counter-torque!
      rot('Hips', AXIS_Y, air * 0.22);
      rot('Spine', AXIS_X, groundBend * 0.42 + air * 0.28);
      rot('Spine2', AXIS_Y, -air * 0.32);
      rot('Neck', AXIS_X, -groundBend * 0.22 - air * 0.16);
      rot('Head', AXIS_X, -groundBend * 0.16 - air * 0.10 + headPitch);
      rot('Head', AXIS_Y, headYaw + air * 0.12);

      rot('LeftUpLeg', AXIS_Z, stanceWide);
      rot('RightUpLeg', AXIS_Z, -stanceWide);
      rot('LeftUpLeg', AXIS_X, lThigh);
      rot('LeftLeg', AXIS_X, lKnee);
      rot('LeftFoot', AXIS_X, -(lThigh + lKnee) * (1 - air * 0.72) + air * 0.42);

      rot('RightUpLeg', AXIS_X, rThigh);
      rot('RightLeg', AXIS_X, rKnee);
      rot('RightFoot', AXIS_X, -(rThigh + rKnee) * (1 - air * 0.72) + air * 0.28);

      // Clench BOTH hands into tight athletic fists FIRST (while arms are in clean T-pose)!
      curlFingers('Left', 0.95);
      curlFingers('Right', 0.95);

      // MASCULINE POWER ARMS:
      //  - Crouch: both arms coil sharply BACK behind hips
      //  - Mid-air: LEFT arm uppercuts HIGH & FORWARD (tight fist!), RIGHT arm drives powerfully BACK with bent elbow!
      //  - Landing: heavy balanced athletic guard!
      rot('LeftArm', AXIS_Z, lerp(-1.22, -0.92, air));
      rot('LeftArm', AXIS_X, crouch * 0.85 - air * 2.15 - land * 0.55);
      rot('LeftForeArm', AXIS_X, -0.35 - crouch * 0.35 - air * 0.75 - land * 0.55);

      rot('RightArm', AXIS_Z, lerp(1.22, 0.98, air));
      rot('RightArm', AXIS_X, crouch * 0.85 + air * 0.92 - land * 0.55);
      rot('RightForeArm', AXIS_X, -0.35 - crouch * 0.35 - air * 1.35 - land * 0.55);
    }

    // Subtle deterministic natural eye blink (~every 3.4s)
    applyBlink(safeT, safePhase, blink);
    syncAttachedProps();
  }

  // ─────────────────────────────────────────────────────────────────────────────
  // UNIVERSAL MIXAMO MOCAP RETARGETER (.fbx & .glb) — 100% STATELESS DETERMINISTIC
  // ─────────────────────────────────────────────────────────────────────────────
  const clips = {};
  const fbxLoader = new FBXLoader();

  /**
   * Retarget a Mixamo-rigged AnimationClip from an FBX or GLB skeleton onto this humanoid.
   * Uses unified rest-alignment conjugacy: L_tgt(t) = O_parent^-1 * L_src(t) * O_bone
   *   - mode='hybrid' (default): preserves natural collarbone/spine bind posture while
   *     matching absolute Mixamo world poses on arms/hands/fingers/legs (zero A-pose ribcage clip!).
   *   - mode='absolute': matches absolute Mixamo world pose on every bone.
   *   - mode='delta': preserves bind pose delta on every bone.
   *   - inPlace='auto': strips linear XZ root-motion drift if travel > 15% of hip height,
   *     while preserving vertical hip bounce, lateral sway, and exposing `rootVelocity` (m/s).
   *   - autoFloor=true: computes one per-clip vertical calibration so planted soles kiss y=0.000
   *     without clamping mid-air flight frames.
   */
  function prepareRetargetSource(sourceRoot, mode) {
    sourceRoot.updateMatrixWorld(true);
    const srcBones = new Map();
    const srcRestWorldQuat = new Map();
    sourceRoot.traverse((o) => {
      const cn = normalizeBoneName(o.name);
      if (bones[cn] && (o.isBone || !srcBones.has(cn))) {
        srcBones.set(cn, o);
        const wq = new THREE.Quaternion();
        o.getWorldQuaternion(wq);
        srcRestWorldQuat.set(cn, wq);
      }
    });

    const srcHips = srcBones.get('Hips');
    const srcHipsParentWorldQuat = new THREE.Quaternion();
    const srcHipsRestPos = new THREE.Vector3(0, 100, 0);
    if (srcHips) {
      if (srcHips.parent) srcHips.parent.getWorldQuaternion(srcHipsParentWorldQuat);
      srcHips.getWorldPosition(srcHipsRestPos);
    }

    const offsetQuatMap = new Map();
    for (const cn of Object.keys(bones)) {
      const swq = srcRestWorldQuat.get(cn);
      const twq = restWorldQuat.get(cn);
      if (!swq || !twq) continue;
      const useDelta = mode === 'delta' || (mode === 'hybrid' && HYBRID_DELTA_BONES.has(cn));
      if (useDelta) {
        offsetQuatMap.set(cn, swq.clone().invert().multiply(twq));
      } else if (mode === 'hybrid') {
        const srcY = AXIS_Y.clone().applyQuaternion(swq).normalize();
        const tgtY = AXIS_Y.clone().applyQuaternion(twq).normalize();
        const qSwing = new THREE.Quaternion().setFromUnitVectors(srcY, tgtY);
        const swungSrc = qSwing.multiply(swq);
        offsetQuatMap.set(cn, swungSrc.invert().multiply(twq));
      } else {
        offsetQuatMap.set(cn, new THREE.Quaternion());
      }
    }
    const hipsParentOffset = srcHipsParentWorldQuat.clone().invert().multiply(hipsParentWorldQuat);
    return { srcHipsParentWorldQuat, srcHipsRestPos, offsetQuatMap, hipsParentOffset };
  }

  function retargetClip(sourceRoot, sourceClip, {
    name = null,
    mode = 'hybrid',
    inPlace = 'auto',
    hipScale = 'auto',
    autoFloor = true,
    groundOffset = 0,
    _preparedSource = null,
  } = {}) {
    const { srcHipsParentWorldQuat, srcHipsRestPos, offsetQuatMap, hipsParentOffset } =
      _preparedSource || prepareRetargetSource(sourceRoot, mode);

    // Leg-length ratio (e.g. GLB 1.005m / Mixamo 104.27cm ≈ 0.009638)
    const srcHipHeight = Math.max(1e-3, srcHipsRestPos.y);
    const tgtHipHeight = Math.max(1e-3, hipsRestPosRoot.y);
    const rawScaleRatio = hipScale === 'auto' ? (tgtHipHeight / srcHipHeight) : Number(hipScale);
    const scaleRatio = Number.isFinite(rawScaleRatio) && rawScaleRatio > 0 ? rawScaleRatio : (tgtHipHeight / srcHipHeight);

    const duration = Math.max(1e-4, sourceClip.duration || 0.001);
    const evaluatedTracks = []; // { bone, cleanName, prop: 'position'|'quaternion', interpolant, track }
    const clipTracks = [];
    const rootVelocity = { x: 0, y: 0, z: 0 };
    let isRootMotion = false;

    const qSrc = new THREE.Quaternion();
    const qOut = new THREE.Quaternion();
    const qPrev = new THREE.Quaternion();
    const vSrc = new THREE.Vector3();
    const vRoot = new THREE.Vector3();

    for (const tr of sourceClip.tracks) {
      const dotIdx = tr.name.lastIndexOf('.');
      if (dotIdx < 0) continue;
      const rawBone = tr.name.slice(0, dotIdx);
      const prop = tr.name.slice(dotIdx + 1);
      const cn = normalizeBoneName(rawBone);
      const tb = bones[cn];
      if (!tb) continue;

      if (prop === 'quaternion' && tr.values.length >= 4) {
        const oBone = offsetQuatMap.get(cn) || new THREE.Quaternion();
        let oParentInv;
        if (cn === 'Hips') {
          oParentInv = hipsParentOffset.clone().invert();
        } else {
          const parentCn = tb.parent?.isBone ? normalizeBoneName(tb.parent.name) : null;
          const oParent = (parentCn && offsetQuatMap.get(parentCn)) || new THREE.Quaternion();
          oParentInv = oParent.clone().invert();
        }

        const nKeys = tr.times.length;
        const outVals = new Float32Array(nKeys * 4);
        for (let k = 0; k < nKeys; k++) {
          qSrc.set(tr.values[k * 4], tr.values[k * 4 + 1], tr.values[k * 4 + 2], tr.values[k * 4 + 3]).normalize();
          qOut.copy(oParentInv).multiply(qSrc).multiply(oBone).normalize();
          // Ensure shortest-path hemisphere continuity between consecutive keyframes (zero 360° flip!)
          if (k > 0 && qPrev.dot(qOut) < 0) {
            qOut.x = -qOut.x; qOut.y = -qOut.y; qOut.z = -qOut.z; qOut.w = -qOut.w;
          }
          qPrev.copy(qOut);
          outVals[k * 4] = qOut.x;
          outVals[k * 4 + 1] = qOut.y;
          outVals[k * 4 + 2] = qOut.z;
          outVals[k * 4 + 3] = qOut.w;
        }
        const baked = new THREE.QuaternionKeyframeTrack(`${tb.name}.quaternion`, tr.times.slice(), outVals);
        clipTracks.push(baked);
        evaluatedTracks.push({ bone: tb, cleanName: cn, prop: 'quaternion', track: baked, interpolant: baked.createInterpolant() });
      } else if (prop === 'position' && cn === 'Hips' && tr.values.length >= 3) {
        const nKeys = tr.times.length;
        const vStart = new THREE.Vector3(tr.values[0], tr.values[1], tr.values[2]).applyQuaternion(srcHipsParentWorldQuat);
        const vEnd = new THREE.Vector3(
          tr.values[(nKeys - 1) * 3],
          tr.values[(nKeys - 1) * 3 + 1],
          tr.values[(nKeys - 1) * 3 + 2],
        ).applyQuaternion(srcHipsParentWorldQuat);
        const x0 = vStart.x, z0 = vStart.z;
        const dxTotal = vEnd.x - vStart.x;
        const dzTotal = vEnd.z - vStart.z;
        const travel = Math.hypot(dxTotal, dzTotal);
        isRootMotion = travel > srcHipHeight * 0.15;
        rootVelocity.x = (dxTotal * scaleRatio) / duration;
        rootVelocity.z = (dzTotal * scaleRatio) / duration;

        const stripXZDrift = inPlace === true || (inPlace === 'auto' && isRootMotion);
        const outVals = new Float32Array(nKeys * 3);
        const t0 = tr.times[0] || 0;
        const tSpan = Math.max(1e-5, (tr.times[nKeys - 1] || duration) - t0);

        for (let k = 0; k < nKeys; k++) {
          vSrc.set(tr.values[k * 3], tr.values[k * 3 + 1], tr.values[k * 3 + 2]).applyQuaternion(srcHipsParentWorldQuat);
          let rx, rz;
          if (stripXZDrift) {
            const u = (tr.times[k] - t0) / tSpan;
            rx = hipsRestPosRoot.x + (vSrc.x - (x0 + dxTotal * u)) * scaleRatio;
            rz = hipsRestPosRoot.z + (vSrc.z - (z0 + dzTotal * u)) * scaleRatio;
          } else {
            rx = hipsRestPosRoot.x + (vSrc.x - srcHipsRestPos.x) * scaleRatio;
            rz = hipsRestPosRoot.z + (vSrc.z - srcHipsRestPos.z) * scaleRatio;
          }
          const ry = vSrc.y * scaleRatio;
          vRoot.set(rx, ry, rz).applyMatrix4(hipsParentInvMat);
          outVals[k * 3] = vRoot.x;
          outVals[k * 3 + 1] = vRoot.y;
          outVals[k * 3 + 2] = vRoot.z;
        }
        const baked = new THREE.VectorKeyframeTrack(`${tb.name}.position`, tr.times.slice(), outVals);
        clipTracks.push(baked);
        evaluatedTracks.push({ bone: tb, cleanName: cn, prop: 'position', track: baked, interpolant: baked.createInterpolant() });
      }
    }

    const clipName = name || sourceClip.name || 'clip';
    const bakedClip = new THREE.AnimationClip(clipName, duration, clipTracks);
    const entry = {
      name: clipName,
      clip: bakedClip,
      duration,
      tracks: evaluatedTracks,
      rootVelocity,
      isRootMotion,
      floorShiftY: 0,
    };

    // Single per-clip floor calibration measured in root-local meters (immune to parent transforms!),
    // followed by explicit user `groundOffset` so autoFloor never cancels groundOffset.
    let totalShiftY = Number.isFinite(groundOffset) ? groundOffset : 0;
    const footEntries = Object.entries(footRestClearance);
    if (autoFloor && hipsBone && footEntries.length > 0) {
      let minSoleY = Infinity;
      const sampleCount = 32;
      const wp = new THREE.Vector3();
      const invRootMat = new THREE.Matrix4();
      root.updateWorldMatrix(true, false);
      invRootMat.copy(root.matrixWorld).invert();
      for (let s = 0; s <= sampleCount; s++) {
        const st = (s / sampleCount) * duration;
        resetAllBones();
        for (let i = 0; i < evaluatedTracks.length; i++) {
          const et = evaluatedTracks[i];
          const v = et.interpolant.evaluate(st);
          if (et.prop === 'quaternion') et.bone.quaternion.set(v[0], v[1], v[2], v[3]);
          else et.bone.position.set(v[0], v[1], v[2]);
        }
        for (let f = 0; f < footEntries.length; f++) {
          const [fn, clearance] = footEntries[f];
          bones[fn].updateWorldMatrix(true, false);
          bones[fn].getWorldPosition(wp).applyMatrix4(invRootMat);
          const soleY = wp.y - clearance;
          if (soleY < minSoleY) minSoleY = soleY;
        }
      }

      if (Number.isFinite(minSoleY) && Math.abs(minSoleY) < 0.35) {
        entry.floorShiftY = -minSoleY;
        totalShiftY += entry.floorShiftY;
      }
      resetAllBones();
      root.updateMatrixWorld(true);
    }

    if (Math.abs(totalShiftY) > 1e-6) {
      const hipsTrack = evaluatedTracks.find((et) => et.cleanName === 'Hips' && et.prop === 'position');
      if (hipsTrack) {
        const p0 = new THREE.Vector3(0, 0, 0).applyMatrix4(hipsParentInvMat);
        const p1 = new THREE.Vector3(0, totalShiftY, 0).applyMatrix4(hipsParentInvMat);
        const shiftLocal = new THREE.Vector3().subVectors(p1, p0);
        const vals = hipsTrack.track.values;
        for (let k = 0; k < vals.length; k += 3) {
          vals[k] += shiftLocal.x;
          vals[k + 1] += shiftLocal.y;
          vals[k + 2] += shiftLocal.z;
        }
        hipsTrack.interpolant = hipsTrack.track.createInterpolant();
      }
    }

    clips[clipName] = entry;
    return entry;
  }

  /**
   * Load and automatically retarget a single clip from a Mixamo `.fbx` or `.glb`/`.gltf` file.
   * Pass `clipName` (exact animation name) or `clipIndex` (default 0) for multi-clip packs.
   */
  async function loadClip(url, opts = {}) {
    const cleanUrl = url.split('?')[0].toLowerCase();
    const isFbx = opts.format ? opts.format === 'fbx' : cleanUrl.endsWith('.fbx');
    let srcRoot, anims;
    if (isFbx) {
      const fbx = await fbxLoader.loadAsync(url);
      srcRoot = fbx;
      anims = fbx.animations || [];
    } else {
      const gltfAnim = await loader.loadAsync(url);
      srcRoot = gltfAnim.scene;
      anims = gltfAnim.animations || [];
    }
    let srcClip = null;
    if (opts.clipName) {
      srcClip = anims.find((a) => a.name === opts.clipName) || null;
      if (!srcClip) throw new Error(`Animation clip "${opts.clipName}" not found in ${url} (available: ${anims.map(a => a.name).join(', ')})`);
    } else {
      const idx = opts.clipIndex ?? 0;
      srcClip = anims[idx];
      if (!srcClip) throw new Error(`No animation clip [${idx}] found in ${url}`);
    }
    const defaultName = opts.clipName || srcClip.name || cleanUrl.split('/').pop().replace(/\.(fbx|glb|gltf)$/i, '');
    return retargetClip(srcRoot, srcClip, { name: opts.name || defaultName, ...opts });
  }

  /**
   * Batch-load and retarget ALL (or selected `only: ['Idle_Loop', ...]`) clips from a multi-clip
   * animation `.glb` pack such as `/starter-mocap/quaternius_ual_basic_cc0.glb`.
   */
  async function loadClips(url, { only = null, ...opts } = {}) {
    const gltfAnim = await loader.loadAsync(url);
    const srcRoot = gltfAnim.scene;
    const anims = gltfAnim.animations || [];
    const allow = only ? new Set(only) : null;
    const prepared = prepareRetargetSource(srcRoot, opts.mode || 'hybrid');
    const loaded = {};
    for (const srcClip of anims) {
      if (allow && !allow.has(srcClip.name)) continue;
      loaded[srcClip.name] = retargetClip(srcRoot, srcClip, { name: srcClip.name, ...opts, _preparedSource: prepared });
    }
    return loaded;
  }

  function applyClipEntry(entry, t, { speed = 1.0, loop = true, phaseOffset = 0 } = {}) {
    const safeT = Number.isFinite(t) ? t : 0;
    const safeSpeed = Number.isFinite(speed) ? speed : 1.0;
    const safePhase = Number.isFinite(phaseOffset) ? phaseOffset : 0;
    const rawT = safeT * safeSpeed + safePhase;
    const dur = entry.duration;
    const evalT = loop ? (((rawT % dur) + dur) % dur) : Math.max(0, Math.min(dur, rawT));
    const tracks = entry.tracks;
    for (let i = 0; i < tracks.length; i++) {
      const et = tracks[i];
      const v = et.interpolant.evaluate(evalT);
      if (et.prop === 'quaternion') et.bone.quaternion.set(v[0], v[1], v[2], v[3]);
      else et.bone.position.set(v[0], v[1], v[2]);
    }
  }

  /**
   * Evaluate a loaded Mixamo mocap clip at timestamp `t` (100% stateless bit-exact deterministic!).
   */
  function setClipPose(clipOrName, t, {
    speed = 1.0,
    loop = true,
    phaseOffset = 0,
    headYaw = 0,
    headPitch = 0,
    blink = true,
  } = {}) {
    const entry = typeof clipOrName === 'string' ? clips[clipOrName] : clipOrName;
    if (!entry) throw new Error(`Clip "${clipOrName}" not loaded in modular humanoid`);
    resetAllBones();
    applyClipEntry(entry, t, { speed, loop, phaseOffset });
    applyHeadLook(headYaw, headPitch);
    applyBlink(t, phaseOffset, blink);
    syncAttachedProps();
  }

  const tmpBlendQuatA = new THREE.Quaternion();
  const tmpBlendQuatB = new THREE.Quaternion();

  /**
   * Smoothly crossfade between two loaded mocap clips (`alpha` in [0, 1]) — 100% stateless, zero per-frame allocs!
   */
  function blendClips(clipA, tA, clipB, tB, alpha, {
    speedA = 1.0,
    speedB = 1.0,
    loopA = true,
    loopB = true,
    headYaw = 0,
    headPitch = 0,
    blink = true,
  } = {}) {
    const u = clamp01(alpha);
    if (u <= 1e-4) return setClipPose(clipA, tA, { speed: speedA, loop: loopA, headYaw, headPitch, blink });
    if (u >= 1 - 1e-4) return setClipPose(clipB, tB, { speed: speedB, loop: loopB, headYaw, headPitch, blink });

    const eA = typeof clipA === 'string' ? clips[clipA] : clipA;
    const eB = typeof clipB === 'string' ? clips[clipB] : clipB;
    if (!eA || !eB) throw new Error('Both clips must be loaded for blendClips');

    // Evaluate A into pre-allocated flat typed-array scratch buffers (zero heap allocations)
    resetAllBones();
    applyClipEntry(eA, tA, { speed: speedA, loop: loopA });
    for (let i = 0; i < allBones.length; i++) {
      const b = allBones[i];
      const p3 = i * 3;
      const q4 = i * 4;
      blendPosBuf[p3] = b.position.x;
      blendPosBuf[p3 + 1] = b.position.y;
      blendPosBuf[p3 + 2] = b.position.z;
      blendQuatBuf[q4] = b.quaternion.x;
      blendQuatBuf[q4 + 1] = b.quaternion.y;
      blendQuatBuf[q4 + 2] = b.quaternion.z;
      blendQuatBuf[q4 + 3] = b.quaternion.w;
    }
    // Evaluate B, then SLERP/LERP from A -> B
    resetAllBones();
    applyClipEntry(eB, tB, { speed: speedB, loop: loopB });
    for (let i = 0; i < allBones.length; i++) {
      const b = allBones[i];
      const p3 = i * 3;
      const q4 = i * 4;
      const ax = blendPosBuf[p3], ay = blendPosBuf[p3 + 1], az = blendPosBuf[p3 + 2];
      const bp = b.position;
      if (ax !== bp.x || ay !== bp.y || az !== bp.z) {
        bp.x = ax + (bp.x - ax) * u;
        bp.y = ay + (bp.y - ay) * u;
        bp.z = az + (bp.z - az) * u;
      }
      const qax = blendQuatBuf[q4], qay = blendQuatBuf[q4 + 1], qaz = blendQuatBuf[q4 + 2], qaw = blendQuatBuf[q4 + 3];
      const bq = b.quaternion;
      const dot = Math.abs(qax * bq.x + qay * bq.y + qaz * bq.z + qaw * bq.w);
      if (dot < 0.9999999) {
        tmpBlendQuatA.set(qax, qay, qaz, qaw);
        tmpBlendQuatB.copy(bq);
        bq.copy(tmpBlendQuatA).slerp(tmpBlendQuatB, u);
      }
    }

    applyHeadLook(headYaw, headPitch);
    applyBlink(tA, 0, blink);
    syncAttachedProps();
  }

  function dispose() {
    attachedProps.length = 0;
    if (root.parent) root.parent.remove(root);
    const disposed = new Set();
    const disposeMat = (m) => {
      if (m && !disposed.has(m)) {
        disposed.add(m);
        m.dispose();
      }
    };
    root.traverse((o) => {
      if (o.geometry) o.geometry.dispose();
      if (o.material) {
        const mats = Array.isArray(o.material) ? o.material : [o.material];
        for (const m of mats) disposeMat(m);
      }
    });
    for (const orig of originalMaterials.values()) {
      const mats = Array.isArray(orig) ? orig : [orig];
      for (const m of mats) disposeMat(m);
    }
    originalMaterials.clear();
  }

  if (outfit) setOutfit(outfit);
  setPose(0, { pose: 'idle' });

  return {
    object: root,
    gltf,
    bones,
    parts,
    clips,
    resetPose: resetAllBones,
    setOutfit,
    attachProp,
    detachProp,
    setPose,
    retargetClip,
    loadClip,
    loadClips,
    setClipPose,
    blendClips,
    dispose,
  };
}
