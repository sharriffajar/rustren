#!/usr/bin/env node
/**
 * Deterministic zero-framework Three.js -> MP4/WebM renderer for rustren hybrid 2.5D/3D scenes.
 * Supports multi-worker parallel headless Chromium (--workers N), VP9 alpha (--alpha),
 * shared /node_modules/ mounting, strict path-traversal & network isolation, and
 * fast JPEG/MJPEG or PNG piping to ffmpeg.
 *
 * Usage:
 *   node scripts/render_three.mjs \
 *     --html out/my-proj/stage.html \
 *     --out out/my-proj/assets/stage.mp4 \
 *     --width 720 --height 1280 --fps 30 --duration 6.0 [--capture-fps 12] [--workers 4] [--alpha]
 *     [--backend auto|gpu|swiftshader|lavapipe] [--ready-timeout 60000]
 *     [--node-modules /path/to/node_modules] [--allow-network]
 */
import http from 'http';
import fs from 'fs';
import os from 'os';
import path from 'path';
import { spawn, spawnSync } from 'child_process';
import { createRequire } from 'module';

// Resolve puppeteer-core from cwd, NODE_PATH, --node-modules, or script dir
function loadPuppeteer(extraNodeModules = []) {
  const candidates = [
    ...extraNodeModules.map(p => path.join(p, '_')),
    path.join(process.cwd(), 'package.json'),
    ...(process.env.NODE_PATH ? process.env.NODE_PATH.split(path.delimiter).filter(Boolean).map(p => path.join(p, '_')) : []),
    import.meta.url,
  ];
  for (const c of candidates) {
    try {
      const req = createRequire(c);
      return req('puppeteer-core');
    } catch {}
  }
  throw new Error('puppeteer-core not found. Run `npm install puppeteer-core three` or set NODE_PATH.');
}

function parseArgs(argv) {
  const args = {
    width: 720,
    height: 1280,
    fps: 30,
    captureFps: 0,
    duration: 5.0,
    crf: 18,
    preset: 'fast',
    workers: 1,
    png: false,
    alpha: false,
    backend: 'auto', // auto | gpu | swiftshader | lavapipe
    chrome: '',
    readyTimeout: 60000,
    allowNetwork: false,
    nodeModules: [],
  };
  for (let i = 2; i < argv.length; i++) {
    const k = argv[i];
    const v = argv[i + 1];
    if (k === '--html') { args.html = v; i++; }
    else if (k === '--out') { args.out = v; i++; }
    else if (k === '--audio') { args.audio = v; i++; }
    else if (k === '--width') { args.width = Number(v); i++; }
    else if (k === '--height') { args.height = Number(v); i++; }
    else if (k === '--fps') { args.fps = Number(v); i++; }
    else if (k === '--capture-fps') { args.captureFps = Number(v); i++; }
    else if (k === '--duration') { args.duration = Number(v); i++; }
    else if (k === '--crf') { args.crf = Number(v); i++; }
    else if (k === '--preset') { args.preset = v; i++; }
    else if (k === '--workers') { args.workers = Math.max(1, Number(v)); i++; }
    else if (k === '--png') { args.png = true; }
    else if (k === '--alpha') { args.alpha = true; args.png = true; }
    else if (k === '--gpu') { args.backend = 'gpu'; }
    else if (k === '--cpu') { args.backend = 'swiftshader'; }
    else if (k === '--backend') { args.backend = String(v || 'auto').toLowerCase(); i++; }
    else if (k === '--chrome') { args.chrome = v; i++; }
    else if (k === '--ready-timeout') { args.readyTimeout = Math.max(1000, Number(v) || 60000); i++; }
    else if (k === '--allow-network') { args.allowNetwork = true; }
    else if (k === '--node-modules') { if (v) args.nodeModules.push(path.resolve(v)); i++; }
  }
  if (!args.html || !args.out) {
    console.error('Usage: node scripts/render_three.mjs --html <file.html> --out <out.mp4|out.webm> [--width 720 --height 1280 --fps 30 --capture-fps 12 --duration 5.0 --workers 4 --alpha --backend auto|gpu|swiftshader|lavapipe --ready-timeout 60000]');
    process.exit(1);
  }
  if (!Number.isFinite(args.fps) || args.fps <= 0) {
    console.error(`Invalid --fps "${args.fps}". Must be a positive number.`);
    process.exit(1);
  }
  if (args.captureFps === 0) {
    args.captureFps = args.fps;
  } else if (!Number.isFinite(args.captureFps) || args.captureFps <= 0 || args.captureFps > args.fps) {
    console.error(`Invalid --capture-fps "${args.captureFps}". Must be > 0 and <= --fps (${args.fps}).`);
    process.exit(1);
  }
  if (!['auto', 'gpu', 'swiftshader', 'lavapipe', 'llvmpipe'].includes(args.backend)) {
    console.error(`Invalid --backend "${args.backend}". Expected: auto, gpu, swiftshader, llvmpipe (alias: lavapipe).`);
    process.exit(1);
  }
  if (args.backend === 'lavapipe') {
    args.backend = 'llvmpipe';
  }
  if (args.out.toLowerCase().endsWith('.webm')) {
    args.alpha = true;
    args.png = true;
  }
  return args;
}

