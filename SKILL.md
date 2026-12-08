---
name: rustren
description: Render MP4 videos from declarative HTML or JSON scenes with the browserless `rustren` CLI (Rust, ffmpeg). Use when the user wants to generate, animate, preview, or debug a video (promo, explainer, captions, charts, motion comics from still images, vertical TikTok/Reels, lower thirds). Covers the author -> validate -> snapshot -> render loop. Don't use for full 3D game engines (experimental CPU `mesh3d` is opt-in via `--features exp-3d`), live streaming, or editing existing video timelines frame-by-frame in a GUI.
metadata:
  skill_version: "1.9.0"
  rustren_version: "0.6.1"
  schema_version: "1.2"
  renderer_version: "1.2"
---

# rustren — AI Agent Skill

`rustren` turns a text scene file into an MP4. No browser, no Chromium. You write the scene, check it cheaply, then render once.

Full field reference: [SCHEMA.md](SCHEMA.md) (JSON, human-readable), [schema.json](schema.json) (JSON Schema), and [HTML.md](HTML.md) (HTML DSL attribute reference).
- **Format choice**: prefer **JSON** as the primary format when you need 100% feature parity (2.5D world `camera`, `uv_warp`, `relight`, `depth_slot`, or typed SDKs); use **HTML** ([HTML.md](HTML.md)) for concise, token-efficient UI cards, explainers, captions, modular rigs, and Lottie scenes.
Working examples: [examples/](examples/).
Typed scene shapes: [sdk/typescript/rustren.d.ts](sdk/typescript/rustren.d.ts) and
[sdk/python/rustren_types.py](sdk/python/rustren_types.py) (both generated from `schema.json`; use
them in an editor to catch a misspelled field before running `validate`).

## 1. Prerequisites & Guardrails (read first)

> **MANDATORY 3-PHASE ITERATION GATE — Never burn time on full renders or polish before approval:**
> 1. **Phase 1 — Style & Layout (no MP4 render, no `grain`)**: run `rustren validate` (or `rustren gate --allow-warnings`) → `rustren snapshot --sheet` (3–6 key timestamps). Inspect the contact sheet and confirm style/composition with the user first.
> 2. **Phase 2 — Motion Draft (`--draft`)**: once style looks right, run `rustren render --draft` (or `rustren build manifest.json --draft`, 480p / ≤12fps / CRF 28 / ultrafast, grain auto-stripped) to verify motion, timing, and pacing in seconds.
> 3. **Phase 3 — Final Render (only after approval)**: do NOT run full-res render or `--final` (`--crf 18 --preset medium`) unless the user explicitly asks for final delivery. Add `grain` **only in Phase 3 and only if the visual style genuinely needs it** (e.g., retro/film/editorial)—not all animations need grain. Never set `grain_mode: "fine"` on >30s videos (it explodes H.264 bitrate 5–10×).
> 4. **Anti-Metric-Chasing & Hard Stop**: `gate`, `qa`, and `luma` checks are **smoke tests for fatal defects only** (blank/black frames, frozen frames, schema errors)—passing numeric checks does **NOT** mean the animation looks good. Never loop trying to optimize `luma` or numeric scores. Cap automated technical fixes at **1–2 iterations**, then judge visually from the PNG/draft or ask the user.

> **CRITICAL GUARDRAIL — Always check the latest schema first:** Do NOT guess field names from memory. Before authoring a scene, check [schema.json](schema.json) / [SCHEMA.md](SCHEMA.md) or run `rustren capabilities` (for remote API, fetch `https://nvm.web.id/rustren/llms.txt`).
>
> **Top 6 Schema Gotchas:**
> 1. `line_height` is a **multiplier** (e.g., `1.35`), NOT pixels.
> 2. Inside a `container`, any child using explicit `x`/`y` MUST set `"position": "absolute"` (otherwise Taffy flexbox ignores `x`/`y`).
> 3. `container` fill uses `background` (not `color`).
> 4. `wave_warp` uses `wavelength` (not `frequency`).
> 5. `text_animator` uses `mode: "char" | "word"` (not `unit`).
> 6. `matte_layer` is an **inline Layer object** (not a string ID).

> **Source of truth — `rustren capabilities`:** run it for the machine-readable list of supported elements, styles, layout, animation and HTTP API contracts. Do not copy that list from memory. Highlights in the current engine: `scale_x`/`scale_y` + custom `pivot_x`/`pivot_y`, `text_animator` (per-char/word stagger), multiline `line_height` & `anchor: "center"` without `max_width`, `clip_feather`, `wave_warp`, windowed anti-OOM `video` decoder (`playback_rate`, `loop`, `focal_x`/`focal_y`, `luma_key`), `rustren qa` automated MP4 audit, and HTTP API `POST /snapshot` + `POST /layout`.

```bash
rustren --version          # binary present?
ffmpeg -version            # required; ffprobe also needed for `video` layers
rustren capabilities       # JSON: supported elements, easings, animation properties, schema version
```

If `rustren` is not on PATH, build it: `cargo build --release` (binary at `./target/release/rustren`).
Always run `rustren capabilities` before using a feature you are unsure about. It is the source of truth.

### Version check (do this once per session)

This skill was written for the versions in the frontmatter (`metadata:` block at the top of this file): `rustren_version`, `schema_version`, `renderer_version`.

```bash
rustren --version                                   # compare with metadata.rustren_version
rustren capabilities | grep -E '"(renderer|schema)_version"'   # compare with metadata.*_version
```

- **Same versions**: trust this file.
- **Installed rustren is newer** (higher `schema_version` or `renderer_version`): this file may be missing features or describe old behavior. Prefer `rustren capabilities`, [schema.json](schema.json), and `rustren validate` output over this file when they disagree, and tell the user the skill looks outdated.
- **Installed rustren is older** (lower than the frontmatter): features described here may not exist. Rely on `rustren capabilities` and tell the user to upgrade.
- If a command or flag in this file errors with "unexpected argument", run `rustren <command> --help` and follow that instead.

Versioning scheme of this file (`skill_version`): bump the patch for wording fixes, the minor for new recipes or sections, the major when the workflow or commands change incompatibly. Changes are recorded in the changelog at the bottom.

## 2. The golden loop (always follow this order)

Never go straight to `render`. A render can take many seconds; `gate` and `snapshot` take milliseconds.

