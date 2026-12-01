---
name: dark-story
description: Production style blueprint and zero-dependency modular rigging, subtitle, and pre-render QA toolkit for Indonesian dark-story, horror folklore, shadow-puppet (wayang/kelir), and 2D cut-out rigging animations in rustren v0.6.0+ (schema 1.2).
---

# Dark-Story & Kelir Rigging (`rustren` Schema 1.2 + Modular Toolkit)

Produce eerie, atmospheric Indonesian horror and folklore animations in `rustren` using a unified 2D shadow-puppet (*kelir* / *wayang*) and flat-vector cut-out rigging aesthetic. All numeric bounds are grounded in empirical measurements from three reference episodes (*Mitos Sandekala*, *story Rawi*, *Kelir Malam*; full JSON in `references/style_metrics.json`).

## 1. Trigger & Scope
Use this skill for **Indonesian dark-story, horror folklore, mystery, or shadow-puppet (wayang / kelir) 2D cut-out rigging animations**.
- **Do NOT use** for smooth 2.5D photo parallax (`living-diorama`), flat 2D kinetic promos (`simple-motion`), or news/data reels (`editorial-data`).
- **Creative Freedom First:** The bundled toolkit automates repetitive rigging, 6-plane lighting scaffolding, subtitle overflow checks, and pre-render QA — it does **not** lock characters, sets, or props to fixed cartoon presets. Supply custom silhouette polygons, focal clothing highlights, and arbitrary bespoke SVG sets/props per story.

## 2. 4-Command Toolkit Workflow (Zero Pip Deps — Termux & VPS Ready)

```bash
# 1. Compile parametric wayang rigs (smooth 30fps Lottie default; optional step_frames > 1) + 6-plane kelir scene.json
python3 skills/dark-story/scripts/rig_builder.py skills/dark-story/examples/malam_sandekala.act.json --out-dir out_act1

# 2. Validate subtitles offline (overflow/overlap/safe-zone) & idempotently inject into scene.json
python3 skills/dark-story/scripts/subs_gen.py skills/dark-story/examples/malam_sandekala.subs.json --inject out_act1/scene.json

# 3. Pre-render QA: rustren validate + native contact sheet + zero-dep luma/shadow stats
python3 skills/dark-story/scripts/qa_shot.py out_act1/scene.json --out-dir out_act1/qa

# 4. Fast 480p / 12fps motion preview before full encode (~12x faster)
rustren render out_act1/scene.json -o out_act1/preview.mp4 --draft

# 5. Render final 1080p MP4 once motion & contact sheet look right
rustren render out_act1/scene.json -o out_act1/malam_sandekala.mp4
```

### What Each Script Solves
- **`scripts/rig_builder.py`**: Define character proportions (`silhouette`, `headwear`: `peci|konde|hood|none`, `custom_torso_vertices`, `custom_head_vertices`, `hand_prop`) and named `poses` **once** at Act level (`O(1)` edits across all shots). Compiles organic cubic-Bezier lineless rigs (`rim_width: 0.0` default) to Pure Bodymovin Lottie JSON with **smooth 30 fps interpolation by default (`step_frames: 1`)** — or optional `step_frames > 1` for stop-motion holds — aligned to global scene time (`start_sec * fps`). Supports `framing` (`full`, `bust_profile`, `front_closeup`), `face_mode` (`human`, `ghost`), 4 front-face emotions (`calm`, `fear`, `angry`, `sad`), `mode: "walk"`, `tween_secs`, and `idle_breathe`. Automatically writes bespoke inline SVGs to `out_dir/assets/*.svg` with `xmlns` + camelCase `viewBox` and clamps audio `trim_end_sec <= canvas.duration_secs`.
- **`scripts/subs_gen.py`**: Keeps subtitles data-driven in `*.subs.json`, rejects overlapping cues, cues past `duration_secs`, and offline wrap overflow (`--check-only` supported), enforces `anchor: "bottom_center"` + `text_align: "center"` + `SAFE_ZONE_9_16` on portrait canvases, and uses `name` prefix `"dark_story_sub_"` so re-running `--inject` replaces prior subtitle layers idempotently.
- **`scripts/qa_shot.py`**: Zero-dependency (`zlib` + `struct` PNG decoder, no `ffmpeg` or Pillow needed). Runs `rustren validate`, builds a native contact sheet via `rustren snapshot --sheet --cols`, and measures `mean_luma_0_255` (`68–77`) and `shadow_pixel_ratio` (`35%–42%`) against `references/style_metrics.json`, writing `qa_report.json`.

## 3. Canvas, Frame Rate & Motion Cadence
- **Canvas**: `1920x1080` at `30 fps` (or `720x1280` / `1080x1920` for vertical, keeping raw `y` inside `SAFE_ZONE_9_16` `15%–78%`), stereo audio `44.1 kHz`.
- **Restrained 30 fps Motion + Static Holds**: Reference episodes achieve `69%–94%` static hold frames by holding characters still between narrative beats and executing smooth 30 fps eased gestures when they move. `rig_builder.py` defaults to smooth 30 fps (`step_frames: 1`, lineless silhouettes); set `step_frames: 3..6` only when intentionally requesting a stop-motion hold aesthetic.
- **Localized Rigging Over Camera Motion**: Keep backgrounds locked and drive storytelling through puppet pivots. Limit camera moves to slow Ken Burns push-ins (`1.00x -> 1.05x`, `ease_in_out`), gentle horizontal tracking, or brief `3–6` frame micro-shakes on horror stingers.

