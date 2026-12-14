#!/usr/bin/env node
/**
 * scripts/preview_three.mjs — Persistent warm headless Chromium preview & instant contact-sheet server.
 *
 * Eliminates the ~12-16s cold-start penalty (Chromium launch + GLB/FBX load + LLVM shader compile)
 * when iterating on camera/pose/framing, cutting 15-frame contact-sheet previews from ~16.5s to <0.5s
 * (~35-50x faster!).
 *
 * Usage:
 *   # Start persistent warm daemon for a stage (runs in foreground; use & or daemon runner)
 *   node scripts/preview_three.mjs serve --html out/proj/stage.html --width 360 --height 640 [--port 0] [--state /tmp/rustren_preview.json]
 *
 *   # Snap N timestamps directly into a PNG contact sheet from the running warm daemon (<0.5s!)
 *   node scripts/preview_three.mjs snap --times 0,1.5,3.0,4.5 --out sheet.png [--cols 4] [--reload] [--state /tmp/rustren_preview.json]
 *
 *   # Or snap evenly spaced frames across duration
 *   node scripts/preview_three.mjs snap --duration 18.0 --count 15 --cols 5 --out sheet.png [--reload]
 *
 *   # Stop running warm daemon cleanly
 *   node scripts/preview_three.mjs stop [--state /tmp/rustren_preview.json]
 */
import crypto from 'crypto';
import fs from 'fs';
import http from 'http';
import os from 'os';
import path from 'path';
import { spawn } from 'child_process';
import { fileURLToPath } from 'url';
import {
  loadPuppeteer,
  findChrome,
  resolveBackend,
  glArgs,
  backendEnv,
  cleanupNvidiaIcd,
  createStageServer,
  collectSharedNodeModules,
  collectSharedThreeKits,
  collectSharedLocalAssets,
} from './render_three.mjs';

const DEFAULT_STATE = path.join(os.tmpdir(), 'rustren_preview_daemon.json');

function parseFlags(argv) {
  const cmd = argv[2] || 'help';
  const opts = {
    html: '',
    out: '',
    width: 360,
    height: 640,
    port: 0,
    cols: 5,
    times: '',
    duration: 0,
    count: 15,
    reload: false,
    backend: 'auto',
    chrome: '',
    readyTimeout: 60000,
    state: DEFAULT_STATE,
  };
  for (let i = 3; i < argv.length; i++) {
    const k = argv[i];
    const v = argv[i + 1];
    if (k === '--html') { opts.html = v; i++; }
    else if (k === '--out') { opts.out = v; i++; }
    else if (k === '--width') { opts.width = Math.max(16, Math.round(Number(v))); i++; }
    else if (k === '--height') { opts.height = Math.max(16, Math.round(Number(v))); i++; }
    else if (k === '--port') { opts.port = Math.max(0, Math.round(Number(v))); i++; }
    else if (k === '--cols') { opts.cols = Math.max(1, Math.round(Number(v))); i++; }
    else if (k === '--times') { opts.times = v; i++; }
    else if (k === '--duration') { opts.duration = Number(v); i++; }
    else if (k === '--count') { opts.count = Math.max(1, Math.round(Number(v))); i++; }
    else if (k === '--reload') { opts.reload = true; }
    else if (k === '--backend') { opts.backend = String(v || 'auto').toLowerCase(); i++; }
    else if (k === '--chrome') { opts.chrome = v; i++; }
    else if (k === '--ready-timeout') { opts.readyTimeout = Math.max(1000, Math.round(Number(v))); i++; }
    else if (k === '--state') { opts.state = v; i++; }
  }
  return { cmd, opts };
}

function buildContactSheet(frameBuffers, { cols, outPath }) {
  return new Promise((resolve, reject) => {
    fs.mkdirSync(path.dirname(path.resolve(outPath)), { recursive: true });
    const rows = Math.max(1, Math.ceil(frameBuffers.length / cols));
    const ff = spawn('ffmpeg', [
      '-y', '-v', 'error',
      '-f', 'image2pipe', '-vcodec', 'mjpeg', '-i', '-',
      '-vf', `tile=${cols}x${rows}`,
      '-frames:v', '1',
      path.resolve(outPath),
    ], { stdio: ['pipe', 'ignore', 'pipe'] });
    let err = '';
    ff.stderr.on('data', d => { err += d.toString(); });
    ff.stdin.on('error', () => {});
    ff.on('close', code => {
      if (code === 0) resolve();
      else reject(new Error(`ffmpeg tile exit ${code}: ${err.slice(-400)}`));
    });
    for (const buf of frameBuffers) ff.stdin.write(buf);
    ff.stdin.end();
  });
}

