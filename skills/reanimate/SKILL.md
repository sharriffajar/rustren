---
name: reanimate
description: Dissect a local reference video, GIF, or still into a reusable style spec (palette, type, composition, motion vocabulary, pacing), then author an ORIGINAL rustren scene in that style. Style, not a pixel clone — content, fonts, and colours may differ. No browser, no Node, no PSNR gate. Not the external NiazMorshed2007/reanimate web-animation cloner.
---

# Reanimate — Style Dissection (`rustren` Schema 1.2)

Study a reference, write `style.md`, then build a new scene that shares its
habits without copying its pixels. The reference is evidence; the spec is the
product.

## 1. Trigger & Scope

Use this skill for:

- "Make a video that feels like this one" with different content.
- Recovering the motion language, palette roles, type hierarchy, and cut rhythm
  of a local reference.
- Building a style guide that another project can reuse.
- Stills: recovering static style only (palette, type, composition, texture).

Do **not** use for:

- Frame-accurate cloning, pixel diffs, or PSNR/SSIM goals. That is not the
  deliverable and this skill ships no such gate.
- Browser or Node capture. The external `reanimate` project clones web
  animations with Chromium/Bun; this skill has neither.
- Live URL capture. Inputs are local files only.
- Genre selection itself. Motion graphics (`simple-motion`), product UI
  (`product-showcase`), data stories (`editorial-data`), and fiction rigs
  (`dark-story`, `stick-figure`) still own their genre craft. This skill is
  orthogonal: it supplies the style, a genre skill supplies the form.

The deliverable is always an **original** scene. Tell the user this in step 0
before spending render time.

## 2. Pipeline

```bash
# 0. PREFLIGHT
ffmpeg -version && ffprobe -version
rustren --version && rustren capabilities

# 1. PROBE — once per input hash
python3 skills/reanimate/scripts/probe.py ref.mp4 --out work/<name> --canvas 1080x1920

# 2. STYLE — copy the template, fill it, freeze it
#    skills/reanimate/references/style.template.md -> work/<name>/style.md

# 3. AUTHOR — original scene in that style
#    work/<name>/scene.json  ("schema_version": "1.2", "min_renderer_version": "0.6.1")

# 4. MECHANICAL — before any vision read
rustren validate work/<name>/scene.json
rustren snapshot work/<name>/scene.json -t "0,1,2.5,4" --sheet --cols 4 -o work/<name>/ours.png

# 5. COMPARE — reference sheet + render sheet, read in sequence (shot order, not clock)
# 6. REVISE — max 2 vision cycles
# 7. SHIP
rustren render work/<name>/scene.json -o work/<name>/preview.mp4 --draft
rustren qa work/<name>/preview.mp4
rustren render work/<name>/scene.json -o work/<name>/final.mp4 --crf 18
```

Windows PowerShell:

```powershell
py -3 skills\reanimate\scripts\probe.py ref.mp4 --out work\<name> --canvas 1080x1920
rustren validate work\<name>\scene.json
rustren snapshot work\<name>\scene.json -t "0,1,2.5,4" --sheet --cols 4 -o work\<name>\ours.png
```

Install via `install.sh` is **not** supported in v1: the installers ship only a
fixed list of genre `SKILL.md` files and would never download `probe.py`. Run
this skill from a repo checkout.

### `probe.py` flags

| Flag | Default | Meaning |
|---|---|---|
| `reference` | required | local video, GIF, or image |
| `--out` | required | work directory; printed on success |
| `--canvas` | unset | target canvas; echoed with the aspect-transfer reminder |
| `--interval` | derived | seconds between extra samples; derived as half a median shot, clamped 0.5–2.0 s |
| `--max-frames` | `24` | hard cap; larger values are clamped |
| `--no-audio` | off | skip `rustren beats` and set `has_audio: false` |
| `--force` | off | overwrite a work dir built from a different input hash |

Exit codes: `0` success, `2` bad/unsupported input or refused overwrite, `1`
unexpected failure. Messages start with `error:` or `warning:`.

Supported input: `.mp4 .mov .webm .mkv .m4v .avi .gif .png .jpg .jpeg .webp`.
Anything else fails before ffmpeg runs.

## 3. Quality Floor (non-negotiable)

1. **Style, not clone.** Content, fonts, and colours may differ. Never claim a
   match from a numeric metric.
2. **Spec is self-contained.** `work/` is gitignored and `*.mp4` is ignored; a
   `style.md` that cites frames as proof dies at cleanup. Measured values,
   palette, cadence, and provenance live inside the file.
3. **No aggregate style score.** Checklist rows are `match | partial | absent`
   with an evidence pointer. Numbers invite hill-climbing.