```bash
# 0. Start from a known-good template instead of guessing the scene shape
rustren examples --tag basics && rustren examples minimal-html > scene.html

# --- PHASE 1: Style & Layout (no grain, no MP4 render yet) ---
# 1. Smoke test: schema, capabilities, lint, and blank-frame probes (exit 1 on FAIL)
rustren gate scene.html --allow-warnings

# 2. Look at key moments as PNG (cheap). Use a contact sheet for several timestamps.
rustren snapshot scene.html --t 0.5,3,6 --sheet -o sheet.png

# 3. If something looks wrong, get exact geometry instead of guessing
rustren layout scene.html --t 3 --diagnose

# --- PHASE 2: Motion Draft (after style/layout looks right) ---
# 4. Fast motion/cadence preview (480p / <=12fps / CRF 28 / ultrafast / grain stripped)
rustren render scene.html -o preview.mp4 --draft

# --- PHASE 3: Final Render (only after user approves style & motion) ---
# 5. Add optional `grain` only if the style needs it, then render full quality
rustren render scene.html -o out.mp4 --profile

# 6. Smoke-test final MP4 (black frames, frozen frames, EBU R128 loudness & clipping)
rustren qa out.mp4 --json
# (or fold this into the gate: rustren gate scene.html --video out.mp4)
```

Rules for the loop:
- **Stop at Phase 1 first**: confirm style, typography, and composition from the PNG contact sheet before rendering any MP4.
- **`grain` is Phase 3 opt-in only**: do not add `grain` during testing/style preview, and do not add `grain` to clean/flat animations that do not need film texture.
- **Never chase numbers (`luma` / `gate` / `qa`)**: `gate` and `qa` only catch fatal defects (blank/black frames, frozen frames, broken schema). Passing them does **not** mean the animation looks good. Cap technical fix loops at **1–2 tries**, then evaluate visually or show the user.
- `gate` fails on **any** lint warning by default; pass `--allow-warnings` to downgrade lint to WARN while iterating.
- `validate` exit code `0` means valid. Warnings do not fail it. Read them anyway and fix those that affect the result (see section 6).
- `snapshot` requires `--t` (comma-separated seconds). Without `--sheet` and with several timestamps, `-o` is treated as a directory/prefix.
- Look at the PNG (open the image) after every meaningful change. Do not claim a scene "looks right" without viewing a snapshot.
- Snapshot the **climax / transition moments**, not only `t=0`. Animations that start later are invisible at `t=0`.

## 3. Commands cheat sheet

| Command | Purpose | Key flags |
|---|---|---|
| `validate <file>` | Lint without rendering | `--strict-determinism`, `--composition <name>`, `--error-format json`, `--fix` (+`--in-place`), `--ignore-unknown`, `--check-assets` |
| `gate <file>` | One-command gate: schema + capabilities + lint + frame probes, optional video QA | `--frames N`, `--allow-warnings`, `--video <mp4>`, `--composition`, `--error-format json` |
| `snapshot <file>` | PNG of one or more timestamps | `--t 1.5,5` (required), `--sheet`, `--cols N`, `-o` |
| `layout <file>` | Computed boxes + text sizes as JSON | `--t <sec>`, `--diagnose` (overlap/clip/overflow) |
| `render <file>` | Produce MP4 | `-o`, `--draft` (480p / <=12fps / crf=28 / ultrafast), `--final` (`crf=18`, `preset=medium` mastering), `--crf` (default `22`), `--preset` (default `fast`), `--profile`, `--composition` |
| `build <manifest>` | Multi-segment MP4 build with SHA-256 segment cache | `-o`, `--draft`, `--final`, `--no-cache`, `--crf`, `--preset`, `--composition`, `--error-format json` |
| `capabilities` | Supported features as JSON | none |
| `examples` | List built-in copy-ready scenes, or print one | `<name>`, `--tag <tag>`, `--error-format json` |
| `watch <file>` | Re-render the active frame to PNG on every save | |
| `diff <a> <b>` | Pixel MAE at time `t`, or a path-level scene-graph diff with `--structural` (no render) | `-t`, `--threshold`, `--structural`, `--out`, `--error-format json` |
| `qa <video>` | Audit rendered MP4 (black/frozen frames, EBU R128 loudness & peak) | `--json` |
| `beats <audio>` | Detect beat timestamps in seconds | use to sync cuts to music |
| `serve` / `mcp` / `studio` / `preview` | HTTP API, MCP stdio server, browser studio | see README |

### Public 44-Asset Visual & CC0 Audio Catalog (Zero Local Files Needed)
Fetch `https://nvm.web.id/rustren/studio/assets/catalog/catalog.json` to discover 44 ready-to-use URLs (`https://nvm.web.id/rustren/studio/assets/catalog/media/...` & `audio/...`) that `rustren` downloads and caches automatically:
- **8 Neutral 3D/Glass Backdrops** (`bg-*`) — tintable behind typography via `blend_mode`.
- **6 Animated 720p Video Loops** (`vid-*`, 2.5s H.264) — use as `video` layer with `loop: true` + `blend_mode: "screen"` (`vid-light-leak`, `vid-bokeh-drift`, `vid-film-burn`) or `track_matte: "luma"` (`vid-ink-wipe`, `vid-smoke-reveal`, `vid-diagonal-blinds`).
- **20 CC0 1.0 Audio Assets** (`16 SFX + 4 Music Beds`, MP3) — add to `audio[]` synced to transition timestamps for instant broadcast polish.

### Modular Rig Kit & Curated Lottie Authoring Rules
- **Modular Rigs (`include` components + `Container`)**: Avoid stuffing an entire character or diagram into one static `<svg>`. Split moving parts (head, eyes, arms, wave nodes) into nested unclipped `<container>`s with `pivot_x`/`pivot_y` and `expr` (`sin`/`cos`) — unclipped containers propagate `parent_transform` directly without clipping or bilinear blur. JSON components use `{"type": "include", "src": "part.json"}` (optional `vars`); HTML uses `<include src="part.html">`. See reusable templates in `examples/components/rig_*.html`.
- **Curated Lottie Policy (Read-Only)**: Never hand-author or edit raw Bodymovin Lottie JSON. Reference curated `.json` assets (or export via **LottieFiles Creator MCP** `https://creator.mcp.lottiefiles.com/mcp`) and customize them via `progress` (animatable `0.0..1.0` to scrub/sync to beats) and `color_overrides` (`{ "sid_or_nm_or_#rrggbb": "#38BDF8" }`).
- **Radial Gradients & Series Transitions**: Use `radial-gradient(circle at X% Y%, ...)` (or `cx`/`cy`/`fx`/`fy`/`r`) on `Circle`/`Rect`/`Container`, and `<container timeline="series" transition="fade|pan-up|pan-left|iris" transition-duration="0.6">` for one-line inter-scene transitions.

