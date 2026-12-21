#!/usr/bin/env node
import { spawn } from 'node:child_process';
import {
  accessSync,
  appendFileSync,
  constants,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  statSync,
  writeFileSync,
} from 'node:fs';
import { tmpdir } from 'node:os';
import {
  delimiter,
  dirname,
  isAbsolute,
  join,
  resolve,
} from 'node:path';
import { fileURLToPath } from 'node:url';
import { performance } from 'node:perf_hooks';

export const KINDS = Object.freeze(['brief', 'detailed']);
export const OPT_IN_SCENARIOS = Object.freeze(['unified']);
export const UNIFIED_DEFAULT_BUDGET_MS = 5000;
const ALL_SCENARIOS = Object.freeze([...KINDS, ...OPT_IN_SCENARIOS]);
// Warm local debug baseline is ~50ms (brief) and ~120ms (detailed). Defaults
// leave ~25-40x headroom for loaded CI runners. A true cold start (empty page
// cache) can exceed the brief budget on the first process spawn; runBenchmark
// issues one untimed warm-up spawn before measured runs when using the real
// process runner.
export const DEFAULT_BUDGETS = Object.freeze({ brief: 2000, detailed: 5000 });
export const REPORT_SCHEMA_VERSION = '1.0';
export const PHASE_SCHEMA_VERSION = '1.0';
export const PHASE_EVENTS = Object.freeze([
  'start',
  'first_asset',
  'snapshot',
  'draft',
  'final',
  'qa',
  'end',
]);
export const PHASE_MARKS = Object.freeze([
  'first_asset',
  'snapshot',
  'draft',
  'final',
  'qa',
]);

const PNG_SIGNATURE = Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]);
const SCRIPT_REPO_ROOT = resolve(dirname(fileURLToPath(import.meta.url)), '..');

// Small, deterministic scene shared by both scenario classes. It stays tiny and
// local so validate/layout/snapshot run headless without fonts, network, GPU,
// or production-quality render settings.
const SCENE_FIXTURE = {
  schema_version: '1.2',
  canvas: {
    width: 320,
    height: 180,
    fps: 30,
    duration_secs: 1.0,
    background: '#0B1220',
  },
  layers: [
    {
      type: 'rect',
      name: 'bg_panel',
      x: 16,
      y: 16,
      width: 288,
      height: 148,
      color: '#111827',
      radius: 12,
    },
    {
      type: 'text',
      name: 'headline',
      x: 32,
      y: 64,
      content: 'Bench loop',
      font_size: 28,
      color: '#F8FAFC',
    },
    {
      type: 'rect',
      name: 'accent',
      x: 32,
      y: 112,
      width: 96,
      height: 8,
      color: '#22D3EE',
    },
  ],
};

const PHASE_USAGE = `Phase timestamps (automatic JSONL, same harness):
  node scripts/agent-loop-bench.mjs --phase-log <path> --phase-start
  node scripts/agent-loop-bench.mjs --phase-log <path> --phase-mark <first_asset|snapshot|draft|final|qa>
  node scripts/agent-loop-bench.mjs --phase-log <path> --phase-end
  node scripts/agent-loop-bench.mjs --phase-log <path> --phase-summary
  --phase-end and --phase-summary print per-phase elapsed/delta/percent JSON.
`;

const USAGE = `Usage: node scripts/agent-loop-bench.mjs [options]

Scenarios:
  brief     validate + layout (short workflow)
  detailed  validate + layout + two 320x180 snapshots (multi-step workflow)
  unified   opt-in single rustren gate subprocess with two saved PNG probes

Options:
  --scenario <list>        Comma-separated or repeatable: brief, detailed, unified, all (default: all; all = brief+detailed)
  --runs <n>               Runs per scenario (default: 1)
  --budget <kind=ms>       Override a scenario budget; repeatable (e.g. brief=5000)
  --budget-brief <ms>      Override brief budget (default: ${DEFAULT_BUDGETS.brief})
  --budget-detailed <ms>   Override detailed budget (default: ${DEFAULT_BUDGETS.detailed})
  --budget-unified <ms>    Override unified budget (default: ${UNIFIED_DEFAULT_BUDGET_MS})
  --json-out <path>        Also write the JSON report to <path> (aliases: --out, -o)
  --bin <path>             Rustren binary (default: $RUSTREN_BIN, target/debug, target/release, PATH)
  -h, --help               Show this help

${PHASE_USAGE}
Output: compact JSON on stdout and a compact human summary on stderr.
Exit 0 when every run is correct and within budget; 1 on run failure; 2 on usage/IO error.
`;

