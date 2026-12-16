#!/usr/bin/env node
/**
 * scripts/mocap_catalog.mjs — Ultra-fast local Mixamo FBX catalog search, FBX inspector, and clip picker.
 *
 * Scans `local-assets/mocap/` (or `RUSTREN_MOCAP_DIR`) without ever committing heavy binary assets.
 *
 * Usage:
 *   node scripts/mocap_catalog.mjs search "sit talk" [--limit 15] [--inspect]
 *   node scripts/mocap_catalog.mjs info Sitting_Talking__xxxx.fbx
 *   node scripts/mocap_catalog.mjs pick "Sitting_Talking" --out out/my-film/assets/sit_talk.fbx
 *   node scripts/mocap_catalog.mjs stats
 */
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { FBXLoader } from 'three/addons/loaders/FBXLoader.js';
import { isDirectInvocation } from './render_three.mjs';

const REPO_ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const DEFAULT_MOCAP_DIR = process.env.RUSTREN_MOCAP_DIR
  || path.join(REPO_ROOT, 'local-assets', 'mocap');

export function listFbxFiles(dir = DEFAULT_MOCAP_DIR) {
  if (!fs.existsSync(dir)) {
    throw new Error(`Mocap directory not found: ${dir}`);
  }
  return fs.readdirSync(dir)
    .filter((f) => f.toLowerCase().endsWith('.fbx'))
    .sort();
}

export function cleanLabel(filename) {
  return filename.replace(/__[0-9a-f]+\.fbx$/i, '').replace(/\.fbx$/i, '').replace(/_/g, ' ');
}

export function inspectFbxFile(fullPath) {
  globalThis.window = globalThis;
  globalThis.document = globalThis.document || { createElementNS: () => ({ style: {} }) };
  const loader = new FBXLoader();
  const buf = fs.readFileSync(fullPath);
  const fbx = loader.parse(buf.buffer.slice(buf.byteOffset, buf.byteOffset + buf.byteLength), '');
  const clip = fbx.animations?.[0];
  if (!clip) return { hasClip: false };

  const posTr = clip.tracks.find((t) => /Hips\.position$/i.test(t.name));
  let travelCm = 0, loopDistCm = 0, minY = 0, maxY = 0, spanX = 0, spanZ = 0;
  if (posTr && posTr.values.length >= 6) {
    const v = posTr.values;
    const n = v.length / 3;
    const dx = v[(n - 1) * 3] - v[0];
    const dy = v[(n - 1) * 3 + 1] - v[1];
    const dz = v[(n - 1) * 3 + 2] - v[2];
    travelCm = Math.hypot(dx, dz);
    loopDistCm = Math.hypot(dx, dy, dz);
    let minX = Infinity, maxX = -Infinity, minZ = Infinity, maxZ = -Infinity;
    minY = Infinity;
    maxY = -Infinity;
    for (let i = 0; i < v.length; i += 3) {
      if (v[i] < minX) minX = v[i];
      if (v[i] > maxX) maxX = v[i];
      if (v[i + 1] < minY) minY = v[i + 1];
      if (v[i + 1] > maxY) maxY = v[i + 1];
      if (v[i + 2] < minZ) minZ = v[i + 2];
      if (v[i + 2] > maxZ) maxZ = v[i + 2];
    }
    spanX = maxX - minX;
    spanZ = maxZ - minZ;
  }
  const flags = [];
  if (minY > 0 && minY < 65) flags.push('CROUCH/LOW');
  if (spanX > 65 || spanZ > 65) flags.push(`WANDER(${Math.round(spanX)}x${Math.round(spanZ)}cm)`);
  const kind = travelCm > 20 ? `ROOT_MOTION(${Math.round(travelCm)}cm)` : (loopDistCm < 5 ? 'SEAMLESS_LOOP' : 'ONE_SHOT');
  return {
    hasClip: true,
    duration: Number(clip.duration.toFixed(3)),
    tracks: clip.tracks.length,
    hipsY: [Math.round(minY), Math.round(maxY)],
    spanXZ: [Math.round(spanX), Math.round(spanZ)],
    travelCm: Math.round(travelCm),
    kind,
    flags,
  };
}