Responsive output: define `<profiles>` in the scene (e.g. `portrait` 1080x1920, `square` 720x720) and pass `--composition portrait` to `validate`, `snapshot`, `layout`, `render`.

Faster renders: `--preset veryfast` (or `ultrafast`) trades file size for speed. Hardware H.264 encoding (`h264_nvenc`, `h264_videotoolbox`, `h264_qsv`) is auto-probed by default and falls back cleanly to `libx264` if no working GPU encoder is present; set `RUSTREN_HW_ENCODER=off` to force CPU `libx264`.

## 4. Minimal scene (HTML)

The root tag is `<scene>`, **not** `<html>`. Layout uses attributes (`x`, `y`, `width`, `layout`, `padding`, `gap`...), **not** CSS `style="..."`. See [HTML.md](HTML.md) for the full attribute table and JSON-only features.

```html
<scene width="1280" height="720" fps="30" duration="5.0" background="#0F172A">
  <container x="200" y="240" width="880" height="240" radius="16"
             background="#1E293B" layout="column" padding="24" gap="12">
    <text font-size="40" color="#FFFFFF" font-weight="bold" max-width="832">
      Hello from rustren
      <animate property="opacity" from="0" to="1" start="0.2" end="0.8" easing="ease_out" />
    </text>
  </container>
</scene>
```

Supported tags: `scene`, `profiles`, `profile`, `fonts`, `font`, `audio-tracks`, `audio`, `container`, `rect`, `circle`, `text`, `image`, `svg`, `video`, `waveform`, `lottie`, `animate`.

`<animate>` can be a child of the layer it animates, or a sibling that names it with `target="<id>"` (give the layer an `id`).

### Start from a known-good scene

Do not hand-write a scene from memory when a template exists. List the built-in examples and copy
the closest one, then edit it:

```bash
rustren examples                      # names + descriptions + tags
rustren examples --tag animation      # filter by tag
rustren examples effects-particles > scene.html   # print source to a file
```

Each printed example is compiled and validated by a test at build time, so the shape is current:
copying one is cheaper than guessing and cheaper than recovering from a schema error.

## 5. Rules that prevent most failures

1. **Do not invent fields or tags.** Unknown fields are rejected by `validate`. If unsure, check [SCHEMA.md](SCHEMA.md) or `rustren capabilities`.
2. **Z-order is document order**: first element is at the bottom, last is on top.
3. **Text in a container needs a max width** (`max-width` in HTML, `max_width` in JSON) so wrapping and height estimation are correct.
   - Naming: JSON fields are `snake_case`. In HTML prefer `kebab-case` attributes (`font-size`, `max-width`, `cascade-opacity`, `letter-spacing`); copy the spelling used in [examples/](examples/).
4. **Layering inside a `container`**: flex layout stacks children. For overlays (image + banner + effect lines on the same area) set `position="absolute"` with `x`/`y` on each overlapping child. Inside a container, absolute `x`/`y` are relative to that container, not the canvas.
5. **Animating `width`/`height` inside a container** (progress bars): the rect needs `position="absolute"`, `x=0`, `y=0` or flex layout overrides it.
6. **Time**: animation `start`/`end` are in seconds on the global clock unless the container has `timeline="local"` or `"series"`. Layer `end` is inclusive; for a hard cut use `next_start - 1/fps`.
7. **Fade whole groups**: container `opacity` does not cascade by default. Set `cascade-opacity="true"` (HTML) / `"cascade_opacity": true` (JSON) on the container (and nested containers) to fade a whole scene together.
8. **Missing assets fail the render** with a non-zero exit code (`image`, `video`, `svg`, `audio`, `fonts`). Prefer local paths. Remote URLs are fetched with SSRF protection and are flagged by `validate --strict-determinism`.
9. **Cache-friendly authoring** (faster renders): see the "Cache-aware authoring" section below for the full checklist. Short version: static backgrounds first, animate `opacity`/`x`/`y`/`rotation`, reuse identical `src` strings, and check `render --profile`.
10. **Safe sizes for 9:16 (1080x1920)**: keep body text >= 28px and keep raw `y` inside the 15%–78% vertical safe band (`SAFE_ZONE_9_16`). `validate` warns on `font_size < 14` (landscape) or `< 26` (9:16).
11. **Avoid the 7 silent DSL traps (caught by `validate` & HTML compiler)**:
    - `Circle`: animate `cx`/`cy` for absolute center motion (`x`/`y` on `Circle` is an additive offset; triggers `CIRCLE_XY_ANIMATION`).
    - `x`/`y` keyframes are **absolute**, not offsets: a 6 px settle on a layer at `y: 78` is `84 -> 78`, never `6 -> 0`, or the layer snaps to the canvas edge (`POSITION_KEYFRAME_AT_ORIGIN`).
    - `Container` flex children: set `position: "absolute"` if using static `x`/`y` (`cx`/`cy`), or flex layout ignores them (`FLEX_CHILD_XY_IGNORED`).
    - `audio[]`: always set `trim_end_sec <= canvas.duration_secs` (`trim-end` in HTML) or muxed container duration can extend past the canvas (`AUDIO_MISSING_TRIM_END`).
    - Centered `Text` with `max_width`: pair centered `anchor` (`center` / `top_center` / `bottom_center`) with `text_align: "center"` (`TEXT_ANCHOR_VS_ALIGN`).
    - Inline `<svg>` with `width`/`height`: always include exact camelCase `viewBox="0 0 W H"` (`SVG_MISSING_VIEWBOX`); external `.svg` files must also include `xmlns="http://www.w3.org/2000/svg"`.
    - HTML `<path>`: always place `<path>` inside an `<svg viewBox="...">` element (orphan `<path>` outside `<svg>` is a compile error).
