---
name: rustren
description: Render MP4 videos from declarative JSON scenes with the browserless `rustren` CLI (Rust, ffmpeg). Use when the user wants to generate, animate, preview, or debug a video (promo, explainer, captions, charts, motion comics, vertical TikTok/Reels, lower thirds). Covers the author -> validate -> snapshot -> draft -> render loop.
metadata:
  skill_version: "2.7.1"
  rustren_version: "0.8.5-rc.1"
  schema_version: "1.2"
  renderer_version: "1.2"
---

# rustren — AI Agent Skill

> Version **2.7.1** (rustren 0.8.5-rc.1, schema 1.2).

`rustren` turns a text scene file (JSON) into an MP4 with zero browser/Chromium overhead.

- **Quickstart (read first):** [AGENT-QUICKSTART.md](AGENT-QUICKSTART.md) (1 page) + starter `python3 templates/agent-starter/generate_scene.py out/<project>`. Do not read deep docs upfront.
- **References (only when needed):** [SCHEMA.md](SCHEMA.md), [schema.json](schema.json), [REFERENCE.md](REFERENCE.md) (44-asset catalog, `validate` warning fixes, cache-aware authoring, MCP/HTTP API), [examples/](examples/).
- **Format:** strict **JSON** (`schema_version: "1.2"`, snake_case); HTML input is removed. For loops/charts/grids/parametric scenes, emit `scene.json` via [sdk/python/rustren_sdk.py](sdk/python/rustren_sdk.py) (`SceneBuilder`, `SafeZone`, zero deps) or [sdk/typescript/rustren_sdk.ts](sdk/typescript/rustren_sdk.ts) instead of hand-copying layers.
- **Project layout:** keep each video self-contained under `out/<project>/` (`.gitignore` `out/`): `scene.json`, `assets/` (SVG/PNG/Lottie/audio/fonts), `preview/` (full-res snapshots, `--draft`; contact sheets only for user presentation), `out.mp4` (final). Never scatter temp files in the repo root.

## 1. Mandatory 3-Phase Iteration Gate

Never burn time on full renders, polish, or huge docs before checking a visual draft:

