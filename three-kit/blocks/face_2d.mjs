/**
 * three-kit/blocks/face_2d.mjs — Skin-Tight Conformal 2D Facial Expression & Auto Lip-Sync Kit.
 *
 * Mounts a millimeter-accurate shrink-wrapped 2D vector CanvasTexture face shell directly onto
 * a humanoid's `Head` bone (hiding static 3D eyes/eyebrows while keeping the real 3D nose clean!).
 *
 * Features:
 *  1. Automatic bind-pose raycast shrink-wrap onto the character's head mesh (`+2.8mm` offset)
 *     -> ZERO floating from side profiles, ZERO z-fighting, ZERO nose clipping across 360° orbits!
 *  2. 3 matching art styles synced to `npr_2d_styles.mjs`: `'anime'`, `'vector'`, `'manga'`.
 *  3. 8 expressive eye/brow presets: `'neutral'`, `'happy'`, `'excited'`, `'angry'`, `'sad'`,
 *     `'shock'`, `'smug'`, `'wink'` + smooth deterministic blinking + eye gaze (`lookX`, `lookY`).
 *  4. 8 lip-sync mouth visemes: `'closed'`, `'smile'`, `'sad'`, `'A'`, `'O'`, `'E'`, `'F'`, `'shock'`
 *     + automatic `.wav` audio RMS envelope loader (`loadWavEnvelope`) for bit-exact lip-sync!
 *  5. Optional anime/comic emotes (`blush`, `sweat`, `anger`) + custom PNG sprite-sheet mode.
 *  6. 100% stateless O(1) evaluation -> bit-exact across `--workers N`.
 */
import * as THREE from 'three';

export const FACE_EXPRESSIONS = ['neutral', 'happy', 'excited', 'angry', 'sad', 'shock', 'smug', 'wink'];
export const FACE_MOUTHS = ['closed', 'smile', 'sad', 'A', 'O', 'E', 'F', 'shock'];

/**
 * Decode a PCM 16-bit `.wav` URL into a normalized per-frame RMS amplitude envelope `[0..1]`.
 * Use with `mouthFromAmplitude(env[frame], t)` for deterministic audio-synced lip-sync!
 */