function roundMs(value) {
  return Math.round(value * 1000) / 1000;
}

function firstLine(text) {
  return String(text ?? '')
    .trim()
    .split(/\r?\n/)[0]
    .slice(0, 200);
}

function quoteArg(arg) {
  return /^[A-Za-z0-9_./:=+,@%-]+$/.test(arg)
    ? arg
    : `"${String(arg).replace(/\\/g, '\\\\').replace(/"/g, '\\"')}"`;
}

function formatCommand(argv) {
  return argv.map(quoteArg).join(' ');
}

function parseJsonStdout(result, stepName) {
  try {
    return JSON.parse(result.stdout.trim());
  } catch (error) {
    throw new Error(`${stepName} output is not valid JSON: ${error.message}`);
  }
}

function verifyValidate({ result }) {
  const payload = parseJsonStdout(result, 'validate');
  if (!payload || typeof payload !== 'object' || Array.isArray(payload)) {
    throw new Error('validate output is not a JSON object');
  }
  if (payload.valid !== true) {
    throw new Error(`validate reported valid=${JSON.stringify(payload.valid)}`);
  }
  const warningCount = typeof payload.warning_count === 'number'
    ? payload.warning_count
    : Array.isArray(payload.warnings)
      ? payload.warnings.length
      : 0;
  if (warningCount !== 0) {
    throw new Error(`validate reported ${warningCount} warning(s)`);
  }
}

function verifyLayout({ result }) {
  const payload = parseJsonStdout(result, 'layout');
  if (!payload || typeof payload !== 'object' || Array.isArray(payload)) {
    throw new Error('layout output is not a JSON object');
  }
  if (!Array.isArray(payload.timestamps_checked)) {
    throw new Error('layout output missing timestamps_checked');
  }
  if (!Array.isArray(payload.issues_by_time)) {
    throw new Error('layout output missing issues_by_time');
  }
  if (typeof payload.total_issues !== 'number') {
    throw new Error('layout output missing total_issues');
  }
  if (payload.total_issues !== 0) {
    throw new Error(`layout reported ${payload.total_issues} issue(s)`);
  }
}

function verifyUnifiedGate({ result, workDir }) {
  const payload = parseJsonStdout(result, 'gate');
  if (!payload || typeof payload !== 'object' || Array.isArray(payload)) {
    throw new Error('gate output is not a JSON object');
  }
  if (payload.ok !== true) {
    throw new Error(`gate reported ok=${JSON.stringify(payload.ok)}`);
  }
  if (!Array.isArray(payload.snapshots)) {
    throw new Error('gate output missing snapshots array');
  }
  if (payload.snapshots.length !== 2) {
    throw new Error(`gate reported ${payload.snapshots.length} snapshot(s), expected 2`);
  }
  for (const snapshot of payload.snapshots) {
    if (typeof snapshot !== 'string' || snapshot.trim() === '') {
      throw new Error('gate snapshot path must be a non-empty string');
    }
    const fullPath = isAbsolute(snapshot) ? snapshot : join(workDir, snapshot);
    let bytes;
    try {
      bytes = readFileSync(fullPath);
    } catch {
      throw new Error(`gate snapshot missing: ${snapshot}`);
    }
    if (
      bytes.length < PNG_SIGNATURE.length
      || !bytes.subarray(0, PNG_SIGNATURE.length).equals(PNG_SIGNATURE)
    ) {
      throw new Error(`gate snapshot is not a PNG: ${snapshot}`);
    }
  }
}

function verifySnapshot(fileName) {
  return ({ workDir }) => {
    let bytes;
    try {
      bytes = readFileSync(join(workDir, fileName));
    } catch {
      throw new Error(`snapshot output missing: ${fileName}`);
    }
    if (
      bytes.length < PNG_SIGNATURE.length
      || !bytes.subarray(0, PNG_SIGNATURE.length).equals(PNG_SIGNATURE)
    ) {
      throw new Error(`snapshot output is not a PNG: ${fileName}`);
    }
  };
}

