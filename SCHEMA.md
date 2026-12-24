# Rustren Scene Schema (v1.2) — AI & Developer Guide

`rustren` is a browserless 2.5D video render engine. Scenes are one strict declarative **JSON** (`.json`) format.

> Run `rustren capabilities` to inspect supported features and versions (`renderer_version: "1.2"`, `schema_version: "1.2"`, `min_schema_version: "1.0"`). Machine refs: [schema.json](schema.json) · [src/schema.rs](src/schema.rs) · [src/conformance_tests.rs](src/conformance_tests.rs) · [CHANGELOG.md](CHANGELOG.md).

## Root Structure
```json
{
  "schema_version": "1.2",
  "min_renderer_version": "1.0",
  "canvas": { "width": 1080, "height": 1920, "fps": 30, "duration_secs": 15.0, "background": "#070B14" },
  "fonts": ["/path/to/Inter-Bold.ttf"],
  "audio": [{ "src": "/path/to/audio.mp3", "start_sec": 0.0, "volume": 0.8, "trim_start_sec": 0.0, "trim_end_sec": 15.0, "playback_rate": 1.0 }],
  "layers": []
}
```
- `schema_version` defaults to `"1.0"` when omitted (set `"1.2"` for new scenes); `min_renderer_version` is optional. `canvas` fields: `width`, `height`, `fps`, `duration_secs`, `background`; `fonts` lists bundled fonts; `layers` is back-to-front.
- `audio[]`: `src`, `start_sec`, `volume`, `trim_start_sec`, `trim_end_sec`, `playback_rate`, optional `id`, `duck_by`, `duck_db`, `duck_attack_ms`, `duck_release_ms`. Always set `trim_end_sec <= canvas.duration_secs` (`AUDIO_MISSING_TRIM_END`).
- `audio_mastering`: `{ "loudnorm_lufs": -14.0, "true_peak_db": -1.5, "lra": 11.0 }` runs FFmpeg `loudnorm`; set `"id": "vo"` on narration and `"duck_by": "vo", "duck_db": -10.0, "duck_attack_ms": 25, "duck_release_ms": 250` on BGM for `sidechaincompress`.
- `world`: `{ "preset": "push_in" | "pull_out" | "truck_left" | "truck_right" | "rack_focus" | "punch_cut" | "whip_left" | "whip_right", "focus_z": 0.25, "dof_strength": 1.2, "motion_blur": 1.4 }` plus optional `x`, `y`, `z`, `zoom`, `rotation`, `animations`; affects layers with `"space": "world"`.
- Build manifest for `rustren build manifest.json -o out.mp4`: `{ "manifest_version": "1.0", "segments": [{ "id": "act1", "src": "act1.json", "transition": { "kind": "fade", "duration_secs": 0.5 } }], "audio": [...], "audio_mastering": {...} }` (SHA-256 segment cache + FFmpeg `concat`/`xfade`).