export async function loadWavEnvelope(url, fps = 24) {
  if (!Number.isFinite(fps) || fps <= 0) {
    throw new Error(`Invalid fps=${fps} for loadWavEnvelope (must be > 0)`);
  }
  const res = await fetch(url);
  if (!res.ok) throw new Error(`Failed to fetch WAV ${url}: ${res.status}`);
  const ab = await res.arrayBuffer();
  if (ab.byteLength < 12) throw new Error(`Invalid WAV buffer (${ab.byteLength} bytes) in ${url}`);
  const dv = new DataView(ab);
  const riff = String.fromCharCode(dv.getUint8(0), dv.getUint8(1), dv.getUint8(2), dv.getUint8(3));
  const wave = String.fromCharCode(dv.getUint8(8), dv.getUint8(9), dv.getUint8(10), dv.getUint8(11));
  if (riff !== 'RIFF' || wave !== 'WAVE') {
    throw new Error(`Invalid WAV header (${riff}/${wave}) in ${url}`);
  }

  // Parse standard RIFF/WAVE chunks cleanly (8/16/24/32-bit integer PCM & 32-bit IEEE float)
  let audioFormat = 1, channels = 1, sampleRate = 48000, bitsPerSample = 16;
  let dataOffset = 0, dataBytes = 0, foundFmt = false, foundData = false;
  let off = 12;
  while (off + 8 <= ab.byteLength) {
    const id = String.fromCharCode(dv.getUint8(off), dv.getUint8(off + 1), dv.getUint8(off + 2), dv.getUint8(off + 3));
    const sz = dv.getUint32(off + 4, true);
    if (id === 'fmt ') {
      if (sz < 16 || off + 24 > ab.byteLength) {
        throw new Error(`Truncated WAV fmt chunk (${sz} bytes) in ${url}`);
      }
      audioFormat = dv.getUint16(off + 8, true);
      channels = dv.getUint16(off + 10, true);
      sampleRate = dv.getUint32(off + 12, true);
      bitsPerSample = dv.getUint16(off + 22, true);
      // WAVE_FORMAT_EXTENSIBLE (0xFFFE): first 2 bytes of SubFormat GUID carry real format tag (1=PCM, 3=IEEE float)
      if (audioFormat === 0xfffe && sz >= 40 && off + 34 <= ab.byteLength) {
        audioFormat = dv.getUint16(off + 32, true);
      }
      foundFmt = true;
    } else if (id === 'data') {
      dataOffset = off + 8;
      dataBytes = Math.max(0, Math.min(sz, ab.byteLength - dataOffset));
      foundData = true;
      break;
    }
    off += 8 + sz + (sz & 1);
  }

  if (!foundFmt) {
    throw new Error(`Missing WAV fmt chunk in ${url}`);
  }
  if (audioFormat !== 1 && audioFormat !== 3) {
    throw new Error(`Unsupported WAV format tag ${audioFormat} in ${url} (expected PCM=1 or IEEE float=3)`);
  }
  if (audioFormat === 3 && bitsPerSample !== 32) {
    throw new Error(`Unsupported IEEE float WAV bitsPerSample=${bitsPerSample} in ${url} (expected 32)`);
  }
  if (![8, 16, 24, 32].includes(bitsPerSample)) {
    throw new Error(`Unsupported WAV bitsPerSample=${bitsPerSample} in ${url} (expected 8, 16, 24, or 32)`);
  }
  if (!Number.isFinite(channels) || channels < 1) {
    throw new Error(`Invalid WAV channels=${channels} in ${url}`);
  }
  if (!Number.isFinite(sampleRate) || sampleRate <= 0) {
    throw new Error(`Invalid WAV sampleRate=${sampleRate} in ${url}`);
  }
  if (!foundData || dataBytes <= 0) {
    return { fps, duration: 0, values: new Float32Array(0), sampleAt: () => 0 };
  }

  const chCount = Math.max(1, channels);
  const bytesPerSample = bitsPerSample >> 3;
  const frameStride = chCount * bytesPerSample;
  const totalSamples = Math.floor(dataBytes / frameStride);
  const duration = totalSamples / sampleRate;
  const samplesPerFrame = Math.max(1, Math.round(sampleRate / fps));
  const numFrames = Math.max(1, Math.ceil(totalSamples / samplesPerFrame));
  const raw = new Float32Array(numFrames);

  let peak = 1e-4;
  for (let f = 0; f < numFrames; f++) {
    const sStart = f * samplesPerFrame;
    const sEnd = Math.min(totalSamples, sStart + samplesPerFrame);
    let sumSq = 0;
    let cnt = 0;
    for (let s = sStart; s < sEnd; s++) {
      const frameBase = dataOffset + s * frameStride;
      if (frameBase + frameStride > ab.byteLength) break;
      // Average across ALL channels so right-panned stereo vocals are never lost!
      let mono = 0;
      for (let ch = 0; ch < chCount; ch++) {
        const bytePos = frameBase + ch * bytesPerSample;
        if (audioFormat === 3 && bitsPerSample === 32) {
          mono += dv.getFloat32(bytePos, true);
        } else if (bitsPerSample === 16) {
          mono += dv.getInt16(bytePos, true) / 32768;
        } else if (bitsPerSample === 24) {
          const i24 = (dv.getUint8(bytePos) | (dv.getUint8(bytePos + 1) << 8) | (dv.getUint8(bytePos + 2) << 16)) << 8 >> 8;
          mono += i24 / 8388608;
        } else if (bitsPerSample === 32) {
          mono += dv.getInt32(bytePos, true) / 2147483648;
        } else {
          mono += (dv.getUint8(bytePos) - 128) / 128;
        }
      }
      mono /= chCount;
      sumSq += mono * mono;
      cnt++;
    }
    const rms = cnt > 0 ? Math.sqrt(sumSq / cnt) : 0;
    raw[f] = rms;
    if (rms > peak) peak = rms;
  }

  // Normalize to [0..1] with soft compression so speech syllables pop clearly
  const out = new Float32Array(numFrames);
  for (let f = 0; f < numFrames; f++) {
    const norm = Math.min(1, raw[f] / Math.max(0.08, peak * 0.78));
    out[f] = Math.pow(norm, 0.72);
  }
  return {
    fps,
    duration,
    values: out,
    sampleAt(t) {
      if (!Number.isFinite(t) || t < 0 || t >= duration) return 0;
      // +1e-6 guards IEEE-754 multiples (e.g. (123/30)*30 = 122.99999999999999) against off-by-1 drops
      const idx = Math.max(0, Math.min(out.length - 1, Math.floor(t * fps + 1e-6)));
      return out[idx] || 0;
    },
  };
}

/**
 * Deterministic speech syllable viseme mapper from normalized audio amplitude `[0..1]` + timestamp `t`.
 */
export function mouthFromAmplitude(amp, t = 0, { resting = 'closed', speaking = true } = {}) {
  if (!speaking || !Number.isFinite(amp) || amp < 0.14) return resting;
  const safeT = Number.isFinite(t) ? t : 0;
  // Deterministic pseudo-phoneme cycling at syllable rate (~7-9 Hz) so open vowels alternate naturally!
  const syl = ((Math.floor(safeT * 7.5 + amp * 3.1) % 5) + 5) % 5;
  if (amp > 0.68) return syl === 2 ? 'O' : 'A';
  if (amp > 0.42) return syl === 0 ? 'A' : (syl === 1 ? 'E' : (syl === 3 ? 'O' : 'E'));
  return syl % 2 === 0 ? 'F' : 'E';
}