4. **Evidence before vision.** `validate` first; read contact sheets second.
5. **Budgets are part of the method.** ≤24 probe frames, ≤12 tiles per sheet,
   ≤2 sheets per reference, ≤2 vision cycles, ≤2 zoom crops per cycle, ≤3 image
   reads per cycle, one batched `rustren layout` call.
6. **Rights.** Only dissect material you own, have licensed, or that carries a
   permissive licence. Do not strip watermarks. Style transfer is not a licence
   to copy identity: keep logos, brand names, exact copy, and the protagonist
   out of the new scene.
7. **Substitute fonts.** Name the family class and use a bundled/OFL face; do
   not require a licensed font to reproduce the reference.
8. **No audio dependency.** `rustren beats` is optional; when it is absent or
   the input is silent, `beats.null_reason` explains why and pacing is read from
   cuts alone.
9. **Correct schema pin.** Every generated scene sets `"schema_version": "1.2"`.
   Omitting it silently defaults to `1.0` and drops 1.2 features.

## 4. Probe Contract (`probe.json`, version 1)

```json
{
  "probe_version": 1,
  "input":  { "path", "sha256_12", "kind", "width", "height", "fps",
              "duration_sec", "has_audio" },
  "tooling": { "ffmpeg", "rustren", "generated_at",
               "params": { "scdet", "interval_sec", "max_frames", "long_edge" } },
  "cuts": [1.2, 3.4],
  "shot_count": 9,
  "shots": [{ "index", "start", "end",
              "palette_roles": [{ "hex", "share", "role" }],
              "motion": { "mean_change", "peak_change", "samples" } }],
  "beats": { "source", "bpm", "first", "null_reason" },
  "sheets": ["sheet.png"],
  "heroes": [{ "file", "t_sec" }]
}
```

Rules and limits:

- `kind`: `video`, `gif`, or `still`. A still returns one shot, `cuts: []`,
  `duration_sec: 0`, `has_audio: false`.
- `shots` covers only windows that contain a sampled frame, so it stays ≤24
  entries. `shot_count` is the true window count.
- `palette_roles`: ≤6 colours per shot, quantised to 32-step RGB, taken from one
  midpoint still. `share` is a fraction of sampled pixels. Roles are
  `bg | ink | accent | neutral`, proposed from share, chroma, and contrast:
  `bg` is the largest share, `accent` the most chromatic colour above 0.6%,
  `ink` the largest luma distance from `bg`. Thin type can sit under 0.6% and
  come back `neutral`; confirm roles against the sheet before freezing them.
- `motion` is scdet score in percent (0–100), aggregated per shot and excluding
  the cut frame at the shot start. It is a change magnitude, not a direction.
- `beats`: `bpm` and `first` are `null`/`[]` when there is no audio, no
  `rustren` on PATH, or no onsets; read `null_reason`.
- `probe.json` is capped at 20 KB. If the pretty form exceeds it, the script
  writes compact JSON and warns.
- `frames/index.json` maps sheet tile order (row-major) to
  `{ file, t_sec, shot, role }`. Roles are `start | cut | midpoint | interval`.
  Raw frames are deleted after the sheet and three heroes are written.
- `sheets`: `sheet.png`, then `sheet_2.png`, each ≤12 tiles at 4 columns, every
  tile labelled `t=<sec>s <n>/<total>`.

## 5. `style.md`

Use `skills/reanimate/references/style.template.md`. Fixed H2 sections, ≤150
lines, no section omitted — write `N/A` with a reason instead. Units are fixed:
seconds, px at the declared canvas, percent of canvas, cuts per minute.

1. Provenance
2. Canvas (and how composition re-derives for the target aspect)
3. Palette (roles, ≤8 rows)
4. Typography (≤5 rows, family class not a licensed family)
5. Composition (margins, density, anchor, safe-zone habit)
6. Motion vocabulary (≤10 named patterns: trigger, property, duration, easing)
7. Pacing (cuts per minute, median shot, holds, BPM)
8. Transitions and motifs
9. Style vs content — the explicit do-not-carry-over list
10. Applied evidence (scene + render paths, marked illustrative)

Freeze the file before authoring. If the probe changes, rewrite the spec and
re-author; do not patch the scene against a moving spec.

### Still and GIF inputs

| Input | Has | Does not have |
|---|---|---|
| video | cuts, motion, pacing, beats | — |
| GIF | cuts, motion (per-frame timeline), no reliable fps | audio, safe BPM |
| still | palette, type, composition, texture | cuts, motion, pacing, beats |

A still cannot supply motion. If you borrow motion, say so explicitly in
`style.md`; do not present invented pacing as measured.

## 6. Authoring Rules

- Canvas: choose the target explicitly. A 16:9 reference does not transfer
  framing to 9:16 unchanged — re-derive margins, anchor, and safe zone as
  percentages. Record the derivation in section 2.
