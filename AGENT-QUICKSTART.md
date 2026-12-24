# Agent Quickstart (1 page)

Read first. Deep docs only when blocked: [AGENTS.md](AGENTS.md), [SKILL.md](SKILL.md), [SCHEMA.md](SCHEMA.md), [schema.json](schema.json), [REFERENCE.md](REFERENCE.md) (~189 KB; do not crawl upfront).

**Turn-1 rule:** use the installed `rustren` binary; never rebuild unless a `.rs` (or `Cargo.toml`) file changed.
Keep all project files inside `out/<project>/`.

## 1. Scaffold a video first

```bash
python3 templates/agent-starter/generate_scene.py out/<project>
# edit out/<project>/generate_scene.py (compact v1 ~150-300 lines; first snapshot <=60s), then:
python3 out/<project>/generate_scene.py --check --t 0.5,2.5,5.0
```

Starter copies itself + Allo fonts (`assets/fonts/`) into `out/<project>/` and writes `scene.json`; skip `out/`/unrelated `examples/`, reach first `gate` in ≤5 steps. Never rewrite a 600–800 line script before a snapshot or hand-edit generated JSON. For `scene3d` `node_transforms`/`node_visible`/`node_emissive`, use `rustren inspect-glb <model.glb> --json` for exact node names instead of source diving.

## 2. Fast loop (one-command gate + snapshots)

```bash
python3 out/<project>/generate_scene.py --check --t 0.2,1.0
# or any existing scene:
rustren gate out/<project>/scene.json --allow-warnings --t 0.2,1.0 \
  --save-snapshots out/<project>/preview --error-format json
```

- `gate` JSON has `stages`, `fixes`, `warnings`, `scene3d`, `layout_issues`, sorted `snapshots`; fix `ok: false`/errors/non-backdrop layout issues before pictures.
- `gate --remote[=<url>]` keeps schema/unknown-fields/lint/local-asset checks + `layout` local, offloading frame/snapshot probes to a remote `rustren serve` worker.
- `gate --draft` / `snapshot --draft` reuse render's 480p-max / ≤12fps downgrade (including scene3d draft quality) for fast `scene3d` iteration.
- `layout --error-format json` exposes `subject_screen_bbox` (`scene3d`) and `ink_bbox` (`vector2d`) as `[x0,y0,x1,y1]` canvas pixels; `--diagnose` reports `scene3d_subject_overlap` vs foreground `text`/non-backdrop `container`.
- `generate_scene.py --check --fix` / `gate --fix` opts into safe in-place fixes (e.g. `id` -> `name`) before validating.
- Inspect saved snapshots at dense-text/transition timestamps (collision-safe `--t` or one `.png`); small revisions use targeted `edit_file`.
- Max **3 visual/rework loops**; same fix failing twice -> stop and report.

## 3. Motion draft + full-duration QA

```bash
rustren render out/<project>/scene.json -o out/<project>/preview/preview_draft.mp4 --draft
ffmpeg -y -i out/<project>/preview/preview_draft.mp4 \
  -vf "fps=4,scale=240:-1,tile=4x4" -frames:v 1 out/<project>/preview/contact_sheet.png
```

Inspect the contact sheet spanning **0s to end** (every loop cycle) + 2–3 full-res snapshots directly. First motion draft early (≤40% budget), polish capped **1–2 passes**, fix visible defects before reporting done. **Do NOT spawn child visual-QA subagents** for normal single-video tasks (never inherit heavy/xhigh models into QA loops); only delegate bulk ≥6-image audits when context >150k, using lightweight `flash` once. Prefer `AGENT-QUICKSTART.md`/`SCHEMA.md`/`inspect-glb`/`capabilities` before grepping `src/*.rs` (open `.rs` only for undocumented edge cases).

## 4. Final + verification

Only after the draft/contact sheet is clean and the user asks for final:

```bash
rustren render out/<project>/scene.json -o out/<project>/out.mp4
node scripts/verify-final.mjs out/<project>/out.mp4 --json-out out/<project>/verify.json
```

Skip final re-snapshots if the draft contact sheet was clean. `verify-final.mjs` runs `rustren qa --json` + `ffprobe`, non-zero on failure. Report last: **≤1 page / ≤10 bullets**, exact commands + results.

## 5. Task classes

- **Brief**: validate + layout only, no render; target ≤10 min, escalate 20.
- **Detailed**: validate + layout + 2–3 snapshots + `--draft` + full-duration contact sheet + final verify; first draft ≤20 min, escalate 60.

## 6. Non-negotiables & Top Gotchas

- **Strict JSON**: layer property `name` (not `id`); timestamps `-t`/`--t` (not `--time`); root `"fonts"` lists bundled fonts, every text layer sets `"font_family"`.
- **9:16 Safe Zone (`1080×1920`)**: **text AND hero graphics** inside `y ∈ [15%..78%]` (`[288..1497]` px, `≥25px` margin preferred), `font_size ≥ 26` (body `≥ 28`), small-label contrast `≥ 4.5:1` (WCAG AA).
- **Zero dead-black cuts (`BEAT_CUT_BLACK_DIP`)**: never fade ALL foreground layers from `opacity: 0` together at a beat boundary (1-frame black tile caught by `lint`/`qa`); use hard cuts with slide/scale, overlap outgoing `~0.1s`, or incoming `opacity ≥ 0.35`.
- **Clipen `vector2d` syntax/stroke**: non-text primitives (`rect`/`circle`/`polyline`) inherit a **1px black stroke** — always append `| no_stroke()` on fill-only shapes. `polyline([...], closed=true)` for filled polygons; animate scalars via `"vars": {"w_px": 0}` + `{"property": "vars.w_px", ...}`; sync readouts with `dynamic: {"mode": "counter", "from": 0, "to": 54.3, "decimals": 1, "suffix": "x", "start_sec": 2.0, "end_sec": 3.1, "easing": "ease_out"}`:
  ```text
  artboard(w=1080, h=1920, bg="none")
  bar = rect(w_px, 56, r=12, at=(120, 600)) | fill(linear((120, 600), (960, 600), "#38BDF8", "#F97316")) | no_stroke()
  dot = circle(10, at=(120 + w_px, 628)) | fill("#FFFFFF") | no_stroke() | opacity(vis)
  ring = circle(90, at=(820, 460)) | no_fill() | stroke("#38BDF8", width=3)
  ```
- **`scene3d` camera math & 9:16 portrait**: `inspect-glb <model.glb> --json` gives node names/bounds. Camera orbits Z-up around `camera_target` (default `hero_bounds.center()`): `pos = target + d * [sin(az)*cos(el), -cos(az)*cos(el), sin(el)]` (`az=0°` from `-Y`→`+Y`; `camera_dist`/`camera_target`/`frame_scene: true` overrides GLB camera; auto `d = radius / (sin(min(half_fov_x, half_fov_y)) * camera_fill)`). Pair `studio_cyclorama: true` with `transparent: false` (`CYCLORAMA_TRANSPARENT_CONFLICT`); 9:16 portrait `camera_fill: 0.65..0.72` (or explicit `camera_dist` + Z-offset `camera_target`) with **≥40px clearance** from CTA/header cards across the full orbit. During iteration use `spp: 1, taa_frames: 1` for local CPU snapshots; raise only for final render/GPU.
- **`dynamic` text modes**: `{"mode": "typewriter", "text", "start_sec", "end_sec", "cursor"}`, `{"mode": "counter", "from", "to", "decimals", "prefix", "suffix", "start_sec", "end_sec", "easing"}` (default `linear`), or `{"mode": "timecode", "format", "offset_sec"}`.
- **Draft-first & honesty**: `--draft`/`snapshot` only during iteration; no full-quality render until final requested; no done claim without actual exit codes/results; no push/version bump without explicit approval.
