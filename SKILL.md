---
name: rustren
description: Render MP4 videos from declarative JSON scenes with the browserless `rustren` CLI (Rust, ffmpeg). Use when the user wants to generate, animate, preview, or debug a video (promo, explainer, captions, charts, motion comics, vertical TikTok/Reels, lower thirds). Covers the author -> validate -> snapshot -> draft -> render loop.
metadata:
  skill_version: "2.5.0"
  rustren_version: "0.8.2"
  schema_version: "1.2"
  renderer_version: "1.2"
---

# rustren — AI Agent Skill

`rustren` turns a text scene file (JSON) into an MP4 with zero browser/Chromium overhead.

- **Quickstart (read first):** [AGENT-QUICKSTART.md](AGENT-QUICKSTART.md) (1 page) + starter generator `python3 templates/agent-starter/generate_scene.py out/<project>`. Do not read deep docs upfront.
- **References (read only when needed, do NOT read upfront):** [SCHEMA.md](SCHEMA.md) (JSON reference), [schema.json](schema.json) (JSON Schema), [REFERENCE.md](REFERENCE.md) (public 44-asset catalog, `validate` warning fixes, cache-aware authoring, MCP/HTTP API), [examples/](examples/).
- **Format:** Use strict **JSON** ([SCHEMA.md](SCHEMA.md), [schema.json](schema.json)); HTML input has been removed. For **loops, data charts, grids, or parametric scenes**, write a small Python/TS script using [sdk/python/rustren_sdk.py](sdk/python/rustren_sdk.py) (`SceneBuilder`, `SafeZone`, zero deps) or [sdk/typescript/rustren_sdk.ts](sdk/typescript/rustren_sdk.ts) to emit `scene.json` instead of hand-copying layers.
- **Project layout:** Keep each video self-contained under `out/<project>/` (easy to `.gitignore` `out/`): `scene.json`, `assets/` (SVG/PNG/Lottie/audio/fonts), `preview/` (full-res snapshots, `--draft`; contact sheets only for user presentation), and `out.mp4` (final render). Never scatter temporary files in the repo root.

## Agent Loop Protocol (Summary)

> Full enforceable protocol and measured budgets: [AGENTS.md](AGENTS.md) §9. Existing mandatory gates in §1 and §4 remain unchanged.

- **Bootstrap:** read [AGENT-QUICKSTART.md](AGENT-QUICKSTART.md) first; scaffold with `templates/agent-starter/generate_scene.py`; open deep docs only when blocked.
- **Brief loop** (policy target ≤10 min, escalate at 20 min): one command — `rustren gate scene.json --allow-warnings --t 0.5,3 --save-snapshots preview --error-format json` (or `python3 out/<project>/generate_scene.py --check --t 0.5,3`); no full render.
- **Detailed loop** (first working draft ≤20 min, escalate at 60 min): the same 1-process gate covers schema/lint/layout/blank probes + full-res snapshots; inspect saved PNGs (2–3 dense-text/transition frames), then `--draft` for motion + full-duration contact sheet (0s to end) before claiming preview clean. Use `--fix` only as an explicit opt-in.
- **Final + verify:** after final render run `node scripts/verify-final.mjs out.mp4 --json-out verify.json` (combined `rustren qa --json` + `ffprobe`); skip final re-snapshots when the draft contact sheet was already inspected clean. Report **≤1 page / ≤10 bullets**, evidence-first, last.
- **Phase timing:** `node scripts/agent-loop-bench.mjs --phase-log <path> --phase-start`, `--phase-mark <first_asset|snapshot|draft|final|qa>`, `--phase-end` (auto JSON timestamps; no mtime reconstruction).
- **Order, limits, stops:** validate/check early → snapshots/`--draft` before prose → full-duration QA before claiming done; max **3 visual/rework loops** (automated metric-fix attempts capped at 1–2, §1.4); stop/escalate on repeated failure, budget overrun, or missing assets/permissions.
- **CLI gate budgets** (harness-measured subprocess time only; baseline brief ~41–60 ms, detailed ~113–211 ms): tight local 1000 ms brief / 3000 ms detailed; harness defaults 2000/5000 ms. Run `node scripts/agent-loop-bench.mjs`, `node --test tests/agent-loop-bench.test.mjs`, and `node --test tests/verify-final.test.mjs`.