function findChrome(override) {
  if (override && fs.existsSync(override)) return override;
  for (const p of ['/usr/bin/chromium-browser', '/usr/bin/chromium', '/usr/bin/google-chrome', '/snap/bin/chromium']) {
    if (fs.existsSync(p)) return p;
  }
  throw new Error('Chromium/Chrome binary not found. Pass --chrome <path>.');
}

function runFfmpeg(ffArgs) {
  return new Promise((resolve, reject) => {
    const p = spawn('ffmpeg', ffArgs, { stdio: ['ignore', 'ignore', 'pipe'] });
    let err = '';
    p.stderr.on('data', d => { err += d.toString(); });
    p.on('close', code => code === 0 ? resolve() : reject(new Error(`ffmpeg exit ${code}: ${err.slice(-500)}`)));
  });
}

function findNvidiaEglLib() {
  for (const p of [
    '/usr/lib64-nvidia/libEGL_nvidia.so.0',
    '/usr/lib/x86_64-linux-gnu/libEGL_nvidia.so.0',
    '/usr/lib/aarch64-linux-gnu/libEGL_nvidia.so.0',
    '/usr/lib/libEGL_nvidia.so.0',
  ]) {
    if (fs.existsSync(p)) return p;
  }
  return null;
}

function hasHardwareGpu() {
  if (process.platform === 'darwin') return true;
  try {
    if (fs.existsSync('/dev/nvidia0') || fs.existsSync('/proc/driver/nvidia/version')) return true;
  } catch {}
  try {
    return fs.readdirSync('/dev/dri').some(f => f.startsWith('renderD'));
  } catch {
    return false;
  }
}

function hasMesaLlvmpipe() {
  if (process.platform !== 'linux') return false;
  const bases = ['/usr/lib/x86_64-linux-gnu', '/usr/lib/aarch64-linux-gnu', '/usr/lib'];
  return bases.some(
    b => fs.existsSync(path.join(b, 'dri', 'swrast_dri.so')) && fs.existsSync(path.join(b, 'libEGL_mesa.so.0'))
  );
}

function resolveBackend(backendArg) {
  if (backendArg === 'auto') {
    if (hasHardwareGpu()) return 'gpu';
    if (hasMesaLlvmpipe()) return 'llvmpipe';
    return 'swiftshader';
  }
  return backendArg;
}

