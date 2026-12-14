#!/usr/bin/env node
/**
 * scripts/cook_glb.mjs — Offline glTF/GLB Asset Forge for rustren <three>.
 *
 * Converts raw CC0 `.glb` / `.gltf` assets (Kenney, Quaternius, Poly Pizza, Poly Haven)
 * into CPU-SwiftShader-friendly `.glb` + `.meta.json` ready for `three-kit/blocks/glb_prop.mjs`:
 *   - Deduplicates & prunes unused resources
 *   - Simplifies meshes over `--max-tris` (default 35,000) via meshoptimizer
 *   - Resizes embedded textures over `--max-tex` (default 1024px)
 *   - Normalizes scale to `--target-size` (default 2.0 units), centers X/Z, puts feet at y=0
 *   - Writes `<out>.meta.json` with exact bounds, triangle/vertex counts, and animation clips
 *
 * Usage:
 *   node scripts/cook_glb.mjs --in raw.glb --out out/my-proj/assets/hero.glb \
 *     [--target-size 2.0] [--max-tris 35000] [--max-tex 1024] [--center-y] [--no-normalize] [--quantize]
 */
import fs from 'fs';
import path from 'path';
import { fileURLToPath } from 'url';
import { spawnSync } from 'child_process';
import { NodeIO, getBounds } from '@gltf-transform/core';
import { ALL_EXTENSIONS } from '@gltf-transform/extensions';
import { dedup, prune, quantize, simplify, weld } from '@gltf-transform/functions';
import { MeshoptSimplifier } from 'meshoptimizer';

function parseArgs(argv) {
  const args = {
    input: '',
    output: '',
    targetSize: 2.0,
    maxTris: 35000,
    maxTex: 1024,
    centerY: false,
    normalize: true,
    doQuantize: false,
  };
  for (let i = 2; i < argv.length; i++) {
    const k = argv[i];
    const v = argv[i + 1];
    if (k === '--in' || k === '-i') { args.input = v; i++; }
    else if (k === '--out' || k === '-o') { args.output = v; i++; }
    else if (k === '--target-size') { args.targetSize = Math.max(0.01, Number(v) || 2.0); i++; }
    else if (k === '--max-tris') { args.maxTris = Math.max(100, Number(v) || 35000); i++; }
    else if (k === '--max-tex') { args.maxTex = Math.max(64, Number(v) || 1024); i++; }
    else if (k === '--center-y') { args.centerY = true; }
    else if (k === '--no-normalize') { args.normalize = false; }
    else if (k === '--quantize') { args.doQuantize = true; }
  }
  if (!args.input || !args.output) {
    console.error('Usage: node scripts/cook_glb.mjs --in <raw.glb|gltf> --out <cooked.glb> [--target-size 2.0 --max-tris 35000 --max-tex 1024 --center-y --no-normalize --quantize]');
    process.exit(1);
  }
  return args;
}

function countGeometryStats(doc) {
  let triangles = 0;
  let vertices = 0;
  let meshes = 0;
  for (const mesh of doc.getRoot().listMeshes()) {
    meshes++;
    for (const prim of mesh.listPrimitives()) {
      const pos = prim.getAttribute('POSITION');
      const idx = prim.getIndices();
      if (pos) vertices += pos.getCount();
      if (idx) {
        triangles += Math.floor(idx.getCount() / 3);
      } else if (pos) {
        triangles += Math.floor(pos.getCount() / 3);
      }
    }
  }
  return { triangles, vertices, meshes };
}

function extractAnimations(doc) {
  const out = [];
  for (const anim of doc.getRoot().listAnimations()) {
    let duration = 0;
    for (const sampler of anim.listSamplers()) {
      const inp = sampler.getInput();
      if (inp) {
        const max = inp.getMax([]);
        if (max && max.length > 0 && Number.isFinite(max[0])) {
          duration = Math.max(duration, max[0]);
        }
      }
    }
    out.push({
      name: anim.getName() || `clip_${out.length}`,
      duration: Number(duration.toFixed(4)),
    });
  }
  return out;
}

function roundVec(v) {
  return v.map(n => Number(n.toFixed(4)));
}

function resizeImageWithFfmpeg(bytes, mime, maxDim) {
  const isJpeg = mime === 'image/jpeg' || mime === 'image/jpg';
  const vcodec = isJpeg ? 'mjpeg' : 'png';
  const args = [
    '-y', '-v', 'error',
    '-i', 'pipe:0',
    '-vf', `scale='min(${maxDim},iw)':'min(${maxDim},ih)':force_original_aspect_ratio=decrease`,
    '-frames:v', '1',
    '-f', 'image2pipe',
    '-vcodec', vcodec,
  ];
  if (isJpeg) args.push('-q:v', '3');
  args.push('pipe:1');
  const res = spawnSync('ffmpeg', args, { input: Buffer.from(bytes), maxBuffer: 64 * 1024 * 1024 });
  if (res.status !== 0 || !res.stdout || res.stdout.length === 0) {
    return null;
  }
  return new Uint8Array(res.stdout);
}

