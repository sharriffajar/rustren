---
name: stick-figure
description: Native browserless stick-figure cartoon explainer blueprint for rustren v0.6.0+ (Schema 1.2). Write ~25 lines of semantic JSON (figures, props, beats, arrows) and compile complex articulated rigs, expressions, and props into Pure Bodymovin Lottie JSON + an editable scene.json for fast Termux/CLI MP4 rendering.
---

# Stick-Figure Semantic Blueprint (`rustren` Native Lottie + Schema 1.2)

Turn any idea, question, or mini-story into a crisp 1080×1920 cartoon explainer MP4 **without Chromium or Playwright**. You write ~25 lines of semantic intent JSON; `scripts/compile.py` generates all complex vector geometry & keyframed limb animation as Pure Bodymovin Lottie JSON (`assets_lottie.json`) plus a 100% editable `scene.json` (Schema 1.2).

## Workflow (4 Commands)

```bash
python3 skills/stick-figure/scripts/compile.py my-story.spec.json --out-dir out_story
rustren validate out_story/scene.json
rustren snapshot out_story/scene.json --t 0.5 -o check1.png
rustren render out_story/scene.json -o out_story/my-story.mp4
```

## Semantic Spec Format (`*.spec.json`)

- **`title`** (string; recommended `<= 40` chars for clean 2-line layout): Main headline at top.
- **`answer`** (string, use `|` for manual line breaks): One-line payoff appearing at `answerAt` (default ~1.1s).
- **`scene`**: `night` | `street` | `room` | `plain` (optional valid hex `background` for `plain`).
- **`size`**: `"1080x1920"` (default), `"1920x1080"`, or `"1080x1080"` (minimum `64x64`).
- **`fps`**: Positive integer (`30` default). **`duration`**: Optional total seconds (default `max(5.0, last_beat_end + 1.3)`).
- **`props`**: `[{"type": "house"|"tree"|"lamp"|"ball"|"table", "x": 0..1, "scale": 1.0, "color": "#hex"}]`
- **`figures`**: `[{"id": "raka", "x": 0..1, "label": "Raka", "scale": 0.88, "hat": "cap"|"hair"|"none", "hatColor": "#E2574C", "head": "#FFFFFF", "facing": "left"|"right"}]` (IDs must be unique).
- **`beats`**: `[{"who": "raka", "do": "<action>", "at": 0.0, "for": 1.2, "to": 0.5|"other_id", "say": "Short line"}]`
  - Supported actions (v1): `walk`, `run`, `wave`, `look`, `point`, `surprised`, `laugh`, `idle`.
  - Each figure's final expressive beat holds its pose to the end of the video; speech bubbles auto-wrap and avoid colliding with simultaneous bubbles.
- **`arrows`**: `[{"from": "idA", "to": "idB", "at": 2.2, "for": 0.5, "color": "#FF6B6B", "hold": 0.9}]`

## Why Lottie + Editable `scene.json`?

- **Lottie (`assets_lottie.json`)** absorbs all heavy vector rigging (joints, rounded ink strokes, expressions, hats, props, dotted arcs) so the agent never hand-calculates pixel curves.
- **`scene.json` (Schema 1.2)** stays clean and editable — you can freely tweak titles, bubble copy, colors, or add `rustren` audio/SFX tracks before rendering.
