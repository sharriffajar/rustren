# Style check — <name>

One row per `style.md` section. State is `match`, `partial`, or `absent`.
Evidence is a render file plus a timecode or scene layer name. There is no
aggregate score and no pass percentage: a number would become the target.

| # | style.md section | State | Evidence (file + t / layer) | Note |
|---|---|---|---|---|
| 1 | Provenance | | | |
| 2 | Canvas & aspect transfer | | | |
| 3 | Palette roles | | | blocking |
| 4 | Typography | | | |
| 5 | Composition | | | |
| 6 | Motion vocabulary | | | |
| 7 | Pacing / cut cadence | | | blocking |
| 8 | Transitions & motifs | | | |
| 9 | Style vs content | | | |
| 10 | Applied evidence | | | |

Rules:

- Both blocking rows must be `match` before shipping. `partial` on a blocking
  row means revise once more or ship with the delta written in the Note.
- Mechanical defects (black frames, frozen frames, loudness, lint) belong to
  `rustren validate` and `rustren qa`, not to this table.
- Cite the rendered file, never the reference. This table judges the new scene
  against the spec, not the new scene against the reference's pixels.
- Rows 1, 2, and 10 check completeness (provenance recorded, target canvas
  declared, evidence present), not taste.

Verdict: `ship` | `revise` | `ship with recorded delta: <one line>`