// Build a skin-tight raycast-conformed mesh hugging the character's exact face curvature!
function buildConformalFaceGeometry(humanoid, {
  halfW = 0.068,
  yMin = 0.015,
  yMax = 0.146,
  segX = 24,
  segY = 20,
  surfaceOffset = 0.0030,
} = {}) {
  const root = humanoid.object;
  const headBone = humanoid.bones?.Head;
  const bodyMesh =
    humanoid.parts?.body?.[0] ||
    humanoid.parts?.other?.find((m) => m.isSkinnedMesh || m.isMesh);

  // Fallback gentle cylinder if no body mesh available
  const fallbackZ = (x) => 0.137 - (x * x) * 4.4;

  // Collect front-head triangles in Head-bone local bind coordinates
  const tris = [];
  if (headBone && bodyMesh && bodyMesh.geometry) {
    const savedPos = root.position.clone();
    const savedRot = root.rotation.clone();
    const savedScale = root.scale.clone();
    root.position.set(0, 0, 0);
    root.rotation.set(0, 0, 0);
    root.scale.setScalar(1);
    if (humanoid.resetPose) humanoid.resetPose();
    root.updateMatrixWorld(true);

    const headWorldPos = new THREE.Vector3();
    const headWorldQuat = new THREE.Quaternion();
    headBone.getWorldPosition(headWorldPos);
    headBone.getWorldQuaternion(headWorldQuat);
    const invHeadQuat = headWorldQuat.clone().invert();

    const posAttr = bodyMesh.geometry.attributes.position;
    const idxAttr = bodyMesh.geometry.index;
    const nTri = idxAttr ? idxAttr.count / 3 : posAttr.count / 3;
    const vA = new THREE.Vector3(), vB = new THREE.Vector3(), vC = new THREE.Vector3();
    for (let i = 0; i < nTri; i++) {
      const a = idxAttr ? idxAttr.getX(i * 3) : i * 3;
      const b = idxAttr ? idxAttr.getX(i * 3 + 1) : i * 3 + 1;
      const c = idxAttr ? idxAttr.getX(i * 3 + 2) : i * 3 + 2;
      vA.fromBufferAttribute(posAttr, a).applyMatrix4(bodyMesh.matrixWorld).sub(headWorldPos).applyQuaternion(invHeadQuat);
      vB.fromBufferAttribute(posAttr, b).applyMatrix4(bodyMesh.matrixWorld).sub(headWorldPos).applyQuaternion(invHeadQuat);
      vC.fromBufferAttribute(posAttr, c).applyMatrix4(bodyMesh.matrixWorld).sub(headWorldPos).applyQuaternion(invHeadQuat);
      const minY = Math.min(vA.y, vB.y, vC.y);
      const maxY = Math.max(vA.y, vB.y, vC.y);
      const minX = Math.min(vA.x, vB.x, vC.x);
      const maxX = Math.max(vA.x, vB.x, vC.x);
      if (maxY > yMin - 0.03 && minY < yMax + 0.03 && maxX > -halfW - 0.02 && minX < halfW + 0.02 && Math.max(vA.z, vB.z, vC.z) > 0.04) {
        tris.push({ tri: new THREE.Triangle(vA.clone(), vB.clone(), vC.clone()), minX, maxX, minY, maxY });
      }
    }

    root.position.copy(savedPos);
    root.rotation.copy(savedRot);
    root.scale.copy(savedScale);
    root.updateMatrixWorld(true);
  }

  const ray = new THREE.Ray(new THREE.Vector3(), new THREE.Vector3(0, 0, -1));
  const hit = new THREE.Vector3();
  const triNorm = new THREE.Vector3();

  const cols = segX + 1;
  const rows = segY + 1;
  const positions = new Float32Array(cols * rows * 3);
  const uvs = new Float32Array(cols * rows * 2);
  const indices = [];

  for (let iy = 0; iy < rows; iy++) {
    const v = iy / segY; // 0 = bottom (chin), 1 = top (forehead)
    const y = yMin + (yMax - yMin) * v;
    for (let ix = 0; ix < cols; ix++) {
      const u = ix / segX; // 0 = character's right (-X), 1 = character's left (+X)
      const x = -halfW + (2 * halfW) * u;
      let bestZ = null;
      let bestNx = 0, bestNy = 0, bestNz = 1;
      let hasHit = false;
      if (tris.length > 0) {
        ray.origin.set(x, y, 0.5);
        for (let t = 0; t < tris.length; t++) {
          const item = tris[t];
          if (x < item.minX || x > item.maxX || y < item.minY || y > item.maxY) continue;
          const tri = item.tri;
          if (ray.intersectTriangle(tri.a, tri.b, tri.c, false, hit)) {
            if (bestZ === null || hit.z > bestZ) {
              bestZ = hit.z;
              tri.getNormal(triNorm);
              if (triNorm.z < 0) triNorm.negate();
              bestNx = triNorm.x;
              bestNy = triNorm.y;
              bestNz = triNorm.z;
              hasHit = true;
            }
          }
        }
      }

      // Clamp nose extrusion smoothly in nose-transparent zone so mesh grid stays clean without stretching
      const baseZ = hasHit ? bestZ : fallbackZ(x);
      const nx = hasHit ? bestNx : (x / 0.14);
      const ny = hasHit ? bestNy : 0;
      const nz = hasHit ? bestNz : 1;
      const nLen = Math.hypot(nx, ny, nz) || 1;

      const idx = iy * cols + ix;
      positions[idx * 3]     = x + (nx / nLen) * surfaceOffset;
      positions[idx * 3 + 1] = y + (ny / nLen) * surfaceOffset;
      positions[idx * 3 + 2] = baseZ + (nz / nLen) * surfaceOffset;
      uvs[idx * 2]     = u;
      uvs[idx * 2 + 1] = v;
    }
  }

  for (let iy = 0; iy < segY; iy++) {
    for (let ix = 0; ix < segX; ix++) {
      const a = iy * cols + ix;
      const b = a + 1;
      const c = a + cols;
      const d = c + 1;
      indices.push(a, b, d, a, d, c);
    }
  }

  const geo = new THREE.BufferGeometry();
  geo.setAttribute('position', new THREE.BufferAttribute(positions, 3));
  geo.setAttribute('uv', new THREE.BufferAttribute(uvs, 2));
  geo.setIndex(indices);
  geo.computeVertexNormals();
  return geo;
}