function buildScenarioSteps(kind) {
  const validateStep = {
    name: 'validate',
    args: ['validate', 'scene.json', '--error-format', 'json'],
    verify: verifyValidate,
  };
  if (kind === 'brief') {
    return [
      validateStep,
      {
        name: 'layout',
        args: ['layout', 'scene.json', '--samples', '3', '--diagnose', '--issues-only'],
        verify: verifyLayout,
      },
    ];
  }
  if (kind === 'detailed') {
    return [
      validateStep,
      {
        name: 'layout',
        args: ['layout', 'scene.json', '--samples', '5', '--diagnose', '--issues-only'],
        verify: verifyLayout,
      },
      {
        name: 'snapshot',
        args: [
          'snapshot',
          'scene.json',
          '-t',
          '0.25',
          '-o',
          'frame_a.png',
          '--cache-dir',
          '.rustren_cache',
        ],
        verify: verifySnapshot('frame_a.png'),
      },
      {
        name: 'snapshot',
        args: [
          'snapshot',
          'scene.json',
          '-t',
          '0.75',
          '-o',
          'frame_b.png',
          '--cache-dir',
          '.rustren_cache',
        ],
        verify: verifySnapshot('frame_b.png'),
      },
    ];
  }
  if (kind === 'unified') {
    return [
      {
        name: 'gate',
        args: [
          'gate',
          'scene.json',
          '--allow-warnings',
          '--t',
          '0.25,0.75',
          '--save-snapshots',
          'preview',
          '--error-format',
          'json',
        ],
        verify: verifyUnifiedGate,
      },
    ];
  }
  throw new Error(`unknown scenario "${kind}" (expected brief, detailed, or unified)`);
}

function normalizeScenarios(input) {
  const rawList = input === undefined || input === null
    ? [...KINDS]
    : Array.isArray(input)
      ? input
      : [input];
  if (rawList.length === 0) throw new Error('at least one scenario is required');
  const selected = new Set();
  for (const item of rawList) {
    for (const part of String(item).split(',')) {
      const name = part.trim().toLowerCase();
      if (!name) throw new Error('unknown scenario "" (expected brief, detailed, unified, or all)');
      if (name === 'all') {
        for (const kind of KINDS) selected.add(kind);
      } else if (ALL_SCENARIOS.includes(name)) {
        selected.add(name);
      } else {
        throw new Error(`unknown scenario "${part.trim()}" (expected brief, detailed, unified, or all)`);
      }
    }
  }
  return ALL_SCENARIOS.filter((kind) => selected.has(kind));
}

function normalizeRuns(runs) {
  if (runs === undefined) return 1;
  if (!Number.isSafeInteger(runs) || runs < 1) {
    throw new Error('--runs expects a positive integer');
  }
  return runs;
}

function normalizeBudgets(overrides) {
  const budgets = { ...DEFAULT_BUDGETS };
  if (overrides === undefined || overrides === null) return budgets;
  if (typeof overrides !== 'object' || Array.isArray(overrides)) {
    throw new Error('budgets must be an object keyed by scenario kind');
  }
  for (const [kind, value] of Object.entries(overrides)) {
    if (!ALL_SCENARIOS.includes(kind)) {
      throw new Error(`unknown scenario "${kind}" in budgets`);
    }
    if (typeof value !== 'number' || !Number.isFinite(value) || value < 0) {
      throw new Error(`budget for ${kind} must be a non-negative finite number`);
    }
    budgets[kind] = value;
  }
  return budgets;
}

function buildChildEnv(baseEnv = process.env) {
  return {
    ...baseEnv,
    NO_COLOR: '1',
    RUSTREN_NO_SKILLS: '1',
    RUSTREN_NO_UPDATE_CHECK: '1',
  };
}

function isExecutableFile(filePath) {
  try {
    const stat = statSync(filePath);
    if (!stat.isFile()) return false;
    accessSync(filePath, constants.X_OK);
    return true;
  } catch {
    return false;
  }
}

export function findRustrenBinary({
  explicit = null,
  env = process.env,
  repoRoot = SCRIPT_REPO_ROOT,
} = {}) {
  if (explicit) {
    const resolved = resolve(explicit);
    if (!isExecutableFile(resolved)) {
      throw new Error(`rustren binary not found or not executable: ${resolved}`);
    }
    return resolved;
  }
  if (env?.RUSTREN_BIN) {
    const resolved = resolve(env.RUSTREN_BIN);
    if (!isExecutableFile(resolved)) {
      throw new Error(`RUSTREN_BIN is not an executable file: ${resolved}`);
    }
    return resolved;
  }
  const names = process.platform === 'win32'
    ? ['rustren.exe', 'rustren']
    : ['rustren'];
  const localCandidates = [
    ...names.map((name) => join(repoRoot, 'target', 'debug', name)),
    ...names.map((name) => join(repoRoot, 'target', 'release', name)),
  ];
  for (const candidate of localCandidates) {
    if (isExecutableFile(candidate)) return candidate;
  }
  const pathValue = env?.PATH ?? env?.Path ?? '';
  for (const dir of pathValue.split(delimiter).filter(Boolean)) {
    for (const name of names) {
      const candidate = join(dir, name);
      if (isExecutableFile(candidate)) return candidate;
    }
  }
  throw new Error('rustren binary not found; build it with `cargo build` or pass --bin <path>');
}