## Common Layer Properties
- `name` (optional), `parent` (optional cross-layer name inheriting position/rotation/scale), `type` (required): `"container"` | `"rect"` | `"text"` | `"vector2d"` | `"svg"` | `"image"` | `"video"` | `"lottie"` | `"caption"` | `"scene3d"` | `"web"` (alias `"cef"`; `"include"` is a compile-time reuse primitive).
- `position` (default `"relative"`): `"relative"` | `"absolute"`; `anchor` (default `"top_left"`): `"top_left"` | `"top_center"` | `"top_right"` | `"center_left"` | `"center"` | `"center_right"` | `"bottom_left"` | `"bottom_center"` | `"bottom_right"`.
- `scale_x`, `scale_y` (default `1.0`), `pivot_x`, `pivot_y` (default `0.5`), `skew_x`, `skew_y` (default `0.0` degrees), `rotate_x`, `rotate_y` (default `0.0`), `perspective` (default `800.0` px), `backface_visible` (default `true`), `z_index` *(alias `z`)* (default `0.0`).
- `start_sec` (default `0.0`), `end_sec` (default `canvas.duration_secs`), `duration_secs` (`end_sec = start_sec + duration_secs`), `overlap_secs` (default `0.0`), `flex_grow`, `margin`, `margin_top`/`margin_right`/`margin_bottom`/`margin_left`.
- `opacity` (default `1.0`) where layer types specify it; `rotation` (default `0.0`, degrees) where specified; `scale` (default `1.0`) where specified.
- `blend_mode` (default `"normal"`): `"normal"` | `"multiply"` | `"screen"` | `"overlay"` | `"darken"` | `"lighten"` | `"color_dodge"` | `"color_burn"` | `"hard_light"` | `"soft_light"` | `"difference"` | `"exclusion"`.
- `blur` (default `0.0` px), `shadow`: `{ "offset_x": 0.0, "offset_y": 8.0, "blur": 16.0, "color": "#00000080" }` (fields `offset_x`, `offset_y`, `blur`, `color` default `#00000080`).
- `grain` (default `0.0`, `0.0..1.0`), `grain_mode` (default `"film"`): `"film"` (coarse 2x2 at 12fps — 5–10× smaller MP4) | `"fine"` (1x1 per-pixel at 30fps — high bitrate, avoid on >30s videos).
- `vignette` (default `0.0`, `0.0..1.0`), `halftone` (default `0.0`; `> 0.0` = 45° dot screen), `motion_blur` (default `0.0`, `0.0..2.0` velocity-driven along animated `x`/`y`, `0px` at rest).
- `space` (default `"screen"`): `"screen"` | `"world"`; `depth_slot`: `"backdrop"` | `"midground"` | `"subject"` | `"foreground"`; `depth_z` (f32 explicit world depth).
- `wave_warp`: `{ "amplitude": 8.0, "wavelength": 120.0, "speed": 1.0, "phase": 0.0, "axis": "x" }` (`axis`: `"x"` | `"y"` | `"stretch_x"` | `"stretch_y"`), deterministic sine displacement.
- `uv_warp`: `{ "amplitude_x": 6.0, "amplitude_y": 3.0, "freq": 1.2, "wavelength": 140.0, "mask_src": "..." }` rigidity-masked raster wobble.
- `relight`: `{ "ambient": 0.35, "lights": [{ "x": 540, "y": 400, "z": 180, "color": "#FFB86C", "intensity": 1.4, "radius": 600, "flicker_amp": 0.12, "flicker_freq": 6.0 }] }` 2D Lambertian relighting.
- `echo`: `{ "count": 4, "step_sec": 0.04, "decay": 0.6, "tint_colors": ["#EEB843", "#E35B54", "#4B67D1"] }` (defaults `count: 5`, `step_sec: 0.03`, `decay: 0.65`) renders fading motion trails.
- `track_matte` (default `"none"`): `"none"` | `"alpha"` | `"alpha_inverted"` | `"luma"` | `"luma_inverted"`; `matte_layer`: nested Layer alpha/luma mask (inherits parent container `layout_override`).
- `animations`: array of Animation.

## Layer Types

### 1. `container`
- `x`, `y` (default `0.0`), `width`, `height` (optional; auto-sizes to content); `radius` (default `0.0`), `background` (optional hex `#RGB` / `#RRGGBB` / `#RRGGBBAA`), `gradient` (`{ "from", "to", "angle" }`).
- `border_color`, `border_width` (default `0.0`), `opacity` (default `1.0`), `scale` (default `1.0`), `rotation` (default `0.0`), `clip` (default `false`), `clip_feather` (default `0.0` px, softens clip edge when `clip` is true), `cascade_opacity` (default `false`).
- `timeline` (default `"global"`): `"global"` | `"local"` (alias `"parallel"`; child times relative to container `start_sec`) | `"series"` (sequenced via `duration_secs`/`overlap_secs`); `stagger_secs` (default `0.0`; child delay `i * stagger_secs`).
- `layout`: `direction`: `"row"` | `"column"`; `justify_content` and `align_items`: `"start"` | `"center"` | `"end"` | `"space_between"` | `"space_around"` | `"stretch"` (aliases `"flex_start"`, `"flex_end"`); `gap` (default `0.0`), `row_gap`, `column_gap`, `padding` (default `0.0`), `padding_top`/`padding_right`/`padding_bottom`/`padding_left`, `flex_wrap`.
- `children`: array of Layer.