export function searchFiles(query, files) {
  const tokens = String(query || '')
    .toLowerCase()
    .split(/[\s,_-]+/)
    .filter(Boolean);
  if (tokens.length === 0) return files;
  const scored = [];
  for (const f of files) {
    const lc = f.toLowerCase();
    const label = cleanLabel(f).toLowerCase();
    if (!tokens.every((tok) => lc.includes(tok))) continue;
    // Rank exact / shorter / word-boundary matches higher!
    let score = 0;
    if (label === tokens.join(' ')) score += 100;
    for (const tok of tokens) {
      if (label.split(' ').includes(tok)) score += 20;
      if (label.startsWith(tok)) score += 10;
    }
    score -= label.length * 0.1;
    scored.push({ file: f, score });
  }
  scored.sort((a, b) => b.score - a.score || a.file.localeCompare(b.file));
  return scored.map((s) => s.file);
}

if (isDirectInvocation(import.meta.url)) {
  const [, , cmd = 'stats', ...rest] = process.argv;

  if (cmd === 'stats') {
    const files = listFbxFiles();
    let totalBytes = 0;
    const cats = new Map();
    for (const f of files) {
      totalBytes += fs.statSync(path.join(DEFAULT_MOCAP_DIR, f)).size;
      const prefix = f.split('_')[0];
      cats.set(prefix, (cats.get(prefix) || 0) + 1);
    }
    const top = [...cats.entries()].sort((a, b) => b[1] - a[1]).slice(0, 15);
    console.log(`Mocap dir : ${DEFAULT_MOCAP_DIR}`);
    console.log(`Total FBX : ${files.length} clips (${(totalBytes / (1024 * 1024)).toFixed(1)} MB)`);
    console.log(`Top tags  : ${top.map(([k, v]) => `${k}(${v})`).join(', ')}`);
  } else if (cmd === 'search') {
    const inspect = rest.includes('--inspect');
    const limitIdx = rest.indexOf('--limit');
    const limit = limitIdx >= 0 ? Math.max(1, Number(rest[limitIdx + 1]) || 15) : 15;
    const query = rest.filter((a, i) => a !== '--inspect' && a !== '--limit' && (limitIdx < 0 || i !== limitIdx + 1)).join(' ');
    const files = listFbxFiles();
    const hits = searchFiles(query, files);
    console.log(`Query "${query}" -> ${hits.length} match(es) (showing ${Math.min(hits.length, limit)}):`);
    for (const f of hits.slice(0, limit)) {
      const full = path.join(DEFAULT_MOCAP_DIR, f);
      const kb = Math.round(fs.statSync(full).size / 1024);
      if (inspect) {
        const meta = inspectFbxFile(full);
        const warn = meta.flags?.length ? `  [${meta.flags.join(', ')}]` : '';
        console.log(`  /mocap/${f.padEnd(44)} ${String(kb).padStart(4)}KB  dur=${String(meta.duration).padStart(5)}s  hipsY=${meta.hipsY?.join('..').padStart(7)}  ${meta.kind}${warn}`);
      } else {
        console.log(`  /mocap/${f.padEnd(44)} ${String(kb).padStart(4)}KB  (${cleanLabel(f)})`);
      }
    }
  } else if (cmd === 'info') {
    const target = rest[0];
    if (!target) throw new Error('Usage: mocap_catalog.mjs info <filename.fbx>');
    const full = fs.existsSync(target) ? target : path.join(DEFAULT_MOCAP_DIR, target);
    console.log(JSON.stringify({ file: path.basename(full), mountUrl: `/mocap/${path.basename(full)}`, ...inspectFbxFile(full) }, null, 2));
  } else if (cmd === 'pick') {
    const outIdx = rest.indexOf('--out');
    const outPath = outIdx >= 0 ? rest[outIdx + 1] : null;
    const query = rest.filter((a, i) => a !== '--out' && (outIdx < 0 || i !== outIdx + 1)).join(' ');
    const files = listFbxFiles();
    const hits = searchFiles(query, files);
    if (hits.length === 0) {
      console.error(`No match for "${query}"`);
      process.exit(1);
    }
    const best = hits[0];
    const src = path.join(DEFAULT_MOCAP_DIR, best);
    const meta = inspectFbxFile(src);
    if (outPath) {
      const dest = outPath.endsWith('.fbx') ? outPath : path.join(outPath, best);
      fs.mkdirSync(path.dirname(dest), { recursive: true });
      fs.copyFileSync(src, dest);
      console.log(`Copied ${best} -> ${dest} (${meta.duration}s, ${meta.kind})`);
    } else {
      console.log(`/mocap/${best} (${meta.duration}s, ${meta.kind})`);
    }
  } else {
    console.log('Usage: node scripts/mocap_catalog.mjs <stats|search|info|pick> ...');
  }
}