12. **`Lottie` timing**: `Lottie` layers evaluate against the **global scene clock (`time_sec`)**, not `t - start_sec`. For multi-shot scenes starting after `t=0`, offset Lottie keyframes by `start_sec * fps` or drive `progress` / `AnimProperty::Progress`.

## 6. Reading `validate` output

Typical warnings and the fix:

| Warning | Fix |
|---|---|
| `font_size < 14px` | Raise font size (unless it is decorative). |
| `text inside container missing max_width` | Add `max-width` (HTML) / `max_width` (JSON) equal to container width minus padding. |
| low contrast | Change text/background colors. |
| out-of-canvas bounds | Run `layout --diagnose`, then move or resize. |
| remote URL / empty `fonts` / `repeat=infinite` (only with `--strict-determinism`) | Use local assets, bundle fonts, use finite repeats. |
| `CIRCLE_XY_ANIMATION` | Animate `cx`/`cy` instead of `x`/`y` for absolute `Circle` center motion (or wrap in a `<container>` for relative offsets). |
| `POSITION_KEYFRAME_AT_ORIGIN` | `x`/`y` keyframes are absolute: for an offset of `d` px animate `base+d -> base`, not `d -> 0`. |
| `FLEX_CHILD_XY_IGNORED` | Add `position="absolute"` on the container child to honor static `x`/`y` (`cx`/`cy`), or remove static coords and use flex alignment/gap. |
| `AUDIO_MISSING_TRIM_END` | Set `trim_end_sec <= canvas.duration_secs` (`trim-end` in HTML) on every audio track. |
| `TEXT_ANCHOR_VS_ALIGN` | Add `text_align: "center"` (`text-align="center"` in HTML) when using a centered `anchor` with `max_width`. |
| `SVG_MISSING_VIEWBOX` | Add exact camelCase `viewBox="0 0 W H"` on the opening `<svg>` tag so `width`/`height` scaling works. |

## 7. Recipe: dramatize existing still images (motion comic / slideshow / Ken Burns)

Goal: make still pages or panels feel cinematic without redrawing them.

Structure per beat (repeat for each image):
- A `container` the size of the canvas with `clip="true"` (acts as the "window").
- An `image` inside with `fit="cover"`, larger than the window, absolutely positioned.
- `animate` its `scale` and `y`/`x` to pan and zoom. Use `easing="ease_out"` for settling moves, `easing="spring"` for punchy impacts.
- Fade the window's `opacity` in/out to cross-fade between beats.

Drama toolkit (check property and easing names against `rustren capabilities`):
- **Camera shake**: several short `animate` blocks on the window's `x` (for example `0 -> -14 -> 12 -> -8 -> 0`, ~0.08s each). Add `rotation` for extra violence.
- **Impact flash**: a full-canvas white `container` whose `opacity` jumps `0 -> 1` in ~0.04s then eases back to `0` over ~0.3s.
- **Speed lines**: an `svg` with radial `<path>` strokes, fade its `opacity` in on the beat.
- **Banner text**: a semi-opaque dark `container` strip with large bold `text`, `scale` from 1.4 to 1.0 with `spring`.
- **Letterbox**: two thin dark `rect`s at top and bottom, drawn last, with subtitles inside the bottom bar.
- **Beat drop**: a short black beat with a single line of centered text before the climax.
- **Audio**: add `<audio-tracks>` containing `<audio src="track.mp3" start="0" volume="0.8" />` entries for music and effects. Use `rustren beats track.mp3` to place cuts on beats.

Performance note for big images: a full-canvas `image` with `fit="cover"` that fully covers the canvas takes a faster single-pass path. Images smaller than the canvas use a clipped single-pass path. Keep source images near the output resolution when possible; very large sources cost more per frame.

Copyright: only animate images the user owns or is licensed to use. Ask the user to supply them; do not scrape.

## 8. Recipe: explainer / promo / captions

- Sequence scenes with a parent `container timeline="series"` and give each child a `duration`; no manual start math.
- Reuse components with `include` (supports `{{var}}` and `{{var|default}}`, max depth 8):
  - HTML: `<include src="card.html" bg="#1E293B" label="Metric A" />`
  - JSON: `{ "type": "include", "src": "card.json", "vars": { "bg": "#1E293B", "label": "Metric A" } }`
- Particles & experimental 3D:
  - `particles` is built-in (`shape: "circle" | "rect" | "confetti"`, `count`, `seed`, `speed`, `gravity`, `colors`).
  - `mesh3d` (CPU software 3D primitives & `.glb`/`.gltf`) is **opt-in** via `cargo build --features exp-3d`; check `rustren capabilities` for `"mesh3d": true` before using it.
- **`echo` trail effect**: adds motion smear echoes behind animated layers:
  - HTML: `echo-count="4" echo-step="0.1" echo-decay="0.5" echo-threshold="3.0"`
  - JSON: `"echo": { "count": 4, "step_sec": 0.1, "decay": 0.5, "threshold": 3.0 }`
- **Per-side margins/padding/gaps**: use `margin_top`, `margin_right`, `margin_bottom`, `margin_left` on layers; `padding_top`, `padding_right`, `padding_bottom`, `padding_left`, `row_gap`, `column_gap`, `flex_wrap` on containers.
- **Extra blend modes**: `blend_mode` supports `color_dodge`, `color_burn`, `hard_light`, `soft_light`, `exclusion` (plus `normal`, `multiply`, `screen`, `overlay`, `darken`, `lighten`, `difference`).
- Staggered lists: `stagger` (HTML) / `stagger_secs` (JSON) on the container.
- Rich text: `spans` with per-span color, `letter_spacing`, color emoji. Typewriter and glow effects exist; see `examples/glow_and_typewriter_demo.html`.
- Data visuals: see `examples/charts_2d_showcase.html`, `examples/blocks_data_showcase.html`.

Look in [examples/](examples/) first and copy the closest file instead of writing from scratch.

## 9. Debugging playbook

| Symptom | Do this |
|---|---|
| Only text appears, images missing or misplaced | Overlapping children need `position="absolute"`; check `src` path; run `layout --t <sec>`. |
| Text clipped or overlapping | `layout --t <sec> --diagnose`; add `max_width`; reduce font size. |
| Animation not visible | Snapshot at a time inside its `[start, end]`; check the property name against `capabilities`. |
| Render is slow | `render --profile`; look at the top layers; use `--preset veryfast`; try `RUSTREN_HW_ENCODER=auto`; keep sources near output resolution. |
| Render fails immediately | Read stderr: usually a missing asset path, unknown field, or `ffmpeg` not on PATH. |
| Output differs from before | `rustren diff old.html new.html --t <sec>`. |

