#!/usr/bin/env node
import {
  mkdirSync,
  statSync,
  writeFileSync,
} from 'node:fs';
import {
  basename,
  dirname,
  resolve,
} from 'node:path';
import { fileURLToPath } from 'node:url';

import {
  createProcessRunner,
  findRustrenBinary,
} from './agent-loop-bench.mjs';

export const VERIFY_SCHEMA_VERSION = '1.0';

const USAGE = `Usage: node scripts/verify-final.mjs <video.mp4> [options]

Runs rustren qa --json + ffprobe in one command and cross-checks metadata.
Exit 0 when verification passes; 1 on verification failure; 2 on usage/IO error.

Options:
  --bin <path>              Rustren binary (default: $RUSTREN_BIN, target/debug, target/release, PATH)
  --ffprobe <path>          ffprobe executable (default: ffprobe)
  --json-out <path>         Also write the JSON report (aliases: --out, -o)
  --min-duration <sec>      Minimum duration in seconds
  --max-duration <sec>      Maximum duration in seconds
  --expect-width <px>       Expected video width
  --expect-height <px>      Expected video height
  --expect-fps <n>          Expected frame rate
  --expect-frames <n>       Expected frame count
  --require-audio           Fail when video has no audio stream
  --strict-warnings         Fail on any warning (including silent_video)
  -h, --help                Show this help
`;

function parseNumber(label, raw, { integer = false, positive = false, allowZero = true } = {}) {
  const text = String(raw).trim();
  const value = Number(text);
  if (
    text === ''
    || !Number.isFinite(value)
    || (integer && !Number.isSafeInteger(value))
    || (positive && value <= 0)
    || (!allowZero && value === 0)
  ) {
    const kind = integer ? 'integer' : 'number';
    throw new Error(`${label} expects a ${kind}, got "${raw}"`);
  }
  return value;
}

export function parseArgs(argv = []) {
  const options = {
    help: false,
    video: null,
    binary: null,
    ffprobe: null,
    jsonOut: null,
    minDuration: null,
    maxDuration: null,
    expectWidth: null,
    expectHeight: null,
    expectFps: null,
    expectFrames: null,
    requireAudio: false,
    strictWarnings: false,
  };

  for (let index = 0; index < argv.length; index += 1) {
    let arg = argv[index];
    let inlineValue = null;
    if (arg.startsWith('--') && arg.includes('=')) {
      const eq = arg.indexOf('=');
      inlineValue = arg.slice(eq + 1);
      arg = arg.slice(0, eq);
    }
    const takeValue = (flag) => {
      if (inlineValue !== null) return inlineValue;
      index += 1;
      if (index >= argv.length) throw new Error(`${flag} requires a value`);
      return argv[index];
    };
    const rejectValue = (flag) => {
      if (inlineValue !== null) throw new Error(`${flag} does not take a value`);
    };

    if (arg === '-h' || arg === '--help') {
      rejectValue(arg);
      options.help = true;
    } else if (arg === '--bin') {
      options.binary = takeValue(arg);
    } else if (arg === '--ffprobe') {
      options.ffprobe = takeValue(arg);
    } else if (arg === '--json-out' || arg === '--out' || arg === '-o') {
      options.jsonOut = takeValue(arg);
    } else if (arg === '--min-duration') {
      options.minDuration = parseNumber(arg, takeValue(arg));
    } else if (arg === '--max-duration') {
      options.maxDuration = parseNumber(arg, takeValue(arg));
    } else if (arg === '--expect-width') {
      options.expectWidth = parseNumber(arg, takeValue(arg), { integer: true, positive: true });
    } else if (arg === '--expect-height') {
      options.expectHeight = parseNumber(arg, takeValue(arg), { integer: true, positive: true });
    } else if (arg === '--expect-fps') {
      options.expectFps = parseNumber(arg, takeValue(arg), { positive: true });
    } else if (arg === '--expect-frames') {
      options.expectFrames = parseNumber(arg, takeValue(arg), { integer: true, positive: true });
    } else if (arg === '--require-audio') {
      rejectValue(arg);
      options.requireAudio = true;
    } else if (arg === '--strict-warnings') {
      rejectValue(arg);
      options.strictWarnings = true;
    } else if (arg.startsWith('-')) {
      throw new Error(`unknown option "${arg}"`);
    } else if (options.video === null) {
      options.video = arg;
    } else {
      throw new Error(`unexpected argument "${arg}"`);
    }
  }

  if (
    options.minDuration !== null
    && options.maxDuration !== null
    && options.minDuration > options.maxDuration
  ) {
    throw new Error('--min-duration must not exceed --max-duration');
  }

  return options;
}