### 2. `rect`
- `x`, `y` (default `0.0`), `width`, `height` (required), `radius` (default `0.0`), `color` (required hex; `gradient` takes precedence if both set), `scale` (default `1.0`), `rotation` (default `0.0`), `opacity` (default `1.0`).
- `gradient`, `border_color`, `border_width`, `path_progress` (default `1.0`), `stroke_dashoffset` (optional).
- Simple circles use `rect` with `width = height = 2r`, `radius = r`; `circle`, `waveform`, `particles`, and `path` layers were removed in 0.7.x (use `rect`, `vector2d`, or `svg`).

### 3. `text`
- `x`, `y` (default `0.0`), `content` (optional if `spans` or `dynamic` provided), `font_family` (optional; internal family name), `font_weight`: `"normal"` | `"bold"`, `font_size` (default `48.0`), `line_height` (optional, default `1.25 × font_size`; multiplier NOT pixels), `letter_spacing` (default `0.0` px), `text_align`: `"left"` | `"center"` | `"right"`.
- `color` (default `"#FFFFFF"`), `gradient` (optional, overrides `color` fill), `outline` (`{ "color": "#000000", "width": 2.0 }`), `opacity` (default `1.0`), `scale` (default `1.0`), `max_width` (optional, recommended).
- `dynamic`: `{"mode": "typewriter", "text": "...", "start_sec": 0.0, "end_sec": 1.0, "cursor": "|"}`; `{"mode": "counter", "from": 0, "to": 100, "decimals": 0, "prefix": "", "suffix": "%", "start_sec": 0.0, "end_sec": 1.0, "easing": "ease_out"}` (`start_sec`/`end_sec` default to layer window); `{"mode": "timecode", "format": "mm:ss", "offset_sec": 0.0}` (`"mm:ss"`, `"mm:ss.cc"`, `"hh:mm:ss"`).
- `spans`: array of `{ "text", "color", "font_weight", "font_family", "font_size" }`; `text_animator`: `{ "mode": "char" | "word", "start_sec": 0.0, "stagger_secs": 0.05, "duration_secs": 0.4, "y_offset": 0.0, "x_offset": 0.0, "opacity_from": 1.0, "scale_from": 1.0, "easing": "ease_out" }`.

### 4. `vector2d` (Clipen native 2D vector)
- `x`, `y` (default `0.0`), `width`, `height` (required), `src` (`.clipen` file) or inline `script` (Clipen-Pipe DSL, e.g. `artboard(w=640,h=360); flag = rect(180,80,at=(60,40)) | fill("#38bdf8");`), `transparent` (default `true`), `strict` (default `false`), `vars` (numeric map), `opacity` (default `1.0`), `scale` (default `1.0`).
- Numeric `vars` are injected into Clipen `env.vars` with automatic `t` (seconds) and `progress` (`0..1`); animate any variable via `{"property":"vars.r","from":10,"to":40,...}`. `vars.<key>` keyframes interpolate linearly per segment—compute graph positions from `t`/`progress` in the script or use `polyline` matching keyframes 1:1 instead of sparse `curve_through` splines. Transparent output forces artboard background none; raster output is content-addressed by script, quantized vars, dimensions, transparent and strict; `--draft` rasterizes at 0.5x then alpha-aware bilinear upscales.
- Clipen supports scalar/list bindings (`h0 = 4 + grow * 48`), `_`-prefixed local helper shapes (e.g. `_mask = rect(...)` used via `clip(_mask)`, not rendered), and filled `text()` outlines (default `outlines=true`, `weight=1.3`). Text primitives (`text`/`text_box`/`text_on_path`) never inherit an implicit black stroke: `| fill(...)` gives clean filled glyphs, `outlines=false` leaves `fill=none`, and outlines require explicit `| stroke(...)`.
- Non-text primitives (`circle`, `rect`, `polyline`, etc.) inherit an implicit black stroke when only `| fill(...)` is used—append `| no_stroke()` for fill-only shapes; filled polygons require `polyline([...], closed=true)` (repeating first vertex does not close it for `| fill(...)`). Built-in vector font maps lowercase to uppercase and covers A–Z, digits, and core punctuation (`<`, `>`, `|`, `-`, `+`, `/`, etc.); other symbols are skipped, so use native text for typography.

