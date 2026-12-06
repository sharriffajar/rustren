# Style Spec — night-service reference

> Worked example. The reference was a locally generated 6 s clip that is **not
> shipped** in this repo; only the spec and the re-authored scene are. Every
> number below is either measured by `probe.py` or declared by the reference
> scene (the Note column says which). Content and palette in `scene.json` differ
> on purpose — the spec transfers habits, not pixels.

## 1. Provenance

- Source: `ref.mp4` (synthetic, not shipped) · sha256 `f3707b23c546` · kind `video`
- Measured: `2026-12-06` · ffmpeg `9.0.2-essentials_build-www.gyan.dev` · probe_version `1`
- Reference canvas: `720×1280`, `30` fps, `6.0` s, no audio
- Palette probe reads a 96 px-wide still, so it quantises authored hexes into
  32-step buckets and under-reports antialiased type. Authored hexes are noted.

## 2. Canvas

- Reference: `720×1280`, `30` fps, `6.0` s
- Target: `720×1280` at `30` fps (same aspect; no transfer needed)
- Aspect transfer: if re-targeted to 9:16 at 1080×1920, scale margins and type
  by `1.5×` and keep the left column at `10%` of width; nothing else changes.

## 3. Palette

| Role | Hex | Share | Note |
|---|---|---|---|
| bg | `#081810` | `0.875` | authored `#0B1A12`; probe bucket |
| ink | `#F8F0E0` | `0.008` | authored `#F4ECDD`; primary type |
| accent | `#806818` | `0.005` | authored `#D9A227`; below the accent tag floor at 96 px |
| neutral | `#001008` | `0.013` | compression/shadow bucket; not a design colour |

Roles are proposals from the midpoint still. A shot whose only saturated colour
is thin type can come back untagged; confirm against the sheet before finalising.
Structure: near-black green field, warm off-white type, one high-chroma accent
used for a single word or the rule — never for body copy.

## 4. Typography

| Use | Family class | Weight | Size (px) | Tracking | Case |
|---|---|---|---|---|---|
| hero word | `grotesk` | `800` | `132–168` | `0` | upper |
| support line | `grotesk` | `600` | `46` | `+4` | upper |
| kicker | `grotesk` | `600` | `26` | `+6` | upper |

Hero : support ratio ≈ `3.2 : 1`; hero : kicker ≈ `5 : 1`. Substitute any OFL
grotesk (Inter, Archivo, IBM Plex Sans); do not require the reference's face.

## 5. Composition

- Margins: `10%` of width left/right (`72 px`); rule spans `80%` of width
- Vertical anchor: text block starts at `43.75%` of height (`560 px`)
- Density: `2–3` text elements per shot plus one `6 px` rule
- Safe zone: nothing above `15%` (`192 px`) or below `78%` (`998 px`)
- Reading order: rule → kicker → hero → support, top to bottom, left aligned

## 6. Motion vocabulary

| Name | Trigger | Property | Duration (s) | Easing |
|---|---|---|---|---|
| `settle_in` | shot start | `y` | `0.28` | `ease_out_quad` |
| `fade_up` | shot start | `opacity` | `0.18` | `ease_out_quad` |
| `rule_whip` | shot start | `scale_x` | `0.24` | `ease_out_expo` |
| `stamp` | accent word | `scale` | `0.10` | `ease_out_quad` |

All four names exist in the schema's easing enum. No rotation, no bounce, no
elastic overshoot: entries are quick, then perfectly still. The long hold is the
style.

## 7. Pacing

- Cut cadence: `20` cuts per minute (`2` cuts in `6.0` s)
- Median shot: `2.03` s · holds `2.03` / `2.00` / `1.97` s
- BPM: `null` (`input has no audio`)
- Accent sync: `no audio` — accents land on the cut, not on a beat

## 8. Transitions and motifs

- `hard_cut`: every `2.0` s → `0` duration → field stays, all type swaps
- Recurring motif: `6 px` accent rule, `80%` width, at `36.7%` of height,
  redrawn at the start of every shot (`scale_x 0→1`)
- Recurring habit: one high-chroma accent element per shot — the rule, or the
  route number, never both competing

## 9. Style vs content

Do **not** carry over:

- Copy: `LAST TRAIN`, `01:15`, `PLATFORM 2`, `NO MORE SERVICE`
- Transit identity, route numbers, platform names, or any brand mark
- The exact `#0B1A12` / `#D9A227` pair as identity; keep the roles, change the hues

Substitution test: replace the subject with a different night-time service and
the sections above still describe the result. `scene.json` does exactly that
(a bus, new copy, new hues).

## 10. Applied evidence

- Scene: `references/sample/scene.json`
- Render: render it yourself — `rustren render references/sample/scene.json -o
  work/reanimate-sample/final.mp4` (not shipped)
- Check: `references/sample/style-check.md`

Frame references are illustrative, not load-bearing.
