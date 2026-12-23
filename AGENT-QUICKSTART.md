# Agent Quickstart (1 page)

Read this first. Open deep docs only when blocked: [AGENTS.md](AGENTS.md),
[SKILL.md](SKILL.md), [SCHEMA.md](SCHEMA.md), [schema.json](schema.json),
[REFERENCE.md](REFERENCE.md). Do not crawl them up front (~189 KB).

## 1. Start a new video (scaffold first, stay compact)

```bash
python3 templates/agent-starter/generate_scene.py out/<project>
# edit out/<project>/generate_scene.py (keep v1 compact, ~150-300 lines; reach first snapshot in <=60s!), then run:
python3 out/<project>/generate_scene.py --check --t 0.5,2.5,5.0
```

The template copies itself + bundled Allo fonts (`assets/fonts/`) into `out/<project>/` and writes `scene.json`. Do **not** rewrite a massive 600–800 line script from scratch before seeing your first snapshot, and never hand-edit generated JSON.

Before writing any `scene3d` `node_transforms` / `node_visible` / `node_emissive`, inspect the GLB directly instead of digging through source files or examples:

```bash
rustren inspect-glb path/to/model.glb --json
```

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

Inspect the contact sheet spanning **0s to the end** (every loop cycle) plus full-res snapshots at dense-text/3D timestamps. First motion draft should exist early (target ≤40% of task budget) — do not spend minutes auditing static frames first.

**Independent Visual Critic (mandatory when subagents are available):** delegate inspection of full-res snapshots + `contact_sheet.png` to a **fresh read-only visual QA subagent** returning text-only defects (avoids loading bulk PNGs into your main context AND eliminates self-review confirmation bias). **Fix every visible defect before reporting done** — never log a visible defect (e.g., a dead black cut tile, 3D-to-card touch, low-contrast axis ticks) as a footnote instead of fixing it.

## 4. Final + one-command verification

Only after the draft/contact sheet is clean and the user asks for final:

```bash
rustren render out/<project>/scene.json -o out/<project>/out.mp4
node scripts/verify-final.mjs out/<project>/out.mp4 --json-out out/<project>/verify.json
```

**Skip final re-snapshots** if the full-duration draft contact sheet was already inspected clean. `verify-final.mjs` runs `rustren qa --json` + `ffprobe` in one command and exits non-zero on failure. Report last and keep it short (≤1 page / ≤10 bullets, exact commands + results).

### Optional: Offloading heavy 3D renders to a Colab GPU (`--remote`)

If `rustren doctor --json` shows `gpu_3d` on `tier3_cpu` AND the scene uses heavy `scene3d` (high `spp`, 1080p, or >4s finals — skip for fast 2D scenes where CPU takes <5s):

- **Path A (user-hosted Colab):** send the user `https://colab.research.google.com/github/sharriffajar/rustren/blob/main/colab/rustren_gpu_worker.ipynb`, ask them to run Cell 1 on a **T4 GPU** runtime and paste back the JSON block (`rustren_remote` + `api_key`), then export `RUSTREN_REMOTE` & `RUSTREN_API_KEY` in the shell (never commit or save keys into scene files) and append `--remote` to `rustren snapshot` / `rustren render`.
- **Path B (`colab` CLI already authenticated on host):** spin up a temporary T4 worker directly, offload via `--remote`, verify locally with `verify-final.mjs`, and **stop the VM (`colab stop`) immediately after**.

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

## 7. Non-negotiables & Top Gotchas (no source-code spelunking needed)

- **Strict JSON**: layer property is `name` (not `id`); timestamps use `-t`/`--t` (not `--time`); list bundled fonts in root `"fonts"` and set `"font_family"` on every text layer.
- **9:16 Safe Zone (`1080×1920`)**: keep **both text AND hero graphics** inside `y ∈ [15%..78%]` (`[288..1497]` px, `≥25px` margin preferred), `font_size ≥ 26` (body `≥ 28`), and small-label contrast `≥ 4.5:1` (WCAG AA).
- **Zero dead-black beat cuts (`BEAT_CUT_BLACK_DIP`)**: never fade ALL foreground layers from `opacity: 0` simultaneously at a beat boundary (creates a 1-frame dead black tile caught by `lint` and `qa`). Use hard cuts with slide/scale, overlap outgoing beat by `~0.1s`, or start incoming card/headline at `opacity ≥ 0.35`.
- **Clipen `vector2d` quick syntax & stroke rule**: non-text primitives (`rect`, `circle`, `polyline`) inherit a **1px black stroke** by default — ALWAYS append `| no_stroke()` on fill-only shapes! Use `polyline([...], closed=true)` for filled polygons, animate scalars via `"vars": {"w_px": 0}` + `{"property": "vars.w_px", ...}`, and sync bar readouts with `dynamic: {"mode": "counter", "from": 0, "to": 54.3, "decimals": 1, "suffix": "x", "start_sec": 2.0, "end_sec": 3.1, "easing": "ease_out"}`:
  ```text
  artboard(w=1080, h=1920, bg="none")
  bar = rect(w_px, 56, r=12, at=(120, 600)) | fill(linear((120, 600), (960, 600), "#38BDF8", "#F97316")) | no_stroke()
  dot = circle(10, at=(120 + w_px, 628)) | fill("#FFFFFF") | no_stroke() | opacity(vis)
  ring = circle(90, at=(820, 460)) | no_fill() | stroke("#38BDF8", width=3)
  ```
- **`scene3d` in 9:16 portrait**: run `rustren inspect-glb <model.glb> --json` for exact node names & bounds; pair `studio_cyclorama: true` with `transparent: false` (`CYCLORAMA_TRANSPARENT_CONFLICT`); use `frame_scene: true` + `camera_fill: 0.65..0.72` and verify **≥40px visual clearance** between 3D silhouette and CTA/header cards across the full orbit (`layout` excludes `scene3d` from bbox overlap checks!). For clean 3D shadows & smooth cyclorama floors in full-res snapshots/finals, set `spp: 4, taa_frames: 2..4` (`--draft` automatically downgrades them to `1` so draft speed is unaffected).
- **Draft-first & honesty**: draft settings only during iteration (`--draft` / `snapshot`); no full-quality render until final is requested; no claim of done without actual exit codes/results; no push/version bump without explicit approval.
