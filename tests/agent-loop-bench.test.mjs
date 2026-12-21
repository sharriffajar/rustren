import test from 'node:test';
import assert from 'node:assert/strict';
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import {
  DEFAULT_BUDGETS,
  KINDS,
  PHASE_EVENTS,
  PHASE_MARKS,
  findRustrenBinary,
  main,
  parseArgs,
  parsePhaseArgs,
  readPhaseLog,
  runBenchmark,
  summarizePhaseLog,
} from '../scripts/agent-loop-bench.mjs';

const FAKE_PNG = Buffer.concat([
  Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]),
  Buffer.from('fake-png-payload'),
]);

function defaultFakeRespond(request) {
  const subcommand = request.args[0];
  if (subcommand === 'validate') {
    return {
      exitCode: 0,
      stdout: JSON.stringify({ valid: true, warning_count: 0, warnings: [] }),
      stderr: '',
    };
  }
  if (subcommand === 'layout') {
    return {
      exitCode: 0,
      stdout: JSON.stringify({
        timestamps_checked: [0.05, 0.5, 0.95],
        total_issues: 0,
        issues_by_time: [],
      }),
      stderr: '',
    };
  }
  if (subcommand === 'snapshot') {
    const outputIndex = request.args.indexOf('-o');
    const output = outputIndex >= 0 ? request.args[outputIndex + 1] : null;
    if (output) writeFileSync(join(request.cwd, output), FAKE_PNG);
    return { exitCode: 0, stdout: 'snapshot rendered', stderr: '' };
  }
  return { exitCode: 2, stdout: '', stderr: `unexpected subcommand: ${subcommand}` };
}

