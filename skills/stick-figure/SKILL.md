---
name: stick-figure
description: Native browserless stick-figure cartoon explainer and multi-shot silent story blueprint for rustren v0.6.0+ (Schema 1.2). Supports ~25-line single-shot explainers (scripts/compile.py) and tight-paced 3-7s/shot silent visual loops with camera-angle cuts, consistent locations, and PNG cutout props (scripts/story_compile.py).
---

# Stick-Figure Semantic Blueprint (`rustren` Native Lottie + Schema 1.2)

Turn any idea, question, or multi-shot silent visual story into a crisp `1080×1920` MP4 **without Chromium or Playwright**. Both compilers emit Pure Bodymovin Lottie JSON plus a 100% editable `scene.json` (Schema 1.2) compatible with `rustren validate` and `rustren render --draft`.

## Mode 1: Single-Shot Explainer (`scripts/compile.py`, 5–7s with Title & Speech Bubbles)

```bash
python3 skills/stick-figure/scripts/compile.py skills/stick-figure/examples/indonesian-horror.spec.json --out-dir out_story
rustren validate out_story/scene.json
rustren snapshot out_story/scene.json --t 0.5,2.5,5.0 --sheet -o out_story/sheet.png
rustren render out_story/scene.json -o out_story/preview.mp4 --draft
rustren render out_story/scene.json -o out_story/my-story.mp4
```

### Single-Shot Spec (`*.spec.json`)
- **`title`** (`<= 40` chars), **`answer`** (use `|` for line breaks), **`scene`**: `night` | `street` | `room` | `plain`.
- **`size`**: `"1080x1920"` (default), `"1920x1080"`, or `"1080x1080"`. **`fps`**: `30` default.
- **`props`**: `[{"type": "house"|"tree"|"lamp"|"ball"|"table", "x": 0..1, "scale": 1.0, "color": "#hex"}]`
- **`figures`**: `[{"id": "raka", "x": 0..1, "label": "Raka", "scale": 0.88, "hat": "cap"|"hair"|"none", "hatColor": "#E2574C", "head": "#FFFFFF", "facing": "left"|"right"}]`
- **`beats`**: `[{"who": "raka", "do": "walk|run|wave|look|point|surprised|laugh|idle", "at": 0.0, "for": 1.2, "to": 0.5|"other_id", "say": "Short line"}]`
- **`arrows`**: `[{"from": "idA", "to": "idB", "at": 2.2, "for": 0.5, "color": "#FF6B6B", "hold": 0.9}]`

## Mode 2: Multi-Shot Silent Story (`scripts/story_compile.py`, 3–7s/Shot, Zero Text, Seamless Loop)

Use when storytelling relies purely on **expressions, gestures, and camera-angle changes** (no speech bubbles, no text overlays):

```bash
python3 skills/stick-figure/scripts/story_compile.py skills/stick-figure/examples/hari-yang-sama.story.json --out-dir out_loop
rustren validate out_loop/scene.json
rustren snapshot out_loop/scene.json -t 2.0,6.0,10.5,14.8,18.8,23.2,27.8,31.8,35.8,40.2,44.2 --sheet --cols 4 -o out_loop/sheet.png
rustren render out_loop/scene.json -o out_loop/preview.mp4 --draft
rustren render out_loop/scene.json -o out_loop/hari_yang_sama.mp4
```

### Multi-Shot Story Spec (`*.story.json`)
- **Tight pacing rule**: Keep every shot `3.0–7.0s`. Whenever consecutive shots stay in the same room/location, change camera angle (`alarm_cu` → `wake_wide`; `office_work` → `boss_yell` → `face_cu`; `collapse_bed` → `sleep_cu`).
- **Seamless loop**: End on a quiet dark/resting beat (`sleep_cu`) so social video players loop directly back into Shot 1 (`alarm_cu`).
- **Built-in shot templates**: `alarm_cu` (side-reaching hand slap), `wake_wide` (consistent bedroom/bed), `shower`, `breakfast` (dining chair + 7:15 wall clock), `commute_ojol`, `office_work` (swivel chair + rising paper stack), `boss_yell`, `face_cu` (sweat drop + blink), `walk_night`, `collapse_bed` (exact same bedroom/bed in night palette), `sleep_cu`.
- **Expressions**: `tired`, `yawn`, `fresh`, `shock`, `angry`, `sad`.
- **External PNG cutout props (`image_props`)**: Attach any transparent PNG cutout (e.g., a real motorbike cutout for `commute_ojol`) between the scrolling background and the stick-figure riders:
  ```json
  "image_props": [{ "src": "assets/motor_ojol.png", "x": 110, "to_x": 370, "y": 1195, "width": 520, "height": 420 }]
  ```
  If `image_props` is omitted on `commute_ojol`, `story_compile.py` automatically draws a clean vector scooter fallback.