function parseJson(text, label) {
  try {
    return JSON.parse(String(text ?? '').trim());
  } catch (error) {
    throw new Error(`${label} output is not valid JSON: ${error.message}`);
  }
}

function runError(result, label) {
  if (!result || typeof result !== 'object') return `${label}: runner returned no result`;
  if (result.error) return `${label}: ${String(result.error)}`;
  if (result.timedOut) return `${label}: timed out`;
  if (!Number.isInteger(result.exitCode)) return `${label}: runner returned no exit code`;
  if (result.exitCode !== 0) {
    const detail = String(result.stderr ?? '').trim().split(/\r?\n/)[0];
    return `${label}: exited with code ${result.exitCode}${detail ? `: ${detail}` : ''}`;
  }
  return null;
}

function parseFps(raw) {
  if (typeof raw === 'number' && Number.isFinite(raw) && raw > 0) return raw;
  if (typeof raw !== 'string') return null;
  const text = raw.trim();
  if (!text) return null;
  const [numText, denText] = text.split('/');
  const num = Number(numText);
  const den = denText === undefined ? 1 : Number(denText);
  if (!Number.isFinite(num) || !Number.isFinite(den) || den === 0 || num <= 0) return null;
  return Math.round((num / den) * 1000) / 1000;
}

function emptyQa() {
  return {
    exit_code: null,
    verdict: null,
    width: null,
    height: null,
    duration_sec: null,
    has_audio: null,
    video_codec: null,
    black_segments: [],
    freeze_segments: [],
    issues: [],
    error: null,
  };
}

function emptyFfprobe() {
  return {
    exit_code: null,
    width: null,
    height: null,
    fps: null,
    frames: null,
    duration_sec: null,
    codec: null,
    pix_fmt: null,
    size_bytes: null,
    error: null,
  };
}

