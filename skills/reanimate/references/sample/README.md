# Worked example — night service

A text-only example of the `reanimate` loop: a style spec, the original scene
that follows it, and the self-check that judges the scene against the spec.

| File | What it is |
|---|---|
| `style.md` | the frozen spec, filled from a locally generated 6 s reference |
| `scene.json` | the **new** scene: different subject, copy, and hues, same habits |
| `style-check.md` | row-by-row check with a local render as evidence |

The reference clip (`ref.mp4`, 720×1280, 30 fps, 6 s) is **not shipped**: `*.mp4`
is gitignored and this repo does not commit media fixtures. The spec records its
sha256 and the probe parameters so the numbers are auditable; if you need to
re-run the probe, rebuild a reference from `style.md` and accept that the hash
will differ.

Run it:

```bash
mkdir -p work/reanimate-sample
rustren validate skills/reanimate/references/sample/scene.json
rustren render skills/reanimate/references/sample/scene.json -o work/reanimate-sample/final.mp4
rustren snapshot skills/reanimate/references/sample/scene.json -t "0.3,1.5,2.6,3.5,4.6,5.5" --sheet --cols 3 -o work/reanimate-sample/sheet.png
```

What this example demonstrates:

- palette **roles** transfer (`bg / ink / accent`) while the hexes change;
- cut cadence transfers (20 cuts/min → three 2 s shots) while the copy changes;
- motion is a small named set (`settle_in`, `fade_up`, `rule_whip`, `stamp`),
  not a per-layer invention;
- `style.md` is self-contained: it survives deleting `work/`.