## 1. Mandatory 3-Phase Iteration Gate

Never burn time on full renders, polish, or reading huge docs before checking a visual draft:

1. **Phase 1 — Style & Layout (no MP4 render, no `grain`):**
   - Start with `python3 templates/agent-starter/generate_scene.py out/<project> --check --t 0.2,1.0` (or write/edit a scene directly).
   - Run the 1-process gate and save full-res PNGs in the same invocation:
     `rustren gate scene.json --allow-warnings --t 0.5,3,6 --save-snapshots preview --error-format json` (or `generate_scene.py --check --t 0.5,3,6`; add `--fix` only as an explicit opt-in). It returns full `warnings`, `scene3d`, `layout_issues`, and `snapshots` paths without reloading assets or re-rendering. Do **not** use a contact sheet (`--sheet`) as the agent's debugging target; sheets are only for presenting to the user.
   - Inspect each individual full-res snapshot; for diagrams/charts/dense labels this is the only way to catch fine line/text overlaps that thumbnails hide.
   - **Text-only / non-vision agents:** when PNG inspection is unavailable, run `rustren validate scene.json --strict --error-format json` and `rustren layout scene.json --samples 5 --diagnose --issues-only`; resolve all reported errors/non-backdrop overlaps before Phase 2.
2. **Phase 2 — Motion Draft (`--draft`):**
   - Run `rustren render scene.json -o preview.mp4 --draft` (480p / ≤12fps / CRF 28 / ultrafast, grain auto-stripped) to check motion and pacing in seconds.
   - Before claiming the preview is clean, extract a contact sheet spanning **0s to the end** of `preview_draft.mp4` (every loop cycle) and inspect it visually; individual dense-text snapshots remain the full-res detail check.
3. **Phase 3 — Final Render (only after approval):**
   - Run plain `rustren render scene.json -o out.mp4` (web-ready default: CRF 22, `preset=fast`, `+faststart`) or `--final` (`CRF 18`, `preset=medium`) only when requested.
   - Verify with one command: `node scripts/verify-final.mjs out.mp4 --json-out verify.json` (runs `rustren qa --json` + `ffprobe`). Skip final re-snapshots if the full-duration draft contact sheet was already inspected clean.
   - **`grain` is Phase 3 opt-in only:** Do NOT add `grain` during testing/style preview, and do NOT add `grain` to clean/flat animations that do not need film texture. Never use `grain_mode: "fine"` on >30s videos.
4. **Anti-Metric-Chasing & Hard Stop:**
   - `gate`, `qa`, and `luma` checks are **smoke tests for fatal defects only** (blank/black frames, frozen frames, schema errors). Passing numeric checks does **NOT** mean the animation looks good.
   - Never loop trying to optimize `luma` or numeric scores. Cap automated technical fixes at **1–2 iterations**, then judge visually from the PNG/draft or ask the user.

## 2. The Golden Loop

```bash
# Phase 1: Style, layout & snapshots in ONE gate subprocess (no MP4, no grain)
rustren gate scene.json --allow-warnings --t 0.5,3,6 \
  --save-snapshots preview --error-format json
# inspect the returned snapshots[] PNGs individually (full-res)
# optional opt-in repair pass before validating:
#   rustren gate scene.json --fix --allow-warnings --t 0.5,3,6 --save-snapshots preview --error-format json
# text-only fallback: layout scene.json --samples 5 --diagnose --issues-only

# Phase 2: Fast Motion Draft
rustren render scene.json -o preview.mp4 --draft

# Phase 3: Final Render + Smoke QA
rustren render scene.json -o out.mp4
rustren qa out.mp4 --json
```

## 3. Commands Cheat Sheet