export function createProcessRunner() {
  return function runProcess({
    command,
    args,
    cwd,
    env,
    timeoutMs = 30000,
  }) {
    return new Promise((resolvePromise) => {
      let stdout = '';
      let stderr = '';
      let timedOut = false;
      let settled = false;
      let timer = null;
      const finish = (result) => {
        if (settled) return;
        settled = true;
        if (timer !== null) clearTimeout(timer);
        resolvePromise(result);
      };

      let child;
      try {
        child = spawn(command, args, {
          cwd,
          env,
          shell: false,
          windowsHide: true,
          stdio: ['ignore', 'pipe', 'pipe'],
        });
      } catch (error) {
        resolvePromise({
          exitCode: null,
          stdout: '',
          stderr: '',
          timedOut: false,
          error: error?.message ?? String(error),
        });
        return;
      }

      const limit = Number.isFinite(Number(timeoutMs)) && Number(timeoutMs) > 0
        ? Number(timeoutMs)
        : 1;
      timer = setTimeout(() => {
        timedOut = true;
        try {
          child.kill('SIGKILL');
        } catch {
          // Child may already have exited.
        }
      }, limit);

      child.stdout?.on('data', (chunk) => {
        stdout += chunk.toString();
      });
      child.stderr?.on('data', (chunk) => {
        stderr += chunk.toString();
      });
      child.on('error', (error) => {
        finish({
          exitCode: null,
          stdout,
          stderr,
          timedOut,
          error: error?.message ?? String(error),
        });
      });
      child.on('close', (code, signal) => {
        finish({
          exitCode: Number.isInteger(code) ? code : null,
          signal: signal ?? null,
          stdout,
          stderr,
          timedOut,
        });
      });
    });
  };
}

async function runScenarioOnce({
  kind,
  runIndex,
  binary,
  runner,
  clock,
  env,
  budgetMs,
}) {
  const workDir = mkdtempSync(join(tmpdir(), 'rustren-agent-loop-bench-'));
  try {
    writeFileSync(
      join(workDir, 'scene.json'),
      `${JSON.stringify(SCENE_FIXTURE, null, 2)}\n`,
    );
    const plan = buildScenarioSteps(kind);
    const runStart = clock();
    let correctnessPassed = true;
    let failure = null;
    const steps = [];

    for (const planned of plan) {
      const command = formatCommand([binary, ...planned.args]);
      const stepStart = clock();
      let exitCode = null;
      let error = null;

      try {
        const raw = await runner({
          command: binary,
          args: [...planned.args],
          cwd: workDir,
          env,
          timeoutMs: budgetMs,
          kind,
          step: planned.name,
        });
        if (raw === null || typeof raw !== 'object') {
          error = 'runner returned no result';
        } else {
          exitCode = Number.isInteger(raw.exitCode) ? raw.exitCode : null;
          const stdout = typeof raw.stdout === 'string'
            ? raw.stdout
            : raw.stdout == null
              ? ''
              : String(raw.stdout);
          const stderr = typeof raw.stderr === 'string'
            ? raw.stderr
            : raw.stderr == null
              ? ''
              : String(raw.stderr);
          const result = {
            exitCode,
            stdout,
            stderr,
            timedOut: Boolean(raw.timedOut),
          };
          if (result.timedOut) {
            error = `timed out after ${budgetMs}ms`;
          } else if (raw.error) {
            error = String(raw.error);
          } else if (!Number.isInteger(raw.exitCode)) {
            error = 'runner returned no exit code';
          } else if (exitCode !== 0) {
            const detail = firstLine(stderr);
            error = `exited with code ${exitCode}${detail ? `: ${detail}` : ''}`;
          } else {
            try {
              await planned.verify({ result, workDir });
            } catch (verifyError) {
              error = verifyError?.message ?? String(verifyError);
            }
          }
        }
      } catch (runnerError) {
        error = runnerError?.message ?? String(runnerError);
      }

      const stepElapsed = roundMs(clock() - stepStart);
      const stepRecord = {
        name: planned.name,
        command,
        exit_code: exitCode,
        elapsed_ms: stepElapsed,
        ok: error === null,
      };
      if (error !== null) stepRecord.error = error;
      steps.push(stepRecord);

      if (error !== null) {
        correctnessPassed = false;
        failure = `${planned.name}: ${error}`;
        break;
      }
    }

    const elapsed = roundMs(clock() - runStart);
    const withinBudget = elapsed <= budgetMs;
    const result = {
      run_id: `${kind}-${runIndex}`,
      kind,
      steps,
      elapsed_ms: elapsed,
      correctness: correctnessPassed ? 'pass' : 'fail',
      budget_ms: budgetMs,
      within_budget: withinBudget,
      passed: correctnessPassed && withinBudget,
    };
    if (failure !== null) result.error = failure;
    return result;
  } finally {
    try {
      rmSync(workDir, { recursive: true, force: true });
    } catch {
      // Best-effort temp cleanup.
    }
  }
}

