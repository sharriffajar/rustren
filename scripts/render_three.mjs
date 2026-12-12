#!/usr/bin/env node
/**
 * Deterministic zero-framework Three.js -> MP4 renderer for rustren hybrid 2.5D/3D scenes.
 * Supports multi-worker parallel headless Chromium (--workers N) + fast JPEG/MJPEG piping to ffmpeg.
 *
 * Usage:
 *   node scripts/render_three.mjs \
 *     --html out/my-proj/stage.html \
 *     --out out/my-proj/assets/stage.mp4 \
 *     --width 720 --height 1280 --fps 30 --duration 6.0 [--workers 4] [--audio out/my-proj/assets/sfx.wav] [--crf 18]
 */
import http from 'http';
import fs from 'fs';
import path from 'path';
import { spawn } from 'child_process';
import { createRequire } from 'module';

// Resolve puppeteer-core from cwd, NODE_PATH, or script dir
function loadPuppeteer() {
  const candidates = [
    path.join(process.cwd(), 'package.json'),
    ...(process.env.NODE_PATH ? process.env.NODE_PATH.split(path.delimiter).map(p => path.join(p, '_')) : []),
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

const puppeteer = loadPuppeteer();

function parseArgs(argv) {
  const args = { width: 720, height: 1280, fps: 30, duration: 5.0, crf: 18, preset: 'fast', workers: 1, png: false, gpu: null, chrome: '' };
  for (let i = 2; i < argv.length; i++) {
    const k = argv[i];
    const v = argv[i + 1];
    if (k === '--html') { args.html = v; i++; }
    else if (k === '--out') { args.out = v; i++; }
    else if (k === '--audio') { args.audio = v; i++; }
    else if (k === '--width') { args.width = Number(v); i++; }
    else if (k === '--height') { args.height = Number(v); i++; }
    else if (k === '--fps') { args.fps = Number(v); i++; }
    else if (k === '--duration') { args.duration = Number(v); i++; }
    else if (k === '--crf') { args.crf = Number(v); i++; }
    else if (k === '--preset') { args.preset = v; i++; }
    else if (k === '--workers') { args.workers = Math.max(1, Number(v)); i++; }
    else if (k === '--png') { args.png = true; }
    else if (k === '--gpu') { args.gpu = true; }
    else if (k === '--cpu') { args.gpu = false; }
    else if (k === '--chrome') { args.chrome = v; i++; }
  }
  if (!args.html || !args.out) {
    console.error('Usage: node scripts/render_three.mjs --html <file.html> --out <out.mp4> [--width 720 --height 1280 --fps 30 --duration 5.0 --workers 4 --audio <wav>]');
    process.exit(1);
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

function hasHardwareGpu() {
  try {
    return fs.readdirSync('/dev/dri').some(f => f.startsWith('renderD'));
  } catch {
    return false;
  }
}

function glArgs(useGpu) {
  return useGpu
    ? ['--use-gl=egl', '--enable-webgl', '--ignore-gpu-blocklist']
    : ['--use-gl=angle', '--use-angle=swiftshader', '--enable-webgl', '--ignore-gpu-blocklist'];
}

async function renderChunk({ workerId, startF, endF, url, segPath, chromePath, useGpu, args }) {
  const codec = args.png ? 'png' : 'mjpeg';
  const ffArgs = [
    '-y', '-v', 'error',
    '-f', 'image2pipe', '-vcodec', codec, '-r', String(args.fps), '-i', '-',
    '-c:v', 'libx264', '-preset', args.preset, '-crf', String(args.crf), '-pix_fmt', 'yuv420p',
    segPath,
  ];
  const ff = spawn('ffmpeg', ffArgs, { stdio: ['pipe', 'ignore', 'pipe'] });
  let ffErr = '';
  ff.stderr.on('data', d => { ffErr += d.toString(); });

  const browser = await puppeteer.launch({
    executablePath: chromePath,
    headless: true,
    args: [
      '--no-sandbox', '--disable-setuid-sandbox', '--disable-dev-shm-usage',
      ...glArgs(useGpu),
      '--allow-file-access-from-files',
    ],
  });

  const page = await browser.newPage();
  page.on('pageerror', err => console.error(`[W${workerId} PAGE ERROR]`, err.message));
  await page.setViewport({ width: args.width, height: args.height, deviceScaleFactor: 1 });
  await page.goto(url, { waitUntil: 'load' });
  await page.waitForFunction(() => window.__SCENE_READY__ === true || window.__READY === true, { timeout: 25000 });

  const t0 = Date.now();
  const shotOpts = args.png ? { type: 'png' } : { type: 'jpeg', quality: 92 };
  const count = endF - startF;

  for (let i = startF; i < endF; i++) {
    const t = i / args.fps;
    await page.evaluate(sec => window.renderFrame(sec), t);
    const buf = await page.screenshot(shotOpts);
    if (!ff.stdin.write(buf)) await new Promise(r => ff.stdin.once('drain', r));
    const done = i - startF + 1;
    if (done % 100 === 0 || done === count) {
      console.log(`[W${workerId}] ${done}/${count} frames (${((Date.now() - t0) / 1000).toFixed(1)}s)`);
    }
  }

  await browser.close();
  ff.stdin.end();
  await new Promise((resolve, reject) => ff.on('close', code => code === 0 ? resolve() : reject(new Error(`ffmpeg W${workerId} exit ${code}: ${ffErr.slice(-500)}`))));
  return segPath;
}

const args = parseArgs(process.argv);
const htmlPath = path.resolve(args.html);
const serveDir = path.dirname(htmlPath);
const htmlFile = path.basename(htmlPath);
const outPath = path.resolve(args.out);
const outDir = path.dirname(outPath);
fs.mkdirSync(outDir, { recursive: true });

const totalFrames = Math.max(1, Math.round(args.fps * args.duration));
const workers = Math.min(args.workers, totalFrames);
const chromePath = findChrome(args.chrome);
const useGpu = args.gpu !== null ? args.gpu : hasHardwareGpu();
console.log(`Renderer: ${useGpu ? 'Hardware GPU (EGL)' : 'CPU SwiftShader'}, ${workers} worker(s)`);

const mime = { '.html': 'text/html', '.js': 'application/javascript', '.mjs': 'application/javascript', '.css': 'text/css', '.png': 'image/png', '.jpg': 'image/jpeg', '.glb': 'model/gltf-binary', '.gltf': 'model/gltf+json' };
const server = http.createServer((req, res) => {
  const cleanUrl = (req.url || '/').split('?')[0];
  const rel = cleanUrl === '/' ? htmlFile : cleanUrl.replace(/^\/+/, '');
  const fp = path.join(serveDir, rel);
  if (!fs.existsSync(fp) || fs.statSync(fp).isDirectory()) { res.writeHead(404); res.end(); return; }
  res.writeHead(200, { 'Content-Type': mime[path.extname(fp)] || 'application/octet-stream' });
  fs.createReadStream(fp).pipe(res);
});

await new Promise(r => server.listen(0, '127.0.0.1', r));
const port = server.address().port;
const url = `http://127.0.0.1:${port}/${htmlFile}`;

const tAll = Date.now();
const chunkSize = Math.ceil(totalFrames / workers);
const jobs = [];
for (let w = 0; w < workers; w++) {
  const startF = w * chunkSize;
  const endF = Math.min(totalFrames, startF + chunkSize);
  if (startF >= endF) break;
  const segPath = path.join(outDir, `_three_seg_${w}_${process.pid}.mp4`);
  jobs.push(renderChunk({ workerId: w, startF, endF, url, segPath, chromePath, useGpu, args }));
}

const segPaths = await Promise.all(jobs);
server.close();

// Concat segments (+ optional audio mux)
const listPath = path.join(outDir, `_three_concat_${process.pid}.txt`);
fs.writeFileSync(listPath, segPaths.map(p => `file '${p.replace(/'/g, "'\\''")}'`).join('\n') + '\n');

const finalFf = ['-y', '-v', 'error', '-f', 'concat', '-safe', '0', '-i', listPath];
if (args.audio) finalFf.push('-i', path.resolve(args.audio));
finalFf.push('-c:v', 'copy');
if (args.audio) finalFf.push('-c:a', 'aac', '-b:a', '192k', '-shortest');
finalFf.push('-movflags', '+faststart', outPath);

await runFfmpeg(finalFf);
for (const p of [...segPaths, listPath]) { try { fs.unlinkSync(p); } catch {} }

console.log(`Done: ${outPath} (${args.width}x${args.height} @ ${args.fps}fps, ${args.duration}s, ${workers} workers) in ${((Date.now() - tAll) / 1000).toFixed(1)}s`);