### 5. `svg`
- `x`, `y` (default `0.0`), `width`, `height` (optional), `src` (required: file path, URL, or inline `<svg ...>...</svg>`), `path_progress` (default `1.0`; auto-measures path lengths), `stroke_dashoffset` (optional), `stroke_dasharray` (optional array of f32), `opacity` (default `1.0`), `rotation` (default `0.0`), `scale` (default `1.0`).
- Rendered via `resvg`/`usvg` (`<path>`, `<rect>`, `<pattern>`, `<radialGradient>`, `<linearGradient>`, etc.). Inline `<svg>` with `width`/`height` must declare exact camelCase `viewBox="0 0 W H"` (`SVG_MISSING_VIEWBOX`); external `.svg` files must include `xmlns="http://www.w3.org/2000/svg"`. SVG gradient fills keep rendering during `path_progress` animation.

### 6. `image`
- `x`, `y` (default `0.0`), `width`, `height` (optional), `src` (required: file path or URL), `fit` (default `"fill"`: `"fill"` | `"cover"` | `"contain"`), `opacity` (default `1.0`), `rotation` (default `0.0`), `scale` (default `1.0`).

### 7. `video`
- `x`, `y` (default `0.0`), `width`, `height` (optional, defaults to source dimensions), `src` (required: MP4/MOV/WEBM path or URL), `fit` (default `"fill"`: `"fill"` | `"cover"` | `"contain"`).
- `trim_start_sec` (default `0.0`), `trim_end_sec` (optional), `playback_rate` (default `1.0`; negative plays reverse), `loop_video` *(alias `loop`)* (default `false`), `focal_x`, `focal_y` (default `0.5`, `0.0..1.0`; animatable `cover` crop focal point).
- `luma_key` (optional `0.0..1.0`; darker pixels become transparent with premultiplied alpha), `volume` (default `1.0`), `muted` (default `false`), `opacity` (default `1.0`), `rotation` (default `0.0`), `scale` (default `1.0`).

### 8. `lottie`
- `x`, `y` (default `0.0`), `width`, `height` (optional), `src` (required curated `.json`), `loop_animation` (default `false`), `speed` (default `1.0`), `progress` (optional `0.0..1.0`, animatable), `color_overrides` (map `{ "sid_or_nm_or_#rrggbb": "#38BDF8" }`), `opacity` (default `1.0`), `rotation` (default `0.0`), `scale` (default `1.0`).
- Evaluates on the **global scene clock (`time_sec`)**, not `t - start_sec`; for delayed starts offset internal keyframes by `start_sec * fps` (with `loop_animation: false`) or animate `progress`. Never hand-edit raw Bodymovin JSON.

### 9. `caption`
- `x`, `y` (default `0.0`), `src` (`.srt`, `.vtt`, or word-level `.json`) or inline `cues`: `[{ "start_sec": 0.5, "end_sec": 2.0, "text": "...", "words": [...] }]`, `preset` (default `"pill"`: `"pill"` | `"karaoke"` | `"clean"`), `font_size` (default `48.0`), `line_height`, `font_family`, `font_weight` (default `"bold"`), `text_align` (default `"center"`), `color` (default `"#FFFFFF"`), `highlight_color` (default `"#FACC15"`), `background` (default `"#000000B3"`), `padding` (default `16.0`), `radius` (default `14.0`), `outline`, `max_width`, `opacity` (default `1.0`), `scale` (default `1.0`); integrates with `SAFE_ZONE_9_16` lint.