export async function runBenchmark(options = {}) {
  const scenarios = normalizeScenarios(options.scenarios);
  const runsPerScenario = normalizeRuns(options.runs);
  const budgets = normalizeBudgets(options.budgets);
  const binary = options.binary ?? findRustrenBinary();
  const injectedRunner = options.runner ?? null;
  const runner = injectedRunner ?? createProcessRunner();
  const clock = options.clock ?? (() => performance.now());
  const env = buildChildEnv(options.env ?? process.env);

  // One untimed warm-up spawn so the first measured run is not penalized by a
  // cold page cache. Skipped when a fake/injected runner is supplied (tests).
  if (injectedRunner === null && typeof runner === 'function') {
    try {
      await runner({
        command: binary,
        args: ['--version'],
        cwd: SCRIPT_REPO_ROOT,
        env,
        timeoutMs: 30000,
        kind: 'warmup',
        step: 'warmup',
      });
    } catch {
      // Warm-up is best-effort; measured runs still enforce budgets.
    }
  }

  const effectiveBudgets = { ...budgets };
  for (const kind of scenarios) {
    if (effectiveBudgets[kind] === undefined) {
      effectiveBudgets[kind] = kind === 'unified'
        ? UNIFIED_DEFAULT_BUDGET_MS
        : DEFAULT_BUDGETS[kind];
    }
  }
  const runs = [];
  for (const kind of scenarios) {
    for (let runIndex = 1; runIndex <= runsPerScenario; runIndex += 1) {
      runs.push(await runScenarioOnce({
        kind,
        runIndex,
        binary,
        runner,
        clock,
        env,
        budgetMs: effectiveBudgets[kind],
      }));
    }
  }

  const correctnessPassed = runs.filter((run) => run.correctness === 'pass').length;
  const withinBudget = runs.filter((run) => run.within_budget).length;
  const passedRuns = runs.filter((run) => run.passed).length;
  const totalElapsed = roundMs(
    runs.reduce((total, run) => total + run.elapsed_ms, 0),
  );

  return {
    schema_version: REPORT_SCHEMA_VERSION,
    binary,
    budgets: effectiveBudgets,
    passed: passedRuns === runs.length,
    runs,
    summary: {
      total_runs: runs.length,
      correctness_passed: correctnessPassed,
      within_budget: withinBudget,
      passed: passedRuns,
      failed: runs.length - passedRuns,
      total_elapsed_ms: totalElapsed,
    },
  };
}

export function formatSummary(report) {
  const { summary } = report;
  const verdict = report.passed ? 'PASS' : 'FAIL';
  const lines = [
    `agent-loop-bench: ${verdict} ${summary.passed}/${summary.total_runs} runs `
      + `(correctness ${summary.correctness_passed}/${summary.total_runs}, `
      + `within budget ${summary.within_budget}/${summary.total_runs})`,
  ];
  for (const run of report.runs) {
    const status = run.passed ? 'PASS' : 'FAIL';
    let suffix = '';
    if (run.correctness !== 'pass' && run.error) {
      suffix = ` error=${JSON.stringify(run.error)}`;
    } else if (!run.within_budget) {
      suffix = ' over_budget';
    }
    lines.push(
      `  ${status} ${run.run_id} kind=${run.kind} correctness=${run.correctness} `
        + `within_budget=${run.within_budget} elapsed=${run.elapsed_ms}ms `
        + `budget=${run.budget_ms}ms${suffix}`,
    );
  }
  lines.push(`  total_elapsed_ms=${summary.total_elapsed_ms}`);
  return lines.join('\n');
}