function glArgs(backend) {
  if (backend === 'gpu') {
    if (process.platform === 'darwin') {
      return ['--enable-webgl', '--ignore-gpu-blocklist'];
    }
    // Modern Chrome (v120+) requires ANGLE GL-EGL (raw --use-gl=egl returns null WebGL on NVIDIA Linux).
    return ['--use-gl=angle', '--use-angle=gl-egl', '--enable-webgl', '--ignore-gpu-blocklist'];
  }
  if (backend === 'llvmpipe') {
    return ['--use-gl=angle', '--use-angle=gl-egl', '--enable-webgl', '--ignore-gpu-blocklist'];
  }
  return ['--use-gl=angle', '--use-angle=swiftshader', '--enable-unsafe-swiftshader', '--enable-webgl', '--ignore-gpu-blocklist'];
}

let cachedNvidiaIcdPath = null;
let nvidiaIcdCleanupRegistered = false;
function cleanupNvidiaIcd() {
  if (cachedNvidiaIcdPath && cachedNvidiaIcdPath.startsWith(os.tmpdir())) {
    try { fs.rmSync(cachedNvidiaIcdPath, { force: true }); } catch {}
    cachedNvidiaIcdPath = null;
  }
}
function ensureNvidiaEglIcd(libPath) {
  if (cachedNvidiaIcdPath && fs.existsSync(cachedNvidiaIcdPath)) return cachedNvidiaIcdPath;
  const sysIcd = '/usr/share/glvnd/egl_vendor.d/10_nvidia.json';
  if (fs.existsSync(sysIcd)) {
    cachedNvidiaIcdPath = sysIcd;
    return sysIcd;
  }
  const tmpIcd = path.join(os.tmpdir(), `rustren_nvidia_egl_${process.pid}.json`);
  fs.writeFileSync(tmpIcd, JSON.stringify({ file_format_version: '1.0.0', ICD: { library_path: libPath } }));
  cachedNvidiaIcdPath = tmpIcd;
  if (!nvidiaIcdCleanupRegistered) {
    nvidiaIcdCleanupRegistered = true;
    process.once('exit', cleanupNvidiaIcd);
  }
  return tmpIcd;
}

function backendEnv(backend, workers) {
  if (backend === 'llvmpipe') {
    const autoThreads = Math.max(1, Math.floor((os.cpus()?.length || 4) / Math.max(1, workers)));
    return {
      ...process.env,
      LIBGL_ALWAYS_SOFTWARE: '1',
      GALLIUM_DRIVER: 'llvmpipe',
      LP_NUM_THREADS: process.env.LP_NUM_THREADS || String(autoThreads),
    };
  }
  if (backend === 'gpu' && process.platform === 'linux') {
    const env = { ...process.env };
    const nvLib = findNvidiaEglLib();
    if (nvLib) {
      const nvDir = path.dirname(nvLib);
      const curLd = env.LD_LIBRARY_PATH || '';
      if (!curLd.split(':').includes(nvDir)) {
        env.LD_LIBRARY_PATH = curLd ? `${nvDir}:${curLd}` : nvDir;
      }
      if (!env.__EGL_VENDOR_LIBRARY_FILENAMES) {
        const icd = ensureNvidiaEglIcd(nvLib);
        const mesaIcd = '/usr/share/glvnd/egl_vendor.d/50_mesa.json';
        env.__EGL_VENDOR_LIBRARY_FILENAMES = fs.existsSync(mesaIcd) ? `${icd}:${mesaIcd}` : icd;
      }
    }
    return env;
  }
  return process.env;
}