## 10. Cache-aware authoring (faster renders, same output)

`rustren` caches aggressively (static background prefix, blurred layers, SVG raster/tree, asset store, glyph cache, and whole-frame dedup). See the single authoritative cache table in [SCHEMA.md — Cache Engine](SCHEMA.md#cache-engine-keys--how-to-write-cache-friendly-json).

How to verify it worked:

```bash
rustren render scene.html -o out.mp4 --profile
```

`--profile` prints hit/miss counts per cache and the slowest root layers (cumulative CPU time). Typical reading:
- Low hit rate on a cache means one of the "avoid" rows above applies to the top layers. Fix those first.
- One root layer dominating CPU time is usually a very large `image`, a heavy `blur`, or an animated SVG. Reduce source size, simplify, or split static from animated parts.
- `static_prefix_skipped: 0/N` means no static prefix was detected; move static layers to the top of the list.

Cache-friendly trade-off: do not contort the creative design to chase hit rates. Only restructure when `--profile` shows a real bottleneck.

Asset downloads are cached on disk (`--cache-dir`, default `.rustren_cache`). Reuse the same cache directory across runs; do not commit it.

## 11. Machine interfaces

- **CLI**: every command above; use exit codes (`0` ok, non-zero failure).
- **MCP**: `rustren mcp <scene>` starts a stdio JSON-RPC server (Model Context Protocol) so an agent can close the whole loop without shelling out. Actions (`add_layer`, `remove_layer`, `add_animation`) are written back to disk atomically, and sensor/execution tools (`validate_scene`, `snapshot_scene`, `inspect_layout`, `diff_scenes`, `render_video`) let the agent verify what it changed. Available in every build (no `pro` gate). Typical agent loop: `get_scene_summary` → `add_layer` / `add_animation` → `validate_scene` → `inspect_layout(diagnose: true)` → `snapshot_scene(sheet: true)` → `render_video`.
- **HTTP API (`rustren serve`)**: Single-node async render server (`Authorization: Bearer <API_KEY>` or `x-api-key: <API_KEY>`). Supports zero-encode QA before queuing a full MP4:
  ```bash
  # Zero-encode layout diagnostics & PNG contact sheet
  curl -sS -X POST "$BASE_URL/layout" -H "Authorization: Bearer $API_KEY" -H "Content-Type: application/json" -d '{"scene": <Scene>, "time": 2.0}'
  curl -sS -X POST "$BASE_URL/snapshot" -H "Authorization: Bearer $API_KEY" -H "Content-Type: application/json" -d '{"scene": <Scene>, "times": [0.5, 2.0, 4.0], "sheet": true}' -o sheet.png
  # Queue MP4 render -> poll GET /jobs/:id -> download GET /jobs/:id/video
  curl -sS -X POST "$BASE_URL/jobs" -H "Authorization: Bearer $API_KEY" -H "Content-Type: application/json" -d @scene.json
  ```
- **Discovery**: `rustren capabilities` (JSON), [schema.json](schema.json) (JSON Schema).

## 12. Output etiquette for agents

- Tell the user the exact output path and show a snapshot or contact sheet, not only "done".
- Report what you actually ran and its result. If `validate` printed warnings you chose not to fix, say so.
- Do not commit generated MP4/PNG files unless asked.

## 13. Machine-readable validate output (AI / CI)
For agents and CI, avoid parsing plain-text warnings. Use the structured modes:

```bash
# Structured result on stdout: {valid, warnings:[{code,path,message,fix,affected_paths}], ...}
rustren validate scene.json --error-format json

# Auto-fix safe authoring mistakes (px units, named colors, position->anchor)
rustren validate scene.json --fix            # print fixed JSON to stdout
rustren validate scene.json --fix --in-place # rewrite the file
rustren validate scene.html --fix --in-place # same for HTML scenes (attributes only)

# JSON-scope unknown fields fail with exit code 2 (and an {valid:false,error:{...}} payload)
# render/snapshot/layout and pixel `diff` enforce the same unknown-field gate, so a green
# validate cannot turn into a silently wrong render. `diff --structural` compares raw JSON
# trees and intentionally skips schema field checks.

# render / snapshot / diff also take --error-format json:
#   render   -> {ok, output, canvas, frames, elapsed_secs} (progress moves to stderr)
#   snapshot -> {ok, output, times, count, elapsed_secs}
#   diff     -> {ok, t, mae, rmse, changed_pixels_pct, threshold, out}
#   gate     -> {ok, verdict, elapsed_secs, stages:[{stage,status,detail}]} (exit 1 on FAIL)
#   diff --structural -> {ok, changed, added, removed, total} (no render; exit 1 if any)
# layout already prints JSON; its flag only switches error payloads.
# Error payload shape on every command: {ok:false, valid:false, error:{code,message}}.
# Scene errors exit 2 (invalid_scene, unsupported_format, unknown_example*);
# I/O and runtime errors exit 1 (input_error, missing_asset, render_failed, ...).
rustren render scene.json -o out.mp4 --error-format json
rustren snapshot scene.json -t 1,3 -o frames/ --error-format json
rustren diff a.json b.json --error-format json
rustren gate scene.json --error-format json
rustren diff a.json b.json --structural --error-format json

# Example catalog as JSON: {count, tags, examples:[{name,description,format,tags}]}
rustren examples --error-format json
# Single example including its source: {name,format,tags,source,...}
rustren examples minimal-html --error-format json
```

Stable warning `code` values: `font_size`, `end_sec`, `missing_max_width`, `out_of_canvas`,
`low_contrast`, `missing_asset`, `determinism_remote_url`, `determinism_system_fonts`,
`determinism_infinite_repeat`, plus HTML source checks `unparsed_attribute` (`x="100px"` is
silently dropped at parse time) and `missing_root_tag` (no `<scene>`, so the canvas silently
falls back to 1280x720 @ 5s).
Each warning carries a `path` (e.g. `layers[3].children[0]`, or `rect[0].x` for HTML), an optional
`fix` suggestion, and `affected_paths`: every offending node when one warning groups more than
three of them (empty for single-node warnings, where `path` is the node). HTML source warnings
put `line L, column C` at the start of `message`, so do not parse that prefix as part of the
text.

Compile errors are actionable too: JSON type errors name the field path and source position
(`at \`canvas.width\` (line 1, column 20)`), JSON syntax errors report line/column, and HTML
errors point at the offending tag (`line 2, column 3: <include> is missing a src attribute`).

## Changelog

- **1.9.0** (rustren 0.6.1, schema 1.2): enforced 3-phase iteration gate (Style & Layout → `--draft` Motion Check → Final Render), made `grain` Phase-3 opt-in only, added anti-metric-chasing / hard-stop rules for `gate`/`qa`/`luma`, added `HTML.md` DSL reference, and clarified JSON vs HTML format choice.
- **1.8.0** (rustren 0.6.1, schema 1.2): added `skills/reanimate/` — a style-dissection toolkit (`probe.py`: cuts, per-shot palette, motion, beat BPM, labelled contact sheet; `style.md` + `style-check.md` templates) that turns a local reference into an original scene in the same style. Orthogonal to the genre skills: it supplies style, a genre skill supplies form. Also added a reanimate test step to CI.
- **1.7.1** (rustren 0.6.1, schema 1.2): added the `POSITION_KEYFRAME_AT_ORIGIN` lint. `x`/`y` keyframes are absolute coordinates, but a settle is easy to write as an offset (`6 -> 0` on a layer whose `y` is 78) — legal per schema, renders, and silently teleports the layer to the canvas edge. `validate`/`gate` now warn and print the absolute pair to use. Documented as the seventh silent DSL trap.
- **1.7.0** (rustren 0.6.1, schema 1.2): added `rustren gate` (schema + capabilities + lint + blank-frame probes + optional video QA in one command; lint warnings FAIL by default, `--allow-warnings` downgrades to WARN) and `rustren diff --structural` (path-level scene-graph diff with no render, exit 1 on any change). README now documents `build`, `gate`, `--structural` and the `release-fast` iteration build; corrected the rig note to `include` components (there is no `IncludeLayer`).
- **1.6.1** (rustren 0.6.1, schema 1.2): added `rustren build` multi-segment manifest compiler + SHA-256 segment cache, native `audio_mastering` (`loudnorm`) & `duck_by` sidechain ducking, real PCM `Waveform.audio_src`, native `Caption` & morphable `Path` layers, cross-layer `parent`, official Python/TS SDK builders, and pit-of-success delivery defaults (`grain_mode="film"`, `crf=22`, `preset=fast`, `+faststart`, `--final`, `FINE_GRAIN_HIGH_BITRATE` lint, Mandatory Iteration Gate).
- **1.6.0** (rustren 0.6.0, schema 1.2): added `rustren render --draft` (480p / <=12fps / CRF 28 / ultrafast preview via uniform scene-level scaling with `--crf`/`--preset` override precedence), documented the 6 silent-failure diagnostics (`CIRCLE_XY_ANIMATION`, `FLEX_CHILD_XY_IGNORED`, `AUDIO_MISSING_TRIM_END`, `TEXT_ANCHOR_VS_ALIGN`, `SVG_MISSING_VIEWBOX`, and HTML orphan `<path>` rejection), aligned JSON radial `gradient` (`cx`/`cy`/`r`/`fx`/`fy`) across `schema.json`/`lint.rs`/SDKs, documented global `Lottie` timing, and updated the Genre Skills Router for `stick-figure` and `dark-story` toolkits.
- **1.5.0** (rustren 0.6.0, schema 1.2): documented the 2.5D `world` camera (presets incl. `whip_left` / `whip_right`, `space`, `depth_slot`), velocity-driven `motion_blur`, `uv_warp` / `relight` living raster, Lottie upgrades, `grain_mode`, echo `tint_colors`, and routed flat kinetic promo work to `skills/simple-motion/SKILL.md`.
- **1.4.1** (rustren 0.5.1, schema 1.1): added longitudinal `wave_warp` axes (`stretch_x`, `stretch_y`) for rubber-band stretched typography and full `font_weight` support (`thin`..`black` and numeric `100`..`900`).
- **1.4.0** (rustren 0.5.0, schema 1.1): added non-uniform `scale_x`/`scale_y` + custom `pivot_x`/`pivot_y`, per-character/word `text_animator`, multiline `line_height` & `anchor: "center"` without `max_width`, `clip_feather`, `wave_warp`, anti-OOM windowed `video` decoder (`playback_rate`, `loop`, `focal_x`/`focal_y`, `luma_key`), transparent PNG premultiply alpha, HTTP API `GET /` & `/llms.txt` discovery + `POST /snapshot` & `POST /layout`, and installer auto-setup of `~/.claude/skills/rustren/SKILL.md`.
- **1.3.0** (rustren 0.4.0, schema 1.1): agent autonomy pass. MCP now actuates (scene actions are
  written back to disk atomically) and senses (`validate_scene`, `snapshot_scene`, `inspect_layout`,
  `diff_scenes`, `render_video`), and is available in every build (no `pro` gate). Asset paths
  resolve identically in `validate --check-assets`, `snapshot`, `layout`, `diff` and `render` (scene
  directory first, then cwd). `data-composition-variables` defaults are applied by the HTML compiler,
  so files like `examples/cuboid_carousel.html` compile straight from the CLI. The HTML linter flags
  silently-dropped snake_case attributes (e.g. `font_size`) and `--fix` renames them to kebab-case.
- **1.2.0** (rustren 0.4.0, schema 1.1): v0.4.0 release — dual AGPL-3.0-only / Commercial license, full engine enabled by default (`default = ["pro"]`), `rustren fix`, source maps, structured JSON diagnostics, `rustren examples`, SDK parity generator, shorthand hex colors, and opt-in `--features exp-3d` (glTF/GLB + UV texture + Blinn-Phong).
- **1.1.4** (rustren 0.3.1, schema 1.1, experimental): `exp-3d` Phase 2. `Mesh3d` layers can now
  load a local `.glb`/`.gltf` model via `src` (`Texture`/UV via `texture`), with `Mesh::from_gltf_bytes`
  extracting positions, `TEXCOORD_0` UVs and indices, synthesising smooth normals when the file has
  none, and normalizing the bounding box into the unit cube. Models are parsed once per scene in
  `AssetStore` (never per frame), and textures decode once behind a `OnceLock` cache. Shading is now
  Blinn-Phong (ambient + diffuse + specular + rim light) with perspective-correct bilinear UV
  sampling, replacing the old half-Lambert term; the vertex format gained `uv`. All of this stays
  behind `#[cfg(feature = "exp-3d")]` and is CPU-only and deterministic. `schema.json` documents
  `texture` (SDK types regenerated).
- **1.1.3** (rustren 0.3.1, schema 1.1): closed four gaps where `validate` passed but a render
  failed or lied. `parse_hex_color` now expands CSS shorthand `#RGB`/`#RGBA`, which `schema.json`
  already allowed, so `"#FFF"` renders instead of failing after a green validate (and `--fix`
  normalizes shorthand to 6/8 digits). `render`, `snapshot`, `layout` and `diff` now run the same
  unknown-field gate as `validate` (exit 2), instead of silently ignoring a misspelled field.
  A missing audio file now fails before ffmpeg spawns with `audio file not found: <path>`, rather
  than surfacing later as `Failed to write RGBA frame to ffmpeg stdin / Broken pipe`; `render`
  also pre-checks every local asset before rendering. `render`,
  `snapshot` and `diff` gained `--error-format json` (`layout` uses it for errors only, since it
  already prints JSON), and every command now reports a missing input file as an `input_error`
  payload when JSON format is requested. JSON error payloads now share one envelope,
  `{ok:false, valid:false, error:{code,message}}`, and diff emits a single verdict document on
  stdout instead of a summary plus a separate error. `render`/`snapshot`/`layout` failures use
  exit 2 for an invalid scene and exit 1 for I/O or render-runtime failures. Separately, Studio now
  handles `mesh3d` layers (label plus drag offset and scale), so `--features pro,exp-3d` compiles
  again.
- **1.1.2** (rustren 0.3.1, schema 1.1): the SDK types are now generated from `schema.json`
  (`scripts/gen_sdk.py`) instead of hand-maintained, and `tests/sdk_parity.rs` fails `cargo test`
  when either SDK file drifts from the schema. `RustrenScene.canvas`, `profiles` and `audio` now
  have real types (`Canvas`, `Record<string, CompositionProfile>`, `AudioTrack[]`) instead of
  `Record<string, unknown>`. The Python SDK keeps JSON field spelling, so a scene dict can be
  pasted straight from the docs (`from`, not `from_`; reserved words use the functional
  `TypedDict(...)` form). Both SDKs were checked with `tsc --strict` and `pyright`: a misspelled
  field or wrong enum value is rejected. `schema.json` now has one shared `$defs/Easing` that both
  `animations[].easing` and `keyframes[].easing` reference; keyframe `easing` used to accept any
  string there while the renderer already rejected unknown variants.
- **1.1.1** (rustren 0.3.1, schema 1.1): CLI diagnostics are now locked by end-to-end tests
  (`tests/cli_diagnostics.rs` + `tests/fixtures/`), so exit codes, the stdout/stderr split and
  `line`/`column` hints cannot regress silently. JSON syntax errors report a 1-based column even
  for EOF, and `--fix` paths are indexed per tag name (`rect[0]`, `rect[1]`), matching `validate`
  warning paths.
- **1.1.0** (rustren 0.3.1, schema 1.1): new machine-facing additions on top of 1.0.2.
  `rustren examples` lists copy-ready HTML/JSON scenes and prints one to a file (`--tag`,
  `--error-format json`). `validate` warnings gained `affected_paths` for grouped warnings.
  Diagnostics now carry source positions: JSON type errors report the field path plus
  `line`/`column`, JSON syntax errors report line/column, HTML errors point at the offending tag
  (`line L, column C`), and HTML source checks flag unit-suffixed numeric attributes and missing
  root tags. `parse_hex_color` accepts CSS named colors and `rgba()` instead of failing at
  render time. `serde_path_to_error` added as a dependency.
- **1.0.2** (rustren 0.3.1, schema 1.1): `validate` now rejects unknown JSON fields (exit 2), checks
  local assets exist, supports `--error-format json`, `--fix`/`--in-place`, `--ignore-unknown`,
  `--check-assets`. `capabilities` now lists `particles` and the 2.5D / `z_index` / `volume`
  animation properties. `schema.json` now documents `particles`, `mesh3d`, `include`, `echo`,
  `grain`, `vignette`, `halftone`, track mattes, 2.5D rotation, per-side margins, audio fades and
  layout per-side padding; a conformance test keeps `schema.json` in sync with the renderer.
  `validate --fix` also works on HTML scenes (attribute-level: unit stripping, named colors,
  `position` -> `anchor`); comments, doctypes and whitespace are preserved.
- **1.0.1** (rustren 0.3.1, schema 1.1): updated hardware encoder guidance to reflect default safe 1-frame auto-probe (`RUSTREN_HW_ENCODER=off` to force CPU).
- **1.0.0** (rustren 0.3.0, schema 1.1): first release. Golden loop, command cheat sheet, authoring rules, motion-comic and explainer recipes, cache-aware authoring, debugging playbook, version check.

## Genre Skills Router (1 Task = Max 1 Genre Skill)

Before authoring a scene, pick **at most one** genre skill matching the user's request (never load multiple genre skills at once):

| Genre Skill | When to Load (Mutually Exclusive) |
| :--- | :--- |
| [skills/simple-motion/SKILL.md](skills/simple-motion/SKILL.md) | Flat 2D kinetic typography, social promos, Swiss grids, and blueprints (no photos or heavy texture) |
| [skills/living-diorama/SKILL.md](skills/living-diorama/SKILL.md) | 2.5D motion comics, paper-cut lightboxes, and archive light-table photo parallax (`world`, DoF, `uv_warp`, `relight`) |
| [skills/editorial-data/SKILL.md](skills/editorial-data/SKILL.md) | News reels, data/chart explainers, visual investigations, lower-thirds, and karaoke captions (`SAFE_ZONE_9_16`) |
| [skills/product-showcase/SKILL.md](skills/product-showcase/SKILL.md) | SaaS/UI demos, dark tech keynotes, CRT terminals, and 2.5D app flythroughs (`whip_left`/`whip_right`) |
| [skills/sketch-explainer/SKILL.md](skills/sketch-explainer/SKILL.md) | Whiteboard, chalkboard, sketchnote, and one-line hand-drawn explainers (`path_progress` / `stroke_dashoffset`) |
| [skills/retro-print/SKILL.md](skills/retro-print/SKILL.md) | Risograph prints, halftone dossiers, silkscreen posters, and 1920s newsreels (`halftone`, `grain_mode: "film"`) |
| [skills/dark-story/SKILL.md](skills/dark-story/SKILL.md) | Indonesian dark-story, horror folklore, shadow-puppet (wayang/kelir), and 2D cut-out rigging animations (smooth 30fps default, optional stepped stop-motion; includes zero-dep `rig_builder.py`, `subs_gen.py`, `qa_shot.py`) |
| [skills/stick-figure/SKILL.md](skills/stick-figure/SKILL.md) | Native browserless stick-figure cartoon explainers (~25-line semantic spec -> Lottie + Schema 1.2 via `scripts/compile.py`) |
| [skills/caption-clips/SKILL.md](skills/caption-clips/SKILL.md) | Vertical podcast/interview clips with word-level karaoke captions (`ingest.py` from a URL, measured-font 3-word cards, `--loudnorm`, pad/fill layouts) |
| [skills/lyric-video/SKILL.md](skills/lyric-video/SKILL.md) | 9:16 lyric/karaoke videos from `.lrc`: `tap_lrc.py` for word stamps, `envelope.py` for a real RMS pulse, one-card-per-line wrapping and `--credit` attribution |
| [skills/reanimate/SKILL.md](skills/reanimate/SKILL.md) | **Style modifier, not a genre**: "make it feel like this reference" from a local video/GIF/still. Load it *alongside* the one genre skill above — it supplies palette/type/motion/pacing, the genre skill supplies the form |

`reanimate` is the only row that pairs with another skill: it is orthogonal to
genre craft and never replaces the genre row above it.

## 9:16 Kinetic Flat Promo Grammar (Agency-Grade Pattern)

> **Mandatory Skill**: Whenever authoring flat 2D kinetic motion-graphics videos, Reels/TikTok/Shorts promos, or kinetic typography openers, **read [skills/simple-motion/SKILL.md](skills/simple-motion/SKILL.md) first** — it defines the minimum quality floor (The 6 Laws, Anti-Slop Hard Reject List, exact primitive recipes, and pre-delivery visual QA gate).

See [examples/kinetic_flat_promo_9x16.json](examples/kinetic_flat_promo_9x16.json) for a complete runnable template:
- **6-Color Flat Tactile Palette**: Warm Cream (`#F3F0E6`) canvas + Charcoal (`#222933`) ink + high-saturation accents (Coral `#E35B54`, Mustard `#EEB843`, Cobalt `#4B67D1`, Mint `#A7DBD8`, Plum `#8A1C7C`) — no gradients or drop shadows needed.
- **Chromatic Echo Text**: Add `"echo": { "count": 3, "step_sec": 0.035, "decay": 0.78, "tint_colors": ["#EEB843", "#E35B54", "#4B67D1"] }` on snappy `ease_out_back` text entries (HTML: `echo-colors="#EEB843,#E35B54,#4B67D1"`).
- **Velocity-Driven 1D Motion Blur**: Set `"motion_blur": 1.2` (0.0–2.0; HTML: `motion-blur="1.2"`) on fast-moving `x`/`y` layers or on `scene.world` for automatic directional blur that collapses to `0px` at rest.
- **Whip-Pan Camera Presets**: Use `"world": { "preset": "whip_left", "motion_blur": 1.4 }` or `"whip_right"` (alongside `push_in`, `pull_out`, `truck_left`, `truck_right`, `rack_focus`, `punch_cut`) for high-energy camera handoffs on `space: "world"` layers.
- **Film Grain Mode**: `"grain_mode": "film"` is the **default** (coarse 2×2 grain at 12fps cadence — organic 16mm look and **5–10× smaller MP4**). Avoid `"fine"` (1×1 per-pixel 30fps noise) on >30s videos alongside `"grain": 0.03..0.08` (HTML: `grain-mode="film"`).
- **Shape-Driven Transitions**: Use full-bleed circle scale-throughs, inverted `track_matte` oval cutouts, and staggered tilted `rect` curtain wipes instead of hard cuts.
- **9:16 Safe-Zone Discipline**: Text outside the **15%–78% vertical safe band** (top 15% and bottom 22% are TikTok/Reels/Shorts HUD danger zones) triggers `SAFE_ZONE_9_16` in `validate`. Aim for the **25%–70% center band** for hero copy and use the outer bands for drifting geometric accents.

## 2.5D World Camera, Motion Blur & Living Raster (schema 1.2)

Set `"schema_version": "1.2"` to use these features.

- **World camera**: `"world": { "preset": "push_in" | "pull_out" | "truck_left" | "truck_right" | "rack_focus" | "punch_cut" | "whip_left" | "whip_right", "focus_z": 0.25, "dof_strength": 1.2, "motion_blur": 1.4 }` plus optional `x`, `y`, `z`, `roll`, `animations`. Layers opt in with `"space": "world"` and a `depth_slot` (e.g. `backdrop`, `subject`) or `depth_z`; `"space": "screen"` layers (default) ignore the camera. Overscale backdrops so `lint` does not warn `EDGE_REVEAL`.
- **Motion blur**: `"motion_blur": 0.6..2.0` on a layer blurs along its animated `x` / `y` velocity; on `world` it blurs world-space layers during a camera pan. It is a no-op at rest, so enable it only on fast moves. Put it on moving text or wipes, not on the whole camera when vectors must stay crisp.
- **Living raster**: `"uv_warp": { "amplitude_x", "amplitude_y", "freq", "wavelength", "mask_src" }` for rigid-masked procedural wobble, and `"relight": { "ambient", "lights": [{ "x", "y", "z", "color", "intensity", "radius", "flicker_amp", "flicker_freq" }], "normal_src", "emission_src" }` for 2D normal-mapped lighting.
- **Lottie**: gradient fills / strokes, track mattes, blend modes, Gaussian blur, image and precomp layers, parent chains and bezier path morphing are supported; run `rustren validate` for unsupported features.
- **Lints**: `EDGE_REVEAL` (camera reveals a backdrop edge), `PACING_STAGNATION` (long dead hold) and `SAFE_ZONE_9_16` (text outside the Reels/TikTok safe band).