| Command | Purpose | Key flags |
|---|---|---|
| `validate <file>` | Schema + lint check (no render) | `--fix --in-place`, `--error-format json`, `--check-assets` |
| `gate <file>` | Schema + lint + blank probes + saved snapshots (1 process!) | `--allow-warnings`, `--t 0.5,3`, `--save-snapshots <dir_or.png>`, `--fix`, `--frames N`, `--max-video-cache-mb <N>`, `--video <mp4>`, `--error-format json` |
| `snapshot <file>` | Render PNG(s) at timestamps | `--t 0.5,3,6` (required), `-o` (`--sheet` only for user presentation) |
| `layout <file>` | Computed boxes/diagnostics as JSON | `--t 0.5,3`, `--samples N`, `--diagnose`, `--issues-only` |
| `render <file>` | Produce MP4 | `-o`, `--draft`, `--final`, `--crf`, `--preset`, `--composition` |
| `build <manifest>` | Multi-segment cached build | `-o`, `--draft`, `--final`, `--no-cache` |
| `examples` | List/print built-in working scenes | `<name>`, `--tag <tag>` |
| `capabilities` | Machine-readable engine features | none |
| `qa <video>` | Black/frozen frame & loudness smoke test | `--json` |
| `diff <a> <b>` | Pixel MAE or `--structural` JSON diff | `-t`, `--structural` |
| `doctor` | Verify binary, ffmpeg & skills | `--json` |
| `init [dir]` | Scaffold starter project (`2d`, `html`, `three`) | `--template`, `--force` |
| `update` | Self-update prebuilt binary, runtime & skills | `--check`, `--version`, `--force`, `--json` |

> **Update notices:** If MCP (`initialize`, `get_scene_summary`, `validate_scene`, `check_update`) or CLI reports `update_available`, briefly let the user know they can upgrade with `rustren update`. Never self-update without explicit user approval.

## 4. Minimal Scene (strict JSON)

Author strict JSON (`schema_version: "1.2"`, snake_case). Copy bundled fonts into the project's `assets/fonts/` and set `font_family` explicitly on every text layer:

```json
{
  "schema_version": "1.2",
  "canvas": { "width": 1080, "height": 1920, "fps": 30, "duration_secs": 5.0, "background": "#090D16" },
  "fonts": ["assets/fonts/Allo-Regular.otf", "assets/fonts/Allo-Bold.otf"],
  "layers": [
    {
      "type": "container",
      "name": "hero",
      "x": 90, "y": 760, "width": 900, "height": 320,
      "radius": 24, "background": "#111827",
      "layout": { "direction": "column", "padding": 40, "gap": 16 },
      "cascade_opacity": true,
      "animations": [
        { "property": "opacity", "from": 0, "to": 1, "start_sec": 0.2, "end_sec": 0.7, "easing": "ease_out" }
      ],
      "children": [
        {
          "type": "text",
          "name": "headline",
          "content": "Hello from rustren",
          "font_family": "Allo",
          "font_size": 64,
          "font_weight": "bold",
          "color": "#F8FAFC",
          "max_width": 820
        }
      ]
    }
  ]
}
```

Validate early with `rustren validate scene.json`.

## 5. Top DSL Gotchas (Prevent 90% of Errors)

1. **Do not invent fields.** Check [SCHEMA.md](SCHEMA.md) or `rustren capabilities` only if `validate` rejects a field. Layer objects reject `id`; use `name`.
2. **Absolute `x`/`y` keyframes:** Keyframes are absolute canvas/container coordinates, not offsets (`84 -> 78`, never `6 -> 0`).
3. **Flex container children:** Any child inside a `layout.direction = "row" | "column"` container that uses explicit `x`/`y` MUST set `"position": "absolute"`.
4. **`line_height` is a multiplier** (e.g., `1.35`), NOT pixels. Text inside a container needs `max_width`.
5. **Fade whole groups:** Set `"cascade_opacity": true` on containers to fade children together.
6. **Fonts must be bundled:** list local fonts in root `"fonts"` and set `"font_family"` on every text layer; system fallback fonts wrap/overlap differently on other machines.
7. **`scene3d` axes:** `node_transforms` deltas use glTF Y-up local axes (Sculta Z-up world delta `(dx, dy, dz)` becomes `(dx, dz, -dy)`); node/camera animations follow the layer timeline clock.
8. **`vector2d` timing:** Clipen receives `t` / `progress` and `vars.<key>`; compute animated/path positions directly from them (avoid sparse spline `curve_through` over linear vars). Clipen `text()` has no implicit stroke: use `| fill(...)`, or `| stroke(...)` explicitly; `outlines=false` starts `fill=none`.
   - `polyline([...], closed=true)` is required for `| fill(...)` to render (repeating the first vertex alone does not close the path).
   - Non-text primitives (`circle`, `rect`, `polyline`, etc.) inherit an implicit black stroke when only `| fill(...)` is used; append `| no_stroke()` for fill-only shapes.