function detectThreeVideoEncoder(backend, args) {
  if (args.alpha || args.crf === 0) return 'libx264';
  const mode = (process.env.RUSTREN_HW_ENCODER || 'auto').trim().toLowerCase();
  if (mode === '0' || mode === 'off' || mode === 'cpu' || mode === 'libx264') return 'libx264';
  if (backend !== 'gpu' && mode === 'auto') return 'libx264';
  const candidates = mode === 'auto'
    ? (process.platform === 'darwin' ? ['h264_videotoolbox'] : ['h264_nvenc'])
    : [mode];
  const probeEnv = backendEnv(backend, 1);
  for (const enc of candidates) {
    const res = spawnSync('ffmpeg', [
      '-hide_banner', '-loglevel', 'error',
      '-f', 'lavfi', '-i', 'color=black:s=64x64:d=0.04',
      '-frames:v', '1', '-c:v', enc, '-pix_fmt', 'yuv420p', '-f', 'null', '-',
    ], { timeout: 5000, env: probeEnv });
    if (res.status === 0) return enc;
  }
  return 'libx264';
}

export const MIME_TYPES = {
  '.html': 'text/html; charset=utf-8',
  '.js': 'application/javascript; charset=utf-8',
  '.mjs': 'application/javascript; charset=utf-8',
  '.cjs': 'application/javascript; charset=utf-8',
  '.css': 'text/css; charset=utf-8',
  '.json': 'application/json; charset=utf-8',
  '.map': 'application/json; charset=utf-8',
  '.glb': 'model/gltf-binary',
  '.vrm': 'model/gltf-binary',
  '.gltf': 'model/gltf+json',
  '.bin': 'application/octet-stream',
  '.wasm': 'application/wasm',
  '.png': 'image/png',
  '.jpg': 'image/jpeg',
  '.jpeg': 'image/jpeg',
  '.webp': 'image/webp',
  '.svg': 'image/svg+xml',
  '.ktx2': 'image/ktx2',
  '.hdr': 'application/octet-stream',
  '.woff2': 'font/woff2',
  '.woff': 'font/woff',
  '.ttf': 'font/ttf',
  '.otf': 'font/otf',
  '.glsl': 'text/plain; charset=utf-8',
  '.wgsl': 'text/plain; charset=utf-8',
  '.vert': 'text/plain; charset=utf-8',
  '.frag': 'text/plain; charset=utf-8',
};

function isInsideRoot(targetPath, rootPath) {
  return targetPath === rootPath || targetPath.startsWith(rootPath + path.sep);
}

function resolveMountedSubpath(sub, roots) {
  if (!sub) return { status: 404 };
  const seen = new Set();
  for (const root of roots) {
    if (!root || !fs.existsSync(root)) continue;
    let rootReal;
    try {
      rootReal = fs.realpathSync(root);
    } catch {
      continue;
    }
    if (seen.has(rootReal)) continue;
    seen.add(rootReal);
    const candidate = path.resolve(rootReal, sub);
    if (!isInsideRoot(candidate, rootReal)) return { status: 403 };
    if (!fs.existsSync(candidate)) continue;
    let stat;
    try {
      stat = fs.statSync(candidate);
    } catch {
      continue;
    }
    if (!stat.isFile()) continue;
    const realFile = fs.realpathSync(candidate);
    if (!isInsideRoot(realFile, rootReal)) return { status: 403 };
    const ext = path.extname(realFile).toLowerCase();
    return { status: 200, filePath: realFile, mime: MIME_TYPES[ext] || 'application/octet-stream' };
  }
  return { status: 404 };
}

/**
 * Safely resolves an HTTP request URL against `serveDir`, shared `node_modules`,
 * or shared `three-kit` mounts, blocking path traversal (`..`, encoded traversal,
 * null bytes, and escaping symlinks). Returns `{ status, filePath?, mime? }`.
 */