### 10. `scene3d` (Jolteon native CPU 3D)
- `x`, `y` (default `0.0`), `width`, `height` (required; rendered layer size), `src` (required `.glb`/`.gltf`), `transparent` (default `true`; preserve RGBA alpha over 2D), `opacity` (default `1.0`), `scale` (default `1.0`).
- `engine`: `"fast"` (default) | `"realtime"` | `"path"`; `spp` (default `16`), `taa_frames` (default `1`), `csm_cascades` (optional), `rt_render_scale` (optional), `tonemap` (default `"agx_punchy"`), `exposure_ev` (default `0.0`).
- `env` (default `"studio_3point"`): `"studio_3point"` | `"studio_soft"` | `"product_dark_rim"` | `"arch_overcast"` | `"clear_day_sky"` | `"golden_hour_sky"` | `"sky"`.
- Camera: `camera_az` (default `32.0`), `camera_el` (default `22.0`), `camera_fill` (default `0.72`), `camera_fov` (default `40.0`), `camera_dist` (optional), `camera_target` (optional `[x,y,z]`), `frame_scene` (default `true`). Animate `camera_az`, `camera_el`, `camera_fov`, `camera_dist`, `camera_target_x`/`camera_target_y`/`camera_target_z` (legacy `rotate_x`/`rotate_y` orbit still works) without BVH/IBL rebuild.
- Studio: `strict` (default `true`; `rustren validate --strict` reports Jolteon oracle telemetry in JSON `scene3d[]`, `subject_screen_bbox`), `studio_cyclorama` (default `false`), `studio_preset` (default `"dark_studio"`: `"dark_studio"` | `"clean_white"`), `cyclorama_color` (hex), `cyclorama_roughness` (`0.88–0.92` matte), `cyclorama_metallic`, `key_intensity`/`rim_intensity` (multipliers), `key_color`/`rim_color` (hex sRGB overrides).
- Per-node animation (one GLB drives all moving parts; BVH topology refits with `bvh_rebuilds` staying `1`):
  - `node_transforms`: `[{ "node": "Crankshaft", "translation": [x,y,z], "rotation": [x,y,z], "scale": [x,y,z], "keyframes": [{ "time": 0, "rotation": [0,0,0] }, { "time": 2, "rotation": [0,0,360] }] }]` (translation/rotation offsets relative to imported GLB pose; scale multiplies rest scale).
  - `node_visible` *(alias `visible`)*: `[{ "node": "Valve", "keyframes": [{ "time": 0, "visible": false }, { "time": 0.2, "visible": true }] }]`.
  - `node_emissive` *(alias `emissive`)*: `[{ "node": "SparkPlug", "color": "#FFB060", "keyframes": [{ "time": 0, "intensity": 0 }, { "time": 0.05, "intensity": 8 }] }]`.
- Node tracks and `camera_*` animations follow the layer's timeline clock (global video time by default, local to `timeline: "local"|"series"`); a root layer's `start_sec` does not offset them. `node_transforms` deltas use glTF Y-up local axes (Sculta Z-up world delta `(dx, dy, dz)` → `(dx, dz, -dy)`; vertical `[0, dz, 0]`, front-back rotation `[0, 0, -theta]`).

### 11. `web` (alias `cef`)
- `x`, `y` (default `0.0`), `width`, `height` (required), `src` (optional HTML file), `opacity` (default `1.0`), `scale` (default `1.0`); renders via external `cef-rs-renderer` sidecar (odd dimensions warn `WEB_ODD_DIMENSIONS` and round up to even).

## `animations[]`
- `property`: `"x"` | `"y"` | `"width"` | `"height"` | `"opacity"` | `"scale"` | `"scale_x"` | `"scale_y"` | `"focal_x"` | `"focal_y"` | `"rotation"` | `"skew_x"` | `"skew_y"` | `"rotate_x"` | `"rotate_y"` | `"perspective"` | `"z_index"` | `"cx"` | `"cy"` | `"r"` | `"radius"` | `"color"` *(alias `"background"`)* | `"border_color"` | `"path_progress"` | `"stroke_dashoffset"` | `"volume"`.
- `from`, `to`: number (`f32`) or hex color (`"#RRGGBB"` / `"#RRGGBBAA"`) for `color`/`background`/`border_color`; `start_sec`, `end_sec` define the window.
- `keyframes` (alternative to `from`/`to`/`start_sec`/`end_sec`): array of `{ "time": 0.0, "value": 0.0, "easing": "ease_out" }` for multi-stop timelines (e.g. fade-in → hold → fade-out).
- `easing`: `"linear"` | `"ease_in"` | `"ease_out"` | `"ease_in_out"` | `"ease_in_quad"` | `"ease_out_quad"` | `"ease_in_out_quad"` | `"ease_in_expo"` | `"ease_out_expo"` | `"ease_in_out_expo"` | `"ease_in_back"` | `"ease_out_back"` | `"ease_in_out_back"` | `"ease_out_bounce"` | `"cubic_bezier"` | `"spring"`.
- `bezier` (`cubic_bezier`): `[x1, y1, x2, y2]`; `spring`: `{ "stiffness": 120.0, "damping": 14.0, "mass": 1.0 }`; `repeat`: integer `>= 0` or `"infinite"`; `yoyo` (default `false`): reverse odd cycles.