9. **`audio[]`:** Always set `"trim_end_sec"` `<= canvas.duration_secs`.
10. **Inline SVG:** Use `"type": "svg"` with `src` containing an SVG that includes `viewBox="0 0 W H"`.
11. **Modular rigs & Lottie:** Split moving parts into nested containers with `pivot_x`/`pivot_y`; never hand-edit raw Lottie JSON (control curated `.json` via `progress` and `color_overrides`).
12. **9:16 safe zone:** Keep body text `>= 28px` and primary content within 15%–78% vertical height.

## 6. Genre Skills (Load Only When Relevant)

- `skills/simple-motion/SKILL.md` — flat 2D kinetic promos & Reels
- `skills/editorial-data/SKILL.md` — news reels, charts & lower-thirds
- `skills/product-showcase/SKILL.md` — SaaS/UI demos & terminal walkthroughs
- `skills/retro-print/SKILL.md` — risograph, halftone & vintage print (`grain_mode: "film"`)
- `skills/living-diorama/SKILL.md` — 2.5D photo depth & relighting (JSON)
- `skills/sketch-explainer/SKILL.md` — whiteboard/marker stroke-draw explainers
- `skills/stick-figure/SKILL.md` — stick-figure explainers & stories
- `skills/dark-story/SKILL.md` — shadow-puppet / cut-out rigging stories
- `skills/caption-clips/SKILL.md` — vertical karaoke caption clips
- `skills/lyric-video/SKILL.md` — LRC-synced lyric videos
- `skills/reanimate/SKILL.md` — reference video style dissection

## Changelog

- **2.5.0** (rustren 0.8.2, schema 1.2): added optional native GPU 3D backend (`--features gpu` enabled in desktop release builds) with Vulkan/Metal ray-query rendering, runtime dynamic loading with automatic CPU fallback, CPU/GPU shading parity fixes, and a fast GPU RGBA8 render path.
- **2.4.1** (rustren 0.8.1, schema 1.2): fixed Android/Termux `rustren update` linker64 path resolution + install writability pre-check, fixed portrait/narrow-FOV `studio_cyclorama` black-frame occlusion, and added `CYCLORAMA_TRANSPARENT_CONFLICT` lint warning.
- **2.4.0** (rustren 0.8.0, schema 1.2): added AMD `h264_amf` hardware encoding with 256x256 active probes, `--3d-backend auto|cpu|gpu` abstraction with optional `gpu` feature, optional `cef-rs-renderer` `web` sidecar layer with odd-dimension warning/safe even rounding, and Android/Termux `/system/fonts` fallback.
- **2.3.0** (rustren 0.7.2, schema 1.2): hardened 3D/MCP paths (ancestor script resolution, symlink guards, single-mesh humanoid, overlay layout noise), added DNS-rebinding SSRF defense, concurrent `RenderCacheGuard` sessions, FX/renderer hot-loop optimizations, QA `ebur128`/EOF freeze fixes, `h264_vaapi`, and hardened three-kit/Python skills.
- **2.2.0** (rustren 0.7.1, schema 1.2): added zero-clone onboarding (`rustren doctor`, `rustren init`), SHA-256 verified self-updater (`rustren update`), MCP `check_update` + inline PNG `snapshot_scene` / `snapshot_three` + `render_preview` + 6 structured editing tools (`patch_scene`, `update_layer`, etc.), and AI update-notice conventions.
- **2.1.0** (rustren 0.7.0, schema 1.2): added hybrid `skills/three-3d/SKILL.md` + `scripts/render_three.mjs` (`--workers`, GPU auto-detect), `out/<project>/` self-contained project layout convention, full-res single-frame snapshot check for diagrams/dense labels, inline CSS `style="..."` support, and `gate` overlap/clipping stage.
- **2.0.0** (rustren 0.6.1, schema 1.2): trimmed `SKILL.md` from ~47 KB to ~6 KB to cut agent-loop latency; kept 3-phase iteration gate, opt-in `grain`, anti-metric-chasing hard stop, top DSL gotchas, and pointers to `SCHEMA.md` / `schema.json`. Older entries moved to [CHANGELOG.md](CHANGELOG.md).