export function resolveStageRequest(rawUrl, serveDir, htmlFile, sharedNodeModules = [], sharedThreeKits = [], sharedLocalAssets = []) {
  const cleanUrl = (rawUrl || '/').split('?')[0].split('#')[0];
  let decoded;
  try {
    decoded = decodeURIComponent(cleanUrl);
  } catch {
    return { status: 400 };
  }
  if (decoded.includes('\0') || decoded.includes('\\')) {
    return { status: 400 };
  }
  const segments = decoded.split('/').filter(Boolean);
  if (segments.some(seg => seg === '..')) {
    return { status: 403 };
  }

  const rel = segments.length === 0 ? htmlFile : segments.join('/');
  if (rel === 'favicon.ico') {
    return { status: 204 };
  }
  const serveReal = fs.realpathSync(serveDir);

  // Shared /node_modules/ mount: check stage-local node_modules first, then shared roots.
  if (rel.startsWith('node_modules/')) {
    const sub = rel.slice('node_modules/'.length);
    return resolveMountedSubpath(sub, [path.join(serveDir, 'node_modules'), ...sharedNodeModules]);
  }

  // Shared /three-kit/ mount: check stage-local three-kit first, then shared repo roots.
  if (rel.startsWith('three-kit/')) {
    const sub = rel.slice('three-kit/'.length);
    return resolveMountedSubpath(sub, [path.join(serveDir, 'three-kit'), ...sharedThreeKits]);
  }

  // Shared /starter-mocap/ mount (tracked public CC0 starter pack in assets/starter-mocap/)
  if (rel.startsWith('starter-mocap/')) {
    const sub = rel.slice('starter-mocap/'.length);
    return resolveMountedSubpath(sub, [
      path.join(serveDir, 'starter-mocap'),
      ...sharedThreeKits.map(d => path.join(path.dirname(d), 'assets', 'starter-mocap')),
    ]);
  }

  // Shared /local-assets/, /mocap/, /characters/ mounts (gitignored local libraries, zero per-project duplication)
  if (rel.startsWith('local-assets/')) {
    const sub = rel.slice('local-assets/'.length);
    return resolveMountedSubpath(sub, [path.join(serveDir, 'local-assets'), ...sharedLocalAssets]);
  }
  if (rel.startsWith('mocap/')) {
    const sub = rel.slice('mocap/'.length);
    return resolveMountedSubpath(sub, [path.join(serveDir, 'mocap'), ...sharedLocalAssets.map(d => path.join(d, 'mocap'))]);
  }
  if (rel.startsWith('characters/')) {
    const sub = rel.slice('characters/'.length);
    return resolveMountedSubpath(sub, [path.join(serveDir, 'characters'), ...sharedLocalAssets.map(d => path.join(d, 'characters'))]);
  }

  // Regular stage asset inside serveDir
  const candidate = path.resolve(serveReal, rel);
  if (!isInsideRoot(candidate, serveReal)) {
    return { status: 403 };
  }
  if (!fs.existsSync(candidate)) {
    return { status: 404 };
  }
  let stat;
  try {
    stat = fs.statSync(candidate);
  } catch {
    return { status: 404 };
  }
  if (!stat.isFile()) {
    return { status: 404 };
  }
  const realFile = fs.realpathSync(candidate);
  if (!isInsideRoot(realFile, serveReal)) {
    return { status: 403 };
  }
  const ext = path.extname(realFile).toLowerCase();
  return { status: 200, filePath: realFile, mime: MIME_TYPES[ext] || 'application/octet-stream' };
}

export function createStageServer(serveDir, htmlFile, sharedNodeModules = [], sharedThreeKits = [], sharedLocalAssets = []) {
  return http.createServer((req, res) => {
    if (req.method !== 'GET' && req.method !== 'HEAD') {
      res.writeHead(405);
      res.end();
      return;
    }
    const resolved = resolveStageRequest(req.url, serveDir, htmlFile, sharedNodeModules, sharedThreeKits, sharedLocalAssets);
    if (resolved.status !== 200) {
      res.writeHead(resolved.status);
      res.end();
      return;
    }
    res.writeHead(200, {
      'Content-Type': resolved.mime,
      'Cache-Control': 'no-store',
    });
    if (req.method === 'HEAD') {
      res.end();
      return;
    }
    fs.createReadStream(resolved.filePath).pipe(res);
  });
}