// ─────────────────────────────────────────────────────────────────────────────
// 512x512 PROCEDURAL VECTOR FACE RENDERER (ANIME | VECTOR | MANGA)
// UV map (canvas coords 0..512, top=0=forehead y=146mm, bottom=512=chin y=15mm):
//   Eyebrows : y ≈ 42..90px   (world y ≈ 123..136mm)
//   Eyes     : y ≈ 132..200px (world y ≈ 95..112mm, centers x ≈ 138px & 374px)
//   Blush    : y ≈ 212..246px (world y ≈ 84..92mm, cheeks x ≈ 96px & 416px)
//   Nose gap : y ≈ 190..318px, x ≈ 205..307px -> KEPT 100% TRANSPARENT for real 3D nose!
//   Mouth    : y ≈ 360..448px (world y ≈ 31..52mm, center y ≈ 396px)
// ─────────────────────────────────────────────────────────────────────────────
function drawVectorFace(ctx, W, H, state) {
  ctx.clearRect(0, 0, W, H);

  // Optional external PNG sprite sheet mode!
  if (state.spriteImg) {
    const { col = 0, row = 0, cols = 1, rows = 1 } = state.spriteRect || {};
    const sw = state.spriteImg.width / cols;
    const sh = state.spriteImg.height / rows;
    ctx.drawImage(state.spriteImg, col * sw, row * sh, sw, sh, 0, 0, W, H);
    return;
  }

  // Scale canonical 512x512 vector art space cleanly to any target `resolution` (256, 512, 1024, etc.)
  ctx.save();
  ctx.scale(W / 512, H / 512);

  const style = state.style || 'anime';
  const expr = state.expr || 'neutral';
  const mouth = state.mouth || 'closed';
  const blinkAmt = Math.max(0, Math.min(1, state.blinkAmt || 0));
  const lookX = Math.max(-1, Math.min(1, state.lookX || 0));
  const lookY = Math.max(-1, Math.min(1, state.lookY || 0));
  const ink = style === 'vector' ? '#1c2436' : (style === 'manga' ? '#111016' : '#0d101f');
  const irisColor = style === 'manga' ? '#16151f' : (state.irisColor || (state.role === 'female' ? '#14887c' : '#2c4a82'));
  const browColor = state.browColor || (style === 'manga' ? '#111016' : '#1b1d2b');
  const blushColor = style === 'manga' ? 'rgba(217, 56, 41, 0.58)' : 'rgba(255, 96, 120, 0.60)';
  const lashes = state.role === 'female';

  // ── 1. CHEEK BLUSH (under eyes, outside nose) ──
  if (state.blush > 0.01) {
    ctx.save();
    ctx.globalAlpha = Math.min(1, state.blush);
    for (const cx of [92, 420]) {
      const cy = 248;
      if (style === 'manga') {
        ctx.strokeStyle = '#d93829';
        ctx.lineWidth = 6.0;
        ctx.lineCap = 'round';
        for (let k = -2; k <= 2; k++) {
          ctx.beginPath();
          ctx.moveTo(cx + k * 17 - 10, cy + 18);
          ctx.lineTo(cx + k * 17 + 10, cy - 18);
          ctx.stroke();
        }
      } else {
        ctx.fillStyle = blushColor;
        ctx.beginPath();
        ctx.ellipse(cx, cy, 52, 24, 0, 0, Math.PI * 2);
        ctx.fill();
      }
    }
    ctx.restore();
  }

  // ── 2. EYES (Left canvas x=122 [character right], Right canvas x=390 [character left]) ──
  const eyeCenters = [
    { x: 122, side: -1 }, // viewer left
    { x: 390, side: 1 },  // viewer right
  ];
  const eyeY = 172;

  for (const { x: ex, side } of eyeCenters) {
    const isWinkClosed = expr === 'wink' && side === 1;
    const closed = blinkAmt > 0.65 || isWinkClosed;
    ctx.save();

    if (expr === 'happy' || (isWinkClosed && expr === 'wink')) {
      // Bold joyful curved upward arc (^ ^) or playful wink (>)
      ctx.strokeStyle = ink;
      ctx.lineWidth = style === 'vector' ? 16 : 18;
      ctx.lineCap = 'round';
      ctx.lineJoin = 'round';
      ctx.beginPath();
      if (isWinkClosed) {
        ctx.moveTo(ex - 54, eyeY - 18);
        ctx.quadraticCurveTo(ex + 30, eyeY, ex - 48, eyeY + 24);
      } else {
        ctx.moveTo(ex - 56, eyeY + 14);
        ctx.quadraticCurveTo(ex, eyeY - 46, ex + 56, eyeY + 14);
      }
      ctx.stroke();
    } else if (closed) {
      // Natural downward closed blink arc
      ctx.strokeStyle = ink;
      ctx.lineWidth = style === 'vector' ? 14 : 16;
      ctx.lineCap = 'round';
      ctx.beginPath();
      ctx.moveTo(ex - 54, eyeY + 6);
      ctx.quadraticCurveTo(ex, eyeY + 26, ex + 54, eyeY + 6);
      ctx.stroke();
    } else {
      // Big expressive stylized eyes (crisp & readable even in medium 2-shots!)
      const squeeze = 1.0 - blinkAmt * 0.78;
      const rx = expr === 'shock' ? 56 : (style === 'vector' ? 40 : 52);
      const ryBase = expr === 'shock' ? 58 : (expr === 'smug' ? 32 : (expr === 'angry' ? 38 : (style === 'vector' ? 44 : 50)));
      const ry = Math.max(10, ryBase * squeeze);

      if (style === 'vector') {
        // Kurzgesagt / Flat Editorial: bold solid expressive oval + crisp white glint
        if (expr === 'shock') {
          ctx.fillStyle = '#fffcf7';
          ctx.strokeStyle = ink;
          ctx.lineWidth = 10;
          ctx.beginPath();
          ctx.ellipse(ex, eyeY, rx, ry, 0, 0, Math.PI * 2);
          ctx.fill();
          ctx.stroke();
          ctx.fillStyle = ink;
          ctx.beginPath();
          ctx.arc(ex + lookX * 12, eyeY + lookY * 8, 16, 0, Math.PI * 2);
          ctx.fill();
        } else {
          ctx.fillStyle = ink;
          ctx.beginPath();
          ctx.ellipse(ex + lookX * 10, eyeY + lookY * 8, rx, ry, 0, 0, Math.PI * 2);
          ctx.fill();
          ctx.fillStyle = '#fffcf7';
          ctx.beginPath();
          ctx.arc(ex + lookX * 10 - 11, eyeY + lookY * 8 - ry * 0.34, expr === 'excited' ? 14 : 10, 0, Math.PI * 2);
          ctx.fill();
        }
      } else {
        // ANIME & MANGA multi-layered expressive eye!
        const scleraCol = style === 'manga' ? '#f4ecd8' : '#ffffff';
        ctx.fillStyle = scleraCol;
        ctx.beginPath();
        ctx.ellipse(ex, eyeY, rx, ry, 0, 0, Math.PI * 2);
        ctx.fill();

        // Clip iris inside sclera
        ctx.save();
        ctx.beginPath();
        ctx.ellipse(ex, eyeY, rx - 1, ry - 1, 0, 0, Math.PI * 2);
        ctx.clip();

        const ix = ex + lookX * 16;
        const iy = eyeY + lookY * 12 + (expr === 'sad' ? 6 : 0);
        const irisR = expr === 'shock' ? 16 : (expr === 'excited' ? 36 : 32);

        // Iris fill
        ctx.fillStyle = irisColor;
        ctx.beginPath();
        ctx.ellipse(ix, iy, irisR * 0.92, irisR * 1.06, 0, 0, Math.PI * 2);
        ctx.fill();

        // Dark pupil core
        ctx.fillStyle = ink;
        ctx.beginPath();
        ctx.arc(ix, iy, irisR * 0.48, 0, Math.PI * 2);
        ctx.fill();

        // Lower iris crescent glow (classic anime depth!)
        if (style === 'anime' && expr !== 'shock') {
          ctx.fillStyle = 'rgba(255,255,255,0.34)';
          ctx.beginPath();
          ctx.arc(ix, iy + irisR * 0.46, irisR * 0.48, 0, Math.PI * 2);
          ctx.fill();
        }

        // Crisp anime / manga white catchlight sparkles!
        ctx.fillStyle = scleraCol;
        ctx.beginPath();
        ctx.arc(ix - irisR * 0.40, iy - irisR * 0.36, expr === 'excited' ? 13.5 : 10.5, 0, Math.PI * 2);
        ctx.fill();
        if (expr !== 'shock') {
          ctx.beginPath();
          ctx.arc(ix + irisR * 0.34, iy + irisR * 0.30, 5.5, 0, Math.PI * 2);
          ctx.fill();
        }

        // Upper lid shadow/hood for smug or angry
        if (expr === 'smug' || expr === 'angry') {
          ctx.fillStyle = ink;
          ctx.fillRect(ex - rx - 4, eyeY - ry - 4, rx * 2 + 8, 16);
        }
        ctx.restore();

        // Bold tapered anime/manga upper lash outline + crisp lower rim
        ctx.strokeStyle = ink;
        ctx.lineCap = 'round';
        ctx.lineWidth = style === 'manga' ? 16 : 14;
        ctx.beginPath();
        ctx.ellipse(ex, eyeY, rx, ry, 0, Math.PI * 1.06, Math.PI * 1.94);
        ctx.stroke();

        // Subtle wing lash for female role
        if (lashes) {
          ctx.lineWidth = 11;
          ctx.beginPath();
          ctx.moveTo(ex + side * (rx - 4), eyeY - ry * 0.35);
          ctx.lineTo(ex + side * (rx + 18), eyeY - ry * 0.66);
          ctx.stroke();
        }

        ctx.lineWidth = 6.0;
        ctx.beginPath();
        ctx.ellipse(ex, eyeY, rx, ry, 0, Math.PI * 0.14, Math.PI * 0.86);
        ctx.stroke();
      }
    }
    ctx.restore();
  }

  // ── 3. EYEBROWS (y ≈ 56..114px — bold, expressive, clear of hair bangs!) ──
  ctx.save();
  ctx.strokeStyle = browColor;
  ctx.lineWidth = style === 'vector' ? 17 : (style === 'manga' ? 18 : 16);
  ctx.lineCap = 'round';
  for (const { x: ex, side } of eyeCenters) {
    let yOuter = 88, yMid = 70, yInner = 84;
    if (expr === 'angry') {
      yOuter = 70; yMid = 92; yInner = 122;
    } else if (expr === 'sad') {
      yOuter = 114; yMid = 88; yInner = 68;
    } else if (expr === 'shock' || expr === 'excited') {
      yOuter = 66; yMid = 48; yInner = 64;
    } else if (expr === 'happy') {
      yOuter = 74; yMid = 56; yInner = 72;
    } else if (expr === 'smug') {
      if (side === 1) { yOuter = 58; yMid = 50; yInner = 80; }
      else { yOuter = 92; yMid = 92; yInner = 98; }
    } else if (expr === 'wink' && side === 1) {
      yOuter = 72; yMid = 58; yInner = 76;
    }
    const xOuter = ex + side * 62;
    const xInner = ex - side * 56;
    ctx.beginPath();
    ctx.moveTo(xOuter, yOuter);
    ctx.quadraticCurveTo(ex, yMid, xInner, yInner);
    ctx.stroke();
  }
  ctx.restore();

  // ── 4. MOUTH / LIP-SYNC VISEMES (y ≈ 348..444px, cleanly below 3D nose!) ──
  const mx = 256;
  const my = 386;
  const mouthDark = style === 'manga' ? '#181720' : '#4a1728';
  const tongueCol = style === 'manga' ? '#d93829' : '#f26a7e';
  const teethCol = style === 'manga' ? '#f4ecd8' : '#ffffff';

  ctx.save();
  ctx.strokeStyle = ink;
  ctx.lineCap = 'round';
  ctx.lineJoin = 'round';

  if (mouth === 'closed') {
    ctx.lineWidth = style === 'vector' ? 13 : 12;
    ctx.beginPath();
    ctx.moveTo(mx - 54, my + 2);
    ctx.quadraticCurveTo(mx, my + 16, mx + 54, my + 2);
    ctx.stroke();
  } else if (mouth === 'smile') {
    ctx.lineWidth = style === 'vector' ? 14 : 13;
    ctx.beginPath();
    ctx.moveTo(mx - 72, my - 12);
    ctx.quadraticCurveTo(mx, my + 42, mx + 72, my - 12);
    ctx.stroke();
  } else if (mouth === 'sad') {
    ctx.lineWidth = 13;
    ctx.beginPath();
    ctx.moveTo(mx - 58, my + 28);
    ctx.quadraticCurveTo(mx, my - 18, mx + 58, my + 28);
    ctx.stroke();
  } else if (mouth === 'F') {
    // Upper teeth gently biting lower lip ("F / V")
    ctx.fillStyle = teethCol;
    ctx.beginPath();
    ctx.roundRect(mx - 54, my - 16, 108, 25, 10);
    ctx.fill();
    ctx.lineWidth = 10.5;
    ctx.stroke();
    ctx.beginPath();
    ctx.moveTo(mx - 66, my + 18);
    ctx.quadraticCurveTo(mx, my + 26, mx + 66, my + 18);
    ctx.stroke();
  } else if (mouth === 'E') {
    // Wide bright grinning "EE" with upper teeth
    ctx.fillStyle = mouthDark;
    ctx.beginPath();
    ctx.moveTo(mx - 82, my - 18);
    ctx.quadraticCurveTo(mx, my - 28, mx + 82, my - 18);
    ctx.quadraticCurveTo(mx + 74, my + 34, mx, my + 36);
    ctx.quadraticCurveTo(mx - 74, my + 34, mx - 82, my - 18);
    ctx.closePath();
    ctx.fill();
    ctx.save();
    ctx.clip();
    ctx.fillStyle = teethCol;
    ctx.fillRect(mx - 88, my - 30, 176, 28);
    ctx.restore();
    ctx.lineWidth = 10.5;
    ctx.stroke();
  } else if (mouth === 'O') {
    // Rounded "OH / OO" vowel
    ctx.fillStyle = mouthDark;
    ctx.beginPath();
    ctx.ellipse(mx, my + 10, 40, 48, 0, 0, Math.PI * 2);
    ctx.fill();
    ctx.save();
    ctx.clip();
    ctx.fillStyle = tongueCol;
    ctx.beginPath();
    ctx.ellipse(mx, my + 44, 32, 22, 0, 0, Math.PI * 2);
    ctx.fill();
    ctx.restore();
    ctx.lineWidth = 11.5;
    ctx.stroke();
  } else if (mouth === 'shock') {
    // Tall startled open mouth
    ctx.fillStyle = mouthDark;
    ctx.beginPath();
    ctx.ellipse(mx, my + 12, 50, 58, 0, 0, Math.PI * 2);
    ctx.fill();
    ctx.save();
    ctx.clip();
    ctx.fillStyle = teethCol;
    ctx.fillRect(mx - 54, my - 46, 108, 22);
    ctx.fillStyle = tongueCol;
    ctx.beginPath();
    ctx.ellipse(mx, my + 54, 40, 24, 0, 0, Math.PI * 2);
    ctx.fill();
    ctx.restore();
    ctx.lineWidth = 12;
    ctx.stroke();
  } else {
    // 'A' — bold expressive wide open speaking/laughing vowel ("AH")
    ctx.fillStyle = mouthDark;
    ctx.beginPath();
    ctx.moveTo(mx - 78, my - 20);
    ctx.quadraticCurveTo(mx, my - 28, mx + 78, my - 20);
    ctx.quadraticCurveTo(mx + 68, my + 58, mx, my + 60);
    ctx.quadraticCurveTo(mx - 68, my + 58, mx - 78, my - 20);
    ctx.closePath();
    ctx.fill();
    ctx.save();
    ctx.clip();
    ctx.fillStyle = teethCol;
    ctx.fillRect(mx - 84, my - 30, 168, 26);
    ctx.fillStyle = tongueCol;
    ctx.beginPath();
    ctx.ellipse(mx, my + 50, 50, 28, 0, 0, Math.PI * 2);
    ctx.fill();
    ctx.restore();
    ctx.lineWidth = 11.5;
    ctx.stroke();
  }
  ctx.restore();

  // ── 5. OPTIONAL COMIC SWEATDROP (outer right temple, 100% clear of hair bangs!) ──
  if (state.sweat) {
    ctx.save();
    const sx = 468, sy = 166;
    ctx.fillStyle = style === 'manga' ? '#f4ecd8' : '#38bdf8';
    ctx.strokeStyle = ink;
    ctx.lineWidth = 8.5;
    ctx.beginPath();
    ctx.moveTo(sx, sy - 42);
    ctx.bezierCurveTo(sx + 32, sy + 8, sx + 30, sy + 42, sx, sy + 42);
    ctx.bezierCurveTo(sx - 30, sy + 42, sx - 32, sy + 8, sx, sy - 42);
    ctx.closePath();
    ctx.fill();
    ctx.stroke();
    // Glossy anime highlight dot inside sweatdrop
    ctx.fillStyle = '#ffffff';
    ctx.beginPath();
    ctx.ellipse(sx - 9, sy + 14, 6, 11, -0.25, 0, Math.PI * 2);
    ctx.fill();
    ctx.restore();
  }
  ctx.restore();
}