function roundPercent(value) {
  return Math.round(value * 100) / 100;
}

export function readPhaseLog(logPath) {
  let text;
  try {
    text = readFileSync(logPath, 'utf8');
  } catch (error) {
    throw new Error(`cannot read phase log ${logPath}: ${error.message}`);
  }
  const events = [];
  const lines = text.split(/\r?\n/);
  for (let index = 0; index < lines.length; index += 1) {
    const line = lines[index].trim();
    if (!line) continue;
    let event;
    try {
      event = JSON.parse(line);
    } catch (error) {
      throw new Error(`invalid phase log line ${index + 1}: ${error.message}`);
    }
    if (!event || typeof event !== 'object' || Array.isArray(event)) {
      throw new Error(`invalid phase log line ${index + 1}: not an object`);
    }
    if (typeof event.phase !== 'string' || !PHASE_EVENTS.includes(event.phase)) {
      throw new Error(`invalid phase log line ${index + 1}: unknown phase "${event.phase}"`);
    }
    if (typeof event.at_ms !== 'number' || !Number.isFinite(event.at_ms)) {
      throw new Error(`invalid phase log line ${index + 1}: at_ms must be a finite number`);
    }
    events.push(event);
  }
  if (events.length === 0) throw new Error(`phase log is empty: ${logPath}`);
  if (events[0].phase !== 'start') {
    throw new Error(`phase log has no start event first: ${logPath}`);
  }
  return events;
}

export function summarizePhaseLog(events) {
  if (!Array.isArray(events) || events.length === 0) {
    throw new Error('phase log must contain at least one event');
  }
  const start = events[0];
  if (!start || start.phase !== 'start' || !Number.isFinite(start.at_ms)) {
    throw new Error('phase log must start with a start event');
  }
  const last = events[events.length - 1];
  const totalMs = Math.max(0, last.at_ms - start.at_ms);
  const phases = events.map((event, index) => {
    const previous = index === 0 ? event : events[index - 1];
    const deltaMs = index === 0 ? 0 : Math.max(0, event.at_ms - previous.at_ms);
    return {
      phase: event.phase,
      at_ms: event.at_ms,
      elapsed_ms: Math.max(0, event.at_ms - start.at_ms),
      delta_ms: deltaMs,
      pct: totalMs > 0 ? roundPercent((deltaMs / totalMs) * 100) : 0,
    };
  });
  const seen = new Set(events.map((event) => event.phase));
  return {
    schema_version: PHASE_SCHEMA_VERSION,
    total_ms: totalMs,
    completed: last.phase === 'end',
    missing_phases: PHASE_EVENTS.filter((phase) => !seen.has(phase)),
    phases,
  };
}

export function formatPhaseSummary(summary) {
  const missing = summary.missing_phases.length > 0
    ? summary.missing_phases.join(',')
    : 'none';
  const lines = [
    `agent-loop-bench phases: total_ms=${summary.total_ms} completed=${summary.completed} missing=${missing}`,
  ];
  for (const phase of summary.phases) {
    lines.push(
      `  ${phase.phase} elapsed=${phase.elapsed_ms}ms `
        + `delta=${phase.delta_ms}ms pct=${phase.pct}%`,
    );
  }
  return lines.join('\n');
}

export function recordPhaseEvent({
  logPath,
  action,
  phase = null,
  clock = () => Date.now(),
}) {
  if (!logPath) throw new Error('phase log path is required');
  if (!['start', 'mark', 'end'].includes(action)) {
    throw new Error(`unknown phase action "${action}"`);
  }
  const rawNow = Number(clock());
  if (!Number.isFinite(rawNow)) throw new Error('phase clock returned a non-finite timestamp');
  let atMs = Math.round(rawNow);

  if (action === 'start') {
    mkdirSync(dirname(logPath), { recursive: true });
    const event = {
      schema_version: PHASE_SCHEMA_VERSION,
      phase: 'start',
      at_ms: atMs,
      elapsed_ms: 0,
    };
    writeFileSync(logPath, `${JSON.stringify(event)}\n`);
    return { events: [event], event, summary: null };
  }

  const events = readPhaseLog(logPath);
  const previous = events[events.length - 1];
  if (previous.phase === 'end') throw new Error('phase log already ended');
  if (atMs < previous.at_ms) atMs = previous.at_ms;

  let eventPhase;
  if (action === 'mark') {
    if (!PHASE_MARKS.includes(phase)) {
      throw new Error(
        `invalid phase mark "${phase}" (expected one of ${PHASE_MARKS.join(', ')})`,
      );
    }
    eventPhase = phase;
  } else {
    eventPhase = 'end';
  }

  const event = {
    schema_version: PHASE_SCHEMA_VERSION,
    phase: eventPhase,
    at_ms: atMs,
    elapsed_ms: Math.max(0, atMs - events[0].at_ms),
  };
  appendFileSync(logPath, `${JSON.stringify(event)}\n`);
  const nextEvents = [...events, event];
  return { events: nextEvents, event, summary: summarizePhaseLog(nextEvents) };
}

