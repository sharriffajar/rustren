/**
 * three-kit/blocks/mascot_agy.mjs — Official 3D Antigravity Mascot ("AGY") rig.
 * Glossy pearl-white pod head, curved 512x256 OLED visor with 5 expressive moods
 * ('idle' | 'coding' | 'thinking' | 'boost' | 'celebrate' | 'cta_happy'),
 * Google blue/green ear-pods, floating halo crown + yellow gem, sleek pearl torso
 * with bundled real Google Antigravity PNG logo decal, repulsor thruster + cyan
 * floor under-glow, detached floating pearl hands, holographic mini-keyboard,
 * Google 4-color orbital rings, soft circular bokeh Zero-G orbs, and contact shadow.
 *
 * 100% stateless & multi-worker deterministic: every animation is a pure f(t).
 */
import * as THREE from 'three';

function mulberry32(seed) {
  let a = seed >>> 0;
  return () => {
    a |= 0;
    a = (a + 0x6d2b79f5) | 0;
    let t = Math.imul(a ^ (a >>> 15), 1 | a);
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

function makeContactShadowDisc(radius, alpha = 0.56) {
  const c = document.createElement('canvas');
  c.width = 128;
  c.height = 128;
  const ctx = c.getContext('2d');
  const g = ctx.createRadialGradient(64, 64, 8, 64, 64, 60);
  g.addColorStop(0, `rgba(6,4,14,${alpha})`);
  g.addColorStop(0.55, `rgba(6,4,14,${(alpha * 0.45).toFixed(2)})`);
  g.addColorStop(1, 'rgba(6,4,14,0)');
  ctx.fillStyle = g;
  ctx.fillRect(0, 0, 128, 128);
  const tex = new THREE.CanvasTexture(c);
  tex.colorSpace = THREE.SRGBColorSpace;
  tex.needsUpdate = true;
  const mat = new THREE.MeshBasicMaterial({ map: tex, transparent: true, depthWrite: false });
  const geo = new THREE.PlaneGeometry(radius * 2, radius * 2);
  const mesh = new THREE.Mesh(geo, mat);
  mesh.rotation.x = -Math.PI / 2;
  return { mesh, geo, mat, tex };
}

function makeOrbTexture() {
  const c = document.createElement('canvas');
  c.width = 64;
  c.height = 64;
  const ctx = c.getContext('2d');
  const g = ctx.createRadialGradient(32, 32, 2, 32, 32, 30);
  g.addColorStop(0, 'rgba(255,255,255,1)');
  g.addColorStop(0.45, 'rgba(255,255,255,0.75)');
  g.addColorStop(1, 'rgba(255,255,255,0)');
  ctx.fillStyle = g;
  ctx.fillRect(0, 0, 64, 64);
  const tex = new THREE.CanvasTexture(c);
  tex.colorSpace = THREE.SRGBColorSpace;
  tex.needsUpdate = true;
  return tex;
}

function loadImage(url) {
  return new Promise((resolve, reject) => {
    const img = new Image();
    img.crossOrigin = 'anonymous';
    img.onload = () => resolve(img);
    img.onerror = () => reject(new Error(`mascot_agy: failed to load logo image "${url}"`));
    img.src = url;
  });
}

export function agyMoodRingMultiplier(mood) {
  if (mood === 'boost') return 3.2;
  if (mood === 'celebrate') return 2.5;
  if (mood === 'thinking') return 1.8;
  if (mood === 'coding') return 1.3;
  return 1.0;
}

/**
 * Create a self-contained, multi-worker-deterministic AGY 3D Antigravity Mascot.
 * Awaits the chest logo PNG texture so callers can immediately render frame 0 cleanly.
 */
export async function createAgyMascot({
  position = [0, 0, 0],
  rotationY = 0,
  scale = 0.45,
  baseHoverY = 0.88,
  logoUrl = new URL('../assets/agy_logo.png', import.meta.url).href,
  ring1Radius = 1.54,
  ring2Radius = 1.80,
  showUnderGlow = true,
  showShadow = true,
  shadowRadius = 0.74,
  shadowAlpha = 0.56,
  showParticles = true,
  particleCount = 44,
  seed = 20260417,
  defaultMood = 'idle',
  castShadow = true,
  receiveShadow = true,
} = {}) {
  const disposables = [];
  const track = (x) => { disposables.push(x); return x; };

  const root = new THREE.Group();
  root.position.set(position[0], position[1], position[2]);
  root.rotation.y = rotationY;

  let shadow = null;
  if (showShadow) {
    shadow = makeContactShadowDisc(shadowRadius, shadowAlpha);
    shadow.mesh.position.set(0.03, 0.005, 0.02);
    root.add(shadow.mesh);
    track(shadow.geo);
    track(shadow.mat);
    track(shadow.tex);
  }

  let underGlow = null;
  if (showUnderGlow) {
    underGlow = new THREE.PointLight(0x38bdf8, 1.8, 4.2);
    underGlow.position.set(0, 0.24, 0.14);
    root.add(underGlow);
  }

  const mascotRoot = new THREE.Group();
  mascotRoot.scale.setScalar(scale);
  mascotRoot.position.set(0, baseHoverY, 0);
  root.add(mascotRoot);

  // Materials
  const pearlMat = track(new THREE.MeshStandardMaterial({
    color: 0xf8fafc,
    roughness: 0.22,
    metalness: 0.12,
  }));
  const darkTrimMat = track(new THREE.MeshStandardMaterial({
    color: 0x1e293b,
    roughness: 0.35,
    metalness: 0.55,
  }));
  const gColors = [0x4285F4, 0xEA4335, 0xFBBC05, 0x34A853];
  const gMats = gColors.map((hex) => track(new THREE.MeshStandardMaterial({
    color: hex,
    emissive: hex,
    emissiveIntensity: 0.48,
    roughness: 0.28,
    metalness: 0.20,
  })));

  // Dynamic Curved OLED Visor CanvasTexture (512x256)
  const faceCanvas = document.createElement('canvas');
  faceCanvas.width = 512;
  faceCanvas.height = 256;
  const fctx = faceCanvas.getContext('2d');
  const faceTex = track(new THREE.CanvasTexture(faceCanvas));
  faceTex.colorSpace = THREE.SRGBColorSpace;

  let lastFaceKey = '';
  function drawVisorFace(mood, t, gazeX = 0, gazeY = 0, blinkAmt = 0) {
    const qGX = Math.round(gazeX * 20) / 20;
    const qGY = Math.round(gazeY * 20) / 20;
    const qBlink = Math.round(blinkAmt * 12) / 12;
    let animPart = '';
    if (mood === 'coding') {
      animPart = Math.sin(t * 8) > -0.25 ? '1' : '0';
    } else if (mood === 'thinking' || mood === 'celebrate') {
      animPart = String(Math.round(t * 30));
    }
    const faceKey = `${mood}|${qGX}|${qGY}|${qBlink}|${animPart}`;
    if (faceKey === lastFaceKey) return;
    lastFaceKey = faceKey;

    fctx.fillStyle = '#070B14';
    fctx.fillRect(0, 0, 512, 256);

    const grad = fctx.createLinearGradient(0, 0, 0, 256);
    grad.addColorStop(0, 'rgba(66,133,244,0.18)');
    grad.addColorStop(0.5, 'rgba(7,11,20,0)');
    grad.addColorStop(1, 'rgba(52,168,83,0.15)');
    fctx.fillStyle = grad;
    fctx.fillRect(0, 0, 512, 256);

    const ox = qGX * 26;
    const oy = qGY * 14;
    const lx = 188 + ox;
    const rx = 324 + ox;
    const cy = 126 + oy;

    fctx.save();
    if (mood === 'boost' || mood === 'cta_happy') {
      fctx.strokeStyle = '#60A5FA';
      fctx.shadowColor = '#4285F4';
      fctx.shadowBlur = 22;
      fctx.lineWidth = 14;
      fctx.lineCap = 'round';
      [lx, rx].forEach((ex) => {
        fctx.beginPath();
        fctx.arc(ex, cy + 16, 28, Math.PI * 1.15, Math.PI * 1.85);
        fctx.stroke();
      });
      fctx.shadowBlur = 14;
      fctx.fillStyle = 'rgba(234,67,53,0.58)';
      fctx.beginPath(); fctx.ellipse(lx - 36, cy + 28, 18, 10, 0, 0, Math.PI * 2); fctx.fill();
      fctx.beginPath(); fctx.ellipse(rx + 36, cy + 28, 18, 10, 0, 0, Math.PI * 2); fctx.fill();
    } else if (mood === 'thinking') {
      const cols = ['#4285F4', '#EA4335', '#FBBC05', '#34A853'];
      for (let i = 0; i < 4; i++) {
        const ang = t * 4.5 + (i * Math.PI) / 2;
        const dx = 256 + Math.cos(ang) * 62;
        const dy = 128 + Math.sin(ang) * 26;
        fctx.fillStyle = cols[i];
        fctx.shadowColor = cols[i];
        fctx.shadowBlur = 20;
        fctx.beginPath();
        fctx.arc(dx, dy, 13 + Math.sin(t * 6 + i) * 3, 0, Math.PI * 2);
        fctx.fill();
      }
    } else if (mood === 'coding') {
      fctx.font = '800 76px monospace';
      fctx.textAlign = 'center';
      fctx.textBaseline = 'middle';
      fctx.fillStyle = '#34D399';
      fctx.shadowColor = '#10B981';
      fctx.shadowBlur = 22;
      fctx.fillText('>', lx, cy);
      const blinkCur = Math.sin(t * 8) > -0.25 ? '_' : '';
      fctx.fillText(blinkCur, rx, cy + 4);
    } else if (mood === 'celebrate') {
      fctx.fillStyle = '#FBBC05';
      fctx.shadowColor = '#F59E0B';
      fctx.shadowBlur = 24;
      [lx, rx].forEach((ex, idx) => {
        fctx.save();
        fctx.translate(ex, cy);
        fctx.rotate(t * (idx === 0 ? 2.4 : -2.4));
        fctx.beginPath();
        for (let k = 0; k < 8; k++) {
          const r = k % 2 === 0 ? 33 : 13;
          const a = (k * Math.PI) / 4;
          if (k === 0) fctx.moveTo(Math.cos(a) * r, Math.sin(a) * r);
          else fctx.lineTo(Math.cos(a) * r, Math.sin(a) * r);
        }
        fctx.closePath();
        fctx.fill();
        fctx.restore();
      });
    } else {
      const h = Math.max(6, 56 * (1 - qBlink));
      fctx.fillStyle = '#60A5FA';
      fctx.shadowColor = '#4285F4';
      fctx.shadowBlur = 24;
      [lx, rx].forEach((ex) => {
        const w = 32;
        const r = Math.min(w / 2, h / 2);
        fctx.beginPath();
        fctx.moveTo(ex - w / 2 + r, cy - h / 2);
        fctx.lineTo(ex + w / 2 - r, cy - h / 2);
        fctx.quadraticCurveTo(ex + w / 2, cy - h / 2, ex + w / 2, cy - h / 2 + r);
        fctx.lineTo(ex + w / 2, cy + h / 2 - r);
        fctx.quadraticCurveTo(ex + w / 2, cy + h / 2, ex + w / 2 - r, cy + h / 2);
        fctx.lineTo(ex - w / 2 + r, cy + h / 2);
        fctx.quadraticCurveTo(ex - w / 2, cy + h / 2, ex - w / 2, cy + h / 2 - r);
        fctx.lineTo(ex - w / 2, cy - h / 2 + r);
        fctx.quadraticCurveTo(ex - w / 2, cy - h / 2, ex - w / 2 + r, cy - h / 2);
        fctx.closePath();
        fctx.fill();

        if (qBlink < 0.5) {
          fctx.shadowBlur = 0;
          fctx.fillStyle = '#FFFFFF';
          fctx.beginPath();
          fctx.arc(ex - 6, cy - h * 0.22, 6, 0, Math.PI * 2);
          fctx.fill();
          fctx.fillStyle = '#60A5FA';
          fctx.shadowBlur = 24;
        }
      });
    }
    fctx.restore();
    faceTex.needsUpdate = true;
  }

  // 1. Head Group
  const headGroup = new THREE.Group();
  headGroup.position.set(0, 1.05, 0);
  mascotRoot.add(headGroup);

  const headShell = new THREE.Mesh(track(new THREE.SphereGeometry(0.95, 28, 22)), pearlMat);
  headShell.scale.set(1.16, 0.94, 0.96);
  headShell.castShadow = castShadow;
  headShell.receiveShadow = receiveShadow;
  headGroup.add(headShell);

  const visorGeo = track(new THREE.SphereGeometry(
    0.91, 24, 18,
    -Math.PI * 0.34, Math.PI * 0.68,
    Math.PI * 0.28, Math.PI * 0.44
  ));
  const visorMat = track(new THREE.MeshStandardMaterial({
    map: faceTex,
    emissiveMap: faceTex,
    emissive: new THREE.Color(0xffffff),
    emissiveIntensity: 1.05,
    roughness: 0.12,
    metalness: 0.25,
  }));
  const visor = new THREE.Mesh(visorGeo, visorMat);
  visor.scale.set(1.16, 0.94, 1.02);
  visor.rotation.y = Math.PI / 2;
  visor.position.z = 0.04;
  headGroup.add(visor);

  const earGeo = track(new THREE.CylinderGeometry(0.24, 0.24, 0.16, 20));
  const earRingGeo = track(new THREE.TorusGeometry(0.22, 0.035, 10, 24));
  [-1.08, 1.08].forEach((ex, idx) => {
    const ear = new THREE.Mesh(earGeo, darkTrimMat);
    ear.rotation.z = Math.PI / 2;
    ear.position.set(ex, 0.02, 0);
    ear.castShadow = castShadow;
    headGroup.add(ear);
    const earRing = new THREE.Mesh(earRingGeo, gMats[idx === 0 ? 0 : 3]);
    earRing.rotation.y = Math.PI / 2;
    earRing.position.set(ex + (idx === 0 ? -0.07 : 0.07), 0.02, 0);
    headGroup.add(earRing);
  });

  const crownGroup = new THREE.Group();
  crownGroup.position.set(0, 1.18, 0);
  headGroup.add(crownGroup);
  const crownRing = new THREE.Mesh(track(new THREE.TorusGeometry(0.36, 0.045, 12, 32)), gMats[0]);
  crownRing.rotation.x = Math.PI / 2;
  crownGroup.add(crownRing);
  const crownGem = new THREE.Mesh(track(new THREE.OctahedronGeometry(0.14, 0)), gMats[2]);
  crownGem.position.y = 0.08;
  crownGroup.add(crownGem);

  // 2. Torso Group + Real Google Antigravity Chest Logo + Repulsor Thruster
  const torsoGroup = new THREE.Group();
  torsoGroup.position.set(0, -0.35, 0);
  mascotRoot.add(torsoGroup);

  const torsoCore = new THREE.Mesh(track(new THREE.CylinderGeometry(0.54, 0.68, 0.96, 28)), pearlMat);
  torsoCore.castShadow = castShadow;
  torsoCore.receiveShadow = receiveShadow;
  torsoGroup.add(torsoCore);

  const torsoCapTop = new THREE.Mesh(track(new THREE.SphereGeometry(0.54, 22, 14)), darkTrimMat);
  torsoCapTop.scale.set(1, 0.35, 1);
  torsoCapTop.position.y = 0.48;
  torsoGroup.add(torsoCapTop);

  let logoDecal = null;
  if (logoUrl) {
    const logoImg = await loadImage(logoUrl);
    const logoCanvas = document.createElement('canvas');
    logoCanvas.width = 256;
    logoCanvas.height = 256;
    const lctx = logoCanvas.getContext('2d');
    lctx.clearRect(0, 0, 256, 256);
    const nw = logoImg.naturalWidth || 256;
    const nh = logoImg.naturalHeight || 256;
    const fitScale = Math.min(228 / nw, 228 / nh);
    const dw = nw * fitScale;
    const dh = nh * fitScale;
    lctx.drawImage(logoImg, (256 - dw) * 0.5, (256 - dh) * 0.5, dw, dh);
    const logoTex = track(new THREE.CanvasTexture(logoCanvas));
    logoTex.colorSpace = THREE.SRGBColorSpace;
    logoTex.needsUpdate = true;

    const logoDecalGeo = track(new THREE.CylinderGeometry(0.585, 0.655, 0.56, 24, 1, true, -0.52, 1.04));
    const logoDecalMat = track(new THREE.MeshStandardMaterial({
      map: logoTex,
      emissiveMap: logoTex,
      emissive: new THREE.Color(0xffffff),
      emissiveIntensity: 0.38,
      transparent: true,
      alphaTest: 0.02,
      roughness: 0.22,
      metalness: 0.08,
      side: THREE.FrontSide,
      polygonOffset: true,
      polygonOffsetFactor: -1,
      polygonOffsetUnits: -1,
    }));
    logoDecal = new THREE.Mesh(logoDecalGeo, logoDecalMat);
    logoDecal.position.set(0, 0.02, 0.018);
    torsoGroup.add(logoDecal);
  }

  const thrusterBase = new THREE.Mesh(track(new THREE.CylinderGeometry(0.58, 0.36, 0.26, 24)), darkTrimMat);
  thrusterBase.position.y = -0.58;
  thrusterBase.castShadow = castShadow;
  torsoGroup.add(thrusterBase);
  const thrusterGlow = new THREE.Mesh(track(new THREE.TorusGeometry(0.38, 0.06, 12, 28)), gMats[0]);
  thrusterGlow.rotation.x = Math.PI / 2;
  thrusterGlow.position.y = -0.70;
  torsoGroup.add(thrusterGlow);

  // 3. Detached Magnetic Floating Pearl Hands
  const handGeo = track(new THREE.SphereGeometry(0.24, 20, 16));
  const leftHand = new THREE.Mesh(handGeo, pearlMat);
  leftHand.scale.set(0.95, 1.15, 0.85);
  leftHand.position.set(-1.18, -0.28, 0.25);
  leftHand.castShadow = castShadow;
  mascotRoot.add(leftHand);

  const rightHand = new THREE.Mesh(handGeo, pearlMat);
  rightHand.scale.set(0.95, 1.15, 0.85);
  rightHand.position.set(1.18, -0.28, 0.25);
  rightHand.castShadow = castShadow;
  mascotRoot.add(rightHand);

  // 4. Holographic Floating Mini-Keyboard (shown during 'coding' mood)
  const holoGroup = new THREE.Group();
  holoGroup.position.set(0, -0.58, 1.08);
  holoGroup.rotation.x = -0.35;
  holoGroup.visible = false;
  mascotRoot.add(holoGroup);

  const holoMat = track(new THREE.MeshBasicMaterial({
    color: 0x38bdf8,
    transparent: true,
    opacity: 0.28,
    side: THREE.DoubleSide,
  }));
  holoGroup.add(new THREE.Mesh(track(new THREE.PlaneGeometry(1.75, 0.62)), holoMat));

  const keyGeo = track(new THREE.BoxGeometry(0.18, 0.11, 0.02));
  const holoKeys = [];
  for (let r = 0; r < 3; r++) {
    for (let c = 0; c < 7; c++) {
      const kMat = track(new THREE.MeshBasicMaterial({
        color: r === 0 ? 0x4285F4 : 0x34D399,
        transparent: true,
        opacity: 0.78,
      }));
      const km = new THREE.Mesh(keyGeo, kMat);
      km.position.set(-0.66 + c * 0.22, 0.16 - r * 0.16, 0.02);
      holoGroup.add(km);
      holoKeys.push(km);
    }
  }

  // 5. Google 4-Color Levitating Orbital Rings
  const orbitGroup = new THREE.Group();
  orbitGroup.position.set(0, 0.35, 0);
  mascotRoot.add(orbitGroup);

  const ring1 = new THREE.Group();
  ring1.rotation.set(0.42, 0, 0.28);
  const r1Mat = track(new THREE.MeshStandardMaterial({
    color: 0x4285F4,
    emissive: 0x4285F4,
    emissiveIntensity: 0.62,
    transparent: true,
    opacity: 0.82,
  }));
  const r1Mesh = new THREE.Mesh(track(new THREE.TorusGeometry(ring1Radius, 0.028, 10, 44)), r1Mat);
  r1Mesh.rotation.x = Math.PI / 2;
  ring1.add(r1Mesh);
  const orbGeo = track(new THREE.SphereGeometry(0.115, 14, 12));
  for (let i = 0; i < 4; i++) {
    const orb = new THREE.Mesh(orbGeo, gMats[i]);
    const a = (i * Math.PI) / 2;
    orb.position.set(Math.cos(a) * ring1Radius, 0, Math.sin(a) * ring1Radius);
    ring1.add(orb);
  }
  orbitGroup.add(ring1);

  const ring2 = new THREE.Group();
  ring2.rotation.set(-0.38, 0, -0.35);
  const r2Mat = track(new THREE.MeshStandardMaterial({
    color: 0x34A853,
    emissive: 0x34A853,
    emissiveIntensity: 0.50,
    transparent: true,
    opacity: 0.58,
  }));
  const r2Mesh = new THREE.Mesh(track(new THREE.TorusGeometry(ring2Radius, 0.022, 10, 44)), r2Mat);
  r2Mesh.rotation.x = Math.PI / 2;
  ring2.add(r2Mesh);
  orbitGroup.add(ring2);

  // 6. Soft Circular Rising Bokeh Zero-G Orbs (stateless pure f(t))
  let particles = null;
  let pGeo = null;
  let pBaseY = null;
  let pSpd = null;
  if (showParticles && particleCount > 0) {
    const orbTex = track(makeOrbTexture());
    const rand = mulberry32(seed);
    pGeo = track(new THREE.BufferGeometry());
    const pPos = new Float32Array(particleCount * 3);
    const pCol = new Float32Array(particleCount * 3);
    pBaseY = new Float32Array(particleCount);
    pSpd = new Float32Array(particleCount);
    const tmpC = new THREE.Color();
    for (let i = 0; i < particleCount; i++) {
      const rad = 1.25 + rand() * 1.15;
      const ang = rand() * Math.PI * 2;
      pBaseY[i] = rand() * 3.6;
      pSpd[i] = 0.55 + rand() * 0.75;
      pPos[i * 3] = Math.cos(ang) * rad;
      pPos[i * 3 + 1] = -1.25 + pBaseY[i];
      pPos[i * 3 + 2] = Math.sin(ang) * rad;
      tmpC.setHex(gColors[i % 4]);
      pCol[i * 3] = tmpC.r;
      pCol[i * 3 + 1] = tmpC.g;
      pCol[i * 3 + 2] = tmpC.b;
    }
    pGeo.setAttribute('position', new THREE.BufferAttribute(pPos, 3));
    pGeo.setAttribute('color', new THREE.BufferAttribute(pCol, 3));
    const pMat = track(new THREE.PointsMaterial({
      size: 0.085,
      map: orbTex,
      vertexColors: true,
      transparent: true,
      opacity: 0.85,
      depthWrite: false,
      blending: THREE.AdditiveBlending,
      sizeAttenuation: true,
    }));
    particles = new THREE.Points(pGeo, pMat);
    particles.position.set(0, 0.35, 0);
    mascotRoot.add(particles);
  }

  function setState(t, opts = {}) {
    const sec = Math.max(0, Number(t) || 0);
    const mood = opts.mood ?? defaultMood;
    const speaking = Boolean(opts.speaking);
    const isExtreme = Boolean(opts.isExtreme);
    const visible = opts.visible !== undefined ? Boolean(opts.visible) : true;

    let hoverLocalY = Math.sin(sec * 2.4) * 0.14;
    let tiltZ = Math.sin(sec * 1.5) * 0.045;
    let headRotY = 0.04;
    let headRotX = 0.0;
    let gazeX = 0.0;
    let gazeY = 0.0;

    if (isExtreme) {
      hoverLocalY = Math.sin(sec * 2.0) * 0.03;
      tiltZ = Math.sin(sec * 1.4) * 0.012;
      headRotY = 0.0;
      headRotX = -0.02;
    } else if (mood === 'boost') {
      hoverLocalY = 0.24 + Math.sin(sec * 7.5) * 0.10;
      tiltZ = Math.sin(sec * 4.0) * 0.08;
      headRotY = 0.06;
      headRotX = -0.05;
    } else if (mood === 'celebrate') {
      hoverLocalY = 0.14 + Math.abs(Math.sin(sec * 5.2)) * 0.24;
      tiltZ = Math.sin(sec * 5.2) * 0.12;
      headRotY = 0.08;
      headRotX = -0.06;
    } else if (mood === 'thinking') {
      hoverLocalY = Math.sin(sec * 1.6) * 0.10;
      tiltZ = 0.10 + Math.sin(sec * 1.2) * 0.035;
      headRotY = -0.18;
      headRotX = -0.04;
      gazeX = -0.32;
    } else if (mood === 'coding') {
      hoverLocalY = -0.04 + Math.sin(sec * 3.0) * 0.06;
      tiltZ = Math.sin(sec * 2.2) * 0.03;
      headRotY = -0.06;
      headRotX = 0.24;
      gazeY = 0.24;
    } else if (mood === 'cta_happy') {
      hoverLocalY = 0.08 + Math.sin(sec * 3.0) * 0.12;
      tiltZ = Math.sin(sec * 2.1) * 0.06;
      headRotY = 0.14;
      headRotX = -0.06;
    } else if (speaking) {
      hoverLocalY += Math.abs(Math.sin(sec * 8.5)) * 0.09;
      tiltZ = Math.sin(sec * 4.2) * 0.055;
      headRotY = 0.05;
      headRotX = Math.sin(sec * 8.5) * 0.035;
    }

    if (opts.gazeX !== undefined) gazeX = opts.gazeX;
    if (opts.gazeY !== undefined) gazeY = opts.gazeY;
    if (opts.headRotX !== undefined) headRotX = opts.headRotX;
    if (opts.headRotY !== undefined) headRotY = opts.headRotY;

    mascotRoot.position.y = baseHoverY + hoverLocalY * scale;
    mascotRoot.rotation.z = tiltZ;
    headGroup.rotation.y = headRotY;
    headGroup.rotation.x = headRotX;

    crownGroup.position.y = 1.18 + Math.sin(sec * 3.2) * 0.06;
    crownGroup.rotation.y = sec * 1.2;
    const thScale = mood === 'boost'
      ? 1.22 + Math.sin(sec * 18) * 0.12
      : 1.0 + Math.sin(sec * 6) * 0.06;
    thrusterGlow.scale.setScalar(thScale);
    if (underGlow) {
      underGlow.intensity = mood === 'boost' ? 3.2 : (mood === 'celebrate' ? 2.4 : 1.7);
    }

    holoGroup.visible = mood === 'coding';
    if (mood === 'coding') {
      for (let i = 0; i < holoKeys.length; i++) {
        holoKeys[i].material.opacity = ((Math.floor(sec * 12) + i) % 5 === 0) ? 1.0 : 0.42;
      }
    }

    if (mood === 'coding') {
      leftHand.position.set(-0.52 + Math.sin(sec * 14) * 0.12, -0.44 + Math.abs(Math.sin(sec * 18)) * 0.09, 0.92);
      rightHand.position.set(0.52 + Math.cos(sec * 15) * 0.12, -0.44 + Math.abs(Math.cos(sec * 19)) * 0.09, 0.92);
    } else if (mood === 'celebrate') {
      leftHand.position.set(-1.26, 0.85 + Math.sin(sec * 10) * 0.22, 0.22);
      rightHand.position.set(1.26, 0.85 + Math.cos(sec * 10) * 0.22, 0.22);
    } else if (mood === 'thinking') {
      leftHand.position.set(-1.12, -0.35 + Math.sin(sec * 2.0) * 0.06, 0.25);
      rightHand.position.set(0.45, 0.28 + Math.sin(sec * 2.5) * 0.04, 0.86);
    } else if (mood === 'boost') {
      leftHand.position.set(-1.32, -0.48 + Math.sin(sec * 12) * 0.06, -0.12);
      rightHand.position.set(1.32, -0.48 + Math.cos(sec * 12) * 0.06, -0.12);
    } else if (mood === 'cta_happy') {
      leftHand.position.set(-1.18, -0.24 + Math.sin(sec * 2.6) * 0.10, 0.25);
      rightHand.position.set(1.24 + Math.sin(sec * 8.0) * 0.14, 0.62 + Math.cos(sec * 8.0) * 0.12, 0.35);
    } else {
      const speakLift = speaking ? 0.12 : 0.0;
      leftHand.position.set(-1.18, -0.28 + speakLift + Math.sin(sec * 2.4 + 0.8) * 0.12, 0.25);
      rightHand.position.set(1.18, -0.28 + speakLift + Math.sin(sec * 2.4 + 2.2) * 0.12, 0.25);
    }

    const orbPhase = opts.orbitalPhase !== undefined ? opts.orbitalPhase : sec * agyMoodRingMultiplier(mood);
    ring1.rotation.y = orbPhase * 0.95;
    ring2.rotation.y = -orbPhase * 0.65;

    if (particles && pGeo) {
      const showP = opts.showParticles !== undefined ? Boolean(opts.showParticles) : (visible && !isExtreme);
      particles.visible = showP;
      if (showP) {
        const posAttr = pGeo.attributes.position;
        const span = 3.6;
        for (let i = 0; i < particleCount; i++) {
          const py = -1.25 + (((pBaseY[i] + sec * pSpd[i]) % span) + span) % span;
          posAttr.setY(i, py);
        }
        posAttr.needsUpdate = true;
      }
    }

    if (shadow) {
      const shScale = Math.max(0.65, 1.0 - hoverLocalY * 0.28);
      shadow.mesh.scale.setScalar(shScale);
    }

    if (visible) {
      const suppressBlink = Boolean(opts.suppressBlink || isExtreme);
      const blinkCycle = (sec + 0.65) % 3.6;
      const blinkAmt = (!suppressBlink && blinkCycle > 3.44)
        ? Math.sin(((blinkCycle - 3.44) / 0.16) * Math.PI)
        : 0;
      drawVisorFace(mood, sec, gazeX, gazeY, blinkAmt);
    }
  }

  setState(0, { mood: defaultMood });

  return {
    object: root,
    mascotRoot,
    headGroup,
    torsoGroup,
    crownGroup,
    logoDecal,
    leftHand,
    rightHand,
    holoGroup,
    orbitGroup,
    ring1,
    ring2,
    particles,
    underGlow,
    shadow: shadow ? shadow.mesh : null,
    setState,
    update(t) {
      setState(t, { mood: defaultMood });
    },
    dispose() {
      for (const item of disposables) {
        if (item && typeof item.dispose === 'function') item.dispose();
      }
    },
  };
}
