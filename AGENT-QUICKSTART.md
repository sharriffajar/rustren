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

The template copies itself + bundled Allo fonts (`assets/fonts/`) into `out/<project>/` and writes `scene.json`. Skip browsing `out/` or unrelated `examples/`—scaffold directly and reach your first `gate` in ≤5 steps. Do **not** rewrite a massive 600–800 line script from scratch before seeing your first snapshot, and never hand-edit generated JSON.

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
- `gate --remote[=<url>]` runs schema/unknown-fields/lint/local-asset checks and `layout` diagnostics locally, and offloads frame/snapshot probes to a remote `rustren serve` worker (paths still come back sorted in `snapshots`).
- `layout --error-format json` exposes `subject_screen_bbox` on `scene3d` layers and `ink_bbox` on `vector2d` layers (`[x0, y0, x1, y1]` canvas pixels) to verify framing/overlap without pixel inspection.
- `generate_scene.py --check --fix` (or `gate --fix`) opts into safe in-place fixes (for example layer `id` -> `name`) before validating.
- Inspect the saved snapshots at the explicit dense-text/transition timestamps; use `--t` collision-safe names or a single `.png` path for one frame.
- For small revisions, prefer targeted `edit_file` edits instead of full-file `write_file` rewrites.
- Max **3 visual/rework loops**; if the same fix fails twice, stop and report the blocker.

## 3. Motion draft + full-duration QA

```bash
rustren render out/<project>/scene.json -o out/<project>/preview/preview_draft.mp4 --draft
ffmpeg -y -i out/<project>/preview/preview_draft.mp4 \
  -vf "fps=4,scale=240:-1,tile=4x4" -frames:v 1 out/<project>/preview/contact_sheet.png
```

Inspect the contact sheet spanning **0s to the end** (every loop cycle) plus 2–3 full-res snapshots directly in the main session. First motion draft should exist early (target ≤40% of task budget) — cap visual polish at **1–2 passes** and fix every visible defect before reporting done.

**Token & Subagent Hygiene (mandatory):**
- **Do NOT spawn child visual-QA subagents** for normal single-video tasks (never inherit heavy/xhigh models into QA loops — reading 2–3 snapshots directly costs a fraction of a fresh subagent). Only delegate bulk ≥6-image audits when context is already >150k tokens, using a lightweight `flash` model at most once.
- Check `AGENT-QUICKSTART.md` / `SCHEMA.md` / `rustren inspect-glb` / `rustren capabilities` before grepping `src/*.rs` (only open `.rs` if blocked by an undocumented edge case).

## 4. Final + one-command verification

Only after the draft/contact sheet is clean and the user asks for final:

```bash
rustren render out/<project>/scene.json -o out/<project>/out.mp4
node scripts/verify-final.mjs out/<project>/out.mp4 --json-out out/<project>/verify.json
```

**Skip final re-snapshots** if the full-duration draft contact sheet was already inspected clean. `verify-final.mjs` runs `rustren qa --json` + `ffprobe` in one command and exits non-zero on failure. Report last and keep it short (≤1 page / ≤10 bullets, exact commands + results).

### Optional: Offloading heavy 3D renders to a Colab GPU (`--remote`)

If `rustren doctor --json` shows `gpu_3d` on `tier3_cpu` AND the scene uses heavy `scene3d` (high `spp`, 1080p, or >4s finals — skip for fast 2D scenes where CPU takes <5s):

- **Path A (user-hosted Colab):** send the user `https://colab.research.google.com/github/sharriffajar/rustren/blob/main/colab/rustren_gpu_worker.ipynb`, ask them to run Cell 1 on a **T4 GPU** runtime and paste back the JSON block (`rustren_remote` + `api_key`), then export `RUSTREN_REMOTE` & `RUSTREN_API_KEY` in the shell (never commit or save keys into scene files) and append `--remote` to `rustren gate` / `rustren snapshot` / `rustren render`.
- **Path B (`colab` CLI already authenticated on host):** spin up a temporary T4 worker directly, offload via `--remote`, verify locally with `verify-final.mjs`, and **stop the VM (`colab stop`) immediately after**.

## 5. Task classes + budgets

- **Brief** (small edit/docs/quick check): validate + layout only; no render. Target ≤10 min, escalate at 20 min.
- **Detailed** (new video/motion/multi-layer): validate + layout + 2–3 snapshots + `--draft` + full-duration contact sheet + final verify. First working draft ≤20 min, escalate at 60 min.
- Tool-loop gate: `node scripts/agent-loop-bench.mjs` (defaults 2000 ms brief / 5000 ms detailed; tight local 1000/3000 ms). These measure CLI subprocess time only — never cite them as agent wall-clock.

## 6. Optional benchmark harness only (not for regular user video requests)

Do not run these during normal video authoring; they are only for measuring or benchmarking the agent loop itself.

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
- **`scene3d` camera math & 9:16 portrait**: run `rustren inspect-glb <model.glb> --json` for exact node names & bounds. Camera orbits Z-up around `camera_target` (default `hero_bounds.center()`): `pos = target + d * [sin(az)*cos(el), -cos(az)*cos(el), sin(el)]` (`az=0°` views from `-Y`→`+Y`; setting `camera_dist`, `camera_target`, or `frame_scene: true` overrides any GLB camera; auto distance is `radius / (sin(min(half_fov_x, half_fov_y)) * camera_fill)`). Pair `studio_cyclorama: true` with `transparent: false` (`CYCLORAMA_TRANSPARENT_CONFLICT`); in 9:16 portrait use `camera_fill: 0.65..0.72` (or explicit `camera_dist` + Z-offset `camera_target`) with **≥40px visual clearance** from CTA/header cards across the full orbit. For clean shadows & cyclorama floors in full-res snapshots/finals, set `spp: 4, taa_frames: 2..4` (`--draft` downgrades them to `1`).
- **`dynamic` text modes**: `{"mode": "typewriter", "text", "start_sec", "end_sec", "cursor"}`, `{"mode": "counter", "from", "to", "decimals", "prefix", "suffix", "start_sec", "end_sec", "easing"}` (default `linear`), or `{"mode": "timecode", "format", "offset_sec"}`.
- **Draft-first & honesty**: draft settings only during iteration (`--draft` / `snapshot`); no full-quality render until final is requested; no claim of done without actual exit codes/results; no push/version bump without explicit approval.
