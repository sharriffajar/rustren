/**
 * tests/three_kit_property.test.mjs
 *
 * Permanent, zero-external-dependency property-based & regression test suite for
 * rustren's Three.js stage pipeline (`scripts/render_three.mjs`, `scripts/preview_three.mjs`,
 * `scripts/composition_to_rustren.mjs`, `scripts/gen_sdk.py`, `three-kit/**`).
 *
 * Run via: `node --test tests/three_kit_property.test.mjs`
 */
import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { execFileSync, spawnSync } from 'node:child_process';

import {
  resolveStageRequest,
  createStageServer,
  planWorkerChunks,
  loadPuppeteer,
  findChrome,
  resolveBackend,
  glArgs,
  backendEnv,
  cleanupNvidiaIcd,
  collectSharedNodeModules,
  collectSharedThreeKits,
  collectSharedLocalAssets,
} from '../scripts/render_three.mjs';
import { cleanLabel, searchFiles } from '../scripts/mocap_catalog.mjs';

const __filename = fileURLToPath(import.meta.url);
const __dirname = path.dirname(__filename);
const REPO_ROOT = path.resolve(__dirname, '..');

function makeRng(seed) {
  let a = seed >>> 0;
  return () => {
    a = (a + 0x6D2B79F5) >>> 0;
    let t = Math.imul(a ^ (a >>> 15), 1 | a);
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

// ============================================================================
// PART A — Pure Node Property & Security Tests
// ============================================================================

test('glArgs(swiftshader) always includes --enable-unsafe-swiftshader for Chromium 137+', () => {
  const args = glArgs('swiftshader');
  assert.ok(args.includes('--enable-unsafe-swiftshader'), `missing --enable-unsafe-swiftshader: ${args}`);
  assert.ok(args.includes('--use-angle=swiftshader'));
  assert.ok(args.includes('--enable-webgl'));
});

test('planWorkerChunks multi-worker parity across 100 random (duration, fps, captureFps, workers)', () => {
  const rand = makeRng(0xC0FFEE42);
  const fpsPool = [12, 23.976, 24, 25, 29.97, 30, 60];
  const capPool = [null, 12, 12.5, 15, 24, 30];
  const workerPool = [1, 2, 3, 4, 7, 8];

  for (let trial = 0; trial < 100; trial++) {
    const duration = Math.round((0.15 + rand() * 25.0) * 1000) / 1000;
    const fps = fpsPool[Math.floor(rand() * fpsPool.length)];
    const rawCap = capPool[Math.floor(rand() * capPool.length)];
    const captureFps = rawCap && rawCap < fps ? rawCap : null;
    const workers = workerPool[Math.floor(rand() * workerPool.length)];

    const single = planWorkerChunks({ duration, fps, captureFps, workers: 1 });
    const multi = planWorkerChunks({ duration, fps, captureFps, workers });

    assert.equal(single.totalOutFrames, multi.totalOutFrames, `trial=${trial}: totalOutFrames mismatch`);
    assert.ok(multi.chunks.length >= 1 && multi.chunks.length <= workers);

    // Every chunk covers contiguous [startOut, endOut) spanning [0, totalOutFrames)
    const cFps = captureFps || fps;
    let cursor = 0;
    let sumOut = 0;
    const seenCapBoundaries = new Set();
    const flatMulti = [];
    for (const ch of multi.chunks) {
      assert.equal(ch.startOut, cursor, `trial=${trial}: non-contiguous chunk start`);
      assert.equal(ch.endOut - ch.startOut, ch.outFrames);
      const chunkCaps = new Set();
      for (let o = ch.startOut; o < ch.endOut; o++) {
        const capIdx = cFps === fps ? o : Math.floor(o * cFps / fps + 1e-9);
        chunkCaps.add(capIdx);
        flatMulti.push(capIdx / cFps);
      }
      // Boundary nudge invariant: adjacent chunks should never share a capture index
      for (const c of chunkCaps) {
        assert.ok(!seenCapBoundaries.has(c), `trial=${trial}: duplicate capture index ${c} across worker boundary`);
        seenCapBoundaries.add(c);
      }
      cursor = ch.endOut;
      sumOut += ch.outFrames;
    }
    assert.equal(sumOut, single.totalOutFrames, `trial=${trial}: sum(chunk.outFrames) != totalOutFrames`);
    assert.equal(cursor, single.totalOutFrames);

    // Per-output-frame timestamps MUST be identical between --workers 1 and --workers N!
    const flatSingle = [];
    for (let o = single.chunks[0].startOut; o < single.chunks[0].endOut; o++) {
      const capIdx = cFps === fps ? o : Math.floor(o * cFps / fps + 1e-9);
      flatSingle.push(capIdx / cFps);
    }
    assert.deepEqual(flatMulti, flatSingle, `trial=${trial}: workers=${workers} timestamps diverged from workers=1`);
  }
});

test('resolveStageRequest blocks path traversal, null bytes, backslashes, and escaping symlinks; allows /./', () => {
  const tmpBase = fs.mkdtempSync(path.join(os.tmpdir(), 'rustren_stage_sec_'));
  const stageDir = path.join(tmpBase, 'stage');
  const secretFile = path.join(tmpBase, 'secret.txt');
  fs.mkdirSync(stageDir, { recursive: true });
  fs.writeFileSync(path.join(stageDir, 'stage.html'), '<html></html>');
  fs.writeFileSync(secretFile, 'TOP_SECRET');
  fs.symlinkSync(secretFile, path.join(stageDir, 'escape_link.txt'));

  const sharedThreeKits = collectSharedThreeKits(stageDir);
  const sharedNodeModules = collectSharedNodeModules(stageDir);

  try {
    const attacks = [
      '/../secret.txt',
      '/..%2fsecret.txt',
      '/%2e%2e/secret.txt',
      '/%2e%2e%2fsecret.txt',
      '/a/../../secret.txt',
      '/..\\secret.txt',
      '/stage.html%00.png',
      '/escape_link.txt',
      '/three-kit/../../Cargo.toml',
      '/three-kit/%2e%2e/Cargo.toml',
      '/starter-mocap/../../Cargo.toml',
      '/%E0%A4%A', // malformed URI encoding
    ];
    for (const rawUrl of attacks) {
      const res = resolveStageRequest(rawUrl, stageDir, 'stage.html', sharedNodeModules, sharedThreeKits, []);
      assert.notEqual(res.status, 200, `traversal attack unexpectedly returned 200: ${rawUrl} -> ${res.filePath}`);
      assert.ok([400, 403, 404].includes(res.status), `unexpected status ${res.status} for ${rawUrl}`);
    }

    // Dot-segment normalization: `/./three-kit/director.mjs` MUST resolve with 200
    const dotRes = resolveStageRequest('/./three-kit/director.mjs', stageDir, 'stage.html', sharedNodeModules, sharedThreeKits, []);
    assert.equal(dotRes.status, 200, '/./three-kit/director.mjs should resolve to 200');
    assert.ok(dotRes.filePath.endsWith(path.join('three-kit', 'director.mjs')));

    // Starter mocap virtual mount works from isolated /tmp stageDir
    const mocapRes = resolveStageRequest('/starter-mocap/quaternius_mannequin_cc0.glb', stageDir, 'stage.html', sharedNodeModules, sharedThreeKits, []);
    assert.equal(mocapRes.status, 200, '/starter-mocap/ virtual mount must resolve CC0 mannequin');
  } finally {
    fs.rmSync(tmpBase, { recursive: true, force: true });
  }
});

test('composition_to_rustren.mjs maps InOut easing, clamps RGB, and survives cellSize=0 without hanging', () => {
  const tmpDir = fs.mkdtempSync(path.join(os.tmpdir(), 'rustren_comp_conv_'));
  const inJson = path.join(tmpDir, 'in.json');
  const outJson = path.join(tmpDir, 'out.json');
  try {
    fs.writeFileSync(inJson, JSON.stringify({
      composition: { width: 320, height: 180, fps: 30, durationInFrames: 60 },
      globalLayers: [
        { type: 'grid', style: { cellSize: 0, strokeColor: 'rgba(999, 20, 300, 2.5)' } },
      ],
      sequences: [{
        from: 0,
        durationInFrames: 60,
        root: {
          type: 'rect',
          layout: { width: 100, height: 100 },
          style: { fill: 'rgba(300, 0, 512, 1.5)' },
          animations: [
            { property: 'opacity', from: 0, to: 1, fromFrame: 0, toFrame: 30, easing: 'cubicInOut' },
            { property: 'translateX', from: 0, to: 50, fromFrame: 0, toFrame: 30, easing: 'quadOut' },
            { property: 'scale', from: 0.5, to: 1, fromFrame: 0, toFrame: 30, easing: 'quadIn' },
          ],
        },
      }],
    }));

    const res = spawnSync(process.execPath, [
      path.join(REPO_ROOT, 'scripts', 'composition_to_rustren.mjs'),
      inJson,
      outJson,
    ], { encoding: 'utf8', timeout: 5000 });
    assert.equal(res.status, 0, `composition_to_rustren failed: ${res.stderr}`);

    const out = JSON.parse(fs.readFileSync(outJson, 'utf8'));
    assert.equal(out.layers.length, 2);
    assert.equal(out.layers[0].type, 'svg');
    assert.ok(out.layers[0].src.includes('#ff14ffff'), `expected clamped rgba color, got: ${out.layers[0].src.slice(0, 140)}`);
    assert.equal(out.layers[1].color, '#ff00ffff');
    assert.equal(out.layers[1].animations[0].easing, 'ease_in_out', 'cubicInOut must map to ease_in_out');
    assert.equal(out.layers[1].animations[0].start_sec, 0);
    assert.equal(out.layers[1].animations[0].end_sec, 1.0, 'fromFrame/toFrame must control end_sec instead of hardcoded +18');
    assert.equal(out.layers[1].animations[1].easing, 'ease_out');
    assert.equal(out.layers[1].animations[2].easing, 'ease_in');

    // Negative cellSize, non-positive fps, whitespace/negative rgba, and XML-unsafe SVG path d
    fs.writeFileSync(inJson, JSON.stringify({
      composition: { width: 320, height: 180, fps: -5, durationInFrames: 60 },
      globalLayers: [
        { type: 'grid', style: { cellSize: -50, strokeColor: 'rgba( -10 , 260 , 12.6 , -0.2 )' } },
        { type: 'path', d: 'M0 0 "L10 <10>"', style: { stroke: { color: '#ff0000', width: 2 } } },
      ],
      sequences: [],
    }));
    const res2 = spawnSync(process.execPath, [
      path.join(REPO_ROOT, 'scripts', 'composition_to_rustren.mjs'),
      inJson,
      outJson,
    ], { encoding: 'utf8', timeout: 5000 });
    assert.equal(res2.status, 0, `composition_to_rustren edge-case failed: ${res2.stderr}`);
    const out2 = JSON.parse(fs.readFileSync(outJson, 'utf8'));
    assert.equal(out2.canvas.fps, 30, 'non-positive fps must fall back to 30');
    assert.ok(Number.isFinite(out2.canvas.duration_secs) && out2.canvas.duration_secs > 0);
    const lineCount = (out2.layers[0].src.match(/<line /g) || []).length;
    assert.ok(lineCount < 20, `negative cellSize should fall back to 72px, got ${lineCount} lines`);
    assert.ok(out2.layers[0].src.includes('#00ff0d00'), `expected clamped rgba with spaces/negatives, got: ${out2.layers[0].src.slice(0, 140)}`);
    assert.ok(out2.layers[1].src.includes('&quot;') && out2.layers[1].src.includes('&lt;'), 'SVG path d must be XML-escaped');
  } finally {
    fs.rmSync(tmpDir, { recursive: true, force: true });
  }
});

test('cook_glb.mjs runs via symlink and normalizes mesh_cube.glb bounds cleanly', (t) => {
  const tmpDir = fs.mkdtempSync(path.join(os.tmpdir(), 'rustren_cook_glb_'));
  const linkPath = path.join(tmpDir, 'cook_link.mjs');
  const outGlb = path.join(tmpDir, 'cooked.glb');
  const target = path.join(REPO_ROOT, 'scripts', 'cook_glb.mjs');
  try {
    fs.symlinkSync(target, linkPath);
  } catch (err) {
    fs.rmSync(tmpDir, { recursive: true, force: true });
    t.skip(`symlink unavailable: ${err.code || err.message}`);
    return;
  }
  try {
    const r = spawnSync(process.execPath, [
      linkPath,
      '--in', path.join(REPO_ROOT, 'assets', 'mesh_cube.glb'),
      '--out', outGlb,
      '--target-size', '2.0',
    ], { encoding: 'utf8', timeout: 20000 });
    assert.equal(r.status, 0, `symlinked cook_glb failed: ${r.stderr}\n${r.stdout}`);
    assert.ok(fs.existsSync(outGlb), 'cooked.glb not created');
    const metaPath = path.join(tmpDir, 'cooked.meta.json');
    assert.ok(fs.existsSync(metaPath), 'cooked.meta.json not created');
    const meta = JSON.parse(fs.readFileSync(metaPath, 'utf8'));
    const maxDim = Math.max(...meta.bounds.size);
    assert.ok(Math.abs(maxDim - 2.0) < 0.02, `expected normalized maxDim=2.0, got ${maxDim}`);
    assert.ok(Math.abs(meta.bounds.min[1]) < 0.02, `expected feet grounded at y=0, got y_min=${meta.bounds.min[1]}`);
  } finally {
    fs.rmSync(tmpDir, { recursive: true, force: true });
  }
});

test('scripts/gen_sdk.py handles numeric JSON Schema const without infinite recursion', () => {
  const pyCode = [
    `import sys; sys.path.insert(0, ${JSON.stringify(path.join(REPO_ROOT, 'scripts'))})`,
    'import gen_sdk',
    'assert gen_sdk.py_type({"const": 42}, "T", "k") == "int"',
    'assert gen_sdk.py_type({"const": 3.14}, "T", "k") == "float"',
    'assert gen_sdk.py_type({"const": True}, "T", "k") == "bool"',
    'assert gen_sdk.py_type({"const": "rect"}, "T", "k") == \'Literal["rect"]\'',
    'print("OK")',
  ].join('\n');
  const res = spawnSync('python3', ['-c', pyCode], { encoding: 'utf8', timeout: 5000 });
  assert.equal(res.status, 0, `gen_sdk.py regression failed: ${res.stderr}`);
  assert.equal(res.stdout.trim(), 'OK');
});

test('render_three.mjs CLI rejects invalid numeric flags cleanly and enforces multi-worker 29.97fps parity', () => {
  const tmpDir = fs.mkdtempSync(path.join(os.tmpdir(), 'rustren_cli_e2e_'));
  const stageHtml = path.join(tmpDir, 'stage.html');
  const outW1 = path.join(tmpDir, 'w1.mp4');
  const outW3 = path.join(tmpDir, 'w3.mp4');
  try {
    fs.writeFileSync(stageHtml, `<!doctype html><html><body style="margin:0;overflow:hidden">
      <canvas id="c" width="160" height="160" style="width:160px;height:160px;display:block"></canvas>
      <script>
        const ctx = document.getElementById('c').getContext('2d');
        window.renderFrame = (t) => {
          ctx.fillStyle = 'rgb(' + Math.round((t % 1) * 200) + ', 40, 120)';
          ctx.fillRect(0, 0, 160, 160);
        };
        window.__SCENE_READY__ = true;
      </script>
    </body></html>`);

    const scriptPath = path.join(REPO_ROOT, 'scripts', 'render_three.mjs');
    for (const badArgs of [
      ['--html', stageHtml, '--out', outW1, '--workers', 'abc'],
      ['--html', stageHtml, '--out', outW1, '--capture-fps', '0'],
      ['--html', stageHtml, '--out', outW1, '--width', '-10'],
      ['--html', stageHtml, '--out', outW1, '--capture-mode', 'bogus'],
    ]) {
      const r = spawnSync(process.execPath, [scriptPath, ...badArgs], { encoding: 'utf8', timeout: 10000 });
      assert.notEqual(r.status, 0, `expected non-zero exit for bad args: ${badArgs.join(' ')}`);
    }

    // Non-integer 29.97fps + capture-fps 12: --workers 1 and --workers 3 MUST emit exact same frame count!
    const common = ['--width', '160', '--height', '160', '--fps', '29.97', '--capture-fps', '12', '--duration', '1.0'];
    const r1 = spawnSync(process.execPath, [scriptPath, '--html', stageHtml, '--out', outW1, ...common, '--workers', '1'], { encoding: 'utf8', timeout: 60000 });
    assert.equal(r1.status, 0, `w1 failed: ${r1.stderr}\n${r1.stdout}`);
    const r3 = spawnSync(process.execPath, [scriptPath, '--html', stageHtml, '--out', outW3, ...common, '--workers', '3'], { encoding: 'utf8', timeout: 60000 });
    assert.equal(r3.status, 0, `w3 failed: ${r3.stderr}\n${r3.stdout}`);

    const countFrames = (mp4) => Number(execFileSync('ffprobe', [
      '-v', 'error', '-count_frames', '-select_streams', 'v:0',
      '-show_entries', 'stream=nb_read_frames', '-of', 'csv=p=0', mp4,
    ], { encoding: 'utf8' }).trim());

    const f1 = countFrames(outW1);
    const f3 = countFrames(outW3);
    assert.equal(f1, 30, `expected 30 output frames at 29.97fps * 1.0s, got ${f1}`);
    assert.equal(f3, f1, `multi-worker frame count mismatch: w1=${f1} vs w3=${f3}`);
  } finally {
    fs.rmSync(tmpDir, { recursive: true, force: true });
  }
});

test('preview_three.mjs runs main() when invoked through a symlink', (t) => {
  const tmpDir = fs.mkdtempSync(path.join(os.tmpdir(), 'rustren_preview_symlink_'));
  const linkPath = path.join(tmpDir, 'preview_link.mjs');
  const target = path.join(REPO_ROOT, 'scripts', 'preview_three.mjs');
  try {
    fs.symlinkSync(target, linkPath);
  } catch (err) {
    fs.rmSync(tmpDir, { recursive: true, force: true });
    t.skip(`symlink unavailable: ${err.code || err.message}`);
    return;
  }
  try {
    const r = spawnSync(process.execPath, [linkPath, '--help'], { encoding: 'utf8', timeout: 15000 });
    assert.equal(r.status, 0, `symlinked --help exited ${r.status}: ${r.stderr}`);
    assert.match(r.stdout, /Usage:/, `expected CLI output through symlink, got: ${JSON.stringify(r.stdout)}`);
  } finally {
    fs.rmSync(tmpDir, { recursive: true, force: true });
  }
});

test('three-kit/index.json registers every block with an exact export list', () => {
  const blocksDir = path.join(REPO_ROOT, 'three-kit', 'blocks');
  const index = JSON.parse(fs.readFileSync(path.join(REPO_ROOT, 'three-kit', 'index.json'), 'utf8'));
  const registered = new Map((index.blocks || []).map((b) => [b.path, b]));

  const blockFiles = fs.readdirSync(blocksDir).filter((f) => f.endsWith('.mjs') && !f.startsWith('_'));
  assert.ok(blockFiles.length > 0, 'expected non-underscore three-kit blocks');

  const extractExports = (src) => {
    const names = new Set();
    const declRe = /^export\s+(?:async\s+)?(?:function|const|let|var|class)\s+([A-Za-z_$][\w$]*)/gm;
    let m;
    while ((m = declRe.exec(src))) names.add(m[1]);
    const braceRe = /^export\s*\{([^}]*)\}/gm;
    while ((m = braceRe.exec(src))) {
      for (const part of m[1].split(',')) {
        const name = part.trim().split(/\s+as\s+/).pop()?.trim();
        if (name) names.add(name);
      }
    }
    return names;
  };

  for (const file of blockFiles) {
    const rel = `three-kit/blocks/${file}`;
    const entry = registered.get(rel);
    assert.ok(entry, `${rel} is not registered in three-kit/index.json`);
    assert.ok(fs.existsSync(path.join(REPO_ROOT, entry.path)), `${rel} path does not exist`);

    const src = fs.readFileSync(path.join(REPO_ROOT, rel), 'utf8');
    const actual = extractExports(src);
    const listed = new Set(entry.exports || []);
    for (const name of listed) {
      assert.ok(actual.has(name), `${rel} lists export "${name}" but it is not exported`);
    }
    assert.deepEqual(
      [...listed].sort(),
      [...actual].sort(),
      `${rel} export list drifted from source (missing or extra entries)`
    );
  }

  for (const entry of registered.values()) {
    assert.ok(fs.existsSync(path.join(REPO_ROOT, entry.path)), `index path missing: ${entry.path}`);
    assert.ok(entry.cost, `${entry.path} missing cost`);
    assert.ok(entry.use_for, `${entry.path} missing use_for`);
    assert.ok(entry.snippet, `${entry.path} missing snippet`);
  }
});

test('mocap_catalog.mjs imports cleanly and ranks exact/prefix/word-boundary matches highest', () => {
  assert.equal(cleanLabel('Sitting_Talking__a1b2c3.fbx'), 'Sitting Talking');
  assert.equal(cleanLabel('Walk_Loop.FBX'), 'Walk Loop');

  const corpus = [
    'Long_Prefix_Sitting_Talking_Extra__0001.fbx',
    'Sitting_Talking__abcd12.fbx',
    'Sitting_Talking_Idle__9999.fbx',
    'Running_Jump__beef.fbx',
  ];
  const hits = searchFiles('sitting talk', corpus);
  assert.equal(hits.length, 3);
  assert.equal(hits[0], 'Sitting_Talking__abcd12.fbx', 'shortest prefix match should rank first');
  assert.deepEqual(searchFiles('', corpus), corpus);
});

// ============================================================================
// PART B — Headless Chromium WebGL + Three-Kit Property Suite (1 shared browser)
// ============================================================================

test('Three-kit WebGL & browser property suite (all blocks + CC0 humanoid + FXAA alpha)', async (t) => {
  const tmpDir = fs.mkdtempSync(path.join(os.tmpdir(), 'rustren_webgl_prop_'));
  const harnessHtml = path.join(tmpDir, 'harness.html');
  fs.writeFileSync(harnessHtml, `<!doctype html>
<html>
<head>
  <meta charset="utf-8" />
  <script type="importmap">
  {
    "imports": {
      "three": "/node_modules/three/build/three.module.js",
      "three/addons/": "/node_modules/three/examples/jsm/",
      "gsap": "/node_modules/gsap/index.js"
    }
  }
  </script>
</head>
<body style="margin:0;background:transparent">
  <canvas id="gl" width="256" height="256"></canvas>
  <script type="module">
    import * as THREE from 'three';
    import gsap from 'gsap';
    import { createDirector } from '/three-kit/director.mjs';
    import { loadModularHumanoid } from '/three-kit/blocks/modular_humanoid.mjs';
    import { loadGlbProp } from '/three-kit/blocks/glb_prop.mjs';
    import { createAgyMascot } from '/three-kit/blocks/mascot_agy.mjs';
    import { createClaudeMascot } from '/three-kit/blocks/mascot_claude.mjs';
    import { attachFace2D, loadWavEnvelope, mouthFromAmplitude, FACE_MOUTHS } from '/three-kit/blocks/face_2d.mjs';
    import { createFastFxaaRenderer } from '/three-kit/blocks/fxaa_renderer.mjs';
    import {
      steppedTime,
      createNprSurfaceMaterial,
      attachInkOutline,
      applyNprToHumanoid,
      applyNprToObject,
      createNprSkyDome,
      createNprPostPass,
    } from '/three-kit/blocks/npr_2d_styles.mjs';
    import { createStatelessParticles } from '/three-kit/blocks/stateless_particles.mjs';
    import { createTurntableShadowCatcher } from '/three-kit/blocks/turntable_shadow_catcher.mjs';
    import { createPmremStudio } from '/three-kit/blocks/pmrem_studio.mjs';
    import { createToonGradient, createCelPalette } from '/three-kit/blocks/cel_toon_ink.mjs';
    import { makeCanvasTexture, createCard2DIn3D } from '/three-kit/blocks/card_2d_in_3d.mjs';
    import { createNeonLine2 } from '/three-kit/blocks/neon_line2.mjs';
    import { clamp01, mulberry32 } from '/three-kit/blocks/_utils.mjs';

    window.__KIT__ = {
      THREE, gsap, createDirector, loadModularHumanoid, loadGlbProp,
      createAgyMascot, createClaudeMascot, attachFace2D, loadWavEnvelope,
      mouthFromAmplitude, FACE_MOUTHS, createFastFxaaRenderer, steppedTime,
      createNprSurfaceMaterial, attachInkOutline, applyNprToHumanoid,
      applyNprToObject, createNprSkyDome, createNprPostPass,
      createStatelessParticles, createTurntableShadowCatcher, createPmremStudio,
      createToonGradient, createCelPalette, makeCanvasTexture, createCard2DIn3D,
      createNeonLine2, clamp01, mulberry32,
    };
    window.__HARNESS_READY__ = true;
  </script>
</body>
</html>`);

  const sharedNodeModules = collectSharedNodeModules(tmpDir);
  const sharedThreeKits = collectSharedThreeKits(tmpDir);
  const sharedLocalAssets = collectSharedLocalAssets(tmpDir);
  const server = createStageServer(tmpDir, 'harness.html', sharedNodeModules, sharedThreeKits, sharedLocalAssets);
  let browser = null;
  let page = null;
  const failedRequests = [];
  try {
    await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve));
    const { port } = server.address();

    const puppeteer = await loadPuppeteer(sharedNodeModules);
    const backend = resolveBackend('auto');
    browser = await puppeteer.launch({
      headless: 'new',
      executablePath: findChrome(),
      args: ['--no-sandbox', '--disable-setuid-sandbox', '--disable-dev-shm-usage', ...glArgs(backend)],
      env: backendEnv(backend),
    });

    page = await browser.newPage();
    await page.setViewport({ width: 256, height: 256, deviceScaleFactor: 1 });
    page.on('response', (resp) => {
      if (resp.status() >= 400 && !resp.url().includes('__intentional_404__') && !resp.url().endsWith('.meta.json')) {
        failedRequests.push(`${resp.status()} ${resp.url()}`);
      }
    });
    await page.goto(`http://127.0.0.1:${port}/`, { waitUntil: 'domcontentloaded', timeout: 30000 });
    await page.waitForFunction(() => window.__HARNESS_READY__ === true, { timeout: 20000 });

    await t.test('face_2d.mjs loadWavEnvelope (8/16/24/32 PCM + 32f + EXTENSIBLE + stereo + IEEE-754) & mouthFromAmplitude', async () => {
      const res = await page.evaluate(async () => {
        const { loadWavEnvelope, mouthFromAmplitude, FACE_MOUTHS, mulberry32 } = window.__KIT__;

        function buildWav({ sampleRate = 8000, channels = 1, bitsPerSample = 16, audioFormat = 1, durationSec = 1.0, onlyRightChannel = false, extraJunk = false }) {
          const numFrames = Math.round(sampleRate * durationSec);
          const bytesPerSample = bitsPerSample / 8;
          const blockAlign = channels * bytesPerSample;
          const dataSize = numFrames * blockAlign;
          const isExtensible = audioFormat === 0xFFFE;
          const fmtPayloadSize = isExtensible ? 40 : 16;
          const junkChunkSize = extraJunk ? 16 : 0;
          const totalSize = 12 + (8 + fmtPayloadSize) + junkChunkSize + (8 + dataSize);
          const buf = new ArrayBuffer(totalSize);
          const dv = new DataView(buf);
          const writeStr = (off, s) => { for (let i = 0; i < s.length; i++) dv.setUint8(off + i, s.charCodeAt(i)); };

          writeStr(0, 'RIFF');
          dv.setUint32(4, totalSize - 8, true);
          writeStr(8, 'WAVE');

          let off = 12;
          writeStr(off, 'fmt ');
          dv.setUint32(off + 4, fmtPayloadSize, true);
          dv.setUint16(off + 8, audioFormat, true);
          dv.setUint16(off + 10, channels, true);
          dv.setUint32(off + 12, sampleRate, true);
          dv.setUint32(off + 16, sampleRate * blockAlign, true);
          dv.setUint16(off + 20, blockAlign, true);
          dv.setUint16(off + 22, bitsPerSample, true);
          if (isExtensible) {
            dv.setUint16(off + 24, 22, true);
            dv.setUint16(off + 26, bitsPerSample, true);
            dv.setUint32(off + 28, 3, true);
            // SubFormat GUID: PCM (1) or IEEE_FLOAT (3)
            dv.setUint16(off + 32, bitsPerSample === 32 ? 3 : 1, true);
          }
          off += 8 + fmtPayloadSize;

          if (extraJunk) {
            writeStr(off, 'JUNK');
            dv.setUint32(off + 4, 8, true);
            off += 16;
          }

          writeStr(off, 'data');
          dv.setUint32(off + 4, dataSize, true);
          off += 8;

          for (let f = 0; f < numFrames; f++) {
            // Put loud 440Hz sine on [0.2s .. 0.8s], silence on [0 .. 0.1s]
            const t = f / sampleRate;
            const s = (t >= 0.2 && t <= 0.8) ? Math.sin(2 * Math.PI * 440 * t) * 0.9 : 0;
            for (let ch = 0; ch < channels; ch++) {
              const v = (onlyRightChannel && ch === 0) ? 0 : s;
              const p = off + f * blockAlign + ch * bytesPerSample;
              if (bitsPerSample === 8) {
                dv.setUint8(p, Math.max(0, Math.min(255, Math.round(v * 127 + 128))));
              } else if (bitsPerSample === 16) {
                dv.setInt16(p, Math.round(v * 32767), true);
              } else if (bitsPerSample === 24) {
                let iv = Math.round(v * 8388607);
                if (iv < 0) iv += 0x1000000;
                dv.setUint8(p, iv & 0xFF);
                dv.setUint8(p + 1, (iv >> 8) & 0xFF);
                dv.setUint8(p + 2, (iv >> 16) & 0xFF);
              } else if (bitsPerSample === 32) {
                if (audioFormat === 3 || isExtensible) dv.setFloat32(p, v, true);
                else dv.setInt32(p, Math.round(v * 2147483647), true);
              }
            }
          }
          return buf;
        }

        const origFetch = window.fetch;
        const mockBuffers = new Map();
        window.fetch = async (url) => {
          if (mockBuffers.has(url)) {
            const ab = mockBuffers.get(url);
            return { ok: true, status: 200, arrayBuffer: async () => ab.slice(0) };
          }
          return origFetch(url);
        };

        try {
          const configs = [
            { name: 'pcm8', bitsPerSample: 8, audioFormat: 1, channels: 1 },
            { name: 'pcm16', bitsPerSample: 16, audioFormat: 1, channels: 1, extraJunk: true },
            { name: 'pcm24', bitsPerSample: 24, audioFormat: 1, channels: 2 },
            { name: 'pcm32int', bitsPerSample: 32, audioFormat: 1, channels: 1 },
            { name: 'float32', bitsPerSample: 32, audioFormat: 3, channels: 2 },
            { name: 'extensible32f', bitsPerSample: 32, audioFormat: 0xFFFE, channels: 2 },
            { name: 'stereoRightOnly', bitsPerSample: 16, audioFormat: 1, channels: 2, onlyRightChannel: true },
          ];
          const results = [];
          for (const cfg of configs) {
            const key = `mock://${cfg.name}.wav`;
            mockBuffers.set(key, buildWav(cfg));
            const env = await loadWavEnvelope(key, 30);
            const silentStart = env.sampleAt(0.02);
            const loudMid = env.sampleAt(0.5);
            const beforeZero = env.sampleAt(-0.5);
            const atDur = env.sampleAt(env.duration);
            const afterDur = env.sampleAt(env.duration + 5.0);
            // IEEE-754 exact frame index check (e.g., 7/30, 14/30)
            let anyNan = false;
            for (let i = 0; i < 30; i++) {
              const v = env.sampleAt(i / 30);
              if (!Number.isFinite(v) || v < 0 || v > 1.0001) anyNan = true;
            }
            results.push({ name: cfg.name, silentStart, loudMid, beforeZero, atDur, afterDur, anyNan });
          }

          // Invalid fps & bad header must throw cleanly
          let badFpsThrew = false;
          try { await loadWavEnvelope('mock://pcm16.wav', 0); } catch { badFpsThrew = true; }
          mockBuffers.set('mock://bad.wav', new Uint8Array([1, 2, 3, 4]).buffer);
          let badHeaderThrew = false;
          try { await loadWavEnvelope('mock://bad.wav', 24); } catch { badHeaderThrew = true; }

          // mouthFromAmplitude property trials
          const rng = mulberry32(9911);
          let invalidMouths = 0;
          for (let i = 0; i < 200; i++) {
            const amp = -0.5 + rng() * 2.5;
            const time = rng() * 500;
            const m = mouthFromAmplitude(amp, time, { speaking: rng() > 0.3 });
            if (!FACE_MOUTHS.includes(m)) invalidMouths++;
          }
          return { results, badFpsThrew, badHeaderThrew, invalidMouths };
        } finally {
          window.fetch = origFetch;
        }
      });

      assert.equal(res.invalidMouths, 0);
      assert.equal(res.badFpsThrew, true, 'loadWavEnvelope(fps=0) must throw');
      assert.equal(res.badHeaderThrew, true, 'loadWavEnvelope on garbage bytes must throw');
      for (const r of res.results) {
        assert.equal(r.anyNan, false, `${r.name}: produced non-finite or out-of-range amp`);
        assert.ok(r.silentStart < 0.05, `${r.name}: silent start too loud (${r.silentStart})`);
        assert.ok(r.loudMid > 0.7, `${r.name}: mid sine wave too quiet (${r.loudMid})`);
        assert.equal(r.beforeZero, 0, `${r.name}: t < 0 must return 0`);
        assert.equal(r.atDur, 0, `${r.name}: t == duration must return 0`);
        assert.equal(r.afterDur, 0, `${r.name}: t > duration must return 0`);
      }
    });

    await t.test('steppedTime monotonicity/idempotence + director.mjs cold seek(0) & LoopOnce/PingPong invariance', async () => {
      const res = await page.evaluate(() => {
        const { THREE, createDirector, steppedTime, mulberry32 } = window.__KIT__;

        // steppedTime invariants
        const rng = mulberry32(77);
        for (let i = 0; i < 100; i++) {
          const fps = [12, 15, 24][i % 3];
          const t1 = rng() * 20;
          const t2 = t1 + rng() * 5;
          const s1 = steppedTime(t1, fps);
          const s2 = steppedTime(t2, fps);
          if (s1 > s2 + 1e-6) throw new Error(`steppedTime not monotonic: ${s1} > ${s2}`);
          if (Math.abs(steppedTime(s1, fps) - s1) > 1e-5) throw new Error(`steppedTime not idempotent at ${t1}`);
          if (t1 - s1 < -1e-6 || t1 - s1 > (1 / fps) + 1e-5) throw new Error(`steppedTime bound violated at ${t1}`);
        }

        // Director cold seek(0) must apply fromTo(..., 0) initial values identically to seek(1)->seek(0)
        const cam = new THREE.PerspectiveCamera(45, 1, 0.1, 100);
        const dir = createDirector(cam);
        const target = { x: -999 };
        dir.timeline.fromTo(target, { x: 10 }, { x: 50, duration: 1, ease: 'none' }, 0);
        dir.seek(0);
        const coldVal = target.x;
        dir.seek(1.0);
        const endVal = target.x;
        dir.seek(0);
        const revisitedVal = target.x;

        // LoopOnce + LoopPingPong stateless mixer seek-order invariance
        const objOnce = new THREE.Object3D();
        const objPing = new THREE.Object3D();
        const track = new THREE.NumberKeyframeTrack('.position[x]', [0, 1], [0, 10]);
        const clip = new THREE.AnimationClip('slide', 1, [track]);
        const mOnce = new THREE.AnimationMixer(objOnce);
        const aOnce = mOnce.clipAction(clip);
        aOnce.setLoop(THREE.LoopOnce, 1);
        aOnce.clampWhenFinished = true;
        aOnce.play();
        const mPing = new THREE.AnimationMixer(objPing);
        const aPing = mPing.clipAction(clip);
        aPing.setLoop(THREE.LoopPingPong, Infinity);
        aPing.play();
        dir.bindMixer(mOnce, { start: 0 });
        dir.bindMixer(mPing, { start: 0 });

        dir.seek(0.4);
        const onceAt04First = objOnce.position.x;
        const pingAt04First = objPing.position.x;
        dir.seek(3.5);
        const onceAt35 = objOnce.position.x;
        dir.seek(0.4);
        const onceAt04Back = objOnce.position.x;
        const pingAt04Back = objPing.position.x;

        return { coldVal, endVal, revisitedVal, onceAt04First, onceAt04Back, onceAt35, pingAt04First, pingAt04Back };
      });

      assert.ok(Math.abs(res.coldVal - 10) < 1e-3, `cold seek(0) failed: got ${res.coldVal}`);
      assert.ok(Math.abs(res.endVal - 50) < 1e-3);
      assert.ok(Math.abs(res.coldVal - res.revisitedVal) < 1e-3);
      assert.ok(Math.abs(res.onceAt35 - 10) < 1e-3, `LoopOnce did not clamp at end: ${res.onceAt35}`);
      assert.ok(Math.abs(res.onceAt04First - res.onceAt04Back) < 1e-4, `LoopOnce seek-order mismatch: ${res.onceAt04First} vs ${res.onceAt04Back}`);
      assert.ok(Math.abs(res.pingAt04First - res.pingAt04Back) < 1e-4, `LoopPingPong seek-order mismatch: ${res.pingAt04First} vs ${res.pingAt04Back}`);
    });

    await t.test('glb_prop.mjs loop:false holds final frame + mascot_agy.mjs 60fps seek-order parity & default logoUrl', async () => {
      const res = await page.evaluate(async () => {
        const { loadGlbProp, createAgyMascot, createClaudeMascot, createStatelessParticles, createTurntableShadowCatcher } = window.__KIT__;

        // glb_prop loop:false on CC0 UAL glb
        const prop = await loadGlbProp('/starter-mocap/quaternius_ual_basic_cc0.glb', { loop: false });
        prop.update(99.0);
        const action0 = prop.mixer?._actions?.[0] || null;
        const finalTime = action0 ? action0.time : 0;
        const clipDur = prop.animations?.[0]?.duration || 0;
        prop.dispose();

        // mascot_agy: default logoUrl loads from /tmp stage, 60fps thinking/celebrate seek-order bit parity, visible flag
        const agy = await createAgyMascot();
        const visorCanvas = agy.headGroup.children.find((c) => c.isMesh && c.material?.map?.image?.toDataURL)?.material.map.image;
        agy.setState(1 / 60, { mood: 'thinking', visible: true });
        agy.setState(2 / 60, { mood: 'thinking', visible: true });
        const snapForward = visorCanvas.toDataURL();
        agy.setState(5.0, { mood: 'celebrate', visible: true });
        agy.setState(2 / 60, { mood: 'thinking', visible: true });
        const snapBackward = visorCanvas.toDataURL();
        agy.setState(0, { visible: false });
        const hiddenVis = agy.object.visible;
        agy.dispose();

        // stateless_particles zero-span Z + empty colors must produce zero NaNs
        const parts = createStatelessParticles({ count: 32, bounds: [10, 10, 0], colors: [] });
        let particleNan = false;
        for (const time of [0, 0.5, 2.75, 11.3]) {
          parts.update(time);
          const arr = parts.object.instanceMatrix.array;
          for (let i = 0; i < arr.length; i++) {
            if (!Number.isFinite(arr[i])) particleNan = true;
          }
        }
        parts.dispose();

        // mascot_claude + turntable_shadow_catcher dispose cleanly
        const claude = createClaudeMascot();
        claude.setState(0.5);
        claude.dispose();
        const stage = createTurntableShadowCatcher({ radius: 2 });
        stage.dispose();

        return { finalTime, clipDur, parity: snapForward === snapBackward, hiddenVis, particleNan };
      });

      assert.ok(res.clipDur > 0, 'CC0 UAL GLB must have positive clip duration');
      assert.ok(res.finalTime >= res.clipDur - 1e-3, `glb_prop loop:false wrapped instead of clamping: ${res.finalTime} vs ${res.clipDur}`);
      assert.equal(res.parity, true, 'mascot_agy 60fps visor canvas diverged across seek order');
      assert.equal(res.hiddenVis, false, 'mascot_agy setState({ visible: false }) must hide root');
      assert.equal(res.particleNan, false, 'stateless_particles produced NaN with zero-span bounds or empty colors');
    });

    await t.test('modular_humanoid.mjs CC0 rig + face_2d.mjs scaling/wink/dispose + NPR & FXAA alpha preservation', async () => {
      const res = await page.evaluate(async () => {
        const {
          THREE, loadModularHumanoid, attachFace2D, createFastFxaaRenderer,
          createNprSurfaceMaterial, attachInkOutline, applyNprToHumanoid,
          applyNprToObject, createNprSkyDome, createNprPostPass, createPmremStudio,
        } = window.__KIT__;

        // 1. Load CC0 Mannequin + CC0 UAL clips
        const h = await loadModularHumanoid('/starter-mocap/quaternius_mannequin_cc0.glb', { scale: 1.0 });
        const parentGroup = new THREE.Group();
        parentGroup.position.set(0, 5.0, 0); // non-zero parent world Y!
        parentGroup.add(h.object);
        parentGroup.updateMatrixWorld(true);

        const loadedClip = await h.loadClip('/starter-mocap/quaternius_ual_basic_cc0.glb', {
          name: 'walk',
          autoFloor: true,
          groundOffset: 0.25,
        });
        // Check autoFloor groundOffset preserved despite parentGroup.position.y = 5.0!
        h.setClipPose('walk', 0.35);
        parentGroup.updateMatrixWorld(true);
        const box = new THREE.Box3().setFromObject(h.object);
        const localMinY = box.min.y - parentGroup.position.y;

        // Check zero NaN across bones + out-of-order seek bit-exactness
        const snapBones = () => Object.values(h.bones).flatMap((b) => [
          b.position.x, b.position.y, b.position.z,
          b.quaternion.x, b.quaternion.y, b.quaternion.z, b.quaternion.w,
        ]);
        h.setClipPose('walk', 0.42);
        const bFirst = snapBones();
        h.setClipPose('walk', 1.85);
        h.setClipPose('walk', 0.42);
        const bBack = snapBones();
        const boneNan = bFirst.some((v) => !Number.isFinite(v));
        const boneMaxDiff = bFirst.reduce((m, v, i) => Math.max(m, Math.abs(v - bBack[i])), 0);

        // blink:false restores eyes even at blink peak t=3.30
        h.setPose(3.30, { pose: 'idle', blink: true });
        h.setPose(3.30, { pose: 'idle', blink: false });
        const eyesRestored = (h.parts.eyes || []).every((m) => m.visible === true);

        // attachProp immediate sync + lockUpright + detachProp
        const cup = new THREE.Mesh(new THREE.BoxGeometry(0.1, 0.2, 0.1), new THREE.MeshBasicMaterial());
        const anchor = h.attachProp('RightHand', cup, { lockUpright: true });
        h.setPose(0.5, { pose: 'wave' });
        parentGroup.updateMatrixWorld(true);
        const upVec = new THREE.Vector3(0, 1, 0).applyQuaternion(cup.getWorldQuaternion(new THREE.Quaternion()));
        const uprightDot = upVec.y;
        const detached = h.detachProp(anchor);
        cup.geometry.dispose();
        cup.material.dispose();

        // 2. attachFace2D at resolution=256 AND 1024 + wink + __isFace2D skip in applyNprToObject + dispose
        const face256 = attachFace2D(h, { style: 'anime', resolution: 256 });
        const faceObjectAliasOk = face256.object === face256.mesh && face256.mesh.userData.__isFace2D === true;
        face256.setState(3.29, { expr: 'wink', mouth: 'A' }); // peak blink time
        const ctx256 = face256.canvas.getContext('2d');
        const rightHalfData = ctx256.getImageData(128, 60, 120, 160).data;
        let rightNonZero = 0;
        for (let i = 3; i < rightHalfData.length; i += 4) if (rightHalfData[i] > 20) rightNonZero++;

        // applyNprToObject MUST skip __isFace2D mesh!
        const origFaceMat = face256.mesh.material;
        const nprRes = applyNprToObject(h.object, { style: 'anime' });
        const faceMatPreserved = face256.mesh.material === origFaceMat;
        nprRes.dispose();

        face256.dispose();
        const eyesUnhiddenAfterFaceDispose = (h.parts.eyes || []).every((m) => !m.userData.__face2dHidden && m.visible === true);

        // 3. NPR helpers: lightDir array & zero guard, parentless attachInkOutline, sky.object === sky.mesh
        const matArr = createNprSurfaceMaterial({ lightDir: [1, 1, 1] });
        const matZero = createNprSurfaceMaterial({ lightDir: [0, 0, 0] });
        const lightDirsFinite = Number.isFinite(matArr.uniforms.uLightDir.value.x) && Number.isFinite(matZero.uniforms.uLightDir.value.x) && matZero.uniforms.uLightDir.value.length() > 0.99;
        matArr.dispose();
        matZero.dispose();

        // Parentless SkinnedMesh with local TRS must NOT throw and MUST copy local position/quaternion/scale
        const skGeo = new THREE.BoxGeometry(1, 1, 1);
        const orphanSkinned = new THREE.SkinnedMesh(skGeo, new THREE.MeshBasicMaterial());
        const b0 = new THREE.Bone();
        orphanSkinned.add(b0);
        orphanSkinned.bind(new THREE.Skeleton([b0]));
        orphanSkinned.position.set(1, 2, 3);
        const outline = attachInkOutline(orphanSkinned);
        const outlineOk = !!outline?.hull && outline.hull.position.x === 1 && outline.hull.position.y === 2 && outline.hull.position.z === 3;
        orphanSkinned.geometry.dispose();
        orphanSkinned.material.dispose();
        outline.material.dispose();

        const sky = createNprSkyDome('anime', 30);
        const skyAliasOk = sky.object === sky.mesh;
        sky.dispose();

        const humNpr = applyNprToHumanoid(h, { style: 'vector' });
        humNpr.dispose();

        // 4. FXAA & NPR post-pass ALPHA PRESERVATION on transparent WebGL backbuffer!
        const canvas = document.getElementById('gl');
        const renderer = new THREE.WebGLRenderer({ canvas, antialias: false, alpha: true, preserveDrawingBuffer: true });
        renderer.setSize(128, 128, false);
        renderer.setClearColor(0x000000, 0);

        const scene = new THREE.Scene();
        const pmrem = createPmremStudio(renderer, scene);
        const hadEnv = scene.environment !== null;
        pmrem.dispose();
        const clearedEnv = scene.environment === null;

        const cam = new THREE.PerspectiveCamera(45, 1, 0.1, 20);
        cam.position.set(0, 0, 4);
        const cube = new THREE.Mesh(new THREE.BoxGeometry(1.2, 1.2, 1.2), new THREE.MeshBasicMaterial({ color: 0xff3366 }));
        scene.add(cube);

        const gl = renderer.getContext();
        const readAlpha = (x, y) => {
          const px = new Uint8Array(4);
          gl.readPixels(x, y, 1, 1, gl.RGBA, gl.UNSIGNED_BYTE, px);
          return px[3];
        };

        const fxaa = createFastFxaaRenderer(renderer, { width: 128, height: 128 });
        fxaa.render(scene, cam);
        const fxaaCornerAlpha = readAlpha(2, 2);
        const fxaaCenterAlpha = readAlpha(64, 64);
        fxaa.dispose();

        const nprPost = createNprPostPass(renderer, { width: 128, height: 128, style: 'anime' });
        nprPost.render(scene, cam, 0.5);
        const nprCornerAlpha = readAlpha(2, 2);
        const nprCenterAlpha = readAlpha(64, 64);
        nprPost.dispose();

        cube.geometry.dispose();
        cube.material.dispose();
        renderer.dispose();
        h.dispose();

        return {
          clipLoaded: !!loadedClip,
          localMinY,
          boneNan,
          boneMaxDiff,
          eyesRestored,
          uprightDot,
          detached,
          faceObjectAliasOk,
          rightNonZero,
          faceMatPreserved,
          eyesUnhiddenAfterFaceDispose,
          lightDirsFinite,
          outlineOk,
          skyAliasOk,
          hadEnv,
          clearedEnv,
          fxaaCornerAlpha,
          fxaaCenterAlpha,
          nprCornerAlpha,
          nprCenterAlpha,
        };
      });

      assert.equal(res.clipLoaded, true);
      assert.equal(res.boneNan, false, 'CC0 humanoid produced NaN bone matrix');
      assert.ok(res.boneMaxDiff < 1e-5, `CC0 humanoid out-of-order seek diverged: ${res.boneMaxDiff}`);
      assert.ok(Math.abs(res.localMinY - 0.25) < 0.20, `autoFloor groundOffset=0.25 broken under parent Y=5: localMinY=${res.localMinY}`);
      assert.equal(res.eyesRestored, true, 'blink:false failed to restore eye visibility');
      assert.ok(res.uprightDot > 0.99, `lockUpright prop tilted: dot=${res.uprightDot}`);
      assert.equal(res.detached, true, 'detachProp failed');
      assert.equal(res.faceObjectAliasOk, true, 'attachFace2D missing .object alias or __isFace2D tag');
      assert.ok(res.rightNonZero > 40, `face_2d resolution=256 failed to draw right half: ${res.rightNonZero}px`);
      assert.equal(res.faceMatPreserved, true, 'applyNprToObject overwrote Face2D material');
      assert.equal(res.eyesUnhiddenAfterFaceDispose, true, 'face2d.dispose() did not restore 3D eyes');
      assert.equal(res.lightDirsFinite, true, 'createNprSurfaceMaterial failed array/zero lightDir');
      assert.equal(res.outlineOk, true, 'attachInkOutline failed parentless mesh or local TRS copy');
      assert.equal(res.skyAliasOk, true, 'createNprSkyDome missing .object alias');
      assert.equal(res.hadEnv, true);
      assert.equal(res.clearedEnv, true, 'pmrem.dispose() did not clear scene.environment');
      assert.equal(res.fxaaCornerAlpha, 0, `FXAA flattened transparent corner alpha to ${res.fxaaCornerAlpha}`);
      assert.equal(res.fxaaCenterAlpha, 255, `FXAA center cube alpha unexpected: ${res.fxaaCenterAlpha}`);
      assert.equal(res.nprCornerAlpha, 0, `NPR post-pass flattened transparent corner alpha to ${res.nprCornerAlpha}`);
      assert.equal(res.nprCenterAlpha, 255, `NPR post-pass center cube alpha unexpected: ${res.nprCenterAlpha}`);
    });

    await t.test('single-mesh humanoid fallback exposes parts.body, face + NPR palette styling', async () => {
      const res = await page.evaluate(async () => {
        const { THREE, loadModularHumanoid, attachFace2D, applyNprToHumanoid } = window.__KIT__;
        const h = await loadModularHumanoid('/starter-mocap/quaternius_mannequin_cc0.glb', { scale: 1.0 });
        const bodyMeshes = h.parts.body || [];
        const otherMeshes = h.parts.other || [];
        const bodyIsSingleMesh = bodyMeshes.length > 0 && bodyMeshes.every((m) => m.isMesh);
        const noDouble = otherMeshes.every((m) => !bodyMeshes.includes(m));

        // face_2d defensive fallback: simulate a classifier that only filled parts.other.
        const otherOnlyHumanoid = {
          object: h.object,
          bones: h.bones,
          resetPose: h.resetPose,
          attachProp: h.attachProp,
          parts: { other: bodyMeshes },
        };
        const face = attachFace2D(otherOnlyHumanoid, { resolution: 128 });
        const faceOk = !!face?.mesh && face.mesh.userData.__isFace2D === true;
        face.dispose();

        // NPR palette fallback for a generic other-only humanoid must not be gray.
        const fakeMesh = new THREE.Mesh(new THREE.BoxGeometry(1, 1, 1), new THREE.MeshBasicMaterial());
        const fallbackNpr = applyNprToHumanoid({ parts: { other: [fakeMesh] } }, { style: 'anime', role: 'male' });
        const fallbackColor = fallbackNpr.materials[0].mat.uniforms.uColor.value.getHexString();
        fallbackNpr.dispose();
        fakeMesh.geometry.dispose();
        fakeMesh.material.dispose();

        const humNpr = applyNprToHumanoid(h, { style: 'anime', role: 'male' });
        const styled = humNpr.materials.length > 0 && humNpr.materials.every((e) => e.mat.isShaderMaterial);
        humNpr.dispose();

        h.dispose();
        return {
          bodyCount: bodyMeshes.length,
          bodyIsSingleMesh,
          noDouble,
          faceOk,
          fallbackColor,
          styled,
        };
      });

      assert.ok(res.bodyCount > 0, 'expected single-mesh mannequin promoted into parts.body');
      assert.equal(res.bodyIsSingleMesh, true, 'parts.body must contain mesh entries');
      assert.equal(res.noDouble, true, 'promoted meshes must not remain in parts.other');
      assert.equal(res.faceOk, true, 'face_2d parts.other fallback failed');
      assert.notEqual(res.fallbackColor, 'cccccc', `NPR fallback used unstyled gray ${res.fallbackColor}`);
      assert.equal(res.styled, true, 'applyNprToHumanoid did not apply NPR shader materials');
    });

    await t.test('formal invariants: clamp01/steppedTime/director beats/WAV hardening/particles parity/FXAA resize/NaN safety', async () => {
      const res = await page.evaluate(async () => {
        const {
          THREE, clamp01, steppedTime, mulberry32, createDirector,
          loadWavEnvelope, mouthFromAmplitude, FACE_MOUTHS,
          createStatelessParticles, loadGlbProp, createAgyMascot, createClaudeMascot,
          loadModularHumanoid, attachFace2D, applyNprToHumanoid, createFastFxaaRenderer,
        } = window.__KIT__;

        // 1. clamp01 NaN/Infinity/-0 invariants
        const clampOk = clamp01(NaN) === 0
          && clamp01(-Infinity) === 0
          && clamp01(Infinity) === 1
          && clamp01(-0) === 0
          && clamp01(0.42) === 0.42;

        // 2. steppedTime exact IEEE-754 idempotence across tricky rates (12, 14, 23.976, 24, 29.97, 49, 60)
        const rng = mulberry32(20261215);
        const fpsList = [12, 14, 23.976, 24, 29.97, 49, 60];
        let steppedFailures = 0;
        for (const fps of fpsList) {
          for (let i = 0; i < 60; i++) {
            const tVal = (i < 20) ? i / fps : rng() * 50;
            const s1 = steppedTime(tVal, fps);
            const s2 = steppedTime(s1, fps);
            if (!Number.isFinite(s1) || Math.abs(s2 - s1) > 1e-12) steppedFailures++;
          }
        }
        const steppedNaNOk = steppedTime(NaN, 12) === 0 && steppedTime(1.5, 0) === 1.5 && steppedTime(1.5, -12) === 1.5;

        // 3. director.mjs overlapping camera beats + inverted end<start + negative timeScale wrap
        const cam = new THREE.PerspectiveCamera(45, 1, 0.1, 100);
        const dir = createDirector(cam, {
          beats: [
            { start: 0, end: 5, preset: 'rack_dolly', fromPos: [0, 0, 10], toPos: [0, 0, 0], target: [0, 0, -5], arcX: 0, arcY: 0, ease: 'none' },
            { start: 2, end: 3, preset: 'rack_dolly', fromPos: [50, 0, 10], toPos: [50, 0, 10], target: [50, 0, 0], arcX: 0, arcY: 0, ease: 'none' },
          ],
        });
        dir.seek(1.0);
        const camAt1X = cam.position.x;
        dir.seek(2.5);
        const camAt25X = cam.position.x;
        dir.seek(4.0);
        const camAt4X = cam.position.x;
        const camAt4Z = cam.position.z;

        // Inverted beat end < start must not produce NaN
        const camInv = new THREE.PerspectiveCamera(45, 1, 0.1, 100);
        const dirInv = createDirector(camInv, { beats: [{ start: 3, end: 1, preset: 'punch_in' }] });
        dirInv.seek(2);
        const invFinite = Number.isFinite(camInv.position.x) && Number.isFinite(camInv.position.z);

        // Negative timeScale modular wrap on bindMixer (while t < start holds at 0)
        const objRev = new THREE.Object3D();
        const revTrack = new THREE.NumberKeyframeTrack('.position[x]', [0, 1], [0, 10]);
        const revClip = new THREE.AnimationClip('rev', 1, [revTrack]);
        const mRev = new THREE.AnimationMixer(objRev);
        mRev.clipAction(revClip).play();
        dir.bindMixer(mRev, { start: 1.0, timeScale: -1.0, loopDuration: 1.0 });
        dir.seek(0.5);
        const revBeforeStart = objRev.position.x;
        dir.seek(1.25);
        const revAt125 = objRev.position.x; // (-0.25 mod 1) = 0.75 -> x = 7.5

        // 4. face_2d.mjs malformed WAV rejection & negative-t/NaN-amp mouthFromAmplitude
        const origFetch = window.fetch;
        const mockBufs = new Map();
        const mkBuf = (bytes) => new Uint8Array(bytes).buffer;
        // Not RIFF/WAVE
        mockBufs.set('mock://notriff.wav', mkBuf(new Array(64).fill(0x41)));
        // Valid RIFF/WAVE with missing fmt chunk (only data)
        {
          const b = new ArrayBuffer(28);
          const dv = new DataView(b);
          const ws = (o, s) => { for (let i = 0; i < s.length; i++) dv.setUint8(o + i, s.charCodeAt(i)); };
          ws(0, 'RIFF'); dv.setUint32(4, 20, true); ws(8, 'WAVE');
          ws(12, 'data'); dv.setUint32(16, 8, true);
          mockBufs.set('mock://nofmt.wav', b);
        }
        // Truncated fmt chunk (sz=8 < 16)
        {
          const b = new ArrayBuffer(36);
          const dv = new DataView(b);
          const ws = (o, s) => { for (let i = 0; i < s.length; i++) dv.setUint8(o + i, s.charCodeAt(i)); };
          ws(0, 'RIFF'); dv.setUint32(4, 28, true); ws(8, 'WAVE');
          ws(12, 'fmt '); dv.setUint32(16, 8, true);
          ws(28, 'data'); dv.setUint32(32, 0, true);
          mockBufs.set('mock://truncfmt.wav', b);
        }
        // Float format (3) with invalid 16-bit depth
        {
          const b = new ArrayBuffer(44);
          const dv = new DataView(b);
          const ws = (o, s) => { for (let i = 0; i < s.length; i++) dv.setUint8(o + i, s.charCodeAt(i)); };
          ws(0, 'RIFF'); dv.setUint32(4, 36, true); ws(8, 'WAVE');
          ws(12, 'fmt '); dv.setUint32(16, 16, true);
          dv.setUint16(20, 3, true); dv.setUint16(22, 1, true); dv.setUint32(24, 8000, true);
          dv.setUint32(28, 16000, true); dv.setUint16(32, 2, true); dv.setUint16(34, 16, true);
          ws(36, 'data'); dv.setUint32(40, 0, true);
          mockBufs.set('mock://float16.wav', b);
        }
        window.fetch = async (url) => {
          if (mockBufs.has(url)) return { ok: true, status: 200, arrayBuffer: async () => mockBufs.get(url).slice(0) };
          return origFetch(url);
        };
        const wavRejects = {};
        try {
          for (const k of mockBufs.keys()) {
            let threw = false;
            try { await loadWavEnvelope(k, 24); } catch { threw = true; }
            wavRejects[k] = threw;
          }
        } finally {
          window.fetch = origFetch;
        }
        const negMouth = mouthFromAmplitude(0.5, -12.34, { speaking: true });
        const nanMouth = mouthFromAmplitude(NaN, -5.0, { speaking: true });
        const mouthGuardsOk = FACE_MOUTHS.includes(negMouth) && FACE_MOUTHS.includes(nanMouth);

        // 5. stateless_particles exact Three.js Euler(XYZ) matrix parity + NaN/count=0/dispose detach
        let maxParticleErr = 0;
        const tmpMat = new THREE.Matrix4();
        const dummy = new THREE.Object3D();
        const dp = new THREE.Vector3(), dq = new THREE.Quaternion(), ds = new THREE.Vector3();
        for (const preset of ['dust', 'sparks', 'snow', 'confetti', 'speed_lines']) {
          const p = createStatelessParticles({ preset, count: 16, seed: 1234 });
          p.update(1.73);
          for (let i = 0; i < 16; i++) {
            p.object.getMatrixAt(i, tmpMat);
            tmpMat.decompose(dp, dq, ds);
            dummy.position.copy(dp);
            dummy.rotation.setFromQuaternion(dq, 'XYZ');
            dummy.scale.copy(ds);
            dummy.updateMatrix();
            for (let k = 0; k < 16; k++) {
              maxParticleErr = Math.max(maxParticleErr, Math.abs(tmpMat.elements[k] - dummy.matrix.elements[k]));
            }
          }
          p.dispose();
        }
        const pZero = createStatelessParticles({ count: 0, bounds: [-5, NaN, 0], speed: NaN });
        const pHolder = new THREE.Group();
        pHolder.add(pZero.object);
        pZero.update(NaN);
        pZero.dispose();
        const particleDetached = pZero.object.parent === null;

        // 6. glb_prop negative timeScale & mascot dispose detach
        const revProp = await loadGlbProp('/starter-mocap/quaternius_ual_basic_cc0.glb', { loop: true, timeScale: -1.0 });
        revProp.update(0.25);
        const revPropTime = revProp.mixer?._actions?.[0]?.time ?? 0;
        revProp.update(NaN);
        revProp.dispose();

        const mScene = new THREE.Scene();
        const agy2 = await createAgyMascot();
        const claude2 = createClaudeMascot();
        mScene.add(agy2.object, claude2.object);
        agy2.dispose();
        claude2.dispose();
        const mascotsDetached = agy2.object.parent === null && claude2.object.parent === null;

        // 7. modular_humanoid blendClips parity + NaN resilience + applyNprToHumanoid skipping __isFace2D
        const h = await loadModularHumanoid('/starter-mocap/quaternius_mannequin_cc0.glb');
        const clips = await h.loadClips('/starter-mocap/quaternius_ual_basic_cc0.glb');
        const clipNames = Object.keys(clips);
        h.blendClips(clipNames[0], 0.3, clipNames[1], 0.6, 0.5);
        const blend1 = Object.values(h.bones).flatMap((b) => [b.quaternion.x, b.quaternion.y, b.quaternion.z, b.quaternion.w]);
        h.blendClips(clipNames[0], 1.2, clipNames[1], 0.1, 0.8);
        h.blendClips(clipNames[0], 0.3, clipNames[1], 0.6, 0.5);
        const blend2 = Object.values(h.bones).flatMap((b) => [b.quaternion.x, b.quaternion.y, b.quaternion.z, b.quaternion.w]);
        const blendNan = blend1.some((v) => !Number.isFinite(v));
        const blendDiff = blend1.reduce((m, v, i) => Math.max(m, Math.abs(v - blend2[i])), 0);
        h.setPose(NaN, { pose: 'walk', speed: NaN, headYaw: NaN, headPitch: NaN });
        const poseNan = Object.values(h.bones).some((b) => !Number.isFinite(b.quaternion.x) || !Number.isFinite(b.position.y));

        const f2 = attachFace2D(h, { resolution: 128 });
        h.parts.body.push(f2.mesh); // simulate caller or mesh list containing Face2D
        const origFaceMat2 = f2.mesh.material;
        const humNpr2 = applyNprToHumanoid(h, { style: 'anime' });
        const humNprSkippedFace = f2.mesh.material === origFaceMat2;
        humNpr2.dispose();
        f2.dispose();
        h.dispose();

        // 8. FXAA dynamic resize invariant
        const canvas = document.getElementById('gl');
        const renderer = new THREE.WebGLRenderer({ canvas, antialias: false, alpha: true, preserveDrawingBuffer: true });
        renderer.setSize(128, 128, false);
        renderer.setClearColor(0x000000, 0);
        const scene = new THREE.Scene();
        const cam2 = new THREE.PerspectiveCamera(45, 1, 0.1, 20);
        cam2.position.set(0, 0, 4);
        const box = new THREE.Mesh(new THREE.BoxGeometry(1.2, 1.2, 1.2), new THREE.MeshBasicMaterial({ color: 0x22d3ee }));
        scene.add(box);
        const fxaa = createFastFxaaRenderer(renderer, { width: 128, height: 128 });
        fxaa.render(scene, cam2);
        // Resize renderer without recreating fxaa
        renderer.setSize(192, 96, false);
        cam2.aspect = 192 / 96;
        cam2.updateProjectionMatrix();
        fxaa.render(scene, cam2);
        const gl = renderer.getContext();
        const pxCorner = new Uint8Array(4);
        const pxCenter = new Uint8Array(4);
        gl.readPixels(2, 2, 1, 1, gl.RGBA, gl.UNSIGNED_BYTE, pxCorner);
        gl.readPixels(96, 48, 1, 1, gl.RGBA, gl.UNSIGNED_BYTE, pxCenter);
        fxaa.dispose();
        box.geometry.dispose();
        box.material.dispose();
        renderer.dispose();

        return {
          clampOk, steppedFailures, steppedNaNOk,
          camAt1X, camAt25X, camAt4X, camAt4Z, invFinite,
          revBeforeStart, revAt125,
          wavRejects, mouthGuardsOk,
          maxParticleErr, particleDetached,
          revPropTime, mascotsDetached,
          blendNan, blendDiff, poseNan, humNprSkippedFace,
          resizeCornerAlpha: pxCorner[3], resizeCenterAlpha: pxCenter[3],
        };
      });

      assert.equal(res.clampOk, true, 'clamp01 failed NaN/Infinity/-0 invariants');
      assert.equal(res.steppedFailures, 0, `steppedTime broke idempotence ${res.steppedFailures} times`);
      assert.equal(res.steppedNaNOk, true, 'steppedTime failed NaN/non-positive fps guard');
      assert.ok(Math.abs(res.camAt1X) < 1e-2, `beat0 at t=1 expected x~0, got ${res.camAt1X}`);
      assert.ok(Math.abs(res.camAt25X - 50) < 1e-2, `cutaway beat1 at t=2.5 expected x~50, got ${res.camAt25X}`);
      assert.ok(Math.abs(res.camAt4X) < 1e-2 && Math.abs(res.camAt4Z - 2) < 0.25, `at t=4.0 director must return to enclosing beat0, got (${res.camAt4X}, ${res.camAt4Z})`);
      assert.equal(res.invFinite, true, 'inverted end<start beat produced NaN');
      assert.ok(Math.abs(res.revBeforeStart) < 1e-3, `mixer before start must hold 0, got ${res.revBeforeStart}`);
      assert.ok(Math.abs(res.revAt125 - 7.5) < 0.05, `negative timeScale bindMixer did not wrap modulo loopDuration: got ${res.revAt125}`);
      for (const [k, threw] of Object.entries(res.wavRejects)) {
        assert.equal(threw, true, `malformed WAV ${k} was not rejected`);
      }
      assert.equal(res.mouthGuardsOk, true, 'mouthFromAmplitude failed negative t or NaN amp guard');
      assert.ok(res.maxParticleErr < 1e-5, `stateless_particles matrix diverged from THREE.Object3D: ${res.maxParticleErr}`);
      assert.equal(res.particleDetached, true, 'stateless_particles.dispose() did not detach mesh');
      assert.ok(res.revPropTime > 0, `glb_prop negative timeScale froze at ${res.revPropTime}`);
      assert.equal(res.mascotsDetached, true, 'mascot dispose() did not detach root from parent');
      assert.equal(res.blendNan, false, 'blendClips produced NaN');
      assert.ok(res.blendDiff < 1e-5, `blendClips seek-order diverged: ${res.blendDiff}`);
      assert.equal(res.poseNan, false, 'setPose(NaN) produced NaN bone state');
      assert.equal(res.humNprSkippedFace, true, 'applyNprToHumanoid overwrote __isFace2D mesh');
      assert.equal(res.resizeCornerAlpha, 0, `FXAA dynamic resize broke corner alpha: ${res.resizeCornerAlpha}`);
      assert.equal(res.resizeCenterAlpha, 255, `FXAA dynamic resize broke center alpha: ${res.resizeCenterAlpha}`);
    });

    await t.test('remaining blocks invariants: cel_toon_ink, card_2d_in_3d, neon_line2, turntable volume conservation', async () => {
      const res = await page.evaluate(() => {
        const {
          THREE, createToonGradient, createCelPalette,
          makeCanvasTexture, createCard2DIn3D, createNeonLine2,
          createTurntableShadowCatcher,
        } = window.__KIT__;

        // 1. cel_toon_ink empty & non-finite levels
        const gEmpty = createToonGradient([]);
        const gNan = createToonGradient([NaN, -50, 999]);
        const toonOk = gEmpty.image.width >= 1 && gNan.image.width === 3
          && gNan.image.data[0] === 175 && gNan.image.data[4] === 0 && gNan.image.data[8] === 255;
        gEmpty.dispose();
        gNan.dispose();
        const pal = createCelPalette({ levels: [] });
        const celBox = pal.box(1, 1, 1, 0x38bdf8, { outline: 'both' });
        const celOk = celBox.children.length === 2;
        celBox.geometry.dispose();
        celBox.material.dispose();
        pal.dispose();

        // 2. card_2d_in_3d zero canvas size + NaN t + dispose detach
        const tex = makeCanvasTexture(0, -10, (ctx, w, h) => {
          ctx.fillStyle = '#22d3ee';
          ctx.fillRect(0, 0, w, h);
        });
        const cardScene = new THREE.Scene();
        const card = createCard2DIn3D({ texture: tex, bobAmp: 0.25, position: [0, 1.5, 0] });
        cardScene.add(card.object);
        card.update(NaN);
        const cardPosFinite = Number.isFinite(card.object.position.y);
        card.dispose();
        tex.dispose();
        const cardDetached = card.object.parent === null;

        // 3. neon_line2 init reveal state, [0,0] resolution clamp, NaN t, dispose detach
        const lineScene = new THREE.Scene();
        const neon = createNeonLine2({
          points: [[0, 0, 0], [1, 1, 0], [2, 0, 1]],
          dashed: true,
          drawStart: 1.0,
          drawEnd: 2.0,
          resolution: [0, 0],
        });
        lineScene.add(neon.object);
        const initHidden = neon.object.visible === false && neon.geometry.instanceCount === 0;
        const resClamped = neon.material.resolution.x >= 1 && neon.material.resolution.y >= 1;
        neon.update(NaN);
        const dashFinite = Number.isFinite(neon.material.dashOffset);
        neon.update(2.0);
        const fullDrawn = neon.object.visible === true && neon.geometry.instanceCount > 0;
        neon.dispose();
        const neonDetached = neon.object.parent === null;

        // 4. turntable_shadow_catcher NaN safety + exact volume conservation under extreme squashAmp
        const tt = createTurntableShadowCatcher({ hopAmp: 0.5, squashAmp: -5.0 });
        tt.update(NaN);
        const ttNanSafe = Number.isFinite(tt.mount.position.y) && Number.isFinite(tt.mount.scale.x);
        let maxVolErr = 0;
        let minScaleY = Infinity;
        for (const sq of [-5.0, -1.5, 0.08, 2.5, 8.0]) {
          const t2 = createTurntableShadowCatcher({ hopAmp: 0.4, squashAmp: sq });
          for (let k = 0; k < 25; k++) {
            t2.update(k * 0.07);
            const s = t2.mount.scale;
            const vol = s.x * s.y * s.z;
            maxVolErr = Math.max(maxVolErr, Math.abs(vol - 1.0));
            minScaleY = Math.min(minScaleY, s.y);
          }
          t2.dispose();
        }
        tt.dispose();

        return {
          toonOk, celOk, cardPosFinite, cardDetached,
          initHidden, resClamped, dashFinite, fullDrawn, neonDetached,
          ttNanSafe, maxVolErr, minScaleY,
        };
      });

      assert.equal(res.toonOk, true, 'createToonGradient failed empty/NaN level guard');
      assert.equal(res.celOk, true, 'createCelPalette.box outline failed');
      assert.equal(res.cardPosFinite, true, 'card_2d_in_3d update(NaN) produced NaN position');
      assert.equal(res.cardDetached, true, 'card_2d_in_3d dispose() did not detach');
      assert.equal(res.initHidden, true, 'neon_line2 drawStart>0 flashed visible before first update');
      assert.equal(res.resClamped, true, 'neon_line2 allowed 0x0 resolution');
      assert.equal(res.dashFinite, true, 'neon_line2 update(NaN) produced NaN dashOffset');
      assert.equal(res.fullDrawn, true, 'neon_line2 did not draw at t=drawEnd');
      assert.equal(res.neonDetached, true, 'neon_line2 dispose() did not detach from parent');
      assert.equal(res.ttNanSafe, true, 'turntable update(NaN) produced NaN');
      assert.ok(res.minScaleY >= 0.5, `turntable scale.y fell below 0.5: ${res.minScaleY}`);
      assert.ok(res.maxVolErr < 1e-6, `turntable volume conservation violated: max err=${res.maxVolErr}`);
    });

    assert.deepEqual(failedRequests, [], `Unexpected HTTP >=400 requests in harness: ${failedRequests.join(', ')}`);
  } finally {
    if (page) await page.close().catch(() => {});
    if (browser) await browser.close().catch(() => {});
    server.close();
    cleanupNvidiaIcd();
    fs.rmSync(tmpDir, { recursive: true, force: true });
  }
});
