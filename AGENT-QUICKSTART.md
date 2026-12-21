# Agent Quickstart (1 page)

Read this first. Open deep docs only when blocked: [AGENTS.md](AGENTS.md),
[SKILL.md](SKILL.md), [SCHEMA.md](SCHEMA.md), [schema.json](schema.json),
[REFERENCE.md](REFERENCE.md). Do not crawl them up front (~189 KB).

## 1. Start a new video (copy template, edit generator)

```bash
python3 templates/agent-starter/generate_scene.py out/<project>
# edit out/<project>/generate_scene.py, then run:
python3 out/<project>/generate_scene.py
```

The template copies itself + bundled Allo fonts (`assets/fonts/`) into `out/<project>/` and writes `scene.json`. Never hand-edit generated JSON; edit the project's `generate_scene.py` and rerun it.

## 2. Fast loop (one-command gate + snapshots)

```bash
# Recommended: 1 command = gate + explicit timestamps + saved PNGs + JSON payload
python3 out/<project>/generate_scene.py --check --t 0.2,1.0
# Or on any existing scene:
rustren gate out/<project>/scene.json --allow-warnings --t 0.2,1.0 \
  --save-snapshots out/<project>/preview --error-format json
```

- `gate` returns JSON with `stages`, `fixes`, full `warnings`, `scene3d`, `layout_issues`, and sorted `snapshots` paths; fix `ok: false`/errors/non-backdrop layout issues before pictures.
- `generate_scene.py --check --fix` (or `gate --fix`) opts into safe in-place fixes (for example layer `id` -> `name`) before validating.
- Inspect the saved snapshots at the explicit dense-text/transition timestamps; use `--t` collision-safe names or a single `.png` path for one frame.
- Max **3 visual/rework loops**; if the same fix fails twice, stop and report the blocker.

## 3. Motion draft + full-duration QA

```bash
rustren render out/<project>/scene.json -o out/<project>/preview/preview_draft.mp4 --draft
ffmpeg -y -i out/<project>/preview/preview_draft.mp4 \
  -vf "fps=4,scale=240:-1,tile=4x4" -frames:v 1 out/<project>/preview/contact_sheet.png
```

Inspect the contact sheet spanning **0s to the end** (every loop cycle). First motion draft should exist early (target ≤40% of task budget) — do not spend minutes auditing static frames first.

## 4. Final + one-command verification

Only after the draft/contact sheet is clean and the user asks for final:

```bash
rustren render out/<project>/scene.json -o out/<project>/out.mp4
node scripts/verify-final.mjs out/<project>/out.mp4 --json-out out/<project>/verify.json
```

**Skip final re-snapshots** if the full-duration draft contact sheet was already inspected clean. `verify-final.mjs` runs `rustren qa --json` + `ffprobe` in one command and exits non-zero on failure. Report last and keep it short (≤1 page / ≤10 bullets, exact commands + results).

## 5. Record phase timestamps automatically (same harness)

```bash
node scripts/agent-loop-bench.mjs --phase-log out/<project>/phases.jsonl --phase-start
node scripts/agent-loop-bench.mjs --phase-log out/<project>/phases.jsonl --phase-mark first_asset
node scripts/agent-loop-bench.mjs --phase-log out/<project>/phases.jsonl --phase-mark snapshot
node scripts/agent-loop-bench.mjs --phase-log out/<project>/phases.jsonl --phase-mark draft
node scripts/agent-loop-bench.mjs --phase-log out/<project>/phases.jsonl --phase-mark final
node scripts/agent-loop-bench.mjs --phase-log out/<project>/phases.jsonl --phase-mark qa
node scripts/agent-loop-bench.mjs --phase-log out/<project>/phases.jsonl --phase-end
```

`--phase-end` prints JSON with per-phase elapsed/delta/percent and any missing phases; do not reconstruct timings from file mtimes.

## 6. Task classes + budgets

- **Brief** (small edit/docs/quick check): validate + layout only; no render. Target ≤10 min, escalate at 20 min.
- **Detailed** (new video/motion/multi-layer): validate + layout + 2–3 snapshots + `--draft` + full-duration contact sheet + final verify. First working draft ≤20 min, escalate at 60 min.
- Tool-loop gate: `node scripts/agent-loop-bench.mjs` (defaults 2000 ms brief / 5000 ms detailed; tight local 1000/3000 ms). These measure CLI subprocess time only — never cite them as agent wall-clock.

## 7. Non-negotiables

- Strict JSON; layer property is `name` (not `id`); timestamps use `-t`/`--t` (not `--time`).
- List fonts in root `"fonts"` and set `"font_family"` on every text layer; use bundled fonts.
- Draft settings only during iteration (`--draft` / `snapshot`); no full-quality render until final is requested.
- No claim of done without actual exit codes/results; no push/version bump without explicit approval.
