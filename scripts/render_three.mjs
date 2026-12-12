#!/usr/bin/env node
/**
 * Deterministic zero-framework Three.js -> MP4 renderer for rustren hybrid 2.5D/3D scenes.
 * Uses puppeteer-core + system Chromium (1-canvas WebGL, zero React/bundler overhead)
 * and pipes PNG frames directly to ffmpeg.
 *
 * Usage:
 *   node scripts/render_three.mjs \
 *     --html out/my-proj/stage.html \
 *     --out out/my-proj/assets/stage.mp4 \
 *     --width 1080 --height 1920 --fps 30 --duration 6.0 [--audio out/my-proj/assets/sfx.wav] [--crf 18]
 */
import http from 'http';
import fs from 'fs';
import path from 'path';
import { spawn } from 'child_process';
import puppeteer from 'puppeteer-core';

function parseArgs(argv) {
  const args = { width: 1080, height: 1920, fps: 30, duration: 5.0, crf: 18, preset: 'fast', chrome: '' };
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
    else if (k === '--chrome') { args.chrome = v; i++; }
  }
  if (!args.html || !args.out) {
    console.error('Usage: node scripts/render_three.mjs --html <file.html> --out <out.mp4> [--width 1080 --height 1920 --fps 30 --duration 5.0 --audio <wav>]');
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

const args = parseArgs(process.argv);
const htmlPath = path.resolve(args.html);
const serveDir = path.dirname(htmlPath);
const htmlFile = path.basename(htmlPath);
const outPath = path.resolve(args.out);
fs.mkdirSync(path.dirname(outPath), { recursive: true });

const totalFrames = Math.max(1, Math.round(args.fps * args.duration));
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

const browser = await puppeteer.launch({
  executablePath: findChrome(args.chrome),
  headless: true,
  args: [
    '--no-sandbox', '--disable-setuid-sandbox', '--disable-dev-shm-usage',
    '--use-gl=angle', '--use-angle=swiftshader', '--enable-webgl', '--ignore-gpu-blocklist',
    '--allow-file-access-from-files'
  ],
});

const page = await browser.newPage();
page.on('pageerror', err => console.error('[Three.js PAGE ERROR]', err.message));
await page.setViewport({ width: args.width, height: args.height, deviceScaleFactor: 1 });
await page.goto(`http://127.0.0.1:${port}/${htmlFile}`, { waitUntil: 'load' });
await page.waitForFunction(() => window.__SCENE_READY__ === true || window.__READY === true, { timeout: 20000 });

const ffArgs = ['-y', '-v', 'error', '-f', 'image2pipe', '-vcodec', 'png', '-r', String(args.fps), '-i', '-'];
if (args.audio) ffArgs.push('-i', path.resolve(args.audio));
ffArgs.push('-c:v', 'libx264', '-preset', args.preset, '-crf', String(args.crf), '-pix_fmt', 'yuv420p');
if (args.audio) ffArgs.push('-c:a', 'aac', '-b:a', '192k', '-shortest');
ffArgs.push('-movflags', '+faststart', outPath);

const ff = spawn('ffmpeg', ffArgs);
const t0 = Date.now();
for (let i = 0; i < totalFrames; i++) {
  const t = i / args.fps;
  await page.evaluate(sec => window.renderFrame(sec), t);
  const buf = await page.screenshot({ type: 'png' });
  if (!ff.stdin.write(buf)) await new Promise(r => ff.stdin.once('drain', r));
  if ((i + 1) % 60 === 0 || i + 1 === totalFrames) {
    console.log(`Rendered ${i + 1}/${totalFrames} frames (${((Date.now() - t0) / 1000).toFixed(1)}s)`);
  }
}
ff.stdin.end();
await new Promise((resolve, reject) => ff.on('close', code => code === 0 ? resolve() : reject(new Error(`ffmpeg exit ${code}`))));

await browser.close();
server.close();
console.log(`Done: ${outPath} (${args.width}x${args.height} @ ${args.fps}fps, ${args.duration}s) in ${((Date.now() - t0) / 1000).toFixed(1)}s`);