export function parsePhaseArgs(argv = []) {
  const options = {
    help: false,
    log: null,
    action: null,
    phase: null,
  };
  let actionCount = 0;
  const setAction = (action, phase = null) => {
    options.action = action;
    options.phase = phase;
    actionCount += 1;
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
    } else if (arg === '--phase-log') {
      options.log = takeValue(arg);
    } else if (arg === '--phase-start') {
      rejectValue(arg);
      setAction('start');
    } else if (arg === '--phase-mark') {
      const mark = takeValue(arg).trim();
      if (!PHASE_MARKS.includes(mark)) {
        throw new Error(
          `unknown phase mark "${mark}" (expected one of ${PHASE_MARKS.join(', ')})`,
        );
      }
      setAction('mark', mark);
    } else if (arg === '--phase-end') {
      rejectValue(arg);
      setAction('end');
    } else if (arg === '--phase-summary') {
      rejectValue(arg);
      setAction('summary');
    } else if (arg.startsWith('-')) {
      throw new Error(`unknown option "${arg}"`);
    } else {
      throw new Error(`unexpected argument "${arg}"`);
    }
  }

  if (options.help) return options;
  if (actionCount !== 1) {
    throw new Error(
      'exactly one phase action is required '
        + '(--phase-start, --phase-mark, --phase-end, or --phase-summary)',
    );
  }
  if (!options.log) throw new Error('--phase-log <path> is required');
  return options;
}

function isPhaseFlagToken(arg) {
  const name = arg.startsWith('--') && arg.includes('=')
    ? arg.slice(0, arg.indexOf('='))
    : arg;
  return [
    '--phase-log',
    '--phase-start',
    '--phase-mark',
    '--phase-end',
    '--phase-summary',
  ].includes(name);
}

async function runPhaseCli(argv, deps, writeOut, writeErr) {
  const parsed = parsePhaseArgs(argv);
  if (parsed.help) {
    writeOut(PHASE_USAGE);
    return 0;
  }
  const logPath = resolve(parsed.log);
  const clock = deps.clock ?? (() => Date.now());
  if (parsed.action === 'summary') {
    const events = readPhaseLog(logPath);
    const summary = summarizePhaseLog(events);
    writeOut(`${JSON.stringify(summary)}\n`);
    writeErr(`${formatPhaseSummary(summary)}\n`);
    return 0;
  }
  const result = recordPhaseEvent({
    logPath,
    action: parsed.action,
    phase: parsed.phase,
    clock,
  });
  if (parsed.action === 'end') {
    writeOut(`${JSON.stringify(result.summary)}\n`);
    writeErr(`${formatPhaseSummary(result.summary)}\n`);
  }
  return 0;
}

function parsePositiveInt(label, raw) {
  const text = String(raw).trim();
  if (!/^\d+$/.test(text)) {
    throw new Error(`${label} expects a positive integer, got "${raw}"`);
  }
  const value = Number(text);
  if (!Number.isSafeInteger(value) || value < 1) {
    throw new Error(`${label} expects a positive integer, got "${raw}"`);
  }
  return value;
}

function parseBudgetMs(label, raw) {
  const text = String(raw).trim();
  const value = Number(text);
  if (text === '' || !Number.isFinite(value) || value < 0) {
    throw new Error(
      `${label} expects a non-negative number of milliseconds, got "${raw}"`,
    );
  }
  return value;
}