export async function verifyFinal({
  videoPath,
  binary,
  ffprobe = 'ffprobe',
  runner = createProcessRunner(),
  env = process.env,
  minDuration = null,
  maxDuration = null,
  expectWidth = null,
  expectHeight = null,
  expectFps = null,
  expectFrames = null,
  requireAudio = false,
  strictWarnings = false,
} = {}) {
  const errors = [];
  const warnings = [];
  const qa = emptyQa();
  const probe = emptyFfprobe();

  let qaResult;
  try {
    qaResult = await runner({
      command: binary,
      args: ['qa', videoPath, '--json'],
      cwd: process.cwd(),
      env,
      timeoutMs: 30000,
    });
  } catch (error) {
    qaResult = { error: error?.message ?? String(error) };
  }

  if (qaResult && Number.isInteger(qaResult.exitCode)) qa.exit_code = qaResult.exitCode;
  const qaFailure = runError(qaResult, 'qa');
  if (qaFailure) {
    qa.error = qaFailure;
    errors.push(qaFailure);
  } else {
    try {
      const payload = parseJson(qaResult.stdout, 'qa');
      if (!payload || typeof payload !== 'object' || Array.isArray(payload)) {
        throw new Error('qa output is not a JSON object');
      }
      qa.verdict = typeof payload.verdict === 'string' ? payload.verdict : null;
      qa.width = typeof payload.width === 'number' ? payload.width : null;
      qa.height = typeof payload.height === 'number' ? payload.height : null;
      qa.duration_sec = typeof payload.duration_sec === 'number' ? payload.duration_sec : null;
      qa.has_audio = typeof payload.has_audio === 'boolean' ? payload.has_audio : null;
      qa.video_codec = typeof payload.video_codec === 'string' ? payload.video_codec : null;
      qa.black_segments = Array.isArray(payload.black_segments) ? payload.black_segments : [];
      qa.freeze_segments = Array.isArray(payload.freeze_segments) ? payload.freeze_segments : [];
      qa.issues = Array.isArray(payload.issues) ? payload.issues : [];

      if (qa.verdict === null) errors.push('qa: missing verdict');
      if (qa.verdict === 'FAIL') errors.push('qa: verdict is FAIL');
      if (qa.black_segments.length > 0) {
        errors.push(`qa: ${qa.black_segments.length} black segment(s)`);
      }
      for (const issue of qa.issues) {
        if (!issue || typeof issue !== 'object') continue;
        const code = typeof issue.code === 'string' ? issue.code : 'unknown';
        if (issue.severity === 'error') {
          errors.push(`qa issue error: ${code}: ${issue.message ?? ''}`.trim());
        } else {
          warnings.push({ code, message: issue.message ?? '' });
        }
      }
      if (requireAudio && qa.has_audio !== true) {
        errors.push('qa: audio stream required but video is silent');
      }
      if (strictWarnings && warnings.length > 0) {
        errors.push(`--strict-warnings: ${warnings.length} warning(s)`);
      }
    } catch (error) {
      qa.error = error?.message ?? String(error);
      errors.push(`qa: ${qa.error}`);
    }
  }

  let probeResult;
  try {
    probeResult = await runner({
      command: ffprobe,
      args: [
        '-v', 'error',
        '-select_streams', 'v:0',
        '-show_entries',
        'stream=codec_name,width,height,pix_fmt,r_frame_rate,avg_frame_rate,nb_frames,duration:format=duration,size,bit_rate',
        '-of', 'json',
        videoPath,
      ],
      cwd: process.cwd(),
      env,
      timeoutMs: 30000,
    });
  } catch (error) {
    probeResult = { error: error?.message ?? String(error) };
  }

  if (probeResult && Number.isInteger(probeResult.exitCode)) probe.exit_code = probeResult.exitCode;
  const probeFailure = runError(probeResult, 'ffprobe');
  if (probeFailure) {
    probe.error = probeFailure;
    errors.push(probeFailure);
  } else {
    try {
      const payload = parseJson(probeResult.stdout, 'ffprobe');
      const stream = Array.isArray(payload?.streams) ? payload.streams[0] : null;
      if (!stream || typeof stream !== 'object') {
        throw new Error('ffprobe output has no video stream');
      }
      const format = payload?.format && typeof payload.format === 'object' ? payload.format : {};
      probe.width = Number.isFinite(Number(stream.width)) ? Number(stream.width) : null;
      probe.height = Number.isFinite(Number(stream.height)) ? Number(stream.height) : null;
      probe.fps = parseFps(stream.avg_frame_rate) ?? parseFps(stream.r_frame_rate);
      const frames = Number.parseInt(stream.nb_frames, 10);
      probe.frames = Number.isSafeInteger(frames) ? frames : null;
      const duration = Number(stream.duration ?? format.duration);
      probe.duration_sec = Number.isFinite(duration) ? duration : null;
      probe.codec = typeof stream.codec_name === 'string' ? stream.codec_name : null;
      probe.pix_fmt = typeof stream.pix_fmt === 'string' ? stream.pix_fmt : null;
      const size = Number(format.size);
      probe.size_bytes = Number.isFinite(size) ? size : null;

      if (probe.width === null || probe.height === null) {
        errors.push('ffprobe: missing video dimensions');
      }
      if (probe.duration_sec === null) errors.push('ffprobe: missing duration');
    } catch (error) {
      probe.error = error?.message ?? String(error);
      errors.push(`ffprobe: ${probe.error}`);
    }
  }

  if (qa.width !== null && probe.width !== null && qa.width !== probe.width) {
    errors.push(`width mismatch: qa=${qa.width} ffprobe=${probe.width}`);
  }
  if (qa.height !== null && probe.height !== null && qa.height !== probe.height) {
    errors.push(`height mismatch: qa=${qa.height} ffprobe=${probe.height}`);
  }
  if (
    qa.duration_sec !== null
    && probe.duration_sec !== null
    && Math.abs(qa.duration_sec - probe.duration_sec) > 0.05
  ) {
    errors.push(
      `duration mismatch: qa=${qa.duration_sec} ffprobe=${probe.duration_sec}`,
    );
  }

  const duration = probe.duration_sec ?? qa.duration_sec;
  if (duration === null) {
    errors.push('duration unavailable for checks');
  } else {
    if (minDuration !== null && duration < minDuration) {
      errors.push(`duration ${duration}s < min ${minDuration}s`);
    }
    if (maxDuration !== null && duration > maxDuration) {
      errors.push(`duration ${duration}s > max ${maxDuration}s`);
    }
  }
  if (expectWidth !== null && probe.width !== expectWidth) {
    errors.push(`width ${probe.width} != expected ${expectWidth}`);
  }
  if (expectHeight !== null && probe.height !== expectHeight) {
    errors.push(`height ${probe.height} != expected ${expectHeight}`);
  }
  if (expectFps !== null) {
    if (probe.fps === null) errors.push('fps unavailable for check');
    else if (Math.abs(probe.fps - expectFps) > 0.01) {
      errors.push(`fps ${probe.fps} != expected ${expectFps}`);
    }
  }
  if (expectFrames !== null) {
    if (probe.frames === null) errors.push('frame count unavailable for check');
    else if (probe.frames !== expectFrames) {
      errors.push(`frames ${probe.frames} != expected ${expectFrames}`);
    }
  }
  if (requireAudio && qa.has_audio === false && !errors.some((item) => item.includes('audio stream required'))) {
    errors.push('audio stream required but video is silent');
  }

  return {
    schema_version: VERIFY_SCHEMA_VERSION,
    file: videoPath,
    passed: errors.length === 0,
    qa,
    ffprobe: probe,
    warnings,
    errors,
  };
}

