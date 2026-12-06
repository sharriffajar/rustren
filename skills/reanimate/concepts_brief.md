# reanimate — Style Dissection and rustren Reconstruction

* **Author:** Sharrif Fajar
* **Date:** 2026-12-06
* **Status:** Concepts brief v3 — post-Goldfish synthesis (7 lenses, Mode BRAINSTORM)

## Overview

A rustren skill that studies a local reference video, GIF, or still and writes a
reusable **style spec** (`style.md`). An agent then authors an original rustren
scene that applies that style to new content. The reference is evidence, not a
pixel target: content, fonts, and colours are expected to differ.

The name `reanimate` is shared with the external
[NiazMorshed2007/reanimate](https://github.com/NiazMorshed2007/reanimate) project
by coincidence of intent only. That project clones web animations with
Chromium/Bun and outputs web code. This one has no browser and no Node.

## Analysis — what the review changed

Seven review lenses ran in parallel. Four findings were unanimous enough to
change the design; two lenses disagreed and the conflict is resolved below.

1. **`compare.py` is out of scope.** With style as the goal, matched-timestamp
   PSNR/SSIM compares unrelated pixels and cannot inform a decision. It becomes a
   one-line ffmpeg appendix labelled diagnostic, never a gate. (zoom-out Blocker,
   design Nit, comprehension Nit.)

2. **The self-check must be falsifiable.** "Checklist scored by the agent" is
   rubber-stamping. Each row needs a state, an evidence pointer (frame + timecode
   + scene layer), and no aggregate number. (comprehension Blocker, design Major,
   structural Major.)

3. **The reusable artifact must be self-contained.** `work/` is gitignored and
   `.gitignore` also drops `*.mp4`; if `style.md` cited frames, every claim would
   die with the cleanup. Measured values, palette, cadence, and provenance go
   **inside** `style.md`. Frames are illustrative only. (structural Major,
   codebase-details Major.)

4. **Budgets are part of the method.** The vision loop can grow without bound:
   `rustren snapshot` takes an unbounded `-t` list, renders in parallel, holds all
   RGBA frames, and caps thumbnails at 640 px with no labels
   (`src/main.rs:1863-1866`, `1958-1961`). 24 timestamps on 1080×1920 make a
   2640×6940 sheet. Caps are mandatory, not advice. (design Blocker, design
   Major ×2.)

5. **Resolved conflict — "cut everything" vs "add provenance".** zoom-out argued
   for a ~60–100-line probe and no schema; codebase-details argued for a typed,
   versioned, reproducible contract. Resolution: keep the probe small but
   **record what produced each number** in a `probe_version` + `tooling` block,
   and delete every field with no consumer. A full manifest/telemetry system is
   rejected as over-engineering for a skill.

6. **Resolved conflict — dependency wording.** The brief said "ffmpeg and Python
   stdlib only" while `probe.json` promised audio beats from `rustren beats`.
   The zero-new-dependency claim means: ffmpeg, Python stdlib, and the rustren
   binary the project already requires. `rustren beats` is optional; when absent
   or when the input has no audio, the field is `null` with a reason.

7. **One real engine-adjacent bug found, not fixed here.** `schema.json:15` still
   describes the scene schema as "supported: 1.0 - 1.1" while schema 1.2 is
   current. Generated scenes must pin `"schema_version": "1.2"` explicitly;
   omitting it silently defaults to 1.0. This brief records the hazard; changing
   `schema.json` is a separate task.

## Resolved design (v1)

### Files

```
skills/reanimate/
  SKILL.md              # method, budgets, pitfalls, QA gate
  scripts/probe.py      # bounded dissection: cuts, frames, sheet, probe.json
  tests/test_probe.py   # pure parsers only; synthetic lavfi clips
  references/sample/    # one worked example: style.md + scene.json (see staging)
```

No `compare.py`, no compositor, no `rustren analyze` subcommand, no engine
change. The editor and agent use `rustren snapshot`, `layout`, `qa`, `validate`,
`beats` as-is. (`rustren gate` exists in the source tree but not in the shipped
0.6.1 binary, so the skill does not depend on it.)

### CLI (frozen)

```bash
# POSIX
python3 skills/reanimate/scripts/probe.py <reference> --out work/<name> \
  [--interval 0.5] [--max-frames 24] [--canvas 1080x1920] [--no-audio]

# Windows PowerShell
py -3 skills/reanimate/scripts/probe.py <reference> --out work\<name>
```

Defaults: `--interval` derived from cut cadence (fallback 0.5 s), `--max-frames 24`,
`--canvas` inferred and printed if omitted. Exit 0 on success, 2 on bad or
unsupported input, 1 on unexpected failure. Messages use `error: …` /
`warning: …`. `--out` is printed on success; an existing `--out` with a different
input hash is refused unless `--force`.

Supported input: MP4, MOV, WebM, MKV, GIF, PNG, JPEG, WebP. Anything else gets an
explicit `error: unsupported input` before ffmpeg runs.

### `probe.json` (versioned, closed, ≤20 KB)

```json
{
  "probe_version": 1,
  "input": { "path": "...", "sha256_12": "...", "kind": "video|gif|still",
             "width": 1920, "height": 1080, "fps": 30.0,
             "duration_sec": 10.0, "has_audio": true },
  "tooling": { "ffmpeg": "9.0.2", "rustren": "0.6.1", "generated_at": "...",
               "params": { "scdet": 0.1, "interval_sec": 0.5,
                           "max_frames": 24, "long_edge": 720 } },
  "cuts": [1.2, 3.4],
  "shots": [
    { "index": 0, "start": 0.0, "end": 1.2,
      "palette_roles": [ { "hex": "#1C1917", "share": 0.62, "role": "bg" } ],
      "motion": { "mean_delta": 0.041, "peak_delta": 0.12,
                  "direction": "down_right" } }
  ],
  "beats": { "source": "rustren beats", "bpm": 120.0,
             "first": [0.5, 1.0], "null_reason": null }
}
```

Rules: palette ≤8 colours per shot taken from one midpoint still, `role` is one of
`bg|ink|accent|neutral`. Motion is per-shot aggregate only; no per-frame matrices.
Raw per-frame scores are not written; only per-shot aggregates go in `probe.json`.
Stills
return one shot with `cuts: []`, `duration_sec: 0`, `has_audio: false`.

### `frames/` and the sheet

* Extract at every cut, every shot midpoint, and the interval; hard cap 24 frames.
* Downscale every frame to long edge 720 before writing.
* `sheet.png`: 4 columns, labelled tile `t=<sec> shot=<n>`; max 12 tiles per
  sheet, max 2 sheets per reference.
* `frames/index.json` maps filename → `t_sec` → `shot_id` → role.
* Delete intermediate frames after the sheet is built; keep the sheet plus 3 hero
  frames. `work/` cap 200 MB.

### `style.md` (the deliverable)

Fixed H2 sections, ≤150 lines, written by the agent, frozen before authoring:

1. **Provenance** — source name, hash prefix, `input.kind`, ffmpeg version, date.
   Self-contained: no load-bearing paths.
2. **Canvas** — target canvas and how composition habits re-derive for it
   (a 16:9 reference does not transfer framing to 9:16 unchanged).
3. **Palette** — roles and shares, ≤8 colours.
4. **Typography** — ≤5 entries: family class, weight contrast, size ratio,
   tracking, case.
5. **Composition** — margins, density, anchor, safe-zone habit.
6. **Motion vocabulary** — ≤10 named patterns: trigger, property, duration,
   easing. Easing names verified against `rustren capabilities`.
7. **Pacing** — cut cadence (cuts per minute), hold lengths, BPM.
8. **Transitions and motifs** — named, with trigger and duration.
9. **Style vs content** — explicit "do not carry over" list: logos, brand hexes,
   copy, protagonist, one-off assets.
10. **Applied evidence** — scene path plus two frame references, marked
    illustrative.

Units are fixed: seconds, px at the declared canvas, percent of canvas, cuts per
minute. No adjectives without a number or a named pattern.

### Self-check (`style-check.md`)

One row per style section, state `match | partial | absent`, evidence = frame
path + timecode + scene layer name. Two blocking rows: palette roles and cut
cadence. No aggregate score. Mechanical defects stay in `qa`/`validate`, not here.

### Loop and budgets

```
0 preflight   ffmpeg filters present, rustren on PATH, canvas printed
1 probe       probe.py, once per input hash
2 style       write and freeze style.md
3 author      scene.json (schema 1.2, min_renderer_version 0.6.1)
4 mechanical  validate (fix FAILs, record WARN decisions)
5 compare     reference sheet + render sheet, ≤8 timestamps each, read once
6 revise      max 2 vision cycles, ≤2 zoom crops per cycle, ≤3 reads per cycle
7 ship        final render, qa, style-check.md
```

`validate` is the mechanical gate. Beats run on a ≤60 s excerpt. Text sizing uses one batched `rustren layout` probe scene at
`font_size: 100`, never per-string calls (`skills/caption-clips/scripts/build.py:134-162`).

### What is reused, not rebuilt

| Need | Reuse |
|---|---|
| Scene contact sheet | `rustren snapshot -t … --sheet --cols 4` |
| Text measurement | one batched `rustren layout` call |
| Beat timing | `rustren beats` on a trimmed excerpt |
| Render defect audit | `rustren qa` on **our** render only, never the reference |
| PNG luma metrics | `skills/dark-story/scripts/qa_shot.py` helpers if ever needed |
| Reference sheet | `ffmpeg -vf "fps=…,tile=…"` one-liner, documented |

## Goals vs Non-Goals

* **In scope (v1):** local video/GIF/still; bounded probe; `style.md` template;
  original scene; evidence-bound self-check; budgets; documented pitfalls.
* **Out of scope:** live URL capture; Lottie parsing; OCR; automatic scene
  synthesis without an agent; full-track audio analysis; frame-accurate cloning;
  pixel-similarity gates; engine subcommands; installer changes.

## Alternatives Weighed

* **External reanimate as-is.** Rejected by author: Chromium/Bun, web-code output,
  cloning target.
* **Pixel-faithful cloning with PSNR/SSIM as gate.** Rejected by author: the goal
  is style.
* **`compare.py` shipped anyway.** Rejected after review: no consumer, and a
  printed score invites hill-climbing.
* **`rustren analyze` subcommand.** Rejected for v1: speculative CLI surface with
  no proven stable field set.
* **Reuse `scripts/composition_to_rustren.mjs`.** Rejected by author: Node is not
  installed.
* **Full run manifest + telemetry.** Rejected after review: the self-contained
  `style.md` solves the durability problem without a second system.
* **Install via `install.sh` / `install.ps1`.** Rejected for v1: both installers
  ship only `SKILL.md` from a fixed seven-genre list
  (`scripts/install.ps1:39-47`), so `probe.py` would never be downloaded, and the
  global name would collide with the external `reanimate`.

## Key Decisions & Staging

* v1 is **repo-checkout only**. `SKILL.md` says so; installers are untouched.
* The skill name stays `reanimate`; the frontmatter description disambiguates the
  external project and states "style, not clone; no browser".
* `style.md` is the product; `work/` is disposable evidence.
* `SKILL.md` must not be added to the root Genre Skills Router
  (`SKILL.md:432`, "1 Task = Max 1 Genre Skill") without an explicit decision:
  this skill is orthogonal to genre. Recommended follow-up, not v1.
* One worked example ships under `references/sample/` once a reference clip is
  chosen. It is the shape future agents copy.
* Tests cover pure functions only and use synthetic `lavfi` clips; no media
  fixtures are committed (`.gitignore` drops `*.mp4` and `work/`).
* CI gains one step for `skills/reanimate/tests` only if the owner approves a
  workflow edit.

## Open decisions (need the owner, not a Goldfish)

1. Root `SKILL.md` router row and `skill_version` bump — touch the root doc or
   leave discovery to frontmatter?
2. Worked-example source: reuse an existing local clip, or the owner supplies one?
3. CI step for the new tests: add now or keep local-only?