## Time, Animation & Inheritance Semantics
- **Time**: animation `start_sec`/`end_sec` evaluate in **global** video time by default (not relative to the layer's `start_sec`), unless inside a `timeline: "local"` or `"series"` container. Before first keyframe clamp to `from`; between sequential animations on one property hold previous `to`; after last clamp to `to`; overlapping animations on the same property: later array entry wins.
- **Layer window**: `end_sec` is **inclusive** (`start_sec <= time_sec <= end_sec`) and frame-quantized (`frame_idx / fps`). For a clean hard cut use `end_sec = next_start - 0.001` (not `next_start - 1/fps`, which leaves a dead gap at 12fps draft).
- **Z-order**: `layers[]` and `children[]` are back-to-front (first bottom, last top).
- **Container inheritance**: container `opacity` does not cascade to children by default (`cascade_opacity: false`), though `opacity <= 0` skips children; set `"cascade_opacity": true` (also on nested containers) to fade together. Child `start_sec`/`end_sec` follow the container `timeline`; parent outside its active window skips all children. Inside a container, children with `position: "relative"` (default) ignore static `x`/`y` in Taffy flex (`FLEX_CHILD_XY_IGNORED`) while `x`/`y` animations apply as additive offsets (used by `pan-*`/`slide-*` transitions); set `"position": "absolute"` to honor static coordinates (`x`/`y` relative to container).
- **Transform coverage**: `rotation` applies to `container`, `rect`, `image`, `video`, `svg`; `scale` applies to `container`, `rect`, `text`, `image`, `video`, `svg`, `scene3d`, `vector2d`; `scale_x`/`scale_y` multiply per axis; `focal_x`/`focal_y` drive video `cover` crop.
- **Clamping & errors**: `spring` may overshoot `to`; animated `opacity` clamps to `[0.0, 1.0]`; layers with `width <= 0`, `height <= 0`, `r <= 0`, `scale <= 0`, or `opacity <= 0` are not drawn. Missing/unreadable `src` (`image`, `video`, `svg`, `audio`, `fonts`) fails immediately non-zero; unknown `font_family` falls back to system sans-serif.

## Size, Layout & Text Rules
- **Container**: `width`/`height` optional (auto-size to children if omitted); absolute child `x`/`y` are relative to the container, not canvas.
- **Text**: with `fonts: []` engine falls back to system sans-serif; `font_family` matches internal family name, `font_weight: "bold"` requests bold from `cosmic-text`; `text_align` aligns within `max_width` (or canvas width); supports `\n` newlines and system color emojis. With `max_width` + centered anchor (`"center"`, `"top_center"`, `"bottom_center"`), also set `"text_align": "center"` (`TEXT_ANCHOR_VS_ALIGN`).
- **Gradients & colors**: hex strings (`#RGB`, `#RRGGBB`, `#RRGGBBAA`); `gradient` supports `"type": "linear" | "radial"`, multi-stop `"stops": [{ "offset": 0.0, "color": "#..." }]` or 2-stop `"from"`/`"to"`; `angle` is clockwise degrees from +X (`0°` left-to-right, `90°` top-to-bottom); radial accepts normalized `cx`, `cy`, `r`, `fx`, `fy` (`0.0..1.0`, `r` relative to `max(width, height)`).
- **SVG**: `resvg`/`usvg` renders `<path>`, `<rect>`, `<pattern>`, gradients, etc.; exact camelCase `viewBox="0 0 W H"` required when `width`/`height` are set (`SVG_MISSING_VIEWBOX`); external SVG needs `xmlns="http://www.w3.org/2000/svg"`.
- **Strict JSON**: unknown fields are rejected; layer objects reject `id` (use `name`); root audio is `"audio": [...]`; snapshot timestamps use `-t`/`--t` (not `--time`); `layout --diagnose` overlap checks are bbox-based (excludes `vector2d`/`scene3d` art and full-card/container backdrops; decorative rect-overlay advisories can be false positives—confirm with full-res snapshots). Production scenes must bundle fonts locally (`"fonts": ["assets/fonts/..."]`) and set `"font_family"` on every `text` layer; snapshot dense text/cut frames and fix `max_width`/`font_size` before final render; do not ignore visible wrap/overlap because QA only reports a `frozen_frames` hold warning.

## Output Specs & Performance
- **Format**: MP4 (H.264 High Profile, `yuv420p`, `30fps` default).
- `rustren validate <file.json>` (`--strict-determinism` flags remote URLs, empty `fonts[]`, `repeat: "infinite"`): checks schema compatibility, rejects unknown fields, emits grouped lint warnings (profile-aware font size, out-of-canvas bounds, low text contrast).
- `rustren snapshot <file.json> -t 1.5,5.6 -o frame.png` renders full-res timestamps (`--sheet -o sheet.png` is user presentation only, not agent debugging). `rustren layout <file.json> --samples 5 --diagnose --issues-only` audits five evenly sampled times; `--t 0.5,3.0 --diagnose` accepts timestamps; `rustren layout <file.json> -t 5.0` outputs boxes/measured text JSON.
- `rustren render <file.json> -o out.mp4 --profile` prints per-layer CPU time and cache hit/miss stats.

## Safe Sizing & Typography Guide (9:16 / 1080×1920)
- **Safe margins**: `>= 60` px left/right, `>= 120` px top/bottom (avoids Shorts/Reels/TikTok UI overlays).
- **Typography**: main title `font_size >= 64`; subtitle/card heading `>= 44`; body `>= 40` (avoid `< 34` on mobile); small label/badge `>= 26`.

## Coordinate System & Anchor
- **Origin**: `(0, 0)` top-left, `+x` right, `+y` down, units **px**. Default `anchor` is `"top_left"` (use `"center"` to position by center). `rect`, `container`, `image`, `svg`, and `text` apply `rotation`/`skew_x`/`skew_y`/`scale_x`/`scale_y` around normalized pivot `(pivot_x, pivot_y)` (default `0.5, 0.5` = bbox center).

## Usage Recipes
- **SVG draw-on**: animate `path_progress` `0.0` → `1.0`; lengths auto-measured (no manual `stroke_dasharray` guessing), gradients keep rendering.
- **Morphing container**: `clip: true` container morphs `radius`/`background` (`background` color interpolation via hex `from`/`to`); swap `children` via `start_sec`/`end_sec`.
- **Cubic bezier**: e.g. `"easing": "cubic_bezier", "bezier": [0.22, 1.0, 0.36, 1.0]` on `color`/`opacity`/transform.
- **Rich text/emoji**: mix `spans` colors/weights/sizes; for emoji (`😊`, `🔥`, `❤️`) leave `font_family` unset so system color emoji fonts (`Noto Color Emoji` / `Apple Color Emoji`) apply.
- **Series sequencing**: `timeline: "series"` children run via `duration_secs` overlapping backward by `overlap_secs`; each child's animation times start at `0.0`.
- **Keyframes/dynamic/stagger**: combine `keyframes[]`, `dynamic` text, `stagger_secs`, `outline`/`gradient`, and `fit` for compact expressive scenes.

## Complete Scene Example (1 Scene + Progress Bar)
```json
{
  "canvas": { "width": 1080, "height": 1920, "fps": 30, "duration_secs": 5.0, "background": "#070B14" },
  "fonts": [], "audio": [],
  "layers": [
    { "type": "container", "name": "scene_1", "x": 60, "y": 300, "width": 960, "opacity": 0.0, "cascade_opacity": true, "start_sec": 0.0, "end_sec": 4.9667, "layout": { "direction": "column", "gap": 28, "padding": 40 }, "background": "#111A2E", "radius": 24,
      "animations": [
        { "property": "opacity", "from": 0.0, "to": 1.0, "start_sec": 0.0, "end_sec": 0.4, "easing": "ease_out" },
        { "property": "opacity", "from": 1.0, "to": 0.0, "start_sec": 4.5, "end_sec": 4.9, "easing": "ease_in" }
      ],
      "children": [
        { "type": "text", "content": "MAIN HEADLINE", "font_size": 72, "font_weight": "bold", "color": "#22D3EE", "max_width": 880 },
        { "type": "text", "content": "Concise supporting copy readable on mobile screens.", "font_size": 44, "color": "#FFFFFF", "max_width": 880 }
      ]
    },
    { "type": "rect", "name": "progress", "x": 60, "y": 1790, "width": 0, "height": 8, "color": "#22D3EE", "radius": 4,
      "animations": [{ "property": "width", "from": 0.0, "to": 960.0, "start_sec": 0.0, "end_sec": 5.0, "easing": "linear" }]
    }
  ]
}
```
Also see **Layout Recipes**: 2-column `row` + `flex_grow` cards and `column` bullet list via container `layout` `gap`/`padding`/`max_width`.

## Cache Engine: Keys & How to Write Cache-Friendly JSON

| Cache | Scope & Key | How to Hit (and What Causes Misses) |
| :--- | :--- | :--- |
| **Static Background Snapshot** | Prefix `layers[0..k]` per scene | **Hit**: place all 100% static background layers (`start_sec: 0`, `end_sec` omitted or `>= duration_secs`, `animations: []`, non-`video`) at the **start of `layers[]`**. **Miss**: animated layer at index `0` stops prefix scan for later static layers. |
| **Blurred-Layer Cache** (`GLOBAL_BLUR_CACHE`) | `(u64 hash, canvas_w, canvas_h)` | **Hit**: `blur > 0` without `shadow` on root non-`container`/non-`video` layer, animate only `opacity` (or stay static). **Miss**: `shadow`, inside `container`, or animating `x`/`y`/`r`/`width`/`height`. |
| **Warp Cache** (`GLOBAL_WARP_CACHE`) | `(u64 hash, w, h, canvas_w, canvas_h)` | **Hit**: static or opacity-only 2.5D perspective-warped layers reuse warped pixmap. |
| **Shadow Cache** (`GLOBAL_SHADOW_CACHE`) | `(w, h, radius, blur_bits, color, spread_bits)` | **Hit**: repeated rounded-rect drop shadows with identical dimensions/blur/color reuse blurred mask. |
| **Frame Dedup Cache** (`GLOBAL_FRAME_DEDUP_CACHE`) | `u64` scene frame hash (Pro/default build) | **Hit**: consecutive identical frames skip rasterization and reuse previous encoded frame buffer. |
| **SVG Raster Cache** (`THREAD_SVG_RASTER_CACHE`) | `(fnv1a(svg_bytes), byte_len, pw, ph)` per thread | **Hit**: `svg` without `path_progress`/`stroke_dashoffset`/`stroke_dasharray`, no animated `width`/`height`; animating `x`/`y`/`rotation`/`opacity` still hits. |
| **SVG Tree Cache** (`THREAD_SVG_CACHE`) | `(fnv1a(svg_bytes), byte_len)` per thread | **Hit**: repeated inline `<svg>` or `src` parsed once per thread (still helps with animated `path_progress`). |
| **AssetStore & Disk Cache** | Disk: `SHA-256(url)` · RAM: `src` string | **Hit**: reuse exact same `src` string across layers so images/SVGs/videos decode once. |
| **Font & Glyph Cache** (`THREAD_FONT_SYS`) | `(fonts.len(), glyph_cache_key)` per thread | **Hit**: animating text `opacity`/`x`/`y` always hits glyph cache. **Miss**: animating text `scale` rasterizes glyphs at new sizes every frame. |

## Track Mattes & Component Reuse
- **Track mattes**: any Layer supports `track_matte` (`"none"` default, `"alpha"`, `"alpha_inverted"`, `"luma"`, `"luma_inverted"`) + `matte_layer` nested Layer (inherits parent container `layout_override`), e.g. `{ "type": "text", "content": "Masked Text", ..., "track_matte": "alpha", "matte_layer": { "type": "rect", ... } }`.
- **Include**: `{ "type": "include", "src": "card.json", "vars": { "bg": "#238636" } }` expands components; supports `{{var}}` and `{{var|default}}` placeholders, maximum nesting depth `8` (exceeding depth or missing files raises a compile error).