export function parseArgs(argv = []) {
  const options = {
    help: false,
    runs: 1,
    budgets: { ...DEFAULT_BUDGETS },
    jsonOut: null,
    binary: null,
  };
  let selectedScenarios = null;

  const addScenarios = (raw) => {
    if (selectedScenarios === null) selectedScenarios = new Set();
    for (const part of String(raw).split(',')) {
      const name = part.trim().toLowerCase();
      if (!name) {
        throw new Error('unknown scenario "" (expected brief, detailed, unified, or all)');
      }
      if (name === 'all') {
        for (const kind of KINDS) selectedScenarios.add(kind);
      } else if (ALL_SCENARIOS.includes(name)) {
        selectedScenarios.add(name);
      } else {
        throw new Error(
          `unknown scenario "${part.trim()}" (expected brief, detailed, unified, or all)`,
        );
      }
    }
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

    if (arg === '-h' || arg === '--help') {
      if (inlineValue !== null) {
        throw new Error(`${arg} does not take a value`);
      }
      options.help = true;
    } else if (arg === '--scenario' || arg === '--scenarios') {
      addScenarios(takeValue(arg));
    } else if (arg === '--runs') {
      options.runs = parsePositiveInt('--runs', takeValue('--runs'));
    } else if (arg === '--budget') {
      const raw = takeValue('--budget');
      for (const item of raw.split(',')) {
        const trimmed = item.trim();
        const eq = trimmed.indexOf('=');
        if (eq <= 0 || eq === trimmed.length - 1) {
          throw new Error(`--budget expects kind=ms, got "${trimmed}"`);
        }
        const kind = trimmed.slice(0, eq).trim();
        const valueRaw = trimmed.slice(eq + 1).trim();
        if (!ALL_SCENARIOS.includes(kind)) {
          throw new Error(`unknown scenario "${kind}" in --budget`);
        }
        options.budgets[kind] = parseBudgetMs(`--budget ${kind}`, valueRaw);
      }
    } else if (arg === '--budget-brief' || arg === '--brief-budget') {
      options.budgets.brief = parseBudgetMs(arg, takeValue(arg));
    } else if (arg === '--budget-detailed' || arg === '--detailed-budget') {
      options.budgets.detailed = parseBudgetMs(arg, takeValue(arg));
    } else if (arg === '--budget-unified' || arg === '--unified-budget') {
      options.budgets.unified = parseBudgetMs(arg, takeValue(arg));
    } else if (arg === '--json-out' || arg === '--out' || arg === '-o') {
      options.jsonOut = takeValue(arg);
    } else if (arg === '--bin') {
      options.binary = takeValue('--bin');
    } else if (arg.startsWith('-')) {
      throw new Error(`unknown option "${arg}"`);
    } else {
      throw new Error(`unexpected argument "${arg}"`);
    }
  }

  return {
    help: options.help,
    scenarios: selectedScenarios === null
      ? [...KINDS]
      : ALL_SCENARIOS.filter((kind) => selectedScenarios.has(kind)),
    runs: options.runs,
    budgets: options.budgets,
    jsonOut: options.jsonOut,
    binary: options.binary,
  };
}

export async function main(argv = process.argv.slice(2), deps = {}) {
  const writeOut = deps.stdout ?? ((text) => process.stdout.write(text));
  const writeErr = deps.stderr ?? ((text) => process.stderr.write(text));
  try {
    if (argv.some(isPhaseFlagToken)) {
      return await runPhaseCli(argv, deps, writeOut, writeErr);
    }
    const parsed = parseArgs(argv);
    if (parsed.help) {
      writeOut(USAGE);
      return 0;
    }
    const env = deps.env ?? process.env;
    const binary = parsed.binary
      ? findRustrenBinary({ explicit: parsed.binary, env })
      : (deps.binary ?? findRustrenBinary({ env }));
    const report = await runBenchmark({
      binary,
      scenarios: parsed.scenarios,
      runs: parsed.runs,
      budgets: parsed.budgets,
      runner: deps.runner,
      clock: deps.clock,
      env,
    });
    const json = JSON.stringify(report);
    if (parsed.jsonOut) {
      const outPath = resolve(parsed.jsonOut);
      mkdirSync(dirname(outPath), { recursive: true });
      writeFileSync(outPath, `${json}\n`);
    }
    writeOut(`${json}\n`);
    writeErr(`${formatSummary(report)}\n`);
    return report.passed ? 0 : 1;
  } catch (error) {
    writeErr(`agent-loop-bench: error: ${error?.message ?? String(error)}\n`);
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
      process.stderr.write(`agent-loop-bench: error: ${error?.message ?? String(error)}\n`);
      process.exitCode = 2;
    });
}