function collectSharedThreeKits(serveDir) {
  const scriptRoot = path.resolve(path.dirname(new URL(import.meta.url).pathname), '..');
  const dirs = [
    path.join(process.cwd(), 'three-kit'),
    path.join(scriptRoot, 'three-kit'),
  ];
  const out = [];
  const seen = new Set();
  for (const d of dirs) {
    if (!fs.existsSync(d)) continue;
    try {
      const real = fs.realpathSync(d);
      if (real !== path.join(serveDir, 'three-kit') && !seen.has(real)) {
        seen.add(real);
        out.push(real);
      }
    } catch {}
  }
  return out;
}

function collectSharedLocalAssets(serveDir) {
  const scriptRoot = path.resolve(path.dirname(new URL(import.meta.url).pathname), '..');
  const dirs = [
    process.env.RUSTREN_LOCAL_ASSETS_DIR || '',
    path.join(process.cwd(), 'local-assets'),
    path.join(scriptRoot, 'local-assets'),
  ].filter(Boolean);
  const out = [];
  const seen = new Set();
  for (const d of dirs) {
    if (!fs.existsSync(d)) continue;
    try {
      const real = fs.realpathSync(d);
      if (real !== path.join(serveDir, 'local-assets') && !seen.has(real)) {
        seen.add(real);
        out.push(real);
      }
    } catch {}
  }
  return out;
}

function collectSharedNodeModules(serveDir, cliNodeModules) {
  const dirs = [...cliNodeModules];
  if (process.env.NODE_PATH) {
    for (const p of process.env.NODE_PATH.split(path.delimiter).filter(Boolean)) {
      dirs.push(path.resolve(p));
    }
  }
  const scriptRoot = path.resolve(path.dirname(new URL(import.meta.url).pathname), '..');
  for (const cand of [
    path.join(process.cwd(), 'node_modules'),
    path.join(process.cwd(), 'out', 'three-test', 'node_modules'),
    path.join(scriptRoot, 'node_modules'),
    path.join(scriptRoot, 'out', 'three-test', 'node_modules'),
  ]) {
    dirs.push(cand);
  }
  const out = [];
  const seen = new Set();
  for (const d of dirs) {
    if (!fs.existsSync(d)) continue;
    try {
      const real = fs.realpathSync(d);
      if (real !== path.join(serveDir, 'node_modules') && !seen.has(real)) {
        seen.add(real);
        out.push(real);
      }
    } catch {}
  }
  return out;
}

