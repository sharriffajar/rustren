import test from 'node:test';
import assert from 'node:assert/strict';
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import {
  formatVerifySummary,
  main,
  parseArgs,
  verifyFinal,
} from '../scripts/verify-final.mjs';

function defaultQa(overrides = {}) {
  return {
    file: 'out.mp4',
    verdict: 'WARN',
    width: 720,
    height: 900,
    duration_sec: 7.6,
    has_audio: false,
    video_codec: 'h264',
    audio_codec: null,
    integrated_lufs: null,
    true_peak_dbtp: null,
    black_segments: [],
    freeze_segments: [],
    issues: [
      {
        severity: 'warn',
        category: 'ears',
        code: 'silent_video',
        message: 'No audio stream detected (silent video).',
      },
    ],
    ...overrides,
  };
}

function defaultProbe(overrides = {}) {
  return {
    streams: [
      {
        codec_name: 'h264',
        width: 720,
        height: 900,
        pix_fmt: 'yuv420p',
        r_frame_rate: '30/1',
        avg_frame_rate: '30/1',
        nb_frames: '228',
        duration: '7.600000',
      },
    ],
    format: {
      duration: '7.600000',
      size: '288898',
      bit_rate: '304000',
    },
    ...overrides,
  };
}

function createFakeRunner({
  qa = defaultQa(),
  probe = defaultProbe(),
  qaResult = null,
  probeResult = null,
  onCall = null,
} = {}) {
  const calls = [];
  const runner = async (request) => {
    calls.push({ ...request, args: [...request.args] });
    if (onCall) await onCall(request, calls.length - 1);
    if (request.command === 'rustren' || request.args[0] === 'qa') {
      return qaResult ?? {
        exitCode: 0,
        stdout: JSON.stringify(qa),
        stderr: '',
      };
    }
    return probeResult ?? {
      exitCode: 0,
      stdout: JSON.stringify(probe),
      stderr: '',
    };
  };
  return { calls, runner };
}

function captureIo() {
  const out = [];
  const err = [];
  return {
    get out() {
      return out.join('');
    },
    get err() {
      return err.join('');
    },
    stderr: (text) => err.push(text),
    stdout: (text) => out.push(text),
  };
}

function withTempVideo(fn) {
  const dir = mkdtempSync(join(tmpdir(), 'verify-final-test-'));
  const videoPath = join(dir, 'out.mp4');
  writeFileSync(videoPath, 'fake-mp4-payload');
  return Promise.resolve()
    .then(() => fn({ dir, videoPath }))
    .finally(() => rmSync(dir, { recursive: true, force: true }));
}

test('parseArgs handles defaults, video positional, options, and invalid values', () => {
  assert.deepEqual(parseArgs([]), {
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
  });

  const parsed = parseArgs([
    'out.mp4',
    '--bin', 'rustren',
    '--ffprobe', '/usr/bin/ffprobe',
    '--json-out', 'verify.json',
    '--min-duration', '6',
    '--max-duration', '8',
    '--expect-width', '720',
    '--expect-height', '900',
    '--expect-fps', '30',
    '--expect-frames', '228',
    '--require-audio',
    '--strict-warnings',
  ]);
  assert.equal(parsed.video, 'out.mp4');
  assert.equal(parsed.binary, 'rustren');
  assert.equal(parsed.ffprobe, '/usr/bin/ffprobe');
  assert.equal(parsed.jsonOut, 'verify.json');
  assert.equal(parsed.minDuration, 6);
  assert.equal(parsed.maxDuration, 8);
  assert.equal(parsed.expectWidth, 720);
  assert.equal(parsed.expectHeight, 900);
  assert.equal(parsed.expectFps, 30);
  assert.equal(parsed.expectFrames, 228);
  assert.equal(parsed.requireAudio, true);
  assert.equal(parsed.strictWarnings, true);

  const inline = parseArgs(['out.mp4', '--min-duration=1.5', '--expect-width=480']);
  assert.equal(inline.minDuration, 1.5);
  assert.equal(inline.expectWidth, 480);

  assert.throws(() => parseArgs(['a.mp4', 'b.mp4']), /unexpected argument/i);
  assert.throws(() => parseArgs(['--bogus']), /unknown option/i);
  assert.throws(() => parseArgs(['--expect-width', '0']), /expects/i);
  assert.throws(() => parseArgs(['--expect-frames', '1.5']), /expects/i);
  assert.throws(() => parseArgs(['--min-duration', 'x']), /expects/i);
  assert.throws(
    () => parseArgs(['out.mp4', '--min-duration', '9', '--max-duration', '2']),
    /must not exceed/i,
  );
});