1. **Phase 1 — Style & Layout (no MP4 render, no `grain`):**
   - Start via `python3 templates/agent-starter/generate_scene.py out/<project> --check --t 0.2,1.0`, or edit a scene directly.
   - Run the 1-process gate + full-res PNGs together:
     `rustren gate scene.json --allow-warnings --t 0.5,3,6 --save-snapshots preview --error-format json`
     (`--fix` opt-in only; `gate --draft` / `snapshot --draft` reuse render's 480p-max / ≤12fps downgrade including `scene3d` draft quality); returns `warnings`, `scene3d`, `layout_issues`, `snapshots` without asset reload/re-render.
   - Inspect 2–3 full-res snapshots directly (cap polish **1–2 passes**); never debug with `--sheet` (user presentation only). **Do NOT spawn child visual-QA subagents for normal videos** (never on heavy/inherited models); only delegate bulk ≥6-image audits if context >150k tokens using lightweight `flash` once. Prefer `AGENT-QUICKSTART.md`, `SCHEMA.md`, `rustren inspect-glb`, `rustren capabilities` before searching `src/*.rs`.
   - **Text-only/non-vision agents:** without PNG inspection, run `rustren validate scene.json --strict --error-format json` and `rustren layout scene.json --samples 5 --diagnose --issues-only`; resolve all errors/non-backdrop overlaps before Phase 2.
2. **Phase 2 — Motion Draft (`--draft`):**
   - Run `rustren render scene.json -o preview.mp4 --draft` (480p / ≤12fps / CRF 28 / ultrafast, grain auto-stripped) for fast motion/pacing checks.
   - Before claiming preview clean, extract a contact sheet spanning **0s to end** (every loop cycle) and inspect it; full-res dense-text snapshots remain the detail check.
3. **Phase 3 — Final Render (only after approval):**
   - Run plain `rustren render scene.json -o out.mp4` (web-ready default: CRF 22, `preset=fast`, `+faststart`) or `--final` (`CRF 18`, `preset=medium`) only when requested.
   - Verify in one command: `node scripts/verify-final.mjs out.mp4 --json-out verify.json` (runs `rustren qa --json` + `ffprobe`); skip final re-snapshots if the draft contact sheet was clean.
   - **`grain` is Phase 3 opt-in only:** never during testing/style preview or on clean/flat animations needing no film texture; never `grain_mode: "fine"` on >30s videos.
4. **Anti-Metric-Chasing & Hard Stop:**
   - `gate`/`qa`/`luma` are **smoke tests for fatal defects only** (blank/black/frozen frames, schema errors); passing numbers does **NOT** mean the animation looks good.
   - Never loop optimizing `luma`/numeric scores; cap automated technical fixes at **1–2 iterations**, then judge visually from PNG/draft or ask.

## 2. Commands Cheat Sheet

| Command | Purpose | Key flags |
|---|---|---|
| `validate <file>` | Schema + lint check (no render) | `--fix --in-place`, `--error-format json`, `--check-assets` |
| `gate <file>` | Schema + lint + blank probes + saved snapshots (1 process!) | `--allow-warnings`, `--t 0.5,3`, `--save-snapshots <dir_or.png>`, `--fix`, `--draft`, `--frames N`, `--max-video-cache-mb <N>`, `--video <mp4>`, `--remote [url]`, `--remote-key`, `--error-format json` |
| `snapshot <file>` | Render PNG(s) at timestamps | `--t 0.5,3,6` (required), `-o`, `--draft`, `--remote [url]`, `--remote-key` (`--sheet` only for user presentation) |
| `layout <file>` | Layout boxes/diagnostics JSON (`subject_screen_bbox` for `scene3d`, `ink_bbox` for `vector2d`, canvas pixels; `--diagnose` adds `scene3d_subject_overlap`) | `--t 0.5,3`, `--samples N`, `--diagnose`, `--issues-only` |
| `inspect-glb <glb>` | List GLB node names, materials, triangles & bounds (no render) | `--json` |
| `render <file>` | Produce MP4 | `-o`, `--draft`, `--final`, `--crf`, `--preset`, `--composition`, `--remote [url]`, `--remote-key` |
| `build <manifest>` | Multi-segment cached build | `-o`, `--draft`, `--final`, `--no-cache` |
| `examples` | List/print built-in working scenes | `<name>`, `--tag <tag>` |
| `capabilities` | Machine-readable engine features | none |
| `qa <video>` | Black/frozen frame & loudness smoke test | `--json` |
| `diff <a> <b>` | Pixel MAE or `--structural` JSON diff | `-t`, `--structural` |
| `doctor` | Verify binary, ffmpeg, GPU/encoder, remote worker & skills | `--json` |
| `init [dir]` | Scaffold starter project (`2d`) | `--template`, `--force` |
| `update` | Self-update prebuilt binary, runtime & skills | `--check`, `--version`, `--force`, `--json` |

> **Update notices:** if MCP (`initialize`, `get_scene_summary`, `validate_scene`, `check_update`) or CLI reports `update_available`, briefly tell the user they can upgrade with `rustren update`. Never self-update without explicit approval.

## 3. Minimal Scene (strict JSON)

Author strict JSON (`schema_version: "1.2"`, snake_case). Copy bundled fonts into the project's `assets/fonts/` and set `font_family` explicitly on every text layer:

```json
{
  "schema_version": "1.2",
  "canvas": {"width": 1080, "height": 1920, "fps": 30, "duration_secs": 5.0, "background": "#090D16"},
  "fonts": ["assets/fonts/Allo-Regular.otf", "assets/fonts/Allo-Bold.otf"],
  "layers": [{"type": "container", "name": "hero", "x": 90, "y": 760, "width": 900, "height": 320, "radius": 24, "background": "#111827", "layout": {"direction": "column", "padding": 40, "gap": 16}, "cascade_opacity": true, "animations": [{"property": "opacity", "from": 0, "to": 1, "start_sec": 0.2, "end_sec": 0.7, "easing": "ease_out"}], "children": [{"type": "text", "name": "headline", "content": "Hello from rustren", "font_family": "Allo", "font_size": 64, "font_weight": "bold", "color": "#F8FAFC", "max_width": 820}]}]
}
```

Validate early with `rustren validate scene.json`.

## 4. Top DSL Gotchas (Prevent 90% of Errors)

1. **Do not invent fields.** Check [SCHEMA.md](SCHEMA.md) or `rustren capabilities` if `validate` rejects a field. Layers reject `id`; use `name`.
2. **Absolute `x`/`y` keyframes** (canvas/container coordinates, not offsets: `84 -> 78`, never `6 -> 0`).
3. **Flex children:** any child inside `layout.direction = "row" | "column"` with explicit `x`/`y` MUST set `"position": "absolute"`.
4. **`line_height` is a multiplier** (e.g. `1.35`), NOT pixels. Text inside a container needs `max_width`.
5. **Fade whole groups:** `"cascade_opacity": true` on containers fades children together.
6. **Fonts must be bundled:** root `"fonts"` + `"font_family"` on every text layer; system fallback fonts wrap/overlap differently across machines.
7. **`scene3d` axes & portrait cyclorama:** `rustren inspect-glb <model.glb> --json` gives exact node names. `node_transforms` deltas use glTF Y-up local axes (Sculta Z-up world delta `(dx, dy, dz)` -> `(dx, dz, -dy)`). Pair `studio_cyclorama: true` with `transparent: false`; 9:16 portrait `camera_fill: 0.65..0.72` + ≥40px clearance from CTA/header cards.
8. **`vector2d` timing & stroke:** Clipen receives `t`/`progress` and `vars.<key>`; compute animated/path positions directly from them (avoid sparse spline `curve_through` over linear vars). Clipen `text()` has no implicit stroke: use `| fill(...)` or `| stroke(...)` explicitly; `outlines=false` starts `fill=none`.
   - `polyline([...], closed=true)` is required for `| fill(...)` to render (repeating the first vertex does not close it).
   - Non-text primitives (`circle`/`rect`/`polyline`) inherit an implicit black stroke with `| fill(...)` alone; append `| no_stroke()` for fill-only shapes.
9. **`audio[]`:** always set `"trim_end_sec"` `<= canvas.duration_secs`.
10. **Inline SVG:** `"type": "svg"` with `src` containing an SVG including `viewBox="0 0 W H"`.
11. **Modular rigs & Lottie:** split moving parts into nested containers with `pivot_x`/`pivot_y`; never hand-edit raw Lottie JSON (control curated `.json` via `progress` and `color_overrides`).
12. **9:16 safe zone & zero dead cuts:** body text `>= 28px` (lint floor `26px`) and **both text and hero graphics** within `15%–78%` vertical height (`288..1497` at 1920h). Never fade ALL foreground layers from `opacity: 0` simultaneously at a beat cut (triggers `BEAT_CUT_BLACK_DIP` & `qa` `black_segments`).
13. **Layout telemetry:** `layout --error-format json` exposes `subject_screen_bbox` (`scene3d` subject through active camera) and `ink_bbox` (`vector2d` non-transparent pixels) as `[x0, y0, x1, y1]` canvas pixels; `--diagnose` adds `scene3d_subject_overlap` vs foreground text/non-backdrop containers.

## 5. Remote GPU Offload (Colab Worker — Agent Playbook)

Use on CPU-only hosts (VPS, non-Vulkan/Metal laptop, Termux/Android) so heavy 3D renders finish ~45–55× faster without loading the user's device:
1. **Detect once (`doctor --json`):** if `gpu_3d` reports `tier3_cpu` AND the task has heavy `scene3d` (`spp >= 2`, 1080p, >4s finals), proactively offer Colab offload before a slow CPU final; **skip** for fast 2D/kinetic scenes finishing locally in seconds.
2. **Path A — User-hosted Colab (default):** give `https://colab.research.google.com/github/sharriffajar/rustren/blob/main/colab/rustren_gpu_worker.ipynb`; user picks **T4 GPU**, runs **Cell 1**, pastes JSON (`rustren_remote` + `api_key`). Export `RUSTREN_REMOTE`/`RUSTREN_API_KEY` in shell only (**never** commit/write `api_key` to repo/scenes), confirm with `rustren doctor --json`, then add `--remote` to `rustren gate`/`snapshot`/`render` (`gate --remote` keeps schema/lint/local-asset checks + `layout` local, offloading frame/snapshot probes). `--remote` auto-packs `scene.json` (`include`s expanded) + local fonts/GLBs/images/audio into a sandboxed ZIP (`<=100 MiB`), uploads to `/jobs/bundle` or `/snapshot/bundle`, polls, and downloads PNG/MP4 locally.
3. **Path B — Authenticated `colab` CLI:** spin a temporary T4 worker (`rustren serve --api-key ...` on a free localhost port + HTTPS tunnel via `pinggy`/`serveo.net`/`cloudflared`), run `--remote` renders, and **MUST stop the VM (`colab stop`) immediately after**.
4. **Verify locally:** run `rustren qa out.mp4 --json` (or `node scripts/verify-final.mjs out.mp4`) on the downloaded MP4 before claiming completion.

## 6. Genre Skills

- `skills/lyric-video/SKILL.md` — high-craft kinetic lyric videos (33-technique playbook, 7 presets: `frost`, `card_echo`, `neon`, `bw_invert`, `crimson_depth`, `wall`, `crt_poster`)

More genre skills register in `skills/manifest.json`.