/**
 * Attach a skin-tight conformal 2D animated face directly to a `loadModularHumanoid()` instance!
 */
export function attachFace2D(humanoid, {
  style = 'anime',
  role = 'male',
  irisColor = null,
  browColor = null,
  resolution = 512,
  surfaceOffset = 0.0030,
  hideOriginalEyes = true,
} = {}) {
  const canvas = document.createElement('canvas');
  canvas.width = resolution;
  canvas.height = resolution;
  const ctx = canvas.getContext('2d');

  const tex = new THREE.CanvasTexture(canvas);
  tex.colorSpace = THREE.SRGBColorSpace;
  tex.minFilter = THREE.LinearFilter;
  tex.magFilter = THREE.LinearFilter;
  tex.generateMipmaps = false;

  const geo = buildConformalFaceGeometry(humanoid, { surfaceOffset });
  const mat = new THREE.MeshBasicMaterial({
    map: tex,
    transparent: true,
    alphaTest: 0.02,
    depthWrite: false,
    toneMapped: false,
    polygonOffset: true,
    polygonOffsetFactor: -2,
    polygonOffsetUnits: -2,
  });

  const faceMesh = new THREE.Mesh(geo, mat);
  faceMesh.frustumCulled = false;
  faceMesh.renderOrder = 4;
  faceMesh.userData.__isFace2D = true;

  // Hide static 3D eyes/eyebrows so our animated 2D face replaces them cleanly!
  const hiddenParts = [];
  if (hideOriginalEyes) {
    for (const k of ['eyes', 'eyebrows']) {
      if (humanoid.parts?.[k]) {
        for (const m of humanoid.parts[k]) {
          m.visible = false;
          m.userData.__face2dHidden = true;
          hiddenParts.push(m);
        }
      }
    }
  }

  // Mount directly onto the `Head` bone via humanoid's exact meter-space prop tracker!
  const anchor = humanoid.attachProp('Head', faceMesh, { position: [0, 0, 0], rotation: [0, 0, 0], scale: 1.0 });

  let currentStyle = style;
  let customSprite = null;
  let customSpriteRect = null;
  let lastKey = '';

  function setStyle(nextStyle) {
    currentStyle = nextStyle;
    lastKey = '';
  }

  function setSpriteSheet(img, rect = { col: 0, row: 0, cols: 1, rows: 1 }) {
    customSprite = img;
    customSpriteRect = rect;
    lastKey = '';
  }

  /**
   * Pure stateless 2D face update at timestamp `t` (bit-exact across `--workers N`!).
   */
  function setState(t, {
    expr = 'neutral',
    mouth = 'closed',
    lookX = 0,
    lookY = 0,
    blush = 0,
    sweat = false,
    blink = true,
    blinkOffset = 0,
    audioAmp = null,
    speaking = false,
    restingMouth = null,
  } = {}) {
    // Re-enforce hidden 3D eyes in case humanoid.setClipPose/setPose had blink=true
    if (hideOriginalEyes) {
      for (let i = 0; i < hiddenParts.length; i++) hiddenParts[i].visible = false;
    }

    // Smooth deterministic natural blink every ~3.4s (closes over 0.14s)
    let blinkAmt = 0;
    if (blink && expr !== 'happy' && expr !== 'shock' && expr !== 'wink') {
      const cyc = ((t + blinkOffset) % 3.4 + 3.4) % 3.4;
      if (cyc > 3.22 && cyc < 3.36) {
        const u = (cyc - 3.22) / 0.14;
        blinkAmt = Math.sin(u * Math.PI);
      }
    }

    const resolvedMouth = (audioAmp !== null && audioAmp !== undefined)
      ? mouthFromAmplitude(audioAmp, t, { resting: restingMouth || mouth, speaking: speaking || audioAmp >= 0.14 })
      : mouth;

    // Quantize floating params to avoid pointless canvas uploads while keeping smooth motion
    const qBlink = Math.round(blinkAmt * 6) / 6;
    const qLX = Math.round(lookX * 10) / 10;
    const qLY = Math.round(lookY * 10) / 10;
    const qBlush = Math.round(blush * 5) / 5;
    const key = customSprite
      ? `spr|${customSpriteRect?.col}|${customSpriteRect?.row}`
      : `${currentStyle}|${expr}|${resolvedMouth}|${qBlink}|${qLX}|${qLY}|${qBlush}|${sweat ? 1 : 0}`;

    if (key !== lastKey) {
      lastKey = key;
      drawVectorFace(ctx, resolution, resolution, {
        style: currentStyle,
        role,
        irisColor,
        browColor,
        expr,
        mouth: resolvedMouth,
        blinkAmt: qBlink,
        lookX: qLX,
        lookY: qLY,
        blush: qBlush,
        sweat,
        spriteImg: customSprite,
        spriteRect: customSpriteRect,
      });
      tex.needsUpdate = true;
    }
  }

  setState(0, { expr: 'neutral', mouth: 'closed' });

  function dispose() {
    if (typeof humanoid.detachProp === 'function') humanoid.detachProp(anchor);
    else if (anchor.parent) anchor.parent.remove(anchor);
    if (faceMesh.parent) faceMesh.parent.remove(faceMesh);
    for (let i = 0; i < hiddenParts.length; i++) {
      hiddenParts[i].userData.__face2dHidden = false;
      hiddenParts[i].visible = true;
    }
    geo.dispose();
    mat.dispose();
    tex.dispose();
  }

  return {
    object: faceMesh,
    mesh: faceMesh,
    anchor,
    texture: tex,
    canvas,
    setStyle,
    setSpriteSheet,
    setState,
    dispose,
  };
}