test('verifyFinal runs qa + ffprobe and passes silent video with warning', async () => {
  await withTempVideo(async ({ videoPath }) => {
    const fake = createFakeRunner();
    const report = await verifyFinal({
      videoPath,
      binary: 'rustren',
      ffprobe: 'ffprobe',
      runner: fake.runner,
      expectWidth: 720,
      expectHeight: 900,
      expectFps: 30,
      expectFrames: 228,
      minDuration: 7,
      maxDuration: 8,
    });

    assert.equal(report.passed, true);
    assert.equal(report.errors.length, 0);
    assert.deepEqual(report.warnings.map((w) => w.code), ['silent_video']);
    assert.equal(report.qa.verdict, 'WARN');
    assert.equal(report.qa.width, 720);
    assert.equal(report.ffprobe.width, 720);
    assert.equal(report.ffprobe.height, 900);
    assert.equal(report.ffprobe.fps, 30);
    assert.equal(report.ffprobe.frames, 228);
    assert.equal(report.ffprobe.duration_sec, 7.6);
    assert.deepEqual(fake.calls.map((call) => call.command), ['rustren', 'ffprobe']);
    assert.deepEqual(fake.calls[0].args.slice(0, 2), ['qa', videoPath]);
    assert.ok(fake.calls[1].args.includes('-of'));
    assert.equal(fake.calls[1].args.at(-1), videoPath);
  });
});

test('verifyFinal fails on qa error, black segments, or silent requirement', async (t) => {
  await withTempVideo(async ({ videoPath }) => {
    await t.test('qa verdict FAIL', async () => {
      const fake = createFakeRunner({
        qa: defaultQa({ verdict: 'FAIL', issues: [] }),
      });
      const report = await verifyFinal({ videoPath, binary: 'rustren', runner: fake.runner });
      assert.equal(report.passed, false);
      assert.match(report.errors.join('\n'), /verdict is FAIL/);
    });

    await t.test('qa error issue', async () => {
      const fake = createFakeRunner({
        qa: defaultQa({
          issues: [{ severity: 'error', code: 'broken', message: 'decode broken' }],
        }),
      });
      const report = await verifyFinal({ videoPath, binary: 'rustren', runner: fake.runner });
      assert.equal(report.passed, false);
      assert.match(report.errors.join('\n'), /decode broken/);
    });

    await t.test('qa black segments', async () => {
      const fake = createFakeRunner({
        qa: defaultQa({ black_segments: [{ start: 0, end: 0.5 }] }),
      });
      const report = await verifyFinal({ videoPath, binary: 'rustren', runner: fake.runner });
      assert.equal(report.passed, false);
      assert.match(report.errors.join('\n'), /black segment/);
    });

    await t.test('requireAudio', async () => {
      const fake = createFakeRunner();
      const report = await verifyFinal({
        videoPath,
        binary: 'rustren',
        runner: fake.runner,
        requireAudio: true,
      });
      assert.equal(report.passed, false);
      assert.match(report.errors.join('\n'), /audio stream required/);
    });

    await t.test('strictWarnings', async () => {
      const fake = createFakeRunner();
      const report = await verifyFinal({
        videoPath,
        binary: 'rustren',
        runner: fake.runner,
        strictWarnings: true,
      });
      assert.equal(report.passed, false);
      assert.match(report.errors.join('\n'), /strict-warnings/);
    });
  });
});