function createFakeHarness({ durations = 10, respond = null, onCall = null } = {}) {
  let now = 0;
  let callIndex = 0;
  const calls = [];
  const durationAt = (index, request) => {
    if (typeof durations === 'function') return durations(index, request);
    if (Array.isArray(durations)) {
      return durations[index] ?? durations[durations.length - 1] ?? 0;
    }
    return durations;
  };
  const runner = async (request) => {
    const index = callIndex++;
    calls.push({ ...request, args: [...request.args] });
    now += durationAt(index, request);
    if (onCall) await onCall(request, index);
    if (respond) {
      const custom = await respond(request, index);
      if (custom !== undefined) return custom;
    }
    return defaultFakeRespond(request);
  };
  return {
    calls,
    clock: () => now,
    getNow: () => now,
    runner,
  };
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

test('brief and detailed scenarios exercise expected lightweight CLI steps', async () => {
  const scenes = [];
  const harness = createFakeHarness({
    durations: 10,
    onCall: (request) => {
      scenes.push(readFileSync(join(request.cwd, 'scene.json'), 'utf8'));
    },
  });
  const report = await runBenchmark({
    binary: 'rustren',
    scenarios: ['brief', 'detailed'],
    runs: 1,
    runner: harness.runner,
    clock: harness.clock,
  });

  assert.equal(report.passed, true);
  assert.equal(report.runs.length, 2);
  const [brief, detailed] = report.runs;
  assert.equal(brief.run_id, 'brief-1');
  assert.equal(brief.kind, 'brief');
  assert.equal(detailed.run_id, 'detailed-1');
  assert.equal(detailed.kind, 'detailed');
  assert.deepEqual(brief.steps.map((step) => step.name), ['validate', 'layout']);
  assert.deepEqual(
    detailed.steps.map((step) => step.name),
    ['validate', 'layout', 'snapshot', 'snapshot'],
  );

  assert.equal(harness.calls.length, 6);
  const briefCalls = harness.calls.slice(0, 2);
  const detailedCalls = harness.calls.slice(2);
  assert.equal(briefCalls[0].kind, 'brief');
  assert.equal(detailedCalls[0].kind, 'detailed');
  assert.equal(briefCalls[0].timeoutMs, DEFAULT_BUDGETS.brief);
  assert.equal(detailedCalls[0].timeoutMs, DEFAULT_BUDGETS.detailed);
  for (const call of harness.calls) {
    assert.equal(call.command, 'rustren');
    assert.equal(call.env.NO_COLOR, '1');
    assert.equal(call.env.RUSTREN_NO_SKILLS, '1');
    assert.equal(call.env.RUSTREN_NO_UPDATE_CHECK, '1');
    assert.ok(!call.args.includes('render'), 'benchmark must never run a full render');
  }
  assert.deepEqual(briefCalls[0].args, ['validate', 'scene.json', '--error-format', 'json']);
  assert.deepEqual(briefCalls[1].args, [
    'layout',
    'scene.json',
    '--samples',
    '3',
    '--diagnose',
    '--issues-only',
  ]);
  assert.deepEqual(detailedCalls[1].args, [
    'layout',
    'scene.json',
    '--samples',
    '5',
    '--diagnose',
    '--issues-only',
  ]);
  assert.deepEqual(detailedCalls[2].args, [
    'snapshot',
    'scene.json',
    '-t',
    '0.25',
    '-o',
    'frame_a.png',
    '--cache-dir',
    '.rustren_cache',
  ]);
  assert.deepEqual(detailedCalls[3].args, [
    'snapshot',
    'scene.json',
    '-t',
    '0.75',
    '-o',
    'frame_b.png',
    '--cache-dir',
    '.rustren_cache',
  ]);

  const parsedScene = JSON.parse(scenes[0]);
  assert.equal(parsedScene.schema_version, '1.2');
  assert.ok(parsedScene.canvas.width <= 480);
  assert.ok(parsedScene.canvas.height <= 270);
  assert.ok(Array.isArray(parsedScene.layers) && parsedScene.layers.length > 0);

  const workDirs = new Set(harness.calls.map((call) => call.cwd));
  assert.equal(workDirs.size, 2);
  for (const workDir of workDirs) assert.equal(existsSync(workDir), false);
});

test('report has stable deterministic JSON shape and aggregate scoring', async () => {
  const runOnce = async () => {
    const harness = createFakeHarness({ durations: 10 });
    const report = await runBenchmark({
      binary: 'rustren',
      scenarios: ['brief', 'detailed'],
      runs: 2,
      budgets: { brief: 500, detailed: 1000 },
      runner: harness.runner,
      clock: harness.clock,
    });
    return report;
  };

  const first = await runOnce();
  const second = await runOnce();
  assert.equal(JSON.stringify(first), JSON.stringify(second));
  assert.doesNotMatch(JSON.stringify(first), /rustren-agent-loop-bench-/);

  assert.deepEqual(Object.keys(first).sort(), [
    'binary',
    'budgets',
    'passed',
    'runs',
    'schema_version',
    'summary',
  ]);
  assert.equal(first.schema_version, '1.0');
  assert.equal(first.binary, 'rustren');
  assert.deepEqual(first.budgets, { brief: 500, detailed: 1000 });
  assert.equal(first.passed, true);
  assert.deepEqual(
    first.runs.map((run) => run.run_id),
    ['brief-1', 'brief-2', 'detailed-1', 'detailed-2'],
  );
  assert.deepEqual(
    first.runs.map((run) => run.kind),
    ['brief', 'brief', 'detailed', 'detailed'],
  );

  for (const run of first.runs) {
    assert.deepEqual(Object.keys(run).sort(), [
      'budget_ms',
      'correctness',
      'elapsed_ms',
      'kind',
      'passed',
      'run_id',
      'steps',
      'within_budget',
    ]);
    assert.equal(run.correctness, 'pass');
    assert.equal(run.within_budget, true);
    assert.equal(run.passed, true);
    assert.equal(run.elapsed_ms, run.kind === 'brief' ? 20 : 40);
    assert.equal(run.budget_ms, first.budgets[run.kind]);
    for (const step of run.steps) {
      assert.deepEqual(Object.keys(step).sort(), [
        'command',
        'elapsed_ms',
        'exit_code',
        'name',
        'ok',
      ]);
      assert.equal(typeof step.command, 'string');
      assert.equal(step.exit_code, 0);
      assert.equal(step.elapsed_ms, 10);
      assert.equal(step.ok, true);
    }
  }

  assert.deepEqual(Object.keys(first.summary).sort(), [
    'correctness_passed',
    'failed',
    'passed',
    'total_elapsed_ms',
    'total_runs',
    'within_budget',
  ]);
  assert.deepEqual(first.summary, {
    correctness_passed: 4,
    failed: 0,
    passed: 4,
    total_elapsed_ms: 120,
    total_runs: 4,
    within_budget: 4,
  });
});

test('budget boundary is inclusive and over-budget runs fail overall', async () => {
  const cases = [
    { durations: [40, 60], budget: 100, within: true, passed: true },
    { durations: [40, 61], budget: 100, within: false, passed: false },
  ];
  for (const scenario of cases) {
    const harness = createFakeHarness({ durations: scenario.durations });
    const report = await runBenchmark({
      binary: 'rustren',
      scenarios: ['brief'],
      runs: 1,
      budgets: { brief: scenario.budget },
      runner: harness.runner,
      clock: harness.clock,
    });
    const run = report.runs[0];
    assert.equal(run.elapsed_ms, scenario.durations[0] + scenario.durations[1]);
    assert.equal(run.correctness, 'pass');
    assert.equal(run.budget_ms, scenario.budget);
    assert.equal(run.within_budget, scenario.within);
    assert.equal(run.passed, scenario.passed);
    assert.equal(report.passed, scenario.passed);
    assert.equal(report.summary.within_budget, scenario.within ? 1 : 0);
    assert.equal(report.summary.passed, scenario.passed ? 1 : 0);
    assert.equal(report.summary.failed, scenario.passed ? 0 : 1);
  }
});

test('nonzero exit propagates to run/report and stops remaining steps', async () => {
  const harness = createFakeHarness({
    durations: 10,
    respond: (request) => {
      if (request.args[0] === 'validate') {
        return { exitCode: 7, stdout: '', stderr: 'bad scene' };
      }
      return undefined;
    },
  });
  const report = await runBenchmark({
    binary: 'rustren',
    scenarios: ['brief'],
    runs: 1,
    runner: harness.runner,
    clock: harness.clock,
  });

  assert.equal(harness.calls.length, 1, 'fail fast skips later steps');
  const run = report.runs[0];
  assert.equal(run.correctness, 'fail');
  assert.equal(run.within_budget, true);
  assert.equal(run.passed, false);
  assert.equal(report.passed, false);
  assert.equal(run.steps.length, 1);
  assert.equal(run.steps[0].name, 'validate');
  assert.equal(run.steps[0].ok, false);
  assert.equal(run.steps[0].exit_code, 7);
  assert.match(run.steps[0].error, /exited with code 7/);
  assert.match(run.steps[0].error, /bad scene/);
  assert.match(run.error, /validate/);
  assert.equal(report.summary.passed, 0);
  assert.equal(report.summary.failed, 1);
});

test('runner exceptions and timeouts fail gracefully', async (t) => {
  await t.test('runner exception', async () => {
    const harness = createFakeHarness({
      durations: 10,
      respond: () => {
        throw new Error('spawn ENOENT');
      },
    });
    const report = await runBenchmark({
      binary: 'rustren',
      scenarios: ['brief'],
      runs: 1,
      runner: harness.runner,
      clock: harness.clock,
    });
    const run = report.runs[0];
    assert.equal(report.passed, false);
    assert.equal(run.correctness, 'fail');
    assert.equal(run.passed, false);
    assert.equal(run.steps[0].exit_code, null);
    assert.match(run.steps[0].error, /spawn ENOENT/);
  });

  await t.test('runner timeout', async () => {
    const harness = createFakeHarness({
      durations: 10,
      respond: () => ({ exitCode: null, stdout: '', stderr: '', timedOut: true }),
    });
    const report = await runBenchmark({
      binary: 'rustren',
      scenarios: ['brief'],
      runs: 1,
      budgets: { brief: 123 },
      runner: harness.runner,
      clock: harness.clock,
    });
    const run = report.runs[0];
    assert.equal(report.passed, false);
    assert.equal(run.correctness, 'fail');
    assert.match(run.steps[0].error, /timed out/);
  });
});

test('semantic verification failures propagate as correctness failures', async (t) => {
  await t.test('validate valid=false', async () => {
    const harness = createFakeHarness({
      durations: 10,
      respond: (request) =>
        request.args[0] === 'validate'
          ? {
              exitCode: 0,
              stdout: JSON.stringify({ valid: false, warning_count: 0, warnings: [] }),
              stderr: '',
            }
          : undefined,
    });
    const report = await runBenchmark({
      binary: 'rustren',
      scenarios: ['brief'],
      runs: 1,
      runner: harness.runner,
      clock: harness.clock,
    });
    assert.equal(report.passed, false);
    const step = report.runs[0].steps[0];
    assert.equal(step.ok, false);
    assert.match(step.error, /valid=false/);
    assert.equal(report.runs[0].correctness, 'fail');
  });

  await t.test('layout reports issues', async () => {
    const harness = createFakeHarness({
      durations: 10,
      respond: (request) =>
        request.args[0] === 'layout'
          ? {
              exitCode: 0,
              stdout: JSON.stringify({
                timestamps_checked: [0.05, 0.5],
                total_issues: 2,
                issues_by_time: [{ t: 0.5, issues: ['overlap'] }],
              }),
              stderr: '',
            }
          : undefined,
    });
    const report = await runBenchmark({
      binary: 'rustren',
      scenarios: ['brief'],
      runs: 1,
      runner: harness.runner,
      clock: harness.clock,
    });
    assert.equal(harness.calls.length, 2);
    assert.equal(report.passed, false);
    const step = report.runs[0].steps[1];
    assert.equal(step.name, 'layout');
    assert.equal(step.ok, false);
    assert.match(step.error, /layout reported 2 issue/);
    assert.equal(report.runs[0].correctness, 'fail');
  });

  await t.test('snapshot exits 0 without output file', async () => {
    const harness = createFakeHarness({
      durations: 10,
      respond: (request) =>
        request.args[0] === 'snapshot'
          ? { exitCode: 0, stdout: 'claimed success', stderr: '' }
          : undefined,
    });
    const report = await runBenchmark({
      binary: 'rustren',
      scenarios: ['detailed'],
      runs: 1,
      runner: harness.runner,
      clock: harness.clock,
    });
    assert.equal(harness.calls.length, 3);
    const run = report.runs[0];
    assert.equal(report.passed, false);
    assert.equal(run.correctness, 'fail');
    assert.equal(run.steps.length, 3);
    assert.equal(run.steps[2].name, 'snapshot');
    assert.equal(run.steps[2].ok, false);
    assert.match(run.steps[2].error, /snapshot output missing/);
  });

  await t.test('snapshot writes non-PNG bytes', async () => {
    const harness = createFakeHarness({
      durations: 10,
      respond: (request) => {
        if (request.args[0] !== 'snapshot') return undefined;
        const outputIndex = request.args.indexOf('-o');
        const output = request.args[outputIndex + 1];
        writeFileSync(join(request.cwd, output), 'not a png');
        return { exitCode: 0, stdout: '', stderr: '' };
      },
    });
    const report = await runBenchmark({
      binary: 'rustren',
      scenarios: ['detailed'],
      runs: 1,
      runner: harness.runner,
      clock: harness.clock,
    });
    assert.equal(report.passed, false);
    assert.match(report.runs[0].steps[2].error, /not a PNG/);
  });
});

test('parseArgs handles defaults, selections, budgets, and output flags', () => {
  assert.deepEqual(KINDS, ['brief', 'detailed']);
  assert.deepEqual(parseArgs([]), {
    binary: null,
    budgets: { ...DEFAULT_BUDGETS },
    help: false,
    jsonOut: null,
    runs: 1,
    scenarios: ['brief', 'detailed'],
  });

  const parsed = parseArgs([
    '--scenario',
    'detailed,brief',
    '--runs',
    '3',
    '--budget-brief',
    '1200',
    '--budget-detailed',
    '3400',
    '--budget',
    'brief=900',
    '--json-out',
    'out.json',
    '--bin',
    '/tmp/rustren',
  ]);
  assert.deepEqual(parsed.scenarios, ['brief', 'detailed']);
  assert.equal(parsed.runs, 3);
  assert.deepEqual(parsed.budgets, { brief: 900, detailed: 3400 });
  assert.equal(parsed.jsonOut, 'out.json');
  assert.equal(parsed.binary, '/tmp/rustren');

  const alias = parseArgs([
    '--scenarios',
    'all',
    '--out',
    'report.json',
    '--budget=detailed=42',
  ]);
  assert.deepEqual(alias.scenarios, ['brief', 'detailed']);
  assert.equal(alias.jsonOut, 'report.json');
  assert.deepEqual(alias.budgets, { ...DEFAULT_BUDGETS, detailed: 42 });

  assert.deepEqual(parseArgs(['--scenario', 'brief']).scenarios, ['brief']);
  assert.equal(parseArgs(['--help']).help, true);

  assert.throws(() => parseArgs(['--scenario', 'nope']), /unknown scenario/i);
  assert.throws(() => parseArgs(['--runs', '0']), /positive integer/i);
  assert.throws(() => parseArgs(['--runs', '1.5']), /positive integer/i);
  assert.throws(() => parseArgs(['--budget-brief', '-1']), /non-negative/i);
  assert.throws(() => parseArgs(['--budget', 'brief=abc']), /budget/i);
  assert.throws(() => parseArgs(['--budget', 'nope=10']), /unknown scenario/i);
  assert.throws(() => parseArgs(['--bogus']), /unknown option/i);
  assert.throws(() => parseArgs(['positional']), /unexpected argument/i);
  assert.throws(() => parseArgs(['--runs']), /requires a value/i);
});

test('CLI main emits JSON stdout, summary stderr, and writes json-out', async () => {
  const dir = mkdtempSync(join(tmpdir(), 'agent-loop-bench-cli-'));
  try {
    const outPath = join(dir, 'nested', 'report.json');
    const harness = createFakeHarness({ durations: 10 });
    const io = captureIo();
    const code = await main(
      [
        '--scenario',
        'brief',
        '--runs',
        '2',
        '--budget-brief',
        '250',
        '--json-out',
        outPath,
      ],
      {
        binary: 'rustren',
        runner: harness.runner,
        clock: harness.clock,
        stdout: io.stdout,
        stderr: io.stderr,
      },
    );

    assert.equal(code, 0);
    const report = JSON.parse(io.out);
    assert.equal(report.passed, true);
    assert.deepEqual(
      report.runs.map((run) => run.run_id),
      ['brief-1', 'brief-2'],
    );
    assert.equal(report.runs[0].budget_ms, 250);
    assert.equal(report.budgets.detailed, DEFAULT_BUDGETS.detailed);
    assert.equal(readFileSync(outPath, 'utf8'), io.out);
    assert.match(io.err, /agent-loop-bench: PASS 2\/2 runs/);
    assert.match(io.err, /brief-1/);
    assert.match(io.err, /kind=brief/);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test('CLI main returns 1 for budget failures, 2 for usage errors, and 0 for help', async () => {
  const failing = createFakeHarness({ durations: 10 });
  const failIo = captureIo();
  const failCode = await main(['--scenario', 'detailed', '--budget', 'detailed=35'], {
    binary: 'rustren',
    runner: failing.runner,
    clock: failing.clock,
    stdout: failIo.stdout,
    stderr: failIo.stderr,
  });
  assert.equal(failCode, 1);
  const failedReport = JSON.parse(failIo.out);
  assert.equal(failedReport.passed, false);
  assert.equal(failedReport.runs[0].correctness, 'pass');
  assert.equal(failedReport.runs[0].within_budget, false);
  assert.equal(failedReport.runs[0].elapsed_ms, 40);
  assert.equal(failedReport.runs[0].budget_ms, 35);
  assert.match(failIo.err, /agent-loop-bench: FAIL/);

  const helpIo = captureIo();
  const helpCode = await main(['--help'], {
    stdout: helpIo.stdout,
    stderr: helpIo.stderr,
  });
  assert.equal(helpCode, 0);
  assert.match(helpIo.out, /--scenario/);
  assert.match(helpIo.out, /--runs/);
  assert.match(helpIo.out, /--budget-brief/);
  assert.match(helpIo.out, /--json-out/);
  assert.match(helpIo.out, /--phase-log/);
  assert.match(helpIo.out, /--phase-start/);
  assert.equal(helpIo.err, '');

  const errorIo = captureIo();
  const errorCode = await main(['--runs', '0'], {
    binary: 'rustren',
    runner: createFakeHarness().runner,
    stdout: errorIo.stdout,
    stderr: errorIo.stderr,
  });
  assert.equal(errorCode, 2);
  assert.equal(errorIo.out, '');
  assert.match(errorIo.err, /agent-loop-bench: error:/);
  assert.match(errorIo.err, /positive integer/);
});

test('phase CLI records automatic timestamps for every canonical phase', async () => {
  const dir = mkdtempSync(join(tmpdir(), 'agent-phase-cli-'));
  const logPath = join(dir, 'nested', 'phases.jsonl');
  try {
    const times = [1000, 1600, 2300, 3000, 4000, 4500, 6200];
    let timeIndex = 0;
    const clock = () => times[timeIndex++];
    const commands = [
      ['--phase-log', logPath, '--phase-start'],
      ['--phase-log', logPath, '--phase-mark', 'first_asset'],
      ['--phase-log', logPath, '--phase-mark', 'snapshot'],
      ['--phase-log', logPath, '--phase-mark', 'draft'],
      ['--phase-log', logPath, '--phase-mark', 'final'],
      ['--phase-log', logPath, '--phase-mark', 'qa'],
      ['--phase-log', logPath, '--phase-end'],
    ];
    const io = captureIo();
    for (const args of commands) {
      const code = await main(args, {
        clock,
        stdout: io.stdout,
        stderr: io.stderr,
      });
      assert.equal(code, 0);
    }

    const events = readPhaseLog(logPath);
    assert.deepEqual(events.map((event) => event.phase), [...PHASE_EVENTS]);
    assert.deepEqual(events.map((event) => event.elapsed_ms), [0, 600, 1300, 2000, 3000, 3500, 5200]);

    const summary = JSON.parse(io.out);
    assert.equal(summary.schema_version, '1.0');
    assert.equal(summary.total_ms, 5200);
    assert.equal(summary.completed, true);
    assert.deepEqual(summary.missing_phases, []);
    assert.deepEqual(summary.phases.map((phase) => phase.phase), [...PHASE_EVENTS]);
    assert.deepEqual(summary.phases.map((phase) => phase.delta_ms), [0, 600, 700, 700, 1000, 500, 1700]);
    assert.deepEqual(summary.phases.map((phase) => phase.elapsed_ms), [0, 600, 1300, 2000, 3000, 3500, 5200]);
    assert.equal(summary.phases[0].pct, 0);
    assert.equal(summary.phases.at(-1).pct, 32.69);
    const pctTotal = summary.phases.reduce((total, phase) => total + phase.pct, 0);
    assert.ok(pctTotal >= 99.9 && pctTotal <= 100.1);
    assert.match(io.err, /agent-loop-bench phases: total_ms=5200 completed=true missing=none/);

    const summaryIo = captureIo();
    const summaryCode = await main(['--phase-log', logPath, '--phase-summary'], {
      stdout: summaryIo.stdout,
      stderr: summaryIo.stderr,
    });
    assert.equal(summaryCode, 0);
    assert.deepEqual(JSON.parse(summaryIo.out), summary);
    assert.match(summaryIo.err, /first_asset elapsed=600ms delta=600ms/);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test('phase CLI validates actions, marks, start ordering, and missing phases', async () => {
  const dir = mkdtempSync(join(tmpdir(), 'agent-phase-errors-'));
  const logPath = join(dir, 'phases.jsonl');
  try {
    assert.deepEqual(PHASE_MARKS, ['first_asset', 'snapshot', 'draft', 'final', 'qa']);
    assert.deepEqual(parsePhaseArgs(['--phase-log', 'run.jsonl', '--phase-mark=snapshot']), {
      help: false,
      log: 'run.jsonl',
      action: 'mark',
      phase: 'snapshot',
    });
    assert.equal(parsePhaseArgs(['--help']).help, true);
    assert.throws(() => parsePhaseArgs([]), /exactly one phase action/i);
    assert.throws(
      () => parsePhaseArgs(['--phase-log', 'run.jsonl', '--phase-start', '--phase-end']),
      /exactly one phase action/i,
    );
    assert.throws(
      () => parsePhaseArgs(['--phase-start']),
      /--phase-log <path> is required/i,
    );
    assert.throws(
      () => parsePhaseArgs(['--phase-log', 'run.jsonl', '--phase-mark', 'unknown']),
      /unknown phase mark/i,
    );
    assert.throws(
      () => parsePhaseArgs(['--phase-log', 'run.jsonl', '--phase-start=1']),
      /does not take a value/i,
    );
    assert.throws(() => parsePhaseArgs(['--phase-log', 'run.jsonl', 'extra']), /unexpected/i);

    const missingIo = captureIo();
    const missingStartCode = await main(['--phase-log', logPath, '--phase-mark', 'draft'], {
      stdout: missingIo.stdout,
      stderr: missingIo.stderr,
    });
    assert.equal(missingStartCode, 2);
    assert.match(missingIo.err, /cannot read phase log|no start event/i);

    writeFileSync(logPath, `${JSON.stringify({ phase: 'draft', at_ms: 5, elapsed_ms: 0 })}\n`);
    const badStartIo = captureIo();
    const badStartCode = await main(['--phase-log', logPath, '--phase-mark', 'snapshot'], {
      stdout: badStartIo.stdout,
      stderr: badStartIo.stderr,
    });
    assert.equal(badStartCode, 2);
    assert.match(badStartIo.err, /no start event/i);

    let now = 100;
    const clock = () => {
      now += 100;
      return now;
    };
    const startIo = captureIo();
    assert.equal(
      await main(['--phase-log', logPath, '--phase-start'], {
        clock,
        stdout: startIo.stdout,
        stderr: startIo.stderr,
      }),
      0,
    );
    assert.equal(readPhaseLog(logPath).length, 1);
    assert.equal(
      await main(['--phase-log', logPath, '--phase-start'], {
        clock,
        stdout: startIo.stdout,
        stderr: startIo.stderr,
      }),
      0,
    );
    assert.equal(readPhaseLog(logPath).length, 1, 'phase-start resets the log');

    const preEnd = summarizePhaseLog(readPhaseLog(logPath));
    assert.equal(preEnd.completed, false);
    assert.deepEqual(preEnd.missing_phases, ['first_asset', 'snapshot', 'draft', 'final', 'qa', 'end']);

    assert.equal(
      await main(['--phase-log', logPath, '--phase-mark', 'snapshot'], {
        clock,
        stdout: startIo.stdout,
        stderr: startIo.stderr,
      }),
      0,
    );
    assert.equal(
      await main(['--phase-log', logPath, '--phase-end'], {
        clock,
        stdout: startIo.stdout,
        stderr: startIo.stderr,
      }),
      0,
    );
    const endedIo = captureIo();
    const endedCode = await main(['--phase-log', logPath, '--phase-mark', 'draft'], {
      clock,
      stdout: endedIo.stdout,
      stderr: endedIo.stderr,
    });
    assert.equal(endedCode, 2);
    assert.match(endedIo.err, /already ended/i);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test('findRustrenBinary fails clearly for an invalid explicit binary', () => {
  const missing = join(tmpdir(), `missing-rustren-binary-${process.pid}`);
  assert.equal(existsSync(missing), false);
  assert.throws(
    () => findRustrenBinary({ explicit: missing }),
    /not found or not executable/i,
  );
});

test('opt-in unified scenario runs one gate subprocess with two valid PNG snapshots', async () => {
  assert.deepEqual(KINDS, ['brief', 'detailed']);
  assert.deepEqual(parseArgs(['--scenario', 'all']).scenarios, ['brief', 'detailed']);
  assert.deepEqual(parseArgs(['--scenario', 'detailed,unified']).scenarios, ['detailed', 'unified']);
  const harness = createFakeHarness({
    durations: 25,
    respond: (request) => {
      if (request.args[0] !== 'gate') return undefined;
      mkdirSync(join(request.cwd, 'preview'), { recursive: true });
      writeFileSync(join(request.cwd, 'preview', 'frame_00_0.25s.png'), FAKE_PNG);
      writeFileSync(join(request.cwd, 'preview', 'frame_01_0.75s.png'), FAKE_PNG);
      return {
        exitCode: 0,
        stdout: JSON.stringify({
          ok: true,
          snapshots: ['preview/frame_00_0.25s.png', 'preview/frame_01_0.75s.png'],
        }),
        stderr: '',
      };
    },
  });
  const report = await runBenchmark({
    binary: 'rustren',
    scenarios: ['unified'],
    runs: 1,
    runner: harness.runner,
    clock: harness.clock,
  });
  assert.equal(report.passed, true);
  assert.equal(harness.calls.length, 1);
  const run = report.runs[0];
  assert.equal(run.run_id, 'unified-1');
  assert.equal(run.kind, 'unified');
  assert.equal(run.elapsed_ms, 25);
  assert.equal(run.budget_ms, 5000);
  assert.equal(report.budgets.unified, 5000);
  assert.deepEqual(run.steps.map((step) => step.name), ['gate']);
  assert.deepEqual(harness.calls[0].args, [
    'gate',
    'scene.json',
    '--allow-warnings',
    '--t',
    '0.25,0.75',
    '--save-snapshots',
    'preview',
    '--error-format',
    'json',
  ]);
});

test('unified scenario fails when a gate snapshot is not a valid PNG', async () => {
  const harness = createFakeHarness({
    durations: 25,
    respond: (request) => {
      if (request.args[0] !== 'gate') return undefined;
      mkdirSync(join(request.cwd, 'preview'), { recursive: true });
      writeFileSync(join(request.cwd, 'preview', 'frame_00_0.25s.png'), FAKE_PNG);
      writeFileSync(join(request.cwd, 'preview', 'frame_01_0.75s.png'), 'not a png');
      return {
        exitCode: 0,
        stdout: JSON.stringify({
          ok: true,
          snapshots: ['preview/frame_00_0.25s.png', 'preview/frame_01_0.75s.png'],
        }),
        stderr: '',
      };
    },
  });
  const report = await runBenchmark({
    binary: 'rustren',
    scenarios: ['unified'],
    runs: 1,
    runner: harness.runner,
    clock: harness.clock,
  });
  assert.equal(report.passed, false);
  assert.match(report.runs[0].steps[0].error, /not a PNG/);
});
