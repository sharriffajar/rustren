# rustren — Agent Extended Reference


> On-demand reference split from `SKILL.md` to keep initial agent context small. Read only the section you need.


### Public 44-Asset Visual & CC0 Audio Catalog (Zero Local Files Needed)
Fetch `https://nvm.web.id/rustren/studio/assets/catalog/catalog.json` to discover 44 ready-to-use URLs (`https://nvm.web.id/rustren/studio/assets/catalog/media/...` & `audio/...`) that `rustren` downloads and caches automatically:
- **8 Neutral 3D/Glass Backdrops** (`bg-*`) — tintable behind typography via `blend_mode`.
- **6 Animated 720p Video Loops** (`vid-*`, 2.5s H.264) — use as `video` layer with `loop: true` + `blend_mode: "screen"` (`vid-light-leak`, `vid-bokeh-drift`, `vid-film-burn`) or `track_matte: "luma"` (`vid-ink-wipe`, `vid-smoke-reveal`, `vid-diagonal-blinds`).
- **20 CC0 1.0 Audio Assets** (`16 SFX + 4 Music Beds`, MP3) — add to `audio[]` synced to transition timestamps for instant broadcast polish.

### Modular Rig Kit & Curated Lottie Authoring Rules
- **Modular Rigs (`include` components + `Container`)**: Avoid stuffing an entire character or diagram into one static `<svg>`. Split moving parts (head, eyes, arms, wave nodes) into nested unclipped `<container>`s with `pivot_x`/`pivot_y` and `expr` (`sin`/`cos`) — unclipped containers propagate `parent_transform` directly without clipping or bilinear blur. JSON components use `{"type": "include", "src": "part.json"}` (optional `vars`); HTML uses `<include src="part.html">`.
- **Curated Lottie Policy (Read-Only)**: Never hand-author or edit raw Bodymovin Lottie JSON. Reference curated `.json` assets (or export via **LottieFiles Creator MCP** `https://creator.mcp.lottiefiles.com/mcp`) and customize them via `progress` (animatable `0.0..1.0` to scrub/sync to beats) and `color_overrides` (`{ "sid_or_nm_or_#rrggbb": "#38BDF8" }`).
- **Radial Gradients & Series Transitions**: Use `radial-gradient(circle at X% Y%, ...)` (or `cx`/`cy`/`fx`/`fy`/`r`) on `Rect`/`Container`, and `<container timeline="series" transition="fade|pan-up|pan-left|iris" transition-duration="0.6">` for one-line inter-scene transitions.

Responsive output: define `<profiles>` in the scene (e.g. `portrait` 1080x1920, `square` 720x720) and pass `--composition portrait` to `validate`, `snapshot`, `layout`, `render`.

Faster renders: `--preset veryfast` (or `ultrafast`) trades file size for speed. Hardware H.264 encoding (`h264_nvenc`, `h264_amf`, `h264_videotoolbox`, `h264_qsv`) is auto-probed by default and falls back cleanly to `libx264` if no working GPU encoder is present; set `RUSTREN_HW_ENCODER=off` to force CPU `libx264` (or pass e.g. `h264_amf`).


## 6. Reading `validate` output

Typical warnings and the fix:

| Warning | Fix |
|---|---|
| `font_size < 14px` | Raise font size (unless it is decorative). |
| `text inside container missing max_width` | Add `max-width` (HTML) / `max_width` (JSON) equal to container width minus padding. |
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
  - JSON: `{ "type": "include", "src": "card.json", "vars": { "bg": "#1E293B", "label": "Metric A" } }`
- Particles & experimental 3D:
  - `scene3d` is the native Jolteon CPU 3D layer (zero external renderer deps; works on Android/Termux/CI without Vulkan): `{"type":"scene3d","src":"model.glb","x":0,"y":0,"width":1280,"height":720,"transparent":true,"engine":"fast","spp":16,"tonemap":"agx_punchy","env":"studio_3point","camera_az":32,"camera_el":22,"camera_fill":0.72,"strict":true}`. glTF TRS animations are evaluated per timestamp; `rustren validate --strict` reports Jolteon `--strict` oracle telemetry.
- **`echo` trail effect**: adds motion smear echoes behind animated layers:
  - JSON: `"echo": { "count": 4, "step_sec": 0.1, "decay": 0.5, "tint_colors": ["#22D3EE", "#818CF8"] }`