test('verifyFinal fails on tool errors and metadata mismatches', async (t) => {
  await withTempVideo(async ({ videoPath }) => {
    await t.test('ffprobe nonzero', async () => {
      const fake = createFakeRunner({
        probeResult: { exitCode: 1, stdout: '', stderr: 'bad file' },
      });
      const report = await verifyFinal({ videoPath, binary: 'rustren', runner: fake.runner });
      assert.equal(report.passed, false);
      assert.match(report.errors.join('\n'), /ffprobe: exited with code 1: bad file/);
    });

    await t.test('width mismatch qa vs ffprobe', async () => {
      const fake = createFakeRunner({
        probe: defaultProbe({
          streams: [{ ...defaultProbe().streams[0], width: 480 }],
        }),
      });
      const report = await verifyFinal({ videoPath, binary: 'rustren', runner: fake.runner });
      assert.equal(report.passed, false);
      assert.match(report.errors.join('\n'), /width mismatch/);
    });

    await t.test('expectation mismatch', async () => {
      const fake = createFakeRunner();
      const report = await verifyFinal({
        videoPath,
        binary: 'rustren',
        runner: fake.runner,
        expectWidth: 100,
        expectHeight: 100,
        expectFps: 24,
        expectFrames: 100,
        minDuration: 9,
      });
      assert.equal(report.passed, false);
      const text = report.errors.join('\n');
      assert.match(text, /width 720 != expected 100/);
      assert.match(text, /height 900 != expected 100/);
      assert.match(text, /fps 30 != expected 24/);
      assert.match(text, /frames 228 != expected 100/);
      assert.match(text, /duration 7.6s < min 9s/);
    });

    await t.test('missing output file fails via main exit 2', async () => {
      const io = captureIo();
      const code = await main(['/tmp/definitely-missing-video-12345.mp4'], {
        binary: 'rustren',
        ffprobe: 'ffprobe',
        runner: createFakeRunner().runner,
        stdout: io.stdout,
        stderr: io.stderr,
      });
      assert.equal(code, 2);
      assert.match(io.err, /verify-final: error:/);
      assert.match(io.err, /not found/i);
    });
  });
});

test('CLI main emits combined JSON, summary, json-out, and proper exit codes', async () => {
  await withTempVideo(async ({ dir, videoPath }) => {
    const outPath = join(dir, 'nested', 'verify.json');
    const fake = createFakeRunner();
    const io = captureIo();
    const code = await main([
      videoPath,
      '--json-out',
      outPath,
      '--expect-width',
      '720',
      '--expect-height',
      '900',
      '--expect-fps',
      '30',
      '--expect-frames',
      '228',
    ], {
      binary: 'rustren',
      ffprobe: 'ffprobe',
      runner: fake.runner,
      stdout: io.stdout,
      stderr: io.stderr,
    });

    assert.equal(code, 0);
    const report = JSON.parse(io.out);
    assert.equal(report.passed, true);
    assert.equal(readFileSync(outPath, 'utf8'), io.out);
    assert.match(io.err, /verify-final: PASS out\.mp4 720x900 30fps 7\.6s frames=228/);
    assert.match(formatVerifySummary(report), /verify-final: PASS/);

    const failIo = captureIo();
    const failFake = createFakeRunner({
      qa: defaultQa({ verdict: 'FAIL', issues: [] }),
    });
    const failCode = await main([videoPath, '--strict-warnings'], {
      binary: 'rustren',
      ffprobe: 'ffprobe',
      runner: failFake.runner,
      stdout: failIo.stdout,
      stderr: failIo.stderr,
    });
    assert.equal(failCode, 1);
    assert.equal(JSON.parse(failIo.out).passed, false);
    assert.match(failIo.err, /verify-final: FAIL/);

    const helpIo = captureIo();
    const helpCode = await main(['--help'], {
      stdout: helpIo.stdout,
      stderr: helpIo.stderr,
    });
    assert.equal(helpCode, 0);
    assert.match(helpIo.out, /--expect-width/);
    assert.match(helpIo.out, /--require-audio/);
    assert.equal(helpIo.err, '');

    const usageIo = captureIo();
    const usageCode = await main([], {
      binary: 'rustren',
      stdout: usageIo.stdout,
      stderr: usageIo.stderr,
    });
    assert.equal(usageCode, 2);
    assert.match(usageIo.err, /video path is required/);
  });
});