async function renderChunk({ puppeteer, workerId, totalWorkers, startF, endF, url, segPath, chromePath, backend, videoEncoder, args }) {
  const codec = (args.png || args.alpha) ? 'png' : 'mjpeg';
  const captureFps = args.captureFps || args.fps;
  const ffArgs = [
    '-y', '-v', 'error',
    '-f', 'image2pipe', '-vcodec', codec, '-r', String(captureFps), '-i', '-',
  ];
  if (captureFps !== args.fps) {
    ffArgs.push('-r', String(args.fps));
  }
  if (args.alpha) {
    ffArgs.push('-c:v', 'libvpx-vp9', '-pix_fmt', 'yuva420p', '-crf', String(Math.max(args.crf, 22)), '-b:v', '0', '-deadline', 'realtime', '-cpu-used', '6', segPath);
  } else if (videoEncoder === 'h264_nvenc') {
    ffArgs.push('-c:v', 'h264_nvenc', '-preset', 'p4', '-rc', 'vbr', '-cq', String(args.crf), '-b:v', '0', '-pix_fmt', 'yuv420p', segPath);
  } else if (videoEncoder === 'h264_videotoolbox') {
    ffArgs.push('-c:v', 'h264_videotoolbox', '-q:v', '68', '-pix_fmt', 'yuv420p', segPath);
  } else {
    ffArgs.push('-c:v', 'libx264', '-preset', args.preset, '-crf', String(args.crf), '-pix_fmt', 'yuv420p', segPath);
  }
  const launchEnv = backendEnv(backend, totalWorkers);
  const ff = spawn('ffmpeg', ffArgs, { stdio: ['pipe', 'ignore', 'pipe'], env: launchEnv });
  let ffErr = '';
  ff.stderr.on('data', d => { ffErr += d.toString(); });

  const launchArgs = [
    '--no-sandbox', '--disable-setuid-sandbox', '--disable-dev-shm-usage',
    '--disable-background-timer-throttling', '--disable-renderer-backgrounding',
    ...glArgs(backend),
  ];
  if (!args.allowNetwork) {
    launchArgs.push('--host-resolver-rules=MAP * ~NOTFOUND , EXCLUDE 127.0.0.1 , EXCLUDE localhost');
  }

  const browser = await puppeteer.launch({
    executablePath: chromePath,
    headless: true,
    args: launchArgs,
    env: launchEnv,
  });

  try {
    const page = await browser.newPage();
    page.on('pageerror', err => console.error(`[W${workerId} PAGE ERROR]`, err.message));
    page.on('requestfailed', req => console.error(`[W${workerId} REQ FAILED]`, req.url(), req.failure()?.errorText || ''));
    page.on('response', res => {
      if (res.status() >= 400) {
        console.error(`[W${workerId} HTTP ${res.status()}]`, res.url());
      }
    });
    await page.setViewport({ width: args.width, height: args.height, deviceScaleFactor: 1 });
    await page.goto(url, { waitUntil: 'load', timeout: args.readyTimeout });
    await page.waitForFunction(() => window.__SCENE_READY__ === true || window.__READY === true, { timeout: args.readyTimeout });

    // Direct CDP capture skips Puppeteer per-frame layout/background reset round-trips.
    const cdp = await page.createCDPSession();
    if (args.alpha) {
      await cdp.send('Emulation.setDefaultBackgroundColorOverride', { color: { r: 0, g: 0, b: 0, a: 0 } });
    }
    const cdpShotParams = (args.png || args.alpha)
      ? { format: 'png', optimizeForSpeed: true }
      : { format: 'jpeg', quality: 92, optimizeForSpeed: true };

    const t0 = Date.now();
    const count = endF - startF;

    const captureFps = args.captureFps || args.fps;
    for (let i = startF; i < endF; i++) {
      const t = i / captureFps;
      await page.evaluate(sec => window.renderFrame(sec), t);
      const { data } = await cdp.send('Page.captureScreenshot', cdpShotParams);
      const buf = Buffer.from(data, 'base64');
      if (!ff.stdin.write(buf)) await new Promise(r => ff.stdin.once('drain', r));
      const done = i - startF + 1;
      if (done % 100 === 0 || done === count) {
        console.log(`[W${workerId}] ${done}/${count} frames (${((Date.now() - t0) / 1000).toFixed(1)}s)`);
      }
    }
  } catch (err) {
    try { ff.kill('SIGKILL'); } catch {}
    throw err;
  } finally {
    await browser.close();
  }

  ff.stdin.end();
  await new Promise((resolve, reject) => ff.on('close', code => code === 0 ? resolve() : reject(new Error(`ffmpeg W${workerId} exit ${code}: ${ffErr.slice(-500)}`))));
  return segPath;
}

