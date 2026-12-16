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
 *     [--capture-mode auto|canvas|cdp] [--backend auto|gpu|swiftshader|lavapipe]
 *     [--ready-timeout 60000] [--node-modules /path/to/node_modules] [--allow-network]
 */
import crypto from 'crypto';
import http from 'http';
import fs from 'fs';
import os from 'os';
import path from 'path';
import { fileURLToPath } from 'url';
import { spawn, spawnSync } from 'child_process';
import { createRequire } from 'module';

const SCRIPT_PATH = fileURLToPath(import.meta.url);
const SCRIPT_ROOT = path.resolve(path.dirname(SCRIPT_PATH), '..');

// Symlink-safe direct-invocation guard: compare real paths so invoking a
// script through a symlink still runs main() instead of silently exiting 0.
function isDirectInvocation(metaUrl = import.meta.url) {
  if (!process.argv[1]) return false;
  const self = metaUrl === import.meta.url ? SCRIPT_PATH : fileURLToPath(metaUrl);
  try {
    return fs.realpathSync(self) === fs.realpathSync(process.argv[1]);
  } catch {
    return path.resolve(self) === path.resolve(process.argv[1]);
  }
}

async function captureCanvasFrames(page, { times, postUrl, mime, quality }) {
  await page.evaluate(async ({ times, mime, quality, postUrl }) => {
    const c = document.querySelector('canvas');
    if (!c) throw new Error('capture-mode=canvas requires a <canvas> element');
    let prevPost = Promise.resolve();
    for (let i = 0; i < times.length; i++) {
      window.renderFrame(times[i]);
      const blob = await new Promise((resolve, reject) => {
        c.toBlob(b => (b ? resolve(b) : reject(new Error('canvas.toBlob returned null'))), mime, quality);
      });
      await prevPost;
      prevPost = fetch(postUrl, { method: 'POST', body: blob }).then(res => {
        if (!res.ok) throw new Error(`frame sink HTTP ${res.status}`);
      });
    }
    await prevPost;
  }, { times, mime, quality, postUrl });
}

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
    captureFps: null,
    captureMode: 'auto', // auto | canvas | cdp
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
    else if (k === '--capture-mode') { args.captureMode = String(v || 'auto').toLowerCase(); i++; }
    else if (k === '--duration') { args.duration = Number(v); i++; }
    else if (k === '--crf') { args.crf = Number(v); i++; }
    else if (k === '--preset') { args.preset = v; i++; }
    else if (k === '--workers') { args.workers = Number(v); i++; }
    else if (k === '--png') { args.png = true; }
    else if (k === '--alpha') { args.alpha = true; args.png = true; }
    else if (k === '--gpu') { args.backend = 'gpu'; }
    else if (k === '--cpu') { args.backend = 'swiftshader'; }
    else if (k === '--backend') { args.backend = String(v || 'auto').toLowerCase(); i++; }
    else if (k === '--chrome') { args.chrome = v; i++; }
    else if (k === '--ready-timeout') { args.readyTimeout = Number(v); i++; }
    else if (k === '--allow-network') { args.allowNetwork = true; }
    else if (k === '--node-modules') { if (v) args.nodeModules.push(path.resolve(v)); i++; }
  }
  if (!args.html || !args.out) {
    console.error('Usage: node scripts/render_three.mjs --html <file.html> --out <out.mp4|out.webm> [--width 720 --height 1280 --fps 30 --capture-fps 12 --capture-mode auto|canvas|cdp --duration 5.0 --workers 4 --alpha --backend auto|gpu|swiftshader|lavapipe --ready-timeout 60000]');
    process.exit(1);
  }
  for (const [flag, val] of [
    ['--width', args.width], ['--height', args.height], ['--fps', args.fps],
    ['--duration', args.duration], ['--workers', args.workers], ['--ready-timeout', args.readyTimeout],
  ]) {
    if (!Number.isFinite(val) || val <= 0) {
      console.error(`Invalid ${flag} "${val}". Must be a finite positive number.`);
      process.exit(1);
    }
  }
  args.width = Math.round(args.width);
  args.height = Math.round(args.height);
  args.workers = Math.max(1, Math.floor(args.workers));
  args.readyTimeout = Math.max(1000, Math.round(args.readyTimeout));
  if (!Number.isFinite(args.crf) || args.crf < 0 || args.crf > 51) {
    console.error(`Invalid --crf "${args.crf}". Must be between 0 and 51.`);
    process.exit(1);
  }
  if (args.captureFps === null) {
    args.captureFps = args.fps;
  } else if (!Number.isFinite(args.captureFps) || args.captureFps <= 0 || args.captureFps > args.fps) {
    console.error(`Invalid --capture-fps "${args.captureFps}". Must be > 0 and <= --fps (${args.fps}).`);
    process.exit(1);
  }
  if (!['auto', 'canvas', 'cdp'].includes(args.captureMode)) {
    console.error(`Invalid --capture-mode "${args.captureMode}". Expected: auto, canvas, cdp.`);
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

function findPlaywrightChrome() {
  const roots = [
    process.env.PLAYWRIGHT_BROWSERS_PATH,
    path.join(os.homedir(), '.cache', 'ms-playwright'),
    '/ms-playwright',
  ].filter(Boolean);
  const directRel = [
    path.join('chrome-linux', 'chrome'),
    path.join('chrome-linux64', 'chrome'),
    path.join('chrome-headless-shell-linux64', 'chrome-headless-shell'),
    path.join('chrome-headless-shell-linux64', 'headless_shell'),
    path.join('chrome-mac', 'Chromium.app', 'Contents', 'MacOS', 'Chromium'),
    path.join('chrome-win', 'chrome.exe'),
  ];
  for (const root of roots) {
    if (!fs.existsSync(root)) continue;
    for (const rel of directRel) {
      const p = path.join(root, rel);
      if (fs.existsSync(p)) return p;
    }
    try {
      const entries = fs.readdirSync(root).filter((e) => e.startsWith('chromium')).sort().reverse();
      for (const entry of entries) {
        for (const rel of directRel) {
          const p = path.join(root, entry, rel);
          if (fs.existsSync(p)) return p;
        }
      }
    } catch {}
  }
  return null;
}

function findChrome(override) {
  for (const envCandidate of [override, process.env.CHROME_PATH, process.env.PUPPETEER_EXECUTABLE_PATH]) {
    if (envCandidate && fs.existsSync(envCandidate)) return envCandidate;
  }
  const sysPaths = process.platform === 'darwin'
    ? ['/Applications/Google Chrome.app/Contents/MacOS/Google Chrome', '/Applications/Chromium.app/Contents/MacOS/Chromium']
    : process.platform === 'win32'
      ? [
          path.join(process.env.PROGRAMFILES || 'C:\\Program Files', 'Google', 'Chrome', 'Application', 'chrome.exe'),
          path.join(process.env['PROGRAMFILES(X86)'] || 'C:\\Program Files (x86)', 'Google', 'Chrome', 'Application', 'chrome.exe'),
          path.join(process.env.LOCALAPPDATA || '', 'Google', 'Chrome', 'Application', 'chrome.exe'),
        ]
      : ['/usr/bin/chromium-browser', '/usr/bin/chromium', '/usr/bin/google-chrome', '/snap/bin/chromium'];
  for (const p of sysPaths) {
    if (p && fs.existsSync(p)) return p;
  }
  const pw = findPlaywrightChrome();
  if (pw) return pw;
  throw new Error('Chromium/Chrome binary not found. Pass --chrome <path> or set CHROME_PATH.');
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
    let realFile;
    try {
      realFile = fs.realpathSync(candidate);
    } catch {
      continue;
    }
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
  const rawSegments = decoded.split('/').filter(Boolean);
  if (rawSegments.some(seg => seg === '..')) {
    return { status: 403 };
  }
  const segments = rawSegments.filter(seg => seg !== '.');

  const rel = segments.length === 0 ? htmlFile : segments.join('/');
  if (rel === 'favicon.ico') {
    return { status: 204 };
  }
  let serveReal;
  try {
    serveReal = fs.realpathSync(serveDir);
  } catch {
    return { status: 404 };
  }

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
      path.join(serveDir, 'assets', 'starter-mocap'),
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
  let realFile;
  try {
    realFile = fs.realpathSync(candidate);
  } catch {
    return { status: 404 };
  }
  if (!isInsideRoot(realFile, serveReal)) {
    return { status: 403 };
  }
  const ext = path.extname(realFile).toLowerCase();
  return { status: 200, filePath: realFile, mime: MIME_TYPES[ext] || 'application/octet-stream' };
}

export function createStageServer(serveDir, htmlFile, sharedNodeModules = [], sharedThreeKits = [], sharedLocalAssets = [], { frameSinks = null, frameToken = '' } = {}) {
  return http.createServer((req, res) => {
    // Internal loopback binary frame sink for 2.3x faster pipelined canvas.toBlob() capture
    if (req.method === 'POST' && frameSinks && req.url && req.url.startsWith('/__frame/')) {
      const parts = req.url.split('?')[0].split('/').filter(Boolean);
      if (parts.length !== 3 || parts[2] !== frameToken) {
        res.writeHead(403);
        res.end();
        return;
      }
      const sink = frameSinks.get(Number(parts[1]));
      if (!sink) {
        res.writeHead(404);
        res.end();
        return;
      }
      const chunks = [];
      req.on('error', () => {
        if (!res.headersSent) res.writeHead(400);
        res.end();
      });
      req.on('data', c => chunks.push(c));
      req.on('end', () => {
        Promise.resolve(sink(Buffer.concat(chunks)))
          .then(() => { res.writeHead(204); res.end(); })
          .catch(() => { res.writeHead(500); res.end(); });
      });
      return;
    }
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
    const stream = fs.createReadStream(resolved.filePath);
    stream.on('error', () => {
      if (!res.headersSent) res.writeHead(500);
      res.end();
    });
    stream.pipe(res);
  });
}

function collectUniqueDirs(candidates, excludeDir) {
  const out = [];
  const seen = new Set();
  for (const d of candidates) {
    if (!d || !fs.existsSync(d)) continue;
    try {
      const real = fs.realpathSync(d);
      if (real !== excludeDir && !seen.has(real)) {
        seen.add(real);
        out.push(real);
      }
    } catch {}
  }
  return out;
}

function getRustrenShareDir() {
  if (process.env.RUSTREN_SHARE_DIR) return path.resolve(process.env.RUSTREN_SHARE_DIR);
  if (process.platform === 'win32' && process.env.LOCALAPPDATA) {
    return path.join(process.env.LOCALAPPDATA, 'rustren', 'share');
  }
  if (process.env.XDG_DATA_HOME) return path.join(process.env.XDG_DATA_HOME, 'rustren');
  return path.join(os.homedir(), '.local', 'share', 'rustren');
}

function collectSharedThreeKits(serveDir) {
  const shareDir = getRustrenShareDir();
  return collectUniqueDirs(
    [path.join(process.cwd(), 'three-kit'), path.join(SCRIPT_ROOT, 'three-kit'), path.join(shareDir, 'three-kit')],
    path.join(serveDir, 'three-kit')
  );
}

function collectSharedLocalAssets(serveDir) {
  return collectUniqueDirs(
    [process.env.RUSTREN_LOCAL_ASSETS_DIR || '', path.join(process.cwd(), 'local-assets'), path.join(SCRIPT_ROOT, 'local-assets')],
    path.join(serveDir, 'local-assets')
  );
}

function collectSharedNodeModules(serveDir, cliNodeModules = []) {
  const dirs = [...cliNodeModules];
  if (process.env.NODE_PATH) {
    for (const p of process.env.NODE_PATH.split(path.delimiter).filter(Boolean)) {
      dirs.push(path.resolve(p));
    }
  }
  const shareDir = getRustrenShareDir();
  dirs.push(
    path.join(process.cwd(), 'node_modules'),
    path.join(process.cwd(), 'out', 'three-test', 'node_modules'),
    path.join(SCRIPT_ROOT, 'node_modules'),
    path.join(SCRIPT_ROOT, 'out', 'three-test', 'node_modules'),
    path.join(shareDir, 'node_modules'),
  );
  return collectUniqueDirs(dirs, path.join(serveDir, 'node_modules'));
}

/**
 * Pure deterministic worker partition planner: maps `[0..totalOutFrames)` cleanly across
 * `<= workers` jobs and computes exact `[startOut, endOut)` output-frame ranges so
 * `--workers 1` and `--workers N` produce IDENTICAL total frame counts even for
 * non-integer rates (e.g. 29.97fps, 12.5fps).
 */
export function planWorkerChunks({ duration, fps, captureFps, workers }) {
  const cFps = captureFps || fps;
  const totalOutFrames = Math.max(1, Math.round(fps * duration));
  const totalCapFrames = Math.max(1, Math.round(cFps * duration));
  const count = Math.min(Math.max(1, Math.floor(workers)), totalCapFrames);

  // When captureFps === fps, simple equal partitioning is already exact.
  if (cFps === fps) {
    const chunkSize = Math.ceil(totalOutFrames / count);
    const chunks = [];
    for (let w = 0; w < count; w++) {
      const startF = w * chunkSize;
      const endF = Math.min(totalOutFrames, startF + chunkSize);
      if (startF >= endF) break;
      chunks.push({ workerId: w, startOut: startF, endOut: endF, outFrames: endF - startF });
    }
    return { totalOutFrames, totalCapFrames, chunks };
  }

  // Partition output-frame indices so every segment ends on an exact unique-capture boundary when possible,
  // and always sums to exact totalOutFrames regardless of fractional fps/captureFps!
  const targetChunk = Math.ceil(totalOutFrames / count);
  const chunks = [];
  let curOut = 0;
  for (let w = 0; w < count && curOut < totalOutFrames; w++) {
    let nextOut = (w === count - 1) ? totalOutFrames : Math.min(totalOutFrames, curOut + targetChunk);
    // Nudge split boundary to the start of a new capture frame so adjacent segments don't re-render the same timestamp
    if (nextOut < totalOutFrames) {
      const prevCap = Math.floor((nextOut - 1) * cFps / fps + 1e-9);
      while (nextOut < totalOutFrames && Math.floor(nextOut * cFps / fps + 1e-9) === prevCap) {
        nextOut++;
      }
    }
    chunks.push({ workerId: w, startOut: curOut, endOut: nextOut, outFrames: nextOut - curOut });
    curOut = nextOut;
  }
  return { totalOutFrames, totalCapFrames, chunks };
}

async function renderChunk({ puppeteer, workerId, totalWorkers, startOut, endOut, url, segPath, faststart = false, chromePath, backend, videoEncoder, args, frameSinks, frameToken }) {
  const codec = (args.png || args.alpha) ? 'png' : 'mjpeg';
  const captureFps = args.captureFps || args.fps;
  // Build the exact unique capture indices and repeat counts for output frames [startOut..endOut)
  // This guarantees 100% bit-exact frame-count parity across --workers 1 vs --workers N for ANY fps/captureFps!
  const uniqueShots = [];
  for (let o = startOut; o < endOut; o++) {
    const capIdx = captureFps === args.fps ? o : Math.floor(o * captureFps / args.fps + 1e-9);
    if (uniqueShots.length > 0 && uniqueShots[uniqueShots.length - 1].capIdx === capIdx) {
      uniqueShots[uniqueShots.length - 1].repeat++;
    } else {
      uniqueShots.push({ capIdx, t: capIdx / captureFps, repeat: 1 });
    }
  }

  const ffArgs = [
    '-y', '-v', 'error',
    '-f', 'image2pipe', '-vcodec', codec, '-r', String(args.fps), '-i', '-',
  ];
  if (args.alpha) {
    ffArgs.push('-c:v', 'libvpx-vp9', '-pix_fmt', 'yuva420p', '-crf', String(Math.max(args.crf, 22)), '-b:v', '0', '-deadline', 'realtime', '-cpu-used', '6');
  } else if (videoEncoder === 'h264_nvenc') {
    ffArgs.push('-c:v', 'h264_nvenc', '-preset', 'p4', '-rc', 'vbr', '-cq', String(args.crf), '-b:v', '0', '-pix_fmt', 'yuv420p');
  } else if (videoEncoder === 'h264_videotoolbox') {
    ffArgs.push('-c:v', 'h264_videotoolbox', '-q:v', '68', '-pix_fmt', 'yuv420p');
  } else {
    ffArgs.push('-c:v', 'libx264', '-preset', args.preset, '-crf', String(args.crf), '-pix_fmt', 'yuv420p');
  }
  if (faststart && !args.alpha) {
    ffArgs.push('-movflags', '+faststart');
  }
  ffArgs.push(segPath);
  const launchEnv = backendEnv(backend, totalWorkers);
  const ff = spawn('ffmpeg', ffArgs, { stdio: ['pipe', 'ignore', 'pipe'], env: launchEnv });
  let ffErr = '';
  let ffExited = false;
  ff.stderr.on('data', d => { ffErr += d.toString(); });
  // Attach stdin error & close listeners BEFORE capture so early exit never triggers unhandled EPIPE or deadlock!
  let ffPipeErr = null;
  ff.stdin.on('error', err => { ffPipeErr = err; });
  const ffClosed = new Promise((resolve, reject) => {
    ff.on('error', err => { ffExited = true; reject(err); });
    ff.on('close', code => {
      ffExited = true;
      if (code === 0) resolve();
      else reject(new Error(`ffmpeg W${workerId} exit ${code}: ${ffErr.slice(-500)}`));
    });
  });

  async function writeFrameBuf(buf, repeat = 1) {
    for (let r = 0; r < repeat; r++) {
      if (ffPipeErr || ffExited) {
        throw ffPipeErr || new Error(`ffmpeg W${workerId} exited early: ${ffErr.slice(-300)}`);
      }
      if (!ff.stdin.write(buf)) {
        await new Promise((resolve, reject) => {
          const onDrain = () => { cleanup(); resolve(); };
          const onErr = (e) => { cleanup(); reject(e); };
          const onClose = () => { cleanup(); reject(new Error(`ffmpeg W${workerId} closed during drain`)); };
          const cleanup = () => {
            ff.stdin.off('drain', onDrain);
            ff.stdin.off('error', onErr);
            ff.off('close', onClose);
          };
          ff.stdin.once('drain', onDrain);
          ff.stdin.once('error', onErr);
          ff.once('close', onClose);
        });
      }
    }
  }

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

  let usedMode = 'cdp';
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

    // Determine whether 2.3x faster bit-exact in-browser canvas.toBlob() pipeline is safe for this stage
    let useFastCanvas = args.captureMode === 'canvas';
    if (args.captureMode === 'auto') {
      useFastCanvas = await page.evaluate((wantAlpha) => {
        const canvases = [...document.querySelectorAll('canvas')];
        if (canvases.length !== 1) return false;
        const c = canvases[0];
        if (typeof c.toBlob !== 'function') return false;
        const rect = c.getBoundingClientRect();
        const covers = Math.abs(rect.left) <= 1 && Math.abs(rect.top) <= 1
          && Math.abs(rect.width - window.innerWidth) <= 1
          && Math.abs(rect.height - window.innerHeight) <= 1;
        if (!covers) return false;
        // If opaque output is requested, render frame 0 and sample 1 corner pixel to confirm canvas is opaque
        // (preserveDrawingBuffer:false clears backbuffer after present, so sample right after renderFrame(0)!)
        if (!wantAlpha) {
          const gl = c.getContext('webgl2') || c.getContext('webgl');
          if (gl && gl.getContextAttributes && gl.getContextAttributes()?.alpha === true) {
            const px = new Uint8Array(4);
            try {
              window.renderFrame(0);
              gl.readPixels(0, 0, 1, 1, gl.RGBA, gl.UNSIGNED_BYTE, px);
              if (px[3] < 250) return false;
            } catch {
              return false;
            }
          }
        }
        // Reject if any visible non-canvas DOM overlay sits over or alongside the canvas
        const hasDomOverlay = [...document.body.querySelectorAll('*')].some((el) => {
          if (el === c || el.tagName === 'SCRIPT' || el.tagName === 'STYLE' || el.tagName === 'LINK') return false;
          if (el.contains(c)) return false;
          const cs = getComputedStyle(el);
          if (cs.display === 'none' || cs.visibility === 'hidden' || Number(cs.opacity) === 0) return false;
          const r = el.getBoundingClientRect();
          return r.width > 0 && r.height > 0;
        });
        return !hasDomOverlay;
      }, args.alpha);
    }

    const t0 = Date.now();
    const count = uniqueShots.length;

    if (useFastCanvas && frameSinks) {
      usedMode = 'canvas';
      const mime = (args.png || args.alpha) ? 'image/png' : 'image/jpeg';
      const quality = (args.png || args.alpha) ? undefined : 0.92;
      let shotCursor = 0;
      frameSinks.set(workerId, async (buf) => {
        const shot = uniqueShots[shotCursor++];
        await writeFrameBuf(buf, shot ? shot.repeat : 1);
        if (shotCursor % 100 === 0 || shotCursor === count) {
          console.log(`[W${workerId}] ${shotCursor}/${count} frames (${((Date.now() - t0) / 1000).toFixed(1)}s, canvas-fast)`);
        }
      });
      try {
        const times = uniqueShots.map(s => s.t);
        const postUrl = `/__frame/${workerId}/${frameToken}`;
        await captureCanvasFrames(page, { times, postUrl, mime, quality });
      } finally {
        frameSinks.delete(workerId);
      }
    } else {
      usedMode = 'cdp';
      const cdp = await page.createCDPSession();
      if (args.alpha) {
        await cdp.send('Emulation.setDefaultBackgroundColorOverride', { color: { r: 0, g: 0, b: 0, a: 0 } });
      }
      const cdpShotParams = (args.png || args.alpha)
        ? { format: 'png', optimizeForSpeed: true }
        : { format: 'jpeg', quality: 92, optimizeForSpeed: true };

      for (let i = 0; i < count; i++) {
        const shot = uniqueShots[i];
        await page.evaluate(sec => window.renderFrame(sec), shot.t);
        const { data } = await cdp.send('Page.captureScreenshot', cdpShotParams);
        const buf = Buffer.from(data, 'base64');
        await writeFrameBuf(buf, shot.repeat);
        const done = i + 1;
        if (done % 100 === 0 || done === count) {
          console.log(`[W${workerId}] ${done}/${count} frames (${((Date.now() - t0) / 1000).toFixed(1)}s, cdp)`);
        }
      }
    }
  } catch (err) {
    try { ff.kill('SIGKILL'); } catch {}
    ffClosed.catch(() => {});
    throw err;
  } finally {
    await browser.close();
  }

  ff.stdin.end();
  await ffClosed;
  return { segPath, usedMode };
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
  const plan = planWorkerChunks({ duration: args.duration, fps: args.fps, captureFps, workers: args.workers });
  const actualWorkers = plan.chunks.length;
  const chromePath = findChrome(args.chrome);
  const backend = resolveBackend(args.backend);
  const videoEncoder = detectThreeVideoEncoder(backend, args);
  const fpsTag = captureFps !== args.fps ? `${captureFps}->${args.fps}fps` : `${args.fps}fps`;
  console.log(`Renderer: ${backend} (enc=${videoEncoder}, ${actualWorkers} worker(s), ${fpsTag}, mode=${args.captureMode}, timeout=${args.readyTimeout}ms, net=${args.allowNetwork ? 'open' : 'loopback-only'})`);

  const frameSinks = new Map();
  const frameToken = crypto.randomBytes(16).toString('hex');
  const server = createStageServer(serveDir, htmlFile, sharedNodeModules, sharedThreeKits, sharedLocalAssets, { frameSinks, frameToken });
  await new Promise(r => server.listen(0, '127.0.0.1', r));
  const port = server.address().port;
  const url = `http://127.0.0.1:${port}/${htmlFile}`;

  const tAll = Date.now();
  const segExt = args.alpha ? '.webm' : '.mp4';
  const directSingleOutput = actualWorkers === 1 && !args.audio;
  const segPaths = [];
  const listPath = path.join(outDir, `_three_concat_${process.pid}.txt`);

  try {
    try {
      const jobs = plan.chunks.map((ch) => {
        const segPath = directSingleOutput
          ? outPath
          : path.join(outDir, `_three_seg_${ch.workerId}_${process.pid}${segExt}`);
        if (!directSingleOutput) segPaths.push(segPath);
        return renderChunk({
          puppeteer,
          workerId: ch.workerId,
          totalWorkers: actualWorkers,
          startOut: ch.startOut,
          endOut: ch.endOut,
          url,
          segPath,
          faststart: directSingleOutput,
          chromePath,
          backend,
          videoEncoder,
          args,
          frameSinks,
          frameToken,
        });
      });
      await Promise.all(jobs);
    } finally {
      server.close();
    }

    if (!directSingleOutput) {
      // Concat segments (+ optional audio mux)
      fs.writeFileSync(listPath, segPaths.map(p => `file '${p.replace(/'/g, "'\\''")}'`).join('\n') + '\n');

      const finalFf = ['-y', '-v', 'error', '-f', 'concat', '-safe', '0', '-i', listPath];
      if (args.audio) finalFf.push('-i', path.resolve(args.audio));
      finalFf.push('-c:v', 'copy');
      if (args.audio) {
        finalFf.push('-c:a', args.alpha ? 'libopus' : 'aac', '-b:a', '192k', '-shortest');
      }
      if (!args.alpha) finalFf.push('-movflags', '+faststart');
      finalFf.push(outPath);

      await runFfmpeg(finalFf);
    }
  } finally {
    for (const p of [...segPaths, listPath]) { try { fs.unlinkSync(p); } catch {} }
    cleanupNvidiaIcd();
  }

  console.log(`Done: ${outPath} (${args.width}x${args.height} @ ${fpsTag}, ${args.duration}s, ${actualWorkers} workers) in ${((Date.now() - tAll) / 1000).toFixed(1)}s`);
}

// Export reusable stage/launch helpers for scripts/preview_three.mjs, cook_glb.mjs & unit tests
export {
  isDirectInvocation,
  captureCanvasFrames,
  loadPuppeteer,
  findChrome,
  resolveBackend,
  glArgs,
  backendEnv,
  cleanupNvidiaIcd,
  collectSharedNodeModules,
  collectSharedThreeKits,
  collectSharedLocalAssets,
};

// Run CLI only when executed directly (allows unit-testing resolveStageRequest / createStageServer / planWorkerChunks)
if (isDirectInvocation()) {
  main().catch(err => {
    console.error(err?.stack || String(err));
    process.exit(1);
  });
}