export function formatVerifySummary(report) {
  const verdict = report.passed ? 'PASS' : 'FAIL';
  const parts = [
    `verify-final: ${verdict}`,
    basename(report.file),
    `${report.ffprobe.width ?? report.qa.width ?? '?'}x${report.ffprobe.height ?? report.qa.height ?? '?'}`,
    `${report.ffprobe.fps ?? '?'}fps`,
    `${report.ffprobe.duration_sec ?? report.qa.duration_sec ?? '?'}s`,
    `frames=${report.ffprobe.frames ?? '?'}`,
    `warnings=${report.warnings.length}`,
    `errors=${report.errors.length}`,
  ];
  const lines = [parts.join(' ')];
  for (const error of report.errors) lines.push(`  error: ${error}`);
  return lines.join('\n');
}

export async function main(argv = process.argv.slice(2), deps = {}) {
  const writeOut = deps.stdout ?? ((text) => process.stdout.write(text));
  const writeErr = deps.stderr ?? ((text) => process.stderr.write(text));
  try {
    const parsed = parseArgs(argv);
    if (parsed.help) {
      writeOut(USAGE);
      return 0;
    }
    if (!parsed.video) throw new Error('video path is required');
    const videoPath = resolve(parsed.video);
    let fileStat;
    try {
      fileStat = statSync(videoPath);
    } catch {
      throw new Error(`video file not found: ${videoPath}`);
    }
    if (!fileStat.isFile()) throw new Error(`video path is not a file: ${videoPath}`);
    if (fileStat.size <= 0) throw new Error(`video file is empty: ${videoPath}`);

    const env = deps.env ?? process.env;
    const binary = deps.binary ?? (parsed.binary
      ? findRustrenBinary({ explicit: parsed.binary, env })
      : findRustrenBinary({ env }));
    const ffprobe = parsed.ffprobe ?? deps.ffprobe ?? 'ffprobe';
    const runner = deps.runner ?? createProcessRunner();
    const report = await verifyFinal({
      videoPath,
      binary,
      ffprobe,
      runner,
      env,
      minDuration: parsed.minDuration,
      maxDuration: parsed.maxDuration,
      expectWidth: parsed.expectWidth,
      expectHeight: parsed.expectHeight,
      expectFps: parsed.expectFps,
      expectFrames: parsed.expectFrames,
      requireAudio: parsed.requireAudio,
      strictWarnings: parsed.strictWarnings,
    });
    const json = JSON.stringify(report);
    if (parsed.jsonOut) {
      const outPath = resolve(parsed.jsonOut);
      mkdirSync(dirname(outPath), { recursive: true });
      writeFileSync(outPath, `${json}\n`);
    }
    writeOut(`${json}\n`);
    writeErr(`${formatVerifySummary(report)}\n`);
    return report.passed ? 0 : 1;
  } catch (error) {
    writeErr(`verify-final: error: ${error?.message ?? String(error)}\n`);
    return 2;
  }
}

const invokedDirectly = process.argv[1]
  ? resolve(process.argv[1]) === fileURLToPath(import.meta.url)
  : false;

if (invokedDirectly) {
  main()
    .then((code) => {
      process.exitCode = code;
    })
    .catch((error) => {
      process.stderr.write(`verify-final: error: ${error?.message ?? String(error)}\n`);
      process.exitCode = 2;
    });
}