async function main() {
  const args = parseArgs(process.argv);
  const htmlPath = path.resolve(args.html);
  const serveDir = path.dirname(htmlPath);
  const htmlFile = path.basename(htmlPath);
  const outPath = path.resolve(args.out);
  const outDir = path.dirname(outPath);
  fs.mkdirSync(outDir, { recursive: true });

  const sharedNodeModules = collectSharedNodeModules(serveDir, args.nodeModules);
  const sharedThreeKits = collectSharedThreeKits(serveDir);
  const sharedLocalAssets = collectSharedLocalAssets(serveDir);
  const puppeteer = loadPuppeteer([path.join(serveDir, 'node_modules'), ...sharedNodeModules]);

  const captureFps = args.captureFps || args.fps;
  const totalFrames = Math.max(1, Math.round(captureFps * args.duration));
  const workers = Math.min(args.workers, totalFrames);
  const chromePath = findChrome(args.chrome);
  const backend = resolveBackend(args.backend);
  const videoEncoder = detectThreeVideoEncoder(backend, args);
  const fpsTag = captureFps !== args.fps ? `${captureFps}->${args.fps}fps` : `${args.fps}fps`;
  console.log(`Renderer: ${backend} (enc=${videoEncoder}, ${workers} worker(s), ${fpsTag}, timeout=${args.readyTimeout}ms, net=${args.allowNetwork ? 'open' : 'loopback-only'})`);

  const server = createStageServer(serveDir, htmlFile, sharedNodeModules, sharedThreeKits, sharedLocalAssets);
  await new Promise(r => server.listen(0, '127.0.0.1', r));
  const port = server.address().port;
  const url = `http://127.0.0.1:${port}/${htmlFile}`;

  const tAll = Date.now();
  // Align worker chunk size to whole output-frame multiples when captureFps < fps (e.g. 12->30fps: step=2)
  let chunkAlign = 1;
  if (captureFps !== args.fps && Number.isInteger(captureFps) && Number.isInteger(args.fps)) {
    let a = args.fps, b = captureFps;
    while (b !== 0) { const r = a % b; a = b; b = r; }
    chunkAlign = Math.max(1, Math.round(captureFps / a));
  }
  const rawChunk = Math.ceil(totalFrames / workers);
  const chunkSize = Math.ceil(rawChunk / chunkAlign) * chunkAlign;
  const jobs = [];
  const segExt = args.alpha ? '.webm' : '.mp4';
  const segPaths = [];
  try {
    for (let w = 0; w < workers; w++) {
      const startF = w * chunkSize;
      const endF = Math.min(totalFrames, startF + chunkSize);
      if (startF >= endF) break;
      const segPath = path.join(outDir, `_three_seg_${w}_${process.pid}${segExt}`);
      segPaths.push(segPath);
      jobs.push(renderChunk({ puppeteer, workerId: w, totalWorkers: workers, startF, endF, url, segPath, chromePath, backend, videoEncoder, args }));
    }
    await Promise.all(jobs);
  } finally {
    server.close();
  }

  // Concat segments (+ optional audio mux)
  const listPath = path.join(outDir, `_three_concat_${process.pid}.txt`);
  fs.writeFileSync(listPath, segPaths.map(p => `file '${p.replace(/'/g, "'\\''")}'`).join('\n') + '\n');

  const finalFf = ['-y', '-v', 'error', '-f', 'concat', '-safe', '0', '-i', listPath];
  if (args.audio) finalFf.push('-i', path.resolve(args.audio));
  finalFf.push('-c:v', 'copy');
  if (args.audio) {
    finalFf.push('-c:a', args.alpha ? 'libopus' : 'aac', '-b:a', '192k', '-shortest');
  }
  if (!args.alpha) finalFf.push('-movflags', '+faststart');
  finalFf.push(outPath);

  try {
    await runFfmpeg(finalFf);
  } finally {
    for (const p of [...segPaths, listPath]) { try { fs.unlinkSync(p); } catch {} }
    cleanupNvidiaIcd();
  }

  console.log(`Done: ${outPath} (${args.width}x${args.height} @ ${fpsTag}, ${args.duration}s, ${workers} workers) in ${((Date.now() - tAll) / 1000).toFixed(1)}s`);
}

// Run CLI only when executed directly (allows unit-testing resolveStageRequest / createStageServer)
if (process.argv[1] && path.resolve(process.argv[1]) === path.resolve(new URL(import.meta.url).pathname)) {
  main().catch(err => {
    console.error(err?.stack || String(err));
    process.exit(1);
  });
}