- Easing: only names accepted by `rustren capabilities`. If a name is missing,
  pick the nearest supported curve and say so.
- Text sizing: build ONE probe scene containing every candidate string at
  `font_size: 100`, run one `rustren layout`, then scale by measured width.
  Never call `layout` per string.
- Text in screen space: keep titles/captions outside any camera-transformed
  group. Camera zoom/pan/shake scales children; text inside inherits the zoom
  and leaves the safe zone. Verify with `snapshot` at the extreme camera times.
- Camera moves: prefer the existing `camera`/transform behaviour and allow
  overscan for pans. Sample the first and last frame of every move.
- Transitions: name them in `style.md` before using them. A transition that is
  not in the spec is a new decision, not an implementation detail.
- Audio: pacing may follow measured beats, but do not invent a soundtrack.
  Audio is authored separately and mastered outside this skill.
- Schema: validate with `rustren validate`; fix FAILs, decide on WARNs and
  record the decision in `style-check.md`.

## 7. Self-Check

Copy `skills/reanimate/references/style-check.template.md` to
`work/<name>/style-check.md`. One row per `style.md` section, state
`match | partial | absent`, evidence = render file + timecode or scene layer.
Palette roles and cut cadence are blocking. No aggregate score.

Mechanical defects stay in `rustren validate` (scene/lint) and `rustren qa`
(render). `qa` WARNs exit 0; a deliberate stepped hold can trigger a freeze
WARN, which is advisory for hold-based styles. Never run `qa` on the reference:
intentional black frames and holds read as defects.

## 8. Budgets and Loop

| Budget | Limit |
|---|---|
| Probe frames | 24 (hard cap) |
| Tiles per sheet | 12 |
| Sheets per reference | 2 |
| Vision compare cycles | 2 |
| Zoom crops per cycle | 2 |
| Image reads per cycle | 3 |
| `rustren layout` calls | 1 batched probe per font family |
| Beat analysis | ≤60 s excerpt |
| `work/<name>` size | 200 MB |

When a budget is exhausted, stop and report the unresolved deltas. Do not keep
rendering until a checklist turns green.

```
0 preflight → 1 probe → 2 style.md (frozen) → 3 scene
→ 4 validate → 5 sheets → 6 ≤2 revise → 7 render + qa + style-check
```

Re-entry: editing `style.md` means re-author the scene; editing the scene means
`validate` → `snapshot` → compare. Do not re-probe unless the input hash changed.

## 9. Pitfalls

1. **scdet is luma-only.** A hard cut between two shots of equal brightness
   scores near zero. `probe.py` keeps weak candidates only when they stand out
   from nearby frames; still confirm cuts against the sheet.
2. **`probe.py` seeks once per timestamp.** Correct on CFR, VFR, and GIF, but a
   long 4K reference costs seconds per frame. Keep the 24-frame cap.
3. **Reference vs render sheets are not the same size.** Compare by shot order
   and composition, not by clock time; content differs by design.
4. **`rustren snapshot --sheet` tiles are unlabelled.** Pair them with the `-t`
   order you passed; the probe sheet is the labelled one.
5. **`--draft` strips grain** (and drops to 480p/≤12 fps). Never judge texture
   or type weight from a draft.
6. **`schema.json`'s description is stale** ("supported: 1.0 - 1.1"). The
   renderer supports up to 1.2; pin `"schema_version": "1.2"` explicitly.
7. **`work/` is gitignored** and `*.mp4` is ignored. Anything reusable must be
   inside `style.md` or explicitly promoted out of `work/`.
8. **There is deliberately no `compare.py`.** Matched-timestamp PSNR compares
   unrelated pixels once content differs. If a number is ever wanted, run
   `ffmpeg -i ref.mp4 -i out.mp4 -lavfi "[0:v][1:v]psnr" -f null -` and read it
   as diagnostic only; never branch an edit on it.
9. **`rustren gate` is not in the shipped 0.6.1 binary.** Use `validate` (scene
   and lint) plus `qa` (render audit). Do not script against `gate` unless the
   binary was built from a source tree that contains it.
10. **Global skill-name collision.** The external `reanimate` is a different
    tool. This skill is repo-only in v1; do not install it over that project's
    skill directory.

## 10. Reference

- `references/style.template.md` — the spec shape to copy.
- `references/style-check.template.md` — the evidence-bound checklist.
- `references/sample/` — a text-only worked example: spec, re-authored scene,
  and self-check. The reference clip is not shipped.
- `tests/test_probe.py` — pure-unit tests plus one synthetic end-to-end run.
- Worked example: add another under `references/` only when it uses material
  you own; a worked example is a teaching aid, not a runtime dependency.