async function cmdServe(opts) {
  if (!opts.html) {
    console.error('Usage: preview_three.mjs serve --html <stage.html> [--width 360 --height 640]');
    process.exit(1);
  }
  const htmlPath = path.resolve(opts.html);
  const serveDir = path.dirname(htmlPath);
  const htmlFile = path.basename(htmlPath);
  const sharedNM = collectSharedNodeModules(serveDir, []);
  const sharedTK = collectSharedThreeKits(serveDir);
  const sharedLA = collectSharedLocalAssets(serveDir);
  const puppeteer = loadPuppeteer([path.join(serveDir, 'node_modules'), ...sharedNM]);
  const backend = resolveBackend(opts.backend);
  const chromePath = findChrome(opts.chrome);
  const launchEnv = backendEnv(backend, 1);

  const frameSinks = new Map();
  const frameToken = crypto.randomBytes(16).toString('hex');
  const stageServer = createStageServer(serveDir, htmlFile, sharedNM, sharedTK, sharedLA, { frameSinks, frameToken });
  await new Promise(r => stageServer.listen(0, '127.0.0.1', r));
  const stagePort = stageServer.address().port;
  const stageUrl = `http://127.0.0.1:${stagePort}/${htmlFile}`;

  const tBoot = Date.now();
  const browser = await puppeteer.launch({
    executablePath: chromePath,
    headless: true,
    args: [
      '--no-sandbox', '--disable-setuid-sandbox', '--disable-dev-shm-usage',
      '--disable-background-timer-throttling', '--disable-renderer-backgrounding',
      ...glArgs(backend),
      '--host-resolver-rules=MAP * ~NOTFOUND , EXCLUDE 127.0.0.1 , EXCLUDE localhost',
    ],
    env: launchEnv,
  });

  const page = await browser.newPage();
  let curW = opts.width;
  let curH = opts.height;
  await page.setViewport({ width: curW, height: curH, deviceScaleFactor: 1 });
  await page.goto(stageUrl, { waitUntil: 'load', timeout: opts.readyTimeout });
  await page.waitForFunction(() => window.__SCENE_READY__ === true || window.__READY === true, { timeout: opts.readyTimeout });
  const cdp = await page.createCDPSession();

  async function captureTimes({ times, reload = false, width = curW, height = curH }) {
    const t0 = Date.now();
    if (width !== curW || height !== curH) {
      curW = width;
      curH = height;
      await page.setViewport({ width: curW, height: curH, deviceScaleFactor: 1 });
      reload = true;
    }
    if (reload) {
      await page.goto(stageUrl, { waitUntil: 'load', timeout: opts.readyTimeout });
      await page.waitForFunction(() => window.__SCENE_READY__ === true || window.__READY === true, { timeout: opts.readyTimeout });
    }

    const canCanvas = await page.evaluate(() => {
      const cs = document.querySelectorAll('canvas');
      return cs.length === 1 && typeof cs[0].toBlob === 'function';
    });

    const frames = [];
    if (canCanvas) {
      frameSinks.set(0, (buf) => { frames.push(buf); });
      try {
        await page.evaluate(async ({ times, postUrl }) => {
          const c = document.querySelector('canvas');
          let prev = Promise.resolve();
          for (let i = 0; i < times.length; i++) {
            window.renderFrame(times[i]);
            const blob = await new Promise((res, rej) => c.toBlob(b => (b ? res(b) : rej(new Error('toBlob null'))), 'image/jpeg', 0.90));
            await prev;
            prev = fetch(postUrl, { method: 'POST', body: blob });
          }
          await prev;
        }, { times, postUrl: `/__frame/0/${frameToken}` });
      } finally {
        frameSinks.delete(0);
      }
    } else {
      for (const sec of times) {
        await page.evaluate(s => window.renderFrame(s), sec);
        const { data } = await cdp.send('Page.captureScreenshot', { format: 'jpeg', quality: 90, optimizeForSpeed: true });
        frames.push(Buffer.from(data, 'base64'));
      }
    }
    return { frames, elapsedMs: Date.now() - t0 };
  }

  let busy = Promise.resolve();
  const controlToken = crypto.randomBytes(16).toString('hex');
  const controlServer = http.createServer((req, res) => {
    const auth = req.headers['x-preview-token'];
    if (auth !== controlToken) {
      res.writeHead(403);
      res.end();
      return;
    }
    if (req.method === 'POST' && req.url === '/stop') {
      res.writeHead(200, { 'Content-Type': 'application/json' });
      res.end(JSON.stringify({ ok: true }));
      shutdown();
      return;
    }
    if (req.method === 'POST' && req.url === '/snap') {
      const chunks = [];
      req.on('data', c => chunks.push(c));
      req.on('end', () => {
        busy = busy.then(async () => {
          try {
            const payload = JSON.parse(Buffer.concat(chunks).toString('utf8'));
            const { frames, elapsedMs } = await captureTimes(payload);
            const tTile0 = Date.now();
            await buildContactSheet(frames, { cols: payload.cols || 5, outPath: payload.outPath });
            const totalMs = elapsedMs + (Date.now() - tTile0);
            res.writeHead(200, { 'Content-Type': 'application/json' });
            res.end(JSON.stringify({ ok: true, count: frames.length, captureMs: elapsedMs, totalMs, outPath: payload.outPath }));
          } catch (err) {
            res.writeHead(500, { 'Content-Type': 'application/json' });
            res.end(JSON.stringify({ ok: false, error: err?.message || String(err) }));
          }
        });
      });
      return;
    }
    res.writeHead(404);
    res.end();
  });

  await new Promise(r => controlServer.listen(opts.port, '127.0.0.1', r));
  const controlPort = controlServer.address().port;
  const stateData = {
    pid: process.pid,
    port: controlPort,
    token: controlToken,
    html: htmlPath,
    width: curW,
    height: curH,
    backend,
  };
  fs.writeFileSync(opts.state, JSON.stringify(stateData, null, 2));
  console.log(`PREVIEW_READY port=${controlPort} backend=${backend} bootMs=${Date.now() - tBoot} html=${htmlPath}`);

  let closing = false;
  async function shutdown() {
    if (closing) return;
    closing = true;
    try { fs.rmSync(opts.state, { force: true }); } catch {}
    try { controlServer.close(); } catch {}
    try { stageServer.close(); } catch {}
    try { await browser.close(); } catch {}
    cleanupNvidiaIcd();
    process.exit(0);
  }
  process.on('SIGINT', shutdown);
  process.on('SIGTERM', shutdown);
}