## 4. 6-Plane Kelir Diorama Hierarchy
Stage every shot as a front-planar shadow theater (`0` 3D perspective distortion, `0` heavy black comic outlines):
1. **Layer 0 — Backlit Sky / Radial Halo**: Radial gradient (`type: "radial"` with valid `stops`) centered behind the focal subject (*blencong*) fading into dark vignette corners.
2. **Layer 1 — Distant Atmospheric Plane**: Low-contrast hills, mist bands, palms, or harbor silhouettes (`blur: 4..8`).
3. **Layer 2 — Midground Set**: Bespoke geometric village houses, wooden huts, bamboo scaffolding, piers, or interior walls in dark muted tones.
4. **Layer 3 — Hero Rig Plane**: Lineless flat-vector cut-out puppets or deep silhouettes (`#130904`–`#1E120C`) with optional `1–2px` warm rim-light stroke and selective focal highlight (`#D8CCB8`).
5. **Layer 4 — Practical Light & FX**: Localized warm glows (oil lamps, lit windows, embers) using `blend_mode: "screen"` or `"lighten"` (never `"add"`).
6. **Layer 5 — Foreground Framing & Vignette**: Out-of-focus dark edge silhouettes (`blur: 8..16`) plus radial vignette.

## 5. Low-Key Color Palettes & Lighting Bounds
- **Luminance Ceiling**: Mean frame luminance `68–77 / 255` (~27%–30% brightness), `35%–42%` deep shadow mass (`luma < 40`), high local dynamic contrast (`p95 - p05` `153–192`).
- **Mode A — Sepia / Blencong Amber (`palette: "amber"`, Default)**:
  - Deep silhouette / vignette: `#130904`, `#1E120C`
  - Midground wood / umber: `#442813`, `#472D1C`, `#6D4724`
  - Warm backlight halo: `#9A6B38`, `#C0A073`, `#CF9B59`
  - Selective focal highlight (shirt, ledger, moon): `#D8CCB8` | Danger / fire accent: `#C87533`
- **Mode B — Twilight Mist / Desaturated Folk (`palette: "twilight"`)**:
  - Deep shadow: `#161917` | Timber midground: `#3E372E`, `#615C4B`
  - Misty dusk sky: `#7F908E`, `#B8BCB1` | Practical lamp gold: `#AF8945`

## 6. Shot Grammar, Subtitles & Audio Mix
- **Pacing**: `3.5–5.5s` median shot length (`8–15s` slow dread holds with `0.4–1.0s` cross-fades for tension). Rotate 4 shot templates: *Wide diorama tableau*, *Side-scrolling walk*, *Profile silhouette close-up*, and *Top-down prop insert*.
- **Subtitles**: Bottom-center clean sans-serif (`28–34px` at 1080p, `#F0ECE4` with `60%` dark translucent pill, `anchor: "bottom_center"`, `text_align: "center"`, `max_width`).
- **Audio**: Target `-14.3` to `-15.8 LUFS` integrated, LRA `~6.0–6.5 LU`, true peak `<= -1.5 dBTP`; always set `trim_end_sec <= canvas.duration_secs` on every audio track.

## 7. Valid `rustren` Schema 1.2 Radial Halo Recipe (`stops` Syntax)
```json
{
  "type": "rect",
  "position": "absolute",
  "x": 0, "y": 0, "width": 1920, "height": 1080,
  "color": "#130904",
  "gradient": {
    "type": "radial",
    "cx": 0.5, "cy": 0.52, "r": 0.65,
    "stops": [
      { "offset": 0.0, "color": "#CF9B59" },
      { "offset": 0.42, "color": "#9A6B38" },
      { "offset": 1.0, "color": "#130904" }
    ]
  }
}
```

## 8. Field-Tested Toolkit Contracts (Fase 1)
- **Local >60s Acts vs. VPS Cap**: `rig_builder.py` allows full Acts >60s locally by default (pass `--max-duration 60` only when targeting `rustren serve` / VPS, which enforces a hard 60s HTTP 400 cap).
- **Transparent `crossfade` Timing**: `rig_builder.py` writes `shot_windows.json` on every compile so `crossfade` overlaps (`start = cursor - fade_sec`) are explicit. Use `transition: "cut"` whenever syncing to a fixed Voice Over timeline.
- **Ground-Anchored Characters (`ground_y`)**: Prefer `ground_y` on character placements/keyframes; `rig_builder.py` computes `hip_y = ground_y - (upper_leg_len + lower_leg_len + 9 * scale)` (`171 * scale` default) so feet rest above bottom subtitles. Legacy `y` remains supported as hip coordinate.
- **Particle `speed` & `freezedetect`**: Particle `speed` multiplies base velocity (`(80..260) * speed`). Keep atmospheric dust `speed` near `0.35` and pair with subtle lamp/ambient `flicker` so long holds pass `freezedetect`.
- **48 kHz Audio Consistency & Fast Iteration**: Standardize audio tracks to `48000 Hz` (`qa_shot.py` checks `.wav` headers via stdlib `wave` and compressed tracks via optional `ffprobe`). Iterate with `rustren render ... --draft` + `rustren snapshot --sheet` before 1080p master renders.