- **Per-side margins/padding/gaps**: use `margin_top`, `margin_right`, `margin_bottom`, `margin_left` on layers; `padding_top`, `padding_right`, `padding_bottom`, `padding_left`, `row_gap`, `column_gap`, `flex_wrap` on containers.
- **Extra blend modes**: `blend_mode` supports `color_dodge`, `color_burn`, `hard_light`, `soft_light`, `exclusion` (plus `normal`, `multiply`, `screen`, `overlay`, `darken`, `lighten`, `difference`).
- Staggered lists: `stagger` (HTML) / `stagger_secs` (JSON) on the container.
- Rich text: `spans` with per-span color, `letter_spacing`, color emoji, typewriter and glow effects.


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
rustren render scene.json -o out.mp4 --profile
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
rustren validate scene.json --fix --in-place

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
`missing_asset`, `determinism_remote_url`, `determinism_system_fonts`,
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


## 11. SDK Builders, MCP/HTTP Extras & Environment Variables

### Python & TypeScript Authoring SDKs
- **Python ([sdk/python/rustren_sdk.py](sdk/python/rustren_sdk.py)) & TypeScript ([sdk/typescript/rustren_sdk.ts](sdk/typescript/rustren_sdk.ts)):** Zero-dependency parametric builders over Schema v1.2:
  - `ASPECT_PRESETS` (`16:9`, `9:16`, `1:1`, `720p`) and `ResponsiveLayout` (`px()`, `size()`, `safe_zone()` / `safeZone()`).
  - `SceneBuilder`: `set_duration`, `add_font`, `set_world`, `set_audio_mastering`, `add_audio`, `add_layer`, `add_component`, `add_sequence`, `add_caption`, `build`, `write`.
  - `ManifestBuilder`: `add_segment`, `add_audio`, `write` (for `rustren build manifest.json`).
  - `lower_third` / `lowerThird` helper and `RustrenCLI` wrapper (`validate`, `snapshot`, `render`, `build`).

### MCP & HTTP API Extras
- **MCP (`rustren mcp <scene>`):** Includes `qa_video` tool for automated black/frozen frame & EBU R128 loudness audit alongside `validate_scene`, `snapshot_scene`, `inspect_layout`, `diff_scenes`, `render_video`.
- **HTTP API (`rustren serve`) & `--remote` JSON telemetry:** `POST /jobs` accepts `webhook_url` (callback on job completion) and `composition` (also supported on `POST /snapshot` and `POST /layout`). `GET /health` reports `version`, `gpu_3d`, `video_encoder`, and configured `limits` (`--max-duration-secs 0` disables the duration cap on private API-keyed workers; default `60s` remains for public VPSes). For remote GPU offloading (`rustren render/snapshot --remote`), `POST /jobs/bundle` and `POST /snapshot/bundle` accept self-contained scene+assets ZIP bundles (`<=100 MiB`, strictly sandboxed to `scene.json` + `assets/*`, disabled unless `RUSTREN_API_KEY` is configured on the server). With `--error-format json`, `render --remote` emits `{ ok, remote, job_id, output, bundle_bytes, bytes_written, worker_render_secs, warnings, canvas, frames, elapsed_secs }`, and `snapshot --remote` emits `{ ok, remote, output, files, bundle_bytes, bytes_received, times, count, elapsed_secs }`.

### Environment Variables
- `RUSTREN_REMOTE`: default remote `rustren serve` worker base URL (used when `--remote` is passed without a URL and probed by `rustren doctor --json`).
- `RUSTREN_API_KEY`: Bearer/x-api-key secret for `rustren serve` (required for `/jobs/bundle`, `/snapshot/bundle`, `/llm-proxy`) and default key for `--remote` clients.
- `RUSTREN_REMOTE_TIMEOUT_SECS`: override `--remote` job polling timeout in seconds (default `1800`).
- `RUSTREN_NO_UPDATE_CHECK=1` (or `CI=1`): disable passive GitHub Releases update check.
- `RUSTREN_HW_ENCODER=off`: force CPU `libx264` instead of auto-probed hardware H.264 encoders.
- `RUSTREN_MAX_VIDEO_CACHE_MB`: cap windowed video decoder memory budget (MB).
- `RUSTREN_DISABLE_CACHES=1`: disable internal frame/SVG/blur/shadow render caches.
- `RAYON_NUM_THREADS`: override Rayon worker thread count.