async function callDaemon(statePath, endpoint, body = {}) {
  if (!fs.existsSync(statePath)) {
    throw new Error(`No warm preview daemon found (${statePath}). Start one with: node scripts/preview_three.mjs serve --html <stage.html>`);
  }
  const st = JSON.parse(fs.readFileSync(statePath, 'utf8'));
  const res = await fetch(`http://127.0.0.1:${st.port}${endpoint}`, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json', 'x-preview-token': st.token },
    body: JSON.stringify(body),
  });
  const json = await res.json();
  if (!res.ok || !json.ok) throw new Error(json.error || `HTTP ${res.status}`);
  return json;
}

async function main() {
  const { cmd, opts } = parseFlags(process.argv);
  if (cmd === 'serve') {
    await cmdServe(opts);
  } else if (cmd === 'snap') {
    if (!opts.out) throw new Error('snap requires --out <sheet.png>');
    let times;
    if (opts.times) {
      times = opts.times.split(',').map(Number).filter(Number.isFinite);
    } else if (opts.duration > 0) {
      const n = opts.count;
      times = Array.from({ length: n }, (_, i) => Number(((i / Math.max(1, n - 1)) * Math.max(0, opts.duration - 0.05)).toFixed(3)));
    } else {
      throw new Error('snap requires --times t1,t2,... or --duration <sec> [--count 15]');
    }
    const r = await callDaemon(opts.state, '/snap', {
      times,
      cols: opts.cols,
      reload: opts.reload,
      outPath: path.resolve(opts.out),
    });
    console.log(`Snapped ${r.count} frames -> ${r.outPath} in ${r.totalMs}ms (capture=${r.captureMs}ms)`);
  } else if (cmd === 'stop') {
    await callDaemon(opts.state, '/stop');
    console.log('Preview daemon stopped.');
  } else {
    console.log('Usage: node scripts/preview_three.mjs <serve|snap|stop> ...');
  }
}

if (process.argv[1] && path.resolve(process.argv[1]) === path.resolve(fileURLToPath(import.meta.url))) {
  main().catch(err => {
    console.error(err?.stack || String(err));
    process.exit(1);
  });
}
