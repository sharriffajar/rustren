# Style Spec — <reference name>

> Copy this file to `work/<name>/style.md` and fill every section. Keep it under
> 150 lines. Units are fixed: seconds, pixels at the declared canvas, percent of
> canvas, cuts per minute. No adjective without a number or a named pattern.
> Freeze this file before authoring the scene; revise it only when the reference
> probe changes.

## 1. Provenance

- Source: `<file name>` · sha256 ` <12 chars>` · kind `video|gif|still`
- Measured: `<ISO date>` · ffmpeg `<version>` · probe_version `1`
- Self-contained: every claim below is a measured value, not a link to a frame.

## 2. Canvas

- Reference: `<w>×<h>`, `<fps>` fps, `<duration>` s
- Target: `<w>×<h>` at `<fps>` fps
- Aspect transfer: `<what changes; e.g. 16:9 → 9:16 keeps a centred column and
  converts margins to % of width>`

## 3. Palette

| Role | Hex | Share | Note |
|---|---|---|---|
| bg | `#......` | `0.00` | |
| ink | `#......` | `0.00` | |
| accent | `#......` | `0.00` | |

Maximum 8 rows. Roles are `bg`, `ink`, `accent`, `neutral`. Shares come from
`probe.json`, not from eyeballing.

## 4. Typography

| Use | Family class | Weight | Size (px) | Tracking | Case |
|---|---|---|---|---|---|
| headline | `grotesk / serif / mono` | `700` | `000` | `0` | `upper / sentence` |

Maximum 5 rows. Record size at the target canvas and the size ratio between
headline and body. Do not name a licensed font as required; name the class and
pick a bundled/OFL substitute.

## 5. Composition

- Margins: `<% of width>` left/right, `<% of height>` top/bottom
- Density: `<elements per frame>` / `<share of frame filled>`
- Anchor: `<centre / lower third / left column>`
- Safe-zone habit: `<what stays clear, in %>`

## 6. Motion vocabulary

| Name | Trigger | Property | Duration (s) | Easing |
|---|---|---|---|---|
| `settle_in` | shot start | `y` | `0.28` | `ease_out_quad` |

Maximum 10 rows. Easing names must exist in `rustren capabilities`; do not
invent one. Property is a real scene field (`x`, `y`, `scale`, `opacity`,
`rotation`, `blur`, …).

## 7. Pacing

- Cut cadence: `<cuts per minute>` · median shot `<s>`
- Hold lengths: `<s>` typical, `<s>` longest
- BPM: `<number | null>` (`null` when the input has no audio)
- Accent sync: `<on beat / off beat / no audio>`

## 8. Transitions and motifs

- `<name>`: `<trigger>` → `<duration>` → `<what changes>`
- Recurring motif: `<shape / line / stamp>` at `<position>` with `<cadence>`

## 9. Style vs content

Do **not** carry over:

- `<brand name, logo, exact copy, protagonist, one-off asset>`
- `<source-specific hex that is identity, not palette role>`

Substitution test: change the subject and copy; the sections above must still
describe the result.

## 10. Applied evidence

- Scene: `work/<name>/scene.json`
- Render: `work/<name>/final.mp4`
- Check: `work/<name>/style-check.md`

Frame references are illustrative, not load-bearing.