export async function cookGlb(args) {
  const inPath = path.resolve(args.input);
  const outPath = path.resolve(args.output);
  if (!fs.existsSync(inPath)) {
    throw new Error(`Input file not found: ${inPath}`);
  }
  fs.mkdirSync(path.dirname(outPath), { recursive: true });

  const io = new NodeIO().registerExtensions(ALL_EXTENSIONS);
  const doc = await io.read(inPath);

  await doc.transform(dedup(), prune());

  const before = countGeometryStats(doc);
  let simplified = false;
  if (before.triangles > args.maxTris) {
    await MeshoptSimplifier.ready;
    const ratio = Math.max(0.05, Math.min(0.95, args.maxTris / before.triangles));
    await doc.transform(
      weld({ tolerance: 0.0001 }),
      simplify({ simplifier: MeshoptSimplifier, ratio, error: 0.01 })
    );
    simplified = true;
  }

  // Resize oversized embedded textures to <= maxTex using ffmpeg (zero native npm deps)
  let texturesResized = 0;
  for (const tex of doc.getRoot().listTextures()) {
    const sz = tex.getSize();
    const img = tex.getImage();
    if (sz && img && (sz[0] > args.maxTex || sz[1] > args.maxTex)) {
      const mime = tex.getMimeType() || 'image/png';
      const resized = resizeImageWithFfmpeg(img, mime, args.maxTex);
      if (resized) {
        tex.setImage(resized);
        if (mime !== 'image/jpeg' && mime !== 'image/jpg') {
          tex.setMimeType('image/png');
        }
        texturesResized++;
      }
    }
  }

  // Normalize scene bounds (unit scale, center X/Z, ground feet at y = 0)
  let normInfo = { scale: 1.0, offset: [0, 0, 0] };
  const scenes = doc.getRoot().listScenes();
  const mainScene = doc.getRoot().getDefaultScene() || scenes[0];
  if (mainScene && args.normalize) {
    const rawBounds = getBounds(mainScene);
    const sx = rawBounds.max[0] - rawBounds.min[0];
    const sy = rawBounds.max[1] - rawBounds.min[1];
    const sz = rawBounds.max[2] - rawBounds.min[2];
    const maxDim = Math.max(sx, sy, sz);
    if (Number.isFinite(maxDim) && maxDim > 1e-6) {
      const scale = args.targetSize / maxDim;
      const cx = (rawBounds.min[0] + rawBounds.max[0]) * 0.5;
      const cz = (rawBounds.min[2] + rawBounds.max[2]) * 0.5;
      const cy = args.centerY ? (rawBounds.min[1] + rawBounds.max[1]) * 0.5 : rawBounds.min[1];
      const offset = [-cx * scale, -cy * scale, -cz * scale];

      const wrapper = doc.createNode('rustren_norm_root');
      wrapper.setScale([scale, scale, scale]);
      wrapper.setTranslation(offset);
      const existingChildren = [...mainScene.listChildren()];
      for (const child of existingChildren) {
        mainScene.removeChild(child);
        wrapper.addChild(child);
      }
      mainScene.addChild(wrapper);
      normInfo = { scale: Number(scale.toFixed(6)), offset: roundVec(offset) };
    }
  }

  if (args.doQuantize) {
    await doc.transform(quantize());
  }
  await doc.transform(dedup(), prune());

  await io.write(outPath, doc);

  const after = countGeometryStats(doc);
  const finalBounds = mainScene
    ? getBounds(mainScene)
    : { min: [0, 0, 0], max: [0, 0, 0] };
  const size = [
    finalBounds.max[0] - finalBounds.min[0],
    finalBounds.max[1] - finalBounds.min[1],
    finalBounds.max[2] - finalBounds.min[2],
  ];
  const center = [
    (finalBounds.min[0] + finalBounds.max[0]) * 0.5,
    (finalBounds.min[1] + finalBounds.max[1]) * 0.5,
    (finalBounds.min[2] + finalBounds.max[2]) * 0.5,
  ];
  const texInfos = doc.getRoot().listTextures().map(t => ({
    name: t.getName() || 'tex',
    mime: t.getMimeType(),
    size: t.getSize() || null,
  }));

  const meta = {
    source: path.basename(inPath),
    cookedFile: path.basename(outPath),
    bytes: fs.statSync(outPath).size,
    triangles: after.triangles,
    trianglesBefore: before.triangles,
    simplified,
    vertices: after.vertices,
    meshes: after.meshes,
    materials: doc.getRoot().listMaterials().length,
    texturesResized,
    textures: texInfos,
    bounds: {
      min: roundVec(finalBounds.min),
      max: roundVec(finalBounds.max),
      size: roundVec(size),
      center: roundVec(center),
    },
    normalized: normInfo,
    animations: extractAnimations(doc),
  };

  const metaPath = outPath.replace(/\.glb$/i, '') + '.meta.json';
  fs.writeFileSync(metaPath, JSON.stringify(meta, null, 2) + '\n');
  return { outPath, metaPath, meta };
}

if (process.argv[1] && path.resolve(process.argv[1]) === path.resolve(fileURLToPath(import.meta.url))) {
  const args = parseArgs(process.argv);
  cookGlb(args)
    .then(({ outPath, metaPath, meta }) => {
      console.log(
        `Cooked ${outPath} (${(meta.bytes / 1024).toFixed(1)} KB, ${meta.triangles} tris [was ${meta.trianglesBefore}], size=[${meta.bounds.size.join(', ')}], y_min=${meta.bounds.min[1]}) -> ${metaPath}`
      );
    })
    .catch(err => {
      console.error(err?.stack || String(err));
      process.exit(1);
    });
}
